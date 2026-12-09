//! Postleitzahlen und Paketshops.
//!
//! Eingebaut ist ein kleiner Auszug für Tests (Wien, Burgenland, Landeshauptstädte).
//! Für den vollen Bestand kann eine CSV-Datei `land;plz;ort` geladen werden
//! (Umgebungsvariable `PAKETSIM_PLZ_DATEI`). Deutsche PLZ werden ohne Tabelle nur auf
//! fünf Ziffern geprüft.

use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize)]
pub struct Paketshop {
    pub id: String,
    pub name: String,
    pub plz: String,
    pub ort: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrtFehler {
    PlzUnbekannt,
    OrtPasstNicht(String),
}

pub struct Orte {
    plz: HashMap<(String, String), String>,
    shops: Vec<Paketshop>,
}

const EINGEBAUT: &[(&str, &str)] = &[
    ("7000", "Eisenstadt"),
    ("7350", "Oberpullendorf"),
    ("7400", "Oberwart"),
    ("7441", "Pilgersdorf"),
    ("7442", "Lockenhaus"),
    ("7432", "Oberschützen"),
    ("2700", "Wiener Neustadt"),
    ("2340", "Mödling"),
    ("3100", "St. Pölten"),
    ("4020", "Linz"),
    ("5020", "Salzburg"),
    ("6020", "Innsbruck"),
    ("6900", "Bregenz"),
    ("8010", "Graz"),
    ("9020", "Klagenfurt am Wörthersee"),
];

impl Orte {
    pub fn eingebaut() -> Self {
        let mut plz = HashMap::new();
        for (p, o) in EINGEBAUT {
            plz.insert(("AT".to_string(), (*p).to_string()), (*o).to_string());
        }
        for bezirk in 1..=23 {
            plz.insert(
                ("AT".to_string(), format!("1{bezirk:02}0")),
                "Wien".to_string(),
            );
        }
        let shops = vec![
            Paketshop {
                id: "PS7441A".into(),
                name: "Paketshop Pilgersdorf (Simulator)".into(),
                plz: "7441".into(),
                ort: "Pilgersdorf".into(),
            },
            Paketshop {
                id: "PS7350A".into(),
                name: "Paketshop Oberpullendorf (Simulator)".into(),
                plz: "7350".into(),
                ort: "Oberpullendorf".into(),
            },
            Paketshop {
                id: "PS1010A".into(),
                name: "Paketshop Wien Innere Stadt (Simulator)".into(),
                plz: "1010".into(),
                ort: "Wien".into(),
            },
        ];
        Orte { plz, shops }
    }

    /// Lädt zusätzlich eine CSV-Datei `land;plz;ort`.
    pub fn laden(&mut self, csv: &str) {
        for zeile in csv
            .lines()
            .filter(|z| !z.trim().is_empty() && !z.starts_with('#'))
        {
            let teile: Vec<&str> = zeile.split(';').map(str::trim).collect();
            if teile.len() >= 3 {
                self.plz.insert(
                    (teile[0].to_string(), teile[1].to_string()),
                    teile[2].to_string(),
                );
            }
        }
    }

    pub fn pruefen(&self, land: &str, plz: &str, ort: &str) -> Result<(), OrtFehler> {
        let soll = match self.plz.get(&(land.to_string(), plz.trim().to_string())) {
            Some(o) => o,
            None if land == "DE" && plz.len() == 5 && plz.bytes().all(|b| b.is_ascii_digit()) => {
                return Ok(());
            }
            None => return Err(OrtFehler::PlzUnbekannt),
        };
        let a = ort.trim().to_lowercase();
        let b = soll.to_lowercase();
        if !a.is_empty() && (b.starts_with(&a) || a.starts_with(&b)) {
            Ok(())
        } else {
            Err(OrtFehler::OrtPasstNicht(soll.clone()))
        }
    }

    pub fn paketshop(&self, id: &str) -> Option<&Paketshop> {
        self.shops.iter().find(|s| s.id == id)
    }

    pub fn paketshops(&self, plz: &str) -> Vec<&Paketshop> {
        let p2 = plz.get(..2).unwrap_or("");
        let mut v: Vec<&Paketshop> = self.shops.iter().filter(|s| s.plz == plz).collect();
        v.extend(
            self.shops
                .iter()
                .filter(|s| s.plz != plz && s.plz.starts_with(p2)),
        );
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plz_pruefung() {
        let o = Orte::eingebaut();
        assert_eq!(o.pruefen("AT", "7441", "Pilgersdorf"), Ok(()));
        assert_eq!(o.pruefen("AT", "1070", "Wien"), Ok(()));
        assert_eq!(o.pruefen("AT", "9020", "Klagenfurt"), Ok(()));
        assert_eq!(
            o.pruefen("AT", "7441", "Graz"),
            Err(OrtFehler::OrtPasstNicht("Pilgersdorf".into()))
        );
        assert_eq!(o.pruefen("AT", "0000", "X"), Err(OrtFehler::PlzUnbekannt));
        assert_eq!(o.pruefen("DE", "80331", "München"), Ok(()));
        assert_eq!(
            o.pruefen("DE", "8033", "München"),
            Err(OrtFehler::PlzUnbekannt)
        );
    }
}
