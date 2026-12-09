//! EBICS-Protokoll H005 der virtuellen Bank.
//!
//! Umgesetzt: HEV, INI, HIA, HPB, BTU (SCT/pain.001, SDD/pain.008) und BTD (PSR/pain.002,
//! EOP/camt.053, REP/camt.054, STM/camt.052) mit Transaktionsphasen Initialisation, Transfer
//! und Receipt, Segmentierung, Nonce-Prüfung, Teilnehmerstatus und Elektronischer
//! Unterschrift A006 (RSASSA-PSS mit SHA-256).
//!
//! **Vereinfachungen (Stufe 1):** Auftragsdaten werden komprimiert und Base64-kodiert, aber
//! nicht mit E002 verschlüsselt; die Authentifikationssignatur X002 (`AuthSignature`) wird
//! nicht geprüft; Schlüssel kommen als `RSAKeyValue` statt X.509. Siehe README.

use crate::bank::Bank;
use crate::codes::{self, Code};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use roxmltree::{Document, Node};
use rsa::pss::{Signature, VerifyingKey};
use rsa::signature::Verifier;
use rsa::traits::PublicKeyParts;
use rsa::{BigUint, RsaPublicKey};
use sha2::Sha256;
use sim_kern::xml::text as x;
use std::collections::HashSet;
use std::io::{Read, Write};

pub const NS: &str = "urn:org:ebics:H005";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum Status {
    /// angelegt, Schlüssel fehlen
    Neu,
    /// INI und HIA da, wartet auf Freischaltung (INI-Brief)
    Eingereicht,
    /// freigeschaltet
    Bereit,
    /// gesperrt
    Gesperrt,
}

#[derive(Debug, Clone)]
pub struct Teilnehmer {
    pub partner: String,
    pub user: String,
    pub name: String,
    pub status: Status,
    pub signatur: Option<RsaPublicKey>,
    pub hia: bool,
    pub nonces: HashSet<String>,
}

impl Teilnehmer {
    pub fn neu(partner: &str, user: &str, name: &str) -> Self {
        Teilnehmer {
            partner: partner.into(),
            user: user.into(),
            name: name.into(),
            status: Status::Neu,
            signatur: None,
            hia: false,
            nonces: HashSet::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Transaktion {
    Upload {
        partner: String,
        user: String,
        dienst: String,
        signatur: Vec<u8>,
        segmente: u32,
        naechstes: u32,
        daten: Vec<u8>,
    },
    Download {
        partner: String,
        dokument: u64,
        segmente: Vec<Vec<u8>>,
    },
}

// ------------------------------------------------------------ Kodierung

/// Komprimiert (zlib) und kodiert Base64.
pub fn packen(daten: &[u8]) -> Vec<u8> {
    let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
    e.write_all(daten).expect("Speicher");
    e.finish().expect("Speicher")
}

pub fn entpacken(daten: &[u8]) -> Option<Vec<u8>> {
    let mut d = ZlibDecoder::new(daten);
    let mut out = Vec::new();
    d.read_to_end(&mut out).ok()?;
    Some(out)
}

/// Daten für die Unterschrift A006: ohne CR, LF und Strg-Z.
pub fn fuer_unterschrift(daten: &[u8]) -> Vec<u8> {
    daten
        .iter()
        .copied()
        .filter(|b| !matches!(b, b'\r' | b'\n' | 0x1a))
        .collect()
}

fn suche<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.descendants()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

fn text(n: Node, name: &str) -> Option<String> {
    suche(n, name)
        .and_then(|c| c.text())
        .map(|t| t.trim().to_string())
}

fn schluessel_lesen(n: Node) -> Option<RsaPublicKey> {
    let m = B64.decode(text(n, "Modulus")?).ok()?;
    let e = B64.decode(text(n, "Exponent")?).ok()?;
    RsaPublicKey::new(BigUint::from_bytes_be(&m), BigUint::from_bytes_be(&e)).ok()
}

fn schluessel_xml(k: &RsaPublicKey) -> String {
    format!(
        "<PubKeyValue><ds:RSAKeyValue xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"><ds:Modulus>{}</ds:Modulus><ds:Exponent>{}</ds:Exponent></ds:RSAKeyValue></PubKeyValue>",
        B64.encode(k.n().to_bytes_be()),
        B64.encode(k.e().to_bytes_be())
    )
}

// ------------------------------------------------------------ Antworten

fn bericht(c: Code) -> String {
    format!(
        "<ReturnCode>{}</ReturnCode><ReportText>[{}]</ReportText>",
        c.nummer(),
        c.text()
    )
}

fn antwort(
    technisch: Code,
    fachlich: Code,
    statisch: &str,
    veraenderlich: &str,
    body: &str,
) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsResponse xmlns=\"{NS}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\"><static>{statisch}</static><mutable>{veraenderlich}{}</mutable></header><AuthSignature/><body>{body}<ReturnCode authenticate=\"true\">{}</ReturnCode></body></ebicsResponse>",
        bericht(technisch),
        fachlich.nummer()
    )
}

fn fehler_antwort(c: Code) -> String {
    antwort(c, c, "", "", "")
}

fn schluessel_antwort(technisch: Code, fachlich: Code, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsKeyManagementResponse xmlns=\"{NS}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\"><static/><mutable>{}</mutable></header><body>{body}<ReturnCode authenticate=\"true\">{}</ReturnCode></body></ebicsKeyManagementResponse>",
        bericht(technisch),
        fachlich.nummer()
    )
}

impl Bank {
    fn neue_tx_id(&mut self) -> String {
        let n = self.naechste_nummer();
        let zufall: u64 = rand::random();
        format!("{n:016X}{zufall:016X}")
    }

    /// Bearbeitet eine EBICS-Anfrage und gibt die Antwort als XML zurück.
    pub fn ebics(&mut self, anfrage: &str) -> String {
        self.verarbeiten();
        let doc = match Document::parse(anfrage) {
            Ok(d) => d,
            Err(_) => return fehler_antwort(codes::INVALID_XML),
        };
        let w = doc.root_element();
        let antwort = match w.tag_name().name() {
            "ebicsHEVRequest" => self.hev(w),
            "ebicsUnsecuredRequest" => self.unsecured(w),
            "ebicsNoPubKeyDigestsRequest" => self.hpb(w),
            "ebicsRequest" => self.anfrage(w),
            _ => fehler_antwort(codes::INVALID_REQUEST),
        };
        self.verarbeiten();
        antwort
    }

    fn hev(&self, w: Node) -> String {
        let host_ok = text(w, "HostID").as_deref() == Some(self.einst.host_id.as_str());
        let c = if host_ok {
            codes::OK
        } else {
            codes::INVALID_HOST_ID
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsHEVResponse xmlns=\"http://www.ebics.org/H000\"><SystemReturnCode><ReturnCode>{}</ReturnCode><ReportText>[{}]</ReportText></SystemReturnCode><VersionNumber ProtocolVersion=\"H005\">03.00</VersionNumber></ebicsHEVResponse>",
            c.nummer(),
            c.text()
        )
    }

    fn kopf(&self, w: Node) -> Result<(String, String), Code> {
        if text(w, "HostID").as_deref() != Some(self.einst.host_id.as_str()) {
            return Err(codes::INVALID_HOST_ID);
        }
        let partner = text(w, "PartnerID").ok_or(codes::INVALID_REQUEST)?;
        let user = text(w, "UserID").ok_or(codes::INVALID_REQUEST)?;
        if !self
            .teilnehmer
            .contains_key(&(partner.clone(), user.clone()))
        {
            return Err(codes::USER_UNKNOWN);
        }
        Ok((partner, user))
    }

    fn unsecured(&mut self, w: Node) -> String {
        let (partner, user) = match self.kopf(w) {
            Ok(k) => k,
            Err(c) => return schluessel_antwort(c, c, ""),
        };
        let art = text(w, "AdminOrderType").unwrap_or_default();
        let Some(daten) = text(w, "OrderData")
            .and_then(|d| B64.decode(d).ok())
            .and_then(|d| entpacken(&d))
        else {
            return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
        };
        let Ok(inhalt) = String::from_utf8(daten) else {
            return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
        };
        let Ok(od) = Document::parse(&inhalt) else {
            return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
        };
        let t = self.teilnehmer.get_mut(&(partner, user)).expect("geprüft");
        if t.status != Status::Neu && t.status != Status::Eingereicht {
            return schluessel_antwort(codes::OK, codes::INVALID_USER_OR_USER_STATE, "");
        }
        match art.as_str() {
            "INI" => {
                if t.signatur.is_some() {
                    return schluessel_antwort(codes::OK, codes::INVALID_USER_OR_USER_STATE, "");
                }
                if text(od.root_element(), "SignatureVersion").as_deref() != Some("A006") {
                    return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
                }
                match schluessel_lesen(od.root_element()) {
                    Some(k) => t.signatur = Some(k),
                    None => {
                        return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
                    }
                }
            }
            "HIA" => {
                if t.hia {
                    return schluessel_antwort(codes::OK, codes::INVALID_USER_OR_USER_STATE, "");
                }
                let ok = text(od.root_element(), "AuthenticationVersion").as_deref()
                    == Some("X002")
                    && text(od.root_element(), "EncryptionVersion").as_deref() == Some("E002");
                if !ok {
                    return schluessel_antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "");
                }
                t.hia = true;
            }
            _ => {
                return schluessel_antwort(
                    codes::INVALID_ORDER_TYPE,
                    codes::INVALID_ORDER_TYPE,
                    "",
                );
            }
        }
        if t.signatur.is_some() && t.hia {
            t.status = Status::Eingereicht;
        }
        schluessel_antwort(codes::OK, codes::OK, "")
    }

    fn hpb(&mut self, w: Node) -> String {
        let (partner, user) = match self.kopf(w) {
            Ok(k) => k,
            Err(c) => return schluessel_antwort(c, c, ""),
        };
        if text(w, "AdminOrderType").as_deref() != Some("HPB") {
            return schluessel_antwort(codes::INVALID_ORDER_TYPE, codes::INVALID_ORDER_TYPE, "");
        }
        if self.teilnehmer[&(partner, user)].status != Status::Bereit {
            return schluessel_antwort(
                codes::INVALID_USER_OR_USER_STATE,
                codes::INVALID_USER_OR_USER_STATE,
                "",
            );
        }
        let k = schluessel_xml(&self.bank_schluessel.to_public_key());
        let inhalt = format!(
            "<HPBResponseOrderData xmlns=\"{NS}\"><AuthenticationPubKeyInfo>{k}<AuthenticationVersion>X002</AuthenticationVersion></AuthenticationPubKeyInfo><EncryptionPubKeyInfo>{k}<EncryptionVersion>E002</EncryptionVersion></EncryptionPubKeyInfo><HostID>{}</HostID></HPBResponseOrderData>",
            x(&self.einst.host_id)
        );
        let daten = B64.encode(packen(inhalt.as_bytes()));
        schluessel_antwort(
            codes::OK,
            codes::OK,
            &format!("<DataTransfer><OrderData>{daten}</OrderData></DataTransfer>"),
        )
    }

    fn anfrage(&mut self, w: Node) -> String {
        let phase = text(w, "TransactionPhase").unwrap_or_default();
        match phase.as_str() {
            "Initialisation" => self.initialisierung(w),
            "Transfer" => self.transfer(w),
            "Receipt" => self.quittung(w),
            _ => fehler_antwort(codes::INVALID_REQUEST),
        }
    }

    fn initialisierung(&mut self, w: Node) -> String {
        let (partner, user) = match self.kopf(w) {
            Ok(k) => k,
            Err(c) => return fehler_antwort(c),
        };
        let nonce = text(w, "Nonce").unwrap_or_default();
        {
            let t = self
                .teilnehmer
                .get_mut(&(partner.clone(), user.clone()))
                .expect("geprüft");
            if t.status != Status::Bereit {
                return fehler_antwort(codes::INVALID_USER_OR_USER_STATE);
            }
            if nonce.is_empty() || !t.nonces.insert(nonce) {
                return fehler_antwort(codes::TX_MESSAGE_REPLAY);
            }
        }
        let art = text(w, "AdminOrderType").unwrap_or_default();
        let dienst = text(w, "ServiceName").unwrap_or_default();
        let nachricht = text(w, "MsgName").unwrap_or_default();
        match art.as_str() {
            "BTU" => {
                if !matches!(
                    (dienst.as_str(), nachricht.as_str()),
                    ("SCT", "pain.001") | ("SDD", "pain.008")
                ) {
                    return fehler_antwort(codes::INVALID_ORDER_PARAMS);
                }
                let segmente: u32 = text(w, "NumSegments")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
                if segmente == 0 {
                    return fehler_antwort(codes::INVALID_REQUEST);
                }
                let Some(sig) = text(w, "SignatureData")
                    .and_then(|d| B64.decode(d).ok())
                    .and_then(|d| entpacken(&d))
                    .and_then(|d| String::from_utf8(d).ok())
                else {
                    return antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "", "", "");
                };
                let Ok(sd) = Document::parse(&sig) else {
                    return antwort(codes::OK, codes::INVALID_ORDER_DATA_FORMAT, "", "", "");
                };
                let r = sd.root_element();
                if text(r, "SignatureVersion").as_deref() != Some("A006")
                    || text(r, "PartnerID").as_deref() != Some(partner.as_str())
                    || text(r, "UserID").as_deref() != Some(user.as_str())
                {
                    return antwort(codes::OK, codes::SIGNATURE_VERIFICATION_FAILED, "", "", "");
                }
                let Some(wert) = text(r, "SignatureValue").and_then(|s| B64.decode(s).ok()) else {
                    return antwort(codes::OK, codes::SIGNATURE_VERIFICATION_FAILED, "", "", "");
                };
                let id = self.neue_tx_id();
                self.transaktionen.insert(
                    id.clone(),
                    Transaktion::Upload {
                        partner,
                        user,
                        dienst,
                        signatur: wert,
                        segmente,
                        naechstes: 1,
                        daten: Vec::new(),
                    },
                );
                antwort(
                    codes::OK,
                    codes::OK,
                    &format!("<TransactionID>{id}</TransactionID>"),
                    "<TransactionPhase>Initialisation</TransactionPhase>",
                    "",
                )
            }
            "BTD" => {
                let dienst_ok = matches!(
                    (dienst.as_str(), nachricht.as_str()),
                    ("PSR", "pain.002")
                        | ("EOP", "camt.053")
                        | ("REP", "camt.054")
                        | ("STM", "camt.052")
                );
                if !dienst_ok {
                    return fehler_antwort(codes::INVALID_ORDER_PARAMS);
                }
                if dienst == "STM" && self.offene_dokumente(&partner, "STM").is_empty() {
                    self.untertagesbericht(&partner);
                }
                let Some(dok) = self
                    .offene_dokumente(&partner, &dienst)
                    .first()
                    .map(|d| (d.id, d.inhalt.clone()))
                else {
                    return fehler_antwort(codes::NO_DOWNLOAD_DATA_AVAILABLE);
                };
                let gepackt = packen(dok.1.as_bytes());
                let segmente: Vec<Vec<u8>> = gepackt
                    .chunks(self.einst.segment_groesse.max(1))
                    .map(<[u8]>::to_vec)
                    .collect();
                let n = segmente.len();
                let erstes = B64.encode(&segmente[0]);
                let id = self.neue_tx_id();
                self.transaktionen.insert(
                    id.clone(),
                    Transaktion::Download {
                        partner,
                        dokument: dok.0,
                        segmente,
                    },
                );
                antwort(
                    codes::OK,
                    codes::OK,
                    &format!("<TransactionID>{id}</TransactionID><NumSegments>{n}</NumSegments>"),
                    &format!(
                        "<TransactionPhase>Initialisation</TransactionPhase><SegmentNumber lastSegment=\"{}\">1</SegmentNumber>",
                        n == 1
                    ),
                    &format!("<DataTransfer><OrderData>{erstes}</OrderData></DataTransfer>"),
                )
            }
            _ => fehler_antwort(codes::INVALID_ORDER_TYPE),
        }
    }

    fn transfer(&mut self, w: Node) -> String {
        let Some(id) = text(w, "TransactionID") else {
            return fehler_antwort(codes::INVALID_REQUEST);
        };
        let nummer: u32 = text(w, "SegmentNumber")
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let letztes =
            suche(w, "SegmentNumber").and_then(|n| n.attribute("lastSegment")) == Some("true");
        let statisch = format!("<TransactionID>{id}</TransactionID>");
        let Some(tx) = self.transaktionen.get_mut(&id) else {
            return fehler_antwort(codes::TX_UNKNOWN_TXID);
        };
        match tx {
            Transaktion::Download { segmente, .. } => {
                if nummer < 1 || nummer as usize > segmente.len() {
                    return fehler_antwort(codes::TX_SEGMENT_NUMBER_EXCEEDED);
                }
                let daten = B64.encode(&segmente[nummer as usize - 1]);
                let ende = nummer as usize == segmente.len();
                antwort(
                    codes::OK,
                    codes::OK,
                    &statisch,
                    &format!(
                        "<TransactionPhase>Transfer</TransactionPhase><SegmentNumber lastSegment=\"{ende}\">{nummer}</SegmentNumber>"
                    ),
                    &format!("<DataTransfer><OrderData>{daten}</OrderData></DataTransfer>"),
                )
            }
            Transaktion::Upload {
                segmente,
                naechstes,
                daten,
                ..
            } => {
                if nummer > *segmente {
                    return fehler_antwort(codes::TX_SEGMENT_NUMBER_EXCEEDED);
                }
                if nummer != *naechstes || (letztes != (nummer == *segmente)) {
                    return fehler_antwort(codes::INVALID_REQUEST);
                }
                let Some(teil) = text(w, "OrderData").and_then(|d| B64.decode(d).ok()) else {
                    return antwort(
                        codes::OK,
                        codes::INVALID_ORDER_DATA_FORMAT,
                        &statisch,
                        "",
                        "",
                    );
                };
                daten.extend_from_slice(&teil);
                *naechstes += 1;
                if !letztes {
                    return antwort(
                        codes::OK,
                        codes::OK,
                        &statisch,
                        &format!(
                            "<TransactionPhase>Transfer</TransactionPhase><SegmentNumber>{nummer}</SegmentNumber>"
                        ),
                        "",
                    );
                }
                let Some(Transaktion::Upload {
                    partner,
                    user,
                    dienst,
                    signatur,
                    daten,
                    ..
                }) = self.transaktionen.remove(&id)
                else {
                    return fehler_antwort(codes::INTERNAL_ERROR);
                };
                let veraenderlich = format!(
                    "<TransactionPhase>Transfer</TransactionPhase><SegmentNumber lastSegment=\"true\">{nummer}</SegmentNumber>"
                );
                let Some(inhalt) = entpacken(&daten) else {
                    return antwort(
                        codes::OK,
                        codes::INVALID_ORDER_DATA_FORMAT,
                        &statisch,
                        &veraenderlich,
                        "",
                    );
                };
                let schluessel = self.teilnehmer[&(partner.clone(), user)].signatur.clone();
                let geprueft = schluessel.is_some_and(|k| {
                    Signature::try_from(signatur.as_slice()).is_ok_and(|s| {
                        VerifyingKey::<Sha256>::new(k)
                            .verify(&fuer_unterschrift(&inhalt), &s)
                            .is_ok()
                    })
                });
                if !geprueft {
                    return antwort(
                        codes::OK,
                        codes::SIGNATURE_VERIFICATION_FAILED,
                        &statisch,
                        &veraenderlich,
                        "",
                    );
                }
                let Ok(xml) = String::from_utf8(inhalt) else {
                    return antwort(
                        codes::OK,
                        codes::INVALID_ORDER_DATA_FORMAT,
                        &statisch,
                        &veraenderlich,
                        "",
                    );
                };
                let ergebnis = if dienst == "SCT" {
                    self.ueberweisungen_einreichen(&partner, &xml)
                } else {
                    self.lastschriften_einreichen(&partner, &xml)
                };
                let auftrag = format!("A{:03}", self.naechste_nummer() % 1000);
                match ergebnis {
                    Ok(()) => antwort(
                        codes::OK,
                        codes::OK,
                        &statisch,
                        &format!("{veraenderlich}<OrderID>{auftrag}</OrderID>"),
                        "",
                    ),
                    Err(c) => antwort(codes::OK, c, &statisch, &veraenderlich, ""),
                }
            }
        }
    }

    fn quittung(&mut self, w: Node) -> String {
        let Some(id) = text(w, "TransactionID") else {
            return fehler_antwort(codes::INVALID_REQUEST);
        };
        let statisch = format!("<TransactionID>{id}</TransactionID>");
        let Some(Transaktion::Download { dokument, .. }) = self.transaktionen.get(&id).cloned()
        else {
            return fehler_antwort(codes::TX_UNKNOWN_TXID);
        };
        self.transaktionen.remove(&id);
        let positiv = text(w, "ReceiptCode").as_deref() == Some("0");
        if positiv {
            if let Some(d) = self.dokumente.iter_mut().find(|d| d.id == dokument) {
                d.quittiert = true;
            }
            antwort(
                codes::DOWNLOAD_POSTPROCESS_DONE,
                codes::OK,
                &statisch,
                "<TransactionPhase>Receipt</TransactionPhase>",
                "",
            )
        } else {
            antwort(
                codes::DOWNLOAD_POSTPROCESS_SKIPPED,
                codes::OK,
                &statisch,
                "<TransactionPhase>Receipt</TransactionPhase>",
                "",
            )
        }
    }
}
