"""Export must agree with the Rust calendar before replacing any output file."""

from __future__ import annotations

import copy
import json
import sys
from datetime import date
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.export_calendar import (
    KR_SPECIAL_SESSIONS,
    build_calendar_document,
    load_kr_special_sessions,
    main,
)
from stockbot_io.normalize.sessions import SessionError


def phases() -> dict[str, int]:
    # Test phase policy; not an exchange announcement for extended/auction hours.
    return {"pre_open": 480, "open_auction": 590, "regular_open": 600,
            "close_auction": 920, "after_hours": 940, "closed": 1200, "session_complete": 930}


def test_special_open_requires_explicit_phase_source_and_matches_regular_bounds() -> None:
    # XKRX opens 2023-01-02 at 10:00; no cited row states that day's hours.
    start = end = date(2023, 1, 2)
    with pytest.raises(SessionError, match="explicit sourced phase table"):
        build_calendar_document(start, end)
    with pytest.raises(SessionError, match="source revision"):
        build_calendar_document(start, end, kr_phase_hours={start.isoformat(): phases()})
    result = build_calendar_document(start, end,
        kr_phase_hours={start.isoformat(): phases()}, phase_revision="fixture-phases-v1")
    assert result["kr"] == ["2023-01-02"]
    assert result["kr_session_hours"] == {"2023-01-02": phases()}
    assert result["source_revisions"]["kr_phases"] == "fixture-phases-v1"


def test_early_close_and_measured_kr_closures_are_preserved() -> None:
    result = build_calendar_document(date(2026, 11, 26), date(2026, 11, 28))
    assert result["us"] == ["2026-11-27"]
    assert result["us_early_closes"] == ["2026-11-27"]
    assert result["kr_session_hours"] == {}
    assert build_calendar_document(date(2026, 6, 3), date(2026, 6, 3))["kr"] == []


@pytest.mark.parametrize("day", ["2023-01-01", "2023-01-05"])
def test_closed_or_uncovered_override_is_refused(day: str) -> None:
    with pytest.raises(SessionError, match="closed or uncovered"):
        build_calendar_document(date(2023, 1, 2), date(2023, 1, 2),
            kr_phase_hours={day: phases()}, phase_revision="fixture")


def test_export_failure_preserves_existing_file_and_success_is_loader_shaped(tmp_path: Path) -> None:
    out = tmp_path / "calendar.json"
    out.write_text("previous", encoding="utf-8")
    argv = ["--start", "2023-01-02", "--end", "2023-01-02", "--output", str(out)]
    with pytest.raises(SystemExit) as failure:
        main(argv)
    assert failure.value.code == 2
    assert out.read_text(encoding="utf-8") == "previous"
    source = tmp_path / "phase-hours.json"
    source.write_text(json.dumps({"2023-01-02": phases()}), encoding="utf-8")
    assert main([*argv, "--kr-phase-hours", str(source), "--phase-revision", "fixture"]) == 0
    document = json.loads(out.read_text(encoding="utf-8"))
    assert set(document) == {"kr", "us", "kr_early_closes", "us_early_closes",
                             "kr_session_hours", "kr_provisional_days", "source_revisions"}
    assert document["kr_provisional_days"] == []
    assert document["kr_session_hours"]["2023-01-02"]["regular_open"] == 600
    assert not list(tmp_path.glob("*.tmp"))


def test_lake_labelled_special_sessions_stay_on_the_standard_grid_only_through_the_stated_date() -> None:
    # XKRX opens 2023-01-02 at 10:00 (no cited row); a lake row of such a day may carry 09:00.
    start, end = date(2023, 1, 2), date(2023, 1, 3)
    with pytest.raises(SessionError, match="explicit sourced phase table"):
        build_calendar_document(start, end)
    with pytest.raises(SessionError, match="explicit sourced phase table"):
        build_calendar_document(start, end, kr_standard_grid_through=date(2023, 1, 1))
    result = build_calendar_document(start, end, kr_standard_grid_through=date(2023, 1, 2))
    assert result["kr"] == ["2023-01-02", "2023-01-03"]
    assert result["kr_session_hours"] == {}
    assert result["source_revisions"]["kr_standard_grid_days"] == ["2023-01-02"]
    assert result["source_revisions"]["kr_standard_grid_through"] == "2023-01-02"
    # A stated table still wins over the grid for its day.
    sourced = build_calendar_document(
        start,
        end,
        kr_phase_hours={"2023-01-02": phases()},
        phase_revision="fixture-phases-v1",
        kr_standard_grid_through=date(2023, 1, 2),
    )
    assert sourced["kr_session_hours"] == {"2023-01-02": phases()}
    assert sourced["source_revisions"]["kr_standard_grid_days"] == []


def test_an_uncited_coming_first_session_names_the_last_end_the_calendar_can_reach() -> None:
    """Audit 2026-10-04: XKRX opens 2027-01-04 at 10:00 and KRX has not announced the day's
    phases. Without a table — the file before its provisional row — the refusal says how far the
    calendar can reach, and the range up to it exports; with the provisional [U] row (lead
    2026-10-05) the export runs past it on that table, named as provisional."""
    uncited = copy.deepcopy(load_kr_special_sessions())
    uncited["provisional"].pop("2027-01-04")
    with pytest.raises(SessionError, match=r"2027-01-04: .*explicit sourced phase table.*"
                       r"can end 2027-01-03 at the latest"):
        build_calendar_document(date(2026, 12, 1), date(2027, 1, 8),
                                kr_standard_grid_through=date(2026, 10, 2),
                                kr_special_sessions=uncited)
    reached = build_calendar_document(date(2026, 12, 1), date(2027, 1, 3),
                                      kr_standard_grid_through=date(2026, 10, 2),
                                      kr_special_sessions=uncited)
    assert reached["kr"][-1] == "2026-12-30" and reached["us"][-1] == "2026-12-31"
    # With the day's table stated (here an operator table), the range runs past it.
    stated = build_calendar_document(date(2026, 12, 1), date(2027, 1, 8),
                                     kr_phase_hours={"2027-01-04": FIRST},
                                     phase_revision="fixture-first-session-2027",
                                     kr_standard_grid_through=date(2026, 10, 2),
                                     kr_special_sessions=uncited)
    assert stated["kr_session_hours"]["2027-01-04"] == FIRST
    # The checked-in file's provisional row: the cited 2024-2026 first-session table.
    provisional = build_calendar_document(date(2026, 12, 1), date(2027, 1, 8),
                                          kr_standard_grid_through=date(2026, 10, 2))
    assert provisional["kr_session_hours"]["2027-01-04"] == FIRST
    assert provisional["kr_provisional_days"] == ["2027-01-04"]


CSAT = {"pre_open": 540, "open_auction": 590, "regular_open": 600, "close_auction": 980,
        "after_hours": 1000, "closed": 1200, "session_complete": 990}
# Years' first sessions (KRX "연말 시장운영 일정 및 연초 개장일 매매거래시간 안내"): open 10:00,
# pre-open market shifted one hour, end and after-hours unchanged.
FIRST = {"pre_open": 540, "open_auction": 590, "regular_open": 600, "close_auction": 920,
         "after_hours": 940, "closed": 1200, "session_complete": 930}


def test_cited_csat_sessions_carry_the_krx_hours_and_uncited_days_are_untouched() -> None:
    # 2021-2025 CSAT days: exchange_calendars 4.13.2 has them at 09:00-15:30; the KRX releases
    # in normalize/kr_special_sessions.v1.json state 10:00-16:30.
    days = ["2021-11-18", "2022-11-17", "2023-11-16", "2024-11-14", "2025-11-13"]
    firsts = ["2024-01-02", "2025-01-02"]
    # (The years' first sessions before 2024, not in the file, ride the standard grid.)
    result = build_calendar_document(date(2021, 11, 1), date(2025, 11, 30),
                                     kr_standard_grid_through=date(2025, 11, 30))
    assert result["kr_session_hours"] == {**dict.fromkeys(days, CSAT),
                                          **dict.fromkeys(firsts, FIRST)}
    assert result["source_revisions"]["kr_standard_grid_days"] == ["2022-01-03", "2023-01-02"]
    special = result["source_revisions"]["kr_special_sessions"]
    assert special["days"] == sorted(days + firsts) and special["pending"] == []
    assert special["provisional"] == [] and result["kr_provisional_days"] == []
    # 2017-2020 CSAT days, which the exchange calendar already opens at 10:00, agree with it;
    # 2017-11-16 (exam postponed the evening before, KRX kept the 10:00 open) and 11-23 both.
    old = build_calendar_document(date(2017, 11, 1), date(2020, 12, 31),
                                  kr_standard_grid_through=date(2020, 12, 31))
    assert sorted(old["kr_session_hours"]) == [
        "2017-11-16", "2017-11-23", "2018-11-15", "2019-11-14", "2020-12-03"]
    assert old["source_revisions"]["kr_standard_grid_days"] == [
        "2018-01-02", "2019-01-02", "2020-01-02"]
    # A neighbouring day is not in the file: no table. A year's first session not in the file
    # (2023) still needs a table or the standard grid.
    plain = build_calendar_document(date(2025, 11, 12), date(2025, 11, 14))
    assert sorted(plain["kr_session_hours"]) == ["2025-11-13"]
    with pytest.raises(SessionError, match="explicit sourced phase table"):
        build_calendar_document(date(2023, 1, 2), date(2023, 1, 2))


def test_cited_first_sessions_agree_with_the_exchange_calendar_and_need_no_grid() -> None:
    # exchange_calendars 4.13.2 already opens the 2024-2026 first sessions at 10:00 and closes
    # them at 15:30 - the bounds the KRX releases state; the cited table adds the other phases.
    for day in ("2024-01-02", "2025-01-02", "2026-01-02"):
        result = build_calendar_document(date.fromisoformat(day), date.fromisoformat(day))
        assert result["kr_session_hours"] == {day: FIRST}
        assert result["source_revisions"]["kr_standard_grid_days"] == []
    # An operator table naming one of them with other phases is refused.
    with pytest.raises(SessionError, match="disagree with the cited special sessions"):
        build_calendar_document(date(2026, 1, 2), date(2026, 1, 2),
            kr_phase_hours={"2026-01-02": phases()}, phase_revision="fixture")


#: 2026-11-19 provisional [U] row (owner decision 2026-10-04): the cited 2017-2025 CSAT pattern's
#: regular 10:00-16:30 and the auctions it moves (09:50, 16:20); pre-open 08:00 and close 20:00
#: are the standard placeholders, after-hours the earliest minute the completion allows (16:30).
PROVISIONAL = {"pre_open": 480, "open_auction": 590, "regular_open": 600, "close_auction": 980,
               "after_hours": 990, "closed": 1200, "session_complete": 990}


def as_pending(document: dict) -> dict:
    """The file as it was before the owner's decision: 2026-11-19 announced, no hours."""
    moved = copy.deepcopy(document)
    row = moved["provisional"].pop("2026-11-19")
    moved["pending"]["2026-11-19"] = {"kind": row["kind"], "sources": row["sources"],
                                      "reason": "fixture"}
    return moved


def test_a_cited_day_wins_over_the_grid_and_the_provisional_day_carries_its_pattern() -> None:
    result = build_calendar_document(date(2024, 7, 1), date(2026, 12, 31),
                                     kr_standard_grid_through=date(2026, 10, 2))
    assert sorted(result["kr_session_hours"]) == [
        "2024-11-14", "2025-01-02", "2025-11-13", "2026-01-02", "2026-11-19"]
    assert result["source_revisions"]["kr_standard_grid_days"] == []
    # 2026-11-19: KRX hours not announced -> the provisional [U] table, named as provisional.
    assert result["kr_session_hours"]["2026-11-19"] == PROVISIONAL
    assert result["kr_provisional_days"] == ["2026-11-19"]
    special = result["source_revisions"]["kr_special_sessions"]
    assert special["provisional"] == ["2026-11-19"] and special["pending"] == []
    assert "2026-11-19" not in special["days"]
    # The cited rows are untouched by it.
    assert result["kr_session_hours"]["2025-11-13"] == CSAT
    assert result["kr_session_hours"]["2026-01-02"] == FIRST
    # Neighbouring days carry no table.
    plain = build_calendar_document(date(2026, 11, 18), date(2026, 11, 20))
    assert sorted(plain["kr_session_hours"]) == ["2026-11-19"]
    # A range without it names none.
    assert build_calendar_document(date(2026, 11, 20), date(2026, 11, 20))["kr_provisional_days"] == []


def test_a_day_left_pending_stays_on_the_standard_hours() -> None:
    pending = as_pending(load_kr_special_sessions())
    result = build_calendar_document(date(2026, 11, 18), date(2026, 11, 20),
                                     kr_special_sessions=pending)
    assert "2026-11-19" in result["kr"] and "2026-11-19" not in result["kr_session_hours"]
    assert result["kr_provisional_days"] == []
    assert result["source_revisions"]["kr_special_sessions"]["pending"] == ["2026-11-19"]


def test_an_operator_table_must_agree_with_the_provisional_row() -> None:
    with pytest.raises(SessionError, match="provisional"):
        build_calendar_document(date(2026, 11, 19), date(2026, 11, 19),
            kr_phase_hours={"2026-11-19": CSAT}, phase_revision="fixture")
    same = build_calendar_document(date(2026, 11, 19), date(2026, 11, 19),
        kr_phase_hours={"2026-11-19": dict(PROVISIONAL)}, phase_revision="fixture")
    assert same["kr_session_hours"] == {"2026-11-19": PROVISIONAL}
    assert same["kr_provisional_days"] == ["2026-11-19"]


def test_cited_table_must_agree_with_the_exchange_and_the_operator_table() -> None:
    document = load_kr_special_sessions()
    # The exchange calendar states 10:00-16:30 on 2020-12-03; a cited 10:00-17:00 is a third value.
    bad = copy.deepcopy(document)
    bad["sessions"]["2020-12-03"]["hours"] = {**CSAT, "session_complete": 1020, "after_hours": 1030}
    with pytest.raises(SessionError, match="disagree with the cited special session"):
        build_calendar_document(date(2020, 12, 3), date(2020, 12, 3), kr_special_sessions=bad)
    with pytest.raises(SessionError, match="disagree with the cited special sessions"):
        build_calendar_document(date(2025, 11, 13), date(2025, 11, 13),
            kr_phase_hours={"2025-11-13": phases()}, phase_revision="fixture")
    same = build_calendar_document(date(2025, 11, 13), date(2025, 11, 13),
        kr_phase_hours={"2025-11-13": dict(CSAT)}, phase_revision="fixture")
    assert same["kr_session_hours"] == {"2025-11-13": CSAT}
    closed = copy.deepcopy(document)
    closed["sessions"]["2025-11-15"] = closed["sessions"]["2025-11-13"]  # a Saturday
    with pytest.raises(SessionError, match="not KR sessions"):
        build_calendar_document(date(2025, 11, 10), date(2025, 11, 17), kr_special_sessions=closed)


def _provisional(d: dict) -> dict:
    return d["provisional"]["2026-11-19"]


@pytest.mark.parametrize(("mutate", "match"), [
    (lambda d: d["sessions"]["2025-11-13"].update(sources=["nobody"]), "known sources"),
    (lambda d: d["sessions"]["2025-11-13"]["hours"].pop("closed"), "seven integer"),
    (lambda d: d["pending"].update({"2026-11-20": {"kind": "csat", "sources": ["moe-2026-03-31"],
                                                   "hours": CSAT}}), "must not carry hours"),
    (lambda d: d["pending"].update({"2026-11-19": {"kind": "csat", "sources": ["moe-2026-03-31"]}}),
     "both pending and provisional"),
    (lambda d: d.update(schema="other"), "not a"),
    # A provisional row on a date a cited row states: the cited row replaces it.
    (lambda d: d["provisional"].update({"2025-11-13": _provisional(d)}), "conflict with the cited row"),
    (lambda d: d["sessions"].update({"2026-11-19": {"kind": "csat", "sources": ["krx-2025103001"],
                                                    "hours": PROVISIONAL}}),
     "conflict with the cited row"),
    (lambda d: _provisional(d).pop("marker"), r"\[U\]"),
    (lambda d: _provisional(d).update(basis=["2025-11-14"]), "basis must name"),
    (lambda d: _provisional(d).update(basis=["2026-01-02"]), "of its kind"),
    (lambda d: _provisional(d)["basis_noti_no"].pop(), "basis_noti_no"),
    (lambda d: _provisional(d)["fields"].pop("closed"), "label every phase"),
    (lambda d: _provisional(d)["fields"].update(after_hours="guessed"), "label every phase"),
    (lambda d: _provisional(d)["fields"].update(regular_open="derived [U]: x"), "basis pattern"),
    # A pattern/derived minute every basis row does not state.
    (lambda d: _provisional(d)["hours"].update(regular_open=570, open_auction=560), "not the basis"),
    (lambda d: _provisional(d)["hours"].update(close_auction=970), "not the basis"),
])
def test_the_cited_file_is_refused_when_a_row_has_no_source_or_an_incomplete_table(
        tmp_path: Path, mutate, match: str) -> None:
    document = json.loads(KR_SPECIAL_SESSIONS.read_text(encoding="utf-8"))
    mutate(document)
    path = tmp_path / "special.json"
    path.write_text(json.dumps(document, ensure_ascii=False), encoding="utf-8")
    with pytest.raises(SessionError, match=match):
        load_kr_special_sessions(path)


def test_the_checked_in_provisional_row_is_marked_and_based_on_every_cited_csat_day() -> None:
    document = load_kr_special_sessions()
    row = document["provisional"]["2026-11-19"]
    assert row["marker"] == "[U]"
    cited_csat = sorted(day for day, entry in document["sessions"].items() if entry["kind"] == "csat")
    assert sorted(row["basis"]) == cited_csat
    assert {name: text.split(":")[0] for name, text in row["fields"].items()} == {
        "regular_open": "pattern [U]", "session_complete": "pattern [U]",
        "open_auction": "derived [U]", "close_auction": "derived [U]",
        "pre_open": "unknown", "after_hours": "unknown", "closed": "unknown"}
    # The after-hours start the 2026-09-14 after-market changed is not last year's 16:40.
    assert row["hours"]["after_hours"] != document["sessions"]["2025-11-13"]["hours"]["after_hours"]


def test_standard_grid_through_is_a_cli_statement(tmp_path: Path) -> None:
    out = tmp_path / "calendar.json"
    argv = ["--start", "2022-12-29", "--end", "2023-01-03", "--output", str(out)]
    with pytest.raises(SystemExit):
        main(argv)
    assert not out.exists()
    assert main([*argv, "--kr-standard-grid-through", "2023-01-03"]) == 0
    document = json.loads(out.read_text(encoding="utf-8"))
    assert document["kr"] == ["2022-12-29", "2023-01-02", "2023-01-03"]
    assert document["source_revisions"]["kr_standard_grid_days"] == ["2023-01-02"]
