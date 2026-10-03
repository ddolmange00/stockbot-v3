from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest

from stockbot.market_data.macro_release_store import MACRO_FOLD_POLICY_VERSION, MacroReleaseStore
from stockbot.markets.us.sources.official_macro_releases import (
    MacroSourceConfig,
    attach_bls_actuals,
    collect_macro_releases,
    merge_release_rows,
    parse_bls_calendar,
    parse_bls_calendar_detail,
    parse_bls_series,
)
from stockbot.shared.contracts.macro_actual import ACTUAL_RECEIPT_FIELDS


def _calendar(*events: str) -> str:
    return "\r\n".join(("BEGIN:VCALENDAR", *events, "END:VCALENDAR"))


def test_official_actual_wins_without_erasing_pre_release_consensus() -> None:
    merged = merge_release_rows(
        official=[{
            "event_id": "US:BLS:CPI:2026-07",
            "actual": 2.7,
            "actual_source": "BLS",
        }],
        supplemental=[{
            "event_id": "US:BLS:CPI:2026-07",
            "survey_consensus": 2.8,
            "consensus_captured_at_utc": "2026-08-12T11:55:00Z",
        }],
        release_time="2026-08-12T12:30:00Z",
    )

    assert merged[0]["actual"] == 2.7
    assert merged[0]["survey_consensus"] == 2.8
    assert merged[0]["quality"] == "OFFICIAL_ACTUAL_SUPPLEMENTAL_CONSENSUS"


def test_post_release_forecast_is_rejected() -> None:
    rows = merge_release_rows(
        official=[{"event_id": "US:BLS:CPI:2026-07", "actual": 2.7}],
        supplemental=[{
            "event_id": "US:BLS:CPI:2026-07",
            "survey_consensus": 2.7,
            "consensus_captured_at_utc": "2026-08-12T12:31:00Z",
        }],
        release_time="2026-08-12T12:30:00Z",
    )

    # 값뿐 아니라 증빙 스탬프(수집시각·출처·원문)도 실리지 않는다 — 스탬프가 실리면 저장소 fold 가
    # 발표 전 유효 캡처의 PIT 증빙을 발표 후 시각으로 덮는다(감사 A4 회귀 락).
    assert rows[0].get("survey_consensus") is None
    assert rows[0].get("consensus_captured_at_utc") is None
    assert rows[0].get("survey_consensus_raw") is None
    assert rows[0]["consensus_rejected_reason"] == "CAPTURED_AFTER_RELEASE"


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


def test_missing_forecast_from_real_collector_cannot_restamp_previous_observation(tmp_path):
    from stockbot.analysis.macro_interpretation import usable_consensus

    ics = _calendar("BEGIN:VEVENT", "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT")
    store = MacroReleaseStore(tmp_path / "macro.sqlite3")
    captures = []
    for minute, forecast in [(0, "0.2%"), (5, "not-reported")]:
        raw = json.dumps([{"title": "CPI m/m", "country": "USD",
            "date": "2026-08-12T12:30:00+00:00", "forecast": forecast, "previous": "0.1%"}])
        rows, receipts = collect_macro_releases(datetime(2026, 8, 12, 12, minute, tzinfo=UTC),
            MacroSourceConfig(include_supplemental_consensus=True,
                fetch_text=lambda url, raw=raw: ics if url.endswith("bls.ics") else raw))
        store.capture(rows, receipts)
        captures.append(rows[0])
    event = store.latest(None, None)[0]
    assert usable_consensus(event) == (.2, None)
    assert event["consensus_captured_at_utc"] == "2026-08-12T12:00:00Z"
    assert event["survey_consensus_raw"] == "0.2%"
    assert captures[1]["consensus_rejected_reason"] == "FORECAST_UNAVAILABLE"
    assert captures[1]["consensus_rejected_input"]["survey_consensus_raw"] == "not-reported"
    assert captures[1]["consensus_rejected_input"]["consensus_captured_at_utc"] == "2026-08-12T12:05:00Z"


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


def test_foreign_calendar_without_numeric_expectation_keeps_latest_raw_capture(tmp_path):
    store = MacroReleaseStore(tmp_path / "macro.sqlite3")
    for minute, forecast in [(0, "0.3%"), (5, "0.5%")]:
        raw = json.dumps([{"title": "German CPI m/m", "country": "EUR",
            "date": "2026-08-12T12:30:00+00:00", "forecast": forecast}])
        rows, receipts = collect_macro_releases(datetime(2026, 8, 12, 12, minute, tzinfo=UTC),
            MacroSourceConfig(include_supplemental_consensus=True, supplemental_countries=frozenset({"EUR"}),
                fetch_text=lambda url, raw=raw: _calendar() if url.endswith("bls.ics") else raw))
        store.capture(rows, receipts)
    [current] = store.latest(None, None)
    assert current["survey_consensus"] is None
    assert current["survey_consensus_raw"] == "0.5%"
    assert current["consensus_captured_at_utc"] == "2026-08-12T12:05:00Z"
    assert current["unapplied_capture_inputs"]["survey_consensus"]["fields"]["survey_consensus_raw"] == "0.5%"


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


def test_supplemental_failure_does_not_erase_official_bls_rows() -> None:
    ics = "\r\n".join((
        "BEGIN:VCALENDAR", "BEGIN:VEVENT", "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT", "END:VCALENDAR",
    ))

    def fetch(url: str) -> str:
        if url.endswith("bls.ics"):
            return ics
        raise RuntimeError("429")

    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_supplemental_consensus=True),
    )
    assert [row["kind"] for row in rows] == ["CPI"]
    assert any(
        receipt.get("source") == "FAIRECONOMY_WEEKLY_EXPORT"
        and receipt.get("status") == "ERROR"
        for receipt in receipts
    )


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
            "SUMMARY:Gross Domestic Product",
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


def test_supplemental_only_event_never_claims_the_bls_namespace() -> None:
    ics = _calendar(
        "BEGIN:VEVENT",
        "DTSTART;TZID=US-Eastern:20260812T083000",
        "SUMMARY:Consumer Price Index for July 2026",
        "END:VEVENT",
    )
    supplemental = json.dumps([
        {"title": "Consumer Price Index m/m", "country": "USD",
         "date": "2026-08-12T12:30:00+00:00", "forecast": "2.8%", "previous": "2.7%"},
        {"title": "Producer Price Index m/m", "country": "USD",
         "date": "2026-08-14T12:30:00+00:00", "forecast": "0.2%", "previous": "0.1%"},
    ])

    rows, _receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda url: ics if url.endswith("bls.ics") else supplemental,
            include_supplemental_consensus=True,
        ),
    )

    by_id = {row["event_id"]: row for row in rows}
    # BLS 일정이 있는 CPI 만 공식 id 로 합쳐지고, 일정에 없는 PPI 는 보조 네임스페이스로 남는다.
    # 보조 값은 단위 접미사("%"·"K")를 검증해 수치로 파싱한다 — 문자열이 해석기 _number 에서
    # 조용히 버려지던 잠복 결함의 회귀 락.  원문은 survey_consensus_raw 로 보존된다.
    assert by_id["US:BLS:CPI:2026-08-12"]["survey_consensus"] == 2.8
    assert by_id["US:BLS:CPI:2026-08-12"]["survey_consensus_raw"] == "2.8%"
    assert by_id["US:BLS:CPI:2026-08-12"]["quality"] == "OFFICIAL_SCHEDULE_SUPPLEMENTAL_CONSENSUS"
    assert "US:BLS:PPI:2026-08-14" not in by_id
    ppi = by_id["US:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-08-14"]
    assert ppi["quality"] == "SUPPLEMENTAL_CONSENSUS_ONLY"
    assert ppi["schedule_source"] == "FAIRECONOMY_WEEKLY_EXPORT"


def test_supplemental_matches_probed_feed_vocabulary_and_rejects_wrong_units() -> None:
    """실측(2026-08-26) 피드 어휘 계약 — 축약형 제목 매칭 · 단위 파싱 · 오조인 차단.

    ①"CPI m/m"·"Non-Farm Employment Change" 가 매칭되고 ②"Personal Income m/m"(소득)이 PCE
    물가로 오조인되지 않으며 ③"Core PPI m/m"는 추적 시계열이 없어 버려지고 ④기대 단위 접미사가
    아니면 값 추측 없이 버린다."""
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260910T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    supplemental = json.dumps([
        {"title": "CPI m/m", "country": "USD",
         "date": "2026-09-10T12:30:00+00:00", "forecast": "0.2%", "previous": "0.3%"},
        {"title": "Non-Farm Employment Change", "country": "USD",
         "date": "2026-09-04T12:30:00+00:00", "forecast": "22K", "previous": "-23K"},
        {"title": "Personal Income m/m", "country": "USD",
         "date": "2026-09-10T12:30:00+00:00", "forecast": "0.2%"},
        {"title": "Core PPI m/m", "country": "USD",
         "date": "2026-09-11T12:30:00+00:00", "forecast": "0.1%"},
        {"title": "CPI m/m", "country": "USD",
         "date": "2026-09-10T13:30:00+00:00", "forecast": "620K"},
    ])
    rows, _receipts = collect_macro_releases(
        datetime(2026, 9, 1, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda url: ics if url.endswith("bls.ics") else supplemental,
            include_supplemental_consensus=True,
        ),
    )
    by_id = {row["event_id"]: row for row in rows}
    assert by_id["US:BLS:CPI:2026-09-10"]["survey_consensus"] == 0.2
    nfp = by_id["US:FAIRECONOMY_WEEKLY_EXPORT:NFP:2026-09-04"]
    assert nfp["survey_consensus"] == 22.0 and nfp["previous_initial"] == -23.0
    # 오조인·단위 불일치·비추적 시계열은 행 자체가 없다(0 이나 배율 추측으로 강등하지 않는다).
    assert not any("PCE" in event_id for event_id in by_id)
    assert not any(":PPI:2026-09-11" in event_id for event_id in by_id)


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


def test_supplemental_only_tracked_kind_receives_the_official_actual_after_merge() -> None:
    """감사 A8 회귀 락 — actual 부착은 merge 뒤 전체 행에 걸린다.

    BLS ICS 에 별도 일정이 없는 CORE_CPI 가 보조 피드로만 등장해도, 같은 공식 시계열
    (CUSR0000SA0L1E)의 값이 부착돼 '데이터가 있는데 결손' 상태가 되지 않는다."""
    ics = _calendar(
        "BEGIN:VEVENT", "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT",
    )
    supplemental = json.dumps([
        {"title": "Core CPI m/m", "country": "USD",
         "date": "2026-08-12T12:30:00+00:00", "forecast": "0.2%"},
    ])
    series_payload = {
        "status": "REQUEST_SUCCEEDED",
        "Results": {"series": [
            {"seriesID": "CUSR0000SA0",
             "data": [{"year": "2026", "period": "M07", "value": "100.5"},
                      {"year": "2026", "period": "M06", "value": "100.0"}]},
            {"seriesID": "CUSR0000SA0L1E",
             "data": [{"year": "2026", "period": "M07", "value": "201.0"},
                      {"year": "2026", "period": "M06", "value": "200.0"}]},
        ]},
    }
    rows, _receipts = collect_macro_releases(
        datetime(2026, 8, 20, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda url: ics if url.endswith("bls.ics") else supplemental,
            fetch_json=lambda url, payload: series_payload,
            include_supplemental_consensus=True,
        ),
    )
    by_id = {row["event_id"]: row for row in rows}
    assert by_id["US:BLS:CPI:2026-08-12"]["actual"] == 0.5
    core = by_id["US:FAIRECONOMY_WEEKLY_EXPORT:CORE_CPI:2026-08-12"]
    assert core["actual"] == 0.5
    assert core["actual_series_id"] == "CUSR0000SA0L1E"
    assert core["actual_basis"] == "CURRENT_OFFICIAL_SERIES"


def test_row_source_status_follows_the_actual_source_state() -> None:
    supplemental = json.dumps([
        {"title": "Consumer Price Index m/m", "country": "USD",
         "date": "2026-08-12T12:30:00+00:00", "forecast": "2.8%"},
    ])

    def fetch(url: str) -> str:
        if url.endswith("bls.ics"):
            raise RuntimeError("503")
        return supplemental

    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_supplemental_consensus=True),
    )

    assert [receipt["status"] for receipt in receipts[:2]] == ["ERROR", "OK"]
    # BLS 가 죽은 회차의 행이 공식 일정·LIVE_OK 를 참칭하지 않는다.
    assert all(not row["event_id"].startswith("US:BLS:") for row in rows)
    assert rows[0]["source_status"] == "LIVE_OK"
    assert rows[0]["quality"] == "SUPPLEMENTAL_CONSENSUS_ONLY"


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


# ── W4-P0a: 무료 소스 3건 배선(ForexFactory 다통화 보존 · BEA 발표시각 · ADP 오조인 차단) ────
# fixture 는 전부 실응답에서 잘라온 것이다:
#   · ForexFactory 주간 export 실측(2026-08-30 주 · 114행 9통화 · KRW 0행)
#   · BEA ``release_dates.json`` 실호출(2026-09-05 · 200 · 9,053 B · 지표 31종)

_FF_MULTI_CURRENCY = json.dumps([
    {"title": "Non-Farm Employment Change", "country": "USD",
     "date": "2026-09-04T12:30:00+00:00", "forecast": "22K", "previous": "-23K",
     "impact": "High"},
    {"title": "ADP Non-Farm Employment Change", "country": "USD",
     "date": "2026-09-02T12:15:00+00:00", "forecast": "65K", "previous": "104K",
     "impact": "Medium"},
    {"title": "German Prelim CPI m/m", "country": "EUR",
     "date": "2026-08-31T06:29:00+00:00", "forecast": "0.3%", "previous": "0.8%",
     "impact": "Medium"},
    {"title": "Manufacturing PMI", "country": "CNY",
     "date": "2026-08-31T01:30:00+00:00", "forecast": "49.5", "previous": "49.2",
     "impact": "Low"},
    {"title": "Retail Sales y/y", "country": "JPY",
     "date": "2026-08-30T23:50:00+00:00", "forecast": "3.2%", "previous": "0.5%",
     "impact": "Low"},
])
_FF_ICS = "\r\n".join((
    "BEGIN:VCALENDAR", "BEGIN:VEVENT", "DTSTART:20260904T123000Z",
    "SUMMARY:Employment Situation for August 2026", "END:VEVENT", "END:VCALENDAR",
))
_WIDE_COUNTRIES = frozenset({"USD", "US", "EUR", "JPY", "CNY"})


def _ff_collect(*, countries=None, now=datetime(2026, 8, 30, tzinfo=UTC)):
    config = MacroSourceConfig(
        fetch_text=lambda url: _FF_ICS if url.endswith("bls.ics") else _FF_MULTI_CURRENCY,
        include_supplemental_consensus=True,
        **({"supplemental_countries": countries} if countries is not None else {}),
    )
    return collect_macro_releases(now, config)


def test_adp_private_estimate_never_becomes_an_nfp_event() -> None:
    """부분문자열 매칭 누수 회귀 락 — ADP 는 BLS 고용상황이 아니다.

    "adp non-farm employment change" 가 "non-farm employment change" 조각에 걸려
    ``US:FAIRECONOMY_WEEKLY_EXPORT:NFP:<ADP 날짜>`` 유령 이벤트를 만들던 결함(민간 추정치가
    공식 지표 kind 를 참칭)의 락이다.  실제 NFP 행은 그대로 살아야 한다.
    """
    rows, _receipts = _ff_collect()

    by_id = {row["event_id"]: row for row in rows}
    assert by_id["US:BLS:NFP:2026-09-04"]["survey_consensus"] == 22.0
    assert not any("2026-09-02" in event_id for event_id in by_id)
    assert not any(
        row["kind"] == "NFP" and row["schedule_source"] == "FAIRECONOMY_WEEKLY_EXPORT"
        for row in rows
    )


def test_supplemental_defaults_to_us_only_and_preserves_countries_when_widened() -> None:
    """생산자 다통화 보존은 **config 한 값**이고, 기본값은 기존 동작(US 전용) 그대로다."""
    default_rows, _ = _ff_collect()
    assert {row["country"] for row in default_rows} == {"US"}

    widened, receipts = _ff_collect(countries=_WIDE_COUNTRIES)
    by_id = {row["event_id"]: row for row in widened}

    # 1. 나라별 이름공간 — 같은 kind 가 다른 나라에서 충돌하지 않는다.
    german = by_id["EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-08-31"]
    assert german["country"] == "EUR" and german["title_raw"] == "German Prelim CPI m/m"
    # 2. 비-US 행은 추적 kind(CPI)로 승격되지 않는다 — 독일 CPI 는 유로존 CPI 가 아니다.
    assert not any(row["kind"] == "CPI" for row in widened)
    # 3. 숫자 컨센서스를 만들지 않는다(단위 미검증) — 원문 문자열만 싣는다.
    assert german["survey_consensus"] is None and german["survey_consensus_raw"] == "0.3%"
    assert german["previous_raw"] == "0.8%" and german["importance_raw"] == "Medium"
    # 4. 지수 단위(PMI)도 숫자로 파싱하지 않는다.
    pmi = by_id["CNY:FAIRECONOMY_WEEKLY_EXPORT:MANUFACTURING_PMI:2026-08-31"]
    assert pmi["survey_consensus"] is None and pmi["survey_consensus_raw"] == "49.5"
    # 5. 미국 행은 넓혀도 그대로다.
    assert by_id["US:BLS:NFP:2026-09-04"] == {
        row["event_id"]: row for row in default_rows
    }["US:BLS:NFP:2026-09-04"]
    assert any(r.get("source") == "FAIRECONOMY_WEEKLY_EXPORT" for r in receipts)


def test_widened_rows_never_change_the_us_event_gate_verdict(tmp_path) -> None:
    """소비 측 필터 이동의 무회귀 락 — 이벤트 게이트 US 판정은 두 겹으로 보호된다.

    1. ``filter_rows_by_country`` 를 거친 투영은 US 전용 수집과 **완전히 같다**.
    2. 필터를 안 거쳐도 비-US 행은 quality 가 SUPPLEMENTAL* 이라 게이트 계산에서 빠진다
       (``read_us_event_soon`` 의 공식-일정-only 규칙).
    """
    from stockbot.analysis.us_market_brief import (
        US_MARKET_BRIEF_FILENAME,
        _project_official_macro_rows,
        read_us_event_soon,
    )
    from stockbot.markets.us.sources.official_macro_releases import filter_rows_by_country

    us_only, _ = _ff_collect()
    widened, _ = _ff_collect(countries=_WIDE_COUNTRIES)

    assert _project_official_macro_rows(filter_rows_by_country(widened)) == (
        _project_official_macro_rows(us_only)
    )

    def _verdict(rows: list[dict]) -> bool | None:
        (tmp_path / US_MARKET_BRIEF_FILENAME).write_text(
            json.dumps({"econ_calendar": _project_official_macro_rows(rows)}), encoding="utf-8"
        )
        return read_us_event_soon(tmp_path, now=datetime(2026, 8, 31, 1, 0, tzinfo=UTC))

    # 8/31(KST 9/1) 창에는 공식 미국 일정이 없다 — 유럽·중국 행이 그날을 이벤트일로 만들면 안 된다.
    assert _verdict(us_only) is False
    assert _verdict(widened) is False
    assert all(
        str(row.get("quality") or "").startswith("SUPPLEMENTAL")
        for row in widened if row["country"] != "US"
    )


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
