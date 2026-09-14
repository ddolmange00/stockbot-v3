"""Track2 per-TAG forward verdict — closes the tag-edge measurement loop (SCAN-9 follow-up).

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
over the **local bar archive** (``ArchiveForwardSource`` — KRX MDC 로그인 경로는 DK-18 S8-c 에서
폐지) — no per-symbol calls, no network. Candidates whose forward date is beyond the archive as-of
are PENDING (excluded + counted, never scored as a miss). n-per-tag is small early; the loop
accumulates daily.

CLI: ``python -m trade.learn.measurement.reject_tracker.tag_verdict --candidates-file <f...>
--bars-archive <db> [--out <report.json>]``.
"""
from __future__ import annotations

import argparse
import collections
import json
import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import datetime
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.learning.measurement.archive_bar_source import (
    ArchiveBarSource,
    ArchiveEmptyError,
)
from stockbot.learning.measurement.reject_tracker.forward import compute_eod
from stockbot.learning.measurement.reject_tracker.models import VerdictParams, resolve_turnover_krw
from stockbot.learning.measurement.reject_tracker.verdict_runner import (
    ArchiveForwardSource,
    _full_coverage_snapshot,
    _is_premarket_eod_eligible,
    _resolve_reference_snapshot,
)
from stockbot.learning.multiple_testing import bh_qvalues, bhy_qvalues, binomial_sf_ge
from stockbot.markets.kr.calendar.market_session import KR_SESSION_COMPLETE
from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT
from stockbot.scenario.watchlist import SEED_PROVENANCE_TAGS
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES, market_trading_date, utc_now_iso

log = get_logger(__name__)

# KRX 정규장 마감(15:30 KST). forward_date 세션이 이 시각 뒤여야 당일 high가 완성된다.
_KR_SESSION_CLOSE = KR_SESSION_COMPLETE  # canonical SSOT(market_session.py) — 리터럴 금지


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
    # FDR: is the tag's over-performance vs baseline real, or a lucky cohort among ~15 tags?
    p_value: float | None = None   # one-sided Binomial(n, overall_rate) P(X >= hits); None=incomputable
    q_value: float | None = None   # BHY FDR-adjusted p (dependence-robust; tags co-fire on a candidate)
    significant: bool = False      # q_value <= fdr_level → genuine positive-lift tag (weight candidate)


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
    fdr_method: str = "bhy"         # multiple-testing method applied to per-tag p-values
    fdr_level: float = 0.10         # target FDR; a tag is `significant` iff q_value <= this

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
            "fdr_method": self.fdr_method,
            "fdr_level": self.fdr_level,
            "per_tag": [
                {
                    "tag": t.tag, "n": t.n, "hits": t.hits, "hit_rate": t.hit_rate,
                    "lift": t.lift, "p_value": t.p_value, "q_value": t.q_value,
                    "significant": t.significant,
                }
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
    # forecast 일치 gate: 스캔 KST 날짜 == trading_date(같은 거래일 basis). 불일치 = look-ahead 불안전
    # (> stale / < reference snapshot이 생성 이후 데이터 = post-creation anchor). reject 경로는 forward_date를
    # reject_time에서 직접 도출해 구조적으로 일치하나, tag 경로는 trading_date를 파일서 독립적으로 읽으므로
    # 명시 가드 필요(backtest_overfitting_runner와 동일 — Codex /codex-quant MAJOR).
    scan_kst_date = market_trading_date(market, datetime.fromisoformat(created)).replace("-", "")
    if scan_kst_date != fwd_date:
        log.warning(
            "skipping %s — scan KST date %s != trading_date %s (look-ahead unsafe)",
            path, scan_kst_date, fwd_date,
        )
        return []
    git_sha = (data.get("provenance") or {}).get("git_sha")
    out: list[CandidateTagRecord] = []
    for c in data.get("candidates", []):
        if not isinstance(c, dict) or not c.get("symbol"):
            continue
        tags = tuple(str(t) for t in c.get("engine_votes", []) if t)
        # S2-2: seed-태그 후보는 forward 판독 모집단에서 기본 제외 — seed 는 universe 랭킹 basis 밖의
        # 부분모집단이라 Bernoulli 태그-edge 모집단을 오염시킨다.
        # 층화가 필요하면 별도 opt-in 소비자가 다룬다(thesis_tracker 유입은 감시/조인용이라 별개·유지).
        # SH-8.12: 실시간 순위 seed(``REALTIME_SEED``)도 같은 이유로 제외한다 — 오히려 더 위험하다.
        # 그 seed 는 **오늘의 등락률/거래량 순위**로 뽑힌 표본이라 측정하려는 결과축 자체로 선택된
        # 것이고(selection bias), 섞으면 태그 edge 가 조용히 부풀려진다.
        if not SEED_PROVENANCE_TAGS.isdisjoint(tags):
            continue
        out.append(
            CandidateTagRecord(
                symbol=str(c["symbol"]), tags=tags, forward_date=fwd_date, git_sha=git_sha
            )
        )
    return out


def forward_session_complete(forward_date: str, now_iso: str, market: str) -> bool:
    """Is the forward_date trading session already closed (so its daily high is final)?

    past date → True; today(KST) → only after the 15:30 KST close; future → False. Prevents
    a same-day run (e.g. today's premarket file before 15:30) from scoring on a partial high.
    Public (deep-review 2026-06-10): backtest_overfitting_runner's forward-completeness gate
    reuses this exact session-close rule (single source — no second clock convention).
    """
    now = datetime.fromisoformat(now_iso).astimezone(ZoneInfo(MARKET_TIMEZONES[market]))
    fdate = datetime.strptime(forward_date, "%Y%m%d").date()
    if fdate < now.date():
        return True
    if fdate == now.date():
        return now.timetz().replace(tzinfo=None) >= _KR_SESSION_CLOSE
    return False


_forward_session_complete = forward_session_complete  # back-compat alias (module-internal callers)


def run_tag_verdicts(
    records: Sequence[CandidateTagRecord],
    params: VerdictParams,
    *,
    snapshot_provider: Callable[[str], dict[str, Any]],
    min_reference_symbols: int = 100,
) -> list[tuple[CandidateTagRecord, bool | None]]:
    """Each candidate → HIT (forward upside >= missed threshold) / miss / None(unknown forward).

    Forward = prior-session close → trading_date session high (same basis as the reject verdict).
    Snapshots fetched once per distinct forward_date (full-coverage + reference, fail-soft None).
    ``snapshot_provider`` = the single forward source (live = ``ArchiveForwardSource.get_snapshot``;
    a dict-backed stub in tests). There is no implicit network fallback — a measurement runner
    without an explicit source would be a silent network dependency.
    """
    by_date: dict[str, list[CandidateTagRecord]] = collections.defaultdict(list)
    for r in records:
        by_date[r.forward_date].append(r)

    out: list[tuple[CandidateTagRecord, bool | None]] = []
    for fdate, recs in sorted(by_date.items()):
        fwd_snap = _full_coverage_snapshot(fdate, snapshot_provider)
        resolved = _resolve_reference_snapshot(
            fdate, snapshot_provider, min_symbols=min_reference_symbols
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
            # size-aware net-of-cost (reject verdict와 동일 cost 모델·동일 basis). reference-day =
            # 의사결정시 유동성(look-ahead-safe). 공식 거래대금(rrow.turnover_krw) 우선 → 무효면
            # close*volume proxy → 무효면 None→flat fallback(resolve_turnover_krw).
            cost_pct = params.round_trip_for(
                resolve_turnover_krw(rrow.turnover_krw, rrow.close, rrow.volume)
            )
            out.append((r, params.is_missed(eod[0], cost_pct=cost_pct)))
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
    fdr_method: str = "bhy",
    fdr_level: float = 0.10,
) -> TagReport:
    """(candidate, hit) pairs → per-tag hit-rate vs overall (lift) + FDR significance.

    Unknown forward excluded from rates (honest — not counted as hit or miss). ``excluded_incomplete``
    = candidates dropped upstream because their forward session wasn't closed (surfaced, not hidden).

    Each tag's lift is screened by a one-sided binomial test (H0: tag candidates hit at the pooled
    ``overall_rate``) and FDR-controlled across all tags (BHY, dependence-robust — one candidate
    fires many tags). ``significant`` = the lift survives multiple testing at ``fdr_level`` → the
    only kind of tag that should ever earn ranking weight (§G). Raw lift alone would chase noise.

    ⚠️ SCREENING-LEVEL, NOT CAUSAL PROOF (Codex review, two known limits):
    1. Intra-cohort clustering — candidates on the same forward_date share a market regime, so they
       are NOT independent Bernoulli trials. The binomial p-value can be anti-conservative if a tag
       concentrates on strong-market days. BHY corrects test-to-test dependence, NOT within-test
       day-clustering. The correct fix is a per-forward_date STRATIFIED test (CMH / stratified
       permutation), which is only meaningful once many trading days accumulate — deferred to
       calibration (current contract: flow_V2/learn/plan.md). Until then ``significant`` = "screening
       flag", never "proven edge".
    2. The pooled ``overall_rate`` H0 INCLUDES the tag's own candidates (plug-in/circular baseline);
       for a positive-lift tag this raises the baseline → CONSERVATIVE (fewer false positives = the
       safe direction for a weighting gate), so it is left as-is.
    """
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

    # Stable tag order for FDR alignment (q-values map back by index).
    tags_sorted = sorted(tag_n)
    p_by_tag: dict[str, float | None] = {}
    for tag in tags_sorted:
        if overall_rate is None:
            p_by_tag[tag] = None  # no baseline → no test
        else:
            # H0: hits ~ Binomial(n, overall_rate). One-sided P(X >= hits) = over-performance p.
            p_by_tag[tag] = binomial_sf_ge(tag_hits[tag], tag_n[tag], overall_rate)

    testable = [t for t in tags_sorted if p_by_tag[t] is not None]
    q_by_tag: dict[str, float | None] = dict.fromkeys(tags_sorted)
    sig_by_tag: dict[str, bool] = dict.fromkeys(tags_sorted, False)
    if testable:
        pvals = [p_by_tag[t] for t in testable]
        if fdr_method == "bhy":
            qvals = bhy_qvalues(pvals)
        elif fdr_method == "bh":
            qvals = bh_qvalues(pvals)
        else:
            raise ValueError(f"fdr_method must be 'bh' or 'bhy', got {fdr_method!r}")
        for t, q in zip(testable, qvals, strict=True):
            q_by_tag[t] = q
            sig_by_tag[t] = q <= fdr_level

    stats: list[TagStat] = []
    for tag in tags_sorted:
        n = tag_n[tag]
        hits = tag_hits[tag]
        rate = hits / n
        lift = (rate / overall_rate) if overall_rate else None
        stats.append(
            TagStat(
                tag=tag, n=n, hits=hits, hit_rate=rate, lift=lift,
                p_value=p_by_tag[tag], q_value=q_by_tag[tag], significant=sig_by_tag[tag],
            )
        )
    # sort by significance, then lift desc (None last), then n desc
    stats.sort(
        key=lambda s: (s.significant, s.lift if s.lift is not None else -1.0, s.n),
        reverse=True,
    )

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
        fdr_method=fdr_method,
        fdr_level=fdr_level,
    )


def load_day_breadth(paths: Sequence[str], market: str = "KR") -> dict[str, str | None]:
    """후보 파일들의 provenance.market_regime(스캔 시점 breadth 라벨)을 forward_date 별로 수집.

    O-9(2026-07-19): measure_breadth_edge 의 day_breadth 입력 — 라벨은 **caller-sourced**(재계산 금지·
    breadth_cohort docstring 계약). 같은 forward_date 에 복수 파일이면 첫 라벨 유지(동일 스캔일 =
    동일 레짐 스탬프가 정상·충돌은 혼합 코호트 표면화 대상이라 덮어쓰지 않음). 파일 부재/무라벨 = 미등재.
    """
    out: dict[str, str | None] = {}
    for path in paths:
        data = read_json_or_none(path)
        if not data:
            continue
        prov = data.get("provenance") if isinstance(data.get("provenance"), dict) else {}
        label = prov.get("market_regime")
        label = label if isinstance(label, str) and label else None
        for rec in load_candidate_tags(path, market):
            out.setdefault(rec.forward_date, label)
    return out


def build_edge_analysis(
    pairs: list[tuple[CandidateTagRecord, bool | None]],
    tag_report: TagReport,
    day_breadth: dict[str, str | None],
) -> dict:
    """pairs 하나로 분석층 4종 + 가설 그리드를 일괄 산출(O-9 — 일일 EOD 자동화의 조립점).

    구 상태 = 각 measure_* 가 test-only(어느 러너도 미호출) → "측정은 풍부·되먹임은 수동"의 절반.
    섹션별 fail-soft: 한 분석의 예외가 나머지 산출을 죽이지 않는다(error 필드로 정직 표면화 —
    무음 pass 금지·원칙 D). import 는 함수-로컬(분석 모듈들이 본 모듈의 레코드 타입을 import 하는
    역방향 의존이라 top-level 이면 순환).
    """
    from stockbot.learning.measurement.reject_tracker.breadth_cohort import measure_breadth_edge
    from stockbot.learning.measurement.reject_tracker.flow_cohort import measure_flow_edge
    from stockbot.learning.measurement.reject_tracker.improvement_loop import propose_hypotheses
    from stockbot.learning.measurement.reject_tracker.sector_cohort import measure_sector_edge
    from stockbot.learning.measurement.reject_tracker.tag_edge_report import measure_tag_edges

    sections: dict[str, object] = {}

    def _run(name: str, fn):
        try:
            sections[name] = fn()
        except Exception as exc:  # 섹션 독립 fail-soft — error 필드로 정직 표면화(무음 금지)
            log.warning("edge_analysis_section_failed", extra={"section": name, "error": repr(exc)})
            sections[name] = {"error": repr(exc)}

    _run("tag_edges", lambda: measure_tag_edges(pairs).to_dict())
    _run("flow_edges", lambda: [r.to_dict() for r in measure_flow_edge(pairs)])
    _run("sector_edge", lambda: measure_sector_edge(pairs).to_dict())
    _run("breadth_edge", lambda: measure_breadth_edge(pairs, day_breadth).to_dict())
    def _hypotheses() -> dict:
        grid = propose_hypotheses(tag_report)
        return {
            "configs": list(grid.config_names()),
            "significant_tags": list(grid.significant_tags),
            "tag_lift": dict(grid.tag_lift),
            "rationale": grid.rationale,
        }

    _run("hypotheses", _hypotheses)
    return {
        "label": f"{tag_report.label}_edge_suite",
        "generated_from": {"pairs": len(pairs), "days": len(day_breadth)},
        **sections,
    }


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="Track2 per-tag forward verdict")
    p.add_argument("--candidates-file", required=True, nargs="+", help="accepted candidate JSON(s)")
    p.add_argument(
        "--bars-archive", required=True,
        help="로컬 봉 아카이브(SQLite) 경로. forward 스냅샷의 단일 소스 — 네트워크·로그인 0",
    )
    p.add_argument("--market", default="KR")
    p.add_argument(
        "--git-sha", default=None,
        help="이 git_sha 코호트만 집계(미지정=전체, git_shas로 혼합 표면화). 태그 의미가 "
             "코드버전별로 다를 수 있어 정밀 측정은 코호트 격리 권장",
    )
    p.add_argument("--out", default=None, help="리포트 JSON 출력(atomic). 미지정=stdout")
    p.add_argument(
        "--edge-out", default=None,
        help="O-9 분석층 edge 스위트(JSON) 출력 — tag/flow/sector/breadth cohort + 가설 그리드"
             "(같은 pairs 재사용·추가 봉 조회 0). 미지정 = 미산출(구 거동)",
    )
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)

    source = ArchiveForwardSource(ArchiveBarSource(args.bars_archive))
    try:
        provenance = source.provenance()
    except ArchiveEmptyError as exc:
        log.error("archive unusable: %s", exc)
        return 1
    log.info("forward source = archive", extra=provenance)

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
    # 세션은 마감됐지만 아카이브가 아직 그 날을 수집하지 않은 구간 = PENDING. 세션 미마감
    # (incomplete)과 사유가 달라 따로 계수한다 — 둘 다 "miss(0)"로 강등하지 않는다(§D).
    measurable = [r for r in complete if not source.is_pending(r.forward_date)]
    pending = len(complete) - len(measurable)
    if pending:
        log.warning(
            "excluding %d candidate(s) whose forward date is beyond the archive as-of %s "
            "(PENDING — re-run after the next archive ingest)",
            pending, provenance["archive_as_of"],
        )
    log.info(
        "candidate_tags_loaded",
        extra={
            "measurable": len(measurable),
            "incomplete": len(incomplete),
            "pending_archive": pending,
        },
    )

    # 생산 측정은 net-of-cost: gross upside에서 KR 왕복비용 차감(낙관 편향 제거).
    pairs = run_tag_verdicts(
        measurable,
        VerdictParams(round_trip_cost_pct=DEFAULT_ROUND_TRIP_PCT),
        snapshot_provider=source.get_snapshot,
    )
    report = build_tag_report(
        f"{args.market}_tag_verdict", pairs, excluded_incomplete=len(incomplete)
    )
    out = report.to_dict()
    out["excluded_pending_forward"] = pending
    out["bars_provenance"] = provenance
    if args.out:
        write_json(args.out, out)
        log.info("tag_report_written", extra={"path": args.out, "known": report.known})
    else:
        print(json.dumps(out, ensure_ascii=False, indent=2))
    if args.edge_out:
        # O-9: 같은 pairs 로 분석층 4종+가설 일괄(추가 봉 조회 0·섹션별 fail-soft).
        edge = build_edge_analysis(
            pairs, report, load_day_breadth(args.candidates_file, args.market)
        )
        edge["bars_provenance"] = provenance
        write_json(args.edge_out, edge)
        log.info("edge_suite_written", extra={"path": args.edge_out})
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
