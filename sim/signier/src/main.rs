//! Startet den virtuellen Signierdienst.
//!
//! Umgebungsvariablen:
//! * `SIGNIERSIM_ADRESSE` (Standard `127.0.0.1:8094`)
//! * `SIGNIERSIM_SCHLUESSEL_ID` (Standard `journal-sim-1`)
//! * `SIGNIERSIM_CLIENT` – `id:geheimnis_hex` eines Clients mit Zweck journal
//! * `SIGNIERSIM_OEFFENTLICH_DATEI` – schreibt die öffentlichen Schlüssel beim Start in diese Datei
//! * `SIGNIERSIM_UHR_START`, `SIGNIERSIM_STEUER_TOKEN`

use signier_sim::server::{Zustand, router};
use signier_sim::{Client, Dienst};
use sim_kern::zeit::Zeit;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let adresse = std::env::var("SIGNIERSIM_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8094".into());
    let id = std::env::var("SIGNIERSIM_SCHLUESSEL_ID").unwrap_or_else(|_| "journal-sim-1".into());
    let mut d = Dienst::neu(&id);
    if let Ok(c) = std::env::var("SIGNIERSIM_CLIENT")
        && let Some((cid, g)) = c.split_once(':')
    {
        d.client(Client {
            id: cid.into(),
            geheimnis_hex: g.into(),
            zwecke: vec!["journal".into()],
        })?;
    }
    if let Ok(p) = std::env::var("SIGNIERSIM_OEFFENTLICH_DATEI") {
        std::fs::write(p, serde_json::to_string_pretty(&d.oeffentlich())?)?;
    }
    let z = Zustand::neu(
        d,
        Zeit::aus_umgebung("SIGNIERSIM_UHR_START")?,
        std::env::var("SIGNIERSIM_STEUER_TOKEN").ok(),
    );
    let lauscher = tokio::net::TcpListener::bind(&adresse).await?;
    eprintln!("virtueller Signierdienst lauscht auf {adresse}");
    axum::serve(lauscher, router(z)).await?;
    Ok(())
}
