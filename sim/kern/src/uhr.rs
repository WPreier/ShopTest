//! Simulierte Uhr. Läuft mit der echten Zeit mit und kann für Tests vorgestellt oder fest gesetzt werden.
//!
//! Seit 0.3.0 auf `jiff` statt `chrono` (RUSTSEC-2026-0543: chrono nicht mehr gepflegt).

use crate::{Datum, Zeitpunkt};
use jiff::SignedDuration;
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct Zustand {
    /// Fest gesetzte Zeit (Tests) oder `None` = echte Zeit plus Versatz.
    fest: Option<Zeitpunkt>,
    versatz: SignedDuration,
}

/// Teilbare Uhr; Klone sehen dieselbe Zeit.
#[derive(Clone, Debug)]
pub struct Uhr(Arc<Mutex<Zustand>>);

impl Uhr {
    /// Uhr, die mit der echten Zeit läuft.
    pub fn echt() -> Self {
        Uhr(Arc::new(Mutex::new(Zustand { fest: None, versatz: SignedDuration::ZERO })))
    }

    /// Uhr, die auf einem Zeitpunkt steht, bis sie vorgestellt wird.
    pub fn fest(zeit: Zeitpunkt) -> Self {
        Uhr(Arc::new(Mutex::new(Zustand { fest: Some(zeit), versatz: SignedDuration::ZERO })))
    }

    fn sperre(&self) -> std::sync::MutexGuard<'_, Zustand> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Aktuelle simulierte Zeit.
    pub fn jetzt(&self) -> Zeitpunkt {
        let z = self.sperre();
        z.fest.unwrap_or_else(Zeitpunkt::now).checked_add(z.versatz).unwrap_or(Zeitpunkt::MAX)
    }

    /// Aktuelles Datum in Wien.
    pub fn heute(&self) -> Datum {
        crate::tag_von(self.jetzt())
    }

    /// Stellt die Uhr vor. Zurückstellen ist nicht erlaubt (Fristen dürfen nicht rückwärts laufen).
    pub fn vorstellen(&self, um: SignedDuration) {
        if um.is_positive() {
            let mut z = self.sperre();
            z.versatz = z.versatz.saturating_add(um);
        }
    }

    /// Setzt die Uhr auf einen späteren Zeitpunkt. Frühere Zeitpunkte werden ignoriert.
    pub fn setzen(&self, auf: Zeitpunkt) {
        let jetzt = self.jetzt();
        if auf > jetzt {
            self.vorstellen(auf.duration_since(jetzt));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vorstellen_und_setzen() {
        let start: Zeitpunkt = "2026-12-08T10:00:00Z".parse().unwrap();
        let u = Uhr::fest(start);
        let k = u.clone();
        u.vorstellen(SignedDuration::from_hours(2));
        assert_eq!(k.jetzt(), start + SignedDuration::from_hours(2));
        u.setzen(start); // rückwärts: ignoriert
        assert_eq!(u.jetzt(), start + SignedDuration::from_hours(2));
        u.vorstellen(SignedDuration::from_hours(-5)); // negativ: ignoriert
        assert_eq!(u.jetzt(), start + SignedDuration::from_hours(2));
        // Wiener Datum: 23:30 UTC am 8.12. ist in Wien schon der 9.12.
        let spaet = Uhr::fest("2026-12-08T23:30:00Z".parse().unwrap());
        assert_eq!(spaet.heute(), crate::datum(2026, 12, 9));
    }
}
