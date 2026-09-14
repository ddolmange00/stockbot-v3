"""paths SSOT 헬퍼 — resolve_state_dir/resolve_observe_dir 빈문자/미설정/정상 해석(split-brain 해소)."""
from __future__ import annotations

from pathlib import Path

from stockbot.shared.paths import (
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    resolve_observe_dir,
    resolve_state_dir,
    surface_snapshot_path,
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
    """검수 fix4(§3-K 마감): 표면 마커 producer(surface/discord/main.py)와 러너가 같은 env 키를 같은
    규칙으로 해석 — 양쪽 다 이 단일 함수를 소비(빈문자 env 에서도 동일 경로). discord 봇 부팅 없이
    함수 파리티 + 표면 모듈이 실제 이 심볼을 배선했는지 확인."""
    core = Settings({"DATA_STATE_DIR": ""}, "trade.env")
    surf = Settings({"DATA_STATE_DIR": ""}, "discord.env")
    assert resolve_state_dir(core) == resolve_state_dir(surf) == Path(DATA_STATE_DIR)
    # 표면 모듈 배선 확인(import smoke — main() 실행 없음·keyless).
    import stockbot.surface.discord.main as surface_main

    assert surface_main.resolve_state_dir is resolve_state_dir


def test_surface_export_state_root_uses_the_ssot_resolver():
    """SC-0(2026-08-04 §3-K 마감): 표면 스냅샷 producer 가 state 루트를 **리터럴로 재해석하지 않는다**.

    구 결함 = surface_export 가 ``settings.get("DATA_STATE_DIR", ...)`` 를 네 자리에서 각자 읽어,
    리졸버가 고친 해석(빈문자→기본)을 이 모듈만 따로 들고 있었다. 심볼 배선(is-동일성)만으로는
    "import 만 하고 리터럴을 계속 쓰는" 회귀를 못 잡으므로 모듈 소스에 리터럴 재해석이 0 인 것까지
    함께 잠근다(러너·루프들의 리터럴은 이 함수의 소관이 아니다 — 그쪽은 자기 계약으로 잠긴다)."""
    import stockbot.surface.surface_export as surface_export

    assert surface_export.resolve_state_dir is resolve_state_dir
    source = Path(surface_export.__file__).read_text(encoding="utf-8")
    assert 'settings.get("DATA_STATE_DIR"' not in source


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


def test_resolve_observe_dir_three_consumer_parity():
    """O-1(2026-07-19 §3-K 마감): 표면 스냅샷의 writer(surface_export)·shadow reader(observe main)·
    live reader(order main) 가 env 오버라이드 하에서 **같은 실파일**을 본다 — 세 소비처 전부 이 단일
    함수를 배선했는지(is-동일성) + env-오버라이드 배치에서 경로 일치를 확인. 구 결함 = live 만
    DATA_OBSERVE_DIR 모듈 상수를 읽어 env 오버라이드 시 다른 스냅샷을 소비(위험감소 flow demote 가
    live 에서만 누락)."""
    override = Settings({"DATA_OBSERVE_DIR": "/tmp/obs-override"}, "trade.env")
    expected = surface_snapshot_path(Path("/tmp/obs-override"))

    import stockbot.app.runtime.observe_loop as observe_loop
    import stockbot.app.runtime.order_loop as order_loop
    import stockbot.surface.surface_export as surface_export

    # 세 모듈 전부 SSOT 심볼을 실배선(리터럴 재해석 회귀 시 즉시 red).
    assert surface_export.resolve_observe_dir is resolve_observe_dir
    assert observe_loop.resolve_observe_dir is resolve_observe_dir
    assert order_loop.resolve_observe_dir is resolve_observe_dir
    # env-오버라이드 배치에서 reader 조립식(observe/order main 이 쓰는 그 식)이 writer 목적지와 일치.
    assert observe_loop._surface_snapshot_file(resolve_observe_dir(override)) == expected
    assert order_loop._surface_snapshot_file(resolve_observe_dir(override)) == expected
