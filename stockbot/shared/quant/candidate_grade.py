"""후보 5축 confluence 등급(A/B/C) 산출 **커널** — KR/US 공용 SSOT (DK-18 S11-g 승격).

기원은 KR ``trade.strategy.ranking.candidate_ranker.compute_candidate_grade``(S7(b))이고 계산은
한 줄도 바뀌지 않았다. 위치만 커널로 올렸다: ``us_trade/**`` 는 계층 경계상 ``trade.strategy`` 를
import 할 수 없어(``tests/unit/test_us_layer_boundary.py``), 미장이 같은 등급을 매기려면 ①KR 산출기를
복제하거나 ②커널로 올리거나 둘뿐이었다. 복제는 이원화(원칙 F)라 위치를 고쳤다 — ``factor_momentum``
태그 승격(S11-f)·``sector_rs`` 선례와 같은 이동이다.

## 시장 어휘는 **호출자가 주입**한다 (커널에 리터럴 0)

축 판정 규칙은 시장 중립이지만 그 규칙이 읽는 **어휘**는 시장마다 다르다:

* 검색식(``screener_tags``) — KR 은 ``trade.strategy.ranking.screeners.SCREENER_TAGS`` 15종,
  US 는 그 층 자체가 없다. ``None`` = "이 시장엔 검색식 층이 없다" = 축 **결측**(0 점 아님).
* 리더 태그(``leader_tags``) — KR 은 ``RS_LEADER``/``COUNTER_TREND_LEADER``, US 는
  ``RESIDUAL_MOMENTUM_LEADER``/``COUNTER_TREND_LEADER``(US 엔 RS rating 생산자가 없고 잔차 모멘텀
  횡단면이 그 자리를 대신한다).
* 리더십 rating 키(``leadership_rating_keys``) — 그 시장에서 "횡단면 rating 을 실제로 쟀나"를
  가리키는 raw_factor 이름. 하나도 없으면 리더십 축은 "리더 아님"이 아니라 **못 쟀다**이다.

커널이 이 문자열들을 들고 있지 않으므로 KR/US 어느 쪽도 사본을 만들 수 없고, 어휘가 바뀌면 그
시장의 SSOT 한 곳만 바뀐다.

## 등급은 **가중 0** 이다

랭킹·사이징·진입 게이트에 들어가지 않는다(측정 없는 가중 금지 — 원칙 E/G). 표시 + forward 측정
등재 전용이며, 판정 계약은 :class:`trade.shared.contracts.candidate_schema.GradeMeasurementContract`
가 후보 파일과 함께 **동결**한다(사후 지표 갈아타기 차단). 정산기 =
``trade.learn.measurement.candidate_grade_forward``.

## 결측은 0 이 아니다 (원칙 D)

"못 쟀다"면 ``axes_missing`` 에 남고 적중 수에서 빠진다. 결측을 0 으로 강등하면 데이터가 없는
종목이 조용히 C 로 밀려 **측정 실패가 후보 품질로 둔갑**한다.

⚠️ **컷은 절대 적중 수다**(A>=3축 · B>=2축). 측정 가능한 축이 적은 시장(현재 US: 검색식 층 부재 +
support confluence cohort 미산출)은 구조적으로 A 에 닿기 어렵다 — 이것은 결함이 아니라 커버리지
사실이며 ``axes_missing`` 이 그 이유를 들고 있다. 등급을 커버리지로 정규화하지 않는 이유는 그 순간
"2 축 중 2 적중"과 "5 축 중 2 적중"이 같은 A 가 되어 **측정 안 된 축이 프리미엄으로 둔갑**하기
때문이다. rank-IC 정산은 같은 파일(= 같은 시장·같은 커버리지) 안에서 하므로 이 절대 컷이 측정을
왜곡하지 않는다.
"""
from __future__ import annotations

import math
import os
from collections.abc import Sequence

from stockbot.shared.contracts.candidate_schema import (
    GRADE_BASIS_UNMEASURED_PRIOR,
    CandidateGrade,
    GradeMeasurementContract,
)

GRADE_AXIS_SCREENER_HIT = "SCREENER_HIT"              # 명명 검색식 1개 이상 매칭
GRADE_AXIS_CANDIDATE_TYPES = "CANDIDATE_TYPES"        # 분류 유형 다중 성립(셋업 중첩)
GRADE_AXIS_SUPPORT_CONFLUENCE = "SUPPORT_CONFLUENCE"  # 지지 confluence zone 밀집
GRADE_AXIS_LEADERSHIP = "LEADERSHIP"                  # 횡단면 상대강도/역행 강도 리더
GRADE_AXIS_PLAYBOOK_SCORE = "PLAYBOOK_SCORE"          # 플레이북별 채점(STR-17) 이 컷 이상
GRADE_AXES: tuple[str, ...] = (
    GRADE_AXIS_SCREENER_HIT,
    GRADE_AXIS_CANDIDATE_TYPES,
    GRADE_AXIS_SUPPORT_CONFLUENCE,
    GRADE_AXIS_LEADERSHIP,
    GRADE_AXIS_PLAYBOOK_SCORE,
)
# 축 임계 prior — 2026-09-03 실측 교차표(그날 KR 173 후보: hit>=1 34건·types>=3 52건·szc>=2 113건)에서
# 각 축이 대략 상위 20~65% 를 가르도록 잡은 값이다. UNMEASURED_PRIOR(forward edge 미검증).
GRADE_TYPES_MIN = 3
GRADE_SUPPORT_ZONE_MIN = 2
# STR-17 플레이북 점수 축의 컷. **발명한 값이 아니라 기존 등급 컷의 비율을 그대로 옮긴 것**이다:
# B 컷 = 4 축 중 2 축 = 50% → 플레이북 점수 50.0 이상이면 "이 셋업 기준 중간 이상". UNMEASURED_PRIOR
# 이며 재교정은 ``PLAN.md`` MEA-12(지표 검산) 소관이다. env 로 재교정 가능.
GRADE_PLAYBOOK_SCORE_MIN = 50.0

GRADE_A_MIN_AXES_ENV = "CANDIDATE_GRADE_A_MIN_AXES"
GRADE_B_MIN_AXES_ENV = "CANDIDATE_GRADE_B_MIN_AXES"
GRADE_PLAYBOOK_SCORE_MIN_ENV = "CANDIDATE_GRADE_PLAYBOOK_SCORE_MIN"


def _env_grade_cut(name: str, default: int) -> int:
    """등급 컷오프 env(양수 int). **부재 = prior · 설정했는데 무효 = fail-loud**.

    운영자가 값을 적었다면 그 값이 쓰인다고 믿는다. 조용히 prior 로 되돌리면 오타 하나가
    "재교정했다고 믿는 컷"과 "실제로 쓰인 컷"을 갈라놓고, 그 괴리는 등급 분포가 이상해진
    한참 뒤에야 드러난다(§1 표기 ≠ 상태).
    """
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        v = int(str(raw).strip())
    except (TypeError, ValueError) as exc:
        raise ValueError(f"{name} must be a positive int, got {raw!r}") from exc
    if v <= 0:
        raise ValueError(f"{name} must be a positive int, got {raw!r}")
    return v


def playbook_score_cut() -> float:
    """플레이북 점수 축의 적중 컷(0~100). **부재 = prior 50.0**(= B 컷 2/4 비율) · 무효 = fail-loud.

    :func:`_env_grade_cut` 와 같은 규율 — 설정된 값이 조용히 무시되면 재교정이 일어났다고 믿는
    상태와 실제 상태가 갈린다. 이 컷은 등급 커널과 conviction ``playbook_tier`` 가 **같이** 읽으므로
    한쪽만 폴백하면 두 소비자가 다른 컷을 쓰게 된다.
    """
    raw = os.getenv(GRADE_PLAYBOOK_SCORE_MIN_ENV)
    if raw is None or str(raw).strip() == "":
        return GRADE_PLAYBOOK_SCORE_MIN
    try:
        v = float(str(raw).strip())
    except (TypeError, ValueError) as exc:
        raise ValueError(
            f"{GRADE_PLAYBOOK_SCORE_MIN_ENV} must be a 0~100 score, got {raw!r}"
        ) from exc
    if not (math.isfinite(v) and 0.0 <= v <= 100.0):
        raise ValueError(
            f"{GRADE_PLAYBOOK_SCORE_MIN_ENV} must be a 0~100 score, got {raw!r}"
        )
    return v


def grade_cutoffs() -> tuple[int, int]:
    """(A 컷, B 컷) — 적중 축 수 기준. A>=3 / B>=2 / 나머지 C 가 prior(env 로 재교정)."""
    a = _env_grade_cut(GRADE_A_MIN_AXES_ENV, 3)
    b = _env_grade_cut(GRADE_B_MIN_AXES_ENV, 2)
    return a, min(b, a)   # B 컷이 A 컷을 넘으면 등급이 뒤집힌다 → 구조적으로 봉쇄


def compute_candidate_grade(
    votes: Sequence[str],
    candidate_types: Sequence[str],
    *,
    support_zone_count: int | None,
    leadership_measured: bool,
    screener_tags: Sequence[str] | None,
    leader_tags: Sequence[str],
    playbook_score: float | None,
) -> CandidateGrade:
    """5축 confluence → A/B/C 등급. 결정론·부수효과 없음.

    **순수 함수는 아니다**: 컷(:func:`grade_cutoffs`·:func:`playbook_score_cut`)을 프로세스 env 에서
    읽는다 — 같은 인자라도 env 가 다르면 결과가 다르다. 그래서 그 컷은 ``measurement_contract``
    (``rule_version``)에 동결돼 후보 파일과 함께 나간다(사후 컷 갈아타기 차단).

    ``votes`` = 이 후보에 실제로 실린 **문자열 태그**(US 처럼 dict provenance 가 섞인 원장은
    호출자가 문자열만 걸러 넘긴다 — 커널은 형 변환을 하지 않는다).
    ``support_zone_count`` None = 지지 zone 자체가 산출되지 않음(= 못 쟀다) → 축 제외.
    ``leadership_measured`` False = 그 시장/그 패스에서 횡단면 rating 이 없었다(= 못 쟀다) → 축 제외.
    ``screener_tags`` None = 검색식 층 부재(= 못 쟀다) → 축 제외. 빈 시퀀스는 "층은 있으나 매칭
    0" 이라 **미적중**이다(둘은 다른 사실이다).
    ``playbook_score`` None = 이 후보에 채점 가능한 플레이북이 없었다(진입권한 미부여 또는 축
    전무·STR-17) → 축 제외. 값이 있으면 :func:`playbook_score_cut` 이상일 때 적중이다.
    """
    vote_set = frozenset(votes)
    hit: list[str] = []
    missing: list[str] = []

    if screener_tags is None:
        missing.append(GRADE_AXIS_SCREENER_HIT)
    elif any(tag in vote_set for tag in screener_tags):
        hit.append(GRADE_AXIS_SCREENER_HIT)
    if len(candidate_types) >= GRADE_TYPES_MIN:
        hit.append(GRADE_AXIS_CANDIDATE_TYPES)
    if support_zone_count is None:
        missing.append(GRADE_AXIS_SUPPORT_CONFLUENCE)
    elif support_zone_count >= GRADE_SUPPORT_ZONE_MIN:
        hit.append(GRADE_AXIS_SUPPORT_CONFLUENCE)
    if not leadership_measured:
        missing.append(GRADE_AXIS_LEADERSHIP)   # 횡단면 rating 부재 = 측정 불가
    elif any(tag in vote_set for tag in leader_tags):
        hit.append(GRADE_AXIS_LEADERSHIP)
    if playbook_score is None or not math.isfinite(float(playbook_score)):
        missing.append(GRADE_AXIS_PLAYBOOK_SCORE)   # 채점 가능한 플레이북 없음 = 측정 불가
    elif float(playbook_score) >= playbook_score_cut():
        hit.append(GRADE_AXIS_PLAYBOOK_SCORE)

    a_cut, b_cut = grade_cutoffs()
    n = len(hit)
    grade = "A" if n >= a_cut else ("B" if n >= b_cut else "C")
    return CandidateGrade(
        grade=grade,
        axes_hit=tuple(hit),
        axes_missing=tuple(missing),
        basis=GRADE_BASIS_UNMEASURED_PRIOR,
        # 판정에 실제로 쓰인 컷을 계약에 동결한다 — 규칙이 바뀐 뒤 옛 후보 파일을 새 규칙으로
        # 정산하면 rank-IC 가 두 규칙의 혼합이 된다(사후 선택 편의).
        measurement_contract=GradeMeasurementContract(
            rule_version=grade_rule_version(a_cut, b_cut, playbook_score_cut()),
        ),
    )


def grade_rule_version(a_cut: int, b_cut: int, playbook_cut: float) -> str:
    """이 판정에 쓰인 **규칙 식별자**(축 집합 + 컷) — 정산기가 규칙 혼합을 거르는 키.

    축 집합이 바뀌거나 컷이 재교정되면 문자열이 달라진다. 값 자체를 담으므로 코드를 보지 않아도
    "그때 무슨 규칙이었나"를 후보 파일만으로 읽을 수 있다.
    """
    return f"axes{len(GRADE_AXES)}:a{a_cut}:b{b_cut}:pb{playbook_cut:g}"


__all__ = [
    "GRADE_AXES",
    "GRADE_AXIS_CANDIDATE_TYPES",
    "GRADE_AXIS_LEADERSHIP",
    "GRADE_AXIS_PLAYBOOK_SCORE",
    "GRADE_AXIS_SCREENER_HIT",
    "GRADE_AXIS_SUPPORT_CONFLUENCE",
    "GRADE_A_MIN_AXES_ENV",
    "GRADE_B_MIN_AXES_ENV",
    "GRADE_PLAYBOOK_SCORE_MIN",
    "GRADE_PLAYBOOK_SCORE_MIN_ENV",
    "GRADE_SUPPORT_ZONE_MIN",
    "GRADE_TYPES_MIN",
    "compute_candidate_grade",
    "grade_cutoffs",
    "grade_rule_version",
    "playbook_score_cut",
]
