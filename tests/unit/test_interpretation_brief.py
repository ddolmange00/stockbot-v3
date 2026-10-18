"""interpretation_brief(로컬 LLM 해석 브리핑) — 스키마 검증·환각 차단·fingerprint 캐시·투영."""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.analysis.interpretation_brief import (
    INTERPRETATION_FILENAME,
    NAVER_NEWS_EXCLUDED,
    _facts_from_snapshot,
    _fingerprint,
    _structural_fingerprint,
    refresh_interpretation_brief,
)

_NOW = datetime(2026, 7, 19, 1, 0, tzinfo=UTC)


def _snapshot(created="2026-07-19T00:00:00+00:00") -> dict:
    return {
        "candidates": {
            "created_at_utc": created,
            "top": [{"symbol": "005930", "scan_strategy": "SWING_BREAKOUT", "sector_rs_flag": "LEADING"}],
            "news_digest": [{"symbol": "005930", "title": "삼성전자 신규 수주", "tags": ["CATALYST_ORDER_WIN"]}],
            "market_context": {"kospi": {"trend_state": "bull", "volatility_state": "panic",
                                          "composite_regime": "bull_panic", "posture": "correction_in_uptrend"}},
        },
        "us_market": {"kst_date": "2026-07-19",
                      "quotes": [{"label": "S&P500(SPY)", "change_pct": -0.99}],
                      "sectors": [{"label": "에너지", "change_pct": 1.2}],
                      "news": [{"headline": "Iran hits Gulf states after strikes", "summary": "geo"}]},
    }


def _analysis(symbol: str, market: str, news: list[dict]) -> dict:
    """One stored company analysis as the snapshot carries it (``company_analysis.items[]``)."""
    return {"symbol": symbol, "market": market, "full": {"news": news}}


def _write_snap(tmp_path, snap):
    obs = tmp_path / "observe"
    obs.mkdir(exist_ok=True)
    (obs / "surface_snapshot.json").write_text(
        json.dumps(snap, ensure_ascii=False), encoding="utf-8"
    )
    return obs


def test_generates_validates_and_caches(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())
    calls = []

    def gen(model, facts):
        calls.append(model)
        return {
            "market_thesis": "코스피는 장기 추세 위지만 패닉 변동성 급락 국면.",
            "us_impact_on_kr": "에너지 강세·지정학 뉴스로 국장 에너지/방산 관심.",
            "news_notes": [
                {"headline": "Iran hits Gulf states after strikes", "why_matters": "유가·지정학", "kr_impact": "에너지·방산 강세 소지"},
                {"headline": "완전히 지어낸 뉴스", "why_matters": "x", "kr_impact": "y"},  # 환각 → 드롭
            ],
            "kr_news_notes": [{"title": "삼성전자 신규 수주", "implication": "수주 모멘텀 관측 강화"}],
            "caveats": "7B 로컬 해석 — 참고용.",
        }

    b = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert b is not None and b["market_thesis"].startswith("코스피")
    assert len(b["news_notes"]) == 1  # 환각 뉴스 차단
    assert b["news_notes"][0]["headline"] == "Iran hits Gulf states after strikes"
    # K1: the scan's news_digest is Naver News Search - not in the pool, so the note is dropped and
    # the brief says why the KR news side is empty.
    assert b["kr_news_notes"] == []
    assert b["kr_news_blank_reason"] == NAVER_NEWS_EXCLUDED
    assert b["model"] and b["source_fingerprint"]
    # 같은 fingerprint = 재생성 0
    refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert len(calls) == 1
    # 스캔 갱신(fingerprint 변경) = 재생성
    _write_snap(tmp_path, _snapshot(created="2026-07-19T02:00:00+00:00"))
    refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert len(calls) == 2


def test_live_timestamp_only_refresh_is_coalesced_but_scan_change_is_immediate(tmp_path):
    snap = _snapshot()
    snap["us_market"]["futures_live"] = {"fetched_at_utc": "2026-07-19T01:00:00Z"}
    obs = _write_snap(tmp_path, snap)
    calls = []

    def gen(model, facts):
        calls.append(model)
        return {"market_thesis": "정상 해석."}

    first = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert first is not None and first["structural_fingerprint"]

    snap["us_market"]["futures_live"]["fetched_at_utc"] = "2026-07-19T01:01:00Z"
    _write_snap(tmp_path, snap)
    kept = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert kept == first
    assert len(calls) == 1

    snap["candidates"]["created_at_utc"] = "2026-07-19T02:00:00+00:00"
    _write_snap(tmp_path, snap)
    refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert len(calls) == 2


def test_kr_live_axes_participate_in_fingerprint() -> None:
    snap = _snapshot()
    snap["kr_index_live"] = {
        "index": {"fetched_at_utc": "2026-08-21T04:19:00+09:00", "rows": []},
        "kosdaq": {"fetched_at_utc": "2026-08-21T04:19:00+09:00", "rows": []},
        "sectors": {"fetched_at_utc": "2026-08-21T04:19:00+09:00", "rows": []},
    }
    before = _fingerprint(snap, "2026-08-21")
    snap["kr_index_live"]["index"]["fetched_at_utc"] = "2026-08-21T04:20:00+09:00"
    assert _fingerprint(snap, "2026-08-21") != before


def test_naver_news_is_never_an_ai_fact_nor_a_cache_key() -> None:
    """K1 (NAVER API terms 2.3: no AI input): the KR market feed, the scan's news_digest and KR
    company-analysis news (all Naver News Search) stay out of the facts and the fingerprints; a
    non-Naver company-analysis row (US, Finnhub) is still a fact."""
    snap = _snapshot()
    before = _fingerprint(snap, "2026-08-23")
    structural_before = _structural_fingerprint(snap, "2026-08-23", "knowledge")
    snap["kr_market_news"] = {
        "generated_at_utc": "2026-08-23T00:20:00+00:00",
        "rows": [{"topic": "FX", "title": "합성 환율 제목", "published_at": "2026-08-23T09:15:00+09:00"}],
    }
    assert _fingerprint(snap, "2026-08-23") == before  # the Naver feed is no input, no cache key
    assert _structural_fingerprint(snap, "2026-08-23", "knowledge") == structural_before
    snap["company_analysis"] = {"items": [
        _analysis("005930", "KR", [{"title": "합성 KR 종목 제목", "source": "naver_news_search",
                                    "published_at": "2026-08-23T08:00:00+09:00"}]),
        _analysis("NVDA", "US", [{"title": "Synthetic US headline", "source": "Yahoo",
                                  "published_at": "2026-08-23T01:00:00+00:00"}]),
    ]}

    facts = _facts_from_snapshot(snap)

    assert facts is not None
    assert [row["title"] for row in facts["국장_뉴스"]] == ["Synthetic US headline"]
    assert facts["국장_뉴스_제외"] == NAVER_NEWS_EXCLUDED


def test_price_flow_date_mismatch_invalidates_advisor_cache_and_is_explicit_fact() -> None:
    snap = _snapshot()
    snap["market_flow_analysis"] = {
        "status": "OBSERVED", "data_date": "2026-08-20",
        "rows": [{"sector": "전기·전자", "signal": "PRICE_FLOW_CONFIRMATION"}],
    }
    before = _fingerprint(snap, "2026-08-21")
    structural_before = _structural_fingerprint(snap, "2026-08-21", "knowledge")
    snap["market_flow_analysis"] = {
        "status": "SOURCE_DATE_MISMATCH", "data_date": "2026-08-20",
        "price_date": "2026-08-21", "flow_date": "2026-08-20", "rows": [],
        "blank_reason": "가격과 수급 기준일 불일치",
    }

    assert _fingerprint(snap, "2026-08-21") != before
    assert _structural_fingerprint(snap, "2026-08-21", "knowledge") != structural_before
    facts = _facts_from_snapshot(snap)
    assert facts is not None
    assert facts["섹터_가격수급_결합"] == []
    assert facts["섹터_가격수급_상태"] == {
        "status": "SOURCE_DATE_MISMATCH",
        "price_date": "2026-08-21",
        "flow_date": "2026-08-20",
        "blank_reason": "가격과 수급 기준일 불일치",
    }


def test_strong_kr_close_cannot_be_described_as_broad_weakness(tmp_path) -> None:
    snap = _snapshot()
    snap["briefing_session"] = {"session_date": "2026-08-20"}
    snap["kr_index_live"] = {
        "index": {"fetched_at_utc": "2026-08-21T04:19:00+09:00", "rows": [
            {"name": "종합", "change_pct": 5.89},
        ]},
        "kosdaq": {"rows": [{"name": "코스닥 종합", "change_pct": 1.99}]},
        "sectors": {"rows": [
            {"code": "0013", "name": "전기·전자", "change_pct": 9.19},
            {"code": "0027", "name": "제조", "change_pct": 7.10},
        ]},
    }
    snap["market_flow_analysis"] = {"data_date": "2026-08-20", "rows": [{
        "sector": "전기·전자", "return_pct": 9.18, "total_net": 1_362_991,
        "signal": "PRICE_FLOW_CONFIRMATION",
    }]}
    obs = _write_snap(tmp_path, snap)
    brief = refresh_interpretation_brief(
        tmp_path,
        obs,
        knowledge_root=tmp_path / "knowledge",
        now=_NOW,
        generate_fn=lambda _model, _facts: {"market_thesis": "국장은 전반 약세 국면입니다."},
    )

    assert brief is not None
    assert "KOSPI +5.89%" in brief["market_thesis"]
    assert "동반 강세" in brief["market_thesis"]
    assert "전기·전자(+9.18%, 외국인+기관 +1.36조원 순유입)" in brief["market_thesis"]
    assert "약세 국면" not in brief["market_thesis"]


def test_context_summaries_cannot_claim_input_is_missing_when_rows_exist(tmp_path) -> None:
    snap = _snapshot()
    snap["market_flow_analysis"] = {"data_date": "2026-08-20", "rows": [{
        "sector": "전기·전자", "return_pct": 9.18, "total_net": 1_362_991,
        "signal": "PRICE_FLOW_CONFIRMATION",
    }]}
    snap["tokenized_markets"] = {"as_of": "2026-08-20T22:00:00+00:00", "rows": [{
        "display_name": "COINX", "symbol": "COINXUSDT", "change_24h_pct": 4.21,
        "product_kind": "BACKED_EQUITY_TOKEN_SPOT", "shareholder_rights": False,
    }]}
    obs = _write_snap(tmp_path, snap)

    brief = refresh_interpretation_brief(
        tmp_path, obs, knowledge_root=tmp_path / "knowledge",
        now=_NOW, generate_fn=lambda _model, _facts: {
            "market_thesis": "국장 사실을 확인했다.",
            "flow_summary": "입력에 없음",
            "external_products_summary": "상품이 움직였다.",
        },
    )

    assert brief is not None
    assert "전기·전자" in brief["flow_summary"] and "+9.18%" in brief["flow_summary"]
    assert "COINX +4.21%" in brief["external_products_summary"]


def test_illegal_output_dropped_keeps_old(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())
    ok = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW,
                                      generate_fn=lambda m, f: {"market_thesis": "정상 해석."})
    assert ok is not None
    # 다음 사이클: LLM 이 스키마 밖 출력 → 전체 드롭·구 브리핑 유지
    _write_snap(tmp_path, _snapshot(created="2026-07-19T03:00:00+00:00"))
    kept = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW,
                                        generate_fn=lambda m, f: "그냥 문자열")
    assert kept is not None and kept["market_thesis"] == "정상 해석."


def test_generator_exception_fail_soft(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())

    def boom(m, f):
        raise RuntimeError("ollama down")

    assert refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=boom) is None
    assert not (tmp_path / INTERPRETATION_FILENAME).exists()


def test_kr_notes_bind_symbol_and_severity(tmp_path):
    snap = _snapshot()
    snap["company_analysis"] = {"items": [_analysis("NVDA", "US", [
        {"title": "Synthetic order win", "source": "Yahoo", "published_at": "2026-07-19T00:00:00+00:00"},
    ])]}
    obs = _write_snap(tmp_path, snap)

    def gen(model, facts):
        return {"market_thesis": "t.",
                "kr_news_notes": [{"title": "Synthetic order win", "implication": "i",
                                    "severity": 0.7},
                                   {"title": "Synthetic order win", "implication": "bad",
                                    "severity": 7.0}]}  # 범위 밖 = None

    b = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    n0 = b["kr_news_notes"][0]
    assert n0["symbol"] == "NVDA" and n0["severity"] == 0.7
    assert b["kr_news_notes"][1]["severity"] is None
    assert b["kr_news_blank_reason"] is None


def test_load_severity_map(tmp_path):
    from stockbot.analysis.interpretation_brief import load_severity_map
    p = tmp_path / "interpretation_brief.json"
    p.write_text(json.dumps({"kr_news_notes": [
        {"symbol": "005930", "severity": 0.7},
        {"symbol": "005930", "severity": 0.3},   # max 승
        {"symbol": "000660", "severity": 1.5},   # 범위 밖 드롭
        {"symbol": "", "severity": 0.5},
    ]}))
    m = load_severity_map(p)
    assert m == {"005930": 0.7}
    assert load_severity_map(None) == {}
    assert load_severity_map(tmp_path / "nope.json") == {}


def test_sector_hints_membership_and_caution_loader(tmp_path):
    snap = _snapshot()
    snap["sector_rs"] = {"sectors": [{"sector": "에너지"}, {"sector": "은행"}]}
    obs = _write_snap(tmp_path, snap)

    def gen(model, facts):
        assert "국장_섹터명단" in facts and "에너지" in facts["국장_섹터명단"]
        return {"market_thesis": "t.",
                "kr_sector_hints": [
                    {"sector": "에너지", "direction": "약세"},
                    {"sector": "은행", "direction": "강세"},
                    {"sector": "존재하지않는섹터", "direction": "약세"},  # 명단 밖 = 드롭
                    {"sector": "에너지", "direction": "옆세"},           # 방향 불량 = 드롭
                ]}

    b = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert b["kr_sector_hints"] == [
        {"sector": "에너지", "direction": "약세"}, {"sector": "은행", "direction": "강세"}]
    from stockbot.analysis.interpretation_brief import load_caution_sectors
    # 약세만(강등 only — 강세 힌트 미소비 = 격상 금지)
    assert load_caution_sectors(tmp_path / INTERPRETATION_FILENAME) == frozenset({"에너지"})


def test_compute_morning_sector_caution_branches():
    from datetime import UTC, datetime

    from stockbot.analysis.interpretation_brief import compute_morning_sector_caution

    class _Sig:
        sector = "에너지"

    class _Lk:
        def get_sector_rs(self, s):
            return _Sig()

    morning = datetime(2026, 7, 20, 0, 10, tzinfo=UTC)   # KST 09:10 (창 안)
    late = datetime(2026, 7, 20, 2, 0, tzinfo=UTC)       # KST 11:00 (창 밖)
    cs = frozenset({"에너지"})
    assert compute_morning_sector_caution("A", now=morning, enabled=True,
                                          caution_sectors=cs, sector_rs_lookup=_Lk()) is True
    assert compute_morning_sector_caution("A", now=late, enabled=True,
                                          caution_sectors=cs, sector_rs_lookup=_Lk()) is False
    assert compute_morning_sector_caution("A", now=morning, enabled=False,
                                          caution_sectors=cs, sector_rs_lookup=_Lk()) is False
    assert compute_morning_sector_caution("A", now=morning, enabled=True,
                                          caution_sectors=frozenset(), sector_rs_lookup=_Lk()) is False
    assert compute_morning_sector_caution("A", now=morning, enabled=True,
                                          caution_sectors=cs, sector_rs_lookup=None) is False


def test_ollama_call_binds_input_pools_as_json_schema_enums(tmp_path, monkeypatch):
    from stockbot.analysis import interpretation_brief

    snap = _snapshot()
    snap["sector_rs"] = {"sectors": [{"sector": "에너지"}, {"sector": "은행"}]}
    obs = _write_snap(tmp_path, snap)
    seen: dict = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {
                "message": {"content": json.dumps({
                    "market_thesis": "t.", "us_impact_on_kr": "u.",
                    "news_notes": [], "kr_news_notes": [], "caveats": "c.",
                    "add_caution": False, "kr_sector_hints": [],
                }, ensure_ascii=False)},
                "prompt_eval_count": 3000,
            }

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(interpretation_brief.httpx, "post", fake_post)
    brief = refresh_interpretation_brief(
        tmp_path, obs, knowledge_root=tmp_path / "knowledge",
        now=_NOW, generate_fn=interpretation_brief._default_generate,
    )

    schema = seen["format"]
    assert schema["type"] == "object"
    assert schema["properties"]["news_notes"]["items"]["properties"]["headline"]["enum"] == [
        "Iran hits Gulf states after strikes",
    ]
    # The only KR news in the snapshot is the scan's Naver news_digest: no pool, zero items (K1).
    assert schema["properties"]["kr_news_notes"]["maxItems"] == 0
    assert schema["properties"]["kr_sector_hints"]["items"]["properties"]["sector"]["enum"] == [
        "에너지", "은행",
    ]
    assert schema["properties"]["add_caution"] == {"type": "boolean"}
    assert brief is not None and brief["market_thesis"] == "t."


def test_schema_locks_empty_pools_to_zero_items():
    from stockbot.analysis.interpretation_brief import output_schema_for

    schema = output_schema_for({})

    for key in ("news_notes", "kr_news_notes", "kr_sector_hints"):
        assert schema["properties"][key]["maxItems"] == 0


def test_ambiguous_title_prefix_dropped(tmp_path):
    # safety-audit R1 봉합: 40자 접두 공유 제목 2개 → 모호 = 드롭(오바인딩 차단)·정확 일치는 통과.
    shared = "Synthetic chip stocks extend their rally for a third session as"  # 40자+ 공유 접두
    snap = _snapshot()
    snap["company_analysis"] = {"items": [
        _analysis("NVDA", "US", [{"title": shared + " NVDA", "source": "Yahoo",
                                  "published_at": "2026-07-19T00:00:00+00:00"}]),
        _analysis("AMD", "US", [{"title": shared + " AMD", "source": "Yahoo",
                                 "published_at": "2026-07-19T00:00:00+00:00"}]),
    ]}
    obs = _write_snap(tmp_path, snap)

    def gen(model, facts):
        return {"market_thesis": "t.",
                "kr_news_notes": [
                    {"title": shared + " 다른꼬리", "implication": "i", "severity": 0.9},  # 모호 → 드롭
                    {"title": shared + " NVDA", "implication": "i", "severity": 0.5},  # 정확 → 통과
                ]}

    b = refresh_interpretation_brief(tmp_path, obs, knowledge_root=tmp_path / "knowledge", now=_NOW, generate_fn=gen)
    assert len(b["kr_news_notes"]) == 1
    assert b["kr_news_notes"][0]["symbol"] == "NVDA" and b["kr_news_notes"][0]["severity"] == 0.5
