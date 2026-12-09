//! Virtueller Signierdienst (ShopPlan Kap. 06 „Signierdienst ppc-signer“).
//!
//! Spricht dasselbe Protokoll v1 wie `ppc-signer dienst` auf der Signier-VM
//! (PPCShop `docs/schnittstellen/signierdienst.md`), ist aber unabhängig davon
//! gebaut: Signaturen mit RustCrypto (`ed25519-dalek`, `ml-dsa`) statt AWS-LC.
//! Damit lassen sich Abläufe und Fehlerfälle des Siegellaufs testen, ohne dass
//! die Signier-VM steht, und die Gegenprüfung zweier Umsetzungen gibt es dazu.
//!
//! Regeln wie im echten Dienst: Anmeldung mit HMAC-SHA256, Zeitfenster 120 s,
//! jede Nonce einmal, Zweck je Client, Journal-Siegel nur mit lückenlosem
//! Anschluss, dieselbe Anfrage noch einmal liefert dasselbe Siegel.

pub mod server;

use ed25519_dalek::Signer;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};

type HmacSha256 = Hmac<Sha256>;

/// Domänentrenner der Siegel: `"PPC-SIEGEL" 0x00 0x01`.
pub const DOMAENE: &[u8] = b"PPC-SIEGEL\x00\x01";
pub const ZEITFENSTER: i64 = 120;

/// Siegelkörper wie in PPCShop `ppc-siegel` (Felder und Typen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Koerper {
    pub art: String,
    pub version: u8,
    pub nr: u64,
    pub von_seq: u64,
    pub bis_seq: u64,
    pub letzter_hash: String,
    pub merkle_wurzel: String,
    pub anzahl_belege: u64,
    pub erstellt: String,
    pub vorgaenger: String,
    pub schluessel: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Siegel {
    pub siegel: Koerper,
    pub ed25519: String,
    pub ml_dsa_65: String,
}

/// Öffentliche Schlüssel im Format von PPCShop (`<id>.oeffentlich.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Oeffentlich {
    pub id: String,
    pub zweck: String,
    pub ed25519: String,
    pub ml_dsa_65: String,
}

/// RFC 8785 für den Siegelkörper (nur ASCII-Texte und Ganzzahlen): Schlüssel sortiert, ohne Leerraum.
pub fn kanonisch(k: &Koerper) -> Result<Vec<u8>, String> {
    let Value::Object(m) = serde_json::to_value(k).map_err(|e| e.to_string())? else {
        return Err("kein Objekt".into());
    };
    let sortiert: BTreeMap<String, Value> = m.into_iter().collect();
    for (n, v) in &sortiert {
        if let Value::String(s) = v
            && !s.bytes().all(|b| (0x20..0x7f).contains(&b))
        {
            return Err(format!("{n}: nur druckbares ASCII"));
        }
    }
    serde_json::to_vec(&sortiert).map_err(|e| e.to_string())
}

pub fn signierbytes(k: &Koerper) -> Result<Vec<u8>, String> {
    let mut b = DOMAENE.to_vec();
    b.extend(kanonisch(k)?);
    Ok(b)
}

/// Störungen für Tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stoerung {
    /// HTTP 500.
    Intern,
    /// Antwort nach `verzoegerung_ms`.
    Verzoegern,
    /// Ed25519-Signatur um ein Bit verfälscht.
    FalscheSignatur,
    /// Signiert einen anderen Körper (`anzahl_belege` + 1).
    AndererKoerper,
    /// HTTP 409, als ob der Anschluss fehlte.
    Ablehnen,
}

/// Ein Client in der Konfiguration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Client {
    pub id: String,
    pub geheimnis_hex: String,
    pub zwecke: Vec<String>,
}

/// Der Dienst mit einem Journal-Schlüssel.
pub struct Dienst {
    pub schluessel_id: String,
    ed: ed25519_dalek::SigningKey,
    ml: ml_dsa::SigningKey<ml_dsa::MlDsa65>,
    clients: HashMap<String, (Vec<u8>, Vec<String>)>,
    nonces: HashMap<(String, String), i64>,
    letztes: Option<Siegel>,
    pub protokoll: Vec<Value>,
    pub stoerung: Option<(Stoerung, u32)>,
    pub verzoegerung_ms: u64,
}

impl std::fmt::Debug for Dienst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dienst")
            .field("schluessel_id", &self.schluessel_id)
            .finish_non_exhaustive()
    }
}

fn hmac_hex(k: &[u8], zeile: &str) -> Vec<u8> {
    let mut m = <HmacSha256 as Mac>::new_from_slice(k).unwrap_or_else(|_| unreachable!());
    m.update(zeile.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// Ergebnis einer Anfrage.
#[derive(Debug)]
pub struct Antwort {
    pub status: u16,
    pub koerper: String,
    pub verzoegerung_ms: u64,
}

fn antwort(status: u16, koerper: String) -> Antwort {
    Antwort {
        status,
        koerper,
        verzoegerung_ms: 0,
    }
}

fn fehler(status: u16, t: &str) -> Antwort {
    antwort(status, serde_json::json!({ "fehler": t }).to_string())
}

impl Dienst {
    /// Neuer Dienst mit zufälligen Schlüsseln.
    pub fn neu(schluessel_id: &str) -> Self {
        use rand::RngCore;
        let mut s1 = [0u8; 32];
        let mut s2 = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut s1);
        rand::rngs::OsRng.fill_bytes(&mut s2);
        Self {
            schluessel_id: schluessel_id.into(),
            ed: ed25519_dalek::SigningKey::from_bytes(&s1),
            ml: ml_dsa::SigningKey::<ml_dsa::MlDsa65>::from_seed(&s2.into()),
            clients: HashMap::new(),
            nonces: HashMap::new(),
            letztes: None,
            protokoll: Vec::new(),
            stoerung: None,
            verzoegerung_ms: 0,
        }
    }

    pub fn client(&mut self, c: Client) -> Result<(), String> {
        let g = hex::decode(&c.geheimnis_hex).map_err(|_| "Geheimnis nicht hex".to_string())?;
        if g.len() < 32 {
            return Err("Geheimnis kürzer als 32 Bytes".into());
        }
        self.clients.insert(c.id, (g, c.zwecke));
        Ok(())
    }

    pub fn oeffentlich(&self) -> Oeffentlich {
        Oeffentlich {
            id: self.schluessel_id.clone(),
            zweck: "journal".into(),
            ed25519: hex::encode(self.ed.verifying_key().to_bytes()),
            ml_dsa_65: hex::encode(self.ml.expanded_key().verifying_key().encode()),
        }
    }

    fn naechste_stoerung(&mut self) -> Option<Stoerung> {
        let (s, n) = self.stoerung?;
        self.stoerung = if n > 1 { Some((s, n - 1)) } else { None };
        Some(s)
    }

    fn signieren(&self, k: &Koerper) -> Result<Siegel, String> {
        let b = signierbytes(k)?;
        let ed = self.ed.sign(&b);
        let ml = self
            .ml
            .expanded_key()
            .sign_deterministic(&b, &[])
            .map_err(|_| "ML-DSA".to_string())?;
        Ok(Siegel {
            siegel: k.clone(),
            ed25519: hex::encode(ed.to_bytes()),
            ml_dsa_65: hex::encode(ml.encode()),
        })
    }

    /// Bearbeitet eine Anfrage. `kopf` liefert Köpfe ohne Rücksicht auf Groß-/Kleinschreibung.
    pub fn bearbeiten(
        &mut self,
        methode: &str,
        pfad: &str,
        kopf: &dyn Fn(&str) -> Option<String>,
        koerper: &[u8],
        jetzt: i64,
    ) -> Antwort {
        if methode == "GET" && pfad == "/v1/gesund" {
            return antwort(200, r#"{"dienst":"signier-sim"}"#.into());
        }
        let (Some(client), Some(zeit), Some(nonce), Some(sig)) = (
            kopf("PPC-Client"),
            kopf("PPC-Zeit"),
            kopf("PPC-Nonce"),
            kopf("PPC-Signatur"),
        ) else {
            return fehler(401, "Anmeldung fehlt");
        };
        let Some((geheimnis, zwecke)) = self.clients.get(&client).cloned() else {
            return fehler(401, "Anmeldung ungültig");
        };
        let Ok(zeit) = zeit.parse::<i64>() else {
            return fehler(401, "Zeit");
        };
        if (zeit - jetzt).abs() > ZEITFENSTER {
            return fehler(401, "Zeit außerhalb des Fensters");
        }
        if nonce.len() != 32
            || !nonce
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return fehler(401, "Nonce");
        }
        let zeile = format!(
            "PPC-SIGNER-v1\n{methode}\n{pfad}\n{client}\n{zeit}\n{nonce}\n{}",
            hex::encode(Sha256::digest(koerper))
        );
        let soll = hmac_hex(&geheimnis, &zeile);
        let ist = hex::decode(&sig).unwrap_or_default();
        let gleich = soll.len() == ist.len()
            && soll.iter().zip(&ist).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
        if !gleich {
            return fehler(401, "Anmeldung ungültig");
        }
        self.nonces.retain(|_, t| (jetzt - *t).abs() <= ZEITFENSTER);
        if self.nonces.insert((client.clone(), nonce), jetzt).is_some() {
            return fehler(401, "Nonce schon verwendet");
        }
        match (methode, pfad) {
            ("GET", "/v1/schluessel") => {
                let l: Vec<Oeffentlich> = if zwecke.iter().any(|z| z == "journal") {
                    vec![self.oeffentlich()]
                } else {
                    vec![]
                };
                antwort(200, serde_json::to_string(&l).unwrap_or_default())
            }
            ("POST", "/v1/journal-siegel") => {
                if !zwecke.iter().any(|z| z == "journal") {
                    return fehler(403, "Zweck journal nicht erlaubt");
                }
                let k: Koerper = match serde_json::from_slice(koerper) {
                    Ok(k) => k,
                    Err(e) => return fehler(400, &e.to_string()),
                };
                self.siegel(k, jetzt)
            }
            _ => fehler(404, "unbekannt"),
        }
    }

    fn siegel(&mut self, k: Koerper, jetzt: i64) -> Antwort {
        let st = self.naechste_stoerung();
        if matches!(st, Some(Stoerung::Intern | Stoerung::Ablehnen)) {
            self.protokoll
                .push(serde_json::json!({ "zeit": jetzt, "nr": k.nr, "stoerung": st }));
        }
        match st {
            Some(Stoerung::Intern) => return fehler(500, "Störung"),
            Some(Stoerung::Ablehnen) => return fehler(409, "abgelehnt (Störung)"),
            _ => {}
        }
        if k.art != "PPC-SIEGEL" || k.version != 1 || k.schluessel != self.schluessel_id {
            return fehler(409, "Form oder Schlüssel");
        }
        if let Some(l) = &self.letztes
            && l.siegel == k
        {
            return antwort(200, serde_json::to_string(l).unwrap_or_default());
        }
        let (nr, von, vorg) = match &self.letztes {
            None => (1, 1, "0".repeat(64)),
            Some(l) => {
                let h = match signierbytes(&l.siegel) {
                    Ok(b) => hex::encode(Sha256::digest(b)),
                    Err(e) => return fehler(500, &e),
                };
                (l.siegel.nr + 1, l.siegel.bis_seq + 1, h)
            }
        };
        if k.nr != nr || k.von_seq != von || k.vorgaenger != vorg || k.bis_seq < k.von_seq {
            return fehler(409, "kein Anschluss an das letzte Siegel");
        }
        let mut zu = k.clone();
        if st == Some(Stoerung::AndererKoerper) {
            zu.anzahl_belege += 1;
        }
        let mut s = match self.signieren(&zu) {
            Ok(s) => s,
            Err(e) => return fehler(400, &e),
        };
        if st == Some(Stoerung::FalscheSignatur) {
            let mut b = hex::decode(&s.ed25519).unwrap_or_default();
            b[0] ^= 1;
            s.ed25519 = hex::encode(b);
        }
        if !matches!(
            st,
            Some(Stoerung::FalscheSignatur | Stoerung::AndererKoerper)
        ) {
            self.letztes = Some(s.clone());
        }
        self.protokoll.push(serde_json::json!({
            "zeit": jetzt, "nr": k.nr, "stoerung": st,
        }));
        Antwort {
            status: 200,
            koerper: serde_json::to_string(&s).unwrap_or_default(),
            verzoegerung_ms: if st == Some(Stoerung::Verzoegern) {
                self.verzoegerung_ms
            } else {
                0
            },
        }
    }
}
