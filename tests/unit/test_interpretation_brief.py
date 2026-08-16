"""interpretation_brief(로컬 LLM 해석 브리핑) — 스키마 검증·환각 차단·fingerprint 캐시·투영."""
from __future__ import annotations

import json
from datetime import UTC, datetime

from trade.observe.market_context.interpretation_brief import (
    INTERPRETATION_FILENAME,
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

    b = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert b is not None and b["market_thesis"].startswith("코스피")
    assert len(b["news_notes"]) == 1  # 환각 뉴스 차단
    assert b["news_notes"][0]["headline"] == "Iran hits Gulf states after strikes"
    assert b["kr_news_notes"][0]["title"] == "삼성전자 신규 수주"
    assert b["model"] and b["source_fingerprint"]
    # 같은 fingerprint = 재생성 0
    refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert len(calls) == 1
    # 스캔 갱신(fingerprint 변경) = 재생성
    _write_snap(tmp_path, _snapshot(created="2026-07-19T02:00:00+00:00"))
    refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert len(calls) == 2


def test_live_timestamp_only_refresh_is_coalesced_but_scan_change_is_immediate(tmp_path):
    snap = _snapshot()
    snap["us_market"]["futures_live"] = {"fetched_at_utc": "2026-07-19T01:00:00Z"}
    obs = _write_snap(tmp_path, snap)
    calls = []

    def gen(model, facts):
        calls.append(model)
        return {"market_thesis": "정상 해석."}

    first = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert first is not None and first["structural_fingerprint"]

    snap["us_market"]["futures_live"]["fetched_at_utc"] = "2026-07-19T01:01:00Z"
    _write_snap(tmp_path, snap)
    kept = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert kept == first
    assert len(calls) == 1

    snap["candidates"]["created_at_utc"] = "2026-07-19T02:00:00+00:00"
    _write_snap(tmp_path, snap)
    refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert len(calls) == 2


def test_illegal_output_dropped_keeps_old(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())
    ok = refresh_interpretation_brief(tmp_path, obs, now=_NOW,
                                      generate_fn=lambda m, f: {"market_thesis": "정상 해석."})
    assert ok is not None
    # 다음 사이클: LLM 이 스키마 밖 출력 → 전체 드롭·구 브리핑 유지
    _write_snap(tmp_path, _snapshot(created="2026-07-19T03:00:00+00:00"))
    kept = refresh_interpretation_brief(tmp_path, obs, now=_NOW,
                                        generate_fn=lambda m, f: "그냥 문자열")
    assert kept is not None and kept["market_thesis"] == "정상 해석."


def test_generator_exception_fail_soft(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())

    def boom(m, f):
        raise RuntimeError("ollama down")

    assert refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=boom) is None
    assert not (tmp_path / INTERPRETATION_FILENAME).exists()


def test_surface_export_projects_interpretation(tmp_path):
    from trade.infra import surface_export
    (tmp_path / "interpretation_brief.json").write_text(json.dumps({
        "market_thesis": "해석A", "us_impact_on_kr": "함의B",
        "news_notes": [{"headline": "h", "why_matters": "w", "kr_impact": "k", "extra": "DROP"}],
        "kr_news_notes": [{"title": "t", "implication": "i"}],
        "caveats": "c", "model": "qwen2.5:7b", "generated_at_utc": "x", "kst_date": "2026-07-19",
    }, ensure_ascii=False), encoding="utf-8")
    sec = surface_export._read_interpretation(tmp_path)
    assert sec["market_thesis"] == "해석A" and sec["news_notes"][0]["kr_impact"] == "k"
    assert "extra" not in json.dumps(sec)
    assert sec["blank_reason"] is None
    # 부재 = honest blank
    blank = surface_export._read_interpretation(tmp_path / "none")
    assert blank["market_thesis"] is None and blank["blank_reason"]


def test_kr_notes_bind_symbol_and_severity(tmp_path):
    obs = _write_snap(tmp_path, _snapshot())

    def gen(model, facts):
        return {"market_thesis": "t.",
                "kr_news_notes": [{"title": "삼성전자 신규 수주", "implication": "i",
                                    "severity": 0.7},
                                   {"title": "삼성전자 신규 수주", "implication": "bad",
                                    "severity": 7.0}]}  # 범위 밖 = None

    b = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    n0 = b["kr_news_notes"][0]
    assert n0["symbol"] == "005930" and n0["severity"] == 0.7
    assert b["kr_news_notes"][1]["severity"] is None


def test_load_severity_map(tmp_path):
    from trade.observe.market_context.interpretation_brief import load_severity_map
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

    b = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert b["kr_sector_hints"] == [
        {"sector": "에너지", "direction": "약세"}, {"sector": "은행", "direction": "강세"}]
    from trade.observe.market_context.interpretation_brief import load_caution_sectors
    # 약세만(강등 only — 강세 힌트 미소비 = 격상 금지)
    assert load_caution_sectors(tmp_path / INTERPRETATION_FILENAME) == frozenset({"에너지"})


def test_compute_morning_sector_caution_branches():
    from datetime import UTC, datetime

    from trade.observe.market_context.interpretation_brief import compute_morning_sector_caution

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
    from trade.observe.market_context import interpretation_brief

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
        tmp_path, obs, now=_NOW, generate_fn=interpretation_brief._default_generate,
    )

    schema = seen["format"]
    assert schema["type"] == "object"
    assert schema["properties"]["news_notes"]["items"]["properties"]["headline"]["enum"] == [
        "Iran hits Gulf states after strikes",
    ]
    assert schema["properties"]["kr_news_notes"]["items"]["properties"]["title"]["enum"] == [
        "삼성전자 신규 수주",
    ]
    assert schema["properties"]["kr_sector_hints"]["items"]["properties"]["sector"]["enum"] == [
        "에너지", "은행",
    ]
    assert schema["properties"]["add_caution"] == {"type": "boolean"}
    assert brief is not None and brief["market_thesis"] == "t."


def test_schema_locks_empty_pools_to_zero_items():
    from trade.observe.market_context.interpretation_brief import output_schema_for

    schema = output_schema_for({})

    for key in ("news_notes", "kr_news_notes", "kr_sector_hints"):
        assert schema["properties"][key]["maxItems"] == 0


def test_ambiguous_title_prefix_dropped(tmp_path):
    # safety-audit R1 봉합: 40자 접두 공유 제목 2개 → 모호 = 드롭(오바인딩 차단)·정확 일치는 통과.
    shared = "[특징주] 반도체 관련주 일제히 강세 지속되며 상승 흐름 이어가" # 40자+ 공유 접두
    snap = _snapshot()
    snap["candidates"]["news_digest"] = [
        {"symbol": "005930", "title": shared + " 삼성전자", "tags": []},
        {"symbol": "000660", "title": shared + " SK하이닉스", "tags": []},
    ]
    obs = _write_snap(tmp_path, snap)

    def gen(model, facts):
        return {"market_thesis": "t.",
                "kr_news_notes": [
                    {"title": shared + " 다른꼬리", "implication": "i", "severity": 0.9},  # 모호 → 드롭
                    {"title": shared + " 삼성전자", "implication": "i", "severity": 0.5},  # 정확 → 통과
                ]}

    b = refresh_interpretation_brief(tmp_path, obs, now=_NOW, generate_fn=gen)
    assert len(b["kr_news_notes"]) == 1
    assert b["kr_news_notes"][0]["symbol"] == "005930" and b["kr_news_notes"][0]["severity"] == 0.5
