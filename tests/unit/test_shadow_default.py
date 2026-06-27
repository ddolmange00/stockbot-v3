"""DRIFT GUARDS — 섀도우 기본거래 전환(2026-06-15, 대표님 지시)이 되돌려지지 않게 강제하는 CI 핀.

대표님 지시 핵심:
  1) market regime(kospi_trend_ok/market_regime_ok)은 진입 GATE가 아니다 — 영구 제거, "다시 박히면 안 됨".
  2) paper(섀도우)는 토글이 아니라 DEFAULT가 거래(라이브 지표 paper 기본 ON).
  3) 실자본 방화벽(env=='paper' AND enable_trading)은 불가침.

이 테스트들은 위 셋이 코드에서 역행하면 RED가 된다(regime 조건이 다시 등록되거나, REGIME_SOFT 토글이
부활하거나, 스캐너가 폐기 토큰을 다시 emit하면).
"""
from __future__ import annotations

import re
from pathlib import Path

from engine.activation.activation.conditions import build_default_conditions
from engine.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS

_REPO = Path(__file__).resolve().parents[2]
_DEPRECATED = ("kospi_trend_ok", "market_regime_ok")


# --------------------------------------------------------------------------- #
# ① regime은 게이트 아님 — 조건으로 재등록 불가
# --------------------------------------------------------------------------- #

def test_regime_not_a_registered_condition():
    built = build_default_conditions()
    for tok in _DEPRECATED:
        assert tok not in built, f"{tok}이 활성화 조건으로 다시 등록됨(regime은 게이트 아님)"


def test_deprecated_tokens_not_in_whitelist():
    # 폐기 토큰은 ACTIVATION_CONDITIONS 화이트리스트에서도 빠져 있어야 한다(parse가 strip).
    for tok in _DEPRECATED:
        assert tok not in ACTIVATION_CONDITIONS


def test_no_activation_condition_named_after_a_regime_gate():
    # conditions.py 소스에 name="kospi_trend_ok"/"market_regime_ok" 클래스가 다시 생기면 RED.
    src = (_REPO / "engine/activation/activation/conditions.py").read_text(encoding="utf-8")
    for tok in _DEPRECATED:
        assert f'name = "{tok}"' not in src, f"conditions.py에 {tok} 조건 클래스가 부활함"


# --------------------------------------------------------------------------- #
# ② 스캐너는 폐기 regime 토큰을 activation_required로 emit하지 않는다
# --------------------------------------------------------------------------- #

def test_activation_policy_baseline_has_no_regime_gate():
    from engine.ranking.activation_policy import (
        DEFAULT_ACTIVATION_POLICY,
        baseline_conditions,
    )
    pol = DEFAULT_ACTIVATION_POLICY
    # universal + 모든 candidate_type/playbook 매핑 어디에도 폐기 regime 토큰이 없어야 한다.
    archetypes = sorted(set(pol.by_candidate_type) | set(pol.by_playbook))
    conds = set(baseline_conditions(archetypes, archetypes))
    conds |= set(pol.universal)
    for v in (*pol.by_candidate_type.values(), *pol.by_playbook.values()):
        conds |= set(v)
    for tok in _DEPRECATED:
        assert tok not in conds, f"activation_policy가 {tok}을 baseline 게이트로 emit함"


# --------------------------------------------------------------------------- #
# ③ off-by-default 토글(REGIME_SOFT_PAPER / --enable-live-indicators)은 소스에서 사라졌다
# --------------------------------------------------------------------------- #

def _source_files():
    for base in ("v3_trader", "v3_discord", "engine"):
        yield from (_REPO / base).rglob("*.py")


def test_regime_soft_paper_toggle_gone():
    # 하락장 거래를 "켜는" env 토글 패턴이 코드에 남아 있으면 RED(섀도우는 토글이 아니라 default).
    for f in _source_files():
        assert "REGIME_SOFT_PAPER" not in f.read_text(encoding="utf-8"), (
            f"{f}에 REGIME_SOFT_PAPER 토글이 남아 있음(섀도우는 DEFAULT 거래여야 함)"
        )


def test_enable_live_indicators_optin_flag_gone():
    # 라이브 지표를 "켜는" opt-in 플래그가 사라지고 --no-live-indicators opt-OUT만 남아야 한다.
    # 소스 전체를 스캔(Codex (f)): 주석/문서에 stale 플래그 문자열이 부활해도 RED.
    for f in _source_files():
        assert "--enable-live-indicators" not in f.read_text(encoding="utf-8"), (
            f"{f}에 폐기된 --enable-live-indicators 플래그 문자열이 남아 있음"
        )
    order_loop = (_REPO / "engine/orchestration/runtime/order_loop.py").read_text(encoding="utf-8")
    assert "--no-live-indicators" in order_loop


# --------------------------------------------------------------------------- #
# ④ 실자본 방화벽 불가침 — env!='paper'는 여전히 구조적으로 거부
# --------------------------------------------------------------------------- #

def test_order_client_still_gates_non_paper():
    # KisOrderClient는 env!='paper' / not enable_trading를 OrderGateError로 거부해야 한다(불가침).
    src = (_REPO / "engine/entry/execution/kis_order_client.py").read_text(encoding="utf-8")
    assert re.search(r"env\s*!=\s*[\"']paper[\"']", src), "주문 클라이언트의 paper 방화벽이 사라짐"


def test_config_still_rejects_prod_order_build():
    # config.from_settings는 prod 주문 config를 KisConfigError로 거부해야 한다(2차 방화벽).
    src = (_REPO / "engine/shared/kis/config.py").read_text(encoding="utf-8")
    assert re.search(r"env\s*!=\s*[\"']paper[\"']", src), "config의 paper-only 방화벽이 사라짐"
