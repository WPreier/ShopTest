//! Simulierte Uhr. Läuft mit der echten Zeit mit und kann für Tests vorgestellt oder fest gesetzt werden.

use chrono::{DateTime, Duration, NaiveDate, Utc};
use std::sync::{Arc, Mutex};

#[derive(Debug)]
struct Zustand {
    /// Fest gesetzte Zeit (Tests) oder `None` = echte Zeit plus Versatz.
    fest: Option<DateTime<Utc>>,
    versatz: Duration,
}

/// Teilbare Uhr; Klone sehen dieselbe Zeit.
#[derive(Clone, Debug)]
pub struct Uhr(Arc<Mutex<Zustand>>);

impl Uhr {
    /// Uhr, die mit der echten Zeit läuft.
    pub fn echt() -> Self {
        Uhr(Arc::new(Mutex::new(Zustand {
            fest: None,
            versatz: Duration::zero(),
        })))
    }

    /// Uhr, die auf einem Zeitpunkt steht, bis sie vorgestellt wird.
    pub fn fest(zeit: DateTime<Utc>) -> Self {
        Uhr(Arc::new(Mutex::new(Zustand {
            fest: Some(zeit),
            versatz: Duration::zero(),
        })))
    }

    fn sperre(&self) -> std::sync::MutexGuard<'_, Zustand> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Aktuelle simulierte Zeit.
    pub fn jetzt(&self) -> DateTime<Utc> {
        let z = self.sperre();
        z.fest.unwrap_or_else(Utc::now) + z.versatz
    }

    /// Aktuelles Datum in Wien.
    pub fn heute(&self) -> NaiveDate {
        self.jetzt().with_timezone(&crate::ZONE).date_naive()
    }

    /// Stellt die Uhr vor. Zurückstellen ist nicht erlaubt (Fristen dürfen nicht rückwärts laufen).
    pub fn vorstellen(&self, um: Duration) {
        if um > Duration::zero() {
            self.sperre().versatz += um;
        }
    }

    /// Setzt die Uhr auf einen späteren Zeitpunkt. Frühere Zeitpunkte werden ignoriert.
    pub fn setzen(&self, auf: DateTime<Utc>) {
        let jetzt = self.jetzt();
        if auf > jetzt {
            self.vorstellen(auf - jetzt);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn vorstellen_und_setzen() {
        let start = Utc.with_ymd_and_hms(2026, 12, 8, 10, 0, 0).unwrap();
        let u = Uhr::fest(start);
        let k = u.clone();
        u.vorstellen(Duration::hours(2));
        assert_eq!(k.jetzt(), start + Duration::hours(2));
        u.setzen(start); // rückwärts: ignoriert
        assert_eq!(u.jetzt(), start + Duration::hours(2));
        u.vorstellen(Duration::hours(-5)); // negativ: ignoriert
        assert_eq!(u.jetzt(), start + Duration::hours(2));
    }
}
