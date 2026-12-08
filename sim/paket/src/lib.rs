//! Virtueller Paketdienst für PPCShop (Szenarien SIM-11 bis SIM-16, IF-08).
//!
//! * [`dienst`]: Sendungen, Prüfungen, Statuslauf, Ausnahmen, Retouren, Abrechnung, Webhooks
//! * [`etikett`]: Code 128, PDF A6, ZPL
//! * [`orte`]: Postleitzahlen und Paketshops
//! * [`server`]: REST-Schnittstelle mit Token, Ratenbegrenzung, Idempotenz und Steuer-API

pub mod dienst;
pub mod etikett;
pub mod orte;
pub mod server;
