"""DK-17 국면 포트폴리오 플랜 — 순수 빌더 + 글루(영속·판정 원장) 계약 테스트.

핵심 잠금: ①판정은 소비만(재판정 0 — market_context 값이 그대로 플랜에 실림) ②결측 정직
(중립 날조 금지 — vol 결측은 보수 밴드 + 각인, trend 결측은 DEGRADED) ③공격 성향 플레이북
(owner 2026-09-03 — 방어 기본값 금지·bear×panic 에도 공격 예산 유지) ④판정 원장 append-only·
중복 등록 금지(측정 사전 등록) ⑤ADVISORY_ONLY 각인.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.portfolio.regime_plan import (
    REGIME_PLAYBOOK,
    build_regime_plan,
    judgment_row,
    resolve_targets,
)
from stockbot.portfolio.regime_plan_runner import run_regime_plan
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.env_loader import Settings

_NOW = "2026-09-03T00:00:00+00:00"


def _mc(trend="bull", vol="normal", **over):
    board = {
        "trend_state": trend, "volatility_state": vol,
        "composite_regime": f"{trend}_{vol}", "effective_manage_regime": trend,
        "posture": "confirmed", "breadth_state": "broad", "confidence": 0.8,
    }
    board.update(over)
    return {"kospi": board, "asof_session": "2026-09-02",
            "source": {"kind": None}, "blank_reason": None}


# ── 플레이북 불변식 ───────────────────────────────────────────────────────────
def test_playbook_cells_sum_to_100_and_keep_attack_budget_everywhere():
    """공격 성향 계약: 전 칸 합 100 · 최악 국면(bear×panic)에도 공격 예산 > 0(반등 대기 예산) ·
    강세 정상 변동성에서 공격이 절대 우위(방어형 정적 배분표 금지)."""
    for (trend, vol), t in REGIME_PLAYBOOK.items():
        assert t.attack_pct + t.core_pct + t.cash_pct == 100, (trend, vol)
        assert t.attack_pct > 0, f"공격 예산 0 금지: {(trend, vol)}"
    assert REGIME_PLAYBOOK[("bull", "normal")].attack_pct >= 60
    assert REGIME_PLAYBOOK[("bear", "panic")].cash_pct >= 50  # 투매에선 현금이 최대 슬리브
    # 같은 추세에서 변동성 악화는 공격을 늘리지 않는다(vol-targeting 방향 단조성).
    for trend in ("bull", "sideways", "bear"):
        assert (REGIME_PLAYBOOK[(trend, "normal")].attack_pct
                >= REGIME_PLAYBOOK[(trend, "elevated")].attack_pct
                >= REGIME_PLAYBOOK[(trend, "panic")].attack_pct)


def test_resolve_targets_honest_on_missing_inputs():
    # trend 결측 = 판정 불가(배치 제안 없음 — 중립 배치 날조 금지)
    t, band, reason = resolve_targets(None, "normal")
    assert t is None and band is None and "결측" in reason
    # vol 결측 = 보수 밴드(elevated) 대체 + 각인(normal 가정 날조 금지)
    t2, band2, note2 = resolve_targets("bull", None)
    assert t2 == REGIME_PLAYBOOK[("bull", "elevated")]
    assert band2 == "elevated" and "보수 밴드" in note2
    # calm 은 normal 밴드로 접힌다
    t3, _band3, note3 = resolve_targets("sideways", "calm")
    assert t3 == REGIME_PLAYBOOK[("sideways", "normal")] and note3 is None


# ── 플랜 빌더 ────────────────────────────────────────────────────────────────
def _cand_doc():
    return {"trading_date": "2026-09-02", "candidates": [
        {"symbol": "005930", "rank": 2, "candidate_types": ["RVOL_SPIKE"]},
        {"symbol": "000660", "rank": 1, "candidate_types": ["SWING_BREAKOUT", "LEVEL_NEAR"]},
    ]}


def _core_doc():
    return {"screen_date": "2026-09-01", "rows": [
        {"symbol": "035420", "name": "NAVER", "composite_score": 91.2},
        {"symbol": "005380", "name": "현대차", "composite_score": 95.0},
    ]}


def _upcoming(prob=None):
    row = {"event_id": "US:BLS:NFP:2026-09-04", "scheduled_at_utc": "2026-09-04T12:30:00Z",
           "survey_consensus": 55.0, "actual": None,
           "macro_predictions": ([{"probability": prob}] if prob is not None else [])}
    return [row]


def test_build_plan_consumes_regime_verbatim_and_orders_picks():
    plan = build_regime_plan(
        market_context=_mc("bull", "normal"), candidate_doc=_cand_doc(),
        core_doc=_core_doc(), upcoming_events=_upcoming(),
        trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    assert plan["schema_version"] == "regime_plan.v1"
    assert plan["execution_authority"] == "ADVISORY_ONLY"
    assert plan["status"] == "OK"
    # 판정 verbatim 소비(재판정 0)
    assert plan["regime"]["trend_state"] == "bull"
    assert plan["regime"]["composite_regime"] == "bull_normal"
    assert plan["regime"]["asof_session"] == "2026-09-02"
    assert plan["targets"] == REGIME_PLAYBOOK[("bull", "normal")].to_dict()
    # 픽 정렬: 공격 = rank 오름차순 · 코어 = composite 내림차순(소스 랭킹 재사용)
    atk = plan["picks"]["attack"]["rows"]
    assert [r["symbol"] for r in atk] == ["000660", "005930"]
    core = plan["picks"]["core"]["rows"]
    assert [r["symbol"] for r in core] == ["005380", "035420"]
    # 전이 트리거는 플레이북 diff 자동 산출 — bull×normal 은 상향 추세 트리거가 없다(최상단)
    whens = [t["when"] for t in plan["triggers"]]
    assert any("bull→sideways" in w for w in whens)
    assert any("normal→elevated" in w for w in whens)
    assert not any("→bull 전환" in w for w in whens)
    # 측정 사전 등록 계약
    m = plan["measurement"]
    assert m["horizons_sessions"] == [5, 21] and m["judgment_id"].startswith("rj-")
    assert "미구현" in m["settlement_blank_reason"]


def test_build_plan_degraded_when_regime_unknown_and_blank_sources_honest():
    plan = build_regime_plan(
        market_context={}, candidate_doc=None, core_doc=None, upcoming_events=None,
        trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    assert plan["status"] == "DEGRADED_REGIME_UNKNOWN"
    assert plan["targets"] is None and plan["triggers"] == []
    assert plan["picks"]["attack"]["blank_reason"]
    assert plan["picks"]["core"]["blank_reason"]
    assert plan["pre_event"]["blank_reason"]


def test_pre_event_advice_uses_prediction_skew_and_never_invents_direction():
    # 확률 쏠림(>=0.70) → 사전 배치 후보
    p1 = build_regime_plan(
        market_context=_mc(), candidate_doc=None, core_doc=None,
        upcoming_events=_upcoming(prob=0.82), trading_date="2026-09-03", now_utc_iso=_NOW,
    )["pre_event"]["events"][0]
    assert p1["stance"] == "PRE_POSITION_CANDIDATE" and p1["prediction_probability"] == 0.82
    # 확률 부재 → 방향 조언 없음(불확실 정직 — 사전 배치 비추)
    p2 = build_regime_plan(
        market_context=_mc(), candidate_doc=None, core_doc=None,
        upcoming_events=_upcoming(), trading_date="2026-09-03", now_utc_iso=_NOW,
    )["pre_event"]["events"][0]
    assert p2["stance"] == "NO_EDGE_WAIT"
    assert p2["survey_consensus"] == 55.0  # 컨센서스 passthrough(재계산 0)
    # 이미 발표(actual 有)·과거 일정은 대상 아님
    done = _upcoming()
    done[0]["actual"] = 187.0
    p3 = build_regime_plan(
        market_context=_mc(), candidate_doc=None, core_doc=None,
        upcoming_events=done, trading_date="2026-09-03", now_utc_iso=_NOW,
    )["pre_event"]
    assert p3["events"] == [] and p3["blank_reason"]


# ── 글루: 영속 + 판정 원장 ────────────────────────────────────────────────────
def _glue_env(tmp_path, *, with_market_context=True, legacy_top_level=False):
    observe = tmp_path / "observe"
    (observe / "candidates").mkdir(parents=True)
    surface = {"macro_release_analysis": {"upcoming": _upcoming()}}
    if with_market_context:
        # 프로덕션 중첩(surface_export build_candidates_section) — 실사고 2026-09-03: 픽스처가 최상위만 재현해
        # 러너의 잘못된 키 경로를 못 잡았다. 기본은 실배치, legacy_top_level 은 구 배치 호환 회귀 락.
        if legacy_top_level:
            surface["market_context"] = _mc()
        else:
            surface["candidates"] = {"market_context": _mc()}
    write_json(observe / "surface_snapshot.json", surface)
    write_json(observe / "candidates" / "KR_PREMARKET_2026-09-02.json", _cand_doc())
    settings = Settings({
        "DATA_OBSERVE_DIR": str(observe),
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
    }, source="<test>")
    return settings, tmp_path / "learning" / "regime_plan"


def test_runner_persists_plan_and_registers_judgment_once(tmp_path):
    settings, out_dir = _glue_env(tmp_path)
    now = datetime(2026, 9, 3, 0, 30, tzinfo=UTC)

    plan = run_regime_plan(settings, now=now)

    assert plan["status"] == "OK"
    saved = read_json_or_none(out_dir / "regime_plan_2026-09-03.json")
    assert saved and saved["regime"]["trend_state"] == "bull"
    log_path = out_dir / "judgment_log.jsonl"
    rows = [json.loads(x) for x in log_path.read_text(encoding="utf-8").splitlines()]
    assert len(rows) == 1 and rows[0]["judgment_id"] == plan["measurement"]["judgment_id"]
    assert rows[0]["targets"]["attack_pct"] == plan["targets"]["attack_pct"]

    # 같은 판정 재실행 = 플랜 덮어쓰기만, 원장 append 0(중복 등록 금지)
    run_regime_plan(settings, now=now)
    rows2 = log_path.read_text(encoding="utf-8").splitlines()
    assert len(rows2) == 1


def test_runner_reads_legacy_top_level_market_context(tmp_path):
    settings, _ = _glue_env(tmp_path, legacy_top_level=True)
    plan = run_regime_plan(settings, now=datetime(2026, 9, 3, 0, 30, tzinfo=UTC))
    assert plan["status"] == "OK" and plan["regime"]["trend_state"] == "bull"


def test_runner_degraded_plan_does_not_register_judgment(tmp_path):
    settings, out_dir = _glue_env(tmp_path, with_market_context=False)
    plan = run_regime_plan(settings, now=datetime(2026, 9, 3, 0, 30, tzinfo=UTC))
    assert plan["status"] == "DEGRADED_REGIME_UNKNOWN"
    # 조용한 DEGRADED 금지 — 탐색한 두 경로를 실명으로 각인
    assert "candidates.market_context" in (plan["regime"]["blank_reason"] or "")
    assert "market_context" in (plan["regime"]["blank_reason"] or "")
    assert (out_dir / "regime_plan_2026-09-03.json").exists()  # 플랜은 정직 상태로 영속
    assert not (out_dir / "judgment_log.jsonl").exists()       # 판정 불가는 측정 원장에 안 실림


def test_judgment_row_carries_measurement_anchors():
    plan = build_regime_plan(
        market_context=_mc("bear", "panic"), candidate_doc=None, core_doc=None,
        upcoming_events=None, trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    row = judgment_row(plan)
    assert row["trend_state"] == "bear" and row["vol_band_used"] == "panic"
    assert row["asof_session"] == "2026-09-02"
    assert row["horizons_sessions"] == [5, 21]
    assert row["targets"]["cash_pct"] == 60
