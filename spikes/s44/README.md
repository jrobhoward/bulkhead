# S44: durable streams

Started 2026-11-29 (ROADMAP Phase 9, "Durable streams"; numbered S43 until then, a number DR3b's transfer spike had taken). Streams fill what nothing delivers today: work that survives a crash or a failover until a consumer acknowledges it. ST1 to ST5 build them; this spike answers what they need first.

## Questions

1. **Substrate.** A new kind of entry in the pair's replication log, or reserved `cluster` buckets with new keyvalue operations, so snapshots, reseeds and the DR copy carry streams as they carry buckets?
2. **Publish levels across a failover.** A publish confirmed at `pair` survives the primary's loss; one confirmed at `local` may not. Checked in TLA+ (`docs/tla/StreamReplication.tla`, a copy of S20's `PairReplication.tla` with streams), with kripke.
3. **Redelivery.** A message acknowledged (its ack committed) is never delivered again; one not acknowledged is delivered again after a failover; `max_deliver` holds across failovers only if each delivery is recorded in the log. Is that worth a replicated write per delivery?
4. **Consumer state.** Pending messages with attempt counts for a work queue, a position per group for fan-out: where they live and what a failover keeps.
5. **Limits and back-pressure.** `max_messages` with the oldest dropped or the publish refused, and what `pair` confirms under each.
6. **Cost.** A publish at `local` and at `pair`, and a whole work-queue cycle, on the 16-core machine and the Raspberry Pi 5, from a replicated-write harness (`crates/bulkhead-host/examples/replication_cost.rs`, ported from Paddock).

`dr` (the DR site has the message) waits for ST4.

## Answers so far (2026-11-29)

The design runs (`Str_Design1`, the limits, three link faults, each fault class over time, liveness, two-fault simulation) are in progress; the cost numbers wait for an idle machine. What is settled:

- **The model is S20's, unchanged when the stream is off.** `Str_Off1` gives `Design1`'s 29,630,926 distinct states at depth 47, so every result about the stream sits on S20's checked replication, failover and witness rules (VERIFICATION.md, "Durable streams").
- **A delivery recorded in the log is what keeps `max_deliver` across a failover.** With attempts counted in the primary's memory, a new primary counts from zero, and a message is handed over up to `max_deliver` times per primary (`Str_NoDurableDelivery`). Recording each delivery as an entry and handing the message over once that entry commits keeps the count, and it also makes two other rules unnecessary: the entry comes after the publish, so the publish has committed (`DeliverCommitted`), and only a primary that runs commits (`DeliverWhileRunning`). Without durable delivery each of those rules is needed, and each has its counterexample: an uncommitted message handed over (38 states), and, after three link faults, a primary that kept its role without its lease delivering a message whose ack the new primary had committed.
- **`local` is a weaker promise, as intended.** A publish confirmed on the primary's disk alone is missing from a new primary after one failover (`Str_Vac_LocalLoss`).
- **The substrate.** The model's stream is a fold over log entries, which in the code means either a new kind of log entry or new keyvalue operations on reserved `cluster` buckets. A new `Command` variant would stop an older node from opening its log (`Log::open` decodes every entry), and snapshots, reseeds and the DR copy carry only `@cluster` buckets; operations on reserved buckets get all three for nothing, behind `formats.rs` as any new `Op` is. That is the recommendation for ST1 and ST2.

## Open

- The design configs' results, the liveness check, and the two-fault simulation.
- The cost, on an idle machine (`scripts/overnight.sh`'s `replication`). A contended smoke run (2026-11-29, load about 14) put a `pair` publish done as a compare-and-swap at about three times a replicated set; recheck idle before reading anything into it.
