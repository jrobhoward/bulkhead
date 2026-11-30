# Manifest reference

An app's manifest is the `bulkhead.toml` next to its source. `bulkhead bundle` turns it into the signed bundle's manifest:
- `[app]` becomes the rustbridge `plugin` identity.
- `[appserver]` is carried as the bundle's `appserver` extension.

Unknown fields are errors, so a typo is refused, not ignored. `bulkhead bundle` and `bulkhead deploy` report every broken rule at once, with its path (`appserver.limits.memory_max`).

Fields marked *not enforced* parse and validate, but the node does not act on them. `bulkhead status` lists each one a manifest sets under `warnings` ("`placement.spread` is not enforced"), so a manifest that sets them still deploys.

Durations are integers in milliseconds (`*_ms`). Sizes are strings: a whole number and a unit, such as `"64MiB"`, `"512KiB"` or `"1GiB"`. The binary units are `KiB`, `MiB`, `GiB` and `TiB`, the decimal ones `KB`, `MB`, `GB` and `TB`, and a number with no unit (or `B`) counts bytes.

```toml
[app]
name = "orders"
version = "1.2.0"
description = "Order intake"
authors = ["Payments team"]
license = "MIT OR Apache-2.0"
repository = "https://example.com/orders"

[appserver]
registered_names = ["orders"]

[[appserver.dependencies]]
app = "inventory"
version = "^2"

[appserver.lifecycle]
restart = "permanent"
init_timeout_ms = 5000
shutdown_timeout_ms = 5000
start_args = { region = "eu" }

[appserver.supervision]
strategy = "one_for_one"
intensity = 5
period_ms = 10000
backoff = { initial_ms = 100, max_ms = 5000, jitter = true }

[appserver.instances]
count = 4
routing = "hash:customer_id"

[appserver.limits]
memory_max = "64MiB"
callback_deadline_ms = 5000
mailbox_max = 10000
mailbox_max_bytes = "64MiB"
message_max_bytes = "1MiB"

[appserver.capabilities."bulkhead:logging"]
max_level = "info"
rate_limit_per_sec = 100

[appserver.capabilities."bulkhead:config"]

[appserver.capabilities."bulkhead:keyvalue".buckets]
orders = { durability = "disk", quota = "256MiB" }
cache = { durability = "memory" }

[appserver.capabilities."bulkhead:files".preopens]
"/data" = { volume = "orders-data", mode = "rw" }

[appserver.config.defaults]
currency = "EUR"

[appserver.upgrade]
mode = "snapshot"
snapshot_version = 3
from_versions = ["^1.1"]

[appserver.observability]
log_level = "info"
```

## `[app]`

| Field | Required | Meaning |
| --- | --- | --- |
| `name` | yes | App name: lowercase ASCII letters, digits, `-` and `_`, starting with a letter or digit, at most 64 characters (48 for an app declaring `bulkhead:http-egress`, whose egress driver is named `bulkhead-egress-<name>`). Names the app in every command and namespaces its storage. |
| `version` | yes | Semantic version. A node keeps the current and the previous version, for rollback. |
| `description`, `authors`, `license`, `repository` | no | Shown in the bundle; no effect on running. |

## `[appserver]`

| Field | Default | Meaning |
| --- | --- | --- |
| `kind` | `"native-process"` | A native program run as a process (see "Native-process apps" below), the only kind a node runs. |
| `native` | | `program = "executable"` (default) or `"library"` (a rustbridge plugin). |
| `registered_names` | `[]` | Names the app may register with `ctx.register`. Each is a string (local name), or `{ name, scope = "global" }` (*not enforced*: global names are parked). Registering an unlisted name is refused. |
| `dependencies` | `[]` | `{ app, version }` pairs (`version` is a semver requirement, such as `"^2"`). The app starts after its dependencies, in list order, and stops before them. It fails to start if one is not running, and a dependency cannot be removed while needed. |

### `lifecycle`

| Field | Default | Meaning |
| --- | --- | --- |
| `restart` | `"permanent"` | `permanent` (always restart), `transient` (only after an abnormal exit) or `temporary` (never). |
| `init_timeout_ms` | `5000` | Longest `init` may run; past it, the start fails with `init_timeout`. |
| `shutdown_timeout_ms` | `5000` | Longest `terminate` may run before the instance is killed. |
| `start_args` | none | Any TOML value. It reaches `init` as JSON bytes. |

### `supervision`

The app's root supervisor, with OTP semantics. It runs the app's own instances, named `instance-1` to `instance-<count>`, and no other app's: supervision is flat, and `dependencies` orders apps' starts and stops.

| Field | Default | Meaning |
| --- | --- | --- |
| `strategy` | `"one_for_one"` | `one_for_one`, `one_for_all`, `rest_for_one`, or `simple_one_for_one` (a pool of the app's own instances, `instances.count` of them). |
| `intensity` | `5` | Most restarts within `period_ms`. One more, and the supervisor gives up: the app is marked `failed`, and the reason shows in `bulkhead status`. |
| `period_ms` | `10000` | The window for `intensity`. |
| `backoff.initial_ms` | `100` | Delay before the first restart. It doubles on each consecutive restart. |
| `backoff.max_ms` | `5000` | Upper bound on the delay. |
| `backoff.jitter` | `true` | Randomize delays, so pools don't restart in lockstep. |

### `instances`

| Field | Default | Meaning |
| --- | --- | --- |
| `count` | `1` | Instances to run. |
| `min`, `max` | none | Autoscaling bounds; *not enforced*. |
| `routing` | `"round-robin"` | How calls and casts to the app pick an instance: `"round-robin"`, or `"hash:<field>"`. With hash routing, messages whose JSON or CBOR body has the same top-level `<field>` value go to the same instance. Other bodies fall back to round robin. |

### `limits`

| Field | Default | Meaning |
| --- | --- | --- |
| `memory_max` | `"64MiB"` | Most memory per instance's process: its cgroup's `memory.max`, past which the instance crashes with `memory_limit`, or `RLIMIT_DATA` without a cgroup, past which an allocation in the app fails. |
| `callback_deadline_ms` | `5000` | Most wall time per callback, less time answering the app's requests. Past it, the process is killed with reason `timeout`. |
| `mailbox_max` | `10000` | Most queued messages per instance. When full (or past `mailbox_max_bytes`), casts are dropped (and counted under `DROPPED` in `bulkhead ps`), and calls fail at once with `overloaded`. |
| `mailbox_max_bytes` | `"64MiB"` | Most bytes of message bodies queued per instance: casts, calls and timer messages (replies go straight to the caller). A message that would go past it is treated as at a full mailbox. Must be at least `message_max_bytes`. An upgrade that raises it applies at once; a lower value takes effect at the next start, as `mailbox_max` does. |
| `message_max_bytes` | `"1MiB"` | Largest body accepted; larger ones fail with `too-large`. |
| `timers_max` | node's `[limits]` (10000) | Most pending `send_after` timers per instance. One more crashes the instance with `timer_limit`. |
| `monitors_max` | node's `[limits]` (10000) | Most monitors the instance holds on others. One more crashes it with `monitor_limit`. |
| `links_max` | node's `[limits]` (10000) | Most links the instance holds when it links with a new instance; past it, the instance crashes with `link_limit`. Links other instances make to it are charged to them. |
| `groups_max` | node's `[limits]` (1000) | Most process groups the instance is in (`bulkhead:groups`). One more `join` returns `limit-reached`. |
| `watches_max` | node's `[limits]` (1000) | Most keyvalue watches the instance holds (`bulkhead:watch`). One more `watch` returns `limit-reached`. |
| `senders_max` | node's `[limits]` (8) | Most sender channels a native instance holds at once, one for each of its threads that asks the node outside the callbacks (`Ctx::sender`). One more returns `limit-reached`; a dropped sender frees its place. Each is two 68 KiB rings shared by the node and the app, and two of the node's descriptors (OPERATIONS.md, "Running as a service"). |
| `pending_calls_max` | node's `[limits]` (10000) | Most calls answered `noreply` and not yet replied to. One more crashes the instance with `pending_call_limit`, and its waiting callers get `exited`. |
| `refusals_max` | node's `[limits]` (100) | Most refusals an instance meets within node config's `refusals_period_ms` (10 s): `access-denied` answers (a capability, bucket, group, secret, datasource, address or destination not granted) and messaging-ACL refusals together, from its callbacks and its sender channels. One more kills it, `crashed: policy(refusals)` (ROADMAP PS5). |
| `requests_per_sec` | node's `[limits]` (none) | Most requests an instance makes of the node in a second. One more kills it, `crashed: policy(rate)`. Under a node's value, only lower; with none at the node, the manifest's own. |
| `storage_quota`, `open_files`, `outbound_connections` | none | *Not enforced.* |

A `send_after` timer never fires early, and on an idle node fires 1 to 2 ms late: the host's timers have a 1 ms grain and round a deadline up to it, then round the wait up to it again. A busy node adds more when every worker is busy (`docs/BASELINE.md`, 2026-10-24: `send_after` 1.0 to 1.2 ms late at p50 and about 2 ms at p99, idle, on a 16-core machine and on a Raspberry Pi 5).

### `messaging_acl`

Which apps this app's instances may send to, and which may send to them, by app name. A call, cast, `process.exit` or link from an instance of app A to one of app B passes when A's `may_call` lists B and B's `accept_from` lists A; an empty or missing list allows any. Instances of the same app always pass, and senders that are not instances (the admin API, health checks, extensions) are not checked; neither are monitors. The HTTP ingress is the node's driver app `bulkhead-ingress` (a reserved app name): it may call only the apps that own HTTP routes, and its calls pass their `accept_from`, since declaring routes accepts HTTP requests. The check runs on the target's node, against the sender's app as its node stamps it, so it holds across nodes. A refused call fails with `access-denied`; a refused cast or exit signal is dropped; a refused link answers at once with an exit `noproc`, as a dead pid does. An upgrade's lists apply from the swap.

| Field | Default | Meaning |
| --- | --- | --- |
| `accept_from` | `[]` (any) | Apps that may send to this app. |
| `may_call` | `[]` (any) | Apps this app may send to. |

### `health`

With this section, the host checks each instance on a timer, from the moment `init` returns: it calls the instance with a `text/plain` envelope of schema `bulkhead/health`. A reply whose body is `ok` is healthy; any other reply, an error, or no reply within the interval is a failure, logged with the reply's text. After `failure_threshold` failures in a row the instance is killed with `crashed: unhealthy`, and its supervisor restarts it. The call goes through the mailbox, so an instance that has stopped taking messages fails it too. `bulkhead-sdk` answers the call from `App::health` (healthy unless overridden); an app without the SDK answers it in `handle_call`. Without the section, nothing is checked.

| Field | Default | Meaning |
| --- | --- | --- |
| `interval_ms` | `10000` | Time between checks, and how long one may take. |
| `failure_threshold` | `3` | Failures in a row before the instance is killed. |

### `capabilities`

Each key requests one host service, with the scope that narrows it. Using a service needs **both** a declaration here and a grant in the node's operator policy:

- **Declared but not granted:** the app deploys. Its requests to that service are answered with the service's permission error (`access-denied` for keyvalue, for example). `bulkhead status` lists these under `denied`.

Always available, with no declaration: the process functions, readiness of a socket as the host event `io-ready` (see `bulkhead:sockets`), the clock and random numbers, which are the OS's, and stdout and stderr, which become log records.

| Key | Scope fields | Status |
| --- | --- | --- |
| `bulkhead:logging` | `max_level` (default `"info"`): records above it are dropped. `rate_limit_per_sec`: the excess is dropped and counted; it can only lower the node's `[limits] log_records_per_sec` (default 1000), and captured stdout and stderr lines count against the same budget. Control characters in the text are escaped, so a record stays on one line. | enforced |
| `bulkhead:config` | `key_prefixes`: node-level keys the app may read. Its own `config.defaults` keys are always readable. | enforced |
| `bulkhead:keyvalue` | `buckets.<name> = { durability, quota, read_concurrency }`. `durability` is `"memory"` (survives instance crashes), `"disk"` (also survives node restarts) or `"replicated"` (kept whole on both nodes of an HA pair, as a `cluster` shared bucket is, so it survives losing either node; needs a node with `[failover] replication = true`, or the deploy is refused). A bucket whose durability changes in an upgrade starts empty in its new durability. `quota` is a byte cap per bucket. `read_concurrency = true` (memory buckets only, as ETS's `read_concurrency`): reads take no lock, so many instances read the bucket at once (about three times the reads with 4 to 16 readers, spike S26; for native apps 1.85 times with 16 instances on a 16-core machine, and no more on a 4-core Raspberry Pi 5, where the cores are the limit: BASELINE.md, T11), at the cost of 0 to 25% more per operation, 13 to 54% more per write and a third to a half of the writes to one hot key; turn it on for a bucket read far more than it is written, by more instances than the node has cores to spare; readers may see part of a `set-many`, and a `scan` page holds each entry as of its own revision. Off by default. Buckets are namespaced per app. `shared.<name> = "ro"` or `"rw"`: a shared bucket from the node's `[buckets]`, which every app listing it and granted it sees; `"ro"` refuses writes with `access-denied`. A name is an app bucket or a shared one, not both. The same declaration covers `bulkhead:watch` (revisions, compare-and-swap, watches) on these buckets. | enforced |
| `bulkhead:groups` | `join`: groups the app's instances may join and leave. `publish`: groups the app may publish to. Listing members is allowed for a group in either list. Groups exist while they have members; nothing in node configuration binds them. Groups span the cluster: members on every node are listed and published to, except where `messaging_acl` keeps two apps apart. | enforced |
| `bulkhead:files` | `preopens."<guest path>" = { volume, mode, quota }`. `volume` names a host directory in the node's `[volumes]`, or, on a node with `[volumes.zfs]`, any other name is the app's own ZFS volume, made on deploy (ROADMAP ZV1); `mode` is `"ro"` or `"rw"`. `quota` (`"10GiB"`) is required for a ZFS volume, at most node config's `max_quota`; a write past it fails with `EDQUOT`, and the volume's size as the app sees it (`statvfs`) is the quota. It is refused on a directory volume, which Bulkhead enforces no quota on: give each writable directory a filesystem quota of its own (an XFS project quota, a separate mount). An upgrade may raise a ZFS volume's quota, or lower it to no less than the volume holds. `/priv` is reserved: it always holds the bundle's files, read-only. | enforced |
| `bulkhead:http-routes` | `routes = [{ host, path_prefix, hash_header }]`: requests the node's HTTP ingress sends to the app, each as a call (`host` optional; `path_prefix` matched on segments; `hash_header` copies a header into the request's `key` for `instances.routing = "hash:key"`). `max_body` (default `"1MiB"`; over `"16MiB"` only with `bulkhead:blobs`, whose request bodies over 16 MiB arrive as a blob, ROADMAP BL2), `timeout_ms` for the reply (default `30000`, then 504). The routes go live only when the operator grants the key, and need `[http]` in node config. | enforced |
| `bulkhead:secrets` | `secrets = ["db-password"]`: names the app reads. Each name needs a `[secrets.<name>]` binding on the node (or the deploy is refused) and a grant in policy (`secrets = [...]`); reading an ungranted one returns `access-denied`. | enforced |
| `bulkhead:metrics` | `prefix` (required; letters, digits, `_`): every metric is exported as `<prefix>_<name>` with an `app` label. `max_series` (default 1000): most name and label combinations the app may hold; past it, registering returns `limit-reached`. | enforced |
| `bulkhead:http-egress` | `allow`: what the app may reach, each entry a scheme, host and port: `https://api.example.com` (port 443), `http://plc.internal:8080`, a bare `api.example.com` (HTTPS), `*.internal` (any host under `internal`, HTTPS, 443), or an address, `http://10.0.0.5:8080`, `https://[fd00::1]` (reached only as written, never through a name). No path, query or user. `methods` (upper case; empty for any). `max_concurrent`: requests in flight at once across the app's instances (default: the node's `[egress] max_concurrent`, 64); past it a request fails at once with `connection-limit-reached`. Anything else is refused with `HTTP-request-denied`, and a name that resolves only to loopback or link-local addresses with `destination-IP-prohibited`, unless node config sets `allow_loopback`. Node config's `[egress] allow` is a ceiling: a deploy asking for more is refused. Cargo feature `egress` (on by default); `bulkhead_sdk::http_client` is the SDK's client. | enforced |
| `bulkhead:sql` | `datasources.<name>.max_connections` (default 4): the SQL datasources the app uses, and how many connections its instances hold on each at once, transactions included. Each name needs a `[datasources.<name>]` binding on the node (or the deploy is refused) and a grant in policy (`datasources = [...]`); using an ungranted one returns `access-denied`. A call that cannot get a connection within the datasource's `acquire_timeout_ms` returns `limit-reached`. The node keeps the grant, the cap and the instance's transactions; each statement is run by the datasource's driver (`bulkhead-sql-<name>`), and a transaction whose driver restarted answers `unavailable` ("the transaction has ended"). Postgres only; `bulkhead_sdk::sql::Value` lists what values carry. | enforced |
| `bulkhead:sockets` | `connect = [{ cidr, ports }]`: where the app may connect TCP and send UDP (`ports` is `"1883"` or `"8000-8100"`; unset for any). `bind = [{ cidr, ports }]`: what it may bind; the unspecified address with port 0, the bind before every connect, needs no rule. `listen` (default `false`): whether it may listen on a bound TCP address, accept connections and take UDP datagrams from any peer (without it, datagrams only from `connect` addresses). `max_sockets` (default 16): sockets open at once across the app's instances, TCP and UDP, accepted ones included; past it, creating or accepting one fails with `new-socket-limit`. `own = true` (ROADMAP AP2): the app opens its own sockets inside these rules instead, held to them by the kernel ("Own sockets", below); `max_sockets` does not count them. Loopback, link-local (`169.254.0.0/16`, cloud metadata) and unspecified destinations are reached only through a rule whose block lies inside that range (`127.0.0.1/32` reaches loopback; `0.0.0.0/0` does not). Name lookups are allowed only with `connect` rules, made by the node's resolver driver (`bulkhead-resolve`, ROADMAP DA9); the addresses they return are checked like any other. Anything else fails with `access-denied` (a refused name lookup as `permanent-resolver-failure`). Node config's `[sockets]` is a ceiling: a deploy asking for more is refused. Sockets close when the instance exits or is upgraded. `bulkhead_sdk::net` is the SDK's TCP client and listener; it waits for bytes with `bulkhead:io` instead of blocking the instance. | enforced |
| `bulkhead:blobs` | `max_bytes` (default `"64MiB"`): the most the app's blobs the node holds may add up to, every instance together; at most node config's `[blobs] max_bytes` (a deploy asking more is refused). A blob is data passed between apps as sealed memory, by id (ROADMAP BL1): the app makes one of a fixed size (at most `[blobs] max_blob`), fills it, has the node seal it, and shares it with apps its `messaging_acl` lets it call, which open it read-only. It is freed once the app and every app it was shared with released it, or when its time to live runs out (set at seal, capped by `[blobs] max_ttl_s`). | enforced |
| `extensions."<package>"` | A built-in package's table: Modbus's alone (`bulkhead-modbus:modbus`: `read`, `write`, `serve`, below). | enforced by the node |

`extensions` declares built-in packages an app calls by name through the node; the key is the package, `namespace:package`. The one package is Modbus's, `bulkhead-modbus:modbus` (below, "Node configuration"). A deploy or upgrade declaring any other package is refused: until ROADMAP DA8 (2026-11-15) a node could run host code from outside Bulkhead serving one, and a service of an app's own is now an app others call ([`examples/greeter`](../examples/greeter/README.md)). An app deployed before DA8 that declares another package still loads, and its calls answer that no such package exists.

### Capabilities at a glance

What each host service needs from the app, the node and the operator. Every capability also needs a grant in policy (`grant = [...]`); the "Policy" column lists what policy names beyond that.

| Service | Manifest | Node config | Policy | `bulkhead-sdk` | Node build |
| --- | --- | --- | --- | --- | --- |
| Logging | `bulkhead:logging` | `[limits] log_records_per_sec` (optional) | | always | |
| Configuration | `bulkhead:config`, `config.defaults` | `[config.<app>]` (optional) | | `config` | |
| Keyvalue, the app's own buckets | `bulkhead:keyvalue` `buckets` | `[failover] replication = true` for `replicated` | | `keyvalue`; `watch` for revisions and watches | |
| Keyvalue, shared buckets | `bulkhead:keyvalue` `shared` | `[buckets.<name>]` | `buckets` | `keyvalue`, `watch` | |
| Process groups | `bulkhead:groups` | | | `groups` | |
| Files | `bulkhead:files` `preopens` | `[volumes]` | | `std::fs` | |
| Secrets | `bulkhead:secrets` | `[secrets.<name>]` | `secrets` | `secrets` | |
| Metrics | `bulkhead:metrics` | `[metrics] address` to scrape (optional) | | `metrics` | |
| SQL | `bulkhead:sql` | `[datasources.<name>]` | `datasources` | `sql` | `sql` (default) |
| HTTP in (as calls) | `bulkhead:http-routes` `routes` | `[http.<name>]` | | `http` | `http` (default) |
| HTTP out | `bulkhead:http-egress` `allow` | `[egress]` (optional ceiling) | | `http-client` | `egress` (default) |
| Sockets | `bulkhead:sockets` | `[sockets]` (optional ceiling) | | `net` | |
| Blobs | `bulkhead:blobs` | `[blobs]` (optional; a ceiling and limits) | | `blob` | |
| TCP connections (a connection handler) | `listeners` (not a capability) | `[listeners.<name>]` | | `connection` | |
| Modbus TCP | `extensions."bulkhead-modbus:modbus"` (`read`, `write`, `serve`) | `[extensions."bulkhead-modbus:modbus"]` | the package in `grant` | `bulkhead-modbus-client` | none: the drivers are programs beside the node |

Always available, with nothing to declare: `bulkhead:runtime/process` (calls, casts, links, monitors, names, timers), `bulkhead:io`, clocks, random, and stdout and stderr as log records.

### `config`

| Field | Default | Meaning |
| --- | --- | --- |
| `defaults` | `{}` | String key-value pairs the app reads through `bulkhead:config`. The node's `[config.<app>]` table overrides them per key. |
| `schema` | none | Path of a JSON Schema in the bundle; documentation only. |
| `secrets` | `[]` | Secret names; *not enforced*. `capabilities."bulkhead:secrets"` declares the secrets an app reads. |

### `upgrade`

| Field | Default | Meaning |
| --- | --- | --- |
| `mode` | `"restart"` | `"restart"` stops the old version gracefully and starts the new one from `init`. `"snapshot"` carries state through `save_snapshot` and `load_snapshot`, keeping pid, names, links and queued messages, and reverts if the new version refuses. `"blue-green"` starts the new version beside the old and moves traffic to it in steps (`bulkhead upgrade --steps`, `bulkhead traffic`), then stops the old one; for an app whose root supervisor runs only its own instances, without `registered_names`, not a singleton, with the same HTTP routes in both versions. No state moves between the versions. |
| `snapshot_version` | none | The snapshot format this release writes. Required in `snapshot` mode. |
| `from_versions` | `[]` (any) | Semver requirements for the versions this release can upgrade from. An upgrade from any other version is refused. |

An upgrade that adds capabilities needs `bulkhead upgrade --approve`. `--batch`, `--observe-ms` and `--max-restarts` control how a pool rolls out, and the rollout stops and reverts once restarts pass the threshold. In `blue-green` mode, `--steps 10,50,100` gives the new version's share of traffic at each step (100 by default), each watched for `--observe-ms` with the new version's restarts counted against `--max-restarts`; a failed step stops the new version. Steps that end below 100 leave both running: `bulkhead traffic <app> <percent>` moves the share, `--promote` stops the old version (after up to `--drain-ms` for its mailboxes to empty) and `--drop` the new one, as `bulkhead rollback` does. A node that restarts meanwhile starts both at the same share.

### `observability`

| Field | Default | Meaning |
| --- | --- | --- |
| `log_level` | `"info"` | The app's log level when `bulkhead:logging` sets no `max_level`. An operator can override either at run time with `bulkhead log-level <app> <level>` (and `reset`). |
| `metrics`, `trace_sampling` | `false`, `0.0` | *Not enforced*. `capabilities."bulkhead:metrics"` exports an app's metrics. |

### `listeners`

For an executable that serves connections (each connection handed to an instance of its pool, which holds many; see "Native-process apps"): the listeners whose connections it serves.

```toml
[[appserver.listeners]]
name = "lines"            # bound to an address by the node: [listeners.lines]
idle_timeout_ms = 60000   # default 60000: no bytes in either direction this long closes the connection
max_connections = 256     # default 1024: more are refused
```

Names are unique within an app and follow the app-name rules. Upgrades keep the same listener names.

### Native-process apps

`kind = "native-process"`, the default, runs native code as a process the node spawns, an Erlang-style port: one process per instance, for the instance's life. An app on `bulkhead-sdk` needs no more than its program (WRITING_APPS.md, "Native-process apps"); a manifest may name the kind and the program's shape in `[appserver]`:

```toml
[appserver]
kind = "native-process"
native = { program = "executable" }
```

The bundle carries a release variant for the node's platform (`linux-x86_64`, `linux-aarch64`, `freebsd-x86_64`, `freebsd-aarch64`; a FreeBSD program is one its linker branded FreeBSD, `EI_OSABI` 9, and a Linux one is not); deploy writes it under `data_dir`, readable and executable by the node's user only. The node runs it through `bulkhead-runner` (node config `[native]`, below), on Linux and FreeBSD. With node config `[priv]` the privileged helper starts it, under a user of the app's own, in a cgroup, namespaces and a minimal root on Linux (OPERATIONS.md, "The privileged helper"); its program and `priv/` files are then readable by that user alone, and the files it makes in a read-write volume are its own. On FreeBSD the runner fences the app with Capsicum (capability mode, rights per descriptor); executables only, a rustbridge plugin is refused there.

Two shapes, by `native.program`:

- `native.program = "executable"` is a program linking `bulkhead-native`'s app API (feature `app`): `init`, `handle_call`, `handle_cast`, `handle_info` and `terminate`, with the process functions during a callback (send, cast, call, reply later, links, monitors, registered names, timers, exit signals). What it prints goes to the log as stderr does.
- `native.program = "library"` is a rustbridge plugin (`.so`), loaded by `bulkhead-runner`: calls and casts go to its `handle_request` with the envelope's schema id as the type tag, in JSON (`application/json`); a reply carries the same schema id, and an error the schema id `rustbridge.error` with `{"error": "..."}`. The init arguments become the plugin's config `data`. It cannot call other apps, since rustbridge's interface has no call into the host.

Each host service is a request to the node, checked when the node answers it. What follows is specific to a process:

- A frame between the node and the app is at most 17 MiB. A request over it (a message, a keyvalue value or a `set_many` of more than about 16 MiB) is refused on the app's side, never sent, with an error of its own type: `TooLarge` for a call or a cast, `Other` for a keyvalue request, the SDK's matching error elsewhere; a reply over it is dropped, so its caller times out. An answer over it (a `get_many` of more than about 16 MiB of values) is refused by the node the same way, with an error of its own type (`Other` for keyvalue); a scan's page stops at 1 MiB. `limits.message_max_bytes` (1 MiB by default) bounds messages first.
- A package under `extensions` is called through the node: an app that did not declare Modbus's, or was not granted it, gets `access-denied` from each call.
- Native apps with `listeners` may not be singletons, and a new version may not change its `listeners`.
- A rustbridge plugin takes no snapshot, no connection and no call into the node: snapshot upgrades and listeners are refused for it.
- An unlisted bucket's error comes with its first operation (`kv::Bucket::open` checks nothing), and each bucket operation is a request, about 5 µs.

How the rest works natively:

- The process's environment holds only `BULKHEAD_PRIV`, the directory of the bundle's `priv/` files, and `BULKHEAD_PREOPENS`, where each preopened directory is (the bundle's `priv/` files and each volume, by guest path), when the manifest declares `bulkhead:files` and the operator grants it. `bulkhead bundle` packs a native app's program as the variant for the machine it runs on, or one per platform with `--program PLATFORM=PATH`, each checked to be an ELF file for its architecture. A node refuses a bundle without its own platform's program (WRITING_APPS.md, "Bundles").
- Each instance is one process, with a pid, mailbox, links, monitors and supervision, one callback at a time. `limits.callback_deadline_ms` bounds each callback's wall time, less time spent answering the app's requests; past it the process is killed (`timeout`). An idle instance is pinged (`[native]`); no answer kills it (`timeout`). The process exiting is `crashed` with its status or signal, a panic in a callback `crashed` with the panic's message, and going over `memory_max` with a cgroup `crashed: memory_limit`.
- CPU is not limited per instance: the callback deadline bounds a callback's wall time, and nothing bounds threads between callbacks. Limits were built (ROADMAP PS6) and removed on 2026-11-19 for what the cgroup `cpu` controller costs every call (PS6b); `limits.cpu` is refused as an unknown key.
- `memory_max` is the process's cgroup `memory.max` with node config `[native] cgroup` or `[priv]` (Linux), else a resource limit, past which an allocation fails and the app aborts: `RLIMIT_DATA` on Linux, and on FreeBSD `RLIMIT_AS`, since its `RLIMIT_DATA` does not count `mmap`. `RLIMIT_AS` counts the whole address space, so mapped libraries and thread stacks count too. A debug build of a small app reserves about 17 MiB of it at start (FreeBSD 15 VM, 2026-11-15), so a `memory_max` below about 32 MiB may keep an app from starting there. Under the helper on FreeBSD the same holds: the jail's `rctl` rules include `vmemoryuse`, its address space, and the helper sets `RLIMIT_AS` too. Threads count there: each new thread may take an arena of FreeBSD's allocator (jemalloc), which maps address space, and one it cannot map ends the app with `killed by signal 11` rather than an allocation error; give a threaded app's `memory_max` room for them. On Linux with glibc a native app keeps freed memory for reuse rather than returning it (glibc's mmap and trim thresholds at 32 MiB, ROADMAP PF1): its resident memory stays near its peak use, which counts against `memory_max` as it did when reached.
- `placement` works here too (`singleton`, `hot-standby`, `partner_url`, standby forwarding). A native process can run threads between callbacks, so a singleton's process is killed when the node's lease ends whether or not a callback is running (`crashed: lease_ended`); its restart waits for the lease before the process starts. `bulkhead-runner` enforces the lease too, beside the app: the node sends it each new end of the lease, and a watchdog process kills the app once the last one has passed, so a node process stopped or stalled past its lease does not leave its singleton running (`crashed: killed_at_lease_end`, when the node finds it already ended).
- An executable may set `upgrade.mode = "snapshot"`, and a singleton moves with its state: the node asks the running process for its state (`save_snapshot`) between callbacks, and starts a new process from it (`load_snapshot` in place of `init`). A snapshot upgrade starts the new version's process beside the old one, which keeps running if the new one refuses the snapshot. A rustbridge plugin takes no snapshot: the mode is refused, and its upgrades are `restart` or `blue-green`.
- `bulkhead:keyvalue` gives an executable the buckets it lists, on these terms (the grant, read-only shared buckets, quotas, `limits.watches_max`): `Ctx::bucket` for `bulkhead:keyvalue`'s operations and `bulkhead:watch`'s (revisions, compare-and-swap, scans, watches). Each operation is a request to the node, about 5 µs, so reads of many keys go in one `get_many` or scan page. A watch notice arrives as `Info::KvChanged` with the key's value and revision, read when the notice is delivered.
- The other services are `Ctx` methods: `join_group`, `leave_group`, `group_members` and `publish` (`bulkhead:groups`; a publish arrives at each member as a cast), `config` and `config_all` (`bulkhead:config`), `secret` (`bulkhead:secrets`), and `register_metric` with `metric_add`, `metric_set` and `metric_observe` (`bulkhead:metrics`). Metric updates are sent together just before the callback's result, in one frame the node does not answer; the node logs any it refuses.
- `bulkhead:sql`: the manifest's datasources with their `max_connections`, granted and bound by the operator, each query, statement and transaction a request to the node (`bulkhead_sdk::sql`, `Ctx::sql` on the app API). A transaction holds one of the app's connections until it commits or rolls back; dropping the SDK's handle rolls it back, and one still open when the instance exits is rolled back.
- `bulkhead:files`'s preopens: each names a volume from the node's `[volumes]`, read-only (`"ro"`) or read-write (`"rw"`), and the bundle's `priv/` files are read-only at `/priv`. The program opens them on the host's filesystem, under the runner's Landlock rules, at the paths `BULKHEAD_PREOPENS` gives; `bulkhead_sdk::files::path("/data/orders.json")` returns the right path. A read-write volume allows reading, writing, making and removing files, directories and symbolic links, and renaming within it; executing nothing from it.
- `bulkhead:sockets` works on the manifest's rules, the address guard and `max_sockets`, with the node making every socket: it connects (or resolves a name and connects), listens and accepts, and passes each TCP stream to the program, connected, keeping a copy it shuts down when the program closes the stream (so a stream kept after closing is dead). Listeners and UDP sockets stay in the node: the program accepts, sends and receives datagrams with requests, each destination and source checked against the rules. Readiness is watched by the node and arrives as the host event `io-ready`. `bulkhead_sdk::net`'s `TcpStream` and `TcpListener` are the API (UDP through `Ctx::net`); reading and writing a passed stream are the program's own system calls, counted against the callback deadline.
- `bulkhead:blobs`: the node makes each blob (a memfd; on FreeBSD an anonymous shared memory object) and passes its descriptor: writable to the instance that made it, read-only to an app it was shared with. The program writes it (`pwrite`, or a mapping it removes before asking the node to seal it) and reads it mapped or copied; a descriptor it holds stays readable until it closes it, even after the node freed the blob. `bulkhead_sdk::blob` is the API, on the callback thread or a sender. An app that declares it also gets HTTP bodies over 16 MiB as blobs, through the ingress and egress (ROADMAP BL2): a request's `body_blob`, which the app releases once read, and replies and requests of its own with a blob body; `blob::share_caller` (`BlobRequest::ShareCaller`) shares a blob with the app whose call an instance answers, which the messaging ACLs do not check.
- `bulkhead:http-egress`: each request is checked by the node on the same rules (the `allow` list, `methods`, forbidden headers, `max_concurrent`) and sent by the app's egress driver (`bulkhead-egress-<app>`, ROADMAP DA4) over connections the node opens under the address guard, with node config's timeouts, roots and CA file, and no redirects; the whole response comes back, its body up to `[egress] max_response_body`; over 16 MiB (a frame's body) only to an app that declares `bulkhead:blobs`, as a blob, and only with a `content-length` (ROADMAP BL2). A request's body over 16 MiB goes as a blob the app holds (`body_blob`).
- `listeners` (an executable only) bind on the node's addresses, and each accepted connection goes to an instance of the app's pool: the next in turn, or by the peer's IP address with `instances.routing = "hash:<any>"`, so one client's connections share an instance while the pool's size holds. The node passes the stream on the instance's descriptor socket and runs its `handle_connection` (`bulkhead_sdk::connection::Handler`); the instance reads it when the node says it has bytes (`io-ready`), as a `bulkhead:sockets` stream, so one instance serves many connections, one callback at a time. `max_connections` counts a connection until the app closes it or its instance exits, and the idle timeout is the kernel's `TCP_INFO`: no data either way for `idle_timeout_ms` and the node shuts the socket down. A crash closes every connection its instance held, and the listener's `crashed` stays 0 (the app's restarts count it). The app is upgraded as any app; an upgrade closes the connections open on the instances it replaces. The connections do not count against `max_sockets`, and the app needs no `bulkhead:sockets`.
- The Modbus package (`extensions."bulkhead-modbus:modbus"`) is granted by the operator by package name; the program calls its functions through the node (`bulkhead_modbus_client`, over `bulkhead_sdk::extension::call` and `Ctx::extension` on the app API) by name (`client#read-holding`), with arguments and results in CBOR; the node checks the scope table and the grant, and forwards the call to the Modbus drivers.
- The runner restricts the program before it runs (SECURITY.md, "Native-process apps"): it reads only the system libraries, its own directory, the app's `priv/` files and its volumes, writes only its read-write volumes, executes nothing else, opens no sockets of its own (no `socket`, `connect`, `accept` or `io_uring`), and signals only itself. On FreeBSD capability mode fences it (ROADMAP FB2).

### `unconfined`

An escape hatch (ROADMAP AP4), for an app that needs a library or a system call the runner's fences refuse (a Kafka or AMQP client that opens its own sockets, say) and whose developer takes responsibility for it, as Rust's `unsafe` does:

```toml
[appserver]
unconfined = { reason = "rdkafka opens its own sockets to the brokers" }
```

The app then runs without the runner's fences: no seccomp allow-list or Landlock on Linux, no capability mode on FreeBSD, and sockets of its own on the host's network. What stays: its own user under the privileged helper, its cgroup or jail (memory and process limits, its own PID namespace or jail, the helper's minimal root with the host's `/etc` added, read-only), the helper's own seccomp list (inherited on Linux: the socket calls are on it; `bpf`, `unshare`, `setns`, `mount` and the like are not), and every node service through the node's grants and messaging ACLs. It runs only with consent on every side, and is refused otherwise, at deploy, upgrade, restore and start: the operator's policy grants `bulkhead:unconfined` to the app by name (`[apps.<name>]`; policy refuses it in `[defaults]` and `[signers.*]`), node config sets `[native] allow_unconfined` (which needs `[priv]`), and the helper's own configuration lists the app (`unconfined = <app>, ...`). `reason` must not be empty; it shows in `bulkhead status` and the audit log. A version that adds it is an added capability, so its upgrade needs `--approve`. A driver app keeps its fences.

### Own sockets

For an app whose library opens its own sockets (a Kafka, AMQP or MQTT client) but which should keep the runner's fences (ROADMAP AP2, spike S40): narrower than `unconfined`.

```toml
[appserver.capabilities."bulkhead:sockets"]
own = true
connect = [{ cidr = "10.20.0.0/16", ports = "1883" }, { cidr = "127.0.0.53/32", ports = "53" }]
```

The app's own TCP and UDP sockets then reach only its `connect` rules (connects and sends), bind only its `bind` rules (the unspecified address with port 0, the bind before a connect, needs none), and listen only with `listen = true`, with the address guard as for node-made sockets: a name server on loopback (`127.0.0.53` with systemd-resolved) needs a rule of its own. Its instances run on the host's network, with `/etc/resolv.conf`, `hosts` and `nsswitch.conf` in their root for name lookups; Landlock, the seccomp allow-list (which refuses raw, packet and netlink sockets) and the app's own user, cgroup or jail stay. What arrives is held to the same rules as for node-made sockets: without `listen = true`, UDP only from `connect` rules' addresses and ports (ROADMAP AP2b). On FreeBSD capability mode is off, since it refuses `connect` and `bind`, and `bind` and `listen` are not fenced there (ROADMAP AP2c). The kernel enforces the rules the privileged helper's own configuration gives the app (`own_connect.<app>`, `own_bind.<app>`, `own_listen`; OPERATIONS.md, "Own sockets"), and a deploy is refused unless they are the manifest's. It runs only with consent on every side, as `unconfined`: policy grants `bulkhead:own-sockets` to the app by name, node config sets `[native] allow_own_sockets` (which needs `[priv]`), and the helper's configuration lists the app (`own_sockets = <app>, ...`). An app may not be both `unconfined` and `own`. A driver app keeps its fences.

### Documentation-only and later sections

| Section | Status |
| --- | --- |
| `api.messages` | The app's message catalog (`name`, `pattern` = `call` or `cast`, `content_type`, `request_schema`, `response_schema`, `description`). Documentation; messages are not checked against it. |
| `placement` | `required_labels`, `preferred_labels`, `spread` (a node label to spread instances across), and `mode`: `any` (default; as many instances as `instances` asks for, on any eligible nodes), `singleton` (one instance across the cluster, moved when its node fails; `instances` may not ask for more than one), `all-nodes` (one on every eligible node), or `hot-standby` (one on every eligible node, one of which leads and each told its role through a `host-event`). On a node with `[failover]`, `singleton` runs on the pair's primary only, and its instances run only while the node's lease is current: out of lease a message waits, and a callback running when the lease ends is ended with `crashed: lease_ended`; `hot-standby` runs on both nodes, each told `host-event("failover-role", "primary" \| "standby" \| "down")`. *Not enforced*: `all-nodes`, labels and `spread` (placement across many nodes is parked). |

## Operator side

Two files on the node decide what an app actually gets.

The node configuration (`bulkhead node --config node.toml`):

```toml
node = 0                               # node id, carried in every pid
data_dir = "/var/lib/bulkhead"          # deploy store, keyvalue data, audit log; one node at a time
admin_socket = "/run/bulkhead.sock"     # default <data_dir>/admin.sock (Unix paths: about 107 bytes at most)
trusted_keys = ["RWQ..."]              # minisign public keys whose bundles are accepted
policy = "/etc/bulkhead/policy.toml"    # without one, only the always-available interfaces are granted
max_instances = 1000                   # default of max_processes
max_processes = 20000                  # all instances; default max_instances
log_format = "text"                    # the node's own log on stderr; or "json", one object per line
debuggable = false                     # true leaves the node dumpable: a debugger of its user may attach, a crash dumps core (Linux; FreeBSD's PROC_TRACE_CTL)

[volumes]
orders-data = "/srv/bulkhead/orders"    # backs manifest preopens with volume = "orders-data"; give it a filesystem quota

[volumes.zfs]                           # ZFS volumes (ROADMAP ZV1; needs [priv]): any other volume a manifest names is
                                        # the app's own dataset, PARENT/APP/VOLUME, made by the helper with the manifest's quota
parent = "tank/bulkhead/volumes"        # must be the helper's zfs_parent; the node refuses to start otherwise
max_quota = "50GiB"                     # the largest quota a manifest may ask for one volume ("zfs" is no directory volume's name)

[listeners.lines]
address = "0.0.0.0:7070"               # binds a manifest listener named "lines"
acceptors = 4                          # default 4: tasks accepting connections at once

[drivers.ingress]                      # the app named "ingress", deployed as any app, as a driver app (DA1)
                                       # (not bulkhead-ingress, -resolve, -admin, -metrics or bulkhead-sql-*: the node's own drivers have those names)
listeners = { https = "0.0.0.0:8443" } # listening sockets the node binds and keeps; the driver accepts on them
                                       # itself (inherited at descriptors 8..13, named in BULKHEAD_LISTENERS),
                                       # accept4 allowed on them alone; at most 6
files = ["/etc/bulkhead/shop.pem", "/etc/bulkhead/shop.key"]  # read-only, each under /driver/ by its name
calls = ["shop"]                       # the apps it may send to: its messaging ACL's may_call, in place of its manifest's
routes = true                          # send it the HTTP route table (host event "routes", GUEST_FORMATS.md)

[secrets.db-password]
file = "/run/secrets/db-password"      # or env = "DB_PASSWORD"; read on every access

[datasources.main]                     # a Postgres database for bulkhead:sql, reached through its own driver, the app bulkhead-sql-main;
                                       # pooled, connections opened on first use; the name must make a valid app name
host = "db.internal"                   # or a Unix socket directory, such as "/run/postgresql"; a name is resolved for each new connection
port = 5432
dbname = "orders"
user = "orders"
password_secret = "db-password"        # a name in [secrets], read by the driver alone; omit for trust or peer authentication  (secret-scan: allow)
                                       # (its file an absolute path; an env secret's value is passed to the driver; peer sees the node's user)
tls = "require"                        # or "disable" (the default); require needs ca_file
ca_file = "/etc/bulkhead/db-ca.pem"     # the CAs the server must chain to (no system roots); an absolute path, given to the driver read-only
pool_size = 10                         # most connections, every app together
connect_timeout_ms = 5000
acquire_timeout_ms = 5000              # a call waiting longer for a connection gets limit-reached
statement_timeout_ms = 30000           # the server cancels longer statements (timeout)
max_result_bytes = "16MiB"             # larger results are refused (too-large)
threads = 4                            # the driver's worker threads, 1 to 16, each a share of pool_size; no more than pool_size run, and no more than [limits] senders_max;
                                       # default a quarter of the cores, 1 to 4 (one on a 4-core machine)

[egress]                               # HTTP requests from apps (bulkhead:http-egress); every key optional
allow = ["*.internal", "https://api.example.com"]  # the most any app may reach (manifest syntax); unset: no ceiling
system_roots = true                    # trust the OS root certificates (SSL_CERT_FILE and SSL_CERT_DIR are read)
ca_file = "/etc/bulkhead/egress-ca.pem" # more CAs, PEM (a private CA)
allow_loopback = false                 # names resolving to loopback or link-local (169.254.x.x, fe80::) are refused
deny = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "100.64.0.0/10", "fc00::/7"]  # the default: names resolving
                                       # into these are refused (ROADMAP DA4b); [] for none; an allow entry's address is reached
#proxy = "http://proxy.internal:3128"  # every request through this proxy: the node sends CONNECT for each allowed destination
#[egress.identities.shop]              # the app shop's client certificate, presented by its driver when a server asks
#cert = "/etc/bulkhead/shop-client.pem"
#key = "/etc/bulkhead/shop-client.key"  # bound read-only at /driver/ in the driver's root, never passed as text
connect_timeout_ms = 10000
first_byte_timeout_ms = 30000          # to the response headers; an app's own timeout may only be shorter
between_bytes_timeout_ms = 30000       # between chunks of a response body
pool_idle_timeout_ms = 90000           # idle pooled connections are closed after this
pool_max_idle_per_host = 32            # per driver thread
max_concurrent = 64                    # requests in flight per app, unless its manifest says
max_response_body = "16MiB"            # larger response bodies fail the request; over 16 MiB, only for apps with bulkhead:blobs (as a blob)
traceparent = true                     # a traced request carries the W3C traceparent header (ROADMAP O1); false keeps trace ids in
threads = 4                            # each app's driver's worker threads, 1 to 16, no more than [limits] senders_max; default a quarter of the cores, 1 to 4

[tracing]                              # where traces start (ROADMAP O1; OBSERVABILITY.md, "Traces"); every key optional
sample_rate = 0.0                      # the share of HTTP requests without a client's sampled traceparent that start a trace, 0 to 1
accept_traceparent = true              # a client's sampled traceparent header continues its trace; false: clients cannot start traces

[blobs]                                # data passed between apps as sealed memory (bulkhead:blobs); every key optional
max_bytes = "1GiB"                     # the most an app's max_bytes may be
max_blob = "256MiB"                    # the largest single blob
default_ttl_s = 60                     # how long a sealed blob lives when the app asks for no time
max_ttl_s = 3600                       # the longest it may live

[sockets]                              # TCP and UDP from apps (bulkhead:sockets); unset: no ceiling
connect = [{ cidr = "10.20.0.0/16", ports = "1883" }]  # the most any app may connect to (manifest syntax)
bind = [{ cidr = "0.0.0.0/0", ports = "9000-9099" }]   # the most any app may bind
listen = false                         # whether any app may listen

[native]                               # native-process apps
runner = "/usr/local/bin/bulkhead-runner"  # unset: bulkhead-runner beside the bulkhead executable
cgroup = "/sys/fs/cgroup/system.slice/bulkhead.service"  # Linux: a delegated cgroup v2 directory (Delegate=yes), the node its only process; unset: memory_max as RLIMIT_DATA (FreeBSD: RLIMIT_AS; refused there)
pids_max = 64                          # most processes and threads per native instance, with cgroup
ping_interval_ms = 10000               # an idle native instance is pinged this often
ping_timeout_ms = 5000                 # and killed (timeout) without an answer within this
landlock_optional = false              # run native apps on a Linux kernel without Landlock; no effect on FreeBSD (Capsicum)
allow_unconfined = false               # let apps granted bulkhead:unconfined by name run without the runner's fences (manifest `unconfined`); needs [priv], whose configuration lists them too
allow_own_sockets = false              # let apps granted bulkhead:own-sockets by name open their own sockets (bulkhead:sockets `own`); needs [priv], whose configuration holds their rules
spin_us = 20                           # the node and a native app spin this long waiting for each other, then sleep; 0: always sleep (at most 10000)
sender_spin_us = 50                    # how long an app's thread waits spinning for an answer on a sender channel (its own threads, a driver's requests); at most 10000
ingress = "/usr/local/bin/bulkhead-ingress"  # the HTTP ingress driver, needed with [http]; unset: bulkhead-ingress beside the runner
resolve = "/usr/local/bin/bulkhead-resolve"  # the resolver of host names every member starts; unset: bulkhead-resolve beside the runner
admin = "/usr/local/bin/bulkhead-admin"      # the remote admin API's driver, with [admin]; unset: beside the runner
metrics = "/usr/local/bin/bulkhead-metrics"  # the metrics endpoint's driver, with [metrics]; unset: beside the runner
sql = "/usr/local/bin/bulkhead-sql"          # each datasource's driver, with [datasources]; unset: beside the runner
egress = "/usr/local/bin/bulkhead-egress"    # each egress app's driver, with an app granted bulkhead:http-egress; unset: beside the runner
modbus = "/usr/local/bin/bulkhead-modbus"    # the Modbus devices' drivers, with Modbus devices configured; unset: beside the runner
modbus_server = "/usr/local/bin/bulkhead-modbus-server"  # the Modbus server's driver, with a server configured; unset: beside the runner

[resolver]                             # host names (ROADMAP DA9), resolved by bulkhead-resolve; every key optional
resolv_conf = "/etc/resolv.conf"       # search, domain, options ndots/timeout/attempts; and its nameservers, unless:
nameservers = ["127.0.0.53"]           # "ip" (port 53) or "ip:port"; at most 8; reached over TCP only
hosts = "/etc/hosts"                   # answers the names it holds, before DNS; missing is empty
reload_s = 5                           # read both again; the resolver restarts when either changed (0: SIGHUP, reload-tls only)

[priv]                                 # native instances start through the privileged helper, bulkhead-priv, each app under a user of its own (OPERATIONS.md); the node must be started by it. Nothing to set: the helper's own configuration holds its checks; [native] runner names the helper's runner, beside which the node finds its own drivers. A TCP port below 1024 here is bound by the helper if its `ports` lists it (ROADMAP PS3b); a UDP one is refused. Not with [native] cgroup

[metrics]
address = "127.0.0.1:9100"             # GET /metrics for Prometheus, served by the bulkhead-metrics driver; unauthenticated, keep it off public networks

[admin]
address = "10.0.0.1:7443"              # the admin API over TCP with TLS 1.3 (cargo feature `tls`, on by default), for operators on other machines;
                                       # TLS by the bulkhead-admin driver; each request signed by the operator's key, checked by the node
operators = "/etc/bulkhead/operators.toml"  # [operators] alice = ["ed25519:..."]; reread on SIGHUP and `bulkhead reload-tls`
key = "/etc/bulkhead/admin.key"         # required, its own (never [cluster] key: the driver holds it); operators pin its public key (`bulkhead cluster pubkey`)

[http.main]
address = "0.0.0.0:8080"               # HTTP ingress (cargo feature `http`, on by default): serves every app's routes, through
                                       # the bulkhead-ingress driver, which the node starts ([native] ingress); at most 6 listeners
acceptors = 4                          # default 4: the driver's worker threads, the largest of the listeners' (at most 64)
max_connections = 1024                 # default 1024; more are closed on accept
header_timeout_ms = 10000              # default 10000: time to send headers (also between kept-alive requests)
body_timeout_ms = 30000                # default 30000: time to send a body, then 408
max_response = "16MiB"                 # default "16MiB": larger app replies become 502; over 16 MiB, a reply's blob body (ROADMAP BL2)
tls = [                                # HTTPS (cargo feature `tls`, on by default): PEM chain and key; SNI picks by hosts; the first is the default;
                                       # the driver reads each file by its name under /driver/, so names must differ; renewed by rename (certbot)
                                       # or in place, both picked up (a rename restarts the driver)
  { cert = "/etc/bulkhead/shop.pem", key = "/etc/bulkhead/shop.key", hosts = ["shop.example", "*.shop.example"] },
]
tls_reload_s = 60                      # default 60: reload when the files' modification times change (0: only SIGHUP or `bulkhead reload-tls`)
client_ca = "/etc/bulkhead/clients.pem"  # with tls: ask clients for a certificate from these CAs (PEM); the app gets client_cert
client_auth = "required"               # with client_ca: "required" (default) or "optional" (served without one)
http2 = true                           # with tls: HTTP/2 by ALPN beside HTTP/1.1 (default true; plain listeners serve HTTP/1.1 only)
max_streams = 100                      # streams at once on one HTTP/2 connection, each a request in flight to an app (default 100)
partner_url = "https://node2.example:8443"  # with [failover]: the partner's listener, as clients reach it
standby = "redirect"                   # with [failover], a request for a singleton running on the partner:
                                       # "redirect" (307 to partner_url), "forward" (over the cluster to the
                                       # primary's app) or "refuse" (503); default redirect with partner_url, else refuse

[config.orders]
currency = "USD"                       # overrides the app's config.defaults

[cluster]
role = "member"                        # or "witness": runs no apps, refuses deploys
heartbeat_interval_ms = 1000           # how often each peer is told this node is alive
node_timeout_ms = 5000                 # silence that ends a peer's session; more than the interval
address = "10.0.0.1:7400"              # UDP: QUIC between nodes; unset runs no cluster transport
advertise = "192.0.2.7:7400"           # optional: where peers reach this node (NAT, a proxy); default address
seeds = ["10.0.0.2:7400"]              # nodes to join through, redialed whenever lost
key = "/etc/bulkhead/node.key"          # this node's private key: bulkhead cluster keygen; mode 0600
peers = "/etc/bulkhead/peers.toml"      # every node's public key: [peers] 2 = ["ed25519:..."]
identity_reload_s = 60                 # reload key and peers on change; also SIGHUP, bulkhead reload-tls
incoming_calls_max = 10000             # calls from one peer handled at once; beyond: overloaded; 0: no limit
send_buffer_bytes = 67108864           # messages queued for one peer; beyond: cast dropped, call overloaded (notices still queued)
cast_credit = 64                       # waited casts a sender on another node may send ahead of answers, per target; 0: none
cast_credit_bytes = 1048576            # bytes of bodies reserved with cast_credit

[failover]                             # one node of an HA pair (needs cluster.address)
partner = 2                            # the other node of the pair
arbiter = "witness"                    # or "paths" (promote when every path is silent), "operator"
witness = 3                            # the witness's node id, with arbiter "witness"
lease_ms = 3000                        # how long a renewal keeps the primary's lease
margin_ms = 500                        # singletons stop this long before the lease ends; under half of lease_ms
serial = { device = "/dev/ttyUSB0", baud = 115200 }  # optional: a second heartbeat path over a null-modem
                                       # cable to the partner (Unix; baud default 115200, the same on both nodes)
replication = true                     # run replication for apps' "replicated" buckets (needs arbiter "witness";
                                       # implied by a cluster bucket; set alike on both nodes)
replication_log_max = "64MiB"          # with replication: the replicated log keeps at most this
replication_log_age_s = 3600           # and no entry older; a partner back within both catches up
                                       # from the log, past them from a snapshot

[witness]                              # on the witness instead (cluster role "witness"): the pair it arbitrates
pair = [1, 2]                          # the pair's node ids
first = 1                              # the node primary at epoch 1
lease_ms = 3000                        # as the pair's lease_ms and margin_ms (defaults 3000 and 500)
margin_ms = 500

[limits]                               # host objects per instance; the value for apps that
timers_max = 10000                     # set none, and the most a manifest may ask for (a
monitors_max = 10000                   # larger value refuses the deploy)
links_max = 10000
pending_calls_max = 10000
groups_max = 1000
watches_max = 1000
senders_max = 8                        # sender channels per native instance
log_records_per_sec = 1000             # per app, logging records and stdout/stderr lines together; 0: none
refusals_max = 100                     # refusals per instance within refusals_period_ms; one more: crashed: policy(refusals)
refusals_period_ms = 10000
requests_per_sec = 0                   # per instance; one more: crashed: policy(rate). 0: none, and a manifest may set its own
quarantine_after = 3                   # policy and protocol kills of an app within quarantine_period_ms that quarantine it; 0: never
quarantine_period_ms = 600000

[buckets.points]                       # a shared keyvalue bucket, opened by apps that list it
durability = "disk"                    # under bulkhead:keyvalue's shared and are granted it; or "memory"
quota = "256MiB"                       # across every app writing it
scope = "node"                         # or "cluster": replicated on the HA pair (below)
read_concurrency = false               # memory buckets: reads without a lock (as the manifest's)
publish_ms = 100                       # published: checked for changes this often, each change's snapshot passed to native apps that read it (below); unset: not published
```

A deploy is refused if the manifest lists a shared bucket the node does not configure.

A published bucket (`publish_ms`) is for data many native instances read and few write. Every `publish_ms` the node looks for changes, and after each it reads the whole bucket into a snapshot in a sealed memfd and passes it to every native instance that lists the bucket, before `init` and between callbacks. The instance answers `get`, `get_many` and `exists` from it without asking the node: about 0.1 to 0.4 µs a read, against 5 to 7 µs as a request (BASELINE.md, 2026-11-01). Its reads may be up to `publish_ms` plus a snapshot's build behind the bucket, except the instance's own writes: after one, its reads go to the node until a snapshot holds it. Scans, revisions, watches and writes stay requests. Each change rebuilds the whole snapshot, so a bucket written often costs a rebuild every interval; the snapshot's memory is the node's.

Bucket names here follow the manifest's rule: lowercase letters, digits, `-` and `_`, starting with a letter or digit.

A `cluster` bucket is kept whole on both nodes of an HA pair: `durability = "disk"`, on a node with `[failover]` and `arbiter = "witness"`, configured alike on both nodes. A write from either node commits on the primary once the standby has it on disk (or, with the standby gone, once the witness has recorded it out of date) and returns then; reads and watches use the node's own copy, which may trail the primary slightly, and `bulkhead:watch`'s `get-linearizable` reads through the primary. Without a primary holding its lease, writes fail (`unavailable` from `bulkhead:watch`). A bucket that changes scope starts empty. `bulkhead failover` shows where the log stands.

`[extensions."<package>"]` takes one table, Modbus's; a table for any other package refuses the start. `[extensions."bulkhead-modbus:modbus"]` configures Modbus TCP, which runs in drivers the node starts (ROADMAP DA5; `crates/bulkhead-modbus`, installed beside the runner or named by `[native] modbus` and `modbus_server`):

```toml
[extensions."bulkhead-modbus:modbus".devices.pump-1]
address = "10.0.0.5:502"
unit = 1                               # default 1
poll_ms = 1000                         # default 1000
timeout_ms = 1000                      # connect and per request; default 1000
full_every_ms = 60000                  # optional integrity scan: every point, changed or not
deliver_to = "points"                  # the app each scan's changes are cast to
primary_only = false                   # poll only while the node runs singletons (an HA pair's primary)
holding = [{ start = 0, count = 10 }]  # also input, coils, discrete

# A typed value from polled registers (ROADMAP DA5b), sent in updates'
# `tags` in place of its registers' raw points.
[extensions."bulkhead-modbus:modbus".devices.pump-1.tags.flow]
table = "holding"                      # holding, input, coil or discrete
address = 4                            # its first register, or its bit's address
type = "f32"                           # u16 (registers' default), i16, u32, i32, f32, u64, i64, f64, bool (bits' default)
order = "cdab"                         # 32- and 64-bit: abcd (default, big-endian), cdab, badc, dcba
scale = 0.1                            # value = raw * scale + offset; default 1
offset = 0.0                           # default 0
deadband = 0.5                         # send only when it moved by this from the value last sent; default 0, every change
# bit = 3                              # with type = "bool" on a register: one of its bits, 0 to 15
```

A tag's registers must lie in one of the device's polled ranges, and two tags share no register (bit tags may share one). An integer type without `scale` or `offset` arrives as an integer, anything else as a float; GUEST_FORMATS.md, "Modbus updates", has the format. An app writes a tag in its units with `client::write_tag(device, tag, value)` (`client#write-tag`, ROADMAP DA5c), checked as a write to the device (the manifest's `write`): the driver applies the inverse of `scale` and `offset`, rounds for an integer type, refuses a value outside the type's range, and writes the registers in the tag's `order`. A bit of a holding register is written with Mask Write Register (function 22), applied by the device at once, so the register's other bits stay; a device without the function answers exception 1. Tags on input registers and discrete inputs are read only. A table entry that breaks a rule refuses the driver's start, naming the tag.

Devices are polled by the driver `bulkhead-modbus`, over connections the node opens to each `address` alone. With `primary_only = true`, a device is polled instead by `bulkhead-modbus-primary`, run as a singleton: on an HA pair the primary alone runs it, while its lease holds, and a `cluster` bucket carries the table to the standby; apps' reads and writes through the `client` interface reach it through the primary's driver. The first poll after a node becomes primary sends every point. A node without `[failover]` always runs it.

```toml
[extensions."bulkhead-modbus:modbus".server]
listen = "0.0.0.0:5020"
deliver_to = "points"                  # masters' writes
holding = 100                          # table sizes from address 0; also input, coils, discrete
allow = ["10.20.0.0/24"]               # masters allowed (addresses or networks); default loopback only
max_connections = 32                   # default 32: masters connected at once; more are closed on accept
```

The server runs in the driver `bulkhead-modbus-server`, on the port the node binds. Modbus has no authentication: any master that can connect reads and writes the served tables. A master whose address is not in `allow` is refused; list the SCADA network, and bind `listen` to the interface that reaches it.

Apps declare which devices they may read or write, and whether they set the served tables, and the operator grants the package:

```toml
[appserver.capabilities.extensions."bulkhead-modbus:modbus"]
read = ["pump-1"]
write = ["pump-1"]                     # writing implies reading
serve = true
```

The operator policy (`policy`). Grants add up: the defaults, plus the app's own entry, plus the entry of each signer whose key verified the bundle.

```toml
[defaults]
grant = ["bulkhead:logging", "bulkhead:config"]

[apps.orders]
grant = ["bulkhead:keyvalue", "bulkhead:files"]
buckets = ["points"]                   # shared buckets; needs bulkhead:keyvalue granted too
secrets = ["db-password"]              # secrets; needs bulkhead:secrets granted too
datasources = ["main"]                 # SQL datasources; needs bulkhead:sql granted too

[signers.payments-team]
key = "RWQ..."
grant = ["bulkhead:keyvalue"]
```

A `grant` list takes the Modbus package (`"bulkhead-modbus:modbus"`) as well as capability keys. `bulkhead:unconfined` (the manifest's `unconfined`, ROADMAP AP4) and `bulkhead:own-sockets` (`own` sockets, AP2) are granted in an app's own entry only: policy that grants either in `[defaults]` or a `[signers.*]` entry is refused. Policy grants or withholds whole capabilities, and each shared bucket by name (`buckets`, in any entry). A deploy reports shared buckets as `bucket:<name>` under `granted` or `denied`; opening a denied one returns `access-denied`. Other scopes an app requests (its own buckets, preopens) are used as written; narrowing them by policy is not supported.
