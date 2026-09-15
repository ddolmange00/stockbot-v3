"""플레이북별 채점기 (STR-17) — "스캔 방식마다 다른 기준으로 채점".

종전 채점은 **전 전략 공통**이었다: ``candidate_ranker.context_score``(스카우트 rank pct 와 質
rank pct 의 등가중 평균) 하나로 돌파·눌림·반전·이벤트 후보를 같은 자로 줄 세웠고, 선언만 있던
family 8 축은 생산자가 없어 후보 파일에서 전부 0.0 이었다(R5 §5-1 부재 1). 이 모듈은 그 자리를
**셋업이 자기 축으로 채점**하는 구조로 바꾼다.

## 구조

1. 각 셋업(:class:`~stockbot.strategies.strategy_spec.StrategySpec`)이 ``score_axes`` 로 **자기
   채점 규칙**(축·가중·생산자 부재 표기)을 선언한다 — 좌표 규칙표(``scenario.trade_plan.
   playbook_coordinate_rules``)와 같은 계급의 "플레이북 스펙 필드"다.
2. 채점기는 **하나**(:func:`score_playbook`)다. 스펙이 선언한 축을 :data:`AXIS_SCORERS` 에서
   찾아 0~100 으로 환산하고 available-weight 로 재정규화한다.
3. 산출 = 점수 + **근거 분해**(:attr:`PlaybookScore.axes`) → 후보 파일 ``playbook_score`` ·
   ``score_breakdown`` 으로 영속.

## 규율 (원칙 D·G)

* **생산자가 실재하는 축만 선언한다.** 생산자 자체가 없는 축(예: ``premarket_range`` — 분봉
  provider 가 09:00 부터만 fetch 해 ``premarket_low`` 가 구조적으로 None, R5 §10 부재 3)은
  ``ScoreAxis(absent=True)`` 로 **명시 선언**하고 분모에서 영구 제외한다. 선언을 지우지 않는
  이유는 "그 축이 왜 없는지"가 후보 파일에 남아야 DAT 원장이 그것을 추적하기 때문이다.
* **결측은 0 이 아니다.** 축은 선언됐는데 이 후보에 입력이 없으면 ``absent_data`` 로 분모에서
  빠진다(0 점 강등 = 데이터 결손이 종목 품질로 둔갑).
* **"검출기가 안 돌았다"와 "검출기가 돌았는데 없다"는 다른 사실이다.** 태그 축(``_tag_present``)은
  ``votes`` 가 **제공되면**(빈 집합 포함) 검출 층이 돌았다는 뜻이라 태그 부재 = **0 점**이고,
  ``votes=None`` 이면 그 층 자체가 안 돌았다는 뜻이라 ``absent_data`` 다. 구 코드는 둘을 모두
  absent 로 접어, VCP 도 컵핸들도 없는 평범한 돌파 후보가 base_structure 축을 분모에서 빼버려
  **약한 후보가 강한 후보와 같은 점수**를 받았다(available-weight 가 결측을 면죄부로 바꿨다).
* **표본이 얇은 점수는 점수가 아니다.** 채점된 축이 :data:`MIN_SCORED_AXES` 미만이면
  ``score=None`` 이다 — 축 1 개로 낸 100 점과 7 축 평균 100 점을 같은 자로 쓰면 결측이
  프리미엄이 된다(등급 커널이 절대 컷을 쓰는 것과 같은 이유).
* **가중은 전부 1.0 등가중이고 임계·상수는 전부 기존 코드값이다** — 새 숫자를 발명하지 않는다.
  축별 가중 재교정은 forward 측정(``PLAN.md`` MEA-12) 대상이며 그때까지 등가중 ``[U]``.
* 순수·결정론(같은 입력 → 같은 출력). 부수효과 0.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field

from stockbot.strategies.ranking.swing_score import (
    momentum_affine,
    ordinal_score,
    reversion_band,
)
from stockbot.strategies.signals.enrich.momentum import TAG_SECTOR_LEADING
from stockbot.strategies.signals.enrich.news import KEY_CATALYST_AGE_SEC, TAG_NEWS_VELOCITY
from stockbot.strategies.signals.route.cheap_scout_runner import (
    LEVEL_PROXIMITY_ATR_SPAN,
    RVOL_NORMALIZE_CAP,
)
from stockbot.strategies.signals.specialists.connors_rsi import ConnorsRsiParams
from stockbot.strategies.signals.specialists.htf_support import (
    TAG_SUPPORT_ZONE_BROKEN,
    TAG_SUPPORT_ZONE_HOLD,
    TAG_SUPPORT_ZONE_RECLAIM,
)
from stockbot.strategies.signals.specialists.pullback import PullbackParams
from stockbot.strategies.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED
from stockbot.strategies.signals.specialists.trend_state import TrendState
from stockbot.strategies.signals.specialists.trend_template import (
    TREND_TEMPLATE_FAIL,
    TREND_TEMPLATE_NEAR,
    TREND_TEMPLATE_PASS,
)
from stockbot.strategies.signals.specialists.wyckoff_spring import WYCKOFF_SPRING_DETECTED
from stockbot.structure.producers.level_confluence import ConfluenceParams
from stockbot.structure.producers.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_HEAVY,
    OVERHEAD_SUPPLY_LIGHT,
)

# ── 축 어휘 ───────────────────────────────────────────────────────────────────────────────
AXIS_LEVEL_STRENGTH = "level_strength"          # 작전 레벨의 confluence 두께(돌파=저항·눌림=지지)
AXIS_LEVEL_DISTANCE = "level_distance"          # 현재가 ↔ 트리거 레벨 거리(ATR 정규화)
AXIS_RVOL = "rvol"                              # 완료봉 상대거래량
AXIS_TREND = "trend"                            # 종목 추세 3-state
AXIS_TREND_TEMPLATE = "trend_template"          # Minervini 7 기준 성숙도(PASS/NEAR/FAIL)
AXIS_LEADERSHIP = "leadership"                  # 횡단면 상대강도 rating(RS·잔차·동적)
AXIS_SECTOR_RS = "sector_rs"                    # 섹터 상대강도 percentile
AXIS_OVERHEAD_ROOM = "overhead_room"            # 머리 위 매물벽 여유(CLEAR>LIGHT>HEAVY)
AXIS_BASE_STRUCTURE = "base_structure"          # 돌파 전 베이스 형상(VCP·컵핸들·52주 돌파)
AXIS_PULLBACK_DEPTH = "pullback_depth"          # 52주 고점 대비 되돌림 깊이(sweet band)
AXIS_VOLUME_DRYUP = "volume_dryup"              # 눌림 구간 거래량 수축
AXIS_SUPPORT_STATE = "support_state"            # 지지존 상태(BROKEN<HOLD<RECLAIM)
AXIS_OVERSOLD_REVERSION = "oversold_reversion"  # Connors RSI 과매도 band
AXIS_REVERSAL_CONFIRM = "reversal_confirm"      # 반전 캔들 확정
AXIS_SPRING_SHAPE = "spring_shape"              # Wyckoff spring 형상(거짓이탈+리클레임)
AXIS_MONEY_SURGE = "money_surge"                # 거래대금 폭증
AXIS_GAP_RECLAIM = "gap_reclaim"                # 갭다운 리클레임 형상
AXIS_CATALYST_FRESHNESS = "catalyst_freshness"  # 촉매 신선도(기사 나이)
AXIS_NEWS_VELOCITY = "news_velocity"            # 뉴스 급증
AXIS_PREMARKET_RANGE = "premarket_range"        # 프리마켓 레인지 — **생산자 부재**(R5 §10-3)

# ── 태그 리터럴 ───────────────────────────────────────────────────────────────────────────
# import 가능 상수가 없는 detector 태그(adapter 가 ``votes=[리터럴]`` 로 emit)는 여기 리터럴로 두고
# ``tests/unit/test_playbook_score.py`` 의 drift-guard 가 signal_unit_registry 튜플 멤버십으로
# 핀한다(``screeners.LITERAL_GUARDED_TAGS`` 와 같은 규율). 계층 경계상 strategies → learning
# import 를 새로 만들지 않기 위해 가드를 테스트 쪽에 둔다.
TAG_VCP = "VCP_DETECTED"
TAG_CUP_HANDLE = "CUP_HANDLE_DETECTED"
TAG_MOMENTUM_52W = "MOMENTUM_52W_BREAKOUT_DETECTED"
TAG_VOLUME_DRYUP = "VOLUME_DRYUP_PULLBACK_DETECTED"
TAG_MONEY_SURGE = "VOLUME_MONEY_SURGE_DETECTED"
TAG_GAPDOWN_RECLAIM = "GAPDOWN_RECLAIM_DETECTED"
BASE_STRUCTURE_TAGS: tuple[str, ...] = (TAG_VCP, TAG_CUP_HANDLE, TAG_MOMENTUM_52W)

# ── 상수(전부 기존 코드값 재사용 — 신규 매직넘버 0) ──────────────────────────────────────
_CONFLUENCE = ConfluenceParams()  # min_count_for_confluence=2 (confluence 인정 임계)
_CONNORS = ConnorsRsiParams()     # oversold_strong=5 · oversold=15 (half-open band)
_PULLBACK = PullbackParams()      # pullback_lo=0.90 · pullback_hi=0.95 (closed band)
# 촉매 신선도 상한(초) — KR 정규장(~6.5h) 윈도우. ``entry.activation.conditions`` 의
# ``catalyst_max_age_sec`` 기본값과 같은 크기이며 ``candidate_ranker`` 가 이 상수를 재사용한다
# (구 ``candidate_ranker._EVENT_CATALYST_MAX_AGE_SEC`` 사본 폐기 — 값 1곳).
CATALYST_MAX_AGE_SEC = 23400.0

# ── 축 상태 어휘 ─────────────────────────────────────────────────────────────────────────
AXIS_STATE_SCORED = "scored"                    # 입력이 있어 점수가 났다
AXIS_STATE_ABSENT_DATA = "absent_data"          # 축은 선언됐으나 이 후보에 입력 없음 → 분모 제외
AXIS_STATE_ABSENT_PRODUCER = "absent_producer"  # 생산자 자체가 없다(스펙 absent=True) → 영구 제외
AXIS_STATES: frozenset[str] = frozenset(
    {AXIS_STATE_SCORED, AXIS_STATE_ABSENT_DATA, AXIS_STATE_ABSENT_PRODUCER}
)

#: 점수를 낼 최소 채점 축 수. 미만이면 ``score=None``(honest — 얇은 표본을 점수로 위장하지 않는다).
#: 출하 스펙의 실측 축 수는 4~8 개(``STRATEGY_REGISTRY``: S07 4 · S09/S10/S08 6 · S03s/S06 7 ·
#: S04 8)라 3 은 "선언 축의 절반도 못 쟀다"를 가르는 자리다. 발명한 임계라 **미검증 prior
#: ``[U]``** — 재교정은 ``PLAN.md`` MEA-12.
MIN_SCORED_AXES = 3


@dataclass(frozen=True)
class ScoreAxis:
    """셋업이 선언하는 채점 축 1개.

    ``weight`` 는 현재 전부 1.0(등가중 prior ``[U]`` — 재교정은 ``PLAN.md`` MEA-12).
    ``absent=True`` = **생산자 부재 선언**: 채점기가 입력을 읽지 않고 영구히 분모에서 뺀다.
    """

    name: str
    weight: float = 1.0
    absent: bool = False

    def __post_init__(self) -> None:
        if self.name not in AXIS_SCORERS:
            raise ValueError(f"ScoreAxis: unknown axis {self.name!r}")
        if not (
            isinstance(self.weight, (int, float))
            and not isinstance(self.weight, bool)
            and math.isfinite(self.weight)
            and self.weight > 0
        ):
            raise ValueError(f"ScoreAxis {self.name}: weight must be finite and > 0")


@dataclass(frozen=True)
class PlaybookScoreInput:
    """채점기 입력 — 스캔이 **이미 산출한 사실**만 담는다(새 계산·새 fetch 0)."""

    playbook: str
    archetype: str
    price: float | None = None
    atr: float | None = None
    rvol: float | None = None
    raw_factors: Mapping[str, float] = field(default_factory=dict)
    #: 이 후보에 실린 detector 태그 집합. **None = 검출 층이 돌지 않았다**(태그 축 전부
    #: ``absent_data``) · 빈 집합 = 돌았는데 하나도 안 붙었다(태그 축 **0 점**). 둘을 같은 값으로
    #: 접으면 "검출 실패"가 "특징 없음"으로 둔갑한다(원칙 D).
    votes: frozenset[str] | None = None
    key_levels: Mapping[str, float] = field(default_factory=dict)
    trigger_chain: tuple[str, ...] = ()
    support_zone_count: int | None = None
    resistance_zone_count: int | None = None


@dataclass(frozen=True)
class AxisScore:
    axis: str
    weight: float
    score: float | None
    state: str

    def to_dict(self) -> dict[str, object]:
        return {
            "axis": self.axis,
            "weight": self.weight,
            "score": self.score,
            "state": self.state,
        }


@dataclass(frozen=True)
class PlaybookScore:
    """플레이북 점수 + 근거 분해. ``score is None`` = 채점 가능한 축이 하나도 없었다(honest)."""

    playbook: str
    score: float | None
    axes: tuple[AxisScore, ...]

    @property
    def scored_axes(self) -> int:
        return sum(1 for a in self.axes if a.state == AXIS_STATE_SCORED)

    def to_dict(self) -> dict[str, object]:
        # ``score`` 를 같이 싣는다: 소비자(후보 파일 ``score_breakdown``·대시보드)가 분해만 보고
        # 총점을 재계산하면 재정규화 규칙이 두 곳에 생긴다(이원화).
        return {
            "playbook": self.playbook,
            "score": self.score,
            "axes": [a.to_dict() for a in self.axes],
        }


# ── 축 스코어러 (raw → 0~100 | None) ─────────────────────────────────────────────────────
def _finite(value: object) -> float | None:
    if value is None or isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    v = float(value)
    return v if math.isfinite(v) else None


def _tag_present(inp: PlaybookScoreInput, tags: tuple[str, ...]) -> float | None:
    """태그 존재 = 100 · 부재 = **0**(검출 층이 돌았다는 사실) · ``votes is None`` = None(미가동).

    ``votes`` 는 스캔이 그 후보에 붙인 detector 태그 **전량**이다. 집합이 주어졌다면 검출기는
    실행됐고 "이 형상이 없다"는 관측 결과다 — 그것을 absent 로 접으면 형상이 없는 후보가 분모에서
    그 축을 빼고 남은 축 평균으로 올라선다(결측 면죄부).
    """
    if inp.votes is None:
        return None
    return 100.0 if any(t in inp.votes for t in tags) else 0.0


def _tag_ordinal(inp: PlaybookScoreInput, order: tuple[str, ...]) -> float | None:
    """상호배타 **상태** 태그 → equal-step ordinal(낮은 인덱스 = 약). 어느 태그도 없으면 None.

    :func:`_tag_present` 와 달리 부재를 0 으로 내리지 않는다: 이 축들은 "상태를 분류했다"를
    전제로 한 등급(BROKEN<HOLD<RECLAIM 등)이라, 분류가 없으면 최약 상태가 아니라 **미분류**다.
    """
    if inp.votes is None:
        return None
    for idx, tag in enumerate(order):
        if tag in inp.votes:
            return ordinal_score(float(idx), n_levels=len(order))
    return None


def _score_level_strength(inp: PlaybookScoreInput) -> float | None:
    """작전 레벨의 confluence 두께. 돌파 = 저항 zone, 그 외 = 지지 zone.

    ``min(count / min_count_for_confluence, 1) x 100`` — 임계는 confluence 인정 기준
    (``ConfluenceParams.min_count_for_confluence`` = 2) 그대로다(신규 상수 0).
    """
    count = inp.resistance_zone_count if inp.archetype == "BREAKOUT" else inp.support_zone_count
    if count is None or count <= 0:
        return None
    return min(count / _CONFLUENCE.min_count_for_confluence, 1.0) * 100.0


def _score_level_distance(inp: PlaybookScoreInput) -> float | None:
    """현재가 ↔ 이 셋업의 트리거 레벨 거리(ATR). 스카우트 근접식 재사용(0.5ATR≈100·2ATR=0)."""
    price, atr = _finite(inp.price), _finite(inp.atr)
    if price is None or price <= 0 or atr is None or atr <= 0:
        return None
    for source in inp.trigger_chain:
        level = _finite(inp.key_levels.get(source.rsplit(".", 1)[-1]))
        if level is None or level <= 0:
            continue
        dist_atr = abs(price - level) / atr
        span = LEVEL_PROXIMITY_ATR_SPAN
        return max(0.0, (span - dist_atr) / span) * 100.0
    return None


def _score_rvol(inp: PlaybookScoreInput) -> float | None:
    """완료봉 RVOL. 스카우트와 **같은 정규화**(cap 10x = 100점) — 신규 상수 0."""
    rvol = _finite(inp.rvol)
    if rvol is None or rvol <= 0:
        return None
    return min(rvol / RVOL_NORMALIZE_CAP, 1.0) * 100.0


def _score_trend(inp: PlaybookScoreInput) -> float | None:
    return ordinal_score(_finite(inp.raw_factors.get("trend_state_ord")), n_levels=len(TrendState))


def _score_trend_template(inp: PlaybookScoreInput) -> float | None:
    return _tag_ordinal(inp, (TREND_TEMPLATE_FAIL, TREND_TEMPLATE_NEAR, TREND_TEMPLATE_PASS))


def _score_leadership(inp: PlaybookScoreInput) -> float | None:
    """횡단면 rating 3종의 available-mean(이미 universe percentile → affine·재rank 금지)."""
    scores = [
        s
        for key in ("rs_rating", "residual_mom_rating", "dynamic_mom_rating")
        if (s := momentum_affine(_finite(inp.raw_factors.get(key)))) is not None
    ]
    return sum(scores) / len(scores) if scores else None


def _score_sector_rs(inp: PlaybookScoreInput) -> float | None:
    """섹터 RS percentile(이미 0-100 정규화) pass-through, 없으면 리더 태그 binary."""
    v = _finite(inp.raw_factors.get("sector_rs_pctile"))
    if v is not None and 0.0 <= v <= 100.0:
        return v
    return _tag_present(inp, (TAG_SECTOR_LEADING,))


def _score_overhead_room(inp: PlaybookScoreInput) -> float | None:
    return _tag_ordinal(
        inp, (OVERHEAD_SUPPLY_HEAVY, OVERHEAD_SUPPLY_LIGHT, OVERHEAD_SUPPLY_CLEAR)
    )


def _score_base_structure(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, BASE_STRUCTURE_TAGS)


def _score_pullback_depth(inp: PlaybookScoreInput) -> float | None:
    return reversion_band(
        _finite(inp.raw_factors.get("pullback_ratio")),
        good_lo=_PULLBACK.pullback_lo,
        good_hi=_PULLBACK.pullback_hi,
        hi_inclusive=True,
    )


def _score_volume_dryup(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (TAG_VOLUME_DRYUP,))


def _score_support_state(inp: PlaybookScoreInput) -> float | None:
    return _tag_ordinal(
        inp, (TAG_SUPPORT_ZONE_BROKEN, TAG_SUPPORT_ZONE_HOLD, TAG_SUPPORT_ZONE_RECLAIM)
    )


def _score_oversold_reversion(inp: PlaybookScoreInput) -> float | None:
    return reversion_band(
        _finite(inp.raw_factors.get("connors_rsi")),
        good_lo=_CONNORS.oversold_strong,
        good_hi=_CONNORS.oversold,
    )


def _score_reversal_confirm(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (TAG_REVERSAL_CONFIRMED,))


def _score_spring_shape(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (WYCKOFF_SPRING_DETECTED,))


def _score_money_surge(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (TAG_MONEY_SURGE,))


def _score_gap_reclaim(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (TAG_GAPDOWN_RECLAIM,))


def _score_catalyst_freshness(inp: PlaybookScoreInput) -> float | None:
    """촉매 나이 → 신선도. 0초=100 · 세션 윈도우(23,400s) 이상=0. 음수 나이는 look-ahead → None."""
    age = _finite(inp.key_levels.get(KEY_CATALYST_AGE_SEC))
    if age is None or age < 0:
        return None
    return max(0.0, (CATALYST_MAX_AGE_SEC - age) / CATALYST_MAX_AGE_SEC) * 100.0


def _score_news_velocity(inp: PlaybookScoreInput) -> float | None:
    return _tag_present(inp, (TAG_NEWS_VELOCITY,))


def _score_premarket_range(inp: PlaybookScoreInput) -> float | None:
    """프리마켓 레인지 — 생산자 부재(분봉 provider 가 09:00 부터만 fetch). 항상 None.

    스펙이 ``absent=True`` 로 선언하므로 채점기는 이 함수를 호출하지 않는다. 함수를 남기는
    이유는 축 어휘 검증(``ScoreAxis.__post_init__``)이 등록된 축만 허용하기 때문이다.
    """
    return None


AXIS_SCORERS: dict[str, Callable[[PlaybookScoreInput], float | None]] = {
    AXIS_LEVEL_STRENGTH: _score_level_strength,
    AXIS_LEVEL_DISTANCE: _score_level_distance,
    AXIS_RVOL: _score_rvol,
    AXIS_TREND: _score_trend,
    AXIS_TREND_TEMPLATE: _score_trend_template,
    AXIS_LEADERSHIP: _score_leadership,
    AXIS_SECTOR_RS: _score_sector_rs,
    AXIS_OVERHEAD_ROOM: _score_overhead_room,
    AXIS_BASE_STRUCTURE: _score_base_structure,
    AXIS_PULLBACK_DEPTH: _score_pullback_depth,
    AXIS_VOLUME_DRYUP: _score_volume_dryup,
    AXIS_SUPPORT_STATE: _score_support_state,
    AXIS_OVERSOLD_REVERSION: _score_oversold_reversion,
    AXIS_REVERSAL_CONFIRM: _score_reversal_confirm,
    AXIS_SPRING_SHAPE: _score_spring_shape,
    AXIS_MONEY_SURGE: _score_money_surge,
    AXIS_GAP_RECLAIM: _score_gap_reclaim,
    AXIS_CATALYST_FRESHNESS: _score_catalyst_freshness,
    AXIS_NEWS_VELOCITY: _score_news_velocity,
    AXIS_PREMARKET_RANGE: _score_premarket_range,
}
AXIS_NAMES: tuple[str, ...] = tuple(AXIS_SCORERS)


def score_playbook(axes: tuple[ScoreAxis, ...], inp: PlaybookScoreInput) -> PlaybookScore:
    """선언된 축으로 이 후보를 채점한다 — available-weight 재정규화(결측 무벌점).

    ``score = sum(w_i * s_i) / sum(w_i)`` (i = 점수가 난 축만). 채점된 축이
    :data:`MIN_SCORED_AXES` 미만이면 ``score=None``(날조 금지 — 축 1~2 개로 낸 평균은 그 셋업의
    규칙을 잰 값이 아니다). 호출부가 정직 폴백을 고른다.
    """
    rows: list[AxisScore] = []
    num = 0.0
    den = 0.0
    for axis in axes:
        if axis.absent:
            rows.append(AxisScore(axis.name, axis.weight, None, AXIS_STATE_ABSENT_PRODUCER))
            continue
        raw = AXIS_SCORERS[axis.name](inp)
        if raw is None or not math.isfinite(raw):
            rows.append(AxisScore(axis.name, axis.weight, None, AXIS_STATE_ABSENT_DATA))
            continue
        value = min(100.0, max(0.0, float(raw)))
        rows.append(AxisScore(axis.name, axis.weight, round(value, 2), AXIS_STATE_SCORED))
        num += axis.weight * value
        den += axis.weight
    n_scored = sum(1 for r in rows if r.state == AXIS_STATE_SCORED)
    score = round(num / den, 2) if den > 0 and n_scored >= MIN_SCORED_AXES else None
    return PlaybookScore(playbook=inp.playbook, score=score, axes=tuple(rows))


__all__ = [
    "AXIS_BASE_STRUCTURE",
    "AXIS_CATALYST_FRESHNESS",
    "AXIS_GAP_RECLAIM",
    "AXIS_LEADERSHIP",
    "AXIS_LEVEL_DISTANCE",
    "AXIS_LEVEL_STRENGTH",
    "AXIS_MONEY_SURGE",
    "AXIS_NAMES",
    "AXIS_NEWS_VELOCITY",
    "AXIS_OVERHEAD_ROOM",
    "AXIS_OVERSOLD_REVERSION",
    "AXIS_PREMARKET_RANGE",
    "AXIS_PULLBACK_DEPTH",
    "AXIS_REVERSAL_CONFIRM",
    "AXIS_RVOL",
    "AXIS_SCORERS",
    "AXIS_SECTOR_RS",
    "AXIS_SPRING_SHAPE",
    "AXIS_STATES",
    "AXIS_STATE_ABSENT_DATA",
    "AXIS_STATE_ABSENT_PRODUCER",
    "AXIS_STATE_SCORED",
    "AXIS_SUPPORT_STATE",
    "AXIS_TREND",
    "AXIS_TREND_TEMPLATE",
    "AXIS_VOLUME_DRYUP",
    "BASE_STRUCTURE_TAGS",
    "CATALYST_MAX_AGE_SEC",
    "MIN_SCORED_AXES",
    "AxisScore",
    "PlaybookScore",
    "PlaybookScoreInput",
    "ScoreAxis",
    "score_playbook",
]
