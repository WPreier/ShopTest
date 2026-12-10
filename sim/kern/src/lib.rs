//! Gemeinsame Bausteine der Simulatoren (virtuelle Bank, virtueller Paketdienst).
//!
//! * [`Uhr`]: simulierte Uhr, die Tests vorstellen können (Zeitraffer).
//! * [`kalender`]: TARGET-Geschäftstage und österreichische Bankfeiertage.
//! * [`iban`]: Prüfung von IBANs nach ISO 13616 (Modulo 97).
//! * [`xml`]: Maskieren von Text für erzeugte XML-Nachrichten.
//! * [`zeit`]: simulierte Uhr mit `jiff` für die neuen Simulatoren (Zeitstempel, WORM, Signierdienst).

pub mod iban;
pub mod kalender;
pub mod uhr;
pub mod xml;
pub mod zeit;

pub use uhr::Uhr;

/// Zeitpunkt (UTC), Kalenderdatum und Uhrzeit; seit 0.3.0 aus `jiff` statt `chrono`.
pub type Zeitpunkt = jiff::Timestamp;
pub type Datum = jiff::civil::Date;
pub type Uhrzeit = jiff::civil::Time;

/// Zeitzone, in der Banken und Paketdienste ihre Fristen rechnen (Europe/Vienna,
/// Zeitzonendaten im Programm eingebaut).
pub fn zone() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::get("Europe/Vienna").expect("Zeitzone Europe/Vienna eingebaut")
}

/// Datum aus Jahr, Monat, Tag; bricht bei ungültigem Datum ab (nur feste Werte im Programm).
pub fn datum(jahr: i32, monat: u32, tag: u32) -> Datum {
    Datum::new(jahr as i16, monat as i8, tag as i8).expect("gültiges Datum")
}

/// Uhrzeit aus Stunde, Minute, Sekunde (nur feste Werte im Programm).
pub fn uhrzeit(h: u32, m: u32, s: u32) -> Uhrzeit {
    Uhrzeit::new(h as i8, m as i8, s as i8, 0).expect("gültige Uhrzeit")
}

/// `n` Kalendertage später (negativ: früher).
pub fn plus_tage(tag: Datum, n: i64) -> Datum {
    tag.checked_add(jiff::Span::new().days(n)).expect("Datum im Bereich")
}

/// Wiener Ortszeit `uhrzeit` am Tag `tag` als Zeitpunkt. In der Lücke der
/// Sommerzeitumstellung gilt die spätere Zeit, bei Doppelung die frühere.
pub fn zeitpunkt(tag: Datum, uhrzeit: Uhrzeit) -> Zeitpunkt {
    zone().to_ambiguous_zoned_datetime(tag.to_datetime(uhrzeit)).compatible().expect("Zeitpunkt im Bereich").timestamp()
}

/// Wiener Datum eines Zeitpunkts.
pub fn tag_von(zeit: Zeitpunkt) -> Datum {
    zeit.to_zoned_datetime(zone()).date()
}

/// Wiener Uhrzeit eines Zeitpunkts.
pub fn uhrzeit_von(zeit: Zeitpunkt) -> Uhrzeit {
    zeit.to_zoned_datetime(zone()).time()
}

/// Betrag in Cent. Simulatoren rechnen nie mit Gleitkommazahlen.
pub type Cent = i64;

/// Liest einen Betrag wie `12.30` oder `12` in Cent. Höchstens zwei Nachkommastellen.
pub fn betrag_lesen(text: &str) -> Option<Cent> {
    let t = text.trim();
    if t.is_empty() || t.starts_with('-') || t.starts_with('+') {
        return None;
    }
    let (ganz, bruch) = match t.split_once('.') {
        Some((g, b)) => (g, b),
        None => (t, ""),
    };
    if ganz.is_empty() || !ganz.bytes().all(|b| b.is_ascii_digit()) || bruch.len() > 2 || !bruch.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let g: i64 = ganz.parse().ok()?;
    let b: i64 = match bruch.len() {
        0 => 0,
        1 => bruch.parse::<i64>().ok()? * 10,
        _ => bruch.parse().ok()?,
    };
    g.checked_mul(100)?.checked_add(b)
}

/// Schreibt Cent als `12.30`.
pub fn betrag_text(cent: Cent) -> String {
    let vorzeichen = if cent < 0 { "-" } else { "" };
    let c = cent.abs();
    format!("{vorzeichen}{}.{:02}", c / 100, c % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn betraege() {
        assert_eq!(betrag_lesen("12.30"), Some(1230));
        assert_eq!(betrag_lesen("12.3"), Some(1230));
        assert_eq!(betrag_lesen("7"), Some(700));
        assert_eq!(betrag_lesen("0.01"), Some(1));
        assert_eq!(betrag_lesen("1.234"), None);
        assert_eq!(betrag_lesen("-1"), None);
        assert_eq!(betrag_lesen("1,00"), None);
        assert_eq!(betrag_text(1230), "12.30");
        assert_eq!(betrag_text(-5), "-0.05");
    }
}
