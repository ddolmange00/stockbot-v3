# V2 → V3 Migration Gap Audit — Pipeline / Bot / Web / TradingView

> Scope: V2 `pipeline/` (scanners, modules, backtests, weekly_summaries, session_reports, blog, exporters, rounds, ideas, closed-loop modules), `bot/` (cogs, trade, ui), `scheduled_tasks/`, `web/`, `tradingview/`, root `main.py`.
> Method: read-only audit. Every "MISSING" claim was grep-verified against `v3_discord/`, `v3_trader/`, `common/`, `dashboard/`, `scripts/` (terms recorded per row). Cross-checked with Codex (gpt-5.5, read-only) — adopt/reject at bottom.
> Date: 2026-06-07. Author: migration-audit sub-agent.
> ⚠️ V2 alpha claims are V2's own assertions; not operational evidence (principle G). Priority = V3-fit, not V2's confidence.

---

## TL;DR — Top gaps ranked by priority

| # | Capability | Status | Priority | Why |
|---|---|---|---|---|
| 1 | **Backtest engine + statistical-rigor utils (DSR/PBO/CPCV/FDR, walk-forward, cost model, minute replay harness)** | MISSING | **HIGH** | V3 has ZERO backtest capability. Without this, "measure-then-weight" can never close — reject_tracker only measures over-filter, never validates a strategy/weight change with honest OOS stats. This is the load-bearing self-improvement gap. |
| 2 | **KR supply/microstructure scanners (program-trade net accel, 체결강도 surge, broker-foreign-top, bulk-trade surge)** | MISSING | **MED-HIGH** | KR-specific alpha axes orthogonal to charts. V3 has KRX investor-flow (daily T+1) + short interest, but no intraday strength / program-trade / orderbook-imbalance signals. Needs KIS TR probes. |
| 3 | **Closed-loop self-improvement chain (daily_retrospect → hypothesis_engine → backtest → trial_registry → paper_probation)** | MISSING | **MED-HIGH** (skeleton only) | The "trade → retrospect → hypothesize → validate → promote" loop. Port the *skeleton + load-bearing pieces*, drop the synthetic-fallback / proxy / round-coupling scaffolding. |
| 4 | **Discord command surface (perf, risk, pnl, chart, news, journal/watchlist, briefing schedule, dashboard cog)** | MISSING | **MED** | V3 exposes only read-only `/scan`. V2 has ~25 cogs (perf stats, PnL reports, charts, news, watchlist funnel, scheduled briefings). Operator visibility gap. |
| 5 | **Scheduled briefings (장전/장마감/PnL/retrospect digests to Discord)** | MISSING | **MED** | V2 `BRIEFING_SCHEDULE` = ~25 timed pushes. V3 has launchd *scan* jobs but no briefing/digest/PnL push. |
| 6 | **Daily-signal detectors: OBV breakout-divergence, NR7 compression, gap-UP continuation, earnings-beat/PEAD** | MISSING | **MED / LOW** | V3 daily-structure matrix is rich (VCP/oversold/gapdown/momentum/pocket-pivot/BB+TTM squeeze/52w-pullback/volume-surge/tail) but these 4 are absent. OBV+NR7 are cheap pure-daily adds; PEAD needs DART. |
| 7 | **Web dashboard richness (per-engine firing-rate + win-rate, minute-rebase analytics, PnL detail)** | PARTIAL | **LOW** | V3 dashboard = 7 read-only status routes. V2 `/api/stockbot/engines` (signal firing/win-rate) + minute-rebase heatmaps absent. Nice-to-have, not blocking. |
| — | TradingView pine/webhook | N/A (crypto-only) | **REJECT** | V2 `tradingview/` is the separate CRYPTO_PROJECT track (BTC/ETH). Not KR stock. Out of scope. |
| — | US scanners, 13F, SEC Form4, WSB/Reddit, leveraged-ETF, 100-pt QualityScore | N/A | **REJECT** | US-only data or V3 anti-pattern (single 100-pt score). Catalog already rejects these. |

---

## 1. `pipeline/scanners/` — 47-file port-matrix verification

V3's PHASES claims a "47-scanner port matrix". Verified: the **daily-structure chart signals are well covered**; the gaps are (a) KR supply/microstructure scanners needing KIS TRs, (b) a few cheap daily detectors, (c) fundamentals/PEAD.

### 1a. DONE in V3 (chart/daily signal exists as specialist or signal_enrichment)

| V2 scanner / function | V3 location | Notes |
|---|---|---|
| `microstructure.scan_volume_dryup_pivot`, VCP | `specialists/vcp.py` | ✅ |
| `mean_reversion.scan_oversold_bounce` (Connors RSI2) | `specialists/oversold.py` | ✅ (V2 naive version self-FAILed; V3 redesigned) |
| `mean_reversion.scan_gapdown_recovery` | `specialists/gapdown.py` | ✅ |
| `momentum.scan_52w_breakout_confirmed` (Minervini) | `specialists/momentum.py::detect_52w_breakout` | ✅ |
| `momentum.scan_pocket_pivot_v2` (O'Neil) | `specialists/momentum.py::detect_pocket_pivot` | ✅ |
| `volatility.scan_bollinger_squeeze_breakout` | `specialists/squeeze.py::detect_bb_squeeze` | ✅ |
| `volatility.scan_ttm_squeeze` (Carter) | `specialists/squeeze.py::detect_ttm_squeeze` | ✅ |
| `us_volume_money_surge` / `kr_volume_money_surge` (Llorente) | `specialists/volume_surge.py` | ✅ (KR-reimplemented) |
| `us_52w_high_pullback` (George-Hwang) | `specialists/pullback.py` | ✅ (KR-reimplemented) |
| `tail_risk_reversion` (De Bondt-Thaler) | `specialists/tail_reversion.py` | ✅ (tag-only) |
| `microstructure.scan_orb_breakout_v2` / `orb_breakout.py` | `intraday_signals.py::compute_orb` + `kis_intraday_provider` | ✅ (signal-level via enrichment, NOT a specialist engine) |
| `microstructure.scan_vwap_reclaim` / `vwap_reclaim_dip.py` | `intraday_signals.py::compute_vwap` | ✅ (signal-level) |
| `confluence.py` (multi-signal RR≥3) | `family_score_aggregator.py` philosophy | PARTIAL — V3's family aggregation is the conceptual replacement; no explicit "2+ category intersection + RR≥3 meta-signal". LOW. |
| `foreign_buying_streak` / `kr_foreign_inst_streak` (Kim-Park) | `supply_flow.py` + `krx_investor_flow.py` | ✅ (daily T+1, soft tag) |
| `kr_short_squeeze` / KRX short balance | `short_interest.py` + `krx_short_interest.py` | ✅ |
| `sector_macro` / `kr_sector_rotation` (sector RS) | `sector_rs.py` + `krx_sector.py` | ✅ (1-day RS v1) |
| `kr_strength_volume_divergence` | — | partly subsumed by close_strength + volume signals; LOW |

### 1b. MISSING — cheap daily detectors (pure OHLCV, no new data source)

| V2 file:func | Purpose | Core logic | V3-fit / anti-overfit | Priority |
|---|---|---|---|---|
| `momentum.py:833 scan_obv_breakout_divergence` | OBV (on-balance volume) breakout + price/volume divergence | Cumulative signed volume (OBV) making new high while price consolidates = accumulation; divergence = distribution warning | Pure daily, fits `specialists/` pattern. OBV is a single well-known indicator (low overfit risk). Add as soft-tag detector like volume_surge. | **MED** |
| `volatility.py:365 scan_nr7_compression` | NR7 (narrowest range in 7 days) volatility compression → breakout pre-signal | `today_range == min(range[-7:])` → coiled spring; pair with breakout direction next bar | Pure daily, 1 line of logic, classic. Cheap add; tag-only (measure-then-weight). Low overfit. | **MED** |
| `momentum.py:698 scan_gap_up_continuation` / `us_gap_up_continuation` | Gap-UP + first-30min trend persistence | gap ≥ +2% at open, holds above gap level, volume surge → continuation | V3 has gapDOWN-reclaim but NOT gap-UP-continuation. KR ±30% limit applies. Needs intraday confirm OR daily-gap proxy. `_TYPE_TO_ENGINES` already routes `GAP_FOLLOW`→`gap_engine` but `gap_engine` is **unregistered stub**. | **MED** |
| `momentum.py:288 scan_earnings_beat_surge` / `event_pead.py` / `kr_dart_pead.py` | PEAD — post-earnings-announcement drift / SUE | Earnings surprise (YoY EPS proxy, Bartov-Krinsky) → drift continuation 60d | Needs DART API (key inherited). High conceptual value (catalyst axis), but V2's `kr_dart_pead` was FAIL-redesign candidate. Separate DART workstream. | **LOW** (data-gated, own session) |

> ⚠️ **Routing-table stub finding**: `engine_router._TYPE_TO_ENGINES` references type-routed engines `momentum_engine`, `orb_engine`, `vwap_engine`, `gap_engine`, `swing_breakout_engine`, `swing_pullback_engine`, `swing_trend_engine`, `event_engine` — **none are registered in `specialist_runner._ENGINES`** (verified: only liquidity/regime/close_strength + 10 daily-structure detectors registered). They all resolve to `_not_implemented_engine`. The daily-structure detectors run *additively* regardless of type, so coverage is real, but the **type-routed specialist slots are dead routing entries** (candidate dead-code / Stage-2 placeholders). Grep terms: `_TYPE_TO_ENGINES`, `_ENGINES`, `_not_implemented_engine`.

### 1c. MISSING — KR supply / microstructure scanners (need KIS TR probes)

These are V3's biggest *signal-axis* gap: orthogonal KR-specific information not derivable from daily OHLCV.

| V2 file | Purpose | Data source (KIS TR) | V3-fit / anti-overfit | Priority |
|---|---|---|---|---|
| `kr_program_net_acceleration.py` | Program-trade net-buy **acceleration** (institutional herding) | KIS `FHPPG04650101` + `FHKST644400C0` | KR-specific, intraday supply. Live-only shadow in V2, no proof. Add as soft tag, measure via Track2 before weighting. | **MED-HIGH** |
| `kr_strength_surge.py` | 체결강도 (tick buy/sell imbalance, Lee-Ready) + orderbook imbalance surge | KIS `FHKST01010300` (체결) + `FHKST01010200` (호가) | KR 단타 microstructure. Real-time edge. Probe-gated. Soft tag. | **MED-HIGH** |
| `kr_broker_foreign_top.py` | Foreign-broker window net-buy ranking | Naver finance (20-min delay) | KR-specific but delayed + scrape-fragile. Swing soft tag only, not 단타 core. | **MED** |
| `kr_bulk_trade_surge.py` | Bulk-execution cluster + vrat surge (informed-trader entry) | KIS `FHPST190900C0` (estimated) | Credible concept; V2 R44 smoke flagged latency/volume-meaning issues. Shadow candidate. | **MED** |
| `kr_credit_balance_drop.py` | Credit (margin) balance drop = deleveraging/squeeze setup | KRX `MDCSTAT11801` (anti-scrape risk) | KR swing feature, but KRX fallback schema unverified. LOW-MED. | **LOW-MED** |
| `kr_vi_status_pre_surge.py` | VI (volatility interruption) release → restart surge | KIS 체결강도 + VI status | KR-specific alert value; scanner alpha uncertain. Code uses daily VWAP proxy (not true VWAP). | **LOW-MED** |
| `kr_afterhours_gap_up.py` | After-hours gap-up + volume spike → next-open alpha | KIS `fetch_afterhours_price_kr` (TR uncertain) | After-hours data; V3 NXT (NXT_AFTER) profile is scaffold-only — natural future home. Confirmatory not predictive in V2 code. | **LOW-MED** |
| `kr_institutional_absorption.py` | Multi-feature institutional absorption confluence | KIS supply + OHLCV | Over-engineered shadow, no validation evidence. | **LOW / defer** |
| `kr_hidden_multibagger.py` / `kr_long_accumulation_zone.py` | Long-horizon accumulation-zone screens | OHLCV + supply | Swing/long-term; V3 is 단타/swing focused. Defer. | **LOW** |

Grep terms (all MISSING in V3): `program`/`프로그램매매`, `체결강도`/`strength_surge`, `bulk_trade`/`대량체결`, `credit_balance`/`신용잔고`, `vi_status`/`변동성완화`, `afterhours`/`시간외`, `institutional_absorption`/`기관흡수`, `multibagger`, `accumulation_zone`, `broker_foreign`/`외국계브로커`.

### 1d. REJECT — US-only / anti-pattern (confirm, don't port)

| V2 file | Reason |
|---|---|
| `us_52w_high_pullback`, `us_gap_up_continuation`, `us_intraday_orb`, `us_volume_money_surge` | US logic already KR-reimplemented in V3 (1a). Drop US versions. |
| `us_insider_buy_acceleration`, `insider_buying_cluster` (SEC Form4) | US-only (SEC EDGAR). KR insider = DART elestock, separate. REJECT. |
| `famous_fund_13f_tracker` | US 13F (SEC). No KR equivalent. REJECT. |
| `us_reddit_wsb_buzz`, `wsb_velocity_spike` | US Reddit/WSB. REJECT. |
| `us_kr_sentiment_transfer` | US→KR overnight transfer; marginal, noisy. LOW/defer. |
| `leveraged_etf_rebalance`, `single_stock_leverage_pead` | US leveraged ETFs. REJECT. |
| `mean_reversion.scan_pullback_to_ma20` | **V2 self-deprecated (Sharpe negative)**. REJECT (catalog already flags). |
| `fundamentals.py`, `kr_piotroski_quality.py`, `kr_value_growth.py`, `_kr_fundamentals_lib.py` | Fundamental quality (Piotroski F-score, value/growth). DART-gated. Conceptual value MED but as **soft decile weight, not binary gate** (V2 anti-pattern). Separate DART session. |

---

## 2. Backtest / statistical-rigor infrastructure — **the #1 gap**

**V3 has NO backtest capability whatsoever.** Grep-verified MISSING: `walk.forward`/`walkforward`/`purged`/`embargo`, `deflated.sharpe`/`DSR`, `minute.*harness`/`체결시뮬`, `hypothesis`/`가설`, `trial_registry`/`PBO`. The only V3 "measurement" is `reject_tracker` forward-verdict, which measures scanner over-filter (did rejected names move?) — it does **not** validate strategy parameters, weights, or entry/exit logic with honest out-of-sample statistics.

This breaks the stated V3 goal: "measure-then-weight". You can *measure* per-tag forward hit-rate (tag_verdict), but you cannot *honestly validate a weighting/parameter change* without an OOS backtest + multiple-testing correction. Right now any future weight calibration would be eyeballed on a few days of live data (n极소, principle G).

### Load-bearing pieces worth porting (Codex-confirmed they are real implementations, file-verified to exist):

| V2 file | Purpose | Port priority |
|---|---|---|
| `utils/deflated_sharpe.py` | Deflated Sharpe Ratio (Bailey-LdP 2014) — corrects Sharpe for trial count/non-normality | **HIGH** |
| `utils/pbo.py` | Probability of Backtest Overfitting (CSCV) | **HIGH** |
| `utils/cpcv.py` | Combinatorial Purged Cross-Validation (LdP) | **HIGH** |
| `utils/multiple_testing.py` | BHY FDR / multiple-testing correction (Harvey-Liu) | **HIGH** |
| `pipeline/trial_registry.py` | **Family-wise** trial counter → feeds DSR's N (prevents fake DSR=1.0) | **HIGH** |
| `pipeline/backtests/lib/cost_model.py` | KR/US commission + slippage(ATR×0.05) + spread SSOT for backtest returns | **HIGH** |
| `pipeline/backtests/lib/minute_backtest_harness.py` | Daily signal → minute replay for realistic fill/SL/TP | **HIGH** (matches V3 KIS minute infra) |
| `pipeline/backtests/lib/walk_forward.py` / `walk_forward_auto.py` | Walk-forward train/test sweep | **MED-HIGH** (auto version lacks purge/embargo — fix on port) |
| `pipeline/backtests/lib/bulk_ohlcv_cache.py`, `minute_ohlcv_cache.py` | Caches for backtest data fetch (rate-limit) | **MED** (rebuild on V3 data layer) |
| `backtest_round39_scanner_alpha.py` (concept) | scanner-callable → trades → KPI → walk-forward harness | **MED-HIGH** (extract the *harness flow*, drop round/env coupling + dry-run default) |
| `backtest_round43_matrix_builder.py` (concept) | scanner × asset-profile × market-state alpha matrix | **MED** (useful design input; rewrite as engine) |

### DO NOT port verbatim (scaffolding / unsafe):

| V2 file | Reason |
|---|---|
| `pipeline/integrated_backtest.py` | Synthetic-fallback metric on failure (line ~160) — would fabricate results. Port the gate/orchestration *idea* only. |
| `pipeline/retrospective_backtest.py` | Self-documented proxy on 5/14-15 operating logs (n~30). NOT a general backtest. REJECT. |
| `pipeline/profit_optimizer.py` | Own DSR approximation + hardcoded grid. Use the real `utils/` instead. |
| `backtest_round2..38.py` (35 round scripts) | Throwaway experiment scripts. Re-implement only validated patterns, don't migrate scripts. |

---

## 3. Closed-loop self-improvement chain — port skeleton, drop fallbacks

V2's "trade → improve" loop (the explicit "그날 매매 결과 회고 → 부족점 → 발전 고안 → 백테스트" workflow). Coherent *idea*, incomplete *implementation* (Codex concurs: "아이디어는 coherent, 구현은 완성형 closed loop 아님").

| V2 file:line | Stage | Core logic | Port verdict |
|---|---|---|---|
| `pipeline/daily_retrospect.py:116` | 1. Retrospect | Reads trade_log + attribution_log + reactive_states → `_detect_defects` (8 patterns) → daily JSON | **MED-HIGH** — port the defect detection; harden the empty-fallback (don't silently return [] on error). |
| `pipeline/hypothesis_engine.py:69` | 2. Hypothesize | defect pattern → parameter-grid hypothesis + priority rank; DSR/PBO pre-screen rejects too-narrow grids | **MED** — port as a *rule registry*, not hardcoded templates. |
| `pipeline/integrated_backtest.py` | 3. Validate | hypothesis grid → random/full sweep → GREEN/RED | **MED** (idea only; kill synthetic fallback). |
| `pipeline/trial_registry.py` | (cross-cut) | family-wise trial count for DSR | **HIGH** (see §2). |
| `pipeline/paper_probation.py:117` | 4. Promote | Don't auto-apply a hypothesis until shadow/kis_mock SELL records after applied_at pass a probation gate | **MED-HIGH** — exactly V3's "measure-then-weight" discipline. Needs lineage attribution per scanner/weight. |
| `scheduled_tasks/nightly_backtest_task.py` | (driver) | Nightly: retrospect+hypothesis → DSR/PBO → Discord #briefing push | **MED** (the launchd driver once the chain exists). |
| `scheduled_tasks/walk_forward_audit.py` | (driver) | Monthly alpha-decay audit → alert if decay | **MED** — detects when a live weight stopped working. Good fit for V3's honesty discipline. |
| `pipeline/swing_diagnostics.py:219` | (analysis) | Tier/regime/exit-reason breakdown of backtest results, IS-vs-OOS overfit signal | **MED** (diagnostic, not engine — port after backtest engine). |

> V3-fit note: this chain only becomes real *after* §2 (a backtest engine exists). Sequencing: port stat-utils + cost model + minute harness FIRST, then the retrospect→hypothesize→probation loop on top.

---

## 4. Discord bot command surface — V3 has only read-only `/scan`

V2 exposes ~25 cogs. V3 process boundary (architecture.md): scanner+Discord = `v3_discord`, trading = `v3_trader`. Many V2 cogs are **trade-control** (buy/sell/autoexec) which belong in `v3_trader` and are deliberately gated — those are correctly absent for now. But **operator-visibility / analysis** commands are a real UX gap.

| V2 cog → commands | Purpose | V3 status | V3-fit | Priority |
|---|---|---|---|---|
| `admin_cog`: `!perf`, `!risk`, `!preflight`, `!health`, `!logs`, `!metrics`, `!kill`, `!emergency_stop` | Ops/risk visibility + kill switch | MISSING (kill switch exists as file in v3_trader, no Discord surface) | Read-only `!perf`/`!risk`/`!health` fit v3_discord; `!kill` writes → v3_trader concern | **MED** |
| `pnl_report_cog`: `!pnl daily/weekly/monthly` + auto-push | PnL reports | MISSING | Read-only from trade logs; fits dashboard/discord | **MED** |
| `chart_cog`: `!chart`, `!mtf`, `!compare` | Candle chart image + multi-timeframe + 2-stock compare | MISSING | Pure read-only viz (mplfinance). Nice operator tool. | **MED** |
| `news_cog`: `!news`, `!e`, `!er`, `!cal` | Stock news + econ-calendar + earnings | MISSING | V3 has naver_news provider (data) but no Discord command. Easy add. | **LOW-MED** |
| `journal_cog`: `!journal`, `!watch`, `!unwatch`, `!watchlist_pnl` | Watchlist + funnel stats (discover→entry→exit) | MISSING | The "candidate funnel" view — strong fit with V3's reject_tracker/candidate pipeline. | **MED** |
| `alert_cog`: `!kr_brief`, `!us_brief`, `!brief_now`, `!surge_status`, `!scan_status` | Manual briefing trigger + scan status | MISSING | Pairs with §5 briefings. | **MED** |
| `dashboard_cog` | Edit-only live status message (1/hour, market-hours) | MISSING (V3 has web dashboard, not Discord-embedded) | Optional; web dashboard partly covers. | **LOW** |
| `kr_scan_cog`/`scan_cog`/`us_scan_cog`: `!krs`, `!uss`, `!rs`, `!orb`, `!new_high`, `!hot`, `!squeeze` | Manual scan triggers + IBD RS rating | PARTIAL (`/scan refresh` covers re-scan; no `!rs` rating, no per-archetype subcommands) | `/scan` is the V3 replacement; archetype filters could be slash options | **LOW** |
| `trade_cog`/`trade_view_cog`/`autosell_cog`/`monitor_cog`/`lifecycle_cog`/`trade_executor_cog` | Buy/sell/autoexec/position-manage/style-lifecycle | MISSING (by design — trading lives in v3_trader, gated) | Trade-control → NOT v3_discord. v3_trader owns this; out of this audit's scope. | N/A (other audit) |
| `deep_cog` `!d`, `weekly_backtest_cog`, `heartbeat_watcher_cog`, `kis_audit_alert_cog`, `shadow_*_cog` | Deep analysis / weekly BT / heartbeat / KIS spec-drift alert / shadow | MISSING | Mostly V2-internal ops; low V3 value except heartbeat + weekly_backtest (→§2/§3). | **LOW** |

---

## 5. Scheduled jobs — V2 `BRIEFING_SCHEDULE` + `scheduled_tasks/`

V3 launchd (`scripts/launchd/`): `discord.bot`, `discord.scan` (premarket 08:30), `discord.scan.intraday` (4×/day), `discord.verdict` (EOD 16:00). **Scan + verdict covered. Briefings + ops tasks MISSING.**

| V2 schedule/task | Purpose | V3 status | Priority |
|---|---|---|---|
| `BRIEFING_SCHEDULE` (alert_manager.py:1459) — ~25 timed pushes: 08:00 kr_preopen, 15:30 kr_close, 16:00 daily_pnl, 16:30 retrospect, ORB/PDH/dryup dumps, US sessions | Timed Discord digests (장전/장마감/PnL/회고) | MISSING (no briefing/digest push in V3) | **MED** (kr_preopen + kr_close + daily_pnl are the high-value KR ones) |
| `scheduled_tasks/nightly_backtest_task.py` | Nightly closed-loop run → #briefing | MISSING | MED (after §2/§3) |
| `scheduled_tasks/walk_forward_audit.py` | Monthly alpha-decay audit | MISSING | MED |
| `scheduled_tasks/kr_universe_daily_task.py` | Daily KR universe refresh 08:50-09:00 | PARTIAL (V3 KrxBarProvider builds universe live per-scan) | LOW |
| `scheduled_tasks/alpha_monitor_task.py` | 5-min alpha-signal monitor | MISSING | LOW (overlaps V3 intraday scan) |
| `scheduled_tasks/metrics_snapshot_task.py` | 5-min metrics snapshot | MISSING | LOW |
| `scheduled_tasks/monthly_indicator_audit.py` | Twelve Data cross-check (US) | REJECT (US data) | REJECT |
| `scheduled_tasks/fill_poller_task.py`, `bracket_watcher.py` | KIS order fill polling + bracket sibling-cancel | MISSING (trading) | N/A — v3_trader order_loop concern, other audit |

---

## 6. Web dashboard + TradingView

### Web (`web/`)
- `web/backend/pnl_server.py` (aiohttp, ~6100 lines) — rich API: `/api/stockbot/v2` (detailed exit history: entry avg/time/hold/partials), **`/api/stockbot/engines` (per-engine firing-rate + actual win-rate)**, `/api/system/overview` (3-system), plus crypto routes.
- `web/frontend/minute_rebase_dashboard.html` (377 lines, Chart.js) — minute-rebase analytics: session-phase × VIX-regime heatmap, tighter-ratio timeseries, outcome ROC, by-tier breakdown.

| Feature | V3 status | Priority |
|---|---|---|
| Read-only status (positions/watchlist/orders/alerts/events) | DONE (V3 `dashboard/app.py` 7 routes + crypto) | — |
| **Per-engine firing-rate + win-rate** (`/api/stockbot/engines`) | MISSING | **LOW-MED** — directly serves "which signal actually works" (measure-then-weight). Could feed off reject_tracker/tag_verdict data. |
| Detailed exit history (entry/hold/partials) | PARTIAL (V3 has positions/events, less detail) | LOW |
| Minute-rebase heatmaps | MISSING | LOW (V2-specific analytics experiment) |

### TradingView (`tradingview/`) — **REJECT for KR stock**
All 4 files are crypto: `crypto_entry_backtest.py` (Binance), `stockbot_crypto_entry_signals.pine`, `stockbot_crypto_entry_strategy.pine`, `stockbot_crypto_smc_scalper.pine`. This is the separate CRYPTO_PROJECT track (V3 already has a read-only crypto dashboard reader). No KR-stock TradingView/webhook integration exists in V2 to port. **REJECT / out of scope.**

---

## 7. `pipeline/modules/`, `blog/`, `rounds/`, `ideas/`, `exporters/`

| V2 area | Content | V3 verdict |
|---|---|---|
| `pipeline/modules/*.md` (SCORE_MODEL, PPD_SYSTEM, UNIVERSE_BUILDER, HOT_MOVE_SCANNER, IC_TRACKING, PAPER_TRADING, CHANNEL_ROUTING) | Living-doc specs | **SCORE_MODEL.md = 100-pt single-score = V3 anti-pattern, REJECT.** PPD ("pump pre-detection / 작전주 catch") concept = interesting but speculative; the KR supply scanners (§1c) are its building blocks. Others = doc-only. |
| `pipeline/blog/` | Blog drafts / audience insights / series_map | REJECT (content marketing, not bot logic) |
| `pipeline/rounds/`, `pipeline/ideas/SCAN_IDEAS.md` | R01-R43 round history + idea backlog | Reference-only (mine for validated patterns + un-tried ideas); don't port as code. **SCAN_IDEAS.md worth a read for un-implemented signal ideas.** |
| `pipeline/exporters/v2_1_candidate_exporter.py` | V2→V2.1 candidate JSONL contract bridge | Superseded by V3 `candidate_writer.py` (candidate.v1). REJECT. |
| `pipeline/weekly_summaries/`, `session_reports/`, `scripts/weekly_evolution_summary.py` | "Self-evolution KPI" = code-fix/regression/decision counts | **Vanity for trading purposes** (Codex: counts fixes/regressions, not trader alpha). REJECT as-is; the *trader-performance* weekly review (§3 swing_diagnostics + PnL) is what's actually wanted. |
| root `main.py`, `pipeline/run_pipeline.py`, `orchestrator.py` | V2 entry + 5-agent dev pipeline | V2-internal dev tooling. REJECT (V3 has its own entrypoints + uses Codex/Claude). |

---

## Codex cross-check (gpt-5.5, read-only, reasoning=high) — adopt/reject

Codex independently read the closed-loop chain, backtest lib, stat utils, weekly summaries, and KR scanners. All cited files were **grep-verified to exist** (no hallucination): `utils/{deflated_sharpe,pbo,cpcv,multiple_testing}.py`, `pipeline/backtests/lib/{cost_model,minute_backtest_harness,walk_forward,walk_forward_auto,vector_sweep}.py`, `pipeline/{trial_registry,paper_probation,retrospective_backtest,integrated_backtest}.py` all present.

| Codex claim | Verify | Adopt? | Reason |
|---|---|---|---|
| Stat utils (DSR/PBO/CPCV/FDR) are real impls, HIGH port value | Files exist ✅ | **ADOPT** | Confirmed present + central to V3 anti-overfit goal. Already §2 #1. |
| `trial_registry.py` is load-bearing (family-wise N for DSR) | Read docstring ✅ | **ADOPT** | Prevents fake DSR=1.0; matches V3 honesty discipline. |
| `cost_model.py` + `minute_backtest_harness.py` = reusable engine pieces, HIGH | Files exist ✅ | **ADOPT** | minute harness pairs perfectly with V3's existing KIS minute infra. |
| Closed loop = coherent idea, incomplete impl; port skeleton not scaffolding | Read retrospect/hypothesis/integrated ✅ | **ADOPT** | Matches my §3 — port load-bearing, drop synthetic-fallback/proxy. |
| `integrated_backtest.py` has synthetic fallback → don't port verbatim | line ~160 ✅ | **ADOPT** | Fabricated metrics on failure = exactly the dishonesty V3 forbids. |
| `retrospective_backtest.py` = proxy on tiny operating log, REJECT as general BT | Docstring self-admits ✅ | **ADOPT** | n~30 proxy ≠ backtest. |
| weekly_evolution_summary = vanity (fixes/regressions, not trader alpha) | Read W21 summary ✅ | **ADOPT** | Confirmed: KPI = code-correction counts, not PnL. |
| `kr_program_net_acceleration` + `kr_strength_surge` = credible KR alpha, MED-HIGH | Read headers ✅ | **ADOPT** | KR microstructure orthogonal axis. But: live-only, no V2 proof → measure via Track2 before weighting (principle G). |
| `kr_institutional_absorption` = over-engineered shadow, no validation | Read header ✅ | **ADOPT** | Multi-feature confluence with no evidence = overfit risk. Defer/LOW. |
| `kr_broker_foreign_top` 20-min delay → not 단타 core | Read header ✅ | **ADOPT (nuance)** | Keep as swing soft-tag only, demote priority. |
| `backtest_round39_scanner_alpha` flow worth extracting, drop round coupling | line ~489 ✅ | **ADOPT** | Extract harness flow as engine, not the script. |

**No Codex claim rejected.** All grounded in actual code; all consistent with V3 principles (anti-overfit, honesty, measure-then-weight). One nuance added: every MISSING KR scanner signal must pass Track2 forward-verdict before being given any ranking weight (V3 §5 measure-then-weight), since V2's alpha claims are unproven (principle G).

---

## Recommended sequencing (for whoever acts on this)

1. **Backtest spine (§2)**: port `utils/{deflated_sharpe,pbo,cpcv,multiple_testing}` + `trial_registry` + `cost_model` + `minute_backtest_harness` + `walk_forward` (add purge/embargo). → unlocks honest validation. **HIGHEST leverage.**
2. **KR supply/microstructure adapters (§1c)**: program-trade accel + 체결강도 surge first (need KIS TR probes), as soft tags measured by Track2.
3. **Cheap daily detectors (§1b)**: OBV + NR7 + gap-UP-continuation as tag-only specialists.
4. **Closed loop (§3)** on top of #1: retrospect → hypothesis → paper_probation.
5. **Discord ops surface (§4)** + **briefings (§5)**: `!perf`/`!pnl`/`!chart`/`!journal` + kr_preopen/kr_close/daily_pnl pushes.
6. **Dashboard per-engine win-rate route (§6)** — low effort, feeds measure-then-weight.
