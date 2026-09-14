"""MarketContext 계약 (flow/03 Slice A) — round-trip·tolerant·JSON 경유 불변식."""

import json

from stockbot.shared.contracts.market_context import (
    BOARDS,
    HARD_BLOCK_REASONS,
    BoardContext,
    HardBlock,
    MarketContext,
    ThemeHeat,
)


def _board(**kw) -> BoardContext:
    base = {"microstructure": "normal", "confidence": 1.0}
    base.update(kw)
    return BoardContext(**base)


def _mc(**kw) -> MarketContext:
    base = {
        "asof_session": "2026-06-20",
        "computed_at_utc": "2026-06-20T06:30:00Z",
        "kospi": _board(),
        "kosdaq": _board(),
    }
    base.update(kw)
    return MarketContext(**base)


def test_round_trip_minimal():
    mc = _mc()
    assert MarketContext.from_dict(mc.to_dict()) == mc


def test_round_trip_full():
    mc = _mc(
        kospi=_board(
            trend_state="bull",
            volatility_state="normal",
            breadth_state="broad_strength",
            kr_flow_state="foreign_accum",
            flow_asof_session="2026-06-19",
            flow_source="kis",
            sector_leaders=("반도체", "2차전지"),
            rotation_regime="rotating",
            theme_hot=(ThemeHeat("AI", turnover_hhi=0.31, breadth_up_pct=0.7, leader="삼성전자"),),
            composite_regime="bull",
            above_ma200_pct=0.62,
            advance_decline_ratio=1.8,
            concentration_hhi=0.12,
            index_up_breadth_down=False,
            foreign_net_z20=1.4,
            vkospi=14.2,
        ),
        kosdaq=_board(trend_state="bear", index_up_breadth_down=True),
        cross_board_divergence_20d=-0.035,
        data_sources={"breadth": "pykrx", "trend": "kis_index"},
        hard_block=HardBlock(reason="circuit_breaker", board="KOSPI", detail="CB level 1"),
    )
    assert MarketContext.from_dict(mc.to_dict()) == mc


def test_round_trip_via_json():
    # provenance 는 JSON 으로 직렬화되므로 tuple→list 변환 후에도 복원돼야 한다.
    mc = _mc(
        kospi=_board(sector_leaders=("반도체",), theme_hot=(ThemeHeat("로봇", crowding=0.4),)),
        hard_block=HardBlock(reason="sidecar", board=None, detail="KOSDAQ150 -6%"),
    )
    restored = MarketContext.from_dict(json.loads(json.dumps(mc.to_dict())))
    assert restored == mc


def test_from_dict_tolerant_empty():
    mc = MarketContext.from_dict({})
    assert mc.asof_session == ""
    # ★ data-honest: 미가용 = "unknown"(≠"normal") — fail-open 차단(설계 불변식 ⑥).
    assert mc.kospi.microstructure == "unknown"
    assert mc.kospi.confidence == 0.0
    assert mc.kospi.trend_state is None
    assert mc.hard_block is None


def test_from_dict_drops_unknown_and_malformed():
    d = {
        "asof_session": "2026-06-20",
        "computed_at_utc": "x",
        "kospi": {"microstructure": "normal", "confidence": 0.5, "bogus_field": 99},
        "kosdaq": {"theme_hot": [{"no_theme_key": 1}, {"theme": "AI"}]},
        "hard_block": {"detail": "no reason key"},  # reason 없음 → None
    }
    mc = MarketContext.from_dict(d)
    assert mc.kospi.microstructure == "normal"
    # bogus_field 는 무시, theme 없는 항목은 drop, theme 있는 1개만 남음
    assert mc.kosdaq.theme_hot == (ThemeHeat("AI"),)
    assert mc.hard_block is None  # reason 키 없음 → tolerant drop


def test_index_up_breadth_down_bool_not_float():
    # bool 은 _opt_float 에서 제외돼야 한다(scalar 필드는 그대로 보존).
    mc = _mc(kospi=_board(index_up_breadth_down=True))
    restored = MarketContext.from_dict(mc.to_dict())
    assert restored.kospi.index_up_breadth_down is True


def test_constants():
    assert {"KOSPI", "KOSDAQ"} == BOARDS
    assert {"circuit_breaker", "sidecar", "market_closed", "data_quality_fail"} == HARD_BLOCK_REASONS


def test_from_dict_tolerant_malformed_iterables():
    # Codex MAJOR: 비-iterable(int) sector_leaders/theme_hot 도 raise 없이 빈 튜플.
    mc = MarketContext.from_dict({"kospi": {"sector_leaders": 99, "theme_hot": 7}})
    assert mc.kospi.sector_leaders == ()
    assert mc.kospi.theme_hot == ()


def test_hard_block_invalid_reason_dropped():
    # ★ 허용값 아닌 reason("panic" 등)은 HardBlock 으로 살아나지 않음(trader 거짓 차단 차단).
    assert MarketContext.from_dict({"hard_block": {"reason": "panic"}}).hard_block is None
    ok = MarketContext.from_dict({"hard_block": {"reason": "sidecar", "detail": "x"}})
    assert ok.hard_block is not None and ok.hard_block.reason == "sidecar"


def test_from_dict_rejects_nonfinite_numeric():
    # non-finite(nan/inf) → None (finite only·trade_journal._opt_float 정합, deep-review drift trap)
    assert MarketContext.from_dict({"cross_board_divergence_20d": float("nan")}).cross_board_divergence_20d is None
    assert MarketContext.from_dict({"cross_board_divergence_20d": float("inf")}).cross_board_divergence_20d is None
    assert MarketContext.from_dict({"cross_board_divergence_20d": 0.5}).cross_board_divergence_20d == 0.5
