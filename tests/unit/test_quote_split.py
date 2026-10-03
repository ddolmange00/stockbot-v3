"""P2-6 quote-split — 시세 폴 전용 2번째 앱키 분리 (Option A).

Contract under test:
  - ``from_trader_quote_settings``: KIS_QUOTE_* 네임스페이스 opt-in 파서.
    미설정 → None(분리 OFF). 절반-설정 → KisConfigError(fail-closed).
    prod/paper 각각 해당 호스트 화이트리스트 강제. 반환 config는 계좌 필드가
    아예 없는 KisQuoteOnlyConfig(주문·잔고 구조적 불가).
  - ``build_quote_stack``: 자체 token manager(fingerprint 디스크 캐시)와 자체
    rate limiter(KIS_QUOTE_CALLS_PER_SEC)를 가진 스택. probe_auth=True면 부팅
    시점에 토큰을 발급(총체 실패 = KisAuthError 전파 → 호출부가 단일키 폴백).
  - ``build_observe_runtime(quote_stack=...)``: 스냅샷 피드 + KOSPI regime 피드가
    quote 클라이언트로 가고, 계좌 경로(client)는 주 키 유지. 미주입 = 기존과
    byte-동일(quote_client None, feed가 주 client).
  - ``build_order_runtime(quote_stack=...)``: indicators_factory가 quote 클라이언트를
    받는다(일봉 baseline도 quote-type 트래픽).
"""
from __future__ import annotations

import pytest

from stockbot.shared.kis.config import KisConfigError, from_trader_quote_settings
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
ACCT = "12345678"

QUOTE_KEYS = {
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": PROD_URL,
    "KIS_QUOTE_APP_KEY": "q" * 36,
    "KIS_QUOTE_APP_SECRET": "x" * 180,
}


def _settings(tmp_path, **overrides):
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    return Settings({k: v for k, v in base.items() if v is not None}, "test")


# --------------------------- config builder ---------------------------


def test_unset_namespace_returns_none(tmp_path):
    """KIS_QUOTE_APP_KEY 부재 = 분리 OFF — None을 돌려 현행 단일키 동작을 보존한다."""
    assert from_trader_quote_settings(_settings(tmp_path)) is None


def test_prod_quote_config_builds(tmp_path):
    cfg = from_trader_quote_settings(_settings(tmp_path, **QUOTE_KEYS))
    assert cfg is not None
    assert cfg.env == "prod"
    assert cfg.base_url == PROD_URL
    # 계좌 필드 자체가 없다(주문·잔고 구조적 불가) — dataclass 정의 기준의 구조 보장.
    assert not hasattr(cfg, "account_no")
    assert not hasattr(cfg, "enable_trading")


def test_paper_quote_config_builds(tmp_path):
    cfg = from_trader_quote_settings(_settings(
        tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "paper", "KIS_QUOTE_BASE_URL": PAPER_URL},
    ))
    assert cfg is not None and cfg.env == "paper"


def test_redacted_carries_no_secrets(tmp_path):
    cfg = from_trader_quote_settings(_settings(tmp_path, **QUOTE_KEYS))
    blob = repr(cfg) + str(cfg.redacted())
    assert "q" * 36 not in blob and "x" * 180 not in blob


@pytest.mark.parametrize("missing", ["KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"])
def test_half_configured_namespace_fails_closed(tmp_path, missing):
    """키가 있는데 ENV/URL/SECRET 누락 = 운영자 실수 → 조용한 폴백이 아니라 부팅 실패."""
    keys = {k: v for k, v in QUOTE_KEYS.items() if k != missing}
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(tmp_path, **keys))


def test_env_url_mismatch_fails_closed(tmp_path):
    # prod env + paper URL
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_BASE_URL": PAPER_URL},
        ))
    # paper env + prod URL
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "paper"},
        ))


def test_bad_env_value_fails_closed(tmp_path):
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "real"},
        ))


@pytest.mark.parametrize(
    "forbidden", ["KIS_QUOTE_ACCOUNT_NO", "KIS_QUOTE_ACCOUNT_PD", "KIS_QUOTE_ENABLE_TRADING"]
)
def test_account_vars_in_quote_namespace_fail_closed(tmp_path, forbidden):
    """quote 네임스페이스에 계좌/거래 변수 = 2번째 키를 거래 가능하게 만들려는 시도 → 부팅 거부.

    (Codex MAJOR-1: security.md의 '계좌 변수 fail-closed' 서술을 코드로 실현하는 구조 방화벽.)
    """
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, forbidden: "12345678"},
        ))
