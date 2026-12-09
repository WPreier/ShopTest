//! Startet die virtuelle Bank.
//!
//! Umgebungsvariablen:
//! * `PPCSIM_ADRESSE` (Standard `127.0.0.1:8090`)
//! * `PPCSIM_HOST_ID` (Standard `PPCSIM`)
//! * `PPCSIM_SCHLUESSEL_BITS` (Standard 2048)
//! * `PPCSIM_UHR_START` – RFC-3339-Zeitpunkt, auf dem die Uhr steht (sonst echte Zeit)
//! * `PPCSIM_STEUER_TOKEN` – schützt die Steuer-API

use ebics_sim::bank::{Bank, Einstellungen};
use ebics_sim::server::{Zustand, router};
use sim_kern::Uhr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let adresse = std::env::var("PPCSIM_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8090".into());
    let mut einst = Einstellungen::default();
    if let Ok(h) = std::env::var("PPCSIM_HOST_ID") {
        einst.host_id = h;
    }
    let bits = std::env::var("PPCSIM_SCHLUESSEL_BITS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(2048);
    let uhr = match std::env::var("PPCSIM_UHR_START") {
        Ok(s) => Uhr::fest(chrono::DateTime::parse_from_rfc3339(&s)?.with_timezone(&chrono::Utc)),
        Err(_) => Uhr::echt(),
    };
    let token = std::env::var("PPCSIM_STEUER_TOKEN").ok();
    let bank = Bank::neu(uhr, einst, bits);
    let app = router(Zustand::neu(bank, token));
    let lauscher = tokio::net::TcpListener::bind(&adresse).await?;
    eprintln!("virtuelle Bank lauscht auf {adresse}");
    axum::serve(lauscher, app).await?;
    Ok(())
}
