"""paths SSOT 헬퍼 — resolve_state_dir/resolve_observe_dir 빈문자/미설정/정상 해석(split-brain 해소)."""
from __future__ import annotations

from pathlib import Path

from stockbot.shared.paths import (
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    resolve_observe_dir,
    resolve_state_dir,
)
from stockbot.shared.utils.env_loader import Settings


def test_resolve_state_dir_normal_value():
    settings = Settings({"DATA_STATE_DIR": "/srv/bot/state"}, "test")
    assert resolve_state_dir(settings) == Path("/srv/bot/state")


def test_resolve_state_dir_unset_falls_back_to_default():
    settings = Settings({}, "test")
    assert resolve_state_dir(settings) == Path(DATA_STATE_DIR)


def test_resolve_state_dir_empty_string_falls_back_to_default():
    """빈문자 설정(DATA_STATE_DIR=) 이 Path("")=cwd 로 새던 split-brain 을 기본으로 수렴."""
    settings = Settings({"DATA_STATE_DIR": ""}, "test")
    assert resolve_state_dir(settings) == Path(DATA_STATE_DIR)
    assert resolve_state_dir(settings) != Path("")


def test_resolve_state_dir_runner_surface_parity_on_empty():
    """검수 fix4(§3-K 마감): 서로 다른 env 파일에서 온 빈문자 ``DATA_STATE_DIR`` 도 같은 기본 루트로
    해석된다(단일 리졸버)."""
    core = Settings({"DATA_STATE_DIR": ""}, "trade.env")
    surf = Settings({"DATA_STATE_DIR": ""}, "surface.env")
    assert resolve_state_dir(core) == resolve_state_dir(surf) == Path(DATA_STATE_DIR)


def test_resolve_observe_dir_normal_value():
    settings = Settings({"DATA_OBSERVE_DIR": "/srv/bot/observe"}, "test")
    assert resolve_observe_dir(settings) == Path("/srv/bot/observe")


def test_resolve_observe_dir_unset_falls_back_to_default():
    settings = Settings({}, "test")
    assert resolve_observe_dir(settings) == Path(DATA_OBSERVE_DIR)


def test_resolve_observe_dir_empty_string_falls_back_to_default():
    """빈문자 설정(DATA_OBSERVE_DIR=) 이 Path("")=cwd 로 새는 split-brain 을 기본으로 수렴."""
    settings = Settings({"DATA_OBSERVE_DIR": ""}, "test")
    assert resolve_observe_dir(settings) == Path(DATA_OBSERVE_DIR)
    assert resolve_observe_dir(settings) != Path("")
