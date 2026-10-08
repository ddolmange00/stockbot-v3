"""DAT-14 패키지 준비도 — 러너 판정(``package_readiness.v1``)을 패키지 × capability × 종목 수로 접는다.

커버리지: ① 필수 capability 결손 = NOT_READY + 사유 + 신규 진입 차단(HOLD_NEW_ENTRY) ② 선택 결손 = DEGRADE 만(진입
가능) ③ stale·unknown 은 READY 가 아니고, 탐침이 따라잡지 못했으면 아무것도 세지 않는다(모름) ④ 세션 테이프
capability 는 lake 결손과 따로 센다 ⑤ lake 구조 사유(정지)는 사유만 바꾸고 판정은 그대로 ⑥ 리포트는 최근 **완료**
세션의 개장 전을 잰다 — 주말·장중 미완료 세션은 대상이 아니다 ⑦ 탐침이 없으면 not_measured(0 아님).
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.learning.measurement import package_readiness as pr
from stockbot.learning.measurement.data_completeness import (
    StockcoreProbe,
    build_data_completeness,
    format_completeness_summary,
)
from stockbot.learning.measurement.package_requirements import DEFAULT_PACKAGES
from tests.unit.test_data_completeness import KR, NOW, PackageProbe, _view

_KST_0855 = "T08:55:00+09:00"
S04 = "S04_SWING_BREAKOUT"


def _line(cap: str, *, required: bool = True, available: bool = True, quality: str = "HEALTHY",
          age: dict[str, Any] | None = None, warm: bool = True, route: str | None = "r",
          occurred: int | None = 1_791_000_000_000_000_000, warmup: int = 1) -> dict[str, Any]:
    return {
        "capability": cap, "required": required, "available": available, "quality": quality,
        "view_quality": None if route is None else "HEALTHY", "warm": warm,
        "observations": 300 if warm else 3, "warmup_bars": warmup, "max_staleness_ms": 5_400_000,
        "age": age or {"kind": "SESSION", "ns": 0},
        "fact_route": route, "fact_provider": None if route is None else "LAKE_D1",
        "fact_occurred_at_ns": None if route is None else occurred,
    }


def _ready() -> dict[str, dict[str, Any]]:
    caps = ("OHLCV.D1", "OHLCV.H1", "OHLCV.W1", "OHLCV.M15", "OHLCV.M30", "STRUCTURE.ZONES",
            "SESSION.ACTIVITY", "STRUCTURE.BREAKOUT")
    lines = {c: _line(c) for c in caps}
    lines["SECTOR_RS.MAP"] = _line("SECTOR_RS.MAP", required=False)
    return lines


def _instrument(iid: str, lines: dict[str, dict[str, Any]]) -> dict[str, Any]:
    blocked = [c for c, line in lines.items() if line["required"] and not line["available"]]
    degraded = [c for c, line in lines.items() if not line["required"] and not line["available"]]
    return {"instrument": iid, "market": "KR", "packages": [{
        "strategy_id": S04, "version": "1.4.0", "steps": True, "not_ready": None,
        "on_required_missing": "HOLD_NEW_ENTRY", "on_optional_missing": "DEGRADE_GRADE",
        "blocked": blocked, "degraded_optional": degraded, "capabilities": list(lines.values()),
    }]}


def _report(*instruments: dict[str, Any], caught_up: bool = True) -> dict[str, Any]:
    return {"schema": pr.REPORT_SCHEMA, "shadow_config_sha256": "ab" * 32, "at_ns": 0, "boot_at_ns": 0,
            "ticks": 600, "caught_up": caught_up, "packages_not_ready": {}, "market": "KR",
            "instruments": list(instruments)}


def _summarize(report: dict[str, Any], structural: dict[str, str] | None = None) -> dict[str, Any]:
    return pr.summarize(report, market="KR", session="2026-10-07", prior_session="2026-10-06",
                        at=datetime(2026, 10, 6, 23, 55, tzinfo=UTC), structural=structural or {})


def test_a_missing_required_capability_blocks_new_entry_with_its_reason_and_first_gap() -> None:
    stale = _ready()
    stale["OHLCV.H1"] = _line("OHLCV.H1", available=False, quality="STALE",
                              age={"kind": "SESSION", "ns": 390 * 60 * 10**9}, route="kr-h1",
                              occurred=1_790_920_800_000_000_000)  # 2026-10-02 15:00 KST
    cold = _ready()
    cold["OHLCV.D1"] = _line("OHLCV.D1", available=False, quality="MISSING", warm=False, warmup=252)
    cold["STRUCTURE.ZONES"] = _line("STRUCTURE.ZONES", available=False, quality="MISSING",
                                    age={"kind": "SESSION", "ns": 0}, route=None)
    block = _summarize(_report(_instrument("005930", _ready()), _instrument("000660", stale),
                               _instrument("035420", cold)))
    assert block["status"] == pr.STATUS_OK
    slot = block["packages"][f"{S04}@1.4.0"]
    assert slot["instruments"] == {"total": 3, "entry_eligible": 1, "blocked": 2, "awaiting_live_tape": 0,
                                   "lake_ready": 1, "unknown": 0}
    h1 = slot["capabilities"]["OHLCV.H1"]
    assert (h1["verdict"], h1["ready"], h1["not_ready"], h1["reasons"]) == (pr.NOT_READY, 2, 1, {"stale": 1})
    assert (h1["blocks_new_entry"], h1["action_when_missing"]) == (True, "HOLD_NEW_ENTRY")
    gap = h1["first_gap"]
    assert (gap["instrument"], gap["source"], gap["session"], gap["quality"]) == (
        "000660", "kr-h1", "2026-10-02", "STALE")
    # D1 short of its 252 bars: the daily lane and the zones its producer has not published yet
    assert slot["capabilities"]["OHLCV.D1"]["reasons"] == {"insufficient_warmup": 1}
    assert slot["capabilities"]["STRUCTURE.ZONES"]["reasons"] == {"insufficient_warmup": 1}
    assert slot["capabilities"]["OHLCV.M15"]["verdict"] == pr.READY
    line = pr.summary_line(block)["packages"][f"{S04}@1.4.0"]
    assert line["not_ready_required"] == ["OHLCV.D1", "OHLCV.H1", "STRUCTURE.ZONES"]
    assert line["degraded_optional"] == []


def test_an_optional_capability_missing_degrades_the_grade_and_never_blocks() -> None:
    lines = _ready()
    lines["SECTOR_RS.MAP"] = _line("SECTOR_RS.MAP", required=False, available=False, quality="MISSING",
                                   age={"kind": "NO_STATE"}, route=None)
    block = _summarize(_report(_instrument("005930", lines), _instrument("000660", lines)))
    slot = block["packages"][f"{S04}@1.4.0"]
    assert slot["instruments"]["entry_eligible"] == 2 and slot["instruments"]["blocked"] == 0
    sector = slot["capabilities"]["SECTOR_RS.MAP"]
    assert (sector["verdict"], sector["blocks_new_entry"], sector["action_when_missing"]) == (
        pr.NOT_READY, False, "DEGRADE_GRADE")
    assert sector["reasons"] == {"unbound": 2}
    line = pr.summary_line(block)["packages"][f"{S04}@1.4.0"]
    assert (line["not_ready_required"], line["degraded_optional"]) == ([], ["SECTOR_RS.MAP"])


def test_stale_and_unknown_are_never_ready_and_an_unfinished_boot_counts_nothing() -> None:
    lines = _ready()
    lines["OHLCV.W1"] = _line("OHLCV.W1", available=False, quality="MISSING", age={"kind": "UNKNOWN"})
    lines["OHLCV.M30"] = _line("OHLCV.M30", available=False, quality="STALE", age={"kind": "PRIOR_SESSION"})
    slot = _summarize(_report(_instrument("005930", lines)))["packages"][f"{S04}@1.4.0"]
    assert slot["capabilities"]["OHLCV.W1"]["reasons"] == {"unknown": 1}
    assert slot["capabilities"]["OHLCV.M30"]["reasons"] == {"stale": 1}
    assert slot["instruments"]["blocked"] == 1 and slot["instruments"]["entry_eligible"] == 0

    unfinished = _summarize(_report(_instrument("005930", _ready()), caught_up=False))
    assert unfinished["status"] == pr.STATUS_NOT_MEASURED
    slot = unfinished["packages"][f"{S04}@1.4.0"]
    assert slot["instruments"] == {"total": 1, "entry_eligible": 0, "blocked": 0, "awaiting_live_tape": 0,
                                   "lake_ready": 0, "unknown": 1}
    assert {row["verdict"] for row in slot["capabilities"].values()} == {None}
    assert all(row["ready"] == 0 for row in slot["capabilities"].values())


def test_a_daily_month_not_readable_at_the_instant_is_not_measured_never_source_missing() -> None:
    """2026-10-08: the US probe judged a pre-open after the lake rewrote the month — read as of the
    instant at the generation then committed; when that generation is gone the block is not measured."""
    missing = _ready()
    missing["OHLCV.D1"] = _line("OHLCV.D1", available=False, quality="MISSING")
    read = {"market": "KR", "partition": "market=KR/tf=D1/period=2026-10", "current_generation": 113,
            "current_committed_at_ns": 2, "read_generation": 92, "read_committed_at_ns": 1, "not_measured": None}
    report = _report(_instrument("005930", _ready()))
    report["daily_history"] = [read, {**read, "market": "US"}]
    block = _summarize(report)
    assert block["status"] == pr.STATUS_OK and block["reason"] is None
    assert block["daily_history"] == [read], "the generation read in CURRENT's place, this market's"

    gone = {**read, "read_generation": None, "read_committed_at_ns": None,
            "not_measured": "no generation committed by the instant is on disk"}
    report = _report(_instrument("005930", missing))
    report["daily_history"] = [gone]
    block = _summarize(report)
    assert block["status"] == pr.STATUS_NOT_MEASURED
    assert "market=KR/tf=D1/period=2026-10" in block["reason"] and "no generation" in block["reason"]
    slot = block["packages"][f"{S04}@1.4.0"]
    assert slot["instruments"]["unknown"] == 1 and slot["instruments"]["blocked"] == 0
    assert all(not row["reasons"] for row in slot["capabilities"].values()), "never source_missing"


def test_a_session_tape_capability_before_the_open_is_awaiting_the_tape_not_a_lake_gap() -> None:
    lines = _ready()
    # As the real boot judges it (2026-10-07 08:55 KST probe): no fact, so no age — UNKNOWN, MISSING.
    lines["SESSION.ACTIVITY"] = _line("SESSION.ACTIVITY", available=False, quality="MISSING",
                                      age={"kind": "UNKNOWN"}, route=None)
    slot = _summarize(_report(_instrument("005930", lines)))["packages"][f"{S04}@1.4.0"]
    assert slot["instruments"]["awaiting_live_tape"] == 1 and slot["instruments"]["lake_ready"] == 1
    assert slot["instruments"]["entry_eligible"] == 0 and slot["instruments"]["blocked"] == 0
    assert slot["capabilities"]["SESSION.ACTIVITY"]["reasons"] == {"live_tape_only": 1}


def test_a_halted_prior_session_names_the_cause_and_stays_not_ready() -> None:
    lines = _ready()
    lines["OHLCV.H1"] = _line("OHLCV.H1", available=False, quality="STALE", age={"kind": "SESSION", "ns": 10**14})
    slot = _summarize(_report(_instrument("035420", lines)), {"035420": pr.REASON_HALTED})[
        "packages"][f"{S04}@1.4.0"]
    assert slot["capabilities"]["OHLCV.H1"]["reasons"] == {"halted": 1}
    assert slot["capabilities"]["OHLCV.H1"]["verdict"] == pr.NOT_READY
    assert slot["instruments"]["blocked"] == 1


class ReadinessProbe(PackageProbe):
    """PackageProbe + 준비도 탐침: 불린 시각을 적고 모든 종목 READY 를 돌려준다."""

    def __init__(self, *args: Any, **kw: Any) -> None:
        super().__init__(*args, **kw)
        self.calls: list[tuple[str, datetime, list[str]]] = []

    def package_readiness(self, market, at, packages):
        self.calls.append((market, at, [p.ref for p in packages]))
        return _report(*(_instrument(iid, _ready()) for iid in sorted(self.view.universe[market])))


def _probe_at(now: datetime) -> tuple[ReadinessProbe, dict[str, Any]]:
    probe = ReadinessProbe(set(KR))
    report = build_data_completeness(market="KR", probe=probe, now=now, packages=DEFAULT_PACKAGES)
    return probe, report


def test_the_report_judges_the_latest_completed_session_just_before_its_open() -> None:
    probe, report = _probe_at(NOW)  # Friday 2026-07-10 21:00 KST: 07-10 is complete
    assert probe.calls == [("KR", datetime.fromisoformat(f"2026-07-10{_KST_0855}"), list(DEFAULT_PACKAGES))]
    ready = report["package"]["readiness"]
    assert (ready["status"], ready["session"], ready["prior_session"]) == (pr.STATUS_OK, "2026-07-10", KR[-2])
    assert report["summary"]["package_readiness"]["packages"][f"{S04}@1.4.0"]["entry_eligible"] == 3
    assert "진입 가능 3 · 차단 0" in format_completeness_summary(report)

    # The weekend is no session: Saturday still judges Friday.
    probe, _ = _probe_at(datetime(2026, 7, 11, 3, 0, tzinfo=UTC))
    assert probe.calls[0][1] == datetime.fromisoformat(f"2026-07-10{_KST_0855}")
    # Friday 12:00 KST: Friday's session is not complete — Thursday is judged, Friday is not counted.
    probe, report = _probe_at(datetime(2026, 7, 10, 3, 0, tzinfo=UTC))
    assert probe.calls[0][1] == datetime.fromisoformat(f"2026-07-09{_KST_0855}")
    assert report["package"]["readiness"]["session"] == "2026-07-09"


def test_without_a_probe_the_readiness_is_not_measured_never_zero(tmp_path: Path) -> None:
    report = build_data_completeness(market="KR", probe=PackageProbe(set(KR)), now=NOW, packages=DEFAULT_PACKAGES)
    ready = report["package"]["readiness"]
    assert ready["status"] == pr.STATUS_NOT_MEASURED and ready["packages"] == {}
    assert report["summary"]["package_readiness"]["packages"] == {}

    config = tmp_path / "shadow_config.json"
    config.write_text("{}", encoding="utf-8")
    missing = StockcoreProbe(tmp_path, tmp_path, ((tmp_path, [config]),), readiness_bin=tmp_path / "none.exe")

    class Wired(PackageProbe):
        def package_readiness(self, market, at, packages):
            return missing.package_readiness(market, at, packages)

    report = build_data_completeness(market="KR", probe=Wired(set(KR), view=_view()), now=NOW,
                                     packages=DEFAULT_PACKAGES)
    ready = report["package"]["readiness"]
    assert ready["status"] == pr.STATUS_NOT_MEASURED
    assert "none.exe" in ready["reason"]
    assert any(e.startswith("readiness: FileNotFoundError") for e in report["errors"])


def test_a_deployment_without_an_explicit_probe_binary_is_not_probed(tmp_path: Path) -> None:
    # Opt-in (lead 2026-10-08): the scheduled report passes the deployment but not --readiness-bin, so even an
    # installed stock-research.exe is not booted beside the runner until its release-build cost is measured.
    config = tmp_path / "shadow_config.json"
    config.write_text("{}", encoding="utf-8")
    unset = StockcoreProbe(tmp_path, tmp_path, ((tmp_path, [config]),))

    class Wired(PackageProbe):
        def package_readiness(self, market, at, packages):
            return unset.package_readiness(market, at, packages)

    report = build_data_completeness(market="KR", probe=Wired(set(KR), view=_view()), now=NOW,
                                     packages=DEFAULT_PACKAGES)
    ready = report["package"]["readiness"]
    assert ready["status"] == pr.STATUS_NOT_MEASURED
    assert "옵트인" in ready["reason"]
    # A screen sentence, not a traceback: no exception name, no path, and not counted as an error.
    assert "Error" not in ready["reason"] and "stock-research" not in ready["reason"]
    assert not any(e.startswith("readiness:") for e in report["errors"])
    assert report["summary"]["package_readiness"]["packages"] == {}
