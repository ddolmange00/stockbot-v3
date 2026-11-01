from __future__ import annotations

import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.market_data.macro_release_store import MACRO_FOLD_POLICY_VERSION, MacroReleaseStore
from stockbot.markets.us.sources.official_macro_releases import (
    MacroSourceConfig,
    attach_bls_actuals,
    attach_census_actuals,
    collect_macro_releases,
    parse_bls_calendar,
    parse_bls_calendar_detail,
    parse_bls_series,
    parse_census_calendar,
    parse_census_indicator_feed,
)
from stockbot.shared.contracts.macro_actual import ACTUAL_RECEIPT_FIELDS


def _calendar(*events: str) -> str:
    return "\r\n".join(("BEGIN:VCALENDAR", *events, "END:VCALENDAR"))


def test_bls_ics_parser_keeps_only_allowlisted_releases_and_utc_time() -> None:
    rows = parse_bls_calendar(
        "\r\n".join((
            "BEGIN:VCALENDAR",
            "BEGIN:VEVENT",
            "DTSTART:20260812T123000Z",
            "SUMMARY:Consumer Price Index",
            "URL:https://www.bls.gov/news.release/cpi.nr0.htm",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART:20260813T123000Z",
            "SUMMARY:Unrelated weekly release",
            "END:VEVENT",
            "END:VCALENDAR",
        )),
        now=datetime(2026, 8, 1, tzinfo=UTC),
    )

    assert rows == [{
        "schema": "macro_release.v1",
        "event_id": "US:BLS:CPI:2026-08-12",
        "kind": "CPI",
        "country": "US",
        "scheduled_at_utc": "2026-08-12T12:30:00Z",
        "source_type": "FACT",
        "schedule_source": "BLS",
        "source_url": "https://www.bls.gov/news.release/cpi.nr0.htm",
        # 분류기 입력(ICS SUMMARY)을 행에 실어 원장 판독기가 같은 분류기로 다시 판정한다.
        "source_title": "Consumer Price Index",
        "quality": "OFFICIAL_SCHEDULE",
    }]


def test_macro_store_is_append_only_and_restart_safe(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    row = {
        "schema": "macro_release.v1",
        "event_id": "US:BLS:CPI:2026-07",
        "actual": 2.7,
        "received_at_utc": "2026-08-12T12:30:21Z",
    }
    store = MacroReleaseStore(path)
    store.capture([row], [{
        "event_id": row["event_id"],
        "captured_at_utc": row["received_at_utc"],
        "source_type": "FACT",
        "raw_sha256": "a" * 64,
    }])
    store.capture([row], [{
        "event_id": row["event_id"],
        "captured_at_utc": row["received_at_utc"],
        "source_type": "FACT",
        "raw_sha256": "a" * 64,
    }])

    # fold 는 원 스냅샷 필드에 더해 **도착시각 파생 필드**(first/actual_first — 감사 A5)를 낸다.
    assert MacroReleaseStore(path).latest(None, None) == [{
        **row,
        "fold_policy_version": MACRO_FOLD_POLICY_VERSION,
        "first_captured_at_utc": row["received_at_utc"],
        "actual_first_captured_at_utc": row["received_at_utc"],
        "actual_receipt": {
            "schema": "macro_actual_receipt.v1", "captured_at_utc": row["received_at_utc"],
            "source_type": "FACT", "raw_sha256": "a" * 64,
            "hash_basis": "STORED_CAPTURE_RECEIPT",
            "values": {key: row.get(key) for key in ACTUAL_RECEIPT_FIELDS},
        },
    }]
    with pytest.raises(ValueError, match="immutable snapshot conflict"):
        store.capture([{**row, "actual": 2.8}], [{
            "event_id": row["event_id"],
            "captured_at_utc": row["received_at_utc"],
            "source_type": "FACT",
            "raw_sha256": "b" * 64,
        }])


def _macro_receipt(event_id: str, captured_at: str, source_type: str, sha: str) -> dict[str, str]:
    return {
        "event_id": event_id,
        "captured_at_utc": captured_at,
        "source_type": source_type,
        "raw_sha256": sha,
    }


def test_schedule_only_capture_cannot_erase_a_published_actual(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    event_id = "US:BLS:CPI:2026-07"
    store = MacroReleaseStore(path)
    store.capture(
        [{
            "schema": "macro_release.v1", "event_id": event_id,
            "scheduled_at_utc": "2026-08-12T12:30:00Z", "actual": 2.7,
            "received_at_utc": "2026-08-12T12:30:21Z",
        }],
        [_macro_receipt(event_id, "2026-08-12T12:30:21Z", "FACT", "a" * 64)],
    )
    store.capture(
        [{
            "schema": "macro_release.v1", "event_id": event_id,
            "scheduled_at_utc": "2026-08-12T12:30:00Z", "actual": None,
            "received_at_utc": "2026-08-13T00:00:00Z",
        }],
        [_macro_receipt(event_id, "2026-08-13T00:00:00Z", "SCHEDULE", "b" * 64)],
    )

    rows = MacroReleaseStore(path).latest(None, None)
    # A later schedule-only capture must not delete the measurement the desk already saw.
    assert [row["actual"] for row in rows] == [2.7]
    assert rows[0]["received_at_utc"] == "2026-08-13T00:00:00Z"

    # as-of cutoff reconstructs what was known at a point in time.
    assert MacroReleaseStore(path).latest(None, None, as_of_utc="2026-08-12T12:00:00Z") == []
    known_at_release = MacroReleaseStore(path).latest(
        None, None, as_of_utc="2026-08-12T12:30:21Z"
    )
    assert known_at_release[0]["received_at_utc"] == "2026-08-12T12:30:21Z"


@pytest.mark.parametrize("anchor,capture_field,source_type", [
    ("survey_consensus", "consensus_captured_at_utc", "SURVEY_CONSENSUS"),
    ("model_nowcast", "model_nowcast_captured_at_utc", "MODEL_NOWCAST"),
])
def test_new_expectation_cannot_borrow_old_capture_clock(tmp_path, anchor, capture_field, source_type):
    from stockbot.analysis.macro_interpretation import usable_consensus, usable_nowcast

    store = MacroReleaseStore(tmp_path / "macro.sqlite3")
    event_id = "US:BLS:CPI:2026-08-12"
    original = {"event_id": event_id, "kind": "CPI", "country": "US",
        "scheduled_at_utc": "2026-08-12T12:30:00Z", anchor: .2,
        capture_field: "2026-08-12T12:00:00Z"}
    store.capture([original], [_macro_receipt(event_id, "2026-08-12T12:00:00Z", source_type, "a" * 64)])
    before = store.latest(None, None, as_of_utc="2026-08-12T12:00:00Z")[0]
    store.capture([{"event_id": event_id, anchor: .3}],
        [_macro_receipt(event_id, "2026-08-12T12:05:00Z", source_type, "b" * 64)])
    current = store.latest(None, None)[0]
    assert current[anchor] == .3 and current.get(capture_field) is None
    usable = usable_consensus(current) if anchor == "survey_consensus" else usable_nowcast(current)
    assert usable[0] is None and usable[1]
    assert store.latest(None, None, as_of_utc="2026-08-12T12:00:00Z")[0] == before


@pytest.mark.parametrize("anchor,capture_field,raw_field,source_type", [
    ("survey_consensus", "consensus_captured_at_utc", "survey_consensus_raw", "SURVEY_CONSENSUS"),
    ("model_nowcast", "model_nowcast_captured_at_utc", "model_nowcast_as_of", "MODEL_NOWCAST"),
])
def test_null_expectation_keeps_value_and_clock_but_preserves_unapplied_input(tmp_path, anchor, capture_field, raw_field, source_type):
    store = MacroReleaseStore(tmp_path / "macro.sqlite3")
    event_id = "US:BLS:CPI:2026-08-12"
    first = {"event_id": event_id, "scheduled_at_utc": "2026-08-12T12:30:00Z",
        anchor: .2, capture_field: "2026-08-12T12:00:00Z", raw_field: "first"}
    store.capture([first], [_macro_receipt(event_id, "2026-08-12T12:00:00Z", source_type, "a" * 64)])
    absent = {"event_id": event_id, anchor: None,
        capture_field: "2026-08-12T12:05:00Z", raw_field: "missing"}
    store.capture([absent], [_macro_receipt(event_id, "2026-08-12T12:05:00Z", source_type, "b" * 64)])
    current = store.latest(None, None)[0]
    assert (current[anchor], current[capture_field], current[raw_field]) == (.2, "2026-08-12T12:00:00Z", "first")
    retained = current["unapplied_capture_inputs"][anchor]
    assert retained["fields"] == {key: value for key, value in absent.items() if key != "event_id"}
    assert retained["captured_at_utc"] == "2026-08-12T12:05:00Z" and retained["raw_sha256"] == "b" * 64
    assert retained["reason"] == "NO_NEW_OBSERVATION"
    # The new read projection is versioned; immutable raw SQL snapshots keep original keys/bytes.
    import sqlite3
    from contextlib import closing
    with closing(sqlite3.connect(f"{store.path.resolve().as_uri()}?mode=ro", uri=True)) as connection:
        stored = connection.execute("SELECT payload_json FROM macro_release_snapshots ORDER BY captured_at_utc").fetchall()
    assert [json.loads(row[0]) for row in stored] == [first, absent]
    assert all("fold_policy_version" not in json.loads(row[0]) for row in stored)
    assert current["fold_policy_version"] == "macro-fold.v2.same_capture_measurements"


def test_row_without_any_event_time_is_excluded_from_a_windowed_read(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    event_id = "US:BLS:UNDATED"
    MacroReleaseStore(path).capture(
        [{"schema": "macro_release.v1", "event_id": event_id}],
        [_macro_receipt(event_id, "2026-08-12T12:30:21Z", "FACT", "c" * 64)],
    )

    store = MacroReleaseStore(path)
    assert len(store.latest(None, None)) == 1
    assert store.latest("2026-08-01T00:00:00Z", "2026-08-31T00:00:00Z") == []


def test_macro_fold_and_cutoff_compare_real_instants_without_rewriting_receipts(tmp_path):
    path = tmp_path / "macro.sqlite3"
    event_id = "US:BLS:CPI:2026-07"
    store = MacroReleaseStore(path)
    for actual, captured, sha in [(2.7, "2026-08-12T13:30:00+01:00", "a"),
                                  (2.8, "2026-08-12T12:31:00Z", "b")]:
        store.capture([{"event_id": event_id, "actual": actual,
                        "scheduled_at_utc": "2026-08-12T13:30:00+01:00"}],
            [_macro_receipt(event_id, captured, "FACT", sha * 64)])
    before = path.read_bytes()
    assert store.latest(None, None)[0]["actual"] == 2.8
    early = store.latest("2026-08-12T12:30:00+00:00", "2026-08-12T12:30:00Z",
                         as_of_utc="2026-08-12T12:30:00Z")
    assert len(early) == 1 and early[0]["actual"] == 2.7
    assert early[0]["actual_first_captured_at_utc"] == "2026-08-12T13:30:00+01:00"
    assert store.latest(None, None, as_of_utc="2026-08-12T12:31:00+00:00")[0]["actual"] == 2.8
    assert path.read_bytes() == before


def test_read_only_macro_store_does_not_initialize_or_modify_a_ledger(tmp_path):
    import sqlite3

    absent = tmp_path / "missing-parent" / "macro.sqlite3"
    reader = MacroReleaseStore(absent, read_only=True)
    assert not absent.parent.exists()
    with pytest.raises(sqlite3.Error):
        reader.latest(None, None)
    assert not absent.parent.exists()
    path = tmp_path / "actual.sqlite3"
    event_id = "US:BLS:CPI:2026-07"
    writer = MacroReleaseStore(path)
    writer.capture([{"event_id": event_id, "actual": 2.7}],
        [_macro_receipt(event_id, "2026-08-12T12:30:21Z", "FACT", "a" * 64)])
    original = path.read_bytes()
    reader = MacroReleaseStore(path, read_only=True)
    assert reader.latest(None, None)[0]["actual"] == 2.7
    with pytest.raises(sqlite3.Error):
        reader.capture([{"event_id": event_id, "actual": 2.8}],
            [_macro_receipt(event_id, "2026-08-12T12:30:22Z", "FACT", "b" * 64)])
    assert path.read_bytes() == original


def test_collection_requests_no_survey_calendar_and_rows_carry_official_quality() -> None:
    """ForexFactory(FairEconomy) export 는 약관(복제·재배포 금지)으로 2026-10-18 에 멈췄다.

    모든 축을 켜도 그 호스트로 요청이 나가지 않고, 행은 컨센서스 없는 공식 quality 만 갖는다.
    행 증빙 해시는 설문 스위치를 끈 회차와 같은 문자열(가운데 칸 비움)에서 나온다 — 원장 무회귀.
    """
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    model = json.dumps([{"chart": {"subcaption": "2026-8", "_comment": "2026-08-25 00:00"},
        "dataset": [{"seriesname": "CPI Inflation", "data": [{"value": "0.3"}]}]}])
    requested: list[str] = []

    def fetch(url: str) -> str:
        requested.append(url)
        if "bea.gov" in url:
            return json.dumps(_BEA_PAYLOAD)
        return model if "inflationnowcasting" in url else ics

    rows, receipts = collect_macro_releases(
        datetime(2026, 9, 5, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_bea_schedule=True, include_model_nowcast=True),
    )

    assert requested and not any("faireconomy" in url or "forexfactory" in url for url in requested)
    assert not any("FAIRECONOMY" in str(receipt.get("source")) for receipt in receipts)
    assert {row["schedule_source"] for row in rows} == {"BLS", "BEA"}
    assert {row["quality"] for row in rows} == {"OFFICIAL_SCHEDULE"}
    assert all(row.get("survey_consensus") is None and "consensus_source" not in row for row in rows)
    assert rows == sorted(rows, key=lambda row: (row["scheduled_at_utc"], row["event_id"]))
    model_hash = hashlib.sha256(model.encode()).hexdigest()
    expected = hashlib.sha256((
        f"{hashlib.sha256(ics.encode()).hexdigest()}::"
        f":{hashlib.sha256(json.dumps(_BEA_PAYLOAD).encode()).hexdigest()}:model:{model_hash}"
    ).encode()).hexdigest()
    assert {r["raw_sha256"] for r in receipts if r.get("event_id")} == {expected}


def test_released_official_row_carries_the_actual_without_a_consensus() -> None:
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    rows, _receipts = collect_macro_releases(
        datetime(2026, 8, 26, tzinfo=UTC),
        MacroSourceConfig(fetch_text=lambda _url: ics,
                          fetch_json=lambda _url, _payload: _bls_series_payload()),
    )
    [row] = rows
    assert row["actual"] == 0.1 and row["quality"] == "OFFICIAL_CURRENT_SERIES"
    assert row.get("survey_consensus") is None


def test_malformed_bls_calendar_returns_source_error_not_exception() -> None:
    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=lambda _url: "not an ics"),
    )
    assert rows == []
    assert receipts[0]["source"] == "BLS"
    assert receipts[0]["status"] == "ERROR"


def test_bls_live_tzid_format_is_parsed_with_daylight_saving() -> None:
    """실물 BLS 형식(`DTSTART;TZID=US-Eastern:` — 2026-08-23 probe)이 그대로 승격된다."""
    rows, stats = parse_bls_calendar_detail(
        _calendar(
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250110T083000",
            "SUMMARY:Employment Situation for December 2024",
            "URL:https://www.bls.gov/news.release/empsit.nr0.htm",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250710T083000",
            "SUMMARY:Consumer Price Index for June 2025",
            "END:VEVENT",
        )
    )

    assert [row["event_id"] for row in rows] == [
        "US:BLS:NFP:2025-01-10", "US:BLS:CPI:2025-07-10",
    ]
    # 겨울 EST(UTC-5) 08:30 → 13:30Z · 여름 EDT(UTC-4) 08:30 → 12:30Z
    assert rows[0]["scheduled_at_utc"] == "2025-01-10T13:30:00Z"
    assert rows[1]["scheduled_at_utc"] == "2025-07-10T12:30:00Z"
    assert stats["row_count"] == 2 and stats["dropped_counts"] == {}


def test_unknown_tzid_and_naive_stay_dropped_with_receipt_counts() -> None:
    rows, stats = parse_bls_calendar_detail(
        _calendar(
            "BEGIN:VEVENT",
            "DTSTART;TZID=Mars/Olympus:20250110T083000",
            "SUMMARY:Consumer Price Index",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART:20250210T083000",
            "SUMMARY:Producer Price Index",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250310",
            # BLS 피드에 있는 추적 제목(GDP 는 BEA 일정이라 BLS ICS 에 없다 — 2026-11-01 실측).
            "SUMMARY:Employment Situation",
            "END:VEVENT",
        )
    )

    assert rows == []
    assert stats["dropped_counts"] == {
        "UNKNOWN_TZID": 1, "NAIVE_NO_TZ": 1, "DATE_ONLY": 1,
    }
    assert stats["unknown_tzids"] == ["Mars/Olympus"]
    assert stats["kind_matched_count"] == 3


def test_total_drop_is_reported_as_parsed_none_not_ok_zero_rows() -> None:
    text = _calendar(
        "BEGIN:VEVENT",
        "DTSTART;TZID=Mars/Olympus:20250110T083000",
        "SUMMARY:Consumer Price Index",
        "END:VEVENT",
    )
    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC), MacroSourceConfig(fetch_text=lambda _url: text)
    )

    assert rows == []
    assert receipts[0]["status"] == "PARSED_NONE"
    assert receipts[0]["reason"] == "ALL_ROWS_DROPPED:UNKNOWN_TZID"
    assert receipts[0]["parse_stats"]["dropped_counts"] == {"UNKNOWN_TZID": 1}


def test_cleveland_nowcast_parses_latest_value_and_attaches_by_reported_period() -> None:
    """모델 나우캐스트(MODEL_NOWCAST)는 설문과 별도 필드로만 부착된다 — 서프라이즈 미사용."""
    from stockbot.markets.us.sources.official_macro_releases import (
        attach_model_nowcasts,
        parse_cleveland_nowcast_month,
    )

    payload = [
        {"chart": {"subcaption": "2026-8", "_comment": "2026-08-25 00:00"},
         "dataset": [
             {"seriesname": "CPI Inflation",
              "data": [{"value": "0.31"}, {"value": "0.347"}, {"value": ""}]},
             {"seriesname": "Core CPI Inflation", "data": [{"value": "0.203"}]},
             # 발표 후 채워지는 Actual 시리즈는 모델 전망이 아니다 — 무시.
             {"seriesname": "Actual CPI Inflation", "data": [{"value": "9.9"}]},
         ]},
        {"chart": {"subcaption": "not-a-period"}, "dataset": []},
    ]
    nowcasts = parse_cleveland_nowcast_month(payload)
    assert nowcasts[("CPI", "2026-08")] == {"value": 0.347, "model_as_of": "2026-08-25 00:00"}
    assert nowcasts[("CORE_CPI", "2026-08")]["value"] == 0.203
    assert ("CPI", "not-a-period") not in nowcasts and len(nowcasts) == 2

    rows = attach_model_nowcasts(
        [
            # 9/10 발표 = 8월분 보고 → (CPI, 2026-08) 나우캐스트가 붙는다.
            {"event_id": "US:BLS:CPI:2026-09-10", "kind": "CPI",
             "scheduled_at_utc": "2026-09-10T12:30:00Z"},
            {"event_id": "US:BLS:NFP:2026-09-04", "kind": "NFP",
             "scheduled_at_utc": "2026-09-04T12:30:00Z"},
        ],
        nowcasts, captured_at_utc="2026-08-26T01:00:00Z", raw_sha256="a" * 64,
    )
    assert rows[0]["model_nowcast"] == 0.347
    assert rows[0]["model_nowcast_source"] == "CLEVELAND_FED_NOWCAST"
    assert rows[0]["model_nowcast_captured_at_utc"] == "2026-08-26T01:00:00Z"
    assert rows[0]["model_nowcast_raw_sha256"] == "a" * 64
    assert rows[0].get("survey_consensus") is None       # 설문 칸을 절대 채우지 않는다
    assert "model_nowcast" not in rows[1]                # 나우캐스트 없는 kind 는 그대로


@pytest.mark.parametrize("after_release", [False, True])
def test_collected_model_capture_survives_the_ledger_and_controls_pre_release_eligibility(tmp_path, after_release):
    from stockbot.analysis.macro_interpretation import usable_nowcast

    clock = datetime(2026, 9, 10, 12, 35 if after_release else 25, tzinfo=UTC)
    ics = _calendar("BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT")

    def collect(value):
        raw_model = json.dumps([{"chart": {"subcaption": "2026-8", "_comment": "2026-08-25 00:00"},
            "dataset": [{"seriesname": "CPI Inflation", "data": [{"value": str(value)}]}]}])
        return collect_macro_releases(clock, MacroSourceConfig(include_model_nowcast=True,
            fetch_text=lambda url: ics if url.endswith("bls.ics") else raw_model))

    rows, receipts = collect(.347)
    store = MacroReleaseStore(tmp_path / "macro.sqlite3")
    store.capture(rows, receipts)
    row = store.latest(None, None, as_of_utc=clock.isoformat())[0]
    value, reason = usable_nowcast(row, as_of=clock.isoformat())
    assert value == (None if after_release else .347)
    assert bool(reason) is after_release
    assert row["model_nowcast_captured_at_utc"] == clock.isoformat().replace("+00:00", "Z")
    _, changed_receipts = collect(.348)
    before_hash = next(r["raw_sha256"] for r in receipts if r.get("event_id") == row["event_id"])
    after_hash = next(r["raw_sha256"] for r in changed_receipts if r.get("event_id") == row["event_id"])
    assert before_hash != after_hash


def test_row_source_status_follows_the_actual_source_state() -> None:
    def fetch(url: str) -> str:
        if url.endswith("bls.ics"):
            raise RuntimeError("503")
        return json.dumps(_BEA_PAYLOAD)

    rows, receipts = collect_macro_releases(
        datetime(2026, 9, 5, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_bea_schedule=True),
    )

    assert [receipt["status"] for receipt in receipts[:2]] == ["ERROR", "OK"]
    # BLS 가 죽은 회차의 행이 BLS 일정·LIVE_OK 를 참칭하지 않는다.
    assert rows and all(row["event_id"].startswith("US:BEA:") for row in rows)
    assert {row["source_status"] for row in rows} == {"LIVE_OK"}


def _bls_series_payload() -> dict:
    def series(series_id: str, july: str, june: str) -> dict:
        return {
            "seriesID": series_id,
            "data": [
                {"year": "2026", "period": "M07", "value": july},
                {"year": "2026", "period": "M06", "value": june},
                {"year": "2026", "period": "M13", "value": "999"},
            ],
        }

    return {
        "status": "REQUEST_SUCCEEDED",
        "Results": {"series": [
            series("CUSR0000SA0", "310.31", "310.00"),
            series("CUSR0000SA0L1E", "320.64", "320.00"),
            series("WPSFD4", "150.75", "150.00"),
            series("CES0000000001", "159250", "159125"),
        ]},
    }


def test_bls_series_actuals_use_previous_month_and_label_revision_basis() -> None:
    parsed = parse_bls_series(_bls_series_payload())
    rows = attach_bls_actuals(
        [
            {"event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI",
             "scheduled_at_utc": "2026-08-12T12:30:00Z"},
            {"event_id": "US:BLS:PPI:2026-08-13", "kind": "PPI",
             "scheduled_at_utc": "2026-08-13T12:30:00Z"},
            {"event_id": "US:BLS:NFP:2026-08-07", "kind": "NFP",
             "scheduled_at_utc": "2026-08-07T12:30:00Z"},
            {"event_id": "US:BLS:CPI:2026-09-11", "kind": "CPI",
             "scheduled_at_utc": "2026-09-11T12:30:00Z"},
        ],
        parsed,
        now=datetime(2026, 8, 26, tzinfo=UTC),
    )

    by_kind = {row["kind"]: row for row in rows[:3]}
    assert by_kind["CPI"]["actual"] == 0.1
    assert by_kind["PPI"]["actual"] == 0.5
    assert by_kind["NFP"]["actual"] == 125.0
    assert by_kind["CPI"]["actual_basis"] == "CURRENT_OFFICIAL_SERIES"
    assert by_kind["CPI"]["data_period"] == "2026-07"
    assert "actual" not in rows[3]  # future schedule never receives a current series value


def test_collection_fetches_official_actual_series_and_keeps_source_receipt() -> None:
    ics = _calendar(
        "BEGIN:VEVENT",
        "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index",
        "END:VEVENT",
    )
    calls: list[tuple[str, object]] = []

    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 26, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda _url: ics,
            fetch_json=lambda url, payload: calls.append((url, payload)) or _bls_series_payload(),
        ),
    )

    assert rows[0]["actual"] == 0.1
    assert rows[0]["quality"] == "OFFICIAL_CURRENT_SERIES"
    assert calls and calls[0][0].startswith("https://api.bls.gov/")
    assert set(calls[0][1]["seriesid"]) == {"CUSR0000SA0", "CUSR0000SA0L1E", "WPSFD4", "CES0000000001",
        "LNS14000000", "LNS11300000", "CES0500000003", "CES0500000002"}
    actual_receipt = next(r for r in receipts if r.get("source") == "BLS_PUBLIC_DATA_API")
    assert actual_receipt["status"] == "OK" and actual_receipt["row_count"] == 1


def test_malformed_bls_actual_payload_degrades_without_erasing_schedule() -> None:
    ics = _calendar(
        "BEGIN:VEVENT",
        "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index",
        "END:VEVENT",
    )
    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 26, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda _url: ics,
            fetch_json=lambda _url, _payload: {"status": "REQUEST_FAILED"},
        ),
    )

    assert len(rows) == 1 and rows[0].get("actual") is None
    receipt = next(r for r in receipts if r.get("source") == "BLS_PUBLIC_DATA_API")
    assert receipt["status"] == "ERROR"


# ── W4-P0a: BEA 발표시각 ────────────────────────────────────────────────────────────────────
# fixture 는 실응답에서 잘라온 것이다: BEA ``release_dates.json`` 실호출(2026-09-05 · 200 ·
# 9,053 B · 지표 31종)

_BEA_PAYLOAD = {
    "U.S. International Trade in Goods and Services": {
        "release_dates": ["2026-09-03T12:30:00+00:00", "2026-10-06T12:30:00+00:00"],
    },
    "Gross Domestic Product": {
        "release_dates": [
            "2025-01-30T13:30:00+00:00",          # 창 밖(과거)
            "2026-09-30T12:30:00+00:00",
            "2026-10-29T12:30:00+00:00",
            "2026-10-29T12:30:00+00:00",          # 실측 중복 — 접힌다
        ],
    },
    "Personal Income and Outlays": {
        "release_dates": ["2026-09-30T12:30:00+00:00", "not-a-timestamp"],
    },
    "file_last_updated": "2026-07-13T08:00:42.402013",
}


def test_bea_parser_keeps_release_times_and_counts_what_it_did_not_track() -> None:
    from stockbot.markets.us.sources.official_macro_releases import parse_bea_release_dates

    rows, stats = parse_bea_release_dates(_BEA_PAYLOAD)

    by_id = {row["event_id"]: row for row in rows}
    gdp = by_id["US:BEA:GDP:2026-09-30"]
    # FRED releases 는 날짜만 준다 — 이 소스의 증분은 **시각**이다(UTC 오프셋 포함 원문).
    assert gdp["scheduled_at_utc"] == "2026-09-30T12:30:00Z"
    assert gdp["schedule_source"] == "BEA" and gdp["quality"] == "OFFICIAL_SCHEDULE"
    assert gdp["country"] == "US" and gdp["source_type"] == "FACT"
    assert "US:BEA:PCE:2026-09-30" in by_id
    # 중복 날짜는 event_id 로 접히고, 추적하지 않는 지표는 버리되 **개수로 남는다**.
    assert len(rows) == 4
    assert stats["untracked_indicators"] == ["U.S. International Trade in Goods and Services"]
    assert stats["malformed_date_count"] == 1
    assert stats["file_last_updated"] == "2026-07-13T08:00:42.402013"


def test_bea_schedule_is_off_by_default_and_windowed_when_enabled() -> None:
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    fetched: list[str] = []

    def fetch(url: str) -> str:
        fetched.append(url)
        return json.dumps(_BEA_PAYLOAD) if "bea.gov" in url else ics

    now = datetime(2026, 9, 5, tzinfo=UTC)
    off_rows, _ = collect_macro_releases(now, MacroSourceConfig(fetch_text=fetch))
    assert not any("bea.gov" in url for url in fetched)
    assert not any(row["event_id"].startswith("US:BEA:") for row in off_rows)

    on_rows, receipts = collect_macro_releases(
        now, MacroSourceConfig(fetch_text=fetch, include_bea_schedule=True)
    )
    ids = {row["event_id"] for row in on_rows}
    assert {"US:BEA:GDP:2026-09-30", "US:BEA:PCE:2026-09-30"} <= ids
    assert "US:BEA:GDP:2025-01-30" not in ids          # 창 밖 과거 일정은 적재하지 않는다
    receipt = next(r for r in receipts if r.get("source") == "BEA")
    assert receipt["status"] == "OK" and receipt["row_count"] == 3
    assert receipt["parse_stats"]["outside_window_count"] == 1
    # 파일 자체의 신선도는 receipt 로 노출한다(미래 일정이 있어도 파일은 낡을 수 있다).
    assert receipt["parse_stats"]["file_last_updated"].startswith("2026-07-13")
    # 원장 행의 source_status 는 소스별 상태에서 나온다(BEA 행이 SOURCE_UNKNOWN 이 되지 않는다).
    assert {row["source_status"] for row in on_rows if row["schedule_source"] == "BEA"} == {
        "LIVE_OK"
    }


def test_bea_failure_is_isolated_from_the_bls_schedule() -> None:
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )

    def fetch(url: str) -> str:
        if "bea.gov" in url:
            raise TimeoutError("no route")
        return ics

    rows, receipts = collect_macro_releases(
        datetime(2026, 9, 5, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_bea_schedule=True),
    )

    assert [row["event_id"] for row in rows] == ["US:BLS:CPI:2026-09-10"]
    receipt = next(r for r in receipts if r.get("source") == "BEA")
    assert receipt["status"] == "ERROR" and receipt["error_type"] == "TimeoutError"


# Census 경제지표 발표일정 목록의 실측 행 모양(2026-10-18 calendar-listview.html): 지표 · sorttable_customkey(ET) · 시각 · 기간.
_CENSUS_HTML = """
<table><tr height="20">
   <td height="20"><a href="/retail">Advance Monthly Sales for Retail and Food Services</a></td>
   <td sorttable_customkey="202609160830">September 16, 2026</td>
   <td>8:30 AM</td>
   <td>August 2026</td>
   <td class="hiden">A202609160830</td>
</tr>
<tr height="20">
   <td height="20"><a href="/econ/bfs/index.html">Business Formation Statistics</a></td>
   <td sorttable_customkey="202609111000">September 11, 2026</td>
   <td>10:00 AM</td>
   <td>August 2026</td>
</tr>
<tr height="20">
   <td height="20"><a href="/construction/nrs/index.html">New Residential Sales</a></td>
   <td sorttable_customkey="202612241000">December 24, 2026</td>
   <td>10:00 AM</td>
   <td>November 2026</td>
</tr>
<tr height="20">
   <td height="20"><a href="/retail">Advance Monthly Sales for Retail and Food Services</a></td>
   <td sorttable_customkey="202401170830">January 17, 2024</td>
   <td>8:30 AM</td>
   <td>December 2023</td>
</tr></table>
"""


def test_census_parser_keeps_tracked_indicators_at_their_eastern_time() -> None:
    rows, stats = parse_census_calendar(_CENSUS_HTML)
    by_id = {row["event_id"]: row for row in rows}
    # 9월 = 서머타임(EDT, UTC-4) · 12월 = 표준시(EST, UTC-5) — 현지 일시를 그대로 UTC 로.
    assert by_id["US:CENSUS:RETAIL_SALES:2026-09-16"]["scheduled_at_utc"] == "2026-09-16T12:30:00Z"
    assert by_id["US:CENSUS:NEW_HOME_SALES:2026-12-24"]["scheduled_at_utc"] == "2026-12-24T15:00:00Z"
    assert by_id["US:CENSUS:RETAIL_SALES:2026-09-16"]["data_period"] == "2026-08"
    assert {row["schedule_source"] for row in rows} == {"CENSUS"}
    assert {row["quality"] for row in rows} == {"OFFICIAL_SCHEDULE"}
    assert stats["table_row_count"] == 4 and stats["row_count"] == 3
    assert stats["untracked_indicators"] == ["Business Formation Statistics"]


def test_census_schedule_is_off_by_default_windowed_and_isolated() -> None:
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    fetched: list[str] = []

    def fetch(url: str) -> str:
        fetched.append(url)
        return _CENSUS_HTML if "census.gov" in url else ics

    now = datetime(2026, 9, 5, tzinfo=UTC)
    off_rows, _ = collect_macro_releases(now, MacroSourceConfig(fetch_text=fetch))
    assert not any("census.gov" in url for url in fetched)
    assert not any(row["event_id"].startswith("US:CENSUS:") for row in off_rows)

    on_rows, receipts = collect_macro_releases(now, MacroSourceConfig(fetch_text=fetch, include_census_schedule=True))
    # 최신 연도 목록 + 올해 목록 두 쪽(같은 행은 하나로) + 발표값 피드 하나.
    assert sum("census.gov" in url for url in fetched) == 3
    assert any(url.endswith("economic-indicators/indicator.xml") for url in fetched)
    assert any(url.endswith("calendar-listview-2026.html") for url in fetched)
    ids = {row["event_id"] for row in on_rows}
    assert {"US:CENSUS:RETAIL_SALES:2026-09-16", "US:CENSUS:NEW_HOME_SALES:2026-12-24"} <= ids
    assert "US:CENSUS:RETAIL_SALES:2024-01-17" not in ids       # 창 밖 과거 일정은 적재하지 않는다
    receipt = next(r for r in receipts if r.get("source") == "CENSUS")
    assert receipt["status"] == "OK" and receipt["row_count"] == 2
    assert {row["source_status"] for row in on_rows if row["schedule_source"] == "CENSUS"} == {"LIVE_OK"}

    def failing(url: str) -> str:
        if "census.gov" in url:
            raise TimeoutError("no route")
        return ics

    rows, receipts = collect_macro_releases(now, MacroSourceConfig(fetch_text=failing, include_census_schedule=True))
    assert [row["event_id"] for row in rows] == ["US:BLS:CPI:2026-09-10"]
    receipt = next(r for r in receipts if r.get("source") == "CENSUS")
    assert receipt["status"] == "ERROR" and receipt["error_type"] == "TimeoutError"


# Census Economic Briefing Room RSS 의 실측 모양(2026-10-21 indicator.xml 에서 넷만 — 추적 셋과 추적 밖 하나).  유의성 표지
# (* · °)와 "-0.0" 이 그대로 있다.
_CENSUS_FEED = """<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
  <channel>
    <title>U.S. Census Bureau Economic Briefing Room</title>
    <pubDate>Tue, 20 Oct 2026 16:00:09 -0400</pubDate>
    <item>
      <title>New Residential Construction</title>
      <description><![CDATA[Privately-owned housing starts in September 2026 were at a seasonally adjusted annual rate of 1,221,000.  This is 5.2 percent (+/- 11.8%)* below the revised August 2026 estimate of 1,288,000.<p><br>September 2026: -5.2* % Change<br>August 2026 (r): -5.9* % Change<br></p>]]></description>
      <guid isPermaLink="false">housing_starts</guid>
      <pubDate>Tue, 20 Oct 2026 08:30:00 -0400</pubDate>
    </item>
    <item>
      <title>Manufacturing and Trade Inventories and Sales</title>
      <description><![CDATA[U.S. total business end-of-month inventories for August 2026 were $2,818.8 billion, up 0.4 percent (+/- 0.1 percent) from last month.<p><br>August 2026: +0.4 % Change in Inventories<br>July 2026 (r): +0.9 % Change in Inventories<br></p>]]></description>
      <guid isPermaLink="false">business_sales</guid>
      <pubDate>Thu, 15 Oct 2026 10:00:00 -0400</pubDate>
    </item>
    <item>
      <title>Advance Monthly Sales for Retail and Food Services</title>
      <description><![CDATA[U.S. retail and food services sales for September 2026 were $745.0 billion, up 0.8 percent (+/-0.4 percent) from the previous month.<p><br>September 2026: +0.8 % Change<br>August 2026 (r): +1.3 % Change<br></p>]]></description>
      <guid isPermaLink="false">retail_sales</guid>
      <pubDate>Thu, 15 Oct 2026 08:30:00 -0400</pubDate>
    </item>
    <item>
      <title>Advance Monthly Manufacturers' Shipments, Inventories, and Orders</title>
      <description><![CDATA[New orders for manufactured durable goods in August, down following two consecutive monthly increases, decreased $0.1 billion or virtually unchanged to $338.6 billion.<p><br>August 2026: -0.0° % Change<br>July 2026 (r): +0.9° % Change<br></p>]]></description>
      <guid isPermaLink="false">durable_goods</guid>
      <pubDate>Fri, 25 Sep 2026 08:30:00 -0400</pubDate>
    </item>
  </channel>
</rss>"""

# 같은 날 Census 일정 목록(2026 달력)의 그 세 행 — 발표 날짜·동부 시각·대상 기간.
_CENSUS_RELEASES_HTML = """
<table><tr height="20">
   <td height="20"><a href="/retail">Advance Monthly Sales for Retail and Food Services</a></td>
   <td sorttable_customkey="202610150830">October 15, 2026</td>
   <td>8:30 AM</td>
   <td>September 2026</td>
</tr>
<tr height="20">
   <td height="20"><a href="/construction/nrc">New Residential Construction (Building Permits, Housing Starts, and Housing Completions)</a></td>
   <td sorttable_customkey="202610200830">October 20, 2026</td>
   <td>8:30 AM</td>
   <td>September 2026</td>
</tr>
<tr height="20">
   <td height="20"><a href="/m3">Advance Report on Durable Goods--Manufacturers' Shipments, Inventories, and Orders</a></td>
   <td sorttable_customkey="202609250830">September 25, 2026</td>
   <td>8:30 AM</td>
   <td>August 2026</td>
</tr>
<tr height="20">
   <td height="20"><a href="/m3">Advance Report on Durable Goods--Manufacturers' Shipments, Inventories, and Orders</a></td>
   <td sorttable_customkey="202610270830">October 27, 2026</td>
   <td>8:30 AM</td>
   <td>September 2026</td>
</tr></table>
"""


def test_census_feed_reads_each_tracked_release() -> None:
    feed, stats = parse_census_indicator_feed(_CENSUS_FEED)
    assert feed["HOUSING_STARTS"] == {
        "guid": "housing_starts", "released_at_utc": "2026-10-20T12:30:00Z", "data_period": "2026-09",
        "actual": -5.2, "previous_period": "2026-08", "previous": -5.9,
    }
    assert feed["RETAIL_SALES"]["actual"] == 0.8 and feed["RETAIL_SALES"]["previous"] == 1.3
    durable = feed["DURABLE_GOODS"]
    assert (durable["data_period"], durable["previous_period"], durable["previous"]) == ("2026-08", "2026-07", 0.9)
    assert durable["actual"] == 0.0 and str(durable["actual"]) == "0.0"   # "-0.0" 은 0
    assert stats == {"item_count": 4, "tracked_indicator_count": 3,
                     "read": ["DURABLE_GOODS", "HOUSING_STARTS", "RETAIL_SALES"], "unreadable": []}


def test_census_actuals_attach_to_their_release_only_after_publication() -> None:
    rows, _ = parse_census_calendar(_CENSUS_RELEASES_HTML)
    feed, _ = parse_census_indicator_feed(_CENSUS_FEED)
    # 10-20 08:00 ET: 소매판매(10-15)·내구재(9-25)는 발표됨, 주택착공(10-20 08:30)은 아직 — 값 없음.
    before = {r["event_id"]: r for r in attach_census_actuals(rows, feed, now=datetime(2026, 10, 20, 12, 0, tzinfo=UTC))}
    retail = before["US:CENSUS:RETAIL_SALES:2026-10-15"]
    assert {key: retail[key] for key in ACTUAL_RECEIPT_FIELDS} == {
        "event_id": "US:CENSUS:RETAIL_SALES:2026-10-15", "kind": "RETAIL_SALES", "country": "US",
        "actual": 0.8, "unit": "%", "data_period": "2026-09", "released_at_utc": "2026-10-15T12:30:00Z",
        "actual_source": "CENSUS_ECONOMIC_BRIEFING_ROOM", "actual_series_id": "retail_sales",
        "actual_calculation": "MOM_PERCENT", "actual_basis": "RELEASE_HEADLINE",
        "actual_previous_current_series": 1.3, "actual_previous_period": "2026-08",
    }
    assert retail["quality"] == "OFFICIAL_RELEASE_HEADLINE"
    assert before["US:CENSUS:DURABLE_GOODS:2026-09-25"]["actual"] == 0.0
    assert "actual" not in before["US:CENSUS:HOUSING_STARTS:2026-10-20"]
    # 다음 내구재(10-27)에는 지난 발표(9-25)의 값을 붙이지 않는다.
    assert "actual" not in before["US:CENSUS:DURABLE_GOODS:2026-10-27"]
    after = {r["event_id"]: r for r in attach_census_actuals(rows, feed, now=datetime(2026, 10, 20, 12, 31, tzinfo=UTC))}
    assert after["US:CENSUS:HOUSING_STARTS:2026-10-20"]["actual"] == -5.2
    # 일정 행의 대상 기간이 피드의 달과 다르면 붙이지 않는다.
    shifted = [dict(row, data_period="2026-08") for row in rows if row["kind"] == "RETAIL_SALES"]
    assert "actual" not in attach_census_actuals(shifted, feed, now=datetime(2026, 10, 21, tzinfo=UTC))[0]


def test_census_actuals_reach_the_ledger_with_their_receipt(tmp_path) -> None:
    ics = _calendar("BEGIN:VEVENT", "DTSTART:20261113T133000Z", "SUMMARY:Consumer Price Index", "END:VEVENT")

    def fetch(url: str) -> str:
        if url.endswith("indicator.xml"):
            return _CENSUS_FEED
        return _CENSUS_RELEASES_HTML if "census.gov" in url else ics

    now = datetime(2026, 10, 21, 8, 0, tzinfo=UTC)
    rows, receipts = collect_macro_releases(now, MacroSourceConfig(fetch_text=fetch, include_census_schedule=True))
    by_id = {row["event_id"]: row for row in rows}
    assert by_id["US:CENSUS:HOUSING_STARTS:2026-10-20"]["actual"] == -5.2
    assert by_id["US:CENSUS:RETAIL_SALES:2026-10-15"]["source_status"] == "LIVE_OK"
    receipt = next(r for r in receipts if r.get("source") == "CENSUS_ECONOMIC_BRIEFING_ROOM")
    assert receipt["status"] == "OK" and receipt["row_count"] == 3
    assert receipt["raw_sha256"] == hashlib.sha256(_CENSUS_FEED.encode()).hexdigest()
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    store.capture(rows, receipts)
    kept = {row["event_id"]: row for row in store.latest(None, None)}
    assert kept["US:CENSUS:HOUSING_STARTS:2026-10-20"]["actual"] == -5.2
    assert kept["US:CENSUS:HOUSING_STARTS:2026-10-20"]["actual_source"] == "CENSUS_ECONOMIC_BRIEFING_ROOM"

    def feed_down(url: str) -> str:
        if url.endswith("indicator.xml"):
            raise TimeoutError("no route")
        return fetch(url)

    rows, receipts = collect_macro_releases(now, MacroSourceConfig(fetch_text=feed_down, include_census_schedule=True))
    assert not any(row.get("actual_source") == "CENSUS_ECONOMIC_BRIEFING_ROOM" for row in rows)
    assert next(r for r in receipts if r.get("source") == "CENSUS")["status"] == "OK"   # 일정은 그대로
    failed = next(r for r in receipts if r.get("source") == "CENSUS_ECONOMIC_BRIEFING_ROOM")
    assert failed["status"] == "ERROR" and failed["error_type"] == "TimeoutError"


def test_a_later_schedule_only_capture_keeps_the_census_actual(tmp_path) -> None:
    """The feed holds one release per indicator: the day after the next release the past row is captured
    schedule-only again (no actual) — the folded actual and its "2026-09" period must stand: the calendar
    states the period in the same form."""
    ics = _calendar("BEGIN:VEVENT", "DTSTART:20261113T133000Z", "SUMMARY:Consumer Price Index", "END:VEVENT")

    def fetch(url: str) -> str:
        if url.endswith("indicator.xml"):
            return _CENSUS_FEED
        return _CENSUS_RELEASES_HTML if "census.gov" in url else ics

    def no_feed(url: str) -> str:
        if url.endswith("indicator.xml"):
            return _CENSUS_FEED.replace("housing_starts", "housing_starts_next")
        return fetch(url)

    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    rows, receipts = collect_macro_releases(
        datetime(2026, 10, 21, 8, 0, tzinfo=UTC), MacroSourceConfig(fetch_text=fetch, include_census_schedule=True))
    store.capture(rows, receipts)
    rows, receipts = collect_macro_releases(
        datetime(2026, 10, 22, 8, 0, tzinfo=UTC), MacroSourceConfig(fetch_text=no_feed, include_census_schedule=True))
    later = {row["event_id"]: row for row in rows}["US:CENSUS:HOUSING_STARTS:2026-10-20"]
    assert "actual" not in later and later["data_period"] == "2026-09"
    store.capture(rows, receipts)
    kept = {row["event_id"]: row for row in store.latest(None, None)}["US:CENSUS:HOUSING_STARTS:2026-10-20"]
    assert kept["actual"] == -5.2 and kept["data_period"] == "2026-09"
    assert kept["released_at_utc"] == "2026-10-20T12:30:00Z"


# ── BLS 제목 분류 · 원장 발표 범위(2026-11-01: 원장의 NFP 이력에 재향군인 고용·ADP 가 섞인 결함) ─────────────

# 두 언어가 따르는 한 정의의 사례 표 — Rust ``macro_release/scope.rs`` 시험도 같은 파일을 읽는다.
_SCOPE_CASES = json.loads(
    (Path(__file__).resolve().parents[2] / "rust" / "stock-host" / "tests" / "fixtures"
     / "macro_release_scope" / "cases.json").read_text(encoding="utf-8"))


def test_release_scope_constants_are_the_shared_definition() -> None:
    from stockbot.shared.contracts import macro_release_scope as scope

    definition = _SCOPE_CASES["definition"]
    hour, minute = scope.BLS_RELEASE_CLOCK_ET
    assert definition["policy_version"] == scope.RELEASE_SCOPE_VERSION
    assert definition["bls_release_title_kinds"] == scope.BLS_RELEASE_TITLE_KINDS
    assert definition["bls_release_clock_et"] == f"{hour:02d}:{minute:02d}"
    assert definition["retired_us_schedule_sources"] == sorted(scope.RETIRED_US_SCHEDULE_SOURCES)
    assert definition["reasons"] == {"retired_schedule": scope.EXCLUDED_RETIRED_SCHEDULE,
                                     "bls_title": scope.EXCLUDED_BLS_TITLE, "bls_clock": scope.EXCLUDED_BLS_CLOCK}


# 2026-11-01 BLS ICS 실측 제목: 추적 셋은 꾸밈 없는 제목(모두 08:30 ET), 자료월 꼬리만 허용, 같은 낱말을 품은
# 다른 BLS 발표(재향군인 고용·고용비용지수 …)와 BEA 발표는 kind 가 없다.
@pytest.mark.parametrize("case", _SCOPE_CASES["titles"], ids=lambda case: case["title"] or "<empty>")
def test_bls_title_classifier_is_exact_title_only(case) -> None:
    from stockbot.shared.contracts.macro_release_scope import bls_release_kind

    assert bls_release_kind(case["title"]) == case["kind"]


@pytest.mark.parametrize("case", _SCOPE_CASES["rows"], ids=lambda case: case["case"])
def test_release_scope_rows_of_the_shared_table(case) -> None:
    from stockbot.shared.contracts.macro_release_scope import release_scope_exclusion

    assert release_scope_exclusion(case["row"]) == case["reason"]


def test_bls_ics_veterans_release_no_longer_becomes_nfp() -> None:
    """실측 2025-03 의 하루: 고용상황(08:30) 뒤 3월 20일 10:00 의 재향군인 고용·주 JOLTS — NFP 는 하나뿐."""
    rows, stats = parse_bls_calendar_detail(_calendar(
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20250307T083000", "SUMMARY:Employment Situation", "END:VEVENT",
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20250320T100000", "SUMMARY:Employment Situation of Veterans",
        "END:VEVENT",
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20250320T100000", "SUMMARY:State Job Openings and Labor Turnover",
        "END:VEVENT",
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20260428T100000", "SUMMARY:Employment Situation of Veterans",
        "END:VEVENT",
    ))
    assert [(row["event_id"], row["scheduled_at_utc"], row["source_title"]) for row in rows] == [
        ("US:BLS:NFP:2025-03-07", "2025-03-07T13:30:00Z", "Employment Situation"),
    ]
    assert stats["dropped_counts"] == {"NO_KIND_MATCH": 3}
    assert stats["kind_counts"] == {"NFP": 1}


def _scope_capture(store: MacroReleaseStore, rows: list[dict]) -> None:
    store.capture(rows, [{
        "event_id": row["event_id"], "captured_at_utc": "2026-10-31T19:30:01Z",
        "source_type": row.get("source_type") or "FACT",
        "raw_sha256": hashlib.sha256(row["event_id"].encode()).hexdigest(),
    } for row in rows])


def _ledger_like_rows() -> list[dict]:
    """The live ledger's shapes (read-only probe 2026-11-01), trimmed to the fields that matter."""
    bls = {"schema": "macro_release.v1", "country": "US", "source_type": "FACT", "schedule_source": "BLS",
           "source_url": "https://www.bls.gov/schedule/news_release/"}
    fe = {"schema": "macro_release.v1", "country": "US", "source_type": "SURVEY_CONSENSUS",
          "schedule_source": "FAIRECONOMY_WEEKLY_EXPORT", "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT"}
    return [
        # 실제 고용상황(08:30 ET) — 주간 export 컨센서스가 이 공식 행 자체에 조인돼 있다.
        {**bls, "event_id": "US:BLS:NFP:2026-09-04", "kind": "NFP", "scheduled_at_utc": "2026-09-04T12:30:00Z",
         "released_at_utc": "2026-09-04T12:30:00Z", "actual": 133.0, "data_period": "2026-08",
         "survey_consensus": 55.0, "consensus_source": "FAIRECONOMY_WEEKLY_EXPORT",
         "consensus_captured_at_utc": "2026-09-04T04:55:02Z", "quality": "OFFICIAL_CURRENT_SERIES"},
        {**bls, "event_id": "US:BLS:NFP:2026-04-03", "kind": "NFP", "scheduled_at_utc": "2026-04-03T12:30:00Z",
         "actual": 214.0, "data_period": "2026-03"},
        # 제목 없는 옛 행 — 10:00 ET 의 재향군인 고용이 NFP 로 들어간 것(당시 NFP 값 214 가 복사됨).
        {**bls, "event_id": "US:BLS:NFP:2026-04-28", "kind": "NFP", "scheduled_at_utc": "2026-04-28T14:00:00Z",
         "actual": 214.0, "data_period": "2026-03", "actual_basis": "CURRENT_OFFICIAL_SERIES"},
        {**bls, "event_id": "US:BLS:CPI:2026-09-11", "kind": "CPI", "scheduled_at_utc": "2026-09-11T12:30:00Z"},
        # 공식 일정에 없던 보조 단독 행: 08:15 ET 의 ADP 를 NFP 로, CPI 발표의 근원 CPI 를 따로.
        {**fe, "event_id": "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02", "kind": "NFP",
         "scheduled_at_utc": "2026-09-02T12:15:00Z", "survey_consensus": 47.0, "actual": 162.0,
         "quality": "SUPPLEMENTAL_ONLY"},
        {**fe, "event_id": "US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-09-11", "kind": "CORE_CPI",
         "scheduled_at_utc": "2026-09-11T12:30:00Z", "survey_consensus": 0.2},
        # schedule_source 를 싣지 않은 옛 USD 행도 id 로 알아본다.
        {"event_id": "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23", "kind": "PPI", "country": "USD",
         "scheduled_at_utc": "2026-07-23T12:30:00Z"},
        # 해외 보조 일정은 대응할 공식 일정이 없어 그대로 남는다.
        {**fe, "event_id": "CNY:FAIRECONOMY_WEEKLY_EXPORT:CPI_Y_Y:2026-09-09", "kind": "CPI_Y_Y", "country": "CNY",
         "scheduled_at_utc": "2026-09-09T01:30:00Z", "consensus_source": None},
        # 제목을 실은 새 행은 제목으로만 판정한다(시각 무관).
        {**bls, "event_id": "US:BLS:NFP:2027-03-19", "kind": "NFP", "scheduled_at_utc": "2027-03-19T12:30:00Z",
         "source_title": "Employment Situation of Veterans"},
        {**bls, "event_id": "US:BLS:NFP:2027-05-07", "kind": "NFP", "scheduled_at_utc": "2027-05-07T14:00:00Z",
         "source_title": "Employment Situation"},
    ]


def test_ledger_read_leaves_out_non_release_rows_with_counted_reasons(tmp_path) -> None:
    path = tmp_path / "macro_releases.sqlite3"
    store = MacroReleaseStore(path)
    _scope_capture(store, _ledger_like_rows())
    before = path.read_bytes()

    rows, excluded = MacroReleaseStore(path, read_only=True).latest_with_exclusions(None, None)

    kept = {row["event_id"]: row for row in rows}
    assert sorted(kept) == [
        "CNY:FAIRECONOMY_WEEKLY_EXPORT:CPI_Y_Y:2026-09-09", "US:BLS:CPI:2026-09-11", "US:BLS:NFP:2026-04-03",
        "US:BLS:NFP:2026-09-04", "US:BLS:NFP:2027-05-07",
    ]
    assert excluded == {
        "policy_version": "macro-release-scope.v1",
        "counts": {"RETIRED_SUPPLEMENTAL_SCHEDULE": 3, "BLS_UNTITLED_OFF_RELEASE_CLOCK": 1,
                   "BLS_TITLE_NOT_THIS_RELEASE": 1},
        "event_ids": {
            "RETIRED_SUPPLEMENTAL_SCHEDULE": [
                "US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-09-11", "US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-02",
                "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-07-23"],
            "BLS_UNTITLED_OFF_RELEASE_CLOCK": ["US:BLS:NFP:2026-04-28"],
            "BLS_TITLE_NOT_THIS_RELEASE": ["US:BLS:NFP:2027-03-19"],
        },
    }
    # 보조 export 의 컨센서스는 공식 행에 붙은 그대로다(조인 무손상).
    assert kept["US:BLS:NFP:2026-09-04"]["survey_consensus"] == 55.0
    assert kept["US:BLS:NFP:2026-09-04"]["consensus_source"] == "FAIRECONOMY_WEEKLY_EXPORT"
    # latest() 와 게시 판독(publication_read)도 같은 범위 — 원장 바이트는 그대로(행 삭제·재작성 없음).
    assert sorted(row["event_id"] for row in store.latest(None, None)) == sorted(kept)
    with store.publication_read("2026-01-01T00:00:00Z", "2027-12-31T00:00:00Z",
                                as_of_utc="2026-11-01T00:00:00Z") as published:
        assert sorted(row["event_id"] for row in published) == sorted(kept)
    assert path.read_bytes() == before


def test_nfp_history_from_the_ledger_is_only_the_0830_et_release(tmp_path) -> None:
    """회귀: 원장의 NFP 이력에 10:00 ET(재향군인 고용)·08:15 ET(ADP) 행이 없다 — 옛 행 + 고친 수집 한 번."""
    from zoneinfo import ZoneInfo

    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    _scope_capture(store, [row for row in _ledger_like_rows()
                           if not row["event_id"].endswith(("2027-03-19", "2027-05-07"))])
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20261106T083000", "SUMMARY:Employment Situation", "END:VEVENT",
        "BEGIN:VEVENT", "DTSTART;TZID=US-Eastern:20270318T100000", "SUMMARY:Employment Situation of Veterans",
        "END:VEVENT",
    )
    rows, receipts = collect_macro_releases(datetime(2026, 11, 1, 3, 0, tzinfo=UTC),
                                            MacroSourceConfig(fetch_text=lambda _url: ics))
    store.capture(rows, receipts)

    nfp = [row for row in store.latest(None, None) if row["kind"] == "NFP"]
    clocks = {row["event_id"]: datetime.fromisoformat(row["scheduled_at_utc"].replace("Z", "+00:00"))
              .astimezone(ZoneInfo("America/New_York")).strftime("%H:%M") for row in nfp}
    assert clocks == {"US:BLS:NFP:2026-04-03": "08:30", "US:BLS:NFP:2026-09-04": "08:30",
                      "US:BLS:NFP:2026-11-06": "08:30"}

