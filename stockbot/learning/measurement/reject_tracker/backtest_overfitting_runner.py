"""Strategy-comparison driver: DSR + PBO over accumulated candidate cohorts (V2-migration gate).

This is the CONSUMER that makes ``trade.shared.quant.overfitting`` live (so DSR/PBO are not dangling —
원칙 D). It treats each candidate-SELECTION rule as a competing "strategy config" and measures,
honestly, whether the best-looking config is real skill or backtest overfitting:

  - A **config** is a filter over accepted candidates: ``all`` (baseline, every candidate),
    ``tag:<TAG>`` (candidates carrying that ``engine_votes`` tag), and ``topk:<K>`` (the top-K by
    rank). The driver discovers every distinct engine-vote tag across the loaded cohort and makes
    one config per tag, plus the baseline and a top-K config — these are the N "trials".
  - For each config, each selected candidate becomes a backtest **SignalPath**, look-ahead-gated
    EXACTLY like tag_verdict / the reject EOD verdict (원칙 D — one convention): only premarket
    candidate files (``created_at_utc`` < 09:00 KST AND scan-day <= trading_date), entry reference =
    the PRIOR completed session's adjusted close (the price the premarket scan actually saw), and
    the forward window = the trading_date session ONWARD for ~N trading days (all unseen at scan).
    Bars come from the LOCAL BAR ARCHIVE via ``ArchiveBarSource.history_fn`` (adjusted daily — the
    SAME source the reject verdict now uses; KRX MDC 로그인 경로는 DK-18 S8-c 에서 폐지).
    ``run_backtest`` (triple-barrier, net-of-cost) yields each signal's ``net_return_pct``.
  - We assemble ONE TxN per-period return matrix (rows = the union of (symbol, entry_date) signals
    = the observations; cols = configs; cell = the signal's net return if the config selected it,
    else 0.0 = flat per-period portfolio return). The per-config Sharpe, the trial-Sharpe variance,
    the **DSR** of the best config (deflated by N), and the **PBO** are ALL computed from this one
    matrix (single consistent basis — Codex-hardened; padded Sharpe vs unpadded would compare two
    different experiments). Descriptive per-trade stats (avg return, win-rate) stay selected-only.

⚠️ SMALL-T CAVEAT (stated in the report + every call site): with only a few accumulated trading
days the matrix has very few rows → DSR/PBO are COMPUTED but statistically uninformative (wide,
unstable). This is acceptable and intentional — same posture as Track2's "며칠 누적 후 calibration".
The machinery is the deliverable; it tightens as cohorts accumulate. Do NOT flip any bot parameter
on an early DSR/PBO reading (§G).

CLI: ``python -m trade.learn.measurement.reject_tracker.backtest_overfitting_runner
--candidates-file <f...> --bars-archive <db> [--forward-days N] [--topk K] [--out report.json]``.
네트워크·자격증명 0(로컬 SQLite read-only). forward 지평이 아카이브 as-of 를 넘는 신호는
``excluded_incomplete`` 로 제외+계수한다 — 0(무수익)으로 강등하지 않는다.
"""
from __future__ import annotations

import argparse
import itertools
import json
import math
import statistics
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from typing import Any

from stockbot.learning.backtest import SignalPath, run_backtest
from stockbot.learning.information_coefficient import icir, spearman_ic
from stockbot.learning.measurement.reject_tracker.models import VerdictParams, resolve_turnover_krw
from stockbot.learning.measurement.reject_tracker.tag_verdict import forward_session_complete
from stockbot.learning.measurement.reject_tracker.verdict_runner import _is_premarket_eod_eligible
from stockbot.learning.multi_horizon import net_by_horizon, validate_horizons
from stockbot.learning.overfitting import (
    deflated_sharpe_ratio,
    expected_max_sharpe,
    probability_backtest_overfitting,
    sample_sharpe,
    sample_skew_kurt,
)
from stockbot.learning.triple_barrier import Barriers
from stockbot.markets.kr.cost_model import DEFAULT_KR_COST
from stockbot.markets.kr.sources.krx_ohlcv import fetch_ohlcv_history
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import market_trading_date

log = get_logger(__name__)

# Default triple-barrier for the forward backtest = VerdictParams' MISSED/GOOD posture
# (+5% target, -3% stop) — DERIVED, not re-declared (audit 2026-06-10 MINOR: 이중정의는 한쪽만
# 바뀌는 드리프트 경로; 단일 출처 = VerdictParams). NET-of-cost via DEFAULT_KR_COST.
_DEFAULT_UPPER_PCT = VerdictParams.missed_upside_pct
_DEFAULT_LOWER_PCT = VerdictParams.good_drawdown_pct
_DEFAULT_FORWARD_DAYS = 5
_DEFAULT_TOPK = 3

# Multi-horizon edge measurement (additive/opt-in — see run_multi_horizon_analysis). The forward
# path is fetched ONCE to max(horizons); each horizon re-labels a truncation of that one path. The
# DSR's multiple-testing deflation must account for the horizon dimension (N configs x H horizons =
# N·H trials), NOT just N — understating it would manufacture false significance.
_DEFAULT_HORIZONS = (1, 3, 5, 10)
# A best horizon is only declared (not "undetermined") when the cohort can support DSR at all (the
# same >= 4 obs floor the single-horizon DSR uses) AND some horizon's best-of-NH DSR is significant.
_MIN_OBS_FOR_BEST_HORIZON = 4

# KRX history fetch back-window: we need the entry session (prior close) + forward_days bars after.
# Calendar days >> trading days to cover weekends/holidays (reuse verdict_runner's 14-day intuition,
# scaled by horizon). Bounded so a single fetch covers entry + horizon.
_CAL_DAYS_PER_TRADING_DAY = 3


@dataclass(frozen=True)
class StrategyConfig:
    """One candidate-selection rule = one 'trial' in the multiple-testing sense."""

    name: str  # "all" | "tag:<TAG>" | "tag2:<A>+<B>" | "topk:<K>"

    def selects(self, candidate: dict[str, Any], rank: int) -> bool:
        if self.name == "all":
            return True
        if self.name.startswith("tag2:"):
            # 2-tag INTERSECTION (combination hypothesis): both tags must fire on the candidate.
            # The improvement_loop proposes these from pairs of independently-significant tags;
            # run_overfitting_analysis consumes them as plain extra trials (so the DSR deflation N
            # already accounts for the extra configs — no separate multiple-testing bookkeeping).
            tags = {str(t) for t in candidate.get("engine_votes", [])}
            return all(t in tags for t in self.name[5:].split("+") if t)
        if self.name.startswith("tag:"):
            tag = self.name[4:]
            return tag in {str(t) for t in candidate.get("engine_votes", [])}
        if self.name.startswith("topk:"):
            return rank <= int(self.name[5:])
        raise ValueError(f"unknown StrategyConfig {self.name!r}")


@dataclass(frozen=True)
class CandidateEntry:
    """A look-ahead-gated candidate: entry session + forward fetch coordinates."""

    symbol: str
    entry_date: str           # YYYYMMDD — the candidate's trading_date session
    rank: int
    tags: tuple[str, ...]


@dataclass(frozen=True)
class ConfigResult:
    name: str
    n_signals: int            # SELECTED signals (per-trade count; the config's chosen opportunities)
    sharpe: float | None      # per-PERIOD Sharpe over the padded column (same basis as DSR/PBO);
    #                           None if the column is degenerate (all-flat / zero variance)
    avg_net_return_pct: float | None  # mean net % over SELECTED trades (descriptive, per-trade)
    win_rate: float | None            # fraction of SELECTED trades net-positive (per-trade)

    def to_dict(self) -> dict:
        return {
            "name": self.name,
            "n_signals": self.n_signals,
            "sharpe": self.sharpe,
            "avg_net_return_pct": self.avg_net_return_pct,
            "win_rate": self.win_rate,
        }


@dataclass(frozen=True)
class OverfittingReport:
    label: str
    n_configs: int
    n_obs: int                          # T = distinct entry SESSIONS (the matrix periods; M5 —
    #                                     rows sharing a day are simultaneous positions, not periods)
    forward_days: int
    configs: tuple[ConfigResult, ...]
    best_config: str | None
    best_sharpe: float | None
    sharpe_variance: float | None       # variance of per-config Sharpes (the deflation input)
    expected_max_sharpe: float | None   # E[max SR] benchmark under the null (N trials)
    deflated_sharpe_ratio: float | None  # DSR of best config; significant if > 0.95
    dsr_significant: bool
    pbo: dict | None                    # PboResult.to_dict() (canonical CSCV, plain blocks)
    # Look-ahead-SAFE PBO over purged/embargoed splits (train labels overlapping the test window
    # removed). When forward labels span >1 session this is the honest PBO; the plain ``pbo`` above
    # over-trains its IS Sharpe on leaked future bars. None if T too small to split.
    purged_pbo: dict | None
    # Rank-IC: does the candidate RANK predict the forward net return, cross-sectionally? Per
    # entry_date IC (Spearman of -rank vs net return; -rank so "better rank" → higher), then ICIR
    # across dates. Descriptive measurement alongside DSR/PBO (§G), small-T = unstable.
    rank_ic_per_date: tuple[tuple[str, float], ...]  # (entry_date, IC) for dates with a defined IC
    rank_icir: float | None                          # ICIR across the per-date ICs (None if <2)
    rank_ic_mean: float | None                       # mean per-date IC (None if no defined IC)
    caveat: str
    candidate_dates: tuple[str, ...] = field(default_factory=tuple)
    n_signal_rows: int = 0              # distinct (symbol, entry_date) signals behind the sessions
    # M7 transparency: signals whose turnover was unknown → conservative thin-floor cost (A6a),
    # NOT an optimistic flat assumption. High counts = the turnover plumbing needs attention.
    cost_flat_fallback_count: int = 0
    # Forward-completeness transparency (deep-review 2026-06-10 MAJOR): signals excluded upstream
    # because their forward horizon had not fully elapsed (premature-VERTICAL guard). Parity with
    # TagReport's excluded_incomplete — surfaced, never silently dropped.
    excluded_incomplete_count: int = 0
    # Per-signal breakdown (owner 2026-09-04: "전체 평균이 아니라 종목별로 뜯어봐야 한다").
    # One row per (symbol, entry_date) with the SAME net return that fed the matrix — a display
    # projection of signal_net, never a second computation. NONE-forward rows carry
    # net_return_pct=None (they were padding-only, not trades).
    per_signal: tuple[dict, ...] = field(default_factory=tuple)

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "n_configs": self.n_configs,
            "n_obs": self.n_obs,
            "n_signal_rows": self.n_signal_rows,
            "cost_flat_fallback_count": self.cost_flat_fallback_count,
            "excluded_incomplete_count": self.excluded_incomplete_count,
            "forward_days": self.forward_days,
            "configs": [c.to_dict() for c in self.configs],
            "best_config": self.best_config,
            "best_sharpe": self.best_sharpe,
            "sharpe_variance": self.sharpe_variance,
            "expected_max_sharpe": self.expected_max_sharpe,
            "deflated_sharpe_ratio": self.deflated_sharpe_ratio,
            "dsr_significant": self.dsr_significant,
            "pbo": self.pbo,
            "purged_pbo": self.purged_pbo,
            "rank_ic_per_date": [[d, ic] for d, ic in self.rank_ic_per_date],
            "rank_icir": self.rank_icir,
            "rank_ic_mean": self.rank_ic_mean,
            "caveat": self.caveat,
            "candidate_dates": list(self.candidate_dates),
            "per_signal": list(self.per_signal),
        }


_SMALL_T_CAVEAT = (
    "SMALL-SAMPLE: with few accumulated trading days T (n_obs) is tiny, so DSR/PBO are COMPUTED "
    "but statistically uninformative (wide, unstable). The machinery is the deliverable; it "
    "sharpens as cohorts accumulate. Do NOT flip any parameter on an early reading (§G; mirror "
    "of Track2's '며칠 누적 후 calibration'). Periods are SESSIONS (per-day portfolio P&L), but "
    "forward labels spanning >1 session still correlate adjacent sessions — n_obs remains an "
    "UPPER bound on the effective sample (DSR is deflated, not exact)."
)


def load_candidate_entries(path: str, market: str = "KR") -> list[CandidateEntry]:
    """Accepted candidate file → look-ahead-gated [CandidateEntry] (same basis as tag_verdict).

    Two-part look-ahead gate (Codex review + 종합감사 hardened):
      1. ``created_at_utc`` must be before 09:00 KST on its own day (``_is_premarket_eod_eligible``)
         — a premarket scan, so the trading_date session it forecasts is unseen.
      2. the scan's KST CALENDAR DATE must EQUAL the candidate's ``trading_date`` (same-day basis,
         the convention tag_verdict/verdict_runner already assume). BOTH mismatch directions are
         unsafe: scan_kst > trading_date = stale (forward already history at scan time); scan_kst <
         trading_date (file created premarket on an EARLIER day than its own trading_date) = the
         entry anchor (last session < entry_date) is a prior close that did NOT exist at file
         creation → measured net return uses a basis the scan never had (contaminates DSR/PBO).
    Missing/corrupt/non-premarket/date-mismatch/bad-date → [] (honest skip, surfaced via log).
    """
    data = read_json_or_none(path)
    if not data:
        log.warning("candidate file missing/unreadable: %s", path)
        return []
    created = str(data.get("created_at_utc") or "")
    try:
        eligible = bool(created) and _is_premarket_eod_eligible(created, market)
    except ValueError:
        eligible = False
    if not eligible:
        log.warning(
            "skipping %s — created_at_utc=%r is not before 09:00 KST (forward look-ahead unsafe)",
            path, created,
        )
        return []
    trading_date = str(data.get("trading_date") or "")
    entry_date = trading_date.replace("-", "")
    if len(entry_date) != 8 or not entry_date.isdigit():
        log.warning("skipping %s — bad trading_date %r", path, trading_date)
        return []
    # Part 2: the scan day (KST) must EQUAL the trading_date it forecasts (same-day basis). Any
    # mismatch is unsafe — > is stale, < uses a post-creation entry anchor (Codex 종합감사 MAJOR).
    scan_kst_date = market_trading_date(market, datetime.fromisoformat(created)).replace("-", "")
    if scan_kst_date != entry_date:
        log.warning(
            "skipping %s — scan KST date %s != trading_date %s (look-ahead unsafe: > stale / < "
            "uses a post-creation entry anchor)", path, scan_kst_date, entry_date,
        )
        return []
    out: list[CandidateEntry] = []
    for c in data.get("candidates", []):
        if not isinstance(c, dict) or not c.get("symbol"):
            continue
        try:
            rank = int(c.get("rank"))
        except (TypeError, ValueError):
            continue
        tags = tuple(str(t) for t in c.get("engine_votes", []) if t)
        out.append(CandidateEntry(symbol=str(c["symbol"]), entry_date=entry_date, rank=rank, tags=tags))
    return out


def discover_configs(entries: Sequence[CandidateEntry], *, topk: int = _DEFAULT_TOPK) -> list[StrategyConfig]:
    """Build the trial set: baseline ``all`` + ``topk:K`` + one ``tag:<TAG>`` per distinct tag.

    Tags are taken verbatim from ``engine_votes`` (every distinct value across the cohort). This is
    deliberately inclusive — the whole point of DSR/PBO is to NOT trust the best of many trials, so
    we feed in many trials. Order is stable (sorted) for reproducible reports.
    """
    tags = sorted({t for e in entries for t in e.tags})
    configs: list[StrategyConfig] = [StrategyConfig("all"), StrategyConfig(f"topk:{topk}")]
    configs.extend(StrategyConfig(f"tag:{t}") for t in tags)
    return configs


def _forward_window_after(
    bars: Sequence[DailyBar],
    entry_date: str,
    forward_days: int,
    *,
    entry_basis: str = "open",
) -> tuple[float, list[float], list[float], list[float], float | None] | None:
    """From chronological adjusted bars → (entry_ref, highs, lows, closes, prior_turnover_krw)
    for the look-ahead-gated forward window.

    The candidate is PREMARKET (created before ``entry_date``'s 09:00 KST open), so the entry-date
    session is UNSEEN at scan time. Forward bars = up to ``forward_days`` bars from ``entry_date``
    ONWARD (``date >= entry_date``) — all after the scan.

    ``entry_basis`` (audit 2026-06-10 M6):
      * ``"open"`` (default) — entry reference = the ENTRY-DATE session's OPEN: the first price a
        premarket decision can actually FILL (market-on-open). Look-ahead-safe (the decision predates
        the open) and EXECUTABLE. The prior-close basis systematically credited the overnight gap to
        the signal, structurally favoring gap-prone tags in config-vs-config comparison — a false-
        significance direction for the DSR promotion gate.
      * ``"prior_close"`` — entry reference = the close of the last COMPLETED session STRICTLY BEFORE
        ``entry_date`` (the price the scan saw). This is tag_verdict's basis ("did the scan see
        information"), kept for diagnostics; it is NOT a fillable price (gap included).

    ``prior_turnover_krw`` = prior session's close x volume (the liquidity the scan saw; adjusted-
    close proxy, same convention as ``resolve_turnover_krw``'s fallback) — the size-aware cost input.
    None when not computable (consumer falls back to the conservative thin floor; never fabricated).

    Returns None if there is no prior-session reference, no forward bar, or a non-finite reference.
    """
    if entry_basis not in ("open", "prior_close"):
        raise ValueError(f"unknown entry_basis {entry_basis!r}")
    ref_idx = None
    for i, b in enumerate(bars):
        if b.date < entry_date:
            ref_idx = i
        else:
            break
    if ref_idx is None:
        return None  # no completed session before entry_date → no valid reference
    prior = bars[ref_idx]
    fwd = [b for b in bars if b.date >= entry_date][:forward_days]
    if not fwd:
        return None
    entry_ref = fwd[0].open if entry_basis == "open" else prior.close
    if not (math.isfinite(entry_ref) and entry_ref > 0):
        return None
    # 단일 해석 함수 경유(원칙 D): DailyBar엔 공식 거래대금 컬럼이 없어 proxy(close*volume)지만,
    # 해석 규칙(유효성·None 강등)은 resolve_turnover_krw 한 곳에 둔다(verdict 경로들과 동일 basis).
    turnover = resolve_turnover_krw(None, prior.close, prior.volume)
    return (
        entry_ref,
        [b.high for b in fwd],
        [b.low for b in fwd],
        [b.close for b in fwd],
        [b.open for b in fwd],  # 갭스루 LOWER 체결가 정직화 입력(first_touch opens)
        turnover,
    )


def build_signal_paths(
    entries: Sequence[CandidateEntry],
    *,
    forward_days: int = _DEFAULT_FORWARD_DAYS,
    fetch_fn: Callable[..., Any] | None = None,
    history_provider: Callable[[str, str, str], Sequence[DailyBar]] | None = None,
    entry_basis: str = "open",
    now_iso: str,
    market: str = "KR",
    stats: dict[str, int] | None = None,
) -> dict[tuple[str, str], SignalPath]:
    """Each unique (symbol, entry_date) → a SignalPath from KRX adjusted forward bars.

    A bar source is REQUIRED — either ``history_provider`` (live = ``ArchiveBarSource.history_fn``,
    parsed ``tuple[DailyBar]``) or ``fetch_fn`` (a raw-frame stub parsed by ``fetch_ohlcv_history``,
    offline tests / callers that own their own frames). Passing NEITHER used to mean "call pykrx
    behind an MDC login"; that implicit network default is GONE (DK-18 S8-c) and now raises, so a
    caller can never silently acquire a credentialed network dependency.

    One history fetch per (symbol, entry_date): a window starting before the PRIOR session through
    ``forward_days`` trading days from entry_date onward. ``_forward_window_after`` enforces the
    look-ahead gate and the ``entry_basis`` (default ``"open"`` = entry-date open, the fillable
    price — audit 2026-06-10 M6; ``"prior_close"`` keeps the scan-information basis). The prior
    session's turnover proxy rides on ``SignalPath.turnover_krw`` for size-aware costing (M7).
    Symbols with no evaluable path are omitted (honest — never a fabricated flat path).

    FORWARD-COMPLETENESS GATE (deep-review 2026-06-10 MAJOR — required ``now_iso``): a signal is
    evaluable ONLY when its full ``forward_days`` horizon has elapsed — the window must contain
    ``forward_days`` forward bars AND the LAST forward session must be closed per
    ``forward_session_complete`` (same clock rule as tag_verdict — single source). Without this,
    a not-yet-elapsed horizon got a premature VERTICAL label at the latest (possibly today-PARTIAL)
    close and the DSR/PBO matrix became a function of WHEN the runner executed (irreproducible
    promotion evidence; recent entries systematically truncated). Excluded-incomplete signals are
    counted in ``stats["excluded_incomplete"]`` when a ``stats`` dict is passed (surfaced, never
    silently dropped). Trade-off stated honestly: a symbol whose bars END early (suspension/
    delisting) is also excluded — its outcome is real but unmeasurable from daily bars (never
    fabricated). ``now_iso`` has NO default — fail-closed (a forgotten clock must not silently
    disable the gate).
    """
    if history_provider is None and fetch_fn is None:
        raise ValueError(
            "build_signal_paths: a bar source is required — pass history_provider="
            "ArchiveBarSource.history_fn (or fetch_fn for a frame stub). The live KRX/pykrx "
            "default was removed in DK-18 S8-c"
        )
    keys = {(e.symbol, e.entry_date) for e in entries}
    out: dict[tuple[str, str], SignalPath] = {}
    excluded_incomplete = 0
    for symbol, entry_date in sorted(keys):
        d = datetime.strptime(entry_date, "%Y%m%d").date()
        # start well before entry_date (to land at least one PRIOR completed session as the entry
        # reference, across weekends/holidays), end well past the forward horizon. The look-ahead
        # basis is enforced inside _forward_window_after.
        start = (d - timedelta(days=_CAL_DAYS_PER_TRADING_DAY * 3)).strftime("%Y%m%d")
        end = (d + timedelta(days=_CAL_DAYS_PER_TRADING_DAY * (forward_days + 2))).strftime("%Y%m%d")
        try:
            bars = (
                tuple(history_provider(start, end, symbol))
                if history_provider is not None
                else fetch_ohlcv_history(start, end, symbol, fetch_fn=fetch_fn)
            )
        except Exception as exc:  # fail-soft per symbol (one bad fetch must not kill the run)
            log.warning("history fetch failed for %s [%s..%s]: %s", symbol, start, end, exc)
            continue
        # 완성 게이트: forward_days개의 forward 봉이 전부 존재하고 마지막 forward 세션이 마감됐을
        # 때만 평가 가능(동일 윈도우 규칙: entry_date 포함 이후 [:forward_days]). 부족(미경과/정지)
        # 또는 마지막 세션 미마감(오늘 partial 봉) → 제외+카운트(라벨이 실행 시각의 함수가 되는
        # premature VERTICAL 차단).
        fwd_dates = [b.date for b in bars if b.date >= entry_date][:forward_days]
        if len(fwd_dates) < forward_days or not forward_session_complete(
            fwd_dates[-1], now_iso, market
        ):
            excluded_incomplete += 1
            continue
        win = _forward_window_after(bars, entry_date, forward_days, entry_basis=entry_basis)
        if win is None:
            continue
        entry_ref, highs, lows, closes, opens, turnover = win
        out[(symbol, entry_date)] = SignalPath(
            entry_price=entry_ref, highs=highs, lows=lows, closes=closes,
            label=f"{symbol}@{entry_date}",
            opens=opens,
            turnover_krw=turnover,
        )
    if excluded_incomplete:
        log.info(
            "build_signal_paths: %d signal(s) excluded — forward horizon not yet complete "
            "(forward_days=%d, now=%s)", excluded_incomplete, forward_days, now_iso,
        )
    if stats is not None:
        stats["excluded_incomplete"] = excluded_incomplete
    return out


def compute_rank_ic(
    key_meta: dict[tuple[str, str], CandidateEntry],
    signal_net: dict[tuple[str, str], float],
) -> tuple[list[tuple[str, float]], float | None, float | None]:
    """Cross-sectional rank-IC of candidate RANK vs forward net return, per entry_date, + ICIR.

    For each entry_date with >= 2 signals, IC = ``spearman_ic(-rank, net_return)`` — the NEGATED rank
    so that a "better" (numerically lower) rank rank-correlates POSITIVELY with a higher net return
    (a positive IC = the ranking has forward information). Dates with a degenerate cross-section
    (all-equal rank or all-equal net → spearman None) are skipped honestly. ICIR = ``icir`` over the
    per-date ICs (None if < 2 dated ICs). Returns (per_date_ic, icir, mean_ic).
    """
    by_date: dict[str, list[tuple[int, float]]] = {}
    for key, e in key_meta.items():
        by_date.setdefault(e.entry_date, []).append((e.rank, signal_net[key]))
    per_date: list[tuple[str, float]] = []
    for date in sorted(by_date):
        rows = by_date[date]
        if len(rows) < 2:
            continue
        neg_ranks = [-float(r) for r, _ in rows]
        nets = [n for _, n in rows]
        ic = spearman_ic(neg_ranks, nets)
        if ic is not None:
            per_date.append((date, ic))
    ic_vals = [ic for _, ic in per_date]
    ir = icir(ic_vals) if len(ic_vals) >= 2 else None
    mean_ic = (math.fsum(ic_vals) / len(ic_vals)) if ic_vals else None
    return per_date, ir, mean_ic


def purged_pbo_splits(
    row_dates: Sequence[str],
    *,
    n_partitions: int,
    forward_days: int,
    embargo_sessions: int = 1,
) -> list[tuple[list[int], list[int]]]:
    """Purged + embargoed CPCV splits over the TxN matrix rows, by TRADING SESSION (Codex MAJOR).

    The matrix rows are time-ordered (entry_date, symbol) signals; a single trading DAY can carry
    many rows (one per candidate). A forward label spans ``forward_days`` SESSIONS, NOT
    ``forward_days`` rows — so purging on row distance under-purges on multi-symbol days (Codex). We
    therefore (1) split the ROWS into ``n_partitions`` contiguous CSCV blocks (so block sizes stay
    balanced regardless of how many names trade per day), then (2) PURGE/EMBARGO by SESSION:

      - purge: drop a train row whose label window [s, s+fd-1] OVERLAPS any test session's own
        label window [ts, ts+fd-1] — the bidirectional condition ``s <= ts+(fd-1) and ts <= s+(fd-1)``.
        This catches a train session BEFORE a test session (train label reaching into the test) AND
        a train session AFTER a test session but inside the test's forward window (also leakage).
        ``forward_days - 1`` because a ``forward_days``-bar label occupies sessions [s, s+fd-1]
        inclusive — an index span of fd-1 (Codex MINOR off-by-one).
      - embargo: drop train rows within ``embargo_sessions`` sessions AFTER each maximal contiguous
        run of test sessions (not only after the single latest test session).

    ``row_dates[i]`` = the entry_date (YYYYMMDD) of matrix row i, ascending. Returns explicit
    (train_idx, test_idx) row-index splits the purged PBO consumes. Pure (string/index math only).
    """
    if not isinstance(n_partitions, int) or n_partitions < 2 or n_partitions % 2 != 0:
        raise ValueError(f"n_partitions must be an even int >= 2, got {n_partitions!r}")
    t = len(row_dates)
    if t < n_partitions:
        raise ValueError(f"need >= n_partitions={n_partitions} rows, got {t}")
    if not isinstance(forward_days, int) or forward_days < 1:
        raise ValueError(f"forward_days must be int >= 1, got {forward_days!r}")
    if not isinstance(embargo_sessions, int) or embargo_sessions < 0:
        raise ValueError(f"embargo_sessions must be int >= 0, got {embargo_sessions!r}")

    # Map each distinct entry_date to a contiguous SESSION ordinal (0,1,2,…) in time order.
    distinct_dates = sorted(set(row_dates))
    session_of_date = {d: i for i, d in enumerate(distinct_dates)}
    row_session = [session_of_date[d] for d in row_dates]

    # Plain CSCV block boundaries over ROWS (balanced blocks); the tail (t mod S rows past the last
    # block boundary) is naturally excluded since blocks cover [0, block*n_partitions).
    block = t // n_partitions
    half = n_partitions // 2
    label_span = forward_days - 1  # a forward_days-session label spans an index distance of fd-1

    splits: list[tuple[list[int], list[int]]] = []
    for test_blocks in itertools.combinations(range(n_partitions), half):
        test_block_set = set(test_blocks)
        test_idx: list[int] = []
        train_idx_raw: list[int] = []
        for b in range(n_partitions):
            rows_b = range(b * block, (b + 1) * block)
            (test_idx if b in test_block_set else train_idx_raw).extend(rows_b)

        test_sessions = {row_session[i] for i in test_idx}
        if not test_sessions:
            splits.append((sorted(train_idx_raw), sorted(test_idx)))
            continue
        # Embargo AFTER EACH maximal contiguous run of test sessions (not just after the global max
        # test session), so train sessions sandwiched between scattered test runs are also gapped.
        embargoed_sessions: set[int] = set()
        if embargo_sessions > 0:
            sorted_ts = sorted(test_sessions)
            prev = sorted_ts[0]
            for ses in sorted_ts[1:]:
                if ses == prev + 1:
                    prev = ses
                    continue
                embargoed_sessions.update(range(prev + 1, prev + 1 + embargo_sessions))
                prev = ses
            embargoed_sessions.update(range(prev + 1, prev + 1 + embargo_sessions))
        train_idx: list[int] = []
        for i in train_idx_raw:
            s = row_session[i]
            # purge: train label window [s, s+label_span] OVERLAPS any test session's label window
            # [ts, ts+label_span] -> bidirectional interval overlap (s <= ts+span AND ts <= s+span).
            # The earlier one-directional form (ts-span <= s <= ts) missed a train session AFTER a
            # test session but still inside that test session's forward label window = leakage.
            if any((s <= ts + label_span) and (ts <= s + label_span) for ts in test_sessions):
                continue
            if embargo_sessions > 0 and s in embargoed_sessions:
                continue
            train_idx.append(i)
        splits.append((sorted(train_idx), sorted(test_idx)))
    return splits


def compute_purged_pbo(
    matrix: Sequence[Sequence[float]],
    splits: Sequence[tuple[Sequence[int], Sequence[int]]],
) -> dict | None:
    """Leak-safe PBO over EXPLICIT purged/embargoed splits (consumes ``purged_pbo_splits``).

    Same CSCV logit statistic as ``trade.shared.quant.overfitting.probability_backtest_overfitting``
    (rank the IS-best config among the FULL N-config OS population, λ = logit of its OS
    rank-fraction, PBO = fraction with λ<=0), but over the SUPPLIED purged splits instead of plain
    contiguous blocks — so train labels overlapping the test window are already removed (no
    look-ahead leak into IS Sharpe). A split whose purged train set can't pick an IS-best (all None
    Sharpe) or whose OS population has any None Sharpe is skipped honestly (counted, not ranked
    against a reduced population — same posture as the canonical PBO). Returns a dict (pbo,
    n_combinations, n_skipped, logit_mean) or None if every split was skipped. Pure.
    """
    rows = [list(r) for r in matrix]
    n_configs = len(rows[0]) if rows else 0
    if n_configs < 2:
        raise ValueError(f"need >= 2 configs (columns), got {n_configs}")

    def _col(idxs: Sequence[int], cfg: int) -> list[float]:
        return [rows[i][cfg] for i in idxs]

    n_overfit = n_scored = n_skipped = 0
    logits: list[float] = []
    for train_idx, test_idx in splits:
        if not train_idx or not test_idx:
            n_skipped += 1
            continue
        is_sharpes = [sample_sharpe(_col(train_idx, c)) for c in range(n_configs)]
        best_cfg = None
        best_val = -math.inf
        for c, s in enumerate(is_sharpes):
            if s is not None and s > best_val:
                best_val, best_cfg = s, c
        if best_cfg is None:
            n_skipped += 1
            continue
        os_sharpes = [sample_sharpe(_col(test_idx, c)) for c in range(n_configs)]
        if any(s is None for s in os_sharpes):
            n_skipped += 1
            continue
        best_os = os_sharpes[best_cfg]
        rank = sum(1 for s in os_sharpes if s < best_os)
        omega = (rank + 1) / (n_configs + 1)
        omega = min(max(omega, 1e-12), 1.0 - 1e-12)
        lam = math.log(omega / (1.0 - omega))
        logits.append(lam)
        if lam <= 0.0:
            n_overfit += 1
        n_scored += 1

    if n_scored == 0:
        return {"pbo": None, "n_combinations": 0, "n_skipped": n_skipped, "logit_mean": None}
    return {
        "pbo": n_overfit / n_scored,
        "n_combinations": n_scored,
        "n_skipped": n_skipped,
        "logit_mean": math.fsum(logits) / len(logits),
    }


def run_overfitting_analysis(
    entries: Sequence[CandidateEntry],
    configs: Sequence[StrategyConfig],
    paths: dict[tuple[str, str], SignalPath],
    *,
    forward_days: int = _DEFAULT_FORWARD_DAYS,
    upper_pct: float = _DEFAULT_UPPER_PCT,
    lower_pct: float = _DEFAULT_LOWER_PCT,
    label: str = "KR_backtest_overfitting",
    n_partitions: int | None = None,
    excluded_incomplete_count: int = 0,
    vparams: VerdictParams | None = None,
) -> OverfittingReport:
    """Per-config Sharpe + DSR(best) + PBO over ONE TxN per-period return matrix (single basis).

    PERIOD = TRADING SESSION (audit 2026-06-10 M5). Signals sharing an entry_date are SIMULTANEOUS
    positions, not sequential periods — counting T (symbol, entry_date) rows as iid per-period
    observations both (a) inflates DSR's n_obs (the z grows with √(n-1)) and (b) ignores the
    cross-sectional correlation of same-day names (shared market regime). So each config's return
    series is the per-SESSION portfolio P&L: the SUM of that session's selected per-trade nets
    (equal-weight units), 0.0 on a session where the config selected nothing. T = distinct entry
    sessions. Residual adjacent-session label overlap (forward_days > 1) still correlates periods —
    n_obs stays an UPPER bound on the effective sample (see caveat); purged PBO removes that
    leakage explicitly on its axis.

    TxN ALIGNMENT (single consistent basis for Sharpe, DSR, and PBO):
      - rows = distinct entry SESSIONS (time-ordered);
      - columns = configs;
      - matrix[t][c] = config c's session-t portfolio net (sum of selected nets that session).
    The headline per-config Sharpe AND the DSR use this SAME padded per-session column — mixing
    bases (padded PBO vs unpadded Sharpe) would compare two different experiments and violate
    DSR's same-basis assumption. A config that trades rarely genuinely shows a lower per-session
    Sharpe (more flat sessions) — the honest property DSR/PBO expose. Descriptive trade stats
    (``n_signals``/``avg_net_return_pct``/``win_rate``) remain over SELECTED signals (per-TRADE).

    COST (audit 2026-06-10 M7): each signal's net is re-based from the flat ``DEFAULT_KR_COST``
    round trip to the SIZE-AWARE per-name cost ``VerdictParams.round_trip_for(turnover)`` (the same
    single source the verdict paths use — 원칙 D). Unknown turnover → the conservative thin floor
    (counted in ``cost_flat_fallback_count``), never an optimistic flat assumption.

    DSR deflation: ``n_trials = len(configs)`` — the FULL searched set, not just the valued
    (non-degenerate) ones; selecting trials after seeing which produced a Sharpe would
    under-deflate (mirrors the multi-horizon N·H convention).

    PBO needs an even partition count S with T>=S; if not supplied, S = the largest even number <= T
    capped at 16. If T<2 (can't even split) PBO is None (reported, not crashed).
    """
    barriers = Barriers(upper_pct=upper_pct, lower_pct=lower_pct, max_bars=forward_days)

    # map each path key → the candidate rank/tags that produced it (first occurrence wins; same
    # forward regardless). Used to decide per-config selection on the SAME signal.
    key_meta: dict[tuple[str, str], CandidateEntry] = {}
    dup_dropped = 0
    for e in entries:
        key = (e.symbol, e.entry_date)
        if key in paths:
            if key in key_meta:
                dup_dropped += 1  # 같은 (symbol, entry_date) 중복행 — first-wins(나중 행 rank/tags 드랍)
            else:
                key_meta[key] = e
    if dup_dropped:
        log.warning(
            "duplicate (symbol, entry_date) rows dropped first-wins: %d — 같은 날 후보파일을 "
            "중복 전달했는지 확인(나중 파일의 rank/tags는 측정에 안 들어감)", dup_dropped,
        )

    # Rows are ordered by TIME (entry_date) first, then symbol. CSCV splits the matrix into
    # CONTIGUOUS submatrices, so rows must be time-ordered observations — otherwise (e.g. sorting
    # by symbol) a contiguous block clusters one symbol and a config that only trades that symbol
    # is all-zero in every other block → degenerate Sharpes everywhere (Codex CSCV contract).
    row_keys = sorted(key_meta, key=lambda k: (k[1], k[0]))  # (entry_date, symbol)
    n_signal_rows = len(row_keys)
    sessions = sorted({k[1] for k in row_keys})  # distinct entry sessions = the PERIODS
    session_idx = {d: i for i, d in enumerate(sessions)}
    t = len(sessions)

    # Each signal's NET return is computed ONCE (single-signal run_backtest = the single source of
    # truth for the gross→net shape). The flat-cost net is then RE-BASED to the size-aware per-name
    # cost (M7): net = gross - cost is linear in cost, so net_size = net_flat + flat - size_aware,
    # exactly. Unknown turnover → conservative thin floor via round_trip_for(None) (counted).
    # A non-evaluable forward → 0.0 (flat — not a loss, §G).
    vparams = vparams or VerdictParams()
    flat_cost_pct = DEFAULT_KR_COST.round_trip_pct()
    cost_flat_fallback_count = 0
    signal_net: dict[tuple[str, str], float] = {}
    signal_exit: dict[tuple[str, str], str] = {}   # per_signal 표시용 배리어 라벨(upper/lower/vertical/none)
    evaluable_keys: set[tuple[str, str]] = set()
    for key in row_keys:
        summ = run_backtest([paths[key]], barriers, DEFAULT_KR_COST)
        signal_exit[key] = next((lb for lb, c in summ.label_counts.items() if c), "none")
        if not summ.n_evaluable:
            signal_net[key] = 0.0  # 세션 컬럼 padding용(flat) — descriptive 통계엔 제외(아래)
            continue
        evaluable_keys.add(key)
        turnover = paths[key].turnover_krw
        if turnover is None or not (math.isfinite(turnover) and turnover > 0):
            cost_flat_fallback_count += 1
        size_cost_pct = vparams.round_trip_for(turnover)
        # 롱 현물의 손실 하한 = -100%(전액). dust-turnover prior가 sqrt-impact 비용을 폭발시켜
        # 불가능한 sub-(-100)% 수익률을 만들면 Sharpe 분산이 오염된다(deep-review MINOR) —
        # 비용은 보수 방향이므로 -100 클램프만(낙관 방향 변경 없음).
        signal_net[key] = max(
            -100.0, summ.total_net_return_pct + flat_cost_pct - size_cost_pct
        )

    # per-config padded per-SESSION column (the SINGLE basis for Sharpe/DSR/PBO) + selected trade
    # stats (descriptive only). Session value = sum of that session's selected per-trade nets.
    config_results: list[ConfigResult] = []
    config_returns: dict[str, list[float]] = {}
    for cfg in configs:
        col = [0.0] * t
        sel_nets: list[float] = []
        n_selected = 0
        for key in row_keys:
            e = key_meta[key]
            if cfg.selects({"engine_votes": list(e.tags)}, e.rank):
                col[session_idx[key[1]]] += signal_net[key]
                # descriptive 통계(avg/win_rate)는 평가가능 신호만 — NONE forward를 0.0 '거래'로
                # 세면 flat 거래 날조(deep-review MINOR). 컬럼 padding(0.0)은 M5 설계 그대로.
                if key in evaluable_keys:
                    sel_nets.append(signal_net[key])
                n_selected += 1
        config_returns[cfg.name] = col
        # Sharpe over the PADDED per-session column (same basis as PBO/DSR).
        sharpe = sample_sharpe(col)
        # Descriptive per-TRADE stats over selected signals only (NOT the per-session basis).
        avg = (math.fsum(sel_nets) / len(sel_nets)) if sel_nets else None
        win_rate = (sum(1 for v in sel_nets if v > 0.0) / len(sel_nets)) if sel_nets else None
        config_results.append(
            ConfigResult(
                name=cfg.name, n_signals=n_selected, sharpe=sharpe,
                avg_net_return_pct=avg, win_rate=win_rate,
            )
        )

    # Best config by Sharpe (None Sharpes excluded).
    valued = [(r.name, r.sharpe) for r in config_results if r.sharpe is not None]
    best_name: str | None = None
    best_sharpe: float | None = None
    if valued:
        best_name, best_sharpe = max(valued, key=lambda kv: kv[1])

    # Trial-Sharpe variance across configs (the deflation input). Need >=2 valued configs.
    sharpe_var: float | None = None
    if len(valued) >= 2:
        sharpe_var = statistics.variance([s for _, s in valued])  # ddof=1

    # DSR of the best config over its PADDED per-session column (same basis as its headline
    # Sharpe). n_trials = the FULL searched config set (M5/MINOR-2: valued-only counting would
    # condition the trial count on observed results = under-deflation).
    n_trials = len(configs)
    dsr: float | None = None
    emax: float | None = None
    dsr_sig = False
    if best_name is not None and best_sharpe is not None and sharpe_var is not None:
        best_col = config_returns[best_name]
        n_obs_best = len(best_col)  # = t sessions
        if n_obs_best >= 4:
            try:
                skew, kurt = sample_skew_kurt(best_col)
                emax = expected_max_sharpe(n_trials, sharpe_var)
                dsr = deflated_sharpe_ratio(
                    best_sharpe, n_obs=n_obs_best, skew=skew, kurt=kurt,
                    n_trials=n_trials, sharpe_variance=sharpe_var,
                )
                dsr_sig = dsr is not None and dsr > 0.95
            except ValueError as exc:
                log.warning("DSR not computable: %s", exc)

    # PBO over the TxN matrix. Need an even S with T>=S. Two flavors:
    #   - pbo_dict       = canonical CSCV (plain contiguous blocks; LEAKS when labels span sessions).
    #   - purged_pbo_dict = leak-safe: same logit statistic over purged/embargoed splits (train rows
    #     whose forward label overlaps the test window are removed). When forward_days > 1 the purged
    #     PBO is the honest one (Codex CRITICAL: the purged primitive must drive a reported number).
    pbo_dict: dict | None = None
    purged_pbo_dict: dict | None = None
    if t >= 2 and len(configs) >= 2:
        if n_partitions is None:
            s = min(16, t - (t % 2))  # largest even <= T, capped at 16
        else:
            s = n_partitions
        if s >= 2 and t >= s and s % 2 == 0:
            matrix = [[config_returns[c.name][i] for c in configs] for i in range(t)]
            try:
                pbo_res = probability_backtest_overfitting(matrix, n_partitions=s)
                pbo_dict = pbo_res.to_dict()
            except ValueError as exc:
                log.warning("PBO not computable: %s", exc)
            try:
                # rows ARE sessions now (one per matrix row, time-ordered) — the purge window
                # still spans forward_days-1 sessions of label overlap on each side.
                splits = purged_pbo_splits(
                    sessions, n_partitions=s, forward_days=forward_days, embargo_sessions=1
                )
                purged_pbo_dict = compute_purged_pbo(matrix, splits)
            except ValueError as exc:
                log.warning("purged PBO not computable: %s", exc)
        else:
            log.warning("PBO skipped: T=%d too small for an even partition", t)

    # Rank-IC of candidate rank vs forward net return (cross-sectional, per entry_date) + ICIR.
    rank_ic_per_date, rank_icir_val, rank_ic_mean = compute_rank_ic(key_meta, signal_net)

    return OverfittingReport(
        label=label,
        n_configs=len(configs),
        n_obs=t,
        n_signal_rows=n_signal_rows,
        cost_flat_fallback_count=cost_flat_fallback_count,
        excluded_incomplete_count=excluded_incomplete_count,
        forward_days=forward_days,
        configs=tuple(config_results),
        best_config=best_name,
        best_sharpe=best_sharpe,
        sharpe_variance=sharpe_var,
        expected_max_sharpe=emax,
        deflated_sharpe_ratio=dsr,
        dsr_significant=dsr_sig,
        pbo=pbo_dict,
        purged_pbo=purged_pbo_dict,
        rank_ic_per_date=tuple(rank_ic_per_date),
        rank_icir=rank_icir_val,
        rank_ic_mean=rank_ic_mean,
        caveat=_SMALL_T_CAVEAT,
        candidate_dates=tuple(sorted({e.entry_date for e in entries})),
        per_signal=tuple(
            {"symbol": k[0], "entry_date": k[1], "rank": key_meta[k].rank,
             "tags": sorted(key_meta[k].tags),
             "net_return_pct": round(signal_net[k], 3) if k in evaluable_keys else None,
             "exit": signal_exit.get(k)}
            for k in row_keys),
    )


# ─────────────────────────────────────────────────────────────────────────────
# Multi-horizon edge measurement (additive/opt-in — V3-EXCELLENCE)
# ─────────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class HorizonConfigStat:
    """One config's per-period stats at ONE horizon (a single cell of the NxH grid)."""

    horizon: int
    config_name: str
    n_signals: int                    # SELECTED signals (per-trade count)
    sharpe: float | None              # per-PERIOD Sharpe over the padded column (None if degenerate)
    avg_net_return_pct: float | None  # mean net % over SELECTED trades (descriptive, per-trade)
    win_rate: float | None

    def to_dict(self) -> dict:
        return {
            "horizon": self.horizon,
            "config_name": self.config_name,
            "n_signals": self.n_signals,
            "sharpe": self.sharpe,
            "avg_net_return_pct": self.avg_net_return_pct,
            "win_rate": self.win_rate,
        }


@dataclass(frozen=True)
class HorizonDsr:
    """Per-horizon best-config DSR: at horizon ``h``, the best of N configs deflated by N trials.

    This is the WITHIN-HORIZON statistic — it does NOT account for the fact that we also searched
    ACROSS horizons (that is the global ``best_of_grid_dsr`` below). Reported per horizon so the
    deflation at each horizon is honest and transparent.
    """

    horizon: int
    n_obs: int
    best_config: str | None
    best_sharpe: float | None
    n_trials: int                     # = FULL config count N (within-horizon; never valued-only —
    #                                   deep-review 2026-06-10: valued-only conditions the trial
    #                                   count on observed results = under-deflation)
    expected_max_sharpe: float | None
    deflated_sharpe_ratio: float | None
    dsr_significant: bool             # within-horizon DSR > 0.95 (NOT cross-horizon corrected)

    def to_dict(self) -> dict:
        return {
            "horizon": self.horizon,
            "n_obs": self.n_obs,
            "best_config": self.best_config,
            "best_sharpe": self.best_sharpe,
            "n_trials": self.n_trials,
            "expected_max_sharpe": self.expected_max_sharpe,
            "deflated_sharpe_ratio": self.deflated_sharpe_ratio,
            "dsr_significant": self.dsr_significant,
        }


@dataclass(frozen=True)
class ConfigBestHorizon:
    """A config's optimal holding period among the tested horizons (its strongest positive edge).

    ``best_horizon``/``best_sharpe`` = the horizon maximizing this config's per-period Sharpe (only
    POSITIVE Sharpes considered — a config with no positive-Sharpe horizon has no "optimal hold").
    ``determined`` is True ONLY for the config that OWNS the GLOBAL best cell — the single (config,
    horizon) the N·H DSR actually certified — and only for that certified horizon. The global DSR
    certifies ONE cell, NOT every config's own best horizon, so a NON-winner's positive horizon is
    reported (``per_horizon_sharpe``) but ``determined=False`` (it may be a noise-max). Everything is
    ``determined=False`` under small T or a non-significant global DSR — we never pick a noise-max (§G).
    """

    config_name: str
    best_horizon: int | None
    best_sharpe: float | None
    per_horizon_sharpe: tuple[tuple[int, float | None], ...]  # (horizon, sharpe) all horizons
    determined: bool
    reason: str

    def to_dict(self) -> dict:
        return {
            "config_name": self.config_name,
            "best_horizon": self.best_horizon,
            "best_sharpe": self.best_sharpe,
            "per_horizon_sharpe": [[h, s] for h, s in self.per_horizon_sharpe],
            "determined": self.determined,
            "reason": self.reason,
        }


@dataclass(frozen=True)
class MultiHorizonReport:
    """Per-config edge across horizons + the honest N·H-deflated global significance.

    The global best is the single best (config, horizon) CELL of the whole NxH grid, deflated by
    ``global_n_trials = N·H`` (NOT N) with the trial-Sharpe variance taken over the VALUED (non-
    degenerate) N·H cells — so the multiple-testing cost of searching BOTH dimensions (which config,
    which horizon) is paid in full. Understating it (deflating by only N, or by H, or pooling variance
    within one horizon) would manufacture false significance — the exact overfitting this subsystem
    guards against. Degenerate all-flat columns have an UNDEFINED Sharpe and so cannot enter the
    variance (including them as 0 would fabricate a value); they are still counted in ``n_trials``,
    which keeps the benchmark conservative (higher/harder), never lower.
    """

    label: str
    n_obs: int                              # T = distinct entry SESSIONS (same basis as run_overfitting_analysis; M5)
    n_configs: int
    horizons: tuple[int, ...]
    grid: tuple[HorizonConfigStat, ...]     # every (config, horizon) cell's per-period stats
    per_horizon_dsr: tuple[HorizonDsr, ...]  # within-horizon best-of-N DSR, one per horizon
    config_best_horizons: tuple[ConfigBestHorizon, ...]
    # GLOBAL best cell over the full NxH grid, deflated by N·H trials (the honest cross-horizon test).
    global_best_config: str | None
    global_best_horizon: int | None
    global_best_sharpe: float | None
    global_n_trials: int                    # = N·H (configs x horizons) — the FULL search space
    global_sharpe_variance: float | None    # variance over the VALUED (non-degenerate) N·H Sharpes
    global_expected_max_sharpe: float | None
    global_deflated_sharpe_ratio: float | None
    global_dsr_significant: bool            # best-of-(N·H) DSR > 0.95 (cross-horizon corrected)
    caveat: str
    # Transparency parity with OverfittingReport (deep-review 2026-06-10 MINOR — '동형 적용' 계약):
    # M7 thin-floor fallback uses + upstream forward-incomplete exclusions, surfaced here too.
    cost_flat_fallback_count: int = 0
    excluded_incomplete_count: int = 0

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "n_obs": self.n_obs,
            "n_configs": self.n_configs,
            "cost_flat_fallback_count": self.cost_flat_fallback_count,
            "excluded_incomplete_count": self.excluded_incomplete_count,
            "horizons": list(self.horizons),
            "grid": [g.to_dict() for g in self.grid],
            "per_horizon_dsr": [d.to_dict() for d in self.per_horizon_dsr],
            "config_best_horizons": [c.to_dict() for c in self.config_best_horizons],
            "global_best_config": self.global_best_config,
            "global_best_horizon": self.global_best_horizon,
            "global_best_sharpe": self.global_best_sharpe,
            "global_n_trials": self.global_n_trials,
            "global_sharpe_variance": self.global_sharpe_variance,
            "global_expected_max_sharpe": self.global_expected_max_sharpe,
            "global_deflated_sharpe_ratio": self.global_deflated_sharpe_ratio,
            "global_dsr_significant": self.global_dsr_significant,
            "caveat": self.caveat,
        }


_MULTI_HORIZON_CAVEAT = (
    "MULTI-HORIZON MEASUREMENT (evidence, never an auto-applied weight — V3 ⑤): the global DSR is "
    "deflated by N·H trials (configs x horizons), so the cross-horizon search is paid for in full; a "
    "per-horizon DSR is deflated by N only and is NOT cross-horizon corrected. With few accumulated "
    "trading days T is tiny → per-horizon/global DSR are COMPUTED but statistically uninformative; "
    "'best horizon' stays UNDETERMINED rather than picking a noise-max. Do NOT change a holding "
    "period on an early reading (§G). " + _SMALL_T_CAVEAT
)


def run_multi_horizon_analysis(
    entries: Sequence[CandidateEntry],
    configs: Sequence[StrategyConfig],
    paths: dict[tuple[str, str], SignalPath],
    *,
    horizons: Sequence[int] = _DEFAULT_HORIZONS,
    upper_pct: float = _DEFAULT_UPPER_PCT,
    lower_pct: float = _DEFAULT_LOWER_PCT,
    label: str = "KR_multi_horizon",
    excluded_incomplete_count: int = 0,
    vparams: VerdictParams | None = None,
) -> MultiHorizonReport:
    """Per-config forward edge at EACH horizon + the N·H-deflated global "optimal holding period".

    ``paths`` are fetched ONCE to the MAX horizon (the caller builds them with
    ``forward_days = max(horizons)`` so every horizon's bars are available); each horizon re-labels a
    TRUNCATION of the same path (``net_by_horizon`` → ``label_signal_multi_horizon``), never a
    re-fetch. The look-ahead gate is unchanged: a shorter horizon uses STRICTLY LESS future data.

    For each horizon ``h`` we build the SAME padded TxN per-SESSION matrix as
    ``run_overfitting_analysis`` (rows = distinct entry sessions, cols = configs, cell = the sum of
    that session's selected nets at horizon ``h``, 0.0 when nothing selected — M5: same-day signals
    are simultaneous positions, not periods; costs are size-aware re-based — M7) and compute each
    config's per-session Sharpe. Then:

      - **per-horizon DSR** (``per_horizon_dsr``): at horizon ``h``, the best of N configs deflated by
        ``n_trials = N`` (the within-horizon trials). Honest WITHIN a horizon, but it does NOT know we
        also searched across horizons.
      - **global DSR** (the headline ``global_*`` fields): the single best (config, horizon) CELL of
        the whole NxH grid, deflated by ``global_n_trials = N·H`` with the trial-Sharpe variance taken
        over the VALUED (non-degenerate) N·H cells. THIS is the cross-horizon-search-corrected
        significance — testing N configs x H horizons is N·H trials, not N. Deflating by less would
        manufacture significance.
      - **per-config best horizon** (``config_best_horizons``): the horizon maximizing each config's
        per-period Sharpe (positive only) = its optimal holding period. ``determined=True`` is granted
        ONLY to the config that OWNS the global best cell (the one the N·H DSR actually certified), and
        only for its certified horizon — the global DSR certifies ONE cell, not every config's own
        best horizon, so a non-winner's positive horizon is reported but NOT certified (it may be a
        noise-max). Everything is UNDETERMINED under small-T or a non-significant global DSR (§G).

    DEFAULT BEHAVIOR UNCHANGED: this is a SIBLING of ``run_overfitting_analysis`` — single-horizon
    callers are untouched. ``run_overfitting_analysis`` with ``forward_days = h`` and this function's
    horizon-``h`` column produce the SAME per-config Sharpe (same matrix, same labeling). Raises via
    ``validate_horizons`` on a malformed/empty horizon set.
    """
    hs = validate_horizons(horizons)
    barriers_template = Barriers(upper_pct=upper_pct, lower_pct=lower_pct, max_bars=max(hs))

    # Same row/selection basis as run_overfitting_analysis (time-ordered (entry_date, symbol) rows).
    key_meta: dict[tuple[str, str], CandidateEntry] = {}
    dup_dropped = 0
    for e in entries:
        key = (e.symbol, e.entry_date)
        if key in paths:
            if key in key_meta:
                dup_dropped += 1  # 같은 (symbol, entry_date) 중복행 — first-wins(나중 행 rank/tags 드랍)
            else:
                key_meta[key] = e
    if dup_dropped:
        log.warning(
            "duplicate (symbol, entry_date) rows dropped first-wins: %d — 같은 날 후보파일을 "
            "중복 전달했는지 확인(나중 파일의 rank/tags는 측정에 안 들어감)", dup_dropped,
        )
    row_keys = sorted(key_meta, key=lambda k: (k[1], k[0]))  # (entry_date, symbol)
    sessions = sorted({k[1] for k in row_keys})  # distinct entry sessions = the PERIODS (M5)
    session_idx = {d: i for i, d in enumerate(sessions)}
    t = len(sessions)

    # Each signal's net at EVERY horizon, computed ONCE per signal (one truncation set per path).
    # signal_net_h[key][h] = the net % at horizon h (0.0 if that horizon is non-evaluable = flat).
    # Net is RE-BASED from flat to the size-aware per-name cost (M7), same as the single-horizon
    # runner: net = gross - cost is linear, so net_size = net_flat + flat - size_aware, exactly.
    vparams = vparams or VerdictParams()
    flat_cost_pct = DEFAULT_KR_COST.round_trip_pct()
    cost_flat_fallback_count = 0
    signal_net_h: dict[tuple[str, str], dict[int, float]] = {}
    evaluable_h: dict[tuple[str, str], dict[int, bool]] = {}
    for key in row_keys:
        nets = net_by_horizon(paths[key], barriers_template, hs, DEFAULT_KR_COST)
        turnover = paths[key].turnover_krw
        if turnover is None or not (math.isfinite(turnover) and turnover > 0):
            cost_flat_fallback_count += 1  # M7 동형 표면화(단일-호라이즌 runner와 같은 조건)
        size_cost_pct = vparams.round_trip_for(turnover)
        # -100 클램프 = 단일-호라이즌과 동형(롱 손실 하한; dust-turnover 비용 폭발의 불가능
        # 수익률 차단 — 비용은 보수 방향이라 클램프만).
        signal_net_h[key] = {
            h: max(-100.0, nets[h].net_return_pct + flat_cost_pct - size_cost_pct)
            if nets[h].evaluable else 0.0
            for h in hs
        }
        evaluable_h[key] = {h: nets[h].evaluable for h in hs}

    # Build per-horizon padded per-SESSION columns + per-config stats (the NxH grid). Session
    # value = sum of that session's selected per-trade nets (per-day portfolio P&L; M5 — rows
    # sharing a day are simultaneous positions, not periods).
    grid: list[HorizonConfigStat] = []
    # sharpe_by[h][config_name] = per-session Sharpe (None if degenerate) — for DSR + best-horizon.
    sharpe_by: dict[int, dict[str, float | None]] = {h: {} for h in hs}
    col_by: dict[int, dict[str, list[float]]] = {h: {} for h in hs}
    for h in hs:
        for cfg in configs:
            col = [0.0] * t
            sel_nets: list[float] = []
            n_selected = 0
            for key in row_keys:
                e = key_meta[key]
                if cfg.selects({"engine_votes": list(e.tags)}, e.rank):
                    col[session_idx[key[1]]] += signal_net_h[key][h]
                    if evaluable_h[key][h]:  # NONE forward는 descriptive에서 제외(단일과 동형)
                        sel_nets.append(signal_net_h[key][h])
                    n_selected += 1
            col_by[h][cfg.name] = col
            sharpe = sample_sharpe(col)
            sharpe_by[h][cfg.name] = sharpe
            avg = (math.fsum(sel_nets) / len(sel_nets)) if sel_nets else None
            win_rate = (sum(1 for v in sel_nets if v > 0.0) / len(sel_nets)) if sel_nets else None
            grid.append(
                HorizonConfigStat(
                    horizon=h, config_name=cfg.name, n_signals=n_selected, sharpe=sharpe,
                    avg_net_return_pct=avg, win_rate=win_rate,
                )
            )

    # ── Per-horizon DSR: best-of-N within each horizon, deflated by the FULL config count N —
    #    NOT the valued-only count (deep-review 2026-06-10 MAJOR: conditioning the trial count on
    #    observed results under-deflates = the single-horizon M5/MINOR-2 convention, mirrored). The
    #    trial-Sharpe variance is still over the VALUED Sharpes (degenerate columns have UNDEFINED
    #    Sharpe — including them as 0 would fabricate a value), same as the global N·H DSR. ──
    per_horizon_dsr: list[HorizonDsr] = []
    for h in hs:
        valued = [(name, s) for name, s in sharpe_by[h].items() if s is not None]
        best_name = best_sharpe = None
        emax = dsr = None
        dsr_sig = False
        if valued:
            best_name, best_sharpe = max(valued, key=lambda kv: kv[1])
        n_trials_h = len(configs)  # FULL searched set at this horizon (never valued-only)
        if best_name is not None and best_sharpe is not None and len(valued) >= 2:
            var_h = statistics.variance([s for _, s in valued])  # ddof=1
            best_col = col_by[h][best_name]
            if len(best_col) >= _MIN_OBS_FOR_BEST_HORIZON:
                try:
                    skew, kurt = sample_skew_kurt(best_col)
                    emax = expected_max_sharpe(n_trials_h, var_h)
                    dsr = deflated_sharpe_ratio(
                        best_sharpe, n_obs=len(best_col), skew=skew, kurt=kurt,
                        n_trials=n_trials_h, sharpe_variance=var_h,
                    )
                    dsr_sig = dsr is not None and dsr > 0.95
                except ValueError as exc:
                    log.warning("per-horizon DSR not computable (h=%d): %s", h, exc)
        per_horizon_dsr.append(
            HorizonDsr(
                horizon=h, n_obs=t, best_config=best_name, best_sharpe=best_sharpe,
                n_trials=n_trials_h, expected_max_sharpe=emax,
                deflated_sharpe_ratio=dsr, dsr_significant=dsr_sig,
            )
        )

    # ── GLOBAL best-of-(NxH) DSR. Deflated by N·H trials (the FULL searched grid). The trial-Sharpe
    #    variance is taken over the VALUED cells (non-degenerate Sharpes); degenerate all-flat columns
    #    have an UNDEFINED Sharpe (sample_sharpe → None), so they cannot contribute a dispersion value
    #    — including them as 0 would FABRICATE a Sharpe. This is conservative on BOTH axes vs an
    #    understatement: n_trials counts the full N·H (>= valued count) AND the variance excludes only
    #    undefined points → a HIGHER (harder) expected-max benchmark, never a lower one (no manufactured
    #    significance). Counting correlated/overlapping horizons as independent trials is likewise a
    #    conservative (over-deflating) bias, the safe direction for an anti-overfitting gate. ──
    all_cells = [(h, name, s) for h in hs for name, s in sharpe_by[h].items() if s is not None]
    global_n_trials = len(configs) * len(hs)  # the FULL searched grid (configs x horizons)
    g_best_cfg = g_best_h = None
    g_best_sharpe: float | None = None
    g_var: float | None = None
    g_emax: float | None = None
    g_dsr: float | None = None
    g_dsr_sig = False
    if all_cells:
        g_best_h, g_best_cfg, g_best_sharpe = max(all_cells, key=lambda c: c[2])
    if len(all_cells) >= 2 and g_best_cfg is not None and g_best_sharpe is not None:
        g_var = statistics.variance([s for _, _, s in all_cells])  # ddof=1 over VALUED N·H cells
        best_col = col_by[g_best_h][g_best_cfg]
        if len(best_col) >= _MIN_OBS_FOR_BEST_HORIZON:
            try:
                skew, kurt = sample_skew_kurt(best_col)
                # Deflate by N·H (the full configxhorizon search), NOT N — understating manufactures
                # false significance (the overfitting this guards against). global_n_trials = N·H.
                g_emax = expected_max_sharpe(global_n_trials, g_var)
                g_dsr = deflated_sharpe_ratio(
                    g_best_sharpe, n_obs=len(best_col), skew=skew, kurt=kurt,
                    n_trials=global_n_trials, sharpe_variance=g_var,
                )
                g_dsr_sig = g_dsr is not None and g_dsr > 0.95
            except ValueError as exc:
                log.warning("global multi-horizon DSR not computable: %s", exc)

    # ── Per-config best (optimal-hold) horizon. The global N·H DSR certifies ONE cell — the global
    #    best (config, horizon). It does NOT certify every OTHER config's best horizon: a non-winner's
    #    positive-Sharpe horizon could be a noise-max. So ``determined=True`` is granted ONLY to the
    #    config that OWNS the global best cell, and only its CERTIFIED horizon (the cell the DSR
    #    deflated). Every other config is measured but NOT individually significance-certified (Codex
    #    MAJOR — extending one cell's correction to all configs would silently bless noise-max picks).
    #    ``determined=False`` everywhere under small-T or a non-significant global DSR (§G). ──
    small_t = t < _MIN_OBS_FOR_BEST_HORIZON
    config_best: list[ConfigBestHorizon] = []
    for cfg in configs:
        per_h = tuple((h, sharpe_by[h][cfg.name]) for h in hs)
        positives = [(h, s) for h, s in per_h if s is not None and s > 0.0]
        if positives:
            bh, bs = max(positives, key=lambda kv: kv[1])
        else:
            bh = bs = None
        is_global_winner = g_dsr_sig and cfg.name == g_best_cfg
        if small_t:
            determined, reason = False, (
                f"UNDETERMINED: T={t} < {_MIN_OBS_FOR_BEST_HORIZON} obs — too few to support DSR"
            )
        elif not g_dsr_sig:
            determined, reason = False, (
                "UNDETERMINED: global best-of-(N·H) DSR not significant (cross-horizon search not "
                "paid for) — no horizon has selection-bias-corrected edge"
            )
        elif not is_global_winner:
            # The global DSR certified a DIFFERENT (config, horizon) cell; this config's own best
            # horizon is measured but NOT selection-bias-corrected for it specifically.
            determined, reason = False, (
                f"UNDETERMINED: measured best horizon={bh} (Sharpe "
                f"{'n/a' if bs is None else format(bs, '.4f')}), but the global N·H DSR certified "
                f"config {g_best_cfg!r}@h={g_best_h} — this config is not individually "
                "significance-certified (its best horizon may be a noise-max)"
            )
        elif bh is None or bh != g_best_h:
            # The global winner's CERTIFIED horizon is the global best cell's horizon (g_best_h). If
            # the config's own positive-Sharpe max differs from it, only the certified horizon counts.
            determined, reason = True, (
                f"best horizon = {g_best_h} (the global N·H DSR-certified holding period; "
                f"per-period Sharpe {g_best_sharpe:.4f})"
            )
            bh, bs = g_best_h, g_best_sharpe
        else:
            determined, reason = True, (
                f"best horizon = {bh} (per-period Sharpe {bs:.4f}); global N·H DSR-certified cell"
            )
        config_best.append(
            ConfigBestHorizon(
                config_name=cfg.name, best_horizon=bh if determined else None,
                best_sharpe=bs if determined else None,
                per_horizon_sharpe=per_h, determined=determined, reason=reason,
            )
        )

    return MultiHorizonReport(
        label=label,
        n_obs=t,
        n_configs=len(configs),
        horizons=hs,
        grid=tuple(grid),
        per_horizon_dsr=tuple(per_horizon_dsr),
        config_best_horizons=tuple(config_best),
        global_best_config=g_best_cfg,
        global_best_horizon=g_best_h,
        global_best_sharpe=g_best_sharpe,
        global_n_trials=global_n_trials,
        global_sharpe_variance=g_var,
        global_expected_max_sharpe=g_emax,
        global_deflated_sharpe_ratio=g_dsr,
        global_dsr_significant=g_dsr_sig,
        caveat=_MULTI_HORIZON_CAVEAT,
        cost_flat_fallback_count=cost_flat_fallback_count,
        excluded_incomplete_count=excluded_incomplete_count,
    )


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Strategy-comparison DSR + PBO overfitting analysis")
    p.add_argument("--candidates-file", required=True, nargs="+", help="accepted candidate JSON(s)")
    p.add_argument(
        "--bars-archive", required=True,
        help="로컬 봉 아카이브(SQLite) — forward 봉의 단일 소스. 오프라인이고, "
             "상장폐지 종목의 forward 경로도 끊기지 않는다(생존편향 제거).",
    )
    p.add_argument("--market", default="KR")
    p.add_argument("--forward-days", type=int, default=_DEFAULT_FORWARD_DAYS, help="forward 거래일 수")
    p.add_argument("--topk", type=int, default=_DEFAULT_TOPK, help="topk config의 K")
    p.add_argument(
        "--horizons", type=int, nargs="+", default=None,
        help="OPT-IN multi-horizon edge measurement: forward 거래일 horizons (e.g. 1 3 5 10). When "
        "set, ALSO emits the N·H-deflated multi-horizon report (paths fetched once to max horizon). "
        "Omit = single-horizon behavior unchanged.",
    )
    p.add_argument("--out", default=None, help="리포트 JSON 출력(atomic). 미지정=stdout")
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)

    # 봉 소스 = 로컬 아카이브 하나(DK-18 S8-c). 구 KRX MDC 분기는 삭제했다 — 쓰지 않을
    # 자격증명을 요구하는 분기를 남기면 "오프라인 경로"라는 말이 거짓이 된다.
    #
    # 아카이브 쪽이 나은 이유가 하나 더 있다: forward 경로는 **진입 이후** 봉을 본다. pykrx 는
    # 현재 상장 종목만 주므로 진입 후 상장폐지된 종목은 forward 봉을 못 받아 통째로 제외되고,
    # 그러면 "망한 종목이 성적에서 빠지는" 생존편향이 2단계에서 다시 들어온다. 아카이브는
    # 2010년 이후 KRX 횡단면이라 폐지 직전까지의 봉을 갖고 있다.
    from stockbot.learning.measurement.archive_bar_source import (
        ArchiveBarSource,
        ArchiveEmptyError,
    )

    archive_src = ArchiveBarSource(args.bars_archive)
    history_provider = archive_src.history_fn
    try:
        provenance = archive_src.provenance()
    except ArchiveEmptyError as exc:
        log.error("archive unusable: %s", exc)
        archive_src.close()
        return 1
    log.info("bars source = archive", extra=provenance)

    entries: list[CandidateEntry] = []
    for path in args.candidates_file:
        entries.extend(load_candidate_entries(path, args.market))
    if not entries:
        log.error("no look-ahead-gated candidate entries loaded")
        return 1

    configs = discover_configs(entries, topk=args.topk)
    # When --horizons is set, fetch the forward path ONCE to the MAX horizon so every horizon's bars
    # are available for truncation (no per-horizon re-fetch). Never BELOW forward_days — a smaller
    # max(horizons) must not silently shrink the single-horizon report's window (deep-review MINOR).
    if args.horizons:
        # 비싼 KRX fetch/단일-호라이즌 분석 후에야 multi 분석 안에서 raise되면 리포트까지 잃는다
        # (deep-review MINOR) — 입력 검증은 작업 전에.
        validate_horizons(args.horizons)
    fetch_days = (
        max(max(args.horizons), args.forward_days) if args.horizons else args.forward_days
    )
    # Wall clock for the forward-completeness gate (premature-VERTICAL guard): signals whose full
    # fetch_days horizon hasn't elapsed are excluded + surfaced, so the report does not depend on
    # WHEN this runner executed.
    now_iso = datetime.now(UTC).isoformat()
    path_stats: dict[str, int] = {}
    try:
        paths = build_signal_paths(
            entries, forward_days=fetch_days, now_iso=now_iso, market=args.market,
            stats=path_stats, history_provider=history_provider,
        )
    finally:
        archive_src.close()
    excluded_incomplete = path_stats.get("excluded_incomplete", 0)
    if not paths:
        log.error(
            "no signal paths built (forward bars unavailable / %d incomplete-horizon excluded) "
            "— analysis empty", excluded_incomplete,
        )
        return 1

    report = run_overfitting_analysis(
        entries, configs, paths, forward_days=args.forward_days,
        label=f"{args.market}_backtest_overfitting",
        excluded_incomplete_count=excluded_incomplete,
    )
    out = report.to_dict()
    if args.horizons:
        # ADDITIVE: the multi-horizon edge report (N·H-deflated) alongside the single-horizon one.
        mh = run_multi_horizon_analysis(
            entries, configs, paths, horizons=args.horizons,
            label=f"{args.market}_multi_horizon",
            excluded_incomplete_count=excluded_incomplete,
        )
        out = {"single_horizon": out, "multi_horizon": mh.to_dict()}
    # 데이터 출처·as-of·가격기준 각인(정직성): forward 지평이 as-of 를 넘어 제외된 표본은
    # excluded_incomplete 로 이미 계수돼 있고, 이 블록이 "어느 시점 아카이브였나"를 고정한다.
    out["bars_provenance"] = provenance
    if args.out:
        write_json(args.out, out)
        log.info(
            "overfitting_report_written",
            extra={"path": args.out, "n_obs": report.n_obs, "n_configs": report.n_configs},
        )
    else:
        print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
