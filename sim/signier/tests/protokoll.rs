//! Protokoll v1 des virtuellen Signierdienstes: Anmeldung, Nonce, Anschluss, Idempotenz, Störungen.

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use signier_sim::{Client, Dienst, Koerper, Siegel, Stoerung, signierbytes};

const GEHEIM: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const JETZT: i64 = 1_798_970_400;

fn dienst() -> Dienst {
    let mut d = Dienst::neu("journal-2027-1");
    d.client(Client {
        id: "ledger".into(),
        geheimnis_hex: GEHEIM.into(),
        zwecke: vec!["journal".into()],
    })
    .unwrap();
    d.client(Client {
        id: "fremd".into(),
        geheimnis_hex: GEHEIM.into(),
        zwecke: vec!["beleg".into()],
    })
    .unwrap();
    d
}

fn anfrage(
    d: &mut Dienst,
    client: &str,
    methode: &str,
    pfad: &str,
    k: &[u8],
    zeit: i64,
    nonce: &str,
) -> (u16, String) {
    let zeile = format!(
        "PPC-SIGNER-v1\n{methode}\n{pfad}\n{client}\n{zeit}\n{nonce}\n{}",
        hex::encode(Sha256::digest(k))
    );
    let mut m = <Hmac<Sha256> as Mac>::new_from_slice(&hex::decode(GEHEIM).unwrap()).unwrap();
    m.update(zeile.as_bytes());
    let sig = hex::encode(m.finalize().into_bytes());
    let (c, z, n) = (client.to_string(), zeit.to_string(), nonce.to_string());
    let kopf = move |name: &str| match name {
        "PPC-Client" => Some(c.clone()),
        "PPC-Zeit" => Some(z.clone()),
        "PPC-Nonce" => Some(n.clone()),
        "PPC-Signatur" => Some(sig.clone()),
        _ => None,
    };
    let a = d.bearbeiten(methode, pfad, &kopf, k, JETZT);
    (a.status, a.koerper)
}

fn nonce(i: u32) -> String {
    format!("{i:032x}")
}

fn koerper(nr: u64, von: u64, bis: u64, vorgaenger: String) -> Koerper {
    Koerper {
        art: "PPC-SIEGEL".into(),
        version: 1,
        nr,
        von_seq: von,
        bis_seq: bis,
        letzter_hash: "ab".repeat(32),
        merkle_wurzel: "cd".repeat(32),
        anzahl_belege: bis - von + 1,
        erstellt: "2027-01-04T02:15:00Z".into(),
        vorgaenger,
        schluessel: "journal-2027-1".into(),
    }
}

fn siegeln(d: &mut Dienst, k: &Koerper, i: u32) -> (u16, String) {
    anfrage(
        d,
        "ledger",
        "POST",
        "/v1/journal-siegel",
        &serde_json::to_vec(k).unwrap(),
        JETZT,
        &nonce(i),
    )
}

fn ed_gueltig(d: &Dienst, s: &Siegel) -> bool {
    let pk: [u8; 32] = hex::decode(d.oeffentlich().ed25519)
        .unwrap()
        .try_into()
        .unwrap();
    let sig: [u8; 64] = hex::decode(&s.ed25519).unwrap().try_into().unwrap();
    VerifyingKey::from_bytes(&pk)
        .unwrap()
        .verify(
            &signierbytes(&s.siegel).unwrap(),
            &Signature::from_bytes(&sig),
        )
        .is_ok()
}

#[test]
fn kette_und_idempotenz() {
    let mut d = dienst();
    let k1 = koerper(1, 1, 5, "0".repeat(64));
    let (st, t) = siegeln(&mut d, &k1, 1);
    assert_eq!(st, 200, "{t}");
    let s1: Siegel = serde_json::from_str(&t).unwrap();
    assert_eq!(s1.siegel, k1);
    assert!(ed_gueltig(&d, &s1));
    // Dieselbe Anfrage (neue Nonce) liefert dasselbe Siegel.
    let (st, t2) = siegeln(&mut d, &k1, 2);
    assert_eq!((st, t2.as_str()), (200, t.as_str()));
    // Anschluss: nr 2 ab Seq 6 mit Hash des Vorgängers.
    let h = hex::encode(Sha256::digest(signierbytes(&s1.siegel).unwrap()));
    let (st, _) = siegeln(&mut d, &koerper(2, 7, 9, h.clone()), 3);
    assert_eq!(st, 409, "Lücke wird abgelehnt");
    let (st, _) = siegeln(&mut d, &koerper(2, 6, 9, "1".repeat(64)), 4);
    assert_eq!(st, 409, "falscher Vorgänger wird abgelehnt");
    let (st, t) = siegeln(&mut d, &koerper(2, 6, 9, h), 5);
    assert_eq!(st, 200, "{t}");
}

#[test]
fn anmeldung() {
    let mut d = dienst();
    let a = d.bearbeiten("GET", "/v1/schluessel", &|_| None, b"", JETZT);
    assert_eq!(a.status, 401);
    let (st, t) = anfrage(
        &mut d,
        "ledger",
        "GET",
        "/v1/schluessel",
        b"",
        JETZT,
        &nonce(1),
    );
    assert_eq!(st, 200);
    assert!(t.contains("journal-2027-1"));
    let (st, _) = anfrage(
        &mut d,
        "ledger",
        "GET",
        "/v1/schluessel",
        b"",
        JETZT,
        &nonce(1),
    );
    assert_eq!(st, 401, "Nonce nur einmal");
    let (st, _) = anfrage(
        &mut d,
        "ledger",
        "GET",
        "/v1/schluessel",
        b"",
        JETZT - 121,
        &nonce(2),
    );
    assert_eq!(st, 401, "Zeitfenster 120 s");
    let (st, _) = anfrage(
        &mut d,
        "ledger",
        "GET",
        "/v1/schluessel",
        b"",
        JETZT,
        &"A".repeat(32),
    );
    assert_eq!(st, 401, "Nonce nur Kleinbuchstaben");
    let (st, _) = anfrage(
        &mut d,
        "unbekannt",
        "GET",
        "/v1/schluessel",
        b"",
        JETZT,
        &nonce(3),
    );
    assert_eq!(st, 401);
    let k = serde_json::to_vec(&koerper(1, 1, 1, "0".repeat(64))).unwrap();
    let (st, _) = anfrage(
        &mut d,
        "fremd",
        "POST",
        "/v1/journal-siegel",
        &k,
        JETZT,
        &nonce(4),
    );
    assert_eq!(st, 403, "Zweck je Client");
    assert!(
        d.client(Client {
            id: "kurz".into(),
            geheimnis_hex: "00".repeat(31),
            zwecke: vec![]
        })
        .is_err()
    );
}

#[test]
fn stoerungen() {
    let mut d = dienst();
    let k1 = koerper(1, 1, 2, "0".repeat(64));
    d.stoerung = Some((Stoerung::Intern, 1));
    assert_eq!(siegeln(&mut d, &k1, 1).0, 500);
    d.stoerung = Some((Stoerung::FalscheSignatur, 1));
    let (st, t) = siegeln(&mut d, &k1, 2);
    assert_eq!(st, 200);
    assert!(!ed_gueltig(&d, &serde_json::from_str(&t).unwrap()));
    d.stoerung = Some((Stoerung::AndererKoerper, 1));
    let s: Siegel = serde_json::from_str(&siegeln(&mut d, &k1, 3).1).unwrap();
    assert_ne!(s.siegel, k1);
    d.stoerung = Some((Stoerung::Ablehnen, 1));
    assert_eq!(siegeln(&mut d, &k1, 4).0, 409);
    // Nach den Störungen ist der Zustand unverändert: Siegel 1 gelingt.
    d.verzoegerung_ms = 50;
    d.stoerung = Some((Stoerung::Verzoegern, 1));
    let a = {
        let (st, t) = siegeln(&mut d, &k1, 5);
        assert_eq!(st, 200);
        t
    };
    assert!(ed_gueltig(&d, &serde_json::from_str(&a).unwrap()));
    assert_eq!(d.protokoll.len(), 5);
}
