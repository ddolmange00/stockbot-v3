# stock-feed

Live-feed **pure kernels** for S8 E-2. Three deterministic state machines sit
between a market-data source and the engine. No socket, no task runtime, no
clock read: every instant arrives as an explicit `now_ns` argument, so live and
replay drive the identical code and reach the identical verdicts.

**The KIS websocket session — connecting, framing, parsing `H0STCNT0` /
`H0STASP0` / `H0NXCNT0` / `HDFSCNT0` — is E-3, not this crate.**

## The three kernels

| module | question | key types | source of truth |
|---|---|---|---|
| `alloc` | which instruments may hold a scarce HOT subscription right now | `Allocator`, `Demand`, `Allocation`, `CapacityBreach` | `plan/S8.md` §E (IN-0065), `ARCHITECTURE.md` §6 temperature model |
| `dedup` | has this event been seen, is it a correction, or do two payloads contradict each other | `DedupKey`, `DedupStore`, `Verdict` | `plan/DAT.md` (IN-0053) |
| `sequence` | is the delta stream contiguous, gapped, conflicted, resyncing or stale | `SeqTracker`, `SeqState`, `Transition` | `plan/DAT.md` (IN-0022) |

Capability health uses the six terms of `STRATEGY.md` §9 through
`stock_domain::quality::Quality`; instrument identity is
`stock_domain::instrument::InstrumentId`. `SeqState::GapDetected`,
`Conflicted` and `Resyncing` are **runtime transients of one feed**, not quality
terms — the caller maps them onto `Quality` when it publishes capability state.

**`STALE` belongs to the freshness layer (E-3), which owns the per-capability
tolerance and is not wired yet.** What this crate emits is `DEGRADED` on a lost
subscription and `SeqState::Stale` on one feed's silence; escalating a
capability to `STALE` is that layer's call.

## alloc — HOT subscription allocation (IN-0065)

- Priority: `OPEN_POSITION` > `PENDING_ORDER` > `ENTRY_NEAR_CANDIDATE` >
  `ON_DEMAND_UI` > `SETUP_WATCH` (ranks 1..5, snapshot v7 — FIX-1021 §2-5
  removed the `PENDING_ENTRY` and `STARTER_ENTRY` classes: every candidate is
  one class ranked by its distance to `E` in ATR, the caller's urgency; a v6
  snapshot is refused and the caller allocates afresh). Ranks 1–2 are
  *protective*: capital is already at risk.
- A demand that is not `socket` (a candidate farther than one ATR from its
  line, or at an unknown distance) is never ranked for a subscription: it is
  listed in `Allocation::rest_only`, neither refused nor degraded.
- Sort key `(rank, cooldown, requested_at_ns, instrument_id)`. The allocation is
  therefore independent of the order demands were collected in; the golden test
  feeds every rotation and reversal of one demand set and asserts one result.
- One instrument, many strategies, **one** subscription: holders are the union,
  priority is the strongest claim.
- A UI on-demand request can never take capacity a trading claim wanted. Three
  rules together:
  1. protective claims are **exempt from the cooldown**;
  2. a non-protective cooldown applies **only while the slots are contended**
     (more trading claims than slots) — with spare capacity there is nothing to
     flap over;
  3. if **any** trading demand was refused in a cycle (limit or cooldown), **no
     UI request is granted in that cycle**, even if a slot is standing empty.
- Eviction under limit pressure opens a `cooldown_ns` hold-off against an equal
  or weaker claim. Only a claim that actually **took a slot** clears its
  cooldown, so a promotion that still loses the race cannot launder the hold-off.
  Demand that simply disappeared is released (`DEMAND_CLEARED`) without a
  cooldown.
- Every trading demand left unsubscribed — evicted, over the limit, or held by a
  cooldown — appears in `Allocation::degraded` as `DEGRADED`.
- `Allocation::capacity_breach` is raised whenever **any protective instrument
  ends the cycle unsubscribed**. `needed` / `limit` describe the pressure; the
  `unsubscribed` list is the part that matters.
- Inputs are validated before the allocator touches its own state, so a refused
  cycle changes nothing.
- `Allocator::snapshot()` / `restore()` carry limit, cooldown, the live set
  (reason, rank, `subscribed_at`) and the cooldown table (`last_evicted_at`,
  `cooldown_until`) across a restart. Unknown JSON fields, a missing `clock_ns`
  while state is held, a `clock_ns` behind the state it describes, a rank that
  disagrees with its reason, an instrument both held and cooling — all
  `FeedError::AllocatorStateCorrupt`. There is no empty fallback.
- The snapshot also states its `IdScheme` (`raw` / `canonical`, S8 E-5b
  `stock-symbol`) and `restore_as(bytes, expected)` refuses the other one. The
  held set is keyed by instrument id and the allocator never parses one, so a
  raw-symbol snapshot restored into a canonical-id process would load cleanly
  and then hold subscriptions on instruments nobody asked for. `Allocator::new`
  / `restore` are the `Raw` forms, which is what every producer writes today.
- `KIS_WS_SUBSCRIPTION_CAP_DEFAULT = 40` comes from the vendor sample client
  `koreainvestment/open-trading-api` `examples_llm/kis_auth.py` ("Subscription's
  max is 40"). **The official API contract has not been confirmed to carry this
  number**, so it is a default; the `limit` argument always wins.

## dedup — event de-duplication (IN-0053)

- Identity is `(source_id, semantic_kind, event_scope)` plus either
  `(source_event_id, revision)` or the content fingerprint. `event_scope` is the
  instrument: one event id reused across instruments is two events, not one
  duplicate.
- Fingerprint =
  `sha256(domain, source_id, semantic_kind, event_scope, source_event_id,
  occurred_at_ns, payload_canonical)`, each field length- and presence-prefixed.
  `EventRef` carries **no ingest timestamp at all**: re-feeding the same event
  later cannot produce a new key.
- The revision is part of the key, so a **late correction is not a duplicate**;
  an older revision arriving after a newer one is a duplicate, not a conflict.
- `supersedes` (DART 정정 `rcept`, SEC `10-K/A`) yields
  `Verdict::Revision(RevisionOf::Supersedes { .. })` and marks the replaced entry
  `SUPERSEDED`.
- Same identity, same revision, **different bytes** → `Verdict::Conflict`. The
  event is not dropped; `DedupStore::conflicts()` keeps one record per distinct
  `(slot, previous, current)` with a `count` and first/last instants, capped at
  `MAX_CONFLICT_RECORDS` — exceeding the cap is `FeedError::ConflictEvidenceFull`,
  never a silent overwrite.
- Entries record `max_revision`, `fingerprint_hex`, `first_seen_ns`,
  `last_seen_ns`, `disposition` and `superseded_by`.
- TTL is per semantic class, `0` = forever, measured from the last sighting and
  expiring at `age >= ttl` exactly. `order`, `fill` and `corporate_action` are
  pinned to `0` (`LEDGER_RETENTION_CLASSES`); a finite TTL on them is refused. A
  class absent from the table is `FeedError::UnknownDedupClass` — checked before
  the store's clock moves — and a declared TTL must outlast the replay window.
- Expiry happens only in `evict_expired(now_ns)`, which returns the number
  removed. `check` never forgets anything quietly.
- `DedupKey` deserializes only through a validated wire type (blank id, blank
  scope, malformed fingerprint, self-supersession, unknown field → refused), and
  `snapshot()` / `restore()` apply the same rules plus the `clock_ns` invariant.
  Any corruption is `FeedError::DedupStoreCorrupt`; restoring empty would
  re-admit everything the store was suppressing, so that path does not exist.
- Slot keys carry the instrument id, so the snapshot states its `IdScheme` too
  and `restore_as` refuses a foreign one — crossing the schemes has no loud
  failure of its own, it just stops suppressing what it had already seen.

## sequence — feed sequence FSM (IN-0022)

Exactly the IN-0022 verdicts: *duplicate → idempotent drop, backward →
CONFLICTED, missing → GAP_DETECTED, reconnect → snapshot-then-delta, no sequence
→ declared.*

- `seq == last + 1` → applied, stays `Healthy`.
- `seq > last + 1` → `GapDetected`; the delta is **not** applied and every later
  delta is buffered, including the one that would have been contiguous. The
  golden test proves `applied_seq` does not move.
- `seq == last` → `Dropped`.
- `seq < last` → `Transition::Backward` and `SeqState::Conflicted { last,
  received, count }`. From then on nothing is applied **and nothing is
  buffered**: the numbering itself is no longer evidence. Only a snapshot gets
  out, and in this state the snapshot may legally sit *below* the applied
  sequence, because a source that restarted its counter is what `Conflicted`
  means. Leave it by calling `drain_buffered()` first — those numbers belong to
  the numbering that was contradicted — then `on_snapshot`.
- `seq == None` → `DegradedNoSequence`; dedup falls back to the content
  fingerprint.
- A reconnect is not a recovery. `Healthy` returns only through `on_snapshot`:
  buffered deltas at or below the snapshot are discarded as already contained,
  the rest replay in order, and a hole in the replay reopens the gap. A fresh
  tracker starts in `Resyncing` with no baseline for the same reason.
  `on_snapshot(None, ..)` keeps the revision already in force — an unversioned
  snapshot cannot launder one away.
- `on_tick` marks `Stale { since_ns, underlying }` at
  `last_event + stale_after_ns` — the instant the silence crossed the tolerance,
  not the instant we noticed — and carries the sequence state underneath, so
  going quiet never hides a gap. A feed that never delivers goes stale from the
  first tick.
- `healthy_intervals()` counts contiguous applies since the stream last entered
  `Healthy`, so a capability layer can require a run of successes before it
  restores `HEALTHY`.
- The out-of-order buffer is bounded by the `max_buffered` constructor argument
  (`MAX_BUFFERED_DELTAS` is the usual value); overflow is
  `FeedError::BufferOverflow`, because dropping a buffered delta would hide the
  gap the buffer exists to close.

## Build

Not a member of `rust/Cargo.toml`: the empty `[workspace]` table in
`Cargo.toml` detaches it while `stock-domain` stays a path dependency.

```bash
cd rust/stock-feed
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

Dependencies: `stock-domain` (path), `serde`, `serde_json`, `sha2`, `hex`,
`thiserror`. `unwrap` / `expect` appear only in `tests/`.
