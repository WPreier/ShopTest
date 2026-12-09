//! Fachlicher Kern des virtuellen Paketdienstes.

use crate::etikett;
use crate::orte::Orte;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use sim_kern::{Cent, Uhr, ZONE, kalender};
use std::collections::{BTreeMap, HashMap};

pub const GEWICHT_MAX_G: u32 = 31_500;
pub const LAENGE_MAX_CM: u32 = 120;
pub const GURTMASS_MAX_CM: u32 = 300;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Adresse {
    pub name: String,
    #[serde(default)]
    pub strasse: String,
    #[serde(default)]
    pub hausnummer: String,
    pub plz: String,
    pub ort: String,
    #[serde(default = "at")]
    pub land: String,
    #[serde(default)]
    pub email: Option<String>,
}

fn at() -> String {
    "AT".into()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Paket {
    pub gewicht_g: u32,
    pub laenge_cm: u32,
    pub breite_cm: u32,
    pub hoehe_cm: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Ziel {
    Haustuer,
    Paketshop,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Auftrag {
    pub referenz: String,
    pub absender: Adresse,
    pub empfaenger: Adresse,
    pub pakete: Vec<Paket>,
    #[serde(default = "standard")]
    pub produkt: String,
    #[serde(default = "haustuer")]
    pub ziel: Ziel,
    #[serde(default)]
    pub paketshop_id: Option<String>,
    #[serde(default)]
    pub nachnahme_cent: Option<Cent>,
    #[serde(default = "pdf")]
    pub etikett_format: String,
}

fn standard() -> String {
    "standard".into()
}
fn haustuer() -> Ziel {
    Ziel::Haustuer
}
fn pdf() -> String {
    "pdf".into()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Feldfehler {
    pub feld: String,
    pub code: &'static str,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ereignis {
    pub zeit: DateTime<Utc>,
    pub status: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foto_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Sendung {
    pub sendungsnummer: String,
    pub referenz: String,
    pub retoure: bool,
    pub auftrag: Auftrag,
    pub status: String,
    pub ereignisse: Vec<Ereignis>,
    pub angelegt: DateTime<Utc>,
    pub geaendert: DateTime<Utc>,
    pub manifest: Option<String>,
    pub preis_cent: Cent,
    pub zuschlaege: Vec<(String, Cent)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Webhook {
    pub nr: u64,
    pub zeit: DateTime<Utc>,
    pub koerper: String,
    pub signatur: String,
    pub zugestellt: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebhookEinstellung {
    pub url: Option<String>,
    pub geheimnis: String,
    /// Jede Meldung zweimal schicken.
    #[serde(default)]
    pub duplikate: bool,
    /// Je zwei Meldungen in vertauschter Reihenfolge schicken.
    #[serde(default)]
    pub vertauschen: bool,
}

#[derive(Debug, Clone)]
struct Geplant {
    zeit: DateTime<Utc>,
    nr: u64,
    sendung: String,
    status: &'static str,
    text: &'static str,
}

pub struct Paketdienst {
    pub uhr: Uhr,
    pub orte: Orte,
    pub sendungen: BTreeMap<String, Sendung>,
    pub idempotenz: HashMap<String, (Auftrag, String)>,
    pub webhook: WebhookEinstellung,
    pub webhooks: Vec<Webhook>,
    pub abholzeit: NaiveTime,
    geplant: Vec<Geplant>,
    zurueckgehalten: Option<(String, DateTime<Utc>)>,
    zaehler: u64,
}

/// Prüfziffer nach Luhn über die Ziffern.
fn luhn(ziffern: &str) -> u32 {
    let summe: u32 = ziffern
        .chars()
        .rev()
        .enumerate()
        .map(|(i, c)| {
            let d = c.to_digit(10).unwrap_or(0);
            if i % 2 == 0 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                d
            }
        })
        .sum();
    (10 - summe % 10) % 10
}

/// Prüft eine Sendungsnummer `PPS` + 10 Ziffern + Prüfziffer (Retouren `PPR`).
pub fn nummer_gueltig(n: &str) -> bool {
    n.len() == 14
        && (n.starts_with("PPS") || n.starts_with("PPR"))
        && n[3..].bytes().all(|b| b.is_ascii_digit())
        && luhn(&n[3..13]) == n[13..].parse::<u32>().unwrap_or(99)
}

fn zeitpunkt(tag: NaiveDate, uhrzeit: NaiveTime) -> DateTime<Utc> {
    ZONE.from_local_datetime(&tag.and_time(uhrzeit))
        .earliest()
        .map(|z| z.with_timezone(&Utc))
        .unwrap_or_else(|| Utc.from_utc_datetime(&tag.and_time(uhrzeit)))
}

fn hm(h: u32, m: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(h, m, 0).expect("Zeit")
}

/// Grundpreis nach Gewicht, Produkt und Land (netto, Cent).
pub fn preis(a: &Auftrag) -> (Cent, Vec<(String, Cent)>) {
    let mut grund = 0;
    let mut zuschlaege = Vec::new();
    for p in &a.pakete {
        grund += match p.gewicht_g {
            0..=2_000 => 590,
            2_001..=10_000 => 790,
            _ => 1290,
        };
        if p.laenge_cm.max(p.breite_cm).max(p.hoehe_cm) > 100 {
            zuschlaege.push(("Übergröße".to_string(), 1000));
        }
    }
    if a.produkt == "express" {
        zuschlaege.push(("Express".to_string(), 800 * a.pakete.len() as Cent));
    }
    if a.empfaenger.land == "DE" {
        zuschlaege.push(("Deutschland".to_string(), 600 * a.pakete.len() as Cent));
    }
    (grund, zuschlaege)
}

impl Paketdienst {
    pub fn neu(uhr: Uhr, orte: Orte) -> Self {
        Paketdienst {
            uhr,
            orte,
            sendungen: BTreeMap::new(),
            idempotenz: HashMap::new(),
            webhook: WebhookEinstellung::default(),
            webhooks: Vec::new(),
            abholzeit: hm(17, 0),
            geplant: Vec::new(),
            zurueckgehalten: None,
            zaehler: 0,
        }
    }

    fn nummer(&mut self, praefix: &str) -> String {
        self.zaehler += 1;
        let z = format!("{:010}", self.zaehler);
        format!("{praefix}{z}{}", luhn(&z))
    }

    /// Prüft einen Auftrag wie das Annahmesystem eines Paketdienstes.
    pub fn pruefen(&self, a: &Auftrag) -> Vec<Feldfehler> {
        let mut f = Vec::new();
        let mut fehler = |feld: &str, code: &'static str, text: &str| {
            f.push(Feldfehler {
                feld: feld.into(),
                code,
                text: text.into(),
            })
        };
        let e = &a.empfaenger;
        if e.name.trim().is_empty() {
            fehler("empfaenger.name", "PFLICHTFELD", "Name fehlt");
        }
        if !matches!(e.land.as_str(), "AT" | "DE") {
            fehler(
                "empfaenger.land",
                "LAND_NICHT_ANGEBOTEN",
                "Zustellung nur nach AT und DE",
            );
        }
        if a.ziel == Ziel::Haustuer {
            if e.strasse.trim().is_empty() {
                fehler("empfaenger.strasse", "PFLICHTFELD", "Straße fehlt");
            }
            if e.hausnummer.trim().is_empty() {
                fehler(
                    "empfaenger.hausnummer",
                    "HAUSNUMMER_FEHLT",
                    "Hausnummer fehlt",
                );
            }
        } else {
            match &a.paketshop_id {
                Some(id) if self.orte.paketshop(id).is_some() => {}
                _ => fehler("paketshop_id", "PAKETSHOP_UNBEKANNT", "Paketshop unbekannt"),
            }
        }
        match self.orte.pruefen(&e.land, &e.plz, &e.ort) {
            Ok(()) => {}
            Err(crate::orte::OrtFehler::PlzUnbekannt) => {
                fehler("empfaenger.plz", "PLZ_UNBEKANNT", "Postleitzahl unbekannt")
            }
            Err(crate::orte::OrtFehler::OrtPasstNicht(soll)) => fehler(
                "empfaenger.ort",
                "ORT_PASST_NICHT",
                &format!("zur PLZ gehört {soll}"),
            ),
        }
        if a.pakete.is_empty() {
            fehler("pakete", "PFLICHTFELD", "mindestens ein Paket");
        }
        for (i, p) in a.pakete.iter().enumerate() {
            if p.gewicht_g == 0 {
                fehler(
                    &format!("pakete[{i}].gewicht_g"),
                    "PFLICHTFELD",
                    "Gewicht fehlt",
                );
            }
            if p.gewicht_g > GEWICHT_MAX_G {
                fehler(
                    &format!("pakete[{i}].gewicht_g"),
                    "GEWICHT_UEBER_GRENZE",
                    "höchstens 31,5 kg je Paket",
                );
            }
            let laengste = p.laenge_cm.max(p.breite_cm).max(p.hoehe_cm);
            if laengste > LAENGE_MAX_CM {
                fehler(
                    &format!("pakete[{i}]"),
                    "LAENGE_UEBER_GRENZE",
                    "längste Seite höchstens 120 cm",
                );
            }
            let mut s = [p.laenge_cm, p.breite_cm, p.hoehe_cm];
            s.sort_unstable();
            if s[2] + 2 * (s[0] + s[1]) > GURTMASS_MAX_CM {
                fehler(
                    &format!("pakete[{i}]"),
                    "GURTMASS_UEBER_GRENZE",
                    "Länge + 2 × Breite + 2 × Höhe höchstens 300 cm",
                );
            }
        }
        if a.nachnahme_cent.is_some() {
            fehler(
                "nachnahme_cent",
                "NACHNAHME_NICHT_ANGEBOTEN",
                "Nachnahme wird nicht angeboten",
            );
        }
        if !matches!(a.produkt.as_str(), "standard" | "express") {
            fehler("produkt", "PRODUKT_UNBEKANNT", "standard oder express");
        }
        if !matches!(a.etikett_format.as_str(), "pdf" | "zpl") {
            fehler("etikett_format", "FORMAT_UNBEKANNT", "pdf oder zpl");
        }
        f
    }

    pub fn etikett(&self, s: &Sendung) -> Vec<u8> {
        let a = &s.auftrag;
        let abs = vec![
            a.absender.name.clone(),
            format!("{} {}", a.absender.plz, a.absender.ort),
        ];
        let mut emp = vec![a.empfaenger.name.clone()];
        if a.ziel == Ziel::Paketshop {
            let shop = a
                .paketshop_id
                .as_deref()
                .and_then(|id| self.orte.paketshop(id))
                .map(|p| p.name.clone())
                .unwrap_or_default();
            emp.push(format!("c/o {shop}"));
        } else {
            emp.push(format!(
                "{} {}",
                a.empfaenger.strasse, a.empfaenger.hausnummer
            ));
        }
        emp.push(format!(
            "{}-{} {}",
            a.empfaenger.land, a.empfaenger.plz, a.empfaenger.ort
        ));
        let inhalt = etikett::Inhalt {
            sendungsnummer: &s.sendungsnummer,
            absender: abs,
            empfaenger: emp,
            gewicht_g: a.pakete.iter().map(|p| p.gewicht_g).sum(),
            produkt: if a.produkt == "express" {
                "Express"
            } else {
                "Standard"
            },
            hinweis: if s.retoure { "RETOURE" } else { "" },
        };
        if a.etikett_format == "zpl" {
            etikett::zpl(&inhalt).into_bytes()
        } else {
            etikett::pdf(&inhalt)
        }
    }

    /// Legt eine Sendung an. `Err` enthält die Feldfehler (HTTP 422).
    pub fn anlegen(&mut self, a: Auftrag, retoure: bool) -> Result<String, Vec<Feldfehler>> {
        self.verarbeiten();
        let f = self.pruefen(&a);
        if !f.is_empty() {
            return Err(f);
        }
        let jetzt = self.uhr.jetzt();
        let nr = self.nummer(if retoure { "PPR" } else { "PPS" });
        let (grund, zuschlaege) = preis(&a);
        let s = Sendung {
            sendungsnummer: nr.clone(),
            referenz: a.referenz.clone(),
            retoure,
            auftrag: a,
            status: "angelegt".into(),
            ereignisse: Vec::new(),
            angelegt: jetzt,
            geaendert: jetzt,
            manifest: None,
            preis_cent: grund,
            zuschlaege,
        };
        self.sendungen.insert(nr.clone(), s);
        self.ereignis(
            &nr,
            jetzt,
            "angelegt",
            "Sendungsdaten elektronisch übermittelt",
            None,
        );
        Ok(nr)
    }

    /// Storno bis zur Übernahme.
    pub fn stornieren(&mut self, nr: &str) -> Result<(), &'static str> {
        self.verarbeiten();
        let jetzt = self.uhr.jetzt();
        let s = self.sendungen.get(nr).ok_or("unbekannt")?;
        if !matches!(s.status.as_str(), "angelegt" | "zur_abholung") {
            return Err("bereits übernommen");
        }
        self.geplant.retain(|g| g.sendung != nr);
        self.ereignis(nr, jetzt, "storniert", "Sendung storniert", None);
        Ok(())
    }

    /// Tagesabschluss: alle angelegten Sendungen ins Manifest; Abholung zur nächsten Abholzeit.
    pub fn tagesabschluss(&mut self) -> (String, Vec<String>, DateTime<Utc>) {
        self.verarbeiten();
        let jetzt = self.uhr.jetzt();
        let heute = jetzt.with_timezone(&ZONE).date_naive();
        let mut tag = kalender::naechster_oder_gleich(heute);
        if tag == heute && jetzt.with_timezone(&ZONE).time() >= self.abholzeit {
            tag = kalender::naechster(heute);
        }
        let abholung = zeitpunkt(tag, self.abholzeit);
        self.zaehler += 1;
        let id = format!("MAN-{}-{:04}", heute.format("%Y%m%d"), self.zaehler);
        let nummern: Vec<String> = self
            .sendungen
            .values()
            .filter(|s| s.status == "angelegt" && !s.retoure)
            .map(|s| s.sendungsnummer.clone())
            .collect();
        for n in &nummern {
            if let Some(s) = self.sendungen.get_mut(n) {
                s.manifest = Some(id.clone());
            }
            self.ereignis(n, jetzt, "zur_abholung", "im Tagesabschluss gemeldet", None);
            self.lauf_planen(n, abholung);
        }
        (id, nummern, abholung)
    }

    fn plane(&mut self, zeit: DateTime<Utc>, nr: &str, status: &'static str, text: &'static str) {
        self.zaehler += 1;
        self.geplant.push(Geplant {
            zeit,
            nr: self.zaehler,
            sendung: nr.into(),
            status,
            text,
        });
    }

    /// Regulärer Lauf ab Übernahme.
    fn lauf_planen(&mut self, nr: &str, uebernahme: DateTime<Utc>) {
        let tag = uebernahme.with_timezone(&ZONE).date_naive();
        let zustelltag = kalender::naechster(tag);
        let shop = self
            .sendungen
            .get(nr)
            .map(|s| s.auftrag.ziel == Ziel::Paketshop)
            .unwrap_or(false);
        let express = self
            .sendungen
            .get(nr)
            .map(|s| s.auftrag.produkt == "express")
            .unwrap_or(false);
        self.plane(uebernahme, nr, "uebernommen", "vom Zusteller übernommen");
        self.plane(
            zeitpunkt(tag, hm(22, 0)),
            nr,
            "im_verteilzentrum",
            "im Verteilzentrum bearbeitet",
        );
        self.plane(
            zeitpunkt(zustelltag, hm(7, 30)),
            nr,
            "in_zustellung",
            "in Zustellung",
        );
        if shop {
            self.plane(
                zeitpunkt(zustelltag, hm(11, 0)),
                nr,
                "im_paketshop",
                "im Paketshop zur Abholung bereit",
            );
        } else {
            self.plane(
                zeitpunkt(zustelltag, if express { hm(9, 30) } else { hm(13, 15) }),
                nr,
                "zugestellt",
                "zugestellt",
            );
        }
    }

    /// Ausnahme oder Ereignis von außen (Steuer-API).
    pub fn ausloesen(&mut self, nr: &str, art: &str, foto: Option<String>) -> Result<(), String> {
        self.verarbeiten();
        if !self.sendungen.contains_key(nr) {
            return Err("Sendung unbekannt".into());
        }
        let jetzt = self.uhr.jetzt();
        let heute = jetzt.with_timezone(&ZONE).date_naive();
        let morgen = kalender::naechster(heute);
        let (status, text): (&'static str, &'static str) = match art {
            "zustellversuch" => (
                "zustellversuch",
                "Empfänger nicht angetroffen, Benachrichtigung hinterlassen",
            ),
            "adresse_falsch" => ("adresse_falsch", "Adresse unvollständig oder falsch"),
            "adresse_korrigiert" => ("adresse_korrigiert", "Adresse vom Zusteller korrigiert"),
            "beschaedigt" => ("beschaedigt", "Sendung beschädigt"),
            "verloren" => (
                "verloren",
                "Sendung nicht auffindbar, Nachforschung eingeleitet",
            ),
            "annahme_verweigert" => ("annahme_verweigert", "Annahme verweigert"),
            "zugestellt" => ("zugestellt", "zugestellt"),
            "abgestellt" => ("zugestellt", "abgestellt am vereinbarten Ort"),
            "abgeholt" => ("abgeholt", "im Paketshop abgeholt"),
            _ => return Err(format!("Ereignisart unbekannt: {art}")),
        };
        // Ausnahmen ersetzen den restlichen geplanten Lauf.
        self.geplant.retain(|g| g.sendung != nr);
        self.ereignis(nr, jetzt, status, text, foto);
        match status {
            "zustellversuch" => self.plane(
                zeitpunkt(morgen, hm(11, 0)),
                nr,
                "im_paketshop",
                "im Paketshop zur Abholung bereit",
            ),
            "adresse_falsch" | "annahme_verweigert" => {
                self.plane(
                    zeitpunkt(morgen, hm(8, 0)),
                    nr,
                    "ruecklauf",
                    "Rücksendung an den Absender",
                );
                self.plane(
                    zeitpunkt(kalender::plus_geschaeftstage(heute, 3), hm(13, 0)),
                    nr,
                    "an_absender_zugestellt",
                    "an den Absender zurückgestellt",
                );
            }
            "adresse_korrigiert" => {
                if let Some(s) = self.sendungen.get_mut(nr) {
                    s.zuschlaege.push(("Adresskorrektur".into(), 350));
                }
                self.plane(
                    zeitpunkt(morgen, hm(13, 15)),
                    nr,
                    "zugestellt",
                    "zugestellt",
                );
            }
            "beschaedigt" => self.plane(
                zeitpunkt(morgen, hm(13, 15)),
                nr,
                "zugestellt",
                "zugestellt (beschädigt)",
            ),
            _ => {}
        }
        Ok(())
    }

    fn ereignis(
        &mut self,
        nr: &str,
        zeit: DateTime<Utc>,
        status: &str,
        text: &str,
        foto: Option<String>,
    ) {
        let Some(s) = self.sendungen.get_mut(nr) else {
            return;
        };
        s.status = status.into();
        s.geaendert = zeit;
        s.ereignisse.push(Ereignis {
            zeit,
            status: status.into(),
            text: text.into(),
            foto_base64: foto,
        });
        let koerper = serde_json::json!({
            "sendungsnummer": nr,
            "referenz": s.referenz,
            "status": status,
            "text": text,
            "zeit": zeit,
        })
        .to_string();
        self.webhook_melden(koerper, zeit);
    }

    fn webhook_melden(&mut self, koerper: String, zeit: DateTime<Utc>) {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(self.webhook.geheimnis.as_bytes())
            .expect("HMAC nimmt jede Länge");
        mac.update(format!("{}.{koerper}", zeit.timestamp()).as_bytes());
        let signatur = format!(
            "t={},sha256={}",
            zeit.timestamp(),
            hex::encode(mac.finalize().into_bytes())
        );
        if self.webhook.vertauschen {
            match self.zurueckgehalten.take() {
                None => {
                    self.zurueckgehalten = Some((koerper, zeit));
                    return;
                }
                Some((alt, alt_zeit)) => {
                    self.webhook_einreihen(koerper, signatur, zeit);
                    let s2 = self.signieren(&alt, alt_zeit);
                    self.webhook_einreihen(alt, s2, alt_zeit);
                    return;
                }
            }
        }
        self.webhook_einreihen(koerper, signatur, zeit);
    }

    fn signieren(&self, koerper: &str, zeit: DateTime<Utc>) -> String {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(self.webhook.geheimnis.as_bytes())
            .expect("HMAC nimmt jede Länge");
        mac.update(format!("{}.{koerper}", zeit.timestamp()).as_bytes());
        format!(
            "t={},sha256={}",
            zeit.timestamp(),
            hex::encode(mac.finalize().into_bytes())
        )
    }

    fn webhook_einreihen(&mut self, koerper: String, signatur: String, zeit: DateTime<Utc>) {
        let mal = if self.webhook.duplikate { 2 } else { 1 };
        for _ in 0..mal {
            self.zaehler += 1;
            self.webhooks.push(Webhook {
                nr: self.zaehler,
                zeit,
                koerper: koerper.clone(),
                signatur: signatur.clone(),
                zugestellt: false,
            });
        }
    }

    /// Arbeitet fällige Ereignisse bis zur aktuellen simulierten Zeit ab.
    pub fn verarbeiten(&mut self) {
        let jetzt = self.uhr.jetzt();
        while let Some(i) = self
            .geplant
            .iter()
            .enumerate()
            .filter(|(_, g)| g.zeit <= jetzt)
            .min_by_key(|(_, g)| (g.zeit, g.nr))
            .map(|(i, _)| i)
        {
            let g = self.geplant.swap_remove(i);
            self.ereignis(&g.sendung, g.zeit, g.status, g.text, None);
        }
    }

    /// Retoure mit Etikett und Abgabecode (für Abgabe ohne Drucker).
    pub fn retoure(
        &mut self,
        kunde: Adresse,
        an: Adresse,
        referenz: &str,
    ) -> Result<(String, String), Vec<Feldfehler>> {
        let a = Auftrag {
            referenz: referenz.into(),
            absender: kunde,
            empfaenger: an,
            pakete: vec![Paket {
                gewicht_g: 1000,
                laenge_cm: 30,
                breite_cm: 20,
                hoehe_cm: 10,
            }],
            produkt: "standard".into(),
            ziel: Ziel::Haustuer,
            paketshop_id: None,
            nachnahme_cent: None,
            etikett_format: "pdf".into(),
        };
        let nr = self.anlegen(a, true)?;
        let code = format!("RET-{}", &nr[3..]);
        Ok((nr, code))
    }

    /// Kunde gibt die Retoure im Paketshop ab (Steuer-API); danach regulärer Lauf.
    pub fn retoure_abgegeben(&mut self, nr: &str) -> Result<(), String> {
        self.verarbeiten();
        let jetzt = self.uhr.jetzt();
        match self.sendungen.get(nr) {
            Some(s) if s.retoure && s.status == "angelegt" => {}
            _ => return Err("keine offene Retoure".into()),
        }
        self.ereignis(
            nr,
            jetzt,
            "im_paketshop_abgegeben",
            "im Paketshop abgegeben",
            None,
        );
        self.lauf_planen(nr, jetzt + Duration::hours(2));
        Ok(())
    }

    /// Monatsabrechnung als CSV (Semikolon, Beträge in Euro).
    pub fn abrechnung(&mut self, jahr: i32, monat: u32) -> String {
        self.verarbeiten();
        let mut csv = String::from("sendungsnummer;referenz;angelegt;art;betrag_eur\n");
        for s in self.sendungen.values() {
            let t = s.angelegt.with_timezone(&ZONE).date_naive();
            if t.format("%Y-%m").to_string() != format!("{jahr:04}-{monat:02}")
                || s.status == "storniert"
            {
                continue;
            }
            let art = if s.retoure { "Retoure" } else { "Versand" };
            csv.push_str(&format!(
                "{};{};{t};{art};{}\n",
                s.sendungsnummer,
                s.referenz.replace(';', ","),
                sim_kern::betrag_text(s.preis_cent)
            ));
            for (z, b) in &s.zuschlaege {
                csv.push_str(&format!(
                    "{};{};{t};Zuschlag {z};{}\n",
                    s.sendungsnummer,
                    s.referenz.replace(';', ","),
                    sim_kern::betrag_text(*b)
                ));
            }
        }
        csv
    }

    pub fn etikett_base64(&self, nr: &str) -> Option<String> {
        self.sendungen.get(nr).map(|s| B64.encode(self.etikett(s)))
    }

    /// Sendungen, die sich seit `seit` geändert haben.
    pub fn aenderungen(&mut self, seit: DateTime<Utc>) -> Vec<&Sendung> {
        self.verarbeiten();
        self.sendungen
            .values()
            .filter(|s| s.geaendert > seit)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nummern_mit_pruefziffer() {
        let mut d = Paketdienst::neu(Uhr::echt(), Orte::eingebaut());
        let n = d.nummer("PPS");
        assert!(nummer_gueltig(&n), "{n}");
        let mut falsch = n.clone();
        falsch.replace_range(13..14, if &n[13..] == "0" { "1" } else { "0" });
        assert!(!nummer_gueltig(&falsch));
    }
}
