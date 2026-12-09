//! Kontoführung der virtuellen Bank: Einreichung, Ausführung, Einzug, Rückgaben, Auszüge.
//!
//! Alles läuft nach der simulierten Uhr. [`Bank::verarbeiten`] arbeitet fällige Termine
//! und Tagesabschlüsse in zeitlicher Reihenfolge ab; jede Anfrage ruft sie zuerst auf.

use crate::codes::{self, Code};
use crate::ebics::{Teilnehmer, Transaktion};
use crate::iso::{self, Buchung, CamtArt, Einzelheit, Statusbericht, Verfahren};
use chrono::{DateTime, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use sim_kern::{Cent, Uhr, ZONE, iban, kalender};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Einstellungen der Bank.
#[derive(Debug, Clone)]
pub struct Einstellungen {
    pub host_id: String,
    /// Annahmeschluss für Aufträge mit Ausführung am selben Tag (Wiener Zeit).
    pub annahmeschluss: NaiveTime,
    /// Uhrzeit des Tagesabschlusses (camt.053).
    pub tagesabschluss: NaiveTime,
    /// Gebühr je Rücklastschrift, die dem Gläubiger belastet wird.
    pub ruecklastschrift_gebuehr: Cent,
    /// Größe der Segmente beim Herunterladen (komprimierte Bytes).
    pub segment_groesse: usize,
}

impl Default for Einstellungen {
    fn default() -> Self {
        Einstellungen {
            host_id: "PPCSIM".into(),
            annahmeschluss: NaiveTime::from_hms_opt(15, 0, 0).expect("Zeit"),
            tagesabschluss: NaiveTime::from_hms_opt(18, 0, 0).expect("Zeit"),
            ruecklastschrift_gebuehr: 350,
            segment_groesse: 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Konto {
    pub iban: String,
    pub inhaber: String,
    /// EBICS-Kunde, dem das Konto gehört (nur diese Konten sind über EBICS sichtbar).
    pub partner: Option<String>,
    pub saldo: Cent,
    pub kreditrahmen: Cent,
    pub geschlossen: bool,
    pub buchungen: Vec<Buchung>,
    pub auszug_nr: u32,
    pub saldo_letzter_auszug: Cent,
    pub letzter_auszug: Option<NaiveDate>,
}

/// Konto bei einer anderen Bank (für Empfängerüberprüfung, Rückgaben und Lastschriften).
#[derive(Debug, Clone, Serialize)]
pub struct Fremdkonto {
    pub iban: String,
    pub name: String,
    pub geschlossen: bool,
    /// Deckung für Lastschriften; `None` = immer gedeckt.
    pub deckung: Option<Cent>,
}

/// Abholbereites Dokument für EBICS-Download.
#[derive(Debug, Clone, Serialize)]
pub struct Dokument {
    pub id: u64,
    pub partner: String,
    pub dienst: &'static str,
    pub nachricht: &'static str,
    pub inhalt: String,
    pub erstellt: DateTime<Utc>,
    pub quittiert: bool,
}

/// Eingeschaltete Störung für die nächsten EBICS-Anfragen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stoerung {
    /// Anfrage wird verarbeitet, die Antwort geht verloren (HTTP 504).
    Zeitueberschreitung,
    /// Anfrage wird nicht verarbeitet, Antwort 061099.
    Intern,
    /// Anfrage wird verarbeitet, die Antwort ist abgeschnitten.
    DefektesXml,
}

#[derive(Debug, Clone)]
enum Termin {
    Ueberweisung {
        partner: String,
        msg_id: String,
        block: iso::UeberweisungsBlock,
    },
    Lastschrift {
        partner: String,
        msg_id: String,
        block: iso::LastschriftBlock,
    },
    Rueckgabe {
        glaeubiger_iban: String,
        einzelheit: Einzelheit,
        verfahren: Verfahren,
        grund: String,
    },
    Rueckueberweisung {
        auftraggeber_iban: String,
        einzelheit: Einzelheit,
    },
}

#[derive(Debug, Clone)]
struct Geplant {
    zeit: DateTime<Utc>,
    nr: u64,
    termin: Termin,
}

/// Eine eingezogene Lastschrift (für Widerspruch und Rückgaben).
#[derive(Debug, Clone, Serialize)]
pub struct Eingezogen {
    pub end_to_end: String,
    pub glaeubiger_iban: String,
    pub zahler_iban: String,
    pub betrag: Cent,
    pub buchungstag: NaiveDate,
    #[serde(skip)]
    pub verfahren: Verfahren,
    #[serde(skip)]
    pub einzelheit: Einzelheit,
    pub zurueck: bool,
}

pub struct Bank {
    pub uhr: Uhr,
    pub einst: Einstellungen,
    pub konten: BTreeMap<String, Konto>,
    pub fremd: HashMap<String, Fremdkonto>,
    /// Regel je Zahler-IBAN: Rückgabegrund und Geschäftstage nach dem Einzug.
    pub regeln: HashMap<String, (String, u32)>,
    /// Bei der Zahlerbank hinterlegte B2B-Mandate (IBAN, Mandatsreferenz).
    pub b2b_mandate: HashSet<(String, String)>,
    pub teilnehmer: HashMap<(String, String), Teilnehmer>,
    pub transaktionen: HashMap<String, Transaktion>,
    pub dokumente: Vec<Dokument>,
    pub eingezogen: Vec<Eingezogen>,
    pub stoerungen: VecDeque<Stoerung>,
    geplant: Vec<Geplant>,
    msg_ids: HashSet<(String, String)>,
    zaehler: u64,
    letzter_abschluss: NaiveDate,
    pub bank_schluessel: rsa::RsaPrivateKey,
}

/// Zeitpunkt `uhrzeit` am Tag `tag` in Wien als UTC.
pub fn zeitpunkt(tag: NaiveDate, uhrzeit: NaiveTime) -> DateTime<Utc> {
    ZONE.from_local_datetime(&tag.and_time(uhrzeit))
        .earliest()
        .unwrap_or_else(|| {
            Utc.from_utc_datetime(&tag.and_time(uhrzeit))
                .with_timezone(&ZONE)
        })
        .with_timezone(&Utc)
}

fn tag_von(zeit: DateTime<Utc>) -> NaiveDate {
    zeit.with_timezone(&ZONE).date_naive()
}

impl Bank {
    /// Neue Bank. `schluessel_bits` = Größe der Bankschlüssel (Tests: 1024, Betrieb: 2048 oder mehr).
    pub fn neu(uhr: Uhr, einst: Einstellungen, schluessel_bits: usize) -> Self {
        let mut rng = rand::thread_rng();
        let bank_schluessel =
            rsa::RsaPrivateKey::new(&mut rng, schluessel_bits).expect("RSA-Schlüssel");
        let heute = uhr.heute();
        Bank {
            uhr,
            einst,
            konten: BTreeMap::new(),
            fremd: HashMap::new(),
            regeln: HashMap::new(),
            b2b_mandate: HashSet::new(),
            teilnehmer: HashMap::new(),
            transaktionen: HashMap::new(),
            dokumente: Vec::new(),
            eingezogen: Vec::new(),
            stoerungen: VecDeque::new(),
            geplant: Vec::new(),
            msg_ids: HashSet::new(),
            zaehler: 0,
            letzter_abschluss: heute - Duration::days(1),
            bank_schluessel,
        }
    }

    pub fn naechste_nummer(&mut self) -> u64 {
        self.zaehler += 1;
        self.zaehler
    }

    fn referenz(&mut self) -> String {
        format!("PPCSIM{:010}", self.naechste_nummer())
    }

    // ------------------------------------------------------------ Stammdaten

    pub fn konto_anlegen(
        &mut self,
        iban: &str,
        inhaber: &str,
        partner: Option<&str>,
        saldo: Cent,
        kreditrahmen: Cent,
    ) -> Result<(), String> {
        let i = iban::normalisieren(iban);
        if !iban::gueltig(&i) {
            return Err(format!("IBAN ungültig: {iban}"));
        }
        self.konten.insert(
            i.clone(),
            Konto {
                iban: i,
                inhaber: inhaber.into(),
                partner: partner.map(Into::into),
                saldo,
                kreditrahmen,
                geschlossen: false,
                buchungen: Vec::new(),
                auszug_nr: 0,
                saldo_letzter_auszug: saldo,
                letzter_auszug: None,
            },
        );
        Ok(())
    }

    pub fn fremdkonto(
        &mut self,
        iban: &str,
        name: &str,
        geschlossen: bool,
        deckung: Option<Cent>,
    ) -> Result<(), String> {
        let i = iban::normalisieren(iban);
        if !iban::gueltig(&i) {
            return Err(format!("IBAN ungültig: {iban}"));
        }
        self.fremd.insert(
            i.clone(),
            Fremdkonto {
                iban: i,
                name: name.into(),
                geschlossen,
                deckung,
            },
        );
        Ok(())
    }

    // ------------------------------------------------------------ Empfängerüberprüfung (VoP)

    /// Empfängerüberprüfung nach dem EPC-Verfahren: MTCH, CMTC (mit Name), NMTC, NOAP.
    pub fn empfaengerpruefung(
        &self,
        iban_text: &str,
        name: &str,
    ) -> (&'static str, Option<String>) {
        let i = iban::normalisieren(iban_text);
        let bekannt = self
            .konten
            .get(&i)
            .map(|k| k.inhaber.clone())
            .or_else(|| self.fremd.get(&i).map(|f| f.name.clone()));
        let Some(echt) = bekannt else {
            return ("NOAP", None);
        };
        let a = name_normal(name);
        let b = name_normal(&echt);
        if a == b {
            ("MTCH", None)
        } else if !a.is_empty() && (abstand(&a, &b) <= 2 || b.contains(&a) || a.contains(&b)) {
            ("CMTC", Some(echt))
        } else {
            ("NMTC", None)
        }
    }

    // ------------------------------------------------------------ Dokumente

    fn dokument(
        &mut self,
        partner: &str,
        dienst: &'static str,
        nachricht: &'static str,
        inhalt: String,
        zeit: DateTime<Utc>,
    ) {
        let id = self.naechste_nummer();
        self.dokumente.push(Dokument {
            id,
            partner: partner.into(),
            dienst,
            nachricht,
            inhalt,
            erstellt: zeit,
            quittiert: false,
        });
    }

    fn statusbericht(&mut self, partner: &str, zeit: DateTime<Utc>, mut s: Statusbericht) {
        s.msg_id = format!("PSR{:010}", self.naechste_nummer());
        s.erstellt = zeit;
        let xml = iso::pain002_schreiben(&s);
        self.dokument(partner, "PSR", "pain.002", xml, zeit);
    }

    fn avis(&mut self, iban: &str, buchung: &Buchung, zeit: DateTime<Utc>) {
        let Some(konto) = self.konten.get(iban) else {
            return;
        };
        let Some(partner) = konto.partner.clone() else {
            return;
        };
        let inhaber = konto.inhaber.clone();
        let nr = self.naechste_nummer();
        let xml = iso::camt_schreiben(&iso::Camt {
            art: CamtArt::Avis054,
            msg_id: format!("REP{nr:010}"),
            erstellt: zeit,
            iban,
            inhaber: &inhaber,
            folgenummer: nr as u32,
            von: buchung.buchungstag,
            bis: buchung.buchungstag,
            salden: None,
            buchungen: std::slice::from_ref(buchung),
        });
        self.dokument(&partner, "REP", "camt.054", xml, zeit);
    }

    /// Bucht auf ein Konto der Bank und erzeugt die Einzelbenachrichtigung.
    fn buchen(
        &mut self,
        iban: &str,
        betrag: Cent,
        code: (&str, &str, &str),
        einzelheiten: Vec<Einzelheit>,
        zeit: DateTime<Utc>,
    ) -> Option<Buchung> {
        let referenz = self.referenz();
        let tag = tag_von(zeit);
        let konto = self.konten.get_mut(iban)?;
        let b = Buchung {
            referenz,
            buchungstag: tag,
            valuta: tag,
            betrag,
            code: (code.0.into(), code.1.into(), code.2.into()),
            storno: false,
            einzelheiten,
        };
        konto.saldo += betrag;
        konto.buchungen.push(b.clone());
        self.avis(iban, &b, zeit);
        Some(b)
    }

    /// Untertägiger Bericht (camt.052) je Konto des Kunden; wird bei Abruf erzeugt.
    pub fn untertagesbericht(&mut self, partner: &str) {
        let zeit = self.uhr.jetzt();
        let heute = tag_von(zeit);
        let konten: Vec<Konto> = self
            .konten
            .values()
            .filter(|k| k.partner.as_deref() == Some(partner))
            .cloned()
            .collect();
        for k in konten {
            let heutige: Vec<Buchung> = k
                .buchungen
                .iter()
                .filter(|b| b.buchungstag == heute)
                .cloned()
                .collect();
            let summe: Cent = heutige.iter().map(|b| b.betrag).sum();
            let nr = self.naechste_nummer();
            let xml = iso::camt_schreiben(&iso::Camt {
                art: CamtArt::Bericht052,
                msg_id: format!("STM{nr:010}"),
                erstellt: zeit,
                iban: &k.iban,
                inhaber: &k.inhaber,
                folgenummer: nr as u32,
                von: heute,
                bis: heute,
                salden: Some((k.saldo - summe, k.saldo)),
                buchungen: &heutige,
            });
            self.dokument(partner, "STM", "camt.052", xml, zeit);
        }
    }

    // ------------------------------------------------------------ Einreichung

    fn ausfuehrungstag(&self, gewuenscht: NaiveDate, zeit: DateTime<Utc>) -> NaiveDate {
        let heute = tag_von(zeit);
        let lokal = zeit.with_timezone(&ZONE).time();
        let frueheste = if kalender::geschaeftstag(heute) && lokal < self.einst.annahmeschluss {
            heute
        } else {
            kalender::naechster(heute)
        };
        kalender::naechster_oder_gleich(gewuenscht.max(frueheste))
    }

    fn konto_gehoert(&self, partner: &str, iban_text: &str) -> bool {
        self.konten
            .get(&iban::normalisieren(iban_text))
            .and_then(|k| k.partner.as_deref())
            == Some(partner)
    }

    /// Nimmt eine pain.001-Datei an. Fehler im EBICS-Sinn (Kontoberechtigung) kommen als `Err`,
    /// fachliche Fehler stehen im Statusbericht (pain.002).
    pub fn ueberweisungen_einreichen(&mut self, partner: &str, xml: &str) -> Result<(), Code> {
        let zeit = self.uhr.jetzt();
        let datei = match iso::pain001_lesen(xml) {
            Ok(d) => d,
            Err(f) => {
                let msg_id = roxmltree::Document::parse(xml)
                    .ok()
                    .and_then(|d| {
                        d.descendants()
                            .find(|n| n.tag_name().name() == "MsgId")
                            .and_then(|n| n.text().map(String::from))
                    })
                    .unwrap_or_else(|| "NOTPROVIDED".into());
                self.statusbericht(
                    partner,
                    zeit,
                    gruppe_abgelehnt(&msg_id, "pain.001", 0, f.grund),
                );
                return Ok(());
            }
        };
        for b in &datei.bloecke {
            if !self.konto_gehoert(partner, &b.auftraggeber_iban) {
                return Err(codes::ACCOUNT_AUTHORISATION_FAILED);
            }
        }
        if !self.msg_ids.insert((partner.into(), datei.msg_id.clone())) {
            self.statusbericht(
                partner,
                zeit,
                gruppe_abgelehnt(&datei.msg_id, "pain.001", datei.anzahl, "DU01"),
            );
            return Ok(());
        }
        let mut bericht = Vec::new();
        let mut angenommen_gesamt = 0;
        for mut block in datei.bloecke {
            let mut status = Vec::new();
            let mut gut = Vec::new();
            for p in block.posten {
                let grund = if p.betrag.unwrap_or(0) <= 0 {
                    Some("AM02")
                } else if p.waehrung != "EUR" {
                    Some("AM03")
                } else if !iban::gueltig(&p.empfaenger_iban) {
                    Some("AC01")
                } else {
                    None
                };
                status.push(iso::PostenStatus {
                    end_to_end: p.end_to_end.clone(),
                    status: if grund.is_some() { "RJCT" } else { "ACCP" },
                    grund,
                });
                if grund.is_none() {
                    gut.push(p);
                }
            }
            angenommen_gesamt += gut.len();
            bericht.push(iso::BlockStatus {
                pmt_inf_id: block.pmt_inf_id.clone(),
                posten: status,
            });
            if gut.is_empty() {
                continue;
            }
            block.posten = gut;
            block.auftraggeber_iban = iban::normalisieren(&block.auftraggeber_iban);
            let termin = Termin::Ueberweisung {
                partner: partner.into(),
                msg_id: datei.msg_id.clone(),
                block: block.clone(),
            };
            if block.echtzeit {
                self.plane(zeit, termin);
            } else {
                let tag = self.ausfuehrungstag(block.ausfuehrung, zeit);
                let wann =
                    zeitpunkt(tag, NaiveTime::from_hms_opt(8, 0, 0).expect("Zeit")).max(zeit);
                self.plane(wann, termin);
            }
        }
        let gruppen_status = if angenommen_gesamt == datei.anzahl {
            "ACCP"
        } else if angenommen_gesamt == 0 {
            "RJCT"
        } else {
            "PART"
        };
        self.statusbericht(
            partner,
            zeit,
            Statusbericht {
                msg_id: String::new(),
                erstellt: zeit,
                orig_msg_id: datei.msg_id,
                orig_msg_name: "pain.001".into(),
                orig_anzahl: datei.anzahl,
                gruppen_status,
                gruppen_grund: None,
                bloecke: bericht,
            },
        );
        Ok(())
    }

    /// Nimmt eine pain.008-Datei an (CORE oder B2B).
    pub fn lastschriften_einreichen(&mut self, partner: &str, xml: &str) -> Result<(), Code> {
        let zeit = self.uhr.jetzt();
        let datei = match iso::pain008_lesen(xml) {
            Ok(d) => d,
            Err(f) => {
                self.statusbericht(
                    partner,
                    zeit,
                    gruppe_abgelehnt("NOTPROVIDED", "pain.008", 0, f.grund),
                );
                return Ok(());
            }
        };
        for b in &datei.bloecke {
            if !self.konto_gehoert(partner, &b.glaeubiger_iban) {
                return Err(codes::ACCOUNT_AUTHORISATION_FAILED);
            }
        }
        if !self.msg_ids.insert((partner.into(), datei.msg_id.clone())) {
            self.statusbericht(
                partner,
                zeit,
                gruppe_abgelehnt(&datei.msg_id, "pain.008", datei.anzahl, "DU01"),
            );
            return Ok(());
        }
        // Vorlauf: Einreichung spätestens einen Geschäftstag vor Fälligkeit, vor Annahmeschluss.
        let frueheste = kalender::naechster(self.ausfuehrungstag(tag_von(zeit), zeit));
        let mut bericht = Vec::new();
        let mut angenommen_gesamt = 0;
        for mut block in datei.bloecke {
            let faellig = kalender::naechster_oder_gleich(block.faelligkeit);
            let mut status = Vec::new();
            let mut gut = Vec::new();
            for p in block.posten {
                let grund = if faellig < frueheste {
                    Some("DT01")
                } else if p.betrag.unwrap_or(0) <= 0 {
                    Some("AM02")
                } else if p.waehrung != "EUR" {
                    Some("AM03")
                } else if !iban::gueltig(&p.zahler_iban) {
                    Some("AC01")
                } else if p.mandat.is_empty() || p.mandat_datum.is_none() {
                    Some("MD02")
                } else {
                    None
                };
                status.push(iso::PostenStatus {
                    end_to_end: p.end_to_end.clone(),
                    status: if grund.is_some() { "RJCT" } else { "ACCP" },
                    grund,
                });
                if grund.is_none() {
                    gut.push(p);
                }
            }
            angenommen_gesamt += gut.len();
            bericht.push(iso::BlockStatus {
                pmt_inf_id: block.pmt_inf_id.clone(),
                posten: status,
            });
            if gut.is_empty() {
                continue;
            }
            block.posten = gut;
            block.faelligkeit = faellig;
            block.glaeubiger_iban = iban::normalisieren(&block.glaeubiger_iban);
            let wann = zeitpunkt(faellig, NaiveTime::from_hms_opt(8, 0, 0).expect("Zeit"));
            self.plane(
                wann,
                Termin::Lastschrift {
                    partner: partner.into(),
                    msg_id: datei.msg_id.clone(),
                    block,
                },
            );
        }
        let gruppen_status = if angenommen_gesamt == datei.anzahl {
            "ACCP"
        } else if angenommen_gesamt == 0 {
            "RJCT"
        } else {
            "PART"
        };
        self.statusbericht(
            partner,
            zeit,
            Statusbericht {
                msg_id: String::new(),
                erstellt: zeit,
                orig_msg_id: datei.msg_id,
                orig_msg_name: "pain.008".into(),
                orig_anzahl: datei.anzahl,
                gruppen_status,
                gruppen_grund: None,
                bloecke: bericht,
            },
        );
        Ok(())
    }

    fn plane(&mut self, zeit: DateTime<Utc>, termin: Termin) {
        let nr = self.naechste_nummer();
        self.geplant.push(Geplant { zeit, nr, termin });
    }

    // ------------------------------------------------------------ Steuerung von außen (Tests)

    /// Eingehende Überweisung eines Kunden auf ein Konto der Bank.
    pub fn eingang(
        &mut self,
        an_iban: &str,
        betrag: Cent,
        von_name: &str,
        von_iban: &str,
        zweck: &str,
        end_to_end: &str,
    ) -> Result<Buchung, String> {
        self.verarbeiten();
        let i = iban::normalisieren(an_iban);
        if !self.konten.contains_key(&i) {
            return Err("Konto unbekannt".into());
        }
        if betrag <= 0 {
            return Err("Betrag muss positiv sein".into());
        }
        let zeit = self.uhr.jetzt();
        let e = Einzelheit {
            end_to_end: end_to_end.into(),
            betrag,
            gegen_name: von_name.into(),
            gegen_iban: iban::normalisieren(von_iban),
            zweck: zweck.into(),
            mandat: None,
            glaeubiger_id: None,
            rueckgabe_grund: None,
        };
        self.buchen(&i, betrag, ("PMNT", "RCDT", "ESCT"), vec![e], zeit)
            .ok_or_else(|| "Buchung fehlgeschlagen".into())
    }

    /// Widerspruch des Zahlers gegen eine CORE-Lastschrift (MD06, binnen 8 Wochen).
    pub fn widerspruch(&mut self, end_to_end: &str) -> Result<(), String> {
        self.verarbeiten();
        let zeit = self.uhr.jetzt();
        let heute = tag_von(zeit);
        let pos = self
            .eingezogen
            .iter()
            .position(|e| e.end_to_end == end_to_end && !e.zurueck)
            .ok_or_else(|| {
                "keine offene eingezogene Lastschrift mit dieser EndToEndId".to_string()
            })?;
        let e = &self.eingezogen[pos];
        if e.verfahren == Verfahren::B2b {
            return Err("B2B-Lastschriften kennen keinen Widerspruch".into());
        }
        if heute > e.buchungstag + Duration::weeks(8) {
            return Err("Frist von 8 Wochen abgelaufen".into());
        }
        let termin = Termin::Rueckgabe {
            glaeubiger_iban: e.glaeubiger_iban.clone(),
            einzelheit: e.einzelheit.clone(),
            verfahren: e.verfahren,
            grund: "MD06".into(),
        };
        self.eingezogen[pos].zurueck = true;
        self.plane(zeit, termin);
        self.verarbeiten();
        Ok(())
    }

    // ------------------------------------------------------------ Verarbeitung

    /// Arbeitet alle fälligen Termine und Tagesabschlüsse bis zur aktuellen simulierten Zeit ab.
    pub fn verarbeiten(&mut self) {
        loop {
            let jetzt = self.uhr.jetzt();
            let abschluss_tag = kalender::naechster(self.letzter_abschluss);
            let abschluss_zeit = zeitpunkt(abschluss_tag, self.einst.tagesabschluss);
            let naechster = self
                .geplant
                .iter()
                .enumerate()
                .min_by_key(|(_, g)| (g.zeit, g.nr))
                .map(|(i, g)| (i, g.zeit));
            match naechster {
                Some((i, z)) if z <= jetzt && z <= abschluss_zeit => {
                    let g = self.geplant.swap_remove(i);
                    self.ausfuehren(g.zeit, g.termin);
                }
                _ if abschluss_zeit <= jetzt => {
                    self.tagesabschluss(abschluss_tag, abschluss_zeit);
                    self.letzter_abschluss = abschluss_tag;
                }
                _ => break,
            }
        }
    }

    fn ausfuehren(&mut self, zeit: DateTime<Utc>, termin: Termin) {
        match termin {
            Termin::Ueberweisung {
                partner,
                msg_id,
                block,
            } => self.ueberweisung_ausfuehren(zeit, &partner, &msg_id, block),
            Termin::Lastschrift {
                partner,
                msg_id,
                block,
            } => self.lastschrift_einziehen(zeit, &partner, &msg_id, block),
            Termin::Rueckgabe {
                glaeubiger_iban,
                mut einzelheit,
                verfahren,
                grund,
            } => {
                let betrag = einzelheit.betrag;
                einzelheit.rueckgabe_grund = Some(grund);
                let unterfamilie = if verfahren == Verfahren::B2b {
                    "UBDD"
                } else {
                    "UPDD"
                };
                self.buchen(
                    &glaeubiger_iban,
                    -betrag,
                    ("PMNT", "IDDT", unterfamilie),
                    vec![einzelheit.clone()],
                    zeit,
                );
                if self.einst.ruecklastschrift_gebuehr > 0 {
                    let mut g = einzelheit;
                    g.betrag = self.einst.ruecklastschrift_gebuehr;
                    g.zweck = "Spesen Rücklastschrift".into();
                    self.buchen(
                        &glaeubiger_iban,
                        -self.einst.ruecklastschrift_gebuehr,
                        ("ACMT", "MDOP", "CHRG"),
                        vec![g],
                        zeit,
                    );
                }
            }
            Termin::Rueckueberweisung {
                auftraggeber_iban,
                mut einzelheit,
            } => {
                einzelheit.rueckgabe_grund = Some("AC04".into());
                let betrag = einzelheit.betrag;
                self.buchen(
                    &auftraggeber_iban,
                    betrag,
                    ("PMNT", "ICDT", "RRTN"),
                    vec![einzelheit],
                    zeit,
                );
            }
        }
    }

    fn ueberweisung_ausfuehren(
        &mut self,
        zeit: DateTime<Utc>,
        partner: &str,
        msg_id: &str,
        block: iso::UeberweisungsBlock,
    ) {
        let von = block.auftraggeber_iban.clone();
        let Some(konto) = self.konten.get(&von) else {
            return;
        };
        let verfuegbar = konto.saldo + konto.kreditrahmen;
        let summe: Cent = block.posten.iter().map(|p| p.betrag.unwrap_or(0)).sum();
        // Deckung: Sammelbuchung ganz oder gar nicht; Einzelbuchungen der Reihe nach.
        let mut ausfuehren = Vec::new();
        let mut abgelehnt = Vec::new();
        if block.sammelbuchung {
            if summe <= verfuegbar {
                ausfuehren = block.posten.clone();
            } else {
                abgelehnt = block.posten.clone();
            }
        } else {
            let mut rest = verfuegbar;
            for p in &block.posten {
                let b = p.betrag.unwrap_or(0);
                if b <= rest {
                    rest -= b;
                    ausfuehren.push(p.clone());
                } else {
                    abgelehnt.push(p.clone());
                }
            }
        }
        if !abgelehnt.is_empty() {
            let posten = abgelehnt
                .iter()
                .map(|p| iso::PostenStatus {
                    end_to_end: p.end_to_end.clone(),
                    status: "RJCT",
                    grund: Some("AM04"),
                })
                .collect();
            self.statusbericht(
                partner,
                zeit,
                Statusbericht {
                    msg_id: String::new(),
                    erstellt: zeit,
                    orig_msg_id: msg_id.into(),
                    orig_msg_name: "pain.001".into(),
                    orig_anzahl: block.posten.len(),
                    gruppen_status: if ausfuehren.is_empty() {
                        "RJCT"
                    } else {
                        "PART"
                    },
                    gruppen_grund: None,
                    bloecke: vec![iso::BlockStatus {
                        pmt_inf_id: block.pmt_inf_id.clone(),
                        posten,
                    }],
                },
            );
        }
        if ausfuehren.is_empty() {
            return;
        }
        let einzel: Vec<Einzelheit> = ausfuehren
            .iter()
            .map(|p| Einzelheit {
                end_to_end: p.end_to_end.clone(),
                betrag: p.betrag.unwrap_or(0),
                gegen_name: p.empfaenger_name.clone(),
                gegen_iban: iban::normalisieren(&p.empfaenger_iban),
                zweck: p.zweck.clone(),
                mandat: None,
                glaeubiger_id: None,
                rueckgabe_grund: None,
            })
            .collect();
        let unterfamilie = "ESCT";
        if block.sammelbuchung {
            let s: Cent = einzel.iter().map(|e| e.betrag).sum();
            self.buchen(
                &von,
                -s,
                ("PMNT", "ICDT", unterfamilie),
                einzel.clone(),
                zeit,
            );
        } else {
            for e in &einzel {
                self.buchen(
                    &von,
                    -e.betrag,
                    ("PMNT", "ICDT", unterfamilie),
                    vec![e.clone()],
                    zeit,
                );
            }
        }
        // Empfängerseite
        let rueck_tag = kalender::plus_geschaeftstage(tag_von(zeit), 2);
        let rueck_zeit = zeitpunkt(rueck_tag, NaiveTime::from_hms_opt(10, 0, 0).expect("Zeit"));
        for e in einzel {
            let ziel = e.gegen_iban.clone();
            let geschlossen = self
                .konten
                .get(&ziel)
                .map(|k| k.geschlossen)
                .or_else(|| self.fremd.get(&ziel).map(|f| f.geschlossen))
                .unwrap_or(false);
            if geschlossen {
                self.plane(
                    rueck_zeit,
                    Termin::Rueckueberweisung {
                        auftraggeber_iban: von.clone(),
                        einzelheit: e,
                    },
                );
            } else if self.konten.contains_key(&ziel) {
                let inhaber = self
                    .konten
                    .get(&von)
                    .map(|k| k.inhaber.clone())
                    .unwrap_or_default();
                let g = Einzelheit {
                    gegen_name: inhaber,
                    gegen_iban: von.clone(),
                    ..e.clone()
                };
                self.buchen(&ziel, e.betrag, ("PMNT", "RCDT", "ESCT"), vec![g], zeit);
            }
        }
    }

    fn lastschrift_einziehen(
        &mut self,
        zeit: DateTime<Utc>,
        partner: &str,
        msg_id: &str,
        block: iso::LastschriftBlock,
    ) {
        let tag = tag_von(zeit);
        let mut eingezogen = Vec::new();
        let mut abgelehnt = Vec::new();
        for p in &block.posten {
            let zahler = iban::normalisieren(&p.zahler_iban);
            if block.verfahren == Verfahren::B2b
                && !self
                    .b2b_mandate
                    .contains(&(zahler.clone(), p.mandat.clone()))
            {
                abgelehnt.push(iso::PostenStatus {
                    end_to_end: p.end_to_end.clone(),
                    status: "RJCT",
                    grund: Some("MD01"),
                });
                continue;
            }
            eingezogen.push(p.clone());
        }
        if !abgelehnt.is_empty() {
            self.statusbericht(
                partner,
                zeit,
                Statusbericht {
                    msg_id: String::new(),
                    erstellt: zeit,
                    orig_msg_id: msg_id.into(),
                    orig_msg_name: "pain.008".into(),
                    orig_anzahl: block.posten.len(),
                    gruppen_status: if eingezogen.is_empty() {
                        "RJCT"
                    } else {
                        "PART"
                    },
                    gruppen_grund: None,
                    bloecke: vec![iso::BlockStatus {
                        pmt_inf_id: block.pmt_inf_id.clone(),
                        posten: abgelehnt,
                    }],
                },
            );
        }
        if eingezogen.is_empty() {
            return;
        }
        let einzel: Vec<Einzelheit> = eingezogen
            .iter()
            .map(|p| Einzelheit {
                end_to_end: p.end_to_end.clone(),
                betrag: p.betrag.unwrap_or(0),
                gegen_name: p.zahler_name.clone(),
                gegen_iban: iban::normalisieren(&p.zahler_iban),
                zweck: p.zweck.clone(),
                mandat: Some(p.mandat.clone()),
                glaeubiger_id: Some(block.glaeubiger_id.clone()),
                rueckgabe_grund: None,
            })
            .collect();
        let unterfamilie = if block.verfahren == Verfahren::B2b {
            "BBDD"
        } else {
            "ESDD"
        };
        if block.sammelbuchung {
            let s: Cent = einzel.iter().map(|e| e.betrag).sum();
            self.buchen(
                &block.glaeubiger_iban,
                s,
                ("PMNT", "IDDT", unterfamilie),
                einzel.clone(),
                zeit,
            );
        } else {
            for e in &einzel {
                self.buchen(
                    &block.glaeubiger_iban,
                    e.betrag,
                    ("PMNT", "IDDT", unterfamilie),
                    vec![e.clone()],
                    zeit,
                );
            }
        }
        for e in einzel {
            let zahler = e.gegen_iban.clone();
            // Zahlerseite: eigene Konten werden belastet, fremde nach Regel/Deckung geprüft.
            let mut grund: Option<(String, u32)> = self.regeln.get(&zahler).cloned();
            if grund.is_none() {
                if let Some(k) = self.konten.get(&zahler) {
                    if k.geschlossen {
                        grund = Some(("AC04".into(), 2));
                    } else if k.saldo + k.kreditrahmen < e.betrag {
                        grund = Some(("AM04".into(), 2));
                    }
                } else if let Some(f) = self.fremd.get(&zahler) {
                    if f.geschlossen {
                        grund = Some(("AC04".into(), 2));
                    } else if f.deckung.is_some_and(|d| d < e.betrag) {
                        grund = Some(("AM04".into(), 2));
                    }
                }
            }
            if self.konten.contains_key(&zahler) && grund.is_none() {
                let gl = self
                    .konten
                    .get(&block.glaeubiger_iban)
                    .map(|k| k.inhaber.clone())
                    .unwrap_or_default();
                let z = Einzelheit {
                    gegen_name: gl,
                    gegen_iban: block.glaeubiger_iban.clone(),
                    ..e.clone()
                };
                self.buchen(
                    &zahler,
                    -e.betrag,
                    ("PMNT", "RDDT", unterfamilie),
                    vec![z],
                    zeit,
                );
            }
            let zurueck = grund.is_some();
            if let Some((g, tage)) = grund {
                let rt = kalender::plus_geschaeftstage(tag, tage.max(1));
                let rz = zeitpunkt(rt, NaiveTime::from_hms_opt(10, 0, 0).expect("Zeit"));
                self.plane(
                    rz,
                    Termin::Rueckgabe {
                        glaeubiger_iban: block.glaeubiger_iban.clone(),
                        einzelheit: e.clone(),
                        verfahren: block.verfahren,
                        grund: g,
                    },
                );
            }
            self.eingezogen.push(Eingezogen {
                end_to_end: e.end_to_end.clone(),
                glaeubiger_iban: block.glaeubiger_iban.clone(),
                zahler_iban: zahler,
                betrag: e.betrag,
                buchungstag: tag,
                verfahren: block.verfahren,
                einzelheit: e,
                zurueck,
            });
        }
    }

    fn tagesabschluss(&mut self, tag: NaiveDate, zeit: DateTime<Utc>) {
        let ibans: Vec<String> = self
            .konten
            .values()
            .filter(|k| k.partner.is_some())
            .map(|k| k.iban.clone())
            .collect();
        for i in ibans {
            let (partner, inhaber, buchungen, anfang, schluss, nr) = {
                let k = self.konten.get_mut(&i).expect("Konto");
                let seit = k.letzter_auszug;
                let neue: Vec<Buchung> = k
                    .buchungen
                    .iter()
                    .filter(|b| b.buchungstag <= tag && seit.is_none_or(|s| b.buchungstag > s))
                    .cloned()
                    .collect();
                if neue.is_empty() {
                    continue;
                }
                let summe: Cent = neue.iter().map(|b| b.betrag).sum();
                let anfang = k.saldo_letzter_auszug;
                let schluss = anfang + summe;
                k.auszug_nr += 1;
                k.saldo_letzter_auszug = schluss;
                k.letzter_auszug = Some(tag);
                (
                    k.partner.clone().expect("Partner"),
                    k.inhaber.clone(),
                    neue,
                    anfang,
                    schluss,
                    k.auszug_nr,
                )
            };
            let id = self.naechste_nummer();
            let xml = iso::camt_schreiben(&iso::Camt {
                art: CamtArt::Auszug053,
                msg_id: format!("EOP{id:010}"),
                erstellt: zeit,
                iban: &i,
                inhaber: &inhaber,
                folgenummer: nr,
                von: tag,
                bis: tag,
                salden: Some((anfang, schluss)),
                buchungen: &buchungen,
            });
            self.dokument(&partner, "EOP", "camt.053", xml, zeit);
        }
    }

    /// Nicht quittierte Dokumente eines Dienstes, älteste zuerst.
    pub fn offene_dokumente(&self, partner: &str, dienst: &str) -> Vec<&Dokument> {
        self.dokumente
            .iter()
            .filter(|d| d.partner == partner && d.dienst == dienst && !d.quittiert)
            .collect()
    }
}

fn gruppe_abgelehnt(msg_id: &str, name: &str, anzahl: usize, grund: &'static str) -> Statusbericht {
    Statusbericht {
        msg_id: String::new(),
        erstellt: Utc::now(),
        orig_msg_id: msg_id.into(),
        orig_msg_name: name.into(),
        orig_anzahl: anzahl,
        gruppen_status: "RJCT",
        gruppen_grund: Some(grund),
        bloecke: Vec::new(),
    }
}

/// Name für den Vergleich: Kleinbuchstaben, ohne Satzzeichen und Rechtsformen.
fn name_normal(n: &str) -> String {
    let klein = n.to_lowercase();
    let ohne: String = klein
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c.is_whitespace() {
                c
            } else {
                ' '
            }
        })
        .collect();
    ohne.split_whitespace()
        .filter(|w| {
            !matches!(
                *w,
                "gmbh"
                    | "ag"
                    | "kg"
                    | "og"
                    | "eu"
                    | "e"
                    | "u"
                    | "co"
                    | "mbh"
                    | "ing"
                    | "dr"
                    | "mag"
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Levenshtein-Abstand.
fn abstand(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut vorher: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut jetzt = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            let kosten = usize::from(a[i - 1] != b[j - 1]);
            jetzt[j] = (vorher[j] + 1)
                .min(jetzt[j - 1] + 1)
                .min(vorher[j - 1] + kosten);
        }
        vorher = jetzt;
    }
    vorher[b.len()]
}
