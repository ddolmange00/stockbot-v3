"""KR-MC — 국가데이터처 경제지표 발표 캘린더 provider (W4-P0b).

fixture 는 2026-09-05 실호출 원문 그대로다(수정 0):
  * ``mods_news_plan_2026_09.html`` — ``GET https://mods.go.kr/newsPln.es?mid=a10305000000``
    200 · 99,132 B · sha256 b1e2f57dfc007aa79cbb80a8d71957674e43a83105f73f7f73579eabd10645dd
  * ``mods_annual_plan_2026.xlsx`` — ``GET https://mods.go.kr/ansk/file/schedule_2026.xlsx``
    200 · 21,230 B · sha256 573a508353d889978d0c67d89a4dff916aa90241d7770fc8f1d192207a158cd3

분기 테이블(원칙 H): 파서(실 fixture·합성 변형) × 시간대/PIT × 결손 사유 × 병합 우선순위 ×
캐시 cadence × 3상 판독 × 스토어 적재 계약.
"""
from __future__ import annotations

import hashlib
import json
import zipfile
from datetime import UTC, datetime, timedelta
from io import BytesIO
from pathlib import Path

import pytest

from stockbot.market_data.macro_release_store import MacroReleaseStore
from stockbot.markets.kr.sources.kr_macro_calendar import (
    ANNUAL_PLAN_URL_TEMPLATE,
    ANNUAL_SOURCE,
    KR_MACRO_CALENDAR_FILENAME,
    KR_MACRO_EVENT_SOON_SIZE_MULT_DEFAULT,
    LICENSE_STATUS,
    MONTHLY_PLAN_URL,
    MONTHLY_SOURCE,
    SOURCE_ATTRIBUTION,
    KrMacroCalendarConfig,
    collect_kr_macro_calendar,
    load_kr_macro_event_soon,
    load_kr_macro_upcoming,
    merge_plan_rows,
    parse_annual_plan,
    parse_monthly_plan,
    read_kr_macro_event_soon,
    refresh_kr_macro_calendar,
)

_FIX = Path(__file__).resolve().parents[1] / "fixtures"
_MONTHLY_FIXTURE = _FIX / "mods_news_plan_2026_09.html"
_ANNUAL_FIXTURE = _FIX / "mods_annual_plan_2026.xlsx"
_NOW = datetime(2026, 9, 5, 2, 0, tzinfo=UTC)  # 2026-09-05 11:00 KST


def _monthly_html() -> str:
    return _MONTHLY_FIXTURE.read_text(encoding="utf-8")


def _annual_bytes() -> bytes:
    return _ANNUAL_FIXTURE.read_bytes()


def _page(heading: str, rows: str) -> str:
    return (
        f"<html><body><h3>{heading}</h3><table><thead><tr>"
        "<th>보도일자</th><th>보도시간</th><th>보도자료명</th><th>담당과</th><th>비고</th>"
        f"</tr></thead><tbody>{rows}</tbody></table></body></html>"
    )


def _row(date_token: str, time_token: str, title: str, division: str = "물가동향과") -> str:
    return (
        f"<tr><td>{date_token}</td><td>{time_token}</td><td>{title}</td>"
        f"<td>{division}</td><td></td></tr>"
    )


# ── fixture provenance ────────────────────────────────────────────────────────────


def test_fixtures_are_the_probed_bytes():
    """파서 계약의 근거가 실호출 원문임을 고정한다(fixture 가 손대지면 여기서 깨진다)."""
    assert hashlib.sha256(_MONTHLY_FIXTURE.read_bytes()).hexdigest() == (
        "b1e2f57dfc007aa79cbb80a8d71957674e43a83105f73f7f73579eabd10645dd"
    )
    assert hashlib.sha256(_ANNUAL_FIXTURE.read_bytes()).hexdigest() == (
        "573a508353d889978d0c67d89a4dff916aa90241d7770fc8f1d192207a158cd3"
    )


# ── 월간 HTML 파서 ────────────────────────────────────────────────────────────────


def test_parse_monthly_plan_real_fixture_rows_and_kst_to_utc():
    rows, stats = parse_monthly_plan(_monthly_html())

    assert [row["event_id"] for row in rows] == [
        "KR:MODS:CPI:2026-09-02",
        "KR:MODS:EMPLOYMENT:2026-09-09",
        "KR:MODS:INDUSTRIAL_ACTIVITY:2026-09-30",
    ]
    cpi = rows[0]
    # 08:00 KST = 전일 23:00 UTC — 날짜가 하루 당겨지는 경계라 값으로 고정한다.
    assert cpi["scheduled_at_utc"] == "2026-09-01T23:00:00Z"
    assert cpi["scheduled_at_kst"] == "2026-09-02T08:00:00+09:00"
    assert cpi["country"] == "KR"
    assert cpi["kind"] == "CPI"
    assert cpi["source_type"] == "FACT"
    assert cpi["quality"] == "OFFICIAL_SCHEDULE"
    assert cpi["schedule_source"] == MONTHLY_SOURCE
    assert cpi["source_url"] == MONTHLY_PLAN_URL
    assert cpi["title"] == "2026년 8월 소비자물가동향"
    assert cpi["owner_division"] == "물가동향과"
    assert cpi["data_period"] == "2026-08"
    assert cpi["source_attribution"] == SOURCE_ATTRIBUTION
    # 일정 소스는 값 소스가 아니다 — actual 을 만들지 않는다.
    assert "actual" not in cpi

    assert stats["plan_year"] == 2026 and stats["plan_month"] == 9
    assert stats["table_row_count"] == 21
    assert stats["row_count"] == 3
    assert stats["dropped_counts"] == {"NO_KIND_MATCH": 18}
    assert "보도일자" in stats["header_seen"] and "보도시간" in stats["header_seen"]


def test_parse_monthly_plan_ignores_untracked_press_items():
    rows, _ = parse_monthly_plan(_monthly_html())
    titles = {row["title"] for row in rows}
    assert not any("MOU" in title or "회의" in title for title in titles)


def test_parse_monthly_plan_without_plan_year_makes_no_rows():
    html = _page("보도계획", _row("09.02.(수)", "08:00", "2026년 8월 소비자물가동향"))
    rows, stats = parse_monthly_plan(html)
    assert rows == []
    assert stats["dropped_counts"] == {"NO_PLAN_PERIOD": 1}
    assert stats["plan_year"] is None


def test_parse_monthly_plan_drops_weekday_mismatch():
    """요일 토큰이 어긋나면 날짜를 만들지 않는다(문서 연도 문맥 오류를 UTC 사실로 승격 금지)."""
    html = _page(
        "2026년 09월 보도계획", _row("09.02.(월)", "08:00", "2026년 8월 소비자물가동향")
    )
    rows, stats = parse_monthly_plan(html)
    assert rows == []
    assert stats["dropped_counts"] == {"WEEKDAY_MISMATCH": 1}


def test_parse_monthly_plan_drops_row_without_time():
    html = _page("2026년 09월 보도계획", _row("09.02.(수)", "", "2026년 8월 소비자물가동향"))
    rows, stats = parse_monthly_plan(html)
    assert rows == []
    assert stats["dropped_counts"] == {"UNPARSED_TIME": 1}


def test_parse_monthly_plan_accepts_year_rollover_only_with_matching_weekday():
    """12월 페이지의 1월 일정 = 연도 이월 후보 1개, 최종 판정은 요일 토큰."""
    html = _page(
        "2026년 12월 보도계획", _row("01.14.(목)", "08:00", "2026년 12월 및 연간 고용동향")
    )
    rows, _ = parse_monthly_plan(html)
    assert [row["event_id"] for row in rows] == ["KR:MODS:EMPLOYMENT:2027-01-14"]
    assert rows[0]["scheduled_at_utc"] == "2027-01-13T23:00:00Z"


def test_parse_monthly_plan_tolerates_real_date_token_variants():
    """실 원문 변형: 마침표 누락(``2.26(목)``)·공백 삽입(``9. 8.(화)``)."""
    html = _page(
        "2026년 09월 보도계획",
        _row("9. 8.(화)", "12:00", "2026년 8월 소비자물가동향")
        + _row("09.30.(수)", "08:00", "2026년 8월 산업활동동향"),
    )
    rows, stats = parse_monthly_plan(html)
    assert [row["event_id"] for row in rows] == [
        "KR:MODS:CPI:2026-09-08",
        "KR:MODS:INDUSTRIAL_ACTIVITY:2026-09-30",
    ]
    assert rows[0]["scheduled_at_utc"] == "2026-09-08T03:00:00Z"  # 12:00 KST
    assert stats["dropped_counts"] == {}


# ── 연간 XLSX 파서 ────────────────────────────────────────────────────────────────


def test_parse_annual_plan_real_fixture():
    rows, stats = parse_annual_plan(_annual_bytes())

    assert stats["plan_year"] == 2026
    assert stats["sheet_row_count"] == 202
    assert stats["row_count"] == 36  # 추적 3종 × 12개월
    assert stats["numeric_time_cells"] == 22
    assert stats["dropped_counts"] == {"NO_KIND_MATCH": 163}
    assert {row["kind"] for row in rows} == {"CPI", "EMPLOYMENT", "INDUSTRIAL_ACTIVITY"}
    assert rows[0]["event_id"] == "KR:MODS:EMPLOYMENT:2026-01-14"
    assert rows[0]["title"] == "2025년 12월 및 연간 고용동향"
    assert rows[0]["data_period"] == "2025-12"
    assert rows[0]["schedule_source"] == ANNUAL_SOURCE
    assert rows[0]["source_url"] == ANNUAL_PLAN_URL_TEMPLATE.format(year=2026)
    # 같은 발표를 월간 페이지도 말한다 — 두 소스의 시각이 실제로 일치함을 고정한다.
    monthly, _ = parse_monthly_plan(_monthly_html())
    annual_by_id = {row["event_id"]: row for row in rows}
    for row in monthly:
        assert annual_by_id[row["event_id"]]["scheduled_at_utc"] == row["scheduled_at_utc"]


def _mini_xlsx(*, time_cell: str, time_style: str, styles: str) -> bytes:
    shared = (
        '<?xml version="1.0"?><sst xmlns="http://schemas.openxmlformats.org/'
        'spreadsheetml/2006/main" count="3" uniqueCount="3">'
        "<si><t>2026년 국가데이터처 연간 보도계획</t></si>"
        "<si><t>9.30.(수)</t></si><si><t>2026년 8월 산업활동동향</t></si></sst>"
    )
    sheet = (
        '<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/'
        'spreadsheetml/2006/main"><sheetData>'
        '<row r="1"><c r="A1" t="s"><v>0</v></c></row>'
        f'<row r="2"><c r="A2" t="s"><v>1</v></c>'
        f'<c r="B2" s="{time_style}">{time_cell}</c>'
        '<c r="C2" t="s"><v>2</v></c></row>'
        "</sheetData></worksheet>"
    )
    buffer = BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr("xl/sharedStrings.xml", shared)
        archive.writestr("xl/styles.xml", styles)
        archive.writestr("xl/worksheets/sheet1.xml", sheet)
    return buffer.getvalue()


_TIME_STYLES = (
    '<?xml version="1.0"?><styleSheet xmlns="http://schemas.openxmlformats.org/'
    'spreadsheetml/2006/main"><numFmts count="1">'
    '<numFmt numFmtId="177" formatCode="hh:mm"/></numFmts>'
    '<cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="177"/></cellXfs></styleSheet>'
)
_TEXT_STYLES = (
    '<?xml version="1.0"?><styleSheet xmlns="http://schemas.openxmlformats.org/'
    'spreadsheetml/2006/main"><cellXfs count="2">'
    '<xf numFmtId="0"/><xf numFmtId="0"/></cellXfs></styleSheet>'
)


def test_parse_annual_plan_reads_excel_time_serial_only_with_time_format():
    """숫자 보도시간 셀(실측 22행)은 서식이 시각일 때만 시각이 된다."""
    rows, stats = parse_annual_plan(
        _mini_xlsx(time_cell="<v>0.5</v>", time_style="1", styles=_TIME_STYLES)
    )
    assert rows[0]["scheduled_at_utc"] == "2026-09-30T03:00:00Z"  # 0.5 = 12:00 KST
    assert stats["numeric_time_cells"] == 1


def test_parse_annual_plan_drops_numeric_time_without_time_format():
    rows, stats = parse_annual_plan(
        _mini_xlsx(time_cell="<v>0.5</v>", time_style="1", styles=_TEXT_STYLES)
    )
    assert rows == []
    assert stats["dropped_counts"] == {"TIME_CELL_NOT_TIME_FORMAT": 1}


def test_parse_annual_plan_rejects_non_xlsx_payload():
    with pytest.raises(ValueError):
        parse_annual_plan(b"<html>not a spreadsheet</html>")


# ── 병합(정본 우선순위·일정 변경 보존) ────────────────────────────────────────────


def test_merge_prefers_monthly_and_keeps_moved_annual_row():
    annual, _ = parse_annual_plan(_annual_bytes())
    moved = _page(
        "2026년 09월 보도계획", _row("09.03.(목)", "08:00", "2026년 8월 소비자물가동향")
    )
    monthly, _ = parse_monthly_plan(moved)

    canonical, superseded = merge_plan_rows(monthly, annual)
    ids = {row["event_id"] for row in canonical}
    assert "KR:MODS:CPI:2026-09-03" in ids
    assert "KR:MODS:CPI:2026-09-02" not in ids  # 유령 발표 금지
    assert [row["event_id"] for row in superseded] == ["KR:MODS:CPI:2026-09-02"]
    assert superseded[0]["quality"] == "OFFICIAL_SCHEDULE_SUPERSEDED"
    assert superseded[0]["superseded_by_event_id"] == "KR:MODS:CPI:2026-09-03"


def test_merge_deduplicates_identical_schedules():
    monthly, _ = parse_monthly_plan(_monthly_html())
    annual, _ = parse_annual_plan(_annual_bytes())
    canonical, superseded = merge_plan_rows(monthly, annual)
    assert len(canonical) == 36 and superseded == []
    assert len({row["event_id"] for row in canonical}) == 36


# ── 수집 receipt ─────────────────────────────────────────────────────────────────


def _config(*, text=None, raw=None) -> KrMacroCalendarConfig:
    return KrMacroCalendarConfig(
        fetch_text=text or (lambda url: _monthly_html()),
        fetch_bytes=raw or (lambda url: _annual_bytes()),
    )


def test_collect_records_source_receipts_with_raw_hash():
    monthly, annual, receipts = collect_kr_macro_calendar(
        _NOW, _config(), fetch_annual_year=2026
    )
    assert len(monthly) == 3 and len(annual) == 36
    by_source = {receipt["source"]: receipt for receipt in receipts}
    assert by_source[MONTHLY_SOURCE]["status"] == "OK"
    assert by_source[MONTHLY_SOURCE]["raw_sha256"] == hashlib.sha256(
        _monthly_html().encode()
    ).hexdigest()
    assert by_source[ANNUAL_SOURCE]["raw_sha256"] == hashlib.sha256(_annual_bytes()).hexdigest()
    assert by_source[ANNUAL_SOURCE]["captured_at_utc"] == "2026-09-05T02:00:00Z"


def test_collect_reports_fetch_failure_instead_of_empty_calendar():
    def boom(url: str) -> str:
        raise RuntimeError("network down")

    monthly, _, receipts = collect_kr_macro_calendar(_NOW, _config(text=boom))
    assert monthly == []
    receipt = next(r for r in receipts if r["source"] == MONTHLY_SOURCE)
    assert receipt["status"] == "ERROR"
    assert receipt["error_code"] == "SOURCE_FETCH_OR_PARSE_ERROR"
    assert receipt["error_type"] == "RuntimeError"


def test_collect_skips_annual_when_not_requested():
    calls: list[str] = []

    def raw(url: str) -> bytes:
        calls.append(url)
        return _annual_bytes()

    _, annual, receipts = collect_kr_macro_calendar(_NOW, _config(raw=raw))
    assert annual == [] and calls == []
    assert {receipt["source"] for receipt in receipts} == {MONTHLY_SOURCE}


# ── 일 캐시 갱신 ─────────────────────────────────────────────────────────────────


def test_refresh_disabled_by_license_gate_makes_no_call_and_no_write(tmp_path):
    calls: list[str] = []
    result = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW,
        enabled=False,
        config=_config(text=lambda url: calls.append(url) or _monthly_html()),
    )
    assert result["status"] == "DISABLED_BY_CONFIG"
    assert result["reason"] == LICENSE_STATUS
    assert calls == []
    assert not (tmp_path / KR_MACRO_CALENDAR_FILENAME).exists()


def test_refresh_writes_cache_and_is_same_day_call_free(tmp_path):
    calls: list[str] = []

    def text(url: str) -> str:
        calls.append(url)
        return _monthly_html()

    def raw(url: str) -> bytes:
        calls.append(url)
        return _annual_bytes()

    first = refresh_kr_macro_calendar(
        tmp_path, now=_NOW, enabled=True, config=_config(text=text, raw=raw)
    )
    assert first["status"] == "OK"
    assert first["row_count"] == 36
    assert first["ledger"] == "SKIPPED_NO_STORE"
    assert calls == [MONTHLY_PLAN_URL, ANNUAL_PLAN_URL_TEMPLATE.format(year=2026)]

    payload = json.loads((tmp_path / KR_MACRO_CALENDAR_FILENAME).read_text(encoding="utf-8"))
    assert payload["kst_date"] == "2026-09-05"
    assert payload["attribution"] == SOURCE_ATTRIBUTION
    assert payload["license"]["status"] == LICENSE_STATUS
    assert payload["health"]["status"] == "OK"
    assert payload["annual"]["year"] == 2026 and payload["annual"]["fetched_kst"] == "2026-09-05"
    assert all(row["source_status"] == "LIVE_OK" for row in payload["rows"])

    calls.clear()
    again = refresh_kr_macro_calendar(
        tmp_path, now=_NOW + timedelta(hours=3), enabled=True, config=_config(text=text, raw=raw)
    )
    assert again["cached"] is True and calls == []


def test_refresh_reuses_cached_annual_until_weekly_cadence(tmp_path):
    refresh_kr_macro_calendar(tmp_path, now=_NOW, enabled=True, config=_config())
    calls: list[str] = []

    def text(url: str) -> str:
        calls.append(url)
        return _monthly_html()

    def raw(url: str) -> bytes:
        calls.append(url)
        return _annual_bytes()

    next_day = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW + timedelta(days=1),
        enabled=True,
        config=_config(text=text, raw=raw),
    )
    assert calls == [MONTHLY_PLAN_URL]  # 연간 파일은 주 1회
    assert next_day["row_count"] == 36  # 연 지평은 캐시 승계로 유지

    calls.clear()
    weekly = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW + timedelta(days=7),
        enabled=True,
        config=_config(text=text, raw=raw),
    )
    assert calls == [MONTHLY_PLAN_URL, ANNUAL_PLAN_URL_TEMPLATE.format(year=2026)]
    assert weekly["row_count"] == 36


def test_refresh_keeps_previous_cache_when_all_sources_fail(tmp_path):
    refresh_kr_macro_calendar(tmp_path, now=_NOW, enabled=True, config=_config())
    path = tmp_path / KR_MACRO_CALENDAR_FILENAME
    before = path.read_bytes()

    def boom(url: str) -> str:
        raise RuntimeError("network down")

    result = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW + timedelta(days=1),
        enabled=True,
        config=_config(text=boom, raw=lambda url: (_ for _ in ()).throw(RuntimeError("down"))),
    )
    assert result["status"] == "PARTIAL"
    assert result["kept_cache"] is True
    assert MONTHLY_SOURCE in result["source_errors"]
    assert path.read_bytes() == before  # 실패가 좋은 캐시를 비우지 않는다


def test_refresh_publishes_annual_only_calendar_when_monthly_is_empty_on_first_run(tmp_path):
    """캐시가 없는 첫 회차에는 연간 벌크만으로도 캘린더를 낸다 — 단 health 는 PARTIAL."""
    result = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW,
        enabled=True,
        config=_config(text=lambda url: _page("2026년 09월 보도계획", "")),
    )
    assert result["status"] == "PARTIAL"
    assert result["row_count"] == 36
    assert result["empty_sources"] == [MONTHLY_SOURCE]
    payload = json.loads((tmp_path / KR_MACRO_CALENDAR_FILENAME).read_text(encoding="utf-8"))
    assert payload["health"]["sources"][MONTHLY_SOURCE] == "PARSED_NONE"


def test_refresh_reports_unavailable_when_no_source_has_rows(tmp_path):
    result = refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW,
        enabled=True,
        config=KrMacroCalendarConfig(
            fetch_text=lambda url: _page("2026년 09월 보도계획", ""),
            fetch_bytes=lambda url: _mini_xlsx(
                time_cell="<v>0.5</v>", time_style="1", styles=_TEXT_STYLES
            ),
        ),
    )
    assert result["status"] == "UNAVAILABLE_NO_PLAN_ROWS"
    assert result["row_count"] == 0
    assert "NO_TRACKED_RELEASE_IN_PLAN" in result["blank_reason"]
    assert not (tmp_path / KR_MACRO_CALENDAR_FILENAME).exists()


def test_refresh_never_raises_on_broken_state_dir(tmp_path):
    blocked = tmp_path / "file.txt"
    blocked.write_text("not a directory", encoding="utf-8")
    result = refresh_kr_macro_calendar(blocked, now=_NOW, enabled=True, config=_config())
    assert result["status"] in {"ERROR", "UNAVAILABLE_NO_PLAN_ROWS"}
    assert result["row_count"] == 0


# ── PIT 원장 적재 계약 ────────────────────────────────────────────────────────────


def test_refresh_captures_pit_rows_into_macro_release_store(tmp_path):
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    result = refresh_kr_macro_calendar(
        tmp_path, now=_NOW, enabled=True, store=store, config=_config()
    )
    assert result["ledger"] == "CAPTURED"

    events = store.latest("2026-09-01T00:00:00Z", "2026-10-01T00:00:00Z")
    by_id = {row["event_id"]: row for row in events}
    cpi = by_id["KR:MODS:CPI:2026-09-02"]
    assert cpi["country"] == "KR"
    assert cpi["scheduled_at_utc"] == "2026-09-01T23:00:00Z"
    assert cpi["schedule_source"] == MONTHLY_SOURCE
    assert "actual" not in cpi  # 일정 소스는 값 소스가 아니다
    assert cpi["first_captured_at_utc"] == "2026-09-05T02:00:00Z"
    assert all(str(row["event_id"]).startswith("KR:MODS:") for row in events)


def test_repeated_capture_of_same_snapshot_is_idempotent(tmp_path):
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    refresh_kr_macro_calendar(tmp_path, now=_NOW, enabled=True, store=store, config=_config())
    # 같은 순간의 재수집(force)은 동일 payload 라 충돌 없이 흡수돼야 한다.
    refresh_kr_macro_calendar(
        tmp_path, now=_NOW, enabled=True, store=store, config=_config(), force=True
    )
    assert len(store.latest(None, None)) == 36


# ── 3상 판독기(임박 게이트) ──────────────────────────────────────────────────────


def _seed(tmp_path, now=_NOW):
    refresh_kr_macro_calendar(tmp_path, now=now, enabled=True, config=_config())


def test_event_soon_true_inside_window_and_false_after_release(tmp_path):
    _seed(tmp_path)
    # 2026-09-02 08:00 KST 발표 = 09-01 23:00Z. 그 24시간 전은 임박.
    assert read_kr_macro_event_soon(tmp_path, now=datetime(2026, 9, 1, 6, tzinfo=UTC)) is True
    # 발표 직후는 불확실성 해소 — 임박 아님(다음 발표는 9/9 라 창 밖).
    assert read_kr_macro_event_soon(tmp_path, now=datetime(2026, 9, 2, 0, tzinfo=UTC)) is False


def test_event_soon_window_boundaries_are_inclusive(tmp_path):
    _seed(tmp_path)
    release = datetime(2026, 9, 1, 23, tzinfo=UTC)
    assert read_kr_macro_event_soon(tmp_path, now=release - timedelta(hours=24)) is True
    assert (
        read_kr_macro_event_soon(tmp_path, now=release - timedelta(hours=24, seconds=1)) is False
    )
    assert read_kr_macro_event_soon(tmp_path, now=release) is True


def test_event_soon_missing_cache_is_inert_false(tmp_path):
    assert read_kr_macro_event_soon(tmp_path / "none", now=_NOW) is False
    assert load_kr_macro_event_soon(tmp_path / "none", now=_NOW) is False


def test_event_soon_corrupt_cache_is_unknown_none_and_folds_conservative(tmp_path):
    (tmp_path / KR_MACRO_CALENDAR_FILENAME).write_text("{not json", encoding="utf-8")
    assert read_kr_macro_event_soon(tmp_path, now=_NOW) is None
    assert load_kr_macro_event_soon(tmp_path, now=_NOW) is True


def test_event_soon_schema_gap_is_unknown_none(tmp_path):
    (tmp_path / KR_MACRO_CALENDAR_FILENAME).write_text(
        json.dumps({"kst_date": "2026-09-05"}), encoding="utf-8"
    )
    assert read_kr_macro_event_soon(tmp_path, now=_NOW) is None


def test_event_soon_exhausted_calendar_is_unknown_not_false(tmp_path):
    """생산자가 멎어 모든 일정이 과거면 '발표 없음'이라 말할 수 없다."""
    _seed(tmp_path)
    assert read_kr_macro_event_soon(tmp_path, now=datetime(2027, 6, 1, tzinfo=UTC)) is None
    assert load_kr_macro_event_soon(tmp_path, now=datetime(2027, 6, 1, tzinfo=UTC)) is True


def test_event_soon_ignores_superseded_rows(tmp_path):
    """폐기된 옛 일정으로 게이트가 발화하면 안 된다."""
    moved = _page(
        "2026년 09월 보도계획", _row("09.03.(목)", "08:00", "2026년 8월 소비자물가동향")
    )
    refresh_kr_macro_calendar(
        tmp_path,
        now=_NOW,
        enabled=True,
        config=KrMacroCalendarConfig(
            fetch_text=lambda url: moved, fetch_bytes=lambda url: _annual_bytes()
        ),
    )
    payload = json.loads((tmp_path / KR_MACRO_CALENDAR_FILENAME).read_text(encoding="utf-8"))
    assert [row["event_id"] for row in payload["superseded"]] == ["KR:MODS:CPI:2026-09-02"]
    # 09-01 23:00Z(옛 일정)만 창에 드는 시각 → 폐기 행은 rows 에 없으므로 발화 0.
    assert read_kr_macro_event_soon(
        tmp_path, now=datetime(2026, 9, 1, 12, tzinfo=UTC), hours=12
    ) is False


def test_default_size_dial_is_off_until_measured():
    """UNMEASURED_PRIOR — KR 임박 축소 배수의 기본값은 1.0(축소 없음)이다."""
    assert KR_MACRO_EVENT_SOON_SIZE_MULT_DEFAULT == 1.0


# ── 사실시트 소축 투영 ───────────────────────────────────────────────────────────


def test_load_upcoming_projects_labelled_rows_with_attribution(tmp_path):
    _seed(tmp_path)
    view = load_kr_macro_upcoming(tmp_path, now=_NOW, days=30, limit=3)
    assert view["status"] == "OK"
    assert view["attribution"] == SOURCE_ATTRIBUTION
    assert [row["event_id"] for row in view["rows"]] == [
        "KR:MODS:EMPLOYMENT:2026-09-09",
        "KR:MODS:INDUSTRIAL_ACTIVITY:2026-09-30",
        "KR:MODS:CPI:2026-10-02",
    ]
    assert view["rows"][0]["label"] == "고용동향"
    assert view["rows"][0]["scheduled_at_kst"] == "2026-09-09T08:00:00+09:00"


def test_load_upcoming_reports_empty_and_broken_reasons(tmp_path):
    _seed(tmp_path)
    empty = load_kr_macro_upcoming(tmp_path, now=datetime(2027, 1, 1, tzinfo=UTC), days=5)
    assert empty["status"] == "EMPTY" and empty["rows"] == []
    assert "없음" in empty["blank_reason"]

    (tmp_path / KR_MACRO_CALENDAR_FILENAME).write_text("{broken", encoding="utf-8")
    broken = load_kr_macro_upcoming(tmp_path, now=_NOW)
    assert broken["status"] == "BROKEN" and broken["blank_reason"]


def test_failed_annual_fetch_retries_next_day_instead_of_waiting_a_week(tmp_path):
    """실패를 '오늘 받았다'로 적으면 주 1회 cadence 가 재시도를 일주일 미룬다."""
    def broken_raw(url: str) -> bytes:
        raise RuntimeError("annual file 503")

    first = refresh_kr_macro_calendar(
        tmp_path, now=_NOW, enabled=True, config=_config(raw=broken_raw)
    )
    assert first["status"] == "PARTIAL" and first["row_count"] == 3  # 월간 정본만
    payload = json.loads((tmp_path / KR_MACRO_CALENDAR_FILENAME).read_text(encoding="utf-8"))
    assert payload["annual"]["fetched_kst"] == ""

    calls: list[str] = []

    def raw(url: str) -> bytes:
        calls.append(url)
        return _annual_bytes()

    second = refresh_kr_macro_calendar(
        tmp_path, now=_NOW + timedelta(days=1), enabled=True, config=_config(raw=raw)
    )
    assert calls == [ANNUAL_PLAN_URL_TEMPLATE.format(year=2026)]
    assert second["row_count"] == 36


def test_upcoming_projection_names_the_off_state_when_no_cache_exists(tmp_path):
    """캐시 부재(기본 OFF·첫 배치 전)를 "예정 발표 없음"으로 위장하지 않는다."""
    from stockbot.markets.kr.sources.kr_macro_calendar import load_kr_macro_upcoming

    out = load_kr_macro_upcoming(tmp_path, now=_NOW)
    assert out["status"] == "EMPTY" and out["rows"] == []
    assert "KOGL_TYPE_UNCONFIRMED" in out["blank_reason"]
    assert "KR_MACRO_CALENDAR_ENABLED" in out["blank_reason"]
