"""DK-18 S7(a)-A2 — 국면 플랜의 공격 예산을 단타/스윙 지평 슬리브로 additive 분해.

owner 계약(2026-09-03): *"단타+스윙+장투 이 세가지를 적절하게 섞으면서 가야 메리트 있다"*.

이 파일이 잠그는 것 세 가지:
  ① **분해는 additive** — 9칸 플레이북 값은 하나도 안 바뀌고(구 4키 byte-identical) 합도 100 그대로다.
  ② **규율 표는 파생값** — ``sleeve_discipline`` 의 모든 숫자·불리언이 실존 상수에서 나온다. 상수를
     바꾸면 이 테스트가 깨진다(값을 여기 베껴 적으면 두 번째 SSOT 가 생긴다).
  ③ **결측은 결측** — 판정 불가면 지평 배치도 None 이고, 미장은 UNSUPPORTED 다(0 위장 금지).
"""
from __future__ import annotations

import pytest

from stockbot.portfolio.regime_plan import (
    ATTACK_DAY_SHARE,
    ATTACK_DAY_SHARE_ENV,
    REGIME_PLAYBOOK,
    build_regime_plan,
    judgment_row,
    market_scope,
    resolve_attack_day_share,
    sleeve_discipline,
    split_attack_budget,
)
from stockbot.risk.models import HardBlockCode
from stockbot.risk.risk_engine import RiskParams
from stockbot.scenario.scenario_queue import _COOLDOWN_HOURS_BY_STYLE, _TTL_HOURS_BY_STYLE
from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.shared.contracts.core_book import CoreFill
from stockbot.shared.contracts.market_brief import BriefSectionHealth
from stockbot.shared.contracts.portfolio_ledger import (
    DEFAULT_REVIEW_HORIZON_DAYS,
    EXIT_THESIS_ACTIONS,
    SLEEVE_CAPITAL_BUCKET,
)
from stockbot.strategies.strategy_spec import eod_flatten_enabled

_NOW = "2026-09-03T00:30:00Z"

# 플레이북 9칸의 **구 4키 동결 사본**(회귀 락). A2 는 이 값을 건드리지 않는다 — 여기를 고쳐야 하는
# 변경은 "배분 정책 변경"이지 "슬리브 분해"가 아니다.
_FROZEN_CELLS: dict[tuple[str, str], tuple[int, int, int]] = {
    ("bull", "normal"): (70, 25, 5),
    ("bull", "elevated"): (55, 30, 15),
    ("bull", "panic"): (35, 30, 35),
    ("sideways", "normal"): (45, 35, 20),
    ("sideways", "elevated"): (35, 35, 30),
    ("sideways", "panic"): (20, 30, 50),
    ("bear", "normal"): (30, 30, 40),
    ("bear", "elevated"): (20, 30, 50),
    ("bear", "panic"): (15, 25, 60),
}


def _mc(trend: str = "bull", vol: str = "normal") -> dict:
    return {
        "kospi": {
            "trend_state": trend, "volatility_state": vol,
            "composite_regime": f"{trend}_{vol}", "confidence": 0.8,
        },
        "asof_session": "2026-09-02", "source": {"kind": None}, "blank_reason": None,
    }


# ── 분해 항등식 ───────────────────────────────────────────────────────────────
def test_by_sleeve_is_additive_over_every_playbook_cell():
    """9칸 전수: 지평 배치 합 = 100 · DAY+SWING = attack · CORE/CASH = 플레이북 항등."""
    assert set(REGIME_PLAYBOOK) == set(_FROZEN_CELLS), "플레이북 칸 집합이 바뀌었다"
    for key, cell in REGIME_PLAYBOOK.items():
        by = split_attack_budget(cell)
        total = by["DAY"]["pct"] + by["SWING"]["pct"] + by["CORE"]["pct"] + by["CASH"]["pct"]
        assert total == pytest.approx(100.0, abs=0.01), key
        assert by["DAY"]["pct"] + by["SWING"]["pct"] == pytest.approx(cell.attack_pct, abs=0.01), key
        assert by["CORE"]["pct"] == float(cell.core_pct), key
        assert by["CASH"]["pct"] == float(cell.cash_pct), key
        # 미측정 prior 라는 사실이 값과 함께 실려 나간다(화면이 이것을 실측으로 읽으면 안 된다).
        assert by["split_basis"] == "UNMEASURED_PRIOR" and by["owner_decision_pending"] is True
        assert by["day_share"] == pytest.approx(ATTACK_DAY_SHARE, abs=1e-4)


def test_day_swing_ratio_follows_the_declared_prior():
    """DAY:SWING = 1:2(ATTACK_DAY_SHARE=1/3). 비율을 바꾸려면 이 테스트를 함께 바꿔야 한다."""
    assert ATTACK_DAY_SHARE == 1.0 / 3.0  # 선언 그대로(DAY:SWING = 1:2)
    by = split_attack_budget(REGIME_PLAYBOOK[("bull", "normal")])
    assert by["DAY"]["pct"] == pytest.approx(23.33, abs=0.01)
    assert by["SWING"]["pct"] == pytest.approx(46.67, abs=0.01)
    assert by["SWING"]["pct"] > by["DAY"]["pct"]


def test_by_sleeve_covers_every_sleeve_vocabulary_member():
    """슬리브 어휘 SSOT 전수 커버(+CASH). SLEEVES 가 늘면 여기서 먼저 빨개진다."""
    by = split_attack_budget(REGIME_PLAYBOOK[("sideways", "normal")])
    assert set(SLEEVES) | {"CASH"} <= set(by)
    assert all(isinstance(by[sleeve], dict) and "pct" in by[sleeve] for sleeve in SLEEVES)


def test_legacy_target_keys_stay_byte_identical():
    """구 리더 회귀 락 — 기존 4키의 이름·값·타입 불변. by_sleeve 만 새로 얹혔다."""
    for key, (attack, core, cash) in _FROZEN_CELLS.items():
        d = REGIME_PLAYBOOK[key].to_dict()
        assert d["attack_pct"] == attack and isinstance(d["attack_pct"], int), key
        assert d["core_pct"] == core and isinstance(d["core_pct"], int), key
        assert d["cash_pct"] == cash and isinstance(d["cash_pct"], int), key
        assert isinstance(d["stance"], str) and d["stance"], key
        assert set(d) == {"attack_pct", "core_pct", "cash_pct", "stance", "by_sleeve"}, key


# ── env 오버라이드 경계 ───────────────────────────────────────────────────────
@pytest.mark.parametrize(
    "raw,expected",
    [
        ("0.5", 0.5), ("0.25", 0.25), ("0.999", 0.999),
        ("0", ATTACK_DAY_SHARE), ("1", ATTACK_DAY_SHARE), ("1.5", ATTACK_DAY_SHARE),
        ("-0.2", ATTACK_DAY_SHARE), ("abc", ATTACK_DAY_SHARE), ("", ATTACK_DAY_SHARE),
        ("nan", ATTACK_DAY_SHARE), ("inf", ATTACK_DAY_SHARE),
    ],
)
def test_env_override_only_accepts_a_strict_open_unit_interval(monkeypatch, raw, expected):
    monkeypatch.setenv(ATTACK_DAY_SHARE_ENV, raw)
    assert resolve_attack_day_share() == pytest.approx(expected)


def test_env_override_reaches_the_plan_without_breaking_the_identity(monkeypatch):
    monkeypatch.setenv(ATTACK_DAY_SHARE_ENV, "0.5")
    plan = build_regime_plan(
        market_context=_mc(), candidate_doc=None, core_doc=None, upcoming_events=None,
        trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    by = plan["targets"]["by_sleeve"]
    assert by["day_share"] == pytest.approx(0.5)
    assert by["DAY"]["pct"] == pytest.approx(35.0) and by["SWING"]["pct"] == pytest.approx(35.0)
    assert plan["targets"]["attack_pct"] == 70  # 플레이북은 그대로


# ── 규율 표 드리프트 가드 ─────────────────────────────────────────────────────
def test_sleeve_discipline_values_are_derived_from_live_constants():
    """모든 값이 실존 SSOT 에서 파생됨을 상수 직접 대조로 강제(값 하드코딩 = 두 번째 SSOT)."""
    disc = sleeve_discipline()
    assert set(disc) == set(SLEEVES)
    risk = RiskParams()
    expected = {
        "DAY": (risk.max_stop_pct_day, risk.min_rr_day),
        "SWING": (risk.max_stop_pct_swing, risk.min_rr_swing),
    }
    for style, (stop_cap, min_rr) in expected.items():
        rules = disc[style]["rules"]
        assert disc[style]["capital_bucket"] == SLEEVE_CAPITAL_BUCKET[style]
        assert rules["scenario_ttl_hours"]["value"] == _TTL_HOURS_BY_STYLE[style]
        assert rules["scenario_cooldown_hours"]["value"] == _COOLDOWN_HOURS_BY_STYLE[style]
        assert rules["max_stop_pct"]["value"] == stop_cap
        assert rules["min_rr"]["value"] == min_rr
        assert rules["eod_flatten"]["value"] == eod_flatten_enabled(None, style_at_entry=style)
        assert rules["per_symbol_stop"]["value"] is (
            "MISSING_STOP_LOSS" in HardBlockCode.__members__
        )
        # 지평 문구도 상수 파생(사람용 라벨에 별도 숫자를 적지 않는다)
        assert f"{_TTL_HOURS_BY_STYLE[style]:.0f}h" in disc[style]["horizon"]
    # 계약상 DAY 가 더 타이트하고 SWING 이 더 길다(분해 비율 근거의 코드 내적 정합)
    day_rules, swing_rules = disc["DAY"]["rules"], disc["SWING"]["rules"]
    assert day_rules["max_stop_pct"]["value"] < swing_rules["max_stop_pct"]["value"]
    assert day_rules["scenario_ttl_hours"]["value"] < swing_rules["scenario_ttl_hours"]["value"]
    assert day_rules["eod_flatten"]["value"] is True
    assert swing_rules["eod_flatten"]["value"] is False


def test_core_discipline_mirrors_the_no_stop_contract():
    """core = 종목별 하드 스탑 금지(Kaminski-Lo). 값은 체결 계약의 필드 집합에서 파생된다 —
    누가 CoreFill 에 stop 필드를 더하면 이 테스트가 그 사실을 즉시 드러낸다."""
    core = sleeve_discipline()["CORE"]
    stop_fields = [f for f in CoreFill.__dataclass_fields__ if "stop" in f.lower()]
    assert stop_fields == [], f"core 체결 계약에 stop 필드가 생겼다: {stop_fields}"
    assert core["rules"]["per_symbol_stop"]["value"] is False
    assert core["rules"]["review_horizon_days"]["value"] == DEFAULT_REVIEW_HORIZON_DAYS
    assert core["rules"]["planned_exit_actions"]["value"] == sorted(EXIT_THESIS_ACTIONS)
    assert core["capital_bucket"] == SLEEVE_CAPITAL_BUCKET["CORE"]
    assert str(DEFAULT_REVIEW_HORIZON_DAYS) in core["horizon"]


def test_every_discipline_rule_carries_its_source():
    """출처 없는 규율 = 어디서 온 숫자인지 모르는 숫자. 전 행에 source/source_kind 를 강제한다."""
    for style, block in sleeve_discipline().items():
        for name, row in block["rules"].items():
            assert set(row) >= {"value", "source", "source_kind"}, (style, name)
            assert ":" in row["source"], (style, name)   # 모듈:심볼 형식
            assert row["source"].startswith("stockbot."), (style, name)
            assert row["source_kind"], (style, name)


# ── 결측 정직성 + 시장 범위 ──────────────────────────────────────────────────
def test_degraded_plan_has_no_sleeve_split_and_judgment_row_is_none():
    plan = build_regime_plan(
        market_context={}, candidate_doc=None, core_doc=None, upcoming_events=None,
        trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    assert plan["status"] == "DEGRADED_REGIME_UNKNOWN"
    assert plan["targets"] is None            # 지평 배치도 없다(0 배분 위장 금지)
    assert judgment_row(plan)["by_sleeve"] is None
    # 규율 표·시장 범위는 판정과 무관한 계약이므로 DEGRADED 에서도 그대로 실린다
    assert set(plan["sleeve_discipline"]) == set(SLEEVES)
    assert plan["market_scope"]["US"]["health"] == BriefSectionHealth.UNSUPPORTED.value


def test_ok_plan_registers_sleeve_split_in_the_judgment_ledger():
    plan = build_regime_plan(
        market_context=_mc("bear", "panic"), candidate_doc=None, core_doc=None,
        upcoming_events=None, trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    row = judgment_row(plan)
    assert row["by_sleeve"] == plan["targets"]["by_sleeve"]
    split = row["by_sleeve"]
    assert split["DAY"]["pct"] + split["SWING"]["pct"] == pytest.approx(15.0)


def test_market_scope_is_kr_only_and_says_why():
    scope = market_scope()
    assert scope["KR"]["health"] == BriefSectionHealth.VALID.value
    us = scope["US"]
    assert us["health"] == BriefSectionHealth.UNSUPPORTED.value
    assert us["missing_capabilities"] == ["us_regime_board", "unified_nav_ledger"]
    assert us["note"], "UNSUPPORTED 는 사유 없이 두지 않는다"
    for block in scope.values():
        assert block["health"] in {h.value for h in BriefSectionHealth}


def test_plan_carries_scope_and_discipline_next_to_targets():
    plan = build_regime_plan(
        market_context=_mc(), candidate_doc=None, core_doc=None, upcoming_events=None,
        trading_date="2026-09-03", now_utc_iso=_NOW,
    )
    assert plan["execution_authority"] == "ADVISORY_ONLY"   # 권한 불변
    assert plan["sleeve_discipline"]["DAY"]["rules"]["eod_flatten"]["value"] is True
    assert plan["market_scope"]["KR"]["health"] == "VALID"
