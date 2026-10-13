//! Position management (Shadow runner S-7): the `stock-position` reducer and
//! the `STRATEGY.md` §7-1 lattice, hosted over the tick's execution facts,
//! closed trigger bars, marks, the engine clock, the kill switch and human
//! protective commands.
//!
//! Pure (`WAVE2_CONTRACT` §4): no clock, no I/O, no SQL, no `HostService`.
//! Every input is a plain value defined here, which the runner fills from the
//! host's read seam; every effect is a value the runner commits through
//! `HostService::commit_tick` — a position state with its sidecar and applied
//! cursor, a sell plan, a cancel request, a decision-tape link.
//!
//! # Lots
//!
//! A lot is opened when its entry plan is committed
//! ([`ManageRuntime::open_entry`]; `WAVE2_CONTRACT` §6 "open PositionState at
//! entry commit (qty 0, single leg)"): nothing held, the entry order working,
//! its claim `HARD_RESERVED` at the limit, the scenario's stop, and the 1R
//! budget `qty × (limit − stop)` — every share filled at the limit and stopped
//! out loses exactly 1R. Its position id is `<account>:<lot>`, the lot
//! journal's own.
//!
//! The lot is managed for its whole life by the package that decided it
//! (`plan/impl/README.md` §2): that package's `position_policy`, read by
//! `stock_strategy::policy_params` into one `StrategyParams` ([`swing_params`]
//! is the only place the two meet), and its `entry.trigger_tf`. A package the
//! runtime was not given is a lot it cannot manage (`PACKAGE_NOT_LOADED`;
//! `ORPHAN_LOT` on restore). An `ACCUMULATE` package's lots have no stop and
//! no §7-1 lattice; a `SWING` lot without a stop is a broken contract, not a
//! hold.
//!
//! # Order keys
//!
//! The reducer attributes every fill, cancel and reconciliation by an order
//! key (`STRATEGY.md` §14 "order_id 로만"). Here that key is the runtime's
//! **intent id** — the entry plan's, or the exit plan's this module issued —
//! which is one to one with the broker order and is the runtime's own order
//! key (`WorkingOrder::intent_id`); the broker's order id is kept beside it as
//! evidence. An exit is registered with the reducer when it is issued, under
//! that key, so the registry promises its shares from the moment the plan
//! exists; a sell that preflight or the broker refuses is handed back as
//! `ExitOrderCancelled` for its whole remainder, and the lot leaves `EXITING`
//! instead of keeping a full exit no broker is working. An entry refused the
//! same way is closed through the cancel-and-acknowledge pair a venue expiry
//! uses.
//!
//! # Calls
//!
//! | call | reads | feeds the reducer |
//! |---|---|---|
//! | [`ManageRuntime::open_entry`] | the committed entry plan and the scan's draft | `open_entry` |
//! | [`ManageRuntime::on_execution`] | [`ExecutionFact`]s after each lot's applied cursor | fills, cancels, rejections, lost acks, reconciliations — held back while the lot's truth is unknown or its books contradicted |
//! | [`ManageRuntime::on_bar`] | the view's closed `entry.trigger_tf` bar, the session's activity, completed bars and the runner's [`ForecastContext`] (the exit forecast) | `Clock`, then `MarketData` under the full lattice; `PyramidRequested` for a ⑥.5 add (module doc, "Pyramiding"); under a §4-1 focus watch the close moves the focus set first ("Focus") |
//! | [`ManageRuntime::on_mark`] | one price | `Clock`, then `MarketData` for ③ only, and only on a breach; a working ⑥.5 add at or below the average asked to cancel; under a §4-1 focus watch the print may enter a zone ("Focus") |
//! | [`ManageRuntime::on_clock`] | the engine clock, the instrument gates | `Clock` for a lot whose `PM_PROTECTION` deadline has passed; the resting buys it withdraws are cancel requests, not reducer events ("Withdrawals") |
//! | [`ManageRuntime::on_kill`] | the account's kill switch | `Kill` |
//! | [`ManageRuntime::on_protect`] | a human protective command | `ExitRequested`, or a partial protective sell |
//! | [`ManageRuntime::on_disclosure`] | a §7-1 ⑤ adverse DART filing usable since the lot's entry (`disclosure.rs`) | `ExitRequested{PROTECTIVE}` — protective, `AUTO`, cause `ADVERSE_DISCLOSURE` |
//! | [`ManageRuntime::on_close_confirm`] | in the KR closing-auction window, the instrument's latest print (module doc, "Early exits"); a US X-model lot's at its judgement instant ("Invalidation model") | `Clock`, `MarketData` under [`HoldPolicy`], then `ExitRequested{THESIS_INVALIDATED}` — discretionary, cause `CLOSE_CONFIRM_BREAK` (an X-model lot's `EXIT_BY_AVG_*`) |
//! | [`ManageRuntime::on_close_unprinted`] | a US X-model lot's judgement instant with no print to judge | nothing to the reducer: the day's `X_CONFIRM_NOT_READY` |
//! | [`ManageRuntime::on_main_trigger`] | the scan's trigger of a candidate with an open starter lot ("Starter lots") | `AddRequested` of the lot's `MAIN` rung, `RungDiscarded` of its planned legs |
//! | [`ManageRuntime::on_candidate_closed`] | a starter lot's candidate closed by the scan | `RungDiscarded` of every planned rung; `ExitRequested{THESIS_INVALIDATED}` when invalidated |
//!
//! # Starter lots (`STRATEGY.md` §5-2, `SWING_STARTER_LADDER_V1`)
//!
//! A lot opened from a starter ([`EntryOpening::starter`]) carries the whole
//! plan's frozen 1R — not the starter's third — and its rungs, every one
//! `PLANNED`: the `MAIN` entry at the trigger's chase limit and the `LADDER`
//! legs below on support. A planned rung is a conditional claim
//! (`PositionState::conditional_claim`): it locks no cash until its order is
//! sent, and then the lot's claim takes exactly that order's shares
//! `HARD_RESERVED` (`STRATEGY.md` §6).
//!
//! * **Legs** — on each mark ([`ManageRuntime::on_mark`], after ③): a leg the
//!   price traded through before it rested goes out at once at its own price,
//!   marketable, to fill at the better one while the price is over the lot's
//!   floor (`X` frozen at the entry, else the stop — 정민님 X10), and through
//!   the floor it is discarded, no fill invented; a
//!   leg the price came within [`LEG_ARMING_BAND_BP`] above rests at its
//!   planned price, `LIMIT` `DAY`, sized by the reducer against what the 1R
//!   has left and held to the account's free cash ([`AccountGates::cash_available`]);
//!   a leg that expires unfilled is reaped by its cancel. Only once the
//!   starter has filled; never at or below the stop. A leg the stop in force
//!   rose to (at or over its price) is folded `LADDER_UNDER_STOP` before any
//!   order and never re-armed: it can buy no positive risk. Any add of a leg
//!   the lot's books still refuse is held `ADD_REFUSED`, as a ⑥.5 add is —
//!   never a `LOT_CONTRADICTION` freeze, which would hold the protection too.
//! * **Main entry** — the candidate's trigger: sized against the 1R left
//!   after everything committed (every live leg at its worst case), under the
//!   trigger's own decision prefix; the legs below are withdrawn. Its fill
//!   moves the candidate to `ACTIVE`, its unfilled end back to `WATCH`
//!   ([`MAIN_UNFILLED`]); the starter's fill moves no candidate.
//! * **New risk** — every add stops at [`AccountGates::new_risk_block`] (kill,
//!   pause, clock, drain), the lot's kill latch, an A11 block
//!   ([`AccountGates::add_blocks`]), stale truth or market, an unusable quote:
//!   held as `NEW_RISK_BLOCKED` and friends. Protection is never judged by
//!   these.
//! * **Scenario's end** — every planned rung is discarded; an invalidated
//!   scenario also exits the lot under the discretionary gates, retried on
//!   each later price while a gate holds it.
//!
//! A setup ladder's lot (C4 · D2 · D3 on T4, `plan/impl/STR-31-setups.md` §4,
//! [`LadderOrigin::Setup`]) carries its plan the same way — the whole plan's
//! 1R and its `LADDER` legs, equal shares below the entry — but no `MAIN`:
//! its entry is the candidate's own (the first tranche, at `E`), whose first
//! fill moves the candidate to `ACTIVE` and whose unfilled end back to
//! `WATCH` ([`ENTRY_UNFILLED`]), as a single leg's. Its legs follow the rules
//! above (an X-model's also its Horizon and re-arm, "Invalidation model").
//! It is no starter lot ([`ManageMemory::is_starter`]): no trigger is its main
//! entry and it is never its candidate's starter.
//!
//! Every call takes the runtime's single `engine_delivery_seq` cursor
//! (`WAVE2_CONTRACT` §1): each reducer event and each tape link takes the next
//! number, a cursor below the highest number this runtime issued is
//! `SEQ_REGRESSION`, and one past `u64::MAX` is `SEQ_EXHAUSTED`. A call is
//! atomic: a refusal leaves every lot and the cursor as they were — and a call
//! refuses only for the caller's inputs, while what one lot's books cannot
//! take is that lot's ("Contradictions"). Its cancel requests are decided
//! once, at its end, from every order's final state ("Cancel first").
//!
//! The lattice runs on each closed bar of the package's `entry.trigger_tf`,
//! once per bar, with the close as the mark. `bars_held` counts the distinct
//! trading sessions the lot was observed in while holding, the entry's
//! session being bar 0 (the Python `seen_trading_dates` rule);
//! `trading_days_held` is `trading_days_between(entry day, today)` on the
//! calendar, the entry day being the first fill's trading day (the plan's
//! until a share is held); `high_water` takes each evaluated bar's high — the close of the
//! bar the entry filled in, whose high may predate the fill; the ATR is the
//! one frozen at the entry, and an absent one keeps every ATR-derived leg off.
//!
//! # Gates (`WAVE2_CONTRACT` §6 S-7, the adopted researcher table)
//!
//! A decision is judged before it reaches the reducer; the first gate that
//! refuses names the [`HoldReason`]. Protective = ③, the deadline fallback, a
//! human protective command and a §7-1 ⑤ adverse filing — none of which the
//! A11 entry gate or the kill switch holds back (`AGENTS.md` §2: blocking new
//! risk never blocks a protective exit); discretionary = a `MARKET` `EXIT`; reduce = a
//! `LIMIT` take-profit; raise = a stop move, which sends no order.
//!
//! | condition | protective | discretionary | reduce | raise |
//! |---|---|---|---|---|
//! | the host guard fenced the writer ([`ManageGates::writer_fenced`], the host's verdict passed in) | `on_bar`, `on_mark`, `on_clock` and `on_protect` refuse as a whole (`WRITER_FENCED`); `on_execution`, `on_kill` and `open_entry` take no gates — the host refuses the commit of what they return | ← | ← | ← |
//! | outside the manage window (KR `REGULAR` + `CLOSE_AUCTION` = 09:00–15:40, US `REGULAR`) | `SESSION_CLOSED` | ← | ← | ← |
//! | outside matching (KR after the closing auction ends at 15:30) | `SESSION_CLOSED`, the breach arms nothing; a deadline already armed stays pending for the next open | `SESSION_CLOSED` | `SESSION_CLOSED` | passes |
//! | lot frozen on a `LOT_CONTRADICTION` ("Contradictions") | `LOT_CONTRADICTION`, nothing evaluated, no deadline armed — a human's lot | ← | ← | ← |
//! | lot in `UNKNOWN_RECOVERY` | `UNKNOWN_RECOVERY`, lattice not evaluated | ← | ← | ← |
//! | lot `EXITING` | lattice not evaluated, nothing recorded | ← | ← | ← |
//! | bar or mark quality not `HEALTHY`/`DEGRADED` | `DATA_NOT_ACTIONABLE`; a `STALE` breach arms the deadline, `CONFLICTED`/`UNSUPPORTED`/`MISSING` data arms nothing | ← | ← | ← |
//! | host draining | passes | `DRAINING` | `DRAINING` | passes |
//! | broker truth not `MATCHED` and valid | passes | `TRUTH_NOT_FRESH` | `TRUTH_NOT_FRESH` | passes |
//! | market event unknown or ≥ 30 min old | passes | `STALE_ESCALATION` | `STALE_ESCALATION` | passes |
//! | quote absent | passes (a protective `MARKET` sell) | `QUOTE_UNUSABLE` | passes (a `LIMIT` needs none) | passes |
//! | quote stale or unhealthy | passes | `QUOTE_UNUSABLE` | `QUOTE_UNUSABLE` | passes |
//! | another sell of the account and instrument working | `EXIT_WORKING`, resting take-profits asked to cancel first | `EXIT_WORKING` | `EXIT_WORKING` | passes |
//! | a protective sell was refused and its backoff runs | `REISSUE_BACKOFF` (the refusal as detail) | passes | passes | passes |
//! | a protective sell issued under a lock ([`ProtectionLock`]: a halt, a VI single-price call, a KR mark at the 하한가) was refused | `FAILED_TO_EXECUTE_PROTECTION` recorded once (`<lock>: <refusal>`), no fill invented; issued again on the first decision the lock has cleared (IN-0064) | passes | passes | passes |
//! | the lot holds more than the durable lot ledger | cut to the ledger's quantity; none there: held — `LEDGER_BEHIND` escalated once | `LEDGER_BEHIND` | `LEDGER_BEHIND` when the take-profit exceeds the ledger | passes |
//! | `ACCUMULATE` lot | `NO_STOP_ACCUMULATE` | ← | ← | ← |
//!
//! The kill switch refuses no exit: it asks the lot's working buys to cancel
//! ([`ManageRuntime::on_kill`]). A market 15 min old stops new risk, not exits
//! (`STRATEGY.md` §8). A hold is recorded once per lot, cause and reason
//! ([`ManageOutput::Held`]); the same hold again records nothing. An
//! escalation (`LEDGER_BEHIND`, `RECONCILE_UNREPRESENTABLE`,
//! `LOT_CONTRADICTION`) is recorded once per episode, until its condition is
//! seen to end.
//!
//! # Durable ledger
//!
//! The host admits a sell only up to the lot's quantity in the durable lot
//! ledger (`open_positions`, built from `execution_lot_events` of settled
//! fills; `execution/runtime.rs` sell admission). The runner passes it per lot
//! ([`AccountGates::ledger_qty`]); a lot whose book is ahead of it — shares only a
//! reconciliation counted — escalates `LEDGER_BEHIND` once per episode, sells
//! protectively no more than the ledger holds, and holds a discretionary exit
//! or a take-profit the ledger cannot cover. A lot the ledger does not list
//! has nothing the host will let it sell.
//!
//! # Re-issue backoff
//!
//! A protective sell refused before any venue worked it (`PREFLIGHT_DENIED`,
//! `REJECTED`) is not issued again on the next price: the lot waits
//! [`REISSUE_BACKOFF_BASE_MS`], doubled per refusal in a row, up to
//! [`REISSUE_BACKOFF_CAP_MS`], held as `REISSUE_BACKOFF` with the refusal as
//! detail. A breach seen meanwhile arms the deadline, whose fallback issues
//! the sell as soon as the wait is over. The wait ends early when what the
//! refusal may have been about has changed — another trading day, broker truth
//! restored, a halt lifted, the lock a protective sell went out under cleared
//! (a VI single-price call ended, the mark off the 하한가; `plan/LIVE.md`
//! IN-0064) — and a fill ends it. A protective sell refused under such a lock
//! records `FAILED_TO_EXECUTE_PROTECTION` once, the lock and the refusal as
//! detail: the protection could not physically execute, and nothing pretends
//! it did.
//!
//! One refusal is about the lot itself, not the venue: preflight's
//! `STALE_POSITION_REVISION`, a whole protective sell decided on a lot
//! revision that a fill of the same instant had already moved (a resting
//! rung filled as the price fell through it to the stop). Its cause is gone
//! once the runner has read the fill, which execd ordered before the
//! refusal, so it is not waited out: the first such refusal in a row arms a
//! re-issue that the next [`ManageRuntime::on_clock`] answers with the whole
//! lot's `ExitRequested{PROTECTIVE}` under the refused sell's cause — no new
//! price needed — on the account's revisions as read for that call, under
//! the protective gates. One that repeats is issued again the same way
//! after the backoff, each repeat escalated once when it comes in
//! (`REISSUE_BACKOFF`, the count as detail; the holds while that backoff
//! runs record nothing more): a protective sell refused in a loop is never
//! silent, and never reported twice. Stale refusals count in a row on the
//! same trading day whatever broker truth said when each sell went out, and
//! restored truth does not end their wait: every execution event sets the
//! instrument's truth back to `RECOVERING` until its reconcile
//! (`execution/driver.rs`), and a reconcile does not answer a stale
//! revision.
//!
//! # Unknown broker truth
//!
//! While a lot is in `UNKNOWN_RECOVERY` the reducer refuses its fills,
//! cancellations and refusals, and one refused fact would refuse every later
//! call. Such facts are held back in the sidecar, in arrival order, with the
//! applied cursor moving past them. A reconciliation of one of the lot's
//! orders drops that order's held facts — its answer states the order later
//! than they do — applies the truth, and, once the lot has left
//! `UNKNOWN_RECOVERY`, applies the rest in order. execd follows each
//! `ReconcileResolved` with every observed fill as a named `Fill`
//! (`service/durable/chain.rs`): one this lot applied already is skipped, one
//! that closes the name of shares the answer counted without it is held by the
//! reducer and promoted by restating the same answer, and one for a lot that
//! has closed is recorded only. An answer that leaves the lot unknown is
//! escalated `RECONCILE_UNREPRESENTABLE`.
//!
//! # Contradictions
//!
//! A call refuses as a whole only for the caller's inputs and the sequence
//! every lot shares. `on_execution`: a fact whose account, instrument or side
//! is not its order's, an index this module broke, an exhausted sequence. A
//! decision call (`on_bar`, `on_mark`, `on_clock`, `on_kill`, `on_protect`):
//! before any lot is touched, a fenced writer, a sequence below the one
//! issued, a view of another instant, a calendar of another market, and a bar
//! or a mark at an instant before the engine clock of a lot it decides about
//! (`INSTANT_REGRESSION`: the runner's clock went back); where a lot's
//! decision first reads them, gates without the lot's account or position
//! revision, a bar store without its trigger timeframe, the account's free
//! cash off its money scale (`SCALE_MISMATCH`); an exhausted sequence.
//!
//! Anything else one lot's books cannot take is that lot's alone: a fact the
//! reducer refuses, shares moving after the lot closed (a raced fill of a
//! cancelled remainder), a closed lot's record the broker contradicts; a
//! decision the reducer refuses, one about a lot its package's contract
//! cannot produce, or one that reads a price off the grid it has to be on —
//! the lot's own prices or a sell's limit off the account's money scale, its
//! instrument's bar, swing level, mark or print off the lot's price grid
//! (`LOT_SCALE_MISMATCH`), so one lot's grid never holds back another lot's
//! protective exit. The lot, the lots its decision touched (the account's
//! other lots of the instrument, whose resting take-profits a protective
//! decision asks to cancel) and the call's outputs, links and sequence stay as
//! they were before it; a fact's applied cursor moves past it; the lot is
//! frozen and escalated `LOT_CONTRADICTION` once, with the fact or the
//! decision and the refusal as detail; and every other lot proceeds — its
//! decisions, protective ones first of all, come out of the same call. A
//! frozen lot's books take nothing but truth: later facts are held back as
//! for unknown truth, and every decision about it is held — protection
//! included, because a lot whose books this module cannot trust is a human's
//! to resolve, not this module's to sell. A kill still asks its working buys
//! to cancel, in the call that froze the lot too; the reducer's latch follows
//! once the freeze lifts. A reconciliation its books take — or, for a closed
//! lot, one that states its own record — lifts the freeze and applies what was
//! held back.
//!
//! # Cancel first, one sell at a time
//!
//! The durable layer admits one working sell per account and instrument
//! ("pending sell must settle before replacement"), so sells are serialized.
//! A protective decision that finds another sell working asks every resting
//! `LIMIT` take-profit of that instrument to cancel
//! ([`CancelReason::ProtectCancelFirst`]), holds with `EXIT_WORKING`, and fires
//! on the next price, bar or clock after the broker answered — two lots that
//! breach together exit one after the other. A passed `PM_PROTECTION`
//! deadline is not fed to the reducer while a sell is working, because its
//! fallback sells the whole lot, which the registry cannot take beside the
//! working sell; it waits under the same hold.
//!
//! A cancel is wanted where the decision is made and sent at the end of the
//! call, once, from each order's final state: only for an order the venue
//! holds (`SUBMITTED`/`ACK`/`PARTIAL`), and one attempt at a time. One wanted
//! earlier goes when the order reaches the venue; one the venue refused
//! (`CANCEL_REJECTED`, the order working again) is asked again — the host
//! numbers it as the order's next attempt, so a refused cancel under a
//! take-profit does not stall the protective exit behind it. An order a later
//! fact of the same call filled or ended takes no cancel: the host refuses a
//! whole tick that cancels an order no venue works. A cancel left unanswered
//! is the host's to re-drive.
//!
//! # Tape links (`golden_decision_tape.v2`, `WAVE2_CONTRACT` §2)
//!
//! | link | item id | parent | `after` | `priority_class` |
//! |---|---|---|---|---|
//! | `ENTRY_PM_INTENT` | `pm:<lot>:<cause>:<decision_at_ns>` | the entry's `SCENARIO_REVISION` link | the lot's latest `POSITION_MUTATION` link | P2 (P0 for a human command) |
//! | `ORDER_INTENT` | the exit intent id (the PM item id) | the PM link | – | P1 |
//! | `FILL` | the fill id | the intent's `ORDER_INTENT` link (the entry's is the planner's) | – | P1 |
//! | `POSITION_MUTATION` | `<position_id>@<fill_id>` | the `FILL` link | – | P2 |
//! | `OUTCOME` | `<position_id>` | the lot's last `POSITION_MUTATION` link | – | P2 |
//!
//! A stop raise is a PM link with no order under it. A PM link names the facts
//! its decision read (the trigger bar and the swing-low fact, the mark, the
//! breach that armed the deadline; a human command reads none); a `FILL` names
//! the execution event id. The fingerprint is `decision_semantic_fingerprint.v1(
//! package ABI, digest)`, the digest framing the position, the cause and the
//! facts read — or, for the execution links, the position, the event and the
//! fill. An exit plan's decision is the entry's `CANDIDATE_TRANSITION` and
//! `SCENARIO_REVISION` items and the new `ENTRY_PM_INTENT`, its facts the
//! entry's read set and the PM decision's: the prefix `ExecutionPlan::order`
//! accepts. Shares that arrived only by reconciliation carry no mutation link.
//!
//! # Plans
//!
//! One `SELL` per decision, one intent, one lot: `intent_revision` 1, the
//! account's revision and the lot's durable position revision from the gates,
//! purpose = the reducer intent's own purpose (never re-decided here; a human
//! partial reduce is the one plan built here: `PROTECTIVE_EXIT`, registered
//! `REDUCE`), `DAY`, a full exit `MARKET`, a take-profit `LIMIT` at the
//! lattice's tick-aligned level, fee budget 0, reservation price = the limit,
//! else the lot's mark, else its cost (a sell reserves nothing). Every plan
//! passes `ExecutionPlan::order` before it is returned (`WAVE2_CONTRACT` §3).
//!
//! # Restart
//!
//! [`ManageRuntime::snapshot`] is one [`LotSnapshot`] per lot — the
//! `position_state` row: state JSON, the [`ManageMemory`] sidecar, the applied
//! cursor — and the issued sequence high-water mark.
//! [`ManageRuntime::restore`] rebuilds the same runtime from it, so a restarted
//! runner issues the same decisions, plans, intent ids and sequence numbers as
//! one that never stopped. A closed lot is history and restores without its
//! package; an open one whose package is not loaded is `ORPHAN_LOT`.
//!
//! # Runner obligations
//!
//! * Every call's batch is committed in one `commit_tick`, or not at all: after
//!   a refused or fenced commit the runner restores this runtime (and the
//!   scan's) from `runner_state` before the next tick, because a call's
//!   changes — a cancel marked sent, a hold recorded, the sequence it issued —
//!   are already in this runtime and would outlive the commit that refused
//!   them.
//! * [`AccountGates::position_revisions`] and [`AccountGates::ledger_qty`]
//!   come from the same `open_positions` read, in the same snapshot as the
//!   execution facts `on_execution` applied in that tick.
//! * A human protective handoff is presented on every tick until it resolves.
//! * `on_clock` runs on every tick, so a pending deadline fires at the next
//!   open without waiting for a price.
//! * `on_kill` is called with the switch's state on every tick (it acts only
//!   on lots whose latch differs), so a lot frozen when the switch moved takes
//!   the latch once its freeze lifts.
//! * Decision instants never go back: a bar or a mark at an instant before
//!   the engine clock of a lot it decides about is refused whole
//!   (`INSTANT_REGRESSION`) and freezes nothing.
//! * A `LOT_CONTRADICTION` is a human's: it is surfaced once, and the lot
//!   holds every decision until a reconciliation lifts it.
//!
//! # Exit forecast
//!
//! Each bar decision reads the multi-axis exit forecast
//! (`stock_position::policies::forecast`, the port of
//! `exit_forecast.compute_exit_forecast`) — its lean drives ③.42 역신호, the ⑥
//! defer and the ⑥.5 conviction gate. It is produced here from what the
//! decision instant knows:
//!
//! | input | from | absent when |
//! |---|---|---|
//! | price | the closed trigger bar's close | – |
//! | VWAP | `SESSION.ACTIVITY` `session_turnover / session_volume` of the current session | the fact is not `HEALTHY` (a `DEGRADED` total misses bars), another session's, or from after the instant |
//! | day high/low | the session's completed trigger bars | none completed yet today |
//! | structure level | `entry_structure_lo`, frozen when the lot opens: the scenario's `structure_floor` (the swing factory's stop floor — the support zone's low, else the breakout level; the legacy `structure_lo = _structure_stop`), kept only below the entry's limit (the legacy `< entry_px` guard); persisted in the sidecar | the scenario states none (an injected one without it, one attached before the field existed), or it is at or above the limit |
//! | RSI | Wilder RSI(14) of the completed daily closes of the 80 calendar days before today (the legacy indicator feed's window) | fewer than 15 closes, or the newest older than 6 days |
//! | RVOL | `SESSION.ACTIVITY` `tick_rvol` | the fact may not be decided on |
//! | bars held, entry, R, high water | the lot | – |
//! | regime | [`ForecastContext::regime`]: the KR manage regime over the market benchmark's completed daily bars (`forecast_inputs.rs`, the legacy `KospiRegimeFeed` → `effective_manage_regime`) | US (no defined regime); the benchmark's window short or stale |
//! | sector strength | [`ForecastContext::sector_strength`]: the §3-3 grade's sector rank, normalised (`forecast_inputs.rs`) | unranked, or no cross-section |
//! | anticipatory streak | `below_streak` in the sidecar: bar decisions in a row whose close was under the frozen level (§7-1 ① 연속 관측, confirm 3 — the package's count under `SWING_PM_V2`, whose closes count only inside the `X` focus zone, "Focus"), the decision reading the streak before its own close; counted on actionable bars in the manage window | no frozen level |
//! | positive catalyst, news velocity | **none** — `STRATEGY.md` §9: DART 촉매 CONFIRMATORY (weight 0 until [U]), 뉴스 CONTEXT_ONLY | always |
//!
//! The LLM interpretation channel of the Python is not an input at all
//! (`AGENTS.md` §3). With fewer than two of structure/momentum/volume the lean
//! is `HOLD` (the Python's `min_axes_for_action`). The lean only moves
//! judgements: ③.42 is a discretionary exit judged by the exit gates alone
//! (never by kill, A11 or VI, which hold new risk), and an `ADD` lean is one
//! condition of ⑥.5, which still passes every gate of new risk below.
//!
//! # Early exits (`STRATEGY.md` §7-1 조기청산 ① · ③, US 관리 target)
//!
//! Two of the six early exits live outside the lattice, as they did in the
//! Python (`order_loop` ran ① after the manage pass; `observe_loop` swept ③
//! before it), and both judge the structural level frozen at the entry
//! (`entry_structure_lo`, "Exit forecast"); a lot without one has neither.
//! So does the US book's own rung on the scenario target frozen at the entry
//! (`target_at_entry`). All three are discretionary `MARKET` exits of the
//! whole lot (`ExitRequested{THESIS_INVALIDATED}`; the target's
//! `{TAKE_PROFIT}`) under the discretionary column of the gates — never held
//! by kill, A11 or VI, which hold new risk only.
//!
//! | rule | when | fires | legacy |
//! |---|---|---|---|
//! | US 계획 target 도달 (`TARGET_REACHED`) | on a US bar decision whose lattice did not hit the stop (③ first), before everything else it decides | the decidable close ≥ the target; a scenario without one (the S04 factory's `target = NONE`) never | `UsShadowBook._manage_one` step 2 (`last >= target`, filled there at the target; a `MARKET` sell here) |
//! | ① 선제손절 (`ANTICIPATORY_STOP`) | on a bar decision whose lattice sent nothing but a raise or an add | the decision's own close is the [`ANTICIPATORY_CONFIRM_POLLS`]th or later in a row under the level (`below_streak`, counted as above) ∧ the session's `tick_rvol` — decidable — ≥ [`ANTICIPATORY_RVOL_MIN`]; an unknown RVOL holds | `anticipatory_exit.evaluate_anticipatory_exit` (`AnticipatoryParams` 3 · 1.5) |
//! | ③ 종가확정 이탈 (`CLOSE_CONFIRM_BREAK`; a `SWING_PM_V3` lot's is the `X` confirmation, "Invalidation model") | every tick of the KR closing-auction window — the dated closing call auction up to its completion, 15:20–15:30 on a regular day, while orders match — on the instrument's latest print of the same trading day ([`ManageRuntime::on_close_confirm`]) | `print < level × (1 − 0.5 %)`, the legacy `decide_support_lost` in `f64` | `close_confirm_break.close_confirm_window_due` + `decide_support_lost(…, CloseConfirmParams.break_buffer_pct)` |
//!
//! ③ is the legacy's closing judgement on the last continuous-session price
//! (no trade prints during the KR call auction): its `MARKET` sell goes into
//! the auction and fills at the close. A lot that holds nothing yet withdraws
//! its working entry instead — the legacy reaped a pending entry whose frozen
//! level broke at the close — which no order gate holds. The US has neither a
//! closing-auction window nor a rule for one in `STRATEGY.md`: ③ is KR only.
//!
//! ①'s observation is a closed trigger bar, not the legacy's 5-second KIS
//! poll: the runner has no polls, and `below_streak` already counts closes for
//! the forecast. Under `SWING_PM_V1` three closes of any distance below the
//! level confirm, the literals [`ANTICIPATORY_CONFIRM_POLLS`] ·
//! [`ANTICIPATORY_RVOL_MIN`]. Under `SWING_PM_V2` (`STRATEGY.md` §4-1, owner
//! decision K) the package declares the unit (= `entry.trigger_tf`), the count
//! and the RVOL floor, and ① counts and is judged only on closes inside the
//! `X` focus zone ("Focus").
//!
//! # Focus (`STRATEGY.md` §4-1 집중관찰 구간, `SWING_PM_V2`)
//!
//! Normally a lot is watched as before: every print for ③ against the stop in
//! force, the lattice on each closed trigger bar. Around each level — `H` (the
//! stop in force), `X` (the entry-frozen structure level), every planned or
//! working ladder leg, the take-profit rung still ahead, a starter lot's
//! planned main entry as its trigger — lies a zone of `± focus_band_atr ×` the
//! entry ATR (`stock_position::policies::focus`). A print inside one enters it
//! (`FOCUS_ENTER`, [`ManageOutput::Focus`]); only a closed trigger bar's close
//! outside it leaves it (`FOCUS_EXIT`), so a print bouncing over a band edge
//! records nothing. The zones a lot is in persist in its sidecar
//! ([`FocusMark`]) and come back on restore. Focus trades nothing: it sends no
//! order, moves no stop and never holds ③, which reads every print whatever
//! the focus. Its one consumer today is ①: inside the `X` zone the closes
//! below `X` count, any other close resets the streak, and ① is judged only on
//! a close in that zone. A lot without an entry ATR has no zone — and so no ①.
//! The judgement §4-1 assigns to the other kinds (a leg: ready to fill; a
//! take-profit or trigger: breakout or rejection) defines no rule yet, so
//! their zones are recorded and change no decision. `X` and `H` are today's
//! structure level and stop; the §4-1 invalidation model (PLAN STR-27) gives
//! them their own producers and keeps these slots.
//!
//! # Invalidation model (`STRATEGY.md` §4-1, `SWING_PM_V3`, PLAN STR-27)
//!
//! A `SWING_PM_V3` lot was opened on a `SWING_SCENARIO_FACTORY_V2` scenario:
//! its stop is the hard stop `H = X − cushion` and its frozen structure level
//! (`entry_structure_lo`) the invalidation line `X`; every tranche of its plan
//! was sized so that all of them filled and stopped at `H` lose at most 1R
//! (`plan.rs` "§4-1 invalidation model"). What changes against the lots
//! before it:
//!
//! | rule | behaviour |
//! |---|---|
//! | `H` intraday | unchanged ③: any print at or under the stop in force is the protective exit — no kill, A11 or VI gate holds it |
//! | `X` on the close | replaces §7-1 ③ 종가확정 이탈: in the KR closing-auction window the latest print is judged against `X × (1 − invalidation_confirm_buffer_bps)` once per trading day (the latest judgement of the day counts) — in the US at one fixed instant, below; `invalidation_confirm_bars` such days in a row confirm the break ([`XConfirm`]) |
//! | EXIT_BY_AVG | the confirmed break decides the whole lot's exit by the print against the lot's average ([`exit_by_avg`]): under it `EXIT_BY_AVG_STOP_LOSS` (reason `THESIS_INVALIDATED`), at or above it `EXIT_BY_AVG_TAKE_PROFIT` (reason `TAKE_PROFIT`); a discretionary `MARKET` sell into the call, never held by kill, A11 or VI. Held by another gate it stays decided (`x_exit` in the sidecar) and every later print tries it again; a lot holding nothing yet withdraws its entry |
//! | indicators | never invalidate: ③.42 still needs a close under `X`, ① still runs in `X`'s focus zone only, and no leg is refused for them |
//! | main entry | the legs stay (no `MAIN_WITHDRAWS_LEGS`) — the plan was sized for every tranche at once |
//! | legs | live to the scenario's Horizon (frozen at the entry, `ladder_horizon_ns`); past it the planned legs are discarded. A leg whose `DAY` order the venue ended unfilled (`REAPED`, nothing bought, `CANCELLED` with no cancel asked here) is re-armed on a later trading day at the same price and size (`RungRearmed`, cause `LADDER_REARM`) while no EXIT_BY_AVG is decided and the kill latch is clear; the gap rule then judges it as any planned leg. A leg a kill, a pyramid arm or an exit withdrew is not re-armed |
//! | time-stop | the sessions after the entry's in which a ladder leg waited are left out of ⑧'s `bars_held` (`ladder_wait_sessions`) |
//!
//! The closing-auction window follows a VI-extended close: for
//! [`CLOSE_VI_EXTENSION_MINUTES`] after the dated completion the judgement —
//! and the sell's matching — goes on for an instrument whose VI single-price
//! call is in force (`ViState::Active`, the collector's 10-second poll).
//!
//! A US X-model lot's close is judged once a trading day at a fixed instant,
//! the regular session's dated completion less
//! [`US_CLOSE_JUDGEMENT_LEAD_MINUTES`] — 15:55 ET, 12:55 ET on an early close
//! (`STRATEGY.md` §4-1 판정 시점 근사): the runner's first tick at or after it
//! reads the latest print known then, and no later print of the day is judged
//! — a dip before the instant that recovered by it, or one after it, decides
//! nothing. A confirmed break sells in the minutes left, as above. With no
//! print to read at the instant (none, an earlier day's, one no decision may
//! read) the day is `X_CONFIRM_NOT_READY` ([`ManageMemory::x_not_ready`],
//! an `INVALIDATION_JUDGEMENT` hold with that evidence), never a silent pass.
//! The older pins judge no US close (§7-1 ③ is KR's).
//!
//! # Pyramiding (⑥.5, `STRATEGY.md` §7-1 불타기)
//!
//! The numbers below are §7-1's literals, which a `SWING_PM_V1` package
//! manages by; a `SWING_PM_V2` package declares them (`pyramid_arm_mfe_r`,
//! `pyramid_max_adds` ≤ the reducer's 3, `pyramid_size_ratio`,
//! `pyramid_conviction_min` — the forecast's `ADD` threshold, which the ⑥
//! defer reads too, as the Python's `add_thr` did; `STRATEGY.md` §4-1 J).
//! The walk proposes an add on a bar whose close is a new high above every
//! earlier mark, at `MFE ≥ 1.0R` measured at that close, on an `ADD` lean
//! (score ≥ 1.2), with fewer than three adds bought or live, sized
//! `floor(previous leg × 0.5)` — the first leg's base being every share the
//! entry and the plan's rungs bought — and only when the stop it brings
//! (`max(stop, tick_ceil(ceil((cost' − 1R)/qty')))`, on the market's tick grid
//! rounded up, as the reducer raises it) stays below the new average. KR
//! only: the US book runs the grid with ⑥.5 off (§7-1 US 관리). The add then
//! passes, in order: the manage window and actionable data; no sell working
//! on the instrument; the new-risk gates of every add ([`add_gate`]: kill,
//! pause, clock, drain, A11, stale truth, a market ≥ 15 min old, an unusable
//! quote, and the instrument's VI state clear past the 60 s resume hold —
//! [`ViState`], read from the collector's polled `vi_state` (`vi.rs`
//! `LakeVi`); an unknown state holds it, `VI_UNKNOWN`); the `REGULAR`
//! session with at least [`ADD_CLOSE_LEAD_NS`] of it left (no add rests into
//! the KR closing call auction); a top of book — its spread recorded on the
//! add's link (`spread_bp`, `spread_above_cap` over the entry's 50 bp), never a
//! hold (정민님 결정 h, 2026-10-13); no add of the lot still live (the idempotent
//! marker — the rung and its order in the lot's books, committed with the
//! order in one tick); 1 % of ADV when known (`adv_absent` on the tape
//! otherwise, as for an entry) and the per-instrument notional cap (30 % of
//! the capital base — a ladder profile lot's own profile cap instead, C3
//! 30 %, 정민님 X6 — what the instrument already commits counted); the
//! account's free cash with the fee budget, **after every buy any call of the
//! same decision instant reserved** (`TickCash` — one runner tick's calls
//! share the cash read once per tick, so two adds of one bar cannot together
//! pass it and have the host refuse the tick, its exits with it). Only
//! then is the plan withdrawn — planned main entry and ladder legs written
//! off, resting ones and a still-working entry asked to cancel; while any is
//! live the add waits (`PLAN_WITHDRAWING`) — and the add goes out as a `LIMIT`
//! `BUY` `DAY` at the close, through `PositionEvent::PyramidRequested`: the
//! reducer validates it again and records the `PYRAMID` rung with its order,
//! the claim takes the order's shares `HARD_RESERVED`, and every fill of it
//! raises the stop to `new_avg − 1R/new_qty` rounded up onto the tick grid. A
//! refusal there — the gates mirror every check, so a defect — is held
//! `ADD_REFUSED` with the refusal as evidence, never a `LOT_CONTRADICTION`
//! freeze that would hold the lot's protection too — and so is an add whose
//! limit is off the account's money scale. Restart attribution is the
//! rung's order id, as for every rung. The add's PM link carries
//! `projected_stop_full_fill` — the stop if the whole order fills at its
//! limit; each fill's `POSITION_MUTATION` link carries the `stop_after` it
//! actually left.
//!
//! A working add whose price falls to or below the lot's average is asked to
//! cancel on the next mark (`ADD_OUT_OF_PROFIT`); on every clock it is
//! withdrawn [`ADD_CLOSE_LEAD_NS`] before the regular session ends
//! (`ADD_WINDOW_CLOSED`) and whenever the instrument's VI state is not clear
//! (`ADD_VI_HALT`) — a single-price call could fill it at one price below the
//! average with no print in between; a full exit withdraws it as every working
//! buy. Once an add's shares arrive, the lot's management R
//! re-anchors at the stop those fills left (`risk_anchor`, the Python
//! `_grow_pyramid_position`'s `initial_stop = new_stop`); the reducer's
//! `initial_stop` — the entry's, which the surfaces and attribution read — is
//! not moved.
//!
//! # Withdrawals ([`ManageRuntime::on_clock`])
//!
//! Every clock asks the venue to cancel the resting buys that may no longer
//! wait, each under its [`CancelReason`] (a cancel request, nothing to the
//! reducer; the order's end then comes back as an execution fact):
//!
//! | resting buy | withdrawn when | reason |
//! |---|---|---|
//! | a ⑥.5 add | [`ADD_CLOSE_LEAD_NS`] before the regular session ends; the VI state not clear ("Pyramiding") | `ADD_WINDOW_CLOSED`, `ADD_VI_HALT` |
//! | the lot's own entry (a single entry, a starter, a setup ladder's first tranche), the main entry | [`ADD_CLOSE_LEAD_NS`] before the regular session ends — resting into the KR closing call auction it would fill at the call's single price, an entry in the call (review C2); while a VI single-price call is in force — not its resume minute nor an unknown state, which hold new sends only (review C3); the unfilled end returns the candidate to `WATCH` | `ENTRY_WINDOW_CLOSED`, `ENTRY_VI_HALT` |
//! | a trigger entry — the lot's own entry whose limit chases above `E`, a starter's main entry | [`ENTRY_UNFILLED_CANCEL_NS`] after it was sent, what is still unfilled (STR-32 WP8: a marketable limit that did not fill at its trigger is not left to fill on a later dip the trigger never confirmed; a partial fill keeps its shares, the lot is what filled) | `ENTRY_UNFILLED_CANCELLED` |
//! | a ladder leg | [`ADD_CLOSE_LEAD_NS`] before the regular session ends — the closing call's single price can lie below `X` (`STRATEGY.md` §4-1 "X 아래 체결 없음"); an X-model leg is re-armed the next session as a `DAY` expiry is (`rearm_legs`), a starter lot's leg ends as at its expiry | `LEG_WINDOW_CLOSED` |
//! | a ladder leg, the main entry, a ⑥.5 add | a 감자·유증 filing since the lot's entry ([`InstrumentGates::warn_freeze`], `STRATEGY.md` §4-1 약화 · §7-1c "불타기 동결"; the runner's add block holds every new send meanwhile, and no leg is re-armed) | `DISCLOSURE_WARN_FREEZE` |
//!
//! A leg resting into a VI call is not withdrawn: nothing would re-arm it the
//! same session, and losing the leg for the day was judged the larger cost —
//! a known risk (lead 46, 2026-10-13).
//!
//! Nor does a buy of a lot go out in that last minute or after it — every
//! planned add holds `SESSION_CLOSED` there ([`add_gate`]). The planner's own
//! entries (`plan.rs` gate 3) still go out in the whole `REGULAR` session; one
//! sent in its last minute is withdrawn by the next clock.
//!
//! The lot's own entry is not a new leg: a warn filing does not refuse a
//! first entry (A11 blocks the block five only), so withdrawing it would
//! only fire the candidate again.
//!
//! # Not decided here
//!
//! `ACCUMULATE` management and entries (`STRATEGY.md` §7-2); ⑥.6 re-scenario
//! (NOT_READY, `stock_position::RESCENARIO_NOT_READY`);
//! promotion; a correction of a trigger bar already evaluated; reconciling an
//! order of a starter lot that bought new shares while another of its buy
//! orders had bought — the broker's average is that order's, not the lot's,
//! so such an answer is escalated `RECONCILE_UNREPRESENTABLE` rather than
//! priced.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_data::bar::Bar;
use stock_data::bar::to_f64;
use stock_data::calendar::{
    MarketCalendar, SessionState, local_datetime, local_minute, market_tz, trading_days_between,
};
use stock_data::indicators::{ema_series, wilder_atr};
use stock_data::intraday::session_elapsed_fraction;
use stock_data::quant::limit_reaper::decide_support_lost;
use stock_data::resample::session_interval;
use stock_data::structure::SwingKind;
use stock_data::structure::market_structure::fractal_pivots;
use stock_domain::abi::SemanticAbiV1;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::candidate::CandidateId;
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey, Pit4};
use stock_execution::{
    AccountKey, DenyReason, ENTRY_BLOCK_TIER_NS, ESCALATE_TIER_NS, IntentId, LotId, OrderEvent,
    OrderSession, PreflightQuote, PriceBand, StrategyId, StrategyIntent, TimeInForce,
};

use super::extended_tape::ExtendedObservation;
use crate::execution::extended_hours::ExtendedWindow;
use stock_position::policies::focus::{
    self as focus_kernel, FocusEvent, FocusLevel, LevelKind, NextTakeProfit, Observation,
};
use stock_position::policies::forecast::{
    ExitForecastParams, ForecastInputs, compute_exit_forecast,
};
use stock_position::policies::ladder::{LadderAddFacts, LadderFacts, LadderParams, PlaybookStop};
use stock_position::policies::pyramid::PyramidParams;
use stock_position::policies::{Fired, align_stop};
use stock_position::{
    BrokerTruth, EntryOpen, ExitReason, FillId, ForecastLean, HoldPolicy, KillState,
    LadderQuantities, LadderRung, LadderStage, ManageFacts, ManageFactsInput, OrderId,
    PlannedLadder, PolicyContext, PositionError, PositionEvent, PositionIntent, PositionPhase,
    PositionPolicy, PositionState, PromotionGate, Proposal, Purpose, PyramidFacts, Ratio,
    ReasonCode, ReconciledOrder, Reservation, ReservationClass, Rule, RungId, RungKind, RungStatus,
    Side, Sleeve, StrategyParams, StrategyPolicy, Tp1Anchor, Transition, reduce_position,
};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::config::digest;
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::{DecisionStep, NumericObservation, StepItem, StepKind, TapeLink};
use stock_strategy::VerifiedPackage;
use stock_strategy::policy_params::{
    ExitPriority, ExitRung, PPM, PositionPolicyParams, SwingLadderParams, SwingPmParams,
    Tp1Anchor as DeclaredAnchor, exit_policy_priority, position_policy_params,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_stream::facts::NormalizedFact;

use super::derive::{
    SESSION_ACTIVITY, SESSION_START_NS, SESSION_TURNOVER, SESSION_VOLUME, TICK_RVOL,
};
pub use super::forecast_inputs::ForecastContext;
use super::forecast_inputs::indicator_rsi;
use super::plan::{
    ADV_PARTICIPATION_BP, entry_intent_id, is_suffixed_lot, lot_suffix, spread_refusal,
};
use super::scan::{EntryIntentDraft, fact_event_id};
pub use super::vi::{VI_RESUME_HOLD_NS, ViState, ViUnknown};
use super::vi::{ViHold, vi_hold};
use super::{BarStore, CompletedBar, TruthView, bar_timeframe};
use crate::execution::ExecutionPlan;

// ── constants ────────────────────────────────────────────────────────────────

/// `PM_PROTECTION` budget in milliseconds: a breach the lattice did not answer
/// within it falls back to a protective exit. `[U]` prior — 20× the 50 ms host
/// tick, a backstop only — until the S-9 `POSITION` SLA measures it
/// (`WAVE2_CONTRACT` §6).
pub const PM_PROTECTION_MS: u32 = 1_000;

/// First wait before a protective sell refused at preflight or by the broker
/// is issued again, in milliseconds; each further refusal doubles it up to
/// [`REISSUE_BACKOFF_CAP_MS`]. `[U]` prior: re-issuing on every price would
/// grow the intent registry and the decision tape by one sell per tick and
/// run the host's unacknowledged-frame budget (`MAX_UNACKED`,
/// `service/durable/tick.rs`) into backpressure while the refusal's cause —
/// a halt, stale truth, a closed venue — has not changed.
pub const REISSUE_BACKOFF_BASE_MS: u32 = 1_000;

/// Longest wait between two protective re-issues, in milliseconds. `[U]`
/// prior: a minute keeps a halted or refused lot retried a few dozen times an
/// hour instead of every tick, and still well inside one trigger bar.
pub const REISSUE_BACKOFF_CAP_MS: u32 = 60_000;

/// The candidate's why_not marker when its entry order ended with nothing
/// filled (`ScanRuntime::release_order`).
pub const ENTRY_UNFILLED: &str = "ENTRY_ORDER_ENDED_UNFILLED";

/// The candidate's why_not marker when a starter lot's main entry ended with
/// nothing filled (`ScanRuntime::release_order`).
pub const MAIN_UNFILLED: &str = "MAIN_ENTRY_ENDED_UNFILLED";

/// How close above a planned ladder leg the price must come before the leg
/// rests at the venue, in basis points of the leg's price: the pullback
/// geometry's own band (`STRATEGY.md` §5-1 "눌림 기하 = 지지존 상단 앵커, band
/// 1.0% 안 resting LIMIT"; `plan::ChaseArchetype::Pullback`). Until then the
/// leg is a conditional claim and locks no cash (§6).
pub const LEG_ARMING_BAND_BP: i64 = 100;

/// How long before the regular session ends a buy of a lot — a ⑥.5 add, a
/// ladder leg, the main entry — stops going out and a resting one is
/// withdrawn (the lot's own entry too: module doc, "Withdrawals"), in ns: the
/// KR closing call auction starts at 15:20 and a `DAY` limit resting into it
/// could fill at its single price (2026-10-04 audit MUST-FIX 2; review C2).
/// `[U]` prior — one minute, a cancel's round trip with room; the shadow
/// venue has no `IOC` (`shadow_adapter.rs` `payload.tif`: the KR order body
/// carries no time-in-force), so the buy is a `DAY` limit withdrawn in time
/// rather than an immediate-or-cancel.
pub const ADD_CLOSE_LEAD_NS: i64 = 60 * 1_000_000_000;

/// STR-32 WP8 (lead 46 2026-10-13): a trigger entry's unfilled remainder is
/// cancelled this long after the entry was sent (`ENTRY_UNFILLED_CANCELLED`).
/// `[U]` v0 — the existing cancel path stands in for an immediate-or-cancel
/// limit until KIS's IOC limit code is confirmed by documents and a first
/// paper order.
pub const ENTRY_UNFILLED_CANCEL_NS: i64 = 10 * 1_000_000_000;

/// The detail of a buy held in the regular session's last
/// [`ADD_CLOSE_LEAD_NS`] or after it (`SESSION_CLOSED`, [`add_gate`]).
const LAST_MINUTE: &str = "a buy goes out in the REGULAR session only, and not in its last \
                           minute: resting into the KR closing call auction it could fill at its \
                           single price";

/// The why_not marker of a trigger released because the frozen 1R had no
/// share left for the main entry.
pub const MAIN_NO_BUDGET: &str = "MAIN_NO_BUDGET";

/// The `STRATEGY.md` §7-1 branch order this module and the `stock-position`
/// lattice implement, highest priority first: ① a closed or exiting lot is
/// not evaluated, ② unusable data holds, ③–⑧ are `StrategyPolicy`'s walk.
/// ⑥.5 pyramiding is decided by the walk and sent by this module (module
/// doc, "Pyramiding"); ⑥.6 re-scenario is NOT_READY and never fires
/// (`stock_position::RESCENARIO_NOT_READY`). A package whose compiled exit
/// priority is another order is refused
/// (`PACKAGE_UNREADABLE`): its lots would be managed by a priority it does not
/// declare.
const LATTICE_ORDER: [ExitRung; 14] = [
    ExitRung::Exited,
    ExitRung::DataBadHold,
    ExitRung::StopHit,
    ExitRung::Giveback,
    ExitRung::ReverseSignal,
    ExitRung::StructTrail,
    ExitRung::BreakevenArm,
    ExitRung::Tp1,
    ExitRung::Tp2,
    ExitRung::Trail,
    ExitRung::Pyramid,
    ExitRung::Rescenario,
    ExitRung::HoldingLimit,
    ExitRung::TimeStop,
];

/// Rule id leading every PM decision digest.
const DECISION_RULE: &str = "manage_decision.v1";
/// Rule id leading every execution-link digest.
const EXECUTION_RULE: &str = "manage_execution.v1";

/// The capability a confirmed swing low is read from, and its key.
const SWINGS: &str = "STRUCTURE.SWINGS";
const SWING_LOW: &str = "swing_low";
/// Daily ATR(14) (`stock_data::feature_registry` `atr_14`, on `D1`).
const ATR_FEATURE: &str = "FEATURE.atr_14";
const ATR_KEY: &str = "atr_14";

// ── vocabulary ───────────────────────────────────────────────────────────────

/// Why a decision the lattice or a protection path wanted was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HoldReason {
    /// The bar or mark the decision read is not `HEALTHY` or `DEGRADED`. Only a
    /// `STALE` breach arms the protection deadline; `CONFLICTED`,
    /// `UNSUPPORTED` and `MISSING` arm nothing.
    #[serde(rename = "DATA_NOT_ACTIONABLE")]
    DataNotActionable,
    /// Broker truth for the instrument is not `MATCHED` and valid.
    #[serde(rename = "TRUTH_NOT_FRESH")]
    TruthNotFresh,
    /// A sell of the same account and instrument is still working.
    #[serde(rename = "EXIT_WORKING")]
    ExitWorking,
    /// The market event is unknown or at least 30 minutes old (`STRATEGY.md` §8).
    #[serde(rename = "STALE_ESCALATION")]
    StaleEscalation,
    /// The order needs a quote the instrument does not have.
    #[serde(rename = "QUOTE_UNUSABLE")]
    QuoteUnusable,
    /// Outside the manage window (`STRATEGY.md` §7-1 세션 창), or — for an
    /// order — outside matching: KR orders match until the closing auction
    /// ends at 15:30, not until 15:40.
    #[serde(rename = "SESSION_CLOSED")]
    SessionClosed,
    /// The lot's broker truth is unknown; only reconciliation moves it.
    #[serde(rename = "UNKNOWN_RECOVERY")]
    UnknownRecovery,
    /// SB-50 (`STRATEGY.md` §14): a buy of the lot is unknown — its ack was
    /// lost while the lot held shares. No new risk (a leg, a ⑥.5 add, a
    /// re-arm) until it resolves; every sell up to the confirmed shares still
    /// goes, so this reason never holds an exit.
    #[serde(rename = "UNKNOWN_BUY")]
    UnknownBuy,
    /// An `ACCUMULATE` lot: no stop, no §7-1 lattice (`STRATEGY.md` §7-2).
    #[serde(rename = "NO_STOP_ACCUMULATE")]
    NoStopAccumulate,
    /// The host is draining: protective exits only.
    #[serde(rename = "DRAINING")]
    Draining,
    /// A capital action of a held instrument could not be applied to the lot
    /// (`plan/LIVE.md` LIVE-12): the position or the execution lots refused it, or the
    /// ledger contradicts a broker-derived rebase. Escalated once; adds stay blocked
    /// and it is tried again every tick; protective exits are never held by it.
    #[serde(rename = "CORPORATE_ACTION_REFUSED")]
    CorporateActionRefused,
    /// A sell held because the broker has not delivered the shares a provisional
    /// capital action expects (LIVE-12: a sell never exceeds what the broker holds —
    /// a bonus issue's new shares arrive weeks after its ex-date).
    #[serde(rename = "CORPORATE_ACTION_PENDING")]
    CorporateActionPending,
    /// A price the lot's basis cannot explain: its session opened before a capital
    /// action reached the lot (LIVE-12 3b) — outside KRX's daily limit of the prior
    /// close, the broker holding a plain ratio of the lot's shares, or a US gap shaped
    /// like a split while the broker's holding is older than the session (waited on
    /// for a fresh one). Nothing on the lot is decided on that price — no stop, no
    /// exit, no raise — until the action applies; adds hold.
    #[serde(rename = "CORPORATE_ACTION_SUSPECTED")]
    CorporateActionSuspected,
    /// Escalation: the lot holds more shares than the durable lot ledger the
    /// host admits a sell against, so a sell is held or cut to the ledger's
    /// quantity. Recorded once per episode.
    #[serde(rename = "LEDGER_BEHIND")]
    LedgerBehind,
    /// A protective sell was refused before any venue worked it; the next
    /// one waits out [`REISSUE_BACKOFF_BASE_MS`]…[`REISSUE_BACKOFF_CAP_MS`].
    #[serde(rename = "REISSUE_BACKOFF")]
    ReissueBackoff,
    /// Escalation: a reconciliation left the lot in `UNKNOWN_RECOVERY` — an
    /// answer this lot's books cannot state, or one the reducer refused.
    /// Recorded once per episode.
    #[serde(rename = "RECONCILE_UNREPRESENTABLE")]
    ReconcileUnrepresentable,
    /// Escalation: an execution fact or a decision the lot's books cannot take
    /// — a reducer refusal, shares moving after the lot closed. The lot is
    /// frozen, every decision about it held — protection included — until a
    /// reconciliation states truth its books agree with (module doc,
    /// "Contradictions"). Recorded once per episode.
    #[serde(rename = "LOT_CONTRADICTION")]
    LotContradiction,
    /// A planned add (`STRATEGY.md` §5-2 main entry or ladder leg) is new risk
    /// and the account or the instrument refuses new risk now: the kill
    /// switch, a pause, clock health, a drain, the A11 disclosure gate. A
    /// protective exit is never held by it.
    #[serde(rename = "NEW_RISK_BLOCKED")]
    NewRiskBlocked,
    /// A planned add would reserve more cash than the account has free after
    /// the tick's earlier buys (durable admission refuses it).
    #[serde(rename = "CASH_SHORT")]
    CashShort,
    /// ⑥.5: an earlier add of the lot is still live — one add at a time (the
    /// idempotent marker).
    #[serde(rename = "ADD_LIVE")]
    AddLive,
    /// ⑥.5: the plan's unfilled main entry and ladder legs were asked to
    /// cancel before the add (`STRATEGY.md` §7-1 "피라미딩 arm 시 미체결
    /// 사다리 leg 를 먼저 전량 회수"); the add waits for the venue's answer.
    #[serde(rename = "PLAN_WITHDRAWING")]
    PlanWithdrawing,
    /// ⑥.5: the add would take the instrument past the per-instrument notional
    /// cap (`STRATEGY.md` §6 30 %), or the capital it is measured on is
    /// unknown.
    #[serde(rename = "NOTIONAL_CAP")]
    NotionalCap,
    /// ⑥.5: the entry liquidity gate refuses — the spread wider than 50 bp of
    /// the mid, or 1 % of ADV below one share (`plan.rs` gate 5).
    #[serde(rename = "LIQUIDITY")]
    Liquidity,
    /// New risk (a ⑥.5 add, a ladder leg, a starter lot's main entry): the
    /// instrument is in a VI single-price call, or one ended less
    /// than [`VI_RESUME_HOLD_NS`] ago (`STRATEGY.md` §5-1 X-3 "VI 발동/재개
    /// 60초 보류").
    #[serde(rename = "VI_ACTIVE")]
    ViActive,
    /// New risk: no VI state is known for the instrument (no row, a row older
    /// than 30 s, an unreadable answer or partition — `vi.rs`), so the order
    /// could go into a VI single-price call unseen — held, not guessed clear.
    #[serde(rename = "VI_UNKNOWN")]
    ViUnknown,
    /// ⑥.5 or a planned leg: the lot's books refused an add the gates passed;
    /// the refusal is the evidence, the books are unchanged and the lot is
    /// not frozen.
    #[serde(rename = "ADD_REFUSED")]
    AddRefused,
    /// New risk (a ladder leg, the main entry, a ⑥.5 add) of a lot whose §4-1
    /// EXIT_BY_AVG is decided (`ManageMemory::x_exit`): the scenario is
    /// invalidated until the lot is closed (`SWING_PM_V3`, module doc
    /// "Invalidation model").
    #[serde(rename = "SCENARIO_INVALIDATED")]
    ScenarioInvalidated,
    /// IN-0064: a protective sell issued under a [`ProtectionLock`] — a
    /// halt, a VI single-price call, a KR mark at the 하한가 — was refused:
    /// the protection could not physically execute. Recorded once per lock,
    /// the lock and the refusal as detail; no fill is invented, and the sell
    /// is issued again on the first decision the lock has cleared. New-risk
    /// blocks never stand in its way.
    #[serde(rename = "FAILED_TO_EXECUTE_PROTECTION")]
    FailedToExecuteProtection,
    /// 정민님 결정 ⑦: an after-hours breach outside every window the broker
    /// takes orders in (`extended_hours`: the US after-market past KIS's end,
    /// the gap before the pre-market). The breach arms the protection
    /// deadline, so the next window — or the next regular open — answers it.
    #[serde(rename = "EXT_SESSION_ORDER_UNSUPPORTED")]
    ExtSessionOrderUnsupported,
    /// 정민님 결정 ⑦: an extended observation of a kind no order session spells — nothing
    /// is judged or sent. Since 2026-10-14 (D7) NXT's pre- and after-market are sessions of
    /// their own (`OrderSession::NxtPre` / `NxtAfter`), so NXT no longer comes here; the
    /// code stays for the rows it was written on.
    #[serde(rename = "NXT_NOT_SUPPORTED")]
    NxtNotSupported,
    /// 정민님 결정 ⑦: the lot has no entry ATR, so the after-hours buffer
    /// (`stop − 0.3·ATR`) is unknown — held, never judged with no buffer.
    #[serde(rename = "EXT_ATR_UNKNOWN")]
    ExtAtrUnknown,
    /// D-7 (lead 46 2026-10-13): a protective sell refused by a gate that
    /// never holds one — kill, mode approval, buying power: a contract
    /// breach, recorded at each such refusal.
    #[serde(rename = "PROTECTIVE_SELL_GATE_BREACH")]
    ProtectiveSellGateBreach,
}

impl HoldReason {
    /// Every reason, in declaration order.
    pub const ALL: [HoldReason; 32] = [
        HoldReason::DataNotActionable,
        HoldReason::TruthNotFresh,
        HoldReason::ExitWorking,
        HoldReason::StaleEscalation,
        HoldReason::QuoteUnusable,
        HoldReason::SessionClosed,
        HoldReason::UnknownRecovery,
        HoldReason::UnknownBuy,
        HoldReason::NoStopAccumulate,
        HoldReason::Draining,
        HoldReason::CorporateActionRefused,
        HoldReason::CorporateActionPending,
        HoldReason::CorporateActionSuspected,
        HoldReason::LedgerBehind,
        HoldReason::ReissueBackoff,
        HoldReason::ReconcileUnrepresentable,
        HoldReason::LotContradiction,
        HoldReason::NewRiskBlocked,
        HoldReason::CashShort,
        HoldReason::AddLive,
        HoldReason::PlanWithdrawing,
        HoldReason::NotionalCap,
        HoldReason::Liquidity,
        HoldReason::ViActive,
        HoldReason::ViUnknown,
        HoldReason::AddRefused,
        HoldReason::ScenarioInvalidated,
        HoldReason::FailedToExecuteProtection,
        HoldReason::ExtSessionOrderUnsupported,
        HoldReason::NxtNotSupported,
        HoldReason::ExtAtrUnknown,
        HoldReason::ProtectiveSellGateBreach,
    ];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            HoldReason::DataNotActionable => "DATA_NOT_ACTIONABLE",
            HoldReason::TruthNotFresh => "TRUTH_NOT_FRESH",
            HoldReason::ExitWorking => "EXIT_WORKING",
            HoldReason::StaleEscalation => "STALE_ESCALATION",
            HoldReason::QuoteUnusable => "QUOTE_UNUSABLE",
            HoldReason::SessionClosed => "SESSION_CLOSED",
            HoldReason::UnknownRecovery => "UNKNOWN_RECOVERY",
            HoldReason::UnknownBuy => "UNKNOWN_BUY",
            HoldReason::NoStopAccumulate => "NO_STOP_ACCUMULATE",
            HoldReason::Draining => "DRAINING",
            HoldReason::CorporateActionRefused => "CORPORATE_ACTION_REFUSED",
            HoldReason::CorporateActionPending => "CORPORATE_ACTION_PENDING",
            HoldReason::CorporateActionSuspected => "CORPORATE_ACTION_SUSPECTED",
            HoldReason::LedgerBehind => "LEDGER_BEHIND",
            HoldReason::ReissueBackoff => "REISSUE_BACKOFF",
            HoldReason::ReconcileUnrepresentable => "RECONCILE_UNREPRESENTABLE",
            HoldReason::LotContradiction => "LOT_CONTRADICTION",
            HoldReason::NewRiskBlocked => "NEW_RISK_BLOCKED",
            HoldReason::CashShort => "CASH_SHORT",
            HoldReason::AddLive => "ADD_LIVE",
            HoldReason::PlanWithdrawing => "PLAN_WITHDRAWING",
            HoldReason::NotionalCap => "NOTIONAL_CAP",
            HoldReason::Liquidity => "LIQUIDITY",
            HoldReason::ViActive => "VI_ACTIVE",
            HoldReason::ViUnknown => "VI_UNKNOWN",
            HoldReason::AddRefused => "ADD_REFUSED",
            HoldReason::ScenarioInvalidated => "SCENARIO_INVALIDATED",
            HoldReason::FailedToExecuteProtection => "FAILED_TO_EXECUTE_PROTECTION",
            HoldReason::ExtSessionOrderUnsupported => "EXT_SESSION_ORDER_UNSUPPORTED",
            HoldReason::NxtNotSupported => "NXT_NOT_SUPPORTED",
            HoldReason::ExtAtrUnknown => "EXT_ATR_UNKNOWN",
            HoldReason::ProtectiveSellGateBreach => "PROTECTIVE_SELL_GATE_BREACH",
        }
    }
}

/// What decided a PM action — the `<cause>` of its ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cause {
    /// A §7-1 rung.
    Rule(Rule),
    /// The `PM_PROTECTION` deadline passed with the breach unanswered.
    ProtectionDeadline,
    /// A human protective command for the whole lot.
    HumanProtect,
    /// A human protective command for part of the lot.
    HumanReduce,
    /// `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산: an adverse DART filing
    /// usable since the lot's entry (`disclosure.rs`).
    AdverseDisclosure,
    /// `STRATEGY.md` §7-1 조기청산 ① 선제손절: [`ANTICIPATORY_CONFIRM_POLLS`]
    /// decisions in a row closed under the frozen structural level, the last
    /// one on an RVOL of at least [`ANTICIPATORY_RVOL_MIN`] (module doc,
    /// "Early exits").
    AnticipatoryStop,
    /// `STRATEGY.md` §7-1 조기청산 ③ 종가확정 이탈: in the KR closing-auction
    /// window the last print is under the frozen structural level by more
    /// than [`CLOSE_CONFIRM_BUFFER_PCT`] (module doc, "Early exits").
    CloseConfirmBreak,
    /// `STRATEGY.md` §7-1 US 관리: a US lot's close reached the scenario
    /// target frozen at the entry — the whole lot leaves (module doc, "Early
    /// exits").
    TargetReached,
    /// The lattice as a whole: a hold decided before any rung was evaluated,
    /// or a bar or a mark the lot's books refused.
    Lattice,
    /// A reconciliation of the lot's broker truth: an escalation, never a
    /// sell.
    Reconcile,
    /// An execution fact the lot's books could not take: an escalation, never
    /// a sell.
    Execution,
    /// The kill switch the lot's books could not take: an escalation, never a
    /// sell.
    Kill,
    /// A starter lot's planned ladder leg rests at its price (`STRATEGY.md`
    /// §5-2 leg 2/3, resting `LIMIT`).
    LadderLeg,
    /// Planned rungs written off before any order (`STRATEGY.md` §5-2: the
    /// price traded through the level, the plan resolved, the scenario ended).
    LadderDiscard,
    /// A planned ladder leg at or under the stop in force, written off before
    /// any order: the stop rose to it (RAISE_ONLY) after it was planned, so it
    /// can buy no positive risk — sent, the reducer would refuse the add and
    /// the lot would freeze, its protective exit with it (PM 97, 2026-10-11).
    LadderUnderStop,
    /// A starter lot's main entry at the scenario trigger (`STRATEGY.md` §5-2
    /// leg 1).
    MainEntry,
    /// The scenario of a starter lot was invalidated: the starter leaves
    /// (`STRATEGY.md` §5-2 "스타터 후 시나리오가 무효화되면 스타터도 … 청산").
    ThesisInvalidated,
    /// `STRATEGY.md` §4-1 EXIT_BY_AVG, below the average: the invalidation
    /// line `X` broke on the close (`SWING_PM_V3`, module doc "Invalidation
    /// model") and the print is under the lot's average — the stop-loss exit
    /// of the whole lot.
    ExitByAvgStopLoss,
    /// §4-1 EXIT_BY_AVG at or above the average: the same confirmed break with
    /// the print at or over the lot's average — the take-profit / break-even
    /// exit of the whole lot.
    ExitByAvgTakeProfit,
    /// §4-1 재무장: a ladder leg whose `DAY` order expired unfilled is planned
    /// again at the same price (`PositionEvent::RungRearmed`).
    LadderRearm,
    /// §4-1 the closing judgement of `X` itself, never a sell: a judgement
    /// the print could not support (held `DATA_NOT_ACTIONABLE`), and the
    /// judged print set beside the day's actual close (module doc,
    /// "Invalidation model").
    InvalidationJudgement,
    /// STR-32 §2 PB-BRK 실패 돌파: an M15 close under `pivot × (1 − buffer)`
    /// once the breakout bar's low was traded under (`stock_data::confirm::
    /// failed_breakout`) — the whole lot leaves before the failure rides down
    /// to `H` ([`failed_breakout`]).
    FailedBreakout,
    /// TRADING-PIPELINE §12-1 (lead 46 2026-10-13): the planned and resting ladder legs a
    /// zone breakout withdraws — the zone machine starts there, legs filled or not
    /// ([`zone_step`]).
    LegsWithdrawnOnZoneBreakout,
    /// §19 ① (정민님 2026-10-13): a strong resistance band rejected the price over the lot's
    /// average — the whole lot takes its profit ([`zone_step`]).
    ZoneRejectTakeProfit,
    /// §19 ⑨ (정민님 2026-10-13, lead 46 17:3x): a held playbook lot's core invalidation that
    /// withdraws the legs not yet filled (`PM_INVALID_<playbook>_<n>`, [`invalid_step`]); its
    /// raises are the PM variant's proposal, recorded under the same code.
    PlaybookInvalid(stock_strategy::playbook::pm::Invalidation),
    /// 정민님 결정 ⑦ (2026-10-13): an extended session's cumulative low went
    /// under the stop in force less [`EXT_BREACH_ATR_PPM`] of the lot's entry
    /// ATR — the protective sell goes out in that session ([`ext_step`]).
    AfterHoursBreach,
    /// TRADING-PIPELINE §12-1 "존이 바뀔 때마다 근거" (CODEMAP A5): the record of one zone event
    /// ([`ZoneMark`]) — a PM link with no order and no stop under it ([`zone_step`]).
    Zone(ZoneMark),
}

impl Cause {
    /// Stable contract string: the rung's own code, or the path's.
    pub const fn code(self) -> &'static str {
        match self {
            Cause::Rule(rule) => rule.code(),
            Cause::ProtectionDeadline => "PROTECTION_DEADLINE",
            Cause::HumanProtect => "HUMAN_PROTECT",
            Cause::HumanReduce => "HUMAN_REDUCE",
            Cause::AdverseDisclosure => "ADVERSE_DISCLOSURE",
            Cause::AnticipatoryStop => "ANTICIPATORY_STOP",
            Cause::CloseConfirmBreak => "CLOSE_CONFIRM_BREAK",
            Cause::TargetReached => "TARGET_REACHED",
            Cause::Lattice => "LATTICE",
            Cause::Reconcile => "RECONCILE",
            Cause::Execution => "EXECUTION",
            Cause::Kill => "KILL",
            Cause::LadderLeg => "LADDER_LEG",
            Cause::LadderDiscard => "LADDER_DISCARD",
            Cause::LadderUnderStop => "LADDER_UNDER_STOP",
            Cause::MainEntry => "MAIN_ENTRY",
            Cause::ThesisInvalidated => "THESIS_INVALIDATED",
            Cause::ExitByAvgStopLoss => "EXIT_BY_AVG_STOP_LOSS",
            Cause::ExitByAvgTakeProfit => "EXIT_BY_AVG_TAKE_PROFIT",
            Cause::LadderRearm => "LADDER_REARM",
            Cause::InvalidationJudgement => "INVALIDATION_JUDGEMENT",
            Cause::FailedBreakout => "FAILED_BREAKOUT",
            Cause::LegsWithdrawnOnZoneBreakout => "LEGS_WITHDRAWN_ON_ZONE_BREAKOUT",
            Cause::ZoneRejectTakeProfit => "PM_TP_ZONE_REJECT",
            Cause::PlaybookInvalid(it) => it.code(),
            Cause::AfterHoursBreach => "AFTER_H_BREACH",
            Cause::Zone(mark) => mark.code(),
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<Cause, ManageError> {
        Ok(match code {
            "PROTECTION_DEADLINE" => Cause::ProtectionDeadline,
            "HUMAN_PROTECT" => Cause::HumanProtect,
            "HUMAN_REDUCE" => Cause::HumanReduce,
            "ADVERSE_DISCLOSURE" => Cause::AdverseDisclosure,
            "ANTICIPATORY_STOP" => Cause::AnticipatoryStop,
            "CLOSE_CONFIRM_BREAK" => Cause::CloseConfirmBreak,
            "TARGET_REACHED" => Cause::TargetReached,
            "LATTICE" => Cause::Lattice,
            "RECONCILE" => Cause::Reconcile,
            "EXECUTION" => Cause::Execution,
            "KILL" => Cause::Kill,
            "LADDER_LEG" => Cause::LadderLeg,
            "LADDER_DISCARD" => Cause::LadderDiscard,
            "LADDER_UNDER_STOP" => Cause::LadderUnderStop,
            "MAIN_ENTRY" => Cause::MainEntry,
            "THESIS_INVALIDATED" => Cause::ThesisInvalidated,
            "EXIT_BY_AVG_STOP_LOSS" => Cause::ExitByAvgStopLoss,
            "EXIT_BY_AVG_TAKE_PROFIT" => Cause::ExitByAvgTakeProfit,
            "LADDER_REARM" => Cause::LadderRearm,
            "INVALIDATION_JUDGEMENT" => Cause::InvalidationJudgement,
            "FAILED_BREAKOUT" => Cause::FailedBreakout,
            "LEGS_WITHDRAWN_ON_ZONE_BREAKOUT" => Cause::LegsWithdrawnOnZoneBreakout,
            "PM_TP_ZONE_REJECT" => Cause::ZoneRejectTakeProfit,
            "AFTER_H_BREACH" => Cause::AfterHoursBreach,
            other => match (
                stock_strategy::playbook::pm::Invalidation::from_code(other),
                ZoneMark::from_code(other),
            ) {
                (Some(it), _) => Cause::PlaybookInvalid(it),
                (None, Some(mark)) => Cause::Zone(mark),
                (None, None) => Cause::Rule(Rule::from_code(other)?),
            },
        })
    }
}

impl Serialize for Cause {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

impl<'de> Deserialize<'de> for Cause {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let code = String::deserialize(deserializer)?;
        Cause::from_code(&code).map_err(serde::de::Error::custom)
    }
}

/// The machine-readable evidence of a hold beside its sentence
/// (`manage_hold_record.detail_json`, runtime generation 19): the leg it held,
/// the intent it would have issued, and the amounts it compared — the
/// denied-opportunity display reads numbers, not prose.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoldEvidence {
    /// The ladder rung it held, where one.
    pub leg: Option<String>,
    /// The intent it would have issued.
    pub intent_id: Option<String>,
    /// Named amounts (`needed`, `free`) at the account's money scale.
    pub amounts: Vec<(&'static str, Money)>,
}

/// Why a cancel is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CancelReason {
    /// The kill switch withdraws every resting buy (`IMP-40` §17).
    #[serde(rename = "KILL_RESTING_BUY")]
    KillRestingBuy,
    /// The host drains (SB-48 D2): every resting buy is withdrawn so none can
    /// fill while nothing runs to protect it; no latch stays behind.
    #[serde(rename = "DRAIN_RESTING_BUY")]
    DrainRestingBuy,
    /// A full exit, or the last share sold, withdraws the lot's working buys.
    #[serde(rename = "EXIT_WITHDRAWS_BUY")]
    ExitWithdrawsBuy,
    /// A protective exit waits for a resting take-profit to be cancelled.
    #[serde(rename = "PROTECT_CANCEL_FIRST")]
    ProtectCancelFirst,
    /// The main entry was taken: the plan resolved into its breakout branch,
    /// so the resting ladder legs below are withdrawn.
    #[serde(rename = "MAIN_WITHDRAWS_LEGS")]
    MainWithdrawsLegs,
    /// ⑥.5: the plan's resting main entry or ladder legs are withdrawn before
    /// an add, so the 1R is never committed below and above at once.
    #[serde(rename = "PYRAMID_WITHDRAWS_PLAN")]
    PyramidWithdrawsPlan,
    /// ⑥.5: a working add whose price fell to or below the lot's average —
    /// `STRATEGY.md` §7-1 "손실 중 추가 구조적 불가" holds while it rests.
    #[serde(rename = "ADD_OUT_OF_PROFIT")]
    AddOutOfProfit,
    /// ⑥.5: a working add is withdrawn [`ADD_CLOSE_LEAD_NS`] before the
    /// regular session ends — a `DAY` limit left resting would take part in
    /// the KR closing call auction (15:20–15:30) and could fill at its single
    /// price below the lot's average with no print in between.
    #[serde(rename = "ADD_WINDOW_CLOSED")]
    AddWindowClosed,
    /// ⑥.5: a working add is withdrawn while the instrument's VI state is not
    /// clear — a VI single-price call could fill it at one price below the
    /// average with no print for `ADD_OUT_OF_PROFIT` to see.
    #[serde(rename = "ADD_VI_HALT")]
    AddViHalt,
    /// STR-31 v1.15-b (lead 46): a ladder profile's leg 1 still resting with
    /// nothing bought is withdrawn while the T4 entry hold presses; its
    /// unfilled end returns the candidate to `WATCH`, and the scan fires it
    /// again only after a release bar under the `E × 1.01` re-check.
    #[serde(rename = "ENTRY_HOLD_WITHDRAWN")]
    EntryHoldWithdrawn,
    /// `STRATEGY.md` §4-1 약화 · §7-1c "warn = 감자·유증 → 불타기 동결": a
    /// 감자 or 유증 filing since the lot's entry
    /// ([`InstrumentGates::warn_freeze`]) withdraws its resting new legs — a
    /// ladder leg, the main entry, a ⑥.5 add — and the lot is kept.
    #[serde(rename = "DISCLOSURE_WARN_FREEZE")]
    DisclosureWarnFreeze,
    /// The lot's resting entry — a single entry, a starter, a setup ladder's
    /// first tranche — or a starter's main entry is withdrawn
    /// [`ADD_CLOSE_LEAD_NS`] before the regular session ends: a `DAY` limit
    /// left resting would take part in the KR closing call auction and fill at
    /// its single price — an entry in the call, which no planner makes (review
    /// C2). Its unfilled end returns the candidate to `WATCH`.
    #[serde(rename = "ENTRY_WINDOW_CLOSED")]
    EntryWindowClosed,
    /// The lot's resting entry or a starter's main entry is withdrawn while a
    /// VI single-price call is in force: the call could fill it at one price
    /// (review C3). Only a VI in force — its resume minute and an unknown
    /// state hold new sends only. The unfilled end returns the candidate to
    /// `WATCH`, and the scan fires it again past the X-3 hold.
    #[serde(rename = "ENTRY_VI_HALT")]
    EntryViHalt,
    /// A resting ladder leg is withdrawn [`ADD_CLOSE_LEAD_NS`] before the
    /// regular session ends: a `DAY` limit left resting would take part in
    /// the KR closing call auction, whose single price can lie below `X`
    /// (`STRATEGY.md` §4-1 "X 아래 체결 없음"; review C2, lead 46 decision 2).
    /// It stands in for the venue's `DAY` expiry: an X-model leg is re-armed
    /// the next session as an expired one is (`rearm_legs`); a starter lot's
    /// leg ends as at its expiry.
    #[serde(rename = "LEG_WINDOW_CLOSED")]
    LegWindowClosed,
    /// STR-32 WP8: a trigger entry — the lot's own entry whose limit chases
    /// above `E`, a starter's main entry — still unfilled
    /// [`ENTRY_UNFILLED_CANCEL_NS`] after it was sent: the remainder is
    /// cancelled; a partial fill keeps its shares (the lot is what filled),
    /// nothing filled returns the candidate to `WATCH`. Never a sell.
    #[serde(rename = "ENTRY_UNFILLED_CANCELLED")]
    EntryUnfilledCancelled,
    /// A scoped kill (lead 46 2026-10-13) — the lot's strategy or instrument —
    /// withdraws the lot's resting buys, as the account's kill does
    /// (`KILL_RESTING_BUY`); its sells keep working.
    #[serde(rename = "KILL_SCOPE_RESTING_BUY")]
    KillScopeRestingBuy,
}

impl CancelReason {
    /// Stable contract string: the `CancelRequest::reason` the runner sends.
    pub const fn code(self) -> &'static str {
        match self {
            CancelReason::KillRestingBuy => "KILL_RESTING_BUY",
            CancelReason::DrainRestingBuy => "DRAIN_RESTING_BUY",
            CancelReason::ExitWithdrawsBuy => "EXIT_WITHDRAWS_BUY",
            CancelReason::ProtectCancelFirst => "PROTECT_CANCEL_FIRST",
            CancelReason::MainWithdrawsLegs => "MAIN_WITHDRAWS_LEGS",
            CancelReason::PyramidWithdrawsPlan => "PYRAMID_WITHDRAWS_PLAN",
            CancelReason::AddOutOfProfit => "ADD_OUT_OF_PROFIT",
            CancelReason::AddWindowClosed => "ADD_WINDOW_CLOSED",
            CancelReason::AddViHalt => "ADD_VI_HALT",
            CancelReason::EntryHoldWithdrawn => "ENTRY_HOLD_WITHDRAWN",
            CancelReason::DisclosureWarnFreeze => "DISCLOSURE_WARN_FREEZE",
            CancelReason::EntryWindowClosed => "ENTRY_WINDOW_CLOSED",
            CancelReason::EntryViHalt => "ENTRY_VI_HALT",
            CancelReason::LegWindowClosed => "LEG_WINDOW_CLOSED",
            CancelReason::EntryUnfilledCancelled => "ENTRY_UNFILLED_CANCELLED",
            CancelReason::KillScopeRestingBuy => "KILL_SCOPE_RESTING_BUY",
        }
    }
}

/// What the instrument's quote allows (preflight check 13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuoteState {
    /// No quote: a `LIMIT` and a protective `MARKET` sell pass, a
    /// discretionary `MARKET` sell does not.
    Absent,
    /// Present, within tolerance and `HEALTHY`.
    Usable,
    /// Present but stale or unhealthy: only a protective `MARKET` sell passes.
    Unusable,
}

// ── inputs ───────────────────────────────────────────────────────────────────

/// The gates one call is judged under (`WAVE2_CONTRACT` §3, §6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManageGates {
    /// The host guard has fenced the runtime writer (the runner passes the
    /// host's own verdict): a call that takes gates refuses as a whole.
    pub writer_fenced: bool,
    /// The host is draining or stopping: protective exits only.
    pub draining: bool,
    /// Per account id.
    pub accounts: BTreeMap<String, AccountGates>,
}

/// One account's side of the gates, as the runner reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountGates {
    /// `ExecutionPlan::expected_account_revision` of every plan of the call.
    pub account_revision: u64,
    /// The account's money scale; a plan's prices must be on it (`reserve`).
    pub money_scale: u8,
    /// `open_positions.state_revision` per lot id: a plan's
    /// `expected_position_revision`.
    pub position_revisions: BTreeMap<String, u64>,
    /// `open_positions.qty_raw` per lot id — the durable lot ledger, built
    /// from `execution_lot_events`, that the host admits a sell against
    /// (`execution/runtime.rs` sell admission: its quantity is the ceiling).
    /// Read in the same snapshot as the execution facts `on_execution` applied
    /// that tick. A lot not listed has nothing the host will let it sell.
    pub ledger_qty: BTreeMap<String, Qty>,
    /// Lot id -> the most a sell may ask for while a capital action of the lot is
    /// provisional and the broker holds fewer shares than it expects (`plan/LIVE.md`
    /// LIVE-12): the broker's holding. Absent = no ceiling beyond the ledger.
    pub sell_ceilings: BTreeMap<String, Qty>,
    /// Lot id -> what a price of this session is judged against for a capital action
    /// the lot has not taken (`plan/LIVE.md` LIVE-12 3b): absent for a lot already
    /// re-based since its prior close, or one without a prior close.
    pub corporate_watch: BTreeMap<String, CorporateWatch>,
    /// Per instrument id; an instrument not listed is judged as
    /// [`InstrumentGates::UNKNOWN`].
    pub instruments: BTreeMap<String, InstrumentGates>,
    /// Why the account refuses new risk now — kill engaged or unreadable,
    /// paused, clock health, draining (the capital view's
    /// `blocks_new_risk`); `None` = it admits new risk. Only a planned add
    /// reads it: exits never do.
    pub new_risk_block: Option<String>,
    /// The account's venue takes orders now (D-7, lead 46 2026-10-13): a
    /// Shadow account always; a paper account while its broker answers
    /// `HEALTHY` (the runner's paper readiness). A protective sell refused
    /// `ORDER_CAPABILITY_DOWN` waits until this turns true, then goes at once.
    pub order_capable: bool,
    /// The account's venue takes orders in the extended sessions (정민님 결정
    /// ⑦, `execution::extended_hours`): the Shadow venue does; a KIS paper
    /// account does not — KIS's 모의투자 rules: "모의투자에서는 시간외매매는
    /// 불가", US 모의 "정규장 주문만" (lead 6e 2026-10-14). Its lot's
    /// after-hours breach is held `EXT_SESSION_ORDER_UNSUPPORTED`, the cause
    /// stated, and arms the protection deadline the next regular session
    /// answers.
    pub extended_orders: bool,
    /// Instruments whose new risk is refused now, and why — the A11
    /// disclosure gate (`disclosure::entry_gate`) blocked or unknown. Read by
    /// a planned add only.
    pub add_blocks: BTreeMap<String, String>,
    /// Free cash at the account's money scale (`CapitalView::cash_available`)
    /// a planned add reserves against, as read once for the tick; every buy a
    /// call of the same decision instant reserved is deducted before the next
    /// (module doc, "Pyramiding"). `None` = unknown, no add.
    pub cash_available: Option<Money>,
    /// The venue's `BUY` commission rate (`FeeSchedule`'s), the fee budget a
    /// planned add reserves; `None` = unknown, no add.
    pub buy_commission: Option<Fixed>,
    /// `AccountSnapshot::capital_base` — `cash_available + pending + Σ held
    /// notional` — the denominator of the per-instrument notional cap a
    /// pyramid add is held to (`plan.rs` "Sizing"); `None` = unknown, no add.
    pub capital_base: Option<Money>,
    /// The per-instrument notional cap, ppm of [`AccountGates::capital_base`]
    /// (`PlanPolicy::limits.per_instrument_ppm`, `STRATEGY.md` §6 30 %);
    /// `None` = unknown, no add.
    pub per_instrument_cap_ppm: Option<u32>,
    /// What each instrument already commits: its open lots' cost plus its live
    /// buys' reservations (`CapitalView::deployed_by_instrument` +
    /// `pending_buy_by_instrument`). An instrument not listed commits nothing.
    pub exposure_by_instrument: BTreeMap<String, Money>,
    /// The execution mode plans without a book (`ExecutionMode::Replay`,
    /// `plan.rs` gate 3): a pyramid add without a quote passes the spread gate
    /// unobserved instead of holding.
    pub unquoted_adds: bool,
}

/// One instrument's side of the gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstrumentGates {
    /// Broker truth is `MATCHED` and valid at the instant.
    pub truth_fresh: bool,
    /// The latest market event on the §17 age axis; `None` = never seen.
    pub market_event_ns: Option<i64>,
    /// The quote.
    pub quote: QuoteState,
    /// The top of book the quote state was judged from, for the entry spread
    /// gate a pyramid add passes (`plan.rs` gate 5); `None` = no book.
    pub book: Option<PreflightQuote>,
    /// Average daily traded value at the account's money scale, for the 1 %
    /// participation clip (`plan.rs` "Sizing"); `None` = unknown: not
    /// clipped, as for an entry.
    pub adv_turnover: Option<Money>,
    /// The instrument's volatility-interruption state (KRX VI) at the instant.
    pub vi: ViState,
    /// STR-31 v1.15-b: the T4 entry hold presses on the instrument (the
    /// latest scan of its view, `Scan::entry_hold_pressed`) — a ladder
    /// profile lot's unfilled leg 1 is withdrawn ([`withdraw_held_entry`]).
    pub entry_hold: bool,
    /// `STRATEGY.md` §4-1 약화 · §7-1c: a 감자 or 유증 filing since the entry
    /// of the instrument's lot (`disclosure.rs` `ExitMemo::freeze_trigger`).
    /// Its new legs are frozen — the runner's add block holds every send
    /// ([`AccountGates::add_blocks`] `DISCLOSURE_WARN_FREEZE`) — and the
    /// clock withdraws the resting ones (`DISCLOSURE_WARN_FREEZE`); the lot
    /// is kept, never sold for it.
    pub warn_freeze: bool,
    /// KRX: the session's daily price limits (하한가·상한가) the runner
    /// states for the instrument (`runner.rs` `price_band`, D-5-BAND-MANAGE):
    /// every sell and add a lot issues carries them to preflight check 10;
    /// `Err` = why there are none (`plan.rs` [`super::plan::NO_FIXED_LIMIT`]
    /// and the rest), stamped `price_band_unknown:<cause>` on a KR `LIMIT`.
    pub price_band: Result<PriceBand, &'static str>,
}

impl InstrumentGates {
    /// An unlisted instrument: nothing known, so only a protective exit passes.
    pub const UNKNOWN: InstrumentGates = InstrumentGates {
        truth_fresh: false,
        market_event_ns: None,
        quote: QuoteState::Absent,
        book: None,
        adv_turnover: None,
        vi: ViState::Unknown {
            why: ViUnknown::NoSource,
        },
        entry_hold: false,
        warn_freeze: false,
        price_band: Err(super::plan::NO_REFERENCE_CLOSE),
    };
}

/// A committed entry: the lot it opens.
#[derive(Clone, Copy, Debug)]
pub struct EntryOpening<'a> {
    /// The entry plan the tick committed: one `LIMIT` `BUY` intent for a lot.
    pub plan: &'a ExecutionPlan,
    /// The scan's trigger the plan was built from.
    pub draft: &'a EntryIntentDraft,
    /// Daily ATR at the entry decision ([`entry_atr`]), frozen for the lot's
    /// life. `None` switches the chandelier and structure trail legs off; the
    /// fixed-R trail still protects.
    pub atr: Option<Fixed>,
    /// A starter's plan (`STRATEGY.md` §5-2, `SWING_STARTER_LADDER_V1`) or a
    /// setup ladder's (`plan/impl/STR-31-setups.md` §4, [`LadderOrigin`]):
    /// the lot's frozen 1R and its planned main entry and ladder legs. `None`
    /// = a single-leg entry whose 1R is `qty × (limit − stop)`.
    pub starter: Option<&'a StarterPlan>,
}

/// A lot's plan beyond its entry: the frozen 1R of the whole plan — not the
/// entry's share of it — and the rungs, every one `PLANNED`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterPlan {
    /// The plan's 1R, at the limit's scale.
    pub budget_1r: Money,
    /// The rungs, in plan order: the main entry first, then the ladder legs
    /// strictly descending.
    pub rungs: Vec<PlannedRung>,
    /// Whose plan it is.
    pub origin: LadderOrigin,
}

/// Whose plan a [`StarterPlan`] is — what the lot's entry is to its
/// candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LadderOrigin {
    /// A starter (`STRATEGY.md` §5-2): the entry is the starter, bought while
    /// the candidate still waits for its trigger, whose order is the plan's
    /// main entry — the main entry's fill and end move the candidate.
    Starter,
    /// A setup ladder (C4 · D2 · D3 on T4, `plan/impl/STR-31-setups.md` §4):
    /// the entry is the candidate's own at `E` — the first of equal tranches
    /// fixed at discovery — and moves the candidate as a single leg's does
    /// (its fill `ACTIVE`, its unfilled end back to `WATCH`); the legs below
    /// follow the band and re-arm rules. No main entry.
    Setup,
    /// A ladder profile's plan (`plan/impl/STR-31-setups.md` v1.15 §4 'C3
    /// profile'): a setup ladder whose legs are money-weighted (quantities
    /// rising downwards, the plan frozen [`LadderQuantities::DeclaredRising`]),
    /// whose budget is the planned loss `L`, and whose legs live
    /// `leg_ttl_sessions` trading days after the entry's fill instead of the
    /// scenario's Horizon. A part-filled or cash-short leg is done (v1.15-b).
    Profile {
        /// Trading days a leg lives after the entry's (leg 1's) fill.
        leg_ttl_sessions: u32,
    },
}

impl LadderOrigin {
    /// The lot's entry is its candidate's own (a setup ladder or a profile).
    const fn is_setup(self) -> bool {
        matches!(self, LadderOrigin::Setup | LadderOrigin::Profile { .. })
    }
}

/// One planned rung of a [`StarterPlan`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedRung {
    /// Lot-local id: `main`, `leg2`, `leg3`.
    pub id: String,
    /// `MAIN` or `LADDER`.
    pub kind: RungKind,
    /// The planned price: the main's chase-capped limit, a leg's resting limit.
    pub price: Price,
    /// The planned shares — the ceiling the order may not pass.
    pub qty: Qty,
}

/// One execution event the runtime applied, with the order record after it
/// (`HostService::execution_events_after`, field for field). Serializable
/// because a lot whose broker truth is unknown keeps the facts it cannot apply
/// yet in its sidecar (module doc, "Unknown broker truth").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionFact {
    /// `execution_events.causal_seq` — the applied cursor's axis.
    pub causal_seq: u64,
    /// Execd's event id.
    pub event_id: String,
    /// The intent: the runtime's order key.
    pub intent_id: String,
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// Side of the order.
    pub side: Side,
    /// The event as execd produced it.
    pub event: OrderEvent,
    /// Execd's instant for it.
    pub occurred_at_ns: i64,
    /// Broker order id after the event.
    pub order_id: Option<OrderId>,
    /// Order state after the event.
    pub state: OrderState,
    /// Cumulative filled shares after the event.
    pub cumulative_filled: Qty,
    /// Shares still working after the event.
    pub remaining: Qty,
    /// Cumulative cancelled shares after the event.
    pub cancelled: Qty,
}

/// One price of one instrument.
#[derive(Clone, Copy, Debug)]
pub struct Mark<'a> {
    /// The fact the price came from; its id is what a decision on it read.
    pub fact: &'a NormalizedFact,
    /// The price, on the instrument's price grid.
    pub price: Price,
    /// Session at the decision instant.
    pub session: Option<SessionState>,
    /// The fact's delivery sequence (`source_seq` of what it causes).
    pub delivery_seq: u64,
}

/// One held instrument's extended session as the runner read it (정민님
/// 결정 ⑦, `extended_tape.rs`): the observation, and the broker's window
/// holding the decision instant, if any (`execution::extended_hours`).
#[derive(Clone, Copy, Debug)]
pub struct ExtendedMark<'a> {
    /// The market.
    pub market: MarketId,
    /// The runtime's instrument id.
    pub instrument: &'a str,
    /// The session's observation as of the decision.
    pub observation: ExtendedObservation,
    /// The broker window open at the decision; `None` = no order can be
    /// sent now.
    pub window: Option<ExtendedWindow>,
}

/// 정민님 결정 ⑦ `[U]`: the after-hours buffer under the stop, in millionths
/// of the lot's entry ATR — 0.3 ATR.
pub const EXT_BREACH_ATR_PPM: i64 = 300_000;

/// A human protective command, as the durable handoff states it. The runner
/// presents every unresolved handoff on every tick; a command is acted on once
/// per sell it issues, and again after that sell ends unfilled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtectRequest {
    /// The command.
    pub command_id: String,
    /// `<account>:<lot>`.
    pub position_id: String,
    /// Shares to sell; the lot's quantity or more is the whole lot.
    pub quantity: Qty,
    /// The command's expiry.
    pub expires_at_ns: i64,
}

/// A §7-1 ⑤ adverse filing for one open lot (`disclosure::exit_trigger`,
/// read by the runner from the admissible `acc_inputs.v1` snapshot).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisclosureExit {
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The snapshot read (`AccSnapshot::id`).
    pub source: String,
    /// The filing id (DART `rcept_no`).
    pub filing: String,
    /// What the filing is: category, severity, date, title.
    pub detail: String,
}

/// The exit forecast one bar decision read ([`exit_forecast`]): the lean the
/// lattice consumes and the numbers a decision that read it records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forecast {
    /// The lean.
    pub lean: ForecastLean,
    /// How many forecast axes were present.
    pub axes: u8,
    /// The effective score the lean was decided from.
    pub score: f64,
}

// ── outputs ──────────────────────────────────────────────────────────────────

/// What a call produced, in the order it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManageOutput {
    /// A sell to reserve and hand off.
    Plan {
        /// The lot.
        position_id: String,
        /// What decided it.
        cause: Cause,
        /// The plan; it passed `ExecutionPlan::order`.
        plan: Box<ExecutionPlan>,
    },
    /// Cancel the working order `intent_id` (`Wire::Cancel`,
    /// `TickCommit::cancels`).
    Cancel {
        /// The lot.
        position_id: String,
        /// The order.
        intent_id: String,
        /// Why.
        reason: CancelReason,
    },
    /// A decision a gate held, or an escalation.
    Held {
        /// The lot.
        position_id: String,
        /// The decision.
        cause: Cause,
        /// The gate.
        reason: HoldReason,
        /// Evidence beside the reason: the refusal a backoff answers, the
        /// quantities a ledger hold compares, the reconcile a recovery could
        /// not apply. `None` for an ordinary gate.
        detail: Option<String>,
        /// The machine-readable part of the evidence — the leg, the intent,
        /// the amounts compared; empty for an ordinary gate.
        evidence: HoldEvidence,
    },
    /// A move of the entry's candidate for the scan.
    Candidate(CandidateMove),
    /// A lot came into, or left, a §4-1 focus zone (module doc, "Focus"):
    /// a record, never an order.
    Focus(FocusNote),
    /// The lot closed.
    Closed {
        /// The lot.
        position_id: String,
    },
}

/// One `FOCUS_ENTER` / `FOCUS_EXIT` (`STRATEGY.md` §4-1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusNote {
    /// The lot.
    pub position_id: String,
    /// Entered or left.
    pub event: FocusEvent,
    /// The level's kind.
    pub kind: LevelKind,
    /// The level (for an exit: as it was when the zone was entered).
    pub level: Price,
    /// The price that moved the focus: a print for an entry, a completed
    /// bar's close for either.
    pub price: Price,
    /// The decision instant.
    pub at_ns: i64,
}

/// A candidate move the runner applies to the scan's registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateMove {
    /// The entry order's first fill: `ORDER_PENDING → ACTIVE`
    /// (`ScanRuntime::mark_active`).
    Active {
        /// The candidate.
        candidate: CandidateId,
    },
    /// The entry order ended with nothing filled: `ORDER_PENDING → WATCH`
    /// (`ScanRuntime::release_order`) under `reason`.
    Released {
        /// The candidate.
        candidate: CandidateId,
        /// The why_not marker ([`ENTRY_UNFILLED`]).
        reason: &'static str,
    },
    /// A starter lot's main entry was sent for the candidate's trigger:
    /// `TRIGGERED → ORDER_PENDING` under `intent_id`
    /// (`ScanRuntime::mark_ordered`).
    Ordered {
        /// The candidate.
        candidate: CandidateId,
        /// The main entry's intent.
        intent_id: String,
    },
    /// A starter lot held its main entry back: `TRIGGERED → WATCH`
    /// (`ScanRuntime::release_trigger`) under `reason`, so a later view
    /// triggers again.
    TriggerReleased {
        /// The candidate.
        candidate: CandidateId,
        /// The why_not marker: the hold's code.
        reason: &'static str,
    },
    /// §4-1 (`SWING_PM_V3`): the lot's scenario is invalidated — `X` broke on
    /// the close (EXIT_BY_AVG decided) or the hard stop `H` was touched — so
    /// the candidate closes `THESIS_INVALIDATED` under its usual cooldown and
    /// is never entered again (`ScanRuntime::close_candidate`; a candidate
    /// already closed stays as it is).
    Invalidated {
        /// The candidate.
        candidate: CandidateId,
        /// The cause's code: the close's evidence.
        cause: &'static str,
    },
    /// The candidate's lot bought and has closed — on a raised stop, an early
    /// exit, a disclosure, a human; an invalidation closed it already — so the
    /// candidate closes `LOT_CLOSED` (review C X1; `ScanRuntime::close_candidate`,
    /// a candidate already closed stays as it is): its pair can be discovered
    /// again and its package version handed over.
    LotClosed {
        /// The candidate.
        candidate: CandidateId,
        /// The lot that closed: the close's evidence.
        position_id: String,
    },
    /// The lot's own entry — a single entry, a starter, a setup ladder's first
    /// tranche — was refused (execd's preflight or the broker) and the lot
    /// closed with nothing bought: the candidate is not entered again before
    /// the next session (review C X2; STR-31 §4 "fires again next session").
    /// A record for the runner only: the registry move, where there is one,
    /// is the [`CandidateMove::Released`] beside it.
    EntryRefused {
        /// The candidate.
        candidate: CandidateId,
    },
}

/// Everything one call returns.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManageBatch {
    /// Outputs, in order.
    pub outputs: Vec<ManageOutput>,
    /// Tape links, in issuance order (parents first).
    pub links: Vec<TapeLink>,
    /// The account whose lot issued each of [`ManageBatch::links`], index for
    /// index: the run a link goes on. One call may decide for lots of several
    /// accounts of a market (a bar, a mark, the clock), and each lot's links
    /// belong on its own account's tape.
    pub link_accounts: Vec<String>,
    /// Position ids whose state, sidecar or cursor changed: the rows to commit.
    pub changed: Vec<String>,
    /// Intent ids of execution facts no lot owns (`IMP-40` §18: never adopted).
    pub unowned: Vec<String>,
}

// ── errors ───────────────────────────────────────────────────────────────────

/// Why a call refused as a whole. Nothing is applied and the cursor is
/// unchanged.
#[derive(Debug, thiserror::Error)]
pub enum ManageError {
    /// The reducer refused an event this module derived.
    #[error(transparent)]
    Position(#[from] PositionError),
    /// A domain constructor refused a value.
    #[error(transparent)]
    Domain(#[from] DomainError),
    /// The engine delivery sequence would pass `u64::MAX`.
    #[error("manage: the engine delivery sequence is exhausted")]
    SeqExhausted,
    /// The supplied sequence is below one this runtime already issued.
    #[error("manage: sequence {supplied} is below the issued {issued}")]
    SeqRegression {
        /// The highest number issued.
        issued: u64,
        /// The number supplied.
        supplied: u64,
    },
    /// The runtime writer is fenced.
    #[error("manage: the runtime writer is fenced")]
    WriterFenced,
    /// A package this runtime was not given.
    #[error("manage: package {package_hash} is not loaded")]
    PackageNotLoaded {
        /// The pin's package hash.
        package_hash: String,
    },
    /// A package whose position policy cannot be read.
    #[error("manage: package {package_hash}: {reason}")]
    PackageUnreadable {
        /// The package hash.
        package_hash: String,
        /// Why.
        reason: String,
    },
    /// An entry this slice does not manage, or an opening that contradicts
    /// itself.
    #[error("manage: entry {intent_id}: {reason}")]
    Entry {
        /// The entry intent.
        intent_id: String,
        /// Why.
        reason: String,
    },
    /// A protective command that cannot be read.
    #[error("manage: command {command_id}: {reason}")]
    Command {
        /// The command.
        command_id: String,
        /// Why.
        reason: String,
    },
    /// A position the runtime already holds under other terms.
    #[error("manage: position {position_id} already exists")]
    DuplicatePosition {
        /// The position.
        position_id: String,
    },
    /// A position the runtime does not hold.
    #[error("manage: position {position_id} is unknown")]
    UnknownPosition {
        /// The position.
        position_id: String,
    },
    /// The gates carry no entry for a lot's account.
    #[error("manage: no gates for account {account_id}")]
    AccountGatesMissing {
        /// The account.
        account_id: String,
    },
    /// A plan needs the lot's durable position revision and the gates carry
    /// none.
    #[error("manage: no position revision for lot {lot_id}")]
    PositionRevisionMissing {
        /// The lot.
        lot_id: String,
    },
    /// A number of the caller's own inputs is not on the grid it has to be
    /// on: the account's free cash off its money scale, every lot of the
    /// account reading it; an entry's prices off its limit's grid. The
    /// caller's (module doc, "Contradictions").
    #[error("manage: scale mismatch: {0}")]
    ScaleMismatch(String),
    /// One lot's price is not on the grid it has to be on: the lot's own
    /// prices or a sell's limit off the account's money scale, its
    /// instrument's bar, swing level, mark or print off the lot's price grid.
    /// That lot's alone (module doc, "Contradictions").
    #[error("manage: position {position_id}: scale mismatch: {reason}")]
    LotScaleMismatch {
        /// The lot.
        position_id: String,
        /// Why.
        reason: String,
    },
    /// An execution fact contradicts the lot it names.
    #[error("manage: execution fact {causal_seq}: {reason}")]
    Execution {
        /// The fact's cursor position.
        causal_seq: u64,
        /// Why.
        reason: String,
    },
    /// The decision instant is not the view's.
    #[error("manage: decision instant {at_ns} is not the view's {view_ns}")]
    ViewInstantMismatch {
        /// The view's instant.
        view_ns: i64,
        /// The one supplied.
        at_ns: i64,
    },
    /// A bar or a mark at an instant before the engine clock of a lot it
    /// decides about: the runner's clock went back.
    #[error("manage: decision instant {at_ns} is before {position_id}'s engine clock {clock_ns}")]
    InstantRegression {
        /// The lot.
        position_id: String,
        /// Its engine clock.
        clock_ns: i64,
        /// The instant supplied.
        at_ns: i64,
    },
    /// The bar store cannot hold a lot's trigger timeframe — a configuration
    /// fault, not missing data.
    #[error("manage: the bar store holds no {0} bars")]
    BarStoreUnfit(Timeframe),
    /// The calendar refused a question — a reversed clock, a date out of
    /// range — or is another market's.
    #[error("manage: calendar: {0}")]
    Calendar(String),
    /// A plan `ExecutionPlan::order` refused — a defect of this module.
    #[error("manage: plan refused: {0}")]
    PlanRefused(String),
    /// A tape item or step refused — a defect of this module.
    #[error("manage: tape: {0}")]
    Tape(String),
    /// A snapshot that cannot be restored.
    #[error("manage: snapshot: {0}")]
    Snapshot(String),
    /// A restored lot whose package is not loaded.
    #[error("manage: position {position_id} has no loaded package")]
    OrphanLot {
        /// The position.
        position_id: String,
    },
    /// A lot its package's contract cannot produce: a `SWING` lot without a
    /// stop (compilation guarantees `SWING_PM_V1` lots carry one).
    #[error("manage: position {position_id} breaks its package contract: {reason}")]
    ContractViolated {
        /// The position.
        position_id: String,
        /// Why.
        reason: &'static str,
    },
    /// An internal contract broke — a defect of this module.
    #[error("manage: internal contract broken: {0}")]
    Internal(&'static str),
}

impl ManageError {
    /// Stable diagnostic code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Position(_) => "POSITION_REFUSED",
            Self::Domain(_) => "DOMAIN_REFUSED",
            Self::SeqExhausted => "SEQ_EXHAUSTED",
            Self::SeqRegression { .. } => "SEQ_REGRESSION",
            Self::WriterFenced => "WRITER_FENCED",
            Self::PackageNotLoaded { .. } => "PACKAGE_NOT_LOADED",
            Self::PackageUnreadable { .. } => "PACKAGE_UNREADABLE",
            Self::Entry { .. } => "ENTRY_REFUSED",
            Self::Command { .. } => "COMMAND_REFUSED",
            Self::DuplicatePosition { .. } => "DUPLICATE_POSITION",
            Self::UnknownPosition { .. } => "UNKNOWN_POSITION",
            Self::AccountGatesMissing { .. } => "ACCOUNT_GATES_MISSING",
            Self::PositionRevisionMissing { .. } => "POSITION_REVISION_MISSING",
            Self::ScaleMismatch(_) => "SCALE_MISMATCH",
            Self::LotScaleMismatch { .. } => "LOT_SCALE_MISMATCH",
            Self::Execution { .. } => "EXECUTION_MISMATCH",
            Self::ViewInstantMismatch { .. } => "VIEW_INSTANT_MISMATCH",
            Self::InstantRegression { .. } => "INSTANT_REGRESSION",
            Self::BarStoreUnfit(_) => "BAR_STORE_UNFIT",
            Self::Calendar(_) => "CALENDAR_REFUSED",
            Self::PlanRefused(_) => "PLAN_REFUSED",
            Self::Tape(_) => "TAPE_REFUSED",
            Self::Snapshot(_) => "SNAPSHOT_INVALID",
            Self::OrphanLot { .. } => "ORPHAN_LOT",
            Self::ContractViolated { .. } => "CONTRACT_VIOLATED",
            Self::Internal(_) => "INTERNAL",
        }
    }

    /// Whether a decision call refuses as a whole for this: the caller's
    /// inputs, or the sequence every lot shares. Any other refusal of one
    /// lot's decision is that lot's (module doc, "Contradictions").
    const fn is_callers(&self) -> bool {
        matches!(
            self,
            Self::SeqExhausted
                | Self::SeqRegression { .. }
                | Self::WriterFenced
                | Self::ViewInstantMismatch { .. }
                | Self::InstantRegression { .. }
                | Self::Calendar(_)
                | Self::Command { .. }
                | Self::UnknownPosition { .. }
                | Self::AccountGatesMissing { .. }
                | Self::PositionRevisionMissing { .. }
                | Self::BarStoreUnfit(_)
                | Self::ScaleMismatch(_)
        )
    }
}

fn tape_error(error: impl core::fmt::Display) -> ManageError {
    ManageError::Tape(error.to_string())
}

fn plan_error(error: impl core::fmt::Display) -> ManageError {
    ManageError::PlanRefused(error.to_string())
}

// ── packages ─────────────────────────────────────────────────────────────────

/// How a package's lots are managed.
#[derive(Clone, Debug)]
enum Grid {
    /// `SWING_PM_V1`: the §7-1 lattice with these thresholds.
    Swing(Box<StrategyParams>),
    /// `ACC_PM_V1`: no stop, no lattice (`STRATEGY.md` §7-2, not this slice).
    Accumulate,
}

/// One loaded package, as management reads it.
#[derive(Clone, Debug)]
struct PmPackage {
    abi: SemanticAbiV1,
    trigger_tf: Timeframe,
    grid: Grid,
    /// The exit forecast's knobs: the Python defaults, with the ⑥.5
    /// conviction threshold the package declares under `SWING_PM_V2`
    /// (`ManageParams.pyramid_conviction_add_thr` was the forecast's `add_thr`
    /// in the Python, so the one number gates the add and the ⑥ defer alike).
    forecast: ExitForecastParams,
    /// §7-1 ① 선제손절's confirm count and RVOL floor.
    anticipatory: Anticipatory,
    /// `STRATEGY.md` §4-1 집중관찰 (`SWING_PM_V2`); `None` = the package
    /// declares none (`SWING_PM_V1`): ① counts every close as before §4-1.
    focus: Option<FocusPolicy>,
    /// `STRATEGY.md` §4-1 invalidation model (`SWING_PM_V3`); `None` = the
    /// package declares none (module doc, "Invalidation model").
    invalidation: Option<InvalidationPolicy>,
    /// `SWING_PM_V4`'s structure reading (`STRATEGY.md` §7, PLAN STR-28);
    /// `None` = the package manages by an earlier grid.
    ladder: Option<LadderSpec>,
}

/// How a `SWING_PM_V4` package reads structure ([`ladder_facts`]).
#[derive(Clone, Copy, Debug)]
struct LadderSpec {
    /// Completed bars each side of a confirmed low.
    pivot_bars: usize,
    /// The series stage 1 reads (break-even only).
    intraday_tf: Timeframe,
    /// The ladder profile's instrument cap (`ladder_profile_notional_cap_pct`,
    /// ppm of the sizing base) a profile lot's ⑥.5 add is held to instead of
    /// the account's per-instrument cap (정민님 X6, 2026-10-13); `None` = the
    /// package declares no profile (`SWING_PM_V4`).
    profile_notional_cap_ppm: Option<u32>,
    /// The round trip break-even adds (`ladder_breakeven_cost_bps`).
    breakeven_cost_bps: u32,
    /// STR-32 WP6: the discovery rule of a package pinning
    /// `SETUP_SCENARIO_FACTORY_V2` — its lots are managed by their playbook's
    /// PM variant (`stock_strategy::playbook::pm`) instead of the ladder's
    /// raise stages; `None` for every other package.
    playbooks: Option<DiscoveryRule>,
}

/// A package's §4-1 invalidation model (`SWING_PM_V3`, module doc
/// "Invalidation model").
#[derive(Clone, Copy, Debug)]
struct InvalidationPolicy {
    /// Closes in a row under `X` that confirm the break.
    confirm_bars: u32,
    /// How far under `X`, in bp of it, a close must be.
    buffer_bps: u32,
}

/// §7-1 조기청산 ① 선제손절's parameters.
#[derive(Clone, Copy, Debug)]
struct Anticipatory {
    /// Closes in a row under the level.
    confirm: u32,
    /// The RVOL floor.
    rvol_min: f64,
}

impl Anticipatory {
    /// `SWING_PM_V1`: `STRATEGY.md` §7-1's literals.
    const LITERAL: Anticipatory = Anticipatory {
        confirm: ANTICIPATORY_CONFIRM_POLLS,
        rvol_min: ANTICIPATORY_RVOL_MIN,
    };
}

/// A package's §4-1 focus watch (module doc, "Focus").
#[derive(Clone, Copy, Debug)]
struct FocusPolicy {
    /// Half-width of every zone, in ATR.
    band_atr: Ratio,
}

/// A ppm statistic threshold as the `f64` the forecast compares in: an exact
/// quotient of two integers, so `1_200_000 / 10⁶` is the literal `1.2`.
fn ppm_f64(value: u32) -> f64 {
    f64::from(value) / f64::from(PPM)
}

/// `SWING_PM_V1` / `SWING_PM_V2` as the lattice's thresholds — the one place
/// a package's position policy becomes `StrategyParams`.
///
/// Every field is the IR's: `EXPAND_DEFAULTS` writes every key of the grammar
/// into the normalized IR (the declared value, else the pinned definition's),
/// `stock_strategy::policy_params` reads them as exact ppm, and nothing is
/// filled in here. The grammar's ranges keep every rung reachable (`> 0`
/// wherever zero would switch one off), so both ATR legs are always on. ⑥.5's
/// values are the package's under `SWING_PM_V2` (`STRATEGY.md` §4-1 J) and
/// §7-1's literals under `SWING_PM_V1`, which declares none.
fn swing_params(declared: &SwingPmParams) -> Result<StrategyParams, PositionError> {
    let ppm = |value: u32| Ratio::new(i64::from(value), i64::from(PPM));
    Ok(StrategyParams {
        tp1_r: ppm(declared.tp1_r_ppm())?,
        tp1_fraction: ppm(declared.tp1_fraction_ppm())?,
        tp1_anchor: match declared.tp1_anchor() {
            DeclaredAnchor::RMultiple => Tp1Anchor::RMultiple,
            DeclaredAnchor::StructureTarget => Tp1Anchor::StructureTarget,
        },
        tp2_r: ppm(declared.tp2_r_ppm())?,
        tp2_fraction: ppm(declared.tp2_fraction_ppm())?,
        trail_r: ppm(declared.trail_r_ppm())?,
        chandelier_mult: Some(ppm(declared.chandelier_atr_ppm())?),
        runner_structure_buffer_atr_mult: Some(ppm(
            declared.runner_structure_buffer_atr_mult_ppm()
        )?),
        breakeven_arm_r: ppm(declared.breakeven_fallback_mfe_r_ppm())?,
        breakeven_lock_r: ppm(declared.breakeven_lock_r_ppm())?,
        structure_arm_r: ppm(declared.structure_arm_r_ppm())?,
        structure_stop_below: ppm(declared.structure_stop_below_ppm())?,
        giveback_arm_r: ppm(declared.giveback_arm_r_ppm())?,
        giveback_frac: ppm(declared.giveback_frac_ppm())?,
        reverse_signal_min_mfe_r: ppm(declared.reverse_signal_min_mfe_r_ppm())?,
        reverse_signal_min_axes: declared.reverse_signal_min_axes(),
        time_stop_stall_bars: declared.time_stop_stall_bars(),
        time_stop_min_mfe_r: ppm(declared.time_stop_min_mfe_r_ppm())?,
        trail_defer_danger_r: ppm(declared.trail_defer_danger_r_ppm())?,
        holding_limit_trading_days: declared.holding_limit_trading_days(),
        pyramid: match declared.v2() {
            Some(v2) => PyramidParams {
                arm_r: ppm(v2.pyramid_arm_mfe_r_ppm())?,
                max_adds: v2.pyramid_max_adds(),
                size_ratio: ppm(v2.pyramid_size_ratio_ppm())?,
            },
            // `SWING_PM_V1` declares no pyramid key: §7-1's literals.
            None => PyramidParams::canonical()?,
        },
        ladder: None,
    })
}

/// The forecast knobs, ① and the focus watch a swing package declares
/// (`SWING_PM_V2`), or the §7-1 literals and no focus (`SWING_PM_V1`).
fn swing_watch(
    declared: &SwingPmParams,
) -> Result<(ExitForecastParams, Anticipatory, Option<FocusPolicy>), PositionError> {
    let canonical = ExitForecastParams::canonical();
    let Some(v2) = declared.v2() else {
        return Ok((canonical, Anticipatory::LITERAL, None));
    };
    Ok((
        ExitForecastParams {
            add_thr: ppm_f64(v2.pyramid_conviction_min_ppm()),
            ..canonical
        },
        Anticipatory {
            confirm: v2.anticipatory_confirm_bars(),
            rvol_min: ppm_f64(v2.anticipatory_rvol_min_ppm()),
        },
        Some(FocusPolicy {
            band_atr: Ratio::new(i64::from(v2.focus_band_atr_ppm()), i64::from(PPM))?,
        }),
    ))
}

/// `SWING_PM_V4` as the lattice's thresholds: the ladder
/// (`stock_position::policies::ladder`) with the package's values, the ③.42
/// reverse signal's, and the add's depth and size. The earlier grid's fields
/// are `StrategyParams::canonical()`'s and are not read under a ladder (the
/// walk branches on `ladder` right after ③).
pub(crate) fn ladder_params(declared: &SwingLadderParams) -> Result<StrategyParams, PositionError> {
    let ppm = |value: u32| Ratio::new(i64::from(value), i64::from(PPM));
    let canonical = StrategyParams::canonical()?;
    let size_ratio = ppm(declared.pyramid_size_ratio_ppm())?;
    Ok(StrategyParams {
        reverse_signal_min_mfe_r: ppm(declared.reverse_signal_min_mfe_r_ppm())?,
        reverse_signal_min_axes: declared.reverse_signal_min_axes(),
        pyramid: PyramidParams {
            arm_r: canonical.pyramid.arm_r,
            max_adds: declared.pyramid_max_adds(),
            size_ratio,
        },
        ladder: Some(LadderParams {
            cushion_atr: ppm(declared.cushion_atr_ppm())?,
            breakeven_fallback_mfe_r: ppm(declared.breakeven_fallback_mfe_r_ppm())?,
            breakeven_cost: Ratio::new(i64::from(declared.breakeven_cost_bps()), 10_000)?,
            overheat_atr: ppm(declared.pyramid_overheat_atr_ppm())?,
            max_adds: declared.pyramid_max_adds(),
            size_ratio,
            pivot_bars: usize::try_from(declared.pivot_bars()).unwrap_or(usize::MAX),
        }),
        ..canonical
    })
}

/// The forecast knobs, ① and the focus watch of a `SWING_PM_V4` package: the
/// forecast's defaults (no conviction gate — the structural add reads no
/// lean), the package's ① and focus.
fn ladder_watch(
    declared: &SwingLadderParams,
) -> Result<(ExitForecastParams, Anticipatory, Option<FocusPolicy>), PositionError> {
    Ok((
        ExitForecastParams::canonical(),
        Anticipatory {
            confirm: declared.anticipatory_confirm_bars(),
            rvol_min: ppm_f64(declared.anticipatory_rvol_min_ppm()),
        },
        Some(FocusPolicy {
            band_atr: Ratio::new(i64::from(declared.focus_band_atr_ppm()), i64::from(PPM))?,
        }),
    ))
}

fn load(package: &VerifiedPackage) -> Result<PmPackage, ManageError> {
    let compiled = &package.compiled;
    let ir = &compiled.frozen.ir;
    let unreadable = |reason: String| ManageError::PackageUnreadable {
        package_hash: compiled.package_hash.clone(),
        reason,
    };
    let declared = position_policy_params(ir).map_err(|error| unreadable(error.to_string()))?;
    let invalidation = match &declared {
        PositionPolicyParams::Swing(declared) => declared.v3().map(|v3| InvalidationPolicy {
            confirm_bars: v3.invalidation_confirm_bars(),
            buffer_bps: v3.invalidation_confirm_buffer_bps(),
        }),
        PositionPolicyParams::Ladder(declared) => Some(InvalidationPolicy {
            confirm_bars: declared.v3().invalidation_confirm_bars(),
            buffer_bps: declared.v3().invalidation_confirm_buffer_bps(),
        }),
        PositionPolicyParams::Accumulate(_) => None,
    };
    let ladder = match &declared {
        PositionPolicyParams::Ladder(declared) => Some(LadderSpec {
            pivot_bars: usize::try_from(declared.pivot_bars())
                .map_err(|_| unreadable("ladder_pivot_bars does not fit".to_owned()))?,
            intraday_tf: declared.intraday_tf(),
            profile_notional_cap_ppm: declared.profile().map(|profile| profile.notional_cap_ppm()),
            breakeven_cost_bps: declared.breakeven_cost_bps(),
            // The playbook PM: a V2 playbook package, or a PB-EVT version it manages
            // (`playbook::playbook_pm`, lead 46 C3 review 3).
            playbooks: stock_strategy::playbook::playbook_pm(ir)
                .then(|| ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of))
                .flatten(),
        }),
        _ => None,
    };
    let (grid, (forecast, anticipatory, focus)) = match declared {
        PositionPolicyParams::Swing(declared) => (
            Grid::Swing(Box::new(
                swing_params(&declared).map_err(|error| unreadable(error.to_string()))?,
            )),
            swing_watch(&declared).map_err(|error| unreadable(error.to_string()))?,
        ),
        PositionPolicyParams::Ladder(declared) => (
            Grid::Swing(Box::new(
                ladder_params(&declared).map_err(|error| unreadable(error.to_string()))?,
            )),
            ladder_watch(&declared).map_err(|error| unreadable(error.to_string()))?,
        ),
        PositionPolicyParams::Accumulate(_) => (
            Grid::Accumulate,
            (ExitForecastParams::canonical(), Anticipatory::LITERAL, None),
        ),
    };
    // The lots are managed by the order the package declares, or not at all.
    let priority = exit_policy_priority(ir).map_err(|error| unreadable(error.to_string()))?;
    let declared = match &grid {
        Grid::Swing(params) if params.ladder.is_some() => priority == ExitPriority::StructureLadder,
        Grid::Swing(_) => priority.order() == LATTICE_ORDER.as_slice(),
        Grid::Accumulate => priority == ExitPriority::Accumulate,
    };
    if !declared {
        return Err(unreadable(format!(
            "exit priority {} is not the order this runtime manages by",
            priority.code()
        )));
    }
    Ok(PmPackage {
        abi: compiled.abi.clone(),
        trigger_tf: ir.entry.trigger_tf,
        grid,
        forecast,
        anticipatory,
        focus,
        invalidation,
        ladder,
    })
}

// ── memory ───────────────────────────────────────────────────────────────────

/// What this module knows about one order a lot sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderTrack {
    /// The order state the last execution fact left; `None` = never observed.
    state: Option<OrderState>,
    /// The broker's order id once the venue assigned one (evidence only).
    broker_order_id: Option<OrderId>,
    /// A cancel is wanted, and why.
    cancel_wanted: Option<CancelReason>,
    /// A cancel attempt is in flight — sent here or seen by execd — and the
    /// venue has not refused it.
    cancel_sent: bool,
    /// The fills the order's latest reconciliation counted in its cumulative:
    /// the named `Fill`s execd replays right after it restate shares already
    /// counted (module doc, "Unknown broker truth").
    reconciled_fills: BTreeSet<FillId>,
}

impl OrderTrack {
    const fn issued() -> OrderTrack {
        OrderTrack {
            state: Some(OrderState::Intent),
            broker_order_id: None,
            cancel_wanted: None,
            cancel_sent: false,
            reconciled_fills: BTreeSet::new(),
        }
    }

    /// Whether the order may still work: not filled, cancelled or rejected.
    fn working(&self) -> bool {
        !matches!(
            self.state,
            Some(OrderState::Filled | OrderState::Cancelled | OrderState::Rejected)
        )
    }

    /// Whether a cancel may be sent now: the venue holds the order, which a
    /// filled, cancelled or rejected one no longer is. `None` is an order this
    /// module never saw a fact for — a rung the reducer calls `WORKING` — and
    /// is taken at the reducer's word.
    fn at_venue(&self) -> bool {
        // SB-50-CXL: an order whose answer was lost may be working at the
        // venue — its cancel goes (execd sends it once, evidence only).
        matches!(
            self.state,
            None | Some(
                OrderState::Submitted
                    | OrderState::Ack
                    | OrderState::Partial
                    | OrderState::UnknownRecovery
            )
        )
    }
}

/// The entry, as the lot remembers it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryRecord {
    /// The entry plan's intent id: the entry order's key in the reducer.
    intent_id: String,
    /// The entry decision's `CANDIDATE_TRANSITION` item.
    candidate_item: StepItem,
    /// The entry decision's `SCENARIO_REVISION` item.
    scenario_item: StepItem,
    /// Its link id: the parent of every PM decision of the lot.
    scenario_link: String,
    /// The facts the entry decision read (its root's).
    root_facts: Vec<EventId>,
    /// A share of the entry has filled.
    filled: bool,
}

/// One sell this module issued for the lot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExitTicket {
    cause: Cause,
    /// The plan's purpose.
    purpose: Purpose,
    /// The purpose the reducer registered it under.
    registered: Purpose,
    qty: Qty,
    limit: Option<Price>,
    /// What the gates said when it was issued: a refusal is retried at once
    /// when any of it has changed.
    issued: IssueContext,
    order: OrderTrack,
}

/// The conditions a sell was issued under that a refusal may have been about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IssueContext {
    /// The market's local date of the decision: a new one is a new session.
    date: NaiveDate,
    /// Broker truth for the instrument was `MATCHED` and valid.
    truth_fresh: bool,
    /// The session said `HALTED`.
    halted: bool,
    /// IN-0064: what could stop a protective sell from executing at all when
    /// it went out ([`ProtectionLock`]); absent when nothing did, so every
    /// sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lock: Option<ProtectionLock>,
    /// The session the sell goes out for (정민님 결정 ⑦): an extended
    /// session's after an after-hours breach ([`ext_step`]). Absent when
    /// `REGULAR`, so every sidecar written before reads and writes as it did.
    #[serde(default, skip_serializing_if = "OrderSession::is_regular")]
    session: OrderSession,
    /// D-7 (lead 46 2026-10-13): the session phase the decision read — with
    /// `matching`, what a `SESSION_CLOSED` refusal waits on: either changing
    /// (the open, the closing call, the end of matching) ends its backoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    phase: Option<SessionState>,
    /// D-7: the order's session was matching (an extended session's: its
    /// broker window).
    #[serde(default)]
    matching: bool,
    /// D-7: the market event and the quote were within what a protective
    /// sell is held to — what a `MARKET_STALE`/quote refusal waits on.
    #[serde(default)]
    fresh: bool,
    /// D-7: the account's venue took orders ([`AccountGates::order_capable`]) —
    /// what an `ORDER_CAPABILITY_DOWN` refusal waits on.
    #[serde(default)]
    capable: bool,
}

/// What a protective sell's refusal was about (D-7, lead 46 2026-10-13): the
/// one axis of the [`IssueContext`] that makes two refusals the same episode
/// and whose release ends the backoff — at once, the count with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefusalAxis {
    /// Broker truth (`AccountTruth`, `PositionTruth`, `ReconcileState`).
    Truth,
    /// The instrument's halt (`InstrumentStatus`).
    Halt,
    /// The session's matching (`SESSION_CLOSED`).
    Session,
    /// Market and quote freshness (`MarketFreshness`, `QuoteFreshness`).
    Freshness,
    /// The venue's order capability (`ORDER_CAPABILITY_DOWN`).
    Capability,
    /// `STALE_POSITION_REVISION`: its own rule (`back_off`, 78b9eab5).
    Stale,
    /// A gate a protective sell is never held by — kill, mode approval,
    /// buying power: a contract breach, escalated
    /// (`PROTECTIVE_SELL_GATE_BREACH`), waited out like the rest.
    Breach,
    /// A broker rejection, the tick or lot grid, anything else: the same
    /// order would be refused the same way, so the date and the doubling wait.
    Other,
}

/// The axis of `refusal` ([`RefusalAxis`]): its code's preflight check.
fn refusal_axis(refusal: &str) -> RefusalAxis {
    use stock_execution::CheckId;
    let code = refusal_code(refusal);
    match code.as_str() {
        // The runtime's own names for the same conditions.
        "TRUTH_NOT_FRESH" => return RefusalAxis::Truth,
        "HALTED" => return RefusalAxis::Halt,
        _ => {}
    }
    let Some(deny) = DenyReason::ALL.into_iter().find(|deny| deny.code() == code) else {
        return RefusalAxis::Other;
    };
    match deny {
        DenyReason::SessionClosed => return RefusalAxis::Session,
        DenyReason::OrderCapabilityDown => return RefusalAxis::Capability,
        _ => {}
    }
    match deny.check() {
        Some(CheckId::AccountTruth | CheckId::PositionTruth | CheckId::ReconcileState) => {
            RefusalAxis::Truth
        }
        Some(CheckId::InstrumentStatus) => RefusalAxis::Halt,
        Some(CheckId::MarketFreshness | CheckId::QuoteFreshness) => RefusalAxis::Freshness,
        Some(CheckId::PositionRevision) => RefusalAxis::Stale,
        Some(CheckId::Kill | CheckId::ModeApproval | CheckId::BuyingPower) => RefusalAxis::Breach,
        _ => RefusalAxis::Other,
    }
}

impl IssueContext {
    /// The same episode for a refusal on `axis` (D-7): the same trading
    /// date, lock and session, and the same value on the axis itself — never
    /// on another axis (broker truth flipping on the refusal's own event does
    /// not restart the count of a refusal about something else).
    fn same_for(&self, other: &IssueContext, axis: RefusalAxis) -> bool {
        self.date == other.date
            && self.lock == other.lock
            && self.session == other.session
            && match axis {
                RefusalAxis::Truth => self.truth_fresh == other.truth_fresh,
                RefusalAxis::Halt => self.halted == other.halted,
                RefusalAxis::Session => {
                    self.phase == other.phase && self.matching == other.matching
                }
                RefusalAxis::Freshness => self.fresh == other.fresh,
                RefusalAxis::Capability => self.capable == other.capable,
                RefusalAxis::Stale | RefusalAxis::Breach | RefusalAxis::Other => true,
            }
    }

    /// What `self` (the decision now) says of a backoff issued under
    /// `issued` for a refusal on `axis`: released — the condition the
    /// refusal was about cleared (D-7, lead 46: a protective sell goes as
    /// soon as what blocked it clears).
    fn releases(&self, issued: &IssueContext, axis: RefusalAxis) -> bool {
        match axis {
            RefusalAxis::Truth => self.truth_fresh && !issued.truth_fresh,
            RefusalAxis::Halt => issued.halted && !self.halted,
            RefusalAxis::Session => self.phase != issued.phase || self.matching != issued.matching,
            RefusalAxis::Freshness => self.fresh && !issued.fresh,
            RefusalAxis::Capability => self.capable && !issued.capable,
            RefusalAxis::Stale | RefusalAxis::Breach | RefusalAxis::Other => false,
        }
    }
}

/// IN-0064 (`plan/LIVE.md`): what can stop a protective sell from executing
/// at all — recorded as `FAILED_TO_EXECUTE_PROTECTION` when such a sell is
/// refused, and cleared on the first decision it no longer holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProtectionLock {
    /// The session said `HALTED`.
    #[serde(rename = "HALTED")]
    Halted,
    /// A KRX VI single-price call is in force.
    #[serde(rename = "VI_SINGLE_PRICE")]
    ViSinglePrice,
    /// KR: the lot's mark is at or under the session's 하한가
    /// ([`InstrumentGates::price_band`]) — a sell rests behind the limit.
    #[serde(rename = "LOWER_LIMIT_LOCK")]
    LowerLimitLock,
}

impl ProtectionLock {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ProtectionLock::Halted => "HALTED",
            ProtectionLock::ViSinglePrice => "VI_SINGLE_PRICE",
            ProtectionLock::LowerLimitLock => "LOWER_LIMIT_LOCK",
        }
    }
}

/// A protective sell refused before any venue worked it, and when the next
/// one may go (`REISSUE_BACKOFF_*`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Backoff {
    /// The refusal, as preflight or the broker stated it.
    refusal: String,
    /// Refusals in a row under an unchanged context.
    refusals: u32,
    /// No protective sell is issued before this instant.
    until_ns: i64,
    /// The context the refused sell was issued under.
    context: IssueContext,
    /// A `STALE_POSITION_REVISION` repeat's escalation was recorded for
    /// this backoff: the holds while it runs record nothing more — one
    /// escalation per repeat (module doc, "Re-issue backoff"). Absent while
    /// false, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    surfaced: bool,
}

/// A protective sell refused `STALE_POSITION_REVISION` (module doc,
/// "Re-issue backoff"), waiting for the engine clock to issue it again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reissue {
    /// The refused sell's intent id.
    refused: String,
    /// The refused sell's cause, which the re-issue keeps.
    cause: Cause,
}

/// A recorded hold, so the same one is not recorded twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HoldMark {
    cause: Cause,
    reason: HoldReason,
}

/// The runner's management memory beside a lot's reducer state — the
/// `position_state` sidecar: what the §7-1 lattice needs that the reducer does
/// not carry, and the lot's order and tape bookkeeping.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManageMemory {
    market: MarketId,
    book: EconomicBook,
    candidate_id: CandidateId,
    entry: EntryRecord,
    /// Buy orders by intent id: the entry, and any rung order the reducer
    /// asked to cancel.
    buys: BTreeMap<String, OrderTrack>,
    /// Sells by intent id.
    exits: BTreeMap<String, ExitTicket>,
    stage: LadderStage,
    high_water: Option<Price>,
    first_fill_ns: Option<i64>,
    sessions_seen: u32,
    last_session: Option<NaiveDate>,
    entry_date: Option<NaiveDate>,
    atr_at_entry: Option<Price>,
    target_at_entry: Option<Price>,
    entry_structure_lo: Option<Price>,
    /// Bar decisions in a row whose close was below `entry_structure_lo`
    /// (`STRATEGY.md` §7-1 조기청산 ① "연속 3폴", the legacy
    /// `AnticipatoryState.below_streak`): the exit forecast's thesis input
    /// (module doc, "Exit forecast"). Absent from the document while zero,
    /// so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "is_zero")]
    below_streak: u32,
    last_bar_end_ns: Option<i64>,
    last_mutation_link: Option<String>,
    /// The facts of the breach that armed the protection deadline.
    breach_facts: Vec<EventId>,
    last_hold: Option<HoldMark>,
    /// Human protective commands acted on, each with the sell that answers
    /// it; a command whose sell ends unfilled is dropped from here and acted
    /// on again when the runner presents it.
    protect_commands: BTreeMap<String, String>,
    /// Execution facts that arrived while broker truth was unknown, in
    /// arrival order, applied once a reconciliation resolves it.
    deferred: Vec<ExecutionFact>,
    /// The protective re-issue backoff, while one is running.
    backoff: Option<Backoff>,
    /// A `LEDGER_BEHIND` escalation was recorded and the ledger has not
    /// caught up since.
    ledger_behind: bool,
    /// A `RECONCILE_UNREPRESENTABLE` escalation was recorded and no answer
    /// since has been stated in the lot's books and left it out of
    /// `UNKNOWN_RECOVERY` — one escalation per episode, frozen or not.
    reconcile_stuck: bool,
    /// The lot is frozen on a `LOT_CONTRADICTION` (escalated once): its books
    /// could not take an execution fact, and only a reconciliation they agree
    /// with lifts it.
    contradicted: bool,
    closed: bool,
    /// A capital action of the lot was refused and escalated (LIVE-12); cleared when
    /// one applies. Absent = false, so a lot no action reached keeps its bytes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ca_refused: bool,
    /// When this session's prices were first suspected of a capital action the lot has
    /// not taken (LIVE-12 3b): the start of a US gap's wait for a fresh holding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ca_suspect_since: Option<i64>,
    /// A starter lot's ladder bookkeeping (`STRATEGY.md` §5-2), or a setup
    /// ladder's ([`LadderOrigin::Setup`]); absent for a
    /// single-leg lot. Absent from the document when absent, so every
    /// single-leg sidecar reads and writes exactly as before the ladder: a
    /// document from before it is a single-leg lot, which is what it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ladder: Option<LadderMemory>,
    /// The stop an add's fills re-anchored the lot's management R to
    /// (⑥.5; the Python `_grow_pyramid_position`'s `initial_stop = new_stop`).
    /// Absent from the document until a lot first pyramids, so every sidecar
    /// written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    risk_anchor: Option<Price>,
    /// The §4-1 focus zones the lot is in (module doc, "Focus"), in
    /// [`LevelKind::ALL`] order, each with the level and the instant it was
    /// entered. Only a `SWING_PM_V2` lot ever has one; absent from the
    /// document while empty, so every sidecar written before it — and every
    /// `SWING_PM_V1` lot's — reads and writes as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    focus: Vec<FocusMark>,
    /// §4-1 the invalidation line's close confirmation so far (`SWING_PM_V3`,
    /// module doc "Invalidation model"); absent until the first closing
    /// judgement, so every sidecar written before it reads as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x_confirm: Option<XConfirm>,
    /// §4-1 US: the latest trading day whose judgement instant had no print a
    /// decision may read (`X_CONFIRM_NOT_READY`, module doc "Invalidation
    /// model"). That day counts as judged — no later print of it is judged —
    /// and leaves [`XConfirm`]'s run of closes as it was. Absent until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x_not_ready: Option<NaiveDate>,
    /// §4-1 EXIT_BY_AVG decided — its cause. Kept until the lot is closed: a
    /// held exit, or one whose sell ended without emptying the lot, is tried
    /// again on every later price, and no new risk is taken meanwhile
    /// ([`HoldReason::ScenarioInvalidated`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    x_exit: Option<Cause>,
    /// §4-1 "사다리 leg 가 X 위에 대기 중이면 time-stop 을 세지 않는다": the
    /// sessions after the entry's in which a ladder leg was still waiting; the
    /// time-stop's `bars_held` leaves them out. Only a `SWING_PM_V3` lot counts
    /// them; absent while zero.
    #[serde(default, skip_serializing_if = "is_zero")]
    ladder_wait_sessions: u32,
    /// `SWING_PM_V4`: the end of the daily higher low the last structural add
    /// used, so one higher low brings at most one add (`STRATEGY.md` §7-1b);
    /// absent until an add.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ladder_add_pivot_ns: Option<i64>,
    /// A whole protective sell refused `STALE_POSITION_REVISION`, to be
    /// issued again by the next engine clock (module doc, "Re-issue
    /// backoff"); absent otherwise, so every sidecar written before it reads
    /// and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reissue: Option<Reissue>,
    /// A PB-BRK lot's breakout ([`BreakoutMark`]): its pivot — the scenario's `E` — frozen
    /// at the entry, and the breakout bar frozen at the first decision after the fill, for
    /// the failed-breakout exit ([`failed_breakout`]) and the PM-BRK add; absent for every
    /// other lot, so every sidecar written before it reads and writes as it did (an older
    /// binary refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    breakout: Option<BreakoutMark>,
    /// A held playbook lot's zone machine (TRADING-PIPELINE §12-1, SB-74 B; [`ZoneMemory`]);
    /// absent until its first actionable decision after the fill, and for every other lot,
    /// so every sidecar written before it reads and writes as it did (an older binary
    /// refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    zone: Option<ZoneMemory>,
    /// STR-32 WP8: the lot's trigger entries by intent — its own entry when
    /// its limit chases above `E`, a starter's main entry — each with the
    /// instant it was sent; the clock cancels what is unfilled
    /// [`ENTRY_UNFILLED_CANCEL_NS`] later. Kept in the sidecar, so a restart
    /// cancels on the same clock. Absent while empty: every sidecar written
    /// before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    trigger_entries: BTreeMap<String, i64>,
    /// A held playbook lot's core invalidation (정민님 §19 ⑨, [`InvalidMemory`]); absent for
    /// every other lot, so every sidecar written before it reads and writes as it did (an older
    /// binary refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    invalid: Option<InvalidMemory>,
    /// TRADING-PIPELINE §7-3: the playbook of the support scenario the lot was entered on
    /// (`Playbook::code`, `PB_PULL`) — its PM variant and core invalidation are that playbook's,
    /// never the pair's ([`lot_playbook`]); absent for every other lot, so every sidecar written
    /// before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    support_playbook: Option<String>,
    /// STR-32 §2 PB-MOM: the structure low of the lot's first session ([`mom_day_low`]), frozen at
    /// the first decision after that session — the swing's hard stop from then on, offered
    /// raise-only ([`playbook_stop`]); absent for every other lot, so every sidecar written before
    /// it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mom_day_low: Option<Price>,
    /// CODEMAP A11 (정민님 "모르는 값 금지·원인 명시"): each judgement the M1 lane could not feed —
    /// `<judgement>:M1_LANE_EMPTY` ([`UNJUDGED_M1_LANE_EMPTY`]: the zone retest, the breakout bar,
    /// PB-MOM's M3 trail and day low) — with the instant it was first noticed; cleared when the
    /// lane feeds it again ([`note_unjudged`]). Absent while empty, so every sidecar written
    /// before it reads and writes as it did; the desk shows it with the raw sidecar.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unjudged: BTreeMap<String, i64>,
}

/// What a playbook lot's core invalidation keeps (§19 ⑨, [`invalid_step`]): the scenario's `E`
/// at the entry, PB-MOM's entry bar low and PB-EVT's gap midpoint once frozen, and every
/// condition that held — once each, a raise's level offered again at every later decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InvalidMemory {
    level: Price,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_bar_low: Option<Price>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gap_mid: Option<Price>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    held: Vec<InvalidMark>,
}

/// One core invalidation that held: its code, when, a raise's level, and the reading.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InvalidMark {
    code: String,
    at_ns: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    raise_to: Option<Price>,
    detail: String,
}

/// The §4-1 close confirmation of a lot's `X` (module doc, "Invalidation
/// model").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct XConfirm {
    /// The trading day of the latest closing judgement.
    pub date: NaiveDate,
    /// Closes in a row under `X` before `date` (each its day's last judgement).
    pub closes_before: u32,
    /// The latest judgement on `date`: under `X × (1 − buffer)`.
    pub broken: bool,
    /// The print the latest judgement on `date` read — the close it stands
    /// in for (KR: the last trade before the closing call; US: the latest
    /// trade at the judgement instant, the regular session's completion less
    /// [`US_CLOSE_JUDGEMENT_LEAD_MINUTES`]). Absent in a document from before
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<Price>,
    /// `date`'s actual `D1` close, set beside [`XConfirm::price`] once that
    /// bar completed: the approximation's error, recorded (§4-1 "근사 오차는
    /// 다음 날 실제 종가와 대조해 기록").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_close: Option<Price>,
}

/// Why a §4-1 lot never re-arms a leg again (module doc, "Invalidation
/// model").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum RearmOff {
    /// The kill switch engaged: a resumption after a human stop is a new
    /// decision, never an automatic re-arm (§4-1 "kill 해제 뒤 자동 재무장하지
    /// 않는다").
    #[serde(rename = "KILL")]
    Kill,
    /// The candidate's scenario closed (superseded, stale evidence, demoted,
    /// expired, invalidated): no scenario, no re-arm (§4-1 "시나리오 유효").
    #[serde(rename = "SCENARIO_CLOSED")]
    ScenarioClosed,
}

/// One focus zone a lot is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FocusMark {
    /// The level's kind.
    pub kind: LevelKind,
    /// The level, as it was when the zone was entered.
    pub level: Price,
    /// When the zone was entered (`FOCUS_ENTER`).
    pub since_ns: i64,
}

/// What a lot with planned rungs — a starter lot, or a setup ladder's —
/// remembers about its plan beside the reducer's rungs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LadderMemory {
    /// The plan is a setup ladder's (`plan/impl/STR-31-setups.md` §4,
    /// [`LadderOrigin::Setup`]): the lot's entry is its candidate's entry,
    /// which moves the candidate as a single leg's does, and no main entry
    /// waits. Absent from the document for a starter lot, which is what every
    /// document from before it holds.
    #[serde(default, skip_serializing_if = "is_false")]
    setup: bool,
    /// The main entry's intent, once it was sent: its first fill moves the
    /// candidate to `ACTIVE`, its unfilled end back to `WATCH`.
    main_intent: Option<String>,
    /// The main entry's first fill was reported to the scan.
    main_filled: bool,
    /// The main entry's end was reported to the scan (`ACTIVE` or released).
    main_settled: bool,
    /// The scenario ended invalidated and the lot's exit has not been sent:
    /// every later price tries it again.
    exit_wanted: bool,
    /// §4-1 (`SWING_PM_V3`): the scenario's Horizon frozen at the entry — the
    /// legs are planned, re-armed and kept after the main entry only before
    /// it. Absent for every other lot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    horizon_ns: Option<i64>,
    /// §4-1 재무장: the trading day each ladder leg's order was sent, by intent
    /// id — a `DAY` leg that expired unfilled is re-armed only on a later day.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    leg_sent_on: BTreeMap<String, NaiveDate>,
    /// §4-1 재무장: when each of those orders ended cancelled, by intent id
    /// (the fact's instant). Only an end at or after its sent day's session
    /// completion is the `DAY` expiry a leg re-arms on; an earlier end is
    /// somebody's cancel — execd's kill sweep, an operator, a drain.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    leg_ended_at: BTreeMap<String, i64>,
    /// §4-1: re-arming is over for the lot, and why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rearm_off: Option<RearmOff>,
    /// A ladder profile's lot ([`LadderOrigin::Profile`]): its legs live this
    /// many trading days after the entry's fill. Absent for every other lot,
    /// so their documents read and write as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_leg_ttl_sessions: Option<u32>,
    /// A ladder profile's legs that went or ended short of their plan, by rung
    /// id, one record per attempt (`ladder_leg_cash_short` when sent for what
    /// the cash paid, `ladder_leg_partial` when its order ended part-filled —
    /// STR-31 v1.15-b rules 3 and 5): a leg that bought nothing is re-armed as
    /// any leg (and capped again if the cash is still short); one that bought
    /// some is done — v1 re-arms none of its unbought shares.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    short_legs: BTreeMap<String, Vec<ShortLeg>>,
}

/// A ladder profile's leg that ended short of its plan (STR-31 v1.15-b).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ShortLeg {
    /// `ladder_leg_partial` (its order ended part-filled) or
    /// `ladder_leg_cash_short` (sent for what the cash paid).
    cause: String,
    /// The leg's planned shares.
    planned: i64,
    /// The shares it bought (`partial`) or was sent for (`cash_short`).
    shares: i64,
}

/// `ladder_leg_partial`: a profile leg's order ended part-filled.
const LADDER_LEG_PARTIAL: &str = "ladder_leg_partial";
/// `ladder_leg_cash_short`: a profile leg went out for what the cash paid.
const LADDER_LEG_CASH_SHORT: &str = "ladder_leg_cash_short";

/// A false flag is left out of the sidecar document.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
}

/// A zero counter is left out of the sidecar document.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl ManageMemory {
    /// Whether the lot is a starter lot (`STRATEGY.md` §5-2): its entry is the
    /// starter, its plan the main entry and the ladder legs. A setup ladder's
    /// lot plans legs too but is not one: its entry is the candidate's own
    /// ([`LadderOrigin::Setup`]).
    pub const fn is_starter(&self) -> bool {
        matches!(&self.ladder, Some(ladder) if !ladder.setup)
    }

    /// Whether `intent_id` is one of the lot's buy orders — the entry or a
    /// rung's.
    pub fn owns_buy(&self, intent_id: &str) -> bool {
        self.buys.contains_key(intent_id)
    }

    /// Where the lot sits on the take-profit ladder.
    pub const fn stage(&self) -> LadderStage {
        self.stage
    }

    /// Highest bar high seen since the entry filled.
    pub const fn high_water(&self) -> Option<Price> {
        self.high_water
    }

    /// Distinct trading sessions the lot was observed in while holding.
    pub const fn sessions_seen(&self) -> u32 {
        self.sessions_seen
    }

    /// `bars_held`: sessions observed after the first (entry day = bar 0).
    pub const fn bars_held(&self) -> Option<u32> {
        self.sessions_seen.checked_sub(1)
    }

    /// The entry's trading day, when the calendar knew it.
    pub const fn entry_date(&self) -> Option<NaiveDate> {
        self.entry_date
    }

    /// Daily ATR frozen at the entry, on the lot's price grid.
    pub const fn atr_at_entry(&self) -> Option<Price> {
        self.atr_at_entry
    }

    /// The scenario's target frozen at the entry.
    pub const fn target_at_entry(&self) -> Option<Price> {
        self.target_at_entry
    }

    /// The scenario's structural level frozen at the entry — only one below
    /// the entry's limit (module doc, "Exit forecast").
    pub const fn entry_structure_lo(&self) -> Option<Price> {
        self.entry_structure_lo
    }

    /// Bar decisions in a row whose close was below the frozen structural
    /// level (§7-1 ① 연속 관측).
    pub const fn below_streak(&self) -> u32 {
        self.below_streak
    }

    /// The §4-1 focus zones the lot is in (module doc, "Focus").
    pub fn focus(&self) -> &[FocusMark] {
        &self.focus
    }

    /// The candidate the entry came from.
    pub const fn candidate_id(&self) -> &CandidateId {
        &self.candidate_id
    }

    /// The entry intent id.
    pub fn entry_intent(&self) -> &str {
        &self.entry.intent_id
    }

    /// The cause of a sell this module issued.
    pub fn exit_cause(&self, intent_id: &str) -> Option<Cause> {
        self.exits.get(intent_id).map(|ticket| ticket.cause)
    }

    /// Sells still working, by intent id.
    pub fn working_exits(&self) -> Vec<&str> {
        self.exits
            .iter()
            .filter(|(_, ticket)| ticket.order.working())
            .map(|(id, _)| id.as_str())
            .collect()
    }

    /// The lot's latest `POSITION_MUTATION` link.
    pub fn last_mutation_link(&self) -> Option<&str> {
        self.last_mutation_link.as_deref()
    }

    /// Execution facts waiting for the lot's broker truth to be reconciled.
    pub fn deferred(&self) -> &[ExecutionFact] {
        &self.deferred
    }

    /// When the next protective sell may be issued, while a re-issue backoff
    /// runs.
    pub fn reissue_after_ns(&self) -> Option<i64> {
        self.backoff.as_ref().map(|backoff| backoff.until_ns)
    }

    /// Whether the lot is frozen on a `LOT_CONTRADICTION` (module doc,
    /// "Contradictions").
    pub const fn contradicted(&self) -> bool {
        self.contradicted
    }

    /// The stop an add re-anchored the lot's management R to, once it
    /// pyramided (module doc, "Pyramiding").
    pub const fn risk_anchor(&self) -> Option<Price> {
        self.risk_anchor
    }

    /// §4-1 the close confirmation of `X` so far (module doc, "Invalidation
    /// model").
    pub const fn x_confirm(&self) -> Option<XConfirm> {
        self.x_confirm
    }

    /// §4-1 US: the latest trading day whose judgement instant had no print
    /// to judge (`X_CONFIRM_NOT_READY`).
    pub const fn x_not_ready(&self) -> Option<NaiveDate> {
        self.x_not_ready
    }

    /// §4-1 EXIT_BY_AVG decided and not yet sent.
    pub const fn x_exit(&self) -> Option<Cause> {
        self.x_exit
    }

    /// Sessions after the entry's with a ladder leg waiting (§4-1).
    pub const fn ladder_wait_sessions(&self) -> u32 {
        self.ladder_wait_sessions
    }

    /// The §4-1 Horizon frozen at the entry, for a `SWING_PM_V3` starter lot.
    pub fn ladder_horizon_ns(&self) -> Option<i64> {
        self.ladder.as_ref().and_then(|ladder| ladder.horizon_ns)
    }

    /// §4-1 재무장 bookkeeping, read-only (the desk's `thesis`,
    /// `surface_http::runtime::truth`): each ladder leg's intent, the trading
    /// day its order was sent and — once that order ended cancelled — when, by
    /// intent id. Empty for a single-leg lot.
    pub fn ladder_legs(&self) -> Vec<(&str, NaiveDate, Option<i64>)> {
        self.ladder.as_ref().map_or_else(Vec::new, |ladder| {
            ladder
                .leg_sent_on
                .iter()
                .map(|(intent, sent)| {
                    (
                        intent.as_str(),
                        *sent,
                        ladder.leg_ended_at.get(intent).copied(),
                    )
                })
                .collect()
        })
    }

    /// Why re-arming is over for a §4-1 lot (`KILL` · `SCENARIO_CLOSED`, the
    /// sidecar's own codes), if it is.
    pub fn rearm_off(&self) -> Option<&'static str> {
        self.ladder
            .as_ref()
            .and_then(|ladder| ladder.rearm_off)
            .map(|off| match off {
                RearmOff::Kill => "KILL",
                RearmOff::ScenarioClosed => "SCENARIO_CLOSED",
            })
    }

    /// The judgements the M1 lane could not feed, each with the instant first noticed
    /// (`<judgement>:M1_LANE_EMPTY`, CODEMAP A11).
    pub const fn unjudged(&self) -> &BTreeMap<String, i64> {
        &self.unjudged
    }

    /// LIVE-12: a capital action of the lot was refused and escalated
    /// (cleared when one applies).
    pub const fn ca_refused(&self) -> bool {
        self.ca_refused
    }

    /// LIVE-12 3b: when this session's prices were first suspected of a
    /// capital action the lot has not taken.
    pub const fn ca_suspect_since_ns(&self) -> Option<i64> {
        self.ca_suspect_since
    }

    /// The zone machine's record, read-only (the desk's position rows,
    /// `surface_http::runtime`; TRADING-PIPELINE §12-D 9 "보유 행에 현재 revision"):
    /// `None` until the machine's first decision of the lot.
    pub fn zone(&self) -> Option<ZoneView<'_>> {
        self.zone.as_ref().map(|zone| ZoneView {
            rev: zone.rev,
            cushion: zone.cushion,
            watch: zone.watch.as_ref().map(ZoneBand::view),
            broken: zone.broken.as_ref().map(ZoneBand::view),
            retested: zone.retested,
            pending_add: zone.pending_add.as_deref(),
            last: zone.last.as_ref().map(ZoneBand::view),
            m5_close_over_hi: zone.m5_close_over_hi,
            touched: zone.touched,
            take_profit: zone.take_profit,
            noted: zone.noted.as_deref(),
            revision_link: zone.revision_link.as_deref(),
        })
    }
}

/// A held playbook lot's zone machine as [`ManageMemory::zone`] reads it (`ZoneMemory`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneView<'a> {
    /// The lot's scenario revision now: the entry's until the first zone revision, one more at
    /// each breakout and at each rejection the machine acted on (CODEMAP A5).
    pub rev: u32,
    /// The entry's cushion `X − H` (raw, the price's scale): every new `H` is `X` less it.
    pub cushion: i64,
    /// The band the price came near and the machine watches.
    pub watch: Option<ZoneBandView<'a>>,
    /// The band last broken — the lot's support now.
    pub broken: Option<ZoneBandView<'a>>,
    /// Whether the broken band's retest was taken.
    pub retested: bool,
    /// The add a zone event asks for (`PM_ADD_ZONE_*`), until it is taken.
    pub pending_add: Option<&'a str>,
    /// The band of the last event (the raise's record).
    pub last: Option<ZoneBandView<'a>>,
    /// At the last breakout, whether the latest M5 close was over the band's high (recorded
    /// only — decision h).
    pub m5_close_over_hi: Option<bool>,
    /// The watched band was touched since its watch began (a rejection needs it, lead 6e D1).
    pub touched: bool,
    /// A strong band's rejection took the profit and its sell has not gone out yet.
    pub take_profit: bool,
    /// The last zone event recorded without an act, and why (`ZONE_REJECT_BEFORE_START`).
    pub noted: Option<&'a str>,
    /// The lot's latest zone revision link (`SCENARIO_REVISION`); `None` while the lot is on its
    /// entry's scenario (CODEMAP A5).
    pub revision_link: Option<&'a str>,
}

/// One band of a [`ZoneView`] (`ZoneBand`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZoneBandView<'a> {
    /// The band's low edge.
    pub lo: Price,
    /// The band's high edge.
    pub hi: Price,
    /// af's stable band id, when the fact states one.
    pub id: Option<&'a str>,
    /// af's band strength (scale 3), when the fact states it.
    pub strength_milli: Option<i64>,
    /// When it broke (`0` while only watched).
    pub at_ns: i64,
}

impl ZoneBand {
    fn view(&self) -> ZoneBandView<'_> {
        ZoneBandView {
            lo: self.lo,
            hi: self.hi,
            id: self.id.as_deref(),
            strength_milli: self.strength_milli,
            at_ns: self.at_ns,
        }
    }
}

// ── lots ─────────────────────────────────────────────────────────────────────

/// One managed lot: the reducer's state, the management memory, the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedLot {
    position_id: String,
    account: AccountKey,
    lot_id: LotId,
    state: PositionState,
    memory: ManageMemory,
    applied_cursor: u64,
}

impl ManagedLot {
    /// `<account>:<lot>`.
    pub fn position_id(&self) -> &str {
        &self.position_id
    }

    /// An open starter lot of `candidate` whose main entry is still planned.
    fn awaits_main_of(&self, candidate: &CandidateId) -> bool {
        self.memory.is_starter()
            && &self.memory.candidate_id == candidate
            && !self.state.phase().is_terminal()
            && self
                .state
                .ladder()
                .rungs()
                .iter()
                .any(|rung| rung.kind() == RungKind::Main && rung.status() == RungStatus::Planned)
    }

    /// A starter lot that counts as its candidate's starter: still open, or
    /// its starter bought. A setup ladder's lot never does.
    fn started(&self) -> bool {
        self.memory.is_starter() && (!self.state.phase().is_terminal() || self.memory.entry.filled)
    }

    /// Whether this lot's fills and ends move its candidate: a Shadow
    /// account's lot, not a paper account's ([`crate::composition::plan::is_suffixed_lot`]).
    pub fn moves_candidate(&self) -> bool {
        moves_candidate(self)
    }

    /// The account.
    pub const fn account(&self) -> &AccountKey {
        &self.account
    }

    /// The lot.
    pub const fn lot_id(&self) -> &LotId {
        &self.lot_id
    }

    /// The reducer's state.
    pub const fn state(&self) -> &PositionState {
        &self.state
    }

    /// The management memory.
    pub const fn memory(&self) -> &ManageMemory {
        &self.memory
    }

    /// How far into the execution events the state has applied.
    pub const fn applied_cursor(&self) -> u64 {
        self.applied_cursor
    }

    /// The memory as the `position_state.sidecar_json` document.
    pub fn sidecar(&self) -> Result<serde_json::Value, ManageError> {
        serde_json::to_value(&self.memory).map_err(|error| ManageError::Snapshot(error.to_string()))
    }

    /// The lot's instrument (read by `runner_observations` to place a lot's escalation).
    pub fn instrument(&self) -> &str {
        self.state.instrument_id().as_str()
    }

    /// The lot's market.
    pub fn market(&self) -> MarketId {
        self.account.market()
    }

    fn contract(&self, reason: &'static str) -> ManageError {
        ManageError::ContractViolated {
            position_id: self.position_id.clone(),
            reason,
        }
    }

    /// A price of this lot's decision off the grid it has to be on: the
    /// lot's alone (module doc, "Contradictions").
    fn off_grid(&self, reason: String) -> ManageError {
        ManageError::LotScaleMismatch {
            position_id: self.position_id.clone(),
            reason,
        }
    }
}

// ── snapshot ─────────────────────────────────────────────────────────────────

/// One `position_state` row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotSnapshot {
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The account.
    pub account_id: String,
    /// The lot.
    pub lot_id: LotId,
    /// The reducer's state.
    pub state: PositionState,
    /// [`ManagedLot::sidecar`].
    pub sidecar: serde_json::Value,
    /// The applied cursor.
    pub applied_cursor: u64,
}

/// Everything a restarted runtime continues from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManageSnapshot {
    /// The highest `engine_delivery_seq` this runtime issued; 0 = none.
    pub issued_seq: u64,
    /// Every lot, closed ones included, by position id.
    pub lots: Vec<LotSnapshot>,
}

// ── runtime ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
struct Book {
    lots: BTreeMap<String, ManagedLot>,
    /// Intent id → position id: entries, rung orders, sells.
    intents: BTreeMap<String, String>,
    issued_seq: u64,
}

/// Position management over every lot of the runtime.
#[derive(Debug)]
pub struct ManageRuntime {
    packages: BTreeMap<String, PmPackage>,
    book: Book,
    /// The buys the calls of the current decision instant reserved (module
    /// doc, "Pyramiding"); not part of a snapshot — a restored runtime starts
    /// a new tick.
    tick_cash: Option<TickCash>,
}

/// Cash each account's buys reserved at one decision instant, notional plus
/// fee budget — what durable admission deducts before the next buy of the
/// tick. Without it every call of a tick judged its buys against the whole
/// free cash, and two instruments' adds of one bar could together pass what
/// the account holds: the host then refuses the tick's commit whole, its
/// protective exits with it (2026-10-04 audit MUST-FIX 1).
#[derive(Clone, Debug, Default)]
struct TickCash {
    at_ns: i64,
    spent: BTreeMap<String, i64>,
}

impl ManageRuntime {
    /// Loads the packages lots may be pinned to — every package a lot is open
    /// under, active or not. A package whose position policy cannot be read
    /// is refused (`PACKAGE_UNREADABLE`).
    pub fn new<'a>(
        packages: impl IntoIterator<Item = &'a VerifiedPackage>,
    ) -> Result<ManageRuntime, ManageError> {
        let mut loaded = BTreeMap::new();
        for package in packages {
            loaded.insert(package.compiled.package_hash.clone(), load(package)?);
        }
        Ok(ManageRuntime {
            packages: loaded,
            book: Book::default(),
            tick_cash: None,
        })
    }

    /// Rebuilds a runtime from a [`ManageSnapshot`] (module doc, "Restart").
    pub fn restore<'a>(
        packages: impl IntoIterator<Item = &'a VerifiedPackage>,
        snapshot: ManageSnapshot,
    ) -> Result<ManageRuntime, ManageError> {
        let mut runtime = ManageRuntime::new(packages)?;
        for row in snapshot.lots {
            runtime.restore_lot(row)?;
        }
        runtime.book.issued_seq = snapshot.issued_seq;
        Ok(runtime)
    }

    fn restore_lot(&mut self, row: LotSnapshot) -> Result<(), ManageError> {
        let invalid = ManageError::Snapshot;
        if row.position_id != format!("{}:{}", row.account_id, row.lot_id.as_str()) {
            return Err(invalid(format!(
                "position {} is not <account>:<lot>",
                row.position_id
            )));
        }
        // A closed lot is history: nothing it can still receive reads its
        // package, so a retired package does not orphan it.
        if !row.state.phase().is_terminal()
            && !self.packages.contains_key(row.state.pin().package_hash())
        {
            return Err(ManageError::OrphanLot {
                position_id: row.position_id,
            });
        }
        let memory: ManageMemory = serde_json::from_value(row.sidecar)
            .map_err(|error| invalid(format!("{}: {error}", row.position_id)))?;
        let account = AccountKey::new(row.account_id, memory.market)
            .map_err(|error| invalid(error.to_string()))?;
        let entry = row.state.entry().map(|entry| entry.order_id().as_str());
        if entry != Some(memory.entry.intent_id.as_str()) {
            return Err(invalid(format!(
                "{}: the sidecar's entry is not the state's entry order",
                row.position_id
            )));
        }
        for key in memory.buys.keys().chain(memory.exits.keys()) {
            if self
                .book
                .intents
                .insert(key.clone(), row.position_id.clone())
                .is_some()
            {
                return Err(invalid(format!("intent {key} belongs to two lots")));
            }
        }
        let lot = ManagedLot {
            position_id: row.position_id.clone(),
            account,
            lot_id: row.lot_id,
            state: row.state,
            memory,
            applied_cursor: row.applied_cursor,
        };
        if self
            .book
            .lots
            .insert(row.position_id.clone(), lot)
            .is_some()
        {
            return Err(invalid(format!("position {} twice", row.position_id)));
        }
        Ok(())
    }

    /// Everything a restarted runtime continues from.
    pub fn snapshot(&self) -> Result<ManageSnapshot, ManageError> {
        let mut lots = Vec::with_capacity(self.book.lots.len());
        for lot in self.book.lots.values() {
            lots.push(LotSnapshot {
                position_id: lot.position_id.clone(),
                account_id: lot.account.account_id().to_owned(),
                lot_id: lot.lot_id.clone(),
                state: lot.state.clone(),
                sidecar: lot.sidecar()?,
                applied_cursor: lot.applied_cursor,
            });
        }
        Ok(ManageSnapshot {
            issued_seq: self.book.issued_seq,
            lots,
        })
    }

    /// One lot.
    pub fn lot(&self, position_id: &str) -> Option<&ManagedLot> {
        self.book.lots.get(position_id)
    }

    /// Every lot, by position id.
    pub fn lots(&self) -> impl Iterator<Item = &ManagedLot> {
        self.book.lots.values()
    }

    /// The §7-1 thresholds of the loaded package `package_hash`, when it is a
    /// `SWING` package — what its lots are managed by (read-only; the
    /// counterfactual arms run the same lattice, `counterfactual.rs`).
    pub fn swing_params(&self, package_hash: &str) -> Option<StrategyParams> {
        match &self.packages.get(package_hash)?.grid {
            Grid::Swing(params) => Some(**params),
            Grid::Accumulate => None,
        }
    }

    /// The ladder profile's instrument cap (ppm of the sizing base) the loaded
    /// package `package_hash` holds its profile lots' ⑥.5 adds to (정민님 X6);
    /// `None` = the package declares no ladder profile.
    pub fn profile_cap_ppm(&self, package_hash: &str) -> Option<u32> {
        self.packages
            .get(package_hash)?
            .ladder
            .and_then(|spec| spec.profile_notional_cap_ppm)
    }

    /// Whether the loaded package `package_hash` is a §4-1 X-model package
    /// (`SWING_PM_V3`): its lots' closes are judged on `X`, in the US too.
    pub fn judges_invalidation(&self, package_hash: &str) -> bool {
        self.packages
            .get(package_hash)
            .is_some_and(|package| package.invalidation.is_some())
    }

    /// The highest `engine_delivery_seq` this runtime issued; 0 = none.
    pub const fn issued_seq(&self) -> u64 {
        self.book.issued_seq
    }

    /// Opens the lot of a committed entry plan (module doc, "Lots").
    ///
    /// The same plan again is a no-op; another plan for the same lot or
    /// intent is `DUPLICATE_POSITION`. `ENTRY_REFUSED`: a plan that is not one
    /// `LIMIT` `BUY` for a lot, a plan whose decision or pin is not the
    /// draft's, a scenario without a stop below the limit, an `ACCUMULATE`
    /// package, a calendar of another market.
    pub fn open_entry(
        &mut self,
        opening: &EntryOpening<'_>,
        calendar: &dyn MarketCalendar,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        self.run(seq, Some(at.decision_at_ns()), |work| {
            open_lot(work, opening, calendar, at)
        })
    }

    /// Applies execution facts in order (module doc, "Calls"). A fact at or
    /// below its lot's applied cursor was applied already and changes nothing;
    /// a fact no lot owns is listed in [`ManageBatch::unowned`] and adopted by
    /// nothing; a fact one lot's books cannot take freezes that lot alone
    /// (module doc, "Contradictions") — the call refuses only for the caller's
    /// contract.
    pub fn on_execution(
        &mut self,
        facts: &[ExecutionFact],
        seq: &mut u64,
    ) -> Result<ManageBatch, ManageError> {
        self.run(seq, None, |work| {
            for fact in facts {
                apply_fact(work, fact)?;
            }
            Ok(())
        })
    }

    /// Evaluates the §7-1 lattice on the view's closed `entry.trigger_tf` bar
    /// for every lot of the view's instrument, in position-id order. A lot
    /// whose books refuse its decision is frozen alone (module doc,
    /// "Contradictions").
    ///
    /// `bars` must hold the view's bar (same interval end and revision); a
    /// view that carries no closed trigger bar, or one the store did not
    /// admit, decides nothing. The exit forecast the lattice reads (③.42, the
    /// ⑥ defer, ⑥.5) is produced here from the view, `bars` and `context` —
    /// the market regime and the instrument's sector strength the runner
    /// derived (`forecast_inputs.rs`; module doc, "Exit forecast").
    #[allow(clippy::too_many_arguments)]
    pub fn on_bar(
        &mut self,
        view: &TruthView,
        bars: &BarStore,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        context: &ForecastContext,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let now = at.decision_at_ns();
        if view.decision_at_ns != now {
            return Err(ManageError::ViewInstantMismatch {
                view_ns: view.decision_at_ns,
                at_ns: now,
            });
        }
        same_market(calendar, view.market)?;
        let ids = self.lots_of(view.market, &view.instrument);
        self.instant_check(&ids, now)?;
        let bar = BarView {
            view,
            bars,
            calendar,
            gates,
            context,
            at,
        };
        let what = format!("BAR at {now}");
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(work, &mut lot, Cause::Lattice, &what, |work, lot| {
                    bar_step(work, lot, &bar)
                });
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// Judges one extended session (정민님 결정 ⑦) for every lot of its
    /// instrument ([`ext_step`]): a breach of the stop less
    /// [`EXT_BREACH_ATR_PPM`] of the entry ATR sells in that session when the
    /// broker takes orders now, and arms the protection deadline when it does
    /// not. A lot whose books refuse its decision is frozen alone.
    pub fn on_extended(
        &mut self,
        mark: &ExtendedMark<'_>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        same_market(calendar, mark.market)?;
        let now = at.decision_at_ns();
        let ids = self.lots_of(mark.market, mark.instrument);
        self.instant_check(&ids, now)?;
        let what = format!("EXTENDED {} at {now}", mark.observation.session_kind);
        self.run(seq, Some(now), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::AfterHoursBreach,
                    &what,
                    |work, lot| ext_step(work, lot, mark, calendar, gates, at),
                );
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// Judges one price for every lot of its instrument: ③ only, and only on
    /// a breach — or the `PM_PROTECTION` fallback when a lot's deadline has
    /// passed. A lot whose books refuse its decision is frozen alone.
    pub fn on_mark(
        &mut self,
        mark: &Mark<'_>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        same_market(calendar, mark.fact.market)?;
        let now = at.decision_at_ns();
        let ids = self.lots_of(mark.fact.market, &mark.fact.instrument);
        self.instant_check(&ids, now)?;
        let what = format!("MARK at {now}");
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(work, &mut lot, Cause::Lattice, &what, |work, lot| {
                    mark_step(work, lot, mark, calendar, gates, at)
                })
                .and_then(|()| {
                    contained(work, &mut lot, Cause::LadderLeg, &what, |work, lot| {
                        ladder_mark_step(work, lot, mark, calendar, gates, at)
                    })
                });
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// Advances the engine clock for every lot of the calendar's market whose
    /// `PM_PROTECTION` deadline has passed: its fallback protective exit, or
    /// the hold that keeps it waiting (module doc, "Cancel first"). A lot
    /// whose books refuse its fallback is frozen alone.
    pub fn on_clock(
        &mut self,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let now = at.decision_at_ns();
        let market = calendar.market();
        let session = calendar.session_state(now).ok();
        let ids: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.market() == market
                    && (deadline_passed(lot, now) || lot.memory.reissue.is_some())
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        // The resting buys that may no longer wait (module doc, "Withdrawals").
        let window = add_window_open(calendar, now);
        let withdrawals: Vec<(String, Vec<(String, CancelReason)>)> = self
            .book
            .lots
            .values()
            .filter(|lot| lot.market() == market)
            .filter_map(|lot| {
                let instrument = gates
                    .accounts
                    .get(lot.account.account_id())
                    .and_then(|account| account.instruments.get(lot.instrument()))
                    .copied()
                    .unwrap_or(InstrumentGates::UNKNOWN);
                let orders = resting_withdrawals(lot, &instrument, window, now);
                (!orders.is_empty()).then(|| (lot.position_id.clone(), orders))
            })
            .collect();
        let what = format!("CLOCK at {now}");
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::ProtectionDeadline,
                    &what,
                    |work, lot| clock_step(work, lot, gates, session, now, calendar),
                );
                work.put(lot);
                result?;
            }
            for (id, orders) in &withdrawals {
                let mut lot = work.take(id)?;
                let result = withdraw(work, &mut lot, orders);
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// The account's kill switch changed: every open lot of the account whose
    /// latch differs takes the `Kill` event, and each working buy it asks to
    /// cancel becomes a cancel request. Exits are untouched. A lot whose books
    /// refuse the event is frozen alone, and its working buys are still asked
    /// to cancel.
    pub fn on_kill(
        &mut self,
        account_id: &str,
        engaged: bool,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        self.on_kill_scoped(account_id, engaged, &BTreeSet::new(), seq, at)
    }

    /// [`ManageRuntime::on_kill`] with the account's engaged scoped kills
    /// `scopes` (`STRATEGY:<strategy>`, `INSTRUMENT:<instrument>`; lead 46
    /// 2026-10-13): a lot is killed while the account is or a scope of its
    /// managing strategy or its instrument is — its resting buys withdrawn
    /// (`KILL_RESTING_BUY` under the account's kill, `KILL_SCOPE_RESTING_BUY`
    /// under a scope's alone), its adds held, its exits untouched — and is
    /// cleared once neither holds.
    pub fn on_kill_scoped(
        &mut self,
        account_id: &str,
        engaged: bool,
        scopes: &BTreeSet<String>,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        let scoped = |lot: &ManagedLot| {
            scopes.contains(&format!(
                "STRATEGY:{}",
                lot.state.pin().management_owner_strategy()
            )) || scopes.contains(&format!("INSTRUMENT:{}", lot.instrument()))
        };
        let changes: Vec<(String, bool)> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.account.account_id() == account_id && !lot.state.phase().is_terminal()
            })
            .filter_map(|lot| {
                let killed = engaged || scoped(lot);
                let want = if killed {
                    KillState::Engaged
                } else {
                    KillState::Clear
                };
                (lot.state.kill() != want).then(|| (lot.position_id.clone(), killed))
            })
            .collect();
        let now = at.decision_at_ns();
        let reason = if engaged {
            CancelReason::KillRestingBuy
        } else {
            CancelReason::KillScopeRestingBuy
        };
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for (id, killed) in &changes {
                let what = format!(
                    "KILL {} at {now}",
                    if *killed {
                        KillState::Engaged
                    } else {
                        KillState::Clear
                    }
                    .code()
                );
                let mut lot = work.take(id)?;
                let result = kill_step(work, &mut lot, *killed, now, &what, reason);
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// The host drains (SB-48 D2, `docs/research/2026-10-13-sb48-protection-gap.md`
    /// §4 D, lead 46 2026-10-13): every working buy of the account's open lots
    /// — an entry, a ladder leg, an add — is asked to cancel, so none can fill
    /// while the stack is down and nothing protects it. Sells are untouched
    /// (a protective or exit order keeps working), and no latch is set: after
    /// the restart the lots decide as usual, unlike a kill. Asking again for a
    /// buy already asked is nothing ([`want_cancel`]), so the runner calls this
    /// at every draining tick.
    pub fn on_drain(
        &mut self,
        account_id: &str,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        let ids: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.account.account_id() == account_id
                    && !lot.state.phase().is_terminal()
                    && lot
                        .memory
                        .buys
                        .values()
                        .any(|track| track.working() && track.cancel_wanted.is_none())
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(ManageBatch::default());
        }
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let working: Vec<String> = lot
                    .memory
                    .buys
                    .iter()
                    .filter(|(_, track)| track.working())
                    .map(|(intent_id, _)| intent_id.clone())
                    .collect();
                let mut result = Ok(());
                for intent_id in &working {
                    result = want_cancel(work, &mut lot, intent_id, CancelReason::DrainRestingBuy);
                    if result.is_err() {
                        break;
                    }
                }
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// A human protective command (module doc, "Plans"): the lot's whole
    /// quantity or more is `ExitRequested{PROTECTIVE}`; less is a partial
    /// protective sell registered as `REDUCE`. An expired or already handled
    /// command changes nothing; a held one is judged again on the next call.
    /// A command the lot's books refuse freezes the lot, and the call answers.
    #[allow(clippy::too_many_arguments)]
    pub fn on_protect(
        &mut self,
        request: &ProtectRequest,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        if request.quantity.scale() != 0 || request.quantity.raw() <= 0 {
            return Err(ManageError::Command {
                command_id: request.command_id.clone(),
                reason: "the quantity is not a positive whole number of shares".to_owned(),
            });
        }
        let what = format!("PROTECT {} at {}", request.command_id, at.decision_at_ns());
        self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(&request.position_id)?;
            let cause = protect_cause(request, &lot);
            let result = contained(work, &mut lot, cause, &what, |work, lot| {
                same_market(calendar, lot.market())?;
                protect_step(work, lot, request, session, gates, at, calendar)
            });
            work.put(lot);
            result
        })
    }

    /// `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산 (module doc, "Calls"): a lot
    /// holding shares and not already leaving takes `ExitRequested{PROTECTIVE}`
    /// — a whole-lot `MARKET` sell the kill switch does not stop — under the
    /// protective gates; a closed lot, one that holds nothing (its `DAY` entry
    /// was placed before the filing could be read) or one already exiting
    /// changes nothing. Presented on every tick while the filing stands, so a
    /// sell that ends unfilled is issued again (a refused one after its
    /// backoff). A decision the lot's books refuse freezes the lot.
    #[allow(clippy::too_many_arguments)]
    pub fn on_disclosure(
        &mut self,
        exit: &DisclosureExit,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let Some(lot) = self.book.lots.get(&exit.position_id) else {
            return Err(ManageError::UnknownPosition {
                position_id: exit.position_id.clone(),
            });
        };
        if lot.state.phase().is_terminal()
            || lot.state.phase() == PositionPhase::Exiting
            || lot.state.qty().raw() <= 0
        {
            return Ok(ManageBatch::default());
        }
        let what = format!(
            "DISCLOSURE {} in {} at {}",
            exit.detail,
            exit.source,
            at.decision_at_ns()
        );
        self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(&exit.position_id)?;
            let result = contained(
                work,
                &mut lot,
                Cause::AdverseDisclosure,
                &what,
                |work, lot| {
                    same_market(calendar, lot.market())?;
                    disclosure_step(work, lot, exit, session, gates, at, calendar)
                },
            );
            work.put(lot);
            result
        })
    }

    /// `STRATEGY.md` §7-1 조기청산 ③ 종가확정 이탈 (module doc, "Early
    /// exits"): in the KR closing-auction window — the dated closing call
    /// auction up to its completion — every lot of the print's instrument
    /// whose frozen structural level the print is under by more than
    /// [`CLOSE_CONFIRM_BUFFER_PCT`] leaves whole under the discretionary
    /// gates (a lot holding nothing yet withdraws its working entry). A §4-1
    /// X-model lot is judged on `X` instead ([`x_confirm_step`]), in the KR
    /// window or the VI span after it, and in the US once, at the judgement
    /// instant — the regular session's dated completion less
    /// [`US_CLOSE_JUDGEMENT_LEAD_MINUTES`]: the first tick at or after it reads
    /// the latest print known then, and the exit it decides goes out in the
    /// minutes left. Outside its window nothing is decided; a print of another
    /// trading day decides nothing either, and at a US instant it is the
    /// day's `X_CONFIRM_NOT_READY` ([`Self::on_close_unprinted`]). The runner
    /// presents the instrument's latest print on every tick of the window, so
    /// a held exit is tried again. A decision a lot's books refuse freezes
    /// that lot alone.
    pub fn on_close_confirm(
        &mut self,
        mark: &Mark<'_>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        same_market(calendar, mark.fact.market)?;
        let now = at.decision_at_ns();
        if !in_close_confirm_span(mark.fact.market, mark.session, now, calendar) {
            return Ok(ManageBatch::default());
        }
        // The print must be today's and knowable now: yesterday's last trade is
        // not this session's close. A US X-model lot's instant is then
        // NOT_READY ([`Self::on_close_unprinted`]); KR waits for the next.
        let tz = market_tz(mark.fact.market);
        let unusable = if mark.fact.occurred_at_ns > now || mark.fact.available_at_ns > now {
            Some("the latest print is not known yet")
        } else if local_datetime(mark.fact.occurred_at_ns, tz).date_naive()
            != local_datetime(now, tz).date_naive()
        {
            Some("the latest print is of an earlier day")
        } else {
            None
        };
        if let Some(why) = unusable {
            return self.on_close_unprinted(
                mark.fact.market,
                &mark.fact.instrument,
                mark.session,
                calendar,
                gates,
                seq,
                at,
                why,
            );
        }
        let ids = self.closing_lots(mark.fact.market, &mark.fact.instrument);
        if ids.is_empty() {
            return Ok(ManageBatch::default());
        }
        self.instant_check(&ids, now)?;
        let what = format!("CLOSE_CONFIRM at {now}");
        self.run(seq, Some(now), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::CloseConfirmBreak,
                    &what,
                    |work, lot| close_confirm_step(work, lot, mark, calendar, gates, at),
                );
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// §4-1 US (module doc, "Invalidation model"): the judgement instant of
    /// `instrument`'s close has come and there is no print to judge — the
    /// runner has none, cannot price it, or the latest is not today's or not
    /// known yet (`why`). Every X-model lot of the instrument not judged today
    /// records the day `X_CONFIRM_NOT_READY` ([`x_not_ready`]) — no silent
    /// pass, and no later print of the day is judged. KR keeps its window:
    /// nothing is decided and the next print is judged.
    #[allow(clippy::too_many_arguments)]
    pub fn on_close_unprinted(
        &mut self,
        market: MarketId,
        instrument: &str,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
        why: &str,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        same_market(calendar, market)?;
        let now = at.decision_at_ns();
        if market != MarketId::Us || !in_us_close_span(session, now, calendar) {
            return Ok(ManageBatch::default());
        }
        let Some(date) = trading_date(calendar, now) else {
            return Ok(ManageBatch::default());
        };
        let ids: Vec<String> = self
            .closing_lots(market, instrument)
            .into_iter()
            .filter(|id| {
                self.book.lots.get(id).is_some_and(|lot| {
                    self.judges_invalidation(lot.state.pin().package_hash())
                        && lot.memory.x_exit.is_none()
                        && !x_judged_on(&lot.memory, date)
                })
            })
            .collect();
        if ids.is_empty() {
            return Ok(ManageBatch::default());
        }
        self.instant_check(&ids, now)?;
        let what = format!("CLOSE_CONFIRM_NOT_READY at {now}");
        self.run(seq, Some(now), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::InvalidationJudgement,
                    &what,
                    |work, lot| x_not_ready(work, lot, calendar, now, why),
                );
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// The lots of `instrument` a closing judgement reads: open, not leaving,
    /// with a frozen structural level.
    fn closing_lots(&self, market: MarketId, instrument: &str) -> Vec<String> {
        self.lots_of(market, instrument)
            .into_iter()
            .filter(|id| {
                self.book.lots.get(id).is_some_and(|lot| {
                    !lot.state.phase().is_terminal()
                        && lot.state.phase() != PositionPhase::Exiting
                        && lot.memory.entry_structure_lo.is_some()
                })
            })
            .collect()
    }

    /// The open starter lot of `candidate` whose main entry is still planned
    /// (`STRATEGY.md` §5-2): the lot a trigger of the candidate is the main
    /// entry of.
    pub fn starter_lot_for(&self, candidate: &CandidateId) -> Option<&ManagedLot> {
        self.book
            .lots
            .values()
            .find(|lot| lot.awaits_main_of(candidate))
    }

    /// [`ManageRuntime::starter_lot_for`] of one account: every account keeps
    /// its own starter lot of a candidate (`plan/LIVE.md` LIVE-13 U4).
    pub fn starter_lot_of(&self, candidate: &CandidateId, account_id: &str) -> Option<&ManagedLot> {
        self.book
            .lots
            .values()
            .find(|lot| lot.account.account_id() == account_id && lot.awaits_main_of(candidate))
    }

    /// Candidates that have had their starter (`STRATEGY.md` §5-2: one starter
    /// per scenario): a starter lot still open, or one whose starter bought.
    /// A starter that ended unfilled and closed its lot does not count.
    pub fn started_candidates(&self) -> BTreeSet<String> {
        self.book
            .lots
            .values()
            .filter(|lot| lot.started())
            .map(|lot| lot.memory.candidate_id.as_str().to_owned())
            .collect()
    }

    /// [`ManageRuntime::started_candidates`] of one account: one starter per
    /// scenario and account.
    pub fn started_candidates_of(&self, account_id: &str) -> BTreeSet<String> {
        self.book
            .lots
            .values()
            .filter(|lot| lot.account.account_id() == account_id && lot.started())
            .map(|lot| lot.memory.candidate_id.as_str().to_owned())
            .collect()
    }

    /// The account's lots that are not closed, counted by their candidate's
    /// structural scope — a lot opens when its entry plan is committed, so a
    /// working entry order is one already (module doc). The setup pairs'
    /// concurrency count (`plan.rs`, "Capital priority",
    /// `plan/impl/STR-31-setups.md` §5).
    pub fn open_lots_by_scope(&self, account_id: &str) -> BTreeMap<String, u32> {
        let mut open: BTreeMap<String, u32> = BTreeMap::new();
        for lot in self.book.lots.values().filter(|lot| {
            lot.account.account_id() == account_id && !lot.state.phase().is_terminal()
        }) {
            let count = open
                .entry(lot.memory.candidate_id.structural_scope().to_owned())
                .or_insert(0);
            *count = count.saturating_add(1);
        }
        open
    }

    /// The scan triggered `draft`'s candidate and the candidate has an open
    /// starter lot whose main entry is planned: the trigger is that lot's main
    /// entry (`STRATEGY.md` §5-2 leg 1), not a new lot. `None` = no such lot —
    /// the trigger is the planner's.
    ///
    /// The batch carries [`CandidateMove::Ordered`] when the main entry went
    /// out (with its plan, its `ORDER_INTENT` link under the trigger's
    /// `ENTRY_PM_INTENT`, the withdrawn legs' cancels and discards), else
    /// [`CandidateMove::TriggerReleased`] under the gate that held it. A lot
    /// whose books refuse the decision is frozen alone and the batch carries
    /// neither: the runner releases the trigger.
    #[allow(clippy::too_many_arguments)]
    pub fn on_main_trigger(
        &mut self,
        draft: &EntryIntentDraft,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<Option<ManageBatch>, ManageError> {
        let id = self
            .starter_lot_for(&draft.candidate_id)
            .map(|lot| lot.position_id.clone());
        self.main_trigger(id, draft, session, calendar, gates, seq, at)
    }

    /// [`ManageRuntime::on_main_trigger`] for `account_id`'s starter lot of the
    /// candidate ([`ManageRuntime::starter_lot_of`]). A lot of an account
    /// whose ids carry a suffix (a paper account's) answers with no
    /// candidate move: the trigger stays the Shadow account's to answer.
    #[allow(clippy::too_many_arguments)]
    pub fn on_main_trigger_of(
        &mut self,
        draft: &EntryIntentDraft,
        account_id: &str,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<Option<ManageBatch>, ManageError> {
        let id = self
            .starter_lot_of(&draft.candidate_id, account_id)
            .map(|lot| lot.position_id.clone());
        self.main_trigger(id, draft, session, calendar, gates, seq, at)
    }

    #[allow(clippy::too_many_arguments)]
    fn main_trigger(
        &mut self,
        id: Option<String>,
        draft: &EntryIntentDraft,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<Option<ManageBatch>, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let Some(id) = id else {
            return Ok(None);
        };
        let what = format!("MAIN of {} at {}", draft.candidate_id, at.decision_at_ns());
        self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(&id)?;
            let result = contained(work, &mut lot, Cause::MainEntry, &what, |work, lot| {
                same_market(calendar, lot.market())?;
                main_step(work, lot, draft, session, gates, at, calendar)
            });
            work.put(lot);
            result
        })
        .map(Some)
    }

    /// `candidate`'s scenario ended — expired, invalidated, superseded: each of
    /// its open starter lots writes off its planned rungs, and leaves when the
    /// scenario was invalidated (`invalidated`) (module doc, "Starter lots").
    /// A lot that is not a starter lot is the
    /// lattice's alone (`STRATEGY.md` §4: the horizon binds unfilled
    /// scenarios only).
    #[allow(clippy::too_many_arguments)]
    pub fn on_candidate_closed(
        &mut self,
        candidate: &CandidateId,
        invalidated: bool,
        evidence: &[EventId],
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let ids: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.memory.ladder.is_some()
                    && &lot.memory.candidate_id == candidate
                    && !lot.state.phase().is_terminal()
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        let what = format!("CLOSED {candidate} at {}", at.decision_at_ns());
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(work, &mut lot, Cause::LadderDiscard, &what, |work, lot| {
                    same_market(calendar, lot.market())?;
                    candidate_closed_step(
                        work,
                        lot,
                        invalidated,
                        evidence,
                        session,
                        gates,
                        at,
                        calendar,
                    )
                });
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// Open lots of one instrument, by position id.
    fn lots_of(&self, market: MarketId, instrument: &str) -> Vec<String> {
        self.book
            .lots
            .values()
            .filter(|lot| {
                lot.market() == market
                    && lot.instrument() == instrument
                    && !lot.state.phase().is_terminal()
            })
            .map(|lot| lot.position_id.clone())
            .collect()
    }

    /// Refuses a bar or a mark at an instant before the engine clock of a lot
    /// it decides about (`INSTANT_REGRESSION`): only the runner's instants
    /// move a lot's clock, so the runner's clock went back — its fault, which
    /// the lot's reducer would refuse as the lot's. `on_clock` steps only lots
    /// whose deadline has passed, and no lot's clock passes its armed
    /// deadline here; the kill and a human command feed the reducer no clock.
    fn instant_check(&self, ids: &[String], now: i64) -> Result<(), ManageError> {
        for lot in ids.iter().filter_map(|id| self.book.lots.get(id)) {
            if now < lot.state.clock_ns() {
                return Err(ManageError::InstantRegression {
                    position_id: lot.position_id.clone(),
                    clock_ns: lot.state.clock_ns(),
                    at_ns: now,
                });
            }
        }
        Ok(())
    }

    /// Runs one call on a copy of the book and keeps it only when the call
    /// succeeded. The call's cancel requests are decided at its end, from
    /// every order's final state ([`flush_cancels`]).
    ///
    /// `at_ns` is the call's decision instant: every call of one instant — one
    /// runner tick — shares the account's free cash ([`AccountGates::cash_available`],
    /// read once per tick), so the buys an earlier call of the instant reserved
    /// are deducted before a later call's (`TickCash`). A call with no instant
    /// (`on_execution`) sends no buy.
    fn run(
        &mut self,
        seq: &mut u64,
        at_ns: Option<i64>,
        call: impl FnOnce(&mut Work<'_>) -> Result<(), ManageError>,
    ) -> Result<ManageBatch, ManageError> {
        if *seq < self.book.issued_seq {
            return Err(ManageError::SeqRegression {
                issued: self.book.issued_seq,
                supplied: *seq,
            });
        }
        let mut work = Work {
            packages: &self.packages,
            book: self.book.clone(),
            cursor: *seq,
            batch: ManageBatch::default(),
            cash_spent: match (at_ns, &self.tick_cash) {
                (Some(at), Some(tick)) if tick.at_ns == at => tick.spent.clone(),
                _ => BTreeMap::new(),
            },
            held: BTreeSet::new(),
        };
        call(&mut work)?;
        flush_cancels(&mut work);
        let Work {
            mut book,
            cursor,
            mut batch,
            cash_spent,
            ..
        } = work;
        if let Some(at_ns) = at_ns {
            self.tick_cash = Some(TickCash {
                at_ns,
                spent: cash_spent,
            });
        }
        batch.changed = book
            .lots
            .iter()
            .filter(|(id, lot)| self.book.lots.get(*id) != Some(*lot))
            .map(|(id, _)| id.clone())
            .collect();
        if cursor != *seq {
            book.issued_seq = cursor;
        }
        self.book = book;
        *seq = cursor;
        Ok(batch)
    }
}

/// The daily ATR a view carries (`FEATURE.atr_14`) when it is actionable:
/// what an [`EntryOpening`] freezes.
pub fn entry_atr(view: &TruthView) -> Option<Fixed> {
    let fact = view.facts.get(&CapabilityId(ATR_FEATURE.to_owned()))?;
    if !actionable(fact.quality) {
        return None;
    }
    if fact.values.len() == 1 {
        return fact.values.values().next().copied();
    }
    fact.values.get(ATR_KEY).copied()
}

// ── one call ─────────────────────────────────────────────────────────────────

struct Work<'p> {
    packages: &'p BTreeMap<String, PmPackage>,
    book: Book,
    cursor: u64,
    batch: ManageBatch,
    /// Cash each account's planned adds of this call reserve, notional plus
    /// fee budget: what durable admission deducts before the next buy.
    cash_spent: BTreeMap<String, i64>,
    /// Lots that held in the current step, recorded or not: a step that
    /// evaluated a lot and left it out ends its hold episode
    /// ([`contained`]).
    held: BTreeSet<String>,
}

impl<'p> Work<'p> {
    fn next_seq(&mut self) -> Result<u64, ManageError> {
        self.cursor = self
            .cursor
            .checked_add(1)
            .ok_or(ManageError::SeqExhausted)?;
        Ok(self.cursor)
    }

    fn key(
        &mut self,
        class: PriorityClass,
        source_seq: u64,
        stable_id: impl Into<String>,
    ) -> Result<OrderingKey, ManageError> {
        Ok(OrderingKey {
            engine_delivery_seq: self.next_seq()?,
            priority_class: class.as_u8(),
            source_seq,
            stable_id: stable_id.into(),
        })
    }

    fn package(&self, lot: &ManagedLot) -> Result<&'p PmPackage, ManageError> {
        let packages: &'p BTreeMap<String, PmPackage> = self.packages;
        let hash = lot.state.pin().package_hash();
        packages
            .get(hash)
            .ok_or_else(|| ManageError::PackageNotLoaded {
                package_hash: hash.to_owned(),
            })
    }

    /// Takes a lot out of the book for one step; [`Work::put`] returns it. A
    /// step that fails discards the whole book anyway.
    fn take(&mut self, position_id: &str) -> Result<ManagedLot, ManageError> {
        self.book
            .lots
            .remove(position_id)
            .ok_or_else(|| ManageError::UnknownPosition {
                position_id: position_id.to_owned(),
            })
    }

    fn put(&mut self, lot: ManagedLot) {
        self.book.lots.insert(lot.position_id.clone(), lot);
    }

    fn output(&mut self, output: ManageOutput) {
        self.batch.outputs.push(output);
    }

    fn link(&mut self, account: &AccountKey, link: TapeLink) {
        self.batch.links.push(link);
        self.batch
            .link_accounts
            .push(account.account_id().to_owned());
    }

    /// Whether a sell of `lot`'s account and instrument is still working —
    /// `lot` itself (out of the book) and every other lot.
    fn sell_working(&self, lot: &ManagedLot) -> bool {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot)
            .chain(others)
            .any(|each| each.memory.exits.values().any(|t| t.order.working()))
    }
}

/// The reducer's context for one event of a lot of `market`. Promotion is not
/// decided here, so its gate is the one that blocks everything; the 1R raise
/// after a buy lands on `market`'s tick grid, rounded up.
fn protection_context(quality: Quality, market: MarketId) -> Result<PolicyContext, ManageError> {
    let deadline = Deadline::new(
        PM_PROTECTION_MS,
        DeadlineClass::PmProtection,
        MissPolicy::FallbackProtection,
    )?;
    Ok(PolicyContext::new(quality, deadline, PromotionGate::blocked())?.with_tick_market(market))
}

/// One reducer event. The facts that armed the protection deadline are kept
/// only while it is armed.
fn reduce(
    lot: &mut ManagedLot,
    event: &PositionEvent,
    quality: Quality,
    policy: &dyn PositionPolicy,
) -> Result<Transition<PositionState, PositionIntent>, ManageError> {
    let context = protection_context(quality, lot.market())?;
    let transition = reduce_position(&lot.state, event, &context, policy)?;
    lot.state = transition.next.clone();
    if lot.state.protection_due_ns().is_none() {
        lot.memory.breach_facts.clear();
    }
    Ok(transition)
}

/// Whether a mark or bar quality may be decided on — the lattice's own rule.
const fn actionable(quality: Quality) -> bool {
    matches!(quality, Quality::Healthy | Quality::Degraded)
}

/// Whether a price of this quality reaches the reducer at all: what may be
/// decided on, and a `STALE` price, whose breach arms the protection deadline
/// (a real price, only late). `CONFLICTED`, `UNSUPPORTED` and `MISSING` data
/// arms nothing: the reducer cannot disarm a deadline once armed, and a false
/// breach would force a full market exit a second later.
const fn arms(quality: Quality) -> bool {
    actionable(quality) || matches!(quality, Quality::Stale)
}

/// The manage window (`STRATEGY.md` §7-1 세션 창): KR 09:00–15:40
/// (`REGULAR` and the closing auction), US `REGULAR`.
fn manage_window(market: MarketId, session: Option<SessionState>) -> bool {
    matches!(
        (market, session),
        (
            MarketId::Kr,
            Some(SessionState::Regular | SessionState::CloseAuction)
        ) | (MarketId::Us, Some(SessionState::Regular))
    )
}

/// Whether an order can match: KR continuous matching and the closing auction
/// until its dated completion — the remaining close-auction manage window
/// does not match orders — and US `REGULAR`.
fn matching_window(
    market: MarketId,
    session: Option<SessionState>,
    now_ns: i64,
    calendar: &dyn MarketCalendar,
) -> bool {
    match (market, session) {
        (MarketId::Kr, Some(SessionState::Regular))
        | (MarketId::Us, Some(SessionState::Regular)) => true,
        (MarketId::Kr, Some(SessionState::CloseAuction)) => {
            let date = local_datetime(now_ns, market_tz(market)).date_naive();
            calendar
                .session_hours(date)
                .is_ok_and(|hours| local_minute(now_ns, market_tz(market)) < hours.session_complete)
        }
        _ => false,
    }
}

fn deadline_passed(lot: &ManagedLot, now: i64) -> bool {
    lot.state.protection_due_ns().is_some_and(|due| now > due)
}

/// Refuses a calendar that is not `market`'s.
fn same_market(calendar: &dyn MarketCalendar, market: MarketId) -> Result<(), ManageError> {
    if calendar.market() == market {
        return Ok(());
    }
    Err(ManageError::Calendar(format!(
        "a {} calendar for {} lots",
        calendar.market().code(),
        market.code()
    )))
}

fn gates_of<'g>(gates: &'g ManageGates, lot: &ManagedLot) -> Result<&'g AccountGates, ManageError> {
    gates
        .accounts
        .get(lot.account.account_id())
        .ok_or_else(|| ManageError::AccountGatesMissing {
            account_id: lot.account.account_id().to_owned(),
        })
}

/// A rule-id-led, length-framed digest.
fn framed_digest(rule: &str, lines: &[&str]) -> String {
    let mut buf = format!("{rule}\n");
    for line in lines {
        buf.push_str(&line.len().to_string());
        buf.push(':');
        buf.push_str(line);
        buf.push('\n');
    }
    digest(buf.as_bytes())
}

fn observation(label: &str, value: Fixed) -> Result<NumericObservation, ManageError> {
    NumericObservation::new(label, i128::from(value.raw()), value.scale()).map_err(tape_error)
}

/// The session's daily limits of `lot`'s instrument as the runner stated them
/// ([`InstrumentGates::price_band`]), or why there are none — an instrument
/// the gates do not list has none known.
fn band_of(decision: &Decision<'_>, lot: &ManagedLot) -> Result<PriceBand, &'static str> {
    decision
        .account
        .instruments
        .get(lot.instrument())
        .map_or(Err(super::plan::NO_REFERENCE_CLOSE), |gates| {
            gates.price_band
        })
}

/// `price_band_unknown:<cause>` = 1: a KR `LIMIT` sent without its band
/// (D-5-BAND condition 1 — nothing is refused for it, the cause is stated).
fn band_unknown(
    numeric: &mut Vec<NumericObservation>,
    market: MarketId,
    band: Result<PriceBand, &'static str>,
) -> Result<(), ManageError> {
    if let Err(cause) = band
        && market == MarketId::Kr
    {
        numeric.push(
            NumericObservation::new(format!("price_band_unknown:{cause}"), 1, 0)
                .map_err(tape_error)?,
        );
    }
    Ok(())
}

/// `value` on `scale`, rounded **up** when it has finer digits: a larger ATR
/// puts every ATR-derived stop lower, so the rounding never tightens one.
fn ceil_to_scale(value: Fixed, scale: u8) -> Result<Price, DomainError> {
    if value.scale() <= scale {
        return value.normalize_to(scale);
    }
    let factor = 10_i64
        .checked_pow(u32::from(value.scale() - scale))
        .ok_or(DomainError::NumericOverflow)?;
    value
        .round_to_tick(factor, RoundMode::Up)?
        .normalize_to(scale)
}

/// Records a hold once per lot, cause and reason.
fn hold(work: &mut Work<'_>, lot: &mut ManagedLot, cause: Cause, reason: HoldReason) {
    hold_with(work, lot, cause, reason, None);
}

/// [`hold`] with the evidence beside it.
fn hold_with(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    cause: Cause,
    reason: HoldReason,
    detail: Option<String>,
) {
    hold_evidenced(work, lot, cause, reason, detail, HoldEvidence::default());
}

/// [`hold_with`] with the machine-readable evidence too. Recorded once per
/// contiguous episode of the lot's (cause, reason): the same hold again
/// records nothing until a step that decides the cause leaves the lot unheld
/// ([`contained`]).
fn hold_evidenced(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    cause: Cause,
    reason: HoldReason,
    detail: Option<String>,
    evidence: HoldEvidence,
) {
    work.held.insert(lot.position_id.clone());
    // A stale repeat's backoff was escalated when the refusal came in: the
    // holds while it runs are held, silently.
    if reason == HoldReason::ReissueBackoff
        && lot
            .memory
            .backoff
            .as_ref()
            .is_some_and(|backoff| backoff.surfaced)
    {
        return;
    }
    let mark = HoldMark { cause, reason };
    if lot.memory.last_hold != Some(mark) {
        lot.memory.last_hold = Some(mark);
        work.output(ManageOutput::Held {
            position_id: lot.position_id.clone(),
            cause,
            reason,
            detail,
            evidence,
        });
    }
}

/// Records an escalation once per episode: `raised` is the episode's flag in
/// the lot's memory, and it is cleared where the condition is seen to end.
fn escalate(
    work: &mut Work<'_>,
    position_id: &str,
    raised: &mut bool,
    cause: Cause,
    reason: HoldReason,
    detail: String,
) {
    if !*raised {
        *raised = true;
        work.output(ManageOutput::Held {
            position_id: position_id.to_owned(),
            cause,
            reason,
            detail: Some(detail),
            evidence: HoldEvidence::default(),
        });
    }
}

/// The trading day of `at`, when the calendar knows it as open.
fn trading_date(calendar: &dyn MarketCalendar, at_ns: i64) -> Option<NaiveDate> {
    calendar
        .trading_day(at_ns)
        .ok()
        .flatten()
        .map(|day| day.date)
}

/// Counts the session of an in-window observation of a lot that holds shares.
/// A `SWING_PM_V3` lot (`x_model`) whose ladder leg still waits when a session
/// after the entry's is counted also counts it as a waiting session, which
/// the time-stop leaves out (§4-1, module doc "Invalidation model").
fn note_session(lot: &mut ManagedLot, calendar: &dyn MarketCalendar, at_ns: i64, x_model: bool) {
    let Some(date) = trading_date(calendar, at_ns) else {
        return;
    };
    if lot.memory.last_session != Some(date) {
        lot.memory.last_session = Some(date);
        lot.memory.sessions_seen = lot.memory.sessions_seen.saturating_add(1);
        if x_model && lot.memory.sessions_seen >= 2 && legs_waiting(lot) {
            lot.memory.ladder_wait_sessions = lot.memory.ladder_wait_sessions.saturating_add(1);
        }
    }
}

/// Whether a ladder leg of the lot still waits: planned, or resting.
fn legs_waiting(lot: &ManagedLot) -> bool {
    lot.state.ladder().rungs().iter().any(|rung| {
        rung.kind() == RungKind::Ladder
            && matches!(rung.status(), RungStatus::Planned | RungStatus::Working)
    })
}

/// The lattice's facts for one decision instant. `pyramid` = ⑥.5's facts, on
/// a bar decision of a lot whose market pyramids; `None` turns the rung off.
fn manage_facts(
    lot: &ManagedLot,
    calendar: &dyn MarketCalendar,
    now: i64,
    forecast: Option<Forecast>,
    pyramid: Option<PyramidFacts>,
    ladder: Option<LadderFacts>,
) -> Result<ManageFacts, ManageError> {
    // The holding horizon counts from the first fill's trading day (STRATEGY
    // §7-1 "보유"): a plan made the evening before, or on a day the market's
    // own calendar closes (a US plan on a Sunday ET), would count early or
    // never. The plan's day stands only until a share is held.
    let entry_day = lot
        .memory
        .first_fill_ns
        .and_then(|first| trading_date(calendar, first))
        .or(lot.memory.entry_date);
    let trading_days_held = match (entry_day, trading_date(calendar, now)) {
        (Some(entry), Some(today)) => trading_days_between(calendar, entry, today)
            .map_err(|error| ManageError::Calendar(error.to_string()))?,
        _ => None,
    };
    Ok(ManageFacts::new(ManageFactsInput {
        market: lot.market(),
        stage: lot.memory.stage,
        high_water: lot.memory.high_water,
        atr_at_entry: lot.memory.atr_at_entry,
        // §4-1: the sessions a ladder leg waited in are not counted (zero for
        // every lot but a `SWING_PM_V3` one).
        bars_held: lot
            .memory
            .bars_held()
            .map(|bars| bars.saturating_sub(lot.memory.ladder_wait_sessions)),
        trading_days_held,
        entry_structure_lo: lot.memory.entry_structure_lo,
        target_at_entry: lot.memory.target_at_entry,
        lean: forecast.map(|forecast| forecast.lean),
        forecast_axes: forecast.map_or(0, |forecast| forecast.axes),
        risk_anchor_stop: lot.memory.risk_anchor,
        pyramid,
        ladder,
    })?)
}

/// The latest daily higher low of `daily` (completed bars, oldest first) whose
/// pivot bar is at or after index `from` (the entry's session): confirmed lows
/// of `pivot_bars` bars each side (`fractal_pivots`), the first one from
/// `from` on, then every low above the previous one (`STRATEGY.md` §7-1 단계
/// 2). The runner ([`ladder_facts`]) and the counterfactual arms read the
/// same rule.
pub(crate) fn daily_higher_low(
    daily: &[Bar],
    from: usize,
    pivot_bars: usize,
) -> Option<(usize, Price)> {
    let mut last_low: Option<i64> = None;
    let mut higher: Option<(usize, Price)> = None;
    for pivot in fractal_pivots(daily, pivot_bars) {
        if pivot.kind != SwingKind::Low || pivot.idx < from {
            continue;
        }
        if last_low.is_none_or(|low| pivot.price.raw() > low) {
            higher = Some((pivot.idx, pivot.price));
        }
        last_low = Some(pivot.price.raw());
    }
    higher
}

/// `SWING_PM_V4`'s structure at one bar decision (`STRATEGY.md` §7-1,
/// `stock_position::policies::ladder`): confirmed lows of `pivot_bars`
/// completed bars each side (`fractal_pivots`) on `D1` and on the intraday
/// series, from completed bars known at `now` on the lot's price grid. The
/// daily higher lows count from the entry's day: the first confirmed low after
/// it, then every low above the previous one. Also returns the end of the
/// latest daily higher low, so the add that uses it can be recorded. Nothing is
/// known before the first fill, and an incomputable ATR or EMA is unknown, not
/// zero.
fn ladder_facts(
    lot: &ManagedLot,
    bars: &BarStore,
    spec: &LadderSpec,
    scale: u8,
    now: i64,
    add_context: AddContext,
) -> Result<(LadderFacts, Option<i64>), ManageError> {
    let empty = LadderFacts {
        daily_higher_low: None,
        daily_atr: None,
        intraday_low: None,
        add: None,
        playbook: None,
    };
    let Some(first) = lot.memory.first_fill_ns else {
        return Ok((empty, None));
    };
    let instrument = lot.instrument();
    let series = |tf: Timeframe| -> (Vec<Bar>, Vec<i64>) {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        for bar in bars.completed(instrument, tf) {
            if bar.provenance.occurred_at_ns <= now
                && bar.provenance.available_at_ns <= now
                && actionable(bar.provenance.quality)
                && bar.bar.price_scale() == scale
            {
                out.push(*bar.bar);
                ends.push(bar.provenance.occurred_at_ns);
            }
        }
        (out, ends)
    };
    let (daily, daily_end) = series(Timeframe::D1);
    let from = daily_end
        .iter()
        .position(|&end| end > first)
        .unwrap_or(daily.len());
    let higher = daily_higher_low(&daily, from, spec.pivot_bars);
    let to_price = |value: f64| -> Result<Option<Price>, ManageError> {
        let scaled = (value * 10f64.powi(i32::from(scale))).round();
        if !scaled.is_finite() || scaled <= 0.0 || scaled >= 9.0e15 {
            return Ok(None);
        }
        #[allow(clippy::cast_possible_truncation)]
        let raw = scaled as i64;
        Ok(Some(Price::new(raw, scale)?))
    };
    let daily_atr = match wilder_atr(&daily, 14) {
        Ok(Some(atr)) => to_price(atr.stat())?,
        _ => None,
    };
    let (intraday, intraday_end) = series(spec.intraday_tf);
    let intraday_low = fractal_pivots(&intraday, spec.pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low && intraday_end[pivot.idx] > first)
        .map(|pivot| pivot.price);
    let used = lot.memory.ladder_add_pivot_ns;
    let add = match (higher, daily.last()) {
        (Some((idx, _)), Some(close)) if used.is_none_or(|used| daily_end[idx] > used) => {
            let from = used.unwrap_or(first);
            let high = (0..=idx)
                .filter(|&i| daily_end[i] > from)
                .map(|i| daily[i].high().raw())
                .max();
            let closes: Vec<Price> = daily.iter().map(Bar::close).collect();
            let ema20 = match ema_series(&closes, 20) {
                Ok(values) => match values.last().copied().flatten() {
                    Some(value) => to_price(value)?,
                    None => None,
                },
                Err(_) => None,
            };
            match high {
                Some(high) => Some(LadderAddFacts {
                    prior_swing_high: Price::new(high, scale)?,
                    daily_close: close.close(),
                    ema20,
                }),
                None => None,
            }
        }
        _ => None,
    };
    let higher_end = higher.map(|(idx, _)| daily_end[idx]);
    // STR-32 WP6: a playbook lot's PM variant (module doc of
    // `stock_strategy::playbook::pm`).
    let playbook = match spec.playbooks {
        Some(rule) => {
            let trail_bars = |minutes: u32| -> Vec<Bar> {
                match minutes {
                    15 => series(Timeframe::M15).0,
                    // M3: the M1 lane rolled into whole three-minute buckets.
                    _ => roll_minutes(&series(Timeframe::M1).0, minutes),
                }
            };
            let read = PlaybookRead {
                daily: &daily,
                daily_end: &daily_end,
                daily_atr,
                first,
                now,
                scale,
                add_context,
            };
            playbook_stop(lot, &rule, spec, &read, &trail_bars)?
        }
        None => None,
    };
    Ok((
        LadderFacts {
            daily_higher_low: higher.map(|(_, price)| price),
            daily_atr,
            intraday_low,
            add,
            playbook,
        },
        higher_end,
    ))
}

/// The PM variant's stop for a playbook lot (STR-32 WP6): the lot's playbook
/// from its candidate's pair in `rule` (an intraday momentum rule's lot is
/// PB-MOM), the variant's numbers (`pm::params`), and `pm::raise` over the
/// lot's average, frozen 1 R, high water, legs, the trail TF's latest
/// confirmed swing low since the first fill and the variant's D1 EMA. PB-MOM
/// trails M3 in its first session and M15 after the close
/// (`PmParams::after_close`), its first session's structure low then its hard
/// stop ([`mom_day_low`], `PM_MOM_DAY_LOW`). The proposal names the reducer's rules:
/// break-even `BREAKEVEN_ARM`, a swing low or the EMA `STRUCTURE_BREAKEVEN`;
/// its record code (`pm::record_code`) goes on the raise's PM link.
/// `None` = the lot is no playbook lot (its pair unknown to the rule).
fn playbook_stop(
    lot: &ManagedLot,
    rule: &DiscoveryRule,
    spec: &LadderSpec,
    read: &PlaybookRead<'_>,
    trail_bars: &dyn Fn(u32) -> Vec<Bar>,
) -> Result<Option<PlaybookStop>, ManageError> {
    use stock_strategy::playbook::pm::{self, AddTrigger, MovingAverage, PmFacts, RaiseReason};
    let PlaybookRead {
        daily,
        daily_end,
        daily_atr,
        first,
        now,
        scale,
        add_context,
    } = *read;
    let Some(playbook) = lot_playbook(lot, rule) else {
        return Ok(None);
    };
    let params = pm::params(pm::variant_of(playbook));
    let state = lot.state();
    // 1 R = the average less the plan's H (`initial_stop`, the V2 scenario's
    // hard stop; moved only by a capital action's re-base), never the stop in
    // force: a raised stop would shrink R and arm each step early, and a stop
    // at the average would leave no R at all — no EMA switch, no trail (lead
    // 46 pre-install review 2026-10-13).
    let Some(risk) = playbook_risk(state.initial_stop(), state.avg_price()) else {
        return Ok(Some(PlaybookStop {
            proposal: None,
            reason: None,
            max_adds: params.max_adds,
            add_trigger: None,
        }));
    };
    // PB-MOM after its first session: the swing trail of the after-close TF.
    let tz = stock_data::calendar::market_tz(lot.market());
    let first_day = stock_data::calendar::local_datetime(first, tz).date_naive();
    let today = stock_data::calendar::local_datetime(now, tz).date_naive();
    let trail_tf = match params.after_close {
        Some(after) if today > first_day => after.trail_tf,
        _ => params.trail_tf,
    };
    let trail = trail_bars(trail_tf.minutes());
    let swing_low = fractal_pivots(&trail, spec.pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low && trail[pivot.idx].ts_ns() >= first)
        .map(|pivot| pivot.price);
    let switch_ma = match params.switch_ma {
        Some(MovingAverage::D1Ema(period)) => {
            let closes: Vec<Price> = daily.iter().map(Bar::close).collect();
            let period = usize::try_from(period).unwrap_or(usize::MAX);
            match ema_series(&closes, period) {
                Ok(values) => values.last().copied().flatten().and_then(|value| {
                    let scaled = (value * 10f64.powi(i32::from(scale))).round();
                    #[allow(clippy::cast_possible_truncation)]
                    (scaled.is_finite() && scaled > 0.0 && scaled < 9.0e15)
                        .then(|| Price::new(scaled as i64, scale).ok())
                        .flatten()
                }),
                Err(_) => None,
            }
        }
        None => None,
    };
    let all_legs_filled = ladder_legs_done(state);
    let average = state.avg_price();
    let facts = PmFacts {
        average,
        risk,
        high_water: lot.memory.high_water.unwrap_or(average),
        all_legs_filled,
        trail_swing_low: swing_low,
        switch_ma,
        breakeven_cost_bps: spec.breakeven_cost_bps,
    };
    let raised = pm::raise(&params, &facts);
    let mut proposal = raised.map(|(price, reason)| {
        let rule = match reason {
            RaiseReason::Breakeven => Rule::BreakevenArm,
            RaiseReason::SwingLow | RaiseReason::MovingAverage => Rule::StructureBreakeven,
        };
        (rule, price)
    });
    let mut reason = raised.map(|(_, reason)| pm::record_code(reason, &params, trail_tf));
    // STR-32 §2 PB-MOM after its first session: that session's structure low is the swing's hard
    // stop ([`mom_day_low`], frozen on the sidecar) — offered while it is the higher (raise-only
    // stays the reducer's).
    if params.after_close.is_some()
        && today > first_day
        && let Some(low) = lot.memory.mom_day_low
        && low.scale() == scale
        && proposal.is_none_or(|(_, level)| low.raw() > level.raw())
    {
        proposal = Some((Rule::StructureBreakeven, low));
        reason = Some(pm::MOM_DAY_LOW_CODE);
    }
    // The variant's add (STR-32 WP6, lead 46 pre-install review 5): decided on the latest
    // completed bar; the policy adds on it alone, under §7-1b's safety (stop ≥ average,
    // one add, the size, the stop it brings).
    let rvol_ok = add_context
        .rvol
        .is_some_and(|rvol| rvol >= add_context.rvol_min);
    let fired = match params.add {
        AddTrigger::PullbackHighBreak => {
            rvol_ok && pullback_high_break(daily, daily_end, first, &trail)
        }
        AddTrigger::NewHighOnVolume => rvol_ok && new_high_close(first, &trail),
        AddTrigger::BreakoutPullbackReclaim => {
            match (
                lot.memory.breakout.map(|mark| mark.pivot),
                daily_atr,
                add_context.buffer_bps,
            ) {
                (Some(pivot), Some(atr), Some(buffer_bps)) => {
                    let half = i128::from(atr.raw())
                        * i128::from(stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM)
                        / 1_000_000;
                    breakout_pullback_reclaim(
                        pivot,
                        i64::try_from(half).unwrap_or(i64::MAX),
                        buffer_bps,
                        first,
                        &trail_bars(5),
                    )
                }
                _ => false,
            }
        }
    };
    Ok(Some(PlaybookStop {
        proposal,
        reason,
        max_adds: params.max_adds,
        add_trigger: fired.then(|| params.add.code()),
    }))
}

/// The playbook a lot is managed by: its support scenario's (TRADING-PIPELINE §7-3, kept at the
/// entry), else its candidate's pair's in `rule`, PB-MOM for an intraday momentum rule's lot;
/// `None` = no playbook lot.
fn lot_playbook(
    lot: &ManagedLot,
    rule: &DiscoveryRule,
) -> Option<stock_strategy::playbook::Playbook> {
    use stock_strategy::playbook::Playbook;
    if let Some(code) = lot.memory.support_playbook.as_deref() {
        return Playbook::ALL
            .into_iter()
            .find(|playbook| playbook.code() == code);
    }
    match rule.pair_of_scope(lot.memory.candidate_id.structural_scope()) {
        Some((setup, timing)) => stock_strategy::playbook::of_pair(setup, timing),
        None if rule.kind() == DiscoveryKind::IntradayMomentum => Some(Playbook::Mom),
        None => None,
    }
}

/// PB-MOM's structure low of its first session (STR-32 §2 "마감 뒤에는 그날 구조 저점을 H 로 하는
/// 스윙 관리"): once the session of the first fill has ended, [`session_structure_low`] of that
/// session's M1 lane since the fill; `None` before, for a lot that is not PB-MOM, and while the
/// lane holds none of that session.
fn mom_day_low(
    lot: &ManagedLot,
    bars: &BarStore,
    rule: &DiscoveryRule,
    now: i64,
    scale: u8,
    pivot_bars: usize,
) -> Option<Price> {
    if lot_playbook(lot, rule) != Some(stock_strategy::playbook::Playbook::Mom) {
        return None;
    }
    let first = lot.memory.first_fill_ns?;
    let tz = stock_data::calendar::market_tz(lot.market());
    let day = |at: i64| stock_data::calendar::local_datetime(at, tz).date_naive();
    let first_day = day(first);
    if day(now) <= first_day {
        return None;
    }
    let session: Vec<Bar> = readable_bars(bars, lot.instrument(), Timeframe::M1, scale, now)
        .into_iter()
        .map(|(bar, _)| bar)
        .filter(|bar| bar.ts_ns() >= first && day(bar.ts_ns()) == first_day)
        .collect();
    session_structure_low(&session, pivot_bars)
}

/// The structure low of one session's M1 bars since a fill (oldest first): the latest confirmed
/// M3 swing low of their three-minute roll-up — the M3 trail's own structure — else, with none
/// confirmed, the lowest M3 low; `None` without one whole M3 bar.
fn session_structure_low(m1: &[Bar], pivot_bars: usize) -> Option<Price> {
    let m3 = roll_minutes(m1, 3);
    fractal_pivots(&m3, pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low)
        .map(|pivot| pivot.price)
        .or_else(|| m3.iter().map(Bar::low).min_by_key(|low| low.raw()))
}

/// What [`playbook_stop`] reads beyond the lot (the daily lane, its D1 ATR, the instants and
/// the add's context).
#[derive(Clone, Copy)]
struct PlaybookRead<'a> {
    daily: &'a [Bar],
    daily_end: &'a [i64],
    daily_atr: Option<Price>,
    first: i64,
    now: i64,
    scale: u8,
    add_context: AddContext,
}

/// What a playbook lot's add trigger reads beyond its bars (STR-32 WP6): the session's RVOL
/// (`SESSION.ACTIVITY` `tick_rvol`, when a decision may read it), the package's minimum
/// (`anticipatory_rvol_min`, the bar the entry hold reads) and its `X` buffer.
#[derive(Clone, Copy, Debug, Default)]
struct AddContext {
    rvol: Option<f64>,
    rvol_min: f64,
    buffer_bps: Option<u32>,
}

/// PM-PULL's add ([`stock_strategy::playbook::pm::AddTrigger::PullbackHighBreak`], "눌림 고점
/// 돌파 + 거래량"): the pullback's high = the highest high of the last
/// [`super::score_geometry::PULLBACK_WINDOW`] completed D1 bars ending at or before the first
/// fill (the pullback the lot bought into, `no_news_window`'s start); the latest trail bar
/// since the fill closed over it and the one before it did not — the break, once.
fn pullback_high_break(daily: &[Bar], daily_end: &[i64], first: i64, trail: &[Bar]) -> bool {
    let before: Vec<&Bar> = daily
        .iter()
        .zip(daily_end)
        .filter(|(_, end)| **end <= first)
        .map(|(bar, _)| bar)
        .collect();
    let window = &before[before
        .len()
        .saturating_sub(super::score_geometry::PULLBACK_WINDOW)..];
    let Some(high) = window.iter().map(|bar| bar.high().raw()).max() else {
        return false;
    };
    let since: Vec<&Bar> = trail.iter().filter(|bar| bar.ts_ns() >= first).collect();
    match since.as_slice() {
        [.., previous, last] => last.close().raw() > high && previous.close().raw() <= high,
        [last] => last.close().raw() > high,
        [] => false,
    }
}

/// PM-MOM's add ([`stock_strategy::playbook::pm::AddTrigger::NewHighOnVolume`], "새 고가 +
/// 거래량"): the latest trail bar since the first fill closed over every earlier one's high.
fn new_high_close(first: i64, trail: &[Bar]) -> bool {
    let since: Vec<&Bar> = trail.iter().filter(|bar| bar.ts_ns() >= first).collect();
    let Some((last, earlier)) = since.split_last() else {
        return false;
    };
    earlier
        .iter()
        .map(|bar| bar.high().raw())
        .max()
        .is_some_and(|high| last.close().raw() > high)
}

/// How near under a resistance band's low the price comes before the zone machine watches
/// it, and how far over a broken band's high a pullback counts as its retest: 0.3 D1 ATR
/// (TRADING-PIPELINE §12-1 "존 ± 0.3 ATR", lead 46 approved [U]).
const ZONE_APPROACH_ATR_PPM: i128 = 300_000;

/// A held playbook lot's zone machine (TRADING-PIPELINE §12-1, SB-74 B, lead 46 2026-10-13).
/// The lot's scenario revision (`rev`, from the entry's), the cushion `X − H` of the entry
/// (every new `H` keeps it under the new `X`), the band watched, the band last broken —
/// the new support — and whether its retest was taken, the add a zone event asks for
/// until it is taken, and the M15 bar last judged (one event a bar).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneMemory {
    rev: u32,
    cushion: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    watch: Option<ZoneBand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    broken: Option<ZoneBand>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    retested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_add: Option<String>,
    #[serde(default)]
    adds_at_pending: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_m15_end_ns: Option<i64>,
    /// The band of the last event (the raise's record).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<ZoneBand>,
    /// At the last breakout, whether the latest M5 close was over the band's high —
    /// recorded only (decision h: the breakout is the M15 close, confirmed by RVOL alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    m5_close_over_hi: Option<bool>,
    /// The watched band was touched since its watch began — a print or an M15 high at or over
    /// its low (lead 6e D1 2026-10-14, 정민님 "저항선 닿고 하락"): a rejection needs it first.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    touched: bool,
    /// A strong band's rejection took the profit and its sell has not gone out yet (a gate held
    /// it): asked again at each decision while the close stays over the lot's average.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    take_profit: bool,
    /// The last zone event recorded without an act, and why (lead 6e D2: before the machine
    /// starts — every leg filled or a band broken — a rejection is recorded only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    noted: Option<String>,
    /// The lot's latest zone revision link (`SCENARIO_REVISION`, [`zone_revision_link`]): the
    /// `after` of the next — the entry's scenario link until the first (CODEMAP A5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision_link: Option<String>,
}

/// The note of a rejection before the zone machine started ([`ZoneMemory::noted`]).
const ZONE_REJECT_BEFORE_START: &str = "ZONE_REJECT_BEFORE_START";

/// The record of one zone event (TRADING-PIPELINE §12-1 "존이 바뀔 때마다 근거", CODEMAP A5): a
/// PM link under the event's cause (`pm:<lot>:<code>:<decision_at_ns>`), no order and no stop
/// under it — every event the machine judged, a raise or an add following it or not
/// ([`zone_step`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZoneMark {
    /// The price came within the approach of the first resistance band: it is watched.
    Watch,
    /// The watched band broke: the lot's next scenario revision (`SCENARIO_STRENGTHENED`).
    Breakout,
    /// The watched band rejected the price once the machine started: the lot's next scenario
    /// revision (`SCENARIO_WEAKENED`).
    Reject,
    /// A rejection before the machine started — recorded only (lead 6e D2).
    RejectNoted,
    /// The broken band's first pullback, reclaimed on M5: an add asked.
    Retest,
}

impl ZoneMark {
    /// Every zone mark.
    pub const ALL: [ZoneMark; 5] = [
        ZoneMark::Watch,
        ZoneMark::Breakout,
        ZoneMark::Reject,
        ZoneMark::RejectNoted,
        ZoneMark::Retest,
    ];

    /// Stable contract string: the record's cause.
    pub const fn code(self) -> &'static str {
        match self {
            ZoneMark::Watch => "ZONE_WATCH",
            ZoneMark::Breakout => "ZONE_BREAKOUT",
            ZoneMark::Reject => "ZONE_REJECT",
            ZoneMark::RejectNoted => ZONE_REJECT_BEFORE_START,
            ZoneMark::Retest => "ZONE_RETEST",
        }
    }

    /// Parses a contract string; `None` for any other.
    pub fn from_code(code: &str) -> Option<ZoneMark> {
        ZoneMark::ALL.into_iter().find(|mark| mark.code() == code)
    }

    /// The one-hot label the record stamps (`zone_event_<event>` = 1, the desk's category).
    const fn label(self) -> &'static str {
        match self {
            ZoneMark::Watch => "zone_event_watch",
            ZoneMark::Breakout => "zone_event_breakout",
            ZoneMark::Reject => "zone_event_reject",
            ZoneMark::RejectNoted => "zone_event_reject_noted",
            ZoneMark::Retest => "zone_event_retest",
        }
    }
}

/// The numbers a zone event's record and revision carry (CODEMAP A5, the desk's "어느 존·근거"):
/// the lot's scenario revision after the event, the band's edges and strength (scale 3), and
/// `X` and `H` (`X` less the entry's cushion) as they stand after it.
fn zone_notes(
    zone: &ZoneMemory,
    band: &ZoneBand,
    x: Option<Price>,
) -> Result<Vec<NumericObservation>, ManageError> {
    let mut notes = vec![
        NumericObservation::new("zone_rev", i128::from(zone.rev), 0).map_err(tape_error)?,
        observation("zone_lo", band.lo)?,
        observation("zone_hi", band.hi)?,
    ];
    if let Some(strength) = band.strength_milli {
        notes.push(
            NumericObservation::new("zone_strength", i128::from(strength), 3)
                .map_err(tape_error)?,
        );
    }
    if let Some(x) = x {
        notes.push(observation("zone_x", x)?);
        let h = x.raw().saturating_sub(zone.cushion);
        if h > 0 {
            notes.push(observation("zone_h", Price::new(h, x.scale())?)?);
        }
    }
    Ok(notes)
}

/// A zone event's record ([`ZoneMark`]): a PM link under the event's cause with no order and no
/// stop under it, naming the decision's read set (the band's `STRUCTURE.CONFLUENCE` among it);
/// `notes` follow its one-hot label. A record its decision already made is not made twice.
fn zone_record(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    (judge, account): (&Judge, &AccountGates),
    inputs: &ZoneInputs<'_>,
    mark: ZoneMark,
    notes: Vec<NumericObservation>,
) -> Result<(), ManageError> {
    let decision = Decision {
        cause: Cause::Zone(mark),
        actor: ActionActor::Auto,
        facts: inputs.read.to_vec(),
        class: PriorityClass::Position,
        source_seq: inputs.source_seq,
        at_ns: inputs.now,
        account,
        context: judge.context(),
    };
    let link_id = TapeLink::link_id_for(StepKind::EntryPmIntent, &decision.id(lot));
    if work.batch.links.iter().any(|link| link.link_id == link_id) {
        return Ok(());
    }
    let mut numeric = vec![NumericObservation::new(mark.label(), 1, 0).map_err(tape_error)?];
    numeric.extend(notes);
    let (link, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// The rule id a held lot's zone revision fingerprint is framed under (CODEMAP A5).
const ZONE_REVISION_RULE: &str = "manage_zone_revision.v1";

/// A held lot's scenario revision on the tape (TRADING-PIPELINE §12-D 8, CODEMAP A5, lead 6e
/// 2026-10-14): a `SCENARIO_REVISION` link `zone:<scenario_id>@<rev>@<decision_at_ns>` caused by
/// the entry's `CANDIDATE_TRANSITION` link — the tape orders a parent's kind strictly before its
/// child's, so a revision cannot hang under the one before it — and following the lot's previous
/// revision (`after`): the entry's scenario link first, then the last zone revision
/// ([`ZoneMemory::revision_link`], read from `zone` before the caller replaces it). Its numbers:
/// the kind (`revision_scenario_strengthened` / `revision_scenario_weakened` = 1) and
/// [`zone_notes`]; its facts the decision's read set; its fingerprint frames the position, the
/// kind, the id, the band, `X`, the cushion and the facts. The lot's PM links keep the entry's
/// scenario link as their parent (the exit plan's prefix, `ExecutionPlan::order`). Returns its
/// link id.
fn zone_revision_link(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    zone: &ZoneMemory,
    kind: stock_domain::scenario::ScenarioRevisionKind,
    band: &ZoneBand,
    inputs: &ZoneInputs<'_>,
) -> Result<String, ManageError> {
    let package = work.package(lot)?;
    let id = format!(
        "zone:{}@{}@{}",
        lot.state.pin().scenario_id(),
        zone.rev,
        inputs.now
    );
    let x = lot.memory.entry_structure_lo;
    let mut numeric = vec![
        NumericObservation::new(
            format!("revision_{}", kind.code().to_ascii_lowercase()),
            1,
            0,
        )
        .map_err(tape_error)?,
    ];
    numeric.extend(zone_notes(zone, band, x)?);
    let mut lines = vec![
        lot.position_id.as_str().to_owned(),
        kind.code().to_owned(),
        id.clone(),
        band.lo.raw().to_string(),
        band.hi.raw().to_string(),
        band.id.clone().unwrap_or_default(),
        x.map_or_else(String::new, |x| x.raw().to_string()),
        zone.cushion.to_string(),
    ];
    lines.extend(inputs.read.iter().map(|fact| fact.as_str().to_owned()));
    let framed: Vec<&str> = lines.iter().map(String::as_str).collect();
    let fingerprint = stock_domain::fingerprint::compute(
        &package.abi,
        &framed_digest(ZONE_REVISION_RULE, &framed),
    );
    let ordering = work.key(PriorityClass::Position, inputs.source_seq, id.clone())?;
    let item = StepItem::new(
        StepKind::ScenarioRevision,
        id,
        fingerprint,
        ordering,
        numeric,
    )
    .map_err(tape_error)?;
    let parent = TapeLink::link_id_for(
        StepKind::CandidateTransition,
        lot.memory.entry.candidate_item.id(),
    );
    let after = zone
        .revision_link
        .clone()
        .unwrap_or_else(|| lot.memory.entry.scenario_link.clone());
    let link = TapeLink::new(Some(parent), inputs.read.to_vec(), item).with_after(after);
    let link_id = link.link_id.clone();
    work.link(&lot.account, link);
    Ok(link_id)
}

/// Every planned ladder leg of the lot is filled or gone: none planned, working or being
/// cancelled (the PM variants' "다리 다 참", and the zone machine's start, D2).
fn ladder_legs_done(state: &PositionState) -> bool {
    state.ladder().rungs().iter().all(|rung| {
        rung.kind() != RungKind::Ladder
            || !matches!(
                rung.status(),
                RungStatus::Planned | RungStatus::Working | RungStatus::CancelPending
            )
    })
}

/// A `STRUCTURE.CONFLUENCE` band as the zone machine keeps it: its edges, af's stable id when
/// the fact states one (`res1_id`; an intraday refold moves the edges, not the id), and the
/// instant it broke (`0` while watched).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneBand {
    lo: Price,
    hi: Price,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// af's band strength (`res1_strength`, scale 3), when the fact states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strength_milli: Option<i64>,
    #[serde(default)]
    at_ns: i64,
}

/// One zone event ([`zone_decide`]).
#[derive(Clone, Debug, PartialEq, Eq)]
enum ZoneEvent {
    /// The price came within the approach of the first resistance band: watch it.
    Watch(ZoneBand),
    /// The watched band broke on the M15 close with session RVOL (at the bar's end).
    Breakout(ZoneBand),
    /// The watched band rejected the price: an M15 close under its low less the buffer.
    Reject(ZoneBand),
    /// The first pullback into the broken band, reclaimed on M5.
    Retest(ZoneBand),
}

/// What [`zone_step`] reads beyond the lot and the view.
struct ZoneInputs<'a> {
    pivot_bars: usize,
    close: Price,
    now: i64,
    first: i64,
    atr: Price,
    buffer_bps: u32,
    rvol_ok: bool,
    read: &'a [EventId],
    source_seq: u64,
}

/// Whether `a` and `b` are the same band: af's ids when both carry one, else the edges.
fn same_band(a: &ZoneBand, b: &ZoneBand) -> bool {
    match (&a.id, &b.id) {
        (Some(left), Some(right)) => left == right,
        _ => a.lo == b.lo && a.hi == b.hi,
    }
}

/// The view's `STRUCTURE.CONFLUENCE` fact the zone machine may read: actionable, published after
/// the lot's first fill and available by `now` ([`zone_res1`]); its event id joins the decision's
/// read set (CODEMAP A5: the replay fingerprint binds the band a zone decision read).
fn zone_fact(view: &TruthView, first: i64, now: i64) -> Option<&NormalizedFact> {
    let fact = view
        .facts
        .get(&CapabilityId("STRUCTURE.CONFLUENCE".to_owned()))?;
    (actionable(fact.quality)
        && fact.occurred_at_ns > first
        && fact.occurred_at_ns <= now
        && fact.available_at_ns <= now)
        .then_some(fact)
}

/// The first resistance band above the price on the view's `STRUCTURE.CONFLUENCE` fact, when
/// the fact was published after the lot's first fill (lead 46: the zone machine reads no band
/// judged before the lot existed) and a decision may read it; a band of intraday evidence
/// only (`res1_intraday_only`, af) is no zone — it never moves `X`. `None` otherwise, or off
/// the lane's scale.
fn zone_res1(view: &TruthView, first: i64, now: i64, scale: u8) -> Option<ZoneBand> {
    let fact = zone_fact(view, first, now)?;
    let intraday_only = fact
        .values
        .get("res1_intraday_only")
        .is_some_and(|flag| flag.raw() != 0)
        || fact
            .flags
            .get("res1_intraday_only")
            .copied()
            .unwrap_or(false);
    if intraday_only {
        return None;
    }
    let (lo, hi) = (fact.values.get("res1_lo")?, fact.values.get("res1_hi")?);
    if lo.scale() != scale || hi.scale() != scale {
        return None;
    }
    Some(ZoneBand {
        lo: Price::new(lo.raw(), scale).ok()?,
        hi: Price::new(hi.raw(), scale).ok()?,
        id: fact.codes.get("res1_id").cloned(),
        strength_milli: fact
            .values
            .get("res1_strength")
            .filter(|strength| strength.scale() == 3)
            .map(|strength| strength.raw()),
        at_ns: 0,
    })
}

/// The zone event of one decision (TRADING-PIPELINE §12-1), from the lot's zone memory, the
/// first resistance band, the decision's close, the latest completed M15 bar `(close, end)`,
/// the completed M5 bars, the D1 ATR, whether the session RVOL clears the package's minimum,
/// and the `X` buffer:
/// * watching a band, on a fresh M15 bar: a close over its high with the RVOL is its
///   breakout (one definition + one confirmation, decision h); once the band was touched
///   ([`ZoneMemory::touched`]), a close under its low less the buffer its rejection; else
///   nothing;
/// * a broken band not yet retested, whatever band is watched and whether a fresh M15 bar came
///   or not (CODEMAP A6 — a breakout of the same decision goes first): the first M5 bar
///   reaching its high + 0.3 ATR, then the M5 reclaim over its low (`confirm::reclaim`)
///   confirmed on the latest bar;
/// * nothing watched: a first resistance band that is not the broken one, the close within
///   0.3 ATR under its low: watch it.
#[allow(clippy::too_many_arguments)]
fn zone_decide(
    zone: &ZoneMemory,
    res1: Option<&ZoneBand>,
    close: Price,
    m15: Option<(Price, i64)>,
    m5: &[Bar],
    atr: i64,
    rvol_ok: bool,
    buffer_bps: u32,
) -> Option<ZoneEvent> {
    let approach = i128::from(atr) * ZONE_APPROACH_ATR_PPM / 1_000_000;
    if let Some(band) = &zone.watch
        && let Some((close15, end)) =
            m15.filter(|(_, end)| zone.last_m15_end_ns.is_none_or(|last| *end > last))
    {
        if close15.raw() > band.hi.raw() && rvol_ok {
            return Some(ZoneEvent::Breakout(ZoneBand {
                at_ns: end,
                ..band.clone()
            }));
        }
        // Lead 6e D1 (정민님 "저항선 닿고 하락"): a fall that never touched the band is no
        // rejection — the lot is simply held.
        if zone.touched
            && i128::from(close15.raw()) * BP_I128
                < i128::from(band.lo.raw()) * (BP_I128 - i128::from(buffer_bps))
        {
            return Some(ZoneEvent::Reject(band.clone()));
        }
    }
    // CODEMAP A6 (§12-D D-8): the broken band's retest is judged whatever band is watched — on
    // M5, a fresh M15 bar or not.
    if let Some(band) = &zone.broken
        && !zone.retested
        && band_reclaim(
            i128::from(band.hi.raw()) + approach,
            band.lo,
            buffer_bps,
            band.at_ns,
            m5,
        )
    {
        return Some(ZoneEvent::Retest(band.clone()));
    }
    if zone.watch.is_some() {
        return None;
    }
    let band = res1?;
    if zone
        .broken
        .as_ref()
        .is_some_and(|broken| same_band(broken, band))
    {
        return None;
    }
    (i128::from(close.raw()) >= i128::from(band.lo.raw()) - approach)
        .then(|| ZoneEvent::Watch(band.clone()))
}

/// Basis points per unit, as `i128`.
const BP_I128: i128 = 10_000;

/// The band strength (scale 3) from which a resistance's rejection takes the profit
/// (정민님 §19 ① 2026-10-13 17:0x: "강도 중·대 위 저항 존"): `6 ln 2 ≈ 4.159`, the strength at
/// which af's hold score (`level_engine::hold_score`, `1 − e^(−s/6)`) outweighs a neutral
/// pressure on its own [U].
const ZONE_TP_MIN_STRENGTH_MILLI: i64 = 4_159;

/// What a zone event asks of the decision beyond the stop and the add.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ZoneOutcome {
    /// Nothing more.
    Held,
    /// A strong resistance rejected the price over the lot's average: take the profit
    /// (`PM_TP_ZONE_REJECT`, §19 ①).
    TakeProfit,
}

/// The zone machine on one decision of a held playbook lot (TRADING-PIPELINE §12-1, SB-74 B):
/// [`zone_decide`]'s event acted on —
/// * watch: the band is kept;
/// * breakout: the lot's next scenario revision — `X' = max(X, ⌊band low × (1 − buffer)⌋)` (the
///   broken resistance is the new support), `H' = X' − the entry's cushion`, the stop
///   proposed at `H'` (raise-only stays the reducer's; `PM_ZONE_BREAKOUT`), the planned and
///   resting ladder legs withdrawn (`LEGS_WITHDRAWN_ON_ZONE_BREAKOUT` — the machine starts
///   here, legs filled or not; the swing trail is free once they are gone), and an add
///   asked (`PM_ADD_ZONE_BREAKOUT`); `X'` becomes the lot's `entry_structure_lo`, so the
///   §4-1 close judgement (EXIT_BY_AVG) reads the new support;
/// * rejection (§19 ①, 정민님 2026-10-13: no fixed take-profit line — a zone decides), only
///   after a touch (lead 6e D1) and once the machine started — every ladder leg filled or a
///   band broken (D2; before, the rejection is noted, [`ZONE_REJECT_BEFORE_START`]): of a
///   strong band ([`ZONE_TP_MIN_STRENGTH_MILLI`]) with the close over the lot's average, the
///   whole lot takes its profit ([`ZoneOutcome::TakeProfit`], `PM_TP_ZONE_REJECT`) — asked
///   again at each decision while a gate holds it and the close stays over the average; of a
///   strong band under the average, nothing — the stop path has it; of a weak band (or one
///   whose strength is not stated), the stop proposed at the latest confirmed M15 swing low
///   since the fill (`PM_ZONE_REJECT`);
/// * retest: an add asked (`PM_ADD_ZONE_RETEST`).
///
/// An asked add stands while no add was taken since and the price is over the broken band's
/// low; the policy then sizes it under §7-1b (stop ≥ average, the size, the stop it brings)
/// and the variant's add count. A stop proposal replaces the variant's when it is higher.
///
/// Every event is recorded on the tape (CODEMAP A5, [`zone_record`]); a breakout
/// (`SCENARIO_STRENGTHENED`) and a rejection the machine acted on (`SCENARIO_WEAKENED`) are the
/// lot's next scenario revision — `rev + 1` and its `SCENARIO_REVISION` link
/// ([`zone_revision_link`]).
fn zone_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    view: &TruthView,
    bars: &BarStore,
    (judge, account): (&Judge, &AccountGates),
    inputs: &ZoneInputs<'_>,
    playbook: &mut PlaybookStop,
) -> Result<ZoneOutcome, ManageError> {
    use stock_domain::scenario::ScenarioRevisionKind;
    use stock_strategy::playbook::pm::{
        ZONE_ADD_BREAKOUT_CODE, ZONE_ADD_RETEST_CODE, ZONE_BREAKOUT_CODE, ZONE_REJECT_CODE,
    };
    let scale = inputs.close.scale();
    let instrument = lot.instrument().to_owned();
    let m15 = readable_bars(bars, &instrument, Timeframe::M15, scale, inputs.now);
    let m15_last = m15.last().map(|(bar, end)| (bar.close(), *end));
    let m1: Vec<Bar> = readable_bars(bars, &instrument, Timeframe::M1, scale, inputs.now)
        .into_iter()
        .map(|(bar, _)| bar)
        .collect();
    let m5 = roll_minutes(&m1, 5);
    // CODEMAP A11: a broken band waits for its retest on M5 rolled from the M1 lane — an empty
    // lane says so rather than never firing unseen.
    if lot
        .memory
        .zone
        .as_ref()
        .is_some_and(|zone| zone.broken.is_some() && !zone.retested)
    {
        note_unjudged(lot, "ZONE_RETEST", m1.is_empty(), inputs.now);
    }
    let res1 = zone_res1(view, inputs.first, inputs.now, scale);
    let mut zone = match &lot.memory.zone {
        Some(zone) => zone.clone(),
        None => {
            let (Some(x), Some(h)) = (lot.memory.entry_structure_lo, lot.state.initial_stop())
            else {
                return Ok(ZoneOutcome::Held);
            };
            ZoneMemory {
                rev: lot.state.pin().originating_scenario_revision(),
                cushion: x.raw().saturating_sub(h.raw()).max(0),
                ..ZoneMemory::default()
            }
        }
    };
    // Lead 6e D1: the watched band touched — this decision's price, or the high of an M15 bar
    // not judged yet, at or over its low.
    let touches = |band: &ZoneBand, judged: Option<i64>| {
        inputs.close.raw() >= band.lo.raw()
            || m15.iter().any(|(bar, end)| {
                judged.is_none_or(|last| *end > last) && bar.high().raw() >= band.lo.raw()
            })
    };
    if let Some(band) = &zone.watch
        && !zone.touched
    {
        zone.touched = touches(band, zone.last_m15_end_ns);
    }
    // Lead 6e D2 (TRADING-PIPELINE §12-1): the machine acts on a rejection once it started —
    // every ladder leg filled, or a band broken (the breakout starts it, withdrawing the legs).
    let started = ladder_legs_done(&lot.state) || zone.broken.is_some();
    let judged_before = zone.last_m15_end_ns;
    let event = zone_decide(
        &zone,
        res1.as_ref(),
        inputs.close,
        m15_last,
        &m5,
        inputs.atr.raw(),
        inputs.rvol_ok,
        inputs.buffer_bps,
    );
    let adds_taken = lot.state.pyramid_book().map_or(0, |book| book.adds_taken);
    let mut next = zone;
    if let Some((_, end)) = m15_last {
        next.last_m15_end_ns = Some(next.last_m15_end_ns.map_or(end, |last| last.max(end)));
    }
    let mut raise: Option<(Price, &'static str)> = None;
    let mut outcome = ZoneOutcome::Held;
    // CODEMAP A5: every event is recorded (a PM link under its `ZONE_*` cause), a raise or not;
    // a breakout and a rejection the machine acts on are the lot's next scenario revision.
    let gates = (judge, account);
    match event {
        Some(ZoneEvent::Watch(band)) => {
            next.touched = touches(&band, judged_before);
            next.watch = Some(band.clone());
            let notes = zone_notes(&next, &band, lot.memory.entry_structure_lo)?;
            zone_record(work, lot, gates, inputs, ZoneMark::Watch, notes)?;
        }
        Some(ZoneEvent::Breakout(band)) => {
            next.touched = false;
            let x_now = lot.memory.entry_structure_lo.map_or(i64::MIN, |x| x.raw());
            let x_band = i64::try_from(
                i128::from(band.lo.raw()) * (BP_I128 - i128::from(inputs.buffer_bps)) / BP_I128,
            )
            .map_err(|_| ManageError::Internal("a zone line overflows"))?;
            let x_new = x_now.max(x_band);
            let h_new = x_new.saturating_sub(next.cushion);
            next.rev = next.rev.saturating_add(1);
            next.watch = None;
            next.retested = false;
            next.m5_close_over_hi = m5.last().map(|bar| bar.close().raw() > band.hi.raw());
            next.pending_add = Some(ZONE_ADD_BREAKOUT_CODE.to_owned());
            next.adds_at_pending = adds_taken;
            next.broken = Some(band.clone());
            next.last = Some(band.clone());
            lot.memory.entry_structure_lo = Some(Price::new(x_new, scale)?);
            if h_new > 0 {
                raise = Some((Price::new(h_new, scale)?, ZONE_BREAKOUT_CODE));
            }
            next.revision_link = Some(zone_revision_link(
                work,
                lot,
                &next,
                ScenarioRevisionKind::Strengthened,
                &band,
                inputs,
            )?);
            let mut notes = zone_notes(&next, &band, lot.memory.entry_structure_lo)?;
            if let Some(over) = next.m5_close_over_hi {
                notes.push(
                    NumericObservation::new("zone_m5_close_over_hi", i128::from(over), 0)
                        .map_err(tape_error)?,
                );
            }
            zone_record(work, lot, gates, inputs, ZoneMark::Breakout, notes)?;
            let decision = Decision {
                cause: Cause::LegsWithdrawnOnZoneBreakout,
                actor: ActionActor::Auto,
                facts: inputs.read.to_vec(),
                class: PriorityClass::Position,
                source_seq: inputs.source_seq,
                at_ns: inputs.now,
                account,
                context: judge.context(),
            };
            withdraw_zone_legs(work, lot, &decision)?;
        }
        Some(ZoneEvent::Reject(band)) if !started => {
            next.watch = None;
            next.touched = false;
            next.last = Some(band.clone());
            next.noted = Some(ZONE_REJECT_BEFORE_START.to_owned());
            let notes = zone_notes(&next, &band, lot.memory.entry_structure_lo)?;
            zone_record(work, lot, gates, inputs, ZoneMark::RejectNoted, notes)?;
        }
        Some(ZoneEvent::Reject(band)) => {
            next.watch = None;
            next.touched = false;
            let strong = band
                .strength_milli
                .is_some_and(|strength| strength >= ZONE_TP_MIN_STRENGTH_MILLI);
            next.rev = next.rev.saturating_add(1);
            next.last = Some(band.clone());
            if strong {
                // Kept until its sell goes out (below) — a gate holding it does not drop it.
                next.take_profit = inputs.close.raw() > lot.state.avg_price().raw();
            } else {
                let trail: Vec<Bar> = m15.iter().map(|(bar, _)| *bar).collect();
                raise = fractal_pivots(&trail, inputs.pivot_bars)
                    .into_iter()
                    .rfind(|pivot| {
                        pivot.kind == SwingKind::Low && trail[pivot.idx].ts_ns() >= inputs.first
                    })
                    .map(|pivot| (pivot.price, ZONE_REJECT_CODE));
            }
            next.revision_link = Some(zone_revision_link(
                work,
                lot,
                &next,
                ScenarioRevisionKind::Weakened,
                &band,
                inputs,
            )?);
            let mut notes = zone_notes(&next, &band, lot.memory.entry_structure_lo)?;
            for (label, flag) in [
                ("zone_strong", strong),
                ("zone_take_profit", next.take_profit),
            ] {
                notes
                    .push(NumericObservation::new(label, i128::from(flag), 0).map_err(tape_error)?);
            }
            if let Some((level, _)) = raise {
                notes.push(observation("zone_trail", level)?);
            }
            // Lead 6e 2026-10-14: a weak rejection's raise at or under the PM variant's own
            // proposal, or under the stop in force, moves nothing — recorded, so Shadow measures
            // how often before any tighter rule (정민님 §2-1: no cut without a measurement).
            if let Some((level, _)) = raise {
                if let Some((_, variant)) = playbook.proposal
                    && level.raw() <= variant.raw()
                {
                    notes.push(
                        NumericObservation::new("zone_reject_raise_subsumed", 1, 0)
                            .map_err(tape_error)?,
                    );
                    notes.push(observation("zone_variant_stop", variant)?);
                }
                if lot
                    .state
                    .stop()
                    .is_some_and(|stop| level.raw() <= stop.raw())
                {
                    notes.push(
                        NumericObservation::new("zone_reject_raise_under_stop", 1, 0)
                            .map_err(tape_error)?,
                    );
                }
            }
            zone_record(work, lot, gates, inputs, ZoneMark::Reject, notes)?;
        }
        Some(ZoneEvent::Retest(band)) => {
            next.retested = true;
            next.pending_add = Some(ZONE_ADD_RETEST_CODE.to_owned());
            next.adds_at_pending = adds_taken;
            next.last = Some(band.clone());
            let notes = zone_notes(&next, &band, lot.memory.entry_structure_lo)?;
            zone_record(work, lot, gates, inputs, ZoneMark::Retest, notes)?;
        }
        None => {}
    }
    // A strong rejection's take-profit stands until its sell goes out: asked again at each
    // decision while the close stays over the lot's average, given up at or under it.
    if next.take_profit {
        if work.sell_working(lot) {
            next.take_profit = false;
        } else if inputs.close.raw() > lot.state.avg_price().raw() {
            outcome = ZoneOutcome::TakeProfit;
        } else {
            next.take_profit = false;
        }
    }
    if let Some(code) = next.pending_add.clone() {
        let standing = adds_taken == next.adds_at_pending
            && next
                .broken
                .as_ref()
                .is_some_and(|band| inputs.close.raw() > band.lo.raw());
        if standing {
            playbook.add_trigger = Some(if code == ZONE_ADD_RETEST_CODE {
                ZONE_ADD_RETEST_CODE
            } else {
                ZONE_ADD_BREAKOUT_CODE
            });
        } else {
            next.pending_add = None;
        }
    }
    if let Some((level, code)) = raise
        && playbook
            .proposal
            .is_none_or(|(_, held)| level.raw() > held.raw())
    {
        playbook.proposal = Some((Rule::StructureBreakeven, level));
        playbook.reason = Some(code);
    }
    lot.memory.zone = Some(next);
    Ok(outcome)
}

/// What [`invalid_step`] reads beyond the lot, the view and the bars.
struct InvalidStep<'a> {
    rule: &'a DiscoveryRule,
    first: i64,
    now: i64,
    close: Price,
    daily_atr: Option<Price>,
    add_context: AddContext,
    read: &'a [EventId],
    source_seq: u64,
}

/// A held playbook lot's core invalidation (정민님 §19 ⑨, lead 46 17:3x; `invalid.rs`, the table
/// `stock_strategy::playbook::pm::Invalidation`): its playbook from its candidate's pair (a
/// PB-BRK pair entered after the D1 confirmation, `BreakoutBar::AfterConfirmed`, is PB-BRK-PB;
/// an intraday momentum rule's lot PB-MOM), PB-MOM's entry bar and PB-EVT's gap frozen at the
/// first decision that holds them, then every condition that holds now and has not held before:
/// a withdrawal discards the planned legs and cancels the resting ones under its
/// `PM_INVALID_*` cause (the support revision's [`pm::NEXT_SUPPORT_LINK`] on the record); a raise
/// and a record are kept on the sidecar. Every raise that held is offered as the PM variant's
/// proposal while it is the highest (raise-only, the reducer's).
///
/// [`pm::NEXT_SUPPORT_LINK`]: stock_strategy::playbook::pm::NEXT_SUPPORT_LINK
fn invalid_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (view, bars, calendar): (&TruthView, &BarStore, &dyn MarketCalendar),
    (judge, account): (&Judge, &AccountGates),
    step: &InvalidStep<'_>,
    playbook: &mut PlaybookStop,
) -> Result<(), ManageError> {
    use stock_strategy::playbook::Playbook;
    use stock_strategy::playbook::pm::{InvalidAction, Invalidation, NEXT_SUPPORT_LINK};
    let Some(mut memory) = lot.memory.invalid.clone() else {
        return Ok(());
    };
    let scale = step.close.scale();
    if memory.level.scale() != scale {
        return Ok(());
    }
    let Some(mut kind) = lot_playbook(lot, step.rule) else {
        return Ok(());
    };
    if kind == Playbook::Brk
        && matches!(
            lot.memory.breakout,
            Some(BreakoutMark {
                bar: Some(BreakoutBar::AfterConfirmed),
                ..
            })
        )
    {
        kind = Playbook::BrkPb;
    }
    let instrument = lot.instrument().to_owned();
    let d1 = readable_bars(bars, &instrument, Timeframe::D1, scale, step.now);
    let m15 = readable_bars(bars, &instrument, Timeframe::M15, scale, step.now);
    if kind == Playbook::Mom && memory.entry_bar_low.is_none() {
        memory.entry_bar_low = super::invalid::entry_bar_low(
            step.first,
            &readable_bars(bars, &instrument, Timeframe::M1, scale, step.now),
        );
    }
    if kind == Playbook::Evt && memory.gap_mid.is_none() {
        memory.gap_mid = super::invalid::gap_midpoint(step.first, &d1);
    }
    let breakout = match lot.memory.breakout {
        Some(BreakoutMark {
            pivot,
            bar: Some(BreakoutBar::Found { end_ns, .. }),
        }) => Some((pivot, end_ns)),
        _ => None,
    };
    let cushion = match (
        lot.memory.zone.as_ref(),
        lot.memory.entry_structure_lo,
        lot.state.initial_stop(),
    ) {
        (Some(zone), _, _) => Some(zone.cushion),
        (None, Some(x), Some(h)) => Some(x.raw().saturating_sub(h.raw()).max(0)),
        _ => None,
    };
    let vwap = session_activity(view, calendar, step.now)
        .filter(|(_, quality)| *quality == Quality::Healthy)
        .and_then(|(fact, _)| {
            let turnover = fact.values.get(SESSION_TURNOVER)?;
            let volume = fact.values.get(SESSION_VOLUME)?;
            (volume.raw() > 0).then(|| to_f64(*turnover) / to_f64(*volume))
        });
    let legs_open = lot.state.ladder().rungs().iter().any(|rung| {
        rung.kind() == RungKind::Ladder
            && matches!(
                rung.status(),
                RungStatus::Planned | RungStatus::Working | RungStatus::CancelPending
            )
    });
    let read = super::invalid::InvalidRead {
        playbook: kind,
        first: step.first,
        level: Some(memory.level),
        x: lot.memory.entry_structure_lo,
        cushion,
        breakout,
        d1: &d1,
        m15: &m15,
        daily_atr: step.daily_atr,
        buffer_bps: step.add_context.buffer_bps.unwrap_or(0),
        vwap,
        rvol: step.add_context.rvol,
        legs_open,
        entry_bar_low: memory.entry_bar_low,
        gap_mid: memory.gap_mid,
    };
    for verdict in super::invalid::judge(&read) {
        let code = verdict.it.code();
        if memory.held.iter().any(|mark| mark.code == code) {
            continue;
        }
        let detail = match verdict.it.action() {
            InvalidAction::Wait => format!("{} | {NEXT_SUPPORT_LINK}", verdict.detail),
            InvalidAction::Raise | InvalidAction::Record => verdict.detail.clone(),
        };
        memory.held.push(InvalidMark {
            code: code.to_owned(),
            at_ns: step.now,
            raise_to: verdict.raise_to,
            detail,
        });
        if verdict.it.action() == InvalidAction::Wait {
            let decision = Decision {
                cause: Cause::PlaybookInvalid(verdict.it),
                actor: ActionActor::Auto,
                facts: step.read.to_vec(),
                class: PriorityClass::Position,
                source_seq: step.source_seq,
                at_ns: step.now,
                account,
                context: judge.context(),
            };
            withdraw_zone_legs(work, lot, &decision)?;
        }
    }
    for mark in &memory.held {
        if let Some(level) = mark.raise_to
            && level.scale() == scale
            && let Some(it) = Invalidation::from_code(&mark.code)
            && playbook
                .proposal
                .is_none_or(|(_, held)| level.raw() > held.raw())
        {
            playbook.proposal = Some((Rule::StructureBreakeven, level));
            playbook.reason = Some(it.code());
        }
    }
    lot.memory.invalid = Some(memory);
    Ok(())
}

/// The planned ladder legs written off and the resting ones asked to cancel at a zone
/// breakout (`LEGS_WITHDRAWN_ON_ZONE_BREAKOUT`, lead 46: as §7-1b withdraws them before the
/// first add).
fn withdraw_zone_legs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
) -> Result<(), ManageError> {
    let planned = planned(lot, &[RungKind::Ladder]);
    discard_rungs(work, lot, decision, &planned)?;
    let live: Vec<String> = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Ladder && rung.status().is_open())
        .filter_map(|rung| {
            rung.order()
                .map(|order| order.order_id().as_str().to_owned())
        })
        .collect();
    for intent in &live {
        want_cancel(work, lot, intent, CancelReason::PyramidWithdrawsPlan)?;
    }
    Ok(())
}

/// The first M5 bar at or after `since_ns` whose low reaches `touch`, then the M5 reclaim over
/// `band_low` (`confirm::reclaim`, its floor `band_low` less the buffer) confirmed on the
/// latest bar.
fn band_reclaim(touch: i128, band_low: Price, buffer_bps: u32, since_ns: i64, m5: &[Bar]) -> bool {
    let since: Vec<Bar> = m5
        .iter()
        .filter(|bar| bar.ts_ns() >= since_ns)
        .copied()
        .collect();
    let Some(at) = since
        .iter()
        .position(|bar| i128::from(bar.low().raw()) <= touch)
    else {
        return false;
    };
    match stock_data::confirm::reclaim(&since[at..], band_low, buffer_bps) {
        Ok(stock_data::confirm::Decision::Confirmed(verdict)) => {
            at + verdict.index + 1 == since.len()
        }
        _ => false,
    }
}

/// PM-BRK's add ([`stock_strategy::playbook::pm::AddTrigger::BreakoutPullbackReclaim`],
/// "돌파 뒤 첫 눌림(PB-BRK-PB) 성공 시 불타기"): after the first fill, the first M5 bar whose low
/// reached the breakout band (`pivot + half`, the band `pivot ± 0.5 D1 ATR` the factory's
/// PB-BRK-PB reads) starts the pullback; the M5 reclaim over it (`stock_data::confirm::reclaim`,
/// its floor `pivot − half` less the buffer) confirmed on the latest bar.
fn breakout_pullback_reclaim(
    pivot: Price,
    half: i64,
    buffer_bps: u32,
    first: i64,
    m5: &[Bar],
) -> bool {
    let Ok(band_low) = Price::new(pivot.raw().saturating_sub(half), pivot.scale()) else {
        return false;
    };
    band_reclaim(
        i128::from(pivot.raw()) + i128::from(half),
        band_low,
        buffer_bps,
        first,
        m5,
    )
}

/// The completed bars `(bar, end)` of `instrument`'s `tf` lane a decision at `now` may read,
/// on the lane's price `scale`.
fn readable_bars(
    bars: &BarStore,
    instrument: &str,
    tf: Timeframe,
    scale: u8,
    now: i64,
) -> Vec<(Bar, i64)> {
    bars.completed(instrument, tf)
        .filter(|bar| {
            bar.provenance.occurred_at_ns <= now
                && bar.provenance.available_at_ns <= now
                && actionable(bar.provenance.quality)
                && bar.bar.price_scale() == scale
        })
        .map(|bar| (*bar.bar, bar.provenance.occurred_at_ns))
        .collect()
}

/// The cause a judgement reading the M1 lane records when the lane holds nothing it could read
/// (CODEMAP A11): no socket roll-up for a US name outside SB-47, a gap in the tape.
const UNJUDGED_M1_LANE_EMPTY: &str = "M1_LANE_EMPTY";

/// `judgement` could not be made for want of M1 bars (`empty`) — noted once with the instant —
/// or could (the note cleared) ([`ManageMemory::unjudged`]).
fn note_unjudged(lot: &mut ManagedLot, judgement: &str, empty: bool, now: i64) {
    let key = format!("{judgement}:{UNJUDGED_M1_LANE_EMPTY}");
    if empty {
        lot.memory.unjudged.entry(key).or_insert(now);
    } else {
        lot.memory.unjudged.remove(&key);
    }
}

/// Freezes a PB-BRK lot's breakout bar at the first decision after its fill (lead 46 C2
/// review 3), while the M1 lane still holds it ([`breakout_bar`]). Once frozen it is kept.
/// Not held for want of any M1 bar up to the fill, it says so ([`note_unjudged`],
/// `BREAKOUT_BAR`): no failed-breakout judgement for that lot.
fn freeze_breakout(lot: &mut ManagedLot, bars: &BarStore, scale: u8, now: i64) {
    let (Some(mark), Some(first)) = (lot.memory.breakout, lot.memory.first_fill_ns) else {
        return;
    };
    if mark.bar.is_some() || mark.pivot.scale() != scale {
        return;
    }
    let instrument = lot.instrument();
    let m1 = readable_bars(bars, instrument, Timeframe::M1, scale, now);
    let found = breakout_bar(
        mark.pivot,
        first,
        &readable_bars(bars, instrument, Timeframe::D1, scale, now),
        &m1,
    );
    let lane_empty = !m1.iter().any(|(_, end)| *end <= first);
    lot.memory.breakout = Some(BreakoutMark {
        bar: Some(found),
        ..mark
    });
    if found == BreakoutBar::NotHeld {
        note_unjudged(lot, "BREAKOUT_BAR", lane_empty, now);
    }
}

/// The breakout bar of a lot bought at `first` over `pivot` (STR-32 §2 PB-BRK): a completed
/// D1 bar ending at or before the fill that closed over the pivot makes it a PB-BRK-PB entry
/// ([`BreakoutBar::AfterConfirmed`]); else the latest completed M1 bar ending at or before
/// the fill that closed over the pivot (`[U]`: the trigger's own bar, `playbook_entry`
/// `Rule::Brk`), or [`BreakoutBar::NotHeld`].
fn breakout_bar(pivot: Price, first: i64, d1: &[(Bar, i64)], m1: &[(Bar, i64)]) -> BreakoutBar {
    let over = |bar: &Bar| bar.close().raw() > pivot.raw();
    if d1
        .iter()
        .any(|(bar, end)| *end <= first && bar.ts_ns() < first && over(bar))
    {
        return BreakoutBar::AfterConfirmed;
    }
    m1.iter()
        .rev()
        .find(|(bar, end)| *end <= first && over(bar))
        .map_or(BreakoutBar::NotHeld, |(bar, end)| BreakoutBar::Found {
            low: bar.low(),
            end_ns: *end,
        })
}

/// STR-32 §2 PB-BRK 실패 돌파 ("M15 종가 < 피벗 − 버퍼 그리고 돌파 봉 저가 이탈 → 손절"): for a
/// lot whose frozen breakout bar was found ([`BreakoutMark`]), the verdict of
/// `stock_data::confirm::failed_breakout` over the completed M15 bars that began after it,
/// the buffer the package's `invalidation_confirm_buffer_bps` (the scan's) — on any day, the
/// bar frozen. No mark, a PB-BRK-PB entry, no bar found, no bars: false.
fn failed_breakout(
    lot: &ManagedLot,
    bars: &BarStore,
    buffer_bps: u32,
    scale: u8,
    now: i64,
) -> bool {
    let Some(BreakoutMark {
        pivot,
        bar: Some(BreakoutBar::Found { low, end_ns }),
    }) = lot.memory.breakout
    else {
        return false;
    };
    if pivot.scale() != scale {
        return false;
    }
    breakout_failed(
        pivot,
        low,
        end_ns,
        buffer_bps,
        &readable_bars(bars, lot.instrument(), Timeframe::M15, scale, now),
    )
}

/// [`failed_breakout`] over the completed M15 bars `(bar, end)`.
fn breakout_failed(
    pivot: Price,
    low: Price,
    end_ns: i64,
    buffer_bps: u32,
    m15: &[(Bar, i64)],
) -> bool {
    let after: Vec<Bar> = m15
        .iter()
        .filter(|(bar, _)| bar.ts_ns() >= end_ns)
        .map(|(bar, _)| *bar)
        .collect();
    matches!(
        stock_data::confirm::failed_breakout(&after, pivot, buffer_bps, low),
        Ok(stock_data::confirm::Decision::Confirmed(_))
    )
}

/// A PB-BRK lot's breakout, frozen so its failure is judged on any later day (lead 46 C2
/// review 3: the M1 lane holds about one session, so the bar read at the check was gone the
/// next morning).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BreakoutMark {
    /// The scenario's `E`.
    pivot: Price,
    /// What the first decision after the fill found ([`breakout_bar`]); absent until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bar: Option<BreakoutBar>,
}

/// The breakout bar of a PB-BRK lot ([`breakout_bar`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum BreakoutBar {
    /// A completed D1 bar ending at or before the first fill closed over the pivot: a
    /// PB-BRK-PB entry, whose `X` is the breakout band's — no failed-breakout exit.
    AfterConfirmed,
    /// The breakout bar: its low and the instant it ended.
    Found { low: Price, end_ns: i64 },
    /// No completed M1 bar ending at or before the fill closed over the pivot: nothing to
    /// judge a failure against.
    NotHeld,
}

/// A playbook lot's 1 R per share: `average − H`, `H` the plan's hard stop
/// (`initial_stop`); `None` when there is no `H`, it is on another scale, or
/// it is not below the average.
fn playbook_risk(initial_stop: Option<Price>, average: Price) -> Option<Price> {
    let h = initial_stop?;
    (h.scale() == average.scale() && h.raw() < average.raw())
        .then(|| Price::new(average.raw() - h.raw(), average.scale()).ok())
        .flatten()
}

/// `bars` (completed M1, oldest first) rolled into whole `minutes`-wide
/// buckets on the UTC minute grid (KR 09:00 KST and US 09:30 ET both fall on
/// it for three minutes); a bucket missing a minute bar is left out.
fn roll_minutes(bars: &[Bar], minutes: u32) -> Vec<Bar> {
    let width = i64::from(minutes) * 60_000_000_000;
    let mut out = Vec::new();
    let mut start = 0;
    while start < bars.len() {
        let bucket = bars[start].ts_ns().div_euclid(width);
        let mut end = start;
        while end < bars.len() && bars[end].ts_ns().div_euclid(width) == bucket {
            end += 1;
        }
        let group = &bars[start..end];
        if group.len() == usize::try_from(minutes).unwrap_or(0) {
            let high = group.iter().map(Bar::high).max_by_key(|price| price.raw());
            let low = group.iter().map(Bar::low).min_by_key(|price| price.raw());
            let volume: i64 = group.iter().map(Bar::volume).sum();
            if let (Some(high), Some(low)) = (high, low)
                && let Ok(bar) = Bar::new(
                    bucket * width,
                    group[0].open(),
                    high,
                    low,
                    group[group.len() - 1].close(),
                    volume,
                )
            {
                out.push(bar);
            }
        }
        start = end;
    }
    out
}

/// A `MarketData` event. The probe key is never fed: `evaluate` reads the
/// price and the swing low only.
fn market_event(ordering: OrderingKey, last: Price, structure_low: Option<Price>) -> PositionEvent {
    PositionEvent::MarketData {
        ordering,
        last,
        structure_low,
    }
}

fn probe_key() -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: 0,
        priority_class: PriorityClass::HotMarket.as_u8(),
        source_seq: 0,
        stable_id: "probe".to_owned(),
    }
}

/// Feeds the engine clock, then the price: the deadline a breach arms is
/// measured from this instant, and the facts that armed it are kept.
#[allow(clippy::too_many_arguments)]
fn feed_price(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    now: i64,
    source_seq: u64,
    price: Price,
    structure_low: Option<Price>,
    quality: Quality,
    facts: &[EventId],
    policy: &dyn PositionPolicy,
) -> Result<Transition<PositionState, PositionIntent>, ManageError> {
    if now != lot.state.clock_ns() {
        let ordering = work.key(PriorityClass::Position, 0, format!("clock:{now}"))?;
        reduce(
            lot,
            &PositionEvent::Clock {
                ordering,
                now_ns: now,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    let armed = lot.state.protection_due_ns().is_some();
    let stable = facts.first().map_or("mark", EventId::as_str).to_owned();
    let ordering = work.key(
        PriorityClass::HotMarket,
        source_seq,
        format!("mark:{stable}"),
    )?;
    let transition = reduce(
        lot,
        &market_event(ordering, price, structure_low),
        quality,
        policy,
    )?;
    if !armed && lot.state.protection_due_ns().is_some() {
        lot.memory.breach_facts = facts.to_vec();
    }
    Ok(transition)
}

// ── gates ────────────────────────────────────────────────────────────────────

/// What a decision would send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// ③, the deadline fallback, a human protective command.
    Protective,
    /// A discretionary `MARKET` exit.
    Discretionary,
    /// A `LIMIT` take-profit.
    Reduce,
    /// A stop move: no order.
    Raise,
}

fn action_of(fired: &Fired) -> Action {
    match &fired.proposal {
        Proposal::Exit {
            purpose: Purpose::ProtectiveExit,
        } => Action::Protective,
        Proposal::Exit { .. } => Action::Discretionary,
        Proposal::Reduce { .. } => Action::Reduce,
        // An add sends no sell and moves no stop until it fills; it is judged
        // by `pyramid_step` under the new-risk gates, never here.
        Proposal::RaiseStop { .. } | Proposal::Pyramid { .. } => Action::Raise,
    }
}

/// The gates of one decision (module doc, "Gates") but the working sell,
/// which needs the other lots.
struct Judge {
    /// The manage window: the lattice may decide.
    session_ok: bool,
    /// Matching: an order may be sent.
    matching_ok: bool,
    /// The session said `HALTED`.
    halted: bool,
    /// The session is `REGULAR` — the only one an entry is planned in
    /// (`plan.rs` gate 3) — and stays so for [`ADD_CLOSE_LEAD_NS`]: the only
    /// window a pyramid add goes out in.
    add_window_open: bool,
    draining: bool,
    instrument: InstrumentGates,
    /// KR: the lot's mark is at or under the session's 하한가 (IN-0064).
    lower_limit_locked: bool,
    /// The lot's sell ceiling (`AccountGates::sell_ceilings`).
    sell_ceiling: Option<i64>,
    /// The account's venue takes orders ([`AccountGates::order_capable`]).
    capable: bool,
    /// The session phase the decision read.
    phase: Option<SessionState>,
    market: MarketId,
    now_ns: i64,
}

impl Judge {
    /// The judge with the KR 하한가 lock read at `price` — the price the
    /// decision reads (IN-0064): a mark at or under the session's lower
    /// limit locks a protective sell whatever the lot's previous mark was,
    /// and a mark off it unlocks one the previous mark locked.
    fn at_price(mut self, price: Price) -> Judge {
        if self.market == MarketId::Kr {
            self.lower_limit_locked = matches!(
                self.instrument.price_band,
                Ok(band) if price.scale() == band.lower.scale() && price.raw() <= band.lower.raw()
            );
        }
        self
    }

    fn new(
        gates: &ManageGates,
        account: &AccountGates,
        lot: &ManagedLot,
        session: Option<SessionState>,
        now_ns: i64,
        calendar: &dyn MarketCalendar,
    ) -> Judge {
        let instrument = account
            .instruments
            .get(lot.instrument())
            .copied()
            .unwrap_or(InstrumentGates::UNKNOWN);
        let lower_limit_locked = lot.market() == MarketId::Kr
            && match (instrument.price_band, lot.state.mark()) {
                (Ok(band), Some(mark)) => {
                    mark.scale() == band.lower.scale() && mark.raw() <= band.lower.raw()
                }
                _ => false,
            };
        Judge {
            session_ok: manage_window(lot.market(), session),
            matching_ok: matching_window(lot.market(), session, now_ns, calendar),
            halted: session == Some(SessionState::Halted),
            add_window_open: session == Some(SessionState::Regular)
                && add_window_open(calendar, now_ns),
            draining: gates.draining,
            instrument,
            lower_limit_locked,
            sell_ceiling: account
                .sell_ceilings
                .get(lot.lot_id.as_str())
                .map(|ceiling| ceiling.raw()),
            capable: account.order_capable,
            phase: session,
            market: lot.market(),
            now_ns,
        }
    }

    /// The first gate that refuses `action` on data that is (`data_ok`) or is
    /// not actionable.
    fn hold(&self, action: Action, data_ok: bool) -> Option<HoldReason> {
        if !self.session_ok || (action != Action::Raise && !self.matching_ok) {
            return Some(HoldReason::SessionClosed);
        }
        if !data_ok {
            return Some(HoldReason::DataNotActionable);
        }
        // A sell of shares the broker has not delivered yet (LIVE-12) — protective
        // too: there is nothing to sell until they arrive.
        if action != Action::Raise && self.sell_ceiling.is_some_and(|ceiling| ceiling <= 0) {
            return Some(HoldReason::CorporateActionPending);
        }
        let order = matches!(action, Action::Discretionary | Action::Reduce);
        if !order {
            return None;
        }
        if self.draining {
            return Some(HoldReason::Draining);
        }
        if !self.instrument.truth_fresh {
            return Some(HoldReason::TruthNotFresh);
        }
        let stale = match self.instrument.market_event_ns {
            Some(event) if event <= self.now_ns => self.now_ns - event >= ESCALATE_TIER_NS,
            _ => true,
        };
        if stale {
            return Some(HoldReason::StaleEscalation);
        }
        match (action, self.instrument.quote) {
            (Action::Discretionary, QuoteState::Absent | QuoteState::Unusable)
            | (Action::Reduce, QuoteState::Unusable) => Some(HoldReason::QuoteUnusable),
            _ => None,
        }
    }

    /// The conditions a sell issued now goes out under.
    fn context(&self) -> IssueContext {
        IssueContext {
            date: local_datetime(self.now_ns, market_tz(self.market)).date_naive(),
            truth_fresh: self.instrument.truth_fresh,
            halted: self.halted,
            lock: if self.halted {
                Some(ProtectionLock::Halted)
            } else if matches!(self.instrument.vi, ViState::Active) {
                Some(ProtectionLock::ViSinglePrice)
            } else if self.lower_limit_locked {
                Some(ProtectionLock::LowerLimitLock)
            } else {
                None
            },
            session: OrderSession::Regular,
            phase: self.phase,
            matching: self.matching_ok,
            fresh: self
                .instrument
                .market_event_ns
                .is_some_and(|at| self.now_ns.saturating_sub(at) < ESCALATE_TIER_NS)
                && self.instrument.quote != QuoteState::Unusable,
            capable: self.capable,
        }
    }
}

// ── cancels ──────────────────────────────────────────────────────────────────

/// Decides every cancel request of a call once, at its end, from each order's
/// final state: an order the venue holds (`SUBMITTED`/`ACK`/`PARTIAL`), with a
/// cancel wanted and no attempt in flight. A cancel decided inside the call
/// could name an order a later fact of the same call finished, and the host
/// refuses a whole tick that cancels an order no venue works.
fn flush_cancels(work: &mut Work<'_>) {
    let mut sent = Vec::new();
    for lot in work.book.lots.values_mut() {
        let tracks = lot.memory.buys.iter_mut().chain(
            lot.memory
                .exits
                .iter_mut()
                .map(|(id, t)| (id, &mut t.order)),
        );
        for (intent_id, track) in tracks {
            if let Some(reason) = track.cancel_wanted
                && !track.cancel_sent
                && track.at_venue()
            {
                track.cancel_sent = true;
                sent.push(ManageOutput::Cancel {
                    position_id: lot.position_id.clone(),
                    intent_id: intent_id.clone(),
                    reason,
                });
            }
        }
    }
    work.batch.outputs.extend(sent);
}

fn track_mut<'l>(lot: &'l mut ManagedLot, intent_id: &str) -> Option<&'l mut OrderTrack> {
    if lot.memory.buys.contains_key(intent_id) {
        return lot.memory.buys.get_mut(intent_id);
    }
    lot.memory
        .exits
        .get_mut(intent_id)
        .map(|ticket| &mut ticket.order)
}

/// Wants a cancel of `lot`'s order `intent_id`; [`flush_cancels`] sends it at
/// the end of the call when the order can take it.
fn want_cancel(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    intent_id: &str,
    reason: CancelReason,
) -> Result<(), ManageError> {
    if track_mut(lot, intent_id).is_none() {
        // A rung order this module never issued: its first sight is the
        // reducer's request, and the reducer calls it working.
        lot.memory.buys.insert(
            intent_id.to_owned(),
            OrderTrack {
                state: None,
                ..OrderTrack::issued()
            },
        );
        work.book
            .intents
            .insert(intent_id.to_owned(), lot.position_id.clone());
    }
    let track =
        track_mut(lot, intent_id).ok_or(ManageError::Internal("a cancel names no order"))?;
    if track.cancel_wanted.is_none() {
        track.cancel_wanted = Some(reason);
    }
    Ok(())
}

/// The cancels a transition asks for: every `ReapRung` and `CancelEntry`.
fn reap(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    transition: &Transition<PositionState, PositionIntent>,
    reason: CancelReason,
) -> Result<(), ManageError> {
    for intent in &transition.intents {
        match intent {
            PositionIntent::CancelEntry { order_id, .. } => {
                want_cancel(work, lot, order_id.as_str(), reason)?;
            }
            PositionIntent::ReapRung { rung, .. } => {
                let order = lot
                    .state
                    .ladder()
                    .by_id(rung)
                    .and_then(|(_, planned)| planned.order())
                    .map(|order| order.order_id().as_str().to_owned())
                    .ok_or(ManageError::Internal("a reaped rung names no order"))?;
                want_cancel(work, lot, &order, reason)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A protective decision found a sell working: every resting `LIMIT`
/// take-profit of the account and instrument is asked to cancel.
fn cancel_first(work: &mut Work<'_>, lot: &mut ManagedLot) -> Result<(), ManageError> {
    fn resting(each: &ManagedLot) -> Vec<String> {
        each.memory
            .exits
            .iter()
            .filter(|(_, ticket)| {
                ticket.order.working()
                    && ticket.registered == Purpose::Reduce
                    && ticket.limit.is_some()
            })
            .map(|(id, _)| id.clone())
            .collect()
    }
    for id in resting(lot) {
        want_cancel(work, lot, &id, CancelReason::ProtectCancelFirst)?;
    }
    let others: Vec<String> = work
        .book
        .lots
        .values()
        .filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
                && !resting(other).is_empty()
        })
        .map(|other| other.position_id.clone())
        .collect();
    for id in others {
        let mut other = work.take(&id)?;
        for intent in resting(&other) {
            want_cancel(work, &mut other, &intent, CancelReason::ProtectCancelFirst)?;
        }
        work.put(other);
    }
    Ok(())
}

// ── decisions ────────────────────────────────────────────────────────────────

/// One PM decision's provenance.
struct Decision<'a> {
    cause: Cause,
    actor: ActionActor,
    facts: Vec<EventId>,
    class: PriorityClass,
    source_seq: u64,
    at_ns: i64,
    account: &'a AccountGates,
    /// The conditions a sell it issues goes out under.
    context: IssueContext,
}

impl Decision<'_> {
    /// `pm:<lot>:<cause>:<decision_at_ns>`: the PM item id, and for a sell the
    /// intent id.
    fn id(&self, lot: &ManagedLot) -> String {
        format!(
            "pm:{}:{}:{}",
            lot.lot_id.as_str(),
            self.cause.code(),
            self.at_ns
        )
    }

    fn fingerprint(&self, package: &PmPackage, lot: &ManagedLot) -> String {
        let mut lines = vec![lot.position_id.as_str(), self.cause.code()];
        lines.extend(self.facts.iter().map(EventId::as_str));
        stock_domain::fingerprint::compute(&package.abi, &framed_digest(DECISION_RULE, &lines))
    }
}

/// What a decision sells.
#[derive(Clone, Copy)]
struct Sell {
    qty: Qty,
    limit: Option<Price>,
    purpose: Purpose,
    registered: Purpose,
    stop_to: Option<Price>,
}

/// Turns a decision's transition into its outputs: the sell it emitted or the
/// stop it raised, and the cancels it asked for.
fn absorb(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    transition: &Transition<PositionState, PositionIntent>,
) -> Result<(), ManageError> {
    absorb_noting(work, lot, decision, transition, Vec::new())
}

/// [`absorb`], with `raise_notes` recorded on a raise's PM link beside its
/// `stop` (a playbook raise's reason, STR-32 WP6).
fn absorb_noting(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    transition: &Transition<PositionState, PositionIntent>,
    raise_notes: Vec<NumericObservation>,
) -> Result<(), ManageError> {
    let mut sell: Option<Sell> = None;
    let mut stop_to = None;
    for intent in &transition.intents {
        match intent {
            PositionIntent::OrderIntent {
                side: Side::Sell,
                qty,
                limit,
                purpose,
                ..
            } => {
                let emitted = Sell {
                    qty: *qty,
                    limit: *limit,
                    purpose: *purpose,
                    registered: *purpose,
                    stop_to: None,
                };
                if sell.replace(emitted).is_some() {
                    return Err(ManageError::Internal("one decision emitted two sells"));
                }
            }
            PositionIntent::OrderIntent { .. } => {
                return Err(ManageError::Internal("a management decision never buys"));
            }
            PositionIntent::StopMoved { to, .. } => stop_to = Some(*to),
            _ => {}
        }
    }
    reap(work, lot, transition, CancelReason::ExitWithdrawsBuy)?;
    match sell {
        Some(mut sell) => {
            sell.stop_to = stop_to;
            emit_exit(work, lot, decision, &sell)?;
            hard_stop_invalidates(work, lot, decision.cause)
        }
        None => match stop_to {
            Some(to) => emit_raise(work, lot, decision, to, raise_notes),
            None => Ok(()),
        },
    }
}

/// §4-1 (`SWING_PM_V3`, module doc "Invalidation model"): a sell at the hard
/// stop `H` — ③ on a price at or under the stop, or the protection deadline
/// it armed — while the stop is still the entry's `H` (not raised to a
/// break-even or a trail) invalidates the scenario: the candidate is never
/// entered again ([`CandidateMove::Invalidated`]). Every older pin's stop
/// exit is what it always was.
fn hard_stop_invalidates(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    cause: Cause,
) -> Result<(), ManageError> {
    if !matches!(
        cause,
        Cause::Rule(Rule::ProtectiveStop) | Cause::ProtectionDeadline
    ) || work.package(lot)?.invalidation.is_none()
        || lot.state.stop() != lot.state.initial_stop()
        // A paper account's lot leaves the candidate to the Shadow account's.
        || !moves_candidate(lot)
    {
        return Ok(());
    }
    work.output(ManageOutput::Candidate(CandidateMove::Invalidated {
        candidate: lot.memory.candidate_id.clone(),
        cause: cause.code(),
    }));
    Ok(())
}

/// The `ENTRY_PM_INTENT` link of a decision and its item.
fn pm_link(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    decision: &Decision<'_>,
    numeric: Vec<NumericObservation>,
) -> Result<(TapeLink, StepItem), ManageError> {
    let package = work.package(lot)?;
    let id = decision.id(lot);
    let ordering = work.key(decision.class, decision.source_seq, id.clone())?;
    let item = StepItem::new(
        StepKind::EntryPmIntent,
        id,
        decision.fingerprint(package, lot),
        ordering,
        numeric,
    )
    .map_err(tape_error)?;
    let mut link = TapeLink::new(
        Some(lot.memory.entry.scenario_link.clone()),
        decision.facts.clone(),
        item.clone(),
    );
    if let Some(after) = &lot.memory.last_mutation_link {
        link = link.with_after(after.clone());
    }
    Ok((link, item))
}

/// A stop raise: a PM link with no order under it; `notes` follow its `stop`.
fn emit_raise(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    to: Price,
    notes: Vec<NumericObservation>,
) -> Result<(), ManageError> {
    let mut numeric = vec![observation("stop", to)?];
    numeric.extend(notes);
    let (link, _) = pm_link(work, lot, decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// A sell: the PM and order links, the plan, the reducer registration. The
/// quantity is cut to the durable lot ledger's (module doc, "Durable ledger");
/// every caller has checked there is room, and has escalated when the lot is
/// ahead of the ledger.
fn emit_exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    sell: &Sell,
) -> Result<(), ManageError> {
    let intent_id = decision.id(lot);
    if work.book.intents.contains_key(&intent_id) {
        return Err(ManageError::Internal("an exit decision id repeats"));
    }
    let reservation = sell
        .limit
        .or(lot.state.mark())
        .unwrap_or(lot.state.avg_price());
    if reservation.scale() != decision.account.money_scale {
        return Err(lot.off_grid(format!(
            "its prices are at scale {}, the account's money at {}",
            reservation.scale(),
            decision.account.money_scale
        )));
    }
    let position_revision = decision
        .account
        .position_revisions
        .get(lot.lot_id.as_str())
        .copied()
        .ok_or_else(|| ManageError::PositionRevisionMissing {
            lot_id: lot.lot_id.as_str().to_owned(),
        })?;
    let ledger = decision
        .account
        .ledger_qty
        .get(lot.lot_id.as_str())
        .map_or(0, |ledger| ledger.raw());
    // A provisional capital action's sell asks for no more than the broker holds
    // (LIVE-12); the rest goes when the broker's shares arrive.
    let ceiling = decision
        .account
        .sell_ceilings
        .get(lot.lot_id.as_str())
        .map_or(i64::MAX, |ceiling| ceiling.raw());
    if ledger > 0 && ceiling <= 0 {
        hold_with(
            work,
            lot,
            decision.cause,
            HoldReason::CorporateActionPending,
            Some("the broker has not delivered the shares the capital action expects".into()),
        );
        return Ok(());
    }
    let qty = Qty::new(sell.qty.raw().min(ledger).min(ceiling), sell.qty.scale())?;
    if qty.raw() <= 0 {
        return Err(ManageError::Internal(
            "a sell was planned beyond the durable ledger",
        ));
    }
    let sell = &Sell { qty, ..*sell };

    let mut numeric = vec![observation("qty", sell.qty)?];
    let band = band_of(decision, lot);
    if let Some(limit) = sell.limit {
        numeric.push(observation("limit", limit)?);
        band_unknown(&mut numeric, lot.market(), band)?;
    }
    if let Some(stop) = sell.stop_to {
        numeric.push(observation("stop", stop)?);
    }
    let (pm, pm_item) = pm_link(work, lot, decision, numeric.clone())?;
    let package = work.package(lot)?;
    let order_key = work.key(
        PriorityClass::Execution,
        decision.source_seq,
        intent_id.clone(),
    )?;
    let order_item = StepItem::new(
        StepKind::OrderIntent,
        intent_id.clone(),
        decision.fingerprint(package, lot),
        order_key.clone(),
        numeric,
    )
    .map_err(tape_error)?;
    let order = TapeLink::new(Some(pm.link_id.clone()), Vec::new(), order_item);

    let mut facts = lot.memory.entry.root_facts.clone();
    for fact in &decision.facts {
        if !facts.contains(fact) {
            facts.push(fact.clone());
        }
    }
    let step = DecisionStep::new(
        facts,
        vec![
            lot.memory.entry.candidate_item.clone(),
            lot.memory.entry.scenario_item.clone(),
            pm_item,
        ],
    )
    .map_err(tape_error)?;
    let pin = lot.state.pin().clone();
    let intent = StrategyIntent::new(
        IntentId::new(intent_id.clone()).map_err(plan_error)?,
        StrategyId::new(pin.management_owner_strategy()).map_err(plan_error)?,
        pin,
        Some(lot.lot_id.clone()),
        lot.account.clone(),
        lot.state.instrument_id().clone(),
        Side::Sell,
        sell.qty,
        sell.limit,
        order_key,
    )
    .map_err(plan_error)?
    .with_provenance(ActionProvenance {
        book: lot.memory.book,
        actor: decision.actor,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: decision.account.account_revision,
        expected_position_revision: position_revision,
        purpose: sell.purpose,
        tif: TimeInForce::Day,
        reservation_price: reservation,
        fee_budget: Money::new(0, reservation.scale())?,
        decision: step,
        price_band: band.ok(),
        session: decision.context.session,
    };
    // `commit_tick` pairs every plan with the `ORDER_INTENT` link whose item id
    // is the order's intent id; the pair is this module's to keep.
    if plan.order().map_err(plan_error)?.intent_id() != intent_id {
        return Err(ManageError::Internal(
            "a plan's order is not its ORDER_INTENT link's intent",
        ));
    }

    let ordering = work.key(
        PriorityClass::Execution,
        decision.source_seq,
        format!("register:{intent_id}"),
    )?;
    reduce(
        lot,
        &PositionEvent::ExitOrderSubmitted {
            ordering,
            order_id: OrderId::new(intent_id.clone())?,
            qty: sell.qty,
            purpose: sell.registered,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    lot.memory.exits.insert(
        intent_id.clone(),
        ExitTicket {
            cause: decision.cause,
            purpose: sell.purpose,
            registered: sell.registered,
            qty: sell.qty,
            limit: sell.limit,
            issued: decision.context,
            order: OrderTrack::issued(),
        },
    );
    work.book.intents.insert(intent_id, lot.position_id.clone());
    work.link(&lot.account, pm);
    work.link(&lot.account, order);
    work.output(ManageOutput::Plan {
        position_id: lot.position_id.clone(),
        cause: decision.cause,
        plan: Box::new(plan),
    });
    Ok(())
}

/// The shares the durable lot ledger lets `lot` sell (module doc, "Durable
/// ledger"): escalates `LEDGER_BEHIND` once per episode while the lot holds
/// more, and ends the episode once it does not.
fn ledger_check(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    account: &AccountGates,
    cause: Cause,
) -> i64 {
    let ledger = account
        .ledger_qty
        .get(lot.lot_id.as_str())
        .map_or(0, |ledger| ledger.raw());
    let held = lot.state.qty().raw();
    if held > ledger {
        let detail = format!("the lot holds {held} shares, the durable lot ledger {ledger}");
        escalate(
            work,
            &lot.position_id,
            &mut lot.memory.ledger_behind,
            cause,
            HoldReason::LedgerBehind,
            detail,
        );
    } else {
        lot.memory.ledger_behind = false;
    }
    ledger
}

/// The refusal a running re-issue backoff still holds a protective sell back
/// for (module doc, "Re-issue backoff"). A backoff whose refusal may no longer
/// hold — another trading day, truth restored, a halt lifted — is dropped;
/// restored truth does not end a `STALE_POSITION_REVISION` backoff, which a
/// reconcile does not answer.
fn backoff_holds(lot: &mut ManagedLot, context: &IssueContext, now: i64) -> Option<String> {
    let backoff = lot.memory.backoff.as_ref()?;
    // D-7: a backoff ends when what its refusal was about clears — that axis
    // only (`RefusalAxis`) — and its count with it.
    let changed = context.date != backoff.context.date
        || context.releases(&backoff.context, refusal_axis(&backoff.refusal))
        // IN-0064: the lock the refused sell went out under has cleared.
        || (backoff.context.lock.is_some() && context.lock.is_none());
    if changed {
        lot.memory.backoff = None;
        return None;
    }
    (now < backoff.until_ns).then(|| backoff.refusal.clone())
}

/// Starts or lengthens the re-issue backoff after protective sell `intent_id`
/// was refused at `at_ns`: `REISSUE_BACKOFF_BASE_MS`, doubled per refusal in a
/// row under the same context, never above `REISSUE_BACKOFF_CAP_MS`.
fn back_off(work: &mut Work<'_>, lot: &mut ManagedLot, intent_id: &str, refusal: &str, at_ns: i64) {
    let Some(ticket) = lot.memory.exits.get(intent_id) else {
        return;
    };
    if ticket.purpose != Purpose::ProtectiveExit {
        return;
    }
    let context = ticket.issued;
    let cause = ticket.cause;
    // The lot's own revision moved under a whole protective sell (module doc,
    // "Re-issue backoff"): the engine clock issues it again on the revision
    // the fill brought — at once the first time, after the wait when it
    // repeats.
    let code = refusal_code(refusal);
    let stale = code == DenyReason::StalePositionRevision.code()
        && ticket.registered == Purpose::ProtectiveExit;
    // In a row: under an unchanged context — for stale refusals, on the same
    // trading day whatever broker truth said, since a reconcile does not
    // answer them (what does is the runtime reading the fill, which the
    // first re-issue already waits for).
    let axis = refusal_axis(refusal);
    let refusals = match &lot.memory.backoff {
        Some(previous)
            if (stale && is_stale(&previous.refusal) && previous.context.date == context.date)
                || (!stale
                    && refusal_axis(&previous.refusal) == axis
                    && previous.context.same_for(&context, axis)) =>
        {
            previous.refusals.saturating_add(1)
        }
        _ => 1,
    };
    let until_ns = if stale && refusals == 1 {
        at_ns
    } else {
        at_ns.saturating_add(backoff_wait_ns(refusals))
    };
    // IN-0064: refused under a lock — recorded once per lock.
    let newly_locked = context.lock.filter(|lock| {
        lot.memory
            .backoff
            .as_ref()
            .and_then(|previous| previous.context.lock)
            != Some(*lock)
    });
    lot.memory.backoff = Some(Backoff {
        refusal: refusal.to_owned(),
        refusals,
        until_ns,
        context,
        surfaced: false,
    });
    if let Some(lock) = newly_locked {
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::FailedToExecuteProtection,
            Some(format!(
                "{}: {code} (protective sell {intent_id}) — issued again once it clears",
                lock.code()
            )),
        );
    }
    if axis == RefusalAxis::Breach {
        // D-7 (lead 46): kill, mode approval and buying power never hold a
        // protective sell — a refusal on one is a defect, said once a refusal.
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::ProtectiveSellGateBreach,
            Some(format!(
                "{code}: a protective sell ({intent_id}) was refused by a gate that never holds one"
            )),
        );
    }
    if stale {
        lot.memory.reissue = Some(Reissue {
            refused: intent_id.to_owned(),
            cause,
        });
    }
    if refusals > 1 {
        // Every repeat is escalated once, whatever was held before it —
        // a stale one and, since D-7, any other — and the holds while
        // this backoff runs then record nothing more.
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::ReissueBackoff,
            Some(format!(
                "{code} {refusals} times in a row (last {intent_id}): issued again at \
                     {until_ns} or later"
            )),
        );
        if let Some(backoff) = lot.memory.backoff.as_mut() {
            backoff.surfaced = true;
        }
    }
}

/// Whether a recorded refusal is preflight's `STALE_POSITION_REVISION`.
fn is_stale(refusal: &str) -> bool {
    refusal_code(refusal) == DenyReason::StalePositionRevision.code()
}

/// The code of a refusal as execd recorded it: preflight's and the venue's
/// denials are the deny as JSON (`{"reason": "<CODE>", "detail": …}`,
/// `service/durable/chain.rs`), a broker rejection may be the bare code.
fn refusal_code(refusal: &str) -> String {
    serde_json::from_str::<serde_json::Value>(refusal)
        .ok()
        .and_then(|deny| deny.get("reason")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| refusal.to_owned())
}

/// The wait after the `refusals`-th refusal in a row: the base, doubled per
/// refusal after the first, never above the cap.
fn backoff_wait_ns(refusals: u32) -> i64 {
    let cap = u64::from(REISSUE_BACKOFF_CAP_MS);
    let mut wait = u64::from(REISSUE_BACKOFF_BASE_MS);
    for _ in 1..refusals {
        if wait >= cap {
            break;
        }
        wait = wait.saturating_mul(2);
    }
    i64::try_from(wait.min(cap).saturating_mul(1_000_000)).unwrap_or(i64::MAX)
}

/// The `PM_PROTECTION` fallback of a lot whose deadline has passed: the clock
/// is fed and the reducer's protective exit becomes a plan — unless nothing
/// matches now, the lot's truth is unknown, a sell is still working, a
/// re-issue backoff runs or the durable ledger holds nothing to sell, which
/// keep it waiting with the deadline still pending.
fn fallback(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    now: i64,
) -> Result<(), ManageError> {
    let facts = lot.memory.breach_facts.clone();
    fallback_in(
        work,
        lot,
        account,
        now,
        (Cause::ProtectionDeadline, judge.context(), facts),
    )
}

/// [`fallback`] under `cause`, in `context` (its session, its matching) and naming `facts`: the
/// regular fallback's own, or an extended session's breach that finds the deadline passed
/// ([`ext_step`]).
fn fallback_in(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    account: &AccountGates,
    now: i64,
    (cause, context, facts): (Cause, IssueContext, Vec<EventId>),
) -> Result<(), ManageError> {
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if !context.matching {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    if work.sell_working(lot) {
        cancel_first(work, lot)?;
        hold(work, lot, cause, HoldReason::ExitWorking);
        return Ok(());
    }
    if let Some(refusal) = backoff_holds(lot, &context, now) {
        hold_with(work, lot, cause, HoldReason::ReissueBackoff, Some(refusal));
        return Ok(());
    }
    if ledger_check(work, lot, account, cause) <= 0 {
        return Ok(());
    }
    let ordering = work.key(PriorityClass::Position, 0, format!("clock:{now}"))?;
    let transition = reduce(
        lot,
        &PositionEvent::Clock {
            ordering,
            now_ns: now,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    lot.memory.last_hold = None;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts,
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context,
    };
    absorb(work, lot, &decision, &transition)
}

/// The engine clock for one lot whose deadline has passed.
fn clock_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    if !deadline_passed(lot, now) && lot.memory.reissue.is_some() {
        return reissue_step(work, lot, gates, session, now, calendar);
    }
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    fallback(work, lot, &judge, account, now)
}

/// A whole protective sell refused `STALE_POSITION_REVISION`, issued again
/// (module doc, "Re-issue backoff"): `ExitRequested{PROTECTIVE}` under the
/// refused sell's cause and the protective gates — or the hold that keeps it
/// waiting. A lot already leaving or closed has nothing left to re-issue.
fn reissue_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let Some(reissue) = lot.memory.reissue.clone() else {
        return Ok(());
    };
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
    {
        lot.memory.reissue = None;
        return Ok(());
    }
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let cause = reissue.cause;
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if !judge.matching_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    if work.sell_working(lot) {
        cancel_first(work, lot)?;
        hold(work, lot, cause, HoldReason::ExitWorking);
        return Ok(());
    }
    let context = judge.context();
    if let Some(refusal) = backoff_holds(lot, &context, now) {
        hold_with(work, lot, cause, HoldReason::ReissueBackoff, Some(refusal));
        return Ok(());
    }
    if ledger_check(work, lot, account, cause) <= 0 {
        return Ok(());
    }
    lot.memory.last_hold = None;
    lot.memory.reissue = None;
    let fact = EventId::new(format!("refused:{}", reissue.refused)).map_err(tape_error)?;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: vec![fact],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context,
    };
    let ordering = work.key(
        PriorityClass::Position,
        0,
        format!("reissue:{}", reissue.refused),
    )?;
    let transition = reduce(
        lot,
        &PositionEvent::ExitRequested {
            ordering,
            reason: ExitReason::Protective,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    absorb(work, lot, &decision, &transition)
}

// ── entries ──────────────────────────────────────────────────────────────────

fn open_lot(
    work: &mut Work<'_>,
    opening: &EntryOpening<'_>,
    calendar: &dyn MarketCalendar,
    at: Pit4,
) -> Result<(), ManageError> {
    let plan = opening.plan;
    let draft = opening.draft;
    let [intent] = plan.intents.as_slice() else {
        return Err(ManageError::Entry {
            intent_id: plan
                .intents
                .first()
                .map_or_else(String::new, |intent| intent.intent_id().to_string()),
            reason: "an entry plan carries exactly one intent".to_owned(),
        });
    };
    let intent_id = intent.intent_id().as_str().to_owned();
    let refuse = |reason: &str| ManageError::Entry {
        intent_id: intent_id.clone(),
        reason: reason.to_owned(),
    };
    if intent.side() != Side::Buy || plan.purpose != Purpose::Add {
        return Err(refuse("an entry plan is an ADD BUY"));
    }
    let limit = intent
        .limit()
        .ok_or_else(|| refuse("an entry plan is a LIMIT order"))?;
    let lot_id = intent
        .lot_id()
        .cloned()
        .ok_or_else(|| refuse("an entry plan names its lot"))?;
    let provenance = intent
        .provenance()
        .ok_or_else(|| refuse("an entry plan states its economic book"))?;
    if intent.pin() != &draft.pin {
        return Err(refuse("the plan's pin is not the draft's"));
    }
    if plan.decision != draft.decision {
        return Err(refuse("the plan's decision is not the draft's prefix"));
    }
    let account = intent.account().clone();
    let position_id = format!("{}:{}", account.account_id(), lot_id.as_str());
    if let Some(existing) = work.book.lots.get(&position_id) {
        if existing.memory.entry.intent_id == intent_id {
            return Ok(());
        }
        return Err(ManageError::DuplicatePosition { position_id });
    }
    if work.book.intents.contains_key(&intent_id) {
        return Err(ManageError::DuplicatePosition { position_id });
    }
    if calendar.market() != account.market() {
        return Err(refuse("the calendar is another market's"));
    }
    let hash = draft.pin.package_hash();
    let package = work
        .packages
        .get(hash)
        .ok_or_else(|| ManageError::PackageNotLoaded {
            package_hash: hash.to_owned(),
        })?;
    if matches!(package.grid, Grid::Accumulate) {
        return Err(refuse("ACCUMULATE entries are not managed by this slice"));
    }
    let coordinates = draft.scenario.coordinates();
    let stop = coordinates
        .stop()
        .ok_or_else(|| refuse("a SWING entry carries the scenario's stop"))?;
    let scale = limit.scale();
    for (field, price) in [
        ("stop", Some(stop)),
        ("target", coordinates.target()),
        ("structure_floor", coordinates.structure_floor()),
    ] {
        if price.is_some_and(|price| price.scale() != scale) {
            return Err(ManageError::ScaleMismatch(format!(
                "entry {intent_id}: {field} is not on the limit's grid"
            )));
        }
    }
    // The structural level ③.42 and the ① streak read, frozen with the lot:
    // the scenario's, as the decision knew it — kept only below the price
    // the entry pays (module doc, "Exit forecast").
    let entry_structure_lo = coordinates
        .structure_floor()
        .filter(|floor| floor.raw() < limit.raw());
    let per_share = limit
        .raw()
        .checked_sub(stop.raw())
        .filter(|risk| *risk > 0)
        .ok_or_else(|| refuse("the scenario's stop is not below the limit"))?;
    let qty = intent.qty();
    // A single leg's 1R is its whole order at the limit down to the stop; a
    // starter's is the plan's, of which the starter takes a third
    // (`STRATEGY.md` §5-2) — the rest belongs to its main entry or its legs;
    // a setup ladder's is the plan's too, its entry the first of its equal
    // tranches (`plan/impl/STR-31-setups.md` §4).
    let (budget, ladder) = match opening.starter {
        None => (
            Money::new(
                qty.raw()
                    .checked_mul(per_share)
                    .ok_or(DomainError::NumericOverflow)?,
                scale,
            )?,
            PlannedLadder::empty(),
        ),
        Some(starter) => {
            if starter.budget_1r.scale() != scale {
                return Err(ManageError::ScaleMismatch(format!(
                    "entry {intent_id}: the starter's 1R is not on the limit's grid"
                )));
            }
            let mut rungs = Vec::with_capacity(starter.rungs.len());
            for rung in &starter.rungs {
                if rung.price.scale() != scale {
                    return Err(ManageError::ScaleMismatch(format!(
                        "entry {intent_id}: rung {} is not on the limit's grid",
                        rung.id
                    )));
                }
                rungs.push(LadderRung::new(
                    RungId::new(rung.id.clone())?,
                    rung.kind,
                    rung.price,
                    rung.qty,
                )?);
            }
            let quantities = match starter.origin {
                LadderOrigin::Profile { .. } => LadderQuantities::DeclaredRising,
                LadderOrigin::Starter | LadderOrigin::Setup => LadderQuantities::NonIncreasing,
            };
            (
                starter.budget_1r,
                PlannedLadder::with_quantities(rungs, quantities)?,
            )
        }
    };
    let scenario_link = draft
        .links
        .iter()
        .find(|link| link.item.kind() == StepKind::ScenarioRevision)
        .map(|link| link.link_id.clone())
        .ok_or_else(|| refuse("the draft carries no scenario link"))?;
    let candidate_item = draft
        .decision
        .item(StepKind::CandidateTransition)
        .cloned()
        .ok_or_else(|| refuse("the draft's decision has no candidate item"))?;
    let scenario_item = draft
        .decision
        .item(StepKind::ScenarioRevision)
        .cloned()
        .ok_or_else(|| refuse("the draft's decision has no scenario item"))?;
    let atr = match opening.atr {
        Some(value) => {
            let atr = ceil_to_scale(value, scale)?;
            if atr.raw() <= 0 {
                return Err(refuse("the entry ATR is not positive"));
            }
            Some(atr)
        }
        None => None,
    };
    let now = at.decision_at_ns();
    let opened_at_seq = work.key(PriorityClass::Execution, 0, format!("open:{intent_id}"))?;
    let state = PositionState::open_entry(EntryOpen {
        pin: draft.pin.clone(),
        instrument_id: intent.instrument_id().clone(),
        order_id: OrderId::new(intent_id.clone())?,
        qty,
        limit_price: limit,
        initial_stop: Some(stop),
        initial_risk_1r: budget,
        ladder,
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, qty, limit)?,
        opened_at_seq,
        clock_ns: now,
    })?;
    let memory = ManageMemory {
        market: account.market(),
        book: provenance.book,
        candidate_id: draft.candidate_id.clone(),
        entry: EntryRecord {
            intent_id: intent_id.clone(),
            candidate_item,
            scenario_item,
            scenario_link,
            root_facts: draft.decision.market_fact_ids().to_vec(),
            filled: false,
        },
        buys: BTreeMap::from([(intent_id.clone(), OrderTrack::issued())]),
        exits: BTreeMap::new(),
        stage: LadderStage::InitialRisk,
        high_water: None,
        first_fill_ns: None,
        sessions_seen: 0,
        last_session: None,
        entry_date: trading_date(calendar, now),
        atr_at_entry: atr,
        target_at_entry: coordinates.target(),
        entry_structure_lo,
        below_streak: 0,
        last_bar_end_ns: None,
        last_mutation_link: None,
        breach_facts: Vec::new(),
        last_hold: None,
        protect_commands: BTreeMap::new(),
        deferred: Vec::new(),
        backoff: None,
        ledger_behind: false,
        reconcile_stuck: false,
        contradicted: false,
        closed: false,
        ca_refused: false,
        ca_suspect_since: None,
        ladder: opening.starter.map(|starter| LadderMemory {
            setup: starter.origin.is_setup(),
            profile_leg_ttl_sessions: match starter.origin {
                LadderOrigin::Profile { leg_ttl_sessions } => Some(leg_ttl_sessions),
                LadderOrigin::Starter | LadderOrigin::Setup => None,
            },
            // §4-1: an X-model lot keeps its legs to the scenario's Horizon.
            horizon_ns: package.invalidation.map(|_| coordinates.expiry_at_ns()),
            ..LadderMemory::default()
        }),
        risk_anchor: None,
        focus: Vec::new(),
        x_confirm: None,
        x_not_ready: None,
        x_exit: None,
        ladder_wait_sessions: 0,
        ladder_add_pivot_ns: None,
        reissue: None,
        // A support scenario is no breakout (TRADING-PIPELINE §7-3): no breakout mark.
        breakout: package
            .ladder
            .filter(|_| coordinates.support().is_none())
            .and_then(|spec| spec.playbooks)
            .and_then(|rule| rule.pair_of_scope(draft.candidate_id.structural_scope()))
            .and_then(|(setup, timing)| stock_strategy::playbook::of_pair(setup, timing))
            .filter(|playbook| *playbook == stock_strategy::playbook::Playbook::Brk)
            .map(|_| BreakoutMark {
                pivot: coordinates.entry(),
                bar: None,
            }),
        zone: None,
        // WP8: an entry whose limit chases above `E` is a marketable one.
        trigger_entries: if limit.scale() == coordinates.entry().scale()
            && limit.raw() > coordinates.entry().raw()
        {
            BTreeMap::from([(intent_id.clone(), now)])
        } else {
            BTreeMap::new()
        },
        invalid: package
            .ladder
            .and_then(|spec| spec.playbooks)
            .map(|_| InvalidMemory {
                level: coordinates.entry(),
                entry_bar_low: None,
                gap_mid: None,
                held: Vec::new(),
            }),
        support_playbook: stock_strategy::playbook::support_of(coordinates)
            .map(|(playbook, _)| playbook.code().to_owned()),
        mom_day_low: None,
        unjudged: BTreeMap::new(),
    };
    work.book.intents.insert(intent_id, position_id.clone());
    work.put(ManagedLot {
        position_id,
        account,
        lot_id,
        state,
        memory,
        applied_cursor: 0,
    });
    Ok(())
}

// ── execution ────────────────────────────────────────────────────────────────

fn apply_fact(work: &mut Work<'_>, fact: &ExecutionFact) -> Result<(), ManageError> {
    let Some(position_id) = work.book.intents.get(&fact.intent_id).cloned() else {
        if !work.batch.unowned.contains(&fact.intent_id) {
            work.batch.unowned.push(fact.intent_id.clone());
        }
        return Ok(());
    };
    let mut lot = work.take(&position_id)?;
    let result = fact_step(work, &mut lot, fact);
    work.put(lot);
    result
}

fn fact_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    if fact.causal_seq <= lot.applied_cursor {
        return Ok(());
    }
    let mismatch = |reason: String| ManageError::Execution {
        causal_seq: fact.causal_seq,
        reason,
    };
    if fact.account_id != lot.account.account_id()
        || &fact.instrument_id != lot.state.instrument_id()
    {
        return Err(mismatch(format!(
            "{} {} is not position {}",
            fact.account_id, fact.instrument_id, lot.position_id
        )));
    }
    let buy = lot.memory.buys.contains_key(&fact.intent_id);
    let side = if buy { Side::Buy } else { Side::Sell };
    if fact.side != side {
        return Err(mismatch(format!(
            "intent {} is a {side} of the lot, the fact says {}",
            fact.intent_id, fact.side
        )));
    }
    // Everything below is about the lot's books, not the caller's input: a
    // fact they cannot take freezes this lot and no other (module doc,
    // "Contradictions").
    let restated = restated_fill(lot, fact);
    let track = track_mut(lot, &fact.intent_id).ok_or(ManageError::Internal(
        "an indexed intent has no order in its lot",
    ))?;
    track.state = Some(fact.state);
    if fact.order_id.is_some() {
        track.broker_order_id = fact.order_id.clone();
    }
    match &fact.event {
        OrderEvent::CancelRequested => track.cancel_sent = true,
        // The venue answered the attempt: a cancel still wanted is asked again
        // at the end of the call (the host numbers it as the next attempt).
        OrderEvent::CancelRejected => track.cancel_sent = false,
        OrderEvent::ReconcileResolved {
            counted_fill_ids: Some(counted),
            ..
        } => track.reconciled_fills = counted.iter().cloned().collect(),
        _ => {}
    }
    lot.applied_cursor = fact.causal_seq;
    // §4-1 재무장 tells a `DAY` expiry from a cancel by when the leg ended.
    if fact.state == OrderState::Cancelled
        && let Some(ladder) = lot.memory.ladder.as_mut()
        && ladder.leg_sent_on.contains_key(&fact.intent_id)
    {
        ladder
            .leg_ended_at
            .entry(fact.intent_id.clone())
            .or_insert(fact.occurred_at_ns);
    }
    if lot.state.phase().is_terminal() {
        return closed_fact(work, lot, fact, restated);
    }
    isolated(work, lot, fact)
}

/// One fact for a lot that has closed. Its record moving, a restatement of a
/// fill the lot counted, and a reconciliation that states the lot's own record
/// are nothing new — the last lifts a freeze; shares moving, or a
/// reconciliation that disagrees, contradict the closed books.
fn closed_fact(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    restated: bool,
) -> Result<(), ManageError> {
    if !matches!(fact.event, OrderEvent::ReconcileResolved { .. }) {
        if moves(&fact.event) && !restated {
            contradiction(work, lot, fact, "the lot closed before it");
        }
        return Ok(());
    }
    let record = order_record(lot, &fact.intent_id)?;
    let stated = (fact.cumulative_filled, fact.remaining, fact.cancelled);
    if record == Some(stated) {
        if lot.memory.contradicted {
            lot.memory.contradicted = false;
            replay_deferred(work, lot)?;
        }
        return Ok(());
    }
    let why = format!(
        "the closed lot's record is not the broker's {} filled, {} cancelled",
        fact.cumulative_filled.raw(),
        fact.cancelled.raw()
    );
    contradiction(work, lot, fact, &why);
    Ok(())
}

/// What one lot's step may change, as it was before the step: the lot, the
/// call's outputs, links and sequence, and — before a decision — the
/// account's other lots of the instrument, whose resting take-profits a
/// protective decision asks to cancel ([`cancel_first`]).
struct Checkpoint {
    lot: ManagedLot,
    siblings: Vec<ManagedLot>,
    outputs: usize,
    links: usize,
    cursor: u64,
}

impl Checkpoint {
    /// Before a fact, which touches its own lot only.
    fn fact(work: &Work<'_>, lot: &ManagedLot) -> Checkpoint {
        Checkpoint {
            lot: lot.clone(),
            siblings: Vec::new(),
            outputs: work.batch.outputs.len(),
            links: work.batch.links.len(),
            cursor: work.cursor,
        }
    }

    /// Before a decision.
    fn decision(work: &Work<'_>, lot: &ManagedLot) -> Checkpoint {
        Checkpoint {
            siblings: work
                .book
                .lots
                .values()
                .filter(|other| {
                    other.position_id != lot.position_id
                        && other.account == lot.account
                        && other.instrument() == lot.instrument()
                })
                .cloned()
                .collect(),
            ..Checkpoint::fact(work, lot)
        }
    }

    /// Puts it all back.
    fn restore(self, work: &mut Work<'_>, lot: &mut ManagedLot) {
        *lot = self.lot;
        for sibling in self.siblings {
            work.put(sibling);
        }
        work.batch.outputs.truncate(self.outputs);
        work.batch.links.truncate(self.links);
        work.batch.link_accounts.truncate(self.links);
        work.cursor = self.cursor;
        // An order the failed step indexed that the restored lot does not
        // know would make every later fact of it a defect.
        let position_id = lot.position_id.clone();
        let known = &lot.memory;
        work.book.intents.retain(|intent, owner| {
            *owner != position_id
                || known.buys.contains_key(intent)
                || known.exits.contains_key(intent)
        });
    }
}

/// The reducer's part of one fact, with its failure kept to this lot: when
/// the books cannot take it, the lot's state, the call's outputs, links and
/// sequence are as they were before the fact, and the lot is frozen on a
/// `LOT_CONTRADICTION`. Only an exhausted sequence — the caller's, shared by
/// every lot — refuses the call.
fn isolated(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    let checkpoint = Checkpoint::fact(work, lot);
    match feed(work, lot, fact) {
        Err(error) if !matches!(error, ManageError::SeqExhausted) => {
            checkpoint.restore(work, lot);
            contradiction(work, lot, fact, &error.to_string());
            Ok(())
        }
        result => result,
    }
}

/// One lot's part of a decision call, with its failure kept to this lot
/// (module doc, "Contradictions"): when the lot's books refuse the decision,
/// the lot, the lots it touched and the call's outputs, links and sequence
/// are as they were before it ([`Checkpoint::decision`]), and the lot is
/// frozen on a `LOT_CONTRADICTION` under `cause`, once per episode, with
/// `what` and the refusal as detail. A refusal that is the caller's
/// ([`ManageError::is_callers`]) refuses the call.
fn contained(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    cause: Cause,
    what: &str,
    step: impl FnOnce(&mut Work<'_>, &mut ManagedLot) -> Result<(), ManageError>,
) -> Result<(), ManageError> {
    let checkpoint = Checkpoint::decision(work, lot);
    work.held.remove(&lot.position_id);
    match step(work, lot) {
        Ok(()) => {
            if !work.held.contains(&lot.position_id) {
                end_episode(lot, cause);
            }
            Ok(())
        }
        Err(error) if !error.is_callers() => {
            checkpoint.restore(work, lot);
            escalate(
                work,
                &lot.position_id,
                &mut lot.memory.contradicted,
                cause,
                HoldReason::LotContradiction,
                format!("{what}: {error}"),
            );
            Ok(())
        }
        result => result,
    }
}

/// A `step` decision evaluated the lot and held nothing: an open hold of a
/// cause that step decides has ended, so the same hold coming back is a new
/// episode, recorded again (`manage_hold_record`, one row per contiguous
/// episode). A hold another step decides stays open.
fn end_episode(lot: &mut ManagedLot, step: Cause) {
    let decides = |cause: Cause| match step {
        Cause::Lattice | Cause::ProtectionDeadline => matches!(
            cause,
            Cause::Rule(_) | Cause::Lattice | Cause::ProtectionDeadline
        ),
        _ => cause == step,
    };
    if lot.memory.last_hold.is_some_and(|mark| decides(mark.cause)) {
        lot.memory.last_hold = None;
    }
}

/// Freezes the lot on a fact its books cannot take (module doc,
/// "Contradictions"): recorded once per episode, with the fact and why.
fn contradiction(work: &mut Work<'_>, lot: &mut ManagedLot, fact: &ExecutionFact, why: &str) {
    let detail = format!(
        "{} of {} ({}): {why}",
        event_name(&fact.event),
        fact.intent_id,
        fact.event_id
    );
    escalate(
        work,
        &lot.position_id,
        &mut lot.memory.contradicted,
        Cause::Execution,
        HoldReason::LotContradiction,
        detail,
    );
}

/// An execution event's contract name, for evidence.
const fn event_name(event: &OrderEvent) -> &'static str {
    match event {
        OrderEvent::PreflightPassed => "PREFLIGHT_PASSED",
        OrderEvent::PreflightDenied { .. } => "PREFLIGHT_DENIED",
        OrderEvent::Submitted { .. } => "SUBMITTED",
        OrderEvent::Ack => "ACK",
        OrderEvent::Fill { .. } => "FILL",
        OrderEvent::CancelRequested => "CANCEL_REQUESTED",
        OrderEvent::CancelAck { .. } => "CANCEL_ACK",
        OrderEvent::CancelRejected => "CANCEL_REJECTED",
        OrderEvent::Rejected { .. } => "REJECTED",
        OrderEvent::Unknown { .. } => "UNKNOWN",
        OrderEvent::ReconcileResolved { .. } => "RECONCILE_RESOLVED",
    }
}

/// The reducer's own record of one of the lot's orders: cumulative filled,
/// shares still working, cumulative cancelled. `None` for an order the lot's
/// books do not hold.
fn order_record(lot: &ManagedLot, intent_id: &str) -> Result<Option<(Qty, Qty, Qty)>, ManageError> {
    let order_id = OrderId::new(intent_id.to_owned())?;
    if let Some(entry) = lot.state.entry()
        && entry.order_id() == &order_id
    {
        let order = entry.order();
        return Ok(Some((
            order.cumulative_filled(),
            order.remaining_qty(),
            order.cancelled_qty(),
        )));
    }
    if let Some((_, rung)) = lot.state.ladder().by_order(&order_id)
        && let Some(order) = rung.order()
    {
        return Ok(Some((
            order.cumulative_filled(),
            order.remaining_qty(),
            order.cancelled_qty(),
        )));
    }
    match lot.state.exit_orders().get(&order_id) {
        Some(exit) => Ok(Some((
            exit.filled(),
            Qty::new(exit.outstanding_raw(), exit.qty().scale())?,
            exit.cancelled(),
        ))),
        None => Ok(None),
    }
}

/// Whether an event moves shares or claims; the others only move the order's
/// own record.
const fn moves(event: &OrderEvent) -> bool {
    !matches!(
        event,
        OrderEvent::PreflightPassed
            | OrderEvent::Submitted { .. }
            | OrderEvent::Ack
            | OrderEvent::CancelRequested
            | OrderEvent::CancelRejected
    )
}

/// A named fill the order's latest reconciliation already counted: execd
/// replays every observed fill right after a `ReconcileResolved`
/// (`service/durable/chain.rs`), and those shares are in the lot already.
fn restated_fill(lot: &ManagedLot, fact: &ExecutionFact) -> bool {
    let OrderEvent::Fill { fill_id, .. } = &fact.event else {
        return false;
    };
    let track = lot.memory.buys.get(&fact.intent_id).or_else(|| {
        lot.memory
            .exits
            .get(&fact.intent_id)
            .map(|ticket| &ticket.order)
    });
    track.is_some_and(|track| track.reconciled_fills.contains(fill_id))
}

/// The reducer's part of one fact — now, or, while the lot's broker truth is
/// unknown or its books contradicted, once a reconciliation has resolved it
/// (module doc, "Unknown broker truth", "Contradictions"): the reducer refuses
/// fills, cancellations and refusals of a lot in `UNKNOWN_RECOVERY`, and a
/// frozen lot's books take nothing but truth.
fn feed(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    if (lot.state.phase() == PositionPhase::UnknownRecovery || lot.memory.contradicted)
        && !matches!(fact.event, OrderEvent::ReconcileResolved { .. })
    {
        lot.memory.deferred.push(fact.clone());
        return Ok(());
    }
    let buy = lot.memory.buys.contains_key(&fact.intent_id);
    let pyramided_before = pyramided(&lot.state);
    translate(work, lot, fact, buy)?;
    note_risk_anchor(lot, pyramided_before);
    settle(work, lot, fact)
}

/// Applies, in arrival order, the facts held back while the lot's broker truth
/// was unknown. One that finds the lot unknown or frozen again is held back
/// again; one that moves shares of a lot that has closed meanwhile, or that
/// the books cannot take, freezes the lot and keeps the rest held back.
fn replay_deferred(work: &mut Work<'_>, lot: &mut ManagedLot) -> Result<(), ManageError> {
    for fact in std::mem::take(&mut lot.memory.deferred) {
        if lot.state.phase().is_terminal() && !lot.memory.contradicted {
            if moves(&fact.event) && !restated_fill(lot, &fact) {
                contradiction(
                    work,
                    lot,
                    &fact,
                    "held back while the lot's truth was unknown, it came after the lot closed",
                );
            }
            continue;
        }
        isolated(work, lot, &fact)?;
    }
    Ok(())
}

/// The status of the lot's buy order `order_id` (the entry's or a rung's).
fn buy_status(lot: &ManagedLot, order_id: &OrderId) -> Option<(RungStatus, Qty)> {
    if let Some(entry) = lot.state.entry()
        && entry.order_id() == order_id
    {
        return Some((entry.status(), entry.order().remaining_qty()));
    }
    lot.state
        .ladder()
        .by_order(order_id)
        .and_then(|(_, rung)| Some((rung.status(), rung.order()?.remaining_qty())))
}

/// Puts a working buy order in `CANCEL_PENDING` in the reducer's book — the
/// first half of the pair an acknowledgement answers. Its cancel intent is not
/// forwarded: execd already holds the cancel, or the order is already over.
fn cancel_pending(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    order_id: &OrderId,
) -> Result<(), ManageError> {
    if buy_status(lot, order_id).is_some_and(|(status, _)| status == RungStatus::Working) {
        let ordering = work.key(
            PriorityClass::Execution,
            fact.causal_seq,
            format!("exec:{}:cancel-requested", fact.event_id),
        )?;
        reduce(
            lot,
            &PositionEvent::CancelRequested {
                ordering,
                order_id: order_id.clone(),
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    Ok(())
}

/// One execution fact as reducer events (module doc, "Order keys").
fn translate(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    buy: bool,
) -> Result<(), ManageError> {
    let order_id = OrderId::new(fact.intent_id.clone())?;
    let source = fact.causal_seq;
    let stable = |tag: &str| format!("exec:{}:{tag}", fact.event_id);
    match &fact.event {
        OrderEvent::PreflightPassed | OrderEvent::Submitted { .. } | OrderEvent::Ack => Ok(()),
        OrderEvent::CancelRequested => {
            if buy {
                cancel_pending(work, lot, fact, &order_id)?;
            }
            Ok(())
        }
        OrderEvent::Fill {
            fill_id,
            qty,
            price,
            ..
        } => apply_fill(work, lot, fact, &order_id, fill_id, *qty, *price),
        OrderEvent::CancelAck { cancelled_qty } => {
            if buy {
                cancel_pending(work, lot, fact, &order_id)?;
                let ordering = work.key(PriorityClass::Execution, source, stable("cancel-ack"))?;
                reduce(
                    lot,
                    &PositionEvent::CancelAck {
                        ordering,
                        order_id,
                        released_qty: *cancelled_qty,
                    },
                    Quality::Healthy,
                    &HoldPolicy,
                )?;
            } else {
                exit_cancelled(work, lot, fact, order_id)?;
            }
            Ok(())
        }
        OrderEvent::CancelRejected => {
            if buy {
                let ordering =
                    work.key(PriorityClass::Execution, source, stable("cancel-rejected"))?;
                let transition = reduce(
                    lot,
                    &PositionEvent::CancelRejected { ordering, order_id },
                    Quality::Healthy,
                    &HoldPolicy,
                )?;
                // Under a kill the reducer asks again: the next attempt.
                reap(work, lot, &transition, CancelReason::KillRestingBuy)?;
            }
            Ok(())
        }
        OrderEvent::Rejected { .. } | OrderEvent::PreflightDenied { .. } => {
            if buy {
                let remaining = buy_status(lot, &order_id)
                    .filter(|(status, _)| status.is_open())
                    .map(|(_, remaining)| remaining);
                if let Some(remaining) = remaining.filter(|remaining| remaining.raw() > 0) {
                    cancel_pending(work, lot, fact, &order_id)?;
                    let ordering = work.key(PriorityClass::Execution, source, stable("refused"))?;
                    reduce(
                        lot,
                        &PositionEvent::CancelAck {
                            ordering,
                            order_id,
                            released_qty: remaining,
                        },
                        Quality::Healthy,
                        &HoldPolicy,
                    )?;
                }
            } else {
                exit_cancelled(work, lot, fact, order_id)?;
            }
            Ok(())
        }
        OrderEvent::Unknown { .. } => {
            let ordering = work.key(PriorityClass::Execution, source, stable("unknown"))?;
            reduce(
                lot,
                &PositionEvent::LostAck {
                    ordering,
                    order_id: Some(order_id),
                },
                Quality::Healthy,
                &HoldPolicy,
            )?;
            Ok(())
        }
        OrderEvent::ReconcileResolved {
            avg_fill_price,
            counted_fill_ids,
            ..
        } => {
            // The answer states this order's truth later than any of its facts
            // held back meanwhile: those are superseded, not replayed.
            lot.memory
                .deferred
                .retain(|held| held.intent_id != fact.intent_id);
            let answer = Answer {
                order: &fact.intent_id,
                cumulative: fact.cumulative_filled,
                remaining: fact.remaining,
                cancelled: fact.cancelled,
                average: *avg_fill_price,
                counted: counted_fill_ids.clone(),
            };
            reconcile(work, lot, fact, &answer, "reconciled")
        }
    }
}

/// Applies one reconciliation answer: the lot's broker truth, what the
/// reducer's records then say it traded, and — once the lot has left
/// `UNKNOWN_RECOVERY` — the facts held back meanwhile. An answer its books
/// cannot state — on any lot, frozen or open — and one the reducer refuses
/// into recovery are escalated once per episode; only the second keeps the
/// held facts back.
fn reconcile(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    answer: &Answer<'_>,
    tag: &str,
) -> Result<(), ManageError> {
    // An answer that cannot be priced leaves the lot as it is: an unknown cost
    // is not a known one (`IMP-CODE-RULES` §10).
    let stated = reconciled_truth(lot, answer)?;
    let applied = stated.is_some();
    if let Some(truth) = stated {
        let ordering = work.key(
            PriorityClass::Execution,
            fact.causal_seq,
            format!("exec:{}:{tag}", fact.event_id),
        )?;
        reduce(
            lot,
            &PositionEvent::Reconciled {
                ordering,
                broker_truth: truth,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
        note_fills(lot, fact)?;
    }
    // An answer the books cannot state is escalated whether or not the lot is
    // frozen: an SB-50 lot whose buy is unknown stays open (its sells still
    // go) with the buy unknown and the claim untouched, and an open lot
    // without one diverges from the broker all the same — a person hears of
    // it either way (lead 46 review of eb88bf1ff).
    let frozen = lot.state.phase() == PositionPhase::UnknownRecovery;
    if frozen || !applied {
        let detail = if applied {
            format!(
                "the reconciliation of {} left the lot unresolved",
                answer.order
            )
        } else {
            format!(
                "the reconciliation of {} ({} filled, {} cancelled) cannot be stated in this lot's books",
                answer.order,
                answer.cumulative.raw(),
                answer.cancelled.raw()
            )
        };
        escalate(
            work,
            &lot.position_id,
            &mut lot.memory.reconcile_stuck,
            Cause::Reconcile,
            HoldReason::ReconcileUnrepresentable,
            detail,
        );
        if frozen {
            return Ok(());
        }
    } else {
        lot.memory.reconcile_stuck = false;
    }
    // Truth the books took lifts a freeze; an answer they could not state
    // does not.
    if applied {
        lot.memory.contradicted = false;
    }
    replay_deferred(work, lot)
}

/// Restates the order's latest reconciliation from the lot's own record of it
/// after the reducer held the name of shares that answer counted without one:
/// listed in an attributed truth, the held fill is promoted without moving a
/// share, and the lot leaves `UNKNOWN_RECOVERY`.
fn restate_reconcile(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    let order_id = OrderId::new(fact.intent_id.clone())?;
    let (cumulative, remaining, cancelled) = order_record(lot, &fact.intent_id)?.ok_or(
        ManageError::Internal("a restated fill names no order of the lot"),
    )?;
    let reconciled = lot
        .memory
        .buys
        .get(&fact.intent_id)
        .or_else(|| {
            lot.memory
                .exits
                .get(&fact.intent_id)
                .map(|ticket| &ticket.order)
        })
        .map(|track| track.reconciled_fills.clone())
        .unwrap_or_default();
    let of_order = |facts: Option<&stock_position::FillFacts>| {
        facts.is_some_and(|facts| facts.order_id() == Some(&order_id))
    };
    let mut counted: Vec<FillId> = lot
        .state
        .fills()
        .ids()
        .filter(|id| of_order(lot.state.fills().get(id)))
        .cloned()
        .collect();
    counted.extend(
        lot.state
            .pending_fills()
            .ids()
            .filter(|id| reconciled.contains(*id) && of_order(lot.state.pending_fills().get(id)))
            .cloned(),
    );
    let answer = Answer {
        order: &fact.intent_id,
        cumulative,
        remaining,
        cancelled,
        average: None,
        counted: Some(counted),
    };
    reconcile(work, lot, fact, &answer, "restated")
}

/// What the reducer's own order records now say the lot has traded, whether a
/// fill event or a reconciliation said it: the entry's first bought share
/// starts the bar high-water window, and a take-profit that sold shares moves
/// the lot up the ladder — once, whichever way its fills arrived.
fn note_fills(lot: &mut ManagedLot, fact: &ExecutionFact) -> Result<(), ManageError> {
    let bought = lot
        .state
        .entry()
        .is_some_and(|entry| entry.order().cumulative_filled().raw() > 0);
    if bought && lot.memory.first_fill_ns.is_none() {
        lot.memory.first_fill_ns = Some(fact.occurred_at_ns);
    }
    let order_id = OrderId::new(fact.intent_id.clone())?;
    let sold = lot
        .state
        .exit_orders()
        .get(&order_id)
        .is_some_and(|exit| exit.filled().raw() > 0);
    if sold {
        let cause = lot
            .memory
            .exits
            .get(&fact.intent_id)
            .map(|ticket| ticket.cause);
        lot.memory.stage = match (cause, lot.memory.stage) {
            (Some(Cause::Rule(Rule::TakeProfit1)), LadderStage::InitialRisk) => {
                LadderStage::Tp1Locked
            }
            (Some(Cause::Rule(Rule::TakeProfit2)), LadderStage::Tp1Locked) => LadderStage::Runner,
            (_, stage) => stage,
        };
    }
    Ok(())
}

/// A sell the broker, or preflight before it, will not work any further: the
/// order's cumulative cancelled quantity returns to the lot.
fn exit_cancelled(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    order_id: OrderId,
) -> Result<(), ManageError> {
    if fact.cancelled.raw() == 0 {
        return Ok(());
    }
    let ordering = work.key(
        PriorityClass::Execution,
        fact.causal_seq,
        format!("exec:{}:exit-cancelled", fact.event_id),
    )?;
    reduce(
        lot,
        &PositionEvent::ExitOrderCancelled {
            ordering,
            order_id,
            cancelled_qty: fact.cancelled,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    // Shares this sell was to sell are unsold: a human command it answered is
    // unanswered again, and is acted on when the runner presents it next.
    lot.memory
        .protect_commands
        .retain(|_, answered_by| *answered_by != fact.intent_id);
    if let OrderEvent::PreflightDenied { reason } | OrderEvent::Rejected { reason } = &fact.event {
        back_off(work, lot, &fact.intent_id, reason, fact.occurred_at_ns);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn apply_fill(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    order_id: &OrderId,
    fill_id: &FillId,
    qty: Qty,
    price: Price,
) -> Result<(), ManageError> {
    let restated = restated_fill(lot, fact);
    if restated && lot.state.fills().get(fill_id).is_some() {
        // execd's replay of a fill the reconciliation counted and this lot
        // applied already: nothing new, and its restatement may state another
        // remainder, which the reducer would read as a contradiction.
        return Ok(());
    }
    let ordering = work.key(
        PriorityClass::Execution,
        fact.causal_seq,
        format!("fill:{fill_id}"),
    )?;
    let event = if fact.remaining.raw() > 0 {
        PositionEvent::PartialFill {
            ordering,
            fill_id: fill_id.clone(),
            order_id: order_id.clone(),
            side: fact.side,
            filled_qty: qty,
            remaining_qty: fact.remaining,
            price,
        }
    } else {
        PositionEvent::Fill {
            ordering,
            fill_id: fill_id.clone(),
            order_id: order_id.clone(),
            side: fact.side,
            qty,
            price,
        }
    };
    let transition = match reduce(lot, &event, Quality::Healthy, &HoldPolicy) {
        Ok(transition) => transition,
        // The same fill stated again moves nothing: the reducer's replay answer.
        Err(ManageError::Position(PositionError::DuplicateFill(_))) => return Ok(()),
        Err(error) => return Err(error),
    };
    reap(work, lot, &transition, CancelReason::ExitWithdrawsBuy)?;
    if !matches!(
        transition.reason,
        ReasonCode::FillApplied | ReasonCode::PartialFillApplied
    ) {
        if restated && lot.state.phase() == PositionPhase::UnknownRecovery {
            // The reducer held the name of shares the reconciliation counted
            // without one; the same answer, restated, lets it promote it.
            return restate_reconcile(work, lot, fact);
        }
        // Held for attribution: nothing moved, so nothing mutated.
        return Ok(());
    }
    // A fill of this lot: the venue works its orders again, so whatever a
    // re-issue backoff was waiting out is over.
    lot.memory.backoff = None;
    note_fills(lot, fact)?;
    fill_links(work, lot, fact, fill_id, qty, price)
}

/// `FILL` → `POSITION_MUTATION` for one applied fill.
fn fill_links(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    fill_id: &FillId,
    qty: Qty,
    price: Price,
) -> Result<(), ManageError> {
    let package = work.package(lot)?;
    let fingerprint = stock_domain::fingerprint::compute(
        &package.abi,
        &framed_digest(
            EXECUTION_RULE,
            &[
                lot.position_id.as_str(),
                fact.event_id.as_str(),
                fill_id.as_str(),
            ],
        ),
    );
    let fill_key = work.key(PriorityClass::Execution, fact.causal_seq, fill_id.as_str())?;
    let fill_item = StepItem::new(
        StepKind::Fill,
        fill_id.as_str(),
        fingerprint.clone(),
        fill_key,
        vec![observation("qty", qty)?, observation("price", price)?],
    )
    .map_err(tape_error)?;
    let fill = TapeLink::new(
        Some(TapeLink::link_id_for(
            StepKind::OrderIntent,
            &fact.intent_id,
        )),
        vec![EventId::new(fact.event_id.clone()).map_err(tape_error)?],
        fill_item,
    );
    let mutation_id = format!("{}@{}", lot.position_id, fill_id);
    let mutation_key = work.key(
        PriorityClass::Position,
        fact.causal_seq,
        mutation_id.clone(),
    )?;
    let mut numbers = vec![observation("qty_after", lot.state.qty())?];
    // A ⑥.5 add's fill raises the stop to hold the frozen 1R: the stop it
    // left is on the tape beside the add's `projected_stop_full_fill`.
    let pyramid_fill = OrderId::new(fact.intent_id.clone()).is_ok_and(|order| {
        lot.state
            .ladder()
            .by_order(&order)
            .is_some_and(|(_, rung)| rung.kind() == RungKind::Pyramid)
    });
    if pyramid_fill && let Some(stop) = lot.state.stop() {
        numbers.push(observation("stop_after", stop)?);
    }
    let mutation_item = StepItem::new(
        StepKind::PositionMutation,
        mutation_id,
        fingerprint,
        mutation_key,
        numbers,
    )
    .map_err(tape_error)?;
    let mutation = TapeLink::new(Some(fill.link_id.clone()), Vec::new(), mutation_item);
    lot.memory.last_mutation_link = Some(mutation.link_id.clone());
    work.link(&lot.account, fill);
    work.link(&lot.account, mutation);
    Ok(())
}

/// The candidate and lifecycle consequences of a fact: the entry's first fill,
/// the lot's close and its outcome link.
fn settle(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    let bought = lot
        .state
        .entry()
        .is_some_and(|entry| entry.order().cumulative_filled().raw() > 0);
    // A setup ladder's lot is not a starter's: its entry is the candidate's
    // own, which moves the candidate as a single leg's does
    // (`plan/impl/STR-31-setups.md` §4: an unfilled T4 entry goes back to
    // WATCH and fires again the next session).
    let starter = lot.memory.is_starter();
    let moves = moves_candidate(lot);
    if bought && !lot.memory.entry.filled {
        lot.memory.entry.filled = true;
        // A starter is bought while its candidate still waits for the
        // trigger (`WATCH`): the candidate is the main entry's to move.
        if !starter && moves {
            work.output(ManageOutput::Candidate(CandidateMove::Active {
                candidate: lot.memory.candidate_id.clone(),
            }));
        }
    }
    if starter {
        settle_main(work, lot);
    }
    if lot.state.phase() != PositionPhase::Closed || lot.memory.closed {
        return Ok(());
    }
    lot.memory.closed = true;
    if !lot.memory.entry.filled && !starter && moves {
        work.output(ManageOutput::Candidate(CandidateMove::Released {
            candidate: lot.memory.candidate_id.clone(),
            reason: ENTRY_UNFILLED,
        }));
    }
    // Review C X2: an entry the venue refused ends the candidate's tries for
    // the session — the runner fires it again the next one.
    let refused = lot
        .memory
        .buys
        .get(&lot.memory.entry.intent_id)
        .is_some_and(|track| track.state == Some(OrderState::Rejected));
    if !lot.memory.entry.filled && refused && moves {
        work.output(ManageOutput::Candidate(CandidateMove::EntryRefused {
            candidate: lot.memory.candidate_id.clone(),
        }));
    }
    // A lot that bought and has closed ends its candidate (review C X1); one
    // that never bought released it above (or, a starter's, left it waiting).
    let bought_any = lot.memory.entry.filled
        || lot
            .memory
            .ladder
            .as_ref()
            .is_some_and(|ladder| ladder.main_filled);
    if bought_any && moves {
        work.output(ManageOutput::Candidate(CandidateMove::LotClosed {
            candidate: lot.memory.candidate_id.clone(),
            position_id: lot.position_id.clone(),
        }));
    }
    if let Some(parent) = lot.memory.last_mutation_link.clone() {
        let package = work.package(lot)?;
        let fingerprint = stock_domain::fingerprint::compute(
            &package.abi,
            &framed_digest(
                EXECUTION_RULE,
                &[lot.position_id.as_str(), fact.event_id.as_str(), "outcome"],
            ),
        );
        let ordering = work.key(
            PriorityClass::Position,
            fact.causal_seq,
            lot.position_id.clone(),
        )?;
        let item = StepItem::new(
            StepKind::Outcome,
            lot.position_id.clone(),
            fingerprint,
            ordering,
            Vec::new(),
        )
        .map_err(tape_error)?;
        work.link(&lot.account, TapeLink::new(Some(parent), Vec::new(), item));
    }
    work.output(ManageOutput::Closed {
        position_id: lot.position_id.clone(),
    });
    Ok(())
}

/// The candidate moves of a starter lot's main entry: its first fill is the
/// candidate's `ORDER_PENDING → ACTIVE`, its end with nothing filled the
/// candidate's `ORDER_PENDING → WATCH` — once each.
fn settle_main(work: &mut Work<'_>, lot: &mut ManagedLot) {
    let Some(memory) = lot.memory.ladder.as_ref() else {
        return;
    };
    if memory.main_settled || memory.main_intent.is_none() {
        return;
    }
    let Some(main) = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .find(|rung| rung.kind() == RungKind::Main)
    else {
        return;
    };
    let filled = main
        .order()
        .is_some_and(|order| order.cumulative_filled().raw() > 0);
    let ended = main.status().is_terminal();
    let candidate = lot.memory.candidate_id.clone();
    let moves = moves_candidate(lot);
    let Some(memory) = lot.memory.ladder.as_mut() else {
        return;
    };
    if filled && !memory.main_filled {
        memory.main_filled = true;
        memory.main_settled = true;
        if moves {
            work.output(ManageOutput::Candidate(CandidateMove::Active { candidate }));
        }
    } else if ended && !filled {
        memory.main_settled = true;
        if moves {
            work.output(ManageOutput::Candidate(CandidateMove::Released {
                candidate,
                reason: MAIN_UNFILLED,
            }));
        }
    }
}

/// Whether `lot`'s fills and ends move its candidate: a Shadow account's lot.
/// A lot whose id carries its account's suffix (`plan::is_suffixed_lot`, a
/// paper account's) never does — its fill, its rejection or its unfilled end
/// leave the candidate as the Shadow account's orders left it (`plan/LIVE.md`
/// LIVE-13 U4).
fn moves_candidate(lot: &ManagedLot) -> bool {
    !is_suffixed_lot(lot.lot_id.as_str(), lot.account.account_id())
}

/// One order's broker figures, as a reconciliation states them.
struct Answer<'a> {
    /// The answered order's intent id.
    order: &'a str,
    cumulative: Qty,
    remaining: Qty,
    cancelled: Qty,
    /// The broker's average fill price for the order, when it reports one.
    average: Option<Price>,
    /// The fills its cumulative counts; `None` = no fill identity stated.
    counted: Option<Vec<FillId>>,
}

/// The lot's broker truth after an order-level reconciliation: the answered
/// order's figures, every other live order's own, and the net of all of them
/// by order key. Every buy order is one — the entry's and each rung's of a
/// starter lot. `None` when it cannot be stated — a net below zero, new
/// bought shares without a broker average, or new bought shares on a lot
/// whose other buy orders bought too: the broker's average is the answered
/// order's, not the lot's, and no cost is invented for the difference.
fn reconciled_truth(
    lot: &ManagedLot,
    answer: &Answer<'_>,
) -> Result<Option<BrokerTruth>, ManageError> {
    let state = &lot.state;
    let key = answer.order;
    let average = answer.average;
    let counted = &answer.counted;
    let answered = (answer.cumulative, answer.remaining, answer.cancelled);
    let mut orders = Vec::new();
    let mut bought: i64 = 0;
    let mut other_bought: i64 = 0;
    let mut sold: i64 = 0;
    let mut bought_changed = false;
    // Each counted order's signed cumulative, in the shares of its own day (LIVE-12).
    let mut signed: Vec<(OrderId, i64)> = Vec::new();
    // The named order predates a capital action and its fills moved since.
    let mut prior_moved = false;
    if let Some(entry) = state.entry() {
        let progress = entry.order();
        let named = entry.order_id().as_str() == key;
        let (cum, rem, can) = if named {
            answered
        } else {
            (
                progress.cumulative_filled(),
                progress.remaining_qty(),
                progress.cancelled_qty(),
            )
        };
        bought_changed = named && cum != progress.cumulative_filled();
        prior_moved |= bought_changed && state.is_prior_order(entry.order_id());
        signed.push((entry.order_id().clone(), cum.raw()));
        bought = cum.raw();
        if !named {
            other_bought = cum.raw();
        }
        if named || entry.status().is_open() {
            orders.push(ReconciledOrder {
                order_id: entry.order_id().clone(),
                cumulative_filled: cum,
                remaining: rem,
                cancelled: can,
                counted_fill_ids: if named { counted.clone() } else { None },
                restated: !named,
            });
        }
    }
    for rung in state.ladder().rungs() {
        let Some(progress) = rung.order() else {
            continue;
        };
        let named = progress.order_id().as_str() == key;
        let (cum, rem, can) = if named {
            answered
        } else {
            (
                progress.cumulative_filled(),
                progress.remaining_qty(),
                progress.cancelled_qty(),
            )
        };
        if named {
            bought_changed = cum != progress.cumulative_filled();
            prior_moved |= bought_changed && state.is_prior_order(progress.order_id());
        } else {
            other_bought = other_bought
                .checked_add(cum.raw())
                .ok_or(DomainError::NumericOverflow)?;
        }
        bought = bought
            .checked_add(cum.raw())
            .ok_or(DomainError::NumericOverflow)?;
        signed.push((progress.order_id().clone(), cum.raw()));
        if named || rung.status().is_open() {
            orders.push(ReconciledOrder {
                order_id: progress.order_id().clone(),
                cumulative_filled: cum,
                remaining: rem,
                cancelled: can,
                counted_fill_ids: if named { counted.clone() } else { None },
                restated: !named,
            });
        }
    }
    if bought_changed && other_bought > 0 {
        return Ok(None);
    }
    for (order_id, exit) in state.exit_orders() {
        let named = order_id.as_str() == key;
        let (cum, rem, can) = if named {
            answered
        } else {
            (
                exit.filled(),
                Qty::new(exit.outstanding_raw(), 0)?,
                exit.cancelled(),
            )
        };
        sold = sold
            .checked_add(cum.raw())
            .ok_or(DomainError::NumericOverflow)?;
        prior_moved |= named && cum != exit.filled() && state.is_prior_order(order_id);
        signed.push((order_id.clone(), -cum.raw()));
        if named || exit.outstanding_raw() > 0 {
            orders.push(ReconciledOrder {
                order_id: order_id.clone(),
                cumulative_filled: cum,
                remaining: rem,
                cancelled: can,
                counted_fill_ids: if named { counted.clone() } else { None },
                restated: !named,
            });
        }
    }
    let net = bought
        .checked_sub(sold)
        .ok_or(DomainError::NumericOverflow)?;
    // Orders are in the shares of their own day, the book in today's (LIVE-12): after a
    // capital action the holding is stated on the new basis by the one rule both
    // processes apply. An order that predates the action and whose fills moved since
    // cannot be stated in this book.
    if prior_moved {
        return Ok(None);
    }
    let net = if state.rebases().is_empty() {
        net
    } else {
        current_basis_net(state, &signed)?
    };
    if net < 0 || !orders.iter().any(|order| order.order_id.as_str() == key) {
        return Ok(None);
    }
    let avg_price = if bought_changed {
        match average {
            Some(average) if average.raw() > 0 && average.scale() == state.avg_price().scale() => {
                average
            }
            _ => return Ok(None),
        }
    } else {
        state.avg_price()
    };
    Ok(Some(BrokerTruth {
        qty: Qty::new(net, 0)?,
        avg_price,
        orders,
    }))
}

/// The net of `signed` (each order's signed cumulative, in the shares of its own day)
/// on the lot's current basis: `floor(net before an action × q) + after`, action by
/// action (`stock_execution::corporate::expected_holding`). An order's place among the
/// actions is how many of them it predates — the actions' order lists nest, an order
/// listed by one being listed by every earlier one it existed at.
fn current_basis_net(state: &PositionState, signed: &[(OrderId, i64)]) -> Result<i64, ManageError> {
    let rebases = state.rebases();
    let count = i64::try_from(rebases.len()).map_err(|_| DomainError::NumericOverflow)?;
    let actions: Vec<stock_execution::corporate::ShareAction> = rebases
        .iter()
        .zip(1_i64..)
        .map(|(rebase, index)| stock_execution::corporate::ShareAction {
            boundary_ns: 2 * index,
            factor: rebase.qty_factor,
        })
        .collect();
    let mut fills = Vec::with_capacity(signed.len());
    for (order_id, qty) in signed {
        let predates = rebases
            .iter()
            .filter(|rebase| rebase.prior_orders.contains(order_id))
            .count();
        let predates = i64::try_from(predates).map_err(|_| DomainError::NumericOverflow)?;
        fills.push((2 * (count - predates) + 1, *qty));
    }
    stock_execution::corporate::expected_holding(&fills, &actions)
        .map_err(|_| ManageError::from(DomainError::NumericOverflow))
}

// ── capital actions (LIVE-12) ────────────────────────────────────────────────

/// One held pair's capital-action facts as the runner read them this tick
/// (`plan/LIVE.md` LIVE-12).
#[derive(Clone, Debug, Default)]
pub struct CorporateFacts {
    /// The ledger's share actions as knowable now; `None` = the ledger was not read —
    /// nothing is known, which is not "no action".
    pub actions: Option<crate::execution::share_actions::ShareActions>,
    /// The broker's last answer for the pair.
    pub broker: Option<crate::execution::BrokerTruthStamp>,
}

/// One capital action to apply to the execution lots of a pair
/// (`HostService::apply_corporate_action`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotActionRequest {
    pub account: String,
    pub instrument: String,
    pub action_id: String,
    pub revision: u32,
    pub ex_date: String,
    pub factor: stock_position::QtyFactor,
}

/// (account, instrument) -> why adds stay blocked ([`CORPORATE_ACTION_UNRESOLVED`]).
pub type CorporateBlocks = BTreeMap<(String, String), String>;

/// Applies one capital action to the execution lots of a pair — the host's one write
/// (`HostService::apply_corporate_action`); `Err` = it could not be asked.
pub type LotActionApply<'a> =
    dyn FnMut(&LotActionRequest) -> Result<crate::execution::LotActionOutcome, String> + 'a;

/// The identity suffix of a rebase derived from the broker's holding change while the
/// ledger states no factor (LIVE-12 `BROKER_QTY`): its own action, never the ledger's.
const BROKER_QTY_SUFFIX: &str = ":BROKER_QTY";
/// The largest term of a holding change read as a share ratio (`BROKER_QTY`).
const BROKER_RATIO_TERM_LIMIT: i64 = 1_000;
/// What a price of the session is judged against for a capital action a lot has not
/// taken (`AccountGates::corporate_watch`, LIVE-12 3b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CorporateWatch {
    /// The instrument's last stored close before this session (raw, never on a view's
    /// basis).
    pub prior_close: Price,
    /// The session that close is of.
    pub prior_session: NaiveDate,
    /// The calendar's last open session before this one: the close is judged against
    /// only when it is of that session (a lagging daily ingest leaves an older one,
    /// against which a real two-day move reads as impossible).
    pub previous_session: Option<NaiveDate>,
    /// This session's date (KRX's daily limit is by date).
    pub session_date: NaiveDate,
    /// This session's market-local midnight, ns: a broker answer observed since is fresh.
    pub session_start_ns: i64,
    /// The broker's last answer for the pair: its whole-share holding and when it was
    /// observed.
    pub broker: Option<(i64, i64)>,
}

/// How long a US split-shaped gap waits for a fresh broker holding before the lot's
/// decisions go ahead on it (LIVE-12 3b, lead 2026-10-11: a real fall is sold).
pub const SUSPECT_WAIT_NS: i64 = 30_000_000_000;
/// The share ratios a gap is compared with (LIVE-12 3b): `n:1` and `1:n` to 100, and
/// any `p:q` with both terms at most 10 — the shapes of real splits and consolidations.
const SPLIT_SHAPE_TOLERANCE: f64 = 0.02;
/// A move closer to 1 than this is never read as a split's shape.
const SPLIT_SHAPE_MIN_MOVE: f64 = 0.2;

/// Why adds stay blocked while a capital action is unresolved (`AccountGates::add_blocks`).
pub const CORPORATE_ACTION_UNRESOLVED: &str = "CORPORATE_ACTION_UNRESOLVED";

impl ManageMemory {
    /// When this session's prices were first suspected of a capital action the lot has
    /// not taken (LIVE-12 3b); `None` = not suspected.
    pub const fn ca_suspect_since(&self) -> Option<i64> {
        self.ca_suspect_since
    }

    /// Every price this memory holds, moved onto a capital action's basis: `step` is
    /// the share factor of a new action or a correction's new / old
    /// (`PositionState::price_step_from`), a price becoming `price / step`.
    fn rebased(&self, step: stock_position::QtyFactor) -> Result<ManageMemory, ManageError> {
        let one = |price: Price| -> Result<Price, ManageError> {
            Ok(step.price(price, stock_domain::numeric::RoundMode::Nearest)?)
        };
        let some = |price: Option<Price>| -> Result<Option<Price>, ManageError> {
            price.map(one).transpose()
        };
        let mut memory = self.clone();
        memory.high_water = some(self.high_water)?;
        memory.atr_at_entry = some(self.atr_at_entry)?;
        memory.target_at_entry = some(self.target_at_entry)?;
        memory.entry_structure_lo = some(self.entry_structure_lo)?;
        memory.risk_anchor = some(self.risk_anchor)?;
        for mark in &mut memory.focus {
            mark.level = one(mark.level)?;
        }
        if let Some(confirm) = &mut memory.x_confirm {
            confirm.price = some(confirm.price)?;
            confirm.actual_close = some(confirm.actual_close)?;
        }
        for ticket in memory.exits.values_mut() {
            ticket.limit = some(ticket.limit)?;
        }
        Ok(memory)
    }
}

impl ManageRuntime {
    /// Applies the capital actions of every held lot the runner read facts for
    /// (`plan/LIVE.md` LIVE-12), before any price of the tick is judged: a lot opened
    /// before an action's ex-date takes it once — the position (stop, ladder, book),
    /// the execution lots through `apply` (the host's one write) and every price of
    /// the lot's memory, all or none. A provisional rebase is confirmed when the
    /// broker's answer, observed since its ex-date, holds the lot's quantity.
    ///
    /// Returns the batch and, per (account, instrument), why adds stay blocked
    /// ([`CORPORATE_ACTION_UNRESOLVED`]): an action provisional, unresolved, refused or
    /// gone from the ledger. Protective exits are never blocked here.
    pub fn on_corporate_actions(
        &mut self,
        facts: &BTreeMap<(String, String), CorporateFacts>,
        apply: &mut LotActionApply<'_>,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, CorporateBlocks), ManageError> {
        let ids: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                !lot.memory.closed
                    && facts.contains_key(&(
                        lot.account.account_id().to_owned(),
                        lot.instrument().to_owned(),
                    ))
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        let mut blocks = BTreeMap::new();
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let key = (
                    lot.account.account_id().to_owned(),
                    lot.instrument().to_owned(),
                );
                let result = corporate_step(work, &mut lot, &facts[&key], apply);
                work.put(lot);
                if let Some(reason) = result? {
                    blocks
                        .entry(key)
                        .and_modify(|held: &mut String| {
                            held.push_str("; ");
                            held.push_str(&reason);
                        })
                        .or_insert(reason);
                }
            }
            Ok(())
        })?;
        let blocks = blocks
            .into_iter()
            .map(|(key, why)| (key, format!("{CORPORATE_ACTION_UNRESOLVED}: {why}")))
            .collect();
        Ok((batch, blocks))
    }
}

/// One lot's capital actions this tick; the reasons adds stay blocked, if any.
fn corporate_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    facts: &CorporateFacts,
    apply: &mut LotActionApply<'_>,
) -> Result<Option<String>, ManageError> {
    let (Some(first_fill), Some(actions)) = (lot.memory.first_fill_ns, facts.actions.as_ref())
    else {
        return Ok(None);
    };
    if lot.state.qty().raw() == 0 {
        return Ok(None);
    }
    let mut refused: Option<String> = None;
    // The ledger's actions, oldest first: one refused leaves every later one waiting.
    for action in &actions.known {
        if first_fill >= action.share.boundary_ns {
            continue;
        }
        let derived_id = format!("{}{BROKER_QTY_SUFFIX}", action.identity);
        if let Some(derived) = lot
            .state
            .rebases()
            .iter()
            .find(|r| r.action_id == derived_id)
        {
            if derived.qty_factor != action.share.factor {
                refused = Some(format!(
                    "the ledger states {}:{} for {} ex {}, the broker-derived rebase applied {}:{}",
                    action.share.factor.num(),
                    action.share.factor.den(),
                    action.identity,
                    action.ex_date,
                    derived.qty_factor.num(),
                    derived.qty_factor.den()
                ));
                break;
            }
            continue;
        }
        if lot
            .state
            .rebases()
            .iter()
            .any(|r| r.action_id == action.identity && r.revision >= action.revision)
        {
            continue;
        }
        if let Some(why) = apply_share_action(
            work,
            lot,
            &action.identity,
            action.revision,
            &action.ex_date,
            action.share.factor,
            apply,
        )? {
            refused = Some(why);
            break;
        }
    }
    // An action the ledger states no factor for: the broker's holding change, when it
    // is a plain ratio observed since the action's date, is the factor (`BROKER_QTY`).
    if refused.is_none() {
        for pending in &actions.unresolved {
            if first_fill >= pending.boundary_ns {
                continue;
            }
            let derived_id = format!("{}{BROKER_QTY_SUFFIX}", pending.identity);
            if lot
                .state
                .rebases()
                .iter()
                .any(|r| r.action_id == derived_id)
            {
                continue;
            }
            let held = lot.state.qty().raw();
            let Some(broker) = facts
                .broker
                .as_ref()
                .filter(|stamp| stamp.observed_at_ns >= pending.boundary_ns)
                .and_then(|stamp| stamp.position_qty)
                .filter(|broker| *broker > 0 && *broker != held)
            else {
                continue;
            };
            let Ok(factor) = stock_position::QtyFactor::new(broker, held) else {
                continue;
            };
            if factor.num() > BROKER_RATIO_TERM_LIMIT || factor.den() > BROKER_RATIO_TERM_LIMIT {
                continue;
            }
            if let Some(why) =
                apply_share_action(work, lot, &derived_id, 0, &pending.date, factor, apply)?
            {
                refused = Some(why);
                break;
            }
        }
    }
    confirm_share_actions(work, lot, facts)?;

    let mut why: Vec<String> = Vec::new();
    if let Some(reason) = &refused {
        escalate(
            work,
            &lot.position_id,
            &mut lot.memory.ca_refused,
            Cause::Reconcile,
            HoldReason::CorporateActionRefused,
            reason.clone(),
        );
        why.push(format!("refused: {reason}"));
    } else {
        lot.memory.ca_refused = false;
    }
    for rebase in lot.state.rebases() {
        if rebase.status == stock_position::RebaseStatus::Provisional {
            why.push(format!(
                "{} provisional until the broker holds {}",
                rebase.action_id,
                lot.state.qty().raw()
            ));
        }
        if let Some(identity) = rebase.action_id.strip_suffix(BROKER_QTY_SUFFIX) {
            if !actions
                .known
                .iter()
                .any(|a| a.identity == identity && a.share.factor == rebase.qty_factor)
            {
                why.push(format!("{} awaits the ledger's factor", rebase.action_id));
            }
        } else if !actions.known.iter().any(|a| a.identity == rebase.action_id) {
            why.push(format!(
                "{} applied, no longer in the ledger",
                rebase.action_id
            ));
        }
    }
    for pending in &actions.unresolved {
        let derived_id = format!("{}{BROKER_QTY_SUFFIX}", pending.identity);
        if first_fill < pending.boundary_ns
            && !lot
                .state
                .rebases()
                .iter()
                .any(|r| r.action_id == derived_id)
        {
            why.push(format!(
                "{} has no factor ({})",
                pending.identity, pending.status
            ));
        }
    }
    Ok((!why.is_empty()).then(|| why.join("; ")))
}

/// Applies one action to `lot` and its execution lots, all or none: the position's
/// transition is computed on a copy first, the execution lots written next (`apply`),
/// and the copy — with its memory's prices on the new basis — adopted only then.
/// `Some(why)` = refused, nothing changed (the host's write is replayed, not repeated,
/// on the next try).
fn apply_share_action(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    action_id: &str,
    revision: u32,
    ex_date: &str,
    factor: stock_position::QtyFactor,
    apply: &mut LotActionApply<'_>,
) -> Result<Option<String>, ManageError> {
    let ex = stock_domain::canonical::date32_from_iso(ex_date)?;
    let ordering = work.key(
        PriorityClass::Position,
        0,
        format!("ca:{}:{action_id}:r{revision}", lot.position_id),
    )?;
    let event = PositionEvent::CorporateAction {
        ordering,
        action_id: action_id.to_owned(),
        revision,
        ex_date: ex,
        qty_num: factor.num(),
        qty_den: factor.den(),
    };
    let mut trial = lot.clone();
    if let Err(error) = reduce(&mut trial, &event, Quality::Healthy, &HoldPolicy) {
        return Ok(Some(format!("the position refuses {action_id}: {error}")));
    }
    let request = LotActionRequest {
        account: lot.account.account_id().to_owned(),
        instrument: lot.instrument().to_owned(),
        action_id: action_id.to_owned(),
        revision,
        ex_date: ex_date.to_owned(),
        factor,
    };
    match apply(&request) {
        Ok(
            crate::execution::LotActionOutcome::Applied { .. }
            | crate::execution::LotActionOutcome::Replayed,
        ) => {}
        Ok(crate::execution::LotActionOutcome::Refused(why)) => {
            return Ok(Some(format!(
                "the execution lots refuse {action_id}: {why}"
            )));
        }
        Err(why) => {
            return Ok(Some(format!(
                "the execution lots could not take {action_id}: {why}"
            )));
        }
    }
    if let Some(step) = trial.state.price_step_from(&lot.state)? {
        trial.memory = trial.memory.rebased(step)?;
    }
    *lot = trial;
    Ok(None)
}

/// Confirms `lot`'s provisional rebases when the broker's matched answer, observed
/// since the newest one's ex-date, holds the lot's quantity — an answer without
/// order attribution, so it moves nothing but the confirmation.
fn confirm_share_actions(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    facts: &CorporateFacts,
) -> Result<(), ManageError> {
    let Some(newest) = lot
        .state
        .rebases()
        .iter()
        .filter(|r| r.status == stock_position::RebaseStatus::Provisional)
        .map(|r| r.ex_date)
        .max()
    else {
        return Ok(());
    };
    let Some((_, boundary)) = crate::execution::share_actions::midnight_of(lot.market(), newest)
    else {
        return Ok(());
    };
    let held = lot.state.qty().raw();
    let confirmed = facts.broker.as_ref().is_some_and(|stamp| {
        stamp.state == "MATCHED"
            && stamp.observed_at_ns >= boundary
            && stamp.position_qty == Some(held)
    });
    if !confirmed {
        return Ok(());
    }
    let ordering = work.key(
        PriorityClass::Execution,
        0,
        format!("ca-confirm:{}:{newest}:{held}", lot.position_id),
    )?;
    let truth = BrokerTruth {
        qty: Qty::new(held, 0)?,
        avg_price: lot.state.avg_price(),
        orders: Vec::new(),
    };
    reduce(
        lot,
        &PositionEvent::Reconciled {
            ordering,
            broker_truth: truth,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    Ok(())
}

/// Whether an input of `at_ns` predates the ex-date's midnight of `lot`'s newest
/// capital action — its prices are of the old basis (LIVE-12).
fn before_rebase(lot: &ManagedLot, at_ns: i64) -> bool {
    lot.state
        .rebases()
        .iter()
        .map(|rebase| rebase.ex_date)
        .max()
        .and_then(|ex| crate::execution::share_actions::midnight_of(lot.market(), ex))
        .is_some_and(|(_, boundary)| at_ns < boundary)
}

/// Whether `price` cannot be a trade on `lot`'s basis — its session opened before a
/// capital action reached the lot (`plan/LIVE.md` LIVE-12 3b) — so that nothing on the
/// lot is decided on it; the hold says why, once per episode. Suspected when:
///
/// * KR: the price is outside KRX's daily limit of the prior close — no trade can
///   print there;
/// * the broker's holding, observed since the session began, is a plain ratio (terms
///   at most 1,000) of the lot's shares other than one;
/// * US: the price is shaped like a split of the prior close (within 2 %) while the
///   broker's holding is older than the session — held for [`SUSPECT_WAIT_NS`] from
///   the first such price for a fresh holding: a changed one keeps it held, an
///   unchanged one or none by then lets the decision go ahead (a real fall is sold,
///   lead 2026-10-11).
fn suspect_unrebased(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    account: &AccountGates,
    price: Price,
    now: i64,
) -> bool {
    let Some(watch) = account.corporate_watch.get(lot.lot_id.as_str()) else {
        lot.memory.ca_suspect_since = None;
        return false;
    };
    let why = suspicion(lot, watch, price, now);
    match why {
        Some(why) => {
            hold_with(
                work,
                lot,
                Cause::Lattice,
                HoldReason::CorporateActionSuspected,
                Some(why),
            );
            true
        }
        None => false,
    }
}

/// The reason `price` is suspected for `lot` (see [`suspect_unrebased`]); keeps the
/// US wait's start in the lot's memory.
fn suspicion(
    lot: &mut ManagedLot,
    watch: &CorporateWatch,
    price: Price,
    now: i64,
) -> Option<String> {
    // A lot first filled this session holds this session's shares: nothing before it
    // is its basis.
    if lot
        .memory
        .first_fill_ns
        .is_some_and(|first| first >= watch.session_start_ns)
    {
        lot.memory.ca_suspect_since = None;
        return None;
    }
    let held = lot.state.qty().raw();
    let fresh = watch
        .broker
        .filter(|(_, observed)| *observed >= watch.session_start_ns);
    if let Some((broker, _)) = fresh
        && broker > 0
        && broker != held
        && stock_position::QtyFactor::new(broker, held).is_ok_and(|factor| {
            factor.num() <= BROKER_RATIO_TERM_LIMIT && factor.den() <= BROKER_RATIO_TERM_LIMIT
        })
    {
        lot.memory.ca_suspect_since.get_or_insert(now);
        return Some(format!(
            "the broker holds {broker} of the lot's {held} shares since the session began — a capital action the lot has not taken"
        ));
    }
    if watch.previous_session != Some(watch.prior_session)
        || price.scale() != watch.prior_close.scale()
        || watch.prior_close.raw() <= 0
        || price.raw() <= 0
    {
        lot.memory.ca_suspect_since = None;
        return None;
    }
    let (prior, print) = (watch.prior_close.raw() as f64, price.raw() as f64);
    if lot.market() == MarketId::Kr {
        let scale = 10_f64.powi(i32::from(price.scale()));
        if !stock_data::price_limit::kr_within_limit(
            watch.session_date,
            prior / scale,
            print / scale,
            false,
        ) {
            lot.memory.ca_suspect_since.get_or_insert(now);
            return Some(format!(
                "the price {} is outside KRX's daily limit of the prior close {} — a capital action the lot has not taken",
                price.raw(),
                watch.prior_close.raw()
            ));
        }
        lot.memory.ca_suspect_since = None;
        return None;
    }
    let Some((num, den)) = split_shape(print / prior) else {
        lot.memory.ca_suspect_since = None;
        return None;
    };
    let since = *lot.memory.ca_suspect_since.get_or_insert(now);
    // A holding observed since the wait began answers it: unchanged = a real move.
    if let Some((broker, _)) = watch.broker.filter(|(_, observed)| *observed >= since) {
        if broker == held {
            lot.memory.ca_suspect_since = None;
            return None;
        }
    } else if fresh.is_some() {
        // Observed since the session began, unchanged: a real move.
        lot.memory.ca_suspect_since = None;
        return None;
    }
    if now.saturating_sub(since) >= SUSPECT_WAIT_NS {
        return None;
    }
    Some(format!(
        "a {num}:{den} split's gap from the prior close {} with the broker's holding older than the session — waiting up to {}s for a fresh one",
        watch.prior_close.raw(),
        SUSPECT_WAIT_NS / 1_000_000_000
    ))
}

/// The share ratio `num:den` (new shares per old) whose price move `ratio` (print /
/// prior close) is within [`SPLIT_SHAPE_TOLERANCE`], if any — `n:1` and `1:n` to 100,
/// and `p:q` with both terms at most 10; never a move under [`SPLIT_SHAPE_MIN_MOVE`].
fn split_shape(ratio: f64) -> Option<(i64, i64)> {
    if !ratio.is_finite() || ratio <= 0.0 || (ratio - 1.0).abs() < SPLIT_SHAPE_MIN_MOVE {
        return None;
    }
    let mut shapes: Vec<(i64, i64)> = Vec::new();
    for n in 2..=100 {
        shapes.push((n, 1));
        shapes.push((1, n));
    }
    for p in 2..=10_i64 {
        for q in 2..=10_i64 {
            if p != q && gcd(p, q) == 1 {
                shapes.push((p, q));
            }
        }
    }
    shapes.into_iter().find(|(num, den)| {
        // `num` new shares for `den` old: the price moves by den / num.
        let expected = *den as f64 / *num as f64;
        ((ratio - expected) / expected).abs() <= SPLIT_SHAPE_TOLERANCE
    })
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

// ── exit forecast ────────────────────────────────────────────────────────────

/// Observations below the structural level that confirm a break
/// (`STRATEGY.md` §7-1 조기청산 ① "연속 3폴"; `AnticipatoryParams.confirm_polls`).
pub const ANTICIPATORY_CONFIRM_POLLS: u32 = 3;
/// The RVOL at or above which a confirmed break exits (`STRATEGY.md` §7-1
/// 조기청산 ① "RVOL ≥ 1.5"; `AnticipatoryParams.rvol_min`).
pub const ANTICIPATORY_RVOL_MIN: f64 = 1.5;
/// How far below the frozen structural level, in percent of it, a close in
/// the closing-auction window confirms a break (`STRATEGY.md` §7-1 조기청산 ③
/// "종가 < 구조 하단×(1−0.5%)"; `CloseConfirmParams.break_buffer_pct`).
pub const CLOSE_CONFIRM_BUFFER_PCT: f64 = 0.5;

/// The R a lot is managed in: `avg − anchor`, the anchor being the stop an
/// add re-anchored it to when that is a real stop of the lot below its cost,
/// else the initial stop (`StrategyPolicy`'s own rule).
fn managed_risk(lot: &ManagedLot) -> Option<Price> {
    let initial = lot.state.initial_stop()?;
    let avg = lot.state.avg_price();
    let anchor = match lot.memory.risk_anchor {
        Some(anchor) if anchor.raw() >= initial.raw() && anchor.raw() < avg.raw() => anchor,
        _ => initial,
    };
    let risk = avg.raw().checked_sub(anchor.raw())?;
    Price::new(risk, avg.scale()).ok()
}

/// The `SESSION.ACTIVITY` fact a decision at `now` may read: of the current
/// session, describing an instant at or before `now` and knowable by then.
fn session_activity<'v>(
    view: &'v TruthView,
    calendar: &dyn MarketCalendar,
    now: i64,
) -> Option<(&'v NormalizedFact, Quality)> {
    let capability = CapabilityId(SESSION_ACTIVITY.to_owned());
    let fact = view.facts.get(&capability)?;
    if fact.occurred_at_ns > now || fact.available_at_ns > now {
        return None;
    }
    let session = session_elapsed_fraction(calendar, view.market, now)?;
    let start = fact.values.get(SESSION_START_NS)?;
    if start.scale() != 0 || start.raw() != session.session_start_ns() {
        return None;
    }
    let quality = worse_of(
        view.capabilities
            .get(&capability)
            .map_or(Quality::Missing, |state| state.quality),
        fact.quality,
    );
    Some((fact, quality))
}

/// The exit forecast of one bar decision (module doc, "Exit forecast"): the
/// lot's entry geometry and the axes the runtime knows at `now` — completed
/// bars and facts only — with the runner's market regime and sector strength
/// (`context`).
#[allow(clippy::too_many_arguments)]
fn exit_forecast(
    lot: &ManagedLot,
    view: &TruthView,
    bars: &BarStore,
    calendar: &dyn MarketCalendar,
    context: &ForecastContext,
    package: &PmPackage,
    tf: Timeframe,
    close: Price,
    now: i64,
) -> Forecast {
    let market = lot.market();
    let instrument = lot.instrument();
    let today = local_datetime(now, market_tz(market)).date_naive();
    let date_of = |ts_ns: i64| local_datetime(ts_ns, market_tz(market)).date_naive();
    let known = |bar: &CompletedBar<'_>| {
        bar.provenance.occurred_at_ns <= now
            && bar.provenance.available_at_ns <= now
            && actionable(bar.provenance.quality)
            && bar.bar.price_scale() == close.scale()
    };

    // ① the day's range so far: the session's completed trigger bars.
    let mut range: Option<(Price, Price)> = None;
    for bar in bars.completed(instrument, tf) {
        if !known(&bar) || date_of(bar.bar.ts_ns()) != today {
            continue;
        }
        let (high, low) = (bar.bar.high(), bar.bar.low());
        range = Some(match range {
            None => (high, low),
            Some((h, l)) => (
                if high.raw() > h.raw() { high } else { h },
                if low.raw() < l.raw() { low } else { l },
            ),
        });
    }

    // ② Wilder RSI(14) of the completed daily closes before today, over the
    // legacy feed's 80-calendar-day window; stale history reads as none.
    let rsi = indicator_rsi(bars, instrument, market, close.scale(), now);

    // ③ RVOL and the session VWAP, from the session's activity fact: the
    // RVOL when the fact may be decided on, the VWAP only from totals that
    // miss no bar (a `DEGRADED` total is a VWAP of part of the session).
    let activity = session_activity(view, calendar, now);
    let rvol = activity
        .filter(|(_, quality)| actionable(*quality))
        .and_then(|(fact, _)| fact.values.get(TICK_RVOL))
        .map(|rvol| to_f64(*rvol));
    let vwap = activity
        .filter(|(_, quality)| *quality == Quality::Healthy)
        .and_then(|(fact, _)| {
            let turnover = fact.values.get(SESSION_TURNOVER)?;
            let volume = fact.values.get(SESSION_VOLUME)?;
            (volume.raw() > 0).then(|| to_f64(*turnover) / to_f64(*volume))
        });

    let inputs = ForecastInputs {
        last_price: to_f64(close),
        vwap,
        structure_lo: lot.memory.entry_structure_lo.map(to_f64),
        day_high: range.map(|(high, _)| to_f64(high)),
        day_low: range.map(|(_, low)| to_f64(low)),
        rsi,
        rvol,
        regime: context.regime,
        // The streak of the decisions before this one (the legacy passed the
        // state before the tick's own observation); none without a level.
        anticipatory_below_streak: lot
            .memory
            .entry_structure_lo
            .map(|_| lot.memory.below_streak),
        anticipatory_confirm_polls: package.anticipatory.confirm,
        bars_held: lot.memory.bars_held(),
        entry_price: to_f64(lot.state.avg_price()),
        per_share_risk: managed_risk(lot).map_or(0.0, to_f64),
        high_water: lot.memory.high_water.map_or(to_f64(close), to_f64),
        // `STRATEGY.md` §9: DART 촉매 CONFIRMATORY (weight 0 until [U]),
        // 뉴스 CONTEXT_ONLY — no input (module doc, "Exit forecast").
        positive_catalyst_severity: None,
        news_velocity_surge: false,
        news_catalyst_age_sec: None,
        sector_strength: context.sector_strength,
    };
    let forecast = compute_exit_forecast(&inputs, &package.forecast);
    Forecast {
        lean: forecast.lean,
        axes: forecast.n_axes_present,
        score: forecast.score,
    }
}

// ── focus (STRATEGY.md §4-1 집중관찰) ─────────────────────────────────────────

/// The levels a lot watches now (module doc, "Focus"): `H` = the stop in
/// force, `X` = the entry-frozen structure level, every planned or working
/// ladder leg, the take-profit rung still ahead, and a starter lot's planned
/// main entry as its trigger. Zone boundaries have no producer on a lot yet
/// and are absent.
fn focus_levels(lot: &ManagedLot, params: &StrategyParams) -> Result<Vec<FocusLevel>, ManageError> {
    let mut levels = Vec::new();
    if let Some(stop) = lot.state.stop() {
        levels.push(FocusLevel {
            kind: LevelKind::HardStop,
            price: stop,
        });
    }
    if let Some(level) = lot.memory.entry_structure_lo {
        levels.push(FocusLevel {
            kind: LevelKind::Invalidation,
            price: level,
        });
    }
    for rung in lot.state.ladder().rungs() {
        if !matches!(rung.status(), RungStatus::Planned | RungStatus::Working) {
            continue;
        }
        let kind = match rung.kind() {
            RungKind::Ladder => LevelKind::Ladder,
            RungKind::Main => LevelKind::Trigger,
            RungKind::Pyramid => continue,
        };
        levels.push(FocusLevel {
            kind,
            price: rung.trigger_price(),
        });
    }
    if params.ladder.is_none()
        && let Some(risk) = managed_risk(lot).filter(|risk| risk.raw() > 0)
        && let Some(level) = focus_kernel::next_take_profit(
            lot.memory.stage,
            &NextTakeProfit {
                entry: lot.state.avg_price(),
                per_share_risk: risk,
                tp1_r: params.tp1_r,
                tp1_anchor: params.tp1_anchor,
                target_at_entry: lot.memory.target_at_entry,
                tp2_r: params.tp2_r,
            },
        )?
    {
        levels.push(FocusLevel {
            kind: LevelKind::TakeProfit,
            price: level,
        });
    }
    Ok(levels)
}

/// The zones' half-width on the lot's price grid, or `None` without an entry
/// ATR (§4-1 근접폭 is in ATR: no ATR, no zone — never a guessed one).
fn focus_band(lot: &ManagedLot, focus: &FocusPolicy) -> Result<Option<i64>, ManageError> {
    match lot.memory.atr_at_entry {
        Some(atr) => Ok(Some(focus_kernel::band(focus.band_atr, atr)?)),
        None => Ok(None),
    }
}

/// Moves the lot's focus set on one observation (module doc, "Focus") and
/// records each `FOCUS_ENTER` / `FOCUS_EXIT`. Trades nothing.
#[allow(clippy::too_many_arguments)]
fn observe_focus(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    focus: &FocusPolicy,
    params: &StrategyParams,
    price: Price,
    observation: Observation,
    now: i64,
) -> Result<(), ManageError> {
    let levels = focus_levels(lot, params)?;
    let near = match focus_band(lot, focus)? {
        Some(band) => focus_kernel::kinds_near(&levels, band, price)?,
        None => Vec::new(),
    };
    let before: Vec<LevelKind> = lot.memory.focus.iter().map(|mark| mark.kind).collect();
    let after = focus_kernel::next_focus(&before, observation, &near);
    let events = focus_kernel::focus_events(&before, &after);
    if events.is_empty() {
        return Ok(());
    }
    let band = focus_band(lot, focus)?.unwrap_or(0);
    let mut next = Vec::with_capacity(after.len());
    for kind in &after {
        let kept = lot.memory.focus.iter().find(|mark| mark.kind == *kind);
        let mark = match kept {
            Some(mark) => *mark,
            None => {
                // The first level of the kind whose zone holds the price.
                let level = levels
                    .iter()
                    .find(|level| {
                        level.kind == *kind && focus_kernel::in_zone(level.price, band, price)
                    })
                    .ok_or_else(|| lot.contract("a focus entry without its level"))?;
                FocusMark {
                    kind: *kind,
                    level: level.price,
                    since_ns: now,
                }
            }
        };
        next.push(mark);
    }
    for (event, kind) in events {
        let level = match event {
            FocusEvent::Enter => next.iter().find(|mark| mark.kind == kind),
            FocusEvent::Exit => lot.memory.focus.iter().find(|mark| mark.kind == kind),
        }
        .map(|mark| mark.level)
        .ok_or_else(|| lot.contract("a focus event without its level"))?;
        work.output(ManageOutput::Focus(FocusNote {
            position_id: lot.position_id.clone(),
            event,
            kind,
            level,
            price,
            at_ns: now,
        }));
    }
    lot.memory.focus = next;
    Ok(())
}

/// Whether `close` is in the zone of the lot's `X` (§4-1 "① 선제손절은 X
/// 집중관찰 구간 안에서만 평가"): never without a level or an ATR.
fn in_invalidation_zone(
    lot: &ManagedLot,
    focus: &FocusPolicy,
    close: Price,
) -> Result<bool, ManageError> {
    match (lot.memory.entry_structure_lo, focus_band(lot, focus)?) {
        (Some(level), Some(band)) => Ok(focus_kernel::in_zone(level, band, close)),
        _ => Ok(false),
    }
}

// ── bars ─────────────────────────────────────────────────────────────────────

/// One `on_bar` call's inputs.
struct BarView<'a> {
    view: &'a TruthView,
    bars: &'a BarStore,
    calendar: &'a dyn MarketCalendar,
    gates: &'a ManageGates,
    context: &'a ForecastContext,
    at: Pit4,
}

/// The lattice on one closed trigger bar for one lot.
fn bar_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    input: &BarView<'_>,
) -> Result<(), ManageError> {
    let package = work.package(lot)?;
    let tf = package.trigger_tf;
    if input.bars.capacity(tf).is_none() {
        return Err(ManageError::BarStoreUnfit(tf));
    }
    let view = input.view;
    let Some((capability, fact)) = view
        .facts
        .iter()
        .find(|(capability, _)| bar_timeframe(capability) == Some(tf))
    else {
        return Ok(());
    };
    let Some(bar) = input.bars.latest_completed(&view.instrument, tf) else {
        return Ok(());
    };
    if bar.provenance.occurred_at_ns != fact.occurred_at_ns
        || bar.provenance.revision != fact.revision
    {
        return Ok(());
    }
    let end = bar.provenance.occurred_at_ns;
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
        || lot.memory.first_fill_ns.is_some_and(|first| end <= first)
        || lot.memory.last_bar_end_ns.is_some_and(|last| end <= last)
    {
        return Ok(());
    }
    lot.memory.last_bar_end_ns = Some(end);
    // LIVE-12: a bar from before the lot's newest capital action is of the old basis —
    // never read on the new one (no high-water, no take-profit, no stop).
    if before_rebase(lot, end) {
        return Ok(());
    }
    let now = input.at.decision_at_ns();
    let account = gates_of(input.gates, lot)?;
    let judge = Judge::new(input.gates, account, lot, view.session, now, input.calendar);
    if lot.memory.contradicted {
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
        return Ok(());
    }
    // LIVE-12 3b: a bar the lot's basis cannot explain decides nothing on it.
    if suspect_unrebased(work, lot, account, bar.bar.close(), now) {
        return Ok(());
    }
    if package.invalidation.is_some() {
        x_close_check(work, lot, view, input.calendar, &judge, account)?;
    }
    let params = match &package.grid {
        Grid::Swing(params) => params,
        Grid::Accumulate => {
            hold(work, lot, Cause::Lattice, HoldReason::NoStopAccumulate);
            return Ok(());
        }
    };
    if lot.state.stop().is_none() {
        return Err(lot.contract("a SWING lot without a stop"));
    }
    let close = bar.bar.close();
    if close.scale() != lot.state.avg_price().scale() {
        return Err(lot.off_grid(format!("{tf} bars are not on its price grid")));
    }
    if deadline_passed(lot, now) {
        return fallback(work, lot, &judge, account, now);
    }
    let quality = worse_of(
        view.capabilities
            .get(capability)
            .map_or(Quality::Missing, |state| state.quality),
        bar.provenance.quality,
    );
    let mut read = vec![fact_event_id(fact).map_err(tape_error)?];
    let swings = view
        .facts
        .get(&CapabilityId(SWINGS.to_owned()))
        .filter(|swings| actionable(swings.quality));
    let swing_low = match swings.and_then(|swings| swings.values.get(SWING_LOW).copied()) {
        Some(low) if low.scale() == close.scale() => Some(low),
        Some(_) => {
            return Err(lot.off_grid(format!("{SWINGS} is not on its price grid")));
        }
        None => None,
    };
    if let (Some(swings), Some(_)) = (swings, swing_low) {
        read.push(fact_event_id(swings).map_err(tape_error)?);
    }
    // ⑥.5 judges a new high against every mark before this bar.
    let prior_high_water = lot.memory.high_water;
    if judge.session_ok {
        note_session(lot, input.calendar, now, package.invalidation.is_some());
        // Only data a decision may read moves the excursion.
        if actionable(quality) {
            let seen = if lot
                .memory
                .first_fill_ns
                .is_some_and(|first| bar.bar.ts_ns() >= first)
            {
                bar.bar.high()
            } else {
                close
            };
            lot.memory.high_water = Some(match lot.memory.high_water {
                Some(high) if high.raw() >= seen.raw() => high,
                _ => seen,
            });
        }
    }
    let forecast = exit_forecast(
        lot,
        view,
        input.bars,
        input.calendar,
        input.context,
        package,
        tf,
        close,
        now,
    );
    // ① this close against the frozen level, for the next decision's forecast
    // (the legacy `evaluate_anticipatory_exit` transition): below extends the
    // streak, at or above resets it. Only a close a decision may read, in the
    // manage window, counts. Under a §4-1 focus watch the close first moves
    // the focus set, and ① counts — and is judged — only inside the `X` zone
    // (module doc, "Focus"); without one every close counts, as before §4-1.
    let mut x_focus = package.focus.is_none();
    if judge.session_ok && actionable(quality) {
        if let Some(focus) = &package.focus {
            observe_focus(work, lot, focus, params, close, Observation::Close, now)?;
            x_focus = in_invalidation_zone(lot, focus, close)?;
        }
        if let Some(level) = lot.memory.entry_structure_lo {
            lot.memory.below_streak = if package.focus.is_some() {
                focus_kernel::anticipatory_streak(lot.memory.below_streak, close, level, x_focus)
            } else if close.raw() < level.raw() {
                lot.memory.below_streak.saturating_add(1)
            } else {
                0
            };
        }
    }
    // `STRATEGY.md` §7-1 US 관리: the US book runs the grid with ⑥.5 off.
    // A playbook lot adds in both markets (lead 46 C3 review 5, SB-75: 정민님 '국장·미장 둘
    // 다'); every other US lot keeps ⑥.5 off.
    let pyramid = (lot.market() == MarketId::Kr
        || package.ladder.is_some_and(|spec| spec.playbooks.is_some()))
    .then_some(PyramidFacts { prior_high_water });
    // `SWING_PM_V4`: the structure this decision reads (§7-1), from data a
    // decision may read only.
    let add_context = AddContext {
        rvol: session_activity(view, input.calendar, now)
            .filter(|(_, activity_quality)| actionable(*activity_quality))
            .and_then(|(activity, _)| activity.values.get(TICK_RVOL).map(|rvol| to_f64(*rvol)))
            .filter(|rvol| rvol.is_finite()),
        rvol_min: package.anticipatory.rvol_min,
        buffer_bps: package.invalidation.map(|policy| policy.buffer_bps),
    };
    // STR-32 §2 PB-MOM: after its first session the lot is a swing whose hard stop is that
    // session's structure low — frozen at the first decision after it, while the M1 lane (two
    // sessions for the momentum rule) still holds the session ([`mom_day_low`]).
    // CODEMAP A11: the first session's M3 trail without a single M1 bar since the fill (past the
    // first two minutes), and a day low the lane no longer holds, say so.
    if actionable(quality)
        && let Some(spec) = package.ladder
        && let Some(rule) = spec.playbooks
        && lot_playbook(lot, &rule) == Some(stock_strategy::playbook::Playbook::Mom)
        && let Some(first) = lot.memory.first_fill_ns
    {
        let tz = stock_data::calendar::market_tz(lot.market());
        let first_day = stock_data::calendar::local_datetime(first, tz).date_naive();
        if stock_data::calendar::local_datetime(now, tz).date_naive() > first_day {
            if lot.memory.mom_day_low.is_none() {
                lot.memory.mom_day_low =
                    mom_day_low(lot, input.bars, &rule, now, close.scale(), spec.pivot_bars);
                let unread = lot.memory.mom_day_low.is_none();
                note_unjudged(lot, "MOM_DAY_LOW", unread, now);
            }
            note_unjudged(lot, "MOM_M3_TRAIL", false, now);
        } else if now.saturating_sub(first) > 2 * 60_000_000_000 {
            let since = readable_bars(
                input.bars,
                lot.instrument(),
                Timeframe::M1,
                close.scale(),
                now,
            )
            .iter()
            .any(|(bar, _)| bar.ts_ns() >= first);
            note_unjudged(lot, "MOM_M3_TRAIL", !since, now);
        }
    }
    let ladder = match &package.ladder {
        Some(spec) if actionable(quality) => Some(ladder_facts(
            lot,
            input.bars,
            spec,
            close.scale(),
            now,
            add_context,
        )?),
        _ => None,
    };
    // TRADING-PIPELINE §12-1 (SB-74 B): a held playbook lot's zone machine moves its
    // scenario, its stop proposal and its add before the policy reads them.
    let mut ladder = ladder;
    if judge.session_ok
        && actionable(quality)
        && let Some(spec) = package.ladder
        && let Some((facts, _)) = ladder.as_mut()
        && let Some(atr) = facts.daily_atr
        && let Some(playbook) = facts.playbook.as_mut()
        && let (Some(first), Some(buffer_bps)) = (lot.memory.first_fill_ns, add_context.buffer_bps)
    {
        // CODEMAP A5: the band the zone machine reads joins the decision's read set — every link
        // of this decision names it, and the replay fingerprint binds it.
        if let Some(fact) = zone_fact(view, first, now) {
            let id = fact_event_id(fact).map_err(tape_error)?;
            if !read.contains(&id) {
                read.push(id);
            }
        }
        let inputs = ZoneInputs {
            pivot_bars: spec.pivot_bars,
            close,
            now,
            first,
            atr,
            buffer_bps,
            rvol_ok: add_context
                .rvol
                .is_some_and(|rvol| rvol >= add_context.rvol_min),
            read: &read,
            source_seq: view.delivery_seq,
        };
        let outcome = zone_step(
            work,
            lot,
            view,
            input.bars,
            (&judge, account),
            &inputs,
            playbook,
        )?;
        if outcome == ZoneOutcome::TakeProfit {
            return early_exit(
                work,
                lot,
                &judge,
                account,
                &EarlyExit {
                    cause: Cause::ZoneRejectTakeProfit,
                    reason: ExitReason::TakeProfit,
                    price: close,
                    swing_low,
                    quality,
                    facts: &read,
                    source_seq: view.delivery_seq,
                },
            );
        }
    }
    // 정민님 §19 ⑨ (lead 46 17:3x): a held playbook lot's core invalidation — a raise offered as
    // the variant's proposal, the legs not yet filled withdrawn, or a record ([`invalid_step`]).
    if judge.session_ok
        && actionable(quality)
        && let Some(spec) = package.ladder
        && let Some(rule) = spec.playbooks
        && let Some((facts, _)) = ladder.as_mut()
        && let Some(first) = lot.memory.first_fill_ns
    {
        let daily_atr = facts.daily_atr;
        if let Some(playbook) = facts.playbook.as_mut() {
            let step = InvalidStep {
                rule: &rule,
                first,
                now,
                close,
                daily_atr,
                add_context,
                read: &read,
                source_seq: view.delivery_seq,
            };
            invalid_step(
                work,
                lot,
                (view, input.bars, input.calendar),
                (&judge, account),
                &step,
                playbook,
            )?;
        }
    }
    let ladder_higher_low_end = ladder.and_then(|(_, end)| end);
    let policy = StrategyPolicy::with_facts(
        **params,
        manage_facts(
            lot,
            input.calendar,
            now,
            Some(forecast),
            pyramid,
            ladder.map(|(facts, _)| facts),
        )?,
    );
    let fired = policy.evaluate(&lot.state, &market_event(probe_key(), close, swing_low))?;
    // §7-1 US 관리 "계획 target 도달 전량청산" (module doc, "Early exits"):
    // the US book's own rung, after ③ and before everything else the grid
    // decides (the legacy `UsShadowBook._manage_one` order: stop, target,
    // the delegated grid, time).
    if lot.market() == MarketId::Us
        && package.ladder.is_none()
        && actionable(quality)
        && !matches!(
            fired,
            Some(Fired {
                rule: Rule::ProtectiveStop,
                ..
            })
        )
        && let Some(target) = lot.memory.target_at_entry
        && close.raw() >= target.raw()
    {
        return early_exit(
            work,
            lot,
            &judge,
            account,
            &EarlyExit {
                cause: Cause::TargetReached,
                reason: ExitReason::TakeProfit,
                price: close,
                swing_low,
                quality,
                facts: &read,
                source_seq: view.delivery_seq,
            },
        );
    }
    // The PB-BRK breakout bar is frozen at the first decision after the fill, while
    // the M1 lane still holds it (lead 46 C2 review 3).
    if actionable(quality) {
        freeze_breakout(lot, input.bars, close.scale(), now);
    }
    // STR-32 §2 PB-BRK 실패 돌파 (lead 46 pre-install review 4): a breakout
    // lot whose breakout failed leaves on the protective path before the
    // failure rides down to `H` — gated as ① below.
    if judge.session_ok
        && actionable(quality)
        && matches!(
            fired,
            None | Some(Fired {
                proposal: Proposal::RaiseStop { .. } | Proposal::Pyramid { .. },
                ..
            })
        )
        && let Some(policy) = package.invalidation
        && failed_breakout(lot, input.bars, policy.buffer_bps, close.scale(), now)
    {
        // The protective column (lead 46 C2 review 3): the verdict is completed M15 bars'
        // — a stop of STRATEGY §13 ③ — so a stale quote or truth does not hold it, as an
        // H touch is not held; only the session and an exit already working do.
        return early_exit(
            work,
            lot,
            &judge,
            account,
            &EarlyExit {
                cause: Cause::FailedBreakout,
                reason: ExitReason::Protective,
                price: close,
                swing_low,
                quality,
                facts: &read,
                source_seq: view.delivery_seq,
            },
        );
    }
    // §7-1 조기청산 ① 선제손절 (module doc, "Early exits"): below every exit,
    // take-profit and order of the lattice, as the legacy evaluated it only
    // when the manage pass sent nothing — a raise or an add gives way to it.
    if judge.session_ok
        && actionable(quality)
        && matches!(
            fired,
            None | Some(Fired {
                proposal: Proposal::RaiseStop { .. } | Proposal::Pyramid { .. },
                ..
            })
        )
        && x_focus
        // §19 ⑨: a playbook lot's core invalidation replaces ①.
        && !package.ladder.is_some_and(|spec| spec.playbooks.is_some())
        && lot.memory.entry_structure_lo.is_some()
        && lot.memory.below_streak >= package.anticipatory.confirm
        && let Some((activity, activity_quality)) = session_activity(view, input.calendar, now)
        && actionable(activity_quality)
        && let Some(rvol) = activity.values.get(TICK_RVOL).map(|rvol| to_f64(*rvol))
        && rvol.is_finite()
        && rvol >= package.anticipatory.rvol_min
    {
        let mut facts = read.clone();
        facts.push(fact_event_id(activity).map_err(tape_error)?);
        return early_exit(
            work,
            lot,
            &judge,
            account,
            &EarlyExit {
                cause: Cause::AnticipatoryStop,
                reason: ExitReason::ThesisInvalidated,
                price: close,
                swing_low,
                quality,
                facts: &facts,
                source_seq: view.delivery_seq,
            },
        );
    }
    if let Some(Fired {
        proposal: Proposal::Pyramid { qty, limit, .. },
        ..
    }) = fired
    {
        let add = PyramidBar {
            trigger: ladder
                .and_then(|(facts, _)| facts.playbook)
                .and_then(|playbook| playbook.add_trigger),
            close,
            swing_low,
            quality,
            read: &read,
            source_seq: view.delivery_seq,
            now,
            forecast,
            qty,
            limit,
            structural: package.ladder.is_some(),
        };
        let adds_before = lot.state.pyramid_book().map(|book| book.adds_taken);
        pyramid_step(work, lot, &judge, account, &add)?;
        // §7-1b: one daily higher low brings at most one add.
        if add.structural && lot.state.pyramid_book().map(|book| book.adds_taken) > adds_before {
            lot.memory.ladder_add_pivot_ns = ladder_higher_low_end;
        }
        return Ok(());
    }
    let Some(fired) = fired else {
        if judge.session_ok {
            lot.memory.last_hold = None;
            if arms(quality) {
                feed_price(
                    work,
                    lot,
                    now,
                    view.delivery_seq,
                    close,
                    swing_low,
                    quality,
                    &read,
                    &HoldPolicy,
                )?;
            }
        }
        return Ok(());
    };
    let cause = Cause::Rule(fired.rule);
    let action = action_of(&fired);
    let working = action != Action::Raise && work.sell_working(lot);
    let mut held = judge
        .hold(action, actionable(quality))
        .or(working.then_some(HoldReason::ExitWorking))
        .map(|reason| (reason, None));
    if held.is_none() && action == Action::Protective {
        held = backoff_holds(lot, &judge.context(), now)
            .map(|refusal| (HoldReason::ReissueBackoff, Some(refusal)));
    }
    // What the durable ledger lets this lot sell (module doc, "Durable
    // ledger"): a protective exit is cut to it, the others wait for it.
    let ledger_short = if held.is_none() && action != Action::Raise {
        let ledger = ledger_check(work, lot, account, cause);
        match (action, &fired.proposal) {
            (Action::Protective, _) => ledger <= 0,
            (_, Proposal::Reduce { qty, .. }) => qty.raw() > ledger,
            _ => lot.state.qty().raw() > ledger,
        }
    } else {
        false
    };
    if let Some((reason, detail)) = held {
        if reason == HoldReason::ExitWorking && action == Action::Protective {
            cancel_first(work, lot)?;
        }
        hold_with(work, lot, cause, reason, detail);
        // The price still arms the deadline where an order could have gone —
        // not outside matching, and not through data no decision may read.
        if judge.matching_ok && (reason != HoldReason::DataNotActionable || arms(quality)) {
            feed_price(
                work,
                lot,
                now,
                view.delivery_seq,
                close,
                swing_low,
                quality,
                &read,
                &HoldPolicy,
            )?;
        }
        return Ok(());
    }
    if ledger_short {
        feed_price(
            work,
            lot,
            now,
            view.delivery_seq,
            close,
            swing_low,
            quality,
            &read,
            &HoldPolicy,
        )?;
        return Ok(());
    }
    lot.memory.last_hold = None;
    let transition = feed_price(
        work,
        lot,
        now,
        view.delivery_seq,
        close,
        swing_low,
        quality,
        &read,
        &policy,
    )?;
    // STR-32 WP6: a playbook raise says why the stop went there (lead 46,
    // 2026-10-13; 정민님 "원인을 정확히"): `pm_reason_<code>` = 1 (the code
    // lower-cased, a one-hot label like `regime_<state>`) and the
    // variant's level before tick alignment (`pm_level`), when the fired raise
    // is the variant's proposal.
    let mut raise_notes = Vec::new();
    if let Proposal::RaiseStop { to } = &fired.proposal
        && let Some(PlaybookStop {
            proposal: Some((rule, level)),
            reason: Some(code),
            ..
        }) = ladder.and_then(|(facts, _)| facts.playbook)
        && rule == fired.rule
        && align_stop(lot.market(), level).is_ok_and(|aligned| aligned == *to)
    {
        raise_notes.push(
            NumericObservation::new(format!("pm_reason_{}", code.to_ascii_lowercase()), 1, 0)
                .map_err(tape_error)?,
        );
        raise_notes.push(observation("pm_level", level)?);
        // The zone machine's raise names its scenario revision, the band and the new X
        // (TRADING-PIPELINE §12-1: "어느 존·근거·사유 코드").
        if code.starts_with("PM_ZONE")
            && let Some(zone) = &lot.memory.zone
        {
            raise_notes.push(
                NumericObservation::new("zone_rev", i128::from(zone.rev), 0).map_err(tape_error)?,
            );
            if let Some(band) = &zone.last {
                raise_notes.push(observation("zone_lo", band.lo)?);
                raise_notes.push(observation("zone_hi", band.hi)?);
            }
            if let Some(x) = lot.memory.entry_structure_lo {
                raise_notes.push(observation("zone_x", x)?);
            }
            if let Some(over) = zone.m5_close_over_hi {
                raise_notes.push(
                    NumericObservation::new("zone_m5_close_over_hi", i128::from(over), 0)
                        .map_err(tape_error)?,
                );
            }
        }
    }
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: read.clone(),
        class: PriorityClass::Position,
        source_seq: view.delivery_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };
    absorb_noting(work, lot, &decision, &transition, raise_notes)?;
    // The policy fires one proposal a call, a raise before an add: an add the bar's playbook
    // trigger stands for (a zone breakout's, the variant's) goes out on the same bar, judged
    // on the stop the raise just set (CODEMAP re-audit §12-1, lead 6e A2) — else every higher
    // raise would push it to a later bar, where its request may have lapsed.
    let add_trigger = ladder
        .and_then(|(facts, _)| facts.playbook)
        .and_then(|playbook| playbook.add_trigger);
    if matches!(fired.proposal, Proposal::RaiseStop { .. })
        && add_trigger.is_some()
        && let Some(Fired {
            proposal: Proposal::Pyramid { qty, limit, .. },
            ..
        }) = policy.evaluate(&lot.state, &market_event(probe_key(), close, swing_low))?
    {
        let add = PyramidBar {
            trigger: add_trigger,
            close,
            swing_low,
            quality,
            read: &read,
            source_seq: view.delivery_seq,
            now,
            forecast,
            qty,
            limit,
            structural: package.ladder.is_some(),
        };
        let adds_before = lot.state.pyramid_book().map(|book| book.adds_taken);
        pyramid_step(work, lot, &judge, account, &add)?;
        if add.structural && lot.state.pyramid_book().map(|book| book.adds_taken) > adds_before {
            lot.memory.ladder_add_pivot_ns = ladder_higher_low_end;
        }
    }
    Ok(())
}

// ── marks ────────────────────────────────────────────────────────────────────

/// The order session of an extended observation's kind (`extended_tape`'s names are the
/// sessions' codes); `None` for a kind no extended session spells.
pub(crate) fn ext_session_of(kind: &str) -> Option<OrderSession> {
    OrderSession::ALL
        .into_iter()
        .find(|session| !session.is_regular() && session.code() == kind)
}

/// One lot's extended session (정민님 결정 ⑦, [`Manage::on_extended`]).
///
/// The session's cumulative low under `stop − 0.3·ATR` (the stop in force,
/// the lot's entry ATR — [`EXT_BREACH_ATR_PPM`]) is a breach. With the
/// broker's window for the session open, the protective sell goes out for
/// that session (`AFTER_H_BREACH`; a KR one as the after-market's 최유리지정가,
/// a US one as a limit under the print — the venue prices it): the same
/// gates as a regular breach — an exit already working is cancelled first,
/// the reissue backoff, the ledger. Without a window — or on an account whose
/// venue takes no extended order ([`AccountGates::extended_orders`], KIS
/// 모의투자) — the breach is held
/// `EXT_SESSION_ORDER_UNSUPPORTED` and arms the protection deadline, which
/// the next window or the next regular session answers. NXT's pre- and after-market are
/// sessions like the others (D7 2026-10-14: the Shadow venue sells on NXT's own minutes, KIS
/// 모의투자 takes no NXT order); a lot with no entry ATR holds `EXT_ATR_UNKNOWN`; a session
/// that printed nothing (NXT before its minutes are collected: `NXT_NOT_COLLECTED`) decides
/// nothing and records nothing. The regular stop is not moved and never read against an
/// extended price: the extended rule is its own, with its own buffer.
fn ext_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &ExtendedMark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
    {
        return Ok(());
    }
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let cause = Cause::AfterHoursBreach;
    if lot.memory.contradicted {
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let package = work.package(lot)?;
    let Grid::Swing(params) = &package.grid else {
        return Ok(());
    };
    let params = **params;
    let observation = mark.observation;
    let Some(low) = observation.ext_low else {
        return Ok(());
    };
    let stop = lot
        .state
        .stop()
        .ok_or_else(|| lot.contract("a SWING lot without a stop"))?;
    if low.scale() != stop.scale() {
        return Err(lot.off_grid(format!(
            "an extended low at scale {} is not on its price grid (scale {})",
            low.scale(),
            stop.scale()
        )));
    }
    let Some(atr) = lot
        .memory
        .atr_at_entry
        .filter(|atr| atr.scale() == stop.scale())
    else {
        hold_with(
            work,
            lot,
            cause,
            HoldReason::ExtAtrUnknown,
            Some(format!(
                "{} {}",
                observation.session_kind, observation.session_date
            )),
        );
        return Ok(());
    };
    // stop − 0.3·ATR, the buffer rounded up (a breach needs the full buffer).
    let buffer = (i128::from(atr.raw()) * i128::from(EXT_BREACH_ATR_PPM) + 999_999) / 1_000_000;
    let threshold = i128::from(stop.raw()) - buffer;
    if i128::from(low.raw()) >= threshold {
        return Ok(());
    }
    // LIVE-12: a print from before the lot's newest capital action is of the
    // old basis.
    if observation
        .ext_low_ns
        .is_some_and(|at_ns| before_rebase(lot, at_ns))
    {
        return Ok(());
    }
    let Some(session) = ext_session_of(observation.session_kind) else {
        hold_with(
            work,
            lot,
            cause,
            HoldReason::NxtNotSupported,
            Some(format!(
                "{} {}: low {} under the extended threshold — no order session of that kind",
                observation.session_kind,
                observation.session_date,
                low.raw()
            )),
        );
        return Ok(());
    };
    let fact = EventId::new(format!(
        "ext:{}:{}:{}:{}:{}",
        observation.session_kind,
        mark.instrument,
        observation.session_date,
        observation.ext_low_ns.unwrap_or_default(),
        observation.ext_generation.unwrap_or_default()
    ))
    .map_err(tape_error)?;
    let read = vec![fact];
    let evidence = format!(
        "{} {}: low {} at {} under stop {} - {} ppm of ATR {}",
        observation.session_kind,
        observation.session_date,
        low.raw(),
        observation.ext_low_ns.unwrap_or_default(),
        stop.raw(),
        EXT_BREACH_ATR_PPM,
        atr.raw()
    );
    let judge = Judge::new(gates, account, lot, None, now, calendar);
    let mut context = judge.context();
    context.session = session;
    let armed = lot.state.protection_due_ns().is_some();
    let window_open = account.extended_orders
        && mark
            .window
            .is_some_and(|window| window.session == session && window.contains(now));
    // D-7: the extended session's matching is its broker window.
    context.matching = window_open;
    let closed = if !account.extended_orders {
        Some(format!(
            "{evidence}; the account's venue takes no {} order (KIS 모의투자: \
             시간외매매 불가) — the next regular session answers",
            session.code()
        ))
    } else if !window_open {
        Some(format!(
            "{evidence}; no broker window for {} now",
            session.code()
        ))
    } else {
        None
    };
    // A deadline an earlier breach armed (no window then, a gate) that has passed: never through
    // `feed_price` — its clock would fire the deadline's sell and drop it, leaving the lot EXITING
    // with nothing sent (Mac n23). This session's window open, the deadline's sell goes out here
    // under this breach, in this session ([`fallback_in`]); closed, it waits for the next window
    // or the regular open.
    if deadline_passed(lot, now) {
        if let Some(detail) = closed {
            hold_with(
                work,
                lot,
                cause,
                HoldReason::ExtSessionOrderUnsupported,
                Some(detail),
            );
            return Ok(());
        }
        let mut facts = lot.memory.breach_facts.clone();
        for fact in read {
            if !facts.contains(&fact) {
                facts.push(fact);
            }
        }
        return fallback_in(work, lot, account, now, (cause, context, facts));
    }
    let held = if let Some(detail) = closed {
        Some((HoldReason::ExtSessionOrderUnsupported, Some(detail)))
    } else if work.sell_working(lot) {
        cancel_first(work, lot)?;
        Some((HoldReason::ExitWorking, None))
    } else {
        backoff_holds(lot, &context, now).map(|refusal| (HoldReason::ReissueBackoff, Some(refusal)))
    };
    let arm = match held {
        Some((reason, detail)) => {
            hold_with(work, lot, cause, reason, detail);
            Some(true)
        }
        None if ledger_check(work, lot, account, cause) <= 0 => Some(true),
        None => None,
    };
    if let Some(arm) = arm {
        if arm && !armed {
            feed_price(
                work,
                lot,
                now,
                0,
                low,
                None,
                Quality::Healthy,
                &read,
                &HoldPolicy,
            )?;
        }
        return Ok(());
    }
    let policy =
        StrategyPolicy::with_facts(params, manage_facts(lot, calendar, now, None, None, None)?);
    let fired = policy.evaluate(&lot.state, &market_event(probe_key(), low, None))?;
    if fired.is_none_or(|fired| fired.rule != Rule::ProtectiveStop) {
        // The lattice cannot see this breach (no 1R left): the deadline it
        // arms is the answer, as for a regular mark.
        if !armed {
            feed_price(
                work,
                lot,
                now,
                0,
                low,
                None,
                Quality::Healthy,
                &read,
                &HoldPolicy,
            )?;
        }
        return Ok(());
    }
    lot.memory.last_hold = None;
    let transition = feed_price(
        work,
        lot,
        now,
        0,
        low,
        None,
        Quality::Healthy,
        &read,
        &policy,
    )?;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: read,
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context,
    };
    absorb(work, lot, &decision, &transition)
}

/// ③ on one price for one lot, or its deadline fallback.
fn mark_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if matches!(
        lot.state.phase(),
        PositionPhase::Closed | PositionPhase::Exiting
    ) || lot.state.qty().raw() <= 0
    {
        return Ok(());
    }
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    // IN-0064: the lock is judged at the price this decision reads — the
    // lot's mark is the previous price until the decision feeds this one.
    let judge = Judge::new(gates, account, lot, mark.session, now, calendar).at_price(mark.price);
    if lot.memory.contradicted {
        hold(work, lot, Cause::Lattice, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, Cause::Lattice, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let package = work.package(lot)?;
    let Grid::Swing(params) = &package.grid else {
        return Ok(());
    };
    let stop = lot
        .state
        .stop()
        .ok_or_else(|| lot.contract("a SWING lot without a stop"))?;
    if mark.price.scale() != lot.state.avg_price().scale() {
        return Err(lot.off_grid(format!(
            "a mark at scale {} is not on its price grid (scale {})",
            mark.price.scale(),
            lot.state.avg_price().scale()
        )));
    }
    // LIVE-12: a print from before the lot's newest capital action is of the old
    // basis — never read on the new one.
    if before_rebase(lot, mark.fact.occurred_at_ns) {
        return Ok(());
    }
    // LIVE-12 3b: a print the lot's basis cannot explain decides nothing on it.
    if suspect_unrebased(work, lot, account, mark.price, now) {
        return Ok(());
    }
    // §4-1: a print may start a focus watch (module doc, "Focus"). It moves
    // nothing below: ③ reads this price whatever the focus.
    if let Some(focus) = &package.focus
        && judge.session_ok
        && actionable(mark.fact.quality)
    {
        observe_focus(work, lot, focus, params, mark.price, Observation::Mark, now)?;
    }
    if deadline_passed(lot, now) {
        return fallback(work, lot, &judge, account, now);
    }
    if mark.price.raw() > stop.raw() {
        return Ok(());
    }
    let cause = Cause::Rule(Rule::ProtectiveStop);
    // Nothing matches: the breach neither sells nor arms; the next session's
    // first price decides.
    if !judge.matching_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    note_session(lot, calendar, now, package.invalidation.is_some());
    let read = vec![fact_event_id(mark.fact).map_err(tape_error)?];
    let quality = mark.fact.quality;
    let armed = lot.state.protection_due_ns().is_some();
    let held = if !actionable(quality) {
        Some((HoldReason::DataNotActionable, None))
    } else if work.sell_working(lot) {
        cancel_first(work, lot)?;
        Some((HoldReason::ExitWorking, None))
    } else {
        backoff_holds(lot, &judge.context(), now)
            .map(|refusal| (HoldReason::ReissueBackoff, Some(refusal)))
    };
    // A breach the lot cannot act on now arms the deadline, so the fallback
    // answers it as soon as it can — unless the price is one no decision may
    // read, which arms nothing.
    let arm = match held {
        Some((reason, detail)) => {
            hold_with(work, lot, cause, reason, detail);
            Some(reason != HoldReason::DataNotActionable || arms(quality))
        }
        None if ledger_check(work, lot, account, cause) <= 0 => Some(true),
        None => None,
    };
    if let Some(arm) = arm {
        if arm && !armed {
            feed_price(
                work,
                lot,
                now,
                mark.delivery_seq,
                mark.price,
                None,
                quality,
                &read,
                &HoldPolicy,
            )?;
        }
        return Ok(());
    }
    let policy = StrategyPolicy::with_facts(
        **params,
        manage_facts(lot, calendar, now, None, None, None)?,
    );
    let fired = policy.evaluate(&lot.state, &market_event(probe_key(), mark.price, None))?;
    if fired.is_none_or(|fired| fired.rule != Rule::ProtectiveStop) {
        // The lattice cannot see this breach (a cost at or below the initial
        // stop leaves it no 1R): the deadline it arms is the answer.
        if !armed {
            feed_price(
                work,
                lot,
                now,
                mark.delivery_seq,
                mark.price,
                None,
                quality,
                &read,
                &HoldPolicy,
            )?;
        }
        return Ok(());
    }
    lot.memory.last_hold = None;
    let transition = feed_price(
        work,
        lot,
        now,
        mark.delivery_seq,
        mark.price,
        None,
        quality,
        &read,
        &policy,
    )?;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: read,
        class: PriorityClass::Position,
        source_seq: mark.delivery_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };
    absorb(work, lot, &decision, &transition)
}

// ── starter lots: legs, the main entry, the scenario's end ───────────────────

/// Basis points in one.
const BP: i64 = 10_000;

/// Where a planned add's decision prefix comes from.
#[derive(Clone, Copy)]
enum AddPrefix<'d> {
    /// The lot's own: a PM link under the entry's scenario link, the entry's
    /// candidate and scenario items, the PM item — a ladder leg.
    Lot,
    /// The scan's trigger: its `market facts → candidate → scenario → entry`
    /// prefix, its `ENTRY_PM_INTENT` link the order's parent — the main entry.
    Draft(&'d EntryIntentDraft),
}

/// Which add [`emit_add`] sends.
#[derive(Clone, Debug)]
enum AddRequest {
    /// A planned rung, by its index in the frozen plan (`AddRequested`): the
    /// reducer sizes it against what the 1R has left.
    Planned(usize),
    /// ⑥.5: a pyramid leg at a new high (`PyramidRequested`), sized by the
    /// lattice and the entry gates.
    Pyramid {
        /// The new rung's id.
        rung: RungId,
        /// The limit: the decision price.
        limit: Price,
        /// Shares.
        qty: Qty,
    },
}

/// What became of one planned add.
enum Added {
    /// Sent: its intent id.
    Sent(String),
    /// Held at a gate, nothing changed.
    Held(HoldReason, Option<String>, HoldEvidence),
    /// The frozen 1R has no share left for it.
    NoBudget,
}

/// The first gate a planned add — new risk: a ladder leg, a starter lot's
/// main entry, a ⑥.5 add — stops at: no matching, a drain, the account's or
/// the instrument's new-risk refusal (kill, pause, clock, A11), the lot's kill
/// latch, stale truth or a stale market (15 min, `STRATEGY.md` §8), an
/// unusable quote, the §5-1 X-3 VI hold (`vi.rs`: in a call, within 60 s of
/// one, or unknown), the regular session's last [`ADD_CLOSE_LEAD_NS`] and
/// after it ([`LAST_MINUTE`]) — and, first of all, a decided §4-1
/// EXIT_BY_AVG: an invalidated scenario takes no new risk until the lot is
/// closed. A protective exit is never judged here.
fn add_gate(
    lot: &ManagedLot,
    account: &AccountGates,
    judge: &Judge,
) -> Option<(HoldReason, Option<String>)> {
    if lot.memory.x_exit.is_some() {
        return Some((HoldReason::ScenarioInvalidated, None));
    }
    // SB-50: no new risk while one of the lot's buys is unknown — the reducer
    // would refuse it (`UNKNOWN_BUY_PENDING`); held here, it is a hold, not a
    // refusal.
    if lot.state.has_unknown_buy() {
        let ids: Vec<&str> = lot
            .state
            .unknown_buys()
            .iter()
            .map(|id| id.as_str())
            .collect();
        return Some((
            HoldReason::UnknownBuy,
            Some(format!("unknown buy order(s): {}", ids.join(", "))),
        ));
    }
    if !judge.session_ok || !judge.matching_ok {
        return Some((HoldReason::SessionClosed, None));
    }
    if judge.draining {
        return Some((HoldReason::Draining, None));
    }
    if let Some(why) = &account.new_risk_block {
        return Some((HoldReason::NewRiskBlocked, Some(why.clone())));
    }
    if lot.state.kill() == KillState::Engaged {
        return Some((
            HoldReason::NewRiskBlocked,
            Some("the lot's kill latch is engaged".to_owned()),
        ));
    }
    if let Some(why) = account.add_blocks.get(lot.instrument()) {
        return Some((HoldReason::NewRiskBlocked, Some(why.clone())));
    }
    if !judge.instrument.truth_fresh {
        return Some((HoldReason::TruthNotFresh, None));
    }
    let stale = match judge.instrument.market_event_ns {
        Some(event) if event <= judge.now_ns => judge.now_ns - event >= ENTRY_BLOCK_TIER_NS,
        _ => true,
    };
    if stale {
        return Some((HoldReason::StaleEscalation, None));
    }
    if judge.instrument.quote == QuoteState::Unusable {
        return Some((HoldReason::QuoteUnusable, None));
    }
    // `STRATEGY.md` §5-1 X-3: no new risk in a VI single-price call or the
    // 60 s after it, nor while the state is unknown (`vi.rs`).
    if let Some(held) = vi_add_hold(judge.instrument.vi, judge.now_ns) {
        return Some(held);
    }
    if !judge.add_window_open {
        return Some((HoldReason::SessionClosed, Some(LAST_MINUTE.to_owned())));
    }
    None
}

/// `ceil(notional × rate) + (qty − 1)`: the venue's `BUY` fee of the whole
/// order at its limit plus the rounding each fill may add — the planner's own
/// fee budget (`plan.rs` "Sizing").
fn buy_fee_budget(notional: i128, qty: i128, rate: Fixed) -> i128 {
    let unit = 10_i128.pow(u32::from(rate.scale()));
    let product = notional * i128::from(rate.raw());
    (product + unit - 1).div_euclid(unit) + (qty - 1)
}

/// One planned add (`STRATEGY.md` §5-2): the reducer sizes it against what
/// the frozen 1R has left (`AddRequested`), the account's free cash after the
/// call's earlier buys must hold it, and it goes out as a `LIMIT` `BUY` at the
/// rung's price, `DAY`, with its `ORDER_INTENT` link — the lot's books naming
/// the order from the moment the plan exists, its claim `HARD_RESERVED`.
fn emit_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    request: AddRequest,
    prefix: AddPrefix<'_>,
    intent_id: String,
    evidence: Vec<NumericObservation>,
) -> Result<Added, ManageError> {
    if work.book.intents.contains_key(&intent_id) {
        return Err(ManageError::Internal("an add's intent id repeats"));
    }
    let account = decision.account;
    let (Some(cash), Some(rate)) = (account.cash_available, account.buy_commission) else {
        return Ok(Added::Held(
            HoldReason::CashShort,
            Some("free cash or the fee schedule is unknown".to_owned()),
            HoldEvidence {
                intent_id: Some(intent_id),
                ..HoldEvidence::default()
            },
        ));
    };
    let ordering = work.key(
        PriorityClass::Execution,
        decision.source_seq,
        format!("add:{intent_id}"),
    )?;
    let order_id = OrderId::new(intent_id.clone())?;
    let planned_index = match &request {
        AddRequest::Planned(index) => Some(*index),
        AddRequest::Pyramid { .. } => None,
    };
    let retry = (ordering.clone(), order_id.clone());
    let event = match request {
        AddRequest::Planned(index) => PositionEvent::AddRequested {
            ordering,
            tranche_idx: index,
            order_id,
            max_qty: None,
        },
        AddRequest::Pyramid { rung, limit, qty } => PositionEvent::PyramidRequested {
            ordering,
            rung_id: rung,
            limit,
            qty,
            order_id,
        },
    };
    let context = protection_context(Quality::Healthy, lot.market())?;
    let transition = match reduce_position(&lot.state, &event, &context, &HoldPolicy) {
        Ok(transition) => transition,
        Err(PositionError::NoAddQuantity(_)) => return Ok(Added::NoBudget),
        // An add the gates passed and the lot's books refuse — a ⑥.5 add or a
        // planned leg — is held, the refusal its evidence: the books are
        // unchanged (the reducer is pure), and freezing the lot on it would
        // hold its protection too (PM 97, 2026-10-11: a leg the stop had risen
        // to froze its lot; that leg is now folded before it is sent,
        // `LADDER_UNDER_STOP`, and any other refusal is held here).
        Err(error) => {
            return Ok(Added::Held(
                HoldReason::AddRefused,
                Some(error.to_string()),
                HoldEvidence {
                    intent_id: Some(intent_id),
                    ..HoldEvidence::default()
                },
            ));
        }
    };
    let Some((qty, limit, rung)) = transition.intents.iter().find_map(|intent| match intent {
        PositionIntent::OrderIntent {
            side: Side::Buy,
            qty,
            limit: Some(limit),
            purpose: Purpose::Add,
            rung: Some(rung),
        } => Some((*qty, *limit, rung.clone())),
        _ => None,
    }) else {
        return Err(ManageError::Internal("an add emitted no LIMIT BUY"));
    };
    // The account's cash is every lot's — the caller's; the add's limit is
    // this lot's grid, and an add is new risk: held, never a freeze that
    // would hold the lot's protection too (module doc, "Pyramiding").
    if cash.scale() != account.money_scale {
        return Err(ManageError::ScaleMismatch(format!(
            "{}: the free cash is off the account's money scale {}",
            lot.position_id, account.money_scale
        )));
    }
    if limit.scale() != account.money_scale {
        return Ok(Added::Held(
            HoldReason::AddRefused,
            Some(format!(
                "the add's limit is at scale {}, the account's money at {}",
                limit.scale(),
                account.money_scale
            )),
            HoldEvidence {
                leg: Some(rung.to_string()),
                intent_id: Some(intent_id),
                amounts: Vec::new(),
            },
        ));
    }
    let notional = i128::from(qty.raw()) * i128::from(limit.raw());
    let fee = buy_fee_budget(notional, i128::from(qty.raw()), rate);
    let amount = notional + fee;
    let spent = work
        .cash_spent
        .get(lot.account.account_id())
        .copied()
        .unwrap_or(0);
    let free = i128::from(cash.raw()) - i128::from(spent);
    // STR-31 v1.15-b rule 3: a ladder profile's leg short of cash goes for
    // the whole shares the cash pays (`AddRequested.max_qty` — the reducer
    // only lowers its size) and is then done, noted `ladder_leg_cash_short`.
    let profile = lot
        .memory
        .ladder
        .as_ref()
        .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some());
    let capped = match (amount > free, profile, planned_index) {
        (true, true, Some(index)) => {
            affordable_shares(free, i128::from(limit.raw()), i128::from(qty.raw()), rate)
                .map(|shares| (index, shares))
        }
        _ => None,
    };
    let (transition, qty, limit, rung, _notional, fee, amount, evidence) = match capped {
        Some((index, shares)) => {
            let event = PositionEvent::AddRequested {
                ordering: retry.0,
                tranche_idx: index,
                order_id: retry.1,
                max_qty: Some(Qty::new(shares, 0)?),
            };
            let Ok(next) = reduce_position(&lot.state, &event, &context, &HoldPolicy) else {
                return Err(ManageError::Internal(
                    "a cash-capped add the reducer refused after it sized the full one",
                ));
            };
            let Some((sent, sent_limit, sent_rung)) =
                next.intents.iter().find_map(|intent| match intent {
                    PositionIntent::OrderIntent {
                        side: Side::Buy,
                        qty,
                        limit: Some(limit),
                        purpose: Purpose::Add,
                        rung: Some(rung),
                    } => Some((*qty, *limit, rung.clone())),
                    _ => None,
                })
            else {
                return Err(ManageError::Internal(
                    "a cash-capped add emitted no LIMIT BUY",
                ));
            };
            let planned = lot
                .state
                .ladder()
                .rung(index)
                .map_or(qty.raw(), |rung| rung.planned_qty().raw());
            if let Some(ladder) = lot.memory.ladder.as_mut() {
                ladder
                    .short_legs
                    .entry(sent_rung.to_string())
                    .or_default()
                    .push(ShortLeg {
                        cause: LADDER_LEG_CASH_SHORT.to_owned(),
                        planned,
                        shares: sent.raw(),
                    });
            }
            let sent_notional = i128::from(sent.raw()) * i128::from(sent_limit.raw());
            let sent_fee = buy_fee_budget(sent_notional, i128::from(sent.raw()), rate);
            let mut evidence = evidence;
            evidence.push(observation(LADDER_LEG_CASH_SHORT, Fixed::new(1, 0)?)?);
            evidence.push(observation(
                "ladder_leg_planned_qty",
                Fixed::new(planned, 0)?,
            )?);
            evidence.push(observation(
                "ladder_leg_free_cash",
                money_of(free, account.money_scale)?,
            )?);
            (
                next,
                sent,
                sent_limit,
                sent_rung,
                sent_notional,
                sent_fee,
                sent_notional + sent_fee,
                evidence,
            )
        }
        None => (
            transition, qty, limit, rung, notional, fee, amount, evidence,
        ),
    };
    if amount > free {
        return Ok(Added::Held(
            HoldReason::CashShort,
            Some(format!(
                "rung {rung} needs {amount} with {free} free after this call's buys"
            )),
            HoldEvidence {
                leg: Some(rung.to_string()),
                intent_id: Some(intent_id),
                amounts: vec![
                    ("needed", money_of(amount, account.money_scale)?),
                    ("free", money_of(free, account.money_scale)?),
                ],
            },
        ));
    }
    let fee_budget = Money::new(
        i64::try_from(fee).map_err(|_| DomainError::NumericOverflow)?,
        account.money_scale,
    )?;
    let amount = i64::try_from(amount).map_err(|_| DomainError::NumericOverflow)?;
    lot.state = transition.next;

    let band = band_of(decision, lot);
    let mut numeric = vec![
        observation("qty", qty)?,
        observation("limit", limit)?,
        observation("fee_budget", fee_budget)?,
    ];
    band_unknown(&mut numeric, lot.market(), band)?;
    let package = work.package(lot)?;
    let (parent, step, fingerprint, pm) = match prefix {
        AddPrefix::Lot => {
            let mut read = numeric.clone();
            read.extend(evidence);
            let (pm, pm_item) = pm_link(work, lot, decision, read)?;
            let mut facts = lot.memory.entry.root_facts.clone();
            for fact in &decision.facts {
                if !facts.contains(fact) {
                    facts.push(fact.clone());
                }
            }
            let step = DecisionStep::new(
                facts,
                vec![
                    lot.memory.entry.candidate_item.clone(),
                    lot.memory.entry.scenario_item.clone(),
                    pm_item,
                ],
            )
            .map_err(tape_error)?;
            (
                pm.link_id.clone(),
                step,
                decision.fingerprint(package, lot),
                Some(pm),
            )
        }
        AddPrefix::Draft(draft) => {
            let entry = draft
                .decision
                .item(StepKind::EntryPmIntent)
                .ok_or(ManageError::Internal("a trigger without its entry item"))?;
            (
                TapeLink::link_id_for(StepKind::EntryPmIntent, entry.id()),
                draft.decision.clone(),
                entry.semantic_fingerprint().to_owned(),
                None,
            )
        }
    };
    let order_key = work.key(
        PriorityClass::Execution,
        decision.source_seq,
        intent_id.clone(),
    )?;
    let order_item = StepItem::new(
        StepKind::OrderIntent,
        intent_id.clone(),
        fingerprint,
        order_key.clone(),
        numeric,
    )
    .map_err(tape_error)?;
    let order = TapeLink::new(Some(parent), Vec::new(), order_item);
    let pin = lot.state.pin().clone();
    let intent = StrategyIntent::new(
        IntentId::new(intent_id.clone()).map_err(plan_error)?,
        StrategyId::new(pin.management_owner_strategy()).map_err(plan_error)?,
        pin,
        Some(lot.lot_id.clone()),
        lot.account.clone(),
        lot.state.instrument_id().clone(),
        Side::Buy,
        qty,
        Some(limit),
        order_key,
    )
    .map_err(plan_error)?
    .with_provenance(ActionProvenance {
        book: lot.memory.book,
        actor: decision.actor,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: account.account_revision,
        expected_position_revision: account
            .position_revisions
            .get(lot.lot_id.as_str())
            .copied()
            .unwrap_or(0),
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: limit,
        fee_budget,
        decision: step,
        price_band: band.ok(),
        session: Default::default(),
    };
    if plan.order().map_err(plan_error)?.intent_id() != intent_id {
        return Err(ManageError::Internal(
            "a plan's order is not its ORDER_INTENT link's intent",
        ));
    }
    lot.memory
        .buys
        .insert(intent_id.clone(), OrderTrack::issued());
    work.book
        .intents
        .insert(intent_id.clone(), lot.position_id.clone());
    *work
        .cash_spent
        .entry(lot.account.account_id().to_owned())
        .or_insert(0) += amount;
    if let Some(pm) = pm {
        work.link(&lot.account, pm);
    }
    work.link(&lot.account, order);
    work.output(ManageOutput::Plan {
        position_id: lot.position_id.clone(),
        cause: decision.cause,
        plan: Box::new(plan),
    });
    Ok(Added::Sent(intent_id))
}

/// Writes planned rungs off (`RungDiscarded`), with one PM link naming them:
/// the decision is on the tape although no order exists.
fn discard_rungs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    indexes: &[usize],
) -> Result<(), ManageError> {
    discard_rungs_noted(work, lot, decision, indexes, &[])
}

/// [`discard_rungs`] whose PM link also states `notes` — the prices the
/// write-off was judged against (the stop in force, for `LADDER_UNDER_STOP`).
fn discard_rungs_noted(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    indexes: &[usize],
    notes: &[(&str, Price)],
) -> Result<(), ManageError> {
    if indexes.is_empty() {
        return Ok(());
    }
    let mut numeric = Vec::with_capacity(indexes.len() + notes.len());
    for &index in indexes {
        let rung = lot
            .state
            .ladder()
            .rung(index)
            .ok_or(ManageError::Internal("a discarded rung is not in the plan"))?
            .clone();
        numeric.push(observation(
            &format!("discard_{}", rung.id()),
            rung.trigger_price(),
        )?);
        let ordering = work.key(
            PriorityClass::Position,
            decision.source_seq,
            format!(
                "discard:{}:{}:{}",
                lot.lot_id.as_str(),
                rung.id(),
                decision.at_ns
            ),
        )?;
        reduce(
            lot,
            &PositionEvent::RungDiscarded {
                ordering,
                tranche_idx: index,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    for &(label, price) in notes {
        numeric.push(observation(label, price)?);
    }
    let (link, _) = pm_link(work, lot, decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// Indexes of the plan's `PLANNED` rungs of `kinds`.
fn planned(lot: &ManagedLot, kinds: &[RungKind]) -> Vec<usize> {
    lot.state
        .ladder()
        .rungs()
        .iter()
        .enumerate()
        .filter(|(_, rung)| rung.status() == RungStatus::Planned && kinds.contains(&rung.kind()))
        .map(|(index, _)| index)
        .collect()
}

/// The same decision under another cause.
fn recaused<'a>(decision: &Decision<'a>, cause: Cause) -> Decision<'a> {
    Decision {
        cause,
        actor: decision.actor,
        facts: decision.facts.clone(),
        class: decision.class,
        source_seq: decision.source_seq,
        at_ns: decision.at_ns,
        account: decision.account,
        context: decision.context,
    }
}

/// A starter lot's ladder on one price (`STRATEGY.md` §5-2), after the
/// lattice had its say — an invalidation exit still wanted first
/// ([`retry_invalidation_exit`]), then:
///
/// * the next `PLANNED` leg whose price the market already traded through is
///   written off — no fill is invented at a price the order never rested at
///   ("갭이 계획가를 관통하면 체결을 발명하지 않고 leg 를 폐기"); the leg after
///   it is judged on the same price;
/// * the next leg the price has come within [`LEG_ARMING_BAND_BP`] above
///   rests at its planned price, under [`add_gate`] and the account's cash —
///   until then it locks no cash.
///
/// Nothing happens for a lot that is not a starter lot, holds nothing yet or
/// still has its starter working, is leaving, closed, frozen or recovering,
/// on a price no decision may read, or at or below its stop — protection is
/// the lattice's.
#[allow(clippy::too_many_arguments)]
fn ladder_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    price: Price,
    quality: Quality,
    facts: &[EventId],
    source_seq: u64,
    judge: &Judge,
    account: &AccountGates,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    if lot.memory.ladder.is_none() {
        return Ok(());
    }
    retry_invalidation_exit(work, lot, judge, account, facts)?;
    if lot.memory.contradicted
        || !matches!(
            lot.state.phase(),
            PositionPhase::Open | PositionPhase::Reducing
        )
        || lot.state.qty().raw() <= 0
        || lot.state.entry_is_live()
        || !actionable(quality)
    {
        return Ok(());
    }
    let Some(stop) = lot.state.stop() else {
        return Err(lot.contract("a SWING lot without a stop"));
    };
    if price.scale() != lot.state.avg_price().scale() {
        return Err(lot.off_grid("a price is not on its grid".to_owned()));
    }
    if price.raw() <= stop.raw() {
        return Ok(());
    }
    // §4-1 (module doc, "Invalidation model"): an X-model lot's legs live to
    // the scenario's Horizon, and a leg whose `DAY` order expired unfilled is
    // planned again on a later day while `X` holds.
    let x_model = work.package(lot)?.invalidation.is_some();
    if x_model {
        let horizon = lot
            .memory
            .ladder
            .as_ref()
            .and_then(|ladder| ladder.horizon_ns);
        let ttl = lot
            .memory
            .ladder
            .as_ref()
            .and_then(|ladder| ladder.profile_leg_ttl_sessions);
        // Lead 46 L1 (정민님 10-06 "보유 시간 개념 자체를 버려"): once the lot holds shares
        // its unfilled legs never expire by time — only `X`, a kill, a zone breakout
        // (LEGS_WITHDRAWN_ON_ZONE_BREAKOUT) or PB-BRK's 1 R withdraw them; before the first
        // fill the scenario's Horizon (and a profile's leg window) still ends them.
        let holding = lot.state.qty().raw() > 0;
        let expired = !holding
            && match ttl {
                Some(ttl) => profile_legs_expired(lot, calendar, judge.now_ns, ttl)?,
                None => horizon.is_some_and(|horizon| judge.now_ns >= horizon),
            };
        if expired {
            let legs = planned(lot, &[RungKind::Ladder]);
            let decision = Decision {
                cause: Cause::LadderDiscard,
                actor: ActionActor::Auto,
                facts: facts.to_vec(),
                class: PriorityClass::Position,
                source_seq,
                at_ns: judge.now_ns,
                account,
                context: judge.context(),
            };
            return discard_rungs(work, lot, &decision, &legs);
        }
        rearm_legs(work, lot, judge, account, facts, source_seq, calendar)?;
    }
    let leg = Decision {
        cause: Cause::LadderLeg,
        actor: ActionActor::Auto,
        facts: facts.to_vec(),
        class: PriorityClass::Position,
        source_seq,
        at_ns: judge.now_ns,
        account,
        context: judge.context(),
    };
    // A leg at or under the stop in force can buy no positive risk: the stop
    // rose to it (RAISE_ONLY) after it was planned. It is folded
    // `LADDER_UNDER_STOP`, never sent — the reducer refuses such an add, and
    // the refusal would freeze the lot, its protective exit included.
    let under_stop: Vec<usize> = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .enumerate()
        .filter(|(_, rung)| {
            rung.kind() == RungKind::Ladder
                && rung.status() == RungStatus::Planned
                && rung.trigger_price().raw() <= stop.raw()
        })
        .map(|(index, _)| index)
        .collect();
    // The lot's average beside the stop: a stop at or over it is a break-even
    // or profit raise (PM-BRK's 1 R, lead 46 2026-10-13), whose own link names
    // the rule (`pm_reason_<code>`).
    let average = lot.state.avg_price();
    discard_rungs_noted(
        work,
        lot,
        &recaused(&leg, Cause::LadderUnderStop),
        &under_stop,
        &[("stop", stop), ("average", average)],
    )?;
    // 정민님 X10 (2026-10-13): a leg the price traded through before it
    // rested is kept while the price is still over the lot's floor — `X`, the
    // structure line frozen at the entry, or the stop without one: it goes out
    // now at its own price, marketable, and fills at the better one. Through
    // the floor it is written off, no fill invented.
    let floor = lot
        .memory
        .entry_structure_lo
        .map_or(stop.raw(), |x| x.raw().max(stop.raw()));
    let mut discard = Vec::new();
    let mut arm = None;
    for (index, rung) in lot.state.ladder().rungs().iter().enumerate() {
        if rung.kind() != RungKind::Ladder || rung.status() != RungStatus::Planned {
            continue;
        }
        let level = rung.trigger_price().raw();
        if price.raw() <= level {
            if price.raw() > floor {
                arm = Some(index);
                break;
            }
            discard.push(index);
            continue;
        }
        if (price.raw() - level).saturating_mul(BP) <= LEG_ARMING_BAND_BP.saturating_mul(level) {
            arm = Some(index);
        }
        break;
    }
    discard_rungs(work, lot, &recaused(&leg, Cause::LadderDiscard), &discard)?;
    let Some(index) = arm else {
        return Ok(());
    };
    if let Some((reason, detail)) = add_gate(lot, account, judge) {
        hold_with(work, lot, Cause::LadderLeg, reason, detail);
        return Ok(());
    }
    let intent_id = leg.id(lot);
    match emit_add(
        work,
        lot,
        &leg,
        AddRequest::Planned(index),
        AddPrefix::Lot,
        intent_id,
        Vec::new(),
    )? {
        Added::Sent(intent) => {
            lot.memory.last_hold = None;
            if x_model && let Some(ladder) = lot.memory.ladder.as_mut() {
                ladder.leg_sent_on.insert(intent, judge.context().date);
            }
        }
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, Cause::LadderLeg, reason, detail, evidence);
        }
        Added::NoBudget => {
            discard_rungs(work, lot, &recaused(&leg, Cause::LadderDiscard), &[index])?;
        }
    }
    Ok(())
}

/// STR-31 v1.15 rule 5: a ladder profile's legs live `ttl` trading days after
/// the entry's fill (`trading_days_between(fill day, today) ≥ ttl` ends them);
/// before the fill, and on a day the calendar does not know, they live.
fn profile_legs_expired(
    lot: &ManagedLot,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
    ttl: u32,
) -> Result<bool, ManageError> {
    let (Some(filled), Some(today)) = (
        lot.memory
            .first_fill_ns
            .and_then(|first| trading_date(calendar, first)),
        trading_date(calendar, now_ns),
    ) else {
        return Ok(false);
    };
    if today < filled {
        return Ok(false);
    }
    let days = trading_days_between(calendar, filled, today)
        .map_err(|error| ManageError::Calendar(error.to_string()))?;
    Ok(days.is_some_and(|days| days >= ttl))
}

/// STR-31 v1.15-b rule 5: a ladder profile's leg whose order ended
/// part-filled is done — noted once in the lot's `short_legs`
/// (`ladder_leg_partial`), never re-armed (`rearm_legs` re-arms only a leg
/// that bought nothing).
fn note_partial_legs(lot: &mut ManagedLot) {
    let Some(ladder) = lot.memory.ladder.as_mut() else {
        return;
    };
    if ladder.profile_leg_ttl_sessions.is_none() {
        return;
    }
    for rung in lot.state.ladder().rungs() {
        let filled = rung.filled_qty();
        let planned = rung.planned_qty().raw();
        if rung.kind() == RungKind::Ladder
            && rung.status() == RungStatus::Reaped
            && filled > 0
            && filled < planned
        {
            let attempts = ladder.short_legs.entry(rung.id().to_string()).or_default();
            if !attempts
                .iter()
                .any(|attempt| attempt.cause == LADDER_LEG_PARTIAL)
            {
                attempts.push(ShortLeg {
                    cause: LADDER_LEG_PARTIAL.to_owned(),
                    planned,
                    shares: filled,
                });
            }
        }
    }
}

/// The whole shares `free` pays at `limit` with their `BUY` fee reserve
/// ([`buy_fee_budget`]), fewer than `wanted` and at least one; `None` = not
/// even one (STR-31 v1.15-b rule 3).
fn affordable_shares(free: i128, limit: i128, wanted: i128, rate: Fixed) -> Option<i64> {
    if limit <= 0 || free <= 0 {
        return None;
    }
    let mut shares = (free / limit).min(wanted - 1);
    while shares >= 1 && shares * limit + buy_fee_budget(shares * limit, shares, rate) > free {
        shares -= 1;
    }
    (shares >= 1).then(|| i64::try_from(shares).ok()).flatten()
}

/// §4-1 재무장 (module doc, "Invalidation model"): every ladder leg of an
/// X-model lot whose `DAY` order **expired** unfilled is planned again at its
/// price and size (`RungRearmed`), with one PM link naming them. Expired is
/// all of: `REAPED`, nothing bought, its order `CANCELLED` with no cancel
/// this module asked for, sent on an earlier trading day, and ended at or
/// after that day's session completion — an end before it is a cancel
/// somebody made (execd's kill sweep, an operator, a drain), never re-armed.
/// This module's own withdrawal before the closing call
/// (`LEG_WINDOW_CLOSED`, module doc "Withdrawals") stands in for the expiry.
/// Only while the scenario is valid: never while an EXIT_BY_AVG is decided,
/// while the latest closing judgement saw `X` broken (a break not yet
/// confirmed over `confirm_bars`), under the lot's kill latch (the reducer
/// refuses it too), under a §7-1c warn freeze
/// ([`InstrumentGates::warn_freeze`]: new legs are frozen), once a kill
/// engaged on the lot at all (no automatic re-arm after a kill is released),
/// or once the candidate's scenario closed ([`RearmOff`]).
#[allow(clippy::too_many_arguments)]
fn rearm_legs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    facts: &[EventId],
    source_seq: u64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    note_partial_legs(lot);
    if lot.memory.x_exit.is_some()
        || lot.state.kill() == KillState::Engaged
        || lot.memory.x_confirm.is_some_and(|confirm| confirm.broken)
        || judge.instrument.warn_freeze
        // SB-50: a re-arm is a new buy; none while a buy is unknown.
        || lot.state.has_unknown_buy()
    {
        return Ok(());
    }
    let today = judge.context().date;
    let Some(ladder) = lot.memory.ladder.as_ref() else {
        return Ok(());
    };
    if ladder.rearm_off.is_some() {
        return Ok(());
    }
    let stop = lot.state.stop();
    let mut rearm = Vec::new();
    for (index, rung) in lot.state.ladder().rungs().iter().enumerate() {
        // A leg the stop in force rose to stays reaped: re-armed, it would
        // only be folded `LADDER_UNDER_STOP` ([`ladder_step`]).
        if rung.kind() != RungKind::Ladder
            || rung.status() != RungStatus::Reaped
            || rung.filled_qty() != 0
            || stop.is_some_and(|stop| rung.trigger_price().raw() <= stop.raw())
        {
            continue;
        }
        let Some(order) = rung.order() else {
            continue;
        };
        let intent = order.order_id().as_str();
        let track = lot.memory.buys.get(intent);
        let cancelled = track.is_some_and(|track| {
            track.state == Some(OrderState::Cancelled) && track.cancel_wanted.is_none()
        });
        // This lot's withdrawal before the closing call stands in for the
        // venue's expiry, whenever it ended.
        let withdrawn = track.is_some_and(|track| {
            track.state == Some(OrderState::Cancelled)
                && track.cancel_wanted == Some(CancelReason::LegWindowClosed)
        });
        let Some(sent) = ladder.leg_sent_on.get(intent).copied() else {
            continue;
        };
        let at_session_end = match (
            ladder.leg_ended_at.get(intent),
            session_interval(Timeframe::D1, calendar, sent),
        ) {
            (Some(ended), Ok(Some(session))) => *ended >= session.end_ns,
            _ => false,
        };
        if sent < today && ((cancelled && at_session_end) || withdrawn) {
            rearm.push(index);
        }
    }
    if rearm.is_empty() {
        return Ok(());
    }
    let decision = Decision {
        cause: Cause::LadderRearm,
        actor: ActionActor::Auto,
        facts: facts.to_vec(),
        class: PriorityClass::Position,
        source_seq,
        at_ns: judge.now_ns,
        account,
        context: judge.context(),
    };
    let mut numeric = Vec::with_capacity(rearm.len());
    for &index in &rearm {
        let rung = lot
            .state
            .ladder()
            .rung(index)
            .ok_or(ManageError::Internal("a re-armed rung is not in the plan"))?
            .clone();
        numeric.push(observation(
            &format!("rearm_{}", rung.id()),
            rung.trigger_price(),
        )?);
        let ordering = work.key(
            PriorityClass::Position,
            source_seq,
            format!(
                "rearm:{}:{}:{}",
                lot.lot_id.as_str(),
                rung.id(),
                judge.now_ns
            ),
        )?;
        reduce(
            lot,
            &PositionEvent::RungRearmed {
                ordering,
                tranche_idx: index,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    let (link, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// [`ManageRuntime::on_main_trigger`] for one lot: the trigger is the plan's
/// breakout branch. The main entry goes out sized against what the 1R has
/// left — every leg still live counted at its worst case — and the legs below
/// are withdrawn: a resting one asked to cancel, a planned one discarded. A
/// gate that holds the main releases the trigger instead, so a later view
/// triggers again.
fn main_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    draft: &EntryIntentDraft,
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let candidate = draft.candidate_id.clone();
    let held = if lot.memory.contradicted {
        Some((HoldReason::LotContradiction, None))
    } else if lot.state.phase() == PositionPhase::UnknownRecovery {
        Some((HoldReason::UnknownRecovery, None))
    } else if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) {
        Some((HoldReason::ExitWorking, None))
    } else {
        add_gate(lot, account, &judge)
    };
    // A paper account's lot answers the trigger for its own account only.
    let moves = moves_candidate(lot);
    if let Some((reason, detail)) = held {
        hold_with(work, lot, Cause::MainEntry, reason, detail);
        if moves {
            work.output(ManageOutput::Candidate(CandidateMove::TriggerReleased {
                candidate,
                reason: reason.code(),
            }));
        }
        return Ok(());
    }
    let Some(index) = planned(lot, &[RungKind::Main]).first().copied() else {
        return Err(ManageError::Internal(
            "a main trigger for a lot with no planned main entry",
        ));
    };
    let source_seq = draft
        .decision
        .item(StepKind::EntryPmIntent)
        .map_or(0, |item| item.ordering().source_seq);
    let decision = Decision {
        cause: Cause::MainEntry,
        actor: ActionActor::Auto,
        facts: draft.decision.market_fact_ids().to_vec(),
        class: PriorityClass::Position,
        source_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };
    // A paper account's main entry carries its lot's account suffix: the
    // Shadow account's main entry of the same trigger is the plain id.
    let intent_id = format!(
        "{}{}",
        entry_intent_id(&candidate, now),
        lot_suffix(lot.lot_id.as_str(), lot.account.account_id())
    );
    match emit_add(
        work,
        lot,
        &decision,
        AddRequest::Planned(index),
        AddPrefix::Draft(draft),
        intent_id,
        Vec::new(),
    )? {
        Added::Sent(intent_id) => {
            lot.memory.last_hold = None;
            // WP8: the main entry goes out at its trigger.
            lot.memory.trigger_entries.insert(intent_id.clone(), now);
            if let Some(memory) = lot.memory.ladder.as_mut() {
                memory.main_intent = Some(intent_id.clone());
            }
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::Ordered {
                    candidate,
                    intent_id,
                }));
            }
        }
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, Cause::MainEntry, reason, detail, evidence);
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::TriggerReleased {
                    candidate,
                    reason: reason.code(),
                }));
            }
            return Ok(());
        }
        Added::NoBudget => {
            discard_rungs(
                work,
                lot,
                &recaused(&decision, Cause::LadderDiscard),
                &[index],
            )?;
            if moves {
                work.output(ManageOutput::Candidate(CandidateMove::TriggerReleased {
                    candidate,
                    reason: MAIN_NO_BUDGET,
                }));
            }
            return Ok(());
        }
    }
    // §4-1 "본진입(트리거 확인) 뒤에도 남은 leg 는 유지한다(총 1R 안)": an
    // X-model plan was sized for every tranche at once, so the legs stay.
    if work.package(lot)?.invalidation.is_some() {
        return Ok(());
    }
    let resting: Vec<String> = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Ladder && rung.status() == RungStatus::Working)
        .filter_map(|rung| {
            rung.order()
                .map(|order| order.order_id().as_str().to_owned())
        })
        .collect();
    for intent in resting {
        want_cancel(work, lot, &intent, CancelReason::MainWithdrawsLegs)?;
    }
    let legs = planned(lot, &[RungKind::Ladder]);
    discard_rungs(work, lot, &recaused(&decision, Cause::LadderDiscard), &legs)
}

/// [`ManageRuntime::on_candidate_closed`] for one starter lot: every planned
/// rung is written off — the plan's scenario is over — and, when the
/// scenario was invalidated, the lot leaves at the market under the
/// discretionary gates; a gate that holds the exit keeps it wanted, and the
/// lot's next price tries again ([`retry_invalidation_exit`]).
#[allow(clippy::too_many_arguments)]
fn candidate_closed_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    invalidated: bool,
    evidence: &[EventId],
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    // §4-1: no scenario, no re-arm — a leg its `DAY` ended stays written off,
    // whatever closed the scenario.
    if work.package(lot)?.invalidation.is_some()
        && let Some(ladder) = lot.memory.ladder.as_mut()
        && ladder.rearm_off.is_none()
    {
        ladder.rearm_off = Some(RearmOff::ScenarioClosed);
    }
    if !lot.memory.contradicted && lot.state.phase() != PositionPhase::UnknownRecovery {
        let decision = Decision {
            cause: Cause::LadderDiscard,
            actor: ActionActor::Auto,
            facts: evidence.to_vec(),
            class: PriorityClass::Position,
            source_seq: 0,
            at_ns: now,
            account,
            context: judge.context(),
        };
        let rungs = planned(lot, &[RungKind::Main, RungKind::Ladder]);
        discard_rungs(work, lot, &decision, &rungs)?;
    }
    // A decided EXIT_BY_AVG already owns the lot's way out.
    if invalidated && lot.memory.x_exit.is_none() {
        if let Some(memory) = lot.memory.ladder.as_mut() {
            memory.exit_wanted = true;
        }
        retry_invalidation_exit(work, lot, &judge, account, evidence)?;
    }
    Ok(())
}

/// The invalidation exit of a starter lot whose scenario ended invalidated
/// (`STRATEGY.md` §5-2 "스타터 후 시나리오가 무효화되면 스타터도 … 청산"),
/// under the discretionary gates; held, it stays wanted. A lot that holds no
/// share yet only withdraws its working buys.
fn retry_invalidation_exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    facts: &[EventId],
) -> Result<(), ManageError> {
    if !lot
        .memory
        .ladder
        .as_ref()
        .is_some_and(|memory| memory.exit_wanted)
    {
        return Ok(());
    }
    if lot.state.phase().is_terminal() || lot.state.phase() == PositionPhase::Exiting {
        if let Some(memory) = lot.memory.ladder.as_mut() {
            memory.exit_wanted = false;
        }
        return Ok(());
    }
    let cause = Cause::ThesisInvalidated;
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let held = judge
        .hold(Action::Discretionary, true)
        .or_else(|| work.sell_working(lot).then_some(HoldReason::ExitWorking));
    if let Some(reason) = held {
        hold(work, lot, cause, reason);
        return Ok(());
    }
    if lot.state.qty().raw() > 0 && ledger_check(work, lot, account, cause) < lot.state.qty().raw()
    {
        return Ok(());
    }
    lot.memory.last_hold = None;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: facts.to_vec(),
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: judge.now_ns,
        account,
        context: judge.context(),
    };
    let ordering = work.key(
        PriorityClass::Position,
        0,
        format!("invalidated:{}:{}", lot.lot_id.as_str(), judge.now_ns),
    )?;
    let transition = reduce(
        lot,
        &PositionEvent::ExitRequested {
            ordering,
            reason: ExitReason::ThesisInvalidated,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    if let Some(memory) = lot.memory.ladder.as_mut() {
        memory.exit_wanted = false;
    }
    absorb(work, lot, &decision, &transition)
}

/// STR-31 v1.15-b (lead 46): a ladder profile lot holding no share yet whose
/// leg-1 order still works is asked to cancel it while the T4 entry hold
/// presses (`ENTRY_HOLD_WITHDRAWN`) — a cancel adds no risk. `true` = asked.
fn withdraw_held_entry(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    pressed: bool,
) -> Result<bool, ManageError> {
    let profile = lot
        .memory
        .ladder
        .as_ref()
        .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some());
    if !pressed || !profile || lot.state.qty().raw() > 0 {
        return Ok(false);
    }
    let Some(order) = lot
        .state
        .entry()
        .filter(|entry| entry.status().is_open())
        .map(|entry| entry.order_id().as_str().to_owned())
    else {
        return Ok(false);
    };
    want_cancel(work, lot, &order, CancelReason::EntryHoldWithdrawn)?;
    Ok(true)
}

/// [`ladder_step`] on one mark, under the mark's session.
fn ladder_mark_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if lot.state.phase().is_terminal() {
        return Ok(());
    }
    // LIVE-12: a print of the old basis is read for nothing on the new one.
    if before_rebase(lot, mark.fact.occurred_at_ns) {
        return Ok(());
    }
    if lot.memory.x_exit.is_some() {
        let now = at.decision_at_ns();
        let account = gates_of(gates, lot)?;
        let judge = Judge::new(gates, account, lot, mark.session, now, calendar);
        let facts = vec![fact_event_id(mark.fact).map_err(tape_error)?];
        return retry_x_exit(work, lot, &judge, account, mark, &facts);
    }
    // LIVE-12 3b: while this session's prices are suspected of a capital action the
    // lot has not taken (`mark_step` just judged this one), no leg and no add.
    if lot.memory.ca_suspect_since.is_some() {
        return Ok(());
    }
    if actionable(mark.fact.quality) && mark.price.scale() == lot.state.avg_price().scale() {
        withdraw_losing_add(work, lot, mark.price)?;
    }
    if lot.memory.ladder.is_none() {
        return Ok(());
    }
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, mark.session, now, calendar);
    if withdraw_held_entry(work, lot, judge.instrument.entry_hold)? {
        return Ok(());
    }
    let facts = vec![fact_event_id(mark.fact).map_err(tape_error)?];
    ladder_step(
        work,
        lot,
        mark.price,
        mark.fact.quality,
        &facts,
        mark.delivery_seq,
        &judge,
        account,
        calendar,
    )
}

// ── ⑥.5 pyramiding ───────────────────────────────────────────────────────────

/// One bar's ⑥.5 proposal and what the decision read.
struct PyramidBar<'a> {
    close: Price,
    swing_low: Option<Price>,
    quality: Quality,
    read: &'a [EventId],
    source_seq: u64,
    now: i64,
    forecast: Forecast,
    qty: Qty,
    limit: Price,
    /// A `SWING_PM_V4` structural add (`STRATEGY.md` §7-1b): the lot's stop is
    /// at or above its average already, so the add's stop must clear its own
    /// price, not the new average.
    structural: bool,
    /// A playbook lot's add trigger (STR-32 WP6), stated on the add's link as
    /// `pm_add_<trigger>` = 1 — the code lower-cased, its `PM_ADD_` once (`pm_add_zone_breakout`,
    /// CODEMAP A5); `None` for a §7-1b or ⑥.5 add.
    trigger: Option<&'static str>,
}

/// ⑥.5 on one closed bar (module doc, "Pyramiding"): the lattice proposed an
/// add; it goes out only through the gates an entry passes, after the plan's
/// unfilled rungs are withdrawn, and as a `LIMIT` `BUY` the reducer records
/// as a `PYRAMID` rung.
fn pyramid_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    add: &PyramidBar<'_>,
) -> Result<(), ManageError> {
    let cause = Cause::Rule(Rule::Pyramid);
    if !judge.session_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    if !actionable(add.quality) {
        hold(work, lot, cause, HoldReason::DataNotActionable);
        return Ok(());
    }
    // The bar's price reaches the reducer first: the clock, and the mark the
    // add's in-profit check reads.
    feed_price(
        work,
        lot,
        add.now,
        add.source_seq,
        add.close,
        add.swing_low,
        add.quality,
        add.read,
        &HoldPolicy,
    )?;
    if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) {
        return Ok(());
    }
    if let Some((reason, detail)) = pyramid_gate(work, lot, judge, account, add)? {
        hold_with(work, lot, cause, reason, detail);
        return Ok(());
    }
    // 정민님 X6: a ladder profile lot's adds are held to the profile's
    // instrument cap (C3 30 %), every other lot's to the account's (§6 30 %).
    let profile_lot = lot
        .memory
        .ladder
        .as_ref()
        .is_some_and(|ladder| ladder.profile_leg_ttl_sessions.is_some());
    let cap_ppm = if profile_lot {
        work.package(lot)?
            .ladder
            .and_then(|spec| spec.profile_notional_cap_ppm)
            .or(account.per_instrument_cap_ppm)
    } else {
        account.per_instrument_cap_ppm
    };
    let SizedAdd {
        qty,
        projected_stop,
        adv_cap_qty,
    } = match pyramid_size(lot, judge, account, add, cap_ppm)? {
        Ok(sized) => sized,
        Err((reason, detail)) => {
            hold_with(work, lot, cause, reason, Some(detail));
            return Ok(());
        }
    };
    if let Some((detail, evidence)) = cash_short(work, lot, account, qty, add.limit)? {
        hold_evidenced(
            work,
            lot,
            cause,
            HoldReason::CashShort,
            Some(detail),
            evidence,
        );
        return Ok(());
    }
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: add.read.to_vec(),
        class: PriorityClass::Position,
        source_seq: add.source_seq,
        at_ns: add.now,
        account,
        context: judge.context(),
    };
    // §7-1 "피라미딩 arm 시 미체결 사다리 leg 를 먼저 전량 회수": the plan's
    // unfilled rungs leave before the add — a planned one written off, a
    // resting one (and an entry still working) asked to cancel.
    if withdraw_plan(work, lot, &decision)? {
        hold(work, lot, cause, HoldReason::PlanWithdrawing);
        return Ok(());
    }
    let rung = RungId::new(format!(
        "pyramid{}",
        lot.state
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.kind() == RungKind::Pyramid)
            .count()
            + 1
    ))?;
    let mut evidence = vec![
        observation("forecast_score", fixed_statistic(add.forecast.score)?)?,
        observation(
            "forecast_axes",
            Fixed::new(i64::from(add.forecast.axes), 0)?,
        )?,
        // What the stop becomes if the whole add fills at its limit; a part
        // fill or a cancel leaves it where its fills put it — the `stop_after`
        // of each fill's `POSITION_MUTATION` link is the stop it did leave.
        observation("projected_stop_full_fill", projected_stop)?,
        // The participation clip as an entry states it (`plan.rs`
        // `CAPITAL_DECISION`): its share cap, or that ADV is unknown and the
        // add was not clipped (NOT_READY: the runner has no ADV source).
        match adv_cap_qty {
            Some(cap) => observation("adv_cap_qty", Fixed::new(cap, 0)?)?,
            None => observation("adv_absent", Fixed::new(1, 0)?)?,
        },
    ];
    if let Some(code) = add.trigger {
        evidence.push(
            NumericObservation::new(
                format!(
                    "pm_add_{}",
                    code.strip_prefix("PM_ADD_")
                        .unwrap_or(code)
                        .to_ascii_lowercase()
                ),
                1,
                0,
            )
            .map_err(tape_error)?,
        );
    }
    match judge.instrument.book {
        // A replay plans without a book: the spread passed unobserved.
        None => evidence.push(observation("spread_unobserved", Fixed::new(1, 0)?)?),
        // 정민님 결정 h (2026-10-13): the entry spread (50 bp of the mid) is
        // recorded on the add — its width in bp of the mid, floored, and
        // whether it is over the cap — never a hold.
        Some(book) => {
            let (bid, ask) = (i128::from(book.bid().raw()), i128::from(book.ask().raw()));
            let spread_bp = (2 * i128::from(BP) * (ask - bid)).div_euclid(ask + bid);
            evidence.push(NumericObservation::new("spread_bp", spread_bp, 0).map_err(tape_error)?);
            evidence.push(observation(
                "spread_above_cap",
                Fixed::new(i64::from(spread_refusal(Some(book)).is_some()), 0)?,
            )?);
        }
    }
    let intent_id = decision.id(lot);
    match emit_add(
        work,
        lot,
        &decision,
        AddRequest::Pyramid {
            rung,
            limit: add.limit,
            qty,
        },
        AddPrefix::Lot,
        intent_id,
        evidence,
    )? {
        Added::Sent(_) => lot.memory.last_hold = None,
        Added::Held(reason, detail, evidence) => {
            hold_evidenced(work, lot, cause, reason, detail, evidence);
        }
        Added::NoBudget => {
            return Err(ManageError::Internal(
                "a pyramid add is not sized against the 1R headroom",
            ));
        }
    }
    Ok(())
}

/// The gates a pyramid add stops at before it is sized: a sell working on the
/// instrument (no buy beside a sell, as the Python's working-order gate), the
/// new-risk gates every add passes ([`add_gate`]: kill, pause, clock, drain,
/// A11, stale truth, a market ≥ 15 min old, an unusable quote, the VI hold),
/// the entry's
/// session (`REGULAR`) and quote gates (`plan.rs` gate 3), and one add at a
/// time. The spread is recorded on the add's link, never a hold (정민님 결정 h,
/// 2026-10-13: `spread_bp`, `spread_above_cap`).
fn pyramid_gate(
    work: &Work<'_>,
    lot: &ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    add: &PyramidBar<'_>,
) -> Result<Option<(HoldReason, Option<String>)>, ManageError> {
    if work.sell_working(lot) {
        return Ok(Some((HoldReason::ExitWorking, None)));
    }
    // The regular session's last minute holds it in `add_gate` ([`LAST_MINUTE`]).
    if let Some(held) = add_gate(lot, account, judge) {
        return Ok(Some(held));
    }
    match judge.instrument.book {
        None if !account.unquoted_adds => {
            return Ok(Some((
                HoldReason::QuoteUnusable,
                Some("no top of book to judge the add's quote by".to_owned()),
            )));
        }
        None => {}
        // 정민님 결정 h (2026-10-13): the spread is recorded, not a hold.
        Some(_) if judge.instrument.quote != QuoteState::Usable => {
            return Ok(Some((HoldReason::QuoteUnusable, None)));
        }
        Some(_) => {}
    }
    let book = lot
        .state
        .pyramid_book()
        .ok_or_else(|| lot.contract("a pyramid proposed for a lot without an entry order"))?;
    if book.add_live {
        return Ok(Some((HoldReason::AddLive, None)));
    }
    // An add is new risk: its limit off the account's money scale holds it,
    // and freezes nothing (module doc, "Pyramiding").
    if add.limit.scale() != account.money_scale {
        return Ok(Some((
            HoldReason::AddRefused,
            Some(format!(
                "the add's limit is at scale {}, the account's money at {}",
                add.limit.scale(),
                account.money_scale
            )),
        )));
    }
    Ok(None)
}

/// A pyramid add's shares and the stop they bring, or the hold that keeps it.
type Sized = Result<SizedAdd, (HoldReason, String)>;

/// A pyramid add sized by the entry caps.
struct SizedAdd {
    qty: Qty,
    /// The stop the add brings **if the whole order fills at its limit**.
    projected_stop: Price,
    /// The 1 % ADV clip in shares; `None` = ADV unknown, not clipped
    /// (`adv_absent` on the tape, as for an entry).
    adv_cap_qty: Option<i64>,
}

/// The lattice's add, held to the entry sizing caps (`plan.rs` "Sizing"):
/// 1 % of ADV when known (absent: not clipped, as an entry), and the
/// per-instrument notional cap `cap_ppm` over what the instrument already
/// commits — the account's, or a ladder profile lot's own profile cap
/// (정민님 X6). A cut add is judged again by the §7-1 stop rule — its stop
/// below its new average — and the reducer judges it once more.
fn pyramid_size(
    lot: &ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    add: &PyramidBar<'_>,
    cap_ppm: Option<u32>,
) -> Result<Sized, ManageError> {
    let limit = i128::from(add.limit.raw());
    let mut qty = i128::from(add.qty.raw());
    let mut adv_cap_qty = None;
    if let Some(adv) = judge.instrument.adv_turnover {
        let cap = i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / i128::from(BP);
        adv_cap_qty = Some(i64::try_from(cap / limit).map_err(|_| DomainError::NumericOverflow)?);
        qty = qty.min(cap / limit);
        if qty < 1 {
            return Ok(Err((
                HoldReason::Liquidity,
                format!(
                    "{ADV_PARTICIPATION_BP} bp of ADV {} is {cap}, below one share at {limit}",
                    adv.raw()
                ),
            )));
        }
    }
    let (Some(base), Some(ppm)) = (account.capital_base, cap_ppm) else {
        return Ok(Err((
            HoldReason::NotionalCap,
            "the capital base or the per-instrument cap is unknown".to_owned(),
        )));
    };
    let cap = i128::from(base.raw()) * i128::from(ppm) / i128::from(PPM);
    let held = account
        .exposure_by_instrument
        .get(lot.instrument())
        .map_or(0, |money| i128::from(money.raw()));
    qty = qty.min((cap - held).max(0) / limit);
    if qty < 1 {
        return Ok(Err((
            HoldReason::NotionalCap,
            format!(
                "the notional cap {ppm} ppm of {} is {cap}, {held} held",
                base.raw()
            ),
        )));
    }
    // The stop the add brings at the size it goes out at: the reducer's own
    // `max(stop, tick_ceil(ceil((cost' − 1R) / qty')))`, and it must clear the
    // new average.
    let qty_open = i128::from(lot.state.qty().raw());
    let new_qty = qty_open + qty;
    let new_cost = i128::from(lot.state.cost_basis().raw()) + qty * limit;
    let stop = lot
        .state
        .stop()
        .ok_or_else(|| lot.contract("a SWING lot without a stop"))?;
    let mut required = (new_cost - i128::from(lot.state.initial_risk_1r().raw()) + new_qty - 1)
        .div_euclid(new_qty);
    if required > 0 {
        let exact = Price::new(
            i64::try_from(required).map_err(|_| DomainError::NumericOverflow)?,
            add.limit.scale(),
        )?;
        required = i128::from(
            stock_data::tick::round_to_market_tick(lot.market(), exact, RoundMode::Up)
                .map_err(|_| ManageError::Internal("a stop the tick grid refuses"))?
                .raw(),
        );
    }
    let projected = required.max(i128::from(stop.raw()));
    let refused = if add.structural {
        projected >= limit
    } else {
        new_cost <= i128::from(stop.raw()) * new_qty || projected * new_qty >= new_cost
    };
    if refused {
        return Ok(Err((
            HoldReason::NotionalCap,
            format!("the capped add of {qty} leaves no stop below the new average"),
        )));
    }
    let qty = i64::try_from(qty).map_err(|_| DomainError::NumericOverflow)?;
    let projected = i64::try_from(projected).map_err(|_| DomainError::NumericOverflow)?;
    Ok(Ok(SizedAdd {
        qty: Qty::new(qty, 0)?,
        projected_stop: Price::new(projected, add.limit.scale())?,
        adv_cap_qty,
    }))
}

/// Whether the account's free cash after the call's earlier buys holds `qty`
/// at `limit` with its fee budget; `Some` = it does not, and why. Judged
/// before the plan is withdrawn, so an add the cash cannot pay for withdraws
/// nothing ([`emit_add`] judges it again).
fn cash_short(
    work: &Work<'_>,
    lot: &ManagedLot,
    account: &AccountGates,
    qty: Qty,
    limit: Price,
) -> Result<Option<(String, HoldEvidence)>, ManageError> {
    let (Some(cash), Some(rate)) = (account.cash_available, account.buy_commission) else {
        return Ok(Some((
            "free cash or the fee schedule is unknown".to_owned(),
            HoldEvidence::default(),
        )));
    };
    if cash.scale() != account.money_scale {
        return Err(ManageError::ScaleMismatch(format!(
            "{}: the free cash is off the account's money scale {}",
            lot.position_id, account.money_scale
        )));
    }
    let notional = i128::from(qty.raw()) * i128::from(limit.raw());
    let amount = notional + buy_fee_budget(notional, i128::from(qty.raw()), rate);
    let spent = work
        .cash_spent
        .get(lot.account.account_id())
        .copied()
        .unwrap_or(0);
    let free = i128::from(cash.raw()) - i128::from(spent);
    if amount <= free {
        return Ok(None);
    }
    Ok(Some((
        format!("the add needs {amount} with {free} free after this call's buys"),
        HoldEvidence {
            amounts: vec![
                ("needed", money_of(amount, account.money_scale)?),
                ("free", money_of(free, account.money_scale)?),
            ],
            ..HoldEvidence::default()
        },
    )))
}

/// An amount the cash checks computed in `i128`, as money at `scale`.
fn money_of(raw: i128, scale: u8) -> Result<Money, ManageError> {
    Ok(Money::new(
        i64::try_from(raw).map_err(|_| DomainError::NumericOverflow)?,
        scale,
    )?)
}

/// Withdraws the plan's unfilled rungs before an add: every `PLANNED` main
/// entry and ladder leg written off, every resting one and a still-working
/// entry asked to cancel. `true` = something is still live and the add waits
/// for the venue's answer.
fn withdraw_plan(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
) -> Result<bool, ManageError> {
    let planned = planned(lot, &[RungKind::Main, RungKind::Ladder]);
    discard_rungs(
        work,
        lot,
        &recaused(decision, Cause::LadderDiscard),
        &planned,
    )?;
    let mut live: Vec<String> = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| matches!(rung.kind(), RungKind::Main | RungKind::Ladder))
        .filter(|rung| rung.status().is_open())
        .filter_map(|rung| {
            rung.order()
                .map(|order| order.order_id().as_str().to_owned())
        })
        .collect();
    if lot.state.entry_is_live() {
        live.push(lot.memory.entry.intent_id.clone());
    }
    for intent in &live {
        want_cancel(work, lot, intent, CancelReason::PyramidWithdrawsPlan)?;
    }
    Ok(lot.state.pyramid_book().is_some_and(|book| book.plan_live))
}

/// Whether a ⑥.5 add may go out at `now`: the calendar's session is
/// `REGULAR` now and still [`ADD_CLOSE_LEAD_NS`] later.
fn add_window_open(calendar: &dyn MarketCalendar, now: i64) -> bool {
    let regular = |at: i64| calendar.session_state(at).ok() == Some(SessionState::Regular);
    regular(now) && now.checked_add(ADD_CLOSE_LEAD_NS).is_some_and(regular)
}

/// The X-3 hold (`vi.rs` [`vi_hold`]) as an add's hold: `VI_ACTIVE` in a call
/// or its 60 s resume hold, `VI_UNKNOWN` without a known state.
fn vi_add_hold(vi: ViState, now: i64) -> Option<(HoldReason, Option<String>)> {
    vi_hold(vi, now).map(|hold| {
        let reason = match hold {
            ViHold::Active | ViHold::Resuming { .. } => HoldReason::ViActive,
            ViHold::Unknown(_) => HoldReason::ViUnknown,
        };
        (reason, Some(hold.condition(now)))
    })
}

/// The working adds of a lot asked to cancel under `reason`.
fn withdraw_working_adds(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    reason: CancelReason,
) -> Result<(), ManageError> {
    let working: Vec<String> = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Pyramid && rung.status() == RungStatus::Working)
        .filter_map(|rung| {
            rung.order()
                .map(|order| order.order_id().as_str().to_owned())
        })
        .collect();
    for intent in &working {
        want_cancel(work, lot, intent, reason)?;
    }
    Ok(())
}

/// A working add whose price fell to or below the lot's average is asked to
/// cancel (`STRATEGY.md` §7-1 "손실 중 추가 구조적 불가" holds while it rests).
fn withdraw_losing_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    price: Price,
) -> Result<(), ManageError> {
    if lot.state.phase().is_terminal() || price.raw() > lot.state.avg_price().raw() {
        return Ok(());
    }
    withdraw_working_adds(work, lot, CancelReason::AddOutOfProfit)
}

/// The resting buys of `lot` the clock withdraws now, each with its reason
/// (module doc, "Withdrawals"): the lot's own entry and the main entry before
/// the closing call auction or in a VI call in force, a working ⑥.5 add
/// before the closing call or while the VI state is not clear, and every
/// working rung — a ladder leg, the main entry, a ⑥.5 add — under a §7-1c
/// warn filing.
fn resting_withdrawals(
    lot: &ManagedLot,
    instrument: &InstrumentGates,
    window: bool,
    now: i64,
) -> Vec<(String, CancelReason)> {
    let vi_held = vi_hold(instrument.vi, now).is_some();
    // An entry leaves for a call that would fill it: the closing call (C2),
    // a VI in force (C3) — not the resume minute nor an unknown state, which
    // hold new sends only.
    let entry_reason = if !window {
        Some(CancelReason::EntryWindowClosed)
    } else if matches!(instrument.vi, ViState::Active) {
        Some(CancelReason::EntryViHalt)
    } else {
        None
    };
    // WP8: a trigger entry still unfilled its window after it went out.
    let unfilled = |intent: &str| {
        lot.memory
            .trigger_entries
            .get(intent)
            .is_some_and(|sent| now.saturating_sub(*sent) >= ENTRY_UNFILLED_CANCEL_NS)
            .then_some(CancelReason::EntryUnfilledCancelled)
    };
    let entry = lot
        .state
        .entry()
        .filter(|entry| entry.status() == RungStatus::Working)
        .and_then(|entry| {
            let intent = entry.order_id().as_str().to_owned();
            entry_reason
                .or_else(|| unfilled(&intent))
                .map(|reason| (intent, reason))
        });
    let rungs = lot
        .state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.status() == RungStatus::Working)
        .filter_map(|rung| {
            let reason = match rung.kind() {
                _ if instrument.warn_freeze => CancelReason::DisclosureWarnFreeze,
                RungKind::Pyramid if !window => CancelReason::AddWindowClosed,
                RungKind::Pyramid if vi_held => CancelReason::AddViHalt,
                RungKind::Main => entry_reason.or_else(|| {
                    rung.order()
                        .and_then(|order| unfilled(order.order_id().as_str()))
                })?,
                RungKind::Ladder if !window => CancelReason::LegWindowClosed,
                _ => return None,
            };
            rung.order()
                .map(|order| (order.order_id().as_str().to_owned(), reason))
        });
    entry.into_iter().chain(rungs).collect()
}

/// Asks each of `orders` of `lot` to cancel under its reason.
fn withdraw(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    orders: &[(String, CancelReason)],
) -> Result<(), ManageError> {
    for (intent, reason) in orders {
        want_cancel(work, lot, intent, *reason)?;
    }
    Ok(())
}

/// A statistic as a tape number: six decimals, rounded half away from zero.
fn fixed_statistic(value: f64) -> Result<Fixed, ManageError> {
    let scaled = (value * 1_000_000.0).round();
    if !scaled.is_finite() || scaled.abs() >= 9.0e15 {
        return Err(ManageError::Internal(
            "a forecast score outside the tape's range",
        ));
    }
    #[allow(clippy::cast_possible_truncation)]
    let raw = scaled as i64;
    Ok(Fixed::new(raw, 6)?)
}

/// After a fact moved the lot's books: the shares its adds hold grew, so the
/// management R re-anchors at the stop those fills left (module doc,
/// "Pyramiding"; the Python `_grow_pyramid_position`).
fn note_risk_anchor(lot: &mut ManagedLot, pyramided_before: i64) {
    let after = pyramided(&lot.state);
    if after <= pyramided_before {
        return;
    }
    if let Some(stop) = lot.state.stop()
        && stop.raw() < lot.state.avg_price().raw()
    {
        lot.memory.risk_anchor = Some(stop);
    }
}

/// Shares the lot's adds have bought.
fn pyramided(state: &PositionState) -> i64 {
    state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.kind() == RungKind::Pyramid)
        .map(LadderRung::filled_qty)
        .sum()
}

// ── kill and human commands ──────────────────────────────────────────────────

/// The kill switch for one lot: the reducer's latch and the cancels it asks
/// for — the lot frozen alone when its books refuse the event ([`contained`]).
/// A frozen lot's books take nothing but truth, yet its working buys still
/// stop, whether it was frozen before this kill or by it: their cancel needs
/// no book, only the venue's record of each order. The reducer's latch
/// follows once a reconciliation lifts the freeze.
fn kill_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    engaged: bool,
    now: i64,
    what: &str,
    reason: CancelReason,
) -> Result<(), ManageError> {
    // §4-1: a kill ends re-arming for good — the legs it withdrew, and any
    // that expired around it, wait for a new decision, not the release.
    // (A package lookup never fails a kill: the cancels below still go out.)
    if engaged
        && work
            .package(lot)
            .is_ok_and(|package| package.invalidation.is_some())
        && let Some(ladder) = lot.memory.ladder.as_mut()
        && ladder.rearm_off.is_none()
    {
        ladder.rearm_off = Some(RearmOff::Kill);
    }
    if !lot.memory.contradicted {
        contained(work, lot, Cause::Kill, what, |work, lot| {
            let ordering = work.key(PriorityClass::Safety, 0, format!("kill:{engaged}@{now}"))?;
            let transition = reduce(
                lot,
                &PositionEvent::Kill { ordering, engaged },
                Quality::Healthy,
                &HoldPolicy,
            )?;
            reap(work, lot, &transition, reason)
        })?;
    }
    if engaged && lot.memory.contradicted {
        let working: Vec<String> = lot
            .memory
            .buys
            .iter()
            .filter(|(_, track)| track.working())
            .map(|(intent_id, _)| intent_id.clone())
            .collect();
        for intent_id in working {
            want_cancel(work, lot, &intent_id, reason)?;
        }
    }
    Ok(())
}

/// A human command for the lot's whole quantity or more protects it; one for
/// less reduces it.
fn protect_cause(request: &ProtectRequest, lot: &ManagedLot) -> Cause {
    if request.quantity.raw() >= lot.state.qty().raw() {
        Cause::HumanProtect
    } else {
        Cause::HumanReduce
    }
}

#[allow(clippy::too_many_arguments)]
fn protect_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &ProtectRequest,
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let now = at.decision_at_ns();
    if now > request.expires_at_ns
        || lot
            .memory
            .protect_commands
            .contains_key(&request.command_id)
        || lot.state.phase().is_terminal()
    {
        return Ok(());
    }
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let cause = protect_cause(request, lot);
    let full = cause == Cause::HumanProtect;
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if !judge.matching_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::Exiting {
        // The lot is already leaving under a full exit: the command is
        // answered by that sell, for as long as it works.
        let leaving = lot
            .memory
            .exits
            .iter()
            .find(|(_, ticket)| {
                ticket.order.working()
                    && matches!(ticket.registered, Purpose::Exit | Purpose::ProtectiveExit)
            })
            .map(|(intent_id, _)| intent_id.clone());
        if let Some(intent_id) = leaving {
            lot.memory
                .protect_commands
                .insert(request.command_id.clone(), intent_id);
        }
        return Ok(());
    }
    if work.sell_working(lot) {
        cancel_first(work, lot)?;
        hold(work, lot, cause, HoldReason::ExitWorking);
        return Ok(());
    }
    let context = judge.context();
    if let Some(refusal) = backoff_holds(lot, &context, now) {
        hold_with(work, lot, cause, HoldReason::ReissueBackoff, Some(refusal));
        return Ok(());
    }
    // A lot that holds shares sells what the durable ledger lets it; one that
    // holds none only withdraws its working buys.
    if lot.state.qty().raw() > 0 && ledger_check(work, lot, account, cause) <= 0 {
        return Ok(());
    }
    lot.memory.last_hold = None;
    let decision = Decision {
        cause,
        actor: ActionActor::Human,
        facts: Vec::new(),
        class: PriorityClass::Safety,
        source_seq: 0,
        at_ns: now,
        account,
        context,
    };
    let answered_by = decision.id(lot);
    if full {
        let ordering = work.key(
            PriorityClass::Safety,
            0,
            format!("protect:{}", request.command_id),
        )?;
        let transition = reduce(
            lot,
            &PositionEvent::ExitRequested {
                ordering,
                reason: ExitReason::Protective,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
        absorb(work, lot, &decision, &transition)?;
    } else {
        emit_exit(
            work,
            lot,
            &decision,
            &Sell {
                qty: request.quantity,
                limit: None,
                purpose: Purpose::ProtectiveExit,
                registered: Purpose::Reduce,
                stop_to: None,
            },
        )?;
    }
    // The command is answered by the sell it issued — or, for a lot with no
    // share, by the withdrawal alone. A sell that ends unfilled opens it
    // again (`exit_cancelled`).
    let answer = if lot.memory.exits.contains_key(&answered_by) {
        answered_by
    } else {
        String::new()
    };
    lot.memory
        .protect_commands
        .insert(request.command_id.clone(), answer);
    Ok(())
}

/// [`ManageRuntime::on_disclosure`] for one lot: the protective column of the
/// gates (module doc, "Gates"), then `ExitRequested{PROTECTIVE}` — whose sell
/// the durable ledger cuts — under an `AUTO` decision that names the filing.
#[allow(clippy::too_many_arguments)]
fn disclosure_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    exit: &DisclosureExit,
    session: Option<SessionState>,
    gates: &ManageGates,
    at: Pit4,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(gates, account, lot, session, now, calendar);
    let cause = Cause::AdverseDisclosure;
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if !judge.matching_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    if work.sell_working(lot) {
        cancel_first(work, lot)?;
        hold(work, lot, cause, HoldReason::ExitWorking);
        return Ok(());
    }
    let context = judge.context();
    if let Some(refusal) = backoff_holds(lot, &context, now) {
        hold_with(work, lot, cause, HoldReason::ReissueBackoff, Some(refusal));
        return Ok(());
    }
    if ledger_check(work, lot, account, cause) <= 0 {
        return Ok(());
    }
    lot.memory.last_hold = None;
    let fact =
        EventId::new(format!("disclosure:{}:{}", exit.source, exit.filing)).map_err(tape_error)?;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: vec![fact],
        class: PriorityClass::Safety,
        source_seq: 0,
        at_ns: now,
        account,
        context,
    };
    let ordering = work.key(
        PriorityClass::Safety,
        0,
        format!("disclosure:{}:{}", lot.lot_id.as_str(), exit.filing),
    )?;
    let transition = reduce(
        lot,
        &PositionEvent::ExitRequested {
            ordering,
            reason: ExitReason::Protective,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    absorb(work, lot, &decision, &transition)
}

// ── early exits (§7-1 조기청산 ① · ③) ───────────────────────────────────────

/// One §7-1 early exit about to be judged: the rule, the price it read and
/// the facts behind it.
struct EarlyExit<'a> {
    cause: Cause,
    /// The reducer's reason; every one of them sells as a discretionary exit.
    reason: ExitReason,
    price: Price,
    swing_low: Option<Price>,
    quality: Quality,
    facts: &'a [EventId],
    source_seq: u64,
}

/// A §7-1 early exit (module doc, "Early exits"): the whole lot, a
/// discretionary `MARKET` sell (`ExitRequested` with the exit's reason), under
/// the discretionary column of the gates — never the gates of new risk. Held, the
/// price still reaches the reducer under [`HoldPolicy`] where an order could
/// have gone, as a held lattice exit's does. A lot that holds nothing yet only
/// withdraws its working buys: a cancel adds no risk, so no order gate holds
/// it.
fn early_exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    exit: &EarlyExit<'_>,
) -> Result<(), ManageError> {
    let now = judge.now_ns;
    let cause = exit.cause;
    let holding = lot.state.qty().raw() > 0;
    // A protective early exit (the failed breakout) takes the protective column of the
    // gates; every other one the discretionary column.
    let action = if exit.reason == ExitReason::Protective {
        Action::Protective
    } else {
        Action::Discretionary
    };
    if holding {
        let held = judge
            .hold(action, actionable(exit.quality))
            .or_else(|| work.sell_working(lot).then_some(HoldReason::ExitWorking));
        if let Some(reason) = held {
            hold(work, lot, cause, reason);
            if judge.matching_ok && (reason != HoldReason::DataNotActionable || arms(exit.quality))
            {
                feed_price(
                    work,
                    lot,
                    now,
                    exit.source_seq,
                    exit.price,
                    exit.swing_low,
                    exit.quality,
                    exit.facts,
                    &HoldPolicy,
                )?;
            }
            return Ok(());
        }
        let short = ledger_check(work, lot, account, cause) < lot.state.qty().raw();
        feed_price(
            work,
            lot,
            now,
            exit.source_seq,
            exit.price,
            exit.swing_low,
            exit.quality,
            exit.facts,
            &HoldPolicy,
        )?;
        if short {
            return Ok(());
        }
    } else if !judge.matching_ok {
        hold(work, lot, cause, HoldReason::SessionClosed);
        return Ok(());
    }
    lot.memory.last_hold = None;
    let decision = Decision {
        cause,
        actor: ActionActor::Auto,
        facts: exit.facts.to_vec(),
        class: PriorityClass::Position,
        source_seq: exit.source_seq,
        at_ns: now,
        account,
        context: judge.context(),
    };
    let ordering = work.key(
        PriorityClass::Position,
        exit.source_seq,
        format!("{}:{}:{now}", cause.code(), lot.lot_id.as_str()),
    )?;
    let transition = reduce(
        lot,
        &PositionEvent::ExitRequested {
            ordering,
            reason: exit.reason,
        },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    absorb(work, lot, &decision, &transition)
}

/// Minutes before the US regular session's completion at which a §4-1
/// X-model lot's close is judged — once, a fixed instant: `STRATEGY.md` §4-1
/// "판정 시점 근사 … US = 정규장 종료 5분 전(15:55 ET, 조기폐장일은 그날 종료
/// 5분 전 — 세션 엔진 캘린더) 고정 시점 1회의 최신 체결가", `[U]`. The minutes
/// after it are the exit's: a confirmed break sells in them.
pub const US_CLOSE_JUDGEMENT_LEAD_MINUTES: u16 = 5;

/// Whether `now` is in the window a closing judgement reads its print in.
/// KR: the dated session's closing call auction (15:20 on a regular day) up
/// to its completion (15:30) — while an order still matches — for §7-1 ③ and
/// §4-1 alike. US: from the judgement instant — the dated regular session's
/// completion less [`US_CLOSE_JUDGEMENT_LEAD_MINUTES`], an early close's
/// included — to that completion, for a §4-1 X-model lot only (`x_model`);
/// §7-1 ③ has no US window in `STRATEGY.md` (module doc, "Early exits"). A
/// US lot is judged once in it ([`x_confirm_step`]); the rest of the span
/// only sends, or tries again, the exit that judgement decided.
fn close_confirm_window(
    market: MarketId,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
    x_model: bool,
) -> bool {
    match market {
        MarketId::Kr => {
            session == Some(SessionState::CloseAuction)
                && matching_window(market, session, now, calendar)
        }
        MarketId::Us => x_model && in_us_close_span(session, now, calendar),
    }
}

/// The US judgement instant of `date`'s dated hours, in minutes since local
/// midnight: the regular session's completion less
/// [`US_CLOSE_JUDGEMENT_LEAD_MINUTES`] — 15:55 ET, 12:55 ET on an early close.
fn us_judgement_minute(date: NaiveDate, calendar: &dyn MarketCalendar) -> Option<u16> {
    calendar.session_hours(date).ok().map(|hours| {
        hours
            .session_complete
            .minutes_since_midnight()
            .saturating_sub(US_CLOSE_JUDGEMENT_LEAD_MINUTES)
    })
}

/// Whether `now` is in the US regular session from its judgement instant
/// ([`us_judgement_minute`]) to its dated completion.
fn in_us_close_span(
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> bool {
    if session != Some(SessionState::Regular) {
        return false;
    }
    let tz = market_tz(MarketId::Us);
    let date = local_datetime(now, tz).date_naive();
    calendar.session_hours(date).is_ok_and(|hours| {
        let minute = local_minute(now, tz).minutes_since_midnight();
        let complete = hours.session_complete.minutes_since_midnight();
        us_judgement_minute(date, calendar).is_some_and(|instant| minute >= instant)
            && minute < complete
    })
}

/// Whether the runner shows closing prints to [`ManageRuntime::on_close_confirm`]
/// at `now`: KR — the closing call auction or the VI span after it
/// ([`in_close_vi_span`]); US — from the judgement instant
/// ([`US_CLOSE_JUDGEMENT_LEAD_MINUTES`] before the dated completion) to the
/// completion. Each lot is then judged on its own window.
pub fn in_close_confirm_span(
    market: MarketId,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> bool {
    match market {
        MarketId::Kr => {
            close_confirm_window(market, session, now, calendar, false)
                || in_close_vi_span(market, now, calendar)
        }
        MarketId::Us => in_us_close_span(session, now, calendar),
    }
}

/// How many minutes a KRX volatility interruption may extend the closing call
/// auction past its dated completion: two (`[U]` — the 2-minute VI extension
/// the paper-trading session observed, 2026-10-04).
pub const CLOSE_VI_EXTENSION_MINUTES: u16 = 2;

/// Whether `now` is in the [`CLOSE_VI_EXTENSION_MINUTES`] after the KR
/// closing call auction's dated completion — the span a VI-extended close
/// still matches in (module doc, "Early exits").
pub fn in_close_vi_span(market: MarketId, now: i64, calendar: &dyn MarketCalendar) -> bool {
    if market != MarketId::Kr {
        return false;
    }
    let tz = market_tz(market);
    let date = local_datetime(now, tz).date_naive();
    calendar.session_hours(date).is_ok_and(|hours| {
        let minute = local_minute(now, tz).minutes_since_midnight();
        let complete = hours.session_complete.minutes_since_midnight();
        minute >= complete && minute < complete.saturating_add(CLOSE_VI_EXTENSION_MINUTES)
    })
}

/// Whether the closing judgement of `lot` may run at `now`: inside the dated
/// window ([`close_confirm_window`]), or — a §4-1 X-model lot only
/// (`x_model`; every older pin judges as it always did) — in the span after
/// it while the instrument's VI single-price call is in force: the close is
/// the call's, and it is still matching (`vi.rs` `ViState::Active`, the
/// collector's poll). `Some(true)` = the VI-extended span.
fn closing_judgement(
    lot: &ManagedLot,
    account: &AccountGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
    x_model: bool,
) -> Option<bool> {
    if close_confirm_window(lot.market(), session, now, calendar, x_model) {
        return Some(false);
    }
    if !x_model {
        return None;
    }
    let vi = account
        .instruments
        .get(lot.instrument())
        .map_or(InstrumentGates::UNKNOWN.vi, |gates| gates.vi);
    (in_close_vi_span(lot.market(), now, calendar) && vi == ViState::Active).then_some(true)
}

/// [`ManageRuntime::on_close_confirm`] for one lot.
fn close_confirm_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    at: Pit4,
) -> Result<(), ManageError> {
    if lot.state.phase().is_terminal() || lot.state.phase() == PositionPhase::Exiting {
        return Ok(());
    }
    let package = work.package(lot)?;
    if !matches!(package.grid, Grid::Swing(_)) {
        return Ok(());
    }
    let Some(level) = lot.memory.entry_structure_lo else {
        return Ok(());
    };
    if mark.price.scale() != level.scale() {
        return Err(lot.off_grid("a print is not on its price grid".to_owned()));
    }
    let now = at.decision_at_ns();
    let account = gates_of(gates, lot)?;
    let x_model = package.invalidation.is_some();
    let Some(extended) = closing_judgement(lot, account, mark.session, now, calendar, x_model)
    else {
        return Ok(());
    };
    let mut judge = Judge::new(gates, account, lot, mark.session, now, calendar);
    if extended {
        // The VI-extended close is still the session's call: it decides and
        // matches like the dated window.
        judge.session_ok = true;
        judge.matching_ok = true;
    }
    if let Some(policy) = package.invalidation {
        return x_confirm_step(work, lot, mark, calendar, &judge, account, level, policy);
    }
    // The legacy judgement itself (`close_confirm_break.py` reuses
    // `decide_support_lost`): `price < level × (1 − 0.5 / 100)` in `f64`.
    let broken = decide_support_lost(Some(level), Some(mark.price), CLOSE_CONFIRM_BUFFER_PCT)
        .map_err(|_| ManageError::Internal("decide_support_lost refused the §7-1 ③ buffer"))?
        .should_reap();
    if !broken {
        return Ok(());
    }
    let cause = Cause::CloseConfirmBreak;
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if lot.state.phase() == PositionPhase::UnknownRecovery {
        hold(work, lot, cause, HoldReason::UnknownRecovery);
        return Ok(());
    }
    let facts = vec![fact_event_id(mark.fact).map_err(tape_error)?];
    early_exit(
        work,
        lot,
        &judge,
        account,
        &EarlyExit {
            cause,
            reason: ExitReason::ThesisInvalidated,
            price: mark.price,
            swing_low: None,
            quality: mark.fact.quality,
            facts: &facts,
            source_seq: mark.delivery_seq,
        },
    )
}

// ── §4-1 invalidation model (SWING_PM_V3) ────────────────────────────────────

/// Whether `price` closes under the invalidation line `x` by more than
/// `buffer_bps` of it: `price × 10 000 < x × (10 000 − buffer)`, exact.
pub fn x_broken(price: Price, x: Price, buffer_bps: u32) -> bool {
    i128::from(price.raw()) * i128::from(BP)
        < i128::from(x.raw()) * (i128::from(BP) - i128::from(buffer_bps))
}

/// §4-1 "근사 오차는 다음 날 실제 종가와 대조해 기록" (module doc, "Invalidation
/// model"): once the view carries the actionable `D1` close of the day the
/// latest closing judgement read a print on, that close is set beside the
/// judged print — in the lot's memory ([`XConfirm::actual_close`]) and on the
/// tape, a PM link of `INVALIDATION_JUDGEMENT` with the two prices and the
/// print's gap to the close in basis points (`x_close_gap_bp`, the print
/// less the close over the close). Once per judged day; nothing is decided.
fn x_close_check(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    view: &TruthView,
    calendar: &dyn MarketCalendar,
    judge: &Judge,
    account: &AccountGates,
) -> Result<(), ManageError> {
    let Some(confirm) = lot.memory.x_confirm else {
        return Ok(());
    };
    let (Some(judged), None) = (confirm.price, confirm.actual_close) else {
        return Ok(());
    };
    let Ok(Some(session)) = session_interval(Timeframe::D1, calendar, confirm.date) else {
        return Ok(());
    };
    let Some((_, fact)) = view.facts.iter().find(|(capability, fact)| {
        bar_timeframe(capability) == Some(Timeframe::D1)
            && fact.occurred_at_ns == session.end_ns
            && actionable(fact.quality)
    }) else {
        return Ok(());
    };
    let Some(close) = fact.values.get("close") else {
        return Ok(());
    };
    let Ok(close) = Price::new(close.raw(), close.scale()) else {
        return Ok(());
    };
    if close.scale() != judged.scale() || close.raw() <= 0 {
        return Ok(());
    }
    lot.memory.x_confirm = Some(XConfirm {
        actual_close: Some(close),
        ..confirm
    });
    let gap_bp = (i128::from(judged.raw()) - i128::from(close.raw())) * i128::from(BP)
        / i128::from(close.raw());
    let decision = Decision {
        cause: Cause::InvalidationJudgement,
        actor: ActionActor::Auto,
        facts: vec![fact_event_id(fact).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: judge.now_ns,
        account,
        context: judge.context(),
    };
    let numeric = vec![
        observation("x_judged_print", judged)?,
        observation("x_actual_close", close)?,
        NumericObservation::new("x_close_gap_bp", gap_bp, 0).map_err(tape_error)?,
    ];
    let (link, _) = pm_link(work, lot, &decision, numeric)?;
    work.link(&lot.account, link);
    Ok(())
}

/// The EXIT_BY_AVG branch (`STRATEGY.md` §4-1): a print under the lot's
/// average is the stop-loss exit, one at or above it the take-profit /
/// break-even exit — with the reducer's reason of each.
pub fn exit_by_avg(price: Price, average: Price) -> (Cause, ExitReason) {
    if price.raw() < average.raw() {
        (Cause::ExitByAvgStopLoss, ExitReason::ThesisInvalidated)
    } else {
        (Cause::ExitByAvgTakeProfit, ExitReason::TakeProfit)
    }
}

/// The closing judgement of an X-model lot (module doc, "Invalidation
/// model"): one judgement per trading day — KR: the latest one of the
/// window; US: the first, at the judgement instant, and no other that day —
/// and the break confirmed once `confirm_bars` closes in a row lie under `X`.
/// A print no decision may read judges nothing and says so
/// (`INVALIDATION_JUDGEMENT` held `DATA_NOT_ACTIONABLE`; a US day is then
/// `X_CONFIRM_NOT_READY`, [`x_not_ready`]). Confirmed, the
/// lot's EXIT_BY_AVG is decided at once — even while the lot is frozen or its
/// broker truth unknown, which only hold the sell — the candidate is
/// invalidated ([`CandidateMove::Invalidated`]), and the exit goes out under
/// the discretionary gates ([`retry_x_exit`]).
#[allow(clippy::too_many_arguments)]
fn x_confirm_step(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    mark: &Mark<'_>,
    calendar: &dyn MarketCalendar,
    judge: &Judge,
    account: &AccountGates,
    x: Price,
    policy: InvalidationPolicy,
) -> Result<(), ManageError> {
    let facts = vec![fact_event_id(mark.fact).map_err(tape_error)?];
    if lot.memory.x_exit.is_some() {
        return retry_x_exit(work, lot, judge, account, mark, &facts);
    }
    if lot.market() == MarketId::Us {
        // One fixed instant a day: once the day is judged (or NOT_READY) no
        // later print of it judges, so a dip before the instant that recovers
        // by it, or one after it, never decides.
        let Some(date) = trading_date(calendar, judge.now_ns) else {
            return Ok(());
        };
        if x_judged_on(&lot.memory, date) {
            return Ok(());
        }
        if !actionable(mark.fact.quality) {
            return x_not_ready(
                work,
                lot,
                calendar,
                judge.now_ns,
                &format!("the print is {}", mark.fact.quality.code()),
            );
        }
    }
    if !actionable(mark.fact.quality) {
        hold(
            work,
            lot,
            Cause::InvalidationJudgement,
            HoldReason::DataNotActionable,
        );
        return Ok(());
    }
    let Some(date) = trading_date(calendar, judge.now_ns) else {
        return Ok(());
    };
    let broken = x_broken(mark.price, x, policy.buffer_bps);
    let closes_before = match lot.memory.x_confirm {
        None => 0,
        Some(prior) if prior.date == date => prior.closes_before,
        Some(prior) if prior.broken => prior.closes_before.saturating_add(1),
        Some(_) => 0,
    };
    lot.memory.x_confirm = Some(XConfirm {
        date,
        closes_before,
        broken,
        price: Some(mark.price),
        actual_close: None,
    });
    if !broken || closes_before.saturating_add(1) < policy.confirm_bars {
        return Ok(());
    }
    let (cause, _) = exit_by_avg(mark.price, lot.state.avg_price());
    lot.memory.x_exit = Some(cause);
    // A paper account's lot exits on its own and leaves the candidate to the
    // Shadow account's.
    if moves_candidate(lot) {
        work.output(ManageOutput::Candidate(CandidateMove::Invalidated {
            candidate: lot.memory.candidate_id.clone(),
            cause: cause.code(),
        }));
    }
    retry_x_exit(work, lot, judge, account, mark, &facts)
}

/// Whether a US X-model lot's close of `date` was judged already: a print
/// read at its judgement instant, or the instant's `X_CONFIRM_NOT_READY`.
fn x_judged_on(memory: &ManageMemory, date: NaiveDate) -> bool {
    memory.x_confirm.is_some_and(|confirm| confirm.date == date) || memory.x_not_ready == Some(date)
}

/// §4-1 US: the judgement instant came and no print a decision may read was
/// known at it — none at all, one of an earlier day, or one of a quality no
/// decision reads. The day is recorded judged and NOT_READY
/// ([`ManageMemory::x_not_ready`]) — never a silent pass, never a later
/// print's judgement — and said once with `why` (`INVALIDATION_JUDGEMENT`
/// held `DATA_NOT_ACTIONABLE`, evidence `X_CONFIRM_NOT_READY …`). The run of
/// closes in [`XConfirm`] is left as it was: an unknown close is neither a
/// break nor a recovery. A decided exit waits for a price, as it always did.
fn x_not_ready(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    calendar: &dyn MarketCalendar,
    now: i64,
    why: &str,
) -> Result<(), ManageError> {
    if lot.memory.x_exit.is_some() {
        return Ok(());
    }
    let Some(date) = trading_date(calendar, now) else {
        return Ok(());
    };
    if x_judged_on(&lot.memory, date) {
        return Ok(());
    }
    lot.memory.x_not_ready = Some(date);
    let (cause, reason) = (Cause::InvalidationJudgement, HoldReason::DataNotActionable);
    lot.memory.last_hold = Some(HoldMark { cause, reason });
    work.held.insert(lot.position_id.clone());
    let instant = us_judgement_minute(date, calendar).map_or_else(
        || "the judgement instant".to_owned(),
        |minute| format!("{:02}:{:02}", minute / 60, minute % 60),
    );
    work.output(ManageOutput::Held {
        position_id: lot.position_id.clone(),
        cause,
        reason,
        detail: Some(format!(
            "X_CONFIRM_NOT_READY {date} {instant} {}: no print to judge X on — {why}",
            lot.market().code()
        )),
        evidence: HoldEvidence::default(),
    });
    Ok(())
}

/// Acts on a decided EXIT_BY_AVG (`ManageMemory::x_exit`) on `mark`. The
/// decision stays until the lot is closed: a sell that ends without emptying
/// the lot (the lot back to `OPEN`) is sent again on the next price, and the
/// plan's unsent main entry and legs are written off — no new risk on an
/// invalidated scenario ([`add_gate`] holds every other buy). The sell is the
/// whole lot at the market under the discretionary gates — never held by
/// kill, A11 or VI, which hold new risk only; a frozen lot or unknown broker
/// truth holds it, and the next price after they resolve sends it. A lot
/// holding nothing yet withdraws its working buys — once each: a buy already
/// asked to cancel is not asked again.
fn retry_x_exit(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    mark: &Mark<'_>,
    facts: &[EventId],
) -> Result<(), ManageError> {
    let Some(cause) = lot.memory.x_exit else {
        return Ok(());
    };
    match lot.state.phase() {
        // Leaving already, or gone.
        PositionPhase::Exiting | PositionPhase::Closed => return Ok(()),
        PositionPhase::UnknownRecovery => {
            hold(work, lot, cause, HoldReason::UnknownRecovery);
            return Ok(());
        }
        PositionPhase::Open | PositionPhase::Reducing => {}
    }
    if lot.memory.contradicted {
        hold(work, lot, cause, HoldReason::LotContradiction);
        return Ok(());
    }
    if mark.price.scale() != lot.state.avg_price().scale() {
        return Err(lot.off_grid("a print is not on its price grid".to_owned()));
    }
    let unsent = planned(lot, &[RungKind::Main, RungKind::Ladder]);
    if !unsent.is_empty() {
        let decision = Decision {
            cause: Cause::LadderDiscard,
            actor: ActionActor::Auto,
            facts: facts.to_vec(),
            class: PriorityClass::Position,
            source_seq: mark.delivery_seq,
            at_ns: judge.now_ns,
            account,
            context: judge.context(),
        };
        discard_rungs(work, lot, &decision, &unsent)?;
    }
    if lot.state.qty().raw() <= 0 && !withdrawable(lot) {
        return Ok(());
    }
    let reason = match cause {
        Cause::ExitByAvgTakeProfit => ExitReason::TakeProfit,
        _ => ExitReason::ThesisInvalidated,
    };
    early_exit(
        work,
        lot,
        judge,
        account,
        &EarlyExit {
            cause,
            reason,
            price: mark.price,
            swing_low: None,
            quality: mark.fact.quality,
            facts,
            source_seq: mark.delivery_seq,
        },
    )
}

/// Whether a lot holding nothing has a live buy no cancel was asked for yet:
/// its entry, or a working rung's order.
fn withdrawable(lot: &ManagedLot) -> bool {
    let unasked = |intent: &str| {
        lot.memory
            .buys
            .get(intent)
            .is_none_or(|track| track.cancel_wanted.is_none() && !track.cancel_sent)
    };
    (lot.state.entry_is_live() && unasked(&lot.memory.entry.intent_id))
        || lot.state.ladder().rungs().iter().any(|rung| {
            rung.status() == RungStatus::Working
                && rung
                    .order()
                    .is_some_and(|order| unasked(order.order_id().as_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `daily_higher_low` (STR-28): lows of `[L]` with two bars each side,
    /// counting from `from`; the first confirmed low after it, then only a
    /// higher one; an unconfirmed tail is not a pivot.
    #[test]
    fn the_daily_higher_low_is_the_latest_low_above_the_previous_one() {
        let bars: Vec<Bar> = [100, 98, 95, 97, 99, 96, 94, 97, 99, 98, 97, 99, 100, 96]
            .iter()
            .enumerate()
            .map(|(i, &low)| {
                let px = |raw: i64| Price::new(raw, 0).expect("price");
                Bar::new(
                    i64::try_from(i).expect("index"),
                    px(low + 2),
                    px(low + 5),
                    px(low),
                    px(low + 3),
                    1,
                )
                .expect("bar")
            })
            .collect();
        // Pivots: 95 (idx 2), 94 (idx 6, lower), 97 (idx 10, higher than 94).
        // idx 13 = 96 has no two bars after it.
        let low = |from| daily_higher_low(&bars, from, 2).map(|(i, p)| (i, p.raw()));
        assert_eq!(low(0), Some((10, 97)));
        assert_eq!(low(7), Some((10, 97)), "from after 94: 97 is the first");
        assert_eq!(low(11), None);
    }

    #[test]
    fn the_manage_window_is_the_regular_session_and_the_kr_closing_auction() {
        for session in SessionState::ALL {
            assert_eq!(
                manage_window(MarketId::Kr, Some(session)),
                matches!(session, SessionState::Regular | SessionState::CloseAuction),
                "KR {session:?}"
            );
            assert_eq!(
                manage_window(MarketId::Us, Some(session)),
                session == SessionState::Regular,
                "US {session:?}"
            );
        }
        assert!(!manage_window(MarketId::Kr, None), "an unknown session");
    }

    #[test]
    fn dated_late_closing_auction_remains_matchable_until_its_actual_completion() {
        use stock_data::calendar::{LocalMinute, SessionHours, TradingDaySet};
        let date = NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        let mut hours = SessionHours::standard(MarketId::Kr, false);
        hours.close_auction = LocalMinute::new(16, 20).unwrap();
        hours.session_complete = LocalMinute::new(16, 30).unwrap();
        hours.after_hours = LocalMinute::new(16, 40).unwrap();
        let calendar = TradingDaySet::kr(BTreeSet::from([date]), (date, date), "fixture")
            .unwrap()
            .with_session_hours(BTreeMap::from([(date, hours)]))
            .unwrap();
        let ns = |hms| {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-09-21T{hms}+09:00"))
                .unwrap()
                .timestamp_nanos_opt()
                .unwrap()
        };
        assert!(matching_window(
            MarketId::Kr,
            Some(SessionState::CloseAuction),
            ns("16:29:59"),
            &calendar
        ));
        assert!(!matching_window(
            MarketId::Kr,
            Some(SessionState::CloseAuction),
            ns("16:30:00"),
            &calendar
        ));
    }

    /// KR orders match through the closing auction until 15:30; the manage
    /// window runs to 15:40. US: the regular session.
    #[test]
    fn matching_ends_with_the_kr_closing_auction() {
        let date = NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        let calendar = stock_data::calendar::TradingDaySet::kr(
            BTreeSet::from([date]),
            (date, date),
            "fixture",
        )
        .unwrap();
        let matching_window =
            |market, session, now| super::matching_window(market, session, now, &calendar);
        let kst = |hms: &str| {
            chrono::DateTime::parse_from_rfc3339(&format!("2026-09-21T{hms}+09:00"))
                .expect("instant")
                .timestamp_nanos_opt()
                .expect("in range")
        };
        let auction = Some(SessionState::CloseAuction);
        assert!(matching_window(MarketId::Kr, auction, kst("15:29:59")));
        assert!(!matching_window(MarketId::Kr, auction, kst("15:30:00")));
        assert!(!matching_window(MarketId::Kr, auction, kst("15:39:59")));
        assert!(matching_window(
            MarketId::Kr,
            Some(SessionState::Regular),
            kst("10:00:00")
        ));
        for session in [
            SessionState::PreOpen,
            SessionState::OpenAuction,
            SessionState::AfterHours,
            SessionState::Closed,
            SessionState::Halted,
        ] {
            assert!(!matching_window(
                MarketId::Kr,
                Some(session),
                kst("10:00:00")
            ));
        }
        assert!(!matching_window(MarketId::Us, auction, kst("10:00:00")));
        assert!(!matching_window(MarketId::Kr, None, kst("10:00:00")));
    }

    /// The lattice's order is the `STRUCTURE_FIRST` priority a `SWING_PM_V1`
    /// package compiles to: `load` refuses any other.
    #[test]
    fn the_lattice_order_is_the_structure_first_priority() {
        assert_eq!(
            ExitPriority::StructureFirst.order(),
            LATTICE_ORDER.as_slice()
        );
        assert_ne!(ExitPriority::Accumulate.order(), LATTICE_ORDER.as_slice());
    }

    /// 1 s, doubled per refusal in a row, capped at 60 s.
    #[test]
    fn the_reissue_wait_doubles_to_its_cap() {
        let seconds = |refusals| backoff_wait_ns(refusals) / 1_000_000_000;
        assert_eq!(
            [1, 2, 3, 4, 5, 6, 7, 8].map(seconds),
            [1, 2, 4, 8, 16, 32, 60, 60]
        );
        assert_eq!(seconds(u32::MAX), 60);
        assert_eq!(seconds(0), 1, "never below the base");
    }

    /// Only a `STALE` price reaches the reducer among the data no decision may
    /// read.
    #[test]
    fn only_a_stale_price_arms_the_deadline() {
        for quality in Quality::ALL {
            assert_eq!(
                arms(quality),
                matches!(
                    quality,
                    Quality::Healthy | Quality::Degraded | Quality::Stale
                ),
                "{quality:?}"
            );
        }
    }

    fn judge(instrument: InstrumentGates, draining: bool) -> Judge {
        Judge {
            session_ok: true,
            matching_ok: true,
            halted: false,
            add_window_open: true,
            draining,
            instrument,
            lower_limit_locked: false,
            sell_ceiling: None,
            capable: true,
            phase: Some(SessionState::Regular),
            market: MarketId::Kr,
            now_ns: 100 * ESCALATE_TIER_NS,
        }
    }

    const FRESH: InstrumentGates = InstrumentGates {
        truth_fresh: true,
        market_event_ns: Some(100 * ESCALATE_TIER_NS),
        quote: QuoteState::Usable,
        book: None,
        adv_turnover: None,
        vi: ViState::Clear {
            last_active_ns: None,
        },
        entry_hold: false,
        warn_freeze: false,
        price_band: Err(crate::composition::plan::NO_REFERENCE_CLOSE),
    };

    /// Every row of the gate table, protective first: nothing but the session
    /// and the data hold a protective exit, the order gates hold the other two.
    #[test]
    fn the_gate_table_row_by_row() {
        let all = [
            Action::Protective,
            Action::Discretionary,
            Action::Reduce,
            Action::Raise,
        ];
        for action in all {
            assert_eq!(judge(FRESH, false).hold(action, true), None, "{action:?}");
            assert_eq!(
                judge(FRESH, false).hold(action, false),
                Some(HoldReason::DataNotActionable),
                "{action:?}"
            );
        }
        let closed = Judge {
            session_ok: false,
            ..judge(FRESH, false)
        };
        for action in all {
            assert_eq!(closed.hold(action, false), Some(HoldReason::SessionClosed));
        }
        // 15:30–15:40: the lattice may still raise a stop; nothing may sell.
        let unmatched = Judge {
            matching_ok: false,
            ..judge(FRESH, false)
        };
        for action in all {
            let expected = (action != Action::Raise).then_some(HoldReason::SessionClosed);
            assert_eq!(unmatched.hold(action, true), expected, "{action:?}");
        }
        let rows: [(InstrumentGates, bool, HoldReason); 3] = [
            (FRESH, true, HoldReason::Draining),
            (
                InstrumentGates {
                    truth_fresh: false,
                    ..FRESH
                },
                false,
                HoldReason::TruthNotFresh,
            ),
            (
                InstrumentGates {
                    market_event_ns: None,
                    ..FRESH
                },
                false,
                HoldReason::StaleEscalation,
            ),
        ];
        for (instrument, draining, reason) in rows {
            let judge = judge(instrument, draining);
            assert_eq!(judge.hold(Action::Protective, true), None);
            assert_eq!(judge.hold(Action::Raise, true), None);
            assert_eq!(judge.hold(Action::Discretionary, true), Some(reason));
            assert_eq!(judge.hold(Action::Reduce, true), Some(reason));
        }
    }

    /// The 30-minute tier: one nanosecond under it passes, at it holds; a
    /// market event from the future is not a fresh one.
    #[test]
    fn stale_escalation_starts_at_thirty_minutes() {
        let now = 100 * ESCALATE_TIER_NS;
        let at = |event: i64| {
            judge(
                InstrumentGates {
                    market_event_ns: Some(event),
                    ..FRESH
                },
                false,
            )
        };
        assert_eq!(
            at(now - ESCALATE_TIER_NS + 1).hold(Action::Reduce, true),
            None
        );
        assert_eq!(
            at(now - ESCALATE_TIER_NS).hold(Action::Reduce, true),
            Some(HoldReason::StaleEscalation)
        );
        assert_eq!(
            at(now + 1).hold(Action::Discretionary, true),
            Some(HoldReason::StaleEscalation)
        );
        assert_eq!(
            at(now - ESCALATE_TIER_NS).hold(Action::Protective, true),
            None
        );
    }

    /// Absent: a `LIMIT` passes and a discretionary `MARKET` does not.
    /// Unusable: both hold. Protective passes either way.
    #[test]
    fn the_quote_gate_follows_preflight_check_13() {
        let with = |quote| judge(InstrumentGates { quote, ..FRESH }, false);
        assert_eq!(with(QuoteState::Absent).hold(Action::Reduce, true), None);
        assert_eq!(
            with(QuoteState::Absent).hold(Action::Discretionary, true),
            Some(HoldReason::QuoteUnusable)
        );
        assert_eq!(
            with(QuoteState::Unusable).hold(Action::Reduce, true),
            Some(HoldReason::QuoteUnusable)
        );
        for quote in [QuoteState::Absent, QuoteState::Unusable] {
            assert_eq!(with(quote).hold(Action::Protective, true), None);
        }
    }

    #[test]
    fn a_finer_atr_rounds_up_onto_the_price_grid() {
        let atr = |raw, scale| Fixed::new(raw, scale).expect("fixed");
        assert_eq!(ceil_to_scale(atr(1234, 2), 0).expect("ceil"), atr(13, 0));
        assert_eq!(ceil_to_scale(atr(1200, 2), 0).expect("exact"), atr(12, 0));
        assert_eq!(ceil_to_scale(atr(12, 0), 2).expect("finer"), atr(1200, 2));
    }

    #[test]
    fn every_cause_round_trips_its_code() {
        let causes = Rule::ALL
            .map(Cause::Rule)
            .into_iter()
            .chain([
                Cause::ProtectionDeadline,
                Cause::HumanProtect,
                Cause::HumanReduce,
                Cause::AdverseDisclosure,
                Cause::AnticipatoryStop,
                Cause::CloseConfirmBreak,
                Cause::TargetReached,
                Cause::Lattice,
                Cause::Reconcile,
                Cause::Execution,
                Cause::Kill,
                Cause::LadderLeg,
                Cause::LadderDiscard,
                Cause::LadderUnderStop,
                Cause::MainEntry,
                Cause::ThesisInvalidated,
                Cause::ExitByAvgStopLoss,
                Cause::ExitByAvgTakeProfit,
                Cause::LadderRearm,
                Cause::InvalidationJudgement,
                Cause::FailedBreakout,
                Cause::LegsWithdrawnOnZoneBreakout,
                Cause::ZoneRejectTakeProfit,
                Cause::AfterHoursBreach,
            ])
            .chain(stock_strategy::playbook::pm::Invalidation::ALL.map(Cause::PlaybookInvalid))
            .chain(ZoneMark::ALL.map(Cause::Zone));
        for cause in causes {
            assert_eq!(Cause::from_code(cause.code()).expect("parse"), cause);
            let json = serde_json::to_string(&cause).expect("json");
            assert_eq!(json, format!("\"{}\"", cause.code()));
        }
        assert_eq!(
            Cause::from_code("PYRAMID").expect("⑥.5 is a rung"),
            Cause::Rule(Rule::Pyramid)
        );
        assert!(
            Cause::from_code("RESCENARIO").is_err(),
            "⑥.6 is NOT_READY: not a rung of this lattice"
        );
    }

    #[test]
    fn hold_reason_codes_are_the_serde_names() {
        for reason in HoldReason::ALL {
            assert_eq!(
                serde_json::to_string(&reason).expect("json"),
                format!("\"{}\"", reason.code())
            );
        }
    }

    /// TRADING-PIPELINE §12-1 (SB-74 B): the zone decision. Resistance 10,500–10,600 (id
    /// `D1:zone:r1`), D1 ATR 200 (approach 60), buffer 50 bp: a close of 10,450 watches it;
    /// watched, a fresh M15 close of 10,620 with the RVOL breaks it (without the RVOL it waits),
    /// a close of 10,400 (< 10,447.5) is its rejection once the band was touched (lead 6e D1 —
    /// untouched, the lot is held), a bar already judged decides nothing;
    /// broken, the first M5 bar reaching 10,660, then a higher low closing over its high (the
    /// reclaim, floor 10,447.5) is its retest; the
    /// broken band, refolded to other edges under the same id, is not watched again.
    #[test]
    fn the_zone_machine_decides_watch_breakout_reject_and_retest() {
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let minute = 60_000_000_000_i64;
        let band = ZoneBand {
            lo: p(10_500),
            hi: p(10_600),
            id: Some("D1:zone:r1".to_owned()),
            strength_milli: Some(5_000),
            at_ns: 0,
        };
        let idle = ZoneMemory::default();
        assert_eq!(
            zone_decide(&idle, Some(&band), p(10_450), None, &[], 200, true, 50),
            Some(ZoneEvent::Watch(band.clone()))
        );
        assert_eq!(
            zone_decide(&idle, Some(&band), p(10_430), None, &[], 200, true, 50),
            None
        );
        let watching = ZoneMemory {
            watch: Some(band.clone()),
            last_m15_end_ns: Some(10 * minute),
            ..ZoneMemory::default()
        };
        let fresh = Some((p(10_620), 25 * minute));
        assert_eq!(
            zone_decide(&watching, None, p(10_620), fresh, &[], 200, true, 50),
            Some(ZoneEvent::Breakout(ZoneBand {
                at_ns: 25 * minute,
                ..band.clone()
            }))
        );
        assert_eq!(
            zone_decide(&watching, None, p(10_620), fresh, &[], 200, false, 50),
            None,
            "the RVOL is the one confirmation"
        );
        // Lead 6e D1: a fall that never touched the band is no rejection; after a touch it is.
        assert_eq!(
            zone_decide(
                &watching,
                None,
                p(10_400),
                Some((p(10_400), 25 * minute)),
                &[],
                200,
                true,
                50
            ),
            None,
            "watched from under the band, never touched: held"
        );
        let touched = ZoneMemory {
            touched: true,
            ..watching.clone()
        };
        assert_eq!(
            zone_decide(
                &touched,
                None,
                p(10_400),
                Some((p(10_400), 25 * minute)),
                &[],
                200,
                true,
                50
            ),
            Some(ZoneEvent::Reject(band.clone()))
        );
        assert_eq!(
            zone_decide(
                &watching,
                None,
                p(10_620),
                Some((p(10_620), 10 * minute)),
                &[],
                200,
                true,
                50
            ),
            None,
            "an M15 bar already judged"
        );

        let broken = ZoneMemory {
            broken: Some(ZoneBand {
                at_ns: 25 * minute,
                ..band.clone()
            }),
            ..ZoneMemory::default()
        };
        let m5 = |k: i64, open: i64, high: i64, low: i64, close: i64| {
            Bar::new(
                30 * minute + 5 * minute * k,
                p(open),
                p(high),
                p(low),
                p(close),
                1_000,
            )
            .expect("bar")
        };
        let pullback = [
            m5(0, 10_700, 10_710, 10_640, 10_650),
            m5(1, 10_650, 10_730, 10_645, 10_720),
        ];
        assert_eq!(
            zone_decide(&broken, None, p(10_720), None, &pullback, 200, true, 50),
            Some(ZoneEvent::Retest(ZoneBand {
                at_ns: 25 * minute,
                ..band.clone()
            }))
        );
        let refolded = ZoneBand {
            lo: p(10_510),
            hi: p(10_590),
            ..band.clone()
        };
        assert_eq!(
            zone_decide(
                &ZoneMemory {
                    retested: true,
                    ..broken.clone()
                },
                Some(&refolded),
                p(10_520),
                None,
                &[],
                200,
                true,
                50
            ),
            None,
            "the broken band under its id is not watched again"
        );

        // CODEMAP A6: watching the next band (11,000–11,100), the broken band's retest is still
        // judged — with no fresh M15 bar; on a fresh bar closing over the watched band with the
        // RVOL, its breakout goes first.
        let next_band = ZoneBand {
            lo: p(11_000),
            hi: p(11_100),
            id: Some("D1:zone:r2".to_owned()),
            strength_milli: None,
            at_ns: 0,
        };
        let watching_next = ZoneMemory {
            watch: Some(next_band.clone()),
            last_m15_end_ns: Some(25 * minute),
            ..broken.clone()
        };
        assert_eq!(
            zone_decide(
                &watching_next,
                None,
                p(10_720),
                None,
                &pullback,
                200,
                true,
                50
            ),
            Some(ZoneEvent::Retest(ZoneBand {
                at_ns: 25 * minute,
                ..band.clone()
            })),
            "the retest is not hidden behind the next band's watch"
        );
        assert_eq!(
            zone_decide(
                &watching_next,
                None,
                p(11_120),
                Some((p(11_120), 40 * minute)),
                &pullback,
                200,
                true,
                50
            ),
            Some(ZoneEvent::Breakout(ZoneBand {
                at_ns: 40 * minute,
                ..next_band.clone()
            }))
        );
        for mark in ZoneMark::ALL {
            assert_eq!(ZoneMark::from_code(mark.code()), Some(mark));
            assert_eq!(
                mark.label().strip_prefix("zone_event_").map(str::is_empty),
                Some(false)
            );
        }
    }

    /// STR-32 §2 PB-MOM (CODEMAP A10): the first session's structure low — M1 bars since the fill
    /// rolled into M3 (lows 1,010 · 1,005 · 1,000 · 1,004 · 1,008; two bars a side confirm a pivot)
    /// — is the latest confirmed M3 swing low, 1,000; a session still rising (no low confirmed)
    /// gives its lowest M3 low; a bucket short of three minutes is no bar.
    #[test]
    fn pb_moms_session_structure_low_is_its_latest_confirmed_m3_swing_low() {
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let minute = 60_000_000_000_i64;
        let session = |lows: &[i64]| -> Vec<Bar> {
            lows.iter()
                .enumerate()
                .flat_map(|(j, &low)| {
                    (0..3).map(move |k| {
                        Bar::new(
                            (3_000 + 3 * j as i64 + k) * minute,
                            p(low + 5),
                            p(low + 10),
                            p(low),
                            p(low + 5),
                            100,
                        )
                        .expect("bar")
                    })
                })
                .collect()
        };
        assert_eq!(
            session_structure_low(&session(&[1_010, 1_005, 1_000, 1_004, 1_008]), 2),
            Some(p(1_000))
        );
        assert_eq!(
            session_structure_low(&session(&[1_000, 1_002, 1_004, 1_006, 1_008]), 2),
            Some(p(1_000)),
            "no low confirmed: the session's lowest"
        );
        assert_eq!(
            session_structure_low(&session(&[1_010])[..2], 2),
            None,
            "a partial bucket is no bar"
        );
    }

    /// The playbook adds' bar readings (STR-32 WP6, lead 46 pre-install review 5).
    /// PM-PULL: the pullback's high is 10,500 (the highest of the D1 bars before the fill);
    /// the latest M15 close 10,520 over it after one at 10,480 is the break; a second close
    /// over it is not. PM-MOM: a close over every earlier high since the fill. PM-BRK: pivot
    /// 10,000, half band 100: a bar touching 10,100 then a higher low closing over the touch
    /// bar's high reclaims; a close under the floor first does not.
    #[test]
    fn the_playbook_adds_read_their_bars() {
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let minute = 60_000_000_000_i64;
        let bar = |start: i64, open: i64, high: i64, low: i64, close: i64| {
            Bar::new(start, p(open), p(high), p(low), p(close), 1_000).expect("bar")
        };
        let day = 24 * 60 * minute;
        let first = 10 * day;
        let daily = vec![
            bar(8 * day, 10_200, 10_500, 10_100, 10_300),
            bar(9 * day, 10_300, 10_350, 9_900, 10_000),
        ];
        let daily_end = vec![8 * day + 390 * minute, 9 * day + 390 * minute];
        let m15 = |k: i64, close: i64| {
            bar(
                first + 15 * minute * k,
                10_400,
                close.max(10_450),
                10_380,
                close,
            )
        };
        let broke = vec![m15(1, 10_480), m15(2, 10_520)];
        assert!(pullback_high_break(&daily, &daily_end, first, &broke));
        let again = vec![m15(1, 10_480), m15(2, 10_520), m15(3, 10_530)];
        assert!(!pullback_high_break(&daily, &daily_end, first, &again));
        assert!(!pullback_high_break(
            &daily,
            &daily_end,
            first,
            &[m15(1, 10_480)]
        ));

        assert!(new_high_close(first, &[m15(1, 10_480), m15(2, 10_520)]));
        assert!(!new_high_close(first, &[m15(1, 10_480), m15(2, 10_460)]));
        assert!(!new_high_close(first, &[m15(1, 10_480)]));

        let m5 = |k: i64, open: i64, high: i64, low: i64, close: i64| {
            bar(first + 5 * minute * k, open, high, low, close)
        };
        let reclaimed = vec![
            m5(1, 10_250, 10_260, 10_150, 10_160),
            m5(2, 10_160, 10_170, 10_080, 10_100),
            m5(3, 10_100, 10_200, 10_090, 10_190),
        ];
        assert!(breakout_pullback_reclaim(
            p(10_000),
            100,
            50,
            first,
            &reclaimed
        ));
        let failed = vec![
            m5(1, 10_250, 10_260, 10_150, 10_160),
            m5(2, 10_160, 10_170, 9_800, 9_850),
            m5(3, 9_870, 10_200, 9_860, 10_190),
        ];
        assert!(!breakout_pullback_reclaim(
            p(10_000),
            100,
            50,
            first,
            &failed
        ));
    }

    /// PB-BRK 실패 돌파: pivot 10,000, buffer 50 bp (floor 9,950). The breakout M1 bar
    /// (low 9,900, a long wick) closed over the pivot before the fill and is frozen. An M15
    /// close of 9,940 with the breakout low still held (low 9,930) is no failure; once a bar
    /// trades under 9,900 and closes under 9,950 it is — on any later day, the bar frozen. A
    /// D1 close over the pivot before the fill makes it a PB-BRK-PB entry: never.
    #[test]
    fn a_breakout_fails_on_an_m15_close_under_the_buffer_after_its_bar_low() {
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let minute = 60_000_000_000_i64;
        let bar = |start: i64, open: i64, high: i64, low: i64, close: i64| {
            Bar::new(start, p(open), p(high), p(low), p(close), 1_000).expect("bar")
        };
        let t0 = 1_000 * minute;
        let m1 = vec![
            (bar(t0, 9_990, 10_000, 9_985, 9_995), t0 + minute),
            (
                bar(t0 + minute, 9_995, 10_050, 9_900, 10_040),
                t0 + 2 * minute,
            ),
        ];
        let first = t0 + 2 * minute + 1;
        let m15_bar = |k: i64, low: i64, close: i64| {
            let start = t0 + 15 * minute * k;
            (bar(start, 10_000, 10_060, low, close), start + 15 * minute)
        };
        let pivot = p(10_000);
        let found = breakout_bar(pivot, first, &[], &m1);
        assert_eq!(
            found,
            BreakoutBar::Found {
                low: p(9_900),
                end_ns: t0 + 2 * minute
            }
        );
        let BreakoutBar::Found { low, end_ns } = found else {
            unreachable!("found above")
        };
        let held = vec![m15_bar(1, 9_930, 9_940)];
        assert!(!breakout_failed(pivot, low, end_ns, 50, &held));
        let broke = vec![m15_bar(1, 9_930, 9_990), m15_bar(2, 9_890, 9_920)];
        assert!(breakout_failed(pivot, low, end_ns, 50, &broke));
        // The next session: the M1 lane no longer holds the breakout bar, the frozen one
        // judges the day's M15 bars.
        let day = minute * 60 * 24;
        let next_day = vec![m15_bar(96, 9_890, 9_920)];
        assert!(breakout_failed(pivot, low, end_ns, 50, &next_day));
        assert_eq!(
            breakout_bar(pivot, first + day, &[], &[]),
            BreakoutBar::NotHeld
        );
        let d1 = vec![(
            bar(t0 - day, 9_800, 10_100, 9_790, 10_050),
            t0 - day + 6 * minute * 60,
        )];
        assert_eq!(
            breakout_bar(pivot, first, &d1, &m1),
            BreakoutBar::AfterConfirmed
        );
    }

    /// A playbook lot's 1 R is `average − H`, whatever the stop in force: with
    /// the stop already raised past break-even (10,030 over an average of
    /// 10,000, where the stop-based R has no value) PM-BRK still switches to
    /// the D1 EMA10 at 3 R of the plan's 500 (lead 46 pre-install review).
    #[test]
    fn a_playbook_lot_keeps_its_plan_r_once_the_stop_passes_break_even() {
        use stock_strategy::playbook::pm::{self, PmFacts, PmVariant, RaiseReason};
        let p = |raw: i64| Price::new(raw, 0).expect("price");
        let (average, h) = (p(10_000), p(9_500));
        let risk = playbook_risk(Some(h), average).expect("the plan's R");
        assert_eq!(risk, p(500));
        let facts = PmFacts {
            average,
            risk,
            high_water: p(11_600),
            all_legs_filled: true,
            trail_swing_low: Some(p(10_900)),
            switch_ma: Some(p(11_100)),
            breakeven_cost_bps: 30,
        };
        assert_eq!(
            pm::raise(&pm::params(PmVariant::Brk), &facts),
            Some((p(11_100), RaiseReason::MovingAverage))
        );
        assert_eq!(playbook_risk(Some(p(10_030)), average), None);
        assert_eq!(playbook_risk(None, average), None);
    }
}
