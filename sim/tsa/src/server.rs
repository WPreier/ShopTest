//! HTTP-Schnittstelle des virtuellen Zeitstempeldienstes.
//!
//! * `POST /tsa` – `Content-Type: application/timestamp-query` → `application/timestamp-reply` (RFC 3161 Abschnitt 3.4)
//! * `GET /steuer/anker.pem` – Wurzelzertifikat der Test-CA (Vertrauensanker für den Shop)
//! * `POST /steuer/uhr` – `{"setzen": "…"}` oder `{"vorstellen_sekunden": n}`
//! * `POST /steuer/stoerung` – `{"art": "ablehnen|falscher_hash|falsche_nonce|fremder_schluessel|intern|verzoegern", "anzahl": n, "verzoegerung_ms": n}`
//! * `GET /steuer/protokoll` – ausgestellte Stempel
//!
//! Steuer-API mit Kopf `x-steuer-token`, wenn `TSASIM_STEUER_TOKEN` gesetzt ist.

use crate::{Antwort, Stoerung, Tsa};
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sim_kern::zeit::{UhrBefehl, Zeit};
use std::sync::{Arc, Mutex};

/// Größte Anfrage (eine TimeStampReq hat wenige hundert Bytes).
const ANFRAGE_MAX: usize = 16 * 1024;

#[derive(Clone)]
pub struct Zustand {
    pub tsa: Arc<Mutex<Tsa>>,
    pub zeit: Zeit,
    pub steuer_token: Option<String>,
}

impl Zustand {
    pub fn neu(tsa: Tsa, zeit: Zeit, steuer_token: Option<String>) -> Self {
        Zustand {
            tsa: Arc::new(Mutex::new(tsa)),
            zeit,
            steuer_token,
        }
    }
    pub fn sperre(&self) -> std::sync::MutexGuard<'_, Tsa> {
        self.tsa.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(z: Zustand) -> Router {
    let steuer = Router::new()
        .route("/steuer/anker.pem", get(anker))
        .route("/steuer/uhr", post(uhr))
        .route("/steuer/stoerung", post(stoerung))
        .route("/steuer/protokoll", get(protokoll))
        .layer(middleware::from_fn_with_state(z.clone(), steuer_schutz));
    Router::new()
        .route("/tsa", post(stempel))
        .merge(steuer)
        .with_state(z)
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

async fn stempel(State(z): State<Zustand>, kopf: HeaderMap, koerper: Bytes) -> Response {
    let ct = kopf
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ct != "application/timestamp-query" {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "application/timestamp-query erwartet",
        )
            .into_response();
    }
    if koerper.len() > ANFRAGE_MAX {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let jetzt = z.zeit.jetzt();
    let a = z.sperre().beantworten(&koerper, jetzt);
    let antwort =
        |b: Vec<u8>| ([(header::CONTENT_TYPE, "application/timestamp-reply")], b).into_response();
    match a {
        Antwort::Ok(b) => antwort(b),
        Antwort::Intern => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Antwort::Verzoegert(d, b) => {
            tokio::time::sleep(d).await;
            antwort(b)
        }
    }
}

async fn anker(State(z): State<Zustand>) -> Response {
    match z.sperre().anker_pem() {
        Ok(p) => ([(header::CONTENT_TYPE, "application/x-pem-file")], p).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
    }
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
    #[serde(default)]
    verzoegerung_ms: u64,
}

fn eins() -> u32 {
    1
}

async fn stoerung(State(z): State<Zustand>, Json(b): Json<StoerungBefehl>) -> StatusCode {
    let mut t = z.sperre();
    t.stoerung = (b.anzahl > 0).then_some((b.art, b.anzahl));
    t.verzoegerung_ms = b.verzoegerung_ms;
    StatusCode::NO_CONTENT
}

async fn protokoll(State(z): State<Zustand>) -> Response {
    Json(z.sperre().protokoll.clone()).into_response()
}
