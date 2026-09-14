"""W4-P1-1 — EDGAR 전문검색 8-K 사건유형 provider.

fixture 는 2026-09-05 실호출 원문 그대로다(수정 0):
  * ``efts_8k_index_2026_09_03.json`` — ``GET https://efts.sec.gov/LATEST/search-index?forms=8-K
    &dateRange=custom&startdt=2026-09-03&enddt=2026-09-03&from=0`` 200 · 65,955 B ·
    sha256 ca83ebe70088637a9824add0b5847728c5b07992d02c03903033505f865118f6

분기 테이블(원칙 H): 파서(실 fixture·합성 결손) × accession 접기 × 심볼 조인 3경로 ×
PIT 두 basis(정본/보수 상한) × look-ahead 락 × 캐시 cadence·실패 격리·보존 × 전송 SSOT 락.
"""
from __future__ import annotations

import hashlib
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import us_edgar_fts as fts
from stockbot.shared.paths import us_8k_event_index_path

_FIX = Path(__file__).resolve().parents[1] / "fixtures"
_INDEX_FIXTURE = _FIX / "efts_8k_index_2026_09_03.json"
_INDEX_SHA256 = "ca83ebe70088637a9824add0b5847728c5b07992d02c03903033505f865118f6"
_NOW = datetime(2026, 9, 5, 12, 0, tzinfo=UTC)


def _payload() -> dict:
    return json.loads(_INDEX_FIXTURE.read_text(encoding="utf-8"))


def _hit(**source) -> dict:
    body = {
        "adsh": "0000000000-26-000001",
        "cik": None,
        "ciks": ["0000320193"],
        "file_date": "2026-09-03",
        "form": "8-K",
        "root_forms": ["8-K"],
        "display_names": ["Apple Inc.  (AAPL)  (CIK 0000320193)"],
        "items": ["2.02"],
    }
    body.update(source)
    return {"_source": body}


def _page(hits: list[dict], *, total: int | None = None) -> dict:
    return {
        "hits": {
            "total": {"value": total if total is not None else len(hits), "relation": "eq"},
            "hits": hits,
        }
    }


class TestFixtureIdentity:
    def test_fixture_bytes_are_the_probed_response(self) -> None:
        digest = hashlib.sha256(_INDEX_FIXTURE.read_bytes()).hexdigest()
        assert digest == _INDEX_SHA256


class TestParseRealFixture:
    def test_page_parses_every_hit_without_drops(self) -> None:
        rows, stats = fts.parse_fts_page(_payload())
        assert len(rows) == 100
        assert stats["hit_count"] == 100
        assert stats["total"] == 165
        assert stats["total_relation"] == "eq"
        assert stats["dropped_counts"] == {}

    def test_rows_carry_item_codes_cik_and_date(self) -> None:
        rows, _ = fts.parse_fts_page(_payload())
        by_accession = {row["accession"]: row for row in rows}
        tmus = by_accession["0001193125-26-381901"]
        assert tmus["cik"] == 1283699
        assert tmus["filed_date"] == "2026-09-03"
        assert tmus["form"] == "8-K"
        assert tmus["event_types"] == ["5.02", "7.01", "9.01"]
        assert "TMUS" in tmus["tickers"]

    def test_symbol_join_prefers_cik_map_and_records_the_source(self) -> None:
        rows, _ = fts.parse_fts_page(_payload())
        folded = fts.fold_8k_filings(rows)
        joined = fts.attach_symbols(folded, fts.invert_cik_map({"TMUS": 1283699}))
        sources = {row["symbol_source"] for row in joined}
        assert sources == {"CIK_MAP", "EFTS_DISPLAY_NAME", "UNLISTED_OR_UNMAPPED"}
        mapped = next(r for r in joined if r["accession"] == "0001193125-26-381901")
        assert mapped["symbols"] == ["TMUS"]


class TestTickerTokens:
    @pytest.mark.parametrize(
        ("display", "expected"),
        [
            ("Hewlett Packard Enterprise Co  (HPE, HPE-PC)  (CIK 0001645590)",
             ("HPE", "HPE-PC")),
            ("Blue Owl Real Estate Net Lease Trust  (CIK 0001944366)", ()),
            ("Some Co (CIK 0000000001)", ()),
            ("", ()),
            (None, ()),
        ],
    )
    def test_only_real_ticker_groups_are_taken(self, display, expected) -> None:
        assert fts.parse_ticker_tokens(display) == expected

    def test_lowercase_prose_in_parentheses_is_not_a_ticker(self) -> None:
        assert fts.parse_ticker_tokens("Acme Corp (formerly Beta) (CIK 1)") == ()


class TestParseDefects:
    @pytest.mark.parametrize(
        ("payload", "reason"),
        [
            ("not-an-object", "PAYLOAD_NOT_OBJECT"),
            ({"hits": []}, "NO_HITS_NODE"),
        ],
    )
    def test_shape_drift_is_counted_not_swallowed(self, payload, reason) -> None:
        rows, stats = fts.parse_fts_page(payload)
        assert rows == []
        assert stats["dropped_counts"][reason] == 1

    @pytest.mark.parametrize(
        ("override", "reason"),
        [
            ({"adsh": ""}, "NO_ACCESSION"),
            ({"file_date": "not-a-date"}, "NO_FILE_DATE"),
            ({"ciks": []}, "NO_CIK"),
        ],
    )
    def test_rows_missing_identity_are_dropped_with_a_reason(self, override, reason) -> None:
        rows, stats = fts.parse_fts_page(_page([_hit(**override)]))
        assert rows == []
        assert stats["dropped_counts"][reason] == 1

    def test_hit_without_source_is_dropped(self) -> None:
        rows, stats = fts.parse_fts_page(_page([{"_id": "x"}]))
        assert rows == []
        assert stats["dropped_counts"]["NO_SOURCE"] == 1

    def test_unknown_item_code_is_preserved_not_discarded(self) -> None:
        rows, _ = fts.parse_fts_page(_page([_hit(items=["2.02", "99.99", "gibberish"])]))
        assert rows[0]["event_types"] == ["2.02", "99.99"]
        assert rows[0]["unknown_event_types"] == ["gibberish"]

    def test_filing_with_no_items_is_counted_but_kept(self) -> None:
        rows, stats = fts.parse_fts_page(_page([_hit(items=[])]))
        assert len(rows) == 1
        assert rows[0]["event_types"] == []
        assert stats["dropped_counts"]["NO_ITEMS"] == 1


class TestFolding:
    def test_documents_of_one_filing_collapse_to_one_row(self) -> None:
        rows, _ = fts.parse_fts_page(_page([
            _hit(items=["2.02"]),
            _hit(items=["7.01"], display_names=["Apple Inc.  (AAPL, AAPL-X)  (CIK 0000320193)"]),
        ]))
        folded = fts.fold_8k_filings(rows)
        assert len(folded) == 1
        assert folded[0]["event_types"] == ["2.02", "7.01"]
        assert folded[0]["tickers"] == ["AAPL", "AAPL-X"]
        assert folded[0]["document_count"] == 2

    def test_rows_without_accession_are_ignored(self) -> None:
        assert fts.fold_8k_filings([{"cik": 1, "filed_date": "2026-09-03"}]) == []


class TestPitStamping:
    @pytest.mark.parametrize(
        ("filed_date", "expected"),
        [
            ("2026-09-03", "2026-09-04T02:00:00Z"),   # EDT (UTC-4)
            ("2026-01-15", "2026-01-16T03:00:00Z"),   # EST (UTC-5)
        ],
    )
    def test_conservative_bound_is_the_publisher_close_time(self, filed_date, expected) -> None:
        assert fts.dissemination_bound_utc(filed_date) == expected

    def test_bound_basis_is_used_when_no_acceptance_time_is_known(self) -> None:
        stamped = fts.stamp_pit([{"accession": "A", "filed_date": "2026-09-03"}])
        assert stamped[0]["filed_at_basis"] == fts.FILED_AT_BASIS_BOUND
        assert stamped[0]["pit_observable_at_utc"] == "2026-09-04T02:00:00Z"

    def test_exact_acceptance_replaces_the_bound(self) -> None:
        stamped = fts.stamp_pit(
            [{"accession": "A", "filed_date": "2026-09-03"}],
            {"A": "2026-09-03T12:31:07+00:00"},
        )
        assert stamped[0]["filed_at_basis"] == fts.FILED_AT_BASIS_EXACT
        assert stamped[0]["filed_at_utc"] == "2026-09-03T12:31:07Z"

    def test_restamping_never_downgrades_an_exact_row(self) -> None:
        once = fts.stamp_pit(
            [{"accession": "A", "filed_date": "2026-09-03"}],
            {"A": "2026-09-03T12:31:07+00:00"},
        )
        twice = fts.stamp_pit(once)
        assert twice[0]["filed_at_basis"] == fts.FILED_AT_BASIS_EXACT
        assert twice[0]["filed_at_utc"] == "2026-09-03T12:31:07Z"


class TestSearchUrl:
    def test_url_carries_form_and_single_date_window(self) -> None:
        url = fts.build_search_url("2026-09-03", start=100)
        assert url.startswith(fts.EDGAR_FTS_SEARCH_URL + "?")
        assert "forms=8-K" in url
        assert "startdt=2026-09-03" in url and "enddt=2026-09-03" in url
        assert "from=100" in url

    @pytest.mark.parametrize("kwargs", [{"start": -1}, {"forms": ()}])
    def test_invalid_query_is_rejected(self, kwargs) -> None:
        with pytest.raises(ValueError):
            fts.build_search_url("2026-09-03", **kwargs)

    @pytest.mark.parametrize(
        "url",
        [
            "http://efts.sec.gov/LATEST/search-index",
            "https://evil.example.com/LATEST/search-index",
            "https://efts.sec.gov.evil.com/LATEST/search-index",
        ],
    )
    def test_host_allowlist_blocks_other_endpoints(self, url) -> None:
        with pytest.raises(ValueError):
            fts._check_url(url)


class TestTransportSsot:
    """U7-n: SEC 합산 10 req/s 파일락을 우회하는 별도 전송기를 만들지 않는다."""

    def test_module_has_no_private_http_client(self) -> None:
        source = Path(fts.__file__).read_text(encoding="utf-8")
        code = "\n".join(
            line for line in source.splitlines() if not line.lstrip().startswith("#")
        )
        body = code.split('"""', 2)[-1]
        assert "httpx" not in body
        assert "urllib.request" not in body
        assert "fetch_sec_document" in body


class TestCollectPaging:
    def test_paging_stops_on_a_short_page_and_folds_the_result(self) -> None:
        calls: list[str] = []

        def fetch(url: str) -> dict:
            calls.append(url)
            if "from=0" in url:
                return _page([_hit(adsh=f"A{i}") for i in range(100)], total=101)
            return _page([_hit(adsh="A100")], total=101)

        filings, receipt = fts.collect_8k_index_for_date(
            "2026-09-03", fts.EdgarFtsConfig(fetch_json=fetch)
        )
        assert len(calls) == 2
        assert receipt["status"] == "OK"
        assert receipt["document_count"] == 101
        assert len(filings) == 101

    def test_page_cap_marks_the_date_truncated_instead_of_silently_cutting(self) -> None:
        def fetch(url: str) -> dict:
            return _page([_hit(adsh=f"A{url[-6:]}{i}") for i in range(100)], total=10_000)

        _, receipt = fts.collect_8k_index_for_date(
            "2026-09-03", fts.EdgarFtsConfig(fetch_json=fetch, max_pages_per_date=2)
        )
        assert receipt["status"] == "TRUNCATED"
        assert "부분" in receipt["reason"]

    def test_empty_day_is_parsed_none_not_error(self) -> None:
        filings, receipt = fts.collect_8k_index_for_date(
            "2026-09-05", fts.EdgarFtsConfig(fetch_json=lambda url: _page([]))
        )
        assert filings == []
        assert receipt["status"] == "PARSED_NONE"
        assert receipt["reason"] == "NO_8K_FILED_ON_DATE"

    def test_fetch_failure_becomes_a_receipt_not_an_exception(self) -> None:
        def boom(url: str) -> dict:
            raise TimeoutError("network down")

        filings, receipt = fts.collect_8k_index_for_date(
            "2026-09-03", fts.EdgarFtsConfig(fetch_json=boom)
        )
        assert filings == []
        assert receipt["status"] == "ERROR"
        assert receipt["error_type"] == "TimeoutError"


class _FakeFilings:
    def __init__(self, rows: dict[int, list[tuple[str, str]]]) -> None:
        self.rows = rows
        self.calls: list[int] = []

    def fetch_filings(self, cik, *, pit_cutoff, forms, limit):
        self.calls.append(int(cik))
        return [
            type("F", (), {"accession_number": accession, "accepted_at": accepted})()
            for accession, accepted in self.rows.get(int(cik), [])
        ]


class TestRefreshCycle:
    def _fetch(self, per_date: dict[str, list[dict]]):
        seen: list[str] = []

        def fetch(url: str) -> dict:
            day = url.split("startdt=")[1].split("&")[0]
            seen.append(day)
            return _page(per_date.get(day, []))

        return fetch, seen

    def test_disabled_caller_writes_nothing_and_makes_no_call(self, tmp_path: Path) -> None:
        result = fts.refresh_us_8k_event_index(tmp_path, now=_NOW, enabled=False)
        assert result["status"] == "DISABLED_BY_CONFIG"
        assert not us_8k_event_index_path(tmp_path).exists()

    def test_first_run_writes_days_and_second_run_refetches_nothing(
        self, tmp_path: Path
    ) -> None:
        fetch, seen = self._fetch({"2026-09-03": [_hit()]})
        config = fts.EdgarFtsConfig(fetch_json=fetch)
        first = fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=3, config=config,
            cik_map={"map": {"AAPL": 320193}},
        )
        assert first["status"] == "OK"
        assert first["fetched_dates"] == ["2026-09-05", "2026-09-04", "2026-09-03"]
        assert first["filing_count"] == 1
        assert sorted(set(seen)) == ["2026-09-03", "2026-09-04", "2026-09-05"]

        seen.clear()
        second = fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=3, config=config
        )
        assert seen == []
        assert second["fetched_dates"] == []
        assert second["filing_count"] == 1

    def test_payload_declares_zero_decision_weight(self, tmp_path: Path) -> None:
        fetch, _ = self._fetch({"2026-09-03": [_hit()]})
        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1, config=fts.EdgarFtsConfig(fetch_json=fetch)
        )
        payload = fts.load_us_8k_event_index(tmp_path)
        assert payload["decision_weight"] == 0.0
        assert payload["schema"] == fts.US_8K_EVENT_INDEX_SCHEMA
        assert payload["attribution"] == fts.SOURCE_ATTRIBUTION

    def test_failed_date_is_not_cached_so_the_failure_cannot_freeze(
        self, tmp_path: Path
    ) -> None:
        state = {"fail": True}

        def fetch(url: str) -> dict:
            if state["fail"]:
                raise OSError("efts down")
            return _page([_hit()])

        config = fts.EdgarFtsConfig(fetch_json=fetch)
        first = fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1, config=config
        )
        assert first["status"] == "PARTIAL"
        assert first["error_dates"] == ["2026-09-05"]
        assert fts.load_us_8k_event_index(tmp_path)["days"] == {}

        state["fail"] = False
        second = fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1, config=config
        )
        assert second["status"] == "OK"
        assert second["fetched_dates"] == ["2026-09-05"]

    def test_dates_beyond_retention_are_pruned(self, tmp_path: Path) -> None:
        fetch, _ = self._fetch({"2026-09-03": [_hit()]})
        config = fts.EdgarFtsConfig(fetch_json=fetch)
        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1, config=config
        )
        later = _NOW.replace(day=5, month=10)
        fts.refresh_us_8k_event_index(
            tmp_path, now=later, lookback_days=1, config=config
        )
        assert list(fts.load_us_8k_event_index(tmp_path)["days"]) == ["2026-10-05"]

    def test_new_dates_per_run_are_capped(self, tmp_path: Path) -> None:
        fetch, seen = self._fetch({})
        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=10,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
        )
        assert len(set(seen)) == fts.MAX_DATES_PER_REFRESH

    def test_acceptance_is_resolved_only_for_requested_symbols(self, tmp_path: Path) -> None:
        fetch, _ = self._fetch({
            "2026-09-05": [
                _hit(adsh="A-AAPL"),
                _hit(
                    adsh="A-MSFT", ciks=["0000789019"],
                    display_names=["Microsoft Corp  (MSFT)  (CIK 0000789019)"],
                ),
            ]
        })
        client = _FakeFilings({320193: [("A-AAPL", "2026-09-05T10:15:00+00:00")]})
        result = fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
            cik_map={"map": {"AAPL": 320193, "MSFT": 789019}},
            resolve_symbols=["AAPL"],
            acceptance_resolver=fts.AcceptanceResolver(submissions_client=client),
        )
        assert client.calls == [320193]
        assert result["acceptance_resolved"] == 1
        rows = {
            row["accession"]: row
            for row in fts.load_us_8k_event_index(tmp_path)["days"]["2026-09-05"]["rows"]
        }
        assert rows["A-AAPL"]["filed_at_basis"] == fts.FILED_AT_BASIS_EXACT
        assert rows["A-MSFT"]["filed_at_basis"] == fts.FILED_AT_BASIS_BOUND

    def test_resolver_failure_leaves_the_conservative_bound(self, tmp_path: Path) -> None:
        fetch, _ = self._fetch({"2026-09-05": [_hit(adsh="A-AAPL")]})

        class Broken:
            def fetch_filings(self, cik, **kwargs):
                raise OSError("submissions down")

        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
            cik_map={"map": {"AAPL": 320193}},
            resolve_symbols=["AAPL"],
            acceptance_resolver=fts.AcceptanceResolver(submissions_client=Broken()),
        )
        row = fts.load_us_8k_event_index(tmp_path)["days"]["2026-09-05"]["rows"][0]
        assert row["filed_at_basis"] == fts.FILED_AT_BASIS_BOUND

    def test_unexpected_internal_error_is_fail_soft(self, tmp_path: Path) -> None:
        result = fts.refresh_us_8k_event_index(tmp_path, now=_NOW, lookback_days=0)
        assert result["status"] == "ERROR"
        assert result["error_type"] == "ValueError"


class TestReadEvents:
    def _seed(self, tmp_path: Path, *, now: datetime = _NOW) -> None:
        def fetch(url: str) -> dict:
            day = url.split("startdt=")[1].split("&")[0]
            if day != "2026-09-03":
                return _page([])
            return _page([_hit(items=["2.02", "5.02"])])

        fts.refresh_us_8k_event_index(
            tmp_path, now=now, lookback_days=3,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
            cik_map={"map": {"AAPL": 320193}},
        )

    def test_symbol_events_carry_registry_labels_and_age(self, tmp_path: Path) -> None:
        self._seed(tmp_path)
        events = fts.read_8k_events(tmp_path, "AAPL", now=_NOW)
        assert len(events) == 1
        event = events[0]
        assert event.event_types == ("2.02", "5.02")
        assert event.event_labels == ("영업실적 및 재무상태", "이사·임원 퇴임/선임·보상")
        assert event.risk_levels == ("INFO", "CAUTION")
        assert event.filed_at_basis == fts.FILED_AT_BASIS_BOUND
        assert event.age_hours == pytest.approx(34.0, abs=0.01)

    def test_dot_form_symbols_join_the_sec_dash_form(self, tmp_path: Path) -> None:
        def fetch(url: str) -> dict:
            return _page([_hit(
                ciks=["0001067983"],
                display_names=["Berkshire Hathaway Inc  (BRK-B)  (CIK 0001067983)"],
            )])

        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=1,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
        )
        assert fts.read_8k_events(tmp_path, "BRK.B", now=_NOW)

    def test_look_ahead_lock_hides_rows_before_they_could_be_public(
        self, tmp_path: Path
    ) -> None:
        self._seed(tmp_path)
        early = datetime(2026, 9, 4, 1, 59, tzinfo=UTC)   # bound = 02:00Z
        assert fts.read_8k_events(tmp_path, "AAPL", now=early) == ()
        late = datetime(2026, 9, 4, 2, 0, tzinfo=UTC)
        assert len(fts.read_8k_events(tmp_path, "AAPL", now=late)) == 1

    def test_max_age_filters_old_events(self, tmp_path: Path) -> None:
        self._seed(tmp_path)
        assert fts.read_8k_events(tmp_path, "AAPL", now=_NOW, max_age_hours=24.0) == ()
        assert fts.read_8k_events(tmp_path, "AAPL", now=_NOW, max_age_hours=48.0)

    @pytest.mark.parametrize("symbol", ["", "  ", "ZZZZ"])
    def test_unknown_or_blank_symbol_yields_no_events(
        self, tmp_path: Path, symbol: str
    ) -> None:
        self._seed(tmp_path)
        assert fts.read_8k_events(tmp_path, symbol, now=_NOW) == ()

    def test_missing_or_broken_cache_yields_no_events(self, tmp_path: Path) -> None:
        assert fts.read_8k_events(tmp_path, "AAPL", now=_NOW) == ()
        us_8k_event_index_path(tmp_path).write_text("{oops", encoding="utf-8")
        assert fts.read_8k_events(tmp_path, "AAPL", now=_NOW) == ()

    def test_events_are_newest_first(self, tmp_path: Path) -> None:
        def fetch(url: str) -> dict:
            day = url.split("startdt=")[1].split("&")[0]
            if day in ("2026-09-03", "2026-09-02"):
                return _page([_hit(adsh=f"A-{day}", file_date=day)])
            return _page([])

        fts.refresh_us_8k_event_index(
            tmp_path, now=_NOW, lookback_days=4,
            config=fts.EdgarFtsConfig(fetch_json=fetch),
            cik_map={"map": {"AAPL": 320193}},
        )
        events = fts.read_8k_events(tmp_path, "AAPL", now=_NOW)
        assert [e.filed_date for e in events] == ["2026-09-03", "2026-09-02"]


class TestFactsProjection:
    def test_absent_events_state_the_reason(self) -> None:
        projection = fts.project_events_for_facts(())
        assert projection["status"] == "NO_EVENT"
        assert projection["blank_reason"]
        assert projection["decision_weight"] == 0.0

    def test_projection_declares_no_direction_and_zero_weight(self) -> None:
        event = fts.Us8kEvent(
            symbol="AAPL", cik=320193, accession="A", form="8-K",
            filed_date="2026-09-03", event_types=("2.02",),
            event_labels=("영업실적 및 재무상태",), risk_levels=("INFO",),
            filed_at_utc="2026-09-04T02:00:00Z",
            filed_at_basis=fts.FILED_AT_BASIS_BOUND, age_hours=34.0,
        )
        projection = fts.project_events_for_facts([event])
        assert projection["status"] == "OK"
        assert projection["event_types"] == ["2.02"]
        assert projection["filed_at_basis"] == fts.FILED_AT_BASIS_BOUND
        assert projection["decision_weight"] == 0.0
        assert "방향 정보가 없다" in projection["note"]


class TestConsumerWiringBoundary:
    """W11-A 로 소비자가 배선됐다(스캔 seam + 워커 슬롯). 남는 경계는 **누가 이 축을 만지느냐**다.

    후보 writer 는 provider 를 몰라야 한다 — 값을 계약 dict 로 받아 그대로 스탬프할 뿐이고,
    사건유형 어휘·PIT 판정은 provider 가 단독 소유한다(계산 이원화 0).
    랭킹 무접촉(가중 0)의 실증은 ``tests/unit/test_us_scan.py::TestSec8kEventAxis::
    test_candidate_rows_are_byte_identical_with_and_without_the_axis`` 가 잠근다.
    """

    def test_candidate_writer_does_not_import_the_provider(self) -> None:
        source = Path("stockbot/strategies/us_candidate_writer.py").read_text(encoding="utf-8")
        assert "from stockbot.markets.us.sources.us_edgar_fts" not in source
        assert "import us_edgar_fts" not in source

    def test_scan_reads_the_index_as_an_injected_payload_not_a_fetcher(self) -> None:
        """스캔은 색인을 **주입받은 payload** 로만 읽는다 = 스캔 패스의 신규 네트워크 콜 0."""
        source = Path("stockbot/strategies/us_scan.py").read_text(encoding="utf-8")
        assert "event_index: Mapping[str, Any] | None = None" in source
        assert "refresh_us_8k_event_index(" not in source   # 수집 호출은 워커 슬롯 소관

    def test_scan_runner_injects_the_durable_index_without_collecting(self) -> None:
        """러너는 색인을 **디스크에서 읽어 주입만** 한다(스캔 패스의 신규 8-K 콜 0).

        구성 확인은 소스 수준이다 — ``main()`` 은 env·락·유니버스가 필요해 이 단위에서 못 돈다.
        실행 경로의 값 계약은 ``TestSec8kEventAxis``(스캔) + ``test_free_source_worker_slots``
        (수집 슬롯) 가 각각 실 파일로 잠근다.
        """
        source = Path("stockbot/app/us_scan_runner.py").read_text(encoding="utf-8")
        assert "event_index=load_us_8k_event_index(state_root)" in source
        assert "refresh_us_8k_event_index" not in source

    def test_worker_slot_owns_the_collection(self) -> None:
        source = Path("scripts/ops/stock_analysis_worker.py").read_text(encoding="utf-8")
        assert "refresh_us_8k_event_index(" in source
        assert "def _run_us_8k_event_index_once(" in source
