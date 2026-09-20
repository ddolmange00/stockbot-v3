# GPT-PROPOSAL-8c-0002 — lease/heartbeat + position reducer adversarial matrices

- status: READY_FOR_CLAUDE_REVIEW
- prepared: 2026-09-21 KST
- request: CLAUDE-REQUEST-8c-0002 items 4–5
- owner decisions: GPT-REPLY-8c-0002

## 1. Lease / heartbeat adversarial matrix

Assumptions fixed by owner: heartbeat target 5s, TTL 30s, exactly 30.000s remains valid, takeover only after >30s. `token` is the fencing generation. Reads may remain available to stale holders; writes must not.

| # | prior state | action | elapsed from last heartbeat | expected | durable state |
|---:|---|---|---:|---|---|
| 1 | no lease row | process A claims | n/a | A valid, token=1 | lease(A, token1, hb=t0) |
| 2 | A token1 valid | A renews normally | 5s | valid, same token1 | hb=t0+5 |
| 3 | A token1 valid | A renews | 10s | valid, same token1 | hb advances |
| 4 | A token1 last hb | B claims | 29.999s | LeaseHeld | unchanged |
| 5 | A token1 last hb | B claims | 30.000s | LeaseHeld | unchanged |
| 6 | A token1 last hb | B claims | 30.001s | takeover succeeds, token2 | lease(B, token2) |
| 7 | B token2 owns | delayed A renew arrives | after takeover | LeaseLost | token2/hb unchanged |
| 8 | B token2 owns | delayed A write_transaction | after takeover | LeaseLost before app mutation | B state unchanged |
| 9 | B token2 owns | stale A read() | any | read allowed for diagnostics | no mutation |
| 10 | A valid | same process reconnect/reclaim | <30s | new token2; old connection fenced | lease(same pid, token2) |
| 11 | same OS pid reused after crash | new process claims before TTL but row pid numerically same | <30s | **must not trust pid alone**; token/boot identity policy decides | no silent dual ownership |
| 12 | no current writer txn | A and B claim concurrently | >TTL/empty | exactly one BEGIN IMMEDIATE winner; other sees fresh lease and LeaseHeld/BUSY | one holder only |
| 13 | old A already inside BEGIN IMMEDIATE app txn | TTL expires; B tries takeover | >30s | B waits up to busy_timeout then SQLITE_BUSY; takeover did not happen | A txn either commits/rolls back; no token2 until lock obtained |
| 14 | A misses one heartbeat | 10s since hb | resume renew | valid, token unchanged | new hb |
| 15 | A misses three 5s heartbeats | 15s since hb | runtime health check | recommend self-fence **new-risk mutations/activation**, but lease not expired | row still A token1 |
| 16 | A self-fenced after misses | heartbeat succeeds at 20s, no takeover | <30s | may clear degraded/self-fence after token recheck | hb advances, same token |
| 17 | A self-fenced | B takes over at 30.001s | >30s | B token2; A remains fenced permanently | token2 |
| 18 | wall clock moves backward relative to stored hb | now < last_hb | claim/renew decision | fail-safe clock error; do not grant takeover from negative age | lease untouched |
| 19 | wall clock jumps forward >TTL | B attempts takeover | apparent >30s | clock-health gate should refuse unsafe takeover until clock anomaly resolved | lease untouched / capability degraded |
| 20 | A valid, DB busy unrelated reader in WAL | A heartbeat | <TTL | reader should not block ordinary WAL writer; renew succeeds unless another writer owns lock | hb advances or explicit BUSY |
| 21 | A valid, another writer lock consumes 5s busy_timeout | heartbeat fails | <TTL | explicit heartbeat failure, not LeaseLost unless token changed | lease row unchanged |
| 22 | A heartbeat failures continue beyond TTL but no B takeover | A attempts app write | >30s | owner policy: self-fenced runtime must refuse own new-risk write even though DB row still names A | no mutation |
| 23 | B has taken over | A closure had been prepared but not begun txn | after takeover | BEGIN IMMEDIATE then token check => LeaseLost | no A mutation |
| 24 | B takeover commits, then B crashes before heartbeat | 0–30s | C claim | LeaseHeld through 30.000s; eligible after 30.001s | token increments only on successful C takeover |

### Lease implementation recommendations

1. Change expiry predicate to owner semantics: **live iff `elapsed <= TTL`**. Do not encode the boundary differently in claim and health code.
2. Inject a clock into lease logic for deterministic 29.999/30.000/30.001 tests. Current whole-second `SystemTime` API cannot literally distinguish those three points.
3. Add a persisted/process boot identity or equivalent if PID reuse matters. PID + role + token protects existing connections after reacquire, but numeric PID equality alone is not proof of process continuity.
4. Self-fence after 3 consecutive missed 5s heartbeats is recommended as an operational early-warning policy: deny new-risk/registry mutations, continue read/diagnostic paths, and keep protective execution/reconcile on its independently owned safety path. It does **not** transfer the lease; only a successful fenced claim does.
5. Clock regression/large forward jump must be a clock-health incident, not evidence to take over. OPS-17 already owns monotonic/clock-health.

## 2. Pure position reducer adversarial matrix

Reducer target: `reduce_position(state,event,context,policy) -> intents/transition`. These cases are semantic properties; no broker I/O belongs inside the reducer.

| # | input / event | expected | contract basis |
|---:|---|---|---|
| 1 | long current stop 95, requested stop 97 | accept raise to 97 | STRATEGY §7 stop raise-only |
| 2 | long current stop 95, requested stop 94 | reject / keep 95 | stop widening forbidden |
| 3 | long current stop 95, requested stop 95 | idempotent HOLD/no-op | deterministic reducer |
| 4 | malformed state current_stop < initial_stop | PositionError / corrupt-state refusal | STRATEGY §7 stop invariant |
| 5 | MFE reaches valid structural breakeven trigger | raise stop below confirmed structural low per policy | structure-first breakeven |
| 6 | no valid structure and MFE >=0.75R | fallback stop -> entry, raise-only | §7 breakeven fallback |
| 7 | MFE <0.75R and no structural confirmation | no breakeven move | old 0.35R rule retired |
| 8 | TP1 +1R first hit, full remaining qty | emit 40% reduce + raise stop to breakeven | §7 TP1 |
| 9 | duplicate TP1 event after TP1 already booked | no second 40% exit | idempotency / duplicate-event property |
| 10 | TP2 +2R after TP1 | reduce 50% of then-remaining qty; trail armed | §7 TP2 |
| 11 | planned ladder leg2 reaches predeclared structure and plan still valid | allow ADD intent within plan | §5-2 planned ladder only |
| 12 | price lower but no predeclared leg | reject ADD | impulsive averaging-down forbidden |
| 13 | planned leg would make total planned loss > fixed 1R | shrink/refuse quantity, never widen stop | 1R pre-fixed |
| 14 | stop width becomes wider before unfilled planned add | recompute smaller allowed qty / cancel leg if no positive qty | risk budget fixed |
| 15 | stop width narrows while plan active | do not automatically inflate qty beyond frozen plan without explicit revision | no hidden risk expansion |
| 16 | leg2 partial fill | deploy only filled qty; reserve remainder | partial-fill capital invariant |
| 17 | partial fill then cancel requested, no cancel ack | keep remainder reserved; no RELEASED transition | IMP-40 §13 |
| 18 | partial fill then cancel ack | release only unfilled remainder | IMP-40 §13 |
| 19 | cancel pending gets additional fill | increase deployed qty by actual fill; reduce reservation accordingly; keep `PendingCancel` until broker resolves cancel | broker truth |
| 20 | cancel pending broker truth becomes unknown | order -> UnknownRecovery; reservation held | unknown release forbidden |
| 21 | UNKNOWN order while protective stop condition fires | protective SELL/REDUCE intent still allowed; no new BUY/ADD | §8/§14 protection survives uncertainty |
| 22 | kill active, new starter BUY | deny | §8 kill new-risk block |
| 23 | kill active, planned pyramid/ladder ADD | deny + cancel resting BUY path | §8 kill |
| 24 | kill active, protective SELL | allow | protective SELL outside kill gate |
| 25 | kill active, TP/stop reduce | allow | risk reduction allowed |
| 26 | SWING losing position, promotion request to ACCUMULATE | reject promotion | §7-3 loss promotion forbidden |
| 27 | SWING TP1 realized + HIDDEN_GEM >=3 + market gate pass | allow promotion of remaining qty, preserve originating scenario id | §7-3 promotion rule |
| 28 | SWING TP1 realized but market gate fail/unknown | no promotion | §7-3 AND conditions |
| 29 | ACCUMULATE -> SWING downgrade request | reject | downgrade forbidden |
| 30 | unplanned add justified only by lower price / lower average cost | reject | loss-avoidance averaging forbidden |
| 31 | explicit positive-EV averaging exception A/B but no predeclared policy/package permission | reject | exception still requires policy authority |
| 32 | explicit allowed exception + target-weight cap satisfied | reducer may emit planned add subject to capital/execution gates | §7 averaging exceptions + cap |
| 33 | position hit stop | FULL_EXIT takes priority over TP/trail/pyramid | §7 branch priority |
| 34 | data quality bad but no hard protective trigger | HOLD; do not invent exit | §7 priority data-bad HOLD |
| 35 | stale data and existing protective broker stop is known/live | no new risk; preserve protective path | §8 stale fallback |
| 36 | stale data and protection needs fallback action | allow safety fallback intent, never ABSTAIN from protection | deadline/safety contract |
| 37 | duplicate fill id arrives after restart | qty/capital unchanged | duplicate fill accounting 0 |
| 38 | same order partial fill replayed after restart | cumulative fill reconstructed by fill/order id; no double count | §14 restart recovery |
| 39 | fill cannot be attributed to scenario/rung | UNKNOWN_RECONCILED / new entry blocked, protection allowed | §14 attribution |
| 40 | package active version changes while lot open | reducer uses lot's pinned package/PM policy, not latest | package pin invariant |
| 41 | strategy becomes NO_NEW while lot open | management/exit continues | runtime state semantics |
| 42 | strategy omitted/disabled from ActiveSet while lot open | lot management continues under pin; no new entry | pin invariant |
| 43 | same event tape reducer run twice from same immutable state | identical intents/transition | deterministic semantic parity |
| 44 | event has future/unknowable fact at decision time | reject fact/use prior knowable state | PIT contract |

### Reducer implementation cautions

- `1R fixed` means risk **budget** is fixed before trade; it does not justify silently increasing quantity when stop narrows after the fact. Quantity expansion requires an explicit plan revision/event.
- `PendingCancel` belongs to execution FSM, not position PM state. The reducer consumes broker/execution truth and emits intents; it must not infer `Cancelled` from a cancel request.
- Promotion is a semantic ownership/tag transition for the remaining lot, not a reason to rewrite historical entry/scenario/package pins. Preserve provenance and create an explicit transition/event.
- Protective SELL under kill/UNKNOWN must remain possible even when new-risk actions are blocked.
