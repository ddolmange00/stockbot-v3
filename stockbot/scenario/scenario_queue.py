"""Scenario queue — 진입 전 시나리오 상태의 crash-only 영속 프리미티브 (S4-4, order-path core).

WHY THIS EXISTS
===============
strategy 층이 낸 진입 시나리오를 **즉시 발주하지 않고** 큐에 적재해 zone 도달을 기다린다. 이 모듈은
사문(死文) WatchQueue + candidate_loader(shared/candidates/*.json 파일경계)를 대체하는 in-process
큐의 백킹 스토어다. 프로세스 경계가 아니라 러너 재기동 복구용 **내부 crash-only 상태**
(``data/state/scenario_queue.json``, atomic write + file lock). 크립토 ``scenario_queue`` 패턴을
KR/KIS 롱-온리 시맨틱으로 재정의하며 그 안전 불변식을 승계한다.

R4 — 매수 신호 아님 (MASTER §2-B·plan.md §3 red line)
=====================================================
**enqueue 는 주문을 0건 낸다.** 시나리오 적재 = "오늘 이 좌표에서 진입을 노린다"는 *계획*이지 매수
결정이 아니다(구 candidate 계약의 "매수 신호 아님·계획서" 정신 승계). 실제 발주는:

    zone 도달(state==TRIGGERED)  →  러너가 risk.evaluate() 통과 확인  →  record_fire(제출 마커 저장)  →  러너가 발주

의 순서로만 일어난다. 이 모듈의 어떤 경로도 주문을 제출하지 않는다(발주 유일 지점 = execute 층).
``record_fire`` 는 상태가 TRIGGERED(leg1) / SUBMITTED_LEG1(leg2) 일 때만 허용하고, 그 전(WATCH/APPROACH)
에서의 fire 시도는 :class:`ScenarioStateError` 로 거부한다 = **zone 도달 전 발주 금지(R4)**.

승계한 크립토 불변식
====================
- **제출 후(fired_legs 존재) 자동 abort-evict 금지** — 중복 주문을 막고 주문/포지션 대조가 끝날 때까지
  큐에서 보존한다. abort/expire 는 fired_legs 가 빈 상태에서만.
- **submit-marker-first 멱등** — fired_legs 제출 마커를 발주 *전*에 디스크에 커밋한다. ``record_fire`` 는 마커를
  커밋하고 ``newly_fired`` 신호(이미 fired 면 ``(rec, False)``)를 돌려줄 뿐이며, 실제 double-fire 차단은
  소비자(러너)가 ``newly_fired is False`` 일 때 발주를 건너뛰는 것으로 완성된다(안전방향 = 중복발주 없음,
  누락은 관측). 소비자 배선은 S4-6.
- **style-aware TTL (C6 승계)** — 진입 트리거를 기다리는 시간은 보유 horizon 에 비례(SWING 5 거래일).
- **style-aware 쿨다운 (churn 방지, B-3)** — ABORTED/EXPIRED 된 symbol x playbook 은 재적재 창 동안 차단
  (신규 종목 획득 우선). 창 = 보유 horizon 비례(SWING 24h) — TTL 과 동일 축.
- **per-record 격리 (C2/C9 승계)** — 파일 전체 corrupt = fail-loud, 개별 레코드 deser 실패 = 그 레코드만
  evict + 로그(나머지 보존).

순수 모듈 — 소비자(러너)는 S4-6. 여기서는 큐 인프라 + 상태기계만 소유하고 오프라인으로 완결 테스트된다.
"""
from __future__ import annotations

import contextlib
import json
import math
import os
import threading
import uuid
from collections.abc import Callable, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, field, replace
from datetime import date, datetime, timedelta
from enum import StrEnum
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.entry.band_advance import (
    STRUCTURE_BREAK_TOKENS,
    UPWARD_TRIGGER_ARCHETYPES,
    ZONE_POINT_FALLBACK,
    BandAction,
    EntryZone,
    SetupPhaseGuard,
    decide_band_advance,
    evaluate_setup_phase_guard,
    resolve_entry_zone,
    touch_states_for,
)
from stockbot.entry.entry_band import leg_worst_case_risk_krw
from stockbot.entry.retest import (
    _HOLD_N_DEFAULT,
    _WICK_BODY_RATIO_DEFAULT,
    SEM_BAR_INTEGRITY_DEGRADED,
    SEM_INTRADAY_APPROX,
    SEM_MINUTE_CONFIRMED,
    RetestBar,
    break_failed,
    break_observed,
    hold_above_n_bars,
    rejection_wick,
    retest_confirmed,
    touched_level,
)
from stockbot.entry.watch.models import Archetype
from stockbot.markets.kr.calendar.kr_calendar import KR_MARKET, add_trading_days
from stockbot.scenario.invalidation import ScenarioVerdict
from stockbot.shared.contracts.candidate_schema import (
    DATA_STATUSES,
    SLEEVES,
    STYLES,
    CandidateItem,
    parse_candidate_item,
)
from stockbot.shared.contracts.scenario_match import ScenarioLeg
from stockbot.shared.paths import scenario_queue_path
from stockbot.shared.quant.setup_geometry import plan_coordinate_fingerprint
from stockbot.shared.utils.atomic_json import TransientAccessError, read_json, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import is_expired
from stockbot.shared.utils.time_utils import parse_iso_or_none as _parse_iso

log = get_logger(__name__)

_SCHEMA_VERSION = 1

# A1(safety 감사 2026-09-05): 프로세스-내 직렬화 락은 **인스턴스별이 아니라 lock 경로별**이다. 같은 프로세스
# 안의 세 writer(runner reintake·observe reloader·scan_orchestration)는 각자 ScenarioQueueStore 를 만들므로
# 인스턴스 RLock 은 서로를 직렬화하지 못했고, 파일락이 degrade 되는 순간 enqueue 가 유실됐다(probe 40회 중 8).
_KST = ZoneInfo("Asia/Seoul")  # STR-16: 거래일 축 산정 기준 시간대(이 큐는 KR 전용)

_PROCESS_LOCKS: dict[str, threading.RLock] = {}
_PROCESS_LOCKS_GUARD = threading.Lock()


def _process_lock_for(lock_path: Path) -> threading.RLock:
    """같은 lock 파일을 쓰는 모든 스토어 인스턴스가 공유하는 프로세스-내 RLock(경로 정규화 키)."""
    key = str(Path(lock_path).resolve()) if Path(lock_path).parent.exists() else str(Path(lock_path).absolute())
    with _PROCESS_LOCKS_GUARD:
        lock = _PROCESS_LOCKS.get(key)
        if lock is None:
            lock = _PROCESS_LOCKS[key] = threading.RLock()
        return lock

# 유효한 leg 이름(2-leg 사다리). leg1 = 얕은/1차, leg2 = 깊은/2차(pullback).
LEG1 = "leg1"
LEG2 = "leg2"
_VALID_LEGS = (LEG1, LEG2)

# ── TTL 축 = **거래일**(STR-16, 2026-09-15) ──────────────────────────────────────────────────────
# 진입 트리거 대기 수명. ``STRATEGY.md`` §4: "큐 TTL = 5 거래일". 종전에는 달력시간(SWING 120h)이라
# 금요일 적재분이 주말 이틀을 수명으로 까먹었고(실 대기 3세션), 연휴가 끼면 한 세션도 못 보고 만료했다.
# 이제 거래일 캘린더(``stockbot.markets.kr.calendar.kr_calendar``)로 세고, 시각(HH:MM)은 적재 시각을
# 그대로 보존한다 — "N 거래일 뒤 같은 시각".
# STR-3(2026-09-15): ``DAY`` 1 거래일 행은 단타 폐기와 함께 삭제됐다(``STRATEGY.md`` §4).
# ``ACCUMULATE``(``STRATEGY.md`` §4·§7-2 재평가 90일) = 모아가기 지평의 재심사 주기.
# SWING 값은 env ``SCENARIO_TTL_TRADING_DAYS`` 로 튜너블(미설정 = 이 표의 5).
_TTL_TRADING_DAYS_BY_STYLE: dict[str, int] = {"SWING": 5, "ACCUMULATE": 90}
_DEFAULT_TTL_TRADING_DAYS = 1
# 캘린더 **미상**(XKRX 패키지 부재·범위 밖) 폴백은 같은 일수의 **달력일**이다(아래 _compute_expires).
# 달력시간(시간 축) TTL 은 STR-16 에서 폐기됐다 — 구 env ``SCENARIO_TTL_HOURS`` 는 무효 노브라 판독도
# 삭제했다(설정해도 안 먹는 노브를 남기지 않는다).
# style-aware 쿨다운 창(시간) = ABORTED/EXPIRED 후 재적재 차단. prior 값(문헌·트레이딩 상식 기반·
# env 튜너블·shadow 실측 보정 대상 — 하드코딩 아님, 원칙 G). 미상/None style → _DEFAULT 폴백.
# 구 env 키 SCENARIO_COOLDOWN_HOURS(=_DEFAULT) 는 SWING 신 키 미설정 시 SWING 폴백(하위호환).
# STR-3: DAY 6h 행 삭제(단타 폐기).
_COOLDOWN_HOURS_BY_STYLE: dict[str, float] = {"SWING": 24.0}
_DEFAULT_COOLDOWN_HOURS = 24.0
# APPROACH 대역 폴백(zone 좌표 부재 시 entry1 상대 대역). env 로 조정.
_DEFAULT_APPROACH_PCT = 0.01


class ScenarioState(StrEnum):
    """시나리오 큐 상태기계. 진입 전, 제출 미체결, 체결(legacy), terminal 을 구분한다."""

    WATCH = "WATCH"                # 감시 — zone 에서 멀다
    APPROACH = "APPROACH"          # zone 대역 근접(진입 임박)
    # C1c(리테스트 2-phase·2026-07-15): 돌파 관측 후 리테스트 대기 래치. swing 돌파가 저항을 종가 돌파
    # (break_observed)하면 WATCH→RETEST_ARMED, 반전 지지로 되돌아와 홀드(retest_confirmed)하면 →TRIGGERED.
    # pre-position(fired_legs 없음·abort/expire 안전)·shadow-only(live 미생산=inert)·flag-gated.
    RETEST_ARMED = "RETEST_ARMED"  # 돌파 관측됨 — 리테스트 대기(pre-position·미체결)
    # EB-2: leg EntryBand 안 대기(pre-position·미체결). edge(band_worst)→TRIGGERED(FORCE)·무효→ABORTED.
    # shadow first(``advance_band``)·WAIT_BETTER 가중합은 EB-3.
    IN_BAND = "IN_BAND"
    TRIGGERED = "TRIGGERED"        # zone 도달 — 발주 후보(러너 risk.evaluate 대기; 아직 주문 0)
    SUBMITTED_LEG1 = "SUBMITTED_LEG1"  # 1차 leg 제출 커밋(체결 미확정·중복제출 차단)
    SUBMITTED_LEG2 = "SUBMITTED_LEG2"  # 2차 leg 제출 커밋(체결 미확정·중복제출 차단)
    ENTERED_LEG1 = "ENTERED_LEG1"  # 1차 leg 체결(포지션 有)
    ENTERED_LEG2 = "ENTERED_LEG2"  # 2차 leg 체결(평단)
    MANAGED = "MANAGED"            # 포지션 관리층 인계(terminal·성공)
    ABORTED = "ABORTED"            # 무효화(SL 돌파 등, terminal·쿨다운)
    EXPIRED = "EXPIRED"            # TTL 만료(terminal·쿨다운)


_TERMINAL: frozenset[ScenarioState] = frozenset(
    {ScenarioState.MANAGED, ScenarioState.ABORTED, ScenarioState.EXPIRED}
)
_PRE_POSITION: frozenset[ScenarioState] = frozenset(
    {ScenarioState.WATCH, ScenarioState.APPROACH, ScenarioState.RETEST_ARMED,
     ScenarioState.IN_BAND, ScenarioState.TRIGGERED}
)
_IN_POSITION: frozenset[ScenarioState] = frozenset(
    {ScenarioState.ENTERED_LEG1, ScenarioState.ENTERED_LEG2}
)
_SUBMITTED: frozenset[ScenarioState] = frozenset(
    {ScenarioState.SUBMITTED_LEG1, ScenarioState.SUBMITTED_LEG2}
)

# W7-1a: lane 축(심볼의 출처) 도메인. 워치리스트 seed 로 유니버스에 든 심볼 = "watchlist", 그 외 스캔
# 산출 = "scan". enqueue 경로 provenance(어느 코드가 적재했나)가 아니라 후보 origin(대시보드 2-lane 축).
_ORIGIN_DOMAIN: frozenset[str] = frozenset({"scan", "watchlist"})

# W7-1b: 좌표 산출 provenance 도메인 — **entry/zone 좌표의 산출 주체**. "scan" = 스캔 시점 산출 ·
# "intraday_rescue" = 장중 분봉 구조로 재산출(scenario_rescue). origin(심볼 출처)과 직교 — 측정 코호트가
# 재산출분을 분리 식별하는 축. 구 레코드 부재 → "scan"(하위호환).
# ⚠️ 계약 정밀화(W7 검수 fix2): 이 라벨은 entry/zone 좌표만 추적한다. ``stop`` 은 레코드 수명 내
# raise-only 필드라 enqueue 병합(max) 후 rescue/rewrite 가 올린 stop 이 coord_source="scan" 레코드에
# 잔존할 수 있다 — stop 의 출처는 이 라벨의 추적 대상이 아니다.
_COORD_SOURCE_DOMAIN: frozenset[str] = frozenset({"scan", "intraday_rescue"})

# 합법 전이 표(원칙 H — 분기표 SSOT). key 상태에서 갈 수 있는 상태 집합. 미열거 = 불법(예외).
# ⚠️ 안전 근거: abort/expire 는 pre-position(TRIGGERED 포함 — fired_legs 가 비어 포지션이 아직 없음)에서만.
# 크립토 원문은 WATCH/APPROACH 만 명시했으나 V3 는 발주-후보 상태 TRIGGERED 를 추가했다. abort-evict 가
# 금지되는 진짜 조건은 "leg 가 체결됐나(fired_legs 존재)"이지 상태 라벨이 아니다(무보호 고아 = 체결 후에만
# 발생) → TRIGGERED(미체결)도 abortable 로 두어 immortal-TRIGGERED 를 원천 차단한다. 실제 abort/expire
# 게이트는 ``not record.fired_legs`` 로 이중 가드(_advance 참조). [S4 Grok 교차검수 대상]
# D1(S5): WATCH→TRIGGERED 를 합법화한다 — 진입 트리거의 유일 권위는 진입 평가(would_trigger)이고 그것을
# ``mark_triggered`` 가 큐에 커밋한다. WATCH/APPROACH 어느 pre-position 에서든 권위가 진입을 확정하면
# TRIGGERED 로 전이(밴드 모델의 단계적 APPROACH 경유를 강제하지 않는다). APPROACH→TRIGGERED 는 유지.
# TRIGGERED→APPROACH 는 표에 남기나(수동/미래 재무장용) advance_all 은 더 이상 자동 생성하지 않는다(D1).
_LEGAL_TRANSITIONS: dict[ScenarioState, frozenset[ScenarioState]] = {
    ScenarioState.WATCH: frozenset(
        {
            ScenarioState.APPROACH,
            ScenarioState.RETEST_ARMED,  # C1c: swing 돌파 종가 관측 → 리테스트 대기 래치
            ScenarioState.IN_BAND,  # EB-2: price enters EntryBand
            ScenarioState.TRIGGERED,  # D1 would_trigger · EB-2 FORCE at edge (점 구간 즉시)
            ScenarioState.ABORTED,
            ScenarioState.EXPIRED,
        }
    ),
    ScenarioState.APPROACH: frozenset(
        {
            ScenarioState.IN_BAND,  # EB-2
            ScenarioState.RETEST_ARMED,  # C1c: zone 근접(APPROACH) 중 종가 돌파 → 리테스트 래치
            ScenarioState.TRIGGERED,
            ScenarioState.ABORTED,
            ScenarioState.EXPIRED,
        }
    ),
    # C1c 리테스트 래치(pre-position·미체결): 리테스트 확인 → TRIGGERED(트리거 권위), 무효화/TTL → 종결.
    # fired_legs 없음(F6-1)이라 abort/expire 항상 안전([S4] immortal-TRIGGERED 불변식 무접촉).
    ScenarioState.RETEST_ARMED: frozenset(
        {ScenarioState.TRIGGERED, ScenarioState.ABORTED, ScenarioState.EXPIRED}
    ),
    # EB-2: band 안 대기. edge FORCE → TRIGGERED · invalidation/TTL → terminal.
    ScenarioState.IN_BAND: frozenset(
        {
            ScenarioState.TRIGGERED,  # FORCE_FILL at band_worst (D1)
            ScenarioState.ABORTED,
            ScenarioState.EXPIRED,
        }
    ),
    ScenarioState.TRIGGERED: frozenset(
        {
            ScenarioState.SUBMITTED_LEG1,
            ScenarioState.APPROACH,  # zone 이탈 → 재무장(미체결 상태에서만)
            ScenarioState.ABORTED,
            ScenarioState.EXPIRED,
        }
    ),
    ScenarioState.SUBMITTED_LEG1: frozenset(
        {ScenarioState.SUBMITTED_LEG2, ScenarioState.MANAGED, ScenarioState.ABORTED}
    ),
    ScenarioState.SUBMITTED_LEG2: frozenset(
        {ScenarioState.MANAGED, ScenarioState.ABORTED}
    ),
    # ENTERED → ABORTED: fire-after-save residual only (void_orphan_entry).
    # 정상 경로(advance/abort)는 fired_legs 가 있으면 abort 금지 — 포지션 없는 고아 마커 정리 전용.
    ScenarioState.ENTERED_LEG1: frozenset(
        {ScenarioState.ENTERED_LEG2, ScenarioState.MANAGED, ScenarioState.ABORTED}
    ),
    ScenarioState.ENTERED_LEG2: frozenset({ScenarioState.MANAGED, ScenarioState.ABORTED}),
    ScenarioState.MANAGED: frozenset(),
    ScenarioState.ABORTED: frozenset(),
    ScenarioState.EXPIRED: frozenset(),
}


class ScenarioRecordError(ValueError):
    """ScenarioRecord 생성 불변식 위반(fail-loud) — corrupt/손상 좌표 거부. C3 승계."""


class ScenarioStateError(RuntimeError):
    """불법 상태 전이 또는 R4 위반(zone 도달 전 발주 시도)."""


class ScenarioStoreError(RuntimeError):
    """스토어 파일 전체 corrupt/손상(fail-loud) — 개별 레코드 격리와 구분."""


class ScenarioStoreUnavailableError(ScenarioStoreError):
    """일시적 파일 경합으로 판독 실패(TRANSIENT_ACCESS_DENIED) — **손상이 아니다**(S10-c).

    Windows 는 다른 프로세스가 쥔 파일의 open/replace 를 EACCES 로 거절한다. 바운디드 재시도
    (:func:`trade.shared.utils.atomic_json.retry_transient_access`)를 소진했을 때만 여기 온다.
    ``ScenarioStoreError`` 하위형이라 기존 fail-soft 소비자(observe_loop·surface_export·
    scan_orchestrator)의 계약은 그대로고, 구분이 필요한 곳만 이 타입을 먼저 잡는다.
    """


def is_legal_transition(old: ScenarioState, new: ScenarioState) -> bool:
    """``old`` → ``new`` 가 상태기계 상 합법인가(원칙 H 분기표 참조)."""
    return new in _LEGAL_TRANSITIONS.get(old, frozenset())


def _require_transition(old: ScenarioState, new: ScenarioState) -> None:
    if not is_legal_transition(old, new):
        raise ScenarioStateError(f"illegal scenario transition {old} -> {new}")


@dataclass(frozen=True)
class ScenarioRecord:
    """진입 前 시나리오 계획 1건. **매수 신호 아님(R4)** — 좌표는 진입을 *노릴* 지점이지 발주 지시가 아니다.

    좌표는 롱-온리 KR 시맨틱: ``stop < (entry2) <= entry1 < target``. 사다리(pullback)면 ``entry2`` 가
    더 깊은(낮은) 2차 진입가. 불변식은 생성 시점에 fail-loud 검증(C3 승계) — 손상 좌표는 큐에 못 들어간다.
    """

    # ── 식별·라벨 ──────────────────────────────────────────────────────────────
    symbol: str
    playbook: str                        # 대표 playbook(dedup·쿨다운 키의 일부)
    archetype: Archetype                 # 진입 방향(pullback=아래로 터치 / breakout·reclaim=위로 돌파)
    # ── 시나리오 좌표(S3 산출 승계) ────────────────────────────────────────────
    entry1: float                        # 1차 마지노선(worst·필수·>0) — 구 entry1 앵커 호환
    stop: float                          # 계획 손절가(필수·>0·< entry1)
    # ── 과도기 운반체 (F1·S4-6c1) ──────────────────────────────────────────────
    # 이 시나리오를 낳은 상위 후보의 **opaque 스냅샷**. reloader 가 이 뷰를 order/observe tick 에 그대로
    # 먹여 candidate 파일경계(candidate_loader)를 대체한다 — 재파생 0·게이트 충실도 100%. 좌표(entry1/
    # stop/…)는 이 뷰에서 파생됐으므로 중복이나, 그것이 과도기 운반체의 성격이다. ⚠️ S5 에서 watcher 가
    # 시나리오 좌표를 직접 소비하며 이 필드는 축소/제거 예정(그때까지 진입 평가 입력의 단일 소스).
    candidate_view: CandidateItem
    entry2: float | None = None          # 2차 마지노선(worst; stop < entry2 < entry1)
    target: float | None = None          # 1차 목표가(>0)
    zone_lo: float | None = None         # APPROACH 감시 대역 하단(zone 좌표)
    zone_hi: float | None = None         # APPROACH 감시 대역 상단
    # ── EB-1 EntryBand (additive · 구파일 None = 점 구간 best=worst=entryN) ─────
    entry1_best: float | None = None     # 1차 유리가(롱·낮음). None → entry1 (점)
    entry2_best: float | None = None     # 2차 유리가. None → entry2 (점·entry2 있을 때)
    plan_qty_leg1: int | None = None     # intake worst-case 1R 수량(미사이징=None)
    plan_qty_leg2: int | None = None
    plan_risk_krw: float | None = None   # worst-case 총 리스크(KRW)
    # ── 2단 라벨·provenance ────────────────────────────────────────────────────
    scan_strategy: str | None = None     # 1차 라벨(어떤 검색식/엔진이 뽑았나)
    entry_strategy: str | None = None    # 2차 라벨(진입 대기 상태)
    # W2-3(2026-09-05) **지평 1축**: 이 값은 셋업(primary playbook)의 ``resolve_horizon`` 파생이지
    # 후보 union style 의 복사가 아니다(scenario_intake 단일 스탬프 지점). TTL·쿨다운·슬리브·목표
    # 정책이 전부 이 한 축에서 나온다.
    style: str | None = None             # ∈ STYLES (지평 1축 — TTL·쿨다운 라우팅)
    # 지평 파생 슬리브(``strategy_spec.resolve_sleeve``·∈ SLEEVES). CORE 는 원장 편입 경로 전용이라
    # 여기 절대 오지 않는다. 구 레코드(필드 부재) = None(미상 — 소비자가 style 로 폴백).
    sleeve: str | None = None
    # 1차 스캔 라벨 ↔ 부착 playbook 정합 provenance(``matrix.classify_scan_playbook``·판정 전용·게이트 아님).
    scan_playbook_match: str | None = None
    scenario_gap_reason: str | None = None
    # ScenarioMatchSet provenance. Legacy/single-plan records legitimately omit these fields.
    scenario_revision: str | None = None
    match_set_id: str | None = None
    scan_profile: str | None = None      # provenance(스캔 프로파일)
    trading_date: str | None = None      # provenance(거래일)
    origin: str = "scan"                 # W7-1a lane 축(심볼 출처): scan | watchlist (∈ _ORIGIN_DOMAIN)
    coord_source: str = "scan"           # W7-1b 좌표 provenance: scan | intraday_rescue (∈ _COORD_SOURCE_DOMAIN)
    invalidation: tuple[str, ...] = ()   # 무효화 조건 라벨(러너가 시장맥락으로 평가)
    # ── 수명 상태(enqueue/전이가 채움) ─────────────────────────────────────────
    state: ScenarioState = ScenarioState.WATCH
    scenario_id: str = ""                # 영속 키(enqueue 시 부여)
    created_at: str = ""                 # ISO(enqueue 시 부여)
    expires_at: str = ""                 # ISO TTL(enqueue 시 산정 — C6)
    # STR-16(2026-09-15) **진입 거래일**(``YYYY-MM-DD`` KST). ``record_fire(leg1)`` = 발주 커밋
    # 시점에 1회 각인되고 그 뒤 불변이다(leg2·피라미딩이 덮어쓰지 않는다 — 보유 거래일의 기준점은
    # 최초 진입이다). 소비자 = 포지션 관리층의 보유 거래일 수(``ManageContext.trading_days_held``
    # = ``trading_days_between("KR", entry_trading_date, 오늘)``)·보유 상한(SWING 60 거래일)·
    # time-stop. None = 아직 미진입(또는 구 레코드 — 미상이지 "오늘 진입"이 아니다).
    entry_trading_date: str | None = None
    last_transition_at: str = ""
    fired_legs: tuple[str, ...] = ()     # 제출 마커(fire-before-submit) — 존재 = 중복제출 금지
    abort_reason: str | None = None
    # DK-18 S3: **첫 밴드/트리거 경유 시각**(ISO). 셋업 국면(pre-touch vs post-touch) 판정의 영속 축 —
    # 상방 트리거 셋업(돌파·되찾기)의 "스톱 하회·트리거 이탈"은 이 시각 이후에만 무효화를 뜻한다
    # (:func:`stockbot.entry.band_advance.evaluate_setup_phase_guard`). None = 아직 경유 없음.
    # 구 레코드(필드 부재)는 상태 폴백(POST_TOUCH_STATES)이 보수적으로 경유로 판정한다.
    first_touch_at: str | None = None
    # W2-6(2026-09-06) **좌표 지문**: 이 레코드가 적재될 때의 계획 좌표(setup·entry1·entry2·stop·
    # target·무효화 토큰) 동일성 해시. 같은 후보·같은 완료봉이면 재스캔·재기동·재키잉을 거쳐도
    # 같은 값이어야 한다. 좌표를 **바꾸는** 경로(rewrite_preentry·enqueue raise-only 병합)는 이 값을
    # 다시 계산하지 않는다 — 그래야 :attr:`plan_coords_drifted` 가 "계획과 현재 좌표가 갈렸다"를
    # 원장에 남긴다(갈림을 지우는 게 아니라 보이게 하는 것이 목적). 구 레코드(필드 부재) = ""
    # (미상 — 갈림 판정 불가이지 "안 갈렸다"가 아니다).
    plan_fingerprint: str = ""

    @property
    def current_plan_fingerprint(self) -> str:
        """**현재** 좌표의 지문(``plan_fingerprint`` 와 같은 SSOT·같은 축)."""
        return plan_coordinate_fingerprint(
            setup=self.playbook,
            entry1=self.entry1,
            entry2=self.entry2,
            stop=self.stop,
            target=self.target,
            invalidation=self.invalidation,
        )

    @property
    def verdict(self) -> str:
        """STR-6 **사건 기반 판정**(YES/WATCH/DISCARD)의 *상태 축* 투영.

        값 = :class:`~stockbot.scenario.invalidation.ScenarioVerdict` 어휘. 이 property 는 레코드가
        혼자 아는 사실(상태기계)만 본다:

          DISCARD = ABORTED/EXPIRED(논지 무효화 ABORT · TTL 만료)
          YES     = TRIGGERED 이상(발주 후보·제출·체결·MANAGED 인계 = 자리 도달)
          WATCH   = 그 외 pre-position(WATCH/APPROACH/RETEST_ARMED/IN_BAND = 자리 대기)

        ⚠️ **라이브 축은 여기 없다**: 아직 ABORT 로 전이되지 않은 레코드가 이번 틱에 무효화 토큰을
        발화했는지는 시세가 있어야 알 수 있다. 그 합성은
        :func:`~stockbot.scenario.invalidation.decide_scenario_verdict` 가 하고(무효화 리포트 +
        TTL + 등급), 이 property 는 **영속된 사실만**으로 같은 어휘를 낸다 — 둘이 같은 enum 을 쓰므로
        표면이 두 축을 한 칸에 섞어 보여주지 않는다.
        """
        if self.state in (ScenarioState.ABORTED, ScenarioState.EXPIRED):
            return ScenarioVerdict.DISCARD.value
        if (
            self.state is ScenarioState.TRIGGERED
            or self.state is ScenarioState.MANAGED
            or self.state in (_SUBMITTED | _IN_POSITION)
        ):
            return ScenarioVerdict.YES.value
        return ScenarioVerdict.WATCH.value

    @property
    def plan_coords_drifted(self) -> bool | None:
        """현재 좌표가 각인된 계획 좌표와 갈렸는가. ``None`` = 판정 불가(구 레코드·지문 부재)."""
        if not self.plan_fingerprint:
            return None
        return self.plan_fingerprint != self.current_plan_fingerprint

    def __post_init__(self) -> None:
        if not self.symbol.strip():
            raise ScenarioRecordError("symbol must be non-empty")
        if not self.playbook.strip():
            raise ScenarioRecordError("playbook must be non-empty")
        if not isinstance(self.archetype, Archetype):
            raise ScenarioRecordError(f"archetype must be an Archetype, got {self.archetype!r}")
        if not isinstance(self.state, ScenarioState):
            raise ScenarioRecordError(f"state must be a ScenarioState, got {self.state!r}")
        if not isinstance(self.candidate_view, CandidateItem):
            raise ScenarioRecordError(
                f"candidate_view must be a CandidateItem, got {type(self.candidate_view).__name__}"
            )
        if not _finite_pos(self.entry1):
            raise ScenarioRecordError(f"entry1 must be finite > 0, got {self.entry1!r}")
        if not (_finite_pos(self.stop) and self.stop < self.entry1):
            raise ScenarioRecordError(
                f"stop must be finite > 0 and below entry1 ({self.entry1}), got {self.stop!r}"
            )
        if self.entry2 is not None and not (
            _finite_pos(self.entry2) and self.stop < self.entry2 < self.entry1
        ):
            raise ScenarioRecordError(
                f"entry2 must satisfy stop < entry2 < entry1, got {self.entry2!r}"
            )
        # EB-1: long band best ≤ worst(=entryN) and above stop. None = 점 구간(구파일 호환).
        if self.entry1_best is not None and not (
            _finite_pos(self.entry1_best)
            and self.stop < self.entry1_best <= self.entry1
        ):
            raise ScenarioRecordError(
                f"entry1_best must satisfy stop < best <= entry1, got {self.entry1_best!r}"
            )
        if self.entry2_best is not None:
            if self.entry2 is None:
                raise ScenarioRecordError("entry2_best requires entry2")
            if not (
                _finite_pos(self.entry2_best)
                and self.stop < self.entry2_best <= self.entry2
            ):
                raise ScenarioRecordError(
                    f"entry2_best must satisfy stop < best <= entry2, got {self.entry2_best!r}"
                )
        for name, qty in (("plan_qty_leg1", self.plan_qty_leg1), ("plan_qty_leg2", self.plan_qty_leg2)):
            if qty is not None and not (
                isinstance(qty, int) and not isinstance(qty, bool) and qty >= 1
            ):
                raise ScenarioRecordError(f"{name} must be int >= 1 or None, got {qty!r}")
        if self.plan_risk_krw is not None and not (
            math.isfinite(self.plan_risk_krw) and self.plan_risk_krw > 0.0
        ):
            raise ScenarioRecordError(
                f"plan_risk_krw must be finite > 0 or None, got {self.plan_risk_krw!r}"
            )
        if self.target is not None and not _finite_pos(self.target):
            raise ScenarioRecordError(f"target must be finite > 0, got {self.target!r}")
        if (self.zone_lo is None) != (self.zone_hi is None):
            raise ScenarioRecordError("zone_lo and zone_hi must be set together or both None")
        if self.zone_lo is not None and self.zone_hi is not None and not (
            _finite_pos(self.zone_lo) and _finite_pos(self.zone_hi)
            and self.zone_lo <= self.zone_hi
        ):
            raise ScenarioRecordError(
                f"zone must satisfy 0 < zone_lo <= zone_hi, got [{self.zone_lo}, {self.zone_hi}]"
            )
        if self.style is not None and self.style not in STYLES:
            raise ScenarioRecordError(f"style must be one of {sorted(STYLES)}, got {self.style!r}")
        if self.sleeve is not None and self.sleeve not in SLEEVES:
            raise ScenarioRecordError(
                f"sleeve must be one of {sorted(SLEEVES)}, got {self.sleeve!r}"
            )
        if self.origin not in _ORIGIN_DOMAIN:
            raise ScenarioRecordError(
                f"origin must be one of {sorted(_ORIGIN_DOMAIN)}, got {self.origin!r}"
            )
        if self.coord_source not in _COORD_SOURCE_DOMAIN:
            raise ScenarioRecordError(
                f"coord_source must be one of {sorted(_COORD_SOURCE_DOMAIN)}, got {self.coord_source!r}"
            )
        if self.scenario_revision is not None and not self.scenario_revision.strip():
            raise ScenarioRecordError("scenario_revision must be non-empty when present")
        if self.match_set_id is not None and not self.match_set_id.strip():
            raise ScenarioRecordError("match_set_id must be non-empty when present")
        for leg in self.fired_legs:
            if leg not in _VALID_LEGS:
                raise ScenarioRecordError(f"fired_legs must be a subset of {_VALID_LEGS}, got {leg!r}")
        # F6-1: state↔fired_legs coherence. ``fired_legs`` 는 발주 전 제출 마커이므로 SUBMITTED/legacy
        # ENTERED 상태에서 필수다. 상태와 제출 마커가 어긋난 레코드는
        # safety contradiction — a pre-position record carrying a fire marker (would be wrongly
        # protected from abort), or an in-position record with NO fire marker (an orphan the guard
        # would wrongly let abort). Reject either so a corrupt on-disk record is evicted at deser,
        # never silently trusted. Terminal states are not checked (evicted on read regardless).
        if self.state in _PRE_POSITION and self.fired_legs:
            raise ScenarioRecordError(
                f"pre-position state {self.state.value} must have no fired_legs, got {self.fired_legs}"
            )
        if self.state in (_IN_POSITION | _SUBMITTED) and not self.fired_legs:
            raise ScenarioRecordError(
                f"in-position state {self.state.value} requires a fire marker, got empty fired_legs"
            )

    def to_candidate_view(self) -> CandidateItem:
        """임베드된 후보 스냅샷 반환(재파생 0). reloader 가 이 뷰를 order/observe tick 의 진입 평가 입력
        으로 그대로 먹인다 — 파일경계(candidate_loader) 대체(F1)."""
        return self.candidate_view

    def leg1_band(self):
        """EB-1: 1차 EntryBand (구파일 entry1_best 부재 → 점 구간)."""
        from stockbot.entry.entry_band import resolve_leg_band

        return resolve_leg_band(
            leg_id=1, worst=self.entry1, best=self.entry1_best, weight=1.0,
        )

    def leg2_band(self):
        """EB-1: 2차 EntryBand 또는 None(단일 leg)."""
        if self.entry2 is None:
            return None
        from stockbot.entry.entry_band import resolve_leg_band

        return resolve_leg_band(
            leg_id=2, worst=self.entry2, best=self.entry2_best, weight=1.0,
        )

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "playbook": self.playbook,
            "archetype": self.archetype.value,
            "entry1": self.entry1,
            "stop": self.stop,
            "candidate_view": _candidate_view_to_dict(self.candidate_view),
            "entry2": self.entry2,
            "target": self.target,
            "zone_lo": self.zone_lo,
            "zone_hi": self.zone_hi,
            # EB-1: band + plan 1R (구파일 부재 = from_dict None → 점 구간)
            "entry1_best": self.entry1_best,
            "entry2_best": self.entry2_best,
            "plan_qty_leg1": self.plan_qty_leg1,
            "plan_qty_leg2": self.plan_qty_leg2,
            "plan_risk_krw": self.plan_risk_krw,
            "scan_strategy": self.scan_strategy,
            "entry_strategy": self.entry_strategy,
            "style": self.style,
            "sleeve": self.sleeve,
            "scan_playbook_match": self.scan_playbook_match,
            "scenario_gap_reason": self.scenario_gap_reason,
            "scenario_revision": self.scenario_revision,
            "match_set_id": self.match_set_id,
            "scan_profile": self.scan_profile,
            "trading_date": self.trading_date,
            "origin": self.origin,
            "coord_source": self.coord_source,
            "invalidation": list(self.invalidation),
            "state": self.state.value,
            "scenario_id": self.scenario_id,
            "created_at": self.created_at,
            "expires_at": self.expires_at,
            "entry_trading_date": self.entry_trading_date,
            # STR-6 파생 판정(읽기 전용 투영). ``from_dict`` 은 이 키를 읽지 않는다 — 영속된
            # verdict 를 되읽으면 상태와 어긋난 stale 판정이 살아난다(항상 상태에서 재계산).
            "verdict": self.verdict,
            "last_transition_at": self.last_transition_at,
            "fired_legs": list(self.fired_legs),
            "abort_reason": self.abort_reason,
            "first_touch_at": self.first_touch_at,
            "plan_fingerprint": self.plan_fingerprint,
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> ScenarioRecord:
        try:
            return cls(
                symbol=str(d["symbol"]),
                playbook=str(d["playbook"]),
                archetype=Archetype(str(d["archetype"])),
                entry1=float(d["entry1"]),
                stop=float(d["stop"]),
                candidate_view=parse_candidate_item(d["candidate_view"]),
                entry2=None if d.get("entry2") is None else float(d["entry2"]),
                target=None if d.get("target") is None else float(d["target"]),
                zone_lo=None if d.get("zone_lo") is None else float(d["zone_lo"]),
                zone_hi=None if d.get("zone_hi") is None else float(d["zone_hi"]),
                entry1_best=None if d.get("entry1_best") is None else float(d["entry1_best"]),
                entry2_best=None if d.get("entry2_best") is None else float(d["entry2_best"]),
                plan_qty_leg1=_opt_pos_int(d.get("plan_qty_leg1")),
                plan_qty_leg2=_opt_pos_int(d.get("plan_qty_leg2")),
                plan_risk_krw=None if d.get("plan_risk_krw") is None else float(d["plan_risk_krw"]),
                scan_strategy=_opt_str(d.get("scan_strategy")),
                entry_strategy=_opt_str(d.get("entry_strategy")),
                style=_opt_str(d.get("style")),
                # W2-3 하위호환: 필드 없는 구 레코드 → None(미상). 소비자는 style 로 폴백한다.
                sleeve=_opt_str(d.get("sleeve")),
                scan_playbook_match=_opt_str(d.get("scan_playbook_match")),
                scenario_gap_reason=_opt_str(d.get("scenario_gap_reason")),
                scenario_revision=_opt_str(d.get("scenario_revision")),
                match_set_id=_opt_str(d.get("match_set_id")),
                scan_profile=_opt_str(d.get("scan_profile")),
                trading_date=_opt_str(d.get("trading_date")),
                # W7-1a 하위호환: origin 없는 구 레코드(pre-W7 scenario_queue.json)는 "scan" 기본.
                origin=str(d.get("origin", "scan")),
                # W7-1b 하위호환: coord_source 없는 구 레코드 → "scan"(스캔 시점 좌표).
                coord_source=str(d.get("coord_source", "scan")),
                invalidation=tuple(str(x) for x in d.get("invalidation", ())),
                state=ScenarioState(str(d.get("state", ScenarioState.WATCH.value))),
                scenario_id=str(d.get("scenario_id", "")),
                created_at=str(d.get("created_at", "")),
                expires_at=str(d.get("expires_at", "")),
                # STR-16 하위호환: 필드 없는 구 레코드 → None(미상). 보유 거래일 수를 0 으로
                # 날조하지 않는다 — 소비자가 미상을 받으면 보유 상한 판정을 포기한다.
                entry_trading_date=_opt_str(d.get("entry_trading_date")),
                last_transition_at=str(d.get("last_transition_at", "")),
                fired_legs=tuple(str(x) for x in d.get("fired_legs", ())),
                abort_reason=_opt_str(d.get("abort_reason")),
                # DK-18 S3 하위호환: 필드 없는 구 레코드 → None(상태 폴백이 보수 판정).
                first_touch_at=_opt_str(d.get("first_touch_at")),
                # W2-6 하위호환: 지문 없는 구 레코드 → ""(갈림 판정 불가 — 재기동 왕복은 무손실).
                plan_fingerprint=str(d.get("plan_fingerprint", "") or ""),
            )
        except (KeyError, TypeError, ValueError) as exc:
            # ScenarioRecordError 는 ValueError 서브클래스 → 여기서 잡혀 corrupt 로 재라벨(격리는 상위에서).
            raise ScenarioRecordError(f"corrupt ScenarioRecord: {exc}") from exc

    def with_state(
        self, new_state: ScenarioState, *, at: str, reason: str | None = None
    ) -> ScenarioRecord:
        """전이 검증 후 새 상태의 불변 레코드 반환(좌표/식별 불변 → __post_init__ 재통과)."""
        _require_transition(self.state, new_state)
        return replace(
            self, state=new_state, last_transition_at=at,
            abort_reason=reason if reason is not None else self.abort_reason,
        )


def project_candidate_from_scenario_records(
    primary: ScenarioRecord,
    records: Sequence[ScenarioRecord],
) -> CandidateItem:
    """Overlay durable per-record geometry onto the runtime candidate/match set.

    The queue record is mutable-before-entry (stop/target rewrites) while its embedded candidate
    is an immutable scan snapshot.  Runtime consumers need the durable record coordinates, not
    stale scan scalars.  Sibling records update their own hypothesis in the same projection so a
    symbol can retain distinct setup geometry after the per-symbol quote dedupe.
    """
    base = primary.candidate_view
    match_set = base.scenario_match_set
    if match_set is not None:
        by_scenario = {
            record.scenario_id: record
            for record in records
            if record.match_set_id == match_set.match_set_id
        }
        outcomes = []
        for outcome in match_set.outcomes:
            record = by_scenario.get(outcome.scenario_id)
            if record is None:
                outcomes.append(outcome)
                continue
            leg1_source = outcome.legs[0].source if outcome.legs else "scenario_record"
            legs = [ScenarioLeg(leg=1, entry_price=record.entry1, source=leg1_source)]
            if record.entry2 is not None:
                leg2_source = (
                    outcome.legs[1].source if len(outcome.legs) > 1 else "scenario_record"
                )
                legs.append(ScenarioLeg(leg=2, entry_price=record.entry2, source=leg2_source))
            rr = (
                (record.target - record.entry1) / (record.entry1 - record.stop)
                if record.target is not None else None
            )
            outcomes.append(replace(
                outcome,
                entry=record.entry1,
                stop=record.stop,
                target=record.target,
                rr=rr,
                legs=tuple(legs),
                valid_until=record.expires_at or outcome.valid_until,
            ))
        match_set = replace(match_set, outcomes=tuple(outcomes))

    primary_rr = (
        (primary.target - primary.entry1) / (primary.entry1 - primary.stop)
        if primary.target is not None else None
    )
    return replace(
        base,
        scenario_match_set=match_set,
        scenario_entry=primary.entry1,
        scenario_stop=primary.stop,
        scenario_target=primary.target,
        scenario_rr=primary_rr,
        scenario_gap_reason=None,
        ladder_leg1=primary.entry1,
        ladder_leg2=primary.entry2,
        entry_strategy=primary.entry_strategy,
        # W2-3(2026-09-05): ``style`` 을 **덮지 않는다**. 레코드의 ``style`` 은 이제 셋업 지평
        # (``resolve_horizon``)이고 후보의 ``style`` 은 스캐너 union(= ``select_primary_playbook`` 의
        # 선택 키)이라 서로 다른 축이다. 여기서 지평을 후보에 덮으면 런타임이 재유도하는 primary 가
        # ``record.playbook`` 과 갈라져 (symbol, primary_playbook) side_map 조회가 빗나간다
        # (observe_loop ``_side_map`` 주석이 명시하는 계약 — 진입 라우팅 상실). 지평 축 값이 필요한
        # 소비자는 레코드(``style``/``sleeve``)를 직접 읽는다.
        invalidation=primary.invalidation,
        expires_at=primary.expires_at or base.expires_at,
    )


@dataclass(frozen=True)
class ScenarioTransition:
    """advance 1-pass 가 산출한 전이 1건(러너 저널용)."""

    scenario_id: str
    symbol: str
    from_state: ScenarioState
    to_state: ScenarioState
    reason: str | None
    at: str
    # STR-16: 관리층 인계(``handoff_to_manage``)가 운반하는 **진입 거래일**(``YYYY-MM-DD`` KST).
    # 소비자(포지션 관리)는 이 값과 오늘 거래일로 보유 거래일 수를 센다
    # (``kr_calendar.trading_days_between("KR", entry_trading_date, today)``).
    # 진입 이전 전이(WATCH→EXPIRED 등)는 None — 아직 진입이 없으므로 미상이 아니라 부재다.
    entry_trading_date: str | None = None


BAND_TRANSITION_SCHEMA_VERSION = "band_transition.v1"


@dataclass(frozen=True)
class BandTransitionRecord:
    """DK-18 S2-①: ``advance_band`` 1-pass 가 낸 전이 1건의 **관측 레코드**(순수·trade-inert).

    :class:`ScenarioTransition` 은 소비자(워치리스트 강등·평가 원장 동기화)가 쓰는 최소 축이라 전이의
    *사유·마크·좌표*가 없다 — 2026-09-03 프리마켓에서 시나리오 104건이 첫 밴드 패스에 일괄 ABORT 됐는데
    그 사실이 로그·원장 어디에도 없고 ``scenario_enqueue_cooldown_skip`` 이라는 간접 증상으로만 보였다.
    이 레코드는 그 공백만 메운다: **왜(reason·발화한 invalidation 토큰) · 무엇을 보고(mark) · 어떤
    좌표에서(band/entry/stop/zone) · 무엇이 잠겼나(cooldown_until)**.

    큐는 이 레코드를 *만들기만* 하고 어디에 쓸지는 모른다(파일 경로 비의존) — 기록은 호출부가 주입한
    ``transition_sink`` 가 소유한다(observe/order 러너=mode 파티션 원장, 리플레이=run 디렉토리).
    """

    # 전이 시각 = advance_band pass 의 ``now``(ScenarioTransition.at 와 동일 값). tz-aware ISO 이며
    # 라이브는 UTC, 리플레이는 주입된 봉 시각(KST offset)이다 — 키 이름은 ``append_dated_jsonl`` 의
    # 파티션 라우팅 계약(at_utc)을 따르고, 값은 offset 을 그대로 보존해 재해석 없이 읽힌다.
    at_utc: str
    trading_date: str | None                 # 시나리오 provenance 거래일(구파일 부재=None)
    scenario_id: str
    symbol: str
    playbook: str
    style: str | None                        # ∈ STYLES (쿨다운·TTL 축)
    archetype: str                           # Archetype.value
    from_state: str                          # ScenarioState.value (전)
    to_state: str                            # ScenarioState.value (후)
    reason: str | None                       # invalidation | price_stop | enter_band | force_at_edge | loose_fill
    mark: float | None                       # 판정에 쓰인 관측가(비유한·부재=None)
    band_best: float | None                  # leg1 EntryBand 유리가
    band_worst: float | None                 # leg1 EntryBand 마지노선(= edge FORCE 기준)
    entry1: float
    entry1_best: float | None
    entry2: float | None
    stop: float                              # 계획 손절가(= price_stop ABORT 기준)
    target: float | None
    zone_lo: float | None
    zone_hi: float | None
    invalidation_tokens: tuple[str, ...]     # 레코드에 등록된 무효화 토큰 전체
    invalidation_fired: tuple[str, ...] | None  # 실제 발화 토큰. None = 미확인(주입 invalidation_fn 경로)
    cooldown_until: str | None               # 이 전이가 각인한 재적재 차단 만료(비terminal·쿨다운 0 = None)
    scan_strategy: str | None                # 2단 라벨 ①
    entry_strategy: str | None               # 2단 라벨 ②
    origin: str                              # scan | watchlist
    coord_source: str                        # scan | intraday_rescue
    # W2-6(2026-09-06) 좌표 지문 2벌. ``plan_fingerprint`` = 적재 시점 계획 좌표(구 레코드 = "")
    # · ``coord_fingerprint`` = 이 전이가 실제로 보고 판정한 좌표. 둘이 다르면 그 사이에 좌표가
    # 재유도됐다는 뜻이고, 원장만 읽어도 "언제 어떤 사유의 전이에서 갈렸나"가 분해된다
    # (``coord_drifted`` = 판정 결과 · None = 지문 없는 구 레코드라 판정 불가).
    plan_fingerprint: str = ""
    coord_fingerprint: str = ""
    coord_drifted: bool | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": BAND_TRANSITION_SCHEMA_VERSION,
            "at_utc": self.at_utc,
            "trading_date": self.trading_date,
            "scenario_id": self.scenario_id,
            "symbol": self.symbol,
            "playbook": self.playbook,
            "style": self.style,
            "archetype": self.archetype,
            "from_state": self.from_state,
            "to_state": self.to_state,
            "reason": self.reason,
            "mark": self.mark,
            "band_best": self.band_best,
            "band_worst": self.band_worst,
            "entry1": self.entry1,
            "entry1_best": self.entry1_best,
            "entry2": self.entry2,
            "stop": self.stop,
            "target": self.target,
            "zone_lo": self.zone_lo,
            "zone_hi": self.zone_hi,
            "invalidation_tokens": list(self.invalidation_tokens),
            "invalidation_fired": (
                None if self.invalidation_fired is None else list(self.invalidation_fired)
            ),
            "cooldown_until": self.cooldown_until,
            "scan_strategy": self.scan_strategy,
            "entry_strategy": self.entry_strategy,
            "origin": self.origin,
            "coord_source": self.coord_source,
            "plan_fingerprint": self.plan_fingerprint,
            "coord_fingerprint": self.coord_fingerprint,
            "coord_drifted": self.coord_drifted,
        }


# ── 순수 헬퍼 ──────────────────────────────────────────────────────────────────
def _finite_pos(v: Any) -> bool:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return False
    return f == f and f not in (float("inf"), float("-inf")) and f > 0.0


def _opt_str(v: Any) -> str | None:
    return None if v is None else str(v)


def _opt_pos_int(v: Any) -> int | None:
    """Optional positive int for plan_qty (구파일 부재·null → None). bool 거부."""
    if v is None:
        return None
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        raise ScenarioRecordError(f"plan_qty must be int >= 1 or None, got {v!r}")
    if isinstance(v, float) and not v.is_integer():
        raise ScenarioRecordError(f"plan_qty must be int >= 1 or None, got {v!r}")
    i = int(v)
    if i < 1:
        raise ScenarioRecordError(f"plan_qty must be int >= 1 or None, got {v!r}")
    return i


def _candidate_view_to_dict(item: CandidateItem) -> dict[str, Any]:
    """candidate_view 직렬화 — :meth:`CandidateItem.to_dict` 재사용 + 내부 전용 ``expires_at`` 병기.

    파일 포맷은 per-item expires_at 을 생략하나(루트가 SSOT), 큐는 per-tick 만료 드롭(order/observe 루프)
    용으로 candidate_view 에 실어 나른다 — crash 재로드 시 :func:`parse_candidate_item` 가 되살린다."""
    d = item.to_dict()
    if item.expires_at is not None:
        d["expires_at"] = item.expires_at
    return d


def _mark_ok(mark: float | None) -> bool:
    return mark is not None and mark == mark and mark > 0.0  # not None, not NaN, > 0


def _env_float(name: str, default: float) -> float:
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        v = float(raw)
    except (TypeError, ValueError):
        return default
    return v if (v == v and v > 0.0) else default


def _env_int(name: str, default: int) -> int:
    """양의 정수 env(거래일 수 축). 미설정·비정수·<=0 = default(날조 금지·조용한 0 금지)."""
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        v = int(str(raw).strip())
    except (TypeError, ValueError):
        return default
    return v if v > 0 else default


def _in_approach_band(rec: ScenarioRecord, mark: float, approach_pct: float) -> bool:
    """mark 가 APPROACH 감시 대역 안인가. zone 좌표가 있으면 [zone_lo, zone_hi], 없으면 entry1 상대 대역."""
    if rec.zone_lo is not None and rec.zone_hi is not None:
        return rec.zone_lo <= mark <= rec.zone_hi
    return abs(mark - rec.entry1) <= rec.entry1 * approach_pct


def _cooldown_key(symbol: str, playbook: str) -> str:
    return f"{symbol.upper().strip()}|{playbook.strip()}"


def _candidate_evidence_at(item: CandidateItem) -> datetime | None:
    """Return the immutable candidate PIT cutoff used to order scenario revisions.

    ``created_at`` is a queue-write timestamp and therefore cannot tell whether an
    incoming candidate is newer than the record already on disk.  The pinned
    candidate evidence can.  Legacy candidate views legitimately have no evidence;
    callers must then preserve the old idempotent behaviour.
    """
    evidence = item.candidate_evidence
    return _parse_iso(evidence.pit_cutoff) if evidence is not None else None


def _record_evidence_at(record: ScenarioRecord) -> datetime | None:
    return _candidate_evidence_at(record.candidate_view)


def _incoming_revision_order(incoming: ScenarioRecord, existing: ScenarioRecord) -> int:
    """Order an incoming pre-entry revision against the active record.

    Returns ``1`` for a newer/re-evaluated hypothesis, ``0`` for the same legacy or
    immutable identity, and ``-1`` for an older/conflicting replay.  A boolean is not
    sufficient here: treating both an idempotent retry and an older candidate file as
    ``False`` would let the latter overwrite the newer embedded candidate snapshot.
    """
    incoming_at = _record_evidence_at(incoming)
    existing_at = _record_evidence_at(existing)
    if incoming_at is None:
        return 0 if existing_at is None else -1
    if existing_at is None:
        return 1
    if incoming_at != existing_at:
        return 1 if incoming_at > existing_at else -1
    changed_identity = bool(
        incoming.scenario_id
        and existing.scenario_id
        and incoming.scenario_id != existing.scenario_id
    )
    return 1 if changed_identity else 0


def _heal_embedded_hypothesis_identity(record: ScenarioRecord) -> ScenarioRecord:
    """Repair hybrid records created by the legacy pre-entry merge contract.

    The former enqueue path refreshed ``candidate_view`` and coordinates but retained
    the previous scenario id, TTL, and state.  On restart the stale top-level TTL could
    therefore expire a fresh embedded hypothesis before re-intake.  A validated match
    set is exact provenance, so its supported outcome can restore the pre-position
    identity and geometry.  Submitted or positioned records are never rewritten.
    """
    if record.fired_legs or record.state not in _PRE_POSITION:
        return record
    match_set = record.candidate_view.scenario_match_set
    evidence = record.candidate_view.candidate_evidence
    if match_set is None or evidence is None:
        return record
    hypothesis = next(
        (
            outcome
            for outcome in match_set.outcomes
            if outcome.playbook == record.playbook
            and outcome.status.value == "SUPPORTED"
        ),
        None,
    )
    if hypothesis is None or hypothesis.entry is None or hypothesis.stop is None:
        return record
    if (
        record.scenario_id == hypothesis.scenario_id
        and record.scenario_revision == hypothesis.revision
        and record.match_set_id == match_set.match_set_id
        and record.expires_at == hypothesis.valid_until
    ):
        return record
    entry2 = hypothesis.legs[1].entry_price if len(hypothesis.legs) > 1 else None
    plan_risk_krw: float | None = None
    if record.plan_qty_leg1 is not None and (
        entry2 is None or record.plan_qty_leg2 is not None
    ):
        plan_risk_krw = leg_worst_case_risk_krw(
            record.plan_qty_leg1, float(hypothesis.entry), float(hypothesis.stop)
        )
        if entry2 is not None and record.plan_qty_leg2 is not None:
            plan_risk_krw += leg_worst_case_risk_krw(
                record.plan_qty_leg2, float(entry2), float(hypothesis.stop)
            )
    try:
        return replace(
            record,
            entry1=float(hypothesis.entry),
            entry2=None if entry2 is None else float(entry2),
            stop=float(hypothesis.stop),
            target=None if hypothesis.target is None else float(hypothesis.target),
            entry1_best=float(hypothesis.entry),
            entry2_best=None if entry2 is None else float(entry2),
            plan_qty_leg2=None if entry2 is None else record.plan_qty_leg2,
            plan_risk_krw=plan_risk_krw,
            scenario_id=hypothesis.scenario_id,
            scenario_revision=hypothesis.revision,
            match_set_id=match_set.match_set_id,
            created_at=hypothesis.pit_cutoff,
            expires_at=hypothesis.valid_until,
            state=ScenarioState.WATCH,
            last_transition_at=hypothesis.pit_cutoff,
            fired_legs=(),
            abort_reason=None,
            invalidation=tuple(ref.predicate_id for ref in hypothesis.invalidation),
        )
    except ScenarioRecordError:
        log.warning(
            "scenario_hybrid_repair_failed",
            extra={"scenario_id": record.scenario_id, "symbol": record.symbol},
            exc_info=True,
        )
        return record


def _merged_raise_stop(record: ScenarioRecord, existing_stop: float) -> float:
    """레코드 수명 내 raise-only 스탑 보존: ``max(existing_stop, record.stop)``.

    W7 병합 규칙 ⓑ — enqueue 좌표-refresh 가 관리층(``rewrite_preentry``)이 올린 stop 을 파일 원본
    으로 되돌리는 결함을 닫는다. 단 max 가 ``record.entry1`` 위/같음(≥)이면 그 좌표계(fresh entry1
    아래)에는 raise 를 적용할 수 없으므로 ``record.stop`` 유지(base 불변식 ``stop < entry1`` 보존).
    """
    candidate = existing_stop if existing_stop > record.stop else record.stop
    if candidate >= record.entry1:
        return record.stop
    return candidate


def _reconcile_stop_raise(rec: ScenarioRecord, new_stop: float) -> tuple[dict[str, Any], bool]:
    """``new_stop``(raise) 이 사다리/밴드 좌표 위로 올라설 때 기하 정합 축소(순수).

    ``rewrite_preentry`` 와 enqueue 병합(W7 ⓑ)이 공유하는 단일 규칙(이원화 0):
      ① ``new_stop >= entry2``: 2차 leg 무효화(entry2/entry2_best/plan_qty_leg2 = None) — 구조 floor 가
         2차 대기가 위로 올라섬 = 눌림 2차는 스탑 아래 체결이라 무효.
      ② ``new_stop >= entryN_best``(단 entryN 유효): band 유리(하단)변만 무효 → best=None 점 강등.
      ③ ``plan_risk_krw`` = stop 변경 시 **항상** 살아남은 leg 전체 합산으로 재계산(intake 산식
         ``leg_worst_case_risk_krw`` 재사용 — W7 item2 + 검수 fix1: leg 구성이 안 변해도 stop 이 오르면
         worst-case 리스크는 줄어든다). 살아남은 leg 의 qty 가 미사이징(None)이면 재계산 불가 —
         전 leg 무효화 케이스는 None(honest), 부분상향 케이스는 기존 값 유지(날조 금지).

    반환 = (``replace`` 에 먹일 필드 dict, entry2_invalidated 여부). caller 는 ``new_stop < entry1`` 을
    보장한다(base 불변식은 caller 소관 — rewrite=명시 게이트·병합=``_merged_raise_stop`` clamp).
    """
    new_entry2 = rec.entry2
    new_entry2_best = rec.entry2_best
    new_qty2 = rec.plan_qty_leg2
    entry2_invalidated = False
    if rec.entry2 is not None and new_stop >= rec.entry2:
        new_entry2 = None
        new_entry2_best = None
        new_qty2 = None
        entry2_invalidated = True
    elif rec.entry2_best is not None and new_stop >= rec.entry2_best:
        new_entry2_best = None  # 점 구간 강등(worst=entry2 유지)
    new_entry1_best = rec.entry1_best
    if rec.entry1_best is not None and new_stop >= rec.entry1_best:
        new_entry1_best = None  # 점 구간 강등(worst=entry1 유지)
    # ③ plan_risk_krw 재계산 — 살아남은 leg 구성(leg1 + leg2 if 생존) 기준.
    new_plan_risk = rec.plan_risk_krw
    if entry2_invalidated and rec.plan_qty_leg1 is None:
        new_plan_risk = None  # leg2 제거됐는데 leg1 미사이징 → 2-leg 계획값 잔존 불가(honest-None)
    elif (
        new_stop != rec.stop
        and rec.plan_qty_leg1 is not None
        and (new_entry2 is None or new_qty2 is not None)
    ):
        risk = leg_worst_case_risk_krw(rec.plan_qty_leg1, rec.entry1, new_stop)
        if new_entry2 is not None and new_qty2 is not None:
            risk += leg_worst_case_risk_krw(new_qty2, new_entry2, new_stop)
        new_plan_risk = risk
    # else: stop 무변경 또는 살아남은 leg 미사이징 → 재계산 불가·기존 유지(추정 날조 금지 — 원칙 A)
    return (
        {
            "entry2": new_entry2,
            "entry2_best": new_entry2_best,
            "plan_qty_leg2": new_qty2,
            "entry1_best": new_entry1_best,
            "plan_risk_krw": new_plan_risk,
        },
        entry2_invalidated,
    )


@dataclass(frozen=True)
class _StoreData:
    records: list[ScenarioRecord]
    cooldowns: dict[str, str]
    # DK-18 S3-3: 쿨다운 키 → **각인 시각**(ISO). 만료(``cooldowns``)와 짝을 이루며 새 증거 bypass 의
    # 기준선을 역산 없이 제공한다. 구 파일에는 없으므로 부재 = 역산 폴백(하위호환).
    cooldown_anchors: dict[str, str] = field(default_factory=dict)


class ScenarioQueueStore:
    """``data/state/scenario_queue.json`` 을 백킹으로 하는 시나리오 큐(atomic + cross-process lock).

    발주는 하지 않는다(R4). 러너가 ``advance_all`` 로 zone 도달을 감지(→TRIGGERED)하고, risk 통과 후
    ``record_fire`` 로 체결 마커를 커밋(fire-after-save)한 뒤에만 발주한다. 파일 전체 corrupt = fail-loud
    (:class:`ScenarioStoreError`), 개별 레코드 deser 실패 = 그 레코드만 evict(나머지 보존). 일시적 파일
    경합(Windows 공유 위반)은 손상이 아니라 :class:`ScenarioStoreUnavailableError` 다(S10-c).
    """

    def __init__(
        self,
        path: str | Path | None = None,
        *,
        lock_path: str | Path | None = None,
        ttl_trading_days_by_style: dict[str, int] | None = None,
        default_ttl_trading_days: int | None = None,
        cooldown_hours: float | None = None,
        cooldown_hours_by_style: dict[str, float] | None = None,
        approach_pct: float | None = None,
    ) -> None:
        self.path = Path(path) if path is not None else scenario_queue_path()
        self.lock_path = (
            Path(lock_path) if lock_path is not None else self.path.with_suffix(".lock")
        )
        # STR-16: TTL 축은 **거래일 하나**다. env ``SCENARIO_TTL_TRADING_DAYS`` 는 SWING 행에 걸린다
        # (구 코드는 이 env 를 style 미상 폴백에만 실어, 유일한 실 style 인 SWING 에 닿지 않는
        # 무효 노브였다). 명시 주입(``ttl_trading_days_by_style``)이 있으면 그 표를 그대로 쓴다.
        self._ttl_days_by_style = (
            dict(ttl_trading_days_by_style) if ttl_trading_days_by_style
            else {
                **_TTL_TRADING_DAYS_BY_STYLE,
                "SWING": _env_int(
                    "SCENARIO_TTL_TRADING_DAYS", _TTL_TRADING_DAYS_BY_STYLE["SWING"]
                ),
            }
        )
        self._default_ttl_days = (
            default_ttl_trading_days if default_ttl_trading_days is not None
            else _DEFAULT_TTL_TRADING_DAYS
        )
        self._ttl_calendar_warned = False
        # B-3: style-aware 쿨다운. 미상/None style 폴백 = _default_cooldown_hours(구 SCENARIO_COOLDOWN_HOURS
        # /주입 cooldown_hours). SWING 신 키 미설정 시 이 구 키로 폴백(하위호환) → 기존 SCENARIO_COOLDOWN_HOURS
        # 설정자는 SWING·기본 창이 종전대로 유지된다.
        self._default_cooldown_hours = (
            cooldown_hours if cooldown_hours is not None
            else _env_float("SCENARIO_COOLDOWN_HOURS", _DEFAULT_COOLDOWN_HOURS)
        )
        self._cooldown_by_style = (
            dict(cooldown_hours_by_style) if cooldown_hours_by_style else {
                "SWING": _env_float("SCENARIO_COOLDOWN_HOURS_SWING", self._default_cooldown_hours),
            }
        )
        self._approach_pct = (
            approach_pct if approach_pct is not None
            else _env_float("SCENARIO_APPROACH_PCT", _DEFAULT_APPROACH_PCT)
        )
        self._lock = _process_lock_for(self.lock_path)
        # F6-2: warn ONCE when the cross-process flock cannot be acquired (silent degrade to the
        # in-process RLock hides a real cross-process lost-update risk from the operator).
        self._lock_degraded_warned = False
        # F6-3: number of per-record corrupt evictions in the MOST RECENT ``_read`` — a health
        # signal so an all-records-evicted read cannot masquerade as a genuinely-empty queue.
        self._last_read_evicted = 0
        # DK-18 S3-3: 직전 ``_read`` 가 실은 쿨다운 앵커맵(guard 안에서만 유효한 승계 채널).
        self._last_read_anchors: dict[str, str] = {}

    # ── locking ────────────────────────────────────────────────────────────────
    @contextmanager
    def _guard(self):
        """cross-platform process lock — 러너(enqueue)·워처(advance) 동시 실행 lost-update 차단.

        os.open fd 방식(trade/shared/kis/auth.py 동형) — 잠금 불가 경로면 프로세스-간 조정만 잃고,
        프로세스-내 직렬화는 lock 경로별 공유 RLock(``_process_lock_for``)이 인스턴스 수와 무관하게 보장한다."""
        with self._lock:
            lock_file = None
            try:
                self.lock_path.parent.mkdir(parents=True, exist_ok=True)
                lock_file = self.lock_path.open("a+", encoding="utf-8")
                if not try_lock_exclusive(lock_file, nonblocking=False):
                    raise OSError("scenario queue lock not acquired")
            except OSError as exc:
                if lock_file is not None:
                    with contextlib.suppress(OSError):
                        lock_file.close()
                lock_file = None  # degrade to in-process lock only
                if not self._lock_degraded_warned:
                    log.warning(
                        "scenario_queue_lock_degraded",
                        extra={"lock_path": str(self.lock_path), "error": str(exc)[:200]},
                    )
                    self._lock_degraded_warned = True
            try:
                yield
            finally:
                if lock_file is not None:
                    with contextlib.suppress(OSError):
                        unlock(lock_file)
                    with contextlib.suppress(OSError):
                        lock_file.close()

    # ── persistence (per-record isolation / whole-file fail-loud) ───────────────
    def _read(self) -> _StoreData:
        try:
            raw = read_json(self.path)
        except FileNotFoundError:
            self._last_read_anchors = {}
            return _StoreData(records=[], cooldowns={})
        except TransientAccessError as exc:
            # S10-c: 경합(Windows 공유 위반)은 손상이 아니다 — read_json 이 이미 바운디드 재시도를
            # 소진한 뒤라 여기선 별도 사유로만 올린다. 9/4 실가동에서 이 경로가 "corrupt" 로 강등돼
            # 큐 판독 실패(surface_intake)와 감독 대상 크래시·재기동을 만들었다.
            raise ScenarioStoreUnavailableError(
                f"scenario_queue file temporarily unreadable (TRANSIENT_ACCESS_DENIED): "
                f"{self.path}: {exc}"
            ) from exc
        except (json.JSONDecodeError, OSError) as exc:
            # 파일 전체 corrupt/IO 실패 = fail-loud(전 시나리오 무성 유실 차단, C2/C9 승계).
            raise ScenarioStoreError(f"scenario_queue file corrupt: {self.path}: {exc}") from exc
        if not isinstance(raw, dict):
            raise ScenarioStoreError(f"scenario_queue root must be an object: {self.path}")
        records: list[ScenarioRecord] = []
        evicted = 0
        for rd in raw.get("records", []):
            try:
                records.append(_heal_embedded_hypothesis_identity(ScenarioRecord.from_dict(rd)))
            except (ScenarioRecordError, TypeError, ValueError, KeyError) as exc:
                # per-record 격리 — 손상 레코드만 evict(immortal 차단), 나머지 보존.
                evicted += 1
                log.warning(
                    "scenario_record_corrupt_evict",
                    extra={"error": str(exc)[:200],
                           "scenario_id": rd.get("scenario_id") if isinstance(rd, dict) else None},
                )
                continue
        self._last_read_evicted = evicted  # F6-3: health signal (all-evicted ≠ empty queue)
        cd = raw.get("cooldowns", {})
        cooldowns = {str(k): str(v) for k, v in cd.items()} if isinstance(cd, dict) else {}
        ca = raw.get("cooldown_anchors", {})
        anchors = {str(k): str(v) for k, v in ca.items()} if isinstance(ca, dict) else {}
        # 이 guard 안에서 이어지는 _write 가 앵커를 실어 나를 수 있도록 보관(_last_read_evicted 동형).
        self._last_read_anchors = anchors
        return _StoreData(records=records, cooldowns=cooldowns, cooldown_anchors=anchors)

    def _write(
        self,
        records: list[ScenarioRecord],
        cooldowns: dict[str, str],
        anchors: dict[str, str] | None = None,
    ) -> None:
        """큐 전체를 atomic 하게 쓴다.

        ``anchors`` 미지정 = **직전 ``_read`` 의 앵커를 승계**(모든 ``_write`` 는 같은 ``_guard`` 안에서
        ``_read`` 뒤에 온다). 승계된 앵커는 살아있는 쿨다운 키로 잘라 만료맵과 항상 동형을 유지한다 —
        쿨다운을 건드리지 않는 write 가 앵커만 유실시키는 비대칭을 구조로 차단한다.
        """
        # S8-H persist boundary: refused after cutover; a transient probe error retries once.
        from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
        require_legacy_authority_for_protective_write()
        src = self._last_read_anchors if anchors is None else anchors
        kept = {k: v for k, v in src.items() if k in cooldowns}
        payload = {
            "version": _SCHEMA_VERSION,
            "records": [r.to_dict() for r in records],
            "cooldowns": dict(cooldowns),
            "cooldown_anchors": kept,
        }
        write_json(self.path, payload, indent=None)  # atomic(tmp→os.replace)

    def _prune_cooldowns(self, cooldowns: dict[str, str], now: datetime) -> dict[str, str]:
        out: dict[str, str] = {}
        for k, v in cooldowns.items():
            until = _parse_iso(v)
            if until is not None and until > now:
                out[k] = v
        return out

    def _cooldown_until_for(
        self,
        rec: ScenarioRecord,
        *,
        new_state: ScenarioState,
        now: datetime,
    ) -> str | None:
        """terminal 전이 1건이 각인할 재적재 차단 만료(ISO) — **쿨다운 앵커 SSOT**(DK-18 S3-3).

        band ABORT · retest ABORT · pre-entry ABORT · TTL EXPIRED 가 각각 앵커를 손으로 계산하던 것을
        한 곳으로 모은다(앵커 규칙이 경로마다 갈리면 ``_fresh_evidence_bypasses_cooldown`` 의 기준선이
        경로별로 달라진다).

        앵커 = ABORT 계열은 **판정 시각(now)**, EXPIRED 는 **실제 만료 시각(``rec.expires_at``)** —
        재기동이 오래전 만료를 '지금'으로 앵커해 차단 창을 늘리지 않게 한다. 창 ≤ 0 이거나 이미 지난
        만료면 None(각인 안 함). 창 길이(시간)는 style 별 env prior 그대로(``_cooldown_hours_for``).
        """
        hours = self._cooldown_hours_for(rec.style)
        if hours <= 0:
            return None
        anchor = now
        if new_state is ScenarioState.EXPIRED:
            anchor = _parse_iso(rec.expires_at) or now
        until = anchor + timedelta(hours=hours)
        return until.isoformat() if until > now else None

    def _stamp_cooldown(
        self,
        cooldowns: dict[str, str],
        anchors: dict[str, str],
        rec: ScenarioRecord,
        *,
        new_state: ScenarioState,
        now: datetime,
    ) -> str | None:
        """:meth:`_cooldown_until_for` 결과를 만료맵·앵커맵에 함께 각인하고 until 을 반환한다.

        앵커를 **같이 영속**하는 이유: 구 ``_fresh_evidence_bypasses_cooldown`` 은 시작 시각을
        ``until - _cooldown_hours_for(incoming.style)`` 로 역산했는데, 이때 쓰이는 style 은 각인한
        레코드가 아니라 **재적재를 시도하는 레코드**의 것이다. 서로 다른 창 길이가 섞이면 기준선이
        어긋나 쿨다운이 무력화되거나 새 증거를 부당하게 막는다.
        env 값을 중간에 바꿔도 같은 드리프트가 난다. 실제 각인 시각을 적어두면 역산 자체가 사라진다.
        """
        until = self._cooldown_until_for(rec, new_state=new_state, now=now)
        if until is None:
            return None
        key = _cooldown_key(rec.symbol, rec.playbook)
        cooldowns[key] = until
        anchors[key] = (
            (_parse_iso(rec.expires_at) or now)
            if new_state is ScenarioState.EXPIRED
            else now
        ).isoformat()
        return until

    def _compute_expires(self, created: datetime, style: str | None) -> str:
        """TTL 만료 시각 = 적재 거래일 + N **거래일**, 시각(HH:MM)은 적재 시각 그대로 (STR-16).

        거래일 판정은 KR 거래일 캘린더(``kr_calendar``) — 이 큐는 KR 전용이다(US 는
        ``stockbot.scenario.us_scenario``/``us_shadow_runner`` 가 자기 축을 소유).

        **캘린더 미상 폴백**: ``add_trading_days`` 가 None(XKRX 패키지 부재·범위 밖)이면 같은 일수의
        **달력일** TTL 로 내려간다(항상 거래일 TTL 이하 = 보수 방향). 그때 ``scenario_ttl_calendar_
        unavailable`` 를 1회 warn 한다 — 조용히 강등하지 않는다(원칙 D).
        """
        key = (style or "").upper()
        days = self._ttl_days_by_style.get(key, self._default_ttl_days)
        created_kst = created.astimezone(_KST)
        target = add_trading_days(KR_MARKET, created_kst.date().isoformat(), int(days))
        if target is None:
            if not self._ttl_calendar_warned:
                self._ttl_calendar_warned = True
                log.warning(
                    "scenario_ttl_calendar_unavailable",
                    extra={"style": key or "UNKNOWN", "ttl_trading_days": days,
                           "fallback": "calendar_days"},
                )
            return (created + timedelta(days=int(days))).isoformat()
        span = (date.fromisoformat(target) - created_kst.date()).days
        return (created + timedelta(days=span)).isoformat()

    def _cooldown_hours_for(self, style: str | None) -> float:
        """B-3: style 별 쿨다운 창(시간). 미상/None style → _default(구 SCENARIO_COOLDOWN_HOURS 폴백)."""
        return self._cooldown_by_style.get((style or "").upper(), self._default_cooldown_hours)

    def _fresh_evidence_bypasses_cooldown(
        self,
        record: ScenarioRecord,
        cooldown_until: str,
        cooldown_anchor: str | None = None,
    ) -> bool:
        """이 후보의 PIT 증거가 쿨다운을 만든 사건보다 **뒤**인가(= 새 분석이므로 재적재 허용).

        쿨다운은 "같은 증거의 churn"만 막는다 — 같은 세션에서 스캔이 새 좌표를 내면 그것은 새 증거이고,
        익일 프리마켓 스캔은 당연히 새 증거다. 둘 다 이 판정으로 통과한다.

        기준선(``cooldown_anchor``) = ``_stamp_cooldown`` 이 각인한 **실제 사건 시각**. 각인 없는 구
        레코드만 ``until - _cooldown_hours_for(record.style)`` 로 역산하는데, 이 역산은 각인한 레코드가
        아니라 **재적재를 시도하는 레코드**의 style 을 쓰므로 style 이 섞이면(주입 map·env 변경 포함)
        기준선이 어긋난다(그래서 앵커를 영속시켰다). 증거·만료가 파싱 불가면 보수적으로 차단 유지.
        """
        evidence_at = _record_evidence_at(record)
        until = _parse_iso(cooldown_until)
        if evidence_at is None or until is None:
            return False
        started_at = _parse_iso(cooldown_anchor) if cooldown_anchor else None
        if started_at is None:
            started_at = until - timedelta(hours=self._cooldown_hours_for(record.style))
        return evidence_at > started_at

    def reconcile_candidate_hypotheses(
        self,
        candidates: Sequence[CandidateItem],
        *,
        data_quality: Any = None,
        now: datetime,
        retire_unsupported: bool = True,
    ) -> int:
        """Reconcile exhaustive latest match sets with active pre-entry records.

        For a symbol in this batch, its latest exact match set is authoritative:
        supported scenario ids remain and rejected/disappeared older hypotheses are
        removed without cooldown.  Submitted/fired/position records are immutable.
        Symbols absent from the batch retain their own TTL.  The same pass prunes
        genuinely expired rows and anchors cooldown at actual expiry, not restart time.

        ``retire_unsupported=False`` turns off the *removal* axis and keeps only the TTL
        sweep.  Update-only slots (STR-13 intraday watch) pass a candidate file that is
        not an exhaustive restatement of the morning's hypotheses, so treating it as
        authoritative would silently shrink the queue instead of updating it.
        """
        if _data_quality_status(data_quality) in _DATA_REJECT_STATUSES:
            return 0
        latest: dict[str, tuple[datetime, str, CandidateItem]] = {}
        for item in candidates:
            evidence_at = _candidate_evidence_at(item)
            evidence = item.candidate_evidence
            if evidence_at is None or evidence is None or item.scenario_match_set is None:
                continue
            order_key = (evidence_at, evidence.candidate_id)
            current = latest.get(item.symbol)
            if current is None or order_key > (current[0], current[1]):
                latest[item.symbol] = (evidence_at, evidence.candidate_id, item)

        with self._guard():
            data = self._read()
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            anchors = dict(data.cooldown_anchors)
            survivors: list[ScenarioRecord] = []
            removed = 0
            for rec in data.records:
                if rec.fired_legs or rec.state in (_SUBMITTED | _IN_POSITION):
                    survivors.append(rec)
                    continue
                latest_entry = latest.get(rec.symbol) if retire_unsupported else None
                if latest_entry is not None and rec.state in _PRE_POSITION:
                    latest_at, candidate_id, item = latest_entry
                    rec_at = _record_evidence_at(rec)
                    if rec_at is None or rec_at <= latest_at:
                        supported_ids = {
                            outcome.scenario_id
                            for outcome in item.scenario_match_set.outcomes
                            if outcome.status.value == "SUPPORTED"
                        }
                        if rec.scenario_id not in supported_ids:
                            removed += 1
                            log.info(
                                "scenario_preentry_superseded",
                                extra={
                                    "scenario_id": rec.scenario_id,
                                    "symbol": rec.symbol,
                                    "playbook": rec.playbook,
                                    "candidate_id": candidate_id,
                                },
                            )
                            continue
                if rec.state in _PRE_POSITION and is_expired(rec.expires_at, now):
                    removed += 1
                    self._stamp_cooldown(
                        cooldowns, anchors, rec,
                        new_state=ScenarioState.EXPIRED, now=now,
                    )
                    continue
                survivors.append(rec)
            if removed or survivors != data.records or cooldowns != data.cooldowns:
                self._write(survivors, self._prune_cooldowns(cooldowns, now), anchors)
            return removed

    # ── enqueue (C게이트 승계 — 주문 0) ─────────────────────────────────────────
    def enqueue(
        self,
        record: ScenarioRecord,
        *,
        data_quality: Any = None,
        now: datetime,
    ) -> ScenarioRecord | None:
        """시나리오를 큐에 적재(주문 0·R4). C7/C8(데이터 CORRUPT/STALE) 거부·쿨다운 차단·중복 idempotent.

        C3(스키마)는 ``record`` 생성 시 이미 강제됨. 반환:
          - 신규 적재 → 부여된 id/created/expires 를 담은 새 레코드
          - 활성 중복(pre-position) → 좌표를 최신화한 idempotent 갱신 레코드(식별/상태/체결 보존)
          - 활성 중복(포지션 有) → 기존 레코드 그대로(좌표 미변경 = 라이브 stop 보호)
          - 데이터 게이트/쿨다운 거부 → None
        """
        status = _data_quality_status(data_quality)
        if status in _DATA_REJECT_STATUSES:  # C7 CORRUPT / C8 STALE
            log.info(
                "scenario_enqueue_data_gate_reject",
                extra={"symbol": record.symbol, "playbook": record.playbook, "status": status},
            )
            return None
        if record.expires_at and is_expired(record.expires_at, now):
            log.info(
                "scenario_enqueue_expired_skip",
                extra={"symbol": record.symbol, "playbook": record.playbook},
            )
            return None
        key = _cooldown_key(record.symbol, record.playbook)
        with self._guard():
            data = self._read()
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            records = data.records
            for i, r in enumerate(records):
                if (r.symbol == record.symbol and r.playbook == record.playbook
                        and r.state not in _TERMINAL):
                    if r.fired_legs:
                        # 포지션 有 — 좌표 갱신 금지(라이브 stop 은 관리층 소유). 기존 보존.
                        return r
                    revision_order = _incoming_revision_order(record, r)
                    if revision_order < 0:
                        # 오래된 후보 파일 재섭취는 최신 embedded view/좌표를 역행시키지 않는다.
                        return r
                    if revision_order > 0:
                        # 새 가설은 새 수명이다. 구 ID/TTL/확인상태/raise-only stop 을 상속하지 않는다.
                        created = now.isoformat()
                        updated = replace(
                            record,
                            scenario_id=record.scenario_id or uuid.uuid4().hex[:12],
                            created_at=created,
                            expires_at=(
                                record.expires_at
                                or self._compute_expires(now, record.style)
                            ),
                            state=ScenarioState.WATCH,
                            last_transition_at=created,
                            fired_legs=(),
                            abort_reason=None,
                        )
                        records[i] = updated
                        cooldowns.pop(key, None)
                        self._write(records, cooldowns)
                        return updated
                    # pre-position 활성 중복 → 좌표 최신화(idempotent), 식별/상태/체결/수명 보존.
                    # W7-1a: origin(lane 축)도 기존 레코드 값 보존(scenario_id/created_at/state 동일 취급).
                    # W7 ⓐ(라벨 정합): coord_source = incoming(record) 값 채택 — 좌표 대부분이 incoming
                    #   출처이므로 라벨과 일치해야 정직(구 "scan→intraday_rescue 승격-only" 규칙은 좌표는
                    #   scan-fresh 인데 라벨만 rescue 로 남는 contract-lie 를 만들어 폐기). rescue 가 필요했던
                    #   후보는 파일 좌표가 무효라 re-intake 가 재적재 자체를 못 하므로, scan 이 갱신해오는
                    #   경우 = 실제 유효한 새 스캔 좌표 = 라벨 scan 이 정직.
                    # W7 ⓑ(raise-only 보존): stop = max(기존, incoming) — enqueue 좌표-refresh 가
                    #   rewrite_preentry raise-only 상향을 파일 원본으로 되돌리던 결함을 닫는다. max 가
                    #   incoming 좌표 위로 올라서면 rewrite 와 동일 규칙(_reconcile_stop_raise)으로 leg
                    #   무효화·plan_risk_krw 재계산(이원화 0).
                    new_stop = _merged_raise_stop(record, r.stop)
                    geo, leg2_invalidated = _reconcile_stop_raise(record, new_stop)
                    updated = replace(
                        record,
                        stop=new_stop,
                        scenario_id=r.scenario_id,
                        created_at=r.created_at,
                        expires_at=r.expires_at,
                        state=r.state,
                        last_transition_at=r.last_transition_at,
                        fired_legs=r.fired_legs,
                        abort_reason=r.abort_reason,
                        origin=r.origin,
                        coord_source=record.coord_source,
                        **geo,
                    )
                    if leg2_invalidated:
                        log.info(
                            "scenario_preentry_leg2_invalidated",
                            extra={
                                "scenario_id": r.scenario_id,
                                "symbol": record.symbol,
                                "reason": "entry2_invalidated_by_enqueue_stop_merge",
                                "new_stop": new_stop,
                                "prev_stop": record.stop,
                            },
                        )
                    records[i] = updated
                    self._write(records, cooldowns)
                    return updated
            # A replay can target a playbook that no longer has a row, so duplicate-key
            # ordering alone is insufficient.  Never add an older/legacy sibling beside a
            # newer exact candidate revision already active for the same symbol.
            incoming_at = _record_evidence_at(record)
            symbol_evidence = [
                at
                for existing in records
                if existing.symbol == record.symbol
                if (at := _record_evidence_at(existing)) is not None
            ]
            if symbol_evidence and (
                incoming_at is None or incoming_at < max(symbol_evidence)
            ):
                log.info(
                    "scenario_enqueue_stale_symbol_revision_skip",
                    extra={"symbol": record.symbol, "playbook": record.playbook},
                )
                return None
            # 쿨다운은 같은 증거의 churn 만 막는다. 이후 PIT revision 은 새 분석이므로 허용한다.
            if key in cooldowns:
                _anchor = data.cooldown_anchors.get(key)
                if self._fresh_evidence_bypasses_cooldown(record, cooldowns[key], _anchor):
                    cooldowns.pop(key, None)
                else:
                    log.info(
                        "scenario_enqueue_cooldown_skip",
                        extra={"symbol": record.symbol, "playbook": record.playbook,
                               "cooldown_until": cooldowns[key],
                               "cooldown_anchor": _anchor},
                    )
                    return None
            # 신규 — 수명 필드 부여(C6 expires 산정).
            created = record.created_at or now.isoformat()
            created_dt = _parse_iso(created) or now
            enq = replace(
                record,
                scenario_id=record.scenario_id or uuid.uuid4().hex[:12],
                created_at=created,
                expires_at=record.expires_at or self._compute_expires(created_dt, record.style),
                state=ScenarioState.WATCH,
                last_transition_at=created,
                fired_legs=(),
            )
            records.append(enq)
            self._write(records, cooldowns)
            return enq

    # ── advance (시장 관측 1-pass — zone 도달 감지·abort/expire) ─────────────────
    def advance_all(
        self,
        mark_fn: Callable[[str], float | None],
        *,
        now: datetime,
    ) -> list[ScenarioTransition]:
        """큐의 각 레코드를 현재 mark 로 1-pass 관측 전진. **주문 0 · 트리거 판정 0 · 무효화 0.**

        D1/D2(S5): advance_all 은 ①TTL 만료(WATCH/APPROACH → EXPIRED terminal evict + 쿨다운) ②APPROACH
        라벨링(WATCH → APPROACH, 관측 전용·진입 판정 아님) **만** 수행한다. 진입 트리거(→TRIGGERED)는
        would_trigger 권위가 ``mark_triggered`` 로, 무효화(→ABORTED)는 invalidation veto 가 소유한다
        (밴드 모델 트리거 감지·auto-abort·재무장은 제거 — counterfactual 진입 측정 보존). 전이 리스트 반환(저널용).
        """
        transitions: list[ScenarioTransition] = []
        with self._guard():
            data = self._read()
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            anchors = dict(data.cooldown_anchors)
            survivors: list[ScenarioRecord] = []
            new_cooldowns: dict[str, str] = {}
            for rec in data.records:
                if rec.state in _TERMINAL:
                    continue  # terminal 은 원래 evict — 방어적으로 저장 안 함
                try:
                    mark = mark_fn(rec.symbol)
                except Exception:  # mark 조회 실패는 None(전진 없음)
                    mark = None
                new_state, reason = _advance(rec, mark, now, self._approach_pct)
                if new_state == rec.state:
                    survivors.append(rec)
                    continue
                rec2 = rec.with_state(new_state, at=now.isoformat(), reason=reason)
                transitions.append(ScenarioTransition(
                    scenario_id=rec.scenario_id, symbol=rec.symbol,
                    from_state=rec.state, to_state=new_state, reason=reason, at=now.isoformat(),
                ))
                if new_state in _TERMINAL:
                    # 쿨다운 기록: advance 는 D1/D2 후 EXPIRED 만 생성한다(ABORTED=invalidation veto·
                    # MANAGED=handoff_to_manage 소유). ABORTED 조건은 방어적으로 유지(직접 호출 대비).
                    if new_state in (ScenarioState.ABORTED, ScenarioState.EXPIRED):
                        self._stamp_cooldown(
                            new_cooldowns, anchors, rec, new_state=new_state, now=now,
                        )
                    continue  # terminal evict
                survivors.append(rec2)
            merged = {**cooldowns, **new_cooldowns}
            self._write(survivors, self._prune_cooldowns(merged, now), anchors)
        return transitions

    def advance_retest(
        self,
        bar_fn: Callable[[str], tuple[float, float] | None],
        *,
        buffer_pct: float,
        tol_pct: float,
        now: datetime,
        bars_fn: Callable[[str], Sequence[RetestBar] | None] | None = None,
        bars_degraded_fn: Callable[[str], bool] | None = None,
        hold_n: int = _HOLD_N_DEFAULT,
        wick_body_ratio: float = _WICK_BODY_RATIO_DEFAULT,
    ) -> list[ScenarioTransition]:
        """C1c 리테스트 래치 1-pass. ``bar_fn(symbol)`` → ``(close, low)`` 종가확정 근사(None=전진 없음).

        swing 돌파 (WATCH|APPROACH) → (종가 돌파) RETEST_ARMED → (되돌림 홀드) TRIGGERED(발주 후보).
        observe·order 루프 기본 경로(``ScenarioQueueReloader.advance`` default ON). 발주 자체는
        fire_gate/would_trigger 권위 — 이 메서드는 큐 상태만 전진. ``advance_all`` 과 별개(bar 필요).
        전이 리스트 반환. ``with_state`` 가 합법성 강제.

        W1-C6(A-3): ``bars_fn(symbol)`` → 확정 분봉 버퍼(forming 봉 drop·feed 소싱)를 주면 RETEST_ARMED→
        TRIGGERED 홀드 판정을 **확정봉 기반**(``hold_above_n_bars``/``rejection_wick``)으로 강화하고 전이
        reason 을 ``c1c_retest_minute`` 로 스탬프(측정). 버퍼 부재/부족 = 세션 스칼라 폴백 = reason
        ``c1c_retest``(byte-identical). ``bars_fn`` None(기존 호출부·테스트) = 완전 폴백.

        W3-T4a: ``bars_degraded_fn(symbol)`` → 그 심볼의 **마지막 분봉 fetch 가 확정 결손**(예외·요청 floor
        미도달 절단)인가. 버퍼가 비어 근사 폴백으로 내려가려는 순간에만 조회하며(RETEST_ARMED ∧ 버퍼 부재),
        True 면 근사로 확증하지 않고 **미확증**으로 둔다(억제 방향·전이 0). 실패 사유의 원장 기록은 호출부
        소유다 — 큐는 판정만 한다. 미주입(None) = 기존 거동 byte-identical."""
        transitions: list[ScenarioTransition] = []
        with self._guard():
            data = self._read()
            anchors = dict(data.cooldown_anchors)
            survivors: list[ScenarioRecord] = []
            new_cooldowns: dict[str, str] = {}
            changed = False
            for rec in data.records:
                # WATCH/APPROACH = 돌파 래치 후보 · RETEST_ARMED = 리테스트 확인 후보.
                # APPROACH 포함: advance_all 이 zone 근접을 APPROACH 로 라벨한 뒤에도 종가 돌파 래치 가능.
                if rec.state not in (
                    ScenarioState.WATCH,
                    ScenarioState.APPROACH,
                    ScenarioState.RETEST_ARMED,
                ):
                    survivors.append(rec)
                    continue
                try:
                    bar = bar_fn(rec.symbol)
                except Exception:  # bar 조회 실패 = 전진 없음(가비지가 돌파/리테스트 날조 금지)
                    bar = None
                close, low = bar if bar is not None else (None, None)
                bars: Sequence[RetestBar] | None = None
                # rate-limit 예산: 확정 분봉 fetch 는 RETEST_ARMED(리테스트 홀드 판정 실사용) 만 — WATCH/
                # APPROACH 돌파 관측은 종가 스칼라로 충분(분봉 불필요). armed 심볼 = 소집합.
                if bars_fn is not None and rec.state is ScenarioState.RETEST_ARMED:
                    try:
                        bars = bars_fn(rec.symbol)
                    except Exception:  # 분봉 조회 실패 = 세션 스칼라 폴백(fail-soft·날조 금지)
                        bars = None
                # W3-T4a: 버퍼가 비어 근사 폴백으로 내려가려는 그 순간에만 무결성을 묻는다(같은 fetch 의
                # 사유 조회 = 추가 KIS 콜 0). 버퍼가 있으면 확정봉 판정이라 물을 필요가 없다.
                bars_degraded = False
                if (
                    bars_degraded_fn is not None
                    and rec.state is ScenarioState.RETEST_ARMED
                    and not bars
                ):
                    try:
                        bars_degraded = bool(bars_degraded_fn(rec.symbol))
                    except Exception:  # 무결성 조회 실패 = 판정 근거 없음 → 기존 거동(과차단 금지)
                        bars_degraded = False
                new_state, provenance = _retest_advance(
                    rec, close, low, bars,
                    buffer_pct=buffer_pct, tol_pct=tol_pct,
                    hold_n=hold_n, wick_body_ratio=wick_body_ratio,
                    bars_degraded=bars_degraded,
                )
                if new_state is None or new_state == rec.state:
                    survivors.append(rec)
                    continue
                # provenance 스탬프: 분봉 확정만 reason 을 분기(intraday_approx/break = 기존 reason 유지 =
                # bars_fn None 폴백 시 byte-identical).
                reason = (
                    "c1c_retest_minute"
                    if provenance == SEM_MINUTE_CONFIRMED
                    else "c1c_retest"
                )
                transitions.append(ScenarioTransition(
                    scenario_id=rec.scenario_id, symbol=rec.symbol,
                    from_state=rec.state, to_state=new_state, reason=reason,
                    at=now.isoformat(),
                ))
                changed = True
                if new_state in _TERMINAL:
                    # A-4: RETEST_ARMED → ABORTED(종가확정 하방 무효화). terminal 은 write-back 안 함
                    # (_read 가 terminal 을 evict 하지 않으므로 미기록 = evict) + 쿨다운(재적재 churn 방지).
                    self._stamp_cooldown(
                        new_cooldowns, anchors, rec, new_state=new_state, now=now,
                    )
                    continue
                survivors.append(_stamp_first_touch(
                    rec.with_state(new_state, at=now.isoformat(), reason=reason),
                    new_state, now.isoformat(),
                ))
            if changed:
                merged = {**self._prune_cooldowns(data.cooldowns, now), **new_cooldowns}
                self._write(survivors, self._prune_cooldowns(merged, now), anchors)
        return transitions

    def advance_band(
        self,
        mark_fn: Callable[[str], float | None],
        *,
        now: datetime,
        invalidation_fn: Callable[[ScenarioRecord], bool] | None = None,
        force_at_edge: bool = True,
        wait_features_fn: Callable[[ScenarioRecord], dict | None] | None = None,
        wait_family_fn: Callable[[ScenarioRecord], str | None] | None = None,
        wait_enabled: bool = False,
        use_scenario_invalidation: bool = False,
        use_entry_gate_profile: bool = False,
        transition_sink: Callable[[Sequence[BandTransitionRecord]], None] | None = None,
        watcher_params: object | None = None,
    ) -> list[ScenarioTransition]:
        """EB-2/EB-3/EB-4 Band 상태기계 1-pass. ``mark_fn(symbol)`` → 관측가(None=전진 없음).

        WATCH/APPROACH → IN_BAND · edge FORCE / loose_fill → TRIGGERED · ABORT.
        **발주 0**(이 패스는 상태·관측만 쓴다). 단 "shadow 전용"은 아니다 — observe·order 두 루프가
        같은 ``ScenarioQueueReloader.advance`` 를 통해 이것을 돌리고(``ENTRY_BAND_ADVANCE_ENABLED``
        기본 True), 이 패스의 ABORT 는 레코드를 evict 해 order_loop 의 진입 후보 모집단에서 지우며
        TRIGGERED 는 ``demote_immediate_for_retest`` 의 강등 해제 신호로 소비된다(구 "live-inert"
        주석은 사실이 아니어서 2026-09-05 정정).

        EB-3: ``wait_enabled=True`` → WaitBetter 가중합.
        EB-4: ``use_scenario_invalidation=True`` → ``evaluate_scenario_invalidation`` 배선
        (invalidation_fn 우선). ``use_entry_gate_profile=True`` → playbook EntryGateProfile 로
        force_at_edge·wait_policy 해석(wait_family_fn 오버라이드 가능).

        DK-18 S2-①: ``transition_sink`` 를 주면 이 패스가 낸 전이 전체를
        :class:`BandTransitionRecord`(사유·마크·좌표·쿨다운)로 만들어 **락 밖에서 1회** 넘긴다 —
        전이 0건이면 호출 0(매 틱 수백 레코드 × 전이 0 이 정상이라 무전이 틱의 I/O 는 0이어야 한다).
        미주입(None)이면 레코드를 만들지도 않는다(기존 거동 byte-identical). 큐는 sink 가 무엇을 하는지
        모른다(파일 경로 비의존) — 기록 매체는 호출부 소유. sink 는 던지지 않는 계약이며 예외는
        여기서 삼켜 로그만 남긴다(관측이 진입 평가를 절대 막지 않는다).

        DK-18 S10-a: ``watcher_params`` = ``load_watcher_params(settings)`` 결과(``WatcherParams``).
        상방 트리거 셋업의 진입 구간 상한(chase cap)을 watcher 와 **같은 env 값**으로 산출하기 위한
        것이며, 미주입이면 ``WatcherParams()`` prior 기본값을 쓴다(env 미설정 시 watcher 와 동일).
        """
        transitions: list[ScenarioTransition] = []
        band_records: list[BandTransitionRecord] = []
        with self._guard():
            data = self._read()
            changed = False
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            anchors = dict(data.cooldown_anchors)
            survivors: list[ScenarioRecord] = []
            for rec in data.records:
                # EB-6: TRIGGERED 도 invalidation/price_stop ABORT 대상(immortal-TRIGGERED 차단).
                # FORCE/enter/wait 는 pre-band 상태만; TRIGGERED 는 abort-only 경로.
                if rec.state not in (
                    ScenarioState.WATCH, ScenarioState.APPROACH, ScenarioState.IN_BAND,
                    ScenarioState.TRIGGERED,
                ):
                    survivors.append(rec)
                    continue
                try:
                    mark = mark_fn(rec.symbol)
                except Exception:
                    mark = None
                # DK-18 S3: 국면 가드는 레코드당 1회 산출해 무효화 평가·밴드 판정이 **같은 값**을 본다.
                guard = scenario_phase_guard(rec)
                inv = False
                # DK-18 S2-①: 발화한 무효화 토큰(관측 전용). None = 미확인(주입 fn 은 bool 만 준다) —
                # 빈 튜플("평가했고 발화 0")과 구분해 날조하지 않는다.
                inv_fired: tuple[str, ...] | None = None
                if invalidation_fn is not None:
                    try:
                        inv = bool(invalidation_fn(rec))
                    except Exception:
                        inv = False
                elif use_scenario_invalidation:
                    # report 를 직접 받는다 — `.invalidated` 판정은 동일하고 어떤 토큰이 발화했는지만
                    # 추가로 보존한다. trigger_ref 는 evaluator 가 scenario_trigger_ref 로 해소한다.
                    from stockbot.scenario.invalidation import evaluate_scenario_invalidation

                    try:
                        _report = evaluate_scenario_invalidation(
                            rec,
                            price=mark,
                            suppressed_conditions=guard.suppressed_conditions,
                        )
                        inv = _report.invalidated
                        inv_fired = _report.fired
                    except Exception:
                        inv = False
                # TRIGGERED: abort/price_stop only (FORCE 재발화·IN_BAND 재진입 금지)
                if rec.state is ScenarioState.TRIGGERED:
                    if inv or (
                        guard.stop_breach_aborts
                        and mark is not None
                        and math.isfinite(mark)
                        and mark <= rec.stop
                    ):
                        new_state, reason = ScenarioState.ABORTED, (
                            "invalidation" if inv else "price_stop"
                        )
                    else:
                        survivors.append(rec)
                        continue
                    at = now.isoformat()
                    _cd_until = self._stamp_cooldown(
                        cooldowns, anchors, rec, new_state=new_state, now=now,
                    )
                    transitions.append(ScenarioTransition(
                        scenario_id=rec.scenario_id, symbol=rec.symbol,
                        from_state=rec.state, to_state=new_state, reason=reason,
                        at=at,
                    ))
                    if transition_sink is not None:
                        band_records.append(_build_band_transition_record(
                            rec, mark=mark, new_state=new_state, reason=reason, at=at,
                            cooldown_until=_cd_until, invalidation_fired=inv_fired,
                        ))
                    changed = True
                    continue  # terminal evict
                wait_features = None
                wait_policy = None
                edge = force_at_edge
                gate = None
                if use_entry_gate_profile:
                    from stockbot.strategies.entry_gate import resolve_entry_gate

                    gate = resolve_entry_gate(playbook=rec.playbook, style=rec.style)
                    edge = gate.force_at_edge
                # EB-7: WaitBetter 피처/정책
                # - policy: IN_BAND 에서만 (WAIT vs LOOSE 판정)
                # - features_fn: WATCH/APPROACH 도 호출 → rvol_peak·entered_at 세션 추적
                #   (반환 dict 는 IN_BAND 에서만 소비; 그 전은 reloader 상태 사이드이펙트)
                if wait_enabled and rec.state is ScenarioState.IN_BAND:
                    if use_entry_gate_profile and gate is not None:
                        wait_policy = gate.wait_policy()
                        if wait_family_fn is not None:
                            from stockbot.entry.wait_better import policy_for_family

                            try:
                                fam = wait_family_fn(rec)
                            except Exception:
                                fam = None
                            if fam is not None:
                                wait_policy = policy_for_family(fam)
                                if not gate.wait_better_enabled:
                                    from dataclasses import replace as _rep

                                    wait_policy = _rep(wait_policy, enabled=False)
                    else:
                        from stockbot.entry.wait_better import policy_for_family

                        fam = None
                        if wait_family_fn is not None:
                            try:
                                fam = wait_family_fn(rec)
                            except Exception:
                                fam = None
                        wait_policy = policy_for_family(fam)
                    if wait_features_fn is not None:
                        try:
                            wait_features = wait_features_fn(rec)
                        except Exception:
                            wait_features = None
                elif wait_enabled and wait_features_fn is not None and rec.state in (
                    ScenarioState.WATCH, ScenarioState.APPROACH,
                ):
                    with contextlib.suppress(Exception):
                        wait_features_fn(rec)  # peak/entered_at only
                new_state, reason = _band_advance(
                    rec, mark,
                    invalidation_hit=inv,
                    force_at_edge=edge,
                    wait_features=wait_features,
                    wait_policy=wait_policy,
                    phase_guard=guard,
                    watcher_params=watcher_params,
                )
                if new_state is None or new_state == rec.state:
                    survivors.append(rec)
                    continue
                at = now.isoformat()
                if new_state in (ScenarioState.ABORTED, ScenarioState.EXPIRED):
                    _cd_until = self._stamp_cooldown(
                        cooldowns, anchors, rec, new_state=new_state, now=now,
                    )
                    transitions.append(ScenarioTransition(
                        scenario_id=rec.scenario_id, symbol=rec.symbol,
                        from_state=rec.state, to_state=new_state, reason=reason,
                        at=at,
                    ))
                    if transition_sink is not None:
                        band_records.append(_build_band_transition_record(
                            rec, mark=mark, new_state=new_state, reason=reason, at=at,
                            cooldown_until=_cd_until, invalidation_fired=inv_fired,
                        ))
                    changed = True
                    continue  # terminal evict
                survivors.append(_stamp_first_touch(
                    rec.with_state(new_state, at=at, reason=reason), new_state, at,
                ))
                transitions.append(ScenarioTransition(
                    scenario_id=rec.scenario_id, symbol=rec.symbol,
                    from_state=rec.state, to_state=new_state, reason=reason,
                    at=at,
                ))
                if transition_sink is not None:
                    band_records.append(_build_band_transition_record(
                        rec, mark=mark, new_state=new_state, reason=reason, at=at,
                        cooldown_until=None, invalidation_fired=inv_fired,
                    ))
                changed = True
            if changed:
                self._write(survivors, cooldowns, anchors)
        # 관측 배출은 큐 락 **밖**에서(파일 I/O 를 스토어 락 안으로 끌고 들어오지 않는다).
        if transition_sink is not None and band_records:
            try:
                transition_sink(band_records)
            except Exception:  # 관측 실패가 진입 평가·큐 전진을 절대 막지 않는다(원칙 D)
                log.warning("band_transition_sink_failed", exc_info=True)
        return transitions

    # ── record_fire (submit-marker-first 멱등 — R4 게이트) ─────────────────────
    def record_fire(
        self, scenario_id: str, leg: str, *, now: datetime
    ) -> tuple[ScenarioRecord, bool]:
        """leg 제출 마커를 발주 *전*에 커밋한다. 커밋된 레코드와 ``newly_fired`` 플래그를
        반환한다. 러너는 이 마커를 커밋한 *후*에만 실제 발주하되, **발주 스킵 여부는 ``newly_fired`` 로
        구조적으로 판정한다** — 이 메서드는 마커 커밋 + "새로 fired 됐나" 신호를 제공할 뿐이고, 크래시-재로드
        시의 실제 double-fire 차단은 소비자가 ``newly_fired is False`` 이면 발주를 건너뛰는 것으로 완성된다.

        반환 계약:
          - 최초 fire (마커 신규 커밋) → ``(record, True)`` — 러너가 발주.
          - 멱등 no-op (이미 fired 된 leg) → ``(record, False)`` — 상태/디스크 불변, 러너는 발주 스킵.

        R4: leg1 은 state==TRIGGERED, leg2 는 state==SUBMITTED_LEG1(legacy ENTERED_LEG1 허용)에서만 허용 —
        그 전(WATCH/APPROACH)의
        fire 시도는 :class:`ScenarioStateError` 로 거부한다(zone 도달 전 발주 금지). 없는 scenario_id →
        :class:`KeyError`.
        """
        if leg not in _VALID_LEGS:
            raise ValueError(f"leg must be one of {_VALID_LEGS}, got {leg!r}")
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                raise KeyError(f"scenario_id not found: {scenario_id}")
            rec = data.records[idx]
            if leg in rec.fired_legs:
                return rec, False  # 멱등 no-op(재발주 금지) — 디스크 미변경·소비자는 발주 스킵
            if leg == LEG1:
                if rec.state is not ScenarioState.TRIGGERED:
                    raise ScenarioStateError(
                        f"R4: leg1 fire requires TRIGGERED (zone reached), got {rec.state}"
                    )
                new_state = ScenarioState.SUBMITTED_LEG1
            else:  # LEG2
                if rec.state not in (ScenarioState.SUBMITTED_LEG1, ScenarioState.ENTERED_LEG1):
                    raise ScenarioStateError(
                        f"leg2 fire requires SUBMITTED_LEG1 or legacy ENTERED_LEG1, got {rec.state}"
                    )
                new_state = ScenarioState.SUBMITTED_LEG2
            _require_transition(rec.state, new_state)
            # STR-16: 진입 거래일은 **최초 발주 커밋(leg1)** 에 1회만 각인한다. leg2/3 사다리는
            # 같은 포지션의 추가 진입이라 보유 거래일의 기준점을 옮기지 않는다(이미 값이 있으면 보존).
            entry_td = rec.entry_trading_date
            if leg == LEG1 and entry_td is None:
                entry_td = now.astimezone(_KST).date().isoformat()
            rec2 = replace(
                rec, state=new_state, fired_legs=(*rec.fired_legs, leg),
                last_transition_at=now.isoformat(), entry_trading_date=entry_td,
            )
            data.records[idx] = rec2
            # submit-marker-first: fired_legs+SUBMITTED 상태를 발주 전에 디스크에 커밋.
            self._write(data.records, self._prune_cooldowns(data.cooldowns, now))
            return rec2, True

    def mark_triggered(self, scenario_id: str, *, at: str) -> ScenarioRecord:
        """would_trigger 권위(watcher/entry eval)가 진입을 확정했을 때 pre-position → TRIGGERED 를
        커밋한다(D1). EB-2: IN_BAND 도 합법 출발(edge FORCE 후 재확인 경로).

        발주는 하지 않는다 — 소비자는 이 전이 후 ``record_fire`` 로 제출 마커를 커밋한
        뒤에만 발주한다(R4: record_fire 가 TRIGGERED 를 요구하는 것으로 "zone 도달 전 발주 금지" 유지).

        반환 계약:
          - WATCH/APPROACH/IN_BAND → TRIGGERED 전이 커밋 후 새 레코드.
          - 이미 TRIGGERED(재진입/크래시-재평가·band FORCE) → idempotent no-op(디스크 불변).
        ENTERED_*/terminal 에서 호출 = :class:`ScenarioStateError`(불법 전이). 없는 id → :class:`KeyError`.
        """
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                raise KeyError(f"scenario_id not found: {scenario_id}")
            rec = data.records[idx]
            if rec.state is ScenarioState.TRIGGERED:
                return rec  # idempotent — 이미 발주 후보(디스크 미변경)
            # WATCH/APPROACH/IN_BAND → TRIGGERED (with_state 가 전이표로 강제).
            rec2 = _stamp_first_touch(
                rec.with_state(ScenarioState.TRIGGERED, at=at), ScenarioState.TRIGGERED, at,
            )
            data.records[idx] = rec2
            _now = _parse_iso(at)
            self._write(
                data.records,
                self._prune_cooldowns(data.cooldowns, _now) if _now is not None
                else data.cooldowns,
            )
            return rec2

    def handoff_to_manage(self, scenario_id: str, *, now: datetime) -> ScenarioTransition:
        """실제 체결 확인 후 시나리오를 관리층에 인계한다. SUBMITTED/legacy ENTERED 에서만 합법."""
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                raise KeyError(f"scenario_id not found: {scenario_id}")
            rec = data.records[idx]
            if rec.state not in (_IN_POSITION | _SUBMITTED):
                raise ScenarioStateError(
                    f"handoff_to_manage requires a submitted or legacy ENTERED_* state, got {rec.state}"
                )
            _require_transition(rec.state, ScenarioState.MANAGED)
            survivors = [r for j, r in enumerate(data.records) if j != idx]
            self._write(survivors, self._prune_cooldowns(data.cooldowns, now))
            return ScenarioTransition(
                scenario_id=rec.scenario_id, symbol=rec.symbol,
                from_state=rec.state, to_state=ScenarioState.MANAGED,
                reason="handoff", at=now.isoformat(),
                # STR-16: 관리층이 보유 거래일 수를 세는 기준점. leg1 발주 커밋에서 각인된 값.
                entry_trading_date=rec.entry_trading_date,
            )

    def void_orphan_entry(
        self,
        scenario_id: str,
        *,
        now: datetime,
        reason: str = "orphan_no_position",
    ) -> ScenarioTransition:
        """제출 마커가 있지만 실포지션·working 주문이 모두 없을 때 큐 고아를 ABORTED 로 정리.

        호출자(reconcile_pending / shadow fire-after-fill 실패 복구)가 **포지션 부재를 이미 확인**한
        뒤에만 쓴다. advance_all 의 abort 경로와 달리 fired_legs 가 있어도 허용(고아는 마커만 있고
        포지션이 없는 상태). terminal evict + 쿨다운(churn 방지) — MANAGED 인계와 대칭·성공 아님.
        """
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                raise KeyError(f"scenario_id not found: {scenario_id}")
            rec = data.records[idx]
            if rec.state not in (_IN_POSITION | _SUBMITTED):
                raise ScenarioStateError(
                    f"void_orphan_entry requires SUBMITTED_* or legacy ENTERED_*, got {rec.state}"
                )
            _require_transition(rec.state, ScenarioState.ABORTED)
            survivors = [r for j, r in enumerate(data.records) if j != idx]
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            anchors = dict(data.cooldown_anchors)
            self._stamp_cooldown(
                cooldowns, anchors, rec, new_state=ScenarioState.ABORTED, now=now,
            )
            self._write(survivors, cooldowns, anchors)
            return ScenarioTransition(
                scenario_id=rec.scenario_id, symbol=rec.symbol,
                from_state=rec.state, to_state=ScenarioState.ABORTED,
                reason=reason, at=now.isoformat(),
            )

    def rewrite_preentry(
        self,
        scenario_id: str,
        *,
        stop: float | None = None,
        target: float | None = None,
        now: datetime,
        reason: str = "preentry_structure_rewrite",
    ) -> ScenarioRecord | None:
        """P-RS-3: pre-position 좌표 재작성(stop/target 상향만 · entry1 불변 · 발주 0).

        fired_legs 있으면 None(포지션 有 = 관리층 소유). 기하 위반 시 None.
        """
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                return None
            rec = data.records[idx]
            if rec.fired_legs or rec.state in _TERMINAL or rec.state in _IN_POSITION:
                return None
            new_stop = rec.stop if stop is None else float(stop)
            new_tgt = rec.target if target is None else target
            if not (_finite_pos(new_stop) and new_stop < rec.entry1):
                return None
            if new_tgt is not None and not (_finite_pos(new_tgt) and new_tgt > rec.entry1):
                return None
            # raise-only 방어
            if new_stop < rec.stop - 1e-12:
                return None
            if (
                rec.target is not None
                and new_tgt is not None
                and new_tgt < rec.target - 1e-12
            ):
                return None
            if abs(new_stop - rec.stop) < 1e-12 and (
                (new_tgt is None and rec.target is None)
                or (
                    new_tgt is not None
                    and rec.target is not None
                    and abs(new_tgt - rec.target) < 1e-12
                )
            ):
                return rec  # no-op
            # 라이브 결함(2026-07-17 17:02 실로그): raise-only 스탑 상향이 사다리 좌표 위로 올라서면
            # __post_init__ 불변식(stop < entry2 < entry1 · stop < best <= entryN)과 충돌해
            # ScenarioRecordError 로 터졌다 — 기하 정합 처리(사다리 축소·정직)는 enqueue 병합(W7 ⓑ)과
            # 공유하는 _reconcile_stop_raise 단일 규칙(이원화 0): ① new_stop >= entry2 면 2차 leg
            # 무효화 + plan_risk_krw 를 살아남은 leg1 기준 재계산(W7 item2 — 2-leg worst-case 과대
            # 잔존 해소) ② new_stop >= entryN_best 면 band 유리변만 None(점 강등). new_stop < entry1 은
            # 위 게이트(1358·1279)가 보장.
            geo, entry2_invalidated = _reconcile_stop_raise(rec, new_stop)
            updated = replace(
                rec,
                stop=new_stop,
                target=new_tgt,
                last_transition_at=now.isoformat(),
                abort_reason=None,
                **geo,
            )
            if entry2_invalidated:
                log.info(
                    "scenario_preentry_leg2_invalidated",
                    extra={
                        "scenario_id": scenario_id,
                        "symbol": rec.symbol,
                        "reason": "entry2_invalidated_by_stop_raise",
                        "new_stop": new_stop,
                        "prev_entry2": rec.entry2,
                    },
                )
            # candidate_view 좌표는 opaque 스냅샷 — 시나리오 좌표만 갱신(뷰 불변·S5 축소 예정).
            data.records[idx] = updated
            self._write(data.records, self._prune_cooldowns(data.cooldowns, now))
            log.info(
                "scenario_preentry_rewrite",
                extra={
                    "scenario_id": scenario_id,
                    "symbol": rec.symbol,
                    "reason": reason,
                    "stop": new_stop,
                    "prev_stop": rec.stop,
                    "target": new_tgt,
                    "prev_target": rec.target,
                    # W2-6: 이 재작성이 계획 좌표를 떠났는지(원장 자기설명). 지문은 갱신하지
                    # 않는다 — 갱신하면 갈림이 그 자리에서 지워진다.
                    "plan_fingerprint": rec.plan_fingerprint,
                    "coord_fingerprint": updated.current_plan_fingerprint,
                    "coord_drifted": updated.plan_coords_drifted,
                },
            )
            return updated

    def abort_preentry(
        self,
        scenario_id: str,
        *,
        now: datetime,
        reason: str = "preentry_pattern_failed",
    ) -> ScenarioTransition | None:
        """P-RS-3: pre-position 패턴/구조 붕괴 → ABORTED terminal + 쿨다운. fired_legs 있으면 None."""
        with self._guard():
            data = self._read()
            idx = _find_index(data.records, scenario_id)
            if idx is None:
                return None
            rec = data.records[idx]
            # pre-position only(WATCH/APPROACH/RETEST/IN_BAND/TRIGGERED) · fired_legs 없음
            if rec.fired_legs or rec.state not in _PRE_POSITION:
                return None
            try:
                _require_transition(rec.state, ScenarioState.ABORTED)
            except ScenarioStateError:
                return None
            survivors = [r for j, r in enumerate(data.records) if j != idx]
            cooldowns = self._prune_cooldowns(data.cooldowns, now)
            anchors = dict(data.cooldown_anchors)
            self._stamp_cooldown(
                cooldowns, anchors, rec, new_state=ScenarioState.ABORTED, now=now,
            )
            self._write(survivors, cooldowns, anchors)
            log.info(
                "scenario_preentry_abort",
                extra={
                    "scenario_id": scenario_id,
                    "symbol": rec.symbol,
                    "reason": reason,
                    "from_state": rec.state.value,
                },
            )
            return ScenarioTransition(
                scenario_id=rec.scenario_id,
                symbol=rec.symbol,
                from_state=rec.state,
                to_state=ScenarioState.ABORTED,
                reason=reason,
                at=now.isoformat(),
            )

    def rewrite_preentry_pass(
        self,
        mark_fn: Callable[[str], float | None],
        snapshot_fn: Callable[[ScenarioRecord, float], object | None],
        *,
        now: datetime,
        enabled: bool = True,
        transition_sink: Callable[[Sequence[BandTransitionRecord]], None] | None = None,
    ) -> list[ScenarioTransition]:
        """P-RS-3: pre-position 전수 1-pass 재작성/ABORT. ``snapshot_fn(rec, mark)`` → PatternReevalSnapshot|None.

        발주 0. fail-soft per record. transitions 는 ABORT 만(REWRITE 는 좌표 갱신·전이 아님).

        DK-18 S3-6: ``transition_sink`` 는 ``advance_band`` 와 **같은 계약·같은 레코드 형상**
        (:class:`BandTransitionRecord`)이다. 리로더는 이 패스를 밴드 패스 **앞**에서 돌리므로,
        여기서 ABORT 된 레코드는 밴드 원장에 아예 도달하지 않는다 — 2026-09-03 에 실제로 ABORT 의
        다수(48/103)가 이 경로였는데 원장이 밴드 쪽만 봐서 "밴드 전이 0건"으로 보였다. 두 경로가 한
        원장을 공유해야 사유별 분해가 성립한다. sink 는 던지지 않는 계약이며 예외는 여기서 삼킨다.
        """
        if not enabled:
            return []
        from stockbot.scenario.preentry_rescenario import (
            PreEntryAction,
            decide_preentry_rescenario,
        )

        transitions: list[ScenarioTransition] = []
        band_records: list[BandTransitionRecord] = []
        # snapshot of ids first — rewrite/abort mutates store
        try:
            watching = [
                r for r in self.records_watching()
                if not r.fired_legs
            ]
        except Exception:
            return []
        for rec in watching:
            try:
                mark = mark_fn(rec.symbol)
            except Exception:
                mark = None
            if mark is None or not math.isfinite(mark) or mark <= 0:
                continue
            try:
                snap = snapshot_fn(rec, float(mark))
            except Exception:
                snap = None
            try:
                d = decide_preentry_rescenario(
                    entry1=rec.entry1,
                    stop=rec.stop,
                    target=rec.target,
                    last_price=float(mark),
                    snapshot=snap,  # type: ignore[arg-type]
                    enabled=True,
                    # DK-18 S3: 밴드 패스와 **같은 국면 판정 SSOT**. 이 3축을 넘기지 않으면 돌파 셋업의
                    # 정상 대기(가격 < 스톱)가 이 경로에서 손절로 오독된다(2026-09-03 breakout 48건).
                    archetype=rec.archetype.value,
                    current_state=rec.state.value,
                    first_touch_at=rec.first_touch_at,
                )
            except Exception:
                continue
            # per-record 격리(2026-07-17 실로그): 한 레코드의 rewrite/abort 예외(불변식 충돌 등)가
            # 패스 전체를 abort 해 나머지 심볼 rewrite 를 유실하던 결함 — warning+continue 로 격리
            # (_read 의 per-record corrupt evict 와 동일 계급·fail-soft 계약 유지).
            try:
                if d.action is PreEntryAction.ABORT:
                    tr = self.abort_preentry(rec.scenario_id, now=now, reason=d.reason)
                    if tr is not None:
                        transitions.append(tr)
                        if transition_sink is not None:
                            band_records.append(_build_band_transition_record(
                                rec,
                                mark=float(mark),
                                new_state=ScenarioState.ABORTED,
                                reason=d.reason,
                                at=tr.at,
                                # abort_preentry 와 **같은 SSOT** 로 각인값을 재계산(이원화 0).
                                cooldown_until=self._cooldown_until_for(
                                    rec, new_state=ScenarioState.ABORTED, now=now,
                                ),
                                # 이 경로는 토큰 무효화가 아니라 좌표·구조 재판정이라 발화 토큰이 없다.
                                invalidation_fired=(),
                            ))
                elif d.action is PreEntryAction.REWRITE:
                    self.rewrite_preentry(
                        rec.scenario_id,
                        stop=d.stop,
                        target=d.target,
                        now=now,
                        reason=d.reason,
                    )
            except Exception:
                log.warning(
                    "scenario_preentry_record_failed",
                    extra={"scenario_id": rec.scenario_id, "symbol": rec.symbol,
                           "action": d.action.value},
                    exc_info=True,
                )
                continue
        # 관측 배출은 레코드 루프 밖에서 1회(무전이 패스의 I/O 는 0 — advance_band 와 동형 계약).
        if transition_sink is not None and band_records:
            try:
                transition_sink(band_records)
            except Exception:  # 관측 실패가 진입 평가·큐 전진을 절대 막지 않는다(원칙 D)
                log.warning("preentry_transition_sink_failed", exc_info=True)
        return transitions

    # ── crash 재로드 파티션 ─────────────────────────────────────────────────────
    def active_records(self) -> list[ScenarioRecord]:
        """비-terminal 레코드 전체(디스크에서 로드·per-record 격리)."""
        return [r for r in self._read().records if r.state not in _TERMINAL]

    def records_watching(self) -> list[ScenarioRecord]:
        """crash 재로드: pre-position(WATCH/APPROACH/TRIGGERED) — 감시 재개 대상.

        ⚠️ **재진입 후보 리로더 전용**(중복발주 방지). SUBMITTED/ENTERED 를 여기 넣으면 체결된
        레코드가 신규 진입 후보로 재투입돼 double-fire 위험이 있다(생성부 주석 F1 참조). 시세
        **폴링** 심볼 집합은 이것이 아니라 ``symbols_live_for_polling`` 을 써야 한다(아래 참조)."""
        return [r for r in self._read().records if r.state in _PRE_POSITION]

    def records_fireable(self) -> list[ScenarioRecord]:
        """fire idempotency 를 태워야 하는 레코드 = pre-position + ``_SUBMITTED``(LEG1·LEG2).

        ⚠️ 실사고(2026-07-22 · SH-8.19/8.19b): fire 라우팅 side_map(observe_loop.ScenarioReloader)이
        ``records_watching``(pre-position only)에서 빌드돼, leg1 발화로 종목이 ``SUBMITTED_LEG1`` 이
        되면 side_map 에서 빠졌다 → leg2 시도 시 ``scenario_id_for=None`` → ``fire_entry`` 가 큐
        idempotency 를 태우지 않고 **``return True``(발주 진행)로 우회**. live 로 가면 leg2 재발화가
        큐에서 안 막혀 계획 사다리 2차가 중복 발주될 수 있다(리스크 예산 초과). order_loop 의
        ``ladder_leg2_markers`` 가 한 겹 막지만 그건 **fail-OPEN**(마커 유실 시 이중매수) — 큐가
        두 번째 방벽(fail-CLOSED)이 돼야 이중화된다.

        **``SUBMITTED_LEG2`` 도 포함하는 이유(SH-8.19b E2E 가 잡음)**: 첫 leg2 fire 로 상태가
        ``SUBMITTED_LEG1`` → ``SUBMITTED_LEG2`` 가 되면, 그 종목이 side_map 에서 빠질 경우 **leg2
        재시도(마커 유실 등)가 sid=None → return True 로 다시 우회**한다. 재시도 방어(record_fire 가
        이미 fired 된 leg 를 ``newly=False`` 로 막음)를 태우려면 SUBMITTED_LEG2 도 매핑돼 있어야 한다.
        즉 이 집합은 "leg 를 더 발화할 수 있는" 이 아니라 "**fire 재시도를 큐가 판정해야 하는**" 레코드다.
        ``ENTERED_*``/terminal 은 handoff/청산 완료라 제외(handoff 는 ``records_pending_reconcile`` 로
        별도 조회 — side_map 과 직교, 검수 Q4). **재진입 candidate_view(``records_watching``)는 불변** —
        이 함수는 fire 라우팅 전용이고 리로더 후보 집합과 물리적으로 분리된다."""
        return [r for r in self._read().records if r.state in (_PRE_POSITION | _SUBMITTED)]

    def symbols_live_for_polling(self) -> list[str]:
        """시세 폴링 대상 = **terminal 이 아닌 모든 시나리오 심볼**(pre-position + 제출 + 체결).

        ⚠️ 실사고(2026-07-22): 폴링 심볼을 ``records_watching``(pre-position only)으로 잡아,
        종목이 ``SUBMITTED_LEG1`` 이 되는 순간 폴링에서 빠져 **시세 갱신 정지 → shadow 체결 판정
        불가 → SUBMITTED 영구 고착(좀비)**. 화면엔 "진입 후"인데 현재가 빈칸으로 떴다. 제출·체결
        레코드는 여전히 살아있는 관심 종목이므로 시세를 계속 받아야 한다. terminal(ABORTED/EXPIRED/
        MANAGED)만 제외한다(청산 완료 = 폴링 불필요).

        이 함수는 **심볼만** 반환한다 — 레코드가 아니다. 리로더 경로(records_watching)와 물리적으로
        분리해, 폴링 확대가 재진입 후보 집합에 절대 새지 않게 한다(double-fire 차단 구조 유지)."""
        return list(dict.fromkeys(
            r.symbol for r in self._read().records if r.state not in _TERMINAL
        ))

    def records_pending_reconcile(self) -> list[ScenarioRecord]:
        """crash 재로드: 제출 또는 legacy ENTERED_* — 주문/포지션 대조 대기."""
        return [r for r in self._read().records if r.state in (_SUBMITTED | _IN_POSITION)]

    def state_for(self, symbol: str, playbook: str) -> ScenarioState | None:
        """W1-C1 리테스트 emission 리더 — ``(symbol, playbook)`` 활성 레코드의 현재 상태(없으면 None).

        **읽기 전용·부수효과 0·발주 미게이트**(``demote_immediate_for_retest`` 가 소비 — RETEST 확증
        [TRIGGERED] 전 IMMEDIATE chase 를 QUEUE 로 강등). ``records_watching`` 은 리스트를 주고 특정
        키의 상태를 주지 않아 전용 getter 가 필요하다. terminal 레코드는 write 시 evict 되므로 디스크엔
        비-terminal 만 남고(enqueue dedup 계약상 (symbol, playbook) 활성 1건) → 매핑 없음/이미 종결 =
        None. flock 미획득(``_read`` 는 쓰기 아님)이라 lock-free."""
        for rec in self._read().records:
            if rec.symbol == symbol and rec.playbook == playbook:
                return rec.state
        return None

    def state_map(self) -> dict[tuple[str, str], ScenarioState]:
        """W1-C1 SA-2: ``(symbol, playbook) → state`` 전체 스냅샷 — ``state_for`` 를 **틱-1회 read** 로
        상환하는 리더(reloader 가 틱-메모이즈해 후보·setup 마다의 반복 디스크 read+parse 를 제거).

        ``state_for`` 와 **동일 시맨틱**(단일 소스·이원화 0): 같은 ``_read()`` 를 소비하고, 키 충돌 시
        first-win(``state_for`` 가 첫 매칭 레코드를 반환하는 것과 동일 — enqueue 가 (symbol, playbook)
        활성 1건으로 dedup 하므로 방어적). 부수효과 0·lock-free(``_read`` 는 쓰기 아님)."""
        out: dict[tuple[str, str], ScenarioState] = {}
        for rec in self._read().records:
            key = (rec.symbol, rec.playbook)
            if key not in out:  # first-win = state_for 의 첫 매칭 반환과 동형
                out[key] = rec.state
        return out

    def last_read_evicted(self) -> int:
        """F6-3: per-record corrupt evictions during the MOST RECENT read (health signal).

        A read that evicts every record returns ``[]`` — indistinguishable from a genuinely-empty
        queue unless this count is consulted. Consumers surface it so wholesale corruption cannot
        pass as "정상 0건"."""
        return self._last_read_evicted

    def cooldowns(self, *, now: datetime) -> dict[str, str]:
        """활성 쿨다운(만료 prune 후) — 진단/테스트용."""
        return self._prune_cooldowns(self._read().cooldowns, now)

    def reset(self) -> None:
        """테스트/모니터링용 — 큐 파일 제거."""
        with self._lock:
            for p in (self.path, self.lock_path):
                with contextlib.suppress(OSError):
                    if p.exists():
                        p.unlink()


_DATA_REJECT_STATUSES: frozenset[str] = frozenset({"CORRUPT", "STALE"})


def _data_quality_status(dq: Any) -> str:
    """data_quality 를 정규화된 상태 문자열로. str/DataQuality-유사 객체/None 수용. 미상 → OK(허용)."""
    if dq is None:
        return "OK"
    status = dq if isinstance(dq, str) else getattr(dq, "status", None)
    if status is None:
        return "OK"
    s = str(status).upper()
    return s if s in DATA_STATUSES else "OK"


def _find_index(records: list[ScenarioRecord], scenario_id: str) -> int | None:
    for i, r in enumerate(records):
        if r.scenario_id == scenario_id:
            return i
    return None


def _advance(
    rec: ScenarioRecord, mark: float | None, now: datetime, approach_pct: float
) -> tuple[ScenarioState, str | None]:
    """(new_state, reason) — advance_all 관측 1-pass. **트리거 판정도 무효화도 하지 않는다**(D1/D2).

    남은 책임 2개:
      ① TTL 만료(C6) — pre-position 전부. ENTERED_*(포지션 有)만 만료 면제. TRIGGERED 도 ``fired_legs``
        가 비어 있으면(마커만 있고 발주·체결 없음) 만료 대상 — 실사고(2026-07-21): TRIGGERED 무조건
        면제라 만료 하루 지난 좀비(011070·force_at_edge 오격발)가 큐에 불멸 생존했다.
      ② APPROACH 라벨링(관측 전용) — WATCH 가 감시 대역에 들어오면 APPROACH 로 라벨(진입 판정 아님).

    진입 트리거(→TRIGGERED)는 would_trigger 권위가 ``mark_triggered`` 로, 무효화(→ABORTED)는 invalidation
    veto 가 소유한다(밴드 모델 트리거 감지·auto-abort·재무장 제거 — counterfactual 진입 측정 보존).
    mark 부재 시 TTL 만 검사(라벨링 없음).
    """
    if (
        rec.state in (
            ScenarioState.WATCH, ScenarioState.APPROACH, ScenarioState.RETEST_ARMED,
            ScenarioState.IN_BAND,
        )
        or (rec.state is ScenarioState.TRIGGERED and not rec.fired_legs)
    ) and is_expired(rec.expires_at, now=now):
        # TTL 만료(C6) — pre-position 미체결(fired_legs 항상 빈·F6-1). C1c: RETEST_ARMED 도 리테스트가
        # TTL 내 안 오면 만료. EB-2: IN_BAND 도 band 안 무한 대기 금지. TRIGGERED 도 fired_legs 가
        # 비어 있으면(발주·체결 0) 만료 — 무조건 면제는 좀비를 만든다(2026-07-21 011070 실사고).
        return ScenarioState.EXPIRED, "ttl_expired"
    if not _mark_ok(mark):
        return rec.state, None  # mark 부재 → TTL 외 전진 없음
    assert mark is not None  # _mark_ok 로 확정(타입 좁히기)
    if rec.state is ScenarioState.WATCH and _in_approach_band(rec, mark, approach_pct):
        return ScenarioState.APPROACH, None  # 관측 라벨(트리거 아님)
    # APPROACH/TRIGGERED/ENTERED_* = advance 전진 없음(트리거=mark_triggered·관리=관리층 소관)
    return rec.state, None


def scenario_entry_zone(
    rec: ScenarioRecord, *, watcher_params: object | None = None,
) -> EntryZone | None:
    """DK-18 S10-a: ScenarioRecord → 진입 구간(:class:`~trade.entry.band_advance.EntryZone`).

    좌표(entry1/entry1_best/stop)와 archetype 은 레코드가, 상방 트리거의 밴드 폭은 watcher 의
    :func:`~trade.entry.watch.watcher.resolve_chase_cap_pct` 가 소유한다 — 큐가 자기 폭을 발명하면
    watcher 해석(``IMMEDIATE`` vs ``QUEUE``)과 밴드 전이가 다시 갈린다(이원화 0).

    ``watcher_params`` 미주입 = ``WatcherParams()`` prior 기본값. env(``WATCHER_*``·``ATR_CHASE_*``)를
    바꿨다면 호출부가 ``load_watcher_params(settings)`` 결과를 넘겨야 폭이 watcher 와 일치한다
    (``ScenarioQueueReloader`` 가 그렇게 주입한다).
    """
    from stockbot.entry.watch.watcher import WatcherParams, resolve_chase_cap_pct

    params = watcher_params if isinstance(watcher_params, WatcherParams) else WatcherParams()
    try:
        band = rec.leg1_band()
    except Exception:  # 기하 위반/구파일 좌표 — 구간 부재(honest no-entry)
        return None
    arch = rec.archetype.value
    cap: float | None = None
    if arch in UPWARD_TRIGGER_ARCHETYPES:
        cv = rec.candidate_view
        cap = resolve_chase_cap_pct(
            params=params,
            is_reclaim=rec.archetype is Archetype.RECLAIM,
            scan_strategy=rec.scan_strategy or getattr(cv, "scan_strategy", None),
            primary_playbook=rec.playbook,
            trigger=float(band.worst),
            atr_at_scan=getattr(cv, "atr_at_scan", None),
        )
    return resolve_entry_zone(
        archetype=arch,
        band_best=band.best,
        band_worst=band.worst,
        plan_stop=rec.stop,
        chase_cap_pct=cap,
    )


def scenario_phase_guard(rec: ScenarioRecord) -> SetupPhaseGuard:
    """DK-18 S3: ScenarioRecord → :class:`SetupPhaseGuard` (밴드·pre-entry·리테스트 공통 진입점).

    레코드가 가진 3개 축(archetype·현재 상태·첫 경유 시각)을 순수 판정기에 넘기는 얇은 어댑터다.
    이원화 방지: 국면 판정을 하는 코드는 이 함수 하나만 부른다.

    **W2-4(2026-09-05) KR 전용 억제 1건**: 상방 트리거 셋업의 pre-touch 에서 ``structure_break_
    intraday`` 를 추가 억제한다(:data:`~trade.entry.band_advance.STRUCTURE_BREAK_TOKENS` — 사유는
    그 상수 주석). 공유 판정기가 아니라 **이 어댑터**에서 얹는 이유도 같은 곳에 적혀 있다(US 이식본
    파리티 락). 억제는 언제나 **추가만** 한다 — 기존 억제를 걷어내지 않으므로 단조다.
    """
    guard = evaluate_setup_phase_guard(
        archetype=rec.archetype.value,
        current_state=rec.state.value,
        first_touch_at=rec.first_touch_at,
    )
    if guard.post_touch or rec.archetype.value not in UPWARD_TRIGGER_ARCHETYPES:
        return guard
    return replace(
        guard,
        suppressed_conditions=guard.suppressed_conditions | STRUCTURE_BREAK_TOKENS,
    )


def _stamp_first_touch(
    rec: ScenarioRecord, new_state: ScenarioState, at: str
) -> ScenarioRecord:
    """DK-18 S3: 트리거 **첫 충족** 시각 각인(write-once). 각인 조건은 archetype 이 정한다.

    ``touch_states_for`` 가 SSOT — 돌파·되찾기는 TRIGGERED/RETEST_ARMED 만, 눌림은 IN_BAND 부터.
    돌파의 IN_BAND 는 "트리거 **아래**에서 무장"이라 아직 충족이 아니다(band_advance 모듈 docstring).
    이미 각인돼 있으면 불변(첫 시각이 국면 경계이므로 갱신하면 경계가 뒤로 밀린다).
    """
    if rec.first_touch_at is not None:
        return rec
    if new_state.value not in touch_states_for(rec.archetype.value):
        return rec
    return replace(rec, first_touch_at=at)


def _band_advance(
    rec: ScenarioRecord,
    mark: float | None,
    *,
    invalidation_hit: bool = False,
    force_at_edge: bool = True,
    wait_features: dict | None = None,
    wait_policy: object | None = None,
    phase_guard: SetupPhaseGuard | None = None,
    watcher_params: object | None = None,
) -> tuple[ScenarioState | None, str | None]:
    """EB-2/EB-3 Band 1-pass(순수 래퍼) — decide_band_advance → 큐 상태.

    entry1/entry1_best = leg1 band(worst/best). 반환 (new_state|None, reason).
    FORCE/LOOSE_FILL → TRIGGERED · ENTER_BAND → IN_BAND · ABORT → ABORTED.
    ``phase_guard`` 미주입 = 레코드에서 직접 산출(DK-18 S3 SSOT).
    S10-a: 진입 구간은 **항상** :func:`scenario_entry_zone` 이 archetype 별로 산출해 주입한다 —
    돌파가 트리거 아래 구간에서 격발하던 결함의 회귀 락(``entry_zone`` 폴백은 US 파리티 전용).
    """
    band = rec.leg1_band()
    guard = phase_guard if phase_guard is not None else scenario_phase_guard(rec)
    zone = scenario_entry_zone(rec, watcher_params=watcher_params)
    if zone is None:
        # 구간 산출 불가(레코드 불변식상 도달 불가한 방어 분기 — 좌표 기하 위반·캡 무효). 구 하방
        # 기하로 **되돌리지 않고** 레벨 점 구간으로 좁힌다: 폭을 모른다고 "레벨 아래 전 구간"을 여는
        # 것이 바로 S10-a 결함이다. 무효화·스톱 하회 축은 구간과 무관하므로 그대로 평가된다.
        zone = EntryZone(
            lo=band.worst, hi=band.worst, lo_inclusive=True, kind=ZONE_POINT_FALLBACK,
        )
        log.warning(
            "scenario_entry_zone_unresolved",
            extra={"scenario_id": rec.scenario_id, "symbol": rec.symbol,
                   "archetype": rec.archetype.value, "entry1": rec.entry1, "stop": rec.stop},
        )
    action, reason = decide_band_advance(
        current_state=rec.state.value,
        mark=mark,
        band_best=band.best,
        band_worst=band.worst,
        plan_stop=rec.stop,
        invalidation_hit=invalidation_hit,
        force_at_edge=force_at_edge,
        wait_features=wait_features,
        wait_policy=wait_policy,
        phase_guard=guard,
        entry_zone=zone,
    )
    if action is BandAction.FORCE:
        return ScenarioState.TRIGGERED, reason or "force_at_edge"
    if action is BandAction.LOOSE_FILL:
        return ScenarioState.TRIGGERED, reason or "loose_fill"
    if action is BandAction.ENTER_BAND:
        return ScenarioState.IN_BAND, reason or "enter_band"
    if action is BandAction.ABORT:
        return ScenarioState.ABORTED, reason or "invalidation"
    return None, None


def _finite_or_none(value: float | None) -> float | None:
    """비유한(NaN/inf)·부재 마크를 관측 레코드에서 None 으로 정직화(0 강등 금지·JSONL 직렬화 안전)."""
    if value is None:
        return None
    try:
        f = float(value)
    except (TypeError, ValueError):
        return None
    return f if math.isfinite(f) else None


def _build_band_transition_record(
    rec: ScenarioRecord,
    *,
    mark: float | None,
    new_state: ScenarioState,
    reason: str | None,
    at: str,
    cooldown_until: str | None,
    invalidation_fired: tuple[str, ...] | None,
) -> BandTransitionRecord:
    """전이 1건 → :class:`BandTransitionRecord` (순수·좌표는 레코드에 실재하는 것만)."""
    try:
        band = rec.leg1_band()
        band_best: float | None = float(band.best)
        band_worst: float | None = float(band.worst)
    except Exception:  # 기하 위반/구파일 — 좌표 부재를 날조 대신 None 으로
        band_best = band_worst = None
    return BandTransitionRecord(
        at_utc=at,
        trading_date=rec.trading_date,
        scenario_id=rec.scenario_id,
        symbol=rec.symbol,
        playbook=rec.playbook,
        style=rec.style,
        archetype=rec.archetype.value,
        from_state=rec.state.value,
        to_state=new_state.value,
        reason=reason,
        mark=_finite_or_none(mark),
        band_best=band_best,
        band_worst=band_worst,
        entry1=rec.entry1,
        entry1_best=rec.entry1_best,
        entry2=rec.entry2,
        stop=rec.stop,
        target=rec.target,
        zone_lo=rec.zone_lo,
        zone_hi=rec.zone_hi,
        invalidation_tokens=tuple(rec.invalidation),
        invalidation_fired=invalidation_fired,
        cooldown_until=cooldown_until,
        scan_strategy=rec.scan_strategy,
        entry_strategy=rec.entry_strategy,
        origin=rec.origin,
        coord_source=rec.coord_source,
        plan_fingerprint=rec.plan_fingerprint,
        coord_fingerprint=rec.current_plan_fingerprint,
        coord_drifted=rec.plan_coords_drifted,
    )


def _retest_hold_verdict(
    level: float | None, close: float | None, low: float | None,
    bars: Sequence[RetestBar] | None,
    *, tol_pct: float, hold_n: int, wick_body_ratio: float,
    bars_degraded: bool = False,
) -> tuple[bool, str]:
    """리테스트 홀드 확증 + provenance. **분봉 버퍼 우선**(W1-C6/A-3), 부재/부족 시 세션 스칼라 폴백
    (단 그 부재가 **확정 결손**이면 폴백 대신 보류 — ``bars_degraded``·W3-T4a).

    확정 분봉 버퍼(``bars``)가 있으면 확증 = **(구간 내 되돌림 터치 ``touched_level``) AND (N봉 종가 유지
    ``hold_above_n_bars``)** — 폴백 ``retest_confirmed``(touched AND held)와 semantics 정합(S2: 터치 없는
    "돌파 후 고공 유지"만으로 확증 = 추격 재도입 금지). ``rejection_wick``(지지 거부 pin-bar·자체가 터치
    조건 내장)은 **가점 OR**(필수 AND 아님 — AND 스택 = 발화 0 함정). 두 predicate 가 모두 None(버퍼 빈손/
    부족)이고 그 부재가 결손으로 확정되지 않았으면 세션 스칼라 근사(``retest_confirmed``·기존 거동)로
    폴백한다(분봉 미지원 feed·무거래 종목) → provenance 로 ``minute_confirmed``
    vs ``intraday_approx`` 를 정직 표기(측정). touch 톨러런스는 retest ``tol_pct`` 재사용(같은 '레벨 근처'
    의미·새 매직넘버 회피). ``bars`` None(배선 미주입) = 폴백만 = byte-identical.

    W3-T4a: ``bars_degraded=True`` = 버퍼 부재가 **확정된 결손**(fetch 예외·요청 floor 미도달 절단)이라는
    뜻이다. 이때 근사 폴백은 "못 받은 것"을 확증으로 둔갑시키므로 쓰지 않고 **미확증**(False)을 낸다 —
    provenance 는 ``bar_integrity_degraded``(정직 표기·원장 사유). 버퍼가 있으면 이 플래그와 무관하게
    확정봉 판정이 이긴다(절단은 오래된 구간을 깎아 터치를 지울 뿐이라 억제 방향)."""
    if bars:
        mc_hold = hold_above_n_bars(bars, level, hold_n)
        mc_wick = rejection_wick(
            bars, level, touch_tol_pct=tol_pct, min_wick_body_ratio=wick_body_ratio
        )
        if mc_hold is not None or mc_wick is not None:
            # 확정봉 증거 존재 → 확정봉 기반 판정. None(부족) 은 False 취급 안 하고 위 조건에서 걸러졌으므로
            # 여기 도달 = 최소 한 축이 확정. S2: hold 는 터치 선행 필수(touched AND hold) — 터치 없는 홀드
            # = 추격(anti-chase 역행). wick 은 자체 터치 내장이라 그대로 가점 OR.
            touched = touched_level(bars, level, tol_pct=tol_pct)
            confirmed = (touched and bool(mc_hold)) or bool(mc_wick)
            return confirmed, SEM_MINUTE_CONFIRMED
    if bars_degraded:
        # 확정 결손: 근사 폴백 금지(§3-O② 조용한 폴백 = 거짓 정상). 미확증으로 두면 래치는 RETEST_ARMED
        # 로 살아 있으므로 다음 틱에 온전한 버퍼를 받으면 그대로 확증된다(기회 소멸 아님·보류).
        return False, SEM_BAR_INTEGRITY_DEGRADED
    # 폴백: 세션 스칼라 근사(bar_low≈day_low·close≈mark). bars None/빈손 시 기존 거동 그대로(byte-identical).
    confirmed = retest_confirmed(
        broken_level=level, bar_low=low, reference_close=close, tol_pct=tol_pct
    )
    return confirmed, SEM_INTRADAY_APPROX


def _retest_advance(
    rec: ScenarioRecord, close: float | None, low: float | None,
    bars: Sequence[RetestBar] | None = None,
    *, buffer_pct: float, tol_pct: float,
    hold_n: int = _HOLD_N_DEFAULT, wick_body_ratio: float = _WICK_BODY_RATIO_DEFAULT,
    bars_degraded: bool = False,
) -> tuple[ScenarioState | None, str | None]:
    """C1c 리테스트 래치 1-pass(순수) — 전진할 (상태, provenance) 반환(전진 없으면 (None, None)).

    gate = **swing 돌파만**(``archetype==BREAKOUT ∧ style=="SWING"``) — 리테스트 래치는 익일 이후
    세션을 전제하므로 다른 지평(ACCUMULATE·미상)은 대상이 아니다.
    ``entry1`` = 돌파 트리거 = **역할반전 레벨**(돌파 시 저항→리테스트 시 지지). (WATCH|
    APPROACH) ∧ 종가 돌파 → RETEST_ARMED · RETEST_ARMED ∧ 되돌림 홀드 → TRIGGERED · RETEST_ARMED ∧ **종가확정
    하방 무효화 → ABORTED**(A-4). TRIGGERED provenance = 분봉 확정(``minute_confirmed``) vs 세션 근사
    (``intraday_approx``·W1-C6). ``bars`` None(배선 미주입) = 세션 스칼라만 = 기존 거동 byte-identical.
    그 외/데이터 부재 → (None, None).

    W3-T4a: ``bars_degraded=True``(버퍼 부재가 확정 결손) 면 상방 확증만 보류한다 — **하방 무효화(A-4)와
    (WATCH|APPROACH) 돌파 래치는 무변경**이다. 둘 다 세션 스칼라 close 만 쓰고 억제-단조(발화 감소)라
    분봉 무결성과 무관하며, 여기까지 막으면 죽은 래치가 영구 잔류한다(과차단)."""
    if rec.archetype is not Archetype.BREAKOUT or rec.style != "SWING":
        return None, None
    if rec.state in (ScenarioState.WATCH, ScenarioState.APPROACH):
        if break_observed(
            resistance_level=rec.entry1, reference_close=close, buffer_pct=buffer_pct
        ):
            return ScenarioState.RETEST_ARMED, None
        return None, None
    if rec.state is ScenarioState.RETEST_ARMED:
        # 되돌림 홀드(상방 확인·분봉 우선) 우선, 아니면 종가확정 하방 무효화(A-4) → ABORTED(억제-단조).
        confirmed, provenance = _retest_hold_verdict(
            rec.entry1, close, low, bars,
            tol_pct=tol_pct, hold_n=hold_n, wick_body_ratio=wick_body_ratio,
            bars_degraded=bars_degraded,
        )
        if confirmed:
            return ScenarioState.TRIGGERED, provenance
        if break_failed(
            broken_level=rec.entry1, reference_close=close, buffer_pct=buffer_pct
        ):
            return ScenarioState.ABORTED, None
        return None, None
    return None, None


__all__ = [
    "BAND_TRANSITION_SCHEMA_VERSION",
    "LEG1",
    "LEG2",
    "Archetype",
    "BandTransitionRecord",
    "ScenarioQueueStore",
    "ScenarioRecord",
    "ScenarioRecordError",
    "ScenarioState",
    "ScenarioStateError",
    "ScenarioStoreError",
    "ScenarioStoreUnavailableError",
    "ScenarioTransition",
    "is_legal_transition",
]
