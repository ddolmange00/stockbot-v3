"""W5-L2 entry-deny 원장 — armed-but-denied 진입 결정(EntryAction.BLOCK/REJECT)의 durable 영속.

W5 검수 finding: 진입 게이트가 would_trigger 후보를 BLOCK(RiskEngine hard_block)·REJECT(activation
미충족·not sizable·stop_not_below_entry)로 거절해도 그 사실이 **어디에도 영속되지 않아** armed-but-denied
후보의 사후 결과(거절 안 했으면 어땠을까)를 추적할 수 없다(검열 사각). scan-time reject 는 reject_tracker
가 이미 추적하지만 entry-time deny 는 공백이었다.

이 모듈은 그 공백만 메운다 — 순수 record 스키마 + fail-soft jsonl append sink. 원장은 mode 파티션
log_dir(order=data/ledger/<mode>·shadow=counterfactual — risk_score.jsonl·reconcile 형제)에 일단위
파티션으로 쌓인다(``append_dated_jsonl``). **fail-soft 불변식**: 기록 실패(디스크 오류 등)는 진입 평가를
절대 차단하지 않는다(로그만·원칙 D). trade-inert(측정 substrate) — 발주/체결/realized 경로 무접촉.

forward 연계(reject_tracker.forward 처럼 거절 후보의 사후 outcome 을 페어링)는 후속 슬라이스 — 이 원장은
영속까지만 소유한다(reject_tracker 는 scan-time 후보를 다루고 이 원장은 entry-time 결정이라 키/축이 달라
무리한 이원화를 피한다·판단 보고).
"""
from __future__ import annotations

from collections.abc import Mapping
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from trade.shared.paths import entry_deny_log_path
from trade.shared.utils.log_partition import append_dated_jsonl
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

SCHEMA_VERSION = "entry_deny.v1"

# armed-but-denied 진입 결정의 액션(진입 게이트가 거절한 두 경로만). ENTER_*/WATCH_TRIGGER/QUEUE_PULLBACK
# 은 deny 가 아니다(전자=진입·후자=대기 상태) → 이 원장은 BLOCK/REJECT 만 소비한다.
DENY_ACTIONS = ("BLOCK", "REJECT")


@dataclass(frozen=True)
class EntryDenyRecord:
    """진입 게이트가 would_trigger 후보를 거절한 1건(순수·trade-inert).

    ``source`` = "order"(라이브 EntryDecision) | "shadow"(반사실 ShadowBook). ``action`` ∈ DENY_ACTIONS.
    ``hard_block`` = BLOCK 의 HardBlockCode value(REJECT 는 None). ``playbook``/``situation`` = 결정 시점
    primary playbook + 그 전략 성격축(resolve_strategy SSOT·미등록=None honest). ``would_trigger`` = 이
    거절이 armed(진입조건 정렬) 후보에 대한 것인가(원장 취지 = armed-but-denied → 항상 True 로 실림).
    ``features`` = 최소 스냅샷(risk_score·activation_state·conviction_grade·regime_state 등 — 결정 시점
    가용값만·honest blank)."""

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


class DenyLedger:
    """entry-deny 원장 fail-soft sink — 파티션 log_dir 아래 일단위 jsonl append.

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order=data/ledger/<mode>·shadow=counterfactual). record
    실패는 삼키고 로그만(진입 평가 절대 무차단·원칙 D). at_utc 미기입 시 write 시점 stamp."""

    def __init__(self, base_dir: str | Path) -> None:
        self._base_log = entry_deny_log_path(base_dir)

    def record(self, rec: EntryDenyRecord) -> None:
        try:
            append_dated_jsonl(self._base_log, rec.to_dict())
        except Exception as exc:  # fail-soft: 원장 write 실패가 진입 평가/집행을 절대 막지 않는다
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
    "SCHEMA_VERSION",
    "DenyLedger",
    "EntryDenyRecord",
    "build_deny_record",
    "parse_deny_record",
]
