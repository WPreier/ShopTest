//! Szenarien SIM-11 bis SIM-16 (ShopPlan tests/szenarien.md) über die HTTP-Schnittstelle.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use chrono::{DateTime, TimeZone, Utc};
use hmac::{Hmac, Mac};
use http_body_util::BodyExt;
use paket_sim::dienst::{Paketdienst, nummer_gueltig};
use paket_sim::orte::Orte;
use paket_sim::server::{Zustand, router};
use serde_json::{Value, json};
use sha2::Sha256;
use sim_kern::Uhr;
use std::collections::HashSet;
use tower::ServiceExt;

/// Montag, 14.12.2026, 10:00 Wiener Zeit.
fn start() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 14, 9, 0, 0).unwrap()
}

struct Prueflauf {
    app: axum::Router,
    token: String,
}

async fn roh(
    app: &axum::Router,
    methode: &str,
    pfad: &str,
    kopf: &[(&str, &str)],
    koerper: String,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut r = Request::builder().method(methode).uri(pfad);
    for (k, v) in kopf {
        r = r.header(*k, *v);
    }
    let a = app
        .clone()
        .oneshot(r.body(Body::from(koerper)).unwrap())
        .await
        .unwrap();
    let status = a.status();
    let h = a.headers().clone();
    (
        status,
        h,
        a.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

fn als_json(b: &[u8]) -> Value {
    serde_json::from_slice(b).unwrap_or(Value::Null)
}

impl Prueflauf {
    async fn neu() -> Self {
        let z = Zustand::neu(
            Paketdienst::neu(Uhr::fest(start()), Orte::eingebaut()),
            Some("geheim".into()),
        );
        let app = router(z);
        let mut p = Prueflauf {
            app,
            token: String::new(),
        };
        assert_eq!(
            p.steuer(
                "/steuer/kunde",
                json!({ "client_id": "ppc", "client_secret": "s3" })
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        p.anmelden().await;
        p
    }

    async fn anmelden(&mut self) {
        let (s, _, b) = roh(
            &self.app,
            "POST",
            "/oauth/token",
            &[("content-type", "application/x-www-form-urlencoded")],
            "grant_type=client_credentials&client_id=ppc&client_secret=s3".into(),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        self.token = als_json(&b)["access_token"].as_str().unwrap().to_string();
    }

    async fn steuer(&self, pfad: &str, j: Value) -> (StatusCode, Value) {
        let (s, _, b) = roh(
            &self.app,
            "POST",
            pfad,
            &[
                ("content-type", "application/json"),
                ("x-steuer-token", "geheim"),
            ],
            j.to_string(),
        )
        .await;
        (s, als_json(&b))
    }

    async fn api(
        &self,
        methode: &str,
        pfad: &str,
        j: Option<Value>,
        extra: &[(&str, &str)],
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let auth = format!("Bearer {}", self.token);
        let mut kopf = vec![
            ("authorization", auth.as_str()),
            ("content-type", "application/json"),
        ];
        kopf.extend_from_slice(extra);
        roh(
            &self.app,
            methode,
            pfad,
            &kopf,
            j.map(|v| v.to_string()).unwrap_or_default(),
        )
        .await
    }

    /// Stellt die Uhr vor und holt (wie ein echter Client nach Ablauf) ein neues Token.
    async fn uhr_auf(&mut self, t: DateTime<Utc>) {
        self.steuer("/steuer/uhr", json!({ "setzen": t })).await;
        self.anmelden().await;
    }

    async fn status(&self, nr: &str) -> Value {
        let (s, _, b) = self
            .api("GET", &format!("/v1/sendungen/{nr}"), None, &[])
            .await;
        assert_eq!(s, StatusCode::OK);
        als_json(&b)
    }
}

fn ppc() -> Value {
    json!({ "name": "PPC", "strasse": "Sportplatzgasse", "hausnummer": "3", "plz": "7441", "ort": "Pilgersdorf" })
}

fn auftrag(referenz: &str, gewicht_g: u32, plz: &str, ort: &str) -> Value {
    json!({
        "referenz": referenz,
        "absender": ppc(),
        "empfaenger": { "name": "Muster GmbH", "strasse": "Hauptstraße", "hausnummer": "1", "plz": plz, "ort": ort, "land": "AT" },
        "pakete": [{ "gewicht_g": gewicht_g, "laenge_cm": 40, "breite_cm": 30, "hoehe_cm": 20 }]
    })
}

async fn anlegen(p: &Prueflauf, a: Value) -> String {
    let (s, _, b) = p.api("POST", "/v1/sendungen", Some(a), &[]).await;
    assert_eq!(s, StatusCode::CREATED, "{}", String::from_utf8_lossy(&b));
    als_json(&b)["sendungsnummer"].as_str().unwrap().to_string()
}

fn codes(v: &Value) -> Vec<String> {
    v["felder"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn sim_11_sendung_mit_32_kg_wird_abgelehnt() {
    let p = Prueflauf::neu().await;
    let (s, _, b) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(auftrag("B-11", 32_000, "7441", "Pilgersdorf")),
            &[],
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let v = als_json(&b);
    assert_eq!(codes(&v), vec!["GEWICHT_UEBER_GRENZE"]);
    assert_eq!(v["felder"][0]["feld"], "pakete[0].gewicht_g");
    // Aufgeteilt in zwei Pakete wird angenommen.
    let mut a = auftrag("B-11", 16_000, "7441", "Pilgersdorf");
    a["pakete"] = json!([{ "gewicht_g": 16_000, "laenge_cm": 40, "breite_cm": 30, "hoehe_cm": 20 }, { "gewicht_g": 16_000, "laenge_cm": 40, "breite_cm": 30, "hoehe_cm": 20 }]);
    let nr = anlegen(&p, a).await;
    assert!(nummer_gueltig(&nr));
    // Grenzen für Maße
    let mut gross = auftrag("B-11b", 1000, "7441", "Pilgersdorf");
    gross["pakete"][0] =
        json!({ "gewicht_g": 1000, "laenge_cm": 121, "breite_cm": 60, "hoehe_cm": 60 });
    let (_, _, b) = p.api("POST", "/v1/sendungen", Some(gross), &[]).await;
    assert_eq!(
        codes(&als_json(&b)),
        vec!["LAENGE_UEBER_GRENZE", "GURTMASS_UEBER_GRENZE"]
    );
}

#[tokio::test]
async fn sim_12_unbekannte_plz_und_falscher_ort() {
    let p = Prueflauf::neu().await;
    let (s, _, b) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(auftrag("B-12", 1000, "7449", "Nirgendwo")),
            &[],
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(codes(&als_json(&b)), vec!["PLZ_UNBEKANNT"]);
    let (_, _, b) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(auftrag("B-12", 1000, "7441", "Oberpullendorf")),
            &[],
        )
        .await;
    let v = als_json(&b);
    assert_eq!(codes(&v), vec!["ORT_PASST_NICHT"]);
    assert!(
        v["felder"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Pilgersdorf")
    );
    let mut ohne = auftrag("B-12", 1000, "7441", "Pilgersdorf");
    ohne["empfaenger"]["hausnummer"] = json!("");
    let (_, _, b) = p.api("POST", "/v1/sendungen", Some(ohne), &[]).await;
    assert_eq!(codes(&als_json(&b)), vec!["HAUSNUMMER_FEHLT"]);
    // Korrigiert wird angenommen.
    anlegen(&p, auftrag("B-12", 1000, "7441", "Pilgersdorf")).await;
}

fn signatur_pruefen(geheim: &str, w: &Value) -> bool {
    let sig = w["signatur"].as_str().unwrap();
    let (t, h) = sig.split_once(",sha256=").unwrap();
    let t = t.strip_prefix("t=").unwrap();
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(geheim.as_bytes()).unwrap();
    mac.update(format!("{t}.{}", w["koerper"].as_str().unwrap()).as_bytes());
    mac.verify_slice(&hex::decode(h).unwrap()).is_ok()
}

#[tokio::test]
async fn sim_13_statusfolge_mit_doppelten_und_vertauschten_webhooks() {
    let mut p = Prueflauf::neu().await;
    p.steuer(
        "/steuer/webhook",
        json!({ "geheimnis": "wh", "duplikate": true, "vertauschen": true }),
    )
    .await;
    let nr = anlegen(&p, auftrag("B-13", 1500, "1010", "Wien")).await;
    let (s, _, b) = p.api("POST", "/v1/tagesabschluss", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    let m = als_json(&b);
    assert_eq!(m["sendungen"], json!([nr]));
    // Abholung heute 17:00, Zustellung am nächsten Geschäftstag.
    assert_eq!(m["abholung"], json!("2026-12-14T16:00:00Z"));
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 15, 17, 0, 0).unwrap())
        .await;
    assert_eq!(p.status(&nr).await["status"], "zugestellt");

    let (_, _, b) = roh(
        &p.app,
        "GET",
        "/steuer/webhooks",
        &[("x-steuer-token", "geheim")],
        String::new(),
    )
    .await;
    let alle = als_json(&b);
    let alle = alle.as_array().unwrap();
    // Jede Meldung kommt doppelt.
    assert!(alle.len() >= 10, "{}", alle.len());
    assert!(alle.iter().all(|w| signatur_pruefen("wh", w)));
    // Reihenfolge ist irgendwo vertauscht.
    let zeiten: Vec<String> = alle
        .iter()
        .map(|w| {
            serde_json::from_str::<Value>(w["koerper"].as_str().unwrap()).unwrap()["zeit"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert!(zeiten.windows(2).any(|z| z[0] > z[1]), "keine Vertauschung");
    // Wie der Shop verarbeitet: Duplikate über (Status, Zeit) verwerfen, nach Zeit ordnen, neuester Stand gewinnt.
    let mut gesehen = HashSet::new();
    let mut stand: Option<(String, String)> = None;
    let mut mails = 0;
    for w in alle {
        let k: Value = serde_json::from_str(w["koerper"].as_str().unwrap()).unwrap();
        let schluessel = (
            k["status"].as_str().unwrap().to_string(),
            k["zeit"].as_str().unwrap().to_string(),
        );
        if !gesehen.insert(schluessel.clone()) {
            continue;
        }
        if schluessel.0 == "zugestellt" {
            mails += 1;
        }
        if stand.as_ref().is_none_or(|s| schluessel.1 > s.1) {
            stand = Some((schluessel.0, schluessel.1));
        }
    }
    assert_eq!(stand.unwrap().0, "zugestellt");
    assert_eq!(mails, 1, "genau eine Zustellmail");
    // Abfrage statt Webhook liefert dasselbe Ergebnis.
    let (_, _, b) = p
        .api(
            "GET",
            "/v1/aenderungen?seit=2026-12-14T00:00:00Z",
            None,
            &[],
        )
        .await;
    assert_eq!(als_json(&b)["sendungen"][0]["status"], "zugestellt");
}

#[tokio::test]
async fn sim_14_sendung_verloren() {
    let mut p = Prueflauf::neu().await;
    let nr = anlegen(&p, auftrag("B-14", 1500, "7350", "Oberpullendorf")).await;
    p.api("POST", "/v1/tagesabschluss", None, &[]).await;
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 14, 22, 0, 0).unwrap())
        .await;
    assert_eq!(p.status(&nr).await["status"], "im_verteilzentrum");
    let (s, _) = p
        .steuer(
            "/steuer/ereignis",
            json!({ "sendungsnummer": nr, "art": "verloren" }),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    // Kein weiterer Lauf: Status bleibt "verloren".
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 18, 12, 0, 0).unwrap())
        .await;
    let v = p.status(&nr).await;
    assert_eq!(v["status"], "verloren");
    assert!(
        v["ereignisse"].as_array().unwrap().last().unwrap()["text"]
            .as_str()
            .unwrap()
            .contains("Nachforschung")
    );
    // Storno nach Übernahme ist nicht mehr möglich; Ersatzlieferung ist eine neue Sendung.
    let (s, _, _) = p
        .api("DELETE", &format!("/v1/sendungen/{nr}"), None, &[])
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let ersatz = anlegen(&p, auftrag("B-14-ERSATZ", 1500, "7350", "Oberpullendorf")).await;
    assert_ne!(ersatz, nr);
}

#[tokio::test]
async fn sim_15_retourenetikett_mit_qr_und_status() {
    let mut p = Prueflauf::neu().await;
    let kunde = json!({ "name": "Privat Muster", "strasse": "Ring", "hausnummer": "5", "plz": "1010", "ort": "Wien" });
    let (s, _, b) = p
        .api(
            "POST",
            "/v1/retouren",
            Some(json!({ "kunde": kunde, "an": ppc(), "referenz": "RT-15" })),
            &[],
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let v = als_json(&b);
    let nr = v["sendungsnummer"].as_str().unwrap().to_string();
    assert!(nr.starts_with("PPR") && nummer_gueltig(&nr));
    assert!(v["qr_inhalt"].as_str().unwrap().starts_with("RET-"));
    let pdf = B64.decode(v["etikett_base64"].as_str().unwrap()).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(&pdf).contains("RETOURE"));
    // Etikett auch direkt abrufbar.
    let (s, h, b) = p
        .api("GET", &format!("/v1/sendungen/{nr}/etikett"), None, &[])
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["content-type"], "application/pdf");
    assert_eq!(b, pdf);
    // Retouren kommen nicht in den Tagesabschluss des Händlers.
    let (_, _, b) = p.api("POST", "/v1/tagesabschluss", None, &[]).await;
    assert_eq!(als_json(&b)["sendungen"], json!([]));
    let (s, _) = p
        .steuer("/steuer/retoure-abgegeben", json!({ "sendungsnummer": nr }))
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(p.status(&nr).await["status"], "im_paketshop_abgegeben");
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 15, 17, 0, 0).unwrap())
        .await;
    assert_eq!(p.status(&nr).await["status"], "zugestellt");
}

#[tokio::test]
async fn sim_16_monatsabrechnung_mit_adresskorrektur() {
    let mut p = Prueflauf::neu().await;
    let a = anlegen(&p, auftrag("B-16a", 1500, "7441", "Pilgersdorf")).await;
    let b_nr = anlegen(&p, auftrag("B-16b", 5000, "7000", "Eisenstadt")).await;
    let storno = anlegen(&p, auftrag("B-16c", 1000, "7000", "Eisenstadt")).await;
    let (s, _, _) = p
        .api("DELETE", &format!("/v1/sendungen/{storno}"), None, &[])
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    p.api("POST", "/v1/tagesabschluss", None, &[]).await;
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 15, 6, 0, 0).unwrap())
        .await;
    p.steuer(
        "/steuer/ereignis",
        json!({ "sendungsnummer": b_nr, "art": "adresse_korrigiert" }),
    )
    .await;
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap())
        .await;
    assert_eq!(p.status(&a).await["status"], "zugestellt");
    assert_eq!(p.status(&b_nr).await["status"], "zugestellt");

    let (s, h, b) = p
        .api("GET", "/v1/abrechnung?monat=2026-12", None, &[])
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(h["content-type"].to_str().unwrap().starts_with("text/csv"));
    let csv = String::from_utf8(b).unwrap();
    let zeilen: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(zeilen.len(), 3, "{csv}");
    assert!(!csv.contains(&storno));
    let zuschlag = zeilen
        .iter()
        .find(|z| z.contains("Adresskorrektur"))
        .expect("Zuschlag");
    assert!(
        zuschlag.starts_with(&b_nr) && zuschlag.ends_with(";3.50"),
        "{zuschlag}"
    );
    // Abgleich gegen eigene Daten: der Shop erwartet nur Grundpreise und findet genau eine Abweichung.
    let erwartet = [(a.as_str(), "5.90"), (b_nr.as_str(), "7.90")];
    let abweichungen: Vec<&&str> = zeilen
        .iter()
        .filter(|z| {
            !erwartet
                .iter()
                .any(|(n, betrag)| z.starts_with(n) && z.ends_with(&format!(";{betrag}")))
        })
        .collect();
    assert_eq!(abweichungen.len(), 1);
    let (s, _, _) = p
        .api("GET", "/v1/abrechnung?monat=2026-13", None, &[])
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn anmeldung_ratenbegrenzung_idempotenz_und_stoerung() {
    let mut p = Prueflauf::neu().await;
    // Ohne und mit falschem Token
    let (s, _, _) = roh(&p.app, "GET", "/v1/paketshops?plz=7441", &[], String::new()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = roh(
        &p.app,
        "POST",
        "/oauth/token",
        &[],
        "grant_type=client_credentials&client_id=ppc&client_secret=falsch".into(),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, b) = p.api("GET", "/v1/paketshops?plz=7441", None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(als_json(&b)["paketshops"][0]["id"], "PS7441A");

    // Idempotenz: gleicher Schlüssel + gleicher Inhalt = gleiche Sendung; anderer Inhalt = 409.
    let a = auftrag("B-I", 1000, "7441", "Pilgersdorf");
    let (s1, _, b1) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(a.clone()),
            &[("idempotency-key", "k1")],
        )
        .await;
    let (s2, _, b2) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(a),
            &[("idempotency-key", "k1")],
        )
        .await;
    assert_eq!((s1, s2), (StatusCode::CREATED, StatusCode::OK));
    assert_eq!(
        als_json(&b1)["sendungsnummer"],
        als_json(&b2)["sendungsnummer"]
    );
    let (s3, _, _) = p
        .api(
            "POST",
            "/v1/sendungen",
            Some(auftrag("B-J", 1000, "7441", "Pilgersdorf")),
            &[("idempotency-key", "k1")],
        )
        .await;
    assert_eq!(s3, StatusCode::CONFLICT);

    // Ratenbegrenzung je simulierter Minute
    p.steuer("/steuer/limit", json!({ "je_minute": 2 })).await;
    p.uhr_auf(start() + chrono::Duration::seconds(120)).await;
    assert_eq!(
        p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await.0,
        StatusCode::OK
    );
    assert_eq!(
        p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await.0,
        StatusCode::OK
    );
    let (s, h, _) = p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(h["retry-after"], "60");
    p.uhr_auf(start() + chrono::Duration::seconds(181)).await;
    assert_eq!(
        p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await.0,
        StatusCode::OK
    );

    // Störung: 503 mit Retry-After, danach wieder normal
    p.steuer("/steuer/stoerung", json!({ "anzahl": 1 })).await;
    let (s, h, _) = p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(h["retry-after"], "30");
    assert_eq!(
        p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await.0,
        StatusCode::OK
    );

    // Token läuft nach einer Stunde ab
    p.steuer(
        "/steuer/uhr",
        json!({ "setzen": start() + chrono::Duration::seconds(3800) }),
    )
    .await;
    let (s, h, _) = p.api("GET", "/v1/paketshops?plz=1010", None, &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(h["www-authenticate"].to_str().unwrap().contains("expired"));

    // Steuer-API ohne Token gesperrt
    let (s, _, _) = roh(
        &p.app,
        "POST",
        "/steuer/limit",
        &[("content-type", "application/json")],
        "{\"je_minute\":1}".into(),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn zpl_etikett_und_zustellversuch_im_paketshop() {
    let mut p = Prueflauf::neu().await;
    let mut a = auftrag("B-Z", 1000, "1010", "Wien");
    a["etikett_format"] = json!("zpl");
    let nr = anlegen(&p, a).await;
    let (_, h, b) = p
        .api("GET", &format!("/v1/sendungen/{nr}/etikett"), None, &[])
        .await;
    assert_eq!(h["content-type"], "application/zpl");
    let zpl = String::from_utf8(b).unwrap();
    assert!(zpl.starts_with("^XA") && zpl.contains(&nr));
    p.api("POST", "/v1/tagesabschluss", None, &[]).await;
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 15, 8, 0, 0).unwrap())
        .await;
    p.steuer(
        "/steuer/ereignis",
        json!({ "sendungsnummer": nr, "art": "zustellversuch" }),
    )
    .await;
    p.uhr_auf(Utc.with_ymd_and_hms(2026, 12, 16, 12, 0, 0).unwrap())
        .await;
    assert_eq!(p.status(&nr).await["status"], "im_paketshop");
}
