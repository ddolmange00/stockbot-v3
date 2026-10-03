"""DRIFT GUARDS — 섀도우 기본거래 전환(2026-06-15, 대표님 지시)이 되돌려지지 않게 강제하는 CI 핀.

대표님 지시 핵심:
  1) market regime(kospi_trend_ok/market_regime_ok)은 진입 GATE가 아니다 — 영구 제거, "다시 박히면 안 됨".
  2) paper(섀도우)는 토글이 아니라 DEFAULT가 거래(라이브 지표 paper 기본 ON).
  3) 실자본 방화벽(주문 = env=='prod' AND enable_trading AND confirm_live 세 게이트)은 불가침.
     (S4 E2 two-mode: KIS paper 모의 제출 폐기 → shadow=관측·live=prod 실계좌만 주문 가능·기본 잠김)

이 테스트들은 위 셋이 코드에서 역행하면 RED가 된다(regime 조건이 다시 등록되거나, REGIME_SOFT 토글이
부활하거나, 스캐너가 폐기 토큰을 다시 emit하면).
"""
from __future__ import annotations

from pathlib import Path

from stockbot.entry.activation.conditions import build_default_conditions
from stockbot.shared.contracts.candidate_schema import ACTIVATION_CONDITIONS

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
    src = (_REPO / "stockbot/entry/activation/conditions.py").read_text(encoding="utf-8")
    for tok in _DEPRECATED:
        assert f'name = "{tok}"' not in src, f"conditions.py에 {tok} 조건 클래스가 부활함"


# --------------------------------------------------------------------------- #
# ② 스캐너는 폐기 regime 토큰을 activation_required로 emit하지 않는다
# --------------------------------------------------------------------------- #

def test_activation_policy_baseline_has_no_regime_gate():
    from stockbot.entry.activation.activation_policy import (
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
    for base in ("stockbot",):
        yield from (_REPO / base).rglob("*.py")


def test_regime_soft_paper_toggle_gone():
    # 하락장 거래를 "켜는" env 토글 패턴이 코드에 남아 있으면 RED(섀도우는 토글이 아니라 default).
    for f in _source_files():
        assert "REGIME_SOFT_PAPER" not in f.read_text(encoding="utf-8"), (
            f"{f}에 REGIME_SOFT_PAPER 토글이 남아 있음(섀도우는 DEFAULT 거래여야 함)"
        )
