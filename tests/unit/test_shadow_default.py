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

import re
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


def test_enable_live_indicators_optin_flag_gone():
    # 라이브 지표를 "켜는" opt-in 플래그가 사라지고 --no-live-indicators opt-OUT만 남아야 한다.
    # 소스 전체를 스캔(Codex (f)): 주석/문서에 stale 플래그 문자열이 부활해도 RED.
    for f in _source_files():
        assert "--enable-live-indicators" not in f.read_text(encoding="utf-8"), (
            f"{f}에 폐기된 --enable-live-indicators 플래그 문자열이 남아 있음"
        )
    order_loop = (_REPO / "stockbot/app/runtime/order_loop.py").read_text(encoding="utf-8")
    assert "--no-live-indicators" in order_loop


# --------------------------------------------------------------------------- #
# ④ 실자본 방화벽 불가침 — 주문은 prod ∧ enable_trading ∧ confirm_live 세 게이트 전부일 때만
#    (S4 E2 two-mode: paper 모의 제출 폐기 → 주문 가능 = live=prod 실계좌 + 이중 플래그)
# --------------------------------------------------------------------------- #

def test_order_client_gates_require_prod_enable_confirm():
    # KisOrderClient._assert_can_trade는 세 조건(env=='prod', enable_trading, confirm_live)을 각각
    # OrderGateError로 거부해야 한다(불가침·완화 금지). 소스에 세 게이트가 전부 존재하는지 핀.
    src = (_REPO / "stockbot/execution/brokers/kis_order_client.py").read_text(encoding="utf-8")
    assert re.search(r"env\s*!=\s*[\"']prod[\"']", src), "주문 클라이언트의 prod 게이트가 사라짐"
    assert "enable_trading" in src, "주문 클라이언트의 enable_trading 게이트가 사라짐"
    assert "confirm_live" in src, "주문 클라이언트의 confirm_live 게이트가 사라짐"


def test_paper_config_can_never_build_order_client():
    # 구조적 방화벽(behavioral): from_settings로 만든 paper(shadow) config는 주문 클라이언트를
    # 절대 만들 수 없다 — 게이트가 env!='prod'에서 fail-closed. shadow 경로는 order-capable 객체 0.
    import httpx

    from stockbot.execution.brokers.kis_order_client import KisOrderClient, OrderGateError
    from stockbot.shared.kis.auth import KisTokenManager
    from stockbot.shared.kis.config import from_settings
    from stockbot.shared.utils.env_loader import Settings

    paper = from_settings(Settings({
        "KIS_ENV": "paper",
        "KIS_BASE_URL": "https://openapivts.koreainvestment.com:29443",
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678", "KIS_ACCOUNT_PD": "01",
        # even with both live flags set, a paper config must NOT be able to trade.
        "ENABLE_TRADING": "true", "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
    }, "test"))
    assert paper.env == "paper"
    http = httpx.Client(transport=httpx.MockTransport(
        lambda r: httpx.Response(200, json={"access_token": "t", "expires_in": 86400})))
    try:
        import pytest
        with pytest.raises(OrderGateError):
            KisOrderClient(paper, KisTokenManager(paper, http), http)
    finally:
        http.close()
