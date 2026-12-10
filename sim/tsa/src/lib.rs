//! Virtueller Zeitstempeldienst nach RFC 3161 (ShopPlan Kap. 06, O-21, V-39).
//!
//! Gegenstelle für `ppc-zeitstempel`: nimmt `TimeStampReq` an und antwortet mit
//! `TimeStampResp`, signiert mit ECDSA P-256 (RustCrypto, also unabhängig von
//! der AWS-LC-Prüfung im Shop). Eine eigene Test-CA stellt das TSA-Zertifikat
//! aus (Zweck nur `timeStamping`, kritisch), wie bei einem qualifizierten
//! Vertrauensdiensteanbieter.
//!
//! Störungen für Tests: Ablehnung, falscher Hash, falsche Nonce, fremder
//! Schlüssel, HTTP 500 und Verzögerung.

pub mod server;

use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};
use const_oid::ObjectIdentifier;
use const_oid::db::rfc5911::{ID_CONTENT_TYPE, ID_MESSAGE_DIGEST, ID_SIGNED_DATA};
use const_oid::db::rfc5912::{
    ECDSA_WITH_SHA_256, ID_EC_PUBLIC_KEY, ID_SHA_256, ID_SHA_384, ID_SHA_512, SECP_256_R_1,
};
use der::asn1::{BitString, GeneralizedTime, Int, OctetString, SetOfVec};
use der::{Any, Decode, Encode};
use p256::ecdsa::{DerSignature, SigningKey, signature::Signer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::str::FromStr;
use std::time::Duration;
use x509_cert::attr::Attribute;
use x509_cert::certificate::{Certificate, TbsCertificate, Version};
use x509_cert::ext::Extension;
use x509_cert::ext::pkix::ExtendedKeyUsage;
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};
use x509_cert::time::{Time, Validity};
use x509_tsp::{TimeStampReq, TimeStampResp, TspVersion, TstInfo};

/// `id-ct-TSTInfo`.
pub const ID_CT_TST_INFO: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.1.4");
/// Richtlinie (Policy) des Simulators; ein echter Anbieter nennt seine im Vertrag.
pub const RICHTLINIE: &str = "1.3.6.1.4.1.99999.3161.1";

/// Störung für die nächsten Anfragen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stoerung {
    /// Status `rejection` (2), kein Token.
    Ablehnen,
    /// Token über einen anderen Hash.
    FalscherHash,
    /// Token mit anderer Nonce.
    FalscheNonce,
    /// Signiert mit einem Schlüssel, den die CA nicht bestätigt hat.
    FremderSchluessel,
    /// HTTP 500.
    Intern,
    /// Antwort erst nach `verzoegerung_ms`.
    Verzoegern,
}

/// Ein ausgestellter Stempel (Steuer-API `/steuer/protokoll`).
#[derive(Debug, Clone, Serialize)]
pub struct Eintrag {
    pub seriennummer: u64,
    pub zeit: String,
    pub hash: String,
    pub stoerung: Option<Stoerung>,
}

fn f(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn ganzzahl(n: u64) -> Vec<u8> {
    let b = n.to_be_bytes();
    let start = b.iter().position(|x| *x != 0).unwrap_or(7);
    let mut v = b[start..].to_vec();
    if v[0] & 0x80 != 0 {
        v.insert(0, 0);
    }
    v
}

fn ecdsa() -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid: ECDSA_WITH_SHA_256,
        parameters: None,
    }
}

fn neuer_schluessel() -> SigningKey {
    use p256::elliptic_curve::Generate;
    SigningKey::try_generate_from_rng(&mut getrandom::SysRng).expect("Zufall vom Betriebssystem")
}

fn zertifikat(
    seriell: u8,
    aussteller: &Name,
    inhaber: &Name,
    schluessel: &SigningKey,
    signierer: &SigningKey,
    tsa: bool,
) -> Result<Certificate, String> {
    let zeit = |s: u64| -> Result<Time, String> {
        Ok(Time::GeneralTime(
            GeneralizedTime::from_unix_duration(Duration::from_secs(s)).map_err(f)?,
        ))
    };
    let mut ext = Vec::new();
    if tsa {
        ext.push(Extension {
            extn_id: ObjectIdentifier::new_unwrap("2.5.29.37"),
            critical: true,
            extn_value: OctetString::new(
                ExtendedKeyUsage(vec![ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.3.8")])
                    .to_der()
                    .map_err(f)?,
            )
            .map_err(f)?,
        });
    }
    let punkt = schluessel.verifying_key().to_sec1_point(false);
    let tbs = TbsCertificate {
        version: Version::V3,
        serial_number: SerialNumber::new(&[seriell]).map_err(f)?,
        signature: ecdsa(),
        issuer: aussteller.clone(),
        validity: Validity {
            not_before: zeit(1_767_225_600)?,
            not_after: zeit(2_082_758_400)?,
        },
        subject: inhaber.clone(),
        subject_public_key_info: SubjectPublicKeyInfoOwned {
            algorithm: AlgorithmIdentifierOwned {
                oid: ID_EC_PUBLIC_KEY,
                parameters: Some(Any::encode_from(&SECP_256_R_1).map_err(f)?),
            },
            subject_public_key: BitString::from_bytes(punkt.as_bytes()).map_err(f)?,
        },
        issuer_unique_id: None,
        subject_unique_id: None,
        extensions: (!ext.is_empty()).then_some(ext),
    };
    let sig: DerSignature = signierer.sign(&tbs.to_der().map_err(f)?);
    Ok(Certificate {
        tbs_certificate: tbs,
        signature_algorithm: ecdsa(),
        signature: BitString::from_bytes(sig.as_bytes()).map_err(f)?,
    })
}

/// Der Zeitstempeldienst.
#[derive(Debug)]
pub struct Tsa {
    ca: Certificate,
    tsa: Certificate,
    schluessel: SigningKey,
    fremd: SigningKey,
    seriell: u64,
    pub protokoll: Vec<Eintrag>,
    /// Störung und wie oft noch.
    pub stoerung: Option<(Stoerung, u32)>,
    pub verzoegerung_ms: u64,
}

/// Ergebnis einer Anfrage: HTTP-Status und Körper.
#[derive(Debug)]
pub enum Antwort {
    Ok(Vec<u8>),
    Intern,
    Verzoegert(Duration, Vec<u8>),
}

impl Tsa {
    pub fn neu() -> Result<Self, String> {
        let ca_k = neuer_schluessel();
        let tsa_k = neuer_schluessel();
        let ca_name =
            Name::from_str("CN=PPC Test-Zeitstempel-CA (ShopTest),O=PPC Test").map_err(f)?;
        let tsa_name = Name::from_str("CN=PPC Test-TSA (ShopTest),O=PPC Test").map_err(f)?;
        Ok(Self {
            ca: zertifikat(1, &ca_name, &ca_name, &ca_k, &ca_k, false)?,
            tsa: zertifikat(2, &ca_name, &tsa_name, &tsa_k, &ca_k, true)?,
            schluessel: tsa_k,
            fremd: neuer_schluessel(),
            seriell: 0,
            protokoll: Vec::new(),
            stoerung: None,
            verzoegerung_ms: 0,
        })
    }

    /// Wurzelzertifikat als PEM (Vertrauensanker für den Shop).
    pub fn anker_pem(&self) -> Result<String, String> {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(self.ca.to_der().map_err(f)?);
        let mut s = String::from("-----BEGIN CERTIFICATE-----\n");
        for z in b64.as_bytes().chunks(64) {
            s.push_str(std::str::from_utf8(z).map_err(f)?);
            s.push('\n');
        }
        s.push_str("-----END CERTIFICATE-----\n");
        Ok(s)
    }

    fn naechste_stoerung(&mut self) -> Option<Stoerung> {
        let (s, n) = self.stoerung?;
        self.stoerung = if n > 1 { Some((s, n - 1)) } else { None };
        Some(s)
    }

    /// Beantwortet eine Anfrage (DER) zur Zeit `jetzt`.
    pub fn beantworten(&mut self, anfrage: &[u8], jetzt: jiff::Timestamp) -> Antwort {
        let st = self.naechste_stoerung();
        match st {
            Some(Stoerung::Intern) => return Antwort::Intern,
            Some(Stoerung::Verzoegern) => {
                let a = self
                    .stempeln(anfrage, jetzt, None)
                    .unwrap_or_else(|_| self.ablehnung());
                return Antwort::Verzoegert(Duration::from_millis(self.verzoegerung_ms), a);
            }
            _ => {}
        }
        Antwort::Ok(
            self.stempeln(anfrage, jetzt, st)
                .unwrap_or_else(|_| self.ablehnung()),
        )
    }

    fn ablehnung(&self) -> Vec<u8> {
        TimeStampResp {
            status: cmpv2::status::PkiStatusInfo {
                status: cmpv2::status::PkiStatus::Rejection,
                status_string: None,
                fail_info: None,
            },
            time_stamp_token: None,
        }
        .to_der()
        .unwrap_or_default()
    }

    fn stempeln(
        &mut self,
        anfrage: &[u8],
        jetzt: jiff::Timestamp,
        st: Option<Stoerung>,
    ) -> Result<Vec<u8>, String> {
        let req = TimeStampReq::from_der(anfrage).map_err(f)?;
        let alg = req.message_imprint.hash_algorithm.oid;
        let laenge = match alg {
            ID_SHA_256 => 32,
            ID_SHA_384 => 48,
            ID_SHA_512 => 64,
            _ => return Err("Hashverfahren".into()),
        };
        if req.message_imprint.hashed_message.as_bytes().len() != laenge
            || st == Some(Stoerung::Ablehnen)
        {
            return Err("abgelehnt".into());
        }
        self.seriell += 1;
        let mut imprint = req.message_imprint.clone();
        if st == Some(Stoerung::FalscherHash) {
            let mut h = imprint.hashed_message.as_bytes().to_vec();
            h[0] ^= 0xff;
            imprint.hashed_message = OctetString::new(h).map_err(f)?;
        }
        let nonce = if st == Some(Stoerung::FalscheNonce) {
            Some(Int::new(&[0x01, 0x02, 0x03]).map_err(f)?)
        } else {
            req.nonce.clone()
        };
        let sekunden = u64::try_from(jetzt.as_second()).map_err(f)?;
        let tst = TstInfo {
            version: TspVersion::V1,
            policy: ObjectIdentifier::new_unwrap(RICHTLINIE),
            message_imprint: imprint,
            serial_number: Int::new(&ganzzahl(self.seriell)).map_err(f)?,
            gen_time: GeneralizedTime::from_unix_duration(Duration::from_secs(sekunden))
                .map_err(f)?,
            accuracy: Some(x509_tsp::Accuracy {
                seconds: Some(1),
                millis: None,
                micros: None,
            }),
            ordering: false,
            nonce,
            tsa: None,
            extensions: None,
        };
        let inhalt = tst.to_der().map_err(f)?;
        let attr = |oid, wert: Any| -> Result<Attribute, String> {
            Ok(Attribute {
                oid,
                values: SetOfVec::try_from(vec![wert]).map_err(f)?,
            })
        };
        let attrs: SetOfVec<Attribute> = SetOfVec::try_from(vec![
            attr(
                ID_CONTENT_TYPE,
                Any::encode_from(&ID_CT_TST_INFO).map_err(f)?,
            )?,
            attr(
                ID_MESSAGE_DIGEST,
                Any::encode_from(&OctetString::new(Sha256::digest(&inhalt).to_vec()).map_err(f)?)
                    .map_err(f)?,
            )?,
        ])
        .map_err(f)?;
        let k = if st == Some(Stoerung::FremderSchluessel) {
            &self.fremd
        } else {
            &self.schluessel
        };
        let sig: DerSignature = k.sign(&attrs.to_der().map_err(f)?);
        let si = SignerInfo {
            version: CmsVersion::V1,
            sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: self.tsa.tbs_certificate.issuer.clone(),
                serial_number: self.tsa.tbs_certificate.serial_number.clone(),
            }),
            digest_alg: AlgorithmIdentifierOwned {
                oid: ID_SHA_256,
                parameters: None,
            },
            signed_attrs: Some(attrs),
            signature_algorithm: ecdsa(),
            signature: OctetString::new(sig.as_bytes()).map_err(f)?,
            unsigned_attrs: None,
        };
        let sd = SignedData {
            version: CmsVersion::V3,
            digest_algorithms: SetOfVec::try_from(vec![AlgorithmIdentifierOwned {
                oid: ID_SHA_256,
                parameters: None,
            }])
            .map_err(f)?,
            encap_content_info: EncapsulatedContentInfo {
                econtent_type: ID_CT_TST_INFO,
                econtent: Some(Any::encode_from(&OctetString::new(inhalt).map_err(f)?).map_err(f)?),
            },
            certificates: Some(CertificateSet(
                SetOfVec::try_from(vec![CertificateChoices::Certificate(self.tsa.clone())])
                    .map_err(f)?,
            )),
            crls: None,
            signer_infos: SignerInfos(SetOfVec::try_from(vec![si]).map_err(f)?),
        };
        self.protokoll.push(Eintrag {
            seriennummer: self.seriell,
            zeit: jetzt.to_string(),
            hash: hex::encode(req.message_imprint.hashed_message.as_bytes()),
            stoerung: st,
        });
        TimeStampResp {
            status: cmpv2::status::PkiStatusInfo {
                status: cmpv2::status::PkiStatus::Accepted,
                status_string: None,
                fail_info: None,
            },
            time_stamp_token: Some(ContentInfo {
                content_type: ID_SIGNED_DATA,
                content: Any::encode_from(&sd).map_err(f)?,
            }),
        }
        .to_der()
        .map_err(f)
    }
}
