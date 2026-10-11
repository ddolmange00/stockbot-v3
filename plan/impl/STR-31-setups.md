# STR-31 — 셋업 카탈로그 → 러너·데스크 계약 v1 (2026-10-11 동결)

> 정민님 결정 2026-10-11(`docs/research/2026-10-05-owner-decisions.md` 맨 위 절, 커밋 91ac5e6a·f2d632d0): 카탈로그 22종 + 하락추세 지지선 분할 매수(D3)를 러너 발굴·셋업별 시나리오·진입 방식·데스크 차트에 **전부** 연결한 뒤 Shadow·모의 기동 · 새 셋업 패키지는 Shadow 와 모의(대회 계좌) 모두 바로 매매(live 는 이 결정 밖) · 자본 = 측정 기대값 순 + 셋업별 동시 보유 상한(측정 전엔 사전 순서).
> 이 문서는 병렬 작업자(WP-A~F)가 충돌 없이 구현할 **동결 계약**이다. 작성 = 아키텍트 조사(리드 97 위임, 읽기 전용 코드 대조) → 리드 검토·서명. **U** = 미확인. 바꿀 때는 리드 승인 후 이 문서를 먼저 고친다.
> 리드 서명(2026-10-11): ① §4 사다리 = 균등 3분할(정본 STRATEGY.md:303 '수량 비증가' 때문에 README 30/30/40 대신 — 정민님께 보고) ② §5 의 `plan.rs:42`(IN-0035) 도착 순 → 같은 틱 안 자본 순위 정렬 변경 승인(정민님 '측정 기대값 순' 결정의 집행) ③ V4 불타기(손절 ≥ 평단일 때만 추가)는 S09 포함 전 패키지 유지(정민님 §2-1 '크게 먹는다'; 손실 쪽 추가가 아님).

All paths are under `C:\Users\ddolm\orca\stockbot-v3\`; **U** marks anything unverified.

## 0. Scope

- **Runner pairs:** 33 — the 32 existing `SETUP_TIMINGS` pairs (`rust/stock-data/src/screen/setups.rs:152-185`) plus `D3_DOWNTREND_SUPPORT_LADDER` with timing T4.
- **C5:** leaves `OBSERVE_ONLY` (`setups.rs:147`) — 정민님 decided "all".
- **A10:** stays a filter tag (no X; §4-1 forbids a scenario without X).
- **S04 1.4.0:** file, fingerprint and scope `D1_BREAKOUT` untouched. Proposal: it moves to NO_NEW when 1.5.0 is activated (a deploy decision).
- **D3 definition (WP-A owns it):** downtrend = SMA50 < SMA200 and close < SMA200 (mirror of `uptrend`, `setups.rs:354`); support = nearest support zone in state `Active` with `touches ≥ 2` and close ∈ [lo, hi + 0.5 ATR] (C4's proximity rule, `:656`); E = zone top, X = zone bottom; archetype `Support`, playbook `S09`, timing `LimitAtLine`. (c2's preregistration appendix A `D3_DOWNTREND_SUPPORT_LADDER` is the research definition; WP-A reconciles the two and records any difference before rule `.3` is frozen.)

## 1. Fact `STRUCTURE.SETUPS`

- **Producer:** `composition/derive.rs`, next to `BREAKOUT` (`:1403-1421`). At each completed D1 bar on the same `daily_lane` (the runner's `PriceBasisBook`, the DAT-13 view, bars after the last cut) it calls `setups::scan(lane, days)` (`days` = bars' local dates as Date32). Publishes once the lane holds 260 bars (`stock-analysis/src/scan_setups.rs:44`), reads at most 310 (`:48`).
- **Registration:** add to `DERIVED_CAPABILITIES` (`derive.rs:283`, becomes `[&str; 6]`); `add("STRUCTURE.SETUPS", None, Required, None)` at `registry/capability.rs:390`; deploy routes follow (`deploy.rs:654`).
- **Clocks:** as `BREAKOUT` — availability = max of input clocks, quality = the bars' quality.
- **Keys per instrument:** flag `setups_judged`; value `setups_as_of` (YYYYMMDD, scale 0).
- **Keys per candidate-shaped pair** `<id>` = `fact_id(setup, timing)` (`setups.rs:189`, e.g. `a2_box_breakout_t2`): `<id>__entry`, `<id>__invalidation` (price units on the lane's basis via `fixed_from_stat`, ≤ 6 decimals, `derive.rs:2160,367`; tick rounding is the factory's job), `<id>__detected_at_ns` (scale 0), flags `<id>__fired`, `<id>__bucket_ready`, `<id>__proximity_ok`.
- **Which pairs are written:** only candidate-shaped ones (READY ∧ within 0.5 ATR ∧ not observe-only, `candidate_tags.rs:279`). With `setups_judged` true, an unwritten pair = decided "not shaped".
- **`detected_at_ns`** = `session_interval(D1, calendar, day).end_ns` of the judged bar (`derive.rs:2070-2076`). A detection is keyed (instrument, `<id>`, session). Existing planner rules apply unchanged (`discovery.rs:438-482,599-608`): an open candidate blocks new signals; an OBSERVING candidate older than the live detection closes `SUPERSEDED`/`DETECTION_SUPERSEDED`; a pair that stopped holding closes `STRUCTURE_LOST`/`DETECTION_ENDED`. A SCENARIO_READY candidate keeps its frozen E/X (as `setups::track`, `:1103`) until X breaks, TTL ends or it enters. Moving-line setups (EMA, SMA, A9) re-detect daily without disturbing a live scenario — in effect "watch until invalidation" in 5-session epochs.
- **Parity with the lake:** ids and field names = `scan_setup__<id>__<field>` (`stock-analysis/src/setup_facts.rs:55-62`).
- **Continuity gate (v1.3, lead-signed 2026-10-11 on 33's WP-C finding):** the lake judges a window only when [from..=t] is one segment (`scan_setups.rs:370-375`, reason `price_break_or_gap_in_window`; segments split at view cuts and calendar gaps > 20 days, `adjust/view.rs:461`), while the runner's daily lane cuts only at the last view cut and reads ledger-untouched lanes raw. So the runner judges setups only under the lake's rule: if the window is not one segment, publish `setups_judged = false` with code `setups_unjudged = PRICE_BREAK_OR_GAP_IN_WINDOW` and no pairs; discovery treats it as Unknown (open candidates kept, no new signal). Ledger-touched lanes: gap check only (the window is already after the last cut; `is_series_break` on adjusted bars would raise false breaks at ex-dates). Ledger-untouched raw lanes: `series_segments(window, market, 20)`.
- **D1 capacity (v1.3):** `Derivation::new` refuses a D1 capacity below 310 (`SCAN_WINDOW`) when `STRUCTURE.SETUPS` is declared; the builtin registry gives 264, and today only S04's `grade_daily_depth` (KR 445 / US 501) exceeds 310 — by coincidence. WP-D raises the D1 **capacity** (not warmup) to `derive::SETUPS_WINDOW` in `runner.rs` when `STRUCTURE.SETUPS` is derived (the `LADDER_INTRADAY_BARS` pattern). Package `OHLCV.D1` `warmup_bars` stays 260 (310 would make 260–309-bar lanes NOT_READY although the lake judges them).

## 2. Names and packages

- **Structural scope:** `D1_SETUP_<SETUP>_<Tn>` (`<SETUP>` = the `SETUP_TIMINGS` code, e.g. `D1_SETUP_A5_HIGH_TIGHT_FLAG_T3`); `lifecycle.sql:107` accepts it; timing parsed from the suffix.
- **Discovery rules:** `DiscoveryRule` (`registry/policy.rs:354`) gains 8 variants (version 1.0.0), each with `pairs()`, `scope_of(pair)`, `pair_of_scope(scope)`, `entry_archetype()` → `EntryArchetype::{Breakout, Recovery, Pullback}` (replaces the Family-based chase cap for setup packages); horizon DAYS, axis STRUCTURAL, detection D1.

| Package @ version | Rule | Pairs | Wait label | Trigger TF | Chase (not T4) |
|---|---|---|---|---|---|
| S04_SWING_BREAKOUT@1.5.0 | D1_SETUPS_BREAKOUT_V1 | A1, A2, A3 ×4, A4, A5, A6, A7, A9 on T2; A5, A8 on T3 | BREAKOUT_WAIT | M15 | 300 bp |
| S04_SWING_RETEST@1.0.0 (new catalog row) | D1_SETUPS_RETEST_V1 | B1, B2 on T4 | RETEST_WAIT | M15 | — |
| S03S_SWING_PULLBACK_BUY@1.0.0 | D1_SETUPS_PULLBACK_V1 | C2 ×2, C3, C4, D1, D2 on T4; C5 on T5 | SUPPORT_WAIT | M15 | 100 bp |
| S06_SWING_TREND_FOLLOW@1.0.0 | D1_SETUPS_TREND_V1 | C6 on T4; C1 on T5 | SUPPORT_WAIT | M15 | 100 bp |
| S09_VALUE_PULLBACK_BUY@1.0.0 | D1_SETUPS_VALUE_V1 | E3 on T3 and T6; E4 on T6; D3 on T4 | REVERSAL_CONFIRM_WAIT | M15 | 100 bp |
| S10_WYCKOFF_SPRING@1.0.0 | D1_SETUPS_SPRING_V1 | E1, E2 on T3 | REVERSAL_CONFIRM_WAIT | M15 | 150 bp |
| S07_EVENT_GAP_FILL@1.0.0 | D1_SETUPS_GAP_FILL_V1 | F3 on T6 | REVERSAL_CONFIRM_WAIT | M15 | 150 bp |
| S08_EVENT_CONTINUATION@1.0.0 | D1_SETUPS_EVENT_V1 | F1 on T1; F2 on T4 | BREAKOUT_WAIT | M1 | 300 bp |

- **Shared by all 8:** scenario factory `SETUP_SCENARIO_FACTORY_V1`; PM `SWING_PM_V4` with S04 1.4.0's values; exit `STRUCTURE_LADDER_V1`; tranche `SWING_INVALIDATION_LADDER_V1`; loss definition `INVALIDATION_HARD_STOP_V1`; coordinates entry `setup_entry_line`, stop `invalidation_hard_stop`, target `NONE`, expiry `queue_ttl_5_trading_days`; no `eligible_families` (Family v0 knows only the two old detectors); `entry_opportunities` = the `Timing::code()` values of the package's pairs; required data `STRUCTURE.SETUPS`, `OHLCV.D1`/`W1`, the trigger TF (S04 1.5.0 also `SESSION.ACTIVITY`, `STRUCTURE.ZONES`).
- **S04 1.4.0 → 1.5.0:** discovery rule and scopes; factory (X = the setup's own X instead of `resolve_base_low`); no F02 Family gate; new guards (§4); chase cap from the rule; starters only for T2 pairs.

**v1.2 (lead-signed 2026-10-11, c2's WP-F finding):** `anticipatory_observation_tf` must equal `entry.trigger_tf` (`policy_params.rs:93`, `check_observation_tf` `:1411`), and S04 1.4.0's ① pre-emptive exit is M15 × 3 bars. So the trigger TF is **M15 for every package without T1** (S04 1.5.0, RETEST, S03S, S06, S09, S10, S07 — ① stays exactly 1.4.0's M15 × 3, and no whole-universe M1 lane is needed, which was unverified); **S08 (F1 on T1) keeps M1** with ① = M1 × 45 bars (the same 45-minute scale as M15 × 3, derived not tuned). On M15, T4 fires on an M15 close ≤ E × 1.01 and T5 on an M15 high ≥ E; the resting DAY limit at E is unchanged. WP-B: the compile check is "T1 ⇒ M1", and `golden_setup_packages` also compares each package's `pm` fingerprint axis (`fingerprint.rs:174`, "4.0.0+SWING_PM_V4@1.0.0#<sha256>") with `setup_priority.v1.json` (a mismatch drops every row to `priority_row_missing`). WP-D: e2e fixtures use M15 except the T1 test.

### 2-1. B↔C interface (v1.1, lead-signed 2026-10-11 on 33's proposal)

- Pair type = `(&'static str, stock_data::screen::setups::Timing)` — the `SETUP_TIMINGS` element itself, no new type.
- `DiscoveryRule::kind(self) -> DiscoveryKind { Breakout, Setups }`; `discovery.rs` branches on `kind` (not on an empty `detectors()`); `detectors()` returns an empty slice for setup rules.
- `pairs(self) -> &'static [(&'static str, Timing)]` (Breakout = empty) · `scope_of(self, pair) -> Option<String>` (own pair → `"D1_SETUP_<SETUP>_<Tn>"`, else None) · `pair_of_scope(self, &str) -> Option<(&'static str, Timing)>` (own pairs only) · `owns_scope(self, &str) -> bool` (Breakout = equals `D1_BREAKOUT_SCOPE`; Setups = `pair_of_scope` is Some). `structural_scope()` becomes `Option<&'static str>` (Setups = None) so every caller handles the setup case.
- `horizon()` = Days for all; `entry_archetype(self) -> Option<EntryArchetype>`.
- Factory: `ScenarioFactory::of(ir)` returns a new variant `SetupV1` for `SETUP_SCENARIO_FACTORY_V1`; `setup_scenario(ir, candidate: &CandidateRecord, inputs: &SetupInputs, calendar) -> Result<SwingScenario, FactoryRefusal>` (reuse `SwingScenario` unless a field cannot be carried — then say so before adding a type); `SetupInputs { market, last_price: Price /* latest trigger-TF close */, entry: Price, invalidation: Price /* fact values, before rounding */, detected_at_ns: i64, timing: Timing, atr_14: AtrValue }`; `FactoryRefusal` gains `SetupNotLive`, `NoInvalidationStructure`, `StopTooWide` (codes `SETUP_NOT_LIVE`, `NO_INVALIDATION_STRUCTURE`, `STOP_TOO_WIDE`; `DEGENERATE_STOP` as in V2). Discovery closes every refusal as `STRUCTURE_LOST` + that code (as for swing today).
- Family: setup packages carry no `eligible_families`; `family()` looks only at Breakout packages (WP-C side, no WP-B change).
- Same instrument, several pairs in one tick (e.g. A5 T2 and T3 with the same E/X): the runner's signal list handles it; one position per instrument stays the planner's rule (`plan.rs:55`) — WP-D confirms it holds for setup packages and that a second pair's signal is refused with an explicit code, not silently dropped.

## 3. `SETUP_SCENARIO_FACTORY_V1`

Inputs: the candidate's live pair (E, X, detected_at), `FEATURE.atr_14`, the latest trigger-TF close, the calendar, the IR. Steps in order:
1. Pair absent/unreadable → refuse `SETUP_NOT_LIVE`.
2. Round E to the tick grid UP for T1/T2/T3/T5/T6 and DOWN for T4; round X DOWN (KR = KRX bands, US = Rule 612, via `round_to_market_tick`, `stock-data/src/tick.rs:88`), then normalize to the lane's price scale.
3. X ≤ 0 or X ≥ E → refuse `NO_INVALIDATION_STRUCTURE`.
4. H = X − ⌈`hard_stop_cushion_atr` × ATR⌉ (up on the price grid), then H DOWN to the tick (V2 rule, `factory.rs:76`); H not strictly in (0, X) → refuse `DEGENERATE_STOP`.
5. (E − H) × 10⁶ > `stop_width_cap_pct`(ppm) × E → refuse `STOP_TOO_WIDE` (new factory code). Plan gate 4 keeps the same formula, so deep-X setups close at the scenario step instead of re-triggering each session against the cap.
6. V2's stale gate (10 %) and reach gate; no target → rr_mult 1.0; expiry = 5th trading day (`factory.rs:154`).

Compile side: `is_invalidation_model` true for the new factory (`factory.rs:223`); `check_x_model` (`policy_params.rs:1686-1729`) accepts the set {V2, SETUP_V1}.

## 4. Entry kernels

New pure kernel `stock_data::structure::setup_entry`, rule `setup-entry.2026-10-11.1`. New candidate-scoped BOOL inputs (`InputSource::Scenario`, `registry/inputs.rs:47-63`), computed in `scan.rs` next to the breakout-geometry slots (`:108-114`): `setup_arm`, `setup_fire` (table below), `setup_needs_rvol` (true only for T2), `setup_x_broken` (a completed D1 close below X × (1 − `invalidation_confirm_buffer_bps`), or a trigger-TF low ≤ H since `ready_at`).

Guards — S04 1.5.0: `can_arm = "setup_arm AND (NOT setup_needs_rvol OR rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')"`, `can_trigger = "setup_fire AND (NOT setup_needs_rvol OR (tick_rvol >= 2.0 AND session_turnover >= turnover_floor))"` (Kleene VM, `eval/mod.rs:134-146`: missing RVOL never blocks a non-T2 candidate). The other 7: `can_arm = "setup_arm"`, `can_trigger = "setup_fire"`. All 8: `invalidate = "setup_x_broken"` → `THESIS_INVALIDATED`.

| T | `setup_arm` / `setup_fire` | Order placed by `plan.rs` |
|---|---|---|
| T1 | Window = [open + 5 min, open + 30 min) of a regular session after ready (KR 09:05–09:30, US 09:35–10:00 ET). ORH = high of the session's first 5 minutes of M1 bars. Fires when a completed M1 bar's high ≥ max(E, ORH) inside the window. Compile check: T1 requires trigger TF M1. | DAY LIMIT at ⌊E × (1 + chase)⌋ on the tick grid |
| T2 | arm: close ≥ E × 1.001; fire: close ≥ E (existing `level_respect`/`resistance_break`) | same; starters allowed |
| T3 | fire: latest completed D1 close ≥ E and ≥ X × (1 − buffer), checked each regular session after ready | same order, next session; stamped `t3_next_session` |
| T4 | fire: latest trigger-TF close ≤ E × 1.01 (100 bp band, `manage.rs:633`, STRATEGY.md:293) and > X × (1 − buffer) | DAY LIMIT at E, never above; unfilled → `ENTRY_ORDER_ENDED_UNFILLED` (`manage.rs:622`) → WATCH → fires again next session |
| T5 | fire: any trigger-TF high ≥ E since ready | DAY LIMIT at ⌊E × (1 + chase)⌋ |
| T6 | fire: only in the first regular session after ready (one shot) | same |

**Ladders for C4, D2, D3** — new `swing_ladder::plan_setup_ladder`: tranches at E, ⌊(E + X)/2⌋, ⌊X + (E − X)/4⌋, each strictly above X; **equal shares** (quantities non-increasing, STRATEGY.md:303 — lead-signed instead of the README's 30/30/40, whose bottom leg is the largest and would sit on X); Σ qᵢ(pᵢ − H) ≤ 1R; no "starter takes one third" rule; legs are a pure function of the frozen (E, X, H) → fixed at discovery, nothing added on the way down. Leg 1's fill opens the lot; legs 2–3 follow the existing band and re-arm rules (`manage.rs:435`). V4 pyramiding (adds only when the stop ≥ average) stays on everywhere (lead-signed).

**New codes:** factory `SETUP_NOT_LIVE`, `STOP_TOO_WIDE`; planner fault `SETUPS_UNREADABLE`; plan condition `SETUP_CAP_REACHED` (a CAPITAL_DENY condition); decision-link numbers `capital_rank`, `capital_value_ppm`, `capital_source_<src>` = 1, `measurement_insufficient` = 1, `setup_cap`, `setup_open`, `t3_next_session` = 1.

## 5. Capital priority

- **File/pin:** `strategies/capital/setup_priority.v1.json`, schema `stockbot_setup_priority.v1`. `stockctl deploy init` parses it (new `composition/setup_priority.rs`) and embeds `runner.derivations.setup_priority = {path, sha256, table}`, as `regime_basis` is (`shadow_config.rs:195-199,645`; `regime_basis.rs:24-32`). The runner never reads the repository file → changes need a deployment; replays are deterministic.
- **Row:** identity `setup`, `timing`, `package`; variant keys `cap_variant` (C8 | C0; must equal the package's `stop_width_cap_pct`) and `pm` (PM axis token incl. params digest); `source` ∈ {`PREREGISTERED`, `RESEARCH_L2`, `SHADOW_FORWARD`, `PAPER_FORWARD`}; `status` ∈ {`MEASURED`, `MEASUREMENT_INSUFFICIENT`, `LADDER_UNMEASURABLE_V1`}; `prereg_rank`; `rank` (authoritative, unique within a package); `max_concurrent`; `ladder_dependent`; `measurement` = {harness versions `l2_daily.v1`·`d1_trigger_fill.v1`·`swing_ladder_d1.v1`, precision `BAR_ONLY`, `candidate_file_sha256`, `prereg_commit`, `price_policy`, `dev_window`, `val_window`, DEV {n_trades, n_clusters, mean_net_r, cluster_se, dsr}, shrinkage {grand_mean, tau2, weight, shrunk_mean_net_r}, VAL {n_trades, mean_net_r, direction_agrees}}.
- **Producer rule (c2):** within each (cap_variant, pm), MEASURED rows (DEV n_trades ≥ 100): τ² by DerSimonian–Laird; μ = precision-weighted mean; shrunk = μ + τ²/(τ² + SE²) × (m − μ). Other rows get μ (0 if no MEASURED row). `rank` = value descending, ties by `prereg_rank`. DSR and VAL reported only (VAL → direction-agreement flag). A `SHADOW_FORWARD`/`PAPER_FORWARD` row with n ≥ 100 replaces the `RESEARCH_L2` row with the same key. Ladder-dependent rows (every S04 1.5.0 T2 pair, C4, D2, D3) stay `LADDER_UNMEASURABLE_V1` until harness v2.
- **Preregistered `prereg_rank` (a prior, not evidence):** breakouts A1, A2, A3 cup, A3 VCP, A3 double bottom, A3 flat, A4, A5 T2, A5 T3, A6, A7, A8, A9 → retests B1, B2 → pullbacks C1, C2 EMA10, C2 EMA21, C3, C4, C5, C6 → support D1, D2, D3 → reversals E1, E2, E3 T3, E3 T6, E4 → events F1, F2, F3. Default `max_concurrent` = 2 per pair per account.
- **Runner use:** `plan.rs` sorts `prepared` by (`rank`, entry key) instead of entry key alone (`:1377`); mints arbitration `OrderingKey`s from its seq cursor in that order (`:2448`; `arbitrate` orders by key alone, `stock-position/src/arbitration.rs:919-925`). A pair with no row ranks after all listed rows in catalog order, stamped `priority_row_missing`. Concurrency cap counts the pair scope's open lots + working entry orders incl. grants earlier in the same batch. Priority reorders requests within one tick only; across ticks the earlier trigger still wins (bites mainly in T4/T6 bursts at the open). `plan_starters` (`:2865`) uses the same order. This changes the `plan.rs:42` contract (IN-0035, **U**) — lead-signed above.

## 6. Desk wire

- **`overlays.setups`** — new `surface_http/analysis/chart/setups.rs`, D1 charts only, reading the same post-cut `series`/`from` slice as patterns. Block `{rule_version: SETUP_RULE, overlay_rule: "chart-setups.2026-10-11.1", lookback: 60, items, blank_reason}`. Item: identity `setup`, `timing`, `fact_id`, `archetype`, `playbook`, `package`, `scope`; status `state`, `state_at`, `bucket` (READY/WATCH), `fired`, `shaped`, `formed_at`, `bars_since_formed`, `start_clipped`; levels (JSON numbers, statistics at price scale + 2) `entry`, `invalidation`, `hard_stop`, `atr`, `entry_dist_atr`; `lines: [{role: UPPER|LOWER|ENTRY|INVALIDATION|HARD_STOP|MA, from: {at, level}, to: {at, level}, extend}]`; `boxes: [{role: BASE|BOX|FLAG|ZONE|RANGE|GAP, from_at, to_at, lo, hi}]`; `pivots: [{at, price, label}]`; `runner` = `{candidate_id, strategy, candidate_state, entry_state, entry, invalidation, hard_stop, expiry_at, chart_matches_runner}` (prices = decimal strings from the runner's scenario, joined via `runtime::read::Candidate`) or null. Geometry from new `setups::scan_with_geometry` (`SetupHit` unchanged). States via `setups::track` over bars after formation, cut at 5 sessions: TRIGGERED (filled), INVALIDATED (invalidated while watching), EXPIRED (neither within 5), READY (otherwise).
- **Mini:** `ui.symbol_quick.v1` → `mini.overlays.setups` (same item schema, READY on the last bar, clipped to the 60 mini bars).
- **`ui.setup_screen.v1`:** `GET /api/v1/setups?market=KR|US[&setup=&timing=&archetype=&bucket=]` (`server.rs:157-159`). Envelope `{schema, market, as_of, source{set:"scan_setup", run_ts}, rule_version, facets{setup, timing, archetype, bucket}, rows, gaps}`. Row: `instrument_id`, `symbol`, `name`, `setup`, `timing`, `fact_id`, `archetype`, `playbook`, `package`, `bucket`, `proximity_ok`, `proximity_score`, `entry`, `invalidation`, `hard_stop`, `atr` (decimal strings, lake scale 4), `entry_dist_atr`, `capital_rank` (pinned table, else null + gap), `runner{candidate_id, entry_state}` or null. Order: `capital_rank`, `proximity_score` desc, id. Display only.
- **Triangles:** the traded triangle is A9 `converging_lines` (`setups.rs:988`, measured as `.2`). `overlays.patterns` stays observe-only, legend "매매 규칙 아님"; desk default flips to `setups: true`, `patterns: false` (`overlayPrefs.svelte.ts`).
- **`chart.rs` vs af IDENTITY_CHANGE:** WP-E changes exactly three lines in `chart.rs` (`pub(crate) mod setups;` after `:287`, one rules-map entry after `:1701`, one overlay entry after `:1816`), does not bump `OVERLAY_RULE` (`:1412`); af's commit lands first, WP-E rebases onto it.

## 7. Versions, goldens, end-to-end tests

- `SETUP_RULE` → `scan-setups.2026-10-11.3` (D3, C5 shaped, geometry); the 32 old pairs must give byte-identical verdicts to `.2` (L2 candidate files stay valid). `CANDIDATE_TAGS_RULE` → `candidate-tags.2026-10-11.1` (`candidate_tags.rs:124`; tag-edge `scan_setup` family 64 → 67 tags, c2). Lake `scan_setup` `feature_version` → 1.1.0 (reader major stays "1.", `runner_inputs.rs:194`). Runtime DB stays generation 21 (`runner_setup` display table, generation 22, deferred until after the Shadow start).
- **Goldens:** stock-data `golden_scan_setups.rs` + `old_pairs_identical_to_rule_2`, `d3_requires_downtrend`, `geometry_anchors_lie_on_input_bars`, `appending_bars_never_changes_a_past_verdict`; new `golden_setup_entry.rs` (T1–T6 truth tables). stock-strategy `golden_factory.rs` + `setup_factory_rounds_kr_us_ticks`, `setup_factory_refusals`; `golden_invalidation_model.rs` + `x_model_unit_accepts_setup_factory`; `golden_policy_resolve.rs` updated (`:670,798,827`, 9 rules); `golden_candidate_tags.rs` updated; new `golden_setup_rules.rs` (8 rules partition the 33 pairs; scopes round-trip; T1 ⇒ M1); new `golden_setup_packages.rs` (8 TOMLs compile; S04 1.4.0 fingerprint unchanged). stock-host `derive.rs` + `setups_fact_equals_kernel_on_basis_lane`; new `setup_discovery.rs`; new `setup_parity.rs` (runner fact = lake run after rounding); additions to `plan.rs`, `starter_ladder.rs`, `shadow_config.rs`, `surface_analysis.rs`, `surface_discover.rs`. Desk `data/setups.test.ts`, `pages/analysis/setups.test.ts`, `pages/discover/setupScreen.test.ts`.
- **End-to-end** (`rust/stock-host/tests/runner_setups.rs`): `t2_box_breakout_fills_and_exits_by_avg` · `t4_support_zone_rests_at_entry_and_rearms` · `d3_ladder_fixed_at_discovery_never_adds_below` · `t1_opening_range_break_next_session` · `t3_t6_orders_next_session_t6_once` · `t5_touch_ignores_rvol` · `stop_too_wide_closes_at_scenario` · `capital_rank_orders_same_tick_requests` · `setup_cap_reached_denies` · `replay_identical_with_pinned_priority_table` · `s04_1_4_0_decisions_unchanged`.

## 8. Work packages (exclusive file ownership)

| WP | Owner | Exclusive files | Depends on | Authoring without cargo |
|---|---|---|---|---|
| A stock-data | 리드 쪽 작업자 | `screen/setups.rs`, new `structure/setup_entry.rs` (+ one line in `structure/mod.rs`), `tests/golden_scan_setups.rs`, new `tests/golden_setup_entry.rs` | — | yes; verifying needs cargo |
| B stock-strategy | 리드 쪽 작업자 | `registry/{policy,capability,inputs}.rs`, `lifecycle/{factory,mod}.rs`, `policy_params.rs`, `swing_ladder.rs`, `candidate_tags.rs` + the goldens above | A | yes |
| C host discovery | 33 | `composition/{derive,discovery}.rs`, `tests/{derive,setup_discovery,setup_parity}.rs` | A, B | yes |
| D host entry/capital | 2a | `composition/{scan,plan,manage,runner,mod}.rs`, new `composition/setup_priority.rs`, `shadow_config.rs`, `deploy.rs`, `tests/{plan,starter_ladder,shadow_config,runner_setups}.rs` | A, B; e2e after C | yes |
| E desk | 5a | new `analysis/chart/setups.rs`, `chart.rs` (3 lines, after af), `analysis/quick.rs`, new `setup_screen.rs` (+ module line in `surface_http.rs`, `server.rs` route, `models.rs` topic if needed), `runtime/attribution.rs:529`, desk `data/setups.ts`, `pages/analysis/{setups.ts, CandleChart.svelte, overlayPrefs.svelte.ts}`, `glossary.ts`, `pages/discover/{SetupsTab.svelte, DiscoverPage.svelte, CandidateCard.svelte}`, `nav.ts` + tests | A (geometry API) | UI yes (fixtures + vitest) |
| F packages/docs | c2 | the 8 `strategy.toml`, `strategies/capital/setup_priority.v1.json` (all rows PREREGISTERED), STRATEGY §3-2b and §4-1 rows, `plan/STR.md` STR-31 detail, `plan/impl/IMP-50-DATA.md` §19, scan-setups README §6-3 | names frozen here | yes |

- Build order: A → B → C → D → E backend, one heavy cargo build at a time (lead's slot). c2 also owns `stock-analysis/src/tag_edge.rs` and the L2 job producing the priority table.
- Other branches touching WP-D files merge first and WP-D rebases: 2a paper safety (`deploy.rs`, runner tests), 5a parity item 4 (`runner.rs` one call line — 5a coordinates the line with 2a), c2 (`manage.rs` pub(crate) only).
- **Unverified (U):** whether the bar store can hold M1 lanes across the whole universe; whether `OHLCV.M1` is registered as a capability; whether `StarterPlan` can carry main = None (if not, WP-D changes more in `manage.rs`); IN-0035 latitude for arbitration reordering; current US S04 readiness.
