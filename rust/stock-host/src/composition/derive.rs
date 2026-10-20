//! Facts the host derives per instrument from common truth and the bar store
//! (S-4b WP-C): the daily features, the breakout, setup and zone structure and
//! the session activity the canonical S04 and the setup packages read
//! (`WAVE4_CONTRACT` frozen interface, STR-31), published into common truth on
//! the routes
//! `RuntimeComposition::with_derived_facts` declares
//! (`RuntimeComposition::publish_derived`).
//!
//! [`Derivation::on_view`] is a pure state machine: it takes one drained
//! [`TruthView`] and the [`BarStore`] that has observed it — history backfilled
//! by `lake_daily.rs` included — and returns the facts to publish. It reads no
//! clock: the view's `decision_at_ns` is the one "now" it knows (C17), and it
//! only ever stamps an ingest instant with it. The caller interleaves, view by
//! view in delivery order: `bars.observe(view)`, `on_view(view, &bars)`,
//! `publish_derived(facts)`, and drains again until no view yields a fact.
//!
//! # What is derived, and when
//!
//! | capability | keys | derived at |
//! |---|---|---|
//! | `FEATURE.atr_14` | value `atr_14` | each completed `D1` bar: `wilder_atr(D1, 14)` over the store's `D1` lane on its price basis ("The price basis") |
//! | `FEATURE.avg_volume_20` | value `avg_volume(D1, 20)` on the same lane | each completed `D1` bar |
//! | `STRUCTURE.BREAKOUT` | values `breakout_level`, `base_low` (only when the detection has one), `detected_at_ns`; code `breakout_detector`; flag `breakout_detected` | each completed `D1` bar, once the lane holds [`BREAKOUT_WARMUP`] bars |
//! | `STRUCTURE.SETUPS` | flag `setups_judged`, value `setups_as_of`; judged: per candidate-shaped pair `<id>` (`setups::fact_id`) values `<id>__entry`, `<id>__invalidation`, `<id>__detected_at_ns`, flags `<id>__fired`, `<id>__bucket_ready`, `<id>__proximity_ok`; not judged: code `setups_unjudged` (`BARS_SHORT_FOR_SETUP:<n>/<need>` · `PRICE_BREAK_UNADJUSTED:<n>/<need>` · `SESSION_GAP_OVER_20D:<n>/<need>` · `REGULAR_VOLUME_UNKNOWN`) | each completed `D1` bar of every lane — a lane short of [`SETUPS_WARMUP`] states it |
//! | `STRUCTURE.SETUPS_M15` | as `STRUCTURE.SETUPS` for the `T2`/`T4` pairs judged on the day's completed `M15` bars ("Intraday setups"), `<id>__detected_at_ns` the `M15` bar's end; value `tod_rvol`, code `volume_basis` = `TOD_RVOL`; not judged: `setups_unjudged` (`D1_UNJUDGED:<code>` · `D1_WINDOW_STALE:<day>` · `EX_DATE_TODAY:<day>` · `M15_NOT_FROM_OPEN` · `M15_PRICE_SCALE` · `INTRADAY_VOLUME_PARTIAL:<cause>`) | each completed `M15` bar of the regular session |
//! | `STRUCTURE.ZONES` | values `zone_anchor`, `zone_lo`, `zone_hi`; code `zone_role` | each completed `D1` bar, and again on each completed `H1` bar |
//! | `STRUCTURE.CONFLUENCE` | value `conf_anchor`; per band below the anchor, nearest first, `sup<k>_lo`, `sup<k>_hi`, `sup<k>_strength`, `sup<k>_evidence_n`, codes `sup<k>_state`, `sup<k>_tfs`, `sup<k>_kinds` (k = 1..[`CONF_BANDS_PER_SIDE`]); the same `res<k>_*` above it and `in_*` for the strongest band holding it; codes `conf_width`, `conf_rule`, `conf_sources`, `vp_evidence` (`READY` | `NOT_READY`), `vp_evidence_cause` (not ready), `vp_bar_source`, `vp_m5` (with an `M5` session); values `vp_sessions`, `vp_window_sessions`, `vp_off_basis` (when any); codes `vp_basis` (when the window mixes bases), `avwap_anchors`, `avwap_missing` (when any); values `conf_as_of_ns`, `conf_generation`; per band code `<p>_id` and value `<p>_intraday_only` (when so); on a refold codes `intra_resolution`, `intra_sources`, `intra_missing` (when any) | each completed `D1` bar, and again with the `H1` and `M15` zones on each completed `M15` or `H1` bar |
//! | `STRUCTURE.TIERS` | see `derive_tiers.rs` (per tier `w1`, `d1`, `h1`, `m15`: `<p>_structure`, `<p>_pivot_run`, `<p>_slope_ppm`, `<p>_s1_atr`, `<p>_r1_atr`, `<p>_last_break`; `tiers_alignment`, `tiers_basis`, `tiers_rule`) | each completed `D1` bar (the lower lanes through the day's close), and again on each completed `M15` or `H1` bar |
//! | `SESSION.ACTIVITY` | values `tick_rvol`, `session_turnover`, `turnover_floor`, `session_volume`, `session_start_ns`; codes `rvol_band`, `rvol_baseline_basis`, `turnover_floor_basis` | each admitted `S1` bar of the regular session, and each `M15` boundary of the session |
//! | `BENCHMARK.MA50_MA200` | see `derive_acc.rs` (the ACCUMULATE market-direction gate over the market benchmark's `D1` bars) | each new benchmark bar, for every instrument of its market; a benchmark's own views derive none of the rows above |
//! | `HIDDEN_GEM.GRADE` | see `derive_acc.rs` (the §3-2 grade: ①–③ over the admissible `acc_inputs.v1` snapshot, `acc_inputs.rs`; ④ over the instrument's `D1` bars) | each new admissible snapshot or market-local date, for every instrument of its market; each new latest `D1` bar of the instrument |
//! | `THESIS.INVALIDATION` | see `derive_acc.rs` (§7-2 ①: a 90-day block disclosure or ①/③ not met) | with the grade |
//! | `ACCUMULATION.TRANCHE_DUE` | see `derive_acc.rs` (the weekly tranche schedule over the running plans, `Derivation::set_acc_plans`) | each new market-local date, for every instrument of its market; each plan change |
//! | `CALENDAR.TRADING_DAYS` | see `derive_acc.rs` (the boot calendar's trading-day axis) | each new market-local date, for every instrument of its market |
//!
//! Each fact is published only once its producer's own warmup is met (C11: the
//! requirement's `warmup_bars` is 0 and the producer decides): a feature needs
//! its window, the breakout its first detector's history, the setups the scan's
//! lookback, the zones an ATR, the session activity a 20-day volume baseline.
//!
//! ## Daily facts
//!
//! The trigger is a change to the instrument's admitted `D1`/`W1` history,
//! including a correction to an older bar while the latest bar stays unchanged —
//! whatever view carries the instrument, so a history the store took from a
//! backfill is derived at the first view after a boot (the runner decides on
//! it at its first deciding tick, `runner.rs` "Boot" step 6, and common truth
//! serves it from that first fact on), and a daily fact is
//! computed from the store alone. A view before any dependency's ingest (a
//! store warmed past the view) derives nothing daily. Availability is the
//! maximum of the input clocks, including older corrections.
//!
//! * **Breakout.** At each completed day `D` both v1 detectors
//!   (`D1_BREAKOUT_DETECTORS_V1`: `breakout::momentum_52w`, `breakout::rectangle`)
//!   judge the lane ending at `D`. When both fire, the detections merge as the
//!   legacy ranker merges stamps — the highest level, the lowest base — and
//!   the detector named is the one whose level won (on a tie, the first in
//!   `Detector::ALL`). A detection stays **live** through the daily closes of
//!   the [`QUEUE_TTL_TRADING_DAYS`] trading days after its own and is
//!   republished at each of them with its original level, base and detection
//!   instant (`detected_at_ns`, its day's session completion); a newer
//!   detection replaces it. Liveness is recomputed from the lane every time —
//!   the detectors run on the lane ending at each day of the window — so a
//!   restarted host finds the live detection its history holds. Once warm,
//!   a day with no live detection publishes `breakout_detected = false`
//!   (never a stale `true`). The breakout is warm once either detector can
//!   evaluate ([`BREAKOUT_WARMUP`] daily bars): a detector that cannot evaluate
//!   yet cannot fire, which is the rule's own answer.
//! * **Setups** (STR-31, `plan/impl/STR-31-setups.md` §1). At each completed
//!   day `D` of the instrument's `N` stored daily bars,
//!   `stock_data::screen::setups::scan` judges the last `min(N, `[`SETUPS_WINDOW`]`)`
//!   of them ending at `D` after the last cut (each bar's local date as
//!   `Date32`, the lake's scan's reading, `stock_analysis::scan_setups`) on
//!   the same lane as the breakout — the price basis, which bridges every
//!   break the corporate-actions ledger explains — once [`SETUPS_WARMUP`] bars
//!   are there (the judge's minimum; a setup needing more history is absent by
//!   its own detector, lead 46 C1-1 2026-10-13). The fact
//!   names every pair that is candidate-shaped there
//!   (`stock_strategy::candidate_tags::SetupFired::candidate_shaped`: `READY`,
//!   within the timing's reach, not observe-only) with its entry and
//!   invalidation lines as statistics ([`fixed_from_stat`]; tick rounding is
//!   the scenario factory's) and `detected_at_ns` = `D`'s session completion,
//!   so a detection is keyed (instrument, pair, session); `setups_judged` says
//!   a pair it does not name was decided not shaped. Nothing is carried from an
//!   earlier day: a pair that holds again the next day is a new detection, and
//!   the discovery planner keeps an open candidate's frozen lines
//!   (`discovery.rs`). The fact's clocks, quality and input lineage are its
//!   window's, as the mean volume's are its 20 bars'. The window never reads
//!   across a cut — the lake's rule, one function
//!   (`scan_setups::judge_window`): on a lane a ledger row reaches, the view's
//!   last cut (a break the ledger does not explain) and the calendar gaps over
//!   20 days of the bars after it; on a lane read as stored also every KR close
//!   outside the price limit — the cuts the lake's view of such a lane makes —
//!   and no US close (a flag there, never a cut). Fewer than
//!   [`SETUPS_WARMUP`] bars after the last cut publish `setups_judged` false
//!   with `setups_unjudged` = `PRICE_BREAK_UNADJUSTED:<n>/<need>` (a price
//!   cut), `SESSION_GAP_OVER_20D:<n>/<need>` (a long halt) or, with no cut,
//!   `BARS_SHORT_FOR_SETUP:<n>/<need>` (a new listing: the §2 gates admit it
//!   from 5 sessions, its setups say why until it has [`SETUPS_WARMUP`]) and
//!   no pair, which decides nothing (discovery waits) — every lane has its
//!   cause row from its first bar (lead 46 #2-5).
//!   The scan reads the kernels' daily volume (owner decision 2026-10-12,
//!   `regular_session_values.v1`): each KR session from the KRX after-market's
//!   first (2026-09-14, from which the daily bar counts the 16:00–20:00
//!   after-market) at its regular-session volume as knowable at the view
//!   (`stock_lake::regular_session_values`, admission = ingestion + 120 s),
//!   substituted in the stored bars before the price basis is applied — the
//!   lake's order (`stock_analysis::bars::apply_regular_volume`, then its
//!   view), so a split divides the regular volume as it divides any. A window
//!   that is one segment but reads a session whose day is unknown publishes
//!   `setups_judged` false with `REGULAR_VOLUME_UNKNOWN` (the break is named
//!   first, as the lake orders them) — never judged at the daily volume. The
//!   fact's availability includes those days' admission and its input digest
//!   their session, volume and derivation (not the row's revision: the
//!   morning's restatement of the evening's volume is no new input).
//!   A judged day also names, apart, every `T2`/`T4` pair of the judge that is
//!   not candidate-shaped (not `READY`, or out of the timing's reach) and not
//!   observe-only, whose entry line is within [`SETUP_WATCH_D_ATR_MAX`] ATR of
//!   the close: `watch__<id>__entry` and `watch__<id>__d_atr` (`(E − close) /
//!   ATR`) — the WATCH list the runner's `SETUP_WATCH` demand reads (B v1,
//!   lead 46 2026-10-13); no discovery reads these keys.
//! * **Intraday setups** (B v1, lead 46 2026-10-13: `docs/research/2026-10-13-hot-proximity-intraday-setups-design.md`
//!   §B). The daily judgment keeps its window (the kernel lane after the last
//!   cut, its availability, quality and lineage, or why it was not judged).
//!   At each completed `M15` bar of a regular session the window of the
//!   session before is judged again with one more bar: the session's
//!   completed `M15` bars from its open merged (open = the first one's, high
//!   and low so far, close = the last one's, on the window's price scale) and
//!   its volume put on the daily rules' terms by the time-of-day RVOL — the
//!   bars' volume so far over the mean cumulative regular volume at the same
//!   offset of the newest 20 known sessions (`stock_data::intraday_levels::rvol_time_of_day`;
//!   the past sessions' profiles the runner sets once per session from
//!   `regular_sessions.rs`, [`Derivation::set_tod_profiles`]), times the
//!   window's mean volume of its last 20 bars: a daily rule reading `volume /
//!   mean` reads the time-of-day ratio (thresholds the daily ones, `[U]`).
//!   Only the `T2` (line cross) and `T4` (limit at line) pairs are kept —
//!   `T3` and `T6` are close definitions, `T5` a daily signal bar, `T1` the
//!   next session's open; the fact (`STRUCTURE.SETUPS_M15`) names each
//!   candidate-shaped one as the daily fact does, detected at the `M15` bar's
//!   end. Not judged, with why: the daily window not judged
//!   (`D1_UNJUDGED:<its code>`), of another session than the one before
//!   (`D1_WINDOW_STALE`), an ex-date today (`EX_DATE_TODAY`), the session's
//!   `M15` bars not from its open (`M15_NOT_FROM_OPEN`), their prices off the
//!   window's scale (`M15_PRICE_SCALE`), or no time-of-day RVOL
//!   (`INTRADAY_VOLUME_PARTIAL:<cause>` — fewer than 20 known sessions, the
//!   first five minutes, no profile set): never a volume guessed from the
//!   session's progress.
//! * **Volume basis** (lead 46 #2-1, 정민님 2026-10-05 "소비자 기준 통일"). The
//!   other daily facts that read volume — the mean volume, the breakout's
//!   detections (its volume ratio) and the zones and levels (`ZONES`,
//!   `CONFLUENCE`: swing strength, anchored VWAP) — read the same
//!   regular-session lane when every session of their window is known at the
//!   view, its days' admission in their availability and digest; otherwise the
//!   official daily volume (after-market included), and every such fact says
//!   which: code `volume_basis` = `REGULAR_SESSION`, `DAILY` (a US lane, a KR
//!   lane before the after-market) or `DAILY:REGULAR_VOLUME_UNKNOWN`. Unlike
//!   the setups, they are not withheld on an unknown day: the zones and levels
//!   carry every scenario's stop, and the code keeps the mix visible. The
//!   weekly bars a zone reads from the store keep their official volume.
//! * **Zones.** `key_levels::build_key_levels` over the lane ending at `D`,
//!   the completed weeks before `D`'s own week (the legacy drops the latest
//!   week), the day's close, `ATR(14)` and the day's detections; the
//!   published zone is `level_map::nearest_support_zone` strictly below the
//!   anchor — the day's close, and on each completed `H1` bar that bar's
//!   close against the same levels (the lower timeframe's relation delta,
//!   `STRATEGY.md` §3-5). The anchor is always published (`zone_anchor`);
//!   `zone_lo`/`zone_hi`/`zone_role` only when a support zone lies below it, so
//!   an absent zone reads as missing, never as the previous one. `zone_role`
//!   is the kernel's own role label, verbatim.
//! * **Confluence** (STR-32 §1-1 L1). At each completed day `D` the level
//!   engine's daily evidence (`level_engine::daily_evidence`: the W1 zones of
//!   the same completed weeks as the zones read, the D1 zones of the lane,
//!   the prior-period levels and the moving averages) is folded
//!   (`level_engine::build_bands`, [`BandWidth::PER_TF`] — each item within
//!   half its own timeframe's ATR, capped at one daily ATR, at least 3 ticks,
//!   the smaller of two items' tolerances applying: STR-32 §6-1, lead 46
//!   2026-10-13; it was [`BandWidth::SINGLE`], `max(0.5 × D1-ATR, 3 ticks)`
//!   for every item) around the day's
//!   close with `ATR(14)` and the market tick there; on each completed `M15`
//!   or `H1` bar the same evidence plus the zones of the store's `H1` and
//!   `M15` lanes through that bar's end — the `M15` lane is kept for the HOT
//!   names the tape covers; from the daily lane's first bar on, so no bar
//!   before the lane's last price cut — is folded again around the bar's
//!   close (a view carrying both, around the `M15` bar's). The
//!   fact lists the [`CONF_BANDS_PER_SIDE`] nearest bands on each side and
//!   the strongest one holding the anchor; a band that does not exist has no
//!   keys. The strength is the kernel's preregistered product, display and
//!   ordering only. The stored session profiles (`volume_profiles.v1`,
//!   STR-32 §1-1 E2) of the lane's last [`VP_WINDOW_SESSIONS`] sessions, as
//!   knowable at the view (`stock_lake::volume_profiles::VolumeProfileBook`),
//!   each on the lane's price basis — the stored prices must sit inside the
//!   lane's bar of the session, one bin of slack, else it is left out and
//!   counted (`vp_off_basis`: another basis or scale) — are rebinned to the
//!   window grid and folded; their POC, value area and nodes join the daily
//!   evidence (`vp_evidence` = `READY`, `vp_bar_source` `M1`/`M5`/`M1+M5`,
//!   `vp_sessions` of `vp_window_sessions`). A window with an `M5` session
//!   reads its levels as bands, half the median `M5` bar range either side
//!   ([`M5_RANGE_ATR`] × D1-ATR, measured; SB-61, `vp_m5` says so). With
//!   none folded `vp_evidence` = `NOT_READY` and `vp_evidence_cause` names
//!   the exact cause: no lake named, a read failure, no knowable row in the
//!   window, every one off the basis. The windows since the last major swing
//!   and of the setup's base are not built yet. The anchored VWAPs (E3,
//!   `stock_data::structure::intraday_bands`) are summed at each completed day
//!   from their anchor session's open — the latest confirmed `D1` and `W1`
//!   swing low and high, the latest unfilled gap day, the live breakout's day
//!   and the latest knowable disclosure's session
//!   ([`Derivation::set_event_anchors`]: a disclosure during a session from
//!   that session, one after the close or before the open from the next) —
//!   each session from its stored profile's sums when one is knowable and on
//!   the lane's basis, else from its daily bar (counted in `avwap_anchors`);
//!   without a lake none is read (`avwap_missing`). On an `M15`/`H1` refold
//!   the anchored VWAPs add the session's bars, and the intraday evidence
//!   joins the fold: the session VWAP and ±1σ/±2σ, the developing profile's
//!   POC/VAH/VAL, the completed 5/15/30-minute opening ranges, the latest
//!   live `M15` swing break of each direction and (US) the premarket high and
//!   low — read from the finest lane the store keeps for the session (`M1`,
//!   else `M5`, else `M15`, stated in `intra_resolution`), what could not be
//!   read named in `intra_missing`. The same fact carries the day's trend
//!   quality (STR-32 §0-2 PB-PULL): the D1 and W1 swing structures
//!   (`trend_d1`, `trend_w1`, or how many pivots short), each moving
//!   average's slope (`trend_slope_*`, ppm) and their preregistered mean
//!   (`trend_quality`, `level_engine::trend_quality`). A history short of the full evidence
//!   says how short (`conf_history`), and every input lane with a bar that
//!   is not `HEALTHY` is named with its latest such bar (`conf_degraded`) —
//!   the cause, never a blanket "unknown" (owner 2026-10-13 04:1x). An
//!   anchor with no market tick (a non-positive close)
//!   publishes nothing.
//!
//! ## The price basis
//!
//! The lake's `D1` lanes hold exchange prints beside migrated
//! provider-adjusted history, and a split or reverse split is stored as a
//! cliff (`docs/research/2026-10-10-split-price-anomaly.md` §5-1). The daily
//! facts — ATR, mean volume, both detectors, the zones and the key levels a
//! starter's ladder reads ([`Derivation::key_levels`]) — read a lane as the
//! S04 grade does (`derive_grade.rs`, "The series"), on the runner's
//! `PriceBasisBook` (`derive_basis.rs`, [`Derivation::on_view_on`]):
//!
//! * A lane no ledger row and no break verdict reaches is the stored lane,
//!   read exactly as before: no view is built, and its own MEA-16 breaks are
//!   not cuts here (pinned by `tests/fixtures/derive/unreached_lanes.json`,
//!   written by the pre-basis derivation). So is a lane a row reaches whose
//!   view moves no bar and cuts nowhere.
//! * A lane a row or a verdict reaches is its DAT-13 back-adjusted view as of the view's
//!   decision instant (`stock_analysis::price_basis::view`, no extra
//!   decimals): only the factors knowable then — a replay of an earlier
//!   instant reads that instant's view —, every price on the basis of the
//!   lane's last bar, volume divided by the same multiplier. Of it only the
//!   bars after the view's last cut are read (an action without a factor, a
//!   bar of unknown basis, a factor out of range, a KR close ratio no session
//!   can produce, a US bar a knowable fact-checked `DATA_ERROR` verdict names;
//!   the chart's `overlay_from`, `stock_analysis::compute`'s rule — a calendar
//!   gap is not a cut, as it never was here). A US break nothing explains is
//!   flagged pending, not cut: the facts read across it (owner 2026-10-10,
//!   `stock_data::adjust::view` "Remaining breaks"). A cut inside a
//!   fact's window is that fact's warmup not met: nothing is published, as
//!   before its first window — no value, no new code; the fact last published
//!   ages out on its route's freshness (`truth.rs`).
//! * The weeks the zones read beside a view are the view's own — rolled up
//!   `D1 → W1` as the store rolls its weekly lane (`resample_sessions`), the
//!   first left out when the bars begin after its first session; weeks the
//!   calendar cannot roll are no zone that day, never a refused view — beside
//!   the stored lane, the store's weekly lane.
//! * A window the view moved a bar of carries the view's factor revision in
//!   its `bar_input_digest` and the factors' receipt in its availability: a
//!   factor that becomes knowable is new input even when a number does not
//!   move. The daily key of a lane a row reaches holds the book's stamp, so
//!   such a factor re-derives the day at the lane's next view.
//! * The view's last bar is the stored print itself (a factor moves only the
//!   bars before its ex-date, and none lies past the last bar): `zone_anchor`,
//!   the levels and a stored last price of that bar are on one basis.
//! * **The ex session (LIVE-12 4/4).** Once a session has begun past the lane's
//!   last bar on the date of a share action knowable at the view (a split,
//!   reverse split, bonus issue or capital reduction —
//!   `PriceBasisBook::forward_factor`), its daily bar is not there yet but its
//!   prices are on the new basis: the lane is carried forward by the product of
//!   those actions' price factors (every price × it, volume ÷ it — the view's own
//!   arithmetic) and every daily fact of that session — ATR, mean volume, both
//!   detectors, the key levels a starter's ladder reads and the zones — is
//!   re-derived on it, the factor named in the window's input digest
//!   (`FORWARD n/d`). The daily key holds the factor, so the first view of the
//!   session re-derives the day. The ex-day's own daily bar re-derives the facts
//!   on the stored lane at its close, as before.
//! * An `H1` bar re-anchors the day's levels. An hour of a session from an
//!   ex-date on — the first one past the day of an action that re-bases the
//!   lane (else its record date), as knowable at the view
//!   (`BasisSeries::next_rebase`) — is not on their basis unless the lane was
//!   carried forward through that session (above): a cut, no zone is derived
//!   from it, and the ex-day's own daily bar re-bases the levels at its close.
//!   An action with no factor carries nothing forward, so its session's hours
//!   stay cut.
//!
//! Quality follows the actual calculation window: Wilder ATR (and structure
//! that depends on it) retains the whole daily seed/history; mean volume uses
//! its trailing 20 bars. Zones also carry the completed weeks they read, and
//! an hourly re-anchor combines that quality with the hour's. A new healthy
//! tail does not erase a degraded input still used by the calculation.
//!
//! ## Session activity
//!
//! One regular-session accumulator per instrument (`intraday::SessionAccumulator`,
//! C3), fed the `S1` bars of the tape the bar lanes take, in tape order — or,
//! when the bar lanes take the minute tape (`RuntimeComposition::lane_source`
//! = `M1`), its `OHLCV.M1` bars instead — each from the view drained for it,
//! which carries it whether or not its route serves it yet
//! (`TruthView::tape`): one tape per instrument for the lanes and the
//! session totals alike, so a socket slot that moves counts nothing twice. A correction of the
//! latest bar — the only `S1` correction a view can carry, since common truth
//! keeps the latest sample — replaces it. At each admitted bar the fact is
//! measured at the bar's end; at each `M15` boundary of the session a view's
//! instant has passed, every instrument whose latest activity is older than
//! the boundary is re-measured there from its accumulator (C17: the boundary is
//! reached by a view's instant, never a wall clock), so a quiet instrument —
//! one that printed nothing, and so emitted no bar (no zero-fill) — does not go
//! stale while the session is open.
//!
//! * `tick_rvol` = `rvol_pace(session_volume, baseline, fraction)` at scale
//!   4 — the legacy linear pace over the 390-minute session — the fraction
//!   measured at the fact's own instant; `rvol_band` = the cold-start band
//!   (C7), absent while the RVOL is not positive.
//! * The **pairing rule** (C12 amendment): the accumulator's session and the
//!   fraction's must be the same. When they are not — a new session opened
//!   and the instrument has printed nothing in it yet — the old session's
//!   totals are refused, and the fact describes the new session with no
//!   admitted volume. `session_start_ns` names the session a fact describes.
//! * The session's **inputs** ([`SessionInputs`], set by the runner at the
//!   session's first measurement from `regular_sessions.rs`, as knowable at
//!   the regular open, and kept for the session): the denominators are on
//!   the accumulation's own basis — the same source, the regular session,
//!   the auctions excluded (2026-10-05 volume-basis decision; until then the
//!   baseline was the `D1` bars' full-day volume and the floor each market's
//!   full-day universe floor):
//!
//!   | input | ready | `…_basis` code | not ready |
//!   |---|---|---|---|
//!   | `baseline` | the mean regular-session volume of the instrument's newest 20 known past sessions (within 60) | `rvol_baseline_basis` = `regular_session` | no `tick_rvol`, `rvol_baseline_basis` = `regular_basis_not_ready` |
//!   | X-1 `turnover_floor` | KR: the §2 recalibration over the cohort's regular-session turnover (month anchor); US: 10,000,000 USD × the symbol's median regular share (`stock_strategy::x1_floor`) — at the market money scale (KR whole won, US cents), rounded up | `turnover_floor_basis` = the `X1Basis` code | no `turnover_floor`, `turnover_floor_basis` = `regular_basis_not_ready` |
//!
//!   An absent value is `MISSING` to a guard that reads it (`scan.rs`): the
//!   trigger is undecidable, never false. A session the runner set no inputs
//!   for publishes both not ready.
//! * `session_turnover` is the exact sum of the bars' traded value at the
//!   market money scale (floored, so a floor comparison never passes on a
//!   rounded-up sum), absent once an admitted bar reported none.
//! * Quality: the worst of the session's admitted bars. Its totals are
//!   `DEGRADED` when they miss bars: the session opened before the tape this
//!   derivation reads began ([`Derivation::new`]'s `tape_from_ns`), or a bar
//!   it took could not be read. A tape bar its route does not serve yet (a
//!   route still proving itself) is summed like any other, as the lanes'
//!   bars hold it: without it the totals claim a session they miss bars of
//!   (2026-09-29: every KR instrument's first two minutes, the 09:00 minute
//!   among them).
//! * Sessions are the boot calendar's, in the market's own zone (KR
//!   `Asia/Seoul`, US `America/New_York` with its daylight saving): nothing
//!   here states an offset.
//!
//! # Clocks and revisions
//!
//! A fact's `occurred_at_ns` is the instant it describes (the daily bar's
//! session completion, the `H1` bar's end, the `S1` bar's end, the `M15`
//! boundary); `available_at_ns` the latest availability of the inputs it can
//! see; `ingested_at_ns` the view's instant, when the host produced it. The
//! same instant measured again with another datum is the next revision; the
//! same datum again, or an instant older than the one last published, is not
//! published. Daily features/structure carry `bar_input_digest` and
//! `bar_input_version`: a correction of a used whole fact changes this lineage
//! even when the computed numbers are unchanged. A retransmission and a
//! correction outside the selected window do not change it. Field-level
//! lineage/quality and session-tape lineage remain separate contracts.
//!
//! # Refusals
//!
//! A call that fails changes nothing: every state change of one view is
//! committed only after all of it succeeded.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use chrono::Datelike;
use stock_data::adjust::Ratio;
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz, trading_days_between};
use stock_data::edge::segments::Segment;
use stock_data::error::KernelError;
use stock_data::indicators::{AtrValue, avg_volume, wilder_atr};
use stock_data::intraday::{
    RVOL_BANDS_COLD_START, SessionAccumulator, SessionAdmission, rvol_band, rvol_pace,
    session_elapsed_fraction,
};
use stock_data::resample::{
    SessionInterval, SessionPolicy, SessionResampleSpec, resample_sessions, session_interval,
};
use stock_data::screen::setups::{self, Bucket};
use stock_data::structure::breakout::{
    Detection, Detector, MOMENTUM_52W_MIN_BARS, RECTANGLE_MIN_BARS, momentum_52w, rectangle,
};
use stock_data::structure::intraday_bands::{
    IntradayInput, VwapAnchor, VwapSums, intraday_evidence, vwap_anchors,
};
use stock_data::structure::key_levels::{
    KeyLevelInputs, MA_LEVEL_PERIODS, WEEKLY_MIN_WEEKS, build_key_levels,
};
use stock_data::structure::level_engine::{
    self, Band, BandSet, BandSide, BandWidth, Evidence, EvidenceKind, HoldInputs, TfStructure,
    TrendQuality,
};
use stock_data::structure::tiers;
use stock_data::structure::volume_profile::{
    Profile, ProfileGrid, VpParams, VpSource, profile_levels,
};
use stock_data::structure::{KeyLevels, PivotTimeframe, nearest_support_zone};
use stock_data::tick::tick_size;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Money, Price, RoundMode};
use stock_domain::quality::Quality;
use stock_features::disclosure_readings::AdverseDays;
use stock_lake::regular_session_values::{
    RegularSessionDay, RegularSessionValueBook, krx_after_market_first_session,
};
use stock_lake::volume_profiles::{BookSession, BookSum, VolumeProfileBook};
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::accumulate::tranche::AccPlan;
use stock_strategy::candidate_tags::SetupFired;
use stock_strategy::lifecycle::QUEUE_TTL_TRADING_DAYS;
use stock_strategy::lifecycle::{BandState as LevelBandState, LevelBand, LevelInput};
use stock_strategy::registry::capability::CapabilityId;
use stock_strategy::x1_floor::{X1_NOT_READY, X1Basis, X1Floor};
use stock_stream::facts::NormalizedFact;

use super::acc_inputs::{AccInputBook, AccSnapshot};
use super::bars::{BarInputWindow, BarProvenance, BarStore, HeldBar};
use super::derive_acc::{
    self, BenchmarkGate, GradeRoutes, HiddenGemGrade, TradingDayAxis, TrancheSchedule,
};
use super::derive_basis::{BasisSeries, PriceBasisBook};
use super::derive_regime::{self, MarketRegime};
use super::derive_tiers::{self, DailyTiers, Lower};
use super::{CompositionError, Result, RuntimeComposition, TruthView};

mod intraday_checkpoint;
pub use intraday_checkpoint::IntradayDerivationCheckpoint;

// ── the published vocabulary ────────────────────────────────────────────────

/// Daily ATR(14).
pub const ATR_14: &str = "FEATURE.atr_14";
/// Daily 20-bar mean volume.
pub const AVG_VOLUME_20: &str = "FEATURE.avg_volume_20";
/// The instrument's live daily breakout.
pub const BREAKOUT: &str = "STRUCTURE.BREAKOUT";
/// The nearest support zone below price.
pub const ZONES: &str = "STRUCTURE.ZONES";
/// The instrument's regular-session activity.
pub const SESSION_ACTIVITY: &str = "SESSION.ACTIVITY";
/// The scan setups that are candidate-shaped on the instrument's latest day
/// (STR-31, `plan/impl/STR-31-setups.md` §1).
pub const SETUPS: &str = "STRUCTURE.SETUPS";
/// The level engine's support/resistance bands around price (STR-32 §1-1).
pub const CONFLUENCE: &str = "STRUCTURE.CONFLUENCE";
/// The short, middle and long structure and how they line up (STR-32 §0-3 1,
/// `derive_tiers.rs`).
pub const TIERS: &str = "STRUCTURE.TIERS";

/// Every capability this module derives — what a composition declares with
/// `RuntimeComposition::with_derived_facts` (a subset of it, per market).
pub const DERIVED_CAPABILITIES: [&str; 9] = [
    ATR_14,
    AVG_VOLUME_20,
    BREAKOUT,
    ZONES,
    SESSION_ACTIVITY,
    SETUPS,
    CONFLUENCE,
    TIERS,
    SETUPS_M15,
];

/// Identity of the actual admitted whole-bar input window, including revisions.
pub const BAR_INPUT_DIGEST: &str = "bar_input_digest";
/// Explicit digest framing version; not a provider/price-basis version.
pub const BAR_INPUT_VERSION: &str = "bar_input_version";
pub const BAR_READ_SET_V1: &str = "bar_read_set.v1";

/// `FEATURE.atr_14`'s value key (the feature id).
pub const ATR_14_KEY: &str = "atr_14";
/// `FEATURE.avg_volume_20`'s value key (the feature id).
pub const AVG_VOLUME_20_KEY: &str = "avg_volume_20";
/// `STRUCTURE.BREAKOUT` value: the breakout reference level (price scale).
pub const BREAKOUT_LEVEL: &str = "breakout_level";
/// `STRUCTURE.BREAKOUT` value: the detector's base floor (price scale),
/// present only when the detection has one.
pub const BASE_LOW: &str = "base_low";
/// `STRUCTURE.BREAKOUT` value: the detection's own instant — its day's session
/// completion — unchanged while the detection is republished (scale 0).
pub const DETECTED_AT_NS: &str = "detected_at_ns";
/// `STRUCTURE.BREAKOUT` code: `MOMENTUM_52W` | `RECTANGLE`.
pub const BREAKOUT_DETECTOR: &str = "breakout_detector";
/// `STRUCTURE.BREAKOUT` flag: a live detection exists.
pub const BREAKOUT_DETECTED: &str = "breakout_detected";
/// `STRUCTURE.SETUPS` flag: the lane was judged on its latest day — a pair
/// the fact does not name was decided not candidate-shaped there. `false`:
/// the window is not one the lake judges ([`SETUPS_UNJUDGED`]), nothing was
/// decided.
pub const SETUPS_JUDGED: &str = "setups_judged";
/// `STRUCTURE.SETUPS` code, with `setups_judged` false only: why the window
/// was not judged — `stock_analysis::scan_setups::SetupsUnjudged::code`
/// (`BARS_SHORT_FOR_SETUP:<n>/<need>`, `PRICE_BREAK_UNADJUSTED:<n>/<need>`,
/// `SESSION_GAP_OVER_20D:<n>/<need>`) or [`REGULAR_VOLUME_UNKNOWN`].
pub const SETUPS_UNJUDGED: &str = "setups_unjudged";
/// [`SETUPS_UNJUDGED`]: the scan's window reads a KR session whose regular-session volume is
/// unknown at the view (`regular_session_values.v1`, owner decision 2026-10-12) — the lake's
/// `regular_volume_unknown` (`stock_analysis::scan_setups`). Never judged at the daily volume.
pub const REGULAR_VOLUME_UNKNOWN: &str = "REGULAR_VOLUME_UNKNOWN";
/// `STRUCTURE.SETUPS` value: the judged session, `YYYYMMDD` (scale 0).
pub const SETUPS_AS_OF: &str = "setups_as_of";
/// `STRUCTURE.SETUPS` per-pair value: the entry line `E` (price units on the
/// lane's basis, a statistic — [`fixed_from_stat`]).
pub const SETUP_ENTRY: &str = "entry";
/// `STRUCTURE.SETUPS` per-pair value: the invalidation line `X` (as `entry`).
pub const SETUP_INVALIDATION: &str = "invalidation";
/// `STRUCTURE.SETUPS` per-pair value: the detection's instant — the judged
/// day's session completion (scale 0).
pub const SETUP_DETECTED_AT_NS: &str = "detected_at_ns";
/// `STRUCTURE.SETUPS` per-pair flag: the setup's signal completed on the
/// judged bar (vs. still forming).
pub const SETUP_FIRED: &str = "fired";
/// `STRUCTURE.SETUPS` per-pair flag: `READY` (always true for a written pair).
pub const SETUP_BUCKET_READY: &str = "bucket_ready";
/// `STRUCTURE.SETUPS` per-pair flag: within the timing's reach of the entry
/// line (always true for a written pair).
pub const SETUP_PROXIMITY_OK: &str = "proximity_ok";
/// `STRUCTURE.SETUPS` WATCH keys' prefix (module doc, "Setups"): `watch__<id>__entry`,
/// `watch__<id>__d_atr`.
pub const SETUP_WATCH_PREFIX: &str = "watch__";
/// `STRUCTURE.SETUPS` WATCH value: `(E − close) / ATR` (as a statistic).
pub const SETUP_WATCH_D_ATR: &str = "d_atr";
/// The widest `|E − close| / ATR` a WATCH pair is named at (design B-1 1, `[U]`).
pub const SETUP_WATCH_D_ATR_MAX: f64 = 1.5;
/// The intraday setups (module doc, "Intraday setups").
pub const SETUPS_M15: &str = "STRUCTURE.SETUPS_M15";
/// `STRUCTURE.SETUPS_M15` value: the time-of-day RVOL the session's bar was judged at (scale 4).
pub const SETUPS_M15_TOD_RVOL: &str = "tod_rvol";
/// `STRUCTURE.SETUPS_M15`'s `volume_basis` code.
pub const VOLUME_BASIS_TOD_RVOL: &str = "TOD_RVOL";
/// `STRUCTURE.SETUPS_M15` unjudged: no time-of-day RVOL (`INTRADAY_VOLUME_PARTIAL:<cause>`).
pub const INTRADAY_VOLUME_PARTIAL: &str = "INTRADAY_VOLUME_PARTIAL";
/// The timings judged intraday (module doc, "Intraday setups").
pub const INTRADAY_TIMINGS: [setups::Timing; 2] =
    [setups::Timing::LineCross, setups::Timing::LimitAtLine];
/// No time-of-day RVOL before this far into the session (as the feature layer's
/// `score_inputs::rvol_tod`, `[U]`).
pub const TOD_OPENING_FLOOR_NS: i64 = 5 * 60 * 1_000_000_000;

/// Whether `hit` is on the judged day's WATCH list (module doc, "Setups"), with its `(E −
/// close) / ATR`: a `T2`/`T4` pair, not candidate-shaped, not observe-only, its entry within
/// [`SETUP_WATCH_D_ATR_MAX`] ATR.
pub fn setup_watch_d_atr(hit: &setups::SetupHit) -> Option<f64> {
    let fired = SetupFired {
        setup: hit.setup,
        timing: hit.timing,
        ready: hit.bucket == Bucket::Ready,
        proximity_ok: hit.proximity_ok(),
        observe_only: hit.observe_only(),
    };
    if fired.candidate_shaped() || hit.observe_only() || !INTRADAY_TIMINGS.contains(&hit.timing) {
        return None;
    }
    let d_atr = hit.entry_dist_atr();
    (d_atr.is_finite() && d_atr.abs() <= SETUP_WATCH_D_ATR_MAX).then_some(d_atr)
}

/// `STRUCTURE.ZONES` value: the price the zone was selected below.
pub const ZONE_ANCHOR: &str = "zone_anchor";
/// `STRUCTURE.ZONES` value: the zone's lower bound.
pub const ZONE_LO: &str = "zone_lo";
/// `STRUCTURE.ZONES` value: the zone's upper bound.
pub const ZONE_HI: &str = "zone_hi";
/// `STRUCTURE.ZONES` code: the zone's role label.
pub const ZONE_ROLE: &str = "zone_role";
/// `STRUCTURE.CONFLUENCE`: the price the bands are judged against.
pub const CONF_ANCHOR: &str = "conf_anchor";
/// `STRUCTURE.CONFLUENCE`: the band width mode (`BandWidth::code`, `PER_TF`).
pub const CONF_WIDTH: &str = "conf_width";
/// `STRUCTURE.CONFLUENCE`: the kernel's rule label.
pub const CONF_RULE: &str = "conf_rule";
/// `STRUCTURE.CONFLUENCE`: the evidence families folded, comma-separated.
pub const CONF_SOURCES: &str = "conf_sources";
/// `STRUCTURE.CONFLUENCE`: whether the session volume profiles were read.
pub const VP_EVIDENCE: &str = "vp_evidence";
/// `vp_evidence` while no stored session profile was folded.
pub const VP_NOT_READY: &str = "NOT_READY";
/// `vp_evidence` once the window folded at least one stored session profile.
pub const VP_READY: &str = "READY";
/// `STRUCTURE.CONFLUENCE`: the bars of the sessions folded (`M1`, `M5`, `M1+M5`).
pub const VP_BAR_SOURCE: &str = "vp_bar_source";
/// `STRUCTURE.CONFLUENCE`: sessions folded into the window.
pub const VP_SESSIONS: &str = "vp_sessions";
/// `STRUCTURE.CONFLUENCE`: sessions in the window (the lane's last [`VP_WINDOW_SESSIONS`]).
pub const VP_WINDOW_SESSIONS_KEY: &str = "vp_window_sessions";
/// `STRUCTURE.CONFLUENCE`: sessions held but left out — not on the lane's
/// price basis or scale; absent when none.
pub const VP_OFF_BASIS: &str = "vp_off_basis";
/// `STRUCTURE.CONFLUENCE`: present when an `M5` session went in.
pub const VP_M5: &str = "vp_m5";
/// `STRUCTURE.CONFLUENCE`: the window's volume bases when they mix —
/// `CREON_OFFHOURS_FOLDED <n> / KIS_REGULAR <m>` (the creon archive folds the
/// KRX off-hours closing-price trades into the prior-close and close bins, af
/// SB-43c 2026-10-13); absent once the window holds `M1` sessions only.
pub const VP_BASIS: &str = "vp_basis";
/// `vp_m5`: an `M5` session's levels are read as bands ([`M5_RANGE_ATR`], SB-61).
pub const VP_M5_LINE: &str =
    "M5 기원 POC·VA·HVN·LVN 을 띠로 읽음 — 양쪽 ½ × M5 봉 범위 중앙값(0.057 × D1-ATR, 실측, SB-61)";
/// The median `M5` bar range as a share of the D1 ATR (af 2026-10-13, measured on the
/// creon 5-minute archive: 113 KR names, 23,040 sessions 2025-09..2026-09, continuous-session
/// bars; deciles 0.028 · 0.057 · 0.114 at 10/50/90 %). An `M5` bar's volume is spread evenly over
/// its range, so a level read off `M5` sessions is known to about half that range either side:
/// the band SB-61 asks.
pub const M5_RANGE_ATR: f64 = 0.057;
/// The level engine's recent session-profile window, sessions (STR-32 §1-1 E2 ③).
pub const VP_WINDOW_SESSIONS: usize = 60;
/// The evidence label of the [`VP_WINDOW_SESSIONS`] window.
const VP_WINDOW_LABEL: &str = "60s";
/// `STRUCTURE.CONFLUENCE`: the bar end the bands were judged at (the fact's
/// `occurred_at`, stated so a position's zone machine can read only what was
/// published after its fill — c2 SB-74 B).
pub const CONF_AS_OF_NS: &str = "conf_as_of_ns";
/// `STRUCTURE.CONFLUENCE`: per instrument and runner run, bumped only when the
/// listed bands change materially: a band id appears or goes, a listed edge
/// moves at least [`CONF_GENERATION_EDGE_ATR`] D1-ATRs from its value at the
/// last bump, or a band turns `BROKEN`/`FLIPPED` (c2 SB-74, agreed with af
/// 2026-10-13).
pub const CONF_GENERATION: &str = "conf_generation";
/// The edge move, in D1-ATRs, that bumps [`CONF_GENERATION`] (`[U]`, the
/// scenario revision threshold c2 SB-74 A adopted).
pub const CONF_GENERATION_EDGE_ATR: f64 = 0.25;
/// `STRUCTURE.CONFLUENCE` per band (`sup<k>_id`, `res<k>_id`, `in_id`): the
/// band's founding structural member as `tf:kind:label` ([`band_id`]) — the
/// same structural band keeps it while intraday evidence joins or leaves.
pub const CONF_BAND_ID: &str = "id";
/// `STRUCTURE.CONFLUENCE` per band: `1` when every member is intraday
/// evidence (never a zone for the position machine, never moves `X`); absent
/// otherwise.
pub const CONF_BAND_INTRADAY_ONLY: &str = "intraday_only";
/// `STRUCTURE.CONFLUENCE`: each anchored VWAP read, `label:anchor session
/// avwap_src=<SESSION_SUMS|D1_PROXY|MIXED> sums=<n>/<m> proxy=<k>/<m>` — how
/// many of its sessions came from stored profiles' sums and how many from the
/// daily bar (no stored profile knowable, or one off the lane's basis),
/// `,`-joined (lead 46 2026-10-13).
pub const AVWAP_ANCHORS: &str = "avwap_anchors";
/// `STRUCTURE.CONFLUENCE`: each anchor not read and why (`CODE: detail`),
/// `; `-joined; absent when every anchor read.
pub const AVWAP_MISSING: &str = "avwap_missing";
/// `STRUCTURE.CONFLUENCE` (an `M15`/`H1` refold): the lane the intraday
/// evidence was read from (`M1`, `INTRA_FROM_M5`, `INTRA_FROM_M15`).
pub const INTRA_RESOLUTION: &str = "intra_resolution";
/// `STRUCTURE.CONFLUENCE` (refold): the intraday evidence kinds folded,
/// `+`-joined (`NONE` without any).
pub const INTRA_SOURCES: &str = "intra_sources";
/// `STRUCTURE.CONFLUENCE` (refold): each intraday item not read and why
/// (`CODE: detail`), `; `-joined; absent when none.
pub const INTRA_MISSING: &str = "intra_missing";
/// A regular session's length (KR 09:00–15:30, US 09:30–16:00): a disclosure
/// before an open's session end belongs to that session (an early close
/// shortens it; the day is then read as full).
const REGULAR_SESSION_NS: i64 = 23_400 * 1_000_000_000;
/// `STRUCTURE.CONFLUENCE`: why `vp_evidence` is not ready (owner 2026-10-13
/// 04:1x: no blanket "unknown", the exact cause).
pub const VP_EVIDENCE_CAUSE: &str = "vp_evidence_cause";
/// `vp_evidence_cause` when the derivation was given no lake to read
/// `volume_profiles.v1` from ([`Derivation::with_volume_profiles`]).
pub const VP_NO_LAKE_CAUSE: &str = "세션 매물대 lake 미지정 — 러너가 volume_profiles 를 \
     읽을 lake 경로를 받지 못했다";
/// `STRUCTURE.CONFLUENCE`: the history still short of the full evidence
/// (`일봉 129/252 · 주봉 26/35`), absent once both are full.
pub const CONF_HISTORY: &str = "conf_history";
/// `STRUCTURE.CONFLUENCE`: each input lane with a bar that is not `HEALTHY`
/// (`D1 DEGRADED ×1 (최근 2026-10-08)`), `; `-joined, absent when none.
pub const CONF_DEGRADED: &str = "conf_degraded";
/// `STRUCTURE.CONFLUENCE`: trend quality (STR-32 §0-2 PB-PULL) in [0, 1],
/// scale 3 — `level_engine::trend_quality`; absent when no component is.
pub const TREND_QUALITY: &str = "trend_quality";
/// `STRUCTURE.CONFLUENCE`: the D1 swing structure (`HH_HL` …), or how many
/// pivots it is short of one.
pub const TREND_D1: &str = "trend_d1";
/// `STRUCTURE.CONFLUENCE`: the W1 swing structure, as [`TREND_D1`].
pub const TREND_W1: &str = "trend_w1";

/// The key of a moving average's slope (ppm over five bars): `D1:EMA21` →
/// `trend_slope_d1_ema21`.
pub fn trend_slope_key(label: &str) -> String {
    format!(
        "trend_slope_{}",
        label.to_ascii_lowercase().replace(':', "_")
    )
}

/// A timeframe's [`TREND_D1`]/[`TREND_W1`] code.
pub fn trend_structure_code(structure: &TfStructure) -> String {
    match structure.structure {
        Some(known) => known.code().to_owned(),
        None => format!(
            "피벗 부족: 고점 {}/2 · 저점 {}/2",
            structure.highs, structure.lows
        ),
    }
}

/// `STRUCTURE.CONFLUENCE`: the hold score's rule (`level_engine::HOLD_RULE`).
pub const HOLD_RULE_KEY: &str = "hold_rule";
/// `STRUCTURE.CONFLUENCE`: approach RVOL (5 bars over the 20 before), scale 3.
pub const HOLD_APPROACH_RVOL: &str = "hold_approach_rvol";
/// `STRUCTURE.CONFLUENCE`: the 5-bar move in D1 ATRs (positive = up), scale 3.
pub const HOLD_MOMENTUM_ATR: &str = "hold_momentum_atr";
/// `STRUCTURE.CONFLUENCE`: the pressure on the bands below, in `[0, 1]`.
pub const HOLD_PRESSURE_DOWN: &str = "hold_pressure_down";
/// `STRUCTURE.CONFLUENCE`: the pressure on the bands above, in `[0, 1]`.
pub const HOLD_PRESSURE_UP: &str = "hold_pressure_up";
/// `STRUCTURE.CONFLUENCE`: the pressure terms left out and why.
pub const HOLD_EXCLUDED: &str = "hold_excluded";
/// Always in `hold_excluded`: v0 reads no market or sector direction.
pub const HOLD_MARKET_EXCLUDED: &str =
    "시장·섹터 방향: v0 미포함(REGIME.COMPOSITE·BREADTH.INTERNALS 는 별도 사실)";

/// Daily bars the full evidence reads: the 52-week high.
pub const CONF_D1_FULL: usize = level_engine::BARS_52W;
/// Weekly bars the full evidence reads: the 30-week average and its slope.
pub const CONF_W1_FULL: usize = 30 + level_engine::MA_SLOPE_BARS;
/// Bands listed on each side of the anchor.
pub const CONF_BANDS_PER_SIDE: usize = 5;
/// Scale of a band's `_strength` value.
pub const CONF_STRENGTH_SCALE: u8 = 3;
/// Prefix of the strongest band holding the anchor.
pub const CONF_INSIDE: &str = "in";

/// The key of `field` of the band named `prefix` (`sup1`, `res3`, `in`).
pub fn conf_key(prefix: &str, field: &str) -> String {
    format!("{prefix}_{field}")
}
/// `SESSION.ACTIVITY` value: the RVOL pace (scale 4).
pub const TICK_RVOL: &str = "tick_rvol";
/// `SESSION.ACTIVITY` code: `CONFIRMED` | `SOFT_ZONE` | `WEAK`.
pub const RVOL_BAND: &str = "rvol_band";
/// `SESSION.ACTIVITY` value: the session's summed turnover (money scale).
pub const SESSION_TURNOVER: &str = "session_turnover";
/// `SESSION.ACTIVITY` value: the turnover floor (money scale).
pub const TURNOVER_FLOOR: &str = "turnover_floor";
/// `SESSION.ACTIVITY` code: where the floor comes from.
pub const TURNOVER_FLOOR_BASIS: &str = "turnover_floor_basis";
/// `SESSION.ACTIVITY` value: the session's summed volume (scale 0).
pub const SESSION_VOLUME: &str = "session_volume";
/// `SESSION.ACTIVITY` value: the regular open of the session the fact
/// describes (scale 0) — the consumer's session check (C12 amendment).
pub const SESSION_START_NS: &str = "session_start_ns";
/// `SESSION.ACTIVITY` code: where the RVOL baseline comes from.
pub const RVOL_BASELINE_BASIS: &str = "rvol_baseline_basis";
/// `rvol_baseline_basis` of a baseline read: the same-source regular
/// sessions (`regular_sessions.rs`).
pub const REGULAR_SESSION_BASELINE: &str = "regular_session";
/// `rvol_baseline_basis` and `turnover_floor_basis` of a denominator no
/// reading could give (`stock_strategy::x1_floor::X1_NOT_READY`).
pub const REGULAR_BASIS_NOT_READY: &str = X1_NOT_READY;

/// The legacy KR fixed turnover floor, 5,000,000,000 KRW
/// (`stockbot/entry/watch/entry_confirm.py:112-120`, `krx_universe.py`
/// `KR_MIN_TURNOVER_KRW`). Not published since 2026-10-05 — the X-1 floor is
/// on the accumulation's basis (module doc, "Session activity") — and kept
/// for the readers that still name it.
pub const KR_TURNOVER_FLOOR_KRW: i64 = 5_000_000_000;
/// The legacy US turnover floor, 10,000,000 USD of the consolidated day
/// (`US_SCAN_MIN_ADV_USD`, `stockbot/strategies/us_scan.py:152`) — now the
/// threshold the US X-1 floor scales (`stock_strategy::x1_floor`); kept for
/// the readers that still name it.
pub const US_TURNOVER_FLOOR_USD: i64 = 10_000_000;

/// Daily bars the breakout needs before it publishes: the shorter of the two
/// detectors' own histories (`RECTANGLE_MIN_BARS`, `MOMENTUM_52W_MIN_BARS`).
pub const BREAKOUT_WARMUP: usize = if RECTANGLE_MIN_BARS < MOMENTUM_52W_MIN_BARS {
    RECTANGLE_MIN_BARS
} else {
    MOMENTUM_52W_MIN_BARS
};

/// Daily bars after the last cut `STRUCTURE.SETUPS` judges from: the setups
/// judge's minimum (`stock_analysis::scan_setups::LOOKBACK`, lead 46 C1-1);
/// short of it the fact states why.
pub const SETUPS_WARMUP: usize = stock_analysis::scan_setups::LOOKBACK;
/// Daily bars the setups scan reads at most (`stock_analysis::scan_setups`).
pub const SETUPS_WINDOW: usize = stock_analysis::scan_setups::SCAN_WINDOW;

/// The key of one pair's field in `STRUCTURE.SETUPS`: `<id>__<field>`, `<id>`
/// = `stock_data::screen::setups::fact_id(setup, timing)` (e.g.
/// `a2_box_breakout_t2__entry`) — the lake's `scan_setup__<id>__<field>`
/// without its set prefix (`stock_analysis::setup_facts`).
pub fn setup_key(id: &str, field: &str) -> String {
    format!("{id}__{field}")
}

/// Wilder ATR period of `FEATURE.atr_14` (`feature_registry.rs` `atr_14`).
pub const ATR_PERIOD: usize = 14;
/// Window of `FEATURE.avg_volume_20` and of the RVOL baseline.
const VOLUME_WINDOW: usize = 20;
/// The `M15` re-measurement grid (module doc, "Session activity").
const M15_NS: i64 = 15 * 60 * 1_000_000_000;
/// Most decimals a statistic is published with ([`fixed_from_stat`]).
const STAT_SCALE_CAP: u8 = 6;

const PRINTS: &str = "OHLCV.S1";
/// A minute tape's completed bars (`lake_tail.rs`, "The minute tape").
const MINUTES: &str = "OHLCV.M1";
const HOURS: &str = "OHLCV.H1";
const QUARTERS: &str = "OHLCV.M15";

/// The money scale a market's session turnover and X-1 floor are published
/// at: KRW is whole won (KRX `ACC_TRDVAL`, `python/stockbot_io/README.md`),
/// USD is cents.
pub const fn money_scale(market: MarketId) -> u8 {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 2,
    }
}

/// The RVOL denominator of one instrument's session (module doc, "Session
/// activity").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaselineTerms {
    /// The mean regular-session volume of the past sessions read
    /// (`regular_sessions.rs`), as a statistic ([`fixed_from_stat`]).
    Ready(Fixed),
    /// No reading could give it: the fact carries no `tick_rvol`.
    NotReady,
}

/// The X-1 floor of one instrument's session (module doc, "Session
/// activity").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorTerms {
    /// The floor at the market's [`money_scale`], rounded up — a session total
    /// at or above it is at or above the floor — and its basis code
    /// (`stock_strategy::x1_floor::X1Basis::code`).
    Ready {
        /// Whole units of the money scale.
        floor_raw: i64,
        /// `turnover_floor_basis`.
        basis: &'static str,
    },
    /// No reading could give it: the fact carries no `turnover_floor`.
    NotReady,
}

/// What one instrument's session is measured against (module doc, "Session
/// activity"), set by the runner from the past sessions' regular totals
/// ([`Derivation::set_session_inputs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionInputs {
    pub baseline: BaselineTerms,
    pub floor: FloorTerms,
}

impl SessionInputs {
    /// Neither denominator known: what a session without inputs publishes.
    pub const NOT_READY: SessionInputs = SessionInputs {
        baseline: BaselineTerms::NotReady,
        floor: FloorTerms::NotReady,
    };

    /// The inputs of a `market` session from the readings of
    /// `regular_sessions.rs`: the baseline's mean as a statistic, the floor
    /// rounded up onto the market's money scale. A reading that cannot be
    /// stated (a non-positive or non-finite number) is refused.
    pub fn from_readings(
        market: MarketId,
        baseline: &super::regular_sessions::RvolBaseline,
        floor: &X1Floor,
    ) -> Result<SessionInputs> {
        let baseline = match baseline {
            super::regular_sessions::RvolBaseline::Ready { mean_volume, .. } => {
                if !(mean_volume.is_finite() && *mean_volume > 0.0) {
                    return Err(contract(format!(
                        "an RVOL baseline of {mean_volume} is not a volume"
                    )));
                }
                BaselineTerms::Ready(fixed_from_stat(*mean_volume)?)
            }
            super::regular_sessions::RvolBaseline::NotReady { .. } => BaselineTerms::NotReady,
        };
        let floor = match floor {
            X1Floor::Ready(reading) => {
                let unit = 10_f64.powi(i32::from(money_scale(market)));
                let raw = (reading.value * unit).ceil();
                if !(1.0..9.0e18).contains(&raw) {
                    return Err(contract(format!(
                        "an X-1 floor of {} is not a money amount",
                        reading.value
                    )));
                }
                #[allow(clippy::cast_possible_truncation)]
                FloorTerms::Ready {
                    floor_raw: raw as i64,
                    basis: reading.basis.code(),
                }
            }
            X1Floor::NotReady(_) => FloorTerms::NotReady,
        };
        Ok(SessionInputs { baseline, floor })
    }
}

/// Every ready X-1 floor's basis code, as the derivation's own `&'static`.
pub(crate) fn x1_basis(code: &str) -> Option<&'static str> {
    [
        X1Basis::RegularQuantileRecalibrated,
        X1Basis::RegularQuantileClampedLow,
        X1Basis::RegularQuantileClampedHigh,
        X1Basis::RegularVolumeShareOfThreshold,
    ]
    .into_iter()
    .map(X1Basis::code)
    .find(|known| *known == code)
}

/// Calendar days of session inputs a derivation keeps before the latest
/// session it was given one for ([`Derivation::set_session_inputs`]): the
/// session being accumulated and its predecessors over a long weekend.
pub const INPUT_SESSIONS_KEPT_DAYS: u64 = 10;

// ── state ────────────────────────────────────────────────────────────────────

/// The per-instrument derivation (module doc).
pub struct Derivation {
    /// `(market code, capability)` → the route and provider it publishes on.
    routes: BTreeMap<(&'static str, &'static str), (String, ProviderId)>,
    /// Boot calendar per market code with a derived route.
    calendars: BTreeMap<&'static str, Arc<dyn MarketCalendar + Send + Sync>>,
    /// From this instant on every `S1` bar the feed printed reaches the views
    /// this derivation is fed.
    tape_from_ns: i64,
    /// The tape each market's session activity accumulates: `S1`, or `M1`
    /// where the lanes take the minute tape.
    tapes: BTreeMap<&'static str, Timeframe>,
    instruments: BTreeMap<String, Instrument>,
    /// The latest `M15` boundary each market was re-measured at.
    boundaries: BTreeMap<&'static str, i64>,
    /// The ACCUMULATE market-direction gate (`derive_acc.rs`).
    benchmark: BenchmarkGate,
    /// Each board's benchmark, `(market, board, instrument)` (SB-56: a KR name's relative
    /// strength is read against its own board's index — KOSPI, KOSDAQ); context, never
    /// universe ([`Derivation::is_benchmark`]).
    board_benchmarks: Vec<(MarketId, String, String)>,
    /// The §3-2 grade (`derive_acc.rs`).
    grade: HiddenGemGrade,
    /// The trading-day axis (`derive_acc.rs`).
    axis: TradingDayAxis,
    /// The weekly tranche schedule (`derive_acc.rs`).
    schedule: TrancheSchedule,
    /// The market regime and breadth (`derive_regime.rs`).
    regime: MarketRegime,
    /// What each instrument's session is measured against, by instrument and
    /// session date ([`Derivation::set_session_inputs`]).
    inputs: BTreeMap<(String, chrono::NaiveDate), SessionInputs>,
    /// The KR setups' regular-session days (module doc, "Setups";
    /// [`Derivation::with_regular_session_values`]).
    regular: RegularSessionValueBook,
    /// The stored session profiles (module doc, "Confluence";
    /// [`Derivation::with_volume_profiles`]).
    vp: VolumeProfileBook,
    /// The last [`Derivation::refresh_volume_profiles`] failure, `None` once
    /// one succeeds.
    vp_error: Option<String>,
    /// Per instrument, the `available_at_ns` of its earnings and material
    /// disclosures ([`Derivation::set_event_anchors`]): the anchored VWAP's
    /// `disclosure` anchor.
    event_anchors: BTreeMap<String, Vec<i64>>,
    /// Per market code, why no disclosure reaches the anchored VWAP there
    /// ([`Derivation::set_event_source`]); absent = fed.
    event_unfed: BTreeMap<&'static str, String>,
    /// Per instrument, F4's adverse filings ([`Derivation::set_adverse_days`], FLOW-1018 §1-5);
    /// absent = none stated (F4 `EVENTS_UNSTATED`).
    adverse: BTreeMap<String, AdverseDays>,
    /// Per instrument, F4's quality gate ([`Derivation::set_f4_quality`], FLOW-1018 §1-5 ②);
    /// absent = not stated (F4 `QUALITY_UNSTATED`).
    f4_quality: BTreeMap<String, bool>,
    /// Per instrument and session, its newest 20 known past sessions' cumulative regular
    /// profiles, or why none (`<code>:<why>`) ([`Derivation::set_tod_profiles`]).
    tod_profiles:
        BTreeMap<(String, chrono::NaiveDate), std::result::Result<Vec<TodProfile>, String>>,
}

/// One past session's cumulative regular volume per 30-minute step
/// (`regular_sessions.rs` `RegularDay::profile`).
pub type TodProfile = [i64; super::regular_sessions::PROFILE_STEPS];

/// The daily setups judgment an intraday one extends (module doc, "Intraday setups").
#[derive(Debug)]
struct SetupsWindow {
    /// The kernel lane judged, oldest first (the daily facts' price basis, the regular volume).
    bars: Vec<Bar>,
    /// The session judged.
    day: chrono::NaiveDate,
    /// Why it was not judged; `None` = judged.
    unjudged: Option<String>,
    available_at_ns: i64,
    quality: Quality,
    read_set: [u8; 32],
}

impl core::fmt::Debug for Derivation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Derivation")
            .field("routes", &self.routes)
            .field("markets", &self.calendars.keys().collect::<Vec<_>>())
            .field("tape_from_ns", &self.tape_from_ns)
            .field("instruments", &self.instruments.len())
            .field("boundaries", &self.boundaries)
            .finish()
    }
}

#[derive(Clone, Debug)]
struct Instrument {
    market: MarketId,
    daily: Option<Daily>,
    session: Option<SessionTrack>,
    /// `(occurred, revision)` of the latest `S1` bar taken.
    last_print: Option<(i64, u32)>,
    /// `(occurred, revision)` of the latest `H1` bar taken.
    last_hour: Option<(i64, u32)>,
    /// The daily evidence an `H1` bar re-folds (`STRUCTURE.CONFLUENCE`).
    confluence: Option<Confluence>,
    /// The long tiers an `H1` or `M15` bar reads again (`STRUCTURE.TIERS`).
    tiers: Option<DailyTiers>,
    /// The fact last published per capability.
    published: BTreeMap<&'static str, NormalizedFact>,
    /// The confluence's generation and the bands it was bumped on
    /// ([`CONF_GENERATION`]).
    conf_gen: Option<ConfGen>,
    /// The bar and daily state the confluence was last re-folded on (`intraday_confluence`):
    /// a view repeating them — the instrument's own derived fact drained back — folds nothing.
    last_refold: Option<RefoldKey>,
    /// The inputs of the last intraday tiers read ([`Derivation::intraday_tiers`]).
    last_tiers: Option<TiersKey>,
    /// The inputs of the last intraday setups judgment ([`Derivation::intraday_setups`]).
    last_setups: Option<SetupsKey>,
    /// The latest daily setups judgment (module doc, "Intraday setups").
    setups_window: Option<Arc<SetupsWindow>>,
}

/// `(bar capability, occurred, revision, daily key)` of an intraday confluence re-fold.
type RefoldKey = (&'static str, i64, u32, (u64, u64, u64, u64, u64, u64, u64));

/// What an intraday tiers read depends on (RUNNER-LOOP-1020 B4): the bar it reads (capability,
/// end, revision), the `H1` and `M15` lanes' generations (any bar of either, a revision
/// included), the daily key (the held long tiers are the daily's). The same inputs give the same
/// datum, which `publish` would not publish again — the read is skipped instead of repeated on
/// every view the instrument drains (each derived fact's view carries the bar).
type TiersKey = (&'static str, i64, u32, u64, u64, Option<DailyKey>);

/// What an intraday setups judgment depends on (B4): the `M15` bar (end, revision), the lane's
/// generation, the held daily window (its read set and session), the daily key (the ex-date
/// cut), and the session's time-of-day profile as held (absent, refused, or how many).
type SetupsKey = (
    i64,
    u32,
    u64,
    [u8; 32],
    chrono::NaiveDate,
    Option<DailyKey>,
    Option<usize>,
);

/// [`Daily::key`]'s type.
type DailyKey = (u64, u64, u64, u64, u64, u64, u64);

/// A confluence generation and the listed bands at its bump: `(id, lo, hi,
/// state)` raw.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ConfGen {
    generation: u64,
    bands: Vec<(String, i64, i64, &'static str)>,
}

impl ConfGen {
    /// The generation after `listed`: the same one unless the listed bands
    /// changed materially against the bump's (module doc of [`CONF_GENERATION`]).
    fn next(
        prior: Option<&ConfGen>,
        listed: Vec<(String, i64, i64, &'static str)>,
        edge: i64,
    ) -> ConfGen {
        let Some(prior) = prior else {
            return ConfGen {
                generation: 1,
                bands: listed,
            };
        };
        // Two listed bands can share an id (both founded on a `D1:pivot:swing_high`): a band is
        // keyed by its id and which of that id's bands it is, in list order. Compared against
        // every same-id band, one band's edge "moved" to its namesake's on every call, the
        // generation bumped each time, and the refold re-published itself on every drain —
        // 2,161 KR instruments for 32 rounds at the 10-20 boot (DERIVATION_UNSETTLED).
        type Keyed<'b> = BTreeMap<(&'b str, usize), (i64, i64, &'static str)>;
        fn keyed<'a>(bands: &'a [(String, i64, i64, &'static str)]) -> Keyed<'a> {
            let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
            bands
                .iter()
                .map(|(id, lo, hi, state)| {
                    let nth = seen.entry(id.as_str()).or_insert(0);
                    let key = (id.as_str(), *nth);
                    *nth += 1;
                    (key, (*lo, *hi, *state))
                })
                .collect()
        }
        let now = keyed(&listed);
        let was = keyed(&prior.bands);
        let moved = now.iter().any(|(key, (lo, hi, state))| {
            was.get(key).is_some_and(|(was_lo, was_hi, was_state)| {
                (lo - was_lo).abs() >= edge
                    || (hi - was_hi).abs() >= edge
                    || (state != was_state && matches!(*state, "BROKEN" | "FLIPPED"))
            })
        });
        let same_ids = now.len() == was.len() && now.keys().all(|key| was.contains_key(key));
        if moved || !same_ids {
            ConfGen {
                generation: prior.generation + 1,
                bands: listed,
            }
        } else {
            prior.clone()
        }
    }
}

impl Instrument {
    fn new(market: MarketId) -> Instrument {
        Instrument {
            market,
            daily: None,
            session: None,
            last_print: None,
            last_hour: None,
            confluence: None,
            tiers: None,
            published: BTreeMap::new(),
            conf_gen: None,
            last_refold: None,
            last_tiers: None,
            last_setups: None,
            setups_window: None,
        }
    }
}

/// What one completed daily bar gave the level engine: the evidence an `H1`
/// bar folds again with its own zones.
#[derive(Clone, Debug)]
struct Confluence {
    /// The W1/D1 evidence (`level_engine::daily_evidence`).
    evidence: Vec<Evidence>,
    /// The daily `ATR(14)` the bands are measured in.
    atr: AtrValue,
    /// Start of the daily lane's first bar: an `H1` bar before it lies
    /// before the lane's last price cut.
    lane_from_ns: i64,
    /// `conf_history`, when the lanes are short of the full evidence.
    history: Option<String>,
    /// The daily and weekly lanes' `conf_degraded` causes.
    degraded: Vec<String>,
    /// The day's trend quality.
    trend: TrendQuality,
    /// What presses on the bands from the daily lane (the hold score).
    hold: HoldInputs,
    /// What the stored session profiles gave (their evidence is in `evidence`).
    vp: VpStatus,
    /// The anchored VWAPs' sums through the day (an intraday refold adds the
    /// session's bars) — their evidence is made at each fold, not held.
    anchors: Vec<AnchorVwap>,
    /// Each anchor not read and why (`avwap_missing`).
    anchors_missing: Vec<String>,
    /// The day's `volume_basis` (the hold terms read the volume lane): an
    /// intraday refold carries the daily fact's, as it carries its hold.
    volume_basis: &'static str,
}

/// What [`Derivation::daily_levels`] reads besides the lanes.
pub(crate) struct LevelSources<'a> {
    /// The stored session profiles.
    pub(crate) vp: &'a VolumeProfileBook,
    /// The book's last refresh failure.
    pub(crate) vp_error: Option<&'a str>,
    /// The instrument's disclosure anchors (`available_at_ns`, ascending).
    pub(crate) event_anchors: Option<&'a Vec<i64>>,
    /// Why no disclosure reaches the market's anchored VWAPs, when so.
    pub(crate) event_unfed: Option<&'a str>,
}

/// The daily confluence's evidence ([`Derivation::daily_levels`]).
pub(crate) struct DailyLevels {
    /// The level engine's daily evidence and the session profiles' window.
    pub(crate) evidence: Vec<Evidence>,
    /// The day's trend quality.
    pub(crate) trend: TrendQuality,
    /// What presses on the bands.
    pub(crate) hold: HoldInputs,
    /// What the session profiles gave.
    pub(crate) vp: VpStatus,
    /// The anchored VWAPs through the day.
    pub(crate) anchors: Vec<AnchorVwap>,
    /// Each anchor not read and why.
    pub(crate) anchors_missing: Vec<String>,
    /// The anchored VWAPs as evidence through the day.
    pub(crate) avwap: Vec<Evidence>,
}

/// The factory's level input of a band set (`lifecycle::factory::v2`): the
/// support bands `sup1`…`sup5`, nearest first, with the strength at scale 3 as
/// the fact publishes it — what `discovery.rs` reads back from the runner's
/// `STRUCTURE.CONFLUENCE`, made from the set itself for a reader that holds no
/// fact (the desk).
pub fn level_input_of(set: &BandSet) -> Result<LevelInput> {
    let mut bands = Vec::new();
    for (k, band) in set
        .supports_nearest()
        .into_iter()
        .take(CONF_BANDS_PER_SIDE)
        .enumerate()
    {
        let strength =
            (band.strength * 10f64.powi(i32::from(CONF_STRENGTH_SCALE))).round_ties_even();
        if !strength.is_finite() || strength.abs() >= i64::MAX as f64 {
            return Err(contract(format!(
                "a confluence band's strength {} is not a number",
                band.strength
            )));
        }
        let tfs: Vec<&str> = band.tfs.iter().map(|tf| tf.code()).collect();
        bands.push(LevelBand {
            k: u8::try_from(k + 1).map_err(|_| contract("five bands a side"))?,
            lo: band.lo,
            hi: band.hi,
            strength: strength as i64,
            evidence_n: u32::try_from(band.evidence.len())
                .map_err(|_| contract("a confluence band's evidence count overflows"))?,
            state: LevelBandState::parse(band.state.code())
                .ok_or_else(|| contract(format!("band state {}", band.state.code())))?,
            tfs: tfs.join("+"),
        });
    }
    Ok(LevelInput::Bands(bands))
}

/// One anchored VWAP held through the day (module doc, "Confluence").
#[derive(Clone, Debug)]
pub(crate) struct AnchorVwap {
    /// `swing_low_d1`, …, `breakout_day`, `disclosure`.
    label: &'static str,
    /// The anchor session.
    session: chrono::NaiveDate,
    /// The sums from the anchor session's open through the day, on the
    /// lane's scale.
    sums: VwapSums,
    /// Sessions summed, and of them those read from the daily bar.
    sessions: usize,
    proxied: usize,
}

/// What the stored session profiles gave one completed day
/// (`STRUCTURE.CONFLUENCE`, module doc "Confluence").
#[derive(Clone, Debug, Default)]
pub(crate) struct VpStatus {
    /// `None` when the window folded at least one session; else the exact cause.
    cause: Option<String>,
    /// `M1`, `M5` or `M1+M5` of the sessions folded.
    bar_source: Option<&'static str>,
    /// Sessions folded in.
    sessions: usize,
    /// Sessions in the window (the lane's last [`VP_WINDOW_SESSIONS`]).
    window: usize,
    /// Sessions held but left out: not on the lane's price basis or scale, or
    /// a grid the window's does not divide.
    off_basis: usize,
    /// Sessions folded from the creon `M5` archive (KRX off-hours closing-price
    /// trades folded into its first and last bars) and from KIS `M1` (the
    /// regular session only) — `vp_basis`.
    folded_m5: usize,
    regular_m1: usize,
}

/// What one completed daily bar gave: the levels an `H1` bar re-anchors.
#[derive(Clone, Copy, Debug)]
struct Daily {
    /// Dependency versions of the whole daily and weekly lanes, not just their
    /// tails, and of the price basis of a lane a ledger row reaches
    /// (`PriceBasisBook::stamp`; 0 for one no row reaches), and the factor the
    /// lane was carried forward by this session (LIVE-12 4/4; 0 for none), and
    /// the KR regular-session days knowable at the view
    /// (`RegularSessionValueBook::stamp`; 0 off KR or without setups), and the
    /// stored session profiles knowable at the view
    /// (`VolumeProfileBook::stamp`; 0 without a confluence route).
    key: (u64, u64, u64, u64, u64, u64, u64),
    provenance: BarProvenance,
    /// D1 and prior-W1 identities that produced the cached levels.
    zone_inputs: [u8; 32],
    /// `ATR(14)` and the key levels built with it, when the lane had one.
    levels: Option<(AtrValue, KeyLevels)>,
    /// The first ex-date past the day of an action that re-bases the lane
    /// ([`DailyLane::next_rebase`]): an hour of that session or later is not
    /// on the levels' basis.
    next_rebase: Option<chrono::NaiveDate>,
}

/// One instrument's session accumulation. The latest `S1` bar is held apart
/// from the others so that its correction can replace it.
#[derive(Clone, Debug)]
struct SessionTrack {
    /// Every bar but the latest.
    base: SessionAccumulator,
    /// Worst quality of the bars `base` admitted into its held session.
    base_worst: Quality,
    /// Latest availability among them.
    base_available: Option<i64>,
    /// The latest bar.
    tail: Option<HeldBar>,
    /// Regular open of the latest session a served bar could not be read in:
    /// that session's sums miss it.
    hole: Option<i64>,
}

/// The held session with the latest bar in it.
struct Totals {
    accumulator: SessionAccumulator,
    worst: Quality,
    available: Option<i64>,
}

impl SessionTrack {
    fn new(market: MarketId, tape: Timeframe) -> Result<SessionTrack> {
        Ok(SessionTrack {
            base: SessionAccumulator::new(market, tape)?,
            base_worst: Quality::Healthy,
            base_available: None,
            tail: None,
            hole: None,
        })
    }

    /// Adds `bar` to the base, resetting the quality and availability when
    /// it opened another session.
    fn fold(&mut self, bar: &HeldBar, calendar: &dyn MarketCalendar) -> Result<SessionAdmission> {
        let before = self.base.session_start_ns();
        let admission = self.base.push(&bar.bar, calendar)?;
        if self.base.session_start_ns() != before {
            self.base_worst = Quality::Healthy;
            self.base_available = None;
        }
        if admission == SessionAdmission::Admitted {
            self.base_worst = worse_of(self.base_worst, bar.provenance.quality);
            self.base_available = Some(
                self.base_available
                    .map_or(bar.provenance.available_at_ns, |held| {
                        held.max(bar.provenance.available_at_ns)
                    }),
            );
        }
        Ok(admission)
    }

    /// The track with `bar` taken — as a new latest bar (the held one joins
    /// the base) or as a `correction` of the held one — and whether the
    /// session admitted it. A bar the accumulator refuses changes nothing.
    fn take(
        &self,
        bar: HeldBar,
        correction: bool,
        calendar: &dyn MarketCalendar,
    ) -> Result<(SessionTrack, SessionAdmission)> {
        let mut next = self.clone();
        if !correction && let Some(held) = next.tail.take() {
            next.fold(&held, calendar)?;
        }
        let admission = next.base.clone().push(&bar.bar, calendar)?;
        next.tail = Some(bar);
        Ok((next, admission))
    }

    fn totals(&self, calendar: &dyn MarketCalendar) -> Result<Totals> {
        let mut probe = self.clone();
        if let Some(held) = probe.tail.take() {
            probe.fold(&held, calendar)?;
        }
        Ok(Totals {
            accumulator: probe.base,
            worst: probe.base_worst,
            available: probe.base_available,
        })
    }
}

// ── construction ─────────────────────────────────────────────────────────────

impl Derivation {
    /// The derivation of every route `truth` declared derived
    /// (`RuntimeComposition::with_derived_facts`), against its boot calendars,
    /// reading `bars`' lanes.
    ///
    /// `tape_from_ns` is the instant from which every `S1` bar the feed
    /// printed reaches the views this derivation is fed — the start of the
    /// replayed journal, or the feed's first subscription. A session that
    /// opened before it is published `DEGRADED` (module doc).
    ///
    /// Refused: nothing declared, a declared capability this module does not
    /// derive, and a store that can never hold what a declared capability
    /// reads — a `D1` lane shorter than the breakout's live window
    /// (`MOMENTUM_52W_MIN_BARS + QUEUE_TTL_TRADING_DAYS`), than the setups
    /// scan's window ([`SETUPS_WINDOW`]), than the longest
    /// moving-average level (`MA_LEVEL_PERIODS`) for the zones, or than a
    /// feature's own window (the session activity reads no `D1` bar: its
    /// inputs are the runner's, [`Derivation::set_session_inputs`]); no `W1`
    /// lane of at least
    /// `WEEKLY_MIN_WEEKS` for the zones. A store short of history is not a
    /// fault — its facts wait for the warmup — but one that can never hold it
    /// would leave a capability missing forever.
    pub fn new(truth: &RuntimeComposition, bars: &BarStore, tape_from_ns: i64) -> Result<Self> {
        let mut routes = BTreeMap::new();
        let mut calendars = BTreeMap::new();
        for declared in truth.derived_routes() {
            let capability = DERIVED_CAPABILITIES
                .into_iter()
                .chain(derive_acc::DERIVED_CAPABILITIES)
                .chain(derive_regime::DERIVED_CAPABILITIES)
                .find(|known| *known == declared.capability.as_str())
                .ok_or_else(|| {
                    contract(format!(
                        "{} is declared derived and nothing here derives it",
                        declared.capability
                    ))
                })?;
            calendars
                .entry(declared.market.code())
                .or_insert_with(|| truth.calendar_handle(declared.market));
            routes.insert(
                (declared.market.code(), capability),
                (declared.route, declared.provider),
            );
        }
        if routes.is_empty() {
            return Err(contract("no derived route is declared"));
        }
        let declares = |capability: &str| routes.keys().any(|(_, derived)| *derived == capability);
        let mut daily_need = 0;
        if declares(ATR_14) {
            daily_need = daily_need.max(ATR_PERIOD + 1);
        }
        if declares(AVG_VOLUME_20) {
            daily_need = daily_need.max(VOLUME_WINDOW);
        }
        if declares(BREAKOUT) {
            daily_need = daily_need.max(MOMENTUM_52W_MIN_BARS + QUEUE_TTL_TRADING_DAYS as usize);
        }
        if declares(SETUPS) {
            // The scan's whole window, not only its lookback: a store that keeps
            // fewer bars would judge every lane on a shorter window than the
            // lake's run, and the weekly setup (A8) reads its 60 weeks.
            daily_need = daily_need.max(SETUPS_WINDOW);
        }
        if declares(derive_acc::BENCHMARK_GATE) {
            daily_need = daily_need.max(derive_acc::SLOW_WINDOW);
        }
        if declares(derive_acc::HIDDEN_GEM_GRADE) {
            daily_need = daily_need.max(stock_strategy::accumulate::chart::LOOKBACK);
        }
        if declares(ZONES) {
            let longest = MA_LEVEL_PERIODS.into_iter().max().unwrap_or(0);
            daily_need = daily_need.max(longest).max(ATR_PERIOD + 1);
            if bars
                .capacity(Timeframe::W1)
                .is_none_or(|held| held < WEEKLY_MIN_WEEKS)
            {
                return Err(contract(format!(
                    "{ZONES} reads weekly swings: the bar store must keep at least \
                     {WEEKLY_MIN_WEEKS} W1 bars"
                )));
            }
        }
        if declares(derive_regime::REGIME) {
            daily_need = daily_need.max(stock_data::regime::MIN_TREND_BARS);
        }
        if declares(derive_regime::BREADTH) {
            // The 252-session new highs and lows, judged on one more.
            daily_need = daily_need.max(253);
        }
        if declares(TIERS) {
            // The slope's EMA and its five bars; the zones need an ATR.
            daily_need = daily_need
                .max(tiers::SLOPE_EMA + tiers::SLOPE_BARS + 1)
                .max(ATR_PERIOD + 1);
        }
        if declares(CONFLUENCE) {
            // The 52-week high and the 200-day average are evidence; a store
            // that keeps fewer bars would never list them.
            daily_need = daily_need.max(level_engine::BARS_52W).max(ATR_PERIOD + 1);
            if bars
                .capacity(Timeframe::W1)
                .is_none_or(|held| held < WEEKLY_MIN_WEEKS)
            {
                return Err(contract(format!(
                    "{CONFLUENCE} reads weekly zones: the bar store must keep at least                      {WEEKLY_MIN_WEEKS} W1 bars"
                )));
            }
        }
        if daily_need > 0
            && bars
                .capacity(Timeframe::D1)
                .is_none_or(|held| held < daily_need)
        {
            return Err(contract(format!(
                "the declared derivations read {daily_need} D1 bars: the bar store keeps {:?}",
                bars.capacity(Timeframe::D1)
            )));
        }
        Ok(Derivation {
            routes,
            calendars,
            tape_from_ns,
            tapes: MarketId::ALL
                .into_iter()
                .map(|market| {
                    let tape = match truth.lane_source(market) {
                        Some(Timeframe::M1) => Timeframe::M1,
                        _ => Timeframe::S1,
                    };
                    (market.code(), tape)
                })
                .collect(),
            instruments: BTreeMap::new(),
            boundaries: BTreeMap::new(),
            benchmark: BenchmarkGate::default(),
            board_benchmarks: Vec::new(),
            grade: HiddenGemGrade::default(),
            axis: TradingDayAxis::default(),
            schedule: TrancheSchedule::default(),
            regime: MarketRegime::default(),
            inputs: BTreeMap::new(),
            regular: RegularSessionValueBook::default(),
            vp: VolumeProfileBook::default(),
            vp_error: None,
            event_anchors: BTreeMap::new(),
            event_unfed: BTreeMap::new(),
            adverse: BTreeMap::new(),
            f4_quality: BTreeMap::new(),
            tod_profiles: BTreeMap::new(),
        })
    }

    /// Names the canonical lake the KR setups' regular-session days are read from
    /// (`regular_session_values.v1`, module doc "Setups"), nothing read yet
    /// ([`Derivation::refresh_regular_session_values`]). Without one every KR session from the
    /// KRX after-market's first is unknown: no KR window that reads one is judged.
    pub fn with_regular_session_values(mut self, lake_root: Option<PathBuf>) -> Self {
        self.regular = RegularSessionValueBook::from_lake(lake_root);
        self
    }

    /// Reads again the KR `regular_session_values` partitions whose committed generation moved;
    /// the partitions read, each with its generation. `Err` names what could not be read; what
    /// was read stays.
    pub fn refresh_regular_session_values(
        &mut self,
    ) -> std::result::Result<Vec<(String, u64)>, String> {
        self.regular.refresh(&[MarketId::Kr])
    }

    /// Names the canonical lake the stored session profiles are read from
    /// (`volume_profiles.v1`, module doc "Confluence"), nothing read yet
    /// ([`Derivation::refresh_volume_profiles`]). Without one `vp_evidence` is
    /// `NOT_READY` with [`VP_NO_LAKE_CAUSE`].
    pub fn with_volume_profiles(mut self, lake_root: Option<PathBuf>) -> Self {
        self.vp = VolumeProfileBook::from_lake(lake_root);
        self
    }

    /// Reads again the `volume_profiles` month partitions of the markets with a
    /// derived `STRUCTURE.CONFLUENCE` route whose committed generation moved;
    /// the partitions read, each with its generation. `Err` names what could
    /// not be read; what was read stays, and the cause is published until a
    /// refresh succeeds.
    pub fn refresh_volume_profiles(&mut self) -> std::result::Result<Vec<(String, u64)>, String> {
        let markets: Vec<MarketId> = [MarketId::Kr, MarketId::Us]
            .into_iter()
            .filter(|market| self.route(*market, CONFLUENCE).is_some())
            .collect();
        let read = self.vp.refresh(&markets);
        self.vp_error = read.as_ref().err().cloned();
        read
    }

    /// Sets `instrument`'s earnings and material disclosures by when each was
    /// knowable (`available_at_ns`) — the anchored VWAP's `disclosure` anchor
    /// is the latest knowable at the view, from the session it falls in (one
    /// during a regular session) or the next (one after the close or before
    /// the open), never from its calendar date. The same list again is
    /// nothing; another re-derives the instrument's day.
    pub fn set_event_anchors(&mut self, instrument: &str, mut available_at_ns: Vec<i64>) {
        available_at_ns.sort_unstable();
        available_at_ns.dedup();
        if available_at_ns.is_empty() {
            self.event_anchors.remove(instrument);
        } else {
            self.event_anchors
                .insert(instrument.to_owned(), available_at_ns);
        }
    }

    /// FLOW-1018 §1-5: `instrument`'s adverse filings the setups judge reads for F4
    /// (`stock_features::disclosure_readings::adverse_reduce_days`, the runner's, over the
    /// disclosure source the gate reads). The same again is nothing; another re-derives the
    /// instrument's day.
    pub fn set_adverse_days(&mut self, instrument: &str, days: AdverseDays) {
        if days == AdverseDays::default() {
            self.adverse.remove(instrument);
        } else {
            self.adverse.insert(instrument.to_owned(), days);
        }
    }

    /// FLOW-1018 §1-5 ② (T1.1): `instrument`'s F4 quality gate the setups judge reads
    /// (`stock_analysis::scan_setups::f4_quality` — the junk filter passed and the cash quality,
    /// the runner's reading of the instrument's `scrin_junk` and `scrin_story` runs); `None` = not
    /// stated. The same again is nothing; another re-derives the instrument's day.
    pub fn set_f4_quality(&mut self, instrument: &str, quality: Option<bool>) {
        match quality {
            Some(quality) => {
                self.f4_quality.insert(instrument.to_owned(), quality);
            }
            None => {
                self.f4_quality.remove(instrument);
            }
        }
    }

    /// States why no disclosure reaches `market`'s anchored VWAPs (`None` =
    /// the runner feeds them, [`Derivation::set_event_anchors`]): the
    /// `disclosure` anchor's cause there names the missing source, not an
    /// absent filing.
    pub fn set_event_source(&mut self, market: MarketId, unfed: Option<String>) {
        match unfed {
            Some(cause) => {
                self.event_unfed.insert(market.code(), cause);
            }
            None => {
                self.event_unfed.remove(market.code());
            }
        }
    }

    /// The instruments of `market` this derivation has seen a view of.
    pub fn instrument_ids(&self, market: MarketId) -> Vec<String> {
        self.instruments
            .iter()
            .filter(|(_, state)| state.market == market)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Sets what `instrument`'s `session` of `market` is measured against
    /// (module doc, "Session activity"; the runner's, from
    /// `regular_sessions.rs`). One value per instrument and session: the same
    /// one again is nothing, another is refused — a session is measured
    /// against one baseline and one floor. Refused also: a market without a
    /// derived `SESSION.ACTIVITY` route, a non-positive baseline or floor, a
    /// floor basis that is not an X-1 one. Inputs of sessions more than
    /// [`INPUT_SESSIONS_KEPT_DAYS`] calendar days before `session` are
    /// forgotten.
    pub fn set_session_inputs(
        &mut self,
        instrument: &str,
        market: MarketId,
        session: chrono::NaiveDate,
        inputs: SessionInputs,
    ) -> Result<()> {
        if self.route(market, SESSION_ACTIVITY).is_none() {
            return Err(contract(format!(
                "{market} derives no {SESSION_ACTIVITY}: no session inputs for {instrument}"
            )));
        }
        if let Some(state) = self.instruments.get(instrument)
            && state.market != market
        {
            return Err(contract(format!(
                "{instrument} is a {} instrument, not {market}",
                state.market
            )));
        }
        let baseline_ok = match inputs.baseline {
            BaselineTerms::Ready(mean) => mean.raw() > 0,
            BaselineTerms::NotReady => true,
        };
        let floor_ok = match inputs.floor {
            FloorTerms::Ready { floor_raw, basis } => floor_raw > 0 && x1_basis(basis).is_some(),
            FloorTerms::NotReady => true,
        };
        if !(baseline_ok && floor_ok) {
            return Err(contract(format!(
                "{instrument} {session}: inputs {inputs:?} are not a baseline and an X-1 floor"
            )));
        }
        let key = (instrument.to_owned(), session);
        match self.inputs.get(&key) {
            Some(held) if *held == inputs => return Ok(()),
            Some(held) => {
                return Err(contract(format!(
                    "{instrument} {session} is already measured against {held:?}, not {inputs:?}"
                )));
            }
            None => {}
        }
        if let Some(oldest) = session.checked_sub_days(chrono::Days::new(INPUT_SESSIONS_KEPT_DAYS))
        {
            self.inputs.retain(|(_, held), _| *held >= oldest);
        }
        self.inputs.insert(key, inputs);
        Ok(())
    }

    /// The market's session tape: `S1`, or `M1` where the lanes take the
    /// minute tape.
    fn tape_of(&self, market: MarketId) -> Timeframe {
        self.tapes
            .get(market.code())
            .copied()
            .unwrap_or(Timeframe::S1)
    }

    /// The tape fact `view` carries for the session activity — the one
    /// [`Derivation::on_view`] sums: the tape fact the view was drained for,
    /// served or not (`truth.rs` `TruthView::tape`; the session totals take
    /// every bar the lanes take), else the served sample of the market's tape
    /// capability on a view drained for anything else. `None` when the market
    /// derives no session activity or the view carries no such fact.
    pub fn session_print<'v>(&self, view: &'v TruthView) -> Option<&'v NormalizedFact> {
        self.route(view.market, SESSION_ACTIVITY)?;
        let capability = match self.tape_of(view.market) {
            Timeframe::M1 => MINUTES,
            _ => PRINTS,
        };
        view.tape.as_ref().or_else(|| {
            view.facts
                .get(&CapabilityId(capability.to_string()))
                .map(AsRef::as_ref)
        })
    }

    /// Whether `instrument`'s `session` has its inputs
    /// ([`Derivation::set_session_inputs`]).
    /// Sets `instrument`'s past sessions' cumulative profiles for `session` (module doc,
    /// "Intraday setups"; the runner's, from `regular_sessions.rs` `tod_profiles_on`), or why
    /// there are none (`(code, number, why)`). Profiles of sessions more than
    /// [`INPUT_SESSIONS_KEPT_DAYS`] calendar days before `session` are forgotten.
    pub fn set_tod_profiles(
        &mut self,
        instrument: &str,
        session: chrono::NaiveDate,
        profiles: std::result::Result<Vec<TodProfile>, (&'static str, i64, String)>,
    ) {
        if let Some(oldest) = session.checked_sub_days(chrono::Days::new(INPUT_SESSIONS_KEPT_DAYS))
        {
            self.tod_profiles.retain(|(_, held), _| *held >= oldest);
        }
        self.tod_profiles.insert(
            (instrument.to_owned(), session),
            profiles.map_err(|(code, _, why)| format!("{code}:{why}")),
        );
    }

    /// Whether [`Derivation::set_tod_profiles`] was called for `instrument` and `session`.
    pub fn has_tod_profiles(&self, instrument: &str, session: chrono::NaiveDate) -> bool {
        self.tod_profiles
            .contains_key(&(instrument.to_owned(), session))
    }

    /// What [`Derivation::set_tod_profiles`] set for `instrument` and `session` — the profiles or
    /// why none (`<code>:<why>`); `None` = not set. A held lot's strong-band judgement reads them
    /// (FLOW-1018 §1-7 '프로필', G2 strategy audit M4).
    pub fn tod_profiles(
        &self,
        instrument: &str,
        session: chrono::NaiveDate,
    ) -> Option<&std::result::Result<Vec<TodProfile>, String>> {
        self.tod_profiles.get(&(instrument.to_owned(), session))
    }

    pub fn has_session_inputs(&self, instrument: &str, session: chrono::NaiveDate) -> bool {
        self.inputs.contains_key(&(instrument.to_owned(), session))
    }

    /// What `instrument`'s `session` is measured against; [`SessionInputs::NOT_READY`]
    /// when the runner set none.
    fn inputs_of(&self, instrument: &str, session: chrono::NaiveDate) -> SessionInputs {
        self.inputs
            .get(&(instrument.to_owned(), session))
            .copied()
            .unwrap_or(SessionInputs::NOT_READY)
    }

    /// Names the directory the `acc_inputs.v1` snapshots are read from
    /// (`acc_inputs.rs`), nothing read yet ([`Derivation::refresh_acc_inputs`]):
    /// the `HIDDEN_GEM.GRADE` and `THESIS.INVALIDATION` inputs, and the DART
    /// disclosure list the runner's A11 entry gate and §7-1 ⑤ exit read
    /// (`disclosure.rs`) whatever is derived. A derivation that declares
    /// either capability needs one; without one, KR new risk is refused
    /// `DISCLOSURE_UNKNOWN`. The directory itself may not exist yet: no
    /// snapshot is no grade, never a refusal.
    pub fn with_acc_inputs(mut self, dir: Option<PathBuf>) -> Result<Self> {
        let declared = self
            .routes
            .keys()
            .any(|(_, capability)| derive_acc::ACC_INPUT_CAPABILITIES.contains(capability));
        if dir.is_none() && declared {
            return Err(contract(format!(
                "{} or {} is derived and no acc_inputs directory is named",
                derive_acc::HIDDEN_GEM_GRADE,
                derive_acc::THESIS_INVALIDATION
            )));
        }
        self.grade = HiddenGemGrade::new(dir);
        Ok(self)
    }

    /// `stored` (a KR lane's completed daily bars) on the kernels' daily volume as knowable at
    /// `cutoff_ns` (module doc, "Setups"): `None` for another market or a lane with no session
    /// from the KRX after-market's first on, which the kernels read as stored.
    fn kernel_volumes(
        &self,
        market: MarketId,
        instrument: &str,
        stored: &[Bar],
        cutoff_ns: i64,
    ) -> Result<Option<KernelVolumes>> {
        if market != MarketId::Kr {
            return Ok(None);
        }
        let first = krx_after_market_first_session();
        let from = stored.partition_point(|bar| local_date(market, bar.ts_ns()) < first);
        if from == stored.len() {
            return Ok(None);
        }
        let mut kernel = KernelVolumes {
            bars: stored.to_vec(),
            days: vec![None; stored.len()],
            unknown: vec![false; stored.len()],
        };
        for (index, bar) in stored.iter().enumerate().skip(from) {
            let session = local_date(market, bar.ts_ns());
            let Some(day) = self
                .regular
                .day(MarketId::Kr, instrument, session, cutoff_ns)
            else {
                kernel.unknown[index] = true;
                continue;
            };
            kernel.bars[index] = Bar::with_turnover(
                bar.ts_ns(),
                bar.open(),
                bar.high(),
                bar.low(),
                bar.close(),
                day.volume,
                bar.turnover(),
            )
            .map_err(|error| {
                contract(format!(
                    "{instrument} {session}: the regular-session volume {}: {error}",
                    day.volume
                ))
            })?;
            kernel.days[index] = Some(day);
        }
        Ok(Some(kernel))
    }

    /// Reads the `acc_inputs.v1` files not read yet, found at `now_ns`.
    pub fn refresh_acc_inputs(&mut self, now_ns: i64) -> std::result::Result<(), String> {
        self.grade.refresh(now_ns)
    }

    /// The latest daily key levels of `instrument` and the `ATR(14)` they were
    /// built with — what `STRUCTURE.ZONES` was derived from, read-only. A
    /// starter's ladder places its legs on the support levels below its price
    /// (`plan.rs` "starters"). `None` before the instrument's first daily
    /// derivation with an ATR.
    pub fn key_levels(&self, instrument: &str) -> Option<(&AtrValue, &KeyLevels)> {
        let (atr, levels) = self
            .instruments
            .get(instrument)?
            .daily
            .as_ref()?
            .levels
            .as_ref()?;
        Some((atr, levels))
    }

    /// Whether `instrument` is a market's named benchmark — context, not
    /// universe (`derive_acc.rs`): the candidate grade's RS cross-section
    /// leaves it out (`derive_grade.rs`).
    pub fn is_benchmark(&self, instrument: &str) -> bool {
        self.benchmark.is_benchmark(instrument)
            || self
                .board_benchmarks
                .iter()
                .any(|(_, _, id)| id == instrument)
    }

    /// Names each board's benchmark, `(market, board, instrument)` (SB-56,
    /// `runner.derivations.board_benchmarks`): the relative strength's and the regime's
    /// (`derive_regime.rs`, "Boards").
    pub fn with_board_benchmarks(mut self, boards: &[(MarketId, String, String)]) -> Self {
        self.board_benchmarks = boards.to_vec();
        self.regime.set_boards(boards);
        self
    }

    /// The listing board of `instrument` as of the view about to be derived — what its regime
    /// is read on where the market reads boards (`derive_regime.rs`, "Boards"); `None` = the
    /// reference states none.
    pub fn set_board(&mut self, instrument: &str, board: Option<String>) {
        self.regime.set_board(instrument, board);
    }

    /// The benchmark of `board` in `market` (SB-56); `None` when the board names none.
    pub fn board_benchmark(&self, market: MarketId, board: &str) -> Option<&str> {
        self.board_benchmarks
            .iter()
            .find(|(held, named, _)| *held == market && named == board)
            .map(|(_, _, id)| id.as_str())
    }

    /// Whether `market` reads its relative strength by board (SB-56): it names at least one
    /// board benchmark.
    pub fn reads_boards(&self, market: MarketId) -> bool {
        self.board_benchmarks
            .iter()
            .any(|(held, _, _)| *held == market)
    }

    /// The benchmark named for `market` — the residual momentum's market
    /// series in the candidate grade's cross-section (`derive_grade.rs`).
    pub fn benchmark_of(&self, market: MarketId) -> Option<&str> {
        self.benchmark.benchmark_of(market)
    }

    /// The `acc_inputs.v1` snapshots held.
    pub fn acc_inputs(&self) -> &AccInputBook {
        self.grade.book()
    }

    /// Adds a parsed snapshot (tests and drills).
    pub fn insert_acc_snapshot(&mut self, snapshot: AccSnapshot) {
        self.grade.insert(snapshot);
    }

    /// Replaces the running ACCUMULATE plans `ACCUMULATION.TRANCHE_DUE` reads
    /// (instrument → plan; `derive_acc.rs`). Each consuming instrument's next
    /// view publishes the schedule the new plans give.
    pub fn set_acc_plans(&mut self, plans: BTreeMap<String, AccPlan>) {
        self.schedule.set_plans(plans);
    }

    /// The running ACCUMULATE plans held.
    pub fn acc_plans(&self) -> &BTreeMap<String, AccPlan> {
        self.schedule.plans()
    }

    /// Names the benchmark whose completed `D1` bars each market's
    /// `BENCHMARK.MA50_MA200` is read from (`derive_acc.rs`). Every market
    /// with a declared gate route needs one, and a benchmark needs its
    /// market's route (`BenchmarkGate::new`); a derivation that declares no
    /// gate takes an empty list.
    pub fn with_benchmarks(mut self, benchmarks: &[(MarketId, String)]) -> Result<Self> {
        let routed = self
            .routes
            .keys()
            .filter(|(_, capability)| *capability == derive_acc::BENCHMARK_GATE)
            .map(|(market, _)| *market)
            .collect();
        self.benchmark = BenchmarkGate::new(&routed, benchmarks)?;
        let regime_routed = self
            .routes
            .keys()
            .filter(|(_, capability)| derive_regime::DERIVED_CAPABILITIES.contains(capability))
            .map(|(market, _)| *market)
            .collect();
        self.regime = MarketRegime::new(&regime_routed, benchmarks)?;
        self.regime.set_boards(&self.board_benchmarks);
        Ok(self)
    }

    /// The universe each market's `BREADTH.INTERNALS` reads (`derive_regime.rs`):
    /// the deployment's daily instruments; the benchmark is left out.
    pub fn with_regime_universe(mut self, universe: &[(MarketId, BTreeSet<String>)]) -> Self {
        self.regime.set_universe(universe);
        self
    }

    fn route(&self, market: MarketId, capability: &'static str) -> Option<&(String, ProviderId)> {
        self.routes.get(&(market.code(), capability))
    }

    fn calendar(&self, market: MarketId) -> Result<&dyn MarketCalendar> {
        self.calendars
            .get(market.code())
            .map(|calendar| calendar.as_ref() as &dyn MarketCalendar)
            .ok_or_else(|| contract(format!("no {market} route is derived")))
    }

    /// A fact on `capability`'s route in `market`, not yet stamped.
    fn fact(
        &self,
        capability: &'static str,
        instrument: &str,
        market: MarketId,
        clocks: (i64, i64, i64),
        quality: Quality,
        datum: Datum,
    ) -> Option<NormalizedFact> {
        let (route, provider) = self.route(market, capability)?;
        let (occurred_at_ns, available_at_ns, ingested_at_ns) = clocks;
        Some(NormalizedFact {
            provider: provider.clone(),
            route: route.clone(),
            instrument: instrument.to_string(),
            market,
            occurred_at_ns,
            available_at_ns,
            ingested_at_ns,
            revision: 0,
            quality,
            values: datum.values,
            codes: datum.codes,
            flags: datum.flags,
        })
    }
}

/// What one re-measurement published for instruments other than the view's,
/// and the boundaries it passed, per market code.
type Remeasured = (Vec<(String, NormalizedFact)>, Vec<(&'static str, i64)>);

/// The three maps of a fact's datum.
#[derive(Default)]
struct Datum {
    values: BTreeMap<String, Fixed>,
    codes: BTreeMap<String, String>,
    flags: BTreeMap<String, bool>,
}

impl Datum {
    fn value(mut self, key: &str, value: Fixed) -> Datum {
        self.values.insert(key.to_string(), value);
        self
    }

    fn code(mut self, key: &str, code: &str) -> Datum {
        self.codes.insert(key.to_string(), code.to_string());
        self
    }

    /// A diagnostic sentence (what was read, left out or degraded — no guard compares it) kept
    /// within the fact gate's code bound: one over it refused the whole derived batch it rode in
    /// (10-19: `avwap_anchors` of four or more anchors, 117 ticks). See [`bounded_note`].
    fn note(self, key: &str, text: &str) -> Datum {
        let text = bounded_note(text);
        self.code(key, &text)
    }

    fn flag(mut self, key: &str, flag: bool) -> Datum {
        self.flags.insert(key.to_string(), flag);
        self
    }
}

/// `text` when it fits the fact gate's code bound ([`stock_stream::facts::MAX_TEXT_BYTES`]), else
/// its head cut at a character boundary followed by ` …(+<n>B)` — the bytes left out, so a cut
/// note says it was cut. A note holding both quote characters keeps the single ones only as `’`
/// (the gate refuses a value no guard literal could spell).
fn bounded_note(text: &str) -> Cow<'_, str> {
    const TAIL_MAX: usize = " …(+99999999B)".len();
    let limit = stock_stream::facts::MAX_TEXT_BYTES;
    let text: Cow<'_, str> = if text.contains('\'') && text.contains('"') {
        Cow::Owned(text.replace('\'', "’"))
    } else {
        Cow::Borrowed(text)
    };
    if text.len() <= limit {
        return text;
    }
    let mut cut = limit - TAIL_MAX;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    Cow::Owned(format!("{} …(+{}B)", &text[..cut], text.len() - cut))
}

// ── one view ─────────────────────────────────────────────────────────────────

impl Derivation {
    /// The facts one drained view derives (module doc), in a stable order:
    /// the view's own instrument — session activity, daily facts, the zones
    /// of an `H1` bar — then the market-direction gate (`derive_acc.rs`,
    /// in instrument order), then the `M15` re-measurement of every
    /// instrument, in instrument order.
    ///
    /// `bars` must have observed `view` and every view delivered before it,
    /// and none after it (module doc). A refusal changes nothing.
    ///
    /// The daily facts read every lane as stored — no ledger
    /// ([`Derivation::on_view_on`] reads them on a price basis).
    pub fn on_view(&mut self, view: &TruthView, bars: &BarStore) -> Result<Vec<NormalizedFact>> {
        self.on_view_on(view, bars, &PriceBasisBook::default())
    }

    /// [`Derivation::on_view`] with the daily facts of a lane a ledger row
    /// reaches read on its price basis as of the view (module doc, "The price
    /// basis") — the runner's book, the one its S04 grade reads.
    pub fn on_view_on(
        &mut self,
        view: &TruthView,
        bars: &BarStore,
        basis: &PriceBasisBook,
    ) -> Result<Vec<NormalizedFact>> {
        let mut state = match self.instruments.get(&view.instrument) {
            Some(held) if held.market != view.market => {
                return Err(contract(format!(
                    "{} is a {} instrument, the view is {}'s",
                    view.instrument, held.market, view.market
                )));
            }
            Some(held) => held.clone(),
            None => Instrument::new(view.market),
        };
        let mut out = Vec::new();
        let derived = self.calendars.contains_key(view.market.code());
        // A benchmark is context, not universe (`derive_acc.rs`): its own
        // views derive none of this module's facts.
        if derived && !self.benchmark.is_benchmark(&view.instrument) {
            self.prints(&mut state, view, &mut out)?;
            self.daily(&mut state, view, bars, basis, &mut out)?;
            self.hour(&mut state, view, &mut out)?;
            self.intraday_confluence(&mut state, view, bars, &mut out)?;
            self.intraday_tiers(&mut state, view, bars, &mut out)?;
            self.intraday_setups(&mut state, view, bars, &mut out)?;
        }
        let (gate, gate_step) = self.benchmark.on_view(
            view,
            bars,
            self.route(view.market, derive_acc::BENCHMARK_GATE),
        )?;
        out.extend(gate);
        let consumer = !self.benchmark.is_benchmark(&view.instrument);
        let calendar = self
            .calendars
            .get(view.market.code())
            .map(|calendar| calendar.as_ref() as &dyn MarketCalendar);
        let (grade, grade_step) = self.grade.on_view(
            view,
            bars,
            GradeRoutes {
                grade: self.route(view.market, derive_acc::HIDDEN_GEM_GRADE),
                thesis: self.route(view.market, derive_acc::THESIS_INVALIDATION),
            },
            calendar,
            consumer,
        )?;
        out.extend(grade);
        let (schedule, schedule_step) = self.schedule.on_view(
            view,
            self.route(view.market, derive_acc::TRANCHE_DUE),
            calendar,
            consumer,
        )?;
        out.extend(schedule);
        let (axis, axis_step) = self.axis.on_view(
            view,
            self.route(view.market, derive_acc::TRADING_DAYS),
            calendar,
            consumer,
        )?;
        out.extend(axis);
        let (regime, regime_step) = self.regime.on_view(
            view,
            bars,
            (
                self.route(view.market, derive_regime::REGIME),
                self.route(view.market, derive_regime::BREADTH),
            ),
        )?;
        out.extend(regime);
        let (remeasured, passed) = self.remeasure(view, &mut state, &mut out)?;
        for (instrument, fact) in remeasured {
            if let Some(held) = self.instruments.get_mut(&instrument) {
                held.published.insert(SESSION_ACTIVITY, fact);
            }
        }
        if derived {
            self.instruments.insert(view.instrument.clone(), state);
        }
        self.boundaries.extend(passed);
        self.benchmark.commit(gate_step);
        self.grade.commit(grade_step);
        self.schedule.commit(schedule_step);
        self.axis.commit(axis_step);
        self.regime.commit(regime_step);
        Ok(out)
    }

    /// `S1` → session activity at the bar's end (module doc).
    fn prints(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        let Some(print) = self.session_print(view) else {
            return Ok(());
        };
        let tape = self.tape_of(view.market);
        if !matches!(print.quality, Quality::Healthy | Quality::Degraded) {
            return Ok(());
        }
        let key = (print.occurred_at_ns, print.revision);
        // Taken already, or older than the bar taken: a view repeats the
        // latest sample, and a sample never moves back.
        if state.last_print.is_some_and(|last| key <= last) {
            return Ok(());
        }
        let calendar = self.calendar(view.market)?;
        let held = match &state.session {
            Some(track) => track.clone(),
            None => SessionTrack::new(view.market, tape)?,
        };
        // A higher revision of the held latest bar replaces it.
        let correction = held
            .tail
            .is_some_and(|tail| tail.provenance.occurred_at_ns == print.occurred_at_ns);
        let bar = match tape {
            Timeframe::M1 => HeldBar::from_m1(print),
            _ => HeldBar::from_s1(print),
        };
        let (track, admission) = match bar {
            Ok(bar) => held.take(bar, correction, calendar)?,
            // A served bar the tape cannot read: its session's sum misses it.
            Err(_) => {
                let mut marked = held;
                if let Some(session) = session_holding(calendar, print.occurred_at_ns)? {
                    marked.hole = Some(session);
                }
                (marked, SessionAdmission::Excluded)
            }
        };
        state.last_print = Some(key);
        if admission == SessionAdmission::Admitted
            && let Some(fact) = self.activity(
                &view.instrument,
                view.market,
                &track,
                print.occurred_at_ns,
                view.decision_at_ns,
            )?
        {
            publish(state, SESSION_ACTIVITY, fact, out)?;
        }
        state.session = Some(track);
        Ok(())
    }

    /// The session activity of `track` measured at `at_ns` (module doc),
    /// ingested at `now`, against the session's inputs
    /// ([`Derivation::set_session_inputs`]); `None` outside every session.
    fn activity(
        &self,
        instrument: &str,
        market: MarketId,
        track: &SessionTrack,
        at_ns: i64,
        now: i64,
    ) -> Result<Option<NormalizedFact>> {
        let calendar = self.calendar(market)?;
        let Some(fraction) = session_elapsed_fraction(calendar, market, at_ns) else {
            return Ok(None);
        };
        let session_start = fraction.session_start_ns();
        let inputs = self.inputs_of(instrument, local_date(market, session_start));
        let scale = money_scale(market);
        let totals = track.totals(calendar)?;
        let paired = totals.accumulator.session_start_ns() == Some(session_start);
        let (volume, turnover, mut quality, available) = if paired {
            let volume = totals
                .accumulator
                .session_volume()
                .ok_or_else(|| contract("a held session has no volume"))?;
            let turnover = match totals.accumulator.session_turnover() {
                Some(turnover) => Some(at_money_scale(turnover, scale)?),
                None => None,
            };
            (volume, turnover, totals.worst, totals.available)
        } else {
            // The pairing rule: the held totals are another session's.
            (fixed(0, 0)?, Some(fixed(0, scale)?), Quality::Healthy, None)
        };
        // Totals that miss bars: printed before the tape began, or unreadable.
        if session_start < self.tape_from_ns || track.hole == Some(session_start) {
            quality = worse_of(quality, Quality::Degraded);
        }
        let mut datum = Datum::default()
            .value(SESSION_VOLUME, volume)
            .value(SESSION_START_NS, fixed(session_start, 0)?);
        datum = match inputs.floor {
            FloorTerms::Ready { floor_raw, basis } => datum
                .value(TURNOVER_FLOOR, fixed(floor_raw, scale)?)
                .code(TURNOVER_FLOOR_BASIS, basis),
            FloorTerms::NotReady => datum.code(TURNOVER_FLOOR_BASIS, REGULAR_BASIS_NOT_READY),
        };
        let rvol = match inputs.baseline {
            BaselineTerms::Ready(baseline) => {
                datum = datum.code(RVOL_BASELINE_BASIS, REGULAR_SESSION_BASELINE);
                rvol_pace(Some(volume), Some(baseline), Some(fraction))?
            }
            BaselineTerms::NotReady => {
                datum = datum.code(RVOL_BASELINE_BASIS, REGULAR_BASIS_NOT_READY);
                None
            }
        };
        if let Some(turnover) = turnover {
            datum = datum.value(SESSION_TURNOVER, turnover);
        }
        if let Some(rvol) = rvol {
            datum = datum.value(TICK_RVOL, rvol);
            if let Some(band) = rvol_band(rvol, &RVOL_BANDS_COLD_START) {
                datum = datum.code(RVOL_BAND, band.code());
            }
        }
        let available = available.map_or(at_ns, |seen| seen.max(at_ns));
        Ok(self.fact(
            SESSION_ACTIVITY,
            instrument,
            market,
            (at_ns, available, now),
            quality,
            datum,
        ))
    }

    /// The store's latest completed daily bar → the daily facts (module doc),
    /// on the lane's price basis ("The price basis").
    fn daily(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        bars: &BarStore,
        basis: &PriceBasisBook,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        let market = view.market;
        let wanted = [ATR_14, AVG_VOLUME_20, BREAKOUT, ZONES, SETUPS, CONFLUENCE]
            .into_iter()
            .any(|capability| self.route(market, capability).is_some());
        if !wanted {
            return Ok(());
        }
        let instrument = view.instrument.as_str();
        let Some(latest) = bars.latest_completed(instrument, Timeframe::D1) else {
            return Ok(());
        };
        let mut provenance = latest.provenance;
        // A factor that becomes knowable re-derives a lane a row reaches; a
        // lane no row reaches is keyed as it always was.
        let reached = basis.reaches(market, instrument, latest.bar.ts_ns());
        // LIVE-12 4/4: a session begun past the lane's last bar on a share action's
        // ex-date carries the lane forward (module doc, "The ex session").
        let forward = if reached {
            basis.forward_factor(
                market,
                instrument,
                stock_analysis::price_basis::bar_date(market, latest.bar.ts_ns()),
                view.decision_at_ns,
            )
        } else {
            None
        };
        let key = (
            bars.generation(instrument, Timeframe::D1),
            bars.generation(instrument, Timeframe::W1),
            if reached {
                basis.stamp(market, view.decision_at_ns)
            } else {
                0
            },
            forward.map_or(0, forward_key),
            if market == MarketId::Kr && self.route(market, SETUPS).is_some() {
                self.regular.stamp(MarketId::Kr, view.decision_at_ns)
            } else {
                0
            },
            if self.route(market, CONFLUENCE).is_some() {
                self.vp.stamp(market, view.decision_at_ns)
                    ^ event_stamp(self.event_anchors.get(instrument), view.decision_at_ns)
            } else {
                0
            },
            if self.route(market, SETUPS).is_some() {
                f4_stamp(
                    self.adverse.get(instrument),
                    self.f4_quality.get(instrument).copied(),
                )
            } else {
                0
            },
        );
        if state.daily.as_ref().is_some_and(|daily| daily.key == key)
            || provenance.ingested_at_ns > view.decision_at_ns
        {
            return Ok(());
        }
        let calendar = self.calendar(market)?;
        let stored = held_bars(bars, instrument, Timeframe::D1)?;
        let mut daily = DailyLane::of(
            stored,
            reached.then(|| {
                basis.series(
                    market,
                    instrument,
                    stored,
                    Some(calendar),
                    view.decision_at_ns,
                )
            }),
        );
        if let Some(multiplier) = forward {
            daily.carry_forward(multiplier, local_date(market, view.decision_at_ns))?;
        }
        let lane: &[Bar] = &daily.bars;
        let end = stored.len();
        let inputs = bars
            .input_window(instrument, Timeframe::D1, daily.from..end)
            .expect("the daily lane has a latest bar");
        if inputs.ingested_at_ns > view.decision_at_ns {
            return Ok(());
        }
        let available = daily.available(stored, daily.from, inputs.available_at_ns);
        let read_set = daily.digest(
            stored,
            daily.from,
            bars.input_digest(instrument, Timeframe::D1, daily.from..end)
                .expect("the daily lane has a latest bar"),
        );
        let clocks = (provenance.occurred_at_ns, available, view.decision_at_ns);
        let quality = inputs.quality;
        // The kernels' daily volume (module doc, "Setups"): the stored bars with each KR
        // session's regular-session volume, put on the price basis as the stored lane is.
        let kernel = self.kernel_volumes(market, instrument, stored, view.decision_at_ns)?;
        let mut kernel_lane = None;
        if let Some(kernel) = &kernel {
            let mut on_basis = DailyLane::of(
                &kernel.bars,
                reached.then(|| {
                    basis.series(
                        market,
                        instrument,
                        &kernel.bars,
                        Some(calendar),
                        view.decision_at_ns,
                    )
                }),
            );
            if let Some(multiplier) = forward {
                on_basis.carry_forward(multiplier, local_date(market, view.decision_at_ns))?;
            }
            kernel_lane = Some(on_basis);
        }
        // The view cuts on prices and dates alone, so the volumes leave its cuts where the
        // stored lane's are; a lane they would move is read as unknown, never judged.
        let aligned = kernel_lane
            .as_ref()
            .is_none_or(|on| on.from == daily.from && on.bars.len() == daily.bars.len());
        let (read, read_stored): (&DailyLane, &[Bar]) = match (&kernel, &kernel_lane) {
            (Some(kernel), Some(on_basis)) if aligned => (on_basis, &kernel.bars),
            _ => (&daily, stored),
        };
        // The other daily consumers' volume (lead 46 #2-1, 정민님 2026-10-05 "소비자 기준 통일";
        // module doc, "Volume basis"): the mean volume, the breakout detections and the zones and
        // levels read the regular-session lane the setups read; a lane with a session whose
        // regular volume is not known at the view reads the official daily volume and says so on
        // its facts (`volume_basis`), never a silent mix.
        let regular_from =
            |start: usize| aligned && kernel.as_ref().is_some_and(|k| !k.unknown_from(start));
        let lane_regular = kernel.is_some() && regular_from(daily.from);
        let vol_lane: &[Bar] = if lane_regular { &read.bars } else { lane };
        let volume_basis = match &kernel {
            None => VOLUME_BASIS_DAILY,
            Some(_) if lane_regular => VOLUME_BASIS_REGULAR,
            Some(_) => VOLUME_BASIS_DAILY_REGULAR_UNKNOWN,
        };
        let (vol_read_set, vol_available) = match (&kernel, lane_regular) {
            (Some(k), true) => (
                k.digest(daily.from, read_set),
                k.available(daily.from, available),
            ),
            _ => (read_set, available),
        };
        let mut zone_inputs = vol_read_set;
        let mut zones_available = vol_available;
        let atr = wilder_atr(lane, ATR_PERIOD)?;
        if let Some(atr) = atr
            && let Some(fact) = self.fact(
                ATR_14,
                instrument,
                market,
                clocks,
                quality,
                Datum::default().value(ATR_14_KEY, fixed_from_stat(atr.stat())?),
            )
        {
            publish(state, ATR_14, with_bar_inputs(fact, read_set), out)?;
        }
        // The 20 sessions' own basis: regular when each of them is known.
        let mean_regular =
            kernel.is_some() && end >= VOLUME_WINDOW && regular_from(end - VOLUME_WINDOW);
        let (mean_lane, mean_basis): (&[Bar], &str) = match &kernel {
            Some(_) if mean_regular => (&read.bars, VOLUME_BASIS_REGULAR),
            Some(_) => (lane, VOLUME_BASIS_DAILY_REGULAR_UNKNOWN),
            None => (lane, VOLUME_BASIS_DAILY),
        };
        if let Some(mean) = avg_volume(mean_lane, VOLUME_WINDOW)? {
            let window = end - VOLUME_WINDOW;
            let inputs = bars
                .input_window(instrument, Timeframe::D1, window..end)
                .expect("a warm volume mean has its input window");
            let available = daily.available(stored, window, inputs.available_at_ns);
            if let Some(fact) = self.fact(
                AVG_VOLUME_20,
                instrument,
                market,
                (
                    clocks.0,
                    match &kernel {
                        Some(k) if mean_regular => k.available(window, available),
                        _ => available,
                    },
                    clocks.2,
                ),
                inputs.quality,
                Datum::default().value(AVG_VOLUME_20_KEY, fixed_from_stat(mean)?),
            ) {
                let read_set = daily.digest(
                    stored,
                    window,
                    bars.input_digest(instrument, Timeframe::D1, window..end)
                        .expect("a warm volume mean has its input window"),
                );
                let read_set = match &kernel {
                    Some(k) if mean_regular => k.digest(window, read_set),
                    _ => read_set,
                };
                publish(
                    state,
                    AVG_VOLUME_20,
                    with_volume_basis(with_bar_inputs(fact, read_set), mean_basis),
                    out,
                )?;
            }
        }
        let today = detections(vol_lane)?;
        if self.route(market, BREAKOUT).is_some() && lane.len() >= BREAKOUT_WARMUP {
            let datum = match live_detection(vol_lane, &today, calendar)? {
                Some(live) => {
                    let mut datum = Datum::default()
                        .value(BREAKOUT_LEVEL, live.level)
                        .value(DETECTED_AT_NS, fixed(live.detected_at_ns, 0)?)
                        .code(BREAKOUT_DETECTOR, live.detector.code())
                        .flag(BREAKOUT_DETECTED, true);
                    if let Some(base_low) = live.base_low {
                        datum = datum.value(BASE_LOW, base_low);
                    }
                    datum
                }
                None => Datum::default().flag(BREAKOUT_DETECTED, false),
            };
            if let Some(fact) = self.fact(
                BREAKOUT,
                instrument,
                market,
                (clocks.0, vol_available, clocks.2),
                quality,
                datum,
            ) {
                publish(
                    state,
                    BREAKOUT,
                    with_volume_basis(with_bar_inputs(fact, vol_read_set), volume_basis),
                    out,
                )?;
            }
        }
        if self.route(market, SETUPS).is_some() && end > 0 {
            // The lake's window (module doc, "Setups"): the last min(N, 310) of
            // the N stored bars after the view's last cut, then after the last
            // cut of its own segments (`scan_setups::judge_window`).
            let first = (end - end.min(SETUPS_WINDOW)).max(daily.from);
            // The kernels' lane (hoisted above: the mean, the breakout and the zones read it too).
            let read_lane: &[Bar] = &read.bars;
            let tail = &read_lane[first - daily.from..];
            let segments = setups_segments(tail, market, reached);
            let judged =
                stock_analysis::scan_setups::judge_window(&segments, tail.len() - 1, 0, tail.len())
                    .map_err(|why| match why {
                        // No cut of its own, but the view's last cut is where it starts.
                        stock_analysis::scan_setups::SetupsUnjudged::BarsShort { bars }
                            if first == daily.from && daily.from > 0 =>
                        {
                            stock_analysis::scan_setups::SetupsUnjudged::PriceBreakUnadjusted {
                                bars,
                            }
                        }
                        other => other,
                    });
            // The bars read: the window's own clocks, quality and input lineage, as the mean
            // volume's are its 20 bars'; an unjudged fact reads the bars after the last cut.
            let from = first + segments.last().map_or(0, |segment| segment.start);
            let window = &read_lane[from - daily.from..];
            let unknown = !aligned || kernel.as_ref().is_some_and(|k| k.unknown_from(from));
            let inputs = bars
                .input_window(instrument, Timeframe::D1, from..end)
                .expect("a setups window has its input window");
            // The lake's order: a cut or a short lane first, then an unknown volume.
            let unjudged = match &judged {
                Err(why) => Some(why.code()),
                Ok(_) if unknown => Some(REGULAR_VOLUME_UNKNOWN.to_owned()),
                Ok(_) => None,
            };
            let datum = match &unjudged {
                Some(why) => setups_unjudged(window, market, why)?,
                None => setups_datum(
                    window,
                    calendar,
                    self.adverse.get(instrument),
                    self.f4_quality.get(instrument).copied(),
                )?,
            };
            let available = read.available(read_stored, from, inputs.available_at_ns);
            let available = kernel
                .as_ref()
                .map_or(available, |k| k.available(from, available));
            let read_set = read.digest(
                read_stored,
                from,
                bars.input_digest(instrument, Timeframe::D1, from..end)
                    .expect("a setups window has its input window"),
            );
            let read_set = kernel
                .as_ref()
                .map_or(read_set, |k| k.digest(from, read_set));
            // The judgment an intraday one extends (module doc, "Intraday setups").
            state.setups_window = Some(Arc::new(SetupsWindow {
                bars: window.to_vec(),
                day: setups_day(window, market)?,
                unjudged,
                available_at_ns: available,
                quality: inputs.quality,
                read_set,
            }));
            if let Some(fact) = self.fact(
                SETUPS,
                instrument,
                market,
                (clocks.0, available, clocks.2),
                inputs.quality,
                datum,
            ) {
                publish(state, SETUPS, with_bar_inputs(fact, read_set), out)?;
            }
        }
        let mut levels = None;
        let mut confluence = None;
        let mut tiers = None;
        let mut weekly_cause = None;
        let mut zones_quality = quality;
        let zones_routed = self.route(market, ZONES).is_some();
        let confluence_routed = self.route(market, CONFLUENCE).is_some();
        let tiers_routed = self.route(market, TIERS).is_some();
        if (zones_routed || confluence_routed || tiers_routed)
            && let Some(atr) = atr
        {
            // The zones and levels read the consumers' volume lane (46#2-1, above); its prices are
            // the lane's, so every price input stays as it was.
            let lane = vol_lane;
            let week = session_interval(
                Timeframe::W1,
                calendar,
                local_date(market, latest.bar.ts_ns()),
            )?
            .ok_or_else(|| contract("a completed daily bar lies in no week"))?;
            let weeks = if daily.basis.is_none() {
                let held = held_bars(bars, instrument, Timeframe::W1)?;
                let before = held.partition_point(|bar| bar.ts_ns() < week.start_ns);
                if let Some(inputs) = bars.input_window(instrument, Timeframe::W1, 0..before) {
                    if inputs.ingested_at_ns > view.decision_at_ns {
                        // Daily-only facts above are knowable independently. Do
                        // not cache these levels until their weekly inputs are.
                        return Ok(());
                    }
                    zones_available = zones_available.max(inputs.available_at_ns);
                    zones_quality = worse_of(zones_quality, inputs.quality);
                }
                weekly_cause = quality_cause(bars, instrument, market, Timeframe::W1, 0..before);
                let weekly_inputs = bars
                    .input_digest(instrument, Timeframe::W1, 0..before)
                    .unwrap_or_else(|| super::identity::input_digest("W1", []));
                zone_inputs =
                    super::identity::input_digest("ZONES.D1.W1", [vol_read_set, weekly_inputs]);
                Some(Cow::Borrowed(&held[..before]))
            } else {
                // The view's own weeks: every input is the daily window's. Weeks
                // the calendar cannot roll are no zone, never a refused view.
                zone_inputs = super::identity::input_digest("ZONES.D1.PRICE_BASIS", [vol_read_set]);
                weeks_of_view(lane, &week, calendar).ok().map(Cow::Owned)
            };
            if let Some(weeks) = weeks {
                // The view is on the basis of its last bar: its close is the
                // stored close of a print (`DailyLane`).
                let close = lane.last().map_or(latest.bar.close(), Bar::close);
                if zones_routed {
                    let key_levels = build_key_levels(
                        &KeyLevelInputs {
                            d1: lane,
                            w1: &weeks,
                            price: close,
                            atr: Some(atr),
                            detections: &today,
                        },
                        None,
                    )?;
                    if let Some(fact) = self.zones(
                        instrument,
                        market,
                        (&key_levels, atr),
                        close,
                        (clocks.0, zones_available, clocks.2),
                        zones_quality,
                    )? {
                        publish(
                            state,
                            ZONES,
                            with_volume_basis(with_bar_inputs(fact, zone_inputs), volume_basis),
                            out,
                        )?;
                    }
                    levels = Some((atr, key_levels));
                }
                if confluence_routed {
                    let mut short = Vec::new();
                    if lane.len() < CONF_D1_FULL {
                        short.push(format!("일봉 {}/{CONF_D1_FULL}", lane.len()));
                    }
                    if weeks.len() < CONF_W1_FULL {
                        short.push(format!("주봉 {}/{CONF_W1_FULL}", weeks.len()));
                    }
                    let breakout_ns =
                        live_detection(lane, &today, calendar)?.map(|live| live.detected_at_ns);
                    let DailyLevels {
                        evidence,
                        trend,
                        hold,
                        vp,
                        anchors,
                        anchors_missing,
                        avwap,
                    } = Self::daily_levels(
                        &self.level_sources(market, instrument),
                        instrument,
                        market,
                        (lane, &weeks[..]),
                        atr,
                        breakout_ns,
                        view.decision_at_ns,
                    )?;
                    let held = Confluence {
                        evidence,
                        atr,
                        lane_from_ns: lane.first().map_or(latest.bar.ts_ns(), Bar::ts_ns),
                        history: (!short.is_empty()).then(|| short.join(" · ")),
                        degraded: quality_cause(
                            bars,
                            instrument,
                            market,
                            Timeframe::D1,
                            daily.from..end,
                        )
                        .into_iter()
                        .chain(weekly_cause.take())
                        .collect(),
                        trend,
                        vp,
                        hold,
                        anchors,
                        anchors_missing,
                        volume_basis,
                    };
                    if let Some(fact) = self.confluence(
                        instrument,
                        market,
                        (&held, &avwap, &held.degraded),
                        &[],
                        state.conf_gen.as_ref(),
                        close,
                        (clocks.0, zones_available, clocks.2),
                        zones_quality,
                    )? {
                        let (fact, generation) = fact;
                        state.conf_gen = Some(generation);
                        publish(
                            state,
                            CONFLUENCE,
                            with_volume_basis(with_bar_inputs(fact, zone_inputs), volume_basis),
                            out,
                        )?;
                    }
                    confluence = Some(held);
                }
                if tiers_routed {
                    let held = derive_tiers::daily_tiers(
                        lane,
                        &weeks,
                        lane.first().map_or(latest.bar.ts_ns(), Bar::ts_ns),
                    )?;
                    let at = TiersAt {
                        through_ns: provenance.occurred_at_ns,
                        clocks: (clocks.0, zones_available, clocks.2),
                        quality: zones_quality,
                        lineage: vec![zone_inputs],
                        label: "TIERS.DAILY",
                    };
                    if let Some(fact) = self.tiers_fact(instrument, market, bars, &held, at)? {
                        publish(state, TIERS, fact, out)?;
                    }
                    tiers = Some(held);
                }
            }
        }
        provenance.available_at_ns = zones_available;
        provenance.quality = zones_quality;
        state.last_hour = None;
        state.confluence = confluence;
        state.tiers = tiers;
        state.daily = Some(Daily {
            key,
            provenance,
            zone_inputs,
            levels,
            next_rebase: daily.next_rebase,
        });
        Ok(())
    }

    /// What the daily confluence reads besides the lanes: the stored session
    /// profiles and `instrument`'s disclosure anchors ([`LevelSources`]).
    pub(crate) fn level_sources<'a>(
        &'a self,
        market: MarketId,
        instrument: &str,
    ) -> LevelSources<'a> {
        LevelSources {
            vp: &self.vp,
            vp_error: self.vp_error.as_deref(),
            event_anchors: self.event_anchors.get(instrument),
            event_unfed: self.event_unfed.get(market.code()).map(String::as_str),
        }
    }

    /// The daily confluence's evidence of `instrument` (module doc,
    /// "Confluence"): the level engine's daily evidence over `lanes` (the
    /// daily lane and the completed weeks before its last day's week), the
    /// trend and hold inputs, the stored session profiles' window evidence and
    /// the anchored VWAPs through the day — the one function the runner's
    /// daily `STRUCTURE.CONFLUENCE` and the desk's pattern scenarios both read
    /// (lead 46 2026-10-13: the desk draws on the bands the runner holds).
    pub(crate) fn daily_levels(
        src: &LevelSources<'_>,
        instrument: &str,
        market: MarketId,
        lanes: (&[Bar], &[Bar]),
        atr: AtrValue,
        breakout_ns: Option<i64>,
        cutoff_ns: i64,
    ) -> Result<DailyLevels> {
        let (lane, weeks) = lanes;
        let mut evidence = level_engine::daily_evidence(market, lane, weeks, atr)?;
        let trend = level_engine::trend_quality(lane, weeks, &evidence)?;
        let (profiles, vp) = Self::session_profiles(src, instrument, market, lane, atr, cutoff_ns);
        evidence.extend(profiles);
        let hold = level_engine::hold_inputs(lane, atr, trend.quality)?;
        let (anchors, anchors_missing) = Self::vwap_anchors_of(
            src,
            instrument,
            market,
            (lane, weeks),
            breakout_ns,
            cutoff_ns,
        );
        let avwap = anchored_vwap_evidence(&anchors, atr, &[])?;
        Ok(DailyLevels {
            evidence,
            trend,
            hold,
            vp,
            anchors,
            anchors_missing,
            avwap,
        })
    }

    /// The anchored VWAPs of `instrument` on `lane` as knowable at `cutoff_ns`
    /// (module doc, "Confluence"): the swing and gap anchors of the daily and
    /// weekly lanes (`intraday_bands::vwap_anchors`), the live breakout's day
    /// and the latest knowable disclosure's session; each summed from its
    /// session's open through the day — a session from its stored profile's
    /// sums when one is knowable and on the lane's basis, else from its daily
    /// bar (counted). Without a lake none is read: the profiles are the
    /// minutes' record.
    pub(crate) fn vwap_anchors_of(
        src: &LevelSources<'_>,
        instrument: &str,
        market: MarketId,
        lanes: (&[Bar], &[Bar]),
        breakout_ns: Option<i64>,
        cutoff_ns: i64,
    ) -> (Vec<AnchorVwap>, Vec<String>) {
        let (lane, weeks) = lanes;
        if !src.vp.has_lake() {
            return (
                Vec::new(),
                vec![format!("AVWAP_NO_LAKE: {VP_NO_LAKE_CAUSE}")],
            );
        }
        let (mut picked, gaps) = match vwap_anchors(lane, weeks) {
            Ok(found) => found,
            Err(error) => return (Vec::new(), vec![format!("AVWAP_ERROR: {error}")]),
        };
        let mut missing: Vec<String> = gaps
            .into_iter()
            .map(|(code, detail)| format!("{code}: {detail}"))
            .collect();
        match breakout_ns.and_then(|ns| lane.iter().rposition(|bar| bar.ts_ns() <= ns)) {
            Some(idx) => picked.push(VwapAnchor {
                label: "breakout_day",
                idx,
            }),
            None => missing.push("AVWAP_NO_BREAKOUT: no live breakout".to_owned()),
        }
        let disclosure = src
            .event_anchors
            .and_then(|list| list.iter().rev().find(|at| **at <= cutoff_ns))
            .and_then(|at| {
                lane.iter()
                    .position(|bar| bar.ts_ns().saturating_add(REGULAR_SESSION_NS) > *at)
            });
        match disclosure {
            Some(idx) => picked.push(VwapAnchor {
                label: "disclosure",
                idx,
            }),
            None => missing.push(match src.event_unfed {
                Some(cause) => format!("AVWAP_DISCLOSURE_SOURCE: {cause}"),
                None => {
                    "AVWAP_NO_DISCLOSURE: no knowable earnings or material disclosure in the lane"
                        .to_owned()
                }
            }),
        }
        let Some(scale) = lane.first().map(Bar::price_scale) else {
            return (Vec::new(), missing);
        };
        let mut anchors = Vec::new();
        for anchor in picked {
            let Some(session) = lane.get(anchor.idx).and_then(|bar| session_of(market, bar)) else {
                continue;
            };
            let mut sums = VwapSums::default();
            let (mut sessions, mut proxied) = (0usize, 0usize);
            let mut failed = None;
            for bar in &lane[anchor.idx..] {
                let stored = session_of(market, bar)
                    .and_then(|day| src.vp.session_sum(market, instrument, day, cutoff_ns))
                    .and_then(|sum| sum_on_lane(&sum, bar, scale));
                let step = match stored {
                    Some(part) => sums.add(part),
                    None => {
                        proxied += 1;
                        sums.add_bar(bar)
                    }
                };
                if let Err(error) = step {
                    failed = Some(error);
                    break;
                }
                sessions += 1;
            }
            if let Some(error) = failed {
                missing.push(format!("AVWAP_ERROR: {}: {error}", anchor.label));
                continue;
            }
            anchors.push(AnchorVwap {
                label: anchor.label,
                session,
                sums,
                sessions,
                proxied,
            });
        }
        (anchors, missing)
    }

    /// The level engine's recent session-profile window (STR-32 §1-1 E2 ③) of
    /// `instrument` on `lane` as knowable at `cutoff_ns` (module doc,
    /// "Confluence"): the stored profiles of the lane's last
    /// [`VP_WINDOW_SESSIONS`] sessions, each on the lane's basis
    /// ([`stored_on_lane`]) and rebinned to the window grid
    /// (`ProfileGrid::for_window` of the window's high and `atr`), folded; their
    /// POC, value area and nodes as `D1` evidence. Never refuses the view: what
    /// does not fold is the status's cause.
    pub(crate) fn session_profiles(
        src: &LevelSources<'_>,
        instrument: &str,
        market: MarketId,
        lane: &[Bar],
        atr: AtrValue,
        cutoff_ns: i64,
    ) -> (Vec<Evidence>, VpStatus) {
        let window = &lane[lane.len().saturating_sub(VP_WINDOW_SESSIONS)..];
        let mut status = VpStatus {
            window: window.len(),
            ..VpStatus::default()
        };
        if !src.vp.has_lake() {
            status.cause = Some(VP_NO_LAKE_CAUSE.to_owned());
            return (Vec::new(), status);
        }
        if let Some(error) = src.vp_error {
            status.cause = Some(format!("세션 매물대 읽기 실패 — {error}"));
            return (Vec::new(), status);
        }
        let (Some(first), Some(last)) = (window.first(), window.last()) else {
            status.cause = Some("세션 매물대 창 없음 — 일봉이 없다".to_owned());
            return (Vec::new(), status);
        };
        let picked: Vec<(&Bar, &BookSession)> = window
            .iter()
            .filter_map(|bar| {
                let session = session_of(market, bar)?;
                Some((bar, src.vp.session(market, instrument, session, cutoff_ns)?))
            })
            .collect();
        if picked.is_empty() {
            let held = src.vp.held_from(market).map_or_else(
                || "보관한 월 없음".to_owned(),
                |from| format!("{from} 이후 월 보관"),
            );
            let day =
                |bar: &Bar| session_of(market, bar).map_or_else(String::new, |d| d.to_string());
            status.cause = Some(format!(
                "세션 매물대 없음 — {instrument} {}~{} 에 이 시각 알 수 있는 volume_profiles 행이 \
                 없다({held})",
                day(first),
                day(last)
            ));
            return (Vec::new(), status);
        }
        let folded = fold_session_profiles(market, window, &picked, atr);
        let (merged, sources, off_basis) = match folded {
            Ok(folded) => folded,
            Err(error) => {
                status.cause = Some(format!("세션 매물대 계산 오류 — {error}"));
                return (Vec::new(), status);
            }
        };
        status.off_basis = off_basis;
        status.sessions = picked.len() - off_basis;
        if status.sessions == 0 {
            status.cause = Some(format!(
                "세션 매물대 {off_basis}개가 모두 일봉의 가격 기준·자릿수와 맞지 않아 제외됐다"
            ));
            return (Vec::new(), status);
        }
        let levels = match profile_levels(&merged, &VpParams::default()) {
            Ok(Some(levels)) => levels,
            Ok(None) => {
                status.cause = Some("세션 매물대 거래량 0 — 접은 세션에 거래량이 없다".to_owned());
                return (Vec::new(), status);
            }
            Err(error) => {
                status.cause = Some(format!("세션 매물대 계산 오류 — {error}"));
                return (Vec::new(), status);
            }
        };
        status.folded_m5 = sources.get("M5").copied().unwrap_or(0);
        status.regular_m1 = sources.get("M1").copied().unwrap_or(0);
        status.bar_source = Some(
            match (sources.contains_key("M1"), sources.contains_key("M5")) {
                (true, true) => "M1+M5",
                (false, true) => "M5",
                _ => "M1",
            },
        );
        let age = u32::try_from(window.len()).ok();
        let mut evidence = level_engine::profile_evidence(
            PivotTimeframe::D1,
            &levels,
            VP_WINDOW_LABEL,
            Some(atr),
            age,
        );
        // SB-61: a level read off M5 sessions is a band, half the median M5 range either side.
        if sources.contains_key("M5") {
            let half = (0.5 * M5_RANGE_ATR * atr.stat() * 10f64.powi(i32::from(atr.price_scale())))
                .ceil() as i64;
            for item in &mut evidence {
                let (Ok(lo), Ok(hi)) = (
                    Fixed::new(item.lo.raw().saturating_sub(half), item.lo.scale()),
                    Fixed::new(item.hi.raw().saturating_add(half), item.hi.scale()),
                ) else {
                    continue;
                };
                if lo.raw() > 0 {
                    item.lo = lo;
                    item.hi = hi;
                    item.label.push_str("~M5band");
                }
            }
        }
        (evidence, status)
    }

    /// The nearest support zone strictly below `anchor` on `levels`.
    fn zones(
        &self,
        instrument: &str,
        market: MarketId,
        levels: (&KeyLevels, AtrValue),
        anchor: Price,
        clocks: (i64, i64, i64),
        quality: Quality,
    ) -> Result<Option<NormalizedFact>> {
        let (key_levels, atr) = levels;
        let mut datum = Datum::default().value(ZONE_ANCHOR, anchor);
        if let Some(zone) = nearest_support_zone(key_levels, anchor, Some(atr), None, false)? {
            datum = datum
                .value(ZONE_LO, zone.lo)
                .value(ZONE_HI, zone.hi)
                .code(ZONE_ROLE, zone.role.label());
        }
        Ok(self.fact(ZONES, instrument, market, clocks, quality, datum))
    }

    /// The bands around `anchor` of the held daily evidence and `extra` (an
    /// hour's zones), on the daily evidence's scale. `None` without a route or
    /// without a market tick at `anchor`.
    #[allow(clippy::too_many_arguments)]
    fn confluence(
        &self,
        instrument: &str,
        market: MarketId,
        evidence: (&Confluence, &[Evidence], &[String]),
        codes: &[(&'static str, String)],
        prior: Option<&ConfGen>,
        anchor: Price,
        clocks: (i64, i64, i64),
        quality: Quality,
    ) -> Result<Option<(NormalizedFact, ConfGen)>> {
        let (held, extra, degraded) = evidence;
        // A non-positive anchor has no tick: no bands, not a refused view.
        let Ok(tick) = tick_size(market, anchor) else {
            return Ok(None);
        };
        let folded: Vec<Evidence> = held.evidence.iter().chain(extra).cloned().collect();
        let set = level_engine::build_bands(anchor, held.atr, tick, &folded, BandWidth::PER_TF)?;
        let mut datum = confluence_datum(&set, &folded, &held.vp, &held.hold)?;
        let listed: Vec<(String, i64, i64, &'static str)> = set
            .supports_nearest()
            .into_iter()
            .take(CONF_BANDS_PER_SIDE)
            .chain(
                set.resistances_nearest()
                    .into_iter()
                    .take(CONF_BANDS_PER_SIDE),
            )
            .chain(set.inside.first())
            .map(|band| {
                (
                    band_id(band).0,
                    band.lo.raw(),
                    band.hi.raw(),
                    band.state.code(),
                )
            })
            .collect();
        let edge = (CONF_GENERATION_EDGE_ATR
            * held.atr.stat()
            * 10f64.powi(i32::from(held.atr.price_scale())))
        .ceil() as i64;
        let generation = ConfGen::next(prior, listed, edge.max(1));
        let generation_value = i64::try_from(generation.generation)
            .map_err(|_| contract("a confluence generation overflows"))?;
        datum = datum
            .value(CONF_AS_OF_NS, fixed(clocks.0, 0)?)
            .value(CONF_GENERATION, fixed(generation_value, 0)?);
        if let Some(history) = &held.history {
            datum = datum.note(CONF_HISTORY, history);
        }
        if !degraded.is_empty() {
            datum = datum.note(CONF_DEGRADED, &degraded.join("; "));
        }
        if !held.anchors.is_empty() {
            let read: Vec<String> = held
                .anchors
                .iter()
                .map(|a| {
                    let src = match (a.proxied, a.sessions) {
                        (0, _) => "SESSION_SUMS",
                        (p, n) if p == n => "D1_PROXY",
                        _ => "MIXED",
                    };
                    format!(
                        "{}:{} avwap_src={src} sums={}/{} proxy={}/{}",
                        a.label,
                        a.session,
                        a.sessions - a.proxied,
                        a.sessions,
                        a.proxied,
                        a.sessions
                    )
                })
                .collect();
            datum = datum.note(AVWAP_ANCHORS, &read.join(","));
        }
        if !held.anchors_missing.is_empty() {
            datum = datum.note(AVWAP_MISSING, &held.anchors_missing.join("; "));
        }
        for (key, value) in codes {
            datum = datum.code(key, value);
        }
        datum = datum
            .code(TREND_D1, &trend_structure_code(&held.trend.d1))
            .code(TREND_W1, &trend_structure_code(&held.trend.w1));
        for (label, ppm) in &held.trend.slopes {
            datum = datum.value(&trend_slope_key(label), fixed(*ppm, 0)?);
        }
        if let Some(quality) = held.trend.quality {
            datum = datum.value(
                TREND_QUALITY,
                fixed(
                    (quality * 1000.0).round_ties_even() as i64,
                    CONF_STRENGTH_SCALE,
                )?,
            );
        }
        Ok(self
            .fact(CONFLUENCE, instrument, market, clocks, quality, datum)
            .map(|fact| (fact, generation)))
    }

    /// A completed `H1` bar → the zones against its close (module doc).
    fn hour(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        if self.route(view.market, ZONES).is_none() {
            return Ok(());
        }
        let Some(hour) = view.facts.get(&CapabilityId(HOURS.to_string())) else {
            return Ok(());
        };
        if !matches!(hour.quality, Quality::Healthy | Quality::Degraded) {
            return Ok(());
        }
        let key = (hour.occurred_at_ns, hour.revision);
        if state.last_hour.is_some_and(|last| key <= last) {
            return Ok(());
        }
        state.last_hour = Some(key);
        let Some(Daily {
            provenance,
            zone_inputs,
            levels: Some((atr, key_levels)),
            next_rebase,
            ..
        }) = state.daily
        else {
            return Ok(());
        };
        // The levels are on the basis of the day's close; an hour of a session
        // from an ex-date on is not, and no factor carries them forward: a cut
        // (module doc, "The price basis"). The ex-day's own daily bar re-bases
        // them at its close.
        if next_rebase
            .is_some_and(|ex| local_date(view.market, hour.occurred_at_ns.saturating_sub(1)) >= ex)
        {
            return Ok(());
        }
        // An hour that ended before the day's close is older than the zones
        // the day itself published, so `publish` never takes it: the day's
        // levels are never judged against an earlier hour.
        let close = hour
            .values
            .get("close")
            .ok_or_else(|| {
                contract(format!(
                    "the {HOURS} bar of {} has no close",
                    view.instrument
                ))
            })?
            .normalize_to(key_levels.scale())
            .map_err(|error| {
                contract(format!(
                    "the {HOURS} close of {} is off the daily grid: {error}",
                    view.instrument
                ))
            })?;
        let clocks = (
            hour.occurred_at_ns,
            hour.available_at_ns.max(provenance.available_at_ns),
            view.decision_at_ns,
        );
        let quality = worse_of(hour.quality, provenance.quality);
        if let Some(fact) = self.zones(
            &view.instrument,
            view.market,
            (&key_levels, atr),
            close,
            clocks,
            quality,
        )? {
            let read_set = super::identity::input_digest(
                "ZONES.H1",
                [zone_inputs, super::identity::fact_digest(hour)],
            );
            publish(state, ZONES, with_bar_inputs(fact, read_set), out)?;
        }
        Ok(())
    }

    /// The `STRUCTURE.TIERS` fact of `held` and the lower tiers read through
    /// `at.through_ns` (`derive_tiers.rs`); `None` without a route.
    fn tiers_fact(
        &self,
        instrument: &str,
        market: MarketId,
        bars: &BarStore,
        held: &DailyTiers,
        at: TiersAt,
    ) -> Result<Option<NormalizedFact>> {
        let TiersAt {
            through_ns,
            mut clocks,
            mut quality,
            mut lineage,
            label,
        } = at;
        let (h1, h1_inputs) = lower_tier(
            bars,
            instrument,
            (Timeframe::H1, PivotTimeframe::H1),
            through_ns,
            held.lane_from_ns,
        )?;
        let (m15, m15_inputs) = lower_tier(
            bars,
            instrument,
            (Timeframe::M15, PivotTimeframe::M15),
            through_ns,
            held.lane_from_ns,
        )?;
        for (inputs, digest) in [h1_inputs, m15_inputs].into_iter().flatten() {
            clocks.1 = clocks.1.max(inputs.available_at_ns);
            quality = worse_of(quality, inputs.quality);
            lineage.push(digest);
        }
        let (values, codes) = derive_tiers::tiers_keys(held, &h1, &m15)?;
        let datum = Datum {
            values,
            codes,
            flags: BTreeMap::new(),
        };
        Ok(self
            .fact(TIERS, instrument, market, clocks, quality, datum)
            .map(|fact| with_bar_inputs(fact, super::identity::input_digest(label, lineage))))
    }

    /// A completed `M15` bar of a regular session → `STRUCTURE.SETUPS_M15` (module doc,
    /// "Intraday setups"). An unchanged result is not news (`publish`).
    fn intraday_setups(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        bars: &BarStore,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        if self.route(view.market, SETUPS_M15).is_none() {
            return Ok(());
        }
        let Some(bar) = view.facts.get(&CapabilityId(QUARTERS.to_string())) else {
            return Ok(());
        };
        if !matches!(bar.quality, Quality::Healthy | Quality::Degraded) {
            return Ok(());
        }
        let market = view.market;
        let calendar = self.calendar(market)?;
        let end_ns = bar.occurred_at_ns;
        let today = local_date(market, end_ns.saturating_sub(1));
        let Some(session) = session_interval(Timeframe::D1, calendar, today)? else {
            return Ok(());
        };
        if end_ns <= session.start_ns || end_ns > session.end_ns {
            return Ok(());
        }
        let Some(held) = state.setups_window.clone() else {
            return Ok(());
        };
        let judged_on = (
            bar.occurred_at_ns,
            bar.revision,
            bars.generation(&view.instrument, Timeframe::M15),
            held.read_set,
            held.day,
            state.daily.map(|daily| daily.key),
            self.tod_profiles
                .get(&(view.instrument.clone(), today))
                .map(|held| held.as_ref().map_or(0, Vec::len)),
        );
        if state.last_setups == Some(judged_on) {
            return Ok(());
        }
        state.last_setups = Some(judged_on);
        let mut clocks = (
            end_ns,
            bar.available_at_ns.max(held.available_at_ns),
            view.decision_at_ns,
        );
        let mut quality = worse_of(bar.quality, held.quality);
        let mut lineage = vec![held.read_set, super::identity::fact_digest(bar)];
        let judged = self.intraday_judgment(
            &held,
            state.daily.as_ref(),
            view,
            bars,
            (today, session.start_ns, end_ns),
            &mut clocks,
            &mut quality,
            &mut lineage,
        )?;
        let datum = match judged {
            Ok(datum) => datum,
            Err(why) => Datum::default()
                .flag(SETUPS_JUDGED, false)
                .value(SETUPS_AS_OF, fixed(yyyymmdd(today), 0)?)
                .code(SETUPS_UNJUDGED, &why),
        };
        let Some(fact) = self.fact(SETUPS_M15, &view.instrument, market, clocks, quality, datum)
        else {
            return Ok(());
        };
        let digest = super::identity::input_digest("SETUPS.M15", lineage);
        publish(state, SETUPS_M15, with_bar_inputs(fact, digest), out)
    }

    /// The intraday judgment of `held` at the `M15` bar ending `end_ns` of `today` (opening at
    /// `open_ns`), or why not (module doc, "Intraday setups"); `clocks`, `quality` and
    /// `lineage` take the session's bars read.
    #[allow(clippy::too_many_arguments)]
    fn intraday_judgment(
        &self,
        held: &SetupsWindow,
        daily: Option<&Daily>,
        view: &TruthView,
        bars: &BarStore,
        (today, open_ns, end_ns): (chrono::NaiveDate, i64, i64),
        clocks: &mut (i64, i64, i64),
        quality: &mut Quality,
        lineage: &mut Vec<[u8; 32]>,
    ) -> Result<std::result::Result<Datum, String>> {
        let market = view.market;
        let calendar = self.calendar(market)?;
        if let Some(why) = &held.unjudged {
            return Ok(Err(format!("D1_UNJUDGED:{why}")));
        }
        if super::liquidity_floor::previous_session(calendar, today) != Some(held.day) {
            return Ok(Err(format!("D1_WINDOW_STALE:{}", held.day)));
        }
        if let Some(ex) = daily.and_then(|daily| daily.next_rebase)
            && today >= ex
        {
            return Ok(Err(format!("EX_DATE_TODAY:{ex}")));
        }
        // The session's completed `M15` bars from its open through the bar.
        let lane = held_bars(bars, &view.instrument, Timeframe::M15)?;
        let end = bars
            .completed(&view.instrument, Timeframe::M15)
            .take_while(|done| done.provenance.occurred_at_ns <= end_ns)
            .count();
        let from = lane[..end].partition_point(|kept| kept.ts_ns() < open_ns);
        let today_bars = &lane[from..end];
        let Some(first) = today_bars.first() else {
            return Ok(Err("M15_NOT_FROM_OPEN".to_owned()));
        };
        if first.ts_ns() != open_ns {
            return Ok(Err("M15_NOT_FROM_OPEN".to_owned()));
        }
        if let (Some(inputs), Some(digest)) = (
            bars.input_window(&view.instrument, Timeframe::M15, from..end),
            bars.input_digest(&view.instrument, Timeframe::M15, from..end),
        ) {
            clocks.1 = clocks.1.max(inputs.available_at_ns);
            *quality = worse_of(*quality, inputs.quality);
            lineage.push(digest);
        }
        // The time-of-day RVOL (module doc): the bars' volume so far over the past sessions'.
        let elapsed = end_ns - open_ns;
        let so_far: i64 = today_bars.iter().map(Bar::volume).sum();
        let rvol = match self.tod_profiles.get(&(view.instrument.clone(), today)) {
            None => {
                return Ok(Err(format!(
                    "{INTRADAY_VOLUME_PARTIAL}:TOD_PROFILES_NOT_SET"
                )));
            }
            Some(Err(why)) => return Ok(Err(format!("{INTRADAY_VOLUME_PARTIAL}:{why}"))),
            Some(Ok(profiles)) => {
                let past: Vec<i64> = profiles
                    .iter()
                    .filter_map(|profile| stock_data::intraday::profile_at(profile, elapsed))
                    .collect();
                match stock_data::intraday_levels::rvol_time_of_day(
                    so_far,
                    &past,
                    elapsed,
                    TOD_OPENING_FLOOR_NS,
                    super::regular_sessions::BASELINE_SESSIONS,
                )? {
                    Some(rvol) => rvol,
                    None if elapsed < TOD_OPENING_FLOOR_NS => {
                        return Ok(Err(format!(
                            "{INTRADAY_VOLUME_PARTIAL}:RVOL_TOD_OPENING_FLOOR"
                        )));
                    }
                    None if past.len() < super::regular_sessions::BASELINE_SESSIONS => {
                        return Ok(Err(format!(
                            "{INTRADAY_VOLUME_PARTIAL}:RVOL_TOD_BASELINE_SHORT:{}",
                            past.len()
                        )));
                    }
                    None => {
                        return Ok(Err(format!(
                            "{INTRADAY_VOLUME_PARTIAL}:RVOL_TOD_ZERO_BASELINE"
                        )));
                    }
                }
            }
        };
        // The session's bar, on the window's price scale and the daily rules' volume terms.
        let Some(last_daily) = held.bars.last() else {
            return Ok(Err("D1_UNJUDGED:EMPTY_WINDOW".to_owned()));
        };
        let scale = last_daily.close().scale();
        let on_scale = |price: Price| price.normalize_to(scale);
        let high = today_bars
            .iter()
            .map(Bar::high)
            .max_by(|a, b| to_f64(*a).total_cmp(&to_f64(*b)))
            .expect("a bar from the open");
        let low = today_bars
            .iter()
            .map(Bar::low)
            .min_by(|a, b| to_f64(*a).total_cmp(&to_f64(*b)))
            .expect("a bar from the open");
        let close = today_bars.last().expect("a bar from the open").close();
        let (Ok(open), Ok(high), Ok(low), Ok(close)) = (
            on_scale(first.open()),
            on_scale(high),
            on_scale(low),
            on_scale(close),
        ) else {
            return Ok(Err("M15_PRICE_SCALE".to_owned()));
        };
        let recent = &held.bars[held.bars.len().saturating_sub(VOLUME_WINDOW)..];
        #[allow(clippy::cast_precision_loss)]
        let mean_volume =
            recent.iter().map(|bar| bar.volume() as f64).sum::<f64>() / recent.len() as f64;
        #[allow(clippy::cast_possible_truncation)]
        let volume = (to_f64(rvol) * mean_volume).round() as i64;
        let partial = Bar::new(open_ns, open, high, low, close, volume.max(0))
            .map_err(|error| contract(format!("{}'s session bar: {error}", view.instrument)))?;
        let mut window: Vec<Bar> = held.bars.clone();
        window.push(partial);
        if window.len() > SETUPS_WINDOW {
            window.drain(..window.len() - SETUPS_WINDOW);
        }
        let days: Vec<i32> = window
            .iter()
            .map(|bar| date32(local_date(market, bar.ts_ns())))
            .collect();
        let mut datum = Datum::default()
            .flag(SETUPS_JUDGED, true)
            .value(SETUPS_AS_OF, fixed(yyyymmdd(today), 0)?)
            .value(SETUPS_M15_TOD_RVOL, rvol)
            .code(VOLUME_BASIS, VOLUME_BASIS_TOD_RVOL);
        for hit in setups::scan(&window, &days, setups_money_floor(market)) {
            if !INTRADAY_TIMINGS.contains(&hit.timing) {
                continue;
            }
            let fired = SetupFired {
                setup: hit.setup,
                timing: hit.timing,
                ready: hit.bucket == Bucket::Ready,
                proximity_ok: hit.proximity_ok(),
                observe_only: hit.observe_only(),
            };
            if !fired.candidate_shaped() {
                continue;
            }
            let id = setups::fact_id(hit.setup, hit.timing);
            datum = datum
                .value(&setup_key(&id, SETUP_ENTRY), fixed_from_stat(hit.entry)?)
                .value(
                    &setup_key(&id, SETUP_INVALIDATION),
                    fixed_from_stat(hit.invalidation)?,
                )
                .value(&setup_key(&id, SETUP_DETECTED_AT_NS), fixed(end_ns, 0)?)
                .flag(&setup_key(&id, SETUP_FIRED), hit.fired)
                .flag(&setup_key(&id, SETUP_BUCKET_READY), fired.ready)
                .flag(&setup_key(&id, SETUP_PROXIMITY_OK), fired.proximity_ok);
        }
        Ok(Ok(datum))
    }

    /// A completed `M15` or `H1` bar → the tiers through its end: the day's
    /// long tiers and the lower lanes read again (`derive_tiers.rs`). As the
    /// confluence: a view carrying both is read on its `M15` bar, the ex-date
    /// cut applies, an older or unchanged result is not news.
    fn intraday_tiers(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        bars: &BarStore,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        if self.route(view.market, TIERS).is_none() {
            return Ok(());
        }
        let Some((code, bar)) = [QUARTERS, HOURS].into_iter().find_map(|code| {
            view.facts
                .get(&CapabilityId(code.to_string()))
                .map(|fact| (code, fact))
        }) else {
            return Ok(());
        };
        if !matches!(bar.quality, Quality::Healthy | Quality::Degraded) {
            return Ok(());
        }
        let (Some(daily), Some(held)) = (state.daily, &state.tiers) else {
            return Ok(());
        };
        if daily
            .next_rebase
            .is_some_and(|ex| local_date(view.market, bar.occurred_at_ns.saturating_sub(1)) >= ex)
        {
            return Ok(());
        }
        let read = (
            code,
            bar.occurred_at_ns,
            bar.revision,
            bars.generation(&view.instrument, Timeframe::H1),
            bars.generation(&view.instrument, Timeframe::M15),
            Some(daily.key),
        );
        if state.last_tiers == Some(read) {
            return Ok(());
        }
        state.last_tiers = Some(read);
        let at = TiersAt {
            through_ns: bar.occurred_at_ns,
            clocks: (
                bar.occurred_at_ns,
                bar.available_at_ns.max(daily.provenance.available_at_ns),
                view.decision_at_ns,
            ),
            quality: worse_of(bar.quality, daily.provenance.quality),
            lineage: vec![daily.zone_inputs, super::identity::fact_digest(bar)],
            label: "TIERS.INTRADAY",
        };
        let Some(fact) = self.tiers_fact(&view.instrument, view.market, bars, held, at)? else {
            return Ok(());
        };
        publish(state, TIERS, fact, out)
    }

    /// A completed `M15` or `H1` bar → the confluence bands against its close
    /// (module doc, "Confluence"): the day's evidence and the zones of the
    /// store's `H1` and `M15` lanes through the bar's end. A view carrying
    /// both is judged on its `M15` bar. A bar older than the fact last
    /// published, or an unchanged result, is not news (`publish`); the bar
    /// ending at the day's own close re-judges it as its next revision.
    fn intraday_confluence(
        &self,
        state: &mut Instrument,
        view: &TruthView,
        bars: &BarStore,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<()> {
        if self.route(view.market, CONFLUENCE).is_none() {
            return Ok(());
        }
        let Some((code, bar)) = [QUARTERS, HOURS].into_iter().find_map(|code| {
            view.facts
                .get(&CapabilityId(code.to_string()))
                .map(|bar| (code, bar))
        }) else {
            return Ok(());
        };
        if !matches!(bar.quality, Quality::Healthy | Quality::Degraded) {
            return Ok(());
        }
        let (Some(daily), Some(held)) = (state.daily, &state.confluence) else {
            return Ok(());
        };
        // As the zones (`hour`): a bar of a session from an ex-date on is not
        // on the day's basis.
        if daily
            .next_rebase
            .is_some_and(|ex| local_date(view.market, bar.occurred_at_ns.saturating_sub(1)) >= ex)
        {
            return Ok(());
        }
        // The same bar on the same daily state folds to the same bands: a view that repeats them
        // (the drain hands back the instrument's own published fact) has nothing new to fold.
        let refold = (code, bar.occurred_at_ns, bar.revision, daily.key);
        if state.last_refold == Some(refold) {
            return Ok(());
        }
        state.last_refold = Some(refold);
        let scale = held.atr.price_scale();
        let close = bar
            .values
            .get("close")
            .ok_or_else(|| {
                contract(format!(
                    "the {code} bar of {} has no close",
                    view.instrument
                ))
            })?
            .normalize_to(scale)
            .map_err(|error| {
                contract(format!(
                    "the {code} close of {} is off the daily grid: {error}",
                    view.instrument
                ))
            })?;
        let mut clocks = (
            bar.occurred_at_ns,
            bar.available_at_ns.max(daily.provenance.available_at_ns),
            view.decision_at_ns,
        );
        let mut quality = worse_of(bar.quality, daily.provenance.quality);
        let mut lineage = vec![daily.zone_inputs, super::identity::fact_digest(bar)];
        let mut extra = Vec::new();
        let mut degraded = held.degraded.clone();
        if bar.quality != Quality::Healthy {
            let at = local_datetime(bar.occurred_at_ns, market_tz(view.market));
            degraded.push(format!(
                "{code} {} (이 봉 {})",
                bar.quality.code(),
                at.format("%Y-%m-%d %H:%M")
            ));
        }
        for (pivot, timeframe) in [
            (PivotTimeframe::H1, Timeframe::H1),
            (PivotTimeframe::M15, Timeframe::M15),
        ] {
            // The lane's bars that ended by the bar's end, from the daily
            // lane's first bar on; a lane the store does not keep adds none.
            let lane = held_bars(bars, &view.instrument, timeframe)?;
            let end = bars
                .completed(&view.instrument, timeframe)
                .take_while(|done| done.provenance.occurred_at_ns <= bar.occurred_at_ns)
                .count();
            let from = lane[..end].partition_point(|kept| kept.ts_ns() < held.lane_from_ns);
            if from >= end {
                continue;
            }
            let (Some(inputs), Some(digest)) = (
                bars.input_window(&view.instrument, timeframe, from..end),
                bars.input_digest(&view.instrument, timeframe, from..end),
            ) else {
                continue;
            };
            for evidence in level_engine::tf_zone_evidence(pivot, &lane[from..end])? {
                extra.push(on_scale_outward(evidence, scale)?);
            }
            clocks.1 = clocks.1.max(inputs.available_at_ns);
            quality = worse_of(quality, inputs.quality);
            lineage.push(digest);
            degraded.extend(quality_cause(
                bars,
                &view.instrument,
                view.market,
                timeframe,
                from..end,
            ));
        }
        // The intraday evidence and the anchored VWAPs through this bar
        // (module doc, "Confluence").
        let intraday = intraday_inputs(
            bars,
            &view.instrument,
            view.market,
            bar.occurred_at_ns,
            held,
        )?;
        let mut codes = vec![(
            INTRA_RESOLUTION,
            intraday.resolution.unwrap_or("M1").to_owned(),
        )];
        let mut kinds = BTreeSet::new();
        for evidence in &intraday.evidence {
            kinds.insert(evidence.kind.code());
            extra.push(on_scale_outward(evidence.clone(), scale)?);
        }
        codes.push((
            INTRA_SOURCES,
            if kinds.is_empty() {
                "NONE".to_owned()
            } else {
                kinds.into_iter().collect::<Vec<_>>().join("+")
            },
        ));
        if !intraday.missing.is_empty() {
            let missing: Vec<String> = intraday
                .missing
                .iter()
                .map(|(code, detail)| format!("{code}: {detail}"))
                .collect();
            codes.push((
                INTRA_MISSING,
                bounded_note(&missing.join("; ")).into_owned(),
            ));
        }
        extra.extend(anchored_vwap_evidence(
            &held.anchors,
            held.atr,
            &intraday.session,
        )?);
        let read_set = super::identity::input_digest("CONFLUENCE.INTRADAY", lineage);
        let Some(fact) = self.confluence(
            &view.instrument,
            view.market,
            (held, &extra, &degraded),
            &codes,
            state.conf_gen.as_ref(),
            close,
            clocks,
            quality,
        )?
        else {
            return Ok(());
        };
        let (fact, generation) = fact;
        state.conf_gen = Some(generation);
        let basis = held.volume_basis;
        publish(
            state,
            CONFLUENCE,
            with_volume_basis(with_bar_inputs(fact, read_set), basis),
            out,
        )
    }

    /// The `M15` re-measurement (module doc): for each market whose latest
    /// boundary at the view's instant is past the one it was last measured
    /// at, every instrument whose latest session activity is older than the
    /// boundary, measured there. Returns what the committed instruments
    /// published (the view's own is in `state`) and the boundaries passed.
    fn remeasure(
        &self,
        view: &TruthView,
        state: &mut Instrument,
        out: &mut Vec<NormalizedFact>,
    ) -> Result<Remeasured> {
        let now = view.decision_at_ns;
        let mut remeasured = Vec::new();
        let mut passed = Vec::new();
        for (code, calendar) in &self.calendars {
            let market = MarketId::from_code(code).map_err(|error| contract(error.to_string()))?;
            if self.route(market, SESSION_ACTIVITY).is_none() {
                continue;
            }
            let Some(boundary) = latest_boundary(calendar.as_ref(), market, now) else {
                continue;
            };
            if self
                .boundaries
                .get(code)
                .is_some_and(|last| *last >= boundary)
            {
                continue;
            }
            let ids: BTreeSet<&str> = self
                .instruments
                .keys()
                .map(String::as_str)
                .chain([view.instrument.as_str()])
                .collect();
            for id in ids {
                let own = id == view.instrument;
                let instrument = if own {
                    &*state
                } else {
                    match self.instruments.get(id) {
                        Some(held) => held,
                        None => continue,
                    }
                };
                let Some(track) = &instrument.session else {
                    continue;
                };
                if instrument.market != market
                    || instrument
                        .published
                        .get(SESSION_ACTIVITY)
                        .is_some_and(|last| last.occurred_at_ns >= boundary)
                {
                    continue;
                }
                let Some(fact) = self.activity(id, market, track, boundary, now)? else {
                    continue;
                };
                let Some(fact) = stamp(&instrument.published, SESSION_ACTIVITY, fact)? else {
                    continue;
                };
                out.push(fact.clone());
                if own {
                    state.published.insert(SESSION_ACTIVITY, fact);
                } else {
                    remeasured.push((id.to_string(), fact));
                }
            }
            passed.push((*code, boundary));
        }
        Ok((remeasured, passed))
    }
}

// ── pure helpers ─────────────────────────────────────────────────────────────

/// Stamps `fact` against what was last published for `capability` (module
/// doc, "Clocks and revisions"): `Some` with its revision when it is news.
///
/// News is judged on the datum — values, codes, flags, quality — never on its
/// receipt clock. Codes include the declared whole-bar input digest: new input
/// knowledge survives an unchanged computed value without a revision per tick.
pub(super) fn stamp(
    published: &BTreeMap<&'static str, NormalizedFact>,
    capability: &'static str,
    mut fact: NormalizedFact,
) -> Result<Option<NormalizedFact>> {
    match published.get(capability) {
        Some(last) if last.occurred_at_ns > fact.occurred_at_ns => Ok(None),
        Some(last) if last.occurred_at_ns == fact.occurred_at_ns => {
            if last.values == fact.values
                && last.codes == fact.codes
                && last.flags == fact.flags
                && last.quality == fact.quality
            {
                return Ok(None);
            }
            fact.revision = last
                .revision
                .checked_add(1)
                .ok_or_else(|| contract(format!("{capability} revision overflows")))?;
            Ok(Some(fact))
        }
        _ => {
            fact.revision = 0;
            Ok(Some(fact))
        }
    }
}

/// Expose input lineage in the same fact and evidence that consumers already
/// read. No sidecar, alternate score or reconstructed source version.
/// The `volume_basis` code of a daily fact that reads volume (module doc, "Volume basis").
pub const VOLUME_BASIS: &str = "volume_basis";
/// Every session read at its regular-session volume (KR from the KRX after-market's first).
pub const VOLUME_BASIS_REGULAR: &str = "REGULAR_SESSION";
/// The stored daily volume, which is the regular session's (a US lane; a KR lane before the KRX
/// after-market's first session).
pub const VOLUME_BASIS_DAILY: &str = "DAILY";
/// The official daily volume (after-market included) because a session's regular volume is not
/// known at the view (`regular_session_values` has no row of it yet).
pub const VOLUME_BASIS_DAILY_REGULAR_UNKNOWN: &str = "DAILY:REGULAR_VOLUME_UNKNOWN";

/// `fact` with its [`VOLUME_BASIS`] code.
fn with_volume_basis(mut fact: NormalizedFact, basis: &str) -> NormalizedFact {
    fact.codes.insert(VOLUME_BASIS.into(), basis.into());
    fact
}

pub(super) fn with_bar_inputs(mut fact: NormalizedFact, digest: [u8; 32]) -> NormalizedFact {
    fact.codes
        .insert(BAR_INPUT_DIGEST.into(), hex::encode(digest));
    fact.codes
        .insert(BAR_INPUT_VERSION.into(), BAR_READ_SET_V1.into());
    fact
}

/// The window profile of `picked` (each session's stored profile and the
/// lane's bar of it) on the grid of `window`'s high and `atr`, the bar sources
/// folded, and how many were left out ([`stored_on_lane`], or a grid the
/// window's does not divide).
fn fold_session_profiles(
    market: MarketId,
    window: &[Bar],
    picked: &[(&Bar, &BookSession)],
    atr: AtrValue,
) -> std::result::Result<(Profile, BTreeMap<&'static str, usize>, usize), KernelError> {
    let scale = atr.price_scale();
    let high = window
        .iter()
        .map(Bar::high)
        .max_by_key(|price| price.raw())
        .ok_or_else(|| KernelError::InvalidParameter {
            name: "window",
            reason: "no daily bar".to_owned(),
        })?;
    let grid = ProfileGrid::for_window(market, high, atr)?;
    let bin = Fixed::new(grid.bin(), scale)?;
    let mut merged = Profile::new(grid, VpSource::M1);
    let mut sources: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut off_basis = 0usize;
    for (bar, row) in picked {
        let Some(session) = stored_on_lane(row, bar, scale)? else {
            off_basis += 1;
            continue;
        };
        let Ok(session) = session.rebin(bin) else {
            off_basis += 1;
            continue;
        };
        merged.merge(&session)?;
        *sources.entry(row.bar_source).or_default() += 1;
    }
    Ok((merged, sources, off_basis))
}

/// A stored session's anchored-VWAP sums on the lane's scale `scale`, when
/// its prices sit inside `bar` (the lane's bar of the session), one bin of
/// slack either side ([`stored_on_lane`]'s basis test); `None` otherwise.
fn sum_on_lane(sum: &BookSum, bar: &Bar, scale: u8) -> Option<VwapSums> {
    let (num2, low, high, bin) = if sum.price_scale <= scale {
        let factor = 10i64.checked_pow(u32::from(scale - sum.price_scale))?;
        (
            sum.num2.checked_mul(i128::from(factor))?,
            sum.low_raw.checked_mul(factor)?,
            sum.high_raw.checked_mul(factor)?,
            sum.bin_width.checked_mul(factor)?,
        )
    } else {
        let factor = 10i64.checked_pow(u32::from(sum.price_scale - scale))?;
        if sum.bin_width % factor != 0 {
            return None;
        }
        (
            sum.num2 / i128::from(factor),
            sum.low_raw / factor,
            sum.high_raw / factor,
            sum.bin_width / factor,
        )
    };
    if sum.volume > 0 && (low < bar.low().raw() - bin || high > bar.high().raw() + bin) {
        return None;
    }
    Some(VwapSums {
        num2,
        volume: sum.volume,
    })
}

/// The anchored VWAPs as `D1` evidence points (`avwap:<label>`), each through
/// the day and then `session` (an intraday refold's bars of the session).
fn anchored_vwap_evidence(
    anchors: &[AnchorVwap],
    atr: AtrValue,
    session: &[Bar],
) -> Result<Vec<Evidence>> {
    let mut out = Vec::new();
    // A session on another scale than the day's adds nothing: the through-day sums stand.
    let same_scale = session
        .iter()
        .all(|bar| bar.price_scale() == atr.price_scale());
    for anchor in anchors {
        let mut sums = anchor.sums;
        if same_scale {
            for bar in session {
                sums.add_bar(bar)?;
            }
        }
        if let Some(price) = sums.price(atr.price_scale())? {
            out.push(Evidence::point(
                PivotTimeframe::D1,
                EvidenceKind::AnchoredVwap,
                price,
                Some(atr),
                None,
                format!("avwap:{}", anchor.label),
            ));
        }
    }
    Ok(out)
}

/// What a disclosure list says at `now_ns` for the daily key: the count
/// knowable then, mixed with the latest knowable instant.
/// The daily key's part of F4's context: its adverse filings ([`Derivation::set_adverse_days`])
/// and its quality gate ([`Derivation::set_f4_quality`]) — another list, coverage or gate
/// re-derives the day.
fn f4_stamp(adverse: Option<&AdverseDays>, quality: Option<bool>) -> u64 {
    use std::hash::{Hash, Hasher};
    if adverse.is_none() && quality.is_none() {
        return 0;
    }
    // The std hasher's keys are fixed: one list, one stamp, in every run.
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(adverse) = adverse {
        adverse.days.hash(&mut hasher);
        adverse.since.hash(&mut hasher);
    }
    quality.hash(&mut hasher);
    hasher.finish()
}

fn event_stamp(anchors: Option<&Vec<i64>>, now_ns: i64) -> u64 {
    let Some(anchors) = anchors else {
        return 0;
    };
    let known = anchors.partition_point(|at| *at <= now_ns);
    let latest = known
        .checked_sub(1)
        .and_then(|k| anchors.get(k))
        .copied()
        .unwrap_or(0);
    (known as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ latest as u64
}

/// The regular open of `market`'s session on `day` (KR 09:00, US 09:30 local).
fn regular_open_ns(market: MarketId, day: chrono::NaiveDate) -> Option<i64> {
    use chrono::TimeZone;
    let (hour, minute) = match market {
        MarketId::Kr => (9, 0),
        MarketId::Us => (9, 30),
    };
    market_tz(market)
        .from_local_datetime(&day.and_hms_opt(hour, minute, 0)?)
        .single()?
        .timestamp_nanos_opt()
}

/// What [`intraday_inputs`] read.
struct Intraday {
    evidence: Vec<Evidence>,
    resolution: Option<&'static str>,
    missing: Vec<(&'static str, String)>,
    session: Vec<Bar>,
}

/// The intraday evidence of the session the bar ending at `through_ns` is in
/// (module doc, "Confluence"), from the finest lane the store keeps for it
/// (`M1`, else `M5`, else `M15` — stated), the `M15` lane from the daily
/// lane's first bar through `through_ns` for the structure, and (US) the
/// premarket bars of the finest lane; plus that session's bars for the
/// anchored VWAPs. A kernel error is named, never a refused view.
fn intraday_inputs(
    bars: &BarStore,
    instrument: &str,
    market: MarketId,
    through_ns: i64,
    held: &Confluence,
) -> Result<Intraday> {
    let day = local_date(market, through_ns.saturating_sub(1));
    let Some(open_ns) = regular_open_ns(market, day) else {
        return Ok(Intraday {
            evidence: Vec::new(),
            resolution: None,
            missing: vec![("NO_SESSION_OPEN", format!("{day} has no regular open"))],
            session: Vec::new(),
        });
    };
    let mut chosen = (VpSource::M15, Timeframe::M15, 15 * 60_000_000_000i64);
    let mut session: Vec<Bar> = Vec::new();
    let mut premarket = None;
    for (src, timeframe, bar_ns) in [
        (VpSource::M1, Timeframe::M1, 60_000_000_000i64),
        (VpSource::M5, Timeframe::M5, 5 * 60_000_000_000),
        (VpSource::M15, Timeframe::M15, 15 * 60_000_000_000),
    ] {
        let lane = held_bars(bars, instrument, timeframe)?;
        let read: Vec<Bar> = lane
            .iter()
            .filter(|b| b.ts_ns() >= open_ns && b.ts_ns().saturating_add(bar_ns) <= through_ns)
            .copied()
            .collect();
        if read.is_empty() {
            continue;
        }
        if market == MarketId::Us && timeframe != Timeframe::M15 {
            let pre = lane.iter().filter(|b| {
                b.ts_ns() < open_ns
                    && b.ts_ns() >= open_ns - 5 * 3_600_000_000_000 - 1_800_000_000_000
            });
            premarket = pre.fold(None, |acc: Option<(Price, Price)>, b| {
                Some(match acc {
                    None => (b.high(), b.low()),
                    Some((h, l)) => (
                        if b.high().raw() > h.raw() {
                            b.high()
                        } else {
                            h
                        },
                        if b.low().raw() < l.raw() { b.low() } else { l },
                    ),
                })
            });
        }
        chosen = (src, timeframe, bar_ns);
        session = read;
        break;
    }
    let m15_lane = held_bars(bars, instrument, Timeframe::M15)?;
    let m15: Vec<Bar> = m15_lane
        .iter()
        .filter(|b| {
            b.ts_ns() >= held.lane_from_ns
                && b.ts_ns().saturating_add(15 * 60_000_000_000) <= through_ns
        })
        .copied()
        .collect();
    let tf_atr = wilder_atr(&m15, ATR_PERIOD)?;
    let input = IntradayInput {
        market,
        src: chosen.0,
        bar_ns: chosen.2,
        session: &session,
        session_start_ns: open_ns,
        through_ns,
        m15: &m15,
        premarket,
        premarket_expected: market == MarketId::Us,
        tf_atr,
    };
    Ok(match intraday_evidence(&input) {
        Ok(levels) => Intraday {
            evidence: levels.evidence,
            resolution: levels.resolution,
            missing: levels.missing,
            session,
        },
        Err(error) => Intraday {
            evidence: Vec::new(),
            resolution: levels_resolution(chosen.0),
            missing: vec![("INTRA_ERROR", error.to_string())],
            session,
        },
    })
}

/// The resolution label of a lane (`intraday_bands`' own).
fn levels_resolution(src: VpSource) -> Option<&'static str> {
    match src {
        VpSource::M5 => Some("INTRA_FROM_M5"),
        VpSource::M15 => Some("INTRA_FROM_M15"),
        VpSource::M1 | VpSource::D1Proxy => None,
    }
}

/// The session of a daily bar (`stock_analysis::price_basis::bar_date`).
fn session_of(market: MarketId, bar: &Bar) -> Option<chrono::NaiveDate> {
    let days = stock_analysis::price_basis::bar_date(market, bar.ts_ns());
    // 719 163 = days from 0001-01-01 to 1970-01-01.
    chrono::NaiveDate::from_num_days_from_ce_opt(days.checked_add(719_163)?)
}

/// A stored session profile on the lane's scale `scale`, when it is on the
/// lane's price basis: its prices — the lowest bin's floor to the highest
/// bin's ceiling — sit inside `bar`, the lane's bar of the session, one bin of
/// slack either side (a profile of a session the lane re-based, or of minutes
/// on another basis, does not). `Ok(None)` when it is not, or its bin does not
/// carry to `scale` exactly.
fn stored_on_lane(
    row: &BookSession,
    bar: &Bar,
    scale: u8,
) -> std::result::Result<Option<Profile>, KernelError> {
    let bin = if row.price_scale <= scale {
        let factor = 10i64
            .checked_pow(u32::from(scale - row.price_scale))
            .ok_or(KernelError::Overflow)?;
        row.bin_width
            .checked_mul(factor)
            .ok_or(KernelError::Overflow)?
    } else {
        let factor = 10i64
            .checked_pow(u32::from(row.price_scale - scale))
            .ok_or(KernelError::Overflow)?;
        if row.bin_width % factor != 0 {
            return Ok(None);
        }
        row.bin_width / factor
    };
    let source = match row.bar_source {
        "M1" => VpSource::M1,
        "M5" => VpSource::M5,
        other => {
            return Err(KernelError::InvalidParameter {
                name: "bar_source",
                reason: format!("not a session profile source: {other}"),
            });
        }
    };
    let grid = ProfileGrid::new(Fixed::new(bin, scale)?)?;
    let profile = Profile::from_stored(
        grid,
        source,
        row.first_bin,
        row.volumes.to_vec(),
        u64::from(row.session_bars),
        row.first_bar_ns,
        row.last_bar_ns,
    )?;
    let Some(lowest) = profile.first_bin() else {
        return Ok(Some(profile));
    };
    let highest = lowest + profile.volumes().len() as i64 - 1;
    let floor = grid.bin_low(lowest)?.raw();
    let ceiling = grid.bin_high(highest)?.raw();
    if floor < bar.low().raw() - bin || ceiling > bar.high().raw() + bin {
        return Ok(None);
    }
    Ok(Some(profile))
}

/// The `STRUCTURE.CONFLUENCE` datum of `set`, folded from `evidence`, with
/// what the stored session profiles gave and what presses on the bands (the hold score;
/// module doc, "Confluence").
fn confluence_datum(
    set: &BandSet,
    evidence: &[Evidence],
    vp: &VpStatus,
    hold: &HoldInputs,
) -> Result<Datum> {
    let mut datum = Datum::default()
        .value(CONF_ANCHOR, set.price)
        .code(CONF_WIDTH, set.width.code())
        .code(CONF_RULE, set.rule)
        .code(CONF_SOURCES, &conf_sources(evidence))
        .code(HOLD_RULE_KEY, level_engine::HOLD_RULE);
    let count = |n: usize| {
        i64::try_from(n)
            .map_err(|_| contract("a session-profile count overflows"))
            .and_then(|n| fixed(n, 0))
    };
    datum = match (&vp.cause, vp.bar_source) {
        (None, Some(bar_source)) => {
            let ready = datum
                .code(VP_EVIDENCE, VP_READY)
                .code(VP_BAR_SOURCE, bar_source)
                .value(VP_SESSIONS, count(vp.sessions)?)
                .value(VP_WINDOW_SESSIONS_KEY, count(vp.window)?);
            if bar_source.contains("M5") {
                ready.code(VP_M5, VP_M5_LINE).code(
                    VP_BASIS,
                    &format!(
                        "CREON_OFFHOURS_FOLDED {} / KIS_REGULAR {}",
                        vp.folded_m5, vp.regular_m1
                    ),
                )
            } else {
                ready
            }
        }
        (cause, _) => datum.code(VP_EVIDENCE, VP_NOT_READY).note(
            VP_EVIDENCE_CAUSE,
            cause
                .as_deref()
                .unwrap_or("세션 매물대 상태 결함 — 준비됐다는데 원천이 없다(코드 결함)"),
        ),
    };
    if vp.off_basis > 0 {
        datum = datum.value(VP_OFF_BASIS, count(vp.off_basis)?);
    }
    // The hold score's shared terms (STR-32 §0-3 2): what presses on every
    // band below (down) and above (up); a term with no window is left out
    // and named, never read as neutral.
    let (down, up) = (
        level_engine::side_pressure(hold, BandSide::Below),
        level_engine::side_pressure(hold, BandSide::Above),
    );
    for (key, stat) in [
        (HOLD_APPROACH_RVOL, hold.approach_rvol),
        (HOLD_MOMENTUM_ATR, hold.momentum_atr),
        (HOLD_PRESSURE_DOWN, down),
        (HOLD_PRESSURE_UP, up),
    ] {
        if let Some(stat) = stat {
            datum = datum.value(key, scaled(stat, CONF_STRENGTH_SCALE)?);
        }
    }
    let mut excluded = vec![HOLD_MARKET_EXCLUDED.to_string()];
    if hold.trend_quality.is_none() {
        excluded.push("추세: 추세 품질 없음(trend_quality)".to_string());
    }
    if hold.approach_rvol.is_none() {
        excluded.push(format!(
            "접근 거래량: 일봉 {}봉 미만",
            level_engine::HOLD_APPROACH_BARS + level_engine::HOLD_BASELINE_BARS
        ));
    }
    if hold.momentum_atr.is_none() {
        excluded.push(format!(
            "모멘텀: 일봉 {}봉 미만",
            level_engine::HOLD_APPROACH_BARS + 1
        ));
    }
    datum = datum.note(HOLD_EXCLUDED, &excluded.join(" · "));
    for (k, band) in set
        .supports_nearest()
        .into_iter()
        .take(CONF_BANDS_PER_SIDE)
        .enumerate()
    {
        let hold = level_engine::hold_score(band.strength, down);
        datum = band_keys(datum, &format!("sup{}", k + 1), band, hold)?;
    }
    for (k, band) in set
        .resistances_nearest()
        .into_iter()
        .take(CONF_BANDS_PER_SIDE)
        .enumerate()
    {
        let hold = level_engine::hold_score(band.strength, up);
        datum = band_keys(datum, &format!("res{}", k + 1), band, hold)?;
    }
    // `inside` is strongest first; a band holding the price has no side, so no hold.
    if let Some(band) = set.inside.first() {
        datum = band_keys(datum, CONF_INSIDE, band, None)?;
    }
    Ok(datum)
}

/// `stat` at `scale`, half to even; a non-finite statistic is refused.
fn scaled(stat: f64, scale: u8) -> Result<Fixed> {
    let raw = (stat * 10f64.powi(i32::from(scale))).round_ties_even();
    if !raw.is_finite() || raw.abs() >= i64::MAX as f64 {
        return Err(contract(format!("a statistic {stat} is not a number")));
    }
    fixed(raw as i64, scale)
}

/// Whether `evidence` is intraday (`structure::intraday_bands`): the
/// intraday kinds, the developing profile (`dev@`) and the premarket levels.
fn intraday_member(evidence: &Evidence) -> bool {
    matches!(
        evidence.kind,
        EvidenceKind::SessionVwap
            | EvidenceKind::VwapBand
            | EvidenceKind::OpeningRange
            | EvidenceKind::StructureBreak
    ) || evidence.label.contains("dev@")
        || evidence.label == "pm_high"
        || evidence.label == "pm_low"
}

/// A band's stable id ([`CONF_BAND_ID`]) and whether every member is intraday:
/// the highest-timeframe zone member, else the highest-timeframe
/// non-intraday member (ties: the heavier kind, then the smaller label), as
/// `tf:kind:label`; a band of intraday evidence only is `M15:intra:<label>` of
/// its first member.
pub fn band_id(band: &Band) -> (String, bool) {
    let rank = |e: &&Evidence| {
        (
            e.kind == EvidenceKind::Zone,
            (level_engine::tf_weight(e.tf) * 10.0) as i64,
            (level_engine::kind_weight(e.kind) * 10.0) as i64,
            std::cmp::Reverse(e.label.clone()),
        )
    };
    match band
        .evidence
        .iter()
        .filter(|e| !intraday_member(e))
        .max_by_key(rank)
    {
        Some(e) => (
            format!("{}:{}:{}", e.tf.code(), e.kind.code(), e.label),
            false,
        ),
        None => (
            format!(
                "M15:intra:{}",
                band.evidence.first().map_or("", |e| e.label.as_str())
            ),
            true,
        ),
    }
}

/// One band's keys under `prefix`, its hold score when it has a side.
fn band_keys(datum: Datum, prefix: &str, band: &Band, hold: Option<f64>) -> Result<Datum> {
    let datum = match hold {
        Some(hold) => datum.value(
            &conf_key(prefix, "hold"),
            scaled(hold, CONF_STRENGTH_SCALE)?,
        ),
        None => datum,
    };
    let unit = 10f64.powi(i32::from(CONF_STRENGTH_SCALE));
    let strength = (band.strength * unit).round_ties_even();
    if !strength.is_finite() || strength.abs() >= i64::MAX as f64 {
        return Err(contract(format!(
            "a confluence band's strength {} is not a number",
            band.strength
        )));
    }
    let tfs: Vec<&str> = band.tfs.iter().map(|tf| tf.code()).collect();
    let kinds: BTreeSet<EvidenceKind> = band.evidence.iter().map(|e| e.kind).collect();
    let kinds: Vec<&str> = kinds.into_iter().map(EvidenceKind::code).collect();
    let count = i64::try_from(band.evidence.len())
        .map_err(|_| contract("a confluence band's evidence count overflows"))?;
    let (id, intraday_only) = band_id(band);
    let datum = if intraday_only {
        datum.value(&conf_key(prefix, CONF_BAND_INTRADAY_ONLY), fixed(1, 0)?)
    } else {
        datum
    };
    Ok(datum
        .code(&conf_key(prefix, CONF_BAND_ID), &id)
        .value(&conf_key(prefix, "lo"), band.lo)
        .value(&conf_key(prefix, "hi"), band.hi)
        .value(
            &conf_key(prefix, "strength"),
            fixed(strength as i64, CONF_STRENGTH_SCALE)?,
        )
        .value(&conf_key(prefix, "evidence_n"), fixed(count, 0)?)
        .code(&conf_key(prefix, "state"), band.state.code())
        .code(&conf_key(prefix, "tfs"), &tfs.join("+"))
        .code(&conf_key(prefix, "kinds"), &kinds.join("+")))
}

/// When and on what a `STRUCTURE.TIERS` fact is read ([`Derivation::tiers_fact`]).
struct TiersAt {
    /// The lower lanes' bars that ended by this instant are read.
    through_ns: i64,
    /// The fact's clocks before the lower lanes' availability joins them.
    clocks: (i64, i64, i64),
    /// Its quality before the lower lanes' joins it.
    quality: Quality,
    /// Its lineage before the lower lanes' windows join it.
    lineage: Vec<[u8; 32]>,
    /// The lineage frame.
    label: &'static str,
}

/// A [`lower_tier`] read: the tier, and the window's inputs and identity
/// (digest) when it had bars.
type LowerTierRead = (Lower, Option<(BarInputWindow, [u8; 32])>);

/// The lower tier `pivot` of `instrument` from the store's `timeframe` lane:
/// its bars that ended by `through_ns`, from `from_ns` on (the daily lane's
/// first bar), with the window's inputs and identity; [`Lower::NoLane`]
/// without such bars.
fn lower_tier(
    bars: &BarStore,
    instrument: &str,
    (timeframe, pivot): (Timeframe, PivotTimeframe),
    through_ns: i64,
    from_ns: i64,
) -> Result<LowerTierRead> {
    let lane = held_bars(bars, instrument, timeframe)?;
    let end = bars
        .completed(instrument, timeframe)
        .take_while(|done| done.provenance.occurred_at_ns <= through_ns)
        .count();
    let from = lane[..end].partition_point(|kept| kept.ts_ns() < from_ns);
    if from >= end {
        return Ok((Lower::NoLane, None));
    }
    let (Some(inputs), Some(digest)) = (
        bars.input_window(instrument, timeframe, from..end),
        bars.input_digest(instrument, timeframe, from..end),
    ) else {
        return Ok((Lower::NoLane, None));
    };
    Ok((
        Lower::Read(tiers::tier(pivot, &lane[from..end])?),
        Some((inputs, digest)),
    ))
}

/// The bars of `range` on `timeframe` that are not `HEALTHY` and the holes
/// inside it, as one `conf_degraded` cause — the timeframe, the worst
/// quality, how many and the latest one's end (market-local); the holes, how
/// many and the latest with why — or `None` when the window is whole.
fn quality_cause(
    bars: &BarStore,
    instrument: &str,
    market: MarketId,
    timeframe: Timeframe,
    range: std::ops::Range<usize>,
) -> Option<String> {
    let mut count = 0_usize;
    let mut worst = Quality::Healthy;
    let mut latest = None;
    for done in bars
        .completed(instrument, timeframe)
        .skip(range.start)
        .take(range.len())
    {
        if done.provenance.quality != Quality::Healthy {
            count += 1;
            worst = worse_of(worst, done.provenance.quality);
            latest = Some(done.provenance.occurred_at_ns);
        }
    }
    let mut parts = Vec::new();
    if let Some(latest) = latest {
        let at = local_datetime(latest, market_tz(market));
        let when = match timeframe {
            Timeframe::D1 | Timeframe::W1 => at.format("%Y-%m-%d").to_string(),
            _ => at.format("%Y-%m-%d %H:%M").to_string(),
        };
        parts.push(format!(
            "{} {} ×{count} (최근 {when})",
            timeframe.code(),
            worst.code()
        ));
    }
    // The sessions the source did not deliver inside the window (`bars.rs`,
    // "Holes"): no bar, so no quality above names them.
    let holes = bars.holes_in(instrument, timeframe, range);
    if let Some((session, why)) = holes.last() {
        parts.push(format!(
            "{} 결손 세션 ×{} (최근 {session}: {why})",
            timeframe.code(),
            holes.len()
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The evidence families folded, in a fixed order (`NONE` for none).
/// The `conf_sources` code of `evidence`: the families present, in the
/// order `ZONE`, `PERIOD`, `MA`, `VP`, `AVWAP`, `INTRADAY` (`NONE` without any).
pub fn conf_sources(evidence: &[Evidence]) -> String {
    let family = |kind: EvidenceKind| match kind {
        EvidenceKind::Zone => "ZONE",
        EvidenceKind::PriorHigh
        | EvidenceKind::PriorLow
        | EvidenceKind::PriorClose
        | EvidenceKind::GapEdge
        | EvidenceKind::High52w
        | EvidenceKind::HighAllTime => "PERIOD",
        EvidenceKind::MovingAverage => "MA",
        EvidenceKind::Poc
        | EvidenceKind::Vah
        | EvidenceKind::Val
        | EvidenceKind::Hvn
        | EvidenceKind::Lvn => "VP",
        EvidenceKind::AnchoredVwap => "AVWAP",
        EvidenceKind::SessionVwap
        | EvidenceKind::VwapBand
        | EvidenceKind::OpeningRange
        | EvidenceKind::StructureBreak => "INTRADAY",
    };
    let present: BTreeSet<&str> = evidence.iter().map(|e| family(e.kind)).collect();
    let sources: Vec<&str> = ["ZONE", "PERIOD", "MA", "VP", "AVWAP", "INTRADAY"]
        .into_iter()
        .filter(|name| present.contains(name))
        .collect();
    if sources.is_empty() {
        "NONE".to_owned()
    } else {
        sources.join(",")
    }
}

/// `evidence` on `scale`: a finer box is widened outward to the coarser grid
/// (`lo` down, `hi` up — less than one unit of `scale`), a coarser one is
/// re-expressed exactly.
fn on_scale_outward(mut evidence: Evidence, scale: u8) -> Result<Evidence> {
    let from = evidence.lo.scale();
    if from == scale && evidence.hi.scale() == scale {
        return Ok(evidence);
    }
    let rescale = |price: Price, up: bool| -> Result<Price> {
        if price.scale() <= scale {
            return price
                .normalize_to(scale)
                .map_err(|error| contract(format!("an H1 zone edge: {error}")));
        }
        let factor = 10i64
            .checked_pow(u32::from(price.scale() - scale))
            .ok_or_else(|| contract("an H1 zone edge's scale overflows"))?;
        let raw = if up {
            price.raw().div_euclid(factor) + i64::from(price.raw().rem_euclid(factor) != 0)
        } else {
            price.raw().div_euclid(factor)
        };
        fixed(raw, scale)
    };
    evidence.lo = rescale(evidence.lo, false)?;
    evidence.hi = rescale(evidence.hi, true)?;
    Ok(evidence)
}

/// Stamps and records `fact`, and hands it out when it is news.
fn publish(
    state: &mut Instrument,
    capability: &'static str,
    fact: NormalizedFact,
    out: &mut Vec<NormalizedFact>,
) -> Result<()> {
    if let Some(fact) = stamp(&state.published, capability, fact)? {
        out.push(fact.clone());
        state.published.insert(capability, fact);
    }
    Ok(())
}

/// `bar` × `multiplier` at its own price scale, volume ÷ `multiplier`, the turnover
/// (money) as it is — the view's own arithmetic (`stock_data::adjust::view`).
fn forward_bar(bar: &Bar, multiplier: Ratio) -> Result<Bar> {
    let scale = bar.price_scale();
    let price = |p: Price| -> Result<Price> {
        let raw = multiplier
            .apply(p.raw(), scale, scale)
            .map_err(|error| contract(format!("carrying a bar forward: {error}")))?;
        Price::new(raw, scale).map_err(|error| contract(format!("carrying a bar forward: {error}")))
    };
    let volume = multiplier
        .recip()
        .apply(bar.volume(), 0, 0)
        .map_err(|error| contract(format!("carrying a bar forward: {error}")))?;
    Bar::with_turnover(
        bar.ts_ns(),
        price(bar.open())?,
        price(bar.high())?,
        price(bar.low())?,
        price(bar.close())?,
        volume,
        bar.turnover(),
    )
    .map_err(|error| contract(format!("carrying a bar forward: {error}")))
}

/// A daily key's part for a forward factor (LIVE-12 4/4): never 0.
fn forward_key(multiplier: Ratio) -> u64 {
    let mixed = (multiplier.num() as u128)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(multiplier.den() as u128);
    (mixed as u64) | 1
}

/// Every completed bar the store holds on `timeframe` for `instrument`,
/// oldest first; empty when it holds none.
pub(crate) fn held_bars<'s>(
    bars: &'s BarStore,
    instrument: &str,
    timeframe: Timeframe,
) -> Result<&'s [Bar]> {
    match bars.completed_len(instrument, timeframe) {
        0 => Ok(&[]),
        held => bars
            .bars(instrument, timeframe, held)
            .map_err(|refused| contract(format!("{instrument} {timeframe}: {refused}"))),
    }
}

/// One instrument's completed daily bars as the daily facts read them (module
/// doc, "The price basis"): the stored lane, or its view from the first bar
/// after the view's last cut.
#[derive(Clone, Debug)]
pub(crate) struct DailyLane<'s> {
    /// The bars read, oldest first; they end on the stored lane's last bar.
    pub(crate) bars: Cow<'s, [Bar]>,
    /// Index of `bars[0]` in the stored lane.
    pub(crate) from: usize,
    /// The view's factor revision and the latest receipt of a factor it
    /// applied, when `bars` are not the stored bars; `None` = they are.
    pub(crate) basis: Option<(String, Option<i64>)>,
    /// The first ex-date after the lane's last bar of an action that
    /// re-bases it, as knowable at the instant (`BasisSeries::next_rebase`).
    pub(crate) next_rebase: Option<chrono::NaiveDate>,
}

impl<'s> DailyLane<'s> {
    /// `stored` read as stored — a lane no ledger row reaches.
    pub(crate) fn stored(stored: &'s [Bar]) -> DailyLane<'s> {
        DailyLane {
            bars: Cow::Borrowed(stored),
            from: 0,
            basis: None,
            next_rebase: None,
        }
    }

    /// `stored` on its price basis `series` (`PriceBasisBook::series` of the
    /// same bars; `None` = no row reaches it): the bars after the view's last
    /// cut. A view that moved no bar and cut nowhere is the stored lane, read
    /// as it always was.
    pub(crate) fn of(stored: &'s [Bar], series: Option<BasisSeries>) -> DailyLane<'s> {
        let Some(series) = series else {
            return DailyLane::stored(stored);
        };
        let next_rebase = series.next_rebase;
        // The kernel gives one bar per stored bar; a view that does not is
        // read as cut before the last bar, never as continuous.
        let from = if series.bars.len() == stored.len() {
            series.after_last_cut.min(stored.len().saturating_sub(1))
        } else {
            stored.len().saturating_sub(1)
        };
        if from == 0 && series.bars == stored {
            return DailyLane {
                next_rebase,
                ..DailyLane::stored(stored)
            };
        }
        let mut bars = series.bars;
        if bars.len() != stored.len() {
            bars = stored.to_vec();
        }
        bars.drain(..from);
        DailyLane {
            bars: Cow::Owned(bars),
            from,
            basis: Some((series.factor_revision, series.factors_known_at)),
            next_rebase,
        }
    }

    /// Carries every bar onto the basis of the session `today` by `multiplier`
    /// (LIVE-12 4/4, module doc "The ex session"): prices × it, volume ÷ it, the
    /// factor named in the basis revision; the session's hours are on these bars'
    /// basis, so only a later session's are cut.
    fn carry_forward(&mut self, multiplier: Ratio, today: chrono::NaiveDate) -> Result<()> {
        let carried = self
            .bars
            .iter()
            .map(|bar| forward_bar(bar, multiplier))
            .collect::<Result<Vec<Bar>>>()?;
        self.bars = Cow::Owned(carried);
        let (revision, known_at) = self.basis.take().unwrap_or_default();
        let named = format!("FORWARD {}/{}", multiplier.num(), multiplier.den());
        self.basis = Some((
            if revision.is_empty() {
                named
            } else {
                format!("{revision} {named}")
            },
            known_at,
        ));
        self.next_rebase = today.succ_opt();
        Ok(())
    }

    /// Whether the view moved a bar of the stored lane from `start` on.
    fn moved(&self, stored: &[Bar], start: usize) -> bool {
        self.basis.is_some()
            && start >= self.from
            && self.bars[start - self.from..] != stored[start..]
    }

    /// The availability of the window from `start` (the stored bars' is
    /// `bars_available`): also the receipt of the factors when the view moved
    /// one of its bars.
    fn available(&self, stored: &[Bar], start: usize, bars_available: i64) -> i64 {
        match &self.basis {
            Some((_, Some(known))) if self.moved(stored, start) => bars_available.max(*known),
            _ => bars_available,
        }
    }

    /// The input identity of the window from `start` (the stored bars' is
    /// `stored_digest`): with the view's factor revision when the view moved
    /// one of its bars — new factor knowledge is new input even when a
    /// statistic does not move.
    fn digest(&self, stored: &[Bar], start: usize, stored_digest: [u8; 32]) -> [u8; 32] {
        match &self.basis {
            Some((revision, _)) if self.moved(stored, start) => super::identity::input_digest(
                "D1.PRICE_BASIS",
                [stored_digest, super::identity::text_digest(revision)],
            ),
            _ => stored_digest,
        }
    }

    /// The completed weeks the zones read beside these bars, those that began
    /// before `week` (the latest bar's): the store's weekly lane `held` for
    /// the stored lane, else the view's own weeks ([`weeks_of_view`]).
    pub(crate) fn weeks_before(
        &self,
        held: &'s [Bar],
        week: &SessionInterval,
        calendar: &dyn MarketCalendar,
    ) -> Result<Cow<'s, [Bar]>> {
        match self.basis {
            None => Ok(Cow::Borrowed(
                &held[..held.partition_point(|bar| bar.ts_ns() < week.start_ns)],
            )),
            Some(_) => weeks_of_view(&self.bars, week, calendar).map(Cow::Owned),
        }
    }
}

/// `lane`'s instrument's completed daily bars on its price basis as of
/// `now_ns` ([`DailyLane`]) — what the daily facts read, for a reader that
/// holds no derivation (`discovery.rs`). `None` without a completed bar.
pub(crate) fn daily_lane<'s>(
    bars: &'s BarStore,
    basis: &PriceBasisBook,
    instrument: &str,
    market: MarketId,
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Result<Option<DailyLane<'s>>> {
    let stored = held_bars(bars, instrument, Timeframe::D1)?;
    let Some(last) = stored.last() else {
        return Ok(None);
    };
    let series = basis
        .reaches(market, instrument, last.ts_ns())
        .then(|| basis.series(market, instrument, stored, Some(calendar), now_ns));
    Ok(Some(DailyLane::of(stored, series)))
}

/// The completed weeks of a daily view `lane` that began before `week`,
/// rolled up as the bar store rolls its weekly lane (`D1 → W1` on the
/// calendar's weeks, regular session: `resample_sessions`) — without the
/// first one when `lane` begins after that week's first session (a cut inside
/// it, or a lane that starts mid-week): a part of a week is not a week. Bars
/// at the lane's start in weeks the calendar cannot place (its first days)
/// are left out, as the store's weekly lane refuses them; one later is a
/// refusal.
fn weeks_of_view(
    lane: &[Bar],
    week: &SessionInterval,
    calendar: &dyn MarketCalendar,
) -> Result<Vec<Bar>> {
    let market = calendar.market();
    let placed = |bar: &Bar| {
        matches!(
            session_interval(Timeframe::W1, calendar, local_date(market, bar.ts_ns())),
            Ok(Some(_))
        )
    };
    let end = lane.partition_point(|bar| bar.ts_ns() < week.start_ns);
    let start = lane[..end].iter().position(placed).unwrap_or(end);
    let before = &lane[start..end];
    let Some(first) = before.first() else {
        return Ok(Vec::new());
    };
    let spec = SessionResampleSpec {
        source_tf: Timeframe::D1,
        target_tf: Timeframe::W1,
        session_policy: SessionPolicy::RegularOnly,
    };
    let rolled = resample_sessions(before, &spec, calendar, week.start_ns)?;
    let first_day = local_date(market, first.ts_ns());
    let partial = session_interval(Timeframe::W1, calendar, first_day)?
        .filter(|held| held.first_day < first_day)
        .map(|held| held.start_ns);
    Ok(rolled
        .bars()
        .iter()
        .map(|week| week.bar())
        .filter(|week| Some(week.ts_ns()) != partial)
        .collect())
}

/// The breakout `STRUCTURE.BREAKOUT` publishes at a lane's latest completed
/// `D1` bar (module doc, "Breakout"): the latest bar's own detections (the
/// key levels' detector levels) and the live detection of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneBreakout {
    /// Both v1 detectors on the latest bar, in `Detector::ALL` order.
    pub today: Vec<Detection>,
    /// The live detection, `None` when no day of the window fired.
    pub live: Option<LiveBreakout>,
}

/// One live detection as `STRUCTURE.BREAKOUT` carries it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LiveBreakout {
    /// `breakout_level`.
    pub level: Price,
    /// `base_low` (none for the 52-week detector).
    pub base_low: Option<Price>,
    /// `breakout_detector`.
    pub detector: Detector,
    /// `detected_at_ns`: the detection day's session completion.
    pub detected_at_ns: i64,
}

/// What [`Derivation`] publishes as `STRUCTURE.BREAKOUT` for a lane — the same
/// functions, for a reader that holds a lane and no derivation (the surface's
/// read-only request-time scenario). The caller checks the warmup
/// ([`BREAKOUT_WARMUP`]): below it the derivation publishes nothing.
pub fn lane_breakout(lane: &[Bar], calendar: &dyn MarketCalendar) -> Result<LaneBreakout> {
    let today = detections(lane)?;
    let live = live_detection(lane, &today, calendar)?.map(|live| LiveBreakout {
        level: live.level,
        base_low: live.base_low,
        detector: live.detector,
        detected_at_ns: live.detected_at_ns,
    });
    Ok(LaneBreakout { today, live })
}

/// The money floor the setups judge C6's surge day under — the lake's
/// (`stock_analysis::scan_setups::setup_money_floor`): KR's stated floor, none
/// for US (no guessed conversion; scan rule `.4`, no C6 there).
fn setups_money_floor(market: MarketId) -> Option<f64> {
    matches!(market, MarketId::Kr).then_some(stock_data::screen::patterns::daily::KRW_MONEY_FLOOR)
}

/// The `STRUCTURE.SETUPS` datum of `window`'s last day (module doc, "Setups"):
/// `setups_judged`, `setups_as_of` and, for every candidate-shaped pair of
/// `setups::scan` over the window — the consumer boundary of the published
/// setup facts, `SetupFired::candidate_shaped` (`READY`, within the timing's
/// reach, not observe-only) — its lines, its detection instant and its flags. F4 reads the
/// instrument's `adverse` filings (FLOW-1018 §1-5, `stock_analysis::scan_setups::f4_context` —
/// the lake's one reading) and its `quality` gate (§1-5 ②, the runner's
/// `stock_analysis::scan_setups::f4_quality`; `None` = not stated).
fn setups_datum(
    window: &[Bar],
    calendar: &dyn MarketCalendar,
    adverse: Option<&AdverseDays>,
    quality: Option<bool>,
) -> Result<Datum> {
    let market = calendar.market();
    let judged = setups_day(window, market)?;
    let days: Vec<i32> = window
        .iter()
        .map(|bar| date32(local_date(market, bar.ts_ns())))
        .collect();
    let detected_at_ns = session_interval(Timeframe::D1, calendar, judged)?
        .ok_or_else(|| contract(format!("{judged} holds a daily bar and no session")))?
        .end_ns;
    let mut datum = Datum::default()
        .flag(SETUPS_JUDGED, true)
        .value(SETUPS_AS_OF, fixed(yyyymmdd(judged), 0)?);
    let context = stock_analysis::scan_setups::f4_context(
        adverse.map(|adverse| adverse.days.as_slice()),
        adverse.and_then(|adverse| adverse.since),
        quality,
        &days,
    );
    for hit in setups::scan_in(window, &days, setups_money_floor(market), &context) {
        let fired = SetupFired {
            setup: hit.setup,
            timing: hit.timing,
            ready: hit.bucket == Bucket::Ready,
            proximity_ok: hit.proximity_ok(),
            observe_only: hit.observe_only(),
        };
        let id = setups::fact_id(hit.setup, hit.timing);
        // The WATCH list, apart (module doc, "Setups").
        if let Some(d_atr) = setup_watch_d_atr(&hit) {
            let key = |field: &str| format!("{SETUP_WATCH_PREFIX}{}", setup_key(&id, field));
            datum = datum
                .value(&key(SETUP_ENTRY), fixed_from_stat(hit.entry)?)
                .value(&key(SETUP_WATCH_D_ATR), fixed_from_stat(d_atr)?);
            continue;
        }
        if !fired.candidate_shaped() {
            continue;
        }
        datum = datum
            .value(&setup_key(&id, SETUP_ENTRY), fixed_from_stat(hit.entry)?)
            .value(
                &setup_key(&id, SETUP_INVALIDATION),
                fixed_from_stat(hit.invalidation)?,
            )
            .value(
                &setup_key(&id, SETUP_DETECTED_AT_NS),
                fixed(detected_at_ns, 0)?,
            )
            .flag(&setup_key(&id, SETUP_FIRED), hit.fired)
            .flag(&setup_key(&id, SETUP_BUCKET_READY), fired.ready)
            .flag(&setup_key(&id, SETUP_PROXIMITY_OK), fired.proximity_ok);
    }
    Ok(datum)
}

/// The `STRUCTURE.SETUPS` datum of a window the lake does not judge (module
/// doc, "Setups"): `setups_judged` false, its day and `why`
/// ([`SETUPS_UNJUDGED`]) — no pair, which decides nothing about any.
fn setups_unjudged(window: &[Bar], market: MarketId, why: &str) -> Result<Datum> {
    let judged = setups_day(window, market)?;
    Ok(Datum::default()
        .flag(SETUPS_JUDGED, false)
        .value(SETUPS_AS_OF, fixed(yyyymmdd(judged), 0)?)
        .code(SETUPS_UNJUDGED, why))
}

/// One KR lane's stored bars on the kernels' daily volume (module doc, "Setups";
/// [`Derivation::kernel_volumes`]), aligned with the stored bars.
struct KernelVolumes {
    /// Each stored bar from the KRX after-market's first session on with its regular-session
    /// volume; one whose day is unknown keeps its own, which no judged window reads
    /// ([`KernelVolumes::unknown_from`]).
    bars: Vec<Bar>,
    /// The regular-session day each bar read; `None` before that session or for an unknown day.
    days: Vec<Option<RegularSessionDay>>,
    /// The bars whose regular-session day is unknown at the view.
    unknown: Vec<bool>,
}

impl KernelVolumes {
    /// Whether a bar from stored index `start` on has an unknown regular-session day.
    fn unknown_from(&self, start: usize) -> bool {
        self.unknown[start..].iter().any(|unknown| *unknown)
    }

    /// The availability of the window from `start` (`bars_available` the bars'): also the
    /// admission of every regular-session day it read.
    fn available(&self, start: usize, bars_available: i64) -> i64 {
        self.days[start..]
            .iter()
            .flatten()
            .map(|day| day.knowable_ns)
            .fold(bars_available, i64::max)
    }

    /// The input identity of the window from `start` (`read_set` the bars'): with the
    /// regular-session days it read — session, volume and derivation, not the row's revision, so
    /// a restatement of the same volume is no new input.
    fn digest(&self, start: usize, read_set: [u8; 32]) -> [u8; 32] {
        let mut read = String::new();
        for (bar, day) in self.bars[start..].iter().zip(&self.days[start..]) {
            if let Some(day) = day {
                read.push_str(&format!(
                    "{}:{}:{};",
                    bar.ts_ns(),
                    day.volume,
                    day.derivation
                ));
            }
        }
        if read.is_empty() {
            return read_set;
        }
        super::identity::input_digest(
            "D1.REGULAR_VOLUME",
            [read_set, super::identity::text_digest(&read)],
        )
    }
}

/// The local date of `window`'s last bar: the session a setups fact is of.
fn setups_day(window: &[Bar], market: MarketId) -> Result<chrono::NaiveDate> {
    let last = window
        .last()
        .ok_or_else(|| contract("a setups window without a bar"))?;
    Ok(local_date(market, last.ts_ns()))
}

/// The segments of `window` the lake's view would cut it into (STR-31 §1
/// v1.3.1; `AdjustedSeries::segments`), for `scan_setups::judge_window`: a
/// calendar gap over `DEFAULT_GAP_DAYS` between two bars, and the cuts of the
/// view the lake reads the lane on. On a lane a ledger row reaches
/// (`reached`) the caller has placed `window` after the view's last cut, so
/// only the gaps remain — the break test on adjusted bars would cut at their
/// ex-dates. A lane no row reaches is read as stored, where the lake's view of
/// it (no row, no bar basis) cuts every KR close outside the price limit in
/// force (`UnexplainedBreak`, the `series_segments` rule) and no US close: a
/// US ratio the ledger names nothing for is a flag, never a cut
/// (`adjust::view`, "Remaining breaks"). Never empty for a non-empty window.
fn setups_segments(window: &[Bar], market: MarketId, reached: bool) -> Vec<Segment> {
    stock_analysis::scan_setups::lane_segments(window, !reached && market == MarketId::Kr)
}

/// Days from 0001-01-01 (chrono's day 1) to 1970-01-01, Arrow `Date32`'s 0.
const UNIX_EPOCH_DAY_FROM_CE: i32 = 719_163;

/// `day` as Arrow `Date32` (days since 1970-01-01): the `days` the setups scan
/// takes per bar, as the lake's scan reads them (`stock_analysis::scan_setups`).
fn date32(day: chrono::NaiveDate) -> i32 {
    day.num_days_from_ce() - UNIX_EPOCH_DAY_FROM_CE
}

/// `day` as `YYYYMMDD` — `setups_as_of`, the lake's `scan_setup__as_of`.
fn yyyymmdd(day: chrono::NaiveDate) -> i64 {
    i64::from(day.year()) * 10_000 + i64::from(day.month()) * 100 + i64::from(day.day())
}

/// Both v1 detectors on the lane's latest bar, in `Detector::ALL` order.
fn detections(lane: &[Bar]) -> Result<Vec<Detection>> {
    Ok([momentum_52w(lane)?, rectangle(lane)?]
        .into_iter()
        .flatten()
        .collect())
}

/// A live detection (module doc, "Breakout").
#[derive(Clone, Copy, Debug)]
struct Live {
    level: Price,
    base_low: Option<Price>,
    detector: Detector,
    detected_at_ns: i64,
}

/// The live detection of the lane's latest day: the newest day within the
/// window whose detectors fire, `today` being the latest day's own.
fn live_detection(
    lane: &[Bar],
    today: &[Detection],
    calendar: &dyn MarketCalendar,
) -> Result<Option<Live>> {
    let Some(last) = lane.last() else {
        return Ok(None);
    };
    let market = calendar.market();
    let latest_day = local_date(market, last.ts_ns());
    for end in (1..=lane.len()).rev() {
        let day = local_date(market, lane[end - 1].ts_ns());
        let age = trading_days_between(calendar, day, latest_day)?.ok_or_else(|| {
            contract(format!(
                "the calendar cannot count the trading days from {day} to {latest_day}"
            ))
        })?;
        if age > QUEUE_TTL_TRADING_DAYS {
            return Ok(None);
        }
        let fired = if end == lane.len() {
            today.to_vec()
        } else {
            detections(&lane[..end])?
        };
        if let Some(merged) = merge(&fired) {
            let session = session_interval(Timeframe::D1, calendar, day)?
                .ok_or_else(|| contract(format!("{day} holds a daily bar and no session")))?;
            return Ok(Some(Live {
                detected_at_ns: session.end_ns,
                ..merged
            }));
        }
    }
    Ok(None)
}

/// Detections of one bar merged as the legacy ranker merges stamps: the
/// highest level (its detector named; a tie keeps the first), the lowest base.
fn merge(fired: &[Detection]) -> Option<Live> {
    let mut best: Option<&Detection> = None;
    for detection in fired {
        if best.is_none_or(|held| detection.breakout_level.raw() > held.breakout_level.raw()) {
            best = Some(detection);
        }
    }
    let best = best?;
    Some(Live {
        level: best.breakout_level,
        base_low: fired
            .iter()
            .filter_map(|detection| detection.base_low)
            .min_by_key(|low| low.raw()),
        detector: best.detector,
        detected_at_ns: 0,
    })
}

/// Regular open of the session the `S1` bar ending at `end_ns` would lie in,
/// or `None` when it lies in none (outside the regular interval, or on a
/// closed day).
fn session_holding(calendar: &dyn MarketCalendar, end_ns: i64) -> Result<Option<i64>> {
    let start_ns = end_ns
        .checked_sub(1_000_000_000)
        .ok_or_else(|| contract("an S1 bar end underflows"))?;
    let date = local_date(calendar.market(), start_ns);
    Ok(session_interval(Timeframe::D1, calendar, date)?
        .filter(|session| session.start_ns <= start_ns && start_ns < session.end_ns)
        .map(|session| session.start_ns))
}

/// The latest `M15` boundary of the regular session of `now`'s local date at
/// or before `now` — the session's completion from then on — or `None` before
/// its first boundary, on a closed day, or on a day the calendar does not know.
fn latest_boundary(calendar: &dyn MarketCalendar, market: MarketId, now: i64) -> Option<i64> {
    let session = session_interval(Timeframe::D1, calendar, local_date(market, now)).ok()??;
    if now >= session.end_ns {
        return Some(session.end_ns);
    }
    let elapsed = now.checked_sub(session.start_ns)?;
    if elapsed < M15_NS {
        return None;
    }
    session.start_ns.checked_add(elapsed / M15_NS * M15_NS)
}

fn local_date(market: MarketId, at_ns: i64) -> chrono::NaiveDate {
    local_datetime(at_ns, market_tz(market)).date_naive()
}

/// `turnover` at the market's money `scale`: exact when it is not finer,
/// floored onto it otherwise (module doc).
fn at_money_scale(turnover: Money, scale: u8) -> Result<Money> {
    let rescale = |error: stock_domain::error::DomainError| {
        contract(format!(
            "the session turnover leaves the money scale: {error}"
        ))
    };
    if turnover.scale() <= scale {
        return turnover.normalize_to(scale).map_err(rescale);
    }
    let factor = 10_i64
        .checked_pow(u32::from(turnover.scale() - scale))
        .ok_or_else(|| contract("the turnover scale leaves i64"))?;
    turnover
        .round_to_tick(factor, RoundMode::Down)
        .and_then(|floored| floored.normalize_to(scale))
        .map_err(rescale)
}

/// A statistic as a `Fixed`: the shortest decimal that reads back as the same
/// `f64` (Rust's `Display`), with at most [`STAT_SCALE_CAP`] decimals —
/// rounded half to even there when it has more — and no trailing zero.
/// NaN and ±Inf are refused (`WAVE4_CONTRACT` C19, the one `f64 → Fixed` rule
/// of this host).
pub fn fixed_from_stat(value: f64) -> Result<Fixed> {
    if !value.is_finite() {
        return Err(contract(format!("{value} is not a finite statistic")));
    }
    let text = format!("{value}");
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.as_str()),
    };
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let overflow = || contract(format!("{value} leaves the fixed-point range"));
    let cap = usize::from(STAT_SCALE_CAP);
    let (kept, dropped) = fraction.split_at(fraction.len().min(cap));
    let mut raw: i128 = 0;
    for digit in whole.bytes().chain(kept.bytes()) {
        raw = raw
            .checked_mul(10)
            .and_then(|shifted| shifted.checked_add(i128::from(digit - b'0')))
            .ok_or_else(overflow)?;
    }
    // Half to even on the dropped digits: above one half rounds up, exactly
    // one half rounds to the even neighbour.
    if let Some(first) = dropped.bytes().next() {
        let rest_zero = dropped.bytes().skip(1).all(|digit| digit == b'0');
        let up = first > b'5' || (first == b'5' && (!rest_zero || raw % 2 == 1));
        if up {
            raw = raw.checked_add(1).ok_or_else(overflow)?;
        }
    }
    let mut scale = u8::try_from(kept.len()).map_err(|_| overflow())?;
    while scale > 0 && raw % 10 == 0 {
        raw /= 10;
        scale -= 1;
    }
    if negative {
        raw = -raw;
    }
    let raw = i64::try_from(raw).map_err(|_| overflow())?;
    Fixed::new(raw, scale).map_err(|error| contract(error.to_string()))
}

fn fixed(raw: i64, scale: u8) -> Result<Fixed> {
    Fixed::new(raw, scale).map_err(|error| contract(error.to_string()))
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}

#[cfg(test)]
mod confluence_gate_tests {
    use super::*;

    /// The 10-20 boot cascade: two listed bands sharing an id are not a move of one onto the
    /// other — the same list again keeps the generation, and a real move of either still bumps.
    #[test]
    fn bands_sharing_an_id_keep_their_generation() {
        let band = |id: &str, lo: i64, hi: i64| (id.to_owned(), lo, hi, "INTACT");
        let listed = vec![
            band("D1:pivot:swing_high", 100, 110),
            band("D1:pivot:swing_high", 200, 210),
            band("W1:zone:z0", 300, 320),
        ];
        let first = ConfGen::next(None, listed.clone(), 5);
        assert_eq!(first.generation, 1);
        let again = ConfGen::next(Some(&first), listed.clone(), 5);
        assert_eq!(again.generation, 1, "the same bands again are not news");
        let mut moved = listed.clone();
        moved[1].1 += 5;
        assert_eq!(ConfGen::next(Some(&again), moved, 5).generation, 2);
        let mut fewer = listed;
        fewer.remove(1);
        assert_eq!(
            ConfGen::next(Some(&again), fewer, 5).generation,
            2,
            "a band gone bumps"
        );
    }

    /// A zone point at `raw` (scale 0) on D1, touched four times.
    fn zone(raw: i64, atr: AtrValue, n: i64) -> Evidence {
        let mut e = Evidence::point(
            PivotTimeframe::D1,
            EvidenceKind::Zone,
            Price::new(raw, 0).expect("price"),
            Some(atr),
            Some(30),
            format!("zone#{n}"),
        );
        e.touches = 4;
        e.reaction_atr = Some(2.0);
        e
    }

    /// The `STRUCTURE.CONFLUENCE` datum at its largest shape — five bands a side, one holding the
    /// price, every hold term, a ready M5 profile, long diagnostics and the context `confluence`
    /// adds (anchors, trend, slopes) — passes the fact gate. On 10-19 it did not (over 128 fields,
    /// `avwap_anchors` over 256 bytes) and every derived batch holding one was refused: 349 ticks,
    /// no setups facts, no candidates (lead a2 2026-10-20).
    #[test]
    fn the_largest_confluence_fact_passes_the_fact_gate() {
        let atr = AtrValue::new(1_000.0, 0).expect("atr");
        let price = Price::new(100_000, 0).expect("price");
        let tick = tick_size(MarketId::Kr, price).expect("tick");
        let evidence: Vec<Evidence> = (-6..=6)
            .map(|k| zone(100_000 + k * 6_000, atr, k))
            .collect();
        let set = level_engine::build_bands(price, atr, tick, &evidence, BandWidth::PER_TF)
            .expect("bands");
        assert_eq!(
            set.supports_nearest().len().min(CONF_BANDS_PER_SIDE),
            CONF_BANDS_PER_SIDE
        );
        assert_eq!(
            set.resistances_nearest().len().min(CONF_BANDS_PER_SIDE),
            CONF_BANDS_PER_SIDE
        );
        assert!(!set.inside.is_empty(), "a band holds the price");
        let vp = VpStatus {
            bar_source: Some("M1+M5"),
            sessions: 60,
            window: 60,
            off_basis: 3,
            folded_m5: 40,
            regular_m1: 20,
            ..VpStatus::default()
        };
        let hold = level_engine::HoldInputs {
            trend_quality: Some(0.6),
            approach_rvol: Some(1.4),
            momentum_atr: Some(0.8),
        };
        let long = "가".repeat(200);
        let mut datum = confluence_datum(&set, &evidence, &vp, &hold)
            .expect("datum")
            .value(CONF_AS_OF_NS, fixed(1, 0).expect("fixed"))
            .value(CONF_GENERATION, fixed(1, 0).expect("fixed"))
            .note(CONF_HISTORY, &long)
            .note(CONF_DEGRADED, &long)
            .note(
                AVWAP_ANCHORS,
                &(0..8)
                    .map(|i| {
                        format!("swing_low_{i}:2026-09-0{i} avwap_src=MIXED sums=12/20 proxy=8/20")
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            )
            .note(AVWAP_MISSING, &long)
            .code(INTRA_MISSING, &bounded_note(&long))
            .code(TREND_D1, "HH_HL")
            .code(TREND_W1, "HH_HL")
            .value(
                TREND_QUALITY,
                fixed(500, CONF_STRENGTH_SCALE).expect("fixed"),
            );
        for label in [
            "SMA5", "SMA20", "SMA60", "SMA120", "SMA200", "EMA20", "W1_SMA10", "W1_SMA30",
        ] {
            datum = datum.value(&trend_slope_key(label), fixed(1_000, 0).expect("fixed"));
        }
        let fields = datum.values.len() + datum.codes.len() + datum.flags.len();
        assert!(
            fields > 128,
            "the largest shape is past the old bound ({fields})"
        );
        let fact = NormalizedFact {
            provider: ProviderId::new("LAKE_D1").expect("provider"),
            route: "kr-structure-confluence".into(),
            instrument: "005930".into(),
            market: MarketId::Kr,
            occurred_at_ns: 1,
            available_at_ns: 2,
            ingested_at_ns: 3,
            revision: 0,
            quality: Quality::Healthy,
            values: datum.values,
            codes: datum.codes,
            flags: datum.flags,
        };
        fact.validate(4)
            .expect("the largest confluence fact passes the gate");
        let anchors = &fact.codes[AVWAP_ANCHORS];
        assert!(
            anchors.len() <= stock_stream::facts::MAX_TEXT_BYTES,
            "{}",
            anchors.len()
        );
        assert!(
            anchors.contains(" …(+"),
            "a cut note says it was cut: {anchors}"
        );
    }

    /// A note that fits is kept verbatim; one that does not is cut at a character boundary and
    /// names the bytes left out.
    #[test]
    fn a_note_is_kept_or_cut_with_what_was_left_out() {
        assert_eq!(bounded_note("짧은 문장"), "짧은 문장");
        let long = "가".repeat(100);
        let cut = bounded_note(&long);
        assert!(cut.len() <= stock_stream::facts::MAX_TEXT_BYTES);
        let left = long.len() - cut.split(" …(+").next().expect("head").len();
        assert!(cut.ends_with(&format!(" …(+{left}B)")), "{cut}");
        assert_eq!(bounded_note(r#"it's "x""#), r#"it’s "x""#);
    }
}
