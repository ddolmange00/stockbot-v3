"""US scan orchestrator — full-universe (NASDAQ files + yfinance bulk) → gates → scout → file (U3b).

전면교체 (2026-07-13, owner "나스닥 전종목 스캔·전면교체"): the KIS ranking top-slice
(build_us_universe) + per-symbol KIS daily pagination (deep_limit=150) are retired. The universe is
now EVERY listed common stock (nasdaq_universe, ~thousands) and daily bars arrive in bulk from
yfinance (yf_bar_provider) — so the rate-limit that capped the deep scan at 150 no longer binds and
the cross-section percentile is computed over the WHOLE liquid market, not a turnover top-slice.
This is the US analogue of the KR full-universe scan (all KRX tickers → threshold gate → score).

The funnel downstream of the data source is UNCHANGED and reused verbatim (no dualization,
§7-8③): us_gates (quality look-ahead cut + liquidity) · us_scout (currency-neutral signals +
cross-sectional demeaned-rank) · us_candidate_writer (candidate.v1 contract). Providers are
injected (load_universe / fetch_bars) so tests run fully offline. Funnel counts are first-class
output: every drop has a reason, every silent yfinance drop is surfaced. Since DK-4 2b those
counts are also DURABLE — the same ``ScanRunEvidence`` contract KR stamps is written into the
candidate file (stage counts + provider health + per-stage reject receipts), so the desk can show
WHY only N candidates survived instead of just N.

Look-ahead discipline: bars are fetched with ~2y history; the quality gate cuts any bar dated after
the latest COMPLETED US session and requires the newest remaining bar to BE that session, so a
partial/lagging bar can never feed momentum/RVOL math.

Minute budget (U-A, 2026-09-05): the REGULAR-session KIS minute enrichment is bounded to
``intraday_probe_top_n`` symbols, and WHO gets that budget is now decided by the completed-daily
**일중 잠재력 prior** (``UsScoutResult.intraday_score``), not by ``context_score``. The old key
handed the budget to the low-volatility leaders (context_score carries risk=low-vol weight 2.0 of
8.0) — measured 2026-08-27~09-03: 36 probed symbol-days with a median low-volatility percentile of
94.5 and ZERO threshold hits, i.e. the empty US DAY sleeve was a *selection* defect, not a data or
threshold defect. Only the shortlist ordering changed: ``context_score``, sleeve selection, final
ranking and sizing are untouched (the prior carries ranking weight 0 — see us_scout).

역행 강도 축 (S11-g, 2026-09-05): after the sleeve selection is final, the written candidates get
the residual-momentum tags (``RESIDUAL_MOMENTUM_*`` / ``COUNTER_TREND_*``) plus one provenance vote
from ``UsFactorMomentumProvider`` — the SAME kernel math KR uses. Ranking weight is ZERO (the vote's
family key is absent from ``us_scout.FAMILY_WEIGHTS``, and the block runs after every score is
final), so deleting it leaves the file byte-identical except for those votes, the A/B/C grade and
the funnel receipt. The cross-section is the liquid pass ranked by ADV, cut to ``factor_top_n`` and
UNIONED with this pass's selected candidates (measured 2026-09-04: only 4 of 24 candidates sat
inside the ADV top 500, so without that union the axis was structurally missing for 83% of them).

Candidate grade (S11-g): each written row also carries the deterministic A/B/C grade with its axis
coverage. US can only measure 2 of the 4 axes (no screener layer, no support-confluence cohort), so
those two stay in ``axes_missing`` — never scored 0 (원칙 D).

Durable history (write-through): the SAME bulk this pass already received is persisted per completed
session by ``UsMarketOhlcvStore`` (``data/us/state/us_market_ohlcv_history/US_YYYYMMDD.json``, the KR
``market_ohlcv_history`` analogue) when a store is injected. Zero extra network — without it every
scan's cross-section evaporates with the process, so forward measurement (scorecard settle) and any
offline screen would have no way to recover past closes.

FROZEN (STR-25 S4, 2026-10-03): this is a research shadow copy of the retired US display scan, and
the scan modules it imported (``stockbot.strategies.us_scan``, ``us_intraday``, ``us_scout``,
``us_candidate_writer``, ``stockbot.app.us_scan_runner``) were deleted with the ``us_scan`` job —
the desk shows the Rust runner's discovery, and the market data the scan wrote as side effects is
collected by ``scripts/ops/data_jobs/us_market_daily.py``. Outputs already written under
``output/`` stay the research record. To run it again, check the last runnable revision out into a
scratch worktree (``git worktree add <dir> b2689011``) and run it there. It imports nothing.
"""
from __future__ import annotations

import sys


def main() -> int:
    print(__doc__.strip().splitlines()[0] + " — FROZEN (STR-25 S4); see the module docstring.",
          file=sys.stderr)
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
