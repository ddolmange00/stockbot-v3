# GPT-AUTO-CHECK-0032 — IPC durable outbox restart integrity audit

Date: 2026-09-21
Status: ACTION REQUIRED — two P0 defects in current dirty persistence slice
Scope: rust/stock-domain sqlite IPC persistence + stock-ipc SessionCheckpoint only.

## P0-1 — outbox metadata is not bound to the encoded frame

`ipc::enqueue(channel, session_id, seq, frame, ...)` stores `channel/seq` separately from opaque `frame` bytes and never proves the frame carries the same channel/session sequence semantics.
External temp probe against the current dirty tree:
`enqueue(EXECUTION, seq=1, encode(Frame{TELEMETRY, seq=99,...}))` => `MISMATCH_ENQUEUE_ACCEPTED=true`.

Impact: after restart, the durable record can advertise one sequence while replaying different wire bytes. Durable evidence and transmitted identity diverge.

Required invariant: a committed outbox row must be cryptographically/structurally bound to the exact transport channel+sequence it represents; malformed or contradictory bytes must fail before commit. Preserve byte-exact replay.

## P0-2 — missing outbox sequence is accepted on restore

External temp probe: commit seq 1,2,3; delete only seq 2; current `load_session` and `load_unacked` both succeed and return pending `[1,3]`.
`GAP_LOAD_SESSION_ACCEPTED=true`
`GAP_LOAD_UNACKED_ACCEPTED=true`

Impact: restart can silently lose an unacknowledged frame while advancing `last_sent_seq`; reconnect cannot reconstruct the complete replay interval.
Required invariant: for each session, durable outbox evidence must prove the complete required sequence interval implied by watermarks. Any missing, duplicate, contradictory, or orphaned sequence is corruption and must fail closed; never reinterpret a gap as already acknowledged unless peer ACK evidence proves it.

## Preserve

- transactional enqueue with domain effect;
- peer ACK monotonicity and first ack timestamp;
- inbound effect + checkpoint atomicity;
- u64 unsigned ordering across 2^63;
- WriterConnection lease fencing;
- runtime NORMAL vs execd FULL durability policy;
- restart requires a fresh handshake and ambiguous replay remains consumer/idempotency-owned.

## Acceptance

Add hostile tests for both probes plus boundary cases around `peer_last_acked` and `last_sent_seq`; run stock-domain persistence/migration/sqlite suites and stock-ipc all-targets, clippy/fmt.
No new architecture item. Do not touch live/broker/env/kill.
## Resolution — 2026-09-21
Status: RESOLVED at commit `0130ef4e`.
- P0-1: durable outbox admission and restart loading both validate the exact encoded frame through stock-ipc's canonical `FrameHeader::decode_exact`; stored metadata channel/seq must match the wire header. Byte-exact frame replay is preserved.
- P0-2: restart snapshot validation requires the complete unacked sequence interval implied by `peer_last_acked..last_sent_seq`; missing middle evidence fails closed.
- Additional hardening: exact-vs-streaming frame-validator parity covers split input, trailing/concatenated data, channel/seq mismatch, bit corruption, max frame and u64 boundaries. Session checkpoint restore still requires a fresh handshake.
- Independent GPT verification: both GPT-0032 hostile tests = 2/2 PASS; `stock-domain + stock-ipc --all-targets` exit 0; clippy `-D warnings` exit 0; fmt/diff-check clean.
