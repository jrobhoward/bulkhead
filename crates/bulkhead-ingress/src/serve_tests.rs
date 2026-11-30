#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

use bulkhead_native::protocol::ExitReason;
use rstest::rstest;

use super::*;

fn reply(r: &Response) -> Envelope {
    r.to_envelope().into()
}

fn text_of(r: Reply) -> String {
    let body = r.into_body();
    let bytes = futures_body(body);
    String::from_utf8(bytes).unwrap()
}

/// A `Full` body's bytes, without a runtime.
fn futures_body(body: Full<Bytes>) -> Vec<u8> {
    use http_body_util::BodyExt;
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(body.collect()).unwrap().to_bytes().to_vec()
}

#[test]
fn host_of____header_with_port_any_case____lowercase_without_port() {
    let header = HeaderValue::from_static("Shop.Example:8443");

    let host = host_of(Some(&header), &Uri::from_static("/x"));
    let from_target = host_of(None, &Uri::from_static("http://api.example/x"));
    let none = host_of(None, &Uri::from_static("/x"));

    assert_eq!(host.as_deref(), Some("shop.example"));
    assert_eq!(from_target.as_deref(), Some("api.example"));
    assert_eq!(none, None);
}

#[test]
fn redirect____path_and_query____307_under_the_partner_url() {
    let r = redirect("https://node2:8443", &Uri::from_static("/shop/cart?id=7"));

    assert_eq!(r.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(r.headers()[LOCATION], "https://node2:8443/shop/cart?id=7");
}

#[test]
fn from_call____app_response____its_status_headers_and_body() {
    let app = Response::new(201).header("x-a", "1").body("made");

    let r = from_call(Ok(reply(&app)), 1 << 20).unwrap();

    assert_eq!(r.status(), StatusCode::CREATED);
    assert_eq!(r.headers()["x-a"], "1");
    assert_eq!(text_of(r), "made");
}

#[test]
fn from_call____response_body_in_a_blob____the_response_and_its_blob_to_read() {
    let app = Response {
        body_blob: Some(bulkhead_sdk::blob::BlobId(7)),
        ..Response::new(200).header("x-a", "1")
    };

    let blob = *from_call(Ok(reply(&app)), 1 << 20).unwrap_err();

    assert_eq!(blob.1, BlobId(7));
    assert_eq!(blob.0.status, 200);
    assert_eq!(blob.0.headers, vec![("x-a".to_string(), "1".to_string())]);
}

#[test]
fn no_blob____the_drivers_blobs_full_or_too_large____503_with_retry_after_or_413() {
    let full = no_blob(&BlobError::OverQuota);
    let large = no_blob(&BlobError::TooLarge);
    let other = no_blob(&BlobError::Denied);

    assert_eq!(full.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(full.headers()[RETRY_AFTER], "1");
    assert_eq!(large.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(other.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[test]
fn from_call____reply_over_max_response____502() {
    let app = Response::new(200).body(vec![0u8; 100]);

    let r = from_call(Ok(reply(&app)), 10).unwrap();

    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
}

#[test]
fn from_call____header_http_does_not_allow____502() {
    let app = Response::new(200).header("bad header", "x");

    let r = from_call(Ok(reply(&app)), 1 << 20).unwrap();

    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
}

#[rstest]
#[case::noproc(CallError::Noproc, 503)]
#[case::noconnection(CallError::Noconnection, 503)]
#[case::timeout(CallError::Timeout, 504)]
#[case::too_large(CallError::TooLarge, 413)]
#[case::access_denied(CallError::AccessDenied, 403)]
#[case::exited(CallError::Exited(ExitReason::Normal), 502)]
fn from_call____call_error____its_status(#[case] e: CallError, #[case] code: u16) {
    let r = from_call(Err(e), 1 << 20).unwrap();

    assert_eq!(r.status().as_u16(), code);
}

#[test]
fn from_call____overloaded____503_with_retry_after() {
    let r = from_call(Err(CallError::Overloaded), 1 << 20).unwrap();

    assert_eq!(r.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.headers()[RETRY_AFTER], "1");
}

const CLIENT: &str = "00-0102030405060708090a0b0c0d0e0f10-1112131415161718-01";

fn tracing(ppm: u32, accept: bool) -> Tracing {
    Tracing {
        sample_ppm: ppm,
        accept_traceparent: accept,
    }
}

#[test]
fn start_trace____a_clients_sampled_traceparent____its_trace_a_new_span() {
    let t = start_trace(tracing(0, true), Some(CLIENT), || unreachable!()).unwrap();

    assert_eq!(t.trace_hex(), "0102030405060708090a0b0c0d0e0f10");
    assert_ne!(t.span_id, [0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18]);
}

#[test]
fn start_trace____not_accepted_unsampled_or_none____only_the_sample_share() {
    let unsampled = CLIENT.replace("-01", "-00");

    let refused = start_trace(tracing(0, false), Some(CLIENT), || 0);
    let not_sampled = start_trace(tracing(0, true), Some(&unsampled), || 0);
    let under = start_trace(tracing(10, true), None, || 9);
    let over = start_trace(tracing(10, true), None, || 10);

    assert!(refused.is_none());
    assert!(not_sampled.is_none());
    assert!(under.is_some(), "a new trace for a roll under the share");
    assert!(over.is_none());
}

#[test]
fn start_trace____no_share____no_roll_drawn() {
    let none = start_trace(tracing(0, true), None, || panic!("drawn with no share"));

    assert!(none.is_none());
}
