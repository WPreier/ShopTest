//! Tests über HTTP: Steuer-API, Empfängerüberprüfung und Störungen (SIM-10).

use axum::body::Body;
use axum::http::{Request, StatusCode};
use chrono::{NaiveDate, NaiveTime};
use ebics_sim::bank::{Bank, Einstellungen, zeitpunkt};
use ebics_sim::kunde::{Antwort, Kunde};
use ebics_sim::server::{Zustand, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sim_kern::Uhr;
use tower::ServiceExt;

const PPC: &str = "AT611904300234573201";

async fn senden(
    app: &axum::Router,
    methode: &str,
    pfad: &str,
    koerper: String,
    json_art: bool,
    token: Option<&str>,
) -> (StatusCode, String) {
    let mut r = Request::builder().method(methode).uri(pfad);
    r = r.header(
        "content-type",
        if json_art {
            "application/json"
        } else {
            "text/xml"
        },
    );
    if let Some(t) = token {
        r = r.header("x-steuer-token", t);
    }
    let antwort = app
        .clone()
        .oneshot(r.body(Body::from(koerper)).unwrap())
        .await
        .unwrap();
    let status = antwort.status();
    let bytes = antwort.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn steuer(app: &axum::Router, pfad: &str, j: Value) -> (StatusCode, Value) {
    let (s, t) = senden(app, "POST", pfad, j.to_string(), true, Some("geheim")).await;
    (s, serde_json::from_str(&t).unwrap_or(Value::Null))
}

async fn ebics(app: &axum::Router, xml: String) -> (StatusCode, String) {
    senden(app, "POST", "/ebics", xml, false, None).await
}

fn pain001(msg_id: &str) -> String {
    format!(
        "<Document xmlns=\"urn:iso:std:iso:20022:tech:xsd:pain.001.001.09\"><CstmrCdtTrfInitn><GrpHdr><MsgId>{msg_id}</MsgId><CreDtTm>2026-12-08T09:00:00</CreDtTm><NbOfTxs>1</NbOfTxs><CtrlSum>15.00</CtrlSum><InitgPty><Nm>PPC</Nm></InitgPty></GrpHdr><PmtInf><PmtInfId>P1</PmtInfId><PmtMtd>TRF</PmtMtd><ReqdExctnDt><Dt>2026-12-08</Dt></ReqdExctnDt><Dbtr><Nm>PPC</Nm></Dbtr><DbtrAcct><Id><IBAN>{PPC}</IBAN></Id></DbtrAcct><CdtTrfTxInf><PmtId><EndToEndId>ERST-1</EndToEndId></PmtId><Amt><InstdAmt Ccy=\"EUR\">15.00</InstdAmt></Amt><Cdtr><Nm>Muster GmbH</Nm></Cdtr><CdtrAcct><Id><IBAN>DE89370400440532013000</IBAN></Id></CdtrAcct></CdtTrfTxInf></PmtInf></CstmrCdtTrfInitn></Document>"
    )
}

#[tokio::test]
async fn sim_10_zeitueberschreitung_beim_hochladen() {
    let start = zeitpunkt(
        NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
        NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
    );
    let bank = Bank::neu(Uhr::fest(start), Einstellungen::default(), 1024);
    let app = router(Zustand::neu(bank, Some("geheim".into())));

    // Steuer-API ohne Token gesperrt
    let (s, _) = senden(&app, "POST", "/steuer/konto", "{}".into(), true, None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);

    assert_eq!(
        steuer(
            &app,
            "/steuer/teilnehmer",
            json!({"partner":"PPC","user":"WOLF","name":"W"})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        steuer(
            &app,
            "/steuer/konto",
            json!({"iban":PPC,"inhaber":"PPC","partner":"PPC","saldo_cent":100000})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        steuer(
            &app,
            "/steuer/fremdkonto",
            json!({"iban":"DE89370400440532013000","name":"Muster GmbH"})
        )
        .await
        .0,
        StatusCode::OK
    );
    let mut kunde = Kunde::neu("PPCSIM", "PPC", "WOLF", 1024);
    // Freischalten vor INI/HIA geht nicht
    assert_eq!(
        steuer(
            &app,
            "/steuer/teilnehmer/freischalten",
            json!({"partner":"PPC","user":"WOLF"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert!(
        Antwort::lesen(&ebics(&app, kunde.ini()).await.1)
            .unwrap()
            .ok()
    );
    assert!(
        Antwort::lesen(&ebics(&app, kunde.hia()).await.1)
            .unwrap()
            .ok()
    );
    assert_eq!(
        steuer(
            &app,
            "/steuer/teilnehmer/freischalten",
            json!({"partner":"PPC","user":"WOLF"})
        )
        .await
        .0,
        StatusCode::OK
    );

    // Empfängerüberprüfung
    let (_, v) = senden(
        &app,
        "POST",
        "/vop/v1/payee-verifications",
        json!({"iban":"DE89370400440532013000","name":"Muster GmbH"}).to_string(),
        true,
        None,
    )
    .await;
    assert_eq!(serde_json::from_str::<Value>(&v).unwrap()["result"], "MTCH");

    // Upload: die Antwort auf das letzte Segment geht verloren
    let xml = pain001("M-SIM10");
    let (init, segmente) = kunde.btu("SCT", "pain.001", xml.as_bytes(), None);
    let a = Antwort::lesen(&ebics(&app, init).await.1).unwrap();
    let tx = a.transaktion.unwrap();
    steuer(
        &app,
        "/steuer/stoerung",
        json!({"art":"zeitueberschreitung"}),
    )
    .await;
    let (s, _) = ebics(&app, kunde.segment(&tx, 1, true, &segmente[0])).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT);

    // Zustand „unklar“: Shop fragt den Statusbericht ab, statt erneut einzureichen
    let mut psr = Vec::new();
    loop {
        let init = kunde.btd("PSR", "pain.002");
        let a = Antwort::lesen(&ebics(&app, init).await.1).unwrap();
        if a.technisch == "090005" {
            break;
        }
        let tx = a.transaktion.clone().unwrap();
        use base64::Engine;
        let roh = base64::engine::general_purpose::STANDARD
            .decode(a.daten.unwrap())
            .unwrap();
        psr.push(String::from_utf8(ebics_sim::ebics::entpacken(&roh).unwrap()).unwrap());
        assert_eq!(
            Antwort::lesen(&ebics(&app, kunde.quittung(&tx, true)).await.1)
                .unwrap()
                .technisch,
            "011000"
        );
    }
    assert_eq!(
        psr.len(),
        1,
        "Auftrag wurde trotz verlorener Antwort genau einmal verarbeitet"
    );
    assert!(
        psr[0].contains("<OrgnlMsgId>M-SIM10</OrgnlMsgId>")
            && psr[0].contains("<GrpSts>ACCP</GrpSts>")
    );

    // Wird doch erneut eingereicht, erkennt die Bank die Dublette
    let (init, segmente) = kunde.btu("SCT", "pain.001", xml.as_bytes(), None);
    let tx = Antwort::lesen(&ebics(&app, init).await.1)
        .unwrap()
        .transaktion
        .unwrap();
    assert!(
        Antwort::lesen(
            &ebics(&app, kunde.segment(&tx, 1, true, &segmente[0]))
                .await
                .1
        )
        .unwrap()
        .ok()
    );

    // Uhr vorstellen, Konto prüfen: genau eine Belastung
    steuer(&app, "/steuer/uhr", json!({"vorstellen_sekunden": 3600})).await;
    let (_, k) = senden(
        &app,
        "GET",
        &format!("/steuer/konto/{PPC}"),
        String::new(),
        true,
        Some("geheim"),
    )
    .await;
    let k: Value = serde_json::from_str(&k).unwrap();
    assert_eq!(k["saldo"], 100000 - 1500);

    // Störung „intern“ und „defektes XML“
    steuer(&app, "/steuer/stoerung", json!({"art":"intern"})).await;
    let (_, t) = ebics(&app, kunde.btd("EOP", "camt.053")).await;
    assert!(t.contains("061099"));
    steuer(&app, "/steuer/stoerung", json!({"art":"defektes_xml"})).await;
    let (_, t) = ebics(&app, kunde.hev()).await;
    assert!(
        Antwort::lesen(&t).is_err(),
        "abgeschnittene Antwort ist kein XML"
    );
}

#[tokio::test]
async fn eingang_und_widerspruch_ueber_steuer_api() {
    let start = zeitpunkt(
        NaiveDate::from_ymd_opt(2026, 12, 8).unwrap(),
        NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
    );
    let app = router(Zustand::neu(
        Bank::neu(Uhr::fest(start), Einstellungen::default(), 1024),
        None,
    ));
    steuer(
        &app,
        "/steuer/konto",
        json!({"iban":PPC,"inhaber":"PPC","partner":"PPC"}),
    )
    .await;
    let (s, v) = steuer(&app, "/steuer/eingang", json!({"an_iban":PPC,"betrag_cent":4200,"von_name":"Kunde","von_iban":"DE89370400440532013000","zweck":"RE-1"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let (s, _) = steuer(
        &app,
        "/steuer/widerspruch",
        json!({"end_to_end":"GIBT-ES-NICHT"}),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, d) = senden(&app, "GET", "/steuer/dokumente", String::new(), true, None).await;
    assert!(d.contains("camt.054"));
}
