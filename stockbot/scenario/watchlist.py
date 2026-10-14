"""워치리스트 큐레이션 SSOT (D2) — "매일 감시할 종목"의 1급 원장.

research §2 판정 Q1~Q7 구현. 이 스토어는 **감시 대상의 큐레이션**만 소유한다 — 무엇을 매일
universe 에 강제 합류시키고(seed), 운영표면(대시보드/discord)이 직독할 종목 목록의 SSOT.

역할 분리 (Q4·이원화 원천 차단):
  - 이 스토어 = 큐레이션 레코드만(symbol·등록/제거 lifecycle·자동/수동 출처).
  - thesis_store/thesis_tracker(trade.learn) = 자동 파생 **측정 저널**(thesis_text·state·days_tracked·
    score_history) — 별개 계층. 워치리스트는 그 필드를 **미소유**하고, 필요 시 소비자가 read-time 조인한다.
  - ``last_seen`` 은 큐레이션 lifecycle 메타데이터(마지막으로 등록 자격을 재확인한 거래일 = stale 제거
    기준)이지 thesis 측정치가 아니다 — ``registered_at``/``removed_at`` 과 동류. Q4가 금지한 것은 thesis
    측정 필드(days_tracked/score_history/thesis_text/state)이며 lifecycle 날짜는 이 스토어 소관.

영속 (Q7): write_json(atomic) + read_json_or_none(**fail-loud** — 손상/버전불일치는 raise; 빈 목록으로
위장하면 감시 유실). thesis_store 패턴 미러(frozen dataclass + to_dict/from_dict + version 상수).

trade-inert (원칙 G): 랭킹·진입·사이징에 영향 0. 워치리스트는 "감시 대상 확대"만 하며, 스캔 훅은
후보 산출을 절대 차단하지 않는다(fail-soft — scan_orchestrator).

Pure: stdlib + atomic_json + (규칙 함수에서만) 태그 상수. 상위 레이어 미의존.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Protocol, runtime_checkable

from stockbot.scenario.scenario_template import GAP_ENTRY_UNREACHABLE
from stockbot.scenario.thesis_tracker import (
    DEFAULT_BLOCK_RISK_TAGS,
    DEFAULT_MATURATION_TAGS,
)
from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
from stockbot.shared.watchlist import (
    BULK_REGISTRATION_PREFIXES,
    CURATION_WRITE_LOCK,
    REGISTRATION_SOURCES,
    WatchlistCurationStore,
    WatchlistRecord,
    WatchlistStoreError,
    add_registration,
    is_bulk_registration,
    is_persistent_watchlist_record,
    prune,
    remove_registration,
    set_action_state,
    set_classification,
    update_note,
)
from stockbot.strategies.ranking.screeners import SCREENER_TAGS

__all__ = [
    "BULK_REGISTRATION_PREFIXES",
    "CURATION_WRITE_LOCK",
    "REALTIME_RANK_OBSERVED_TAG",
    "REALTIME_SEED_TAG",
    "REGISTRATION_SOURCES",
    "SEED_PROVENANCE_TAGS",
    "WATCHLIST_SEED_TAG",
    "WatchlistCurationStore",
    "WatchlistPolicy",
    "WatchlistRecord",
    "WatchlistStoreError",
    "add_registration",
    "auto_action_state_for_reason",
    "evaluate_auto_registration",
    "evaluate_removal",
    "is_bulk_registration",
    "is_persistent_watchlist_record",
    "prune",
    "removal_reason_for_scenario_abort",
    "remove_registration",
    "set_action_state",
    "set_classification",
    "update_note",
]

# 큐레이션 read-modify-write 사이클 직렬화 락(프로세스 내). 러너는 스캔 스레드(스캔 후 자동 큐레이션)와
# watchlist-intake 스레드(수동 /watch 마커 집행)가 같은 watchlist.json 을 load→변형→save 하므로, 락 없인
# 한쪽 save 가 다른 쪽 갱신을 조용히 덮는다(lost update). 두 writer 는 반드시 이 락 안에서 전체 사이클을
# 수행한다. 파일 원자성(write_json 의 os.replace)은 부분쓰기만 막지 사이클 직렬화가 아니다.
# seed-origin provenance 태그(engine_votes 채널·측정 층화/제외용). universe 필터를 통과하지 못했지만
# 별도 경로로 펀넬에 강제 합류한 후보의 candidate 아이템에 부착돼, 측정 소비자가 seed-origin 을
# 식별해 제외/층화할 수 있게 한다(candidate_schema 신필드 대신 기존 engine_votes 태그 채널 재사용 —
# 스키마 무변경).
WATCHLIST_SEED_TAG = "WATCHLIST_SEED"
# SH-8.12 그룹 B 배선: KIS 실시간 순위 TR(거래량·등락률 상위 30)에서 온 seed. 워치리스트 seed 와
# **반드시 다른 태그**여야 한다 — 같은 태그를 재사용하면 워치리스트에 등록된 적 없는 종목이
# origin="watchlist" 로 보고돼 조용한 거짓 계보가 된다(이 태그로 시나리오 origin 을 매기던
# 후보→시나리오 변환은 2026-10-14 삭제).
REALTIME_SEED_TAG = "REALTIME_SEED"
# 정상 universe/scout 후보가 KIS 실시간 순위에도 포착됐다는 additive provenance. seed-origin이
# 아니므로 SEED_PROVENANCE_TAGS에 넣지 않는다(넣으면 writer top-N/forward 모집단이 오염됨).
REALTIME_RANK_OBSERVED_TAG = "REALTIME_RANK_OBSERVED"
# seed-origin 판정의 SSOT. 소비자(candidate_writer 의 top_n 가산 슬롯 · tag_verdict 의 forward 모집단
# 제외)는 개별 태그가 아니라 이 집합으로 판정한다 — 새 seed 소스가 늘 때 소비자 재배선을 빠뜨리면
# 그 seed 가 무음 절단되거나 측정 모집단을 오염시킨다(이 저장소의 반복 실패 = 생산자만 만들고
# 소비자를 안 고치는 것).
SEED_PROVENANCE_TAGS = frozenset({WATCHLIST_SEED_TAG, REALTIME_SEED_TAG})


@runtime_checkable
class CandidateLike(Protocol):
    """규칙 함수가 읽는 후보의 최소 표면(candidate_schema.CandidateItem 이 충족).

    duck-typed — 워치리스트 규칙이 candidate 스키마 전체에 결합하지 않게 하고, read-time 조인
    소비자(대시보드 등)의 경량 후보 뷰도 통과시킨다.
    """

    @property
    def symbol(self) -> str: ...
    @property
    def context_score(self) -> float: ...
    @property
    def engine_votes(self) -> tuple: ...


@dataclass(frozen=True)
class WatchlistPolicy:
    """등록/제거 임계값. 전부 label/큐레이션 정책 — order-path 무영향(원칙 G).

    ``score_cut`` 기본 None = context_score 컷 비활성(컷값 근거 없음 — research §1-3, 임의값 금지).
    러너가 env ``WATCHLIST_SCORE_CUT``/``WATCHLIST_STALE_DAYS`` 로 오버라이드해 주입한다.
    ``retention_days >= stale_days`` (stale 제거가 prune 보다 먼저).
    """

    score_cut: float | None = None
    stale_days: int = 5  # thesis_tracker RETIRED 5일 승계(큐레이션 정책으로 재정의)
    retention_days: int = 30  # removed 레코드 보존 후 prune(측정 추적)
    screener_tags: frozenset[str] = field(default_factory=lambda: frozenset(SCREENER_TAGS))
    maturation_tags: frozenset[str] = field(default_factory=lambda: DEFAULT_MATURATION_TAGS)
    block_risk_tags: frozenset[str] = field(default_factory=lambda: DEFAULT_BLOCK_RISK_TAGS)

    def __post_init__(self) -> None:
        if self.stale_days < 1:
            raise WatchlistStoreError(f"stale_days must be >= 1, got {self.stale_days}")
        if self.retention_days < self.stale_days:
            raise WatchlistStoreError(
                f"retention_days ({self.retention_days}) must be >= stale_days ({self.stale_days})"
            )


# ── 등록/제거 결정 (순수 함수) ────────────────────────────────────────────────
#
# evaluate_auto_registration 분기표 (원칙 H):
#   ┌──────────────────────────────┬──────────────────────────────────────────┐
#   │ 조건                          │ 결과                                       │
#   ├──────────────────────────────┼──────────────────────────────────────────┤
#   │ engine_votes ∩ screener_tags │ reason="screener:<태그들>" (등록)          │
#   │ engine_votes ∩ maturation    │ reason="maturation:<태그들>" (등록)        │
#   │ score_cut 설정 ∧ score ≥ cut  │ reason="score>=<cut>" (등록)               │
#   │ score_cut None(기본)          │ score 경로 비활성                          │
#   │ 위 전부 미충족                │ None (등록 안 함)                          │
#   └──────────────────────────────┴──────────────────────────────────────────┘
# 우선순위: screener > maturation > score (첫 충족 사유를 반환 — provenance 명확).


def evaluate_auto_registration(
    candidate: CandidateLike, policy: WatchlistPolicy | None = None
) -> str | None:
    """후보가 자동 등록 자격을 갖추면 등록 사유 문자열, 아니면 None (순수).

    스캔 시점 가용 신호만 사용(research §1-3: grade 는 스캔 시점 미가용). SCREENER_*·maturation
    태그는 후보의 engine_votes 에 실려 있다(candidate_ranker 가 부착). 리터럴 금지 — 태그 집합은
    screeners.SCREENER_TAGS·thesis_tracker.DEFAULT_MATURATION_TAGS 에서 import(drift-guard).
    """
    pol = policy or WatchlistPolicy()

    # SH-3.1a(owner 2026-07-21 "저 정도면 워치리스트에 들어가야"): 진입 앵커가 도달성 지평 밖이라
    # 시나리오를 만들지 않은 후보(gap=entry_unreachable)는 "진입 못 한 좋은 주식" — 워치리스트 소관.
    # getattr 폴백 = CandidateLike 프로토콜(레거시 stub) 호환·미스탬프는 미해당.
    if getattr(candidate, "scenario_gap_reason", None) == GAP_ENTRY_UNREACHABLE:
        return "deep_entry:unreachable"

    votes = frozenset(candidate.engine_votes)

    screener_hits = sorted(votes & pol.screener_tags)
    if screener_hits:
        return "screener:" + ",".join(screener_hits)

    maturation_hits = sorted(votes & pol.maturation_tags)
    if maturation_hits:
        return "maturation:" + ",".join(maturation_hits)

    if pol.score_cut is not None and candidate.context_score >= pol.score_cut:
        return f"score>={pol.score_cut}"

    return None


def auto_action_state_for_reason(reason: str) -> str | None:
    """자동 큐레이션 사유를 현재 행동 상태로 옮긴다(주문·랭킹 영향 0).

    현재 자동 등록 자격은 전부 **진입 구조/성숙도** 근거다. 기업 품질 가설인
    ``classification``을 만들지 않고, 좋은 자리 대기 행동만 스탬프한다.
    """
    if reason.startswith(("screener:", "maturation:", "deep_entry:", "scenario_unfilled:")):
        return WATCHLIST_ACTION_SETUP_WAIT
    return None


# evaluate_removal 분기표 (원칙 H):
#   ┌───────────────────────────────────────────────┬─────────────────────────────────┐
#   │ 조건                                            │ 결과                             │
#   ├───────────────────────────────────────────────┼─────────────────────────────────┤
#   │ block_risk_fired (source 무관)                  │ reason="block_risk:..." (제거)   │
#   │ core_admission_candidate ∧ stale                │ None (기업 가설 관찰 계속)        │
#   │ source=="auto" ∧ stale_days 경과               │ reason="stale:<N>d" (제거)       │
#   │ source=="manual" ∧ stale                        │ None (수동은 stale 면제 — Q5)    │
#   │ 위 전부 미충족                                  │ None (존치)                      │
#   └───────────────────────────────────────────────┴─────────────────────────────────┘
# block-risk 는 상폐/부도급 기업 가설 붕괴라 자동/수동/core 무관 즉시 제거(owner 재등록 가능).
# stale 은 자동 등록 중에서도 전술 관찰에만 적용하고 core 기업 가설은 날짜만으로 폐기하지 않는다.


def evaluate_removal(
    record: WatchlistRecord,
    *,
    block_risk_fired: bool,
    calendar_stale_days: int,
    block_risk_reason: str = "",
    policy: WatchlistPolicy | None = None,
) -> str | None:
    """active 레코드의 제거 사유(문자열) 또는 None (순수).

    ``block_risk_fired`` = 오늘 후보의 engine_votes 에 block-risk 태그 발화(호출자가 판정).
    ``calendar_stale_days`` = 오늘 - last_seen(호출자가 계산). 자동 전술 등록만 stale 적용(Q5).
    core 분류는 출처와 무관하게 stale 면제이며 명시적 block-risk는 계속 우선한다.
    """
    pol = policy or WatchlistPolicy()
    if block_risk_fired:
        tag = block_risk_reason or "fired"
        return f"block_risk:{tag}"
    if (
        not is_persistent_watchlist_record(record)
        and record.registration_source == "auto"
        and calendar_stale_days >= pol.stale_days
    ):
        return f"stale:{calendar_stale_days}d"
    return None


# W7-2: ABORTED 시나리오 전이 → 워치리스트 자동 강등(무효화된 셋업만 제거).
#
# removal_reason_for_scenario_abort 분기표 (원칙 H — to_state==ABORTED 전이에서만 호출):
#   ┌───────────────────────────────────────────────┬─────────────────────────────────┐
#   │ ABORTED 전이 reason (head 토큰)                 │ 결과                             │
#   ├───────────────────────────────────────────────┼─────────────────────────────────┤
#   │ 무효화/구조 붕괴 계열 (_ABORT_REMOVE_REASONS)   │ "scenario_invalidated:<reason>"  │
#   │                                                 │   (워치 제거)                    │
#   │ 수명 관리 계열 (ttl_expired/orphan_no_position/ │ None (워치 유지)                 │
#   │   handoff)                                      │                                  │
#   │ 그 외/애매                                      │ None (보수·fail-safe 유지)       │
#   └───────────────────────────────────────────────┴─────────────────────────────────┘
# 원리: 셋업이 "틀린"(무효화·구조 하방) 것만 강등한다. "시간이 지난"(ttl_expired) · 포지션 잔재
# 정리(orphan_no_position) · 관리 인계(handoff) 는 셋업 실패가 아니므로 워치 유지(다음 스캔 재평가).
# 애매하면 유지 — 잘못 지우는 것보다 남기는 게 안전(원칙 A/보수 default None).
#
# reason 리터럴의 SSOT 는 stockbot.entry.* 다. watchlist 순수성(상위 레이어 미의존 — 모듈 docstring
# 계약)을 지키려 import 대신 리터럴을 복제하고 provenance 를 명시한다(drift 시 이 표 갱신). 출처:
#   - "invalidation" / "price_stop"    : stockbot/entry/band_advance.py decide_band_advance ABORT
#                                        (+ scenario_queue.py advance_band TRIGGERED abort 인라인)
#   - "c1c_retest" / "c1c_retest_minute": stockbot/scenario/scenario_queue.py advance_retest
#                                        (RETEST_ARMED→ABORTED 종가확정 하방 무효화·A-4)
#   - "preentry_pattern_failed"        : stockbot/scenario/scenario_queue.py abort_preentry 기본 reason
#   - "pattern_or_structure_failed"    : stockbot/scenario/preentry_rescenario.py decide_preentry_rescenario
#   - "price_below_scenario_stop"      : stockbot/scenario/preentry_rescenario.py decide_preentry_rescenario
_ABORT_REMOVE_REASONS: frozenset[str] = frozenset(
    {
        "invalidation",
        "price_stop",
        "c1c_retest",
        "c1c_retest_minute",
        "preentry_pattern_failed",
        "pattern_or_structure_failed",
        "price_below_scenario_stop",
    }
)


def removal_reason_for_scenario_abort(transition_reason: str | None) -> str | None:
    """ABORTED 시나리오 전이의 reason → 워치 제거 사유 ``"scenario_invalidated:<reason>"`` 또는 None (순수).

    호출자는 ``to_state == ABORTED`` 전이에 대해서만 이 함수를 부른다(TTL 만료는 EXPIRED = 별도
    상태). 무효화·구조 붕괴 계열만 제거로 매핑하고, 수명 관리(ttl/orphan/handoff)·미지 reason 은
    None(유지)으로 보수 처리한다. ``head = reason.split(':')[0]`` 로 매칭 → 미래 ``invalidation:vwap_loss``
    류 접미 붙은 reason 도 head 로 흡수(현행 리터럴은 접미 없음).
    """
    if not transition_reason:
        return None
    head = transition_reason.split(":", 1)[0].strip()
    if head in _ABORT_REMOVE_REASONS:
        return f"scenario_invalidated:{transition_reason}"
    return None


# 시장 중립 원장 전이는 stockbot.shared.watchlist에서 재수출한다.
