"""DAT-0 채움률 측정기 — 가동 생산자의 lake·런타임 산출물을 세고, 결손을 서로 다른 사실로 낸다.

커버리지: ① 세션별 계수(전부·일부·없음 → ok·partial_fill·absent_data, 창 끝 결손 = stale) ② ``lag_sessions``
가 그 축의 창만 앞당긴다 ③ 사건형(periodic) = 창 안 커밋 한 번 ④ 측정 불가(판독 실패·러너 배포 없음)는
``absent_imprint`` + ``errors`` — 0% 로 강등하지 않고 다른 축을 지우지 않는다 ⑤ 기준선 = 시장 달력 ⑥ 데스크가
읽는 ``data_completeness.v1`` 축 필드 ⑦ 실 lake(stockcore) 판독기 — 계보 표지·feature 행.
"""
from __future__ import annotations

from datetime import UTC, date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import pytest

from stockbot.learning.measurement.data_completeness import (
    FRESHNESS_FRESH,
    FRESHNESS_NA,
    FRESHNESS_STALE,
    GROUP_PACKAGE,
    GROUP_PRODUCER,
    REASON_ABSENT_DATA,
    REASON_ABSENT_IMPRINT,
    REASON_ABSENT_PRODUCER,
    REASON_PARTIAL_FILL,
    REASON_RUNNER_DERIVED,
    SCHEMA_VERSION,
    STATUS_NOT_MEASURED,
    STATUS_OK,
    VERDICT_COMPLETE,
    VERDICT_GAP,
    VERDICT_UNKNOWN,
    StockcoreProbe,
    build_data_completeness,
    calendar_sessions,
    format_completeness_summary,
)
from stockbot.learning.measurement.package_requirements import (
    DEFAULT_PACKAGES,
    DeploymentView,
    RunnerRecords,
    load_package,
    read_runner_records,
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

    def d1_no_trade(self, market, start, end, instruments):
        return {}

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


#: 패키지 요구 절의 배포 유니버스.
_UNIVERSE = {"KR": frozenset({"005930", "000660", "035420"}), "US": frozenset({"AAPL", "MSFT"})}


class PackageProbe(FakeProbe):
    """FakeProbe + 패키지 요구 절 판독(배포·유니버스 일봉·분봉 시드·버킷·러너 기록)."""

    def __init__(self, days: set[str], *, minute_gap: dict[str, set[str]] | None = None,
                 records: RunnerRecords | None = None, view: DeploymentView | str | None = "default",
                 active: list[str] | None = None, **kw) -> None:
        super().__init__(days, **kw)
        self.minute_gap = minute_gap or {}  # day → instruments without minutes
        self.records = records
        self.active = active
        self.view = _view() if view == "default" else view

    def deployment(self):
        return self.view

    def d1_volumes(self, market, start, end, instruments):
        return {d: dict.fromkeys(instruments, 100) for d in self.days if start <= d <= end}

    def minute_instruments(self, market, day):
        return set(_UNIVERSE[market]) - self.minute_gap.get(day, set()) if day in self.days else set()

    def session_buckets(self, dataset, market, timeframe, day, instruments, buckets):
        return buckets if day in self.days else 0

    def runner_records(self, market, start, end, strategy_id):
        return self.records

    def active_packages(self):
        return self.active

    def listed(self, market, day, instruments):
        return set(instruments)

    def halted(self, market, start, end, instruments):
        return None


def _view(**change) -> DeploymentView:
    base = {
        "universe": _UNIVERSE, "lane_timeframes": frozenset({"H1", "M15", "M30"}), "lane_tape": {"KR": "M1"},
        "derived_facts": frozenset({"STRUCTURE.ZONES", "SESSION.ACTIVITY", "STRUCTURE.BREAKOUT", "HIDDEN_GEM.GRADE"}),
        "weekly_from_daily": True, "quotes_source": "LAKE", "quotes_buckets": 16,
        "tails": {"KR": ("S1", "M1"), "US": ("S1",)}, "accounts": {"KR-SHADOW-1": "KR", "US-SHADOW-1": "US"},
    }
    return DeploymentView(**{**base, **change})


#: S04 1.4.0 의 data_contract.required — 원문이 바뀌면 이 테스트가 red(리포트가 따라 바뀌었는지 확인할 신호).
_S04_REQUIRED = {
    "OHLCV.D1", "OHLCV.H1", "OHLCV.W1", "OHLCV.M15", "OHLCV.M30",
    "STRUCTURE.ZONES", "SESSION.ACTIVITY", "STRUCTURE.BREAKOUT",
}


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
    # Where the time went (lead 2026-10-14): every axis timed, the total, the peak stated or why not.
    timings = report["timings"]
    assert set(timings["axes_ms"]) == set(rows) and all(isinstance(ms, int) and ms >= 0 for ms in timings["axes_ms"].values())
    assert isinstance(timings["total_ms"], int) and timings["total_ms"] >= 0 and timings["package_ms"] is None
    assert timings["peak_rss_bytes"] is None or timings["peak_rss_bytes"] > 0
    assert timings["peak_rss_basis"]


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


# ── 패키지 요구 절(DAT-14) ─────────────────────────────────────────────────────────────────


def _records(observed: set[str], *, verdicts: int = 10, blocked: dict[str, dict[str, int]] | None = None,
             last_run: str | None = None) -> RunnerRecords:
    records = RunnerRecords(observed=set(observed), last_run=last_run or (max(observed) if observed else None))
    for day in observed:
        records.verdicts[day] = verdicts
        records.scenarios[day] = [1, 1, 0]
    for day, caps in (blocked or {}).items():
        for cap, n in caps.items():
            records.blocked[day][cap] = n
            records.blocked_states[day][cap]["STALE"] = n
    return records


def test_the_package_section_reads_the_required_inputs_from_the_package_toml(tmp_path: Path) -> None:
    package = load_package(DEFAULT_PACKAGES[0])
    assert {r.capability for r in package.requirements if r.required} == _S04_REQUIRED
    probe = PackageProbe(set(KR), records=_records(set(KR[-5:])), active=["S04_SWING_BREAKOUT@1.4.0=ACTIVE"])
    report = build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES)
    assert report["schema_version"] == SCHEMA_VERSION
    package_rows = [r for r in report["axes"] if r["group"] == GROUP_PACKAGE]
    assert {r["capability"] for r in package_rows if r["required"]} == _S04_REQUIRED
    assert all(set(_AXIS_FIELDS) <= row.keys() for row in report["axes"])
    rows = _axes(report)
    assert rows["pkg.OHLCV.D1"]["status"] == STATUS_OK and rows["pkg.OHLCV.D1"]["window"] == KR[-6:-1]
    assert (rows["pkg.OHLCV.H1"]["attempted"], rows["pkg.OHLCV.H1"]["filled"]) == (15, 15)  # 3 names x 5 sessions
    for cap in ("OHLCV.W1", "STRUCTURE.ZONES", "SESSION.ACTIVITY", "STRUCTURE.BREAKOUT"):
        assert rows[f"pkg.{cap}"]["reason"] == REASON_RUNNER_DERIVED  # no lake artifact: neither filled nor missing
        assert rows[f"pkg.{cap}"]["status"] == STATUS_NOT_MEASURED
        assert rows[f"runtime.{cap}"]["status"] == STATUS_OK
    assert rows["pkg.SECTOR_RS.MAP"]["reason"] == REASON_ABSENT_PRODUCER  # optional, the deployment derives none
    sessions = report["package"]["sessions"]
    assert {sessions[d]["verdict"] for d in KR[-5:-1]} == {VERDICT_COMPLETE}
    assert sessions[KR[-1]]["verdict"] == VERDICT_UNKNOWN  # the daily board lands the next morning (lag 1)
    assert report["package"]["runtime_active_note"] is None
    assert any("target = NONE" in line for line in report["package"]["not_applicable"])

    # one more required timeframe in the toml → one more axis, with no list in code to update
    extra = tmp_path / "strategy.toml"
    extra.write_text(package.source.read_text(encoding="utf-8").replace(
        "[[data_contract.optional]]",
        '[[data_contract.required]]\ncapability = "OHLCV.M5"\ntimeframe = "M5"\nwarmup_bars = 1\n'
        'max_staleness_ms = 450000\nauthority = "REQUIRED"\ntrigger = "EVENT"\n\n[[data_contract.optional]]', 1,
    ), encoding="utf-8")
    more = build_data_completeness(market="KR", probe=PackageProbe(set(KR), records=_records(set(KR[-5:]))),
                                   now=NOW, packages=(str(extra),))
    assert _axes(more)["pkg.OHLCV.M5"]["reason"] == REASON_ABSENT_PRODUCER  # the deployment rolls no M5 lane
    assert "OHLCV.M5" in more["package"]["sessions"][KR[-2]]["gap"]
    assert "runtime.OHLCV.M5" in _axes(more)


class StructuralProbe(PackageProbe):
    """KR 일봉: 005930 매일 · 000660 KR[-3] 상장(그 전 없음) · 035420 KR[-4] 뒤 정지(KR[-1] 아침 kr_status 58) ·
    000270 KR[-5] 뒤 상폐(마스터가 판정 못 함) · 068270 KR[-2] 하루 빠짐(마스터 판정 = 진짜 결손)."""

    UNIVERSE = frozenset({"005930", "000660", "035420", "000270", "068270"})

    def d1_volumes(self, market, start, end, instruments):
        bars = {
            "005930": KR, "000660": KR[-3:], "035420": KR[:-3], "000270": KR[:-4],
            "068270": [d for d in KR if d != KR[-2]],
        }
        out: dict[str, dict[str, int]] = {}
        for iid, days in bars.items():
            for d in days:
                if start <= d <= end:
                    out.setdefault(d, {})[iid] = 100
        return out

    def listed(self, market, day, instruments):
        return set(instruments) - ({"000270"} if day > KR[-5] else set())

    def halted(self, market, start, end, instruments):
        return {KR[-1]: {"035420"}}


class NoTradeProbe(StructuralProbe):
    """068270 의 KR[-2] 는 결손이 아니라 체결 없음(그 세션 행의 거래량 0 — d1-session 규칙 6 이 봉에서 뺀 세션)."""

    def d1_no_trade(self, market, start, end, instruments):
        return {KR[-2]: {"068270"}}


def test_a_session_nothing_traded_in_is_no_trade_not_a_gap() -> None:
    probe = NoTradeProbe(set(KR), view=_view(universe={"KR": StructuralProbe.UNIVERSE, "US": _UNIVERSE["US"]}))
    row = _axes(build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES))[
        "pkg.OHLCV.D1"
    ]
    day = row["per_date"][KR[-2]]
    assert (day["no_trade"], day["gap_first"], day["attempted"], day["filled"]) == (1, [], 2, 2)
    assert row["structural"]["no_trade"] == 1


def test_names_without_a_daily_bar_are_split_into_structural_classes_and_only_real_gaps_count() -> None:
    probe = StructuralProbe(set(KR), view=_view(universe={"KR": StructuralProbe.UNIVERSE, "US": _UNIVERSE["US"]}))
    report = build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES)
    row = _axes(report)["pkg.OHLCV.D1"]
    window = KR[-6:-1]  # lag 1
    assert row["window"] == window
    by_day = row["per_date"]
    # KR[-6]: 000660 not listed yet (prelisting) — every other name has its bar
    assert by_day[KR[-6]] == {"attempted": 4, "filled": 4, "prelisting": 1, "halted": 0, "delisted": 0,
                              "no_trade": 0, "gap_first": []}
    # KR[-4]: 000660 still before its first bar; 000270 after its last bar and the master no longer lists it
    assert (by_day[KR[-4]]["prelisting"], by_day[KR[-4]]["delisted"]) == (1, 1)
    # KR[-3]: 035420 has had no bar since and is halted at the next status observation → halted, not a gap
    assert (by_day[KR[-3]]["halted"], by_day[KR[-3]]["attempted"]) == (1, 3)
    # KR[-2]: 068270 misses one day while the master lists it → the only real gap
    assert by_day[KR[-2]]["gap_first"] == ["068270"]
    assert (by_day[KR[-2]]["attempted"], by_day[KR[-2]]["filled"]) == (3, 2)
    assert row["reason"] == REASON_PARTIAL_FILL
    assert row["structural"] == {"prelisting": 3, "halted": 2, "delisted": 3, "no_trade": 0}
    sessions = report["package"]["sessions"]
    assert "OHLCV.D1" not in sessions[KR[-3]]["gap"] and "OHLCV.D1" in sessions[KR[-2]]["gap"]


def test_a_session_missing_one_required_timeframe_is_a_partial_package_axis_and_a_gap_session() -> None:
    gap_day = KR[-3]
    probe = PackageProbe(set(KR), minute_gap={gap_day: {"000660"}}, records=_records(set(KR[-5:])))
    report = build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES)
    rows = _axes(report)
    for tf in ("H1", "M15", "M30"):  # the three lanes roll up from the same minutes
        row = rows[f"pkg.OHLCV.{tf}"]
        assert row["reason"] == REASON_PARTIAL_FILL and row["per_date"][gap_day] == {"attempted": 3, "filled": 2}
    assert rows["pkg.OHLCV.D1"]["status"] == STATUS_OK
    day = report["package"]["sessions"][gap_day]
    assert day["verdict"] == VERDICT_GAP and day["gap"] == ["OHLCV.H1", "OHLCV.M15", "OHLCV.M30"]
    assert day["cells"]["OHLCV.H1"]["lake"] == "partial"
    # the whole session without minutes is "missing", not a lower fill rate only
    none = PackageProbe(set(KR), minute_gap={gap_day: set(_UNIVERSE["KR"])}, records=_records(set(KR[-5:])))
    cells = build_data_completeness(market="KR", probe=none, now=NOW, packages=DEFAULT_PACKAGES)["package"]
    assert cells["sessions"][gap_day]["cells"]["OHLCV.M15"]["lake"] == "missing"


def test_runner_absent_leaves_runtime_and_manage_axes_absent_imprint_with_the_reason() -> None:
    probe = PackageProbe(set(KR), records=_records(set(), last_run="2026-06-30"))
    report = build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES)
    runtime = [r for r in report["axes"] if r["id"].startswith("runtime.")]
    assert runtime and all(r["reason"] == REASON_ABSENT_IMPRINT and r["fill_rate"] is None for r in runtime)
    assert all("러너 미가동" in r["note"] and "2026-06-30" in r["note"] for r in runtime)
    assert {r["stage"] for r in runtime} >= {"entry", "manage", "scenario"}
    assert _axes(report)["runtime.manage_inputs"]["stage"] == "manage"
    # the lake inputs are still measured; the runner-derived ones are unknown, not complete
    assert report["package"]["sessions"][KR[-2]]["verdict"] == VERDICT_UNKNOWN
    assert "SESSION.ACTIVITY" in report["package"]["sessions"][KR[-2]]["unknown"]
    # no deployment arguments → the same, with that reason
    plain = build_data_completeness(market="KR", probe=PackageProbe(set(KR)), now=NOW, packages=DEFAULT_PACKAGES)
    assert "러너 배포 인자" in _axes(plain)["runtime.OHLCV.D1"]["note"]


def test_blocked_verdicts_make_the_runtime_axis_partial_and_the_session_a_gap() -> None:
    day = KR[-2]
    records = _records({day}, blocked={day: {"SESSION.ACTIVITY": 4}})
    records.tape_age[day] = 1
    report = build_data_completeness(market="KR", probe=PackageProbe(set(KR), records=records), now=NOW,
                                     packages=DEFAULT_PACKAGES)
    rows = _axes(report)
    activity = rows["runtime.SESSION.ACTIVITY"]
    assert (activity["attempted"], activity["filled"], activity["reason"]) == (10, 6, REASON_PARTIAL_FILL)
    assert activity["per_date"][day]["blocked_states"] == {"STALE": 4}
    assert activity["per_date"][KR[-1]] == {"attempted": 0, "filled": 0, "runner": "absent"}
    assert (rows["runtime.tape_age"]["filled"], rows["runtime.tape_age"]["attempted"]) == (9, 10)
    zones = rows["runtime.STRUCTURE.ZONES"]  # all usable, but the last session ran no runner
    assert (zones["filled"], zones["freshness_status"]) == (10, FRESHNESS_STALE)
    assert report["package"]["sessions"][day]["verdict"] == VERDICT_GAP
    assert report["package"]["sessions"][day]["gap"] == ["SESSION.ACTIVITY"]


def test_package_axes_without_a_deployment_are_not_measurable_and_a_registry_mismatch_is_named() -> None:
    probe = PackageProbe(set(KR), view=None, active=["S04_SWING_BREAKOUT@1.0.0=ACTIVE"])
    report = build_data_completeness(market="KR", probe=probe, now=NOW, packages=DEFAULT_PACKAGES)
    rows = _axes(report)
    assert rows["pkg.OHLCV.D1"]["reason"] == REASON_ABSENT_IMPRINT and rows["pkg.OHLCV.D1"]["fill_rate"] is None
    assert rows["pkg.OHLCV.H1"]["reason"] == REASON_ABSENT_IMPRINT
    assert "deploy.quotes" not in rows
    assert "S04_SWING_BREAKOUT@1.4.0" in report["package"]["runtime_active_note"]
    # the producer axes are untouched and still the same rows as before
    producer = [r for r in report["axes"] if r["group"] == GROUP_PRODUCER]
    assert len(producer) == len(axes_for(market="KR"))
    assert build_data_completeness(market="KR", probe=FakeProbe(set(KR)), now=NOW)["package"] is None
    assert "패키지 S04_SWING_BREAKOUT@1.4.0" in format_completeness_summary(report)


def test_the_runtime_reader_counts_verdicts_blocks_and_scenarios_of_one_market_and_strategy(tmp_path: Path) -> None:
    import json
    import sqlite3

    db = tmp_path / "runtime.sqlite"
    conn = sqlite3.connect(db)
    conn.executescript(
        "PRAGMA user_version = 10;"
        "CREATE TABLE decision_run (run_id TEXT, account_id TEXT, opened_at_ns INTEGER);"
        "CREATE TABLE no_trade_record (candidate_id TEXT, decided_at_ns INTEGER, record_json TEXT);"
        "CREATE TABLE decision_tape_link (run_id TEXT, link_id TEXT, kind TEXT);"
        "CREATE TABLE candidate_record (instrument_id TEXT, strategy_id TEXT, strategy_version TEXT, record_json TEXT);"
        "CREATE TABLE position_state (position_id TEXT, account_id TEXT);"
    )
    at = int(datetime(2026, 7, 9, 1, 0, tzinfo=UTC).timestamp()) * 10**9  # 10:00 KST
    pkg = {"strategy_package_id": "S04_SWING_BREAKOUT", "package_version": "1.0.0"}

    def verdict(iid: str, reasons: list[str], condition: str, package: dict = pkg) -> tuple:
        return ("c", at, json.dumps({"instrument_id": iid, "reasons": reasons, "missing_condition": condition,
                                     "strategy_package": package}))

    conn.executemany("INSERT INTO decision_run VALUES (?,?,?)", [
        ("run:KR-SHADOW-1:2026-07-09", "KR-SHADOW-1", at), ("run:US-SHADOW-1:2026-07-08", "US-SHADOW-1", at)])
    conn.executemany("INSERT INTO no_trade_record VALUES (?,?,?)", [
        verdict("005930", ["DATA_NOT_READY"], "blocked required capabilities: OHLCV.H1=MISSING, SESSION.ACTIVITY=STALE"),
        verdict("000660", ["DATA_NOT_READY"], "market event 9000000000ns old, new risk stops at 5000000000ns"),
        verdict("035420", ["ENTRY_NOT_TRIGGERED"], ""),
        verdict("AAPL", ["DATA_NOT_READY"], "blocked required capabilities: OHLCV.D1=MISSING"),  # the other market
        verdict("005930", ["DATA_NOT_READY"], "blocked required capabilities: OHLCV.D1=MISSING",
                {"strategy_package_id": "ACC_HIDDEN_GEM"}),  # another strategy
    ])
    conn.executemany("INSERT INTO decision_tape_link VALUES (?,?,?)", [
        ("run:KR-SHADOW-1:2026-07-09", "entry:005930:S04_SWING_BREAKOUT@1.0.0:D1_BREAKOUT:DAYS:1@1", "ENTRY_PM_INTENT"),
        ("run:KR-SHADOW-1:2026-07-09", "SCN:005930:S04_SWING_BREAKOUT@1.0.0", "SCENARIO_REVISION"),
    ])
    scenario = {"ready_at_ns": at, "scenario": {"coordinates": {"entry": {"raw": 1}, "stop": {"raw": 1}, "target": None}}}
    conn.execute("INSERT INTO candidate_record VALUES (?,?,?,?)",
                 ("005930", "S04_SWING_BREAKOUT", "1.0.0", json.dumps(scenario)))
    conn.commit()
    conn.close()
    instruments = {"005930": "KR", "000660": "KR", "035420": "KR", "AAPL": "US"}
    accounts = {"KR-SHADOW-1": "KR", "US-SHADOW-1": "US"}
    read = read_runner_records(db, market="KR", start="2026-07-06", end="2026-07-10", strategy_id="S04_SWING_BREAKOUT",
                               instruments=instruments, accounts=accounts, supported_versions=(10,))
    day = "2026-07-09"
    assert read.observed == {day} and read.last_run == day
    assert read.verdicts == {day: 4}  # three records + one entry intent; the other market/strategy are not ours
    assert dict(read.blocked[day]) == {"OHLCV.H1": 1, "SESSION.ACTIVITY": 1}
    assert dict(read.blocked_states[day]["SESSION.ACTIVITY"]) == {"STALE": 1}
    assert read.tape_age == {day: 1}
    assert read.scenarios == {day: [1, 1, 0]} and read.positions == 0 and read.versions == {"1.0.0"}
    with pytest.raises(RuntimeError):
        read_runner_records(db, market="KR", start=day, end=day, strategy_id="S04_SWING_BREAKOUT",
                            instruments=instruments, accounts=accounts, supported_versions=(11,))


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
    # the package section's reads
    assert probe.d1_volumes("KR", day, day, frozenset({"005930", "000660"})) == {day: {"005930": 1}}
    assert probe.minute_instruments("KR", day) == set()
    assert probe.session_buckets("quotes", "KR", "S1", day, frozenset({"005930"}), 16) == 0
    assert probe.deployment() is None and probe.runner_records("KR", day, day, "S04_SWING_BREAKOUT") is None
    assert probe.active_packages() is None
    assert probe.halted("KR", day, day, frozenset({"005930"})) == {}  # no kr_status rows committed
    assert probe.halted("US", day, day, frozenset({"AAPL"})) is None  # no US halt source
    with pytest.raises(RuntimeError):  # no symbol master: the D1 axis falls back to "after the last bar"
        probe.listed("KR", day, frozenset({"005930"}))


def test_the_feature_day_aggregates_answer_as_the_row_reads(tmp_path: Path) -> None:
    """Memory inventory #18 (lead 2026-10-14): the probe's feature reads go through ``stockcore.features_*_days`` and
    answer what the old whole-partition dict reads answered — those reads are kept here verbatim as the oracle."""
    stockcore = pytest.importorskip("stockcore")
    if not hasattr(stockcore, "features_feature_days"):
        pytest.skip("installed stockcore predates the feature day aggregates")
    from stockbot_io.normalize.features import feature_row

    from stockbot.learning.measurement.data_completeness import (
        KR_STATUS_FEATURE,
        KR_STATUS_HALTED_CODE,
    )

    features = tmp_path / "features"
    kst = timezone(timedelta(hours=9))

    def at(day: str, hour: int, minute: int = 0) -> int:
        y, m, d = (int(x) for x in day.split("-"))
        return int(datetime(y, m, d, hour, minute, tzinfo=UTC).timestamp()) * 10**9

    # market features: a on 07-08 and 07-09 (MISSING), b at 23:30 UTC 07-09 (the UTC day, not Korea's) and 07-10
    market_rows = [
        feature_row("KR", "kr_mkt_a", at("2026-07-08", 6), at("2026-07-08", 7), kind="STAT", value=1.0),
        feature_row("KR", "kr_mkt_a", at("2026-07-09", 6), at("2026-07-09", 7), kind="STAT", value=None),
        feature_row("KR", "kr_mkt_b", at("2026-07-09", 23, 30), at("2026-07-09", 23, 40), kind="STAT", value=2.0),
        feature_row("KR", "kr_mkt_b", at("2026-07-10", 6), at("2026-07-10", 7), kind="STAT", value=3.0),
    ]
    month = at("2026-07-09", 0)
    market_partition = stockcore.market_features_partition("KR", month)
    stockcore.lake_commit_features(str(features), market_partition, market_rows, writer_id="t",
                                   source_revisions=["test"], expected_prev=0)

    def status(iid: str, ts: int, value: float | None, feature: str = KR_STATUS_FEATURE) -> dict:
        return {**feature_row("KR", feature, ts, ts + 60 * 10**9, kind="STAT", value=value), "instrument_id": iid}

    # kr_status: halted (58) at 23:30 UTC 07-08 = 08:30 KST 07-09; another value; a MISSING row; another feature at 58
    status_rows = [
        status("KR-000000123", at("2026-07-08", 23, 30), KR_STATUS_HALTED_CODE),
        status("KR-000000456", at("2026-07-08", 23, 30), 0.0),
        status("KR-000000789", at("2026-07-09", 23, 30), None),
        status("KR-000000456", at("2026-07-09", 23, 30), KR_STATUS_HALTED_CODE, feature="kr_status__other_code"),
    ]
    status_partition = stockcore.instrument_features_partition("KR", "kr_status", month)
    stockcore.lake_commit_features(str(features), status_partition, status_rows, writer_id="t",
                                   source_revisions=["test"], expected_prev=0)

    def old_rows(partition: str) -> list[dict]:
        current = stockcore.lake_current_generation(str(features), "features", partition)
        if current is None:
            return []
        read = stockcore.lake_read_features(str(features), partition)
        assert not read["quarantined"] and read["generation"] == current
        return read["rows"]

    def utc_day(ts_ns: int) -> str:
        return datetime.fromtimestamp(ts_ns / 10**9, UTC).date().isoformat()

    start, end = "2026-07-08", "2026-07-09"
    old_market: dict[str, set[str]] = {}
    for row in old_rows(market_partition):
        day = utc_day(int(row["ts_ns"]))
        if start <= day <= end and row.get("quality") != "MISSING":
            old_market.setdefault(str(row["feature_id"]), set()).add(day)
    old_set = {utc_day(int(r["ts_ns"])) for r in old_rows(status_partition) if start <= utc_day(int(r["ts_ns"])) <= end}
    old_seen: set[str] = set()
    old_halted: dict[str, set[str]] = {}
    for row in old_rows(status_partition):
        day = datetime.fromtimestamp(int(row["ts_ns"]) / 10**9, kst).date().isoformat()
        if not start <= day <= end or row.get("feature_id") != KR_STATUS_FEATURE:
            continue
        old_seen.add(day)
        if row.get("quality") != "MISSING" and row.get("value") == KR_STATUS_HALTED_CODE:
            old_halted.setdefault(day, set()).add(str(row["instrument_id"]))

    probe = StockcoreProbe(tmp_path / "canonical", features)
    assert probe.market_feature_days("KR", start, end) == old_market == {"kr_mkt_a": {start}, "kr_mkt_b": {end}}
    assert probe.instrument_set_days("KR", "kr_status", start, end) == old_set == {start, end}
    read = stockcore.features_value_days(str(features), status_partition, KR_STATUS_FEATURE, KR_STATUS_HALTED_CODE,
                                         start, end, utc_offset_s=9 * 3600)
    assert read["seen"] == old_seen == {end}
    assert read["matched"] == old_halted == {end: {"KR-000000123"}}
    # nothing committed = None (the old read's empty list); a bad date or offset is refused
    empty = stockcore.instrument_features_partition("KR", "kr_status", at("2026-05-01", 0))
    assert stockcore.features_set_days(str(features), empty, start, end) is None
    assert stockcore.features_value_days(str(features), empty, KR_STATUS_FEATURE, 58.0, start, end) is None
    with pytest.raises(ValueError):
        stockcore.features_set_days(str(features), status_partition, "07/08/2026", end)
    with pytest.raises(ValueError):
        stockcore.features_set_days(str(features), status_partition, start, end, utc_offset_s=10**6)
