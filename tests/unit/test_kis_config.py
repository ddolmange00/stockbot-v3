"""Tests for KIS paper config resolution (v3_trader/execution/kis_config.py)."""
from __future__ import annotations

import pytest

from common.utils.env_loader import Settings
from v3_trader.execution.kis_config import (
    PAPER_TR_IDS,
    KisConfigError,
    from_settings,
)

PAPER_URL = "https://openapivts.koreainvestment.com:29443"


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


def test_from_settings_refuses_prod():
    with pytest.raises(KisConfigError):
        from_settings(_settings(KIS_ENV="prod"))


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
