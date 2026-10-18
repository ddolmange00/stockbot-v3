"""세션 브리핑 생산자(session_brief.v1) — 시장별·단계별로 다른 사실을 읽고, LLM 이 없으면 공백을 쓴다.

세계(`build_world`)는 2026-09-22(화)~23(수) 한 번의 국장·미장 세션을 흉내 낸 합성 입력이다. 같은 세계를
`rust/stock-host/tests/fixtures/legacy/gen_session_briefs.py` 가 Rust 골든 원천을 만드는 데 쓴다.
"""
from __future__ import annotations

import json
import sqlite3
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import pytest

from stockbot.analysis import session_brief as sb
from stockbot.analysis.session_brief_inputs import NS, Session

# --------------------------------------------------------------------------- the synthetic world

_KR_HOLIDAYS = {date(2026, 9, 24), date(2026, 9, 25)}  # 추석


def _at(text: str) -> int:
    return int(datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp() * NS)


def fixture_sessions(calendar: str, start: date, end: date) -> list[Session]:
    """XKRX 09:00~15:30 KST · XNYS 09:30~16:00 EDT(9월) — 주말·추석 제외."""
    out = []
    day = start
    while day <= end:
        weekday = day.weekday() < 5
        if calendar == "XKRX" and weekday and day not in _KR_HOLIDAYS:
            base = datetime(day.year, day.month, day.day, tzinfo=UTC)
            out.append(Session(day, int(base.timestamp() * NS),
                               int((base + timedelta(hours=6, minutes=30)).timestamp() * NS)))
        elif calendar == "XNYS" and weekday:
            base = datetime(day.year, day.month, day.day, tzinfo=UTC)
            out.append(Session(day, int((base + timedelta(hours=13, minutes=30)).timestamp() * NS),
                               int((base + timedelta(hours=20)).timestamp() * NS)))
        day += timedelta(days=1)
    return out


def _daily(market: str, feature: str, day: str, value: float) -> dict[str, Any]:
    ts = _at(f"{day}T00:00:00Z")
    return {"instrument_id": f"MKT:{market}", "feature_id": feature, "ts_ns": ts, "feature_version": "1.0.0",
            "value": value, "value_raw": None, "value_scale": None,
            "available_at_ns": ts + 23 * 3600 * NS, "quality": "HEALTHY"}


def _print(market: str, feature: str, at: str, value: float) -> dict[str, Any]:
    return {"instrument_id": f"MKT:{market}", "feature_id": feature, "ts_ns": _at(at), "feature_version": "1.0.0",
            "value": value, "value_raw": None, "value_scale": None, "available_at_ns": _at(at) + NS,
            "quality": "HEALTHY"}


def _breadth(feature: str, day: str, value: float, *, version: str = "2.0.0") -> dict[str, Any]:
    """A US breadth row as ``stockbot_io.derive.us_breadth`` writes it: ``ts_ns`` = the session open,
    available after the atlas ingest of the next KST morning (22:45Z)."""
    ts = _at(f"{day}T13:30:00Z")
    return {"instrument_id": "MKT:US", "feature_id": feature, "ts_ns": ts, "feature_version": version,
            "value": value, "value_raw": None, "value_scale": None,
            "available_at_ns": _at(f"{day}T22:45:00Z"), "quality": "HEALTHY"}


FEATURES: dict[str, list[dict[str, Any]]] = {
    "KR": [
        _daily("KR", "kr_mkt_kospi", "2026-09-21", 3401.2), _daily("KR", "kr_mkt_kospi", "2026-09-22", 3432.8),
        _daily("KR", "kr_mkt_kospi_change_pct", "2026-09-22", 0.93),
        _daily("KR", "kr_mkt_kosdaq", "2026-09-22", 871.4), _daily("KR", "kr_mkt_kosdaq_change_pct", "2026-09-22", -0.41),
        _daily("KR", "kr_mkt_vkospi", "2026-09-22", 21.7),
        _print("KR", "kr_mkt_kospi_last", "2026-09-23T01:55:00Z", 3451.0),
        _print("KR", "kr_mkt_kosdaq_last", "2026-09-23T01:55:00Z", 869.9),
        _print("KR", "kr_mkt_kospi_last", "2026-09-23T06:31:00Z", 3460.5),
    ],
    "US": [_breadth("us_breadth_advances", "2026-09-21", 1800), _breadth("us_breadth_declines", "2026-09-21", 1200),
           _breadth("us_breadth_above_ma50_pct", "2026-09-21", 55.0),
           _breadth("us_breadth_advances", "2026-09-22", 2100), _breadth("us_breadth_declines", "2026-09-22", 900),
           _breadth("us_breadth_above_ma50_pct", "2026-09-22", 58.5),
           # the migrated ledger row of the same session: the higher method version is the value
           _breadth("us_breadth_advances", "2026-09-22", 2000, version="1.0.0")],
}


def fixture_feature_rows(lake_root: Path, market: str, now_ns: int) -> list[dict[str, Any]]:
    return [dict(row) for row in FEATURES[market]]


def _write(path: Path, doc: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc, ensure_ascii=False), encoding="utf-8")


def _iso(ns: int) -> str:
    return datetime.fromtimestamp(ns / NS, UTC).isoformat()


def build_world(repo: Path, now_ns: int) -> None:
    """입력 파일을 ``now`` 에 보였을 모습으로 쓴다(캐시는 방금 갱신, 시세는 마지막 미장 마감 또는 장중 값)."""
    state, observe = repo / "data" / "state", repo / "data" / "observe"
    fetched = _iso(now_ns - 5 * 60 * NS)
    us = fixture_sessions("XNYS", date(2026, 9, 15), date(2026, 9, 30))
    live = next((s for s in us if s.open_ns <= now_ns < s.close_ns), None)
    done = max((s for s in us if s.close_ns <= now_ns), key=lambda s: s.close_ns)
    quote_ns = now_ns - 60 * NS if live else done.close_ns
    bump = 0.3 if live else 0.0
    _write(state / "us_market_brief.json", {
        "schema_version": "us_market_brief.v1", "kst_date": "2026-09-23", "fetched_at_utc": fetched,
        "quotes": [
            {"symbol": "SPY", "label": "S&P500(SPY)", "current": 671.2, "prev_close": 668.0,
             "change_pct": 0.48 + bump, "ts_epoch": quote_ns // NS},
            {"symbol": "QQQ", "label": "나스닥100(QQQ)", "current": 602.4, "prev_close": 597.1,
             "change_pct": 0.89 + bump, "ts_epoch": quote_ns // NS},
            {"symbol": "DIA", "label": "다우(DIA)", "current": 461.0, "prev_close": 462.3,
             "change_pct": -0.28 + bump, "ts_epoch": quote_ns // NS},
        ],
        "sectors": [{"symbol": "XLK", "label": "기술", "change_pct": 1.42},
                    {"symbol": "XLE", "label": "에너지", "change_pct": -1.10},
                    {"symbol": "XLF", "label": "금융", "change_pct": 0.12}],
        "news": [
            {"headline": "Chipmakers extend rally on data-center orders", "source": "Reuters",
             "ts_epoch": _at("2026-09-22T15:10:00Z") // NS, "url": "https://example.test/a", "summary": "x"},
            {"headline": "Oil slides as inventories build", "source": "AP",
             "ts_epoch": _at("2026-09-22T18:40:00Z") // NS, "url": "https://example.test/b", "summary": "y"},
        ],
        "econ_calendar": [
            {"event_id": "US:CPI:2026-09", "date": "2026-09-22", "name": "Consumer confidence", "actual": 101.2,
             "previous": 98.7, "unit": "index", "survey_consensus": 99.5,
             "scheduled_at_utc": "2026-09-22T14:00:00Z", "released_at_utc": "2026-09-22T14:00:05Z"},
            {"event_id": "US:GDP:Q2", "date": "2026-09-23", "name": "GDP (third estimate)", "actual": None,
             "previous": 3.0, "unit": "%", "survey_consensus": 3.1,
             "scheduled_at_utc": "2026-09-23T12:30:00Z", "released_at_utc": None},
        ],
        "earnings": [{"date": "2026-09-22", "symbol": "FDX", "hour": "amc"},
                     {"date": "2026-09-23", "symbol": "MU", "hour": "amc"}],
    })
    _write(state / "kr_market_news.json", {
        "schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": fetched, "source": "naver",
        "rows": [
            {"market": "KR", "topic": "반도체", "title": "반도체 수출 호조에 외국인 순매수 확대",
             "published_at": "2026-09-22T22:30:00+00:00", "source": "연합"},
            {"market": "KR", "topic": "환율", "title": "원/달러 환율 1,380원대 하락 출발",
             "published_at": "2026-09-23T00:20:00+00:00", "source": "뉴스1"},
        ],
    })
    _write(observe / "sector_rs_snapshot_KR.json", {
        "schema_version": "sector_rs.v1", "market": "KR", "ref_date": "20260922",
        "asof": "2026-09-22T07:30:00+00:00",
        "sectors": [
            {"sector": "전기·전자", "rank": 1, "rs_pct": 3.1, "cap_weighted_return_pct": 4.0},
            {"sector": "운수장비", "rank": 2, "rs_pct": 1.2, "cap_weighted_return_pct": 2.1},
            {"sector": "화학", "rank": 3, "rs_pct": -2.4, "cap_weighted_return_pct": -1.5},
        ],
    })
    _write(observe / "sector_flow_snapshot_KR.json", {
        "schema_version": "sector_flow.v1", "market": "KR", "data_date": "2026-09-22",
        "asof": "2026-09-22T06:40:00+00:00", "source_unit": "KIS_TR_PBMN",
        "sectors": [{"sector": "전기·전자", "sector_code": "0013", "foreign_net": 125000.0,
                     "institution_net": -3000.0, "total_net": 122000.0},
                    {"sector": "화학", "sector_code": "0008", "foreign_net": -41000.0,
                     "institution_net": -2000.0, "total_net": -43000.0}],
    })
    _write(observe / "watchlist_disclosures.json", {
        "schema_version": "watchlist_disclosures.v1", "fetched_at_utc": fetched,
        "rows": [
            {"market": "KR", "symbol": "005930", "name": "삼성전자", "title": "주요사항보고서(자기주식취득결정)",
             "form_label": "자사주", "importance": "HIGH", "accepted_at": "2026-09-23T00:30:00+00:00",
             "first_seen_at_utc": "2026-09-23T00:31:00+00:00"},
            {"market": "US", "symbol": "NVDA", "name": "NVIDIA", "title": "8-K · NVDA", "form_type": "8-K",
             "form_label": "주요 사건", "importance": "MEDIUM", "accepted_at": "2026-09-22T15:00:00+00:00",
             "first_seen_at_utc": "2026-09-22T15:02:00+00:00"},
        ],
    })
    _write(state / "kr_macro_calendar.json", {
        "schema": "kr_macro_calendar.v1", "generated_at_utc": "2026-09-22T15:00:00+00:00",
        "rows": [{"title": "9월 1~20일 수출입 현황", "owner_division": "관세청",
                  "scheduled_at_utc": "2026-09-23T03:00:00+00:00"}],
    })
    # kr_earnings_calendar.v2 (the Rust desk-collect axis): every KR instrument by symbol; the
    # runner's holdings and open candidates pick (035720 is in the file, not in the runner's interest).
    _write(state / "kr_earnings_calendar.json", {
        "schema": "kr_earnings_calendar.v2", "generated_at_utc": "2026-09-22T15:00:00+00:00",
        "kst_date": "2026-09-23",
        "by_symbol": {
            "000660": {"symbol": "000660", "date": "2026-09-28", "basis": "pattern", "estimated": True},
            "035720": {"symbol": "035720", "date": "2026-09-28", "basis": "statutory", "estimated": True},
        },
        "unavailable": {},
    })


def fixture_chat(model: str, messages: list[dict[str, str]], schema: dict[str, Any]) -> dict[str, Any]:
    """A deterministic stand-in for the local LLM: cites the first fact of every input it may use."""
    packet = json.loads(messages[1]["content"])
    by_input: dict[str, list[str]] = {}
    for fact in packet["facts"]:
        by_input.setdefault(fact["input"], []).append(fact["fact_id"])
    names = schema["properties"]["sections"]["items"]["properties"]["input"]["enum"]
    primary = {row["input"] for row in packet["inputs"] if row["role"] == "PRIMARY"}
    first = next(f["fact_id"] for f in packet["facts"] if f["input"] in primary)
    answer = {
        "headline": {"text": f"{packet['시장']} {packet['단계']} 시험 해설 — 사실 {len(packet['facts'])}건",
                     "fact_ids": [first]},
        "sections": [
            {"input": name, "text": f"{name} 구획 시험 해설 — 인용 {by_input[name][0]}",
             "fact_ids": by_input[name][:2]}
            for name in names
        ],
        "next_watch": {"text": "다음 확인 항목 시험 문장", "fact_ids": [first]},
        "caveats": "시험용 고정 답 — 실제 모델 출력 아님",
    }
    return {"message": {"content": json.dumps(answer, ensure_ascii=False)}, "done_reason": "stop"}


def run(repo: Path, market: str, phase: str, now: str, **kwargs: Any) -> sb.Outcome:
    now_ns = _at(now)
    build_world(repo, now_ns)
    kwargs.setdefault("chat", fixture_chat)
    return sb.produce(repo, market, phase, now_ns, sessions=fixture_sessions,
                      feature_rows=fixture_feature_rows, model="fixture-llm", **kwargs)


def _inputs(outcome: sb.Outcome) -> dict[str, dict[str, Any]]:
    return {row["input"]: row for row in outcome.brief["inputs"]}


def _facts(outcome: sb.Outcome) -> dict[str, dict[str, Any]]:
    return {row["fact_id"]: row for row in outcome.brief["facts"]}


# --------------------------------------------------------------------------- markets


def test_each_market_tab_reads_its_own_market(tmp_path: Path) -> None:
    kr = run(tmp_path / "kr", "KR", "PRE", "2026-09-22T23:40:00Z")
    us = run(tmp_path / "us", "US", "PRE", "2026-09-22T13:00:00Z")
    both = run(tmp_path / "all", "ALL", "PRE", "2026-09-22T23:45:00Z")
    assert kr.status == us.status == both.status == "PRODUCED"

    kr_in, us_in, all_in = _inputs(kr), _inputs(us), _inputs(both)
    # KR = KR market primary, overnight US only as an input section.
    assert kr_in["kr_index"]["role"] == "PRIMARY" and kr_in["us_index"]["role"] == "INPUT"
    assert {"kr_sectors", "kr_flows", "kr_disclosures", "kr_calendar"} <= kr_in.keys()
    # K1 (Naver API terms 2.3): the KR market feed is Naver News Search — present on disk, never an
    # AI input.
    assert "kr_news" not in kr_in and not any(f.startswith("kr_news.") for f in _facts(kr))
    assert not {"us_news", "us_calendar", "us_disclosures"} & kr_in.keys()
    # US = US market primary, the Asian close only as an input.
    assert us_in["us_index"]["role"] == "PRIMARY" and us_in["kr_index"]["role"] == "INPUT"
    assert {"us_sectors", "us_news", "us_disclosures", "us_calendar"} <= us_in.keys()
    assert not {"kr_news", "kr_sectors", "kr_flows"} & us_in.keys()
    # 통합 = both sides as its subject.
    assert all_in["kr_index"]["role"] == all_in["us_index"]["role"] == "PRIMARY"
    assert {"kr_runner", "us_runner"} <= all_in.keys()

    headlines = {o.brief["explanation"]["headline"]["text"] for o in (kr, us, both)}
    assert len(headlines) == 3
    assert set(_facts(kr)) != set(_facts(us)) != set(_facts(both))
    # Each brief is stored under its own market, session (market-local) and phase.
    assert kr.path.relative_to(tmp_path / "kr").as_posix().startswith("data/state/session_briefs/KR/2026-09-23/PRE/0001_")
    assert us.path.relative_to(tmp_path / "us").as_posix().startswith("data/state/session_briefs/US/2026-09-22/PRE/0001_")


def test_the_phase_changes_what_is_read(tmp_path: Path) -> None:
    db = tmp_path / "rt" / "runtime.sqlite"
    config = tmp_path / "rt" / "shadow_config.json"
    _runtime(db, version=17)
    _shadow_config(config)
    deployments = ((db.parent, (config,)),)
    pre = run(tmp_path, "KR", "PRE", "2026-09-22T23:40:00Z", deployments=deployments)
    intraday = run(tmp_path, "KR", "INTRADAY", "2026-09-23T02:00:00Z", deployments=deployments)
    close = run(tmp_path, "KR", "CLOSE", "2026-09-23T06:50:00Z", deployments=deployments)

    pre_f, live_f, close_f = _facts(pre), _facts(intraday), _facts(close)
    # 장전: the previous session's close, no live print.
    assert pre_f["kr_index.kr_mkt_kospi"]["basis"] == "SESSION_CLOSE"
    assert pre_f["kr_index.kr_mkt_kospi"]["as_of"] == "2026-09-22"
    assert "kr_index.kr_mkt_kospi_last" not in pre_f
    # 장중: the live print since the open; yesterday's close stays a dated reference.
    assert live_f["kr_index.kr_mkt_kospi_last"] == {**live_f["kr_index.kr_mkt_kospi_last"],
                                                    "basis": "LIVE", "value": 3451.0}
    assert live_f["kr_index.kr_mkt_kospi"]["basis"] == "PREV_CLOSE"
    assert not any(f.startswith("kr_news.") for f in live_f)  # Naver search results: no AI input (K1)
    # 장마감: the close print, and the next session's calendar is carried over.
    assert close_f["kr_index.kr_mkt_kospi_last"]["basis"] == "SESSION_CLOSE"
    assert close_f["kr_index.kr_mkt_kospi_last"]["value"] == 3460.5
    assert any(f.startswith("kr_calendar.earn_") for f in close_f)  # 2026-09-28 = next session
    # The runner's interest picks: 000660 (its candidate), never 035720 (only in the file); the
    # statement that picked is dated (lead 6e 2026-10-14).
    assert "kr_calendar.earn_000660" in close_f and "kr_calendar.earn_035720" not in close_f
    assert "러너 진술 as-of 2026-09-23T06:45:00+00:00" in _inputs(close)["kr_calendar"]["reason"]
    assert not any(f.startswith("kr_calendar.earn_") for f in pre_f)
    # Superseded by the next phase: the close points at the intraday brief, which points at 장전.
    assert close.brief["supersedes"]["phase"] == "INTRADAY"
    assert intraday.brief["supersedes"] == {"session_date": "2026-09-23", "phase": "PRE",
                                            "brief_id": pre.brief["brief_id"]}
    assert pre.brief["clock"]["valid_until"] == "2026-09-23T00:00:00Z"  # the open
    assert close.brief["clock"]["valid_until"] == "2026-09-27T21:00:00Z"  # next 장전 (Mon 06:00 KST)


def test_a_phase_is_produced_only_inside_its_window(tmp_path: Path) -> None:
    early = run(tmp_path, "KR", "CLOSE", "2026-09-23T03:00:00Z")
    assert (early.status, early.exit_code, early.path) == ("OUT_OF_WINDOW", 4, None)
    holiday = run(tmp_path, "KR", "PRE", "2026-09-23T23:30:00Z")  # 2026-09-24 추석
    assert (holiday.status, holiday.exit_code) == ("NOT_TRADING_DAY", 0)
    assert not (tmp_path / "data" / "state" / "session_briefs").exists()


# --------------------------------------------------------------------------- LLM discipline


def test_an_unavailable_llm_leaves_a_gap_and_is_retried_without_duplicates(tmp_path: Path) -> None:
    calls = []

    def down(*args: Any) -> dict[str, Any]:
        calls.append(1)
        raise ConnectionError("ollama 연결 거부")

    first = run(tmp_path, "US", "CLOSE", "2026-09-22T21:10:00Z", chat=down)
    assert (first.status, first.exit_code) == ("LLM_UNAVAILABLE", 2)
    stored = json.loads(first.path.read_text(encoding="utf-8"))
    assert stored["explanation"] is None and stored["ai"] is None
    assert "ollama 연결 거부" in stored["status_reason"]
    assert stored["facts"], "the facts are kept so the desk can say what the gap is about"

    again = run(tmp_path, "US", "CLOSE", "2026-09-22T21:10:00Z", chat=down)
    assert again.status == "LLM_UNAVAILABLE" and again.path is None  # no duplicate sequence
    assert len(calls) == 2

    back = run(tmp_path, "US", "CLOSE", "2026-09-22T21:10:00Z")
    assert back.status == "PRODUCED" and back.brief["sequence"] == 2
    same = run(tmp_path, "US", "CLOSE", "2026-09-22T21:10:00Z", chat=down)
    assert same.status == "UNCHANGED" and len(calls) == 2  # no LLM call for the same facts


def test_an_answer_citing_an_unknown_fact_is_dropped_whole(tmp_path: Path) -> None:
    def invents(model: str, messages: list[dict[str, str]], schema: dict[str, Any]) -> dict[str, Any]:
        answer = fixture_chat(model, messages, schema)
        body = json.loads(answer["message"]["content"])
        body["headline"]["fact_ids"] = ["kr_index.invented"]
        return {"message": {"content": json.dumps(body, ensure_ascii=False)}}

    out = run(tmp_path, "KR", "PRE", "2026-09-22T23:40:00Z", chat=invents)
    assert out.status == "LLM_UNAVAILABLE"
    assert "목록에 없는 fact_id" in out.brief["status_reason"]
    assert out.brief["explanation"] is None


def test_nothing_known_after_the_brief_instant_is_read(tmp_path: Path) -> None:
    # 장전 at 23:40Z: the 22nd close became available at 23:00Z (read); the intraday prints of the
    # 23rd did not exist yet. A cache stamped after the instant is refused as a whole.
    out = run(tmp_path, "KR", "PRE", "2026-09-22T23:40:00Z")
    facts = _facts(out)
    observed = [f for f in facts.values() if f["basis"] != "SCHEDULED"]  # a schedule is known ahead
    assert observed and all(f["as_of"] <= "2026-09-22T23:40:00Z" for f in observed)
    assert any(f["basis"] == "SCHEDULED" for f in facts.values())
    brief = tmp_path / "data" / "state" / "us_market_brief.json"
    doc = json.loads(brief.read_text(encoding="utf-8"))
    doc["fetched_at_utc"] = "2026-09-23T05:00:00+00:00"
    brief.write_text(json.dumps(doc), encoding="utf-8")
    later = sb.produce(tmp_path, "KR", "PRE", _at("2026-09-22T23:40:00Z"), sessions=fixture_sessions,
                       feature_rows=fixture_feature_rows, chat=fixture_chat, model="fixture-llm", dry_run=True)
    assert _inputs(later)["us_index"]["status"] == "STALE"
    assert not any(f.startswith("us_index.") and f.endswith("_last") for f in _facts(later))


def test_us_breadth_comes_from_the_lake_features_as_known_at_the_brief(tmp_path: Path) -> None:
    # 장전 KR at 23:40Z: the 22nd's breadth was derived at 22:45Z — read, the lake method's row (2.0.0)
    # over the migrated ledger's (1.0.0) at the same session.
    pre = _facts(run(tmp_path / "pre", "KR", "PRE", "2026-09-22T23:40:00Z"))
    assert pre["us_index.breadth_advances"]["value"] == 2100
    assert pre["us_index.breadth_advances"]["as_of"] == "2026-09-22"
    assert pre["us_index.breadth_above_ma50_pct"]["source"] == "lake features MKT:US"
    # 미장 장마감 at 21:10Z: the 22nd's breadth does not exist yet — no close breadth, no older value
    # passed off as the close.
    close = _facts(run(tmp_path / "close", "US", "CLOSE", "2026-09-22T21:10:00Z"))
    assert not any(f.startswith("us_index.breadth_") for f in close)


def test_no_facts_at_all_is_an_explicit_gap_brief(tmp_path: Path) -> None:
    now = _at("2026-09-22T23:40:00Z")
    out = sb.produce(tmp_path, "KR", "PRE", now, sessions=fixture_sessions,
                     feature_rows=lambda *a: [], chat=fixture_chat, model="fixture-llm")
    assert (out.status, out.exit_code) == ("NO_FACTS", 3)
    assert out.brief["explanation"] is None
    assert {g["input"] for g in out.brief["gaps"]} >= {"kr_index", "kr_runner"}


# --------------------------------------------------------------------------- the Rust runner


def _runtime(path: Path, *, version: int = 10) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        CREATE TABLE candidate_record (candidate_id TEXT PRIMARY KEY, instrument_id TEXT, state TEXT,
            entry_state TEXT, terminal_reason TEXT, created_at_ns INTEGER, ended_at_ns INTEGER, record_json TEXT);
        CREATE TABLE position_state (position_id TEXT PRIMARY KEY, account_id TEXT, instrument_id TEXT,
            lot_id TEXT, updated_at_ns INTEGER, state_json TEXT);
        CREATE TABLE open_positions (position_id TEXT PRIMARY KEY, account_id TEXT, market TEXT,
            instrument_id TEXT, qty_raw INTEGER, opened_at_ns INTEGER);
        CREATE TABLE runtime_heartbeat (writer TEXT PRIMARY KEY, sent_at_ns INTEGER);
        """
    )
    rows = [
        ("c1", "KR:005930", "SCENARIO_READY", None, _at("2026-09-22T01:00:00Z"), None),
        ("c2", "KR:000660", "OBSERVING", None, _at("2026-09-23T00:10:00Z"), None),
        ("c3", "KR:035420", "CLOSED", "STRUCTURE_LOST", _at("2026-09-21T01:00:00Z"), _at("2026-09-23T00:40:00Z")),
        ("c4", "US:NVDA", "OBSERVING", None, _at("2026-09-22T14:00:00Z"), None),
    ]
    conn.executemany(
        "INSERT INTO candidate_record VALUES (?, ?, ?, NULL, ?, ?, ?, '{}')", rows,
    )
    conn.execute("INSERT INTO position_state VALUES ('p1', 'acct-kr', 'KR:005930', 'lot-1', ?, ?)",
                 (_at("2026-09-23T00:20:00Z"), json.dumps({"phase": "OPEN"})))
    # The held lot as the runner's interest reads it (open_positions with a quantity) and its last statement.
    conn.execute("INSERT INTO open_positions VALUES ('p1', 'acct-kr', 'KR', 'KR:005930', 10, ?)",
                 (_at("2026-09-22T01:00:00Z"),))
    conn.execute("INSERT INTO runtime_heartbeat VALUES ('stock-runtime', ?)", (_at("2026-09-23T06:45:00Z"),))
    # A paper account's lot beside the Shadow book (plan/LIVE.md LIVE-13 U4): not the brief's.
    conn.execute("INSERT INTO position_state VALUES ('p2', 'KR-PAPER-1', 'KR:000660', "
                 "'lot-2#KR-PAPER-1', ?, ?)",
                 (_at("2026-09-23T00:20:00Z"), json.dumps({"phase": "OPEN"})))
    conn.execute(f"PRAGMA user_version = {version}")
    conn.commit()
    conn.close()


def _shadow_config(path: Path) -> None:
    _write(path, {"instruments": [
        {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
        {"instrument_id": "KR:000660", "venue_symbol": {"market": "KR", "symbol": "000660"}},
        {"instrument_id": "KR:035420", "venue_symbol": {"market": "KR", "symbol": "035420"}},
        {"instrument_id": "US:NVDA", "venue_symbol": {"market": "US", "symbol": "NVDA"}},
    ]})


@pytest.mark.parametrize("version", [10, 11, 16, 17])
def test_runner_state_is_read_per_market_and_never_written(tmp_path: Path, version: int) -> None:
    db = tmp_path / "rt" / "runtime.sqlite"
    config = tmp_path / "rt" / "shadow_config.json"
    _runtime(db, version=version)
    _shadow_config(config)
    before = (db.stat().st_mtime_ns, db.read_bytes())
    deployments = ((db.parent, (config,)),)
    kr = run(tmp_path / "repo", "KR", "INTRADAY", "2026-09-23T02:00:00Z", deployments=deployments)
    facts = _facts(kr)
    assert facts["kr_runner.open_candidates"]["value"] == "관찰 1건 · 시나리오 준비 1건"
    assert facts["kr_runner.ready_symbols"]["value"] == ["005930"]
    assert facts["kr_runner.new_candidates"]["value"] == ["000660"]  # created since the open
    assert facts["kr_runner.closed_candidates"]["value"] == "구조 이탈 1건"
    assert facts["kr_runner.positions"]["value"] == "보유 005930"
    assert not any("NVDA" in json.dumps(f["value"]) for f in facts.values() if f["input"] == "kr_runner")
    assert (db.stat().st_mtime_ns, db.read_bytes()) == before

    other = tmp_path / "rt2" / "runtime.sqlite"
    _runtime(other, version=8)
    _shadow_config(tmp_path / "rt2" / "shadow_config.json")
    old = run(tmp_path / "repo2", "KR", "INTRADAY", "2026-09-23T02:00:00Z",
              deployments=((other.parent, (tmp_path / "rt2" / "shadow_config.json",)),))
    assert _inputs(old)["kr_runner"]["status"] == "UNREADABLE"
    assert "판본 8" in _inputs(old)["kr_runner"]["reason"]


def test_the_job_refuses_unpaired_deployments(capsys: pytest.CaptureFixture[str]) -> None:
    import importlib.util

    script = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "market_brief.py"
    spec = importlib.util.spec_from_file_location("market_brief_job", script)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    assert module.main(["--market", "KR", "--phase", "pre", "--runtime-state", "x", "--dry-run"]) == 1
    assert "짝" in capsys.readouterr().err


def test_kr_sector_flow_facts_name_the_board_when_the_producer_gives_it(tmp_path: Path) -> None:
    """KIS 업종코드는 보드마다 따로 — 같은 이름 두 행은 생산자 board 로 갈린 라벨이 되고, board 없는 행은 이름만."""
    from stockbot.analysis.session_brief_inputs import Need, Roots, read_kr_sector_flow

    _write(tmp_path / "data" / "observe" / "sector_flow_snapshot_KR.json", {
        "schema_version": "sector_flow.v1", "market": "KR", "data_date": "2026-09-22",
        "asof": "2026-09-22T10:40:00+00:00", "source_unit": "KRW",
        "sectors": [
            {"sector": "전기·전자", "sector_code": "0013", "board": "KOSPI", "foreign_net": 3.0,
             "institution_net": 0.0, "total_net": 3.0},
            {"sector": "전기·전자", "sector_code": "1028", "board": "KOSDAQ", "foreign_net": 2.0,
             "institution_net": 0.0, "total_net": 2.0},
            {"sector": "화학", "sector_code": "0008", "foreign_net": 1.0,
             "institution_net": 0.0, "total_net": 1.0},
        ],
    })
    session = fixture_sessions("XKRX", date(2026, 9, 22), date(2026, 9, 22))[0]
    read = read_kr_sector_flow(Need.close_of(session), Roots(tmp_path), _at("2026-09-22T12:00:00Z"))
    labels = {f.fact_id: f.label for f in read.facts}
    assert labels["kr_flows.0013_foreign_net"] == "전기·전자(코스피) 외국인 순매수(2026-09-22)"
    assert labels["kr_flows.1028_foreign_net"] == "전기·전자(코스닥) 외국인 순매수(2026-09-22)"
    assert labels["kr_flows.0008_foreign_net"] == "화학 외국인 순매수(2026-09-22)"


def test_the_earnings_rows_need_the_runners_interest(tmp_path: Path) -> None:
    """kr_earnings_calendar.v2 holds every KR instrument: without the runner's deployments the brief
    picks none and says why (lead 6e 2026-10-14 - interest is the runner's own statement)."""
    close = run(tmp_path, "KR", "CLOSE", "2026-09-23T06:50:00Z")
    assert not any(f.startswith("kr_calendar.earn_") for f in _facts(close))
    assert "러너 배포 미지정" in _inputs(close)["kr_calendar"]["reason"]
