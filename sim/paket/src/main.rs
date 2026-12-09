//! Startet den virtuellen Paketdienst.
//!
//! Umgebungsvariablen:
//! * `PAKETSIM_ADRESSE` (Standard `127.0.0.1:8091`)
//! * `PAKETSIM_UHR_START` – RFC-3339-Zeitpunkt, auf dem die Uhr steht (sonst echte Zeit)
//! * `PAKETSIM_STEUER_TOKEN` – schützt die Steuer-API
//! * `PAKETSIM_KUNDE` – `client_id:client_secret` eines vorab angelegten Kunden
//! * `PAKETSIM_PLZ_CSV` – zusätzliche PLZ-Liste zum eingebauten Auszug

use paket_sim::dienst::Paketdienst;
use paket_sim::orte::Orte;
use paket_sim::server::{Zustand, als_zugestellt, offene_webhooks, router, zustellen};
use sim_kern::Uhr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let adresse = std::env::var("PAKETSIM_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8091".into());
    let uhr = match std::env::var("PAKETSIM_UHR_START") {
        Ok(s) => Uhr::fest(chrono::DateTime::parse_from_rfc3339(&s)?.with_timezone(&chrono::Utc)),
        Err(_) => Uhr::echt(),
    };
    let mut orte = Orte::eingebaut();
    if let Ok(pfad) = std::env::var("PAKETSIM_PLZ_CSV") {
        orte.laden(&std::fs::read_to_string(pfad)?);
    }
    let z = Zustand::neu(
        Paketdienst::neu(uhr, orte),
        std::env::var("PAKETSIM_STEUER_TOKEN").ok(),
    );
    if let Ok(k) = std::env::var("PAKETSIM_KUNDE")
        && let Some((id, geheim)) = k.split_once(':')
    {
        z.sperre().kunden.insert(id.into(), geheim.into());
    }
    // Webhooks im Hintergrund zustellen; bei Fehler beim nächsten Durchlauf erneut (wie echte Dienste).
    let zz = z.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            let (url, offen) = offene_webhooks(&zz);
            let Some(url) = url else { continue };
            for w in offen {
                if let Ok(true) = zustellen(&url, &w).await {
                    als_zugestellt(&zz, w.nr);
                }
            }
        }
    });
    let lauscher = tokio::net::TcpListener::bind(&adresse).await?;
    eprintln!("virtueller Paketdienst lauscht auf {adresse}");
    axum::serve(lauscher, router(z)).await?;
    Ok(())
}
