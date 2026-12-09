//! HTTP-Dienst des virtuellen Paketdienstes.
//!
//! Kundenschnittstelle (wie bei echten Paketdiensten):
//! * `POST /oauth/token` – Client-Credentials (Formular), Token gilt 1 Stunde simulierte Zeit
//! * `POST /v1/sendungen` – Sendung anlegen; Kopf `Idempotency-Key` (gleicher Schlüssel + anderer Inhalt = 409)
//! * `GET /v1/sendungen/{nr}` – Sendung mit Ereignissen; `GET /v1/sendungen/{nr}/etikett` – Etikett (PDF oder ZPL)
//! * `DELETE /v1/sendungen/{nr}` – Storno bis zur Übernahme
//! * `POST /v1/tagesabschluss` – Manifest und Abholtermin
//! * `GET /v1/aenderungen?seit=` – Abfrage statt Webhook
//! * `POST /v1/retouren` – Retourenetikett mit Abgabecode
//! * `GET /v1/paketshops?plz=` – Paketshops
//! * `GET /v1/abrechnung?monat=JJJJ-MM` – Monatsabrechnung (CSV)
//!
//! Alle `/v1`-Aufrufe brauchen `Authorization: Bearer …` und sind je Kunde auf
//! `limit_je_minute` Aufrufe je simulierter Minute begrenzt (429 mit `Retry-After`).
//!
//! Steuer-API für Tests unter `/steuer/...` (Kopf `x-steuer-token`, wenn gesetzt):
//! kunde, uhr, ereignis, retoure-abgegeben, webhook, webhooks, limit, stoerung.

use crate::dienst::{Adresse, Auftrag, Paketdienst, Webhook, WebhookEinstellung};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use rand::Rng;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Gültigkeit eines Zugriffstokens (simulierte Zeit).
pub const TOKEN_DAUER_S: i64 = 3600;

pub struct Innen {
    pub dienst: Paketdienst,
    /// client_id → client_secret
    pub kunden: HashMap<String, String>,
    /// Token → (client_id, Ablauf)
    tokens: HashMap<String, (String, DateTime<Utc>)>,
    pub limit_je_minute: u32,
    /// client_id → (Fensterbeginn, Aufrufe)
    fenster: HashMap<String, (DateTime<Utc>, u32)>,
    /// Anzahl der nächsten Aufrufe, die mit 503 beantwortet werden.
    pub stoerungen: u32,
}

#[derive(Clone)]
pub struct Zustand {
    pub innen: Arc<Mutex<Innen>>,
    pub steuer_token: Option<String>,
}

impl Zustand {
    pub fn neu(dienst: Paketdienst, steuer_token: Option<String>) -> Self {
        Zustand {
            innen: Arc::new(Mutex::new(Innen {
                dienst,
                kunden: HashMap::new(),
                tokens: HashMap::new(),
                limit_je_minute: 60,
                fenster: HashMap::new(),
                stoerungen: 0,
            })),
            steuer_token,
        }
    }
    pub fn sperre(&self) -> std::sync::MutexGuard<'_, Innen> {
        self.innen.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(z: Zustand) -> Router {
    let kunde = Router::new()
        .route("/v1/sendungen", post(anlegen))
        .route("/v1/sendungen/{nr}", get(lesen).delete(stornieren))
        .route("/v1/sendungen/{nr}/etikett", get(etikett))
        .route("/v1/tagesabschluss", post(tagesabschluss))
        .route("/v1/aenderungen", get(aenderungen))
        .route("/v1/retouren", post(retoure))
        .route("/v1/paketshops", get(paketshops))
        .route("/v1/abrechnung", get(abrechnung))
        .route_layer(middleware::from_fn_with_state(z.clone(), angemeldet));
    let steuerung = Router::new()
        .route("/steuer/kunde", post(kunde_anlegen))
        .route("/steuer/uhr", post(uhr))
        .route("/steuer/ereignis", post(ereignis))
        .route("/steuer/retoure-abgegeben", post(retoure_abgegeben))
        .route("/steuer/webhook", post(webhook_einstellen))
        .route("/steuer/webhooks", get(webhooks))
        .route("/steuer/limit", post(limit))
        .route("/steuer/stoerung", post(stoerung))
        .route_layer(middleware::from_fn_with_state(z.clone(), darf));
    Router::new()
        .route("/gesund", get(|| async { "ok" }))
        .route("/oauth/token", post(token))
        .merge(kunde)
        .merge(steuerung)
        .with_state(z)
}

fn problem(status: StatusCode, code: &str, text: impl Into<String>) -> Response {
    (status, Json(json!({ "fehler": code, "text": text.into() }))).into_response()
}

// ---------------------------------------------------------------- Anmeldung

fn formular(koerper: &str) -> HashMap<String, String> {
    fn dekodieren(s: &str) -> String {
        let b = s.as_bytes();
        let mut aus = Vec::with_capacity(b.len());
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'+' => aus.push(b' '),
                b'%' if i + 2 < b.len() => {
                    match u8::from_str_radix(
                        std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"),
                        16,
                    ) {
                        Ok(x) => {
                            aus.push(x);
                            i += 2;
                        }
                        Err(_) => aus.push(b'%'),
                    }
                }
                c => aus.push(c),
            }
            i += 1;
        }
        String::from_utf8_lossy(&aus).into_owned()
    }
    koerper
        .split('&')
        .filter_map(|teil| teil.split_once('='))
        .map(|(k, v)| (dekodieren(k), dekodieren(v)))
        .collect()
}

async fn token(State(z): State<Zustand>, kopf: HeaderMap, koerper: String) -> Response {
    let mut felder = formular(&koerper);
    // Alternativ Basic-Anmeldung, wie viele Anbieter es erlauben.
    if let Some(basic) = kopf
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
    {
        use base64::Engine;
        if let Ok(roh) = base64::engine::general_purpose::STANDARD.decode(basic.trim())
            && let Ok(t) = String::from_utf8(roh)
            && let Some((id, geheim)) = t.split_once(':')
        {
            felder.insert("client_id".into(), id.into());
            felder.insert("client_secret".into(), geheim.into());
        }
    }
    if felder.get("grant_type").map(String::as_str) != Some("client_credentials") {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "unsupported_grant_type" })),
        )
            .into_response();
    }
    let mut i = z.sperre();
    let id = felder.get("client_id").cloned().unwrap_or_default();
    if i.kunden
        .get(&id)
        .is_none_or(|g| Some(g) != felder.get("client_secret"))
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "invalid_client" })),
        )
            .into_response();
    }
    let t: String = hex::encode(rand::thread_rng().r#gen::<[u8; 24]>());
    let ablauf = i.dienst.uhr.jetzt() + Duration::seconds(TOKEN_DAUER_S);
    i.tokens.insert(t.clone(), (id, ablauf));
    Json(json!({ "access_token": t, "token_type": "Bearer", "expires_in": TOKEN_DAUER_S }))
        .into_response()
}

async fn angemeldet(State(z): State<Zustand>, anfrage: Request, weiter: Next) -> Response {
    {
        let mut i = z.sperre();
        if i.stoerungen > 0 {
            i.stoerungen -= 1;
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                [(header::RETRY_AFTER, "30")],
                "Dienst vorübergehend nicht verfügbar",
            )
                .into_response();
        }
        let jetzt = i.dienst.uhr.jetzt();
        let t = anfrage
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::trim);
        let Some((kunde, ablauf)) = t.and_then(|t| i.tokens.get(t)).cloned() else {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer error=\"invalid_token\"")],
                "",
            )
                .into_response();
        };
        if ablauf <= jetzt {
            return (
                StatusCode::UNAUTHORIZED,
                [(
                    header::WWW_AUTHENTICATE,
                    "Bearer error=\"invalid_token\", error_description=\"expired\"",
                )],
                "",
            )
                .into_response();
        }
        let limit = i.limit_je_minute;
        let f = i.fenster.entry(kunde).or_insert((jetzt, 0));
        if jetzt - f.0 >= Duration::seconds(60) {
            *f = (jetzt, 0);
        }
        if f.1 >= limit {
            let rest = (f.0 + Duration::seconds(60) - jetzt).num_seconds().max(1);
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [(header::RETRY_AFTER, rest.to_string())],
                "Ratenbegrenzung",
            )
                .into_response();
        }
        f.1 += 1;
    }
    weiter.run(anfrage).await
}

async fn darf(State(z): State<Zustand>, anfrage: Request, weiter: Next) -> Response {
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

// ---------------------------------------------------------------- Kundenschnittstelle

async fn anlegen(State(z): State<Zustand>, kopf: HeaderMap, koerper: String) -> Response {
    let a: Auftrag = match serde_json::from_str(&koerper) {
        Ok(a) => a,
        Err(e) => return problem(StatusCode::BAD_REQUEST, "UNGUELTIGES_JSON", e.to_string()),
    };
    let schluessel = kopf
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut i = z.sperre();
    if let Some(k) = &schluessel
        && let Some((alt, nr)) = i.dienst.idempotenz.get(k).cloned()
    {
        if alt != a {
            return problem(
                StatusCode::CONFLICT,
                "IDEMPOTENZ_KONFLIKT",
                "Schlüssel schon mit anderem Inhalt verwendet",
            );
        }
        return sendung_antwort(&i.dienst, &nr, StatusCode::OK, true);
    }
    match i.dienst.anlegen(a.clone(), false) {
        Ok(nr) => {
            if let Some(k) = schluessel {
                i.dienst.idempotenz.insert(k, (a, nr.clone()));
            }
            sendung_antwort(&i.dienst, &nr, StatusCode::CREATED, true)
        }
        Err(f) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "fehler": "VALIDIERUNG", "felder": f })),
        )
            .into_response(),
    }
}

fn sendung_antwort(d: &Paketdienst, nr: &str, status: StatusCode, mit_etikett: bool) -> Response {
    let Some(s) = d.sendungen.get(nr) else {
        return problem(StatusCode::NOT_FOUND, "UNBEKANNT", "Sendung unbekannt");
    };
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    if mit_etikett {
        v["etikett_format"] = json!(s.auftrag.etikett_format);
        v["etikett_base64"] = json!(d.etikett_base64(nr));
    }
    (status, Json(v)).into_response()
}

async fn lesen(State(z): State<Zustand>, Path(nr): Path<String>) -> Response {
    let mut i = z.sperre();
    i.dienst.verarbeiten();
    sendung_antwort(&i.dienst, &nr, StatusCode::OK, false)
}

async fn etikett(State(z): State<Zustand>, Path(nr): Path<String>) -> Response {
    let i = z.sperre();
    let Some(s) = i.dienst.sendungen.get(&nr) else {
        return problem(StatusCode::NOT_FOUND, "UNBEKANNT", "Sendung unbekannt");
    };
    let art = if s.auftrag.etikett_format == "zpl" {
        "application/zpl"
    } else {
        "application/pdf"
    };
    ([(header::CONTENT_TYPE, art)], i.dienst.etikett(s)).into_response()
}

async fn stornieren(State(z): State<Zustand>, Path(nr): Path<String>) -> Response {
    match z.sperre().dienst.stornieren(&nr) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err("unbekannt") => problem(StatusCode::NOT_FOUND, "UNBEKANNT", "Sendung unbekannt"),
        Err(t) => problem(StatusCode::CONFLICT, "NICHT_STORNIERBAR", t),
    }
}

async fn tagesabschluss(State(z): State<Zustand>) -> Response {
    let (id, nummern, abholung) = z.sperre().dienst.tagesabschluss();
    Json(json!({ "manifest": id, "sendungen": nummern, "abholung": abholung })).into_response()
}

#[derive(Deserialize)]
struct Seit {
    seit: DateTime<Utc>,
}

async fn aenderungen(State(z): State<Zustand>, Query(q): Query<Seit>) -> Response {
    let mut i = z.sperre();
    let jetzt = i.dienst.uhr.jetzt();
    let liste: Vec<Value> = i.dienst.aenderungen(q.seit).into_iter().map(|s| json!({ "sendungsnummer": s.sendungsnummer, "referenz": s.referenz, "status": s.status, "geaendert": s.geaendert })).collect();
    Json(json!({ "stand": jetzt, "sendungen": liste })).into_response()
}

#[derive(Deserialize)]
struct RetoureAnfrage {
    kunde: Adresse,
    an: Adresse,
    referenz: String,
}

async fn retoure(State(z): State<Zustand>, Json(a): Json<RetoureAnfrage>) -> Response {
    let mut i = z.sperre();
    match i.dienst.retoure(a.kunde, a.an, &a.referenz) {
        Ok((nr, code)) => {
            let etikett = i.dienst.etikett_base64(&nr);
            (StatusCode::CREATED, Json(json!({ "sendungsnummer": nr, "abgabecode": code, "qr_inhalt": code, "etikett_base64": etikett }))).into_response()
        }
        Err(f) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "fehler": "VALIDIERUNG", "felder": f })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct Plz {
    plz: String,
}

async fn paketshops(State(z): State<Zustand>, Query(q): Query<Plz>) -> Response {
    let i = z.sperre();
    Json(json!({ "paketshops": i.dienst.orte.paketshops(&q.plz) })).into_response()
}

#[derive(Deserialize)]
struct Monat {
    monat: String,
}

async fn abrechnung(State(z): State<Zustand>, Query(q): Query<Monat>) -> Response {
    let Some((j, m)) = q
        .monat
        .split_once('-')
        .and_then(|(j, m)| Some((j.parse::<i32>().ok()?, m.parse::<u32>().ok()?)))
        .filter(|(_, m)| (1..=12).contains(m))
    else {
        return problem(StatusCode::BAD_REQUEST, "MONAT_UNGUELTIG", "Format JJJJ-MM");
    };
    let csv = z.sperre().dienst.abrechnung(j, m);
    ([(header::CONTENT_TYPE, "text/csv; charset=utf-8")], csv).into_response()
}

// ---------------------------------------------------------------- Steuer-API

#[derive(Deserialize)]
struct KundeAnfrage {
    client_id: String,
    client_secret: String,
}

async fn kunde_anlegen(State(z): State<Zustand>, Json(a): Json<KundeAnfrage>) -> Response {
    z.sperre().kunden.insert(a.client_id, a.client_secret);
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct UhrAnfrage {
    vorstellen_sekunden: Option<i64>,
    setzen: Option<DateTime<Utc>>,
}

async fn uhr(State(z): State<Zustand>, Json(a): Json<UhrAnfrage>) -> Response {
    let mut i = z.sperre();
    if let Some(s) = a.vorstellen_sekunden {
        i.dienst.uhr.vorstellen(Duration::seconds(s));
    }
    if let Some(t) = a.setzen {
        i.dienst.uhr.setzen(t);
    }
    i.dienst.verarbeiten();
    Json(json!({ "jetzt": i.dienst.uhr.jetzt() })).into_response()
}

#[derive(Deserialize)]
struct EreignisAnfrage {
    sendungsnummer: String,
    art: String,
    foto_base64: Option<String>,
}

async fn ereignis(State(z): State<Zustand>, Json(a): Json<EreignisAnfrage>) -> Response {
    match z
        .sperre()
        .dienst
        .ausloesen(&a.sendungsnummer, &a.art, a.foto_base64)
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(t) => problem(StatusCode::CONFLICT, "EREIGNIS_ABGELEHNT", t),
    }
}

#[derive(Deserialize)]
struct Nummer {
    sendungsnummer: String,
}

async fn retoure_abgegeben(State(z): State<Zustand>, Json(a): Json<Nummer>) -> Response {
    match z.sperre().dienst.retoure_abgegeben(&a.sendungsnummer) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(t) => problem(StatusCode::CONFLICT, "RETOURE_ABGELEHNT", t),
    }
}

async fn webhook_einstellen(
    State(z): State<Zustand>,
    Json(a): Json<WebhookEinstellung>,
) -> Response {
    z.sperre().dienst.webhook = a;
    StatusCode::NO_CONTENT.into_response()
}

/// Alle erzeugten Webhook-Meldungen (zum Abholen in Tests, auch ohne Zustelladresse).
async fn webhooks(State(z): State<Zustand>) -> Response {
    let mut i = z.sperre();
    i.dienst.verarbeiten();
    Json(serde_json::to_value(&i.dienst.webhooks).unwrap_or_default()).into_response()
}

#[derive(Deserialize)]
struct LimitAnfrage {
    je_minute: u32,
}

async fn limit(State(z): State<Zustand>, Json(a): Json<LimitAnfrage>) -> Response {
    z.sperre().limit_je_minute = a.je_minute;
    StatusCode::NO_CONTENT.into_response()
}

#[derive(Deserialize)]
struct StoerungAnfrage {
    anzahl: u32,
}

async fn stoerung(State(z): State<Zustand>, Json(a): Json<StoerungAnfrage>) -> Response {
    let mut i = z.sperre();
    i.stoerungen += a.anzahl;
    Json(json!({ "ausstehend": i.stoerungen })).into_response()
}

// ---------------------------------------------------------------- Webhook-Zustellung

/// Offene Meldungen, die an die eingestellte Adresse geschickt werden sollen.
pub fn offene_webhooks(z: &Zustand) -> (Option<String>, Vec<Webhook>) {
    let mut i = z.sperre();
    i.dienst.verarbeiten();
    let url = i.dienst.webhook.url.clone();
    (
        url,
        i.dienst
            .webhooks
            .iter()
            .filter(|w| !w.zugestellt)
            .cloned()
            .collect(),
    )
}

pub fn als_zugestellt(z: &Zustand, nr: u64) {
    if let Some(w) = z.sperre().dienst.webhooks.iter_mut().find(|w| w.nr == nr) {
        w.zugestellt = true;
    }
}

/// Schickt eine Meldung per HTTP/1.1 an eine `http://`-Adresse (ohne TLS; für lokale Tests).
/// Kopf `X-Signatur: t=…,sha256=…` (HMAC-SHA256 über `"{t}.{körper}"`).
pub async fn zustellen(url: &str, w: &Webhook) -> std::io::Result<bool> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| std::io::Error::other("nur http:// wird unterstützt"))?;
    let (wirt, pfad) = rest
        .split_once('/')
        .map(|(w, p)| (w, format!("/{p}")))
        .unwrap_or((rest, "/".into()));
    let mut s = tokio::net::TcpStream::connect(wirt).await?;
    let anfrage = format!(
        "POST {pfad} HTTP/1.1\r\nHost: {wirt}\r\nContent-Type: application/json\r\nX-Signatur: {}\r\nX-Meldung: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        w.signatur,
        w.nr,
        w.koerper.len(),
        w.koerper
    );
    s.write_all(anfrage.as_bytes()).await?;
    let mut antwort = vec![0u8; 64];
    let n = s.read(&mut antwort).await?;
    let zeile = String::from_utf8_lossy(&antwort[..n]);
    Ok(zeile
        .split_whitespace()
        .nth(1)
        .is_some_and(|c| c.starts_with('2')))
}
