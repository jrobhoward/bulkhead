//! One request: matched to a route, its body read within the listener's
//! limits, sent as a call to the app that owns the route, and the app's
//! reply turned into the response. The node's ingress did this until
//! ROADMAP DA2; the statuses and limits are its.
//!
//! A body over 16 MiB (`protocol::IN_FRAME`), for an app that declares
//! `bulkhead:blobs`, is written as it arrives into a blob shared with the
//! app, and the request carries its id (ROADMAP BL2); the driver releases
//! it once the call ends. A reply whose body is a blob is mapped and sent
//! from the mapping.
//!
//! Failures map to statuses: no route 404, a body over the route's
//! `max_body` (or the app's `message_max_bytes`) 413, a body over 16 MiB
//! without a length 411, a body not received within the listener's
//! `body_timeout` 408, an unreadable body 400, the app not running or
//! overloaded 503 (overloaded with `Retry-After`), as is the driver out
//! of room for blobs, no reply within the route's timeout 504, refused by
//! the app's messaging rules 403, the instance exiting before replying, a
//! malformed reply or one over `max_response` 502.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use std::os::unix::fs::FileExt;

use bulkhead_native::protocol::{
    BlobAnswer, BlobError, BlobId, BlobRequest, CallError, Envelope, IN_FRAME,
};
use bulkhead_native::sender_async::AsyncSender;
use bulkhead_sdk::http::{ClientCert, Request, Response, Route, Routes};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{
    CONTENT_LENGTH, CONTENT_TYPE, HOST, HeaderName, HeaderValue, LOCATION, RETRY_AFTER,
};
use hyper::{StatusCode, Uri};
use rustls_pki_types::CertificateDer;

use crate::config::{Listener, Standby};
use crate::tls::IngressTls;

/// A response.
pub type Reply = hyper::Response<Full<Bytes>>;

/// What every worker thread shares: the route table and the counters.
#[derive(Debug, Default)]
pub struct Shared {
    /// The node's routes, from the host event `routes`.
    pub routes: RwLock<Routes>,
    /// Whether the first `routes` event has come: the driver accepts no
    /// connection before it, so none is answered "no route" for a route
    /// the node has (the node sends the table just after `init`).
    pub routed: tokio::sync::watch::Sender<bool>,
    /// What the driver has served.
    pub counters: Counters,
    /// Where traces start (ROADMAP O1).
    pub tracing: Tracing,
}

/// Where the driver starts traces (ROADMAP O1): from a client's sampled
/// `traceparent` header, if accepted, and for a share of the rest.
#[derive(Debug, Default, Clone, Copy)]
pub struct Tracing {
    /// Of every million requests without a sampled `traceparent`, how
    /// many start a trace.
    pub sample_ppm: u32,
    /// Whether a client's sampled `traceparent` continues its trace.
    pub accept_traceparent: bool,
}

/// The trace a request's call carries (ROADMAP O1): a new span of the
/// client's trace, from a sampled `traceparent` header the driver accepts;
/// else, when `roll` (a number below a million, drawn only with a share
/// above 0) falls under the sample share, a new trace; else none.
#[must_use]
pub fn start_trace(
    tracing: Tracing,
    traceparent: Option<&str>,
    roll: impl FnOnce() -> u32,
) -> Option<bulkhead_native::protocol::Trace> {
    use bulkhead_native::protocol::Trace;
    if tracing.accept_traceparent
        && let Some((client, true)) = traceparent.and_then(Trace::from_traceparent)
    {
        return Some(client.child());
    }
    (tracing.sample_ppm > 0 && roll() < tracing.sample_ppm).then(Trace::root)
}

/// What the driver has served, added to the app's metrics now and then.
#[derive(Debug, Default)]
pub struct Counters {
    /// Requests answered.
    pub requests: AtomicU64,
    /// Of those, answered with a 5xx status.
    pub server_errors: AtomicU64,
    /// Of those, matched no route.
    pub not_found: AtomicU64,
    /// Of those, redirected to the partner.
    pub redirected: AtomicU64,
    /// Of those, forwarded to the partner.
    pub forwarded: AtomicU64,
    /// Connections closed on accept, over `max_connections`.
    pub refused: AtomicU64,
}

/// A listener as a worker serves it.
#[derive(Debug)]
pub struct Listening {
    /// Its configuration.
    pub config: Listener,
    /// Its certificates, for HTTPS.
    pub tls: Option<IngressTls>,
}

impl Listening {
    /// `https` with certificates, `http` without.
    #[must_use]
    pub fn scheme(&self) -> &'static str {
        if self.tls.is_some() { "https" } else { "http" }
    }
}

/// The client certificate a handshake verified, from its peer
/// certificates (leaf first), for the app (ROADMAP DA2b).
#[must_use]
pub fn client_cert(peer: Option<&[CertificateDer<'_>]>) -> Option<Arc<ClientCert>> {
    let leaf = peer?.first()?;
    let digest = ring::digest::digest(&ring::digest::SHA256, leaf.as_ref());
    let sha256 = digest
        .as_ref()
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
    Some(Arc::new(ClientCert {
        sha256,
        der: leaf.to_vec(),
    }))
}

/// Answer `req`, counting it; `client` is the connection's verified client
/// certificate, if any.
pub async fn serve(
    req: hyper::Request<Incoming>,
    listening: &Listening,
    shared: &Shared,
    sender: &AsyncSender,
    client: Option<&ClientCert>,
) -> Reply {
    let reply = handle(req, listening, shared, sender, client).await;
    let c = &shared.counters;
    c.requests.fetch_add(1, Ordering::Relaxed);
    let code = reply.status();
    if code.is_server_error() {
        c.server_errors.fetch_add(1, Ordering::Relaxed);
    }
    if code == StatusCode::NOT_FOUND {
        c.not_found.fetch_add(1, Ordering::Relaxed);
    }
    if code == StatusCode::TEMPORARY_REDIRECT {
        c.redirected.fetch_add(1, Ordering::Relaxed);
    }
    reply
}

async fn handle(
    req: hyper::Request<Incoming>,
    listening: &Listening,
    shared: &Shared,
    sender: &AsyncSender,
    client: Option<&ClientCert>,
) -> Reply {
    let host = host_of(req.headers().get(HOST), req.uri());
    let path = req.uri().path().to_string();
    let picked = shared
        .routes
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .pick(host.as_deref(), &path)
        .cloned();
    let Some(route) = picked else {
        return status(StatusCode::NOT_FOUND, "no route");
    };
    let declared = req
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > route.max_body) {
        return status(StatusCode::PAYLOAD_TOO_LARGE, "body too large");
    }
    let (parts, body) = req.into_parts();
    let (body, body_blob) = match read_body(body, &route, declared, listening, sender).await {
        Ok(Body::Bytes(b)) => (b, None),
        Ok(Body::Blob(id)) => (Vec::new(), Some(id)),
        Err(reply) => return *reply,
    };
    let key = route
        .hash_header
        .as_deref()
        .and_then(|h| parts.headers.get(h))
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    let request = Request {
        scheme: listening.scheme().to_string(),
        method: parts.method.as_str().to_string(),
        path,
        query: parts.uri.query().map(str::to_string),
        headers: parts
            .headers
            .iter()
            .map(|(k, v)| {
                (
                    k.as_str().to_string(),
                    String::from_utf8_lossy(v.as_bytes()).into_owned(),
                )
            })
            .collect(),
        body,
        body_blob: body_blob.map(|id| bulkhead_sdk::blob::BlobId(id.0)),
        key,
        client_cert: client.cloned(),
    };
    let timeout_ms = u32::try_from(route.timeout_ms).unwrap_or(u32::MAX);
    let mut msg: Envelope = request.to_envelope().into();
    let traceparent = parts
        .headers
        .get("traceparent")
        .and_then(|v| v.to_str().ok());
    msg.trace = start_trace(shared.tracing, traceparent, roll).map(Box::new);
    // Kept for the partner only where a listener forwards, and not with a
    // blob, which is this node's (ROADMAP BL3).
    let forwards = matches!(listening.config.standby, Standby::Forward) && body_blob.is_none();
    let again = forwards.then(|| msg.clone());
    let mut result = sender.call_app(route.app.as_str(), msg, timeout_ms).await;
    if matches!(result, Err(CallError::Noproc)) {
        // Not running here: where it runs now, asked of the node at once,
        // as the node's ingress asked (ROADMAP DA2).
        match (&listening.config.standby, again) {
            (Standby::Redirect { partner_url }, _) => {
                if sender.elsewhere(route.app.as_str()).await.is_some() {
                    return redirect(partner_url, &parts.uri);
                }
            }
            (Standby::Forward, Some(msg)) => {
                result = sender
                    .call_app_partner(route.app.as_str(), msg, timeout_ms)
                    .await;
                if !matches!(result, Err(CallError::Noproc)) {
                    shared.counters.forwarded.fetch_add(1, Ordering::Relaxed);
                }
            }
            _ => {}
        }
    }
    if let Some(id) = body_blob {
        // The app holds its own share until it releases it, or the blob's
        // time runs out.
        let _ = sender.blob(BlobRequest::Release { id }).await;
    }
    let max_response = listening.config.max_response;
    match from_call(result, max_response) {
        Ok(reply) => reply,
        Err(blob) => {
            let (r, id) = *blob;
            match blob_body(id, max_response, sender).await {
                Ok(body) => response(r, body),
                Err(reply) => *reply,
            }
        }
    }
}

/// A number below a million, for the sample share: from a trace id's
/// randomness, so the driver needs no other source.
fn roll() -> u32 {
    let t = bulkhead_native::protocol::Trace::root();
    u32::from_le_bytes([t.span_id[0], t.span_id[1], t.span_id[2], t.span_id[3]]) % 1_000_000
}

/// A request's body: in the call, or a blob shared with the app.
#[derive(Debug)]
enum Body {
    Bytes(Vec<u8>),
    Blob(BlobId),
}

/// The body, whole, within the route's `max_body` and the listener's body
/// timeout; a request with no body arms no timer. Up to 16 MiB it is read
/// into one buffer, made for the `declared` length (already checked
/// against `max_body`) when there is one, so a large body is copied once
/// (ROADMAP PF1); a declared length over 16 MiB is written into a blob
/// for an app that takes one (ROADMAP BL2), and a longer body without a
/// length is answered 411.
async fn read_body(
    body: Incoming,
    route: &Route,
    declared: Option<u64>,
    listening: &Listening,
    sender: &AsyncSender,
) -> Result<Body, Box<Reply>> {
    if hyper::body::Body::is_end_stream(&body) {
        return Ok(Body::Bytes(Vec::new()));
    }
    if let Some(n) = declared.filter(|n| *n > IN_FRAME) {
        if !route.blobs {
            return Err(Box::new(status(
                StatusCode::PAYLOAD_TOO_LARGE,
                "body too large",
            )));
        }
        return read_blob(body, n, route, listening, sender).await;
    }
    // Over 16 MiB with no length: a blob is made at its size, so ask for
    // one.
    let unsized_past_frame = route.max_body > IN_FRAME;
    let limit = usize::try_from(route.max_body.min(IN_FRAME)).unwrap_or(usize::MAX);
    let read = async {
        let size = declared.map_or(0, |n| usize::try_from(n).unwrap_or(0).min(limit));
        let mut out = Vec::with_capacity(size);
        let mut body = Limited::new(body, limit);
        while let Some(frame) = body.frame().await {
            if let Ok(data) = frame?.into_data() {
                out.extend_from_slice(&data);
            }
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(out)
    };
    match tokio::time::timeout(listening.config.body_timeout(), read).await {
        Err(_) => Err(Box::new(late())),
        Ok(Ok(b)) => Ok(Body::Bytes(b)),
        Ok(Err(e))
            if e.downcast_ref::<http_body_util::LengthLimitError>()
                .is_some() =>
        {
            Err(Box::new(if unsized_past_frame {
                status(
                    StatusCode::LENGTH_REQUIRED,
                    "a body over 16 MiB needs a content-length",
                )
            } else {
                status(StatusCode::PAYLOAD_TOO_LARGE, "body too large")
            }))
        }
        Ok(Err(_)) => Err(Box::new(status(StatusCode::BAD_REQUEST, "unreadable body"))),
    }
}

fn late() -> Reply {
    status(StatusCode::REQUEST_TIMEOUT, "body not received in time")
}

/// A body of `len` bytes (over 16 MiB) written as it arrives into a new
/// blob, then sealed, to live as long as the route's timeout allows (and a
/// second more), and shared with the route's app (ROADMAP BL2). Released,
/// so freed, when it cannot be filled.
async fn read_blob(
    body: Incoming,
    len: u64,
    route: &Route,
    listening: &Listening,
    sender: &AsyncSender,
) -> Result<Body, Box<Reply>> {
    let (id, file) = match sender.blob(BlobRequest::Create { size: len }).await {
        Ok(BlobAnswer::Created { id, fd }) => match bulkhead_native::app::take_fd(fd) {
            Ok(fd) => (id, std::fs::File::from(fd)),
            Err(e) => {
                bulkhead_sdk::error!("a request's blob: {e}");
                return Err(Box::new(no_blob(&BlobError::Other(e.to_string()))));
            }
        },
        Ok(other) => {
            bulkhead_sdk::error!("a request's blob: answered {other:?}");
            return Err(Box::new(no_blob(&BlobError::Other(String::new()))));
        }
        Err(e) => return Err(Box::new(no_blob(&e))),
    };
    let limit = usize::try_from(len).unwrap_or(usize::MAX);
    let fill = async {
        let mut at = 0u64;
        let mut body = Limited::new(body, limit);
        while let Some(frame) = body.frame().await {
            if let Ok(data) = frame?.into_data() {
                file.write_all_at(&data, at)?;
                at += data.len() as u64;
            }
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(at)
    };
    let filled = match tokio::time::timeout(listening.config.body_timeout(), fill).await {
        Err(_) => Err(late()),
        Ok(Ok(n)) if n == len => Ok(()),
        Ok(Ok(_)) => Err(status(
            StatusCode::BAD_REQUEST,
            "body shorter than its length",
        )),
        Ok(Err(e))
            if e.downcast_ref::<http_body_util::LengthLimitError>()
                .is_some() =>
        {
            Err(status(StatusCode::PAYLOAD_TOO_LARGE, "body too large"))
        }
        Ok(Err(_)) => Err(status(StatusCode::BAD_REQUEST, "unreadable body")),
    };
    drop(file);
    let shared = match filled {
        Ok(()) => share_blob(id, route, sender).await,
        Err(reply) => Err(Box::new(reply)),
    };
    match shared {
        Ok(()) => Ok(Body::Blob(id)),
        Err(reply) => {
            let _ = sender.blob(BlobRequest::Release { id }).await;
            Err(reply)
        }
    }
}

/// Seal blob `id` for the route's time and share it with the route's app.
async fn share_blob(id: BlobId, route: &Route, sender: &AsyncSender) -> Result<(), Box<Reply>> {
    let ttl_ms = route.timeout_ms.saturating_add(1_000);
    let sealed = sender.blob(BlobRequest::Seal { id, ttl_ms }).await;
    let shared = match sealed {
        Ok(_) => {
            sender
                .blob(BlobRequest::Share {
                    id,
                    app: route.app.clone(),
                })
                .await
        }
        Err(e) => Err(e),
    };
    shared.map(|_| ()).map_err(|e| Box::new(no_blob(&e)))
}

/// The status for a blob the driver could not make or share: 413 over
/// the node's largest blob, 503 with `Retry-After` when the driver's
/// blobs are full, else 503.
fn no_blob(e: &BlobError) -> Reply {
    match e {
        BlobError::TooLarge => status(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
        BlobError::OverQuota => {
            let mut r = status(StatusCode::SERVICE_UNAVAILABLE, "overloaded");
            r.headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("1"));
            r
        }
        other => {
            bulkhead_sdk::warn!("a request's blob: {other:?}");
            status(StatusCode::SERVICE_UNAVAILABLE, "no room for the body")
        }
    }
}

/// The request's host, lowercase and without its port: the `Host` header,
/// or the request target's authority.
fn host_of(header: Option<&HeaderValue>, uri: &Uri) -> Option<String> {
    header
        .and_then(|h| h.to_str().ok())
        .or_else(|| uri.host())
        .map(|h| h.split(':').next().unwrap_or(h).to_ascii_lowercase())
}

/// A plain-text response.
fn status(code: StatusCode, text: &str) -> Reply {
    let mut r = hyper::Response::new(Full::new(Bytes::from(format!("{text}\n"))));
    *r.status_mut() = code;
    r.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
    r
}

/// `307` to `uri`'s path and query under `base`; 503 if that is not a
/// valid header value.
fn redirect(base: &str, uri: &Uri) -> Reply {
    let rest = uri.path_and_query().map_or("/", |pq| pq.as_str());
    let to = format!("{base}{rest}");
    let Ok(location) = HeaderValue::from_str(&to) else {
        return status(StatusCode::SERVICE_UNAVAILABLE, "app not running");
    };
    let mut r = status(
        StatusCode::TEMPORARY_REDIRECT,
        &format!("runs on the partner node: {to}"),
    );
    r.headers_mut().insert(LOCATION, location);
    r
}

/// The response a call's result becomes; for a response whose body is a
/// blob (ROADMAP BL2), the response and the blob, to read with
/// [`blob_body`].
fn from_call(
    result: Result<Envelope, CallError>,
    max_response: u64,
) -> Result<Reply, Box<(Response, BlobId)>> {
    Ok(match result {
        Ok(reply) if u64::try_from(reply.body.len()).unwrap_or(u64::MAX) > max_response => {
            status(StatusCode::BAD_GATEWAY, "reply too large")
        }
        Ok(reply) => match Response::from_reply_owned(reply.into()) {
            Some(mut r) => match r.body_blob.take() {
                None => {
                    let body = Bytes::from(std::mem::take(&mut r.body));
                    response(r, body)
                }
                Some(id) => return Err(Box::new((r, BlobId(id.0)))),
            },
            None => status(StatusCode::BAD_GATEWAY, "malformed response from the app"),
        },
        Err(CallError::Overloaded) => {
            let mut r = status(StatusCode::SERVICE_UNAVAILABLE, "overloaded");
            r.headers_mut()
                .insert(RETRY_AFTER, HeaderValue::from_static("1"));
            r
        }
        Err(CallError::Noproc | CallError::Noconnection) => {
            status(StatusCode::SERVICE_UNAVAILABLE, "app not running")
        }
        Err(CallError::Timeout) => status(StatusCode::GATEWAY_TIMEOUT, "no reply in time"),
        Err(CallError::TooLarge) => status(StatusCode::PAYLOAD_TOO_LARGE, "body too large"),
        Err(CallError::AccessDenied) => status(StatusCode::FORBIDDEN, "refused"),
        Err(CallError::Exited(_)) => status(StatusCode::BAD_GATEWAY, "the app failed"),
    })
}

/// A blob's bytes, mapped (ROADMAP BL2): the app's response body, which
/// it shared with this driver. Its share is released at once: the mapping
/// reads on after the node frees the blob. 502 for a blob over
/// `max_response` or one the driver cannot open.
async fn blob_body(
    id: BlobId,
    max_response: u64,
    sender: &AsyncSender,
) -> Result<Bytes, Box<Reply>> {
    let opened = sender.blob(BlobRequest::Open { id }).await;
    let _ = sender.blob(BlobRequest::Release { id }).await;
    let bad = |why: &str| Box::new(status(StatusCode::BAD_GATEWAY, why));
    let (size, fd) = match opened {
        Ok(BlobAnswer::Opened { size, fd }) => (size, fd),
        Ok(_) | Err(_) => return Err(bad("the app's response body is not readable")),
    };
    let fd = bulkhead_native::app::take_fd(fd)
        .map_err(|_| bad("the app's response body is not readable"))?;
    if size > max_response {
        return Err(bad("reply too large"));
    }
    let mapped = bulkhead_native::channel::Mapped::open(&fd)
        .map_err(|_| bad("the app's response body is not readable"))?;
    Ok(Bytes::from_owner(MappedBody(mapped)))
}

/// A blob's mapping as a response body.
struct MappedBody(bulkhead_native::channel::Mapped);

impl AsRef<[u8]> for MappedBody {
    fn as_ref(&self) -> &[u8] {
        self.0.bytes()
    }
}

/// An app's response with `body` as hyper's; 502 for a status or header
/// HTTP does not allow.
fn response(r: Response, body: Bytes) -> Reply {
    let Ok(code) = StatusCode::from_u16(r.status) else {
        return status(StatusCode::BAD_GATEWAY, "malformed response from the app");
    };
    let mut out = hyper::Response::new(Full::new(body));
    *out.status_mut() = code;
    for (name, value) in &r.headers {
        let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) else {
            return status(StatusCode::BAD_GATEWAY, "malformed response from the app");
        };
        out.headers_mut().append(name, value);
    }
    out
}

/// The status the driver answers for an app's reply `body` in the
/// response format (`bulkhead_sdk::http::RESPONSE_SCHEMA`): the app's,
/// or 502. For the fuzz target `http_reply`.
#[cfg(fuzzing)]
#[doc(hidden)]
#[must_use]
pub fn fuzz_reply(body: &[u8]) -> u16 {
    let msg = bulkhead_sdk::Envelope {
        content_type: "application/cbor".into(),
        schema: Some(bulkhead_sdk::http::RESPONSE_SCHEMA.into()),
        body: body.to_vec(),
        trace: None,
    };
    Response::from_reply(&msg)
        .map_or(StatusCode::BAD_GATEWAY, |r| {
            let body = Bytes::from(r.body.clone());
            response(r, body).status()
        })
        .as_u16()
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod serve_tests;
