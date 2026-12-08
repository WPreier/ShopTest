//! TARGET-Geschäftstage für SEPA und Bankfeiertage.
//!
//! TARGET2 ist geschlossen an Samstagen, Sonntagen, Neujahr, Karfreitag, Ostermontag,
//! dem 1. Mai sowie am 25. und 26. Dezember. Für Österreich kommen bei der Buchung keine weiteren
//! Schließtage hinzu (die Banken buchen SEPA an TARGET-Tagen).

use chrono::{Datelike, Duration, NaiveDate, Weekday};

/// Ostersonntag nach der gregorianischen Osterformel (Anonymer Gregorianischer Algorithmus).
pub fn ostersonntag(jahr: i32) -> NaiveDate {
    let a = jahr % 19;
    let b = jahr / 100;
    let c = jahr % 100;
    let d = b / 4;
    let e = b % 4;
    let f = (b + 8) / 25;
    let g = (b - f + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let i = c / 4;
    let k = c % 4;
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let monat = (h + l - 7 * m + 114) / 31;
    let tag = ((h + l - 7 * m + 114) % 31) + 1;
    NaiveDate::from_ymd_opt(jahr, monat as u32, tag as u32).expect("gültiges Osterdatum")
}

/// Ist der Tag ein TARGET-Geschäftstag?
pub fn geschaeftstag(tag: NaiveDate) -> bool {
    if matches!(tag.weekday(), Weekday::Sat | Weekday::Sun) {
        return false;
    }
    let (m, d) = (tag.month(), tag.day());
    if (m, d) == (1, 1) || (m, d) == (5, 1) || (m, d) == (12, 25) || (m, d) == (12, 26) {
        return false;
    }
    let ostern = ostersonntag(tag.year());
    tag != ostern - Duration::days(2) && tag != ostern + Duration::days(1)
}

/// Der Tag selbst, wenn er ein Geschäftstag ist, sonst der nächste.
pub fn naechster_oder_gleich(tag: NaiveDate) -> NaiveDate {
    let mut t = tag;
    while !geschaeftstag(t) {
        t += Duration::days(1);
    }
    t
}

/// Der nächste Geschäftstag nach `tag`.
pub fn naechster(tag: NaiveDate) -> NaiveDate {
    naechster_oder_gleich(tag + Duration::days(1))
}

/// `n` Geschäftstage nach `tag` (n = 0 gibt `tag` zurück, auch wenn es kein Geschäftstag ist).
pub fn plus_geschaeftstage(tag: NaiveDate, n: u32) -> NaiveDate {
    let mut t = tag;
    for _ in 0..n {
        t = naechster(t);
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(j: i32, m: u32, t: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(j, m, t).unwrap()
    }

    #[test]
    fn ostern() {
        assert_eq!(ostersonntag(2026), d(2026, 4, 5));
        assert_eq!(ostersonntag(2027), d(2027, 3, 28));
        assert_eq!(ostersonntag(2024), d(2024, 3, 31));
    }

    #[test]
    fn feiertage() {
        assert!(!geschaeftstag(d(2026, 12, 25)));
        assert!(!geschaeftstag(d(2026, 12, 26)));
        assert!(!geschaeftstag(d(2027, 1, 1)));
        assert!(!geschaeftstag(d(2027, 3, 26))); // Karfreitag
        assert!(!geschaeftstag(d(2027, 3, 29))); // Ostermontag
        assert!(geschaeftstag(d(2026, 12, 8))); // Mariä Empfängnis ist kein TARGET-Feiertag
        assert!(!geschaeftstag(d(2026, 12, 12))); // Samstag
    }

    #[test]
    fn naechster_tag() {
        // Do 24.12.2026 → Fr 25. und Sa 26. geschlossen, So 27. → Mo 28.12.
        assert_eq!(naechster(d(2026, 12, 24)), d(2026, 12, 28));
        assert_eq!(plus_geschaeftstage(d(2026, 12, 23), 2), d(2026, 12, 28));
    }
}
