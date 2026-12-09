//! EBICS-Kundenseite: baut Anfragen wie ein Bankprogramm und liest die Antworten.
//!
//! Dient den Tests der virtuellen Bank und als Referenz für `ppc-bank` im Shop.

use crate::ebics::{NS, entpacken, fuer_unterschrift, packen};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use roxmltree::Document;
use rsa::RsaPrivateKey;
use rsa::pss::BlindedSigningKey;
use rsa::signature::{RandomizedSigner, SignatureEncoding};
use rsa::traits::PublicKeyParts;
use sha2::Sha256;
use sim_kern::xml::text as x;

/// Gelesene Antwort der Bank.
#[derive(Debug, Clone, Default)]
pub struct Antwort {
    pub technisch: String,
    pub fachlich: String,
    pub transaktion: Option<String>,
    pub segmente: Option<u32>,
    pub letztes: Option<bool>,
    pub auftrag: Option<String>,
    /// Base64-Text des Segments.
    pub daten: Option<String>,
}

impl Antwort {
    pub fn lesen(xml: &str) -> Result<Antwort, String> {
        let d = Document::parse(xml).map_err(|e| format!("Antwort kein XML: {e}"))?;
        let w = d.root_element();
        let t = |name: &str| {
            w.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == name)
                .and_then(|n| n.text())
                .map(|s| s.trim().to_string())
        };
        let mut a = Antwort::default();
        // technischer Code im Header, fachlicher im Body
        let codes: Vec<String> = w
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "ReturnCode")
            .filter_map(|n| n.text().map(|s| s.trim().to_string()))
            .collect();
        a.technisch = codes.first().cloned().unwrap_or_default();
        a.fachlich = codes.last().cloned().unwrap_or_default();
        a.transaktion = t("TransactionID");
        a.segmente = t("NumSegments").and_then(|s| s.parse().ok());
        a.letztes = w
            .descendants()
            .find(|n| n.tag_name().name() == "SegmentNumber")
            .and_then(|n| n.attribute("lastSegment"))
            .map(|v| v == "true");
        a.auftrag = t("OrderID");
        a.daten = t("OrderData");
        Ok(a)
    }

    pub fn ok(&self) -> bool {
        self.technisch == "000000" && self.fachlich == "000000"
    }
}

/// Ein EBICS-Teilnehmer mit eigenem Signaturschlüssel.
pub struct Kunde {
    pub host: String,
    pub partner: String,
    pub user: String,
    pub schluessel: RsaPrivateKey,
    zaehler: u64,
    /// Segmentgröße beim Hochladen (komprimierte Bytes).
    pub segment_groesse: usize,
}

fn rsa_xml(k: &RsaPrivateKey) -> String {
    let p = k.to_public_key();
    format!(
        "<PubKeyValue><ds:RSAKeyValue xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"><ds:Modulus>{}</ds:Modulus><ds:Exponent>{}</ds:Exponent></ds:RSAKeyValue></PubKeyValue>",
        B64.encode(p.n().to_bytes_be()),
        B64.encode(p.e().to_bytes_be())
    )
}

impl Kunde {
    pub fn neu(host: &str, partner: &str, user: &str, bits: usize) -> Self {
        let schluessel = RsaPrivateKey::new(&mut rand::thread_rng(), bits).expect("RSA-Schlüssel");
        Kunde {
            host: host.into(),
            partner: partner.into(),
            user: user.into(),
            schluessel,
            zaehler: 0,
            segment_groesse: 1024 * 1024,
        }
    }

    fn nonce(&mut self) -> String {
        self.zaehler += 1;
        let z: u64 = rand::random();
        format!("{:016X}{z:016X}", self.zaehler)
    }

    fn zeit() -> String {
        chrono::Utc::now()
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string()
    }

    pub fn hev(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsHEVRequest xmlns=\"http://www.ebics.org/H000\"><HostID>{}</HostID></ebicsHEVRequest>",
            x(&self.host)
        )
    }

    fn unsecured(&self, art: &str, inhalt: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsUnsecuredRequest xmlns=\"{NS}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\"><static><HostID>{}</HostID><PartnerID>{}</PartnerID><UserID>{}</UserID><OrderDetails><AdminOrderType>{art}</AdminOrderType></OrderDetails><SecurityMedium>0000</SecurityMedium></static><mutable/></header><body><DataTransfer><OrderData>{}</OrderData></DataTransfer></body></ebicsUnsecuredRequest>",
            x(&self.host),
            x(&self.partner),
            x(&self.user),
            B64.encode(packen(inhalt.as_bytes()))
        )
    }

    pub fn ini(&self) -> String {
        let inhalt = format!(
            "<SignaturePubKeyOrderData xmlns=\"http://www.ebics.org/S002\"><SignaturePubKeyInfo>{}<SignatureVersion>A006</SignatureVersion></SignaturePubKeyInfo><PartnerID>{}</PartnerID><UserID>{}</UserID></SignaturePubKeyOrderData>",
            rsa_xml(&self.schluessel),
            x(&self.partner),
            x(&self.user)
        );
        self.unsecured("INI", &inhalt)
    }

    pub fn hia(&self) -> String {
        let k = rsa_xml(&self.schluessel);
        let inhalt = format!(
            "<HIARequestOrderData xmlns=\"{NS}\"><AuthenticationPubKeyInfo>{k}<AuthenticationVersion>X002</AuthenticationVersion></AuthenticationPubKeyInfo><EncryptionPubKeyInfo>{k}<EncryptionVersion>E002</EncryptionVersion></EncryptionPubKeyInfo><PartnerID>{}</PartnerID><UserID>{}</UserID></HIARequestOrderData>",
            x(&self.partner),
            x(&self.user)
        );
        self.unsecured("HIA", &inhalt)
    }

    pub fn hpb(&mut self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsNoPubKeyDigestsRequest xmlns=\"{NS}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\"><static><HostID>{}</HostID><Nonce>{}</Nonce><Timestamp>{}</Timestamp><PartnerID>{}</PartnerID><UserID>{}</UserID><OrderDetails><AdminOrderType>HPB</AdminOrderType></OrderDetails><SecurityMedium>0000</SecurityMedium></static><mutable/></header><AuthSignature/><body/></ebicsNoPubKeyDigestsRequest>",
            x(&self.host),
            self.nonce(),
            Self::zeit(),
            x(&self.partner),
            x(&self.user)
        )
    }

    /// Elektronische Unterschrift A006 über die Auftragsdaten.
    pub fn unterschrift(&self, daten: &[u8]) -> Vec<u8> {
        let k = BlindedSigningKey::<Sha256>::new(self.schluessel.clone());
        k.sign_with_rng(&mut rand::thread_rng(), &fuer_unterschrift(daten))
            .to_vec()
    }

    fn statisch(&mut self, auftrag: &str, segmente: Option<usize>) -> String {
        let seg = segmente
            .map(|n| format!("<NumSegments>{n}</NumSegments>"))
            .unwrap_or_default();
        format!(
            "<static><HostID>{}</HostID><Nonce>{}</Nonce><Timestamp>{}</Timestamp><PartnerID>{}</PartnerID><UserID>{}</UserID><OrderDetails>{auftrag}</OrderDetails><BankPubKeyDigests/><SecurityMedium>0000</SecurityMedium>{seg}</static>",
            x(&self.host),
            self.nonce(),
            Self::zeit(),
            x(&self.partner),
            x(&self.user)
        )
    }

    fn huelle(kopf_statisch: &str, veraenderlich: &str, body: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ebicsRequest xmlns=\"{NS}\" Version=\"H005\" Revision=\"1\"><header authenticate=\"true\">{kopf_statisch}<mutable>{veraenderlich}</mutable></header><AuthSignature/><body>{body}</body></ebicsRequest>"
        )
    }

    /// BTU: Initialisierung (mit Unterschrift) und Segmente. Unterschrift kann für Fehlertests ersetzt werden.
    pub fn btu(
        &mut self,
        dienst: &str,
        nachricht: &str,
        daten: &[u8],
        unterschrift: Option<Vec<u8>>,
    ) -> (String, Vec<Vec<u8>>) {
        let gepackt = packen(daten);
        let segmente: Vec<Vec<u8>> = gepackt
            .chunks(self.segment_groesse.max(1))
            .map(<[u8]>::to_vec)
            .collect();
        let sig = unterschrift.unwrap_or_else(|| self.unterschrift(daten));
        let usd = format!(
            "<UserSignatureData xmlns=\"http://www.ebics.org/S002\"><OrderSignatureData><SignatureVersion>A006</SignatureVersion><SignatureValue>{}</SignatureValue><PartnerID>{}</PartnerID><UserID>{}</UserID></OrderSignatureData></UserSignatureData>",
            B64.encode(sig),
            x(&self.partner),
            x(&self.user)
        );
        let auftrag = format!(
            "<AdminOrderType>BTU</AdminOrderType><BTUOrderParams fileName=\"auftrag.xml\"><Service><ServiceName>{dienst}</ServiceName><MsgName>{nachricht}</MsgName></Service></BTUOrderParams>"
        );
        let st = self.statisch(&auftrag, Some(segmente.len()));
        let init = Self::huelle(
            &st,
            "<TransactionPhase>Initialisation</TransactionPhase>",
            &format!(
                "<DataTransfer><SignatureData authenticate=\"true\">{}</SignatureData></DataTransfer>",
                B64.encode(packen(usd.as_bytes()))
            ),
        );
        (init, segmente)
    }

    pub fn segment(&self, tx: &str, nummer: usize, letztes: bool, daten: &[u8]) -> String {
        Self::huelle(
            &format!(
                "<static><HostID>{}</HostID><TransactionID>{tx}</TransactionID></static>",
                x(&self.host)
            ),
            &format!(
                "<TransactionPhase>Transfer</TransactionPhase><SegmentNumber lastSegment=\"{letztes}\">{nummer}</SegmentNumber>"
            ),
            &format!(
                "<DataTransfer><OrderData>{}</OrderData></DataTransfer>",
                B64.encode(daten)
            ),
        )
    }

    pub fn btd(&mut self, dienst: &str, nachricht: &str) -> String {
        let auftrag = format!(
            "<AdminOrderType>BTD</AdminOrderType><BTDOrderParams><Service><ServiceName>{dienst}</ServiceName><MsgName>{nachricht}</MsgName></Service></BTDOrderParams>"
        );
        let st = self.statisch(&auftrag, None);
        Self::huelle(
            &st,
            "<TransactionPhase>Initialisation</TransactionPhase>",
            "",
        )
    }

    pub fn download_segment(&self, tx: &str, nummer: u32) -> String {
        Self::huelle(
            &format!(
                "<static><HostID>{}</HostID><TransactionID>{tx}</TransactionID></static>",
                x(&self.host)
            ),
            &format!(
                "<TransactionPhase>Transfer</TransactionPhase><SegmentNumber lastSegment=\"false\">{nummer}</SegmentNumber>"
            ),
            "",
        )
    }

    pub fn quittung(&self, tx: &str, positiv: bool) -> String {
        Self::huelle(
            &format!(
                "<static><HostID>{}</HostID><TransactionID>{tx}</TransactionID></static>",
                x(&self.host)
            ),
            "<TransactionPhase>Receipt</TransactionPhase>",
            &format!(
                "<TransferReceipt authenticate=\"true\"><ReceiptCode>{}</ReceiptCode></TransferReceipt>",
                if positiv { 0 } else { 1 }
            ),
        )
    }

    /// Lädt eine Datei vollständig hoch. Gibt die letzte Antwort zurück.
    pub fn hochladen(
        &mut self,
        senden: &mut dyn FnMut(&str) -> String,
        dienst: &str,
        nachricht: &str,
        daten: &[u8],
    ) -> Result<Antwort, String> {
        let (init, segmente) = self.btu(dienst, nachricht, daten, None);
        let a = Antwort::lesen(&senden(&init))?;
        if !a.ok() {
            return Ok(a);
        }
        let tx = a.transaktion.clone().ok_or("keine TransactionID")?;
        let n = segmente.len();
        let mut letzte = a;
        for (i, s) in segmente.iter().enumerate() {
            letzte = Antwort::lesen(&senden(&self.segment(&tx, i + 1, i + 1 == n, s)))?;
            if !letzte.ok() {
                break;
            }
        }
        Ok(letzte)
    }

    /// Lädt ein Dokument herunter. `Ok(None)` = keine Daten (090005). Quittiert, wenn `quittieren`.
    pub fn herunterladen(
        &mut self,
        senden: &mut dyn FnMut(&str) -> String,
        dienst: &str,
        nachricht: &str,
        quittieren: bool,
    ) -> Result<Option<String>, String> {
        let a = Antwort::lesen(&senden(&self.btd(dienst, nachricht)))?;
        if a.technisch == "090005" {
            return Ok(None);
        }
        if !a.ok() {
            return Err(format!("{}/{}", a.technisch, a.fachlich));
        }
        let tx = a.transaktion.clone().ok_or("keine TransactionID")?;
        let n = a.segmente.unwrap_or(1);
        let mut roh = B64
            .decode(a.daten.unwrap_or_default())
            .map_err(|e| e.to_string())?;
        for i in 2..=n {
            let s = Antwort::lesen(&senden(&self.download_segment(&tx, i)))?;
            roh.extend(
                B64.decode(s.daten.unwrap_or_default())
                    .map_err(|e| e.to_string())?,
            );
        }
        let q = Antwort::lesen(&senden(&self.quittung(&tx, quittieren)))?;
        let erwartet = if quittieren { "011000" } else { "011001" };
        if q.technisch != erwartet {
            return Err(format!("Quittung: {}", q.technisch));
        }
        let inhalt = entpacken(&roh).ok_or("Daten nicht entpackbar")?;
        String::from_utf8(inhalt)
            .map(Some)
            .map_err(|e| e.to_string())
    }
}
