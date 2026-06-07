# V2 → V3 Migration Gap Audit — `engine/`

> Scope: `/Users/ljm/STOCKBOT_V2/engine/` (184 entries incl. subdirs `reactive/ watchers/ execution/ review/ playbook/`).
> Goal: classify every meaningful **algorithm/signal/subsystem** as DONE / PARTIAL / MISSING vs STOCKBOT_V3, so V2 can eventually be deleted.
> Method: read V2 code directly (formulas/thresholds quoted from source, not guessed); for every MISSING/PARTIAL claim, grepped V3 (`v3_discord`, `v3_trader`, `common`) for the concept/alias (principle E). Codex (gpt-5.5, read-only) cross-checked the high-value items.
> Read-only audit. Nothing in V2 or V3 logic was modified. Only this doc was written.
> Date: 2026-06-07.

**V2 anti-patterns V3 must NOT copy** (already V3 policy; re-stated as guardrail because most V2 signals below carry them):
single 100-pt composite score · magic-number binary gates (e.g. `score>=65`, `+5pt`) · N/A→0 collapse · hard/soft confusion (quality gate mixed with bonus) · over-wide param grids. **Port the SIGNAL, drop the SCORING.** In V3 every ported tag goes in `engine_votes` with `family_scores` empty until reject_tracker/Track2 measures forward edge (measure-then-weight).

---

## 1. Classification table

Legend: DONE = already in V3 · PARTIAL = concept present, piece missing · MISSING = absent from inspected V3 scope. Priority is for MISSING/PARTIAL only.

### 1a. Scanner-side signals (would live in `v3_discord/scanner/`)

| V2 file | Algorithm | Status | V3 location / what's missing | Priority |
|---|---|---|---|---|
| market_regime.py | KOSPI bull/bear trend (above_ma20 + 20d ret) | **DONE** | `v3_trader/activation/kospi_regime.py` (kospi_trend_ok) | — |
| market_regime.py | **VKOSPI fear gate + 6-state regime + kelly_mult** | **MISSING** | no live VKOSPI source (KRX 403/yfinance·FDR 404/pykrx none, per memory); no regime-driven sizing | **MED** (blocked on data) |
| sector_rotation.py | Sector 5d cross-sectional RS percentile | **DONE** | `v3_discord/scanner/sector_rs.py` + `krx_sector.py` (1d v1) | — (see note: 5d vs 1d) |
| sue_pead.py / financial_analyzer.py / reactive/dart_integration.py | SUE-PEAD earnings drift + DART fundamentals (Piotroski-ish, YoY EPS proxy) | **MISSING** | grep `sue\|pead\|piotroski\|dart\|f_score` → 0 hits | **MED** |
| quality_composite.py / sloan_accruals.py / cooper_asset_growth.py / bali_ivol.py | QMJ quality + accrual/asset-growth/IVOL accounting anomalies | **MISSING** | grep above → 0 | **LOW** (DART-gated, US-leaning) |
| kr_news_alpha.py | KR sentiment dictionary + **negative-news block** | **PARTIAL** | V3 has `news_velocity.py` (count surge) but NO sentiment/negative-block. `stock_status.py` covers 상폐/관리 via exchange flags | **MED** (block half) / LOW (positive half) |
| kr_ofi_signal.py | Order-Flow-Imbalance from L1–L5 bid/ask qty | **MISSING** | grep `ofi\|order.flow.imbalance\|orderbook` (signals) → 0 | **MED** |
| orderbook_analyzer.py / microstructure.py / tape_reader.py | Weighted OBI (levels 5,3,2,2,2), iceberg/sweep, tape buyer-dominance ≥0.70 | **MISSING** | grep `absorption\|iceberg\|tape\|buyer.domin` → 0 | **LOW** (needs KIS WS depth/ticks) |
| kr_institutional_flow.py | **Same-day** foreign+inst DUAL-BUY + price-up | **PARTIAL** | V3 `supply_flow.py` is multi-day *streak* on T+1 KRX; intraday same-day dual-buy absent | **MED** |
| kr_gap_open_strategy.py | Premarket gap-up (≥3%) + foreign-buy + vol filter | **MISSING** | grep `gap_open\|expected_open` → 0 (V3 gapdown is intraday *reclaim*, different) | **MED** |
| kr_execution_strength.py | Green-bar volume / total volume (체결강도) | **MISSING** | grep `exec_strength\|buy_strength\|yang_vol` → 0. Distinct from V3 `close_strength` (range position) | **MED** |
| premarket_watchlist.py | Prior-day composite → next-day surge candidates | **MISSING** | concept maps to V3 PREMARKET_DAILY profile but no such producer; grep `premarket_watchlist` → 0 | **MED** |
| connors_rsi.py | Connors RSI(2) = mean(RSI2, streakRSI2, 100d %rank) | **PARTIAL** | V3 `oversold.py` is RSI14+reversal+MA200 (deliberately rejected naive). Connors composite itself absent | **LOW** |
| rs_rating.py | IBD RS 1-99 (2·Q1+Q2+Q3+Q4 weighted, x-sectional) | **MISSING** | grep `rs_rating\|ibd\|relative.strength.rating` → 0 | **MED** |
| residual_momentum.py | Blitz-Huij-Martens residual mom (12-1, rolling β OLS) | **MISSING** | grep `residual_momentum\|blitz` → 0 | **LOW-MED** |
| dynamic_momentum.py | Daniel-Moskowitz vol-scaled mom (raw×clamp(0.12/σ6m)) | **MISSING** | grep `dynamic_momentum` → 0 | **LOW-MED** |
| anchored_vwap.py | **Event-anchored** VWAP (52w-high / 20d-low anchors) | **MISSING** | V3 intraday VWAP is session-open-anchored only (intraday_signals.py). Event-anchor absent | **LOW-MED** |
| volume_dryup_scanner.py | Post-run pullback on dry-up volume (vrat<0.7) | **MISSING** | grep `dryup\|dry.up` → 0. V3 pullback uses %-of-52w-high, not vol-dryup | **LOW** |
| prev_day_high_scanner.py | Break of prior-day high + vol≥1.5 | **PARTIAL** | V3 computes `prior_high` for watcher trigger but no standalone PDH-breakout scout signal | **LOW** |
| index_rebalance.py | KOSPI200/KOSDAQ150 inclusion front-run | **MISSING** | grep `index_rebalance\|rebalance` → 0 | **LOW** (event-driven, niche) |
| weekly_indicators.py / multi_timeframe.py / mtf_confluence.py | MTF confluence (weekly+daily alignment) | **MISSING** | grep `mtf\|multi.timeframe\|weekly` → 0 | **LOW** |
| breadth_engine.py | Market breadth (A/D, new-high/low, top10 concentration) | **MISSING** | grep `breadth\|advance_decline` → 0 | **LOW** |
| smart_money_flow.py | Block/large-print accumulation proxy | **MISSING** | grep `smart_money` → 0 (partly overlaps supply_flow) | **LOW** |
| pump_pre_detector.py / surge_monitor.py / microcap_explosion_scanner.py | Composite pre-spike detectors | **MOSTLY DONE/REJECT** | composites of already-ported sub-signals (VCP/squeeze/vol-surge/momentum). Don't port whole; surge_monitor RVOL session-normalize already parity'd in `kis_indicator_feed` | LOW (decompose only) |
| confluence.py / cluster_confluence.py | 2+ category intersection + RR≥3 meta-signal | **MISSING** | grep `confluence` → 0. Fits V3 family-score philosophy | **LOW-MED** |

### 1b. Trader-side logic (would live in `v3_trader/`)

| V2 file | Algorithm | Status | V3 location / what's missing | Priority |
|---|---|---|---|---|
| watch/watcher (V3) | Archetype trigger (breakout/reclaim/pullback) | **DONE (simpler)** | `v3_trader/watch/watcher.py` | — |
| watchers/ (state machine) | Setup lifecycle DISCOVERED→…→TRIGGERED with BBW/OBV/VWAP-reclaim invalidation | **PARTIAL** | V3 watcher is snapshot→intent (stateless, no multi-bar lifecycle/invalidation) | **LOW** |
| position TP1/TP2/trail (V3) | R-multiple partials + runner trail | **DONE** | `v3_trader/position/position_manager.py` | — |
| chandelier_exit.py | ATR trailing = HighestHigh − tier_mult×ATR | **PARTIAL** | V3 trails `high_water − trail_r·R` (R-based, fixed). NOT ATR-volatility-adaptive, NOT tier-differentiated | **MED** |
| volatility_regime.py | Regime/GARCH dynamic SL/TP multiplier (×0.8–2.0) | **MISSING** | V3 ATR mult is tier-static (risk_sizer); regime-scaling explicitly deferred (risk_sizer.py:22) | **MED** (blocked on VKOSPI) |
| reactive/scale_in.py | Anti-martingale pyramiding (tier legs/mults) | **MISSING** | V3 scaling-IN advisor-gated & "deliberately absent" (position_manager.py:21) | **LOW** |
| reactive/dynamic_tp.py | Trend-aware TP ratchet (MA/RSI/vrat/resistance) | **MISSING** | V3 TP targets are static R-multiples | **LOW-MED** |
| reactive/dart_integration.py | DART event/disclosure → trade reaction | **MISSING** | no DART anywhere in V3 | **MED** (with sue_pead) |
| reactive/orderbook_guard.py | Pre-entry OFI/spread veto | **MISSING** | overlaps kr_ofi_signal; V3 has spread_ok only | **LOW-MED** |
| execution/twap.py | TWAP order slicing | **MISSING** | V3 submits market orders only | **REJECT** (not needed at current size) |
| review/daily_retrospect.py | EOD trade retrospective | **PARTIAL** | V3 has reject_tracker/tag_verdict forward measurement (different axis) | **LOW** |
| reentry_guard.py | Cooldown after stop-out (re-entry block) | **MISSING** | grep `reentry\|cooldown` → 0 | **LOW** |
| portfolio_correlation.py / portfolio_risk.py | Cross-position correlation cap | **MISSING** | V3 has MAX_POSITIONS count only, no correlation | **LOW** |
| kr_session_gate.py / kr_session_performance.py | Time-of-day session gating/perf | **PARTIAL** | V3 has `is_kr_continuous_session` (09:00–15:20) gate; no per-session-bucket perf weighting | **LOW** |

### 1c. Explicitly REJECT (do not port — V3 anti-overfit / US-only / infra)

ML/curve-fit machinery (`bandit_engine`, `genetic_algorithm`, `cell_tournament`, `calibration_layer`, `meta_labeling`, `fusion_engine`, `style_promotion`, `scoring_model` 106KB, `quality_score`/`quality_composite` 100-pt) — V3 exists *because* of these (single-score/magic-number). US-only: `finbert_sentiment`, FRED `macro` half of market_regime, US sector ETFs, `beneish_mscore`/`sloan` (precise cashflow, KR-hard). Infra duplicated by V3's cleaner stack: `executor`, `reconciler`, `fill_poller`, `bracket_manager`, `autosell`, `risk_rules`/`risk_governor` (65KB+ magic rules), `telegram_commands`, `briefings`, `report_generator`, `alert_router`, `decision`, `scanner.py` (130KB monolith). `kr_short_squeeze_detector.py` — already covered by V3 `short_interest.py` (cover/surge) + needs rebound combine = partial, but low marginal.

---

## 2. Per-item detail (MISSING / PARTIAL, ranked within priority)

### HIGH — none.
No single V2 engine algorithm is both clearly KR-alpha AND fully unblocked AND not at least partially covered. The strongest candidates are all MED (blocked on a data source or a measurement loop). This reflects how much V3 already ported.

### MED priority

#### M1. Same-day foreign+institution DUAL-BUY — `kr_institutional_flow.py:64`
- **Purpose**: KIS real-time foreign+institution net-buy + price-up → strongest KR directional intraday signal.
- **Core (verified)**: `foreign_net_amt ≥ 100M KRW` AND `institution_net_amt ≥ 100M KRW` AND `chg_1d ≥ 0.5%`; data = KIS `fetch_foreign_institution_total_kr` (5-min cache, units = 백만원). Score `min(100, combined/20 + chg*5)` ← drop this magic score.
- **Why distinct from V3**: V3 `supply_flow.py` is a multi-day **streak** on KRX **T+1** daily investor data. This is **same-day, intraday** dual-buy off KIS — a different time axis V3's INTRADAY_HOT funnel lacks.
- **KR fit / anti-overfit**: Strong KR-specific alpha. Port as INTRADAY_HOT `engine_votes` tag (e.g. `KR_DUAL_BUY`), `family_scores` empty, let Track2 measure. Needs KIS `fetch_foreign_institution_total_kr` probe (not yet wired in V3).
- **Priority**: MED — high KR value, but needs a KIS endpoint probe + intraday wiring.

#### M2. Green-bar buy-strength (체결강도) — `kr_execution_strength.py:57`
- **Purpose**: minute-bar tape buy pressure for pre-spike confirmation.
- **Core (verified)**: over last N (default 5) 1-min bars, `buy_strength = Σ green-bar volume / Σ total volume × 100`; ≥70% = strong buy, ≤30% = distribution. Pre-spike combo: buy_strength≥70 AND chg∈[3,10]% AND vol_ratio≥2.
- **Why distinct from V3**: V3 `close_strength.py` measures close position within the **daily range** — a different thing. This is **intraday minute-bar volume polarity**. V3 already fetches UN minute bars (`kis_intraday_provider`), so the data is in hand.
- **KR fit / anti-overfit**: Clean, cheap, data-available. Port into `intraday_signals.py` as an additional pure detector → soft tag. Good measure-then-weight candidate.
- **Priority**: MED — low-effort (data already flowing), distinct signal.

#### M3. Order-Flow-Imbalance (OFI) — `kr_ofi_signal.py:82`
- **Purpose**: short-horizon (1–5 min) price-direction predictor from book imbalance (Cont-Kukanov-Stoikov 2014).
- **Core (verified)**: `imbalance = (Σbid_qty[1..5] − Σask_qty[1..5]) / (Σbid+Σask) ∈ [−1,1]`; ≥+0.3 STRONG_BUY, ≤−0.3 STRONG_SELL; 5-sec cache. Entry-favorable check: don't BUY when STRONG_SELL.
- **Why distinct from V3**: V3 `kis_feed.py` fetches L1 bid/ask (spread only). No multi-level imbalance, no entry-timing veto.
- **KR fit / anti-overfit**: Genuine microstructure alpha; KIS orderbook endpoint exists (already probed for spread). Best as a **trader-side entry-timing gate** (slippage avoidance), NOT a scanner signal. Use ±0.3 as config, not magic.
- **Priority**: MED for trader entry-quality; LOW for scanner.

#### M4. SUE-PEAD + DART fundamentals — `sue_pead.py:51`, `financial_analyzer.py`, `reactive/dart_integration.py`
- **Purpose**: post-earnings-announcement drift + quality screen for swing/long candidates.
- **Core (verified)**: `SUE = (actual−expected EPS)/σ(4q surprise)`; KR path = YoY EPS-surprise proxy (Bartov-Krinsky 2002) off DART quarterly EPS since KR has no consensus. Grades map SUE→60d-alpha estimate. DART cache (SQLite, 24h–30d TTL) already exists in V2.
- **Why distinct from V3**: V3 has **zero** fundamentals/DART. This is the entire middle/long-horizon quality axis.
- **KR fit / anti-overfit**: DART key is inherited (per feature catalog). HIGH conceptual value but: (a) US Finnhub path is dead for KR, only YoY proxy works; (b) must be **soft decile**, never F≥7 binary gate; (c) it's a whole data subsystem (DART adapter + cache), so it's a project, not a slice. Pair with reactive/dart_integration (disclosure events).
- **Priority**: MED — high value, large scope, needs 대표님 data-path decision (echoes feature catalog TIER-2 #6).

#### M5. KR negative-news block — `kr_news_alpha.py:59,150`
- **Purpose**: same-day exclusion on hard-negative disclosures (상장폐지/감사의견 거절/횡령/분식 etc).
- **Core (verified)**: Korean keyword dict; NEGATIVE if `neg_hits≥1 and neg≥pos` → `is_avoid=True`; POSITIVE+fresh(<300s) → `is_alpha`. The `±10/−15` score boosts are anti-pattern → drop.
- **Why distinct from V3**: V3 `news_velocity` counts articles but doesn't read sentiment. `stock_status.py` already hard-blocks 관리/정지 via exchange flags — so the **structural** negative cases are covered; what's missing is **text-level**악재 (소송/리콜/감자) before it becomes an exchange flag.
- **KR fit / anti-overfit**: The **negative-block half** is a cheap safety win (keyword dict is keyless; Naver news already wired). The positive-sentiment half is noise/overfit-prone → LOW. Keyword-dict is a maintenance liability — keep tight + measure.
- **Priority**: MED (block half) — pairs with existing `naver_news.py`.

#### M6. Gap-up open strategy — `kr_gap_open_strategy.py:81`
- **Purpose**: 09:00 open momentum from premarket gap + prior-day foreign buy.
- **Core (verified)**: `gap_pct = (open−prev_close)/prev_close×100`; BUY-qualified if gap≥+3% AND prev_foreign_net>0 AND prev_vol_ratio≥1.5; gap≤−3% → avoid. Multi-thresholds are config-able.
- **Why distinct from V3**: V3 `gapdown.py` is an intraday gap-**down reclaim** (mean-reversion). This is gap-**up continuation** at the open — opposite thesis, absent.
- **KR fit / anti-overfit**: Fits PREMARKET_DAILY / OPEN session. The `is_buy` AND-of-3 hard gate is the V2 anti-pattern; in V3 it becomes 3 soft sub-tags. NXT pre-market (08:00–08:50) data could feed the "expected open."
- **Priority**: MED — distinct directional signal, fits a scan profile V3 already has slots for.

#### M7. Premarket surge-candidate watchlist — `premarket_watchlist.py:44`
- **Purpose**: prior-day → next-day-09:00 surge prediction (catch movers *before* the open, V2's stated #1 pain).
- **Core (verified)**: composite of prior-day turnover (≥1.5/2/3×→15/25/40pt), foreign+inst flow vs mcap (≥0.5/1.0%→20/30pt), strong-close (close≥high×0.97→10pt), close>MA20 (5pt), earnings D-1 (15pt); `score≥65` → top-10 dumped.
- **Why distinct from V3**: V3 PREMARKET_DAILY profile exists but only runs the same daily specialist set as CLOSE_REVIEW. This is a **purpose-built premarket surge ranker** combining ingredients (turnover surge + flow + strong-close + earnings) into one cohesive premarket workflow.
- **KR fit / anti-overfit**: The 100-pt weighting is the prime anti-pattern — **do NOT copy the score**. But the *ingredient set* is exactly right for PREMARKET_DAILY. Most ingredients already exist in V3 (turnover, supply_flow, close_strength); the missing glue is earnings-D-1 (needs DART/calendar) and a premarket-specific ranker. Build by composing existing V3 detectors, family-empty, Track2-measured.
- **Priority**: MED — high leverage (reuses ported pieces), exposes the gap that PREMARKET_DAILY == CLOSE_REVIEW today.

#### M8. IBD RS Rating 1-99 — `rs_rating.py:39`
- **Purpose**: cross-sectional relative-strength leader/laggard rank (CANSLIM 'L').
- **Core (verified)**: weighted return `2·Q1(63d)+Q2(126d)+Q3(189d)+Q4(252d)`; x-sectional percentile → 1-99; ≥80 leaders, ≤50 laggards. Needs ≥252 daily bars.
- **Why distinct from V3**: V3 has **sector** RS (`sector_rs.py`) but no **per-stock** multi-quarter RS rank. Different granularity (stock vs sector).
- **KR fit / anti-overfit**: Robust, well-grounded, keyless (KRX daily history, which `krx_bar_provider` already supplies ~420 bars... but RS needs 252+ and full universe x-section). Port as a daily soft tag (`RS_LEADER`/`RS_LAGGARD`), percentile not binary.
- **Priority**: MED — clean alpha, fits V3 daily funnel; cost = full-universe 252-bar x-section compute.

#### M9. VKOSPI fear gate + 6-state regime + kelly_mult — `market_regime.py:639`
- **Purpose**: market-wide risk-off kill + regime-conditioned position sizing.
- **Core (verified)**: VKOSPI zones (normal<18, elevated<25, fear<30, panic≥30); ≥30 arms entry-only kill (hysteresis recover <18). `detect_market_regime_v2` 6-state → `kelly_mult` 0.3–1.0.
- **Why distinct from V3**: V3 `kospi_trend_ok` is only the bull/trend half. The **fear** half is explicitly deferred (conditions.py:92, candidate_schema.py:49 deprecate market_regime_ok) because **no live VKOSPI source** (KRX direct 403, yfinance/FDR 404, pykrx has no vol index — per `reference-vkospi-kospi-regime-20260603`).
- **KR fit / anti-overfit**: High value (risk-off gate is the single best loss-avoider) BUT **data-blocked**. The 6-state heuristic and kelly_mult are GPT-derived magic-tables → would need re-grounding. V3's `kill_switch` + `RiskEngine` already provide the *mechanism*; only the VKOSPI *input* is missing.
- **Priority**: MED — blocked on a working VKOSPI/fear data source; revisit when source found (it's a tracked open item, not an engine port per se).

#### M10. Chandelier ATR trailing stop — `chandelier_exit.py:54`
- **Purpose**: volatility-adaptive trailing stop (vs fixed %).
- **Core (verified)**: `Long stop = HighestHigh(period) − tier_atr_mult × ATR(period)`; tier mults daily mega3.0→micro1.7, minute 8.0→3.5. Ratchets up on new highs.
- **Why distinct from V3**: V3 `trail_stop` uses `high_water − trail_r·R` where R is fixed at fill (`trail_r=1.0`). That's R-anchored, not live-ATR-anchored, and not tier-differentiated → a quiet stock trails too wide, a volatile one too tight.
- **KR fit / anti-overfit**: Sound, classic (LeBeau). V3 already computes ATR (`daily_indicators`, `kis_indicator_feed`), so wiring is small. Add as an alternative trail mode in `stop_manager.py`, tier mults as config. Keep "stop raises only" invariant (V3 already enforces).
- **Priority**: MED — improves V3's existing trail with adaptive distance; low effort given ATR is in hand.

### LOW priority (port only after MED items / when data trivially available)
- **Residual momentum (Blitz)** `residual_momentum.py` + **vol-scaled momentum (Daniel-Moskowitz)** `dynamic_momentum.py` — factor-momentum V3 entirely lacks; keyless (KRX history) but needs market-beta OLS + full-universe x-section. Solid academic alpha, medium build. **LOW-MED.**
- **Event-anchored VWAP** `anchored_vwap.py` — 52w-high / 20d-low anchored cumulative VWAP as dynamic S/R (distinct from V3 session-anchored). Pure, keyless. **LOW-MED.**
- **Connors RSI(2)** `connors_rsi.py` — composite RSI2+streakRSI+%rank; overlaps V3 `oversold.py` thesis but a distinct, more-sensitive indicator. **LOW.**
- **Volume dry-up pullback** `volume_dryup_scanner.py` — post-run pullback on `vrat<0.7` + RSI 50–65 + price>MA20; distinct from V3 %-of-52w pullback. **LOW.**
- **Prev-day-high breakout** `prev_day_high_scanner.py` — V3 has prior_high for watcher but no PDH-breakout scout. **LOW.**
- **Confluence / RR≥3 meta-signal** `confluence.py` — 2+ category intersection; fits V3 family philosophy at ranking stage. **LOW-MED.**
- **Microstructure suite** (orderbook_analyzer iceberg/sweep, tape_reader buyer-dominance≥0.70, weighted OBI) — needs KIS WS depth/ticks not yet in V3. **LOW.**
- **MTF confluence** (weekly+daily alignment) `mtf_confluence.py` / `weekly_indicators.py`. **LOW.**
- **Market breadth** `breadth_engine.py` (A/D, new-high/low, top-10 concentration — fake-rally detector). **LOW.**
- **Index rebalance front-run** `index_rebalance.py` (KOSPI200/KOSDAQ150 inclusion prob). Event-driven niche. **LOW.**
- **Insider cluster** (DART elestock; surfaced in cohort filters mega_large/mid_cohort: `is_cluster` + n_unique≥5 + dates≥3 + buy/sell≥2) — needs DART scraping. **LOW.**
- **Trader-side**: scale_in anti-martingale pyramid, dynamic_tp ratchet, reentry_guard cooldown, portfolio_correlation cap, orderbook_guard entry veto, watchers multi-bar state-machine. All real but secondary to getting live entries measured first. **LOW.**

### REJECT (with reason)
- `execution/twap.py` — order slicing unneeded at current size; V3 market orders suffice.
- ML/optimization: `bandit_engine`, `genetic_algorithm`, `cell_tournament`, `calibration_layer`, `meta_labeling`, `fusion_engine`, `style_promotion`, `scoring_model`, `quality_score`/`quality_composite` — these ARE the overfit V3 was built to escape.
- US-only: `finbert_sentiment`, FRED macro, US sector ETFs, `beneish_mscore`, `sloan_accruals` (precise cashflow, KR-impractical).
- `microcap_explosion_scanner` — US-microcap-tuned, default OFF.
- Infra monoliths replaced by V3's cleaner stack: `executor`, `reconciler`, `fill_poller`, `bracket_manager`, `autosell`, `risk_rules`/`risk_governor`, `decision`, `scanner.py`, `report_generator`, `telegram_commands`, `alert_router`, `briefings`.
- `playbook/` registry — a situation-keyed param-pack table (SL type, TP ratio, avg-up legs, trail mult, max_hold). Useful *idea* (regime-conditioned execution presets) but it's a dense magic-number table; if revisited, derive params from measured edge, not the V2 hardcodes. Not a "new signal."

---

## 3. Notes / caveats
- **5d vs 1d sector RS**: V3 `sector_rs.py` is a 1-day RS v1 (per its docstring); V2 is 5-day. Marked DONE but a "5d extension" is a future calibration item, not a gap.
- **surge_monitor RVOL session-normalization** is already at parity in V3 `kis_indicator_feed.session_normalize` (memory-confirmed) — do not re-port.
- **Whaley VIX backwardation / CBOE term structure** inside detect_market_regime_v2 = US-only, REJECT.
- Every "Core (verified)" above was read from V2 source this session; Codex line refs were spot-checked against actual code before adoption.
