"""Engine-perspective observation lens — curated mapping, noise rejection, ordering."""

from __future__ import annotations

from stockbot.entry.watch.engine_lens import lens_labels, lenses_for
from stockbot.shared.contracts.dashboard_state import WatchlistView


def test_positive_vote_maps_to_setup_lens() -> None:
    lenses = lenses_for(["POCKET_PIVOT_DETECTED"])
    assert len(lenses) == 1
    assert lenses[0].engine == "포켓 피벗"
    assert lenses[0].caution is False
    assert not lenses[0].label().startswith("⚠️")


def test_risk_vote_maps_to_caution_lens() -> None:
    lenses = lenses_for(["DISCLOSURE_WARN_RISK"])
    assert len(lenses) == 1
    assert lenses[0].caution is True
    assert lenses[0].label().startswith("⚠️ ")


def test_positives_ordered_before_cautions() -> None:
    # caution given first, positive second -> output must put positive first.
    labels = lens_labels(["OBI_ASK_HEAVY", "FUND_QUALITY_STRONG"])
    assert len(labels) == 2
    assert not labels[0].startswith("⚠️")  # FUND_QUALITY_STRONG (positive)
    assert labels[1].startswith("⚠️")  # OBI_ASK_HEAVY (caution)


def test_diagnostic_and_noise_votes_are_skipped() -> None:
    # The dominant real-file votes are diagnostics — they carry no perspective and must not appear.
    noise = [
        "VCP_EVALUATED_FALSE",
        "BB_SQUEEZE_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY",
        "LIQUIDITY_ASSESSED",
        "KOSPI_REGIME_SOFT_WEIGHT",
        "NO_DAILY_HISTORY",
        "STOCK_TREND_SIDEWAYS",
    ]
    assert lenses_for(noise) == ()


def test_unknown_vote_is_skipped_not_fabricated() -> None:
    assert lenses_for(["TOTALLY_MADE_UP_TAG"]) == ()


def test_real_file_mixed_votes_extract_only_actionable() -> None:
    # A realistic slice from shared/candidates: mostly noise + a couple of real signals.
    votes = [
        "VCP_EVALUATED_FALSE",
        "POCKET_PIVOT_DETECTED",
        "LIQUIDITY_ASSESSED",
        "MTF_ALIGNED",
        "CONNORS_RSI_OVERBOUGHT",  # caution
        "OVERSOLD_REVERSAL_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY",
    ]
    labels = lens_labels(votes)
    # 2 positives (pocket pivot, MTF) then 1 caution (overbought); noise dropped.
    assert len(labels) == 3
    assert labels[-1].startswith("⚠️")
    assert not labels[0].startswith("⚠️")
    assert not labels[1].startswith("⚠️")


def test_dedup_preserves_single_lens() -> None:
    assert len(lenses_for(["MTF_ALIGNED", "MTF_ALIGNED"])) == 1


def test_empty_votes_yield_empty() -> None:
    assert lenses_for([]) == ()
    assert lens_labels([]) == ()


def test_label_format() -> None:
    (lens,) = lenses_for(["FUND_QUALITY_STRONG"])
    assert lens.label() == "펀더멘털 우량(Piotroski) → 지지선 매수 적합 우량주"


def test_watchlistview_roundtrip_carries_watch_lens() -> None:
    labels = lens_labels(["POCKET_PIVOT_DETECTED", "DISCLOSURE_WARN_RISK"])
    view = WatchlistView(
        symbol="005930", state="ACTIVATED", score=1.0, decision="WATCH",
        missing_confirmations=(), hard_blocks=(), sl=None, tp1=None, rr=None,
        spread_pct=None, data_age_sec=None, watch_lens=labels,
    )
    restored = WatchlistView.from_dict(view.to_dict())
    assert restored.watch_lens == labels


def test_watchlistview_default_watch_lens_empty_backcompat() -> None:
    # Older state files have no 'watch_lens' key -> honest empty, no crash.
    view = WatchlistView.from_dict(
        {"symbol": "000660", "state": "OBSERVING", "score": 0.0, "decision": "OBSERVING"}
    )
    assert view.watch_lens == ()


def test_counter_trend_tags_map_to_leadership_lenses() -> None:
    """DK-18 S9-b: 역행 강도 태그(S7(b) factor_momentum)가 관심종목 관찰 렌즈로 소비된다 —
    LEADER 는 양성, LAGGARD 는 주의(⚠️). 표시 전용이라 사이징·순위 영향 0."""
    from stockbot.strategies.signals.enrich.momentum import (
        TAG_COUNTER_TREND_LAGGARD,
        TAG_COUNTER_TREND_LEADER,
    )

    lenses = lenses_for([TAG_COUNTER_TREND_LAGGARD, TAG_COUNTER_TREND_LEADER])
    assert [lens.caution for lens in lenses] == [False, True]
    assert lenses[0].engine == "역행 강도 리더"
    assert lenses[1].label().startswith("⚠️ ")
