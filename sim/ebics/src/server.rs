//! HTTP-Dienst der virtuellen Bank.
//!
//! * `POST /ebics` – EBICS-Endpunkt (XML)
//! * `POST /vop/v1/payee-verifications` – Empfängerüberprüfung (JSON)
//! * `/steuer/...` – Steuer-API für Tests (Teilnehmer, Konten, Zahlungseingänge, Rückgaben, Uhr, Störungen)
//! * `GET /gesund` – Lebenszeichen

use crate::bank::{Bank, Stoerung};
use crate::ebics::Status;
use axum::extract::Request;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sim_kern::{Cent, iban};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Zustand {
    pub bank: Arc<Mutex<Bank>>,
    /// Wenn gesetzt, verlangt die Steuer-API den Kopf `x-steuer-token`.
    pub steuer_token: Option<String>,
}

impl Zustand {
    pub fn neu(bank: Bank, steuer_token: Option<String>) -> Self {
        Zustand {
            bank: Arc::new(Mutex::new(bank)),
            steuer_token,
        }
    }
    fn bank(&self) -> std::sync::MutexGuard<'_, Bank> {
        self.bank.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn router(z: Zustand) -> Router {
    let steuerung = Router::new()
        .route("/steuer/teilnehmer", post(teilnehmer))
        .route("/steuer/teilnehmer/freischalten", post(freischalten))
        .route("/steuer/konto", post(konto))
        .route("/steuer/konto/{iban}", get(konto_lesen))
        .route("/steuer/fremdkonto", post(fremdkonto))
        .route("/steuer/eingang", post(eingang))
        .route("/steuer/regel", post(regel))
        .route("/steuer/b2b-mandat", post(b2b_mandat))
        .route("/steuer/widerspruch", post(widerspruch))
        .route("/steuer/uhr", post(uhr))
        .route("/steuer/stoerung", post(stoerung))
        .route("/steuer/dokumente", get(dokumente))
        .route_layer(middleware::from_fn_with_state(z.clone(), darf));
    Router::new()
        .route("/gesund", get(|| async { "ok" }))
        .route("/ebics", post(ebics))
        .route("/vop/v1/payee-verifications", post(vop))
        .merge(steuerung)
        .with_state(z)
}

fn xml(text: String) -> Response {
    ([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], text).into_response()
}

async fn ebics(State(z): State<Zustand>, koerper: String) -> Response {
    let mut bank = z.bank();
    match bank.stoerungen.pop_front() {
        Some(Stoerung::Intern) => xml(crate::ebics_fehler_intern()),
        Some(Stoerung::Zeitueberschreitung) => {
            let _ = bank.ebics(&koerper);
            (StatusCode::GATEWAY_TIMEOUT, "").into_response()
        }
        Some(Stoerung::DefektesXml) => {
            let a = bank.ebics(&koerper);
            let halb = a.len() / 2;
            let mut ende = halb;
            while !a.is_char_boundary(ende) {
                ende -= 1;
            }
            xml(a[..ende].to_string())
        }
        None => xml(bank.ebics(&koerper)),
    }
}

#[derive(Deserialize)]
struct VopAnfrage {
    iban: String,
    name: String,
}

async fn vop(State(z): State<Zustand>, Json(a): Json<VopAnfrage>) -> Json<Value> {
    let (ergebnis, name) = z.bank().empfaengerpruefung(&a.iban, &a.name);
    Json(json!({ "result": ergebnis, "matchedName": name }))
}

/// Prüft den Kopf `x-steuer-token`, bevor der Körper gelesen wird.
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

fn fehler(text: impl Into<String>) -> Response {
    (StatusCode::CONFLICT, Json(json!({ "fehler": text.into() }))).into_response()
}

#[derive(Deserialize)]
struct TeilnehmerAnfrage {
    partner: String,
    user: String,
    #[serde(default)]
    name: String,
}

async fn teilnehmer(State(z): State<Zustand>, Json(a): Json<TeilnehmerAnfrage>) -> Response {
    z.bank().teilnehmer.insert(
        (a.partner.clone(), a.user.clone()),
        crate::ebics::Teilnehmer::neu(&a.partner, &a.user, &a.name),
    );
    Json(json!({ "status": "Neu" })).into_response()
}

async fn freischalten(State(z): State<Zustand>, Json(a): Json<TeilnehmerAnfrage>) -> Response {
    let mut b = z.bank();
    match b.teilnehmer.get_mut(&(a.partner, a.user)) {
        Some(t) if t.status == Status::Eingereicht => {
            t.status = Status::Bereit;
            Json(json!({ "status": "Bereit" })).into_response()
        }
        Some(t) => fehler(format!(
            "Status {:?}: INI und HIA müssen vorliegen",
            t.status
        )),
        None => (StatusCode::NOT_FOUND, "Teilnehmer unbekannt").into_response(),
    }
}

#[derive(Deserialize)]
struct KontoAnfrage {
    iban: String,
    inhaber: String,
    partner: Option<String>,
    #[serde(default)]
    saldo_cent: Cent,
    #[serde(default)]
    kreditrahmen_cent: Cent,
}

async fn konto(State(z): State<Zustand>, Json(a): Json<KontoAnfrage>) -> Response {
    match z.bank().konto_anlegen(
        &a.iban,
        &a.inhaber,
        a.partner.as_deref(),
        a.saldo_cent,
        a.kreditrahmen_cent,
    ) {
        Ok(()) => Json(json!({ "iban": iban::normalisieren(&a.iban) })).into_response(),
        Err(e) => fehler(e),
    }
}

async fn konto_lesen(State(z): State<Zustand>, Path(i): Path<String>) -> Response {
    let mut b = z.bank();
    b.verarbeiten();
    match b.konten.get(&iban::normalisieren(&i)) {
        Some(k) => Json(serde_json::to_value(k).unwrap_or_default()).into_response(),
        None => (StatusCode::NOT_FOUND, "Konto unbekannt").into_response(),
    }
}

#[derive(Deserialize)]
struct FremdAnfrage {
    iban: String,
    name: String,
    #[serde(default)]
    geschlossen: bool,
    deckung_cent: Option<Cent>,
}

async fn fremdkonto(State(z): State<Zustand>, Json(a): Json<FremdAnfrage>) -> Response {
    match z
        .bank()
        .fremdkonto(&a.iban, &a.name, a.geschlossen, a.deckung_cent)
    {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => fehler(e),
    }
}

#[derive(Deserialize)]
struct EingangAnfrage {
    an_iban: String,
    betrag_cent: Cent,
    von_name: String,
    von_iban: String,
    #[serde(default)]
    zweck: String,
    #[serde(default)]
    end_to_end: String,
}

async fn eingang(State(z): State<Zustand>, Json(a): Json<EingangAnfrage>) -> Response {
    match z.bank().eingang(
        &a.an_iban,
        a.betrag_cent,
        &a.von_name,
        &a.von_iban,
        &a.zweck,
        &a.end_to_end,
    ) {
        Ok(b) => Json(json!({ "referenz": b.referenz })).into_response(),
        Err(e) => fehler(e),
    }
}

#[derive(Deserialize)]
struct RegelAnfrage {
    iban: String,
    grund: String,
    #[serde(default = "zwei")]
    geschaeftstage: u32,
}

fn zwei() -> u32 {
    2
}

async fn regel(State(z): State<Zustand>, Json(a): Json<RegelAnfrage>) -> Response {
    z.bank()
        .regeln
        .insert(iban::normalisieren(&a.iban), (a.grund, a.geschaeftstage));
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct MandatAnfrage {
    iban: String,
    mandat: String,
}

async fn b2b_mandat(State(z): State<Zustand>, Json(a): Json<MandatAnfrage>) -> Response {
    z.bank()
        .b2b_mandate
        .insert((iban::normalisieren(&a.iban), a.mandat));
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct WiderspruchAnfrage {
    end_to_end: String,
}

async fn widerspruch(State(z): State<Zustand>, Json(a): Json<WiderspruchAnfrage>) -> Response {
    match z.bank().widerspruch(&a.end_to_end) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => fehler(e),
    }
}

#[derive(Deserialize)]
struct UhrAnfrage {
    vorstellen_sekunden: Option<i64>,
    setzen: Option<DateTime<Utc>>,
}

async fn uhr(State(z): State<Zustand>, Json(a): Json<UhrAnfrage>) -> Response {
    let mut b = z.bank();
    if let Some(s) = a.vorstellen_sekunden {
        b.uhr.vorstellen(Duration::seconds(s));
    }
    if let Some(t) = a.setzen {
        b.uhr.setzen(t);
    }
    b.verarbeiten();
    Json(json!({ "jetzt": b.uhr.jetzt() })).into_response()
}

#[derive(Deserialize)]
struct StoerungAnfrage {
    art: Stoerung,
    #[serde(default = "eins")]
    anzahl: usize,
}

fn eins() -> usize {
    1
}

async fn stoerung(State(z): State<Zustand>, Json(a): Json<StoerungAnfrage>) -> Response {
    let mut b = z.bank();
    for _ in 0..a.anzahl {
        b.stoerungen.push_back(a.art);
    }
    Json(json!({ "ausstehend": b.stoerungen.len() })).into_response()
}

async fn dokumente(State(z): State<Zustand>) -> Response {
    let mut b = z.bank();
    b.verarbeiten();
    Json(serde_json::to_value(&b.dokumente).unwrap_or_default()).into_response()
}
