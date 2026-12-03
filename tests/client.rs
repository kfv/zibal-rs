// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! The client on the wire, checked against a loopback server: hosts,
//! methods, headers, the access token, and transport behaviour.

use std::time::Duration;

use serde_json::{Value, json};

use zibal::ebank::{AccountRef, TransferRequest};
use zibal::facility::Image;
use zibal::gateway::{Merchant, PaymentRequest, VerifyStatus};
use zibal::{Client, Error, MAX_RESPONSE_BYTES};

mod common;

use common::{Captured, Reply, serve, serve_once};

const TOKEN: &str = "test-token";

/// A client sending both hosts' calls to `base`, with the test token.
fn client(base: &str) -> Client {
    Client::builder()
        .gateway_url(base)
        .api_url(base)
        .access_token(TOKEN)
        .build()
        .unwrap()
}

fn json_body(got: &Captured) -> Value {
    assert_eq!(got.method, "POST");
    assert_eq!(got.header("content-type"), Some("application/json"));
    assert_eq!(got.header("accept"), Some("application/json"));
    serde_json::from_slice(&got.body).unwrap()
}

/// A base URL nothing listens on: a request that does go out fails as a
/// transport error.
fn dead_base() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    base
}

#[tokio::test]
async fn payment_request() {
    let (base, got) = serve_once(
        200,
        br#"{"trackId":15966442233311,"result":100,"message":"success"}"#
            .to_vec(),
    )
    .await;
    let c = client(&base);
    let req = PaymentRequest::new(160_000, "https://shop.example/back");
    let id = c.payment_request(&Merchant::sandbox(), &req).await.unwrap();
    assert_eq!(id, 15_966_442_233_311);
    assert_eq!(c.start_url(id), format!("{base}/start/15966442233311"));

    let got = got.await.unwrap();
    assert_eq!(got.target, "/v1/request");
    assert!(
        got.header("user-agent").unwrap().starts_with("zibal/"),
        "{:?}",
        got.header("user-agent")
    );
    // The gateway authenticates by the merchant key: the token stays home.
    assert_eq!(got.header("authorization"), None);
    assert_eq!(
        json_body(&got),
        json!({
            "merchant": "zibal",
            "amount": 160000,
            "callbackUrl": "https://shop.example/back",
        })
    );
}

#[tokio::test]
async fn verify() {
    let (base, got) =
        serve_once(200, br#"{"result":201,"message":"x"}"#.to_vec()).await;
    let v = client(&base)
        .lazy_verify(&Merchant::sandbox(), 7)
        .await
        .unwrap();
    assert_eq!(v.status, VerifyStatus::AlreadyVerified);
    let got = got.await.unwrap();
    assert_eq!(got.target, "/verify");
    assert_eq!(json_body(&got), json!({"merchant": "zibal", "trackId": 7}));

    let (base, _) = serve_once(200, br#"{"result":202}"#.to_vec()).await;
    match client(&base).verify(&Merchant::sandbox(), 7).await {
        Err(Error::Api(e)) => assert_eq!(e.result, Some(202)),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn token_calls() {
    let (base, got) = serve_once(
        200,
        br#"{"result":1,"message":"x","data":[{"id":1,"balance":5}]}"#.to_vec(),
    )
    .await;
    let w = client(&base).wallets().await.unwrap();
    assert_eq!(w[0].balance, Some(5));
    let got = got.await.unwrap();
    assert_eq!(got.method, "GET");
    assert_eq!(got.target, "/v1/wallet/list");
    assert_eq!(got.header("authorization"), Some("Bearer test-token"));
    assert_eq!(got.header("accept"), Some("application/json"));
    assert_eq!(got.header("content-type"), None);
    assert!(got.body.is_empty());

    let (base, got) = serve_once(
        200,
        br#"{"result":1,"data":{"trackerId":"19","checkouts":[]}}"#.to_vec(),
    )
    .await;
    let mut t = TransferRequest::new(10_000, "IR030170000005652765600012");
    t.unique_code = Some("12".into());
    let out = client(&base).transfer(&t).await.unwrap();
    assert_eq!(out.tracker_id.as_deref(), Some("19"));
    let got = got.await.unwrap();
    assert_eq!(got.target, "/ebank/v1/account/checkout/create/");
    assert_eq!(got.header("authorization"), Some("Bearer test-token"));
    assert_eq!(json_body(&got)["uniqueCode"], "12");
}

#[tokio::test]
async fn queries_and_trailing_slashes() {
    let (base, got) = serve_once(200, br#"{"balance":686404}"#.to_vec()).await;
    let b = client(&format!("{base}/proxy/"))
        .balance(&AccountRef::Number("751-810 1".into()), true)
        .await
        .unwrap();
    assert_eq!(b.balance, Some(686_404));
    let got = got.await.unwrap();
    assert_eq!(got.method, "GET");
    assert_eq!(
        got.target,
        "/proxy/ebank/v1/account/balance/?accountNumber=751-810%201&update=true"
    );
}

#[tokio::test]
async fn no_token_no_request() {
    let c = Client::builder()
        .api_url(dead_base())
        .gateway_url(dead_base())
        .build()
        .unwrap();
    for r in [
        c.wallets().await.map(drop),
        c.polpay_refund(1, None).await.map(drop),
    ] {
        assert!(matches!(r, Err(Error::InvalidArgument(_))), "{r:?}");
    }
}

#[tokio::test]
async fn refusals_reach_the_caller() {
    let (base, _) =
        serve_once(400, br#"{"result":3,"message":"wrong key"}"#.to_vec())
            .await;
    match client(&base).wallets().await {
        Err(Error::Api(e)) => {
            assert_eq!((e.status, e.result), (400, Some(3)));
            assert_eq!(e.message.as_deref(), Some("wrong key"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn large_responses_are_refused() {
    let mut big = br#"{"result":1,"data":[],"message":""#.to_vec();
    big.resize(MAX_RESPONSE_BYTES + 1, b'x');
    let (base, _) = serve_once(200, big).await;
    assert!(matches!(
        client(&base).wallets().await,
        Err(Error::ResponseTooLarge)
    ));
}

#[tokio::test]
async fn transport_errors() {
    let (base, _) = serve(Reply::Hang).await;
    let c = Client::builder()
        .gateway_url(&base)
        .timeout(Duration::from_millis(200))
        .build()
        .unwrap();
    match c.verify(&Merchant::sandbox(), 1).await {
        Err(Error::Transport(e)) => assert!(e.is_timeout(), "{e:?}"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        client(&dead_base()).verify(&Merchant::sandbox(), 1).await,
        Err(Error::Transport(_))
    ));
}

#[tokio::test]
async fn national_card_ocr_is_a_form() {
    let (base, got) = serve_once(
        200,
        br#"{"result":1,"data":{"result":true,"serialCard":"3g35"}}"#.to_vec(),
    )
    .await;
    let front =
        Image::new("front.jpg", "image/jpeg", vec![0xff; 70_000]).unwrap();
    let card = client(&base)
        .national_card_ocr(Some(&front), None)
        .await
        .unwrap();
    assert_eq!(card.serial_card.as_deref(), Some("3g35"));
    let got = got.await.unwrap();
    assert!(got.complete);
    assert_eq!(got.target, "/v1/facility/nationalCardOcr");
    assert_eq!(got.header("authorization"), Some("Bearer test-token"));
    let kind = got.header("content-type").unwrap();
    let boundary = kind.strip_prefix("multipart/form-data; boundary=").unwrap();
    assert!(got.body.starts_with(format!("--{boundary}\r\n").as_bytes()));
    assert!(got.body.ends_with(format!("--{boundary}--\r\n").as_bytes()));
}
