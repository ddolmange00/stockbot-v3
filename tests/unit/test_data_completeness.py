"""DAT-0 채움률 측정기 — 가동 생산자의 lake·런타임 산출물을 세고, 결손을 서로 다른 사실로 낸다.

커버리지: ① 세션별 계수(전부·일부·없음 → ok·partial_fill·absent_data, 창 끝 결손 = stale) ② ``lag_sessions``
가 그 축의 창만 앞당긴다 ③ 사건형(periodic) = 창 안 커밋 한 번 ④ 측정 불가(판독 실패·러너 배포 없음)는
``absent_imprint`` + ``errors`` — 0% 로 강등하지 않고 다른 축을 지우지 않는다 ⑤ 기준선 = 시장 달력 ⑥ 데스크가
읽는 ``data_completeness.v1`` 축 필드 ⑦ 실 lake(stockcore) 판독기 — 계보 표지·feature 행.
"""
from __future__ import annotations

from datetime import UTC, date, datetime
from decimal import Decimal
from pathlib import Path

import pytest

from stockbot.learning.measurement.data_completeness import (
    FRESHNESS_FRESH,
    FRESHNESS_NA,
    FRESHNESS_STALE,
    REASON_ABSENT_DATA,
    REASON_ABSENT_IMPRINT,
    REASON_PARTIAL_FILL,
    SCHEMA_VERSION,
    STATUS_OK,
    StockcoreProbe,
    build_data_completeness,
    calendar_sessions,
    format_completeness_summary,
)
from stockbot.market_data.data_requirements import axes_for

#: 2026-07-10(금) 21:00 KST — 국장 07-10 완료 · 미장(ET 08:00)은 07-09 까지 완료.
NOW = datetime(2026, 7, 10, 12, 0, tzinfo=UTC)
KR = calendar_sessions("KR", NOW, 6)
US = calendar_sessions("US", NOW, 6)
#: 데스크(`system_ext.rs` `AXIS_FIELDS`)가 읽는 축 필드.
_AXIS_FIELDS = ("id", "stage", "source", "status", "reason", "fill_rate", "attempted", "filled",
                "freshness_status", "last_seen_at")


class FakeProbe:
    """세션 집합으로 고정한 lake·런타임."""

    def __init__(
        self, days: set[str], *, runner: set[str] | None = None, broken: str = "",
        sets: dict[str, set[str]] | None = None,
    ) -> None:
        self.days = days
        self.runner = runner
        self.broken = broken
        self.sets = sets or {}  # per instrument feature set overrides of ``days``

    def _check(self, what: str) -> None:
        if what == self.broken:
            raise RuntimeError(f"{what} 판독 실패")

    def coverage(self, market, day):
        self._check("coverage")
        source = "krx_openapi" if market == "KR" else "kis_overseas_dailyprice"
        scope = "ALL" if market == "KR" else "LISTED:135:abcdef0123456789"
        return {(source, scope)} if day in self.days else set()

    def session_rows(self, market, start, end):
        rows = {d: (6000 if d in self.days else 135) for d in (KR if market == "KR" else US)}
        rows["2026-03-02"] = 6000  # the atlas has collected a full session within the reference year
        return rows

    def day_partition(self, market, timeframe, day):
        return day in self.days

    def market_feature_days(self, market, start, end):
        ids = ("kr_mkt_kospi", "kr_mkt_kospi_last", "kr_opt_k200_put_call", "kr_rate_ktb",
               "kr_mkt_fear_greed_kospi_daily", "kr_pgm_x", "kofia_credit_x", "us_breadth_member_count",
               "kr_breadth_all_member_count_close",
               "us_mkt_fear_greed_cnn", "us_idx_x", "cboe_vix", "cot_x")
        return {fid: {d for d in self.days if start <= d <= end} for fid in ids}

    def instrument_set_days(self, market, set_name, start, end):
        return {d for d in self.sets.get(set_name, self.days) if start <= d <= end}

    def events_committed_ns(self, market, source, years):
        latest = max(self.days) if self.days else None
        return int(datetime.fromisoformat(f"{latest}T12:00:00+00:00").timestamp()) * 10**9 if latest else None

    def runner_candidate_days(self, market, start, end):
        return None if self.runner is None else {d for d in self.runner if start <= d <= end}


def _axes(report) -> dict[str, dict]:
    return {row["id"]: row for row in report["axes"]}


def test_every_session_filled_is_ok_and_the_baseline_is_the_market_calendar() -> None:
    report = build_data_completeness(market="KR", probe=FakeProbe(set(KR), runner=set(KR)), now=NOW)
    assert report["schema_version"] == SCHEMA_VERSION
    assert report["window"]["baseline_session"] == "2026-07-10" == KR[-1]
    assert report["summary"]["gaps"] == 0
    rows = _axes(report)
    assert len(rows) == len(axes_for(market="KR"))
    session = rows["scan.kr_market_session"]
    assert (session["attempted"], session["filled"], session["freshness_status"]) == (5, 5, FRESHNESS_FRESH)
    assert session["window"] == KR[-5:]
    assert all(set(_AXIS_FIELDS) <= row.keys() for row in report["axes"])
    assert report["requirements"]["axes_without_producer"] == []


def test_a_job_writing_several_sets_is_filled_only_when_every_set_holds_the_session() -> None:
    # us_rank writes us_rank_amount/_fluct/_updown/_volsurge — none of them is called "us_rank"
    full = build_data_completeness(market="US", probe=FakeProbe(set(US), runner=set(US)), now=NOW)
    assert _axes(full)["scan.us_symbol_rankings"]["status"] == STATUS_OK
    one_missing = FakeProbe(set(US), runner=set(US), sets={"us_rank_fluct": set(US[:-2])})
    row = _axes(build_data_completeness(market="US", probe=one_missing, now=NOW))["scan.us_symbol_rankings"]
    assert row["reason"] == REASON_PARTIAL_FILL and 0 < row["filled"] < row["attempted"]


def test_lag_moves_only_that_axis_window() -> None:
    report = build_data_completeness(market="KR", probe=FakeProbe(set(KR[:-1]), runner=set(KR)), now=NOW)
    rows = _axes(report)
    # the daily close is collected the next morning: its window ends one session earlier — still whole
    assert rows["scan.kr_d1_board"]["window"] == KR[-6:-1] and rows["scan.kr_d1_board"]["status"] == STATUS_OK
    # the live session print has no lag: today's is missing → partial and stale
    live = rows["scan.kr_market_session"]
    assert (live["reason"], live["freshness_status"], live["last_seen_at"]) == (
        REASON_PARTIAL_FILL, FRESHNESS_STALE, KR[-2])


def test_nothing_collected_is_absent_data_and_periodic_axes_count_once() -> None:
    report = build_data_completeness(market="US", probe=FakeProbe(set(), runner=set()), now=NOW)
    rows = _axes(report)
    assert rows["scan.us_d1_cross_section"]["reason"] == REASON_ABSENT_DATA
    assert rows["scan.us_d1_cross_section"]["fill_rate"] == 0.0
    cot = rows["scan.us_cot"]
    assert (cot["attempted"], cot["reason"], cot["freshness_status"]) == (1, REASON_ABSENT_DATA, FRESHNESS_NA)
    ok = _axes(build_data_completeness(market="US", probe=FakeProbe({US[-2]}, runner=set()), now=NOW))
    assert ok["scan.us_cot"]["status"] == STATUS_OK and ok["scan.us_rights"]["status"] == STATUS_OK


def test_unmeasurable_is_absent_imprint_not_zero_and_spares_the_other_axes() -> None:
    report = build_data_completeness(market="KR", probe=FakeProbe(set(KR), broken="coverage"), now=NOW)
    rows = _axes(report)
    assert rows["scan.kr_d1_board"]["reason"] == REASON_ABSENT_IMPRINT
    assert rows["scan.kr_d1_board"]["fill_rate"] is None
    assert rows["scenario.kr_runner_discovery"]["reason"] == REASON_ABSENT_IMPRINT  # no deployment given
    assert rows["scan.kr_m1"]["status"] == STATUS_OK
    assert any("coverage 판독 실패" in e for e in report["errors"])
    assert any("러너 배포 인자" in e for e in report["errors"])
    text = format_completeness_summary(report)
    assert "[absent_imprint] 2축" in text


# ── 실 lake 판독기 ──────────────────────────────────────────────────────────────────────


def test_the_stockcore_probe_reads_lineage_markers_and_feature_rows(tmp_path: Path) -> None:
    stockcore = pytest.importorskip("stockcore")
    if not hasattr(stockcore, "bars_daily_panel"):
        pytest.skip("installed stockcore predates bars_daily_panel")
    from stockbot_io.jobs import ingest_bars
    from stockbot_io.normalize.bars import bars_row, coverage_marker, session_open_ns
    from stockbot_io.normalize.features import feature_row

    lake, features = tmp_path / "canonical", tmp_path / "features"
    day = "2026-07-09"
    rows = [bars_row(instrument_id="005930", market="KR", ts_ns=session_open_ns("KR", day),
                     prices={k: Decimal("70000") for k in ("open", "high", "low", "close")}, volume=1,
                     turnover=70000, pit_available_at_ns=session_open_ns("KR", day) + 10**13,
                     quality="HEALTHY", source_id="krx_openapi")]
    snapshot = ingest_bars.snapshot_for_commit(lake, "KR", "D1", day, rows, ["test"], None,
                                               extra_markers=[coverage_marker("D1", day, "krx_openapi", "ALL")])
    stockcore.lake_commit_bars(str(lake), "KR", "D1", day, snapshot.rows, writer_id="t",
                               source_revisions=snapshot.source_revisions, expected_prev=snapshot.expected_prev)
    ts = int(datetime(2026, 7, 9, tzinfo=UTC).timestamp()) * 10**9
    partition = stockcore.market_features_partition("KR", ts)
    stockcore.lake_commit_features(str(features), partition,
                                   [feature_row("KR", "kr_mkt_kospi", ts, ts + 10**12, kind="STAT", value=3000.0)],
                                   writer_id="t", source_revisions=["test"], expected_prev=0)
    probe = StockcoreProbe(lake, features)
    assert probe.coverage("KR", day) == {("krx_openapi", "ALL")}
    assert probe.coverage("KR", "2026-07-08") == set()
    assert probe.session_rows("KR", "2026-07-01", "2026-07-10") == {day: 1}
    assert probe.market_feature_days("KR", "2026-07-01", "2026-07-10") == {"kr_mkt_kospi": {day}}
    assert probe.day_partition("KR", "M1", day) is False
    assert probe.events_committed_ns("KR", "dart_ds005", [2026]) is None
    assert probe.runner_candidate_days("KR", day, day) is None
    assert date.fromisoformat(day) in {date.fromisoformat(d) for d in KR}
