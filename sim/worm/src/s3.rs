//! Speicher und Regeln des virtuellen Objektspeichers (ohne HTTP).

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

type HmacSha256 = Hmac<Sha256>;

/// Eine Version eines Objekts.
#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub version_id: String,
    #[serde(skip)]
    pub daten: Vec<u8>,
    pub sha256: String,
    pub groesse: usize,
    pub modus: Option<String>,
    pub bis: Option<String>,
    pub meta: BTreeMap<String, String>,
    pub loeschmarke: bool,
    pub angelegt: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Bucket {
    pub objektsperre: bool,
    /// Schlüssel → Versionen (älteste zuerst).
    pub objekte: BTreeMap<String, Vec<Version>>,
}

/// Störungen für Tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stoerung {
    /// HTTP 500 (`InternalError`).
    Intern,
    /// HTTP 503 (`SlowDown`).
    Drosseln,
    /// Nimmt die Ablage an, setzt aber keine Sperre (ein fehlerhafter Speicher).
    SperreVergessen,
}

/// Fehler im S3-Format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Fehler {
    pub status: u16,
    pub code: &'static str,
    pub text: String,
}

pub fn fehler(status: u16, code: &'static str, text: impl Into<String>) -> S3Fehler {
    S3Fehler {
        status,
        code,
        text: text.into(),
    }
}

impl S3Fehler {
    pub fn xml(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Error><Code>{}</Code><Message>{}</Message></Error>",
            self.code,
            sim_kern::xml::text(&self.text)
        )
    }
}

fn hmac(k: &[u8], d: &str) -> Vec<u8> {
    let mut m = <HmacSha256 as Mac>::new_from_slice(k).unwrap_or_else(|_| unreachable!());
    m.update(d.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// Prüft eine Signatur V4. `kopf` mit Kleinbuchstaben-Namen.
pub fn sigv4_pruefen(
    zugaenge: &BTreeMap<String, String>,
    methode: &str,
    pfad_roh: &str,
    abfrage_roh: &str,
    kopf: &BTreeMap<String, String>,
    jetzt: jiff::Timestamp,
) -> Result<(), S3Fehler> {
    let auth = kopf
        .get("authorization")
        .ok_or_else(|| fehler(403, "AccessDenied", "Authorization fehlt"))?;
    let rest = auth
        .strip_prefix("AWS4-HMAC-SHA256 ")
        .ok_or_else(|| fehler(400, "InvalidArgument", "nur AWS4-HMAC-SHA256"))?;
    let mut cred = "";
    let mut signiert = "";
    let mut sig = "";
    for teil in rest.split(',') {
        let teil = teil.trim();
        if let Some(v) = teil.strip_prefix("Credential=") {
            cred = v;
        } else if let Some(v) = teil.strip_prefix("SignedHeaders=") {
            signiert = v;
        } else if let Some(v) = teil.strip_prefix("Signature=") {
            sig = v;
        }
    }
    let c: Vec<&str> = cred.split('/').collect();
    let [id, datum, region, "s3", "aws4_request"] = c.as_slice() else {
        return Err(fehler(400, "AuthorizationHeaderMalformed", "Credential"));
    };
    let geheim = zugaenge
        .get(*id)
        .ok_or_else(|| fehler(403, "InvalidAccessKeyId", "unbekannter Schlüssel"))?;
    let amz = kopf
        .get("x-amz-date")
        .ok_or_else(|| fehler(403, "AccessDenied", "x-amz-date fehlt"))?;
    if !amz.starts_with(datum) {
        return Err(fehler(403, "SignatureDoesNotMatch", "Datum passt nicht"));
    }
    let zeit = jiff::civil::DateTime::strptime("%Y%m%dT%H%M%SZ", amz)
        .ok()
        .and_then(|d| jiff::tz::Offset::UTC.to_timestamp(d).ok())
        .ok_or_else(|| fehler(403, "AccessDenied", "x-amz-date"))?;
    if (zeit.as_second() - jetzt.as_second()).abs() > 900 {
        return Err(fehler(
            403,
            "RequestTimeTooSkewed",
            "Uhrzeit weicht mehr als 15 min ab",
        ));
    }
    let namen: Vec<&str> = signiert.split(';').collect();
    for pflicht in ["host", "x-amz-date", "x-amz-content-sha256"] {
        if !namen.contains(&pflicht) {
            return Err(fehler(
                403,
                "AccessDenied",
                format!("{pflicht} nicht signiert"),
            ));
        }
    }
    let mut kanon = String::new();
    for n in &namen {
        let w = kopf
            .get(*n)
            .ok_or_else(|| fehler(403, "AccessDenied", format!("Kopf {n} fehlt")))?;
        kanon.push_str(&format!("{n}:{}\n", w.trim()));
    }
    let nutzlast = kopf
        .get("x-amz-content-sha256")
        .cloned()
        .unwrap_or_default();
    let anfrage = format!("{methode}\n{pfad_roh}\n{abfrage_roh}\n{kanon}\n{signiert}\n{nutzlast}");
    let bereich = format!("{datum}/{region}/s3/aws4_request");
    let zu = format!(
        "AWS4-HMAC-SHA256\n{amz}\n{bereich}\n{}",
        hex::encode(Sha256::digest(anfrage.as_bytes()))
    );
    let mut k = hmac(format!("AWS4{geheim}").as_bytes(), datum);
    k = hmac(&k, region);
    k = hmac(&k, "s3");
    k = hmac(&k, "aws4_request");
    let soll = hex::encode(hmac(&k, &zu));
    // Vergleich in konstanter Zeit.
    let gleich = soll.len() == sig.len()
        && soll
            .bytes()
            .zip(sig.bytes())
            .fold(0u8, |a, (x, y)| a | (x ^ y))
            == 0;
    if !gleich {
        return Err(fehler(403, "SignatureDoesNotMatch", "Signatur passt nicht"));
    }
    Ok(())
}

/// Der Speicher.
#[derive(Debug, Default)]
pub struct Speicher {
    pub zugaenge: BTreeMap<String, String>,
    pub buckets: BTreeMap<String, Bucket>,
    pub stoerung: Option<(Stoerung, u32)>,
    zaehler: u64,
}

impl Speicher {
    pub fn naechste_stoerung(&mut self) -> Option<Stoerung> {
        let (s, n) = self.stoerung?;
        self.stoerung = if n > 1 { Some((s, n - 1)) } else { None };
        Some(s)
    }

    fn neue_version(&mut self) -> String {
        self.zaehler += 1;
        format!("v{:08}", self.zaehler)
    }

    fn bucket(&mut self, name: &str) -> Result<&mut Bucket, S3Fehler> {
        self.buckets
            .get_mut(name)
            .ok_or_else(|| fehler(404, "NoSuchBucket", name.to_string()))
    }

    /// Legt eine neue Version an.
    pub fn ablegen(
        &mut self,
        bucket: &str,
        schluessel: &str,
        daten: Vec<u8>,
        kopf: &BTreeMap<String, String>,
        jetzt: jiff::Timestamp,
        sperre_vergessen: bool,
    ) -> Result<String, S3Fehler> {
        let sha = Sha256::digest(&daten);
        if kopf.get("x-amz-content-sha256").map(String::as_str) != Some(hex::encode(sha).as_str()) {
            return Err(fehler(
                400,
                "XAmzContentSHA256Mismatch",
                "x-amz-content-sha256 passt nicht zum Inhalt",
            ));
        }
        let sperre = self.bucket(bucket)?.objektsperre;
        let pruefsumme = kopf.get("x-amz-checksum-sha256");
        if let Some(p) = pruefsumme {
            use base64::Engine;
            if base64::engine::general_purpose::STANDARD.encode(sha) != *p {
                return Err(fehler(
                    400,
                    "BadDigest",
                    "x-amz-checksum-sha256 passt nicht",
                ));
            }
        } else if sperre && !kopf.contains_key("content-md5") {
            return Err(fehler(
                400,
                "InvalidRequest",
                "Content-MD5 oder x-amz-checksum ist bei Objektsperre Pflicht",
            ));
        }
        let modus = kopf.get("x-amz-object-lock-mode").cloned();
        let bis = kopf.get("x-amz-object-lock-retain-until-date").cloned();
        if modus.is_some() || bis.is_some() {
            if !sperre {
                return Err(fehler(400, "InvalidRequest", "Bucket ohne Objektsperre"));
            }
            let (Some(m), Some(b)) = (&modus, &bis) else {
                return Err(fehler(
                    400,
                    "InvalidArgument",
                    "Modus und Frist nur gemeinsam",
                ));
            };
            if m != "COMPLIANCE" && m != "GOVERNANCE" {
                return Err(fehler(
                    400,
                    "InvalidArgument",
                    "Modus COMPLIANCE oder GOVERNANCE",
                ));
            }
            let t: jiff::Timestamp = b
                .parse()
                .map_err(|_| fehler(400, "InvalidArgument", "Frist kein Zeitpunkt"))?;
            if t <= jetzt {
                return Err(fehler(
                    400,
                    "InvalidArgument",
                    "Frist muss in der Zukunft liegen",
                ));
            }
        }
        let meta = kopf
            .iter()
            .filter(|(k, _)| k.starts_with("x-amz-meta-"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let id = self.neue_version();
        let v = Version {
            version_id: id.clone(),
            sha256: hex::encode(sha),
            groesse: daten.len(),
            daten,
            modus: if sperre_vergessen { None } else { modus },
            bis: if sperre_vergessen { None } else { bis },
            meta,
            loeschmarke: false,
            angelegt: jetzt.to_string(),
        };
        self.bucket(bucket)?
            .objekte
            .entry(schluessel.to_string())
            .or_default()
            .push(v);
        Ok(id)
    }

    /// Neueste Version (ohne Löschmarke) oder eine bestimmte.
    pub fn lesen(
        &mut self,
        bucket: &str,
        schluessel: &str,
        version: Option<&str>,
    ) -> Result<Version, S3Fehler> {
        let b = self.bucket(bucket)?;
        let liste = b
            .objekte
            .get(schluessel)
            .ok_or_else(|| fehler(404, "NoSuchKey", schluessel.to_string()))?;
        let v = match version {
            Some(id) => liste
                .iter()
                .find(|v| v.version_id == id)
                .ok_or_else(|| fehler(404, "NoSuchVersion", id.to_string()))?,
            None => liste
                .last()
                .ok_or_else(|| fehler(404, "NoSuchKey", schluessel.to_string()))?,
        };
        if v.loeschmarke {
            return Err(fehler(404, "NoSuchKey", schluessel.to_string()));
        }
        Ok(v.clone())
    }

    /// Löschen: ohne Version → Löschmarke; mit Version → nur wenn nicht gesperrt.
    pub fn loeschen(
        &mut self,
        bucket: &str,
        schluessel: &str,
        version: Option<&str>,
        umgehen: bool,
        jetzt: jiff::Timestamp,
    ) -> Result<(), S3Fehler> {
        let neu = self.neue_version();
        let b = self.bucket(bucket)?;
        let liste = b
            .objekte
            .get_mut(schluessel)
            .ok_or_else(|| fehler(404, "NoSuchKey", schluessel.to_string()))?;
        let Some(id) = version else {
            liste.push(Version {
                version_id: neu,
                daten: Vec::new(),
                sha256: String::new(),
                groesse: 0,
                modus: None,
                bis: None,
                meta: BTreeMap::new(),
                loeschmarke: true,
                angelegt: jetzt.to_string(),
            });
            return Ok(());
        };
        let pos = liste
            .iter()
            .position(|v| v.version_id == id)
            .ok_or_else(|| fehler(404, "NoSuchVersion", id.to_string()))?;
        let v = &liste[pos];
        if let (Some(m), Some(b)) = (&v.modus, &v.bis) {
            let bis: jiff::Timestamp = b.parse().unwrap_or(jiff::Timestamp::MAX);
            let gesperrt = jetzt < bis && (m == "COMPLIANCE" || !umgehen);
            if gesperrt {
                return Err(fehler(
                    403,
                    "AccessDenied",
                    format!("Version {id} gesperrt bis {b} ({m})"),
                ));
            }
        }
        liste.remove(pos);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beispiel „GET Object“ aus der AWS-Dokumentation zu Signature Version 4.
    #[test]
    fn sigv4_beispiel_der_aws_doku() {
        let mut z = BTreeMap::new();
        z.insert(
            "AKIAIOSFODNN7EXAMPLE".to_string(),
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
        );
        let leer = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let mut k = BTreeMap::new();
        k.insert("host".into(), "examplebucket.s3.amazonaws.com".into());
        k.insert("range".into(), "bytes=0-9".into());
        k.insert("x-amz-content-sha256".into(), leer.into());
        k.insert("x-amz-date".into(), "20130524T000000Z".into());
        k.insert(
            "authorization".into(),
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41".into(),
        );
        let jetzt: jiff::Timestamp = "2013-05-24T00:05:00Z".parse().unwrap();
        assert_eq!(sigv4_pruefen(&z, "GET", "/test.txt", "", &k, jetzt), Ok(()));
        assert_eq!(
            sigv4_pruefen(&z, "GET", "/test2.txt", "", &k, jetzt)
                .unwrap_err()
                .code,
            "SignatureDoesNotMatch"
        );
        let spaet: jiff::Timestamp = "2013-05-24T01:00:00Z".parse().unwrap();
        assert_eq!(
            sigv4_pruefen(&z, "GET", "/test.txt", "", &k, spaet)
                .unwrap_err()
                .code,
            "RequestTimeTooSkewed"
        );
    }
}

#[cfg(test)]
mod sperre_tests {
    use super::*;
    use base64::Engine;

    fn kopf(daten: &[u8], modus: Option<&str>, bis: Option<&str>) -> BTreeMap<String, String> {
        let sha = Sha256::digest(daten);
        let mut k = BTreeMap::new();
        k.insert("x-amz-content-sha256".into(), hex::encode(sha));
        k.insert(
            "x-amz-checksum-sha256".into(),
            base64::engine::general_purpose::STANDARD.encode(sha),
        );
        if let Some(m) = modus {
            k.insert("x-amz-object-lock-mode".into(), m.into());
        }
        if let Some(b) = bis {
            k.insert("x-amz-object-lock-retain-until-date".into(), b.into());
        }
        k
    }

    #[test]
    fn compliance_haelt_bis_zum_fristende() {
        let mut s = Speicher::default();
        s.buckets.insert(
            "w".into(),
            Bucket {
                objektsperre: true,
                objekte: BTreeMap::new(),
            },
        );
        let t0: jiff::Timestamp = "2027-01-05T01:15:00Z".parse().unwrap();
        let bis = "2035-01-01T00:00:00Z";
        let v1 = s
            .ablegen(
                "w",
                "siegel/a.json",
                b"eins".to_vec(),
                &kopf(b"eins", Some("COMPLIANCE"), Some(bis)),
                t0,
                false,
            )
            .unwrap();
        // Versionierung: zweite Ablage überschreibt nicht, sondern legt eine neue Version an.
        let v2 = s
            .ablegen(
                "w",
                "siegel/a.json",
                b"zwei".to_vec(),
                &kopf(b"zwei", Some("COMPLIANCE"), Some(bis)),
                t0,
                false,
            )
            .unwrap();
        assert_ne!(v1, v2);
        assert_eq!(
            s.lesen("w", "siegel/a.json", Some(&v1)).unwrap().daten,
            b"eins"
        );
        // Version löschen: verweigert, auch mit Umgehung.
        assert_eq!(
            s.loeschen("w", "siegel/a.json", Some(&v1), true, t0)
                .unwrap_err()
                .code,
            "AccessDenied"
        );
        // Löschmarke geht, die Versionen bleiben lesbar.
        s.loeschen("w", "siegel/a.json", None, false, t0).unwrap();
        assert_eq!(
            s.lesen("w", "siegel/a.json", None).unwrap_err().code,
            "NoSuchKey"
        );
        assert_eq!(
            s.lesen("w", "siegel/a.json", Some(&v1)).unwrap().daten,
            b"eins"
        );
        // Nach Fristende darf gelöscht werden.
        let spaeter: jiff::Timestamp = "2035-01-01T00:00:01Z".parse().unwrap();
        s.loeschen("w", "siegel/a.json", Some(&v1), false, spaeter)
            .unwrap();
        // Governance: nur mit Umgehung.
        let g = s
            .ablegen(
                "w",
                "g",
                b"g".to_vec(),
                &kopf(b"g", Some("GOVERNANCE"), Some(bis)),
                t0,
                false,
            )
            .unwrap();
        assert!(s.loeschen("w", "g", Some(&g), false, t0).is_err());
        s.loeschen("w", "g", Some(&g), true, t0).unwrap();
        // Ohne Prüfsumme, mit falscher Prüfsumme, mit Frist in der Vergangenheit: abgelehnt.
        let mut k = kopf(b"x", None, None);
        k.remove("x-amz-checksum-sha256");
        assert_eq!(
            s.ablegen("w", "x", b"x".to_vec(), &k, t0, false)
                .unwrap_err()
                .code,
            "InvalidRequest"
        );
        let mut k = kopf(b"x", None, None);
        k.insert("x-amz-checksum-sha256".into(), "AAAA".into());
        assert_eq!(
            s.ablegen("w", "x", b"x".to_vec(), &k, t0, false)
                .unwrap_err()
                .code,
            "BadDigest"
        );
        let k = kopf(b"x", Some("COMPLIANCE"), Some("2020-01-01T00:00:00Z"));
        assert!(s.ablegen("w", "x", b"x".to_vec(), &k, t0, false).is_err());
    }
}
