"""market_context_builder (flow/03 Slice C) — breadth → MarketContext 구조화."""

from common.contracts.market_context import MarketContext
from v3_discord.scanner.market_breadth import MarketBreadthSnapshot
from v3_discord.scanner.pipeline.market_context_builder import build_market_context


def _snap(health="STRONG", adr=2.5, conc=20.0) -> MarketBreadthSnapshot:
    return MarketBreadthSnapshot(
        advance_count=600,
        decline_count=240,
        unchanged_count=60,
        advance_decline_ratio=adr,
        top_n_concentration_pct=conc,
        member_count=900,
        health=health,
        is_bullish=(health == "STRONG"),
        is_bearish=(health in ("WEAK", "DETERIORATING")),
    )


def test_strong_breadth_to_broad_strength():
    mc = build_market_context(_snap("STRONG", 2.5), "2026-06-20", "t")
    assert mc.kospi.breadth_state == "broad_strength"
    assert mc.kospi.advance_decline_ratio == 2.5
    assert mc.kospi == mc.kosdaq  # 1차: board 동일 stamp (board 분리는 2단계)
    assert mc.data_sources == {"breadth": "market_breadth(KR통합)"}


def test_deteriorating_to_narrow_strength():
    mc = build_market_context(_snap("DETERIORATING", 1.0), "d", "t")
    assert mc.kospi.breadth_state == "narrow_strength"


def test_weak_to_broad_weakness():
    mc = build_market_context(_snap("WEAK", 0.5), "d", "t")
    assert mc.kospi.breadth_state == "broad_weakness"


def test_normal_breadth_state_none():
    mc = build_market_context(_snap("NORMAL", 1.5), "d", "t")
    assert mc.kospi.breadth_state is None


def test_none_breadth_honest_empty():
    # ★ provider 결손 = 미가용(data-honest), fail-open 차단.
    mc = build_market_context(None, "2026-06-20", "t")
    assert mc.kospi.microstructure == "unknown"
    assert mc.kospi.confidence == 0.0
    assert mc.kospi.breadth_state is None
    assert mc.data_sources == {}


def test_confidence_one_of_seven():
    mc = build_market_context(_snap(), "d", "t")
    assert abs(mc.kospi.confidence - 1.0 / 7) < 1e-9


def test_round_trip_serializable():
    mc = build_market_context(_snap(), "d", "t")
    assert MarketContext.from_dict(mc.to_dict()) == mc
