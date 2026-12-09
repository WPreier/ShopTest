//! Zeitstempeldienst über HTTP: Antwort, Signatur, Nonce, Störungen.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use cms::signed_data::SignedData;
use const_oid::db::rfc5912::ID_SHA_256;
use der::asn1::{Int, OctetString};
use der::{Any, Decode, Encode};
use http_body_util::BodyExt;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{DerSignature, VerifyingKey};
use sim_kern::zeit::Zeit;
use tower::ServiceExt;
use tsa_sim::Tsa;
use tsa_sim::server::{Zustand, router};
use x509_tsp::{MessageImprint, TimeStampReq, TimeStampResp, TspVersion, TstInfo};

fn anfrage(hash: [u8; 32], nonce: &[u8]) -> Vec<u8> {
    TimeStampReq {
        version: TspVersion::V1,
        message_imprint: MessageImprint {
            hash_algorithm: x509_cert::spki::AlgorithmIdentifier {
                oid: ID_SHA_256,
                parameters: Some(Any::null()),
            },
            hashed_message: OctetString::new(hash.to_vec()).unwrap(),
        },
        req_policy: None,
        nonce: Some(Int::new(nonce).unwrap()),
        cert_req: true,
        extensions: None,
    }
    .to_der()
    .unwrap()
}

async fn senden(app: &axum::Router, ct: &str, koerper: Vec<u8>) -> (StatusCode, Vec<u8>) {
    let r = Request::builder()
        .method("POST")
        .uri("/tsa")
        .header("content-type", ct)
        .body(Body::from(koerper))
        .unwrap();
    let a = app.clone().oneshot(r).await.unwrap();
    let s = a.status();
    (
        s,
        a.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

async fn steuer(app: &axum::Router, pfad: &str, json: &str) -> StatusCode {
    let r = Request::builder()
        .method("POST")
        .uri(pfad)
        .header("content-type", "application/json")
        .body(Body::from(json.to_string()))
        .unwrap();
    app.clone().oneshot(r).await.unwrap().status()
}

/// Prüft die Signatur des Tokens mit dem mitgelieferten Zertifikat; liefert TSTInfo.
fn pruefen(antwort: &[u8]) -> Result<TstInfo, String> {
    let r = TimeStampResp::from_der(antwort).map_err(|e| e.to_string())?;
    let token = r.time_stamp_token.ok_or("kein Token")?;
    let sd: SignedData = token.content.decode_as().map_err(|e| e.to_string())?;
    let inhalt = sd
        .encap_content_info
        .econtent
        .unwrap()
        .decode_as::<OctetString>()
        .unwrap()
        .into_bytes();
    let zert = match sd.certificates.unwrap().0.get(0).unwrap() {
        cms::cert::CertificateChoices::Certificate(c) => c.clone(),
        _ => return Err("kein Zertifikat".into()),
    };
    let vk = VerifyingKey::from_sec1_bytes(
        zert.tbs_certificate
            .subject_public_key_info
            .subject_public_key
            .raw_bytes(),
    )
    .unwrap();
    let si = sd.signer_infos.0.get(0).unwrap();
    let attrs = si.signed_attrs.as_ref().unwrap().to_der().unwrap();
    let sig = DerSignature::from_bytes(si.signature.as_bytes()).unwrap();
    vk.verify(&attrs, &sig)
        .map_err(|_| "Signatur".to_string())?;
    TstInfo::from_der(&inhalt).map_err(|e| e.to_string())
}

fn app() -> axum::Router {
    router(Zustand::neu(
        Tsa::neu().unwrap(),
        Zeit::fest("2027-01-05T01:15:00Z".parse().unwrap()),
        None,
    ))
}

#[tokio::test]
async fn stempel_mit_hash_nonce_und_zeit() {
    let app = app();
    let (s, b) = senden(
        &app,
        "application/timestamp-query",
        anfrage([7; 32], &[0x11, 0x22]),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let t = pruefen(&b).unwrap();
    assert_eq!(t.message_imprint.hashed_message.as_bytes(), &[7; 32]);
    assert_eq!(t.nonce.unwrap().as_bytes(), &[0x11, 0x22]);
    assert_eq!(t.gen_time.to_unix_duration().as_secs(), 1_799_111_700);
    // Falscher Inhaltstyp und Müll.
    assert_eq!(
        senden(&app, "text/plain", vec![]).await.0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let (s, b) = senden(&app, "application/timestamp-query", b"muell".to_vec()).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        TimeStampResp::from_der(&b)
            .unwrap()
            .time_stamp_token
            .is_none()
    );
}

#[tokio::test]
async fn stoerungen() {
    let app = app();
    assert_eq!(
        steuer(&app, "/steuer/stoerung", r#"{"art":"intern"}"#).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        senden(&app, "application/timestamp-query", anfrage([1; 32], &[1]))
            .await
            .0,
        StatusCode::INTERNAL_SERVER_ERROR
    );
    // Danach wieder normal.
    assert!(
        pruefen(
            &senden(&app, "application/timestamp-query", anfrage([1; 32], &[1]))
                .await
                .1
        )
        .is_ok()
    );

    steuer(&app, "/steuer/stoerung", r#"{"art":"falsche_nonce"}"#).await;
    let t = pruefen(
        &senden(&app, "application/timestamp-query", anfrage([1; 32], &[9]))
            .await
            .1,
    )
    .unwrap();
    assert_ne!(t.nonce.unwrap().as_bytes(), &[9]);

    steuer(&app, "/steuer/stoerung", r#"{"art":"falscher_hash"}"#).await;
    let t = pruefen(
        &senden(&app, "application/timestamp-query", anfrage([1; 32], &[9]))
            .await
            .1,
    )
    .unwrap();
    assert_ne!(t.message_imprint.hashed_message.as_bytes(), &[1; 32]);

    steuer(&app, "/steuer/stoerung", r#"{"art":"fremder_schluessel"}"#).await;
    assert_eq!(
        pruefen(
            &senden(&app, "application/timestamp-query", anfrage([1; 32], &[9]))
                .await
                .1
        )
        .unwrap_err(),
        "Signatur"
    );

    steuer(&app, "/steuer/stoerung", r#"{"art":"ablehnen"}"#).await;
    let b = senden(&app, "application/timestamp-query", anfrage([1; 32], &[9]))
        .await
        .1;
    assert!(
        TimeStampResp::from_der(&b)
            .unwrap()
            .time_stamp_token
            .is_none()
    );

    // Uhr nur vorwärts.
    assert_eq!(
        steuer(&app, "/steuer/uhr", r#"{"vorstellen_sekunden":3600}"#).await,
        StatusCode::OK
    );
    let t = pruefen(
        &senden(&app, "application/timestamp-query", anfrage([1; 32], &[9]))
            .await
            .1,
    )
    .unwrap();
    assert_eq!(t.gen_time.to_unix_duration().as_secs(), 1_799_115_300);
}
