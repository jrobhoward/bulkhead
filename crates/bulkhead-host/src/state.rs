//! Per-instance state on the node. The process functions are in
//! `process.rs`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use tokio::sync::{oneshot, watch};

use crate::config::HostObjects;
use crate::failover::RunUntil;
use crate::instance::InstanceHandle;
use crate::mailbox;
use crate::message::Envelope;
use crate::metrics::AppStats;
use crate::output::Tags;
use crate::pid::Pid;
use crate::process::{Timers, limit};
use crate::runtime::RuntimeInner;
use crate::services::blobs::Blobs;
use crate::services::config::Config;
use crate::services::egress::Egress;
use crate::services::groups::Groups;
use crate::services::keyvalue::KeyValue;
use crate::services::logging::Logging;
use crate::services::metrics::MetricsService;
use crate::services::secrets::Secrets;
use crate::services::sockets::Sockets;
use crate::services::sql::Sql;
use crate::services::{HostState, Service, ServiceCtx, States};
use crate::spec::InstanceSpec;

/// What an instance's host functions reach outside its own state.
pub(crate) struct ProcessContext {
    pub(crate) rt: Arc<RuntimeInner>,
    /// This instance's own handle, for its trap-exits flag and signals.
    pub(crate) me: InstanceHandle,
    /// The instance's own mailbox, for timers. Weak, so it never keeps the
    /// mailbox open.
    pub(crate) mailbox: mailbox::WeakSender,
    /// Messages dropped because the mailbox was full.
    pub(crate) dropped: Arc<AtomicU64>,
    /// The app's host counters (the time waited casts wait).
    pub(crate) stats: Arc<AppStats>,
}

/// A caller waiting on a reply: where the reply goes, and the caller's pid
/// if it is an instance (for `BlobRequest::ShareCaller`, ROADMAP BL2).
#[derive(Debug)]
pub(crate) struct Waiting {
    reply: oneshot::Sender<Envelope>,
    from: Option<Pid>,
}

/// The node's state for one instance. Public only as the opaque
/// [`StoreData`](crate::services::StoreData) extensions take.
pub struct InstanceState {
    pub(crate) pid: Pid,
    tags: Arc<Tags>,
    pub(crate) ctx: ProcessContext,
    pub(crate) registered_names: Vec<String>,
    /// The caller of the call being handled, by call reference: set before
    /// `handle-call` runs, so `process.reply` works during the callback, and
    /// moved to `pending` if it returns `noreply`. Most calls never touch the
    /// map (ROADMAP B12).
    current: Option<(u64, Waiting)>,
    /// Callers waiting on a reply after a `noreply`, by call reference.
    pub(crate) pending: HashMap<u64, Waiting>,
    /// The trace of the message the current callback handles, if traced
    /// (ROADMAP O1): what the callback sends joins it (`crate::trace`).
    pub(crate) trace: Option<crate::message::Trace>,
    pub(crate) timers: Timers,
    /// Most host objects this instance may hold.
    pub(crate) host_objects: HostObjects,
    /// Whether to announce the node's failover role.
    announce_role: bool,
    /// Whether to announce the HTTP route table: a driver app whose
    /// profile asks for it (ROADMAP DA1).
    announce_routes: bool,
    /// A driver that may open admin streams (ROADMAP DA7).
    pub(crate) admin: bool,
    /// A driver that may read the node's metrics (ROADMAP DA7).
    pub(crate) metrics: bool,
    /// The endpoint a driver may have the node connect it to (DA3).
    pub(crate) connect: Option<crate::config::DriverEndpoint>,
    /// The app an egress driver connects for (DA4).
    pub(crate) egress: Option<String>,
    /// Where a driver may have the node connect it by host and port (DA5).
    pub(crate) endpoints: Vec<crate::config::DriverEndpoint>,
    /// The app's `bulkhead-modbus:modbus` scope and grant, for the node's
    /// checks of its calls (DA5).
    pub(crate) modbus: (Option<serde_json::Value>, bool),
    /// The node's failover lease, for an instance bound to it
    /// ([`InstanceSpec::bound_to_lease`]).
    pub(crate) lease: Option<watch::Receiver<RunUntil>>,
    services: States,
}

impl InstanceState {
    /// # Errors
    ///
    /// A message if a preopened directory cannot be opened.
    pub(crate) fn new(pid: Pid, spec: &InstanceSpec, ctx: ProcessContext) -> Result<Self, String> {
        let tags = Arc::new(Tags {
            app: spec.app.clone(),
            version: spec.version.clone(),
            pid,
        });
        let host_objects = ctx.rt.host_objects().grant(&spec.host_objects)?;
        let lease = spec.bound_to_lease.then(|| ctx.rt.failover.run_until());
        let services = States::new(
            &ctx.rt.services,
            spec,
            &ctx.me,
            host_objects,
            &ctx.rt.metrics,
        );
        Ok(Self {
            pid,
            tags,
            ctx,
            registered_names: spec.registered_names.clone(),
            current: None,
            trace: None,
            pending: HashMap::new(),
            timers: Timers::default(),
            host_objects,
            announce_role: spec.announce_role,
            announce_routes: spec.driver.as_ref().is_some_and(|d| d.routes),
            admin: spec.driver.as_ref().is_some_and(|d| d.admin),
            metrics: spec.driver.as_ref().is_some_and(|d| d.metrics),
            connect: spec.driver.as_ref().and_then(|d| d.connect.clone()),
            egress: spec.driver.as_ref().and_then(|d| d.egress.clone()),
            endpoints: spec
                .driver
                .as_ref()
                .map(|d| d.endpoints.clone())
                .unwrap_or_default(),
            modbus: spec
                .services
                .extensions
                .get(crate::services::modbus::MODBUS_PACKAGE)
                .map_or((None, false), |e| (Some(e.scope.clone()), e.granted)),
            lease,
            services,
        })
    }

    /// Whether guest code may run now: always, unless the instance is bound
    /// to a lease that is not current.
    pub(crate) fn within_lease(&self) -> bool {
        self.lease
            .as_ref()
            .is_none_or(|l| l.borrow().allows(tokio::time::Instant::now()))
    }

    /// The host events the services want this instance to see now.
    pub(crate) fn announcements(&self) -> Vec<(String, Envelope)> {
        let mut events = self.services.announce(&self.tags);
        if self.announce_role
            && let Some(role) = self.ctx.rt.failover_role()
        {
            events.push((
                "failover-role".to_string(),
                Envelope::new("text/plain", role),
            ));
        }
        if self.announce_routes
            && let Some(routes) = self.ctx.rt.http_routes()
        {
            events.push((
                "routes".to_string(),
                Envelope::new("application/json", routes),
            ));
        }
        events
    }

    /// Where `app`, not running here, runs now, if on the failover partner
    /// (`Request::Elsewhere`): for a driver given the route table, `None`
    /// for any other instance (ROADMAP DA2).
    pub(crate) fn elsewhere(&self, app: &str) -> Option<u32> {
        self.announce_routes
            .then(|| self.ctx.rt.elsewhere(app))
            .flatten()
    }

    /// A context for the new version's state of the same instance (an
    /// upgrade).
    pub(crate) fn context(&self) -> ProcessContext {
        ProcessContext {
            rt: self.ctx.rt.clone(),
            me: self.ctx.me.clone(),
            mailbox: self.ctx.mailbox.clone(),
            dropped: self.ctx.dropped.clone(),
            stats: self.ctx.stats.clone(),
        }
    }

    /// Move what belongs to the instance rather than to one version (callers
    /// awaiting deferred replies, pending timers) into `to`.
    pub(crate) fn hand_over(&mut self, to: &mut Self) {
        to.current = self.current.take();
        to.pending = std::mem::take(&mut self.pending);
        to.timers = std::mem::take(&mut self.timers);
    }

    /// Remember the caller of the call about to be handled until its reply
    /// is sent.
    pub(crate) fn await_reply(
        &mut self,
        call_ref: u64,
        reply: oneshot::Sender<Envelope>,
        from: Option<Pid>,
    ) {
        self.current = Some((call_ref, Waiting { reply, from }));
    }

    /// The caller of `call_ref`, while it waits on its reply: `Some(pid)`
    /// for an instance, `Some(None)` for the host; `None` once answered or
    /// for a call this instance never had (ROADMAP BL2).
    pub(crate) fn caller(&self, call_ref: u64) -> Option<Option<Pid>> {
        match &self.current {
            Some((r, waiting)) if *r == call_ref => Some(waiting.from),
            _ => self
                .pending
                .get(&call_ref)
                .filter(|w| !w.reply.is_closed())
                .map(|w| w.from),
        }
    }

    /// The caller waiting on `call_ref`'s reply, if it has not been answered
    /// yet. Taking it marks the instance as having woken another task, since
    /// the caller is woken by the reply.
    pub(crate) fn take_reply(&mut self, call_ref: u64) -> Option<oneshot::Sender<Envelope>> {
        let waiting = match self.current.take() {
            Some((r, waiting)) if r == call_ref => Some(waiting.reply),
            other => {
                self.current = other;
                self.pending.remove(&call_ref).map(|w| w.reply)
            }
        };
        if waiting.is_some() {
            self.ctx.me.woke_others();
        }
        waiting
    }

    /// `handle-call` returned `noreply`: its caller, if not answered yet,
    /// waits in `pending`. Callers that gave up (timed out) are pruned so an
    /// app that never answers does not leak them.
    pub(crate) fn defer_reply(&mut self) {
        if let Some((call_ref, waiting)) = self.current.take() {
            self.pending.retain(|_, waiting| !waiting.reply.is_closed());
            self.pending.insert(call_ref, waiting);
        }
    }

    /// After `handle-call` returned `noreply`: an error if the instance now
    /// holds more unanswered calls than `pending_calls_max`.
    pub(crate) fn check_pending(&self) -> Result<(), String> {
        if self.pending.len() > limit(self.host_objects.pending_calls) {
            return Err(PENDING_CALL_LIMIT.to_string());
        }
        Ok(())
    }
}

impl std::fmt::Debug for InstanceState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstanceState")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// Each service reaches its own state in `services`, plus the shared
/// facilities.
macro_rules! host_state {
    ($service:ty, $field:ident) => {
        impl HostState<$service> for InstanceState {
            fn service(&mut self) -> ServiceCtx<'_, <$service as Service>::Instance> {
                ServiceCtx::new(&mut self.services.$field, &self.tags)
            }
        }
    };
}

host_state!(Config, config);
host_state!(Egress, egress);
host_state!(Groups, groups);
host_state!(KeyValue, keyvalue);
host_state!(Logging, logging);
host_state!(Secrets, secrets);
host_state!(MetricsService, metrics);
host_state!(Sql, sql);
host_state!(Sockets, sockets);
host_state!(Blobs, blobs);

/// Exit reason (`crashed`) for an instance over its pending-call limit.
const PENDING_CALL_LIMIT: &str = "pending_call_limit";
