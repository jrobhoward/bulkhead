---------------------------- MODULE StreamReplication ----------------------------
(*
 * Spike S44: durable streams on the HA pair's replicated log. A copy of
 * spike S20's PairReplication.tla (failover, the witness, the data path,
 * faults and every rule switch as there), with a stream added as commands
 * in the same log, as docs/tla/DrReplication.tla copies it for DR. With
 * Streams = FALSE it is S20 exactly: Str_Off1 has Design1's state count.
 *
 * The stream (one work queue, one consumer group of one instance):
 *
 *   - A publish appends an entry "pub" (message v) at the primary. At level
 *     "local" it is confirmed once on the primary's disk; at "pair" once
 *     committed, as a cluster bucket's write is (here: once in acked).
 *   - The stream's state is a fold over a log prefix, as apply is in the
 *     code (State): live messages in order, acknowledged, dead-lettered,
 *     dropped at the limit, refused at the limit, and attempts. At
 *     MaxStream live messages a publish drops the oldest (DiscardOld) or is
 *     refused (committed, then refused at apply, as a write over quota is).
 *   - The primary that runs delivers a live message not acknowledged,
 *     not dead and not in flight to the consumer (DeliverWhileRunning),
 *     only once committed (DeliverCommitted). With DurableDelivery each
 *     delivery is first an entry "dlv" and handed over once committed, so
 *     attempts are counted in the log; without, they are counted in the
 *     primary's memory, which a takeover or crash loses.
 *   - The consumer holds what it was handed (inflight, with the epoch it
 *     came from). It acknowledges a message to the primary of that epoch
 *     (an entry "ack"), or drops it: its deadline passed, or it crashed.
 *     A dropped message is delivered again. After MaxDeliver attempts the
 *     primary dead-letters it (an entry "dead") instead.
 *
 * The properties beyond S20's: a publish committed and not refused is
 * never lost (NoLostPublish); only committed messages are delivered
 * (NoPhantom); a message whose ack committed is never delivered again
 * (AckedStaysAcked); no message is delivered more than MaxDeliver times
 * (MaxDeliverHeld); and, under fairness, every committed message is
 * eventually acknowledged, dead or dropped (EveryPublishSettled).
 *)
EXTENDS Integers, Sequences, FiniteSets

CONSTANTS A, B
CONSTANTS MaxEpoch, MaxWrites, MaxLog, QueueLen, MaxSwitchovers
\* MaxFaults bounds the faults over a whole run (-1: no bound); MaxDown how
\* many components may be failed at once (a node, a link, the witness). A
\* single point of failure is MaxFaults = -1, MaxDown = 1: one failure at a
\* time, any number over time, a new one possibly while a node still
\* catches up from the last.
CONSTANTS MaxFaults, MaxDown
\* Which faults the environment may inject, and whether nodes compact.
CONSTANTS Crashes, LanFaults, SerialFaults, WanFaults, WitnessCrashes, Compaction
\* Design switches.
CONSTANTS Outdated, ReportOnlyInSync, CommitWhileRunning, DurableAck, ReadBarrier,
          LeaseReads, KeepSuffix
\* PromoteAlone: a grant records the partner out of date and the new primary
\* starts alone, and a resumed one alone if the record stands. Otherwise
\* both start in sync and go alone like any primary, so a pair that never
\* commits alone never has a record standing.
CONSTANTS PromoteAlone
\* EagerSync: an alone primary may return to sync mode at any time, not only
\* once the partner holds the whole log (under steady writes it never does).
CONSTANTS EagerSync
\* LostAnswers: the witness acts on a primary's record and the answer is lost
\* (the connection drops, or the answer comes after the primary stopped
\* waiting), so the primary does not learn the record changed. Added
\* 2026-11-09, from the scada soak.
\* UnsureRecord: a primary whose record of its partner out of date went
\* unanswered counts the record as possibly set, and so reports once its
\* partner is in sync; otherwise it keeps what it believed before.
CONSTANTS LostAnswers, UnsureRecord
\* The stream (S44): on or off; its bounds; its rules.
CONSTANTS Streams, MaxPubs, MaxDeliver, MaxStream, DiscardOld
CONSTANTS DeliverCommitted, DurableDelivery, DeliverWhileRunning

Nodes == {A, B}
Msgs == 1..MaxPubs
\* MaxFaults <- NoBound in a config (TLC configs take no negative numbers).
NoBound == -1
Partner(n) == IF n = A THEN B ELSE A
Max(x, y) == IF x >= y THEN x ELSE y
Min(x, y) == IF x <= y THEN x ELSE y

NoEntry == [e |-> 0, v |-> -1, k |-> "w"]
LastE(lg) == IF lg = <<>> THEN 0 ELSE lg[Len(lg)].e
EntE(lg, i) == IF i = 0 THEN 0 ELSE lg[i].e
Prefix(lg, i) == SubSeq(lg, 1, i)
IsPrefix(s, t) == Len(s) <= Len(t) /\ SubSeq(t, 1, Len(s)) = s

Chans == {<<A, B>>, <<B, A>>}

VARIABLES
    \* Failover, as layer 1.
    role,         \* "Primary", "Standby" or "Down"
    epoch,
    alive,
    lease,        \* holds a current lease
    yielding,     \* stepped down for a planned switchover, until it rejoins
    lanUp, serUp, wanUp, wAlive,
    wEpoch, wPromoted,
    \* Replication.
    wAlone,       \* the witness's record: the node it promoted commits alone,
                  \* its partner is out of date (on disk)
    log,          \* entries [e, v]; v = 0 for a no-op, else a write's id
    dur,          \* how much of the log is on disk
    commit,       \* commit index
    base,         \* the log is compacted up to here (a snapshot)
    mode,         \* a primary's commit rule: "sync" or "alone"
    next,         \* a primary's next index to send to its partner
    match,        \* a primary's highest index its partner acked at its epoch
    known,        \* what a node believes of the witness's record while it
                  \* leads: "clear", "set", or "unsure" after a lost answer
    q,            \* LAN queue per direction
    \* Bookkeeping.
    acked,        \* every committed write in order (what clients were told)
    writes, faults, switchovers,
    \* The stream (S44).
    pubs,         \* messages published so far (their ids are 1..pubs)
    localConf,    \* messages confirmed at level "local"
    inflight,     \* the consumer's messages, [m, e]: handed by the primary at e
    hand,         \* a primary's deliveries waiting for their "dlv" entry to commit, [m, i]
    matt,         \* a primary's attempts in memory (without DurableDelivery)
    dc            \* bookkeeping: how often each message was handed over

foVars == <<role, epoch, alive, lease, yielding>>
netVars == <<lanUp, serUp, wanUp, wAlive>>
\* The witness's state, with each node's belief of its record.
witVars == <<wEpoch, wPromoted, wAlone, known>>
dataVars == <<log, dur, commit, base>>
primVars == <<mode, next, match>>
\* The stream's variables a takeover or crash leaves alone, and the
\* primary's memory of it, which they reset.
pubVars == <<pubs, localConf, inflight, dc>>
memVars == <<hand, matt>>
vars == <<foVars, netVars, witVars, dataVars, primVars, q, acked, writes, faults,
          switchovers, pubVars, memVars>>

Init ==
    /\ role = [n \in Nodes |-> IF n = A THEN "Primary" ELSE "Standby"]
    /\ epoch = [n \in Nodes |-> 1]
    /\ alive = [n \in Nodes |-> TRUE]
    /\ lease = [n \in Nodes |-> n = A]
    /\ yielding = [n \in Nodes |-> FALSE]
    /\ lanUp = TRUE /\ serUp = TRUE /\ wanUp = [n \in Nodes |-> TRUE] /\ wAlive = TRUE
    /\ wEpoch = 1 /\ wPromoted = A /\ wAlone = FALSE
    /\ log = [n \in Nodes |-> <<>>]
    /\ dur = [n \in Nodes |-> 0]
    /\ commit = [n \in Nodes |-> 0]
    /\ base = [n \in Nodes |-> 0]
    /\ mode = [n \in Nodes |-> "sync"]
    /\ next = [n \in Nodes |-> 1]
    /\ match = [n \in Nodes |-> 0]
    /\ known = [n \in Nodes |-> "clear"]
    /\ q = [c \in Chans |-> <<>>]
    /\ acked = <<>>
    /\ writes = 0 /\ faults = 0 /\ switchovers = 0
    /\ pubs = 0 /\ localConf = {} /\ inflight = {}
    /\ hand = [n \in Nodes |-> {}]
    /\ matt = [n \in Nodes |-> [m \in Msgs |-> 0]]
    /\ dc = [m \in Msgs |-> 0]

\* ------------------------------------------------------------------ failover

PeerLan(n) == alive[n] /\ alive[Partner(n)] /\ lanUp
PeerSer(n) == alive[n] /\ alive[Partner(n)] /\ serUp
ReachW(n) == alive[n] /\ wanUp[n] /\ wAlive
SeesPartnerDown(n) == alive[n] /\ ~PeerLan(n) /\ ~PeerSer(n)
PartnerYields(n) == PeerLan(n) /\ role[Partner(n)] = "Down" /\ yielding[Partner(n)]
Running(n) == alive[n] /\ role[n] = "Primary" /\ lease[n]
LeaseGone(n) == ~alive[n] \/ ~lease[n]

CanRenew(n) ==
    /\ alive[n] /\ role[n] = "Primary"
    /\ \/ ReachW(n) /\ epoch[n] = wEpoch
       \/ /\ PeerLan(n) \/ PeerSer(n)
          /\ role[Partner(n)] = "Standby" /\ epoch[Partner(n)] <= epoch[n]

Renew(n) ==
    /\ ~lease[n] /\ CanRenew(n)
    /\ lease' = [lease EXCEPT ![n] = TRUE]
    /\ UNCHANGED <<role, epoch, alive, yielding, netVars, witVars, dataVars, primVars, q,
                   acked, writes, faults, switchovers, pubVars, memVars>>

\* A lease runs out only while its holder cannot renew.
Expire(n) ==
    /\ lease[n] /\ ~CanRenew(n)
    /\ lease' = [lease EXCEPT ![n] = FALSE]
    /\ UNCHANGED <<role, epoch, alive, yielding, netVars, witVars, dataVars, primVars, q,
                   acked, writes, faults, switchovers, pubVars, memVars>>

\* A node forgets its deliveries in memory (S44): a takeover or a crash.
ForgetStream(n) ==
    /\ hand' = [hand EXCEPT ![n] = {}]
    /\ matt' = [matt EXCEPT ![n] = [m \in Msgs |-> 0]]

\* A primary starts sending its partner what it has from the end of its log.
TakeOver(n) ==
    /\ next' = [next EXCEPT ![n] = Len(log[n]) + 1]
    /\ match' = [match EXCEPT ![n] = 0]
    /\ ForgetStream(n)

\* The witness grants, once the old primary's lease is gone, and (Outdated)
\* not to a node it has recorded out of date. The grant is the new primary's
\* first lease, and it commits alone until its partner catches up.
Promote(n) ==
    /\ alive[n] /\ role[n] = "Standby" /\ ReachW(n)
    /\ SeesPartnerDown(n) \/ PartnerYields(n)
    /\ epoch[n] + 1 > wEpoch /\ epoch[n] + 1 <= MaxEpoch
    /\ LeaseGone(Partner(n))
    /\ Outdated => ~(wAlone /\ wPromoted # n)
    /\ role' = [role EXCEPT ![n] = "Primary"]
    /\ epoch' = [epoch EXCEPT ![n] = @ + 1]
    /\ lease' = [lease EXCEPT ![n] = TRUE]
    /\ wEpoch' = epoch[n] + 1
    /\ wPromoted' = n
    /\ wAlone' = (Outdated /\ PromoteAlone)
    /\ known' = [known EXCEPT ![n] = IF Outdated /\ PromoteAlone THEN "set" ELSE "clear"]
    /\ mode' = [mode EXCEPT ![n] = IF Outdated /\ ~PromoteAlone THEN "sync" ELSE "alone"]
    /\ TakeOver(n)
    /\ UNCHANGED <<alive, yielding, netVars, dataVars, q, acked, writes, faults, switchovers, pubVars>>

StepDown(n, e) ==
    /\ role' = [role EXCEPT ![n] = "Down"]
    /\ epoch' = [epoch EXCEPT ![n] = e]
    /\ lease' = [lease EXCEPT ![n] = FALSE]
    /\ UNCHANGED <<alive, yielding, netVars, witVars, dataVars, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

FencedByPartner(n) ==
    /\ alive[n] /\ role[n] = "Primary" /\ (PeerLan(n) \/ PeerSer(n))
    /\ epoch[n] < epoch[Partner(n)]
    /\ StepDown(n, epoch[Partner(n)])

FencedByWitness(n) ==
    /\ alive[n] /\ role[n] = "Primary" /\ ReachW(n) /\ epoch[n] < wEpoch
    /\ StepDown(n, wEpoch)

Rejoin(n) ==
    /\ alive[n] /\ role[n] = "Down" /\ PeerLan(n)
    /\ role[Partner(n)] = "Primary" /\ epoch[Partner(n)] >= epoch[n]
    /\ role' = [role EXCEPT ![n] = "Standby"]
    /\ epoch' = [epoch EXCEPT ![n] = epoch[Partner(n)]]
    /\ yielding' = [yielding EXCEPT ![n] = FALSE]
    /\ UNCHANGED <<alive, lease, netVars, witVars, dataVars, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

\* The node the witness last promoted resumes when it cannot rejoin a
\* primary, once its partner's lease is gone. It commits alone if the
\* witness still records its partner out of date.
Resume(n) ==
    /\ alive[n] /\ role[n] = "Down" /\ ReachW(n) /\ wPromoted = n
    /\ ~(PeerLan(n) /\ role[Partner(n)] = "Primary")
    /\ LeaseGone(Partner(n))
    /\ role' = [role EXCEPT ![n] = "Primary"]
    /\ epoch' = [epoch EXCEPT ![n] = wEpoch]
    /\ lease' = [lease EXCEPT ![n] = TRUE]
    /\ yielding' = [yielding EXCEPT ![n] = FALSE]
    /\ mode' = [mode EXCEPT ![n] = IF wAlone /\ PromoteAlone THEN "alone" ELSE "sync"]
    /\ known' = [known EXCEPT ![n] = IF wAlone THEN "set" ELSE "clear"]
    /\ TakeOver(n)
    /\ UNCHANGED <<alive, netVars, wEpoch, wPromoted, wAlone, dataVars, q, acked, writes,
                   faults, switchovers, pubVars>>

\* A planned switchover: a running primary that hears its partner as a
\* standby at its epoch steps down and yields. Not a fault.
Switchover(n) ==
    /\ switchovers < MaxSwitchovers
    /\ Running(n) /\ PeerLan(n)
    /\ role[Partner(n)] = "Standby" /\ epoch[Partner(n)] = epoch[n]
    /\ role' = [role EXCEPT ![n] = "Down"]
    /\ lease' = [lease EXCEPT ![n] = FALSE]
    /\ yielding' = [yielding EXCEPT ![n] = TRUE]
    /\ switchovers' = switchovers + 1
    /\ UNCHANGED <<epoch, alive, netVars, witVars, dataVars, primVars, q, acked, writes,
                   faults, pubVars, memVars>>

\* ------------------------------------------------------------------ faults

DownNow == Cardinality({n \in Nodes : ~alive[n]}) + Cardinality({n \in Nodes : ~wanUp[n]})
           + (IF lanUp THEN 0 ELSE 1) + (IF serUp THEN 0 ELSE 1) + (IF wAlive THEN 0 ELSE 1)

Fault ==
    /\ DownNow < MaxDown
    /\ IF MaxFaults < 0 THEN UNCHANGED faults
       ELSE faults < MaxFaults /\ faults' = faults + 1

\* A crash loses what is not on disk; the commit index is kept with the data.
Crash(n) ==
    /\ Crashes /\ alive[n] /\ Fault
    /\ alive' = [alive EXCEPT ![n] = FALSE]
    /\ role' = [role EXCEPT ![n] = "Down"]
    /\ lease' = [lease EXCEPT ![n] = FALSE]
    /\ yielding' = [yielding EXCEPT ![n] = FALSE]
    /\ log' = [log EXCEPT ![n] = Prefix(@, dur[n])]
    /\ commit' = [commit EXCEPT ![n] = Min(@, dur[n])]
    /\ ForgetStream(n)
    /\ UNCHANGED <<epoch, netVars, witVars, dur, base, primVars, q, acked, writes,
                   switchovers, pubVars>>

Restart(n) ==
    /\ ~alive[n]
    /\ alive' = [alive EXCEPT ![n] = TRUE]
    /\ UNCHANGED <<role, epoch, lease, yielding, netVars, witVars, dataVars, primVars, q,
                   acked, writes, faults, switchovers, pubVars, memVars>>

Others == <<foVars, witVars, dataVars, primVars, acked, writes, switchovers, pubVars, memVars>>

LanFail == LanFaults /\ lanUp /\ Fault /\ lanUp' = FALSE /\ q' = [c \in Chans |-> <<>>]
           /\ UNCHANGED <<serUp, wanUp, wAlive, Others>>
LanHeal == ~lanUp /\ lanUp' = TRUE /\ UNCHANGED <<serUp, wanUp, wAlive, q, faults, Others>>
SerFail == SerialFaults /\ serUp /\ Fault /\ serUp' = FALSE
           /\ UNCHANGED <<lanUp, wanUp, wAlive, q, Others>>
SerHeal == ~serUp /\ serUp' = TRUE /\ UNCHANGED <<lanUp, wanUp, wAlive, q, faults, Others>>
WanFail(n) == WanFaults /\ wanUp[n] /\ Fault /\ wanUp' = [wanUp EXCEPT ![n] = FALSE]
              /\ UNCHANGED <<lanUp, serUp, wAlive, q, Others>>
WanHeal(n) == ~wanUp[n] /\ wanUp' = [wanUp EXCEPT ![n] = TRUE]
              /\ UNCHANGED <<lanUp, serUp, wAlive, q, faults, Others>>
\* The witness keeps its epoch, last promotion and record on disk.
WitnessCrash == WitnessCrashes /\ wAlive /\ Fault /\ wAlive' = FALSE
                /\ UNCHANGED <<lanUp, serUp, wanUp, q, Others>>
WitnessRestart == ~wAlive /\ wAlive' = TRUE
                  /\ UNCHANGED <<lanUp, serUp, wanUp, q, faults, Others>>

\* ------------------------------------------------------------------ writes

Leads(n) == alive[n] /\ role[n] = "Primary"

AppendOwn(n, v, k) ==
    /\ Len(log[n]) < MaxLog
    /\ log' = [log EXCEPT ![n] = Append(@, [e |-> epoch[n], v |-> v, k |-> k])]
    /\ dur' = IF DurableAck THEN [dur EXCEPT ![n] = Len(log[n]) + 1] ELSE dur
    /\ UNCHANGED <<commit, base>>

ClientWrite(n) ==
    /\ Leads(n) /\ writes < MaxWrites
    /\ AppendOwn(n, writes + 1, "w")
    /\ writes' = writes + 1
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, faults, switchovers, pubVars, memVars>>

\* A new primary's first entry, so that it can commit what it inherited.
NoOp(n) ==
    /\ Leads(n) /\ LastE(log[n]) # epoch[n]
    /\ AppendOwn(n, 0, "w")
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, writes, faults, switchovers, pubVars, memVars>>

\* Without DurableAck the disk catches up on its own time.
Persist(n) ==
    /\ alive[n] /\ dur[n] < Len(log[n])
    /\ dur' = [dur EXCEPT ![n] = Len(log[n])]
    /\ UNCHANGED <<foVars, netVars, witVars, log, commit, base, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

Commit(n) ==
    /\ Leads(n)
    /\ CommitWhileRunning => lease[n]
    /\ \E c \in (commit[n] + 1)..Len(log[n]) :
          /\ log[n][c].e = epoch[n]
          /\ DurableAck => dur[n] >= c
          /\ mode[n] = "sync" => match[n] >= c
          /\ commit' = [commit EXCEPT ![n] = c]
          \* A commit that neither extends nor repeats what clients were
          \* told replaces a committed write: NoLostWrite fails.
          /\ acked' = IF IsPrefix(Prefix(log[n], c), acked) THEN acked ELSE Prefix(log[n], c)
    /\ UNCHANGED <<foVars, netVars, witVars, log, dur, base, primVars, q, writes, faults,
                   switchovers, pubVars, memVars>>

\* No ack within its timeout: commit alone. With Outdated only through the
\* witness, at its epoch, which records the partner out of date; without, on
\* the primary's own judgement that its partner is gone.
GoAlone(n) ==
    /\ Leads(n) /\ mode[n] = "sync"
    /\ IF Outdated
       THEN /\ ReachW(n) /\ epoch[n] = wEpoch /\ wPromoted = n
            /\ wAlone' = TRUE
            /\ known' = [known EXCEPT ![n] = "set"]
       ELSE /\ ~PeerLan(n)
            /\ UNCHANGED <<wAlone, known, pubVars, memVars>>
    /\ mode' = [mode EXCEPT ![n] = "alone"]
    /\ UNCHANGED <<foVars, netVars, wEpoch, wPromoted, dataVars, next, match, q,
                   acked, writes, faults, switchovers, pubVars, memVars>>

\* The partner has acked the whole log: commit in sync again.
GoSync(n) ==
    /\ Leads(n) /\ mode[n] = "alone" /\ (EagerSync \/ match[n] = Len(log[n]))
    /\ mode' = [mode EXCEPT ![n] = "sync"]
    /\ UNCHANGED <<foVars, netVars, witVars, dataVars, next, match, q, acked,
                   writes, faults, switchovers, pubVars, memVars>>

\* Tell the witness the partner is in sync again: it may be promoted. The
\* primary goes by what it believes of the record, not the record itself.
ReportSyncedWhen(n) ==
    /\ Outdated /\ Leads(n) /\ ReachW(n)
    /\ known[n] # "clear" /\ wPromoted = n /\ wEpoch = epoch[n]
    /\ ReportOnlyInSync => mode[n] = "sync"
    /\ match[n] >= commit[n]

ReportSynced(n) ==
    /\ ReportSyncedWhen(n)
    /\ wAlone' = FALSE
    /\ known' = [known EXCEPT ![n] = "clear"]
    /\ UNCHANGED <<foVars, netVars, wEpoch, wPromoted, dataVars, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

\* GoAlone's record, its answer lost: the witness records the partner out of
\* date, and the primary, not hearing it, stays in sync mode.
GoAloneUnanswered(n) ==
    /\ LostAnswers /\ Outdated /\ Leads(n) /\ mode[n] = "sync"
    /\ ReachW(n) /\ epoch[n] = wEpoch /\ wPromoted = n
    /\ wAlone' = TRUE
    /\ known' = [known EXCEPT ![n] = IF UnsureRecord THEN "unsure" ELSE @]
    /\ UNCHANGED <<foVars, netVars, wEpoch, wPromoted, dataVars, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

\* ReportSynced, its answer lost: the witness clears the record, and the
\* primary, still counting it, reports again later.
ReportSyncedUnanswered(n) ==
    /\ LostAnswers /\ ReportSyncedWhen(n)
    /\ wAlone' = FALSE
    /\ UNCHANGED <<foVars, netVars, wEpoch, wPromoted, known, dataVars, primVars, q, acked,
                   writes, faults, switchovers, pubVars, memVars>>

Compact(n) ==
    /\ Compaction /\ alive[n] /\ base[n] < commit[n] /\ commit[n] <= dur[n]
    /\ base' = [base EXCEPT ![n] = commit[n]]
    /\ UNCHANGED <<foVars, netVars, witVars, log, dur, commit, primVars, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

\* ------------------------------------------------------------------ the stream (S44)

Range(sq) == {sq[i] : i \in DOMAIN sq}
Remove(sq, x) == SelectSeq(sq, LAMBDA y : y # x)

\* The stream's state after applying entries one by one, as the code's
\* apply does. Attempts are counted up to MaxDeliver + 1.
St0 == [live |-> <<>>, acked |-> {}, dead |-> {}, dropped |-> {}, refused |-> {},
        att |-> [m \in Msgs |-> 0]]

StepS(st, ent) ==
    CASE ent.k = "pub" /\ Len(st.live) < MaxStream ->
             [st EXCEPT !.live = Append(@, ent.v)]
      [] ent.k = "pub" /\ DiscardOld /\ st.live # <<>> ->
             [st EXCEPT !.live = Append(Tail(@), ent.v), !.dropped = @ \cup {Head(st.live)}]
      [] ent.k = "pub" ->
             [st EXCEPT !.refused = @ \cup {ent.v}]
      [] ent.k = "ack" /\ ent.v \in Range(st.live) ->
             [st EXCEPT !.live = Remove(@, ent.v), !.acked = @ \cup {ent.v}]
      [] ent.k = "dead" /\ ent.v \in Range(st.live) ->
             [st EXCEPT !.live = Remove(@, ent.v), !.dead = @ \cup {ent.v}]
      [] ent.k = "dlv" ->
             [st EXCEPT !.att[ent.v] = Min(@ + 1, MaxDeliver + 1)]
      [] OTHER -> st

RECURSIVE ApplyTo(_, _)
ApplyTo(lg, i) == IF i = 0 THEN St0 ELSE StepS(ApplyTo(lg, i - 1), lg[i])
State(lg) == ApplyTo(lg, Len(lg))

PubsOf(lg) == {lg[i].v : i \in {j \in 1..Len(lg) : lg[j].k = "pub"}}

\* What the consumer holds from n's epoch, and n's deliveries not yet handed.
HeldAt(n) == {x.m : x \in {y \in inflight : y.e = epoch[n]}}
Handing(n) == {h.m : h \in hand[n]}

\* Attempts so far: in the log, or in the primary's memory.
Att(n, m) == IF DurableDelivery THEN State(log[n]).att[m] ELSE matt[n][m]

\* Live messages n may deliver or dead-letter: from its committed prefix
\* (DeliverCommitted), not acknowledged or dead anywhere in its log, not
\* held by the consumer and not being handed.
Ready(n) ==
    LET src == State(IF DeliverCommitted THEN Prefix(log[n], commit[n]) ELSE log[n])
        all == State(log[n])
    IN {m \in Range(src.live) :
          /\ m \notin all.acked \cup all.dead \cup all.dropped
          /\ m \notin HeldAt(n) \cup Handing(n)}

MayDeliver(n) == Leads(n) /\ (DeliverWhileRunning => lease[n])

\* The consumer gets m from n.
Give(n, m) ==
    /\ inflight' = inflight \cup {[m |-> m, e |-> epoch[n]]}
    /\ dc' = [dc EXCEPT ![m] = Min(@ + 1, MaxDeliver + 1)]

Publish(n) ==
    /\ Streams /\ Leads(n) /\ pubs < MaxPubs
    /\ AppendOwn(n, pubs + 1, "pub")
    /\ pubs' = pubs + 1
    \* At "local", confirmed now: DurableAck has it on disk. At "pair", once
    \* committed (in acked).
    /\ \E local \in BOOLEAN :
          localConf' = IF local /\ DurableAck THEN localConf \cup {pubs + 1} ELSE localConf
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, writes, faults, switchovers,
                   inflight, dc, memVars>>

\* Deliver m: recorded first (DurableDelivery), or handed at once with the
\* attempt counted in memory.
DeliverMsg(n, m) ==
    /\ Streams /\ MayDeliver(n) /\ m \in Ready(n) /\ Att(n, m) < MaxDeliver
    /\ IF DurableDelivery
       THEN /\ AppendOwn(n, m, "dlv")
            /\ hand' = [hand EXCEPT ![n] = @ \cup {[m |-> m, i |-> Len(log[n]) + 1]}]
            /\ UNCHANGED <<inflight, dc, matt>>
       ELSE /\ Give(n, m)
            /\ matt' = [matt EXCEPT ![n][m] = @ + 1]
            /\ UNCHANGED <<dataVars, hand>>
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, writes, faults, switchovers,
                   pubs, localConf>>

\* A recorded delivery is handed over once its entry is committed.
HandOff(n, h) ==
    /\ Streams /\ DurableDelivery /\ MayDeliver(n) /\ h \in hand[n]
    /\ commit[n] >= h.i
    /\ log[n][h.i] = [e |-> epoch[n], v |-> h.m, k |-> "dlv"]
    /\ hand' = [hand EXCEPT ![n] = @ \ {h}]
    /\ Give(n, h.m)
    /\ UNCHANGED <<foVars, netVars, witVars, dataVars, primVars, q, acked, writes, faults,
                   switchovers, pubs, localConf, matt>>

\* The consumer acknowledges m to the primary of the epoch it came from.
ConsumerAck(n, x) ==
    /\ Streams /\ x \in inflight /\ Leads(n) /\ epoch[n] = x.e
    /\ AppendOwn(n, x.m, "ack")
    /\ inflight' = inflight \ {x}
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, writes, faults, switchovers,
                   pubs, localConf, dc, memVars>>

\* The consumer drops m: its deadline passed, or the consumer crashed. The
\* message is delivered again.
ConsumerDrop(x) ==
    /\ Streams /\ x \in inflight
    /\ inflight' = inflight \ {x}
    /\ UNCHANGED <<foVars, netVars, witVars, dataVars, primVars, q, acked, writes, faults,
                   switchovers, pubs, localConf, dc, memVars>>

\* After MaxDeliver attempts, to the dead-letter stream.
DeadLetter(n, m) ==
    /\ Streams /\ MayDeliver(n) /\ m \in Ready(n) /\ Att(n, m) >= MaxDeliver
    /\ AppendOwn(n, m, "dead")
    /\ UNCHANGED <<foVars, netVars, witVars, primVars, q, acked, writes, faults, switchovers,
                   pubVars, memVars>>

StreamNode(n) ==
    \/ Publish(n)
    \/ \E m \in Msgs : DeliverMsg(n, m) \/ DeadLetter(n, m)
    \/ \E h \in hand[n] : HandOff(n, h)
    \/ \E x \in inflight : ConsumerAck(n, x)

\* ------------------------------------------------------------------ messages

Push(qq, c, m) == IF ~lanUp \/ Len(qq[c]) >= QueueLen THEN qq
                  ELSE [qq EXCEPT ![c] = Append(@, m)]

\* The next entry, the snapshot if that entry is compacted, or, once the
\* partner has been sent everything, the commit index alone (a heartbeat
\* on the data stream).
Send(n) ==
    LET p == Partner(n)
        c == <<n, p>>
        i == next[n]
        app == [k |-> "app", e |-> epoch[n], prev |-> i - 1, prevE |-> EntE(log[n], i - 1),
                ent |-> IF i <= Len(log[n]) THEN log[n][i] ELSE NoEntry, commit |-> commit[n]]
        snap == [k |-> "snap", e |-> epoch[n], idx |-> base[n], ents |-> Prefix(log[n], base[n])]
    IN /\ Leads(n) /\ lanUp /\ Len(q[c]) < QueueLen
       /\ \/ /\ i <= base[n]
             /\ q' = Push(q, c, snap)
             /\ next' = [next EXCEPT ![n] = base[n] + 1]
          \/ /\ base[n] < i /\ i <= Len(log[n])
             /\ q' = Push(q, c, app)
             /\ next' = [next EXCEPT ![n] = i + 1]
          \/ /\ i > Len(log[n]) /\ commit[n] > 0
             /\ q' = Push(q, c, app)
             /\ UNCHANGED next
       /\ UNCHANGED <<foVars, netVars, witVars, dataVars, mode, match, acked, writes, faults,
                      switchovers, pubVars, memVars>>

\* No ack within its timeout: send again from an index not yet acked, the
\* first or a later one (a new primary with nothing acked resends from its
\* no-op, not from 1; a nack moves it back further). Without it, an Append
\* or snapshot lost with the LAN is never resent.
Retransmit(n) ==
    /\ Leads(n) /\ next[n] > match[n] + 1
    /\ \E i \in match[n] + 1 .. next[n] - 1 : next' = [next EXCEPT ![n] = i]
    /\ UNCHANGED <<foVars, netVars, witVars, dataVars, mode, match, q, acked, writes,
                   faults, switchovers, pubVars, memVars>>

Reply(qq, p, m) == Push(qq, <<p, Partner(p)>>, m)

RecvApp(p, m, qq) ==
    LET ok == m.prev <= Len(log[p]) /\ EntE(log[p], m.prev) = m.prevE
        hasEnt == m.ent # NoEntry
        have == hasEnt /\ Len(log[p]) > m.prev /\ log[p][m.prev + 1] = m.ent
        newLog == IF ~hasEnt \/ have THEN log[p] ELSE Append(Prefix(log[p], m.prev), m.ent)
        last == IF hasEnt THEN m.prev + 1 ELSE m.prev
    IN \/ /\ ~ok
          /\ q' = Reply(qq, p, [k |-> "nack", e |-> epoch[p], hint |-> commit[p]])
          /\ UNCHANGED dataVars
       \/ /\ ok
          /\ log' = [log EXCEPT ![p] = newLog]
          /\ dur' = [dur EXCEPT ![p] = IF DurableAck THEN Len(newLog)
                                       ELSE IF newLog = log[p] THEN @ ELSE Min(@, m.prev)]
          /\ commit' = [commit EXCEPT ![p] = Max(@, Min(m.commit, last))]
          /\ q' = Reply(qq, p, [k |-> "ack", e |-> epoch[p], match |-> last])
          /\ UNCHANGED base

\* A snapshot replaces the standby's log, unless the standby already holds
\* its last entry (same index and epoch): then the entries after it may be
\* ones the standby has acked, and it keeps them (KeepSuffix).
RecvSnap(p, m, qq) ==
    LET holds == Len(log[p]) >= m.idx /\ EntE(log[p], m.idx) = EntE(m.ents, m.idx)
    IN /\ \/ /\ KeepSuffix /\ holds
             /\ commit' = [commit EXCEPT ![p] = Max(@, m.idx)]
             /\ UNCHANGED <<log, dur, base>>
          \/ /\ ~(KeepSuffix /\ holds) /\ m.idx > commit[p]
             /\ log' = [log EXCEPT ![p] = m.ents]
             /\ dur' = [dur EXCEPT ![p] = m.idx]
             /\ commit' = [commit EXCEPT ![p] = m.idx]
             /\ base' = [base EXCEPT ![p] = m.idx]
          \/ /\ ~(KeepSuffix /\ holds) /\ m.idx <= commit[p]
             /\ UNCHANGED dataVars
    /\ q' = Reply(qq, p, [k |-> "ack", e |-> epoch[p], match |-> m.idx])

RecvReply(n, m) ==
    \/ /\ m.k = "ack"
       /\ match' = [match EXCEPT ![n] = Max(@, m.match)]
       /\ next' = [next EXCEPT ![n] = Max(@, m.match + 1)]
    \/ /\ m.k = "nack"
       /\ next' = [next EXCEPT ![n] = Min(m.hint + 1, Len(log[n]) + 1)]
       /\ UNCHANGED match

\* Deliver the frame at the head of a direction. A standby takes Appends
\* and snapshots at its own epoch only; a primary takes replies at its own.
Deliver(c) ==
    LET to == c[2]
        m == Head(q[c])
        qq == [q EXCEPT ![c] = Tail(@)]
    IN /\ lanUp /\ q[c] # <<>>
       /\ \/ /\ alive[to] /\ role[to] = "Standby" /\ m.e = epoch[to] /\ m.k = "app"
             /\ RecvApp(to, m, qq)
             /\ UNCHANGED primVars
          \/ /\ alive[to] /\ role[to] = "Standby" /\ m.e = epoch[to] /\ m.k = "snap"
             /\ RecvSnap(to, m, qq)
             /\ UNCHANGED primVars
          \/ /\ alive[to] /\ role[to] = "Primary" /\ m.e = epoch[to]
             /\ m.k \in {"ack", "nack"}
             /\ q' = qq
             /\ RecvReply(to, m)
             /\ UNCHANGED <<dataVars, mode>>
          \/ /\ ~(alive[to] /\ role[to] = "Standby" /\ m.e = epoch[to] /\ m.k \in {"app", "snap"})
             /\ ~(alive[to] /\ role[to] = "Primary" /\ m.e = epoch[to] /\ m.k \in {"ack", "nack"})
             /\ q' = qq
             /\ UNCHANGED <<dataVars, primVars>>
       /\ UNCHANGED <<foVars, netVars, witVars, acked, writes, faults, switchovers, pubVars, memVars>>

\* ------------------------------------------------------------------ spec

Node(n) ==
    \/ Renew(n) \/ Expire(n) \/ Promote(n) \/ FencedByPartner(n) \/ FencedByWitness(n)
    \/ Rejoin(n) \/ Resume(n)
    \/ ClientWrite(n) \/ NoOp(n) \/ Persist(n) \/ Commit(n) \/ GoAlone(n) \/ GoSync(n)
    \/ ReportSynced(n) \/ Compact(n) \/ Send(n) \/ Retransmit(n)
    \/ GoAloneUnanswered(n) \/ ReportSyncedUnanswered(n)
    \/ StreamNode(n)

Env ==
    \/ \E n \in Nodes : Switchover(n) \/ Crash(n) \/ Restart(n) \/ WanFail(n) \/ WanHeal(n)
    \/ LanFail \/ LanHeal \/ SerFail \/ SerHeal \/ WitnessCrash \/ WitnessRestart
    \/ \E x \in inflight : ConsumerDrop(x)

Next == (\E n \in Nodes : Node(n)) \/ (\E c \in Chans : Deliver(c)) \/ Env

Spec == Init /\ [][Next]_vars

\* ------------------------------------------------------------------ properties

AtMostOneRunning == ~(Running(A) /\ Running(B))

\* Every node's committed entries are a prefix of what clients were told:
\* no two nodes commit different entries at one index.
CommittedAgree == \A n \in Nodes : IsPrefix(Prefix(log[n], commit[n]), acked)

\* A primary that runs at the witness's epoch holds every committed write.
LeaderComplete ==
    \A n \in Nodes : Running(n) /\ epoch[n] = wEpoch => IsPrefix(acked, log[n])

CanRead(n) ==
    /\ alive[n] /\ role[n] = "Primary"
    /\ LeaseReads => lease[n]
    /\ ReadBarrier => commit[n] > 0 /\ log[n][commit[n]].e = epoch[n]

\* A linearizable read returns exactly what has been committed.
ReadLinearizable == \A n \in Nodes : CanRead(n) => Prefix(log[n], commit[n]) = acked

\* What clients were told only grows.
NoLostWrite == [][IsPrefix(acked, acked')]_vars

\* A live node never drops a committed entry.
CommittedStable ==
    [][\A n \in Nodes : alive[n] /\ alive'[n] => IsPrefix(Prefix(log[n], commit[n]), log'[n])]_vars

\* A primary at the witness's epoch never takes the record for clear while
\* the witness holds it: such a primary never reports, and the witness then
\* refuses its partner, planned switchover or failover, for as long as it
\* leads.
RecordKnown ==
    \A n \in Nodes : Leads(n) /\ wPromoted = n /\ wEpoch = epoch[n] /\ wAlone
                     => known[n] # "clear"

TypeOK ==
    /\ known \in [Nodes -> {"clear", "set", "unsure"}]
    /\ \A n \in Nodes : base[n] <= commit[n] /\ commit[n] <= Len(log[n]) /\ dur[n] <= Len(log[n])
    /\ \A n \in Nodes : Leads(n) => next[n] >= 1 /\ next[n] <= Len(log[n]) + 1

\* ------------------------------------------------------------------ vacuity
\* Each must be violated by its config, to show the model reaches what the
\* properties are about.

\* A write is committed after a failover (by a node at epoch 2 or later).
NoWriteAfterFailover == ~\E i \in 1..Len(acked) : acked[i].v > 0 /\ acked[i].e >= 2
\* A primary commits alone.
NoAloneCommit == [][~\E n \in Nodes : mode[n] = "alone" /\ commit'[n] > commit[n]
                                      /\ role[n] = "Primary"]_vars
\* A standby catches up from a snapshot.
NoSnapshotCatchUp == [][~\E n \in Nodes : role[n] = "Standby" /\ base'[n] > base[n]
                                          /\ commit'[n] > commit[n]]_vars
\* A standby drops an uncommitted suffix it had from an earlier epoch.
NoTruncate == [][~\E n \in Nodes : role[n] = "Standby" /\ alive[n] /\ alive'[n]
                                   /\ ~IsPrefix(log[n], log'[n])]_vars
\* The witness refuses an out-of-date standby that would otherwise be promoted.
NoRefusal == ~\E n \in Nodes :
    /\ alive[n] /\ role[n] = "Standby" /\ ReachW(n) /\ SeesPartnerDown(n)
    /\ epoch[n] + 1 > wEpoch /\ epoch[n] + 1 <= MaxEpoch /\ LeaseGone(Partner(n))
    /\ wAlone /\ wPromoted # n
\* A primary tells the witness its partner is in sync again.
NoReport == [][~(wAlone /\ ~wAlone')]_vars
\* A read is served after a failover.
NoReadAfterFailover == ~\E n \in Nodes : CanRead(n) /\ epoch[n] >= 2 /\ acked # <<>>
\* A planned switchover hands over: the old standby commits at a new epoch.
NoHandover == ~(switchovers > 0 /\ \E i \in 1..Len(acked) : acked[i].e >= 2)


\* ------------------------------------------------------------------ the stream's properties (S44)

Committed == State(acked)

\* A publish committed and not refused at apply is live, acknowledged,
\* dead or dropped in the log of a running primary at the witness's epoch
\* (its whole log: a new primary's commit index catches up only once its
\* no-op commits, LeaderComplete): never just gone.
NoLostPublish ==
    \A n \in Nodes : Running(n) /\ epoch[n] = wEpoch =>
        LET st == State(log[n])
        IN \A m \in PubsOf(acked) \ Committed.refused :
              m \in Range(st.live) \cup st.acked \cup st.dead \cup st.dropped

\* Only a committed message is handed to the consumer.
NoPhantom == [][\A m \in Msgs : dc'[m] > dc[m] => m \in PubsOf(acked')]_vars

\* A message whose ack is committed is never handed over again.
AckedStaysAcked == [][\A m \in Committed.acked : dc'[m] = dc[m]]_vars

\* No message is handed over more than MaxDeliver times, failovers included.
MaxDeliverHeld == \A m \in Msgs : dc[m] <= MaxDeliver

StreamTypeOK ==
    /\ pubs \in 0..MaxPubs /\ localConf \subseteq Msgs
    /\ \A x \in inflight : x.m \in Msgs /\ x.e \in 1..MaxEpoch

\* Under fairness (LiveSpec): every committed message, not refused, is in
\* the end acknowledged, dead or dropped.
Settled(m) == m \in Committed.acked \cup Committed.dead \cup Committed.dropped \cup Committed.refused
EveryPublishSettled == \A m \in Msgs : (m \in PubsOf(acked)) ~> Settled(m)

\* The primary's steps and the frames between the nodes, weakly fair; the
\* consumer acknowledges fairly. Faults and drops are not forced.
LiveSpec ==
    /\ Spec
    /\ \A n \in Nodes : WF_vars(Commit(n)) /\ WF_vars(Send(n)) /\ WF_vars(Renew(n))
                        /\ WF_vars(NoOp(n)) /\ WF_vars(Retransmit(n))
                        /\ WF_vars(\E m \in Msgs : DeliverMsg(n, m) \/ DeadLetter(n, m))
                        /\ WF_vars(\E h \in hand[n] : HandOff(n, h))
                        /\ WF_vars(\E x \in inflight : ConsumerAck(n, x))
    /\ \A c \in Chans : WF_vars(Deliver(c))

\* LiveSpec without fairness for hand-offs: a recorded delivery may never
\* be handed over, so EveryPublishSettled must fail (Str_Vac_LiveUnfair).
LiveSpecNoHandOff ==
    /\ Spec
    /\ \A n \in Nodes : WF_vars(Commit(n)) /\ WF_vars(Send(n)) /\ WF_vars(Renew(n))
                        /\ WF_vars(NoOp(n)) /\ WF_vars(Retransmit(n))
                        /\ WF_vars(\E m \in Msgs : DeliverMsg(n, m) \/ DeadLetter(n, m))
                        /\ WF_vars(\E x \in inflight : ConsumerAck(n, x))
    /\ \A c \in Chans : WF_vars(Deliver(c))

\* Vacuity (S44): each must be violated by its config.
\* A message confirmed at "local" is missing from a primary that runs.
NoLocalLoss == ~\E m \in localConf, n \in Nodes : Running(n) /\ m \notin PubsOf(log[n])
\* A message is handed over again in a later epoch than its first.
NoRedeliveryAfterFailover == ~\E x \in inflight : x.e >= 2 /\ dc[x.m] >= 2
\* A message reaches the dead-letter stream (committed).
NoDeadLetter == Committed.dead = {}
\* A publish commits.
NoPublishCommitted == PubsOf(acked) = {}
\* A message is handed to the consumer.
NoDelivery == \A m \in Msgs : dc[m] = 0
\* A consumer's ack commits.
NoAckCommitted == Committed.acked = {}
\* The limit drops the oldest message (DiscardOld) or refuses a publish.
NoDiscard == Committed.dropped = {}
NoRefusedPublish == Committed.refused = {}

=============================================================================
