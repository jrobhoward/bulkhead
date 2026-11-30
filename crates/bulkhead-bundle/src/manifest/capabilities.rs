//! The `capabilities` section: what an app asks of the node, keyed by
//! [`Capability::key`]. An app reaches only what it declares here and the
//! operator grants; extensions are declared under
//! `capabilities.extensions`, keyed by their package
//! (`"example:greeting"`).

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::manifest::bytesize::ByteSize;
use crate::manifest::sections::LogLevel;
use crate::manifest::validate::Validator;

/// A host service an app must declare before using it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "&'static str", try_from = "String")]
#[non_exhaustive]
pub enum Capability {
    /// `bulkhead:logging`.
    Logging,
    /// `bulkhead:config`.
    Config,
    /// `bulkhead:secrets`.
    Secrets,
    /// `bulkhead:keyvalue`: term storage.
    KeyValue,
    /// `bulkhead:files`: preopened volumes.
    Filesystem,
    /// `bulkhead:http-egress`.
    HttpOutgoing,
    /// `bulkhead:http-routes`.
    HttpIncoming,
    /// `bulkhead:sockets`.
    Sockets,
    /// `bulkhead:sql`.
    Sql,
    /// `bulkhead:metrics`.
    Metrics,
    /// `bulkhead:groups`: local process groups and publish.
    Groups,
    /// `bulkhead:blobs`: data passed between apps as sealed memory
    /// (ROADMAP BL1).
    Blobs,
    /// `bulkhead:unconfined`: run without the runner's fences (ROADMAP
    /// AP4). Declared by the manifest's `unconfined` section, not under
    /// `capabilities`, and granted only by policy's `[apps.<name>]`.
    Unconfined,
    /// `bulkhead:own-sockets`: open its own sockets, held by the kernel
    /// to its `bulkhead:sockets` rules (ROADMAP AP2). Declared by `own =
    /// true` in that capability, and granted only by policy's
    /// `[apps.<name>]`.
    OwnSockets,
}

impl Capability {
    /// Every capability declared under the manifest's `capabilities`
    /// (all but [`Capability::Unconfined`] and
    /// [`Capability::OwnSockets`]).
    pub const ALL: &'static [Self] = &[
        Self::Logging,
        Self::Config,
        Self::Secrets,
        Self::KeyValue,
        Self::Filesystem,
        Self::HttpOutgoing,
        Self::HttpIncoming,
        Self::Sockets,
        Self::Sql,
        Self::Metrics,
        Self::Groups,
        Self::Blobs,
    ];

    /// The key used under `capabilities` in the manifest and in operator
    /// policy.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Logging => "bulkhead:logging",
            Self::Config => "bulkhead:config",
            Self::Secrets => "bulkhead:secrets",
            Self::KeyValue => "bulkhead:keyvalue",
            Self::Filesystem => "bulkhead:files",
            Self::HttpOutgoing => "bulkhead:http-egress",
            Self::HttpIncoming => "bulkhead:http-routes",
            Self::Sockets => "bulkhead:sockets",
            Self::Sql => "bulkhead:sql",
            Self::Metrics => "bulkhead:metrics",
            Self::Groups => "bulkhead:groups",
            Self::Blobs => "bulkhead:blobs",
            Self::Unconfined => "bulkhead:unconfined",
            Self::OwnSockets => "bulkhead:own-sockets",
        }
    }

    /// The capability with this key.
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .chain([Self::Unconfined, Self::OwnSockets])
            .find(|c| c.key() == key)
    }
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.key())
    }
}

impl From<Capability> for &'static str {
    fn from(c: Capability) -> Self {
        c.key()
    }
}

impl TryFrom<String> for Capability {
    type Error = String;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        Self::from_key(&key).ok_or_else(|| format!("unknown capability '{key}'"))
    }
}

/// A package name split into parts: `example:greeting/greet@0.1.0` →
/// package `example:greeting`, interface `greet`, version `0.1.0`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterfaceName<'a> {
    /// `namespace:package`.
    pub package: &'a str,
    /// Interface within the package, if named.
    pub interface: Option<&'a str>,
    /// Package version, if given.
    pub version: Option<&'a str>,
}

impl<'a> InterfaceName<'a> {
    /// Split a name. `None` if it is not `namespace:package`, with an
    /// optional interface and version.
    #[must_use]
    pub fn parse(name: &'a str) -> Option<Self> {
        let (path, version) = match name.split_once('@') {
            Some((path, version)) => (path, Some(version)),
            None => (name, None),
        };
        let (package, interface) = match path.split_once('/') {
            Some((package, interface)) => (package, Some(interface)),
            None => (path, None),
        };
        let (namespace, pkg) = package.split_once(':')?;
        (!namespace.is_empty() && !pkg.is_empty()).then_some(Self {
            package,
            interface,
            version,
        })
    }
}

/// Namespaces only built-in capabilities use.
pub const RESERVED_NAMESPACES: &[&str] = &["bulkhead"];

/// Whether `key` names an extension package: `namespace:package`, outside
/// [`RESERVED_NAMESPACES`], with no interface or version.
#[must_use]
pub fn is_extension_key(key: &str) -> bool {
    InterfaceName::parse(key).is_some_and(|n| {
        n.interface.is_none()
            && n.version.is_none()
            && n.package
                .split_once(':')
                .is_some_and(|(ns, _)| !RESERVED_NAMESPACES.contains(&ns))
    })
}

/// The `capabilities` section: each host interface the app requests, with
/// the scope that narrows it. Keys are [`Capability::key`] values.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    /// `bulkhead:logging`.
    #[serde(
        rename = "bulkhead:logging",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub logging: Option<LoggingScope>,
    /// `bulkhead:config`.
    #[serde(
        rename = "bulkhead:config",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub config: Option<ConfigScope>,
    /// `bulkhead:secrets`.
    #[serde(
        rename = "bulkhead:secrets",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub secrets: Option<SecretsScope>,
    /// `bulkhead:keyvalue`.
    #[serde(
        rename = "bulkhead:keyvalue",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub keyvalue: Option<KeyValueScope>,
    /// `bulkhead:files`.
    #[serde(
        rename = "bulkhead:files",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub filesystem: Option<FilesystemScope>,
    /// `bulkhead:http-egress`.
    #[serde(
        rename = "bulkhead:http-egress",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub http_outgoing: Option<HttpOutgoingScope>,
    /// `bulkhead:http-routes`.
    #[serde(
        rename = "bulkhead:http-routes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub http_incoming: Option<HttpIncomingScope>,
    /// `bulkhead:sockets`.
    #[serde(
        rename = "bulkhead:sockets",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub sockets: Option<SocketsScope>,
    /// `bulkhead:sql`.
    #[serde(
        rename = "bulkhead:sql",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub sql: Option<SqlScope>,
    /// `bulkhead:metrics`.
    #[serde(
        rename = "bulkhead:metrics",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub metrics: Option<MetricsScope>,
    /// `bulkhead:groups`.
    #[serde(
        rename = "bulkhead:groups",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub groups: Option<GroupsScope>,
    /// `bulkhead:blobs`.
    #[serde(
        rename = "bulkhead:blobs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub blobs: Option<BlobsScope>,
    /// Extension packages the app uses, by package name
    /// (`"example:greeting"`), each with the scope its host service reads.
    /// Served only by nodes built with that service (`bulkhead-host`'s
    /// `Extension`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, serde_json::Value>,
}

impl Capabilities {
    /// The capabilities this section declares.
    #[must_use]
    pub fn declared(&self) -> Vec<Capability> {
        Capability::ALL
            .iter()
            .copied()
            .filter(|c| self.is_declared(*c))
            .collect()
    }

    /// Whether `capability` is declared.
    #[must_use]
    pub fn is_declared(&self, capability: Capability) -> bool {
        match capability {
            Capability::Logging => self.logging.is_some(),
            Capability::Config => self.config.is_some(),
            Capability::Secrets => self.secrets.is_some(),
            Capability::KeyValue => self.keyvalue.is_some(),
            Capability::Filesystem => self.filesystem.is_some(),
            Capability::HttpOutgoing => self.http_outgoing.is_some(),
            Capability::HttpIncoming => self.http_incoming.is_some(),
            Capability::Sockets => self.sockets.is_some(),
            Capability::Sql => self.sql.is_some(),
            Capability::Metrics => self.metrics.is_some(),
            Capability::Groups => self.groups.is_some(),
            Capability::Blobs => self.blobs.is_some(),
            Capability::Unconfined | Capability::OwnSockets => false,
        }
    }

    pub(crate) fn validate(&self, v: &mut Validator) {
        if let Some(s) = &self.logging {
            v.at(Capability::Logging.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.config {
            v.at(Capability::Config.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.secrets {
            v.at(Capability::Secrets.key(), |v| {
                v.unique_names("secrets", s.secrets.iter().map(String::as_str));
            });
        }
        if let Some(s) = &self.keyvalue {
            v.at(Capability::KeyValue.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.filesystem {
            v.at(Capability::Filesystem.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.http_outgoing {
            v.at(Capability::HttpOutgoing.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.http_incoming {
            v.at(Capability::HttpIncoming.key(), |v| s.validate(v));
            // A body over a message's 16 MiB passes as a blob (ROADMAP BL2).
            if s.max_body.is_some_and(|b| b.bytes() > IN_FRAME) && self.blobs.is_none() {
                v.error_at(
                    format!("{}.max_body", Capability::HttpIncoming.key()),
                    "over 16 MiB needs bulkhead:blobs: a larger body passes as a blob",
                );
            }
        }
        if let Some(s) = &self.sockets {
            v.at(Capability::Sockets.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.sql {
            v.at(Capability::Sql.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.blobs {
            v.at(Capability::Blobs.key(), |v| s.validate(v));
        }
        if let Some(s) = &self.metrics {
            let valid = s
                .prefix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && s.prefix
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                v.error_at(
                    format!("{}.prefix", Capability::Metrics.key()),
                    "must be a metric name prefix (letters, digits, '_'; not starting with a digit)",
                );
            }
            if s.max_series == Some(0) {
                v.error_at(
                    format!("{}.max_series", Capability::Metrics.key()),
                    "must be greater than zero",
                );
            }
        }
        if let Some(s) = &self.groups {
            v.at(Capability::Groups.key(), |v| {
                v.unique_names("join", s.join.iter().map(String::as_str));
                v.unique_names("publish", s.publish.iter().map(String::as_str));
            });
        }
        for (key, scope) in &self.extensions {
            if !is_extension_key(key) {
                v.error_at(
                    format!("extensions.{key}"),
                    "must be a package name (`namespace:package`) outside the bulkhead namespace",
                );
            }
            if !scope.is_object() {
                v.error_at(format!("extensions.{key}"), "must be a table");
            }
        }
    }
}

/// Scope of `bulkhead:logging`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LoggingScope {
    /// Records above this level are dropped.
    pub max_level: LogLevel,
    /// Most records per second; the excess is dropped and counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_sec: Option<u32>,
}

impl LoggingScope {
    fn validate(&self, v: &mut Validator) {
        if self.rate_limit_per_sec == Some(0) {
            v.error_at("rate_limit_per_sec", "must be greater than zero");
        }
    }
}

/// Scope of `bulkhead:config`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfigScope {
    /// Node-level keys the app may read, by prefix. The app's own keys
    /// (`config.defaults`) are always readable.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub key_prefixes: Vec<String>,
}

impl ConfigScope {
    fn validate(&self, v: &mut Validator) {
        for (i, prefix) in self.key_prefixes.iter().enumerate() {
            if prefix.is_empty() {
                v.error_at(format!("key_prefixes[{i}]"), "must not be empty");
            }
        }
    }
}

/// Scope of `bulkhead:secrets`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecretsScope {
    /// Names of the secrets the app may resolve.
    pub secrets: Vec<String>,
}

/// Scope of `bulkhead:keyvalue`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeyValueScope {
    /// Buckets the app may open, by name. The host namespaces them per app.
    pub buckets: BTreeMap<String, Bucket>,
    /// Shared buckets the app uses, by name, read-only or read-write. The
    /// node's configuration defines each one (`[buckets.<name>]`) and
    /// operator policy grants each one; apps that use the same name see the
    /// same data.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shared: BTreeMap<String, AccessMode>,
}

impl KeyValueScope {
    fn validate(&self, v: &mut Validator) {
        for (name, bucket) in &self.buckets {
            v.at("buckets", |v| {
                v.name(name.clone(), name);
                if bucket.quota.is_some_and(|q| q.bytes() == 0) {
                    v.error_at(format!("{name}.quota"), "must be greater than zero");
                }
                if bucket.read_concurrency && bucket.durability != Durability::Memory {
                    v.error_at(
                        format!("{name}.read_concurrency"),
                        "is for memory buckets (disk buckets already read concurrently)",
                    );
                }
            });
        }
        for name in self.shared.keys() {
            v.at("shared", |v| {
                v.name(name.clone(), name);
                if self.buckets.contains_key(name) {
                    v.error_at(
                        name.clone(),
                        "is also an app bucket; a bucket name opens one or the other",
                    );
                }
            });
        }
    }
}

/// One term-storage bucket.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bucket {
    /// Where the data lives.
    pub durability: Durability,
    /// Most bytes the bucket may hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota: Option<ByteSize>,
    /// Reads take no lock, so many instances read the bucket at once, as
    /// ETS's `read_concurrency`; single reads and writes cost more, and a
    /// scan's entries are each as of their own revision. Memory buckets
    /// only.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub read_concurrency: bool,
}

/// Where a bucket's data lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Durability {
    /// In host memory; survives instance crashes, not node restarts.
    #[default]
    Memory,
    /// On the node's disk; survives node restarts.
    Disk,
    /// Replicated across the HA pair, as a node's `cluster` shared buckets
    /// are: on a node that replicates (`[failover] replication`).
    Replicated,
}

/// Scope of `bulkhead:files`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FilesystemScope {
    /// Directories visible to the guest, keyed by guest path (`/data`).
    pub preopens: BTreeMap<String, Preopen>,
}

impl FilesystemScope {
    fn validate(&self, v: &mut Validator) {
        for (path, preopen) in &self.preopens {
            v.at("preopens", |v| {
                v.at(path.clone(), |v| {
                    if !is_valid_guest_path(path) {
                        v.error(
                            "guest path must be absolute and normalized \
                             (no '.', '..' or empty segments, no trailing '/')",
                        );
                    }
                    v.name("volume", &preopen.volume);
                    if preopen.quota.is_some_and(|q| q.bytes() == 0) {
                        v.error_at("quota", "must be greater than zero");
                    }
                });
            });
        }
    }
}

/// Whether `path` is an absolute, normalized guest path other than `/`.
fn is_valid_guest_path(path: &str) -> bool {
    path.strip_prefix('/').is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .split('/')
                .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
    })
}

/// One preopened directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preopen {
    /// Host volume backing the directory, from node configuration.
    pub volume: String,
    /// Read-only or read-write.
    #[serde(default)]
    pub mode: AccessMode,
    /// The volume's quota, for a ZFS volume (ROADMAP ZV1): a volume not
    /// among node config's `[volumes]` directories, on a node with
    /// `[volumes.zfs]`, is the app's own dataset with this quota, which it
    /// requires. Refused at deploy on a directory volume, whose quota is
    /// the operator's to set on the filesystem.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<ByteSize>,
}

/// File access mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessMode {
    /// Read-only.
    #[default]
    Ro,
    /// Read-write.
    Rw,
}

/// Scope of `bulkhead:http-egress`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpOutgoingScope {
    /// Origins or host patterns the app may reach (`https://payments.internal`,
    /// `*.internal`).
    pub allow: Vec<String>,
    /// HTTP methods allowed. Empty means any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub methods: Vec<String>,
    /// Most requests in flight at once.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u32>,
}

impl HttpOutgoingScope {
    fn validate(&self, v: &mut Validator) {
        for (i, entry) in self.allow.iter().enumerate() {
            if entry.trim().is_empty() {
                v.error_at(format!("allow[{i}]"), "must not be empty");
            }
        }
        for (i, method) in self.methods.iter().enumerate() {
            if method.is_empty() || !method.chars().all(|c| c.is_ascii_uppercase()) {
                v.error_at(
                    format!("methods[{i}]"),
                    format!("'{method}' is not an uppercase HTTP method"),
                );
            }
        }
        if self.max_concurrent == Some(0) {
            v.error_at("max_concurrent", "must be greater than zero");
        }
    }
}

/// The largest HTTP body that travels in a message, as
/// `bulkhead_native::protocol::IN_FRAME`: a larger one passes as a blob
/// (ROADMAP BL2).
pub const IN_FRAME: u64 = 16 << 20;

/// Scope of `bulkhead:http-routes`: the routes the node's HTTP
/// ingress sends to the app, each request as a call.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HttpIncomingScope {
    /// Requests routed to the app.
    pub routes: Vec<Route>,
    /// Largest request body accepted (default 1 MiB). Up to 16 MiB it
    /// travels in the call, within `limits.message_max_bytes`; over it,
    /// which needs `bulkhead:blobs`, as a blob (ROADMAP BL2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_body: Option<ByteSize>,
    /// Time a request may wait for the app's reply before the client gets
    /// 504 (default 30000).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl HttpIncomingScope {
    fn validate(&self, v: &mut Validator) {
        for (i, route) in self.routes.iter().enumerate() {
            if !route.path_prefix.starts_with('/') {
                v.error_at(format!("routes[{i}].path_prefix"), "must start with '/'");
            }
            if let Some(h) = &route.hash_header
                && (h.is_empty()
                    || !h
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
            {
                v.error_at(
                    format!("routes[{i}].hash_header"),
                    "must be a header name (letters, digits, '-' and '_')",
                );
            }
        }
        if self.routes.is_empty() {
            v.error_at("routes", "must list at least one route");
        }
        if self.max_body.is_some_and(|b| b.bytes() == 0) {
            v.error_at("max_body", "must be greater than zero");
        }
        if self.timeout_ms == Some(0) {
            v.error_at("timeout_ms", "must be greater than zero");
        }
    }
}

/// One HTTP route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    /// Host to match. Unset matches any host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Path prefix to match (`/orders`), on segment boundaries: `/orders`
    /// matches `/orders` and `/orders/7`, not `/ordersx`.
    pub path_prefix: String,
    /// A request header whose value becomes the request's `key` field, for
    /// a pool routed with `hash:key` (a tenant or customer id). Unset sends
    /// requests round-robin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_header: Option<String>,
}

/// Scope of `bulkhead:blobs` (ROADMAP BL1): how much the app's live
/// blobs may hold at once, inside node config's `[blobs] max_bytes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BlobsScope {
    /// Bytes of the app's blobs not yet freed, every instance together.
    pub max_bytes: ByteSize,
}

/// [`BlobsScope::max_bytes`] when a manifest does not set it: 64 MiB.
pub const DEFAULT_BLOBS_MAX_BYTES: u64 = 64 << 20;

impl Default for BlobsScope {
    fn default() -> Self {
        Self {
            max_bytes: ByteSize(DEFAULT_BLOBS_MAX_BYTES),
        }
    }
}

impl BlobsScope {
    fn validate(&self, v: &mut Validator) {
        if self.max_bytes.bytes() == 0 {
            v.error_at("max_bytes", "must be greater than zero");
        }
    }
}

/// Scope of `bulkhead:sockets`. Bind and connect have separate rules: Rust's
/// standard library binds `0.0.0.0:0` before every connect, so one
/// destination-only rule would refuse every connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SocketsScope {
    /// Addresses the app may bind.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bind: Vec<SocketRule>,
    /// Addresses the app may connect to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connect: Vec<SocketRule>,
    /// Whether the app may listen on bound TCP sockets.
    pub listen: bool,
    /// Most sockets the app's instances hold open at once, TCP and UDP,
    /// listening and accepted ones included.
    pub max_sockets: u32,
    /// Whether the app opens its own sockets inside these rules, held to
    /// them by the kernel, rather than asking the node for each (ROADMAP
    /// AP2): declares `bulkhead:own-sockets`. `max_sockets` does not
    /// count them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
}

/// [`SocketsScope::max_sockets`] when a manifest does not set it.
pub const DEFAULT_MAX_SOCKETS: u32 = 16;

impl Default for SocketsScope {
    fn default() -> Self {
        Self {
            bind: Vec::new(),
            connect: Vec::new(),
            listen: false,
            max_sockets: DEFAULT_MAX_SOCKETS,
            own: false,
        }
    }
}

impl SocketsScope {
    fn validate(&self, v: &mut Validator) {
        for (list, rules) in [("bind", &self.bind), ("connect", &self.connect)] {
            for (i, rule) in rules.iter().enumerate() {
                if parse_cidr(&rule.cidr).is_none() {
                    v.error_at(
                        format!("{list}[{i}].cidr"),
                        format!("'{}' is not a CIDR block such as 10.0.0.0/8", rule.cidr),
                    );
                }
            }
        }
        if self.max_sockets == 0 {
            v.error_at("max_sockets", "must be greater than zero");
        }
        if self.own && self.bind.is_empty() && self.connect.is_empty() {
            v.error_at("own", "own sockets need a connect or bind rule");
        }
    }
}

/// An address block and port range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SocketRule {
    /// Address block (`10.0.0.0/8`, `::1/128`).
    pub cidr: String,
    /// Ports. Unset means any port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ports: Option<PortRange>,
}

/// Parse `addr/prefix`, checking the prefix fits the address family.
#[must_use]
pub fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (addr, prefix) = s.split_once('/')?;
    let addr: IpAddr = addr.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    let max = if addr.is_ipv4() { 32 } else { 128 };
    (prefix <= max).then_some((addr, prefix))
}

/// Whether `ip` is inside the network `net` (as [`parse_cidr`] returns it).
/// An IPv4 network never contains an IPv6 address, nor the reverse.
#[must_use]
pub fn cidr_contains(net: (IpAddr, u8), ip: IpAddr) -> bool {
    let (base, prefix) = net;
    match (base, ip) {
        (IpAddr::V4(b), IpAddr::V4(a)) => {
            let mask = u32::MAX
                .checked_shl(32 - u32::from(prefix.min(32)))
                .unwrap_or(0);
            u32::from(b) & mask == u32::from(a) & mask
        }
        (IpAddr::V6(b), IpAddr::V6(a)) => {
            let mask = u128::MAX
                .checked_shl(128 - u32::from(prefix.min(128)))
                .unwrap_or(0);
            u128::from(b) & mask == u128::from(a) & mask
        }
        _ => false,
    }
}

/// An inclusive port range, written `"443"` or `"8000-8100"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PortRange {
    /// First port.
    pub start: u16,
    /// Last port, inclusive.
    pub end: u16,
}

impl FromStr for PortRange {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || format!("invalid port range '{s}' (expected \"443\" or \"8000-8100\")");
        let (start, end) = s.split_once('-').unwrap_or((s, s));
        let start: u16 = start.trim().parse().map_err(|_| err())?;
        let end: u16 = end.trim().parse().map_err(|_| err())?;
        if end < start {
            return Err(err());
        }
        Ok(Self { start, end })
    }
}

impl fmt::Display for PortRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.start == self.end {
            write!(f, "{}", self.start)
        } else {
            write!(f, "{}-{}", self.start, self.end)
        }
    }
}

impl TryFrom<String> for PortRange {
    type Error = String;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<PortRange> for String {
    fn from(r: PortRange) -> Self {
        r.to_string()
    }
}

/// Scope of `bulkhead:sql`. Declared with no datasources, it grants
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SqlScope {
    /// Datasources the app uses, by name; the node binds each name
    /// (`[datasources.<name>]`) and the operator grants it (policy
    /// `datasources`).
    pub datasources: BTreeMap<String, Datasource>,
}

/// One datasource an app uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Datasource {
    /// Most connections the app's instances hold at once, transactions
    /// included; unset, 4.
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,
}

const fn default_max_connections() -> u32 {
    4
}

impl SqlScope {
    pub(crate) fn validate(&self, v: &mut Validator) {
        for (name, ds) in &self.datasources {
            v.name(format!("datasources.{name}"), name);
            if ds.max_connections == 0 {
                v.error_at(
                    format!("datasources.{name}.max_connections"),
                    "must be at least 1",
                );
            }
        }
    }
}

/// Scope of `bulkhead:metrics`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetricsScope {
    /// Every metric the app emits is named under this prefix
    /// (`<prefix>_<name>`).
    pub prefix: String,
    /// Most series (a name with one set of label values) the app may hold;
    /// unset, 1,000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_series: Option<u32>,
}

/// Scope of `bulkhead:groups`: the groups the app may use, by name. Groups
/// are created by joining; nothing in node configuration binds them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GroupsScope {
    /// Groups the app's instances may join and leave.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub join: Vec<String>,
    /// Groups the app may publish to. Listing members is allowed for a
    /// group in either list.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub publish: Vec<String>,
}

impl GroupsScope {
    /// Whether the app may join `group`.
    #[must_use]
    pub fn may_join(&self, group: &str) -> bool {
        self.join.iter().any(|g| g == group)
    }

    /// Whether the app may publish to `group`.
    #[must_use]
    pub fn may_publish(&self, group: &str) -> bool {
        self.publish.iter().any(|g| g == group)
    }
}

#[cfg(test)]
#[path = "capabilities_tests.rs"]
mod capabilities_tests;
