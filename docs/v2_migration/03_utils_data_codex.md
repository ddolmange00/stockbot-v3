# V2→V3 Migration Gap Audit — utils / config / contracts / data / providers / codex

> Scope: STOCKBOT_V2 `utils/`, `config/`, `contracts/`, `data/providers/`, `data/database/`, `codex/`.
> Goal: classify every meaningful utility / algorithm / data-adapter / self-improvement piece as
> **DONE / PARTIAL / MISSING** in V3, so V2 can eventually be deleted.
> Method: read V2 cores → grep V3 before declaring MISSING (principle E) → assess port effort + V3 fit
> (respect `common/` dependency rule: pure math only, no project-internal upper-layer imports; third-party
> numpy/scipy/statsmodels/httpx allowed) → priority. Independent cross-check by Codex (gpt-5.5, read-only).
> Date: 2026-06-07.

---

## 0. Headline

V3 has **none** of V2's statistical-rigor stack, risk-analytics stack, cost models, IC/attribution
measurement loop, or DART/BOK fundamentals+macro adapters. A sibling agent's flag is **confirmed**:
the honest-backtest / measure-then-weight enablers (DSR, PBO, CPCV, multiple-testing, triple-barrier,
walk-forward, cost models) are **ENTIRELY MISSING** in V3 and are the highest-value port set.

The single quiet high-value module both I and Codex independently surfaced is **`trade_attribution.py`** —
without per-decision feature/MFE/MAE attribution, V3's reject_tracker can measure *which gates over-filter*
but not *which specialist actually produced the alpha* once a position is taken.

V3 grep terms that returned **zero** hits (all MISSING): `deflated_sharpe`, `compute_pbo`, `cpcv`,
`purged`, `embargo`, `fdr_bh`, `benjamini`, `bonferroni`, `walk_forward`, `fama_macbeth`,
`triple_barrier`, `information.?coefficient`, `spearman`, `bayesian`, `kelly`, `cvar`, `garch`,
`hmm`, `gmm`, `ledoit`, `market.?breadth`, `dart`, `opendart`, `corp_code`, `bok_api`, `ecos`,
`transaction.?cost`, `slippage`, `vol.?managed`.

---

## 1. Statistical rigor (`utils/`) — HIGHEST PRIORITY, all MISSING

These enable an HONEST backtest and the measure-then-weight loop V3 is explicitly building. All are
pure (numpy/scipy/statsmodels) and peer-reviewed (citations embedded in V2 docstrings).

| V2 file | purpose | core logic | common/ fit | priority |
|---|---|---|---|---|
| `utils/deflated_sharpe.py:77` `compute_dsr` (+`false_strategy_threshold:46`) | Bailey & López de Prado 2014 Deflated Sharpe — corrects best-of-N-trials selection bias. DSR≥0.95 genuine, <0.5 noise. | `DSR = Φ((SR*−SR0)·√(T−1)/√(1−γ3·SR0+((γ4−1)/4)·SR0²))`; SR0 from False Strategy Theorem over N trials; uses scipy excess-kurtosis (Fisher). Self-corrected a kurtosis-units bug in V2. | **Pure** (numpy+scipy only). Clean `common/stats/` candidate. | **HIGH** (defer *activation* until ≥weeks of forward data; insufficient sample → return None, not raise). |
| `utils/pbo.py:35` `compute_pbo` | Bailey-Borwein-LdP-Zhu 2014 Probability of Backtest Overfitting via CSCV. PBO≥0.5 = best strategy is noise. | Split T into S blocks → all C(S,S/2) IS/OOS splits → IS best strategy's OOS rank → logit → P(logit≤0). | **Pure** (numpy + itertools). | **HIGH** — use as a *promotion gate* (block specialist weighting if PBO high), not as a score. |
| `utils/cpcv.py:41` `cpcv_split` / `:138` `evaluate_cpcv` (+bagged/adaptive) | Combinatorially Purged CV (LdP 2018 ch.7) — leak-free time-series CV with purge+embargo. | C(N,k) IS/OOS block combos; **purge** removes IS bars whose label horizon t1 overlaps OOS; **embargo** drops trailing IS bars (autocorr leak). | **Pure** (itertools+numpy). Pairs with triple_barrier's t1. | **MED-HIGH** — needs sample depth; port now, activate later. Recheck V2's rank-tie casting on port. |
| `utils/multiple_testing.py:38` `adjust_p_values` (+`t_statistic_threshold:120`) | Benjamini-Hochberg FDR / Bonferroni / Holm / BHY — kills false discovery when testing many specialists/features (Harvey-Liu-Zhu 2016 \|t\|>3). | wraps `statsmodels.multipletests`, restores NaN positions, returns dict `{rejected, q_values, n_significant, survival_rate, ...}`. | **Pure** (numpy+statsmodels). | **HIGH** — V3 tests 8+ daily specialists + sector/supply/short/news/intraday tags simultaneously; raw p<0.05 is meaningless without this. |
| `utils/walk_forward.py:125` `run_walk_forward` (+`generate_walk_forward_windows:70`) | LdP walk-forward harness (24mo IS / 6mo OOS / 3mo step) wired to DSR+PBO+BHY. | rolling windows (Gregorian 30.4375 d/mo), per-window OOS metrics, `_validate_with_sprint1_stats`. | **Pure** stdlib + the 3 modules above. | **MED-HIGH** — **⚠ has a latent bug, do NOT port as-is** (see §1.1). |
| `utils/triple_barrier.py:35` `triple_barrier_label` (+`_atr:157`, `label_distribution:191`) | TP/SL/timeout labeling (LdP) — honest event-based outcome vs fixed-horizon. Handles same-bar TP+SL collision via open-gap heuristic. | for entry_idx scan forward to first of {high≥TP, low≤SL, max_hold}; opens disambiguate same-bar collision; returns `{label, days_held, exit_pct, exit_idx, barrier_hit}`. | **Pure** (numpy). | **HIGH** — V3's reject_tracker forward verdict currently = window-max upside (point metric). Triple-barrier is the correct *outcome* labeling for intraday+swing and would upgrade tag_verdict/reject_tracker measurement. |
| `utils/fama_macbeth.py:44` `fama_macbeth_regression` (+`_multi_factor:189`) | Fama-MacBeth cross-sectional factor premia + Newey-West t-stats. | per-period cross-sectional regression → time-series of coefficients → NW-adjusted significance. | **Pure** (numpy/statsmodels). | **LOW** — needs a long cross-section/time panel V3 won't have for months. Port deferred. |
| `utils/backtest_metrics.py:57` `compute_sharpe`/`:87` `compute_dsr`/`:187` `compute_max_drawdown`/`:212` `compute_win_rate`/`:249` `compute_tier_aware_metrics` | Backtest metric battery (Sharpe, DSR wrapper, OOS-positive, SR-median, MDD, win-rate, tier matrix). | standard formulas; some overlap with deflated_sharpe. | **Pure**. | **MED** — adopt the primitives; its DSR wrapper duplicates `deflated_sharpe` — pick one. Rewrite to honest-None. |
| `utils/sortino_calmar.py:64-190` `sharpe_ratio`/`sortino_ratio`/`max_drawdown`/`calmar_ratio`/`compute_all_metrics` | Downside-risk-adjusted return ratios. | Sortino (downside dev), Calmar (CAGR/MDD); already returns `None` on degenerate input. | **Pure** (numpy). Already honest-None — best-aligned with V3 discipline. | **MED** — small, clean, drop into `common/stats/`. |
| `utils/dsr_pbo_analyzer.py` | Orchestrator: `backtesterN.json` → DSR+PBO+BHY + markdown verdict report. | glue over the 3 stat modules; reads a V2-specific JSON schema. | depends on V2 result schema — **glue, not core**. | **LOW/REJECT** — port the 3 cores, re-write the report glue against V3's reject_tracker/verdict schema. |

### 1.1 ⚠ Verified latent bug in `walk_forward.py` (must fix on port)

`walk_forward.py:314`:
```python
q_values = adjust_p_values([p_value], method="fdr_bh", alpha=0.10)   # returns a DICT
out["bhy_q"] = round(q_values[0] if q_values else p_value, 4)         # subscripts dict by int 0 → KeyError
```
`multiple_testing.adjust_p_values` returns a **dict** (`{"q_values": [...], ...}`), not a list.
`q_values[0]` raises `KeyError`, swallowed by the surrounding `except Exception` — so **BHY q is silently
never populated** in V2's walk-forward verdict (`out["bhy_q"]` stays `None`, verdict can never reach
`genuine_alpha`). Codex flagged this; **verified against code** (V2 `multiple_testing.py:107` return shape).
A V3 port must access `["q_values"][0]`. This is concrete evidence the V2 stat-stack is *partially broken*,
not just unported — fixing it is part of the port value.

---

## 2. Risk analytics (`utils/`) — MISSING

| V2 file | purpose | core | common/ fit | priority |
|---|---|---|---|---|
| `utils/cvar.py:44` `calculate_cvar`/`:163` portfolio/`:233` `cvar_sizing_adjustment` | Conditional VaR (expected shortfall) + tail-loss-aware position sizing. | historical/parametric CVaR at α; size clamp from tail loss. | **Pure** (numpy, no project imports). | **HIGH** — usable in attended paper shakeout to clamp size on tail risk; V3 RiskSizer is fixed-budget only. |
| `utils/portfolio_risk.py:24-313` Ledoit-Wolf cov / ERC / HRP / diversification ratio / portfolio VaR | Portfolio construction & risk (shrinkage covariance, equal-risk-contribution, hierarchical risk parity). | LdP HRP clustering, Ledoit-Wolf shrinkage. | **Pure** (numpy). | **MED** — V3 holds few concurrent positions in early paper; defer multi-asset optimization, but cov/diversification primitives are clean. |
| `utils/var_cvar.py:67` `compute_portfolio_var`/`:130` `check_var_breach` | Portfolio VaR + breach gate. | **imports `utils.cvar`, pandas, and fetches daily returns inline.** | **Mixed** — math is portable but I/O (`_fetch_daily_returns`) violates common/ rule. | **MED / REWRITE** — split pure VaR math (→`common/`) from the return-fetch (→provider seam). Don't port as-is. |
| `utils/drawdown_state.py:202` `get_drawdown_state` | Peak-to-trough drawdown throttle — steps down new-entry size as DD deepens (Bridgewater "never 1/3 DD"). | reads trade_log, computes peak/trough/DD-days → throttle multiplier. | **Mixed** — logic pure, but coupled to V2 `trade_logger` + cache file. | **MED / REWRITE** — re-target to V3 ledger/event source. Real live safety device. |
| `utils/bayesian_kelly.py:140` `bayesian_win_rate`/`:209` `adaptive_kelly_pct`/`:289` `compute_bayesian_kelly` | Beta-Binomial posterior win-rate → fractional Kelly sizing that calibrates from accumulated paper data. | Beta(α,β) prior + (wins,losses) → posterior; 0.5× fractional Kelly; prior dominates until n≥30. | **Mixed** — math pure, but reads `paper_shadow_log.json` + posterior cache. | **MED / DEFER** — valuable only after 30–100 paper trades; the prior can *manufacture* size before data exists (V3 measure-then-weight risk). Port the pure `bayesian_win_rate`+`adaptive_kelly_pct`, gate activation on data. |
| `utils/garch_volatility.py:74` `fit_garch_11`/`:220` `forecast_volatility`/`:259` regime | GARCH(1,1) vol forecasting + regime classification. | MLE log-likelihood fit; non-converged fallback params. | **Pure** (numpy/scipy). | **LOW / DEFER** — estimation-unstable on short samples; fallback params risk false confidence. |
| `utils/hmm_regime.py:38` `fit_hmm_regime`/`:157` `classify_market_regime_hmm` | Hidden Markov market-regime states. | `hmmlearn` fit on ~5y index data → hidden state. | needs `hmmlearn`; 5y data. | **LOW / REJECT now** — overfit-prone, label-unstable; V3 already has `kospi_trend_ok` regime. |
| `utils/gmm_regime.py:41` `classify_gmm_regime`/`:166` change | Gaussian-mixture regime. | GMM cluster on return/vol features. | needs sklearn. | **LOW / REJECT now** — same label-instability concern; not worth early weight. |
| `utils/vol_managed.py:209` `get_vol_multiplier` | Vol-managed sizing (Moreira-Muir): scale exposure inversely to realized index vol. | 20d realized vol vs target → multiplier (clamped). | **Mixed** — yfinance index fetch inside. | **LOW / DEFER** — rewrite pure (vol→multiplier) + provider seam; KR index feed already exists in V3 (`kis_index_records`). |

---

## 3. Cost models (`utils/`) — MISSING, HIGH for honest PnL

| V2 file | purpose | core | common/ fit | priority |
|---|---|---|---|---|
| `utils/slippage_model.py:115` `apply_slippage`/`:221` `round_trip_cost_bps` | Realistic fill modeling: spread + market-impact + KR tax, bps round-trip. | KR-aware default spread from notional/ADV, model multiplier, env-toggle. | **Pure-ish** (env reads only). | **HIGH** — prevents frictionless-backtest illusion; KR-specific. V3 PaperBroker has a slippage hook but no model. |
| `utils/transaction_cost.py:44` `get_round_trip_cost_pct` (+`apply_round_trip_cost`/`_pnl`) | Round-trip cost (commission+tax) by market×tier. | `_BASE_COST[market] + _TIER_PENALTY[tier]`; KR base 0.30%. | **Pure** (no imports beyond typing). | **HIGH** — minimal floor for any honest backtest/shadow PnL. Tiny, drop into `common/`. Note V3's order_loop currently sets slippage/commission/tax = 0 (KIS bills out-of-band) — fine for live, but backtest/verdict needs this. |

> V3 reject_tracker / tag_verdict measure gross forward upside (close→high). Without §3 + triple-barrier,
> any future "this tag has edge" conclusion is gross-of-cost and optimistic. Porting cost models is a
> precondition for trustworthy measure-then-weight calibration.

---

## 4. Measurement / attribution (`utils/`) — MISSING (overlaps V3 reject_tracker but complementary)

| V2 file | purpose | core | common/ fit | priority |
|---|---|---|---|---|
| `utils/trade_attribution.py:124-381` `log_entry/exit/reject/reactive/tp_update_attribution` | Per-decision provenance: feature snapshot + flags at entry, MFE/MAE + outcome at exit, reject reasons. | append-only JSONL events with full feature/flag snapshot per trade lifecycle. | belongs in `v3_trader/audit` (event sink), not common/ — it's I/O. | **HIGH (quiet)** — Codex's top pick. V3 reject_tracker answers "which gate over-filters"; attribution answers "which specialist/feature drove the realized P&L of taken trades." V3 has `audit/event_logs.py` (entry/position/order/missed_winner) but **no feature-level attribution** at entry/exit. This is the bridge from "we took it" to "this tag earned it." |
| `utils/ic_tracker.py:114` `record_alert`/`:178` `evaluate_pending`/`:384` `compute_ic_summary` | Information Coefficient loop: at alert, snapshot score; at +1d/5d/20d, realized return → Spearman ρ per category/style. | atomic JSON store; triple-barrier sim for horizon return; Grinold-Kahn IC + ICIR. | **Mixed** — pure IC math + I/O (atomic_io) + return fetch. | **HIGH (core), REWRITE** — this *is* measure-then-weight as a standing loop. V3 reject_tracker/tag_verdict do a subset (forward upside per tag). Port the **IC/ICIR math** to `common/stats/` (pure) and the record/evaluate loop to the scanner-side measurement layer. Largely conceptually-covered-but-narrower in V3 → classify **PARTIAL** at the system level. |
| `utils/alpha_tracker.py:70` `log_scan_signal`/`:136` `fill_alpha_results`/`:277` `get_scan_alpha_report` | Scan-signal → forward-alpha (vs SPY) report. | yfinance price-after-date; SPY benchmark. | **US-specific** (SPY/yfinance). | **REJECT full / salvage idea** — concept (scan signal → D+5/D+10 alpha) is already absorbed by V3 reject_tracker + tag_verdict; benchmark should be KOSPI not SPY. No port. |
| `utils/backtest_data_loader.py`, `utils/backtest_visualizer.py`, `utils/pnl_calculator.py`, `utils/pnl_report.py`, `utils/watchlist_pnl.py`, `utils/trade_logger.py` (63 KB) | Backtest data plumbing, PnL ledger, visualization. | V2-specific schemas + matplotlib + V2 trade_log format. | V2-coupled. | **LOW / REJECT** — V3 has its own ledger (order_loop position_store, audit/event_logs). Don't port; re-derive PnL reporting against V3 schema when needed. |

---

## 5. Data providers (`data/providers/`)

### 5.1 KR-relevant — assess for port

| V2 file | purpose | core | V3 status | priority |
|---|---|---|---|---|
| `data/providers/dart_api.py` (66 KB, ~30 fns) | **금감원 DART OpenAPI** — KR fundamentals + disclosures + insider clustering + earnings dates. Key fns: `fetch_insider_summary_kr:330`, `fetch_dart_score:623`, `fetch_dart_disclosures:717`, `classify_filing:887`, `get_latest/next_earnings_date_kr:1041/1127`, `fetch_dart_disclosure_universe:1252`, `fetch_quarterly_financial_kr:1398`, `get_corp_code:287` (stock_code↔corp_code map, 30d TTL cache). | requests session + throttle + daily-call guard; corp-code ZIP/XML parse; insider cluster = ≥3 buyers ∧ buys>sells×1.5 (Lakonishok-Lee 2001). | **MISSING entirely** (V3 grep `dart`/`corp_code`/`opendart` = 0). DART key noted-as-available in V3 env_loader comment but no client. | **HIGH (partial port)** — port **disclosure severity / recent filings / earnings-date** first (immediate KR paper value as soft tags + event-gap context). Defer the heavy fundamentals (`fetch_quarterly_financial_kr`). Provider → `v3_discord/scanner/` (read-only KR data), pure parsers in `common/market_data/` per V3 pattern. KIS-scope-free key (DiscordEnvGuard already allows DART). |
| `engine/dart_cache.py` (SQLite, outside my dir but coupled) | **DART quarterly-financials SQLite TTL cache** (`data/dart_cache.db`). Schema: `CREATE TABLE quarterly_financials` PK `(corp_code, year, quarter, fs_div)`; `get_quarterly_financial`/`get_yoy_comparison`/`get_recent_quarters`/`prune_old_data(retain_years=5)`. | thread-locked sqlite3, cache-miss → DART fetch → upsert. | **MISSING** — V3 has **no SQLite persistence at all** (`data/database/db_core.py`/`watchlist_dao.py` are 0-byte stubs in V2 too). | **MED** — directly relevant to the V3 "database system" goal. The pattern (single-file SQLite, atomic upsert, TTL prune) is a clean template for any V3 durable cache, but **only port alongside its consumer (DART)** to avoid a dangling DB (principle D). |
| `data/providers/bok_api.py:124` `fetch_bok_series`/`:248` `fetch_kr_macro_snapshot`/`:331` `_classify_kr_regime` | **한국은행 ECOS** KR macro (CPI / unemployment / M2 / USD-KRW / base rate), free 1000 req/day. | ECOS StatisticSearch; YoY change; KR regime classification (Bernanke-Blinder, Estrella-Mishkin). | **MISSING** (V3 grep `bok`/`ecos` = 0). VKOSPI fear-index gap is open in V3 (4 sources dead). | **MED / DEFER** — Codex concurs defer. KR macro is the eventual "fear/regime" other half V3 wants, but candidate-generation + execution + measurement come first. BOK is a credible source when VKOSPI dead-end is revisited. |
| `data/providers/krx_investor_flow.py` (19 KB) | KRX investor flow (foreign/inst supply) — smart-money streak + 5d score. | KRX MDC investor-trading by date/ticker. | **PARTIAL** — V3 has `krx_investor_flow.py` + `supply_flow.py` (Kim-Park streak). | **MED / DIFF-CHECK** — V3's port covers the streak signal; verify V3 didn't drop V2's 5d-score / smart-money pattern. Likely a small enrichment, not a full port. |
| `data/providers/krx_short_api.py` (27 KB) | KRX short-interest — balance, cover-change, squeeze classification. | KRX short-balance by ticker. | **PARTIAL** — V3 has `krx_short_interest.py` + `short_interest.py`. | **MED / DIFF-CHECK** — confirm V3 kept V2's cover-drop / surge-risk thresholds; otherwise small enrichment. |

### 5.2 US-specific / out-of-scope for KR-only V3 — REJECT (no port)

`finnhub_api.py`, `finnhub_websocket.py`, `polygon_api.py`, `tiingo_api.py`, `twelve_data_api.py`,
`alpha_vantage_news_api.py`, `sec_edgar_api.py` (60 KB US insider/EDGAR), `openinsider_api.py`,
`short_interest_api.py` (US), `simfin_api.py`, `stooq_api.py`, `cboe_api.py`, `gdelt_api.py`,
`reddit_public_api.py`, `options_api.py`, `us_orderbook.py`, `us_mcap_cache.py`, `yfinance_api.py`,
`fdr_api.py`, `fred_api.py`, `news_aggregator.py`, `news_classifier.py`.
→ **REJECT for V3** (US markets / non-KR). `fred_api.py` (US macro) and `yfinance_api.py` could be a
last-resort fallback source but V3 is KR-only; no port. `kis_api.py` (140 KB) and `kis_websocket.py`
are superseded by V3's `common/kis` read-only stack (V3 deliberately scoped down).
`naver_finance_api.py` — V3 uses `naver_news.py` (news velocity); the broader Naver-finance scraping
is **REJECT** (Codex/V3 reject crawling per legal note in V3 memory).

---

## 6. config / contracts

| V2 file | purpose | V3 status | priority |
|---|---|---|---|
| `config/settings.py` (38 KB) | Central settings/feature-flags registry. | V3 uses `common/utils/env_loader.py` (Settings + Discord/Trader EnvGuard) — different, leaner design. | **REJECT** — V3's env model is intentionally stricter (paper/prod firewall). No port. |
| `config/economic_constants.py` (54 KB) | US/global macro constants + economic formatter tables. | US-centric. | **REJECT** for KR-only V3. |
| `config/polygon_config.py`, `config/seq_config.py`, `config/env_allowlist.py`, `config/paths.py` | US data config / V2 sequencing / allowlist / paths. | V2-specific. | **REJECT** (env_allowlist concept already in V3 EnvGuard). |
| `contracts/trading_contracts.py` (38 KB): `TradeRecordContract:357`, `PositionSnapshotContract:371` (TypedDict) | V2 trade/position TypedDict contracts. | V3 has `common/contracts/` (candidate.v1, entry_decision.v1, dashboard_state.v1) — its own, narrower, frozen-dataclass + validation design. | **REJECT** — V3 contracts are deliberately re-designed (forbidden-field firewall, provenance). V2's TypedDicts are reference-only. No port. |

---

## 7. codex/ — V2's self-improvement / agentic governance system

`codex/` is a **markdown/prompt-based governance framework**, not executable code:
- `CODEX.md` — operating index: 5 roles (Architect / Reviewer / Quant Auditor / Tester / Ops Auditor),
  risk grades **S0–S3** with required review paths (S3 = KIS/broker/ledger/kill-switch → all 4 roles + full pytest),
  `AGENT_RESULT_JSON` contract, `session_end_check --strict` completion gate.
- `ORG.md` — org chart (대표님 → Lead + Codex Office), decision authority table (live-trading switch = 대표님 only).
- `RULES.md`, `SELF_REVIEW.md` — sub-agent common rules + self-retrospective template.
- `agents/*.md` — per-role permanent instructions (read-first vs verify-first).
- `templates/` — `agent_brief.md`, `agent_result_contract.md`, `review_report.md`, `self_review.md`.
- `decisions/`, `reports/` — README-only (empty decision/report archives).

**Assessment vs V3 self-development goal:**
This is a *pattern*, not portable code. **V3 already has the equivalent and arguably better**:
`.claude/rules/` (principles/architecture/security/workflow), the Codex/GPT cross-call **mandate**
(workflow.md routing matrix), risk-tiered review obligations (`/codex-safety` for order path), and the
`sub-agent output required fields` contract. The salvageable *ideas* not yet explicit in V3:
1. **Risk-grade S0–S3 ladder with mandatory-path-per-grade** — V3 has the routing matrix but not a
   crisp numeric grade stamped on each change. **LOW-value formalization** (V3's matrix already covers it).
2. **`AGENT_RESULT_JSON` machine-readable result contract** — V3 uses a prose sub-agent output template;
   a structured JSON contract could make multi-agent fan-out auditable. **LOW/OPTIONAL.**
3. **`session_end_check --strict` as an executable gate** — V3's session-end checklist is manual
   (CLAUDE.md §5). A scripted strict check (pytest+ruff+baseline-match+secret-scan) would harden it.
   **LOW-MED** — worth a small script, but that's a V3-native build, not a V2 port.

**Verdict: REJECT as a code port.** Treat `codex/` as a reference for the three ideas above; do not
migrate files. (Sibling agent covers crypto aibrain as the executable self-improvement comparator;
V2 codex/ is the *manual* governance layer, conceptually subsumed by V3 `.claude/rules` + Codex MCP.)

---

## 8. Indicators / math helpers — what V3 already has vs gaps

| indicator/helper | V2 location | V3 status |
|---|---|---|
| Wilder ATR / RSI / Wilder smooth | `utils/wilder.py:24/76/112` | **DONE** — `common/indicators/daily_indicators.py` (`wilder_atr`, `wilder_rsi`, `avg_volume`). |
| Bollinger bands / Keltner channels | inline in V2 volatility scanners | **PARTIAL** — V3 has them **inline in `specialists/squeeze.py`** (`_bb_bands_at`, KC), not as standalone common helpers. Fine for now; promote to `common/indicators` only if a second consumer appears (principle D). |
| Sortino / Calmar / Sharpe / MaxDD | `utils/sortino_calmar.py` | **MISSING** (see §1). |
| OBV / VWAP-util / NR7 / breadth / Williams / Stochastic | scattered V2 | **MISSING as standalone** — VWAP exists in V3 `intraday_signals.py` (anchored, inline). OBV/NR7/breadth not in V3. **LOW** unless a specialist needs them. |
| `market_breadth.py` (% above 200MA, VIX term structure, high-low index) | `utils/market_breadth.py` | **MISSING** — US-centric fetch (`market='US'`). **LOW/REJECT** (KR breadth would need a KR rewrite; sector_rs partly covers cross-sectional context). |

---

## 9. Priority-ranked port queue (the actionable output)

**HIGH — port now (pure, enables honest measurement; activate stats once forward sample grows):**
1. `transaction_cost.py` + `slippage_model.py` → cost floor for honest backtest/verdict (tiny, pure-ish). *Precondition for trustworthy tag_verdict.*
2. `triple_barrier.py` → correct outcome labeling for reject_tracker/tag_verdict (pure). 
3. `multiple_testing.py` → FDR gate for the many-specialists problem V3 already has (pure).
4. `deflated_sharpe.py` + `pbo.py` → overfit gates for specialist *promotion* (pure; gate not score).
5. `cvar.py` → tail-loss-aware sizing for attended paper (pure).
6. `trade_attribution.py` (→ `v3_trader/audit`) → per-decision feature/MFE/MAE; the bridge reject_tracker lacks.
7. DART **disclosure/earnings/insider** subset (→ scanner) → KR event context + soft tags. (Defer DART fundamentals.)

**MED — port with rewrite / after sample depth / diff-check:**
- `cpcv.py`, `walk_forward.py` (**fix the §1.1 bug first**), `backtest_metrics.py`, `sortino_calmar.py` (small, clean).
- `var_cvar.py`, `drawdown_state.py`, `vol_managed.py`, `bayesian_kelly.py` → split pure-math from I/O before porting.
- `portfolio_risk.py` → defer multi-position optimization; primitives clean.
- `dart_cache.py` SQLite pattern → template for V3 durable cache, port *with* DART consumer.
- `bok_api.py` → KR macro / fear half, revisit with VKOSPI dead-end.
- `krx_investor_flow.py` / `krx_short_api.py` → diff-check vs V3's ports for dropped 5d-score / squeeze thresholds.

**LOW / DEFER:** `fama_macbeth.py`, `garch_volatility.py`, `dart_financials_api.py`, `market_breadth.py` (KR rewrite), `dsr_pbo_analyzer.py` (glue).

**REJECT (no port):** all US-specific providers (§5.2), `config/*` (§6), `contracts/*` (§6),
`hmm_regime.py` / `gmm_regime.py` (overfit-prone now), `alpha_tracker.py` (SPY/US), V2 PnL/visualizer/trade_logger
plumbing (§4), `codex/` files (§7 — pattern reference only).

---

## 10. common/ dependency-rule compliance map (for the porter)

- **Drop straight into `common/stats/` (already pure)**: `deflated_sharpe`, `pbo`, `multiple_testing`,
  `sortino_calmar`, `triple_barrier`, `transaction_cost`, `cvar`, `portfolio_risk`, `fama_macbeth`,
  `garch_volatility`, `backtest_metrics`. (numpy/scipy/statsmodels are allowed third-party.)
- **Must split pure-math from I/O before any common/ placement**: `var_cvar` (imports utils.cvar + pandas fetch),
  `ic_tracker` (atomic_io + return fetch), `vol_managed` (yfinance), `drawdown_state` (trade_logger),
  `bayesian_kelly` (paper-log + cache). Pure core → `common/`, the fetch/store half → scanner/trader seam.
- **Provider seam (not common/)**: `dart_api`, `bok_api`, `krx_*` → `v3_discord/scanner/` with pure parsers
  in `common/market_data/` (mirror existing `kis_*_records` / `krx_*` pattern).
- **Audit sink (not common/)**: `trade_attribution` → `v3_trader/audit`.

> Honest-None on port: every stat module that V2 `raise`s on insufficient/degenerate input (e.g.
> `triple_barrier` raises on empty/out-of-range, `deflated_sharpe`/`cpcv` assume sample size) must be
> rewritten to return `None` per V3 discipline, not raise — so an early-data verdict degrades honestly
> instead of crashing the loop.

---

## Codex cross-check summary (mandatory)

Tool: `mcp__codex__codex`, gpt-5.5, `model_reasoning_effort=high`, `sandbox=read-only`, cwd=V2.
Independent ranking requested over 28 modules. **Agreement: high** with my classification.

- **Adopted (verified against code):**
  - `trade_attribution.py` as the quiet #1 (independently surfaced) — **verified** V3 has no feature-level
    attribution sink (only event_logs.py event stream). Adopted.
  - `walk_forward.py` has a real bug accessing `adjust_p_values()` return — **verified at code** (`:314`
    subscripts a dict by `0`; `multiple_testing.py:107` returns a dict). Flagged §1.1.
  - `var_cvar`/`ic_tracker`/`vol_managed`/DART/KRX/BOK mix provider imports → common/-rule risk —
    **verified** import lines (§2, §4, §10). Adopted into the split-required bucket.
  - HMM/GMM/GARCH overfit-prone for KR early stage → LOW/REJECT-now — **adopted** (consistent with V3 measure-then-weight).
  - DART "disclosure/earnings/insider first, fundamentals later"; BOK defer — **adopted** (matches paper-shakeout priority).
- **Rejected / tempered:**
  - Codex ranked `cvar` HIGH-#8 for "attended paper"; I keep HIGH but note V3 RiskSizer is fixed-budget,
    so CVaR is an *add-on* not a blocker — tempered to "port now, wire when sizing is revisited."
  - Codex's full 28-row HIGH-heavy ranking — I down-weighted `portfolio_risk`/`walk_forward`/`cpcv` to MED
    because V3 has <weeks of forward data (their value is latent until sample depth), per principle G
    (don't activate calibration on insufficient data).
- **No hallucinations detected**; the one concrete code claim (walk_forward bug) checked out.
