"""F-3 회귀 가드 — 동시 보유 수 캡(MAX_POSITIONS) (PLAN §6-1 · owner 지시 2026-07-17).

**이건 신규 기능이 아니라 회귀 복원이다.** `docs/phases_archive.md:37` 기록: 2026-06-02 적대
안전감사가 "MAX_POSITIONS 미집행(env=5인데 코드 미사용)"을 **must-fix** 로 지적해
``HardBlockCode.MAX_POSITIONS_REACHED`` + ``RiskEngine._chk_max_positions`` + env 로드 +
within-tick ``committed_open`` 성장을 구현했다. 그런데 flow_V2 재설계(2026-07-12·신 ``trade/`` 트리)가
이를 **미승계**했고 — 결정적으로 **테스트까지 함께 사라져** 아무도 못 잡았다(감사 시점 실측:
``max_positions`` grep 이 코드 0건·테스트 0건).

그래서 이 파일의 진짜 임무는 "캡이 동작하나"보다 **"캡이 다시 사라지면 빨간불이 켜지나"** 다:
  · 열거형 멤버 존재(``test_hard_block_code_member_exists``)
  · 체크가 체인에 실제로 등록됨(``test_check_is_registered_in_chain``)
  · **두 루프가 env 를 실제로 읽음**(``test_*_wires_env``) — 2026-06-02 의 원 결함이 정확히
    "구현했는데 아무도 안 부름"이었다. 로직만 테스트하면 같은 실패모드를 또 놓친다.

왜 신선도(F-1/F-2)와 같은 슬라이스인가: 무감시 구간의 틱 콜 산식이
``1 + 2(N+C) + 13N`` 이라 **N 이 유일한 선형 증폭 인자**다. N 캡이 risk 층에서 집행되지 않으면
신선도 상한도 집행되지 않는다(감사 재현: 등급 C 소형 사이징 연속 발화 → heat 6% 를 0.25%씩 소모 →
N=24 → 틱 ~10분. gross·heat 어느 것도 안 걸림).
"""
from __future__ import annotations

import inspect

import pytest

from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.risk_engine import RiskEngine, RiskParams

_EQ = 10_000_000.0


def _portfolio(*, open_symbols: frozenset | None = None, **kw) -> PortfolioState:
    return PortfolioState(
        kill_switch_active=False,
        daily_pnl_pct=0.0,
        open_symbols=open_symbols if open_symbols is not None else frozenset(),
        account_equity=_EQ,
        data_quality_status="OK",
        **kw,
    )


def _ctx(*, symbol: str = "005930", **kw) -> RiskContext:
    return RiskContext(
        symbol=symbol,
        proposed_price=70_000.0,
        proposed_stop_loss=68_000.0,
        proposed_qty=10,
        current_spread_pct=0.1,
        volume_ratio=1.5,
        candidate_risk_flags=(),
        rsi_14=None,
        is_mtf_aligned=True,
        sector_score=70.0,
        **kw,
    )


def _engine(max_positions):
    return RiskEngine(RiskParams(max_positions=max_positions))


# ════════════════════ 회귀 가드 (캡이 또 사라지면 여기서 빨간불) ════════════════════


def test_hard_block_code_member_exists():
    """2026-06-02 must-fix 로 추가됐다가 flow_V2 재설계에서 소실된 바로 그 열거형 멤버."""
    assert HardBlockCode.MAX_POSITIONS_REACHED == "MAX_POSITIONS_REACHED"


def test_check_is_registered_in_chain():
    """구현만 있고 체인에 없으면 죽은 코드 — 2026-06-02 의 원 실패모드("env=5인데 코드 미사용")."""
    src = inspect.getsource(RiskEngine)
    assert "self._chk_max_positions," in src, "체크가 하드체크 체인에 등록되지 않았다"


def test_order_loop_wires_env():
    """live 경로가 MAX_POSITIONS env 를 실제로 읽는가(reader 없는 죽은 env 재발 차단)."""
    from stockbot.app.runtime import order_loop as ol

    assert '"MAX_POSITIONS"' in inspect.getsource(ol)


def test_observe_loop_wires_env():
    """shadow 경로도 동일 env 를 읽는가(F-7 파리티 — 규칙이 갈리면 prior 오염)."""
    from stockbot.app.runtime import observe_loop as obs

    assert '"MAX_POSITIONS"' in inspect.getsource(obs)


# ════════════════════ 캡 거동 ════════════════════


def test_blocks_when_cap_reached():
    """보유 수가 캡에 도달하면 신규 진입 hard block."""
    r = _engine(3).evaluate(_ctx(symbol="000660"), _portfolio(
        open_symbols=frozenset({"005930", "035720", "051910"}),
    ))
    assert r.hard_block == HardBlockCode.MAX_POSITIONS_REACHED


def test_allows_below_cap():
    """캡 미만이면 통과(이 축으로는 차단하지 않는다)."""
    r = _engine(3).evaluate(_ctx(symbol="000660"), _portfolio(
        open_symbols=frozenset({"005930", "035720"}),
    ))
    assert r.hard_block != HardBlockCode.MAX_POSITIONS_REACHED


def test_none_is_inert_legacy():
    """None = 캡 off = 구 거동 byte-보존(미배선 호출부·하위호환)."""
    r = _engine(None).evaluate(_ctx(symbol="000660"), _portfolio(
        open_symbols=frozenset(f"{i:06d}" for i in range(50)),
    ))
    assert r.hard_block != HardBlockCode.MAX_POSITIONS_REACHED


def test_counts_setup_keys_when_wired():
    """공존 배선 시 카운트 축 = (symbol, strategy) 복합키 = dedup 축과 동일.

    같은 종목의 2 setup 은 포지션 2개다(관리·스톱이 각각 독립) — 신선도 비용도 2개분이므로
    symbol 축으로 세면 캡이 과소집계된다.
    """
    r = _engine(2).evaluate(
        _ctx(symbol="000660", strategy_id="S04_swing_breakout"),
        _portfolio(
            open_symbols=frozenset({"005930"}),
            open_setup_keys=frozenset(
                {"005930|S04_swing_breakout", "005930|S08_event_continuation"}
            ),
        ),
    )
    assert r.hard_block == HardBlockCode.MAX_POSITIONS_REACHED


def test_reentry_of_same_setup_is_duplicate_not_cap():
    """이미 보유한 setup 의 재진입은 DUPLICATE_POSITION 이 선행 차단(캡보다 앞).

    체인 순서를 고정한다 — 캡이 duplicate 를 가로채면 사유가 오분류된다.
    """
    r = _engine(1).evaluate(_ctx(symbol="005930"), _portfolio(
        open_symbols=frozenset({"005930"}),
    ))
    assert r.hard_block == HardBlockCode.DUPLICATE_POSITION


# ════════════════════ 설정 검증 (env-tunable = boot fail-loud) ════════════════════


@pytest.mark.parametrize("bad", [0, -1, True])
def test_rejects_invalid_cap(bad):
    """0/음수 = 모든 진입 차단(무음 매매정지) · bool = int subclass footgun. boot 에서 잡는다."""
    with pytest.raises(ValueError):
        RiskParams(max_positions=bad)


def test_accepts_positive_int_and_none():
    assert RiskParams(max_positions=12).max_positions == 12
    assert RiskParams(max_positions=None).max_positions is None
