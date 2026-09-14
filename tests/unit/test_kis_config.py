"""Tests for KIS paper config resolution (stockbot/shared/kis/config.py)."""
from __future__ import annotations

import pytest

from stockbot.shared.kis.config import (
    PAPER_TR_IDS,
    PROD_TR_IDS,
    KisConfigError,
    from_settings,
)
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"


def _settings(**overrides):
    base = {
        "KIS_ENV": "paper",
        "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36,
        "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678",
        "KIS_ACCOUNT_PD": "01",
        "ENABLE_TRADING": "false",
    }
    base.update(overrides)
    # drop keys explicitly set to None (to simulate "missing")
    base = {k: v for k, v in base.items() if v is not None}
    return Settings(base, "test")


def test_from_settings_paper_ok():
    cfg = from_settings(_settings())
    assert cfg.env == "paper"
    assert cfg.base_url == PAPER_URL
    assert cfg.account_pd == "01"
    assert cfg.tr_ids is PAPER_TR_IDS
    assert cfg.tr_ids.balance == "VTTC8434R"
    assert cfg.enable_trading is False


def test_from_settings_prod_ok():
    # S4 F4 (honest rewrite): prod IS allowed (two-mode model, S4 E2) — a prod env with a MATCHING
    # prod URL resolves cleanly. The two live gates (enable_trading / confirm_live) default OFF
    # here (ENABLE_TRADING=false in the base settings), and the ORDER gate that consumes them lives
    # downstream at KisOrderClient construction (see test_kis_order_client.py's 8-combo gate tests).
    cfg = from_settings(_settings(KIS_ENV="prod", KIS_BASE_URL=PROD_URL))
    assert cfg.env == "prod"
    assert cfg.base_url == PROD_URL
    assert cfg.tr_ids.balance == "TTTC8434R"       # prod (T-prefix) trading TR ids
    assert cfg.enable_trading is False             # gate input defaults OFF
    assert cfg.confirm_live is False


def test_from_settings_refuses_prod_url_mismatch():
    # The env↔URL consistency guard cuts BOTH ways: a prod env with a paper URL is refused
    # (the mirror of test_from_settings_refuses_nonpaper_url).
    with pytest.raises(KisConfigError):
        from_settings(_settings(KIS_ENV="prod", KIS_BASE_URL=PAPER_URL))


def test_from_settings_refuses_nonpaper_url():
    with pytest.raises(KisConfigError):
        from_settings(_settings(KIS_BASE_URL="https://openapi.koreainvestment.com:9443"))


@pytest.mark.parametrize("missing", ["KIS_APP_KEY", "KIS_APP_SECRET", "KIS_ACCOUNT_NO"])
def test_from_settings_missing_credential(missing):
    with pytest.raises(KisConfigError):
        from_settings(_settings(**{missing: None}))


def test_account_pd_defaults_to_01():
    cfg = from_settings(_settings(KIS_ACCOUNT_PD=None))
    assert cfg.account_pd == "01"


def test_redacted_has_no_secret():
    cfg = from_settings(_settings(ENABLE_TRADING="true"))
    red = cfg.redacted()
    blob = str(red)
    assert cfg.app_key not in blob
    assert cfg.app_secret not in blob
    assert cfg.account_no not in blob  # full account number absent
    assert red["account_no_tail"] == "78"
    assert red["app_key_len"] == 36
    assert red["enable_trading"] is True


def test_repr_does_not_leak_secrets():
    # Risk Reviewer MAJOR-1: default dataclass repr would print app_key/app_secret.
    cfg = from_settings(_settings())
    blob = repr(cfg)
    assert cfg.app_key not in blob
    assert cfg.app_secret not in blob
    assert cfg.account_no not in blob
    assert "KisConfig(" in blob  # still informative


# -- KisQuoteOnlyConfig (SCAN-4/6: account-less quote stack for v3_discord) --------

from stockbot.shared.kis.config import KisQuoteOnlyConfig, from_quote_settings  # noqa: E402


def _quote_settings(**overrides):
    """account-less quote settings: KIS app key/secret but NO account (KisQuoteOnlyConfig)."""
    base = {
        "KIS_ENV": "paper",
        "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36,
        "KIS_APP_SECRET": "s" * 180,
    }
    base.update(overrides)
    base = {k: v for k, v in base.items() if v is not None}
    return Settings(base, "test")


def test_from_quote_settings_no_account_ok():
    cfg = from_quote_settings(_quote_settings())
    assert isinstance(cfg, KisQuoteOnlyConfig)
    assert cfg.env == "paper"
    assert cfg.base_url == PAPER_URL
    # quote-relevant TR_IDs present (reused PAPER_TR_IDS)
    assert cfg.tr_ids.price == "FHKST01010100"
    assert cfg.tr_ids.minute_chart == "FHKST03010200"
    # 일자지정 분봉(과거 세션 심도의 유일한 경로) — FH* 시세 id 는 paper/prod 공용이다.
    assert cfg.tr_ids.daily_minute_chart == "FHKST03010230"
    assert PROD_TR_IDS.daily_minute_chart == PAPER_TR_IDS.daily_minute_chart
    # structurally has what auth/transport/query read, and NO account field
    assert hasattr(cfg, "app_key") and hasattr(cfg, "base_url")
    assert not hasattr(cfg, "account_no")
    assert not hasattr(cfg, "enable_trading")


def test_from_quote_settings_refuses_prod():
    with pytest.raises(KisConfigError):
        from_quote_settings(_quote_settings(KIS_ENV="prod"))


def test_from_quote_settings_refuses_nonpaper_url():
    with pytest.raises(KisConfigError):
        from_quote_settings(_quote_settings(KIS_BASE_URL="https://openapi.koreainvestment.com:9443"))


@pytest.mark.parametrize("missing", ["KIS_APP_KEY", "KIS_APP_SECRET"])
def test_from_quote_settings_missing_credential(missing):
    with pytest.raises(KisConfigError):
        from_quote_settings(_quote_settings(**{missing: None}))


def test_from_quote_settings_refuses_account_no():
    """구조적 방화벽(Codex MAJOR-1): 계좌-보유 settings(예: trade.env)를 직접 넘겨도 quote
    빌더 자체가 거부 — read-only 경계를 config 빌더의 속성으로(엔트리 가드에만 의존하지 않음)."""
    with pytest.raises(KisConfigError):
        from_quote_settings(_quote_settings(KIS_ACCOUNT_NO="12345678-01"))


def test_from_quote_settings_refuses_enable_trading():
    with pytest.raises(KisConfigError):
        from_quote_settings(_quote_settings(ENABLE_TRADING="true"))


def test_quote_config_redacted_and_repr_no_secret():
    cfg = from_quote_settings(_quote_settings())
    red = cfg.redacted()
    blob = str(red) + repr(cfg)
    assert cfg.app_key not in blob
    assert cfg.app_secret not in blob
    assert red["app_key_len"] == 36
    assert red["quote_only"] is True
    assert "KisQuoteOnlyConfig(" in repr(cfg)
