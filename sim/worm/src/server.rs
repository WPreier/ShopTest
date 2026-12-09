//! HTTP-Schnittstelle des virtuellen WORM-Speichers (Pfad-Stil `/{bucket}/{schluessel}`).
//!
//! Steuer-API (Kopf `x-steuer-token`, wenn `WORMSIM_STEUER_TOKEN` gesetzt):
//! * `POST /steuer/bucket` – `{"name": "ppc-worm", "objektsperre": true}`
//! * `POST /steuer/zugang` – `{"id": "…", "geheimnis": "…"}`
//! * `POST /steuer/uhr` – `{"setzen": "…"}` oder `{"vorstellen_sekunden": n}`
//! * `POST /steuer/stoerung` – `{"art": "intern|drosseln|sperre_vergessen", "anzahl": n}`
//! * `GET /steuer/objekte` – alle Buckets mit Versionen (ohne Inhalte)

use crate::s3::{S3Fehler, Speicher, Stoerung, fehler, sigv4_pruefen};
use axum::body::{Body, to_bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sim_kern::zeit::{UhrBefehl, Zeit};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Größtes Objekt im Simulator.
const OBJEKT_MAX: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub struct Zustand {
    pub speicher: Arc<Mutex<Speicher>>,
    pub zeit: Zeit,
    pub steuer_token: Option<String>,
}

impl Zustand {
    pub fn neu(zeit: Zeit, steuer_token: Option<String>) -> Self {
        Zustand {
            speicher: Arc::new(Mutex::new(Speicher::default())),
            zeit,
            steuer_token,
        }
    }
    pub fn sperre(&self) -> std::sync::MutexGuard<'_, Speicher> {
        self.speicher.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(z: Zustand) -> Router {
    let steuer = Router::new()
        .route("/steuer/bucket", post(bucket))
        .route("/steuer/zugang", post(zugang))
        .route("/steuer/uhr", post(uhr))
        .route("/steuer/stoerung", post(stoerung))
        .route("/steuer/objekte", get(objekte))
        .layer(middleware::from_fn_with_state(z.clone(), steuer_schutz));
    Router::new().merge(steuer).fallback(s3).with_state(z)
}

async fn steuer_schutz(State(z): State<Zustand>, anfrage: Request, weiter: Next) -> Response {
    if let Some(t) = &z.steuer_token
        && anfrage
            .headers()
            .get("x-steuer-token")
            .and_then(|v| v.to_str().ok())
            != Some(t.as_str())
    {
        return (StatusCode::UNAUTHORIZED, "x-steuer-token fehlt oder falsch").into_response();
    }
    weiter.run(anfrage).await
}

fn antwort_fehler(e: &S3Fehler, head: bool) -> Response {
    let s = StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST);
    if head {
        return s.into_response();
    }
    (s, [(header::CONTENT_TYPE, "application/xml")], e.xml()).into_response()
}

fn prozent_dekodieren(s: &str) -> String {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(x) =
                u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16)
        {
            o.push(x);
            i += 3;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&o).into_owned()
}

async fn s3(State(z): State<Zustand>, anfrage: Request) -> Response {
    let methode = anfrage.method().as_str().to_string();
    let head = methode == "HEAD";
    let pfad_roh = anfrage.uri().path().to_string();
    let abfrage_roh = anfrage.uri().query().unwrap_or("").to_string();
    let kopf: BTreeMap<String, String> = anfrage
        .headers()
        .iter()
        .map(|(n, w)| {
            (
                n.as_str().to_ascii_lowercase(),
                w.to_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    let daten = match to_bytes(anfrage.into_body(), OBJEKT_MAX).await {
        Ok(d) => d.to_vec(),
        Err(_) => return antwort_fehler(&fehler(400, "EntityTooLarge", "zu groß"), head),
    };
    let jetzt = z.zeit.jetzt();
    let mut sp = z.sperre();
    match sp.naechste_stoerung() {
        Some(Stoerung::Intern) => {
            return antwort_fehler(&fehler(500, "InternalError", "Störung"), head);
        }
        Some(Stoerung::Drosseln) => {
            return antwort_fehler(&fehler(503, "SlowDown", "Störung"), head);
        }
        Some(Stoerung::SperreVergessen) if methode == "PUT" => {
            return ausfuehren(
                &mut sp,
                &methode,
                &pfad_roh,
                &abfrage_roh,
                &kopf,
                daten,
                jetzt,
                true,
            );
        }
        _ => {}
    }
    ausfuehren(
        &mut sp,
        &methode,
        &pfad_roh,
        &abfrage_roh,
        &kopf,
        daten,
        jetzt,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn ausfuehren(
    sp: &mut Speicher,
    methode: &str,
    pfad_roh: &str,
    abfrage_roh: &str,
    kopf: &BTreeMap<String, String>,
    daten: Vec<u8>,
    jetzt: jiff::Timestamp,
    sperre_vergessen: bool,
) -> Response {
    let head = methode == "HEAD";
    if let Err(e) = sigv4_pruefen(&sp.zugaenge, methode, pfad_roh, abfrage_roh, kopf, jetzt) {
        return antwort_fehler(&e, head);
    }
    let pfad = prozent_dekodieren(pfad_roh);
    let mut teile = pfad.trim_start_matches('/').splitn(2, '/');
    let (Some(bucket), Some(schluessel)) = (teile.next(), teile.next()) else {
        return antwort_fehler(
            &fehler(
                400,
                "InvalidRequest",
                "Pfad /{bucket}/{schluessel} erwartet",
            ),
            head,
        );
    };
    if schluessel.is_empty() {
        return antwort_fehler(&fehler(400, "InvalidRequest", "Schlüssel fehlt"), head);
    }
    let version = abfrage_roh
        .split('&')
        .find_map(|p| p.strip_prefix("versionId="))
        .map(prozent_dekodieren);
    let r = match methode {
        "PUT" => sp
            .ablegen(bucket, schluessel, daten, kopf, jetzt, sperre_vergessen)
            .map(|id| {
                let mut a = StatusCode::OK.into_response();
                if let Ok(h) = HeaderValue::from_str(&id) {
                    a.headers_mut().insert("x-amz-version-id", h);
                }
                a
            }),
        "GET" | "HEAD" => sp.lesen(bucket, schluessel, version.as_deref()).map(|v| {
            let mut a = if head {
                StatusCode::OK.into_response()
            } else {
                (StatusCode::OK, v.daten.clone()).into_response()
            };
            let h = a.headers_mut();
            let mut setzen = |n: &str, w: &str| {
                if let (Ok(n), Ok(w)) = (
                    header::HeaderName::from_bytes(n.as_bytes()),
                    HeaderValue::from_str(w),
                ) {
                    h.insert(n, w);
                }
            };
            setzen("x-amz-version-id", &v.version_id);
            setzen("etag", &format!("\"{}\"", &v.sha256[..32]));
            if head {
                setzen("content-length", &v.groesse.to_string());
            }
            if let (Some(m), Some(b)) = (&v.modus, &v.bis) {
                setzen("x-amz-object-lock-mode", m);
                setzen("x-amz-object-lock-retain-until-date", b);
            }
            for (k, w) in &v.meta {
                setzen(k, w);
            }
            a
        }),
        "DELETE" => {
            let umgehen = kopf
                .get("x-amz-bypass-governance-retention")
                .map(String::as_str)
                == Some("true");
            sp.loeschen(bucket, schluessel, version.as_deref(), umgehen, jetzt)
                .map(|()| StatusCode::NO_CONTENT.into_response())
        }
        _ => Err(fehler(405, "MethodNotAllowed", methode.to_string())),
    };
    r.unwrap_or_else(|e| antwort_fehler(&e, head))
}

#[derive(Deserialize)]
struct BucketBefehl {
    name: String,
    #[serde(default)]
    objektsperre: bool,
}

async fn bucket(State(z): State<Zustand>, Json(b): Json<BucketBefehl>) -> StatusCode {
    z.sperre()
        .buckets
        .entry(b.name)
        .or_insert_with(|| crate::s3::Bucket {
            objektsperre: b.objektsperre,
            objekte: BTreeMap::new(),
        });
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct ZugangBefehl {
    id: String,
    geheimnis: String,
}

async fn zugang(State(z): State<Zustand>, Json(b): Json<ZugangBefehl>) -> StatusCode {
    z.sperre().zugaenge.insert(b.id, b.geheimnis);
    StatusCode::NO_CONTENT
}

async fn uhr(State(z): State<Zustand>, Json(b): Json<UhrBefehl>) -> Response {
    match b.anwenden(&z.zeit) {
        Ok(()) => Json(serde_json::json!({"jetzt": z.zeit.jetzt().to_string()})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
    }
}

#[derive(Deserialize)]
struct StoerungBefehl {
    art: Stoerung,
    #[serde(default = "eins")]
    anzahl: u32,
}

fn eins() -> u32 {
    1
}

async fn stoerung(State(z): State<Zustand>, Json(b): Json<StoerungBefehl>) -> StatusCode {
    z.sperre().stoerung = (b.anzahl > 0).then_some((b.art, b.anzahl));
    StatusCode::NO_CONTENT
}

async fn objekte(State(z): State<Zustand>) -> Response {
    let sp = z.sperre();
    Json(&sp.buckets).into_response()
}

/// Leerer Körper (für Tests).
pub fn leer() -> Body {
    Body::empty()
}
