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

import math
import threading
from dataclasses import dataclass, field, replace
from datetime import date
from pathlib import Path
from typing import Protocol, runtime_checkable

from trade.learn.thesis_tracker import (
    DEFAULT_BLOCK_RISK_TAGS,
    DEFAULT_MATURATION_TAGS,
)
from trade.shared.contracts.watchlist import (
    WATCHLIST_CLASSIFICATION_MAX_LEN,
    WatchlistRegistrationProvenance,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.strategy.ranking.screeners import SCREENER_TAGS
from trade.strategy.scenario_template import GAP_ENTRY_UNREACHABLE

__all__ = [
    "CURATION_WRITE_LOCK",
    "REALTIME_SEED_TAG",
    "REGISTRATION_SOURCES",
    "SEED_PROVENANCE_TAGS",
    "WATCHLIST_SEED_TAG",
    "WatchlistCurationStore",
    "WatchlistPolicy",
    "WatchlistRecord",
    "WatchlistStoreError",
    "evaluate_auto_registration",
    "evaluate_removal",
    "removal_reason_for_scenario_abort",
    "set_classification",
    "update_note",
]

# 큐레이션 read-modify-write 사이클 직렬화 락(프로세스 내). 러너는 스캔 스레드(스캔 후 자동 큐레이션)와
# watchlist-intake 스레드(수동 /watch 마커 집행)가 같은 watchlist.json 을 load→변형→save 하므로, 락 없인
# 한쪽 save 가 다른 쪽 갱신을 조용히 덮는다(lost update). 두 writer 는 반드시 이 락 안에서 전체 사이클을
# 수행한다. 파일 원자성(write_json 의 os.replace)은 부분쓰기만 막지 사이클 직렬화가 아니다.
CURATION_WRITE_LOCK = threading.Lock()

_WATCHLIST_SCHEMA_VERSION = 1     # 독립 버전(candidate.v1·thesis v1 과 무관)
REGISTRATION_SOURCES = ("auto", "manual")

# seed-origin provenance 태그(engine_votes 채널·측정 층화/제외용). universe 필터를 통과하지 못했지만
# 별도 경로로 펀넬에 강제 합류한 후보의 candidate 아이템에 부착돼, 측정 소비자가 seed-origin 을
# 식별해 제외/층화할 수 있게 한다(candidate_schema 신필드 대신 기존 engine_votes 태그 채널 재사용 —
# 스키마 무변경).
WATCHLIST_SEED_TAG = "WATCHLIST_SEED"
# SH-8.12 그룹 B 배선: KIS 실시간 순위 TR(거래량·등락률 상위 30)에서 온 seed. 워치리스트 seed 와
# **반드시 다른 태그**여야 한다 — 같은 태그를 재사용하면 워치리스트에 등록된 적 없는 종목이
# ``scenario_intake`` 에서 origin="watchlist" 로 보고돼 조용한 거짓 계보가 된다.
REALTIME_SEED_TAG = "REALTIME_SEED"
# seed-origin 판정의 SSOT. 소비자(candidate_writer 의 top_n 가산 슬롯 · tag_verdict 의 forward 모집단
# 제외)는 개별 태그가 아니라 이 집합으로 판정한다 — 새 seed 소스가 늘 때 소비자 재배선을 빠뜨리면
# 그 seed 가 무음 절단되거나 측정 모집단을 오염시킨다(이 저장소의 반복 실패 = 생산자만 만들고
# 소비자를 안 고치는 것).
SEED_PROVENANCE_TAGS = frozenset({WATCHLIST_SEED_TAG, REALTIME_SEED_TAG})


class WatchlistStoreError(Exception):
    """워치리스트 파일이 빈 목록으로 위장하면 안 되는 방식으로 손상됨.

    손상 JSON·미지 스키마 버전·불변식 위반 레코드에서 raise(fail-loud) — 감시 목록의 조용한
    유실을 막는다(thesis_store 의 ThesisStoreError 계약과 동형).
    """


def _require_date(value: object, field_name: str) -> str:
    """ISO date(YYYY-MM-DD) 문자열; 아니면 WatchlistStoreError(fail-loud)."""
    s = "" if value is None else str(value)
    try:
        date.fromisoformat(s)
    except ValueError as exc:
        raise WatchlistStoreError(f"{field_name} must be an ISO date, got {value!r}") from exc
    return s


def _require_opt_date(value: object, field_name: str) -> str | None:
    """None/빈문자 → None; 그 외는 ISO date 강제."""
    if value is None or value == "":
        return None
    return _require_date(value, field_name)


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
class WatchlistRecord:
    """한 종목의 큐레이션 레코드.

    금지(Q4·미소유): thesis_text / state / days_tracked / score_history — 측정 저널(thesis_store)
    소관이며 read-time 조인 대상. 여기엔 큐레이션 lifecycle 필드만 둔다.
    """

    symbol: str
    registered_at: str                      # ISO date — 최초 등록일(재활성 시 갱신)
    registration_source: str                # "auto" | "manual"
    registration_reason: str                # cohort명/태그/owner 노트
    last_seen: str                          # ISO date — 마지막 자격 재확인 거래일(stale 기준)
    active: bool = True
    scan_strategy: str | None = None        # S3 예약 자리(2단 라벨 1차 = 스캔 전략 provenance)
    capture_price: float | None = None      # 등록시점 캡처가(관측시점가) — 대시보드 등락율 기준. 소급 불가=None
    removed_at: str | None = None
    removal_reason: str | None = None
    user_note: str | None = None
    classification: str | None = None
    registration_provenance: WatchlistRegistrationProvenance | None = None

    def __post_init__(self) -> None:
        if not self.symbol:
            raise WatchlistStoreError("symbol required")
        if self.registration_source not in REGISTRATION_SOURCES:
            raise WatchlistStoreError(
                f"{self.symbol}: registration_source must be one of {REGISTRATION_SOURCES}, "
                f"got {self.registration_source!r}"
            )
        _require_date(self.registered_at, "registered_at")
        _require_date(self.last_seen, "last_seen")
        _require_opt_date(self.removed_at, "removed_at")
        if not self.active and self.removed_at is None:
            raise WatchlistStoreError(f"{self.symbol}: inactive record must have removed_at")
        if self.active and self.removed_at is not None:
            raise WatchlistStoreError(f"{self.symbol}: active record must not have removed_at")
        if self.user_note is not None and len(self.user_note) > 1000:
            raise WatchlistStoreError(f"{self.symbol}: user_note exceeds 1000 characters")
        if (
            self.classification is not None
            and len(self.classification) > WATCHLIST_CLASSIFICATION_MAX_LEN
        ):
            raise WatchlistStoreError(
                f"{self.symbol}: classification exceeds "
                f"{WATCHLIST_CLASSIFICATION_MAX_LEN} characters"
            )
        if (
            self.registration_provenance is not None
            and self.registration_provenance.symbol != self.symbol
        ):
            raise WatchlistStoreError(
                f"{self.symbol}: registration provenance symbol must match record"
            )

    def to_dict(self) -> dict:
        return {
            "symbol": self.symbol,
            "registered_at": self.registered_at,
            "registration_source": self.registration_source,
            "registration_reason": self.registration_reason,
            "last_seen": self.last_seen,
            "active": self.active,
            "scan_strategy": self.scan_strategy,
            "capture_price": self.capture_price,
            "removed_at": self.removed_at,
            "removal_reason": self.removal_reason,
            "user_note": self.user_note,
            "classification": self.classification,
            "registration_provenance": (
                self.registration_provenance.to_dict()
                if self.registration_provenance is not None else None
            ),
        }

    @classmethod
    def from_dict(cls, d: dict) -> WatchlistRecord:
        if not isinstance(d, dict):
            raise WatchlistStoreError(f"watchlist record is not an object: {d!r}")
        try:
            return cls(
                symbol=str(d["symbol"]),
                registered_at=str(d["registered_at"]),
                registration_source=str(d["registration_source"]),
                registration_reason=str(d.get("registration_reason", "")),
                last_seen=str(d["last_seen"]),
                active=bool(d["active"]),
                scan_strategy=(None if d.get("scan_strategy") is None else str(d["scan_strategy"])),
                capture_price=(
                    None if d.get("capture_price") is None else float(d["capture_price"])
                ),
                removed_at=(None if d.get("removed_at") is None else str(d["removed_at"])),
                removal_reason=(
                    None if d.get("removal_reason") is None else str(d["removal_reason"])
                ),
                user_note=None if d.get("user_note") is None else str(d["user_note"]),
                classification=(
                    None if d.get("classification") is None else str(d["classification"])
                ),
                registration_provenance=(
                    None
                    if d.get("registration_provenance") is None
                    else WatchlistRegistrationProvenance.from_dict(d["registration_provenance"])
                ),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise WatchlistStoreError(f"corrupt watchlist record {d.get('symbol')!r}: {exc}") from exc


@dataclass(frozen=True)
class WatchlistPolicy:
    """등록/제거 임계값. 전부 label/큐레이션 정책 — order-path 무영향(원칙 G).

    ``score_cut`` 기본 None = context_score 컷 비활성(컷값 근거 없음 — research §1-3, 임의값 금지).
    러너가 env ``WATCHLIST_SCORE_CUT``/``WATCHLIST_STALE_DAYS`` 로 오버라이드해 주입한다.
    ``retention_days >= stale_days`` (stale 제거가 prune 보다 먼저).
    """

    score_cut: float | None = None
    stale_days: int = 5             # thesis_tracker RETIRED 5일 승계(큐레이션 정책으로 재정의)
    retention_days: int = 30        # removed 레코드 보존 후 prune(측정 추적)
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


# evaluate_removal 분기표 (원칙 H):
#   ┌───────────────────────────────────────────────┬─────────────────────────────────┐
#   │ 조건                                            │ 결과                             │
#   ├───────────────────────────────────────────────┼─────────────────────────────────┤
#   │ block_risk_fired (source 무관)                  │ reason="block_risk:..." (제거)   │
#   │ source=="auto" ∧ stale_days 경과               │ reason="stale:<N>d" (제거)       │
#   │ source=="manual" ∧ stale                        │ None (수동은 stale 면제 — Q5)    │
#   │ 위 전부 미충족                                  │ None (존치)                      │
#   └───────────────────────────────────────────────┴─────────────────────────────────┘
# block-risk 는 안전 우선 → 자동/수동 무관 즉시 제거(owner 재등록 가능). stale 은 자동 등록만.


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
    ``calendar_stale_days`` = 오늘 - last_seen(호출자가 계산). 자동 등록만 stale 적용(Q5).
    """
    pol = policy or WatchlistPolicy()
    if block_risk_fired:
        tag = block_risk_reason or "fired"
        return f"block_risk:{tag}"
    if record.registration_source == "auto" and calendar_stale_days >= pol.stale_days:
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
# reason 리터럴의 SSOT 는 trade.entry.* 다. watchlist 순수성(상위 레이어 미의존 — 모듈 docstring
# 계약)을 지키려 import 대신 리터럴을 복제하고 provenance 를 명시한다(drift 시 이 표 갱신). 출처:
#   - "invalidation" / "price_stop"    : trade/entry/band_advance.py decide_band_advance ABORT
#                                        (+ scenario_queue.py advance_band TRIGGERED abort 인라인)
#   - "c1c_retest" / "c1c_retest_minute": trade/entry/scenario_queue.py advance_retest
#                                        (RETEST_ARMED→ABORTED 종가확정 하방 무효화·A-4)
#   - "preentry_pattern_failed"        : trade/entry/scenario_queue.py abort_preentry 기본 reason
#   - "pattern_or_structure_failed"    : trade/entry/preentry_rescenario.py decide_preentry_rescenario
#   - "price_below_scenario_stop"      : trade/entry/preentry_rescenario.py decide_preentry_rescenario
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


# ── 스토어 ──────────────────────────────────────────────────────────────────
#
# 클래스명이 WatchlistCurationStore 인 이유: trade.learn.thesis_store 가 (오명) ``WatchlistStore``
# 를 이미 점유(실제로는 thesis 저널). scan_orchestrator 가 둘 다 import 하므로 이름 충돌을 피하고,
# "이건 큐레이션 스토어"임을 이름으로 명시한다(thesis_store 리네임은 S2 경계 밖).


class WatchlistCurationStore:
    """워치리스트 큐레이션 맵을 원자적으로 영속/로드(state dir 아래 watchlist.json)."""

    def __init__(self, path: str | Path) -> None:
        self._path = Path(path)

    @property
    def path(self) -> Path:
        return self._path

    def load(self) -> dict[str, WatchlistRecord]:
        """큐레이션 맵 로드. 부재 → {}(cold). 손상/버전불일치 → WatchlistStoreError(fail-loud)."""
        try:
            data = read_json_or_none(self._path)
        # JSON_STATE_READ_ERRORS(atomic_json SSOT)와 동일 전군 — 좁은 catch 는 oversized-int
        # (ValueError)·깊은 중첩(RecursionError)·비정상 타입(TypeError) 손상이 WatchlistStoreError 로
        # 정규화되지 않고 소비 스레드(watchlist-intake 등)를 죽인다.
        except (ValueError, TypeError, RecursionError) as exc:
            raise WatchlistStoreError(
                f"watchlist file is not valid JSON ({self._path}): {exc}"
            ) from exc
        except OSError as exc:
            raise WatchlistStoreError(
                f"watchlist file could not be read ({self._path}): {exc}"
            ) from exc
        if data is None:
            return {}
        if not isinstance(data, dict):
            raise WatchlistStoreError(f"watchlist file is not a JSON object: {self._path}")
        version = data.get("version")
        if version != _WATCHLIST_SCHEMA_VERSION:
            raise WatchlistStoreError(
                f"watchlist schema version {version!r} != expected {_WATCHLIST_SCHEMA_VERSION} "
                f"({self._path}) — refusing to load an unrecognized watchlist file"
            )
        raw = data.get("records")
        if not isinstance(raw, dict):
            raise WatchlistStoreError(f"watchlist 'records' is not an object: {self._path}")
        records: dict[str, WatchlistRecord] = {}
        for sym, row in raw.items():
            rec = WatchlistRecord.from_dict(row)
            if rec.symbol != sym:
                raise WatchlistStoreError(
                    f"watchlist key {sym!r} != record symbol {rec.symbol!r} (corrupt store)"
                )
            records[sym] = rec
        return records

    def save(self, records: dict[str, WatchlistRecord]) -> None:
        """큐레이션 맵을 원자적으로 영속. 키 == record.symbol (로드 시 재검증)."""
        write_json(
            self._path,
            {
                "version": _WATCHLIST_SCHEMA_VERSION,
                "records": {sym: rec.to_dict() for sym, rec in records.items()},
            },
        )

    def active_symbols(self, records: dict[str, WatchlistRecord]) -> tuple[str, ...]:
        """활성 감시 심볼(등록순 안정 정렬)."""
        return tuple(sym for sym, rec in records.items() if rec.active)


# ── 맵 변환(순수 함수 — 스토어는 load/save I/O, 상태 전이는 여기서 결정론적으로) ──────────────


def add_registration(
    records: dict[str, WatchlistRecord],
    symbol: str,
    source: str,
    reason: str,
    *,
    on_date: str,
    capture_price: float | None = None,
    scan_strategy: str | None = None,
    registration_provenance: WatchlistRegistrationProvenance | None = None,
) -> dict[str, WatchlistRecord]:
    """등록(idempotent). 반환은 새 맵(원본 불변).

    - active 존재 → last_seen 을 on_date 로 갱신(자격 재확인 touch·중복 레코드 미생성). ``capture_price`` 는
      **첫 등록가 보존**(관측시점가 = 최초 등록 순간 — touch 로 덮어쓰지 않음. 단 기존이 None 이면 채움).
      ``scan_strategy`` 도 동일 규율(첫 등록 provenance 보존·None 일 때만 backfill — 구 레코드 소급 채움).
    - removed 존재 → 재활성(등록일·출처·사유·캡처가·전략 재설정, removed_* clear).
    - 부재 → 신규 레코드(capture_price·scan_strategy 각인).
    """
    if source not in REGISTRATION_SOURCES:
        raise WatchlistStoreError(f"source must be one of {REGISTRATION_SOURCES}, got {source!r}")
    _require_date(on_date, "on_date")
    cap = capture_price if (capture_price is not None and math.isfinite(capture_price)) else None
    strat = scan_strategy if (isinstance(scan_strategy, str) and scan_strategy) else None
    out = dict(records)
    existing = out.get(symbol)
    if existing is not None and existing.active:
        # 첫 등록 provenance 보존 — 기존 값이 있으면 유지, None 일 때만(구 레코드 소급 backfill) 채운다.
        out[symbol] = replace(
            existing,
            last_seen=on_date,
            capture_price=existing.capture_price if existing.capture_price is not None else cap,
            scan_strategy=existing.scan_strategy if existing.scan_strategy is not None else strat,
            registration_provenance=(
                existing.registration_provenance
                if existing.registration_provenance is not None else registration_provenance
            ),
        )
        return out
    out[symbol] = WatchlistRecord(
        symbol=symbol,
        registered_at=on_date,
        registration_source=source,
        registration_reason=reason,
        last_seen=on_date,
        active=True,
        scan_strategy=strat,
        capture_price=cap,
        registration_provenance=registration_provenance,
        removed_at=None,
        removal_reason=None,
    )
    return out


def remove_registration(
    records: dict[str, WatchlistRecord],
    symbol: str,
    reason: str,
    *,
    on_date: str,
) -> dict[str, WatchlistRecord]:
    """제거(active → inactive, removed_at/reason 기록). 부재/이미 제거 = no-op. 새 맵 반환."""
    _require_date(on_date, "on_date")
    out = dict(records)
    existing = out.get(symbol)
    if existing is None or not existing.active:
        return out
    out[symbol] = replace(existing, active=False, removed_at=on_date, removal_reason=reason)
    return out


def update_note(
    records: dict[str, WatchlistRecord], symbol: str, note: str | None
) -> dict[str, WatchlistRecord]:
    """Update an active member's operator note without changing membership."""
    existing = records.get(symbol)
    if existing is None or not existing.active:
        raise WatchlistStoreError(f"{symbol}: active watchlist membership required")
    normalized = note.strip() if isinstance(note, str) else None
    normalized = normalized or None
    if normalized is not None and len(normalized) > 1000:
        raise WatchlistStoreError(f"{symbol}: user_note exceeds 1000 characters")
    return {**records, symbol: replace(existing, user_note=normalized)}


def set_classification(
    records: dict[str, WatchlistRecord], symbol: str, classification: str | None
) -> dict[str, WatchlistRecord]:
    """Update an active member's user classification without scenario/order effects.

    자유문자열을 계속 허용한다 — 데스크가 권하는 코드 집합은
    :data:`~trade.shared.contracts.watchlist.WATCHLIST_CLASSIFICATIONS` 이고, 그 검증은 요청을
    만드는 표면(대시보드 라우트)이 한다. 스토어는 길이 계약만 강제한다.
    """
    existing = records.get(symbol)
    if existing is None or not existing.active:
        raise WatchlistStoreError(f"{symbol}: active watchlist membership required")
    normalized = classification.strip() if isinstance(classification, str) else None
    normalized = normalized or None
    if normalized is not None and len(normalized) > WATCHLIST_CLASSIFICATION_MAX_LEN:
        raise WatchlistStoreError(
            f"{symbol}: classification exceeds {WATCHLIST_CLASSIFICATION_MAX_LEN} characters"
        )
    return {**records, symbol: replace(existing, classification=normalized)}


def prune(
    records: dict[str, WatchlistRecord], retention_days: int, *, on_date: str
) -> dict[str, WatchlistRecord]:
    """removed 후 retention_days 경과한 레코드 삭제. active·경계 이내는 존치. 새 맵 반환."""
    _require_date(on_date, "on_date")
    today = date.fromisoformat(on_date)
    out: dict[str, WatchlistRecord] = {}
    for sym, rec in records.items():
        if not rec.active and rec.removed_at is not None:
            elapsed = (today - date.fromisoformat(rec.removed_at)).days
            if elapsed >= retention_days:
                continue
        out[sym] = rec
    return out
