//! The fixture's commands, on `bulkhead_native::app` (Unix only).

use std::io::Read;
use std::process::ExitCode;

use bulkhead_native::app::{self, App, CallRef, Ctx};
use bulkhead_native::protocol::{
    Envelope, ExitReason, FdRef, Info, KvError, Level, NetAnswer, NetRequest, Pid, SqlAnswer,
    SqlRequest, SqlValue,
};

#[derive(Default)]
struct Fixture {
    /// The trace of the call being handled, if traced (ROADMAP O1).
    incoming_trace: Option<bulkhead_native::protocol::Trace>,
    infos: Vec<String>,
    /// The bodies of the CBOR casts received, as hex.
    cbor_casts: Vec<String>,
    waiting: Option<CallRef>,
    /// The state its snapshot carries, one note per line.
    notes: Vec<String>,
    /// The version whose snapshot it started from.
    loaded_from: Option<String>,
    /// Fail the next `save_snapshot`.
    fail_save: bool,
    /// Memory `hold` keeps.
    held: Vec<Vec<u8>>,
    /// Listeners `listen-keep` keeps open (ROADMAP AP2b).
    listeners: Vec<std::net::TcpListener>,
    /// The SQL transaction `sql-begin` opened.
    tx: Option<u32>,
    /// Streams `tcp-connect` made, by the node's socket number.
    streams: std::collections::BTreeMap<u32, std::net::TcpStream>,
    /// Sender channels `sender open` made (ROADMAP AP1).
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    senders: crate::senders::Senders,
    /// Blobs it holds (ROADMAP BL1).
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    blobs: crate::blobs::Blobs,
}

/// The bytes of the file at guest path `guest`, opened by descriptor where
/// the runner passed them (FreeBSD's capability mode), by path elsewhere.
fn read_guest(guest: &str) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    bulkhead_native::preopens::open(guest, bulkhead_native::preopens::Mode::Read)
        .and_then(|mut f| f.read_to_end(&mut out))?;
    Ok(out)
}

/// The content type of a bulk body (`bigcall-n`), answered with its length.
pub(crate) const BULK: &str = "application/octet-stream";

pub(crate) fn text(s: impl Into<String>) -> Envelope {
    Envelope::new("text/plain", s.into().into_bytes())
}

/// A call body a pool routed by `hash:key` hashes, carrying `cmd`.
pub(crate) fn keyed(key: &str, cmd: &str) -> Envelope {
    Envelope::new(
        "application/json",
        serde_json::json!({ "key": key, "cmd": cmd })
            .to_string()
            .into_bytes(),
    )
}

pub(crate) fn pid_text(p: Pid) -> String {
    format!("{}.{}.{}", p.node, p.id, p.incarnation)
}

pub(crate) fn parse_pid(s: &str) -> Option<Pid> {
    let mut it = s.split('.');
    Some(Pid {
        node: it.next()?.parse().ok()?,
        id: it.next()?.parse().ok()?,
        incarnation: it.next()?.parse().ok()?,
    })
}

/// Requests the node refuses, or merely counts (ROADMAP PS5): `refuse N`
/// reads configuration it was not granted, `refuse-acl N PID` calls a
/// pid whose ACL refuses it, `requests N` asks its own pid.
fn misbehave(ctx: &mut Ctx, verb: &str, count: &str, tail: &str) -> String {
    let n: u32 = count.parse().unwrap_or(0);
    match verb {
        "refuse" => {
            let refused = (0..n).filter(|_| ctx.config("refused").is_err()).count();
            format!("refused {refused}")
        }
        "refuse-acl" => {
            let to = parse_pid(tail).unwrap_or_else(|| panic!("not a pid: {tail}"));
            let refused = (0..n)
                .filter(|_| ctx.call(to, text("echo x"), 1_000).is_err())
                .count();
            format!("refused {refused}")
        }
        _ => {
            for _ in 0..n {
                std::hint::black_box(ctx.self_pid());
            }
            format!("asked {n}")
        }
    }
}

/// Every key of the bucket, sorted, joined by `,`.
fn all_keys(bucket: &mut app::Bucket<'_>) -> Result<String, KvError> {
    let mut all = Vec::new();
    let mut cursor = None;
    loop {
        let (keys, next) = bucket.keys(cursor)?;
        all.extend(keys);
        if next.is_none() {
            all.sort();
            return Ok(all.join(","));
        }
        cursor = next;
    }
}

fn level(name: &str) -> Level {
    match name {
        "trace" => Level::Trace,
        "debug" => Level::Debug,
        "warn" => Level::Warn,
        "error" => Level::Error,
        "critical" => Level::Critical,
        _ => Level::Info,
    }
}

fn outcome<T, E: std::fmt::Display>(r: Result<T, E>) -> String {
    match r {
        Ok(_) => "ok".into(),
        Err(e) => format!("err:{e}"),
    }
}

/// `fill DIR`: 1 MiB pieces of data no filesystem compresses, into files
/// of 16 MiB under the guest directory `dir` (a preopen, opened as
/// `vwrite` opens, so capability mode allows it), each synced, until a
/// write is refused (a ZFS volume's quota, ROADMAP ZV1):
/// `written=BYTES errno=N`, or `written=BYTES errno=0` after 1 GiB.
fn fill_dir(dir: &str) -> String {
    use std::io::Write;

    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut piece = vec![0u8; 1 << 20];
    let mut written = 0u64;
    let refused = (0..64).find_map(|f| {
        let path = format!("{dir}/fill-{f}");
        let mut file =
            match bulkhead_native::preopens::open(&path, bulkhead_native::preopens::Mode::Write) {
                Ok(file) => file,
                Err(e) => return Some(e),
            };
        for _ in 0..16 {
            for chunk in piece.chunks_mut(8) {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                chunk.copy_from_slice(&seed.to_le_bytes()[..chunk.len()]);
            }
            if let Err(e) = file.write_all(&piece) {
                return Some(e);
            }
            written += 1 << 20;
        }
        file.sync_all().err()
    });
    let errno = refused.and_then(|e| e.raw_os_error()).unwrap_or(0);
    format!("written={written} errno={errno}")
}

/// A SQL answer as text: rows as `col=value` cells joined by `,`, rows
/// by `;`; a count; or `ok`.
fn sql_text(answer: SqlAnswer) -> String {
    match answer {
        SqlAnswer::Rows(rows) => rows
            .rows
            .iter()
            .map(|row| {
                rows.columns
                    .iter()
                    .zip(row)
                    .map(|(c, v)| {
                        let v = match v {
                            SqlValue::Null => "null".to_string(),
                            SqlValue::Bool(b) => b.to_string(),
                            SqlValue::Int(i) => i.to_string(),
                            SqlValue::Float(f) => f.to_string(),
                            SqlValue::Text(s) => s.clone(),
                            SqlValue::Bytes(b) => format!("{:?}", b.0),
                        };
                        format!("{c}={v}")
                    })
                    .collect::<Vec<_>>()
                    .join(",")
            })
            .collect::<Vec<_>>()
            .join(";"),
        SqlAnswer::Changed(n) => n.to_string(),
        SqlAnswer::Begun(_) | SqlAnswer::Ended => "ok".into(),
    }
}

impl Fixture {
    /// Own sockets (ROADMAP AP2, AP2b): sockets of the app's own, not the
    /// node's.
    fn own_socket(&mut self, verb: &str, rest: &str) -> String {
        match verb {
            // Own sockets (ROADMAP AP2): a UDP datagram from a socket of
            // the app's own, a bind (UDP: std's TCP bind listens too), a
            // TCP bind and listen at an address, a raw socket.
            "udp-own" => {
                outcome(std::net::UdpSocket::bind("0.0.0.0:0").and_then(|s| s.send_to(b"x", rest)))
            }
            "bind" => outcome(std::net::UdpSocket::bind(rest)),
            "listen" => outcome(std::net::TcpListener::bind(rest)),
            // Inbound to own sockets (ROADMAP AP2b): a datagram waited for
            // at a bound address (400 ms, inside a callback's deadline), and a
            // listener kept open.
            "udp-wait" => match std::net::UdpSocket::bind(rest).and_then(|s| {
                s.set_read_timeout(Some(std::time::Duration::from_millis(400)))?;
                let mut b = [0u8; 64];
                s.recv_from(&mut b)
            }) {
                Ok((n, from)) => format!("got {n} from {from}"),
                Err(e) => format!("err:{e}"),
            },
            "listen-keep" => match std::net::TcpListener::bind(rest) {
                Ok(l) => {
                    self.listeners.push(l);
                    "ok".into()
                }
                Err(e) => format!("err:{e}"),
            },
            "raw" => outcome(rustix::net::socket(
                rustix::net::AddressFamily::INET,
                rustix::net::SocketType::RAW,
                Some(rustix::net::ipproto::ICMP),
            )),
            other => format!("err:{other} is not an own-socket command"),
        }
    }

    /// Sockets through the node: `udp-bind ADDR` (its socket),
    /// `udp-send S ADDR TEXT`, `udp-recv S` (`FROM TEXT` or `none`),
    /// `net-watch S TAG`; `tcp-connect ADDR` keeps the passed stream (its
    /// socket), `tcp-write S TEXT`, `tcp-close S` drops it and tells the
    /// node, `tcp-close-keep S` tells the node and keeps it, `tcp-probe S
    /// [listen]` sets the stream non-blocking and, asked, makes it listen
    /// (`nonblock=… listen=…`: what a passed stream's rights allow;
    /// capability mode itself refuses `connect` and `bind`, and Linux's
    /// seccomp filter kills an app calling `listen`).
    fn net(&mut self, ctx: &mut Ctx, verb: &str, first: &str, tail: &str) -> String {
        use std::io::Write;
        let socket = || first.parse::<u32>().unwrap_or(u32::MAX);
        let addr = |s: &str| s.parse::<std::net::SocketAddr>();
        let request = match verb {
            "udp-bind" | "tcp-connect" => match addr(first) {
                Ok(a) if verb == "udp-bind" => NetRequest::UdpBind(a),
                Ok(a) => NetRequest::Connect(a),
                Err(e) => return format!("err:{e}"),
            },
            "udp-send" => {
                let (to, text) = tail.split_once(' ').unwrap_or((tail, ""));
                match addr(to) {
                    Ok(to) => NetRequest::UdpSend {
                        socket: socket(),
                        to,
                        data: bulkhead_native::protocol::Bytes(text.as_bytes().to_vec()),
                    },
                    Err(e) => return format!("err:{e}"),
                }
            }
            "udp-recv" => NetRequest::UdpRecv(socket()),
            "net-watch" => NetRequest::Notify {
                socket: socket(),
                tag: tail.parse().unwrap_or(0),
            },
            "tcp-write" => {
                return match self.streams.get_mut(&socket()) {
                    Some(s) => outcome(s.write_all(tail.as_bytes())),
                    None => "err:no stream".into(),
                };
            }
            "tcp-probe" => {
                let Some(s) = self.streams.get(&socket()) else {
                    return "err:no stream".into();
                };
                let nonblock = outcome(s.set_nonblocking(true));
                let listen = if tail == "listen" {
                    outcome(rustix::net::listen(s, 1))
                } else {
                    "not asked".into()
                };
                return format!("nonblock={nonblock} listen={listen}");
            }
            "tcp-close" => {
                self.streams.remove(&socket());
                NetRequest::Close(socket())
            }
            _ => NetRequest::Close(socket()),
        };
        match ctx.net(request) {
            Ok(NetAnswer::Udp { socket, .. }) => socket.to_string(),
            Ok(NetAnswer::Stream(s)) => match app::take_fd(s.fd) {
                Ok(fd) => {
                    self.streams.insert(s.socket, std::net::TcpStream::from(fd));
                    s.socket.to_string()
                }
                Err(e) => format!("err:{e}"),
            },
            Ok(NetAnswer::Datagram(Some((from, data)))) => {
                format!("{from} {}", String::from_utf8_lossy(&data.0))
            }
            Ok(NetAnswer::Datagram(None)) => "none".into(),
            Ok(_) => "ok".into(),
            Err(e) => format!("err:{e:?}"),
        }
    }

    /// `sql-q DS STMT`, `sql-x DS STMT`, `sql-begin DS`; inside the open
    /// transaction `sql-tq STMT`, `sql-tx STMT`, `sql-commit`,
    /// `sql-rollback`; `sql-drop` forgets it as a dropped handle does
    /// (`end_transaction_quietly`). Errors as `err:` and the error.
    fn sql(&mut self, ctx: &mut Ctx, verb: &str, first: &str, tail: &str, rest: &str) -> String {
        let request = match verb {
            "sql-q" => SqlRequest::Query {
                datasource: first.into(),
                statement: tail.into(),
                params: Vec::new(),
            },
            "sql-x" => SqlRequest::Execute {
                datasource: first.into(),
                statement: tail.into(),
                params: Vec::new(),
            },
            "sql-begin" => SqlRequest::Begin(first.into()),
            "sql-drop" => {
                if let Some(tx) = self.tx.take() {
                    app::end_transaction_quietly(tx);
                }
                return "ok".into();
            }
            _ => {
                let Some(tx) = self.tx else {
                    return "err:no transaction".into();
                };
                match verb {
                    "sql-tq" => SqlRequest::TxQuery {
                        tx,
                        statement: rest.into(),
                        params: Vec::new(),
                    },
                    "sql-tx" => SqlRequest::TxExecute {
                        tx,
                        statement: rest.into(),
                        params: Vec::new(),
                    },
                    _ => {
                        self.tx = None;
                        SqlRequest::TxEnd {
                            tx,
                            commit: verb == "sql-commit",
                        }
                    }
                }
            }
        };
        match ctx.sql(request) {
            Ok(SqlAnswer::Begun(tx)) => {
                self.tx = Some(tx);
                "ok".into()
            }
            Ok(answer) => sql_text(answer),
            Err(e) => format!("err:{e:?}"),
        }
    }

    fn run(&mut self, ctx: &mut Ctx, call: CallRef, command: &str) -> Option<String> {
        let (verb, rest) = command.split_once(' ').unwrap_or((command, ""));
        let (first, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        let pid = || parse_pid(first).unwrap_or_else(|| panic!("not a pid: {first}"));
        Some(match verb {
            "echo" => rest.to_string(),
            "self" => pid_text(ctx.self_pid()),
            "selfs" => {
                let started = std::time::Instant::now();
                for _ in 0..first.parse::<u64>().unwrap_or(0) {
                    std::hint::black_box(ctx.self_pid());
                }
                started.elapsed().as_nanos().to_string()
            }
            "call" => match ctx.call(pid(), text(tail), 5_000) {
                Ok(reply) => String::from_utf8_lossy(&reply.body).into_owned(),
                Err(e) => format!("err:{e:?}"),
            },
            // `n` calls to `pid`, one at a time, timed in nanoseconds
            // (ROADMAP AP1b: against a sender's `call-n`).
            "call-n" => call_n(ctx, pid(), tail.parse().unwrap_or(0)),
            "bigcall" => big_call(ctx, pid(), tail.parse().unwrap_or(0)),
            "bigcall-n" => big_call_n(ctx, pid(), tail),
            "cast" => {
                ctx.cast(pid(), text(tail));
                "ok".into()
            }
            "call-app" => {
                let (key, cmd) = tail.split_once(' ').unwrap_or((tail, ""));
                match ctx.call_app(first, keyed(key, cmd), 5_000) {
                    Ok(reply) => String::from_utf8_lossy(&reply.body).into_owned(),
                    Err(e) => format!("err:{e:?}"),
                }
            }
            "after" => ctx
                .send_after(first.parse().unwrap_or(0), text(tail))
                .to_string(),
            "link" => {
                ctx.link(pid());
                "ok".into()
            }
            "monitor" => ctx.monitor(pid()).to_string(),
            "trap" => {
                ctx.trap_exits(true);
                "ok".into()
            }
            "infos" => self.infos.join("\n"),
            "cbor-casts" => self.cbor_casts.join("\n"),
            "note" => {
                self.notes.push(rest.to_string());
                "ok".into()
            }
            "notes" => self.notes.join(","),
            "loaded-from" => self.loaded_from.clone().unwrap_or_else(|| "none".into()),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "ids" => format!(
                "{} {}",
                rustix::process::getuid().as_raw(),
                rustix::process::getgid().as_raw()
            ),
            "os-pid" => std::process::id().to_string(),
            "fail-save" => {
                self.fail_save = true;
                "ok".into()
            }
            "register" => match ctx.register(first) {
                Ok(()) => "ok".into(),
                Err(e) => format!("err:{e:?}"),
            },
            "whereis" => ctx.whereis(first).map_or_else(|| "none".into(), pid_text),
            "exit" => {
                let reason = match tail {
                    "normal" => ExitReason::Normal,
                    "kill" => ExitReason::Killed,
                    other => ExitReason::Crashed(other.to_string()),
                };
                ctx.exit(pid(), reason);
                "ok".into()
            }
            "noreply" => {
                self.waiting = Some(call);
                return None;
            }
            // `sender-reply <ms> <text>`: the call left waiting, answered
            // `text` after `ms` by a thread of its own through a sender
            // channel (ROADMAP AP1b).
            "sender-reply" => {
                let ms: u64 = first.parse().unwrap_or(0);
                let answer = tail.to_string();
                return match ctx.sender() {
                    Ok(mut sender) => {
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(ms));
                            sender.reply(call, text(&answer));
                        });
                        None
                    }
                    Err(e) => Some(format!("err:{e:?}")),
                };
            }
            "log" => {
                app::log(Level::Warn, rest);
                "ok".into()
            }
            // The traced call's `traceparent`, or `none` (ROADMAP O1).
            "trace" => self
                .incoming_trace
                .map_or_else(|| "none".into(), |t| t.traceparent()),
            "log-at" => {
                app::log(level(first), tail);
                "ok".into()
            }
            "print" => {
                println!("{rest}");
                "ok".into()
            }
            "eprint" => {
                eprintln!("{rest}");
                "ok".into()
            }
            "udp-bind" | "udp-send" | "udp-recv" | "net-watch" | "tcp-connect" | "tcp-write"
            | "tcp-close" | "tcp-close-keep" | "tcp-probe" => self.net(ctx, verb, first, tail),
            "sql-q" | "sql-x" | "sql-begin" | "sql-tq" | "sql-tx" | "sql-commit"
            | "sql-rollback" | "sql-drop" => self.sql(ctx, verb, first, tail, rest),
            "panic" => panic!("asked to"),
            "abort" => std::process::abort(),
            "break-channel" => {
                app::break_channel_for_tests();
                "ok".into()
            }
            "published" => {
                app::published_revision(first).map_or_else(|| "none".into(), |r| r.to_string())
            }
            "fd" => match first.parse() {
                Ok(id) => read_passed(FdRef(id)),
                Err(_) => "err:fd ID".into(),
            },
            "spin" => loop {
                std::hint::spin_loop();
            },
            "hold" => {
                let mib: usize = rest.parse().unwrap_or(0);
                self.held.push(std::hint::black_box(vec![1u8; mib << 20]));
                "ok".into()
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "forks" => {
                let mut words = rest.split(' ');
                let n = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                let mib = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
                forks(n, mib, words.next() == Some("term-proof"))
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "setsid-child" => setsid_child(),
            "threads" => {
                let n: usize = rest.parse().unwrap_or(0);
                let mut made = 0;
                let mut err = "none".to_string();
                for _ in 0..n {
                    match std::thread::Builder::new().stack_size(256 << 10).spawn(|| {
                        loop {
                            std::thread::park();
                        }
                    }) {
                        Ok(_) => made += 1,
                        Err(e) => {
                            err = e.to_string();
                            break;
                        }
                    }
                }
                format!("made={made} err={err}")
            }
            "alloc" => {
                let mib: usize = rest.parse().unwrap_or(0);
                let v = vec![1u8; mib << 20];
                format!("ok {}", std::hint::black_box(v).len() >> 20)
            }
            "read" => outcome(std::fs::read(rest)),
            "write" => outcome(std::fs::write(rest, b"x")),
            "fill" => fill_dir(rest),
            "connect" => outcome(std::net::TcpStream::connect(rest)),
            "udp-own" | "bind" | "listen" | "raw" | "udp-wait" | "listen-keep" => {
                self.own_socket(verb, rest)
            }
            "exec" => outcome(std::process::Command::new("/bin/true").status()),
            #[cfg(target_os = "linux")]
            "io-uring" => {
                let mut params = rustix::io_uring::io_uring_params::default();
                // SAFETY: one entry and zeroed parameters; the ring's
                // descriptor, if one came, is dropped without being mapped.
                outcome(unsafe { rustix::io_uring::io_uring_setup(1, &mut params) })
            }
            #[cfg(target_os = "linux")]
            "memfd" => outcome(rustix::fs::memfd_create(
                "fixture",
                rustix::fs::MemfdFlags::CLOEXEC,
            )),
            #[cfg(target_os = "linux")]
            "user-namespace" => {
                // SAFETY: `clone` with a null stack acts as `fork`; with
                // the namespace flag refused nothing is made, and a child
                // that was made exits at once.
                let r = unsafe {
                    libc_syscall(
                        SYS_CLONE,
                        CLONE_NEWUSER | SIGCHLD,
                        0usize,
                        0usize,
                        0usize,
                        0usize,
                    )
                };
                match r {
                    0 => std::process::exit(0),
                    -1 => format!("err:{}", std::io::Error::last_os_error()),
                    _ => "ok".into(),
                }
            }
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "shrink-channel" => match CHANNEL_MEMFD.get() {
                Some(memfd) => outcome(rustix::fs::ftruncate(memfd, 0)),
                None => "err:no copy of the channel's memfd".into(),
            },
            "vread" => outcome(read_guest(rest)),
            "vwrite" => outcome(
                bulkhead_native::preopens::open(rest, bulkhead_native::preopens::Mode::Write)
                    .and_then(|mut f| std::io::Write::write_all(&mut f, b"x")),
            ),
            "vcat" => match read_guest(rest).map(|b| String::from_utf8_lossy(&b).into_owned()) {
                Ok(contents) => contents,
                Err(e) => format!("err:{e}"),
            },
            "priv" => match std::env::var(bulkhead_native::protocol::PRIV_ENV) {
                // The bundle's files are the preopen `/priv` too.
                Ok(_) => outcome(read_guest(&format!("/priv/{rest}"))),
                Err(_) => "err:no priv".into(),
            },
            "dumpable" => dumpable(),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "listeners" => driver_listeners()
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>()
                .join(","),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "accept" => match driver_listeners().iter().find(|(name, _)| name == rest) {
                Some((_, fd)) => accept_and_greet(std::os::fd::AsFd::as_fd(fd)),
                None => "err:no such listener".into(),
            },
            "admin-stream"
            | "metrics-text"
            | "sender-metrics-text"
            | "driver-connect"
            | "sender-connect"
            | "driver-connect-to"
            | "sender-connect-to" => driver_request(ctx, verb, rest),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "accept-fd" => {
                let n: i32 = rest.parse().unwrap_or(-1);
                // SAFETY: only a borrow for one call; a number that is not
                // open fails with EBADF, as the test may intend.
                let fd = unsafe { std::os::fd::BorrowedFd::borrow_raw(n) };
                match rustix::net::accept(fd) {
                    Ok(_) => "ok".into(),
                    Err(e) => format!("err:{}", std::io::Error::from(e)),
                }
            }
            "kv" => kv(ctx, rest),
            "group" => group(ctx, first, tail),
            "refuse" | "refuse-acl" | "requests" => misbehave(ctx, verb, first, tail),
            "config" => match ctx.config(first) {
                Ok(v) => v.unwrap_or_else(|| "none".into()),
                Err(e) => format!("err:{e:?}"),
            },
            "config-all" => match ctx.config_all() {
                Ok(all) => all
                    .into_iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(","),
                Err(e) => format!("err:{e:?}"),
            },
            "secret" => match ctx.secret(first) {
                Ok(v) => String::from_utf8_lossy(&v).into_owned(),
                Err(e) => format!("err:{e:?}"),
            },
            "ext" => extension(ctx, first, tail),
            "metric" => metric(ctx, first, tail),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "sender" => self.senders.command(ctx, rest),
            #[cfg(any(target_os = "linux", target_os = "freebsd"))]
            "blob-create" | "blob-fill" | "blob-map" | "blob-unmap" | "blob-seal"
            | "blob-share" | "blob-open" | "blob-reread" | "blob-release" | "blob-try"
            | "blob-drop" | "sender-blob" | "blob-for-caller" => {
                self.blobs.command(ctx, call, verb, rest)
            }
            "kill" => {
                let target: i32 = rest.parse().unwrap_or(0);
                // SAFETY: `kill` takes no pointers; any pid and signal 0
                // (an existence check) is defined.
                let r = unsafe { libc_kill(target, 0) };
                if r == 0 {
                    "ok".into()
                } else {
                    format!("err:{}", std::io::Error::last_os_error())
                }
            }
            other => format!("err:unknown command {other}"),
        })
    }
}

/// `n` calls to `to`, one at a time: the nanoseconds they took.
fn call_n(ctx: &mut Ctx, to: Pid, n: u32) -> String {
    let started = std::time::Instant::now();
    for _ in 0..n {
        if let Err(e) = ctx.call(to, text("echo x"), 5_000) {
            return format!("err:{e:?}");
        }
    }
    started.elapsed().as_nanos().to_string()
}

unsafe extern "C" {
    #[link_name = "kill"]
    fn libc_kill(pid: i32, sig: i32) -> i32;
    #[cfg(target_os = "linux")]
    #[link_name = "syscall"]
    fn libc_syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
}

/// `clone`'s number, its flag for a new user namespace, and the signal a
/// forked child sends at its end.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const SYS_CLONE: std::ffi::c_long = 56;
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const SYS_CLONE: std::ffi::c_long = 220;
#[cfg(target_os = "linux")]
const CLONE_NEWUSER: usize = 0x1000_0000;
#[cfg(target_os = "linux")]
const SIGCHLD: usize = 17;

impl App for Fixture {
    fn init(_ctx: &mut Ctx, args: Vec<u8>) -> Result<Self, String> {
        if args == b"fail" {
            return Err("asked to fail".into());
        }
        Ok(Self::default())
    }

    fn save_snapshot(&self) -> Result<Vec<u8>, String> {
        if self.fail_save {
            return Err("asked to fail".into());
        }
        Ok(self.notes.join("\n").into_bytes())
    }

    fn load_snapshot(
        _ctx: &mut Ctx,
        from_version: &str,
        snapshot: Vec<u8>,
    ) -> Result<Self, String> {
        let snapshot = String::from_utf8_lossy(&snapshot).into_owned();
        if snapshot.lines().any(|note| note == "refuse") {
            return Err("asked to refuse".into());
        }
        Ok(Self {
            notes: snapshot.lines().map(str::to_string).collect(),
            loaded_from: Some(from_version.to_string()),
            ..Self::default()
        })
    }

    fn handle_call(&mut self, ctx: &mut Ctx, call: CallRef, msg: Envelope) -> Option<Envelope> {
        // A Modbus call the node forwards (ROADMAP DA5), standing in for
        // the driver: answered `Ok(function)`, with the call's schema.
        if msg.schema.as_deref() == Some("bulkhead/modbus") {
            let function =
                ciborium::from_reader::<(String, ciborium::Value), _>(msg.body.as_slice())
                    .map_or_else(|e| format!("bad call: {e}"), |(f, _)| f);
            let mut body = Vec::new();
            let _ = ciborium::into_writer(&Ok::<String, ()>(function), &mut body);
            let mut reply = Envelope::new("application/cbor", body);
            reply.schema = msg.schema;
            return Some(reply);
        }
        // A bulk body (`bigcall-n`), answered with its length and not
        // read: what PF1 measures is the node's part.
        if msg.content_type == BULK {
            return Some(text(msg.body.len().to_string()));
        }
        // `{"key": ..., "cmd": ...}` from `call-app`: a body a pool can
        // hash, carrying a command.
        // Kept, and formatted only when asked: formatted for every call, it
        // was most of what a traced call cost in `native_cost` (ROADMAP O1b).
        self.incoming_trace = msg.trace.as_deref().copied();
        let command = if msg.content_type == "application/json" {
            serde_json::from_slice::<serde_json::Value>(&msg.body)
                .ok()
                .and_then(|v| v["cmd"].as_str().map(str::to_string))
                .unwrap_or_default()
        } else {
            String::from_utf8_lossy(&msg.body).into_owned()
        };
        // Answered by a thread of its own, so not in `run` (ROADMAP BL2).
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        if let Some(rest) = command.strip_prefix("sender-blob-for-caller ") {
            let (size, body) = rest.split_once(' ').unwrap_or((rest, ""));
            return crate::blobs::for_caller_from_sender(ctx, call, size, body).map(text);
        }
        self.run(ctx, call, &command).map(text)
    }

    fn handle_cast(&mut self, ctx: &mut Ctx, msg: Envelope) {
        if msg.content_type == "application/cbor" {
            self.cbor_casts
                .push(msg.body.iter().map(|b| format!("{b:02x}")).collect());
        }
        let body = String::from_utf8_lossy(&msg.body).into_owned();
        if let Some(rest) = body.strip_prefix("reply ")
            && let Some(call) = self.waiting.take()
        {
            ctx.reply(call, text(rest));
        } else {
            self.infos.push(format!("cast {body}"));
        }
    }

    fn handle_info(&mut self, _ctx: &mut Ctx, info: Info) {
        self.infos.push(match info {
            Info::Exit { from, reason } => format!("exit {} {reason:?}", pid_text(from)),
            Info::Down {
                reference,
                pid,
                reason,
            } => format!("down {reference} {} {reason:?}", pid_text(pid)),
            Info::Timer { reference, msg } => {
                format!("timer {reference} {}", String::from_utf8_lossy(&msg.body))
            }
            Info::HostEvent { name, msg } if name == "io-ready" || name == "routes" => {
                format!("event {name} {}", String::from_utf8_lossy(&msg.body))
            }
            Info::HostEvent { name, .. } => format!("event {name}"),
            Info::KvChanged {
                watch,
                bucket,
                key,
                entry,
                ..
            } => match entry {
                Some((value, revision)) => format!(
                    "kv {watch} {bucket} {key} {}@{revision}",
                    String::from_utf8_lossy(&value.0)
                ),
                None => format!("kv {watch} {bucket} {key} deleted"),
            },
        });
    }
}

/// A copy of the channel's memfd, kept as an app that means harm could
/// (`serve` closes the one it inherits once it is mapped), for
/// `shrink-channel`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
static CHANNEL_MEMFD: std::sync::OnceLock<std::os::fd::OwnedFd> = std::sync::OnceLock::new();

/// Serve the fixture on stdin and stdout.
pub(crate) fn main() -> ExitCode {
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    {
        // SAFETY: the node put the channel's memfd at this number before
        // exec, and it stays open until `serve` takes it below.
        let inherited =
            unsafe { std::os::fd::BorrowedFd::borrow_raw(bulkhead_native::channel::MEMFD_FD) };
        if let Ok(copy) = inherited.try_clone_to_owned() {
            let _ = CHANNEL_MEMFD.set(copy);
        }
    }
    app::serve::<Fixture>()
}

/// The listening sockets the node passed this driver (ROADMAP DA1), taken
/// once.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn driver_listeners() -> &'static [(String, std::os::fd::OwnedFd)] {
    static LISTENERS: std::sync::OnceLock<Vec<(String, std::os::fd::OwnedFd)>> =
        std::sync::OnceLock::new();
    LISTENERS.get_or_init(bulkhead_native::driver::listeners)
}

/// Accept one connection on `listener` (by its own descriptor: the filter
/// allows `accept4` on that number alone), write `hello` and close it:
/// the peer's address, or `err:`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn accept_and_greet(listener: std::os::fd::BorrowedFd<'_>) -> String {
    match rustix::net::acceptfrom_with(listener, rustix::net::SocketFlags::CLOEXEC) {
        Ok((conn, peer)) => {
            let _ = rustix::io::write(&conn, b"hello\n");
            format!("{peer:?}")
        }
        Err(e) => format!("err:{}", std::io::Error::from(e)),
    }
}

/// Whether the kernel would dump this process's core: `yes` or `no`.
#[cfg(target_os = "linux")]
fn dumpable() -> String {
    use rustix::process::{DumpableBehavior, dumpable_behavior};
    match dumpable_behavior() {
        Ok(DumpableBehavior::NotDumpable) => "no".into(),
        Ok(_) => "yes".into(),
        Err(e) => format!("err:{e}"),
    }
}

/// FreeBSD: whether other processes may trace it, which also decides its
/// core dump (`procctl(PROC_TRACE_STATUS)`).
#[cfg(target_os = "freebsd")]
fn dumpable() -> String {
    use rustix::process::{TracingStatus, trace_status};
    match trace_status(None) {
        Ok(TracingStatus::NotTraceble) => "no".into(),
        Ok(_) => "yes".into(),
        Err(e) => format!("err:{e}"),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "freebsd")))]
fn dumpable() -> String {
    "err:linux and freebsd only".into()
}

/// `bigcall PID MIB`: a call to `to` with a body of `mib` MiB.
fn big_call(ctx: &mut Ctx, to: Pid, mib: usize) -> String {
    let body = Envelope::new("text/plain", vec![b'x'; mib << 20]);
    match ctx.call(to, body, 5_000) {
        Ok(reply) => String::from_utf8_lossy(&reply.body).into_owned(),
        Err(e) => format!("err:{e:?}"),
    }
}

/// `bigcall-n PID KIB N`: `N` calls to `to`, one at a time, each with a
/// body of `KIB` KiB that the callee answers with its length (ROADMAP
/// PF1); the nanoseconds they took.
fn big_call_n(ctx: &mut Ctx, to: Pid, args: &str) -> String {
    let mut words = args.split(' ').map(|w| w.parse::<usize>().unwrap_or(0));
    let (kib, n) = (words.next().unwrap_or(0), words.next().unwrap_or(0));
    let started = std::time::Instant::now();
    for _ in 0..n {
        let body = Envelope::new(BULK, vec![b'x'; kib << 10]);
        match ctx.call(to, body, 5_000) {
            Ok(reply) if reply.body == (kib << 10).to_string().as_bytes() => {}
            Ok(reply) => return format!("err:{}", String::from_utf8_lossy(&reply.body)),
            Err(e) => return format!("err:{e:?}"),
        }
    }
    started.elapsed().as_nanos().to_string()
}

/// `kv OP BUCKET ...`: the keyvalue requests, answered as text (`err:` and
/// the error for a failure).
fn kv(ctx: &mut Ctx, command: &str) -> String {
    let words: Vec<&str> = command.split(' ').collect();
    let (op, bucket) = (words[0], words.get(1).copied().unwrap_or(""));
    let arg = |i: usize| words.get(i).copied().unwrap_or("");
    let text = |v: Vec<u8>| String::from_utf8_lossy(&v).into_owned();
    let out = if op == "unwatch" {
        ctx.unwatch(bucket.parse().unwrap_or(0))
            .map(|()| "ok".to_string())
    } else if op == "handle-get" {
        // `kv handle-get HANDLE KEY`: a get on a bucket handle as given.
        app::get_on_handle_for_tests(bucket.parse().unwrap_or(u32::MAX), arg(2))
            .map(|v| v.map_or_else(|| "none".into(), text))
    } else {
        let mut b = ctx.bucket(bucket);
        match op {
            "get" => b.get(arg(2)).map(|v| v.map_or_else(|| "none".into(), text)),
            "set" => b.set(arg(2), arg(3).as_bytes()).map(|()| "ok".into()),
            "del" => b.delete(arg(2)).map(|()| "ok".into()),
            "exists" => b.exists(arg(2)).map(|found| found.to_string()),
            "keys" => all_keys(&mut b),
            "delmany" => {
                let keys: Vec<String> = arg(2).split(',').map(str::to_string).collect();
                b.delete_many(&keys).map(|()| "ok".into())
            }
            "fill" => (0..arg(2).parse().unwrap_or(0))
                .try_for_each(|i: u32| b.set(&format!("k{i}"), b"x"))
                .map(|()| "ok".into()),
            "incr" => b
                .increment(arg(2), arg(3).parse().unwrap_or(1))
                .map(|n| n.to_string()),
            "many" => {
                let keys: Vec<String> = arg(2).split(',').map(str::to_string).collect();
                b.get_many(&keys).map(|vs| {
                    vs.into_iter()
                        .map(|v| v.map_or_else(|| "-".into(), text))
                        .collect::<Vec<_>>()
                        .join(",")
                })
            }
            "bigmany" => {
                let entries: Vec<(String, Vec<u8>)> = (0..arg(2).parse().unwrap_or(0))
                    .map(|i: u32| (format!("big-{i}"), vec![b'x'; 1 << 20]))
                    .collect();
                b.set_many(&entries).map(|()| "ok".into())
            }
            "bigset" => (0..arg(2).parse().unwrap_or(0))
                .try_for_each(|i: u32| b.set(&format!("big-{i}"), &vec![b'x'; 1 << 20]))
                .map(|()| "ok".into()),
            "bigget" => {
                let keys: Vec<String> = (0..arg(2).parse().unwrap_or(0))
                    .map(|i: u32| format!("big-{i}"))
                    .collect();
                b.get_many(&keys)
                    .map(|vs| vs.iter().flatten().count().to_string())
            }
            "setmany" => {
                let entries: Vec<(String, Vec<u8>)> = arg(2)
                    .split(',')
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.as_bytes().to_vec()))
                    .collect();
                b.set_many(&entries).map(|()| "ok".into())
            }
            "entry" => b
                .entry(arg(2))
                .map(|e| e.map_or_else(|| "none".into(), |(v, r)| format!("{}@{r}", text(v)))),
            "rev" => b.revision().map(|r| r.to_string()),
            "scan" => b
                .scan(bulkhead_native::protocol::ScanQuery {
                    prefix: Some(arg(2).to_string()),
                    ..Default::default()
                })
                .map(|page| {
                    page.entries
                        .into_iter()
                        .map(|(k, v, r)| format!("{k}={}@{r}", text(v.0)))
                        .collect::<Vec<_>>()
                        .join(",")
                }),
            "cas" => {
                let expected = arg(3).parse().ok();
                b.compare_and_swap(arg(2), expected, arg(4).as_bytes())
                    .map(|r| r.to_string())
            }
            "watch" => b.watch(arg(2)).map(|w| w.id.to_string()),
            "gets" => {
                let n: u64 = arg(2).parse().unwrap_or(0);
                let started = std::time::Instant::now();
                let mut out = Ok(String::new());
                for _ in 0..n {
                    if let Err(e) = b.get("t") {
                        out = Err(e);
                        break;
                    }
                }
                out.map(|_| started.elapsed().as_nanos().to_string())
            }
            "watchp" => b.watch_prefix(arg(2)).map(|w| w.id.to_string()),
            other => return format!("err:unknown kv op {other}"),
        }
    };
    out.unwrap_or_else(|e| format!("err:{e:?}"))
}

/// `group OP GROUP [TEXT]`: `join`, `leave`, `members` (how many),
/// `publish` (to how many).
fn group(ctx: &mut Ctx, op: &str, rest: &str) -> String {
    let (name, text_part) = rest.split_once(' ').unwrap_or((rest, ""));
    let out = match op {
        "join" => ctx.join_group(name).map(|()| "ok".to_string()),
        "leave" => ctx.leave_group(name).map(|()| "ok".to_string()),
        "members" => ctx.group_members(name).map(|m| m.len().to_string()),
        "publish" => ctx.publish(name, text(text_part)).map(|n| n.to_string()),
        other => return format!("err:unknown group op {other}"),
    };
    out.unwrap_or_else(|e| format!("err:{e:?}"))
}

/// `metric register KIND NAME`, the id; `metric add ID N`,
/// `metric set ID N`, `metric observe ID N`, queued until the callback
/// ends.
fn metric(ctx: &mut Ctx, op: &str, rest: &str) -> String {
    use bulkhead_native::protocol::MetricKind;
    let (a, b) = rest.split_once(' ').unwrap_or((rest, ""));
    match op {
        "register" => {
            let kind = match a {
                "gauge" => MetricKind::Gauge,
                "histogram" => MetricKind::Histogram,
                _ => MetricKind::Counter,
            };
            ctx.register_metric(kind, b, "a fixture metric", &[], &[])
                .map_or_else(|e| format!("err:{e:?}"), |id| id.to_string())
        }
        "add" | "set" | "observe" => {
            let (id, value) = (a.parse().unwrap_or(0), b.parse().unwrap_or(0.0));
            match op {
                "add" => ctx.metric_add(id, value),
                "set" => ctx.metric_set(id, value),
                _ => ctx.metric_observe(id, value),
            }
            "queued".into()
        }
        other => format!("err:unknown metric op {other}"),
    }
}

/// What the descriptor the node passed as `fd` reads, up to 1 KiB.
fn read_passed(fd: FdRef) -> String {
    let mut file = match app::take_fd(fd) {
        Ok(owned) => std::fs::File::from(owned),
        Err(e) => return format!("err:{e}"),
    };
    let mut buf = vec![0; 1024];
    match file.read(&mut buf) {
        Ok(n) => String::from_utf8_lossy(&buf[..n]).into_owned(),
        Err(e) => format!("err:{e}"),
    }
}

/// `ext PACKAGE FUNCTION JSON`: the extension call with the JSON
/// arguments in CBOR, answered with its result as JSON.
fn extension(ctx: &mut Ctx, package: &str, rest: &str) -> String {
    let (function, json) = rest.split_once(' ').unwrap_or((rest, "null"));
    let args: serde_json::Value = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => return format!("err:json {e}"),
    };
    let mut encoded = Vec::new();
    if let Err(e) = ciborium::into_writer(&args, &mut encoded) {
        return format!("err:cbor {e}");
    }
    match ctx.extension(package, function, encoded) {
        Ok(result) => match ciborium::from_reader::<serde_json::Value, _>(result.as_slice()) {
            Ok(v) => v.to_string(),
            Err(e) => format!("err:result {e}"),
        },
        Err(e) => format!("err:{e:?}"),
    }
}

/// Fork a child that tries to leave the instance's process group
/// (ROADMAP PS7): `setsid`, then sleep. `refused` if it could not (the
/// runner's seccomp filter on Linux ends it with `SIGSYS`), `escaped
/// <pid>` if it is still running in a session of its own.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn setsid_child() -> String {
    // SAFETY: the child makes only async-signal-safe calls and exits.
    match unsafe { libc::fork() } {
        // SAFETY: in the child: libc calls, then exit.
        0 => unsafe {
            // The app's SIGSYS handler is the parent's; die of the signal.
            libc::signal(libc::SIGSYS, libc::SIG_DFL);
            if libc::setsid() < 0 {
                libc::_exit(1);
            }
            libc::sleep(60);
            libc::_exit(0)
        },
        -1 => format!("err:{}", std::io::Error::last_os_error()),
        pid => {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let mut status = 0;
            // SAFETY: an out parameter on the stack; this process's child.
            match unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) } {
                0 => format!("escaped {pid}"),
                _ => "refused".into(),
            }
        }
    }
}

/// `forks N MIB`: fork `n` children, each touching `mib` MiB and then
/// sleeping a minute (no exec: capability mode refuses it); after 200 ms,
/// how many were made, how many still live, the last one's pid
/// and the first refusal.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn forks(n: usize, mib: usize, term_proof: bool) -> String {
    let mut pids = Vec::new();
    let mut err = "none".to_string();
    for _ in 0..n {
        // SAFETY: the child makes only async-signal-safe calls (`malloc`
        // aside, which FreeBSD's and glibc's allow after `fork`) and exits.
        match unsafe { libc::fork() } {
            // SAFETY: in the child: its own heap and libc calls, then exit.
            0 => unsafe {
                if term_proof {
                    libc::signal(libc::SIGTERM, libc::SIG_IGN);
                }
                if mib > 0 {
                    let p = libc::malloc(mib << 20);
                    if p.is_null() {
                        libc::_exit(3);
                    }
                    libc::memset(p, 1, mib << 20);
                }
                libc::sleep(60);
                libc::_exit(0)
            },
            -1 => {
                err = std::io::Error::last_os_error().to_string();
                break;
            }
            pid => pids.push(pid),
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    let alive = pids
        .iter()
        .filter(|&&pid| {
            let mut status = 0;
            // SAFETY: an out parameter on the stack; this process's child.
            unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) == 0 }
        })
        .count();
    format!(
        "made={} alive={alive} last={} err={err}",
        pids.len(),
        pids.last().copied().unwrap_or(0)
    )
}

/// The node's own drivers' requests (ROADMAP DA7): `admin-stream <text>`
/// writes `text` into a stream to the node's admin API and answers what
/// the node sent back until it closed; `metrics-text` and
/// `sender-metrics-text` (through a sender channel of a thread of its own)
/// answer the node's metrics; `driver-connect` and `sender-connect`
/// answer what a connection the node made to the profile's endpoint gave
/// until its peer closed it (ROADMAP DA3); `driver-connect-to HOST PORT`
/// and `sender-connect-to HOST PORT` the same for a connection an egress
/// driver asked for (DA4).
fn driver_request(ctx: &mut Ctx, verb: &str, rest: &str) -> String {
    match verb {
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        "admin-stream" => match ctx.admin_stream() {
            Ok(fd) => {
                use std::io::{Read, Write};
                let mut stream = std::os::unix::net::UnixStream::from(fd);
                let mut got = String::new();
                match stream
                    .write_all(rest.as_bytes())
                    .and_then(|()| stream.shutdown(std::net::Shutdown::Write))
                    .and_then(|()| stream.read_to_string(&mut got))
                {
                    Ok(_) => got,
                    Err(e) => format!("err:{e}"),
                }
            }
            Err(e) => format!("err:{e:?}"),
        },
        "metrics-text" => match ctx.metrics_text() {
            Ok(text) => text,
            Err(e) => format!("err:{e:?}"),
        },
        "sender-metrics-text" => match ctx.sender() {
            Ok(mut sender) => std::thread::spawn(move || match sender.metrics_text() {
                Ok(text) => text,
                Err(e) => format!("err:{e:?}"),
            })
            .join()
            .unwrap_or_else(|_| "err:thread".into()),
            Err(e) => format!("err:{e:?}"),
        },
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        "driver-connect" => match ctx.connect() {
            Ok(fd) => read_all(fd),
            Err(e) => format!("err:{e:?}"),
        },
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        "sender-connect" => match ctx.sender() {
            Ok(mut sender) => std::thread::spawn(move || match sender.connect() {
                Ok(fd) => read_all(fd),
                Err(e) => format!("err:{e:?}"),
            })
            .join()
            .unwrap_or_else(|_| "err:thread".into()),
            Err(e) => format!("err:{e:?}"),
        },
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        "driver-connect-to" => match host_port(rest) {
            Some((host, port)) => match ctx.connect_to(&host, port) {
                Ok(fd) => read_all(fd),
                Err(e) => format!("err:{e:?}"),
            },
            None => "err:usage: driver-connect-to HOST PORT".into(),
        },
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        "sender-connect-to" => match (host_port(rest), ctx.sender()) {
            (Some((host, port)), Ok(mut sender)) => {
                std::thread::spawn(move || match sender.connect_to(&host, port) {
                    Ok(fd) => read_all(fd),
                    Err(e) => format!("err:{e:?}"),
                })
                .join()
                .unwrap_or_else(|_| "err:thread".into())
            }
            (None, _) => "err:usage: sender-connect-to HOST PORT".into(),
            (_, Err(e)) => format!("err:{e:?}"),
        },
        other => format!("err:unknown {other}"),
    }
}

/// `HOST PORT`.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn host_port(rest: &str) -> Option<(String, u16)> {
    let (host, port) = rest.trim().split_once(' ')?;
    Some((host.to_string(), port.trim().parse().ok()?))
}

/// What a passed stream gave until its peer closed it.
#[cfg(any(target_os = "linux", target_os = "freebsd"))]
fn read_all(fd: std::os::fd::OwnedFd) -> String {
    let mut file = std::fs::File::from(fd);
    let mut got = String::new();
    match file.read_to_string(&mut got) {
        Ok(_) => got,
        Err(e) => format!("err:{e}"),
    }
}
