# TLA+ verification of failover

2026-10-08 · Covers `paddock_host::failover` and the rules in [spikes/s16](../../spikes/s16/README.md)

Failover of a singleton app between an HA pair (two nodes that run apps) with a witness (a third node on another site, such as a disaster-recovery node) and a serial line between the pair. The property checked throughout: the singleton never runs on both nodes at once.

The method: layered specifications, each giving up one simplification of the one before; configurations per fault class; every counterexample turned into a fix in both the specification and the code; and tables mapping each assumption of the model to a requirement on the code.

## Specifications

| File | Layer | What it adds |
| --- | --- | --- |
| `FailoverL1.tla` | 1 | Roles, epochs, the witness, the lease. Atomic steps; channels up or down as a whole; the lease abstracted as "it runs out only while its holder cannot renew". Spike S16's model, unchanged. |
| `FailoverL2.tla` | 2 | The code with time: ticks; a FIFO queue per link direction that can be up, held or lost; heartbeats carrying status and an echo, read as they arrive and going stale; the witness answering each request at once with no pending state; the cancel and stand-down rules; crashes, witness crashes, lost replies; epochs not kept across restarts. |
| `DrFailover.tla` | 2, with a DR node | `FailoverL2.tla` with the witness as disaster-recovery node: the site cut and the loss of both pair nodes, fencing, activation, and the site lease as a switch. Spike S38's model, moved here with ROADMAP DR4 ("Disaster recovery", below). |
| `DrReplication.tla` | S20's, with a DR node | Spike S20's `PairReplication.tla` with a replica at the DR node: shipping committed entries, activation from the copy, writes there, and failback (reseed and hand-back). Also S38's. |

Layer 2 keeps every time as an age or a countdown, capped where larger values change nothing, so its state space is finite. It runs in rounds: each tick has phases (faults, delivery of every frame due in a fixed link order, one node's turn and then the other's, either node first), and in its turn a node may beat, step, both in either order, or neither. A frame sent in one round arrives in the next unless its link holds or loses it. The rounds keep the interleavings that change the outcome (which node acts first, beat before or after step, skipped beats) and drop those that only reorder independent deliveries within a tick; the Rust simulation (`crates/paddock-host/tests/simulation/failover.rs`) runs on real interleavings and covers what rounds drop.

Layer 2 has six design switches, so that each fix or change can be checked on its own:

| Switch | `FALSE` (the code before the fix) | `TRUE` (the code now) |
| --- | --- | --- |
| `EchoLease` | the primary renews from the arrival time of a confirming beat | it renews from when it set the stamp the standby echoes |
| `ConfirmOnSend` | the standby refreshes its "last confirmed" time on each step that hears its partner | the time is when its beats stop confirming, recorded before any request leaves |
| `PersistEpoch` | a restarted node comes back at epoch 0 | it keeps its epoch |
| `ForgetRenewals` | the witness's renewal record survives its crashes | a restarted witness counts the node it promoted as renewed at the restart, and has no record of the other |
| `FastHandover` | a yielding primary only steps down, and the witness waits its lease out | it also sends `release`, and the witness grants its partner at once (L1, R14) |
| `ReleaseClears` | a grant leaves the witness's record of a release | every grant clears it (only `FALSE` to show it must) |

## Results

Run from 2026-10-08 to 2026-10-10: TLC 2026.02.28, OpenJDK 21, 16 cores, 62 GB. `Lease = 3`, `Margin = 1`, `Timeout = 2`, `Delay = 1` ticks, `MaxEpoch = 3`, one frame per link direction.

Since 2026-10-15 layer 2 runs with `Lease = 4`. With `Lease = 3` and reply ages (from 2026-10-11), no lease in the model was ever positive, so the layer 2 runs from 2026-10-11 to 2026-10-13 below, V2 included, checked no state with two leased runners (bug 5). The vacuity checks (below) now show that each configuration class reaches what its properties are about.

### Layer 1

| Config | Faults | Distinct states | Result |
| --- | --- | --- | --- |
| `L1_Safe` | all; serial fails only with a node | 2,728 | pass |
| `L1_Adversarial` | all, serial independent | 6,096 | pass |
| `L1_NoLease` | as Adversarial, no lease | 841 (stopped) | `AtMostOneRunning` violated |
| `L1_NoLeaseSafe` | as Safe, no lease | 2,456 | pass |
| `L1_Crashes` | crashes, nothing heals (liveness) | 12 | pass, `Available` holds |
| `L1_Links` | link and witness faults, nothing heals (liveness) | 95 | pass, `Available` holds |

### Layer 2

Exhaustive runs (breadth first, every reachable state), from 2026-10-08 to 2026-10-10, with every switch as in the code now except where noted. A fault is a crash, a witness crash, or a link lost or held; restarts and heals are free, so one fault is a whole failure and recovery.

| Config | Faults | Distinct states | Depth | Time | Result |
| --- | --- | --- | --- | --- | --- |
| `L2_Crashes_Fixed1` | one crash, witness crash or lost link | 149,712,184 | 310 | 17 min 30 s (12 workers) | pass |
| `L2_Crashes_Fixed` | up to two of the same | 8,367,682,206 | 364 | 19 h 40 min | pass, before the last two switches (see below) |
| `L2_Links_Fixed_loss2` | up to two links lost, nothing held; includes LAN and serial both cut | 4,675,991,758 | 362 | 9 h 54 min (8 workers) | pass (see below) |
| `L2_Links_Fixed_holds1` | one link held or lost | 908,291,071 | 349 | 2 h 18 min (8 workers) | pass |

`PersistEpoch` and `ForgetRenewals` act only when a node or the witness restarts, so the Links configurations, which have neither, are the same with either setting. The crash configurations were run again with both on (2026-10-10), except the two-fault `L2_Crashes_Fixed`: its exhaustive result above is with both off (epochs lost on restart, the renewal record kept), and with both on it has passed random simulation only.

`L2_Links_Fixed` (up to three faults, holds allowed) is too large to finish: with two faults it had 335 million states at depth 53 and a growing queue when stopped. Holds are what make it large, so it is split into the two configurations above.

Rerun under the V1 rule on 2026-10-10 for two fixes: the witness writes before it applies (the model's witness was already atomic), and `StandbyHears` cancels a request past its retry time, 16 workers:

| Config | Distinct states | Depth | Time | Fingerprint collision chance | Result |
| --- | --- | --- | --- | --- | --- |
| `L2_Crashes_Fixed1` | 154,973,387 | 310 | 15 min 44 s | 0.038 | pass |
| `L2_Links_Fixed_holds1` | 1,009,038,779 | 349 | 1 h 55 min | 0.023 | pass |

Both grew (from 149.7 and 908.3 million): a standby can now cancel with an answer still due, which reaches states it could not before. Random simulation of the two-fault configurations, 30 minutes each (traces up to 400 steps, `-deadlock`, since a trace that reaches `MaxEpoch` has no successor within `EpochBound`): `L2_Crashes_Fixed` 2,496,460 traces, `L2_Links_Fixed` 2,276,484 traces, both pass.

Rerun under the V1 rule on 2026-10-11 for operator confirmation (modelled as `OperatorConfirms`) and replies that carry their request's age, 16 workers, with `scripts/check.sh` running alongside for part of it:

| Config | Distinct states | Depth | Time | Fingerprint collision chance | Result |
| --- | --- | --- | --- | --- | --- |
| `L2_Crashes_Fixed1` | 147,491,679 | 310 | 16 min 20 s | 0.00064 | pass |
| `L2_Links_Fixed_holds1` | 966,098,919 | 349 | 1 h 59 min | 0.027 | pass |

A confirmation needs two faults (the partner, and the witness or its link), so the one-fault runs cover the reply ages only; the two-fault random simulations cover the confirmation: 30 minutes each (traces up to 400 steps, `-deadlock`), `L2_Crashes_Fixed` 2,218,151 traces and `L2_Links_Fixed` 2,169,170 traces, both pass. `L2_Crashes_Fixed1` has fewer states than before (147.5 against 155.0 million): a lease that runs from its request, not its reply, is shorter, and ends sooner.

V2, the two-fault exhaustive runs after stage 3 (ROADMAP), 2026-10-11 to 2026-10-13, 16 workers on an idle machine, every switch as in the code (`PersistEpoch`, `ForgetRenewals`, `OperatorConfirms`, reply ages), each with a fingerprint polynomial no earlier run used:

| Config | Faults | Distinct states | Depth | Time | `-fp` | Fingerprint collision chance | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `L2_NoSerial` | the serial line lost from the start, then up to two crashes, witness crashes or lost LAN or WAN links | 648,649,768 | 311 | 1 h 09 min | 95 | 0.018 | pass |
| `L2_Links_Fixed_loss2` | up to two links lost, nothing held | 5,551,730,526 | 362 | 11 h 58 min | 88 | 1.0 | pass |
| `L2_Crashes_Fixed` | up to two crashes, witness crashes or lost links | 7,887,243,231 | 334 | 18 h 07 min | 77 | 1.0 | pass |

`L2_Crashes_Fixed` is now exhaustive with `PersistEpoch` and `ForgetRenewals` on, as the code runs; its first run (above) had both off. `L2_NoSerial` is the deployment as built, which has no serial path yet (`SerialLost`: the line is lost at the start, never heals, and its loss is not one of the two faults).

TLC stores each state as a 64-bit fingerprint, and two states with the same fingerprint count as one. For `L2_Crashes_Fixed1` it puts the chance of such a collision at 0.006, for `L2_Links_Fixed_holds1` at 0.08; for `L2_Links_Fixed_loss2` (4.7 billion states) and `L2_Crashes_Fixed` (8.4 billion), at about 1, so in each run a state or two (and any reached only through them) were most likely not checked. The V2 runs of both are at about 1 too, with other fingerprint polynomials (88 and 77, against 62 and 106), so the states each run missed are most likely not the same ones. The model changed between the runs (reply ages, the operator's confirmation), so the two do not cover each other exactly; the random simulations below cover the same configurations independently.

Random simulation (TLC `-simulate`, traces up to 400 steps):

| Config | Traces | Result |
| --- | --- | --- |
| `L2_Code` | 11 | `AtMostOneRunning` violated (bug 1) |
| `L2_Crashes_Code` | 10 | `AtMostOneRunning` violated |
| `L2_Links_Code` | 8 | `AtMostOneRunning` violated |
| `L2_Fixed` | 243,045 | pass |
| `L2_Crashes_Fixed` | 270,012 | pass |
| `L2_Links_Fixed` | 19,947 | pass |

### Planned switchover and leases (2026-10-15)

Run for the planned switchover under the V1 rule, after the model gained the switchover (`Switchover`, `MaxSwitchovers`) and `Lease = 4` (bug 5). The guarantee checked exhaustively is any single failure, plus one planned switchover (decided 2026-10-15); two faults at once are checked by random simulation. `L2_NoSerial1` and `L2_Switchover_NoSerial1` are the deployment as built, which has no serial line yet. TLC 2026.02.28, OpenJDK 21, on the 16-core machine, with up to four runs sharing it.

Vacuity checks, which must fail:

| Config | Invariant | Distinct states | Result |
| --- | --- | --- | --- |
| `L2_Vacuity` | `NoLeasedRunner` | 17,366 (stopped) | violated, as it must be: a node runs the singleton on a lease |
| `L2_Switchover_Reach` | `NoHandover` | 1,159,636 (stopped) | violated, as it must be: a switchover hands the singleton to the other node |

Exhaustive, every switch as in the code, `MaxEpoch = 3`:

| Config | Faults | Switchover | Distinct states | Depth | Time | Result |
| --- | --- | --- | --- | --- | --- | --- |
| `L2_Crashes_Fixed1` | one crash, witness crash or lost link | no | 288,754,513 | 340 | 41 min (8 workers) | pass |
| `L2_NoSerial1` | no serial line; one crash, witness crash or lost LAN or WAN link | no | 79,161,423 | 326 | 14 min (4 workers) | pass |
| `L2_Switchover_NoSerial1` | as `L2_NoSerial1` | one | 278,886,234 | 351 | 60 min (4 workers) | pass |
| `L2_Switchover_Crashes1` | as `L2_Crashes_Fixed1` | one | 1,815,857,781 | 422 | 5 h 18 min (8 workers) | pass |
| `L2_Links_Fixed_holds1` | one LAN, serial or WAN fault, held or lost | no | 2,201,184,909 | 384 | 5 h 35 min (8 workers) | pass |

`L2_Crashes_Fixed1` has nearly twice the states it had with `Lease = 3` (288.8 against 147.5 million): the difference is the states in which a node runs on a lease.

Random simulation, 30 minutes each (traces up to 400 steps, `-deadlock`, 4 workers), no violation:

| Config | Faults | Traces |
| --- | --- | --- |
| `L2_Switchover_Crashes` | up to two crashes, witness crashes or lost links, and one switchover | 583,583 |
| `L2_Switchover_Links` | up to three LAN, serial or WAN faults, held or lost, and one switchover | 532,785 |

### Two faults by simulation (V3, 2026-10-16)

V2's exhaustive two-fault runs had `Lease = 3`, at which no lease was positive (bug 5), so the two-fault configurations were run again at `Lease = 4`, by random simulation only (ROADMAP V3; the guarantee is any single failure plus a planned switchover, checked exhaustively above). 30 minutes each, traces up to 400 steps, `-deadlock`, 4 workers, three at once on an idle machine (Threadripper 1950X); logs in `~/tla-runs/v3-2026-10-16`.

| Config | `OperatorConfirms` | States checked | Traces | Result |
| --- | --- | --- | --- | --- |
| `L2_NoSerial` | yes | 55,168,157 | 101,723 | `AtMostOneRunning` violated after 4 min (finding 6) |
| `L2_Crashes_Fixed` | yes | 125,841,300 | 224,669 | `AtMostOneRunning` violated after 11 min (finding 6) |
| `L2_Links_Fixed` | yes | 326,984,820 | 536,362 | pass |
| `L2_NoSerial` | no | 398,701,065 | 735,149 | pass |
| `L2_Crashes_Fixed` | no | 332,238,377 | 593,154 | pass |

The two configurations that failed were run again without operator confirmations, so that the known path could not hide another. Both passed, and the switchover configurations' simulations (2026-10-15, above) already ran at `Lease = 4`. Exhaustive two-fault runs at `Lease = 4` (days each) have not been run.

### Releasing the lease in a switchover (L1, 2026-10-20)

With `FastHandover = TRUE` and `ReleaseClears = TRUE`, as in the code since L1; every other switch as in the code, `Lease = 4`, `Margin = 1`, `MaxEpoch = 3`. The variable `sinceSwitch` (ticks since the switchover) serves `NoFastHandover`: the other node runs the singleton within `Hold` ticks of a switchover. Threadripper 1950X; logs in `~/tla-runs/l1-2026-10-20`.

| Config | Faults | Invariant | Distinct states | Depth | Time | Result |
| --- | --- | --- | --- | --- | --- | --- |
| `L2_Switchover_Slow` | none; `FastHandover = FALSE` | `NoFastHandover` | 6,476,861 | | 1 min (4 workers) | holds: before L1 no handover came within `Hold` |
| `L2_Switchover_Fast_Reach` | none | `NoFastHandover` | 407,950 (stopped) | | 9 s | violated, as it must be: B runs 3 ticks after the switchover (`Hold` = 5) |
| `L2_Switchover_Fast_NoClear` | as `L2_Switchover_Crashes`; `ReleaseClears = FALSE` | `AtMostOneRunning` | simulation | | 3 s | violated, as it must be: a release kept past B's grant lets A be granted at once while B runs |
| `L2_Switchover_Fast_NoSerial1` | as `L2_NoSerial1` | `AtMostOneRunning`, `AtMostOnePrimaryPerEpoch` | 321,465,461 | 355 | 55 min (4 workers) | pass |
| `L2_Switchover_Fast_Crashes1` | as `L2_Crashes_Fixed1` | `AtMostOneRunning`, `AtMostOnePrimaryPerEpoch` | 2,092,443,367 | 425 | 4 h 8 min (8 workers, beside the others) | pass |

Random simulation, 30 minutes each (traces up to 400 steps, `-deadlock`, 2 workers each, beside the exhaustive run), no violation:

| Config | Faults | States checked | Traces |
| --- | --- | --- | --- |
| `L2_Switchover_Fast_Crashes` | up to two crashes, witness crashes or lost links, and one switchover | 159,086,820 | 284,803 |
| `L2_Switchover_Fast_Links` | up to three LAN, serial or WAN faults, held or lost, and one switchover | 162,070,734 | 266,524 |

The model's links deliver in order (A4), which is what lets the witness take a release without a number: a release reaches it behind the sender's renewals and ahead of any later request of the sender's, and a grant, a resume included, clears it. The transport keeps frames between two nodes in order on their one connection, and a connection replaced loses its frames rather than reordering them. `L2_Switchover_Fast_Links_holds1` (one held or lost link, exhaustive) was not run.

## Bugs found

### 1. A standby's confirmation time could precede its last confirming beat (L2)

**Problem.** The standby recorded "last confirmed the primary's lease" on its step, while its heartbeats went out on their own schedule. A confirming beat could leave after the last step that recorded the time. When the standby then asked to be promoted, it reported a confirmation older than its last confirming beat, and the witness granted the promotion while the primary still held a lease renewed from that beat.

**Counterexample** (`L2_Code`, TLC simulation, found in under 50 random traces): B rejoins as standby at t=7 and records its confirmation at 7. Its beats at t=8 to t=11 still confirm A's lease, and A renews from each as it arrives (lease to t=14). A skips beats (a slow node), so B hears it on no path at t=11 and asks. The witness computes that A's lease ran out at t=12 and grants; from t=12 both run.

**Fix.** The confirmation time is the moment the standby's beats stop confirming (`ConfirmOnSend`), set before the request leaves (`Ctx::ask` in `failover/node.rs`). The first version of the fix set it only when the new payload was published, after the request had left; the Rust simulation caught that (9 of 100 random seeds), since the model treats "start asking and send the request" as one step.

### 2. Renewal by arrival time trusts the network's delay (L2)

**Problem.** The primary renewed its lease from the moment a confirming beat arrived. A beat held by the network (QUIC keeps unacknowledged frames, so a healed link delivers old ones) could arrive long after the standby stopped confirming, and renew a lease the witness already counted as gone. In the code, sessions discarded such frames until a change made heartbeat payloads readable in any session; the payload then decided.

**Fix.** Renewal by echo (`EchoLease`): the primary stamps its beats with a counter and remembers when it set each stamp; a confirming standby echoes the highest stamp it has seen; the primary renews from when it set that stamp, which precedes the confirmation however long the beat took. In the model each fix alone removes the violation in the configurations here; the code has both, so neither rests on the other.

### 3. A stale payload counted as fresh (simulation, before L2)

The random failover simulation found that a heartbeat discarded as belonging to an ended session still refreshed the link's "heard" time while the kept payload stayed the old "standby, confirming" one, and the primary renewed from it. Payloads now carry their own arrival time. Layer 2 models arrival-timed payloads, so this class is covered there.

### 4. A stale operator confirmation promoted a second runner (reading, R4)

**Problem.** `paddock failover confirm` set a flag that only a promotion cleared, and the node accepted it at any time. A confirmation given while nothing was wrong stayed set; on a later cut of network and serial, with both nodes still reaching the witness, the standby promoted itself without a lease once its own confirmations were out of date, while the primary kept renewing at the witness. Outside the model, which does not include the operator's confirmation in layer 2.

**Fix.** The confirmation lapses when the standby hears its partner, steps down or rejoins (`failover/node.rs`). The simulation test `operator_confirm____given_while_healthy_then_network_and_serial_cut____no_second_runner` failed before the fix (both nodes ran) and passes after; 1,800 new random failover seeds pass. Since then the node asks the operator only while the witness is unreachable, so a confirmation is not given while the witness can decide.

### 5. The model's leases were zero (vacuity, 2026-10-15)

**Problem.** A lease in layer 2 is `Lease - Margin - age`, where `age` is how old the frame it comes from is when it lands. Renewal through the partner adds the age of the beat to the age of the echo it carries; a renewal or grant from the witness has carried its request's age since the reply-ages fix of 2026-10-11, one tick out and one back. Either way `age` is at least 2, so with `Lease = 3` and `Margin = 1` every lease was 0, and a primary ran only by an operator's override. `AtMostOneRunning` held because nothing ran on a lease. The 2026-10-11 reruns and the V2 runs (2026-10-11 to 2026-10-13) are therefore results about overrides and standings, not about leases; the runs up to 2026-10-10, before reply ages, had leases of one tick from the witness. The drop in `L2_Crashes_Fixed1` from 155.0 to 147.5 million states on 2026-10-11 was read then as shorter leases; it was leases of none.

**Found by** the reachability check for the planned switchover: `L2_Switchover_Reach` never reached a handover, and an invariant that no node runs on a lease (`NoLeasedRunner`) held over every reachable state of the committed model: 712,466 states with no faults, and all 147,491,679 states of `L2_Crashes_Fixed1`, the count the 2026-10-11 run reported.

**Fix.** Layer 2 configurations use `Lease = 4`, the smallest lease that survives two ticks of age. Every change to the model now runs the vacuity checks, configurations that must fail: `L2_Vacuity` must find a node running on a lease, and `L2_Switchover_Reach` a switchover that hands the singleton over. The Rust simulation runs the code, not the model, and was not affected. V2's two-fault runs are to be repeated with `Lease = 4` (ROADMAP V3).

### 6. A restarted primary resumes beside an operator-promoted standby (V3, 2026-10-16; accepted)

**Problem.** The primary A crashes while the standby B cannot reach the witness (the second fault). B asks the operator, who confirms, and B promotes itself at epoch 2; the witness never hears of it. A restarts, cannot reach B, and reaches the witness, which still has A as its last promotion at epoch 1 and grants A's request to resume. Both run the singleton until A hears B's higher epoch and steps down. The code does the same: a restarted node asks to resume, and the witness grants it to the node it last promoted (`node.rs`, `witness.rs`).

**Found by** random simulation of `L2_NoSerial` and `L2_Crashes_Fixed` at `Lease = 4` (V3). A9 said the model checked that a confirmed partner which restarts does no harm; that held only while every lease was zero (bug 5).

**Decision (2026-10-16): accepted, not fixed.** An operator's confirmation already takes two faults, outside the guarantee, and the operator's word is final (decided 2026-10-11). A fix could only shorten the window: the witness learning of the override once B reaches it leaves it open while B cannot, and holding a restarted node back until it hears its partner both leaves it open (an operator-promoted node holds no lease to wait out) and delays recovery when both nodes restart. The rule for operators is stated where they confirm (`paddock failover confirm`, OPERATIONS.md): confirm only when the old primary is down and stays down (powered off or fenced) until the pair hears each other again.

## Implementation requirements

From layer 1 (S16), with where the code meets each:

| # | Assumption in the model | Requirement on the code | Where |
| --- | --- | --- | --- |
| R1 | The primary renews through its partner over LAN or serial | The standby's beats on every path carry its standing, epoch and whether it is promoting | `failover::Status`, `liveness` payloads |
| R2 | Renewal at the witness only at its epoch | The witness renews only `epoch == its epoch` from the node it last promoted; anything else gets `Fenced` | `failover/witness.rs` |
| R3 | A grant waits until the other node's lease is gone | The witness waits the lease plus the margin after the later of its last renewal of that node and the requester's last confirmation | `failover/witness.rs` |
| R4 | A promoting standby confirms nothing | A standby asking to be promoted stops echoing | `node::State::confirming` |
| R5 | Grants and resumes one at a time | The witness handles one message at a time, under its lock | `failover::Shared::deliver` |
| R6 | A lease ends exactly when it runs out | A primary stops `margin` before its lease would end, and its loop wakes at that moment | `node::Ctx::promote`, `node::run` |
| R7 | Without the witness nothing is promoted | An operator is asked only while the partner is silent on every path and the witness cannot be reached; a confirmation promotes only after the partner's lease has run out, and lapses if the partner is heard first (also layer 2's `OperatorConfirm`, since 2026-10-11) | `node::Standby::step`, `node::Node::confirm` |

From layer 2:

| # | Assumption in the model | Requirement on the code | Where |
| --- | --- | --- | --- |
| R8 | `EchoLease` | Renewal through the partner is timed by the primary's own stamp, echoed | `node::Primary::step` |
| R9 | `ConfirmOnSend` | The confirmation time is when the payload stops confirming, recorded before a request leaves | `node::Ctx::ask`, `node::Node::publish` |
| R10 | The witness's epoch and last promotion survive its crashes; its renewal record does not (`ForgetRenewals`) | Kept on disk and synced before a grant is answered | The epoch and promoted node (and R13's record): `data_dir/witness-state`, synced before a grant or a change to the record is answered (`serve_witness_kept`). The renewal record is not kept: a restarted witness counts its promoted node as renewed at the restart (`witness::Witness::start`), which is never earlier than the true record |
| R11 | Every frame a witness answers was sent at most `Delay` before (on an up link) | Over one lease, clock drift plus the time to stop a singleton once its lease ends stays below twice the margin. Message delay is not part of it: a lease runs from when its renewal, echoed stamp or granted request was sent (requests are numbered, and `Granted` names the one it answers), and the witness counts from when it received, so a delay only makes it wait longer | Deployment: margin 500 ms by default, a 1 s budget; stopping takes an epoch tick of guest code (2 ms by default) and a host call in flight (A8), and clock drift over a 3 s lease is microseconds |
| R12 | `Switchover`: only a primary with a lease that hears a confirming standby yields; it stops its singleton and steps down at once, and asks to resume only `Lease + Hold` later; a standby that hears a yield and no primary asks at once and does not stand down; the witness is unchanged | A primary hands over only with a witness arbiter, not overridden, and a live path showing its partner a confirming standby; it stops its singletons gracefully before stepping down, which is within its lease; its `Down` carries `yielding` in the beat's flags and retries no sooner than two leases and a margin; a standby hearing `Down` and yielding with no primary on any path asks and does not stand down | `node::Node::switchover`, `node::Primary::switchover`, `node::Standby::step`, `gate::Gate::hand_over` |
| R14 | `FastHandover`: a primary yielding in `Switchover` sends `release` at its epoch to the witness, in the same step as it steps down; the witness records it only from the node it last promoted at its epoch, grants that node's partner a request without waiting for the lease (not a resume), clears the record with every grant (`ReleaseClears`), and forgets it when it crashes; frames on a link arrive in order (A4) | `Release` is sent only after the step down is published (singletons, lease-bound instances and `primary_only` devices have stopped), on the one connection to the witness, behind the node's renewals and ahead of any later request; the witness takes it only from its promoted node at its epoch, keeps it in memory only, and clears it in `apply` with every grant; a request from that node's partner, not a resume, is granted at once while it stands (the out-of-date record, R13, still refuses) | `node::run`, `witness::Witness::handle`, `witness::Witness::apply` |

From spike S20 (replication within the pair, `spikes/s20`), for replicated buckets:

| # | Assumption in the model | Requirement on the code | Where |
| --- | --- | --- | --- |
| R13 | The witness keeps a record that the primary's partner is out of date (`wAlone`): set by `GoAlone` and cleared by `ReportSynced`, only from the node it promoted at its epoch; `Promote` refuses a node so recorded and clears the record (`PromoteAlone = FALSE`); `Resume` keeps it; it survives the witness's crashes | `Record` from the promoted node at the witness's epoch sets or clears it, kept on disk before `Recorded` answers; from anyone else `Fenced`; a request to be promoted from the partner while it stands is `Refused`; a promotion clears it, a resume keeps it, and `Granted` says which. A primary whose `Record { outdated: true }` went unanswered counts the record as possibly held and clears it like a held one (`UnsureRecord`; S20's `RecordKnown`, 2026-11-09) | `witness::Witness::handle`, `failover::Shared::keep`, `node::Primary::record`, `core::Replica::recorded` |

The replication rules themselves are spike S20's R1 to R7, with two switches the implementation added to the model (`PromoteAlone = FALSE`: a new or resumed primary starts in sync mode; `EagerSync = TRUE`: an alone primary may return to sync mode at any time, since under steady writes the standby never holds the whole log at once). Where the code meets each, in `crates/paddock-host/src/replication/` (`core.rs` names its transitions after the model's actions):

| S20 rule | Requirement on the code | Where |
| --- | --- | --- |
| R1, commit | In sync mode the primary commits an entry of its epoch once the standby acknowledged it; it commits alone only after the witness answered `Recorded` to `Record { outdated: true }` at its epoch | `core::Replica::progress` (`Commit`), `Replica::tick` (`GoAlone`), `Replica::recorded` |
| R2, back to sync | Alone, the primary returns to sync mode once the standby acknowledges again and is within one batch of the end (`EagerSync` allows any moment), and sends `Record { outdated: false }` only in sync mode, once the standby has acknowledged every committed entry, when the record is held or may be (`record_unsure`) | `core::Replica::progress` (`GoSync`, `ReportSynced`) |
| R3, disk before ack | Every log append is a synced redb transaction before an `Ack` is sent or an entry committed. Applying committed entries and raising the commit index are one transaction, not synced (since 2026-10-18): a crash loses both together, a lower commit index the model allows (it keeps the commit index with the data), and the entries are applied again | `log::Log::append`, `log::Log::commit_to` |
| R4, own epoch | Only an entry of the primary's epoch is committed directly; a primary appends a no-op at its epoch when it takes over | `core::Replica::take_over`, `Replica::progress` |
| R5, reads | A linearizable read is served by the primary while `may_run` holds and its instances' lease deadline (`RunUntil`) has not passed, once its no-op committed | `core::Replica::read_ready`, `replication::Task::serve_reads` |
| R6, catch-up | A standby takes `Append` and `Snapshot` at its own epoch only, if the entry before matches; drops a conflicting suffix; answers `Ack` with its match index or `Nack` with its commit index; the primary resends from the first unacknowledged entry after `resend_after` without progress, and sends a snapshot for compacted entries | `core::Replica::recv_append`, `recv_ack`, `recv_nack`, `send`, `tick` (`Retransmit`) |
| R7, snapshots | A standby holding the snapshot's last entry (index and epoch) keeps its log and only commits up to it; one that committed past it acknowledges; any other installs the whole snapshot | `core::Replica::recv_snapshot` |

Apps' own `replicated` buckets are buckets in the same log, named `<app>/<bucket>`, so the rules above cover them unchanged. A singleton reads its node's copy, not through the primary, so the gate starts a singleton that opens a replicated bucket only once replication reports that copy current: `ReplicationStatus::ready`, which is R5's condition at the node's current epoch (`gate::Gate::waits`, `gate::follow`). Its first read then sees every acknowledged write. A singleton already running is not stopped if the copy stops being current; only `may_run` stops it, as for any singleton. Checked by `crates/paddock/tests/failover.rs` (a pair over QUIC, the primary killed) and `tests/simulation/replication.rs`; not modelled.

Differences from the model: entries go in batches and several `Append`s may be in flight (each is the model's sequence of single appends); a snapshot goes in chunks, each acknowledged, and is installed only when complete; the commit index the standby receives rides on every `Append` and on a heartbeat `Append` each interval, which is also how a new primary finds where the standby's log ends; a `Nack` to the same place as the last waits for the resend timer, so a standby that cannot match does not keep the pair busy; and writes a primary held when it stepped down are answered as unknown, since they may still commit under the next primary. Checked by reading, and by `tests/simulation/replication.rs` (single faults, seeded) and `crates/paddock/tests/board.rs` (a pair over QUIC).

R13 only removes grants: where layer 2 would grant, the witness may answer `Refused`, which layer 2 already sends, and on which a node only steps down or stays down. A step down runs nothing, and a down node's later actions have their own guards, so `AtMostOneRunning` holds with any grants refused; layer 2 is not rerun for it. A primary whose partner is recorded out of date also refuses a planned switchover (`SwitchoverRefused::PartnerOutdated`), which only removes `Switchover` steps.

## Assumptions not tested

| # | Assumption | Risk | Mitigation |
| --- | --- | --- | --- |
| A1 | Clocks do not drift | Medium | The margin covers drift and delay together (R11); the simulation cannot test drift either |
| A2 | One pair and one witness | Low | The design has exactly these |
| A3 | Sessions are not modelled; every delivered frame is acted on | Low | Worst case for stale frames; sessions only discard more |
| A4 | Within a round, deliveries follow a fixed link order and arrive one round after sending | Medium | The Rust simulation runs real interleavings and delays; 200 random fault schedules pass |
| A5 | Bounded faults per run (two, exhaustively; one where frames are held), epochs up to 3, one frame per link direction | Medium | Typical of model checking; random simulation allows three faults with holds |
| A6 | Only the witness arbiter is modelled in layer 2, with an operator's confirmation (`OperatorConfirms`) | Medium | `Paths` and `Operator` run without leases and rest on layer 1's `L1_NoLeaseSafe` or the operator's judgement |
| A9 | An operator confirms a partner gone only when it is down | Medium | The operator's word is final (decided 2026-10-11). A confirmation needs two faults (the partner, and the witness or its link). A partner confirmed gone that was alive, or that restarts, and reaches the witness but not the promoted node renews or resumes there and runs too, since the witness does not know of the override: the model finds the restart case at `Lease = 4` (finding 6, accepted). Operators confirm only a partner that is down and stays down until the pair hears each other |
| A7 | A node steps and beats at most once per tick | Low | The code steps and beats once per heartbeat interval |
| A8 | A node's process is never paused | Low | Narrowed 2026-10-10. It did not hold: a primary paused past its lease ran its singleton for about 2 ms after it continued, until its loop saw the lease had ended, while the standby already ran it (found by `scripts/soak.sh`, `SIGSTOP`). Singleton instances now check the lease against the monotonic clock themselves, before each callback and at each epoch tick, so after such a pause no callback starts. Left: a callback running when the process was stopped runs on until the next epoch tick after it continues (2 ms by default), and a host call in flight then (a keyvalue write, a cast) completes. A native app is a process of its own, which a paused node does not pause: it ran on for the whole pause past the lease (found by the native scada soak, 2026-11-07, 0.75 s of overlap), until `bulkhead-runner`'s lease watchdog was added the same day, which kills it at the lease's end without the node (`bulkhead_native::lease`) |

## Conformance with the code

Checked by reading (2026-10-10): each action of `FailoverL2.tla` against `failover/node.rs`, `failover/witness.rs` and `failover/mod.rs`, and the node's gate (`crates/paddock/src/node/gate.rs`), which the model does not include.

| Model | Code | Matches |
| --- | --- | --- |
| `Beat`: status and echo on every path | `Node::publish` sets the payload; the liveness loop sends it each interval | yes. The echo is a stamp, and a primary renews from when it set that stamp, which is no later than the model's send time |
| `Beat`: a primary renews at the witness | `Primary::step` sends `Renew` each step | yes |
| `RecvBeat`: renewal through the partner | `Primary::step` reads the partner's live beats (`PartnerView::confirmed`) | yes, applied at the next step rather than on arrival; the lease is computed from the stamp's time either way |
| `StepPrimary`: fenced by a partner at a higher epoch | `Primary::step` | yes |
| `StandbyHears`: cancel, stand-down after `Hold` | `Standby::step`, partner heard | yes |
| `StandbySilent`, `Ask` (with `ConfirmOnSend`) | `Standby::step`, `Ctx::ask`, `Node::publish` | yes |
| `OperatorConfirm`, `Override` (with `OperatorConfirms`) | `Node::confirm` (only while `awaiting`, which needs the witness unreachable: not heard, or not hearing this node), `Standby::step` | yes. The model's operator is always right (A9); its witness is unreachable when down or a WAN direction is not up, the code's when its beats are not live |
| `StepDownNode`: rejoin on the link, resume after `Hold` | `Down::step`, `Ctx::waited_out` | yes |
| `RecvAtWitness`: renew, fenced, refused, not yet, granted | `Witness::handle` | yes. The code counts the requester's confirmation from when the request arrives, not when it was sent, so it waits a little longer |
| `RecvReply`: lease ok, fenced, granted, not yet, refused (standby, down) | `State::on_message` | yes. A granted lease runs from when the request it answers left, in both (since 2026-10-11) |
| `Crash`, `Restart` with `PersistEpoch` | process exit; `Node::start` at the epoch the gate kept | yes, with one difference: see "Epoch kept after it is published" |
| `WitnessCrash`, `WitnessRestart` with `ForgetRenewals` | `Witness::start` with `resume` | yes |
| `Running(n)`: primary with a lease, or overridden | `Leadership::may_run`, then the gate | yes up to `may_run`; the gate's start and stop are not modelled |
| `Switchover` (with `MaxSwitchovers`): step down yielding, retry after `Lease + Hold` | `Node::switchover`, `Primary::switchover`; the node's gate stops the singletons gracefully first | yes. The code waits two leases and a margin before a yielding node may resume (`Lease + Hold` in the model's ticks); stopping first only shortens the time anything runs |
| `StandbyHears` with a yield: ask at once, no stand-down | `Standby::step`, `PartnerView::yielding` | yes |

Differences, and what each needs:

- **Operator confirmation (fixed 2026-10-10).** Not in layer 2 (A6 covers the arbiters; R7 is layer 1's). A confirmation never lapsed: given while nothing was wrong, it promoted the standby without a lease on a later cut of network and serial while the primary still renewed at the witness, and both ran. Found by reading; reproduced by `operator_confirm____given_while_healthy_then_network_and_serial_cut____no_second_runner` in the simulation. A confirmation now lapses when the standby hears its partner, steps down or rejoins. Since 2026-10-11 an operator is asked only while the witness cannot be reached either, a confirmation at any other time is ignored, and layer 2 models the confirmation (`OperatorConfirm`, `Override`).
- **Stopping takes time.** The model's singleton stops the moment the lease ends. The code's instances stop running guest code at the lease's end by themselves (`failover::RunUntil`, checked before each callback and at each epoch tick); the gate kills them once the failover task wakes and publishes. What remains is a callback in progress at the end, up to one epoch tick of guest execution, and a host call in flight (A8).
- **Witness state kept before it changes (fixed 2026-10-10).** The model's witness changes its epoch and promoted node atomically and durably. The code changed them in memory under the lock, then wrote them outside it: a failed write withheld the grant but left memory ahead of disk, and a `Fenced` answer could carry an epoch not yet on disk. Now a grant is decided, written, then applied; meanwhile the witness answers nothing from the pair, as if those messages were lost, so a renewal of the node being replaced cannot extend its lease after the decision (`witness.rs`).
- **Epoch kept after it is published.** `PersistEpoch` keeps every epoch a node reaches. The code keeps it in the gate, after the leadership is published (so beats can carry it first) and before acting on it; a crash in between restarts the node at its previous epoch. Nothing found that this breaks, since the node never ran at the unkept epoch; a layer 2 variant with a crash between reaching and keeping would settle it.
- **A lost answer left a standby asking (fixed 2026-10-10).** In both the model and the code, a standby cancelled its request only with no answer due; if the answer was lost and its partner was heard again, it kept asking, and so never again confirmed the primary's lease, which then rested on the witness alone. A liveness issue, not a safety one. Now a request past its retry time counts as answered (`StandbyHears` in the model, `Standby::step` in the code); a grant that arrives after the cancel is ignored.
- **Reply ages in the model (fixed 2026-10-11).** `Push` set a frame's age to 0, so `granted` and `leaseOk` lost the age they were meant to carry and the model's leases ran from the reply, later than the code's. Replies now carry their request's age.
- **No serial line.** Nodes have no serial path yet, so a deployment is the model with the serial line lost from the start: one of its faults already spent. `L2_NoSerial` (V2, 2026-10-11) checks that deployment with two faults more, exhaustively: it passes.
- **The timing assumption (one statement since 2026-10-10).** It was stated three ways: "message delay plus clock drift below the margin" in R11, "below twice the margin" in `failover/mod.rs` and `FailoverConfig::margin`. From the code's arithmetic, delays only make the witness wait longer; what the margins cover is clock drift over a lease plus the time to stop a singleton. R11, `failover/mod.rs` and `FailoverConfig::margin` now say that. One bound on delay remained: a grant that arrived after a retry started its lease from the retry, so answers had to arrive within a lease. Since 2026-10-11 requests are numbered and a grant's lease runs from its own request, as the model's does with reply ages; `failover____grant_arrives_after_a_retry____lease_runs_from_the_granted_request` covers it.

Checking conformance mechanically (trace validation) is not adopted for now. Every modelled action matched; both defects found sit outside the model (the operator's confirmation, the gate and pauses), where a trace check against the model could not have found them. Covering those in the model comes first. Revisit if `failover/` changes often (R5).

## Disaster recovery (ROADMAP Phase 8)

Spike S38 (`spikes/s38/README.md`) built `DrFailover.tla` and `DrReplication.tla`, each a copy of its parent with the DR node behind switches, so that with them off each has its parent's states exactly (`DrF_Off1` 288,754,513, as `L2_Crashes_Fixed1`; `DrR_Off1` 82,040,501, as S20's `Eager1`). Its results, both remedies and the vacuity checks, are in its README. ROADMAP DR4 (2026-11-19) built one of them, operator fencing, on a DR node that is also the witness (decided with the user that day), and moved the models here; their configs, both remedies, stay as checked history. `dr-mkcfg.sh` writes the configs, `dr-run.sh` runs them into `~/tla-runs/dr-<date>`.

The configs of the design as built are `DrF_Operator_Site1` and `DrR_Operator_Site1` (one site fault, exhaustive), and `DrF_Operator1`, `DrF_Operator2`, `DrR_Operator1` and `DrR_Operator2` (every fault, one or two, by random simulation). The properties: `AtMostOneRunningSites`; `DrPrefix` and `DrNoConflict` (the copy holds only acknowledged writes, and never one that contradicts one); `NoLostWriteDr` (what clients were told only grows, but at an activation, which keeps exactly the copy); `StaleInert` (a stale node neither runs nor serves a read); and S20's properties over the nodes that are not stale.

Rerun from `docs/tla` after the move (2026-11-19, TLC 2026.02.28, OpenJDK 21, the 16-core machine, the two at once, so their times are not comparable with S38's):

| Config | Distinct states | Result |
| --- | --- | --- |
| `DrF_Operator_Site1` | 278,140,883 (447,458,457 generated) | pass, depth 335, 37 min on 12 workers: S38's count exactly |
| `DrR_Operator_Site1` | 81,711,997 (496,070,229 generated) | pass, depth 48, 57 min on 4 workers: S38's count exactly |

### Conformance with the code (DR4)

Checked by reading (2026-11-19): each DR action against `failover/witness.rs`, `failover/node.rs`, `failover/mod.rs` (`Runtime::dr_activate`, `Runtime::dr_failback`), `replication/dr.rs`, `replication/reseed.rs` and `replication/mod.rs`.

| Model | Code | Matches |
| --- | --- | --- |
| `Ship(n)`: a pair node sends the DR node its next committed entry, or its prefix when compacted | `Shipper::answer` on a pair node, to the DR node's pull (`DrReplica`) | yes. The DR node pulls, from either node (DR2); committed entries only, as `ShipCommittedOnly` |
| `DrFence`: the witness renews nothing and refuses every request | `Witness::fence`; while fencing, `Witness::handle` answers `Renew` and `Record` with `Fenced`, `Request` with `Refused` | yes |
| `DrWaited` without the site lease: the pair's lease gone as the witness knows it, the operator right (`OperatorRight`) | `Witness::fence` returns the last renewal of either pair node plus lease and margin (a restarted witness counts as just renewed); `bulkhead dr activate --site-1-down` is the operator's word (A9) | yes, and longer: the model waits from the promoted node's last renewal, the code from either node's |
| `DrActivate`: a new epoch, the DR node promoted; the copy becomes what clients were told | `Witness::activate`, kept on disk before it applies (as R10); `DrReplica::lead` appends a no-op of the new epoch (`DNoOp`) | yes |
| `DWrite`, `DCommit`: the DR node writes and commits alone | `DrReplica::write`: append and commit at once | yes, each write committed as it is taken |
| A pair node's renewal after the activation is fenced | `Witness::handle` answers `DrActive` (its epoch and the DR node) to anything from the pair; `State::on_message` steps a primary down and keeps a down node down, asking again each lease | yes. `DrActive` carries the epoch `Fenced` would, and also tells the node it is stale |
| `stale` set at the activation | `Leadership::dr_active`, then `Log::set_stale`, kept on disk before the reseed starts | yes, set when the node hears the witness rather than at the activation: until then it is down or cut off, and runs nothing (the operator's word) |
| `StaleInert` | a stale node is `Down` (no singletons); `KvStore` refuses its `cluster` buckets' reads and writes | yes |
| `Reseed(n)`: a stale node takes the DR node's committed log | `Reseed`: a full snapshot of the DR node's buckets (`Log::install`, which drops every entry and lowers the commit index), then its entries after it | yes in effect. The model's node becomes the DR node's standby; the code's stays down and pulls. S20 checks the catch-up mechanics, as the model's comment says |
| `HandBack(n)`: everything committed, both pair nodes caught up, the witness promotes `n` at a new epoch | `Runtime::dr_failback`: the DR node's apps stopped, writes refused (`DrReplica::freeze`), both pair nodes' asks at its last entry (`DrStatus::reseeded`), then `Witness::hand_back`, kept on disk | yes. The model promotes `n` atomically; the code's `n` takes the grant when it next asks, and nothing runs anywhere meanwhile |
| The other node rejoins | S20's `Rejoin`: a down node hears the new primary and becomes its standby; its log is a prefix of the new primary's | yes |

Differences, and what each needs:

- **An activation is abandoned if a pair node is heard while fencing** (`Witness::activate`, `ActivateRefused::Heard`). Not in the model, where the operator is always right; it only removes runs, so it cannot break a property. It catches an operator who is wrong while site 1 still reaches the witness.
- **A DR node apart from the witness** is modelled and built since DR4b (below).
- **More than one activation, clock drift between sites, held frames through a site cut exhaustively**: not covered (S38's README, "Not covered").

### A DR node apart from the witness (DR4b)

`DrFailover.tla` with `DrApart` adds a DR node `D` apart from the witness, which is then the witness only and never runs the singleton. The witness stays the one authority. Each tick `D` sends it its intent ("state", "fence" after the operator's activation, "handBack" after the operator's failback) over a link of its own (`DWan`), and the witness acts on it and answers with whom it has promoted (`RecvFromD`). `D` leads once an answer says the witness promoted it, stops once one says another, and frozen for a hand-back runs nothing until such an answer (`RecvAtD`). Its faults are counted apart (`MaxDwFaults`): its link lost or held, its crash, or the witness's crash, which ends fencing as the code's does. A restarted `D` keeps nothing. With `DrApart` off the model is the one above: `DrF_Operator_Site1` found the same 278,140,883 states again (2026-11-20, 1 h 1 min on 4 workers beside the other runs).

Run 2026-11-20 and 21 (TLC 2026.02.28, OpenJDK 21, the 16-core machine, several at once at low priority beside soaks, so the times are not comparable):

| Config | Distinct states | Result |
| --- | --- | --- |
| `DrF_Apart_Site1` | stopped at 6,621,621,728 (depth 176, 57 million still queued), 18 h on 12 workers | no violation found; split into the configs below (ROADMAP DR4c) |
| `DrF_Apart_Site1_None` | 1,110,599,568 (depth 392), 2 h 38 min on 12 workers, 2026-11-21 | no violation; no fault on the DR node's side, its frames no longer aging (ROADMAP DR4c) |
| `DrF_Apart_Site1_Link` | 5,786,226,695 (depth 392), 16 h 2 min on 12 workers, 2026-11-22 | no violation; the DR node's link to the witness lost |
| `DrF_Apart_Site1_DCrash` | stopped at 1,678,992,318 (35 million still queued), 4 h on 12 workers, 2026-11-22 | no violation found so far; the DR node crashes; to resume from its checkpoint (ROADMAP DR4c) |
| `DrF_Apart_Site1_WCrash` | not run yet | the witness crashes (ROADMAP DR4c) |
| `DrF_Vac_ApartRun` | 3,084,092 (stopped at the violation) | violated, as it must be: `D` runs the singleton |
| `DrF_Vac_ApartHandBack` | 70,922 generated, by simulation | violated, as it must be: after a failback a pair node runs it again (a 138-step trace) |
| `DrF_Apart_TrustDisk` | 357,778,875 (stopped at the violation) | violated, as it must be: a `D` restarted after the witness handed back leads from its own record while the pair node runs (71 steps, 1 h 27 min on 4 workers) |
| `DrF_Apart_Unfreeze` | 208,419,084 (stopped at the violation) | violated, as it must be: a frozen `D` that gives up waiting leads again while the pair node runs, the witness's answer lost (68 steps, 48 min on 4 workers). Without a loss it cannot: the answer reaches `D` before the pair node's grant, in the model's delivery order as on one ordered stream, and stops it |

`DrF_Apart_Site1`: one site fault and one `D` fault, one activation and one failback, the operator right (`OperatorRight`), exhaustively. `DrF_Apart1` and `DrF_Apart2` (every fault, one or two) and `DrF_Apart_Site_holds1` (held links) are written and not run.

Conformance with the code (checked by reading, 2026-11-20):

| Model | Code | Matches |
| --- | --- | --- |
| `D` sends its intent each tick, if nothing of its is in flight | `failover/follow.rs`: `DrAsk { intent }` every `[dr] poll_ms` | yes, and more often: the code sends one each poll whether or not the last was answered, as the transport keeps them in order |
| `RecvFromD` "fence": fencing unless fencing or `D` promoted | `Witness::handle_dr`, `DrIntent::Fence`: `Witness::fence` | yes. The code also names the operator's activation (`attempt`) and fences once per attempt, which the model's operator, never wrong and never refused, does not need (below) |
| `DrActivate`: once waited, `D` promoted at a new epoch | `Witness::handle_dr`: on `D`'s first ask after the pair's lease is gone, `Witness::activate`, kept on disk before it is answered | yes. The model's `DrActivate` may fire with no ask, which covers the code's |
| `RecvFromD` "handBack": the pair node promoted at a new epoch | `Witness::hand_back`, kept on disk, if `D` is promoted | yes |
| The answer: whom it has promoted | `DrState { epoch, promoted, fencing, abandoned }` | yes |
| `RecvAtD`: lead when promoted, stop when another is; frozen until then | `follow::reconcile` (`dr_lead`, `dr_release`); `failback_apart` freezes and never unfreezes on a timeout (`FailbackRefused::Unconfirmed`) | yes |
| `DRestart`: `D` keeps nothing | a restarted DR node starts with `leading: None` and leads on the witness's answer (`start_dr` leads at start only on a local witness) | yes |
| `WitnessRestart` ends fencing | fencing is in memory (`Witness::fencing`) | yes |

Differences:
- **Abandonment.** The code abandons an activation when a pair node reaches the witness while it fences, and the DR node is answered so (`abandoned`). The model's operator is always right, so no run abandons. A fence still in flight after an abandonment must not start a new one: the DR node's first drill (`bulkhead-soak dr --apart`, 2026-11-20) found it doing so and promoting the DR node unasked once site 1 went quiet. A fence now names the operator's activation (`DrIntent::Fence { attempt }`, when it was asked) and the witness fences once per attempt (`fenced_for`); a restart of the witness ends the session, so no fence sent before it arrives after it.
- **Answers to the operator.** The code answers `dr activate` and `dr failback` after 25 s without the witness's word and goes on following it; the model has no operator answer, only what runs.

## Durable streams (spike S44)

`StreamReplication.tla` is S20's `PairReplication.tla` with a stream added as commands in the same log: publishes confirmed at `local` (on the primary's disk) or `pair` (committed), one work-queue consumer of one instance, deliveries recorded in the log or counted in memory, acknowledgements, redelivery after a deadline or a consumer's crash, dead letters after `max_deliver`, and a limit that drops the oldest message or refuses a publish (`spikes/s44/README.md`). Checked with kripke 0.9.0 (built from its `v0.9.0` tag), not TLC, on the 16-core development machine, 2026-11-29; the machine was shared with other kripke jobs, so the times are contended.

| Config | Faults | Distinct states | Result |
| --- | --- | --- | --- |
| `Str_Off1` | the stream off, otherwise S20's `Design1` | 29,630,926 | pass (8 min 1 s, 8 workers, depth 47): `Design1`'s count with TLC on 2026-10-21, so the copy adds nothing when off |
| `Str_NoDeliverCommitted` | one; delivery from the whole log, attempts in memory | 38 (stopped) | `NoPhantom` violated: an uncommitted message handed over |
| `Str_NoDurableDelivery` | one; attempts in the primary's memory | 88,842 (stopped) | `MaxDeliverHeld` violated: a new primary counts again from zero |
| `Str_NoDeliverWhileRunning` | three link faults at once, no crashes; attempts in memory | 677,671 (stopped) | `AckedStaysAcked` violated: a primary that kept its role without its lease delivers a message whose ack the new primary committed |
| `Str_Vac_LocalLoss` | one | 147 (stopped) | violated, as it must be: a `local` publish missing from the new primary |
| `Str_Vac_Redelivery` | one, a switchover | 212,743 (stopped) | violated, as it must be: a message handed over again after a failover |
| `Str_Vac_DeadLetter` | none | 17,882 (stopped) | violated, as it must be |
| `Str_Vac_Ack` | none | 1,009 (stopped) | violated, as it must be |
| `Str_Vac_Discard`, `Str_Vac_Refused` | none, two messages at a limit of one | 94 each (stopped) | violated, as they must be |
| `Str_Live` | none; `LiveSpec`: the primary's steps, the frames and the consumer's acks weakly fair | 1,088,292 | pass (5 min 16 s, 2 workers, depth 37): `EveryPublishSettled`, every committed message acknowledged, dead or dropped in the end |
| `Str_Vac_LiveUnfair` | as `Str_Live`, hand-offs not fair | 1,088,292 | `EveryPublishSettled` violated, as it must be: a recorded delivery never handed over |
| `Str_Sim2` | two at once; random simulation, 30 min, 2 workers, traces up to 400 steps | 59,089,915 states in 6,561,362 traces | no violation; traces are short (mean 7 steps, sd 8), so this samples shallow states more than deep ones |

`DeliverCommitted` and `DeliverWhileRunning` each matter only for attempts counted in memory: with `DurableDelivery` a message is handed over once its delivery entry, after its publish, commits, and only a primary that runs commits. Without either rule, `DurableDelivery` alone held through 39 million and 41 million distinct states before those runs were stopped.

## Running the specifications

```sh
cd docs/tla
# Layer 1 (seconds each); the liveness configs need -deadlock.
java -XX:+UseParallelGC -jar ~/tla/tla2tools.jar -workers auto -config L1_Safe.cfg FailoverL1.tla
java -XX:+UseParallelGC -jar ~/tla/tla2tools.jar -workers auto -deadlock -config L1_Crashes.cfg FailoverL1.tla
# Layer 2, exhaustive: minutes for the one-fault configs, about 20 hours and
# 250 GB of disk (in states/) for L2_Crashes_Fixed. -checkpoint 30 and
# -recover states/<run> let a long run survive a restart.
java -XX:+UseParallelGC -Xmx12g -jar ~/tla/tla2tools.jar -workers auto -config L2_Crashes_Fixed1.cfg FailoverL2.tla
java -XX:+UseParallelGC -Xmx40g -jar ~/tla/tla2tools.jar -workers auto -checkpoint 30 -config L2_Crashes_Fixed.cfg FailoverL2.tla
# Layer 2, random simulation (minutes): the Code configs find bug 1 in seconds.
java -XX:+UseParallelGC -jar ~/tla/tla2tools.jar -simulate num=100000000 -depth 400 -deadlock \
    -workers auto -config L2_Links_Code.cfg FailoverL2.tla
```

Disaster recovery, from `docs/tla`:

```sh
bash dr-mkcfg.sh                                      # writes every DrF_* and DrR_* config
DR_WORKERS=12 ./dr-run.sh DrF_Operator_Site1          # exhaustive, with checkpoints
DR_SIMULATE=30 ./dr-run.sh DrF_Operator2              # random traces for 30 minutes
```

Durable streams (S44), with kripke (`KRIPKE` names the binary), from `docs/tla`:

```sh
bash str-mkcfg.sh                                     # writes every Str_* config
STR_WORKERS=12 ./str-run.sh Str_Design1               # exhaustive, with checkpoints
STR_SIMULATE=30 ./str-run.sh Str_Sim2                 # random traces for 30 minutes
```

TLC 1.8 or later (`tla2tools.jar` from https://github.com/tlaplus/tlaplus/releases), Java 11 or later. None of this runs in CI.
