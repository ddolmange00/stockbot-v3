"""W7-3: 시나리오 표면 2-lane 분리(스캔 후보 vs 워치리스트) 계약 테스트.

export 는 origin(심볼 출처)을 각 시나리오 행의 ``lane`` 축으로 정규화하고, lane 별 honest-blank
사유를 싣는다 — 단 기존 통합 ``watching``/``entered`` 리스트와 section-level blank/error 는 하위호환
으로 보존한다(현 소비자[dashboard·surface_reader·telegram] 무회귀). origin 은 다른 coder 가 병렬
구현한 ScenarioRecord 필드로, 부재/미지 값은 forward-compatible 하게 scan lane 으로 접힌다.
"""
from __future__ import annotations

from stockbot.entry.watch.models import Archetype
from stockbot.scenario.scenario_queue import ScenarioRecord
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.surface import surface_export


def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _scenario(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "value_pullback_buy",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,
        "entry2": 95.0,
        "stop": 90.0,
        "candidate_view": _view("005930"),
        "target": 120.0,
        "style": "DAY",
    }
    base.update(over)
    return ScenarioRecord(**base)


# ① origin=watchlist 레코드 → watchlist lane ─────────────────────────────────────────
def test_watchlist_origin_maps_to_watchlist_lane():
    rec = _scenario(symbol="005930", origin="watchlist")
    sec = surface_export.build_scenarios_section([rec], [])
    (w,) = sec["watching"]
    assert w["origin"] == "watchlist"
    assert w["lane"] == "watchlist"
    # 이 lane 은 채워졌으니 honest-blank 없음, scan lane 은 0건 사유.
    assert sec["lane_blank_reasons"]["watchlist"] is None
    assert sec["lane_blank_reasons"]["scan"] == "스캔 후보 시나리오 0건(정상)."


def test_scan_origin_maps_to_scan_lane():
    rec = _scenario(symbol="005930", origin="scan")
    sec = surface_export.build_scenarios_section([rec], [])
    (w,) = sec["watching"]
    assert w["origin"] == "scan"
    assert w["lane"] == "scan"
    assert sec["lane_blank_reasons"]["scan"] is None
    # watchlist_count 미지(빌더 인자 부재) → 중립 문구로 하향(등록/미성숙 단정 회피).
    assert sec["lane_blank_reasons"]["watchlist"] == "워치리스트 시나리오 0건(정상)."


# ② origin 부재/미지 값 → scan lane(하위·상위 호환) ──────────────────────────────────
def test_missing_origin_defaults_to_scan_lane():
    # origin 미지정 = ScenarioRecord 기본 "scan" → _scenario_view lane == "scan"(하위호환 구 레코드 미러).
    rec = _scenario(symbol="005930")
    view = surface_export._scenario_view(rec, {})
    assert view["origin"] == "scan"
    assert view["lane"] == "scan"


def test_unknown_origin_value_folds_to_scan_lane():
    # origin 도메인 밖 값을 흉내내는 opaque 스텁(_scenario_lane 은 rec.origin 만 읽음).
    class _Stub:
        origin = "some_future_lane"

    assert surface_export._scenario_lane(_Stub()) == "scan"

    class _NoOrigin:
        pass

    assert surface_export._scenario_lane(_NoOrigin()) == "scan"


# ③ 빈 lane blank_reason 정직 표기 ──────────────────────────────────────────────────
def test_empty_lanes_honest_blank_reasons():
    sec = surface_export.build_scenarios_section([], [])
    assert sec["lane_blank_reasons"]["scan"] == "스캔 후보 시나리오 0건(정상)."
    # watchlist_count 미지 → 중립 문구(과단정 회피).
    assert sec["lane_blank_reasons"]["watchlist"] == "워치리스트 시나리오 0건(정상)."
    # section-level blank_reason(전체 0건) 도 하위호환 보존, error 없음.
    assert sec["blank_reason"] is not None
    assert sec["error"] is None


# ③b 워치 lane blank 문구 = 등록 수 기반 분기(과단정 회피) ─────────────────────────────
def test_watchlist_lane_blank_varies_by_registration_count():
    # 등록 0건 = 감시 종목 자체 부재(셋업이 없는 게 아님) → "등록 0건".
    sec0 = surface_export.build_scenarios_section([], [], watchlist_count=0)
    assert sec0["lane_blank_reasons"]["watchlist"] == "워치리스트 등록 0건(정상)."
    # 등록 有·시나리오 0 = 셋업 미성숙(시나리오 미형성).
    sec1 = surface_export.build_scenarios_section([], [], watchlist_count=3)
    assert sec1["lane_blank_reasons"]["watchlist"] == "워치 종목 셋업 미성숙(정상 — 시나리오 미형성)."
    # 미지(None) = 중립 하향.
    secn = surface_export.build_scenarios_section([], [], watchlist_count=None)
    assert secn["lane_blank_reasons"]["watchlist"] == "워치리스트 시나리오 0건(정상)."
    # 워치 lane 이 채워지면 count 무관하게 blank 없음.
    watch_rec = _scenario(symbol="000660", candidate_view=_view("000660"), origin="watchlist")
    secp = surface_export.build_scenarios_section([watch_rec], [], watchlist_count=0)
    assert secp["lane_blank_reasons"]["watchlist"] is None


def test_both_lanes_populated_no_blank():
    scan_rec = _scenario(symbol="005930", origin="scan")
    watch_rec = _scenario(symbol="000660", candidate_view=_view("000660"), origin="watchlist")
    sec = surface_export.build_scenarios_section([scan_rec], [watch_rec])
    assert sec["lane_blank_reasons"]["scan"] is None
    assert sec["lane_blank_reasons"]["watchlist"] is None
    # entered 리스트의 watchlist 행도 lane 집계에 포함(watching+entered 통합).
    assert sec["entered"][0]["lane"] == "watchlist"


# ④ 기존 스키마 키 보존(하위호환 소비자 무회귀) ────────────────────────────────────
def test_backward_compat_schema_keys_preserved():
    rec = _scenario(symbol="005930", origin="watchlist")
    sec = surface_export.build_scenarios_section([rec], [])
    # 기존 통합 리스트/사유 키 그대로 존재(surface_reader offline 스냅샷·dashboard KPI·telegram 무회귀).
    for key in ("watching", "entered", "blank_reason", "error"):
        assert key in sec
    (w,) = sec["watching"]
    # 기존 행 필드(2단 라벨·좌표·상태·template)도 유지 — origin/lane 은 순수 additive.
    for key in (
        "symbol", "scan_strategy", "entry_strategy", "state", "entry1", "entry2",
        "stop", "target", "scenario_template_id", "current_price",
    ):
        assert key in w
