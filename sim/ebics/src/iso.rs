//! ISO-20022-Nachrichten: pain.001 und pain.008 lesen, pain.002 und camt.052/053/054 schreiben.
//!
//! Gelesen wird namensraumunabhängig über lokale Elementnamen, damit die Versionen
//! pain.001.001.03 bis .09 und pain.008.001.02 bis .08 angenommen werden.

use chrono::{DateTime, NaiveDate, Utc};
use roxmltree::{Document, Node};
use sim_kern::{Cent, betrag_lesen, betrag_text, xml::text as x};

/// Fehler, der die ganze Datei zurückweist (Gruppenstatus RJCT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DateiFehler {
    pub grund: &'static str,
    pub text: String,
}

fn fehler(grund: &'static str, text: impl Into<String>) -> DateiFehler {
    DateiFehler {
        grund,
        text: text.into(),
    }
}

fn kind<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn kinder<'a, 'i>(n: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> + 'a
where
    'i: 'a,
{
    n.children()
        .filter(move |c| c.is_element() && c.tag_name().name() == name)
}

/// Text am Pfad `a/b/c` unter `n`.
fn pfad(n: Node, p: &str) -> Option<String> {
    let mut akt = n;
    for teil in p.split('/') {
        akt = kind(akt, teil)?;
    }
    akt.text().map(|t| t.trim().to_string())
}

fn datum(t: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(t.get(..10)?, "%Y-%m-%d").ok()
}

// ---------------------------------------------------------------- pain.001

#[derive(Debug, Clone)]
pub struct Ueberweisung {
    pub end_to_end: String,
    pub betrag: Option<Cent>,
    pub waehrung: String,
    pub empfaenger_name: String,
    pub empfaenger_iban: String,
    pub zweck: String,
}

#[derive(Debug, Clone)]
pub struct UeberweisungsBlock {
    pub pmt_inf_id: String,
    pub ausfuehrung: NaiveDate,
    pub auftraggeber_name: String,
    pub auftraggeber_iban: String,
    pub sammelbuchung: bool,
    pub echtzeit: bool,
    pub posten: Vec<Ueberweisung>,
}

#[derive(Debug, Clone)]
pub struct Pain001 {
    pub msg_id: String,
    pub anzahl: usize,
    pub kontrollsumme: Option<Cent>,
    pub bloecke: Vec<UeberweisungsBlock>,
}

/// Liest pain.001 und prüft Gruppenkopf, Anzahl und Kontrollsumme.
pub fn pain001_lesen(xml: &str) -> Result<Pain001, DateiFehler> {
    let doc =
        Document::parse(xml).map_err(|e| fehler("FF01", format!("kein gültiges XML: {e}")))?;
    let wurzel = doc.root_element();
    let init =
        kind(wurzel, "CstmrCdtTrfInitn").ok_or_else(|| fehler("FF01", "CstmrCdtTrfInitn fehlt"))?;
    let kopf = kind(init, "GrpHdr").ok_or_else(|| fehler("FF01", "GrpHdr fehlt"))?;
    let msg_id = pfad(kopf, "MsgId")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fehler("FF01", "MsgId fehlt"))?;
    let anzahl: usize = pfad(kopf, "NbOfTxs")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| fehler("FF01", "NbOfTxs fehlt"))?;
    let kontrollsumme = match pfad(kopf, "CtrlSum") {
        Some(s) => Some(betrag_lesen(&s).ok_or_else(|| fehler("AM10", "CtrlSum ungültig"))?),
        None => None,
    };
    let mut bloecke = Vec::new();
    for pi in kinder(init, "PmtInf") {
        if pfad(pi, "PmtMtd").as_deref() != Some("TRF") {
            return Err(fehler("FF01", "PmtMtd muss TRF sein"));
        }
        let ausfuehrung = pfad(pi, "ReqdExctnDt/Dt")
            .or_else(|| pfad(pi, "ReqdExctnDt"))
            .and_then(|s| datum(&s))
            .ok_or_else(|| fehler("DT01", "ReqdExctnDt fehlt oder ungültig"))?;
        let echtzeit = pfad(pi, "PmtTpInf/LclInstrm/Cd").as_deref() == Some("INST");
        let mut posten = Vec::new();
        for tx in kinder(pi, "CdtTrfTxInf") {
            let amt = kind(tx, "Amt").and_then(|a| kind(a, "InstdAmt"));
            posten.push(Ueberweisung {
                end_to_end: pfad(tx, "PmtId/EndToEndId").unwrap_or_default(),
                betrag: amt.and_then(|a| a.text()).and_then(betrag_lesen),
                waehrung: amt
                    .and_then(|a| a.attribute("Ccy"))
                    .unwrap_or("")
                    .to_string(),
                empfaenger_name: pfad(tx, "Cdtr/Nm").unwrap_or_default(),
                empfaenger_iban: pfad(tx, "CdtrAcct/Id/IBAN").unwrap_or_default(),
                zweck: pfad(tx, "RmtInf/Ustrd").unwrap_or_default(),
            });
        }
        bloecke.push(UeberweisungsBlock {
            pmt_inf_id: pfad(pi, "PmtInfId").unwrap_or_default(),
            ausfuehrung,
            auftraggeber_name: pfad(pi, "Dbtr/Nm").unwrap_or_default(),
            auftraggeber_iban: pfad(pi, "DbtrAcct/Id/IBAN").unwrap_or_default(),
            sammelbuchung: pfad(pi, "BtchBookg").map(|s| s != "false").unwrap_or(true),
            echtzeit,
            posten,
        });
    }
    let gezaehlt: usize = bloecke.iter().map(|b| b.posten.len()).sum();
    if gezaehlt == 0 {
        return Err(fehler("FF01", "keine Überweisung enthalten"));
    }
    if gezaehlt != anzahl {
        return Err(fehler(
            "AM18",
            format!("NbOfTxs {anzahl}, enthalten {gezaehlt}"),
        ));
    }
    if let Some(ks) = kontrollsumme {
        let summe: Cent = bloecke
            .iter()
            .flat_map(|b| &b.posten)
            .map(|p| p.betrag.unwrap_or(0))
            .sum();
        if summe != ks {
            return Err(fehler(
                "AM10",
                format!("CtrlSum {} statt {}", betrag_text(ks), betrag_text(summe)),
            ));
        }
    }
    Ok(Pain001 {
        msg_id,
        anzahl,
        kontrollsumme,
        bloecke,
    })
}

// ---------------------------------------------------------------- pain.008

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verfahren {
    Core,
    B2b,
}

#[derive(Debug, Clone)]
pub struct Lastschrift {
    pub end_to_end: String,
    pub betrag: Option<Cent>,
    pub waehrung: String,
    pub mandat: String,
    pub mandat_datum: Option<NaiveDate>,
    pub zahler_name: String,
    pub zahler_iban: String,
    pub zweck: String,
}

#[derive(Debug, Clone)]
pub struct LastschriftBlock {
    pub pmt_inf_id: String,
    pub verfahren: Verfahren,
    pub sequenz: String,
    pub faelligkeit: NaiveDate,
    pub glaeubiger_name: String,
    pub glaeubiger_iban: String,
    pub glaeubiger_id: String,
    pub sammelbuchung: bool,
    pub posten: Vec<Lastschrift>,
}

#[derive(Debug, Clone)]
pub struct Pain008 {
    pub msg_id: String,
    pub anzahl: usize,
    pub kontrollsumme: Option<Cent>,
    pub bloecke: Vec<LastschriftBlock>,
}

/// Prüft eine SEPA-Gläubiger-Identifikationsnummer (z. B. AT61ZZZ01234567890):
/// Land, Prüfziffer (Modulo 97 über die nationale Kennung ohne Geschäftsbereich), Länge.
pub fn glaeubiger_id_gueltig(id: &str) -> bool {
    let id = id.trim().to_ascii_uppercase();
    if id.len() < 8
        || id.len() > 35
        || !id.is_ascii()
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        return false;
    }
    let b = id.as_bytes();
    if !b[0].is_ascii_uppercase()
        || !b[1].is_ascii_uppercase()
        || !b[2].is_ascii_digit()
        || !b[3].is_ascii_digit()
    {
        return false;
    }
    let national = &id[7..];
    let pruef = format!("{national}{}00", &id[..2]);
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
    let soll = 98 - rest;
    id[2..4].parse::<u32>().ok() == Some(soll)
}

pub fn pain008_lesen(xml: &str) -> Result<Pain008, DateiFehler> {
    let doc =
        Document::parse(xml).map_err(|e| fehler("FF01", format!("kein gültiges XML: {e}")))?;
    let wurzel = doc.root_element();
    let init = kind(wurzel, "CstmrDrctDbtInitn")
        .ok_or_else(|| fehler("FF01", "CstmrDrctDbtInitn fehlt"))?;
    let kopf = kind(init, "GrpHdr").ok_or_else(|| fehler("FF01", "GrpHdr fehlt"))?;
    let msg_id = pfad(kopf, "MsgId")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fehler("FF01", "MsgId fehlt"))?;
    let anzahl: usize = pfad(kopf, "NbOfTxs")
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| fehler("FF01", "NbOfTxs fehlt"))?;
    let kontrollsumme = match pfad(kopf, "CtrlSum") {
        Some(s) => Some(betrag_lesen(&s).ok_or_else(|| fehler("AM10", "CtrlSum ungültig"))?),
        None => None,
    };
    let mut bloecke = Vec::new();
    for pi in kinder(init, "PmtInf") {
        if pfad(pi, "PmtMtd").as_deref() != Some("DD") {
            return Err(fehler("FF01", "PmtMtd muss DD sein"));
        }
        let verfahren = match pfad(pi, "PmtTpInf/LclInstrm/Cd").as_deref() {
            Some("CORE") => Verfahren::Core,
            Some("B2B") => Verfahren::B2b,
            _ => return Err(fehler("FF01", "LclInstrm muss CORE oder B2B sein")),
        };
        let sequenz = pfad(pi, "PmtTpInf/SeqTp").unwrap_or_default();
        if !matches!(sequenz.as_str(), "FRST" | "RCUR" | "OOFF" | "FNAL") {
            return Err(fehler("FF01", "SeqTp ungültig"));
        }
        let faelligkeit = pfad(pi, "ReqdColltnDt")
            .and_then(|s| datum(&s))
            .ok_or_else(|| fehler("DT01", "ReqdColltnDt fehlt"))?;
        let glaeubiger_id = pfad(pi, "CdtrSchmeId/Id/PrvtId/Othr/Id").unwrap_or_default();
        if !glaeubiger_id_gueltig(&glaeubiger_id) {
            return Err(fehler(
                "CH16",
                format!("Gläubiger-ID ungültig: {glaeubiger_id}"),
            ));
        }
        let mut posten = Vec::new();
        for tx in kinder(pi, "DrctDbtTxInf") {
            let amt = kind(tx, "InstdAmt");
            posten.push(Lastschrift {
                end_to_end: pfad(tx, "PmtId/EndToEndId").unwrap_or_default(),
                betrag: amt.and_then(|a| a.text()).and_then(betrag_lesen),
                waehrung: amt
                    .and_then(|a| a.attribute("Ccy"))
                    .unwrap_or("")
                    .to_string(),
                mandat: pfad(tx, "DrctDbtTx/MndtRltdInf/MndtId").unwrap_or_default(),
                mandat_datum: pfad(tx, "DrctDbtTx/MndtRltdInf/DtOfSgntr").and_then(|s| datum(&s)),
                zahler_name: pfad(tx, "Dbtr/Nm").unwrap_or_default(),
                zahler_iban: pfad(tx, "DbtrAcct/Id/IBAN").unwrap_or_default(),
                zweck: pfad(tx, "RmtInf/Ustrd").unwrap_or_default(),
            });
        }
        bloecke.push(LastschriftBlock {
            pmt_inf_id: pfad(pi, "PmtInfId").unwrap_or_default(),
            verfahren,
            sequenz,
            faelligkeit,
            glaeubiger_name: pfad(pi, "Cdtr/Nm").unwrap_or_default(),
            glaeubiger_iban: pfad(pi, "CdtrAcct/Id/IBAN").unwrap_or_default(),
            glaeubiger_id,
            sammelbuchung: pfad(pi, "BtchBookg").map(|s| s != "false").unwrap_or(true),
            posten,
        });
    }
    let gezaehlt: usize = bloecke.iter().map(|b| b.posten.len()).sum();
    if gezaehlt == 0 {
        return Err(fehler("FF01", "keine Lastschrift enthalten"));
    }
    if gezaehlt != anzahl {
        return Err(fehler(
            "AM18",
            format!("NbOfTxs {anzahl}, enthalten {gezaehlt}"),
        ));
    }
    if let Some(ks) = kontrollsumme {
        let summe: Cent = bloecke
            .iter()
            .flat_map(|b| &b.posten)
            .map(|p| p.betrag.unwrap_or(0))
            .sum();
        if summe != ks {
            return Err(fehler(
                "AM10",
                format!("CtrlSum {} statt {}", betrag_text(ks), betrag_text(summe)),
            ));
        }
    }
    Ok(Pain008 {
        msg_id,
        anzahl,
        kontrollsumme,
        bloecke,
    })
}

// ---------------------------------------------------------------- pain.002

#[derive(Debug, Clone)]
pub struct PostenStatus {
    pub end_to_end: String,
    pub status: &'static str,
    pub grund: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct BlockStatus {
    pub pmt_inf_id: String,
    pub posten: Vec<PostenStatus>,
}

#[derive(Debug, Clone)]
pub struct Statusbericht {
    pub msg_id: String,
    pub erstellt: DateTime<Utc>,
    pub orig_msg_id: String,
    pub orig_msg_name: String,
    pub orig_anzahl: usize,
    pub gruppen_status: &'static str,
    pub gruppen_grund: Option<&'static str>,
    pub bloecke: Vec<BlockStatus>,
}

pub fn pain002_schreiben(s: &Statusbericht) -> String {
    let mut o = String::new();
    o.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    o.push_str(
        r#"<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pain.002.001.10"><CstmrPmtStsRpt>"#,
    );
    o.push_str(&format!(
        "<GrpHdr><MsgId>{}</MsgId><CreDtTm>{}</CreDtTm></GrpHdr>",
        x(&s.msg_id),
        s.erstellt.format("%Y-%m-%dT%H:%M:%SZ")
    ));
    o.push_str(&format!(
        "<OrgnlGrpInfAndSts><OrgnlMsgId>{}</OrgnlMsgId><OrgnlMsgNmId>{}</OrgnlMsgNmId><OrgnlNbOfTxs>{}</OrgnlNbOfTxs><GrpSts>{}</GrpSts>",
        x(&s.orig_msg_id),
        x(&s.orig_msg_name),
        s.orig_anzahl,
        s.gruppen_status
    ));
    if let Some(g) = s.gruppen_grund {
        o.push_str(&format!("<StsRsnInf><Rsn><Cd>{g}</Cd></Rsn></StsRsnInf>"));
    }
    o.push_str("</OrgnlGrpInfAndSts>");
    for b in &s.bloecke {
        o.push_str(&format!(
            "<OrgnlPmtInfAndSts><OrgnlPmtInfId>{}</OrgnlPmtInfId>",
            x(&b.pmt_inf_id)
        ));
        for p in &b.posten {
            o.push_str(&format!(
                "<TxInfAndSts><OrgnlEndToEndId>{}</OrgnlEndToEndId><TxSts>{}</TxSts>",
                x(&p.end_to_end),
                p.status
            ));
            if let Some(g) = p.grund {
                o.push_str(&format!("<StsRsnInf><Rsn><Cd>{g}</Cd></Rsn></StsRsnInf>"));
            }
            o.push_str("</TxInfAndSts>");
        }
        o.push_str("</OrgnlPmtInfAndSts>");
    }
    o.push_str("</CstmrPmtStsRpt></Document>");
    o
}

// ---------------------------------------------------------------- camt

/// Einzelheit einer Buchung (eine Transaktion; Sammelbuchungen haben mehrere).
#[derive(Debug, Clone, serde::Serialize)]
pub struct Einzelheit {
    pub end_to_end: String,
    pub betrag: Cent,
    pub gegen_name: String,
    pub gegen_iban: String,
    pub zweck: String,
    pub mandat: Option<String>,
    pub glaeubiger_id: Option<String>,
    pub rueckgabe_grund: Option<String>,
}

/// Eine Buchung auf einem Konto. `betrag` ist positiv bei Gutschrift, negativ bei Belastung.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Buchung {
    pub referenz: String,
    pub buchungstag: NaiveDate,
    pub valuta: NaiveDate,
    pub betrag: Cent,
    /// Geschäftsvorfallcode (Domain, Familie, Unterfamilie), z. B. PMNT/RCDT/ESCT.
    pub code: (String, String, String),
    pub storno: bool,
    pub einzelheiten: Vec<Einzelheit>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CamtArt {
    /// camt.052 untertägiger Kontobericht
    Bericht052,
    /// camt.053 Tagesauszug
    Auszug053,
    /// camt.054 Einzelbenachrichtigung
    Avis054,
}

pub struct Camt<'a> {
    pub art: CamtArt,
    pub msg_id: String,
    pub erstellt: DateTime<Utc>,
    pub iban: &'a str,
    pub inhaber: &'a str,
    pub folgenummer: u32,
    pub von: NaiveDate,
    pub bis: NaiveDate,
    /// Anfangs- und Schlusssaldo (nur camt.052/053).
    pub salden: Option<(Cent, Cent)>,
    pub buchungen: &'a [Buchung],
}

fn saldo_xml(art: &str, betrag: Cent, tag: NaiveDate) -> String {
    let ind = if betrag < 0 { "DBIT" } else { "CRDT" };
    format!(
        "<Bal><Tp><CdOrPrtry><Cd>{art}</Cd></CdOrPrtry></Tp><Amt Ccy=\"EUR\">{}</Amt><CdtDbtInd>{ind}</CdtDbtInd><Dt><Dt>{tag}</Dt></Dt></Bal>",
        betrag_text(betrag.abs())
    )
}

fn buchung_xml(b: &Buchung) -> String {
    let ind = if b.betrag < 0 { "DBIT" } else { "CRDT" };
    let mut o = format!(
        "<Ntry><NtryRef>{}</NtryRef><Amt Ccy=\"EUR\">{}</Amt><CdtDbtInd>{ind}</CdtDbtInd>",
        x(&b.referenz),
        betrag_text(b.betrag.abs())
    );
    if b.storno {
        o.push_str("<RvslInd>true</RvslInd>");
    }
    o.push_str(&format!(
        "<Sts><Cd>BOOK</Cd></Sts><BookgDt><Dt>{}</Dt></BookgDt><ValDt><Dt>{}</Dt></ValDt><AcctSvcrRef>{}</AcctSvcrRef>",
        b.buchungstag,
        b.valuta,
        x(&b.referenz)
    ));
    o.push_str(&format!(
        "<BkTxCd><Domn><Cd>{}</Cd><Fmly><Cd>{}</Cd><SubFmlyCd>{}</SubFmlyCd></Fmly></Domn></BkTxCd>",
        b.code.0, b.code.1, b.code.2
    ));
    o.push_str("<NtryDtls>");
    if b.einzelheiten.len() > 1 {
        o.push_str(&format!(
            "<Btch><NbOfTxs>{}</NbOfTxs><TtlAmt Ccy=\"EUR\">{}</TtlAmt><CdtDbtInd>{ind}</CdtDbtInd></Btch>",
            b.einzelheiten.len(),
            betrag_text(b.betrag.abs())
        ));
    }
    for e in &b.einzelheiten {
        o.push_str("<TxDtls><Refs>");
        o.push_str(&format!(
            "<EndToEndId>{}</EndToEndId>",
            x(if e.end_to_end.is_empty() {
                "NOTPROVIDED"
            } else {
                &e.end_to_end
            })
        ));
        if let Some(m) = &e.mandat {
            o.push_str(&format!("<MndtId>{}</MndtId>", x(m)));
        }
        o.push_str("</Refs>");
        o.push_str(&format!(
            "<Amt Ccy=\"EUR\">{}</Amt>",
            betrag_text(e.betrag.abs())
        ));
        // Gegenpartei: bei Gutschrift der Zahler (Dbtr), bei Belastung der Empfänger (Cdtr).
        let rolle = if b.betrag < 0 { "Cdtr" } else { "Dbtr" };
        o.push_str(&format!(
            "<RltdPties><{rolle}><Pty><Nm>{}</Nm></Pty></{rolle}><{rolle}Acct><Id><IBAN>{}</IBAN></Id></{rolle}Acct>",
            x(&e.gegen_name),
            x(&e.gegen_iban)
        ));
        if let Some(g) = &e.glaeubiger_id {
            o.push_str(&format!("<Cdtr><Id><PrvtId><Othr><Id>{}</Id><SchmeNm><Prtry>SEPA</Prtry></SchmeNm></Othr></PrvtId></Id></Cdtr>", x(g)));
        }
        o.push_str("</RltdPties>");
        if !e.zweck.is_empty() {
            o.push_str(&format!("<RmtInf><Ustrd>{}</Ustrd></RmtInf>", x(&e.zweck)));
        }
        if let Some(r) = &e.rueckgabe_grund {
            o.push_str(&format!("<RtrInf><Rsn><Cd>{}</Cd></Rsn></RtrInf>", x(r)));
        }
        o.push_str("</TxDtls>");
    }
    o.push_str("</NtryDtls></Ntry>");
    o
}

pub fn camt_schreiben(c: &Camt) -> String {
    let (ns, wurzel, block) = match c.art {
        CamtArt::Bericht052 => ("camt.052.001.08", "BkToCstmrAcctRpt", "Rpt"),
        CamtArt::Auszug053 => ("camt.053.001.08", "BkToCstmrStmt", "Stmt"),
        CamtArt::Avis054 => ("camt.054.001.08", "BkToCstmrDbtCdtNtfctn", "Ntfctn"),
    };
    let zeit = c.erstellt.format("%Y-%m-%dT%H:%M:%SZ");
    let mut o = String::new();
    o.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    o.push_str(&format!(
        "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:{ns}\"><{wurzel}>"
    ));
    o.push_str(&format!(
        "<GrpHdr><MsgId>{}</MsgId><CreDtTm>{zeit}</CreDtTm></GrpHdr>",
        x(&c.msg_id)
    ));
    o.push_str(&format!(
        "<{block}><Id>{}-{}</Id><ElctrncSeqNb>{}</ElctrncSeqNb><CreDtTm>{zeit}</CreDtTm>",
        x(&c.msg_id),
        c.folgenummer,
        c.folgenummer
    ));
    o.push_str(&format!(
        "<FrToDt><FrDtTm>{}T00:00:00</FrDtTm><ToDtTm>{}T23:59:59</ToDtTm></FrToDt>",
        c.von, c.bis
    ));
    o.push_str(&format!(
        "<Acct><Id><IBAN>{}</IBAN></Id><Ccy>EUR</Ccy><Ownr><Nm>{}</Nm></Ownr><Svcr><FinInstnId><BICFI>PPCSATW1XXX</BICFI></FinInstnId></Svcr></Acct>",
        x(c.iban),
        x(c.inhaber)
    ));
    if let Some((anfang, schluss)) = c.salden {
        let (a, s) = if c.art == CamtArt::Bericht052 {
            ("OPBD", "ITBD")
        } else {
            ("PRCD", "CLBD")
        };
        o.push_str(&saldo_xml(a, anfang, c.von));
        o.push_str(&saldo_xml(s, schluss, c.bis));
    }
    for b in c.buchungen {
        o.push_str(&buchung_xml(b));
    }
    o.push_str(&format!("</{block}></{wurzel}></Document>"));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glaeubiger_id() {
        // Beispiel aus den Unterlagen der Deutschen Bundesbank
        assert!(glaeubiger_id_gueltig("DE98ZZZ09999999999"));
        assert!(!glaeubiger_id_gueltig("DE97ZZZ09999999999"));
        assert!(!glaeubiger_id_gueltig("kurz"));
    }

    #[test]
    fn pain001_kontrollsumme() {
        let xml = r#"<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pain.001.001.09"><CstmrCdtTrfInitn>
<GrpHdr><MsgId>M1</MsgId><CreDtTm>2026-12-08T10:00:00</CreDtTm><NbOfTxs>1</NbOfTxs><CtrlSum>10.00</CtrlSum></GrpHdr>
<PmtInf><PmtInfId>P1</PmtInfId><PmtMtd>TRF</PmtMtd><ReqdExctnDt><Dt>2026-12-09</Dt></ReqdExctnDt><Dbtr><Nm>PPC</Nm></Dbtr><DbtrAcct><Id><IBAN>AT611904300234573201</IBAN></Id></DbtrAcct>
<CdtTrfTxInf><PmtId><EndToEndId>E1</EndToEndId></PmtId><Amt><InstdAmt Ccy="EUR">12.00</InstdAmt></Amt><Cdtr><Nm>X</Nm></Cdtr><CdtrAcct><Id><IBAN>DE89370400440532013000</IBAN></Id></CdtrAcct></CdtTrfTxInf>
</PmtInf></CstmrCdtTrfInitn></Document>"#;
        let e = pain001_lesen(xml).unwrap_err();
        assert_eq!(e.grund, "AM10");
        let ok = xml.replace("<CtrlSum>10.00</CtrlSum>", "<CtrlSum>12.00</CtrlSum>");
        let p = pain001_lesen(&ok).unwrap();
        assert_eq!(p.bloecke[0].posten[0].betrag, Some(1200));
        assert!(p.bloecke[0].sammelbuchung);
    }
}
