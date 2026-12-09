//! Simulierte Uhr auf Basis von `jiff` (für neue Simulatoren; `chrono` ist laut
//! RustSec nicht mehr gepflegt, RUSTSEC-2026-0543). Gleiche Regeln wie [`crate::Uhr`]:
//! läuft mit der echten Zeit oder steht fest, wird nur vorwärts gestellt.

use jiff::{SignedDuration, Timestamp};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct Zustand {
    fest: Option<Timestamp>,
    versatz: SignedDuration,
}

/// Teilbare Uhr; Klone sehen dieselbe Zeit.
#[derive(Clone, Debug)]
pub struct Zeit(Arc<Mutex<Zustand>>);

impl Zeit {
    pub fn echt() -> Self {
        Zeit(Arc::new(Mutex::new(Zustand {
            fest: None,
            versatz: SignedDuration::ZERO,
        })))
    }

    pub fn fest(t: Timestamp) -> Self {
        Zeit(Arc::new(Mutex::new(Zustand {
            fest: Some(t),
            versatz: SignedDuration::ZERO,
        })))
    }

    /// Aus der Umgebungsvariablen `name` (RFC 3339), sonst echte Zeit.
    pub fn aus_umgebung(name: &str) -> Result<Self, String> {
        match std::env::var(name) {
            Ok(s) => Ok(Self::fest(s.parse().map_err(|e| format!("{name}: {e}"))?)),
            Err(_) => Ok(Self::echt()),
        }
    }

    fn sperre(&self) -> std::sync::MutexGuard<'_, Zustand> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn jetzt(&self) -> Timestamp {
        let z = self.sperre();
        z.fest
            .unwrap_or_else(Timestamp::now)
            .checked_add(z.versatz)
            .unwrap_or(Timestamp::MAX)
    }

    /// Stellt die Uhr um `sekunden` vor; negative Werte werden ignoriert.
    pub fn vorstellen(&self, sekunden: i64) {
        if sekunden > 0 {
            let mut z = self.sperre();
            z.versatz = z
                .versatz
                .saturating_add(SignedDuration::from_secs(sekunden));
        }
    }

    /// Setzt auf einen späteren Zeitpunkt; frühere werden ignoriert.
    pub fn setzen(&self, auf: Timestamp) {
        let d = auf.as_second() - self.jetzt().as_second();
        self.vorstellen(d);
    }
}

/// Steuerbefehl für die Uhr (`POST /steuer/uhr`).
#[derive(Debug, Clone, serde::Deserialize)]
pub struct UhrBefehl {
    pub setzen: Option<String>,
    pub vorstellen_sekunden: Option<i64>,
}

impl UhrBefehl {
    pub fn anwenden(&self, z: &Zeit) -> Result<(), String> {
        if let Some(s) = &self.setzen {
            z.setzen(s.parse().map_err(|e| format!("setzen: {e}"))?);
        }
        if let Some(n) = self.vorstellen_sekunden {
            z.vorstellen(n);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nur_vorwaerts() {
        let t: Timestamp = "2027-01-04T00:00:00Z".parse().unwrap();
        let z = Zeit::fest(t);
        z.vorstellen(-10);
        assert_eq!(z.jetzt(), t);
        z.vorstellen(60);
        assert_eq!(z.jetzt().as_second(), t.as_second() + 60);
        z.setzen(t);
        assert_eq!(z.jetzt().as_second(), t.as_second() + 60);
    }
}
