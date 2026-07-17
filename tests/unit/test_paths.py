"""paths SSOT 헬퍼 — resolve_state_dir 빈문자/미설정/정상 해석(W7 item5 split-brain 해소)."""
from __future__ import annotations

from pathlib import Path

from trade.shared.paths import DATA_STATE_DIR, resolve_state_dir
from trade.shared.utils.env_loader import Settings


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
    """검수 fix4(§3-K 마감): 표면 마커 producer(surface/discord/main.py)와 러너가 같은 env 키를 같은
    규칙으로 해석 — 양쪽 다 이 단일 함수를 소비(빈문자 env 에서도 동일 경로). discord 봇 부팅 없이
    함수 파리티 + 표면 모듈이 실제 이 심볼을 배선했는지 확인."""
    core = Settings({"DATA_STATE_DIR": ""}, "trade.env")
    surf = Settings({"DATA_STATE_DIR": ""}, "discord.env")
    assert resolve_state_dir(core) == resolve_state_dir(surf) == Path(DATA_STATE_DIR)
    # 표면 모듈 배선 확인(import smoke — main() 실행 없음·keyless).
    import surface.discord.main as surface_main

    assert surface_main.resolve_state_dir is resolve_state_dir
