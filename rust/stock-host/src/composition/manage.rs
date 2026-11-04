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
//! | [`ManageRuntime::on_execution`] | [`ExecutionFact`]s after each lot's applied cursor | fills, cancels, rejections, lost acks, reconciliations — held back while the lot's truth is unknown |
//! | [`ManageRuntime::on_bar`] | the view's closed `entry.trigger_tf` bar, the session's activity, completed bars and the runner's [`ForecastContext`] (the exit forecast) | `Clock`, then `MarketData` under the full lattice; `PyramidRequested` for a ⑥.5 add (module doc, "Pyramiding"); under a §4-1 focus watch the close moves the focus set first ("Focus") |
//! | [`ManageRuntime::on_mark`] | one price | `Clock`, then `MarketData` for ③ only, and only on a breach; a working ⑥.5 add at or below the average asked to cancel; under a §4-1 focus watch the print may enter a zone ("Focus") |
//! | [`ManageRuntime::on_clock`] | the engine clock, the instrument gates | `Clock` for a lot whose `PM_PROTECTION` deadline has passed; the resting buys it withdraws are cancel requests, not reducer events ("Withdrawals") |
//! | [`ManageRuntime::on_kill`] | the account's kill switch | `Kill` |
//! | [`ManageRuntime::on_protect`] | a human protective command | `ExitRequested`, or a partial protective sell |
//! | [`ManageRuntime::on_disclosure`] | a §7-1 ⑤ adverse DART filing usable since the lot's entry (`disclosure.rs`) | `ExitRequested{PROTECTIVE}` — protective, `AUTO`, cause `ADVERSE_DISCLOSURE` |
//! | [`ManageRuntime::on_close_confirm`] | an X-model lot's closing judgement ("Invalidation model"; ③ = the X confirmation, `STRATEGY.md` §7-1, 51f87cd4a — a lot without the model is not judged, d61bc613e): in the KR closing-auction window the instrument's latest print, in the US at its judgement instant | `Clock`, `MarketData` under [`HoldPolicy`], then `ExitRequested{THESIS_INVALIDATED}` / `{TAKE_PROFIT}` — discretionary, cause `EXIT_BY_AVG_STOP_LOSS` / `EXIT_BY_AVG_TAKE_PROFIT` |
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
//!   leg over the price rests at its planned price as soon as the starter
//!   has filled, one leg a print, at any distance (l11, 정민님 2026-10-22: the
//!   legs are orders placed ahead), `LIMIT` `DAY`, sized by the reducer against what the 1R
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
//! | lot whose sidecar held a freeze (before FIX-1025 A10) | restored unfrozen ("Contradictions") — no gate | ← | ← | ← |
//! | lot in `UNKNOWN_RECOVERY` | `UNKNOWN_RECOVERY`, lattice not evaluated | ← | ← | ← |
//! | lot `EXITING` | lattice not evaluated, nothing recorded | ← | ← | ← |
//! | bar or mark quality not `HEALTHY`/`DEGRADED` | `DATA_NOT_ACTIONABLE`; a `STALE` breach arms the deadline, `CONFLICTED`/`UNSUPPORTED`/`MISSING` data arms nothing | ← | ← | ← |
//! | host draining | passes | `DRAINING` | `DRAINING` | passes |
//! | broker truth not `MATCHED` and valid | passes | `TRUTH_NOT_FRESH` | `TRUTH_NOT_FRESH` | passes |
//! | market event unknown or ≥ 30 min old | passes | `STALE_ESCALATION` | `STALE_ESCALATION` | passes |
//! | quote absent | passes (a protective `MARKET` sell) | `QUOTE_UNUSABLE` | passes (a `LIMIT` needs none) | passes |
//! | quote stale or unhealthy | passes | `QUOTE_UNUSABLE` | `QUOTE_UNUSABLE` | passes |
//! | a loss-cutting exit ([`EXIT_QUOTE_FALLBACK_CAUSES`]) held or refused on the quote or the market's lane for [`EXIT_QUOTE_WAIT_NS`] that trading day (FIX-1028) | — | goes as the protective sell of the same cause (`PM_EXIT_QUOTE_FALLBACK`, once a day and cause): this column no longer applies to it | — | — |
//! | another sell of the account and instrument working | `EXIT_WORKING`, resting take-profits asked to cancel first; 10 s past the protection deadline `PROTECTION_OVERDUE`, escalated once with the working sells (audit #5 HIGH-3) | `EXIT_WORKING` | `EXIT_WORKING` | passes |
//! | a person's `BUY` of the account and instrument works — their `ADD`, their `NEW_ENTRY`, a part-filled one's remainder (lead decision 10, safety audit #7 F6) | passes — the protective exit cancels it with the lot's other buys | `HUMAN_BUY_WORKING`: never sent, so nothing of the person's is cancelled | passes | passes |
//! | a protective sell was refused and its backoff runs | `REISSUE_BACKOFF` (the refusal as detail) | passes | passes | passes |
//! | a discretionary exit of the same cause was refused and its wait runs | passes | `REISSUE_BACKOFF` (the refusal as detail) | passes | passes |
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
//! A person's protective command waits on its own (lead 6e 10-15, S1 · L1 ·
//! L2). A sell answering it — their market sell or their priced one — that
//! preflight or the venue refused never backs the lot's protection off: the
//! system's protective sell need not meet that refusal (a `BUY` a person
//! placed refuses their sell, `OPPOSITE_BUY_KEPT`, and the system's
//! protective exit cancels it), and backs itself off on its own refusal. The
//! command is acted on again after the same doubling wait, counted over its
//! own sells' refusals in a row — a lot-revision refusal the first time at
//! once — ended when the venue takes one of its sells or the lot fills, each
//! repeat escalated once (`REISSUE_BACKOFF`); a refusal the same exit would
//! meet again (`NON_RETRYABLE`) parks the command for the rest of its life
//! (`FAILED_TO_EXECUTE_PROTECTION`, once) — a person acts with a new command
//! once it resolved. Inside its wait the command lifts no park of the lot's;
//! [`ManageRuntime::protect_refusal`] states what it waits on.
//!
//! The system's discretionary exit (a full `EXIT` of a non-protective cause:
//! the anticipatory stop, `EXIT_BY_AVG`, a starter's invalidation) waits on
//! its own cause the same way (lead 6e 10-15): refused — a `BUY` a person
//! placed works on the pair (`OPPOSITE_BUY_KEPT`), or anything else — a sell
//! of that cause is not decided again before the doubling wait runs out
//! (the rows that keep it wanted re-sell on every print), counted over that
//! day's refusals in a row, ended when the venue takes one or the lot fills;
//! one the same exit would meet again (`NON_RETRYABLE`) waits for the lot's
//! shares to change. The episode is escalated once (`REISSUE_BACKOFF`): at
//! once when a person's `BUY` holds it or it parks — a person acts — else
//! when it repeats. The protective column is never held for it. A refusal of
//! preflight's quote check (`QUOTE_STALE`, `QUOTE_QUALITY_NOT_HEALTHY`,
//! `QUOTE_REQUIRED`) waits for the next fresh book instead (FIX-1025 D2, TNL
//! 10-23): the instrument's book newer than the refusal ends the wait, and
//! the sell is judged again on it; no newer book keeps the timer. A protective
//! sell meets no quote check (preflight exempts it), so none waits on one. The
//! loss-cutting ones ([`EXIT_QUOTE_FALLBACK_CAUSES`]: the `X` stop-loss, a
//! starter's invalidation, the anticipatory stop) wait on the market's data —
//! a gate hold or a preflight refusal on the quote or the market's lane — at
//! most [`EXIT_QUOTE_WAIT_NS`] that trading day, then go as the protective sell
//! of the same cause (FIX-1028, `PM_EXIT_QUOTE_FALLBACK`, once a day and
//! cause), on the next print, bar, closing-window tick or engine clock.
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
//! escalated `RECONCILE_UNREPRESENTABLE`. An answer the order-level books cannot state — a lot
//! that is not unknown — holds nothing (FIX-1025 A10, 정민님 2026-10-25): its buy is read again
//! ([`ManageRuntime::stuck_buy_intents`]), and the broker's holding row restates the lot's shares
//! and cost at its next guarded answer ([`ManageRuntime::restate_from_broker`]).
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
//! they were before it; a fact's applied cursor moves past it; and every other
//! lot proceeds — its decisions, protective ones first of all, come out of the
//! same call. A decision its own books refused is an internal fault (G3 8th
//! audit A-1 F-A, lead 10-19): escalated `GATE_DECISION_FAULT`, the decision dropped, the lot
//! not frozen — its protection is never held by it. The first fault of a lot's decision is
//! stated, a repeat at most once a minute with its count (safety recheck LOW 6): a fault that
//! repeats never ends its episode, so it is never silenced, nor stated on every tick.
//! A fact the books could not take — the broker contradicting them — is dropped the same way
//! and stated as the lot's fault (`GATE_DECISION_FAULT`, the fact and the refusal as detail),
//! never a freeze (FIX-1025 A10, 정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값";
//! lead decision (a) — our own ledger blocks nothing, a protective exit least of all): the lot
//! trades on, its later facts apply as they come, and the broker's holding row restates its
//! shares and cost at the next guarded answer ([`ManageRuntime::restate_from_broker`]). Any
//! lot's sell asks for no more than the broker holds of it (`AccountGates::sell_ceilings`,
//! `BROKER_HOLDING_SHORT` when it holds none). A sidecar written before this build that holds a
//! freeze is restored unfrozen ([`ManageRuntime::restore`]); the freeze's remaining machinery (a
//! frozen ticket, `frozen_ledger_only`, gate `g7c`) is never reached.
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
//! | structure level | `entry_structure_lo`, frozen when the lot opens: the scenario's `structure_floor` (the swing factory's stop floor — the support zone's low, else the breakout level; the legacy `structure_lo = _structure_stop`), kept only below the entry's limit (the legacy `< entry_px` guard); on a lot judged on `X` on the close, re-anchored once at the first fill to `min(X, average − 1 D1 ATR at entry)` while that stays over the hard stop (2026-10-29, `reanchor_x`; the scenario's `X` kept as `scenario_x` for the cushion); persisted in the sidecar | the scenario states none (an injected one without it, one attached before the field existed), or it is at or above the limit |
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
//! | US 계획 target 도달 (`TARGET_REACHED`) — **retired** (정민님 10-06 고정 익절 폐지, lead 6e 10-15: no judgment table emits it; the code stays readable on old tape rows) | on a US bar decision whose lattice did not hit the stop (③ first), before everything else it decides | the decidable close ≥ the target; a scenario without one (the S04 factory's `target = NONE`) never | `UsShadowBook._manage_one` step 2 (`last >= target`, filled there at the target; a `MARKET` sell here) |
//! | ① 선제손절 (`ANTICIPATORY_STOP`) | on a bar decision whose lattice sent nothing but a raise or an add | the decision's own close is the [`ANTICIPATORY_CONFIRM_POLLS`]th or later in a row under the level (`below_streak`, counted as above) ∧ the session's `tick_rvol` — decidable — ≥ [`ANTICIPATORY_RVOL_MIN`]; an unknown RVOL holds | `anticipatory_exit.evaluate_anticipatory_exit` (`AnticipatoryParams` 3 · 1.5) |
//! | ③ 종가확정 이탈 = the §4-1 `X` confirmation (`STRATEGY.md` §7-1 "③ 종가확정 이탈(= X 확인)", 51f87cd4a): a `SWING_PM_V3` lot's closing judgement, "Invalidation model" — the judgement of a lot without the model on its structural level by 0.5 % (`CLOSE_CONFIRM_BREAK`) is retired (K3, d61bc613e; the cause stays readable on old tape rows) | every tick of the KR closing-auction window — the dated closing call auction up to its completion, 15:20–15:30 on a regular day, while orders match — on the instrument's latest print of the same trading day ([`ManageRuntime::on_close_confirm`]) | `print < X × (1 − invalidation_confirm_buffer_bps)` ("Invalidation model") | `close_confirm_break.close_confirm_window_due` (the window); the legacy's `decide_support_lost(…, 0.5)` on a structural level is not followed |
//!
//! ③ judges the last continuous-session price (no trade prints during the KR
//! call auction): its `MARKET` sell goes into the auction and fills at the
//! close. A lot that holds nothing yet withdraws its working entry instead,
//! which no order gate holds. In the US an X-model lot is judged once, at its
//! judgement instant ("Invalidation model").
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
//! | EXIT_BY_AVG | the confirmed break decides the whole lot's exit by the print against the lot's average ([`exit_by_avg`]): under it `EXIT_BY_AVG_STOP_LOSS` (reason `THESIS_INVALIDATED`), at or above it `EXIT_BY_AVG_TAKE_PROFIT` (reason `TAKE_PROFIT`); a discretionary `MARKET` sell into the call, never held by kill, A11 or VI. Held by another gate it stays decided (`x_exit` in the sidecar) and every later print tries it again; a lot holding nothing yet withdraws its entry. `EXIT_BY_AVG_STOP_LOSS` held or refused on the market's data waits at most [`EXIT_QUOTE_WAIT_NS`] (60 s) that trading day, then goes as the protective `MARKET` sell of the same cause — on the next print, closing-window tick or engine clock (FIX-1028) |
//! | indicators | never invalidate: ③.42 still needs a close under `X`, ① still runs in `X`'s focus zone only, and no leg is refused for them |
//! | main entry | the legs stay (no `MAIN_WITHDRAWS_LEGS`) — the plan was sized for every tranche at once |
//! | legs | leave by structure only — no time ends them (정민님 10-06; before the first fill the candidate's Horizon bounds the plan). A leg whose `DAY` order the venue ended unfilled (`REAPED`, nothing bought, `CANCELLED` with no cancel asked here) is re-armed on a later trading day at the same price and size (`RungRearmed`, cause `LADDER_REARM`) while no EXIT_BY_AVG is decided and the kill latch is clear; the gap rule then judges it as any planned leg. A leg a kill, a pyramid arm or an exit withdrew is not re-armed |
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
//! rounded up, as the reducer raises it) stays below the new average. Both
//! markets, by the same rules (정민님 2026-10-21 "미장 불타기 켜라", §7-1 US
//! 관리): a US instrument has no VI ([`ViState::NotApplicable`] passes), its
//! window is the US `REGULAR` session and its prices the US tick grid. The add then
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
//! otherwise, as for an entry) — **not** the per-instrument notional cap: 불타기
//! may take the instrument past 30 % of the capital base (정민님 2026-10-21
//! "불타기는 예외"; the absorption add and a holding revision's legs stay held
//! to it — the account's 30 %, or a ladder profile lot's own, 정민님 X6); the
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
//! | the lot's own entry (a single entry, a starter, a setup ladder's first tranche), the main entry | [`ADD_CLOSE_LEAD_NS`] before the regular session ends — resting into the KR closing call auction it would fill at the call's single price, an entry in the call (review C2) — the pre-open order window keeps it for the opening auction (FIX-1021 A3); a VI call no longer withdraws it (FIX-1021: its limit caps the single price; `ENTRY_VI_HALT` stays for old records); the unfilled end returns the candidate to `WATCH` | `ENTRY_WINDOW_CLOSED` |
//! | the lot's own resting entry | before the regular open (the five minutes up to it: KR 08:55, the US 09:25 ET) a fresh open estimate — the KRX opening call's expected price, the US pre-market's last traded minute — at or under the lot's `X` (FIX-1025 D6, §2 D9 갭다운 보호): the opening auction would fill it into a broken setup; the unfilled end returns the candidate to `WATCH`. No estimate, or a stale one, withdraws nothing: recorded once a session (`LADDER_OPEN_ESTIMATE_MISSING`) | `LADDER_ENTRY_OPEN_GAP_BELOW_X` |
//! | a chase entry — the lot's own entry whose limit lies above `E`, a starter's main entry | on a print over its own limit (FIX-1025 D7, §2 D10; ladder w3r): the break ran past the price it may pay, so the remainder is not left to fill on a later dip; a partial fill keeps its shares. The 10 s unfilled cancel (`ENTRY_UNFILLED_CANCELLED`, w3c) is gone — the order otherwise rests its session — and is read in old records only | `LADDER_ENTRY_CHASE_EXCEEDED` |
//! | a ladder leg | never by the clock (FIX-1025 H3, 정민님 O3 10-25 "다리는 시나리오가 살아 있는 동안"): it rests through the close — a V2 plan's legs lie in `[X, E)`, so the closing call's single price fills none under `X` — its `DAY` order ends with the session and an X-model leg is re-armed the next session (ladder l7), laid again within one entry ATR of the price (l11, C4); a starter lot's leg ends at its expiry. It leaves on the scenario's end, the lot's, or the stop rising to it (l8c). `LEG_WINDOW_CLOSED` (w4, until 10-25) is read in old records only | — |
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
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, local_minute, market_tz};
use stock_data::feature_registry::SemVer;
use stock_data::indicators::{ema_series, wilder_atr};
use stock_data::intraday::session_elapsed_fraction;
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
    AccountKey, DenyReason, ESCALATE_TIER_NS, IntentId, LotId, OrderEvent, OrderSession,
    PreflightQuote, PriceBand, StrategyId, StrategyIntent, TimeInForce,
};

use crate::execution::extended_hours::ExtendedWindow;
use stock_features::ExtendedTape;
use stock_position::policies::focus::{
    self as focus_kernel, FocusEvent, FocusLevel, LevelKind, NextTakeProfit, Observation,
};
use stock_position::policies::forecast::{
    ExitForecastParams, ForecastInputs, compute_exit_forecast,
};
use stock_position::policies::ladder::{LadderAddFacts, LadderFacts, LadderParams};
use stock_position::policies::pyramid::PyramidParams;
use stock_position::{
    BrokerTruth, EntryOpen, EntryOrder, FillId, ForecastLean, HoldPolicy, KillState,
    LadderQuantities, LadderRung, LadderStage, OrderId, PlannedLadder, PolicyContext,
    PositionError, PositionEvent, PositionIntent, PositionPhase, PositionPolicy, PositionState,
    PromotionGate, Purpose, Ratio, ReasonCode, ReconciledOrder, Reservation, ReservationClass,
    RevisedLeg, Rule, RungId, RungKind, RungStatus, Side, Sleeve, StrategyParams, Tp1Anchor,
    Transition, reduce_position,
};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::config::digest;
use stock_runtime::event::EventId;
use stock_runtime::queue::PriorityClass;
use stock_runtime::tape::{DecisionStep, NumericObservation, StepItem, StepKind, TapeLink};
use stock_strategy::VerifiedPackage;
use stock_strategy::playbook::profile::StockGrade;
use stock_strategy::policy_params::{
    ExitPriority, ExitRung, PPM, PositionPolicyParams, SwingLadderParams, SwingPmParams,
    Tp1Anchor as DeclaredAnchor, exit_policy_priority, position_policy_params,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_stream::facts::NormalizedFact;

use super::derive::{
    SESSION_ACTIVITY, SESSION_START_NS, SESSION_TURNOVER, SESSION_VOLUME, SETUPS, TICK_RVOL,
};
pub use super::forecast_inputs::ForecastContext;
use super::forecast_inputs::indicator_rsi;
use super::plan::{ADV_PARTICIPATION_BP, entry_intent_id, is_suffixed_lot, lot_suffix};
use super::scan::{EntryIntentDraft, fact_event_id};
pub use super::vi::{VI_RESUME_HOLD_NS, ViState, ViUnknown};
use super::{BarStore, CompletedBar, TruthView, bar_timeframe};
use crate::execution::ExecutionPlan;

pub(in crate::composition) mod judge;
mod profile;
mod rollback;
mod sidecar;
mod view;

pub use rollback::{
    SIDECAR_NOTHING_TO_ROLL_BACK, SIDECAR_ROLLBACK_LEFTOVER, SIDECAR_ROLLBACK_STOP_LINES,
    SIDECAR_ROLLED_BACK, SidecarRollback, rollback_sidecar,
};
pub use sidecar::{
    SIDECAR_ALREADY_CONVERTED, SIDECAR_CONVERTED, SIDECAR_JUDGE, SIDECAR_LEGACY, SidecarConversion,
    SidecarRefusal, convert_sidecar,
};
pub use view::{FREEZE_CLEAR, FREEZE_FROZEN, FREEZE_MACHINE, LotFreeze, LotTraces, Trace};
// T2.5: a take-profit's rest band, one declaration the desk's `sell_slot` reads too.
pub use judge::{
    BandBasis, NEAR_STOP_DISARM_ATR_PPM, TP_ARM_ATR_PPM, TpWindow, leg_rearms, near_stop_price,
    nearer_stop, tp_window,
};

// ── constants ────────────────────────────────────────────────────────────────

/// `PM_PROTECTION` budget in milliseconds: a breach the lattice did not answer
/// within it falls back to a protective exit. `[U]` prior — 20× the 50 ms host
/// tick, a backstop only — until the S-9 `POSITION` SLA measures it
/// (`WAVE2_CONTRACT` §6).
pub const PM_PROTECTION_MS: u32 = 1_000;

/// How long past its protection deadline a protective sell still held behind a working sell
/// waits before the hold escalates `PROTECTION_OVERDUE` (gate `g17d`, audit #5 HIGH-3, lead 6e
/// 10-15): a venue's cancel acknowledgement slower than a second is normal, ten seconds past
/// the deadline is stuck. The hold is the same before and after — the sell goes the moment the
/// cancel is acknowledged.
pub const PROTECTION_OVERDUE_GRACE_MS: u32 = 10_000;

/// How long after a protective sell was last held behind a working sell a take-profit touch
/// order of its account and instrument is not sent (safety audit #6 LOW-1, lead 6e 10-15): a
/// person's protective command and a filing's sell are presented again on every call, so the
/// wait is refreshed while they wait and the touch order cannot take the shares back between
/// a cancel-first's acknowledgement and the protective sell. `[U]` prior: thirty seconds — many
/// ticks, so one slow tick does not lift it; an episode that ended without a sell (its command
/// expired) delays the line at most this long, never locks it.
pub const PROTECT_WAITING_NS: i64 = 30_000_000_000;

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

/// The system's loss-cutting discretionary exits — `MARKET` sells of the whole lot that the gate
/// and preflight hold on the market's data while a protective sell passes — which wait on that
/// data at most [`EXIT_QUOTE_WAIT_NS`] (FIX-1028): the close-confirmed `X` break's stop-loss
/// (`EXIT_BY_AVG_STOP_LOSS`), a starter's invalidation exit (`THESIS_INVALIDATED`, exit `x6c`/`x6`)
/// and the anticipatory stop (`ANTICIPATORY_STOP`, exit `x5`). `EXIT_BY_AVG_TAKE_PROFIT` is not one:
/// a take-profit held on a stale quote leaves the stop in place.
pub const EXIT_QUOTE_FALLBACK_CAUSES: [Cause; 3] = [
    Cause::ExitByAvgStopLoss,
    Cause::ThesisInvalidated,
    Cause::AnticipatoryStop,
];

/// 2026-10-28 (the coordinator's F, limiting item 6's hold): the trading session a lot's
/// non-structural exit was first held on a live entry, and the instant — the hold lasts one M15
/// bar ([`ENTRY_LIVE_HOLD_NS`]) from it, once a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryLiveHold {
    date: NaiveDate,
    since_ns: i64,
}

/// One M15 bar: the longest a lot's non-structural exit waits on a live entry in a session.
const ENTRY_LIVE_HOLD_NS: i64 = 15 * 60 * 1_000_000_000;

/// A loss-cutting exit's re-entry cooldown on the lot it closed (2026-10-28, lead decision on the
/// 10-28 entry diagnosis — 000080 re-bought 4 minutes after its stop-loss, 028670 the next day;
/// [`ManageMemory::cooldown`]): the closing sell's cause and instant. It persists with the closed
/// lot, so a restart restores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReentryCooldown {
    /// The closing sell's cause code (`EXIT_BY_AVG_STOP_LOSS` …).
    pub cause: String,
    /// The instant the lot closed, UTC ns.
    pub exit_at_ns: i64,
}

/// Whether a lot closed by a sell of `cause` starts its instrument's re-entry cooldown (2026-10-28,
/// lead decision; the owner 22:0x on 000080's 10-23 protective stop that sold flat after fees — a
/// stop is a stop): every closing sell — the loss-cutting ones ([`EXIT_QUOTE_FALLBACK_CAUSES`]), a
/// protective stop wherever it filled, over the average too — but the take-profit family:
/// `EXIT_BY_AVG_TAKE_PROFIT`, the zone's and the band's rejection take-profits, the band's unclear
/// half, the day surge's part, TP1 / TP2 and FLOW-1018's TP2 line, the scenario target and a
/// person's take-profit line.
fn starts_cooldown(cause: Cause) -> bool {
    !matches!(
        cause,
        Cause::ExitByAvgTakeProfit
            | Cause::ZoneRejectTakeProfit
            | Cause::BandRejectTakeProfit
            | Cause::BandUnclearHalf
            | Cause::DaySurgePart
            | Cause::Tp1Part
            | Cause::Tp2TakeProfit
            | Cause::TargetReached
            | Cause::HumanTp
            | Cause::Rule(Rule::TakeProfit1 | Rule::TakeProfit2)
    )
}

/// The cause code a `pm:` sell's intent id names (`pm:<lot>:<CODE>:<decided_at_ns>`), for a sell
/// whose ticket the lot does not hold (2026-10-28 item 7: every `EXIT` note names its cause).
fn intent_cause_code(intent_id: &str) -> Option<&str> {
    let rest = intent_id.strip_prefix("pm:")?;
    let mut parts = rest.rsplit(':');
    let at = parts.next()?;
    let code = parts.next()?;
    (at.bytes().all(|byte| byte.is_ascii_digit())
        && !code.is_empty()
        && code
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_'))
    .then_some(code)
}

/// How long a loss-cutting exit ([`EXIT_QUOTE_FALLBACK_CAUSES`]) waits on the market's data
/// before it goes as the protective sell, in ns (FIX-1028, KR-PAPER-1 006280 2026-10-26/27: its
/// `X` stop-loss, decided 15:20 on 10-26, was held two sessions on `MARKET_QUALITY_NOT_HEALTHY`
/// and ~40 `QUOTE_STALE` refusals): measured from its cause's first hold or refusal of the trading
/// day for the quote (`QUOTE_UNUSABLE`, preflight's `QUOTE_STALE`, `QUOTE_QUALITY_NOT_HEALTHY`,
/// `QUOTE_REQUIRED`) or the market's lane (`STALE_ESCALATION`, preflight's
/// `MARKET_QUALITY_NOT_HEALTHY`, `MARKET_STALE`), inside the regular session's matching window.
/// Since 2026-11-03 check 8 passes a sell that only reduces the lot on a `STALE` lane (with
/// `EXEC_MARKET_STALE_RISK_REDUCING_ONLY`), so this wait starts on a `STALE` lane only through the
/// manage gate's `STALE_ESCALATION`; `MISSING`, `UNSUPPORTED` and `CONFLICTED` lanes still refuse.
/// Past it, while the data still holds it, the next decision on the lot — a print, a bar, the
/// closing-window tick, or the engine clock ([`ManageRuntime::on_clock`]) — sells it as the
/// protective sell of the same cause, which preflight passes on a stale or unhealthy quote and
/// market (checks 8 and 13) and the venue sends as the protective `MARKET` sell it already sends
/// (KR: `OrderPrice::Market`; US: the marketable limit under the plan's reservation price). Every
/// other gate a protective sell meets stays: kill (it refuses no exit), a working sell
/// (`EXIT_WORKING`), the durable ledger and the broker's holding, the lot's protective backoff.
/// `[U]` prior: one minute — the discretionary backoff's cap — then no longer.
pub const EXIT_QUOTE_WAIT_NS: i64 = 60 * 1_000_000_000;

/// The record of a loss-cutting exit that waited out the market's data and goes as the
/// protective sell ([`EXIT_QUOTE_WAIT_NS`]); once a trading day and cause.
pub const EXIT_QUOTE_FALLBACK: &str = "PM_EXIT_QUOTE_FALLBACK";

/// The record of an entry ATR frozen after the entry ([`ManageRuntime::fill_entry_atr`],
/// OVERHAUL-1103 item 1): a lot whose entry froze no daily ATR takes the one of the sessions
/// before its entry date, once.
pub const PM_ENTRY_ATR_FILLED: &str = "PM_ENTRY_ATR_FILLED";

/// The candidate's why_not marker when its entry order ended with nothing
/// filled (`ScanRuntime::release_order`).
pub const ENTRY_UNFILLED: &str = "ENTRY_ORDER_ENDED_UNFILLED";

/// The candidate's why_not marker when a starter lot's main entry ended with
/// nothing filled (`ScanRuntime::release_order`).
pub const MAIN_UNFILLED: &str = "MAIN_ENTRY_ENDED_UNFILLED";

/// The pullback geometry's band above a line, in basis points of its price (`STRATEGY.md` §5-1
/// "band 1.0%"; `plan::ChaseArchetype::Pullback`): a person's leg's take-profit reach
/// (`take_profit.rs`) and the `leg_arming_ceiling` value. A system leg no longer waits for it -
/// it rests once the starter filled (ladder row l11, 2026-10-22).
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
    /// A sell held because the broker's holding of the pair, less the pair's other lots'
    /// ledgers, is none of the lot's shares (FIX-1025 A10, 정민님 2026-10-25: the broker's
    /// holding is the answer) — a sell never asks for shares the broker does not hold; a
    /// holding short of the ledger but above none is sold, at the holding.
    #[serde(rename = "BROKER_HOLDING_SHORT")]
    BrokerHoldingShort,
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
    /// Escalation: an execution fact the lot's books cannot take — the broker
    /// contradicting them: a reducer refusal of it, shares moving after the lot
    /// closed. The lot is frozen, every decision about it held but a protective
    /// sell (G3 8th audit A-1 F-A, lead 10-19 — at the lesser of the ledger's
    /// and the broker's shares) until a reconciliation states truth its books
    /// agree with (module doc, "Contradictions"). Recorded once per episode.
    #[serde(rename = "LOT_CONTRADICTION")]
    LotContradiction,
    /// Escalation (G3 8th audit A-1 F-A, lead 10-19): a decision the lot's own
    /// books refused — an internal fault (a reducer refusal of the decision, a
    /// contract the package cannot produce, a price off its grid). The decision
    /// is dropped and the lot is not frozen: its next decisions, protective ones
    /// first, go on. Recorded the first time, then at most once a minute with its count while
    /// it repeats (a repeating fault never ends its episode; G3 8th safety recheck LOW 6).
    #[serde(rename = "GATE_DECISION_FAULT")]
    DecisionFault,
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
    /// blocks never stand in its way. Also (audit #3 LOW-1) a protective sell
    /// the venue refuses as one order whatever the wait ([`NON_RETRYABLE`]):
    /// recorded once, the code as detail, and parked until a person acts on
    /// the lot or its shares change.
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
    /// §9-5 (lead 6e 10-14, gate g4l; 8th audit I1-A, 10-15): the account's frames travel the
    /// live execd's link and what its outbox still takes this tick
    /// ([`ManageRuntime::set_live_room`]: its room less the frames the tick already gathered) is
    /// less than the request sends — its order, and a protective sell's cancels of the resting
    /// reduces it asks first. Every such
    /// request, a protective sell included, is held: one frame past the room would refuse the
    /// whole tick, every other account's with it. A breach still arms the protection deadline
    /// and the sell goes on the first tick with room; the deadline's sell still held is
    /// escalated, once. The broker-side backup stop (§9-4) stands meanwhile, less the shares a
    /// person's resting sell holds. A cancel — a kill's or a drain's reap of a resting buy, an
    /// exit's withdrawal of a working one included — is a frame too, and takes the same room at
    /// the call's end ([`flush_cancels`], audit #3 MED-3): one that does not fit stays wanted,
    /// recorded once, sent on the first call with room.
    #[serde(rename = "LIVE_OUTBOX_FULL")]
    LiveOutboxFull,
    /// Audit #5 HIGH-3 (lead 6e 10-15, gate `g17d`): the protective sell is still held behind a
    /// working sell of its account and instrument [`PROTECTION_OVERDUE_GRACE_MS`] past its
    /// protection deadline — the wait `EXIT_WORKING` is until then, escalated: recorded once,
    /// the working sells and their cancels as detail. The resting sells are asked to cancel
    /// first as at `g17p`; an attempt whose answer was lost is execd's to drive again, never
    /// asked a second time here (safety audit #6 HIGH-1).
    #[serde(rename = "PROTECTION_OVERDUE")]
    ProtectionOverdue,
    /// The judgment layer could not decide: a row of a machine or of the gate stopped at an
    /// atom whose input is unknown (`hold` U meaning) — nothing sent, the causes named in the
    /// detail (`<machine>.<row>: <atom>=<cause>,…`).
    #[serde(rename = "UNJUDGED")]
    Unjudged,
    /// A buy of a pair a person's sell rests on (`plan/impl/STAGE-BOUNDARIES.md` §9-3, audit #5
    /// HIGH-2, lead 6e 10-15): their priced or timed `REDUCE` / `EXIT`, or their take-profit's
    /// touch order, works for the account and instrument — Toss refuses (409) every buy of the
    /// pair beside it, and the system never cancels a person's sell to make room. A machine's
    /// buy holds (gate `g17h`); a person's waits, its TTL permitting.
    #[serde(rename = "HUMAN_SELL_RESTING")]
    HumanSellResting,
    /// The system's discretionary exit beside a person's `BUY` of the pair (lead decision 10,
    /// safety audit #7 F6): their `ADD`, their `NEW_ENTRY` or a part-filled one's remainder works
    /// for the account and instrument, and only the system's protective exit cancels a person's
    /// buy — a discretionary exit would reap it with the lot's working buys, and the venue
    /// refuses a sell beside one it must not cancel (`OPPOSITE_BUY_KEPT`). Held, never sent,
    /// until it ends (gate `g17b`); the buy named as detail.
    #[serde(rename = "HUMAN_BUY_WORKING")]
    HumanBuyWorking,
    /// The judgment layer's shape cannot carry the lot's memory (lead 6e 10-15, the containment):
    /// its sidecar is written in the older document, which still reads, and this is escalated
    /// once — the call, the snapshot and the tick go on, every other lot's protection with them.
    /// The refusal as detail.
    #[serde(rename = "SIDECAR_UNREPRESENTABLE")]
    SidecarUnrepresentable,
    /// 2026-10-28 (정민님 21:5x "익절 전에 판단 한 번 하는 거 아닌가?", item 6): a machine's
    /// non-structural exit — a protective stop, the TP1 guard's stop or a giveback at a stop raised
    /// over the lot's hard stop, the price still over that hard stop — held while an entry of the
    /// instrument is armed or triggered and its `X` is under the price
    /// ([`InstrumentGates::entry_live_x`]), at most one M15 bar a session (the coordinator's F); the
    /// hard stop still protects, and the loss-cutting exits ([`EXIT_QUOTE_FALLBACK_CAUSES`]), the X
    /// and H judgments and a disclosure's go at once.
    #[serde(rename = "PM_EXIT_HELD_ENTRY_LIVE")]
    EntryLive,
    /// Escalation (정민님 2026-11-03 "증권사를 따라가야지"): an answer about the lot's own order
    /// its fills could not book was taken at the broker's holding of the pair, which is the
    /// lot's alone ([`adopted_truth`]) — its shares and 매입평균가 are the lot's now. The detail
    /// is the lot's note: what changed, from what to what, and why fills could not book it.
    /// Recorded at each adoption.
    #[serde(rename = "LOT_BROKER_ADOPTED")]
    LotBrokerAdopted,
    /// Escalation (정민님 2026-11-03): an answer about the lot's own order its fills could not
    /// book, beside a broker holding of the pair that is not the lot's alone (another lot, a
    /// person's mark) or that the answer cannot be stated at — the lot keeps its books, its
    /// protection runs on its own shares, and the detail states the broker's shares, the lot's
    /// and those outside it. Recorded once an episode.
    #[serde(rename = "LOT_BROKER_UNADOPTED")]
    LotBrokerUnadopted,
    /// Escalation (정민님 2026-11-03): a system lot, the pair's only one, whose shares differ
    /// from the broker's holding across [`DIVERGED_ANSWERS`] distinct guarded broker answers in
    /// a row — what adoption and the broker restatement did not close. Recorded once an episode
    /// ([`ManageRuntime::escalate_diverged`]).
    #[serde(rename = "LOT_BROKER_QTY_DIVERGED")]
    LotBrokerQtyDiverged,
}

impl HoldReason {
    /// Every reason, in declaration order.
    pub const ALL: [HoldReason; 44] = [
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
        HoldReason::BrokerHoldingShort,
        HoldReason::CorporateActionSuspected,
        HoldReason::LedgerBehind,
        HoldReason::ReissueBackoff,
        HoldReason::ReconcileUnrepresentable,
        HoldReason::LotContradiction,
        HoldReason::DecisionFault,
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
        HoldReason::LiveOutboxFull,
        HoldReason::ProtectionOverdue,
        HoldReason::Unjudged,
        HoldReason::HumanSellResting,
        HoldReason::HumanBuyWorking,
        HoldReason::SidecarUnrepresentable,
        HoldReason::EntryLive,
        HoldReason::LotBrokerAdopted,
        HoldReason::LotBrokerUnadopted,
        HoldReason::LotBrokerQtyDiverged,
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
            HoldReason::BrokerHoldingShort => "BROKER_HOLDING_SHORT",
            HoldReason::CorporateActionSuspected => "CORPORATE_ACTION_SUSPECTED",
            HoldReason::LedgerBehind => "LEDGER_BEHIND",
            HoldReason::ReissueBackoff => "REISSUE_BACKOFF",
            HoldReason::ReconcileUnrepresentable => "RECONCILE_UNREPRESENTABLE",
            HoldReason::LotContradiction => "LOT_CONTRADICTION",
            HoldReason::DecisionFault => "GATE_DECISION_FAULT",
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
            HoldReason::LiveOutboxFull => "LIVE_OUTBOX_FULL",
            HoldReason::ProtectionOverdue => "PROTECTION_OVERDUE",
            HoldReason::Unjudged => "UNJUDGED",
            HoldReason::HumanSellResting => "HUMAN_SELL_RESTING",
            HoldReason::HumanBuyWorking => "HUMAN_BUY_WORKING",
            HoldReason::SidecarUnrepresentable => "SIDECAR_UNREPRESENTABLE",
            HoldReason::EntryLive => "PM_EXIT_HELD_ENTRY_LIVE",
            HoldReason::LotBrokerAdopted => "LOT_BROKER_ADOPTED",
            HoldReason::LotBrokerUnadopted => "LOT_BROKER_UNADOPTED",
            HoldReason::LotBrokerQtyDiverged => "LOT_BROKER_QTY_DIVERGED",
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
    /// A person's `ADD` to the lot (`plan/impl/STAGE-BOUNDARIES.md` §9-3, U5d): a pyramid rung of
    /// the shares they asked, under the reducer's pyramid rules ([`ManageRuntime::on_human_add`]).
    HumanAdd,
    /// A person's `STOP_RAISE` of the lot's stop (`plan/impl/STAGE-BOUNDARIES.md` §9-3, U8):
    /// raise-only ([`ManageRuntime::on_human_stop_raise`]).
    HumanStopRaise,
    /// A person's take-profit line touched (`plan/impl/STAGE-BOUNDARIES.md` §9-3, audit #5
    /// HIGH-2): the lot's whole quantity as one `LIMIT` `DAY` reduce at their line while the bid
    /// touches it (`judge::tp_watch_tick`, [`EntryOpening::take_profit`]).
    HumanTp,
    /// `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산: an adverse DART filing
    /// usable since the lot's entry (`disclosure.rs`).
    AdverseDisclosure,
    /// FLOW-1018 §1-5: a reduce filing (감자·불성실공시·유증·CB/BW) usable since the lot's entry —
    /// a third of the lot, once per filing, a discretionary reduce (`judge::disclosure_tick`).
    AdverseReduce,
    /// `STRATEGY.md` §7-1 조기청산 ① 선제손절: [`ANTICIPATORY_CONFIRM_POLLS`]
    /// decisions in a row closed under the frozen structural level, the last
    /// one on an RVOL of at least [`ANTICIPATORY_RVOL_MIN`] (module doc,
    /// "Early exits").
    AnticipatoryStop,
    /// `STRATEGY.md` §7-1 조기청산 ③ 종가확정 이탈: in the KR closing-auction
    /// window the last print is under the frozen structural level by more
    /// than 0.5 % — retired with the V1-V3 grids (K3); the code stays for the records written
    /// under it.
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
    /// D3 (`STRATEGY.md` §7-3 "새 E·새 다리", lead 10-14): a zone breakout's holding revision
    /// laid its new legs (`PositionEvent::LadderRevised`), or recorded why they wait or never
    /// came (`judge::zone`).
    LadderRevised,
    /// §4-1 the closing judgement of `X` itself, never a sell: a judgement
    /// the print could not support (held `DATA_NOT_ACTIONABLE`), and the
    /// judged print set beside the day's actual close (module doc,
    /// "Invalidation model"); since 2026-10-29 (the position-management audit's
    /// 6(b)) also `X` re-anchored at the first fill, or kept there (`reanchor_x`).
    InvalidationJudgement,
    /// STR-32 §2 PB-BRK 실패 돌파: since 2026-10-29 (the position-management
    /// audit's #8) a completed D1 close under the pivot less half the lot's D1 ATR
    /// at entry, on a D1 bar ended after the breakout bar ([`d1_breakout_failed`],
    /// the exit table's `breakout_failed_d1`) — the whole lot leaves before the
    /// failure rides down to `H`.
    FailedBreakout,
    /// TRADING-PIPELINE §12-1 (lead 46 2026-10-13): the planned and resting ladder legs a
    /// zone breakout withdraws — the zone machine starts there, legs filled or not
    /// (`judge::zone`).
    LegsWithdrawnOnZoneBreakout,
    /// §19 ① (정민님 2026-10-13): a strong resistance band rejected the price over the lot's
    /// average — the whole lot takes its profit (`judge::zone`).
    ZoneRejectTakeProfit,
    /// §19 ⑨ (정민님 2026-10-13, lead 46 17:3x): a held playbook lot's core invalidation that
    /// withdraws the legs not yet filled (`PM_INVALID_<playbook>_<n>`, [`invalid_step`]); its
    /// raises are the PM variant's proposal, recorded under the same code.
    PlaybookInvalid(stock_strategy::playbook::pm::Invalidation),
    /// 정민님 결정 ⑦ (2026-10-13): an extended session's cumulative low went
    /// under the stop in force less [`EXT_BREACH_ATR_PPM`] of the lot's entry
    /// ATR — the protective sell goes out in that session (`judge::ext`).
    AfterHoursBreach,
    /// TRADING-PIPELINE §12-1 "존이 바뀔 때마다 근거" (CODEMAP A5): the record of one zone event
    /// ([`ZoneMark`]) — a PM link with no order and no stop under it (`judge::zone`).
    Zone(ZoneMark),
    /// FLOW-1018 §1-7: the TP1 guard's stop — the guarded shares sold at or under its line
    /// (exit `x3g`, a protective partial sell).
    Tp1GuardStop,
    /// Owner ticket design 2026-10-19: a person's higher stop line — the shares of every line of
    /// theirs above the lot's stop that a print reached, sold at or under it (exit `x3h`, a
    /// protective partial sell, [`stop_line_sale_qty`]).
    HumanStopLine,
    /// Owner ticket design 2026-10-19: the lot's unfilled legs at or under the highest stop line
    /// a person raised, withdrawn — a planned one written off, a working one asked to cancel:
    /// they would buy under a stop.
    LegWithdrawnBelowStop,
    /// Lead decision 2 (10-19): the lot's unfilled legs a person's `LOT_LINES` did not keep,
    /// withdrawn — a planned one written off, a working one asked to cancel (`HUMAN_CANCEL`).
    LegWithdrawnByPerson,
    /// FLOW-1018 §1-7: TP2 touched — the guarded shares as one `LIMIT` `DAY` reduce at the line
    /// (`judge::take_profit`).
    Tp2TakeProfit,
    /// FLOW-1018 §1-7: a TP1 record ([`stock_strategy::playbook::tp1::Tp1Mark`]) — the lines
    /// drawn, the guard set, deferred or waived, the legs withdrawn, the guard covering the lot.
    Tp1(stock_strategy::playbook::tp1::Tp1Mark),
    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': a profile record
    /// ([`stock_strategy::playbook::profile::ProfileMark`]) — the profile set or promoted, a strong
    /// band's judgment, the day surge, the rebuy watch (`profile`).
    Profile(stock_strategy::playbook::profile::ProfileMark),
    /// FLOW-1018 §1-7 '프로필': a strong band's confirmed rejection at a profit — the whole lot's
    /// discretionary take-profit (exit `x11`, kept decided until it goes: `x11r`).
    BandRejectTakeProfit,
    /// FLOW-1018 §1-7 '프로필': a swing lot's unclear verdict at a strong band — half the lot's
    /// take-profit, the TP1 guard's shares when the guard is set (exit `x12`, once a lot).
    BandUnclearHalf,
    /// FLOW-1018 §1-7 '프로필': a day lot's surge — a third's take-profit on the surge itself (exit
    /// `x13`, once a lot; 2026-10-29: the break-even it waited for, pm `b8s`, is gone).
    DaySurgePart,
    /// 2026-10-29 (the lead's PM-1, the YouTube rulebook): a playbook lot's TP1 reached — its first
    /// partial, a swing lot's third or a day lot's half (exit `x14s`, `x14d`, once a lot); the rest's
    /// stop goes to break-even once it sold (pm `b2be`).
    Tp1Part,
}

impl Cause {
    /// Stable contract string: the rung's own code, or the path's.
    pub const fn code(self) -> &'static str {
        match self {
            Cause::Rule(rule) => rule.code(),
            Cause::ProtectionDeadline => "PROTECTION_DEADLINE",
            Cause::HumanProtect => "HUMAN_PROTECT",
            Cause::HumanReduce => "HUMAN_REDUCE",
            Cause::HumanAdd => "HUMAN_ADD",
            Cause::HumanStopRaise => "HUMAN_STOP_RAISE",
            Cause::HumanTp => "HUMAN_TP",
            Cause::AdverseDisclosure => "ADVERSE_DISCLOSURE",
            Cause::AdverseReduce => "ADVERSE_REDUCE",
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
            Cause::LadderRevised => "LADDER_REVISED",
            Cause::InvalidationJudgement => "INVALIDATION_JUDGEMENT",
            Cause::FailedBreakout => "FAILED_BREAKOUT",
            Cause::LegsWithdrawnOnZoneBreakout => "LEGS_WITHDRAWN_ON_ZONE_BREAKOUT",
            Cause::ZoneRejectTakeProfit => "PM_TP_ZONE_REJECT",
            Cause::PlaybookInvalid(it) => it.code(),
            Cause::AfterHoursBreach => "AFTER_H_BREACH",
            Cause::Zone(mark) => mark.code(),
            Cause::Tp1GuardStop => "TP1_GUARD_STOP",
            Cause::HumanStopLine => "EXIT_HUMAN_STOP_LINE",
            Cause::LegWithdrawnBelowStop => "LADDER_LEG_WITHDRAWN_BELOW_STOP",
            Cause::LegWithdrawnByPerson => "LADDER_LEG_WITHDRAWN_BY_PERSON",
            Cause::Tp2TakeProfit => "PM_TP2_TAKE_PROFIT",
            Cause::Tp1(mark) => mark.code(),
            Cause::Profile(mark) => mark.code(),
            Cause::BandRejectTakeProfit => "EXIT_BAND_REJECT_TAKE_PROFIT",
            Cause::BandUnclearHalf => "EXIT_BAND_UNCLEAR_HALF",
            Cause::DaySurgePart => "EXIT_DAY_SURGE_PART",
            Cause::Tp1Part => "EXIT_TP1_PART",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<Cause, ManageError> {
        Ok(match code {
            "PROTECTION_DEADLINE" => Cause::ProtectionDeadline,
            "HUMAN_PROTECT" => Cause::HumanProtect,
            "HUMAN_REDUCE" => Cause::HumanReduce,
            "HUMAN_ADD" => Cause::HumanAdd,
            "HUMAN_STOP_RAISE" => Cause::HumanStopRaise,
            "HUMAN_TP" => Cause::HumanTp,
            "ADVERSE_DISCLOSURE" => Cause::AdverseDisclosure,
            "ADVERSE_REDUCE" => Cause::AdverseReduce,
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
            "LADDER_REVISED" => Cause::LadderRevised,
            "INVALIDATION_JUDGEMENT" => Cause::InvalidationJudgement,
            "FAILED_BREAKOUT" => Cause::FailedBreakout,
            "LEGS_WITHDRAWN_ON_ZONE_BREAKOUT" => Cause::LegsWithdrawnOnZoneBreakout,
            "PM_TP_ZONE_REJECT" => Cause::ZoneRejectTakeProfit,
            "AFTER_H_BREACH" => Cause::AfterHoursBreach,
            "TP1_GUARD_STOP" => Cause::Tp1GuardStop,
            "EXIT_HUMAN_STOP_LINE" => Cause::HumanStopLine,
            "LADDER_LEG_WITHDRAWN_BELOW_STOP" => Cause::LegWithdrawnBelowStop,
            "LADDER_LEG_WITHDRAWN_BY_PERSON" => Cause::LegWithdrawnByPerson,
            "PM_TP2_TAKE_PROFIT" => Cause::Tp2TakeProfit,
            "EXIT_BAND_REJECT_TAKE_PROFIT" => Cause::BandRejectTakeProfit,
            "EXIT_BAND_UNCLEAR_HALF" => Cause::BandUnclearHalf,
            "EXIT_DAY_SURGE_PART" => Cause::DaySurgePart,
            "EXIT_TP1_PART" => Cause::Tp1Part,
            other => match (
                stock_strategy::playbook::pm::Invalidation::from_code(other),
                ZoneMark::from_code(other),
                stock_strategy::playbook::tp1::Tp1Mark::from_code(other),
                stock_strategy::playbook::profile::ProfileMark::from_code(other),
            ) {
                (Some(it), _, _, _) => Cause::PlaybookInvalid(it),
                (None, Some(mark), _, _) => Cause::Zone(mark),
                (None, None, Some(mark), _) => Cause::Tp1(mark),
                (None, None, None, Some(mark)) => Cause::Profile(mark),
                (None, None, None, None) => Cause::Rule(Rule::from_code(other)?),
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
    /// The registered code of the error that refused it (gate `g19r`'s `error` argument, lead 6e
    /// 10-14: `NUMERIC_OVERFLOW`, `SCALE_MISMATCH`, `STOP_OFF_TICK_GRID`, a live cap's) — the
    /// desk words it from the registry; the hold's sentence is the log's.
    pub error: Option<&'static str>,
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
    /// STR-31 v1.15-b (lead 46), retired with the T4 entry hold (FIX-1021 §2-3, 2026-10-21):
    /// no ladder row asks it any more; the records that carry it still read.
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
    /// the next session as an expired one is (ladder l7); a starter lot's
    /// leg ends as at its expiry.
    #[serde(rename = "LEG_WINDOW_CLOSED")]
    LegWindowClosed,
    /// STR-32 WP8, retired with its clock row w3c (FIX-1025 D7, §2 D10): a trigger entry
    /// still unfilled 10 s after it was sent was cancelled. No ladder row asks it any more —
    /// a chase entry is cancelled when a print runs past its limit
    /// ([`CancelReason::EntryChaseExceeded`]); the records that carry it still read.
    #[serde(rename = "ENTRY_UNFILLED_CANCELLED")]
    EntryUnfilledCancelled,
    /// FIX-1021 A3: the lot's resting entry, nothing bought yet, is withdrawn when a print
    /// reaches its hard stop `H` — the scenario is dead ([`CandidateMove::Invalidated`]); never a
    /// sell, and a lot holding shares is the exit table's (③).
    #[serde(rename = "LADDER_ENTRY_INVALIDATED")]
    EntryInvalidated,
    /// A scoped kill (lead 46 2026-10-13) — the lot's strategy or instrument —
    /// withdraws the lot's resting buys, as the account's kill does
    /// (`KILL_RESTING_BUY`); its sells keep working.
    #[serde(rename = "KILL_SCOPE_RESTING_BUY")]
    KillScopeRestingBuy,
    /// A person's `ORDER_CANCEL` of their order (`plan/impl/STAGE-BOUNDARIES.md` §9-3 U8;
    /// [`ManageRuntime::on_human_cancel`]): asked again, as a machine's, while the venue refuses.
    #[serde(rename = "HUMAN_CANCEL")]
    HumanCancel,
    /// A person's `ORDER_MODIFY`: their order cancelled to be replaced once the cancel is
    /// acknowledged. A refused one is not asked again — the order stands.
    #[serde(rename = "HUMAN_MODIFY")]
    HumanModify,
    /// The bid left a person's take-profit line's rest band before its touch order filled (§9-3,
    /// audit #5 HIGH-2; T2.5: under `line − TP_ARM`, or the line itself on the touch fallback —
    /// `judge::take_profit`): the order is withdrawn and the line watched again — it rests only
    /// while the bid is near the line.
    #[serde(rename = "HUMAN_TP_UNTOUCHED")]
    HumanTpUntouched,
    /// The bid under a person's take-profit line is unknown while its touch order works — no
    /// usable quote or book (§9-3, safety audit #6 MED-2): the order is withdrawn fail-closed,
    /// so the broker-side backup stop gets its shares back, and the line is watched again once
    /// a bid is known.
    #[serde(rename = "HUMAN_TP_UNQUOTED")]
    HumanTpUnquoted,
    /// A person moved their take-profit's line (`TP_LINE`, or `ORDER_MODIFY` of its touch
    /// order): the touch order at the old line is withdrawn; the new line is watched.
    #[serde(rename = "HUMAN_TP_MOVED")]
    HumanTpMoved,
    /// A person retired their take-profit's line (`TP_LINE` with none): the touch order at it
    /// is withdrawn and nothing is watched any more.
    #[serde(rename = "HUMAN_TP_RETIRED")]
    HumanTpRetired,
    /// FLOW-1018 §1-7: the bid left TP2's rest band before its touch order filled — withdrawn,
    /// TP2 watched again (it rests only while the bid is near it).
    #[serde(rename = "TP2_UNTOUCHED")]
    Tp2Untouched,
    /// FLOW-1018 §1-7: the bid under TP2 is unknown while its touch order works — withdrawn
    /// fail-closed, TP2 watched again once a bid is known.
    #[serde(rename = "TP2_UNQUOTED")]
    Tp2Unquoted,
    /// T2.5 (lead decision 2026-10-18): the bid came within `NEAR_STOP_DISARM` of the nearer stop
    /// line of a person's take-profit's shares while its touch order works — withdrawn, so the
    /// shares go back to the broker-side backup stop and the protective sell is never queued
    /// behind it; the line is watched again.
    #[serde(rename = "HUMAN_TP_NEAR_STOP")]
    HumanTpNearStop,
    /// T2.5: the bid came within `NEAR_STOP_DISARM` of the TP1 guard's line while TP2's touch
    /// order works — withdrawn, the guard's shares back to the backup stop; TP2 watched again.
    #[serde(rename = "TP2_NEAR_STOP")]
    Tp2NearStop,
    /// G2 strategy audit M7 (lead 10-18): the first grade decided the lot day — a pullback of a B
    /// or C stock enters once without its ladder (H1) — so its resting ladder legs are withdrawn
    /// (the planned ones written off); the shares filled stay, managed as a day lot.
    #[serde(rename = "LADDER_DAY_PROFILE_WITHDRAWS_LEGS")]
    DayProfileWithdrawsLegs,
    /// G3 8th audit A-2 N-3 (lead 10-19): a partial sale on a venue that refuses the pair's buy
    /// beside its sell (Toss — it would cancel them itself, unnamed): the system's working buys of
    /// the pair — ladder legs, the main entry, adds, an entry's remainder — are withdrawn first,
    /// named; a person's buys stay (the venue refuses the sale beside them).
    #[serde(rename = "LADDER_PART_SALE_WITHDRAWS_BUY")]
    PartSaleWithdrawsBuy,
    /// Owner ticket design 2026-10-19: a person raised a stop line to or over a working leg of
    /// their lot (or its entry's remainder): it is withdrawn — it would buy under a stop — and
    /// never re-armed.
    #[serde(rename = "LADDER_LEG_WITHDRAWN_BELOW_STOP")]
    LegWithdrawnBelowStop,
    /// Owner ticket design 2026-10-19: a person's resting take-profit yields to their lot's leg
    /// the price came to — one side of the pair at a time (a buy is held beside a person's
    /// resting sell, gate `g17h`): withdrawn, and placed again once the leg is done.
    #[serde(rename = "LADDER_HUMAN_TP_YIELDS_TO_LEG")]
    HumanTpYieldsToLeg,
    /// Lead int75 A (10-19, safety recheck HIGH): a discretionary exit or a reduce was decided while
    /// the pair's working sell is a resting take-profit (a person's ticket line rests on Shadow and
    /// paper whatever the bid): the take-profit is withdrawn first (gate `g17c`) and the decided
    /// sell goes once the venue answers — never held behind it for the session.
    #[serde(rename = "LADDER_TP_YIELDS_TO_EXIT")]
    TpYieldsToExit,
    /// FIX-1025 D6 (§2 D9, 정민님 O7 갭다운 보호): before the open — KR 08:55, US 09:25 ET — the
    /// instrument's open estimate (`ExtendedTapeBook::open_estimate`: the KRX expected price, the
    /// US pre-market's last minute) is fresh and at or under the scenario's `X`: the resting entry
    /// that bought nothing is withdrawn so the opening auction cannot fill it into a broken
    /// setup; its unfilled end returns the candidate to `WATCH`. No estimate, or a stale one, is
    /// recorded and withdraws nothing. Never a sell.
    #[serde(rename = "LADDER_ENTRY_OPEN_GAP_BELOW_X")]
    EntryOpenGapBelowX,
    /// FIX-1025 D7 (§2 D10): a print ran past the own limit of a working buy that chases above
    /// `E` — the lot's own breakout entry, a starter's main entry: the remainder is cancelled
    /// rather than left to fill on a later dip the break never confirmed; a partial fill keeps its
    /// shares, nothing filled returns the candidate to `WATCH`. Never a sell.
    #[serde(rename = "LADDER_ENTRY_CHASE_EXCEEDED")]
    EntryChaseExceeded,
    /// OVERHAUL-1103 O-21: a corporate action moved the instrument's price basis — a split, a
    /// bonus or rights issue, a capital reduction, a spin-off — between the candidate's scenario
    /// and now: the lot's resting entry, nothing bought, rests at a price of the old basis and is
    /// withdrawn; the candidate closes (`STRUCTURE_LOST`, `SCENARIO_BASIS_MOVED`). Never a sell.
    #[serde(rename = "LADDER_ENTRY_BASIS_MOVED")]
    EntryBasisMoved,
}

impl CancelReason {
    /// Every reason, for the code a table row names.
    pub const ALL: [CancelReason; 35] = [
        CancelReason::KillRestingBuy,
        CancelReason::DrainRestingBuy,
        CancelReason::ExitWithdrawsBuy,
        CancelReason::ProtectCancelFirst,
        CancelReason::MainWithdrawsLegs,
        CancelReason::PyramidWithdrawsPlan,
        CancelReason::AddOutOfProfit,
        CancelReason::AddWindowClosed,
        CancelReason::AddViHalt,
        CancelReason::EntryHoldWithdrawn,
        CancelReason::DisclosureWarnFreeze,
        CancelReason::EntryWindowClosed,
        CancelReason::EntryViHalt,
        CancelReason::LegWindowClosed,
        CancelReason::EntryUnfilledCancelled,
        CancelReason::EntryInvalidated,
        CancelReason::KillScopeRestingBuy,
        CancelReason::HumanCancel,
        CancelReason::HumanModify,
        CancelReason::HumanTpUntouched,
        CancelReason::HumanTpUnquoted,
        CancelReason::HumanTpMoved,
        CancelReason::HumanTpRetired,
        CancelReason::Tp2Untouched,
        CancelReason::Tp2Unquoted,
        CancelReason::HumanTpNearStop,
        CancelReason::Tp2NearStop,
        CancelReason::DayProfileWithdrawsLegs,
        CancelReason::PartSaleWithdrawsBuy,
        CancelReason::LegWithdrawnBelowStop,
        CancelReason::HumanTpYieldsToLeg,
        CancelReason::TpYieldsToExit,
        CancelReason::EntryOpenGapBelowX,
        CancelReason::EntryChaseExceeded,
        CancelReason::EntryBasisMoved,
    ];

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
            CancelReason::EntryInvalidated => "LADDER_ENTRY_INVALIDATED",
            CancelReason::KillScopeRestingBuy => "KILL_SCOPE_RESTING_BUY",
            CancelReason::HumanCancel => "HUMAN_CANCEL",
            CancelReason::HumanModify => "HUMAN_MODIFY",
            CancelReason::HumanTpUntouched => "HUMAN_TP_UNTOUCHED",
            CancelReason::HumanTpUnquoted => "HUMAN_TP_UNQUOTED",
            CancelReason::HumanTpMoved => "HUMAN_TP_MOVED",
            CancelReason::HumanTpRetired => "HUMAN_TP_RETIRED",
            CancelReason::Tp2Untouched => "TP2_UNTOUCHED",
            CancelReason::Tp2Unquoted => "TP2_UNQUOTED",
            CancelReason::HumanTpNearStop => "HUMAN_TP_NEAR_STOP",
            CancelReason::Tp2NearStop => "TP2_NEAR_STOP",
            CancelReason::DayProfileWithdrawsLegs => "LADDER_DAY_PROFILE_WITHDRAWS_LEGS",
            CancelReason::PartSaleWithdrawsBuy => "LADDER_PART_SALE_WITHDRAWS_BUY",
            CancelReason::LegWithdrawnBelowStop => "LADDER_LEG_WITHDRAWN_BELOW_STOP",
            CancelReason::HumanTpYieldsToLeg => "LADDER_HUMAN_TP_YIELDS_TO_LEG",
            CancelReason::TpYieldsToExit => "LADDER_TP_YIELDS_TO_EXIT",
            CancelReason::EntryOpenGapBelowX => "LADDER_ENTRY_OPEN_GAP_BELOW_X",
            CancelReason::EntryChaseExceeded => "LADDER_ENTRY_CHASE_EXCEEDED",
            CancelReason::EntryBasisMoved => "LADDER_ENTRY_BASIS_MOVED",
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
#[derive(Clone, Debug, Default)]
pub struct ManageGates {
    /// The host guard has fenced the runtime writer (the runner passes the
    /// host's own verdict): a call that takes gates refuses as a whole.
    pub writer_fenced: bool,
    /// The host is draining or stopping: protective exits only.
    pub draining: bool,
    /// Per account id.
    pub accounts: BTreeMap<String, AccountGates>,
}

/// The live link's frame budget the runner states before a call (§9-5, gate g4l;
/// [`ManageRuntime::set_live_room`]) — not `live_add_room`'s `LiveRoom`, what a live account's
/// declared caps leave an add.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveFrameRoom {
    /// The accounts whose frames travel the live link: the live accounts while it is open
    /// (`DurableExecution::link_for_account`).
    pub accounts: BTreeSet<String>,
    /// The frames its outbox still takes: its room less every live frame the tick gathered so
    /// far.
    pub frames: u64,
}

/// One account's side of the gates, as the runner reads it.
#[derive(Clone, Debug)]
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
    /// LIVE-12): the broker's holding. Absent = no ceiling beyond the ledger. For a lot frozen
    /// on a contradiction (G3 8th F-A, safety recheck MED 2 and 3), also the broker's holding
    /// less the pair's other open lots' ledgers — from an answer observed since the freeze and
    /// still valid only. For every lot (FIX-1025 A10), the broker's holding of the pair less
    /// the other lots' ledgers, from a valid answer that states it; a sell at none of it is
    /// held [`HoldReason::BrokerHoldingShort`].
    pub sell_ceilings: BTreeMap<String, Qty>,
    /// Lot id -> why a frozen lot's sell is capped at its ledger alone: no broker holding
    /// observed since the freeze and still valid (G3 8th safety recheck MED 3, lead 10-19). A
    /// protective sell it decides records `GATE_FROZEN_SELL_LEDGER_ONLY` with it.
    pub frozen_ledger_only: BTreeMap<String, String>,
    /// Lot id -> what a price of this session is judged against for a capital action
    /// the lot has not taken (`plan/LIVE.md` LIVE-12 3b): absent for a lot already
    /// re-based since its prior close, or one without a prior close.
    pub corporate_watch: BTreeMap<String, CorporateWatch>,
    /// Per instrument id; an instrument not listed is judged as
    /// [`InstrumentGates::UNKNOWN`].
    pub instruments: BTreeMap<String, InstrumentGates>,
    /// The feature layer's inputs of the account's instruments at the tick, as the runner read
    /// them (`stock_features::Sources`): the broker's reconciliation rows, each quote and the
    /// runner's quote age limit, the KR VI answers and designation fields, the last material
    /// market event, each instrument's disclosure input, the M1 lane's receipt, and the regular
    /// sessions the layer's calendar reads. A judgment takes its instrument's part
    /// (`Sources::subset`) and adds what its event carries (bars, the session's activity, an
    /// extended session's tape).
    pub sources: stock_features::Sources,
    /// A paper account's instruments its tradable list does not hold: their adds hold
    /// (`paper_not_tradable`, `PAPER_NOT_TRADABLE`); empty for a Shadow account.
    pub untradable: BTreeSet<String>,
    /// The account's instruments with a capital action of a held lot unresolved, or this
    /// session's prices suspected of one (LIVE-12, 3b), and why: their adds hold
    /// (`ca_unresolved`).
    pub capital_actions: BTreeMap<String, String>,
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
    /// FLOW-1018 §1-9 (lead 10-18 · 10-19): the account's venue refuses a buy of a pair while a
    /// sell of it works — its venue's capability (`BrokerVenue::refuses_buy_beside_sell`: Toss,
    /// `409 opposite-pending-order-exists`); the Shadow venue and KIS 모의투자 take both. A held
    /// lot's planned ladder leg or main entry then waits for the sell to end (gate `g17t`)
    /// instead of being refused at the venue.
    pub opposite_buy_refused: bool,
    /// A live account's declared order caps as the tick found them
    /// ([`super::plan::LiveCaps`]): every add is held to them ([`live_add_room`]); `None` for
    /// every other account.
    pub live_caps: Option<super::plan::LiveCaps>,
    /// Instruments whose new risk is refused now, and why — the A11
    /// disclosure gate (`disclosure::entry_gate`) blocked or unknown. Read by
    /// a planned add only.
    pub add_blocks: BTreeMap<String, String>,
    /// FLOW-1018 §1-1 (T1.1; G2 strategy audit H3, lead 10-18 — "잡주 거르개를 못 넘으면 등급 무관
    /// 진입 없음", every new risk): instruments a junk rule holds for now, and the rule
    /// (`junk_filter::judge_at`, the runner's): a held lot's every new buy — main entry, ladder
    /// leg, pyramid, zone and absorption adds — holds at gate `g12ja`; its management and its
    /// sells never read it. A filter not judged is absent.
    pub junk_blocks: BTreeMap<String, String>,
    /// FLOW-1018 §1-5 rule 4 (G2 audit MED 6, lead 10-18): each frozen lot's freezing filings,
    /// every one, by position (the runner's `lot_freezes`) — the absorption add's warn-freeze
    /// exception holds only when they are all its own filing ([`freeze_exempts`]).
    pub freeze_filings: BTreeMap<String, Vec<String>>,
    /// Free cash at the account's money scale (`CapitalView::cash_available`)
    /// a planned add reserves against, as read once for the tick; every buy a
    /// call of the same decision instant reserved is deducted before the next
    /// (module doc, "Pyramiding"). `None` = unknown, no add.
    pub cash_available: Option<Money>,
    /// The venue's `BUY` commission rate (`FeeSchedule`'s), the fee budget a
    /// planned add reserves; `None` = unknown, no add.
    pub buy_commission: Option<Fixed>,
    /// `AccountSnapshot::capital_base` — `cash_available + pending + Σ held
    /// notional` — the denominator of the per-instrument notional cap an
    /// absorption add and a holding revision's legs are held to (`plan.rs`
    /// "Sizing"; a pyramid add is exempt, 정민님 2026-10-21); `None` =
    /// unknown, none of them.
    pub capital_base: Option<Money>,
    /// The per-instrument notional cap, ppm of [`AccountGates::capital_base`]
    /// (`PlanPolicy::limits.per_instrument_ppm`, `STRATEGY.md` §6 30 %), of
    /// an absorption add and a holding revision's legs — not of a pyramid add
    /// (정민님 2026-10-21); `None` = unknown, none of them.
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
    /// 2026-10-28 (정민님 21:5x, item 6 — it replaces the retired T4 entry hold's field; the
    /// coordinator's F): the lowest `X` (the scenario's structure floor) of the instrument's open
    /// candidates, of any strategy, whose entry is `ARMED` or `TRIGGERED` (the runner reads the
    /// scan's registry); `None` = no such signal, or none states an `X`. A machine's non-structural
    /// exit of the instrument's lot waits on it only while that `X` is under the price, one M15
    /// bar a session (`judge::effect`, [`HoldReason::EntryLive`]).
    pub entry_live_x: Option<Price>,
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
        entry_live_x: None,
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
    /// The playbook a person chose for their lot (`plan/impl/STAGE-BOUNDARIES.md` §9-3 X3,
    /// `composition::human`): `PB_PULL` or `PB_BRK`, granted to that lot alone — its PM variant,
    /// zone machine and core invalidation, a PB-BRK lot's breakout pivot `E`. `None` for every
    /// other entry; one on a lot not pinned to `HUMAN_MANUAL` is refused.
    pub playbook: Option<stock_strategy::playbook::Playbook>,
    /// A person's take-profit line (`plan/impl/STAGE-BOUNDARIES.md` §9-3, `HUMAN_TP`; audit #5
    /// HIGH-2): a line management watches ([`ManageRuntime::on_clock`]), never an order resting
    /// at the broker. Set by a person's `NEW_ENTRY` (the runner's `place_entry`), then by their
    /// `TP_LINE` ([`ManageRuntime::on_human_tp_line`]); a machine's lot has no fixed
    /// take-profit (10-06).
    pub take_profit: Option<Price>,
    /// A person's ticket (owner ticket design 2026-10-19, `composition::human::entry`): their stop
    /// lines (the lowest the scenario's stop), take-profit lines, invalidation line and the
    /// plan's rungs that are theirs. `None` for every other entry.
    pub ticket: Option<&'a TicketLines>,
    /// The hard stop the plan was sized on when the initial-stop floor (정민님 2026-10-22,
    /// `plan::PlanBatch::entry_stops`) put it under the scenario's stop: the lot opens with it.
    /// Kept only strictly under the scenario's stop, above zero and below the limit, at the
    /// limit's scale (the floor only widens before the entry); `None` = the scenario's stop.
    pub stop: Option<Price>,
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
    /// A person's ticket (owner ticket design 2026-10-19): the entry is their first leg, the
    /// legs below theirs at their prices and shares (the plan frozen
    /// [`LadderQuantities::DeclaredRising`]: the quantities are the person's), the 1R every leg
    /// filled and stopped at the lowest stop line. No main entry; the legs follow the ladder's
    /// band and re-arm rules and live until they fill, a stop line rises to them, the lot closes
    /// or the person withdraws them.
    Person,
}

impl LadderOrigin {
    /// The lot's entry is its own first tranche (a setup ladder, a profile, a person's ticket).
    const fn is_setup(self) -> bool {
        matches!(
            self,
            LadderOrigin::Setup | LadderOrigin::Profile { .. } | LadderOrigin::Person
        )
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
/// 결정 ⑦, `extended_tape.rs`): the session, its minutes as of the decision
/// (the feature layer reads the low), and the broker's window holding the
/// decision instant, if any (`execution::extended_hours`).
#[derive(Clone, Copy, Debug)]
pub struct ExtendedMark<'a> {
    /// The market.
    pub market: MarketId,
    /// The runtime's instrument id.
    pub instrument: &'a str,
    /// The session's kind (`extended_tape`'s names: `KRX_AFTER_MARKET`,
    /// `NXT_PRE`, `NXT_AFTER`, `US_PRE`, `US_AFTER`).
    pub session_kind: &'static str,
    /// The local trading date the session belongs to.
    pub session_date: NaiveDate,
    /// The session's start and its minutes, or why none.
    pub tape: &'a ExtendedTape,
    /// The highest bucket generation read (the fact a sale names).
    pub generation: Option<u64>,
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
    /// How the person priced and timed the sell (§9-3 `order_type`, `limit_price`, `tif`);
    /// `None` = the marketable protective sell, for the day.
    pub sell: Option<HumanSell>,
}

/// A person's `ADD` to a held lot as the runner presents its handoff
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-3, U5d): the shares they asked, at their limit or a market
/// buy's ceiling, for their time in force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HumanAddRequest {
    /// The command.
    pub command_id: String,
    /// `<account>:<lot>`.
    pub position_id: String,
    /// Shares to buy, whole.
    pub quantity: Qty,
    /// The order's limit: the person's, or a market buy's ceiling
    /// (`composition::human::market_ceiling`).
    pub limit: Price,
    /// The price the add takes now (safety audit #7 F4, lead 6e 10-15): a market buy's best ask
    /// — what its ceiling chases from —, a `LIMIT`'s limit, or the ask under it (a marketable
    /// limit fills at the ask). `AGENTS.md` §2's line reads the lower of it and
    /// [`HumanAddRequest::limit`]: a limit above a stop the ask is not above would fill under
    /// that stop.
    pub reservation: Price,
    /// Its time in force.
    pub tif: TimeInForce,
    /// The popup's second amount confirmation, carried on the intent.
    pub confirm_high_value: bool,
    /// The add's legs after the first (owner ticket design 2026-10-19): each strictly below the
    /// one before it, above the lot's highest stop line, on the market's tick grid — planned on
    /// the lot once the first is sent (`HumanLegsPlanned`), taken by the ladder as any planned
    /// leg. Empty = the order alone.
    pub legs: Vec<TicketLine>,
    /// The instrument's fresh bid at the tick, at the lot's price scale (audit #4 MED-1,
    /// 10-15): fed to the lot as its mark before the add is judged, so "in profit" (no 물타기,
    /// `AGENTS.md` §2) is the market's price now — what the lot would sell at — never a mark an
    /// earlier bar left.
    pub mark: Price,
    /// Recorded on the order's link beside its own numbers: a market buy's reservation and cap.
    pub evidence: Vec<NumericObservation>,
}

/// What became of a person's `ADD` ([`ManageRuntime::on_human_add`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HumanAddOutcome {
    /// Sent: the add's intent id.
    Sent(String),
    /// Not sent, the lot untouched: why, as a code — `LOT_UNKNOWN`, `LOT_NOT_OPEN`,
    /// `LOT_CONTRADICTION`, `LOT_EXITING`, `PLAN_LIVE`, `ADD_LIVE`, `SELL_WORKING`,
    /// `PRICE_SCALE`, `PROTECTION_DUE`, `BELOW_INVALIDATION` (at or under the stop), a live cap's
    /// (`LIVE_ORDER_NOTIONAL_CAP`, `LIVE_DAILY_NEW_RISK_CAP`), or a hold reason's (`ADD_REFUSED` —
    /// the reducer's add rules —, `CASH_SHORT`) — and what exactly.
    Refused {
        /// The code.
        code: String,
        /// What exactly.
        detail: String,
    },
    /// Not sent yet, by what clears by itself: a person's sell rests on the pair
    /// (`HUMAN_SELL_RESTING`, §9-3, audit #5 HIGH-2 — never cancelled for the add) — and what
    /// exactly. The runner holds the add back, its TTL permitting.
    Waits {
        /// The code.
        code: String,
        /// What exactly.
        detail: String,
    },
}

/// A person's `STOP_RAISE` of a held lot's stop as the runner presents its handoff
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-3, U8; lead 6e 10-15): the stop they dragged the line to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StopRaiseRequest {
    /// The command.
    pub command_id: String,
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The new stop, at the lot's price scale.
    pub stop: Price,
}

/// What became of a person's `STOP_RAISE` ([`ManageRuntime::on_human_stop_raise`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopRaiseOutcome {
    /// Raised: the stop it was, if any.
    Raised {
        /// The stop before.
        from: Option<Price>,
    },
    /// Not raised, the lot untouched: why, as a code — `LOT_UNKNOWN`, `LOT_NOT_OPEN`,
    /// `LOT_CONTRADICTION`, `PRICE_SCALE`, `STOP_NOT_POSITIVE`, `STOP_NOT_ABOVE` (raise-only),
    /// or the books' refusal (`STOP_REFUSED`) — and what exactly.
    Refused {
        /// The code.
        code: String,
        /// What exactly.
        detail: String,
    },
}

/// A person's `LOT_LINES` of a held lot as the runner presents its handoff (owner ticket design
/// 2026-10-19, lead 10-19): the sections it replaces — absent is unchanged — taken whole or not
/// at all ([`ManageRuntime::on_human_lot_lines`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotLinesRequest {
    /// The command.
    pub command_id: String,
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The new stop lines, highest first; `None` = unchanged.
    pub stops: Option<Vec<TicketLine>>,
    /// The new take-profit lines, lowest first (empty = none); `None` = unchanged.
    pub tps: Option<Vec<TicketLine>>,
    /// The invalidation line set (`Some(Some)`) or cleared (`Some(None)`); `None` = unchanged.
    pub invalidation: Option<Option<Price>>,
    /// The lot's unfilled legs of the person's kept, by price and shares (lead decision 2,
    /// 10-19): every other one is withdrawn — a planned one written off, a working one asked to
    /// cancel; `None` = unchanged. A kept leg names one of the lot's (`EXEC_LEG_UNKNOWN`).
    pub keep_legs: Option<Vec<TicketLine>>,
}

/// What became of a person's `LOT_LINES` ([`ManageRuntime::on_human_lot_lines`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LotLinesOutcome {
    /// Applied: the lines before and after, as a cause reads them.
    Applied {
        /// `<before> -> <after>`, section by section.
        detail: String,
    },
    /// Not applied, the lot untouched: why, as a code — `LOT_UNKNOWN`, `LOT_NOT_OPEN`,
    /// `LOT_CONTRADICTION`, `LOT_EXITING`, `PRICE_SCALE`, `SELL_WORKING` (a stop line's own sale
    /// works), `STOP_REFUSED` (the books'), `EXEC_LINE_QTY_MISMATCH`, `EXEC_STOP_LINE_LOWERED`,
    /// `EXEC_PLAYBOOK_ONE_STOP_LINE`, `EXEC_TP_QTY_OVER`, `EXEC_TP_UNDER_STOP`,
    /// `EXEC_LINE_OFF_TICK`, `EXEC_INVALIDATION_OUT_OF_RANGE`, `EXEC_LINES_UNCHANGED` — and what
    /// exactly.
    Refused {
        /// The code.
        code: String,
        /// What exactly.
        detail: String,
    },
}

/// A person's command that asked an order's cancel (`plan/impl/STAGE-BOUNDARIES.md` §9-3 U8; lead
/// 6e 10-15), kept on the order's record ([`ManageRuntime::on_human_cancel`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HumanCancelMark {
    /// The command: an `ORDER_CANCEL` or an `ORDER_MODIFY`.
    pub command_id: String,
    /// An `ORDER_MODIFY`'s: the order is replaced once its cancel is acknowledged.
    pub modify: bool,
    /// The venue refused a correction's cancel: the order stands, and it is not asked again.
    pub refused: bool,
    /// The system's own reason to withdraw the order, come after the person's cancel was asked
    /// (audit #5 MED-1): a correction does not replace it — what the system withdraws stays
    /// withdrawn. Absent until one comes, so every mark written before it reads as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<CancelReason>,
}

/// What became of a person's cancel of an order ([`ManageRuntime::on_human_cancel`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HumanCancelOutcome {
    /// Asked, marked as the command's: it goes at the end of the call when the venue holds
    /// the order and the account's link has room for it ([`ManageRuntime::set_live_room`]).
    Asked,
    /// The system already withdraws the order — its own cancel wanted, or an attempt in
    /// flight it did not ask (execd's): the code of why (`CANCEL_IN_FLIGHT` for the latter).
    /// Nothing asked: a correction never puts back what the system pulled.
    Withdrawing {
        /// The cancel reason's code.
        reason: String,
    },
    /// Another person's command is cancelling or correcting the order.
    Busy {
        /// That command.
        by: String,
    },
    /// The order ended — filled, cancelled or rejected — before anything was asked.
    Ended {
        /// Its state.
        state: OrderState,
    },
    /// No lot management holds sent the order.
    Unknown,
}

/// What became of a person's take-profit line on a lot ([`ManageRuntime::on_human_tp_line`]:
/// `TP_LINE`, or `ORDER_MODIFY` of the line's touch order; §9-3, audit #5 HIGH-2): set, moved or
/// retired — a touch order resting at the old line asked to cancel (`HUMAN_TP_MOVED`,
/// `HUMAN_TP_RETIRED`) — or left as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TpLineOutcome {
    /// A line on a lot that kept none.
    Set {
        /// The line.
        to: Price,
    },
    /// The line moved.
    Moved {
        /// The line before.
        from: Price,
        /// The line now.
        to: Price,
    },
    /// The line retired: nothing is watched any more.
    Retired {
        /// The line it was.
        from: Price,
    },
    /// Nothing changed: why, as a code — `LOT_UNKNOWN`, `LOT_CLOSED`, `TP_NONE`, `PRICE_SCALE`,
    /// `TP_NOT_POSITIVE`, `TP_OFF_TICK`, `TP_UNCHANGED` — and what exactly.
    Refused {
        /// The code.
        code: String,
        /// What exactly.
        detail: String,
    },
}

/// Whether `intent_id` is a person's take-profit touch order's (`HUMAN_TP`, §9-3): the decision's own
/// spelling, `pm:<lot>:HUMAN_TP:<ns>` — what the host's order read marks
/// (`OrderControl::take_profit`) and the desk shows.
pub fn is_take_profit_intent(intent_id: &str) -> bool {
    let mut tail = intent_id.rsplitn(3, ':');
    let at = tail.next();
    let cause = tail.next();
    intent_id.starts_with("pm:")
        && cause == Some(Cause::HumanTp.code())
        && at.is_some_and(|at| !at.is_empty() && at.bytes().all(|byte| byte.is_ascii_digit()))
}

/// What management knows of one order's cancel ([`ManageRuntime::order_cancel`]): what the
/// runner follows a person's correction on (§9-3 U8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderCancelView {
    /// The order's state as the last fact left it; `None` = never observed.
    pub state: Option<OrderState>,
    /// The cancel wanted, and why.
    pub wanted: Option<CancelReason>,
    /// A cancel attempt went — sent here or seen by execd — and the venue has not refused it.
    pub sent: bool,
    /// The person's command that asked it.
    pub mark: Option<HumanCancelMark>,
}

/// What an add's order goes out as beyond its price and shares (U5d): a machine's add is `DAY`
/// and confirms no high value ([`OrderTerms::MACHINE`]); a person's is theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OrderTerms {
    tif: TimeInForce,
    high_value: bool,
}

impl OrderTerms {
    const MACHINE: OrderTerms = OrderTerms {
        tif: TimeInForce::Day,
        high_value: false,
    };
}

/// A person's sell as they priced and timed it (`plan/impl/STAGE-BOUNDARIES.md` §9-3
/// `REDUCE` / `EXIT` order fields). Priced or timed, it rests as a reduce of the shares it names
/// — the whole lot for an `EXIT` — which every protective decision cancels first
/// (`cancel_first`, as a take-profit's) and which never stops one; at the market for the day it
/// is the protective sell it always was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HumanSell {
    /// The limit price, at the market's price scale; `None` = at the market.
    pub limit: Option<Price>,
    /// Its time in force (`DAY`, KR `OPG`, US `CLS`).
    pub tif: TimeInForce,
}

impl HumanSell {
    /// Priced (a `LIMIT`) or timed (not the day): placed as the person stated, not as the
    /// protective chain's market sell.
    pub const fn rests(&self) -> bool {
        self.limit.is_some() || !matches!(self.tif, TimeInForce::Day)
    }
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
    /// A code the judgment layer records for a lot: a decision's own record, never a hold
    /// (`UNKNOWN_PASSED`: an unknown a sell went through, lead 6e — property 12).
    Recorded {
        /// The lot.
        position_id: String,
        /// The decision it is of.
        cause: Cause,
        /// The reason registry's text form — `CODE`, or `CODE{name=value,…}` with its arguments
        /// (`UNKNOWN_PASSED{row=…}`, `LADDER_REVISE_WAIT_<why>{revision_link=…}`): the runner
        /// keeps the code alone as the record's reason and the arguments in its detail's `args`
        /// (`Runner::registry_parts`).
        code: String,
        /// What it names: the gate's row and each unknown atom with its cause.
        detail: Option<String>,
        /// The order it is of, where one is — a person's add a `RISK_BUDGET_SETTLED` settles —
        /// written as the record's evidence `intent_id`.
        intent_id: Option<String>,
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
}

impl CandidateMove {
    /// The candidate it moves.
    pub const fn candidate(&self) -> &CandidateId {
        match self {
            CandidateMove::Active { candidate }
            | CandidateMove::Released { candidate, .. }
            | CandidateMove::Ordered { candidate, .. }
            | CandidateMove::TriggerReleased { candidate, .. }
            | CandidateMove::Invalidated { candidate, .. }
            | CandidateMove::LotClosed { candidate, .. } => candidate,
        }
    }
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
    /// The notes the call's facts and decisions stated of their lots (`lot_note`, FIX-1025 B4):
    /// an entry's grounds at its first fill, an exit's reason at the close, a stop raise's.
    pub notes: Vec<LotNoteDraft>,
}

/// What a lot note says (`lot_note.kind`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoteKind {
    /// The entry's grounds, at its first bought share.
    Entry,
    /// The exit's reason, at the lot's close.
    Exit,
    /// A raise of the stop, at its decision.
    StopRaise,
}

impl NoteKind {
    /// `ENTRY`, `EXIT` or `STOP_RAISE`.
    pub const fn code(self) -> &'static str {
        match self {
            NoteKind::Entry => "ENTRY",
            NoteKind::Exit => "EXIT",
            NoteKind::StopRaise => "STOP_RAISE",
        }
    }
}

/// A note on a lot, as management stated it (`lot_note`, FIX-1025 B4): what the decision tape's
/// links said of a lot, kept once — by the fact or the decision that made it, never derived
/// after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotNoteDraft {
    /// The lot's position id.
    pub position_id: String,
    /// Its lot id (`lot_note.lot_id`).
    pub lot_id: String,
    /// Its account.
    pub account_id: String,
    /// Its account's market.
    pub market: MarketId,
    /// Its instrument.
    pub instrument_id: String,
    /// `<strategy>@<version>` of its pin.
    pub strategy: String,
    /// What it says.
    pub kind: NoteKind,
    /// When it was said: the fill's, the close's, or the decision's instant.
    pub at_ns: i64,
    /// The rule that said it: the package, a cause's code, `ENTRY_ORDER_ENDED_UNFILLED`,
    /// `POSITION_BROKER_RESTATED`.
    pub rule: String,
    /// The desk's lines, Korean, no codes.
    pub text: String,
    /// The numbers the text cites, as decimal strings.
    pub values: serde_json::Map<String, serde_json::Value>,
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
    /// The market's tick grid refuses a price the decision computed (an add's projected stop the
    /// grid has no tick for at its scale): that decision's alone (`STOP_OFF_TICK_GRID`).
    #[error("manage: tick grid: {0}")]
    TickGrid(String),
    /// An internal contract broke — a defect of this module.
    #[error("manage: internal contract broken: {0}")]
    Internal(&'static str),
    /// The judgment layer refused: its table set at boot, or a tick's matrix.
    #[error(transparent)]
    Judge(#[from] stock_judge::JudgeError),
    /// The host's side of the judgment refused: an arm the boot did not resolve, the feature
    /// layer's refusal, a row action the effector does not act on there.
    #[error("manage: judgment: {0}")]
    Judgment(String),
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
            Self::TickGrid(_) => "STOP_OFF_TICK_GRID",
            Self::Internal(_) => "INTERNAL",
            Self::Judge(_) => "JUDGE_REFUSED",
            Self::Judgment(_) => "JUDGMENT_REFUSED",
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
    /// OVERHAUL-1103 O-27 (정민님 2026-11-02 "무효화는 셋업 조건 미달로, 가격은 손절선만"; measured
    /// 11-04, the pairs measured only): the package's `invalidation_line_close_break` rows with
    /// their scope (`[[scenario.invalidation]] markets` · `markets_setups`) — a lot of a market the
    /// scope leaves out, of a setup it binds, is not judged on the close-confirmed break of its
    /// frozen `X` ([`x_line`], [`PmPackage::judges_close_break`]). No scope = every market judged
    /// (every version published before the rule). The hard stop, the legs' floor `X` and every
    /// other reading of the model stay.
    close_break: Vec<stock_strategy::ir::RawInvalidation>,
    /// The package's discovery rule (its pairs name a lot's setup from its candidate's scope).
    discovery: Option<DiscoveryRule>,
    /// `SWING_PM_V4`'s structure reading (`STRATEGY.md` §7, PLAN STR-28);
    /// `None` = the package manages by an earlier grid.
    ladder: Option<LadderSpec>,
    /// FIX-1025 (H2 · H4(a) · H6): the package's §4-1 tranche is `SWING_INVALIDATION_LADDER_V2` —
    /// its B lots keep their legs (`ladder_waived`), its adds are the pullback-low pyramid (pm
    /// `b5_pb`, `pyramid_rule_v2`); every earlier pin keeps its meaning (`pyramid_rule_v1`).
    ladder_v2: bool,
    /// The package's strategy (`[package] strategy_id`) and version — a lot pinned to a version
    /// that declares no stock grades takes its strategy's ([`Work::admitted_stock_grades`]).
    strategy_id: String,
    version: String,
    /// 정민님 2026-10-28 · 11-01 ("S,A등급만 매수"): the stock grades the package admits a buy at
    /// (`[entry] stock_grades`); `None` = it declares none (the versions before the rule).
    stock_grades: Option<Vec<StockGrade>>,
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
    /// STR-32 WP6: the discovery rule of a package pinning
    /// `SETUP_SCENARIO_FACTORY_V2` — its lots are managed by their playbook's
    /// PM variant (`stock_strategy::playbook::pm`) instead of the ladder's
    /// raise stages; `None` for every other package.
    playbooks: Option<DiscoveryRule>,
}

impl PmPackage {
    /// Whether `lot` is judged on the close-confirmed break of the package's frozen `X`
    /// (OVERHAUL-1103 O-27): its market and its setup (its candidate's pair under the package's
    /// discovery rule; not known = judged) against the close-break rows' scope.
    fn judges_close_break(&self, lot: &ManagedLot) -> bool {
        let setup = self.discovery.and_then(|rule| {
            rule.pair_of_scope(lot.memory.candidate_id.structural_scope())
                .map(|(setup, _)| setup)
        });
        stock_strategy::ir::judges_close_break(&self.close_break, lot.market().code(), setup)
    }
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
        close_break: ir
            .scenario
            .invalidation
            .iter()
            .filter(|row| row.spec == stock_strategy::schema::CLOSE_BREAK_SPEC)
            .cloned()
            .collect(),
        discovery: ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of),
        ladder,
        ladder_v2: stock_strategy::lifecycle::weekly_stop_rule(ir),
        strategy_id: ir.identity.strategy_id.clone(),
        version: ir.identity.version.clone(),
        stock_grades: ir.entry.admitted_stock_grades(),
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
    /// venue has not refused it. An attempt whose answer was lost stays in
    /// flight: execd re-drives it (safety audit #6 HIGH-1).
    cancel_sent: bool,
    /// The fills the order's latest reconciliation counted in its cumulative:
    /// the named `Fill`s execd replays right after it restate shares already
    /// counted (module doc, "Unknown broker truth").
    reconciled_fills: BTreeSet<FillId>,
    /// A person's `ORDER_CANCEL` / `ORDER_MODIFY` that asked the cancel (§9-3 U8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    human: Option<HumanCancelMark>,
    /// The broker cost of the shares a buy's last applied reconciliation counted
    /// (`cumulative × average`) — what [`blended_avg`] takes back out of the lot's cost when
    /// the order's next answer restates them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reconciled_cost: Option<PricedShares>,
}

/// One buy order's shares as its reconciliation priced them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PricedShares {
    /// The order's cumulative the answer stated.
    cumulative: i64,
    /// `cumulative × average`, at the price scale.
    cost: i64,
}

impl OrderTrack {
    const fn issued() -> OrderTrack {
        OrderTrack {
            state: Some(OrderState::Intent),
            broker_order_id: None,
            cancel_wanted: None,
            cancel_sent: false,
            reconciled_fills: BTreeSet::new(),
            human: None,
            reconciled_cost: None,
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
    /// Its time in force: a person's timed market sell (KR `OPG`) rests as a limit does and is
    /// cancelled first as one (audit #5 LOW-4). Absent for `DAY`, so every ticket written before
    /// it reads and writes as it did.
    #[serde(default = "day", skip_serializing_if = "is_day")]
    tif: TimeInForce,
    /// What the gates said when it was issued: a refusal is retried at once
    /// when any of it has changed.
    issued: IssueContext,
    order: OrderTrack,
    /// G3 8th safety recheck MED 1 (lead 10-19): issued while the lot's books were frozen on a
    /// `LOT_CONTRADICTION` — a protective sell, the one decision a frozen lot makes. Its end with
    /// nothing sold (refused, denied, cancelled) is applied at once instead of waiting for the
    /// reconciliation ([`feed`]), so the lot is not left `EXITING` on a sale that never works.
    /// Absent when not, so every ticket written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "is_false")]
    frozen: bool,
}

/// A ticket's time in force when its document names none.
const fn day() -> TimeInForce {
    TimeInForce::Day
}

/// Whether a ticket's time in force is the default, left out of its document.
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_day(tif: &TimeInForce) -> bool {
    *tif == TimeInForce::Day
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
    /// session's after an after-hours breach (`judge::ext`). Absent when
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
    /// A refusal the same exit would meet again whatever the wait ([`NON_RETRYABLE`], audit #3
    /// LOW-1): parked on the lot's shares at the refusal — no protective sell is planned again
    /// until a person's protective command or a change of those shares ([`backoff_holds`]).
    /// Absent for every other backoff, so every sidecar written before it reads and writes as
    /// it did (an older binary refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parked_qty: Option<Qty>,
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

/// A person's protective command whose answering sell preflight or the venue refused (module
/// doc, "Re-issue backoff"; lead 6e 10-15, S1 · L1 · L2): that command's own wait.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectRefused {
    /// The refused sell's intent id.
    intent_id: String,
    /// The refusal, as preflight or the broker stated it.
    refusal: String,
    /// Refusals of the command's sells in a row: ended when the venue takes one, or the lot
    /// fills.
    refusals: u32,
    /// The command is not acted on again before this instant (`i64::MAX`: parked, a refusal
    /// the same exit would meet again — [`NON_RETRYABLE`]).
    retry_at_ns: i64,
}

/// The system's discretionary exit of one cause that preflight or the venue refused (module
/// doc, "Re-issue backoff"; lead 6e 10-15): that cause's own wait.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExitRefused {
    /// The refused sell's intent id.
    intent_id: String,
    /// The refusal, as preflight or the broker stated it.
    refusal: String,
    /// Refusals of the cause's sells in a row on `date`: ended when the venue takes one, or the
    /// lot fills.
    refusals: u32,
    /// The market-local date the refused sell was decided on: another day counts afresh.
    date: NaiveDate,
    /// No sell of the cause is decided before this instant (`i64::MAX`: parked, a refusal the
    /// same exit would meet again — until the lot's shares change).
    retry_at_ns: i64,
    /// The episode was escalated — once. Absent while not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    escalated: bool,
    /// FIX-1025 D2: the instant of a refusal of preflight's quote check (`QUOTE_STALE`,
    /// `QUOTE_QUALITY_NOT_HEALTHY`, `QUOTE_REQUIRED`) — a book newer than it ends the wait
    /// ([`exit_backed_off`]). Absent for every other refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quote_refused_at_ns: Option<i64>,
}

/// FIX-1028: a loss-cutting exit's wait on the market's data ([`EXIT_QUOTE_WAIT_NS`]) — the
/// runtime's working view only, never in the sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct QuoteWait {
    /// The market-local trading day it runs on: another day waits afresh.
    date: NaiveDate,
    /// The first hold or refusal of that day for the quote or the market's lane.
    since_ns: i64,
    /// The latest word on the sell when it is such a hold or refusal: cleared when a sell of the
    /// cause passes the gate, or is refused for anything else.
    blocked: Option<WaitBlock>,
    /// [`EXIT_QUOTE_FALLBACK`] was recorded that day.
    noted: bool,
}

/// What last held a loss-cutting exit on the market's data ([`QuoteWait`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WaitBlock {
    /// The gate held it `QUOTE_UNUSABLE`: still so while the instrument's quote is not usable
    /// (a usable one sends the discretionary sell as before).
    Quote,
    /// The gate held it `STALE_ESCALATION`: still so while the market event is unknown or at
    /// least [`ESCALATE_TIER_NS`] old.
    Market,
    /// Preflight refused its sell on the quote or the market's lane ([`is_freshness_refusal`]):
    /// the runner's book says nothing of the tape preflight judged, so only a sell that passes
    /// ends it.
    Refused,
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
///
/// The fields are the runtime's working view. The document is the judgment layer's shape
/// (judgment-layer design §12-1 C, `manage/sidecar.rs`): `judge` — the machines' states and memory
/// (`stock_judge::migrate::JudgeMemory`, preservation map §L (1)) — beside every other field as
/// it is (§L (2), (3): the effector's and the ledger's), and `legacy` — the document a lot's
/// memory was converted from. A document from before the shape still reads, as it always did;
/// the derive below (`remote = "Self"`) is that older shape, the conversion's input and output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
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
    /// on again when the runner presents it — one whose sell was refused, after its own wait
    /// (`protect_refused`). Absent while none (the judgment layer's shape keeps
    /// it as it is, design §12-1 C); a document without it reads as none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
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
    /// G3 8th safety recheck MED 3 (lead 10-19): when the freeze began — the instant of the fact
    /// the books could not take. A broker holding observed before it does not cap the frozen
    /// lot's protective sell (the runner's `sell_ceilings`). Absent while not frozen, and for a
    /// lot frozen before it was kept (its sale is capped at the ledger alone).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contradicted_at_ns: Option<i64>,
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
    /// D6 (정민님 2026-10-14): an extended session's breach the account could not order in
    /// (KIS 모의투자) — the extended machine's `BreachedUnorderable`, judged again on the first
    /// regular print that can match. Absent while false, so every sidecar written before reads
    /// as it did.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    ext_unorderable: bool,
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
    /// FIX-1025 H6: the instant the latest pyramid add was taken — the next add's pullback counts
    /// from it (`SubjectAnchors::pullback_from_ns`; none yet: the first fill); absent until one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_add_ns: Option<i64>,
    /// FIX-1025 D6: the market-local session date the gap-down check last recorded that it had no
    /// fresh open estimate (`LADDER_OPEN_ESTIMATE_MISSING`, once a session). Not kept across a
    /// restart: a restarted runner records it once again.
    #[serde(skip)]
    open_check_noted: Option<NaiveDate>,
    /// FIX-1028: each loss-cutting exit's wait on the market's data that trading day, by cause
    /// code ([`EXIT_QUOTE_WAIT_NS`]). Not kept across a restart: a restarted runner waits once
    /// more, at most the bound.
    #[serde(skip)]
    quote_waits: BTreeMap<String, QuoteWait>,
    /// A whole protective sell refused `STALE_POSITION_REVISION`, to be
    /// issued again by the next engine clock (module doc, "Re-issue
    /// backoff"); absent otherwise, so every sidecar written before it reads
    /// and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reissue: Option<Reissue>,
    /// A PB-BRK lot's breakout ([`BreakoutMark`]): its pivot — the scenario's `E` — frozen
    /// at the entry, and the breakout bar frozen at the first decision after the fill, for
    /// the failed-breakout exit (`breakout_failed_d1`) and the PM-BRK add; absent for every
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
    /// STR-32 WP8: the lot's chase entries by intent — its own entry when
    /// its limit lies above `E`, a starter's main entry — each with the
    /// instant it was sent; a print over such an order's own limit cancels it
    /// (FIX-1025 D7, ladder w3r `order_limit_gt_e`). Kept in the sidecar, so a
    /// restart judges the same orders. Absent while empty: every sidecar written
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
    /// never the pair's ([`lot_playbook`]). A person's lot keeps the playbook they chose here
    /// (§9-3 X3): its rule's grant ([`lot_rule`]). Absent for every other lot, so every sidecar
    /// written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    support_playbook: Option<String>,
    /// STR-32 §2 PB-MOM: the structure low of the lot's first session ([`mom_day_low`]), frozen at
    /// the first decision after that session — the swing's hard stop from then on, offered
    /// raise-only (the pm table's `raise_stop(mom_day_low)` row); absent for every other lot, so
    /// every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mom_day_low: Option<Price>,
    /// FLOW-1018 §1-6: a held playbook lot's protected zone ([`ProtectedZone`]); absent for every
    /// other lot, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protected_zone: Option<ProtectedZone>,
    /// FLOW-1018 §1-7: a held playbook lot's TP lines and its TP1 machine's state (`pm.tp1`,
    /// [`TpMemory`]); absent until the first bar after the fill draws them, and for every other
    /// lot, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp: Option<TpMemory>,
    /// FLOW-1018 §1-5: the filings the lot has trimmed a third on (the exit machine's), each named
    /// once its reduce registered or a third rounded to no share — once per filing. Absent while
    /// empty, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    adverse_reduced: Vec<String>,
    /// FLOW-1018 §1-8: the judged session (`setups_as_of`, `YYYYMMDD`) of the instrument's
    /// `STRUCTURE.SETUPS` whose signals were last recorded ([`observe_held_setups`]) — once per
    /// judged day. Absent until the first, so every sidecar written before it reads and writes as
    /// it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held_setups_noted: Option<i64>,
    /// FLOW-1018 §1-5: each filing the lot trimmed a third on, with its trim's intent — the
    /// shares it sold are the reducer's exit order of it (the absorption add's cap) — and the day
    /// it registered. Absent while empty, so every sidecar written before it reads and writes as
    /// it did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    adverse_trims: BTreeMap<String, AbsorbTrim>,
    /// FLOW-1018 §1-5 rule 4: each filing whose absorption add went, with its rung — once a
    /// filing. Absent while empty, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    absorb_adds: BTreeMap<String, String>,
    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': a held playbook lot's management profile — day or swing,
    /// its family and stock grade ([`profile::ProfileMemory`]); set at its first actionable bar,
    /// absent before and for every other lot, so every sidecar written before it reads and writes
    /// as it did (an older binary refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<profile::ProfileMemory>,
    /// FLOW-1018 §1-7 '프로필': the lot's strong-band judgment ([`profile::BandMemory`]); absent
    /// until its profile's first judgment bar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    band: Option<profile::BandMemory>,
    /// FLOW-1018 §1-7 '프로필': a day lot's surge ([`profile::SurgeMemory`]); absent until it
    /// surges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day_surge: Option<profile::SurgeMemory>,
    /// FLOW-1018 §1-7 '프로필' (G2 strategy audit L2): a day lot's latest intraday climax
    /// ([`profile::ClimaxMemory`]) — pm `b10d` raises the stop to its low; absent until one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    day_climax: Option<profile::ClimaxMemory>,
    /// 2026-10-28 (lead decision, the re-entry cooldown): the loss-cutting exit that closed the lot
    /// ([`starts_cooldown`]) — no new entry of its instrument, of any strategy, for the rest of that
    /// session and the whole next one ([`ManageRuntime::cooldown_gates`]); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooldown: Option<ReentryCooldown>,
    /// 2026-10-28 (the coordinator's F): the session the lot's non-structural exit was first held on
    /// a live entry (`HoldReason::EntryLive`) and when — at most one M15 bar of it a session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    entry_live_hold: Option<EntryLiveHold>,
    /// 2026-10-29 (the lead's PM-1): the lot's first partial at TP1 taken (exit `x14s` / `x14d`'s
    /// sale registered, or a portion of no share) — once a lot; reset when the sale ends unsold.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    first_part_taken: bool,
    /// 2026-10-29 (the position-management audit's item 6(b)): the scenario's `X`, kept when the
    /// first fill re-anchored `entry_structure_lo` under it ([`reanchor_x`]) — the entry's cushion
    /// stays the scenario's `X − H` ([`entry_x_cushion`]); absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scenario_x: Option<Price>,
    /// FLOW-1018 §1-7 '프로필': the rebuy watch a swing lot leaves at a strong band's rejection
    /// ([`profile::RebuyWatch`]), in force once the lot is closed; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rebuy: Option<profile::RebuyWatch>,
    /// CODEMAP A11 (정민님 "모르는 값 금지·원인 명시"): each judgement the M1 lane could not feed —
    /// `<judgement>:M1_LANE_EMPTY` ([`UNJUDGED_M1_LANE_EMPTY`]: the zone retest, the breakout bar,
    /// PB-MOM's M3 trail and day low) — with the instant it was first noticed; cleared when the
    /// lane feeds it again ([`note_unjudged`]). Absent while empty, so every sidecar written
    /// before it reads and writes as it did; the desk shows it with the raw sidecar.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    unjudged: BTreeMap<String, i64>,
    /// A person's take-profit line (§9-3, audit #5 HIGH-2, [`HumanTp`]); absent for every other
    /// lot, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    human_tp: Option<HumanTp>,
    /// A person's ticket lines on the lot (owner ticket design 2026-10-19, [`TicketLines`]);
    /// absent for every other lot, so every sidecar written before it reads and writes as it
    /// did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket: Option<TicketLines>,
    /// Who opened the lot ([`LotOrigin`], §9-3): `"origin": "HUMAN"` for a person's; absent
    /// for the system's, so every sidecar written before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "LotOrigin::is_auto")]
    origin: LotOrigin,
    /// The sidecar document this memory was converted from into the judgment layer's shape
    /// (design §12-1 C: kept for the way back, no expiry) — set by `stockctl lots
    /// migrate-memory` or by the first read of a document from before the shape, carried
    /// unchanged by every later write; `None` for a lot opened since. Not a field of the older
    /// shape: `manage/sidecar.rs` writes it beside `judge`.
    #[serde(skip)]
    legacy: Option<serde_json::Value>,
    /// The judgment layer's shape could not carry this memory and it was written in the older
    /// document — escalated once (`SIDECAR_UNREPRESENTABLE`, the containment, lead 6e 10-15);
    /// cleared once a write splits again. Absent while false.
    #[serde(default, skip_serializing_if = "is_false")]
    sidecar_contained: bool,
    /// When a protective sell of this lot was last held behind a working sell (`EXIT_WORKING`,
    /// `PROTECTION_OVERDUE`; safety audit #6 LOW-1): a take-profit touch order of the pair waits
    /// [`PROTECT_WAITING_NS`] from it; cleared when a protective sell goes. Absent while none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    protect_waiting_ns: Option<i64>,
    /// A person's protective command whose answering sell was refused, by command id (module
    /// doc, "Re-issue backoff"; lead 6e 10-15): what it waits on, never the lot's protection.
    /// A lot's protective commands come one at a time, so at most its latest. Absent while none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    protect_refused: BTreeMap<String, ProtectRefused>,
    /// The system's discretionary exits refused, by cause code (module doc, "Re-issue backoff";
    /// lead 6e 10-15): each cause's own wait, never the lot's protection. Absent while none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    exit_refused: BTreeMap<String, ExitRefused>,
    /// Where the lot's cost basis came from when it is not its fills' (정민님 2026-11-03,
    /// [`CostSource`]): `BROKER_POSITION_AVG` once an answer its fills could not book was taken
    /// at the broker's holding ([`adopted_truth`]) — realized P&L and the desk read the average
    /// as the broker's. Absent for a lot whose cost is its fills', so every sidecar written
    /// before it reads and writes as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cost_source: Option<CostSource>,
    /// An answer its books could not state was not taken at the broker's holding (the holding
    /// is not the lot's alone, or the answer cannot be) and that was escalated
    /// (`LOT_BROKER_UNADOPTED`) — once an episode, cleared when an answer is booked. Absent
    /// while false.
    #[serde(default, skip_serializing_if = "is_false")]
    broker_unadopted: bool,
}

/// Where a lot's cost basis came from when it is not its own fills' ([`ManageMemory::cost_source`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CostSource {
    /// The broker's holding of the pair (정민님 2026-11-03 "증권사를 따라가야지"): its
    /// 매입금액 over its 보유수량 — the balance's 매입평균가, rounded up to the lot's price
    /// scale — taken with its shares when an answer about the lot's own order could not be
    /// booked from fills ([`adopted_truth`]).
    #[serde(rename = "BROKER_POSITION_AVG")]
    BrokerPositionAvg {
        /// When the broker's holding was taken (the answer's receipt instant, wall ns).
        observed_at_ns: i64,
    },
}

/// Who opened a lot (`plan/impl/STAGE-BOUNDARIES.md` §9-3: "lot 에 origin HUMAN|AUTO", lead 6e):
/// its entry's actor. It is the lot's, not each order's — a person's add to the system's lot
/// leaves it `AUTO` (that order's actor is `HUMAN`, its book the lot's).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LotOrigin {
    /// The system's: a scan's trigger, a starter, a setup ladder.
    #[default]
    #[serde(rename = "AUTO")]
    Auto,
    /// A person's `NEW_ENTRY` (`HUMAN_MANUAL`).
    #[serde(rename = "HUMAN")]
    Human,
}

impl LotOrigin {
    /// The contract spelling.
    pub const fn code(self) -> &'static str {
        match self {
            LotOrigin::Auto => "AUTO",
            LotOrigin::Human => "HUMAN",
        }
    }

    /// The sidecar's default, written by its absence.
    const fn is_auto(&self) -> bool {
        matches!(self, LotOrigin::Auto)
    }
}

/// A person's take-profit line on their lot (`plan/impl/STAGE-BOUNDARIES.md` §9-3; audit #5
/// HIGH-2, lead 6e 10-15): a line management watches, never an order resting at the broker — a
/// resting whole-lot sell would take the broker-side backup stop's shares (§9-4) for the session.
/// Its touch order is the lot's exit ticket under [`Cause::HumanTp`] while it works.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HumanTp {
    /// The line, at the lot's price scale.
    line: Price,
    /// The market-local date of the session the venue or preflight refused its touch order in for
    /// what would refuse it again ([`refusal_repeats`]): not placed again before the next (a
    /// refusal on the day's limits holds all day); a refusal that clears by itself locks nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused_on: Option<NaiveDate>,
    /// Refusals of its touch order in a row for what clears by itself (safety audit #6 LOW-3,
    /// lead 6e 10-15): the venue's own (`OPPOSITE_ORDER_PENDING`, `NOT_SENT`, a throttle …);
    /// ended when the venue takes one. Absent while none.
    #[serde(default, skip_serializing_if = "is_zero")]
    refusals: u32,
    /// No touch order goes before this instant: the protective re-issue's doubling wait after
    /// the last of [`HumanTp::refusals`] ([`backoff_wait_ns`], at most
    /// [`REISSUE_BACKOFF_CAP_MS`]) — the line is never locked by it. Absent while none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry_at_ns: Option<i64>,
}

/// One line of a person's ticket on their lot (owner ticket design 2026-10-19): a price and the
/// shares at it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketLine {
    /// The line's price, at the lot's price scale.
    pub price: Price,
    /// The shares at it, whole.
    pub qty: Qty,
}

/// A person's ticket on their lot (owner ticket design 2026-10-19, lead 10-19): what management
/// keeps beside the reducer of the lines the person drew and the legs that are theirs.
///
/// * **Stop lines** — highest first; the lowest is the lot's stop (the reducer's: the 1R, x3's
///   whole-lot sale, `BELOW_INVALIDATION`). The lines in force ([`stop_lines_in_force`]) are
///   these lifted to the lot's stop where it rose above them and their shares fitted to the
///   lot's line quantity ([`line_qty`]) — the lowest line giving or taking the difference — and
///   a print at or under a higher line sells its shares (exit `x3h`, a protective partial sell).
///   Empty: the lot's stop for every share.
/// * **Take-profit lines** — lowest first, their shares at most the lot's.
/// * **The invalidation line** — judged on the close (the §4-1 machinery).
/// * **Legs** — the plan's rungs that are the person's (a ticket's legs, an add's legs), by rung
///   id: sent as the person's orders, each carrying its command's amount confirmation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketLines {
    /// The stop lines as the person set them, highest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<TicketLine>,
    /// The take-profit lines, lowest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tps: Vec<TicketLine>,
    /// The close-confirmed invalidation line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalidation: Option<Price>,
    /// The plan's rungs that are the person's, by rung id, each with the amount confirmation
    /// (`confirm_high_value`) of the command that laid it — carried by its order when it goes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub legs: BTreeMap<String, bool>,
    /// The person's planned legs written off before any order went, by rung id, each with the
    /// cause it was written off under (`Cause::code` — `LADDER_LEG_WITHDRAWN_BELOW_STOP`,
    /// `LADDER_LEG_WITHDRAWN_BY_PERSON`, a kill's, an exit's …): the desk's leg state reads it (a
    /// rung that sent an order keeps its cancel's reason on its buy track instead).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ended: BTreeMap<String, String>,
}

/// The shares a lot's stop lines cover (owner ticket design 2026-10-19): what it holds and every
/// buy still to come — the entry's live remainder, its planned legs and the live remainder of
/// its working ones.
pub fn line_qty(state: &PositionState) -> i64 {
    let mut total = state
        .qty()
        .raw()
        .saturating_add(state.entry().map_or(0, EntryOrder::open_qty));
    for rung in state.ladder().rungs() {
        total = total.saturating_add(match rung.status() {
            RungStatus::Planned => rung.planned_qty().raw(),
            RungStatus::Working | RungStatus::CancelPending => rung.open_qty(),
            RungStatus::Filled | RungStatus::Reaped | RungStatus::Discarded => 0,
        });
    }
    total
}

/// `lines` with their shares brought to `total`, the last (lowest) line taking the difference
/// first: growing it, or cutting it — and the one above it once it has none left.
fn fit_lines(mut lines: Vec<TicketLine>, total: i64) -> Vec<TicketLine> {
    let sum = lines
        .iter()
        .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
    if sum < total {
        if let Some(last) = lines.last_mut()
            && let Ok(qty) = Qty::new(last.qty.raw().saturating_add(total - sum), last.qty.scale())
        {
            last.qty = qty;
        }
        return lines;
    }
    let mut cut = sum - total;
    while cut > 0 {
        let Some(last) = lines.last_mut() else {
            break;
        };
        if last.qty.raw() > cut {
            if let Ok(qty) = Qty::new(last.qty.raw() - cut, last.qty.scale()) {
                last.qty = qty;
            }
            break;
        }
        cut -= last.qty.raw();
        lines.pop();
    }
    lines
}

/// A lot's stop lines in force, highest first (owner ticket design 2026-10-19, [`TicketLines`]):
/// the person's lines lifted to the lot's stop where it rose above them (a stop only rises — the
/// system's raises carry the lines with them), their shares fitted to the lot's line quantity
/// ([`line_qty`]); the lot's stop for every share when it keeps no lines; none without a stop or
/// a share to cover.
pub fn stop_lines_in_force(memory: &ManageMemory, state: &PositionState) -> Vec<TicketLine> {
    let Some(stop) = state.stop() else {
        return Vec::new();
    };
    let total = line_qty(state);
    if total <= 0 {
        return Vec::new();
    }
    let stated = memory
        .ticket
        .as_ref()
        .map_or(&[][..], |ticket| ticket.stops.as_slice());
    if stated.is_empty() {
        return Qty::new(total, 0)
            .map(|qty| vec![TicketLine { price: stop, qty }])
            .unwrap_or_default();
    }
    let lifted = stated
        .iter()
        .map(|line| TicketLine {
            price: if line.price.scale() == stop.scale() && line.price.raw() < stop.raw() {
                stop
            } else {
                line.price
            },
            qty: line.qty,
        })
        .collect();
    fit_lines(lifted, total)
}

/// The highest stop line in force (owner ticket design 2026-10-19): what every buy of the lot is
/// held above (`BELOW_INVALIDATION`) and what a raised line withdraws the legs at or under; the
/// lot's stop when it keeps no lines.
pub fn highest_stop_line(memory: &ManageMemory, state: &PositionState) -> Option<Price> {
    stop_lines_in_force(memory, state)
        .first()
        .map(|line| line.price)
        .or_else(|| state.stop())
}

/// A person's highest stop line in force strictly above the lot's stop (exit `x3h`'s breach line,
/// owner ticket design 2026-10-19); `None` for a lot that keeps no lines or whose lines all sit at
/// its stop (x3's).
pub(in crate::composition::manage) fn human_line_above(lot: &ManagedLot) -> Option<Price> {
    let stop = lot.state.stop()?;
    lot.memory
        .ticket
        .as_ref()
        .filter(|ticket| !ticket.stops.is_empty())?;
    stop_lines_in_force(&lot.memory, &lot.state)
        .first()
        .map(|line| line.price)
        .filter(|line| line.scale() == stop.scale() && line.raw() > stop.raw())
}

/// The shares a print at `price` sells of a person's higher stop lines (exit `x3h`, owner ticket
/// design 2026-10-19): every line in force strictly above the lot's stop at or over the print, at
/// most what the lot holds; 0 when none is breached.
pub fn stop_line_sale_qty(memory: &ManageMemory, state: &PositionState, price: Price) -> i64 {
    let Some(stop) = state.stop() else {
        return 0;
    };
    let breached = stop_lines_in_force(memory, state)
        .iter()
        .filter(|line| {
            line.price.scale() == price.scale()
                && line.price.raw() > stop.raw()
                && price.raw() <= line.price.raw()
        })
        .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
    breached.min(state.qty().raw())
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
    /// OVERHAUL-1103 O-24b: each leg order refused before or at the venue (`REJECTED`), by intent
    /// id — the refusal as [`refusal_code`] reads it (`ACCOUNT_TRUTH_NOT_HEALTHY`,
    /// `PREFLIGHT_UNOBSERVED: <why>`, `PERMANENT_REJECT: <code>` …). A refusal of the moment
    /// ([`leg_refusal_retries`]) re-arms the leg the next session; any other keeps it ended.
    /// Absent while empty, so every sidecar written before it reads and writes as it did (an
    /// older binary refuses a sidecar that carries it: roll back with none).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    leg_refused: BTreeMap<String, String>,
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
/// `ladder_leg_cash_short`: a planned leg (any plan's, FIX-1025 C5) went out for what cash paid.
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

/// The lot's TP1 machine as the runner froze it ([`ManageMemory::tp_lines`], FLOW-1018 §1-7) — a
/// read-only view for the desk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TpLinesView<'a> {
    /// The `pm.tp1` state's spelling (`Set`, `Deferred`, `Guarded`, `Waived`).
    pub state: &'a str,
    /// TP1; `None` when the lines could not be drawn (Waived).
    pub tp1: Option<Price>,
    /// TP2 = locate(TP1): the guarded half's take-profit.
    pub tp2: Option<Price>,
    /// What TP1 stands on.
    pub tp1_basis: Option<&'a str>,
    /// What TP2 stands on.
    pub tp2_basis: Option<&'a str>,
    /// `PM_TP1_GUARD_COVERS_LOT` recorded: the lot is down to the guarded shares.
    pub covers_lot: bool,
}

impl ManageMemory {
    /// Who opened the lot (§9-3, [`LotOrigin`]).
    pub const fn origin(&self) -> LotOrigin {
        self.origin
    }

    /// Where the lot's cost basis came from when not its fills' ([`CostSource`]); `None` = its
    /// fills'.
    pub const fn cost_source(&self) -> Option<CostSource> {
        self.cost_source
    }

    /// The last answer about one of the lot's orders could not be stated in its books
    /// (`RECONCILE_UNREPRESENTABLE` episode): the runner reads the order again.
    pub const fn reconcile_stuck(&self) -> bool {
        self.reconcile_stuck
    }

    /// Whether the lot's shares are the system's alone (정민님 2026-11-03, [`adopted_truth`]): the
    /// system opened it, and no person laid lines, a take-profit line, an add, a protective
    /// command or a cancel on it. A person's mark anywhere on the lot keeps the broker's
    /// holding from being taken as the lot's when the lot's own answer cannot state it.
    pub fn system_alone(&self) -> bool {
        self.origin == LotOrigin::Auto
            && self.ticket.is_none()
            && self.human_tp.is_none()
            && self.protect_commands.is_empty()
            && self
                .buys
                .values()
                .chain(self.exits.values().map(|ticket| &ticket.order))
                .all(|track| track.human.is_none())
    }

    /// A person's take-profit line on the lot (§9-3, the line management watches); `None` for a
    /// lot without one.
    pub fn human_tp(&self) -> Option<Price> {
        self.human_tp.as_ref().map(|tp| tp.line)
    }

    /// A person's ticket lines on the lot (owner ticket design 2026-10-19); `None` for a lot
    /// without one.
    pub const fn ticket(&self) -> Option<&TicketLines> {
        self.ticket.as_ref()
    }

    /// The lot's market (the desk's ticket read prices its break-even on its tick grid).
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// The cancel management asked of a buy of the lot, and why (owner ticket design 2026-10-19:
    /// the desk's leg state — `WITHDRAWN_BELOW_STOP` — reads it); `None` = none asked.
    pub fn buy_cancel_reason(&self, intent_id: &str) -> Option<CancelReason> {
        self.buys
            .get(intent_id)
            .and_then(|track| track.cancel_wanted)
    }

    /// The last state the lot saw of its buy `intent_id`'s order (OVERHAUL-1103 O-24: the desk's
    /// leg cells tell a refused order from a cancelled one); `None` = not its buy, or none seen.
    pub fn buy_state(&self, intent_id: &str) -> Option<OrderState> {
        self.buys.get(intent_id).and_then(|track| track.state)
    }

    /// O-24b: the refusal the lot kept of its leg order `intent_id` (`REJECTED`), as
    /// [`refusal_code`] reads it; `None` = not refused, or refused before refusals were kept.
    pub fn leg_refusal(&self, intent_id: &str) -> Option<&str> {
        self.ladder
            .as_ref()
            .and_then(|ladder| ladder.leg_refused.get(intent_id))
            .map(String::as_str)
    }

    /// O-24b: this record with `refusal` kept for its leg order `intent_id` when it kept none —
    /// the desk's reading of a refusal the runner takes from the ledger once a run
    /// ([`ManageRuntime::refused_legs_unread`]).
    #[must_use]
    pub fn with_leg_refusal(&self, intent_id: &str, refusal: &str) -> Self {
        let mut memory = self.clone();
        if let Some(ladder) = memory.ladder.as_mut()
            && ladder.leg_sent_on.contains_key(intent_id)
        {
            ladder
                .leg_refused
                .entry(intent_id.to_owned())
                .or_insert_with(|| refusal_code(refusal));
        }
        memory
    }

    /// A person's take-profit touch order working on the lot (`HUMAN_TP`): its intent id and the
    /// limit it rests at — the line of the person's that rests (owner ticket design 2026-10-19).
    pub fn take_profit_working(&self) -> Option<(&str, Option<Price>)> {
        self.exits
            .iter()
            .find(|(_, ticket)| ticket.cause == Cause::HumanTp && ticket.order.working())
            .map(|(intent, ticket)| (intent.as_str(), ticket.limit))
    }

    /// A sell of the lot working under `cause` (owner ticket design 2026-10-19: a higher stop
    /// line's sale, the lot's protective exit).
    pub fn selling(&self, cause: Cause) -> bool {
        self.exits
            .values()
            .any(|ticket| ticket.cause == cause && ticket.order.working())
    }

    /// The lot's TP1 / TP2 lines and the `pm.tp1` state (FLOW-1018 §1-7) — read only; `None` before
    /// the lines are observed (the first actionable bar after the fill).
    pub fn tp_lines(&self) -> Option<TpLinesView<'_>> {
        self.tp.as_ref().map(|tp| TpLinesView {
            state: &tp.state,
            tp1: tp.tp1,
            tp2: tp.tp2,
            tp1_basis: tp.tp1_basis.as_deref(),
            tp2_basis: tp.tp2_basis.as_deref(),
            covers_lot: tp.covers_lot,
        })
    }

    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': the lot's management profile, strong-band judgment,
    /// day surge, intraday climax (G2 L2) and rebuy watch as the sidecar keeps them
    /// (`manage/profile.rs`: `profile`, `band`, `day_surge`, `day_climax`, `rebuy`) — read only,
    /// for the desk; each `null` while absent.
    pub fn profile_facts(&self) -> serde_json::Value {
        serde_json::json!({
            "profile": self.profile,
            "band": self.band,
            "day_surge": self.day_surge,
            "day_climax": self.day_climax,
            "rebuy": self.rebuy,
        })
    }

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

    /// The scenario's `X` when the first fill re-anchored [`Self::entry_structure_lo`] under it
    /// (`reanchor_x`: `min(X, average − 1 D1 ATR at entry)`) — kept for the entry's cushion only;
    /// the close-break line is `entry_structure_lo`. `None` = not re-anchored.
    pub const fn scenario_x(&self) -> Option<Price> {
        self.scenario_x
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

    /// When the lot's freeze began (`contradicted`): the instant of the fact its books could not
    /// take; `None` while not frozen, or for a freeze from before it was kept.
    pub const fn contradicted_at_ns(&self) -> Option<i64> {
        self.contradicted_at_ns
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

    /// The sell that closed the lot — its intent id and its cause's code — for an `EXIT` note
    /// stated after the close (2026-10-28 item 7, `lot_notes.rs`'s boot notes): the latest exit
    /// ticket that filled (the latest decision instant its intent id ends with), else the latest
    /// one at all; the cause the ticket was issued under, else the one its intent id names. `None`
    /// without an exit ticket.
    pub fn closing_exit(&self) -> Option<(String, String)> {
        let at = |intent: &str| {
            intent
                .rsplit(':')
                .next()
                .and_then(|at| at.parse::<i64>().ok())
                .unwrap_or(0)
        };
        let latest = |filled: bool| {
            self.memory
                .exits
                .iter()
                .filter(|(_, ticket)| !filled || ticket.order.state == Some(OrderState::Filled))
                .max_by_key(|(intent, _)| at(intent))
                .map(|(intent, ticket)| (intent.clone(), ticket.cause.code().to_owned()))
        };
        latest(true).or_else(|| latest(false))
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
        moves_candidate_of(self, &BTreeSet::new())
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

    /// The lot's instrument.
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
    /// The judgment tables (`strategies/judge`) the runtime boots on.
    judgment: judge::Judgment,
    book: Book,
    /// The buys the calls of the current decision instant reserved (module
    /// doc, "Pyramiding"); not part of a snapshot — a restored runtime starts
    /// a new tick.
    tick_cash: Option<TickCash>,
    /// The live link's frame budget (§9-5, gate g4l; [`ManageRuntime::set_live_room`]): what
    /// each call may still send of the live accounts' frames — every call takes what it sends
    /// from it. Not part of a snapshot — the runner states it at every tick.
    live_room: Option<LiveFrameRoom>,
    /// The accounts whose lots move their candidates beside the unsuffixed ones
    /// ([`ManageRuntime::set_primary_accounts`]): each market's primary broker account
    /// when no Shadow account plans it. Not part of a snapshot — the runner states it at boot
    /// and on every admission.
    primary: BTreeSet<String>,
    /// What the effector kept of each lot's decisions — each machine's last decision and its
    /// waits (`judge_view`, design §14-2 G13; view.rs, "Last decision and waits"), by position
    /// id. Not part of a snapshot nor of the lots: the display's, so a wait that moves writes
    /// no sidecar; a restarted runtime is seeded from what the runner last committed.
    traces: BTreeMap<String, LotTraces>,
    /// The internal faults of each lot's decisions in a row, by position id and decision cause
    /// (G3 8th safety recheck LOW 6, [`contained`]): how many, and when one was last stated. Not
    /// part of a snapshot — a restarted runtime states the next one at once.
    faults: BTreeMap<(String, &'static str), FaultTally>,
    /// Each account's plan reservation as the runner last stated it
    /// ([`ManageRuntime::set_plan_funding`], [`ManageRuntime::plan_funding`]). Not part of a
    /// snapshot — it is derived each tick from the lots' durable plans and the account's cash.
    funding: BTreeMap<String, PlanFunding>,
    /// The broker's holding of each lot's pair as the runner read it for the tick, by position
    /// id ([`ManageRuntime::set_broker_positions`]): what an answer its books cannot state is
    /// taken at ([`adopted_truth`]). Not part of a snapshot — the runner states it each tick.
    broker_positions: BTreeMap<String, BrokerPosition>,
    /// The broker answer each stuck lot's orders were last read again at
    /// ([`ManageRuntime::stuck_buy_intents_on_new_answer`]), by position id. Not part of a
    /// snapshot.
    stuck_read_at: BTreeMap<String, i64>,
    /// Each lot's last print as [`ManageRuntime::on_mark`] judged it, by position id: the price
    /// an adoption's stop is weighed against (safety audit F5, [`adopt_broker`]). Not part of a
    /// snapshot — a restarted runtime falls back to the lot's own mark until the next print.
    last_prints: BTreeMap<String, Price>,
}

/// One open lot's planned rungs as the account's plan reservation holds them (owner 2026-10-22
/// "진입할 때 추가매수 물량까지 계산"): its claim — every `PLANNED` main entry and ladder leg,
/// pyramid adds never, as [`PositionState::conditional_claim`] counts them, whatever its distance
/// from the price (2026-10-29: FIX-1025 C4's one-ATR reach is gone — the legs rest and hold their
/// cash for the scenario's life, 정민님 "3차진입까지") — whether the account's cash holds it, and
/// why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotReserve {
    /// `<account>:<lot>`.
    pub position_id: String,
    /// The plan's unsent rungs, `Σ planned qty × planned price`, account money raw (0 for a lot
    /// whose claim is unreadable).
    pub claim: i64,
    /// The account's cash holds the claim: its planned rungs may be placed.
    pub funded: bool,
    /// Why it is not funded — [`PLAN_UNFUNDED`], [`LEG_TTL_EXPIRED`] or [`CLAIM_UNREADABLE`].
    pub why: Option<&'static str>,
}

impl LotReserve {
    /// Whether the claim holds `rung`: an unsent main entry or ladder leg.
    pub fn holds(&self, rung: &LadderRung) -> bool {
        rung.status() == RungStatus::Planned
            && matches!(rung.kind(), RungKind::Main | RungKind::Ladder)
    }
}

/// An account's plan reservation ([`ManageRuntime::plan_funding`]): the cash it was judged
/// against, what the funded lots hold, and each lot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanFunding {
    /// The account's free cash before the reservation (a broker account's: the lesser of the
    /// ledger's and the broker's orderable cash), account money raw.
    pub cash: i64,
    /// What the funded lots' plans hold: moved from free cash to the hard reservations.
    pub reserved: i64,
    /// What the unfunded lots' plans would have needed — no cash is held for them and their
    /// planned rungs are not placed.
    pub unfunded: i64,
    /// Every open lot with a plan, oldest first (the funding order).
    pub lots: Vec<LotReserve>,
}

impl PlanFunding {
    /// Free cash for new entries: `cash − reserved`, never negative.
    pub fn available(&self) -> i64 {
        self.cash.saturating_sub(self.reserved).max(0)
    }

    /// `position_id`'s line, when the lot holds a plan.
    pub fn lot(&self, position_id: &str) -> Option<&LotReserve> {
        self.lots.iter().find(|lot| lot.position_id == position_id)
    }
}

/// A lot's plan the account's cash could not hold when it was judged (the lots past the cash,
/// oldest first — a new lot's plan before an older one's never): no cash is held for it and its
/// planned rungs are not placed — nothing is sold to fund it.
pub const PLAN_UNFUNDED: &str = "LOT_PLAN_UNFUNDED";
/// Not used: legs are not withdrawn by time after the first fill (STRATEGY.md §4-1, owner
/// 2026-10-06 — no time-based exits); kept so the registered reason code keeps its owner.
pub const LEG_TTL_EXPIRED: &str = "LADDER_LEG_TTL_EXPIRED";
/// The lot's claim could not be computed (an overflow): held unfunded, never placed.
pub const CLAIM_UNREADABLE: &str = "LOT_CLAIM_UNREADABLE";

/// `lot`'s claim ([`LotReserve`]): every unsent main entry and ladder leg, account money raw;
/// `None` on an overflow.
fn reserve_claim(lot: &ManagedLot) -> Option<i64> {
    let mut held = 0_i64;
    for rung in lot.state.ladder().rungs() {
        if rung.status() != RungStatus::Planned
            || !matches!(rung.kind(), RungKind::Ladder | RungKind::Main)
        {
            continue;
        }
        let notional = rung
            .planned_qty()
            .raw()
            .checked_mul(rung.trigger_price().raw())?;
        held = held.checked_add(notional)?;
    }
    Some(held)
}

/// A lot in [`ManageRuntime::plan_funding`]: the lot and its claim ([`reserve_claim`]; `None` =
/// unreadable).
type ReserveRow<'a> = (&'a ManagedLot, Option<i64>);

/// A planned rung's claim: `planned qty × planned price`, account money raw (the conditional
/// claim's own measure, saturating).
fn rung_claim(rung: &LadderRung) -> i64 {
    rung.planned_qty()
        .raw()
        .saturating_mul(rung.trigger_price().raw())
}

/// One lot's internal faults of one decision cause in a row ([`ManageRuntime::faults`]).
#[derive(Clone, Copy, Debug, Default)]
struct FaultTally {
    /// Faults in a row.
    count: u64,
    /// When one was last stated (`GATE_DECISION_FAULT`); `None` = not yet.
    stated_at_ns: Option<i64>,
}

/// How often a fault that repeats is stated again, with its count (G3 8th safety recheck LOW 6):
/// at most once a minute.
const FAULT_RESTATE_NS: i64 = 60 * 1_000_000_000;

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
    /// [`Work::live_spent`], carried from call to call of one instant.
    live_spent: BTreeMap<String, i128>,
}

impl ManageRuntime {
    /// Loads the packages lots may be pinned to — every package a lot is open
    /// under, active or not, and the judgment tables. A package whose position policy cannot be
    /// read is refused (`PACKAGE_UNREADABLE`); a table set that fails a check refuses the boot
    /// (`JUDGE_REFUSED`, design §12-1 B).
    pub fn new<'a>(
        packages: impl IntoIterator<Item = &'a VerifiedPackage>,
    ) -> Result<ManageRuntime, ManageError> {
        let mut loaded = BTreeMap::new();
        for package in packages {
            loaded.insert(package.compiled.package_hash.clone(), load(package)?);
        }
        Ok(ManageRuntime {
            packages: loaded,
            judgment: judge::Judgment::boot()?,
            book: Book::default(),
            tick_cash: None,
            live_room: None,
            primary: BTreeSet::new(),
            traces: BTreeMap::new(),
            faults: BTreeMap::new(),
            funding: BTreeMap::new(),
            broker_positions: BTreeMap::new(),
            stuck_read_at: BTreeMap::new(),
            last_prints: BTreeMap::new(),
        })
    }

    /// The broker accounts whose suffixed lots move their candidates (`plan::is_suffixed_lot`):
    /// each market's primary account when the runner plans no Shadow account in it (owner
    /// 2026-10-21: Shadow removed — the paper account is the market's book). Replaces any
    /// earlier statement.
    pub fn set_primary_accounts(&mut self, accounts: BTreeSet<String>) {
        self.primary = accounts;
    }

    /// The live link's frame budget from now on (§9-5, gate g4l; 8th audit I1-A, lead 6e 10-15),
    /// replacing any earlier statement: the accounts whose frames travel the live link and what
    /// its outbox still takes. `None` = no live link is open — every account's frames travel the
    /// primary, and nothing is held for the live link's room.
    ///
    /// The live execd's outbox admits at most 64 unacknowledged frames, and a tick that carries
    /// one frame past them is refused whole (`commit_tick`'s backpressure check), every other
    /// account's exits with it. So every frame a call sends of a live account — a plan
    /// ([`emit_exit`], [`emit_add`]) or a cancel ([`flush_cancels`]) — takes one of the room, and
    /// what does not fit waits: a request whose frames the room cannot take — its order, and
    /// for a protective sell the cancels it asks first — is held `LIVE_OUTBOX_FULL` (gate g4l,
    /// the breach still arming the deadline), a cancel stays wanted and goes on the first call
    /// with room. The lots' own state moves as it would (a kill is applied, its latch set). Each
    /// call leaves what it did not take for the next, so the calls of one tick share the room.
    ///
    /// The runner states it before every call of a tick that can send a frame: the live
    /// outbox's room less every live frame the tick gathered so far — management's own, a
    /// person's and the planner's (the runner's `Rooms::live`) — so a call never plans into the
    /// room a frame gathered outside management took.
    pub fn set_live_room(&mut self, live: Option<LiveFrameRoom>) {
        self.live_room = live;
    }

    /// `account_id`'s plan reservation at free cash `cash` (account money raw; owner
    /// 2026-10-22): every open lot of the account with a planned main entry or leg, its claim
    /// ([`LotReserve`]: every planned leg, whatever its distance from the price — 2026-10-29, C4's
    /// reach gone), funded **oldest first** while the claims fit the
    /// cash — the first that does not and every newer one are [`PLAN_UNFUNDED`]. 정민님's rule
    /// (lead 2026-10-25): a lot's legs sit at real supports and stand for the scenario's life,
    /// so a new entry never unfunds an older lot's legs. The planner only records whether a new
    /// lot's whole plan fits the cash the funded lots leave (`plan_fits_cash`, FIX-1025 C5 / D6
    /// — no refusal): a new lot whose legs do not fit takes what is left after every older
    /// lot's claim, its own plan unfunded until the cash holds it. Cash that fell under the
    /// claims unfunds the newest first, and growing cash funds them again oldest first. A
    /// ladder profile's legs past their time hold nothing ([`LEG_TTL_EXPIRED`]). Pure: derived from the lots' durable plans each tick, so
    /// a restart reads the same reservation.
    pub fn plan_funding(&self, account_id: &str, cash: i64) -> PlanFunding {
        let mut lots: Vec<ReserveRow<'_>> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.account.account_id() == account_id
                    && matches!(
                        lot.state.phase(),
                        PositionPhase::Open | PositionPhase::Reducing
                    )
            })
            .filter_map(|lot| match reserve_claim(lot) {
                Some(0) => None,
                Some(claim) => Some((lot, Some(claim))),
                None => Some((lot, None)),
            })
            .collect();
        // Oldest first: the earliest first fill, then the lots not yet filled (the new ones).
        lots.sort_by(|(left, ..), (right, ..)| {
            let key =
                |lot: &ManagedLot| (lot.memory.first_fill_ns.is_none(), lot.memory.first_fill_ns);
            key(left)
                .cmp(&key(right))
                .then_with(|| left.position_id.cmp(&right.position_id))
        });
        let mut funding = PlanFunding {
            cash,
            ..PlanFunding::default()
        };
        let mut short = false;
        for (lot, claim) in lots {
            let (claim, funded, why) = match claim {
                None => (0, false, Some(CLAIM_UNREADABLE)),
                Some(claim) if !short && funding.reserved.saturating_add(claim) <= cash => {
                    funding.reserved += claim;
                    (claim, true, None)
                }
                Some(claim) => {
                    short = true;
                    funding.unfunded = funding.unfunded.saturating_add(claim);
                    (claim, false, Some(PLAN_UNFUNDED))
                }
            };
            funding.lots.push(LotReserve {
                position_id: lot.position_id.clone(),
                claim,
                funded,
                why,
            });
        }
        funding
    }

    /// States each account's plan reservation for the calls that follow (the runner, at every
    /// read of the accounts — [`ManageRuntime::plan_funding`] over the cash it then moves the
    /// reservation out of): a funded lot's planned rung is placed against the cash its own
    /// claim holds, an unfunded one's is held `CASH_SHORT` ([`PLAN_UNFUNDED`]). An account not
    /// stated reserves nothing: its adds are judged against its free cash as before.
    pub fn set_plan_funding(&mut self, funding: BTreeMap<String, PlanFunding>) {
        self.funding = funding;
    }

    /// `account_id`'s plan reservation as last stated ([`ManageRuntime::set_plan_funding`]).
    pub fn plan_funding_of(&self, account_id: &str) -> Option<&PlanFunding> {
        self.funding.get(account_id)
    }

    /// The live link's frame budget as the last call left it ([`ManageRuntime::set_live_room`]).
    pub fn live_room(&self) -> Option<&LiveFrameRoom> {
        self.live_room.as_ref()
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
        let mut memory: ManageMemory = serde_json::from_value(row.sidecar)
            .map_err(|error| invalid(format!("{}: {error}", row.position_id)))?;
        // FIX-1025 A10: no lot is frozen on its books; a sidecar written before holds its freeze
        // no longer (a fact it held back waits for its order's next answer, as before).
        memory.contradicted = false;
        memory.contradicted_at_ns = None;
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

    /// Whether a lot of `instrument` on `account` holds a share — what
    /// [`ManageRuntime::pair_buy_refusal`] reads: the runner reads a `LIMIT` entry's fresh ask
    /// for it only then (safety audit #7 F4, lead 6e 10-15).
    pub fn pair_holds(&self, account: &AccountKey, instrument: &str) -> bool {
        self.book.lots.values().any(|lot| {
            lot.account == *account && lot.instrument() == instrument && holds_share(lot)
        })
    }

    /// What a person's buy of `instrument` on `account` at `price` meets of the lots the pair holds
    /// (audit #5 MED-2 as the owner corrected it, 10-15): `PROTECTION_DUE` while a held lot's
    /// breach arms its protection — no buy into an armed breach —, `LOT_EXITING` while a held lot
    /// is leaving (its full exit in force, or an exit by the average or a starter's exit decided —
    /// [`ManageRuntime::lot_leaving`]'s notion; lead 6e 10-18) and `BELOW_INVALIDATION` at or
    /// under a held lot's stop, with what exactly (`pair_buy_refusal_of`); `None` when the pair
    /// holds no share or the price is above every held lot's stop and none is leaving. Below the
    /// average is the person's to choose.
    pub fn pair_buy_refusal(
        &self,
        account: &AccountKey,
        instrument: &str,
        price: Price,
    ) -> Option<(&'static str, String)> {
        pair_buy_refusal_of(
            self.book
                .lots
                .values()
                .filter(|lot| lot.account == *account && lot.instrument() == instrument),
            price,
        )
    }

    /// Why the lot `position_id` is leaving (audit #5 MED-1): `LOT_CLOSED`, `LOT_EXITING`,
    /// `PROTECTION_DUE` (its stop breached, the protective sell due) or `SCENARIO_EXIT` (an exit by
    /// the average, or a starter's exit, decided); `None` for a lot that holds on, or none
    /// management holds. A person's correction does not buy an entry's remainder beside one
    /// (`leaving_of`; a person's buy of the pair is held to it too, `pair_buy_refusal_of`).
    pub fn lot_leaving(&self, position_id: &str) -> Option<&'static str> {
        leaving_of(self.book.lots.get(position_id)?)
    }

    /// What management knows of the order `intent_id`'s cancel (§9-3 U8); `None` for an order
    /// no lot sent.
    pub fn order_cancel(&self, intent_id: &str) -> Option<OrderCancelView> {
        let lot = self.book.lots.get(self.book.intents.get(intent_id)?)?;
        let track = lot
            .memory
            .buys
            .get(intent_id)
            .or_else(|| lot.memory.exits.get(intent_id).map(|ticket| &ticket.order))?;
        Some(OrderCancelView {
            state: track.state,
            wanted: track.cancel_wanted,
            sent: track.cancel_sent,
            mark: track.human.clone(),
        })
    }

    /// The held adopted lots whose entry froze no daily ATR (OVERHAUL-1103 item 1,
    /// [`PM_ENTRY_ATR_FILLED`]): position id, market, instrument and entry date of each lot the
    /// paper adoption tool opened (`paper_adopt.rs` — no view at its entry; its decision names
    /// only [`crate::paper_adopt::ADOPT_FACT_PREFIX`] facts; 10-21 `068270` held `EXT_ATR_UNKNOWN`
    /// at every NXT session since) holding a share, with a stop and an entry date, and no
    /// `atr_at_entry`. An entry the runner judged on a view that carried no actionable ATR
    /// ([`entry_atr`] `None`) keeps its designed fallback (the touch rule, the fixed-R trail).
    pub fn lots_without_entry_atr(&self) -> Vec<(String, MarketId, String, NaiveDate)> {
        let adopted = |lot: &ManagedLot| {
            let facts = &lot.memory.entry.root_facts;
            !facts.is_empty()
                && facts.iter().all(|fact| {
                    fact.as_str()
                        .starts_with(crate::paper_adopt::ADOPT_FACT_PREFIX)
                })
        };
        self.book
            .lots
            .values()
            .filter(|lot| {
                holds_share(lot)
                    && lot.memory.atr_at_entry.is_none()
                    && lot.state.stop().is_some()
                    && adopted(lot)
            })
            .filter_map(|lot| {
                let date = lot.memory.entry_date?;
                Some((
                    lot.position_id.clone(),
                    lot.memory.market,
                    lot.instrument().to_owned(),
                    date,
                ))
            })
            .collect()
    }

    /// Freezes `atr` — the daily ATR(14) over the completed sessions through `through`, the last
    /// session before the lot's entry date — as the entry ATR of the lot `position_id`, which
    /// froze none at its entry ([`ManageRuntime::lots_without_entry_atr`]): what [`entry_atr`]
    /// would have frozen at the entry decision. Put on the stop's scale as [`ManageRuntime::open_entry`]
    /// puts its own (rounded up), recorded once ([`PM_ENTRY_ATR_FILLED`]). Never over an ATR the lot
    /// holds, nor on a lot without a stop, gone or holding nothing; a value not positive on the
    /// stop's scale is not frozen (`Ok(None)` with why). Moves no stop and sends nothing: what
    /// reads the ATR — the extended session's breach buffer (`judge::ext`, which held
    /// `EXT_ATR_UNKNOWN` without it), the take-profit window, the focus band, the stop's raise room
    /// — reads it from the next call; a stop only rises (`stock_position` trail, reducer).
    ///
    /// # Errors
    ///
    /// [`ManageRuntime::run`]'s.
    pub fn fill_entry_atr(
        &mut self,
        position_id: &str,
        atr: Fixed,
        through: NaiveDate,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, Option<String>), ManageError> {
        let Some(lot) = self.book.lots.get(position_id) else {
            return Ok((
                ManageBatch::default(),
                Some(format!("{position_id} is no lot management holds")),
            ));
        };
        let Some(stop) = lot.state.stop() else {
            return Ok((
                ManageBatch::default(),
                Some("the lot has no stop".to_owned()),
            ));
        };
        if lot.memory.atr_at_entry.is_some() || !holds_share(lot) {
            return Ok((ManageBatch::default(), None));
        }
        let frozen = ceil_to_scale(atr, stop.scale())?;
        if frozen.raw() <= 0 {
            return Ok((
                ManageBatch::default(),
                Some(format!(
                    "the ATR {} (scale {}) is not positive on the stop's scale {}",
                    atr.raw(),
                    atr.scale(),
                    stop.scale()
                )),
            ));
        }
        let entry_date = lot.memory.entry_date;
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(position_id)?;
            lot.memory.atr_at_entry = Some(frozen);
            work.batch.outputs.push(ManageOutput::Recorded {
                position_id: position_id.to_owned(),
                cause: Cause::Lattice,
                code: PM_ENTRY_ATR_FILLED.to_owned(),
                detail: Some(format!(
                    "D1 ATR(14) {} over the sessions through {through} (entry {}) frozen as the \
                     lot's entry ATR - its entry froze none",
                    frozen.raw(),
                    entry_date.map_or_else(|| "unknown".to_owned(), |date| date.to_string()),
                )),
                intent_id: None,
            });
            work.put(lot);
            Ok(())
        })?;
        Ok((batch, None))
    }

    /// OVERHAUL-1103 O-21: the resting entries of `candidates` (by id) whose instrument's price basis
    /// moved since their scenario (`runner/basis_moved.rs`) — each lot of one of them holding
    /// nothing whose own entry works asks it to cancel ([`CancelReason::EntryBasisMoved`]) and
    /// closes its candidate ([`CandidateMove::Invalidated`] under that code — the hard-stop path's
    /// moves, [`withdraw_invalidated_entry`]). A lot holding a share is LIVE-12's (its books are
    /// re-based), never touched here; nothing is sold.
    ///
    /// # Errors
    ///
    /// [`ManageRuntime::run`]'s.
    pub fn withdraw_basis_moved(
        &mut self,
        candidates: &BTreeSet<String>,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        let ids: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                candidates.contains(lot.memory.candidate_id.as_str())
                    && lot.state.qty().raw() == 0
                    && !lot.memory.entry.filled
                    && !lot.state.phase().is_terminal()
                    && lot
                        .state
                        .entry()
                        .is_some_and(|entry| entry.status() == RungStatus::Working)
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(ManageBatch::default());
        }
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let intent = lot.memory.entry.intent_id.clone();
                let asked = want_cancel(work, &mut lot, &intent, CancelReason::EntryBasisMoved);
                if asked.is_ok() && moves_candidate(work, &lot) {
                    work.output(ManageOutput::Candidate(CandidateMove::Invalidated {
                        candidate: lot.memory.candidate_id.clone(),
                        cause: CancelReason::EntryBasisMoved.code(),
                    }));
                }
                work.put(lot);
                asked?;
            }
            Ok(())
        })
    }

    /// A person's `TP_LINE` on the lot `position_id` (§9-3, audit #5 HIGH-2, lead 6e 10-15) —
    /// or their `ORDER_MODIFY` of the line's touch order, at its new limit: the line set, moved
    /// or retired (`line` `None`), at the lot's price scale, positive, on the market's tick grid.
    /// A touch order resting at the old line is asked to cancel (`HUMAN_TP_MOVED`,
    /// `HUMAN_TP_RETIRED`; a refusal is asked again, as a machine's is); the new line is watched
    /// from the next clock call. Risk-reducing: no gate holds it. [`TpLineOutcome`].
    pub fn on_human_tp_line(
        &mut self,
        position_id: &str,
        line: Option<Price>,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, TpLineOutcome), ManageError> {
        if !self.book.lots.contains_key(position_id) {
            return Ok((
                ManageBatch::default(),
                TpLineOutcome::Refused {
                    code: "LOT_UNKNOWN".to_owned(),
                    detail: format!("{position_id} is no lot management holds"),
                },
            ));
        }
        let mut outcome = None;
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(position_id)?;
            let result = human_tp_line(work, &mut lot, line, false);
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal(
            "a person's take-profit line decided nothing",
        ))?;
        Ok((batch, outcome))
    }

    /// A person's correction of their take-profit's touch order to `line` (`ORDER_MODIFY`, §9-3;
    /// owner ticket design 2026-10-19): the nearest of their take-profit lines moves to it — the
    /// one the order rests at; the others stay. On a lot with the single line, the line moves, as
    /// [`ManageRuntime::on_human_tp_line`] does.
    ///
    /// # Errors
    ///
    /// As [`ManageRuntime::on_human_tp_line`].
    pub fn on_human_tp_move(
        &mut self,
        position_id: &str,
        line: Price,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, TpLineOutcome), ManageError> {
        if !self.book.lots.contains_key(position_id) {
            return Ok((
                ManageBatch::default(),
                TpLineOutcome::Refused {
                    code: "LOT_UNKNOWN".to_owned(),
                    detail: format!("{position_id} is no lot management holds"),
                },
            ));
        }
        let mut outcome = None;
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(position_id)?;
            let result = human_tp_line(work, &mut lot, Some(line), true);
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal(
            "a person's take-profit correction decided nothing",
        ))?;
        Ok((batch, outcome))
    }

    /// A person's sell resting on `instrument` of `account` ([`Work::human_sell_resting`]): the
    /// runner's `place_entry` holds a person's `NEW_ENTRY` of the pair back while one works
    /// (`HUMAN_SELL_RESTING`, §9-3, audit #5 HIGH-2). The first one's intent.
    pub fn human_sell_resting(&self, account: &AccountKey, instrument: &str) -> Option<String> {
        self.book
            .lots
            .values()
            .filter(|lot| lot.account == *account && lot.instrument() == instrument)
            .flat_map(|lot| lot.memory.exits.iter())
            .find(|(_, ticket)| ticket.order.working() && persons_sell(ticket.cause))
            .map(|(intent, _)| intent.clone())
    }

    /// Whether the order `intent_id` is a lot's take-profit touch order (`HUMAN_TP`, §9-3).
    pub fn is_human_tp(&self, intent_id: &str) -> bool {
        self.book
            .intents
            .get(intent_id)
            .and_then(|position| self.book.lots.get(position))
            .and_then(|lot| lot.memory.exits.get(intent_id))
            .is_some_and(|ticket| ticket.cause == Cause::HumanTp)
    }

    /// The sell that answers the human protective command `command_id` on the lot `position_id`
    /// ([`ManageRuntime::on_protect`]): its intent, `""` when the lot had no share and the
    /// withdrawal answered it; `None` while unanswered (held, or not yet presented).
    pub fn protect_answer(&self, position_id: &str, command_id: &str) -> Option<&str> {
        self.book
            .lots
            .get(position_id)?
            .memory
            .protect_commands
            .get(command_id)
            .map(String::as_str)
    }

    /// What the person's protective command `command_id` on the lot `position_id` waits out
    /// (module doc, "Re-issue backoff"; lead 6e 10-15): the sell answering it that preflight or
    /// the venue last refused, and that refusal as recorded — until the venue takes one of its
    /// sells or the lot fills. `None` while none was refused since.
    pub fn protect_refusal(&self, position_id: &str, command_id: &str) -> Option<(&str, &str)> {
        let refused = self
            .book
            .lots
            .get(position_id)?
            .memory
            .protect_refused
            .get(command_id)?;
        Some((refused.intent_id.as_str(), refused.refusal.as_str()))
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

    /// Whether `lot` is judged on a close at all (OVERHAUL-1103 O-27): a person's invalidation
    /// line always is; else its package must judge the close break in the lot's market
    /// ([`PmPackage::judges_close_break`], read by [`x_line`] the same way).
    fn judges_close_break(&self, lot: &ManagedLot) -> bool {
        lot.memory
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.invalidation.is_some())
            || self
                .packages
                .get(lot.state.pin().package_hash())
                .is_some_and(|package| package.judges_close_break(lot))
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
        // No cancel goes at an opening (`run_call`): the entry's frame is the room's already.
        self.run_call(seq, Some(at.decision_at_ns()), false, |work| {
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

    /// O-24b: the refused (`REJECTED`) ladder leg orders of the open lots whose refusal the lot
    /// has not kept — orders refused before the lot kept refusals (10-23 MNST · WDS · OMCL · IBM,
    /// 10-30 008930): the runner reads each one's refusal from the execution ledger once a run
    /// ([`ManageRuntime::note_leg_refusal`]).
    pub fn refused_legs_unread(&self) -> Vec<String> {
        self.book
            .lots
            .values()
            .filter(|lot| !lot.state.phase().is_terminal())
            .flat_map(|lot| {
                let Some(ladder) = lot.memory.ladder.as_ref() else {
                    return Vec::new();
                };
                lot.state
                    .ladder()
                    .rungs()
                    .iter()
                    .filter(|rung| rung.status() == RungStatus::Reaped)
                    .filter_map(|rung| rung.order().map(|order| order.order_id().as_str()))
                    .filter(|intent| {
                        ladder.leg_sent_on.contains_key(*intent)
                            && !ladder.leg_refused.contains_key(*intent)
                            && lot.memory.buys.get(*intent).and_then(|track| track.state)
                                == Some(OrderState::Rejected)
                    })
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    /// O-24b: keeps `refusal` (the ledger's `PreflightDenied` / `Rejected` reason) as the refusal
    /// of the leg order `intent_id` ([`ManageRuntime::refused_legs_unread`]); one kept already
    /// stays. Nothing else of the lot moves — its next judgement reads it.
    pub fn note_leg_refusal(&mut self, intent_id: &str, refusal: &str) {
        for lot in self.book.lots.values_mut() {
            if let Some(ladder) = lot.memory.ladder.as_mut()
                && ladder.leg_sent_on.contains_key(intent_id)
            {
                ladder
                    .leg_refused
                    .entry(intent_id.to_owned())
                    .or_insert_with(|| refusal_code(refusal));
            }
        }
    }

    /// The buy orders of the lots whose last reconciliation answer their books could not
    /// state (`reconcile_stuck`) — the runner reads each one's latest answer again
    /// ([`ManageRuntime::restate_stuck`]).
    pub fn stuck_buy_intents(&self) -> Vec<String> {
        self.book
            .lots
            .values()
            .filter(|lot| lot.memory.reconcile_stuck && !lot.state.phase().is_terminal())
            .flat_map(|lot| lot.memory.buys.keys().cloned())
            .collect()
    }

    /// 정민님 2026-11-03: the broker's holding of each lot's pair for this tick, by position id
    /// ([`BrokerPosition`]) — the runner's guarded read (`HostService::capital_view`: shares and
    /// 매입금액, none while a fill since or an unconfirmed order may make them differ) and whether
    /// the holding is the lot's alone. An answer about a lot's own order its books cannot state
    /// is taken at it ([`adopted_truth`]); a lot not listed has none this tick. Replaces the
    /// last statement whole.
    pub fn set_broker_positions(&mut self, positions: BTreeMap<String, BrokerPosition>) {
        self.stuck_read_at
            .retain(|position_id, _| positions.contains_key(position_id));
        self.broker_positions = positions;
    }

    /// The buy orders of each stuck lot ([`ManageRuntime::stuck_buy_intents`]) whose broker
    /// holding ([`ManageRuntime::set_broker_positions`]) is an answer its orders were not read
    /// again at yet — the runner hands each one's latest answer back
    /// ([`ManageRuntime::restate_stuck`]), so a lot left stuck before the broker's holding could
    /// be read (a restart's first tick, an older build's refusal: 2026-11-03 KR-PAPER-1 008930)
    /// takes it at the next fresh answer, not only once a run. Marks them read at it.
    pub fn stuck_buy_intents_on_new_answer(&mut self) -> Vec<String> {
        let mut due = Vec::new();
        for lot in self.book.lots.values() {
            if !lot.memory.reconcile_stuck || lot.state.phase().is_terminal() {
                continue;
            }
            let Some(position) = self.broker_positions.get(&lot.position_id) else {
                continue;
            };
            if self.stuck_read_at.get(&lot.position_id) == Some(&position.observed_at_ns) {
                continue;
            }
            self.stuck_read_at
                .insert(lot.position_id.clone(), position.observed_at_ns);
            due.extend(lot.memory.buys.keys().cloned());
        }
        due
    }

    /// 정민님 2026-11-03: escalates each of `diverged` — a system lot, its pair's only one, whose
    /// shares the broker's holding has differed from across [`DIVERGED_ANSWERS`] distinct guarded
    /// answers in a row (the runner counts them) — as `LOT_BROKER_QTY_DIVERGED` with the detail
    /// given. The runner states it once an episode. Sends nothing, moves no book.
    pub fn escalate_diverged(
        &mut self,
        diverged: &[(String, String)],
        seq: &mut u64,
        at_ns: i64,
    ) -> Result<ManageBatch, ManageError> {
        self.run_call(seq, Some(at_ns), false, |work| {
            for (position_id, detail) in diverged {
                if !work.book.lots.contains_key(position_id) {
                    continue;
                }
                work.output(ManageOutput::Held {
                    position_id: position_id.clone(),
                    cause: Cause::Reconcile,
                    reason: HoldReason::LotBrokerQtyDiverged,
                    detail: Some(detail.clone()),
                    evidence: HoldEvidence::default(),
                });
            }
            Ok(())
        })
    }

    /// Applies again each `facts` reconciliation answer (`ReconcileResolved`, the latest of
    /// its order) whose lot is still stuck on one ([`ManageRuntime::stuck_buy_intents`]) and
    /// whose books still state the order otherwise — an answer a build refused that this one
    /// can state (2026-10-23 KR-PAPER-1 215200, [`blended_avg`]). Facts at or below the lot's
    /// applied cursor are what this reads; the cursor does not move. Any other fact, and an
    /// answer the books already state, changes nothing.
    pub fn restate_stuck(
        &mut self,
        facts: &[ExecutionFact],
        seq: &mut u64,
    ) -> Result<ManageBatch, ManageError> {
        self.run(seq, None, |work| {
            for fact in facts {
                let Some(position_id) = work.book.intents.get(&fact.intent_id).cloned() else {
                    continue;
                };
                let mut lot = work.take(&position_id)?;
                let result = restate_stuck_answer(work, &mut lot, fact);
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// FIX-1025 A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): each of
    /// `holdings` — a lot's position id, the shares the broker holds of its pair and what it
    /// states they cost (매입금액) — becomes the lot's book
    /// (`PositionEvent::BrokerRestated`: the stop, the plan, the orders stay; the 1R takes the
    /// risk the book carries over it). Which lot holds a pair's broker holding is the runner's
    /// to judge (one lot per pair, the answer guarded — `HostService::capital_view`). A lot
    /// that already holds that book, or that is closed, changes nothing; one the reducer
    /// refuses — a fill held for reconciliation, its broker truth unknown, sells working for
    /// more than the broker holds — is left as it was and named in the second list with why,
    /// for the runner to state; every other lot proceeds. Sends nothing.
    pub fn restate_from_broker(
        &mut self,
        holdings: &[(String, Qty, Money)],
        seq: &mut u64,
        at_ns: i64,
    ) -> Result<(ManageBatch, Vec<(String, String)>), ManageError> {
        let mut refused = Vec::new();
        let batch = self.run_call(seq, Some(at_ns), false, |work| {
            for (position_id, qty, cost) in holdings {
                let Some(held) = work.book.lots.get(position_id) else {
                    continue;
                };
                if held.state.phase().is_terminal()
                    || (held.state.qty() == *qty && held.state.cost_basis() == *cost)
                {
                    continue;
                }
                let mut lot = work.take(position_id)?;
                let ordering = work.key(
                    PriorityClass::Position,
                    0,
                    format!("broker:{position_id}:{at_ns}"),
                )?;
                let event = PositionEvent::BrokerRestated {
                    ordering,
                    qty: *qty,
                    cost_basis: *cost,
                };
                let mut trial = lot.clone();
                match reduce(&mut trial, &event, Quality::Healthy, &HoldPolicy) {
                    Ok(_) => lot = trial,
                    Err(error) => refused.push((position_id.clone(), error.to_string())),
                }
                // A holding of none closes the lot: its close is stated as any close is.
                let closed = close_out(work, &mut lot, None, at_ns);
                work.put(lot);
                closed?;
            }
            Ok(())
        })?;
        Ok((batch, refused))
    }

    /// FIX-1025 B10: drops each of `position_ids` that is closed — the lot, the orders it owned
    /// (a later fact of one is then no lot's: `ManageBatch::unowned`), its traces and faults —
    /// and returns the ones dropped; a lot not closed, or not held, is kept. The runner drops a
    /// lot only once its `EXIT` note is on record, in the commit that deletes its row
    /// (`DayRecords::pruned`).
    pub fn forget_closed(&mut self, position_ids: &[String]) -> Vec<String> {
        let mut dropped = Vec::new();
        for position_id in position_ids {
            if !self
                .book
                .lots
                .get(position_id)
                .is_some_and(|lot| lot.state.phase().is_terminal())
            {
                continue;
            }
            self.book.lots.remove(position_id);
            self.book.intents.retain(|_, owner| owner != position_id);
            self.traces.remove(position_id);
            self.last_prints.remove(position_id);
            self.faults.retain(|(owner, _), _| owner != position_id);
            dropped.push(position_id.clone());
        }
        dropped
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
                    judge::bar_tick(work, lot, &bar)
                });
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// Judges one extended session (정민님 결정 ⑦) for every lot of its
    /// instrument (`judge::ext`): a breach of the stop less
    /// [`EXT_BREACH_ATR_PPM`] of the entry ATR sells in that session when the
    /// broker takes orders now, and arms the protection deadline while its
    /// window is closed; an account whose venue takes no extended order holds
    /// it for the first regular print (D6). A lot whose books refuse its
    /// decision is frozen alone.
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
        let what = format!("EXTENDED {} at {now}", mark.session_kind);
        self.run(seq, Some(now), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::AfterHoursBreach,
                    &what,
                    |work, lot| judge::ext_tick(work, lot, mark, calendar, gates, at),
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
        for id in &ids {
            self.last_prints.insert(id.clone(), mark.price);
        }
        let what = format!("MARK at {now}");
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = contained(work, &mut lot, Cause::Lattice, &what, |work, lot| {
                    judge::mark_tick(work, lot, mark, calendar, gates, at)
                })
                .and_then(|()| {
                    contained(work, &mut lot, Cause::LadderLeg, &what, |work, lot| {
                        judge::ladder_mark_tick(work, lot, mark, calendar, gates, at)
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
    /// whose books refuse its fallback is frozen alone. FIX-1028: also a lot
    /// whose loss-cutting exit waited out the market's data
    /// ([`EXIT_QUOTE_WAIT_NS`]) — its protective sell.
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
                    && (deadline_passed(lot, now)
                        || lot.memory.reissue.is_some()
                        || quote_fallback_due(
                            lot,
                            gates
                                .accounts
                                .get(lot.account.account_id())
                                .and_then(|account| account.instruments.get(lot.instrument()))
                                .unwrap_or(&InstrumentGates::UNKNOWN),
                            now,
                        )
                        .is_some())
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        // The resting buys that may no longer wait (module doc, "Withdrawals"; `judge::withdraw`):
        // the lots with a working buy.
        // FIX-1021 A3: a limit the planning pass placed in the pre-open order window rests for
        // the opening auction, so that window keeps it as the regular session's does.
        let window = add_window_open(calendar, now)
            || crate::execution::extended_hours::in_pre_open_window(calendar, now);
        let working = |status: RungStatus| status == RungStatus::Working;
        let withdrawing: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.market() == market
                    && (lot
                        .state
                        .entry()
                        .is_some_and(|entry| working(entry.status()))
                        || lot
                            .state
                            .ladder()
                            .rungs()
                            .iter()
                            .any(|rung| working(rung.status())))
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        // A person's take-profit lines (§9-3, audit #5 HIGH-2, `judge::tp_watch_tick`).
        let take_profits: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.market() == market
                    && (lot.memory.human_tp.is_some()
                        || lot
                            .memory
                            .tp
                            .as_ref()
                            .is_some_and(|tp| tp.state == "Guarded"))
            })
            .map(|lot| lot.position_id.clone())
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
                    |work, lot| judge::clock_tick(work, lot, gates, session, now, calendar),
                );
                work.put(lot);
                result?;
            }
            for id in &withdrawing {
                let mut lot = work.take(id)?;
                let result = judge::withdraw_tick(work, &mut lot, gates, calendar, window, now);
                work.put(lot);
                result?;
            }
            for id in &take_profits {
                let mut lot = work.take(id)?;
                let result = contained(work, &mut lot, Cause::HumanTp, &what, |work, lot| {
                    judge::tp_watch_tick(work, lot, gates, session, now, calendar)
                });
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
                let result = judge::kill_tick(work, &mut lot, *killed, engaged, now, &what, reason);
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// A ladder re-arm latch a scope hold set before only an account kill could (audit 11-01,
    /// 정민님 '권장대로': 18 lots latched by the US daily loss hold of a runner close the broker did
    /// not state) goes back on, on an account whose kill switch never engaged (the caller's read,
    /// `HostService::kill_never_engaged`) — a kill's latch stays. The lots' legs then re-arm as
    /// the ladder allows; nothing else moves.
    ///
    /// # Errors
    ///
    /// As [`ManageRuntime::on_kill_scoped`].
    pub fn release_scope_latches(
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
                    && judge::rearm_off_by_kill(lot)
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        if ids.is_empty() {
            return Ok(ManageBatch::default());
        }
        self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                judge::release_rearm_latch(&mut lot);
                work.put(lot);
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
        let now = at.decision_at_ns();
        self.run(seq, Some(now), |work| {
            for id in &ids {
                let mut lot = work.take(id)?;
                let result = judge::drain_tick(work, &mut lot, now);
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
                judge::human_tick(work, lot, request, session, gates, at, calendar)
            });
            work.put(lot);
            result
        })
    }

    /// A person's `ADD` ([`HumanAddRequest`], `plan/impl/STAGE-BOUNDARIES.md` §9-3, U5d; lead 6e
    /// 10-15): a `PYRAMID` rung of the shares they asked at their limit
    /// (`PositionEvent::HumanAddRequested`) — the system's own sizing of its adds (×0.5 of the
    /// previous leg, at most three) does not apply, nor its in-profit condition: below the average
    /// is the person's to choose, at or under the stop never (`BELOW_INVALIDATION`, `AGENTS.md`
    /// §2's line, owner 10-15) — nor the other held lots' stops, each read at the lower of the
    /// add's limit and its [`HumanAddRequest::reservation`] (a market buy's ask; safety audit #7
    /// F4). Every other safety line does: the instrument's fresh bid
    /// ([`HumanAddRequest::mark`]) fed to the books first and no breach of the stop armed
    /// (`PROTECTION_DUE`), one add at a time. It raises the lot's 1R by its own risk at the stop
    /// in force (owner-decision 9, `risk_budget_from` → `risk_budget_to` on its link: "위험 예산
    /// X → Y") — sent as a
    /// `LIMIT` `BUY` for their time in force, actor `HUMAN`, the popup's amount confirmation on
    /// the intent ([`Cause::HumanAdd`]). It never sizes the person's shares down and never
    /// cancels an order for them: a
    /// lot whose entry, main entry or ladder legs still work, or whose sell works, refuses it, as
    /// does a live account's cap it does not fit whole, the account's free cash after the call's
    /// buys, or a lot not open — [`HumanAddOutcome::Refused`], nothing changed but the mark the
    /// fresh bid set once the add reached it. The account's
    /// brakes and its link's room are the caller's to judge before it asks.
    #[allow(clippy::too_many_arguments)]
    pub fn on_human_add(
        &mut self,
        request: &HumanAddRequest,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, HumanAddOutcome), ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        if !self.book.lots.contains_key(&request.position_id) {
            return Ok((
                ManageBatch::default(),
                HumanAddOutcome::Refused {
                    code: "LOT_UNKNOWN".to_owned(),
                    detail: format!("{} is no lot management holds", request.position_id),
                },
            ));
        }
        let now = at.decision_at_ns();
        let mut outcome = None;
        let batch = self.run(seq, Some(now), |work| {
            let mut lot = work.take(&request.position_id)?;
            let result = same_market(calendar, lot.market())
                .and_then(|()| human_add(work, &mut lot, request, session, calendar, gates, now));
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal("a person's add decided nothing"))?;
        Ok((batch, outcome))
    }

    /// A person's `ORDER_CANCEL` (`modify` false) or `ORDER_MODIFY` (`modify` true) of the order
    /// `intent_id` (`plan/impl/STAGE-BOUNDARIES.md` §9-3 U8; lead 6e 10-15): its cancel wanted
    /// under [`CancelReason::HumanCancel`] or [`CancelReason::HumanModify`] and marked as
    /// `command_id`'s on the order's record ([`HumanCancelMark`]) — [`HumanCancelOutcome::Asked`],
    /// sent at the end of the call when the venue holds the order (held with the account's
    /// frames, §9-5 g4l). Nothing is asked of an order that ended, one the system already
    /// withdraws, one another person's command cancels or corrects, or one no lot sent. A
    /// correction's cancel the venue refuses is not asked again (`refused` on the mark: the
    /// order stands, the lot's as before); a cancel's is, as a machine's is. A person's sell
    /// their own cancel took stays answered for the command that sold it ([`exit_cancelled`]).
    pub fn on_human_cancel(
        &mut self,
        command_id: &str,
        intent_id: &str,
        modify: bool,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, HumanCancelOutcome), ManageError> {
        let Some(position_id) = self.book.intents.get(intent_id).cloned() else {
            return Ok((ManageBatch::default(), HumanCancelOutcome::Unknown));
        };
        let mut outcome = None;
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            let mut lot = work.take(&position_id)?;
            let result = human_cancel(
                work,
                &mut lot,
                (command_id, intent_id, modify),
                at.decision_at_ns(),
            );
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal("a person's cancel decided nothing"))?;
        Ok((batch, outcome))
    }

    /// A person's `STOP_RAISE` ([`StopRaiseRequest`], `plan/impl/STAGE-BOUNDARIES.md` §9-3, U8;
    /// lead 6e 10-15): the lot's stop moved up to theirs (`StopUpdateRequested`), recorded on the
    /// lot's PM link under [`Cause::HumanStopRaise`], actor `HUMAN`. Raise-only and strictly up:
    /// a stop not above the one in force is refused `STOP_NOT_ABOVE`, the lot untouched; it is a
    /// brake — no gate, no session holds it. A stop at or over the price leaves the lot's next
    /// mark to judge the breach, as any stop does.
    #[allow(clippy::too_many_arguments)]
    pub fn on_human_stop_raise(
        &mut self,
        request: &StopRaiseRequest,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, StopRaiseOutcome), ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        if !self.book.lots.contains_key(&request.position_id) {
            return Ok((
                ManageBatch::default(),
                StopRaiseOutcome::Refused {
                    code: "LOT_UNKNOWN".to_owned(),
                    detail: format!("{} is no lot management holds", request.position_id),
                },
            ));
        }
        let now = at.decision_at_ns();
        let mut outcome = None;
        let batch = self.run(seq, Some(now), |work| {
            let mut lot = work.take(&request.position_id)?;
            let result = same_market(calendar, lot.market()).and_then(|()| {
                human_stop_raise(work, &mut lot, request, session, calendar, gates, now)
            });
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal(
            "a person's stop raise decided nothing",
        ))?;
        Ok((batch, outcome))
    }

    /// A person's `LOT_LINES` of a held lot (owner ticket design 2026-10-19, lead 10-19): the
    /// sections it replaces, judged whole against the lot as it is — every share's stop only
    /// rises, the stop lines' shares are the lot's line quantity, the take-profit lines' at most
    /// that, above the highest stop line on the tick grid, the invalidation line above the lowest
    /// stop line, one stop line on a playbook lot — then applied together: the lot's stop raised
    /// to the lowest line, the lines kept, every unfilled leg at or under the highest line
    /// withdrawn, a take-profit touch order of the old lines asked to cancel. A brake: no new-risk
    /// gate, no session holds it.
    ///
    /// # Errors
    ///
    /// A fenced writer, a calendar of another market, a lot whose books refuse a raise they
    /// should take, a sequence past its end.
    pub fn on_human_lot_lines(
        &mut self,
        request: &LotLinesRequest,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<(ManageBatch, LotLinesOutcome), ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        if !self.book.lots.contains_key(&request.position_id) {
            return Ok((
                ManageBatch::default(),
                LotLinesOutcome::Refused {
                    code: "LOT_UNKNOWN".to_owned(),
                    detail: format!("{} is no lot management holds", request.position_id),
                },
            ));
        }
        let now = at.decision_at_ns();
        let mut outcome = None;
        let batch = self.run(seq, Some(now), |work| {
            let mut lot = work.take(&request.position_id)?;
            let result = same_market(calendar, lot.market()).and_then(|()| {
                human_lot_lines(work, &mut lot, request, session, calendar, gates, now)
            });
            work.put(lot);
            outcome = Some(result?);
            Ok(())
        })?;
        let outcome = outcome.ok_or(ManageError::Internal(
            "a person's lot lines decided nothing",
        ))?;
        Ok((batch, outcome))
    }

    /// `STRATEGY.md` §7-1 ⑤ 악재공시 즉시 전량청산 (module doc, "Calls"): each lot of
    /// `account_id` that holds shares and is not already leaving is judged on its instrument's
    /// filings as the account's sources hold them (`AccountGates::sources`; `judge::disclosure`,
    /// exit x1): an adverse filing since its entry takes `ExitRequested{PROTECTIVE}` — a
    /// whole-lot `MARKET` sell the kill switch does not stop — under the protective gates; a closed
    /// lot, one that holds nothing (its `DAY` entry was placed before the filing could be read)
    /// or one already exiting changes nothing. Presented on every tick, so a sell that ends
    /// unfilled is issued again (a refused one after its backoff). A decision the lot's books
    /// refuse freezes the lot.
    pub fn on_disclosure(
        &mut self,
        account_id: &str,
        session: Option<SessionState>,
        calendar: &dyn MarketCalendar,
        gates: &ManageGates,
        seq: &mut u64,
        at: Pit4,
    ) -> Result<ManageBatch, ManageError> {
        if gates.writer_fenced {
            return Err(ManageError::WriterFenced);
        }
        let judged: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.account.account_id() == account_id
                    && !lot.state.phase().is_terminal()
                    && lot.state.phase() != PositionPhase::Exiting
                    && lot.state.qty().raw() > 0
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        if judged.is_empty() {
            return Ok(ManageBatch::default());
        }
        let now = at.decision_at_ns();
        self.run(seq, Some(now), |work| {
            for id in &judged {
                let what = format!("DISCLOSURE {id} at {now}");
                let mut lot = work.take(id)?;
                let result = contained(
                    work,
                    &mut lot,
                    Cause::AdverseDisclosure,
                    &what,
                    |work, lot| {
                        same_market(calendar, lot.market())?;
                        judge::disclosure_tick(work, lot, session, gates, at, calendar)
                    },
                );
                work.put(lot);
                result?;
            }
            Ok(())
        })
    }

    /// The closing judgement (`judge::close`, exit x7 / x8): a §4-1 X-model lot is judged on
    /// `X` (the judgement of a lot without the model, §7-1 ③ 종가확정 이탈, retired with the
    /// V1-V3 grids, K3), in the KR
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
                    |work, lot| {
                        judge::close_tick(
                            work,
                            lot,
                            Some(mark),
                            mark.session,
                            calendar,
                            gates,
                            at,
                            "",
                        )
                    },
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
    /// records the day `X_CONFIRM_NOT_READY` (exit x7u, `judge::close`) — no silent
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
                        && self.judges_close_break(lot)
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
                    |work, lot| {
                        judge::close_tick(work, lot, None, session, calendar, gates, at, why)
                    },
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
                        && (lot.memory.entry_structure_lo.is_some()
                            || lot
                                .memory
                                .ticket
                                .as_ref()
                                .is_some_and(|ticket| ticket.invalidation.is_some()))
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

    /// FLOW-1018 §1-7 '프로필' (G2 strategy audit M1): the instruments of every account's rebuy
    /// watch in force at `now`, with the lot's market — the runner keeps them on the watch list
    /// and the HOT set for the watch's sessions, so a support setup's discovery and its trigger
    /// reach them.
    pub fn rebuy_watched(&self, bars: &BarStore, now: i64) -> BTreeMap<String, MarketId> {
        self.book
            .lots
            .values()
            .filter(|lot| profile::rebuy_gate(lot, bars, now).is_some())
            .map(|lot| (lot.instrument().to_owned(), lot.market()))
            .collect()
    }

    /// G2 safety audit 2 MED residual: the instruments of `account_id`'s closed lots whose rebuy
    /// watch has not passed its last session at `now` — whatever its support (a split not carried
    /// yet would read as the support broken): the runner reads their capital actions so the watch
    /// is carried across them ([`ManageRuntime::on_corporate_actions`]).
    /// 2026-10-28 (lead decision, the re-entry cooldown): `account_id`'s instruments on
    /// `calendar`'s market a loss-cutting exit closed a lot of ([`ManageMemory::cooldown`]) whose
    /// cooldown is in force at `now` — the exit's market-local session and the next trading session
    /// — by instrument, the latest exit's; what the planner's `g12k` reads
    /// (`PlanMarket::cooldown`). Read off the closed lots the runtime restores, so a restart keeps
    /// it. A calendar that cannot name the next session keeps the cooldown in force.
    pub fn cooldown_gates(
        &self,
        account_id: &str,
        calendar: &dyn MarketCalendar,
        now: i64,
    ) -> BTreeMap<String, super::plan::CooldownGate> {
        use chrono::Datelike;
        let market = calendar.market();
        let tz = market_tz(market);
        let day = |date: NaiveDate| {
            i64::from(date.year()) * 10_000 + i64::from(date.month()) * 100 + i64::from(date.day())
        };
        let today = local_datetime(now, tz).date_naive();
        let mut gates: BTreeMap<String, (i64, super::plan::CooldownGate)> = BTreeMap::new();
        for lot in self.book.lots.values().filter(|lot| {
            lot.account.account_id() == account_id
                && lot.market() == market
                && lot.state.phase().is_terminal()
        }) {
            let Some(cooldown) = lot.memory.cooldown.as_ref() else {
                continue;
            };
            let exit_day = local_datetime(cooldown.exit_at_ns, tz).date_naive();
            let until = stock_data::calendar::trading_days::add_trading_days(calendar, exit_day, 1)
                .ok()
                .flatten();
            if until.is_some_and(|until| today > until) {
                continue;
            }
            let gate = super::plan::CooldownGate {
                cause: cooldown.cause.clone(),
                exit_day: day(exit_day),
                until_day: until.map(day),
                lot_id: lot.lot_id.as_str().to_owned(),
            };
            let later = gates
                .get(lot.instrument())
                .is_none_or(|(kept, _)| cooldown.exit_at_ns >= *kept);
            if later {
                gates.insert(lot.instrument().to_owned(), (cooldown.exit_at_ns, gate));
            }
        }
        gates
            .into_iter()
            .map(|(instrument, (_, gate))| (instrument, gate))
            .collect()
    }

    pub fn rebuy_watch_instruments(&self, account_id: &str, now: i64) -> BTreeSet<String> {
        self.book
            .lots
            .values()
            .filter(|lot| {
                lot.account.account_id() == account_id
                    && lot.state.phase().is_terminal()
                    && lot
                        .memory
                        .rebuy
                        .as_ref()
                        .is_some_and(|watch| profile::watch_open_on(watch, lot.market(), now))
            })
            .map(|lot| lot.instrument().to_owned())
            .collect()
    }

    /// FLOW-1018 §1-7 '구현 10-18 — 프로필' (정민님 10-18 '재매수 대기'): the rebuy watches in force on
    /// `account_id`'s instruments at `now` (`profile::rebuy_gate`: a closed lot's watch whose last
    /// session has not passed and whose support no completed D1 close broke), by instrument —
    /// what the planner's `g12r` reads (`PlanMarket::rebuy`).
    pub fn rebuy_gates(
        &self,
        account_id: &str,
        bars: &BarStore,
        now: i64,
    ) -> BTreeMap<String, super::plan::RebuyGate> {
        let mut gates: BTreeMap<String, super::plan::RebuyGate> = BTreeMap::new();
        for lot in self
            .book
            .lots
            .values()
            .filter(|lot| lot.account.account_id() == account_id)
        {
            let Some(gate) = profile::rebuy_gate(lot, bars, now) else {
                continue;
            };
            // Two closed lots of one instrument: the later exit's watch.
            let later = gates.get(lot.instrument()).is_none_or(|kept| {
                (gate.exit_day, gate.until_day) >= (kept.exit_day, kept.until_day)
            });
            if later {
                gates.insert(lot.instrument().to_owned(), gate);
            }
        }
        gates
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
                judge::main_tick(work, lot, draft, session, gates, at, calendar)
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
                    judge::closed_tick(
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
    ///
    /// The live link's room ([`ManageRuntime::set_live_room`]) is the call's to take from: what
    /// it sent of the live accounts' frames is gone from it for the next call, unless the runner
    /// states it again.
    fn run(
        &mut self,
        seq: &mut u64,
        at_ns: Option<i64>,
        call: impl FnOnce(&mut Work<'_>) -> Result<(), ManageError>,
    ) -> Result<ManageBatch, ManageError> {
        self.run_call(seq, at_ns, true, call)
    }

    /// [`ManageRuntime::run`]; `flush` = the call ends by sending the cancels it can
    /// ([`flush_cancels`]). Opening a lot ([`ManageRuntime::open_entry`]) wants no cancel and sends
    /// none: the lot's entry is the planner's or the person's frame, taken from the room before
    /// the call, so a cancel an earlier call left waiting for the live link's room must not take
    /// that frame at the opening — it goes at the end of the next call that decides.
    fn run_call(
        &mut self,
        seq: &mut u64,
        at_ns: Option<i64>,
        flush: bool,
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
            judgment: &self.judgment,
            live_accounts: self.live_room.as_ref().map(|live| &live.accounts),
            primary: &self.primary,
            live_room_left: self.live_room.as_ref().map_or(0, |live| live.frames),
            book: self.book.clone(),
            cursor: *seq,
            batch: ManageBatch::default(),
            cash_spent: match (at_ns, &self.tick_cash) {
                (Some(at), Some(tick)) if tick.at_ns == at => tick.spent.clone(),
                _ => BTreeMap::new(),
            },
            live_spent: match (at_ns, &self.tick_cash) {
                (Some(at), Some(tick)) if tick.at_ns == at => tick.live_spent.clone(),
                _ => BTreeMap::new(),
            },
            held: BTreeSet::new(),
            traces: view::Traces::default(),
            at_ns,
            faults: self.faults.clone(),
            funding: &self.funding,
            broker_positions: &self.broker_positions,
            last_prints: &self.last_prints,
        };
        call(&mut work)?;
        if flush {
            flush_cancels(&mut work);
        }
        let Work {
            mut book,
            cursor,
            mut batch,
            cash_spent,
            live_spent,
            live_room_left,
            traces,
            faults,
            ..
        } = work;
        self.faults = faults;
        if let Some(live) = self.live_room.as_mut() {
            live.frames = live_room_left;
        }
        if let Some(at_ns) = at_ns {
            self.tick_cash = Some(TickCash {
                at_ns,
                spent: cash_spent,
                live_spent,
            });
        }
        batch.changed = book
            .lots
            .iter()
            .filter(|(id, lot)| self.book.lots.get(*id) != Some(*lot))
            .map(|(id, _)| id.clone())
            .collect();
        // The containment (lead 6e 10-15): a changed lot the judgment layer's shape cannot carry
        // is written in the older document — escalated once an episode, never refusing the call.
        for id in &batch.changed {
            let Some(lot) = book.lots.get_mut(id) else {
                continue;
            };
            match sidecar::split_refusal(&lot.memory) {
                Some(why) if !lot.memory.sidecar_contained => {
                    lot.memory.sidecar_contained = true;
                    batch.outputs.push(ManageOutput::Held {
                        position_id: id.clone(),
                        cause: Cause::Lattice,
                        reason: HoldReason::SidecarUnrepresentable,
                        detail: Some(format!(
                            "{why} - the sidecar is written in the older document"
                        )),
                        evidence: HoldEvidence::default(),
                    });
                }
                Some(_) => {}
                None => lot.memory.sidecar_contained = false,
            }
        }
        if cursor != *seq {
            book.issued_seq = cursor;
        }
        self.book = book;
        self.keep_traces(traces);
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
    judgment: &'p judge::Judgment,
    /// The accounts whose frames travel the live link ([`ManageRuntime::set_live_room`]);
    /// `None` = no live link is open.
    live_accounts: Option<&'p BTreeSet<String>>,
    /// [`ManageRuntime::primary`].
    primary: &'p BTreeSet<String>,
    /// The frames the live link still takes of this call: each plan and cancel of a live
    /// account the call sends takes one ([`Work::take_live_frame`]).
    live_room_left: u64,
    book: Book,
    cursor: u64,
    batch: ManageBatch,
    /// Cash each account's planned adds of this call reserve, notional plus
    /// fee budget: what durable admission deducts before the next buy.
    cash_spent: BTreeMap<String, i64>,
    /// The new-risk notional each live account's adds of this instant took of the day's room
    /// ([`AccountGates::live_caps`], `execution::live_caps`'s measure): the next add is held
    /// to what they left.
    live_spent: BTreeMap<String, i128>,
    /// Lots that held in the current step, recorded or not: a step that
    /// evaluated a lot and left it out ends its hold episode
    /// ([`contained`]).
    held: BTreeSet<String>,
    /// What the call's decisions traced, kept once it succeeds ([`ManageRuntime::traces`]).
    traces: view::Traces,
    /// The call's decision instant; `None` for a call that decides nothing (execution facts).
    at_ns: Option<i64>,
    /// [`ManageRuntime::faults`], kept once the call succeeds.
    faults: BTreeMap<(String, &'static str), FaultTally>,
    /// [`ManageRuntime::funding`]: each account's plan reservation for the call.
    funding: &'p BTreeMap<String, PlanFunding>,
    /// [`ManageRuntime::broker_positions`].
    broker_positions: &'p BTreeMap<String, BrokerPosition>,
    /// [`ManageRuntime::last_prints`].
    last_prints: &'p BTreeMap<String, Price>,
}

impl<'p> Work<'p> {
    /// The plan reservation of `lot`'s account, when the runner stated one: `Some(Some(line))`
    /// for a lot with a plan, `Some(None)` for one without.
    fn reserve_of(&self, lot: &ManagedLot) -> Option<Option<&LotReserve>> {
        self.funding
            .get(lot.account.account_id())
            .map(|funding| funding.lot(&lot.position_id))
    }

    /// A funded lot's planned rung `index` leaves its claim (sent or discarded): its planned
    /// notional goes back to the call's cash (`cash_spent` lowered), so the call's later buys —
    /// the lot's own pyramid adds among them — may use it.
    fn release_claim(&mut self, lot: &ManagedLot, index: usize) {
        let Some(Some(line)) = self.reserve_of(lot) else {
            return;
        };
        let Some(rung) = lot.state.ladder().rung(index) else {
            return;
        };
        // Only what the claim held goes back.
        if !line.funded || !line.holds(rung) {
            return;
        }
        let notional = rung_claim(rung);
        let spent = self
            .cash_spent
            .entry(lot.account.account_id().to_owned())
            .or_insert(0);
        *spent = spent.saturating_sub(notional);
    }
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

    /// 정민님 2026-11-01 (DESK-1101 P0-4b, "아직도 S,A등급만 매수를 하는게 아님"): the stock grades a
    /// machine's buy of `lot` is admitted at, and the package that declares them — its pinned
    /// version's `[entry] stock_grades`; for a version published before the rule (none declared),
    /// the newest loaded version of its strategy that declares them, active or `NO_NEW` (the lots
    /// opened before the 10-28 gate bought every B and C add of P0-4's audit). `None` = a person's
    /// lot, or a strategy none of whose loaded versions declares any: no stock grade gate.
    fn admitted_stock_grades(
        &self,
        lot: &ManagedLot,
    ) -> Result<Option<(&'p [StockGrade], &'p PmPackage)>, ManageError> {
        if lot.state.pin().is_human_manual() {
            return Ok(None);
        }
        let pinned = self.package(lot)?;
        if let Some(grades) = &pinned.stock_grades {
            return Ok(Some((grades.as_slice(), pinned)));
        }
        let packages: &'p BTreeMap<String, PmPackage> = self.packages;
        Ok(packages
            .values()
            .filter(|package| package.strategy_id == pinned.strategy_id)
            .filter_map(|package| {
                package
                    .stock_grades
                    .as_deref()
                    .map(|grades| (grades, package))
            })
            // The newest by its semantic version; one that does not parse is the oldest.
            .max_by_key(|(_, package)| SemVer::parse(&package.version).ok()))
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

    /// Whether `account`'s frames travel the live link ([`ManageRuntime::set_live_room`]).
    fn on_live_link(&self, account: &AccountKey) -> bool {
        self.live_accounts
            .is_some_and(|live| live.contains(account.account_id()))
    }

    /// The frames the live link still takes of this call, for an account whose frames travel
    /// it; `None` for any other account, whose frames this budget does not hold.
    fn live_room(&self, account: &AccountKey) -> Option<u64> {
        self.on_live_link(account).then_some(self.live_room_left)
    }

    /// One frame of `account`'s sent ([`emit_exit`], [`emit_add`]): taken from the live link's
    /// room when its frames travel the live link. Every caller has held the request the room
    /// could not take (gate g4l, [`human_add`]) — a frame past it is the commit's backpressure
    /// refusal to catch.
    fn take_live_frame(&mut self, account: &AccountKey) {
        if self.on_live_link(account) {
            self.live_room_left = self.live_room_left.saturating_sub(1);
        }
    }

    fn link(&mut self, account: &AccountKey, link: TapeLink) {
        self.batch.links.push(link);
        self.batch
            .link_accounts
            .push(account.account_id().to_owned());
    }

    /// Whether a buy of `lot`'s account and instrument may still work — `lot` itself (out of the
    /// book) and every other lot: an order it tracks that has not ended, or an entry or a rung
    /// the reducer calls working (§9-3: a person's take-profit touch order goes beside none).
    fn buy_working(&self, lot: &ManagedLot) -> bool {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot).chain(others).any(|each| {
            each.memory.buys.values().any(OrderTrack::working)
                || each
                    .state
                    .entry()
                    .is_some_and(|entry| entry.status() == RungStatus::Working)
                || each
                    .state
                    .ladder()
                    .rungs()
                    .iter()
                    .any(|rung| rung.status() == RungStatus::Working)
        })
    }

    /// Whether the pair's working sell is a resting take-profit (gate `g17c`, lead int75 A): a
    /// take-profit touch order of `lot`'s account and instrument works ([`take_profit_order`]) —
    /// `lot` itself (out of the book) and every other lot.
    fn take_profit_resting(&self, lot: &ManagedLot) -> bool {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot)
            .chain(others)
            .any(|each| each.memory.exits.values().any(take_profit_order))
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

    /// A person's sell of `lot`'s account and instrument still working — `lot` itself (out of the
    /// book) and every other lot: a priced or timed `REDUCE` / `EXIT`, a protective command's
    /// sell, a take-profit's touch order (§9-3, audit #5 HIGH-2). Toss refuses (409) every buy of
    /// the pair beside it, and the system never cancels a person's sell to make room: a
    /// machine's buy holds `HUMAN_SELL_RESTING`, a person's waits. The first one's intent.
    fn human_sell_resting(&self, lot: &ManagedLot) -> Option<String> {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot)
            .chain(others)
            .flat_map(|each| each.memory.exits.iter())
            .find(|(_, ticket)| ticket.order.working() && persons_sell(ticket.cause))
            .map(|(intent, _)| intent.clone())
    }

    /// A person's buy of `lot`'s account and instrument still live at the broker — `lot` itself
    /// (out of the book) and every other lot: a person's `ADD` (a rung with its own risk,
    /// `LadderRung::human_risk`) or a person's lot's entry (`NEW_ENTRY`), working or with its
    /// cancel not answered yet, a part-filled one's remainder included (lead decision 10, safety
    /// audit #7 F6). Only the system's protective exit cancels it: the system's discretionary
    /// exit holds `HUMAN_BUY_WORKING` beside it. The first one's order (its rung when it has
    /// none yet).
    fn human_buy_working(&self, lot: &ManagedLot) -> Option<String> {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot).chain(others).find_map(|each| {
            let add = each
                .state
                .ladder()
                .rungs()
                .iter()
                .find(|rung| rung.human_risk().is_some() && rung.status().is_open())
                .map(|rung| {
                    rung.order().map_or_else(
                        || rung.id().to_string(),
                        |order| order.order_id().as_str().to_owned(),
                    )
                });
            // A person's lot is its pin's (G3 8th safety recheck LOW 6, one test with
            // `withdraw_system_buys` and the judgment's `human_manual_lot`): every lot a person
            // opens is pinned to `HUMAN_MANUAL` (`composition::human`), a pin that never moves,
            // where the sidecar's `origin` reads `AUTO` for a lot written before it was kept.
            add.or_else(|| {
                each.state
                    .pin()
                    .is_human_manual()
                    .then(|| each.state.entry())
                    .flatten()
                    .filter(|entry| entry.status().is_open())
                    .map(|entry| entry.order_id().as_str().to_owned())
            })
        })
    }

    /// What a person's add of `lot` at `price` meets of the other lots of its account and
    /// instrument (safety audit #6 MED-3, [`pair_buy_refusal_of`]); `lot`'s own stop and breach
    /// are its add's own checks.
    fn pair_buy_refusal(&self, lot: &ManagedLot, price: Price) -> Option<(&'static str, String)> {
        pair_buy_refusal_of(
            self.book.lots.values().filter(|other| {
                other.position_id != lot.position_id
                    && other.account == lot.account
                    && other.instrument() == lot.instrument()
            }),
            price,
        )
    }

    /// Whether a protective decision of `lot`'s account and instrument — `lot` itself (out of
    /// the book) and every other lot — waits now (safety audit #6 LOW-1): a lot's protection due,
    /// or a protective sell held behind a working one within [`PROTECT_WAITING_NS`] of `now`
    /// (`ManageMemory::protect_waiting_ns`, a person's command or a filing's sell presented again
    /// on every call). A take-profit touch order is not sent beside it.
    fn protection_waiting(&self, lot: &ManagedLot, now: i64) -> bool {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot).chain(others).any(|each| {
            each.state.protection_due_ns().is_some()
                || each
                    .memory
                    .protect_waiting_ns
                    .is_some_and(|at| now.saturating_sub(at) < PROTECT_WAITING_NS)
        })
    }

    /// The working sells of `lot`'s account and instrument — `lot` itself (out of the book)
    /// and every other lot — each `<intent> <state>`, with the cancel asked of it
    /// (`cancel <REASON> sent` or `wanted`): an overdue protective sell's detail (gate
    /// `g17d`).
    fn working_sells(&self, lot: &ManagedLot) -> Vec<String> {
        let others = self.book.lots.values().filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
        });
        std::iter::once(lot)
            .chain(others)
            .flat_map(|each| each.memory.exits.iter())
            .filter(|(_, ticket)| ticket.order.working())
            .map(|(intent, ticket)| {
                let state = ticket.order.state.map_or("UNOBSERVED", OrderState::code);
                match ticket.order.cancel_wanted {
                    Some(reason) => format!(
                        "{intent} {state} cancel {} {}",
                        reason.code(),
                        if ticket.order.cancel_sent {
                            "sent"
                        } else {
                            "wanted"
                        }
                    ),
                    None => format!("{intent} {state}"),
                }
            })
            .collect()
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

/// Whether a sell under `cause` is a person's (§9-3): a protective command's, a priced or timed
/// `REDUCE` / `EXIT`, a take-profit's touch order.
const fn persons_sell(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::HumanProtect | Cause::HumanReduce | Cause::HumanTp
    )
}

fn deadline_passed(lot: &ManagedLot, now: i64) -> bool {
    lot.state.protection_due_ns().is_some_and(|due| now > due)
}

/// Whether `lot`'s protection deadline passed more than [`PROTECTION_OVERDUE_GRACE_MS`] before
/// `now` (gate `g17d`'s `protection_overdue`).
fn protection_overdue(lot: &ManagedLot, now: i64) -> bool {
    let grace = i64::from(PROTECTION_OVERDUE_GRACE_MS) * 1_000_000;
    lot.state
        .protection_due_ns()
        .and_then(|due| due.checked_add(grace))
        .is_some_and(|overdue| now > overdue)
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
    Ok((
        LadderFacts {
            daily_higher_low: higher.map(|(_, price)| price),
            daily_atr,
            intraday_low,
            add,
            // A playbook lot raises and adds by the pm machine on the feature layer's columns
            // (trail swing low, switch EMA, add triggers): the reducer's own playbook proposal
            // is the counterfactual arms' alone.
            playbook: None,
        },
        higher_end,
    ))
}

/// The discovery rule a lot's playbook is read under ([`lot_playbook`]): its package's
/// ([`LadderSpec::playbooks`]), else — a person's lot that chose a playbook (§9-3 X3, kept as its
/// support playbook) — that playbook's ([`human_rule`]). The grant is the lot's, never its
/// package's: a person's lot without a playbook stays a ladder lot. `None` = no playbook lot.
fn lot_rule(spec: &LadderSpec, lot: &ManagedLot) -> Option<DiscoveryRule> {
    rule_of(
        spec.playbooks,
        lot.state.pin().management_owner_strategy(),
        lot.memory.support_playbook.as_deref(),
    )
}

/// [`lot_rule`] of a lot pinned to `owner` whose kept support playbook is `support`, under a
/// package whose rule is `package`.
fn rule_of(
    package: Option<DiscoveryRule>,
    owner: &str,
    support: Option<&str>,
) -> Option<DiscoveryRule> {
    package.or_else(|| {
        if owner == super::human::HUMAN_MANUAL {
            human_rule(support?)
        } else {
            None
        }
    })
}

/// The rule whose pairs a person's playbook runs (§9-3 X3): PB-PULL the pullbacks
/// (`D1_SETUPS_PULLBACK_V1`), PB-BRK the base breakouts (`D1_SETUPS_BREAKOUT_V2`); `None` for every
/// other code. The lot's playbook is its kept code ([`playbook_of`]), so the rule only grants it.
fn human_rule(code: &str) -> Option<DiscoveryRule> {
    use stock_strategy::playbook::Playbook;
    [
        (Playbook::Pull, DiscoveryRule::D1SetupsPullbackV1),
        (Playbook::Brk, DiscoveryRule::D1SetupsBreakoutV2),
    ]
    .into_iter()
    .find(|(playbook, _)| playbook.code() == code)
    .map(|(_, rule)| rule)
}

/// The playbook a lot is managed by: its support scenario's (TRADING-PIPELINE §7-3, kept at the
/// entry), else its candidate's pair's in `rule`, PB-MOM for an intraday momentum rule's lot;
/// `None` = no playbook lot.
fn lot_playbook(
    lot: &ManagedLot,
    rule: &DiscoveryRule,
) -> Option<stock_strategy::playbook::Playbook> {
    playbook_of(
        lot.memory.support_playbook.as_deref(),
        rule,
        lot.memory.candidate_id.structural_scope(),
    )
}

/// [`lot_playbook`] of a lot whose support playbook at the entry is `support` (its code) and
/// whose candidate's structural scope is `scope`: the support's first — never the pair's, so a
/// breakout lot moved to a support scenario is managed by its support (W2-8); a code no playbook
/// spells, or a scope no pair of `rule` names, is none (the bar says so, `PLAYBOOK_UNRESOLVED`).
fn playbook_of(
    support: Option<&str>,
    rule: &DiscoveryRule,
    scope: &str,
) -> Option<stock_strategy::playbook::Playbook> {
    use stock_strategy::playbook::Playbook;
    if let Some(code) = support {
        return Playbook::ALL
            .into_iter()
            .find(|playbook| playbook.code() == code);
    }
    match rule.pair_of_scope(scope) {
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
    /// The last zone event recorded without an act, and why (lead 6e D2: before the machine
    /// starts — every leg filled or a band broken — a rejection is recorded only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    noted: Option<String>,
    /// The lot's latest zone revision link (`SCENARIO_REVISION`, `judge::zone`): the
    /// `after` of the next — the entry's scenario link until the first (CODEMAP A5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision_link: Option<String>,
    /// D3: a breakout's holding revision whose new legs are not laid yet (`judge::zone`
    /// `lay_revised`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revise: Option<ZoneRevise>,
}

/// D3 (`STRATEGY.md` §7-3, lead 10-14): a zone breakout's holding revision whose new legs wait
/// to be laid — its `SCENARIO_REVISION` link, the zone revision it is, `E′` (the broken band's
/// high) and `X′`, and what it last waited on (recorded once a reason).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ZoneRevise {
    link: String,
    rev: u32,
    entry: Price,
    x: Price,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting: Option<String>,
}

/// The note of a rejection before the zone machine started ([`ZoneMemory::noted`]).
const ZONE_REJECT_BEFORE_START: &str = "ZONE_REJECT_BEFORE_START";

/// The record of one zone event (TRADING-PIPELINE §12-1 "존이 바뀔 때마다 근거", CODEMAP A5): a
/// PM link under the event's cause (`pm:<lot>:<code>:<decision_at_ns>`), no order and no stop
/// under it — every event the machine judged, a raise or an add following it or not
/// (`judge::zone`).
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

/// Every planned ladder leg of the lot was bought: each `FILLED` — a leg written off
/// (`DISCARDED`: the price traded through it before it rested, the plan resolved another way) or
/// reaped is not (FIX-1025 H4 "마지막 다리 체결 뒤": the raise into the legs' band waits for the
/// fills, else for one ATR). [`ladder_legs_done`] counted a discarded leg as done: 028670 10-26
/// 09:15 the price ran through leg 2 before it rested, the leg was discarded and `b1s_struct`
/// raised the stop 5,450 → 5,860 inside the legs' band at 09:30. A lot with no ladder leg has none
/// filled (2026-10-28, the position-management audit's #3, coordinator B: it read vacuously true,
/// so a single-entry lot — 056190 · 028050 · ANF · KBR · FMX — had its stop raised on the entry
/// day; the raise now waits for the price one ATR over the average, as H4 meant).
fn ladder_legs_filled(state: &PositionState) -> bool {
    legs_filled(
        state
            .ladder()
            .rungs()
            .iter()
            .map(|rung| (rung.kind(), rung.status())),
    )
}

/// [`ladder_legs_filled`] over the lot's rungs `(kind, status)`: one ladder leg or more, each
/// `FILLED`.
fn legs_filled(rungs: impl IntoIterator<Item = (RungKind, RungStatus)>) -> bool {
    let mut legs = rungs
        .into_iter()
        .filter(|(kind, _)| *kind == RungKind::Ladder)
        .peekable();
    legs.peek().is_some() && legs.all(|(_, status)| status == RungStatus::Filled)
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

/// FLOW-1018 §1-6 (정민님 2026-10-18 #6): a held playbook lot's protected zone — the band whose
/// dip and M5 reclaim (the feature layer's `m5_reclaim_protected`) raise the stop to its low less
/// the entry's cushion (the pm table's `b1s_*` rows, [`observe_protected_zone`]). Once that raise
/// went — or the stop in force reached it first — the zone is `used` and the next is looked for
/// over it; a zone whose reclaim cannot confirm any more is `failed` and the next is looked for
/// over the average.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct ProtectedZone {
    lo: Price,
    hi: Price,
    /// When the zone was taken — its dip is looked for from here, UTC ns.
    at_ns: i64,
    /// `BREAKOUT_BAND` (a breakout-kin lot's first) or `SUPPORT_BAND`.
    source: String,
    #[serde(default, skip_serializing_if = "is_false")]
    used: bool,
    /// Retired failed: the M5 reclaim invalidated before it confirmed — the feature's own
    /// `confirm::reclaim` verdict, the pm row `b1f` (bar.rs) — or, after a confirmation the raise
    /// did not yet act on, a trigger bar closed under `lo × (1 − b)` ([`observe_protected_zone`]:
    /// the confirmed zone broke down).
    #[serde(default, skip_serializing_if = "is_false")]
    failed: bool,
}

impl ProtectedZone {
    /// Neither used nor failed: the zone the `b1s_*` rows read.
    fn open(&self) -> bool {
        !self.used && !self.failed
    }
}

/// `close < lo × (1 − b)`: under a band's floor (`confirm::reclaim`'s invalidation line).
fn under_floor(close: Price, lo: Price, buffer_bps: i64) -> bool {
    lo.scale() == close.scale()
        && i128::from(close.raw()) * 10_000 < i128::from(lo.raw()) * i128::from(10_000 - buffer_bps)
}

/// FLOW-1018 §1-7 (정민님 2026-10-18 #7; lead T1.7 decision: one lot, the TP1 guard): a held
/// playbook lot's TP1 and TP2 — drawn once at the first actionable bar after the fill
/// ([`observe_tp_lines`], `stock_strategy::playbook::tp1::locate`) — and its `pm.tp1` machine's
/// state, with TP2's touch order's refusals (as a person's take-profit line keeps them,
/// [`HumanTp`]) and whether the guard covering the whole lot was recorded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TpMemory {
    /// The `pm.tp1` state's spelling (`Set`, `Deferred`, `Guarded`, `Waived`).
    state: String,
    /// TP1; `None` when the lines could not be drawn (Waived).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp1: Option<Price>,
    /// TP2 = locate(TP1): the guarded half's take-profit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp2: Option<Price>,
    /// What TP1 stands on (`tp1::Basis::spelling`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp1_basis: Option<String>,
    /// What TP2 stands on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp2_basis: Option<String>,
    /// TP2's touch order refused this session for what would refuse it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp2_refused_on: Option<NaiveDate>,
    /// TP2's touch order's refusals in a row for what clears by itself.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    tp2_refusals: u32,
    /// TP2's touch order not tried again before this instant (the doubling wait).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp2_retry_at_ns: Option<i64>,
    /// `PM_TP1_GUARD_COVERS_LOT` recorded: the lot is down to the guarded shares.
    #[serde(default, skip_serializing_if = "is_false")]
    covers_lot: bool,
    /// The instant the next add counts its pullback from (`pullback_since_last_add_or_tp1`):
    /// the guard set, then each add taken after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pyramid_since_ns: Option<i64>,
    /// G2 safety audit 2 LOW ⑥: a day lot's TP1 line sale (`PM_TP1_LINE_SELL`) went out — the
    /// machine is `Lined`; a sale that ends with the lot still holding shares sets it back to
    /// `Deferred` so the next print raises the line or sells again (`judge::mark` `tp1_tick`).
    #[serde(default, skip_serializing_if = "is_false")]
    line_sale: bool,
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

/// FLOW-1018 §1-7: at the first actionable bar after the fill of a held playbook lot whose lines
/// are not drawn yet, TP1 = `locate(E)` and TP2 = `locate(TP1)` (`stock_strategy::playbook::tp1`)
/// over the scenario's entry line `E` (the core invalidation's frozen level), the D1 ATR frozen at
/// entry `D`, the `STRUCTURE.CONFLUENCE` resistance bands the bar's view states (`res1`…`res5`)
/// and the D1 swing highs confirmed by the fill (`fractal_pivots`, the ladder's pivot bars) —
/// frozen, recorded (`PM_TP1_SET`, the lines and their bases). Without `E` or `D` the lines
/// cannot be drawn: the machine is waived and that recorded (`PM_TP1_LINE_UNKNOWN`) — the lot
/// stays on structure. A lot whose lines are drawn is left alone.
fn observe_tp_lines(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (view, read): (&TruthView, &mut Vec<EventId>),
    bars: &BarStore,
    (pivot_bars, scale): (usize, u8),
    now: i64,
) -> Result<(), ManageError> {
    use stock_strategy::playbook::tp1::{self, ResistanceBand, Tp1Mark};
    if lot.memory.tp.is_some() {
        return Ok(());
    }
    let Some(first) = lot.memory.first_fill_ns else {
        return Ok(());
    };
    let base = lot.memory.invalid.as_ref().map(|memory| memory.level);
    let d = lot.memory.atr_at_entry;
    let (Some(base), Some(d)) = (
        base.filter(|line| line.scale() == scale),
        d.filter(|atr| atr.scale() == scale),
    ) else {
        let missing = if base.is_none() { "E" } else { "atr_at_entry" };
        waive_tp(
            work,
            lot,
            format!("no {missing} on the lot's scale {scale}"),
            now,
        );
        return Ok(());
    };
    let fact = view
        .facts
        .get(&CapabilityId(STRUCTURE_CONFLUENCE.to_owned()))
        .map(AsRef::as_ref)
        .filter(|fact| {
            actionable(fact.quality) && fact.occurred_at_ns <= now && fact.available_at_ns <= now
        });
    // CODEMAP A5: the fact the lines read joins the bar's read set (the replay fingerprint binds
    // it) and their record.
    let fact_id = fact.map(fact_event_id).transpose().map_err(tape_error)?;
    if let Some(id) = &fact_id
        && !read.contains(id)
    {
        read.push(id.clone());
    }
    let bands: Vec<ResistanceBand> = fact
        .map(|fact| {
            (1_u8..=5)
                .filter_map(|k| {
                    let edge = |field: &str| {
                        fact.values
                            .get(&format!("res{k}_{field}"))
                            .copied()
                            .and_then(|value| value.normalize_to(scale).ok())
                    };
                    let strength_milli = fact
                        .values
                        .get(&format!("res{k}_strength"))
                        .copied()
                        .and_then(|value| value.normalize_to(3).ok())
                        .map(|value| value.raw());
                    Some(ResistanceBand {
                        lo: edge("lo")?,
                        hi: edge("hi")?,
                        strength_milli,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let daily = readable_bars(bars, lot.instrument(), Timeframe::D1, scale, now);
    let series: Vec<Bar> = daily.iter().map(|(bar, _)| *bar).collect();
    let highs: Vec<Price> = fractal_pivots(&series, pivot_bars)
        .into_iter()
        .filter(|pivot| pivot.kind == SwingKind::High && daily[pivot.idx].1 <= first)
        .map(|pivot| pivot.price)
        .filter(|high| high.scale() == scale)
        .collect();
    let market = lot.market();
    let strong = ZONE_TP_MIN_STRENGTH_MILLI;
    let located = tp1::locate(market, base, &bands, &highs, d, strong).and_then(|one| {
        tp1::locate(market, one.line, &bands, &highs, d, strong).map(|two| (one, two))
    });
    let (one, two) = match located {
        Ok(pair) => pair,
        Err(error) => {
            waive_tp(
                work,
                lot,
                format!("the lines could not be located: {error}"),
                now,
            );
            return Ok(());
        }
    };
    lot.memory.tp = Some(TpMemory {
        state: "Set".to_owned(),
        tp1: Some(one.line),
        tp2: Some(two.line),
        tp1_basis: Some(one.basis.spelling().to_owned()),
        tp2_basis: Some(two.basis.spelling().to_owned()),
        tp2_refused_on: None,
        tp2_refusals: 0,
        tp2_retry_at_ns: None,
        covers_lot: false,
        pyramid_since_ns: None,
        line_sale: false,
    });
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Tp1(Tp1Mark::Set),
        code: Tp1Mark::Set.code().to_owned(),
        detail: Some(format!(
            "tp1 {} ({}), tp2 {} ({}), E {}, D {}, bands {}",
            one.line.raw(),
            one.basis.spelling(),
            two.line.raw(),
            two.basis.spelling(),
            base.raw(),
            d.raw(),
            fact_id
                .as_ref()
                .map_or_else(|| "none".to_owned(), ToString::to_string)
        )),
        intent_id: None,
    });
    Ok(())
}

/// FLOW-1018 §1-7: a lot whose TP lines cannot be drawn — no guard, structure only — recorded
/// (`PM_TP1_LINE_UNKNOWN`) with why.
fn waive_tp(work: &mut Work<'_>, lot: &mut ManagedLot, detail: String, now: i64) {
    use stock_strategy::playbook::tp1::Tp1Mark;
    lot.memory.tp = Some(TpMemory {
        state: "Waived".to_owned(),
        tp1: None,
        tp2: None,
        tp1_basis: None,
        tp2_basis: None,
        tp2_refused_on: None,
        tp2_refusals: 0,
        tp2_retry_at_ns: None,
        covers_lot: false,
        // A waived lot adds after a pullback from here (and a true break-even).
        pyramid_since_ns: Some(now),
        line_sale: false,
    });
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Tp1(Tp1Mark::LineUnknown),
        code: Tp1Mark::LineUnknown.code().to_owned(),
        detail: Some(detail),
        intent_id: None,
    });
}

/// FLOW-1018 §1-7: a sale of `cause` sells the TP1 guard's own shares and is bound to the guard
/// (`emit_exit`): the guard's stop sale, TP2's (an older binary's), and — '구현 10-18 — 프로필' — a
/// swing lot's unclear half while the guard is set (the shares it kept for TP2; without a guard
/// the half is ⌊q/2⌋, unbound).
fn guard_bound(cause: Cause, lot: &ManagedLot) -> bool {
    matches!(cause, Cause::Tp1GuardStop | Cause::Tp2TakeProfit)
        || (cause == Cause::BandUnclearHalf && lot.state.tp1_guard().is_some())
}

/// FLOW-1018 §1-7 (lead requirement 3): the lot is down to its guarded shares — another sale
/// took the structural ones — so the guard's line is the stop of all it holds: recorded once
/// (`PM_TP1_GUARD_COVERS_LOT`), for the desk.
fn note_guard_covers(work: &mut Work<'_>, lot: &mut ManagedLot) {
    use stock_strategy::playbook::tp1::Tp1Mark;
    let covers = lot
        .state
        .tp1_guard()
        .is_some_and(|guard| guard.qty().raw() >= lot.state.qty().raw());
    let Some(tp) = lot.memory.tp.as_mut() else {
        return;
    };
    if !covers || tp.covers_lot {
        return;
    }
    tp.covers_lot = true;
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Tp1(Tp1Mark::CoversLot),
        code: Tp1Mark::CoversLot.code().to_owned(),
        detail: lot.state.tp1_guard().map(|guard| {
            format!(
                "{} shares held, all under the guard's line {}",
                lot.state.qty().raw(),
                guard.line().raw()
            )
        }),
        intent_id: None,
    });
}

/// FLOW-1018 §1-5 rule 4 (G2 audit MED 6, lead 10-18): the warn freeze's one exception — the
/// absorption add of `filing` on a lot whose freezing filings are `freezing` (`None` = no filing
/// freezes it) is spared only when every one of them is `filing` itself: a 유증 the lot trimmed
/// on and a later 감자 that freezes it too hold the 유증's add.
fn freeze_exempts(filing: &str, freezing: Option<&[String]>) -> bool {
    freezing.is_none_or(|filings| filings.iter().all(|frozen| frozen == filing))
}

/// FLOW-1018 §1-5 rule 4: a filing's trim as the lot keeps it — its sell's intent (the reducer's
/// exit order of it: what it sold, on today's basis, and whether it is done) and the market-local
/// day it was registered (`YYYYMMDD`: the reclaim answers it only when judged on or after).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct AbsorbTrim {
    intent: String,
    day: i64,
}

/// One pair a held lot's instrument's judged `STRUCTURE.SETUPS` names (FLOW-1018 §1-8): its fact
/// id, its entry `E` and invalidation `X` on the close's scale, and whether it fired.
struct HeldSetup {
    id: String,
    setup: &'static str,
    entry: Price,
    invalidation: Price,
    fired: bool,
}

/// The pairs the view's actionable, judged `STRUCTURE.SETUPS` fact names with all their keys
/// (the feature layer's `setup_pair_live` reading: positive lines, `X` under `E`, `bucket_ready`
/// and `proximity_ok` set — the fact names candidate-shaped pairs only), in the catalog's order
/// (`SETUP_TIMINGS`, the scan's own — no priority: every reader is order-free but the record's
/// text), and its judged session (`setups_as_of`); `None` when the fact is absent, not actionable,
/// not judged or a pair breaks the shape.
fn held_setups(view: &TruthView, scale: u8) -> Option<(i64, Vec<HeldSetup>)> {
    use stock_data::screen::setups::{SETUP_TIMINGS, fact_id};
    let fact = view.facts.get(&CapabilityId(SETUPS.to_owned()))?;
    if !actionable(fact.quality) || fact.flags.get("setups_judged") != Some(&true) {
        return None;
    }
    let as_of = fact.values.get("setups_as_of")?.raw();
    let mut named = Vec::new();
    for (setup, timing) in SETUP_TIMINGS {
        let id = fact_id(setup, timing);
        let line = |field: &str| {
            fact.values
                .get(&format!("{id}__{field}"))
                .and_then(|value| value.normalize_to(scale).ok())
        };
        let flag = |field: &str| fact.flags.get(&format!("{id}__{field}")).copied();
        let (entry, invalidation) = (line("entry"), line("invalidation"));
        let (fired, ready, near) = (flag("fired"), flag("bucket_ready"), flag("proximity_ok"));
        if entry.is_none() && invalidation.is_none() && fired.is_none() {
            continue;
        }
        let (Some(entry), Some(invalidation), Some(fired), Some(true), Some(true)) =
            (entry, invalidation, fired, ready, near)
        else {
            return None;
        };
        if invalidation.raw() <= 0 || invalidation.raw() >= entry.raw() {
            return None;
        }
        named.push(HeldSetup {
            id,
            setup,
            entry,
            invalidation,
            fired,
        });
    }
    Some((as_of, named))
}

/// The support family of a held lot's setup signal (FLOW-1018 §1-8): the C* pullbacks and the D*
/// supports — a reaction there is a protected zone candidate, never a buy.
fn support_family(setup: &str) -> bool {
    setup.starts_with('C') || setup.starts_with('D')
}

/// FLOW-1018 §1-8: on an actionable bar of a held lot, the signals its instrument's judged
/// `STRUCTURE.SETUPS` names — recorded once per judged session (`PM_SETUP_SIGNAL_HELD`, each pair
/// with its lines and whether it fired), for the desk: the entry they would have been stays
/// refused (`INSTRUMENT_HELD`); a breakout one may ask an add (pm `b5_held_brk`, the feature
/// layer's `held_brk_setup_fired`), a support one is a protected zone candidate
/// ([`observe_protected_zone`]), F4 the absorption add's.
fn observe_held_setups(work: &mut Work<'_>, lot: &mut ManagedLot, view: &TruthView) {
    let Some((as_of, named)) = held_setups(view, lot.state.avg_price().scale()) else {
        return;
    };
    if lot.memory.held_setups_noted == Some(as_of) {
        return;
    }
    lot.memory.held_setups_noted = Some(as_of);
    if named.is_empty() {
        return;
    }
    let pairs: Vec<String> = named
        .iter()
        .map(|pair| {
            format!(
                "{} E={} X={}{}",
                pair.id,
                pair.entry.raw(),
                pair.invalidation.raw(),
                if pair.fired { " fired" } else { "" }
            )
        })
        .collect();
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::Lattice,
        code: "PM_SETUP_SIGNAL_HELD".to_owned(),
        detail: Some(format!("setups_as_of {as_of}: {}", pairs.join("; "))),
        intent_id: None,
    });
}

/// FLOW-1018 §1-8: a held lot's support signal as its protected zone candidate — the
/// support-family pair (C* · D*) of the view's judged `STRUCTURE.SETUPS` with the highest `X`
/// over `over` whose floor the close is not under: the zone `[X, E]`. Equal `X`: the higher `E` —
/// that band holds the other — so the catalog's order never picks.
fn held_support_band(
    view: &TruthView,
    over: i64,
    close: Price,
    buffer_bps: i64,
) -> Option<(Price, Price, &'static str)> {
    let (_, named) = held_setups(view, close.scale())?;
    named
        .iter()
        .filter(|pair| support_family(pair.setup))
        .filter(|pair| {
            pair.invalidation.raw() > over && !under_floor(close, pair.invalidation, buffer_bps)
        })
        .max_by_key(|pair| (pair.invalidation.raw(), pair.entry.raw()))
        .map(|pair| (pair.invalidation, pair.entry, "HELD_SUPPORT_SETUP"))
}

/// The capability of the zone machine's band (af's confluence of structure levels).
const STRUCTURE_CONFLUENCE: &str = "STRUCTURE.CONFLUENCE";

/// The view's `STRUCTURE.CONFLUENCE` fact the zone machine may read: actionable, published after
/// the lot's first fill and available by `now`; its event id joins the decision's read set
/// (CODEMAP A5: the replay fingerprint binds the band a zone decision read — the feature layer's
/// `res1_*` columns read the same fact).
fn zone_fact(view: &TruthView, first: i64, now: i64) -> Option<&NormalizedFact> {
    let fact = view
        .facts
        .get(&CapabilityId(STRUCTURE_CONFLUENCE.to_owned()))?;
    (actionable(fact.quality)
        && fact.occurred_at_ns > first
        && fact.occurred_at_ns <= now
        && fact.available_at_ns <= now)
        .then_some(fact)
}

/// The band strength (scale 3) from which a resistance's rejection takes the profit
/// (정민님 §19 ① 2026-10-13 17:0x: "강도 중·대 위 저항 존"): `6 ln 2 ≈ 4.159`, the strength at
/// which af's hold score (`level_engine::hold_score`, `1 − e^(−s/6)`) outweighs a neutral
/// pressure on its own [U].
const ZONE_TP_MIN_STRENGTH_MILLI: i64 = 4_159;

/// The planned ladder legs written off and the resting ones asked to cancel at a zone
/// breakout (`LEGS_WITHDRAWN_ON_ZONE_BREAKOUT`, lead 46: as §7-1b withdraws them before the
/// first add).
fn withdraw_zone_legs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
) -> Result<(), ManageError> {
    withdraw_legs(work, lot, decision, CancelReason::PyramidWithdrawsPlan)
}

/// The planned ladder legs written off (one PM link of `decision`'s cause) and the resting ones
/// asked to cancel for `reason` — [`withdraw_zone_legs`]'s, and a lot the first grade decided
/// day (G2 strategy audit M7, [`CancelReason::DayProfileWithdrawsLegs`]). Buys only: a sale in
/// flight is untouched.
fn withdraw_legs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    reason: CancelReason,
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
        want_cancel(work, lot, intent, reason)?;
    }
    Ok(())
}

/// G3 8th audit A-2 N-3 (lead 10-19): before a partial sale on a venue that refuses the pair's
/// buy beside its sell (`AccountGates::opposite_buy_refused` — Toss cancels the system's buys
/// itself, unnamed), the pair's working system buys — every lot of the account and instrument:
/// ladder legs, the main entry, adds, an entry's remainder; never a person's add nor a person's
/// lot's — are asked to cancel under `reason`; one already asked is not asked again.
fn withdraw_system_buys(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    reason: CancelReason,
) -> Result<(), ManageError> {
    fn system_buys(each: &ManagedLot) -> Vec<String> {
        if each.state.pin().is_human_manual() {
            return Vec::new();
        }
        let mut buys: Vec<String> = each
            .state
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.status().is_open() && rung.human_risk().is_none())
            .filter_map(|rung| {
                rung.order()
                    .map(|order| order.order_id().as_str().to_owned())
            })
            .collect();
        if let Some(entry) = each.state.entry().filter(|entry| entry.status().is_open()) {
            buys.push(entry.order_id().as_str().to_owned());
        }
        buys.retain(|intent| {
            each.memory
                .buys
                .get(intent)
                .is_none_or(|track| track.cancel_wanted.is_none() && !track.cancel_sent)
        });
        buys
    }
    for intent in system_buys(lot) {
        want_cancel(work, lot, &intent, reason)?;
    }
    let others: Vec<String> = work
        .book
        .lots
        .values()
        .filter(|other| {
            other.position_id != lot.position_id
                && other.account == lot.account
                && other.instrument() == lot.instrument()
                && !system_buys(other).is_empty()
        })
        .map(|other| other.position_id.clone())
        .collect();
    for id in others {
        let mut other = work.take(&id)?;
        for intent in system_buys(&other) {
            want_cancel(work, &mut other, &intent, reason)?;
        }
        work.put(other);
    }
    Ok(())
}

/// The completed bars `(bar, end)` of `instrument`'s `tf` lane a decision at `now` may read,
/// on the lane's price `scale`.
pub(in crate::composition) fn readable_bars(
    bars: &BarStore,
    instrument: &str,
    tf: Timeframe,
    scale: u8,
    now: i64,
) -> Vec<(Bar, i64)> {
    bars.completed(instrument, tf)
        .filter(|bar| readable(bar, scale, now))
        .map(|bar| (*bar.bar, bar.provenance.occurred_at_ns))
        .collect()
}

/// The end of the last of `instrument`'s `tf` bars [`readable_bars`] gives, without gathering
/// them — what a cache keyed on the lane's last completed bar reads.
pub(in crate::composition) fn last_readable_end(
    bars: &BarStore,
    instrument: &str,
    tf: Timeframe,
    scale: u8,
    now: i64,
) -> Option<i64> {
    bars.completed(instrument, tf)
        .filter(|bar| readable(bar, scale, now))
        .map(|bar| bar.provenance.occurred_at_ns)
        .last()
}

/// A completed bar a decision at `now` may read on the lane's price `scale`: closed and admitted
/// by then, actionable, on that scale.
fn readable(bar: &CompletedBar<'_>, scale: u8, now: i64) -> bool {
    bar.provenance.occurred_at_ns <= now
        && bar.provenance.available_at_ns <= now
        && actionable(bar.provenance.quality)
        && bar.bar.price_scale() == scale
}

/// The cause a judgement reading the M1 lane records when the lane holds nothing it could read
/// (CODEMAP A11): no socket roll-up for a US name outside SB-47, a gap in the tape.
const UNJUDGED_M1_LANE_EMPTY: &str = "M1_LANE_EMPTY";

/// `judgement` could not be made for want of M1 bars (`empty`) — noted once with the instant —
/// or could (the note cleared) ([`ManageMemory::unjudged`]).
fn note_unjudged(lot: &mut ManagedLot, judgement: &str, empty: bool, now: i64) {
    note_unjudged_cause(lot, judgement, UNJUDGED_M1_LANE_EMPTY, empty, now);
}

/// `judgement` could not be made for `cause` (`unjudged`) — noted once with the instant,
/// `<judgement>:<cause>` — or could (the note cleared) ([`ManageMemory::unjudged`]).
fn note_unjudged_cause(
    lot: &mut ManagedLot,
    judgement: &str,
    cause: &str,
    unjudged: bool,
    now: i64,
) {
    let key = format!("{judgement}:{cause}");
    if unjudged {
        lot.memory.unjudged.entry(key).or_insert(now);
    } else {
        lot.memory.unjudged.remove(&key);
    }
}

/// `max(X, ⌊lo × (1 − b)⌋)`: a band's low as the lot's support line — the zone breakout's `X′`
/// (`judge::zone`) and the support-confirmed raise's floor ([`protected_raise`]). `None` when it
/// overflows or prices off the band's scale.
fn x_over_band(lot: &ManagedLot, lo: Price, buffer_bps: i64) -> Option<Price> {
    x_over_band_of(lot.memory.entry_structure_lo, lo, buffer_bps)
}

/// [`x_over_band`] of the lot's `x`.
fn x_over_band_of(x: Option<Price>, lo: Price, buffer_bps: i64) -> Option<Price> {
    let x_now = x.map_or(i64::MIN, |x| x.raw());
    let x_band =
        i64::try_from(i128::from(lo.raw()) * i128::from(10_000 - buffer_bps) / 10_000).ok()?;
    Price::new(x_now.max(x_band), lo.scale()).ok()
}

/// The cushion a raise keeps under its structure (`invalid_step`'s, every `…_less_cushion`
/// level): the entry's `X − H` — the zone's, else [`entry_x_cushion`] — and since 2026-10-29
/// never less than one D1 ATR at entry ([`raise_cushion`]).
fn entry_cushion(lot: &ManagedLot) -> Option<i64> {
    let cushion = match lot.memory.zone.as_ref() {
        Some(zone) => zone.cushion,
        None => entry_x_cushion(lot)?,
    };
    Some(raise_cushion(
        cushion,
        lot.memory.atr_at_entry,
        lot.state.avg_price().scale(),
    ))
}

/// 2026-10-29 (the lead's 05:2x order, 정민님's PM rule: break-even only on the remainder after the
/// TP1 partial; any other raise only to the structure less one ATR): `cushion` floored at the
/// entry's D1 ATR `atr` (on the lot's grid `scale`; another grid or none floors nothing). PM-2's
/// packages hold `X − H` = 1 ATR already; an older lot's 0.25–0.5 ATR raised EXPO's stop 74.72 →
/// 76.07 (its band 76.945 less 50 bp less 0.49), 0.36 under its average 76.43, on a support
/// confirmation after its one leg filled. It moves no stop down: only how far a raise goes.
fn raise_cushion(cushion: i64, atr: Option<Price>, scale: u8) -> i64 {
    atr.filter(|atr| atr.scale() == scale)
        .map_or(cushion, |atr| cushion.max(atr.raw()))
}

/// `H` as a zone's record and the desk's zone block state it: `X` less the raise cushion the
/// runner's raises keep — the entry's `cushion` floored at its D1 ATR `atr` ([`raise_cushion`],
/// 2026-10-29) — never under the entry's hard stop `initial`, the stop a first fill's re-anchored
/// `X` keeps ([`reanchor_x`]). Raw at `x`'s scale.
pub(crate) fn zone_hard_stop(
    x: Price,
    cushion: i64,
    atr: Option<Price>,
    initial: Option<Price>,
) -> i64 {
    let under = x
        .raw()
        .saturating_sub(raise_cushion(cushion, atr, x.scale()));
    initial
        .filter(|stop| stop.scale() == x.scale())
        .map_or(under, |stop| under.max(stop.raw()))
}

/// OVERHAUL-1103 O-24c (lead safety check 11-04, AGENTS §2 "충동적 물타기 금지"): the lot is leaving,
/// or should be — its protection is due (`protection_due_ns`), a protective re-issue waits out its
/// backoff, an EXIT_BY_AVG is decided, or a full exit it asked (protective or the system's `EXIT`)
/// has not sold every share: working, or refused / cancelled unsold (OMCL · GCT 11-04 06:00: the
/// stop refused `SESSION_CLOSED` at the close and the lot back to `OPEN`; SHOP the X stop-loss).
/// No ladder leg is re-armed beside it (`rearm_allowed`), and no add goes — a leg, the main entry,
/// a pyramid or absorption add — through the one door every add passes (`effect::gate_add`), so a
/// stop and a buy never go out together. A partial sale (`REDUCE`, TP1) is not an exit.
pub(in crate::composition::manage) fn exit_pending(lot: &ManagedLot) -> bool {
    lot.state.protection_due_ns().is_some()
        || lot.memory.backoff.is_some()
        || lot.memory.x_exit.is_some()
        || lot.state.exit_orders().values().any(|order| {
            matches!(order.purpose(), Purpose::ProtectiveExit | Purpose::Exit)
                && order.filled().raw() < order.qty().raw()
        })
}

/// The scenario's cushion `X − H`, at or over zero: its `X` — the one the first fill re-anchored
/// ([`ManageMemory::scenario_x`]), else the entry structure low — less the initial stop; `None`
/// without either.
fn entry_x_cushion(lot: &ManagedLot) -> Option<i64> {
    let x = lot.memory.scenario_x.or(lot.memory.entry_structure_lo)?;
    let h = lot.state.initial_stop()?;
    Some(x.raw().saturating_sub(h.raw()).max(0))
}

/// FLOW-1018 §1-6: the support-confirmed raise of `zone` — [`x_over_band`] of its low less the
/// entry's cushion ([`entry_cushion`]); `None` at or under zero.
fn protected_raise(lot: &ManagedLot, zone: &ProtectedZone, buffer_bps: i64) -> Option<Price> {
    protected_raise_of(
        lot.memory.entry_structure_lo,
        zone.lo,
        buffer_bps,
        entry_cushion(lot)?,
    )
}

/// [`protected_raise`] of the lot's `x` and its raise `cushion`.
fn protected_raise_of(x: Option<Price>, lo: Price, buffer_bps: i64, cushion: i64) -> Option<Price> {
    let floor = x_over_band_of(x, lo, buffer_bps)?;
    let level = floor.raw().checked_sub(cushion)?;
    (level > 0)
        .then(|| Price::new(level, floor.scale()).ok())
        .flatten()
}

/// FLOW-1018 §1-6 (정민님 2026-10-18 #6, [`ProtectedZone`]): on an actionable bar of a held
/// playbook lot, the zone whose dip and M5 reclaim may raise its stop. An open zone is first
/// retired when the stop in force already reached its raise (another raise got there first:
/// `used`) or the trigger bar closed under its floor (`failed` — a confirmed zone broke down; the
/// invalidation before a confirmation is the pm row `b1f`'s, bar.rs); an open zone left stays. Else the lot takes the next: a breakout-kin lot (PB-BRK · PB-BRK-PB · PB-RET ·
/// PB-EVT) first its breakout band — the frozen pivot ± ⌈D1 ATR × `BRK_PB_BAND_ATR_PPM`⌉,
/// PB-BRK-PB's band — and then, as every lot does, the nearest `STRUCTURE.CONFLUENCE` support
/// band published after the fill whose low is over the average (over the last zone's high when
/// that one was used) and whose floor the close is not under. None found: nothing (the rows read
/// no zone).
pub(super) fn observe_protected_zone(
    lot: &mut ManagedLot,
    view: &TruthView,
    playbook: stock_strategy::playbook::Playbook,
    close: Price,
    (daily_atr, buffer_bps): (Option<Price>, i64),
    now: i64,
) {
    use stock_strategy::playbook::Playbook;
    let retire = lot
        .memory
        .protected_zone
        .as_ref()
        .filter(|zone| zone.open())
        .map(|zone| {
            let passed = match (protected_raise(lot, zone, buffer_bps), lot.state.stop()) {
                (Some(level), Some(stop)) => {
                    level.scale() == stop.scale() && stop.raw() >= level.raw()
                }
                _ => false,
            };
            (passed, under_floor(close, zone.lo, buffer_bps))
        });
    if let (Some((passed, broken)), Some(zone)) = (retire, lot.memory.protected_zone.as_mut()) {
        zone.used = passed;
        zone.failed = !passed && broken;
    }
    if lot
        .memory
        .protected_zone
        .as_ref()
        .is_some_and(ProtectedZone::open)
    {
        return;
    }
    let Some(first) = lot.memory.first_fill_ns else {
        return;
    };
    let scale = close.scale();
    let average = lot.state.avg_price();
    if average.scale() != scale {
        return;
    }
    let over = match lot.memory.protected_zone.as_ref() {
        Some(zone) if zone.used => zone.hi.raw().max(average.raw()),
        _ => average.raw(),
    };
    let breakout_kin = matches!(
        playbook,
        Playbook::Brk | Playbook::BrkPb | Playbook::Ret | Playbook::Evt
    );
    let first_breakout = (lot.memory.protected_zone.is_none() && breakout_kin)
        .then(|| breakout_band(lot, daily_atr, scale))
        .flatten()
        .filter(|(lo, _, _)| !under_floor(close, *lo, buffer_bps));
    // FLOW-1018 §1-8: a held support setup's [X, E] when no confluence band is there.
    let found = first_breakout
        .or_else(|| support_band_over(view, (first, now), over, close, buffer_bps))
        .or_else(|| held_support_band(view, over, close, buffer_bps));
    if let Some((lo, hi, source)) = found {
        lot.memory.protected_zone = Some(ProtectedZone {
            lo,
            hi,
            at_ns: now,
            source: source.to_owned(),
            used: false,
            failed: false,
        });
    }
}

/// A breakout-kin lot's first protected zone: the frozen pivot ± ⌈D1 ATR × `BRK_PB_BAND_ATR_PPM`⌉.
fn breakout_band(
    lot: &ManagedLot,
    daily_atr: Option<Price>,
    scale: u8,
) -> Option<(Price, Price, &'static str)> {
    let pivot = lot.memory.breakout?.pivot;
    let atr = daily_atr?;
    if pivot.scale() != scale || atr.scale() != scale {
        return None;
    }
    let band = (i128::from(atr.raw()) * i128::from(stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM)
        + 999_999)
        .div_euclid(1_000_000);
    let band = i64::try_from(band).ok()?;
    let lo = pivot.raw().checked_sub(band)?;
    let hi = pivot.raw().checked_add(band)?;
    (lo > 0).then_some(())?;
    Some((
        Price::new(lo, scale).ok()?,
        Price::new(hi, scale).ok()?,
        "BREAKOUT_BAND",
    ))
}

/// The nearest `STRUCTURE.CONFLUENCE` support band (`sup1`…`sup5`, nearest first) of a fact
/// published after the fill whose low is over `over` and whose floor (`lo × (1 − b)`) the close
/// is not under — the price may already sit in it: its dip and reclaim are
/// `m5_reclaim_protected`'s to see, from when the zone is taken.
fn support_band_over(
    view: &TruthView,
    (first, now): (i64, i64),
    over: i64,
    close: Price,
    buffer_bps: i64,
) -> Option<(Price, Price, &'static str)> {
    let fact = zone_fact(view, first, now)?;
    (1_u8..=5).find_map(|k| {
        let edge = |field: &str| {
            fact.values
                .get(&format!("sup{k}_{field}"))
                .copied()
                .and_then(|value| value.normalize_to(close.scale()).ok())
        };
        let (lo, hi) = (edge("lo")?, edge("hi")?);
        let held = lo.raw() > over && lo.raw() < hi.raw() && !under_floor(close, lo, buffer_bps);
        held.then_some((lo, hi, "SUPPORT_BAND"))
    })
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
/// the fill that closed over the pivot (`[U]`: the trigger's own bar — `playbook_entry`'s
/// print-at-the-pivot rule until 2026-10-28; the lots it opened keep their mark), or
/// [`BreakoutBar::NotHeld`].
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

/// 2026-10-29: the failed breakout's line under the pivot, in the lot's D1 ATR at entry (0.5,
/// rounded up) — [`d1_breakout_failed`].
const FAILED_BREAKOUT_D1_ATR_PPM: i128 = 500_000;

/// 2026-10-29 (the position-management audit's #8, coordinator — COP 10-22: −1.06 % on one M15
/// close, +3.89 % three sessions later; DBX seven minutes after its entry): PB-BRK's failed
/// breakout is a completed D1 close under the pivot less half the lot's D1 ATR at entry (rounded
/// up), the D1 bar ended after the frozen breakout bar's end — the day before it never counts.
/// The M15 close under the pivot's buffer it replaces is gone (stock-features' `breakout_failed`).
/// `false` without a frozen breakout bar (`AfterConfirmed`: a PB-BRK-PB entry, no failed-breakout
/// exit), without a D1 close since it, or without an ATR at entry on the pivot's scale.
fn d1_breakout_failed(
    mark: Option<&BreakoutMark>,
    last_d1: Option<(Price, i64)>,
    atr: Option<Price>,
) -> bool {
    let Some(BreakoutMark {
        pivot,
        bar: Some(BreakoutBar::Found { end_ns, .. }),
    }) = mark
    else {
        return false;
    };
    let (Some((close, end)), Some(atr)) = (last_d1, atr) else {
        return false;
    };
    if end <= *end_ns || close.scale() != pivot.scale() || atr.scale() != pivot.scale() {
        return false;
    }
    let half = (i128::from(atr.raw()) * FAILED_BREAKOUT_D1_ATR_PPM + 999_999).div_euclid(1_000_000);
    i128::from(close.raw()) < i128::from(pivot.raw()) - half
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

/// A `MarketData` event.
fn market_event(ordering: OrderingKey, last: Price, structure_low: Option<Price>) -> PositionEvent {
    PositionEvent::MarketData {
        ordering,
        last,
        structure_low,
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

/// The gates of one decision (module doc, "Gates") but the working sell,
/// which needs the other lots.
struct Judge {
    /// The manage window: the lattice may decide.
    session_ok: bool,
    /// Matching: an order may be sent.
    matching_ok: bool,
    /// The session said `HALTED`.
    halted: bool,
    instrument: InstrumentGates,
    /// KR: the lot's mark is at or under the session's 하한가 (IN-0064).
    lower_limit_locked: bool,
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
            instrument,
            lower_limit_locked,
            capable: account.order_capable,
            phase: session,
            market: lot.market(),
            now_ns,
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

/// Why a live account's frames wait (§9-5, gate g4l): the live link's outbox takes `room` more
/// this tick, `frames` are needed.
fn live_outbox_full(room: u64, frames: u64) -> String {
    format!(
        "LIVE_OUTBOX_FULL: the live execd's outbox takes {room} more frame(s) this tick, \
         {frames} needed"
    )
}

/// Decides every cancel request of a call once, at its end, from each order's
/// final state: an order the venue holds (`SUBMITTED`/`ACK`/`PARTIAL`), with a
/// cancel wanted and no attempt in flight. A cancel decided inside the call
/// could name an order a later fact of the same call finished, and the host
/// refuses a whole tick that cancels an order no venue works.
///
/// A cancel of an account whose frames travel the live link takes one of its room
/// ([`ManageRuntime::set_live_room`], §9-5 g4l). One the room no longer takes waits, still
/// wanted: its lot is held `LIVE_OUTBOX_FULL` once — under `KILL` for a kill's reap, `EXECUTION`
/// otherwise: causes no bar's, mark's or clock's step decides, so no step ends the episode while
/// the cancel waits ([`end_episode`]) — and it goes at the end of the first call with room,
/// which ends that episode.
fn flush_cancels(work: &mut Work<'_>) {
    let mut sent = Vec::new();
    let mut held = Vec::new();
    for lot in work.book.lots.values_mut() {
        let live = work
            .live_accounts
            .is_some_and(|accounts| accounts.contains(lot.account.account_id()));
        let mut sent_any = false;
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
                if live {
                    if work.live_room_left == 0 {
                        held.push((lot.position_id.clone(), intent_id.clone(), reason));
                        continue;
                    }
                    work.live_room_left -= 1;
                }
                track.cancel_sent = true;
                sent_any = true;
                sent.push(ManageOutput::Cancel {
                    position_id: lot.position_id.clone(),
                    intent_id: intent_id.clone(),
                    reason,
                });
            }
        }
        if sent_any
            && lot
                .memory
                .last_hold
                .is_some_and(|mark| mark.reason == HoldReason::LiveOutboxFull)
        {
            lot.memory.last_hold = None;
        }
    }
    work.batch.outputs.extend(sent);
    for (position_id, intent_id, reason) in held {
        let Ok(mut lot) = work.take(&position_id) else {
            continue;
        };
        let cause = match reason {
            CancelReason::KillRestingBuy | CancelReason::KillScopeRestingBuy => Cause::Kill,
            _ => Cause::Execution,
        };
        hold_evidenced(
            work,
            &mut lot,
            cause,
            HoldReason::LiveOutboxFull,
            Some(format!(
                "the {} cancel of {intent_id} waits: {} - it goes on the first tick the live \
                 outbox has room",
                reason.code(),
                live_outbox_full(0, 1)
            )),
            HoldEvidence {
                intent_id: Some(intent_id),
                ..HoldEvidence::default()
            },
        );
        work.put(lot);
    }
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
    } else if !matches!(
        reason,
        CancelReason::HumanCancel | CancelReason::HumanModify
    ) && let Some(mark) = track.human.as_mut()
        && mark.system.is_none()
    {
        // A person's cancel was asked first; the system's reason comes after (audit #5 MED-1):
        // kept on the person's mark, so their correction does not replace the order.
        mark.system = Some(reason);
    }
    Ok(())
}

/// FIX-1021 A3 (정민님 2026-10-21 "E 근처에서 그냥 무효화 조건 있는지만 판단하고 없으면 그냥
/// 냅두고"): a lot whose own entry rests at the venue with nothing bought yet, at a print at or
/// under its hard stop `H`, asks the entry to cancel (`LADDER_ENTRY_INVALIDATED`) and — the
/// Shadow account's lot — closes its candidate: the scenario is dead, and no next planning pass
/// places it again. `true` when it did; a lot holding a share, an entry not working, a print off
/// the stop's grid, or a lot without a stop is left to the machines (`false`). A protective exit
/// is never touched: there is none on a lot that holds nothing.
fn withdraw_invalidated_entry(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    price: Price,
) -> Result<bool, ManageError> {
    if lot.state.qty().raw() != 0 || lot.memory.entry.filled {
        return Ok(false);
    }
    let working = lot
        .state
        .entry()
        .is_some_and(|entry| entry.status() == RungStatus::Working);
    let Some(stop) = lot.state.initial_stop() else {
        return Ok(false);
    };
    if !working || stop.scale() != price.scale() || price.raw() > stop.raw() {
        return Ok(false);
    }
    let intent = lot.memory.entry.intent_id.clone();
    want_cancel(work, lot, &intent, CancelReason::EntryInvalidated)?;
    if moves_candidate(work, lot) {
        work.output(ManageOutput::Candidate(CandidateMove::Invalidated {
            candidate: lot.memory.candidate_id.clone(),
            cause: CancelReason::EntryInvalidated.code(),
        }));
    }
    Ok(true)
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

/// A reduce that rests, which a protective sell asks to cancel first ([`cancel_first`]): working,
/// priced, or timed for an auction (a person's KR `OPG` market sell, audit #5 LOW-4) — never
/// skipped, or the protective sell waits behind it.
fn rests(ticket: &ExitTicket) -> bool {
    ticket.order.working()
        && ticket.registered == Purpose::Reduce
        && (ticket.limit.is_some() || ticket.tif != TimeInForce::Day)
}

/// The system's partial sale sent `MARKET` and still working (G3 8th audit A-2 이월 1, lead
/// 10-19): a reduce filing's third, a band's unclear half, a surge's third ([`system_reduce`]) —
/// never a person's order. A protective sell past its deadline behind it (gate `g17d`) asks it to
/// cancel first too; once its cancel is answered the protective sell goes whole.
fn system_market_reduce(ticket: &ExitTicket) -> bool {
    ticket.order.working()
        && ticket.registered == Purpose::Reduce
        && ticket.limit.is_none()
        && ticket.tif == TimeInForce::Day
        && system_reduce(ticket.cause)
}

/// A take-profit's touch order working (lead int75 A): a person's take-profit line's
/// (`HUMAN_TP`), or a TP2 touch order an earlier binary left working.
fn take_profit_order(ticket: &ExitTicket) -> bool {
    ticket.order.working() && matches!(ticket.cause, Cause::HumanTp | Cause::Tp2TakeProfit)
}

/// The sells [`cancel_first`] asks to cancel under `reason`: a decided exit's (gate `g17c`,
/// [`CancelReason::TpYieldsToExit`]) only the resting take-profits ([`take_profit_order`]) — a
/// person's own priced sell is never withdrawn for the system's discretionary exit; a protective
/// sell's every resting reduce ([`rests`]), and — past the protection deadline (`overdue`, gate
/// `g17d`) — the system's working `MARKET` partial sale too ([`system_market_reduce`]).
fn cancels_first(ticket: &ExitTicket, reason: CancelReason, overdue: bool) -> bool {
    if reason == CancelReason::TpYieldsToExit {
        return take_profit_order(ticket);
    }
    rests(ticket) || (overdue && system_market_reduce(ticket))
}

/// The cancel frames [`cancel_first`] would send now for a protective sell of `lot` (§9-5, gate
/// g4l): one for each sell of the account and instrument it asks to cancel ([`cancels_first`]) —
/// `lot` itself (out of the book) and every other lot — the venue holds with no attempt already
/// sent; one not at the venue yet sends nothing now.
fn cancel_first_frames(
    work: &Work<'_>,
    lot: &ManagedLot,
    reason: CancelReason,
    overdue: bool,
) -> u64 {
    let others = work.book.lots.values().filter(|other| {
        other.position_id != lot.position_id
            && other.account == lot.account
            && other.instrument() == lot.instrument()
    });
    let frames = std::iter::once(lot)
        .chain(others)
        .flat_map(|each| each.memory.exits.values())
        .filter(|ticket| {
            cancels_first(ticket, reason, overdue)
                && !ticket.order.cancel_sent
                && ticket.order.at_venue()
        })
        .count();
    u64::try_from(frames).unwrap_or(u64::MAX)
}

/// A protective sell held for a sell working (gate `g17p`, `g17d`): every resting `LIMIT` reduce
/// of the account and instrument — a person's take-profit touch order and priced sell among them —
/// and, past the protection deadline (`overdue`, `g17d` — G3 8th audit A-2 이월 1), the system's
/// working `MARKET` partial sale is asked to cancel, under the row's `reason`
/// (`PROTECT_CANCEL_FIRST`).
fn cancel_first(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    reason: CancelReason,
    overdue: bool,
) -> Result<(), ManageError> {
    let resting = |each: &ManagedLot| -> Vec<String> {
        each.memory
            .exits
            .iter()
            .filter(|(_, ticket)| cancels_first(ticket, reason, overdue))
            .map(|(id, _)| id.clone())
            .collect()
    };
    for id in resting(lot) {
        want_cancel(work, lot, &id, reason)?;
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
            want_cancel(work, &mut other, &intent, reason)?;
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
    tif: TimeInForce,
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
    let mut stop_from = None;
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
                    tif: TimeInForce::Day,
                };
                if sell.replace(emitted).is_some() {
                    return Err(ManageError::Internal("one decision emitted two sells"));
                }
            }
            PositionIntent::OrderIntent { .. } => {
                return Err(ManageError::Internal("a management decision never buys"));
            }
            PositionIntent::StopMoved { from, to } => {
                stop_from = *from;
                stop_to = Some(*to);
            }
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
            Some(to) => {
                note_raise(work, lot, decision, stop_from, to, &raise_notes);
                emit_raise(work, lot, decision, to, raise_notes)
            }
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
        // A secondary account's lot leaves the candidate to the primary's.
        || !moves_candidate(work, lot)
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
        // G3 8th audit A-1 F-A: a frozen lot's protective sell, the broker holding none of it.
        let provisional = lot
            .state
            .rebases()
            .iter()
            .any(|r| r.status == stock_position::RebaseStatus::Provisional);
        let (reason, detail) = if lot.memory.contradicted {
            (
                HoldReason::LotContradiction,
                "the broker holds none of the shares the frozen books state".to_owned(),
            )
        } else if provisional {
            (
                HoldReason::CorporateActionPending,
                "the broker has not delivered the shares the capital action expects".to_owned(),
            )
        } else {
            (
                HoldReason::BrokerHoldingShort,
                format!(
                    "the broker holds none of the lot's {ledger} ledger shares beyond the pair's other lots"
                ),
            )
        };
        hold_with(work, lot, decision.cause, reason, Some(detail));
        return Ok(());
    }
    let qty = Qty::new(sell.qty.raw().min(ledger).min(ceiling), sell.qty.scale())?;
    if qty.raw() <= 0 {
        return Err(ManageError::Internal(
            "a sell was planned beyond the durable ledger",
        ));
    }
    let sell = &Sell { qty, ..*sell };
    // FLOW-1018 §1-7: the guarded shares' own sale is bound to the guard once it is registered,
    // so it goes only when it can be — the guard there, no other sale bound to it, no more
    // shares than it holds — decided before anything is registered: a sale that could not be
    // bound is held, never left registered and unsent.
    if guard_bound(decision.cause, lot) {
        let unbindable = match lot.state.tp1_guard() {
            None => Some("the lot has no TP1 guard"),
            Some(guard) if guard.order().is_some() => {
                Some("another sale of the guarded shares works")
            }
            Some(guard) if sell.qty.raw() > guard.qty().raw() => {
                Some("the sale asks more shares than the TP1 guard holds")
            }
            Some(_) => None,
        };
        if let Some(why) = unbindable {
            hold_with(
                work,
                lot,
                decision.cause,
                HoldReason::ExitWorking,
                Some(why.into()),
            );
            return Ok(());
        }
    }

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
        tif: sell.tif,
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
    // FLOW-1018 §1-7: the guarded shares' own sale — their stop sale, TP2, a swing lot's unclear
    // half while the guard is set — is bound to the guard, so its fills, and only its, leave it.
    if guard_bound(decision.cause, lot) {
        let ordering = work.key(
            PriorityClass::Execution,
            decision.source_seq,
            format!("tp1_guard:{intent_id}"),
        )?;
        reduce(
            lot,
            &PositionEvent::Tp1GuardOrder {
                ordering,
                order_id: OrderId::new(intent_id.clone())?,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
    }
    lot.memory.exits.insert(
        intent_id.clone(),
        ExitTicket {
            cause: decision.cause,
            purpose: sell.purpose,
            registered: sell.registered,
            qty: sell.qty,
            limit: sell.limit,
            tif: sell.tif,
            issued: decision.context,
            order: OrderTrack::issued(),
            frozen: lot.memory.contradicted,
        },
    );
    work.book.intents.insert(intent_id, lot.position_id.clone());
    work.link(&lot.account, pm);
    work.link(&lot.account, order);
    // §9-5: the sell's frame, from the live link's room (gate g4l held it when none was left).
    work.take_live_frame(&lot.account);
    work.output(ManageOutput::Plan {
        position_id: lot.position_id.clone(),
        cause: decision.cause,
        plan: Box::new(plan),
    });
    // G3 8th safety recheck MED 3: a frozen lot's sale capped at its ledger alone says why.
    if lot.memory.contradicted
        && let Some(why) = decision.account.frozen_ledger_only.get(lot.lot_id.as_str())
    {
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: decision.cause,
            code: FROZEN_SELL_LEDGER_ONLY.to_owned(),
            detail: Some(format!(
                "{} shares at the ledger's {ledger}: {why}",
                sell.qty.raw()
            )),
            intent_id: Some(decision.id(lot)),
        });
    }
    Ok(())
}

/// The record of a frozen lot's sale capped at its ledger alone (G3 8th safety recheck MED 3).
pub const FROZEN_SELL_LEDGER_ONLY: &str = "GATE_FROZEN_SELL_LEDGER_ONLY";

/// The refusal a running re-issue backoff still holds a protective sell back
/// for (module doc, "Re-issue backoff"). A backoff whose refusal may no longer
/// hold — another trading day, truth restored, a halt lifted — is dropped;
/// restored truth does not end a `STALE_POSITION_REVISION` backoff, which a
/// reconcile does not answer.
///
/// A parked refusal ([`Backoff::parked_qty`]) holds whatever the clock, the date or the context:
/// it ends when a person acts on the lot (`human`, their protective command) or its shares
/// change.
fn backoff_holds(
    lot: &mut ManagedLot,
    context: &IssueContext,
    now: i64,
    human: bool,
) -> Option<String> {
    let backoff = lot.memory.backoff.as_ref()?;
    if let Some(qty) = backoff.parked_qty {
        if human || lot.state.qty() != qty {
            lot.memory.backoff = None;
            return None;
        }
        return Some(backoff.refusal.clone());
    }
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
/// row under the same context, never above `REISSUE_BACKOFF_CAP_MS`. A person's
/// sell never backs the lot's protection off (lead 6e 10-15, S1): their command
/// waits on its own ([`human_back_off`]).
fn back_off(work: &mut Work<'_>, lot: &mut ManagedLot, intent_id: &str, refusal: &str, at_ns: i64) {
    let Some(ticket) = lot.memory.exits.get(intent_id) else {
        return;
    };
    // FLOW-1018 §1-7 (G2 audit LOW-3): the TP1 guard's partial sale is no lot-wide protective
    // sell — its refusal holds back neither the lot's own stop (x3) nor its next print.
    if ticket.purpose != Purpose::ProtectiveExit
        || matches!(
            ticket.cause,
            Cause::HumanProtect | Cause::HumanReduce | Cause::Tp1GuardStop | Cause::HumanStopLine
        )
    {
        return;
    }
    let context = ticket.issued;
    let cause = ticket.cause;
    // The lot's own revision moved under a whole protective sell (module doc,
    // "Re-issue backoff"): the engine clock issues it again on the revision
    // the fill brought — at once the first time, after the wait when it
    // repeats.
    let code = refusal_code(refusal);
    if NON_RETRYABLE.contains(&code.as_str()) {
        // Audit #3 LOW-1: the same exit would be refused the same way — parked, escalated once,
        // never planned again on a clock (`backoff_holds`).
        lot.memory.backoff = Some(Backoff {
            refusal: refusal.to_owned(),
            refusals: 1,
            until_ns: i64::MAX,
            context,
            surfaced: true,
            parked_qty: Some(lot.state.qty()),
        });
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::FailedToExecuteProtection,
            Some(format!(
                "{code}: the venue refuses this exit as one order (protective sell {intent_id}) - \
                 it is not planned again until a person acts on the lot or its shares change{}",
                refused_words(refusal)
            )),
        );
        return;
    }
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
        parked_qty: None,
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
                     {until_ns} or later{}",
                refused_words(refusal)
            )),
        );
        if let Some(backoff) = lot.memory.backoff.as_mut() {
            backoff.surfaced = true;
        }
    }
}

/// The person's protective command `command` waits on its own after the sell answering it,
/// `intent_id`, was refused at `at_ns` (module doc, "Re-issue backoff"; lead 6e 10-15, S1 · L1 ·
/// L2): [`REISSUE_BACKOFF_BASE_MS`] doubled per refusal of its sells in a row, never above
/// [`REISSUE_BACKOFF_CAP_MS`] — a lot-revision refusal the first time not at all, one the same
/// exit would meet again ([`NON_RETRYABLE`]) for the rest of its life — each repeat escalated
/// once (`REISSUE_BACKOFF`), a park once (`FAILED_TO_EXECUTE_PROTECTION`); a refusal by a gate
/// that never holds a protective sell is said once a refusal, as for the system's. The lot's
/// protection is not backed off for it ([`back_off`]).
fn human_back_off(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    command: &str,
    intent_id: &str,
    refusal: &str,
    at_ns: i64,
) {
    let cause = lot
        .memory
        .exits
        .get(intent_id)
        .map_or(Cause::HumanProtect, |ticket| ticket.cause);
    let code = refusal_code(refusal);
    let parked = NON_RETRYABLE.contains(&code.as_str());
    let refusals = lot
        .memory
        .protect_refused
        .get(command)
        .map_or(1, |previous| previous.refusals.saturating_add(1));
    let retry_at_ns = if parked {
        i64::MAX
    } else if is_stale(refusal) && refusals == 1 {
        at_ns
    } else {
        at_ns.saturating_add(backoff_wait_ns(refusals))
    };
    // A lot's protective commands come one at a time (a second is refused while the first is
    // unresolved, `service::durable::control`): an older command's record is done.
    lot.memory
        .protect_refused
        .retain(|other, _| other == command);
    lot.memory.protect_refused.insert(
        command.to_owned(),
        ProtectRefused {
            intent_id: intent_id.to_owned(),
            refusal: refusal.to_owned(),
            refusals,
            retry_at_ns,
        },
    );
    if parked {
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::FailedToExecuteProtection,
            Some(format!(
                "{code}: the venue refuses this exit as one order (sell {intent_id}) - command \
                 {command} is not acted on again; a person acts with a new one once it resolved"
            )),
        );
    } else if refusals > 1 {
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::ReissueBackoff,
            Some(format!(
                "{code} {refusals} times in a row (last {intent_id}): command {command} acted \
                 on again at {retry_at_ns} or later"
            )),
        );
    }
    if refusal_axis(refusal) == RefusalAxis::Breach {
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
}

/// The refusal the person's protective command `command` still waits out on `lot` at `now`
/// ([`human_back_off`]): its sell's, while its wait runs.
fn human_backed_off(lot: &ManagedLot, command: &str, now: i64) -> Option<String> {
    lot.memory
        .protect_refused
        .get(command)
        .filter(|refused| now < refused.retry_at_ns)
        .map(|refused| refused.refusal.clone())
}

/// The system's discretionary exit `intent_id` (a full `EXIT` of a non-protective cause), or its
/// partial sale ([`system_reduce`]: a reduce filing's third, a band's unclear half, a day surge's
/// third — G3 8th audit A-2 N-1, lead 10-19), was refused at `at_ns` (module doc, "Re-issue
/// backoff"; lead 6e 10-15): its cause waits on its own — [`REISSUE_BACKOFF_BASE_MS`] doubled per refusal of its sells in a row that day, never
/// above [`REISSUE_BACKOFF_CAP_MS`]; one the same exit would meet again ([`NON_RETRYABLE`])
/// until the lot's shares change. The episode is escalated once (`REISSUE_BACKOFF`): at once
/// when a `BUY` a person placed holds it (`OPPOSITE_BUY_KEPT` — a person cancels it, or the
/// system's protective exit does at the stop) or it parks, any other refusal when it repeats.
fn exit_back_off(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    intent_id: &str,
    refusal: &str,
    at_ns: i64,
) {
    let Some(ticket) = lot.memory.exits.get(intent_id) else {
        return;
    };
    if ticket.purpose != Purpose::Exit
        && !(ticket.purpose == Purpose::Reduce && system_reduce(ticket.cause))
    {
        return;
    }
    let cause = ticket.cause;
    let date = ticket.issued.date;
    // FIX-1028: a loss-cutting exit refused on the market's data waits on it at most the bound.
    if EXIT_QUOTE_FALLBACK_CAUSES.contains(&cause) {
        if is_freshness_refusal(refusal) {
            arm_quote_wait(lot, cause, date, at_ns, WaitBlock::Refused);
        } else {
            clear_quote_block(lot, cause);
        }
    }
    let code = refusal_code(refusal);
    let parked = NON_RETRYABLE.contains(&code.as_str());
    let kept = refusal_detail(refusal).is_some();
    let previous = lot
        .memory
        .exit_refused
        .get(cause.code())
        .filter(|previous| previous.date == date);
    let refusals = previous.map_or(1, |previous| previous.refusals.saturating_add(1));
    let escalated = previous.is_some_and(|previous| previous.escalated);
    let retry_at_ns = if parked {
        i64::MAX
    } else {
        at_ns.saturating_add(backoff_wait_ns(refusals))
    };
    let escalate = !escalated && (kept || parked || refusals > 1);
    lot.memory.exit_refused.insert(
        cause.code().to_owned(),
        ExitRefused {
            intent_id: intent_id.to_owned(),
            refusal: refusal.to_owned(),
            refusals,
            date,
            retry_at_ns,
            escalated: escalated || escalate,
            quote_refused_at_ns: is_quote_refusal(refusal).then_some(at_ns),
        },
    );
    if escalate {
        let next = if parked {
            "the venue refuses this exit as one order; it is not decided again until the lot's \
             shares change"
                .to_owned()
        } else if kept {
            format!(
                "a BUY a person placed works on the pair, which only the system's protective exit \
                 cancels; decided again at {retry_at_ns} or later"
            )
        } else {
            format!("decided again at {retry_at_ns} or later")
        };
        lot.memory.last_hold = None;
        hold_with(
            work,
            lot,
            cause,
            HoldReason::ReissueBackoff,
            Some(format!(
                "{code} {refusals} times in a row (last {intent_id}): the {} exit - {next}{}",
                cause.code(),
                refused_words(refusal)
            )),
        );
    }
}

/// What a system partial sale the venue cancelled with nothing sold waits out (G3 8th safety
/// recheck LOW-MED 5, [`exit_back_off`]): no venue code — the cancel itself, in words.
const UNSOLD_CANCEL: &str = "the venue ended the sale with nothing sold";

/// The system's own partial sales — the reduce class's (G3 8th audit A-2 N-1): a reduce filing's
/// third (x1r), a strong band's unclear half (x12), a day surge's third (x13). A person's reduce,
/// their take-profit's touch order and TP2's are not the system's: each waits on its own rule.
pub(super) const fn system_reduce(cause: Cause) -> bool {
    matches!(
        cause,
        Cause::AdverseReduce | Cause::BandUnclearHalf | Cause::DaySurgePart | Cause::Tp1Part
    )
}

/// The refusal a sell of the system's discretionary `cause` still waits out on `lot` at `now`
/// ([`exit_back_off`]). FIX-1025 D2 (TNL 10-23): a refusal of preflight's quote check waits for a
/// fresh book, not for the timer — the instrument's `book` newer than the refusal ends the wait,
/// and the sell is judged again (the gate's quote row still reads that book). No book, or none
/// newer, keeps the timer's wait as before.
fn exit_backed_off(
    lot: &ManagedLot,
    cause: Cause,
    book: Option<PreflightQuote>,
    now: i64,
) -> Option<String> {
    lot.memory
        .exit_refused
        .get(cause.code())
        .filter(|refused| now < refused.retry_at_ns)
        .filter(|refused| {
            !refused
                .quote_refused_at_ns
                .zip(book)
                .is_some_and(|(refused_at, book)| book.as_of_ns() > refused_at)
        })
        .map(|refused| refused.refusal.clone())
}

/// Whether a recorded refusal is one of preflight's quote check (check 13): the book was stale,
/// unhealthy or absent at preflight's own instant (FIX-1025 D2, [`exit_backed_off`]).
fn is_quote_refusal(refusal: &str) -> bool {
    let code = refusal_code(refusal);
    [
        DenyReason::QuoteStale,
        DenyReason::QuoteQualityNotHealthy,
        DenyReason::QuoteRequired,
    ]
    .iter()
    .any(|reason| reason.code() == code)
}

/// Whether a recorded refusal is one of the market's data that a protective sell is not refused
/// for: preflight's quote check (check 13: `QUOTE_STALE`, `QUOTE_QUALITY_NOT_HEALTHY`,
/// `QUOTE_REQUIRED`) or its market check (check 8: `MARKET_QUALITY_NOT_HEALTHY`, `MARKET_STALE`)
/// — FIX-1028, [`EXIT_QUOTE_WAIT_NS`]. Wider than [`is_quote_refusal`], whose wait a fresh book
/// ends: no book ends a market lane's.
fn is_freshness_refusal(refusal: &str) -> bool {
    let code = refusal_code(refusal);
    let market = [DenyReason::MarketQualityNotHealthy, DenyReason::MarketStale];
    is_quote_refusal(refusal) || market.iter().any(|reason| reason.code() == code)
}

/// FIX-1028: `lot`'s loss-cutting exit of `cause` ([`EXIT_QUOTE_FALLBACK_CAUSES`]) was held or
/// refused on the market's data (`block`) at `at_ns` of the trading day `date` — its wait starts
/// unless one runs that day.
pub(in crate::composition::manage) fn arm_quote_wait(
    lot: &mut ManagedLot,
    cause: Cause,
    date: NaiveDate,
    at_ns: i64,
    block: WaitBlock,
) {
    match lot.memory.quote_waits.get_mut(cause.code()) {
        Some(wait) if wait.date == date => wait.blocked = Some(block),
        _ => {
            lot.memory.quote_waits.insert(
                cause.code().to_owned(),
                QuoteWait {
                    date,
                    since_ns: at_ns,
                    blocked: Some(block),
                    noted: false,
                },
            );
        }
    }
}

/// FIX-1028: a sell of `lot`'s loss-cutting exit of `cause` passed the gate, or was refused for
/// anything but the market's data — the data no longer holds it (a refusal on it blocks it again,
/// [`exit_back_off`]); the day's wait is kept.
pub(in crate::composition::manage) fn clear_quote_block(lot: &mut ManagedLot, cause: Cause) {
    if let Some(wait) = lot.memory.quote_waits.get_mut(cause.code()) {
        wait.blocked = None;
    }
}

/// FIX-1028: `lot`'s decision of the loss-cutting exit of `cause` no longer stands (a newer bar did
/// not sell the anticipatory stop) — its wait goes.
pub(in crate::composition::manage) fn drop_quote_wait(lot: &mut ManagedLot, cause: Cause) {
    lot.memory.quote_waits.remove(cause.code());
}

/// FIX-1028: since when `lot`'s loss-cutting exit of `cause` has waited on the market's data on
/// the trading day `date`, once that wait reached [`EXIT_QUOTE_WAIT_NS`] at `now` and the data
/// still holds it ([`WaitBlock`], read against the instrument's `gates`) — its sell goes as the
/// protective one; `None` = it goes on as before (no wait that day, the bound not reached, or the
/// data no longer holding it: a usable quote sends the discretionary sell).
pub(in crate::composition::manage) fn quote_fallback_since(
    lot: &ManagedLot,
    cause: Cause,
    gates: &InstrumentGates,
    date: NaiveDate,
    now: i64,
) -> Option<i64> {
    let wait = lot
        .memory
        .quote_waits
        .get(cause.code())
        .filter(|wait| wait.date == date)?;
    let held = match wait.blocked? {
        WaitBlock::Quote => gates.quote != QuoteState::Usable,
        WaitBlock::Market => gates
            .market_event_ns
            .is_none_or(|event| now.saturating_sub(event) >= ESCALATE_TIER_NS),
        WaitBlock::Refused => true,
    };
    (held && now.saturating_sub(wait.since_ns) >= EXIT_QUOTE_WAIT_NS).then_some(wait.since_ns)
}

/// FIX-1028: whether `lot` still wants out under `cause` with no print or bar to ask it again:
/// the `X` stop-loss decided (`x_exit`), a starter's invalidation wanted (`exit_wanted`), an
/// anticipatory stop whose wait stands (a newer bar that does not sell it withdraws the wait,
/// [`drop_quote_wait`]).
fn wants_out(lot: &ManagedLot, cause: Cause) -> bool {
    match cause {
        Cause::ExitByAvgStopLoss => lot.memory.x_exit == Some(cause),
        Cause::ThesisInvalidated => lot
            .memory
            .ladder
            .as_ref()
            .is_some_and(|ladder| ladder.exit_wanted),
        Cause::AnticipatoryStop => true,
        _ => false,
    }
}

/// FIX-1028: the loss-cutting exit the engine clock sells for `lot` at `now`, if any — one it
/// still wants ([`wants_out`]), the lot holding shares and not leaving yet, its wait on the
/// market's data past the bound ([`quote_fallback_since`] under its instrument's `gates`): a
/// quiet name prints nothing to try it on.
pub(in crate::composition::manage) fn quote_fallback_due(
    lot: &ManagedLot,
    gates: &InstrumentGates,
    now: i64,
) -> Option<Cause> {
    if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) || lot.state.qty().raw() <= 0
    {
        return None;
    }
    let date = local_datetime(now, market_tz(lot.market())).date_naive();
    EXIT_QUOTE_FALLBACK_CAUSES.into_iter().find(|&cause| {
        wants_out(lot, cause) && quote_fallback_since(lot, cause, gates, date, now).is_some()
    })
}

/// Whether a recorded refusal is preflight's `STALE_POSITION_REVISION`.
fn is_stale(refusal: &str) -> bool {
    refusal_code(refusal) == DenyReason::StalePositionRevision.code()
}

/// The refusals the same exit would meet again whatever the wait (audit #3 LOW-1): Toss's
/// per-order maximum (`MAX_ORDER_AMOUNT_EXCEEDED`, ₩30억 — one broker order per intent, so a
/// person decides how to split the exit). Parked, never backed off ([`back_off`]).
const NON_RETRYABLE: [&str; 1] = [crate::execution::toss_venue::MAX_ORDER_AMOUNT_EXCEEDED];

/// The preflight denials of an order's own shape — its quantity, its limit, its tick, the day's
/// band, an overflow: the same order meets them again whatever the wait ([`refusal_repeats`]).
const REPEATING_DENIALS: [DenyReason; 9] = [
    DenyReason::MalformedIntent,
    DenyReason::QtyNotPositive,
    DenyReason::QtyNotLotAligned,
    DenyReason::LimitPriceMissing,
    DenyReason::LimitPriceUnexpected,
    DenyReason::LimitPriceInvalid,
    DenyReason::PriceNotTickAligned,
    DenyReason::PriceOutsideDailyLimit,
    DenyReason::NumericOverflow,
];

/// Whether the same order would meet `refusal` again whatever the wait (lead 6e 10-15, on audit
/// #5 HIGH-2): the venue's `PERMANENT_REJECT` — its own codes and the ones an adapter mints under
/// it ([`MINTED_VENUE_CODES`]) — or a preflight denial of the order's own shape
/// ([`REPEATING_DENIALS`]). A throttle, a transport failure, the session, the truth, the quote,
/// a halt, the live link's room clear by themselves.
fn refusal_repeats(refusal: &str) -> bool {
    let code = refusal_code(refusal);
    code.starts_with(stock_execution::BrokerErrorClass::PermanentReject.code())
        || MINTED_VENUE_CODES.contains(&code.as_str())
        || REPEATING_DENIALS.iter().any(|deny| deny.code() == code)
}

/// The registered codes a venue adapter mints under `PERMANENT_REJECT`: a refusal under one reads
/// as it ([`refusal_code`]); any other venue code — a KIS message code, a Toss error code,
/// `HTTP<status>` — reads under its class, so a reader's head word is always a registered one.
const MINTED_VENUE_CODES: [&str; 1] = [crate::execution::toss_venue::MAX_ORDER_AMOUNT_EXCEEDED];

/// The code of a refusal as execd recorded it — the same whichever record carries it:
/// - preflight's and the venue's denials are the deny as JSON (`{"reason": "<CODE>", "detail": …}`,
///   `service/durable/chain.rs`): its `reason`;
/// - a broker's rejection is its refusal as JSON (`{"venue", "class", "refusal", "code", "msg"}`,
///   `broker_rejection`): a refusal of its own (Toss's 409 `OPPOSITE_ORDER_PENDING`, `NOT_SENT`,
///   a would-submit refusal, a fill poll's `ROW_REJECTED`, …) is that; a `PERMANENT_REJECT` is
///   its specific `code` (audit #3 LOW-1): a code an adapter mints as it is
///   ([`MINTED_VENUE_CODES`], `MAX_ORDER_AMOUNT_EXCEEDED`), a venue's own under its class —
///   `PERMANENT_REJECT: APBK0919`, `PERMANENT_REJECT: HTTP422` (84 10-15: the desk reads the head
///   before `: ` as a registered word, the rest as its detail) — and the class alone when it
///   carries none;
/// - a send attempt's `RECORDED` rejection (a restart reading the attempt row) is read as the
///   refusal its message names (`[<refusal>] …`) was;
/// - anything else is the bare code.
///
/// The desk's receipt reads an order's refusal by it too (`surface_http`, 84).
/// OVERHAUL-1103 O-24b (lead decision 11-04): the refusals of a moment — the account, the broker
/// or the market not stated or not ready when the leg went, cash short of it, a superseded revision,
/// a closed session — after which a refused leg is laid again the next session (re-armed as a
/// `DAY` expiry is, with the same scenario, stop and latch conditions). Registry codes (owner
/// `exec`; `SESSION_CLOSED` the preflight's, `PREFLIGHT_UNOBSERVED` O-30's). Every other refusal
/// — the price band, a quantity of none, a halted or ineligible instrument, the kill, an order
/// the venue cannot take — would refuse the same order again: the leg stays ended, its refusal
/// shown.
pub const LEG_REFUSALS_OF_THE_MOMENT: [&str; 21] = [
    "ACCOUNT_TRUTH_NOT_HEALTHY",
    "BROKER_READ_STALE",
    "POSITION_TRUTH_MISSING",
    "RECONCILE_PENDING",
    "TRUTH_STALE",
    "ORDER_CAPABILITY_DOWN",
    "INSTRUMENT_STATUS_UNKNOWN",
    "CLOCK_ORDER_VIOLATION",
    "MARKET_QUALITY_NOT_HEALTHY",
    "MARKET_STALE",
    "QUOTE_REQUIRED",
    "QUOTE_STALE",
    "QUOTE_QUALITY_NOT_HEALTHY",
    "INSUFFICIENT_BUYING_POWER",
    "CASH_SHORT",
    "STALE_POSITION_REVISION",
    "SESSION_CLOSED",
    "PREFLIGHT_UNOBSERVED",
    "NEW_RISK_NOT_READY",
    "VENUE_UNIVERSE_NOT_READY",
    "VENUE_DAILY_NEW_RISK_CAP",
];

/// O-24b: whether a leg order's kept refusal (`refusal_code`'s reading, a `CODE: detail` text read
/// by its head) is one of the moment ([`LEG_REFUSALS_OF_THE_MOMENT`]).
pub fn leg_refusal_retries(refusal: &str) -> bool {
    let head = refusal
        .split_once(':')
        .map_or(refusal, |(head, _)| head)
        .trim();
    LEG_REFUSALS_OF_THE_MOMENT.contains(&head)
}

pub(crate) fn refusal_code(refusal: &str) -> String {
    let Ok(record) = serde_json::from_str::<serde_json::Value>(refusal) else {
        return refusal.to_owned();
    };
    let field = |key: &str| {
        record
            .get(key)
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty() && *text != "-")
    };
    if let Some(reason) = field("reason") {
        return reason.to_owned();
    }
    let class = match field("refusal") {
        Some("RECORDED") => field("msg")
            .and_then(|msg| msg.strip_prefix('['))
            .and_then(|msg| msg.split_once(']'))
            .map(|(class, _)| class)
            .filter(|class| !class.is_empty()),
        other => other,
    };
    match (class, field("code")) {
        (Some("PERMANENT_REJECT") | None, Some(code)) if MINTED_VENUE_CODES.contains(&code) => {
            code.to_owned()
        }
        (Some("PERMANENT_REJECT") | None, Some(code)) => format!(
            "{}: {code}",
            class
                .or_else(|| field("refusal"))
                .unwrap_or("PERMANENT_REJECT")
        ),
        (Some(class), _) => class.to_owned(),
        (None, None) => field("refusal").map_or_else(|| refusal.to_owned(), str::to_owned),
    }
}

/// What a person's protective handoff (`REDUCE` · `EXIT`) waits on once the sell its command
/// issued, `intent_id`, was refused `refusal` (lead 6e 10-15; `human_handoff_waits`, the desk's
/// receipt, 84): `code` — the refusal's head as the runner reads it ([`refusal_code`] before its
/// first `": "`: `OPPOSITE_ORDER_PENDING`, `PERMANENT_REJECT`, `NOT_SENT`, a preflight denial's
/// reason); `cause` — `"<detail>: <intent id>"`, the detail the venue's own code under that head
/// the desk words ([`REFUSAL_DETAIL_CODES`]: `OPPOSITE_BUY_KEPT`), else the venue code the head
/// carries (`PERMANENT_REJECT: APBK0919` → `APBK0919`), else the head itself. A detail holds no
/// `": "` and an intent id holds none: the intent is all after the first.
pub(crate) fn refusal_wait(refusal: &str, intent_id: &str) -> (String, String) {
    let read = refusal_code(refusal);
    let (code, carried) = match read.split_once(": ") {
        Some((head, rest)) => (head.to_owned(), Some(rest.to_owned())),
        None => (read.clone(), None),
    };
    let detail = refusal_detail(refusal)
        .or(carried)
        .unwrap_or_else(|| code.clone());
    (code, format!("{detail}: {intent_id}"))
}

/// The venue's own codes under a refusal's head the runtime and the desk word beside it (safety
/// audit #6 LOW-2): a `SELL` not sent for a `BUY` it must not cancel.
pub(crate) const REFUSAL_DETAIL_CODES: [&str; 1] =
    [crate::execution::toss_venue::OPPOSITE_BUY_KEPT];

/// A broker rejection record's `code` (`service::durable::chain::broker_rejection`) when it is
/// one of [`REFUSAL_DETAIL_CODES`]; a deny, any other venue code and an unreadable record state
/// none.
pub(crate) fn refusal_detail(refusal: &str) -> Option<String> {
    let record: serde_json::Value = serde_json::from_str(refusal).ok()?;
    let code = record.get("code")?.as_str()?;
    REFUSAL_DETAIL_CODES
        .contains(&code)
        .then(|| code.to_owned())
}

/// The most characters of a refusal's own words a hold or an alert carries ([`refusal_words`]).
pub(crate) const REFUSAL_WORDS_MAX: usize = 200;

/// The words a refusal record carries beside its code ([`refusal_code`]) — preflight's `detail`
/// (`quote 62236101300ns old, tolerance 30000000000ns`), else the venue's `msg` (KIS
/// `모의투자에서는 해당업무가 제공되지 않습니다.`; its digit runs masked by `broker_rejection`) —
/// at most [`REFUSAL_WORDS_MAX`] characters; `None` when the record states none or does not read
/// as JSON. FIX-1029 (KR-PAPER-1 006280 · 000080, 10-26–28: 239 refused exits whose holds named
/// the code only): a refused exit's hold and its desk alert state why, in the refuser's words.
pub(crate) fn refusal_words(refusal: &str) -> Option<String> {
    let record: serde_json::Value = serde_json::from_str(refusal).ok()?;
    ["detail", "msg"].into_iter().find_map(|key| {
        record
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|words| !words.is_empty() && *words != "-")
            .map(|words| words.chars().take(REFUSAL_WORDS_MAX).collect())
    })
}

/// `; refused: <words>` for a hold's text when the refusal states any ([`refusal_words`]), else
/// nothing — appended after the text's own sentence, so its head (`<CODE> <n> times in a row`)
/// reads as before.
fn refused_words(refusal: &str) -> String {
    refusal_words(refusal).map_or_else(String::new, |words| format!("; refused: {words}"))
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
    // §9-3 X3: a playbook is chosen for a person's lot alone, and only one a rule grants.
    if let Some(playbook) = opening.playbook
        && (draft.pin.management_owner_strategy() != super::human::HUMAN_MANUAL
            || human_rule(playbook.code()).is_none())
    {
        return Err(refuse(
            "a chosen playbook is a person's lot's (HUMAN_MANUAL), PB_PULL or PB_BRK",
        ));
    }
    if let Some(line) = opening.take_profit
        && (line.scale() != limit.scale() || line.raw() <= limit.raw())
    {
        return Err(refuse(
            "a take-profit line is at the entry's scale and above its limit",
        ));
    }
    // Owner ticket design 2026-10-19: a ticket is a person's lot's (its entry's actor), its
    // lowest stop line the scenario's stop.
    if let Some(ticket) = opening.ticket {
        if provenance.actor != ActionActor::Human {
            return Err(refuse(
                "a ticket is a person's lot's (its entry's actor HUMAN)",
            ));
        }
        if ticket
            .stops
            .last()
            .is_some_and(|lowest| Some(lowest.price) != draft.scenario.coordinates().stop())
        {
            return Err(refuse("a ticket's lowest stop line is the scenario's stop"));
        }
        if ticket
            .tps
            .iter()
            .any(|line| line.price.scale() != limit.scale() || line.price.raw() <= limit.raw())
            || (opening.take_profit.is_some() && !ticket.tps.is_empty())
        {
            return Err(refuse(
                "a ticket's take-profit lines are at the entry's scale above its limit, one form",
            ));
        }
    }
    let coordinates = draft.scenario.coordinates();
    let scenario_stop = coordinates
        .stop()
        .ok_or_else(|| refuse("a SWING entry carries the scenario's stop"))?;
    // The plan's floored stop, never above the scenario's (a person's ticket keeps the scenario's).
    let stop = opening
        .stop
        .filter(|stop| {
            opening.ticket.is_none()
                && stop.scale() == scenario_stop.scale()
                && 0 < stop.raw()
                && stop.raw() < scenario_stop.raw()
        })
        .unwrap_or(scenario_stop);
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
                LadderOrigin::Profile { .. } | LadderOrigin::Person => {
                    LadderQuantities::DeclaredRising
                }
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
        contradicted_at_ns: None,
        closed: false,
        ca_refused: false,
        ca_suspect_since: None,
        ladder: opening.starter.map(|starter| LadderMemory {
            setup: starter.origin.is_setup(),
            profile_leg_ttl_sessions: match starter.origin {
                LadderOrigin::Profile { leg_ttl_sessions } => Some(leg_ttl_sessions),
                LadderOrigin::Starter | LadderOrigin::Setup | LadderOrigin::Person => None,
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
        ext_unorderable: false,
        ladder_wait_sessions: 0,
        ladder_add_pivot_ns: None,
        last_add_ns: None,
        open_check_noted: None,
        quote_waits: BTreeMap::new(),
        reissue: None,
        // A support scenario is no breakout (TRADING-PIPELINE §7-3): no breakout mark. A
        // person's PB-BRK lot breaks out of its entry `E` (§9-3 X3).
        breakout: package
            .ladder
            .filter(|_| coordinates.support().is_none())
            .and_then(|spec| spec.playbooks)
            .and_then(|rule| rule.pair_of_scope(draft.candidate_id.structural_scope()))
            .and_then(|(setup, timing)| stock_strategy::playbook::of_pair(setup, timing))
            .or(opening.playbook)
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
        // A person's playbook lot's too (§9-3 X3): its level is `E`.
        invalid: package
            .ladder
            .filter(|spec| spec.playbooks.is_some() || opening.playbook.is_some())
            .map(|_| InvalidMemory {
                level: coordinates.entry(),
                entry_bar_low: None,
                gap_mid: None,
                held: Vec::new(),
            }),
        // A person's chosen playbook is kept here too (§9-3 X3): the lot's grant (`lot_rule`).
        support_playbook: opening
            .playbook
            .or_else(|| {
                stock_strategy::playbook::support_of(coordinates).map(|(playbook, _)| playbook)
            })
            .map(|playbook| playbook.code().to_owned()),
        mom_day_low: None,
        protected_zone: None,
        tp: None,
        adverse_reduced: Vec::new(),
        held_setups_noted: None,
        adverse_trims: BTreeMap::new(),
        absorb_adds: BTreeMap::new(),
        profile: None,
        band: None,
        day_surge: None,
        day_climax: None,
        rebuy: None,
        cooldown: None,
        entry_live_hold: None,
        first_part_taken: false,
        scenario_x: None,
        // A lot opened in the judgment layer's shape has no older document (design §12-1 C).
        legacy: None,
        sidecar_contained: false,
        protect_waiting_ns: None,
        protect_refused: BTreeMap::new(),
        exit_refused: BTreeMap::new(),
        cost_source: None,
        broker_unadopted: false,
        unjudged: BTreeMap::new(),
        origin: if provenance.actor == ActionActor::Human {
            LotOrigin::Human
        } else {
            LotOrigin::Auto
        },
        // A ticket's take-profit lines: the single line's record follows the nearest (owner
        // ticket design 2026-10-19, `tps_sold`).
        human_tp: opening
            .take_profit
            .or_else(|| {
                opening
                    .ticket
                    .and_then(|ticket| ticket.tps.first().map(|line| line.price))
            })
            .map(|line| HumanTp {
                line,
                refused_on: None,
                refusals: 0,
                retry_at_ns: None,
            }),
        ticket: opening.ticket.cloned(),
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
    let budget = lot.state.initial_risk_1r();
    let result = fact_step(work, &mut lot, fact);
    // Owner-decision 9: a person's add that ended with shares unbought gave their risk back —
    // the lot's 1R is what the person took ("위험 예산 X → Y", final).
    if result.is_ok() && lot.state.initial_risk_1r() != budget {
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause: Cause::HumanAdd,
            code: RISK_BUDGET_SETTLED.to_owned(),
            detail: Some(format!(
                "{}->{}",
                budget.raw(),
                lot.state.initial_risk_1r().raw()
            )),
            intent_id: Some(fact.intent_id.clone()),
        });
    }
    work.put(lot);
    result
}

/// The record of a person's add's settled 1R (owner-decision 9, lead 6e 10-15): detail
/// `<from>-><to>` at the lot's money scale, evidence `intent_id` the add's, once its order ended
/// with shares unbought.
pub const RISK_BUDGET_SETTLED: &str = "RISK_BUDGET_SETTLED";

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
        // at the end of the call (the host numbers it as the next attempt) —
        // but a person's correction's (§9-3 U8): the order stands, the mark
        // says it was refused, and its cancel is no longer wanted.
        OrderEvent::CancelRejected => {
            track.cancel_sent = false;
            if track.cancel_wanted == Some(CancelReason::HumanModify) {
                track.cancel_wanted = None;
                if let Some(mark) = track.human.as_mut() {
                    mark.refused = true;
                }
            }
        }
        OrderEvent::ReconcileResolved {
            counted_fill_ids: Some(counted),
            ..
        } => {
            track.reconciled_fills = counted.iter().cloned().collect();
            // A resolution that finds the order open again leaves `cancel_sent` as it was
            // (safety audit #6 HIGH-1, lead 6e 10-15): a cancel whose answer was lost keeps its
            // attempt open in the runtime, and execd re-drives it itself (`PENDING_CANCEL`,
            // `chain.rs` `CANCEL_REDRIVE_INTERVAL_NS`). Asking again here would be refused for
            // the whole tick while that attempt is in flight. A protective sell it stands in
            // front of is the gate's `g17d` (`PROTECTION_OVERDUE`) once its deadline passes.
        }
        _ => {}
    }
    lot.applied_cursor = fact.causal_seq;
    // The venue took a take-profit touch order: its refusals in a row end (safety audit #6
    // LOW-3).
    if matches!(
        fact.state,
        OrderState::Ack | OrderState::Partial | OrderState::Filled
    ) && lot
        .memory
        .exits
        .get(&fact.intent_id)
        .is_some_and(|ticket| ticket.cause == Cause::HumanTp)
        && let Some(tp) = lot.memory.human_tp.as_mut()
    {
        tp.refusals = 0;
        tp.retry_at_ns = None;
    }
    // ... and TP2's (FLOW-1018 §1-7).
    if matches!(
        fact.state,
        OrderState::Ack | OrderState::Partial | OrderState::Filled
    ) && lot
        .memory
        .exits
        .get(&fact.intent_id)
        .is_some_and(|ticket| ticket.cause == Cause::Tp2TakeProfit)
        && let Some(tp) = lot.memory.tp.as_mut()
    {
        tp.tp2_refusals = 0;
        tp.tp2_retry_at_ns = None;
    }
    // The venue took a sell answering a person's protective command: its refusals in a row end
    // (lead 6e 10-15, `human_back_off`).
    if matches!(
        fact.state,
        OrderState::Ack | OrderState::Partial | OrderState::Filled
    ) {
        let answered = &lot.memory.protect_commands;
        lot.memory
            .protect_refused
            .retain(|command, _| answered.get(command) != Some(&fact.intent_id));
        // ... and the system's discretionary exit's cause's (`exit_back_off`).
        if let Some(ticket) = lot.memory.exits.get(&fact.intent_id) {
            let cause = ticket.cause.code();
            lot.memory.exit_refused.remove(cause);
        }
    }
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
    // O-24b: a refused leg keeps why, so the next session can tell a refusal of the moment.
    if let OrderEvent::PreflightDenied { reason } | OrderEvent::Rejected { reason } = &fact.event
        && let Some(ladder) = lot.memory.ladder.as_mut()
        && ladder.leg_sent_on.contains_key(&fact.intent_id)
    {
        ladder
            .leg_refused
            .entry(fact.intent_id.clone())
            .or_insert_with(|| refusal_code(reason));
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
            lot.memory.contradicted_at_ns = None;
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
    notes: usize,
    cursor: u64,
    /// G3 8th safety recheck LOW 6: what the step took of the call's live-link room and of the
    /// cash and new-risk room its adds reserve — given back with the outputs it truncates.
    live_room_left: u64,
    cash_spent: BTreeMap<String, i64>,
    live_spent: BTreeMap<String, i128>,
}

impl Checkpoint {
    /// Before a fact, which touches its own lot only.
    fn fact(work: &Work<'_>, lot: &ManagedLot) -> Checkpoint {
        Checkpoint {
            lot: lot.clone(),
            siblings: Vec::new(),
            outputs: work.batch.outputs.len(),
            links: work.batch.links.len(),
            notes: work.batch.notes.len(),
            cursor: work.cursor,
            live_room_left: work.live_room_left,
            cash_spent: work.cash_spent.clone(),
            live_spent: work.live_spent.clone(),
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
        work.batch.notes.truncate(self.notes);
        work.cursor = self.cursor;
        work.live_room_left = self.live_room_left;
        work.cash_spent = self.cash_spent;
        work.live_spent = self.live_spent;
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
/// sequence are as they were before the fact, the fact is dropped and stated
/// as a fault ([`state_fault`], `GATE_DECISION_FAULT`: the first, then at most
/// once a minute with the count). The lot is never frozen on it (FIX-1025 A10,
/// 정민님 2026-10-25 — the broker's holding is the book, and it restates the
/// lot at its next guarded answer: `ManageRuntime::restate_from_broker`; our
/// own ledger blocks nothing). Only an exhausted sequence — the caller's,
/// shared by every lot — refuses the call.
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
/// are as they were before it ([`Checkpoint::decision`]), and it is escalated
/// `GATE_DECISION_FAULT` under `cause` — the first time, then at most once a minute with
/// the count ([`FaultTally`]) — with `what` and
/// the refusal as detail — an internal fault, never a freeze (G3 8th audit A-1
/// F-A, lead 10-19): the lot's next decisions, its protection first, go on.
/// A refusal that is the caller's ([`ManageError::is_callers`]) refuses the
/// call.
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
            if !work.faults.is_empty() {
                work.faults.remove(&(lot.position_id.clone(), cause.code()));
            }
            Ok(())
        }
        Err(error) if !error.is_callers() => {
            checkpoint.restore(work, lot);
            state_fault(work, lot, cause, what, &error);
            Ok(())
        }
        result => result,
    }
}

/// States one fault of `lot`'s books under `cause` (`GATE_DECISION_FAULT`, never a freeze):
/// a fault that repeats never reaches the `Ok` that ends its episode, so the hold's
/// once-an-episode record would silence it for good; stating it on every tick would flood the
/// desk (G3 8th safety recheck LOW 6, lead 10-19): the first is stated, a repeat at most once a
/// minute with its count — never hidden.
fn state_fault(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    cause: Cause,
    what: &str,
    error: &dyn core::fmt::Display,
) {
    let at = work.at_ns;
    let tally = work
        .faults
        .entry((lot.position_id.clone(), cause.code()))
        .or_default();
    tally.count = tally.count.saturating_add(1);
    let due = match (tally.stated_at_ns, at) {
        (Some(last), Some(now)) => now.saturating_sub(last) >= FAULT_RESTATE_NS,
        _ => true,
    };
    if due {
        tally.stated_at_ns = at.or(tally.stated_at_ns);
    }
    let count = tally.count;
    if due {
        lot.memory.last_hold = None;
        let detail = if count == 1 {
            format!("{what}: {error}")
        } else {
            format!(
                "{what}: {error} ({count} faults of this decision in a row, stated at \
                 most once a minute)"
            )
        };
        hold_with(work, lot, cause, HoldReason::DecisionFault, Some(detail));
    } else {
        work.held.insert(lot.position_id.clone());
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

/// A fact the lot's books cannot take (module doc, "Contradictions"): dropped and stated as a
/// fault with the fact and why ([`state_fault`], `GATE_DECISION_FAULT`) — never a freeze
/// (FIX-1025 A10, 정민님 2026-10-25: the broker's holding is the book, and it restates the lot
/// at its next guarded answer, `ManageRuntime::restate_from_broker`; our own ledger blocks
/// nothing, a protective exit least of all).
fn contradiction(work: &mut Work<'_>, lot: &mut ManagedLot, fact: &ExecutionFact, why: &str) {
    let what = format!(
        "{} of {} ({}) dropped, the broker's holding restates the lot",
        event_name(&fact.event),
        fact.intent_id,
        fact.event_id
    );
    state_fault(work, lot, Cause::Execution, &what, &why);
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
    let unsold = frozen_sale_ended_unsold(lot, fact)?;
    if (lot.state.phase() == PositionPhase::UnknownRecovery || lot.memory.contradicted)
        && !matches!(fact.event, OrderEvent::ReconcileResolved { .. })
        && !unsold
    {
        lot.memory.deferred.push(fact.clone());
        return Ok(());
    }
    let buy = lot.memory.buys.contains_key(&fact.intent_id);
    let pyramided_before = pyramided(&lot.state);
    translate(work, lot, fact, buy)?;
    note_risk_anchor(lot, pyramided_before);
    settle(work, lot, fact)?;
    if unsold {
        let cause = lot
            .memory
            .exits
            .get(&fact.intent_id)
            .map_or(Cause::Execution, |ticket| ticket.cause);
        work.output(ManageOutput::Held {
            position_id: lot.position_id.clone(),
            cause,
            reason: HoldReason::LotContradiction,
            detail: Some(format!(
                "the sell {} of the frozen lot ended with nothing sold ({}): the lot is not \
                 exiting on it, and its protection decides again",
                fact.intent_id,
                event_name(&fact.event)
            )),
            evidence: HoldEvidence::default(),
        });
    }
    Ok(())
}

/// G3 8th safety recheck MED 1 (lead 10-19): whether `fact` ends, with nothing sold, a sell the
/// lot's frozen books issued ([`ExitTicket::frozen`]) — or (narrow recheck B) a protective or
/// whole-lot sell sent before the freeze — refused by the venue, denied by preflight, or
/// cancelled, while the lot is frozen and its broker truth is not unknown: no fill in the fact,
/// none held back for that order, none in the reducer's record of it. Applied at once (the books
/// registered that sale, so they take its end), it returns the lot from `EXITING` and its
/// protection decides again; held back until a reconciliation — which never comes for an order
/// already sealed — the lot would stay `EXITING` on a sale that never works.
fn frozen_sale_ended_unsold(lot: &ManagedLot, fact: &ExecutionFact) -> Result<bool, ManageError> {
    if !lot.memory.contradicted
        || lot.state.phase() == PositionPhase::UnknownRecovery
        || !matches!(
            fact.event,
            OrderEvent::Rejected { .. }
                | OrderEvent::PreflightDenied { .. }
                | OrderEvent::CancelAck { .. }
        )
        || fact.cumulative_filled.raw() != 0
        || !lot.memory.exits.get(&fact.intent_id).is_some_and(|ticket| {
            ticket.frozen
                || ticket.purpose == Purpose::ProtectiveExit
                || matches!(ticket.registered, Purpose::Exit | Purpose::ProtectiveExit)
        })
    {
        return Ok(false);
    }
    let held_fill = lot.memory.deferred.iter().any(|held| {
        held.intent_id == fact.intent_id && matches!(held.event, OrderEvent::Fill { .. })
    });
    let recorded = order_record(lot, &fact.intent_id)?.map_or(0, |(filled, _, _)| filled.raw());
    Ok(!held_fill && recorded == 0)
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
    // An answer that cannot be priced from fills is never priced by an invented cost
    // (`IMP-CODE-RULES` §10): the broker's own holding is taken instead when it is the lot's
    // alone (정민님 2026-11-03, [`adopted_truth`]), or the lot stays as it is — said aloud.
    let applied = match reconciled_truth(lot, answer)? {
        Ok(truth) => {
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
            note_fills(work, lot, fact);
            price_reconciled(lot, answer);
            lot.memory.broker_unadopted = false;
            true
        }
        Err(refused) => adopt_broker(work, lot, fact, answer, refused, tag)?,
    };
    // An answer the books cannot state is escalated whether or not the lot is
    // frozen: an SB-50 lot whose buy is unknown stays open (its sells still
    // go) with the buy unknown and the claim untouched, and an open lot
    // without one diverges from the broker all the same — a person hears of
    // it either way (lead 46 review of eb88bf1ff).
    // FIX-1025 A10 (정민님 2026-10-25): an answer the order-level books cannot state is no hold
    // of ours — the broker's holding row restates the lot's shares and cost at its next guarded
    // answer (`ManageRuntime::restate_from_broker`); the order is read again meanwhile
    // (`reconcile_stuck`, `ManageRuntime::restate_stuck`). Broker truth an answer left unknown
    // (`UNKNOWN_RECOVERY`) is the broker's own state, still escalated once an episode.
    let frozen = lot.state.phase() == PositionPhase::UnknownRecovery;
    if frozen {
        escalate(
            work,
            &lot.position_id,
            &mut lot.memory.reconcile_stuck,
            Cause::Reconcile,
            HoldReason::ReconcileUnrepresentable,
            format!(
                "the reconciliation of {} left the lot unresolved",
                answer.order
            ),
        );
        return Ok(());
    }
    lot.memory.reconcile_stuck = !applied;
    // Truth the books took lifts a freeze; an answer they could not state
    // does not.
    if applied {
        lot.memory.contradicted = false;
        lot.memory.contradicted_at_ns = None;
    }
    replay_deferred(work, lot)
}

/// An answer [`reconciled_truth`] refused, taken at the broker's holding of the pair when that
/// is the lot's alone ([`adopted_truth`]; 정민님 2026-11-03) — on a trial of the lot, so a
/// reducer refusal leaves it as it was. Returns whether the lot took it. Never silent: an
/// adoption is escalated at once with the lot's note (`LOT_BROKER_ADOPTED`: what changed, from
/// what to what, why fills could not book it) and marks the cost the broker's
/// ([`CostSource::BrokerPositionAvg`]); an answer the broker's holding could not stand in for —
/// not the lot's alone, the reducer's refusal, or shares beyond what the lot's own orders account
/// for — is escalated once an episode (`LOT_BROKER_UNADOPTED`) with the broker's shares, the
/// lot's and those outside it, and the lot's protection goes on on its own shares. No broker
/// holding stated for the tick: the lot stays as it is and the order is read again
/// (`reconcile_stuck`).
fn adopt_broker(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    answer: &Answer<'_>,
    refused: Refused,
    tag: &str,
) -> Result<bool, ManageError> {
    let Some(position) = work.broker_positions.get(&lot.position_id).cloned() else {
        return Ok(false);
    };
    // Never down (safety audit F1): a broker holding under the lot's shares is a balance that
    // has not caught up — or a shortfall the restatement's two-answer rule decides (④¾, LIVE-3b),
    // which an adoption at ④ would skip. The lot waits; the order is read again.
    if position.qty.scale() == lot.state.qty().scale() && position.qty.raw() < lot.state.qty().raw()
    {
        return Ok(false);
    }
    let why = refused.why;
    let (qty_before, avg_before) = (lot.state.qty(), lot.state.avg_price());
    let (stop_before, risk_before) = (lot.state.stop(), lot.state.initial_risk_1r());
    let truth = match adopted_truth(lot, refused, &position)? {
        Adoption::NotOurs => return Ok(false),
        Adoption::Refused(reason) => {
            unadopted(work, lot, &position, answer, why, &reason);
            return Ok(false);
        }
        Adoption::Truth(truth) => truth,
    };
    let ordering = work.key(
        PriorityClass::Execution,
        fact.causal_seq,
        format!("exec:{}:{tag}:broker", fact.event_id),
    )?;
    let mut trial = lot.clone();
    let reconciled = PositionEvent::Reconciled {
        ordering,
        broker_truth: truth.clone(),
    };
    if let Err(error) = reduce(&mut trial, &reconciled, Quality::Healthy, &HoldPolicy) {
        let reason = format!("장부가 증권사 보유를 받지 못함({error})");
        unadopted(work, lot, &position, answer, why, &reason);
        return Ok(false);
    }
    // A trial the reducer left frozen (safety audit F2: the answer's fill identity contradicts
    // the books, or a live order it does not name) is no adoption: the lot stays as it was.
    if trial.state.phase() == PositionPhase::UnknownRecovery {
        unadopted(
            work,
            lot,
            &position,
            answer,
            why,
            "증권사 답이 이 보유분의 체결 기록과 맞지 않아 장부가 복구 상태로 가므로 따르지 않음",
        );
        return Ok(false);
    }
    // An adoption never sells by itself (safety audit F5, the lead's decision; 정민님 10-25 "손절
    // 너무 타이트 — 변동성 기반"): when the 1R rule would lift the stop to or over the lot's last
    // price (its last print, else the mark its books hold; none known counts as over), the stop
    // stays and the 1R takes the adopted shares' risk — the books first take the answer at the
    // lot's own shares and average, then the broker's holding as a restatement
    // (`BrokerRestated`: the stop stays, the 1R grows).
    let mark = work
        .last_prints
        .get(&lot.position_id)
        .copied()
        .or(lot.state.mark());
    let lifted = trial.state.stop().filter(|after| {
        stop_before.is_some_and(|before| after.raw() > before.raw())
            && mark.is_none_or(|mark| after.raw() >= mark.raw())
    });
    let mut kept_over = None;
    if let Some(lifted) = lifted {
        let mut kept = lot.clone();
        let ordering = work.key(
            PriorityClass::Execution,
            fact.causal_seq,
            format!("exec:{}:{tag}:broker-own", fact.event_id),
        )?;
        let own = PositionEvent::Reconciled {
            ordering,
            broker_truth: BrokerTruth {
                qty: lot.state.qty(),
                avg_price: lot.state.avg_price(),
                orders: truth.orders,
            },
        };
        let ordering = work.key(
            PriorityClass::Execution,
            fact.causal_seq,
            format!("exec:{}:{tag}:broker-holding", fact.event_id),
        )?;
        let holding = PositionEvent::BrokerRestated {
            ordering,
            qty: position.qty,
            cost_basis: position.cost,
        };
        let taken = lot.state.qty().raw() > 0
            && reduce(&mut kept, &own, Quality::Healthy, &HoldPolicy).is_ok()
            && kept.state.phase() != PositionPhase::UnknownRecovery
            && reduce(&mut kept, &holding, Quality::Healthy, &HoldPolicy).is_ok()
            && kept.state.stop() == stop_before;
        if !taken {
            let reason = format!(
                "1R 규칙이 손절을 {}로 올려 마지막 가격 {} 이상이 되는데, 손절을 그대로 두고 \
                 따를 수 없음",
                price_text(lifted),
                mark.map_or_else(|| "없음".to_owned(), price_text)
            );
            unadopted(work, lot, &position, answer, why, &reason);
            return Ok(false);
        }
        trial = kept;
        kept_over = Some((lifted, mark));
    }
    *lot = trial;
    note_fills(work, lot, fact);
    price_reconciled(lot, answer);
    let (qty, avg) = (lot.state.qty(), lot.state.avg_price());
    let (stop, risk) = (lot.state.stop(), lot.state.initial_risk_1r());
    // What the adoption moved, said in the record (safety audit F4) — the stop's raise also as
    // the lot's `STOP_RAISE` note, never silent.
    let mut moved = Vec::new();
    if stop != stop_before
        && let Some(to) = stop
    {
        let from = stop_before.map_or_else(|| "없음".to_owned(), price_text);
        moved.push(format!("손절 {from} → {} (1R 규칙)", price_text(to)));
        let mut values = serde_json::Map::new();
        values.insert("level".into(), price_value(to));
        if let Some(from) = stop_before {
            values.insert("from".into(), price_value(from));
        }
        note(
            work,
            lot,
            NoteKind::StopRaise,
            fact.occurred_at_ns,
            HoldReason::LotBrokerAdopted.code().to_owned(),
            format!(
                "손절 {from} → {} — 증권사 보유 {}주를 따른 뒤 1R 규칙",
                price_text(to),
                qty.raw()
            ),
            values,
        );
    }
    if let Some((lifted, mark)) = kept_over {
        moved.push(format!(
            "손절 {} 유지 — 1R 규칙이 올릴 손절 {}이 마지막 가격 {} 이상이라 따르기만으로 \
             팔지 않음",
            stop_before.map_or_else(|| "없음".to_owned(), price_text),
            price_text(lifted),
            mark.map_or_else(|| "없음".to_owned(), price_text)
        ));
    }
    if risk != risk_before {
        moved.push(format!(
            "1R {} → {}",
            ko_amount(risk_before.raw(), risk_before.scale()),
            ko_amount(risk.raw(), risk.scale())
        ));
    }
    let moved = if moved.is_empty() {
        String::new()
    } else {
        format!("; {}", moved.join("; "))
    };
    if qty != position.qty {
        // The reducer's own-shares bound held a surplus out: the answer's shares are booked,
        // the rest is no order's of the lot.
        let reason = format!(
            "이 보유분의 주문들이 설명하는 {}주를 넘는 {}주는 어느 주문의 것도 아님{moved}",
            qty.raw(),
            position.qty.raw() - qty.raw()
        );
        unadopted(work, lot, &position, answer, why, &reason);
        return Ok(true);
    }
    lot.memory.cost_source = Some(CostSource::BrokerPositionAvg {
        observed_at_ns: position.observed_at_ns,
    });
    lot.memory.broker_unadopted = false;
    let scale = avg.scale();
    work.output(ManageOutput::Held {
        position_id: lot.position_id.clone(),
        cause: Cause::Reconcile,
        reason: HoldReason::LotBrokerAdopted,
        detail: Some(format!(
            "증권사 보유를 따라 {}주(평단 {})에서 {}주(평단 {}, 증권사 매입금액 {} ÷ {}주)로 \
             바꿈 — 주문 {}의 증권사 답(누적 {}주)을 체결로 장부에 담지 못함: {}{moved}",
            qty_before.raw(),
            ko_amount(avg_before.raw(), avg_before.scale()),
            qty.raw(),
            ko_amount(avg.raw(), scale),
            ko_amount(position.cost.raw(), position.cost.scale()),
            position.qty.raw(),
            answer.order,
            answer.cumulative.raw(),
            why.ko()
        )),
        evidence: HoldEvidence::default(),
    });
    Ok(true)
}

/// The escalation of an answer the broker's holding did not stand in for ([`adopt_broker`]):
/// once an episode (`broker_unadopted`), with the broker's shares, the lot's and those outside
/// it.
fn unadopted(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    position: &BrokerPosition,
    answer: &Answer<'_>,
    why: Unbooked,
    reason: &str,
) {
    let held = lot.state.qty().raw();
    let broker = position.qty.raw();
    let detail = format!(
        "증권사 보유 {broker}주, 보유분 장부 {held}주 — 장부 밖 {}주: 주문 {}의 증권사 답(누적 \
         {}주)을 체결로 담지 못했고({}) 증권사 보유도 따르지 않음 — {reason}; 보호 매도는 \
         장부 {held}주로 그대로 감",
        broker - held,
        answer.order,
        answer.cumulative.raw(),
        why.ko()
    );
    let position_id = lot.position_id.clone();
    escalate(
        work,
        &position_id,
        &mut lot.memory.broker_unadopted,
        Cause::Reconcile,
        HoldReason::LotBrokerUnadopted,
        detail,
    );
}

/// One answer of [`ManageRuntime::restate_stuck`].
fn restate_stuck_answer(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
) -> Result<(), ManageError> {
    let OrderEvent::ReconcileResolved {
        avg_fill_price,
        counted_fill_ids,
        ..
    } = &fact.event
    else {
        return Ok(());
    };
    if !lot.memory.reconcile_stuck
        || lot.state.phase().is_terminal()
        || !lot.memory.buys.contains_key(&fact.intent_id)
    {
        return Ok(());
    }
    let stated = (fact.cumulative_filled, fact.remaining, fact.cancelled);
    if order_record(lot, &fact.intent_id)? == Some(stated) {
        return Ok(());
    }
    let answer = Answer {
        order: &fact.intent_id,
        cumulative: fact.cumulative_filled,
        remaining: fact.remaining,
        cancelled: fact.cancelled,
        average: *avg_fill_price,
        counted: counted_fill_ids.clone(),
    };
    reconcile(work, lot, fact, &answer, "restated")
}

/// Records the broker cost of the shares an applied answer counted for a buy of the lot
/// ([`OrderTrack::reconciled_cost`]); an answer without a broker average leaves none.
fn price_reconciled(lot: &mut ManagedLot, answer: &Answer<'_>) {
    let Some(track) = lot.memory.buys.get_mut(answer.order) else {
        return;
    };
    track.reconciled_cost = answer
        .average
        .filter(|average| average.raw() > 0 && answer.cumulative.scale() == 0)
        .and_then(|average| {
            let cumulative = answer.cumulative.raw();
            cumulative
                .checked_mul(average.raw())
                .map(|cost| PricedShares { cumulative, cost })
        });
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
/// starts the bar high-water window. (The TP lattice's stage move is retired with
/// it, K3: no judgment table takes a profit by `TAKE_PROFIT_1` / `_2`, and `stage`
/// stays `INITIAL_RISK` — what the judgment layer's shape holds.)
fn note_fills(work: &mut Work<'_>, lot: &mut ManagedLot, fact: &ExecutionFact) {
    let bought = lot
        .state
        .entry()
        .is_some_and(|entry| entry.order().cumulative_filled().raw() > 0);
    if bought && lot.memory.first_fill_ns.is_none() {
        lot.memory.first_fill_ns = Some(fact.occurred_at_ns);
        let judged_on_x = lot.memory.ticket.is_none()
            && work
                .package(lot)
                .is_ok_and(|package| package.invalidation.is_some());
        if judged_on_x && let Some(detail) = reanchor_x(lot) {
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: Cause::InvalidationJudgement,
                code: X_REANCHORED_AT_FILL.to_owned(),
                detail: Some(detail),
                intent_id: None,
            });
        }
    }
}

/// The record of the X re-anchored at the first fill, or kept there ([`reanchor_x`]).
const X_REANCHORED_AT_FILL: &str = "PM_X_REANCHORED_AT_FILL";

/// 2026-10-29 (the position-management audit's item 6(b), the coordinator's 15:40 scope): at the
/// first fill the close-break line `X` (`entry_structure_lo`) is re-anchored to the fill —
/// `min(X, average − 1 D1 ATR at entry)`, down on the market's tick grid. The scenario's X-room
/// (`X ≤ E − 1 ATR`) is `E`'s, and a starter or a T4 limit that fills under `E` held X less than
/// an ATR under its average (CATY 0.47 ATR). Host memory only, once, on a lot its package judges on
/// X on the close (`SWING_PM_V3`) and no person's lines: the hard stop `H` never moves (a stop is
/// never lowered — the lead's / owner's call), so a line at or under `H` is not taken and X stays
/// (recorded); the scenario's X is kept ([`ManageMemory::scenario_x`]) so the entry's cushion
/// stays the scenario's `X − H` ([`entry_x_cushion`]) — every level a cushion under a band or a
/// pivot keeps its width. `None` = nothing to say: X already an ATR or more under the average, or
/// no ATR at entry, X or `H` on the average's scale.
fn reanchor_x(lot: &mut ManagedLot) -> Option<String> {
    let x = lot.memory.entry_structure_lo?;
    let atr = lot.memory.atr_at_entry?;
    let hard = lot.state.initial_stop()?;
    let average = lot.state.avg_price();
    let scale = average.scale();
    if atr.scale() != scale || x.scale() != scale || hard.scale() != scale || atr.raw() <= 0 {
        return None;
    }
    let room = average.raw().checked_sub(atr.raw())?;
    if room >= x.raw() {
        return None;
    }
    let line = stock_data::tick::round_to_market_tick(
        lot.market(),
        Price::new(room, scale).ok()?,
        RoundMode::Down,
    )
    .ok()?;
    if line.raw() <= hard.raw() {
        return Some(format!(
            "X {} stays: the fill's average {} less one D1 ATR at entry {} is {}, at or under the \
             hard stop {}",
            x.raw(),
            average.raw(),
            atr.raw(),
            line.raw(),
            hard.raw()
        ));
    }
    lot.memory.scenario_x = Some(x);
    lot.memory.entry_structure_lo = Some(line);
    Some(format!(
        "X {} -> {}: the fill's average {} less one D1 ATR at entry {} (the hard stop {} stays)",
        x.raw(),
        line.raw(),
        average.raw(),
        atr.raw(),
        hard.raw()
    ))
}

/// G3 8th audit A-2 N-1(a) (lead 10-19): a system partial sale (`system_reduce`) whose order
/// ended with no share sold — refused by preflight or the venue, or cancelled — is not taken: its
/// once-a-lot mark goes back (a band's unclear half due again, a surge's third untaken, a reduce
/// filing not trimmed on), so the next judgement asks it again behind its cause's backoff
/// (`exit_back_off`, gate `g18`). One that sold a share stays taken — the larger of the reducer's
/// record of the order and the fact's figure ([`sold_shares`]; G3 8th safety recheck LOW-MED 5,
/// narrow recheck D, lead 10-19).
///
/// Never restored (the same recheck): a sale a person cancelled — their `ORDER_CANCEL`, or one at
/// the broker (`person`, [`broker_side_cancel`]) — the person chose not to sell that part; nor
/// one the system withdrew for a protective sell (`PROTECT_CANCEL_FIRST`, gate `g17` / `g17d`) —
/// the lot is leaving. Returns whether the mark went back.
fn restore_part(
    lot: &mut ManagedLot,
    fact: &ExecutionFact,
    person: bool,
) -> Result<bool, ManageError> {
    if lot.state.qty().raw() <= 0 || person {
        return Ok(false);
    }
    let Some(ticket) = lot
        .memory
        .exits
        .get(&fact.intent_id)
        .filter(|ticket| system_reduce(ticket.cause))
    else {
        return Ok(false);
    };
    let cause = ticket.cause;
    let persons_cancel = ticket
        .order
        .human
        .as_ref()
        .is_some_and(|mark| !mark.refused);
    let withdrawn = ticket.order.cancel_wanted == Some(CancelReason::ProtectCancelFirst);
    let sold = sold_shares(lot, fact)?;
    if persons_cancel || withdrawn || sold != 0 {
        return Ok(false);
    }
    match cause {
        Cause::BandUnclearHalf => {
            if let Some(band) = lot.memory.band.as_mut() {
                band.half_taken = false;
                band.half_due = true;
            }
        }
        Cause::DaySurgePart => {
            if let Some(surge) = lot.memory.day_surge.as_mut() {
                surge.part_taken = false;
            }
        }
        Cause::Tp1Part => lot.memory.first_part_taken = false,
        Cause::AdverseReduce => {
            let trimmed: Vec<String> = lot
                .memory
                .adverse_trims
                .iter()
                .filter(|(_, trim)| trim.intent == fact.intent_id)
                .map(|(filing, _)| filing.clone())
                .collect();
            for filing in trimmed {
                lot.memory.adverse_trims.remove(&filing);
                lot.memory
                    .adverse_reduced
                    .retain(|reduced| *reduced != filing);
            }
        }
        _ => {}
    }
    Ok(true)
}

/// G3 8th audit A-2 이월 3 (lead 10-19): a `CANCEL_ACK` of the system's take-profit sale
/// (`profile::person_holds`) no cancel of this runtime asked — no cancel wanted or sent, no
/// person's mark — and that came before the session's end (an expiry is no one's cancel): a
/// person cancelled it at the broker, their HTS. It holds those sales for the session as their
/// `ORDER_CANCEL` does (`profile::note_person_cancel`, command `BROKER_SIDE:<order>`). The facts
/// cannot tell an HTS cancel from the venue's own; a cancel the venue states for itself (a
/// limit-band reset) is held for the session too — the stop and protection are untouched.
/// Returns whether it read the cancel as a person's — the cancel's own facts, whatever the lot
/// keeps (G3 8th narrow recheck A, lead 10-19): a lot without profile memory (a package that is
/// no playbook, a person's lot without one) has no session hold to keep, so it records
/// `PM_PERSON_CANCELLED_SALE` instead — the part is neither sold again nor dropped unsaid.
fn broker_side_cancel(work: &mut Work<'_>, lot: &mut ManagedLot, fact: &ExecutionFact) -> bool {
    let Some(ticket) = lot.memory.exits.get(&fact.intent_id) else {
        return false;
    };
    let ours = ticket.order.cancel_wanted.is_some()
        || ticket.order.cancel_sent
        || ticket.order.human.is_some();
    if ours || !profile::person_holds(ticket.cause) || lot.state.qty().raw() <= 0 {
        return false;
    }
    // A `DAY` order's expiry comes at or after the session's completion; an early-close day's
    // expiry before the standard completion holds only a session already over.
    let local = stock_data::calendar::local_minute(fact.occurred_at_ns, market_tz(lot.market()));
    if local >= stock_data::calendar::session_complete_minute(lot.market(), false) {
        return false;
    }
    let cause = ticket.cause;
    let order = fact
        .order_id
        .as_ref()
        .map_or_else(|| fact.intent_id.clone(), |order| order.as_str().to_owned());
    let command = format!("BROKER_SIDE:{order}");
    if !profile::note_person_cancel(work, lot, (cause, &command), fact.occurred_at_ns) {
        work.output(ManageOutput::Recorded {
            position_id: lot.position_id.clone(),
            cause,
            code: PERSON_CANCELLED_SALE.to_owned(),
            detail: Some(format!(
                "a person cancelled the {} sale at the broker ({command}): the lot keeps no \
                 profile memory to hold the session on, so the part is not sold again; the stop \
                 and the protective sales stand",
                cause.code()
            )),
            intent_id: Some(fact.intent_id.clone()),
        });
    }
    true
}

/// The record of a person's cancel at the broker of a lot that keeps no profile memory (G3 8th
/// narrow recheck A, [`broker_side_cancel`]).
pub const PERSON_CANCELLED_SALE: &str = "PM_PERSON_CANCELLED_SALE";

/// The shares the sell `fact` ends has sold: the larger of the reducer's record of the order and
/// the fact's own cumulative fill (G3 8th narrow recheck D, lead 10-19).
fn sold_shares(lot: &ManagedLot, fact: &ExecutionFact) -> Result<i64, ManageError> {
    let recorded = order_record(lot, &fact.intent_id)?.map_or(0, |(filled, _, _)| filled.raw());
    Ok(recorded.max(fact.cumulative_filled.raw()))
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
    // G3 8th audit A-2 (lead 10-19) 이월 3: a cancel of the system's take-profit sale nobody here
    // asked for — a person's at the broker (their HTS), never the runtime's nor a session's end —
    // holds those sales for the session as a person's ORDER_CANCEL does.
    let person =
        matches!(fact.event, OrderEvent::CancelAck { .. }) && broker_side_cancel(work, lot, fact);
    // G3 8th audit A-2 N-1(a): a system partial sale that sold nothing is not taken.
    let restored = restore_part(lot, fact, person)?;
    // G3 8th safety recheck LOW-MED 5: one the venue cancelled with nothing sold (a `DAY`
    // order's end, the venue's own cancel) is asked again behind its cause's wait as a refused one
    // is — never at once on the next print, round after round.
    if restored && matches!(fact.event, OrderEvent::CancelAck { .. }) {
        exit_back_off(
            work,
            lot,
            &fact.intent_id,
            UNSOLD_CANCEL,
            fact.occurred_at_ns,
        );
    }
    // G3 8th narrow recheck C (lead 10-19): a protective sell the venue ended with nothing sold by
    // itself — no cancel asked here or sent, no person's mark — waits the protective re-issue
    // backoff as a refused one does (`back_off`), never re-issued at once round after round.
    let unasked = lot.memory.exits.get(&fact.intent_id).is_some_and(|ticket| {
        ticket.order.cancel_wanted.is_none()
            && !ticket.order.cancel_sent
            && ticket.order.human.is_none()
    });
    if matches!(fact.event, OrderEvent::CancelAck { .. }) && unasked && sold_shares(lot, fact)? == 0
    {
        back_off(
            work,
            lot,
            &fact.intent_id,
            UNSOLD_CANCEL,
            fact.occurred_at_ns,
        );
    }
    // Shares this sell was to sell are unsold: a human command it answered is
    // unanswered again, and is acted on when the runner presents it next —
    // unless a cancel this module asked took the sell: the person's own cancel or
    // correction (§9-3 U8), or the system's — a protective sell's cancel-first, an
    // exit's (audit #5 LOW-4). What was withdrawn on purpose is not sent again by the
    // command that sold it.
    let withdrawn = lot.memory.exits.get(&fact.intent_id).is_some_and(|ticket| {
        ticket.order.cancel_wanted.is_some()
            || ticket
                .order
                .human
                .as_ref()
                .is_some_and(|mark| !mark.refused)
    });
    // The person's commands it answered: refused, each waits on its own (`human_back_off`).
    let answered: Vec<String> = if withdrawn {
        Vec::new()
    } else {
        lot.memory
            .protect_commands
            .iter()
            .filter(|(_, answered_by)| **answered_by == fact.intent_id)
            .map(|(command, _)| command.clone())
            .collect()
    };
    if !withdrawn {
        lot.memory
            .protect_commands
            .retain(|_, answered_by| *answered_by != fact.intent_id);
    }
    if let OrderEvent::PreflightDenied { reason } | OrderEvent::Rejected { reason } = &fact.event {
        // A person's take-profit touch order refused (§9-3) for what would refuse it again is
        // not placed again that session; one refused for what clears by itself goes on the next
        // touch ([`refusal_repeats`]). It is no protective sell, so the lot's protection is never
        // backed off for it.
        let take_profit = lot
            .memory
            .exits
            .get(&fact.intent_id)
            .is_some_and(|ticket| ticket.cause == Cause::HumanTp);
        // FLOW-1018 §1-7: TP2's touch order, the same rule.
        if lot
            .memory
            .exits
            .get(&fact.intent_id)
            .is_some_and(|ticket| ticket.cause == Cause::Tp2TakeProfit)
        {
            let date = local_datetime(fact.occurred_at_ns, market_tz(lot.market())).date_naive();
            if let Some(tp) = lot.memory.tp.as_mut() {
                if refusal_repeats(reason) {
                    tp.tp2_refused_on = Some(date);
                } else {
                    tp.tp2_refusals = tp.tp2_refusals.saturating_add(1);
                    tp.tp2_retry_at_ns = Some(
                        fact.occurred_at_ns
                            .saturating_add(backoff_wait_ns(tp.tp2_refusals)),
                    );
                }
            }
        }
        if take_profit {
            let date = local_datetime(fact.occurred_at_ns, market_tz(lot.market())).date_naive();
            if let Some(tp) = lot.memory.human_tp.as_mut() {
                if refusal_repeats(reason) {
                    tp.refused_on = Some(date);
                } else {
                    // Safety audit #6 LOW-3: what clears by itself is tried again after the
                    // protective re-issue's doubling wait, never on every touch.
                    tp.refusals = tp.refusals.saturating_add(1);
                    tp.retry_at_ns = Some(
                        fact.occurred_at_ns
                            .saturating_add(backoff_wait_ns(tp.refusals)),
                    );
                }
            }
        } else {
            for command in &answered {
                human_back_off(
                    work,
                    lot,
                    command,
                    &fact.intent_id,
                    reason,
                    fact.occurred_at_ns,
                );
            }
            back_off(work, lot, &fact.intent_id, reason, fact.occurred_at_ns);
            if !withdrawn {
                exit_back_off(work, lot, &fact.intent_id, reason, fact.occurred_at_ns);
            }
        }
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
    // re-issue backoff — the lot's, a person's command's, a discretionary
    // exit's — was waiting out is over.
    lot.memory.backoff = None;
    lot.memory.protect_refused.clear();
    lot.memory.exit_refused.clear();
    note_fills(work, lot, fact);
    // Owner ticket design 2026-10-19: a higher stop line's sale takes its shares off the lines,
    // the highest first — the lines it sold.
    if fact.side == Side::Sell
        && lot
            .memory
            .exits
            .get(&fact.intent_id)
            .is_some_and(|ticket| ticket.cause == Cause::HumanStopLine)
    {
        lines_sold(lot, qty.raw());
    }
    if fact.side == Side::Sell
        && lot
            .memory
            .exits
            .get(&fact.intent_id)
            .is_some_and(|ticket| ticket.cause == Cause::HumanTp)
    {
        tps_sold(lot, qty.raw());
    }
    fill_links(work, lot, fact, fill_id, qty, price)
}

/// `sold` shares of a person's take-profit lines sold at the nearest (owner ticket design
/// 2026-10-19): taken off the nearest line first, a line left with none removed — the single
/// line's record then follows the next nearest, refusals and all cleared, or goes with the last.
/// A lot with the single line keeps it (its touch order sells the lot).
fn tps_sold(lot: &mut ManagedLot, sold: i64) {
    let Some(ticket) = lot
        .memory
        .ticket
        .as_mut()
        .filter(|ticket| !ticket.tps.is_empty())
    else {
        return;
    };
    let mut left = sold;
    while left > 0 {
        let Some(first) = ticket.tps.first_mut() else {
            break;
        };
        if first.qty.raw() > left {
            if let Ok(qty) = Qty::new(first.qty.raw() - left, first.qty.scale()) {
                first.qty = qty;
            }
            break;
        }
        left -= first.qty.raw();
        ticket.tps.remove(0);
    }
    let next = ticket.tps.first().map(|line| line.price);
    match next {
        Some(line) if lot.memory.human_tp.as_ref().map(|tp| tp.line) != Some(line) => {
            lot.memory.human_tp = Some(HumanTp {
                line,
                refused_on: None,
                refusals: 0,
                retry_at_ns: None,
            });
        }
        Some(_) => {}
        None => lot.memory.human_tp = None,
    }
}

/// The shares a person's take-profit touch order asks (owner ticket design 2026-10-19): the
/// nearest line's, at most what the lot holds — every share with the single line.
pub(in crate::composition::manage) fn tp_touch_qty(lot: &ManagedLot) -> Qty {
    let held = lot.state.qty();
    match lot
        .memory
        .ticket
        .as_ref()
        .and_then(|ticket| ticket.tps.first())
    {
        Some(line) if line.qty.scale() == held.scale() && line.qty.raw() < held.raw() => line.qty,
        _ => held,
    }
}

/// `sold` shares of a person's higher stop lines sold (exit `x3h`): taken off their stated lines,
/// the highest first, a line left with none removed (owner ticket design 2026-10-19).
fn lines_sold(lot: &mut ManagedLot, sold: i64) {
    let Some(ticket) = lot.memory.ticket.as_mut() else {
        return;
    };
    let mut left = sold;
    while left > 0 {
        let Some(first) = ticket.stops.first_mut() else {
            break;
        };
        if first.qty.raw() > left {
            if let Ok(qty) = Qty::new(first.qty.raw() - left, first.qty.scale()) {
                first.qty = qty;
            }
            break;
        }
        left -= first.qty.raw();
        ticket.stops.remove(0);
    }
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
    let moves = moves_candidate(work, lot);
    if bought && !lot.memory.entry.filled {
        lot.memory.entry.filled = true;
        note_entry(work, lot, fact.occurred_at_ns)?;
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
    close_out(work, lot, Some(fact), fact.occurred_at_ns)
}

/// A lot's close, once: its candidate's last move, the outcome link of the fact that closed it
/// (`fact`; `None` for the broker's holding restating the lot to none,
/// [`ManageRuntime::restate_from_broker`]), its `EXIT` note at `at_ns`, and `Closed`.
fn close_out(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    fact: Option<&ExecutionFact>,
    at_ns: i64,
) -> Result<(), ManageError> {
    if lot.state.phase() != PositionPhase::Closed || lot.memory.closed {
        return Ok(());
    }
    let starter = lot.memory.is_starter();
    let moves = moves_candidate(work, lot);
    lot.memory.closed = true;
    if !lot.memory.entry.filled && !starter && moves {
        work.output(ManageOutput::Candidate(CandidateMove::Released {
            candidate: lot.memory.candidate_id.clone(),
            reason: ENTRY_UNFILLED,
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
    if let (Some(parent), Some(fact)) = (lot.memory.last_mutation_link.clone(), fact) {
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
    // 2026-10-28 (lead decision): a loss-cutting exit starts its instrument's re-entry cooldown.
    if bought_any
        && let Some(cause) = fact.and_then(|fact| lot.memory.exit_cause(&fact.intent_id))
        && starts_cooldown(cause)
    {
        lot.memory.cooldown = Some(ReentryCooldown {
            cause: cause.code().to_owned(),
            exit_at_ns: at_ns,
        });
    }
    note_exit(work, lot, fact, at_ns, bought_any);
    work.output(ManageOutput::Closed {
        position_id: lot.position_id.clone(),
    });
    Ok(())
}

// ── lot notes (FIX-1025 B4) ──────────────────────────────────────────────────

/// `raw × 10^-scale` with its whole part grouped by thousands (`10,450`, `1,234.5`) — a note's
/// text, which the desk shows as it is.
fn grouped(raw: i128, scale: u8) -> String {
    let plain = super::valuation::decimal(raw, scale);
    let (sign, digits) = plain
        .strip_prefix('-')
        .map_or(("", plain.as_str()), |rest| ("-", rest));
    let (whole, fraction) = digits
        .split_once('.')
        .map_or((digits, None), |(w, f)| (w, Some(f)));
    let mut out = String::with_capacity(plain.len() + whole.len() / 3);
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{out}.{fraction}"),
        None => format!("{sign}{out}"),
    }
}

fn price_text(price: Price) -> String {
    grouped(i128::from(price.raw()), price.scale())
}

fn price_value(price: Price) -> serde_json::Value {
    serde_json::Value::from(super::valuation::decimal(
        i128::from(price.raw()),
        price.scale(),
    ))
}

/// The registry's Korean line of a management or exit rule's code, when it has one.
pub(super) fn rule_ko(code: &str) -> Option<&'static str> {
    ["pm", "exit"].into_iter().find_map(|owner| {
        stock_reasons::Owner::from_id(owner)
            .and_then(|owner| stock_reasons::Reason::parse(owner, code))
            .map(stock_reasons::Reason::ko)
    })
}

/// One note of `lot` into the call's batch ([`ManageBatch::notes`]).
fn note(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    kind: NoteKind,
    at_ns: i64,
    rule: String,
    text: String,
    values: serde_json::Map<String, serde_json::Value>,
) {
    let pin = lot.state.pin();
    work.batch.notes.push(LotNoteDraft {
        position_id: lot.position_id.clone(),
        lot_id: lot.lot_id.as_str().to_owned(),
        account_id: lot.account.account_id().to_owned(),
        market: lot.account.market(),
        instrument_id: lot.state.instrument_id().as_str().to_owned(),
        strategy: format!(
            "{}@{}",
            pin.management_owner_strategy(),
            pin.package_version()
        ),
        kind,
        at_ns,
        rule,
        text,
        values,
    });
}

/// The `ENTRY` note at the lot's first bought share (`at_ns`, the fill's instant): the shares and
/// average so far, the stop and the 1R it carries, the entry's target — the lines the desk shows
/// beside the candidate's day card. The rule is the lot's package.
///
/// OVERHAUL-1103 O-28 (the AI adjustment's counterfactual, `report::select::counterfactual`): the
/// plan the lot opened with, kept past its `position_state` row — the frozen `X` (`x`, the legs'
/// floor), the D1 ATR at entry (`atr`), the scenario and its revision, the legs (`legs`: kind,
/// price, planned shares, status) and TP1 / TP2 when already drawn (`tp1`, `tp1_basis`; they are
/// drawn on the first actionable bar after the fill, so the `EXIT` note carries them for good).
fn note_entry(work: &mut Work<'_>, lot: &ManagedLot, at_ns: i64) -> Result<(), ManageError> {
    let state = &lot.state;
    let mut lines = vec![format!(
        "{}주 진입 · 평균 {}",
        grouped(i128::from(state.qty().raw()), state.qty().scale()),
        price_text(state.avg_price())
    )];
    let mut values = serde_json::Map::new();
    values.insert(
        "qty".into(),
        serde_json::Value::from(super::valuation::decimal(
            i128::from(state.qty().raw()),
            state.qty().scale(),
        )),
    );
    values.insert("avg".into(), price_value(state.avg_price()));
    if let Some(stop) = state.stop() {
        lines.push(format!("손절 {}", price_text(stop)));
        values.insert("stop".into(), price_value(stop));
    }
    let risk = state.initial_risk_1r();
    if risk.raw() > 0 {
        lines.push(format!(
            "1R {}",
            grouped(i128::from(risk.raw()), risk.scale())
        ));
        values.insert(
            "risk_1r".into(),
            serde_json::Value::from(super::valuation::decimal(
                i128::from(risk.raw()),
                risk.scale(),
            )),
        );
    }
    if let Some(target) = lot.memory.target_at_entry() {
        lines.push(format!("목표 {}", price_text(target)));
        values.insert("target".into(), price_value(target));
    }
    values.insert(
        "candidate".into(),
        serde_json::Value::from(lot.memory.candidate_id.as_str()),
    );
    let pin = state.pin();
    values.insert(
        "scenario".into(),
        serde_json::json!({
            "id": pin.scenario_id(),
            "revision": pin.originating_scenario_revision(),
        }),
    );
    if let Some(x) = lot.memory.entry_structure_lo {
        values.insert("x".into(), price_value(x));
    }
    if let Some(atr) = lot.memory.atr_at_entry {
        values.insert("atr".into(), price_value(atr));
    }
    let legs: Vec<serde_json::Value> = state
        .ladder()
        .rungs()
        .iter()
        .map(|rung| {
            serde_json::json!({
                "kind": rung.kind().code(),
                "price": price_value(rung.trigger_price()),
                "qty": super::valuation::decimal(
                    i128::from(rung.planned_qty().raw()),
                    rung.planned_qty().scale(),
                ),
                "status": rung.status().code(),
            })
        })
        .collect();
    if !legs.is_empty() {
        values.insert("legs".into(), serde_json::Value::Array(legs));
    }
    insert_tp_lines(&mut values, &lot.memory);
    let rule = format!("{}@{}", pin.strategy_package_id(), pin.package_version());
    note(
        work,
        lot,
        NoteKind::Entry,
        at_ns,
        rule,
        lines.join("\n"),
        values,
    );
    Ok(())
}

/// The lot's frozen TP1 / TP2 lines on a note (OVERHAUL-1103 O-28): `tp1`, `tp1_basis`, `tp2`,
/// `tp2_basis` and the `pm.tp1` state (`tp_state`) once they are drawn; nothing before.
fn insert_tp_lines(values: &mut serde_json::Map<String, serde_json::Value>, memory: &ManageMemory) {
    let Some(tp) = memory.tp_lines() else {
        return;
    };
    values.insert("tp_state".into(), serde_json::Value::from(tp.state));
    if let Some(tp1) = tp.tp1 {
        values.insert("tp1".into(), price_value(tp1));
    }
    if let Some(basis) = tp.tp1_basis {
        values.insert("tp1_basis".into(), serde_json::Value::from(basis));
    }
    if let Some(tp2) = tp.tp2 {
        values.insert("tp2".into(), price_value(tp2));
    }
    if let Some(basis) = tp.tp2_basis {
        values.insert("tp2_basis".into(), serde_json::Value::from(basis));
    }
}

/// The `EXIT` note at the lot's close: one line, the rule that sold it — the cause of the sell
/// that closed it, the entry that ended unfilled, the broker's holding restating it to none.
fn note_exit(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    fact: Option<&ExecutionFact>,
    at_ns: i64,
    bought_any: bool,
) {
    let sold_by = fact.and_then(|fact| lot.memory.exit_cause(&fact.intent_id));
    let (rule, line) = match (fact, sold_by) {
        (None, _) => (
            ReasonCode::BrokerRestated.code().to_owned(),
            "증권사 잔고에 이 종목 보유가 없어 장부를 닫음".to_owned(),
        ),
        (Some(_), _) if !bought_any => (
            ENTRY_UNFILLED.to_owned(),
            "진입 주문이 체결 없이 끝나 보유 없이 닫음".to_owned(),
        ),
        (Some(_), Some(cause)) => (
            cause.code().to_owned(),
            rule_ko(cause.code())
                .map_or_else(|| "보유 관리 규칙에 따른 청산".to_owned(), str::to_owned),
        ),
        // 2026-10-28 (item 7): a sell the lot holds no ticket of still names its cause when its
        // intent id does.
        (Some(fact), None) => match intent_cause_code(&fact.intent_id) {
            Some(code) => (
                code.to_owned(),
                rule_ko(code)
                    .map_or_else(|| "보유 관리 규칙에 따른 청산".to_owned(), str::to_owned),
            ),
            None => (
                Cause::Execution.code().to_owned(),
                "체결로 보유가 모두 정리됨".to_owned(),
            ),
        },
    };
    let mut values = serde_json::Map::new();
    if let Some(fact) = fact {
        values.insert(
            "intent".into(),
            serde_json::Value::from(fact.intent_id.as_str()),
        );
    }
    // OVERHAUL-1103 O-28: the TP1 / TP2 the lot was managed to, kept once its row is dropped.
    insert_tp_lines(&mut values, &lot.memory);
    note(
        work,
        lot,
        NoteKind::Exit,
        at_ns,
        rule,
        format!("청산 — {line}"),
        values,
    );
}

/// The `STOP_RAISE` note of a decision that raised the lot's stop from `from` to `to`, at the
/// decision's instant: the rule is its cause, the numbers its raise cited (`level` = the new
/// stop, as the desk reads it).
fn note_raise(
    work: &mut Work<'_>,
    lot: &ManagedLot,
    decision: &Decision<'_>,
    from: Option<Price>,
    to: Price,
    cited: &[NumericObservation],
) {
    let why = rule_ko(decision.cause.code()).unwrap_or("보유 관리 규칙");
    let text = match from {
        Some(from) => format!("손절 {} → {} — {why}", price_text(from), price_text(to)),
        None => format!("손절 {} — {why}", price_text(to)),
    };
    let mut values = serde_json::Map::new();
    values.insert("level".into(), price_value(to));
    if let Some(from) = from {
        values.insert("from".into(), price_value(from));
    }
    for cited in cited {
        values.entry(cited.label().to_owned()).or_insert_with(|| {
            serde_json::Value::from(super::valuation::decimal(cited.raw(), cited.scale()))
        });
    }
    note(
        work,
        lot,
        NoteKind::StopRaise,
        decision.at_ns,
        decision.cause.code().to_owned(),
        text,
        values,
    );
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
    let moves = moves_candidate(work, lot);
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

/// Whether `lot`'s fills and ends move its candidate: an unsuffixed lot (a
/// Shadow account's, in research and replay), or a lot of its market's primary
/// broker account ([`ManageRuntime::set_primary_accounts`]). Any other broker
/// account's lot (`plan::is_suffixed_lot`) never does — its fill, its rejection
/// or its unfilled end leave the candidate as the primary account's orders left
/// it (`plan/LIVE.md` LIVE-13 U4).
fn moves_candidate_of(lot: &ManagedLot, primary: &BTreeSet<String>) -> bool {
    !is_suffixed_lot(lot.lot_id.as_str(), lot.account.account_id())
        || primary.contains(lot.account.account_id())
}

fn moves_candidate(work: &Work<'_>, lot: &ManagedLot) -> bool {
    moves_candidate_of(lot, work.primary)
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
/// whose other buy orders bought too whose cost is not exact ([`blended_avg`]):
/// the broker's average is the answered order's, not the lot's, and no cost is
/// invented for the difference. A refusal says why ([`Unbooked`]) and carries the
/// allocation the answer makes, for the broker's holding to be taken in its place
/// ([`adopted_truth`], 정민님 2026-11-03).
fn reconciled_truth(
    lot: &ManagedLot,
    answer: &Answer<'_>,
) -> Result<Result<BrokerTruth, Refused>, ManageError> {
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
    // The answered buy order's cumulative in the lot's books before this answer (`None` = the
    // answer names no buy order of the lot).
    let mut answered_prior: Option<i64> = None;
    if let Some(entry) = state.entry() {
        let progress = entry.order();
        let named = entry.order_id().as_str() == key;
        if named {
            answered_prior = Some(progress.cumulative_filled().raw());
        }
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
            answered_prior = Some(progress.cumulative_filled().raw());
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
    if !orders.iter().any(|order| order.order_id.as_str() == key) {
        return Ok(Err(Refused {
            why: Unbooked::NotTheLots,
            orders: None,
        }));
    }
    let refused = |why: Unbooked,
                   orders: Vec<ReconciledOrder>|
     -> Result<Result<BrokerTruth, Refused>, ManageError> {
        Ok(Err(Refused {
            why,
            orders: Some(orders),
        }))
    };
    if prior_moved {
        return refused(Unbooked::PriorMoved, orders);
    }
    let net = if state.rebases().is_empty() {
        net
    } else {
        current_basis_net(state, &signed)?
    };
    if net < 0 {
        return refused(Unbooked::NetBelowZero, orders);
    }
    let avg_price = if bought_changed {
        let average = match average {
            Some(average) if average.raw() > 0 && average.scale() == state.avg_price().scale() => {
                average
            }
            _ => return refused(Unbooked::NoAverage, orders),
        };
        if other_bought > 0 {
            let blend = Blend {
                prior: answered_prior,
                cumulative: answered.0,
                average,
                other_bought,
                sold,
                net,
            };
            match blended_avg(lot, key, &blend)? {
                Ok(avg) => avg,
                Err(why) => return refused(why, orders),
            }
        } else {
            average
        }
    } else {
        state.avg_price()
    };
    Ok(Ok(BrokerTruth {
        qty: Qty::new(net, 0)?,
        avg_price,
        orders,
    }))
}

/// An answer the lot's books could not state ([`reconciled_truth`]).
struct Refused {
    /// Why.
    why: Unbooked,
    /// The per-order allocation the answer makes — the answered order's figures as the broker
    /// states them, every other live order's from the books; `None` when the answer names no
    /// order of the lot.
    orders: Option<Vec<ReconciledOrder>>,
}

/// Why an answer about one of the lot's orders could not be booked from its fills — each
/// `Ok(None)` the builder had (2026-11-03: every one left the lot short of, or over, the
/// broker for good).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unbooked {
    /// The answer names no order of the lot.
    NotTheLots,
    /// The order predates a capital action and its fills moved since.
    PriorMoved,
    /// The books' sells would exceed their buys.
    NetBelowZero,
    /// New bought shares without a broker average, or with one on another scale.
    NoAverage,
    /// Shares were sold before: the cost basis is no longer the buys' cost.
    SoldBefore,
    /// A capital action re-based the lot.
    Rebased,
    /// The books do not hold exactly the other orders' and the order's prior shares.
    BooksDiffer,
    /// The order's earlier shares have no exact cost (no reconciled cost, no named fills that
    /// hold exactly them).
    PriorUnpriced,
    /// The blend is not exact: a scale, fractional shares, a cost at or under zero.
    CostNotExact,
}

impl Unbooked {
    /// The lot note's reason (Korean).
    const fn ko(self) -> &'static str {
        match self {
            Unbooked::NotTheLots => "답이 이 보유분의 주문이 아님",
            Unbooked::PriorMoved => {
                "자본 변동 전에 낸 주문의 체결이 그 뒤에 움직여 지금 주식 수로 옮길 수 없음"
            }
            Unbooked::NetBelowZero => "장부의 매도 수량이 매수 수량보다 많아짐",
            Unbooked::NoAverage => "증권사 답에 주문 평균가가 없거나 가격 단위가 다름",
            Unbooked::SoldBefore => "앞서 판 주식이 있어 체결 원가를 정확히 나눌 수 없음",
            Unbooked::Rebased => "자본 변동이 있어 체결 원가를 정확히 나눌 수 없음",
            Unbooked::BooksDiffer => "장부 수량이 주문들의 체결 합과 다름",
            Unbooked::PriorUnpriced => {
                "이 주문의 앞선 체결분이 이전 대조 원가로도 체결 기록으로도 정확히 값매겨지지 않음"
            }
            Unbooked::CostNotExact => "합친 원가가 정확하지 않음",
        }
    }
}

/// The broker's holding of a lot's pair as the runner read it for the tick
/// ([`ManageRuntime::set_broker_positions`]): what [`adopted_truth`] takes when an answer
/// about the lot's own order cannot be booked from its fills.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerPosition {
    /// 보유수량: the pair's whole holding at the broker.
    pub qty: Qty,
    /// 매입금액: what the broker states that holding cost, at the lot's money scale
    /// (`BrokerBalanceFacts::holding_cost`).
    pub cost: Money,
    /// When the broker's answer was received (wall ns).
    pub observed_at_ns: i64,
    /// `None` = the holding is this lot's alone as the runner knows it: the account's one open
    /// lot of the pair, the durable ledger's only lot of it. `Some(why)` otherwise.
    pub shared: Option<String>,
}

/// What [`adopted_truth`] makes of a refused answer.
enum Adoption {
    /// The broker's holding, as the lot's broker truth.
    Truth(BrokerTruth),
    /// Not taken, and why (Korean, for the escalation).
    Refused(String),
    /// The answer names no order of the lot: nothing of the lot's to take.
    NotOurs,
}

/// 정민님 2026-11-03 ("한미사이언스 37주인게 말이 안되잖아 … 이거 증권사를 따라가야지";
/// `AGENTS.md` §2 "보유·평단·현금의 정답은 증권사 조회 값", 2026-10-25): an answer about the lot's own
/// order its fills could not book ([`Unbooked`]) is no longer dropped. **Here the books defer to
/// the broker**: when the pair's holding at the broker is the lot's alone — the account's one
/// open lot of it and the ledger's only one (`shared`), the system's lot with no person's mark
/// ([`ManageMemory::system_alone`], no person's add rung) — the lot's broker truth is the answer's
/// own per-order allocation (the order's figures as the broker states them: its rung or entry
/// settles, its reservation with it) with the broker's 보유수량 as the net and its 매입금액 over
/// it, rounded up to the lot's price scale, as the average — the balance's 매입평균가 (the order's
/// own average is the order's, not the lot's). The reducer's own-shares bound stays (LIVE-3 H1,
/// `on_reconciled`): the lot takes no more shares than its own orders account for once the
/// answer's are counted — a surplus beyond them is no order's of the lot and stays outside it,
/// escalated (`LOT_BROKER_UNADOPTED`).
///
/// Not taken (`Refused`, escalated): an order that predates a capital action and moved since
/// (its shares are of another day's basis), a holding not the lot's alone, a holding of none
/// (the broker restatement's two-answer rule closes a lot, never a refused answer), a cost on
/// another scale or at or under zero.
fn adopted_truth(
    lot: &ManagedLot,
    refused: Refused,
    position: &BrokerPosition,
) -> Result<Adoption, ManageError> {
    let Some(orders) = refused.orders else {
        return Ok(Adoption::NotOurs);
    };
    // An order of another day's basis, or books whose sells exceed their buys (safety audit F3:
    // the lot's own shares would be cut to none, closing it with the broker's shares outside
    // every stop), are never taken.
    if matches!(refused.why, Unbooked::PriorMoved | Unbooked::NetBelowZero) {
        return Ok(Adoption::Refused(refused.why.ko().to_owned()));
    }
    if let Some(why) = &position.shared {
        return Ok(Adoption::Refused(format!(
            "증권사 보유가 이 보유분만의 것이 아님({why})"
        )));
    }
    let person = !lot.memory.system_alone()
        || lot
            .state
            .ladder()
            .rungs()
            .iter()
            .any(|rung| rung.human_risk().is_some());
    if person {
        return Ok(Adoption::Refused(
            "사람의 선·주문이 걸린 보유분이라 증권사 보유를 이 보유분 것으로 볼 수 없음".to_owned(),
        ));
    }
    let state = &lot.state;
    let (qty, cost) = (position.qty, position.cost);
    if qty.scale() != 0 || qty.raw() <= 0 {
        return Ok(Adoption::Refused(format!(
            "증권사 보유 수량 {}이 따를 수 있는 수량이 아님",
            qty.raw()
        )));
    }
    if cost.scale() != state.cost_basis().scale()
        || state.avg_price().scale() != cost.scale()
        || cost.raw() <= 0
    {
        return Ok(Adoption::Refused(format!(
            "증권사 매입금액 {}(단위 {})을 장부 단위 {}로 읽을 수 없음",
            cost.raw(),
            cost.scale(),
            state.cost_basis().scale()
        )));
    }
    let average = cost
        .raw()
        .checked_add(qty.raw() - 1)
        .ok_or(DomainError::NumericOverflow)?
        / qty.raw();
    Ok(Adoption::Truth(BrokerTruth {
        qty,
        avg_price: Price::new(average, cost.scale())?,
        orders,
    }))
}

/// `raw` at `scale` as the desk writes an amount: thousands grouped for whole units, the
/// decimals otherwise.
fn ko_amount(raw: i64, scale: u8) -> String {
    if scale == 0 {
        let digits = raw.unsigned_abs().to_string();
        let mut grouped = String::new();
        for (index, digit) in digits.chars().enumerate() {
            if index > 0 && (digits.len() - index).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(digit);
        }
        return if raw < 0 {
            format!("-{grouped}")
        } else {
            grouped
        };
    }
    let unit = 10_i64.pow(u32::from(scale));
    format!(
        "{}{}.{:0width$}",
        if raw < 0 { "-" } else { "" },
        (raw / unit).unsigned_abs(),
        (raw % unit).unsigned_abs(),
        width = usize::from(scale)
    )
}

/// The answered buy order's figures [`blended_avg`] reads.
struct Blend {
    /// The order's cumulative in the lot's books before the answer.
    prior: Option<i64>,
    /// The order's cumulative the answer states.
    cumulative: Qty,
    /// The broker's average fill price of the order (all its `cumulative` shares).
    average: Price,
    /// The shares the lot's other buy orders bought.
    other_bought: i64,
    /// The shares the lot's sells sold.
    sold: i64,
    /// The lot's net after the answer.
    net: i64,
}

/// The lot's average once the answered buy order's new shares join its other buys'
/// (2026-10-23, KR-PAPER-1 215200: a ladder leg's 2 shares, reported by the broker's
/// daily-order row without fill identity, were refused here while the execution lots booked
/// them — the lot stayed at 182 of the broker's 184, its rung `CANCEL_PENDING`, and the lot
/// was held as a suspected capital action). The cost is the lot's books' cost of its other
/// orders (its cost basis less the answered order's priced shares) plus the answered order's
/// broker cost, `cumulative × average`; the average is that over the net, rounded up like
/// every lot's displayed average. Refused ([`Unbooked`]) unless that cost is exact: nothing
/// sold and no capital action (the cost basis is then the buys' cost), the books holding exactly the
/// other orders' and the answered order's prior shares, and those prior shares priced — none
/// yet, the cost the order's last applied reconciliation recorded for exactly them, or else
/// the named fills of the order that hold exactly them (2026-11-03, KR-PAPER-1 008930: a
/// leg's 22 shares came as named fills, the other 139 of its 161 by the daily-order row; the
/// prior 22 had no reconciled cost, the answer was refused, and the broker's 176 shares were
/// restated down to the lot's 37 — 139 bought shares outside every stop).
fn blended_avg(
    lot: &ManagedLot,
    key: &str,
    blend: &Blend,
) -> Result<Result<Price, Unbooked>, ManageError> {
    let state = &lot.state;
    let Some(prior) = blend.prior else {
        return Ok(Err(Unbooked::CostNotExact));
    };
    let cost_basis = state.cost_basis();
    if blend.sold != 0 {
        return Ok(Err(Unbooked::SoldBefore));
    }
    if !state.rebases().is_empty() {
        return Ok(Err(Unbooked::Rebased));
    }
    if blend.net <= 0
        || blend.cumulative.scale() != 0
        || state.qty().scale() != 0
        || cost_basis.scale() != blend.average.scale()
    {
        return Ok(Err(Unbooked::CostNotExact));
    }
    let held_expected = blend
        .other_bought
        .checked_add(prior)
        .ok_or(DomainError::NumericOverflow)?;
    if state.qty().raw() != held_expected {
        return Ok(Err(Unbooked::BooksDiffer));
    }
    let prior_cost = if prior == 0 {
        0
    } else {
        match lot
            .memory
            .buys
            .get(key)
            .and_then(|track| track.reconciled_cost.as_ref())
        {
            Some(priced) if priced.cumulative == prior => priced.cost,
            _ => match named_buy_cost(state, key, cost_basis.scale())? {
                Some((qty, cost)) if qty == prior => cost,
                _ => return Ok(Err(Unbooked::PriorUnpriced)),
            },
        }
    };
    let order_cost = blend
        .cumulative
        .raw()
        .checked_mul(blend.average.raw())
        .ok_or(DomainError::NumericOverflow)?;
    let cost = cost_basis
        .raw()
        .checked_sub(prior_cost)
        .and_then(|other| other.checked_add(order_cost))
        .ok_or(DomainError::NumericOverflow)?;
    if cost <= 0 {
        return Ok(Err(Unbooked::CostNotExact));
    }
    let avg = cost
        .checked_add(blend.net - 1)
        .ok_or(DomainError::NumericOverflow)?
        / blend.net;
    Ok(Ok(Price::new(avg, blend.average.scale())?))
}

/// `(Σ qty, Σ qty × price)` over the lot's applied BUY fills that name order `key` — the
/// books' cost of those shares (a fill's cost in the cost basis is its `qty × price`); `None`
/// when one of them is stated on another price scale or in fractional shares.
fn named_buy_cost(
    state: &PositionState,
    key: &str,
    scale: u8,
) -> Result<Option<(i64, i64)>, ManageError> {
    let ledger = state.fills();
    let (mut qty, mut cost) = (0_i64, 0_i64);
    for id in ledger.ids() {
        let Some(facts) = ledger.get(id) else {
            continue;
        };
        if facts.side() != Side::Buy || facts.order_id().map(OrderId::as_str) != Some(key) {
            continue;
        }
        if facts.price().scale() != scale || facts.qty().scale() != 0 {
            return Ok(None);
        }
        let shares = facts.qty().raw();
        let priced = shares
            .checked_mul(facts.price().raw())
            .ok_or(DomainError::NumericOverflow)?;
        qty = qty
            .checked_add(shares)
            .ok_or(DomainError::NumericOverflow)?;
        cost = cost
            .checked_add(priced)
            .ok_or(DomainError::NumericOverflow)?;
    }
    Ok(Some((qty, cost)))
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

/// How many distinct guarded broker answers in a row may state a system lot's pair at other
/// than the lot's shares before `LOT_BROKER_QTY_DIVERGED` is escalated (정민님 2026-11-03): one
/// more than the two distinct answers the books themselves take to restate a shortfall
/// (LIVE-3b, `confirm`) — by the third, adoption ([`adopted_truth`], at the first answer of a
/// stuck lot) and the restatement have each had their answer, and what is left is a mismatch
/// none of them will close. Each answer is guarded (no fill since, every order confirmed), so a
/// fill in flight never counts. The run must also span [`DIVERGED_SPAN_NS`].
pub const DIVERGED_ANSWERS: u32 = 3;

/// How long the run of [`DIVERGED_ANSWERS`] must span, from its first answer's instant to the
/// last's: execd renews its balance answer every few seconds, and a shortfall is restated only
/// by a second answer at least ten seconds after the first (LIVE-3b `CONFIRM_AFTER_NS`) — a
/// minute of answers holds several such chances, so what still differs then is no lag.
pub const DIVERGED_SPAN_NS: i64 = 60 * 1_000_000_000;
/// The share ratios a gap is compared with (LIVE-12 3b): `n:1` and `1:n` to 100, and
/// any `p:q` with both terms at most 10 — the shapes of real splits and consolidations.
const SPLIT_SHAPE_TOLERANCE: f64 = 0.02;
/// A move closer to 1 than this is never read as a split's shape.
const SPLIT_SHAPE_MIN_MOVE: f64 = 0.2;

/// Why adds stay blocked while a capital action is unresolved (`AccountGates::add_blocks`).
pub const CORPORATE_ACTION_UNRESOLVED: &str = "CORPORATE_ACTION_UNRESOLVED";

/// A present price re-based by `opt`, an absent one kept absent; `None` when it cannot be
/// priced ([`ManageMemory::rebased`]).
fn rebased_option(
    price: Option<Price>,
    opt: &dyn Fn(Price) -> Option<Price>,
) -> Option<Option<Price>> {
    match price {
        Some(price) => opt(price).map(Some),
        None => Some(None),
    }
}

/// A band re-based by `opt`; `None` when an edge cannot be priced.
fn rebased_band(band: &ZoneBand, opt: &dyn Fn(Price) -> Option<Price>) -> Option<ZoneBand> {
    Some(ZoneBand {
        lo: opt(band.lo)?,
        hi: opt(band.hi)?,
        ..band.clone()
    })
}

/// A present band re-based, an absent one kept absent.
fn rebased_band_option(
    band: Option<&ZoneBand>,
    opt: &dyn Fn(Price) -> Option<Price>,
) -> Option<Option<ZoneBand>> {
    match band {
        Some(band) => rebased_band(band, opt).map(Some),
        None => Some(None),
    }
}

/// The zone machine's memory re-based: its bands, its cushion (raw at `scale`) and a waiting
/// holding revision's `E′` / `X′`; `None` when one of them cannot be priced.
fn rebased_zone(
    zone: &ZoneMemory,
    opt: &dyn Fn(Price) -> Option<Price>,
    scale: u8,
) -> Option<ZoneMemory> {
    let cushion = Price::new(zone.cushion, scale).ok().and_then(opt)?.raw();
    let revise = match &zone.revise {
        Some(revise) => Some(ZoneRevise {
            entry: opt(revise.entry)?,
            x: opt(revise.x)?,
            ..revise.clone()
        }),
        None => None,
    };
    Some(ZoneMemory {
        cushion,
        watch: rebased_band_option(zone.watch.as_ref(), opt)?,
        broken: rebased_band_option(zone.broken.as_ref(), opt)?,
        last: rebased_band_option(zone.last.as_ref(), opt)?,
        revise,
        ..zone.clone()
    })
}

/// The core invalidation's memory re-based: its level, its frozen entry bar low and gap
/// midpoint, each held mark's raise; `None` when one cannot be priced.
fn rebased_invalid(
    invalid: &InvalidMemory,
    opt: &dyn Fn(Price) -> Option<Price>,
) -> Option<InvalidMemory> {
    let mut held = invalid.held.clone();
    for mark in &mut held {
        mark.raise_to = rebased_option(mark.raise_to, opt)?;
    }
    Some(InvalidMemory {
        level: opt(invalid.level)?,
        entry_bar_low: rebased_option(invalid.entry_bar_low, opt)?,
        gap_mid: rebased_option(invalid.gap_mid, opt)?,
        held,
    })
}

/// A PB-BRK lot's breakout re-based: its pivot and its breakout bar's low.
fn rebased_breakout(
    mark: BreakoutMark,
    opt: &dyn Fn(Price) -> Option<Price>,
) -> Option<BreakoutMark> {
    let bar = match mark.bar {
        Some(BreakoutBar::Found { low, end_ns }) => Some(BreakoutBar::Found {
            low: opt(low)?,
            end_ns,
        }),
        other => other,
    };
    Some(BreakoutMark {
        pivot: opt(mark.pivot)?,
        bar,
    })
}

impl ManageMemory {
    /// When this session's prices were first suspected of a capital action the lot has
    /// not taken (LIVE-12 3b); `None` = not suspected.
    pub const fn ca_suspect_since(&self) -> Option<i64> {
        self.ca_suspect_since
    }

    /// Every price this memory holds, moved onto a capital action's basis: `step` is
    /// the share factor of a new action or a correction's new / old
    /// (`PositionState::price_step_from`), a price becoming `price / step`; `scale` the lot's
    /// price scale (the zone's cushion is raw at it). The judgment memories — the zone's bands and
    /// cushion, the core invalidation's levels, the breakout's pivot and bar low, PB-MOM's frozen
    /// day low, the protected zone, the TP lines, a person's take-profit line — move the same way;
    /// one that cannot be priced on the new basis is dropped and named in the second value (the
    /// caller records it), never an error that would freeze the lot's protective exit.
    fn rebased(
        &self,
        step: stock_position::QtyFactor,
        scale: u8,
    ) -> Result<(ManageMemory, Vec<&'static str>), ManageError> {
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
        memory.scenario_x = some(self.scenario_x)?;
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
        // The judgment memories (doc): each moved whole, or dropped and named.
        let opt = |price: Price| {
            step.price(price, stock_domain::numeric::RoundMode::Nearest)
                .ok()
        };
        let mut dropped = Vec::new();
        if let Some(zone) = &self.zone {
            memory.zone = rebased_zone(zone, &opt, scale);
            if memory.zone.is_none() {
                dropped.push("zone");
            }
        }
        if let Some(invalid) = &self.invalid {
            memory.invalid = rebased_invalid(invalid, &opt);
            if memory.invalid.is_none() {
                dropped.push("invalid");
            }
        }
        if let Some(mark) = self.breakout {
            memory.breakout = rebased_breakout(mark, &opt);
            if memory.breakout.is_none() {
                dropped.push("breakout");
            }
        }
        if let Some(low) = self.mom_day_low {
            memory.mom_day_low = opt(low);
            if memory.mom_day_low.is_none() {
                dropped.push("mom_day_low");
            }
        }
        // FLOW-1018 §1-6 / §1-7: the protected zone and the TP lines, as the reducer re-bases the
        // TP1 guard's line — never a TP2 order at the old price.
        if let Some(zone) = &self.protected_zone {
            memory.protected_zone = opt(zone.lo)
                .zip(opt(zone.hi))
                .map(|(lo, hi)| ProtectedZone {
                    lo,
                    hi,
                    ..zone.clone()
                });
            if memory.protected_zone.is_none() {
                dropped.push("protected_zone");
            }
        }
        if let Some(tp) = &self.tp {
            memory.tp = rebased_option(tp.tp1, &opt)
                .zip(rebased_option(tp.tp2, &opt))
                .map(|(tp1, tp2)| TpMemory {
                    tp1,
                    tp2,
                    ..tp.clone()
                });
            if memory.tp.is_none() {
                dropped.push("tp");
            }
        }
        if let Some(tp) = &self.human_tp {
            memory.human_tp = opt(tp.line).map(|line| HumanTp { line, ..tp.clone() });
            if memory.human_tp.is_none() {
                dropped.push("human_tp");
            }
        }
        // Owner ticket design 2026-10-19: a person's ticket lines — their prices moved as every
        // price here, their shares by the action's factor (the lines then fit the lot's shares,
        // `stop_lines_in_force`) — or dropped and named: the lot's stop holds every share.
        if let Some(ticket) = &self.ticket {
            let moved = |line: &TicketLine| -> Option<TicketLine> {
                let (kept, _) = step.shares(line.qty.raw()).ok()?;
                Some(TicketLine {
                    price: opt(line.price)?,
                    qty: Qty::new(kept, line.qty.scale()).ok()?,
                })
            };
            let mut stops: Option<Vec<TicketLine>> = ticket.stops.iter().map(moved).collect();
            // Lead int75 C: the shares each line's flooring lost go to the highest line — the more
            // protective side — never the lowest (`stop_lines_in_force` fits the rest).
            if let Some(lines) = stops.as_mut() {
                let sum = |lines: &[TicketLine]| {
                    lines
                        .iter()
                        .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()))
                };
                let after = sum(lines);
                if let Ok((target, _)) = step.shares(sum(&ticket.stops))
                    && target > after
                    && let Some(first) = lines.first_mut()
                    && let Ok(qty) = Qty::new(
                        first.qty.raw().saturating_add(target - after),
                        first.qty.scale(),
                    )
                {
                    first.qty = qty;
                }
            }
            let tps: Option<Vec<TicketLine>> = ticket.tps.iter().map(moved).collect();
            let invalidation = match ticket.invalidation {
                Some(line) => opt(line).map(Some),
                None => Some(None),
            };
            memory.ticket = match (stops, tps, invalidation) {
                (Some(stops), Some(tps), Some(invalidation)) => Some(TicketLines {
                    stops,
                    tps,
                    invalidation,
                    legs: ticket.legs.clone(),
                    ended: ticket.ended.clone(),
                }),
                _ => None,
            };
            if memory.ticket.is_none() {
                dropped.push("ticket");
            }
        }
        // FLOW-1018 §1-7 '프로필' (G2 safety audit 2 MED 2): the strong band's episode, floor and
        // passed lows, the surge's prices, the rebuy watch's — moved, or dropped and named.
        // G2 safety audit 2 LOW ②: what cannot be carried loses its prices, never its once-a-lot
        // marks (a half or a third taken is not taken again).
        if let Some(band) = &self.band {
            memory.band = band.rebased(&opt);
            if memory.band.is_none() {
                memory.band = Some(band.latches_only());
                dropped.push("band");
            }
        }
        if let Some(surge) = &self.day_surge {
            memory.day_surge = surge.rebased(&opt);
            if memory.day_surge.is_none() {
                memory.day_surge = Some(profile::SurgeMemory {
                    basis_lost: true,
                    ..surge.clone()
                });
                dropped.push("day_surge");
            }
        }
        if let Some(climax) = &self.day_climax {
            memory.day_climax = climax.rebased(&opt);
            if memory.day_climax.is_none() {
                dropped.push("day_climax");
            }
        }
        if let Some(rebuy) = &self.rebuy {
            memory.rebuy = rebuy.rebased(&opt);
            if memory.rebuy.is_none() {
                dropped.push("rebuy");
            }
        }
        Ok((memory, dropped))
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
        // G2 safety audit 2 MED residual (lead 10-18): a closed lot's rebuy watch is carried across
        // the actions too (`profile::rebuy_across_actions`) — its exit's price, support, floor.
        let watched: Vec<String> = self
            .book
            .lots
            .values()
            .filter(|lot| {
                lot.state.phase().is_terminal()
                    && lot.memory.rebuy.as_ref().is_some_and(|watch| {
                        profile::watch_open_on(watch, lot.market(), at.decision_at_ns())
                    })
                    && facts.contains_key(&(
                        lot.account.account_id().to_owned(),
                        lot.instrument().to_owned(),
                    ))
            })
            .map(|lot| lot.position_id.clone())
            .collect();
        let now = at.decision_at_ns();
        let mut blocks = BTreeMap::new();
        let batch = self.run(seq, Some(at.decision_at_ns()), |work| {
            for id in &watched {
                let mut lot = work.take(id)?;
                let key = (
                    lot.account.account_id().to_owned(),
                    lot.instrument().to_owned(),
                );
                if let Some(actions) = facts[&key].actions.as_ref() {
                    profile::rebuy_across_actions(work, &mut lot, actions, now);
                }
                work.put(lot);
            }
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
        let scale = trial.state.avg_price().scale();
        let line_before = trial.memory.human_tp.as_ref().map(|tp| tp.line);
        let (memory, dropped) = trial.memory.rebased(step, scale)?;
        trial.memory = memory;
        // G2 safety recheck MED (lead 10-18): the rebuy watch notes the action it was moved
        // by, so the closed lot's carry never applies it again (`profile::carry_watch`).
        if let Some(watch) = trial.memory.rebuy.as_mut() {
            let boundary =
                crate::execution::share_actions::midnight_of(lot.market(), ex).map(|(_, at)| at);
            profile::note_watch_action(watch, (action_id, revision), factor, boundary);
        }
        // A person's take-profit line is their command's value: the person is told where it
        // moved (or that it could not be moved and is gone).
        if let Some(before) = line_before {
            let after = trial.memory.human_tp.as_ref().map(|tp| tp.line);
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: Cause::HumanTp,
                code: "HUMAN_TP_REBASED".to_owned(),
                detail: Some(match after {
                    Some(after) => format!(
                        "{action_id}: the take-profit line {} moved to {} on the new basis",
                        before.raw(),
                        after.raw()
                    ),
                    None => format!(
                        "{action_id}: the take-profit line {} could not be priced on the new \
                         basis and is gone",
                        before.raw()
                    ),
                }),
                intent_id: None,
            });
        }
        if !dropped.is_empty() {
            work.output(ManageOutput::Recorded {
                position_id: lot.position_id.clone(),
                cause: Cause::Lattice,
                code: "PM_REBASE_MEMORY_DROPPED".to_owned(),
                detail: Some(format!(
                    "{action_id}: not priced on the new basis, dropped: {}",
                    dropped.join(", ")
                )),
                intent_id: None,
            });
        }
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
/// * the broker's holding, observed since the session began, is the lot's shares moved
///   by a split's shape ([`holding_shape`]) and the price does not contradict that
///   split ([`price_contradicts`]) — any other mismatch is the lot's books, never a
///   reason to hold its stop (11-03, 008930);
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
    // A holding change reads as a capital action only in a split's shape and with a price
    // that moved by it (11-03, 008930: 176 vs the lot's 37 — shares the lot failed to book —
    // held every stop decision from 10-30 to 11-02).
    if let Some((broker, _)) = fresh
        && broker > 0
        && held > 0
        && broker != held
        && let Some((num, den)) = holding_shape(held, broker)
        && !price_contradicts(watch, price, den as f64 / num as f64)
    {
        lot.memory.ca_suspect_since.get_or_insert(now);
        return Some(format!(
            "the broker holds {broker} of the lot's {held} shares since the session began — a {num}:{den} capital action the lot has not taken"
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

/// Whether `price` contradicts a capital action that moves the price by `expected` (old
/// shares per new): the prior close is of the previous session and the print is nearer
/// that close than the close moved by `expected` (in log terms). `false` when the prior
/// close cannot be judged against — the holding's shape alone then holds the lot.
fn price_contradicts(watch: &CorporateWatch, price: Price, expected: f64) -> bool {
    if watch.previous_session != Some(watch.prior_session)
        || price.scale() != watch.prior_close.scale()
        || watch.prior_close.raw() <= 0
        || price.raw() <= 0
        || !expected.is_finite()
        || expected <= 0.0
    {
        return false;
    }
    let moved = price.raw() as f64 / watch.prior_close.raw() as f64;
    (moved / expected).ln().abs() >= moved.ln().abs()
}

/// The share ratio `num:den` (new shares per old) whose price move `ratio` (print /
/// prior close) is within [`SPLIT_SHAPE_TOLERANCE`], if any — `n:1` and `1:n` to 100,
/// and `p:q` with both terms at most 10; never a move under [`SPLIT_SHAPE_MIN_MOVE`].
fn split_shape(ratio: f64) -> Option<(i64, i64)> {
    if !ratio.is_finite() || ratio <= 0.0 || (ratio - 1.0).abs() < SPLIT_SHAPE_MIN_MOVE {
        return None;
    }
    split_shapes().into_iter().find(|(num, den)| {
        // `num` new shares for `den` old: the price moves by den / num.
        let expected = *den as f64 / *num as f64;
        ((ratio - expected) / expected).abs() <= SPLIT_SHAPE_TOLERANCE
    })
}

/// The share ratio `num:den` (new shares per old) that turns `held` shares into exactly
/// `broker` — `floor(held × num / den)`, a fraction paid out in cash — among
/// [`split_shapes`] moving the price by at least [`SPLIT_SHAPE_MIN_MOVE`], if any.
fn holding_shape(held: i64, broker: i64) -> Option<(i64, i64)> {
    if held <= 0 || broker <= 0 {
        return None;
    }
    split_shapes().into_iter().find(|(num, den)| {
        let move_ = *den as f64 / *num as f64;
        (move_ - 1.0).abs() >= SPLIT_SHAPE_MIN_MOVE
            && held
                .checked_mul(*num)
                .is_some_and(|scaled| scaled / den == broker)
    })
}

/// The shapes of real splits and consolidations: `n:1` and `1:n` to 100, and `p:q` with
/// both terms at most 10 (coprime, `p ≠ q`).
fn split_shapes() -> Vec<(i64, i64)> {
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
    shapes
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
/// session, describing an instant at or before `now` and knowable by then (a held lot's and a
/// scanned candidate's alike).
pub(super) fn session_activity<'v>(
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

// ── marks ────────────────────────────────────────────────────────────────────

/// The order session of an extended observation's kind (`extended_tape`'s names are the
/// sessions' codes); `None` for a kind no extended session spells.
pub(crate) fn ext_session_of(kind: &str) -> Option<OrderSession> {
    OrderSession::ALL
        .into_iter()
        .find(|session| !session.is_regular() && session.code() == kind)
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
/// What a live account's declared caps leave an add ([`live_add_room`]).
enum LiveRoom {
    /// No caps, or the add fits them.
    Fits,
    /// The add goes for these shares, held to the cap named (`live_cap_order`,
    /// `live_cap_daily`, `live_cap_ladder`).
    Clip { shares: i64, binding: &'static str },
    /// Less than one share: the cap's code (`LIVE_ORDER_NOTIONAL_CAP`, `LIVE_DAILY_NEW_RISK_CAP`)
    /// and what exactly (`<CODE>: …`).
    Short {
        /// The cap's code.
        code: &'static str,
        /// What exactly.
        detail: String,
    },
}

/// What a live account's declared caps ([`AccountGates::live_caps`], `STAGE-BOUNDARIES.md`
/// §9-1, lead 6e 10-14) leave an add of `qty` at `limit` — the venue's measure
/// (`execution::live_caps::notional`), so no add is burned on the venue's refusal: its shares
/// floored to the per-order cap and to the day's room the instant's earlier adds left
/// (`spent`). A planned ladder leg of a `NON_INCREASING` plan is held, besides, to the
/// smallest order an earlier leg of its generation was sent for: a leg a cap clipped clips
/// the legs after it rather than letting a deeper leg buy more. Any other account's add
/// fits.
fn live_add_room(
    account: &AccountGates,
    lot: &ManagedLot,
    planned: Option<usize>,
    spent: i128,
    qty: Qty,
    limit: Price,
) -> Result<LiveRoom, ManageError> {
    let Some(caps) = &account.live_caps else {
        return Ok(LiveRoom::Fits);
    };
    let scale = account.money_scale;
    let per_share = crate::execution::live_caps::notional(limit, Qty::new(1, 0)?, scale)
        .filter(|per_share| *per_share > 0)
        .ok_or(ManageError::Internal("a live add's limit has no notional"))?;
    let per_order = i128::from(caps.per_order.raw());
    let room = i128::from(caps.daily_left.raw())
        .saturating_sub(spent)
        .max(0);
    let (by_order, by_day) = (per_order.max(0) / per_share, room / per_share);
    if by_order.min(by_day) < 1 {
        let (code, what, left) = if by_order < 1 {
            ("LIVE_ORDER_NOTIONAL_CAP", "per-order cap", per_order)
        } else {
            ("LIVE_DAILY_NEW_RISK_CAP", "daily new-risk cap", room)
        };
        return Ok(LiveRoom::Short {
            code,
            detail: format!(
                "{code}: the account's {what} leaves {left} (raw, money scale {scale}), below one \
                 share at {}",
                limit.raw()
            ),
        });
    }
    let ladder = lot.state.ladder();
    let by_ladder = planned
        .and_then(|index| {
            let rung = ladder.rung(index)?;
            if rung.kind() != RungKind::Ladder
                || ladder.quantities() != LadderQuantities::NonIncreasing
            {
                return None;
            }
            ladder.rungs()[..index]
                .iter()
                .filter(|earlier| {
                    earlier.kind() == RungKind::Ladder && earlier.generation() == rung.generation()
                })
                .filter_map(|earlier| earlier.order())
                .map(|order| i128::from(order.submitted_qty().raw()))
                .min()
        })
        .unwrap_or(i128::MAX);
    let fits = by_order.min(by_day).min(by_ladder);
    if fits >= i128::from(qty.raw()) {
        return Ok(LiveRoom::Fits);
    }
    let binding = if by_ladder < by_order.min(by_day) {
        "live_cap_ladder"
    } else if by_order <= by_day {
        "live_cap_order"
    } else {
        "live_cap_daily"
    };
    Ok(LiveRoom::Clip {
        shares: i64::try_from(fits).map_err(|_| DomainError::NumericOverflow)?,
        binding,
    })
}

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
    /// §9-3: a person's add (`HumanAddRequested`, lead 6e 10-15) — their shares, never cut.
    Human {
        /// The new rung's id.
        rung: RungId,
        /// The limit: the person's, or a market buy's ceiling.
        limit: Price,
        /// Shares.
        qty: Qty,
    },
    /// FLOW-1018 §1-5 rule 4: the absorption add (`AbsorbAddRequested`) — the reducer's own block.
    Absorb {
        /// The new rung's id.
        rung: RungId,
        /// The limit: the decision price.
        limit: Price,
        /// Shares.
        qty: Qty,
        /// What it answers.
        grant: stock_position::AbsorbGrant,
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
#[allow(clippy::too_many_arguments)]
fn emit_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
    request: AddRequest,
    prefix: AddPrefix<'_>,
    intent_id: String,
    evidence: Vec<NumericObservation>,
    terms: OrderTerms,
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
    // The plan reservation (owner 2026-10-22): a planned rung of a lot whose plan the account's
    // cash does not hold is not placed — nothing is sold to fund it — and a funded one is placed
    // against the cash its own claim holds (`own_claim`, given back to `free` below).
    let mut own_claim: i64 = 0;
    if let AddRequest::Planned(index) = &request
        && let Some(Some(line)) = work.reserve_of(lot)
    {
        if !line.funded {
            let why = line.why.unwrap_or(PLAN_UNFUNDED);
            return Ok(Added::Held(
                HoldReason::CashShort,
                Some(format!(
                    "{why}: the lot's plan of {} is not held by the account's cash; its planned \
                     rungs are not placed",
                    line.claim
                )),
                HoldEvidence {
                    intent_id: Some(intent_id),
                    ..HoldEvidence::default()
                },
            ));
        }
        // A rung the claim did not hold is judged against the free cash alone.
        own_claim = lot
            .state
            .ladder()
            .rung(*index)
            .filter(|rung| line.holds(rung))
            .map_or(0, rung_claim);
    }
    let ordering = work.key(
        PriorityClass::Execution,
        decision.source_seq,
        format!("add:{intent_id}"),
    )?;
    let order_id = OrderId::new(intent_id.clone())?;
    let planned_index = match &request {
        AddRequest::Planned(index) => Some(*index),
        AddRequest::Pyramid { .. } | AddRequest::Human { .. } | AddRequest::Absorb { .. } => None,
    };
    // A person's add: their shares at their limit, never cut (§9-3, lead 6e 10-15).
    let human = match &request {
        AddRequest::Human { limit, qty, .. } => Some((*qty, *limit)),
        AddRequest::Planned(_) | AddRequest::Pyramid { .. } | AddRequest::Absorb { .. } => None,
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
        AddRequest::Human { rung, limit, qty } => PositionEvent::HumanAddRequested {
            ordering,
            rung_id: rung,
            limit,
            qty,
            order_id,
        },
        AddRequest::Absorb {
            rung,
            limit,
            qty,
            grant,
        } => PositionEvent::AbsorbAddRequested {
            ordering,
            rung_id: rung,
            limit,
            qty,
            order_id,
            grant,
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
                error: None,
            },
        ));
    }
    // The pair's other lots (8th audit part B LOW, lead 6e 10-15): a machine add — a pyramid or a
    // planned leg — buys above each one's stop and never beside one's armed breach, as a person's
    // add and entry do (`pair_buy_refusal_of`); a person's lot beside the machine's included.
    // Held `ADD_REFUSED` with that lot's code, the books untouched, judged again on the next
    // call. A person's add was judged so before it got here (`human_add`).
    if human.is_none()
        && let Some((code, detail)) = work.pair_buy_refusal(lot, limit)
    {
        return Ok(Added::Held(
            HoldReason::AddRefused,
            Some(format!("{code}: {detail}")),
            HoldEvidence {
                leg: Some(rung.to_string()),
                intent_id: Some(intent_id),
                amounts: Vec::new(),
                error: None,
            },
        ));
    }
    // §9-1 (lead 6e 10-14): a live account's add held to its declared caps ([`live_add_room`]).
    // A clip goes for fewer shares through the reducer's own ceiling (`max_qty`; a pyramid's
    // shares were held to them when it was sized, `pyramid_add`), recorded; under one share
    // the add is held `ADD_REFUSED` with the cap's code and the lot is not touched.
    let live_spent = work
        .live_spent
        .get(lot.account.account_id())
        .copied()
        .unwrap_or(0);
    let (transition, qty, limit, rung, evidence) =
        match live_add_room(account, lot, planned_index, live_spent, qty, limit)? {
            LiveRoom::Fits => (transition, qty, limit, rung, evidence),
            LiveRoom::Short { code, detail } => {
                return Ok(Added::Held(
                    HoldReason::AddRefused,
                    Some(detail),
                    HoldEvidence {
                        leg: Some(rung.to_string()),
                        intent_id: Some(intent_id),
                        amounts: Vec::new(),
                        error: Some(code),
                    },
                ));
            }
            LiveRoom::Clip { shares, binding } if human.is_some() => {
                return Ok(Added::Held(
                    HoldReason::AddRefused,
                    Some(format!(
                        "{binding}: the account's live cap leaves {shares} of the shares asked; a \
                         person's add is never cut"
                    )),
                    HoldEvidence {
                        leg: Some(rung.to_string()),
                        intent_id: Some(intent_id),
                        amounts: Vec::new(),
                        error: None,
                    },
                ));
            }
            LiveRoom::Clip { shares, binding } => {
                let capped = Qty::new(shares, 0)?;
                let event = match planned_index {
                    Some(index) => PositionEvent::AddRequested {
                        ordering: retry.0.clone(),
                        tranche_idx: index,
                        order_id: retry.1.clone(),
                        max_qty: Some(capped),
                    },
                    None => PositionEvent::PyramidRequested {
                        ordering: retry.0.clone(),
                        rung_id: rung.clone(),
                        limit,
                        qty: capped,
                        order_id: retry.1.clone(),
                    },
                };
                let next = match reduce_position(&lot.state, &event, &context, &HoldPolicy) {
                    Ok(next) => next,
                    Err(error) => {
                        return Ok(Added::Held(
                            HoldReason::AddRefused,
                            Some(error.to_string()),
                            HoldEvidence {
                                leg: Some(rung.to_string()),
                                intent_id: Some(intent_id),
                                amounts: Vec::new(),
                                error: None,
                            },
                        ));
                    }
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
                        "a live-capped add emitted no LIMIT BUY",
                    ));
                };
                let mut evidence = evidence;
                evidence.push(observation("live_cap_clipped_from_qty", qty)?);
                evidence.push(observation(binding, Fixed::new(1, 0)?)?);
                (next, sent, sent_limit, sent_rung, evidence)
            }
        };
    let notional = i128::from(qty.raw()) * i128::from(limit.raw());
    let fee = buy_fee_budget(notional, i128::from(qty.raw()), rate);
    let amount = notional + fee;
    let spent = work
        .cash_spent
        .get(lot.account.account_id())
        .copied()
        .unwrap_or(0);
    let free = i128::from(cash.raw()) - i128::from(spent) + i128::from(own_claim);
    // A planned leg (or main entry) short of cash goes for the whole shares the cash pays
    // (`AddRequested.max_qty` — the reducer only lowers its size) and is then done, noted
    // `ladder_leg_cash_short` (STR-31 v1.15-b rule 3 for a ladder profile's; FIX-1025 C5, D6,
    // 정민님 O3 10-25 "돈이 모자라면 살 수 있는 만큼": every plan's).
    let capped = match (amount > free, planned_index) {
        (true, Some(index)) => {
            affordable_shares(free, i128::from(limit.raw()), i128::from(qty.raw()), rate)
                .map(|shares| (index, shares))
        }
        _ => None,
    };
    let (transition, qty, limit, rung, notional, fee, amount, evidence) = match capped {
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
                error: None,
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
    // A person's add carries the popup's amount confirmation (§9-3 confirmHighValueOrder).
    let intent = if terms.high_value {
        intent.with_high_value_confirmed()
    } else {
        intent
    };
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
        tif: terms.tif,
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
    // A funded rung's claim was held out of the free cash: its order takes the claim's cash
    // first, the rest from the free cash (plan reservation, owner 2026-10-22).
    *work
        .cash_spent
        .entry(lot.account.account_id().to_owned())
        .or_insert(0) += amount.saturating_sub(own_claim);
    if account.live_caps.is_some() {
        let live = crate::execution::live_caps::notional(limit, qty, account.money_scale)
            .unwrap_or(notional);
        *work
            .live_spent
            .entry(lot.account.account_id().to_owned())
            .or_insert(0) += live;
    }
    if let Some(pm) = pm {
        work.link(&lot.account, pm);
    }
    work.link(&lot.account, order);
    // §9-5: the buy's frame, from the live link's room (gate g4l, or a person's add's wait in
    // `human_add`, held it when none was left).
    work.take_live_frame(&lot.account);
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
        // Plan reservation (owner 2026-10-22): a funded rung written off frees its claim now.
        work.release_claim(lot, index);
        reduce(
            lot,
            &PositionEvent::RungDiscarded {
                ordering,
                tranche_idx: index,
            },
            Quality::Healthy,
            &HoldPolicy,
        )?;
        // Owner ticket design 2026-10-19: a person's planned leg written off keeps why (the
        // desk's leg state, `TicketLines::ended`).
        if let Some(ticket) = lot.memory.ticket.as_mut()
            && ticket.legs.contains_key(rung.id().as_str())
        {
            ticket
                .ended
                .insert(rung.id().to_string(), decision.cause.code().to_owned());
        }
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
    trigger: Option<String>,
    /// FLOW-1018 §1-5 rule 4: the absorption add's grant — the add goes as
    /// `AbsorbAddRequested`, the reducer's own block; `None` for every other add.
    absorb: Option<stock_position::AbsorbGrant>,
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

/// Whether an add is held to the instrument's notional cap (`pyramid_size`).
#[derive(Clone, Copy, Debug)]
enum AddCap {
    /// 불타기 — an add bought in profit, over the average (⑥.5, §7-1b, a playbook variant's or
    /// the zone's add, the held setup signal's): exempt from the per-instrument cap (정민님
    /// 2026-10-21 "불타기는 예외 불타기는 30퍼 이상 보유 가능"). Cash, 1 % of ADV and a live
    /// account's caps still hold it.
    Exempt,
    /// The absorption add (FLOW-1018 §1-5 rule 4, the one system add under the average): held
    /// to this cap in ppm of the capital base — the account's, or a ladder profile lot's own
    /// (정민님 X6); `None` = unknown, which holds it.
    Held(Option<u32>),
}

/// The lattice's add, held to the entry sizing caps (`plan.rs` "Sizing"):
/// 1 % of ADV when known (absent: not clipped, as an entry), and — an
/// absorption add only ([`AddCap::Held`]) — the per-instrument notional cap
/// over what the instrument already commits; a pyramid add is exempt from it
/// ([`AddCap::Exempt`], 정민님 2026-10-21). A cut add is judged again by the
/// §7-1 stop rule — its stop below its new average — and the reducer judges
/// it once more.
fn pyramid_size(
    lot: &ManagedLot,
    judge: &Judge,
    account: &AccountGates,
    add: &PyramidBar<'_>,
    cap: AddCap,
    live_shares: Option<i64>,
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
    let mut capped = None;
    if let AddCap::Held(cap_ppm) = cap {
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
        capped = Some(format!(
            "the notional cap {ppm} ppm of {} is {cap}, {held} held",
            base.raw()
        ));
    }
    // §9-1: a live account's caps (`live_add_room`, at least one share here).
    if let Some(shares) = live_shares {
        qty = qty.min(i128::from(shares));
    }
    if qty < 1 {
        return Ok(Err((
            HoldReason::NotionalCap,
            capped.unwrap_or_else(|| "the live account's caps leave no share".to_owned()),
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
                .map_err(|error| {
                    ManageError::TickGrid(format!("the stop {} for the add: {error}", exact.raw()))
                })?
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
            format!("the add of {qty} leaves no stop below the new average"),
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
    // A pyramid withdraws the rest of its lot's plan before it is sent (ladder pyramid_armed):
    // a funded lot's own planned rungs' claim is the add's too (plan reservation, owner
    // 2026-10-22) — another lot's reservation never is.
    let own = match work.reserve_of(lot) {
        Some(Some(line)) if line.funded => lot.state.conditional_claim().map_or(0, |c| c.raw()),
        _ => 0,
    };
    let free = i128::from(cash.raw()) - i128::from(spent) + i128::from(own);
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

/// The registered code of the error an add's sizing refused its arithmetic with (gate `g19r`'s
/// `error` argument, lead 6e 10-14): an overflow `NUMERIC_OVERFLOW`, a scale `SCALE_MISMATCH`, a
/// stop the tick grid refuses `STOP_OFF_TICK_GRID`, anything else its own code.
fn sizing_error_code(error: &ManageError) -> &'static str {
    match error {
        ManageError::Domain(DomainError::NumericOverflow) => "NUMERIC_OVERFLOW",
        ManageError::ScaleMismatch(_) | ManageError::LotScaleMismatch { .. } => "SCALE_MISMATCH",
        other => other.code(),
    }
}

/// An amount the cash checks computed in `i128`, as money at `scale`.
fn money_of(raw: i128, scale: u8) -> Result<Money, ManageError> {
    Ok(Money::new(
        i64::try_from(raw).map_err(|_| DomainError::NumericOverflow)?,
        scale,
    )?)
}

/// Whether a ⑥.5 add may go out at `now`: the calendar's session is
/// `REGULAR` now and still [`ADD_CLOSE_LEAD_NS`] later.
fn add_window_open(calendar: &dyn MarketCalendar, now: i64) -> bool {
    let regular = |at: i64| calendar.session_state(at).ok() == Some(SessionState::Regular);
    regular(now) && now.checked_add(ADD_CLOSE_LEAD_NS).is_some_and(regular)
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

/// [`ManageRuntime::on_human_tp_line`] on the lot.
fn human_tp_line(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    line: Option<Price>,
    nearest: bool,
) -> Result<TpLineOutcome, ManageError> {
    let refused = |code: &str, detail: String| {
        Ok(TpLineOutcome::Refused {
            code: code.to_owned(),
            detail,
        })
    };
    if lot.state.phase().is_terminal() {
        return refused("LOT_CLOSED", format!("{} is closed", lot.lot_id.as_str()));
    }
    let from = lot.memory.human_tp.as_ref().map(|tp| tp.line);
    let touching = lot
        .memory
        .exits
        .iter()
        .find(|(_, ticket)| ticket.cause == Cause::HumanTp && ticket.order.working())
        .map(|(intent, _)| intent.clone());
    let Some(line) = line else {
        let Some(from) = from else {
            return refused(
                "TP_NONE",
                format!("{} keeps no take-profit line", lot.lot_id.as_str()),
            );
        };
        lot.memory.human_tp = None;
        // Owner ticket design 2026-10-19: retiring the line retires the lines.
        if let Some(ticket) = lot.memory.ticket.as_mut() {
            ticket.tps.clear();
        }
        if let Some(intent) = touching {
            want_cancel(work, lot, &intent, CancelReason::HumanTpRetired)?;
        }
        return Ok(TpLineOutcome::Retired { from });
    };
    if line.scale() != lot.state.avg_price().scale() {
        return refused(
            "PRICE_SCALE",
            format!(
                "the line is at scale {}, the lot's prices at {}",
                line.scale(),
                lot.state.avg_price().scale()
            ),
        );
    }
    if line.raw() <= 0 {
        return refused(
            "TP_NOT_POSITIVE",
            format!("the line {} is not above 0", line.raw()),
        );
    }
    if !stock_data::tick::is_tick_aligned(lot.market(), line).map_err(plan_error)? {
        return refused(
            "TP_OFF_TICK",
            format!(
                "the line {} is off the {} tick grid",
                line.raw(),
                lot.market().code()
            ),
        );
    }
    // Owner ticket design 2026-10-19: a correction of the touch order moves the nearest of the
    // person's lines (`nearest`); a `TP_LINE` makes the one line every share's again.
    let lines = lot
        .memory
        .ticket
        .as_ref()
        .map_or(0, |ticket| ticket.tps.len());
    if from == Some(line) && (nearest || lines == 0) {
        return refused(
            "TP_UNCHANGED",
            format!("the line is {} already", line.raw()),
        );
    }
    let mirrored = match lot.memory.ticket.as_mut() {
        Some(ticket) if !ticket.tps.is_empty() && nearest => {
            if ticket.tps.iter().skip(1).any(|other| other.price == line) {
                return refused(
                    "TP_UNCHANGED",
                    format!("a take-profit line stands at {} already", line.raw()),
                );
            }
            if let Some(first) = ticket.tps.first_mut() {
                first.price = line;
            }
            ticket.tps.sort_by_key(|line| line.price.raw());
            ticket.tps.first().map_or(line, |first| first.price)
        }
        Some(ticket) => {
            ticket.tps.clear();
            line
        }
        None => line,
    };
    // A new line may be placeable in the session that refused the old one's touch order.
    lot.memory.human_tp = Some(HumanTp {
        line: mirrored,
        refused_on: None,
        refusals: 0,
        retry_at_ns: None,
    });
    if let Some(intent) = touching {
        want_cancel(work, lot, &intent, CancelReason::HumanTpMoved)?;
    }
    Ok(match from {
        Some(from) => TpLineOutcome::Moved { from, to: line },
        None => TpLineOutcome::Set { to: line },
    })
}

/// [`ManageRuntime::on_human_cancel`] on the lot that sent the order.
fn human_cancel(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    (command_id, intent_id, modify): (&str, &str, bool),
    now: i64,
) -> Result<HumanCancelOutcome, ManageError> {
    {
        let Some(track) = track_mut(lot, intent_id) else {
            return Ok(HumanCancelOutcome::Unknown);
        };
        if let Some(state) = track.state
            && !track.working()
        {
            return Ok(HumanCancelOutcome::Ended { state });
        }
    }
    // A person's cancel of their take-profit's touch order withdraws that order alone: the line
    // stays, watched again — `TP_LINE` with none retires it (§9-3, audit #5 HIGH-2).
    {
        let track =
            track_mut(lot, intent_id).ok_or(ManageError::Internal("a cancel names no order"))?;
        if let Some(mark) = &track.human
            && !mark.refused
        {
            return Ok(if mark.command_id == command_id {
                HumanCancelOutcome::Asked
            } else {
                HumanCancelOutcome::Busy {
                    by: mark.command_id.clone(),
                }
            });
        }
        if let Some(reason) = track.cancel_wanted {
            return Ok(HumanCancelOutcome::Withdrawing {
                reason: reason.code().to_owned(),
            });
        }
        if track.cancel_sent {
            return Ok(HumanCancelOutcome::Withdrawing {
                reason: "CANCEL_IN_FLIGHT".to_owned(),
            });
        }
    }
    let reason = if modify {
        CancelReason::HumanModify
    } else {
        CancelReason::HumanCancel
    };
    want_cancel(work, lot, intent_id, reason)?;
    let track =
        track_mut(lot, intent_id).ok_or(ManageError::Internal("a cancel names no order"))?;
    track.human = Some(HumanCancelMark {
        command_id: command_id.to_owned(),
        modify,
        refused: false,
        system: None,
    });
    // Lead decision 10-18 (G2 safety recheck): a person's cancel of a system take-profit sale
    // holds those sales for the session (`profile::note_person_cancel`) — a correction
    // (`ORDER_MODIFY`) replaces the order, so it holds nothing.
    if !modify && let Some(cause) = lot.memory.exits.get(intent_id).map(|ticket| ticket.cause) {
        profile::note_person_cancel(work, lot, (cause, command_id), now);
    }
    Ok(HumanCancelOutcome::Asked)
}

/// [`ManageRuntime::on_human_stop_raise`] on its lot.
fn human_stop_raise(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &StopRaiseRequest,
    session: Option<SessionState>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    now: i64,
) -> Result<StopRaiseOutcome, ManageError> {
    let refused = |code: &str, detail: String| {
        Ok(StopRaiseOutcome::Refused {
            code: code.to_owned(),
            detail,
        })
    };
    let lot_id = lot.lot_id.as_str().to_owned();
    if lot.state.phase().is_terminal() {
        return refused(
            "LOT_NOT_OPEN",
            format!("{lot_id} is {}", lot.state.phase().code()),
        );
    }
    if lot.memory.contradicted {
        return refused(
            HoldReason::LotContradiction.code(),
            format!("{lot_id}'s books are frozen on a fact they could not take"),
        );
    }
    let stop = request.stop;
    if stop.scale() != lot.state.avg_price().scale() {
        return refused(
            "PRICE_SCALE",
            format!(
                "the stop is at scale {}, the lot's prices at {}",
                stop.scale(),
                lot.state.avg_price().scale()
            ),
        );
    }
    if stop.raw() <= 0 {
        return refused(
            "STOP_NOT_POSITIVE",
            format!("the stop {} is not above 0", stop.raw()),
        );
    }
    let from = lot.state.stop();
    if let Some(current) = from
        && stop.raw() <= current.raw()
    {
        return refused(
            "STOP_NOT_ABOVE",
            format!(
                "the stop {} is not above the stop in force {}: a stop only rises",
                stop.raw(),
                current.raw()
            ),
        );
    }
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(account, lot, session, now, calendar);
    let ordering = work.key(
        PriorityClass::Position,
        0,
        format!("stop:{lot_id}:{now}:{}", request.command_id),
    )?;
    let transition = match reduce(
        lot,
        &PositionEvent::StopUpdateRequested {
            ordering,
            new_stop: stop,
        },
        Quality::Healthy,
        &HoldPolicy,
    ) {
        Ok(transition) => transition,
        Err(ManageError::Position(error)) => return refused("STOP_REFUSED", error.to_string()),
        Err(error) => return Err(error),
    };
    let decision = Decision {
        cause: Cause::HumanStopRaise,
        actor: ActionActor::Human,
        facts: vec![EventId::new(format!("human:{}", request.command_id)).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context: judge.context(),
    };
    absorb_noting(work, lot, &decision, &transition, Vec::new())?;
    // Owner ticket design 2026-10-19: every person's line under the stop rises to it, and the
    // unfilled legs at or under the highest line in force are withdrawn.
    if let Some(ticket) = lot.memory.ticket.as_mut() {
        for line in &mut ticket.stops {
            if line.price.scale() == stop.scale() && line.price.raw() < stop.raw() {
                line.price = stop;
            }
        }
    }
    withdraw_legs_under(work, lot, &decision)?;
    Ok(StopRaiseOutcome::Raised { from })
}

/// Whether `new` raises or keeps every share's stop of `old` (owner ticket design 2026-10-19,
/// lead contract: raise-only per share): both highest first over the same shares, the k-th
/// highest share's stop under `new` at or over its stop under `old`, for every k — so moving
/// shares from a higher line to a lower one lowers them and is refused, while splitting a line
/// upwards or raising one is not.
fn raises_every_share(new: &[TicketLine], old: &[TicketLine]) -> bool {
    let mut news = new.iter();
    let mut olds = old.iter();
    let (mut n, mut o) = (news.next(), olds.next());
    let (mut left_n, mut left_o) = (
        n.map_or(0, |line| line.qty.raw()),
        o.map_or(0, |line| line.qty.raw()),
    );
    while let (Some(new_line), Some(old_line)) = (n, o) {
        if new_line.price.raw() < old_line.price.raw() {
            return false;
        }
        let step = left_n.min(left_o);
        left_n -= step;
        left_o -= step;
        if left_n <= 0 {
            n = news.next();
            left_n = n.map_or(0, |line| line.qty.raw());
        }
        if left_o <= 0 {
            o = olds.next();
            left_o = o.map_or(0, |line| line.qty.raw());
        }
    }
    true
}

/// Lines as a cause reads them: `price×qty` highest or nearest first, `-` for none.
fn lines_text(lines: &[TicketLine]) -> String {
    if lines.is_empty() {
        return "-".to_owned();
    }
    lines
        .iter()
        .map(|line| format!("{}x{}", line.price.raw(), line.qty.raw()))
        .collect::<Vec<_>>()
        .join(",")
}

/// The person's unfilled legs at or under the lot's highest stop line in force withdrawn (owner
/// ticket design 2026-10-19): a planned leg written off, a working leg — a ticket's leg or a
/// person's add — asked to cancel, and a person's lot's entry remainder too: each would buy under
/// a stop. Under `decision` (the raise's), cause `LADDER_LEG_WITHDRAWN_BELOW_STOP`; never
/// re-armed. The person's ticket rule only (lead decision 10-19, int75): a system rung and the
/// system's main entry keep the ladder's own rules (the fold in band, the `ADD_REFUSED` hold).
fn withdraw_legs_under(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    decision: &Decision<'_>,
) -> Result<(), ManageError> {
    let Some(highest) = highest_stop_line(&lot.memory, &lot.state) else {
        return Ok(());
    };
    let under = |price: Price| price.scale() == highest.scale() && price.raw() <= highest.raw();
    let mut planned = Vec::new();
    let mut working = Vec::new();
    for (index, rung) in lot.state.ladder().rungs().iter().enumerate() {
        if !under(rung.trigger_price()) || !persons_rung(&lot.memory, rung) {
            continue;
        }
        match rung.status() {
            RungStatus::Planned => planned.push(index),
            RungStatus::Working => {
                if let Some(order) = rung.order() {
                    working.push(order.order_id().as_str().to_owned());
                }
            }
            RungStatus::CancelPending
            | RungStatus::Filled
            | RungStatus::Reaped
            | RungStatus::Discarded => {}
        }
    }
    // A person's lot is its pin's (G3 8th safety recheck LOW 6): the sidecar's origin reads `AUTO`
    // for a lot written before it was kept.
    let persons_lot = lot.memory.origin == LotOrigin::Human || lot.state.pin().is_human_manual();
    if let Some(entry) = lot.state.entry().filter(|entry| {
        persons_lot && entry.status() == RungStatus::Working && under(entry.limit_price())
    }) {
        working.push(entry.order_id().as_str().to_owned());
    }
    for intent in &working {
        want_cancel(work, lot, intent, CancelReason::LegWithdrawnBelowStop)?;
    }
    discard_rungs(
        work,
        lot,
        &recaused(decision, Cause::LegWithdrawnBelowStop),
        &planned,
    )
}

/// Whether `rung` is one of the person's own legs (owner ticket design 2026-10-19): a ticket's leg
/// ([`TicketLines::legs`]) or a person's add (its per-share raise of the 1R rides on it) — the
/// legs the ticket's rules act on; every other rung is the system's.
pub fn persons_rung(memory: &ManageMemory, rung: &LadderRung) -> bool {
    rung.human_risk().is_some()
        || memory
            .ticket
            .as_ref()
            .is_some_and(|ticket| ticket.legs.contains_key(rung.id().as_str()))
}

/// The close-confirmed line `lot` is judged on and its model (module doc, "Invalidation model";
/// owner ticket design 2026-10-19): a person's invalidation line — one close under it, no buffer
/// — else the frozen structure level under its package's model, unless the package does not
/// judge the close break in the lot's market for its setup (OVERHAUL-1103 O-27,
/// [`PmPackage::judges_close_break`]: a US lot of the measured pairs of S03S 1.10.0 · S09 1.11.0 ·
/// S12 1.7.0 · S04R 1.9.0 is held by its hard stop alone);
/// `None` = not judged on the close.
pub(in crate::composition::manage) fn x_line(
    lot: &ManagedLot,
    package: &PmPackage,
) -> Option<(Price, InvalidationPolicy)> {
    if let Some(line) = lot
        .memory
        .ticket
        .as_ref()
        .and_then(|ticket| ticket.invalidation)
    {
        return Some((line, PERSON_X_POLICY));
    }
    if !package.judges_close_break(lot) {
        return None;
    }
    Some((lot.memory.entry_structure_lo?, package.invalidation?))
}

/// A person's invalidation line's model (owner ticket design 2026-10-19): the first close under
/// the line confirms the break, no buffer.
const PERSON_X_POLICY: InvalidationPolicy = InvalidationPolicy {
    confirm_bars: 1,
    buffer_bps: 0,
};

/// [`ManageRuntime::on_human_lot_lines`] on the lot.
#[allow(clippy::too_many_lines)]
fn human_lot_lines(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &LotLinesRequest,
    session: Option<SessionState>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    now: i64,
) -> Result<LotLinesOutcome, ManageError> {
    let refused = |code: &str, detail: String| {
        Ok(LotLinesOutcome::Refused {
            code: code.to_owned(),
            detail,
        })
    };
    let lot_id = lot.lot_id.as_str().to_owned();
    if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) {
        return refused(
            "LOT_NOT_OPEN",
            format!("{lot_id} is {}", lot.state.phase().code()),
        );
    }
    if lot.memory.contradicted {
        return refused(
            HoldReason::LotContradiction.code(),
            format!("{lot_id}'s books are frozen on a fact they could not take"),
        );
    }
    if let Some(cause) = lot.memory.x_exit {
        return refused(
            "LOT_EXITING",
            format!("{lot_id} is leaving ({})", cause.code()),
        );
    }
    let Some(stop) = lot.state.stop() else {
        return refused("LOT_NOT_OPEN", format!("{lot_id} keeps no stop"));
    };
    let scale = lot.state.avg_price().scale();
    let qty_scale = lot.state.qty().scale();
    // ── the legs kept (lead decision 2): every other unfilled leg of the person's goes ──
    let mut dropped: Vec<(usize, Option<String>, i64)> = Vec::new();
    if let Some(keep) = &request.keep_legs {
        let persons = lot
            .memory
            .ticket
            .as_ref()
            .map(|ticket| ticket.legs.clone())
            .unwrap_or_default();
        let mut kept = vec![false; keep.len()];
        for (index, rung) in lot.state.ladder().rungs().iter().enumerate() {
            let unfilled = match rung.status() {
                RungStatus::Planned => rung.planned_qty().raw(),
                RungStatus::Working => rung.open_qty(),
                _ => continue,
            };
            if rung.kind() != RungKind::Ladder || !persons.contains_key(rung.id().as_str()) {
                continue;
            }
            let matched = keep.iter().enumerate().find(|(at, line)| {
                !kept[*at] && line.price == rung.trigger_price() && line.qty == rung.planned_qty()
            });
            match matched {
                Some((at, _)) => kept[at] = true,
                None => dropped.push((
                    index,
                    rung.order()
                        .map(|order| order.order_id().as_str().to_owned()),
                    unfilled,
                )),
            }
        }
        if let Some(stray) = keep.iter().zip(&kept).find(|(_, kept)| !**kept) {
            return refused(
                "EXEC_LEG_UNKNOWN",
                format!(
                    "{}x{} is none of {lot_id}'s unfilled legs: a LOT_LINES keeps legs, an ADD \
                     lays them",
                    stray.0.price.raw(),
                    stray.0.qty.raw()
                ),
            );
        }
    }
    let total = line_qty(&lot.state)
        - dropped
            .iter()
            .fold(0_i64, |sum, (_, _, unfilled)| sum.saturating_add(*unfilled));
    let stated = stop_lines_in_force(&lot.memory, &lot.state);
    let stated_total = stated
        .iter()
        .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
    // The lines in force over the shares the kept legs leave (the lowest line gives way first).
    let current = if stated_total == total {
        stated
    } else {
        fit_lines(stated, total)
    };
    let off_scale = |lines: &[TicketLine]| {
        lines
            .iter()
            .any(|line| line.price.scale() != scale || line.qty.scale() != qty_scale)
    };
    // ── the stop lines ──
    let stops = match &request.stops {
        None => current.clone(),
        Some(lines) => {
            let mut lines = lines.clone();
            lines.sort_by_key(|line| std::cmp::Reverse(line.price.raw()));
            if off_scale(&lines) {
                return refused(
                    "PRICE_SCALE",
                    format!("the stop lines are at the lot's price scale {scale}, in its shares"),
                );
            }
            let sum = lines
                .iter()
                .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
            if sum != total {
                return refused(
                    "EXEC_LINE_QTY_MISMATCH",
                    format!(
                        "the stop lines cover {sum} shares, {lot_id} {total} (held and still to buy)"
                    ),
                );
            }
            if lines.len() > 1
                && (lot.memory.invalid.is_some() || lot.memory.support_playbook.is_some())
            {
                return refused(
                    "EXEC_PLAYBOOK_ONE_STOP_LINE",
                    format!("{lot_id} is a playbook lot: its zone machine raises its one stop"),
                );
            }
            if lot
                .memory
                .exits
                .values()
                .any(|ticket| ticket.cause == Cause::HumanStopLine && ticket.order.working())
            {
                return refused(
                    "SELL_WORKING",
                    format!("a stop line's sale of {lot_id} works: its lines change once it ends"),
                );
            }
            if !raises_every_share(&lines, &current) {
                return refused(
                    "EXEC_STOP_LINE_LOWERED",
                    format!(
                        "{} would lower a share's stop under {}: a stop only rises",
                        lines_text(&lines),
                        lines_text(&current)
                    ),
                );
            }
            lines
        }
    };
    let highest = stops.first().map_or(stop, |line| line.price);
    let lowest = stops.last().map_or(stop, |line| line.price);
    // ── the take-profit lines ──
    if let Some(tps) = &request.tps {
        if off_scale(tps) {
            return refused(
                "PRICE_SCALE",
                format!(
                    "the take-profit lines are at the lot's price scale {scale}, in its shares"
                ),
            );
        }
        let sum = tps
            .iter()
            .fold(0_i64, |sum, line| sum.saturating_add(line.qty.raw()));
        if sum > total {
            return refused(
                "EXEC_TP_QTY_OVER",
                format!("the take-profit lines sell {sum} shares, {lot_id} covers {total}"),
            );
        }
        for line in tps {
            if line.price.raw() <= highest.raw() {
                return refused(
                    "EXEC_TP_UNDER_STOP",
                    format!(
                        "the take-profit line {} is not above the highest stop line {}",
                        line.price.raw(),
                        highest.raw()
                    ),
                );
            }
            if !stock_data::tick::is_tick_aligned(lot.market(), line.price).unwrap_or(false) {
                return refused(
                    "EXEC_LINE_OFF_TICK",
                    format!(
                        "the take-profit line {} is off the {} tick grid",
                        line.price.raw(),
                        lot.market().code()
                    ),
                );
            }
        }
    }
    // ── the invalidation line ──
    if let Some(Some(line)) = request.invalidation
        && (line.scale() != scale || line.raw() <= lowest.raw())
    {
        return refused(
            "EXEC_INVALIDATION_OUT_OF_RANGE",
            format!(
                "the invalidation line {} is above the lowest stop line {}, at scale {scale}",
                line.raw(),
                lowest.raw()
            ),
        );
    }
    let before = lot.memory.ticket.clone().unwrap_or_default();
    let tps_before: Vec<TicketLine> = if before.tps.is_empty() {
        lot.memory
            .human_tp
            .as_ref()
            .and_then(|tp| {
                Qty::new(lot.state.qty().raw(), qty_scale)
                    .ok()
                    .map(|qty| TicketLine {
                        price: tp.line,
                        qty,
                    })
            })
            .into_iter()
            .collect()
    } else {
        before.tps.clone()
    };
    let stops_changed = request.stops.is_some() && stops != current;
    let legs_changed = !dropped.is_empty();
    let tps_changed = request.tps.as_ref().is_some_and(|tps| *tps != tps_before);
    let x_changed = request
        .invalidation
        .is_some_and(|line| line != before.invalidation);
    if !stops_changed && !tps_changed && !x_changed && !legs_changed {
        return refused(
            "EXEC_LINES_UNCHANGED",
            format!("{lot_id}'s lines are these already"),
        );
    }
    // ── applied, together ──
    let account = gates_of(gates, lot)?;
    let judge = Judge::new(account, lot, session, now, calendar);
    let decision = Decision {
        cause: Cause::HumanStopRaise,
        actor: ActionActor::Human,
        facts: vec![EventId::new(format!("human:{}", request.command_id)).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context: judge.context(),
    };
    let mut detail = Vec::new();
    if legs_changed {
        let mut planned = Vec::new();
        for (index, intent, _) in &dropped {
            match intent {
                Some(intent) => want_cancel(work, lot, intent, CancelReason::HumanCancel)?,
                None => planned.push(*index),
            }
        }
        detail.push(format!("legs -{}", dropped.len()));
        discard_rungs(
            work,
            lot,
            &recaused(&decision, Cause::LegWithdrawnByPerson),
            &planned,
        )?;
    }
    if stops_changed {
        if lowest.raw() > stop.raw() {
            let ordering = work.key(
                PriorityClass::Position,
                0,
                format!("stop:{lot_id}:{now}:{}", request.command_id),
            )?;
            let transition = match reduce(
                lot,
                &PositionEvent::StopUpdateRequested {
                    ordering,
                    new_stop: lowest,
                },
                Quality::Healthy,
                &HoldPolicy,
            ) {
                Ok(transition) => transition,
                Err(ManageError::Position(error)) => {
                    return refused("STOP_REFUSED", error.to_string());
                }
                Err(error) => return Err(error),
            };
            absorb_noting(work, lot, &decision, &transition, Vec::new())?;
        }
        detail.push(format!(
            "stops {}->{}",
            lines_text(&current),
            lines_text(&stops)
        ));
        lot.memory
            .ticket
            .get_or_insert_with(TicketLines::default)
            .stops = stops;
    }
    if let Some(tps) = request.tps.as_ref().filter(|_| tps_changed) {
        detail.push(format!(
            "tps {}->{}",
            lines_text(&tps_before),
            lines_text(tps)
        ));
        // The lines replace the single line; the nearest is the one a touch order rests at — the
        // single line's record follows it (its touch order's refusals), and the touch order at
        // the old ones goes.
        lot.memory.human_tp = tps.first().map(|line| HumanTp {
            line: line.price,
            refused_on: None,
            refusals: 0,
            retry_at_ns: None,
        });
        lot.memory
            .ticket
            .get_or_insert_with(TicketLines::default)
            .tps = tps.clone();
        let touching: Vec<String> = lot
            .memory
            .exits
            .iter()
            .filter(|(_, ticket)| ticket.cause == Cause::HumanTp && ticket.order.working())
            .map(|(intent, _)| intent.clone())
            .collect();
        for intent in touching {
            want_cancel(work, lot, &intent, CancelReason::HumanTpMoved)?;
        }
    }
    if let Some(line) = request.invalidation.filter(|_| x_changed) {
        detail.push(format!(
            "x {}->{}",
            before
                .invalidation
                .map_or_else(|| "-".to_owned(), |x| x.raw().to_string()),
            line.map_or_else(|| "-".to_owned(), |x| x.raw().to_string())
        ));
        lot.memory
            .ticket
            .get_or_insert_with(TicketLines::default)
            .invalidation = line;
        // A new or cleared line starts its close run again.
        lot.memory.x_confirm = None;
    }
    withdraw_legs_under(work, lot, &decision)?;
    let detail = detail.join(" ");
    work.output(ManageOutput::Recorded {
        position_id: lot.position_id.clone(),
        cause: Cause::HumanStopRaise,
        code: "EXEC_LINES_SET".to_owned(),
        detail: Some(detail.clone()),
        intent_id: None,
    });
    Ok(LotLinesOutcome::Applied { detail })
}

/// Whether `lot` holds a share: not closed, its quantity above zero.
fn holds_share(lot: &ManagedLot) -> bool {
    !lot.state.phase().is_terminal() && lot.state.qty().raw() > 0
}

/// Why `lot` is leaving ([`ManageRuntime::lot_leaving`], audit #5 MED-1): `LOT_CLOSED`,
/// `LOT_EXITING` (its full exit in force — a working protective sell, a discretionary exit),
/// `PROTECTION_DUE` (its stop breached, the protective sell due) or `SCENARIO_EXIT` (an exit by
/// the average, or a starter's exit, decided); `None` for a lot that holds on.
fn leaving_of(lot: &ManagedLot) -> Option<&'static str> {
    if lot.state.phase().is_terminal() {
        Some("LOT_CLOSED")
    } else if lot.state.phase() == PositionPhase::Exiting {
        Some("LOT_EXITING")
    } else if lot.state.protection_due_ns().is_some() {
        Some("PROTECTION_DUE")
    } else if lot.memory.x_exit.is_some()
        || lot
            .memory
            .ladder
            .as_ref()
            .is_some_and(|ladder| ladder.exit_wanted)
    {
        Some("SCENARIO_EXIT")
    } else {
        None
    }
}

/// What `lot`'s leaving `why` ([`leaving_of`]) stands on, as a code for a refusal's detail: the
/// cause of its working full exit (`LOT_EXITING`), or of its decided exit by the average
/// (`SCENARIO_EXIT`) — `why` itself when neither is on record (a starter's exit wanted, or a full
/// exit the books hold that no ticket of the lot names).
fn leaving_cause(lot: &ManagedLot, why: &'static str) -> &'static str {
    match why {
        "LOT_EXITING" => lot
            .memory
            .exits
            .values()
            .find(|ticket| {
                ticket.order.working()
                    && matches!(ticket.registered, Purpose::ProtectiveExit | Purpose::Exit)
            })
            .map_or(why, |ticket| ticket.cause.code()),
        _ => lot.memory.x_exit.map_or(why, Cause::code),
    }
}

/// What a person's buy at `price` meets of `pair` — lots of one account and instrument
/// ([`ManageRuntime::pair_buy_refusal`]; a machine's add and planned leg read it too, held
/// `ADD_REFUSED` with the code, `emit_add`), per held lot in turn: `PROTECTION_DUE` while its
/// breach arms its protection; `LOT_EXITING` while it is leaving ([`leaving_of`]: its full exit
/// in force, or an exit by the average or a starter's exit decided), naming the lot and its
/// exit's cause — the reducer clears a breach's deadline the moment its protective sell goes
/// (`settle_protection`), so the deadline alone left a buy free beside the working sell, and
/// Toss refuses a buy beside a resting sell (gate `g17h`) (lead 6e 10-18); `BELOW_INVALIDATION`
/// at or under its stop. `None` when none holds a share, none is leaving and the price is above
/// every held lot's stop.
fn pair_buy_refusal_of<'a>(
    pair: impl Iterator<Item = &'a ManagedLot>,
    price: Price,
) -> Option<(&'static str, String)> {
    let held = pair.filter(|lot| holds_share(lot));
    for lot in held {
        if let Some(due) = lot.state.protection_due_ns() {
            return Some((
                "PROTECTION_DUE",
                format!(
                    "{}'s stop was breached: its protection is due at {due}, no buy beside it",
                    lot.position_id
                ),
            ));
        }
        if let Some(why) =
            leaving_of(lot).filter(|why| matches!(*why, "LOT_EXITING" | "SCENARIO_EXIT"))
        {
            return Some((
                "LOT_EXITING",
                format!(
                    "{} is leaving ({}): no buy beside it",
                    lot.position_id,
                    leaving_cause(lot, why)
                ),
            ));
        }
        // Owner ticket design 2026-10-19: above its highest stop line in force (its stop when it
        // keeps no lines).
        if let Some(stop) = highest_stop_line(&lot.memory, &lot.state)
            && price.raw() <= stop.raw()
        {
            return Some((
                "BELOW_INVALIDATION",
                format!(
                    "the price {} is not above {}'s stop {} - the line that invalidates it",
                    price.raw(),
                    lot.position_id,
                    stop.raw()
                ),
            ));
        }
    }
    None
}

/// The runner's own door rule for a person's buy of a pair ([`pair_buy_refusal_of`],
/// [`ManageRuntime::pair_buy_refusal`]) over the pair's stored rows — `(position_id, account_id,
/// lot_id, state, sidecar)` of one account and instrument, as `runtime.sqlite` `position_state`
/// holds them — for a reader that is not the runner (the desk's order preview, G2-T3 L5): the same
/// function on the lots as the runner restores them ([`ManageRuntime::restore_lot`]'s reading),
/// so the desk never judges the rule itself. `Err` = a row whose record does not read (then the
/// verdict is not known — never a pass).
///
/// # Errors
///
/// A sidecar, account or lot id that does not read, with the row it is.
pub fn pair_buy_refusal_of_rows<'a>(
    rows: impl IntoIterator<
        Item = (
            &'a str,
            &'a str,
            &'a str,
            &'a PositionState,
            &'a serde_json::Value,
        ),
    >,
    price: Price,
) -> Result<Option<(&'static str, String)>, String> {
    let mut lots = Vec::new();
    for (position_id, account_id, lot_id, state, sidecar) in rows {
        let memory: ManageMemory = serde_json::from_value(sidecar.clone())
            .map_err(|error| format!("{position_id}: {error}"))?;
        let account = AccountKey::new(account_id, memory.market)
            .map_err(|error| format!("{position_id}: {error}"))?;
        let lot_id = LotId::new(lot_id).map_err(|error| format!("{position_id}: {error}"))?;
        lots.push(ManagedLot {
            position_id: position_id.to_owned(),
            account,
            lot_id,
            state: state.clone(),
            memory,
            applied_cursor: 0,
        });
    }
    Ok(pair_buy_refusal_of(lots.iter(), price))
}

/// [`ManageRuntime::on_human_add`] on its lot.
fn human_add(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &HumanAddRequest,
    session: Option<SessionState>,
    calendar: &dyn MarketCalendar,
    gates: &ManageGates,
    now: i64,
) -> Result<HumanAddOutcome, ManageError> {
    let refused = |code: &str, detail: String| {
        Ok(HumanAddOutcome::Refused {
            code: code.to_owned(),
            detail,
        })
    };
    let lot_id = lot.lot_id.as_str().to_owned();
    if !matches!(
        lot.state.phase(),
        PositionPhase::Open | PositionPhase::Reducing
    ) {
        return refused(
            "LOT_NOT_OPEN",
            format!("{lot_id} is {}", lot.state.phase().code()),
        );
    }
    if lot.memory.contradicted {
        return refused(
            HoldReason::LotContradiction.code(),
            format!("{lot_id}'s books are frozen on a fact they could not take"),
        );
    }
    if let Some(cause) = lot.memory.x_exit {
        return refused(
            "LOT_EXITING",
            format!("{lot_id} is leaving ({})", cause.code()),
        );
    }
    let Some(book) = lot.state.pyramid_book() else {
        return refused(
            HoldReason::AddRefused.code(),
            format!("{lot_id} was opened by its fill: no order records its base"),
        );
    };
    // The person's own orders and the lot's plan are theirs to cancel (U8), never this add's.
    if book.plan_live {
        return refused(
            "PLAN_LIVE",
            format!(
                "{lot_id}'s entry, main entry or ladder legs still work: cancel them first, an \
                 add never does"
            ),
        );
    }
    if book.add_live {
        return refused(
            "ADD_LIVE",
            format!("an add of {lot_id} still works: one add at a time"),
        );
    }
    // A person's own sell makes the add wait instead (below): it is theirs, never cancelled.
    if let Some(intent) = lot
        .memory
        .exits
        .iter()
        .find(|(_, ticket)| ticket.order.working() && !persons_sell(ticket.cause))
        .map(|(intent, _)| intent.clone())
    {
        return refused(
            "SELL_WORKING",
            format!("{lot_id}'s sell {intent} works: no add beside it"),
        );
    }
    let account = gates_of(gates, lot)?;
    if request.limit.scale() != account.money_scale {
        return refused(
            "PRICE_SCALE",
            format!(
                "the add's limit is at scale {}, the account's money at {}",
                request.limit.scale(),
                account.money_scale
            ),
        );
    }
    if request.reservation.scale() != request.limit.scale() {
        return refused(
            "PRICE_SCALE",
            format!(
                "the add's reservation is at scale {}, its limit at {}",
                request.reservation.scale(),
                request.limit.scale()
            ),
        );
    }
    // The lowest price the add can buy at, which the stops are read against (safety audit #7
    // F4): a market buy's ask under its ceiling, else its limit.
    let lowest = if request.reservation.raw() < request.limit.raw() {
        request.reservation
    } else {
        request.limit
    };
    // A lot an earlier breach left with its protection due is to be sold, not added to — judged
    // before the bid is fed, whose clock step must never reach a missed deadline here: it would
    // emit the protective exit, and the feed keeps no transition (the clock steps act on it).
    if let Some(due) = lot.state.protection_due_ns() {
        return refused(
            "PROTECTION_DUE",
            format!("{lot_id}'s stop was breached: its protection is due at {due}, no add"),
        );
    }
    // The pair's other lots (safety audit #6 MED-3, lead 6e 10-15): an add buys above each one's
    // stop and never into one's armed breach, as a person's entry is held to them — the lot's own
    // stop and breach are judged on its fed bid below.
    if let Some((code, detail)) = work.pair_buy_refusal(lot, lowest) {
        return refused(code, detail);
    }
    // Audit #4 MED-1 (10-15): in profit on the market's price now (`AGENTS.md` §2) — the fresh
    // bid the runner read is the lot's mark before the add is judged, as the machine's pyramid
    // feeds its bar first.
    if request.mark.scale() != lot.state.avg_price().scale() {
        return refused(
            "PRICE_SCALE",
            format!(
                "the add's mark is at scale {}, the lot's prices at {}",
                request.mark.scale(),
                lot.state.avg_price().scale()
            ),
        );
    }
    let quote = EventId::new(format!("quote:{}@{now}", lot.instrument())).map_err(tape_error)?;
    feed_price(
        work,
        lot,
        now,
        0,
        request.mark,
        None,
        Quality::Healthy,
        &[quote],
        &HoldPolicy,
    )?;
    // The bid at or below the stop arms the lot's protection: likewise refused, whatever the
    // average.
    if lot.state.protection_due_ns().is_some() {
        return refused(
            "PROTECTION_DUE",
            format!(
                "{lot_id}'s stop {} is breached (the bid {}): its protection is due, no add",
                lot.state.stop().map_or(0, |stop| stop.raw()),
                request.mark.raw()
            ),
        );
    }
    // `AGENTS.md` §2's line (owner 10-15): below the average is the person's to choose, at or
    // under the stop — the line that invalidates the lot — never; with a person's lines, at or
    // under the highest of them (owner ticket design 2026-10-19).
    let highest = highest_stop_line(&lot.memory, &lot.state);
    if let Some(stop) = highest
        && lowest.raw() <= stop.raw()
    {
        return refused(
            "BELOW_INVALIDATION",
            format!(
                "the add's price {} is not above {lot_id}'s stop {} - the line that invalidates \
                 it",
                lowest.raw(),
                stop.raw()
            ),
        );
    }
    // Owner ticket design 2026-10-19: the add's later legs — each strictly below the one before
    // it, at the lot's price scale on its market's tick grid, in whole shares, above the highest
    // stop line — and the books' own dry run of laying them, before the first goes.
    let mut above = request.limit;
    for leg in &request.legs {
        if leg.price.scale() != request.limit.scale()
            || leg.qty.scale() != request.quantity.scale()
            || leg.qty.raw() <= 0
        {
            return refused(
                "PRICE_SCALE",
                "an add's legs are at its limit's scale, in its whole shares".to_owned(),
            );
        }
        if leg.price.raw() >= above.raw() {
            return refused(
                "EXEC_LEGS_NOT_DESCENDING",
                format!(
                    "the leg {} is not below the leg before it {}",
                    leg.price.raw(),
                    above.raw()
                ),
            );
        }
        if !stock_data::tick::is_tick_aligned(lot.market(), leg.price).unwrap_or(false) {
            return refused(
                "EXEC_LINE_OFF_TICK",
                format!(
                    "the leg {} is off the {} tick grid",
                    leg.price.raw(),
                    lot.market().code()
                ),
            );
        }
        if let Some(stop) = highest
            && leg.price.raw() <= stop.raw()
        {
            return refused(
                "BELOW_INVALIDATION",
                format!(
                    "the leg {} is not above {lot_id}'s highest stop line {} - the line that \
                     invalidates it",
                    leg.price.raw(),
                    stop.raw()
                ),
            );
        }
        above = leg.price;
    }
    let first_rung = format!(
        "pyramid{}",
        lot.state
            .ladder()
            .rungs()
            .iter()
            .filter(|rung| rung.kind() == RungKind::Pyramid)
            .count()
            + 1
    );
    let person_legs: Vec<RevisedLeg> = request
        .legs
        .iter()
        .enumerate()
        .map(|(index, leg)| {
            Ok(RevisedLeg {
                id: RungId::new(format!("{first_rung}-leg{}", index + 2))?,
                trigger_price: leg.price,
                planned_qty: leg.qty,
            })
        })
        .collect::<Result<_, PositionError>>()?;
    if !person_legs.is_empty() {
        let dry = PositionEvent::HumanLegsPlanned {
            ordering: work.key(
                PriorityClass::Position,
                0,
                format!("legs-dry:{lot_id}:{}", request.command_id),
            )?,
            legs: person_legs.clone(),
        };
        let context = protection_context(Quality::Healthy, lot.market())?;
        if let Err(error) = reduce_position(&lot.state, &dry, &context, &HoldPolicy) {
            return refused(HoldReason::AddRefused.code(), error.to_string());
        }
    }
    // A live account's caps: the person's shares fit whole or the add is refused — never cut.
    let spent = work
        .live_spent
        .get(lot.account.account_id())
        .copied()
        .unwrap_or(0);
    match live_add_room(account, lot, None, spent, request.quantity, request.limit)? {
        LiveRoom::Fits => {}
        LiveRoom::Short { code, detail } => return refused(code, detail),
        LiveRoom::Clip { shares, binding } => {
            let code = if binding == "live_cap_daily" {
                "LIVE_DAILY_NEW_RISK_CAP"
            } else {
                "LIVE_ORDER_NOTIONAL_CAP"
            };
            return refused(
                code,
                format!(
                    "the account's {} leaves {shares} of the {} shares asked",
                    if binding == "live_cap_daily" {
                        "daily new-risk cap"
                    } else {
                        "per-order cap"
                    },
                    request.quantity.raw()
                ),
            );
        }
    }
    let judge = Judge::new(account, lot, session, now, calendar);
    let decision = Decision {
        cause: Cause::HumanAdd,
        actor: ActionActor::Human,
        facts: vec![EventId::new(format!("human:{}", request.command_id)).map_err(tape_error)?],
        class: PriorityClass::Position,
        source_seq: 0,
        at_ns: now,
        account,
        context: judge.context(),
    };
    let rung = RungId::new(first_rung)?;
    // §9-3 (audit #5 HIGH-2): a person's sell resting on the pair — theirs, never cancelled for
    // the add — makes it wait, its TTL permitting (Toss refuses a buy beside it).
    if let Some(resting) = work.human_sell_resting(lot) {
        return Ok(HumanAddOutcome::Waits {
            code: HoldReason::HumanSellResting.code().to_owned(),
            detail: format!(
                "a person's sell {resting} of {} rests: the add goes once it ends",
                lot.instrument()
            ),
        });
    }
    // §9-5 (8th audit I1-A): a person's add passes no gate table, so the live link's room is
    // read here — none left this tick, it waits, as the runner's door holds the order when its
    // link took no frame (`OUTBOX_BACKPRESSURE`).
    if let Some(room) = work.live_room(&lot.account)
        && room < 1
    {
        return Ok(HumanAddOutcome::Waits {
            code: HoldReason::LiveOutboxFull.code().to_owned(),
            detail: format!(
                "{} - the add goes on the first tick the live outbox has room",
                live_outbox_full(room, 1)
            ),
        });
    }
    let intent_id = decision.id(lot);
    let mut evidence = request.evidence.clone();
    evidence.push(observation("human_add_qty", request.quantity)?);
    // Owner-decision 9: the add raises the lot's 1R by its own risk at the stop in force — on its
    // link as "위험 예산 X → Y" (the reducer moves the budget, `HumanAddRequested`).
    let budget = stock_position::human_add_budget(&lot.state, request.quantity, request.limit)?;
    evidence.push(observation(
        "risk_budget_from",
        lot.state.initial_risk_1r(),
    )?);
    evidence.push(observation("risk_budget_to", budget)?);
    // Owner ticket design 2026-10-19: the legs it lays after it, on its link.
    for (leg, laid) in request.legs.iter().zip(&person_legs) {
        evidence.push(observation(&format!("{}_price", laid.id), leg.price)?);
        evidence.push(observation(&format!("{}_qty", laid.id), leg.qty)?);
    }
    match emit_add(
        work,
        lot,
        &decision,
        AddRequest::Human {
            rung,
            limit: request.limit,
            qty: request.quantity,
        },
        AddPrefix::Lot,
        intent_id,
        evidence,
        OrderTerms {
            tif: request.tif,
            high_value: request.confirm_high_value,
        },
    )? {
        Added::Sent(intent) => {
            plan_person_legs(work, lot, request, person_legs)?;
            Ok(HumanAddOutcome::Sent(intent))
        }
        Added::Held(reason, detail, _) => refused(reason.code(), detail.unwrap_or_default()),
        Added::NoBudget => refused(
            HoldReason::AddRefused.code(),
            "the lot's 1R has no share left for it".to_owned(),
        ),
    }
}

/// An add's later legs laid on its lot once its first went (owner ticket design 2026-10-19,
/// `HumanLegsPlanned`): `PLANNED` ladder legs of the person's shares, the 1R raised by their risk
/// at the stop, each kept as the person's with the command's amount confirmation
/// ([`TicketLines::legs`]). The dry run before the first leg went passed, so a refusal here is a
/// defect: the call fails whole.
fn plan_person_legs(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    request: &HumanAddRequest,
    legs: Vec<RevisedLeg>,
) -> Result<(), ManageError> {
    if legs.is_empty() {
        return Ok(());
    }
    let ids: Vec<String> = legs.iter().map(|leg| leg.id.to_string()).collect();
    let ordering = work.key(
        PriorityClass::Position,
        0,
        format!("legs:{}:{}", lot.lot_id.as_str(), request.command_id),
    )?;
    reduce(
        lot,
        &PositionEvent::HumanLegsPlanned { ordering, legs },
        Quality::Healthy,
        &HoldPolicy,
    )?;
    let ticket = lot.memory.ticket.get_or_insert_with(TicketLines::default);
    for id in ids {
        ticket.legs.insert(id, request.confirm_high_value);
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
/// US lot is judged once in it (`judge::close`); the rest of the span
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

// ── §4-1 invalidation model (SWING_PM_V3) ────────────────────────────────────

/// Whether `price` closes under the invalidation line `x` by more than
/// `buffer_bps` of it: `price × 10 000 < x × (10 000 − buffer)`, exact.
pub fn x_broken(price: Price, x: Price, buffer_bps: u32) -> bool {
    i128::from(price.raw()) * i128::from(BP)
        < i128::from(x.raw()) * (i128::from(BP) - i128::from(buffer_bps))
}

/// 2026-10-29 (the lead's PM-1): whether the lot's first partial at TP1 sold a share (an
/// `EXIT_TP1_PART` sale with a fill) — the rest's break-even then stands (pm `b2be`) and no raise
/// is clipped under it any more.
fn first_part_sold(lot: &ManagedLot) -> bool {
    lot.state.exit_orders().iter().any(|(order, exit)| {
        exit.filled().raw() > 0 && intent_cause_code(order.as_str()) == Some("EXIT_TP1_PART")
    })
}

/// 2026-10-28 (coordinator D, exit x10u): whether a closing judgement's X sell of `lot`
/// (`EXIT_BY_AVG_STOP_LOSS` / `_TAKE_PROFIT`, named by its intent) sold a share — its decision then
/// stands whatever the day's settled close.
fn x_exit_sold(lot: &ManagedLot) -> bool {
    lot.state.exit_orders().iter().any(|(order, exit)| {
        exit.filled().raw() > 0
            && matches!(
                intent_cause_code(order.as_str()),
                Some("EXIT_BY_AVG_STOP_LOSS" | "EXIT_BY_AVG_TAKE_PROFIT")
            )
    })
}

/// Whether a US X-model lot's close of `date` was judged already: a print
/// read at its judgement instant, or the instant's `X_CONFIRM_NOT_READY`.
fn x_judged_on(memory: &ManageMemory, date: NaiveDate) -> bool {
    memory.x_confirm.is_some_and(|confirm| confirm.date == date) || memory.x_not_ready == Some(date)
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

    /// 2026-10-29 (EXPO, 10-28): a support-confirmed raise keeps one D1 ATR under the structure.
    /// EXPO (S04 1.10.0, cushion `X − H` 0.25 ATR): X 75.21, its band's low 76.945, 50 bp → the
    /// floor 76.5602; less the cushion 0.49 it raised the stop to 76.0702 (the stop in force
    /// 76.07, 0.36 under the average 76.43); less one ATR 1.9219 it is 74.6383 — under the
    /// average by more than an ATR, no near break-even. A cushion of an ATR or more (PM-2's) is
    /// kept; another grid's ATR floors nothing.
    #[test]
    fn a_support_raise_keeps_one_atr_under_its_structure() {
        let at = |raw: i64| Price::new(raw, 4).expect("price");
        let cushion = raise_cushion(4_900, Some(at(19_219)), 4);
        assert_eq!(cushion, 19_219);
        assert_eq!(
            protected_raise_of(Some(at(752_100)), at(769_450), 50, 4_900),
            Some(at(760_702)),
            "the cushion alone: EXPO's 76.07"
        );
        assert_eq!(
            protected_raise_of(Some(at(752_100)), at(769_450), 50, cushion),
            Some(at(746_383))
        );
        assert_eq!(raise_cushion(25_000, Some(at(19_219)), 4), 25_000);
        assert_eq!(raise_cushion(4_900, Some(at(19_219)), 2), 4_900);
        assert_eq!(raise_cushion(4_900, None, 4), 4_900);
    }

    /// 2026-10-29 (audit item 6(b); the lead's 06:5x order): a zone's `H` is `X` less the raise
    /// cushion, never under the entry's hard stop — X 1,450 less 50 is 1,400 over a stop of 1,380;
    /// a re-anchored X 1,470 less the scenario's 100 (1,370) states the stop 1,400 it kept; off its
    /// scale the stop is not read; with an entry ATR of 120 the cushion of 50 is floored at 120
    /// (1,450 − 120 = 1,330 over a stop of 1,300).
    #[test]
    fn a_zone_states_no_hard_stop_under_the_entrys() {
        let at = |raw: i64, scale: u8| Price::new(raw, scale).expect("price");
        assert_eq!(
            zone_hard_stop(at(1_450, 0), 50, None, Some(at(1_380, 0))),
            1_400
        );
        assert_eq!(
            zone_hard_stop(at(1_470, 0), 100, None, Some(at(1_400, 0))),
            1_400
        );
        assert_eq!(zone_hard_stop(at(1_470, 0), 100, None, None), 1_370);
        assert_eq!(
            zone_hard_stop(at(1_470, 0), 100, None, Some(at(140_000, 2))),
            1_370
        );
        assert_eq!(
            zone_hard_stop(at(1_450, 0), 50, Some(at(120, 0)), Some(at(1_300, 0))),
            1_330
        );
    }

    /// 2026-10-28 (coordinator B): the H4 wait's legs filled — none on a lot with no ladder leg
    /// (a pyramid add or the main entry is no leg), every leg filled otherwise.
    #[test]
    fn a_lot_with_no_ladder_leg_has_none_filled() {
        use RungKind::{Ladder, Main, Pyramid};
        use RungStatus::{Discarded, Filled, Planned};
        assert!(!legs_filled([]));
        assert!(!legs_filled([(Main, Filled), (Pyramid, Filled)]));
        assert!(legs_filled([
            (Main, Filled),
            (Ladder, Filled),
            (Ladder, Filled)
        ]));
        assert!(!legs_filled([(Ladder, Filled), (Ladder, Discarded)]));
        assert!(!legs_filled([(Ladder, Planned)]));
    }

    /// 2026-10-28 (lead decision; the owner 22:0x): every closing sell starts the cooldown — a
    /// protective stop wherever it filled — and no take-profit does.
    #[test]
    fn every_stop_exit_starts_a_cooldown_and_no_take_profit_does() {
        for cause in [
            Cause::ExitByAvgStopLoss,
            Cause::ThesisInvalidated,
            Cause::AnticipatoryStop,
            Cause::FailedBreakout,
            Cause::ProtectionDeadline,
            Cause::AfterHoursBreach,
            Cause::Rule(Rule::ProtectiveStop),
            Cause::Rule(Rule::Giveback),
            Cause::Tp1GuardStop,
            Cause::HumanStopLine,
            Cause::HumanProtect,
        ] {
            assert!(starts_cooldown(cause), "{cause:?}");
        }
        for cause in [
            Cause::ExitByAvgTakeProfit,
            Cause::ZoneRejectTakeProfit,
            Cause::BandRejectTakeProfit,
            Cause::BandUnclearHalf,
            Cause::DaySurgePart,
            Cause::Tp1Part,
            Cause::Tp2TakeProfit,
            Cause::TargetReached,
            Cause::HumanTp,
            Cause::Rule(Rule::TakeProfit1),
            Cause::Rule(Rule::TakeProfit2),
        ] {
            assert!(!starts_cooldown(cause), "{cause:?}");
        }
    }

    /// 2026-10-28 (item 7): a `pm:` sell's intent id names its cause; any other id names none.
    #[test]
    fn a_pm_intent_names_its_cause() {
        assert_eq!(
            intent_cause_code(
                "pm:lot:starter:000080:S04_SWING_BREAKOUT@1.8.0:D1_SETUP_A2_BOX_BREAKOUT_T2:DAYS:1@1792713903586830900:PROTECTIVE_STOP:1792725981618981800"
            ),
            Some("PROTECTIVE_STOP")
        );
        assert_eq!(
            intent_cause_code("pm:lot:x:EXIT_BY_AVG_STOP_LOSS:17"),
            Some("EXIT_BY_AVG_STOP_LOSS")
        );
        assert_eq!(intent_cause_code("buy:KRX:005930@1"), None);
        assert_eq!(intent_cause_code("pm:lot:x:not_a_code:17"), None);
    }

    /// FLOW-1018 §1-5 rule 4 (lead 10-18): the absorption add of a 유증 A the lot trimmed on is
    /// spared the warn freeze while A alone freezes the lot (or nothing does) — and held once a 감자
    /// B freezes it too, or when only another filing freezes it.
    #[test]
    fn an_absorption_add_is_spared_the_freeze_only_by_its_own_filing() {
        let filings = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        assert!(freeze_exempts("A", None));
        assert!(freeze_exempts("A", Some(&filings(&["A"]))));
        assert!(!freeze_exempts("A", Some(&filings(&["B", "A"]))));
        assert!(!freeze_exempts("A", Some(&filings(&["A", "B"]))));
        assert!(!freeze_exempts("A", Some(&filings(&["B"]))));
    }

    /// FLOW-1018 §1-8: a held lot's setup signals from the view's judged `STRUCTURE.SETUPS` — the
    /// pairs named with their lines and whether they fired, in the catalog's order (D1 before C4
    /// in `SETUP_TIMINGS`); a support pair (C* · D*) over the average is the protected zone
    /// candidate `[X, E]`, the highest `X` (equal `X`: the higher `E`), a breakout pair never; an
    /// unjudged fact names nothing.
    #[test]
    fn a_held_support_setup_is_the_protected_zone_candidate() {
        let px = |raw: i64| Price::new(raw, 0).expect("price");
        let mut values = BTreeMap::from([("setups_as_of".to_owned(), px(20_261_016))]);
        let mut flags = BTreeMap::from([("setups_judged".to_owned(), true)]);
        for (id, entry, invalidation, fired) in [
            ("a2_box_breakout_t2", 1_600, 1_545, true),
            ("c4_support_zone_t4", 1_560, 1_530, false),
            ("d1_box_bottom_t4", 1_550, 1_510, false),
        ] {
            values.insert(format!("{id}__entry"), px(entry));
            values.insert(format!("{id}__invalidation"), px(invalidation));
            values.insert(format!("{id}__detected_at_ns"), px(1_000));
            flags.insert(format!("{id}__fired"), fired);
            flags.insert(format!("{id}__bucket_ready"), true);
            flags.insert(format!("{id}__proximity_ok"), true);
        }
        let fact = NormalizedFact {
            provider: stock_provider::orchestrator::registry::ProviderId::new("LEVEL_MAP")
                .expect("provider"),
            route: "kr-setups".to_owned(),
            instrument: "000001".to_owned(),
            market: MarketId::Kr,
            occurred_at_ns: 1_000,
            available_at_ns: 1_000,
            ingested_at_ns: 1_000,
            revision: 0,
            quality: Quality::Healthy,
            values,
            codes: BTreeMap::new(),
            flags,
        };
        let view = |fact: NormalizedFact| TruthView {
            market: MarketId::Kr,
            instrument: "000001".to_owned(),
            delivery_seq: 1,
            decision_at_ns: 2_000,
            session: None,
            calendar_revision: "c".to_owned(),
            session_revision: "s".to_owned(),
            semantic_config_hash: "h".to_owned(),
            clock_healthy: true,
            capabilities: BTreeMap::new(),
            facts: BTreeMap::from([(CapabilityId(SETUPS.to_owned()), std::sync::Arc::new(fact))]),
            tape: None,
        };
        let judged = view(fact.clone());
        let (as_of, named) = held_setups(&judged, 0).expect("a judged fact");
        assert_eq!(as_of, 20_261_016);
        assert_eq!(
            named
                .iter()
                .map(|pair| (pair.id.as_str(), pair.fired))
                .collect::<Vec<_>>(),
            [
                ("a2_box_breakout_t2", true),
                ("d1_box_bottom_t4", false),
                ("c4_support_zone_t4", false)
            ]
        );
        let band = |over: i64| {
            held_support_band(&judged, over, px(1_570), 0).map(|(lo, hi, _)| (lo.raw(), hi.raw()))
        };
        // Over the 1,500 average: C4's X 1,530 is the highest support X; A2's 1,545 is a
        // breakout's, never a zone.
        assert_eq!(band(1_500), Some((1_530, 1_560)));
        assert_eq!(band(1_530), None);
        // D1 at C4's X 1,530 with the higher E 1,565: its band holds C4's — the pick, though C4
        // comes later in the catalog.
        let mut tie = fact.clone();
        tie.values
            .insert("d1_box_bottom_t4__entry".to_owned(), px(1_565));
        tie.values
            .insert("d1_box_bottom_t4__invalidation".to_owned(), px(1_530));
        assert_eq!(
            held_support_band(&view(tie), 1_500, px(1_570), 0)
                .map(|(lo, hi, _)| (lo.raw(), hi.raw())),
            Some((1_530, 1_565))
        );
        let mut unjudged = fact;
        unjudged.flags.insert("setups_judged".to_owned(), false);
        assert!(held_setups(&view(unjudged), 0).is_none());
    }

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
                Cause::HumanAdd,
                Cause::HumanStopRaise,
                Cause::HumanTp,
                Cause::AdverseDisclosure,
                Cause::AdverseReduce,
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
                Cause::LadderRevised,
                Cause::InvalidationJudgement,
                Cause::FailedBreakout,
                Cause::LegsWithdrawnOnZoneBreakout,
                Cause::ZoneRejectTakeProfit,
                Cause::AfterHoursBreach,
                Cause::Tp1GuardStop,
                Cause::HumanStopLine,
                Cause::LegWithdrawnBelowStop,
                Cause::LegWithdrawnByPerson,
                Cause::Tp2TakeProfit,
                Cause::BandRejectTakeProfit,
                Cause::BandUnclearHalf,
                Cause::DaySurgePart,
                Cause::Tp1Part,
            ])
            .chain(stock_strategy::playbook::pm::Invalidation::ALL.map(Cause::PlaybookInvalid))
            .chain(ZoneMark::ALL.map(Cause::Zone))
            .chain(stock_strategy::playbook::tp1::Tp1Mark::ALL.map(Cause::Tp1))
            .chain(stock_strategy::playbook::profile::ProfileMark::ALL.map(Cause::Profile));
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

    /// W2-8 (84 10-14, the deleted `test_w2_setup_axis` contracts 3, 6, 8-9): a lot is managed —
    /// and its core invalidation judged — by its support playbook at the entry, never re-derived
    /// from its candidate's pair (a breakout lot moved to a support scenario is PB-PULL's, not
    /// PB-BRK's); without a support, by its pair; a support code no playbook spells, or a scope
    /// no pair of the rule names, is no playbook at all — never the primary's (the bar notes
    /// `INVALIDATION:PLAYBOOK_UNRESOLVED`).
    #[test]
    fn a_lots_playbook_is_its_support_first_and_never_a_fallback() {
        use stock_strategy::playbook::{Playbook, of_pair};
        use stock_strategy::registry::policy::SETUP_SCOPE_PREFIX;
        let (rule, scope) = DiscoveryRule::ALL
            .into_iter()
            .find_map(|rule| {
                rule.pairs()
                    .iter()
                    .find(|&&(setup, timing)| of_pair(setup, timing) == Some(Playbook::Brk))
                    .map(|&(setup, timing)| {
                        (
                            rule,
                            format!("{SETUP_SCOPE_PREFIX}{setup}_{}", timing.short()),
                        )
                    })
            })
            .expect("a rule with a PB-BRK pair");
        assert_eq!(playbook_of(None, &rule, &scope), Some(Playbook::Brk));
        assert_eq!(
            playbook_of(Some(Playbook::Pull.code()), &rule, &scope),
            Some(Playbook::Pull),
            "the support scenario's playbook, not the pair's"
        );
        assert_eq!(playbook_of(Some("PB-NOT-A-PLAYBOOK"), &rule, &scope), None);
        assert_eq!(
            playbook_of(None, &rule, &format!("{SETUP_SCOPE_PREFIX}NOT_A_SETUP_X")),
            None
        );
    }

    /// §9-3 X3: a person's lot is granted the rule of the playbook they chose — by its pin
    /// (`HUMAN_MANUAL`) and its kept code, never by its package — which reads its playbook back
    /// from that code; a package's own rule stands for every lot of it, and a lot of any other
    /// package with no rule is granted none.
    #[test]
    fn a_persons_lot_is_granted_its_chosen_playbooks_rule_alone() {
        use stock_strategy::playbook::Playbook;
        let human = super::super::human::HUMAN_MANUAL;
        for (playbook, rule) in [
            (Playbook::Pull, DiscoveryRule::D1SetupsPullbackV1),
            (Playbook::Brk, DiscoveryRule::D1SetupsBreakoutV2),
        ] {
            assert_eq!(rule_of(None, human, Some(playbook.code())), Some(rule));
            assert_eq!(
                playbook_of(Some(playbook.code()), &rule, "CMD-cmd_7_desk"),
                Some(playbook)
            );
        }
        assert_eq!(
            rule_of(None, human, None),
            None,
            "a person's lot without a playbook stays a ladder lot"
        );
        assert_eq!(rule_of(None, human, Some(Playbook::Mom.code())), None);
        assert_eq!(
            rule_of(None, "S04_PULLBACK_SWING", Some(Playbook::Pull.code())),
            None,
            "a kept code grants nothing to another package's lot"
        );
        assert_eq!(
            rule_of(
                Some(DiscoveryRule::IntradayMomentumV1),
                "S04_PULLBACK_SWING",
                None
            ),
            Some(DiscoveryRule::IntradayMomentumV1)
        );
    }

    /// Every zone mark's code reads back to it, and its record's one-hot label names its event.
    #[test]
    fn zone_marks_read_back() {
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

    /// PB-BRK 실패 돌파 (2026-10-29, the position-management audit's #8): pivot 10,000, the D1
    /// ATR at entry 100 — the line 10,000 − ⌈50⌉ = 9,950. The breakout M1 bar (low 9,900, a long
    /// wick) closed over the pivot before the fill and is frozen. An M15 close under the line is
    /// nothing now; the breakout day's D1 close 9,960 is no failure, 9,940 is — and the D1 close of
    /// the day before the breakout never counts; no ATR at entry, no D1 since, or a PB-BRK-PB entry
    /// (a D1 close over the pivot before the fill): never.
    #[test]
    fn a_breakout_fails_on_a_d1_close_under_half_an_atr_below_its_pivot() {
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
        let pivot = p(10_000);
        let found = breakout_bar(pivot, first, &[], &m1);
        assert_eq!(
            found,
            BreakoutBar::Found {
                low: p(9_900),
                end_ns: t0 + 2 * minute
            }
        );
        let BreakoutBar::Found { end_ns, .. } = found else {
            unreachable!("found above")
        };
        let mark = BreakoutMark {
            pivot,
            bar: Some(found),
        };
        let atr = Some(p(100));
        let day = minute * 60 * 24;
        let close_of_day = end_ns + 6 * 60 * minute;
        assert!(!d1_breakout_failed(Some(&mark), None, atr));
        assert!(!d1_breakout_failed(
            Some(&mark),
            Some((p(9_960), close_of_day)),
            atr
        ));
        assert!(d1_breakout_failed(
            Some(&mark),
            Some((p(9_940), close_of_day)),
            atr
        ));
        assert!(
            !d1_breakout_failed(Some(&mark), Some((p(9_800), end_ns - day)), atr),
            "the day before the breakout"
        );
        assert!(!d1_breakout_failed(
            Some(&mark),
            Some((p(9_940), close_of_day)),
            None
        ));
        let pb = BreakoutMark {
            pivot,
            bar: Some(BreakoutBar::AfterConfirmed),
        };
        assert!(!d1_breakout_failed(
            Some(&pb),
            Some((p(9_000), close_of_day)),
            atr
        ));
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
            true_breakeven_done: false,
        };
        assert_eq!(
            pm::raise(&pm::params(PmVariant::Brk), &facts),
            Some((p(11_100), RaiseReason::MovingAverage))
        );
        assert_eq!(playbook_risk(Some(p(10_030)), average), None);
        assert_eq!(playbook_risk(None, average), None);
    }

    /// The receipt gap's spelling (lead 6e 10-15, 84): a protective handoff's wait is the
    /// refusal's head, and `"<detail>: <intent>"` — the kept-`BUY` detail the desk words, the
    /// venue code a permanent reject carries, else the head itself.
    #[test]
    fn a_refused_protective_sells_wait_is_its_head_then_its_detail_and_intent() {
        let wait = |refusal: &str| refusal_wait(refusal, "pm:lot:HUMAN_PROTECT:1");
        let spelled = |code: &str, cause: &str| (code.to_owned(), cause.to_owned());
        assert_eq!(
            wait(
                r#"{"venue":"TOSS","class":"MARKET_STATE","refusal":"OPPOSITE_ORDER_PENDING","code":"OPPOSITE_BUY_KEPT","msg":"x"}"#
            ),
            spelled(
                "OPPOSITE_ORDER_PENDING",
                "OPPOSITE_BUY_KEPT: pm:lot:HUMAN_PROTECT:1"
            )
        );
        assert_eq!(
            wait(
                r#"{"venue":"TOSS","class":"MARKET_STATE","refusal":"OPPOSITE_ORDER_PENDING","code":"opposite-pending-order-exists","msg":""}"#
            ),
            spelled(
                "OPPOSITE_ORDER_PENDING",
                "OPPOSITE_ORDER_PENDING: pm:lot:HUMAN_PROTECT:1"
            )
        );
        assert_eq!(
            wait(
                r#"{"venue":"KIS_PAPER","class":"PERMANENT_REJECT","refusal":"PERMANENT_REJECT","code":"APBK0919","msg":"x"}"#
            ),
            spelled("PERMANENT_REJECT", "APBK0919: pm:lot:HUMAN_PROTECT:1")
        );
        assert_eq!(
            wait(r#"{"reason":"QUOTE_UNUSABLE","detail":"x"}"#),
            spelled("QUOTE_UNUSABLE", "QUOTE_UNUSABLE: pm:lot:HUMAN_PROTECT:1")
        );
        assert_eq!(
            wait("NOT_SENT"),
            spelled("NOT_SENT", "NOT_SENT: pm:lot:HUMAN_PROTECT:1")
        );
    }
}
