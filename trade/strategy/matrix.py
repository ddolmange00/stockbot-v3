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
이었고 거동 SSOT 는 별도다 — ①진입-TF 구조 스탑 = ``strategy_spec.eod_flatten`` + ``resolve_stop_source_level``
(``intraday_swing_low`` 우선·S-U2) ②실 스탑/archetype = ``StrategySpec.stop_source``·``StrategySpec.archetype``
(strategy_spec 직독) ③SCREENER-언더레이 archetype 정합 = candidate_writer 의 entry_strategy 재유도
(S5·select_primary_playbook). 사본을 남겨두면 미래에 이 값을 읽어 거동을 바꿀 때 SSOT 와 이원화될 위험이
있어(§3-J) 원천 제거했다. 로드맵 = flow_V2/strategy/plan.md §W2-S6.
"""
from __future__ import annotations

from dataclasses import dataclass

from trade.shared.contracts.candidate_schema import (
    CANDIDATE_TYPES,
    PLAYBOOK_ORDER,
    PLAYBOOKS,
)
from trade.shared.contracts.strategy_catalog import (
    derive_engine_producer_playbooks,
    derive_ranker_granted_playbooks,
)
from trade.strategy.labels import (
    ENTRY_STRATEGY_LABELS,
    EntryStrategyLabel,
    derive_entry_strategy_v0,
)
from trade.strategy.ranking.screeners import (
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

__all__ = [
    "SCAN_ENTRY_MATRIX",
    "MatrixRow",
    "granted_playbooks",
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


def granted_playbooks(scan_strategy: str) -> tuple[str, ...]:
    """스캔 전략이 부여하는 진입권한 playbook(매트릭스 grant SSOT). playbook 행 = identity·SCREENER/
    candidate_type 행 = () · 미등록 = (). 랭커가 reconstruction 으로 얻은 engine playbook + cross-vote
    grant 를 이 함수로 라우팅(부여 유일 지점·어댑터 stamp 폐기 승계)."""
    row = resolve_row(scan_strategy)
    return row.granted_playbooks if row is not None else ()
