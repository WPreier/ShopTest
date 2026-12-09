//! HTTP-Schnittstelle des virtuellen Signierdienstes.
//!
//! Dienst (Protokoll v1): `GET /v1/gesund`, `GET /v1/schluessel`, `POST /v1/journal-siegel`.
//!
//! Steuer-API (Kopf `x-steuer-token`, wenn `SIGNIERSIM_STEUER_TOKEN` gesetzt):
//! * `GET /steuer/schluessel` – öffentliche Schlüssel (Datei `<id>.oeffentlich.json` für den Shop)
//! * `POST /steuer/client` – `{"id", "geheimnis_hex", "zwecke": ["journal"]}`
//! * `POST /steuer/uhr`, `POST /steuer/stoerung` (`intern|verzoegern|falsche_signatur|anderer_koerper|ablehnen`)
//! * `GET /steuer/protokoll`

use crate::{Client, Dienst, Stoerung};
use axum::body::{Bytes, to_bytes};
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use sim_kern::zeit::{UhrBefehl, Zeit};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Zustand {
    pub dienst: Arc<Mutex<Dienst>>,
    pub zeit: Zeit,
    pub steuer_token: Option<String>,
}

impl Zustand {
    pub fn neu(d: Dienst, zeit: Zeit, steuer_token: Option<String>) -> Self {
        Zustand {
            dienst: Arc::new(Mutex::new(d)),
            zeit,
            steuer_token,
        }
    }
    pub fn sperre(&self) -> std::sync::MutexGuard<'_, Dienst> {
        self.dienst.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(z: Zustand) -> Router {
    let steuer = Router::new()
        .route("/steuer/schluessel", get(schluessel))
        .route("/steuer/client", post(client))
        .route("/steuer/uhr", post(uhr))
        .route("/steuer/stoerung", post(stoerung))
        .route("/steuer/protokoll", get(protokoll))
        .layer(middleware::from_fn_with_state(z.clone(), steuer_schutz));
    Router::new().merge(steuer).fallback(dienst).with_state(z)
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

async fn dienst(State(z): State<Zustand>, anfrage: Request) -> Response {
    let methode = anfrage.method().as_str().to_string();
    let pfad = anfrage.uri().path().to_string();
    let kopf: Vec<(String, String)> = anfrage
        .headers()
        .iter()
        .map(|(n, w)| (n.as_str().to_string(), w.to_str().unwrap_or("").to_string()))
        .collect();
    let koerper: Bytes = match to_bytes(anfrage.into_body(), 64 * 1024).await {
        Ok(b) => b,
        Err(_) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
    };
    let k = |n: &str| {
        kopf.iter()
            .find(|(a, _)| a.eq_ignore_ascii_case(n))
            .map(|(_, w)| w.clone())
    };
    let a = z
        .sperre()
        .bearbeiten(&methode, &pfad, &k, &koerper, z.zeit.jetzt().as_second());
    if a.verzoegerung_ms > 0 {
        tokio::time::sleep(std::time::Duration::from_millis(a.verzoegerung_ms)).await;
    }
    (
        StatusCode::from_u16(a.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        [(header::CONTENT_TYPE, "application/json")],
        a.koerper,
    )
        .into_response()
}

async fn schluessel(State(z): State<Zustand>) -> Response {
    Json(z.sperre().oeffentlich()).into_response()
}

async fn client(State(z): State<Zustand>, Json(c): Json<Client>) -> Response {
    match z.sperre().client(c) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, e).into_response(),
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
    let mut d = z.sperre();
    d.stoerung = (b.anzahl > 0).then_some((b.art, b.anzahl));
    d.verzoegerung_ms = b.verzoegerung_ms;
    StatusCode::NO_CONTENT
}

async fn protokoll(State(z): State<Zustand>) -> Response {
    Json(z.sperre().protokoll.clone()).into_response()
}
