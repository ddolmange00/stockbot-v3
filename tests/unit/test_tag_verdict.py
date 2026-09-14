"""Tests for the per-tag forward verdict (Track2 edge-calibration loop closure).

load_candidate_tags (premarket-only) + run_tag_verdicts (forward HIT via injected snapshots)
+ build_tag_report (per-tag lift). Network-free: forward 소스는 항상 주입된다
(운영 = ``ArchiveForwardSource``, 테스트 = dict 스냅샷 · DK-18 S8-c).
"""
from __future__ import annotations

import json
from datetime import datetime
from zoneinfo import ZoneInfo

from stockbot.learning.measurement.reject_tracker.models import VerdictParams
from stockbot.learning.measurement.reject_tracker.tag_verdict import (
    CandidateTagRecord,
    build_tag_report,
    load_candidate_tags,
    partition_by_forward_complete,
    run_tag_verdicts,
)
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow

# ── load_candidate_tags ───────────────────────────────────────────────────────

# 06-04 08:30 KST premarket scan = 2026-06-03T23:30 UTC (before the 09:00 KST open)
_PREMARKET_CREATED = "2026-06-03T23:30:00+00:00"
# 06-04 13:00 KST (mid-session / on-demand) = 2026-06-04T04:00 UTC (after open → look-ahead)
_MIDDAY_CREATED = "2026-06-04T04:00:00+00:00"


def _write_candidates(path, *, created_at_utc=_PREMARKET_CREATED, trading_date="2026-06-04",
                      candidates=None, git_sha="446783b"):
    path.write_text(json.dumps({
        "trading_date": trading_date,
        "scan_mode": "PREMARKET",
        "created_at_utc": created_at_utc,
        "provenance": {"git_sha": git_sha},
        "candidates": candidates or [],
    }))


def test_load_candidate_tags_extracts_symbol_and_tags(tmp_path):
    p = tmp_path / "c.json"
    _write_candidates(p, candidates=[
        {"symbol": "005930", "engine_votes": ["VCP_DETECTED", "SECTOR_LEADING"]},
        {"symbol": "000660", "engine_votes": ["CLOSE_WEAK"]},
    ])
    recs = load_candidate_tags(str(p))
    assert len(recs) == 2
    assert recs[0].symbol == "005930"
    assert recs[0].tags == ("VCP_DETECTED", "SECTOR_LEADING")
    assert recs[0].forward_date == "20260604"
    assert recs[0].git_sha == "446783b"


def test_load_candidate_tags_excludes_midday_created(tmp_path):
    # created after 09:00 KST (mid-session / on-demand) → same-day high look-ahead → excluded
    p = tmp_path / "c.json"
    _write_candidates(p, created_at_utc=_MIDDAY_CREATED, candidates=[{"symbol": "005930"}])
    assert load_candidate_tags(str(p)) == []


def test_load_candidate_tags_excludes_missing_created(tmp_path):
    p = tmp_path / "c.json"
    _write_candidates(p, created_at_utc="", candidates=[{"symbol": "005930"}])
    assert load_candidate_tags(str(p)) == []


def test_load_candidate_tags_missing_file(tmp_path):
    assert load_candidate_tags(str(tmp_path / "nope.json")) == []


def test_load_candidate_tags_bad_trading_date(tmp_path):
    p = tmp_path / "c.json"
    _write_candidates(p, trading_date="garbage", candidates=[{"symbol": "005930"}])
    assert load_candidate_tags(str(p)) == []


def test_load_candidate_tags_excludes_scan_date_ne_trading_date(tmp_path):
    # created premarket on 06-04 (KST) but trading_date 06-05 → scan KST date != trading_date →
    # reference snapshot이 생성 이후 데이터(look-ahead) → 제외. backtest_overfitting_runner와 동일
    # 가드(Codex /codex-quant MAJOR). reject 경로는 forward_date를 reject_time서 도출해 불가능한 케이스.
    p = tmp_path / "c.json"
    _write_candidates(
        p, created_at_utc=_PREMARKET_CREATED, trading_date="2026-06-05",
        candidates=[{"symbol": "005930"}],
    )
    assert load_candidate_tags(str(p)) == []


def test_load_candidate_tags_excludes_watchlist_seed(tmp_path):
    # S2-2: WATCHLIST_SEED 태그 후보(큐레이션-선택 부분모집단)는 forward 태그-edge 모집단에서 제외.
    # universe-origin 후보는 그대로 유입 → seed 만 걸러지고 나머지는 온전.
    from stockbot.scenario.watchlist import WATCHLIST_SEED_TAG

    p = tmp_path / "c.json"
    _write_candidates(p, candidates=[
        {"symbol": "005930", "engine_votes": ["VCP_DETECTED"]},
        {"symbol": "000660", "engine_votes": [WATCHLIST_SEED_TAG, "SECTOR_LEADING"]},
    ])
    recs = load_candidate_tags(str(p))
    assert [r.symbol for r in recs] == ["005930"]   # seed(000660) 제외, universe 후보만


# ── run_tag_verdicts (forward via injected snapshots) ─────────────────────────

def _rows(day: dict[str, tuple[float, float, float]]) -> dict[str, OhlcvSnapshotRow]:
    """{ticker: (high, low, close)} → 스냅샷 행(소스가 이미 파싱해 내는 모양).

    유동(close*volume=turnover 큼) → size-aware 왕복비용 무시가능 → tag verdict 의도 보존.
    """
    return {
        t: OhlcvSnapshotRow(
            ticker=t, open=1000.0, high=hi, low=lo, close=close,
            volume=100_000_000.0, market_cap_krw=1.0e12,
        )
        for t, (hi, lo, close) in day.items()
    }


def _snapshot_provider(forward: dict, reference: dict):
    """forward(20260604)/reference(20260602) 스냅샷; 20260603 은 휴장(빈) → 후방 probe 가 20260602 로."""
    table = {"20260604": _rows(forward), "20260602": _rows(reference)}
    return lambda date: dict(table.get(date, {}))


def test_run_tag_verdicts_hit_and_miss():
    recs = [
        CandidateTagRecord("HIT", ("VCP_DETECTED",), "20260604", "sha"),
        CandidateTagRecord("MISS", ("CLOSE_WEAK",), "20260604", "sha"),
    ]
    # ref close 100; HIT high 110 (+10% >= 5) = hit; MISS high 102 (+2% < 5) = miss
    snapshots = _snapshot_provider(
        forward={"HIT": (110.0, 95.0, 108.0), "MISS": (102.0, 98.0, 101.0)},
        reference={"HIT": (101.0, 99.0, 100.0), "MISS": (101.0, 99.0, 100.0)},
    )
    pairs = run_tag_verdicts(
        recs, VerdictParams(), snapshot_provider=snapshots, min_reference_symbols=1,
    )
    hit = {r.symbol: h for r, h in pairs}
    assert hit["HIT"] is True
    assert hit["MISS"] is False


def test_run_tag_verdicts_unknown_when_no_reference():
    recs = [CandidateTagRecord("NEW", ("VCP_DETECTED",), "20260604", "sha")]
    # NEW present in forward but absent from reference (new listing) → None
    snapshots = _snapshot_provider(
        forward={"NEW": (110.0, 95.0, 108.0)}, reference={"OTHER": (101.0, 99.0, 100.0)}
    )
    pairs = run_tag_verdicts(
        recs, VerdictParams(), snapshot_provider=snapshots, min_reference_symbols=1,
    )
    assert pairs[0][1] is None


def test_run_tag_verdicts_uses_shared_snapshot_provider():
    recs = [CandidateTagRecord("HIT", ("VCP_DETECTED",), "20260604", "sha")]

    def row(symbol: str, high: float, low: float, close: float) -> OhlcvSnapshotRow:
        return OhlcvSnapshotRow(symbol, close, high, low, close, 100_000_000.0, 1.0e12)

    snapshots = {
        "20260604": {"HIT": row("HIT", 110.0, 95.0, 108.0)},
        "20260602": {"HIT": row("HIT", 101.0, 99.0, 100.0)},
    }

    pairs = run_tag_verdicts(
        recs,
        VerdictParams(),
        snapshot_provider=lambda date: snapshots.get(date, {}),
        min_reference_symbols=1,
    )

    assert pairs[0][1] is True


# ── build_tag_report (per-tag lift) ──────────────────────────────────────────

def _rec(symbol, *tags):
    return CandidateTagRecord(symbol, tuple(tags), "20260604", "sha")


def test_build_tag_report_lift():
    # overall: 2 hits / 4 known = 0.5. WINNER tag (on the 2 hits) hit_rate 1.0 → lift 2.0;
    # LOSER tag (on the 2 misses) hit_rate 0.0 → lift 0.0.
    pairs = [
        (_rec("a", "WINNER"), True),
        (_rec("b", "WINNER"), True),
        (_rec("c", "LOSER"), False),
        (_rec("d", "LOSER"), False),
        (_rec("e", "UNK"), None),   # unknown excluded from rates
    ]
    rep = build_tag_report("KR_tag", pairs)
    assert rep.total_candidates == 5
    assert rep.known == 4
    assert rep.overall_hit_rate == 0.5
    by_tag = {t.tag: t for t in rep.per_tag}
    assert by_tag["WINNER"].hit_rate == 1.0 and by_tag["WINNER"].lift == 2.0
    assert by_tag["LOSER"].hit_rate == 0.0 and by_tag["LOSER"].lift == 0.0
    assert "UNK" not in by_tag        # unknown-forward candidate contributes no tag stats
    # sorted by lift desc → WINNER first
    assert rep.per_tag[0].tag == "WINNER"


def test_build_tag_report_dedups_repeated_tag_per_candidate():
    pairs = [(_rec("a", "X", "X"), True)]  # duplicate tag on one candidate counts once
    rep = build_tag_report("KR_tag", pairs)
    assert {t.tag: t.n for t in rep.per_tag}["X"] == 1


def test_build_tag_report_empty():
    rep = build_tag_report("KR_tag", [])
    assert rep.overall_hit_rate is None and rep.per_tag == ()


def test_build_tag_report_surfaces_unknown_git_shas_excluded():
    pairs = [
        (CandidateTagRecord("a", ("X",), "20260604", "shaA"), True),
        (CandidateTagRecord("b", ("X",), "20260604", "shaB"), None),  # unknown forward
    ]
    rep = build_tag_report("KR_tag", pairs, excluded_incomplete=3)
    assert rep.total_candidates == 2 and rep.known == 1 and rep.unknown == 1
    assert rep.excluded_incomplete == 3
    assert rep.git_shas == ("shaA", "shaB")   # mixed cohort surfaced, not hidden


# ── partition_by_forward_complete (incomplete forward = excluded) ─────────────

def test_partition_by_forward_complete():
    # now = 2026-06-05 12:00 KST (= 03:00 UTC). 06-04 past=complete; 06-05 today before
    # 15:30=incomplete; 06-06 future=incomplete.
    now = "2026-06-05T03:00:00+00:00"
    recs = [
        CandidateTagRecord("past", (), "20260604", "s"),
        CandidateTagRecord("today_partial", (), "20260605", "s"),
        CandidateTagRecord("future", (), "20260606", "s"),
    ]
    complete, incomplete = partition_by_forward_complete(recs, now, "KR")
    assert {r.symbol for r in complete} == {"past"}
    assert {r.symbol for r in incomplete} == {"today_partial", "future"}


def test_partition_today_after_close_is_complete():
    # now = 2026-06-05 16:00 KST (= 07:00 UTC), after the 15:30 close → today is complete
    now = "2026-06-05T07:00:00+00:00"
    recs = [CandidateTagRecord("today", (), "20260605", "s")]
    complete, incomplete = partition_by_forward_complete(recs, now, "KR")
    assert {r.symbol for r in complete} == {"today"} and incomplete == []


def test_pending_forward_is_excluded_not_scored_as_a_miss():
    """세션은 마감됐지만 아카이브가 아직 그 날을 수집하지 않았으면 PENDING이다(DK-18 S8-c).

    forward 스냅샷이 없는 날을 그대로 판정하면 "고가 미달 = miss"로 계상돼 tag lift 가 최근
    날짜만큼 비관 편향된다. 사유가 다른 두 제외(세션 미마감 vs 미수집)를 따로 세는지 잠근다.
    """
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
    from stockbot.learning.measurement.reject_tracker.verdict_runner import ArchiveForwardSource

    class _Q:
        """20260604 까지만 채워진 아카이브(= as-of 20260604)."""

        _KST = ZoneInfo("Asia/Seoul")
        _CAL = ("20260603", "20260604", "20260605")

        def _ts(self, d):
            return int(datetime.strptime(d, "%Y%m%d").replace(tzinfo=self._KST).timestamp())

        def trading_days(self, start_ts, end_ts, *, code="U001"):
            return [self._ts(d) for d in self._CAL if start_ts <= self._ts(d) <= end_ts]

        def cross_section(self, ts, *, market=None, instrument="ST", tradable_only=True):
            date = datetime.fromtimestamp(ts, self._KST).strftime("%Y%m%d")
            if date > "20260604" or market != "KOSPI":
                return []
            return [{
                "symbol": "AHIT", "open": 100.0, "high": 110.0, "low": 95.0, "close": 108.0,
                "volume": 1e8, "tradable": 1, "source": "krx", "market_cap": 1e12,
                "turnover": 1e11,
            }]

        def bars(self, *_a, **_k):
            return []

        def close(self):
            pass

    source = ArchiveForwardSource(ArchiveBarSource(query=_Q()))

    assert source.as_of == "20260604"
    assert source.is_pending("20260605") is True    # 세션 마감 O, 수집 X → PENDING
    assert source.is_pending("20260604") is False

    recs = [
        CandidateTagRecord("HIT", ("VCP_DETECTED",), "20260604", "sha"),
        CandidateTagRecord("PEND", ("VCP_DETECTED",), "20260605", "sha"),
    ]
    measurable = [r for r in recs if not source.is_pending(r.forward_date)]
    assert [r.symbol for r in measurable] == ["HIT"]  # PEND 는 miss(False)가 아니라 제외


def test_build_tag_report_measures_quality_swing_cohort_tags():
    # M1a 회귀 가드: tag_verdict는 화이트리스트 없이 모든 engine_votes 태그를 per-tag 측정한다
    # → S1/S3/S4/S7a cohort 태그(quality-swing)도 자동으로 forward lift 측정 대상이어야 한다.
    # (미래 누군가 tag_verdict에 태그 화이트리스트를 도입하면 cohort 측정이 조용히 끊기는 것 방지.)
    cohort_tags = [
        "STOCK_TREND_UPTREND", "STOCK_TREND_DOWNTREND",      # S1
        "LEVEL_CONFLUENCE_2", "LEVEL_CONFLUENCE_3",          # S3
        "REVERSAL_CANDLE_CONFIRMED", "CAPITULATION_VOLUME",  # S4
        "VALUE_PULLBACK_COHORT", "QUALITY_DIP_ONLY", "REVERSAL_ONLY",  # S7a
    ]
    # 각 cohort 태그를 단 hit candidate에 부착 → per_tag에 그 태그가 측정돼 나와야(lift 계산)
    pairs = [(_rec(f"s{i}", tag), True) for i, tag in enumerate(cohort_tags)]
    pairs.append((_rec("miss", "OTHER"), False))  # overall_rate < 1 만들기
    rep = build_tag_report("KR_quality_swing", pairs)
    measured = {t.tag for t in rep.per_tag}
    for tag in cohort_tags:
        assert tag in measured, f"cohort 태그 {tag}가 tag_verdict 측정에서 누락"


# --------------------------------------------------------------------------- #
# O-9(2026-07-19): edge 스위트 조립 — 분석층 4종+가설의 일일 EOD 배선 단위 검증
# --------------------------------------------------------------------------- #

def _edge_pairs():
    # 2일 x (treatment/control) 최소 코호트 — 각 measure_* 가 최소한 "표본부족 정직 산출"을 내는 크기.
    mk = CandidateTagRecord
    return [
        (mk("A1", ("SECTOR_LEADING",), "20260604", "sha"), True),
        (mk("B1", ("VCP_DETECTED",), "20260604", "sha"), False),
        (mk("A2", ("SECTOR_LEADING",), "20260605", "sha"), False),
        (mk("B2", ("VCP_DETECTED",), "20260605", "sha"), True),
    ]


def test_build_edge_analysis_sections_and_failsoft():
    from stockbot.learning.measurement.reject_tracker.tag_verdict import (
        build_edge_analysis,
        build_tag_report,
    )

    pairs = _edge_pairs()
    report = build_tag_report("KR_tag_verdict", pairs)
    day_breadth = {"20260604": "HEALTHY", "20260605": "DETERIORATING"}
    out = build_edge_analysis(pairs, report, day_breadth)
    # 5섹션 전부 존재 + 조립 메타. 소표본에서도 각 섹션은 dict/list(정직 산출) — error 필드 없어야 함.
    for key in ("tag_edges", "flow_edges", "sector_edge", "breadth_edge", "hypotheses"):
        assert key in out, key
        assert not (isinstance(out[key], dict) and "error" in out[key]), (key, out[key])
    assert out["generated_from"] == {"pairs": 4, "days": 2}
    assert out["label"].endswith("_edge_suite")
    # 가설 그리드 = 구조 config(all/topk) 기본 포함 + tag_verdict 증거 전달 형상.
    hyp = out["hypotheses"]
    assert "all" in hyp["configs"] and isinstance(hyp["significant_tags"], list)


def test_build_edge_analysis_section_error_is_surfaced_not_fatal(monkeypatch):
    # 한 섹션이 죽어도 나머지는 산출 + error 필드로 정직 표면화(무음 pass 금지·원칙 D).
    import stockbot.learning.measurement.reject_tracker.sector_cohort as sc
    from stockbot.learning.measurement.reject_tracker.tag_verdict import (
        build_edge_analysis,
        build_tag_report,
    )

    def _boom(*a, **k):
        raise RuntimeError("sector broke")

    monkeypatch.setattr(sc, "measure_sector_edge", _boom)
    pairs = _edge_pairs()
    out = build_edge_analysis(pairs, build_tag_report("KR_tag_verdict", pairs), {})
    assert out["sector_edge"] == {"error": "RuntimeError('sector broke')"}
    assert "error" not in out["tag_edges"]  # 나머지 섹션 생존


def test_load_day_breadth_maps_forward_date_to_scan_regime(tmp_path):
    from stockbot.learning.measurement.reject_tracker.tag_verdict import load_day_breadth

    f1 = tmp_path / "KR_PREMARKET_2026-06-04.json"
    _write_candidates(f1, trading_date="2026-06-04",
                      candidates=[{"symbol": "A", "engine_votes": []}])
    # provenance 에 market_regime 주입(라벨 = caller-sourced 계약).
    doc = json.loads(f1.read_text(encoding="utf-8"))
    doc["provenance"]["market_regime"] = "HEALTHY"
    f1.write_text(json.dumps(doc))
    f2 = tmp_path / "KR_PREMARKET_2026-06-05.json"
    _write_candidates(f2, created_at_utc="2026-06-04T23:00:00+00:00", trading_date="2026-06-05",
                      candidates=[{"symbol": "B", "engine_votes": []}])  # 라벨 없음 = None
    out = load_day_breadth([str(f1), str(f2)])
    assert out == {"20260604": "HEALTHY", "20260605": None}
