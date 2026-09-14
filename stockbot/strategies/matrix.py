"""스캔→진입 정합 매트릭스 — 전략 부착 단일 SSOT (D3-2·D3-3).

flow_V2/strategy/README.md §4 매트릭스 (D3-2·D3-3). owner 지시("일률 적용 금지"):
진입 전략·레벨 타임프레임·대기 방식은 **스캔 전략(1차 라벨)에 조건부**로 결정한다 — 돌파 임박 후보를
지지선 대기로 보내는 오배선을 원천 차단(원칙 H 분기표: 스캔 전략 어휘 전수 열거 → 테이블 기반 부착).

이 모듈이 통점 (d)의 근본 해소처다. 종전 playbook 부여 3계층(어댑터 하드코딩 stamp·registry emits·
랭커 cross-vote grant) + 5중 SSOT 동기 편집을 **매트릭스 lookup 단일 지점**으로 통일한다:
  · 어댑터는 이제 votes(DETECTED 태그)만 산출(``allowed_playbooks=[]``) — 진입권한 stamp 폐기.
  · 랭커가 후보의 스캔 전략으로 이 매트릭스를 lookup 해 ``allowed_playbooks`` 부여 + ``entry_strategy``(2차
    라벨)를 채운다(candidate_ranker._merge_specialist_votes·derive_entry_strategy_v0 대체).

매트릭스 행 키 = 스캔 전략(1차 라벨 어휘): ① playbook 名(11 — grant SSOT·identity 부여) ② SCREENER_*
cohort(15 — provenance·부여 0, 밑에 깔린 엔진 태그가 실 부여) ③ candidate_type coarse(8 — fallback·부여 0).
소스 34개 중 충돌 키(INTRADAY_ORB·SWING_BREAKOUT)가 dedup 되어 SCAN_ENTRY_MATRIX 총 32행.
행 값 = MatrixRow{entry_strategy(2차 라벨)·granted_playbooks} (+ trigger_intent 힌트는 entry_strategy
파생·표시 전용).

**날조 0 규율(원칙 A)**: playbook 행 entry_strategy 는 labels 에서 **파생**(중복 SSOT 신설 금지·
byte-identical). candidate_type 행은 대표 playbook 에서 파생(창작 금지). SCREENER 행만 lead 시드값
(research.md §2 D3-2 판정 + 트랙B 조사 표 — 돌파류=BREAKOUT_WAIT / SWING_QUALITY=SUPPORT_WAIT;
리터럴 원문은 조사 세션 산출·의미 정합 확인됨). 전 필드 import-time 드리프트 가드로 어휘 무결
(EntryStrategyLabel·PLAYBOOKS·SCREENER_TAGS·candidate_type 전수 커버). trade-inert: entry_strategy 는
표시·매트릭스 키 전용(랭킹/진입 게이트 무영향, 원칙 G); granted_playbooks 만 랭커 진입권한 부여(어댑터
stamp 승계·reconstruction byte-identical).

**W2-S6(2026-07-17·via-negativa 삭제·§3-J): 죽은 provenance 사본 3필드 ``stop_source``·
``fallback_archetype``·``level_tf`` 를 MatrixRow 에서 제거**했다. 이 값들은 런타임 소비자 0(표시-only)
이었고 거동 SSOT 는 별도다 — ①진입-TF 구조 스탑 = ``strategy_spec.eod_flatten`` + ``trade_plan.resolve_structure_stop_floor``
(``intraday_swing_low`` 우선·S-U2) ②실 스탑/archetype = ``StrategySpec.stop_source``·``StrategySpec.archetype``
(strategy_spec 직독) ③SCREENER-언더레이 archetype 정합 = candidate_writer 의 entry_strategy 재유도
(S5·select_primary_playbook). 사본을 남겨두면 미래에 이 값을 읽어 거동을 바꿀 때 SSOT 와 이원화될 위험이
있어(§3-J) 원천 제거했다. 로드맵 = flow_V2/strategy/plan.md §W2-S6.

**S9-b(2026-09-05): 리더십 근거 오버레이(``LEADERSHIP_EVIDENCE``·``leadership_evidence``) 추가**.
역행 강도(``COUNTER_TREND_LEADER``/``LAGGARD``)는 스캔 전략이 아니라 후보 태그라 **행이 아니다** —
어느 2차 라벨을 뒷받침하는 사실인지와 슬리브 지평만 표로 고정하는 별 계층이고, 행·부여·랭킹·
사이징에는 닿지 않는다(가중 0·measure-then-weight). 근거·기각한 두 대안은 그 절 주석에 있다.
"""
from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass

from stockbot.shared.contracts.candidate_schema import (
    CANDIDATE_TYPES,
    PLAYBOOK_ORDER,
    PLAYBOOKS,
    SLEEVES,
)
from stockbot.shared.contracts.strategy_catalog import (
    derive_engine_producer_playbooks,
    derive_ranker_granted_playbooks,
)
from stockbot.strategies.labels import (
    ENTRY_STRATEGY_LABELS,
    EntryStrategyLabel,
    derive_entry_strategy_v0,
)
from stockbot.strategies.ranking.screeners import (
    SCREENER_52W_HIGH_LEADER,
    SCREENER_CLOSE_BET_WHIPLASH,
    SCREENER_DAY_SCALP_VOLATILITY,
    SCREENER_EARNINGS_SURPRISE_DRIFT,
    SCREENER_LIMIT_UP_IMMINENT,
    SCREENER_MEGA_MULTIDAY,
    SCREENER_MEGA_MULTIDAY_NEAR,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR,
    SCREENER_PULLBACK_MOMENTUM_LEADER,
    SCREENER_SECTOR_ROTATION_LEADER,
    SCREENER_SEPA_STAGE2,
    SCREENER_SHORT_SQUEEZE_SETUP,
    SCREENER_SUPPLY_LEADER,
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
    SCREENER_THEME_LEADER,
)
from stockbot.strategies.signals.enrich.momentum import (
    TAG_COUNTER_TREND_LAGGARD,
    TAG_COUNTER_TREND_LEADER,
)

__all__ = [
    "LEADERSHIP_EVIDENCE",
    "SCAN_ENTRY_MATRIX",
    "SCAN_PLAYBOOK_GRANTED",
    "SCAN_PLAYBOOK_MISMATCH",
    "SCAN_PLAYBOOK_PROVENANCE",
    "SCAN_PLAYBOOK_UNKNOWN",
    "LeadershipEvidence",
    "MatrixRow",
    "classify_scan_playbook",
    "granted_playbooks",
    "leadership_evidence",
    "resolve_entry_strategy",
    "resolve_row",
]


# 대기 방식 힌트(표시 전용·derived) — 2차 라벨(EntryStrategyLabel)에서 1:1 파생(labels.py 주석 SSOT
# 재사용·창작 아님). 매트릭스 값 필드 계약이나 seed 를 늘리지 않으려 파생(via-negativa).
_INTENT_HINT: dict[str, str] = {
    EntryStrategyLabel.SUPPORT_WAIT.value: "지지선/지지존 터치 대기",
    EntryStrategyLabel.BREAKOUT_WAIT.value: "돌파 트리거 대기",
    EntryStrategyLabel.VWAP_RECLAIM_WAIT.value: "VWAP 회복 대기",
    EntryStrategyLabel.RETEST_WAIT.value: "돌파 후 되돌림 리테스트 대기",
    EntryStrategyLabel.REVERSAL_CONFIRM_WAIT.value: "반등 확인 대기",
    EntryStrategyLabel.IMMEDIATE.value: "즉시 진입(LOOSE)",
    EntryStrategyLabel.TRENDLINE_WAIT.value: "추세선(빗각) 터치 대기",
}


@dataclass(frozen=True)
class MatrixRow:
    """한 스캔 전략의 진입 부착 계약. ``granted_playbooks`` = 이 스캔 전략이 부여하는 진입권한
    (playbook 행 = identity·SCREENER/candidate_type 행 = () = 부여 0). ``entry_strategy`` = 2차 라벨
    (EntryStrategyLabel value·표시 계약). trigger_intent 는 entry_strategy 파생(표시 전용).
    (구 stop_source/fallback_archetype/level_tf 사본 = W2-S6 삭제 — 거동 SSOT=strategy_spec.)"""

    entry_strategy: str                  # EntryStrategyLabel value (2차 라벨)
    granted_playbooks: tuple[str, ...]   # 부여 진입권한(∈ PLAYBOOKS — playbook 행만 비고 나머지 ())

    @property
    def trigger_intent(self) -> str:
        """대기 방식 사람이-읽는 힌트(entry_strategy 파생·표시 전용)."""
        return _INTENT_HINT[self.entry_strategy]


# candidate_type(coarse 분류) → 대표 playbook. candidate_type 은 fallback provenance 라 진입권한을 부여하지
# 않으나(granted=()), 2차 라벨은 대표 전략에서 파생한다(창작 금지·원칙 A). CANDIDATE_TYPE_ORDER
# ↔ PLAYBOOK_ORDER homolog(candidate_schema 주석)에 정합. INTRADAY_ORB·SWING_BREAKOUT 은 playbook 키와
# 동명 충돌 → playbook 행이 그 키를 겸한다(아래 build 에서 skip; 부여는 reconstruction 전용이라 무해).
_CANDIDATE_TYPE_REPRESENTATIVE: dict[str, str] = {
    "INTRADAY_ORB": "INTRADAY_ORB",
    "INTRADAY_VWAP": "INTRADAY_VWAP_RECLAIM",
    "INTRADAY_MOMENTUM": "INTRADAY_MOMENTUM_CHASE",
    "SWING_BREAKOUT": "SWING_BREAKOUT",
    "SWING_PULLBACK": "SWING_PULLBACK_BUY",
    "SWING_TREND": "SWING_TREND_FOLLOW",
    "GAP_FOLLOW": "EVENT_GAP_FILL",
    "EVENT_DRIVEN": "EVENT_CONTINUATION",
}

# SCREENER_* cohort 시드(research §2 D3-2: 돌파류=BREAKOUT_WAIT / SWING_QUALITY 눌림류=SUPPORT_WAIT).
# granted=() — SCREENER 는 AND-조합 provenance 라 밑에 깔린 엔진 DETECTED 태그가 실 부여를 담당
# (reconstruction). tag -> entry_strategy(2차 라벨). (구 archetype/stop 사본 = W2-S6 삭제·SSOT=strategy_spec.)
_SCREENER_SEED: dict[str, str] = {
    SCREENER_SWING_QUALITY: EntryStrategyLabel.SUPPORT_WAIT.value,
    SCREENER_SEPA_STAGE2: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_MEGA_MULTIDAY: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_MEGA_MULTIDAY_NEAR: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR: EntryStrategyLabel.BREAKOUT_WAIT.value,
    # 급등일-되돌림 눌림 대장주(donsan 3-tier, D3-7): cohort 대표 대기 = T1/T2 지지 대기(SUPPORT_WAIT —
    # mpl_surge_low/지지이평이 confluence support 로 클러스터). T3(33~55% 통발)의 falling-knife 방어는
    # 별도 부여가 아니라 기존 CRR 반전확인 게이트(하락추세 ∧ 볼륨확장 리클레임 → VALUE_PULLBACK_BUY =
    # REVERSAL_CONFIRM_WAIT 행) 경유 — donsan "통발만" 보다 문헌근거 우위 채택. SCREENER 행이라 granted=()
    # (provenance) — 부여는 밑 엔진 태그 reconstruction 뿐(확대 0).
    SCREENER_PULLBACK_MOMENTUM_LEADER: EntryStrategyLabel.SUPPORT_WAIT.value,
    # A1~A3(alpha_loop): 테마 대장주·상한가 임박 = 모멘텀 추종(돌파 대기·SEPA/MEGA 계열 동형) → BREAKOUT_WAIT.
    # 단타 변동성(DAY_SCALP)은 즉시 진입 성격(B-1 LOOSE 트랙) → entry_strategy=IMMEDIATE(실재 라벨).
    SCREENER_THEME_LEADER: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_LIMIT_UP_IMMINENT: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_DAY_SCALP_VOLATILITY: EntryStrategyLabel.IMMEDIATE.value,
    # B3(alpha_loop): 종가배팅 Whiplash = 종가 단일가 매수·익일 시가 청산 → entry_strategy=IMMEDIATE
    # (DAY_SCALP 과 동일 "대기 없는 즉시 진입" 판단).
    SCREENER_CLOSE_BET_WHIPLASH: EntryStrategyLabel.IMMEDIATE.value,
    # 배치2(2026-07-12): 커버리지 갭 4축. 수급 매집·PEAD = 완만 지속 축이라 눌림 대기(SUPPORT_WAIT —
    # 기관 매집은 지지 형성이 본질·PEAD 드리프트는 수 주 지속이라 추격보다 눌림 유리 [Grimes 얕은 되돌림
    # 정성 prior와 정합]). 스퀴즈·신고가·섹터로테이션 = 모멘텀 추종 축이라 돌파 대기(BREAKOUT_WAIT —
    # SEPA/MEGA 계열 동형). SCREENER 행 = provenance(granted=()).
    SCREENER_SUPPLY_LEADER: EntryStrategyLabel.SUPPORT_WAIT.value,
    SCREENER_SHORT_SQUEEZE_SETUP: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_EARNINGS_SURPRISE_DRIFT: EntryStrategyLabel.SUPPORT_WAIT.value,
    SCREENER_52W_HIGH_LEADER: EntryStrategyLabel.BREAKOUT_WAIT.value,
    SCREENER_SECTOR_ROTATION_LEADER: EntryStrategyLabel.BREAKOUT_WAIT.value,
}


def _playbook_row(pb: str) -> MatrixRow:
    """playbook 행 = labels(entry) 파생. granted=identity.
    entry 는 derive_entry_strategy_v0([pb]) — 종전 랭커 v0 와 byte-identical(playbook-primary 후보 불변)."""
    entry = derive_entry_strategy_v0([pb])
    if entry is None:  # 전 archetype 이 labels 매핑 커버(labels import 가드) — 방어
        raise RuntimeError(f"matrix: no entry_strategy derivable for playbook {pb!r}")
    return MatrixRow(entry_strategy=entry, granted_playbooks=(pb,))


def _build_matrix() -> dict[str, MatrixRow]:
    matrix: dict[str, MatrixRow] = {}
    # ① playbook 행(11 — grant SSOT·identity). PLAYBOOK_ORDER canonical 순.
    for pb in PLAYBOOK_ORDER:
        matrix[pb] = _playbook_row(pb)
    # ② SCREENER_* cohort 행(15 — provenance·부여 0). 시드값(research §2). (구 "5"는 A1~A3 초기
    #    시절 잔재 주석 — _SCREENER_SEED 는 15개, 상단 docstring §13 및 런타임 덤프와 정합.)
    for tag, entry in _SCREENER_SEED.items():
        matrix[tag] = MatrixRow(entry_strategy=entry, granted_playbooks=())
    # ③ candidate_type coarse 행(대표 playbook 파생·부여 0). 동명 충돌 키(INTRADAY_ORB·SWING_BREAKOUT)는
    #    playbook 행이 겸하므로 skip(부여는 reconstruction 전용 → candidate_type 경로로는 부여 안 됨).
    for ct, rep in _CANDIDATE_TYPE_REPRESENTATIVE.items():
        if ct in matrix:  # playbook 키와 동명(INTRADAY_ORB·SWING_BREAKOUT)
            continue
        matrix[ct] = MatrixRow(
            entry_strategy=matrix[rep].entry_strategy, granted_playbooks=(),
        )
    return matrix


SCAN_ENTRY_MATRIX: dict[str, MatrixRow] = _build_matrix()


# ── import-time 드리프트 가드(어휘 무결·미래 결합 J·grant SSOT 정합) ──────────────────────────────
def _validate_matrix() -> None:
    for key, row in SCAN_ENTRY_MATRIX.items():
        if row.entry_strategy not in ENTRY_STRATEGY_LABELS:
            raise RuntimeError(
                f"matrix[{key!r}].entry_strategy {row.entry_strategy!r} not in ENTRY_STRATEGY_LABELS")
        unknown = set(row.granted_playbooks) - PLAYBOOKS
        if unknown:
            raise RuntimeError(f"matrix[{key!r}].granted_playbooks unknown {sorted(unknown)}")
        # trigger_intent 파생 커버(entry_strategy 전 라벨이 힌트 맵에 존재)
        _ = row.trigger_intent
    # 어휘 전수 커버: 전 playbook / SCREENER_TAG / candidate_type 이 행을 가진다(누락 시 fallback 침묵).
    missing_pb = PLAYBOOKS - set(SCAN_ENTRY_MATRIX)
    if missing_pb:
        raise RuntimeError(f"matrix missing playbook rows: {sorted(missing_pb)}")
    missing_scr = set(SCREENER_TAGS) - set(SCAN_ENTRY_MATRIX)
    if missing_scr:
        raise RuntimeError(f"matrix missing SCREENER rows: {sorted(missing_scr)}")
    missing_ct = CANDIDATE_TYPES - set(SCAN_ENTRY_MATRIX)
    if missing_ct:
        raise RuntimeError(f"matrix missing candidate_type rows: {sorted(missing_ct)}")
    # playbook 행 = identity 부여(grant SSOT). 각 playbook 행의 granted == (그 playbook,).
    for pb in PLAYBOOK_ORDER:
        if SCAN_ENTRY_MATRIX[pb].granted_playbooks != (pb,):
            raise RuntimeError(
                f"matrix[{pb!r}].granted_playbooks must be identity ({pb!r},), "
                f"got {SCAN_ENTRY_MATRIX[pb].granted_playbooks}")
    # SCREENER 행 = 부여 0(provenance — 밑에 깔린 엔진 태그가 reconstruction 으로 실 부여).
    for tag in SCREENER_TAGS:
        if SCAN_ENTRY_MATRIX[tag].granted_playbooks != ():
            raise RuntimeError(f"matrix[{tag!r}] SCREENER row must not grant playbooks")
    # candidate_type 전용 행(동명 충돌 제외) = 부여 0.
    for ct in CANDIDATE_TYPES:
        if ct in PLAYBOOKS:  # 동명 충돌 키 = playbook 행이 겸(identity 부여) — reconstruction 만 부여
            continue
        if SCAN_ENTRY_MATRIX[ct].granted_playbooks != ():
            raise RuntimeError(f"matrix[{ct!r}] candidate_type row must not grant playbooks")
    # grant SSOT 정합: playbook 행 부여 union == strategy_catalog 의 전 playbook(엔진 + 랭커 producer).
    all_granted = {g for pb in PLAYBOOK_ORDER for g in SCAN_ENTRY_MATRIX[pb].granted_playbooks}
    if all_granted != PLAYBOOKS:
        raise RuntimeError(
            f"matrix playbook-row grants must cover PLAYBOOKS: "
            f"missing={sorted(PLAYBOOKS - all_granted)} extra={sorted(all_granted - PLAYBOOKS)}")
    # producer 분해 정합(카탈로그와 이원화 방지): 엔진 producer/랭커 producer playbook 각각 identity 부여됨.
    catalog_all = derive_engine_producer_playbooks() | derive_ranker_granted_playbooks()
    if catalog_all != PLAYBOOKS:  # 카탈로그 자체 불변식(방어 — strategy_catalog 가드와 동형)
        raise RuntimeError("strategy_catalog producer partition does not cover PLAYBOOKS")


_validate_matrix()


# ── 리더십 근거 오버레이(DK-18 S9-b · 가중 0 · 매트릭스 행 아님) ─────────────────────────────────
# 역행 강도(``COUNTER_TREND_*``)는 "지수가 빠진 날에도 자기 힘으로 오른 종목"(owner 의 '꿀종목')을
# 가리키는 **후보 engine_vote 태그**다 — 스캔 전략(1차 라벨)이 아니다. 그래서 배선 자리를 두 번
# 잘못 잡을 수 있고, 둘 다 명시적으로 기각했다(§3-J 미래 결합 · 원칙 G):
#   ✗ 매트릭스 **행**으로 등록: 어떤 후보의 ``scan_strategy`` 와도 일치하지 않아 영원히 죽은 행이 된다
#     (``derive_scan_strategy`` 는 SCREENER_TAGS·playbook·candidate_type 어휘만 낸다).
#   ✗ 새 **검색식(SCREENER_*)** 신설: primary 스캔 전략이 바뀌면서 ``resolve_scenario_template`` 가족이
#     달라지고 leg2 정책 → ``entry2`` → ``plan_qty_leg2`` 까지 흔든다. forward edge 를 아직 한 번도
#     재지 않은 축에 사이징 변경을 붙이는 것이라 measure-then-weight 위반이다.
# 채택 = **근거(evidence) 계층**. 태그가 *어느 2차 라벨을 뒷받침하는 사실인지* 와 *어느 슬리브 지평의
# 사실인지* 만 표로 고정하고, ``SCAN_ENTRY_MATRIX``·``granted_playbooks``·랭킹·사이징에는 닿지 않는다.
# 구조적 보증 = 아래 ``_validate_leadership_evidence`` 가 "근거 태그 ∩ 매트릭스 키 = ∅" 을 import-time
# 에 강제한다(미래에 실수로 행이 되는 경로를 원천 차단).
#
# 지평 근거(창작 아님·원칙 A): 이 축의 원천은 ``factor_momentum.ResidualMomentumParams``
# (lookback 252거래일 · skip 21거래일 = 12-1 잔차)의 **하락일 파티션**이다. 다일~다월 지평의 횡단면
# 사실이라 일중 대기 기제(VWAP 회복·ORB·즉시 진입)를 뒷받침할 수 없고, 다일 지속 진입(돌파 대기·
# 눌림 대기)만 뒷받침한다. 슬리브 힌트도 같은 근거에서 나온다(DAY 아님).
_COUNTER_TREND_CORROBORATES: tuple[str, ...] = (
    EntryStrategyLabel.BREAKOUT_WAIT.value,
    EntryStrategyLabel.SUPPORT_WAIT.value,
)
# 스캐너는 CORE 를 emit 하지 않는다(``candidate_schema`` 주석 — ``eligible_sleeves`` 는 DAY/SWING 만).
# 여기 CORE 가 있는 것은 **사람이 읽는 지평 힌트**이지 ``eligible_sleeves`` 주입이 아니다.
_COUNTER_TREND_SLEEVES: tuple[str, ...] = ("SWING", "CORE")


@dataclass(frozen=True)
class LeadershipEvidence:
    """횡단면 리더십 태그 1개의 근거 계약. 사이징·순위·진입권한 필드가 **존재하지 않는 것**이 불변식."""

    tag: str                          # engine_vote 태그(1차 출처 상수 — 리터럴 재작성 금지)
    label: str                        # 사람이 읽는 근거 문장
    corroborates: tuple[str, ...]     # 이 사실이 뒷받침하는 2차 라벨(⊆ ENTRY_STRATEGY_LABELS)
    sleeve_hint: tuple[str, ...]      # 이 사실이 속한 지평 슬리브(⊆ SLEEVES) — 표시 힌트·라우팅 아님
    caution: bool = False             # True = 부정 근거(진입 회피 사유 문자열 · 차단 아님)

    def line(self) -> str:
        """근거 문자열(슬리브 지평은 필드에서 파생 — 텍스트에 이중 SSOT 금지)."""
        return f"{self.label} [{'/'.join(self.sleeve_hint)} 지평]"


LEADERSHIP_EVIDENCE: dict[str, LeadershipEvidence] = {
    TAG_COUNTER_TREND_LEADER: LeadershipEvidence(
        tag=TAG_COUNTER_TREND_LEADER,
        label="역행 강도 리더 — 지수 하락일만 모은 잔차 누적이 횡단면 상위(하락장에도 자기 힘으로 오름)",
        corroborates=_COUNTER_TREND_CORROBORATES,
        sleeve_hint=_COUNTER_TREND_SLEEVES,
    ),
    TAG_COUNTER_TREND_LAGGARD: LeadershipEvidence(
        tag=TAG_COUNTER_TREND_LAGGARD,
        label=(
            "역행 강도 열위 — 지수 하락일 잔차가 횡단면 하위(하락장에서 더 밀림). "
            "진입 회피 사유이며 차단이 아니다"
        ),
        corroborates=_COUNTER_TREND_CORROBORATES,
        sleeve_hint=_COUNTER_TREND_SLEEVES,
        caution=True,
    ),
}


def _validate_leadership_evidence() -> None:
    for key, ev in LEADERSHIP_EVIDENCE.items():
        if ev.tag != key:
            raise RuntimeError(f"leadership evidence key {key!r} != tag {ev.tag!r}")
        if not ev.label.strip():
            raise RuntimeError(f"leadership evidence {key!r} has an empty label")
        unknown_entry = set(ev.corroborates) - ENTRY_STRATEGY_LABELS
        if unknown_entry or not ev.corroborates:
            raise RuntimeError(
                f"leadership evidence {key!r} corroborates unknown/empty entry labels "
                f"{sorted(unknown_entry)}")
        unknown_sleeve = set(ev.sleeve_hint) - SLEEVES
        if unknown_sleeve or not ev.sleeve_hint:
            raise RuntimeError(
                f"leadership evidence {key!r} sleeve_hint unknown/empty {sorted(unknown_sleeve)}")
        _ = ev.line()
    # 구조적 분리: 근거 태그는 매트릭스 **행 키가 될 수 없다**(행이 되는 순간 라우팅·템플릿·사이징에
    # 닿는다). 미래에 누가 같은 문자열을 스캔 전략 어휘로 승격하면 여기서 import-time fail-loud.
    collision = set(LEADERSHIP_EVIDENCE) & set(SCAN_ENTRY_MATRIX)
    if collision:
        raise RuntimeError(
            f"leadership evidence tags must not be matrix rows: {sorted(collision)}")


_validate_leadership_evidence()


def leadership_evidence(
    engine_votes: Iterable[str], *, entry_strategy: str | None = None
) -> tuple[str, ...]:
    """후보의 ``engine_votes`` → 리더십 근거 문자열(등록 순·중복 제거). 순수·결정론·부수효과 없음.

    ``entry_strategy`` 를 주면 **그 2차 라벨을 뒷받침하는 긍정 근거만** 낸다(다일 지평 사실을 일중
    대기 후보의 근거로 붙이는 오배선 차단). 부정 근거(``caution``)는 라벨과 무관하게 항상 낸다 —
    회피 사유를 진입 자세에 따라 감추면 그것이 곧 조용한 숨김이다(§3-O⑤).
    미등록 태그는 조용히 건너뛴다(날조 금지·원칙 A). 반환값은 **문자열뿐**이라 소비자가 이 값으로
    수량·순위를 만들 수 없다(계약으로 가중 0을 강제).
    """
    out: list[str] = []
    seen: set[str] = set()
    for vote in engine_votes:
        ev = LEADERSHIP_EVIDENCE.get(vote)
        if ev is None or vote in seen:
            continue
        if not ev.caution and entry_strategy is not None and entry_strategy not in ev.corroborates:
            continue
        seen.add(vote)
        out.append(ev.line())
    return tuple(out)


def resolve_row(scan_strategy: str | None) -> MatrixRow | None:
    """스캔 전략 → MatrixRow (미등록/None = None). 순수·결정론."""
    if scan_strategy is None:
        return None
    return SCAN_ENTRY_MATRIX.get(scan_strategy)


def resolve_entry_strategy(scan_strategy: str | None) -> str | None:
    """1차 primary 스캔 전략 → 2차 진입 라벨(EntryStrategyLabel value). 미등록/None = None(honest —
    라벨 부재만·조용한 차단 아님). derive_entry_strategy_v0 를 대체(scan-strategy 조건부·D3-2)."""
    row = resolve_row(scan_strategy)
    return row.entry_strategy if row is not None else None


# ── 스캔 라벨 ↔ 부착 playbook 정합 판정(W2-3, 2026-09-05 · 매트릭스 SSOT 단독) ────────────────────
# 9/4 KR 큐 실측: ``scan_strategy="INTRADAY_ORB"`` 인데 primary playbook 이 ``SWING_BREAKOUT`` 인
# 시나리오가 19건 있었다(그 반대 조합도 존재). 이런 어긋남을 **새 테이블로 재판정하지 않는다** —
# 어느 스캔 라벨이 어느 진입권한을 부여하는지의 SSOT 는 이미 ``SCAN_ENTRY_MATRIX`` 이므로 여기서
# 그 행만 읽어 4분류한다(원칙 H 분기표 · 이원화 0).
#: playbook 행이 그 playbook 을 실제로 부여함 = 1차 라벨과 부착 셋업이 같은 축.
SCAN_PLAYBOOK_GRANTED = "granted"
#: SCREENER/candidate_type 행 = 부여 0(provenance) — 밑에 깔린 엔진 태그가 실 부여. 어긋남 아님.
SCAN_PLAYBOOK_PROVENANCE = "provenance"
#: playbook 행인데 **다른** playbook 이 primary = 1차 라벨과 부착 셋업의 축이 다름(관측 대상).
SCAN_PLAYBOOK_MISMATCH = "mismatch"
#: 스캔 라벨 미상/미등록 또는 playbook 미상 = 판정 불능(honest — 정합/불일치 어느 쪽도 주장 안 함).
SCAN_PLAYBOOK_UNKNOWN = "unknown"


def classify_scan_playbook(
    scan_strategy: str | None, playbook: str | None
) -> str:
    """1차 스캔 라벨과 실제 부착된 primary playbook 의 정합을 매트릭스 행으로만 판정(순수·결정론).

    **판정일 뿐 차단이 아니다**(trade-inert): SCREENER 언더레이 조합에서 스캔 라벨과 부착 셋업이
    다른 것은 설계상 정상(``resolve_scenario_template`` docstring: "템플릿 가족은 SCREENER, 좌표
    앵커는 playbook")이라 mismatch 를 게이트로 쓰면 정상 조합을 죽인다. 이 값은 시나리오 레코드에
    provenance 로 각인돼 "왜 ORB 라벨 후보가 스윙 좌표를 갖는가"를 사후에 읽게 한다.
    """
    if not scan_strategy or not playbook:
        return SCAN_PLAYBOOK_UNKNOWN
    row = resolve_row(scan_strategy)
    if row is None:
        return SCAN_PLAYBOOK_UNKNOWN
    if not row.granted_playbooks:
        return SCAN_PLAYBOOK_PROVENANCE
    return (
        SCAN_PLAYBOOK_GRANTED if playbook in row.granted_playbooks
        else SCAN_PLAYBOOK_MISMATCH
    )


def granted_playbooks(scan_strategy: str) -> tuple[str, ...]:
    """스캔 전략이 부여하는 진입권한 playbook(매트릭스 grant SSOT). playbook 행 = identity·SCREENER/
    candidate_type 행 = () · 미등록 = (). 랭커가 reconstruction 으로 얻은 engine playbook + cross-vote
    grant 를 이 함수로 라우팅(부여 유일 지점·어댑터 stamp 폐기 승계)."""
    row = resolve_row(scan_strategy)
    return row.granted_playbooks if row is not None else ()
