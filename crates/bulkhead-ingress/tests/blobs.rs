//! HTTP bodies over a message's 16 MiB as blobs (ROADMAP BL2): a request
//! body with a length is written into a blob shared with an app that
//! declares `bulkhead:blobs`, a reply's blob body is sent from its
//! mapping, and the blobs are freed once the request is answered. The SDK
//! fixture's `/sum` hashes a body however it came, and `/blob/<n>`
//! answers n bytes as a blob.

#![cfg(any(target_os = "linux", target_os = "freebsd"))]
#![allow(non_snake_case)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::expect_used)]

mod common;

use std::net::SocketAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bulkhead_host::routes::HttpRoute;
use common::{INGRESS, Listen, Served, request, until};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MIB: usize = 1 << 20;

struct Shared {
    /// The driver and apps run here, outliving every test's own runtime.
    _tokio: tokio::runtime::Runtime,
    s: Served,
    /// The TLS listener's certificate, for HTTP/2.
    cert: Vec<u8>,
    _certs: tempfile::TempDir,
}

/// One runtime, the driver on `main` and `tls`, `big` (`bulkhead:blobs`,
/// bodies up to 64 MiB on `/big`) and `small` (no blobs, `/small`).
fn shared() -> &'static Shared {
    static SHARED: OnceLock<Shared> = OnceLock::new();
    SHARED.get_or_init(|| std::thread::spawn(start).join().unwrap())
}

fn start() -> Shared {
    let tokio = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let certs = tempfile::tempdir().unwrap();
    let made = rcgen::generate_simple_self_signed(vec!["big.example".to_string()]).unwrap();
    std::fs::write(certs.path().join("big.pem"), made.cert.pem()).unwrap();
    std::fs::write(
        certs.path().join("big.key"),
        made.signing_key.serialize_pem(),
    )
    .unwrap();
    let app = |prefix: &str, blobs: bool, max_body: &str| {
        let mut capabilities = json!({ "bulkhead:http-routes": {
            "routes": [{ "path_prefix": prefix }],
            "max_body": max_body,
            "timeout_ms": 20_000
        } });
        if blobs {
            capabilities["bulkhead:blobs"] = json!({ "max_bytes": "256MiB" });
        }
        json!({
            "kind": "native-process",
            "native": { "program": "executable" },
            "supervision": { "intensity": 100, "backoff": { "initial_ms": 1, "max_ms": 5 } },
            "limits": { "callback_deadline_ms": 20_000, "memory_max": "512MiB", "message_max_bytes": "17MiB" },
            "capabilities": capabilities,
        })
    };
    let listeners = vec![
        Listen::with(
            "main",
            json!({ "max_response": 64 * MIB, "body_timeout_ms": 20_000 }),
        ),
        Listen {
            name: "tls",
            args: json!({
                "tls": [{ "cert": "/driver/big.pem", "key": "/driver/big.key", "hosts": ["big.example"] }],
                "max_response": 64 * MIB,
                "body_timeout_ms": 20_000,
            }),
            files: vec![certs.path().join("big.pem"), certs.path().join("big.key")],
        },
    ];
    let s = tokio.block_on(async {
        let s = common::serve(listeners, |_| None).await;
        for (name, spec) in [
            ("big", app("/big", true, "64MiB")),
            ("small", app("/small", false, "16MiB")),
        ] {
            s.start_app(name, &spec).await;
            s.routes
                .set(
                    name,
                    HttpRoute::from_manifest(&common::manifest(name, &spec)),
                )
                .unwrap();
        }
        let main = s.address("main");
        until("the driver has the routes", || async {
            request(main, "GET", "/small/x", &[], "").await.status != 404
        })
        .await;
        s
    });
    Shared {
        _tokio: tokio,
        s,
        cert: made.cert.der().to_vec(),
        _certs: certs,
    }
}

fn at(listener: &str) -> SocketAddr {
    shared().s.address(listener)
}

/// As the fixture's `/sum`.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3)
    })
}

/// `n` bytes of `i % 251`, as the fixture's `/blob/<n>`.
fn pattern(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i % 251) as u8).collect()
}

/// What a raw request got: its status, head (lower case) and body bytes.
struct Got {
    status: u16,
    head: String,
    body: Vec<u8>,
}

/// One HTTP/1.1 request with `body` on its own connection: with a
/// `content-length`, or `chunked` in 1 MiB chunks.
async fn send(method: &str, path: &str, body: &[u8], chunked: bool) -> Got {
    let mut stream = tokio::net::TcpStream::connect(at("main")).await.unwrap();
    let length = if chunked {
        "transfer-encoding: chunked".to_string()
    } else {
        format!("content-length: {}", body.len())
    };
    let head = format!(
        "{method} {path} HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n{length}\r\n\r\n"
    );
    let write = async {
        stream.write_all(head.as_bytes()).await?;
        if chunked {
            for piece in body.chunks(MIB) {
                stream
                    .write_all(format!("{:x}\r\n", piece.len()).as_bytes())
                    .await?;
                stream.write_all(piece).await?;
                stream.write_all(b"\r\n").await?;
            }
            stream.write_all(b"0\r\n\r\n").await?;
        } else {
            stream.write_all(body).await?;
        }
        Ok::<_, std::io::Error>(())
    };
    // The driver may answer and close before the whole body is sent.
    let _ = write.await;
    // An early answer (411, 413) comes before the driver closes with the
    // rest of the body unread, which resets the connection: keep what came
    // before the reset (FreeBSD reports it after the bytes).
    let mut raw = Vec::new();
    let read = async {
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match stream.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset && !raw.is_empty() => {
                    break;
                }
                Err(e) => panic!("reading the answer: {e}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(30), read)
        .await
        .expect("no answer in 30 s");
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Got {
        status,
        head,
        body: raw[split + 4..].to_vec(),
    }
}

/// Wait until neither the driver nor `big` holds a blob.
async fn blobs_freed() {
    let rt = &shared().s.rt;
    until("every blob freed", || async {
        rt.blob_usage(INGRESS) == (0, 0) && rt.blob_usage("big") == (0, 0)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request____body_over_16_mib_with_a_length____reaches_the_app_as_a_blob_then_freed() {
    let body = pattern(40 * MIB + 7);

    let got = send("POST", "/big/sum", &body, false).await;

    assert_eq!(got.status, 200, "{}", String::from_utf8_lossy(&got.body));
    assert_eq!(
        String::from_utf8_lossy(&got.body),
        format!("len={} fnv={:016x} blob=yes", body.len(), fnv(&body))
    );
    blobs_freed().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request____body_under_16_mib____in_the_call_as_before() {
    let body = pattern(3 * MIB);

    let got = send("POST", "/big/sum", &body, false).await;

    assert_eq!(
        String::from_utf8_lossy(&got.body),
        format!("len={} fnv={:016x} blob=no", body.len(), fnv(&body))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request____chunked_past_16_mib____411() {
    let body = pattern(20 * MIB);

    let got = send("POST", "/big/sum", &body, true).await;

    assert_eq!(got.status, 411);
    blobs_freed().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request____chunked_under_16_mib____in_the_call() {
    let body = pattern(5 * MIB);

    let got = send("POST", "/big/sum", &body, true).await;

    assert_eq!(
        String::from_utf8_lossy(&got.body),
        format!("len={} fnv={:016x} blob=no", body.len(), fnv(&body))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn request____over_16_mib_to_an_app_without_blobs____413() {
    let body = pattern(17 * MIB);

    let got = send("POST", "/small/sum", &body, false).await;

    assert_eq!(got.status, 413, "{}", got.head);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reply____blob_body_over_16_mib____sent_whole_then_freed() {
    let n = 40 * MIB + 3;

    let got = send("GET", &format!("/big/blob/{n}"), b"", false).await;

    assert_eq!(got.status, 200, "{}", got.head);
    assert!(
        got.head.contains(&format!("content-length: {n}")),
        "{}",
        got.head
    );
    assert_eq!(got.body.len(), n);
    assert_eq!(fnv(&got.body), fnv(&pattern(n)));
    blobs_freed().await;
}

/// HTTP/2 over TLS: a request body over 16 MiB with a length, and a blob
/// reply, as over HTTP/1.1.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn h2____blob_request_and_reply____as_over_http1() {
    use http_body_util::BodyExt;
    let mut sender = h2().await;
    let body = pattern(24 * MIB);
    let up = hyper::Request::builder()
        .method("POST")
        .uri("https://big.example/big/sum")
        .header("content-length", body.len())
        .body(http_body_util::Full::new(bytes::Bytes::from(body.clone())))
        .unwrap();
    let down = hyper::Request::builder()
        .uri(format!("https://big.example/big/blob/{}", 20 * MIB))
        .body(http_body_util::Full::new(bytes::Bytes::new()))
        .unwrap();

    sender.ready().await.unwrap();
    let res = sender.send_request(up).await.unwrap();
    let up_status = res.status().as_u16();
    let up_body = res.into_body().collect().await.unwrap().to_bytes();
    sender.ready().await.unwrap();
    let res = sender.send_request(down).await.unwrap();
    let down_body = res.into_body().collect().await.unwrap().to_bytes();

    assert_eq!(up_status, 200);
    assert_eq!(
        String::from_utf8_lossy(&up_body),
        format!("len={} fnv={:016x} blob=yes", body.len(), fnv(&body))
    );
    assert_eq!(down_body.len(), 20 * MIB);
    assert_eq!(fnv(&down_body), fnv(&pattern(20 * MIB)));
    blobs_freed().await;
}

type H2Sender = hyper::client::conn::http2::SendRequest<http_body_util::Full<bytes::Bytes>>;

/// An HTTP/2 connection to the `tls` listener.
async fn h2() -> H2Sender {
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(rustls_pki_types::CertificateDer::from(
            shared().cert.clone(),
        ))
        .unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    config.alpn_protocols = vec![b"h2".to_vec()];
    let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
    let tcp = tokio::net::TcpStream::connect(at("tls")).await.unwrap();
    let name = rustls_pki_types::ServerName::try_from("big.example".to_string()).unwrap();
    let stream = connector.connect(name, tcp).await.unwrap();
    let (sender, conn) = hyper::client::conn::http2::handshake(
        hyper_util::rt::TokioExecutor::new(),
        hyper_util::rt::TokioIo::new(stream),
    )
    .await
    .unwrap();
    tokio::spawn(conn);
    sender
}
