"""W5-L2 entry-deny 원장 — armed-but-denied 진입 결정(EntryAction.BLOCK/REJECT)의 durable 영속.

W5 검수 finding: 진입 게이트가 would_trigger 후보를 BLOCK(RiskEngine hard_block)·REJECT(activation
미충족·not sizable·stop_not_below_entry)로 거절해도 그 사실이 **어디에도 영속되지 않아** armed-but-denied
후보의 사후 결과(거절 안 했으면 어땠을까)를 추적할 수 없다(검열 사각). scan-time reject 는 reject_tracker
가 이미 추적하지만 entry-time deny 는 공백이었다.

이 모듈은 그 공백만 메운다 — 순수 record 스키마 + fail-soft jsonl append sink. 원장은 mode 파티션
log_dir(order=data/ledger/<mode>·shadow=counterfactual — risk_score.jsonl·reconcile 형제)에 일단위
파티션으로 쌓인다(``append_dated_jsonl``). **fail-soft 불변식**: 기록 실패(디스크 오류 등)는 진입 평가를
절대 차단하지 않는다. 대신 별도 health sidecar에 단조 총계와 최근 표본을 best-effort 영속해 누락을
정상 표본으로 오인하지 않게 한다. trade-inert(측정 substrate) — 발주/체결/realized 경로 무접촉.

내구성 경계: deny JSONL과 health sidecar는 같은 partition filesystem이다. 일시 장애는 메모리 pending을
다음 record에서 재시도하지만, 둘 다 지속적으로 쓰지 못한 채 프로세스가 종료되면 그 pending 자체를
물리적으로 보존할 매체가 없다. 따라서 sidecar 부재/손상은 TRACKED/0으로 간주하지 않고 UNKNOWN으로
승격 차단한다. 호스트 외부 이중화는 이 로컬 sink의 책임 범위가 아니다.

forward 연계(reject_tracker.forward 처럼 거절 후보의 사후 outcome 을 페어링)는 후속 슬라이스 — 이 원장은
영속까지만 소유한다(reject_tracker 는 scan-time 후보를 다루고 이 원장은 entry-time 결정이라 키/축이 달라
무리한 이원화를 피한다·판단 보고).
"""
from __future__ import annotations

import json
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path
from threading import RLock
from typing import Any

from stockbot.shared.paths import entry_deny_log_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.file_lock import try_lock_exclusive
from stockbot.shared.utils.log_partition import append_dated_jsonl, dated_partition_path
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

SCHEMA_VERSION = "entry_deny.v1"
HEALTH_SCHEMA_VERSION = "entry_deny_health.v1"
_HEALTH_FILENAME = "entry_deny_health.json"
_RECENT_FAILURE_LIMIT = 200

# armed-but-denied 진입 결정의 액션(진입 게이트가 거절한 두 경로만). ENTER_*/WATCH_TRIGGER/QUEUE_PULLBACK
# 은 deny 가 아니다(전자=진입·후자=대기 상태) → 이 원장은 BLOCK/REJECT 만 소비한다.
DENY_ACTIONS = ("BLOCK", "REJECT")

# ── stage 축(``features["stage"]``·W3-T4a 이후) ────────────────────────────────────────────
# 이 원장에는 성격이 다른 세 갈래가 섞여 들어온다. 이름 없이 섞으면 소비자가 "진입 게이트 거절 N건"
# 으로 합산해 버리므로(실제로 그랬다 — ``full_chain_replay`` 의 reason 합산) stage 를 스키마의 1급
# 좌표로 못박고, 판독은 :func:`deny_stage` / :func:`filter_deny_stage` 로만 한다.
#   · ``entry_gate``     = 진입 게이트(EntryDecision BLOCK/REJECT)가 armed 후보를 거절 — 원장의 원래 축.
#                          stage 키가 없는 **구 행**도 전부 이것이다(하위호환 기본값).
#   · ``retest_confirm`` = C1c 리테스트 홀드 확증 보류(분봉 무결성 결손). armed(RETEST_ARMED) 이지만
#                          "거절"이 아니라 **확증 보류**다 — 전이 0.
#   · ``rescue_stop``    = scenario-less 후보의 장중 스톱 재산출 rescue 를 결손으로 건너뜀. 이 행은
#                          **armed 가 아니다**(진입 좌표 자체가 없어 rescue 중이던 후보).
DENY_STAGE_ENTRY_GATE = "entry_gate"
DENY_STAGE_RETEST_CONFIRM = "retest_confirm"
DENY_STAGE_RESCUE_STOP = "rescue_stop"
DENY_STAGES = (DENY_STAGE_ENTRY_GATE, DENY_STAGE_RETEST_CONFIRM, DENY_STAGE_RESCUE_STOP)


@dataclass(frozen=True)
class EntryDenyRecord:
    """진입 게이트가 would_trigger 후보를 거절한 1건(순수·trade-inert).

    ``source`` = "order"(라이브 EntryDecision) | "shadow"(반사실 ShadowBook). ``action`` ∈ DENY_ACTIONS.
    ``hard_block`` = BLOCK 의 HardBlockCode value(REJECT 는 None). ``playbook``/``situation`` = 결정 시점
    primary playbook + 그 전략 성격축(resolve_strategy SSOT·미등록=None honest).
    ``features`` = 최소 스냅샷(risk_score·activation_state·conviction_grade·regime_state 등 — 결정 시점
    가용값만·honest blank). ``features["stage"]`` ∈ :data:`DENY_STAGES` 로 갈래를 구분한다(미기입 = 구 행
    = ``entry_gate``) — 판독은 :func:`deny_stage`/:func:`filter_deny_stage` 경유.

    ``would_trigger`` = **이 틱에 실제로 격발(진입 조건 정렬)됐을 후보인가**. 갈래별 계약:
      · ``entry_gate``     — armed 후보만 원장에 오르므로 항상 True(원장 취지 = armed-but-denied).
      · ``retest_confirm`` — armed(RETEST_ARMED) 이지만 격발 여부는 **판정해서** 싣는다. 근사 폴백을
        썼다면 확증됐을 틱만 True 다(W3-T4a·A2). 구판은 이 자리에 무조건 True 를 실어, 되돌림이 오지도
        않은 틱까지 "격발할 뻔했다"로 기록했다(5초 틱 기준 심볼당 하루 최대 ~4.7k 행).
      · ``rescue_stop``    — armed 가 아니므로 **항상 False**(격발 판정 자체가 성립하지 않는다).
    즉 이 필드를 "항상 True"로 읽어도 되는 것은 ``entry_gate`` stage 뿐이다."""

    at_utc: str
    trading_date: str
    symbol: str
    source: str
    action: str
    reason: str
    hard_block: str | None
    playbook: str | None
    situation: str | None
    would_trigger: bool
    features: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": SCHEMA_VERSION,
            "at_utc": self.at_utc,
            "trading_date": self.trading_date,
            "symbol": self.symbol,
            "source": self.source,
            "action": self.action,
            "reason": self.reason,
            "hard_block": self.hard_block,
            "playbook": self.playbook,
            "situation": self.situation,
            "would_trigger": self.would_trigger,
            "features": dict(self.features),
        }


@dataclass(frozen=True)
class DenyLedgerHealth:
    """별도 매체에 남기는 deny 원장 write 건강상태.

    ``write_failure_total`` 은 재시작을 넘어 단조 증가하고 ``recent_failures`` 는 진단 표본만 제한한다.
    기록 실패가 한 번이라도 있으면 해당 기간 표본 보존성을 증명할 수 없으므로 BROKEN을 유지한다.
    """

    tracking_status: str
    write_failure_total: int
    recent_failures: tuple[dict[str, Any], ...] = ()

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": HEALTH_SCHEMA_VERSION,
            "tracking_status": self.tracking_status,
            "write_failure_total": self.write_failure_total,
            "recent_failures": [dict(row) for row in self.recent_failures],
        }

    def integrity_counts(self) -> dict[str, int]:
        """promotion 무결성 mapping에 충돌 없이 합칠 수 있는 안정 키."""
        return {"deny_write_failure_total": self.write_failure_total}


# ── A2 dedup 상태: 파티션 파일 → 그 날짜에 이미 기록된 (trading_date, symbol, reason, source) ──
# 프로세스 스코프인 이유: 호출부(observe pass)가 pass 마다 ``DenyLedger`` 를 새로 만든다. 인스턴스에
# 두면 pass 마다 파일 전량 재스캔이 필요해 5초 틱에서 하루 수천 번 read 가 된다. 파티션 2개(오늘·전일)
# 만 유지해 장기 상주에서도 무한 성장하지 않는다.
_ONCE_KEYS: dict[Path, set[tuple[str, str, str, str]]] = {}
_ONCE_LOCK = RLock()
_ONCE_PARTITION_LIMIT = 2


def _once_keys_for(path: Path) -> set[tuple[str, str, str, str]]:
    """파티션의 dedup 키 집합(최초 1회만 디스크에서 승계·이후 메모리). ``_ONCE_LOCK`` 안에서 호출."""
    cached = _ONCE_KEYS.get(path)
    if cached is not None:
        return cached
    seen: set[tuple[str, str, str, str]] = set()
    try:
        with path.open(encoding="utf-8") as fh:
            for raw in fh:
                line = raw.strip()
                if not line:
                    continue
                try:
                    row = json.loads(line)
                except ValueError:
                    continue  # 부분 write 한 줄이 승계 전체를 막지 않는다
                if not isinstance(row, dict):
                    continue
                seen.add((
                    str(row.get("trading_date", "")),
                    str(row.get("symbol", "")),
                    str(row.get("reason", "")),
                    str(row.get("source", "")),
                ))
    except FileNotFoundError:
        pass
    except OSError as exc:  # 승계 불가 = 중복 억제만 약해진다(기록은 계속·fail-soft)
        log.warning(
            "entry_deny_once_seed_failed",
            extra={"path": str(path), "error_type": type(exc).__name__},
        )
    _ONCE_KEYS[path] = seen
    if len(_ONCE_KEYS) > _ONCE_PARTITION_LIMIT:
        for stale in sorted(_ONCE_KEYS)[:-_ONCE_PARTITION_LIMIT]:
            _ONCE_KEYS.pop(stale, None)
    return seen


def _health_path(base_dir: str | Path) -> Path:
    return Path(base_dir) / _HEALTH_FILENAME


def _health_lock_path(base_dir: str | Path) -> Path:
    return Path(base_dir) / f"{_HEALTH_FILENAME}.lock"


def read_deny_ledger_health(base_dir: str | Path) -> DenyLedgerHealth:
    """health sidecar를 보수적으로 읽는다. 부재·손상은 실패 0으로 날조하지 않고 UNKNOWN이다."""
    raw = read_json_state(_health_path(base_dir))
    if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
        return DenyLedgerHealth("UNKNOWN", 0)
    total = raw.get("write_failure_total")
    samples = raw.get("recent_failures")
    status = raw.get("tracking_status")
    if (
        raw.get("schema_version") != HEALTH_SCHEMA_VERSION
        or status not in ("TRACKED", "BROKEN")
        or not isinstance(total, int)
        or isinstance(total, bool)
        or total < 0
        or not isinstance(samples, list)
        or any(not isinstance(row, dict) for row in samples)
    ):
        return DenyLedgerHealth("UNKNOWN", 0)
    # 손상/구버전이 total을 최근 표본보다 작게 만들더라도 과소계상하지 않는다.
    effective_total = max(total, len(samples))
    effective_status = "BROKEN" if effective_total > 0 else status
    return DenyLedgerHealth(
        effective_status,
        effective_total,
        tuple(dict(row) for row in samples[-_RECENT_FAILURE_LIMIT:]),
    )


def parse_deny_record(d: Mapping[str, Any]) -> EntryDenyRecord:
    """to_dict round-trip 역함수(테스트·소비자용). 누락 필드는 honest 기본(None/빈dict)으로."""
    return EntryDenyRecord(
        at_utc=str(d["at_utc"]),
        trading_date=str(d.get("trading_date", "")),
        symbol=str(d["symbol"]),
        source=str(d["source"]),
        action=str(d["action"]),
        reason=str(d.get("reason", "")),
        hard_block=(str(d["hard_block"]) if d.get("hard_block") is not None else None),
        playbook=(str(d["playbook"]) if d.get("playbook") is not None else None),
        situation=(str(d["situation"]) if d.get("situation") is not None else None),
        would_trigger=bool(d.get("would_trigger", False)),
        features=dict(d.get("features") or {}),
    )


def deny_stage(row: Mapping[str, Any] | EntryDenyRecord) -> str:
    """행/레코드의 stage 좌표. ``features["stage"]`` 미기입(구 행) = ``entry_gate``(하위호환).

    dict(원장 jsonl 한 줄)와 :class:`EntryDenyRecord` 를 모두 받는다 — 소비자가 파싱 전/후 어느 쪽이든
    같은 축으로 세도록."""
    feats = row.features if isinstance(row, EntryDenyRecord) else (row.get("features") or {})
    stage = feats.get("stage") if isinstance(feats, Mapping) else None
    return str(stage) if stage else DENY_STAGE_ENTRY_GATE


def filter_deny_stage(
    rows: Iterable[Mapping[str, Any] | EntryDenyRecord],
    *,
    stage: str | None = DENY_STAGE_ENTRY_GATE,
) -> list[Any]:
    """stage 로 원장 행을 거른다. **기본 = ``entry_gate`` 만**(성격이 다른 갈래의 한 수 합산 금지).

    ``stage=None`` = 전부(갈래별로 따로 셀 때). 소비자가 자기 자리에서 문자열 리터럴로 거르지 않도록
    이 함수 하나만 쓴다 — 새 stage 가 생겨도 기본 집계가 조용히 오염되지 않는다."""
    if stage is None:
        return list(rows)
    return [row for row in rows if deny_stage(row) == stage]


class DenyLedger:
    """entry-deny 원장 fail-soft sink — 파티션 log_dir 아래 일단위 jsonl append.

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order=data/ledger/<mode>·shadow=counterfactual). record
    실패는 삼키되 health에 계측(진입 평가 절대 무차단·원칙 D). at_utc 미기입 시 write 시점 stamp."""

    def __init__(self, base_dir: str | Path) -> None:
        self._base_dir = Path(base_dir)
        self._base_log = entry_deny_log_path(base_dir)
        self._health = read_deny_ledger_health(base_dir)
        self._mutex = RLock()
        self._pending_failure_total = 0
        self._pending_failure_samples: list[dict[str, Any]] = []
        try:
            health_missing = not _health_path(base_dir).exists()
        except OSError:
            health_missing = False
        if self._health.tracking_status == "UNKNOWN" and health_missing:
            self._health = DenyLedgerHealth("TRACKED", 0)
            if not self._persist_health():
                self._health = DenyLedgerHealth("UNKNOWN", 0)

    def health(self) -> DenyLedgerHealth:
        """현재 프로세스가 아는 건강상태의 방어적 복사(호출자가 최근 표본을 변조할 수 없음)."""
        with self._mutex:
            return DenyLedgerHealth(
                self._health.tracking_status,
                self._health.write_failure_total,
                tuple(dict(row) for row in self._health.recent_failures),
            )

    def _persist_health(self) -> bool:
        """초기 TRACKED/0 기준선 생성. 기존 정상/손상 파일은 절대 stale 값으로 덮지 않는다."""
        try:
            lock_path = _health_lock_path(self._base_dir)
            lock_path.parent.mkdir(parents=True, exist_ok=True)
            with lock_path.open("a", encoding="utf-8") as lock_file:
                try_lock_exclusive(lock_file, nonblocking=False)
                disk = read_deny_ledger_health(self._base_dir)
                if disk.tracking_status in ("TRACKED", "BROKEN"):
                    self._health = disk
                    return True
                if _health_path(self._base_dir).exists():
                    return False  # 손상 sidecar 보존(과거 실패 세탁 금지)
                write_json(_health_path(self._base_dir), self._health.to_dict())
            return True
        except Exception as exc:  # health 매체까지 실패해도 진입 흐름은 fail-soft
            log.critical(
                "entry_deny_health_write_failed",
                extra={"error_type": type(exc).__name__},
            )
            return False

    def _flush_pending_health(self) -> bool:
        """미저장 실패 delta를 lock 안에서 최신 disk total에 더한다(read-modify-write 유실 차단)."""
        if self._pending_failure_total <= 0:
            return True
        try:
            lock_path = _health_lock_path(self._base_dir)
            lock_path.parent.mkdir(parents=True, exist_ok=True)
            with lock_path.open("a", encoding="utf-8") as lock_file:
                try_lock_exclusive(lock_file, nonblocking=False)
                disk = read_deny_ledger_health(self._base_dir)
                health_path = _health_path(self._base_dir)
                if disk.tracking_status not in ("TRACKED", "BROKEN"):
                    if health_path.exists():
                        return False  # 손상 원본을 정상처럼 덮지 않음; pending은 메모리에 유지
                    disk = DenyLedgerHealth("TRACKED", 0)
                recent = (
                    *disk.recent_failures,
                    *self._pending_failure_samples,
                )[-_RECENT_FAILURE_LIMIT:]
                merged = DenyLedgerHealth(
                    "BROKEN",
                    disk.write_failure_total + self._pending_failure_total,
                    tuple(recent),
                )
                write_json(health_path, merged.to_dict())
                self._health = merged
                self._pending_failure_total = 0
                self._pending_failure_samples.clear()
            return True
        except Exception as exc:  # append 경로 보호; 다음 record에서 같은 delta 재시도
            log.critical(
                "entry_deny_health_write_failed",
                extra={"error_type": type(exc).__name__},
            )
            return False

    def record(self, rec: EntryDenyRecord) -> None:
        # 동일 인스턴스 thread는 pending mutation→disk merge→clear 전체를 직렬화한다. fcntl은 별도
        # 인스턴스/프로세스 RMW만 담당하므로 두 잠금 계층이 모두 필요하다.
        with self._mutex:
            self._record_locked(rec)

    def record_once_per_day(self, rec: EntryDenyRecord) -> bool:
        """``(trading_date, symbol, reason, source)`` 당 **1행만** 남긴다 — 기록 True / 억제 False.

        왜 필요한가(A2): 매 틱 재평가되는 보류 사유(분봉 무결성 결손 등)를 그대로 append 하면 상태가
        하나도 안 바뀐 채 같은 행이 5초마다 쌓인다(정규장 6.5h = 심볼당 최대 ~4.7k 행). 원장이 커지는
        것보다 나쁜 것은 **집계 왜곡**이다 — "사유별 거절 건수"가 실제 사건 수가 아니라 결손 지속시간을
        세게 된다. 진입 게이트 결정(:meth:`record`)은 틱마다 실제로 새로 내려진 판단이라 dedup 대상이
        아니다(그래서 기본 경로는 그대로 두고 이 메서드를 opt-in 으로 둔다).

        중복 판정 스코프 = **프로세스 메모리 + 그 날짜 파티션 파일**. 파일을 스탬프로 쓰기 때문에
        ①같은 프로세스에서 sink 인스턴스가 새로 생겨도(호출부가 pass 마다 만든다) ②재시작 뒤에도
        승계된다. 별도 스탬프 매체를 만들지 않는 이유 = 원장 자신이 그 사실의 1차 출처다. seeding
        실패(손상 줄·IO)는 fail-soft — 중복 억제를 포기하고 기록하는 쪽(정보 보존)으로 간다.
        """
        path = dated_partition_path(self._base_log, rec.at_utc)
        key = (rec.trading_date, rec.symbol, rec.reason, rec.source)
        with self._mutex:
            with _ONCE_LOCK:
                seen = _once_keys_for(path)
                if key in seen:
                    return False
                seen.add(key)
            self._record_locked(rec)
        return True

    def _record_locked(self, rec: EntryDenyRecord) -> None:
        try:
            append_dated_jsonl(self._base_log, rec.to_dict())
            # 이전 health write만 일시 실패했다면 정상 append 시점에도 delta를 재시도한다.
            self._flush_pending_health()
        except Exception as exc:  # fail-soft: 원장 write 실패가 진입 평가/집행을 절대 막지 않는다
            sample = {
                "at_utc": utc_now_iso(),
                "symbol": rec.symbol,
                "source": rec.source,
                "action": rec.action,
                "reason": rec.reason,
                "error_type": type(exc).__name__,
                "error": repr(exc)[:300],
            }
            self._pending_failure_total += 1
            self._pending_failure_samples.append(sample)
            del self._pending_failure_samples[:-_RECENT_FAILURE_LIMIT]
            recent = (*self._health.recent_failures, sample)[-_RECENT_FAILURE_LIMIT:]
            self._health = DenyLedgerHealth(
                "BROKEN", self._health.write_failure_total + 1, tuple(recent)
            )
            self._flush_pending_health()
            log.warning(
                "entry_deny_write_failed",
                extra={"symbol": rec.symbol, "error_type": type(exc).__name__},
            )


def build_deny_record(
    *,
    symbol: str,
    trading_date: str,
    source: str,
    action: str,
    reason: str,
    hard_block: str | None = None,
    playbook: str | None = None,
    situation: str | None = None,
    would_trigger: bool = True,
    features: Mapping[str, Any] | None = None,
    at_utc: str | None = None,
) -> EntryDenyRecord:
    """caller 편의 팩토리 — features 의 None 값은 제거(honest blank·저널 노이즈 최소)."""
    feats = {k: v for k, v in (features or {}).items() if v is not None}
    return EntryDenyRecord(
        at_utc=at_utc or utc_now_iso(),
        trading_date=trading_date,
        symbol=symbol,
        source=source,
        action=action,
        reason=reason,
        hard_block=hard_block,
        playbook=playbook,
        situation=situation,
        would_trigger=would_trigger,
        features=feats,
    )


__all__ = [
    "DENY_ACTIONS",
    "DENY_STAGES",
    "DENY_STAGE_ENTRY_GATE",
    "DENY_STAGE_RESCUE_STOP",
    "DENY_STAGE_RETEST_CONFIRM",
    "HEALTH_SCHEMA_VERSION",
    "SCHEMA_VERSION",
    "DenyLedger",
    "DenyLedgerHealth",
    "EntryDenyRecord",
    "build_deny_record",
    "deny_stage",
    "filter_deny_stage",
    "parse_deny_record",
    "read_deny_ledger_health",
]
