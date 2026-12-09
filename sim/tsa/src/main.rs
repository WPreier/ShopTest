//! Startet den virtuellen Zeitstempeldienst.
//!
//! Umgebungsvariablen:
//! * `TSASIM_ADRESSE` (Standard `127.0.0.1:8092`)
//! * `TSASIM_UHR_START` – RFC-3339-Zeitpunkt, auf dem die Uhr steht (sonst echte Zeit)
//! * `TSASIM_STEUER_TOKEN` – schützt die Steuer-API
//! * `TSASIM_ANKER_DATEI` – schreibt das Wurzelzertifikat (PEM) beim Start in diese Datei

use sim_kern::zeit::Zeit;
use tsa_sim::Tsa;
use tsa_sim::server::{Zustand, router};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let adresse = std::env::var("TSASIM_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8092".into());
    let zeit = Zeit::aus_umgebung("TSASIM_UHR_START")?;
    let tsa = Tsa::neu()?;
    if let Ok(p) = std::env::var("TSASIM_ANKER_DATEI") {
        std::fs::write(p, tsa.anker_pem()?)?;
    }
    let z = Zustand::neu(tsa, zeit, std::env::var("TSASIM_STEUER_TOKEN").ok());
    let lauscher = tokio::net::TcpListener::bind(&adresse).await?;
    eprintln!("virtueller Zeitstempeldienst lauscht auf {adresse}");
    axum::serve(lauscher, router(z)).await?;
    Ok(())
}
