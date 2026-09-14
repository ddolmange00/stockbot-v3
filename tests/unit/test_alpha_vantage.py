"""W11-B — Alpha Vantage provider 계약 잠금(무네트워크).

fixture 는 전부 **실응답 원문**이다(2026-09-05/06 실호출 · 각 sha256 은 이 파일 하단
:data:`FIXTURE_SHA256` 에 각인 — 조용한 교체를 막는다).

  * ``alpha_vantage_news_sentiment_aapl_2026_09_05.json`` — NEWS_SENTIMENT 50건(demo 키·문서 예제
    질의).  116,559 B.
  * ``alpha_vantage_put_call_ratio_ibm_2026_03_12.json`` — ``date=`` 명시 시 echo 가 **날짜**.
  * ``alpha_vantage_put_call_ratio_spy_latest.json`` — ``date=`` 미명시 시 echo 가 문자열
    ``"latest"``(owner 키 실호출).  PIT 계약의 핵심 반례다.
  * ``alpha_vantage_information_envelope.json`` — 실패를 **HTTP 200 본문**으로 주는 봉투.
"""
from __future__ import annotations

import hashlib
import json
import logging
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import alpha_vantage as av
from stockbot.shared.paths import alpha_vantage_state_path

FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"

#: 실응답 원문의 신원.  fixture 가 손으로 편집되면 형상 테스트가 아니라 상상 테스트가 된다.
FIXTURE_SHA256 = {
    "alpha_vantage_news_sentiment_aapl_2026_09_05.json":
        "c0acb238bd1836e2b25091f4b52d46e8fff9995282698dab957cbc9fd8805964",
    "alpha_vantage_put_call_ratio_ibm_2026_03_12.json":
        "dfe2b9274e8409c627673545a14da51d60c1ef9229ed566624e4e73b69d91bb2",
    "alpha_vantage_put_call_ratio_spy_latest.json":
        "89fb22e18728261541e6cf629affcbded339d23357a0aba5bc96c324d9533b9d",
    "alpha_vantage_information_envelope.json":
        "e8ddc218d89ff77ad7e395782b4c4d28d10d328ae90c3ba597a8e7d3689b9585",
}

_NOW = datetime(2026, 9, 6, 1, 30, tzinfo=UTC)
_FAKE_KEY = "FAKE_TEST_KEY_0123456789"


def _fixture(name: str) -> dict:
    return json.loads((FIXTURES / name).read_text(encoding="utf-8"))


def test_fixtures_are_verbatim_publisher_responses() -> None:
    """fixture 신원 락 — 손 편집·재생성은 형상 계약을 무효로 만든다."""
    for name, digest in FIXTURE_SHA256.items():
        raw = (FIXTURES / name).read_bytes()
        assert hashlib.sha256(raw).hexdigest() == digest, name


# ── 봉투(실패가 HTTP 200 으로 온다) ────────────────────────────────────────────


def test_information_envelope_is_a_failure_not_empty_data() -> None:
    payload = _fixture("alpha_vantage_information_envelope.json")
    assert list(payload) == ["Information"]  # 데이터 키가 아예 없다
    with pytest.raises(av.AlphaVantageError) as exc:
        av.check_envelope(payload)
    assert exc.value.reason == av.REASON_UPSTREAM


@pytest.mark.parametrize("key", ["Note", "Error Message", "Information"])
def test_all_envelope_error_keys_escalate(key: str) -> None:
    with pytest.raises(av.AlphaVantageError):
        av.check_envelope({key: "rate limit reached", "feed": []})


def test_envelope_passes_real_payload() -> None:
    payload = _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    assert av.check_envelope(payload) is payload


def test_non_mapping_response_is_a_shape_error() -> None:
    with pytest.raises(av.AlphaVantageParseError):
        av.check_envelope([1, 2, 3])


# ── NEWS_SENTIMENT 파서 ────────────────────────────────────────────────────────


def test_parse_news_sentiment_shape() -> None:
    articles, stats = av.parse_news_sentiment(
        _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    assert stats["feed_rows"] == 50
    assert stats["article_count"] == 50
    # 발행처가 ``items`` 를 **문자열**로 준다 — 파서가 정수로 좁힌다.
    assert stats["reported_items"] == 50
    assert "Bearish" in stats["sentiment_score_definition"]
    assert stats["dropped_counts"] == {}
    # 최신순 정렬(발행처가 정렬을 보장하지 않는다)
    stamps = [a.time_published for a in articles]
    assert stamps == sorted(stamps, reverse=True)
    first = articles[0]
    assert first.time_published.endswith("Z")
    assert first.url.startswith("https://")
    assert first.tickers  # ticker_sentiment 가 실재
    assert all(0.0 < t.relevance <= 1.0 for a in articles for t in a.tickers)


def test_parse_time_published_contract() -> None:
    assert av.parse_time_published("20260905T131126") == "2026-09-05T13:11:26Z"
    # 짧은 형식은 짧은 형식으로만 읽는다 — strptime 의 자릿수 관대함(“1311”을 13:01:01 로 읽는)이
    # 없는 시각을 만드는 경로를 길이 고정으로 막았다.
    assert av.parse_time_published("20260905T1311") == "2026-09-05T13:11:00Z"
    assert av.parse_time_published("2026-09-05 13:11") is None
    assert av.parse_time_published("20260905T13112") is None
    assert av.parse_time_published("") is None


def test_missing_feed_is_a_shape_error() -> None:
    with pytest.raises(av.AlphaVantageParseError):
        av.parse_news_sentiment({"items": "0"})


def test_parser_drops_are_counted_not_silent() -> None:
    payload = {
        "items": "3",
        "feed": [
            {"title": "", "time_published": "20260905T131126"},          # 제목 없음
            {"title": "ok", "time_published": "not-a-stamp"},            # 시각 형식 밖
            {
                "title": "ok2", "url": "https://x/1", "time_published": "20260905T131126",
                "ticker_sentiment": [
                    {"ticker": "AAA", "relevance_score": "0.5",
                     "ticker_sentiment_score": "0.1", "ticker_sentiment_label": "Neutral"},
                    {"ticker": "AAA", "relevance_score": "0.6",
                     "ticker_sentiment_score": "0.2"},                   # 같은 기사 중복 티커
                    {"ticker": "BBB", "relevance_score": "x"},           # 필드 결손
                ],
            },
            {"title": "dup", "url": "https://x/1", "time_published": "20260905T131126"},
        ],
    }
    articles, stats = av.parse_news_sentiment(payload)
    assert [a.title for a in articles] == ["ok2"]
    assert stats["dropped_counts"] == {
        "NO_TITLE_OR_TIMESTAMP": 2,
        "TICKER_DUPLICATE_IN_ARTICLE": 1,
        "TICKER_FIELD_MISSING": 1,
        "DUPLICATE_URL": 1,
    }


def test_index_by_symbol_weights_by_relevance() -> None:
    articles, _ = av.parse_news_sentiment({
        "items": "2",
        "feed": [
            {
                "title": "a", "url": "https://x/a", "time_published": "20260905T100000",
                "ticker_sentiment": [{
                    "ticker": "AAA", "relevance_score": "1.0",
                    "ticker_sentiment_score": "1.0", "ticker_sentiment_label": "Bullish",
                }],
            },
            {
                "title": "b", "url": "https://x/b", "time_published": "20260905T110000",
                "ticker_sentiment": [{
                    "ticker": "AAA", "relevance_score": "0.0",
                    "ticker_sentiment_score": "-1.0", "ticker_sentiment_label": "Bearish",
                }],
            },
        ],
    })
    index = av.index_by_symbol(articles)
    row = index["AAA"]
    assert row["article_count"] == 2
    assert row["mean_score"] == 0.0                    # 단순 평균
    assert row["relevance_weighted_score"] == 1.0      # 관련도 0 짜리는 가중 0
    assert row["latest_time_published"] == "2026-09-05T11:00:00Z"
    assert row["label_counts"] == {"Bullish": 1, "Bearish": 1}


def test_index_zero_total_relevance_is_none_not_zero() -> None:
    """관련도 합이 0 이면 가중평균은 **정의되지 않는다** — 0 으로 강등하지 않는다."""
    articles, _ = av.parse_news_sentiment({
        "items": "1",
        "feed": [{
            "title": "a", "url": "https://x/a", "time_published": "20260905T100000",
            "ticker_sentiment": [{
                "ticker": "AAA", "relevance_score": "0.0", "ticker_sentiment_score": "0.4",
            }],
        }],
    })
    row = av.index_by_symbol(articles)["AAA"]
    assert row["relevance_weighted_score"] is None
    assert row["mean_score"] == 0.4


def test_real_feed_indexes_many_symbols_from_one_call() -> None:
    """예산 설계의 근거 — 1콜이 종목 수와 무관하게 다수를 덮는다."""
    articles, _ = av.parse_news_sentiment(
        _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    index = av.index_by_symbol(articles)
    assert len(index) >= 40
    assert index["AAPL"]["article_count"] == 50


# ── HISTORICAL_PUT_CALL_RATIO 파서 · PIT ───────────────────────────────────────


def test_put_call_with_explicit_date_resolves_session() -> None:
    parsed = av.parse_put_call_ratio(
        _fixture("alpha_vantage_put_call_ratio_ibm_2026_03_12.json"),
        requested_date="2026-03-12",
    )
    assert parsed.symbol == "IBM"
    assert parsed.session_date == "2026-03-12"
    assert parsed.session_date_declared == "2026-03-12"
    assert parsed.full_chain == 3.93
    # 실응답 21행 중 1행(2026-11-20)의 value 가 ``null`` — 조용히 사라지지 않고 세어진다.
    assert len(parsed.by_expiration) == 20
    assert parsed.dropped_expirations == 1
    assert parsed.by_expiration == tuple(sorted(parsed.by_expiration))


def test_put_call_latest_echo_is_not_a_session_date() -> None:
    """PIT 급소 — ``date`` 미명시 응답은 세션 날짜를 **주지 않는다**(문자열 ``latest``)."""
    parsed = av.parse_put_call_ratio(
        _fixture("alpha_vantage_put_call_ratio_spy_latest.json")
    )
    assert parsed.symbol == "SPY"
    assert parsed.session_date_declared == "latest"
    assert parsed.session_date is None      # ← "latest" 를 날짜로 저장하지 않는다
    assert parsed.full_chain == 1.21


def test_put_call_echo_mismatch_is_a_shape_error() -> None:
    """다른 세션의 값을 요청한 세션에 귀속시키지 않는다."""
    with pytest.raises(av.AlphaVantageParseError):
        av.parse_put_call_ratio(
            _fixture("alpha_vantage_put_call_ratio_ibm_2026_03_12.json"),
            requested_date="2026-03-11",
        )


def test_put_call_missing_ratio_is_a_shape_error() -> None:
    with pytest.raises(av.AlphaVantageParseError):
        av.parse_put_call_ratio({"symbol": "SPY", "date": "2026-09-04"})


# ── 예산 원장 ──────────────────────────────────────────────────────────────────


def test_reserve_counts_before_the_call_and_stops_at_cap(tmp_path: Path) -> None:
    for expected in (1, 2):
        decision = av.reserve_call(tmp_path, function="F", now=_NOW, daily_cap=2)
        assert decision.allowed and decision.used == expected
    blocked = av.reserve_call(tmp_path, function="F", now=_NOW, daily_cap=2)
    assert not blocked.allowed
    assert blocked.reason == av.REASON_BUDGET
    assert blocked.remaining == 0
    ledger = json.loads(
        alpha_vantage_state_path(tmp_path, "budget").read_text(encoding="utf-8")
    )
    assert ledger["used"] == 2          # 거절된 시도는 사용량을 늘리지 않는다
    assert len(ledger["calls"]) == 2


def test_publisher_free_limit_caps_any_self_cap(tmp_path: Path) -> None:
    """자체 상한을 크게 줘도 발행처 상한(25/일)을 넘겨 예약하지 않는다."""
    decision = av.reserve_call(tmp_path, function="F", now=_NOW, daily_cap=10_000)
    assert decision.cap == av.FREE_DAILY_REQUEST_LIMIT == 25


def test_budget_rolls_over_on_utc_date_change(tmp_path: Path) -> None:
    av.reserve_call(tmp_path, function="F", now=_NOW, daily_cap=1)
    blocked = av.reserve_call(tmp_path, function="F", now=_NOW, daily_cap=1)
    assert not blocked.allowed
    next_day = datetime(2026, 9, 7, 0, 5, tzinfo=UTC)
    rolled = av.reserve_call(tmp_path, function="F", now=next_day, daily_cap=1)
    assert rolled.allowed and rolled.used == 1 and rolled.utc_date == "2026-09-07"
    view = av.read_budget(tmp_path, now=next_day)
    assert view["used"] == 1 and view["calls"][0]["function"] == "F"


def test_settle_records_outcome_without_refunding(tmp_path: Path) -> None:
    av.reserve_call(tmp_path, function="NEWS_SENTIMENT", now=_NOW, daily_cap=3)
    av.settle_call(
        tmp_path, function="NEWS_SENTIMENT", outcome=av.REASON_UPSTREAM, now=_NOW
    )
    ledger = json.loads(
        alpha_vantage_state_path(tmp_path, "budget").read_text(encoding="utf-8")
    )
    assert ledger["used"] == 1                              # 실패해도 콜은 소비됐다
    assert ledger["calls"][-1]["outcome"] == av.REASON_UPSTREAM


def test_budget_view_before_any_call_is_honest(tmp_path: Path) -> None:
    view = av.read_budget(tmp_path, now=_NOW, daily_cap=2)
    assert view == {
        "schema": av.ALPHA_VANTAGE_BUDGET_SCHEMA,
        "utc_date": "2026-09-06",
        "used": 0,
        "cap": 2,
        "remaining": 2,
        "free_daily_limit": 25,
        "rolled_over": False,
        "calls": [],
    }


def test_unknown_artifact_name_is_rejected(tmp_path: Path) -> None:
    with pytest.raises(ValueError):
        alpha_vantage_state_path(tmp_path, "budgett")


# ── 수집 경로(주입 fetch · 네트워크 0) ──────────────────────────────────────────


def _news_config(calls: list[tuple[str, dict]], payload: object, **kw) -> av.AlphaVantageConfig:
    def fetch(function: str, params: dict) -> object:
        calls.append((function, dict(params)))
        if isinstance(payload, Exception):
            raise payload
        return payload

    return av.AlphaVantageConfig(api_key=_FAKE_KEY, fetch_json=fetch, **kw)


def test_no_key_means_zero_calls_and_a_reason(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = av.AlphaVantageConfig(
        api_key="", fetch_json=lambda f, p: calls.append((f, p)) or {}
    )
    result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == av.REASON_NO_KEY
    assert calls == []
    assert not alpha_vantage_state_path(tmp_path, "budget").exists()


def test_refresh_news_persists_index_and_settles_budget(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == "OK"
    assert result["article_count"] == 50
    assert calls == [("NEWS_SENTIMENT", {"sort": "LATEST", "limit": "200"})]
    payload = json.loads(
        alpha_vantage_state_path(tmp_path, "news_sentiment").read_text(encoding="utf-8")
    )
    assert payload["schema"] == av.ALPHA_VANTAGE_NEWS_SENTIMENT_SCHEMA
    assert payload["decision_weight"] == 0.0
    assert payload["analysis_unit"] == "DAY_LEVEL"
    assert payload["license"]["redistribution_allowed"] is False
    assert payload["receipt"]["payload_sha256"]
    assert "url" not in payload["receipt"]      # 키가 쿼리에 실리므로 URL 을 남기지 않는다
    ledger = json.loads(
        alpha_vantage_state_path(tmp_path, "budget").read_text(encoding="utf-8")
    )
    assert ledger["calls"][-1]["outcome"] == "OK"


def test_same_day_second_refresh_makes_zero_calls(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    again = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert again["cached"] is True
    assert len(calls) == 1
    later_day = datetime(2026, 9, 7, 1, 0, tzinfo=UTC)
    av.refresh_news_sentiment(tmp_path, config=cfg, now=later_day)
    assert len(calls) == 2


def test_budget_exhaustion_blocks_the_call_not_just_the_write(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json"), daily_cap=1
    )
    av.reserve_call(tmp_path, function="OTHER", now=_NOW, daily_cap=1)
    result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == av.REASON_BUDGET
    assert "예산 소진" in result["blank_reason"]
    assert calls == []


def test_upstream_limit_envelope_is_not_an_empty_feed(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(calls, _fixture("alpha_vantage_information_envelope.json"))
    result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == av.REASON_UPSTREAM
    assert not alpha_vantage_state_path(tmp_path, "news_sentiment").exists()
    ledger = json.loads(
        alpha_vantage_state_path(tmp_path, "budget").read_text(encoding="utf-8")
    )
    assert ledger["calls"][-1]["outcome"] == av.REASON_UPSTREAM


def test_transport_failure_is_isolated_and_soft(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, av.AlphaVantageError(av.REASON_TRANSPORT, "ConnectError: boom")
    )
    result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == av.REASON_TRANSPORT
    assert result["decision_weight"] == 0.0


def test_put_call_refresh_sends_explicit_date_when_given(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls,
        _fixture("alpha_vantage_put_call_ratio_ibm_2026_03_12.json"),
        put_call_symbols=("IBM",),
        put_call_session_date="2026-03-12",
    )
    result = av.refresh_put_call_ratio(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == "OK"
    assert calls == [
        ("HISTORICAL_PUT_CALL_RATIO", {"symbol": "IBM", "date": "2026-03-12"})
    ]
    row = av.read_market_put_call(tmp_path, symbol="IBM")
    assert row["session_date"] == "2026-03-12"
    assert row["session_date_reason"] is None


def test_put_call_refresh_without_date_keeps_session_unresolved(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls,
        _fixture("alpha_vantage_put_call_ratio_spy_latest.json"),
        put_call_symbols=("SPY",),
    )
    av.refresh_put_call_ratio(tmp_path, config=cfg, now=_NOW)
    assert calls == [("HISTORICAL_PUT_CALL_RATIO", {"symbol": "SPY"})]
    row = av.read_market_put_call(tmp_path, symbol="SPY")
    assert row["status"] == "OK"
    assert row["put_call_ratio_full_chain"] == 1.21
    assert row["session_date"] is None
    assert "latest" in row["session_date_reason"]
    assert row["decision_weight"] == 0.0


def test_put_call_failure_keeps_prior_observation(tmp_path: Path) -> None:
    ok_calls: list[tuple[str, dict]] = []
    ok_cfg = _news_config(
        ok_calls,
        _fixture("alpha_vantage_put_call_ratio_spy_latest.json"),
        put_call_symbols=("SPY",),
    )
    av.refresh_put_call_ratio(tmp_path, config=ok_cfg, now=_NOW)
    bad_calls: list[tuple[str, dict]] = []
    bad_cfg = _news_config(
        bad_calls,
        _fixture("alpha_vantage_information_envelope.json"),
        put_call_symbols=("SPY",),
    )
    later = datetime(2026, 9, 7, 1, 0, tzinfo=UTC)
    result = av.refresh_put_call_ratio(tmp_path, config=bad_cfg, now=later)
    assert result["status"] == "PARTIAL"
    assert av.read_market_put_call(tmp_path, symbol="SPY")["put_call_ratio_full_chain"] == 1.21


# ── 판독기(소비자 계약) ─────────────────────────────────────────────────────────


def test_symbol_absent_from_feed_is_not_neutral_zero(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    row = av.read_symbol_sentiment(tmp_path, "ZZZZ")
    assert row["status"] == "NOT_IN_FEED"
    assert "score" not in row
    assert "관측 부재" in row["blank_reason"]


def test_symbol_sentiment_carries_publisher_definition_and_weight_zero(
    tmp_path: Path,
) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    row = av.read_symbol_sentiment(tmp_path, "aapl", max_articles=2)
    assert row["status"] == "OK"
    assert row["summary"]["article_count"] == 50
    assert len(row["articles"]) == 2
    assert "Bearish" in row["score_definition"]
    assert row["decision_weight"] == 0.0
    assert row["redistribution_allowed"] is False


def test_missing_observation_file_reads_as_unavailable(tmp_path: Path) -> None:
    assert av.read_symbol_sentiment(tmp_path, "AAPL")["status"] == "UNAVAILABLE"
    assert av.read_market_put_call(tmp_path)["status"] == "UNAVAILABLE"
    assert av.load_news_sentiment(tmp_path) is None


def test_iter_symbol_sentiments_reads_the_file_once(tmp_path: Path, monkeypatch) -> None:
    calls: list[tuple[str, dict]] = []
    cfg = _news_config(
        calls, _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
    )
    av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    reads = {"n": 0}
    original = av.load_news_sentiment

    def counting(state_dir):
        reads["n"] += 1
        return original(state_dir)

    monkeypatch.setattr(av, "load_news_sentiment", counting)
    out = av.iter_symbol_sentiments(tmp_path, ["AAPL", "NVDA", "ZZZZ"])
    assert reads["n"] == 1
    assert out["AAPL"]["status"] == "OK"
    assert out["ZZZZ"]["status"] == "NOT_IN_FEED"


# ── 키 위생 ────────────────────────────────────────────────────────────────────


def test_redact_removes_key_from_urls_and_bare_text() -> None:
    key = "SECRET123"
    assert "SECRET123" not in av.redact(
        f"https://www.alphavantage.co/query?function=X&apikey={key}", key
    )
    assert av.redact(f"leaked {key} here", key) == "leaked ***REDACTED*** here"
    assert av.redact("nothing", None) == "nothing"


def test_key_never_reaches_disk_or_logs(
    tmp_path: Path, caplog: pytest.LogCaptureFixture
) -> None:
    """실패 경로가 예외 메시지에 URL(=키)을 실어 오더라도 원장·관측·로그에 남지 않는다."""
    def fetch(function: str, params: dict) -> object:
        raise av.AlphaVantageError(
            av.REASON_TRANSPORT,
            av.redact(
                f"ConnectError: https://www.alphavantage.co/query?"
                f"function={function}&apikey={_FAKE_KEY}",
                _FAKE_KEY,
            ),
        )

    cfg = av.AlphaVantageConfig(api_key=_FAKE_KEY, fetch_json=fetch)
    with caplog.at_level(logging.WARNING):
        result = av.refresh_news_sentiment(tmp_path, config=cfg, now=_NOW)
    assert result["status"] == av.REASON_TRANSPORT
    assert _FAKE_KEY not in json.dumps(result, ensure_ascii=False)
    assert _FAKE_KEY not in caplog.text
    for artifact in ("budget", "news_sentiment", "put_call_ratio"):
        path = alpha_vantage_state_path(tmp_path, artifact)
        if path.exists():
            assert _FAKE_KEY not in path.read_text(encoding="utf-8")


def test_default_transport_redacts_key_in_transport_errors(monkeypatch) -> None:
    """기본 전송(httpx)이 키가 박힌 URL 을 예외로 올려도 밖으로는 지워져 나간다."""
    import httpx

    class _Boom:
        def __enter__(self):
            return self

        def __exit__(self, *exc):
            return False

        def get(self, url, params=None, headers=None):
            raise httpx.ConnectError(f"failed connecting to {url}?apikey={_FAKE_KEY}")

    monkeypatch.setattr(httpx, "Client", lambda **kw: _Boom())
    cfg = av.AlphaVantageConfig(api_key=_FAKE_KEY)
    with pytest.raises(av.AlphaVantageError) as exc:
        av._default_fetch_json(cfg, "NEWS_SENTIMENT", {})
    assert _FAKE_KEY not in str(exc.value)
    assert exc.value.reason == av.REASON_TRANSPORT


# ── 워커 슬롯 진입점 ────────────────────────────────────────────────────────────


def test_daily_slot_spends_two_calls_and_never_raises(tmp_path: Path) -> None:
    calls: list[tuple[str, dict]] = []

    def fetch(function: str, params: dict) -> object:
        calls.append((function, dict(params)))
        if function == "NEWS_SENTIMENT":
            return _fixture("alpha_vantage_news_sentiment_aapl_2026_09_05.json")
        return _fixture("alpha_vantage_put_call_ratio_spy_latest.json")

    cfg = av.AlphaVantageConfig(api_key=_FAKE_KEY, fetch_json=fetch, daily_cap=5)
    result = av.refresh_alpha_vantage_daily(tmp_path, config=cfg, now=_NOW)
    assert result["news_sentiment"]["status"] == "OK"
    assert result["put_call_ratio"]["status"] == "OK"
    assert [fn for fn, _ in calls] == ["NEWS_SENTIMENT", "HISTORICAL_PUT_CALL_RATIO"]
    assert result["budget"]["used"] == 2
    assert result["budget"]["cap"] == 5


def test_daily_slot_swallows_unexpected_producer_faults(tmp_path: Path) -> None:
    def fetch(function: str, params: dict) -> object:
        raise RuntimeError("unexpected")

    cfg = av.AlphaVantageConfig(api_key=_FAKE_KEY, fetch_json=fetch)
    result = av.refresh_alpha_vantage_daily(tmp_path, config=cfg, now=_NOW)
    assert result["news_sentiment"]["status"] == "ERROR"
    assert result["put_call_ratio"]["status"] == "ERROR"
