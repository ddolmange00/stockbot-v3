"""돌파/거래량/풀백 엔진 어댑터(52주 돌파·포켓피벗·BB/TTM 스퀴즈·거래대금/거래량고갈·52주풀백·갭/과매도).

adapters 패키지 분할(2026-06-14): god-file → 도메인 서브모듈. 동작·API 불변.
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, SpecialistVote
from stockbot.strategies.signals.specialists.adapters._helpers import (
    _evaluated_false,
    _not_evaluated,
)
from stockbot.strategies.signals.specialists.gapdown import detect_gapdown_reclaim
from stockbot.strategies.signals.specialists.gapup_continuation import detect_gap_up_continuation
from stockbot.strategies.signals.specialists.momentum import (
    detect_52w_breakout,
    detect_pocket_pivot,
)
from stockbot.strategies.signals.specialists.oversold import detect_oversold_reversal
from stockbot.strategies.signals.specialists.pullback import detect_52w_high_pullback
from stockbot.strategies.signals.specialists.squeeze import (
    detect_bb_squeeze,
    detect_ttm_squeeze,
)
from stockbot.strategies.signals.specialists.volume_dryup import (
    detect_qs_pullback,
    detect_volume_dryup,
)
from stockbot.strategies.signals.specialists.volume_surge import detect_volume_money_surge


def oversold_reversal_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Oversold-reversal (mean reversion in a secular uptrend) → vote. support=recent low."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("oversold_reversal_engine", "OVERSOLD_REVERSAL", "NO_DAILY_HISTORY")
    result = detect_oversold_reversal(hist)
    if result is None:
        return _not_evaluated(
            "oversold_reversal_engine", "OVERSOLD_REVERSAL", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_oversold_reversal:
        return _evaluated_false("oversold_reversal_engine", "OVERSOLD_REVERSAL")

    key_levels: dict[str, float] = {}
    if result.recent_low > 0:
        key_levels["support"] = result.recent_low
    # 기존 DETECTED 태그는 유지(playbook/thesis 불변). Connors 대안 경로로만 자격을 얻은 detection 은
    # cohort 분리용 provenance 스탬프를 추가로 붙인다(비-_DETECTED = 측정 family 드리프트가드 밖·NEAR 선례).
    votes = ["OVERSOLD_REVERSAL_DETECTED"]
    if result.via_connors and not result.via_classic:
        votes.append("OVERSOLD_CONNORS")
    return SpecialistVote(
        engine_name="oversold_reversal_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: OVERSOLD_REVERSAL_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def gapdown_reclaim_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Gap-down-reclaim (gapped down, recovered intraday) → vote.

    A successful reclaim's completed signal-bar low is the observed invalidation/support boundary:
    losing it invalidates the failed-breakdown thesis. Stamp that factual bar value so S07's
    support-only watcher does not receive entry authority with no executable trigger.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("gapdown_reclaim_engine", "GAPDOWN_RECLAIM", "NO_DAILY_HISTORY")
    result = detect_gapdown_reclaim(hist)
    if result is None:
        return _not_evaluated(
            "gapdown_reclaim_engine", "GAPDOWN_RECLAIM", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_gapdown_reclaim:
        return _evaluated_false("gapdown_reclaim_engine", "GAPDOWN_RECLAIM")

    signal_low = hist[-1].low
    key_levels = {"support": float(signal_low)} if signal_low > 0 else {}
    return SpecialistVote(
        engine_name="gapdown_reclaim_engine",
        family_scores={},
        votes=["GAPDOWN_RECLAIM_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: GAPDOWN_RECLAIM_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def gap_up_continuation_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """갭업 후 고가 유지(continuation) 디텍터 → **vote-only 태그**(playbook/activation/key_levels 없음).

    Codex MAJOR: SWING_BREAKOUT playbook은 다운스트림에서 trade thesis를 변질시킨다 — activation_policy가
    level_respect를 자동추가하고 watcher가 resistance/prior_high를 돌파기준으로, writer가 prior_high를
    fallback key level로 박아, 결국 "전고점 돌파 매수"로 해석된다. 그러나 V2 원본은 갭봉 **종가 진입**
    continuation(돌파 아님)이다. 따라서 진입 주장(playbook/activation) 없이 측정 태그만 emit.
    **S08 개방(2026-07-06)**: 그 "별도 슬라이스"가 도착 — EVENT_CONTINUATION 승격은 이 엔진이 아니라
    랭커 합류점(candidate_ranker._tag_event_continuation)이 cross-vote 복합 자격(이 태그 ∧ 뉴스 surge ∧
    catalyst 신선 ∧ 레벨 유효 ∧ 비공시차단)으로 부여한다. 이 어댑터는 여전히 vote-only(설계 유지).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("gap_up_continuation_engine", "GAP_UP_CONT", "NO_DAILY_HISTORY")
    result = detect_gap_up_continuation(hist)
    if result is None:
        return _not_evaluated("gap_up_continuation_engine", "GAP_UP_CONT", "UNUSABLE_DAILY_HISTORY")
    if not result.is_gap_up_continuation:
        return _evaluated_false("gap_up_continuation_engine", "GAP_UP_CONT")

    return SpecialistVote(
        engine_name="gap_up_continuation_engine",
        family_scores={},
        votes=["GAP_UP_CONTINUATION_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def momentum_breakout_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """52주 신고가 돌파 디텍터 → vote. resistance=52주 고가(돌파 ref). SWING_BREAKOUT."""
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("momentum_breakout_engine", "MOMENTUM_52W", "NO_DAILY_HISTORY")
    result = detect_52w_breakout(hist)
    if result is None:
        return _not_evaluated("momentum_breakout_engine", "MOMENTUM_52W", "UNUSABLE_DAILY_HISTORY")
    if not result.is_breakout:
        return _evaluated_false("momentum_breakout_engine", "MOMENTUM_52W")

    key_levels: dict[str, float] = {}
    if result.high_52w > 0:
        key_levels["resistance"] = result.high_52w
    return SpecialistVote(
        engine_name="momentum_breakout_engine",
        family_scores={},
        votes=["MOMENTUM_52W_BREAKOUT_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: MOMENTUM_52W_BREAKOUT_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def pocket_pivot_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """포켓 피벗 디텍터 → **vote-only 태그**(playbook/activation/key_levels 없음).

    상승추세 내 매집 재개(O'Neil) 신호이나 clean한 진입 레벨이 없다(레벨 날조 금지). watcher는
    SWING_TREND_FOLLOW를 support 기반 PULLBACK으로만 해석하므로(watcher.py _PLAYBOOK_SPEC),
    support 없이 이 playbook을 달면 트레이더에서 trigger=None → 영구 WATCH가 되는 dangling 진입
    계약이 된다(2026-06-11 라이브 음성경로 검증서 적발, Codex 교차확인). gap_up_continuation 선례와
    동형 — 진입 주장(playbook/activation) 없이 측정 태그만 emit하고, 실제 진입은 pocket pivot 전용
    진입 계약(검증된 invalidation level + watcher/sizer 배선)을 별도 슬라이스에서 정의한다.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("pocket_pivot_engine", "POCKET_PIVOT", "NO_DAILY_HISTORY")
    result = detect_pocket_pivot(hist)
    if result is None:
        return _not_evaluated("pocket_pivot_engine", "POCKET_PIVOT", "UNUSABLE_DAILY_HISTORY")
    if not result.is_pocket_pivot:
        return _evaluated_false("pocket_pivot_engine", "POCKET_PIVOT")

    return SpecialistVote(
        engine_name="pocket_pivot_engine",
        family_scores={},
        votes=["POCKET_PIVOT_DETECTED"],
        key_levels={},
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def bb_squeeze_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """Bollinger 스퀴즈 돌파 디텍터 → vote. resistance=어제 상단밴드(돌파 ref). SWING_BREAKOUT.

    돌파 레벨이 명확(어제 BB 상단)하므로 activation은 level_respect+rvol_confirm(거래량 확인).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("bb_squeeze_engine", "BB_SQUEEZE", "NO_DAILY_HISTORY")
    result = detect_bb_squeeze(hist)
    if result is None:
        return _not_evaluated("bb_squeeze_engine", "BB_SQUEEZE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_bb_squeeze_breakout:
        return _evaluated_false("bb_squeeze_engine", "BB_SQUEEZE")

    key_levels: dict[str, float] = {}
    if result.bb_upper_yest > 0:
        key_levels["resistance"] = result.bb_upper_yest
    return SpecialistVote(
        engine_name="bb_squeeze_engine",
        family_scores={},
        votes=["BB_SQUEEZE_BREAKOUT_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect", "rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: BB_SQUEEZE_BREAKOUT_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def ttm_squeeze_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """TTM 스퀴즈 발화(상방) 디텍터 → vote. support=BB 미드라인(가격이 위에 있는 기준). SWING_BREAKOUT.

    레벨 돌파가 아니라 변동성 확장+모멘텀 발화라, 돌파 레벨은 날조하지 않고 BB 미드만 support로
    제공(가격이 그 위에 있는 실측 레벨). 거래량이 신호 핵심 → rvol_confirm.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("ttm_squeeze_engine", "TTM_SQUEEZE", "NO_DAILY_HISTORY")
    result = detect_ttm_squeeze(hist)
    if result is None:
        return _not_evaluated("ttm_squeeze_engine", "TTM_SQUEEZE", "UNUSABLE_DAILY_HISTORY")
    if not result.is_ttm_fire:
        return _evaluated_false("ttm_squeeze_engine", "TTM_SQUEEZE")

    key_levels: dict[str, float] = {}
    if result.bb_mid > 0:
        key_levels["support"] = result.bb_mid
    return SpecialistVote(
        engine_name="ttm_squeeze_engine",
        family_scores={},
        votes=["TTM_SQUEEZE_FIRE_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: TTM_SQUEEZE_FIRE_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def volume_money_surge_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """거래대금 폭증+양봉 디텍터 → vote. 거래량이 신호 핵심(Llorente) → SWING_TREND_FOLLOW.

    support=폭증봉 저가(연속성이 지켜야 할 바닥) — watcher가 SWING_TREND_FOLLOW를 이 support로
    트리거할 수 있게 실측 레벨을 제공(Codex MAJOR: level 없으면 WATCH 고착). 날조 아님(실 저가).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("volume_money_surge_engine", "VOLUME_SURGE", "NO_DAILY_HISTORY")
    result = detect_volume_money_surge(hist)
    if result is None:
        return _not_evaluated(
            "volume_money_surge_engine", "VOLUME_SURGE", "UNUSABLE_DAILY_HISTORY"
        )
    if not result.is_money_surge:
        return _evaluated_false("volume_money_surge_engine", "VOLUME_SURGE")

    key_levels: dict[str, float] = {}
    if result.surge_low > 0:
        key_levels["support"] = result.surge_low
    return SpecialistVote(
        engine_name="volume_money_surge_engine",
        family_scores={},
        votes=["VOLUME_MONEY_SURGE_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["rvol_confirm"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: VOLUME_MONEY_SURGE_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def volume_dryup_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """거래량 고갈 풀백 재진입 디텍터 → vote. support=MA20(추세지지, 가격이 위에 있는 실측 레벨).

    상승 진행 중 얕은 조정 + 거래량 dry-up(매도 고갈) + MA20 위 = VCP 마지막 수축/Stage-2 재진입
    (Minervini/Weinstein). pullback hold 재진입(SWING_PULLBACK_BUY)이므로 activation=level_respect
    (MA20 지지 확인). 거래량 dry-up 자체가 이미 신호의 일부라 미래 rvol_confirm을 요구하지 않는다
    (oversold/pullback_52w 선례 — 거래량 thesis가 진입조건이 아닌 풀백류는 level_respect만).
    레벨은 실측 MA20(날조 아님). family_scores 비움 = 랭킹 무영향(가중 배선은 prior-first로 예정).
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("volume_dryup_engine", "VOLUME_DRYUP", "NO_DAILY_HISTORY")
    # 두 경로 OR: 얕은-풀백/above-MA20 dry-up(기존) 또는 QS 깊은-눌림(close<MA20·되돌림≤67%) 자격.
    result = detect_volume_dryup(hist)
    qs = detect_qs_pullback(hist)
    if result is None and qs is None:
        return _not_evaluated("volume_dryup_engine", "VOLUME_DRYUP", "UNUSABLE_DAILY_HISTORY")
    dryup_ok = result is not None and result.is_dryup_pullback
    qs_ok = qs is not None and qs.is_qs_pullback
    if not dryup_ok and not qs_ok:
        return _evaluated_false("volume_dryup_engine", "VOLUME_DRYUP")

    # 기존 DETECTED 태그 유지(playbook/thesis 불변). support = dry-up 경로면 MA20(가격 위), QS 경로면
    # 상승 leg 저점(가격이 MA20 아래라 MA20 은 지지가 아님). QS-only detection 만 cohort 스탬프 부착.
    votes = ["VOLUME_DRYUP_PULLBACK_DETECTED"]
    key_levels: dict[str, float] = {}
    if dryup_ok and result.ma20 > 0:
        key_levels["support"] = result.ma20
    elif qs_ok and qs.upleg_low > 0:
        key_levels["support"] = qs.upleg_low
    if qs_ok and not dryup_ok:
        votes.append("QS_PULLBACK")
    return SpecialistVote(
        engine_name="volume_dryup_engine",
        family_scores={},
        votes=votes,
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: VOLUME_DRYUP_PULLBACK_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )


def pullback_52w_engine(classified: ClassifiedCandidate) -> SpecialistVote:
    """52주高 풀백 진입 디텍터 → vote. resistance=52주高(목표/되돌림 기준)·support=MA50(추세지지).

    mean-reversion 풀백(SWING_PULLBACK_BUY)이라 거래량 thesis 아님 → activation=level_respect만.
    """
    hist = classified.completed_daily_history
    if hist is None:
        return _not_evaluated("pullback_52w_engine", "PULLBACK_52W", "NO_DAILY_HISTORY")
    result = detect_52w_high_pullback(hist)
    if result is None:
        return _not_evaluated("pullback_52w_engine", "PULLBACK_52W", "UNUSABLE_DAILY_HISTORY")
    if not result.is_pullback_buy:
        return _evaluated_false("pullback_52w_engine", "PULLBACK_52W")

    key_levels: dict[str, float] = {}
    if result.high_52w > 0:
        key_levels["resistance"] = result.high_52w
    if result.ma_fast_value > 0:
        key_levels["support"] = result.ma_fast_value
    return SpecialistVote(
        engine_name="pullback_52w_engine",
        family_scores={},
        votes=["PULLBACK_52W_DETECTED"],
        key_levels=key_levels,
        activation_conditions=["level_respect"],
        risk_flags=[],
        allowed_playbooks=[],  # SL1b: PULLBACK_52W_DETECTED 태그가 랭커 매트릭스 재구성으로 부여
    )
