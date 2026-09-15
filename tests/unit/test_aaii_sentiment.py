"""W4-P1-3 — AAII 개인투자자 심리 설문 provider(주간 · DAY_LEVEL · 가중 0 · 기본 OFF).

fixture 는 2026-09-05 실호출 원문 그대로다(수정 0):
  * ``aaii_sentiment_past_results_2026_09_05.html`` — ``GET https://www.aaii.com/
    sentimentsurvey/sent_results`` 46,413 B ·
    sha256 740f0dc27e24880d15ff633f5614a63608b1a89d187662b08a28b656df23d072

분기 테이블(원칙 H): 파서(실 fixture·연도 되감기·연말 경계·합계 오류·비수치) ×
z-score 표본/분산 경계 × 약관 OFF 기본 × 재조회 간격 × 실패 시 관측 보존 × 3상 판독 ×
stale 판정 × robots 차단 파일 미사용 락.
"""
from __future__ import annotations

import hashlib
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.markets.us.sources import aaii_sentiment as aaii
from stockbot.shared.paths import aaii_sentiment_path

_FIX = Path(__file__).resolve().parents[1] / "fixtures"
_PAGE_FIXTURE = _FIX / "aaii_sentiment_past_results_2026_09_05.html"
_PAGE_SHA256 = "740f0dc27e24880d15ff633f5614a63608b1a89d187662b08a28b656df23d072"
_NOW = datetime(2026, 9, 5, 12, 0, tzinfo=UTC)


def _page_html() -> str:
    return _PAGE_FIXTURE.read_text(encoding="utf-8", errors="replace")


def _table(rows: list[tuple[str, str, str, str]]) -> str:
    body = "".join(
        f"<tr><td>{d}</td><td>{b}</td><td>{n}</td><td>{x}</td></tr>" for d, b, n, x in rows
    )
    return (
        "<html><body><table><tr><td>Reported Date</td><td>Bullish</td>"
        f"<td>Neutral</td><td>Bearish</td></tr>{body}</table></body></html>"
    )


def _weeks(count: int, *, spread: float = 0.0) -> list[aaii.AaiiWeek]:
    bull = 50.0 + spread / 2.0
    bear = 50.0 - spread / 2.0
    return [
        aaii.AaiiWeek(
            reported_date=(date(2026, 9, 2) - timedelta(weeks=i)).isoformat(),
            bullish_pct=bull, neutral_pct=0.0, bearish_pct=bear,
        )
        for i in range(count)
    ]


class TestFixtureIdentity:
    def test_fixture_bytes_are_the_probed_response(self) -> None:
        assert hashlib.sha256(_PAGE_FIXTURE.read_bytes()).hexdigest() == _PAGE_SHA256


class TestParseRealFixture:
    def test_page_yields_the_published_window(self) -> None:
        weeks, stats = aaii.parse_aaii_past_results(
            _page_html(), reference_date=date(2026, 9, 5)
        )
        assert len(weeks) == 22
        assert stats["week_count"] == 22
        assert stats["dropped_counts"] == {"NO_DATE": 1, "SHORT_ROW": 1}

    def test_latest_row_matches_the_published_numbers(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _page_html(), reference_date=date(2026, 9, 5)
        )
        latest = weeks[0]
        assert latest.reported_date == "2026-09-02"
        assert latest.bullish_pct == 39.7
        assert latest.neutral_pct == 22.7
        assert latest.bearish_pct == 37.6
        assert latest.bull_bear_spread == pytest.approx(2.1)

    def test_window_reaches_back_without_inventing_a_future_date(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _page_html(), reference_date=date(2026, 9, 5)
        )
        assert weeks[-1].reported_date == "2026-04-08"
        assert all(w.reported_date <= "2026-09-05" for w in weeks)
        assert [w.reported_date for w in weeks] == sorted(
            (w.reported_date for w in weeks), reverse=True
        )


class TestYearInference:
    def test_month_rollback_crosses_the_year_boundary(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _table([("Jan 7", "40.0", "30.0", "30.0"), ("Dec 31", "41.0", "29.0", "30.0")]),
            reference_date=date(2026, 1, 8),
        )
        assert [w.reported_date for w in weeks] == ["2026-01-07", "2025-12-31"]

    def test_latest_row_after_the_reference_date_is_last_year(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _table([("Dec 30", "40.0", "30.0", "30.0")]),
            reference_date=date(2026, 1, 8),
        )
        assert weeks[0].reported_date == "2025-12-30"

    def test_impossible_calendar_day_is_dropped_with_a_reason(self) -> None:
        weeks, stats = aaii.parse_aaii_past_results(
            _table([("Feb 30", "40.0", "30.0", "30.0")]),
            reference_date=date(2026, 3, 5),
        )
        assert weeks == []
        assert stats["dropped_counts"]["INVALID_DATE"] == 1


class TestParseDefects:
    def test_percentages_that_do_not_sum_to_100_are_dropped(self) -> None:
        weeks, stats = aaii.parse_aaii_past_results(
            _table([("Sep 2", "40.0", "30.0", "40.0")]), reference_date=date(2026, 9, 5)
        )
        assert weeks == []
        assert stats["dropped_counts"]["SUM_NOT_100"] == 1

    def test_rounding_slack_is_tolerated(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _table([("Sep 2", "39.7", "22.7", "38.0")]), reference_date=date(2026, 9, 5)
        )
        assert len(weeks) == 1

    def test_non_numeric_cells_are_dropped_with_a_reason(self) -> None:
        weeks, stats = aaii.parse_aaii_past_results(
            _table([("Sep 2", "n/a", "30.0", "30.0")]), reference_date=date(2026, 9, 5)
        )
        assert weeks == []
        assert stats["dropped_counts"]["NON_NUMERIC_PCT"] == 1

    def test_short_row_is_dropped_with_a_reason(self) -> None:
        html = "<html><table><tr><td>Sep 2</td><td>40.0</td></tr></table></html>"
        weeks, stats = aaii.parse_aaii_past_results(html, reference_date=date(2026, 9, 5))
        assert weeks == []
        assert stats["dropped_counts"]["SHORT_ROW"] == 1

    def test_page_without_a_table_yields_nothing(self) -> None:
        weeks, stats = aaii.parse_aaii_past_results(
            "<html><body>blocked</body></html>", reference_date=date(2026, 9, 5)
        )
        assert weeks == []
        assert stats["table_rows"] == 0


class TestDerivation:
    def test_real_window_zscore_uses_only_the_published_weeks(self) -> None:
        weeks, _ = aaii.parse_aaii_past_results(
            _page_html(), reference_date=date(2026, 9, 5)
        )
        payload = aaii.derive_sentiment(weeks, fetched_at_utc="2026-09-05T12:00:00Z")
        assert payload["status"] == "OK"
        assert payload["as_of"] == "2026-09-02"
        assert payload["window_weeks"] == 22
        assert payload["sample_size"] == 22
        assert payload["spread_mean"] == pytest.approx(-3.2818, abs=1e-4)
        assert payload["spread_zscore"] == pytest.approx(0.6761, abs=1e-4)
        assert payload["decision_weight"] == 0.0
        assert "장기 평균" in payload["window_note"]

    def test_shallow_sample_yields_no_zscore_with_a_reason(self) -> None:
        payload = aaii.derive_sentiment(
            _weeks(aaii.MIN_ZSCORE_WEEKS - 1), fetched_at_utc="2026-09-05T12:00:00Z"
        )
        assert payload["spread_zscore"] is None
        assert str(aaii.MIN_ZSCORE_WEEKS) in payload["zscore_blank_reason"]

    def test_zero_variance_yields_no_zscore_with_a_reason(self) -> None:
        payload = aaii.derive_sentiment(
            _weeks(aaii.MIN_ZSCORE_WEEKS), fetched_at_utc="2026-09-05T12:00:00Z"
        )
        assert payload["spread_zscore"] is None
        assert "분산" in payload["zscore_blank_reason"]

    def test_empty_input_is_unavailable_not_a_zero_reading(self) -> None:
        payload = aaii.derive_sentiment([], fetched_at_utc="2026-09-05T12:00:00Z")
        assert payload["status"] == "UNAVAILABLE"
        assert payload["latest"] is None
        assert payload["spread_zscore"] is None
        assert payload["blank_reason"]


class TestRefreshCycle:
    def _config(self, html: str | Exception) -> tuple[aaii.AaiiSentimentConfig, list[str]]:
        seen: list[str] = []

        def fetch(url: str) -> str:
            seen.append(url)
            if isinstance(html, Exception):
                raise html
            return html

        return aaii.AaiiSentimentConfig(fetch_text=fetch), seen

    def test_default_is_off_and_makes_no_call_or_write(self, tmp_path: Path) -> None:
        result = aaii.refresh_aaii_sentiment(tmp_path, now=_NOW)
        assert result["status"] == "DISABLED_BY_LICENSE"
        assert result["reason"] == aaii.LICENSE_STATUS
        assert not aaii_sentiment_path(tmp_path).exists()

    def test_enabled_run_writes_the_observation(self, tmp_path: Path) -> None:
        config, seen = self._config(_page_html())
        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "OK"
        assert result["week_count"] == 22
        assert result["as_of"] == "2026-09-02"
        assert seen == [aaii.PAST_RESULTS_URL]
        payload = aaii.load_aaii_sentiment(tmp_path)
        assert payload["license"]["status"] == aaii.LICENSE_STATUS
        assert payload["decision_weight"] == 0.0
        assert payload["fetched_at_utc"] == "2026-09-05T12:00:00Z"

    def test_refetch_interval_suppresses_the_next_call(self, tmp_path: Path) -> None:
        config, seen = self._config(_page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)
        seen.clear()
        soon = _NOW + timedelta(seconds=aaii.MIN_REFETCH_INTERVAL_SEC - 1)
        result = aaii.refresh_aaii_sentiment(tmp_path, now=soon, enabled=True, config=config)
        assert seen == []
        assert result["cached"] is True

    def test_interval_elapsed_allows_the_next_call(self, tmp_path: Path) -> None:
        config, seen = self._config(_page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)
        seen.clear()
        later = _NOW + timedelta(seconds=aaii.MIN_REFETCH_INTERVAL_SEC + 1)
        aaii.refresh_aaii_sentiment(tmp_path, now=later, enabled=True, config=config)
        assert seen == [aaii.PAST_RESULTS_URL]

    def test_force_ignores_the_interval(self, tmp_path: Path) -> None:
        config, seen = self._config(_page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)
        seen.clear()
        aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True, config=config, force=True
        )
        assert seen == [aaii.PAST_RESULTS_URL]

    def test_bot_wall_failure_keeps_the_last_observation_and_its_as_of(
        self, tmp_path: Path
    ) -> None:
        good, _ = self._config(_page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=good)
        blocked, _ = self._config(PermissionError("HTTP 403 interstitial"))
        later = _NOW + timedelta(days=7)
        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=later, enabled=True, config=blocked
        )
        assert result["status"] == "PARTIAL"
        assert result["kept_cache"] is True
        payload = aaii.load_aaii_sentiment(tmp_path)
        assert payload["as_of"] == "2026-09-02"          # 실패가 as-of 를 전진시키지 않는다
        assert payload["fetched_at_utc"] == "2026-09-05T12:00:00Z"
        assert payload["last_attempt_at_utc"] == "2026-09-12T12:00:00Z"
        assert "PermissionError" in payload["error"]

    def test_first_failure_writes_an_unavailable_observation(self, tmp_path: Path) -> None:
        blocked, _ = self._config(PermissionError("HTTP 403 interstitial"))
        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True, config=blocked
        )
        assert result["status"] == "UNAVAILABLE_NO_SURVEY_ROW"
        payload = aaii.load_aaii_sentiment(tmp_path)
        assert payload["status"] == "UNAVAILABLE"
        assert payload["weeks"] == []
        assert payload["as_of"] is None

    def test_oversized_response_is_rejected(self, tmp_path: Path) -> None:
        def fetch(url: str) -> str:
            return "x" * 100

        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True,
            config=aaii.AaiiSentimentConfig(fetch_text=fetch, max_response_bytes=10),
        )
        assert result["status"] == "UNAVAILABLE_NO_SURVEY_ROW"

    def test_corrupt_cache_is_not_read_as_a_valid_observation(self, tmp_path: Path) -> None:
        aaii_sentiment_path(tmp_path).write_text("{oops", encoding="utf-8")
        assert aaii.load_aaii_sentiment(tmp_path) is None
        config, seen = self._config(_page_html())
        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "OK"
        assert seen == [aaii.PAST_RESULTS_URL]

    def test_unexpected_internal_error_is_fail_soft(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        def explode(path, data, **kwargs):
            raise OSError("disk full")

        monkeypatch.setattr(aaii, "write_json", explode)
        config, _ = self._config(_page_html())
        result = aaii.refresh_aaii_sentiment(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "ERROR"
        assert result["error_type"] == "OSError"


class TestHostAllowlist:
    @pytest.mark.parametrize(
        "url",
        [
            "http://www.aaii.com/sentimentsurvey/sent_results",
            "https://evil.example.com/sentimentsurvey/sent_results",
            "https://www.aaii.com.evil.com/sentimentsurvey/sent_results",
        ],
    )
    def test_other_hosts_are_refused(self, url: str) -> None:
        with pytest.raises(ValueError):
            aaii._check_url(url)

    def test_robots_blocked_history_file_is_never_requested(self) -> None:
        """``Disallow: /files/*`` 인 전체 이력 ``.xls`` 로 가는 URL 이 코드에 없어야 한다.

        (약관 주석은 그 경로를 **설명**하므로 문자열 존재 자체가 아니라 ``https://`` 로 시작하는
        요청 대상이 있는지를 본다.)
        """
        source = Path(aaii.__file__).read_text(encoding="utf-8")
        assert "https://www.aaii.com/files" not in source
        assert aaii.PAST_RESULTS_URL == "https://www.aaii.com/sentimentsurvey/sent_results"


class TestFactsProjection:
    def test_absent_observation_states_the_reason(self) -> None:
        projection = aaii.project_for_facts(None, now=_NOW)
        assert projection["status"] == "UNAVAILABLE"
        assert projection["blank_reason"]
        assert projection["decision_weight"] == 0.0

    def test_fresh_observation_carries_spread_and_window(self, tmp_path: Path) -> None:
        config = aaii.AaiiSentimentConfig(fetch_text=lambda url: _page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)
        projection = aaii.project_for_facts(aaii.load_aaii_sentiment(tmp_path), now=_NOW)
        assert projection["status"] == "OK"
        assert projection["bull_bear_spread"] == pytest.approx(2.1)
        assert projection["sample_size"] == 22
        assert projection["as_of"] == "2026-09-02"
        assert projection["decision_weight"] == 0.0
        assert "UNMEASURED_PRIOR" in projection["note"]

    def test_missed_weekly_release_is_reported_stale(self, tmp_path: Path) -> None:
        config = aaii.AaiiSentimentConfig(fetch_text=lambda url: _page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)
        much_later = _NOW + timedelta(days=10)
        projection = aaii.project_for_facts(
            aaii.load_aaii_sentiment(tmp_path), now=much_later
        )
        assert projection["status"] == "STALE"
        assert "현재 심리로 읽지 말 것" in projection["blank_reason"]

    def test_unparsable_as_of_does_not_crash_the_projection(self) -> None:
        projection = aaii.project_for_facts(
            {"status": "OK", "as_of": "not-a-date", "latest": {}}, now=_NOW
        )
        assert projection["status"] == "OK"
        assert projection["bull_bear_spread"] is None


class TestFactSheetWiring:
    """W11-A 소비자 배선 — 데스크 트레이더 **사실 시트**의 시장 소축(가중 0).

    W4-P1 의 "무배선 락"은 여기서 해제된다(owner 포괄 승인 2026-09-06). 대신 잠그는 것:
    ①읽는 키를 생산자가 실제로 쓰는가(end-to-end 파일 판독) ②루트 미각인·미수집·손상이 **사유
    문자열**로 나오는가 ③최대 조임 rung 에서도 상태·사유가 살아남는가(키 순서 계약).
    W13(2026-09-06)부터 표면 export 도 이 축을 싣는다(``market_sentiment`` 섹션 — 데스크 카드용).
    두 소비자는 **같은 durable 파일**을 읽고 파싱 사본은 여전히 0 이다(아래 락 참조).
    """

    @staticmethod
    def _snapshot(observe_dir: Path | None = None) -> dict:
        snapshot = {
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-09-05T02:00:00+00:00",
            "system": {"status": "LIVE"},
            "candidates": {"status": "VALID", "items": []},
            "scenarios": {"watching": [], "entered": []},
            "trading_scenario_views": {"status": "VALID", "items": []},
        }
        if observe_dir is not None:
            snapshot["producer_roots"] = {"observe_dir_resolved": str(observe_dir)}
        return snapshot

    def test_fact_sheet_carries_the_axis_from_the_durable_file(self, tmp_path: Path) -> None:
        from stockbot.analysis.desk_trader_advisor import build_trader_fact_sheet

        config = aaii.AaiiSentimentConfig(fetch_text=lambda url: _page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)

        axis = build_trader_fact_sheet(self._snapshot(tmp_path)).facts["market"][
            "aaii_sentiment"
        ]

        assert axis["as_of"] == "2026-09-02"
        assert axis["bull_bear_spread"] == pytest.approx(2.1)
        assert axis["analysis_unit"] == "DAY_LEVEL" and axis["decision_weight"] == 0.0
        assert "UNMEASURED_PRIOR" in axis["note"]

    def test_fact_sheet_states_the_reason_when_the_axis_cannot_be_read(
        self, tmp_path: Path
    ) -> None:
        from stockbot.analysis.desk_trader_advisor import build_trader_fact_sheet

        # ① 루트 각인이 없으면 기본 경로로 물러서지 않는다(SC-0 오염 재발 방지).
        without_root = build_trader_fact_sheet(self._snapshot()).facts["market"][
            "aaii_sentiment"
        ]
        assert without_root["status"] == "UNAVAILABLE"
        assert "producer_roots" in without_root["blank_reason"]

        # ② 루트는 있으나 수집이 아직 안 돌았으면(약관 OFF 포함) 그 사실을 사유로 낸다.
        not_collected = build_trader_fact_sheet(self._snapshot(tmp_path)).facts["market"][
            "aaii_sentiment"
        ]
        assert not_collected["status"] == "UNAVAILABLE"
        assert "수집 슬롯" in not_collected["blank_reason"]

        # ③ 손상된 파일은 빈 값이 아니라 판독 실패로 보고한다.
        aaii_sentiment_path(tmp_path).write_text("{not json", encoding="utf-8")
        broken = build_trader_fact_sheet(self._snapshot(tmp_path)).facts["market"][
            "aaii_sentiment"
        ]
        assert broken["status"] == "BROKEN" and "판독 실패" in broken["blank_reason"]

    def test_axis_keeps_its_state_and_reason_at_the_tightest_prompt_rung(
        self, tmp_path: Path
    ) -> None:
        from stockbot.analysis.desk_trader_advisor import (
            _MAX_FIXED_LEVEL,
            _FixedContextCache,
        )

        config = aaii.AaiiSentimentConfig(fetch_text=lambda url: _page_html())
        aaii.refresh_aaii_sentiment(tmp_path, now=_NOW, enabled=True, config=config)

        facts = _FixedContextCache(self._snapshot(tmp_path), now=_NOW).facts(_MAX_FIXED_LEVEL)

        axis = facts["market"]["aaii_sentiment"]
        assert list(axis) == ["status", "blank_reason", "bull_bear_spread"]
        assert axis["status"] == "OK"

    def test_surface_export_reads_the_file_without_a_second_copy(self) -> None:
        """W13 소비자 배선 후의 사본 0 락(구 "표면은 이 축을 모른다" 락을 대체).

        표면 섹션(``market_sentiment``)은 durable 파일을 읽되 **파싱·스키마·경로를 다시 쓰지
        않는다** — 스키마는 생산자 상수를 import 하고 경로는 ``trade.shared.paths`` 헬퍼가
        만든다. 리터럴이 다시 등장하면 값이 갈리는 순간 표면만 조용히 틀린다.
        """
        from stockbot.surface import surface_export

        source = Path("stockbot/surface/surface_export.py").read_text(encoding="utf-8")
        assert "from stockbot.markets.us.sources.aaii_sentiment import AAII_SENTIMENT_SCHEMA" in source
        assert surface_export.AAII_SENTIMENT_SCHEMA is aaii.AAII_SENTIMENT_SCHEMA
        # 스키마 문자열·파일명 리터럴의 **코드** 재선언 0(도크스트링의 출처 표기는 사본이 아니다).
        assert f'"{aaii.AAII_SENTIMENT_SCHEMA}"' not in source
        assert '"aaii_sentiment.json"' not in source
        assert "aaii_sentiment_path(" in source, "경로를 헬퍼가 아니라 손으로 조립한다"
        # 파싱·파생은 생산자 소관 — 표면은 이미 영속된 payload 만 투영한다.
        assert "parse_aaii_past_results(" not in source and "derive_sentiment(" not in source
