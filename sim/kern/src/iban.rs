//! IBAN-Prüfung nach ISO 13616 (Prüfziffer Modulo 97) mit Länge je Land.

/// Länge der IBAN für die Länder des SEPA-Raums, die der Shop zuerst braucht.
/// Unbekannte Länder werden nur über die Prüfziffer geprüft.
fn laenge(land: &str) -> Option<usize> {
    Some(match land {
        "AT" => 20,
        "DE" => 22,
        "CH" => 21,
        "LI" => 21,
        "IT" => 27,
        "FR" => 27,
        "NL" => 18,
        "BE" => 16,
        "LU" => 20,
        "SI" => 19,
        "SK" => 24,
        "CZ" => 24,
        "HU" => 28,
        "PL" => 28,
        "ES" => 24,
        "IE" => 22,
        "HR" => 21,
        _ => return None,
    })
}

/// Entfernt Leerzeichen und macht Großbuchstaben.
pub fn normalisieren(iban: &str) -> String {
    iban.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase()
}

/// Prüft Aufbau, Länge (für bekannte Länder) und Prüfziffer.
pub fn gueltig(iban: &str) -> bool {
    let i = normalisieren(iban);
    if i.len() < 15 || i.len() > 34 || !i.is_char_boundary(4) {
        return false;
    }
    let b = i.as_bytes();
    if !b[0].is_ascii_uppercase()
        || !b[1].is_ascii_uppercase()
        || !b[2].is_ascii_digit()
        || !b[3].is_ascii_digit()
    {
        return false;
    }
    if !b.iter().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    if laenge(&i[..2]).is_some_and(|l| l != i.len()) {
        return false;
    }
    let umgestellt = format!("{}{}", &i[4..], &i[..4]);
    let mut rest: u32 = 0;
    for c in umgestellt.chars() {
        let wert = if c.is_ascii_digit() {
            c as u32 - '0' as u32
        } else {
            c as u32 - 'A' as u32 + 10
        };
        if wert >= 10 {
            rest = (rest * 100 + wert) % 97;
        } else {
            rest = (rest * 10 + wert) % 97;
        }
    }
    rest == 1
}

/// Bildet eine gültige österreichische IBAN aus Bankleitzahl (5 Stellen) und Kontonummer (11 Stellen).
pub fn at(blz: &str, konto: &str) -> String {
    let bban = format!("{blz:0>5}{konto:0>11}");
    let pruef = format!("{bban}AT00");
    let mut rest: u32 = 0;
    for c in pruef.chars() {
        let wert = if c.is_ascii_digit() {
            c as u32 - '0' as u32
        } else {
            c as u32 - 'A' as u32 + 10
        };
        rest = if wert >= 10 {
            (rest * 100 + wert) % 97
        } else {
            (rest * 10 + wert) % 97
        };
    }
    format!("AT{:02}{bban}", 98 - rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bekannte_ibans() {
        assert!(gueltig("AT61 1904 3002 3457 3201"));
        assert!(gueltig("DE89370400440532013000"));
        assert!(!gueltig("AT61 1904 3002 3457 3202"));
        assert!(!gueltig("AT6119043002345732"));
        assert!(!gueltig("XX"));
    }

    #[test]
    fn erzeugte_iban_ist_gueltig() {
        let i = at("20111", "12345678901");
        assert!(gueltig(&i), "{i}");
        assert_eq!(i.len(), 20);
    }
}
