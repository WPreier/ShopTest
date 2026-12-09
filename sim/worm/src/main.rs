//! Startet den virtuellen WORM-Speicher.
//!
//! Umgebungsvariablen:
//! * `WORMSIM_ADRESSE` (Standard `127.0.0.1:8093`)
//! * `WORMSIM_UHR_START` – RFC-3339-Zeitpunkt, auf dem die Uhr steht (sonst echte Zeit)
//! * `WORMSIM_STEUER_TOKEN` – schützt die Steuer-API
//! * `WORMSIM_ZUGANG` – `id:geheimnis` eines vorab angelegten Zugangs
//! * `WORMSIM_BUCKET` – Name eines vorab angelegten Buckets mit Objektsperre

use sim_kern::zeit::Zeit;
use worm_sim::server::{Zustand, router};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let adresse = std::env::var("WORMSIM_ADRESSE").unwrap_or_else(|_| "127.0.0.1:8093".into());
    let z = Zustand::neu(
        Zeit::aus_umgebung("WORMSIM_UHR_START")?,
        std::env::var("WORMSIM_STEUER_TOKEN").ok(),
    );
    if let Ok(k) = std::env::var("WORMSIM_ZUGANG")
        && let Some((id, g)) = k.split_once(':')
    {
        z.sperre().zugaenge.insert(id.into(), g.into());
    }
    if let Ok(b) = std::env::var("WORMSIM_BUCKET") {
        z.sperre().buckets.insert(
            b,
            worm_sim::s3::Bucket {
                objektsperre: true,
                objekte: Default::default(),
            },
        );
    }
    let lauscher = tokio::net::TcpListener::bind(&adresse).await?;
    eprintln!("virtueller WORM-Speicher lauscht auf {adresse}");
    axum::serve(lauscher, router(z)).await?;
    Ok(())
}
