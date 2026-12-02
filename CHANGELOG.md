# Changelog

All notable changes are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- redb 5 (disk buckets and the replicated log). The file format Bulkhead
  uses is unchanged: a node's existing `kv/` file opens as it is, and the
  build before, on redb 4, still opens and writes a file redb 5 has written
  to, compaction included (OPERATIONS.md). redb 5's new encoding of
  `Option` strings and booleans does not apply: Bulkhead's tables hold only
  strings, bytes and integers. Also syn 3 (the SDK's macros), rstest 0.29,
  scc 3.9, hickory-resolver 0.26.4, landlock 0.4.8 and wat 1.264.
- The node keeps freed memory too (ROADMAP PF1b): `bulkhead node` sets
  glibc's mmap threshold to 4 MiB and its trim threshold to 8 MiB at start,
  so its resident memory stays nearer its peak use and a 1 MiB body
  between instances takes a third less time and CPU on a Raspberry Pi 5
  (BASELINE.md, 2026-11-24). `MALLOC_MMAP_THRESHOLD_`,
  `MALLOC_TRIM_THRESHOLD_` or a `GLIBC_TUNABLES` threshold in the node's
  environment is left as set.
- Large messages cost less (ROADMAP PF1): through the ingress driver a
  1 MiB request takes half the CPU and less than half the time on 16
  cores (a quarter less on a Raspberry Pi 5), and 64 KiB requests 12 to
  15% less CPU (BASELINE.md, 2026-11-24). Every native app on Linux with glibc now keeps freed memory
  for reuse (mmap and trim thresholds at 32 MiB), so its resident memory
  stays near its peak use; frames are encoded into buffers sized for their
  body and read without zeroing; the SDK's `http::Request` and `Response`
  encode without copying the body (same bytes), and
  `Response::from_reply_owned` takes a reply without copying it; the rest
  of a frame is read spinning first, whatever the idle hint; and a
  `sender_async` thread queues what does not fit in its ring instead of
  blocking every task on the thread until the node reads it, waking for
  room through its door where the node says it supports that (a
  `features` word in the channel's header).
- Worker threads in the SQL and egress drivers (ROADMAP DA3b, DA4b):
  `[datasources.<name>] threads` and `[egress] threads`, each thread with
  a runtime, a sender channel and a pool of its own (SQL's a share of
  `pool_size`), a request going to the one with the fewest in flight.
  The default is a quarter of the machine's cores, 1 to 4: on 16 cores
  four threads gave 31% more SQL statements and 2 to 19% more egress
  requests from 16 instances at once, while on a Raspberry Pi 5 more than
  one cost more than they gained (BASELINE.md, 2026-11-23). Each is a
  sender channel under `[limits] senders_max`, which node config checks.
  The SQL driver's counters reach the metrics once a second.
- A traced call costs 4 to 8 µs more than an untraced one, not 15 to
  27 µs (ROADMAP O1b): `Trace`'s hex formatting writes one string
  instead of a `format!` for each byte. In `native_cost`, the test fixture
  formatting every call's `traceparent` with it pushed the callback past
  the node's spin. What is left is the CBOR frame a traced message takes.
- `scripts/overnight.sh`: baselines in rounds on an idle machine and a
  test machine at once (BASELINE.md, 2026-11-23).
- HTTP/2 in the ingress driver (ROADMAP DA2b): offered by ALPN on every
  TLS listener (`h2`, then `http/1.1`), `http2 = false` in
  `[http.<name>]` to turn it off; plain listeners stay HTTP/1.1. Each
  stream is a request as over HTTP/1.1; `max_streams` (default 100)
  bounds streams per connection, with hyper's rapid-reset limits and
  keep-alive pings at the header timeout. OCSP stapling is dropped from
  the plan: CAs are winding OCSP down.
- Own sockets (ROADMAP AP2; MANIFEST.md, "Own sockets"): an app whose
  library opens its own sockets (a Kafka, AMQP or MQTT client) can keep
  the runner's fences with `own = true` in `bulkhead:sockets`. Its TCP and
  UDP sockets are held by the kernel to the rules in the privileged
  helper's own configuration (`own_sockets`, `own_connect.<app>`,
  `own_bind.<app>`, `own_listen`), which the manifest's must match: on
  Linux cgroup BPF programs the helper attaches at its start, with
  Landlock's TCP ports and a seccomp filter on socket types in the runner;
  on FreeBSD ipfw rules on the instance's jail (`ipfw_rules`), capability
  mode off. Consent as for `unconfined`: policy grants
  `bulkhead:own-sockets` by name, node config sets `[native]
  allow_own_sockets` (needs `[priv]`), and the helper lists the app.
  `bulkhead list` marks such an app `(own sockets)`; the gauge
  `bulkhead_own_sockets_apps` counts them. What arrives is held to the
  same rules as for node-made sockets (ROADMAP AP2b): unless the app may
  listen, UDP only from its `connect` rules (Linux: a `cgroup_skb` ingress
  program, which also drops IPv6 with extension headers; FreeBSD: ipfw
  `in jail` rules). `bind` and `listen` on FreeBSD are ROADMAP AP2c.
- Trace context across calls and nodes (ROADMAP O1; OBSERVABILITY.md,
  "Traces"): a message's envelope may carry a W3C trace id and span id.
  The HTTP ingress starts a trace from a client's sampled `traceparent`
  (unless `[tracing] accept_traceparent = false`) or for
  `[tracing] sample_rate` of the other requests (0 by default), and
  `bulkhead call --trace` starts one (`?trace=true`, printing its id).
  What a traced callback sends joins its trace by itself; an app's own
  threads and drivers set `Envelope::trace`. Log records written in a
  traced callback carry its id (`LogLine::trace`), and `bulkhead logs
  --trace ID` filters by it (`?trace=`). The egress driver sends
  `traceparent` for a traced request unless `[egress] traceparent =
  false`. A traced message travels as a CBOR frame; untraced ones encode
  as before, so the native protocol stays at version 14 and a peer node
  one release older ignores the trace.
- A wedged node is restarted (ROADMAP B6): under the privileged helper the
  node tells the helper it is alive every 5 s, and the helper kills one
  silent past its `node_watchdog_s` (30 s by default, `0` never) and
  exits for the service manager to start it again; under systemd the
  helper also sends `WATCHDOG=1` (the unit sets `WatchdogSec=60`,
  `NotifyAccess=main`), and a node without the helper sends it itself.
  The FreeBSD rc script runs the helper under `daemon -r` (restarted 2 s
  after it exits), the supervisor's pid in `/var/run/bulkhead.pid` and
  the helper's in `/var/run/bulkhead-priv.pid`.
- A datasource's password file rewritten in place is read again for each
  new connection (ROADMAP DA3b): new connections log in with the new
  password, the driver still running, and those already open stay; a
  read that fails keeps the last password.
- Probes `group__join` (instance, group, outcome) and `group__publish`
  (sender, group, members reached) for process groups (OBSERVABILITY.md).
- HTTP egress refuses a host name that resolves into a private range
  (ROADMAP DA4b): node config's `[egress] deny`, by default 10.0.0.0/8,
  172.16.0.0/12, 192.168.0.0/16, 100.64.0.0/10 and fc00::/7, answered
  `destination-IP-prohibited` as loopback is; an address written in an
  allow entry is reached as before. A site whose apps reach internal
  services by name sets `deny` (or `deny = []`).
- HTTP egress through a proxy (`[egress] proxy = "http://host:port"`,
  ROADMAP DA4b): the node asks it for a tunnel (`CONNECT`) to each
  allowed destination and hands the tunnel to the driver; no proxy
  authentication yet.
- Client certificates for HTTP egress (`[egress.identities.<app>]`
  `cert`, `key`, ROADMAP DA4b): the app's driver presents them when a
  server asks; the files are bound read-only into the driver's root.
- `SIGHUP` and `bulkhead reload-tls` read egress's root certificates
  again (ROADMAP DA4b) and restart each egress driver whose roots
  changed, or that holds an identity (audit `egress_restarted`); a new
  CA no longer needs a node restart.
- An upgrade snapshots each of the app's ZFS volumes first (ROADMAP ZV3),
  as `@upgrade`, replacing the last upgrade's (audit `volume_snapshot`);
  `bulkhead volume rollback APP VOLUME` (`POST
  /v1/volumes/{app}/{volume}/rollback`, audit `volume_rolled_back`)
  returns a volume to it, losing what either version wrote since, only
  while the app is stopped. Nothing rolls back by itself: a rolling or
  blue-green upgrade runs both versions on the volume. `bulkhead volume
  list` shows the snapshot's age. A volume full when the snapshot was
  taken can refer to a few KiB past its quota, and its rollback is
  refused saying so.
- ZFS volumes' use as metrics (ROADMAP ZV2): `bulkhead_volume_referenced_bytes`
  (what the quota counts), `bulkhead_volume_used_bytes` (with snapshots)
  and `bulkhead_volume_quota_bytes`, labelled `app` and `volume`, read
  from the privileged helper every 30 s and after each deploy or destroy.
  `bulkhead volume list` shows what the quota counts as `USED`, and the
  use with snapshots beside it.
- ZFS volumes (ROADMAP ZV1, spike S35): with `[priv]` and node config's
  `[volumes.zfs]` (`parent`, `max_quota`), a manifest volume that
  `[volumes]` does not name is the app's own dataset,
  `PARENT/APP/VOLUME`, made by the privileged helper on deploy through
  the `zfs` command, with the manifest's `quota` as its `refquota`
  (required; a write past it fails with `EDQUOT`) and `exec`, `setuid`
  and `devices` off; an upgrade changes the quota (not below what the
  volume holds). The helper's configuration names the same parent
  (`zfs_parent`, `zfs_max_quota`, `zfs`), and the node refuses to start
  when the two differ. An undeploy keeps a volume; `bulkhead volume list`
  shows them and `bulkhead volume destroy APP VOLUME` removes one once
  its app is undeployed and none of its instances runs (`GET
  /v1/volumes`, `DELETE /v1/volumes/{app}/{volume}`, audit
  `volume_destroyed`). A `quota` on a directory volume is now refused at
  deploy rather than by manifest validation. Under the systemd unit a
  volume made while the helper runs is mounted in the helper's mount
  namespace only, until the host mounts it too (OPERATIONS.md).
- A certificate or key replaced by rename (certbot's renewals, with
  `cert` and `key` pointing into `live/`) is now served (ROADMAP DA2b):
  the node keeps each file's identity and, on SIGHUP, `bulkhead
  reload-tls` and every `tls_reload_s`, restarts the HTTP ingress driver
  when one changed, dropping the connections in flight (audit
  `ingress_restarted`). A file rewritten in place is reloaded as before.
- Client certificates on an HTTPS listener (ROADMAP DA2b): `[http.<name>]
  client_ca` (the CAs, PEM) and `client_auth = "required"` (the default)
  or `"optional"`, verified by the ingress driver with rustls's WebPKI
  verifier; the app gets `client_cert` (`sha256`, `der`) in the request
  (`bulkhead_sdk::http::ClientCert`, GUEST_FORMATS.md).
- The HTTP ingress driver runs under a narrower seccomp list than other
  apps (ROADMAP DA2b): the runner's `--profile ingress`
  (`DriverProfile::seccomp_profile`) leaves out starting and waiting for
  processes, every call that writes or changes files, and copies between
  descriptors. Linux only; FreeBSD's Capsicum is unchanged. It first left
  out socket pairs too, which crashed the driver at its start
  (`crashed: syscall 53`) wherever it was built beside the node: cargo
  then gives tokio its `signal` feature, whose driver makes an `AF_UNIX`
  pair (found by `scripts/priv-e2e-systemd.sh` on the Ubuntu VM,
  2026-11-21).
- `bulkhead list` shows the node's own drivers after the deployed apps,
  marked `built-in`, and `bulkhead status` shows a driver too and an
  app's HTTP routes (ROADMAP DA2b). The API lists them only when asked
  (`GET /v1/apps?built_in=true`, `Client::list_all`), so `GET /v1/apps`
  is as before; `AppSummary` gains `built_in`, `AppDetail` `routes`.
- `bulkhead-runner` is a crate of its own (ROADMAP CR1): build it with
  `cargo build --release -p bulkhead-runner` (was `-p bulkhead-native
  --bin bulkhead-runner`). `bulkhead-native` is the protocol, the channel
  and the app API, with no `runner` feature and no sandbox crates;
  `scripts/check.sh deps` fails if the runner, Landlock, seccompiler or
  rustbridge's consumer appear in the node's, the SDK's or
  `bulkhead-native`'s tree.
- A DR node apart from the witness can be activated and failed back
  (ROADMAP DR4b): `[dr] witness = N` on it and `[witness] dr = M` on the
  witness. The witness stays the one authority: the DR node sends it its
  intent every poll (`DrAsk`: the state, a fence, a hand-back, cluster
  protocol version 10's new failover messages with `DrState`) and leads
  only while the witness's answer says it promoted it, so a lost answer or
  a restart of either recovers at the next one. Without the witness's word
  in 25 s an activation is not confirmed and nothing runs at site 2; a
  failback stays frozen, its apps stopped, and goes on asking (audit
  `dr_failback_unconfirmed`). A fence names the operator's activation, so
  one still in flight after the witness abandoned it (site 1 heard)
  starts no new one. Checked with TLC (`DrFailover.tla`'s `DrApart`). `bulkhead-soak dr --apart` drills it with a fourth node.
- `bulkhead dr activate` is refused while the DR node does not hold the
  primary's deployments: none yet, still fetching them, or the latest
  refused (ROADMAP DR3b). `--allow-missing-apps` activates anyway, running
  what it holds, and the answer says what is missing; it also names held
  apps that would not start there. DR5's first drill had activated a DR
  node holding none of the pair's apps.
- Snapshot and bundle chunks to and from a DR node are 256 KiB (were
  1 MiB), and a reseed asks for 1 MiB of entries at once (was 4 MiB);
  a bundle chunk is asked again after 60 s, twice, then the fetch waits
  for the next round (was 10 s, three times). Spike S43
  (`spikes/s43/README.md`): over DR5's drill's WAN the rate is the same
  for any chunk size, and everything else between the two nodes, the DR
  node's entries among it, waited 23 s behind a 1 MiB chunk and waits 6 s
  behind 256 KiB.
- The DR node, and a site-1 node reseeding from an active one, ask again
  for a batch of entries as for a snapshot chunk (ROADMAP DR3b): only when
  the session with the node changes, or after 60 s. A batch (up to 1 MiB
  by default, then 4 MiB for a reseed) was asked again after 2 s, and over a
  slow WAN the copies queued as chunks' had. Until a node has answered on
  a session it is sent only probes, asked again after the short timeout,
  so an ask sent before the two nodes heard each other costs no wait.
  A DR node handing back drops the snapshots it kept for the reseeds
  (it kept them until its next activation).
  `bulkhead-soak dr --writes-only` writes through site 1 for the whole
  run, with no cycles, `--slow-writes` writes a twentieth as often, and
  the drill notes the DR copy's size each minute, beside its memory.
- A disaster-recovery drill (ROADMAP DR5): `bulkhead-soak dr` and
  `scripts/soak.sh --only dr` (`--dr-minutes`, and in the default set).
  The pair and its witness, also the DR node, with 50 ms (and up to
  20 ms more) of delay and 5% loss each way on the WAN between them
  (the proxy's new `Mode::Wan`) and cuts now and then, run cycles: writes
  through site 1 (an activation asked meanwhile must be refused), site 1
  killed while writing, activation, writes at site 2, site 1 back and
  reseeding, failback to a pair node chosen at random. It fails when the
  singleton runs on two nodes at once (all three asked a few times a
  second), a write acknowledged longer ago than the lag the DR node
  reported is not in its copy, a pair node lacks a write after failback,
  or a refused write appears. Also tutorial chapter 7,
  `examples/tutorial/07-disaster-recovery.sh`, the same drill by hand.
  The drill's first hour found reseeds slowing as the bucket grew, until
  one missed the drill's two minutes after 30 cycles: a snapshot chunk
  not answered within two seconds was asked for again, and over the
  lossy WAN, where a 1 MiB chunk takes 10 to 20 s, the copies queued
  faster than they went, ahead of the answers after them. Frames between
  two nodes go on one ordered stream, so an ask is lost only when the
  session ends: a chunk is now asked again when the session with the node
  asked changes, or after 60 s (`ship::CHUNK_TIMEOUT`), on a reseeding
  pair node and on the DR node taking a snapshot from the pair. A
  reseeding node first sends a probe (an ask for no entries) every two
  seconds until the DR node answers on the session, since an ask sent
  before the two have heard each other is dropped with no change of
  session to tell. The active DR node also keeps a snapshot for each pair
  node, so two reseeding at once never start each other's over. The
  drill waits a second after killing site 1 before it activates: asked
  within the WAN's delay, an activation met a renewal still in flight
  and was abandoned, as the witness is meant to.

- Failing back from the active disaster-recovery node (ROADMAP DR4,
  second part). A pair node told by the witness that the DR node is
  active (`FailoverMsg::DrActive`, in cluster protocol version 10,
  unreleased) marks its replicated copy stale on disk and reseeds it
  from a full snapshot of the DR node's, then the entries after it
  (decided with the user on 2026-11-19: a snapshot, so whatever it
  committed after the DR node's point goes, its commit index included);
  a restart reseeds again. While stale it is `down` and serves no
  replicated reads or writes (S38's `StaleInert`). `bulkhead dr failback --to N` on the DR node stops
  its apps, takes no more writes, waits until both pair nodes hold its
  last entry (`--wait-s`), then the witness promotes N at a new epoch,
  its partner rejoins it as standby, and the DR node holds the apps and
  pulls its copy again; refused, with the apps started again, if a pair
  node is behind. `bulkhead failover` shows `stale:` on a reseeding node
  (`ReplicationInfo::stale`, `reseeded`), `bulkhead dr` each pair node's
  progress (`DrInfo::reseeded`); audit records `dr_failback_asked` and
  `dr_failback`; `Runtime::dr_failback` and `FailbackRefused` in
  `bulkhead-host`. Deployments are not carried back.

- Activating the disaster-recovery node (ROADMAP DR4, first part), with
  operator fencing as decided with the user on 2026-11-19 (spike S38):
  `bulkhead dr activate --site-1-down`, on a DR node that is also the
  pair's witness (a DR node of its own refuses; DR4b). The witness
  renews and grants nothing, waits out the pair's lease as it last saw
  it renewed, and grants this node a new epoch, kept on disk; a site-1
  node heard meanwhile abandons the activation. The node then leads the
  replicated buckets from its copy (writes commit at once, linearizable
  reads are served) and starts the pair's apps it holds, singletons
  included; both survive a restart. A site-1 node that comes back is
  fenced by the epoch rules alone and stays `down`. `bulkhead dr` shows
  `active: epoch N` (`DrInfo::active_epoch`); audit records
  `dr_activate_asked` and `dr_activate`; `Runtime::dr_activate` and
  `Runtime::dr_active` in `bulkhead-host`.

- A failover pair across systems (ROADMAP FB5): `scripts/vm-pair.sh`
  runs node 1 on a Linux VM and node 2 on a FreeBSD VM, with the witness
  on the host and a serial line between the guests (each VM's second
  serial port, joined on the host; OPERATIONS.md, "A serial line between
  two VMs"). It checks that the serial path alone keeps the standby from
  taking over while the network between them is cut, that with both cut
  the witness keeps one runner, a takeover by the FreeBSD node after the
  Linux node is killed, and a switchover back; all passed on 2026-11-17.

- The probes under DTrace on FreeBSD: `examples/tracing/d/` holds D
  scripts showing what the bpftrace ones do, and the tracing demo prints
  the commands for the system it runs on. `bulkhead node` logs `probes
  not registered` at startup when its probes could not be handed to the
  system's tracer (on FreeBSD: DTrace not loaded yet, or
  `/dev/dtrace/helper` not open to the node's user); a tracer then sees
  none until the node restarts.

- The tutorial and the failover demo time with bash's `EPOCHREALTIME`
  instead of GNU date's `%N`, and chapter 4 finds Postgres's programs on
  the `PATH` where they are not under `/usr/lib/postgresql`, so every
  chapter runs on FreeBSD. The tutorial also builds `bulkhead-ingress`,
  which every chapter's HTTP listener has needed since the ingress became
  a driver (DA2); without an earlier build of it, node 1 did not start.

- The scada soak runs on FreeBSD (ROADMAP FB4): its memory sampler
  finds the nodes and their resident memory through `ps` there, as
  `/proc` is Linux's. An hour on the FreeBSD VM passed on 2026-11-16.

### Removed

- `supervision.children` (ROADMAP AP3): an app's root supervisor no
  longer starts instances of other deployed apps, as supervision is flat;
  it runs the app's own instances only, and `dependencies` orders apps'
  starts and stops. The manifest key is refused as an unknown field, so
  a stored deployment whose manifest used it no longer loads (no example
  did). Under `simple_one_for_one` the app itself is the pool's template:
  `supervision.children[0]` is no longer needed, and the pool's instances
  are named `instance-1` to `instance-<count>`, as under the other
  strategies (they took the template's id). Blue-green upgrades lose the
  check for other apps' children, which can no longer be declared.
- CPU limits per instance (ROADMAP PS6b, decided 2026-11-19; PS6 above
  added them). The cgroup `cpu` controller cost every call from the host
  2.4 to 3.3 µs on a Raspberry Pi 5 (about 21 µs against 18 µs), a fifth
  of the calls in flight and 3 to 5 µs of the node's CPU per call, on
  every instance whether a limit was set or not (ROADMAP PS1c,
  BASELINE.md, 2026-11-19); its throttling is abrupt, a quota per 100 ms
  period, and FreeBSD's `pcpu` coarser. Neither the helper nor
  `[native] cgroup` enables the `cpu` controller any more: an instance's
  cgroup has `memory` and `pids` only, and its FreeBSD jail no `pcpu`
  rule. The manifest's `limits.cpu`, node config's `[limits] cpu` and
  `priv.conf`'s `cpu_max` are refused as unknown keys;
  `bulkhead_bundle::manifest::Millicores`, the helper's
  `Spawn::cpu_millis` (the wire frame changes; node and helper ship
  together), `InstanceSpec::cpu_millis`, `NativeConfig::cpu` and the
  `cpu:` line of `bulkhead status` are gone. CPU limits are parked as an
  optional, later requirement (ROADMAP, Parked).

### Fixed

- A native app's request over the 17 MiB frame limit (a `set_many` of
  more than about 16 MiB, a call with an 18 MiB body) no longer ends its
  instance with `protocol: frame of ... bytes is over ...`: the app's
  side refuses it before sending, with an error of the request's own
  type (`CallError::TooLarge`, `CastError::TooLarge`, `KvError::Other`,
  `SqlError::TooLarge`, ...), on the callback thread and on sender
  channels alike; a reply over the limit is dropped with a warning. An
  answer over the limit (a `get_many` of more than about 16 MiB of
  values) is refused by the node the same way, with `KvError::Other`
  for keyvalue, and logged at `warn`; a scan's page already stops at
  1 MiB.
- The CLI no longer panics when its output's reader has gone
  (`bulkhead ps | head -n 1`, `bulkhead logs -f app | grep -q ...`):
  it ends quietly with status 0, as Unix tools do on `EPIPE`.
- A restarted HTTP ingress driver (a crash, or a certificate replaced by
  rename, ROADMAP DA2b) answered `404 no route` to the first requests,
  those queued while it restarted among them, until the node's route
  table reached it. It now accepts no connection before the table, which
  the node sends just after its start; connections wait in the listen
  queue meanwhile. Found by `bulkhead-ingress`'s restart test.
- `bulkhead log-level <app> debug` (or `trace`) showed nothing more in
  `bulkhead logs`: `RUST_LOG`'s filter (default `info`) applied to the
  node's log ring as well as to stderr, so an app's records below `info`
  were dropped before the ring. It now filters stderr only; the ring
  keeps apps' records at each app's own level, which the host already
  applies. Found by the app tutorial's chapter 3.
- The privileged helper's root tests on FreeBSD no longer fail now and
  then (ROADMAP "Test timing", found in DA4, 2026-11-15). Two causes,
  both in the tests: each test's helper redefined the same devfs ruleset
  at its start (`delset`, then the rules), hiding `/dev/null` from
  another helper's new jail for a moment (`stdin: No such file or
  directory`), so each now has a ruleset of its own; and the
  `pids_max` test's threads ran into the jail's `vmemoryuse` before its
  `nthr`, where FreeBSD's jemalloc faults (SIGSEGV) as a new thread
  cannot map an arena, so that instance has room for them. 25 runs of
  the suite four at a time and 5 one at a time pass on the FreeBSD VM.
  And `share____writable____top_only_the_apps` no longer fails for a
  user whose group number differs from its user's (the Raspberry Pi 5's).

- The soak's failover check reported a false overlap (found by FB4's
  first hour on FreeBSD): when a node's lease lapsed during a run and
  came back without the gate stopping it, a callback cut off at the end
  of the resumed run stretched the run before the lapse to the cut, so
  it seemed to run on while its watchdog had already killed it. A
  cut-off now extends only the run it ends; one logged while a run is
  still open past its lease's bound extends that run (it had been
  dropped, which shortened the run). `bulkhead-soak check` over the
  failed run's directory finds no overlap.

- `scripts/check.sh cross` (and a CI job of the same name) compiles the
  workspace for FreeBSD on x86-64 and aarch64. With no bare-metal
  FreeBSD machine (2026-11-16), FreeBSD is first-class in function and
  not measured: its soaks run on its VM, BASELINE.md stays Linux, and
  `freebsd-aarch64` is compiled but not run (ROADMAP Goals, FB4, FB5).

- A fuzz target for the node's reader of a native app's ring
  (`ring_reader`, ROADMAP T1b): raw stores to the ring's positions and
  data against `Ring::read`, then the node's frame splitter, now a pure
  function (`bulkhead-host`'s `native/link.rs`, `next_frame`). Its first
  run found `Ring::read` and `Ring::write` adding to a position the
  other side may have stored near `u64::MAX`, which panicked where
  overflow checks are on; both now wrap, as `queued` already
  subtracted. The fuzz crate's own lock moves to rustbridge 356f700, so
  its targets build again (they had not since FB6), and the nightly fuzz
  job also runs `priv_request`, which it had left out.

- `unsafe` kept where it is (ROADMAP CR2): every crate without unsafe
  code has `#![forbid(unsafe_code)]` in its `lib.rs` and `main.rs` (21
  crates, the fixtures included), and `undocumented_unsafe_blocks` is
  `deny` rather than `warn`. The runner's lease watchdog kills and reaps
  the app through rustix rather than `libc`, and the channel's ring copy
  documents why an app writing the ring during the copy can only tear
  the bytes the node decodes from its own copy.

- Without the privileged helper, what a native instance forked ends
  with it (ROADMAP PS7): the node writes the instance's own cgroup's
  `cgroup.kill` with `[native] cgroup`, else sends `SIGKILL` to its
  process group, on a kill and once more just after its own process
  ends. On Linux the runner's seccomp filter keeps a child in the group
  (`setsid` and `setpgid` are refused); on FreeBSD a child may call
  `setsid` in capability mode and escape, a gap SECURITY.md records
  (the helper's jail closes it). The native fixture's `forks` takes
  `term-proof`, and `setsid-child` tries to leave the group;
  `tests/native_processes.rs` covers both systems.

- A misbehaviour policy and quarantine (ROADMAP PS5). The node counts,
  per native instance, the refusals it answers (`access-denied` and
  messaging-ACL refusals together, from callbacks and sender channels;
  `bulkhead_host`'s `policy`) and, when set, its requests a second. Past
  node config's `[limits] refusals_max` (100) within
  `refusals_period_ms` (10 s), or the manifest's lower
  `limits.refusals_max`, it kills the instance,
  `crashed: policy(refusals)`; past `requests_per_sec` (none by
  default; the manifest may set one), `crashed: policy(rate)`. Metrics
  `bulkhead_refusals_total` and `bulkhead_policy_kills_total`. Each
  policy kill and protocol break is an audit record (`misbehaved`); at
  `quarantine_after` (3) within `quarantine_period_ms` (10 minutes) the
  node stops the app and quarantines it, kept in `state.json` across
  restarts and shown as `quarantined` by `list` and `status`, until
  `bulkhead start` (whose audit record says what it cleared). The
  native fixture gains `refuse`, `refuse-acl` and `requests`.

- CPU limits per instance (ROADMAP PS6). The manifest's `limits.cpu`
  takes cores (`0.5`, `2`; `bulkhead_bundle::manifest::Millicores`, kept
  as thousandths); node config's `[limits] cpu` is the value for apps
  that set none and the most one may ask for (the node's own drivers take
  no default). Enforced as the instance cgroup's `cpu.max` with
  `[native] cgroup` (whose instances now get the `cpu` controller) or the
  privileged helper on Linux, and as the jail's rctl `pcpu` rule under
  the helper on FreeBSD. The helper's `Spawn` carries `cpu_millis`, and
  its `priv.conf` takes an optional `cpu_max`, a ceiling that also
  applies to a spawn asking for none. A node that cannot enforce a limit
  runs the app, warns at each start, and `bulkhead status` shows
  `cpu: 0.5 cores, not enforced (needs [native] cgroup or [priv])`.
  Checked as root on the test VMs: an instance spinning at `cpu = 0.2`
  used 0.20 of a core on Linux and 0.27 to 0.33 over 8 s on FreeBSD
  (rctl throttles in bursts), and 1.00 without a limit.

- Under the privileged helper the node binds its low TCP ports through
  the helper (ROADMAP PS3b), so it holds no capabilities. Every TCP
  listener the node opens (`[http]`, `[admin]`, `[metrics]`,
  `[listeners]`, `[drivers.<app>.listeners]`, the Modbus server, an app's
  listener under `bulkhead:sockets`) goes through `bulkhead_host::bind_tcp`:
  the node binds it itself and, when the system refuses it the port and
  a helper started it, asks the helper (`PrivHelper::bind`, the existing
  `Request::Bind`), which binds only the ports in its `ports`; the node
  checks that what comes back is a TCP listener on that address. UDP
  stays the node's own bind: below 1024 under the helper it is refused,
  and `bind_udp` says the helper binds TCP ports only. The node warns at
  start if it holds capabilities under the helper (Linux). Checked as
  root on Ubuntu 26.04 and FreeBSD 15: two new root tests, and the e2e
  scripts serving on port 80, the systemd one checking the node's
  `CapEff` is zero. MANIFEST.md loses a sentence FB6 left stale
  (FreeBSD nodes deploy bundles since then).

- The privileged helper installs a seccomp allow-list of its own on
  Linux (ROADMAP PS1b), after `no_new_privs` and its capabilities, once
  the node runs (`bulkhead_priv::seccomp`, built with `seccompiler`, now
  a workspace dependency). Instances inherit it, so it covers the
  runner's list too (a unit test checks the runner's stays inside it);
  it refuses the rest, among them `open_by_handle_at`, `bpf`, kernel
  modules, `kexec`, the key calls, `perf_event_open`, `userfaultfd`, the
  new mount API, `setns` and `unshare`. A refused call ends the helper
  with `bulkhead-priv: system call N refused by the helper's seccomp
  filter` and status 159; `BULKHEAD_PRIV_SECCOMP_LOG=1` logs such calls
  and allows them, for a test machine. Checked as root on Ubuntu 26.04
  (x86-64): the helper's tests (a new one reads the filters from
  `/proc`), the conformance suite under the helper and
  `scripts/priv-e2e-systemd.sh`. Not yet checked on aarch64.

- CI runs the test suite on FreeBSD 15 (ROADMAP FB3, step 3): a
  `test (freebsd-15)` job runs `scripts/check.sh test` in a FreeBSD VM on
  GitHub's Linux runner (`vmactions/freebsd-vm` 1.6.0, pinned by commit),
  as an unprivileged user with Postgres installed; macOS leaves the test
  matrix, as it runs no native app. `scripts/check.sh test` runs the
  native conformance suite on FreeBSD too. The docs say where the suite
  runs (README.md, OPERATIONS.md's new "Systems", DESIGN.md, SECURITY.md),
  and CLAUDE.md the rule for test gates: a test that starts a native app
  runs on Linux and FreeBSD, asserting per system where they differ.

- Tests that start `bulkhead node` as a process (`board.rs` and others
  through `tests/common`'s `runner_config`) build `bulkhead-resolve`
  themselves: they relied on another test binary having built it, and
  failed on a clean target directory (recorded as a flake in ROADMAP on
  2026-11-15).

- The test suite runs on FreeBSD (ROADMAP FB3, steps 1 and 2): the
  native-app tests of `bulkhead-host`, `bulkhead-native` and `bulkhead`
  that were gated to Linux run on FreeBSD too, and pass on FreeBSD 15
  (`scripts/check.sh test`, the native conformance suite included).
  Linux-only still: plugins (FreeBSD's runner refuses them) and the
  node's `/proc` fence checks. Per-system assertions where FreeBSD
  differs: capability mode's refusals, `pgrep -P` for a runner's child,
  `memory_max` 48 MiB in exit criterion 4. MANIFEST.md notes that on
  FreeBSD `memory_max` counts the whole address space, about 17 MiB of
  which an app reserves at start, so a small one may keep an app from
  starting.

- Bundles for FreeBSD (ROADMAP FB6): `freebsd-x86_64` and
  `freebsd-aarch64` are native-process platforms (rustbridge's
  `experiment/wasm` branch at 356f700, `bulkhead_bundle::NATIVE_PLATFORMS`),
  so a FreeBSD node deploys bundles. A program's ELF `EI_OSABI` must match
  its platform's system (9, FreeBSD's brand, for FreeBSD; not 9 for
  Linux), so a Linux program filed under a FreeBSD platform, or the
  reverse, is refused by `bulkhead bundle` and at deploy. `bulkhead
  bundle --program` takes the FreeBSD platforms, and its messages and
  `NotNativePlatform`'s list all four. Checked on FreeBSD 15: a counter
  built there bundled, deployed to `bulkhead node` and called.

- `gate____start_fails_at_promotion____tried_again_until_it_starts`
  (`tests/failover.rs`) holds the node's promotion back until its
  witness starts, after `base` is stopped, instead of a 10-second
  window: under load on the 16-core machine and on every run on the
  Raspberry Pi 5 the node promoted first and `stop("base")` was refused.

- The `Extension` trait's removal documented (ROADMAP DA8, step 3):
  DESIGN.md (no service from outside the node; what stays of
  extensions), MANIFEST.md (`extensions` and `[extensions]` take Modbus's
  package alone), WRITING_APPS.md ("A service as an app"), SECURITY.md
  (the extension trust row and parser row), ARCHITECTURE.md,
  GLOSSARY.md, README.md and CLAUDE.md; ROADMAP: DA8 done, Next FB6.

- The `Extension` trait removed (ROADMAP DA8, steps 1 and 2): no code from
  outside Bulkhead runs in the node. Gone: `bulkhead_host::services`'
  `Extension`, `ExtensionApp`, `ExtensionNode`, `NativeCall`,
  `NativeCallError`, `NativeReply`, `StoreData`, `extension_ctx`,
  `reply` and `StartedExtensions`; `Runtime::with_extensions` and
  `start_extensions`; `Node::open_with` and `builtin_extensions`.
  `bulkhead::node::run` takes the configuration path alone.
  `capabilities.extensions."<package>"` and
  `bulkhead_sdk::extension::call` stay for the built-in Modbus package;
  a deploy or upgrade declaring any other package is refused (apps
  already deployed still load, and their calls answer
  `NoSuchExtension`), and node config's `[extensions]` takes Modbus's
  table alone. `examples/greeter` is now a service as an app: the
  `greeter` app with a client module, called by `greeted` under
  messaging ACLs (`tests/examples.rs`); its node binary is gone.

- Modbus outside the node, documented (ROADMAP DA5, step 6): DESIGN.md
  (Modbus as drivers; protocols from outside all moved), SECURITY.md
  (the drivers' trust row, the Modbus boundary, the parser row moved),
  OPERATIONS.md ("Modbus": installing the drivers, the singleton, the
  server's port, the `modbus` feature gone), MANIFEST.md,
  GUEST_FORMATS.md, WRITING_APPS.md, ARCHITECTURE.md, GLOSSARY.md,
  README.md and CLAUDE.md; ROADMAP: DA5 done, DA5b for what it left,
  CR1's Modbus part done, Phase 7's exit met, Next DA8.

- Modbus measured (ROADMAP DA5, step 5): `modbus_load`, the native
  successor of the WebAssembly-era harness (`bulkhead-modbus`'s example),
  counting updates from the node's counters; before (the in-node
  extension) and after on the 16-core machine and the Pi
  (`docs/BASELINE.md`, 2026-11-15).

- Modbus on Linux and FreeBSD (ROADMAP DA5, step 4): the drivers' tests
  pass on both VMs; a helper test runs the devices' driver and the
  server's under users of their own, polling a device over the node's
  connection and answering a master on the node's listener;
  `scripts/priv-e2e-systemd.sh` polls a fake device and checks with
  `strace` that the node makes the device's connection and the driver
  none.

- Modbus runs outside the node (ROADMAP DA5, steps 2 and 3):
  `bulkhead-modbus` is now two driver programs the node starts from the
  unchanged `[extensions."bulkhead-modbus:modbus"]`: `bulkhead-modbus`
  polls the devices over connections the node opens to their configured
  addresses alone, `bulkhead-modbus-primary` (the same program, placed
  as a singleton, tried first with no devices) polls `primary_only`
  ones only while the node holds the failover lease, and
  `bulkhead-modbus-server` serves masters on the port the node binds and
  passes. Updates are cast to `deliver_to` apps with the new
  `Request::CastApp` (routed as before), and pass those apps'
  `accept_from` (`DriverProfile.delivers`); apps' calls are checked by
  the node and forwarded. Apps, manifests and `bulkhead-modbus-client`
  are unchanged. **Install `bulkhead-modbus` and
  `bulkhead-modbus-server` with the node where Modbus is configured**
  (beside the runner, or `[native] modbus` and `modbus_server`). The
  node's `modbus` cargo feature is removed: no Modbus crate is linked
  into the node (`scripts/check.sh deps`). The node no longer logs
  "modbus polling paused/resumed": the singleton driver runs or does
  not.

- Modbus out of the node, the node's side (ROADMAP DA5, step 1):
  `DriverProfile.endpoints`, where the node connects a driver by host
  and port (`Request::ConnectTo`) and nowhere else; `services::modbus`,
  which checks apps' `bulkhead-modbus:modbus` calls as the extension did
  (the grant, `read`, `write`, `serve`, a known device, the server
  running), answers its refusals itself in the same shapes, and forwards
  the rest to the Modbus drivers (`RuntimeConfig.modbus`; schema
  `bulkhead/modbus`); nothing uses it yet. The names `bulkhead-modbus`,
  `bulkhead-modbus-primary` and `bulkhead-modbus-server` are reserved
  for bundles and `[drivers.<app>]`.

- HTTP egress documented (ROADMAP DA4, step 6): DESIGN.md ("HTTP
  egress"), SECURITY.md (the egress driver's trust, its boundary, the
  parser row moved), OPERATIONS.md ("HTTP egress": installing it, a
  driver per app, roots, `max_response_body`, the name limit),
  MANIFEST.md, WRITING_APPS.md, OBSERVABILITY.md
  (`bulkhead_egress_connections_total`), ARCHITECTURE.md, GLOSSARY.md,
  README.md and CLAUDE.md. ROADMAP: DA4 done, DA4b for what it left,
  CR1's egress part done, Next DA5.

- HTTP egress measured (ROADMAP DA4, step 5): the new
  `bulkhead-host` example `egress_cost` (the SDK fixture's `fetch`
  against a local server, HTTP and HTTPS, one at a time and 16 instances
  at once, and a 1 MiB body; the driver's resident memory) before and
  after on the 16-core machine and the Pi (`docs/BASELINE.md`,
  2026-11-15).

- HTTP egress on Linux and FreeBSD (ROADMAP DA4, step 4): the egress
  tests run on FreeBSD too; a helper test runs an app's egress driver
  under a user of its own; `scripts/priv-e2e-systemd.sh` deploys an app
  allowed one server and checks with `strace` that the node, not the
  driver, connects, and finds the board's user by its cgroup (the node's
  drivers now take the first users).

- HTTP egress runs outside the node (ROADMAP DA4, step 3): for each app
  granted `bulkhead:http-egress` with an `allow` list, the node starts
  `bulkhead-egress` as the app `bulkhead-egress-<app>` (beside the runner,
  or the new `[native] egress`) before the app, with one instance, the
  supervisor that never gives up and messages from itself alone, and
  removes it after the app stops; upgrades keep it, and one that adds
  egress starts it. `bulkhead:http-egress` keeps its checks in the node
  (the grant, `allow`, `methods`, forbidden headers, `max_concurrent`)
  and forwards each request it allows to the app's driver, holding the
  permit until it answers; the driver's connections are the node's
  (`Request::ConnectTo`). The apps' interface is unchanged. **Install
  `bulkhead-egress` with the node where apps use egress**; a deploy of
  such an app without it fails. An app declaring `bulkhead:http-egress`
  may have a name of at most 48 characters (its driver's name must be a
  valid app name); a longer one is refused at deploy. New
  `[egress] max_response_body` (default and most 16 MiB). The node
  reads the system's and `ca_file`'s roots and passes them to each driver
  as PEM. `bulkhead-host` no longer depends on hyper, hyper-util,
  http-body-util, hyper-rustls or tower-service (it takes `http` for the
  checks; `scripts/check.sh deps` checks it); `Egress.max_response_body`,
  `Runtime::egress_driver_args` and `services::egress::EGRESS_SCHEMA`
  are new.

- New crate `bulkhead-egress` (ROADMAP DA4, step 2): an app's outgoing
  HTTP as a driver app, not yet started by the node. It takes the node's
  checked requests as calls (schema `bulkhead/egress`, an
  `EgressRequest`: the protocol's `HttpRequest` with the first-byte and
  between-bytes timeouts the node allows, in CBOR) and answers
  `Result<HttpResponse, HttpError>` from its worker thread. Its pool
  (hyper-util's client, HTTP/1.1, rustls on ring against the PEM roots in
  its init arguments) connects only through the node
  (`Request::ConnectTo`); a destination the node refuses is the app's
  `prohibited`. Response bodies over its `max_response_body` fail the
  request; hop-by-hop headers are neither sent nor answered. Counter
  `bulkhead_egress_connections_total`. `scripts/check.sh deps` fails if
  the node links it.

- Egress drivers ask the node for connections (ROADMAP DA4, step 1):
  `Request::ConnectTo { host, port }` (protocol 14, golden frames added;
  `Ctx`, `Sender` and `AsyncSender::connect_to`) answers a stream the node
  connected, only for an app named `bulkhead-egress-<app>`, which the
  runtime gives a profile serving `<app>` (`DriverProfile.egress`), and
  only where one of `<app>`'s running, granted instances may send an HTTP
  request (its manifest's `allow`, either scheme): a name resolved through
  the resolver on each connect, its loopback and link-local addresses
  refused unless `[egress] allow_loopback`, an address entry reached as
  written, within `[egress] connect_timeout_ms`. Names starting
  `bulkhead-egress-` are reserved: no bundle and no `[drivers.<app>]` may
  take one. Nothing starts such a driver yet.

- `examples/sql_cost` (crate `bulkhead-host`) measures a statement, a
  transaction and 16 instances at once through a native app and the
  datasource's driver (ROADMAP DA3, step 6; BASELINE.md, 2026-11-15).

- DA3's tests under the privileged helper and end to end (ROADMAP DA3,
  step 5): `tests/priv.rs` runs a datasource's driver under its own user,
  reading its shared password file and logging in over the node's TCP
  stream (Linux and FreeBSD, as root). `scripts/priv-e2e-systemd.sh`
  deploys the tally example on a scratch Postgres when one is installed,
  over its socket with peer authentication and then over TCP by name with
  a password file, checking with strace that the node connects and the
  driver does not; `scripts/priv-e2e-rcd.sh` starts two datasources'
  drivers, each jailed under a user of its own. The scratch Postgres for
  tests runs as `nobody` under root. Fixed in the tests: programs copied
  for the helper are made 0755, since one built from a test process that
  had opened a node (umask 077) was 0700 and its app's user could not run
  it; `tests/tally.rs` builds the HTTP ingress driver it needs.

- SQL runs outside the node (ROADMAP DA3, step 4): for each
  `[datasources.<name>]` the node starts `bulkhead-sql` as the app
  `bulkhead-sql-<name>` (beside the runner, or the new `[native] sql`),
  with one instance, the supervisor that never gives up, and messages
  from itself alone, so no app reaches it but through the node. The node
  connects it to the datasource's one address on request (the host name
  resolved on each new connection, no longer once per pool) and lets it
  read the password and CA files under `/driver/`; a password from the
  node's environment is passed as the value. `bulkhead:sql` keeps its
  checks, its per-app connection caps and the instance's transactions in
  the node, and forwards each statement to the driver: a transaction's
  statements go to the driver instance that began it, so after the
  driver restarts they answer `unavailable` ("the transaction has
  ended"); one open when its instance exits
  is rolled back by a cast to the driver. The apps' interface is
  unchanged. **Install `bulkhead-sql` with the node where datasources are
  configured**; a node with datasources and no driver program refuses to
  start. Names starting `bulkhead-sql-` are reserved: no bundle and no
  `[drivers.<app>]` may take one, and a datasource's name must make a
  valid app name. A datasource's `ca_file` and its password secret's
  file must be absolute paths. `bulkhead-host` no longer depends on
  tokio-postgres, deadpool-postgres or tokio-postgres-rustls (checked by
  `scripts/check.sh deps`); `SqlDatasource` gained `driver_app`,
  `endpoint`, `driver_profile`, `driver_args` and `call_timeout`, and a
  runtime gives each datasource's driver its profile.

- New crate `bulkhead-sql` (ROADMAP DA3, step 3): a datasource's Postgres
  client as a driver app, not yet started by the node. It takes the
  node's requests as calls (schema `bulkhead/sql`, the protocol's
  `SqlRequest` in CBOR) and answers `Result<SqlAnswer, SqlError>` from its
  worker thread. Its pool (deadpool) logs in over streams the node opens
  (`Request::Connect`, with `tokio_postgres::Config::connect_raw`), TLS
  through tokio-postgres-rustls against a CA file, each connection reset
  with `ROLLBACK; DISCARD ALL` when handed out again. Its init arguments
  name the database, user, TLS, pool size, timeouts and result limit; the
  password is a file under `/driver/` or, for a secret from the node's
  environment, the value itself. Statements and values come from
  `bulkhead-host`'s SQL service, which still runs them until step 4.
  `scripts/check.sh deps` fails if the node depends on it. The scratch
  Postgres for tests (`bulkhead-host/tests/common/pg.rs`) can ask for a
  password over TCP and serve TLS.

- A driver may ask the node for a connection to the one endpoint its
  profile names (`Request::Connect`, protocol 14; ROADMAP DA3, step 2):
  `Ctx::connect`, `Sender::connect` and `AsyncSender::connect` answer the
  stream's descriptor. `DriverProfile.connect` is a `DriverEndpoint`: TCP
  to a host and port, the host resolved through the node's names on every
  connect and each address tried within the timeout, or a Unix socket's
  path. Without an endpoint the request is denied. The stream is passed in
  blocking mode, and the node keeps no copy.

- A sender channel may answer a call its instance's callback left waiting
  (`Request::Reply`, ROADMAP AP1b; DA3, step 1): `Sender::reply` and
  `AsyncSender::reply`. The node hands the reply to the instance's task,
  which answers between callbacks, so after the callback that left the
  call waiting; a reply to a call already answered or given up is dropped.
  `bulkhead-resolve`'s worker answers lookups this way, no longer casting
  each answer back to its callback thread.

- `examples/admin_cost` (crate `bulkhead`) measures remote admin requests
  and metrics scrapes against a running node (ROADMAP DA7, step 6;
  BASELINE.md, 2026-11-14).

- The remote admin API's TLS runs outside the node (ROADMAP DA7, step 4):
  for `[admin]` the node binds the address and starts `bulkhead-admin` as
  an app of its own (beside the runner, or `[native] admin`), which holds
  the admin key and the operators file, accepts only an operator's key,
  and carries each connection to the node through a stream into its admin
  API, where every request's signature is checked as before. The node
  serves no TLS for operators. **`[admin] key` is now required and must
  not be the cluster key** (by path or by key): a node using the default
  refuses to start; make one with `bulkhead cluster keygen` and give
  operators its public key to pin (`--node-key`). The driver and the node
  each read the operators file again on SIGHUP and `bulkhead reload-tls`.
  `bulkhead-admin` is a reserved app name. `scripts/check.sh` fails on a
  TLS server for operators in the node's source and on the driver in its
  tree.

- The metrics endpoint runs outside the node (ROADMAP DA7, step 3): for
  `[metrics]` the node binds the address and starts `bulkhead-metrics` as
  an app of its own (beside the runner, or `[native] metrics`; a node
  without it refuses to start), which serves `GET /metrics` (and `/`) with
  hyper and asks the node for the text on each scrape; other paths are 404.
  The text is the same as before. `bulkhead-metrics` is a reserved app
  name, and `bulkhead ps` lists its instance. A witness with `[metrics]`
  needs the runner and `bulkhead-metrics` too.

- Protocol 14 gains `Request::AdminStream` and `Request::MetricsText`
  (ROADMAP DA7, step 2), answered `Answer::AdminStream` (a descriptor
  passed before it) and `Answer::MetricsText`, from a callback or a sender
  channel, for a driver whose profile has the new `DriverProfile` flags
  `admin` and `metrics` (`denied` otherwise). The node says who serves an
  admin stream and renders the metrics with `Runtime::set_admin_streams`
  and `Runtime::set_metrics_text` (held weakly). `app::Ctx`, `Sender` and
  `AsyncSender` gain `admin_stream` and `metrics_text`. Nothing gives the
  flags yet (steps 3 and 4).

- Remote admin requests are signed (ROADMAP DA7, step 1): the CLI signs
  each request with the operator's key (header `Bulkhead-Auth`, Ed25519
  over the method, path and query, the body's SHA-256, the node's admin
  public key, the time and a nonce), and the node checks it against its own
  reading of the operators file before acting: within 60 s of its clock, a
  nonce not seen in the last 120 s, the body as sent. An unsigned or
  refused request is answered 401 (`unauthorized`) and recorded in the
  audit log as `remote_admin_refused`; `remote_admin` records name the
  operator the signature proves. A CLI from before this change cannot use
  the remote admin API. New crate `bulkhead-keys`: the pinned keys, the
  TLS with raw public keys, the operators file and the signature, moved
  from `bulkhead_host::transport::quic::identity` (re-exported there) and
  `bulkhead_bundle::check_key_permissions` (re-exported); its
  `admin_server_tls` takes a loaded key (`load_key`, or `load_key_pem`
  from bytes, which checks no file's mode). `Client::remote` takes the
  signer and the node's key.

- Every member node starts `bulkhead-resolve` (ROADMAP DA9, step 2), an
  app of its own of that name: beside the runner, or `[native] resolve`;
  a member without it refuses to start (a witness runs none). It gets the
  text of `resolv.conf` and the hosts file and TCP to the nameservers
  alone (`bulkhead:sockets` connect rules), accepts messages from itself
  only, and restarts with a supervisor that never gives up. New node
  config `[resolver]`: `resolv_conf`, `hosts`, `nameservers` (`ip` or
  `ip:port`, in place of `resolv.conf`'s, at most 8) and `reload_s`
  (default 5): both files are read again then, on SIGHUP and on
  `bulkhead reload-tls`, and the driver restarts when they changed.
  `bulkhead-resolve` is a reserved app name. `bulkhead ps` lists its
  instance.
- The node resolves no host name itself (ROADMAP DA9, step 3): an app's
  `connect_host`, HTTP egress and datasources ask the resolver driver,
  through `bulkhead_host::Names` (`RuntimeConfig::resolver`: the driver by
  app name, a table for tests, or none), and never fall back to libc's
  `getaddrinfo`. An address written as text is read in the node. While the
  driver restarts, a lookup is tried again until its timeout. Failures
  reach apps as `name-unresolvable`, `temporary-resolver-failure` or
  `permanent-resolver-failure` (the resolver itself may not look names
  up). A datasource's host name is resolved once, when its pool opens,
  each address becoming a `hostaddr`; a changed DNS record is seen at the
  node's next start. `scripts/check.sh` fails on `lookup_host`,
  `to_socket_addrs`, `GaiResolver` or `getaddrinfo` in the node's source
  and on a DNS library in its dependency tree.

- The HTTP ingress runs outside the node (ROADMAP DA2, step 4): for
  `[http.<name>]` the node binds the addresses and starts the
  `bulkhead-ingress` driver as an app of its own (`[native] ingress`,
  default beside the runner), which accepts, reads TLS and HTTP and calls
  the app owning each route; node config and apps' routes are unchanged.
  The node keeps the route table, lets the driver call exactly the apps
  that own routes (their `accept_from` passes, as before), answers its
  `Request::Elsewhere` (where an app runs on the failover partner, for
  `redirect`) and its `CallApp` with `partner` (for `forward`), and asks
  it to reload certificates on SIGHUP and `bulkhead reload-tls`. The
  `bulkhead_http_*` metrics gain `app="bulkhead-ingress"` and are added to
  every second. At most 6 `[http]` listeners, each a name, and
  certificate and key files of distinct file names; `bulkhead-ingress` is
  a reserved app name. The node's `http` and `tls` features no longer
  build the in-node ingress (`bulkhead-host`'s `http`, `tls`). The driver
  restarts after a crash within 0.1 to 1 s and its supervisor never gives
  up (20 restarts in 10 s allowed, about 13 possible), so a client that
  can crash it costs the ingress a second at a time, not until the node
  restarts; the listening sockets stay open meanwhile.

- An app thread waiting for its answer on a sender channel spins longer
  before it sleeps: node config `[native] sender_spin_us` (default 50 µs;
  the app learns it as `BULKHEAD_SENDER_SPIN_US`), apart from `spin_us`
  (20 µs), which the node's task serving the channel keeps. One client
  through a driver app waited about 15% less per request on a Raspberry
  Pi 5 with nothing lost under load; the node's task spinning 50 µs too
  would have saved more for one client and cost 10 to 20% of a loaded
  driver's requests there (ROADMAP DA1b, BASELINE.md, 2026-11-13).

- Under the privileged helper on FreeBSD each native instance runs in a
  jail of its own (ROADMAP FB2): a root on a small tmpfs with read-only
  views of the system libraries, the runner's directory and the instance's
  directories, a devfs with the helper's ruleset (`devfs_ruleset`, new key,
  default 4290) and a private `/tmp` (`tmp_size`, now on FreeBSD too); no
  network addresses; `rctl` rules on the jail (`vmemoryuse`, `memoryuse`,
  `maxproc`, `nthr`) in place of the per-process ones. A kill removes the
  jail, which ends what the app forked.
- Native apps on FreeBSD can sleep: `bulkhead_native` gives the app a
  `clock_nanosleep` that falls back to `nanosleep` where FreeBSD 15.0
  refuses it in capability mode, which made `std::thread::sleep` panic.

- Native apps on FreeBSD run in Capsicum capability mode (ROADMAP FB2,
  first half): `bulkhead-runner` limits each inherited descriptor's rights,
  opens each preopen as a directory descriptor (`BULKHEAD_PREOPEN_FDS`),
  enters capability mode and executes the program through the run-time
  linker (`ld-elf.so.1 -f`, `LD_LIBRARY_PATH_FDS`), so the app never runs
  outside it. Descriptors the node passes later (published snapshots,
  connected streams, sender channels) are duplicates with limited rights.
  `[native] landlock_optional` no longer applies there, and the runner
  refuses a rustbridge plugin on FreeBSD. On KVM virtual machines a clock
  read becomes a system call there.

- A user per app's files (ROADMAP PS2): the node runs with umask 077 and
  tightens `data_dir` at each start (`data_dir`, `compiled/` and `priv/`
  0711; its own state 0700 and 0600), so an app's user reads none of the
  node's files or another app's. Under the privileged helper an app's
  `compiled/<app>` and `priv/<app>` are given to its group once, when the
  node writes them (deploy, upgrade, node start), through the helper's new
  `Share` request, not at each instance start, which binds them as they
  are; a read-write volume's top directory becomes the app's user's, mode
  0770 (no set-group-id bit any more).

### Added

- HTTP bodies over 16 MiB (ROADMAP BL2), for apps that declare
  `bulkhead:blobs`: the ingress driver writes a request body with a length
  into a blob shared with the app as it arrives (the request's
  `body_blob`; `http::Request::body_reader` and `release_body` in the
  SDK), and sends a reply's blob body (`http::Response::blob`) from its
  mapping. A route's `max_body` over 16 MiB needs `bulkhead:blobs`; a body
  past 16 MiB without a length is answered 411. A new blob request,
  `ShareCaller` (`blob::share_caller`), shares a blob with the app whose
  call an instance answers, outside the messaging ACLs as a reply is.
  Through HTTP egress the same: a request's body may be a blob the app
  holds (`http_client::Request::body_blob`), which the node lets the app's
  egress driver read, and a response body over 16 MiB with a length comes
  back in a blob the node hands to the app (`http_client::Response`'s
  `body_blob`); `[egress] max_response_body` may now be over 16 MiB. The
  ingress and egress drivers' blobs count up to `[blobs] max_bytes`.

- Typed Modbus values (ROADMAP DA5b): a device's
  `[extensions."bulkhead-modbus:modbus".devices.<d>.tags.<name>]` reads
  a value from polled registers or bits (`type` `u16`, `i16`, `u32`,
  `i32`, `f32`, `u64`, `i64`, `f64` or `bool`; `order` `abcd`, `cdab`,
  `badc` or `dcba`; `bit` of a register; `scale`, `offset`), sent in the
  update's new `tags` (`{name, value}`) when it moves by its `deadband`
  from the value last sent. A register a tag covers is no longer sent as
  a raw point; a device without tags sends the same updates as before.
  Apps write a tag in its units (ROADMAP DA5c):
  `bulkhead_modbus_client::client::write_tag(device, tag, value)`
  (`client#write-tag`), checked by the node as a write to the device;
  the driver inverts the scale and offset, rounds for an integer type,
  refuses a value outside the type, writes the registers in the tag's
  order, and sets or clears a bit of a holding register with Mask Write
  Register (function 22), so its other bits stay; input registers and
  discrete inputs are read only. The cost per scan of
  a device with tags was not measured. `examples/scada`'s `points` stores
  tags under `<device>/tag/<name>`.
- A tutorial for app developers (ROADMAP DOC1): `examples/app-tutorial`,
  a chat room built from an empty crate in six chapters (a node started
  and stopped; a first app built, bundled and deployed; logs and a
  metric; two apps talking by publish, call and cast under messaging
  ACLs; posts in a shared bucket, watched and resumed after a restart;
  tests), each a script that runs and checks its steps, with a crate per
  chapter (`tut-room-N`, `tut-history-N`); then the same programs on an
  HA pair through failover and a switchover back (chapter 7), and with a
  disaster-recovery site through activation and failback (chapter 8),
  their posts in a `cluster` bucket and the room's watch cursor in a
  `replicated` one, so each new primary's room resumes where the last
  stopped. `crates/bulkhead/tests/app_tutorial.rs`
  runs every script and the chapter 5 apps on a node. GETTING_STARTED
  points to it, and WRITING_APPS's minimal app is an executable again
  (`src/main.rs` calling `bulkhead_main()`), not a `cdylib`.
- Unconfined apps, an escape hatch (ROADMAP AP4): a manifest's
  `unconfined = { reason = "..." }` runs the app without the runner's
  fences (`bulkhead-runner --unconfined`: no seccomp list or Landlock on
  Linux, no capability mode on FreeBSD), with sockets of its own on the
  host's network, as its own user under the privileged helper, in its
  cgroup or jail, the helper's minimal root with `/etc` read-only (on
  FreeBSD `/usr` whole too) and the helper's inherited seccomp list.
  Four consents: the manifest; policy's `bulkhead:unconfined`, granted
  in the app's own `[apps.<name>]` entry only (policy granting it in
  `[defaults]` or `[signers.*]` is refused); node config's
  `[native] allow_unconfined`, which needs `[priv]`; and the helper's
  own `unconfined = <app>, ...`, without which it refuses the spawn
  (and the runner's flag in any other). The node refuses a deploy or
  upgrade short of the first three, and does not start a stored one
  (restore, start, a DR copy). It is a capability, so an upgrade that
  adds it needs `--approve`. `bulkhead list` marks the app
  `(unconfined)`, `bulkhead status` shows its reason (`AppSummary`
  gains `unconfined`), the `deploy` and `upgrade` audit records carry
  it, the node warns at each start of it and when `allow_unconfined`
  is set, and `bulkhead_unconfined_apps` counts such apps. The helper's
  `Spawn` request gains `unconfined`: node and helper must be the same
  release.
- A disaster-recovery copy of the pair's replicated log (ROADMAP DR2): a
  node with `[dr] pair = [1, 2]`, the witness or one of its own, pulls
  committed entries from either pair node over the cluster transport,
  from the standby while it is close behind, and catches up from a
  snapshot when the pair has compacted what it lacks. The pair never
  waits for it; its nodes answer only the node their `[failover] dr`
  names. `bulkhead dr` shows the copy on the DR node and `bulkhead
  failover` a `dr:` line on a pair node; both report
  `bulkhead_dr_lag_seconds`, the DR node also `bulkhead_dr_commit_index`,
  and each warns once the lag passes `[dr] rpo_target_s` (300 by
  default). `bulkhead release finalize` waits for the DR node as for the
  witness. Checked on the in-memory mesh with 50 ms of delay and 5% loss
  on the WAN (cuts, compaction past the copy, a failover, a DR node apart
  from the witness) and between `bulkhead node` processes; not measured
  over a real WAN. Activation and failback are DR4's.
- The pair's deployments on the DR node (ROADMAP DR3): it pulls the
  primary's deploy state and bundles (by SHA-256, in 1 MiB chunks) every
  ten polls and holds them deployed and not started, built against its
  own trusted keys, policy, secrets and buckets. `bulkhead dr` lists the
  held apps that would not start there and those whose grant differs
  from the primary's; `bulkhead_dr_apps` and `bulkhead_dr_apps_not_ready`
  count them; `bulkhead list` shows held apps as `dr copy`. A DR node
  refuses deploys and changes of its own, may hold apps when it is the
  witness, and may declare the pair's `cluster` buckets.
- The cluster protocol is version 10: it adds `Dr`. A node at version 9
  neither sends nor answers it, and a node at 8 can no longer join.

- Blobs documented (ROADMAP BL1, step 5): MANIFEST.md (`bulkhead:blobs`,
  `[blobs]`), DESIGN.md ("Blobs"), SECURITY.md (the blob boundary),
  OPERATIONS.md ("Blobs"), OBSERVABILITY.md, ARCHITECTURE.md,
  GLOSSARY.md, README.md and CLAUDE.md; ROADMAP: BL1 done, Next DA5.

- Blobs on Linux and FreeBSD (ROADMAP BL1, step 4): `tests/blobs.rs`
  passes on both; a helper test writes a blob as one app's user and
  reads it as another's, neither able to change it once sealed, and on
  Linux finds it charged to the writer's cgroup alone.

- Blobs in the SDK (ROADMAP BL1, step 3): `bulkhead_sdk::blob` (cargo
  feature `blob`): `BlobWriter::create`, `write_at`, `seal`; `share`,
  `open` (a `BlobReader`: `map()` read-only with no copy, or `read_at`),
  `release`; `BlobId` to send in messages, `BlobError`; and
  `Sender::blobs()` for the app's own threads. The writer fills a blob
  with `pwrite` rather than a writable mapping: S42 found it as fast,
  and a mapping would need `unsafe` in the SDK. WRITING_APPS.md: "Large
  data: blobs".

- Blobs between apps, served (ROADMAP BL1, step 2): the node makes each
  blob as a memfd (on FreeBSD an anonymous shared memory object), sized
  and sealed against resizing, and passes the writer a descriptor
  (FreeBSD rights: read, write, seek, map read-write, stat); it seals a
  blob against writes once no writable mapping remains (`mapped`
  otherwise), shares it with apps the writer's messaging ACL may call and
  that accept it, and gives an app it was shared with a read-only
  descriptor. A blob is freed once its app and every app it was shared
  with released it, at its expiry (a sweep each second), or, unsealed,
  when the instance that made it ends; a descriptor an app holds stays
  readable. Blob requests work on sender channels too. New metrics
  `bulkhead_blobs_bytes` and `bulkhead_blobs_total{outcome}`, and
  `bulkhead status` shows an app's blobs; `Ctx::blob` and `Sender::blob`
  in `bulkhead-native`.

- Blobs between apps, their interface (ROADMAP BL1, step 1): the
  capability `bulkhead:blobs` (`max_bytes`, default 64 MiB), node config
  `[blobs]` (`max_bytes`, the most any app may ask for, 1 GiB;
  `max_blob`, 256 MiB; `default_ttl_s`, 60; `max_ttl_s`, 3600), a deploy
  asking for more than the ceiling refused, and protocol 14's
  `Request::Blob` (`Create`, `Seal`, `Share`, `Open`, `Release`) and
  `Answer::Blob`, answered `denied` until the node serves them.

- `bulkhead-resolve`, the resolver driver (ROADMAP DA9): hickory-resolver on a worker thread, over TCP
  streams the node opens to the nameservers it names (no UDP), with
  `resolv.conf`'s search list and options and the hosts file passed as
  text. It answers calls with schema `bulkhead/resolve`
  (`{"host": ...}`, answered `{"addrs": [...]}` or a `failure` of
  `not-found`, `temporary` or `invalid`). `AsyncSender::cast`, which it
  uses to hand results to its callback thread, and the SDK's
  `TcpStream::try_clone_std`, which gives its tokio a stream the node
  still counts.

- Driver profiles' `calls_routed` (`may_call` is the apps owning HTTP
  routes, kept up to date) and `forward` (calls to the failover partner),
  `Runtime::set_elsewhere` (held weakly). Protocol 14 gains
  `Request::Elsewhere`/`Answer::Elsewhere` and `CallApp`'s `partner`
  (left out of the frame when false); `AsyncSender::call_app_partner`
  and `elsewhere`.

- `bulkhead-ingress` (ROADMAP DA2, step 3): the node's HTTP ingress as a
  driver app, not yet started by the node. hyper's HTTP/1.1 server and
  rustls on a tokio runtime per worker thread, calls through
  `bulkhead_native::sender_async`; the ingress's limits, timeouts and
  statuses, certificates chosen by SNI and reloaded on a timer or when
  the node asks (`bulkhead/ingress-reload`), the standby's refuse and
  redirect (forward needs the node, step 4), its counters as the app's
  metrics once a second. Configured by init arguments the node will
  write from `[http.<name>]`. `AsyncSender::metric_add`.

- `bulkhead_sdk::http::{Routes, Route, ROUTES_EVENT}`: the node's HTTP route
  table from the host event `routes`, matched and picked as the node's
  ingress does (the longest prefix, then a route naming the host), and
  `Response::from_reply`, an app's reply read as the ingress reads it
  (200 without a status or in another format; `None` where the ingress
  answers 502), for a driver app serving HTTP (ROADMAP DA2).

- `bulkhead_native::sender_async::AsyncSender` (feature `tokio`): a sender
  channel whose calls are awaited on a tokio current-thread runtime, many
  in flight from one thread's tasks, its answers read by a pump task that
  spins for `sender_spin_us` and then waits for the door in tokio's
  reactor (spike S41, ROADMAP DA2). `AppEnd::try_read_from_node`,
  `arm_reader`, `disarm_reader`, `is_readable` and `door` for an app that
  waits on the door itself.

- `bulkhead_sdk::files::{read, write, open, create_dir, remove_file}` and
  `bulkhead_native::preopens::{open, create_dir, remove_file, Mode}`: files
  by guest path, opened under the preopen's directory descriptor on FreeBSD
  and by path on Linux. `files::path` is Linux's only.

- Driver apps (ROADMAP DA1): node config `[drivers.<app>]` gives the app
  of that name, deployed as any app, listening sockets the node binds and
  keeps (`listeners`, at most 6; a restart or upgrade keeps the port),
  files it may read under `/driver/` (`files`), the apps it may send to
  (`calls`, its messaging ACL's `may_call`) and the HTTP route table as the
  host event `routes` (`routes = true`). The driver accepts on its sockets
  itself (`bulkhead_native::driver::listeners`, inherited at descriptors 8
  and up, named in `BULKHEAD_LISTENERS`); its seccomp filter allows
  `accept4` on those descriptors alone (`bulkhead-runner --accept-fd`).
  The privileged helper passes up to 14 descriptors and the
  `BULKHEAD_LISTENERS` variable.
- Calls to an app by name (`Ctx::call_app`; on a sender, `call_app` and
  `start_call_app`): the node picks the instance by the app's
  `instances.routing`, as its HTTP ingress does, and checks messaging ACLs
  as for a call to a pid; `noproc` when the app does not run on this node.
  Protocol version 14 (`Request::CallApp`); a node accepts apps on 13 and
  14.

- Sender channels (ROADMAP AP1, spike S39): a native app's own threads
  ask the node at any time, not only the callback thread during a
  callback. `ctx.sender()` (`bulkhead_sdk::sender`, `bulkhead_native::sender`)
  opens a channel of its own for one thread (`Send`, not `Sync`;
  `try_clone` opens another); through it the thread casts, calls (several
  in flight with `start_call` and `next_answer`), uses buckets (not
  watches) and records metrics, as the instance: its pid, its messaging
  ACLs, its grants. The node serves each sender with a task of its own,
  never behind the callback that is running. Up to `limits.senders_max`
  per instance (node config `[limits] senders_max`, default 8); dropping a
  sender frees its place, and a process's senders end with it. A request
  a sender may not make ends the instance. Protocol version 13
  (`Request::OpenSender`, `Answer::Sender`); a node still accepts apps on
  12. On a Raspberry Pi 5 a request from a sender costs what one from a
  callback does (2.9 µs, a bucket get 1.3 µs), and 800 idle senders cost
  nothing measured (BASELINE.md, 2026-11-12). Each sender holds two of the
  node's descriptors (OPERATIONS.md).

- The privileged helper, `bulkhead-priv` (ROADMAP PS1): with node config
  `[priv]`, every native instance runs under a user of its app's own.
  systemd or rc starts the helper as root
  (`examples/systemd/bulkhead-priv.service`, `examples/freebsd/bulkhead`);
  it starts the node under the node's user, which then holds no
  capabilities, and each instance at the node's request. Every check comes
  from the helper's own configuration (`examples/systemd/priv.conf`): the
  one program an instance starts as (`bulkhead-runner`), the range of app
  users, the directories an instance's directories may be under, the
  ceilings on memory and processes, the ports. The helper picks each app's
  user and keeps it in its own state. On Linux each instance gets a cgroup
  (`memory.max`, no swap, `pids.max`), new mount, PID, network, IPC and UTS
  namespaces and a minimal root, and the node ends it through the cgroup's
  `cgroup.kill`, which ends what it forked too; on FreeBSD a process group
  of its own, `RLIMIT_AS` and `rctl` rules on its process. The program's
  directory, `priv/` files and read-write volumes are given to the app's
  group. The helper reports each exit, and a memory-limit kill, to the
  node. `bulkhead status` shows whom an app runs as. Messages go over
  `bulkhead-priv-wire`, a crate of their own with no `unsafe` (fuzz target
  `priv_request`). On a Raspberry Pi 5 a start takes about 1.3 ms more and a
  call from the host 2.7 µs more (BASELINE.md, 2026-11-11). Checked on
  x86-64 Linux (an Ubuntu 26.04 VM, end to end under systemd), the Pi, and
  FreeBSD 15.0 (under rc), including the native conformance suite under
  the helper on all three.

- Native apps on FreeBSD (ROADMAP FB1): the node starts them through
  `bulkhead-runner` over the same rings and descriptor socket as on Linux,
  with published buckets' snapshots, the lease watchdog (a kqueue
  `NOTE_EXIT` where Linux uses a pidfd), the parent-death signal, listeners
  and their idle timeout. What differs between the systems is in
  `bulkhead-host`'s `native::os`. FreeBSD's `TCP_INFO` has no time since
  data was last sent, so a listener sees sending there as `tcpi_snd_nxt`
  moving between its reads. The runner has no sandbox on FreeBSD yet
  (ROADMAP FB2): it refuses to start an app unless node config sets
  `[native] landlock_optional`, and then runs it unfenced. `memory_max`
  there is `RLIMIT_AS`, since FreeBSD's `RLIMIT_DATA` does not count
  `mmap`; `[native] cgroup` is refused. The node, the runner and
  `bulkhead_native::app` mark themselves not traceable with
  `procctl(PROC_TRACE_CTL)`, the runner's lasting across the exec, and the
  node sets `PROC_NO_NEW_PRIVS_CTL`. Bundles carry no FreeBSD program yet
  (ROADMAP FB6). Checked on FreeBSD 15.0: the native conformance suite and
  the listener tests.

- Credit for waited casts between nodes (ROADMAP I11 to I13): once a
  native app's `cast_timeout` to an instance on another node is queued,
  that node reserves room in the target's mailbox for the sender, and the
  sender's next waited casts to it return `Ok` without a round trip. `Ok`
  on credit means room was reserved and the cast is on the link: it is
  lost only if the session between the nodes ends first, the target exits
  first, or a messaging ACL changed since refuses it. `[cluster]
  cast_credit` (64 casts, 0 for none) and `cast_credit_bytes` (1 MiB) set
  the room per sender and target; all senders' credit together holds at
  most half of a mailbox. The cluster protocol is version 9 (it adds
  `CastCredited`, `Credit`, `CreditReturn` and `CreditVoid`); a node at
  version 8 grants none, and a node at 7 can no longer join. With room in
  the targets' mailboxes, 16 senders' waited casts between two node
  processes, or to a Raspberry Pi 5, went from about 30,000 a second to
  146,000 to 149,000 (BASELINE.md, 2026-11-10). `cluster_throughput` reads
  `CAST_CREDIT`.

### Changed

- A mailbox's byte limit (`mailbox_max_bytes`) is a counter of the bytes
  queued instead of a semaphore (ROADMAP I9): a send that does not wait
  costs one compare-and-swap, and a message no reference count. The
  mailbox alone moves a message 11% faster, and four senders into one
  mailbox 34% faster; a node's casts are unchanged within the noise
  (BASELINE.md, 2026-11-10). Sends that do not wait still never take room
  a waiting `cast_timeout` is owed.
- A native app's waited cast (`cast_timeout`) and a cast's failure travel
  as hot frames, as `cast` does: within a node about 30% more waited casts
  a second (BASELINE.md, 2026-11-09). Protocol version 12 gains the two
  layouts; a node writes the failure's only to apps at 12, and an app built
  as version 12 before this change needs a rebuild.
- The `bulkhead::lease` debug log also records a planned switchover's
  steps: a standby hearing its partner yield, each request to the witness
  and its answer, the witness's decision and state, the release, the
  out-of-date record, and each change of standing.
- `scripts/soak.sh` starts no `scada` run with under 3 minutes left, which
  would fail for having reached no planned step, and the `scada` soak
  waits up to 30 s for a standby before a release.
- Capability keys, in manifests and operator policies, are `bulkhead:`
  names (ROADMAP Z9g): `bulkhead:logging`, `bulkhead:config`,
  `bulkhead:keyvalue`, `bulkhead:files`, `bulkhead:http-routes`,
  `bulkhead:http-egress` and `bulkhead:sockets` replace the `wasi:` keys.
  The old keys are unknown keys. Extensions may use the `wasi` namespace.
- `limits.memory_max` is no longer capped at 4 GiB, a limit that came from
  wasm32's address space.

### Removed

- `bulkhead-host`'s in-node HTTP ingress (`bulkhead_host::http`, cargo
  features `http` and `tls`; ROADMAP DA2, step 5): the ingress is the
  `bulkhead-ingress` driver, whose own tests now run it as a node does;
  the route table stays in `bulkhead_host::routes`. The fuzz target
  `http_reply` reads replies as the driver does. `scripts/check.sh deps`
  (ROADMAP CR1) fails when the node's dependency tree takes back
  `bulkhead-ingress`, TLS in a node built with only `http`, or an HTTP
  stack in `bulkhead-host` without features.

- Passivation: the aim is long-lived processes, not many idle ones. The
  manifest key `instances.passivate_after_ms` is refused as an unknown
  key, including in a manifest a node already holds; rebuild and redeploy
  such a bundle without it. The `passive` lifecycle state (`ps`,
  `LifecycleState::Passive`), `InstanceSpec::passivate_after` and the
  metrics `bulkhead_instances_passive`, `bulkhead_passivations_total` and
  `bulkhead_wake_seconds` are gone with it. Snapshot upgrades and moving
  a singleton with its state are unchanged.
- The manifest keys `limits.table_max` and `limits.fuel_per_message`, which
  did nothing on a native app. A manifest setting either is refused as an
  unknown key, including one a node already holds; rebuild and redeploy
  such a bundle without the key.
- The capabilities `bulkhead:runtime/supervisor` and `bulkhead:admin`,
  which were never enforced.
- WebAssembly components from bundles, the SDK and the examples (ROADMAP
  Z9f). `bulkhead bundle` takes a program, has no `--skip-import-check`,
  and a bundle holding a component is refused saying so. A manifest needs
  neither `kind` (`native-process` is the default; `wasm-component` is
  refused) nor `native.program` (`executable` is the default). The grant
  comes from the manifest's declarations alone. `bulkhead-sdk` has no
  wasm build, no `connection::Connection` or `connection!`, and no
  `bindings`, `net::wasip2`, `net::notify` or `ConfigError::Upstream`.
  The WIT, the Go SDK, `examples/board-go` and the other-language ping-pong
  examples are gone. Examples and fixtures are plain programs, without
  `cdylib` or a `native` feature. CI no longer builds on Windows.
- WebAssembly components from the node (ROADMAP Z9e): wasmtime, the
  component instance path, deny stubs, the compile cache, the pooling
  allocator, the epoch ticker, connection handlers and HTTP handlers as
  components. Deploying a component is refused, naming what to do. A
  node config with `max_core_instances_per_component`, `keep_resident`,
  `release_idle_after_s`, `epoch_tick_ms` or `memory_profile` is refused
  with a message.
  The metrics `bulkhead_slot_timeouts_total`,
  `bulkhead_http_handler_failures_total` and `bulkhead_pool_*`, `ps`'s
  listener `CRASHED` column, and `stubbed` in `status` are gone with
  what they counted. `Extension::link`, `ExtensionCtx` and the wasmtime
  re-export are gone: an extension is `Extension::call`.
- What components left behind in code and messages (ROADMAP Z9k):
  `HostError::Load`, which nothing returned. `HostError::Engine`'s message
  reads `cannot start the runtime`, and a policy granting an unknown key
  names the `bulkhead` namespace alone as reserved. The help text of
  `bulkhead_instances_passive`, `bulkhead_wake_seconds` and
  `bulkhead_memory_bytes` describes processes, not Stores and linear
  memory; `limits.memory_max` is documented as the cgroup's `memory.max`
  or `RLIMIT_DATA`.

### Security

- A native app's system calls are an allow-list (ROADMAP PS4), in place
  of 13 refused calls with every other allowed. A call outside the list
  ends the app: its instance exits `crashed: syscall <name>` (or
  `crashed: syscall refused` for a program that does not use
  `bulkhead_native::app::serve`). Not allowed, among others: `bind`,
  `listen`, `unshare`, `setns`, `mount`, `bpf`, `keyctl`,
  `perf_event_open`, `userfaultfd`, `memfd_create`, `execveat` and the
  credential calls. The calls refused before still answer `EPERM`, and
  now also `clone` into a new namespace, `socketpair` outside `AF_UNIX`
  and `ioctl` beyond the descriptor requests; `clone3` answers `ENOSYS`,
  so libc falls back to `clone`. An app whose libraries make a call
  outside the list (SECURITY.md, "Native-process apps") no longer runs.
  The channel's header gains a word for the refused call's number;
  the frames are unchanged.
  Measured on a Raspberry Pi 5: requests, calls and casts cost the
  same, and a start 0.6 to 0.7 ms more (BASELINE.md, 2026-11-11).
- The node fences its own process at start (ROADMAP PS3a): it sets
  `no_new_privs` and, on Linux, marks itself not dumpable, so it leaves no
  core and other processes of its user cannot trace it or read its memory
  or environment. Node config's `debuggable = true` leaves it dumpable
  for a debugger.
- A native app could end the node: the memfd holding an instance's rings
  was not sealed, so an app that kept a copy of it and truncated it made
  the node's next read of the ring fault (`SIGBUS`), taking the node and
  every app down (SECURITY.md, S11). The memfd's size is now sealed when
  the channel is made.

- A native app whose manifest declares `wasi:filesystem` no longer gets
  its volumes or `priv/` files when the operator's policy denies that
  capability (ROADMAP Z9i): the node passed them to `bulkhead-runner`
  without checking the grant, as only a component's start did.
- A native singleton no longer runs on past its node's failover lease
  while the node process is stopped or stalled: its process is not the
  node's, so it kept running until the node resumed and killed it (0.75 s
  past the lease, with the other node already running it, in a
  `bulkhead-soak scada --native` run). For an instance bound to a lease,
  `bulkhead-runner` (`--lease`) forks a watchdog that kills the app once
  the last end of the lease the node sent on a pipe has passed, with or
  without the node; the node reports that exit as `crashed:
  killed_at_lease_end`. `bulkhead-soak`'s check now counts a stopped
  node's time for native runs (`check --native`, `--app`).
- `bulkhead-runner`'s seccomp filter also refuses `io_uring_setup`,
  `io_uring_enter` and `io_uring_register`, whose operations bypass the
  filter (`io_uring`'s socket operation makes a socket without `socket`,
  and Landlock does not fence UDP), and `connect`, `accept` and `accept4`,
  so a socket the node passes cannot be moved elsewhere or accept
  connections the node does not count.

### Changed

- `Extension::call` is required (ROADMAP Z9b): an extension that serves
  native apps nothing answers each call with `call.no_such_function()`.
  The node answers native apps' requests with functions on its own and
  the protocol's types, which components' imports now wrap, rather than
  through the generated WIT traits; nothing an app sees changes.
- `bulkhead_sdk::sql::{Rows, Value}` are the SDK's own types rather than
  re-exported bindings, with the same variants and fields.

- wasmtime and its crates move to 50.0.1 (cranelift 0.137.1), for
  RUSTSEC-2026-0420 to 0424 against 50.0.0, two of them on paths
  Bulkhead uses (borrowed resources passed between components, and
  `wasi:http` outgoing `content-length`); pulldown-cmark moves to 0.13.6
  for RUSTSEC-2026-0433, whose path (`ENABLE_WIKILINKS`) Bulkhead does
  not reach. `cargo deny` passes again.
- A call between two native-process instances on one node is a quarter
  to a third faster (ROADMAP T12): p50 about 6 to 7 µs from 9 to 10 on
  the 16-core machine, 5.3 to 6.6 from 7.5 on a Raspberry Pi 5, and
  sequential calls from the host 3.6 to 3.9 µs from 5.9 on the Pi. The
  target's task now watches its rings for its app's reply instead of
  yielding: the flag saying it woke another task, which kept it from
  watching, no longer carries over from the previous callback's reply.
  16 instances calling each other lose about 8% on the 16-core machine
  and 5% on the Pi, since a watching task holds its worker (BASELINE.md,
  2026-11-05).
- Native-process apps no longer spin after a callback the node expects
  no other soon after (ROADMAP T1b): when nothing is queued behind a
  callback and it came longer than `[native] spin_us` after the frame
  before, the node says so in a new word of the ring to the app's header
  (`idle_hint`, offset 320), and neither the app nor the node's task
  spins until the next one. With 100 instances under load, calls in
  flight rose about 1.8 times on a Raspberry Pi 5 (to about 118,000 a
  second) and CPU per call fell by a third on the 16-core machine;
  sequential calls, and requests within a callback, are unchanged
  (BASELINE.md, 2026-11-05). The protocol's frames and version are
  unchanged; an app built before this ignores the word and spins as it
  did.
- A native-process app's keyvalue `get`, `set`, `delete` and `exists`
  cost about half what they did (a `get` 2.1 µs from 4.8 on the 16-core
  machine), and a call between native instances a third less (8.2 µs
  from 12.5), with 44 to 56% more calls and casts between instances
  (ROADMAP T7): these requests, calls, casts, replies and their answers
  travel in fixed layouts instead of CBOR, and keyvalue requests name a
  bucket by a handle the app asks for once (`Request::KvOpen`). The
  protocol is version 5: native apps built against an earlier
  `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
  `bulkhead_native::app::Ctx::kv_op` runs one of the four operations on
  a borrowed bucket name and key.
- A native-process app's requests cost 12 to 26% less (a bucket `get` about
  5.0 µs from 5.7, 16-core machine, 4 workers) and the node's CPU for one
  busy instance about a third less (ROADMAP T9): inside a
  callback, while no other native instance uses its tokio worker, the
  instance's task watches the app's rings for up to 5 µs before yielding,
  instead of yielding each turn and so waking an idle worker for nothing.
  `get_many` with large values costs up to 10% more.
- Native-process apps exchange frames with the node over a channel of
  shared memory instead of stdin and stdout (ROADMAP T1, spike S32): two
  byte rings in a memfd the app inherits as descriptor 3, with a pipe
  each way to wake a sleeping side (descriptors 4 and 5). Each side spins
  for `[native] spin_us` (new; default 20, 0 always sleeps) before it
  sleeps. At the default, a call to a busy instance costs 5 to 7 µs
  (from 17 to 20), a call between instances 13 µs (from 41 to 51) and a
  request from an app 4 to 5 µs (from 11 to 25) on the 16-core machine
  and the Raspberry Pi 5, for 1.5 to 1.9 times the CPU per call when many
  instances are busy; on the Pi with 100 busy instances that cost
  throughput, and `spin_us = 0` is about where things were (BASELINE.md).
  The protocol is version 4: native apps built
  against an earlier `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
  What a native app prints on stdout now goes to the log with its stderr,
  and its stdin is empty.
- A native-process singleton's process is killed when the node's lease
  ends while it is idle, not only during a callback: unlike a component,
  a native process can run threads between callbacks (ROADMAP Z4).
- A native-process app's call costs about half what it did: the node's
  instance task writes the app's stdin and reads its stdout itself, the
  app's callback thread reads its frames itself, and an instance keeps one
  callback-deadline timer and one ping timer instead of a timer per frame
  (on the Raspberry Pi 5, a call from 60 to 30 µs, a request from a
  callback 18 to 11 µs, calls per second at load 63,000 to 107,000; ROADMAP
  Z1, BASELINE.md). The app answers pings between callbacks; the node
  sends them only while the instance is idle, as before.
- Forked from Paddock (`../paddock`, commit 657ae61, 2026-10-31) as
  Bulkhead: an app server whose apps are native OS processes instead of
  WebAssembly components. Every crate, binary, path, environment variable
  (`BULKHEAD_*`) and protocol identifier is renamed, including the
  cluster's QUIC ALPN (`bulkhead`), so Bulkhead and Paddock nodes never
  join each other's clusters. Nothing else changes yet: removing wasmtime
  comes next. The section after this one is Paddock's unreleased history
  up to the fork.

### Added

- `ps`'s memory column and `bulkhead_memory_bytes` report native apps
  (ROADMAP Z9j): their cgroup's `memory.current`, or without one the
  resident set of the process and its direct children. Both read 0 for a
  native app before.
- `bulkhead-host`'s `test-apps` feature (ROADMAP Z9c): in-process test
  apps (`bulkhead_host::in_process`), written in Rust as `TestApp`s and
  loaded with `Runtime::load_in_process`, run inside their instance's task
  over the native protocol's frames, under the native lifecycle, and
  follow tokio's paused clock. `in_process::chaos::Chaos` is the chaos
  fixture's commands on it, and `in_process::conformance::Conformance`
  the conformance app's (ROADMAP Z9d), which the conformance suite now
  runs by default. For tests, not production nodes.
- A node accepts native apps built against the previous protocol version
  as well as its own (ROADMAP Z9a), so an app survives one node upgrade
  without a rebuild: version 12 nodes run version 11 apps. A frame newer
  than an app's version is never sent to it; the instance ends with a
  reason naming both versions instead. `bulkhead-native`'s
  `tests/protocol_versions.rs` holds every frame of both versions as
  golden bytes, so a change to an existing frame fails it.
- Every Rust example builds as a native program from the same source
  (ROADMAP Z8i): `ping-pong`, `counter`, `chaos`, `ledger` and the three
  `scada` apps gain a `native` feature and binary, beside `board`,
  `http-counter`, `tally`, `line-server` and the greeter's app.
  `examples.rs` and `scada.rs` (one node, and the pair's switchover) run
  every case against both builds. The new `bulkhead-modbus-client` crate
  is apps' client for the Modbus extension in both builds, and
  `scada/control` uses it in place of its own bindings. The tutorial's
  chapters 4 (tally) and 6 (counter) run natively with `BOARD=native`, and
  `bulkhead-soak scada --native` (`scripts/soak.sh --native`) runs the
  SCADA release cycle under faults with the native programs.
- Native-process apps may declare extensions (ROADMAP Z8h), granted by
  the operator by package as for a component. They call an extension's
  functions through the node: `bulkhead_sdk::extension::call` (or
  `Ctx::extension` on `bulkhead-native`'s app API) names the package and
  the function (`greet#hello`), with the parameters and the WIT result in
  CBOR. Extensions serve them with the new `Extension::call`, on the same
  per-instance state, grant and scope (`NativeCall`, `reply`,
  `NativeCallError`; an extension's `Crash` crashes the instance as a
  trap does). The Modbus extension and `examples/greeter` implement it;
  the greeter's app builds both ways through a client module, and its
  node test runs against both builds. The protocol is version 12
  (`Request::Extension`): native apps built against an earlier
  `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
- Native-process executables may declare `listeners` (ROADMAP Z8g):
  each accepted connection goes to an instance of the app's pool, in turn
  or, with `instances.routing = "hash:..."`, by the peer's address; the
  node passes the stream and runs the new `App::handle_connection`, and
  the instance reads it on `io-ready` notices, so one instance serves many
  connections. `max_connections`, the idle timeout (read from the
  kernel's `TCP_INFO`) and closing on stop stay the node's. Native apps
  with listeners may not passivate or be singletons, and an upgrade may
  not change their listeners. `bulkhead_sdk::connection::Handler` and
  `connection_handler!` serve a connection's bytes as they arrive and
  build both ways (a component instance per connection, or a native
  program); `examples/line-server` and `bulkhead-fixture-conn` use it,
  the example with a native binary (feature `native`), and `listener.rs`
  and `listeners.rs` run against both builds. The protocol is version 11
  (`ToApp::Connection`): native apps built against an earlier
  `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
- Native-process apps may declare `wasi:http/outgoing-handler` (ROADMAP
  Z8f): each request goes to the node, which sends it through the egress
  client components use, on the same rules (the `allow` list, methods,
  forbidden headers, the app's requests in flight, the address guard,
  timeouts, the system's roots and the CA file, no redirects), and
  answers with the whole response, its body up to 16 MiB.
  `bulkhead_sdk::http_client` works the same in both builds, and
  `Ctx::http` on `bulkhead-native`'s app API; `egress.rs` runs against both
  builds. The protocol is version 10: native apps built against an
  earlier `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
- Native-process apps may declare `wasi:sockets` (ROADMAP Z8e), on a
  component's rules, address guard and `max_sockets`: the node connects,
  resolves names, listens and accepts, and passes each TCP stream to the
  app on its descriptor socket, keeping a copy that it shuts down when the
  app closes the stream; listeners and UDP sockets stay in the node, which
  checks every datagram's destination and source. The node watches
  readiness and delivers `io-ready` as for a component.
  `bulkhead_sdk::net`'s `TcpStream` and `TcpListener` work the same in
  both builds; natively UDP is `Ctx::net` on `bulkhead-native`'s app API.
  `sockets.rs` runs against both builds. The protocol is version 9:
  native apps built against an earlier `bulkhead-native` or
  `bulkhead-sdk` must be rebuilt.
- Native-process apps may declare `bulkhead:sql` (ROADMAP Z8d): queries,
  statements and transactions over the protocol, on a component's terms
  (the grant, the manifest's datasources, the app's connection cap, the
  node's pool), with `bulkhead_sdk::sql` the same in both builds and
  `Ctx::sql` on `bulkhead-native`'s app API. A transaction is kept by the
  node under a number; dropping the SDK's handle rolls it back, and one
  still open when the instance exits is rolled back. `examples/tally`
  builds natively (feature `native`), and `tally.rs` runs against both
  builds. The protocol is version 8: native apps built against an
  earlier `bulkhead-native` or `bulkhead-sdk` must be rebuilt.
- Native-process apps may declare `wasi:filesystem` (ROADMAP Z8b): each
  preopened volume is a Landlock rule for `bulkhead-runner`, read-only or
  read-write as granted (a read-write volume executes nothing), and the
  app finds it, and the bundle's `priv/` files, where
  `BULKHEAD_PREOPENS` says. `bulkhead_sdk::files::path("/data/x")`
  returns the path to open in both builds (`bulkhead_native::preopens::path`
  on the app API); the runner takes `--write DIR`.
- `cluster_throughput` measures sends by kind (ROADMAP I4): `cast`,
  `try_cast` and `cast_timeout` from instances, native programs only,
  with how many sends returned `Ok` and how many arrived, and says so if
  a waited cast's `Ok` did not arrive. `CLUSTER_MAILBOX=<n>` sets every
  instance's mailbox, so casts can outrun their targets. Its fixture,
  `bulkhead-fixture-msgbench`, answers `sends:<pid>:<n>:<kind>`. Numbers in
  BASELINE.md (2026-11-05).
- Waited casts between nodes (ROADMAP I3): `cast_timeout` to an instance
  on another node waits there for room, carried by a new frame,
  `Frame::CastWait`, answered with `Frame::Reply`, so `Ok` means that
  node queued it. The sender waits 250 ms longer than the receiving node,
  so a timeout is normally that node's answer and the cast was not
  queued; only a late answer leaves it unknown. Past the link's
  `send_buffer_bytes` it fails at once with `overloaded`; a session that
  ends while it waits, or a peer one release older, gives
  `noconnection`. `Runtime::cast_timeout` does the same from an
  embedder's host. Wire protocol version 8: a node speaks 7 and 8, so it
  still talks to a 0.3.0 node, which cannot take a waited cast. A witness
  one release older now reads a lease release, so a planned switchover
  with one is as fast as with a witness of this build.
- `Ctx::cast_timeout` in the SDK and `bulkhead_native::app::Ctx::cast_timeout`
  (ROADMAP I2): a cast that, if the target's mailbox is full, waits up to a
  timeout for room (its bytes, then a slot, in arrival order), so `Ok`
  means the message is in the target's mailbox. `CastError::Timeout` when
  no room came; the timeout is capped at the sender's callback deadline,
  and the wait does not count against it. A cast to the sender's own pid
  never waits. Native programs only. To another node it waits there
  (ROADMAP I3, below). New probe
  `cast__wait` and histogram `bulkhead_cast_wait_seconds`. The native
  protocol is version 7 (`Request::CastWait`): native apps must be
  rebuilt. The conformance app answers `cast-wait` and `cast-wait-n`.
- `limits.mailbox_max_bytes` (ROADMAP I6, default `"64MiB"`): the bytes
  of message bodies an instance's mailbox may hold, beside the count
  `mailbox_max`. A cast, call or timer message that would go past it is
  treated as at a full mailbox (a cast dropped and counted, a call
  failing with `overloaded`). With only the count, one slow consumer
  could hold about 10 GiB of node memory with the defaults. A manifest
  whose `mailbox_max_bytes` is below its `message_max_bytes` is refused,
  so a manifest that set `message_max_bytes` above 64 MiB must now set
  `mailbox_max_bytes` too. New gauge `bulkhead_mailbox_bytes`, and
  `InstanceHandle::queued_bytes`.
- `Ctx::try_cast` in the SDK and `bulkhead_native::app::Ctx::try_cast`
  (ROADMAP I1): a cast that says whether it was queued, `Ok`, or why it
  was dropped, `CastError` (`Noproc`, `Noconnection`, `Overloaded` for a
  full mailbox or a link to another node over its budget, `TooLarge`,
  `AccessDenied`). For an instance on another node, `Ok` means the link
  took it, not yet its mailbox. Native programs only: a component's cast
  is still not told. It costs what a cast does. The node answers a cast
  it dropped with `Answer::CastFailed`, so the native protocol is version
  6: native apps built against an earlier `bulkhead-native` or
  `bulkhead-sdk` must be rebuilt. The conformance app answers
  `try-cast:<pid>:<command>`.
- Published buckets (ROADMAP T4): a shared bucket with `publish_ms` in its
  `[buckets.<name>]` node config is checked for changes that often, and
  each change's snapshot (a sealed memfd) is passed to every native
  instance that lists the bucket, which answers `get`, `get_many` and
  `exists` from it without asking the node: a read in 0.1 to 0.4 µs
  against 5 to 7 µs as a request, and 30 million reads a second from 16
  instances on the 16-core machine (BASELINE.md). Reads may be up to an
  interval behind, except an instance's own writes, which it reads through
  the node until a snapshot holds them. Components read the bucket as any
  shared one.
- A native app gets a descriptor socket beside its channel (descriptor 6,
  ROADMAP T3): the node passes descriptors there (`SCM_RIGHTS`), each
  before the frame that names it by id (`bulkhead_native::protocol::FdRef`),
  and the app takes one with `bulkhead_native::app::take_fd`. Nothing sends
  descriptors yet: published buckets (T4) and sockets (Z8e) will.
- `bulkhead bundle --program PLATFORM=PATH`, repeated, packs a
  native-process app's program for each platform (`linux-x86_64`,
  `linux-aarch64`), so one bundle serves a cluster of both architectures
  and can be built for another machine's (ROADMAP Z8a). `bulkhead bundle`
  and the node check that each program is an ELF file for its platform's
  architecture. A node refuses a bundle without its own platform's
  program with a message naming the platforms the bundle has. The
  bundle's output lists its platforms. `VerifiedBundle::open_for_platform`
  opens a bundle as a node on another platform would. WRITING_APPS.md
  covers cross-building.
- A comparison of components, native apps and BEAM: calls, casts and
  payloads within a node, between two node processes on one host and
  between a 16-core machine and a Raspberry Pi 5, and keyvalue buckets
  against ETS, five rounds each (BASELINE.md, 2026-11-01; ROADMAP C4).
  `cluster_throughput`'s instances get a 600 s callback deadline, since a
  native instance's casts to another node outlasted the default on the
  Pi, and `scripts/cluster_pair.sh` exits 0 after a successful run instead
  of with its second node's SIGTERM status.
- `scripts/beam_cluster.escript`: BEAM's reference for `cluster_throughput`,
  the same runs between two Erlang nodes over distributed Erlang, from a
  plain process and from gen_servers, over plain TCP or TLS distribution
  (`scripts/beam_cluster_tls.sh` makes the certificates);
  `scripts/beam_cluster_pair.sh` runs both nodes on one machine, and
  `scripts/bench.sh beam-cluster` runs it both ways (ROADMAP C3).
- `cluster_throughput` measures calls and casts between instances as
  apps make them, beside the host's, and runs native apps too
  (`CLUSTER_NATIVE=1`); its fixture is now `bulkhead-fixture-msgbench`,
  one SDK source built as a component and as a native program, in place
  of the chaos fixture. `scripts/cluster_pair.sh` runs its two nodes as
  two processes on one machine; `scripts/bench.sh` gains `cluster-native`
  and `cluster-pair`, and expands `R/` after a variable assignment, which
  `kv-rc` needed too (ROADMAP C2).
- `kv_cost` runs its keyvalue loops in a native app too (`KV_NATIVE=1`,
  `scripts/bench.sh kv-native`): `bulkhead-fixture-kvbench` builds as a
  native program from its source (feature `native`), and its `fill`
  writes batches of at most about 4 MiB (ROADMAP C1).
- Snapshots for native-process executables (ROADMAP Z7): protocol
  version 3 adds `SaveSnapshot` and `LoadSnapshot` frames, and
  `bulkhead_native::app::App` gains `save_snapshot` and `load_snapshot`
  (an SDK app's own, when built natively). A native executable may now
  upgrade in `snapshot` mode (the new version's process starts beside the
  old, which keeps running if the snapshot is refused), be passivated
  (`instances.passivate_after_ms`: its process ends until a message wakes
  a new one) and move with its state in a switchover; `bulkhead state`
  reads its state. The conformance suite's snapshot, upgrade and rollback
  cases now run in its native mode. A rustbridge plugin still takes no
  snapshot.
- The tutorial runs with the board as a native program: `BOARD=native`
  builds `bulkhead-runner` beside `bulkhead` and the board with its
  `native` feature, and bundles each manifest with
  `kind = "native-process"`; chapters 1, 2, 3 and 5 pass with it.
- The docs say what Bulkhead is now (ROADMAP Z6): the README and
  DESIGN.md describe apps as native processes, with components until
  parity, and DESIGN.md's "Instance model" says why a process per
  instance (spike S30's numbers) and what it costs; SECURITY.md compares
  the runner's fence with wasmtime's sandbox; MANIFEST.md, WRITING_APPS.md,
  ARCHITECTURE.md (the port's tasks since Z1) and the glossary follow.
- `examples/board` builds as a native program from the same source
  (feature `native`), and `crates/bulkhead/tests/board.rs` runs each of its
  node tests against that build too, on Linux: crash and restart with the
  watcher, hot standby, a singleton with `partner_url` and with standby
  forwarding, and a cluster bucket. Phase 5's exit (ROADMAP Z5).
- HTTP routes for native-process apps: a native app may declare
  `wasi:http/incoming-handler`, and its requests arrive as calls, as a
  component's do. `examples/http-counter` builds as a native program too
  (feature `native`), and `tests/http.rs` serves it through a node
  (ROADMAP Z4).
- `bulkhead-sdk` apps build as native programs from the same source: on
  Unix, `app!` also generates `bulkhead_main()` for a binary's `main`, and the
  SDK's process functions, keyvalue, watch, groups, config, secrets,
  metrics and logging go over the native protocol
  (`bulkhead_native::app::Ctx::current` reaches it from any code on the
  callback thread). `watch::Change` gains `carried`, `value` and
  `current()` for notices that bring the value. The conformance suite runs
  against the reference app built that way (`BULKHEAD_CONFORMANCE_NATIVE=1`,
  and in `scripts/check.sh test` on Linux); its snapshot cases pass with a
  note there (ROADMAP Z3).
- Process groups, config, secrets and metrics for native-process apps: a
  native app may declare `bulkhead:groups`, `wasi:config`,
  `bulkhead:secrets` and `bulkhead:metrics`, and `bulkhead_native::app::Ctx`
  answers them with the code a component's imports run. A callback's
  metric updates go to the node in one frame with its result, answered by
  nothing (ROADMAP Z2).
- Keyvalue for native-process apps: a native app may declare
  `wasi:keyvalue`, and `bulkhead_native::app::Ctx::bucket` gives it
  `wasi:keyvalue`'s and `bulkhead:watch`'s operations on the buckets its
  manifest lists, on a component's terms. A watch notice arrives as
  `Info::KvChanged` with the key's value and revision, so a copy kept by a
  watch needs no request per change. The native protocol is version 2
  (ROADMAP Z2).
- `native_cost` (`bulkhead-host` example, `bench.sh native`): native
  instances through `bulkhead-runner`: calls from the host and between
  instances, requests from a callback, casts and start time.
  `bulkhead-fixture-native` answers `selfs N` (N requests, timed) and
  `dumpable`.

### Fixed

- A datasource's pool never reused a connection (ROADMAP DA3, step 6;
  since the pool was the node's, before DA3): its reset, `ROLLBACK;
  DISCARD ALL` in one message, ran as an implicit transaction block,
  which `DISCARD ALL` refuses, so every reset failed and the pool opened a
  new connection, and Postgres a new backend, for each statement outside
  a transaction (about 3 ms on a Unix socket). `bulkhead-sql` sends
  `ROLLBACK`, then `DISCARD ALL`; a statement now takes about a tenth of
  the time (docs/BASELINE.md, 2026-11-15). Callers were isolated all the
  same: each statement had a session of its own. A test checks that a
  pool of one keeps one connection.

- Under the privileged helper a driver given two files in one directory
  (the admin key and the operators file, or an HTTPS certificate and its
  key) did not start: the node asked the helper to bind the directory
  twice, which it refuses. It is bound once now (ROADMAP DA7, step 5). The
  e2e scripts run `[admin]` and `[metrics]` under the helper.

- Under the privileged helper the node's own drivers (`bulkhead-ingress`,
  `bulkhead-resolve`) did not start: the node asked the helper to bind
  their program's directory, the runner's, which every instance's root
  shows and the helper's binds do not hold. The node no longer asks for
  the runner's directory; node config under `[priv]` names the helper's
  runner in `[native] runner`, beside which the node finds its drivers
  (the e2e scripts and unit headers say so, and install
  `bulkhead-ingress`). A built-in driver that cannot start is now the
  node's error at start: one instance is started on its own first and
  must start within 20 s, since the driver's supervisor never gives up
  and the node would otherwise wait about two minutes and run on without
  it. The ingress is stopped gracefully at shutdown, and the resolver on
  a reload, rather than killed.
- The resolver driver's streams to nameservers set `TCP_NODELAY` (ROADMAP
  DA9, step 5): a query is its length then its message, and each waited
  40 ms for the server's delayed ACK. `examples/lookup_cost` measures a
  lookup through the driver against `getaddrinfo` and hickory in-process
  (BASELINE.md, 2026-11-14).
- The resolver driver (ROADMAP DA9, step 4) answers a name the hosts file
  holds from the file alone, as libc's `files` source does, keeps one
  stream per nameserver for all its lookups (a burst of first lookups
  opened one each, past its `max_sockets`), and replaces a stream the
  nameserver closed. A lookup whose driver exits before answering is
  asked again until its timeout. `Runtime::resolve` resolves through
  `RuntimeConfig::resolver`.

- Under the privileged helper a driver app could not read its files (a
  key the node's user owns, mode 0640): it runs as a user of its own. The
  node now shares each driver file with its driver through the helper at
  its start and before `bulkhead reload-tls` or SIGHUP: the file gets the
  driver's group and `g+r`, and its directory, if the node's user owns
  it, `o+x` (search, no listing). A certificate replaced by rename, rather
  than rewritten in place, is read only once the driver restarts.

- On FreeBSD an app opening one of its preopened files a second time (a
  driver's certificate under `/driver/`) read nothing: the duplicated
  descriptor kept the first read's offset. A read now starts at the
  beginning, so the ingress driver's certificate reload works there.

- On FreeBSD, messages on the native channel's descriptor socket ended a
  record only with `MSG_EOR`, which the node did not set: two sent
  together could read as one there (FB1). Every seqpacket send now ends
  its record on FreeBSD; Linux ends one at every send.

- Node tests and the soak no longer fail now and then with `Address already
  in use`: the ports they give nodes come from below the kernel's ephemeral
  range, held by a lock file per process (`tests/common/ports.rs`), where a
  port picked by binding port 0 and released could be taken first.
- A planned switchover, or a failover, on a pair with replicated buckets
  could be refused for as long as the primary led. When the witness's
  answer to the primary's record of its partner out of date was lost and
  the partner then caught up, the witness kept the record while the
  primary took it for clear and never cleared it. The primary now counts an
  unanswered record as possibly held and clears it once the partner is in
  sync (found by the `scada` soak; S20's `RecordKnown`).
- A cluster connection to a peer that has gone now closes about
  `node_timeout_ms` × 2⅔ after the peer's last frame, even when its
  handshake was slow. QUIC stretched the wait to about nine times the
  handshake's round trip (16 s after a 1.8 s handshake), during which the
  node did not redial and a planned switchover's release to the witness
  could be lost, leaving the standby to wait out the lease.
- A native-process app's TCP streams (`wasi:sockets`) now close when the
  app is passivated: the process that held them has gone, and the node's
  copies had kept them open, unseen by any later process.

- A native-process app deployed on a node now receives its bundle's
  `priv/` files (`BULKHEAD_PRIV`) when its manifest declares
  `wasi:filesystem`, as a component does. A native manifest could not
  declare it before, so the variable was never set on a node.
- A native-process app run as an executable is no longer dumpable.
  `bulkhead-runner` made itself so, but `execve` reset it for the app, so
  a crashing app went through the system's core handler (the node saw the
  exit 0.1 to 0.3 s late) and other processes of the node's user could
  trace it. `bulkhead_native::app::serve` sets it again first (ROADMAP Q17,
  found by spike S30).
- On a `read_concurrency` memory bucket, `bulkhead:watch`'s `get` and
  `scan` read a key's value and its revision in two lookups, so a write
  between them returned the old value with the new revision: a mirror
  kept by revisions then skipped that write for good, and a
  compare-and-swap after such a `get` could overwrite a write it never
  saw. Each value is now read with its revision in one load (ROADMAP Q16,
  found by spike S28).

## Paddock, after 0.3.0 until the fork (657ae61, 2026-10-31)

### Added

- `read_concurrency` for memory buckets (manifest `buckets.<name>` and node
  config `[buckets.<name>]`), as ETS's: reads take no lock, so many
  instances read a bucket at once. With 4 and 16 readers, about three
  times the reads (2.5M/s against 0.7M on the 16-core machine, 1.7M
  against 0.5M on the Raspberry Pi 5); single reads cost 0 to 22% more,
  writes 13 to 54%, writes to one hot key about half. Readers may see part
  of a `set-many`, and a `scan` page holds each entry as of its own
  revision. Off by default; memory buckets only (spike S26). `bench.sh
  kv-rc` measures it.
- `kv_cost` (`paddock-host` example, `bench.sh kv`) and
  `scripts/beam_ets.escript` (`bench.sh beam-ets`): keyvalue memory buckets
  from a guest against ETS from an Erlang process, the same loops on both:
  single operations by bucket and value size, ordered reads, 1 to 16
  instances or processes on one bucket or table, bytes per entry,
  `get_many` batches, dependent reads, reads per call and readers beside a
  writer; ETS and `persistent_term` on the BEAM side
  (`paddock-fixture-kvbench`). `KV_ONLY=` runs one loop for a profiler.
- Ordered scans of keyvalue buckets, as ETS's `ordered_set`:
  `paddock:watch`'s `scan` reads a page of entries in key order (the bytes
  of their UTF-8) with their revisions, by prefix, start and end keys,
  upward or downward, resumed from a cursor; at most 1,000 entries and
  about 1 MiB a page, read at one revision. `paddock_sdk::watch::scan`
  (pages, or an iterator over every entry), `first`, `last`, `next` and
  `prev`, and the same in the Go SDK's `watch` package. Memory, disk and
  replicated buckets alike; a replicated bucket is read on this node
  (ROADMAP H5).
- `examples/board-go`: the tutorial's board app in Go, on the Go SDK, with
  the board's manifests plus the `wasi:filesystem` declaration TinyGo
  needs. `crates/paddock/tests/board.rs` runs every test against the Rust
  and the Go build, and upgrades a running Rust board to the Go one with
  the count kept; the tutorial's chapters 1, 2, 3 and 5 run with it
  (`BOARD=go`). The Go SDK's JSON now writes `<`, `>` and `&` unescaped,
  as serde does (`paddock.MarshalJSON`) (ROADMAP J4).
- `wake_cost` (`paddock-host` example, `bench.sh wake`): how long an
  instance woken by a cast, or a caller woken by a reply, waits while the
  instance that woke it keeps running. About 1 ms at p50 and 2 ms at p99
  on both machines, held in tokio's LIFO slot until the next epoch tick
  (BASELINE.md; ROADMAP B15).
- The Go SDK, `sdks/go` (TinyGo 0.43.0): the app callbacks, the process
  functions, envelopes with CBOR and JSON, snapshots in GUEST_FORMATS.md's
  format, HTTP requests and responses, and packages for keyvalue, watches,
  logging, config, secrets, metrics, groups and SQL. It frees what the
  host passes and its `build.sh` sets `-scheduler=none` (spike S21), and
  `template/paddock.toml` declares what TinyGo's runtime imports. Passes
  the conformance suite (ROADMAP J3).
- A conformance suite for guest SDKs (`paddock-host`'s
  `tests/conformance.rs`): 36 cases covering init, calls and casts,
  replies, timers, names, links, monitors and exits, snapshots, upgrade and
  rollback, limits, memory kept flat over many messages, health checks,
  log levels, keyvalue, watches, scans, groups, config, secrets and
  metrics, against an app that speaks the command protocol of
  `paddock-fixture-conformance` (the Rust SDK's app, run in CI).
  `PADDOCK_CONFORMANCE_APP=<component.wasm>` runs it against another
  language's app. WRITING_APPS.md has the table of cases each SDK passes
  (ROADMAP J2).
- `docs/GUEST_FORMATS.md`: every body a guest exchanges with the host
  beyond the WIT (SDK snapshots, HTTP requests and responses, health
  checks, batches, hash routing keys, the `log-level`, `failover-role`,
  `kv-changed` and `io-ready` host events, Modbus updates), with examples
  that tests in `paddock-sdk`, `paddock-host` and `paddock-modbus` check
  the code against (ROADMAP J1).
- `examples/ping-pong/languages`: the ping-pong example's `pong` app in Go
  (TinyGo), Python (componentize-py) and JavaScript (jco), with `build.sh`
  and `demo.sh`, which upgrades one `pong` from Rust to each in turn while
  the Rust `ping` calls it. WRITING_APPS.md gains "Apps in other languages".
  Not in CI.
- `max_core_instances_per_component` in node config (default 8;
  `RuntimeConfig::max_core_instances_per_component`): the most core module
  instances a component may contain before it fails to load in the
  pooling allocator. Python apps built with componentize-py need 14 (spike
  S22). The pool's total of core instances is now this times
  `max_instances` (was 4 times), so it never refuses an instance a free
  slot could hold.
- Free Store slots give their kept pages back to the kernel once no
  instance has started for `release_idle_after_s` (node config, 300 by
  default, 0 never; `RuntimeConfig::release_idle_after`), and on request
  (`Runtime::release_idle_memory`). Starts wait during a release instead of
  finding the pool full. Metrics: `paddock_pool_live_memories`,
  `paddock_pool_warm_slots`, `paddock_pool_resident_bytes`,
  `paddock_pool_released_bytes_total`. A wake after a release costs the
  page faults `keep_resident` saves (BASELINE.md). wasmtime 50 releases
  nothing on Linux before 6.13 when more than one slot is warm.
- Tutorial chapters 5 and 6 (`examples/tutorial`): the board on a
  replicated bucket, kept through the primary's loss with no change to
  the app, and a hot upgrade of the counter (v1 to v2 with its state, a
  refusing v3 reverted, a refused rollback, `rollback --restart`).
- Docs checked against the code for Phases 2 and 3 (ROADMAP W1, W2):
  capabilities at a glance in MANIFEST.md, the remote admin API in
  OPERATIONS.md, testing an app at three levels in WRITING_APPS.md,
  ARCHITECTURE.md and SECURITY.md finished, DESIGN.md's phase labels
  replaced by what is built.
- `app_cost` (`paddock-host` example, `bench.sh app`): ordinary app code
  (serde JSON, a regex scan, Markdown rendering, a `BTreeMap`) from the new
  `paddock-workload` crate, run natively, in Paddock
  (`paddock-fixture-workload`) and as a core module with epoch checks off
  and on. In Paddock it runs at 1.4 to 2.6 times native; the epoch checks
  alone cost 1.19 to 1.71 times (BASELINE.md; ROADMAP B11, B13).
- `docs/GLOSSARY.md`: the terms the docs and code use, with the two
  meanings of "epoch" (the wasmtime epoch tick and the failover epoch) kept
  apart.
- Benchmarks of what running in Wasm costs, each a `paddock-host` example
  and a `scripts/bench.sh` entry: `timer_cost` (`send-after` and guest
  sleep lateness against a native tokio sleep, idle and loaded; clock reads),
  `restart_cost` (a crash or kill to the restarted instance's first reply;
  upgrades by state size), `heap_cost` (heap growth, memory held live and
  after exit, slot reuse, passivated state by size) and `compile_cost`
  (compile time by component size, and cached loads); and
  `scripts/beam_baseline.escript`, the same shapes on Erlang/OTP for
  reference (`bench.sh beam`).
- `call_split` (`paddock-host` example, `bench.sh call_split`): where an
  empty call's time goes, as wall time, on-CPU time, context switches and
  time inside the callback, against a bare tokio request and reply.
- `scripts/soak.sh` samples each node process's resident memory every
  10 s: `memory.csv` in the soak directory has every sample, and each
  run's summary line the largest growth after a process's first minute
  (ROADMAP B11).
- `quic_floor` runs its server and client on two machines (`serve
  ADDR:PORT`, `connect HOST:PORT`), and adds a bare UDP echo as the floor
  under QUIC (ROADMAP B11).
- `cluster_throughput` runs its two nodes on two machines (`keys DIR`,
  `serve DIR ADDR:PORT`, `connect DIR ADDR:PORT SEED:PORT`), and counts
  casts handled against an instance's count before the burst, so one
  `serve` takes several runs (ROADMAP B11).
- `replication_cost` runs the pair on two machines (`keys DIR`, `primary
  DIR NODE1:PORT WITNESS:PORT`, `standby DIR NODE2:PORT WITNESS:PORT`),
  the two processes handing over through the replicated bucket (ROADMAP
  B11).
- The chaos fixture's `timed`, `lateness`, `clock` and `ballast` commands,
  for those benchmarks; its snapshot carries the ballast after a marker,
  and reads snapshots without one as before.

### Changed

- Keyvalue operations from a guest are cheaper: reads 28 to 51% on the
  16-core machine and 18 to 38% on the Raspberry Pi 5, writes 13 to 41%
  and 9 to 17%. Reads (`get`, `exists`, `list-keys`, `get-many`, and
  `paddock:watch`'s `get`, `revision` and `scan`) are bound as synchronous
  host functions; memory buckets are found without building a key, each
  behind its own lock instead of one for the node; an overwrite or delete
  reads the old value's length, not the value (spike S25).
- `paddock status` warns that a manifest field "is not enforced" instead
  of naming the phase that would enforce it: Phases 2 and 3 are done, and
  what is left (global names, `all-nodes` placement and labels, the
  unenforced limits) is parked or unscheduled. `paddock_bundle::Phase` is
  gone; `Capability::enforced` replaces `Capability::phase`.
- `baseline` prints idle memory per instance proportionally (PSS) as well
  as resident: resident memory counts the component's memory image once
  per instance, which made the Pi's idle instance look like 109 KiB
  against 57 KiB proportionally (BASELINE.md; ROADMAP B13).
- toml 1 (manifest, node config and policy parsing), rustyline 19
  (`paddock shell`), wasip2 2 (`paddock_sdk::http_client`, the HTTP
  fixtures) and rstest 0.28. toml already read TOML 1.1 and still does,
  with the same errors for duplicate keys and bad digit separators;
  wasip2 2 binds the same WASI 0.2.12 interfaces (ROADMAP Y4).
- minisign 0.10, here and in rustbridge-bundle, so bundles still verify
  with one copy. Keys and signatures are unchanged: existing signing keys
  and signed bundles work as they are (ROADMAP Y3).
- redb 4 (disk buckets and the replicated log). The file format is unchanged:
  a node's existing `kv/` file opens as it is, and a build on redb 3 still
  opens a file redb 4 has written to (OPERATIONS.md; ROADMAP Y2).
- wasmtime 50 (with `wasmtime-wasi` and `wasmtime-wasi-http`), wasmparser
  and wit-parser 0.261 (wasmtime 50's line), and wit-bindgen 0.63 for
  guests and the SDK; the spikes workspace moves with them (ROADMAP Y1).
- A call no longer arms a timer when its reply arrives before the caller
  next runs: `InstanceHandle::call` yields once first, then waits on a
  timer at the same deadline. About 8% off an empty call (ROADMAP B12).
- A kill reaches an instance's task through a flag and a waker set once,
  instead of a `watch` future built for every callback: about 8% off an
  empty call on one worker (ROADMAP B12). New dependency: `atomic-waker`
  (Apache-2.0 OR MIT), already in the graph through h2.
- The callback deadline and `paddock_callback_guest_seconds` count the time
  an instance's task spends running a callback, guest code and host work
  that does not wait, where they counted wall time less time inside host
  functions. Waiting for a worker after a preemption no longer counts; a
  host function's work before it waits now does. No Store call hook (and
  no wasmtime `call-hook` feature): 1.5 to 3% off an empty call (ROADMAP
  B12).
- The caller of the call an instance is handling waits in a slot; the
  pending-reply map holds only callers left waiting by `noreply`. 3 to 8%
  more empty calls per second across a pool (ROADMAP B12).
- `call_split allocs` counts heap allocations per call.
- Components compile on every core (wasmtime's `parallel-compilation`):
  release components 2.6 to 3 times faster on a Raspberry Pi 5 and 7 to 9
  times on a 16-core machine, for about 25% more CPU in all (ROADMAP B10).
  New dependencies: `rayon`, `rayon-core`, `crossbeam-deque` and
  `crossbeam-epoch` (MIT OR Apache-2.0).
- A freed Store slot keeps the pages its last instance wrote, zeroed, up to
  `keep_resident` (node config; `RuntimeConfig::keep_resident`, default
  `MemoryProfile::keep_resident`: 16 MiB with the standard profile, none
  with dense), so the next instance on it takes no page faults for them.
  Waking a passivated instance with 1 MiB of state and an upgrade with
  1 MiB take less than half as long; free slots hold that memory
  (ROADMAP B10).
- The minimum Rust version is 1.99.0 (was 1.96.0), so dependencies resolve
  to current releases; the lock files of the workspace, fuzz and spikes are
  updated within semver.

### Fixed

- An upgraded instance that passivates now wakes on the version it was
  upgraded to. It woke on the version it was started with, given the new
  version's snapshot, while `ps` showed the new version, so a release of
  an app with `passivate_after` reverted at each instance's next wake. The
  old version's code and memory image are now freed when the upgrade
  succeeds, not when the instance exits (ROADMAP Q15, found by spike S27).
- A caller woken by a reply, or an instance woken by a cast, no longer
  waits up to an epoch tick (1 to 2 ms) while the instance that woke it
  goes on with its queued messages: the instance moves the woken task off
  its worker's LIFO slot, where idle workers could not take it. About
  0.1 ms instead of up to 2 ms on the Raspberry Pi 5; empty calls from many
  callers to a few instances lose 9 to 17% of their rate (ROADMAP B15,
  BASELINE.md).
- Cluster connections: a node whose peer replaced their connection (a
  redial) could see the old one closed before the new one was set up on
  its side, and then dial a third connection 100 ms later, which replaced
  the new one and ended the session again. It now waits for the new one
  (up to the idle timeout) before redialing. And while a peer was still
  reachable by heartbeats but had no connection, the process groups'
  snapshot, which could not be sent, ended the session at every heartbeat
  until the node timeout: links, monitors and calls made meanwhile ended
  with `noconnection`, and `NodeEvent::Down` repeated. An unsent snapshot
  is now sent again the next round instead.
- `scripts/check.sh msrv` builds in its own target directory,
  `target/msrv`. When the MSRV toolchain was the same rustc build as
  stable, it shared artifact hashes with the other checks in `target/`,
  and one could read the other's stale metadata (a field just added
  reported as missing, or a crate not found by clippy) until `cargo clean
  -p` on that crate.
- `connection____replaced_by_a_redial` (paddock-host's QUIC tests) waits
  for node 1 to hold one connection to node 2 instead of checking at once:
  it failed on a CI runner with none held for a moment after the redial
  (ROADMAP, stage 5: cluster connections).
- Two tests that failed once each under `scripts/check.sh`'s load. The
  native runner test now waits for every stderr line before checking them
  (`Port::exit_code` joins the thread that copies them). The board, SCADA
  and failover tests that start `paddock node` processes wait up to 30 s
  for the admin socket instead of 10, and fail at once with the node's log
  if it exits first (`common::wait_for_socket`), instead of a later error
  with no cause.
- The workspace builds on macOS and Windows again: the native-app code,
  `paddock-runner` and the native test fixture, the serial pty, the
  native program's file mode and the admin client compiled Unix- or
  Linux-only APIs there. Native apps stay Linux only; elsewhere a deploy's
  instances fail to start with a message saying so.
- The random distribution simulation no longer fails a call that succeeds
  while its node stops refusing frames to the target: a call takes
  simulated time, and a heal just before it can let a heartbeat clear the
  node's unreachable mark before the call is sent (nightly seeds 19274
  and 19494). The model was wrong, not the runtime.

## [0.3.0] - 2026-10-23

The first tagged version: a research release, not feature complete, with
unstable APIs and formats.

### Changed

- Every workspace crate takes its version, 0.3.0, from the workspace.
- `README.md` states that Paddock is a research project without support.
- rustbridge comes from its `experiment/wasm` branch on GitHub again, with
  zip 9; the fuzz workspace's lock file moves from zip 8.6 to 9.0.5.
- The workspace requires tokio 1.54 (the serial tty layer needs
  `AsyncFd::register`, from 1.53.3).
- CI and fuzz workflows run with a read-only token.
- `docs/SECURITY.md` says how to report a vulnerability.

### Added

- `wit/runtime.wit`: the `paddock:runtime@0.1.0` app contract (`types`,
  `process`, and the `app` world).
- Tests that enforce the contract's rules: synchronous functions only, no
  `stream`/`future`, no `wasi:io` types, and an `access-denied` error on every
  capability function.
- `paddock-fixture-echo`, the smallest app implementing the `app` world.
- CI: tests on Linux, macOS and Windows, guest component checks, MSRV 1.96.0,
  cargo-deny, fmt and docs, and a weekly run against fresh dependencies.
- `paddock-manifest`: the full app manifest model (every section, including
  fields for later phases), with defaults, path-aware parse errors, validation
  that reports every broken rule, and a list of fields Phase 1 does not enforce.
- `paddock-bundle`: opens `.rbp` 1.2 bundles, verifies signatures against
  operator-trusted keys only, checks checksums and the component's world, and
  reads the `appserver` section.
- Deploy-time import inspection: a component importing an interface its
  manifest does not declare, or that no host provides, is refused.
- Operator policy (TOML) and the effective grant: imports ∩ manifest ∩ policy,
  with ungranted capabilities marked for deny stubs.
- `paddock-host`: the instance runtime. A pooling-allocator engine sized from
  node config (standard or dense memory profile), an epoch ticker, pids with
  incarnations, a process table, and instances that run `init`, handle calls
  and casts one at a time under a per-callback deadline, and run `terminate`
  on a graceful stop. Traps, memory and table limits, deadlines and kills end
  an instance with an exit reason; a full mailbox fails casts and calls with
  `overloaded`.
- `paddock-fixture-chaos`: a guest that traps, spins, allocates or fails on
  request, for exit-path tests.
- Messaging: guest `cast`, `call` (with timeout, `noproc` for dead or stale
  pids, the target's exit reason if it dies mid-call) and `reply` for deferred
  answers; `send-after` and `cancel-timer` timers delivered to `handle-info`;
  a node-local registry (`register` limited to the manifest's
  `registered_names`, `whereis`, names released on exit). `Runtime` gains
  `whereis`, `call` and `cast`.
- `message_max_bytes` is enforced; an oversized body fails with the new
  `too-large` call error. Casts dropped for a full mailbox are counted
  (`InstanceHandle::dropped_messages`).
- Links, monitors and exit signals: `link`, `unlink`, `trap-exits`,
  `monitor`, `demonitor` and `exit` follow OTP's propagation rules. Exit and
  down notifications never drop.
- Host-native supervisors (`Runtime::start_supervisor`): `one_for_one`,
  `one_for_all`, `rest_for_one` and `simple_one_for_one`; permanent,
  transient and temporary children; restart intensity with escalation;
  backoff with jitter; nested supervisors.
- Apps (`Runtime::start_apps`): dependency order (with version checks and
  cycle detection), a root supervisor per app built from its manifest,
  status (`running`, `failed` with the escalation reason, `stopped`), stop in
  reverse order, and instance pools with round-robin and JSON/CBOR hash
  routing. `whereis` on an app's name returns a pool member.
- Host services: `wasi:logging` (level cap, per-app rate limit, tagged
  records), stdout/stderr captured as tagged logs, `wasi:config`,
  `wasi:keyvalue` (memory and redb disk buckets, per-app namespaces, byte
  quotas, `increment`, batch calls) and `wasi:filesystem` preopens (`/priv`
  read-only, volumes read-write). Ungranted capabilities are denied per
  instance; interfaces no host implements get typed deny stubs. Vendored WIT
  for the draft interfaces lives in `wit/vendor`.
- `RuntimeConfig::data_dir` enables disk buckets. `InstanceSpec::new`,
  `with_granted` and `resolve_preopens`.
- Hot upgrade: `InstanceHandle::upgrade` swaps an instance's component
  between callbacks through `save-snapshot`/`load-snapshot`, keeping its pid,
  links, monitors, names, timers and waiting callers; any failure after the
  snapshot keeps the old version. `Apps::upgrade` rolls an app out in
  `snapshot` or `restart` mode, in batches, stopping and reverting on a failed
  instance or too many restarts; `Apps::rollback` returns to the previous
  version. `validate_upgrade` refuses other apps, the same version, a world
  change, versions outside `from_versions`, and unapproved new capabilities.
- Supervisors can replace a child's spec, with or without restarting it
  (`replace_child`, `replace_template`), and count their restarts.
- `paddock-node`: the node daemon. TOML node config (trusted keys, policy,
  volumes, per-app config overrides), a deploy store with bundles, `priv/`
  files and desired state, restore on restart, an audit log, and the admin API
  (JSON over HTTP on a 0600 Unix socket): deploy, list, status, stop, start,
  remove, kill, upgrade, rollback, logs, ps and call.
- `paddock` CLI over the admin API, with text and `--json` output.
- `paddock-api`: the admin API's request and response types and a client.
- Bundles' `priv/` files are verified against the signed manifest's checksums
  and extracted for `/priv`; an unlisted or altered file refuses the deploy.
- `AppDeployment` carries its `InstanceSpec`; `Apps::add` and `Apps::remove`
  change a running set; instances report app, version and queue depth;
  `Runtime::instances`; `Pid` parses from text.
- `wit/runtime.wit`: `info` gains a reserved `host-event(tuple<string,
  envelope>)` case, so later host events reach `@0.1.0` guests.
- `paddock-sdk`: write apps in Rust with the `App` trait, `Ctx` (every
  `process` function), typed envelopes (CBOR, JSON, text), logging macros, and
  `paddock_sdk::app!`. `#[derive(Snapshot)]` (`paddock-sdk-macros`) gives
  versioned snapshot state with a `migrate` hook.
- Examples written with the SDK: `counter` (v1, v2, broken v3), `ping-pong`
  (typed CBOR calls, registry, monitor) and `chaos`, each with a
  `paddock.toml`.
- `paddock bundle` builds a signed `.rbp` from a component and `paddock.toml`
  (refusing undeclared imports, adding `--priv` files), and `paddock keygen`
  creates minisign keys.
- `paddock state <pid>` (`GET /v1/instances/{pid}/state`): an instance's
  state through `save-snapshot`, shown as JSON for SDK snapshots, JSON or text
  bodies, or hex (`InstanceHandle::snapshot` in `paddock-host`).
- `paddock log-level <app> <level|reset>` (`POST /v1/apps/{app}/log-level`):
  change an app's log level at run time, audited (`Runtime::set_log_level`).
- `paddock cast <app> <body>` (`POST /v1/apps/{app}/cast`), and a `DROPPED`
  column in `paddock ps` (`InstanceInfo::dropped`): casts lost to a full
  mailbox.
- A node holds an exclusive lock on `<data_dir>/node.lock`; a second node on
  the same data directory is refused.
- `crates/paddock-node/tests/exit_criteria.rs`: every Phase 1 exit criterion
  as a test against a running node.
- `docs/BASELINE.md` and `paddock-host`'s `baseline` example: call latency,
  cast throughput, instantiate time and idle memory per instance.
- `fuzz/`: cargo-fuzz targets for bundle opening, manifest parsing, small
  parsers, hash-routing keys and sequences of process operations on live
  instances, run nightly in CI.
- `docs/GETTING_STARTED.md`, `docs/WRITING_APPS.md` and `docs/MANIFEST.md`.
- `docs/ROADMAP.md`, the single plan for remaining work, replacing
  `docs/PHASE1_PLAN.md`.
- `paddock rollback --restart` and `paddock upgrade --restart` (API:
  `restart=true`): move instances by restart whatever the manifest's upgrade
  mode, discarding in-memory state. A refused snapshot rollout suggests the
  flag, and the audit log records `restart_requested`.
- Baseline harnesses `epoch_cost` (epoch-interruption overhead on guest
  compute) and `pool_load` (concurrent clients against a pool), with results
  in `docs/BASELINE.md`. The chaos fixture's `busy:<n>` command gives a call
  a fixed amount of guest work.
- Host-object quotas per instance: manifest `limits.timers_max`,
  `monitors_max`, `links_max` and `pending_calls_max`, with node defaults
  under `[limits]` (10,000 each) that are also the most a manifest may ask
  for. Over a limit, the instance crashes with `timer_limit`,
  `monitor_limit`, `link_limit` or `pending_call_limit`. Timers whose message
  was dropped by a full mailbox no longer stay counted as pending.
- Process groups on one node (`paddock:groups@0.1.0`, `wit/groups`): `join`,
  `leave`, `members` and `publish`, which casts one copy to each member. The
  capability's manifest scope lists the groups an app may join and publish
  to. Instances leave their groups on exit and keep them across upgrades.
  `limits.groups_max` and node `[limits] groups_max` (default 1,000). SDK
  feature `groups` (`paddock_sdk::groups`).
- Shared keyvalue buckets: node config `[buckets.<name>]` (durability,
  quota, `scope = "node"`), manifest `wasi:keyvalue` `shared.<name> = "ro"`
  or `"rw"`, and policy `buckets = [...]`. Apps granted a shared bucket see
  one copy; read-only grants refuse writes. Deploys report shared buckets as
  `bucket:<name>` and refuse ones the node does not configure.
- Keyvalue revisions: each change raises a bucket's revision and stamps the
  keys written, in memory and on disk (groundwork for watches, H4).
- `paddock:watch@0.1.0` (`wit/watch`), under the `wasi:keyvalue`
  capability: reads with revisions, compare-and-swap and compare-and-delete
  on a revision, and watches on a key or prefix that deliver conflated
  `kv-changed` host events, resumable from a revision (`too-old` when the
  bucket cannot replay). `limits.watches_max` and node `[limits]
  watches_max` (default 1,000). SDK feature `watch` (`paddock_sdk::watch`).
- `watch_cost` baseline harness (`paddock-host` example).
- Extensions can run node-level work: `Extension::start` with an
  `ExtensionNode` (node config from `[extensions."<package>"]`, casts to
  apps by pool routing, a stop signal); `Runtime::start_extensions`.
- Modbus TCP extension (`crates/paddock-modbus`, `paddock-modbus:modbus`),
  in `paddock node` by default (`modbus` feature): polls devices from node
  config and casts changed points per device and scan to an app, reports
  devices offline, lets apps read and write listed devices, and serves
  registers to Modbus masters. `modbus_load` throughput harness.
- `examples/scada`: a hash-routed `points` pool keeping Modbus points in a
  shared bucket, and an `hmi` connection handler answering over a listener.
- HTTP ingress (`paddock_host::http`, node config `[http.<name>]`): apps'
  `wasi:http/incoming-handler` routes (host, path prefix, `hash_header`,
  `max_body`, `timeout_ms`) receive each request as a call, granted by
  policy without an import; failures map to 404, 413, 502, 503 and 504.
  SDK feature `http` (`paddock_sdk::http::{Request, Response}`);
  `examples/http-counter`. Each `[http.<name>]` address caps connections
  (`max_connections`) and the time to send headers (`header_timeout_ms`)
  and a body (`body_timeout_ms`, 408), and refuses app replies over
  `max_response` (502).
- Secrets (`paddock:secrets@0.1.0`, `wit/secrets`): names listed in the
  manifest, granted by name in policy (`secrets = [...]`), bound in node
  config to a file or environment variable (`[secrets.<name>]`), read on
  every call and never logged. SDK feature `secrets`.
- Metrics (`paddock:metrics@0.1.0`, `wit/metrics`): app-defined counters,
  gauges and histograms per app (`<prefix>_<name>`, `app` label,
  `max_series`), host counters per app (callbacks, guest time, exits,
  drops, instances, memory, mailbox depth) and HTTP ingress counters, in
  the Prometheus text format: `paddock metrics`, `GET /v1/metrics`, and
  `GET /metrics` on node config's `[metrics] address`. SDK feature
  `metrics`.
- HTTPS for the ingress: `tls = [{ cert, key, hosts }]` per `[http.<name>]`
  (rustls on ring), certificates chosen by SNI, reloaded when their files
  change (`tls_reload_s`), on SIGHUP, or with `paddock reload-tls`; a broken
  file keeps the old certificates. Requests carry `scheme`.
- QUIC between nodes (`paddock_host::transport::quic`, quinn on rustls with
  ring): pinned Ed25519 keys instead of a certificate authority (TLS 1.3 raw
  public keys, a peers file per node), a versioned CBOR wire format
  (`transport::wire`), control and data streams per pair, redialing, and a
  graceful leave. Node config `[cluster]` gains `key`, `peers` and
  `identity_reload_s`; `seeds` are addresses. `paddock cluster keygen`,
  `paddock cluster pubkey`, `paddock members` (`GET /v1/cluster`); calls and
  casts by pid reach other nodes.
- `examples/board`: a counter on a shared disk bucket over HTTP, with a
  crash endpoint and the answering pid in every reply, plus a watcher that
  logs each change (one component, two manifests).
- `examples/tutorial`: chapter scripts with pauses and printed commands.
  Chapter 1 crashes the board app and restarts its node (the count
  survives); chapter 2 kills the primary of an HA pair (the app moves, its
  disk bucket does not; a load balancer health check reaches the primary).
  Chapters 3 (hot standby, after D4) and 4 (replicated buckets) are
  outlined.
- `examples/failover`: a demo script that fails a singleton over between
  three `paddock node` processes, killing the primary with SIGKILL.
- Failover on the node: `[failover]` (partner, arbiter `witness`, `paths` or
  `operator`, lease and margin) makes a node one of an HA pair, and
  `[witness]` (on a node with cluster role `witness`) arbitrates one.
  `placement.mode = "singleton"` apps run only on the primary while it may
  run them, start from `init` on promotion and are killed at once when it
  may not; `hot-standby` apps run on both nodes and receive
  `host-event("failover-role", "primary" | "standby" | "down")`. The epoch
  and the witness's state are synced to disk before they are acted on.
  `paddock failover` (`GET /v1/failover`) and `paddock failover confirm`
  (`POST /v1/failover/confirm`). Deploy warnings now name only the placement
  fields still unenforced (`all-nodes`, labels, `spread`).

- `scripts/check-secrets.sh`: scans tracked files, and with `--push` the
  lines added by unpushed commits, for private keys, access tokens,
  passwords, credentials in URLs, email addresses other than the
  repository's authors, the local user and host names, private links, and
  key-like, large or binary files. Run in CI and before every push; usable
  as a pre-push hook.
- `scripts/check.sh`: every check of the Definition of Done as one command,
  with a one-line result per check (`--quick` for fmt, clippy, conventions
  and the tests; or named checks). Also checks what clippy does not: test
  names, test file layout and headers, and a CHANGELOG entry for changes to
  `crates/`, `examples/` or `wit/`. Guest crates are found from the
  workspace instead of a list. CI runs its checks through the script.
- `scripts/soak.sh --hours N` and `paddock-soak`: hours of fault injection,
  not run in CI. Each round runs the simulation's random scenarios and
  failover schedules from new seeds; a witness and a pair as `paddock node`
  processes behind user-space UDP proxies that cut, hold or drop each
  direction, with `SIGKILL` and `SIGSTOP` of nodes, failing on any moment
  when both nodes ran the singleton or a heal after which other than one
  runs it; and the chaos example on a node, which must stay responsive with
  bounded memory. A failed run keeps its seed and logs.
- The workspace builds and its tests pass on aarch64 Linux (Raspberry Pi 5,
  Ubuntu 26.04, 2026-10-10: 791 passed, as on x86_64), built on the Pi. Run
  by hand; CI does not cover arm64 yet.
- `scripts/check.sh`'s `test` check runs every test binary
  (`--no-fail-fast`), so one failure no longer hides the rest.
- Node config `cluster.advertise`: the address other nodes reach this node
  at, when it is not `cluster.address` (NAT, port forwarding, a proxy).
- A node logs `singleton starting` before a singleton's `init` runs, also
  when it starts at deploy, and `cannot start singleton` when that fails.
- Modbus server `allow`: the masters' addresses or networks it accepts,
  loopback only by default. A master not listed is refused.
- `paddock_host::{parse_cidr, cidr_contains}` for extensions' node
  configuration.
- Node config `log_format = "json"`: one JSON object per line on stderr,
  for log collectors. Text output has colour only on a terminal.
- Node config `[limits] log_records_per_sec` (default 1000): every app's
  log budget, `wasi:logging` records and captured stdout and stderr lines
  together. An app's `rate_limit_per_sec` can only lower it.
- The failover simulation's random schedules start from
  `PADDOCK_SIM_FAILOVER_FIRST_SEED` (default 0).
- `InstanceSpec::bound_to_lease`, set for `singleton` apps.
- Node config `[cluster] incoming_calls_max` (default 10000): the most
  calls from one peer handled at once; beyond it a call is answered
  `overloaded` (`RuntimeConfig::incoming_calls_per_peer`).
- `paddock_bundle::check_key_permissions`, and the `UnsafePath` bundle
  error.
- Fuzz targets `wire_packet`, `failover_status`, `http_reply`,
  `state_view` and `modbus_request`, run nightly with the others.
- Compiled components are kept under `data_dir/compiled/<app>/<version>/`,
  so a restart reads them instead of compiling every app again; removed with
  their version, and pruned at start. `Runtime::load_cached` and
  `Runtime::load_connection_cached` in `paddock-host`.
- `paddock` cargo features `http` (the HTTP ingress), `tls` (HTTPS) and
  `probes`, on by default; `paddock-host` features `http` and `tls`. A node
  built without one refuses node config or apps that need it.
- `scripts/check.sh features`: the node with no optional feature, and with
  HTTP but no TLS, builds clean.
- `docs/OPERATIONS.md` (paths, environment variables, signals, backups) and
  `examples/systemd/paddock.service`.
- `Mesh::lose_next` (`paddock_host::transport::memory`): lose the next
  frame between two nodes that a predicate matches, for tests.
- Tests for: the singleton gate (deploy to a primary; upgrade, rollback and
  removal of a held singleton; a refused start; an epoch that cannot be
  kept), failover after a lost grant (refused, step down, resume) and a
  standby standing down when its partner says `Down`, the Modbus guest
  interface, links cascading along a chain, watches ended when their
  instance exits, and secret values absent from every log record and error.
- `Apps::check_add`: whether `Apps::add` would accept an app, without
  starting it.
- Modbus server `max_connections` (default 32): masters connected at once;
  more are closed on accept, with one warning each time the server fills.
- Tests that drive failover transitions one at a time against a fake
  environment (`failover::node`'s `Env` trait), among them `NotYet` to a
  node that is down, and one where a pool's supervisor exits mid-rollout.

- `paddock --json ps` lists each instance's links and monitors (`links`,
  `monitoring`, `monitored_by`), as its node records them;
  `Runtime::links` returns them.
- `scripts/soak.sh` runs `paddock-soak cluster`: three member nodes behind
  UDP proxies, their instances linking, monitoring and killing each other
  at random under link cuts, holds and loss, `SIGKILL` and `SIGSTOP`; after
  each heal, every link and monitor must be listed on both of its nodes and
  name a live instance (`--cluster-minutes`, `--only cluster`).

- Health checks (manifest `health`): the host calls each instance with a
  `paddock/health` envelope every `interval_ms` and kills it as
  `crashed: unhealthy` after `failure_threshold` failures in a row (a reply
  other than `ok`, an error, or no reply within the interval); its
  supervisor restarts it. `paddock-sdk` answers from `App::health`,
  healthy by default. The app world is unchanged.

- SQL datasources (ROADMAP E5): `paddock:sql` (`wit/sql/sql.wit`) lets an
  app run Postgres statements on datasources the node binds
  (`[datasources.<name>]`: address, password from a node secret, TLS with
  a CA file, pool size, timeouts, a result size cap). `query`, `execute`
  and a `transaction` resource (dropping it rolls back, as does the
  instance exiting); parameters bound and sent as text for the server to
  convert; result columns as booleans, integers, floats, text and bytes,
  with dates, times, `numeric`, `json` and `uuid` as text. The manifest
  names each datasource with a connection cap per app
  (`capabilities."paddock:sql".datasources`), and policy grants each
  (`datasources`). Pooled connections are reset before reuse. Cargo
  feature `sql`, on by default; `paddock_sdk::sql` behind the SDK's `sql`
  feature. `examples/tally` keeps a counter in Postgres, each change in one
  transaction, and tutorial chapter 4 (`04-database.sh`) runs it as a
  singleton on an HA pair: the count survives `kill -9` of the primary.
  The tests start a scratch Postgres as the current user and skip without
  one.
- Cluster shell (ROADMAP P1): `paddock shell` runs `paddock` commands at a
  prompt (rustyline: history in `~/.config/paddock/history`, completion of
  commands and contacts), against the admin socket or `--remote`;
  `connect <name|id|local>` moves the session to another node listed in a
  contacts file (`--contacts`, `PADDOCK_CONTACTS`, default
  `~/.config/paddock/contacts.toml`: each node's admin address and pinned
  key, and the operator's key), and `members` then names each node's
  contact. Ctrl-C stops the command running, not the session.
  `deny.toml` allows BSL-1.0 for rustyline's Windows-only clipboard crates.
- `paddock events` (`GET /v1/events`): the node's events as they happen,
  one JSON object per line over a chunked response (on the socket and the
  remote admin API): audit records as they are written, instance exits
  and supervisor restarts, cluster members joined, left, reachable or not,
  and failover leadership changes. `paddock::api::Event` and
  `Client::events`; `paddock_host::Runtime::instance_events` gives the
  host's exits and restarts (`InstanceEvent`).
- `paddock logs --follow` (`GET /v1/apps/{app}/logs?follow=true`): the last
  records, then each new one as it is logged (`Client::follow_logs`). A
  stream sends an empty line every 15 seconds, and a client gives up after
  45 seconds without one; a follower that falls behind is told how many
  records or events it missed.
- HTTP egress (ROADMAP E2): `wasi:http/outgoing-handler` is linked and
  enforced. A request goes out only to a scheme, host and port the
  manifest's `allow` lists (origins, bare hosts, `*.suffix` patterns or
  addresses), with its `methods`, at most `max_concurrent` per app at once,
  through one connection pool for the node (hyper-util, rustls with the
  system's roots and `[egress] ca_file`). A name resolving only to loopback
  or link-local addresses is refused unless `[egress] allow_loopback`.
  Node config `[egress]`: `allow` (a ceiling every manifest must fit inside,
  checked at deploy), timeouts, pool size and the default
  `max_concurrent`. Refusals are wasi:http error codes, never traps.
  Metric `paddock_egress_requests_total{app,outcome}`. Cargo feature
  `egress` in `paddock-host` and `paddock`, on by default.
- `paddock_sdk::http_client` (SDK feature `http-client`): blocking `get`,
  `post` and `send` over `wasi:http`, with `HttpError` naming refusals
  (`Denied`, `Limited`, `Prohibited`), timeouts and TLS failures.
  `paddock-fixture-sdk` uses it (`fetch <method> <url>`).
- `paddock_sdk::batch` (ROADMAP F4): a `Batcher` collects items per
  destination and returns one envelope when a batch is full (`max_items`,
  `max_bytes`) or its `max_delay` timer fires (`on_timer`); `items` reads a
  batch back, `envelope` encodes one from a slice. Wire format: a CBOR
  array, schema `paddock/batch`. WRITING_APPS.md says when to batch.
  `paddock-fixture-sdk` gains `produce`, `produce-timed` and `points`;
  `batch_cost` example and `scripts/bench.sh batch` (batches of 100 move 3
  to 4.5 times the points of one cast each).
- `egress_cost` example and `scripts/bench.sh egress`: a guest's requests
  through the pool against a native client, pooled and not.
- `zip` 9 (RUSTSEC-2026-0367, -0368, -0369, all in `ZipArchive::extract`,
  which neither Paddock nor `rustbridge-bundle` calls), through
  `rustbridge-bundle` and `paddock-bundle`'s test helpers.
- Hash routing (`instances.routing = "hash:<field>"`) reads the routing
  field of a CBOR body without decoding the rest (ROADMAP B8 follow-up);
  the same key as before for every body, checked against the full decode
  by property tests. `modbus_load` stores about 25% more updates with
  about 12% less CPU.
- CI runs the test job on Linux arm64 too (`ubuntu-24.04-arm`, ROADMAP G3).
- Faster calls into an app's pool (ROADMAP B8): picking an instance no
  longer copies the supervisor's child list on every message, which every
  host-to-app call and every HTTP request paid.
- HTTP ingress (ROADMAP B8): one app and handler lookup per request, the
  request envelope encoded straight from the request (the same bytes,
  without copying headers or a CBOR value tree), and no body timer for a
  request without a body. On the 16-thread machine: 78k to 85k requests/s
  at 32 connections with the SDK fixture, one-connection p50 86 to 79 µs.
- `quic_floor` example (bare quinn ping-pong, the floor under a call
  between nodes) and `ingress_throughput`'s `s15` and `chaos` modes, in
  `scripts/bench.sh`'s `cluster` and `ingress` runs.
- `paddock failover confirm`'s help and OPERATIONS.md ("Confirming a
  promotion") state when to confirm: only with the old primary down and
  kept down until the pair hears each other, since an old primary that
  restarts and reaches the witness resumes beside the confirmed node
  (found by V3's two-fault simulations, VERIFICATION.md finding 6;
  accepted).
- Failover serial heartbeat path (ROADMAP F5): `[failover] serial = { device,
  baud }` in node config gives an HA pair a second heartbeat path over a
  null-modem cable, so a network cut with the serial line up is a partition
  (nobody promotes). Beats are COBS-framed with a CRC-16 and both node ids;
  the node reopens a device that fails, every second. `paddock::serial`: a
  raw tty layer of Paddock's own on `rustix` termios (Unix only; the common
  serial crates are MPL-2.0), pty pairs, and a relay that can cut a line.
  `paddock failover` and `FailoverInfo.paths` show each heartbeat path to
  the partner, heard or silent. `paddock-soak failover --serial pty|DEV_A,DEV_B`
  (`scripts/soak.sh --serial`) adds the line to the failover soak and cuts it
  among the other faults. Tests run on ptys; with
  `PADDOCK_SERIAL_PAIR=DEV_A,DEV_B` they also run on a real cable.
- HTTP handlers (ROADMAP E6): an unmodified `wasi:http/proxy` component
  (exporting `wasi:http/incoming-handler` at any 0.2 version) deploys as an
  app whose routes start a new instance per request, with streaming request
  and response bodies, beside the requests-as-calls ingress. The world is
  read from the component's exports (`paddock_bundle::HTTP_HANDLER_WORLD`);
  the manifest must declare routes, and may not declare listeners, groups
  or a placement other than `any`. The route's `timeout_ms` runs until the
  response headers and again as an idle timer while either body moves;
  `max_body` bounds the request body as it is read; a trap or timeout
  answers 500 or 504 before the headers and cuts the stream after them;
  each request holds a Store slot (none free: 503 with `Retry-After`).
  Upgrades and rollbacks apply to new requests (mode `new-requests`).
  Imports follow the usual declare-and-grant rules; `paddock:runtime/process`
  is always available. `Runtime::load_handler`,
  `HttpIngress::set_handler`/`remove_handler`/`handler_requests`, metric
  `paddock_http_handler_failures_total`. Needs the `http` and `egress`
  features. `paddock-fixture-http` is the test guest;
  `scripts/bench.sh ingress` now also measures a handler.
- Passivation for apps (ROADMAP E7): manifest `instances.passivate_after_ms`
  turns S11's passivation on for an app, and node config `max_processes`
  lets a node hold more instances than `max_instances` Store slots. A deploy
  is refused when the instances that never passivate would need more slots
  than `max_instances`; a start, wake or upgrade that finds no slot within
  `init_timeout_ms` fails (`crashed: no_slot`; an upgrade reverts), and an
  upgrade's second Store now takes a slot. Metrics
  `paddock_instances_passive`, `paddock_passivations_total`,
  `paddock_wake_seconds`, `paddock_slot_timeouts_total`. Each instance
  costs less memory: operations queue boxed, and instantiation futures are
  boxed (a passivated instance 19 KiB instead of 25, an idle live one 62
  instead of 69). The SDK fixture keeps its casts and notices across
  snapshots.
- Planned switchover (ROADMAP D10b): `paddock failover switchover` (and
  `POST /v1/failover/switchover`) on the primary stops its singletons
  gracefully, with `terminate`, and hands over: it steps down and beats
  that it yields, and the standby asks the witness at once rather than
  after a node timeout, so the singletons move within about a lease. The
  old primary rejoins as standby. Refused, with nothing stopped, unless the
  node is a primary with a lease, a witness arbitrates and the partner is
  heard as a standby. `FailoverHandle::switchover` and `check_switchover`,
  `SwitchoverRefused`, `Apps::take_out`; heartbeat statuses gain a `yields`
  flag (the promoting byte becomes flags). The gate logs `singleton
  stopped`, which `paddock-soak check` reads. The TLA+ model gains the
  action (`Switchover`, `MaxSwitchovers`).
- The TLA+ failover model's leases were zero (found 2026-10-15): with
  `Lease = 3`, `Margin = 1` and `Delay = 1` every lease came from a frame two
  ticks old, so since 2026-10-11 no run checked two leased runners. Layer 2
  configurations now use `Lease = 4`, and `L2_Vacuity` must find a leased
  runner (`docs/tla/VERIFICATION.md`, bug 5).
- `paddock failover --watch` (ROADMAP D11, step 3): a line now and one
  per leadership change (role, epoch, whether singletons may run), JSON
  lines with `--json`, `role=unreachable` while the node cannot be reached;
  through a long poll, `GET /v1/failover?after=<generation>&wait_ms=<ms>`
  (`FailoverInfo::generation`, `Client::failover_after`). An example agent
  that moves a virtual IP with it, `examples/systemd/paddock-vip.sh` and
  `paddock-vip.service`; keepalived following Paddock's role is documented
  as the alternative (OPERATIONS.md).
- A standby can forward instead of redirecting (ROADMAP D11, step 2):
  `[http.<name>] standby = "forward"` sends a request for a singleton that
  runs on the partner over the cluster to the app there, whose pool routes
  it, and answers with its reply; `"redirect"` and `"refuse"` name the
  existing behaviours (unset: redirect with `partner_url`, else refuse).
  New frame `AppCall`, wire format version 5 (version 4 is no longer
  spoken); `Runtime::call_app_on`, `http::Standby` (replacing
  `IngressListen::partner_url`); metric `paddock_http_forwarded_total`.
- `scripts/bench.sh` (ROADMAP B7): runs every benchmark one at a time,
  each under GNU time for CPU time and peak memory, and writes a dated
  section for `docs/BASELINE.md` to `target/bench/`; refuses to start on a
  busy machine unless `--busy`, which marks the numbers provisional. New
  benchmarks: `cluster_throughput` (calls, casts and payloads between two
  nodes over QUIC), `ingress_throughput` (the HTTP ingress), `publish_cost`
  (a publish to 1 to 1,000 group members), and `watch_cost ... disk`
  (revision writes on a `disk` bucket).
- Passivation, off by default (spike S11, `spikes/s11`):
  `InstanceSpec::passivate_after` passivates an idle instance (its
  `save-snapshot` kept, its Store dropped, lifecycle state `Passive`), and
  the next message, signal or operation wakes it with `load-snapshot` of its
  own version, keeping its pid, mailbox, links, names and timers.
  `RuntimeConfig::max_processes` lets more instances exist than Store
  slots; an instance waiting for a slot has an idle one passivate early.
  Connection handlers now hold a Store slot too. `Runtime::store_count`;
  example `passivation_cost`. Not yet in manifests or node config.
- The standby redirects to the primary (ROADMAP D11, step 1): with
  `partner_url` on an `[http.<name>]` listener, a request for a singleton
  that runs on the partner is answered `307 Temporary Redirect` to the
  same path and query there, while the partner is heard; otherwise 503 as
  before. Clients that follow redirects can use either node's address.
  Metric `paddock_http_redirected_total`; `IngressListen::partner_url`,
  `HttpIngress::set_elsewhere`. Tutorial chapter 2 shows it.
- Tutorial chapter 3 (`examples/tutorial/03-hot-standby.sh`): the board
  example as a hot standby (`examples/board/hot-standby.toml`), its
  primary putting each write on the standby's board through a process
  group before answering, so the count survives `kill -9` of the primary.
- Process groups across the cluster, as OTP's `pg`: `members` lists
  members on every node, and `publish` reaches them, one copy per node
  with members, which fans it out. Each node sends the others a snapshot
  of its members per session and each join and leave; a node cut off
  stops being listed until it is heard again. `publish` now skips members
  the messaging ACLs keep apart, on one node too.
- The remote admin API (`[admin]` in node config): the admin socket's
  routes over TCP with TLS 1.3 and pinned keys both ways, for operators on
  other machines. Operators' public keys go in an operators file (reread on
  SIGHUP and `paddock reload-tls`); the CLI reaches a node with `--remote`,
  `--node-key` and `--key` (or `PADDOCK_REMOTE`, `PADDOCK_NODE_KEY`,
  `PADDOCK_KEY`). Each change is audited with the operator's name.
  `Client::remote`; `admin_server_tls`, `admin_client_tls`,
  `parse_operators` in `paddock_host::transport::quic`.
- Messaging ACLs (manifest `messaging_acl`, by app name): a call, cast,
  `process.exit` or link between apps passes only when the sender's
  `may_call` and the target's `accept_from` allow it (empty: any); a
  refused call fails with `access-denied`, a refused cast or exit is
  dropped, a refused link exits at once with `noproc`. Checked on the
  target's node, also across nodes; instances of the same app, the host
  and monitors are not checked. A node drops a frame whose sender pid is
  on another node.
- Backpressure between nodes: `[cluster] send_buffer_bytes` (64 MiB by
  default) bounds the messages queued for each peer. Past it, a cast is
  dropped and counted and a call fails with `overloaded`, as at a full
  mailbox; link and monitor notices are still queued, so congestion no
  longer ends a session and drops every link and monitor with that node.
  Metrics per peer: `paddock_cluster_send_queue_bytes`,
  `paddock_cluster_send_refused_total`. `Mesh::set_send_budget` gives the
  in-memory transport the same budget for tests.
- The SCADA example as Phase 3's reference app (`examples/scada`, see its
  README): `hmi` serves the point table over HTTP with long polls
  (`GET /scada/points?after=<revision>&wait_ms=<n>`), and a new `control`
  singleton raises alarms from the table (rules in config, and one per
  device offline), takes acknowledgements and device writes, and keeps an
  event log, in two versions with a snapshot migration each way.
  `examples/scada/drill.sh` runs a release cycle (upgrades, a switchover, a
  rollback, the primary lost mid-upgrade) on a pair and a witness and
  reports failed requests and point update gaps per step.
  `paddock-modbus`'s `fake_device` example serves fake devices to it.
- `spikes/s20`: a TLA+ model of replication within the HA pair (ROADMAP
  K1), with the commit, read and catch-up rules K2 implements.
- `spikes/s19`: native-process plugins as ports (ROADMAP N2): a runner
  that loads a rustbridge plugin and serves it over stdin and stdout, a
  plugin that misbehaves on request, and the node's side measuring calls,
  failures, Landlock and cgroup limits.
- The witness keeps a record that the primary's partner is out of date,
  for replicated buckets (ROADMAP K2, R13 in `docs/tla/VERIFICATION.md`):
  set and cleared by the primary at its epoch (`FailoverMsg::Record`),
  kept in `witness-state` (` outdated`), and while it stands the witness
  does not promote the partner and a planned switchover is refused
  (`SwitchoverRefused::PartnerOutdated`). `Leadership::partner_outdated`
  shows it on the primary.
- Replicated shared buckets (ROADMAP K2): `scope = "cluster"` in
  `[buckets.<name>]` (with `durability = "disk"`, on a pair with
  `arbiter = "witness"`) keeps the bucket on both nodes. Writes from
  either node commit on the primary once the standby has them on disk, or
  alone once the witness has recorded the standby out of date, and
  return then; reads and watches use the node's own copy; a standby that
  falls behind catches up from the log or a snapshot. Without a primary
  holding its lease, writes fail (`paddock:watch` `unavailable`).
- The replicated log is bounded by bytes and age (`[failover]`
  `replication_log_max`, default 64 MiB, and `replication_log_age_s`,
  default an hour; `FailoverConfig::replication_log_bytes` and
  `replication_log_age`): within both a partner catches up from the log,
  past them the oldest committed entries are dropped and it catches up
  from a snapshot. `paddock failover` shows the log's size
  (`ReplicationInfo::log_bytes`).
- `replication_cost` (`scripts/bench.sh replication`): writes to a
  replicated bucket on a pair and a witness over QUIC, against a disk
  bucket (BASELINE.md, 2026-10-18).
- `examples/ledger`: text entries in a shared bucket by `paddock call`
  (`put`, `get`, `latest`, `keys`), the example for `cluster` buckets.
- `paddock-soak replication` (and `scripts/soak.sh`'s `replication` kind,
  `--replication-minutes`): the failover soak's witness and pair under
  the same faults, with a `cluster` bucket the ledger example writes
  through both nodes; after each heal it fails unless both copies list
  the same keys, every acknowledged write is among them, and no write the
  client was told was refused appears.
- `paddock:watch` `get-linearizable` (`paddock_sdk::watch::get_linearizable`):
  a read served by the HA pair's primary on a replicated bucket, the same
  as `get` elsewhere.
- Replicated app buckets (ROADMAP K3): `durability = "replicated"` for an
  app's own `wasi:keyvalue` buckets, kept whole on both nodes of an HA
  pair in the log `cluster` shared buckets use, with the same quotas,
  watches and `get-linearizable`. Any placement. Node config
  `[failover] replication = true` (witness arbiter; implied by a `cluster`
  bucket) runs replication; a deploy with a replicated bucket is refused on
  a node without it. A singleton opening a replicated bucket (its own or a
  `cluster` one) starts on a new primary only once that node's copy holds
  every committed write (`ReplicationStatus::ready`,
  `Runtime::replication_updates`), logging `singleton waiting` meanwhile.
- A planned switchover hands over in a few heartbeats instead of about a
  lease (ROADMAP L1): the old primary releases its lease at the witness
  once it has stepped down (`FailoverMsg::Release`), and the witness
  grants the standby at once (rule R14 in `docs/tla/VERIFICATION.md`).
  Wire protocol version 7, the only one spoken: the witness and both nodes
  are upgraded together.
- A node speaks the previous wire protocol version as well as its own
  (ROADMAP U1; DESIGN.md, "Mixed versions during a release"): version 6
  and 7 today, so a pair, or a node and its witness, can run builds one
  release apart. A frame newer than the version a connection agreed on is
  refused before it is written (`SendError::Unsupported`,
  `transport::wire::since`) instead of closing the connection at the
  older node, and `Transport::version` says which version each peer
  agreed. A witness on version 6 gets no lease release, so a switchover
  then waits the lease out, logged as `the witness's version has no lease
  release`.
- The pair's version for what it keeps (ROADMAP U1): a record in the
  replicated `@release` bucket, at 6 until raised. `paddock release`
  (`GET /v1/release`) shows the versions the node speaks, each connected
  member's and the pair's; `paddock release finalize`
  (`POST /v1/release/finalize`, `Runtime::finalize_formats`) raises the
  pair's version to the build's once the partner and the witness are
  connected at it, audited as `release_finalized`. A node refuses to start
  a build older than the pair's version (`Runtime::check_formats`). A
  standby that applies a pair's version newer than its build, from the
  log or a snapshot (rolled back while cut off from the raise), stops
  replicating (`Runtime::formats_outrun`), and `paddock node` shuts down
  with an error.
- `paddock release upgrade <app> <bundle> --pair <file>` and `paddock
  release rollback <app> --pair <file>` (ROADMAP U1): an app's release
  across an HA pair, driven over each node's admin socket or remote admin
  API as a pair file lists them. The standby first, then the primary in
  place, with a gate after each step; a refused step or failed gate rolls
  back what the run changed (`--no-abort` leaves it), and a run stopped by
  a node out of reach continues when run again.
  `VerifiedBundle::unverified_identity` reads a bundle's name and version
  without verifying it.
- `paddock-soak scada` (`scripts/soak.sh`, kind `scada`; ROADMAP X2): the
  failover soak's witness and pair under the same faults, running the
  SCADA example against two fake Modbus devices with HTTP probes on both
  nodes, and between fault episodes a release of `control` across the
  pair (every other upgrade with the primary lost between its steps) and a
  planned switchover. A planned step fails the run if it fails a point
  read, leaves a point gap of 1 s or more, or fails a request to
  `control` outside a switchover's hand-over (1 s); a heal fails it if
  other than one node runs `control`, the acknowledged alarm is lost, or
  the release does not converge. `scripts/soak.sh` now builds `paddock`
  with `modbus`.
- `paddock release upgrade --standby-only` and `release rollback
  --standby-only` change the standby and pause (outcome `paused`) before
  the primary's step, for a run without the flag to finish. The SCADA
  drill (`examples/scada/drill.sh`) runs its upgrades and rollback through
  `paddock release`, and loses the primary between a release's two steps.
- Blue-green upgrades (ROADMAP U2): an app whose new manifest says
  `upgrade.mode = "blue-green"` runs the new version beside the old under
  a root supervisor of its own, and the app's pool sends the new version a
  share of the messages to the app by name (calls, casts, HTTP routes,
  forwarded requests); hash routing keeps each key on one side. `paddock
  upgrade --steps 10,50,100` moves the share step by step, watched with
  `--observe-ms` and `--max-restarts`, and stops the old version at 100
  (after `--drain-ms` for its mailboxes); a failed step, or a new version
  that gives up, stops the new one. `paddock traffic <app> <percent>`,
  `--promote` and `--drop` (`POST /v1/apps/{app}/traffic`) change an
  upgrade left below 100, `paddock rollback` drops it, `paddock status`
  shows it, and a node that restarts starts both versions at the same
  share. `Apps::start_new`, `set_traffic`, `promote`, `drop_new` and
  `AppHandle::new_side`; `AppHandle::supervisor` now returns an owned
  handle. Refused for singletons, apps with `registered_names` or other
  apps' children, and versions whose HTTP routes differ.
- Singletons move with their state in a planned switchover (ROADMAP M1):
  on a pair with `[failover] replication = true`, a singleton in
  `snapshot` upgrade mode writes its snapshot to the replicated log
  instead of running `terminate`, and the new primary's instance loads it
  in place of `init` (under the upgrade's `from_versions` rule). Every
  start of such a singleton takes the record first, so no state older than
  the last stop is loaded. The moved instance gets a new pid; the old one
  exits `normal`. `Apps::move_out`, `Apps::add_moved`,
  `Runtime::put_handover`, `Runtime::take_handover`,
  `Runtime::moves_state`, `paddock_host::Handover`, `HostError::Handover`.
- Modbus devices polled by an HA pair's primary only: `primary_only = true`
  in a device's node config skips polls while the node does not run
  singletons (the standby, or out of lease), closes the standby's
  connection, and sends every point on the first poll after a promotion.
  `ExtensionNode::runs_singletons` for extensions.
- The SCADA example (`examples/scada`) on the pair's replicated state: its
  point table is a `cluster` bucket polled by the primary alone, and
  `control`'s alarm and event buckets are `replicated`, so an
  acknowledged alarm survives a switchover. `control` now needs a node with
  `[failover] replication = true`. `tests/scada.rs` runs it on a pair and
  a witness too.
- `paddock failover` shows the replicated log (commit and last index, how
  far the standby trails, whether the primary commits alone) and whether
  the partner is recorded out of date (`FailoverInfo::replication`,
  `partner_outdated`); `Runtime::replication_status`. Metrics
  `paddock_replication_commit_index`, `paddock_replication_last_index`,
  `paddock_replication_partner_lag_entries`, `paddock_replication_alone`.
- Guest sockets (ROADMAP N1): `wasi:sockets` is enforced. The manifest's
  `connect` and `bind` rules and `listen` decide every address a socket
  binds, listens on, accepts from, connects or sends to; loopback,
  link-local and unspecified destinations need a rule inside their range;
  name lookups need `connect` rules. `max_sockets` (default 16) caps the
  sockets an app holds open across its instances (`new-socket-limit`).
  Node config `[sockets]` is a ceiling checked at deploy. Metrics
  `paddock_sockets_open` and `paddock_sockets_refused_total`.
- `paddock:io@0.1.0` (`wit/io`), granted to every app: `ready.notify`
  sends the host event `io-ready` with a tag once a pollable is ready, so
  an instance waits on its sockets between callbacks, as Erlang's
  `{active, once}`, and handles messages meanwhile; `ready.cancel`.
- `paddock_sdk::net` (cargo feature `net`): `TcpStream` (`connect`,
  `connect_host`, non-blocking `read`, `write_all`, `notify_readable`),
  `TcpListener` (`bind`, `accept`, `notify_acceptable`), `notify`,
  `cancel` and `ready_tag`. `paddock-fixture-net`, its test guest.
- Native-process apps (ROADMAP N2): `kind = "native-process"` with
  `native.program = "library"` (a rustbridge plugin: calls and casts as
  JSON, by schema id) or `"executable"` (a program on `paddock-native`'s
  app API, with the process functions). The bundle's release variant for
  the node's platform runs as one process per instance through
  `paddock-runner`, with a pid, mailbox, links, monitors and supervision;
  a callback's deadline and pings kill a stuck one, and its exit, a panic
  or an OOM kill become exit reasons. `memory_max` is a delegated cgroup's
  `memory.max` or `RLIMIT_DATA`. A native app may declare only
  `wasi:logging`. Linux only.
- `crates/paddock-native`: the frame protocol between a node and a native
  app, the app API (feature `app`), and `paddock-runner` (feature
  `runner`, default), which restricts itself with Landlock and a seccomp
  filter (no files but its libraries and the app's, no execution, no
  sockets, signals only to itself, non-dumpable) before loading or
  executing the program. `paddock-fixture-native` and
  `paddock-fixture-plugin` are its test apps.
- `paddock bundle` packs a native-process app: its program (a rustbridge
  `.so` or an executable) as the release variant for the machine's
  platform. A native app finds its bundle's `priv/` files in the
  directory `PADDOCK_PRIV` names.
- Node config `[native]`: `runner`, `cgroup` (a delegated cgroup v2
  directory), `pids_max`, `ping_interval_ms`, `ping_timeout_ms` and
  `landlock_optional`. `examples/systemd/paddock.service` installs
  `paddock-runner` and says how to delegate a cgroup.

### Fixed

- A standby back from an outage stalled the primary's replicated writes
  for about the resend timeout (500 ms): each append in flight behind the
  gap was refused at the same place, the second refusal held the primary's
  sending until the timer, and the acknowledgment of the resent entries
  did not release it. An acknowledgment that moves the partner's match
  now does (found by the SCADA drill: the point table stopped for about
  570 ms on both nodes when a standby rejoined).

- A planned switchover's hand-over grew with the replicated log: from
  about 0.4 s to 0.8 s over an hour of SCADA point writes, past 1 s for the
  point table. A new primary counted its send window (4,096 entries) from
  the partner's last acknowledgment, none yet in its epoch, so once the log
  was longer than the window it sent nothing until the resend timeout
  (500 ms), and then resent its whole log from the first entry, a window
  per round trip. It now resends, and counts the window, from its own no-op
  or from where the standby's last refusal put it (found by `paddock-soak
  scada`).

- `paddock release upgrade` rolled back the node it had just upgraded when
  that node's role changed during the step's gate (the standby promoted
  because the primary was lost), or when the node changed did not answer;
  both now stop the run, and the next run continues from the new roles.

- tokio 1.54.1 and ctutils 0.4.5, for RUSTSEC-2026-0386 (`AsyncFd`'s safe
  constructors accepted any descriptor; the serial heartbeat path's tty
  now registers its owned descriptor through `AsyncFd::register`) and
  RUSTSEC-2026-0385; clipboard-win 5.4.3, as 5.4.1 was yanked.

- wasmtime 49.0.4 and rustls-webpki 0.103.16, for RUSTSEC-2026-0375 to
  0379 and 0382 (among them wasi-http content lengths set by guests, a
  Cranelift `br_table` miscompile on aarch64, and certificate checks
  accepting distrusted intermediates).
- A node that missed the members list a seed sent when it joined (lost
  with a connection replaced or cut as it was sent) never learned of the
  members it lacked, and when only the other node of such a pair dials
  (the lower id), the two never connected; an HA pair then stayed apart
  after a heal (found by the replication soak). The same followed when a
  node's join was dropped because its seed was still marked unreachable
  after an outage. Every ten heartbeats each node now sends every member
  it knows to each member it reaches, and a join to each peer it watches
  that is not yet a member.
- The tests `start_apps____dependencies____providers_start_first_and_stop_last`
  and `shutdown____running_children____stopped_gracefully_in_reverse_order`
  failed now and then under load: two waiter tasks recorded the stop order
  as they were scheduled, not as the instances exited. Each now checks,
  when the last instance exits, that the other one already has.
- `whereis` of an app's name could return a member that had just exited:
  the pool still listed it until its supervisor noticed the exit, which
  comes after the exit's notices. A watcher that looked the name up again
  on its `down` got the dead pid, an immediate `noproc` down, and looked it
  up again, in a loop until the restart (the ping-pong example counted up
  to 50 downs for one kill under load). Only live members are returned.
- wasmtime 49.0.3 and rustls 0.23.46, for the advisories published against
  49.0.2 and 0.23.45 (RUSTSEC-2026-0346 to 0349 and 0352 to 0364), among
  them a filesystem sandbox escape in `wasmtime-wasi` when renaming
  symlinks with trailing slashes (RUSTSEC-2026-0352) and several host
  panics a guest could cause.
- Links and monitors between nodes could end up on one node only, so an
  instance was never told that its partner on the other node had exited
  (spike S12's model of links and sessions found four ways):
  - A link crossing an unlink from the other side survived on one node.
    Unlinking a remote pid is now acknowledged, as in OTP 23, and a link
    request crossing it is ignored.
  - An exit or down notice, an unlink or demonitor, or a `noproc` answer
    that could not be sent (the peer counted unreachable for a moment, or
    a full send queue) was dropped while the session went on. Such a
    notice now ends the session with that node, so both sides drop what
    it was about with `noconnection`.
  - A QUIC connection replaced by a redial lost the frames queued on it
    without ending the session. Its close now ends the session too.
  - A restarted node could link to a peer it had not yet heard from, and
    the peer could drop that link without the restarted node learning of
    it. Links and monitors with a node now fail with `noconnection` until
    a frame from its current start has been heard.
- The test `link____partner_exits_normal____non_trapping_instance_keeps_running`
  failed about one run in thirty: the instance asked to exit could stop
  before replying. It now accepts either.
- A singleton deployed to, or upgraded on, a node that does not run it was
  not checked until a promotion tried to start it: a missing dependency
  failed then, and the node stayed primary without it. It is now checked
  as a start would be and refused at once. A start that fails at
  promotion (a dependency stopped meanwhile) is tried again, waiting 1 s
  then twice as long each time up to 30 s, until it starts or the
  leadership changes.
- A rollout that reverted but could not put the pool's template back, and
  an upgrade whose HTTP routes could not be put back, said nothing: later
  instances would run the version rolled back from, or the app lose its
  routes. Both are now logged and added to the upgrade's error.
- Failover: a grant that arrived after the standby had asked again
  started its lease from the later request, so the new primary's lease
  could run past the end the witness counted. Requests are now numbered,
  the witness echoes the number in `Granted`, and the lease runs from when
  that request was sent. The witness's answers no longer need to arrive
  within a lease. The failover messages `Request` and `Granted` gain a
  `seq` field: the pair and the witness must run the same version.
- Failover witness: a grant is now written to disk before the witness
  applies it. Before, the epoch and promoted node changed in memory first,
  so a failed write left memory ahead of disk and a `Fenced` answer could
  carry an epoch a restart would lose. While a grant is being written the
  witness answers nothing from the pair.
- Failover: a standby whose request's answer was lost, and which then
  heard its primary again, kept asking and never again confirmed the
  primary's lease. A request past its retry time now counts as answered.
- Cluster transport: a dial whose peer completed the QUIC handshake but
  never sent its hello waited forever, since keep-alives kept the
  connection open, and the redial loop waiting on it never tried again.
  The soak met it when a handshake held in the network arrived after the
  process that answered it was replaced at the same address: the node
  never reconnected, and no node ran the singleton. The hello exchange,
  dialing and accepting, now gives up after the idle timeout.
- Failover: a primary paused past its lease (`SIGSTOP`, a stalled host)
  ran its singleton's callbacks for a moment after it continued, until
  the gate killed it, while the standby already ran it. Singleton
  instances now check the lease against the monotonic clock before each
  callback and at each epoch tick: out of lease a message waits, and a
  callback running at the lease's end ends with `crashed: lease_ended`.
  The node logs `failover lease ended` when it notices a lease end late,
  and `failover lease extended` (debug, target `paddock::lease`) as the
  lease moves; the soak's check reads both to end a run at the lease.
- A deploy, upgrade or rollback that lists a registered name another
  deployed app lists is refused; before, the first instance to register a
  shared name got the other app's messages.
- A node of an HA pair takes failover answers only from its configured
  witness; before, any cluster member's `Granted` promoted it.
- Guest text written to the node's log is escaped: a newline or other
  control character in a log message or context, a stdout or stderr line,
  or a crash reason no longer starts what looks like a new host record.
- A guest's stdout and stderr had no rate limit; they now count against
  the app's log budget.
- The node's text log no longer carries colour codes into journald or a
  file.
- `paddock_sdk::connection!` and the connection fixture export the handler
  only in Wasm builds, so `cargo build --workspace --all-targets` links on
  the host: the export's symbol has a `:`, which native linkers refuse.
  `scripts/check.sh` gains a `build` check, run in CI on every OS.
- Failover: an operator's `paddock failover confirm` given while nothing
  was wrong stayed in force, and on a later cut of network and serial line
  promoted the standby while the primary still ran, so both ran the
  singleton. A confirmation now lapses when the standby hears its partner
  again, steps down or rejoins.
- `paddock`'s `board` and `failover` tests declare the `node` feature they
  need, so the crate's tests build again without default features.
- A node that left the cluster cleanly and restarted could not rejoin: the
  closing connection re-created the departed peer with a raised session
  number, so the new start's join was dropped as stale.
- A node that restarted after a crash, or started after a peer had stopped
  waiting for it, never rejoined: the peer still marked it unreachable and
  refused every reply to its join. The first frame from a new start of a
  node now resets what was known of it.
- A graceful leave could be lost: a peer closed the connection when the
  first of its two streams finished, discarding a `Leave` still unread on
  the other, and kept the departed node as a member. A peer now closes once
  both streams have finished, and the leaving node waits for that close.
- `scripts/bench.sh` runs on arm64 Linux: it exited before its first
  benchmark when `/proc/cpuinfo` had no `model name` line, before its
  fallback to the board's name could run.

### Changed

- Node config `[buckets.<name>]` names follow the manifest's rule
  (lowercase letters, digits, `-` and `_`); any other name, which no app
  could open, refuses the start.
- Applying committed entries of the replicated log is no longer synced
  to disk (the entries are synced in both nodes' logs already): a
  replicated write takes about 2.3 ms at p50 on loopback instead of 3.6 ms
  (BASELINE.md, 2026-10-18).
- Cluster wire format version 6: replication between the pair
  (`Replication`) and the witness's record (`Record`, `Recorded`, and
  `Granted`'s `outdated`). Nodes speak version 6 only.
- Breaking (`paddock_host::failover`): `WitnessPersist` takes a
  `WitnessState` (epoch, promoted node, record), and
  `WitnessConfig::resume` is an `Option<WitnessState>`.
- Cluster wire format version 4: group frames (`GroupSync`, `GroupJoin`,
  `GroupLeave`, `GroupPublish`). Nodes speak version 4 only.
- Cluster wire format version 3: casts, calls, exit signals and links
  carry the sender's app and `may_call` (`acl::Stamp`). Nodes speak
  version 3 only, so a cluster upgrades all its nodes together.
- `Transport::send` returns `Result<(), SendError>` (`Unreachable`,
  `Busy`, `Full`) instead of a `bool`. A call to a node whose link is
  congested fails with `overloaded`, not `noconnection`. The QUIC data
  stream's queue is bounded by bytes of messages, not 4,096 frames.
- Cluster wire format version 2 (unlink acknowledgement: `Unlink` carries
  an id, and `UnlinkAck` answers it). Nodes speak version 2 only, so a
  cluster upgrades all its nodes together.
- Linking or monitoring a pid on a node fails at once with `noconnection`
  until a frame from that node's current start has been heard; right
  after a node starts, that is until its first heartbeat.
  `PeerStatus::contacted` says whether it has.
- `Apps::kill` returns whether the app was there to kill, instead of an
  error for one that was not: the gate no longer has a failure path that
  only a race could reach.
- Debug and test builds carry line tables only, not full debug info: test
  binaries about a third the size, and less memory to link them (the
  Raspberry Pi 5 ran out at the default four jobs).
- The Modbus extension is no longer in a default build: build `paddock`
  with `--features modbus`.
- `paddock list`, `paddock status`, `paddock logs` and `paddock log-level`
  (and their admin API routes) no longer wait while a deploy, upgrade or
  rollback verifies, compiles or rolls out a bundle. Changes still run one
  at a time.
- Failover with a witness: a standby asks for an operator's
  confirmation (`awaiting_confirmation`, `paddock failover confirm`) only
  while its partner is silent on every path and the witness cannot be
  reached either; while the witness can be reached it decides alone.
  `paddock failover confirm` is ignored, and says so, when the node is not
  waiting for one. A confirmation once taken is final: it promotes the
  standby when the partner's lease has run out even if the witness is
  reached again meanwhile, and lapses only if the partner is heard first.

- The Modbus server accepts masters from loopback only unless
  `server.allow` lists their networks.
- The node's cluster key and the signer key `paddock bundle` reads are
  refused if their group or others may access them, as ssh does:
  `chmod 600` them. Keys written by `paddock keygen` and `paddock cluster
  keygen` already are.
- A manifest `quota` on a `wasi:filesystem` preopen is refused; it was
  accepted with a warning and never enforced. Give a writable volume a
  filesystem quota instead (MANIFEST.md).
- A bundle with a `priv/` path that is not plain relative names (`..`,
  `.`, a root, an empty part, `:` or a backslash) is refused by Paddock
  itself, on open and again on extraction, not only by rustbridge-bundle.
- `paddock-bundle`: `OperatorPolicy::granted` returns `Granted`
  (capabilities and extension packages), `effective_grant` takes it, and
  `EffectiveGrant` reports `granted_extensions` and `denied_extensions`.
  `ImportClass` and `ImportLink` gained extension cases and are no longer
  `Copy`.
- `paddock-host` host services follow one pattern (`paddock_host::services`):
  each has its own WIT world, spec, shared and per-instance state, and
  linking. `wasi:logging`, `wasi:config` and `wasi:keyvalue` use it.
  `InstanceSpec` fields moved under `InstanceSpec::services`: `log_level` and
  `log_rate_limit` to `logging.level` and `logging.rate_limit`, `config` to
  `config.values`, `buckets` to `keyvalue.buckets`.
- A guest log record below the app's level costs about 3 ns (was about
  440 ns): the host announces the effective level as
  `host-event("log-level", ...)` after `init`, after a snapshot upgrade and
  on `paddock log-level`, and `paddock-sdk`'s macros check it before
  formatting. Adds `paddock_sdk::trace!` and `paddock_sdk::log::enabled`.
  Host services can announce host events (`Service::announce`).
- `paddock-sdk` features `config` and `keyvalue`: `paddock_sdk::config`
  (`get`, `get_all`) and `paddock_sdk::kv::Bucket` (store, atomics, batch,
  paging `keys`, CBOR-typed `get_value` and `set_value`), with the
  `paddock-fixture-sdk` test fixture.
- Connection handlers: a component exporting `paddock:connection/handler`
  serves TCP connections on listeners the manifest declares
  (`[[appserver.listeners]]`) and the node binds (`[listeners.<name>]`),
  with an instance per connection reading and writing `wasi:io` streams.
  Idle timeout, connection cap, crashes close only their connection,
  upgrades and rollbacks apply to new connections. `Runtime::listen`,
  `Runtime::load_connection`, a `connection__open` probe, listeners in
  `paddock status`; `paddock bundle` detects the world from the component.
  SDK feature `connection`; example `examples/line-server`.
- Delivery between nodes: `paddock_host::transport` (`Frame`, the
  `Transport` trait, `Runtime::set_transport`, `deliver`, `node_down`).
  Calls, casts, exit signals, links and monitors reach pids on other nodes;
  a lost node ends its links and monitors with `noconnection` and fails
  calls waiting on it. Without a transport, pids on other nodes get
  `noconnection`.
- `transport::memory::Mesh`: runtimes in one process as nodes, with
  per-pair delay and jitter, random drops from a seed, partition, isolate
  and heal, for tests.
- Deterministic distribution tests (`paddock-host`'s `tests/simulation`):
  nodes on a paused tokio clock, so races between links, monitors, exits,
  partitions and heals replay the same way every run. Targeted race tests,
  and seeded random scenarios checked against the distribution rules
  (`PADDOCK_SIM_SEEDS`, `PADDOCK_SIM_FIRST_SEED`, `PADDOCK_SIM_SEED` to
  replay one); 500 new seeds run nightly.
- The epoch ticker parks between ticks, so dropping a runtime stops it at
  once whatever the tick.
- Node liveness (`paddock_host::transport::liveness`): heartbeats between
  peers (`RuntimeConfig::heartbeat_interval`, `node_timeout`), sessions
  numbered on every frame so both sides of a lost node end together and
  frames from an ended session are discarded, extra heartbeat paths
  (`HeartbeatPath`, for a serial line), `Runtime::node_events`,
  `peer_status`, `add_peer` and `heard`, and the `node__down` probe. The
  mesh can stall a pair silently (both ways or one way), cut an extra path,
  and registers peers on join.
- Cluster membership (`paddock_host::transport::membership`): joining
  through seeds (`Runtime::join_cluster`), member lists passed on so every
  pair connects, `leave_cluster`, `members`, roles (`member`, `witness`),
  and `Joined`/`Left` events. Node creation numbers
  (`RuntimeConfig::creation`, raised on every node start in
  `<data_dir>/creation`) on every packet, so a restarted node's peers end
  its old sessions and discard frames from or for its earlier start.
- Node config `[cluster]`: `role`, `heartbeat_interval_ms`,
  `node_timeout_ms`, and `address` and `seeds` (not used until the QUIC
  transport). A witness refuses deploys, and refuses to start on a data
  directory that holds apps.
- Failover of singletons between an HA pair (`paddock_host::failover`):
  `Runtime::start_failover` and `serve_witness`, three arbiters (a
  witness with leases, heartbeat paths, an operator), `FailoverHandle`
  with the node's leadership (`may_run`) and an operator's `confirm`.
  Follows spike S16's rules; not yet wired to the node's apps.
- `docs/tla/`: TLA+ verification of failover, in layers. Layer 1
  is spike S16's model; layer 2 models the code with time, in rounds.
  `VERIFICATION.md` lists configs, results, bugs found and the
  requirements each assumption puts on the code. Layer 2 models kept
  epochs (`PersistEpoch`) and a witness that restarts without its renewal
  record (`ForgetRenewals`), as the node now runs.
- Failover fixes found by layer 2: the primary renews through its partner
  by an echo of its own stamp, not by a beat's arrival; a standby's
  confirmation time is when its beats stop confirming, recorded before a
  request leaves. The node is now a state enum with one type per standing
  (`failover/node.rs`), its transitions named after the model's actions.
- Heartbeats carry a payload on every path (`HeartbeatPath::beat` and
  `Runtime::heard` take it), read whatever the session it arrives in.
- Pids print as `node.serial.incarnation@creation` (`ps`, the API, logs),
  and `--pid` takes that form or the whole id. Instance ids hold the node's
  creation in their high 24 bits and a serial number in their low 40, so a
  pid kept from before a node restarted never names a later instance.
- `spikes/s16`: a TLA+ model of failover with a lease: roles, epochs,
  the LAN and serial paths, and a witness.
- Breaking (`paddock_host::transport`): `Transport::send` and
  `Runtime::deliver` take a `Packet` (session number and frame) instead of
  a `Frame`.
- The dev profile builds Cranelift optimized: tests that compile guest
  components compile each in about 0.2 s instead of over 2 s.
- USDT probes on the message path (provider `paddock`): calls, casts,
  callbacks with guest time, exits, supervisor restarts, rollouts and
  mailbox drops, from anyprobe (a git dependency on its GitHub `main`).
  `paddock-host`'s `probes` feature; on in the `paddock` binary.
  `docs/OBSERVABILITY.md` lists them with bpftrace one-liners.
- `paddock ps` and `GET /v1/instances` show memory, restart count and the
  last exit reason (`InstanceHandle::memory_bytes`, `restarts`,
  `last_exit`).
- `paddock call`/`cast` take `--pid` or `--name` to address one instance,
  and `--cbor` to send a JSON body as CBOR; routes
  `/v1/instances/{pid}/call|cast` and `/v1/names/{name}/call|cast`,
  `api::Target`, `Client::call_to`/`cast_to`, `Node::call_to`/`cast_to`.
- `admin_latency` example: admin-API call latency, in `docs/BASELINE.md`.
- `examples/tracing`: a script that runs a node with traffic worth tracing,
  and bpftrace scripts for its probes.
- Extensions: host services from outside `paddock-host`. The
  `paddock_host::services::Extension` trait serves one WIT package;
  `Runtime::with_extensions`, `Node::open_with` and `paddock::node::run`
  take extensions. Manifests declare them under
  `capabilities.extensions."<package>"` and policy grants them by package
  name. `paddock_host::wasmtime` re-exports wasmtime for their bindings.
  Example: `examples/greeter`.
- `examples/chaos` has a `log:<n>` command and declares `wasi:logging`; the
  chaos fixture's `infos` includes host events with their payload.
- `disk` keyvalue reads run on the calling worker instead of tokio's
  blocking pool: a small read costs about 2.4 µs (was 22–30 µs). Writes,
  which fsync, stay on the blocking pool.
- The default epoch tick is 2 ms (was 10 ms), in `RuntimeConfig` and the
  node's `epoch_tick_ms`. A busy instance holds its worker for at most a
  tick, so p99 latency under oversubscription falls from about 10.7 ms to
  3.4 ms at the same throughput (`docs/BASELINE.md`).
- `pool_load` takes the epoch tick as an optional second argument.
- Manifest: `placement.mode` (`any`, `singleton`, `all-nodes`,
  `hot-standby`) replaces `placement.singleton`, which is now rejected as an
  unknown field. A `singleton` whose `instances` asks for more than one is
  invalid. Still not enforced (Phase 3).
- Crates consolidated from nine to five publishable ones. `paddock-manifest`
  is now the `manifest` module of `paddock-bundle`. `paddock-node`,
  `paddock-api` and `paddock-cli` are now the `paddock` crate: the node runs
  as `paddock node --config node.toml` (was `paddock-node`), and the admin
  API is `paddock::api`. Building `paddock` without its default `node`
  feature gives the CLI and bundle tooling without wasmtime.
- `rustbridge-bundle` is a git dependency on rustbridge's `experiment/wasm`
  branch instead of a sibling checkout, so CI can build the workspace.
- Host time is measured by the Store's call hook (wasmtime's `call-hook`
  feature): time inside any host import, `wasi:io` waits included, no
  longer counts against `callback_deadline_ms`. A guest that sleeps or
  waits on a stream or an HTTP response past its deadline is no longer
  killed with `timeout`. `ServiceCtx::add_host_time` is removed;
  extensions need not time their host functions.
- The manifest's `wasi:http/outgoing-handler` is no longer reported as
  not enforced.
- `examples/scada`'s `hmi` is an HTTP app instead of a line protocol on a
  listener, and `points` no longer registers `points-api`, answers
  queries or writes to devices (`control` does).

[Unreleased]: https://github.com/jrobhoward/bulkhead/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/jrobhoward/bulkhead/releases/tag/v0.3.0
