# stock-provider — S8 E-3 provider-plane pure kernels

Deterministic `input -> output` logic that sits between a market-data provider
and the rest of the engine. **No network, no async runtime, no clock read, no
environment read**: every instant arrives as an explicit `now_ns` argument, so
live and replay run the identical code and produce the identical result.

Build: workspace member of `rust/`, edition 2024, toolchain 1.97.1.
Dependencies: `stock-domain` and `stock-data` (path), `serde`, `serde_json`,
`toml`, `sha2`, `hex`, `thiserror`.

```bash
cd rust
cargo test -p stock-provider \
  && cargo clippy -p stock-provider --all-targets -- -D warnings \
  && cargo fmt -p stock-provider --check
```

## Modules

| module | question it answers | canon | golden |
|---|---|---|---|
| `kis::fields` + `kis::frame` | what exactly did this KIS realtime line say | `plan/S8.md` §E (HOT 스트림 `H0STCNT0`·`H0NXCNT0`·`HDFSCNT0`·`H0STASP0`), GPT-PROPOSAL-0001 §5, GPT-PROPOSAL-0002 §1~§6 | `tests/golden_frame.rs` (29) |
| `quote` | is this book normal, locked, crossed, one-sided, empty or stale | `plan/DAT.md` IN-0056, `plan/impl/IMP-50-DATA.md` §12, GPT-PROPOSAL-0001 §5 | `tests/golden_quote.rs` (17) |
| `aggregate` | which bars closed, which were revised, which had no feed, which were out of session | `plan/impl/IMP-50-DATA.md` §8·§9, `plan/S8.md` §B IN-0055 | `tests/golden_aggregate.rs` (27), `tests/golden_session_parity.rs` (4) |
| `orchestrator` | which provider may be called, and what is each capability worth | `plan/DAT.md` IN-0018·IN-0046·IN-0091, `plan/impl/IMP-50-DATA.md` §3·§15·§16, `STRATEGY.md` §9, GPT-PROPOSAL-0001 §4 | `tests/golden_orchestrator.rs` (48) |

125 golden assertions in total.

## Canon this crate binds to

- `STRATEGY.md` §9 — "datum 품질 어휘 = `HEALTHY / DEGRADED / STALE / MISSING /
  UNSUPPORTED / CONFLICTED`", "`CONFLICTED` = primary/fallback provider 불일치를
  한쪽 채택으로 숨기지 않고 표시". The state type is
  `stock_domain::quality::Quality`; this crate defines no second vocabulary.
- `STRATEGY.md` §9 — "보호 청산·위험 축소는 새 데이터·LLM·coverage 실패로
  차단하지 않는다". The orchestrator therefore publishes **per-capability**
  state plus a `CapabilityClass::{NewEntry, Protection, Context}` tag, and
  deliberately has **no** `protective_paths_alive` flag.
- `plan/DAT.md` IN-0018 — "fallback 은 값이 있다고 primary 와 동등하지 않음".
  `Equivalence` is a required registry field: `EXACT` may carry the capability,
  `PARTIAL` can never restore `HEALTHY`, and a `NONE` route may not list a
  fallback at all.
- `plan/DAT.md` IN-0046 — "req/sec·concurrent·**일/월 quota**·월 비용 + budget
  priority(REQUIRED live truth > active enrichment > optional research) …
  비용 초과 예상 시 optional 부터 degrade". The daily call quota, the **monthly
  call quota** and the monthly cost cap are three separate ceilings; every
  route declares a `budget_priority`, and the ledger refuses the lower classes
  above `OPTIONAL_RESEARCH_CEILING_PCT` (70) and
  `ACTIVE_ENRICHMENT_CEILING_PCT` (90) consumption of whichever ceiling is
  furthest along.
- `plan/DAT.md` IN-0056 — "locked/crossed·zero size·stale 은 별도 quality
  state, spread 기준(mid/last) 고정·0 분모 금지".
- `plan/impl/IMP-50-DATA.md` §8 — "NO_TRADE: feed 정상, 거래 없음 / MISSING:
  feed/coverage 결손 … 같은 값으로 처리 금지".
- `plan/S8.md` §B (IN-0055) — "auction/after-hours 포함 여부 명시 … 같은 tick
  tape 에서 live 집계 ↔ replay resample 동일 finalized bar/revision". The live
  aggregator takes `stock_data::resample::{SessionPolicy, SessionContext}`
  **verbatim** and classifies with
  `stock_data::calendar::session::session_state_at`, so there is exactly one
  definition of "in session" (`tests/golden_session_parity.rs`).
- `plan/impl/IMP-50-DATA.md` §15 — `EquivalentWithinTolerance /
  MaterialConflict / Malformed`, "winner 자동 선택 금지".
- GPT-PROPOSAL-0001 §4 — the `provider x fault kind` expectation table, shipped
  as `fault_profile::default_profile()` and re-stated by hand (not copied from
  the code) in `golden_orchestrator.rs`. The hysteresis numbers (`2` for
  DART/KRX/SEC, `3` for KIS/Finnhub/yfinance) are **S8 E design defaults**, not
  provider-published guarantees; they are named constants
  (`HYSTERESIS_REFERENCE`, `HYSTERESIS_MARKET`) so the IN-0091 drill can read
  them, and `FaultProfile::from_toml`/`from_json` lets the drill swap the whole
  table without a rebuild.

## Fixtures

`tests/fixtures/feed/` is a **copy** of
`stockbot-v3-gpt/aibrain/intake/gpt auto check/samples/s8e/feed/` (GPT review
pack, 2026-09-21). The originals are never modified. Their values are
explicitly virtual; what they pin is the delimiter layout and the column order.

| file | used by |
|---|---|
| `kis_h0stcnt0_5.txt` | 5 KRX trade frames, 46 columns each |
| `kis_h0stasp0_3.txt` | 3 KRX book frames, 59 columns each: LOCKED, CROSSED, ONE_SIDED |
| `dart_date_only_disclosure.json` | copied for completeness; PIT event normalization is E-4/E-5, not this crate |
| `sec_acceptance_timestamp.json` | same |

### Four schemas, four decoders

| TR | columns | decoded as | note |
|---|---|---|---|
| `H0STCNT0` | 46 | `KisTradeFrame` | idx 21 `CCLD_DVSN` -> `TradeSide` |
| `H0NXCNT0` | 46 | `NxtTradeFrame` | same layout, idx 21 is `CNTG_CLS_CODE` — **kept as a raw string**, never aliased to the KRX enum, because no official value table exists |
| `H0STASP0` | 59 | `KisQuoteFrame` | |
| `HDFSCNT0` | 25 | `OverseasTradeFrame` | prices at the frame's own `ZDIV` scale; the legacy **26**-column form is refused as `UnsupportedSchema{schema:"HDFSCNT0-legacy-26"}` rather than index-shifted |

Dispatch is by TR id **and** observed column count. `CCLD_DVSN` accepts the
three codes the official sample documents (`1`/`3`/`5`); exhaustiveness is
**unconfirmed** (GPT-PROPOSAL-0002 §1·§9), so a fourth code fails honest with
the raw value in the message rather than widening the enum on a guess.

### How the `H0STCNT0` / `H0STASP0` column indices are established

`src/kis/fields.rs` holds the official column **names** in wire order, verified
1:1 against the `GPT-PROPOSAL-0002` transcription of
`koreainvestment/open-trading-api` (all source URLs are in that module's
docs). Every typed index in `frame.rs` is
`index_of(&TRADE_FIELDS, "STCK_PRPR")` — a `const fn`, so a mistyped or renamed
column is a **build failure**, not a silent read of the neighbouring field.

The arrays themselves are checked against the wire by four assertions in
`golden_frame.rs`:

1. lengths are 46 / 59 and no name repeats (otherwise `index_of` is ambiguous);
2. in `kis_h0stcnt0_5.txt` the set of decimal-valued columns is **exactly** the
   six ratio fields (`PRDY_CTRT`, `CTTR`, `SHNU_RATE`,
   `PRDY_VOL_VRSS_ACML_VOL_RATE`, `VOL_TNRT`,
   `PRDY_SMNS_HOUR_ACML_VOL_RATE`) — nothing else carries a `.`;
3. the only alphabetic column is `TRHT_YN` and the only `YYYYMMDD` one is
   `BSOP_DATE`;
4. a synthetic line whose `STCK_PRPR` (12345), `ASKP1` (99999) and `BIDP1`
   (54321) all differ pins the price column itself — the fixture alone cannot,
   because it quotes 005930 with `STCK_PRPR == BIDP1 == 70000`.

## Design notes worth knowing before changing this crate

- **Three clocks, not four.** A parsed frame carries `occurred / available /
  ingested` (`StreamPit`). `decision_at` has not happened yet, so
  `stock_domain::time::Pit4` is minted by
  `StreamPit::at_decision(decision_at_ns)` at decision time. Stamping the
  ingest instant as a decision instant would assert a decision never taken.
- **The calendar is not here.** `SessionClock::new(session_midnight_ns,
  ingested_at_ns)` takes the epoch instant of exchange-local midnight; mapping
  a session date to that instant is `stock-data::calendar` (S8 B).
- **Turnover is quoted at the price scale, not the size scale.** Price and
  size are different units, so their `Fixed` scales are unrelated: KRX is
  `0 x 0`, the overseas feed is `ZDIV x 0`. `LiveBar::turnover` carries the
  price scale and `LiveBar::volume` the size scale.
- **Negative is malformed, zero is padding.** A negative price or resting size
  is refused on the wire (`SignPolicy::NonNegative`). Only an exact `0` size
  means "the venue padded this slot"; a non-zero size at price `0` is refused
  rather than folded into either meaning.
- **An empty book is a quote, not an error.** `QuoteQuality::Empty` is a real
  published state (pre-open, halt). **The consumer folds `Empty` into
  capability `MISSING`** — there is no price to act on. No official capture
  proves a both-sides-zero `H0STASP0` frame exists
  (GPT-PROPOSAL-0002 §5·§9), so `Empty` is what we do **if** one arrives, not a
  claim that one does.
- **The session policy is `stock-data`'s.** `TickAggregator::new(..., rules)`
  takes `SessionPolicy` and `SessionContext` unchanged; a refused print is
  `BarEvent::OutsideSession` and a refused interval emits no bar and increments
  `TickAggregator::excluded_by_policy`, mirroring
  `stock_data::resample::Resampled::excluded_by_policy`. Nothing here re-decides
  what a trading session is.
- **Coverage is not retroactive.** `start_session(t0)` followed by a first
  signal at `t0 + 3s` leaves `[t0, t0+3s)` `MISSING` with `coverage_gap`, not a
  quiet live market.
- **Encrypted market data is refused, by policy.** The official legacy
  dispatcher shows flag `1` only on the **account execution/notice** TRs, which
  are a separate encrypted channel with a separate owner. Flag `1` on a
  market-data TR is `UNSUPPORTED_ENCRYPTED_MARKET_DATA`; this crate holds no key
  material. That is our conservative boundary, not proof KIS can never encrypt
  those TRs (GPT-PROPOSAL-0002 §6).
- **Liveness is judged in event time.** `heartbeat(event_ns, now_ns)` and every
  push carry both clocks. A delayed batch moves the ingest clock but proves
  nothing about the market, so NO_TRADE can never be forged from arrival time.
  A silence longer than the constructor's `feed_sla_ns` is an outage;
  `LiveBar::coverage_gap` flags any interval an outage overlapped, including a
  `TRADED` one.
- **`close_until` carries market time and does not touch the ingest clock**, so
  a frame delivered afterwards is *late* (revised or `LateBeyondGrace`), never
  a `ClockWentBackward`.
- **A fault only makes things worse.** `health::severity` ranks the six terms
  and `on_fault` takes `worse_of(current, outcome)`. `MISSING` and
  `UNSUPPORTED` share a rank and never overwrite each other. `CONFLICTED` is
  the top rank and no successful poll clears it — only
  `Orchestrator::clear_conflict`.
- **One call gate.** `Orchestrator::may_call(capability, priority, now_ns)`
  resolves the serving provider, applies the budget and returns a permit or the
  gate that refused. It refuses to let a caller ask for a more privileged
  budget class than the route declares.
- **Budget periods roll explicitly.** `begin_day` / `begin_month`: this crate
  owns no calendar, and forgetting to roll fails closed. `begin_month` resets
  both the monthly call counter and the monthly spend. A permit that is never
  released is swept by `expire(now_ns, ttl_ns)`, which **reports** the leak
  instead of silently freeing the slot.
- **`monthly_cost_cap` needs `cost_per_request`.** A cap with no price is
  unenforceable, so the budget carries both and validates that they share one
  scale.
- **The live delta-sequence FSM is not here.** `Healthy / GapDetected /
  Resyncing / DegradedNoSequence / Stale` (`plan/impl/IMP-50-DATA.md` §10) is
  S8 E-2. This crate only carries the two transients that block recovery
  (`RuntimeTransient::{GapDetected, Resyncing}`) on an axis separate from the
  canonical six.

## Out of scope (S8 E-4, `stock-runtime`)

KIS websocket session management: connect, approval key, subscribe/unsubscribe,
`PINGPONG`, and **reconnect backoff `1, 2, 4, 8, 16, 30s` (our policy)**.
Nothing in this crate opens a socket or reads a clock, so none of it can be
implemented here. The **account execution/notice channel** (`H0STCNI0` and
friends, envelope flag `1`, AES key from the subscription reply) is a different
decoder with a different owner and is not in this crate at all.

Also deferred: the `H0STASP0` auction sub-record
(`ANTC_CNPR`/`ANTC_CNQN`/`ANTC_VOL`). GPT-PROPOSAL-0002 §2 is explicit that it
must be retained **separately** and never projected into best bid/ask; it is
kept verbatim in `KisQuoteFrame::raw()` today and gets a typed home when a
consumer exists.
