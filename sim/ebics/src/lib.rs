//! Virtuelle Bank für PPCShop (Szenarien SIM-01 bis SIM-10, IF-03, IF-04).
//!
//! * [`bank`]: Konten, Einreichung, Ausführung, Einzug, Rückgaben, Auszüge
//! * [`ebics`]: EBICS 3.0 (H005) auf der Bankseite
//! * [`kunde`]: EBICS auf der Kundenseite (für Tests und als Referenz für `ppc-bank`)
//! * [`iso`]: pain.001, pain.008, pain.002, camt.052/053/054
//! * [`server`]: HTTP-Dienst mit EBICS-Endpunkt, Empfängerüberprüfung und Steuer-API

pub mod bank;
pub mod codes;
pub mod ebics;
pub mod iso;
pub mod kunde;
pub mod server;

/// Antwort bei eingeschalteter Störung „intern“.
pub(crate) fn ebics_fehler_intern() -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsResponse xmlns=\"{}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\"><static/><mutable><ReturnCode>{}</ReturnCode><ReportText>[{}]</ReportText></mutable></header><AuthSignature/><body><ReturnCode authenticate=\"true\">{}</ReturnCode></body></ebicsResponse>",
        ebics::NS,
        codes::INTERNAL_ERROR.nummer(),
        codes::INTERNAL_ERROR.text(),
        codes::INTERNAL_ERROR.nummer()
    )
}
