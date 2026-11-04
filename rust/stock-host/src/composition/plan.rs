//! Entry planning and capital arbitration (Shadow runner S-6): the step
//! between a triggered entry and the order the host reserves capital for.
//!
//! [`plan`] takes the tick's [`EntryIntentDraft`]s (the scan's triggers) and
//! returns what the tick commits for them: the [`ExecutionPlan`]s to reserve,
//! the candidate moves to apply, the `IMP-70` §15 rows of the refusals, the
//! one capital arbitration of the batch and its decision-tape links
//! (`WAVE2_CONTRACT` §0 step 5). It is pure — no clock, no I/O, no SQL, no
//! `HostService` (§4): the runner reads the account through
//! `HostService::capital_view` ([`PlanAccount::from_view`]), the market facts
//! off the tick's views, and hands the result to `HostService::commit_tick`.
//!
//! **A refusal never reaches the durable layer** (§3). Every condition under
//! which `commit_tick`, `reserve` or `ExecutionPlan::order` would refuse a plan
//! — the outbox bound included — is judged here first and becomes a row; a
//! plan is emitted only after `ExecutionPlan::order` accepted it. `commit_tick`
//! checks again, and a refusal there is a defect of this module.
//!
//! **One draft's refusal is that draft's.** A condition of a draft's own
//! package or data refuses that draft with a row and a release, and the rest
//! of the batch plans on: a `TRIGGERED` entry is never stepped again, so a
//! batch refused as a whole would leave every co-triggered candidate stuck.
//! [`PlanError`] is kept for breaks of the runner's contract (gate 0), which
//! no later tick can cure.
//!
//! # Inputs
//!
//! | input | what the planner reads |
//! |---|---|
//! | `drafts` | the scan's triggers of this tick, in any order |
//! | `candidates` | the scan's registry after the tick's views: each draft's record |
//! | `active` | the active set the scan runs: each package's hash, version and `capital_policy` |
//! | [`PlanAccount`] | one account's [`AccountSnapshot`] and every new-risk gate of `HostService::capital_view` |
//! | [`PlanMarket`] | per instrument: market, session, latest market event, quote, ADV, sector, Family |
//! | [`PlanPolicy`] | concentration limits, the venue's fee schedule and its preflight quote tolerance |
//! | `mode`, `at` | the execution mode the plans are handed off under; the decision instant |
//! | `frame_budget` | how many intents the execution outbox still takes this tick |
//! | `seq` | the runtime's single `engine_delivery_seq` cursor, after the scan (`IN-0021`) |
//!
//! # Gates
//!
//! Drafts are judged in the order of their `ENTRY_PM_INTENT` link's
//! [`OrderingKey`] — the arbitration order — and each draft stops at the
//! first gate that refuses it. Every refusal after gate 0 writes the draft's
//! row and releases its trigger.
//!
//! | # | gate | refuses with |
//! |---|---|---|
//! | 0 | the runner's contract: the mode may hand off; no draft's links lie past the cursor; the snapshot and the fee schedule are the account's; each draft's pin, scenario and entry link name one decision taken at `at`, under a package the active set holds at the pinned hash and version; one draft per candidate and per entry key; a positive quote tolerance | [`PlanError`] — the whole batch, nothing applied |
//! | – | the candidate's record is still the draft's trigger: open, `TRIGGERED` on the draft's scenario, not before its floor, before its expiry | [`SkippedDraft`] — no row, no move |
//! | 1 | the draft's intent is registered already | `MarkOrdered` only |
//! | 2 | account: kill `ENGAGED`/`UNREADABLE`, new risk paused, clock health, draining | `SAFETY_DENY` |
//! | 3 | package: a capital policy other than `RISK_BASED` or `TARGET_WEIGHT` (`UNSUPPORTED_CAPITAL_POLICY`), a risk budget with no rate (`UNSUPPORTED_RISK_BUDGET`), an accumulation plan other than [`ACCUMULATION_PLANS`] (`UNSUPPORTED_ACCUMULATION_PLAN`) | `SAFETY_DENY` |
//! | 3 | facts: none for the instrument (`MISSING`), another market's (`MARKET_MISMATCH`, `UNSUPPORTED`), scenario prices or ADV off the account's money scale (`SCALE_MISMATCH`, `UNSUPPORTED`), a negative ADV (`CONFLICTED`) | `DATA_NOT_READY` |
//! | 3 | instrument: session neither `REGULAR` nor its pre-open order window ([`InstrumentFacts::pre_open_orders`], FIX-1021 A3), or unknown; broker truth not `MATCHED` within five minutes (`stock_features::truth_admits_new_risk`); held (`INSTRUMENT_HELD`), with a working BUY (`INSTRUMENT_WORKING`), or sized earlier in the batch (`INSTRUMENT_TAKEN` — arbitration may still refuse that one); no price stop (`RISK_BASED` only — ACCUMULATE has none, §7-2) | `SAFETY_DENY` |
//! | 3 | A11 공시 하드블록 (`disclosure.rs`, every package — `STRATEGY.md` §5-1 applies the HARD_GATE to ACCUMULATE too): a block-grade DART filing in the 90 days before the decision date (`DISCLOSURE_BLOCK`) | `SAFETY_DENY` |
//! | 3 | A11's input cannot show the window clear — no admissible snapshot, the instrument unlisted, the feed short (`DISCLOSURE_UNKNOWN`; a market without the rule, US, passes) | `DATA_NOT_READY` |
//! | 3 | `STRATEGY.md` §2 종목 상태 · §5-1 A16 (`runner_inputs.rs`, every package): a KRX HARD designation — 관리 · 투자위험 · 투자경고 · 거래정지 · 정리매매 — in the instrument's `kr_status` observation of the decision's date (`DESIGNATION_BLOCK`) | `SAFETY_DENY` |
//! | 3 | A16's input cannot decide — no observation of the date, a field missing, a code outside the table (`DESIGNATION_UNKNOWN`; a market without a designation source, US, passes) — except a replay with no observation at all, which records `designation_unobserved` and passes | `DATA_NOT_READY` |
//! | 4 | the chase limit cannot be placed; the limit is not above the stop; the stop is wider than 8 % of the limit (`STOP_TOO_WIDE`) — a `SWING_PM_V3` package's width is the §4-1 rule ("§4-1 invalidation model": over its cap recorded `stop_over_cap`, not refused, 2026-11-03); reward/risk below 1.5 is stamped `rr_below_floor`, not refused (decision h) | `SAFETY_DENY` |
//! | 4 | the 1R budget sizes below one share | `CAPITAL_DENY` (policy) |
//! | 5 | ADV 1 % leaves below one share (a spread above 50 bp of the mid is stamped `spread_above_cap`, not refused — decision h) | `LIQUIDITY_DENY` |
//! | 5 | the notional cap leaves below one share | `CAPITAL_DENY` (policy) |
//! | 5 | a new instrument of a sector in which the account already holds, is buying or sized earlier this tick [`SECTOR_HOLD_CAP`] distinct instruments (`SECTOR_HOLD_CAP{sector=…,held=…}`, before the size; an instrument of no sector is not capped) | `CAPITAL_DENY` (policy) |
//! | 5 | the standing rank ([`PlanInput::rank`], after the size): better-ranked candidates waiting near their lines hold first tranches and the free cash less the tick's earlier requests (in the capital order) and those holds buys under half the request's shares (`GATE_RANK_RESERVED{rank=…,above=…,reserved=…}`, "Capital priority"); fewer than it asks but at least half, it buys what the cash pays (`cash_clipped_from_qty`, FIX-1025 C5; the half, lead decision 2026-10-28) | `CAPITAL_DENY` + `COMPETING_OPPORTUNITY` (policy) naming the best holder |
//! | 6 | no holder above, and the free cash less the tick's earlier requests buys under half the request's shares (2026-10-28 — not one share before): the request goes to the arbitration whole, which denies it (`INSUFFICIENT_CASH`, FIX-1025 C5) and the planning pass drafts it again once the account's free cash grew; whether the whole plan fits is recorded (`plan_fits_cash`), never refused | `CAPITAL_DENY` (capital) + `COMPETING_OPPORTUNITY` naming the earlier grant |
//! | 4T | `TARGET_WEIGHT`: no decided `HIDDEN_GEM.GRADE` | `DATA_NOT_READY` |
//! | 4T | `TARGET_WEIGHT`: the limit cannot be placed; grade `C`; the tranche sizes below one share (`CAPITAL_DENY`), ADV 1 % leaves below one share (`LIQUIDITY_DENY`), the 10 % name cap or the 40 % sum of names above 5 % leaves none (`CAPITAL_DENY`) — see "ACCUMULATE sizing" | as named |
//! | 4T | `TARGET_WEIGHT` sized: `ACCUMULATE_UNMANAGED` — no ACCUMULATE lot management exists yet, so the sized tranche is stated and not ordered | `SAFETY_DENY` |
//! | 6 | the outbox's frame budget is used by the batch's earlier grants (`OUTBOX_BACKPRESSURE`) | `SAFETY_DENY` |
//! | 6 | the batch's arbitration refuses the request | `CAPITAL_DENY` (capital), with `COMPETING_OPPORTUNITY` when the request alone would have been granted |
//! | 7 | `ExecutionPlan::order` refuses the plan | [`PlanError::Internal`] — a defect |
//!
//! **The table decides** (S6 E4a, judgment-layer design map I): gates 1–5
//! of a trigger are `strategies/judge/gate.toml`'s rows on `request`, class
//! `E`, decided by the one interpreter ([`gate`]) in this order — this
//! module's checks are the rows' host predicates and word their records; the
//! feature layer's state columns decide broker truth, A11, A16, the market
//! event, the quote and VI ([`GateInput::sources`]) — FIX-1021 §2-4: an entry's
//! rows are the order's safety set and its selection, never the quote's or the
//! market event's age or VI (a resting limit needs none of them), and no
//! session latch (a refusal waits for the next planning pass); a Shadow
//! batch's broker-truth refusals within [`TRUTH_HOLD_NS`] of the first are
//! held ([`PlanBatch::held`], [`GateInput::holds`]) instead of written. A defect
//! of the gate on one draft — the table decided what the planner cannot
//! apply — refuses that draft alone (`PLAN_GATE_DEFECT`,
//! [`PlanBatch::defects`]); the batch plans on (§7 F-7). The state columns'
//! records are worded from the feature layer's own matrix (`gate.rs`), never
//! from a second reading here.
//!
//! `WAVE2_CONTRACT` §6's sizing chain names `CAPITAL_DENY` for every size below
//! one share; a size the ADV clip leaves below one share is refused
//! `LIQUIDITY_DENY` here instead — the more precise §15 reason, since the cash
//! was there and the market's depth was not.
//!
//! **One path for a preview.** `judge_one` judges one draft through gates
//! 0–5 with the functions [`plan`] runs — the batch checks, `prepare`, the
//! gate table — for a reader that previews a decision without planning it (the
//! gate preview, `plan/impl/STR-31-setups.md` 5a): the sized request or the
//! refusal, nothing written, no sequence value taken. The record's standing
//! (`–`, 1), arbitration (6) and the order (7) are outside it.
//!
//! # Setup entries
//!
//! A setup package's draft (its discovery rule creates candidates from
//! `STRUCTURE.SETUPS` pairs, `plan/impl/STR-31-setups.md` §2–§4) names its
//! pair by its structural scope (`DiscoveryRule::pair_of_scope`). Its order is
//! a `DAY` limit as every entry's, priced from the scenario's `E`: a T4 pair's
//! rests at `E` and never above it (an unfilled one ends, the candidate goes
//! back to `WATCH` and fires again a later session — `manage.rs`
//! `ENTRY_ORDER_ENDED_UNFILLED`); every other timing's chases up to its rule's
//! archetype cap (`DiscoveryRule::entry_archetype`: breakout 300 bp, recovery
//! 150 bp, pullback 100 bp) in place of the Family's, which Family v0 does
//! not classify. A T3 order — the session after its confirming close — is
//! stamped `t3_next_session`. One position per instrument holds for every
//! pair and package (STR-31 §2-1): a second pair's signal on an instrument
//! held, working or sized earlier in the batch is refused by name
//! (`INSTRUMENT_HELD`, `INSTRUMENT_WORKING`, `INSTRUMENT_TAKEN`).
//!
//! The ladder pairs (C4 · D2 · D3 on T4,
//! `stock_strategy::swing_ladder::SETUP_LADDER_PAIRS`, §4 "Ladders") are
//! sized as one plan of equal tranches at `E`, `⌊(E + X)/2⌋` and
//! `⌊X + (E − X)/4⌋` on the tick grid, each strictly above the scenario's `X`
//! (`plan_setup_ladder`; no `X` = `NO_INVALIDATION_LINE`): `Σ qᵢ (pᵢ − H) ≤ 1R`
//! within the notional cap and ADV 1 %, a pure function of the frozen
//! `(E, X, H)` — fixed at discovery, so a trigger the next session plans the
//! same legs and nothing is added below them. The request is the first
//! tranche, a `DAY` limit at `E`, which moves the candidate as any entry; the
//! legs ride on the lot ([`PlanBatch::setup_ladders`]) and follow the band and
//! re-arm rules (`manage.rs`, "Invalidation model"). The capital link states
//! `x_line`, `planned_qty`, `planned_notional`, `planned_risk`,
//! `conditional_claim` and `planned_rungs_ladder`. A setup package takes no
//! starter since 10-28 ([`takes_starter`]).
//!
//! **Every other entry of a V2-ladder package is staged** (2026-10-29, 정민님 "3차진입까지",
//! [`size_entry_half`]): a package pinning `SWING_INVALIDATION_LADDER_V2` buys its first
//! tranche at the draft's own limit and lays up to two legs under it at the scenario's frozen
//! supports (else the ATR fallback), each at least 0.75 D1 ATR under the tranche above and never
//! under `X`, 2:1:1, `Σ qᵢ (pᵢ − H) ≤ 1R`; the legs ride on the lot as a setup ladder's do.
//!
//! A pair a `SWING_PM_V5` ladder profile governs in the account's market
//! (`plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile', 정민님 2026-10-12 —
//! first C3 in KR) is sized by [`size_profile_ladder`] instead: the same
//! prices, money weights (2:1:1, leg 1 the largest — [`PROFILE_LADDER_WEIGHTS`],
//! 정민님 2026-10-25 "1차 비중은 2:1:1"; the packages' declared 1:2:2 is replaced
//! here), the planned
//! loss `L` = the base × the entry's rate in place of the 1R (the setup-type table's T-III rate
//! × grade × sector role on `SETUP_TYPE_RISK_TIERS_V1`, FLOW-1018 §1-4; only a flat-rate budget
//! whose `SWING_PM_V5` profile states `loss_pct` takes that, grade-stepped) — no §5-3 axis, no
//! reward/risk, no macro dial — within the profile's notional cap and ADV 1 %,
//! gate 4 at the profile's stop-width cap. The ATR of the leg-gap rule is the
//! scenario's own (its cushion `X − H` ÷ `hard_stop_cushion_atr`, the factory's
//! ATR rounded up to the tick), so the legs are a pure function of the frozen
//! `(E, X, H)`. The lot's budget is the plan's planned loss
//! ([`LadderOrigin::Profile`]); the capital link adds `ladder_profile_loss`,
//! `ladder_profile_unit` and, when they bound it, `ladder_notional_capped` /
//! `ladder_order_capped`. Legs 2–3 take nothing from new entries' cash (v1.15-b
//! rule 3).
//!
//! # Capital priority
//!
//! 정민님 2026-10-11: capital goes by measured per-setup expectancy, a
//! preregistered order until measured, with a concurrency cap per setup
//! (`plan/impl/STR-31-setups.md` §5; [`SetupCapital`], the deployment's pinned
//! `stockbot_setup_priority.v1` table and the account's lots by pair scope).
//! Within one tick drafts are
//! judged and arbitrated in the capital order — by the playbook card's grade, then the sector
//! composite (정민님 2026-10-20, `role`: the card's score, the 3-month RS against the sector and
//! the ADV, each a percentile within the sector among the tick's drafts, weighted 50 · 30 · 20 %
//! [U]; an entry with an input unknown after the known ones of its grade, its cause stated), then
//! the score across every draft (`capital_order`), then the entry key (lead 46 L5: no
//! setup-first class and no table rank in the order; the row is stated on the capital link). The
//! sector role (FLOW-1018 §1-4) sizes an entry; it orders nothing. An account holds at most
//! [`SECTOR_HOLD_CAP`] distinct instruments of one sector — held, with a working BUY or sized
//! earlier in the tick (gate 5, `SECTOR_HOLD_CAP{sector=…,held=…}`, `CAPITAL_DENY`; an
//! unclassified sector is not capped). `arbitrate` orders by key
//! alone, so a batch with a setup draft, or one the grade put out of entry-key order, is
//! arbitrated under keys minted from the cursor in that order; any other keeps its entry keys
//! (the batch it always was). There is no per-pair concurrency cap
//! (정민님 2026-10-13 03:0x, `plan/impl/STR-32-playbooks.md` §0-1): the account
//! limits alone arbitrate. The capital link states `capital_rank`,
//! `capital_value_ppm`, `capital_source_<source>`, `measurement_insufficient`
//! (or `priority_row_missing`), `setup_cap` and `setup_open`, and
//! `setup_cap_reached` = 1 when the pair's open lots already reach its row's
//! `max_concurrent` ([`DEFAULT_SETUP_CAP`] without a row) — a record, not a
//! refusal. Starters ([`plan_starters`]) follow the same order.
//!
//! **Across ticks the standing rank decides** (정민님 2026-10-21 "몇분에 걸쳐 흩어져 신호가
//! 들어와도 … 미리 순위를 정해둬야지"; `plan/rank.rs`, the runner's `runner/rank.rs`): the account's
//! ready candidates are ranked beforehand in the same order — grade, the sector composite among
//! the table's candidates of the sector, the score, then the candidate id (no entry key exists
//! before a trigger) — and a trigger may use only the free cash left after the tick's earlier
//! requests and the first tranches the better-ranked candidates still waiting near their entry
//! lines hold ([`RankTable`], [`RankHold`]: the planner's own gate-4/5 sizing of each, legs 2–3
//! never reserved — `hold_request`). The holds of the tick's own drafts are the batch's (its
//! arbitration is the one above), and a holder on an instrument the account holds or buys, or
//! past the seats [`SECTOR_HOLD_CAP`] leaves its sector, holds nothing. A request that does not
//! fit buys the whole shares the cash left pays (FIX-1025 C5, D6, in the capital order of both
//! sides before gate 6); one that buys not one is refused — `CAPITAL_DENY` +
//! `COMPETING_OPPORTUNITY` naming the best holder, `GATE_RANK_RESERVED{rank=…,above=…,reserved=…}`
//! — and released, so it fires again
//! once a hold frees (the holder leaves reach, closes, expires, is invalidated or enters). A
//! granted draft the table ranks states `standing_rank`, `standing_holders_above`,
//! `reserved_above` and `cash_after_rank` on its capital link (`capital_rank` is the setup
//! table's row, above). The tick's earlier requests count at their request, before the
//! arbitration — a request the kernel then denies is still counted: never a hold given away.
//!
//! # Sizing
//!
//! Every figure is an integer at the account's money scale, which the gates
//! hold equal to the price scale (`reserve` compares them); the only division
//! is a floor, or a ceiling for the fee budget.
//!
//! ```text
//! limit       = tick_floor(entry × (10_000 + chase_bp) / 10_000)      buy limit, never above the cap
//! risk        = limit − stop                                          worst fill ⇒ loss ≤ 1R
//! width       = risk / limit                                          above 8 % refuses
//! final_mult  = clamp(rr_mult × grade × vol × regime × overheat, 0.25, 2.0)   recorded only
//! qty         = floor(capital_base × risk_ppm / (1_000_000 × risk))   risk_ppm = the entry's (RiskBudget::entry_ppm)
//! qty         = min(qty, floor(floor(ADV × 1 %) / limit))              ADV absent: not clipped, stamped
//! qty         = min(qty, floor(floor(capital_base × 30 %) / limit))    notional cap
//! fee_budget  = ceil(qty × limit × commission_rate) + (qty − 1)       every split of the order covered
//! requested   = qty × limit + fee_budget                              what `reserve` locks
//! ```
//!
//! `capital_base` is [`AccountSnapshot::capital_base`]. The chase cap follows
//! the instrument's Family ([`chase_archetype`]).
//!
//! **Decision h (정민님 2026-10-13 03:0x, `plan/impl/STR-32-playbooks.md`
//! §0-1): the size is the risk budget alone.** `final_mult`, each of its axes
//! and the §9 macro dial are computed and stamped on the `CAPITAL_DECISION`
//! link (`final_mult`, `<axis>_mult`, `macro_mult`, with
//! [`SIZE_MULT_RECORDED_ONLY`] = 1) and never applied; the caps left are
//! feasibility only (notional 30 % · profile 30 %, ADV 1 %, cash, tick, price
//! limit). The spread over [`MAX_SPREAD_BP`] is stamped [`SPREAD_ABOVE_CAP`]
//! and `spread_bp`, not refused, and reward/risk below 1.5 is stamped
//! [`RR_BELOW_FLOOR`], not refused. `rr_mult`:
//! `(target − limit) / risk` below 3.0 is ×0.5, else ×1.0, no target ×1.0 —
//! exact. The other axes are the legacy chain
//! (`stock_data::quant::risk_sizer::final_size_multiplier`, the entry's
//! `SizeMultInputs` in `order_loop`/`observe_loop`) over
//! [`InstrumentFacts::sizing`], their product rounded to the nearest ppm:
//!
//! | axis | input (the runner's, `forecast_inputs.rs`) | rule |
//! |---|---|---|
//! | `grade` | **none** — the §3-3 conviction grade is an owner decision (`plan/impl/strategy-conformance.md`) | 1.0 |
//! | `vol` | the KR benchmark's realized annual volatility (the legacy `KospiRegime.realized_vol_annual_pct`); a US instrument's regime basis's | `clamp(target / vol, 1.0, 1.5)` — `target` the basis's own ([`BasisEvidence`]); no basis, or none measured: not ready |
//! | `regime` | the KR benchmark's trend label (`compute_trend_state`, the legacy `classify_kospi_state`); a US instrument's regime basis's — by the Family's archetype | breakout bear 0.6 · sideways 0.8; other bear 0.8 · sideways 0.9 |
//! | `overheat` | the instrument's daily RSI(14) (the legacy indicator feed) | 1.0 to RSI 70, linear to 0.6 at 85 |
//!
//! Each known axis is stamped on the `CAPITAL_DECISION` link with what it read
//! (`realized_vol_annual_pct`, `rsi_14` at scale 4, `regime_<state>` = 1), and
//! an axis whose input is not known is 1.0 stamped `<axis>_not_ready` = 1
//! (`vol_mult_not_ready`, `regime_mult_not_ready`, `overheat_mult_not_ready`)
//! — never silently.
//!
//! `vol` and `regime` read the instrument's regime basis (대표님 2026-10-06,
//! `regime_basis.rs`): KR the benchmark (`KOSPI`), US `SPY` or `QQQ` by the
//! deployment's sector table; the basis's own target — its long-run median —
//! replaces the legacy 12, and there is no default: an instant that states no
//! basis, or a basis whose target is not measured, has `vol` 1.0
//! `vol_mult_not_ready`. The link states the basis beside the axes
//! ([`BasisEvidence`]): `regime_basis_<id>` = 1 (`kospi`, `spy`, `qqq`),
//! `regime_basis_bars` (the window read), `regime_basis_as_of`
//! (`YYYYMMDD`, its newest session), `vol_target_annual_pct` at scale 4 — or
//! `vol_target_unmeasured` = 1, the basis's target not measured: `vol` is 1.0
//! `vol_mult_not_ready` while the realized volatility read is still stamped —
//! and, when the basis cannot be read, `regime_basis_insufficient` (fewer
//! than 21 bars), `regime_basis_stale` or `regime_basis_refused` (the window
//! reaches a session whose daily row was refused) = 1, or `regime_basis_trend_unread`
//! = 1 when it is read but the trend kernel decides no label (fewer than 264
//! bars). How the sector picked it: `regime_basis_no_sector` = 1 (no sector
//! known) or `regime_basis_sector_unmapped` = 1 (one the table does not
//! name), each the table's default basis (US only — a KR instrument reads the
//! market's one basis).
//!
//! The §9 macro dial ("이벤트 창 사이징 다이얼 0.5", [`MacroDial`]) is stamped and
//! no longer multiplies the budget (decision h): ×0.5 while a scheduled official
//! release's window is open (`macro_mult` = 500000), ×1.0 when the schedule
//! shows none (`macro_mult` = 1000000), and ×1.0 stamped
//! `macro_mult_not_ready` when the schedule cannot tell — 대표님's decision
//! what to apply then. A `TARGET_WEIGHT` tranche is not dialled. Market band,
//! drawdown and loss streak are abolished (`STRATEGY.md` §5-3, §8). The ADV
//! is the legacy 20-session average traded value of the indicator baseline
//! (`forecast_inputs::indicator_adv`). The 30 % cap is the policy's
//! `per_instrument_ppm` — the same number arbitration holds the request to.
//!
//! The fee budget covers the venue's rounding. The shadow venue charges each
//! fill its fee rounded up to the account's minor unit, and an order of `qty`
//! shares at or below its limit fills in at most `qty` fills, so it costs at
//! most `ceil(X) + qty − 1` where `X` is the exact fee of the whole order at
//! the limit: `n` fills round up by less than one unit each, and the sum of
//! their rounded fees is an integer below `X + n`.
//!
//! | constant | value | source |
//! |---|---|---|
//! | risk budget | `NAV_RISK_0P5PCT_V1` = 50 bp | [`RISK_BUDGETS`]; `STRATEGY.md` §6 1R = 0.5 % NAV |
//! | risk budget by setup type | [`SETUP_TYPE_RISK_TIERS_V1`]: T-I 150 · T-II 125 · T-III 100 bp at grade B, one grade step | [`SetupType`]; `plan/impl/FLOW-1018.md` §1-4 (V6 packages) |
//! | chase cap | breakout 300 bp · recovery 150 bp · pullback 100 bp | [`ChaseArchetype`]; `STRATEGY.md` §4 추격 금지 |
//! | stop width | 8 % of the limit | [`MAX_STOP_WIDTH_BP`]; `STRATEGY.md` §6 stop 폭 상한 SWING 8 % (`STOP_TOO_WIDE`) |
//! | reward/risk | below 1.5 stamped `rr_below_floor` · full 3.0 · between ×0.5, recorded only | `STRATEGY.md` §5-1 `RR_TOO_LOW` → multiplier → record (decision h) |
//! | multiplier clamp | 0.25 … 2.0 | `STRATEGY.md` §5-3 |
//! | participation | 1 % of ADV | `STRATEGY.md` §6 참여율 |
//! | spread | 50 bp of the mid, stamped only (decision h) | `WAVE2_CONTRACT` §6; mid basis = `stock_provider::quote::SPREAD_BASIS` |
//! | notional cap | 30 % of capital (`per_instrument_ppm` 300 000) | `STRATEGY.md` §6 (정민님 2026-10-13 "전 종목 30%") |
//! | sector · pending | 1 000 000 ppm (non-binding) | `STRATEGY.md` §6 경고선 |
//!
//! # §4-1 invalidation model (`SWING_PM_V3`, PLAN STR-27)
//!
//! A package whose position policy is `SWING_PM_V3` (with its X/H scenario
//! factory, `SWING_INVALIDATION_LADDER_V1` and `INVALIDATION_HARD_STOP_V1` —
//! the compiler holds the four together) is sized on the hard stop `H` (the
//! scenario's stop) and its invalidation line `X` (the scenario's
//! `structure_floor`):
//!
//! | rule | single entry ([`plan`]) | starter ([`plan_starters`]) |
//! |---|---|---|
//! | width | `(anchor − H) × 10⁶ > stop_width_cap_pct × anchor`, the anchor being the scenario's entry — not the limit — is recorded on the capital link (`stop_over_cap`, `stop_width_ppm`, `stop_width_cap_ppm`), not refused (정민님 2026-11-03; `STOP_TOO_WIDE` before): `H` stays the stop, the 1R alone sizes it | the same |
//! | reward/risk | no floor: under 3 is ×0.5, else ×1.0, no target ×1.0 — on the limit, the single entry's planned average | the same on the plan's planned average (`(target − avg) / (avg − H)`) |
//! | 1R denominator | `limit − H` | the planned average `Σ qᵢ pᵢ / Σ qᵢ` less `H`, every tranche assumed filled (`stock_strategy::swing_ladder::plan_invalidation_ladder`): `Σ qᵢ (pᵢ − H) ≤ 1R` |
//! | legs | none | strictly above `X` and below the starter; none placeable makes the plan the starter (a third) and the main entry at the trigger (two thirds), never the whole 1R at once — with no main either, the starter alone on a third |
//!
//! The starter's limit must lie above `X` (`INSIDE_INVALIDATION`) and the
//! scenario must state `X` (`NO_INVALIDATION_LINE`). The `CAPITAL_DECISION`
//! link of a starter carries `x_line`, `planned_qty`, `planned_notional` and
//! `planned_risk`. Every other package is sized as below, unchanged.
//!
//! # ACCUMULATE sizing (`TARGET_WEIGHT`, `STRATEGY.md` §7-2)
//!
//! 대표님 확정 2026-09-27: the planner sizes an ACCUMULATE package's **first**
//! tranche — the entry the package's guard triggers only when every ACC gate
//! passes — with the kernel's §7-2 chain
//! (`stock_strategy::accumulate::tranche::size_tranche`), per account:
//!
//! ```text
//! limit      = tick_floor(entry)                                  no chase: ACCUMULATE buys at or under its entry
//! target     = capital_base × target_weight_bps / 10 000
//! scheduled  = floor(target / 12)
//! mult       = clamp(grade × regime, 0.25, 2.0)                   A 1.5 · B 1.0 · C refused; regime 1.0 (no producer)
//! qty        = floor(floor(scheduled × mult) / limit)
//! qty        ≤ floor(ADV × 1 % / limit) · 10 % of capital per name · names above 5 % ≤ 40 %
//! ```
//!
//! There is no spread gate (decision h). Later tranches (one per
//! trading week, `ACCUMULATION.TRANCHE_DUE`) add to a held position, which
//! gate 3 refuses — they need the ACCUMULATE lot management that does not
//! exist yet: `manage.rs` refuses to open an ACCUMULATE lot. So a sized
//! tranche is **refused** `SAFETY_DENY` `ACCUMULATE_UNMANAGED`, its row
//! stating the sized numbers; no plan, no reservation, no order. Granting it
//! would reserve capital for a lot the tick then cannot open.
//!
//! # Arbitration
//!
//! Every sized request enters one [`arbitrate`] call on the account's one
//! snapshot, ordered by its entry link's key (`IN-0035`, `IMP-70` §8). The
//! grants are then held to `frame_budget`: once that many requests are
//! granted, every later request — granted or not — is refused
//! `OUTBOX_BACKPRESSURE` before arbitration, and the batch is arbitrated again
//! without them, so the allocation states exactly the requests that can reach
//! the venue. Arbitration decides in key order, so the requests before the cut
//! are decided as they were.
//!
//! A refused request is arbitrated again alone on the same snapshot: granted
//! alone, it lost to the batch, and its row reads `[CAPITAL_DENY,
//! COMPETING_OPPORTUNITY]` naming the candidate of the latest earlier grant
//! on the axis that refused it (any grant for cash and pending exposure, the
//! same instrument or sector for those); refused alone, it is `CAPITAL_DENY`.
//! Both carry the arbitration's precise denial as their [`CapitalDenial`].
//!
//! # Plans
//!
//! One `LIMIT` `BUY` per granted request, in arbitration order:
//!
//! | field | value |
//! |---|---|
//! | intent | [`entry_intent_id`], lot [`entry_lot_id`], the draft's pin, `SHADOW` book, `AUTO` actor |
//! | `intent_revision` | 1 |
//! | `expected_account_revision` | the snapshot's revision — every plan of the batch: `commit_tick` checks the batch against that one revision and applies the plans in order |
//! | `expected_position_revision` | 0 — the instrument holds no position (gate 3) |
//! | `purpose`, `tif` | `ADD` (new risk), `DAY` |
//! | `reservation_price` | the limit |
//! | `fee_budget` | as sized |
//! | `decision` | the draft's prefix, unchanged |
//!
//! # Candidate moves and rows
//!
//! A granted draft gets [`CandidateDirective::MarkOrdered`]; a refused one
//! [`CandidateDirective::ReleaseTrigger`], its reason the row's last code, so
//! the entry returns to `WATCH` and triggers again on later data. Every
//! refused trigger writes its row: the kernel clears a candidate's why_not
//! marker when its entry triggers, so a trigger refused again on a later tick
//! is a new decision with a row of its own. Rows are decided at `at` under the
//! draft's package pin; their evidence is the read set the trigger decided on
//! (`read_set:<digest>` and its fact ids), then `account:<id>@<revision>`,
//! then, for an arbitration refusal, `allocation:<allocation_hash>`.
//! `data_quality` is the worst of what the planner read for the instrument —
//! market event age and, where one is required, the quote; `MISSING` without
//! facts — whatever gate refused, except that a `DATA_NOT_READY` row carries
//! the quality of the read that refused it.
//!
//! # Tape links
//!
//! Each arbitrated request adds a `CAPITAL_DECISION` link under its draft's
//! `ENTRY_PM_INTENT` link; a granted one adds an `ORDER_INTENT` link under
//! that. A request refused before arbitration adds none: its path ends at the
//! entry. `engine_delivery_seq` continues the caller's cursor, incremented
//! before each link, in arbitration order; `source_seq` and the semantic
//! fingerprint are the entry link's — one decision, one fingerprint; nothing
//! names `after`, and neither link is a root, so neither names market facts.
//!
//! | link | item id | `priority_class` | numbers |
//! |---|---|---|---|
//! | `CAPITAL_DECISION` | `capital:<candidate>@<at>` | `SCENARIO` → P2 | `qty` `limit` `requested` `granted` `budget_1r` `final_mult` · the known §5-3 axes and `macro_mult` · `adv_cap_qty` or `adv_absent` · `spread_above_cap` `spread_bp` · `rr_below_floor` · `size_mult_recorded_only` · `designation_unobserved` · the axes' inputs or `<axis>_not_ready` ("Sizing") · a starter's `conditional_claim` `supports_below` `planned_rungs_main` `planned_rungs_ladder` and, with no supports, `supports_absent_<why>` |
//! | `ORDER_INTENT` | the plan's intent id — the id `ExecutionPlan::order` submits under, by which `commit_tick` pairs the plan with its link | `EXECUTION` → P1 | `qty` `limit` `fee_budget` |
//!
//! The allocation commits as `allocation:<input_digest>`, decided at `at`: the
//! same inputs committed again are the same row.
//!
//! # What the runner owes
//!
//! * `HostService::capital_view` and `HostService::commit_tick` at the same
//!   `Time`, with no intake between them: the snapshot's revision, cash and
//!   fresh-truth set are what `commit_tick` judges the plans against.
//! * One [`plan`] per account per tick: every plan of an account carries the
//!   one revision its batch was decided on.
//! * `frame_budget` = what the execution outbox still takes this tick after
//!   the manage step's frames (exits and cancels go first): the host's outbox
//!   bound less its unacknowledged frames less the frames the tick already
//!   sends.
//! * [`PlanPolicy::quote_max_age_ns`] = the quote tolerance the venue's
//!   preflight is configured with.
//! * The directives applied to the scan's registry, and the drafts' links,
//!   the batch's links, rows, allocation and plans committed in one tick.
//!
//! # Not decided here
//!
//! The starter-and-ladder split for any tranche policy but
//! [`STARTER_LADDER_POLICIES`] — one leg carries the whole 1R (a
//! `SWING_STARTER_LADDER_V1` package's starters are [`plan_starters`]', its
//! main entry and legs the starter lot's, `manage.rs`); the grade multiplier
//! (module doc, "Sizing"); the ACCUMULATE tranche's regime multiplier;
//! ordering an ACCUMULATE tranche (sized, then refused
//! `ACCUMULATE_UNMANAGED`, above); applying the moves — the runner does, on
//! the scan's registry.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate};
use stock_data::calendar::SessionState;
use stock_data::quant::risk_sizer::{
    Archetype, RegimeState, SizeMultInputs, SizeMultParams, final_size_multiplier,
};
use stock_data::regime::TrendState;
use stock_data::screen::setups::{SETUP_TIMINGS, Timing};
use stock_data::tick::round_to_market_tick;
use stock_domain::abi::SemanticAbiV1;
use stock_domain::candidate::CandidateId;
use stock_domain::capital::{CapitalPolicy, CapitalRequest, CapitalRequestBody};
use stock_domain::entry::EntryState;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::family::Family;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};
use stock_domain::quality::Quality;
use stock_domain::scenario::ScenarioEnvelope;
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::{
    AccountKey, ENTRY_BLOCK_TIER_NS, FeeSchedule, IntentId, LotId, PreflightQuote, PriceBand,
    StrategyId, StrategyIntent, TimeInForce,
};
use stock_features::{AsOf, FeatureLayer, Sources, Subject, SubjectAnchors};
use stock_judge::machines::GateState;
use stock_position::arbitration::{
    AccountId, AccountSnapshot, Allocation, ArbitrationRequest, ConcentrationLimits, DenialReason,
    PPM_DENOMINATOR, PositionExposure, RequestId, SectorId, arbitrate,
};
use stock_position::{Purpose, RungKind, Side};
use stock_provider::orchestrator::health::worse_of;
use stock_runtime::event::{EventId, EventPayloadKind};
use stock_runtime::no_trade::{
    CapitalDenial, Counterfactual, NoTradeReason, NoTradeRecord, NoTradeRecordDraft,
};
use stock_runtime::tape::{DecisionStep, NumericObservation, StepItem, StepKind, TapeLink};
use stock_runtime::trial::PackagePin;
use stock_strategy::accumulate::Grade;
use stock_strategy::accumulate::tranche::{TRANCHES, TrancheSizing, size_tranche};
use stock_strategy::candidate_tags::SelectReading;
use stock_strategy::ir::{CompiledPackage, NormalizedStrategyIr};
use stock_strategy::lifecycle::{CandidateRegistry, ScenarioFactory};
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::ai_selection::{
    AI_FALLBACK_RULE, AiAdmission, AiReading, GATE_AI_NOT_FINAL,
};
use stock_strategy::playbook::earnings::{AI_EARNINGS_DEFER, EarningsView, GATE_EARNINGS_AHEAD};
use stock_strategy::playbook::profile::{
    ACCUMULATION_PAIRS, ADVERSE_ABSORB_PAIR, EVENT_BREAKOUT_PAIR, GradeBasis, Graded, SetupFamily,
    StockGrade, admits_stock_grade, admitted_in_market, grade_of, ladder_waived, profile_of,
};
use stock_strategy::playbook::score::{
    Grade as ScoreGrade, IndicatorReading, IndicatorStatus, ScoreCard,
};
use stock_strategy::policy_params::{LadderProfile, position_policy_params};
use stock_strategy::registry::policy::{
    DiscoveryKind, DiscoveryRule, EntryArchetype, X_MODEL_TRANCHE, X_MODEL_TRANCHE_V2,
};
use stock_strategy::registry::store::ActiveSet;
use stock_strategy::swing_ladder::{
    INITIAL_STOP_FLOOR_ATR_PPM, InitialStop, InvalidationLadderInput, LadderGeometry,
    LadderRefusal, ProfileLadderInput, SETUP_LADDER_PAIRS, SetupLadderInput, StarterGrade,
    StarterLadderInput, TrancheWeights, initial_stop, main_leg_qty, plan_invalidation_ladder,
    plan_profile_ladder_on, plan_setup_ladder_on, plan_starter_ladder,
};

use super::manage::{LadderOrigin, PlannedRung, StarterPlan};
use super::scan::{EntryIntentDraft, read_set_refs};
use super::setup_priority::{PriorityRow, PriorityStatus, SetupPriorityTable, planner_row};
use crate::execution::{AllocationCommit, BrokerTruthStamp, CapitalView, ExecutionPlan, KillView};

pub(in crate::composition) mod arbitration;
pub(in crate::composition) mod gate;
mod rank;
mod role;

pub use rank::{RANK_RESERVED, RankEntry, RankHold, RankInput, RankTable, standing_order};
pub use role::SECTOR_HOLD_CAP;

pub use super::manage::judge::Judgment;

// ── policy ───────────────────────────────────────────────────────────────────

/// Risk budgets a `RISK_BASED` package may reference, in basis points of the
/// capital base: `(risk_budget_policy_ref, bp)`.
///
/// `NAV_RISK_0P5PCT_V1` is registered in `stock_strategy::registry::policy`
/// as "per-name risk 1R = 0.5 % NAV" (`STRATEGY.md` §6). A reference not
/// listed here has no rate the planner could apply: the draft is refused
/// (`UNSUPPORTED_RISK_BUDGET`).
pub const RISK_BUDGETS: [(&str, u32); 1] = [("NAV_RISK_0P5PCT_V1", 50)];

/// FLOW-1018 §1-4 (T1.4, 정민님 10-18 4'): the risk table a `RISK_BASED` package may name in place
/// of a flat rate — one entry's planned loss at `H` is its [`SetupType`]'s base at grade B,
/// stepped once by its card's grade ([`ScoreCard::apply_tier`]); the sector role joins it in the
/// capital stage. Registered in `stock_strategy::registry::policy`. Packages name it from the V6
/// package step: until one does, nothing is sized by it.
pub const SETUP_TYPE_RISK_TIERS_V1: &str = "SETUP_TYPE_RISK_TIERS_V1";

/// An entry's setup type (FLOW-1018 §1-4): which base of [`SETUP_TYPE_RISK_TIERS_V1`] its planned
/// loss starts from — one judgement on its pair's ladder and timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupType {
    /// T-I 즉시 반응형: no ladder governs it and its timing is T1 · T2 · T3 · T6 — a breakout,
    /// an event, a reversal or reclaim — and every draft that is no setup pair (PB-MOM, a
    /// breakout package; a starter splits such an entry, it does not accumulate).
    Immediate,
    /// T-II 지정가 단일 진입: no ladder, timing T4 · T5 — a retest, a signal-bar pullback.
    LimitSingle,
    /// T-III 매집형 분할 사다리: a ladder governs the pair — its market's profile, or the setup
    /// ladder's equal tranches (`SETUP_LADDER_PAIRS`) — its loss counted at `H` with every leg
    /// filled at plan.
    Accumulation,
}

impl SetupType {
    /// The type of a pair on `timing`, `ladder` = a ladder governs it.
    pub const fn of_pair(timing: Timing, ladder: bool) -> SetupType {
        match (ladder, timing) {
            (true, _) => SetupType::Accumulation,
            (false, Timing::LimitAtLine | Timing::SignalBar) => SetupType::LimitSingle,
            (false, _) => SetupType::Immediate,
        }
    }

    /// The type of a draft whose setup pair is `setup` (as the planner sizes it: its profile, its
    /// ladder, its timing — a support scenario's); `None` = no setup pair.
    fn of(setup: Option<&SetupDraft>) -> SetupType {
        setup.map_or(SetupType::Immediate, |setup| {
            SetupType::of_pair(setup.timing, setup.ladder || setup.profile.is_some())
        })
    }

    /// The capital link's label: `setup_risk_type_<t_i|t_ii|t_iii>` = 1.
    pub const fn label(self) -> &'static str {
        match self {
            SetupType::Immediate => "setup_risk_type_t_i",
            SetupType::LimitSingle => "setup_risk_type_t_ii",
            SetupType::Accumulation => "setup_risk_type_t_iii",
        }
    }

    /// The base at grade B, ppm of the capital base [U] (FLOW-1018 §1-4: T-I in Minervini's
    /// 1.25–2.5 % per trade; the notional cap 30 % is the binding cap of a ~5 % stop).
    pub const fn base_ppm(self) -> u32 {
        match self {
            SetupType::Immediate => 15_000,
            SetupType::LimitSingle => 12_500,
            SetupType::Accumulation => 10_000,
        }
    }
}

/// How a `RISK_BASED` package budgets an entry's 1R.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RiskBudget {
    /// A flat rate, bp of the capital base ([`RISK_BUDGETS`]).
    Flat(u32),
    /// [`SETUP_TYPE_RISK_TIERS_V1`].
    SetupTypeTiers,
}

impl RiskBudget {
    /// The budget `reference` names; `None` = no rate here (`UNSUPPORTED_RISK_BUDGET`).
    fn of(reference: &str) -> Option<RiskBudget> {
        if reference == SETUP_TYPE_RISK_TIERS_V1 {
            return Some(RiskBudget::SetupTypeTiers);
        }
        RISK_BUDGETS
            .iter()
            .find(|(known, _)| *known == reference)
            .map(|(_, bp)| RiskBudget::Flat(*bp))
    }

    /// One entry's risk, ppm of the capital base, its card's grade step taken once: a flat rate
    /// steps in bp as it always has (`⌊bp × tier⌋`, then × 100 — every size to the share as
    /// before), the type table in ppm (exact: T-I at grade A = 187.5 bp = 18 750 ppm).
    fn entry_ppm(self, setup_type: SetupType, card: Option<&PlaybookCard>) -> u32 {
        match self {
            RiskBudget::Flat(bp) => tiered(card, bp).saturating_mul(100),
            RiskBudget::SetupTypeTiers => tiered(card, setup_type.base_ppm()),
        }
    }

    /// `ppm` held to the entry's sector `role` — the type table's alone (FLOW-1018 §1-4: an
    /// allotment, leader ×1.0, follower ×0.5); a flat rate has no role.
    fn with_role(self, ppm: u32, role: role::Role) -> u32 {
        match self {
            RiskBudget::Flat(_) => ppm,
            RiskBudget::SetupTypeTiers => {
                u32::try_from(u64::from(ppm) * u64::from(role.factor_ppm()) / 1_000_000)
                    .unwrap_or(u32::MAX)
            }
        }
    }

    /// The capital link's record of it: the type table states the entry's type, its base and its
    /// sector role ([`role::Role::record`]); a flat rate adds nothing (its links stay as they
    /// were).
    fn record(
        self,
        setup_type: SetupType,
        role: role::Role,
        evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
    ) {
        if self == RiskBudget::SetupTypeTiers {
            evidence.push((setup_type.label().into(), 1, 0));
            evidence.push((
                "setup_risk_base_ppm".into(),
                i128::from(setup_type.base_ppm()),
                0,
            ));
            role.record(evidence);
        }
    }
}

/// A package's 1R rate for a candidate of `scope` in `market` at grade B, ppm of the capital base
/// — its flat rate, or its setup type's base ([`SETUP_TYPE_RISK_TIERS_V1`]: the pair's ladder and
/// timing as its package declares them, no support scenario, no card, no sector role); `None` =
/// not a `RISK_BASED` package with a rate here. The symbol plan's tests read it (the runner's
/// counterfactual labels did until FIX-1025 B7); [`risk_rate`] is the same reading with the type.
#[cfg(test)]
pub(crate) fn risk_rate_ppm(
    ir: &NormalizedStrategyIr,
    scope: &str,
    market: MarketId,
) -> Option<i64> {
    risk_rate(ir, scope, market).map(|rate| rate.ppm)
}

/// [`risk_rate_ppm`]'s reading, whole: the rate and — on the setup-type table — the type it is
/// the base of (a flat rate has none: its rate is no type's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RiskRate {
    /// The rate at grade B, ppm of the capital base.
    pub(crate) ppm: i64,
    /// The setup type whose base it is; `None` for a flat rate.
    pub(crate) setup_type: Option<SetupType>,
}

/// [`risk_rate_ppm`] with the setup type behind it (the desk's symbol plan states it) — one
/// judgement, the planner's ([`SetupType::of_pair`]).
pub(crate) fn risk_rate(
    ir: &NormalizedStrategyIr,
    scope: &str,
    market: MarketId,
) -> Option<RiskRate> {
    let CapitalPolicy::RiskBased {
        risk_budget_policy_ref,
        ..
    } = &ir.capital_policy
    else {
        return None;
    };
    let setup_type = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .filter(|rule| rule.kind() == DiscoveryKind::Setups)
        .and_then(|rule| rule.pair_of_scope(scope))
        .map_or(SetupType::Immediate, |(setup, timing)| {
            SetupType::of_pair(
                timing,
                SETUP_LADDER_PAIRS.contains(&(setup, timing))
                    || pair_profile(ir, setup, timing, market).is_some(),
            )
        });
    RiskBudget::of(risk_budget_policy_ref).map(|budget| RiskRate {
        ppm: i64::from(budget.entry_ppm(setup_type, None)),
        setup_type: (budget == RiskBudget::SetupTypeTiers).then_some(setup_type),
    })
}

/// `ppm` of the capital base in bp, as a refusal words it: whole bp bare (`62`), a fraction to
/// its hundredths (`187.5`, `156.25`).
fn bp_text(ppm: u32) -> String {
    let (whole, hundredths) = (ppm / 100, ppm % 100);
    match hundredths {
        0 => whole.to_string(),
        h if h % 10 == 0 => format!("{whole}.{}", h / 10),
        h => format!("{whole}.{h:02}"),
    }
}

/// Accumulation plans a `TARGET_WEIGHT` package may reference:
/// `EQUAL_12_TRANCHE_V1` (`stock_strategy::registry::policy`; §7-2 "회차 12 =
/// 목표액 / 12 균등", one per trading week — 대표님 확정 2026-09-27).
pub const ACCUMULATION_PLANS: [&str; 1] = ["EQUAL_12_TRANCHE_V1"];

/// `final_mult`, and each axis of it, in millionths.
const PPM: i128 = 1_000_000;

/// Basis points in one.
const BP: i128 = 10_000;

/// `rr_mult` between the floor and full size (`STRATEGY.md` §5-1: "RR
/// 1.5~3.0 구간 0.5×").
const RR_HALF_PPM: i128 = 500_000;

/// How long before the regular session ends no new entry goes out
/// (`SESSION_CLOSING`): the lead a working order is withdrawn with
/// (`manage.rs` `ADD_CLOSE_LEAD_NS`, 60 s).
pub const ENTRY_CLOSE_LEAD_NS: i64 = 60 * 1_000_000_000;

/// How long a trigger refused only for stale broker truth or an unusable
/// quote is held `TRIGGERED` and judged again (lead 46 2026-10-13; the gate
/// table's `entry_hold_window_open`, `runner.rs` `hold_for_truth`): execd
/// reads the runner's demand within a second, answers a `PENDING_ENTRY` pair
/// first and its answer reaches the runtime within the renewal flush; `[U]`
/// prior: two answer validities.
pub const TRUTH_HOLD_NS: i64 = 30_000_000_000;

/// `final_mult`'s clamp (`STRATEGY.md` §5-3).
const MULT_MIN_PPM: i128 = 250_000;
const MULT_MAX_PPM: i128 = 2_000_000;

/// Evidence label: the §5-3 chain and the §9 dial are on the link as a
/// record only — the size is the risk budget alone (정민님 2026-10-13 03:0x,
/// decision h, `plan/impl/STR-32-playbooks.md` §0-1).
pub const SIZE_MULT_RECORDED_ONLY: &str = "size_mult_recorded_only";

/// Evidence label: reward/risk below the old §5-1 floor of 1.5 — recorded,
/// no longer a refusal (정민님 2026-10-13 03:0x).
pub const RR_BELOW_FLOOR: &str = "rr_below_floor";

/// The capital link's record of a stop over the package's width cap (정민님 2026-11-03: sized on
/// the risk budget, not refused — [`x_width_over`]); the scenario note's spelling too.
pub const STOP_OVER_CAP: &str = super::discovery::STOP_OVER_CAP;

/// The note of a draft the planning pass made (FIX-1021 A3, `runner/resting.rs`), stated on
/// its capital link: its limit is `E` itself, never a chase ([`Prepared::limit_rule`]) — it
/// rests at its line for the exchange to fill.
pub const RESTING_DRAFT: &str = "resting_pass";

/// The 1R budget in money: `capital_base × risk_ppm / 10⁶`, with no multiplier (decision h) — a
/// flat rate's `bp × 100` gives the same money to the unit.
fn risk_budget(base: i128, risk_ppm: i128) -> i128 {
    base * risk_ppm / PPM
}

/// What the §5-3 chain would have scaled the budget by — `final_mult`, stamped
/// on the link and never applied (decision h).
fn recorded_mult(context: &ContextAxes, rr_ppm: i128) -> i128 {
    (context.product_ppm * rr_ppm / PPM).clamp(MULT_MIN_PPM, MULT_MAX_PPM)
}

/// The widest stop, in basis points of the limit, a SWING entry is taken with
/// (`STRATEGY.md` §6 "stop 폭 상한 | SWING 8% … 넘으면 REJECT(STOP_TOO_WIDE)").
/// Exactly 8 % passes; one unit wider refuses.
pub const MAX_STOP_WIDTH_BP: u32 = 800;

/// The share of ADV one order may take (`STRATEGY.md` §6 참여율 1 %).
pub const ADV_PARTICIPATION_BP: u32 = 100;

/// The widest spread, against the mid, at which new risk is entered
/// (`WAVE2_CONTRACT` §6).
pub const MAX_SPREAD_BP: u32 = 50;

/// The notional cap of one position, in ppm of the capital base
/// (`STRATEGY.md` §6 "포지션 notional 캡 30% 계좌자본"; 정민님 2026-10-13 "전 종목
/// 30%로 해" — every instrument, as the ladder profiles' C3 30 %). [`PlanPolicy::v1`]
/// hands it to arbitration as `per_instrument_ppm`; the sizing reads the
/// policy's value.
pub const NOTIONAL_CAP_PPM: u32 = 300_000;

/// The why_not marker of a candidate whose card was refused under the threshold or with no
/// score (정민님 §19 ④): it stays on the watch list, rescored at its next trigger. The trigger
/// clears the marker, so the scan notes a watched candidate's fire on its draft
/// (`scan::WATCH_PROMOTED_ON_RESCORE`), and [`capital_link`] states it — on a card that
/// cleared the score only, a refused one writing its policy row instead.
pub const WATCH_BELOW_THRESHOLD: &str = "WATCH_BELOW_THRESHOLD";

/// The why_not marker of a candidate whose accumulation pair was refused for its stock's weak
/// story (`g19c3`, `GATE_LADDER_STORY_WEAK`; G2 strategy audit L6: its own mark, not the score
/// threshold's): it stays on the watch list as a score refusal does, judged again at its next
/// trigger.
pub const WATCH_STORY_WEAK: &str = "WATCH_STORY_WEAK";

/// The why_not marker of a candidate whose card the entry grades do not admit, or whose playbook
/// has no score table (`g19c4`, `GATE_GRADE_NOT_ADMITTED`; `g19c5`, `GATE_GRADE_UNGRADED`;
/// FIX-1025 C2), whose stock grade the package does not admit (`g19c6`) or that the AI selection
/// did not make a final candidate (`g19c7`, `GATE_AI_NOT_FINAL`, DESK-1101 I-4): it stays on the
/// watch list as a score refusal does, judged again at its next trigger — its own mark, not the
/// threshold's (a C card is over the threshold).
pub const WATCH_GRADE_NOT_ADMITTED: &str = "WATCH_GRADE_NOT_ADMITTED";

/// The why_not marker of a candidate whose new D3 entry the D3 filter refused (`g19c10`,
/// `GATE_D3_FILTER_HIT`, OVERHAUL-1103 O-18): it stays on the watch list as a score refusal does,
/// judged again at its next trigger — its own mark (the filter is the stock's drawdown and
/// operating profit, not a grade).
pub const WATCH_D3_FILTER_HIT: &str = "WATCH_D3_FILTER_HIT";

/// The refusal code of a new D3 entry on a stock the D3 filter hits (`g19c10`, OVERHAUL-1103 O-18).
pub const GATE_D3_FILTER_HIT: &str = "GATE_D3_FILTER_HIT";

/// The structural scope prefix of the `D3_DOWNTREND_SUPPORT_LADDER` pairs (every timing) — the
/// pairs the D3 filter judges ([`d3_filter_words`]).
pub const D3_SCOPE_PREFIX: &str = "D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_";

/// The watch list's markers ([`WATCH_BELOW_THRESHOLD`], [`WATCH_STORY_WEAK`],
/// [`WATCH_GRADE_NOT_ADMITTED`], [`WATCH_D3_FILTER_HIT`]): a candidate whose last why_not starts
/// with one waits on the watch list (`scan.rs` `watching`).
pub const WATCH_MARKERS: [&str; 4] = [
    WATCH_BELOW_THRESHOLD,
    WATCH_STORY_WEAK,
    WATCH_GRADE_NOT_ADMITTED,
    WATCH_D3_FILTER_HIT,
];

/// The sector used for an instrument whose facts name none.
pub const UNCLASSIFIED_SECTOR: &str = "UNCLASSIFIED";

/// Tranches a request plans up front: one leg carries the whole 1R
/// (module doc, "Not decided here").
const PLANNED_TRANCHES: u8 = 1;

/// How far above its entry an order may chase, by the archetype of the
/// instrument's Family (`STRATEGY.md` §4 추격 금지: "BREAKOUT 3.0%·RECLAIM
/// 1.5%·PULLBACK 1.0%").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChaseArchetype {
    /// A new boundary taken.
    Breakout,
    /// Lost territory recovered.
    Recovery,
    /// Everything else — the tightest cap.
    Pullback,
}

impl ChaseArchetype {
    /// The cap in basis points of the entry.
    pub const fn cap_bp(self) -> u32 {
        match self {
            ChaseArchetype::Breakout => 300,
            ChaseArchetype::Recovery => 150,
            ChaseArchetype::Pullback => 100,
        }
    }

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ChaseArchetype::Breakout => "BREAKOUT",
            ChaseArchetype::Recovery => "RECOVERY",
            ChaseArchetype::Pullback => "PULLBACK",
        }
    }
}

/// The chase archetype of a Family (`STRATEGY.md` §3-5 플레이북 ↔ Family,
/// §3-2b 아키타입).
///
/// | Family | playbooks | archetype |
/// |---|---|---|
/// | `F02_BREAKOUT_CONTINUATION` | S04, S08 | breakout |
/// | `F08_RECLAIM_RECOVERY` | S10, S07 | recovery |
/// | `F01_TREND_CONTINUATION`, `F04_PULLBACK_CONTINUATION`, `F06_REVERSAL` | S06, S03s, S09 | pullback |
/// | `F03`, `F05`, `F07`, `UNRESOLVED`, none known | — | pullback |
///
/// A Family no playbook maps to chases least: the tightest cap never pays
/// more than a mapped one would, and the 1R bound holds at any cap.
pub const fn chase_archetype(family: Option<Family>) -> ChaseArchetype {
    match family {
        Some(Family::F02BreakoutContinuation) => ChaseArchetype::Breakout,
        Some(Family::F08ReclaimRecovery) => ChaseArchetype::Recovery,
        _ => ChaseArchetype::Pullback,
    }
}

/// The venue-facing half of the sizing policy; every other number is a
/// constant of this module (module doc, "Sizing").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanPolicy {
    /// Arbitration's ceilings. `per_instrument_ppm` is also the sizing's
    /// notional cap.
    pub limits: ConcentrationLimits,
    /// The venue's fee schedule: the fee budget is its `BUY` commission at the
    /// limit, so a fill never costs more than the reservation holds.
    pub fees: FeeSchedule,
    /// The oldest quote an entry is planned on, in ns: the tolerance the
    /// venue's preflight holds a non-protective order's quote to
    /// (`StaleThresholds::quote_ns`, check 13), so the planner never grants
    /// an order preflight refuses for its quote's age. Positive.
    pub quote_max_age_ns: i64,
    /// A live account's declared order caps ([`LiveCaps`]); `None` for every other account.
    pub live_caps: Option<LiveCaps>,
    /// The card grades an entry is admitted at ([`EntryGrades`], FIX-1025 C1/C2): the deploy's
    /// `runner.entry_grades`, A and B unless set.
    pub entry_grades: EntryGrades,
}

/// The card grades an entry of any kind is admitted at (FIX-1025 C1·C2, 정민님 2026-10-25 "매매
/// 등급도 A,B등급만"): the deploy's `runner.entry_grades` (`shadow_config.rs`), A and B by default —
/// one set for the planning pass's seats (`runner/resting.rs`), the gate's `g19c4` (a trigger's
/// card, a starter's own), the standing rank's hold and the runner's grade floor. The score's own
/// threshold (grade D, `ScoreCard::enters`) stays the kernel's: this is the selection, not the
/// score's meaning.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct EntryGrades(BTreeSet<String>);

/// The grades an entry is admitted at by default (정민님 2026-10-25: A and B).
pub const ENTRY_GRADES: [&str; 2] = ["A", "B"];

impl Default for EntryGrades {
    fn default() -> EntryGrades {
        EntryGrades(
            ENTRY_GRADES
                .iter()
                .map(|grade| (*grade).to_owned())
                .collect(),
        )
    }
}

impl EntryGrades {
    /// The set of `grades` (each `A`, `B`, `C` or `D`, at least one).
    ///
    /// # Errors
    ///
    /// A grade outside `A`–`D`, or none.
    pub fn new(grades: impl IntoIterator<Item = String>) -> Result<EntryGrades, String> {
        let grades: BTreeSet<String> = grades.into_iter().collect();
        if grades.is_empty() {
            return Err("runner.entry_grades names no grade".to_owned());
        }
        if let Some(grade) = grades
            .iter()
            .find(|grade| !matches!(grade.as_str(), "A" | "B" | "C" | "D"))
        {
            return Err(format!("runner.entry_grades: {grade} is no grade (A-D)"));
        }
        Ok(EntryGrades(grades))
    }

    /// Whether a card of `grade` enters.
    pub fn admits(&self, grade: ScoreGrade) -> bool {
        self.0.contains(grade.code())
    }

    /// Whether a list grade spelled `code` (`A` … `D`) enters.
    pub fn admits_code(&self, code: &str) -> bool {
        self.0.contains(code)
    }

    /// The admitted grades, `A` first, joined by `·` (the refusal's text).
    pub fn spelled(&self) -> String {
        self.0
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("·")
    }
}

/// A live account's declared order caps (`[[live]]` `order_notional_cap`,
/// `daily_new_risk_cap`; `plan/impl/STAGE-BOUNDARIES.md` §9-1, lead 6e 10-14): the owner's own
/// limits, so the planner holds a request to them (`live_clip`) rather than burn an intent the
/// venue's admit refuses — the venue stays the authority (`execution::live_caps`). A clip is
/// recorded, never a multiplier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveCaps {
    /// The largest new-risk order's notional, at the account's money scale.
    pub per_order: Money,
    /// What the daily new-risk cap leaves today, at the money scale: the cap less the day's
    /// live `BUY`s handed off (`HostService::live_new_risk_today`), never below 0.
    ///
    /// One tick takes the day's room in one order: management's adds first, in the order its
    /// calls issue them (`manage::AccountGates::live_caps`, the tick's spent room carried
    /// from call to call), then the entries — the planner is given what the adds left
    /// (`runner::plan_entries`) — the triggers before the starters, each side in its capital
    /// order ([`live_clip`]).
    pub daily_left: Money,
}

impl PlanPolicy {
    /// The adopted policy: the notional cap as the instrument ceiling, the
    /// sector and pending-exposure ceilings non-binding (`STRATEGY.md` §6 —
    /// warning lines, not caps), fees and quote tolerance as the venue
    /// applies them. A non-positive tolerance is refused: preflight's own
    /// thresholds refuse one.
    pub fn v1(fees: FeeSchedule, quote_max_age_ns: i64) -> Result<PlanPolicy, PlanError> {
        if quote_max_age_ns <= 0 {
            return Err(PlanError::Policy(format!(
                "the quote tolerance must be positive, got {quote_max_age_ns}ns"
            )));
        }
        let limits = ConcentrationLimits::new(NOTIONAL_CAP_PPM, PPM_DENOMINATOR, PPM_DENOMINATOR)
            .map_err(internal)?;
        Ok(PlanPolicy {
            limits,
            fees,
            quote_max_age_ns,
            live_caps: None,
            entry_grades: EntryGrades::default(),
        })
    }
}

// ── inputs ───────────────────────────────────────────────────────────────────

/// One account as the planner reads it: the arbitration snapshot and every
/// new-risk gate (`HostService::capital_view`).
///
/// The account's market is the key's, its money scale and revision the
/// snapshot's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanAccount {
    /// The account; its market is the batch's.
    pub account: AccountKey,
    /// The one picture arbitration runs against; its revision is every plan's
    /// `expected_account_revision`.
    pub snapshot: AccountSnapshot,
    /// Kill switch: absent = inactive, unreadable = active (`STRATEGY.md` §8).
    pub kill: KillView,
    /// The engaged scoped kills ([`CapitalView::kill_scopes`]): a draft of a
    /// killed strategy or instrument is refused `KILL_SCOPE_ENGAGED`.
    pub kill_scopes: BTreeSet<String>,
    /// New risk paused by a durable control.
    pub paused: bool,
    /// Clock health refuses new risk (OPS-17).
    pub clock_blocks_new_risk: bool,
    /// The host is draining.
    pub draining: bool,
    /// Instruments held or with a working BUY.
    pub occupied_instruments: BTreeSet<String>,
    /// Every intent id registered for the account.
    pub registered_intents: BTreeSet<String>,
    /// What each held instrument's exposure in the capital base was taken
    /// from (lead 46 2026-10-13): `capital_base_mark:<instrument>:<source>:
    /// <price>:age_ns=<n>` for a market value, [`CAPITAL_BASE_AT_COST`]`:
    /// <instrument>` for one never priced — every decision's evidence says
    /// which, never hidden.
    pub capital_base_evidence: Vec<String>,
}

/// A held instrument's market value for the capital base (lead 46
/// 2026-10-13, `STRATEGY.md` §1 NAV = 예수금 + 보유 평가액): the account's held
/// quantity at the mark — in the regular session the newest trade, outside it
/// the official close (or a print newer than it). The mark's age is evidence;
/// a stale intraday mark is not treated here — §14's 15-minute staleness
/// already blocks new risk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkedHolding {
    /// Quantity × mark, at the account's money scale, rounded down.
    pub value: Money,
    /// The mark.
    pub mark: Price,
    /// `TRADE` or `D1_CLOSE` (`valuation::MarkSource`).
    pub source: &'static str,
    /// The mark's own event time.
    pub as_of_ns: i64,
}

/// Evidence code of a held instrument counted at cost in the capital base: no
/// price was ever received for it (lead 46 2026-10-13).
pub const CAPITAL_BASE_AT_COST: &str = "CAPITAL_BASE_AT_COST";

impl PlanAccount {
    /// The planner's account from the runtime's read seam, every held
    /// instrument at cost ([`PlanAccount::from_view_marked`] with no mark).
    pub fn from_view(view: &CapitalView, market: &PlanMarket) -> Result<PlanAccount, PlanError> {
        PlanAccount::from_view_marked(view, market, &BTreeMap::new(), 0)
    }

    /// The planner's account from the runtime's read seam.
    ///
    /// The snapshot is the partition `capital_view` states: free cash, the
    /// hard reservations as pending exposure, and each held instrument's
    /// exposure in the sector `market` names for it ([`UNCLASSIFIED_SECTOR`]
    /// when it names none) — its market value where `marks` has one (lead 46
    /// 2026-10-13: the capital base is the NAV, `STRATEGY.md` §1), else its
    /// cost basis, stated [`CAPITAL_BASE_AT_COST`]. `now_ns` dates the marks'
    /// ages in the evidence.
    ///
    /// A broker account's values are the broker's (FIX-1025 A9/A10, 정민님
    /// 2026-10-25): its free cash is the broker's orderable cash less the buys
    /// since that answer (the runner's `paper_cash` sets the view's before it
    /// reaches here), and a held instrument's exposure is the broker's own
    /// market value of it (`BrokerTruthStamp::market_value`, an answer still
    /// valid at `now_ns`), stated `capital_base_broker`; a mark or the cost only
    /// where the broker states none.
    pub fn from_view_marked(
        view: &CapitalView,
        market: &PlanMarket,
        marks: &BTreeMap<String, MarkedHolding>,
        now_ns: i64,
    ) -> Result<PlanAccount, PlanError> {
        let account_error = |error: String| PlanError::Account(error);
        let account = AccountKey::new(view.account_id.clone(), view.market)
            .map_err(|error| account_error(error.to_string()))?;
        let mut positions = Vec::with_capacity(view.deployed_by_instrument.len());
        let mut capital_base_evidence = Vec::with_capacity(view.deployed_by_instrument.len());
        for (instrument, cost) in &view.deployed_by_instrument {
            let id = InstrumentId::new(instrument.clone())
                .map_err(|error| account_error(error.to_string()))?;
            let broker = view
                .broker_truth
                .as_ref()
                .and_then(|rows| rows.get(instrument))
                .filter(|stamp| stamp.valid_until_ns >= now_ns)
                .and_then(|stamp| {
                    stamp
                        .market_value
                        .filter(|value| value.scale() == view.scale && value.raw() >= 0)
                        .map(|value| (value, stamp.observed_at_ns))
                });
            let notional = match (broker, marks.get(instrument)) {
                (Some((value, observed_at_ns)), _) => {
                    capital_base_evidence.push(format!(
                        "capital_base_broker:{instrument}:{}@{}:age_ns={}",
                        value.raw(),
                        value.scale(),
                        now_ns.saturating_sub(observed_at_ns)
                    ));
                    value
                }
                (None, Some(marked))
                    if marked.value.scale() == view.scale && marked.value.raw() >= 0 =>
                {
                    capital_base_evidence.push(format!(
                        "capital_base_mark:{instrument}:{}:{}@{}:age_ns={}",
                        marked.source,
                        marked.mark.raw(),
                        marked.mark.scale(),
                        now_ns.saturating_sub(marked.as_of_ns)
                    ));
                    marked.value
                }
                (None, Some(marked)) => {
                    return Err(PlanError::Account(format!(
                        "{instrument}: a market value at scale {} for an account at scale {}",
                        marked.value.scale(),
                        view.scale
                    )));
                }
                (None, None) => {
                    capital_base_evidence.push(format!("{CAPITAL_BASE_AT_COST}:{instrument}"));
                    *cost
                }
            };
            positions.push(
                PositionExposure::new(id, market.sector_of(instrument)?, notional)
                    .map_err(|error| account_error(error.to_string()))?,
            );
        }
        let snapshot = AccountSnapshot::new(
            AccountId::new(view.account_id.clone())
                .map_err(|error| account_error(error.to_string()))?,
            view.account_revision,
            view.cash_available,
            view.hard_reserved,
            positions,
        )
        .map_err(|error| account_error(error.to_string()))?;
        if snapshot.scale() != view.scale {
            return Err(PlanError::Account(format!(
                "the view states scale {} and carries money at scale {}",
                view.scale,
                snapshot.scale()
            )));
        }
        Ok(PlanAccount {
            account,
            snapshot,
            kill: view.kill,
            kill_scopes: view.kill_scopes.clone(),
            paused: view.paused,
            clock_blocks_new_risk: view.clock_blocks_new_risk,
            draining: view.draining,
            occupied_instruments: view.occupied_instruments.clone(),
            registered_intents: view.registered_intents.clone(),
            capital_base_evidence,
        })
    }

    /// The engaged scoped kill a draft of `strategy` on `instrument` falls
    /// under, as a refusal's condition (lead 46 2026-10-13).
    fn scope_block(&self, strategy: &str, instrument: &str) -> Option<String> {
        [
            format!("STRATEGY:{strategy}"),
            format!("INSTRUMENT:{instrument}"),
        ]
        .into_iter()
        .find(|scope| self.kill_scopes.contains(scope))
        .map(|scope| format!("KILL_SCOPE_ENGAGED: {scope} — new risk of the scope is refused"))
    }

    /// Which gate of the account refuses new risk, if one does.
    fn block(&self) -> Option<String> {
        let kill = match self.kill {
            KillView::Engaged => Some("ENGAGED"),
            KillView::Unreadable => Some("UNREADABLE"),
            KillView::Absent | KillView::Clear => None,
        };
        if let Some(kill) = kill {
            return Some(format!(
                "kill switch {kill}: new risk is refused (STRATEGY.md §8)"
            ));
        }
        if self.paused {
            return Some("new risk is paused by a durable control".to_string());
        }
        if self.clock_blocks_new_risk {
            return Some("clock health refuses new risk (OPS-17)".to_string());
        }
        if self.draining {
            return Some("the host is draining: only protective exits are admitted".to_string());
        }
        None
    }

    /// Whether the account takes no new risk for its kill, a pause or the
    /// clock — [`PlanAccount::block`]'s causes before draining (the gate
    /// table's `new_risk_blocked`; `draining` is the field's).
    fn new_risk_blocked(&self) -> bool {
        matches!(self.kill, KillView::Engaged | KillView::Unreadable)
            || self.paused
            || self.clock_blocks_new_risk
    }
}

/// No fixed daily limit in this market (US): [`InstrumentFacts::price_band`].
pub const NO_FIXED_LIMIT: &str = "NO_FIXED_LIMIT";
/// No previous regular session's completed D1 close to take the reference
/// price from (a gap, a new listing, no calendar day before).
pub const NO_REFERENCE_CLOSE: &str = "NO_REFERENCE_CLOSE";
/// The day's capital actions cannot state the reference: no ledger read, or
/// an action on the ex-date without its factor (a merger, a spin-off).
pub const CA_UNRESOLVED: &str = "CA_UNRESOLVED";
/// The reference or its limits could not be computed (a non-positive close,
/// a factor out of range, the tick table's refusal).
pub const REFERENCE_INVALID: &str = "REFERENCE_INVALID";

/// What the planner reads about one instrument at the decision instant.
#[derive(Clone, Debug, PartialEq)]
pub struct InstrumentFacts {
    /// The instrument's market; must be the account's.
    pub market: MarketId,
    /// The calendar's session at the instant; `None` = the calendar has no
    /// verdict.
    pub session: Option<SessionState>,
    /// The calendar's session [`ENTRY_CLOSE_LEAD_NS`] after the instant
    /// (`None` = no verdict): a regular session ending inside it holds new
    /// entries (`SESSION_CLOSING`).
    pub session_after_lead: Option<SessionState>,
    /// FIX-1021 A3: the market takes a `DAY` limit for its coming regular
    /// session now, before the open, and the day's batch is due
    /// (`runner::resting::pre_open_batch` — KR from 08:45 inside the 08:30
    /// call, the US 65 minutes before its open): an entry planned then
    /// rests for the opening auction. `false` in and after the session.
    pub pre_open_orders: bool,
    /// The latest execution-critical market event
    /// (`TruthView::execution_market_event_ns`); `None` = none observed.
    pub last_market_event_ns: Option<i64>,
    /// Top of book, when one is known.
    pub quote: Option<PreflightQuote>,
    /// Average daily traded value at the account's money scale, when known.
    pub adv_turnover: Option<Money>,
    /// Concentration bucket; `None` = [`UNCLASSIFIED_SECTOR`].
    pub sector: Option<SectorId>,
    /// The instrument's Family knowable at the instant; picks the chase cap.
    pub family: Option<Family>,
    /// The decided §3-2 grade (`HIDDEN_GEM.GRADE`) at the instant, when one
    /// is; sizes a `TARGET_WEIGHT` tranche.
    pub hidden_gem_grade: Option<Grade>,
    /// The `STRATEGY.md` §5-3 axes' inputs at the instant (module doc,
    /// "Sizing"); [`SizingContext::default`] = none known, every such axis
    /// neutral — and stamped `<axis>_not_ready`.
    pub sizing: SizingContext,
    /// The `STRATEGY.md` §9 macro event window of the instrument's market at
    /// the instant (module doc, "Sizing").
    pub macro_window: MacroDial,
    /// KRX: the session's daily price limits (하한가·상한가) from its
    /// reference price (`stock_data::order_price`, review D-5-BAND): a buy
    /// limit never rests above the upper one (KIS refuses it), and the plan
    /// carries the band to preflight check 10. `Err` = why there is none —
    /// [`NO_FIXED_LIMIT`] (US), [`NO_REFERENCE_CLOSE`], [`CA_UNRESOLVED`],
    /// [`REFERENCE_INVALID`] — stamped `upper_limit_unknown` and
    /// `price_band_unknown:<cause>` on a KR draft; nothing is refused for it.
    pub price_band: Result<PriceBand, &'static str>,
    /// KRX: the broker's own daily limits of the instrument today, from the
    /// collector's VI poll (`vi.rs` `LakeVi::broker_limits`, D-5-BAND-VI) —
    /// evidence only: when both are known and differ, the draft states
    /// `PRICE_BAND_MISMATCH:<lower>-<upper>/<llam>-<mxpr>` (the rule's, then
    /// the broker's); nothing is decided on it. `None` = not stated.
    pub broker_band: Option<PriceBand>,
    /// The `STRUCTURE.CONFLUENCE` bands around the instant (`in_*`, `sup<k>_*`,
    /// `res<k>_*`) as [`Zone`]s, or why they are not known — read for the
    /// draft's ladder legs' holds (the zone at its `E` is the feature layer's).
    pub zones: Result<Vec<Zone>, &'static str>,
    /// 2026-10-29: when the bands of [`InstrumentFacts::zones`] were knowable (the
    /// `STRUCTURE.CONFLUENCE` fact's `available_at_ns`) — the as-of a leg laid on one states
    /// ([`size_entry_half`]); `None` without the fact.
    pub zones_as_of_ns: Option<i64>,
}

/// The `STRATEGY.md` §9 macro event window ("이벤트 창 사이징 다이얼 0.5") as
/// the planner reads it (`runner_inputs.rs` `LakeInputs::macro_window`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroDial {
    /// A scheduled official release's window is open: the 1R budget × 0.5.
    Active,
    /// The schedule shows no window open: × 1.0.
    Inactive,
    /// The schedule cannot show whether one is (a required kind has no known
    /// future date, or the ledger is stale): × 1.0 — neither the dial nor
    /// "inactive" is claimed — stamped `macro_mult_not_ready` (what to apply
    /// then is 대표님's to decide).
    NotReady,
}

/// The §9 macro dial while a window is open, in ppm.
pub const MACRO_DIAL_PPM: i128 = 500_000;

/// What the planner reads of an instrument's KRX designation
/// (`STRATEGY.md` §2 종목 상태 · §5-1 A16; `runner_inputs.rs`
/// `LakeInputs::designation`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesignationGate {
    /// No designation source for the market (US: none is produced).
    NotApplicable,
    /// The observation at `observed_ns` states no HARD designation.
    Clear {
        /// The observation's instant.
        observed_ns: i64,
    },
    /// HARD designations (`stock_data::kr_status::Block::code`), observed at
    /// `observed_ns`.
    Blocked {
        /// The codes, sorted.
        blocks: Vec<&'static str>,
        /// The observation's instant.
        observed_ns: i64,
    },
    /// The input cannot decide.
    Unknown {
        /// Why.
        reason: String,
        /// An observation was read (a field missing, a code outside the
        /// table) — rather than none at all.
        observed: bool,
    },
}

/// An `f64` statistic the planner's facts carry, compared by its bits: the
/// facts stay `Eq`, and a reading is the reading, `NaN` included.
#[derive(Clone, Copy, Debug)]
pub struct Statistic(pub f64);

impl PartialEq for Statistic {
    fn eq(&self, other: &Statistic) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Statistic {}

/// What the `STRATEGY.md` §5-3 `regime_mult`, `vol_mult` and `overheat_mult`
/// read for one entry (module doc, "Sizing") — the legacy entry's
/// `SizeMultInputs` (`order_loop`/`observe_loop`): the market regime label and
/// the index's realized volatility of the legacy KOSPI feed, and the
/// instrument's daily RSI(14) of the legacy indicator feed
/// (`forecast_inputs.rs`) — and a US instrument's regime basis the first two
/// are read from (`regime_basis.rs`). `None` = not known: that axis is `1.0`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SizingContext {
    /// The §3-4 regime label (`compute_trend_state` of the market's
    /// benchmark — KR, as the legacy — or of a US instrument's regime basis).
    pub regime: Option<TrendState>,
    /// The benchmark's — or the US regime basis's — realized annual
    /// volatility, percent.
    pub realized_vol_annual_pct: Option<Statistic>,
    /// The instrument's daily Wilder RSI(14) at the instant.
    pub rsi_14: Option<Statistic>,
    /// The regime basis `regime` and `realized_vol_annual_pct` were read
    /// from, with its vol target (module doc, "Sizing"); `None` = none is
    /// stated: no vol target, `vol` not ready, nothing more stamped.
    pub basis: Option<BasisEvidence>,
}

/// The regime basis behind an instrument's `regime_mult` and `vol_mult`
/// (module doc, "Sizing"; `regime_basis.rs`): which basis the deployment's
/// table picked, what of it was read, and its vol target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BasisEvidence {
    /// The basis instrument (`KOSPI`, `SPY`, `QQQ`): the lake's raw id.
    pub basis: String,
    /// How the instrument's sector picked it.
    pub sector: BasisSector,
    /// The basis's completed daily bars in the window read (0 = none).
    pub bars: usize,
    /// The window's newest session — the reading's as-of; `None` = no bar.
    pub as_of: Option<NaiveDate>,
    /// The basis's `vol_mult` target, percent; `None` = not measured: the
    /// `vol` axis is not ready whatever was read.
    pub vol_target_annual_pct: Option<Statistic>,
    /// Why the basis gave no reading; `None` = it did (its trend label may
    /// still be undecided).
    pub not_ready: Option<BasisNotReady>,
}

/// How an instrument's sector picked its regime basis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasisSector {
    /// The market has one basis for every instrument (KR): no sector read.
    Market,
    /// The table names the sector.
    Mapped,
    /// No sector is known for the instrument: the table's default basis.
    Absent,
    /// A sector the table does not name: the table's default basis.
    Unmapped,
}

/// Why a regime basis gave no reading (`forecast_inputs::WindowRefusal`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BasisNotReady {
    /// Fewer than 21 completed daily bars in the window.
    Insufficient,
    /// The newest bar is stale (`forecast_inputs.rs`, the stale rule).
    Stale,
    /// The window reaches a session of the basis whose daily row was
    /// refused (`regime_basis.rs`, "A refused row"; `bars.rs`, "Refused
    /// sessions"): read without it, the window would not be the window.
    Refused,
}

/// The §5-3 axes besides `rr_mult` (module doc, "Sizing"): their product in
/// ppm, to the nearest, and the axes known, for the `CAPITAL_DECISION`
/// numbers — with what each axis read and the §9 macro dial.
struct ContextAxes {
    product_ppm: i128,
    numbers: Vec<(&'static str, i128)>,
    /// `(label, raw, scale)`: the inputs read (`realized_vol_annual_pct`,
    /// `rsi_14`, `regime_<state>`, a US regime basis) and an axis whose input
    /// is not known, `<axis>_not_ready` = 1 — that axis is 1.0, said so,
    /// never silently.
    evidence: Vec<(Cow<'static, str>, i128, u8)>,
}

/// `final_size_multiplier` (`stock_data::quant::risk_sizer`, the legacy
/// chain) over what the planner knows besides the reward/risk axis: grade
/// (no producer — module doc), `vol_mult`, `regime_mult` by the instrument's
/// archetype and `overheat_mult`; market band, drawdown and loss streak are
/// abolished (`STRATEGY.md` §5-3, §8) and stay `None`.
fn context_axes(facts: &InstrumentFacts) -> Result<ContextAxes, PlanError> {
    let sizing = &facts.sizing;
    // The vol target: the regime basis's own — none without a basis or when
    // it is not measured, and then the axis reads nothing (module doc,
    // "Sizing"). The kernel's default target is never read.
    let defaults = SizeMultParams::default();
    let vol_target = sizing
        .basis
        .as_ref()
        .and_then(|basis| basis.vol_target_annual_pct)
        .map(|target| target.0);
    let vol_read = sizing
        .realized_vol_annual_pct
        .filter(|_| vol_target.is_some());
    let params = SizeMultParams {
        vol_target_annual_pct: vol_target.unwrap_or(defaults.vol_target_annual_pct),
        ..defaults
    };
    let archetype = facts
        .family
        .map(|family| match chase_archetype(Some(family)) {
            ChaseArchetype::Breakout => Archetype::Breakout,
            ChaseArchetype::Recovery => Archetype::Reclaim,
            ChaseArchetype::Pullback => Archetype::Pullback,
        });
    let regime_state = sizing.regime.map(|state| match state {
        TrendState::Bull => RegimeState::Bull,
        TrendState::Sideways => RegimeState::Sideways,
        TrendState::Bear => RegimeState::Bear,
    });
    let (_, axes) = final_size_multiplier(
        &SizeMultInputs {
            grade_mult: None,
            archetype,
            regime_state,
            realized_vol_annual_pct: vol_read.map(|vol| vol.0),
            rsi_14: sizing.rsi_14.map(|rsi| rsi.0),
            rr_ratio: None,
            market_band_ok: None,
            cumulative_drawdown_pct: None,
            loss_streak: None,
        },
        &params,
    )
    .map_err(internal)?;
    let ppm = |value: f64| -> Result<i128, PlanError> {
        let scaled = (value * 1_000_000.0).round();
        if !scaled.is_finite() || scaled < 0.0 {
            return Err(internal(format!(
                "a §5-3 axis of {value} is not a multiplier"
            )));
        }
        #[allow(clippy::cast_possible_truncation)]
        Ok(scaled as i128)
    };
    // A statistic at scale 4 (the tape's integer form of an input read).
    let stat = |value: f64| -> Option<i128> {
        let scaled = (value * 10_000.0).round();
        #[allow(clippy::cast_possible_truncation)]
        (scaled.is_finite() && scaled.abs() < 1e30).then_some(scaled as i128)
    };
    let mut numbers = Vec::new();
    let mut evidence: Vec<(Cow<'static, str>, i128, u8)> = Vec::new();
    match vol_read {
        Some(vol) => {
            numbers.push(("vol_mult", ppm(axes.vol_mult)?));
            if let Some(raw) = stat(vol.0) {
                evidence.push(("realized_vol_annual_pct".into(), raw, 4));
            }
        }
        None => {
            evidence.push(("vol_mult_not_ready".into(), 1, 0));
            // Read, with no target to read it against: stated all the same.
            if let Some(raw) = sizing.realized_vol_annual_pct.and_then(|vol| stat(vol.0)) {
                evidence.push(("realized_vol_annual_pct".into(), raw, 4));
            }
        }
    }
    if let Some(state) = sizing.regime {
        evidence.push((
            match state {
                TrendState::Bull => "regime_bull",
                TrendState::Sideways => "regime_sideways",
                TrendState::Bear => "regime_bear",
            }
            .into(),
            1,
            0,
        ));
    }
    if regime_state.is_some() && archetype.is_some() {
        numbers.push(("regime_mult", ppm(axes.regime_mult)?));
    } else {
        evidence.push(("regime_mult_not_ready".into(), 1, 0));
    }
    match sizing.rsi_14 {
        Some(rsi) => {
            numbers.push(("overheat_mult", ppm(axes.overheat_mult)?));
            if let Some(raw) = stat(rsi.0) {
                evidence.push(("rsi_14".into(), raw, 4));
            }
        }
        None => evidence.push(("overheat_mult_not_ready".into(), 1, 0)),
    }
    // The §9 dial: recorded, never applied (decision h).
    match facts.macro_window {
        MacroDial::Active => numbers.push(("macro_mult", MACRO_DIAL_PPM)),
        MacroDial::Inactive => numbers.push(("macro_mult", PPM)),
        MacroDial::NotReady => evidence.push(("macro_mult_not_ready".into(), 1, 0)),
    }
    if let Some(basis) = &sizing.basis {
        basis_evidence(basis, sizing.regime.is_some(), &stat, &mut evidence);
    }
    evidence.push((SIZE_MULT_RECORDED_ONLY.into(), 1, 0));
    Ok(ContextAxes {
        product_ppm: ppm(axes.raw_multiplier)?,
        numbers,
        evidence,
    })
}

/// What a US regime basis states on the capital link (module doc, "Sizing"),
/// after the axes' own stamps; `trend_read` = its §3-4 label was decided.
fn basis_evidence(
    basis: &BasisEvidence,
    trend_read: bool,
    stat: &dyn Fn(f64) -> Option<i128>,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    evidence.push((
        format!("regime_basis_{}", basis.basis.to_ascii_lowercase()).into(),
        1,
        0,
    ));
    evidence.push((
        "regime_basis_bars".into(),
        i128::try_from(basis.bars).unwrap_or(i128::MAX),
        0,
    ));
    if let Some(day) = basis.as_of {
        let yyyymmdd =
            i128::from(day.year()) * 10_000 + i128::from(day.month()) * 100 + i128::from(day.day());
        evidence.push(("regime_basis_as_of".into(), yyyymmdd, 0));
    }
    match basis.sector {
        BasisSector::Market | BasisSector::Mapped => {}
        BasisSector::Absent => evidence.push(("regime_basis_no_sector".into(), 1, 0)),
        BasisSector::Unmapped => evidence.push(("regime_basis_sector_unmapped".into(), 1, 0)),
    }
    match basis
        .vol_target_annual_pct
        .and_then(|target| stat(target.0))
    {
        Some(raw) => evidence.push(("vol_target_annual_pct".into(), raw, 4)),
        None => evidence.push(("vol_target_unmeasured".into(), 1, 0)),
    }
    match basis.not_ready {
        Some(BasisNotReady::Insufficient) => {
            evidence.push(("regime_basis_insufficient".into(), 1, 0));
        }
        Some(BasisNotReady::Stale) => evidence.push(("regime_basis_stale".into(), 1, 0)),
        Some(BasisNotReady::Refused) => evidence.push(("regime_basis_refused".into(), 1, 0)),
        None if !trend_read => evidence.push(("regime_basis_trend_unread".into(), 1, 0)),
        None => {}
    }
}

/// The tick's market facts, by instrument id.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanMarket {
    /// Facts of every instrument a draft or a held position names.
    pub instruments: BTreeMap<String, InstrumentFacts>,
    /// The sector of each instrument the account holds that no draft names (FLOW-1018 §1-4: an
    /// open lot contends for its sector's role). Read by the role alone — the concentration
    /// bucket of a held position stays its facts' ([`PlanMarket::sector_of`]).
    pub held_sectors: BTreeMap<String, SectorId>,
    /// FLOW-1018 §1-7 '구현 10-18 — 프로필' (정민님 10-18 '재매수 대기'): the rebuy watches in force
    /// on the account's instruments, by instrument id — a swing lot's whole take-profit at a strong
    /// band's rejection, its stock graded S or A, closed; an entry of the instrument whose `E` is
    /// not under the exit's price is held (`GATE_REBUY_ABOVE_EXIT`, [`RebuyGate`]).
    pub rebuy: BTreeMap<String, RebuyGate>,
    /// 2026-10-28 (lead decision, the re-entry cooldown): the account's instruments a loss-cutting
    /// exit closed a lot of this session or the last trading session, by instrument id — no new
    /// entry of them, of any strategy (`GATE_REENTRY_COOLDOWN`, [`CooldownGate`]; the runner reads
    /// it off the closed lots, `ManageRuntime::cooldown_gates`).
    pub cooldown: BTreeMap<String, CooldownGate>,
    /// FLOW-1018 §1-1 (T1.1; lead 10-18: "잡주 거르개를 못 넘으면 등급 무관 진입 없음"): the
    /// drafts' instruments a junk rule now holds for, by instrument id — a candidate whose stock
    /// turned junk after its discovery does not enter (`JUNK_ENTRY_BLOCKED`, [`JunkHold`]). A
    /// filter not judged is absent: it holds nothing (never a pass either).
    pub junk: BTreeMap<String, JunkHold>,
}

/// One instrument the junk filter holds for now ([`PlanMarket::junk`]; the runner's
/// `junk_filter::judge_at` on the latest completed session).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JunkHold {
    /// The first holding rule's code (`JUNK_DILUTION_REPEAT` …).
    pub rule: &'static str,
    /// Every holding rule, with its cause and as-of, and the run.
    pub detail: String,
}

/// One re-entry cooldown in force (2026-10-28, [`PlanMarket::cooldown`]): the loss-cutting exit that
/// closed a lot of the instrument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CooldownGate {
    /// The closing sell's cause code (`EXIT_BY_AVG_STOP_LOSS` …).
    pub cause: String,
    /// The exit's market-local session, `YYYYMMDD`.
    pub exit_day: i64,
    /// The cooldown's last session, `YYYYMMDD` — the trading session after the exit's; `None` when
    /// the calendar could not name it (in force until it can).
    pub until_day: Option<i64>,
    /// The closed lot.
    pub lot_id: String,
}

/// The re-entry cooldown's refusal code (2026-10-28, lead decision).
pub const REENTRY_COOLDOWN: &str = "GATE_REENTRY_COOLDOWN";

/// One rebuy watch in force (FLOW-1018 §1-7 '프로필', [`PlanMarket::rebuy`]; the runner reads it
/// off the closed lot, `manage/profile.rs` `rebuy_gate`: the watch's last session not passed, its
/// support not closed broken).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RebuyGate {
    /// The exit's price (the rejection bar's close), on the lot's price scale.
    pub exit_price: Price,
    /// The exit's market-local session, `YYYYMMDD`.
    pub exit_day: i64,
    /// The watch's last session, `YYYYMMDD`.
    pub until_day: i64,
    /// The closed lot that left it.
    pub lot_id: String,
}

impl PlanMarket {
    /// The sector of `instrument`: its facts' sector, else
    /// [`UNCLASSIFIED_SECTOR`].
    fn sector_of(&self, instrument: &str) -> Result<SectorId, PlanError> {
        match self
            .instruments
            .get(instrument)
            .and_then(|facts| facts.sector.clone())
        {
            Some(sector) => Ok(sector),
            None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal),
        }
    }
}

/// Everything [`plan`] reads.
#[derive(Clone, Copy)]
pub struct PlanInput<'a> {
    /// The scan's triggers of this tick, in any order.
    pub drafts: &'a [EntryIntentDraft],
    /// The scan's registry after this tick's views.
    pub candidates: &'a CandidateRegistry,
    /// The active set the scan runs.
    pub active: &'a ActiveSet,
    /// The account every draft is planned for.
    pub account: &'a PlanAccount,
    /// Market facts of the drafts' instruments.
    pub market: &'a PlanMarket,
    /// Limits, fees and the quote tolerance.
    pub policy: &'a PlanPolicy,
    /// The mode the plans are handed off under.
    pub mode: ExecutionMode,
    /// The decision instant: the scan's, for the drafts it produced.
    pub at: Pit4,
    /// How many intents the execution outbox still takes this tick, after the
    /// frames the tick sends before this batch (module doc, "What the runner
    /// owes"). At most this many plans are granted.
    pub frame_budget: usize,
    /// The setup packages' capital order for this account (module doc,
    /// "Capital priority").
    pub setup: SetupCapital<'a>,
    /// The account's standing capital rank (module doc, "Capital priority"; 정민님 2026-10-21):
    /// a draft whose request does not fit the cash the better-ranked candidates waiting near their
    /// entry lines leave is refused `GATE_RANK_RESERVED`. `None` = no table: every draft is judged
    /// as before it (a preview, a replay without one).
    pub rank: Option<&'a RankTable>,
}

/// What the gate table reads beside the planner's input (module doc, "The
/// table decides").
#[derive(Clone, Copy)]
pub struct GateInput<'a> {
    /// The boot's tables (`Judgment::boot`).
    pub judgment: &'a Judgment,
    /// The feature layer's inputs of the drafts' instruments: the account's
    /// broker truth rows, the quote age limit, the market's sessions, and per
    /// instrument its quote, last market event, KRX VI and designation and
    /// disclosures — read where its [`InstrumentFacts`] were.
    pub sources: &'a Sources,
    /// The triggers the runner holds for their broker truth, by candidate; `None` = this batch holds nothing (a paper account, the
    /// gate preview): a refusal is written as the tag wrote it.
    pub holds: Option<&'a BTreeMap<String, HeldTrigger>>,
}

/// How an entry reaches the venue (FIX-1021 §2-2, 정민님 2026-10-21 "시나리오 세우고 주문
/// 걸어두는거"): one kind per trigger rule, decided from the rule, never per tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EntryKind {
    /// A `DAY` limit at `E` placed ahead by the planning pass (`runner/resting.rs`) — at the
    /// pre-open for the opening auction, and when the scenario is made or revised — and left to
    /// the exchange: pull-limit, pull-reclaim, reversal, retest, breakout-pullback and — 2026-10-28
    /// — breakout (its `E` the pre-breakout line inside the base; the print-at-`E` chase is gone).
    Resting,
}

/// The [`EntryKind`] of a trigger rule's spelling (`pull-limit`, `pull-reclaim`, `reversal`,
/// `retest`, `breakout-pullback`, `breakout`); `None` for a rule that is neither — an event's or
/// a momentum's, which the scan's own trigger enters.
pub(crate) fn entry_kind_of(rule: &str) -> Option<EntryKind> {
    Some(match rule {
        "pull-limit" | "pull-reclaim" | "reversal" | "retest" | "breakout-pullback"
        | "breakout" => EntryKind::Resting,
        _ => return None,
    })
}

impl EntryKind {
    /// The kind of a candidate whose card is scored on `playbook` (the feature layer's own
    /// definition of the trigger, `Prepared::playbook`), through [`entry_kind_of`]'s table.
    pub(crate) fn of_playbook(playbook: Playbook) -> Option<EntryKind> {
        entry_kind_of(match playbook {
            Playbook::Pull => "pull-limit",
            Playbook::Rev => "reversal",
            Playbook::Ret => "retest",
            Playbook::BrkPb => "breakout-pullback",
            Playbook::Brk => "breakout",
            Playbook::Evt | Playbook::Mom => return None,
        })
    }
}

/// A trigger the runner holds for its broker truth ([`PlanBatch::held`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeldTrigger {
    /// The decision instant of its first hold.
    pub since_ns: i64,
    /// The gate state it waits in (`HeldTruth`).
    pub state: GateState,
}

/// The setup packages' capital order for one account (module doc, "Capital
/// priority"; `plan/impl/STR-31-setups.md` §5): the deployment's pinned
/// table and the account's lots by pair scope.
#[derive(Clone, Copy, Debug)]
pub struct SetupCapital<'a> {
    /// The pinned table (`runner.derivations.setup_priority`); `None` gives no
    /// pair a row.
    pub table: Option<&'a SetupPriorityTable>,
    /// The account's lots that are not closed, by their candidate's
    /// structural scope — a working entry order is a lot already
    /// (`manage.rs`), so this counts the pair's open lots and working entries.
    pub open: &'a BTreeMap<String, u32>,
}

/// No lot of any scope.
static NO_OPEN_LOTS: BTreeMap<String, u32> = BTreeMap::new();

impl SetupCapital<'_> {
    /// No table and no lot: a deployment without a setup package.
    pub fn none() -> SetupCapital<'static> {
        SetupCapital {
            table: None,
            open: &NO_OPEN_LOTS,
        }
    }
}

/// A pair's concurrency cap when the table holds no row for it (§5: "Default
/// `max_concurrent` = 2 per pair per account").
pub const DEFAULT_SETUP_CAP: u32 = 2;

// ── outputs ──────────────────────────────────────────────────────────────────

/// A candidate move the runner applies to the scan's registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CandidateDirective {
    /// `TRIGGERED → ORDER_PENDING` under the intent (`ScanRuntime::mark_ordered`).
    MarkOrdered {
        /// The candidate.
        candidate: CandidateId,
        /// The persisted intent.
        intent_id: String,
    },
    /// `TRIGGERED → WATCH` (`ScanRuntime::release_trigger`), `marker` — else
    /// `reason.code()` — becoming the why_not marker.
    ReleaseTrigger {
        /// The candidate.
        candidate: CandidateId,
        /// The refusal's last reason.
        reason: NoTradeReason,
        /// The marker the refusing row releases it by, when it names one: a
        /// score refusal's [`WATCH_BELOW_THRESHOLD`] (the gate table's `g19c1`/`g19c2`,
        /// 정민님 §19 ④ — the card stays on the watch list), a weak story's accumulation
        /// pair's [`WATCH_STORY_WEAK`] (`g19c3`), a grade not admitted's or an ungraded one's
        /// [`WATCH_GRADE_NOT_ADMITTED`] (`g19c4`, `g19c5`).
        marker: Option<String>,
    },
}

/// A draft the planner left alone: its candidate's record is no longer the
/// trigger it was produced from, or the order it asks for exists already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedDraft {
    /// The draft's candidate.
    pub candidate: CandidateId,
    /// `STALE_DRAFT`, `EXPIRED_DRAFT` or `ALREADY_ORDERED`.
    pub code: &'static str,
    /// What the record said.
    pub detail: String,
}

/// What one [`plan`] call decided, for one `commit_tick`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanBatch {
    /// Plans to reserve and hand off, in arbitration order.
    pub plans: Vec<ExecutionPlan>,
    /// Candidate moves, in draft order.
    pub directives: Vec<CandidateDirective>,
    /// No-trade rows, in draft order.
    pub no_trades: Vec<NoTradeRecord>,
    /// The batch's arbitration, when a request reached it.
    pub allocation: Option<AllocationCommit>,
    /// `CAPITAL_DECISION` and `ORDER_INTENT` links, in issuance order.
    pub links: Vec<TapeLink>,
    /// Drafts left alone, in draft order.
    pub skipped: Vec<SkippedDraft>,
    /// The legs below a setup ladder's entry (module doc, "Setup entries"),
    /// by the plan's intent id: the runner opens the plan's lot with them
    /// (`EntryOpening::starter`, [`LadderOrigin::Setup`]).
    pub setup_ladders: BTreeMap<String, StarterPlan>,
    /// The hard stop a plan's lot opens with when the initial-stop floor (정민님 2026-10-22,
    /// `stock_strategy::swing_ladder::initial_stop`) put it under its scenario's, by the plan's
    /// intent id (`EntryOpening::stop`); a plan not named here opens at its scenario's stop.
    pub entry_stops: BTreeMap<String, Price>,
    /// Triggers held for their broker truth (the gate table's `g11h`), with
    /// the state each waits in: no row, no move — the runner
    /// judges them again ([`GateInput::holds`]), in draft order.
    pub held: Vec<(CandidateId, GateState)>,
    /// Held triggers whose draft no longer stands (`g0h`), with the marker the
    /// row releases them by (`TRUTH_HOLD_ENDED`): no row — the runner
    /// releases them, in draft order.
    pub released: Vec<(CandidateId, String)>,
    /// The drafts a defect of the gate refused (module doc, "The table
    /// decides"): the defect's code (`PLAN_GATE_DEFECT`)
    /// and its row's condition, for the operator — each is also the draft's
    /// row and release, in draft order.
    pub defects: Vec<(CandidateId, &'static str, String)>,
    /// FIX-1025 B6: the playbook card each draft past gate 0 was judged on — the one that ordered,
    /// sized and gated it (`Prepared::card`) — in draft order, for the runner's day records: a
    /// candidate whose scenario formed and triggered in one tick is a trigger no list preview saw.
    /// A draft with no card (no score table, facts it cannot size) is not in it. Beside each card,
    /// the stock grade the gate judged the draft on and its record (DESK-1101 P1-1), and what the
    /// supply said of its rows ([`CardCauses`], the runner's `card_day` file).
    pub cards: Vec<(CandidateId, ScoreCard, EntryStockGrade, CardCauses)>,
}

/// Why a [`plan`] call refused as a whole: the runner's contract is broken
/// (gate 0). Nothing is returned and the sequence cursor is unchanged.
#[derive(Debug, thiserror::Error)]
pub enum PlanError {
    /// The mode may not hand a plan off (`IntentHandoff::validate`).
    #[error("plan: execution mode {0} may not hand off an order")]
    UnsupportedMode(ExecutionMode),
    /// The account inputs contradict each other or the fee schedule.
    #[error("plan: account: {0}")]
    Account(String),
    /// The policy contradicts itself.
    #[error("plan: policy: {0}")]
    Policy(String),
    /// A draft contradicts itself, its instant or the batch.
    #[error("plan: draft {candidate}: {reason}")]
    Draft { candidate: String, reason: String },
    /// A draft's package is not the one the active set holds.
    #[error("plan: draft {candidate}: package {reason}")]
    Package { candidate: String, reason: String },
    /// A draft's links were issued after the supplied cursor.
    #[error("plan: sequence {supplied} is below the draft's {issued}")]
    SeqRegression { issued: u64, supplied: u64 },
    /// The engine delivery sequence would pass `u64::MAX`.
    #[error("plan: the engine delivery sequence is exhausted")]
    SeqExhausted,
    /// A constructor refused what this module built — a defect here.
    #[error("plan: internal contract broken: {0}")]
    Internal(String),
}

impl PlanError {
    /// Stable diagnostic code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedMode(_) => "UNSUPPORTED_MODE",
            Self::Account(_) => "ACCOUNT_CONTRACT",
            Self::Policy(_) => "POLICY_CONTRACT",
            Self::Draft { .. } => "DRAFT_MALFORMED",
            Self::Package { .. } => "PACKAGE_MISMATCH",
            Self::SeqRegression { .. } => "SEQ_REGRESSION",
            Self::SeqExhausted => "SEQ_EXHAUSTED",
            Self::Internal(_) => "INTERNAL",
        }
    }
}

fn internal(error: impl core::fmt::Display) -> PlanError {
    PlanError::Internal(error.to_string())
}

// ── identity ─────────────────────────────────────────────────────────────────

/// The intent an entry decided at `decided_at_ns` is ordered under:
/// `buy:<candidate_id>@<decided_at_ns>` — unique per entry decision, as the
/// entry link's `entry:<candidate_id>@<decided_at_ns>` is.
///
/// A `TRIGGERED` record's trigger instant is its `last_step_at_ns`, so a
/// restarted runner finds the intent a trigger was ordered under here.
pub fn entry_intent_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("buy:{candidate}@{decided_at_ns}")
}

/// The lot an entry decided at `decided_at_ns` opens:
/// `lot:<candidate_id>@<decided_at_ns>`.
pub fn entry_lot_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("lot:{candidate}@{decided_at_ns}")
}

/// The instant `draft`'s entry was decided: its `ENTRY_PM_INTENT` link's
/// `entry:<candidate_id>@<decided_at_ns>` — the tick's own, or an earlier
/// tick's for a trigger held for its broker truth (`runner.rs`
/// `hold_for_truth`), whose plan is named by that instant ([`entry_intent_id`]).
/// `None` when the link is absent or names no instant of the draft's candidate.
pub fn draft_decided_at(draft: &EntryIntentDraft) -> Option<i64> {
    draft
        .decision
        .item(StepKind::EntryPmIntent)?
        .id()
        .strip_prefix(&format!("entry:{}@", draft.candidate_id))?
        .parse::<i64>()
        .ok()
}

/// What every id an account's decision produces ends in (`plan/LIVE.md`
/// LIVE-13 U4): nothing for an account whose orders stay counterfactual —
/// `SHADOW` (and `REPLAY`, `LIVE_DRY_RUN`) — so a Shadow account's intents,
/// lots and exits keep exactly the ids a restarted runner looks them up by;
/// `#<account_id>` for an account whose orders reach a broker
/// ([`ExecutionMode::submits_to_broker`]: the runner's `PAPER` accounts), so
/// one decision taken for the Shadow account and for a paper account beside
/// it names two intents and two lots (`buy:<candidate>@<ts>#KR-PAPER-1`).
pub fn account_suffix(account_id: &str, mode: ExecutionMode) -> String {
    if mode.submits_to_broker() {
        format!("#{account_id}")
    } else {
        String::new()
    }
}

/// Whether `lot_id` carries `account_id`'s [`account_suffix`]: a lot opened
/// for an account whose orders reach a broker. A lot keeps the id it was
/// opened under for life, so management reads the account's kind off it —
/// across a restart too — gives every id it derives from the lot (an exit, a
/// leg, a main entry) the same suffix, and never lets such a lot move its
/// candidate: the candidate follows the Shadow account's fills only.
pub fn is_suffixed_lot(lot_id: &str, account_id: &str) -> bool {
    lot_id
        .strip_suffix(account_id)
        .is_some_and(|rest| rest.ends_with('#'))
}

/// The suffix the ids derived from `lot_id` carry ([`is_suffixed_lot`]).
pub fn lot_suffix(lot_id: &str, account_id: &str) -> String {
    if is_suffixed_lot(lot_id, account_id) {
        format!("#{account_id}")
    } else {
        String::new()
    }
}

// ── planning ─────────────────────────────────────────────────────────────────

/// A draft that passed gate 0, with what the other gates read.
struct Prepared<'a> {
    draft: &'a EntryIntentDraft,
    instrument: InstrumentId,
    /// The entry link: its id, key and fingerprint.
    entry_link: String,
    entry_key: OrderingKey,
    fingerprint: String,
    intent_id: String,
    lot_id: String,
    capital_id: String,
    /// The entry decision's instant — the tick's, or an earlier tick's for a
    /// trigger held for its broker truth (`runner.rs` `hold_for_truth`).
    decided_at_ns: i64,
    pin: PackagePin,
    /// Every row's evidence before the account and the allocation.
    evidence: Vec<String>,
    /// The worst of what the planner read for the instrument.
    quality: Quality,
    /// What sizing reads, or why the draft's package or facts cannot be
    /// sized (gate 3's first two rows).
    usable: Result<Usable<'a>, Unusable>,
    /// The draft's setup pair, when its package is a setup package (module
    /// doc, "Setup entries", "Capital priority").
    setup: Option<SetupDraft>,
    /// The draft's playbook score card (STR-32 §0-2, [`card_of`]): the
    /// feature layer's over what this host supplies; `None` for a draft whose
    /// package or facts the planner cannot size, or whose playbook has no table.
    /// It orders the batch, sizes the entry and gates it (`g19c*`).
    card: Option<PlaybookCard>,
    /// The package grades its entries (FIX-1025 C2): it pins the playbook factory
    /// (`SETUP_SCENARIO_FACTORY_V2`), so every draft of it has a playbook — one with no card has
    /// no score table (`g19c5`, `GATE_GRADE_UNGRADED`).
    graded: bool,
    /// The stock grades the package admits a new entry at (`entry.stock_grades`, 정민님 2026-10-28;
    /// `g19c6`, [`stock_grade_refusal`]); `None` = the package gates no stock grade.
    stock_grades: Option<Vec<StockGrade>>,
    /// 2026-10-28: the stock's grade for a draft with no score card (PB-EVT), read from the gate
    /// table's sources (`stock_features::score_supply::stock_grade_of` — record, then run, then
    /// ungraded); `None` = not read (no card wanted it, or a given preview card).
    cardless_grade: Option<Graded>,
    /// OVERHAUL-1103 O-17: what the host read of the instrument's next earnings events at the
    /// decision ([`earnings_refusal`]); `None` = not read (a given preview card's standing hold).
    earnings: Option<stock_strategy::playbook::earnings::EarningsReading>,
    /// OVERHAUL-1103 O-18: the package's new D3 entries in the account's market read the D3 filter
    /// (`entry.d3_filter_markets`, `g19c10`, [`d3_filter_refusal`]).
    d3_filter: bool,
    /// The entry archetype the package's discovery rule declares, when it is not a setup
    /// rule (the intraday momentum rule: `BREAKOUT`, 300 bp) — the cap its trigger fires
    /// under ([`Prepared::limit_rule`]).
    rule_archetype: Option<EntryArchetype>,
}

impl Prepared<'_> {
    /// The playbook the draft's card is scored on — the feature layer's, the trigger's own
    /// definition (lead 6e F-8); `None` without a card. PB-EVT, which has no table, reads as none:
    /// no rule here reads it.
    fn playbook(&self) -> Option<Playbook> {
        self.card.as_ref().map(|card| card.card.playbook)
    }

    /// How the draft's limit is set from `E` (module doc, "Setup entries"): a setup pair's
    /// by its rule; a draft of a rule that declares its entry archetype (PB-MOM) by that
    /// archetype — its trigger fires up to `E × (1 + cap)` (`scan.rs` `chase_bp`), so the
    /// order takes the same cap; the Family's would rest under the market and never fill
    /// (lead 46 C2 review 1: S11 fires to `E × 1.03`, and the deployed set has no Family
    /// producer, so every S11 order was held to `E × 1.01`); every other draft, its
    /// Family's chase archetype.
    /// Whether the planning pass made the draft ([`RESTING_DRAFT`]): a limit resting at `E`.
    fn rests(&self) -> bool {
        self.draft
            .notes
            .iter()
            .any(|(label, _)| *label == RESTING_DRAFT)
    }

    /// Whether the draft's limit rests at `E`: the planning pass made it ([`RESTING_DRAFT`]), or
    /// its package trades the playbook table (`graded`: the V2 factory, whose resting rules fire
    /// with no confirmation — `playbook_entry`) and its card's playbook is a resting kind
    /// ([`EntryKind::of_playbook`]; PB-BRK only on its pre-breakout line, as the pass seats it) —
    /// the scan's own trigger of one too, seated or not (2026-11-03, 039200: a reversal's scan
    /// trigger chased `E × 1.015` and bought a gap-down 2.4 % under `X`). A setup package's
    /// confirmed timings (STR-31 T3, T5, T6) keep their rule's cap.
    fn rests_at_e(&self) -> bool {
        if self.rests() {
            return true;
        }
        if !self.graded {
            return false;
        }
        match self.playbook() {
            Some(Playbook::Brk) => {
                self.draft
                    .scenario
                    .coordinates()
                    .support()
                    .is_some_and(|support| {
                        support.cause == stock_domain::scenario::SupportRevision::PRE_BREAKOUT
                    })
            }
            Some(playbook) => EntryKind::of_playbook(playbook) == Some(EntryKind::Resting),
            None => false,
        }
    }

    fn limit_rule(&self, family: Option<Family>) -> LimitRule {
        // FIX-1021 A3: a resting limit is `E` itself (2026-10-28: a pre-breakout scenario is a
        // support one on T4 — its timing's limit is `E` too; 2026-11-03: the scan's trigger of a
        // resting kind too).
        if self.rests_at_e() {
            return LimitRule::AtLine;
        }
        match (&self.setup, self.rule_archetype) {
            (Some(setup), _) => setup.limit_rule(),
            (None, Some(archetype)) => LimitRule::Setup(archetype),
            (None, None) => LimitRule::Family(chase_archetype(family)),
        }
    }
}

/// The proximity band of a starter of `candidate` under the package `ir`, bp of `E` (정민님
/// 2026-10-13 decision h, lead 46: one value for the runner's pre-filter and the planner) — the
/// cap the draft's own order chases to ([`Prepared::limit_rule`]): a setup pair's rule archetype
/// (`STRATEGY.md` §4 추격 상한: BREAKOUT 3.0 % · RECLAIM 1.5 % · PULLBACK 1.0 %; 0 on T4 or a
/// rule without one), a rule declaring its archetype by it, every other package its Family's
/// chase archetype (`swing_ladder::StarterFacts::band_bp`: "the archetype's own chase band, never
/// a new constant"). Before this the runner held every starter to the Family's band — 100 bp,
/// the deployed set having no Family producer — while the planner re-checked at the rule's 300.
pub fn starter_band_bp(
    ir: &NormalizedStrategyIr,
    candidate: &CandidateId,
    family: Option<Family>,
) -> u32 {
    let rule = ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of);
    let limit = match rule {
        Some(rule) if rule.kind() == DiscoveryKind::Setups => {
            match rule.pair_of_scope(candidate.structural_scope()) {
                Some((_, timing)) => match (timing, rule.entry_archetype()) {
                    (Timing::LimitAtLine, _) | (_, None) => LimitRule::AtLine,
                    (_, Some(archetype)) => LimitRule::Setup(archetype),
                },
                None => LimitRule::AtLine,
            }
        }
        Some(rule) => rule
            .entry_archetype()
            .map_or(LimitRule::Family(chase_archetype(family)), LimitRule::Setup),
        None => LimitRule::Family(chase_archetype(family)),
    };
    limit.cap_bp()
}

/// A setup package's draft: its pair, how its order is priced and its place
/// in the capital order.
#[derive(Clone, Debug)]
struct SetupDraft {
    /// `D1_SETUP_<SETUP>_<Tn>`: the pair's structural scope.
    scope: String,
    /// The pair's timing.
    timing: Timing,
    /// The rule's entry archetype (its chase cap); `None` = no chase.
    archetype: Option<EntryArchetype>,
    /// The pair enters by the setup ladder (`SETUP_LADDER_PAIRS`: C4 · D2 ·
    /// D3 on T4, [`size_setup_ladder`]).
    ladder: bool,
    /// The ladder profile governing the pair in the account's market, with the
    /// package's `hard_stop_cushion_atr` (ppm) the scenario's ATR is read
    /// back from ([`size_profile_ladder`]); `None` = no profile.
    profile: Option<(LadderProfile, u32)>,
    /// The package's `hard_stop_cushion_atr` (ppm), when it states one: the
    /// scenario's ATR read back from its cushion (`(X − H) ÷ cushion`, the
    /// scan's [`chase_anchor`]).
    cushion_ppm: Option<u32>,
    /// The row of the pair in this package, measured under the package's own
    /// stop-width cap and PM axis; `None` = `priority_row_missing`.
    row: Option<PriorityRow>,
}

impl SetupDraft {
    /// How the limit is set from `E` (module doc, "Setup entries"): a T4 order
    /// rests at the line, never above it; every other timing chases up to its
    /// rule's archetype cap.
    fn limit_rule(&self) -> LimitRule {
        match (self.timing, self.archetype) {
            (Timing::LimitAtLine, _) | (_, None) => LimitRule::AtLine,
            (_, Some(archetype)) => LimitRule::Setup(archetype),
        }
    }

    /// The pair's concurrency cap: its row's, else [`DEFAULT_SETUP_CAP`].
    fn cap(&self) -> u32 {
        self.row
            .as_ref()
            .map_or(DEFAULT_SETUP_CAP, |row| row.max_concurrent)
    }
}

/// How a draft's limit is set from its scenario entry `E`.
#[derive(Clone, Copy, Debug)]
enum LimitRule {
    /// The Family's chase archetype (every package that is not a setup one).
    Family(ChaseArchetype),
    /// A discovery rule's archetype cap (`DiscoveryRule::entry_archetype`): a setup
    /// rule's, or the intraday momentum rule's ([`Prepared::limit_rule`]).
    Setup(EntryArchetype),
    /// `E` itself (T4, or a rule without an archetype): no chase.
    AtLine,
}

impl LimitRule {
    fn cap_bp(self) -> u32 {
        match self {
            LimitRule::Family(archetype) => archetype.cap_bp(),
            LimitRule::Setup(archetype) => archetype.cap_bp(),
            LimitRule::AtLine => 0,
        }
    }

    fn code(self) -> &'static str {
        match self {
            LimitRule::Family(archetype) => archetype.code(),
            LimitRule::Setup(archetype) => archetype.code(),
            LimitRule::AtLine => "AT_LINE",
        }
    }
}

/// The draft's setup pair and priority row, when `ir` is a setup package's
/// (its discovery rule creates candidates from `STRUCTURE.SETUPS` pairs).
///
/// # Errors
///
/// [`PlanError::Draft`] for a setup package's candidate whose scope is no pair
/// of its rule, or a pair outside the catalog — the scan never drafts one.
/// The ladder profile governing `setup` on `timing` in `market` under the package `ir`, with its
/// `hard_stop_cushion_atr` (ppm); `None` = no profile (or no invalidation model to read the ATR
/// back from).
fn pair_profile(
    ir: &NormalizedStrategyIr,
    setup: &str,
    timing: Timing,
    market: MarketId,
) -> Option<(LadderProfile, u32)> {
    let params = position_policy_params(ir).ok()?;
    let profile = *params.profile_for(setup, timing, market)?;
    let cushion = params.invalidation_model()?.hard_stop_cushion_atr_ppm();
    Some((profile, cushion))
}

fn setup_draft(
    candidate: &CandidateId,
    ir: &NormalizedStrategyIr,
    abi: &SemanticAbiV1,
    input: &PlanInput<'_>,
) -> Result<Option<SetupDraft>, PlanError> {
    let Some(rule) = ir.discovery.policy_ref.as_ref().and_then(DiscoveryRule::of) else {
        return Ok(None);
    };
    if rule.kind() != DiscoveryKind::Setups {
        return Ok(None);
    }
    let malformed = |reason: String| PlanError::Draft {
        candidate: candidate.as_str().to_string(),
        reason,
    };
    let scope = candidate.structural_scope();
    let (setup, timing) = rule
        .pair_of_scope(scope)
        .ok_or_else(|| malformed(format!("scope {scope} is no pair of {}", rule.pin())))?;
    if !SETUP_TIMINGS
        .iter()
        .any(|&(code, catalog_timing)| code == setup && catalog_timing == timing)
    {
        return Err(malformed(format!(
            "{setup} {} is no catalog pair",
            timing.code()
        )));
    }
    let package = format!("{}@{}", ir.identity.strategy_id, ir.identity.version);
    let row = planner_row(
        input.setup.table,
        &package,
        setup,
        timing,
        x_model_of(ir).map(|x_model| x_model.cap_ppm),
        &abi.pm_policy_version,
    )
    .cloned();
    Ok(Some(SetupDraft {
        scope: scope.to_string(),
        timing,
        archetype: rule.entry_archetype(),
        ladder: SETUP_LADDER_PAIRS.contains(&(setup, timing)),
        profile: pair_profile(ir, setup, timing, input.account.account.market()),
        cushion_ppm: position_policy_params(ir)
            .ok()
            .and_then(|params| {
                params
                    .invalidation_model()
                    .map(|v3| v3.hard_stop_cushion_atr_ppm())
            })
            .filter(|cushion| *cushion > 0),
        row,
    }))
}

/// The capital rank the planner gives `setup` on `timing` in the deployed
/// package `compiled`, under the deployment's pinned `table`
/// (`runner.derivations.setup_priority`): the setup screen's `capital_rank`
/// (5a), read through the row [`plan`] orders and caps a draft by
/// ([`planner_row`]), so the screen and the planner cannot disagree.
/// `Ok(Some(rank))` = the rank the planner reads; `Ok(None)` =
/// `priority_row_missing` — the pair ranks after every listed pair, in
/// catalog order (module doc, "Capital priority").
///
/// # Errors
///
/// `compiled` is no setup package (its discovery rule creates no candidates
/// from `STRUCTURE.SETUPS`), or `(setup, timing)` is no pair of its rule —
/// the planner never ranks either.
pub fn rank_of(
    table: Option<&SetupPriorityTable>,
    compiled: &CompiledPackage,
    setup: &str,
    timing: Timing,
) -> Result<Option<u32>, String> {
    let ir = &compiled.frozen.ir;
    let package = format!("{}@{}", ir.identity.strategy_id, ir.identity.version);
    let rule = ir
        .discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .filter(|rule| rule.kind() == DiscoveryKind::Setups)
        .ok_or_else(|| format!("{package} is no setup package"))?;
    if !rule
        .pairs()
        .iter()
        .any(|&(own, own_timing)| own == setup && own_timing == timing)
    {
        return Err(format!(
            "{setup} {} is no pair of {} ({package})",
            timing.code(),
            rule.pin()
        ));
    }
    Ok(planner_row(
        table,
        &package,
        setup,
        timing,
        x_model_of(ir).map(|x_model| x_model.cap_ppm),
        &compiled.abi.pm_policy_version,
    )
    .map(|row| row.rank))
}

/// Whether a starter (`STRATEGY.md` §5-2) may be planned for `candidate` of
/// the package `ir`: always for a package that is not a setup package; never
/// for a setup package — 2026-10-28: its T2 pairs (the only ones that took a
/// starter) are breakout pairs, whose entry is now the resting limit inside the
/// base (the factory's pre-breakout `E`), which an intraday starter under the
/// pivot would pre-empt — nor for the intraday momentum package, whose one
/// entry is the marketable limit at its trigger (`plan/impl/STR-32-playbooks.md`
/// §2 `PB-MOM`) — a starter would enter on the list alone.
pub fn takes_starter(ir: &NormalizedStrategyIr, _candidate: &CandidateId) -> bool {
    !ir.discovery
        .policy_ref
        .as_ref()
        .and_then(DiscoveryRule::of)
        .is_some_and(|rule| {
            matches!(
                rule.kind(),
                DiscoveryKind::Setups | DiscoveryKind::IntradayMomentum
            )
        })
}

/// A draft's place by its playbook card (STR-32 §0-2, 정민님 2026-10-13
/// 03:2x "현금이 모자라면 등급 순, 같은 등급 안에서는 점수 순"): grade A → D
/// across setup and other drafts alike — an A-grade PB-MOM (S11) is not put
/// behind a C-grade setup (lead 46 pre-install review 8, decision h: one order,
/// no class gate) — a draft without a card (PB-RET, PB-EVT, a package with no
/// playbook, a draft whose facts are not usable) being the base grade B, then
/// the higher score (none last). The entry key breaks what is left (lead 46 L5: no setup-first
/// class and no table rank in the order — the table's row is stated on the capital link, its
/// value and cap read, but it orders nothing).
fn grade_order(entry: &Prepared<'_>) -> (u8, std::cmp::Reverse<u32>, bool) {
    let card = entry.card.as_ref();
    let grade = match card.map_or(ScoreGrade::B, |card| card.card.grade) {
        ScoreGrade::A => 0,
        ScoreGrade::B => 1,
        ScoreGrade::C => 2,
        ScoreGrade::D => 3,
    };
    let score = card.and_then(|card| card.card.score_ppm);
    (
        grade,
        std::cmp::Reverse(score.unwrap_or(0)),
        score.is_none(),
    )
}

/// The capital order's key (module doc, "Capital priority"; 정민님 2026-10-20): the stock's own
/// grade first (2026-10-28, lead decision on the capital starvation: S before A, then B, C,
/// ungraded — [`stock_grade_rank`]), then the card's grade, then the sector composite
/// ([`role::Composite::order`]: a known one before an unknown one, the higher first — a tick of one
/// draft has none), then the score (what orders the drafts whose composite is not known, as before
/// it) — the entry key breaks what is left. The sector role sizes; it orders nothing.
fn capital_order(
    entry: &Prepared<'_>,
    composites: &role::Composites,
) -> (
    u8,
    u8,
    bool,
    std::cmp::Reverse<u32>,
    std::cmp::Reverse<u32>,
    bool,
) {
    let (grade, score, unscored) = grade_order(entry);
    let (unknown, composite) = composites
        .get(&entry.intent_id)
        .map_or((true, std::cmp::Reverse(0)), |composite| composite.order());
    (
        stock_grade_rank(entry),
        grade,
        unknown,
        composite,
        score,
        unscored,
    )
}

/// The stock's own grade's place in the capital order (2026-10-28, lead decision): S 0, A 1, B 2,
/// C 3, ungraded 4 — read as the gate reads it (the card's [`entry_grade`], else a cardless draft's
/// [`Prepared::cardless_grade`]).
fn stock_grade_rank(entry: &Prepared<'_>) -> u8 {
    let graded = match (&entry.card, &entry.cardless_grade) {
        (Some(card), _) => Some(entry_grade(card)),
        (None, Some(graded)) => Some(graded.clone()),
        (None, None) => None,
    };
    match graded.and_then(|graded| graded.grade()) {
        Some(StockGrade::S) => 0,
        Some(StockGrade::A) => 1,
        Some(StockGrade::B) => 2,
        Some(StockGrade::C) => 3,
        None => 4,
    }
}

/// The tick's drafts of both sides as the sector composite reads them ([`role::composites`]):
/// each one's sector (its facts'), its card's score, its RS against its sector (read as the role
/// reads it) and its ADV (the liquidity gate's).
fn tick_composites(
    triggers: Option<(&PlanInput<'_>, &[Prepared<'_>])>,
    starters: Option<(&StarterInput<'_>, &[(&StarterDraft, Prepared<'_>)])>,
    gates: &GateInput<'_>,
) -> role::Composites {
    let mut entries: Vec<(&Prepared<'_>, &PlanMarket, &PlanAccount, i64)> = Vec::new();
    if let Some((input, prepared)) = triggers {
        let now = input.at.decision_at_ns();
        entries.extend(
            prepared
                .iter()
                .map(|entry| (entry, input.market, input.account, now)),
        );
    }
    if let Some((input, prepared)) = starters {
        let now = input.at.decision_at_ns();
        entries.extend(
            prepared
                .iter()
                .map(|(_, entry)| (entry, input.market, input.account, now)),
        );
    }
    if entries.len() < 2 {
        return role::Composites::new();
    }
    let ranked: Vec<role::Ranked<'_>> = entries
        .iter()
        .map(|&(entry, market, account, now)| {
            let instrument = entry.instrument.as_str();
            let facts = market.instruments.get(instrument);
            let sector = facts
                .and_then(|facts| facts.sector.as_ref())
                .map_or(UNCLASSIFIED_SECTOR, SectorId::as_str);
            let score = match &entry.card {
                None => Err(("SCORE_NO_CARD", 1)),
                Some(card) => card.card.score_ppm.ok_or(("SCORE_UNSCORED", 1)),
            };
            let scale = account.snapshot.scale();
            let adv = match facts.map(|facts| facts.adv_turnover) {
                None => Err(("FACTS_MISSING", 1)),
                Some(None) => Err(("ADV_UNKNOWN", 1)),
                Some(Some(adv)) if adv.scale() != scale => Err(("ADV_SCALE_MISMATCH", 1)),
                Some(Some(adv)) if adv.raw() < 0 => Err(("ADV_NEGATIVE", 1)),
                Some(Some(adv)) => Ok(adv.raw()),
            };
            role::Ranked {
                intent: entry.intent_id.as_str(),
                sector,
                score,
                rs: stock_features::score_supply::rs_3m_vs_sector_of(
                    gates.sources,
                    account.account.market(),
                    instrument,
                    now,
                ),
                adv,
            }
        })
        .collect();
    role::composites(&ranked, UNCLASSIFIED_SECTOR)
}

/// The account's instruments held (an open lot) or with a working BUY, counted by sector for the
/// same-sector cap ([`role::SectorBook`]): a held position's sector its bucket's, else the
/// runner's (`PlanMarket::held_sectors`, as the role reads it), else the instrument's facts'
/// (`markets`, in order); none = unclassified, not counted. `claimed` adds the instruments sized
/// earlier in the reader's batch (a preview's).
fn sector_book<'c>(
    account: &PlanAccount,
    markets: &[&PlanMarket],
    claimed: impl IntoIterator<Item = &'c str>,
) -> role::SectorBook {
    let sector_of = |instrument: &str| -> Option<SectorId> {
        markets.iter().find_map(|market| {
            market
                .instruments
                .get(instrument)
                .and_then(|facts| facts.sector.clone())
                .or_else(|| market.held_sectors.get(instrument).cloned())
        })
    };
    let mut book = role::SectorBook::default();
    for position in account.snapshot.positions() {
        let instrument = position.instrument().as_str();
        let sector = if position.sector().as_str() == UNCLASSIFIED_SECTOR {
            sector_of(instrument)
        } else {
            Some(position.sector().clone())
        };
        book.hold(instrument, sector.as_ref());
    }
    for instrument in &account.occupied_instruments {
        book.hold(instrument, sector_of(instrument).as_ref());
    }
    for instrument in claimed {
        book.hold(instrument, sector_of(instrument).as_ref());
    }
    book
}

/// The same-sector cap ahead of `entry`'s sizing (gate 5, module doc): the refusal when its
/// sector is full, else its seat — `sized` records it and, once its request stands, takes it.
fn sector_seat(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    book: &RefCell<role::SectorBook>,
) -> Result<role::Seat, Refusal> {
    let seat = book
        .borrow()
        .seat(entry.instrument.as_str(), usable.facts.sector.as_ref());
    match seat.refusal() {
        Some(condition) => {
            Err(entry.refusal(Gate::Liquidity, NoTradeReason::CapitalDeny, condition))
        }
        None => Ok(seat),
    }
}

/// `entry`'s request stands: its instrument takes its sector's seat for the rest of the tick.
fn take_seat(entry: &Prepared<'_>, book: &RefCell<role::SectorBook>) {
    let sector = entry
        .usable
        .as_ref()
        .ok()
        .and_then(|usable| usable.facts.sector.as_ref());
    book.borrow_mut().take(entry.instrument.as_str(), sector);
}

/// An entry's sector role in `roles`; one the probe did not rank is [`role::Role::UNRANKED`].
fn role_of(entry: &Prepared<'_>, roles: &role::Roles) -> role::Role {
    roles
        .get(entry.draft.candidate_id.as_str())
        .copied()
        .unwrap_or(role::Role::UNRANKED)
}

/// FLOW-1018 §1-4: the sector roles of the tick's entries ([`role`]) — only when a package of the
/// tick sizes by the setup-type table; else none, and every stage runs as it always did. A probe
/// of both sides at the full role in the capital order (`composites`) — its own claims, a copy of
/// the day's room and of the sector seats (`book`), nothing kept — names the entries that pass the
/// gates and the sizing; with the account's open lots they contend, each read by
/// [`stock_features::score_supply::rs_3m_vs_sector_of`].
fn tick_roles(
    triggers: Option<&PlanInput<'_>>,
    starters: Option<&StarterInput<'_>>,
    gates: &GateInput<'_>,
    seq: u64,
    tick: Room<'_>,
    composites: &role::Composites,
) -> Result<role::Roles, PlanError> {
    let tiers = |active: &ActiveSet, candidate: &CandidateId| {
        active
            .members
            .get(candidate.strategy_id())
            .is_some_and(|member| {
                matches!(
                    &member.verified.compiled.frozen.ir.capital_policy,
                    CapitalPolicy::RiskBased { risk_budget_policy_ref, .. }
                        if risk_budget_policy_ref == SETUP_TYPE_RISK_TIERS_V1
                )
            })
    };
    let named = triggers.is_some_and(|input| {
        input
            .drafts
            .iter()
            .any(|draft| tiers(input.active, &draft.candidate_id))
    }) || starters.is_some_and(|input| {
        input
            .starters
            .iter()
            .any(|starter| tiers(input.active, &starter.draft.candidate_id))
    });
    let (account, plan_market, at) = match (triggers, starters) {
        (Some(input), _) => (input.account, input.market, input.at),
        (None, Some(input)) => (input.account, input.market, input.at),
        (None, None) => return Ok(role::Roles::new()),
    };
    if !named {
        return Ok(role::Roles::new());
    }
    let unranked = role::Roles::new();
    let probe = Cell::new(tick.daily.get());
    let seats = RefCell::new(tick.book.borrow().clone());
    let rank = tick.rank.cloned();
    let probe_cash = Cell::new(tick.cash.get());
    let room = Room {
        daily: &probe,
        book: &seats,
        rank: rank.as_ref(),
        cash: &probe_cash,
    };
    let trigger = triggers
        .map(|input| {
            let drafts = trigger_drafts(input, gates, seq)?;
            trigger_stage(input, drafts, gates, room, (&unranked, composites))
        })
        .transpose()?;
    let starter = starters
        .map(|input| {
            let drafts = starter_drafts(input, gates, seq)?;
            starter_stage(input, drafts, gates, room, (&unranked, composites))
        })
        .transpose()?;
    let market = account.account.market();
    let now = at.decision_at_ns();
    let rs = |instrument: &str| {
        stock_features::score_supply::rs_3m_vs_sector_of(gates.sources, market, instrument, now)
    };
    let mut contenders = Vec::new();
    if let Some(stage) = &trigger {
        for (entry, outcome) in stage.prepared.iter().zip(&stage.outcomes) {
            if let Outcome::Request(sized) = outcome {
                let reading = rs(entry.instrument.as_str());
                contenders.push(contender(entry, &sized.sector, reading));
            }
        }
    }
    if let Some(stage) = &starter {
        for (index, sized) in &stage.sized {
            let entry = &stage.prepared[*index].1;
            let reading = rs(entry.instrument.as_str());
            contenders.push(contender(entry, &sized.sized.sector, reading));
        }
    }
    let open: Vec<role::OpenLot<'_>> = account
        .snapshot
        .positions()
        .iter()
        .map(|position| {
            let instrument = position.instrument().as_str();
            // A held position without facts is in the unclassified bucket; its sector for the
            // role is the runner's (`PlanMarket::held_sectors`).
            let sector = if position.sector().as_str() == UNCLASSIFIED_SECTOR {
                plan_market
                    .held_sectors
                    .get(instrument)
                    .unwrap_or(position.sector())
            } else {
                position.sector()
            };
            role::OpenLot {
                sector,
                rs: rs(instrument),
            }
        })
        .collect();
    Ok(role::assign(&contenders, &open, UNCLASSIFIED_SECTOR))
}

/// `entry`, sized into `sector`, as a contender of its sector reading `rs`.
fn contender<'e>(
    entry: &'e Prepared<'_>,
    sector: &'e SectorId,
    rs: stock_features::score_inputs::Reading,
) -> role::Contender<'e> {
    role::Contender {
        candidate: entry.draft.candidate_id.as_str(),
        sector,
        rs,
        score: entry.card.as_ref().and_then(|card| card.card.score_ppm),
        key: &entry.entry_key,
    }
}

/// A draft whose package is sized by this planner and whose facts are the
/// account's.
struct Usable<'a> {
    facts: &'a InstrumentFacts,
    sizing: Sizing,
    /// The package's §4-1 invalidation model (`SWING_PM_V3`); `None` for
    /// every other package (module doc, "§4-1 invalidation model").
    x_model: Option<XModel>,
}

/// Why a draft's package or facts cannot be sized (gate 3's first rows, the
/// gate table's `g10a`–`g10g`): which, and its refusal.
#[derive(Clone)]
struct Unusable {
    kind: UnusableKind,
    refusal: Refusal,
}

/// Which of gate 3's first rows refuses a draft.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UnusableKind {
    /// A capital policy other than `RISK_BASED` or `TARGET_WEIGHT` (`g10a`).
    CapitalPolicy,
    /// A risk budget with no rate here (`g10b`).
    RiskBudget,
    /// An accumulation plan not planned here (`g10c`).
    AccumulationPlan,
    /// No facts for the instrument (`g10d`).
    FactsMissing,
    /// Another market's facts (`g10e`).
    MarketMismatch,
    /// Scenario prices or ADV off the account's money scale (`g10f`).
    ScaleMismatch,
    /// A negative ADV (`g10g`).
    AdvNegative,
}

/// What sizing reads of a `SWING_PM_V3` package (`STRATEGY.md` §4-1).
#[derive(Clone, Copy)]
struct XModel {
    /// `STOP_TOO_WIDE`: the widest `anchor − H`, ppm of the anchor.
    cap_ppm: u32,
    /// The package's scenarios come from the playbook factory
    /// (`SETUP_SCENARIO_FACTORY_V2`), which holds a breakout-family `X` to its structure
    /// test (§19 ⑥, [`draft_x_model`]).
    playbook_factory: bool,
    /// The §4-1 ladder its tranche policy pins (FIX-1025 H2: `SWING_INVALIDATION_LADDER_V2` =
    /// [`LadderGeometry::V2`], else V1).
    geometry: LadderGeometry,
    /// The package's `hard_stop_cushion_atr` (ppm): the scenario's ATR read back from its
    /// cushion (`(X − H) ÷ cushion`, [`size_entry_half`]); 0 = none stated.
    cushion_ppm: u32,
}

/// The §4-1 model a package declares, if it does.
fn x_model_of(ir: &NormalizedStrategyIr) -> Option<XModel> {
    match position_policy_params(ir) {
        Ok(params) => params.invalidation_model().map(|v3| XModel {
            cap_ppm: v3.stop_width_cap_ppm(),
            playbook_factory: ScenarioFactory::of(ir) == Ok(ScenarioFactory::SetupV2),
            geometry: ladder_geometry_of(&ir.capital_policy),
            cushion_ppm: v3.hard_stop_cushion_atr_ppm(),
        }),
        Err(_) => None,
    }
}

/// The §4-1 ladder geometry `capital_policy`'s tranche policy pins (FIX-1025 H2): V2 for
/// `SWING_INVALIDATION_LADDER_V2`, V1 for every other.
fn ladder_geometry_of(capital_policy: &CapitalPolicy) -> LadderGeometry {
    match capital_policy {
        CapitalPolicy::RiskBased {
            tranche_policy_ref, ..
        } => LadderGeometry::of_tranche(tranche_policy_ref).unwrap_or(LadderGeometry::V1),
        _ => LadderGeometry::V1,
    }
}

/// How the package sizes.
#[derive(Clone, Copy)]
enum Sizing {
    /// `RISK_BASED` on this budget.
    Risk { budget: RiskBudget },
    /// `TARGET_WEIGHT` toward this many bp of capital.
    TargetWeight { target_weight_bps: u32 },
}

impl Prepared<'_> {
    /// A refusal on what the planner read for the instrument.
    fn refusal(&self, gate: Gate, reason: NoTradeReason, condition: String) -> Refusal {
        Refusal::new(gate, reason, self.quality, condition)
    }
}

/// What a refusal before arbitration writes: a `POLICY_COUNTERFACTUAL` row.
#[derive(Clone)]
pub(crate) struct Refusal {
    /// The gate that refused (`Gate::code`): what a reader of a refusal
    /// tells apart without parsing `condition` — the row does not carry it.
    pub(crate) gate: Gate,
    /// The §15 reason.
    pub(crate) reason: NoTradeReason,
    /// The worst quality the refused judgement read.
    pub(crate) quality: Quality,
    /// `CODE: why` — the row's `missing_condition`.
    pub(crate) condition: String,
    /// The candidate that holds the capital, when another one does (the standing rank's
    /// refusal, `GATE_RANK_RESERVED`): the row adds `COMPETING_OPPORTUNITY` naming it.
    pub(crate) competing: Option<Box<CandidateId>>,
}

impl Refusal {
    fn new(gate: Gate, reason: NoTradeReason, quality: Quality, condition: String) -> Refusal {
        Refusal {
            gate,
            reason,
            quality,
            condition,
            competing: None,
        }
    }

    /// The reason its trigger is released with: `COMPETING_OPPORTUNITY` when another candidate
    /// holds the capital (as an arbitration's refusal, `capital_row`), else its own.
    fn release_reason(&self) -> NoTradeReason {
        if self.competing.is_some() {
            NoTradeReason::CompetingOpportunity
        } else {
            self.reason
        }
    }
}

/// The gate a refusal before arbitration came from (module doc, "Gates"): the
/// row and the journal do not carry it — a reader of the refusal does (the
/// gate preview, `plan/impl/STR-31-setups.md` 5a), so the same §15 reason at
/// two gates is told apart without parsing the condition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    /// 2: the account takes no new risk.
    Account,
    /// 3: the package, the instrument's facts or the instrument itself.
    Instrument,
    /// 4: the price, the stop, reward/risk or the 1R budget.
    Size,
    /// 5: the spread, the ADV participation, the notional cap, a setup
    /// pair's concurrency cap or the account's same-sector holding cap
    /// ([`SECTOR_HOLD_CAP`]).
    Liquidity,
    /// 4T: `TARGET_WEIGHT` sizing.
    TargetWeight,
    /// 6: the outbox's frame budget, before arbitration.
    Outbox,
}

impl Gate {
    /// The gate table's number (`2` `3` `4` `5` `4T` `6`).
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Gate::Account => "2",
            Gate::Instrument => "3",
            Gate::Size => "4",
            Gate::Liquidity => "5",
            Gate::TargetWeight => "4T",
            Gate::Outbox => "6",
        }
    }
}

/// Gates 2–5 of one draft: the sized request or its refusal; `Err` refuses the
/// batch.
type Judged = Result<Result<Sized, Refusal>, PlanError>;

/// A sized request.
pub(crate) struct Sized {
    /// Shares.
    pub(crate) qty: i64,
    /// The order's limit.
    pub(crate) limit: Price,
    /// The instrument's concentration bucket.
    pub(crate) sector: SectorId,
    /// The 1R budget, account money raw.
    pub(crate) budget_1r: i64,
    /// The §5-3 final multiplier, ppm.
    pub(crate) final_mult_ppm: i64,
    /// The §5-3 axes besides reward/risk the instant knew, in ppm
    /// ([`context_axes`]): the `CAPITAL_DECISION` numbers.
    pub(crate) axes: Vec<(&'static str, i128)>,
    /// The fee reserve.
    pub(crate) fee_budget: Money,
    /// The capital requested (limit × qty + fees).
    pub(crate) requested: Money,
    /// The position's exposure at the limit.
    pub(crate) exposure: Money,
    /// The loss at the stop.
    pub(crate) loss: Money,
    /// The ADV cap in shares; `None` = no ADV, not clipped.
    pub(crate) adv_cap_qty: Option<i64>,
    /// A replay with no designation recorded passed the A16 gate unobserved: the gate's
    /// `designation_unobserved` over the layer's `designation_state`, stamped by the gate
    /// (`gate::decide`).
    pub(crate) designation_unobserved: bool,
    /// What the §5-3 axes and the §9 dial read (`ContextAxes::evidence`).
    pub(crate) evidence: Vec<(Cow<'static, str>, i128, u8)>,
    /// The hard stop the plan was sized on and the lot opens with, when the initial-stop floor
    /// ([`stock_strategy::swing_ladder::initial_stop`]) moved it under the scenario's; `None` =
    /// the scenario's stop.
    pub(crate) initial_stop: Option<Price>,
    /// A setup ladder's plan beyond its first tranche ([`size_setup_ladder`]);
    /// `None` for every other request.
    pub(crate) ladder: Option<Box<LadderSized>>,
    /// The standing rank's holds above the request ([`rank_check`]), read in the capital order
    /// ([`fit_in_order`]); `None` when the table does not rank it.
    rank_above: Option<rank::Above>,
}

/// What a setup ladder adds to its [`Sized`] request (module doc, "Setup
/// entries").
pub(crate) struct LadderSized {
    /// The lot's plan: the whole plan's 1R and the legs below the entry
    /// (`leg2`, `leg3`), [`LadderOrigin::Setup`].
    pub(crate) plan: StarterPlan,
    /// The plan's tranches, the entry's included: the request's
    /// `planned_tranches`.
    pub(crate) tranches: u8,
    /// The `CAPITAL_DECISION` link's numbers of the plan, `(label, raw,
    /// scale)`.
    pub(crate) numbers: Vec<(&'static str, i128, u8)>,
}

/// What the gates made of one draft.
enum Outcome {
    /// The record is no longer the draft's trigger: skipped — and released by
    /// the marker a held trigger's row names (`g0h`).
    Skip(SkippedDraft, Option<String>),
    /// The intent is registered already: the candidate is only marked ordered.
    Registered,
    /// Held for its broker truth or quote, waiting in this gate state.
    Held(GateState),
    /// Refused, and the marker its row releases it by when it names one.
    Refused(Refusal, Option<String>),
    /// Refused for a defect of the gate on this draft alone, the defect's code.
    Defect(Refusal, &'static str),
    Request(Box<Sized>),
}

/// The modes a plan may be handed off under (`IntentHandoff::validate`): the
/// three counterfactual ones, `PAPER` — a paper account's plans, which reach
/// the broker's simulated venue only through execd's paper authority — and
/// `LIMITED_LIVE`, a live account's (`STAGE-BOUNDARIES.md` §9-1): the runner
/// plans it only for an account the deployment declares live, the durable
/// layer hands it off for a declared account alone, and execd sends it only
/// under that account's ON (check 5). `PRODUCTION_LIVE` stays refused.
const fn hands_off(mode: ExecutionMode) -> bool {
    matches!(
        mode,
        ExecutionMode::Replay
            | ExecutionMode::Shadow
            | ExecutionMode::LiveDryRun
            | ExecutionMode::Paper
            | ExecutionMode::LimitedLive
    )
}

/// Plans the tick's drafts (module doc), each through the gate table
/// (`gates`), in one arbitration ([`plan_together`] without starters). `seq`
/// advances by the links the batch carries; on `Err` it is unchanged and
/// nothing is returned.
pub fn plan(
    input: &PlanInput<'_>,
    gates: &GateInput<'_>,
    seq: &mut u64,
) -> Result<PlanBatch, PlanError> {
    plan_sides(Some(input), None, gates, seq).map(|(batch, _)| batch)
}

/// Plans one account's tick — its triggers (`triggers`, [`plan`]'s) and its
/// starters (`starters`, [`plan_starters`]') — in one capital order and one
/// arbitration (A7, lead 6e 10-14; `arbitration`): a trigger request of an
/// instrument supersedes the tick's starters of it, and both sides share the
/// account's snapshot and the outbox's frame budget. The two inputs are the
/// same account's tick.
///
/// # Errors
///
/// What refuses either side's batch (gate 0), [`PlanError::Account`] for two
/// inputs of different accounts or ticks, or an arbitration the planner cannot
/// read back.
pub fn plan_together(
    triggers: &PlanInput<'_>,
    starters: &StarterInput<'_>,
    gates: &GateInput<'_>,
    seq: &mut u64,
) -> Result<(PlanBatch, StarterBatch), PlanError> {
    plan_sides(Some(triggers), Some(starters), gates, seq)
}

/// The triggers' side of an account's tick: its drafts past gate 0 in the
/// capital order, and what the gate table made of each — a sized request
/// waits for the arbitration.
struct TriggerStage<'a> {
    prepared: Vec<Prepared<'a>>,
    outcomes: Vec<Outcome>,
}

impl TriggerStage<'_> {
    /// Its keys would be minted (module doc, "Capital priority"): a setup
    /// draft is in it, or the grade put the drafts out of their entry keys'
    /// order.
    fn mints(&self) -> bool {
        self.prepared.iter().any(|entry| entry.setup.is_some())
            || self
                .prepared
                .windows(2)
                .any(|pair| pair[0].entry_key > pair[1].entry_key)
    }
}

/// What a stage's requests take from as they are sized, in the capital order: a live account's
/// room of the day (`live_clip`) and the account's sector seats (`sector_seat`) — the one of the
/// tick, both sides' (the triggers first), or a probe's copy.
#[derive(Clone, Copy)]
struct Room<'r> {
    daily: &'r Cell<i128>,
    book: &'r RefCell<role::SectorBook>,
    /// The standing rank's room ([`RankRoom`]); `None` without a table.
    rank: Option<&'r RankRoom<'r>>,
    /// The account's free cash less what the tick's earlier requests ask ([`take_cash`]), in
    /// the capital order. The account's free cash is net of the open lots' plan reservation (the
    /// runner's `plan_reserve`).
    cash: &'r Cell<i128>,
}

/// The standing rank as a tick's stages read it (module doc, "Capital priority"): the account's
/// table and the candidates of the tick's own drafts (both sides — their holds are the batch's,
/// which keeps its arbitration). The cash is the [`Room`]'s.
#[derive(Clone)]
struct RankRoom<'r> {
    table: &'r RankTable,
    tick: BTreeSet<String>,
}

/// The standing rank of `entry`'s sized request (module doc, "Capital priority"; 정민님
/// 2026-10-21): what the better-ranked candidates waiting near their entry lines hold above it —
/// each its first tranche (FIX-1025 C5, D6) — and the cash, net of the open lots' plan reservation
/// and the tick's earlier requests as the stage saw them, they leave (`cash_after`, recorded).
/// It refuses nothing here: the capital order fits each first tranche to the cash its betters
/// leave ([`fit_in_order`]). `None` when the table does not rank the draft.
fn rank_check(
    entry: &Prepared<'_>,
    account: &PlanAccount,
    room: Room<'_>,
) -> Option<(rank::Above, i128)> {
    let cash = room.cash.get();
    let above = room.rank.and_then(|rank| {
        let held = |instrument: &str| {
            account.occupied_instruments.contains(instrument)
                || account
                    .snapshot
                    .positions()
                    .iter()
                    .any(|position| position.instrument().as_str() == instrument)
        };
        rank.table.reserved_above(
            (entry.draft.candidate_id.as_str(), entry.instrument.as_str()),
            &rank.tick,
            &held,
            &room.book.borrow(),
        )
    });
    above.map(|above| {
        let cash_after = cash.saturating_sub(above.reserved);
        (above, cash_after)
    })
}

/// The first tranches in the capital order (FIX-1025 C5, D6, 정민님 O3 10-25 "돈이 모자라면 살 수
/// 있는 만큼"; module doc, "Capital priority"): walking `order` — both sides' sized requests, best
/// first — each request's first tranche takes the account's free cash (net of the open lots' plan
/// reservation, the runner's `plan_reserve`) its betters left, less what the better-ranked
/// waiting candidates above it hold (their first tranches, [`rank_check`]). A first tranche the
/// room does not hold buys the whole shares it pays (limit and fee; a setup ladder's or a
/// starter's legs held to it, never larger than the entry), noted `cash_clipped_from_qty` — when
/// that is at least half its shares (2026-10-28, lead decision on the capital starvation: 10-28
/// 삼성E&A ₩64,910 and 팬오션 ₩6,061, one share each, while ₩17.7M sat in working buys); under
/// half, when holders above take the room it is refused `GATE_RANK_RESERVED` (naming the
/// best of them), else it goes to the arbitration whole, which denies it `INSUFFICIENT_CASH`
/// (the capital counterfactual, the earlier grant its competing opportunity) — either way the
/// trigger is released and fires again when cash frees. 2026-10-29 (the lead's 05:2x order, 정민님
/// "3차진입까지"; KR legs held `LOT_PLAN_UNFUNDED` 682 · 249 · 1,272 times on 10-26..28): the room
/// holds the first tranche **and its ladder legs** ([`legs_notional`]; a starter's main entry over
/// it is its trigger's), and they take it from the room. Legs the room does not hold are kept and
/// the first tranche gives way ([`shrink_for_legs`]), never under its largest leg (the ladder is
/// non-increasing); short even then, the first tranche and every leg each take at most the same
/// shares, the most the room holds. The half rule above judges the shares of the first tranche
/// and its legs (`cash_clipped_from_qty`, `cash_plan_scaled`); under half with the first tranche
/// alone held, `GATE_PLAN_UNFUNDED`. Whether the whole plan — a main entry too — fits is the record
/// it was (`plan_fits_cash`). A starter a trigger of its instrument supersedes takes nothing.
/// Returns the refused, removed from `order`.
fn fit_in_order(
    order: &mut Vec<(StageSide, &Prepared<'_>)>,
    outcomes: &mut [Outcome],
    starters: &mut [(usize, StarterSized)],
    cash: i128,
    fees: &FeeSchedule,
) -> Result<Vec<(StageSide, Refusal)>, PlanError> {
    let triggered: BTreeSet<String> = order
        .iter()
        .filter(|(side, _)| matches!(side, StageSide::Trigger(_)))
        .map(|(_, entry)| entry.instrument.as_str().to_owned())
        .collect();
    let mut room = cash;
    let mut refused = Vec::new();
    let mut best: Option<CandidateId> = None;
    let mut kept = Vec::with_capacity(order.len());
    for &(side, entry) in order.iter() {
        let (sized, starter) = match side {
            StageSide::Trigger(index) => match &mut outcomes[index] {
                Outcome::Request(sized) => (&mut **sized, None),
                _ => {
                    kept.push((side, entry));
                    continue;
                }
            },
            StageSide::Starter(position) => {
                if triggered.contains(entry.instrument.as_str()) {
                    kept.push((side, entry));
                    continue;
                }
                let result = &mut starters[position].1;
                (
                    &mut result.sized,
                    Some((&mut result.starter, &mut result.conditional_claim)),
                )
            }
        };
        let mut plan = match &starter {
            Some((_, claim)) => **claim,
            None => plan_beyond(sized),
        };
        let mut legs = legs_notional(match &starter {
            Some((plan_rungs, _)) => Some(&**plan_rungs),
            None => sized.ladder.as_ref().map(|ladder| &ladder.plan),
        });
        let above = sized.rank_above.clone();
        let reserved = above.as_ref().map_or(0, |above| above.reserved);
        let fit = room.saturating_sub(reserved);
        let requested = i128::from(sized.requested.raw());
        let scale = sized.requested.scale();
        if requested.saturating_add(legs) > fit {
            let limit = i128::from(sized.limit.raw());
            let shrink = {
                let rungs = match &starter {
                    Some((plan_rungs, _)) => Some(&**plan_rungs),
                    None => sized.ladder.as_ref().map(|ladder| &ladder.plan),
                };
                shrink_for_legs(rungs, (fit, requested, legs), limit, sized.qty, fees)
            };
            let shares = shrink.shares;
            // 2026-10-28 (lead decision): under half the shares is no order this pass — it waits
            // with its seat for the cash to free, as not one share did (10-29: the plan's shares).
            if shrink.planned_after * 2 < shrink.planned_before || shares < 1 {
                if let Some(above) = above.as_ref().filter(|above| above.holders > 0) {
                    let mut refusal = entry.refusal(
                        Gate::Liquidity,
                        NoTradeReason::CapitalDeny,
                        rank::condition(above, room, requested),
                    );
                    refusal.competing = above.first.clone().or_else(|| best.clone()).map(Box::new);
                    refused.push((side, refusal));
                    continue;
                }
                // 2026-10-29: the first tranche alone fits, the plan with its legs does not — no
                // order this pass (the arbitration would grant the first tranche whole, its legs
                // unfunded); it waits for cash.
                if requested <= fit {
                    let laid = legs_text(match &starter {
                        Some((plan_rungs, _)) => Some(&**plan_rungs),
                        None => sized.ladder.as_ref().map(|ladder| &ladder.plan),
                    });
                    refused.push((
                        side,
                        entry.refusal(
                            Gate::Liquidity,
                            NoTradeReason::CapitalDeny,
                            format!(
                                "{PLAN_UNFUNDED}{{plan={},cash={}}}: {} — the first tranche \
                                 {} × {} ({requested} with its fee) and the legs {laid} \
                                 ({legs}) — buys under half its shares on the free cash of \
                                 {fit}, which holds the first tranche alone; it waits for cash \
                                 (the legs are funded at the entry)",
                                requested.saturating_add(legs),
                                fit.max(0),
                                entry.draft.candidate_id,
                                sized.qty,
                                sized.limit.raw(),
                            ),
                        ),
                    ));
                    continue;
                }
                // Not one share and no holder above: the arbitration's own cash denial, on the
                // allocation's record — it takes none of the room.
                sized.evidence.push(("plan_fits_cash".into(), 0, 0));
                sized
                    .evidence
                    .push(("cash_for_entry".into(), fit.max(0), scale));
                sized
                    .evidence
                    .push(("cash_buys_qty".into(), i128::from(shares), 0));
                kept.push((side, entry));
                continue;
            }
            if shares < sized.qty {
                cash_clip(sized, shares, fees)?;
            }
            if shrink.scaled.is_some() {
                sized.evidence.push(("cash_plan_scaled".into(), 1, 0));
            }
            match starter {
                Some((plan_rungs, claim)) => {
                    scale_rungs(plan_rungs, shrink.scaled.as_deref())?;
                    let clipped = clip_plan_legs(plan_rungs, sized.qty)?;
                    *claim = rungs_notional(plan_rungs);
                    if clipped > 0 {
                        sized
                            .evidence
                            .push(("cash_legs_clipped".into(), clipped, 0));
                    }
                    plan = *claim;
                    legs = legs_notional(Some(plan_rungs));
                }
                None => {
                    if let Some(ladder) = sized.ladder.as_mut() {
                        scale_rungs(&mut ladder.plan, shrink.scaled.as_deref())?;
                        let clipped = clip_plan_legs(&mut ladder.plan, sized.qty)?;
                        if clipped > 0 {
                            sized
                                .evidence
                                .push(("cash_legs_clipped".into(), clipped, 0));
                        }
                    }
                    plan = plan_beyond(sized);
                    legs = legs_notional(sized.ladder.as_ref().map(|ladder| &ladder.plan));
                }
            }
        }
        let requested = i128::from(sized.requested.raw());
        let fits = requested.saturating_add(plan) <= fit;
        sized
            .evidence
            .push(("plan_fits_cash".into(), i128::from(fits), 0));
        sized
            .evidence
            .push(("cash_for_entry".into(), fit.max(0), scale));
        // The first tranche and its legs take their room: the legs' cash is the lot's (2026-10-29).
        room = room.saturating_sub(requested.saturating_add(legs));
        if best.is_none() {
            best = Some(entry.draft.candidate_id.clone());
        }
        kept.push((side, entry));
    }
    *order = kept;
    Ok(refused)
}

/// 2026-10-29: a plan whose first tranche fits the room but whose legs leave it under half its
/// shares ([`fit_in_order`]).
const PLAN_UNFUNDED: &str = "GATE_PLAN_UNFUNDED";

/// How a plan's legs the room does not hold are fitted to it ([`fit_in_order`], 2026-10-29): the
/// first tranche's shares, every ladder leg's new shares when the legs had to give way too (by
/// rung index; `None` = the legs kept), and the shares of the first tranche and its legs before
/// and after (the half rule).
struct Shrink {
    shares: i64,
    scaled: Option<Vec<(usize, i64)>>,
    planned_before: i128,
    planned_after: i128,
}

/// `plan`'s ladder legs as a refusal states them: `leg2 27 × 9800 · leg3 27 × 9600` (raw prices);
/// `none` without one.
fn legs_text(plan: Option<&StarterPlan>) -> String {
    let legs: Vec<String> = plan
        .into_iter()
        .flat_map(|plan| plan.rungs.iter())
        .filter(|rung| rung.kind == RungKind::Ladder)
        .map(|rung| format!("{} {} × {}", rung.id, rung.qty.raw(), rung.price.raw()))
        .collect();
    if legs.is_empty() {
        "none".to_owned()
    } else {
        legs.join(" · ")
    }
}

/// The ladder legs' money `plan` holds beyond its first tranche (`Σ qty × price` of its `LADDER`
/// rungs, account money raw) — what the room holds at the entry (2026-10-29); a starter's main
/// entry over the first tranche is its trigger's, held by the lot's reservation once it opens.
fn legs_notional(plan: Option<&StarterPlan>) -> i128 {
    plan.map_or(0, |plan| {
        plan.rungs
            .iter()
            .filter(|rung| rung.kind == RungKind::Ladder)
            .map(|rung| i128::from(rung.qty.raw()) * i128::from(rung.price.raw()))
            .sum()
    })
}

/// [`Shrink`] of a request of `qty` at `limit` (its `requested` with the fee) whose `plan` lays
/// `legs` of ladder-leg money, on `fit`: ① the legs kept, the first tranche the whole shares the
/// room pays beside them — not under the largest leg (the ladder is non-increasing; a profile's
/// legs, money-weighted, set no floor); ② short of that, the first tranche and every leg each
/// at most the same shares, the most the room holds (the first gives way before any leg) — a
/// profile's legs instead held by `fit / (requested + legs)` (floored), the first tranche what
/// is left pays.
fn shrink_for_legs(
    plan: Option<&StarterPlan>,
    (fit, requested, legs): (i128, i128, i128),
    limit: i128,
    qty: i64,
    fees: &FeeSchedule,
) -> Shrink {
    let rungs: Vec<(usize, i128, i128)> = plan.map_or_else(Vec::new, |plan| {
        plan.rungs
            .iter()
            .enumerate()
            .filter(|(_, rung)| rung.kind == RungKind::Ladder)
            .map(|(index, rung)| {
                (
                    index,
                    i128::from(rung.qty.raw()),
                    i128::from(rung.price.raw()),
                )
            })
            .collect()
    });
    let profile = plan.is_some_and(|plan| matches!(plan.origin, LadderOrigin::Profile { .. }));
    let largest = if profile {
        0
    } else {
        rungs.iter().map(|(_, qty, _)| *qty).max().unwrap_or(0)
    };
    let wanted = i128::from(qty);
    let planned_before = wanted + rungs.iter().map(|(_, qty, _)| *qty).sum::<i128>();
    let first = affordable_entry(fit.saturating_sub(legs), limit, wanted, fees);
    if i128::from(first) >= largest.max(1) {
        return Shrink {
            shares: first,
            scaled: None,
            planned_before,
            planned_after: planned_before - wanted + i128::from(first),
        };
    }
    let (shares, kept): (i128, Vec<(usize, i128)>) = if profile {
        let whole = requested.saturating_add(legs).max(1);
        let held: Vec<(usize, i128, i128)> = rungs
            .iter()
            .map(|(index, rung_qty, price)| (*index, rung_qty * fit.max(0) / whole, *price))
            .collect();
        let held_legs: i128 = held.iter().map(|(_, qty, price)| qty * price).sum();
        let shares = affordable_entry(fit.saturating_sub(held_legs), limit, wanted, fees);
        (
            i128::from(shares),
            held.iter().map(|(index, qty, _)| (*index, *qty)).collect(),
        )
    } else {
        // The flat level: the most shares the first tranche and each leg may take.
        let cost = |level: i128| {
            let entry = level * limit + fee_budget(level * limit, level, fees);
            let laid: i128 = rungs
                .iter()
                .map(|(_, qty, price)| (*qty).min(level) * price)
                .sum();
            entry + laid
        };
        let (mut low, mut high) = (0_i128, largest.min(wanted));
        while low < high {
            let mid = (low + high + 1) / 2;
            if cost(mid) <= fit {
                low = mid;
            } else {
                high = mid - 1;
            }
        }
        (
            low,
            rungs
                .iter()
                .map(|(index, qty, _)| (*index, (*qty).min(low)))
                .collect(),
        )
    };
    let shares = i64::try_from(shares.max(0)).unwrap_or(0);
    let planned_after = i128::from(shares) + kept.iter().map(|(_, qty)| *qty).sum::<i128>();
    Shrink {
        shares,
        scaled: Some(
            kept.into_iter()
                .map(|(index, qty)| (index, i64::try_from(qty.max(0)).unwrap_or(0)))
                .collect(),
        ),
        planned_before,
        planned_after,
    }
}

/// `plan`'s ladder legs held to `scaled` (by rung index, [`Shrink::scaled`]); a leg held to no
/// share is dropped. `None` keeps them.
fn scale_rungs(plan: &mut StarterPlan, scaled: Option<&[(usize, i64)]>) -> Result<(), PlanError> {
    let Some(scaled) = scaled else {
        return Ok(());
    };
    let mut kept = Vec::with_capacity(plan.rungs.len());
    for (index, rung) in plan.rungs.drain(..).enumerate() {
        match scaled.iter().find(|(at, _)| *at == index) {
            Some((_, 0)) => {}
            Some((_, qty)) => kept.push(PlannedRung {
                qty: Qty::new(*qty, rung.qty.scale()).map_err(internal)?,
                ..rung
            }),
            None => kept.push(rung),
        }
    }
    plan.rungs = kept;
    Ok(())
}

/// `Σ qty × price` of `plan`'s rungs (account money raw).
fn rungs_notional(plan: &StarterPlan) -> i128 {
    plan.rungs
        .iter()
        .map(|rung| i128::from(rung.qty.raw()) * i128::from(rung.price.raw()))
        .sum()
}

/// The whole shares of an entry of `wanted` at `limit` that `room` pays with their fee budget
/// ([`fee_budget`]), at most `wanted`; 0 when not one.
fn affordable_entry(room: i128, limit: i128, wanted: i128, fees: &FeeSchedule) -> i64 {
    if limit <= 0 || room <= 0 {
        return 0;
    }
    let mut shares = (room / limit).min(wanted);
    while shares >= 1 && shares * limit + fee_budget(shares * limit, shares, fees) > room {
        shares -= 1;
    }
    i64::try_from(shares.max(0)).unwrap_or(0)
}

/// `sized` held to `shares` (fewer than it asked) as the live cap holds it ([`live_clip`]): the
/// loss scaled, the fee budget, the exposure and the request at the new size, the old size noted
/// `cash_clipped_from_qty`.
fn cash_clip(sized: &mut Sized, shares: i64, fees: &FeeSchedule) -> Result<(), PlanError> {
    let scale = sized.requested.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let before = i128::from(sized.qty);
    let notional = i128::from(shares) * i128::from(sized.limit.raw());
    let fee = fee_budget(notional, i128::from(shares), fees);
    sized
        .evidence
        .push(("cash_clipped_from_qty".into(), before, 0));
    sized.loss = money(i128::from(sized.loss.raw()) * i128::from(shares) / before)?;
    sized.qty = shares;
    sized.fee_budget = money(fee)?;
    sized.exposure = money(notional)?;
    sized.requested = money(notional + fee)?;
    Ok(())
}

/// The money a sized trigger plans beyond its first tranche: its setup ladder's legs
/// (`Σ planned qty × planned price`, account money raw); 0 for a single-leg request.
fn plan_beyond(sized: &Sized) -> i128 {
    sized.ladder.as_ref().map_or(0, |ladder| {
        ladder
            .plan
            .rungs
            .iter()
            .map(|rung| i128::from(rung.qty.raw()) * i128::from(rung.price.raw()))
            .sum()
    })
}

/// The standing rank of `sized`'s request (gate 5, after the size — [`rank_check`]), `plan` the
/// money planned beyond it: the request with its numbers on the capital link (the capital order
/// fits it to the cash, [`fit_in_order`]).
fn ranked_request(
    entry: &Prepared<'_>,
    mut sized: Sized,
    plan: i128,
    account: &PlanAccount,
    room: Room<'_>,
) -> Result<Sized, Refusal> {
    let requested = sized.requested;
    if let Some((above, cash_after)) = rank_check(entry, account, room) {
        rank::record(&above, cash_after, requested.scale(), &mut sized.evidence);
        sized.rank_above = Some(above);
    }
    if plan > 0 {
        sized
            .evidence
            .push(("plan_beyond_entry".into(), plan, requested.scale()));
    }
    Ok(sized)
}

/// A request of `requested` stands: the tick's later requests find its first tranche's cash
/// taken (FIX-1025 C5: the plan beyond it holds nothing until its legs come within reach).
fn take_cash(requested: Money, room: Room<'_>) {
    room.cash
        .set(room.cash.get().saturating_sub(i128::from(requested.raw())));
}

/// The tick's triggers past gate 0 (module doc, "Gates"), with the batch's capital base.
fn trigger_drafts<'a>(
    input: &PlanInput<'a>,
    gates: &GateInput<'_>,
    seq: u64,
) -> Result<(i64, Vec<Prepared<'a>>), PlanError> {
    let base = batch_checks(input)?;
    let mut prepared = Vec::with_capacity(input.drafts.len());
    let mut seen = BTreeSet::new();
    for draft in input.drafts {
        if !seen.insert(draft.candidate_id.as_str()) {
            return Err(PlanError::Draft {
                candidate: draft.candidate_id.as_str().to_string(),
                reason: "two drafts for one candidate".to_string(),
            });
        }
        prepared.push(prepare(draft, input, gates.sources, seq)?);
    }
    Ok((base, prepared))
}

/// Gates 1–5 of the tick's triggers past gate 0 ([`trigger_drafts`]; module doc, "Gates"), in the
/// capital order of `composites`, sized at their `roles`.
fn trigger_stage<'a>(
    input: &PlanInput<'a>,
    (base, mut prepared): (i64, Vec<Prepared<'a>>),
    gates: &GateInput<'_>,
    room: Room<'_>,
    (roles, composites): (&role::Roles, &role::Composites),
) -> Result<TriggerStage<'a>, PlanError> {
    let PlanInput { account, at, .. } = *input;
    let now = at.decision_at_ns();
    // The capital order (module doc, "Capital priority"): grade, the sector composite, score,
    // then the entry key (lead 46 L5, 정민님 2026-10-20).
    prepared.sort_by(|left, right| {
        capital_order(left, composites)
            .cmp(&capital_order(right, composites))
            .then_with(|| left.entry_key.cmp(&right.entry_key))
    });
    let mut keys = BTreeSet::new();
    if let Some(twin) = prepared.iter().find(|entry| !keys.insert(&entry.entry_key)) {
        return Err(PlanError::Draft {
            candidate: twin.draft.candidate_id.as_str().to_string(),
            reason: "shares its entry key with another draft".to_string(),
        });
    }

    let mut claimed: BTreeMap<String, CandidateId> = BTreeMap::new();
    let mut outcomes = Vec::with_capacity(prepared.len());
    for entry in &prepared {
        // The gate table, then the sizing (module doc, "The table decides").
        let request = gate::Request {
            entry,
            input,
            claimed: &claimed,
            kind: gate::Kind::Trigger,
            standing: standing(entry, input.candidates, account, input.mode, now),
        };
        let role = role_of(entry, roles);
        let outcome = match gate::decide(request, gates, |usable, card| {
            // Gate 5's sector seats, before the size takes any room (정민님 2026-10-20).
            let seat = match sector_seat(entry, usable, room.book) {
                Ok(seat) => seat,
                Err(refusal) => return Ok(Err(refusal)),
            };
            match trigger_size(entry, usable, input, base, card, role)? {
                Ok(sized) => live_clip(entry, sized, input.policy, room.daily).map(|clipped| {
                    // The standing rank (정민님 2026-10-21): the cash the better-ranked waiting
                    // candidates hold is not this request's.
                    clipped
                        .and_then(|sized| {
                            let plan = plan_beyond(&sized);
                            ranked_request(entry, sized, plan, account, room)
                        })
                        .map(|mut sized| {
                            seat.record(&mut sized.evidence);
                            sized
                        })
                }),
                Err(refusal) => Ok(Err(refusal)),
            }
        })? {
            gate::Decided::Sized(mut sized) => {
                claimed.insert(
                    entry.instrument.as_str().to_string(),
                    entry.draft.candidate_id.clone(),
                );
                take_seat(entry, room.book);
                take_cash(sized.requested, room);
                if let Some(composite) = composites.get(&entry.intent_id) {
                    composite.record(&mut sized.evidence);
                }
                Outcome::Request(Box::new(sized))
            }
            gate::Decided::Stopped(outcome) => outcome,
        };
        outcomes.push(outcome);
    }
    Ok(TriggerStage { prepared, outcomes })
}

/// Which side a request of the one arbitration is, and where its stage keeps it.
#[derive(Clone, Copy)]
enum StageSide {
    /// The trigger at this index of its stage's `prepared` and `outcomes`.
    Trigger(usize),
    /// The starter at this position of its stage's `sized`.
    Starter(usize),
}

/// [`plan`], [`plan_starters`] and [`plan_together`]: each side staged, one
/// capital order and one arbitration over both sides' sized requests (gate
/// 6, `arbitration`), each side finished.
#[allow(clippy::too_many_lines)]
fn plan_sides(
    triggers: Option<&PlanInput<'_>>,
    starters: Option<&StarterInput<'_>>,
    gates: &GateInput<'_>,
    seq: &mut u64,
) -> Result<(PlanBatch, StarterBatch), PlanError> {
    if let (Some(triggers), Some(starters)) = (triggers, starters)
        && (triggers.account.account.account_id() != starters.account.account.account_id()
            || triggers.account.snapshot.snapshot_revision()
                != starters.account.snapshot.snapshot_revision()
            || triggers.at != starters.at
            || triggers.mode != starters.mode
            || triggers.frame_budget != starters.frame_budget)
    {
        return Err(PlanError::Account(
            "the triggers and the starters are not one account's tick".to_owned(),
        ));
    }
    // A live account's room of the day (`live_clip`): both sides take from the one, the
    // triggers first, each in its capital order.
    let daily = Cell::new(
        triggers
            .map(|input| input.policy)
            .or(starters.map(|input| input.policy))
            .and_then(|policy| policy.live_caps.as_ref())
            .map_or(i128::MAX, |caps| i128::from(caps.daily_left.raw())),
    );
    // Both sides past gate 0, and the sector composite over all of them (정민님 2026-10-20): one
    // capital order for the probe, each stage and the arbitration.
    let trigger_drafted = triggers
        .map(|input| trigger_drafts(input, gates, *seq))
        .transpose()?;
    let starter_drafted = starters
        .map(|input| starter_drafts(input, gates, *seq))
        .transpose()?;
    let composites = tick_composites(
        triggers.zip(
            trigger_drafted
                .as_ref()
                .map(|(_, prepared)| prepared.as_slice()),
        ),
        starters.zip(
            starter_drafted
                .as_ref()
                .map(|drafted| drafted.prepared.as_slice()),
        ),
        gates,
    );
    // The account's sector seats (정민님 2026-10-20): both sides take from the one, the triggers
    // first, as the day's room.
    let book = RefCell::new(match (triggers, starters) {
        (Some(input), other) => sector_book(
            input.account,
            &[Some(input.market), other.map(|input| input.market)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>(),
            [],
        ),
        (None, Some(input)) => sector_book(input.account, &[input.market], []),
        (None, None) => role::SectorBook::default(),
    });
    // The standing rank (정민님 2026-10-21): the triggers' table, the tick's own candidates of
    // both sides, the account's free cash.
    let rank = triggers.and_then(|input| input.rank).map(|table| RankRoom {
        table,
        tick: triggers
            .into_iter()
            .flat_map(|input| input.drafts.iter().map(|draft| &draft.candidate_id))
            .chain(starters.into_iter().flat_map(|input| {
                input
                    .starters
                    .iter()
                    .map(|starter| &starter.draft.candidate_id)
            }))
            .map(|candidate| candidate.as_str().to_owned())
            .collect(),
    });
    // The account's free cash (net of the open lots' plan reservation), which every request's
    // first tranche takes from in the capital order (FIX-1025 C5).
    let cash = Cell::new(
        triggers
            .map(|input| input.account)
            .or(starters.map(|input| input.account))
            .map_or(0, |account| {
                i128::from(account.snapshot.cash_available().raw())
            }),
    );
    let room = Room {
        daily: &daily,
        book: &book,
        rank: rank.as_ref(),
        cash: &cash,
    };
    // FLOW-1018 §1-4: the sector roles, before either side is staged.
    let roles = tick_roles(triggers, starters, gates, *seq, room, &composites)?;
    let mut trigger = match (triggers, trigger_drafted) {
        (Some(input), Some(drafted)) => {
            trigger_stage(input, drafted, gates, room, (&roles, &composites))?
        }
        _ => TriggerStage {
            prepared: Vec::new(),
            outcomes: Vec::new(),
        },
    };
    let mut starter = match (starters, starter_drafted) {
        (Some(input), Some(drafted)) => {
            starter_stage(input, drafted, gates, room, (&roles, &composites))?
        }
        _ => StarterStage::default(),
    };
    // The account, its limits, its budget and the instant: both sides' one.
    let (account, (limits, fees), frame_budget, at) = match (triggers, starters) {
        (Some(input), _) => (
            input.account,
            (&input.policy.limits, &input.policy.fees),
            input.frame_budget,
            input.at,
        ),
        (None, Some(input)) => (
            input.account,
            (&input.policy.limits, &input.policy.fees),
            input.frame_budget,
            input.at,
        ),
        (None, None) => return Ok((PlanBatch::default(), StarterBatch::default())),
    };
    let now = at.decision_at_ns();

    // Gate 6: one arbitration over every sized request of both sides, in the
    // capital order (grade, the sector composite, score, then the entry key), held to the outbox's
    // frame budget. `arbitrate` orders by key alone, so a batch either side
    // would mint for — a setup draft, a grade out of entry-key order — or one
    // both sides request in is arbitrated under keys minted in the capital
    // order; any other keeps its entry keys. No per-pair concurrency cap
    // (정민님 2026-10-13 03:0x): the pair's cap and open count are recorded on
    // the link (`setup_numbers`); the account limits alone arbitrate.
    let mut cursor = *seq;
    let unfunded: Vec<(StageSide, Refusal)>;
    let (arbitrated, triggered) = {
        let mut order: Vec<(StageSide, &Prepared<'_>)> = Vec::new();
        for (index, (entry, outcome)) in trigger.prepared.iter().zip(&trigger.outcomes).enumerate()
        {
            if matches!(outcome, Outcome::Request(_)) {
                order.push((StageSide::Trigger(index), entry));
            }
        }
        for (position, (index, _)) in starter.sized.iter().enumerate() {
            order.push((StageSide::Starter(position), &starter.prepared[*index].1));
        }
        order.sort_by(|left, right| {
            capital_order(left.1, &composites)
                .cmp(&capital_order(right.1, &composites))
                .then_with(|| left.1.entry_key.cmp(&right.1.entry_key))
        });
        // The first tranches, in the capital order (FIX-1025 C5, D6).
        unfunded = fit_in_order(
            &mut order,
            &mut trigger.outcomes,
            &mut starter.sized,
            i128::from(account.snapshot.cash_available().raw()),
            fees,
        )?;
        let triggered = order
            .iter()
            .any(|(side, _)| matches!(side, StageSide::Trigger(_)));
        let minting =
            trigger.mints() || starter.mints() || (triggered && !starter.sized.is_empty());
        let mut joint = Vec::with_capacity(order.len());
        for &(side, entry) in &order {
            let key = if minting {
                minted_key(entry, &mut cursor)?
            } else {
                entry.entry_key.clone()
            };
            let request = match side {
                StageSide::Trigger(index) => match &trigger.outcomes[index] {
                    // A setup ladder declares its tranches; every other request one.
                    Outcome::Request(sized) => {
                        let tranches = sized
                            .ladder
                            .as_ref()
                            .map_or(PLANNED_TRANCHES, |ladder| ladder.tranches);
                        request(entry, sized, tranches, key)?
                    }
                    _ => {
                        return Err(internal(
                            "a trigger in the capital order without its request",
                        ));
                    }
                },
                StageSide::Starter(position) => {
                    let result = &starter.sized[position].1;
                    request(entry, &result.sized, result.planned_tranches, key)?
                }
            };
            joint.push(arbitration::Joint {
                entry,
                starter: matches!(side, StageSide::Starter(_)),
                request,
            });
        }
        let arbitrated = if joint.is_empty() {
            arbitration::Arbitrated {
                verdicts: BTreeMap::new(),
                allocation: None,
            }
        } else {
            arbitration::arbitrate_joint(
                gates.judgment,
                &joint,
                (&account.snapshot, limits),
                frame_budget,
                now,
            )?
        };
        (arbitrated, triggered)
    };
    // The requests whose first tranche the cash does not buy one share of: refused, never
    // arbitrated.
    let mut dropped: Vec<usize> = Vec::new();
    for (side, refusal) in unfunded {
        match side {
            StageSide::Trigger(index) => {
                trigger.outcomes[index] = Outcome::Refused(refusal, None);
            }
            StageSide::Starter(position) => {
                let index = starter.sized[position].0;
                skip_starter(
                    &mut starter.batch,
                    &starter.prepared[index].1,
                    STARTER_REFUSED,
                    describe(&refusal),
                );
                dropped.push(position);
            }
        }
    }
    dropped.sort_unstable();
    for position in dropped.into_iter().rev() {
        starter.sized.remove(position);
    }

    let mut plans = match triggers {
        Some(input) => finish_triggers(input, trigger, &arbitrated, &mut cursor)?,
        None => PlanBatch::default(),
    };
    let mut starts = match starters {
        Some(input) => finish_starters(input, starter, &arbitrated, &mut cursor)?,
        None => StarterBatch::default(),
    };
    // One arbitration, one commit: the triggers' batch carries it when a
    // trigger requested, else the starters'.
    let commit = arbitrated.allocation.map(|allocation| {
        let record = allocation.record();
        AllocationCommit {
            allocation_id: format!("allocation:{}", record.input_digest),
            decided_at_ns: now,
            record,
        }
    });
    if triggered {
        plans.allocation = commit;
    } else {
        starts.allocation = commit;
    }
    *seq = cursor;
    Ok((plans, starts))
}

/// A trigger past the outbox's frame budget (`a2`): the batch's earlier
/// grants use what the outbox takes this tick.
fn outbox_refusal(entry: &Prepared<'_>, frame_budget: usize) -> Refusal {
    entry.refusal(
        Gate::Outbox,
        NoTradeReason::SafetyDeny,
        format!(
            "OUTBOX_BACKPRESSURE: the execution outbox takes {frame_budget} more \
             intents this tick and the batch's earlier grants use them"
        ),
    )
}

/// The triggers' batch: each draft's row, release, plan and links, by what
/// its gates and the arbitration made of it (module doc, "Gates").
#[allow(clippy::too_many_lines)]
fn finish_triggers(
    input: &PlanInput<'_>,
    stage: TriggerStage<'_>,
    arbitrated: &arbitration::Arbitrated,
    cursor: &mut u64,
) -> Result<PlanBatch, PlanError> {
    let PlanInput {
        account,
        at,
        frame_budget,
        ..
    } = *input;
    let mut batch = PlanBatch {
        cards: stage
            .prepared
            .iter()
            .filter_map(|entry| {
                let card = entry.card.as_ref()?;
                Some((
                    entry.draft.candidate_id.clone(),
                    card.card.clone(),
                    entry_stock_grade(card),
                    CardCauses::of(card),
                ))
            })
            .collect(),
        ..PlanBatch::default()
    };
    let account_ref = format!(
        "account:{}@{}",
        account.account.account_id(),
        account.snapshot.snapshot_revision()
    );
    let evidence = |entry: &Prepared<'_>| {
        let mut refs = entry.evidence.clone();
        refs.push(account_ref.clone());
        // What the capital base read each holding at (lead 46 2026-10-13).
        refs.extend(account.capital_base_evidence.iter().cloned());
        refs
    };
    // Each setup pair's lots as its next request finds them: the account's
    // open ones and the batch's earlier grants (`setup_open`).
    let mut held: BTreeMap<&str, u32> = BTreeMap::new();
    for (entry, outcome) in stage.prepared.iter().zip(stage.outcomes) {
        let candidate = &entry.draft.candidate_id;
        match outcome {
            Outcome::Skip(skipped, release) => {
                if let Some(marker) = release {
                    batch.released.push((candidate.clone(), marker));
                }
                batch.skipped.push(skipped);
            }
            Outcome::Held(state) => batch.held.push((candidate.clone(), state)),
            Outcome::Registered => batch.directives.push(CandidateDirective::MarkOrdered {
                candidate: candidate.clone(),
                intent_id: entry.intent_id.clone(),
            }),
            Outcome::Refused(refusal, marker) => {
                let row = policy_row(entry, at, &refusal, evidence(entry))?;
                release(&mut batch, entry, row, (refusal.release_reason(), marker));
            }
            Outcome::Defect(refusal, code) => {
                batch
                    .defects
                    .push((candidate.clone(), code, refusal.condition.clone()));
                let row = policy_row(entry, at, &refusal, evidence(entry))?;
                release(&mut batch, entry, row, (refusal.reason, None));
            }
            Outcome::Request(sized) => {
                let verdict = arbitrated
                    .verdicts
                    .get(&entry.intent_id)
                    .ok_or_else(|| internal("a request without its arbitration"))?;
                let (grant, competing) = match verdict {
                    arbitration::Verdict::Arbitrated { grant, competing } => (grant, competing),
                    arbitration::Verdict::Backpressure => {
                        let refusal = outbox_refusal(entry, frame_budget);
                        let row = policy_row(entry, at, &refusal, evidence(entry))?;
                        release(&mut batch, entry, row, (refusal.reason, None));
                        continue;
                    }
                    // `a1`: only a defect reaches it (module doc of `arbitration`).
                    arbitration::Verdict::Taken(earlier) => {
                        let claimed = BTreeMap::from([(
                            entry.instrument.as_str().to_owned(),
                            earlier.clone(),
                        )]);
                        let refusal = taken_refusal(entry, &claimed)
                            .ok_or_else(|| internal("a taken instrument without its claim"))?;
                        let row = policy_row(entry, at, &refusal, evidence(entry))?;
                        release(&mut batch, entry, row, (refusal.reason, None));
                        continue;
                    }
                    arbitration::Verdict::Superseded => {
                        return Err(internal("a trigger superseded by a trigger"));
                    }
                    arbitration::Verdict::Defect(condition) => {
                        let refusal = Refusal::new(
                            Gate::Outbox,
                            NoTradeReason::SafetyDeny,
                            Quality::Conflicted,
                            condition.clone(),
                        );
                        batch.defects.push((
                            candidate.clone(),
                            gate::PLAN_GATE_DEFECT,
                            condition.clone(),
                        ));
                        let row = policy_row(entry, at, &refusal, evidence(entry))?;
                        release(&mut batch, entry, row, (refusal.reason, None));
                        continue;
                    }
                };
                let open = entry.setup.as_ref().map(|setup| {
                    held.entry(setup.scope.as_str())
                        .or_insert_with(|| input.setup.open.get(&setup.scope).copied().unwrap_or(0))
                });
                let mut numbers = setup_numbers(entry, open.as_deref().copied().unwrap_or(0))?;
                if let Some(ladder) = &sized.ladder {
                    for &(label, raw, scale) in &ladder.numbers {
                        numbers.push(number(label, raw, scale)?);
                    }
                }
                if grant.is_granted()
                    && let Some(open) = open
                {
                    *open += 1;
                }
                let capital = capital_link(entry, &sized, grant.granted(), numbers, cursor)?;
                let capital_id = capital.link_id.clone();
                batch.links.push(capital);
                let Some(denial) = grant.denial() else {
                    let (plan, order) =
                        entry_plan(entry, &sized, account, input.mode, &capital_id, cursor)?;
                    if let Some(ladder) = &sized.ladder {
                        batch
                            .setup_ladders
                            .insert(entry.intent_id.clone(), ladder.plan.clone());
                    }
                    if let Some(stop) = sized.initial_stop {
                        batch.entry_stops.insert(entry.intent_id.clone(), stop);
                    }
                    batch.plans.push(plan);
                    batch.links.push(order);
                    batch.directives.push(CandidateDirective::MarkOrdered {
                        candidate: candidate.clone(),
                        intent_id: entry.intent_id.clone(),
                    });
                    continue;
                };
                let Some(allocation) = arbitrated.allocation.as_ref() else {
                    return Err(internal("a denial without an allocation"));
                };
                let mut refs = evidence(entry);
                refs.push(format!("allocation:{}", allocation.allocation_hash()));
                let (row, reason) =
                    capital_row(entry, at, &sized, denial, competing.clone(), refs)?;
                release(&mut batch, entry, row, (reason, None));
            }
        }
    }
    Ok(batch)
}

/// The arbitration key of `entry` in a batch arbitrated in the capital order
/// (module doc, "Capital priority"): the next sequence value, then the entry
/// link's class, source and id.
fn minted_key(entry: &Prepared<'_>, cursor: &mut u64) -> Result<OrderingKey, PlanError> {
    *cursor = cursor.checked_add(1).ok_or(PlanError::SeqExhausted)?;
    Ok(OrderingKey {
        engine_delivery_seq: *cursor,
        priority_class: entry.entry_key.priority_class,
        source_seq: entry.entry_key.source_seq,
        stable_id: entry.entry_key.stable_id.clone(),
    })
}

/// The decision link's numbers of a setup draft (`plan/impl/STR-31-setups.md`
/// §4 "New codes"): its row's `capital_rank`, `capital_value_ppm`,
/// `capital_source_<source>` and `measurement_insufficient` — or
/// `priority_row_missing` — then `setup_cap`, `setup_open` (`open`, the lots
/// the pair held as this request found it) and `t3_next_session` for a T3
/// order. None for another draft.
fn setup_numbers(entry: &Prepared<'_>, open: u32) -> Result<Vec<NumericObservation>, PlanError> {
    let Some(setup) = &entry.setup else {
        return Ok(Vec::new());
    };
    let mut numbers = Vec::new();
    match &setup.row {
        Some(row) => {
            numbers.push(number("capital_rank", i128::from(row.rank), 0)?);
            numbers.push(number("capital_value_ppm", i128::from(row.value_ppm), 0)?);
            numbers.push(number(row.source.link_label(), 1, 0)?);
            if row.status != PriorityStatus::Measured {
                numbers.push(number("measurement_insufficient", 1, 0)?);
            }
        }
        None => numbers.push(number("priority_row_missing", 1, 0)?),
    }
    numbers.push(number("setup_cap", i128::from(setup.cap()), 0)?);
    numbers.push(number("setup_open", i128::from(open), 0)?);
    // The old concurrency cap, recorded only (정민님 2026-10-13 03:0x).
    if open >= setup.cap() {
        numbers.push(number("setup_cap_reached", 1, 0)?);
    }
    if setup.timing == Timing::CloseConfirm {
        numbers.push(number("t3_next_session", 1, 0)?);
    }
    // TRADING-PIPELINE §7-3 (lead 46): a support scenario says why it is one and how deep its
    // revisions went (recorded only), so the forward measurement counts "found as a breakout,
    // entered as a support" apart.
    if let Some(support) = entry.draft.scenario.coordinates().support() {
        numbers.push(number(
            &format!("scenario_support_{}", support.cause.to_ascii_lowercase()),
            1,
            0,
        )?);
        numbers.push(number(
            "scenario_revision_depth",
            i128::from(support.depth),
            0,
        )?);
        numbers.push(number(
            "scenario_support_from_entry",
            i128::from(support.from_entry.raw()),
            support.from_entry.scale(),
        )?);
    }
    Ok(numbers)
}

/// How many leading requests of `allocation` fit the frame budget: all of them
/// when it grants at most `budget`, else those before its `budget + 1`-th
/// grant.
fn within_budget(allocation: &Allocation, budget: usize) -> usize {
    let mut granted = 0;
    for (index, grant) in allocation.grants().iter().enumerate() {
        if grant.is_granted() {
            if granted == budget {
                return index;
            }
            granted += 1;
        }
    }
    allocation.grants().len()
}

/// Gate 0 for one draft (module doc, "Gates"), and what gate 3 reads of its
/// package and facts.
fn prepare<'a>(
    draft: &'a EntryIntentDraft,
    input: &PlanInput<'a>,
    sources: &Sources,
    seq: u64,
) -> Result<Prepared<'a>, PlanError> {
    prepare_with(draft, input, Card::Read(sources), seq)
}

/// Where [`prepare_with`] takes the draft's playbook card from.
enum Card<'s> {
    /// Read now from the gate table's sources ([`card_of`]) — every trigger and preview.
    Read(&'s Sources),
    /// Given: a waiting candidate's preview card ([`HoldCard`], the standing rank's hold).
    Given(Box<Option<PlaybookCard>>),
}

/// [`prepare`] with the card from `card`.
fn prepare_with<'a>(
    draft: &'a EntryIntentDraft,
    input: &PlanInput<'a>,
    card: Card<'_>,
    seq: u64,
) -> Result<Prepared<'a>, PlanError> {
    let now = input.at.decision_at_ns();
    let candidate = &draft.candidate_id;
    let malformed = |reason: String| PlanError::Draft {
        candidate: candidate.as_str().to_string(),
        reason,
    };
    let entry = draft
        .decision
        .item(StepKind::EntryPmIntent)
        .ok_or_else(|| malformed("the decision carries no ENTRY_PM_INTENT link".to_string()))?;
    if draft.decision.item(StepKind::CapitalDecision).is_some()
        || draft.decision.item(StepKind::OrderIntent).is_some()
    {
        return Err(malformed(
            "the decision is past its entry intent".to_string(),
        ));
    }
    // Lead 46 2026-10-13: a trigger held for its broker truth is judged again
    // on a later tick as it was drafted (`runner.rs` `hold_for_truth`). Its
    // decision stays the trigger's — the instant its record states, which a
    // restarted runner finds its intent by (`entry_intent_id`) — and
    // `standing` skips it once the record is not TRIGGERED at that instant.
    let decided = draft_decided_at(draft)
        .filter(|at| *at <= now)
        .ok_or_else(|| {
            malformed(format!(
                "entry link {} was not decided at or before {now}",
                entry.id()
            ))
        })?;
    let stem = format!("{candidate}@{decided}");
    let entry_link = TapeLink::link_id_for(StepKind::EntryPmIntent, entry.id());
    if !draft.links.iter().any(|link| link.link_id == entry_link) {
        return Err(malformed(format!("its links do not carry {entry_link}")));
    }
    if entry.ordering().engine_delivery_seq > seq {
        return Err(PlanError::SeqRegression {
            issued: entry.ordering().engine_delivery_seq,
            supplied: seq,
        });
    }
    let scenario = &draft.scenario;
    let pin = &draft.pin;
    if scenario.candidate_id() != candidate
        || pin.strategy_package_id() != candidate.strategy_id()
        || pin.management_owner_strategy() != candidate.strategy_id()
        || pin.package_version() != candidate.strategy_version()
        || pin.scenario_id() != scenario.scenario_id()
        || pin.originating_scenario_revision() != scenario.revision()
        || pin.entry_decision_id() != entry.id()
    {
        return Err(malformed(
            "its pin, scenario and entry link name different decisions".to_string(),
        ));
    }
    let package_error = |reason: String| PlanError::Package {
        candidate: candidate.as_str().to_string(),
        reason,
    };
    let member = input
        .active
        .members
        .get(candidate.strategy_id())
        .ok_or_else(|| package_error("is not in the active set".to_string()))?;
    let compiled = &member.verified.compiled;
    if compiled.frozen.ir.identity.version != candidate.strategy_version()
        || compiled.package_hash != pin.package_hash()
    {
        return Err(package_error(format!(
            "{}@{} is loaded, the pin names {}@{}",
            compiled.package_hash,
            compiled.frozen.ir.identity.version,
            pin.package_hash(),
            pin.package_version()
        )));
    }

    let facts = input.market.instruments.get(candidate.instrument_id());
    let quality = facts.map_or(Quality::Missing, |facts| {
        worse_of(
            event_quality(facts.last_market_event_ns, now),
            quote_quality(facts.quote, input, now),
        )
    });
    let usable = usability(
        candidate,
        &compiled.frozen.ir,
        facts,
        draft,
        input.account,
        quality,
    );
    let suffix = account_suffix(input.account.account.account_id(), input.mode);
    let mut setup = setup_draft(candidate, &compiled.frozen.ir, &compiled.abi, input)?;
    // TRADING-PIPELINE §7-3 (lead 46): a support scenario is a pullback buy — its playbook's
    // card and its timing's limit (at E), the pair's catalog row and cap kept.
    let support = stock_strategy::playbook::support_of(draft.scenario.coordinates());
    if let (Some(setup), Some((_, timing))) = (setup.as_mut(), support) {
        setup.timing = timing;
    }
    // STR-32 §0-2: the playbook card, for a draft the planner can size.
    let read_sources = match &card {
        Card::Read(sources) => Some(*sources),
        Card::Given(_) => None,
    };
    let card = match (&usable, card) {
        (Ok(_), Card::Read(sources)) => card_of(draft, &compiled.frozen.ir, input, sources, now)?,
        (Ok(_), Card::Given(card)) => *card,
        (Err(_), _) => None,
    };
    // 2026-10-28: a package that gates stock grades but whose draft has no card (PB-EVT) still
    // reads the stock's grade — the same record, run and as-of order as a card's.
    let cardless_grade = match (&card, read_sources) {
        (None, Some(sources)) if compiled.frozen.ir.entry.stock_grades.is_some() => {
            Some(stock_features::score_supply::stock_grade_of(
                sources,
                input.account.account.market(),
                candidate.instrument_id(),
                now,
            ))
        }
        _ => None,
    };
    // OVERHAUL-1103 O-17: the earnings reading the host handed for the instrument.
    let earnings = read_sources.and_then(|sources| {
        sources
            .earnings(input.account.account.market(), candidate.instrument_id())
            .cloned()
    });
    Ok(Prepared {
        draft,
        instrument: InstrumentId::new(candidate.instrument_id()).map_err(internal)?,
        entry_link,
        entry_key: entry.ordering().clone(),
        fingerprint: entry.semantic_fingerprint().to_string(),
        intent_id: format!("{}{suffix}", entry_intent_id(candidate, decided)),
        lot_id: format!("{}{suffix}", entry_lot_id(candidate, decided)),
        capital_id: format!("capital:{stem}"),
        decided_at_ns: decided,
        pin: PackagePin::new(
            pin.strategy_package_id(),
            pin.package_hash(),
            pin.package_version(),
        )
        .map_err(internal)?,
        evidence: read_set_refs(draft.decision.market_fact_ids()),
        quality,
        usable,
        setup,
        card,
        graded: ScenarioFactory::of(&compiled.frozen.ir) == Ok(ScenarioFactory::SetupV2),
        stock_grades: compiled
            .frozen
            .ir
            .entry
            .admitted_stock_grades()
            .map(|declared| admitted_in_market(input.account.account.market(), &declared)),
        cardless_grade,
        earnings,
        d3_filter: compiled
            .frozen
            .ir
            .entry
            .d3_filter_in(input.account.account.market().code()),
        rule_archetype: compiled
            .frozen
            .ir
            .discovery
            .policy_ref
            .as_ref()
            .and_then(DiscoveryRule::of)
            .filter(|rule| rule.kind() != DiscoveryKind::Setups)
            .and_then(DiscoveryRule::entry_archetype),
    })
}

/// Gate 3's first rows (the gate table's `g10a`–`g10g`): the package is one
/// this planner sizes, and the instrument's facts are the account's to size
/// with — or which of them is not, and its refusal.
fn usability<'a>(
    candidate: &CandidateId,
    ir: &NormalizedStrategyIr,
    facts: Option<&'a InstrumentFacts>,
    draft: &EntryIntentDraft,
    account: &PlanAccount,
    quality: Quality,
) -> Result<Usable<'a>, Unusable> {
    let refuse =
        |kind: UnusableKind, reason: NoTradeReason, quality: Quality, condition: String| Unusable {
            kind,
            refusal: Refusal::new(Gate::Instrument, reason, quality, condition),
        };
    let sizing = match &ir.capital_policy {
        CapitalPolicy::RiskBased {
            risk_budget_policy_ref,
            ..
        } => Sizing::Risk {
            budget: RiskBudget::of(risk_budget_policy_ref).ok_or_else(|| {
                refuse(
                    UnusableKind::RiskBudget,
                    NoTradeReason::SafetyDeny,
                    quality,
                    format!(
                        "UNSUPPORTED_RISK_BUDGET: {risk_budget_policy_ref} of {} has no rate here",
                        candidate.strategy_id()
                    ),
                )
            })?,
        },
        CapitalPolicy::TargetWeight {
            target_weight_bps,
            accumulation_plan_ref,
        } => {
            if !ACCUMULATION_PLANS.contains(&accumulation_plan_ref.as_str()) {
                return Err(refuse(
                    UnusableKind::AccumulationPlan,
                    NoTradeReason::SafetyDeny,
                    quality,
                    format!(
                        "UNSUPPORTED_ACCUMULATION_PLAN: {accumulation_plan_ref} of {} is not planned here",
                        candidate.strategy_id()
                    ),
                ));
            }
            Sizing::TargetWeight {
                target_weight_bps: *target_weight_bps,
            }
        }
        other => {
            return Err(refuse(
                UnusableKind::CapitalPolicy,
                NoTradeReason::SafetyDeny,
                quality,
                format!(
                    "UNSUPPORTED_CAPITAL_POLICY: {} sizes by {}; RISK_BASED (STRATEGY.md §5-3) \
                     and TARGET_WEIGHT (§7-2) are planned",
                    candidate.strategy_id(),
                    other.kind_code()
                ),
            ));
        }
    };
    let instrument = candidate.instrument_id();
    let not_ready = |kind: UnusableKind, quality: Quality, condition: String| {
        Err(refuse(
            kind,
            NoTradeReason::DataNotReady,
            quality,
            condition,
        ))
    };
    let Some(facts) = facts else {
        return not_ready(
            UnusableKind::FactsMissing,
            Quality::Missing,
            format!("no market facts for {instrument}"),
        );
    };
    let market = account.account.market();
    if facts.market != market {
        return not_ready(
            UnusableKind::MarketMismatch,
            Quality::Unsupported,
            format!(
                "MARKET_MISMATCH: facts of a {} instrument for a {} account",
                facts.market.code(),
                market.code()
            ),
        );
    }
    let scale = account.snapshot.scale();
    let coordinates = draft.scenario.coordinates();
    let prices = [
        Some(coordinates.entry()),
        coordinates.stop(),
        coordinates.target(),
    ];
    if prices
        .iter()
        .flatten()
        .chain(facts.adv_turnover.as_ref())
        .any(|amount| amount.scale() != scale)
    {
        return not_ready(
            UnusableKind::ScaleMismatch,
            Quality::Unsupported,
            format!(
                "SCALE_MISMATCH: scenario prices and ADV must be at the account's money scale {scale}"
            ),
        );
    }
    if let Some(adv) = facts.adv_turnover
        && adv.raw() < 0
    {
        return not_ready(
            UnusableKind::AdvNegative,
            Quality::Conflicted,
            format!("ADV {} of {instrument} is negative", adv.raw()),
        );
    }
    Ok(Usable {
        facts,
        sizing,
        x_model: x_model_of(ir),
    })
}

/// A record that is no longer the draft's trigger, or whose intent is
/// registered ([`standing`]; the gate table's `g0*`).
enum Standing {
    /// Skipped: [`STALE_DRAFT`], [`ALREADY_ORDERED`] or [`EXPIRED_DRAFT`].
    Skip(SkippedDraft),
    /// The intent is registered already: the candidate is only marked ordered.
    Registered,
}

/// A draft whose record is no longer its trigger (`g0a`).
const STALE_DRAFT: &str = "STALE_DRAFT";
/// A draft ordered under its intent already (`g0b`).
const ALREADY_ORDERED: &str = "ALREADY_ORDERED";
/// A draft whose scenario expired (`g0c`).
const EXPIRED_DRAFT: &str = "EXPIRED_DRAFT";
/// A starter whose record is not a starter's to take (`g0s1`, [`starter_standing`]).
const STARTER_STALE: &str = "STARTER_STALE";
/// A starter outside its band (`g0s2`, `decide_starter_band`).
const STARTER_INELIGIBLE: &str = "STARTER_INELIGIBLE";
/// A starter refused at a gate: the record's reason and condition follow.
const STARTER_REFUSED: &str = "STARTER_REFUSED";

/// Whether an account of `mode` keeps its own book of a candidate's entry: a paper or a live
/// account (`PAPER`, `LIMITED_LIVE`) plans on its own ledger and moves no candidate — the
/// candidate's entry state is the Shadow account's (FIX-1021 A8: one account's order or refusal
/// never decides whether another plans).
const fn own_book(mode: ExecutionMode) -> bool {
    matches!(mode, ExecutionMode::Paper | ExecutionMode::LimitedLive)
}

/// Whether the candidate's record is still the draft's trigger; `None` = it
/// is, and the intent is not registered: plan it. An account that keeps its
/// own book ([`own_book`]) reads the record's scenario, floor and expiry, never
/// its entry state: the Shadow account's order or release of the candidate is
/// no answer of its own (FIX-1021 A8) — its one order per instrument is its
/// ledger's (`INSTRUMENT_HELD`, `INSTRUMENT_WORKING`).
fn standing(
    entry: &Prepared<'_>,
    candidates: &CandidateRegistry,
    account: &PlanAccount,
    mode: ExecutionMode,
    now: i64,
) -> Option<Standing> {
    let candidate = &entry.draft.candidate_id;
    let skip = |code: &'static str, detail: String| {
        Some(Standing::Skip(SkippedDraft {
            candidate: candidate.clone(),
            code,
            detail,
        }))
    };
    let Some(record) = candidates.get(candidate) else {
        return skip(
            STALE_DRAFT,
            "the registry holds no such candidate".to_string(),
        );
    };
    if !record.is_open() {
        return skip(STALE_DRAFT, "the candidate is closed".to_string());
    }
    if record.scenario() != Some(&entry.draft.scenario) {
        return skip(
            STALE_DRAFT,
            "the candidate carries another scenario".to_string(),
        );
    }
    match record.entry() {
        _ if own_book(mode) => {}
        // A draft of an earlier tick (a trigger held for its broker truth)
        // is the record's trigger only at the instant it was decided.
        Some(EntryState::Triggered)
            if entry.decided_at_ns < now
                && record.last_step_at_ns() != Some(entry.decided_at_ns) =>
        {
            return skip(
                STALE_DRAFT,
                format!(
                    "triggered at {:?}, the draft was decided at {}",
                    record.last_step_at_ns(),
                    entry.decided_at_ns
                ),
            );
        }
        Some(EntryState::Triggered) => {}
        Some(EntryState::OrderPending) => {
            return match record.order() {
                Some(order) if order.intent_id == entry.intent_id => skip(
                    ALREADY_ORDERED,
                    format!("ordered under {} at {}", order.intent_id, order.at_ns),
                ),
                _ => skip(
                    STALE_DRAFT,
                    "the candidate is ordered under another intent".to_string(),
                ),
            };
        }
        other => {
            return skip(
                STALE_DRAFT,
                format!("the entry is {}", other.map_or("absent", EntryState::code)),
            );
        }
    }
    if now < record.floor_ns() {
        return skip(
            STALE_DRAFT,
            format!("the record's floor {} is after {now}", record.floor_ns()),
        );
    }
    if record.revision() == u32::MAX {
        return skip(
            STALE_DRAFT,
            "the record's revision is exhausted".to_string(),
        );
    }
    if now >= entry.draft.scenario.coordinates().expiry_at_ns() {
        return skip(
            EXPIRED_DRAFT,
            "the scenario expired; the scan's TTL closes it".to_string(),
        );
    }
    if account.registered_intents.contains(&entry.intent_id) {
        return Some(Standing::Registered);
    }
    None
}

/// The market event's quality at `now`: the label of the draft's refusal rows
/// (`data_quality`) — no entry row refuses on it (FIX-1021 §2-4).
fn event_quality(last_event_ns: Option<i64>, now: i64) -> Quality {
    let Some(last) = last_event_ns else {
        return Quality::Missing;
    };
    let age = i128::from(now) - i128::from(last);
    if age < 0 {
        Quality::Missing
    } else if age >= i128::from(ENTRY_BLOCK_TIER_NS) {
        Quality::Stale
    } else {
        Quality::Healthy
    }
}

/// The quote's quality at `now` — age first, then quality. A replay without a
/// quote is `HEALTHY` with nothing to use: the spread is not observed. The
/// label of the draft's refusal rows (`data_quality`) — no entry row refuses on
/// it (FIX-1021 §2-4: a resting limit needs no live quote).
fn quote_quality(quote: Option<PreflightQuote>, input: &PlanInput<'_>, now: i64) -> Quality {
    let Some(quote) = quote else {
        return if input.mode == ExecutionMode::Replay {
            Quality::Healthy
        } else {
            Quality::Missing
        };
    };
    let age = i128::from(now) - i128::from(quote.as_of_ns());
    if age < 0 {
        Quality::Missing
    } else if age > i128::from(input.policy.quote_max_age_ns) {
        Quality::Stale
    } else {
        quote.quality()
    }
}

/// Gate 0's checks of the batch as a whole — the mode may hand off, the
/// snapshot and the fee schedule are the account's, a positive quote
/// tolerance — and the capital base the sizing reads (account money raw).
fn batch_checks(input: &PlanInput<'_>) -> Result<i64, PlanError> {
    let PlanInput {
        account,
        policy,
        mode,
        ..
    } = *input;
    if !hands_off(mode) {
        return Err(PlanError::UnsupportedMode(mode));
    }
    if account.snapshot.account_id().as_str() != account.account.account_id() {
        return Err(PlanError::Account(format!(
            "snapshot of {} for account {}",
            account.snapshot.account_id(),
            account.account.account_id()
        )));
    }
    if policy.fees.market() != account.account.market() {
        return Err(PlanError::Account(format!(
            "{} fees for a {} account",
            policy.fees.market().code(),
            account.account.market().code()
        )));
    }
    if policy.quote_max_age_ns <= 0 {
        return Err(PlanError::Policy(format!(
            "the quote tolerance must be positive, got {}ns",
            policy.quote_max_age_ns
        )));
    }
    Ok(account.snapshot.capital_base().map_err(internal)?.raw())
}

/// Gates 0–5 of one draft as [`plan`] judges it — the same batch checks,
/// `prepare` and the gate table (module doc, "One path for a preview"): the
/// sized request, or the refusal its row would state. `claimed` holds the
/// instruments sized earlier in the reader's own batch (empty for one draft
/// alone); `seq` is the cursor the draft's links were keyed below; `gates`
/// hold nothing ([`GateInput::holds`] `None`): a refusal is the row's. The
/// record's standing, arbitration and the order are not judged; nothing is
/// written and no sequence value is taken.
///
/// # Errors
///
/// What would refuse [`plan`]'s whole batch: gate 0.
pub(crate) fn judge_one(
    draft: &EntryIntentDraft,
    input: &PlanInput<'_>,
    gates: &GateInput<'_>,
    claimed: &BTreeMap<String, CandidateId>,
    seq: u64,
) -> Result<Result<Sized, Refusal>, PlanError> {
    let base = batch_checks(input)?;
    let entry = prepare(draft, input, gates.sources, seq)?;
    let request = gate::Request {
        entry: &entry,
        input,
        claimed,
        kind: gate::Kind::Trigger,
        standing: None,
    };
    // The account's sector seats, and the reader's batch's earlier claims beside (정민님 2026-10-20).
    let book = RefCell::new(sector_book(
        input.account,
        &[input.market],
        claimed.keys().map(String::as_str),
    ));
    match gate::decide(request, gates, |usable, card| {
        let seat = match sector_seat(&entry, usable, &book) {
            Ok(seat) => seat,
            Err(refusal) => return Ok(Err(refusal)),
        };
        // One draft alone has no sector contest: its role is not ranked (the full share).
        trigger_size(&entry, usable, input, base, card, role::Role::ALONE).map(|sized| {
            sized.map(|mut sized| {
                seat.record(&mut sized.evidence);
                sized
            })
        })
    })? {
        gate::Decided::Sized(sized) => Ok(Ok(sized)),
        gate::Decided::Stopped(Outcome::Refused(refusal, _) | Outcome::Defect(refusal, _)) => {
            Ok(Err(refusal))
        }
        gate::Decided::Stopped(
            Outcome::Skip(..) | Outcome::Registered | Outcome::Held(_) | Outcome::Request(_),
        ) => Err(internal(
            "a preview reads no standing and holds nothing, yet its draft was skipped or held",
        )),
    }
}

/// Gates 4–5 of a trigger the gate rows passed (module doc, "Sizing"): a
/// `RISK_BASED` draft by [`size`] with its playbook `card`, a `TARGET_WEIGHT`
/// one by [`size_tranche_one`].
fn trigger_size(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    card: Option<&PlaybookCard>,
    role: role::Role,
) -> Judged {
    match usable.sizing {
        Sizing::Risk { budget } => {
            let structure = entry
                .draft
                .scenario
                .coordinates()
                .stop()
                .ok_or_else(|| internal("a RISK_BASED draft passed gate 3 without a stop"))?;
            // The width cap the size path holds the stop to: the profile's, the package's
            // (a breakout's wider one), else the §6 8 % of the limit.
            let profiled = entry
                .setup
                .as_ref()
                .and_then(|setup| setup.profile)
                .filter(|_| !waives_ladder(entry, card));
            let cap_ppm = match (profiled, usable.x_model) {
                (Some((profile, _)), _) => profile.stop_width_cap_ppm(),
                (None, Some(x_model)) => draft_x_model(entry, x_model).cap_ppm,
                (None, None) => MAX_STOP_WIDTH_BP * 100,
            };
            let floor = plan_stop(
                entry,
                input.account.account.market(),
                entry.draft.scenario.coordinates().entry(),
                structure,
                cap_ppm,
            );
            let stop = floor.map_or(structure, |floor| floor.stop);
            size(entry, usable, input, base, stop, (budget, role), card)
                .map(|judged| judged.map(|sized| with_plan_stop(sized, structure, floor)))
        }
        Sizing::TargetWeight { target_weight_bps } => {
            size_tranche_one(entry, usable, input, base, target_weight_bps)
        }
    }
}

/// A new plan's hard stop (정민님 2026-10-22, [`initial_stop`]): the scenario's structure stop,
/// or `E − 1.0 × D1 ATR` when that is nearer to the entry — the ATR read back from the scenario's
/// cushion `(X − H) ÷ hard_stop_cushion_atr`, held to `cap_ppm` of `E`. `None` = no floor: no
/// invalidation line, no cushion (no `SWING_PM_V3` model), a PB-MOM draft (its cushion is an
/// M3 ATR's, not a D1 one) or a geometry the floor cannot read — the scenario's stop stands.
fn plan_stop(
    entry: &Prepared<'_>,
    market: MarketId,
    anchor: Price,
    structure: Price,
    cap_ppm: u32,
) -> Option<InitialStop> {
    if entry.playbook() == Some(Playbook::Mom) {
        return None;
    }
    let coordinates = entry.draft.scenario.coordinates();
    let x = coordinates.structure_floor()?;
    let cushion_ppm = entry.setup.as_ref().and_then(|setup| setup.cushion_ppm)?;
    initial_stop(
        market,
        anchor,
        x,
        structure,
        cushion_ppm,
        INITIAL_STOP_FLOOR_ATR_PPM,
        Some(cap_ppm),
    )
    .ok()
}

/// A sized plan with the stop [`plan_stop`] chose: the lot opens with it ([`Sized::initial_stop`],
/// when under the scenario's) and the capital link records which rule set it and how far under
/// `E` it is in ATR — the stop-out-by-distance measurement's inputs.
fn with_plan_stop(mut sized: Sized, structure: Price, floor: Option<InitialStop>) -> Sized {
    let Some(floor) = floor else {
        return sized;
    };
    if floor.stop.raw() < structure.raw() {
        sized.initial_stop = Some(floor.stop);
    }
    let scale = structure.scale();
    sized.evidence.extend([
        (
            Cow::Borrowed("initial_stop"),
            i128::from(floor.stop.raw()),
            scale,
        ),
        (
            Cow::Borrowed("structure_stop"),
            i128::from(structure.raw()),
            scale,
        ),
        (Cow::Borrowed("initial_stop_rule"), floor.rule.ordinal(), 0),
        (Cow::Borrowed("initial_stop_atr"), floor.atr, scale),
        (
            Cow::Borrowed("initial_stop_distance_atr"),
            floor.distance_atr_ppm,
            6,
        ),
    ]);
    sized
}

/// The base of every broker-truth refusal's words: `instrument` and the
/// decision instant (this and the gate's `g11*` records, `gate.rs`).
fn truth_base(instrument: &str, now: i64) -> String {
    format!("broker truth of {instrument} is not MATCHED and valid at {now}")
}

/// Why the broker truth of `instrument` does not admit new risk at `now`, as
/// a `SAFETY_DENY` condition — the wording only: the refusal itself is the
/// instrument's absence from [`CapitalView::fresh_instruments`]. With the account's truth
/// rows read: `TRUTH_MISSING` (no answer on record), `TRUTH_LAPSED` (a
/// `MATCHED` answer whose window `now` is outside), `TRUTH_DIVERGED` /
/// `TRUTH_RECOVERING` (the row's state), the row's own `observed_at` and
/// `valid_until` and the decision's `now` stated as stamped, never as a
/// computed age, so the no-trade row can be audited against
/// `execution_truth`. Without them (`None`), the plain wording. A person's
/// new risk (`runner.rs` `NEW_RISK_NOT_READY`); an entry's words are the
/// gate's, from the feature layer's explanation.
pub(crate) fn truth_condition(
    instrument: &str,
    rows: Option<&BTreeMap<String, BrokerTruthStamp>>,
    now: i64,
) -> String {
    let base = truth_base(instrument, now);
    let Some(rows) = rows else {
        return base;
    };
    let Some(truth) = rows.get(instrument) else {
        return format!("TRUTH_MISSING: {base} (no answer on record)");
    };
    let code = match truth.state.as_str() {
        "MATCHED" => "TRUTH_LAPSED",
        "DIVERGED_UNKNOWN" => "TRUTH_DIVERGED",
        "RECOVERING" => "TRUTH_RECOVERING",
        _ => "TRUTH_UNREADABLE",
    };
    format!(
        "{code}: {base} (state={} observed_at={} valid_until={} now={now})",
        truth.state, truth.observed_at_ns, truth.valid_until_ns
    )
}

/// Gate 2 (the gate table's `g8be`, `g8de`): the account takes no new risk —
/// its kill, a pause, clock health, draining, in [`PlanAccount::block`]'s
/// order.
fn account_refusal(entry: &Prepared<'_>, account: &PlanAccount) -> Option<Refusal> {
    account
        .block()
        .map(|condition| entry.refusal(Gate::Account, NoTradeReason::SafetyDeny, condition))
}

/// Gate 2's kill scope (`g9s`): the draft's strategy or instrument is in an
/// engaged kill scope.
fn scope_refusal(entry: &Prepared<'_>, account: &PlanAccount) -> Option<Refusal> {
    account
        .scope_block(
            entry.draft.pin.management_owner_strategy(),
            entry.instrument.as_str(),
        )
        .map(|condition| entry.refusal(Gate::Account, NoTradeReason::SafetyDeny, condition))
}

/// Gate 3's session (`g5e1`–`g5e3`): new risk only in the regular session,
/// and not in its last minute (KR: before the closing call; US: before the
/// close) — an order sent now would be withdrawn at the next clock
/// (`manage.rs` ENTRY_WINDOW_CLOSED, ec C2): the session's own limit,
/// feasibility under decision h, so it waits, said.
fn session_refusal(entry: &Prepared<'_>, facts: &InstrumentFacts, now: i64) -> Option<Refusal> {
    let condition = match facts.session {
        Some(SessionState::Regular) if facts.session_after_lead != Some(SessionState::Regular) => {
            format!(
                "SESSION_CLOSING: the regular session ends within {} s of {now} — no new entry rests into the close",
                ENTRY_CLOSE_LEAD_NS / 1_000_000_000
            )
        }
        Some(SessionState::Regular) => return None,
        // FIX-1021 A3: a resting limit for the coming session, placed in its pre-open window.
        Some(_) if facts.pre_open_orders => return None,
        Some(session) => format!(
            "session {}: new risk in REGULAR or its pre-open order window only (KR 08:30-15:20, US 04:00-16:00 ET)",
            session.code()
        ),
        None => format!("the calendar has no session verdict at {now}"),
    };
    Some(entry.refusal(Gate::Instrument, NoTradeReason::SafetyDeny, condition))
}

/// Gate 3's held instrument (`g12a`).
fn held_refusal(entry: &Prepared<'_>, account: &PlanAccount) -> Option<Refusal> {
    let held = account
        .snapshot
        .positions()
        .iter()
        .any(|position| position.instrument() == &entry.instrument);
    held.then(|| {
        entry.refusal(
            Gate::Instrument,
            NoTradeReason::SafetyDeny,
            format!("INSTRUMENT_HELD: {} is already held", entry.instrument),
        )
    })
}

/// Gate 3's working BUY (`g12b`): one position per instrument, whatever pair
/// or package asks (STR-31 §2-1) — a second signal is refused by name, never
/// dropped.
fn working_refusal(entry: &Prepared<'_>, account: &PlanAccount) -> Option<Refusal> {
    let instrument = entry.instrument.as_str();
    account.occupied_instruments.contains(instrument).then(|| {
        entry.refusal(
            Gate::Instrument,
            NoTradeReason::SafetyDeny,
            format!("INSTRUMENT_WORKING: {instrument} has a working BUY"),
        )
    })
}

/// Gate 3's instrument sized earlier in this batch (`g12t` — arbitration may
/// still refuse the earlier one).
fn taken_refusal(entry: &Prepared<'_>, claimed: &BTreeMap<String, CandidateId>) -> Option<Refusal> {
    let instrument = entry.instrument.as_str();
    claimed.get(instrument).map(|earlier| {
        entry.refusal(
            Gate::Instrument,
            NoTradeReason::SafetyDeny,
            format!("INSTRUMENT_TAKEN: {instrument} is sized earlier in this batch by {earlier}"),
        )
    })
}

/// Gate 3's price stop (`g12c`): required of `RISK_BASED` (`HARD_GATE`) —
/// ACCUMULATE has none (§7-2 "stop 이 없으므로").
fn stop_refusal(entry: &Prepared<'_>, usable: &Usable<'_>) -> Option<Refusal> {
    let scenario = &entry.draft.scenario;
    let stopless =
        scenario.coordinates().stop().is_none() && matches!(usable.sizing, Sizing::Risk { .. });
    stopless.then(|| {
        entry.refusal(
            Gate::Instrument,
            NoTradeReason::SafetyDeny,
            format!(
                "scenario {}@{} has no price stop (HARD_GATE)",
                scenario.scenario_id(),
                scenario.revision()
            ),
        )
    })
}

/// Gates 4 and 5: the limit, the stop's width, reward/risk and the size the
/// 1R budget, ADV and the notional cap leave (module doc, "Sizing"); a setup
/// ladder pair's are [`size_setup_ladder`]'s.
///
/// `card` is the draft's playbook card: STR-32 §0-2 (정민님 2026-10-13
/// 03:2x), its grade picks one risk step of the base — A ×1.25 · B ×1 · C
/// ×0.75 · D ×0.5 — and that is the only thing the score does to the size; a
/// card under the threshold stopped at the gate table's `g19c*` before. The
/// base is the package's flat rate, or its setup type's ([`SETUP_TYPE_RISK_TIERS_V1`],
/// FLOW-1018 §1-4) held to its sector role, which the capital link then states.
fn size(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    (budget, role): (RiskBudget, role::Role),
    card: Option<&PlaybookCard>,
) -> Judged {
    // A waived ladder (G2 H1: a B·C stock's laddered pair — B keeps it on the V2 ladder pin,
    // FIX-1025 H4(a)) is a single entry at its line: T-II.
    let setup_type = if waives_ladder(entry, card) {
        SetupType::of_pair(
            entry
                .setup
                .as_ref()
                .map_or(Timing::LimitAtLine, |setup| setup.timing),
            false,
        )
    } else {
        SetupType::of(entry.setup.as_ref())
    };
    let risk_ppm = budget.with_role(budget.entry_ppm(setup_type, card), role);
    let judged = size_tiered(entry, usable, input, base, stop, (budget, risk_ppm), card);
    with_card(judged, card).map(|result| {
        result.map(|mut sized| {
            budget.record(setup_type, role, &mut sized.evidence);
            // FLOW-1018 §1-7 '구현 10-18 — 프로필': the family, the stock grade, the profile.
            if let Some(card) = card {
                profile_record(entry, card, &mut sized.evidence);
            }
            // OVERHAUL-1103 O-17: what was known of the next earnings event.
            earnings_record(entry, card, &mut sized.evidence);
            sized
        })
    })
}

/// Which of the score's rows a card is refused by (`g19c1`, `g19c2`, `g19c3`, `g19c4`, `g19c5`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScoreRefusal {
    /// No known row: no score to grade (rule .8).
    CoverageLow,
    /// Scored under the entry threshold.
    BelowThreshold,
    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': an accumulation ladder of a stock its story grades B
    /// or C (정민님 10-18 '약한 종목 모아가기 진입 안 함').
    LadderStoryWeak,
    /// FIX-1025 C2 (`g19c4`): a card over the threshold whose grade the account's
    /// [`EntryGrades`] do not admit (a C under the A·B default).
    GradeNotAdmitted,
    /// FIX-1025 C2 (`g19c5`, lead decision D7): a playbook package's risk-sized entry whose
    /// playbook has no score table (PB-EVT until a table is pinned) — no grade, no entry.
    Ungraded,
    /// 정민님 2026-10-28 (`g19c6`): a card that enters on a stock whose grade the package does
    /// not admit (B, C or ungraded where it declares S · A) — no new entry.
    StockGradeNotAdmitted,
    /// DESK-1101 I-4 (정민님 2026-11-01, `g19c7`): a card the AI selection made `WATCH` or `REJECT`
    /// for the session, not a final candidate — no new entry ([`ai_selection_refusal`]).
    AiNotFinal,
    /// OVERHAUL-1103 O-17 (정민님 2026-11-03 SHOP, `g19c8`): an announced earnings event of a gated
    /// market reacts within the window — no new entry until it has traded ([`earnings_refusal`]).
    EarningsAhead,
    /// OVERHAUL-1103 O-17 (`g19c9`, the AI exception on): the AI made the card final without an
    /// earnings view admitting the event in the window — no new entry ([`earnings_refusal`]).
    AiEarningsDefer,
    /// OVERHAUL-1103 O-18 (정민님 2026-11-03, `g19c10`): a new D3 entry on a stock the D3 filter
    /// hits — no new entry ([`d3_filter_refusal`]).
    D3FilterHit,
}

/// FLOW-1018 §1-7 '구현 10-18 — 프로필': the draft's setup family
/// (`stock_strategy::playbook::profile::SetupFamily::of`) — its card's playbook, its pair (F4 and
/// PB-EVT's F1 alone decide a family by the pair), whether a ladder governs it (the planner's
/// [`SetupType::Accumulation`]).
fn setup_family(entry: &Prepared<'_>, playbook: Playbook) -> SetupFamily {
    let scope = entry.setup.as_ref().map_or_else(
        || entry.draft.candidate_id.structural_scope(),
        |setup| setup.scope.as_str(),
    );
    // The pairs whose identity decides a family beyond the playbook (G2 strategy audit H1).
    let pair = [ADVERSE_ABSORB_PAIR, EVENT_BREAKOUT_PAIR]
        .into_iter()
        .chain(ACCUMULATION_PAIRS)
        .find(|pair| scope.contains(pair));
    SetupFamily::of(playbook, pair)
}

/// G2 strategy audit H1 (lead 10-18): an entry whose package lays a ladder for its pair (the
/// setup ladder or the market's profile) but whose stock its card grades B or C enters once at
/// `E`, without the ladder — a day trade ([`ladder_waived`]; FIX-1025 H4(a), lead 10-25, and
/// 2026-10-29: no grade waives it on a package pinning `SWING_INVALIDATION_LADDER_V2`, every
/// earlier pin keeps its meaning); recorded on the capital link (`ladder_waived_day_entry`).
fn waives_ladder(entry: &Prepared<'_>, card: Option<&PlaybookCard>) -> bool {
    let laid = entry
        .setup
        .as_ref()
        .is_some_and(|setup| setup.ladder || setup.profile.is_some());
    let every_entry_split = entry
        .usable
        .as_ref()
        .ok()
        .and_then(|usable| usable.x_model)
        .is_some_and(|x_model| x_model.geometry.weights == TrancheWeights::EntryHalf);
    laid && card.is_some_and(|card| {
        ladder_waived(
            setup_family(entry, card.card.playbook),
            entry_grade(card).grade(),
            every_entry_split,
        )
    })
}

/// The record that decides the card's stock grade (2026-10-28): the grade fill's, when it judges a
/// session no older than the story run read (`StockGradeRecord::supersedes`); `None` = the run's.
fn deciding_record(
    card: &PlaybookCard,
) -> Option<&stock_strategy::playbook::profile::StockGradeRecord> {
    card.grade_record
        .as_ref()
        .filter(|record| record.supersedes(card.story_session))
}

/// The stock grade an entry is judged on ([`entry_grade`], the gate's own — no second computation)
/// with the record that decided it: what the runner's day records state beside the card
/// (`candidate_day.stock_grade`, `stock_grade_json`; DESK-1101 P1-1, `day_book::note_of`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryStockGrade {
    /// The grade with its basis, or why there is none.
    pub graded: Graded,
    /// `FILL` when the grade fill's record decided it ([`deciding_record`]), else `STORY_RUN` (the
    /// story run's card, or its absence: `NO_STORY_CARD`).
    pub record: &'static str,
    /// The session the deciding source judged — the record's, else the story run's; `None` = not
    /// stated, or no run read.
    pub story_session: Option<NaiveDate>,
    /// When the grade fill judged it (UTC ns), when its record decided.
    pub as_of_ns: Option<i64>,
}

/// [`entry_grade`] of `card` with the record that decided it ([`EntryStockGrade`]).
fn entry_stock_grade(card: &PlaybookCard) -> EntryStockGrade {
    let graded = entry_grade(card);
    match deciding_record(card) {
        Some(record) => EntryStockGrade {
            graded,
            record: "FILL",
            story_session: record.story_session,
            as_of_ns: Some(record.as_of_ns),
        },
        None => EntryStockGrade {
            graded,
            record: "STORY_RUN",
            story_session: card.story_session,
            as_of_ns: None,
        },
    }
}

/// FLOW-1018 §1-7 '프로필': the stock grade the card's story gives (`grade_of`); no story card is
/// ungraded (`NO_STORY_CARD`). 2026-10-28: the grade fill's record decides instead when it is no
/// older than the story run ([`deciding_record`]).
fn entry_grade(card: &PlaybookCard) -> Graded {
    if let Some(record) = deciding_record(card) {
        return record.graded.clone();
    }
    // G2 strategy audit M5: the grade's own table, whatever the candidate's context.
    match &card.card.grade_story {
        Some(story) => grade_of(story, &card.story_causes),
        None => Graded::Ungraded {
            cause: "NO_STORY_CARD".to_owned(),
        },
    }
}

/// 정민님 2026-10-28 (`g19c6`, "S,A급 종목 골라서 들어가게 하자 … B등급은 굳이"): a card that enters on a
/// stock its story grades outside the package's admitted grades ([`Prepared::stock_grades`], the
/// 10-28 round's S · A) — B, C, or no grade at all (no item of the grade table known) — is refused
/// `GATE_STOCK_GRADE_NOT_ADMITTED`, its grade, story score and basis stated (the used items of all,
/// the known weight, every missing item with its cause). A draft without a card is `g19c5`'s.
fn stock_grade_refusal(
    entry: &Prepared<'_>,
    full: &PlaybookCard,
) -> Option<(ScoreRefusal, Refusal)> {
    let admitted = entry.stock_grades.as_ref()?;
    let graded = entry_grade(full);
    if admits_stock_grade(&graded, admitted) {
        return None;
    }
    let admitted = admitted
        .iter()
        .map(|grade| grade.code())
        .collect::<Vec<_>>()
        .join("·");
    let stated = match &graded {
        Graded::Grade {
            grade,
            story_ppm,
            basis,
        } => {
            let (used, all) = basis.items();
            format!(
                "grade {} (story_ppm {story_ppm}, {used}/{all} items, weight_used_ppm {}, missing {}, story run {})",
                grade.code(),
                basis.weight_used_ppm,
                missing_words(basis),
                match deciding_record(full) {
                    Some(record) => format!(
                        "record {}",
                        record
                            .story_session
                            .map_or_else(|| "none".to_owned(), |session| session.to_string())
                    ),
                    None => full
                        .story_session
                        .map_or_else(|| "none".to_owned(), |session| session.to_string()),
                },
            )
        }
        Graded::Ungraded { cause } => format!("ungraded ({cause})"),
    };
    Some((
        ScoreRefusal::StockGradeNotAdmitted,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "GATE_STOCK_GRADE_NOT_ADMITTED: {} stock {stated} is not an admitted stock grade ({admitted}, rule {}) - no new entry",
                full.card.playbook.code(),
                stock_strategy::playbook::profile::STOCK_GRADE_RULE,
            ),
        ),
    ))
}

/// DESK-1101 I-4: the AI selection's admission of the card's new entry — the reading of the
/// decision session's file the card was read with ([`PlaybookCard::ai_reading`]), matched on the
/// card's playbook (the setup the candidate rows name, `day_book.rs` `note_of`); no file read is
/// the rule's (`AI_NO_FILE`).
fn ai_admission(card: &PlaybookCard) -> AiAdmission {
    stock_strategy::playbook::ai_selection::admission(
        card.ai_reading.as_ref(),
        card.card.playbook.code(),
    )
}

/// DESK-1101 I-4 (정민님 2026-11-01 "s,a등급 종목들 최종 ai검수 … 종목 최종후보 오르면 그날 매매를 하는
/// 방식", `g19c7`): a card that cleared every gate before this one — the score, the entry grade,
/// the stock grade — but that the AI selection made `WATCH` or `REJECT` for the session is
/// refused `GATE_AI_NOT_FINAL`, the verdict, its confidence, the review, its instant and the
/// session stated. A final candidate goes on, and so does every card the AI gave no verdict (no
/// file, not reviewed, a failed review: "AI 늦으면 원래 규칙대로"): the AI narrows, never widens,
/// and is never read instead of a gate. A draft without a card is never a candidate row the AI
/// reviews (`day_book.rs` `note_of` keeps scored cards only), so it judges none.
fn ai_selection_refusal(
    entry: &Prepared<'_>,
    full: &PlaybookCard,
) -> Option<(ScoreRefusal, Refusal)> {
    let AiAdmission::NotFinal {
        grade,
        confidence,
        review_id,
        decided_at_ns,
    } = ai_admission(full)
    else {
        return None;
    };
    Some((
        ScoreRefusal::AiNotFinal,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "{GATE_AI_NOT_FINAL}: {} AI {} (confidence {}, review {review_id}, decided_at_ns {decided_at_ns}, session {}) - no new entry",
                full.card.playbook.code(),
                grade.code(),
                confidence.code(),
                full.ai_reading
                    .as_ref()
                    .map_or("none", |reading| reading.session.as_str()),
            ),
        ),
    ))
}

/// OVERHAUL-1103 O-17: the AI's final review of the card's setup, when its verdict is final:
/// `Some(view)` = final with that earnings view (or none), `None` = no final verdict.
fn ai_final_earnings_view(full: &PlaybookCard) -> Option<Option<&EarningsView>> {
    if !matches!(ai_admission(full), AiAdmission::Final { .. }) {
        return None;
    }
    let row = full
        .ai_reading
        .as_ref()?
        .reviews
        .get(full.card.playbook.code())?;
    Some(row.earnings_view.as_ref())
}

/// OVERHAUL-1103 O-17 · O-17b (정민님 2026-11-03 21:3x, SHOP: "실적 예상치 … 예상해서 들어가거나
/// 아니라면 미루거나"; 11-04 09:0x "예상 실적이 안좋게 나올거같으면 막던가 … 국장미장 똑같이"): a new
/// entry whose next earnings event reacts within the window (`stock_strategy::playbook::earnings`,
/// the host's reading [`Prepared::earnings`]; one rule for both markets, `runner.earnings.gate`) is
/// refused `AI_EARNINGS_DEFER` when the AI's final earnings view is a bad expectation (a miss, or
/// a fall at confidence `MID` or more) and `GATE_EARNINGS_AHEAD` when there is no such view (no
/// final verdict — the SHOP path — or a review whose view the checker dropped), or, under
/// `rule_hold`, when the rule reads the event as weak; the event's day, hour, source and sessions
/// stated. Any other final view goes on. The candidate stays on the list under the grade's mark
/// and is judged again at its next trigger — after the event the gate lifts. An unknown date never
/// refuses (it is stated on the capital link, [`earnings_record`]); a periodic-report estimate
/// never gates, a KR 잠정실적 pattern day does. Only a new entry reads it: no held lot's
/// management, stop, protective exit or add.
fn earnings_refusal(
    entry: &Prepared<'_>,
    full: Option<&PlaybookCard>,
) -> Option<(ScoreRefusal, Refusal)> {
    use stock_strategy::playbook::earnings::{EarningsAhead, EarningsGate, admission};
    let reading = entry.earnings.as_ref()?;
    let final_view = full.and_then(ai_final_earnings_view);
    let gate = admission(Some(reading), final_view);
    let EarningsAhead::InWindow {
        event,
        reaction,
        window,
        stale,
        read_day,
    } = &reading.ahead
    else {
        return None;
    };
    let playbook = full.map_or("NO_CARD", |full| full.card.playbook.code());
    let args = format!(
        "{{date={},hour={},source={}}}",
        event.date,
        event.hour.code(),
        event.source.code()
    );
    let view_words = match &gate {
        EarningsGate::Refused {
            view: Some(view), ..
        }
        | EarningsGate::Deferred { view: Some(view) } => {
            format!(" | AI view {}", view.words())
        }
        _ => String::new(),
    };
    let held_by = match &gate {
        EarningsGate::Refused {
            rule: Some(rule), ..
        } => format!("the rule reads the expectation weak ({rule})"),
        _ => "no AI earnings view".to_owned(),
    };
    let stated = format!(
        "{} {playbook} earnings {} {} ({}) reacts in sessions {}..{} of a {window}-session window (source read {read_day}{}{}){view_words}",
        entry.instrument.as_str(),
        event.date,
        event.hour.code(),
        event.hour.ko(),
        reaction.first,
        reaction.last,
        if *stale { ", stale" } else { "" },
        event
            .eps_estimate
            .map_or_else(String::new, |eps| format!(", EPS est {eps}")),
    );
    match gate {
        EarningsGate::Refused { .. } => Some((
            ScoreRefusal::EarningsAhead,
            entry.refusal(
                Gate::Size,
                NoTradeReason::CapitalDeny,
                format!(
                    "{GATE_EARNINGS_AHEAD}{args}: {stated} - {held_by} - no new entry until the event has traded"
                ),
            ),
        )),
        EarningsGate::Deferred { .. } => Some((
            ScoreRefusal::AiEarningsDefer,
            entry.refusal(
                Gate::Size,
                NoTradeReason::CapitalDeny,
                format!(
                    "{AI_EARNINGS_DEFER}{args}: {stated} - the AI's final view expects a bad result (MISS, or DOWN at MID or more) - no new entry until the event has traded"
                ),
            ),
        )),
        _ => None,
    }
}

/// OVERHAUL-1103 O-17 · O-17b: the capital link's earnings words of an entered draft — an unknown
/// date (`earnings_date_missing__<CAUSE>`, never read as "no earnings"), an event in the window
/// with the gate off (`earnings_in_window_ungated`, its first session ahead) or admitted by the
/// AI's view (`earnings_ai_admitted`, and `earnings_ai_expect__<BEAT|INLINE|UNSURE>`), the next
/// known event's sessions ahead (`earnings_next_sessions`), none read (`earnings_not_read`).
fn earnings_record(
    entry: &Prepared<'_>,
    card: Option<&PlaybookCard>,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    use stock_strategy::playbook::earnings::{EarningsAhead, EarningsGate, admission};
    let Some(reading) = entry.earnings.as_ref() else {
        evidence.push(("earnings_not_read".into(), 1, 0));
        return;
    };
    let gate = admission(Some(reading), card.and_then(ai_final_earnings_view));
    match (&reading.ahead, gate) {
        (_, EarningsGate::Missing { cause }) => {
            let code: String = cause
                .split_whitespace()
                .next()
                .unwrap_or("UNKNOWN")
                .to_owned();
            evidence.push((format!("earnings_date_missing__{code}").into(), 1, 0));
        }
        (EarningsAhead::InWindow { reaction, .. }, EarningsGate::Ungated) => {
            evidence.push((
                "earnings_in_window_ungated".into(),
                i128::from(reaction.first),
                0,
            ));
        }
        (EarningsAhead::InWindow { reaction, .. }, EarningsGate::AdmittedByAi { view }) => {
            evidence.push(("earnings_ai_admitted".into(), i128::from(reaction.first), 0));
            let expect = match view.expect {
                stock_strategy::playbook::earnings::EarningsExpect::Beat => "BEAT",
                stock_strategy::playbook::earnings::EarningsExpect::Inline => "INLINE",
                stock_strategy::playbook::earnings::EarningsExpect::Miss => "MISS",
                stock_strategy::playbook::earnings::EarningsExpect::Unsure => "UNSURE",
            };
            evidence.push((format!("earnings_ai_expect__{expect}").into(), 1, 0));
        }
        (
            EarningsAhead::Clear {
                next: Some((_, Some(first))),
            },
            _,
        ) => {
            evidence.push(("earnings_next_sessions".into(), i128::from(*first), 0));
        }
        _ => {}
    }
}

/// OVERHAUL-1103 O-18 (정민님 2026-11-03 23:0x "D3 유지 · 3년 고점 대비 −54 % 초과 하락 또는 영업이익
/// 적자면 신규 진입 없음 · 데이터가 없는 종목은 거르지 않음"): the words of the D3 filter's refusal of a
/// new entry on the pair `scope` — a `D3_DOWNTREND_SUPPORT_LADDER` pair ([`D3_SCOPE_PREFIX`]) whose
/// stock the selection run `reading` judged a hit (`d3f_hit` = 1: the 756-session drawdown at or
/// under `selection::D3F_DD_BOUND` −0.543, or the latest annual operating profit not positive —
/// either part alone, SB-16 preregistration §0). `None` for another pair, no reading, an unknown
/// reading or an undecided filter (a part unknown and the other clear): unknown is never a fail.
/// The planner's refusal (`g19c10`) and the planning pass's seat filter (`runner/resting.rs`) read
/// this one function.
pub(crate) fn d3_filter_words(scope: &str, reading: Option<&SelectReading>) -> Option<String> {
    if !scope.starts_with(D3_SCOPE_PREFIX) {
        return None;
    }
    let SelectReading::Judged { session, d3f, .. } = reading? else {
        return None;
    };
    if d3f.hit != Some(true) {
        return None;
    }
    let part = |part: Option<bool>| match part {
        Some(true) => "yes",
        Some(false) => "no",
        None => "unknown",
    };
    Some(format!(
        "dd756_deep {} (bound {}), operating_loss {} (latest annual), selection run session {session}",
        part(d3f.dd756_deep),
        stock_analysis::selection::D3F_DD_BOUND,
        part(d3f.operating_loss),
    ))
}

/// OVERHAUL-1103 O-18 (`g19c10`): a card that cleared every gate before this one — the score, the
/// entry grade, the stock grade, the AI selection — on a package whose new D3 entries read the D3
/// filter in the account's market (`entry.d3_filter_markets`, [`Prepared::d3_filter`]) is refused
/// `GATE_D3_FILTER_HIT` when the filter hits ([`d3_filter_words`]), stated with the parts and the
/// run's session. It stays on the watch list ([`WATCH_D3_FILTER_HIT`]) and its scenario stays on
/// its record. A held lot never reads the filter.
fn d3_filter_refusal(entry: &Prepared<'_>, full: &PlaybookCard) -> Option<(ScoreRefusal, Refusal)> {
    if !entry.d3_filter {
        return None;
    }
    let words = d3_filter_words(
        entry.draft.candidate_id.structural_scope(),
        full.select.as_ref(),
    )?;
    Some((
        ScoreRefusal::D3FilterHit,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "{GATE_D3_FILTER_HIT}: {} {} D3 filter hit - {words} - no new entry",
                full.card.playbook.code(),
                entry.instrument,
            ),
        ),
    ))
}

/// 2026-10-28 (`g19c6` for a draft with no score card — PB-EVT, 정민님 "S,A급 종목만, 모든 새 진입"): the
/// stock's grade read from the sources ([`Prepared::cardless_grade`]) outside the package's
/// admitted grades refuses `GATE_STOCK_GRADE_NOT_ADMITTED` as a card's does; a grade not read
/// (a given preview card) judges nothing here.
fn cardless_stock_grade_refusal(entry: &Prepared<'_>) -> Option<(ScoreRefusal, Refusal)> {
    let admitted = entry.stock_grades.as_ref()?;
    let graded = entry.cardless_grade.as_ref()?;
    if admits_stock_grade(graded, admitted) {
        return None;
    }
    let admitted = admitted
        .iter()
        .map(|grade| grade.code())
        .collect::<Vec<_>>()
        .join("·");
    let stated = match graded {
        Graded::Grade {
            grade,
            story_ppm,
            basis,
        } => {
            let (used, all) = basis.items();
            format!(
                "grade {} (story_ppm {story_ppm}, {used}/{all} items, weight_used_ppm {}, missing {})",
                grade.code(),
                basis.weight_used_ppm,
                missing_words(basis),
            )
        }
        Graded::Ungraded { cause } => format!("ungraded ({cause})"),
    };
    Some((
        ScoreRefusal::StockGradeNotAdmitted,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "GATE_STOCK_GRADE_NOT_ADMITTED: {} (no score card) stock {stated} is not an admitted stock grade ({admitted}, rule {}) - no new entry",
                entry.draft.candidate_id.structural_scope(),
                stock_strategy::playbook::profile::STOCK_GRADE_RULE,
            ),
        ),
    ))
}

/// A grade basis' missing items as `id:CAUSE` joined by `,` (`none` when none).
pub(crate) fn missing_words(basis: &GradeBasis) -> String {
    if basis.missing.is_empty() {
        return "none".to_owned();
    }
    basis
        .missing
        .iter()
        .map(|(id, cause)| format!("{id}:{cause}"))
        .collect::<Vec<_>>()
        .join(",")
}

/// FLOW-1018 §1-7 '프로필' (`g19c3`): a card that enters but whose draft is an accumulation ladder
/// of a stock graded B or C — the profile table's "no entry". Ungraded is not refused.
fn ladder_story_weak(entry: &Prepared<'_>, full: &PlaybookCard) -> Option<(ScoreRefusal, Refusal)> {
    let family = setup_family(entry, full.card.playbook);
    let graded = entry_grade(full);
    if profile_of(family, graded.grade()).is_some() {
        return None;
    }
    let Graded::Grade {
        grade, story_ppm, ..
    } = graded
    else {
        return None;
    };
    Some((
        ScoreRefusal::LadderStoryWeak,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "GATE_LADDER_STORY_WEAK: {} accumulation ladder of a grade {} stock (story_ppm {story_ppm}, rule {}) - no entry for a weak story's ladder",
                full.card.playbook.code(),
                grade.code(),
                stock_strategy::playbook::pm::PM_RULE,
            ),
        ),
    ))
}

/// FLOW-1018 §1-7 '프로필': the capital link's profile of an entered card — its setup family
/// (`setup_family_<code>`), its stock grade (`stock_grade_<s|a|b|c>`, or
/// `stock_grade_unjudged__<CAUSE>`) and the profile the table gives it
/// (`trade_profile_<day|swing>`): the profile the lot takes at its first bar, from the story run
/// then (`manage/profile.rs`).
fn profile_record(
    entry: &Prepared<'_>,
    card: &PlaybookCard,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    let family = setup_family(entry, card.card.playbook);
    evidence.push((
        format!("setup_family_{}", family.code().to_ascii_lowercase()).into(),
        1,
        0,
    ));
    let graded = entry_grade(card);
    match &graded {
        Graded::Grade {
            grade,
            story_ppm,
            basis,
        } => {
            evidence.push((
                format!("stock_grade_{}", grade.code().to_ascii_lowercase()).into(),
                1,
                0,
            ));
            // G2 strategy audit M5/M6: the grade's own story score — the cuts' measurement reads it.
            evidence.push(("stock_grade_story_ppm".into(), i128::from(*story_ppm), 6));
            // 2026-10-28: what the grade read — the run's as-of, the used items, the known weight,
            // each missing one.
            let record = deciding_record(card);
            if record.is_some() {
                evidence.push(("stock_grade_from_record".into(), 1, 0));
            }
            if let Some(session) = record.map_or(card.story_session, |record| record.story_session)
            {
                evidence.push((
                    "stock_grade_story_session".into(),
                    i128::from(session.year()) * 10_000
                        + i128::from(session.month()) * 100
                        + i128::from(session.day()),
                    0,
                ));
            }
            let (used, all) = basis.items();
            evidence.push((
                "stock_grade_items_used".into(),
                i128::try_from(used).unwrap_or(i128::MAX),
                0,
            ));
            evidence.push((
                "stock_grade_items_all".into(),
                i128::try_from(all).unwrap_or(i128::MAX),
                0,
            ));
            evidence.push((
                "stock_grade_weight_used_ppm".into(),
                i128::from(basis.weight_used_ppm),
                6,
            ));
            for (id, cause) in &basis.missing {
                evidence.push((format!("stock_grade_missing_{id}__{cause}").into(), 1, 0));
            }
        }
        Graded::Ungraded { cause } => {
            evidence.push((format!("stock_grade_unjudged__{cause}").into(), 1, 0));
        }
    }
    if let Some(profile) = profile_of(family, graded.grade()) {
        evidence.push((
            format!("trade_profile_{}", profile.code().to_ascii_lowercase()).into(),
            1,
            0,
        ));
    }
    if waives_ladder(entry, Some(card)) {
        evidence.push(("ladder_waived_day_entry".into(), 1, 0));
    }
    // DESK-1101 I-4: what admitted the entry on the AI selection.
    ai_selection_record(card, evidence);
    // OVERHAUL-1103 O-18: what the D3 filter made of an admitted D3 entry — clear, undecided (a
    // part unknown), the run unknown with why, or no reading (`g19c10` refuses a hit).
    if entry.d3_filter
        && entry
            .draft
            .candidate_id
            .structural_scope()
            .starts_with(D3_SCOPE_PREFIX)
    {
        let state = match card.select.as_ref() {
            Some(SelectReading::Judged { d3f, .. }) => match d3f.hit {
                Some(false) => "d3_filter_clear",
                Some(true) => "d3_filter_hit",
                None => "d3_filter_undecided",
            },
            Some(SelectReading::Unknown(_)) => "d3_filter_unknown",
            None => "d3_filter_unread",
        };
        evidence.push((state.into(), 1, 0));
    }
}

/// DESK-1101 I-4: the capital link's AI selection admission of an entered card — a final
/// candidate's `ai_final` = 1 with its rank (`ai_final_rank`) and confidence
/// (`ai_final_conf_<high|medium|low>`), or the rule's (`AI_FALLBACK_RULE`) with why the AI gave no
/// verdict (`ai_fallback_rule__<CAUSE>`: `AI_NO_FILE`, `AI_NOT_REVIEWED` or a failed review's
/// cause). The review's id is a word, not a number: the session's file holds it by the symbol, the
/// setup and the instant. A card the AI did not make final does not enter (`g19c7`); were one
/// sized, its verdict is stated, never dropped (`ai_not_final_<watch|reject>`).
fn ai_selection_record(card: &PlaybookCard, evidence: &mut Vec<(Cow<'static, str>, i128, u8)>) {
    match ai_admission(card) {
        AiAdmission::Final {
            rank, confidence, ..
        } => {
            evidence.push(("ai_final".into(), 1, 0));
            evidence.push(("ai_final_rank".into(), i128::from(rank), 0));
            evidence.push((
                format!("ai_final_conf_{}", confidence.code().to_ascii_lowercase()).into(),
                1,
                0,
            ));
        }
        AiAdmission::NotFinal { grade, .. } => evidence.push((
            format!("ai_not_final_{}", grade.code().to_ascii_lowercase()).into(),
            1,
            0,
        )),
        AiAdmission::Fallback { cause } => evidence.push((
            format!("{}__{cause}", AI_FALLBACK_RULE.to_ascii_lowercase()).into(),
            1,
            0,
        )),
    }
}

/// FLOW-1018 §1-1 (T1.1, lead 10-18): an entry of an instrument the junk filter holds for now
/// (`JUNK_ENTRY_BLOCKED`) — the candidate's discovery passed the filter, a later run found a rule
/// holding: no entry, whatever the grade. A filter not judged holds nothing.
fn junk_refusal(entry: &Prepared<'_>, input: &PlanInput<'_>) -> Option<Refusal> {
    let hold = input.market.junk.get(entry.instrument.as_str())?;
    Some(entry.refusal(
        Gate::Instrument,
        NoTradeReason::SafetyDeny,
        format!(
            "JUNK_ENTRY_BLOCKED: {} fails the first filter now - {} ({}); no entry whatever the \
             grade",
            entry.instrument, hold.rule, hold.detail
        ),
    ))
}

/// 2026-10-28 (lead decision, `g12k`): an entry of an instrument a loss-cutting exit closed a lot of
/// this session or the last ([`PlanMarket::cooldown`]) — no new entry of any strategy; `None`
/// outside a cooldown.
fn cooldown_refusal(entry: &Prepared<'_>, input: &PlanInput<'_>) -> Option<Refusal> {
    let gate = input.market.cooldown.get(entry.instrument.as_str())?;
    let until = gate.until_day.map_or_else(
        || "the next session (the calendar did not name it)".to_owned(),
        |day| day.to_string(),
    );
    Some(entry.refusal(
        Gate::Instrument,
        NoTradeReason::SafetyDeny,
        format!(
            "{REENTRY_COOLDOWN}: {} {} closed lot {} on {} - no new entry of any strategy through {until}",
            entry.instrument, gate.cause, gate.lot_id, gate.exit_day
        ),
    ))
}

/// FLOW-1018 §1-7 '프로필' (`g12r`): an entry of an instrument in a rebuy watch
/// ([`PlanMarket::rebuy`]) whose `E` is not under the exit's price, or that is no support setup's
/// (G2 strategy audit M2: a T4 limit at a support line) — the watch's rebuy is a support entry
/// under it; `None` outside a watch, and when the entry's card grades the stock
/// under A (the watch ended by its grade). `E` on another scale than the exit is held too, said so.
fn rebuy_refusal(entry: &Prepared<'_>, input: &PlanInput<'_>) -> Option<Refusal> {
    let watch = input.market.rebuy.get(entry.instrument.as_str())?;
    if let Some(card) = entry.card.as_ref()
        && entry_grade(card)
            .grade()
            .is_some_and(|grade| !grade.strong())
    {
        return None;
    }
    let e = entry.draft.scenario.coordinates().entry();
    let exit = watch.exit_price;
    let detail = if e.scale() != exit.scale() {
        format!(
            "GATE_REBUY_ABOVE_EXIT: {} rebuy watch of {} (exit {} on {}, until {}): the entry E {} is on another price scale - held",
            entry.instrument,
            watch.lot_id,
            exit.raw(),
            watch.exit_day,
            watch.until_day,
            e.raw()
        )
    } else if e.raw() >= exit.raw() {
        format!(
            "GATE_REBUY_ABOVE_EXIT: {} rebuy watch of {} (exit {} on {}, until {}): the entry E {} is not under the exit - only a support entry under it rebuys",
            entry.instrument,
            watch.lot_id,
            exit.raw(),
            watch.exit_day,
            watch.until_day,
            e.raw()
        )
    } else if entry
        .setup
        .as_ref()
        .is_none_or(|setup| setup.timing != Timing::LimitAtLine)
    {
        // G2 strategy audit M2 (lead 10-18): the rebuy is a support setup's entry — a limit at a
        // support line (every T4 pair: a breakout's retest, a support zone, a moving average's
        // pullback, the Fibonacci, the FVG, a trendline) under the exit — never just any entry
        // whose E happens to be under it.
        format!(
            "GATE_REBUY_ABOVE_EXIT: {} rebuy watch of {} (exit {} on {}, until {}): the entry E {} is under the exit but no support setup's (a limit at a support line, T4) - only a support entry rebuys",
            entry.instrument,
            watch.lot_id,
            exit.raw(),
            watch.exit_day,
            watch.until_day,
            e.raw()
        )
    } else {
        return None;
    };
    Some(entry.refusal(Gate::Instrument, NoTradeReason::SafetyDeny, detail))
}

/// STR-32 §0-3 5 (정민님 2026-10-13 05:3x): a card scored under the entry
/// threshold 0.35 does not enter. The row says so with the score — the
/// "진입했다면" measurement reads it as a policy refusal — and is the only
/// filter the score is (coverage under 0.5 is recorded only, rule .8). A policy row
/// has no link, so the card's own evidence — what the capital link of an
/// entered card states (`card_record`: `score_f_<id>`, `score_missing_<id>__<CAUSE>`,
/// the regime, the coverage) — follows the condition as `evidence name=value`
/// pairs, a scaled value written `raw e-scale` (lead 46 pre-install review 9:
/// the refused rows measured per indicator like the entered ones).
///
/// FIX-1025 C2 (정민님 2026-10-25 "매매 등급도 A,B등급만", lead decision D7): one admission for
/// every entry kind — a trigger's card at the gate (`g19c4`), a starter's own card in its sizing
/// ([`size_starter`]), a waiting candidate's preview card in the standing rank
/// ([`hold_request`]). A card over the threshold whose grade `grades` do not admit is refused
/// `GATE_GRADE_NOT_ADMITTED`; a playbook package's risk-sized draft with no card — its playbook
/// has no score table (PB-EVT) — `GATE_GRADE_UNGRADED`. A draft of a package that grades nothing
/// (no playbook factory) or that is not risk-sized is not judged here, as before.
fn below_threshold(
    entry: &Prepared<'_>,
    card: Option<&PlaybookCard>,
    grades: &EntryGrades,
) -> Option<(ScoreRefusal, Refusal)> {
    let Some(full) = card else {
        // 2026-10-28: a draft without a card on a package that gates stock grades (PB-EVT).
        if let Some(refused) = cardless_stock_grade_refusal(entry) {
            return Some(refused);
        }
        if let Some(refused) = ungraded(entry) {
            return Some(refused);
        }
        // OVERHAUL-1103 O-17: a draft without a card is a new entry as well (g19c8).
        return earnings_refusal(entry, None);
    };
    let card = &full.card;
    if card.enters() {
        if !grades.admits(card.grade) {
            let evidence = card_evidence(full);
            return Some((
                ScoreRefusal::GradeNotAdmitted,
                entry.refusal(
                    Gate::Size,
                    NoTradeReason::CapitalDeny,
                    format!(
                        "GATE_GRADE_NOT_ADMITTED: {} grade {} (score_ppm {}, coverage_ppm {}, rule {}) is not an admitted entry grade ({}) | evidence {evidence}",
                        card.playbook.code(),
                        card.grade.code(),
                        card.score_ppm.map_or_else(|| "none".to_owned(), |score| score.to_string()),
                        card.coverage_ppm,
                        card.rule,
                        grades.spelled(),
                    ),
                ),
            ));
        }
        // 정민님 2026-10-28: a new entry only on a stock graded S or A (g19c6).
        if let Some(refused) = stock_grade_refusal(entry, full) {
            return Some(refused);
        }
        // DESK-1101 I-4 (정민님 2026-11-01): a new entry only on the AI selection's final
        // candidates where it gave a verdict (g19c7) — after every gate before it, never instead.
        if let Some(refused) = ai_selection_refusal(entry, full) {
            return Some(refused);
        }
        // OVERHAUL-1103 O-17: no new entry ahead of an announced earnings event in the window
        // (g19c8, g19c9) — after the AI's verdict, never instead.
        if let Some(refused) = earnings_refusal(entry, Some(full)) {
            return Some(refused);
        }
        // OVERHAUL-1103 O-18 (정민님 2026-11-03): a new D3 entry only on a stock the D3 filter
        // clears or cannot judge (g19c10) — after every gate before it, so a refusal here is an
        // entry that would have been taken.
        if let Some(refused) = d3_filter_refusal(entry, full) {
            return Some(refused);
        }
        // FLOW-1018 §1-7 '프로필': a card that enters still holds a weak story's ladder (g19c3).
        return ladder_story_weak(entry, full);
    }
    let evidence = card_evidence(full);
    // Rule .8 (lead 46 C2 review 4): a card with no known row has no score to grade — it
    // does not enter, by its coverage (`SCORE_COVERAGE_LOW:<coverage_ppm>`), never a
    // forced B; its rows say why each is unknown.
    if !card.scored() {
        return Some((
            ScoreRefusal::CoverageLow,
            entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "SCORE_COVERAGE_LOW:{}: score_coverage_low {} no known row (rule {}) | evidence {evidence}",
                card.coverage_ppm,
                card.playbook.code(),
                card.rule,
            ),
        )));
    }
    Some((
        ScoreRefusal::BelowThreshold,
        entry.refusal(
        Gate::Size,
        NoTradeReason::CapitalDeny,
        format!(
            "SCORE_BELOW_THRESHOLD: score_below_threshold {} score_ppm {} under {} (grade D, coverage_ppm {}, rule {}) | evidence {evidence}",
            card.playbook.code(),
            card.score_ppm.map_or_else(|| "none".to_owned(), |score| score.to_string()),
            stock_strategy::playbook::score::ENTRY_THRESHOLD_PPM,
            card.coverage_ppm,
            card.rule,
        ),
    )))
}

/// The card's own evidence (`card_record`) as `name=value` pairs, a scaled value `raw e-scale`
/// ([`below_threshold`]'s refusal text).
fn card_evidence(full: &PlaybookCard) -> String {
    let mut evidence = Vec::new();
    card_record(full, &mut evidence);
    evidence
        .iter()
        .map(|(name, raw, scale)| {
            if *scale == 0 {
                format!("{name}={raw}")
            } else {
                format!("{name}={raw}e-{scale}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// FIX-1025 C2 (`g19c5`, lead decision D7): a draft of a package that grades its entries
/// ([`Prepared::graded`]), risk-sized, with no card — its playbook has no score table (PB-EVT,
/// until a pinned table version gives it one) — is refused `GATE_GRADE_UNGRADED`: no grade is
/// read, so none is admitted. `None` for every other draft.
fn ungraded(entry: &Prepared<'_>) -> Option<(ScoreRefusal, Refusal)> {
    let risk = matches!(&entry.usable, Ok(usable) if matches!(usable.sizing, Sizing::Risk { .. }));
    if !(entry.graded && risk && entry.card.is_none()) {
        return None;
    }
    Some((
        ScoreRefusal::Ungraded,
        entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "GATE_GRADE_UNGRADED: {} has no score table under its package's score tables - no grade, no entry",
                entry.draft.candidate_id.structural_scope(),
            ),
        ),
    ))
}

/// [`size`] once the entry's risk is known (`risk_ppm`: the card's tier and, on the type table,
/// the sector role taken).
fn size_tiered(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    (budget, risk_ppm): (RiskBudget, u32),
    card: Option<&PlaybookCard>,
) -> Judged {
    // G2 strategy audit H1: a B·C stock's laddered pair enters once, without its ladder (B keeps
    // it on the V2 ladder pin — FIX-1025 H4(a)).
    let waived = waives_ladder(entry, card);
    if let Some((profile, cushion_ppm)) = entry
        .setup
        .as_ref()
        .and_then(|setup| setup.profile)
        .filter(|_| !waived)
    {
        // A flat rate's profile carries its own L (`ladder_profile_loss_pct`, `SWING_PM_V5`); the
        // type table's is T-III's — every leg filled, at `H` (FLOW-1018 §1-4). A `SWING_PM_V6`
        // shape states no L of its own: on a flat rate it has none (the compiler refuses the
        // pairing — never a default filled in here).
        let loss_ppm = match (budget, profile.loss_ppm()) {
            (RiskBudget::Flat(_), Some(loss_ppm)) => tiered(card, loss_ppm),
            (RiskBudget::Flat(_), None) => {
                return Ok(Err(entry.refusal(
                    Gate::Size,
                    NoTradeReason::SafetyDeny,
                    "UNSUPPORTED_RISK_BUDGET: a SWING_PM_V6 profile's planned loss is the setup \
                     type table's (SETUP_TYPE_RISK_TIERS_V1); a flat rate states none"
                        .to_owned(),
                )));
            }
            (RiskBudget::SetupTypeTiers, _) => risk_ppm,
        };
        return size_profile_ladder(
            entry,
            usable,
            input,
            base,
            stop,
            &profile,
            cushion_ppm,
            loss_ppm,
        );
    }
    if !waived && entry.setup.as_ref().is_some_and(|setup| setup.ladder) {
        return size_setup_ladder(entry, usable, input, base, stop, risk_ppm);
    }
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Size, reason, condition)))
    };
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let coordinates = entry.draft.scenario.coordinates();
    // A setup pair's limit is its rule's (module doc, "Setup entries"); a rule's that
    // declares its archetype (PB-MOM); every other draft's, its Family's chase archetype.
    let rule = entry.limit_rule(facts.family);
    let anchor = chase_anchor(entry, stop);
    let limit = match chase_limit(
        anchor,
        rule.cap_bp(),
        input.account.account.market(),
        facts.upper_limit(),
    ) {
        Ok(limit) => limit,
        Err(reason) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the {} chase limit of entry {} cannot be placed: {reason}",
                    rule.code(),
                    coordinates.entry().raw()
                ),
            );
        }
    };
    if limit.raw() <= stop.raw() {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "limit {} ({} cap on entry {}) is not above stop {}",
                limit.raw(),
                rule.code(),
                coordinates.entry().raw(),
                stop.raw()
            ),
        );
    }
    let limit_raw = i128::from(limit.raw());
    let risk = limit_raw - i128::from(stop.raw());
    // §4-1: the width is the anchor's distance to H — over the package's cap it is recorded, the
    // entry sized on the risk budget alone (정민님 2026-11-03).
    let over_cap = usable
        .x_model
        .and_then(|x_model| x_width_over(coordinates.entry(), stop, draft_x_model(entry, x_model)));
    if usable.x_model.is_none() && risk * BP > i128::from(MAX_STOP_WIDTH_BP) * limit_raw {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "STOP_TOO_WIDE: stop {} is {risk} below limit {}, wider than \
                 {MAX_STOP_WIDTH_BP} bp of it (STRATEGY.md §6)",
                stop.raw(),
                limit.raw()
            ),
        );
    }
    // 2026-10-29: every entry of a package pinning the V2 ladder is staged ([`size_entry_half`]) —
    // but PB-MOM's: its scenario's cushion is an M3 ATR's, not a D1 one ([`plan_stop`]), so the
    // legs' D1 spacing cannot be read from it; its one entry is the marketable limit at its trigger.
    if let Some(x_model) = usable.x_model
        && x_model.geometry.weights == TrancheWeights::EntryHalf
        && entry.playbook() != Some(Playbook::Mom)
        && let Some(x) = coordinates.structure_floor()
    {
        return size_entry_half(
            entry,
            usable,
            input,
            (base, stop, risk_ppm),
            x_model,
            (limit, x),
        )
        .map(|judged| {
            judged.map(|mut sized| {
                sized.evidence.extend(over_cap.into_iter().flatten());
                sized
            })
        });
    }
    // The §5-3 chain: the reward/risk axis times the axes the instant knows
    // (grade has no producer: 1.0), clamped — recorded, never applied
    // (정민님 2026-10-13 03:0x, module doc "Sizing").
    let mut context = context_axes(facts)?;
    context.evidence.extend(over_cap.into_iter().flatten());
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let reward = i128::from(target.raw()) - limit_raw;
            // The §5-1 floor of 1.5 is a record, not a refusal (정민님
            // 2026-10-13 03:0x); an X-model package never had one (§4-1).
            if usable.x_model.is_none() && 2 * reward < 3 * risk {
                context.evidence.push((RR_BELOW_FLOOR.into(), 1, 0));
            }
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    let final_mult = recorded_mult(&context, rr_ppm);
    let base = i128::from(base);
    let risk_ppm_wide = i128::from(risk_ppm);
    let mut qty = risk_budget(base, risk_ppm_wide) / risk;
    if qty < 1 {
        return refuse(
            NoTradeReason::CapitalDeny,
            format!(
                "1R {} bp of {base} / risk {risk} per share is below one share",
                bp_text(risk_ppm)
            ),
        );
    }

    spread_record(facts.quote, &mut context.evidence);
    upper_limit_record(
        input.account.account.market(),
        facts.price_band,
        limit,
        &mut context.evidence,
    );
    band_mismatch_record(facts.price_band, facts.broker_band, &mut context.evidence);
    let adv_cap_qty = match facts.adv_turnover {
        None => None,
        Some(adv) => {
            let cap = i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP;
            let cap_qty = cap / limit_raw;
            qty = qty.min(cap_qty);
            if qty < 1 {
                return refuse_liquidity(
                    NoTradeReason::LiquidityDeny,
                    format!(
                        "{ADV_PARTICIPATION_BP} bp of ADV {} is {cap}, below one share at {}",
                        adv.raw(),
                        limit.raw()
                    ),
                );
            }
            Some(i64::try_from(cap_qty).map_err(internal)?)
        }
    };
    let policy = input.policy;
    let cap = base * i128::from(policy.limits.per_instrument_ppm()) / PPM;
    qty = qty.min(cap / limit_raw);
    if qty < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {} ppm of {base} is {cap}, below one share at {}",
                policy.limits.per_instrument_ppm(),
                limit.raw()
            ),
        );
    }

    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let notional = qty * limit_raw;
    let fee_budget = money(fee_budget(notional, qty, &policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    Ok(Ok(Sized {
        qty: i64::try_from(qty).map_err(internal)?,
        limit,
        sector,
        budget_1r: i64::try_from(risk_budget(base, risk_ppm_wide)).map_err(internal)?,
        final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
        axes: context.numbers,
        evidence: context.evidence,
        requested: money(notional + i128::from(fee_budget.raw()))?,
        exposure: money(notional)?,
        loss: money(qty * risk)?,
        fee_budget,
        adv_cap_qty,
        // The gate stamps the replay's exemptions its row took (`gate::decide`).
        designation_unobserved: false,
        initial_stop: None,
        ladder: None,
        rank_above: None,
    }))
}

/// 2026-10-29 (정민님 10-25 "분할 개념", 10-29 "3차진입까지 내가 구현하라 했잖아"; the lead's 05:2x
/// order): [`size`] for every other draft of a package pinning `SWING_INVALIDATION_LADDER_V2`
/// ([`TrancheWeights::EntryHalf`]) — its entry is staged, never one whole buy. The request is the
/// first tranche at the draft's own limit `L0` (its rule's chase cap over `E`, a T4's `E`); the
/// legs are [`plan_invalidation_ladder`]'s V2 plan under it — the scenario's frozen supports
/// (`ladder_legs`) at least 0.75 D1 ATR under the tranche above and never under `X`, else the ATR
/// fallback (`L0` less 1 and 2 ATR) — on the scenario's own ATR, read back from its cushion
/// (`(X − H) ÷ hard_stop_cushion_atr`); weights 2:1:1 (a leg not laid folds into the first),
/// `Σ qᵢ (pᵢ − H) ≤ 1R` within the notional cap and ADV 1 %. The legs ride on the lot
/// ([`LadderOrigin::Setup`]: the entry is the candidate's own) and rest, re-armed each session,
/// while the scenario lives. Before it such an entry — a setup package's T2 breakout once its
/// starter ended (10-28, [`takes_starter`]), a retest, a spring, a trend entry — planned no leg:
/// 25 of the 38 lots opened 10-26..28.
fn size_entry_half(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    (base, stop, risk_ppm): (i64, Price, u32),
    x_model: XModel,
    (limit, x): (Price, Price),
) -> Judged {
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let market = input.account.account.market();
    let coordinates = entry.draft.scenario.coordinates();
    let limit_raw = i128::from(limit.raw());
    let base = i128::from(base);
    let cap = base * i128::from(input.policy.limits.per_instrument_ppm()) / PPM;
    if cap / limit_raw < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {cap} is below one share at {}",
                limit.raw()
            ),
        );
    }
    let adv_cap = facts
        .adv_turnover
        .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP);
    if let Some(order_cap) = adv_cap
        && order_cap / limit_raw < 1
    {
        return refuse_liquidity(
            NoTradeReason::LiquidityDeny,
            format!(
                "{ADV_PARTICIPATION_BP} bp of ADV is {order_cap}, below one share at {}",
                limit.raw()
            ),
        );
    }
    let atr = scenario_atr(coordinates.stop().unwrap_or(stop), x, x_model);
    let frozen = coordinates.ladder_legs();
    let mut supports: Vec<i128> = frozen
        .iter()
        .filter(|level| level.scale() == limit.scale())
        .map(|level| i128::from(level.raw()))
        .collect();
    // 2026-10-29 (the lead's 06:5x order, 정민님 "3차진입까지"): the real support bands under X a
    // leg may rest on between X and H (`plan_entry_half`) — the decision's `STRUCTURE.CONFLUENCE`
    // bands, their upper edges; the scenario freezes none there (its X sits under its frozen legs).
    if let Ok(zones) = &facts.zones {
        supports.extend(
            zones
                .iter()
                .filter(|zone| zone.1.scale() == limit.scale() && zone.1.raw() < x.raw())
                .map(|zone| i128::from(zone.1.raw())),
        );
    }
    let context = context_axes(facts)?;
    // Decision h: the budget is the 1R alone; the chain is recorded.
    let budget = risk_budget(base, i128::from(risk_ppm));
    let ladder = match plan_invalidation_ladder(&InvalidationLadderInput {
        market,
        starter_limit: limit,
        main_limit: None,
        invalidation: x,
        hard_stop: stop,
        budget_1r: budget,
        notional_cap: cap,
        order_cap: adv_cap,
        supports_below: &supports,
        atr,
        geometry: x_model.geometry,
    }) {
        Ok(ladder) => ladder,
        Err(refusal) => {
            let reason = match refusal {
                LadderRefusal::NoShares => NoTradeReason::CapitalDeny,
                _ => NoTradeReason::SafetyDeny,
            };
            return Ok(Err(entry.refusal(
                Gate::Size,
                reason,
                format!(
                    "{}: no staged plan for 1R {budget} from {} over X {} and H {}",
                    refusal.code(),
                    limit.raw(),
                    x.raw(),
                    stop.raw()
                ),
            )));
        }
    };
    // Reward/risk on the planned average: recorded in `final_mult` only.
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let average = ladder.planned_notional / i128::from(ladder.planned_qty);
            let reward = i128::from(target.raw()) - average;
            let risk = average - i128::from(stop.raw());
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    let final_mult = recorded_mult(&context, rr_ppm);
    let mut context = context;
    spread_record(facts.quote, &mut context.evidence);
    upper_limit_record(market, facts.price_band, limit, &mut context.evidence);
    band_mismatch_record(facts.price_band, facts.broker_band, &mut context.evidence);
    if !frozen.is_empty() {
        leg_holds(
            &facts.zones,
            ladder.legs.iter().map(|leg| leg.price),
            &mut context.evidence,
        );
    }
    let qty = i128::from(ladder.starter_qty);
    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let mut rungs = Vec::with_capacity(ladder.legs.len());
    let mut conditional_claim: i128 = 0;
    for (position, leg) in ladder.legs.iter().enumerate() {
        conditional_claim += i128::from(leg.qty) * i128::from(leg.price.raw());
        rungs.push(PlannedRung {
            id: format!("leg{}", position + 2),
            kind: RungKind::Ladder,
            price: leg.price,
            qty: Qty::new(leg.qty, 0).map_err(internal)?,
        });
    }
    let notional = qty * limit_raw;
    let fee_budget = money(fee_budget(notional, qty, &input.policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    let mut numbers = vec![
        ("x_line", i128::from(x.raw()), x.scale()),
        ("planned_qty", i128::from(ladder.planned_qty), 0),
        ("planned_notional", ladder.planned_notional, scale),
        ("planned_risk", ladder.planned_risk, scale),
        ("conditional_claim", conditional_claim, scale),
        (
            "planned_rungs_ladder",
            i128::try_from(ladder.legs.len()).map_err(internal)?,
            0,
        ),
    ];
    ladder_source(frozen, &mut numbers)?;
    if let Some(under) = ladder.legs.iter().find(|leg| leg.price.raw() < x.raw()) {
        numbers.push((
            "ladder_leg_under_x",
            i128::from(under.price.raw()),
            under.price.scale(),
        ));
        // Which band it rests on (the lead's 07:1x order): the `STRUCTURE.CONFLUENCE` band whose
        // upper edge it is, its evidence and when the band was knowable.
        if let Ok(zones) = &facts.zones
            && let Some((lo, hi, evidence, timeframes, ..)) = zones.iter().find(|zone| {
                zone.0.scale() == under.price.scale()
                    && zone.0.raw() <= under.price.raw()
                    && under.price.raw() <= zone.1.raw()
            })
        {
            context.evidence.push((
                "ladder_leg_under_x_source_structure_confluence".into(),
                1,
                0,
            ));
            numbers.push((
                "ladder_leg_under_x_band_lo",
                i128::from(lo.raw()),
                lo.scale(),
            ));
            numbers.push((
                "ladder_leg_under_x_band_hi",
                i128::from(hi.raw()),
                hi.scale(),
            ));
            numbers.push(("ladder_leg_under_x_band_evidence", i128::from(*evidence), 0));
            numbers.push(("ladder_leg_under_x_band_tfs", i128::from(*timeframes), 0));
            if let Some(as_of) = facts.zones_as_of_ns {
                numbers.push(("ladder_leg_under_x_as_of_ns", i128::from(as_of), 0));
            }
        }
    }
    Ok(Ok(Sized {
        qty: i64::try_from(qty).map_err(internal)?,
        limit,
        sector,
        budget_1r: i64::try_from(budget).map_err(internal)?,
        final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
        axes: context.numbers,
        evidence: context.evidence,
        requested: money(notional + i128::from(fee_budget.raw()))?,
        exposure: money(notional)?,
        loss: money(qty * (limit_raw - i128::from(stop.raw())))?,
        fee_budget,
        adv_cap_qty: adv_cap
            .map(|order_cap| i64::try_from(order_cap / limit_raw).map_err(internal))
            .transpose()?,
        // The gate stamps the replay's exemptions its row took (`gate::decide`).
        designation_unobserved: false,
        initial_stop: None,
        ladder: Some(Box::new(LadderSized {
            plan: StarterPlan {
                budget_1r: money(budget)?,
                rungs,
                origin: LadderOrigin::Setup,
            },
            tranches: u8::try_from(1 + ladder.legs.len()).map_err(internal)?,
            numbers,
        })),
        rank_above: None,
    }))
}

/// The scenario's D1 ATR (raw): the factory put `H = X − ⌈cushion × ATR⌉` on the scenario's own
/// stop `structure_stop` — not the plan's (the initial-stop floor may have put that lower,
/// [`plan_stop`]) — so `(X − H) ÷ hard_stop_cushion_atr`; `None` without a cushion, off the grid
/// or at or under zero.
fn scenario_atr(structure_stop: Price, x: Price, x_model: XModel) -> Option<i128> {
    (structure_stop.scale() == x.scale() && x_model.cushion_ppm > 0)
        .then(|| {
            (i128::from(x.raw()) - i128::from(structure_stop.raw())) * PPM
                / i128::from(x_model.cushion_ppm)
        })
        .filter(|atr| *atr > 0)
}

/// [`size`] for a setup ladder pair — C4 · D2 · D3, each on T4
/// (`plan/impl/STR-31-setups.md` §4 "Ladders"; module doc, "Setup entries"):
/// [`plan_setup_ladder`] over the scenario's frozen `E`, `X` and `H` —
/// tranches at `E`, `⌊(E + X)/2⌋` and `⌊X + (E − X)/4⌋` on the tick grid, each
/// strictly above `X`, equal shares, `Σ qᵢ (pᵢ − H) ≤ 1R` within the notional
/// cap and ADV 1 %. The request is the first tranche, a `DAY` limit at `E`;
/// the legs ride on the lot ([`LadderSized`]). The width is `E − H` under the
/// package's §4-1 cap; reward/risk has no floor — with a target it scales the
/// budget by the planned average (`(target − avg) / (avg − H)` under 3 →
/// ×0.5) as the §4-1 starter's does, without one it is 1.0. The lot's 1R is
/// that budget, against which the reducer sizes each leg as it arms.
fn size_setup_ladder(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    risk_ppm: u32,
) -> Judged {
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Size, reason, condition)))
    };
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let market = input.account.account.market();
    let coordinates = entry.draft.scenario.coordinates();
    let line = coordinates.entry();
    let Some(x) = coordinates.structure_floor() else {
        return refuse(
            NoTradeReason::SafetyDeny,
            "NO_INVALIDATION_LINE: a setup ladder is planned between its scenario's E and X \
             (plan/impl/STR-31-setups.md §4)"
                .to_owned(),
        );
    };
    // Over the cap: recorded, sized on the risk budget alone (정민님 2026-11-03).
    let over_cap = usable
        .x_model
        .and_then(|x_model| x_width_over(line, stop, x_model));
    let line_raw = i128::from(line.raw());
    let base = i128::from(base);
    let cap = base * i128::from(input.policy.limits.per_instrument_ppm()) / PPM;
    if cap / line_raw < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {cap} is below one share at {}",
                line.raw()
            ),
        );
    }
    let adv_cap = facts
        .adv_turnover
        .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP);
    if let Some(order_cap) = adv_cap
        && order_cap / line_raw < 1
    {
        return refuse_liquidity(
            NoTradeReason::LiquidityDeny,
            format!(
                "{ADV_PARTICIPATION_BP} bp of ADV is {order_cap}, below one share at {}",
                line.raw()
            ),
        );
    }
    let context = context_axes(facts)?;
    // Decision h: the budget is the 1R alone; the chain is recorded.
    let budget = risk_budget(base, i128::from(risk_ppm));
    // STR-32 PB-PULL: the legs the scenario froze on evidence bands, else
    // the setup geometry (`ladder_levels_fallback`).
    let frozen = coordinates.ladder_legs();
    // 2026-10-29: on the V2 ladder pin the legs are placed as V2's are (the next support 0.75 D1
    // ATR under the tranche above, else the ATR level, never under H + 0.25 ATR) — on the
    // scenario's own ATR, read back from its cushion.
    let v2_atr = usable
        .x_model
        .filter(|x_model| x_model.geometry.weights == TrancheWeights::EntryHalf)
        .and_then(|x_model| scenario_atr(coordinates.stop().unwrap_or(stop), x, x_model));
    let ladder_at = |budget: i128| {
        plan_setup_ladder_on(
            &SetupLadderInput {
                market,
                entry: line,
                invalidation: x,
                hard_stop: stop,
                budget_1r: budget,
                notional_cap: cap,
                order_cap: adv_cap,
                v2_atr,
            },
            frozen,
        )
    };
    let refused_ladder = |refusal: LadderRefusal, budget: i128| {
        let reason = match refusal {
            LadderRefusal::NoShares => NoTradeReason::CapitalDeny,
            _ => NoTradeReason::SafetyDeny,
        };
        Ok(Err(entry.refusal(
            Gate::Size,
            reason,
            format!(
                "{}: no setup ladder for 1R {budget} from E {} over X {} and H {}",
                refusal.code(),
                line.raw(),
                x.raw(),
                stop.raw()
            ),
        )))
    };
    let ladder = match ladder_at(budget) {
        Ok(ladder) => ladder,
        Err(refusal) => return refused_ladder(refusal, budget),
    };
    // Reward/risk on the planned average: recorded in `final_mult` only.
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let average = ladder.planned_notional / i128::from(ladder.planned_qty);
            let reward = i128::from(target.raw()) - average;
            let risk = average - i128::from(stop.raw());
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    let final_mult = recorded_mult(&context, rr_ppm);
    let mut context = context;
    context.evidence.extend(over_cap.into_iter().flatten());
    spread_record(facts.quote, &mut context.evidence);
    let Some((head, legs)) = ladder.tranches.split_first() else {
        return Err(internal("a setup ladder without a tranche"));
    };
    if !frozen.is_empty() {
        leg_holds(
            &facts.zones,
            legs.iter().map(|leg| leg.price),
            &mut context.evidence,
        );
    }
    let qty = i128::from(head.qty);
    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let mut rungs = Vec::with_capacity(legs.len());
    let mut conditional_claim: i128 = 0;
    for (position, leg) in legs.iter().enumerate() {
        conditional_claim += i128::from(leg.qty) * i128::from(leg.price.raw());
        rungs.push(PlannedRung {
            id: format!("leg{}", position + 2),
            kind: RungKind::Ladder,
            price: leg.price,
            qty: Qty::new(leg.qty, 0).map_err(internal)?,
        });
    }
    let notional = qty * line_raw;
    let fee_budget = money(fee_budget(notional, qty, &input.policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    let mut numbers = vec![
        ("x_line", i128::from(x.raw()), x.scale()),
        ("planned_qty", i128::from(ladder.planned_qty), 0),
        ("planned_notional", ladder.planned_notional, scale),
        ("planned_risk", ladder.planned_risk, scale),
        ("conditional_claim", conditional_claim, scale),
        (
            "planned_rungs_ladder",
            i128::try_from(legs.len()).map_err(internal)?,
            0,
        ),
    ];
    ladder_source(frozen, &mut numbers)?;
    // 2026-10-29: a V2 pin's leg may rest between X and H (`v2_ladder_prices`).
    if let Some(under) = legs.iter().find(|leg| leg.price.raw() < x.raw()) {
        numbers.push((
            "ladder_leg_under_x",
            i128::from(under.price.raw()),
            under.price.scale(),
        ));
    }
    Ok(Ok(Sized {
        qty: i64::try_from(qty).map_err(internal)?,
        limit: head.price,
        sector,
        budget_1r: i64::try_from(budget).map_err(internal)?,
        final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
        axes: context.numbers,
        evidence: context.evidence,
        requested: money(notional + i128::from(fee_budget.raw()))?,
        exposure: money(notional)?,
        loss: money(qty * (line_raw - i128::from(stop.raw())))?,
        fee_budget,
        adv_cap_qty: adv_cap
            .map(|order_cap| i64::try_from(order_cap / line_raw).map_err(internal))
            .transpose()?,
        // The gate stamps the replay's exemptions its row took (`gate::decide`).
        designation_unobserved: false,
        initial_stop: None,
        ladder: Some(Box::new(LadderSized {
            plan: StarterPlan {
                budget_1r: money(budget)?,
                rungs,
                origin: LadderOrigin::Setup,
            },
            tranches: u8::try_from(ladder.tranches.len()).map_err(internal)?,
            numbers,
        })),
        rank_above: None,
    }))
}

/// [`size`] for a ladder-profile pair (module doc, "Setup entries";
/// `plan/impl/STR-31-setups.md` v1.15 §4 'C3 profile' rules 1–4):
/// [`plan_profile_ladder`] over the scenario's frozen `E`, `X` and `H`, its
/// ATR read back from the cushion (`(X − H) ÷ cushion`), the planned loss
/// `L` = `base × loss_pct`, the profile's notional cap and ADV 1 %. Gate 4 is
/// the profile's stop-width cap. No §5-3 axis, reward/risk or macro dial
/// scales `L` — the axes are still read and stamped as evidence. The request
/// is the first tranche, a `DAY` limit at `E`; the legs ride on the lot
/// ([`LadderOrigin::Profile`]), whose budget is the plan's planned loss.
#[allow(clippy::too_many_arguments)]
fn size_profile_ladder(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    profile: &LadderProfile,
    cushion_ppm: u32,
    loss_ppm: u32,
) -> Judged {
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Size, reason, condition)))
    };
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let market = input.account.account.market();
    let coordinates = entry.draft.scenario.coordinates();
    let line = coordinates.entry();
    let Some(x) = coordinates.structure_floor() else {
        return refuse(
            NoTradeReason::SafetyDeny,
            "NO_INVALIDATION_LINE: a profile ladder is planned between its scenario's E and X \
             (plan/impl/STR-31-setups.md v1.15 §4)"
                .to_owned(),
        );
    };
    let pair_cap = XModel {
        cap_ppm: profile.stop_width_cap_ppm(),
        playbook_factory: false,
        geometry: LadderGeometry::V1,
        cushion_ppm,
    };
    // Over the profile's cap: recorded, sized on the planned loss alone (정민님 2026-11-03).
    let over_cap = x_width_over(line, stop, pair_cap);
    let line_raw = i128::from(line.raw());
    let base = i128::from(base);
    let cap = base * i128::from(profile.notional_cap_ppm()) / PPM;
    if cap / line_raw < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the profile's notional cap {cap} is below one share at {}",
                line.raw()
            ),
        );
    }
    let adv_cap = facts
        .adv_turnover
        .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP);
    if let Some(order_cap) = adv_cap
        && order_cap / line_raw < 1
    {
        return refuse_liquidity(
            NoTradeReason::LiquidityDeny,
            format!(
                "{ADV_PARTICIPATION_BP} bp of ADV is {order_cap}, below one share at {}",
                line.raw()
            ),
        );
    }
    // The scenario's ATR: the factory put `H = X − ⌈cushion × ATR⌉` — the scenario's own stop,
    // not the plan's (the initial-stop floor may have put that lower, [`plan_stop`]).
    let structure_stop = coordinates.stop().unwrap_or(stop);
    let cushion = i128::from(x.raw()) - i128::from(structure_stop.raw());
    if cushion <= 0 || cushion_ppm == 0 {
        return Err(internal("a profile scenario without a positive cushion"));
    }
    let atr = cushion * PPM / i128::from(cushion_ppm);
    let context = context_axes(facts)?;
    // The profile's planned loss L, stepped by the playbook grade (§0-2:
    // B = 4 % NAV, A 5 %, C 3 %, D 2 %).
    let loss = base * i128::from(loss_ppm) / PPM;
    let frozen = coordinates.ladder_legs();
    let weights = profile_weights(profile.amount_weights());
    let plan = match plan_profile_ladder_on(
        &ProfileLadderInput {
            market,
            entry: line,
            invalidation: x,
            hard_stop: stop,
            atr,
            weights: &weights,
            min_leg_gap_atr_ppm: profile.min_leg_gap_atr_ppm(),
            loss_budget: loss,
            notional_cap: cap,
            order_cap: adv_cap,
            cash: None,
        },
        frozen,
    ) {
        Ok(plan) => plan,
        Err(refusal) => {
            let reason = match refusal {
                LadderRefusal::NoShares => NoTradeReason::CapitalDeny,
                _ => NoTradeReason::SafetyDeny,
            };
            return Ok(Err(entry.refusal(
                Gate::Size,
                reason,
                format!(
                    "{}: no profile ladder for L {loss} from E {} over X {} and H {}",
                    refusal.code(),
                    line.raw(),
                    x.raw(),
                    stop.raw()
                ),
            )));
        }
    };
    let mut context = context;
    context.evidence.extend(over_cap.into_iter().flatten());
    spread_record(facts.quote, &mut context.evidence);
    let ladder = &plan.ladder;
    let Some((head, legs)) = ladder.tranches.split_first() else {
        return Err(internal("a profile ladder without a tranche"));
    };
    if !frozen.is_empty() {
        leg_holds(
            &facts.zones,
            legs.iter().map(|leg| leg.price),
            &mut context.evidence,
        );
    }
    let qty = i128::from(head.qty);
    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let mut rungs = Vec::with_capacity(legs.len());
    let mut conditional_claim: i128 = 0;
    for (position, leg) in legs.iter().enumerate() {
        conditional_claim += i128::from(leg.qty) * i128::from(leg.price.raw());
        rungs.push(PlannedRung {
            id: format!("leg{}", position + 2),
            kind: RungKind::Ladder,
            price: leg.price,
            qty: Qty::new(leg.qty, 0).map_err(internal)?,
        });
    }
    let notional = qty * line_raw;
    let fee_budget = money(fee_budget(notional, qty, &input.policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    let mut numbers = vec![
        ("x_line", i128::from(x.raw()), x.scale()),
        ("planned_qty", i128::from(ladder.planned_qty), 0),
        ("planned_notional", ladder.planned_notional, scale),
        ("planned_risk", ladder.planned_risk, scale),
        ("conditional_claim", conditional_claim, scale),
        (
            "planned_rungs_ladder",
            i128::try_from(legs.len()).map_err(internal)?,
            0,
        ),
        ("ladder_profile_loss", loss, scale),
        ("ladder_profile_unit", plan.unit, scale),
    ];
    for (label, weight) in [
        "ladder_weight_leg1",
        "ladder_weight_leg2",
        "ladder_weight_leg3",
    ]
    .into_iter()
    .zip(&weights)
    {
        numbers.push((label, i128::from(*weight), 0));
    }
    if plan.notional_capped {
        numbers.push(("ladder_notional_capped", 1, 0));
    }
    if plan.order_capped {
        numbers.push(("ladder_order_capped", 1, 0));
    }
    ladder_source(frozen, &mut numbers)?;
    Ok(Ok(Sized {
        qty: i64::try_from(qty).map_err(internal)?,
        limit: head.price,
        sector,
        budget_1r: i64::try_from(ladder.planned_risk).map_err(internal)?,
        final_mult_ppm: i64::try_from(PPM).map_err(internal)?,
        axes: context.numbers,
        evidence: context.evidence,
        requested: money(notional + i128::from(fee_budget.raw()))?,
        exposure: money(notional)?,
        loss: money(qty * (line_raw - i128::from(stop.raw())))?,
        fee_budget,
        adv_cap_qty: adv_cap
            .map(|order_cap| i64::try_from(order_cap / line_raw).map_err(internal))
            .transpose()?,
        // The gate stamps the replay's exemptions its row took (`gate::decide`).
        designation_unobserved: false,
        initial_stop: None,
        ladder: Some(Box::new(LadderSized {
            plan: StarterPlan {
                budget_1r: money(ladder.planned_risk)?,
                rungs,
                origin: LadderOrigin::Profile {
                    leg_ttl_sessions: profile.leg_ttl_sessions(),
                },
            },
            tranches: u8::try_from(ladder.tranches.len()).map_err(internal)?,
            numbers,
        })),
        rank_above: None,
    }))
}

/// The profile ladder's money per leg, top to bottom (lead 2026-10-22, 정민님 '이기면 조금, 지면
/// 크게'): 2:1:1 — leg 1 carries the most, so a price that runs without pulling back has the
/// larger part bought (정민님 2026-10-25 "1차 비중은 2:1:1", FIX-1025 O5). It replaces the
/// packages' declared 1:2:2 in the planner (the packages keep their text and version: S04/S12
/// own open lots; their next versions declare `[2, 1, 1]`, FIX-1025 C6(d)); a package declaring
/// fewer legs keeps its count.
pub const PROFILE_LADDER_WEIGHTS: [u32; 3] = [2, 1, 1];

/// [`PROFILE_LADDER_WEIGHTS`] cut to the legs `declared` states.
fn profile_weights(declared: &[u32]) -> Vec<u32> {
    PROFILE_LADDER_WEIGHTS
        .iter()
        .copied()
        .take(declared.len().clamp(1, PROFILE_LADDER_WEIGHTS.len()))
        .collect()
}

/// The ⑥.5 pyramid add's spread hold (`manage.rs` `pyramid_gate`): a quote
/// wider than [`MAX_SPREAD_BP`] of its mid holds the add. Entries no longer
/// read it — they stamp [`spread_record`] (정민님 2026-10-13 03:0x); whether
/// an add keeps the hold is the management owner's (WP6).
pub(super) fn spread_refusal(quote: Option<PreflightQuote>) -> Option<String> {
    let quote = quote?;
    let bid = i128::from(quote.bid().raw());
    let ask = i128::from(quote.ask().raw());
    (2 * BP * (ask - bid) > i128::from(MAX_SPREAD_BP) * (ask + bid))
        .then(|| format!("spread {bid}/{ask} is wider than {MAX_SPREAD_BP} bp of the mid"))
}

/// The playbook of PB-BRK's sell depth over its pivot (a record row): another playbook's card
/// states `NOT_PB_BRK` for it.
const PIVOT_SELL_DEPTH: &str = "book_pivot_sell_depth";

/// The draft's playbook score card (STR-32 §0-2): the feature layer's (`score_*`, one card a
/// subject — the playbook its support's, else its pair's, PB-MOM for an intraday momentum
/// package, a PB-BRK pair a D1 close confirmed on PB-BRK-PB's table; lead 6e F-8) over the
/// layer's score supply (`stock_features::score_supply`, FEAT-SCORE-READINGS design §11 ②) —
/// read from the instrument's `sources` and the subject's anchors (`E` the entry, `H` the stop,
/// the candidate's detection), the card's evidence from the same supply; `None` for a draft
/// without a playbook, or one §0-2 has no table for (PB-RET, PB-EVT — the base risk).
///
/// # Errors
///
/// [`PlanError::Internal`] when the feature layer refuses the supply (a column it does not know).
fn card_of(
    draft: &EntryIntentDraft,
    ir: &NormalizedStrategyIr,
    input: &PlanInput<'_>,
    sources: &Sources,
    now: i64,
) -> Result<Option<PlaybookCard>, PlanError> {
    let candidate = &draft.candidate_id;
    // The candidate's detection: its record's creation (`after_breakout_now`); none without the
    // record, which keeps a PB-BRK pair on its own table.
    let detected_ns = input
        .candidates
        .get(candidate)
        .map(|record| record.created().occurred_at_ns());
    card_on(
        (candidate, draft.scenario.coordinates(), detected_ns),
        ir,
        input.account.account.market(),
        sources,
        now,
    )
}

/// A waiting candidate's preview card as the planner sizes with it (the standing rank's hold,
/// [`hold_request`]): [`preview_card`]'s card with its supply's evidence, kept by the runner
/// beside the display's scores so a hold is sized without reading the card again.
#[derive(Clone)]
pub(crate) struct HoldCard(Option<PlaybookCard>);

impl HoldCard {
    /// The score card (`None` = the playbook has no table).
    pub(crate) fn score(&self) -> Option<&ScoreCard> {
        self.0.as_ref().map(|card| &card.card)
    }

    /// The stock's own grade the card's story gives, with its basis (`g19c6`, the planning pass's
    /// seat filter): [`entry_grade`]'s; no card is ungraded (`NO_STORY_CARD`).
    pub(crate) fn stock_grade(&self) -> Graded {
        match &self.0 {
            Some(card) => entry_grade(card),
            None => Graded::Ungraded {
                cause: "NO_STORY_CARD".to_owned(),
            },
        }
    }

    /// DESK-1101 I-4: the AI selection's admission of the card's new entry ([`ai_admission`], the
    /// one `g19c7` judges by) — the planning pass's seat filter; `None` = no card (no candidate
    /// row the AI reviews).
    pub(crate) fn ai_admission(&self) -> Option<AiAdmission> {
        self.0.as_ref().map(ai_admission)
    }

    /// OVERHAUL-1103 O-17: the AI's final review's earnings view of the card
    /// ([`ai_final_earnings_view`], the one `g19c8`/`g19c9` judge by) — the planning pass's seat
    /// filter; `None` = no card or no final verdict.
    pub(crate) fn ai_final_earnings_view(&self) -> Option<Option<EarningsView>> {
        self.0
            .as_ref()
            .and_then(ai_final_earnings_view)
            .map(|view| view.cloned())
    }

    /// OVERHAUL-1103 O-18: the D3 filter's refusal words of a new entry on the pair `scope` by the
    /// card's selection reading ([`d3_filter_words`], the one `g19c10` judges by) — the planning
    /// pass's seat filter; `None` = no refusal (another pair, no card, no reading, not a hit).
    pub(crate) fn d3_filter_hit(&self, scope: &str) -> Option<String> {
        self.0
            .as_ref()
            .and_then(|card| d3_filter_words(scope, card.select.as_ref()))
    }

    /// The score card with the stock grade an entry on it is judged on and the record that
    /// decided it ([`EntryStockGrade`]) — the day records' row (DESK-1101 P1-1); `None` = no card.
    pub(crate) fn day_card(&self) -> Option<(&ScoreCard, EntryStockGrade)> {
        self.0
            .as_ref()
            .map(|card| (&card.card, entry_stock_grade(card)))
    }

    /// What the supply said of the card's rows beyond the card ([`CardCauses`], the `card_day`
    /// file's); `None` = no card.
    pub(crate) fn causes(&self) -> Option<CardCauses> {
        self.0.as_ref().map(CardCauses::of)
    }
}

/// FLOW-1018 §1-3 (T1.3b): a watched candidate's card before any trigger (`C_preview`) — the
/// card a draft of it would get ([`card_on`]: its scenario's `E` and `H`, its detection), read
/// from `sources` as the caller hands them: the runner's preview hands no intraday lane, so those
/// rows are unknown and leave both sums (the score's own rule — no second scorer) — kept whole
/// ([`HoldCard`]: the display's scores and the standing rank's hold read the one card). No card
/// for a record with no scenario or a playbook with no table.
///
/// # Errors
///
/// [`PlanError::Internal`] when the feature layer refuses the supply.
pub(in crate::composition) fn preview_card(
    record: &stock_strategy::lifecycle::CandidateRecord,
    ir: &NormalizedStrategyIr,
    market: MarketId,
    sources: &Sources,
    now: i64,
) -> Result<HoldCard, PlanError> {
    let Some(scenario) = record.scenario() else {
        return Ok(HoldCard(None));
    };
    let detected_ns = Some(record.created().occurred_at_ns());
    Ok(HoldCard(card_on(
        (record.id(), scenario.coordinates(), detected_ns),
        ir,
        market,
        sources,
        now,
    )?))
}

/// What a waiting candidate would request were its entry to trigger now — the standing rank's
/// hold (module doc, "Capital priority"; 정민님 2026-10-21): `draft` (the scan's `draft_for` over
/// its latest waiting decision, keyed below `seq`) through gate 0 and the planner's own gate-4/5
/// sizing ([`trigger_size`], the full sector role: one draft has no contest), its card the
/// preview's (`card`, no intraday rows). Gates 2–3 — the account's, the session's, the quote's,
/// the broker truth's — are not judged: they stop a trigger now, not the candidate's claim on
/// cash. The money is the first tranche's request (FIX-1025 C5, D6, 정민님 O3 10-25: the legs hold
/// nothing until they come within one ATR, reversing 2026-10-22's whole plan); the chase limit is
/// placed from `E` as a trigger's is — no quote is read. Pure:
/// nothing written, no sequence value taken.
///
/// `Ok(Err(cause))` = it holds nothing: `RANK_FACTS_UNUSABLE` (gate 3's package or facts rows),
/// `RANK_NOT_RISK_BASED` (ACCUMULATE is refused unmanaged), `RANK_NO_STOP`, `RANK_CARD_REFUSED`
/// (its card is under the entry threshold or unscored — it would not enter), `RANK_SIZE_REFUSED`
/// (gates 4–5 refuse it).
///
/// # Errors
///
/// What would refuse [`plan`]'s whole batch: gate 0.
pub(crate) fn hold_request(
    draft: &EntryIntentDraft,
    card: &HoldCard,
    input: &PlanInput<'_>,
    seq: u64,
) -> Result<Result<Money, &'static str>, PlanError> {
    hold_request_with(draft, Card::Given(Box::new(card.0.clone())), input, seq)
}

/// [`hold_request`] with the card a trigger would read now from `gates`' sources — the one
/// sizing path, for a reader that holds no preview card (the planner's tests).
///
/// # Errors
///
/// What would refuse [`plan`]'s whole batch: gate 0.
pub fn hold_request_on(
    draft: &EntryIntentDraft,
    input: &PlanInput<'_>,
    gates: &GateInput<'_>,
    seq: u64,
) -> Result<Result<Money, &'static str>, PlanError> {
    hold_request_with(draft, Card::Read(gates.sources), input, seq)
}

fn hold_request_with(
    draft: &EntryIntentDraft,
    card: Card<'_>,
    input: &PlanInput<'_>,
    seq: u64,
) -> Result<Result<Money, &'static str>, PlanError> {
    let base = batch_checks(input)?;
    let entry = prepare_with(draft, input, card, seq)?;
    let Ok(usable) = entry.usable.as_ref() else {
        return Ok(Err("RANK_FACTS_UNUSABLE"));
    };
    if !matches!(usable.sizing, Sizing::Risk { .. }) {
        return Ok(Err("RANK_NOT_RISK_BASED"));
    }
    if entry.draft.scenario.coordinates().stop().is_none() {
        return Ok(Err("RANK_NO_STOP"));
    }
    // FIX-1025 C3: a card the entry grades do not admit (a C) holds nothing, as one under the
    // threshold — it would not enter.
    if below_threshold(&entry, entry.card.as_ref(), &input.policy.entry_grades).is_some() {
        return Ok(Err("RANK_CARD_REFUSED"));
    }
    Ok(
        match trigger_size(
            &entry,
            usable,
            input,
            base,
            entry.card.as_ref(),
            role::Role::ALONE,
        )? {
            // FIX-1025 C5 (D6): a waiting candidate holds its first tranche alone — its legs hold
            // nothing until they come within reach (C4), as an open lot's.
            Ok(sized) => Ok(sized.requested),
            Err(_) => Err("RANK_SIZE_REFUSED"),
        },
    )
}

/// The card of `candidate` on `coordinates`, detected at `detected_ns` ([`card_of`],
/// [`preview_card`]).
fn card_on(
    (candidate, coordinates, detected_ns): (
        &CandidateId,
        &stock_domain::scenario::ScenarioCoordinates,
        Option<i64>,
    ),
    ir: &NormalizedStrategyIr,
    market: MarketId,
    sources: &Sources,
    now: i64,
) -> Result<Option<PlaybookCard>, PlanError> {
    let sources = sources.subset(market, candidate.instrument_id());
    let mut subject = Subject {
        market,
        instrument: candidate.instrument_id().to_owned(),
        session: None,
        anchors: SubjectAnchors {
            entry_e: Some(coordinates.entry()),
            // `H`: the room to the next resistance in R, the half-width the zone at `E` is
            // looked for in (`E` without one).
            h: coordinates.stop(),
            detected_ns,
            ..SubjectAnchors::default()
        },
        params: BTreeMap::new(),
        setup: Some(super::scan::entry::setup_context(
            ir,
            candidate.structural_scope(),
            Some(coordinates),
        )),
        score: None,
    };
    let supply = stock_features::score_supply(&sources, &subject, now);
    subject.score = Some(supply.inputs.clone());
    let grade_record = sources
        .grade_record(market, candidate.instrument_id())
        .cloned();
    let ai_reading = sources
        .ai_reading(market, candidate.instrument_id())
        .cloned();
    let select = sources
        .select_reading(market, candidate.instrument_id())
        .cloned();
    let supplied = FeatureLayer::new(sources)
        .supply(&["score_known"], &[subject], AsOf::at(now))
        .map_err(internal)?;
    let Some(card) = supplied
        .explanation(0)
        .and_then(|explanation| explanation.score.clone())
    else {
        return Ok(None);
    };
    let mut full = PlaybookCard::of(card, supply);
    full.grade_record = grade_record;
    full.ai_reading = ai_reading;
    full.select = select;
    Ok(Some(full))
}

/// One `STRUCTURE.CONFLUENCE` band: `(lo, hi, evidence_n, timeframes, hold, inside)` — the hold
/// score (rule `.7`, `stock_features::score_geometry::ZoneHold`) or why it has none; `inside` = the
/// band holding the price (`in_*`), whose hold the runner computes
/// (`stock_features::score_geometry::ZoneBand`).
pub type Zone = (Price, Price, u32, u32, Result<f64, &'static str>, bool);

/// `leg<n>_hold` (lead 46 2026-10-13 C): the hold score of the band each frozen ladder leg sits in,
/// at scale 3 — recorded for the Shadow tally only; the legs stay the strongest bands
/// (`pick_legs`: one side's pressure is shared, so the hold orders them as the strength does).
/// None: `leg<n>_hold_missing__<cause>` = 1.
fn leg_holds(
    zones: &Result<Vec<Zone>, &'static str>,
    legs: impl Iterator<Item = Price>,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    for (position, price) in legs.enumerate() {
        let n = position + 2;
        let hold = match zones {
            Err(cause) => Err(*cause),
            Ok(bands) => bands
                .iter()
                .find(|(lo, hi, ..)| lo.raw() <= price.raw() && price.raw() <= hi.raw())
                .map_or(Err("NO_BAND_AT_LEG"), |(.., hold, _)| *hold),
        };
        let scaled = hold.and_then(|hold| {
            let raw = (hold * 1_000.0).round();
            if raw.is_finite() && raw.abs() < 9.0e15 {
                #[allow(clippy::cast_possible_truncation)]
                Ok(raw as i128)
            } else {
                Err("HOLD_NON_FINITE")
            }
        });
        match scaled {
            Ok(raw) => evidence.push((format!("leg{n}_hold").into(), raw, 3)),
            Err(cause) => evidence.push((format!("leg{n}_hold_missing__{cause}").into(), 1, 0)),
        }
    }
}

/// A draft's score card and why each unknown row is unknown.
#[derive(Clone)]
struct PlaybookCard {
    card: ScoreCard,
    /// `(indicator id, (cause code, its number))` of every reading the runner
    /// stated as missing.
    causes: Vec<(&'static str, (&'static str, i64))>,
    /// The regime bucket the table was chosen by, or why there is none.
    regime: Result<&'static str, (&'static str, i64)>,
    /// The closed-session span `no_news_window` read (`stock_features::ScoreSupply::news_window`).
    news_window: Option<(NaiveDate, NaiveDate)>,
    /// The benchmark of `rs_3m_vs_market_pp` (`stock_features::ScoreSupply::rs_benchmark`).
    rs_benchmark: Option<String>,
    /// Which band `zone_hold_at_e` read: `in_band` (the band holding the price, its hold the
    /// runner's) or `side_band` (af's `sup<k>_hold`/`res<k>_hold`); `None` = not read.
    hold_basis: Option<&'static str>,
    /// The sector index context's link rows (`stock_features::ScoreSupply::sector_stamps`).
    sector_stamps: Vec<(String, i128, u8)>,
    /// Every record row (`score::RECORD_ROWS`, SB-64), in its order: the runner's reading, or
    /// why there is none (`NO_PRODUCER` when nobody stated it).
    records: Vec<(&'static str, u8, StatedRecord)>,
    /// `(item, cause)` of every story item the supply did not know (FLOW-1018 §1-3).
    story_causes: Vec<(&'static str, String)>,
    /// The session the story run read judged (its as-of; 2026-10-28: the session before the last
    /// completed one while today's run is not readable); `None` = no run read.
    story_session: Option<NaiveDate>,
    /// The grade fill's record of the name (2026-10-28), when the host read one: it decides the
    /// stock grade over a story run of an older or the same session ([`entry_grade`]).
    grade_record: Option<stock_strategy::playbook::profile::StockGradeRecord>,
    /// DESK-1101 I-4: what the AI selection file of the decision's session says of the name, when
    /// the host read one ([`ai_admission`]); `None` = no file read, the rule decides.
    ai_reading: Option<AiReading>,
    /// OVERHAUL-1103 O-18: the selection run's reading of the name (its D3 filter, SB-16), when the
    /// host read one ([`d3_filter_refusal`]); `None` = not read, the filter refuses nothing.
    select: Option<SelectReading>,
}

/// A record row's reading: the value, or `(cause, number)`.
type StatedRecord = Result<f64, (&'static str, i64)>;

impl PlaybookCard {
    /// The feature layer's `card` with the evidence of its supply (each missing reading's cause
    /// and number), the playbook-specific parts as the card's playbook keeps them: which band
    /// `zone_hold_at_e` read for a table that reads it, PB-BRK's sell depth for PB-BRK
    /// (`NOT_PB_BRK` for another — the supply does not know the card's playbook).
    fn of(card: ScoreCard, supply: stock_features::ScoreSupply) -> PlaybookCard {
        // The card's own table set (FIX-1025 C6): its base table reads the band or not.
        let reads_hold = stock_strategy::playbook::score::ScoreTables::of_rule(card.rule)
            .table(card.playbook, None)
            .is_some_and(|rows| {
                rows.iter()
                    .any(|row| row.id == stock_strategy::playbook::score::ZONE_HOLD_AT_E)
            });
        let causes = supply
            .causes()
            .map(|(id, why)| (id, (why.code, why.value)))
            .collect();
        let records = supply
            .records
            .into_iter()
            .map(|(id, scale, reading)| {
                if id == PIVOT_SELL_DEPTH && card.playbook != Playbook::Brk {
                    (id, scale, Err(("NOT_PB_BRK", 1)))
                } else {
                    (id, scale, reading.map_err(|why| (why.code, why.value)))
                }
            })
            .collect();
        PlaybookCard {
            card,
            causes,
            regime: supply.regime,
            news_window: supply.news_window,
            rs_benchmark: supply.rs_benchmark,
            hold_basis: supply.hold_basis.filter(|_| reads_hold),
            sector_stamps: supply.sector_stamps,
            records,
            story_session: supply.inputs.story.session,
            story_causes: supply.inputs.story.causes,
            grade_record: None,
            ai_reading: None,
            select: None,
        }
    }
}

/// What the supply said of a card's rows that the card itself does not keep: why each unknown
/// row and story item is unknown, and the regime table that scored it — the `card_day` file's
/// (`card_tape.rs`), stated as the capital link states them ([`row_cause`], [`story_cause`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CardCauses {
    /// `(indicator id, (cause code, its number))` of every playbook reading the supply stated
    /// missing.
    pub rows: Vec<(&'static str, (&'static str, i64))>,
    /// `(item, cause)` of every story item the supply did not know.
    pub story: Vec<(&'static str, String)>,
    /// The regime bucket the table was chosen by, or why there is none.
    pub regime: Result<&'static str, (&'static str, i64)>,
}

impl CardCauses {
    fn of(card: &PlaybookCard) -> CardCauses {
        CardCauses {
            rows: card.causes.clone(),
            story: card.story_causes.clone(),
            regime: card.regime,
        }
    }

    /// Why playbook row `reading`, which has no `f`, is not known ([`row_cause`]).
    pub fn row(&self, reading: &IndicatorReading) -> Option<(&'static str, i64)> {
        row_cause(reading, &self.rows)
    }

    /// Why story item `item`, which has no `f`, is not known ([`story_cause`]).
    pub fn story_item(&self, item: &IndicatorReading) -> &str {
        story_cause(item, &self.story)
    }
}

/// Why a playbook row with no `f` is not known, with its number — the producer's cause from
/// `causes` for an unknown reading, `NO_PRODUCER` for a row nobody states, `NON_FINITE` or
/// `DUPLICATE` for a reading the kernel set aside, a stated state's code, never a bare unknown
/// (`CAUSE_NOT_PASSED` for an unknown row whose cause did not come, `KNOWN_WITHOUT_F` for a
/// known one); `None` for a row the story counts (rule `.9`: out of `P`, not missing).
fn row_cause(
    reading: &IndicatorReading,
    causes: &[(&'static str, (&'static str, i64))],
) -> Option<(&'static str, i64)> {
    Some(match reading.status {
        IndicatorStatus::CountedInStory(_) => return None,
        IndicatorStatus::NotSupplied => ("NO_PRODUCER", 1),
        IndicatorStatus::NonFinite => ("NON_FINITE", 1),
        IndicatorStatus::Duplicate => ("DUPLICATE", 1),
        IndicatorStatus::Stated(code) => (code, 1),
        // Every reading the card got as unknown came with its cause; one that did not
        // (or a known one without an f) says so by name, never a bare UNKNOWN (lead 46,
        // 정민님 "모르는 값 금지·원인 명시").
        IndicatorStatus::Unknown => causes
            .iter()
            .find(|(id, _)| *id == reading.id)
            .map_or(("CAUSE_NOT_PASSED", 1), |(_, cause)| *cause),
        IndicatorStatus::Known => ("KNOWN_WITHOUT_F", 1),
    })
}

/// Why a story item with no `f` is not known: `NON_FINITE` or `DUPLICATE` for a reading the
/// kernel set aside, else the supply's cause from `causes`, `NO_PRODUCER` when it gave none.
fn story_cause<'a>(item: &IndicatorReading, causes: &'a [(&'static str, String)]) -> &'a str {
    match item.status {
        IndicatorStatus::NonFinite => "NON_FINITE",
        IndicatorStatus::Duplicate => "DUPLICATE",
        _ => causes
            .iter()
            .find(|(id, _)| *id == item.id)
            .map_or("NO_PRODUCER", |(_, cause)| cause.as_str()),
    }
}

/// `base` stepped by the card's grade ([`ScoreCard::apply_tier`]); the base
/// without a card. Rounds down, as the kernel.
fn tiered(card: Option<&PlaybookCard>, base: u32) -> u32 {
    card.map_or(base, |card| {
        u32::try_from(card.card.apply_tier(base)).unwrap_or(u32::MAX)
    })
}

/// A sized request with its playbook card on the `CAPITAL_DECISION` link:
/// `score_grade_<a|b|c|d>` = 1, `risk_tier_ppm`, `score_ppm` (absent without a
/// known row), `score_coverage_ppm`, `score_coverage_low` = 1 under half
/// coverage, each known indicator's `score_f_<id>` (its normalized reading,
/// ppm), and for every row not known `score_missing_<id>__<CAUSE>` = the
/// cause's number — the producer's cause code and number (the minutes
/// missing, the bars held, …; `1` when it has none), `NO_PRODUCER` for a row
/// nobody states, `NON_FINITE` or `DUPLICATE` for a reading the kernel set
/// aside (each `1`).
fn with_card(judged: Judged, card: Option<&PlaybookCard>) -> Judged {
    let Some(card) = card else {
        return judged;
    };
    judged.map(|result| {
        result.map(|mut sized| {
            card_record(card, &mut sized.evidence);
            sized
        })
    })
}

fn card_record(card: &PlaybookCard, evidence: &mut Vec<(Cow<'static, str>, i128, u8)>) {
    let PlaybookCard {
        card,
        causes,
        regime,
        news_window,
        rs_benchmark,
        hold_basis,
        sector_stamps,
        records,
        story_causes,
        story_session: _,
        grade_record: _,
        ai_reading: _,
        select: _,
    } = card;
    // Lead 46 (owner decision 12): what the sector rows read and the sector's regime, recorded.
    for (label, value, scale) in sector_stamps {
        evidence.push((label.clone().into(), *value, *scale));
    }
    // SB-64 record rows (weight 0): the value at the row's scale, or why there is none.
    for (id, scale, reading) in records {
        let scaled = (*reading).and_then(|value| {
            let raw = (value * 10f64.powi(i32::from(*scale))).round();
            if raw.is_finite() && raw.abs() < 9.0e15 {
                #[allow(clippy::cast_possible_truncation)]
                Ok(raw as i128)
            } else {
                Err(("NON_FINITE", 1))
            }
        });
        match scaled {
            Ok(raw) => evidence.push((format!("score_rec_{id}").into(), raw, *scale)),
            Err((cause, number)) => evidence.push((
                format!("score_rec_missing_{id}__{cause}").into(),
                i128::from(number),
                0,
            )),
        }
    }
    // Lead 46 (rule .7): where the hold at E came from, so Shadow tallies in-band and side
    // bands apart — a category of `zone_hold_at_e_basis` (`surface_http/runtime/evidence.rs`).
    if let Some(basis) = hold_basis {
        evidence.push((format!("zone_hold_at_e_basis_{basis}").into(), 1, 0));
    }
    // Lead 46 (SB-56): the index the market RS was read against, so a KOSDAQ name's RS
    // against KR's one benchmark can be tallied apart.
    if let Some(benchmark) = rs_benchmark
        && card
            .per_indicator
            .iter()
            .any(|row| row.id == stock_strategy::playbook::score::RS_3M_VS_MARKET_PP)
    {
        // One-hot, the id lower-cased (`regime_<state>`'s form): the desk reads it as a
        // category of `rs_benchmark` (`surface_http/runtime/evidence.rs`).
        evidence.push((
            format!("rs_benchmark_{}", benchmark.to_ascii_lowercase()).into(),
            1,
            0,
        ));
    }
    // Weight priors §4-3, lead 46 decision (b): the span `no_news_window` covered —
    // `through` is the previous closed session, so today's part is not in it.
    if let Some((from, through)) = news_window
        && card
            .per_indicator
            .iter()
            .any(|row| row.id == stock_strategy::playbook::score::NO_NEWS_WINDOW)
    {
        let yyyymmdd = |date: &NaiveDate| {
            i128::from(date.year()) * 10_000 + i128::from(date.month() * 100 + date.day())
        };
        evidence.push(("no_news_window_from".into(), yyyymmdd(from), 0));
        evidence.push(("no_news_window_through".into(), yyyymmdd(through), 0));
    }
    // STR-32 §0-3 4: which regime table scored it, or why the base did.
    match regime {
        Ok(bucket) => evidence.push((
            format!("score_regime_{}", bucket.to_ascii_lowercase()).into(),
            1,
            0,
        )),
        Err((cause, number)) => evidence.push((
            format!("score_regime_missing__{cause}").into(),
            i128::from(*number),
            0,
        )),
    }
    let grade = match card.grade {
        ScoreGrade::A => "score_grade_a",
        ScoreGrade::B => "score_grade_b",
        ScoreGrade::C => "score_grade_c",
        ScoreGrade::D => "score_grade_d",
    };
    evidence.push((grade.into(), 1, 0));
    // ec (the desk's §15 card): the score rule that scored the card, one-hot —
    // `playbook_score.2026-10-13.8` as `score_rule_20261013_8` (the surface reads it back).
    if let Some(label) = score_rule_label(card.rule) {
        evidence.push((label.into(), 1, 0));
    }
    // ec (the desk's §15 card): the table that scored the card — one-hot, the playbook's code
    // lower-cased (`score_playbook_pb_pull`) — and each of its rows' weight, in table order
    // (`score_w_<id>`, ppm; the group is `score::group_of(id)`).
    evidence.push((
        format!(
            "score_playbook_{}",
            card.playbook.code().to_ascii_lowercase()
        )
        .into(),
        1,
        0,
    ));
    for reading in &card.per_indicator {
        evidence.push((
            format!("score_w_{}", reading.id).into(),
            i128::from(reading.weight_ppm),
            6,
        ));
    }
    evidence.push(("risk_tier_ppm".into(), i128::from(card.risk_tier_ppm), 6));
    if let Some(score) = card.score_ppm {
        evidence.push(("score_ppm".into(), i128::from(score), 6));
    }
    evidence.push((
        "score_coverage_ppm".into(),
        i128::from(card.coverage_ppm),
        6,
    ));
    if card.coverage_low {
        evidence.push(("score_coverage_low".into(), 1, 0));
    }
    for reading in &card.per_indicator {
        // §4-4: 52w nearness over 1 (a new-high day) saturates f; its raw value is kept.
        // Rule .7: the tiers' alignment code itself, for the Shadow tally per code (lead 46).
        if reading.id == stock_strategy::playbook::score::TIERS_ALIGNMENT_RANK
            && let Some(code) = reading
                .raw
                .and_then(stock_features::score_geometry::tiers_alignment_code)
        {
            evidence.push((
                format!("tiers_alignment_{}", code.to_ascii_lowercase()).into(),
                1,
                0,
            ));
        }
        if reading.id == stock_strategy::playbook::score::HIGH52W_NEARNESS
            && let Some(raw) = reading.raw
        {
            let ppm = (raw * 1_000_000.0).round();
            if ppm.is_finite() && ppm.abs() < 9.0e15 {
                #[allow(clippy::cast_possible_truncation)]
                evidence.push(("score_raw_high52w_nearness".into(), ppm as i128, 6));
            }
        }
        if let Some(f_ppm) = reading.f_ppm {
            evidence.push((
                format!("score_f_{}", reading.id).into(),
                i128::from(f_ppm),
                6,
            ));
            // A row known as a state says which (`NO_BAND_ABOVE`), no raw.
            if let IndicatorStatus::Stated(code) = reading.status {
                evidence.push((format!("score_state_{}__{code}", reading.id).into(), 1, 0));
            }
            continue;
        }
        let Some((cause, number)) = row_cause(reading, causes) else {
            // Rule .9: a row the story counts while it is in force (`no_news_window` as
            // `adverse_clear`) is out of P — not missing.
            if let IndicatorStatus::CountedInStory(item) = reading.status {
                evidence.push((
                    format!("score_counted_in_story_{}__{item}", reading.id).into(),
                    1,
                    0,
                ));
            }
            continue;
        };
        evidence.push((
            format!("score_missing_{}__{cause}", reading.id).into(),
            i128::from(number),
            0,
        ));
    }
    story_record(card, story_causes, evidence);
}

/// FLOW-1018 §1-3: the card's story on its capital link — the context (`story_context_<code>`), the
/// rule (`story_rule_<yyyymmdd>_<rev>`), `P` (`playbook_score_ppm`; `score_ppm` is `C`), `S`
/// (`story_score_ppm`), its coverage (`story_coverage_ppm`) and `story_coverage_low` = 1 when it is
/// not in force (`C = P`), its weight (`story_w_ppm`), each known item's `story_f_<item>` (and
/// `story_state_<item>__<code>` for one known as a state), and each unknown item's
/// `story_missing_<item>__<CAUSE>` = 1 — the producer's cause, never a bare unknown.
fn story_record(
    card: &ScoreCard,
    causes: &[(&'static str, String)],
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    let Some(story) = &card.story else {
        return;
    };
    evidence.push((
        format!(
            "story_context_{}",
            story.context.code().to_ascii_lowercase()
        )
        .into(),
        1,
        0,
    ));
    if let Some(label) = story
        .rule
        .strip_prefix("story.")
        .and_then(|rest| rest.rsplit_once('.'))
        .map(|(date, rev)| format!("story_rule_{}_{rev}", date.replace('-', "")))
    {
        evidence.push((label.into(), 1, 0));
    }
    if let Some(p) = card.playbook_score_ppm {
        evidence.push(("playbook_score_ppm".into(), i128::from(p), 6));
    }
    if let Some(s) = story.score_ppm {
        evidence.push(("story_score_ppm".into(), i128::from(s), 6));
    }
    evidence.push((
        "story_coverage_ppm".into(),
        i128::from(story.coverage_ppm),
        6,
    ));
    if !story.in_force() {
        evidence.push(("story_coverage_low".into(), 1, 0));
    }
    evidence.push(("story_w_ppm".into(), i128::from(story.w_ppm), 6));
    for item in &story.per_item {
        if let Some(f_ppm) = item.f_ppm {
            evidence.push((format!("story_f_{}", item.id).into(), i128::from(f_ppm), 6));
            if let IndicatorStatus::Stated(code) = item.status {
                evidence.push((format!("story_state_{}__{code}", item.id).into(), 1, 0));
            }
            continue;
        }
        let cause = story_cause(item, causes);
        evidence.push((format!("story_missing_{}__{cause}", item.id).into(), 1, 0));
    }
}

/// Where a setup ladder's legs came from (STR-32 §2 `PB-PULL`): the legs the
/// scenario froze on evidence bands (`ladder_legs_frozen` = their count), or
/// the setup geometry (`ladder_levels_fallback` = 1 — the factory's
/// provenance says why: no `STRUCTURE.CONFLUENCE` fact, or no band in range).
fn ladder_source(
    frozen: &[Price],
    numbers: &mut Vec<(&'static str, i128, u8)>,
) -> Result<(), PlanError> {
    if frozen.is_empty() {
        numbers.push(("ladder_levels_fallback", 1, 0));
    } else {
        numbers.push((
            "ladder_legs_frozen",
            i128::try_from(frozen.len()).map_err(internal)?,
            0,
        ));
    }
    Ok(())
}

/// Evidence label: the quote was wider than [`MAX_SPREAD_BP`] of its mid —
/// recorded, no longer a `LIQUIDITY_DENY` (정민님 2026-10-13 03:0x).
pub const SPREAD_ABOVE_CAP: &str = "spread_above_cap";

/// The spread record (no longer a gate, 정민님 2026-10-13 03:0x): a quote
/// wider than [`MAX_SPREAD_BP`] of its mid stamps [`SPREAD_ABOVE_CAP`] = 1
/// and `spread_bp`, its width in basis points of the mid at scale 2.
fn spread_record(quote: Option<PreflightQuote>, evidence: &mut Vec<(Cow<'static, str>, i128, u8)>) {
    let Some(quote) = quote else {
        return;
    };
    let bid = i128::from(quote.bid().raw());
    let ask = i128::from(quote.ask().raw());
    if 2 * BP * (ask - bid) > i128::from(MAX_SPREAD_BP) * (ask + bid) {
        evidence.push((SPREAD_ABOVE_CAP.into(), 1, 0));
        // 2 × (ask − bid) / (ask + bid) in bp, ×100 for scale 2.
        evidence.push(("spread_bp".into(), 200 * BP * (ask - bid) / (ask + bid), 2));
    }
}

/// Gate 4T: an ACCUMULATE package's first tranche (module doc, "ACCUMULATE
/// sizing") — sized by the kernel, then refused `ACCUMULATE_UNMANAGED` with
/// its numbers.
fn size_tranche_one(
    entry: &Prepared<'_>,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    target_weight_bps: u32,
) -> Judged {
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::TargetWeight, reason, condition)))
    };
    let facts = usable.facts;
    let instrument = entry.instrument.as_str();
    let Some(grade) = facts.hidden_gem_grade else {
        return Ok(Err(Refusal::new(
            Gate::TargetWeight,
            NoTradeReason::DataNotReady,
            Quality::Missing,
            format!("HIDDEN_GEM.GRADE of {instrument} is not decided at the instant"),
        )));
    };
    let market = input.account.account.market();
    let entry_price = entry.draft.scenario.coordinates().entry();
    let limit = match round_to_market_tick(market, entry_price, RoundMode::Down) {
        Ok(limit) if limit.raw() > 0 => limit,
        Ok(limit) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the limit {} of entry {} is not positive",
                    limit.raw(),
                    entry_price.raw()
                ),
            );
        }
        Err(error) => {
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "the limit of entry {} cannot be placed: {error}",
                    entry_price.raw()
                ),
            );
        }
    };
    // No spread gate (정민님 2026-10-13 03:0x): the tranche is refused
    // `ACCUMULATE_UNMANAGED` below in any case.
    let others = input
        .account
        .snapshot
        .positions()
        .iter()
        .filter(|position| position.instrument() != &entry.instrument)
        .map(|position| i128::from(position.notional().raw()))
        .collect();
    let sizing = TrancheSizing {
        capital_base: i128::from(base),
        target_weight_bps,
        plan_target: None,
        grade,
        regime_ppm: None,
        limit: i128::from(limit.raw()),
        adv_turnover: facts.adv_turnover.map(|adv| i128::from(adv.raw())),
        // Gate 3 refused a held instrument or one with a working BUY.
        held: 0,
        others,
    };
    match size_tranche(&sizing) {
        Err(refusal) => {
            let reason = match refusal.code {
                "CAPITAL_DENY" => NoTradeReason::CapitalDeny,
                "LIQUIDITY_DENY" => NoTradeReason::LiquidityDeny,
                _ => NoTradeReason::SafetyDeny,
            };
            refuse(
                reason,
                format!("ACCUMULATE tranche 1/{TRANCHES}: {}", refusal.why),
            )
        }
        Ok(sized) => refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "ACCUMULATE_UNMANAGED: tranche 1/{TRANCHES} sized {} at limit {} (target {} = \
                 {target_weight_bps} bp of {base}, scheduled {}, grade {} x regime {} = {} ppm, \
                 amount {}{}{}) — no ACCUMULATE lot management exists (manage.rs refuses the \
                 lot), so nothing is reserved or ordered",
                sized.qty,
                limit.raw(),
                sized.target,
                sized.scheduled,
                grade.code(),
                if sized.regime_neutral {
                    "1.0 (no producer)"
                } else {
                    "given"
                },
                sized.mult_ppm,
                sized.amount,
                if sized.adv_clipped {
                    ", ADV-clipped"
                } else {
                    ""
                },
                if sized.cap_clipped {
                    ", cap-clipped"
                } else {
                    ""
                },
            ),
        ),
    }
}

/// The price a draft's chase cap applies to (lead 6e D8 2026-10-14 [U]): `E`, a PB-BRK-PB draft's
/// its touch line `E + ⌊ATR / 2⌋` — the band over `E` the rule fires from on the pullback
/// (`stock_data::structure::playbook_entry` `chase_gate`, the same anchor), the scenario's ATR
/// read back from its cushion as the scan does (`(X − H) × 10⁶ ÷ hard_stop_cushion_atr`). A draft
/// whose X or cushion is not stated keeps `E`.
fn chase_anchor(entry: &Prepared<'_>, stop: Price) -> Price {
    let coordinates = entry.draft.scenario.coordinates();
    let e = coordinates.entry();
    // A resting kind rests at `E` itself (FIX-1021 §2-2), the scan's trigger of one too.
    if entry.playbook() != Some(Playbook::BrkPb) || entry.rests_at_e() {
        return e;
    }
    let (Some(x), Some(cushion_ppm)) = (
        coordinates.structure_floor(),
        entry.setup.as_ref().and_then(|setup| setup.cushion_ppm),
    ) else {
        return e;
    };
    // The scenario's own stop: the cushion is the factory's (the plan's stop may sit lower).
    let stop = coordinates.stop().unwrap_or(stop);
    let cushion = i128::from(x.raw()) - i128::from(stop.raw());
    if cushion <= 0 || x.scale() != e.scale() || stop.scale() != e.scale() {
        return e;
    }
    let atr = cushion * PPM / i128::from(cushion_ppm);
    i64::try_from(i128::from(e.raw()) + atr / 2)
        .ok()
        .and_then(|raw| Price::new(raw, e.scale()).ok())
        .unwrap_or(e)
}

/// `tick_floor(entry × (10_000 + cap) / 10_000)` on the market's grid — `E`
/// itself (on the grid, the factory's rounding) for a cap of 0.
fn chase_limit(
    entry: Price,
    cap_bp: u32,
    market: MarketId,
    upper: Option<Price>,
) -> Result<Price, String> {
    // ⌊entry × (1 + cap)⌋ on the tick grid, then at most the session's upper
    // limit (`stock_data::order_price`, 2a WP8): an order over it is refused.
    stock_data::order_price::marketable_buy_limit(market, entry, cap_bp, upper)
        .map_err(|error| error.to_string())
}

/// What a KR entry's limit says about the session's limits:
/// `upper_limit_unknown` = 1 and `price_band_unknown:<cause>` = 1 when they
/// are not known (no clamp, no band for preflight — D-5-BAND condition 1),
/// `limit_at_upper` = 1 when the clamp lowered the chase limit to the 상한가.
fn upper_limit_record(
    market: MarketId,
    band: Result<PriceBand, &'static str>,
    limit: Price,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    if market != MarketId::Kr {
        return;
    }
    match band {
        Err(cause) => {
            evidence.push(("upper_limit_unknown".into(), 1, 0));
            evidence.push((format!("price_band_unknown:{cause}").into(), 1, 0));
        }
        Ok(band) if band.upper == limit => evidence.push(("limit_at_upper".into(), 1, 0)),
        Ok(_) => {}
    }
}

/// D-5-BAND-VI: `PRICE_BAND_MISMATCH:<lower>-<upper>/<llam>-<mxpr>` = 1
/// when the rule's daily limits and the broker's are both known and differ
/// (raw prices on their own scales) — evidence for the rule, never a gate.
fn band_mismatch_record(
    band: Result<PriceBand, &'static str>,
    broker: Option<PriceBand>,
    evidence: &mut Vec<(Cow<'static, str>, i128, u8)>,
) {
    let (Ok(band), Some(broker)) = (band, broker) else {
        return;
    };
    if band != broker {
        evidence.push((
            format!(
                "PRICE_BAND_MISMATCH:{}-{}/{}-{}",
                band.lower.raw(),
                band.upper.raw(),
                broker.lower.raw(),
                broker.upper.raw()
            )
            .into(),
            1,
            0,
        ));
    }
}

impl InstrumentFacts {
    /// The session's 상한가, when its limits are known.
    pub fn upper_limit(&self) -> Option<Price> {
        self.price_band.ok().map(|band| band.upper)
    }
}

/// `ceil(notional × commission) + (qty − 1)` at the account's scale: the
/// venue's `BUY` fee (`FeeSchedule::fill_fee`) of the whole order at its limit,
/// plus the rounding the venue adds when it charges each fill its own fee
/// rounded up — at most one unit less than one per fill, and `qty` shares fill
/// in at most `qty` fills (module doc, "Sizing").
/// A live account's request held to its declared caps ([`LiveCaps`], lead 6e 10-14): its
/// shares floored to what the per-order cap and what the day's cap still leaves hold at its
/// limit (`execution::live_caps::notional`, the venue's measure) — the owner's own limits, so
/// the clip is recorded (`live_cap_clipped_from_qty`, the binding cap's `live_cap_order` or
/// `live_cap_daily`), never a multiplier, and its notional, fee budget and loss follow the
/// shares. Less than one share refuses it `CAPITAL_DENY` (`LIVE_ORDER_NOTIONAL_CAP`,
/// `LIVE_DAILY_NEW_RISK_CAP`): no intent is burned on the venue's refusal. The day's room
/// `daily` takes the request's notional, so a later request of the batch is held to what the
/// earlier ones left. Any other account's request passes as it is.
fn live_clip(
    entry: &Prepared<'_>,
    mut sized: Sized,
    policy: &PlanPolicy,
    daily: &Cell<i128>,
) -> Result<Result<Sized, Refusal>, PlanError> {
    let Some(caps) = &policy.live_caps else {
        return Ok(Ok(sized));
    };
    let scale = sized.requested.scale();
    let notional = |shares: i64| -> Result<i128, PlanError> {
        crate::execution::live_caps::notional(
            sized.limit,
            Qty::new(shares, 0).map_err(internal)?,
            scale,
        )
        .ok_or_else(|| internal("a live request's notional overflows"))
    };
    let per_share = notional(1)?;
    if per_share <= 0 {
        return Err(internal("a live request's limit has no notional"));
    }
    let per_order = i128::from(caps.per_order.raw());
    let left = daily.get();
    let (by_order, by_day) = (per_order.max(0) / per_share, left.max(0) / per_share);
    if by_order.min(by_day) < 1 {
        let (code, what, cap) = if by_order < 1 {
            ("LIVE_ORDER_NOTIONAL_CAP", "per-order cap", per_order)
        } else {
            ("LIVE_DAILY_NEW_RISK_CAP", "daily new-risk cap", left)
        };
        return Ok(Err(entry.refusal(
            Gate::Size,
            NoTradeReason::CapitalDeny,
            format!(
                "{code}: the account's {what} leaves {cap} (raw, money scale {scale}), below one \
                 share at {}",
                sized.limit.raw()
            ),
        )));
    }
    let shares = i128::from(sized.qty);
    let fits = by_order.min(by_day);
    if fits < shares {
        let money = |raw: i128| -> Result<Money, PlanError> {
            Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
        };
        let clipped = i64::try_from(fits).map_err(internal)?;
        let at_cap = notional(clipped)?;
        let fee = fee_budget(at_cap, fits, &policy.fees);
        let binding = if by_order <= by_day {
            "live_cap_order"
        } else {
            "live_cap_daily"
        };
        sized
            .evidence
            .push(("live_cap_clipped_from_qty".into(), shares, 0));
        sized.evidence.push((binding.into(), 1, 0));
        sized.loss = money(i128::from(sized.loss.raw()) * fits / shares)?;
        sized.qty = clipped;
        sized.fee_budget = money(fee)?;
        sized.exposure = money(at_cap)?;
        sized.requested = money(at_cap + fee)?;
        // A setup ladder's legs follow its entry (`clip_plan_legs`).
        if let Some(ladder) = sized.ladder.as_mut() {
            let legs = clip_plan_legs(&mut ladder.plan, clipped)?;
            if legs > 0 {
                sized
                    .evidence
                    .push(("live_cap_legs_clipped".into(), legs, 0));
            }
        }
    }
    daily.set(left.saturating_sub(notional(sized.qty)?));
    Ok(Ok(sized))
}

/// The ladder legs of `plan` held to `entry` shares (lead 6e 10-14): a NonIncreasing plan's
/// leg is never larger than its entry — the lot's opening checks it (`PositionState`'s
/// `a ladder leg is no larger than the entry`) — so an entry the live caps clipped clips every
/// larger leg to it; the legs stay non-increasing among themselves. A ladder profile's plan
/// (`DECLARED_RISING`) buys more below by design and is left as it is. How many legs it
/// clipped.
fn clip_plan_legs(plan: &mut StarterPlan, entry: i64) -> Result<i128, PlanError> {
    if matches!(plan.origin, LadderOrigin::Profile { .. }) {
        return Ok(0);
    }
    let mut clipped = 0;
    for rung in plan
        .rungs
        .iter_mut()
        .filter(|rung| rung.kind == RungKind::Ladder && rung.qty.raw() > entry)
    {
        rung.qty = Qty::new(entry, rung.qty.scale()).map_err(internal)?;
        clipped += 1;
    }
    Ok(clipped)
}

/// The economic book an automatic entry's lot is kept in (lead 6e decision 2, 2026-10-14;
/// `stock_domain::human::EconomicBook`): a live account's `AUTO_LIVE`, every other account's —
/// Shadow and paper — `SHADOW`. Every later action of the lot inherits it (`manage`'s
/// `ManageMemory::book`), and the lot ledger holds an `AUTO_LIVE` lot to the `AUTO` actor.
const fn automatic_book(mode: ExecutionMode) -> EconomicBook {
    if mode.is_real_money() {
        EconomicBook::AutoLive
    } else {
        EconomicBook::Shadow
    }
}

pub(crate) fn fee_budget(notional: i128, qty: i128, fees: &FeeSchedule) -> i128 {
    let rate = match fees {
        FeeSchedule::Kr(model) => model.commission_rate(),
        FeeSchedule::Us(model) => model.commission_rate(),
    };
    let unit = 10_i128.pow(u32::from(rate.scale()));
    let product = notional * i128::from(rate.raw());
    (product + unit - 1).div_euclid(unit) + (qty - 1)
}

/// The arbitration request of one sized draft, declaring `planned_tranches`,
/// ordered by `key` (its entry key, or one minted in the capital order).
fn request(
    entry: &Prepared<'_>,
    sized: &Sized,
    planned_tranches: u8,
    key: OrderingKey,
) -> Result<ArbitrationRequest, PlanError> {
    let scenario = &entry.draft.scenario;
    let body =
        CapitalRequestBody::risk_based(Some(sized.loss), planned_tranches).map_err(internal)?;
    let capital = CapitalRequest::new(
        scenario.scenario_id().to_string(),
        scenario.revision(),
        scenario.horizon(),
        sized.requested,
        sized.exposure,
        body,
    )
    .map_err(internal)?;
    ArbitrationRequest::new(
        RequestId::new(entry.intent_id.clone()).map_err(internal)?,
        key,
        entry.instrument.clone(),
        sized.sector.clone(),
        capital,
    )
    .map_err(internal)
}

// ── starters (`SWING_STARTER_LADDER_V1`, `STRATEGY.md` §5-2) ──────────────────

/// Tranche policies whose packages take a starter and plan a ladder
/// (`stock_strategy::registry::policy`). Every other `RISK_BASED` tranche
/// policy — `SWING_3_TRANCHE_V1` included — is planned as one leg carrying the
/// whole 1R (module doc, "Not decided here").
pub const STARTER_LADDER_POLICIES: [&str; 3] = [
    "SWING_STARTER_LADDER_V1",
    X_MODEL_TRANCHE,
    X_MODEL_TRANCHE_V2,
];

/// Whether `package`'s capital policy plans a starter and a ladder.
pub fn plans_starter(capital_policy: &CapitalPolicy) -> bool {
    matches!(
        capital_policy,
        CapitalPolicy::RiskBased { tranche_policy_ref, .. }
            if STARTER_LADDER_POLICIES.contains(&tranche_policy_ref.as_str())
    )
}

/// The intent a starter decided at `decided_at_ns` is ordered under:
/// `starter:<candidate_id>@<decided_at_ns>`.
pub fn starter_intent_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("starter:{candidate}@{decided_at_ns}")
}

/// The lot a starter opens: `lot:starter:<candidate_id>@<decided_at_ns>`.
pub fn starter_lot_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("lot:starter:{candidate}@{decided_at_ns}")
}

/// The pin's `entry_decision_id` and the `ENTRY_PM_INTENT` item id of a
/// starter: `starter-entry:<candidate_id>@<decided_at_ns>`.
pub fn starter_decision_id(candidate: &CandidateId, decided_at_ns: i64) -> String {
    format!("starter-entry:{candidate}@{decided_at_ns}")
}

/// One waiting candidate a starter is planned for: its decision prefix
/// ([`starter_draft`]) and what the starter is sized and laddered on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterDraft {
    /// The starter's decision: `market facts → CANDIDATE_TRANSITION →
    /// SCENARIO_REVISION → ENTRY_PM_INTENT`, every id `starter`-prefixed.
    pub draft: EntryIntentDraft,
    /// The observed price the starter decision read, on the price grid.
    pub price: Price,
    /// That print's quality, as the view stated it (the feature layer's decision price).
    pub price_quality: Quality,
    /// That print's instant (its fact's `occurred_at_ns`), UTC ns.
    pub price_at_ns: i64,
    /// Support levels below the price (raw, price scale) — today the key
    /// levels' `build_structures_below`; the ladder kernel takes any list.
    pub supports_below: Vec<i128>,
    /// Why `supports_below` is empty, when it is ([`SUPPORTS_NO_KEY_LEVELS`],
    /// [`SUPPORTS_UNREADABLE`], [`SUPPORTS_NONE_BELOW`]; `None` there =
    /// [`SUPPORTS_UNSTATED`]): stamped on the starter's `CAPITAL_DECISION`
    /// with the plan's shape, or named in the refusal of a starter refused for
    /// want of a ladder.
    pub supports_absent: Option<&'static str>,
    /// Daily ATR (raw, price scale), when the view carries one.
    pub atr: Option<i128>,
    /// The §3-3 candidate grade (`STRATEGY.md` §5-2 스타터 "후보 등급 A").
    pub grade: Option<StarterGrade>,
    /// Whether the candidate's source is one the starter row names.
    pub source_eligible: Option<bool>,
}

/// A starter's supports are absent: no daily key levels are derived yet.
pub const SUPPORTS_NO_KEY_LEVELS: &str = "supports_absent_no_key_levels";
/// A starter's supports are absent: the key levels could not be read below
/// the price.
pub const SUPPORTS_UNREADABLE: &str = "supports_absent_unreadable";
/// A starter's supports are absent: no structure level lies below the price.
pub const SUPPORTS_NONE_BELOW: &str = "supports_absent_none_below";
/// A starter's supports are absent and the draft does not say why.
pub const SUPPORTS_UNSTATED: &str = "supports_absent_unstated";

/// The decision prefix of a starter for `candidate` at `at`, read on
/// `facts` (its read set), its first item delivered at `source_seq`; `seq`
/// advances by the three items. The ids carry `starter`, so a trigger of the
/// same candidate at the same instant has its own path.
pub fn starter_draft(
    candidate: &CandidateId,
    scenario: &ScenarioEnvelope,
    active: &ActiveSet,
    facts: Vec<EventId>,
    source_seq: u64,
    at: Pit4,
    seq: &mut u64,
) -> Result<EntryIntentDraft, PlanError> {
    let refuse = |reason: String| PlanError::Draft {
        candidate: candidate.as_str().to_owned(),
        reason,
    };
    if facts.is_empty() {
        return Err(refuse(
            "a starter decision reads at least one market fact".to_owned(),
        ));
    }
    let member = active
        .members
        .get(candidate.strategy_id())
        .ok_or_else(|| refuse("the package is not in the active set".to_owned()))?;
    let compiled = &member.verified.compiled;
    let ir = &compiled.frozen.ir;
    let now = at.decision_at_ns();
    let decision_id = starter_decision_id(candidate, now);
    let pin = stock_domain::package::PositionPin::new(
        candidate.strategy_id().to_owned(),
        compiled.package_hash.clone(),
        ir.identity.version.clone(),
        scenario.scenario_id().to_owned(),
        scenario.revision(),
        ir.position_policy.version.clone(),
        decision_id.clone(),
        candidate.strategy_id().to_owned(),
    )
    .map_err(|error| refuse(error.to_string()))?;
    let refs = read_set_refs(&facts);
    let digest = refs
        .first()
        .and_then(|first| first.strip_prefix("read_set:"))
        .ok_or_else(|| internal("a read set without its digest"))?;
    let fingerprint = stock_domain::fingerprint::compute(&compiled.abi, digest);
    let mut cursor = *seq;
    let items = [
        (
            StepKind::CandidateTransition,
            format!("starter:{candidate}@{now}"),
            EventPayloadKind::Candidate,
        ),
        (
            StepKind::ScenarioRevision,
            format!(
                "starter:{}@{}@{now}",
                scenario.scenario_id(),
                scenario.revision()
            ),
            EventPayloadKind::Scenario,
        ),
        (
            StepKind::EntryPmIntent,
            decision_id,
            EventPayloadKind::Scenario,
        ),
    ];
    let mut keyed = Vec::with_capacity(items.len());
    for (kind, id, payload) in items {
        cursor = cursor.checked_add(1).ok_or(PlanError::SeqExhausted)?;
        let ordering = OrderingKey {
            engine_delivery_seq: cursor,
            priority_class: payload.priority_class().as_u8(),
            source_seq,
            stable_id: id.clone(),
        };
        keyed.push(
            StepItem::new(kind, id, fingerprint.clone(), ordering, Vec::new()).map_err(internal)?,
        );
    }
    let decision = DecisionStep::new(facts.clone(), keyed.clone()).map_err(internal)?;
    let mut links: Vec<TapeLink> = Vec::with_capacity(keyed.len());
    for item in keyed {
        let link = match links.last() {
            None => TapeLink::new(None, facts.clone(), item),
            Some(parent) => TapeLink::new(Some(parent.link_id.clone()), Vec::new(), item),
        };
        links.push(link);
    }
    *seq = cursor;
    Ok(EntryIntentDraft {
        candidate_id: candidate.clone(),
        scenario: scenario.clone(),
        pin,
        decision,
        links,
        notes: Vec::new(),
    })
}

/// Everything [`plan_starters`] reads.
#[derive(Clone, Copy)]
pub struct StarterInput<'a> {
    /// The starters to plan, in any order.
    pub starters: &'a [StarterDraft],
    /// The scan's registry.
    pub candidates: &'a CandidateRegistry,
    /// The active set.
    pub active: &'a ActiveSet,
    /// The account, after the tick's earlier buys (the runner owes it).
    pub account: &'a PlanAccount,
    /// Market facts of the starters' instruments.
    pub market: &'a PlanMarket,
    /// Limits, fees and the quote tolerance.
    pub policy: &'a PlanPolicy,
    /// The mode the plans are handed off under.
    pub mode: ExecutionMode,
    /// The decision instant.
    pub at: Pit4,
    /// What the outbox still takes this tick.
    pub frame_budget: usize,
    /// Candidates that have had their starter (`ManageRuntime::started_candidates`).
    pub started: &'a BTreeSet<String>,
    /// The setup packages' capital order for this account (module doc,
    /// "Capital priority"): starters follow it as [`plan`]'s drafts do.
    pub setup: SetupCapital<'a>,
}

/// A granted starter: its plan and the lot `ManageRuntime::open_entry` opens
/// from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StarterGrant {
    /// The starter's `LIMIT` `BUY`.
    pub plan: ExecutionPlan,
    /// Its decision prefix: the opening's draft.
    pub draft: EntryIntentDraft,
    /// The lot's plan: the frozen 1R and its rungs.
    pub starter: StarterPlan,
    /// The hard stop the lot opens with when the initial-stop floor put it under the scenario's
    /// (`Sized::initial_stop`); `None` = the scenario's.
    pub initial_stop: Option<Price>,
}

/// What one [`plan_starters`] call decided.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StarterBatch {
    /// Granted starters, in arbitration order.
    pub grants: Vec<StarterGrant>,
    /// The batch's arbitration, when a starter reached it.
    pub allocation: Option<AllocationCommit>,
    /// The granted starters' tape links — each draft's three, its
    /// `CAPITAL_DECISION` and its `ORDER_INTENT` — in issuance order. A
    /// refused starter puts nothing on the tape: it changes no candidate.
    pub links: Vec<TapeLink>,
    /// Starters not planned, and why: ineligible (`STARTER_INELIGIBLE`), or
    /// refused at a gate (`STARTER_REFUSED`, the gate's reason and condition).
    pub skipped: Vec<SkippedDraft>,
    /// The starters a defect of the gate refused (`PlanBatch::defects`): each
    /// also skipped `STARTER_REFUSED`.
    pub defects: Vec<(CandidateId, &'static str, String)>,
    /// FIX-1025 B6: the card each starter past gate 0 was judged on, with its stock grade and
    /// its rows' causes ([`PlanBatch::cards`]).
    pub cards: Vec<(CandidateId, ScoreCard, EntryStockGrade, CardCauses)>,
}

/// What a sized starter adds to a [`Sized`] request.
struct StarterSized {
    sized: Sized,
    starter: StarterPlan,
    conditional_claim: i128,
    planned_tranches: u8,
    /// The §4-1 plan's numbers for the `CAPITAL_DECISION` link (`x_line`,
    /// `planned_qty`, `planned_notional`, `planned_risk`); empty for every
    /// other package.
    x_numbers: Vec<(&'static str, i128)>,
}

// The request the gate stamps with the replay's exemptions its row took (`gate::decide`).
impl AsMut<Sized> for Sized {
    fn as_mut(&mut self) -> &mut Sized {
        self
    }
}

impl AsMut<Sized> for StarterSized {
    fn as_mut(&mut self) -> &mut Sized {
        &mut self.sized
    }
}

/// Plans the tick's starters (`STRATEGY.md` §5-2 스타터 + 사다리) for one
/// account — the same gates a trigger passes (module doc, "Gates"), every
/// one, and then:
///
/// * the candidate is open, `WATCH` or `ARMED` on the starter's scenario,
///   before its expiry, and has had no starter ([`StarterInput::started`]);
/// * `swing_ladder::decide_starter_band` at [`starter_band_bp`] — the gate table's `g0s2`, the
///   feature layer's `in_starter_band` (정민님 2026-10-13 decision h: the
///   starter's definition is the score card — [`below_threshold`] in sizing — and this band;
///   its confirmation the socket print the runner's draft read): below the trigger within the
///   draft's own chase cap. The §3-3 grade and the source are stamped on the
///   `CAPITAL_DECISION` (`starter_grade_*`, `starter_source_*`), never checked;
/// * the limit is the ask (the observed price on the tick grid without a
///   quote), below the trigger; the stop the scenario's;
/// * `Q` = the shares the whole 1R buys at that limit, held to ADV 1 % and
///   the notional cap; [`plan_starter_ladder`] splits it — the starter
///   `ceil(Q/3)`, the ladder legs below on support;
/// * the main entry is planned at the trigger's chase limit for what the
///   starter leaves of 1R ([`main_leg_qty`]), within the notional the starter
///   and the legs leave of the cap, ADV 1 % and the 8 % stop width; none when
///   nothing is left.
///
/// One arbitration over the granted requests on the account's snapshot, held
/// to `frame_budget`. A refusal writes no no-trade row and moves no candidate
/// — the candidate keeps waiting for its trigger; it is reported in
/// [`StarterBatch::skipped`]. The gates are the gate table's starter rows
/// (`gates`, `gate`: `g0s1`, `g0s2`, then a trigger's own, the starters'
/// `claimed` the batch's own).
pub fn plan_starters(
    input: &StarterInput<'_>,
    gates: &GateInput<'_>,
    seq: &mut u64,
) -> Result<StarterBatch, PlanError> {
    plan_sides(None, Some(input), gates, seq).map(|(_, batch)| batch)
}

/// The starters' side of an account's tick: its starters past gate 0 in the
/// capital order, what the gates skipped (with the defects), and the sized
/// ones waiting for the arbitration.
#[derive(Default)]
struct StarterStage<'a> {
    prepared: Vec<(&'a StarterDraft, Prepared<'a>)>,
    /// `(index into prepared, the sized starter)`, in the capital order.
    sized: Vec<(usize, StarterSized)>,
    batch: StarterBatch,
}

impl StarterStage<'_> {
    /// [`TriggerStage::mints`], for this side.
    fn mints(&self) -> bool {
        self.prepared.iter().any(|(_, entry)| entry.setup.is_some())
            || self
                .prepared
                .windows(2)
                .any(|pair| pair[0].1.entry_key > pair[1].1.entry_key)
    }
}

/// The tick's starters past gate 0 ([`starter_drafts`]): the batch's capital base, the planner's
/// input the gates read them in, and each starter with its prepared draft.
struct StarterDrafted<'a> {
    base: i64,
    plan_input: PlanInput<'a>,
    prepared: Vec<(&'a StarterDraft, Prepared<'a>)>,
}

/// Gate 0 for the tick's starters ([`plan_starters`]).
fn starter_drafts<'a>(
    input: &StarterInput<'a>,
    gates: &GateInput<'_>,
    seq: u64,
) -> Result<StarterDrafted<'a>, PlanError> {
    let StarterInput {
        starters,
        candidates,
        account,
        policy,
        mode,
        at,
        frame_budget,
        ..
    } = *input;
    if !hands_off(mode) {
        return Err(PlanError::UnsupportedMode(mode));
    }
    if policy.fees.market() != account.account.market() {
        return Err(PlanError::Account(format!(
            "{} fees for a {} account",
            policy.fees.market().code(),
            account.account.market().code()
        )));
    }
    let base = account.snapshot.capital_base().map_err(internal)?.raw();
    let plan_input = PlanInput {
        drafts: &[],
        candidates,
        active: input.active,
        account,
        market: input.market,
        policy,
        mode,
        at,
        frame_budget,
        setup: input.setup,
        // The starters' standing rank is the tick's (`RankRoom`, from the triggers' input).
        rank: None,
    };
    let mut prepared = Vec::with_capacity(starters.len());
    let mut seen = BTreeSet::new();
    for starter in starters {
        let candidate = &starter.draft.candidate_id;
        if !seen.insert(candidate.as_str()) {
            return Err(PlanError::Draft {
                candidate: candidate.as_str().to_owned(),
                reason: "two starters for one candidate".to_owned(),
            });
        }
        prepared.push((
            starter,
            prepare_starter(starter, &plan_input, gates.sources, seq)?,
        ));
    }
    Ok(StarterDrafted {
        base,
        plan_input,
        prepared,
    })
}

/// The starter rows of the gate table for the tick's starters past gate 0 ([`starter_drafts`]),
/// in the capital order of `composites`, sized at their `roles`.
fn starter_stage<'a>(
    input: &StarterInput<'a>,
    drafted: StarterDrafted<'a>,
    gates: &GateInput<'_>,
    room: Room<'_>,
    (roles, composites): (&role::Roles, &role::Composites),
) -> Result<StarterStage<'a>, PlanError> {
    let StarterInput {
        candidates,
        account,
        policy,
        at,
        started,
        ..
    } = *input;
    let now = at.decision_at_ns();
    let StarterDrafted {
        base,
        plan_input,
        prepared,
    } = drafted;
    let mut stage = StarterStage {
        prepared,
        ..StarterStage::default()
    };
    // The capital order, as the triggers' (module doc, "Capital priority").
    stage.prepared.sort_by(|left, right| {
        capital_order(&left.1, composites)
            .cmp(&capital_order(&right.1, composites))
            .then_with(|| left.1.entry_key.cmp(&right.1.entry_key))
    });

    let mut claimed: BTreeMap<String, CandidateId> = BTreeMap::new();
    for (index, (starter, entry)) in stage.prepared.iter().enumerate() {
        let candidate = &entry.draft.candidate_id;
        let family = entry
            .usable
            .as_ref()
            .ok()
            .and_then(|usable| usable.facts.family);
        // The runner's pre-filter reads the same band (`runner.rs` `starter_drafts`).
        let band_bp = input
            .active
            .members
            .get(candidate.strategy_id())
            .map_or(0, |member| {
                starter_band_bp(&member.verified.compiled.frozen.ir, candidate, family)
            });
        let request = gate::Request {
            entry,
            input: &plan_input,
            claimed: &claimed,
            kind: gate::Kind::Starter { starter, band_bp },
            standing: starter_standing(entry, candidates, account, started, now).map(|why| {
                Standing::Skip(SkippedDraft {
                    candidate: candidate.clone(),
                    code: STARTER_STALE,
                    detail: why,
                })
            }),
        };
        let role = role_of(entry, roles);
        let decided = gate::decide(request, gates, |usable, _| {
            // Gate 5's sector seats, before the size takes any room (정민님 2026-10-20).
            let seat = match sector_seat(entry, usable, room.book) {
                Ok(seat) => seat,
                Err(refusal) => return Ok(Err(refusal)),
            };
            let judged = match usable.sizing {
                Sizing::Risk { budget } => {
                    let stop = entry.draft.scenario.coordinates().stop().ok_or_else(|| {
                        internal("a RISK_BASED starter passed gate 3 without a stop")
                    })?;
                    match size_starter(
                        entry,
                        starter,
                        usable,
                        &plan_input,
                        base,
                        stop,
                        (budget, role),
                    )? {
                        Ok(mut result) => {
                            let planned = result.sized.qty;
                            // The whole plan (정민님 2026-10-22): the main entry and the legs.
                            let plan = result.conditional_claim;
                            match live_clip(entry, result.sized, policy, room.daily)?.and_then(
                                // The standing rank, as a trigger's (정민님 2026-10-21).
                                |sized| ranked_request(entry, sized, plan, account, room),
                            ) {
                                Ok(sized) => {
                                    // A clipped starter's legs follow it (`clip_plan_legs`), and its
                                    // claim is the plan it now is.
                                    if sized.qty < planned {
                                        let legs = clip_plan_legs(&mut result.starter, sized.qty)?;
                                        result.conditional_claim = result
                                            .starter
                                            .rungs
                                            .iter()
                                            .map(|rung| {
                                                i128::from(rung.qty.raw())
                                                    * i128::from(rung.price.raw())
                                            })
                                            .sum();
                                        result.sized = sized;
                                        if legs > 0 {
                                            result.sized.evidence.push((
                                                "live_cap_legs_clipped".into(),
                                                legs,
                                                0,
                                            ));
                                        }
                                    } else {
                                        result.sized = sized;
                                    }
                                    Ok(Ok(result))
                                }
                                Err(refusal) => Ok(Err(refusal)),
                            }
                        }
                        Err(refusal) => Ok(Err(refusal)),
                    }
                }
                // Unreachable from the runner (`plans_starter`): the tag's words, at the sizing.
                Sizing::TargetWeight { .. } => Ok(Err(entry.refusal(
                    Gate::Size,
                    NoTradeReason::SafetyDeny,
                    "a starter is RISK_BASED".to_owned(),
                ))),
            };
            judged.map(|sized| {
                sized.map(|mut result| {
                    seat.record(&mut result.sized.evidence);
                    result
                })
            })
        })?;
        match decided {
            gate::Decided::Sized(mut result) => {
                claimed.insert(entry.instrument.as_str().to_owned(), candidate.clone());
                take_seat(entry, room.book);
                take_cash(result.sized.requested, room);
                if let Some(composite) = composites.get(&entry.intent_id) {
                    composite.record(&mut result.sized.evidence);
                }
                stage.sized.push((index, result));
            }
            gate::Decided::Stopped(Outcome::Skip(skipped, _)) => {
                stage.batch.skipped.push(skipped);
            }
            gate::Decided::Stopped(Outcome::Refused(refusal, _)) => {
                skip_starter(&mut stage.batch, entry, STARTER_REFUSED, describe(&refusal));
            }
            gate::Decided::Stopped(Outcome::Defect(refusal, code)) => {
                stage
                    .batch
                    .defects
                    .push((candidate.clone(), code, refusal.condition.clone()));
                skip_starter(&mut stage.batch, entry, STARTER_REFUSED, describe(&refusal));
            }
            gate::Decided::Stopped(
                Outcome::Registered | Outcome::Held(_) | Outcome::Request(_),
            ) => {
                return Err(internal(
                    "a starter's gate registered, held or requested it",
                ));
            }
        }
    }
    Ok(stage)
}

/// A starter skipped with `code` and `detail` ([`StarterBatch::skipped`]).
fn skip_starter(
    batch: &mut StarterBatch,
    entry: &Prepared<'_>,
    code: &'static str,
    detail: String,
) {
    batch.skipped.push(SkippedDraft {
        candidate: entry.draft.candidate_id.clone(),
        code,
        detail,
    });
}

/// The starters' batch: each sized starter's grant, or its skip, by what the
/// arbitration made of it (`arbitration`).
#[allow(clippy::too_many_lines)]
fn finish_starters(
    input: &StarterInput<'_>,
    stage: StarterStage<'_>,
    arbitrated: &arbitration::Arbitrated,
    cursor: &mut u64,
) -> Result<StarterBatch, PlanError> {
    let StarterInput {
        account,
        frame_budget,
        ..
    } = *input;
    let StarterStage {
        prepared,
        sized,
        mut batch,
    } = stage;
    batch.cards = prepared
        .iter()
        .filter_map(|(_, entry)| {
            let card = entry.card.as_ref()?;
            Some((
                entry.draft.candidate_id.clone(),
                card.card.clone(),
                entry_stock_grade(card),
                CardCauses::of(card),
            ))
        })
        .collect();
    // Each setup pair's lots as its next starter finds them (`setup_open`).
    let mut held: BTreeMap<&str, u32> = BTreeMap::new();
    for (index, result) in sized {
        let (starter, entry) = &prepared[index];
        let verdict = arbitrated
            .verdicts
            .get(&entry.intent_id)
            .ok_or_else(|| internal("a starter without its arbitration"))?;
        let grant = match verdict {
            arbitration::Verdict::Arbitrated { grant, .. } => grant,
            // Lead 6e A7: one request an instrument a tick — a trigger requested for the
            // instrument takes it; its starter waits (the starter lot's main entry is its own
            // trigger path).
            arbitration::Verdict::Superseded => {
                skip_starter(
                    &mut batch,
                    entry,
                    arbitration::SUPERSEDED,
                    format!(
                        "a trigger of {} is planned this tick: one request an instrument a tick",
                        entry.instrument.as_str()
                    ),
                );
                continue;
            }
            // `a1`: only a defect reaches it (module doc of `arbitration`).
            arbitration::Verdict::Taken(earlier) => {
                let claimed =
                    BTreeMap::from([(entry.instrument.as_str().to_owned(), earlier.clone())]);
                let refusal = taken_refusal(entry, &claimed)
                    .ok_or_else(|| internal("a taken instrument without its claim"))?;
                skip_starter(&mut batch, entry, STARTER_REFUSED, describe(&refusal));
                continue;
            }
            arbitration::Verdict::Backpressure => {
                skip_starter(
                    &mut batch,
                    entry,
                    STARTER_REFUSED,
                    format!(
                        "SAFETY_DENY: OUTBOX_BACKPRESSURE: the outbox takes {frame_budget} more intents this tick"
                    ),
                );
                continue;
            }
            arbitration::Verdict::Defect(condition) => {
                batch.defects.push((
                    entry.draft.candidate_id.clone(),
                    gate::PLAN_GATE_DEFECT,
                    condition.clone(),
                ));
                skip_starter(
                    &mut batch,
                    entry,
                    STARTER_REFUSED,
                    format!("SAFETY_DENY: {condition}"),
                );
                continue;
            }
        };
        if let Some(denial) = grant.denial() {
            skip_starter(
                &mut batch,
                entry,
                STARTER_REFUSED,
                format!("CAPITAL_DENY: {}", denial.code()),
            );
            continue;
        }
        let open = entry.setup.as_ref().map(|setup| {
            held.entry(setup.scope.as_str())
                .or_insert_with(|| input.setup.open.get(&setup.scope).copied().unwrap_or(0))
        });
        let numbers = setup_numbers(entry, open.as_deref().copied().unwrap_or(0))?;
        if let Some(open) = open {
            *open += 1;
        }
        let mut capital = capital_link(entry, &result.sized, grant.granted(), numbers, cursor)?;
        let claim = number(
            "conditional_claim",
            result.conditional_claim,
            result.sized.requested.scale(),
        )?;
        capital = with_number(capital, claim)?;
        for (label, raw) in &result.x_numbers {
            let scale = if *label == "planned_qty" {
                0
            } else {
                result.sized.requested.scale()
            };
            capital = with_number(capital, number(label, *raw, scale)?)?;
        }
        // The plan's shape and the supports it was placed on — and, with
        // none, why (`StarterDraft::supports_absent`): a main entry and no
        // ladder is the plan of a starter without supports, said so.
        let main_rungs = result
            .starter
            .rungs
            .iter()
            .filter(|rung| rung.kind == RungKind::Main)
            .count();
        let ladder_rungs = result.starter.rungs.len() - main_rungs;
        for (label, raw) in [
            ("supports_below", starter.supports_below.len()),
            ("planned_rungs_main", main_rungs),
            ("planned_rungs_ladder", ladder_rungs),
        ] {
            capital = with_number(
                capital,
                number(label, i128::try_from(raw).map_err(internal)?, 0)?,
            )?;
        }
        if starter.supports_below.is_empty() {
            let why = starter.supports_absent.unwrap_or(SUPPORTS_UNSTATED);
            capital = with_number(capital, number(why, 1, 0)?)?;
        }
        let capital_id = capital.link_id.clone();
        let (plan, order) = entry_plan(
            entry,
            &result.sized,
            account,
            input.mode,
            &capital_id,
            cursor,
        )?;
        batch.links.extend(starter.draft.links.iter().cloned());
        batch.links.push(capital);
        batch.links.push(order);
        batch.grants.push(StarterGrant {
            plan,
            draft: starter.draft.clone(),
            starter: result.starter,
            initial_stop: result.sized.initial_stop,
        });
    }
    Ok(batch)
}

/// A link with one more numeric observation, re-keyed on the same ordering.
fn with_number(link: TapeLink, extra: NumericObservation) -> Result<TapeLink, PlanError> {
    let mut numbers = link.item.numeric().to_vec();
    numbers.push(extra);
    let item = StepItem::new(
        link.item.kind(),
        link.item.id(),
        link.item.semantic_fingerprint().to_owned(),
        link.item.ordering().clone(),
        numbers,
    )
    .map_err(internal)?;
    Ok(TapeLink::new(
        link.parent.clone(),
        link.market_fact_ids.clone(),
        item,
    ))
}

/// A refusal as `REASON: condition`.
fn describe(refusal: &Refusal) -> String {
    format!("{}: {}", refusal.reason.code(), refusal.condition)
}

/// Gate 0 for one starter (the trigger's own, on the starter's ids).
fn prepare_starter<'a>(
    starter: &'a StarterDraft,
    input: &PlanInput<'a>,
    sources: &Sources,
    seq: u64,
) -> Result<Prepared<'a>, PlanError> {
    let draft = &starter.draft;
    let now = input.at.decision_at_ns();
    let candidate = &draft.candidate_id;
    let malformed = |reason: String| PlanError::Draft {
        candidate: candidate.as_str().to_owned(),
        reason,
    };
    let entry = draft
        .decision
        .item(StepKind::EntryPmIntent)
        .ok_or_else(|| malformed("the starter carries no ENTRY_PM_INTENT link".to_owned()))?;
    if entry.id() != starter_decision_id(candidate, now) {
        return Err(malformed(format!(
            "starter link {} was not decided at {now}",
            entry.id()
        )));
    }
    let entry_link = TapeLink::link_id_for(StepKind::EntryPmIntent, entry.id());
    if !draft.links.iter().any(|link| link.link_id == entry_link) {
        return Err(malformed(format!("its links do not carry {entry_link}")));
    }
    if entry.ordering().engine_delivery_seq > seq {
        return Err(PlanError::SeqRegression {
            issued: entry.ordering().engine_delivery_seq,
            supplied: seq,
        });
    }
    let pin = &draft.pin;
    let scenario = &draft.scenario;
    if scenario.candidate_id() != candidate
        || pin.strategy_package_id() != candidate.strategy_id()
        || pin.package_version() != candidate.strategy_version()
        || pin.scenario_id() != scenario.scenario_id()
        || pin.originating_scenario_revision() != scenario.revision()
        || pin.entry_decision_id() != entry.id()
    {
        return Err(malformed(
            "its pin, scenario and starter link name different decisions".to_owned(),
        ));
    }
    let member = input
        .active
        .members
        .get(candidate.strategy_id())
        .ok_or_else(|| PlanError::Package {
            candidate: candidate.as_str().to_owned(),
            reason: "is not in the active set".to_owned(),
        })?;
    let compiled = &member.verified.compiled;
    if compiled.package_hash != pin.package_hash()
        || compiled.frozen.ir.identity.version != candidate.strategy_version()
    {
        return Err(PlanError::Package {
            candidate: candidate.as_str().to_owned(),
            reason: format!(
                "{} is loaded, the pin names {}",
                compiled.package_hash,
                pin.package_hash()
            ),
        });
    }
    if !plans_starter(&compiled.frozen.ir.capital_policy) {
        return Err(PlanError::Package {
            candidate: candidate.as_str().to_owned(),
            reason: "does not plan a starter".to_owned(),
        });
    }
    if !takes_starter(&compiled.frozen.ir, candidate)
        || starter.draft.scenario.coordinates().support().is_some()
    {
        return Err(PlanError::Package {
            candidate: candidate.as_str().to_owned(),
            reason: "is a setup pair that takes no starter (only a T2 pair does, \
                     plan/impl/STR-31-setups.md §4)"
                .to_owned(),
        });
    }
    if starter.price.scale() != input.account.snapshot.scale() {
        return Err(malformed(
            "the starter's price is off the account's money scale".to_owned(),
        ));
    }
    let facts = input.market.instruments.get(candidate.instrument_id());
    let quality = facts.map_or(Quality::Missing, |facts| {
        worse_of(
            event_quality(facts.last_market_event_ns, now),
            quote_quality(facts.quote, input, now),
        )
    });
    let usable = usability(
        candidate,
        &compiled.frozen.ir,
        facts,
        draft,
        input.account,
        quality,
    );
    let suffix = account_suffix(input.account.account.account_id(), input.mode);
    let mut setup = setup_draft(candidate, &compiled.frozen.ir, &compiled.abi, input)?;
    // TRADING-PIPELINE §7-3 (lead 46): a support scenario is a pullback buy — its playbook's
    // card and its timing's limit (at E), the pair's catalog row and cap kept.
    let support = stock_strategy::playbook::support_of(draft.scenario.coordinates());
    if let (Some(setup), Some((_, timing))) = (setup.as_mut(), support) {
        setup.timing = timing;
    }
    // STR-32 §0-2: the playbook card, for a draft the planner can size.
    let card = match &usable {
        Ok(_) => card_of(draft, &compiled.frozen.ir, input, sources, now)?,
        Err(_) => None,
    };
    // OVERHAUL-1103 O-17: the earnings reading, as `prepare_with`'s.
    let earnings = sources
        .earnings(input.account.account.market(), candidate.instrument_id())
        .cloned();
    // 2026-10-28: the stock grade of a draft with no card, as `prepare_with`'s.
    let cardless_grade =
        (card.is_none() && compiled.frozen.ir.entry.stock_grades.is_some()).then(|| {
            stock_features::score_supply::stock_grade_of(
                sources,
                input.account.account.market(),
                candidate.instrument_id(),
                now,
            )
        });
    Ok(Prepared {
        draft,
        instrument: InstrumentId::new(candidate.instrument_id()).map_err(internal)?,
        entry_link,
        entry_key: entry.ordering().clone(),
        fingerprint: entry.semantic_fingerprint().to_string(),
        intent_id: format!("{}{suffix}", starter_intent_id(candidate, now)),
        lot_id: format!("{}{suffix}", starter_lot_id(candidate, now)),
        capital_id: format!("capital:starter:{candidate}@{now}"),
        decided_at_ns: now,
        pin: PackagePin::new(
            pin.strategy_package_id(),
            pin.package_hash(),
            pin.package_version(),
        )
        .map_err(internal)?,
        evidence: read_set_refs(draft.decision.market_fact_ids()),
        quality,
        usable,
        setup,
        card,
        graded: ScenarioFactory::of(&compiled.frozen.ir) == Ok(ScenarioFactory::SetupV2),
        stock_grades: compiled
            .frozen
            .ir
            .entry
            .admitted_stock_grades()
            .map(|declared| admitted_in_market(input.account.account.market(), &declared)),
        cardless_grade,
        earnings,
        d3_filter: compiled
            .frozen
            .ir
            .entry
            .d3_filter_in(input.account.account.market().code()),
        rule_archetype: compiled
            .frozen
            .ir
            .discovery
            .policy_ref
            .as_ref()
            .and_then(DiscoveryRule::of)
            .filter(|rule| rule.kind() != DiscoveryKind::Setups)
            .and_then(DiscoveryRule::entry_archetype),
    })
}

/// Why the candidate's record is not a starter's to take, if it is not.
fn starter_standing(
    entry: &Prepared<'_>,
    candidates: &CandidateRegistry,
    account: &PlanAccount,
    started: &BTreeSet<String>,
    now: i64,
) -> Option<String> {
    let candidate = &entry.draft.candidate_id;
    let Some(record) = candidates.get(candidate) else {
        return Some("the registry holds no such candidate".to_owned());
    };
    if !record.is_open() {
        return Some("the candidate is closed".to_owned());
    }
    if record.scenario() != Some(&entry.draft.scenario) {
        return Some("the candidate carries another scenario".to_owned());
    }
    if !matches!(record.entry(), Some(EntryState::Watch | EntryState::Armed)) {
        return Some(format!(
            "the entry is {}",
            record.entry().map_or("absent", EntryState::code)
        ));
    }
    if now < record.floor_ns() {
        return Some(format!(
            "the record's floor {} is after {now}",
            record.floor_ns()
        ));
    }
    if now >= entry.draft.scenario.coordinates().expiry_at_ns() {
        return Some("the scenario expired".to_owned());
    }
    if started.contains(candidate.as_str()) {
        return Some("the candidate has had its starter".to_owned());
    }
    if account.registered_intents.contains(&entry.intent_id) {
        return Some(format!("{} is registered already", entry.intent_id));
    }
    None
}

/// Gates 4 and 5 for a starter (`plan_starters` doc): the starter's request,
/// with its lot's plan.
#[allow(clippy::too_many_arguments)]
fn size_starter(
    entry: &Prepared<'_>,
    starter: &StarterDraft,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    (budget, role): (RiskBudget, role::Role),
) -> Result<Result<StarterSized, Refusal>, PlanError> {
    // STR-32 §0-2: the playbook grade's risk step, as [`size`]; §0-3: no
    // entry under the threshold. FLOW-1018 §1-4: a starter splits its pair's entry (a T2
    // breakout, a breakout package's) — its type is the pair's.
    let card = entry.card.as_ref();
    // FIX-1025 C2: the starter is admitted at the same grades as any entry (the gate sees no
    // starter's card, `gate.rs` `decide`), its playbook ungraded refused alike.
    if let Some((_, refusal)) = below_threshold(entry, card, &input.policy.entry_grades) {
        return Ok(Err(refusal));
    }
    let setup_type = SetupType::of(entry.setup.as_ref());
    let sized = size_starter_tiered(
        entry,
        starter,
        usable,
        input,
        base,
        stop,
        budget.with_role(budget.entry_ppm(setup_type, card), role),
    )?;
    Ok(sized.map(|mut result| {
        if let Some(card) = card {
            card_record(card, &mut result.sized.evidence);
            profile_record(entry, card, &mut result.sized.evidence);
        }
        starter_record(starter, &mut result.sized.evidence);
        budget.record(setup_type, role, &mut result.sized.evidence);
        result
    }))
}

/// `score_rule_<yyyymmdd>_<rev>` of a score rule spelled `playbook_score.<yyyy-mm-dd>.<rev>`
/// (`score::SCORE_RULE`); `None` for another spelling.
fn score_rule_label(rule: &str) -> Option<String> {
    let rest = rule.strip_prefix("playbook_score.")?;
    let (date, rev) = rest.rsplit_once('.')?;
    let digits: String = date.chars().filter(|c| *c != '-').collect();
    (digits.len() == 8
        && digits.chars().all(|c| c.is_ascii_digit())
        && !rev.is_empty()
        && rev.chars().all(|c| c.is_ascii_digit()))
    .then(|| format!("score_rule_{digits}_{rev}"))
}

/// Decision h (정민님 2026-10-13): the starter's §3-3 grade and source, recorded on its
/// `CAPITAL_DECISION` — `starter_grade_<a|b|c|unknown>` and
/// `starter_source_<eligible|ineligible|unknown>`, each 1 — so Shadow can tally the starters
/// the old AND chain would have refused; neither gates.
fn starter_record(starter: &StarterDraft, evidence: &mut Vec<(Cow<'static, str>, i128, u8)>) {
    let grade = match starter.grade {
        Some(StarterGrade::A) => "starter_grade_a",
        Some(StarterGrade::B) => "starter_grade_b",
        Some(StarterGrade::C) => "starter_grade_c",
        None => "starter_grade_unknown",
    };
    let source = match starter.source_eligible {
        Some(true) => "starter_source_eligible",
        Some(false) => "starter_source_ineligible",
        None => "starter_source_unknown",
    };
    evidence.push((grade.into(), 1, 0));
    evidence.push((source.into(), 1, 0));
}

/// [`size_starter`] at the tiered risk.
fn size_starter_tiered(
    entry: &Prepared<'_>,
    starter: &StarterDraft,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    risk_ppm: u32,
) -> Result<Result<StarterSized, Refusal>, PlanError> {
    if let Some(x_model) = usable.x_model {
        return size_starter_x(entry, starter, usable, input, base, stop, risk_ppm, x_model);
    }
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Size, reason, condition)))
    };
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let market = input.account.account.market();
    let coordinates = entry.draft.scenario.coordinates();
    let trigger = coordinates.entry();
    let limit = match facts.quote {
        Some(quote) => quote.ask(),
        None => match round_to_market_tick(market, starter.price, RoundMode::Nearest) {
            Ok(limit) => limit,
            Err(error) => {
                return refuse(
                    NoTradeReason::SafetyDeny,
                    format!(
                        "the starter price {} is off the tick grid: {error}",
                        starter.price.raw()
                    ),
                );
            }
        },
    };
    if limit.scale() != trigger.scale() || limit.raw() >= trigger.raw() {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "ALREADY_CROSSED_ANCHOR: the starter limit {} is not below the trigger {}",
                limit.raw(),
                trigger.raw()
            ),
        );
    }
    if limit.raw() <= stop.raw() {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "the starter limit {} is not above stop {}",
                limit.raw(),
                stop.raw()
            ),
        );
    }
    let limit_raw = i128::from(limit.raw());
    let stop_raw = i128::from(stop.raw());
    let risk = limit_raw - stop_raw;
    if risk * BP > i128::from(MAX_STOP_WIDTH_BP) * limit_raw {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "STOP_TOO_WIDE: stop {} is {risk} below the starter limit {}, wider than \
                 {MAX_STOP_WIDTH_BP} bp of it (STRATEGY.md §6)",
                stop.raw(),
                limit.raw()
            ),
        );
    }
    let mut context = context_axes(facts)?;
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let reward = i128::from(target.raw()) - limit_raw;
            // The §5-1 floor is a record (정민님 2026-10-13 03:0x).
            if 2 * reward < 3 * risk {
                context.evidence.push((RR_BELOW_FLOOR.into(), 1, 0));
            }
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    let final_mult = recorded_mult(&context, rr_ppm);
    let base = i128::from(base);
    let budget = risk_budget(base, i128::from(risk_ppm));
    let mut planned = budget / risk;
    if planned < 1 {
        return refuse(
            NoTradeReason::CapitalDeny,
            format!("1R {budget} / risk {risk} per share is below one share"),
        );
    }
    spread_record(facts.quote, &mut context.evidence);
    let adv_cap = facts
        .adv_turnover
        .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP);
    let adv_cap_qty = match adv_cap {
        None => None,
        Some(cap) => {
            planned = planned.min(cap / limit_raw);
            if planned < 1 {
                return refuse_liquidity(
                    NoTradeReason::LiquidityDeny,
                    format!(
                        "{ADV_PARTICIPATION_BP} bp of ADV is {cap}, below one share at {}",
                        limit.raw()
                    ),
                );
            }
            Some(i64::try_from(cap / limit_raw).map_err(internal)?)
        }
    };
    let cap = base * i128::from(input.policy.limits.per_instrument_ppm()) / PPM;
    planned = planned.min(cap / limit_raw);
    if planned < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {cap} is below one share at {}",
                limit.raw()
            ),
        );
    }
    let ladder = match plan_starter_ladder(&StarterLadderInput {
        market,
        starter_limit: limit,
        stop,
        planned_qty: i64::try_from(planned).map_err(internal)?,
        supports_below: &starter.supports_below,
        atr: starter.atr,
        impulse: None,
        geometry: LadderGeometry::V1,
    }) {
        Ok(ladder) => ladder,
        Err(refusal) => {
            // With no supports, why there are none (`StarterDraft::supports_absent`).
            let absent = if starter.supports_below.is_empty() {
                format!(
                    " ({})",
                    starter.supports_absent.unwrap_or(SUPPORTS_UNSTATED)
                )
            } else {
                String::new()
            };
            return refuse(
                NoTradeReason::SafetyDeny,
                format!(
                    "{}: no starter ladder on the supports below {}{absent}",
                    refusal.code(),
                    limit.raw()
                ),
            );
        }
    };
    let qty = i128::from(ladder.starter_qty);
    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };

    // The main entry: the trigger's chase limit, for what the starter left of
    // 1R, inside the notional the starter and every leg leave of the cap.
    let mut rungs = Vec::with_capacity(1 + ladder.legs.len());
    let mut conditional_claim: i128 = 0;
    let legs_notional: i128 = ladder
        .legs
        .iter()
        .map(|leg| i128::from(leg.qty) * i128::from(leg.price.raw()))
        .sum();
    // The main rung chases as the draft would (module doc, "Setup entries").
    let rule = entry.limit_rule(facts.family);
    if let Ok(main_limit) = chase_limit(trigger, rule.cap_bp(), market, facts.upper_limit()) {
        let main_raw = i128::from(main_limit.raw());
        let width_ok = (main_raw - stop_raw) * BP <= i128::from(MAX_STOP_WIDTH_BP) * main_raw;
        let room = cap - qty * limit_raw - legs_notional;
        let mut main_qty = main_leg_qty(budget, qty * risk, main_raw, stop_raw, room);
        if let Some(adv) = adv_cap {
            main_qty = main_qty.min(i64::try_from(adv / main_raw).unwrap_or(i64::MAX));
        }
        if width_ok && main_raw > limit_raw && main_qty >= 1 {
            conditional_claim += i128::from(main_qty) * main_raw;
            rungs.push(PlannedRung {
                id: "main".to_owned(),
                kind: RungKind::Main,
                price: main_limit,
                qty: Qty::new(main_qty, 0).map_err(internal)?,
            });
        }
    }
    for (position, leg) in ladder.legs.iter().enumerate() {
        conditional_claim += i128::from(leg.qty) * i128::from(leg.price.raw());
        rungs.push(PlannedRung {
            id: format!("leg{}", position + 2),
            kind: RungKind::Ladder,
            price: leg.price,
            qty: Qty::new(leg.qty, 0).map_err(internal)?,
        });
    }
    let notional = qty * limit_raw;
    let fee_budget = money(fee_budget(notional, qty, &input.policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    let planned_tranches = u8::try_from(1 + ladder.legs.len()).map_err(internal)?;
    Ok(Ok(StarterSized {
        sized: Sized {
            qty: i64::try_from(qty).map_err(internal)?,
            limit,
            sector,
            budget_1r: i64::try_from(budget).map_err(internal)?,
            final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
            axes: context.numbers,
            evidence: context.evidence,
            requested: money(notional + i128::from(fee_budget.raw()))?,
            exposure: money(notional)?,
            loss: money(qty * risk)?,
            fee_budget,
            adv_cap_qty,
            // The gate stamps the replay's exemptions its row took (`gate::decide`).
            designation_unobserved: false,
            initial_stop: None,
            ladder: None,
            rank_above: None,
        },
        starter: StarterPlan {
            budget_1r: money(budget)?,
            rungs,
            origin: LadderOrigin::Starter,
        },
        conditional_claim,
        planned_tranches,
        x_numbers: Vec::new(),
    }))
}

/// The width cap a draft's gate 4 holds it to (정민님 §19 ⑥): a breakout-family playbook's
/// (PB-BRK, PB-BRK-PB, PB-MOM) under the playbook factory is the factory's breakout cap
/// (`BREAKOUT_STOP_WIDTH_CAP_PPM`, 12 %) — that factory let a width over the package's cap
/// through only with `X` inside the breakout structure (its structure ATR is the scenario's
/// stop ATR), so the two agree. A V1 scenario was never held to that test, so its draft —
/// whatever its playbook — and every other draft keep the package's cap.
fn draft_x_model(entry: &Prepared<'_>, x_model: XModel) -> XModel {
    match entry.playbook() {
        Some(Playbook::Brk | Playbook::BrkPb | Playbook::Mom) if x_model.playbook_factory => {
            XModel {
                cap_ppm: x_model
                    .cap_ppm
                    .max(stock_strategy::lifecycle::BREAKOUT_STOP_WIDTH_CAP_PPM),
                ..x_model
            }
        }
        _ => x_model,
    }
}

/// §4-1 width (`STRATEGY.md` §4-1 "손절 폭 상한"): the anchor's distance to `H` wider than the
/// package's cap of the anchor — `(anchor − H) × 10⁶ > cap_ppm × anchor`, exact. 정민님 2026-11-03
/// ("다 권장대로"): no refusal (`STOP_TOO_WIDE` before) — `H` stays the protective stop, the draft
/// is sized on its budget alone (no haircut), and the capital link records [`STOP_OVER_CAP`] = 1,
/// the width (`stop_width_ppm`) and the cap (`stop_width_cap_ppm`), ppm of the anchor. `None` =
/// within it.
fn x_width_over(
    anchor: Price,
    hard_stop: Price,
    x_model: XModel,
) -> Option<[(Cow<'static, str>, i128, u8); 3]> {
    let anchor_raw = i128::from(anchor.raw());
    let width = anchor_raw - i128::from(hard_stop.raw());
    (anchor_raw > 0 && width * PPM > i128::from(x_model.cap_ppm) * anchor_raw).then(|| {
        [
            (Cow::Borrowed(STOP_OVER_CAP), 1, 0),
            (Cow::Borrowed("stop_width_ppm"), width * PPM / anchor_raw, 6),
            (
                Cow::Borrowed("stop_width_cap_ppm"),
                i128::from(x_model.cap_ppm),
                6,
            ),
        ]
    })
}

/// [`size_starter`] for a `SWING_PM_V3` package (`STRATEGY.md` §4-1, module
/// doc "§4-1 invalidation model"): the starter, the main entry and the legs
/// strictly between `X` and the anchor, every tranche sized at the planned
/// average with all of them filled (`plan_invalidation_ladder`); no placeable
/// leg makes the plan a third now and two thirds at the trigger (§4-1, STR-27
/// ⑥). The width is `anchor − H` under the
/// package's cap; reward/risk has no floor — with a target it scales by the
/// planned average (`(target − avg) / (avg − H)` under 3 → ×0.5), without one
/// it is 1.0.
#[allow(clippy::too_many_arguments)]
fn size_starter_x(
    entry: &Prepared<'_>,
    starter: &StarterDraft,
    usable: &Usable<'_>,
    input: &PlanInput<'_>,
    base: i64,
    stop: Price,
    risk_ppm: u32,
    x_model: XModel,
) -> Result<Result<StarterSized, Refusal>, PlanError> {
    let refuse = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Size, reason, condition)))
    };
    let refuse_liquidity = |reason: NoTradeReason, condition: String| {
        Ok(Err(entry.refusal(Gate::Liquidity, reason, condition)))
    };
    let facts = usable.facts;
    let market = input.account.account.market();
    let coordinates = entry.draft.scenario.coordinates();
    let trigger = coordinates.entry();
    let limit = match facts.quote {
        Some(quote) => quote.ask(),
        None => match round_to_market_tick(market, starter.price, RoundMode::Nearest) {
            Ok(limit) => limit,
            Err(error) => {
                return refuse(
                    NoTradeReason::SafetyDeny,
                    format!(
                        "the starter price {} is off the tick grid: {error}",
                        starter.price.raw()
                    ),
                );
            }
        },
    };
    if limit.scale() != trigger.scale() || limit.raw() >= trigger.raw() {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "ALREADY_CROSSED_ANCHOR: the starter limit {} is not below the trigger {}",
                limit.raw(),
                trigger.raw()
            ),
        );
    }
    let Some(x) = coordinates.structure_floor() else {
        return refuse(
            NoTradeReason::SafetyDeny,
            "NO_INVALIDATION_LINE: an X-model scenario states its X (STRATEGY.md §4-1)".to_owned(),
        );
    };
    // The initial-stop floor (정민님 2026-10-22) under the starter's own limit — the price the
    // lot is bought at first — held to the package's cap, which is the trigger's: the lowest `H`
    // the cap admits, `trigger × (1 − cap)`, as a share of the limit. A floor the cap would still
    // refuse keeps the structure stop (the floor never turns a plan into a refusal).
    let structure = stop;
    let trigger_raw = i128::from(trigger.raw());
    let limit_raw = i128::from(limit.raw());
    let lowest =
        trigger_raw - trigger_raw * i128::from(draft_x_model(entry, x_model).cap_ppm) / PPM;
    let limit_cap = (x.raw() < limit.raw() && limit_raw > lowest && limit_raw > 0)
        .then(|| u32::try_from((limit_raw - lowest) * PPM / limit_raw).ok())
        .flatten();
    let floor = limit_cap
        .and_then(|cap_ppm| plan_stop(entry, market, limit, structure, cap_ppm))
        .filter(|floor| x_width_over(trigger, floor.stop, draft_x_model(entry, x_model)).is_none());
    let stop = floor.map_or(structure, |floor| floor.stop);
    if !(stop.raw() < x.raw() && x.raw() < limit.raw()) {
        return refuse(
            NoTradeReason::SafetyDeny,
            format!(
                "INSIDE_INVALIDATION: the starter limit {} is not above X {} over H {} \
                 (STRATEGY.md §4-1 H < X < leg < anchor)",
                limit.raw(),
                x.raw(),
                stop.raw()
            ),
        );
    }
    // Over the cap: recorded, sized on the risk budget alone (정민님 2026-11-03).
    let over_cap = x_width_over(trigger, stop, draft_x_model(entry, x_model));
    let limit_raw = i128::from(limit.raw());
    let context = context_axes(facts)?;
    let base = i128::from(base);
    // Decision h: the budget is the 1R alone; the chain is recorded.
    let budget = risk_budget(base, i128::from(risk_ppm));
    let cap = base * i128::from(input.policy.limits.per_instrument_ppm()) / PPM;
    if cap / limit_raw < 1 {
        return refuse_liquidity(
            NoTradeReason::CapitalDeny,
            format!(
                "the notional cap {cap} is below one share at {}",
                limit.raw()
            ),
        );
    }
    let adv_cap = facts
        .adv_turnover
        .map(|adv| i128::from(adv.raw()) * i128::from(ADV_PARTICIPATION_BP) / BP);
    if let Some(order_cap) = adv_cap
        && order_cap / limit_raw < 1
    {
        return refuse_liquidity(
            NoTradeReason::LiquidityDeny,
            format!(
                "{ADV_PARTICIPATION_BP} bp of ADV is {order_cap}, below one share at {}",
                limit.raw()
            ),
        );
    }
    let rule = entry.limit_rule(facts.family);
    let main_limit = chase_limit(trigger, rule.cap_bp(), market, facts.upper_limit())
        .ok()
        .filter(|main| main.scale() == limit.scale() && main.raw() > limit.raw());
    let ladder_at = |budget: i128| {
        plan_invalidation_ladder(&InvalidationLadderInput {
            market,
            starter_limit: limit,
            main_limit,
            invalidation: x,
            hard_stop: stop,
            budget_1r: budget,
            notional_cap: cap,
            order_cap: adv_cap,
            supports_below: &starter.supports_below,
            atr: starter.atr,
            geometry: x_model.geometry,
        })
    };
    let refused_ladder = |refusal: stock_strategy::swing_ladder::LadderRefusal, budget: i128| {
        let reason = match refusal {
            stock_strategy::swing_ladder::LadderRefusal::NoShares => NoTradeReason::CapitalDeny,
            _ => NoTradeReason::SafetyDeny,
        };
        Ok(Err(entry.refusal(
            Gate::Size,
            reason,
            format!(
                "{}: no §4-1 plan for 1R {budget} at the starter {} over H {}",
                refusal.code(),
                limit.raw(),
                stop.raw()
            ),
        )))
    };
    let ladder = match ladder_at(budget) {
        Ok(ladder) => ladder,
        Err(refusal) => return refused_ladder(refusal, budget),
    };
    // Reward/risk on the planned average: recorded in `final_mult` only.
    let rr_ppm = match coordinates.target() {
        None => PPM,
        Some(target) => {
            let qty = i128::from(ladder.planned_qty);
            let average = ladder.planned_notional / qty;
            let reward = i128::from(target.raw()) - average;
            let risk = average - i128::from(stop.raw());
            if reward < 3 * risk { RR_HALF_PPM } else { PPM }
        }
    };
    let final_mult = recorded_mult(&context, rr_ppm);
    let mut context = context;
    context.evidence.extend(over_cap.into_iter().flatten());
    spread_record(facts.quote, &mut context.evidence);
    let qty = i128::from(ladder.starter_qty);
    let scale = input.account.snapshot.scale();
    let money = |raw: i128| -> Result<Money, PlanError> {
        Money::new(i64::try_from(raw).map_err(internal)?, scale).map_err(internal)
    };
    let mut rungs = Vec::with_capacity(1 + ladder.legs.len());
    let mut conditional_claim: i128 = 0;
    if let Some(main) = ladder.main {
        conditional_claim += i128::from(main.qty) * i128::from(main.price.raw());
        rungs.push(PlannedRung {
            id: "main".to_owned(),
            kind: RungKind::Main,
            price: main.price,
            qty: Qty::new(main.qty, 0).map_err(internal)?,
        });
    }
    for (position, leg) in ladder.legs.iter().enumerate() {
        conditional_claim += i128::from(leg.qty) * i128::from(leg.price.raw());
        rungs.push(PlannedRung {
            id: format!("leg{}", position + 2),
            kind: RungKind::Ladder,
            price: leg.price,
            qty: Qty::new(leg.qty, 0).map_err(internal)?,
        });
    }
    let notional = qty * limit_raw;
    let fee_budget = money(fee_budget(notional, qty, &input.policy.fees))?;
    let sector = match &facts.sector {
        Some(sector) => sector.clone(),
        None => SectorId::new(UNCLASSIFIED_SECTOR).map_err(internal)?,
    };
    let planned_tranches = u8::try_from(1 + ladder.legs.len()).map_err(internal)?;
    let mut made = StarterSized {
        sized: Sized {
            qty: i64::try_from(qty).map_err(internal)?,
            limit,
            sector,
            budget_1r: i64::try_from(budget).map_err(internal)?,
            final_mult_ppm: i64::try_from(final_mult).map_err(internal)?,
            axes: context.numbers,
            evidence: context.evidence,
            requested: money(notional + i128::from(fee_budget.raw()))?,
            exposure: money(notional)?,
            loss: money(qty * (limit_raw - i128::from(stop.raw())))?,
            fee_budget,
            adv_cap_qty: adv_cap
                .map(|order_cap| i64::try_from(order_cap / limit_raw).map_err(internal))
                .transpose()?,
            // The gate stamps the replay's exemptions its row took (`gate::decide`).
            designation_unobserved: false,
            initial_stop: None,
            ladder: None,
            rank_above: None,
        },
        starter: StarterPlan {
            budget_1r: money(budget)?,
            rungs,
            origin: LadderOrigin::Starter,
        },
        conditional_claim,
        planned_tranches,
        x_numbers: vec![
            ("x_line", i128::from(x.raw())),
            ("planned_qty", i128::from(ladder.planned_qty)),
            ("planned_notional", ladder.planned_notional),
            ("planned_risk", ladder.planned_risk),
        ],
    };
    made.sized = with_plan_stop(made.sized, structure, floor);
    Ok(Ok(made))
}

/// One arbitrated batch, as a refused request is judged against it.
struct Contest<'a> {
    /// The arbitrated requests' drafts, in the allocation's order.
    entries: &'a [&'a Prepared<'a>],
    requests: &'a [ArbitrationRequest],
    allocation: &'a Allocation,
    snapshot: &'a AccountSnapshot,
    limits: &'a ConcentrationLimits,
}

impl Contest<'_> {
    /// The candidate that took what request `index` was refused, when the
    /// request alone on the same snapshot would have been granted: the latest
    /// earlier grant on the axis `denial` names — any grant for cash and
    /// pending exposure, the same instrument or sector for those. `None` when
    /// the request is refused alone as well.
    fn competitor(
        &self,
        index: usize,
        denial: DenialReason,
    ) -> Result<Option<CandidateId>, PlanError> {
        let refused = &self.requests[index];
        let alone = arbitrate(self.snapshot, std::slice::from_ref(refused), self.limits)
            .map_err(internal)?;
        if !alone.grants().iter().all(|grant| grant.is_granted()) {
            return Ok(None);
        }
        let shares_axis = |other: &ArbitrationRequest| match denial {
            DenialReason::InsufficientCash | DenialReason::PendingExposureLimit => true,
            DenialReason::InstrumentConcentration => other.instrument() == refused.instrument(),
            DenialReason::SectorConcentration => other.sector() == refused.sector(),
        };
        let earlier = self.allocation.grants()[..index]
            .iter()
            .zip(&self.requests[..index])
            .rev()
            .find(|(grant, other)| grant.is_granted() && shares_axis(other))
            .map(|(grant, _)| grant.request_id().as_str())
            .ok_or_else(|| {
                internal("granted alone and refused in the batch with no earlier grant")
            })?;
        self.entries
            .iter()
            .find(|entry| entry.intent_id == earlier)
            .map(|entry| Some(entry.draft.candidate_id.clone()))
            .ok_or_else(|| internal("a grant without its draft"))
    }
}

/// The `CAPITAL_DECISION` link of one arbitrated request; a setup draft's
/// capital-order numbers (`setup_numbers`) close it.
fn capital_link(
    entry: &Prepared<'_>,
    sized: &Sized,
    granted: Money,
    setup: Vec<NumericObservation>,
    cursor: &mut u64,
) -> Result<TapeLink, PlanError> {
    let money_scale = sized.requested.scale();
    let mut numbers = vec![
        number("qty", i128::from(sized.qty), 0)?,
        number("limit", i128::from(sized.limit.raw()), sized.limit.scale())?,
        number("requested", i128::from(sized.requested.raw()), money_scale)?,
        number("granted", i128::from(granted.raw()), granted.scale())?,
        number("budget_1r", i128::from(sized.budget_1r), money_scale)?,
        number("final_mult", i128::from(sized.final_mult_ppm), 6)?,
    ];
    for (label, ppm) in &sized.axes {
        numbers.push(number(label, *ppm, 6)?);
    }
    numbers.push(match sized.adv_cap_qty {
        Some(cap) => number("adv_cap_qty", i128::from(cap), 0)?,
        None => number("adv_absent", 1, 0)?,
    });
    if sized.designation_unobserved {
        numbers.push(number("designation_unobserved", 1, 0)?);
    }
    for (label, raw, scale) in &sized.evidence {
        numbers.push(number(label, *raw, *scale)?);
    }
    numbers.extend(setup);
    // The scan's notes of the decision (STR-31 v1.15-b: a T4 fire's
    // `setup_press` / `setup_hold_unjudged`).
    for (label, raw) in &entry.draft.notes {
        numbers.push(number(label, *raw, 0)?);
    }
    link(
        entry,
        StepKind::CapitalDecision,
        &entry.capital_id,
        EventPayloadKind::Scenario,
        numbers,
        &entry.entry_link,
        cursor,
    )
}

/// The plan of one granted request and its `ORDER_INTENT` link under
/// `capital_link_id`. The plan must form an order (gate 7): a refusal here is
/// a defect of the gates before it. Its book is the account's ([`automatic_book`]).
fn entry_plan(
    entry: &Prepared<'_>,
    sized: &Sized,
    account: &PlanAccount,
    mode: ExecutionMode,
    capital_link_id: &str,
    cursor: &mut u64,
) -> Result<(ExecutionPlan, TapeLink), PlanError> {
    let order = link(
        entry,
        StepKind::OrderIntent,
        &entry.intent_id,
        EventPayloadKind::Execution,
        vec![
            number("qty", i128::from(sized.qty), 0)?,
            number("limit", i128::from(sized.limit.raw()), sized.limit.scale())?,
            number(
                "fee_budget",
                i128::from(sized.fee_budget.raw()),
                sized.fee_budget.scale(),
            )?,
        ],
        capital_link_id,
        cursor,
    )?;
    let pin = &entry.draft.pin;
    let intent = StrategyIntent::new(
        IntentId::new(entry.intent_id.clone()).map_err(internal)?,
        StrategyId::new(pin.management_owner_strategy()).map_err(internal)?,
        pin.clone(),
        Some(LotId::new(entry.lot_id.clone()).map_err(internal)?),
        account.account.clone(),
        entry.instrument.clone(),
        Side::Buy,
        Qty::new(sized.qty, 0).map_err(internal)?,
        Some(sized.limit),
        order.item.ordering().clone(),
    )
    .map_err(internal)?
    .with_provenance(ActionProvenance {
        book: automatic_book(mode),
        actor: ActionActor::Auto,
    });
    let plan = ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: account.snapshot.snapshot_revision(),
        expected_position_revision: 0,
        purpose: Purpose::Add,
        tif: TimeInForce::Day,
        reservation_price: sized.limit,
        fee_budget: sized.fee_budget,
        decision: entry.draft.decision.clone(),
        price_band: entry
            .usable
            .as_ref()
            .ok()
            .and_then(|usable| usable.facts.price_band.ok()),
        session: Default::default(),
    };
    plan.order()
        .map_err(|error| internal(format!("{} forms no order: {error}", entry.intent_id)))?;
    Ok((plan, order))
}

/// One planner link under `parent`, keyed by the next sequence value.
fn link(
    entry: &Prepared<'_>,
    kind: StepKind,
    id: &str,
    payload: EventPayloadKind,
    numbers: Vec<NumericObservation>,
    parent: &str,
    cursor: &mut u64,
) -> Result<TapeLink, PlanError> {
    *cursor = cursor.checked_add(1).ok_or(PlanError::SeqExhausted)?;
    let ordering = OrderingKey {
        engine_delivery_seq: *cursor,
        priority_class: payload.priority_class().as_u8(),
        source_seq: entry.entry_key.source_seq,
        stable_id: id.to_string(),
    };
    let item =
        StepItem::new(kind, id, entry.fingerprint.clone(), ordering, numbers).map_err(internal)?;
    Ok(TapeLink::new(Some(parent.to_string()), Vec::new(), item))
}

fn number(label: &str, raw: i128, scale: u8) -> Result<NumericObservation, PlanError> {
    NumericObservation::new(label, raw, scale).map_err(internal)
}

/// The draft of every row of `entry`, its class axes empty.
fn row_draft(
    entry: &Prepared<'_>,
    at: Pit4,
    counterfactual: Counterfactual,
    reasons: Vec<NoTradeReason>,
    data_quality: Quality,
    evidence_refs: Vec<String>,
) -> NoTradeRecordDraft {
    NoTradeRecordDraft {
        candidate_id: entry.draft.candidate_id.clone(),
        instrument_id: entry.instrument.clone(),
        decided_at: at,
        counterfactual,
        reasons,
        evidence_refs,
        data_quality,
        strategy_package: entry.pin.clone(),
        missing_condition: None,
        capital_denial: None,
        competing_opportunity: None,
        order_ref: None,
    }
}

/// The `POLICY_COUNTERFACTUAL` row of a refusal before arbitration.
fn policy_row(
    entry: &Prepared<'_>,
    at: Pit4,
    refusal: &Refusal,
    evidence: Vec<String>,
) -> Result<NoTradeRecord, PlanError> {
    let mut reasons = vec![refusal.reason];
    if refusal.competing.is_some() && refusal.reason != NoTradeReason::CompetingOpportunity {
        reasons.push(NoTradeReason::CompetingOpportunity);
    }
    let mut draft = row_draft(
        entry,
        at,
        Counterfactual::Policy,
        reasons,
        refusal.quality,
        evidence,
    );
    draft.missing_condition = Some(refusal.condition.clone());
    draft.competing_opportunity = refusal.competing.as_deref().cloned();
    NoTradeRecord::new(draft).map_err(internal)
}

/// The `CAPITAL_COUNTERFACTUAL` row of an arbitration refusal, and the reason
/// the trigger is released with: `COMPETING_OPPORTUNITY` when another
/// candidate took the capital, else `CAPITAL_DENY`.
fn capital_row(
    entry: &Prepared<'_>,
    at: Pit4,
    sized: &Sized,
    denial: DenialReason,
    competing: Option<CandidateId>,
    evidence: Vec<String>,
) -> Result<(NoTradeRecord, NoTradeReason), PlanError> {
    let mut reasons = vec![NoTradeReason::CapitalDeny];
    if competing.is_some() {
        reasons.push(NoTradeReason::CompetingOpportunity);
    }
    let reason = reasons[reasons.len() - 1];
    let mut draft = row_draft(
        entry,
        at,
        Counterfactual::Capital,
        reasons,
        entry.quality,
        evidence,
    );
    draft.capital_denial = Some(
        CapitalDenial::new(
            denial.code(),
            sized.requested,
            Money::new(0, sized.requested.scale()).map_err(internal)?,
        )
        .map_err(internal)?,
    );
    draft.competing_opportunity = competing;
    Ok((NoTradeRecord::new(draft).map_err(internal)?, reason))
}

/// A refused draft: its row, and the move back to `WATCH` with `reason` and
/// the marker its row names, if one does.
fn release(
    batch: &mut PlanBatch,
    entry: &Prepared<'_>,
    row: NoTradeRecord,
    (reason, marker): (NoTradeReason, Option<String>),
) {
    batch.no_trades.push(row);
    batch.directives.push(CandidateDirective::ReleaseTrigger {
        candidate: entry.draft.candidate_id.clone(),
        reason,
        marker,
    });
}
