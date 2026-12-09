//! Szenarien SIM-01 bis SIM-10 aus dem Plan (Kap. 31) gegen die virtuelle Bank.

use chrono::{Duration, NaiveDate, NaiveTime};
use ebics_sim::bank::{Bank, Einstellungen, zeitpunkt};
use ebics_sim::ebics::Status;
use ebics_sim::kunde::{Antwort, Kunde};
use sim_kern::{Uhr, iban};

const PPC: &str = "AT611904300234573201";
const KUNDE_A: &str = "DE89370400440532013000";
const GLAEUBIGER_ID: &str = "DE98ZZZ09999999999";

fn um(j: i32, m: u32, t: u32, h: u32, min: u32) -> chrono::DateTime<chrono::Utc> {
    zeitpunkt(
        NaiveDate::from_ymd_opt(j, m, t).unwrap(),
        NaiveTime::from_hms_opt(h, min, 0).unwrap(),
    )
}

/// Bank mit freigeschaltetem Teilnehmer PPC/WOLF und Firmenkonto.
fn aufbau(start: chrono::DateTime<chrono::Utc>) -> (Bank, Kunde) {
    let mut bank = Bank::neu(Uhr::fest(start), Einstellungen::default(), 1024);
    bank.teilnehmer.insert(
        ("PPC".into(), "WOLF".into()),
        ebics_sim::ebics::Teilnehmer::neu("PPC", "WOLF", "Wolfgang"),
    );
    bank.konto_anlegen(
        PPC,
        "PPC Penguin Power Communication",
        Some("PPC"),
        1_000_000,
        0,
    )
    .unwrap();
    bank.fremdkonto(KUNDE_A, "Muster GmbH", false, None)
        .unwrap();
    let kunde = Kunde::neu("PPCSIM", "PPC", "WOLF", 1024);
    let a = Antwort::lesen(&bank.ebics(&kunde.ini())).unwrap();
    assert!(a.ok(), "INI {a:?}");
    let a = Antwort::lesen(&bank.ebics(&kunde.hia())).unwrap();
    assert!(a.ok(), "HIA {a:?}");
    assert_eq!(
        bank.teilnehmer[&("PPC".into(), "WOLF".into())].status,
        Status::Eingereicht
    );
    bank.teilnehmer
        .get_mut(&("PPC".into(), "WOLF".into()))
        .unwrap()
        .status = Status::Bereit;
    (bank, kunde)
}

fn pain001(msg_id: &str, datum: &str, posten: &[(&str, &str, &str, &str)], sammel: bool) -> String {
    let summe: i64 = posten
        .iter()
        .map(|p| sim_kern::betrag_lesen(p.3).unwrap())
        .sum();
    let mut tx = String::new();
    for (e2e, name, ziel, betrag) in posten {
        tx.push_str(&format!(
            "<CdtTrfTxInf><PmtId><EndToEndId>{e2e}</EndToEndId></PmtId><Amt><InstdAmt Ccy=\"EUR\">{betrag}</InstdAmt></Amt><Cdtr><Nm>{name}</Nm></Cdtr><CdtrAcct><Id><IBAN>{ziel}</IBAN></Id></CdtrAcct><RmtInf><Ustrd>Erstattung {e2e}</Ustrd></RmtInf></CdtTrfTxInf>"
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:pain.001.001.09\"><CstmrCdtTrfInitn><GrpHdr><MsgId>{msg_id}</MsgId><CreDtTm>2026-12-08T09:00:00</CreDtTm><NbOfTxs>{}</NbOfTxs><CtrlSum>{}</CtrlSum><InitgPty><Nm>PPC</Nm></InitgPty></GrpHdr><PmtInf><PmtInfId>{msg_id}-1</PmtInfId><PmtMtd>TRF</PmtMtd><BtchBookg>{sammel}</BtchBookg><PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl></PmtTpInf><ReqdExctnDt><Dt>{datum}</Dt></ReqdExctnDt><Dbtr><Nm>PPC</Nm></Dbtr><DbtrAcct><Id><IBAN>{PPC}</IBAN></Id></DbtrAcct><DbtrAgt><FinInstnId><BICFI>PPCSATW1XXX</BICFI></FinInstnId></DbtrAgt>{tx}</PmtInf></CstmrCdtTrfInitn></Document>",
        posten.len(),
        sim_kern::betrag_text(summe)
    )
}

fn pain008(
    msg_id: &str,
    verfahren: &str,
    faellig: &str,
    posten: &[(&str, &str, &str, &str)],
) -> String {
    let summe: i64 = posten
        .iter()
        .map(|p| sim_kern::betrag_lesen(p.3).unwrap())
        .sum();
    let mut tx = String::new();
    for (e2e, name, zahler, betrag) in posten {
        tx.push_str(&format!(
            "<DrctDbtTxInf><PmtId><EndToEndId>{e2e}</EndToEndId></PmtId><InstdAmt Ccy=\"EUR\">{betrag}</InstdAmt><DrctDbtTx><MndtRltdInf><MndtId>M-{e2e}</MndtId><DtOfSgntr>2026-11-01</DtOfSgntr></MndtRltdInf></DrctDbtTx><Dbtr><Nm>{name}</Nm></Dbtr><DbtrAcct><Id><IBAN>{zahler}</IBAN></Id></DbtrAcct><RmtInf><Ustrd>Abo {e2e}</Ustrd></RmtInf></DrctDbtTxInf>"
        ));
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:pain.008.001.08\"><CstmrDrctDbtInitn><GrpHdr><MsgId>{msg_id}</MsgId><CreDtTm>2026-12-08T09:00:00</CreDtTm><NbOfTxs>{}</NbOfTxs><CtrlSum>{}</CtrlSum><InitgPty><Nm>PPC</Nm></InitgPty></GrpHdr><PmtInf><PmtInfId>{msg_id}-1</PmtInfId><PmtMtd>DD</PmtMtd><BtchBookg>true</BtchBookg><PmtTpInf><SvcLvl><Cd>SEPA</Cd></SvcLvl><LclInstrm><Cd>{verfahren}</Cd></LclInstrm><SeqTp>RCUR</SeqTp></PmtTpInf><ReqdColltnDt>{faellig}</ReqdColltnDt><Cdtr><Nm>PPC</Nm></Cdtr><CdtrAcct><Id><IBAN>{PPC}</IBAN></Id></CdtrAcct><CdtrAgt><FinInstnId><BICFI>PPCSATW1XXX</BICFI></FinInstnId></CdtrAgt><CdtrSchmeId><Id><PrvtId><Othr><Id>{GLAEUBIGER_ID}</Id><SchmeNm><Prtry>SEPA</Prtry></SchmeNm></Othr></PrvtId></Id></CdtrSchmeId>{tx}</PmtInf></CstmrDrctDbtInitn></Document>",
        posten.len(),
        sim_kern::betrag_text(summe)
    )
}

fn hochladen(
    bank: &mut Bank,
    kunde: &mut Kunde,
    dienst: &str,
    nachricht: &str,
    xml: &str,
) -> Antwort {
    let mut senden = |x: &str| bank.ebics(x);
    kunde
        .hochladen(&mut senden, dienst, nachricht, xml.as_bytes())
        .unwrap()
}

fn holen(
    bank: &mut Bank,
    kunde: &mut Kunde,
    dienst: &str,
    nachricht: &str,
    quittieren: bool,
) -> Option<String> {
    let mut senden = |x: &str| bank.ebics(x);
    kunde
        .herunterladen(&mut senden, dienst, nachricht, quittieren)
        .unwrap()
}

/// Alle offenen Statusberichte abholen und quittieren.
fn alle_psr(bank: &mut Bank, kunde: &mut Kunde) -> Vec<String> {
    let mut v = Vec::new();
    while let Some(d) = holen(bank, kunde, "PSR", "pain.002", true) {
        v.push(d);
    }
    v
}

fn alle(bank: &mut Bank, kunde: &mut Kunde, dienst: &str, nachricht: &str) -> Vec<String> {
    let mut v = Vec::new();
    while let Some(d) = holen(bank, kunde, dienst, nachricht, true) {
        v.push(d);
    }
    v
}

fn saldo(bank: &Bank, i: &str) -> i64 {
    bank.konten[&iban::normalisieren(i)].saldo
}

#[test]
fn hev_und_hpb() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let hev = bank.ebics(&kunde.hev());
    assert!(
        hev.contains("<ReturnCode>000000</ReturnCode>") && hev.contains("ProtocolVersion=\"H005\""),
        "{hev}"
    );
    let a = Antwort::lesen(&bank.ebics(&kunde.hpb())).unwrap();
    assert!(a.ok());
    assert!(a.daten.is_some(), "HPB liefert Bankschlüssel");
}

#[test]
fn sim_01_ohne_freischaltung_abgelehnt() {
    let mut bank = Bank::neu(
        Uhr::fest(um(2026, 12, 8, 9, 0)),
        Einstellungen::default(),
        1024,
    );
    bank.teilnehmer.insert(
        ("PPC".into(), "WOLF".into()),
        ebics_sim::ebics::Teilnehmer::neu("PPC", "WOLF", "W"),
    );
    bank.konto_anlegen(PPC, "PPC", Some("PPC"), 0, 0).unwrap();
    let mut kunde = Kunde::neu("PPCSIM", "PPC", "WOLF", 1024);
    bank.ebics(&kunde.ini());
    bank.ebics(&kunde.hia());
    let xml = pain001(
        "M-SIM01",
        "2026-12-08",
        &[("E1", "Muster", KUNDE_A, "1.00")],
        true,
    );
    let a = hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml);
    assert_eq!(a.technisch, "091002", "vor Freischaltung");
    // unbekannter Teilnehmer
    let mut fremd = Kunde::neu("PPCSIM", "PPC", "NIEMAND", 1024);
    let a = Antwort::lesen(&bank.ebics(&fremd.btd("EOP", "camt.053"))).unwrap();
    assert_eq!(a.technisch, "091003");
    // nach Freischaltung (INI-Brief)
    bank.teilnehmer
        .get_mut(&("PPC".into(), "WOLF".into()))
        .unwrap()
        .status = Status::Bereit;
    let a = hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml);
    assert!(a.ok(), "{a:?}");
    assert!(a.auftrag.is_some(), "OrderID zurück");
}

#[test]
fn sim_02_falsche_unterschrift() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let xml = pain001(
        "M-SIM02",
        "2026-12-08",
        &[("E1", "Muster", KUNDE_A, "1.00")],
        true,
    );
    let falsch = kunde.unterschrift(b"etwas anderes");
    let (init, segmente) = kunde.btu("SCT", "pain.001", xml.as_bytes(), Some(falsch));
    let a = Antwort::lesen(&bank.ebics(&init)).unwrap();
    assert!(a.ok());
    let tx = a.transaktion.unwrap();
    let a = Antwort::lesen(&bank.ebics(&kunde.segment(&tx, 1, true, &segmente[0]))).unwrap();
    assert_eq!(a.fachlich, "091301");
    assert!(
        alle_psr(&mut bank, &mut kunde).is_empty(),
        "kein Statusbericht, Auftrag nicht verarbeitet"
    );
    assert_eq!(saldo(&bank, PPC), 1_000_000);
}

#[test]
fn sim_03_doppelte_msgid() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let xml = pain001(
        "M-SIM03",
        "2026-12-08",
        &[("E1", "Muster GmbH", KUNDE_A, "25.00")],
        true,
    );
    assert!(hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml).ok());
    assert!(
        hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml).ok(),
        "EBICS nimmt an, fachlich abgelehnt"
    );
    let psr = alle_psr(&mut bank, &mut kunde);
    assert_eq!(psr.len(), 2);
    assert!(psr[0].contains("<GrpSts>ACCP</GrpSts>"));
    assert!(psr[1].contains("<GrpSts>RJCT</GrpSts>") && psr[1].contains("<Cd>DU01</Cd>"));
    bank.uhr.vorstellen(Duration::hours(1));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_000_000 - 2500, "genau eine Belastung");
}

#[test]
fn sim_04_annahmeschluss_vor_feiertagen() {
    // Do 24.12.2026 15:30: nach Annahmeschluss; 25./26.12. TARGET-Feiertage, 27.12. Sonntag → Mo 28.12.
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 24, 15, 30));
    let xml = pain001(
        "M-SIM04",
        "2026-12-24",
        &[("E1", "Muster GmbH", KUNDE_A, "10.00")],
        true,
    );
    assert!(hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml).ok());
    bank.uhr.setzen(um(2026, 12, 27, 23, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_000_000, "noch nicht ausgeführt");
    bank.uhr.setzen(um(2026, 12, 28, 9, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 999_000);
    let b = bank.konten[PPC].buchungen.last().unwrap();
    assert_eq!(
        b.buchungstag,
        NaiveDate::from_ymd_opt(2026, 12, 28).unwrap()
    );
}

#[test]
fn sim_05_empfaengerpruefung() {
    let (bank, _) = aufbau(um(2026, 12, 8, 9, 0));
    assert_eq!(bank.empfaengerpruefung(KUNDE_A, "Muster GmbH").0, "MTCH");
    assert_eq!(
        bank.empfaengerpruefung(KUNDE_A, "Muster").0,
        "MTCH",
        "Rechtsform zählt nicht"
    );
    let (c, n) = bank.empfaengerpruefung(KUNDE_A, "Mustr GmbH");
    assert_eq!(c, "CMTC");
    assert_eq!(n.as_deref(), Some("Muster GmbH"));
    assert_eq!(bank.empfaengerpruefung(KUNDE_A, "Ganz Anders KG").0, "NMTC");
    assert_eq!(
        bank.empfaengerpruefung("AT483200000012345864", "Wer auch immer")
            .0,
        "NOAP"
    );
}

#[test]
fn sim_06_b2b_ohne_mandat() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let zahler2 = iban::at("32000", "12345678");
    bank.fremdkonto(&zahler2, "Zweite Firma", false, None)
        .unwrap();
    bank.b2b_mandate
        .insert((iban::normalisieren(&zahler2), "M-L2".into()));
    let xml = pain008(
        "D-SIM06",
        "B2B",
        "2026-12-10",
        &[
            ("L1", "Muster GmbH", KUNDE_A, "100.00"),
            ("L2", "Zweite Firma", &zahler2, "50.00"),
        ],
    );
    assert!(hochladen(&mut bank, &mut kunde, "SDD", "pain.008", &xml).ok());
    let psr = alle_psr(&mut bank, &mut kunde);
    assert!(psr[0].contains("<GrpSts>ACCP</GrpSts>"), "{}", psr[0]);
    bank.uhr.setzen(um(2026, 12, 10, 9, 0));
    bank.verarbeiten();
    let psr = alle_psr(&mut bank, &mut kunde);
    assert_eq!(psr.len(), 1);
    assert!(
        psr[0].contains("<OrgnlEndToEndId>L1</OrgnlEndToEndId><TxSts>RJCT</TxSts>")
            && psr[0].contains("<Cd>MD01</Cd>"),
        "{}",
        psr[0]
    );
    assert_eq!(saldo(&bank, PPC), 1_000_000 + 5000, "nur L2 gutgeschrieben");
    let avis = alle(&mut bank, &mut kunde, "REP", "camt.054");
    assert!(
        avis.iter()
            .any(|a| a.contains("<SubFmlyCd>BBDD</SubFmlyCd>"))
    );
}

#[test]
fn sim_07_ruecklastschrift_mangels_deckung() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    bank.regeln.insert(KUNDE_A.into(), ("AM04".into(), 2));
    let xml = pain008(
        "D-SIM07",
        "CORE",
        "2026-12-10",
        &[("L1", "Muster GmbH", KUNDE_A, "80.00")],
    );
    assert!(hochladen(&mut bank, &mut kunde, "SDD", "pain.008", &xml).ok());
    bank.uhr.setzen(um(2026, 12, 10, 9, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_008_000);
    bank.uhr.setzen(um(2026, 12, 14, 11, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_000_000 - 350, "Rückgabe und Spesen");
    bank.uhr.setzen(um(2026, 12, 14, 18, 30));
    let auszuege = alle(&mut bank, &mut kunde, "EOP", "camt.053");
    let mit_rueckgabe = auszuege
        .iter()
        .find(|a| a.contains("<SubFmlyCd>UPDD</SubFmlyCd>"))
        .expect("Auszug mit Rücklastschrift");
    assert!(mit_rueckgabe.contains("<RtrInf><Rsn><Cd>AM04</Cd></Rsn></RtrInf>"));
    assert!(
        mit_rueckgabe.contains("<Cd>CHRG</Cd>")
            || auszuege
                .iter()
                .any(|a| a.contains("<SubFmlyCd>CHRG</SubFmlyCd>"))
    );
}

#[test]
fn sim_08_widerspruch_acht_wochen() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let xml = pain008(
        "D-SIM08",
        "CORE",
        "2026-12-10",
        &[
            ("L1", "Muster GmbH", KUNDE_A, "30.00"),
            ("L2", "Muster GmbH", KUNDE_A, "40.00"),
        ],
    );
    assert!(hochladen(&mut bank, &mut kunde, "SDD", "pain.008", &xml).ok());
    bank.uhr.setzen(um(2026, 12, 10, 9, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_007_000);
    bank.uhr.vorstellen(Duration::weeks(7));
    bank.widerspruch("L1").unwrap();
    assert_eq!(saldo(&bank, PPC), 1_007_000 - 3000 - 350);
    bank.uhr.vorstellen(Duration::weeks(2));
    assert!(bank.widerspruch("L2").unwrap_err().contains("8 Wochen"));
    assert!(bank.widerspruch("L1").is_err(), "kein zweiter Widerspruch");
}

#[test]
fn sim_09_auszug_ohne_quittung_kommt_wieder() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    bank.eingang(PPC, 12_345, "Muster GmbH", KUNDE_A, "RE-2026-0001", "E2E-1")
        .unwrap();
    bank.uhr.setzen(um(2026, 12, 8, 18, 30));
    bank.verarbeiten();
    let erst = holen(&mut bank, &mut kunde, "EOP", "camt.053", false).expect("Auszug");
    assert!(erst.contains("<ElctrncSeqNb>1</ElctrncSeqNb>") && erst.contains("RE-2026-0001"));
    assert!(
        erst.contains("<Cd>PRCD</Cd>")
            && erst.contains("<Cd>CLBD</Cd>")
            && erst.contains("10123.45"),
        "{erst}"
    );
    let wieder = holen(&mut bank, &mut kunde, "EOP", "camt.053", true).expect("noch einmal");
    assert_eq!(erst, wieder);
    assert!(
        holen(&mut bank, &mut kunde, "EOP", "camt.053", true).is_none(),
        "nach Quittung 090005"
    );
}

#[test]
fn mehrere_segmente_hin_und_zurueck() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    bank.einst.segment_groesse = 200;
    kunde.segment_groesse = 150;
    let posten: Vec<(String, String)> = (0..40)
        .map(|i| (format!("E{i}"), format!("{}.00", i + 1)))
        .collect();
    let p: Vec<(&str, &str, &str, &str)> = posten
        .iter()
        .map(|(e, b)| (e.as_str(), "Muster GmbH", KUNDE_A, b.as_str()))
        .collect();
    let xml = pain001("M-SEG", "2026-12-08", &p, false);
    let a = hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml);
    assert!(a.ok(), "{a:?}");
    bank.uhr.setzen(um(2026, 12, 8, 18, 30));
    bank.verarbeiten();
    let auszug = holen(&mut bank, &mut kunde, "EOP", "camt.053", true).unwrap();
    assert_eq!(auszug.matches("<Ntry>").count(), 40, "Einzelbuchungen");
    assert_eq!(saldo(&bank, PPC), 1_000_000 - (1..=40).sum::<i64>() * 100);
}

#[test]
fn sammelbuchung_und_deckung() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let xml = pain001(
        "M-SAMMEL",
        "2026-12-08",
        &[
            ("E1", "A", KUNDE_A, "6000.00"),
            ("E2", "B", KUNDE_A, "6000.00"),
        ],
        true,
    );
    assert!(hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml).ok());
    bank.uhr.vorstellen(Duration::hours(1));
    bank.verarbeiten();
    let psr = alle_psr(&mut bank, &mut kunde);
    assert!(
        psr.last().unwrap().contains("<Cd>AM04</Cd>"),
        "Sammelbuchung ohne Deckung abgelehnt"
    );
    assert_eq!(saldo(&bank, PPC), 1_000_000);
}

#[test]
fn geschlossenes_konto_kommt_zurueck() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let zu = iban::at("20111", "99999999");
    bank.fremdkonto(&zu, "Alt", true, None).unwrap();
    let xml = pain001(
        "M-AC04",
        "2026-12-08",
        &[
            ("E1", "Alt", &zu, "20.00"),
            ("E2", "Muster", "AT611904300234573202", "1.00"),
        ],
        true,
    );
    assert!(hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml).ok());
    let psr = alle_psr(&mut bank, &mut kunde);
    assert!(
        psr[0].contains("<GrpSts>PART</GrpSts>") && psr[0].contains("<Cd>AC01</Cd>"),
        "falsche IBAN sofort abgelehnt"
    );
    bank.uhr.setzen(um(2026, 12, 10, 12, 0));
    bank.verarbeiten();
    assert_eq!(saldo(&bank, PPC), 1_000_000, "Betrag mit AC04 zurück");
    let avis = alle(&mut bank, &mut kunde, "REP", "camt.054");
    assert!(
        avis.iter()
            .any(|a| a.contains("<SubFmlyCd>RRTN</SubFmlyCd>") && a.contains("<Cd>AC04</Cd>"))
    );
}

#[test]
fn nonce_wiederholung_und_unbekannte_transaktion() {
    let (mut bank, kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let mut k = kunde;
    let anfrage = k.btd("EOP", "camt.053");
    assert_eq!(
        Antwort::lesen(&bank.ebics(&anfrage)).unwrap().technisch,
        "090005"
    );
    assert_eq!(
        Antwort::lesen(&bank.ebics(&anfrage)).unwrap().technisch,
        "091103",
        "gleiche Nonce"
    );
    assert_eq!(
        Antwort::lesen(&bank.ebics(&k.download_segment("FFFF", 2)))
            .unwrap()
            .technisch,
        "091101"
    );
    assert!(bank.ebics("<kaputt").contains("091010"));
}

#[test]
fn lastschrift_vorlauf_zu_kurz() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 16, 0));
    // nach Annahmeschluss am 8.12.: frühestens 10.12. fällig
    let xml = pain008(
        "D-KURZ",
        "CORE",
        "2026-12-09",
        &[("L1", "Muster GmbH", KUNDE_A, "10.00")],
    );
    assert!(hochladen(&mut bank, &mut kunde, "SDD", "pain.008", &xml).ok());
    let psr = alle_psr(&mut bank, &mut kunde);
    assert!(
        psr[0].contains("<Cd>DT01</Cd>") && psr[0].contains("<GrpSts>RJCT</GrpSts>"),
        "{}",
        psr[0]
    );
}

#[test]
fn fremdes_konto_nicht_berechtigt() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    let xml = pain001(
        "M-FREMD",
        "2026-12-08",
        &[("E1", "X", KUNDE_A, "1.00")],
        true,
    )
    .replace(
        &format!("<DbtrAcct><Id><IBAN>{PPC}"),
        &format!("<DbtrAcct><Id><IBAN>{KUNDE_A}"),
    );
    let a = hochladen(&mut bank, &mut kunde, "SCT", "pain.001", &xml);
    assert_eq!(a.fachlich, "091302");
}

#[test]
fn untertagesbericht() {
    let (mut bank, mut kunde) = aufbau(um(2026, 12, 8, 9, 0));
    bank.eingang(PPC, 500, "Muster GmbH", KUNDE_A, "Teilzahlung", "")
        .unwrap();
    let b = holen(&mut bank, &mut kunde, "STM", "camt.052", true).unwrap();
    assert!(
        b.contains("BkToCstmrAcctRpt") && b.contains("<Cd>ITBD</Cd>") && b.contains("Teilzahlung")
    );
}
