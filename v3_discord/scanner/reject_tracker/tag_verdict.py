"""Track2 per-TAG forward verdict — closes the measure-then-weight loop (SCAN-9 follow-up).

Every soft signal V3 emits (the daily-structure detectors, sector RS, supply/short/news/
intraday/close-strength enrichment) rides on an accepted candidate as an ``engine_votes`` tag
with EMPTY family_scores — "measured after by Track2" before any ranking weight. But the reject
verdict only measures gate-level over-filter; it never measures whether a TAG correlates with a
better forward outcome. This runner does: it reads accepted candidate files (which persist
``engine_votes`` + ``trading_date``), computes each candidate's same-day forward (prior-session
close → that session's high, the SAME basis as the reject verdict / universe baseline), marks a
HIT when it reached the upside threshold, and reports each tag's hit-rate vs the overall accepted
hit-rate (the "lift"). Tags with a persistent positive lift across cohorts are the ones a future
calibration would weight (V3 §G — measured edge, never a magic number).

Look-ahead: candidates are PREMARKET (08:30 KST) — the whole trading_date session is after the
scan, so same-day forward is clean (identical guard to the reject EOD verdict). Intraday candidate
files are skipped. Forward fetch reuses the reject verdict's full-coverage / reference primitives
(authed KRX by_ticker) — no per-symbol calls. n-per-tag is small early; the loop accumulates daily.

CLI: ``python -m v3_discord.scanner.reject_tracker.tag_verdict --candidates-file <f...>
--env-file <env> [--out <report.json>]``.
"""
from __future__ import annotations

import argparse
import collections
import json
import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import datetime, time
from typing import Any
from zoneinfo import ZoneInfo

from common.utils.atomic_json import read_json_or_none, write_json
from common.utils.env_loader import DiscordEnvGuard, load_env
from common.utils.logging import configure_logging, get_logger
from common.utils.time_utils import MARKET_TIMEZONES, utc_now_iso
from v3_discord.scanner.krx_session import authenticate_krx
from v3_discord.scanner.reject_tracker.forward import compute_eod
from v3_discord.scanner.reject_tracker.models import VerdictParams
from v3_discord.scanner.reject_tracker.verdict_runner import (
    _full_coverage_snapshot,
    _is_premarket_eod_eligible,
    _preimport_pykrx_quietly,
    _resolve_reference_snapshot,
)

log = get_logger(__name__)

# KRX 정규장 마감(15:30 KST). forward_date 세션이 이 시각 뒤여야 당일 high가 완성된다.
_KR_SESSION_CLOSE = time(15, 30)


@dataclass(frozen=True)
class CandidateTagRecord:
    symbol: str
    tags: tuple[str, ...]
    forward_date: str          # YYYYMMDD — the candidate's trading_date session
    git_sha: str | None


@dataclass(frozen=True)
class TagStat:
    tag: str
    n: int                     # candidates carrying this tag with a known forward
    hits: int                  # of those, how many reached the upside threshold
    hit_rate: float
    lift: float | None         # hit_rate / overall_hit_rate (None if overall is 0/undefined)


@dataclass(frozen=True)
class TagReport:
    label: str
    git_shas: tuple[str, ...]   # distinct cohort git_shas in this report (mixed = surfaced)
    candidate_dates: int
    total_candidates: int       # complete-forward candidates scored
    known: int                  # of those, with a usable forward (excludes no-data UNKNOWN)
    unknown: int                # total_candidates - known (no forward/reference data)
    excluded_incomplete: int    # candidates dropped because their forward session isn't closed
    overall_hits: int
    overall_hit_rate: float | None  # hits / known (lift denominator; excludes unknown)
    per_tag: tuple[TagStat, ...]

    def to_dict(self) -> dict:
        return {
            "label": self.label,
            "git_shas": list(self.git_shas),
            "candidate_dates": self.candidate_dates,
            "total_candidates": self.total_candidates,
            "known": self.known,
            "unknown": self.unknown,
            "excluded_incomplete": self.excluded_incomplete,
            "overall_hits": self.overall_hits,
            "overall_hit_rate": self.overall_hit_rate,
            "per_tag": [
                {"tag": t.tag, "n": t.n, "hits": t.hits, "hit_rate": t.hit_rate, "lift": t.lift}
                for t in self.per_tag
            ],
        }


def load_candidate_tags(path: str, market: str = "KR") -> list[CandidateTagRecord]:
    """Accepted candidate file → [CandidateTagRecord].

    **Look-ahead gate by actual scan TIME** (not the scan_mode label): the file's
    ``created_at_utc`` must be before the forward session opens (09:00 KST), so the whole
    trading_date session is after the scan. This reuses the reject verdict's exact premarket
    gate (``_is_premarket_eod_eligible``) → an on-demand mid-day /scan or a CLOSE_REVIEW file
    (created after open/close) is excluded, because its same-day high already includes prices
    the scan saw. Missing/corrupt/bad-date/missing-time → [].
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
            "skipping %s — created_at_utc=%r is not before 09:00 KST (same-day forward "
            "look-ahead unsafe)", path, created,
        )
        return []
    trading_date = str(data.get("trading_date") or "")
    fwd_date = trading_date.replace("-", "")
    if len(fwd_date) != 8 or not fwd_date.isdigit():
        log.warning("skipping %s — bad trading_date %r", path, trading_date)
        return []
    git_sha = (data.get("provenance") or {}).get("git_sha")
    out: list[CandidateTagRecord] = []
    for c in data.get("candidates", []):
        if not isinstance(c, dict) or not c.get("symbol"):
            continue
        tags = tuple(str(t) for t in c.get("engine_votes", []) if t)
        out.append(
            CandidateTagRecord(
                symbol=str(c["symbol"]), tags=tags, forward_date=fwd_date, git_sha=git_sha
            )
        )
    return out


def _forward_session_complete(forward_date: str, now_iso: str, market: str) -> bool:
    """Is the forward_date trading session already closed (so its daily high is final)?

    past date → True; today(KST) → only after the 15:30 KST close; future → False. Prevents
    a same-day run (e.g. today's premarket file before 15:30) from scoring on a partial high.
    """
    now = datetime.fromisoformat(now_iso).astimezone(ZoneInfo(MARKET_TIMEZONES[market]))
    fdate = datetime.strptime(forward_date, "%Y%m%d").date()
    if fdate < now.date():
        return True
    if fdate == now.date():
        return now.timetz().replace(tzinfo=None) >= _KR_SESSION_CLOSE
    return False


def run_tag_verdicts(
    records: Sequence[CandidateTagRecord],
    params: VerdictParams,
    *,
    markets: Sequence[str] = ("KOSPI", "KOSDAQ"),
    fetch_fn: Callable[[str, str], Any] | None = None,
    min_reference_symbols: int = 100,
) -> list[tuple[CandidateTagRecord, bool | None]]:
    """Each candidate → HIT (forward upside >= missed threshold) / miss / None(unknown forward).

    Forward = prior-session close → trading_date session high (same basis as the reject verdict).
    Snapshots fetched once per distinct forward_date (full-coverage + reference, fail-soft None).
    """
    by_date: dict[str, list[CandidateTagRecord]] = collections.defaultdict(list)
    for r in records:
        by_date[r.forward_date].append(r)

    out: list[tuple[CandidateTagRecord, bool | None]] = []
    for fdate, recs in sorted(by_date.items()):
        fwd_snap = _full_coverage_snapshot(fdate, markets, fetch_fn)
        resolved = _resolve_reference_snapshot(
            fdate, markets, fetch_fn, min_symbols=min_reference_symbols
        )
        if fwd_snap is None or resolved is None:
            log.warning("tag_verdict: no forward/reference for %s — those candidates UNKNOWN", fdate)
            out.extend((r, None) for r in recs)
            continue
        _ref_date, ref_snap = resolved
        for r in recs:
            frow = fwd_snap.get(r.symbol)
            rrow = ref_snap.get(r.symbol)
            # finite + OHLC coherence (high >= low). compute_eod only checks finite>0, so an
            # inverted/corrupt bar would otherwise score — guard here (matches the forward provider).
            if (
                frow is None or rrow is None
                or not math.isfinite(frow.high) or not math.isfinite(frow.low)
                or frow.high < frow.low
            ):
                out.append((r, None))
                continue
            eod = compute_eod(rrow.close, frow.high, frow.low)
            if eod is None:
                out.append((r, None))
                continue
            out.append((r, eod[0] >= params.missed_upside_pct))
    return out


def partition_by_forward_complete(
    records: Sequence[CandidateTagRecord], now_iso: str, market: str
) -> tuple[list[CandidateTagRecord], list[CandidateTagRecord]]:
    """(complete, incomplete) by forward-session completeness — an incomplete (today-before-close
    / future) forward would understate the high. Incomplete records are excluded from the verdict
    and surfaced in the report (not silently counted as misses)."""
    complete: list[CandidateTagRecord] = []
    incomplete: list[CandidateTagRecord] = []
    for r in records:
        (complete if _forward_session_complete(r.forward_date, now_iso, market) else incomplete).append(r)
    return complete, incomplete


def build_tag_report(
    label: str,
    pairs: Sequence[tuple[CandidateTagRecord, bool | None]],
    *,
    excluded_incomplete: int = 0,
) -> TagReport:
    """(candidate, hit) pairs → per-tag hit-rate vs overall (lift). Unknown forward excluded from
    rates (honest — not counted as hit or miss). ``excluded_incomplete`` = candidates dropped
    upstream because their forward session wasn't closed (surfaced, not hidden)."""
    known = [(r, h) for r, h in pairs if h is not None]
    overall_hits = sum(1 for _, h in known if h)
    overall_rate = (overall_hits / len(known)) if known else None

    tag_n: dict[str, int] = collections.Counter()
    tag_hits: dict[str, int] = collections.Counter()
    for r, h in known:
        for tag in set(r.tags):  # a candidate counts once per distinct tag
            tag_n[tag] += 1
            if h:
                tag_hits[tag] += 1

    stats: list[TagStat] = []
    for tag, n in tag_n.items():
        hits = tag_hits[tag]
        rate = hits / n
        lift = (rate / overall_rate) if overall_rate else None
        stats.append(TagStat(tag=tag, n=n, hits=hits, hit_rate=rate, lift=lift))
    # sort by lift desc (None last), then by n desc
    stats.sort(key=lambda s: (s.lift if s.lift is not None else -1.0, s.n), reverse=True)

    git_shas = tuple(sorted({r.git_sha for r, _ in pairs if r.git_sha}))
    return TagReport(
        label=label,
        git_shas=git_shas,
        candidate_dates=len({r.forward_date for r, _ in pairs}),
        total_candidates=len(pairs),
        known=len(known),
        unknown=len(pairs) - len(known),
        excluded_incomplete=excluded_incomplete,
        overall_hits=overall_hits,
        overall_hit_rate=overall_rate,
        per_tag=tuple(stats),
    )


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Track2 per-tag forward verdict")
    p.add_argument("--candidates-file", required=True, nargs="+", help="accepted candidate JSON(s)")
    p.add_argument("--env-file", required=True, help="KRX 인증용 env(KRX_ID/KRX_PW)")
    p.add_argument("--market", default="KR")
    p.add_argument(
        "--git-sha", default=None,
        help="이 git_sha 코호트만 집계(미지정=전체, git_shas로 혼합 표면화). 태그 의미가 "
             "코드버전별로 다를 수 있어 정밀 측정은 코호트 격리 권장",
    )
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

    records: list[CandidateTagRecord] = []
    for path in args.candidates_file:
        records.extend(load_candidate_tags(path, args.market))
    if args.git_sha:
        records = [r for r in records if r.git_sha == args.git_sha]
    if not records:
        log.error("no candidate tag records loaded (git_sha filter=%s)", args.git_sha)
        return 1

    now_iso = utc_now_iso()
    complete, incomplete = partition_by_forward_complete(records, now_iso, args.market)
    if incomplete:
        log.warning(
            "excluding %d candidate(s) with an unclosed forward session (partial high)",
            len(incomplete),
        )
    log.info(
        "candidate_tags_loaded",
        extra={"complete": len(complete), "incomplete": len(incomplete)},
    )

    pairs = run_tag_verdicts(complete, VerdictParams())
    report = build_tag_report(
        f"{args.market}_tag_verdict", pairs, excluded_incomplete=len(incomplete)
    )
    out = report.to_dict()
    if args.out:
        write_json(args.out, out)
        log.info("tag_report_written", extra={"path": args.out, "known": report.known})
    else:
        print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
