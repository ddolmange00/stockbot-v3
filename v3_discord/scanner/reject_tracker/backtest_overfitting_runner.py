"""Strategy-comparison driver: DSR + PBO over accumulated candidate cohorts (V2-migration gate).

This is the CONSUMER that makes ``common.quant.overfitting`` live (so DSR/PBO are not dangling —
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
    Bars come from KRX via ``fetch_ohlcv_history`` (adjusted by_date — the SAME fetcher the reject
    verdict uses, no second KRX client). ``run_backtest`` (triple-barrier, net-of-cost) yields each
    signal's ``net_return_pct``.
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

CLI: ``python -m v3_discord.scanner.reject_tracker.backtest_overfitting_runner
--candidates-file <f...> --env-file <env> [--forward-days N] [--topk K] [--out report.json]``.
Reuses DiscordEnvGuard (KIS-firewalled) + authenticate_krx (KRX MDC login gate for adjusted bars).
"""
from __future__ import annotations

import argparse
import json
import math
import statistics
from collections.abc import Callable, Sequence
from dataclasses import dataclass, field
from datetime import datetime, timedelta
from typing import Any

from common.market_data.daily_bar import DailyBar
from common.quant.backtest import SignalPath, run_backtest
from common.quant.cost_model import DEFAULT_KR_COST
from common.quant.overfitting import (
    deflated_sharpe_ratio,
    expected_max_sharpe,
    probability_backtest_overfitting,
    sample_sharpe,
    sample_skew_kurt,
)
from common.quant.triple_barrier import Barriers
from common.utils.atomic_json import read_json_or_none, write_json
from common.utils.env_loader import DiscordEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import market_trading_date
from v3_discord.scanner.krx_ohlcv import fetch_ohlcv_history
from v3_discord.scanner.krx_session import authenticate_krx
from v3_discord.scanner.reject_tracker.verdict_runner import (
    _is_premarket_eod_eligible,
    _preimport_pykrx_quietly,
)

log = get_logger(__name__)

# Default triple-barrier for the forward backtest. Mirrors VerdictParams' MISSED/GOOD posture
# (+5% target, -3% stop) over a short forward horizon (= forward_days). NET-of-cost via DEFAULT_KR_COST.
_DEFAULT_UPPER_PCT = 5.0
_DEFAULT_LOWER_PCT = -3.0
_DEFAULT_FORWARD_DAYS = 5
_DEFAULT_TOPK = 3

# KRX history fetch back-window: we need the entry session (prior close) + forward_days bars after.
# Calendar days >> trading days to cover weekends/holidays (reuse verdict_runner's 14-day intuition,
# scaled by horizon). Bounded so a single fetch covers entry + horizon.
_CAL_DAYS_PER_TRADING_DAY = 3


@dataclass(frozen=True)
class StrategyConfig:
    """One candidate-selection rule = one 'trial' in the multiple-testing sense."""

    name: str  # "all" | "tag:<TAG>" | "topk:<K>"

    def selects(self, candidate: dict[str, Any], rank: int) -> bool:
        if self.name == "all":
            return True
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
    n_obs: int                          # T = distinct (symbol, entry_date) signal rows in the matrix
    forward_days: int
    configs: tuple[ConfigResult, ...]
    best_config: str | None
    best_sharpe: float | None
    sharpe_variance: float | None       # variance of per-config Sharpes (the deflation input)
    expected_max_sharpe: float | None   # E[max SR] benchmark under the null (N trials)
    deflated_sharpe_ratio: float | None  # DSR of best config; significant if > 0.95
    dsr_significant: bool
    pbo: dict | None                    # PboResult.to_dict()
    caveat: str
    candidate_dates: tuple[str, ...] = field(default_factory=tuple)

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "n_configs": self.n_configs,
            "n_obs": self.n_obs,
            "forward_days": self.forward_days,
            "configs": [c.to_dict() for c in self.configs],
            "best_config": self.best_config,
            "best_sharpe": self.best_sharpe,
            "sharpe_variance": self.sharpe_variance,
            "expected_max_sharpe": self.expected_max_sharpe,
            "deflated_sharpe_ratio": self.deflated_sharpe_ratio,
            "dsr_significant": self.dsr_significant,
            "pbo": self.pbo,
            "caveat": self.caveat,
            "candidate_dates": list(self.candidate_dates),
        }


_SMALL_T_CAVEAT = (
    "SMALL-SAMPLE: with few accumulated trading days T (n_obs) is tiny, so DSR/PBO are COMPUTED "
    "but statistically uninformative (wide, unstable). The machinery is the deliverable; it "
    "sharpens as cohorts accumulate. Do NOT flip any parameter on an early reading (§G; mirror "
    "of Track2's '며칠 누적 후 calibration')."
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
    bars: Sequence[DailyBar], entry_date: str, forward_days: int
) -> tuple[float, list[float], list[float], list[float]] | None:
    """From chronological adjusted bars → (reference_close, highs, lows, closes) for the
    look-ahead-gated forward window.

    Same basis as tag_verdict / the reject EOD verdict (원칙 D — one convention): the candidate is
    PREMARKET (created before ``entry_date``'s 09:00 KST open), so the entry-date session is itself
    UNSEEN at scan time. Entry reference = the close of the last COMPLETED session STRICTLY BEFORE
    ``entry_date`` (the prior trading day's close — the price the scan actually saw). Forward bars =
    up to ``forward_days`` bars from ``entry_date`` ONWARD (``date >= entry_date``), i.e. the
    trading_date session and the following days — all after the scan. Using the entry-date close as
    the reference would be look-ahead (the premarket scan never saw it) AND would discard the most
    relevant forward day. Returns None if there is no prior-session reference or no forward bar.
    """
    ref_idx = None
    for i, b in enumerate(bars):
        if b.date < entry_date:
            ref_idx = i
        else:
            break
    if ref_idx is None:
        return None  # no completed session before entry_date → no valid reference
    reference_close = bars[ref_idx].close
    fwd = [b for b in bars if b.date >= entry_date][:forward_days]
    if not fwd or not (math.isfinite(reference_close) and reference_close > 0):
        return None
    return reference_close, [b.high for b in fwd], [b.low for b in fwd], [b.close for b in fwd]


def build_signal_paths(
    entries: Sequence[CandidateEntry],
    *,
    forward_days: int = _DEFAULT_FORWARD_DAYS,
    fetch_fn: Callable[..., Any] | None = None,
) -> dict[tuple[str, str], SignalPath]:
    """Each unique (symbol, entry_date) → a SignalPath from KRX adjusted forward bars.

    Reuses ``fetch_ohlcv_history`` (adjusted by_date — the verdict reference fetcher; NO second KRX
    client). One history fetch per (symbol, entry_date): a window starting before the PRIOR session
    (for the entry reference close) through ``forward_days`` trading days from entry_date onward.
    ``_forward_window_after`` enforces the look-ahead basis (entry = prior-session close, forward =
    entry_date session onward — same as tag_verdict). Symbols with no evaluable path are omitted
    (honest — never a fabricated flat path). ``fetch_fn`` injection → no-network test.
    """
    keys = {(e.symbol, e.entry_date) for e in entries}
    out: dict[tuple[str, str], SignalPath] = {}
    for symbol, entry_date in sorted(keys):
        d = datetime.strptime(entry_date, "%Y%m%d").date()
        # start well before entry_date (to land at least one PRIOR completed session as the entry
        # reference, across weekends/holidays), end well past the forward horizon. The look-ahead
        # basis is enforced inside _forward_window_after.
        start = (d - timedelta(days=_CAL_DAYS_PER_TRADING_DAY * 3)).strftime("%Y%m%d")
        end = (d + timedelta(days=_CAL_DAYS_PER_TRADING_DAY * (forward_days + 2))).strftime("%Y%m%d")
        try:
            bars = fetch_ohlcv_history(start, end, symbol, fetch_fn=fetch_fn)
        except Exception as exc:  # fail-soft per symbol (one bad fetch must not kill the run)
            log.warning("history fetch failed for %s [%s..%s]: %s", symbol, start, end, exc)
            continue
        win = _forward_window_after(bars, entry_date, forward_days)
        if win is None:
            continue
        reference_close, highs, lows, closes = win
        out[(symbol, entry_date)] = SignalPath(
            entry_price=reference_close, highs=highs, lows=lows, closes=closes,
            label=f"{symbol}@{entry_date}",
        )
    return out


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
) -> OverfittingReport:
    """Per-config Sharpe + DSR(best) + PBO over ONE TxN per-period return matrix (single basis).

    TxN ALIGNMENT (Codex-hardened — single consistent basis for Sharpe, DSR, and PBO):
      - rows = the sorted union of every (symbol, entry_date) signal with a usable forward path
        (= the "periods"/observations; deduped on the path key so a signal appears once even if
        multiple candidate rows map to it);
      - columns = configs;
      - matrix[t][c] = the signal's ``net_return_pct`` if config c SELECTED the underlying
        candidate, else 0.0. This is the standard equal-weight per-period PORTFOLIO return: a
        selection rule that does not pick a given opportunity is flat (0) that period — it is the
        DEFINITION of the strategy's return series, not a fabricated outcome.

    CRITICAL consistency choice (Codex finding 2/3): the headline per-config Sharpe AND the DSR
    use this SAME padded per-period column — NOT a selected-only subseries. Mixing bases (padded
    PBO vs unpadded Sharpe) would compare two different experiments and violate DSR's same-basis
    assumption. So a config that trades rarely genuinely shows a lower per-period Sharpe (more flat
    periods), which is the honest property the DSR/PBO are meant to expose. Descriptive trade stats
    (``n_signals``/``avg_net_return_pct``/``win_rate``) remain over SELECTED signals only and are
    clearly per-TRADE, not per-period.

    PBO needs an even partition count S with T>=S; if not supplied, S = the largest even number <= T
    capped at 16. If T<2 (can't even split) PBO is None (reported, not crashed).
    """
    barriers = Barriers(upper_pct=upper_pct, lower_pct=lower_pct, max_bars=forward_days)

    # map each path key → the candidate rank/tags that produced it (first occurrence wins; same
    # forward regardless). Used to decide per-config selection on the SAME signal.
    key_meta: dict[tuple[str, str], CandidateEntry] = {}
    for e in entries:
        key = (e.symbol, e.entry_date)
        if key in paths and key not in key_meta:
            key_meta[key] = e

    # Rows are ordered by TIME (entry_date) first, then symbol. CSCV splits the matrix into
    # CONTIGUOUS submatrices, so rows must be time-ordered observations — otherwise (e.g. sorting
    # by symbol) a contiguous block clusters one symbol and a config that only trades that symbol
    # is all-zero in every other block → degenerate Sharpes everywhere (Codex CSCV contract).
    row_keys = sorted(key_meta, key=lambda k: (k[1], k[0]))  # (entry_date, symbol)
    t = len(row_keys)

    # Each signal's NET return is computed ONCE (single-signal run_backtest = the single source of
    # truth for "net of cost"). A non-evaluable forward → 0.0 (flat). This per-signal net is what a
    # config's column carries when it selected that signal, and 0.0 (flat) when it didn't.
    signal_net: dict[tuple[str, str], float] = {}
    for key in row_keys:
        summ = run_backtest([paths[key]], barriers, DEFAULT_KR_COST)
        signal_net[key] = summ.total_net_return_pct if summ.n_evaluable else 0.0

    # per-config padded per-period column (the SINGLE basis for Sharpe/DSR/PBO) + selected trade
    # stats (descriptive only).
    config_results: list[ConfigResult] = []
    config_returns: dict[str, list[float]] = {}
    for cfg in configs:
        col = [0.0] * t
        sel_nets: list[float] = []
        n_selected = 0
        for i, key in enumerate(row_keys):
            e = key_meta[key]
            if cfg.selects({"engine_votes": list(e.tags)}, e.rank):
                col[i] = signal_net[key]
                sel_nets.append(signal_net[key])
                n_selected += 1
        config_returns[cfg.name] = col
        # Sharpe over the PADDED per-period column (same basis as PBO/DSR).
        sharpe = sample_sharpe(col)
        # Descriptive per-TRADE stats over selected signals only (NOT the per-period basis).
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

    # DSR of the best config over its PADDED per-period column (same basis as its headline Sharpe).
    n_trials = len(valued)
    dsr: float | None = None
    emax: float | None = None
    dsr_sig = False
    if best_name is not None and best_sharpe is not None and sharpe_var is not None:
        best_col = config_returns[best_name]
        n_obs_best = len(best_col)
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

    # PBO over the TxN matrix. Need an even S with T>=S.
    pbo_dict: dict | None = None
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
        else:
            log.warning("PBO skipped: T=%d too small for an even partition", t)

    return OverfittingReport(
        label=label,
        n_configs=len(configs),
        n_obs=t,
        forward_days=forward_days,
        configs=tuple(config_results),
        best_config=best_name,
        best_sharpe=best_sharpe,
        sharpe_variance=sharpe_var,
        expected_max_sharpe=emax,
        deflated_sharpe_ratio=dsr,
        dsr_significant=dsr_sig,
        pbo=pbo_dict,
        caveat=_SMALL_T_CAVEAT,
        candidate_dates=tuple(sorted({e.entry_date for e in entries})),
    )


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Strategy-comparison DSR + PBO overfitting analysis")
    p.add_argument("--candidates-file", required=True, nargs="+", help="accepted candidate JSON(s)")
    p.add_argument("--env-file", required=True, help="KRX 인증용 env(KRX_ID/KRX_PW)")
    p.add_argument("--market", default="KR")
    p.add_argument("--forward-days", type=int, default=_DEFAULT_FORWARD_DAYS, help="forward 거래일 수")
    p.add_argument("--topk", type=int, default=_DEFAULT_TOPK, help="topk config의 K")
    p.add_argument("--out", default=None, help="리포트 JSON 출력(atomic). 미지정=stdout")
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)
    _preimport_pykrx_quietly()

    settings = load_env(args.env_file)
    DiscordEnvGuard.check(settings)
    authenticate_krx(settings)

    entries: list[CandidateEntry] = []
    for path in args.candidates_file:
        entries.extend(load_candidate_entries(path, args.market))
    if not entries:
        log.error("no look-ahead-gated candidate entries loaded")
        return 1

    configs = discover_configs(entries, topk=args.topk)
    paths = build_signal_paths(entries, forward_days=args.forward_days)
    if not paths:
        log.error("no signal paths built (forward bars unavailable) — analysis empty")
        return 1

    report = run_overfitting_analysis(
        entries, configs, paths, forward_days=args.forward_days,
        label=f"{args.market}_backtest_overfitting",
    )
    out = report.to_dict()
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
