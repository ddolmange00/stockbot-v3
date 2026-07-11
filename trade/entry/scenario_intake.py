"""Candidate → 시나리오 큐 좌표 변환 (S4-6b ④-1, order-path 인접·순수).

스캔이 파일에 기록한 상위 :class:`CandidateItem` 을 시나리오 큐 좌표(:class:`ScenarioRecord`)로
변환한다. **매수 신호 아님(R4)**: 좌표는 진입을 *노릴* 계획일 뿐이며, 이 모듈도 큐도 주문을 내지
않는다(발주 유일 지점 = execute 층·scenario_queue 도크스트링 참조).

honest-None 규율(원칙 A/G)
==========================
진입 좌표가 불충분/손상이면 그 후보는 시나리오를 만들지 않고 조용히 건너뛴다(스캔 export 를 abort
하지 않는다·trade-inert). 건너뛰는 경우(원칙 H 분기표):

- allowed_playbooks 부재 → primary playbook 없음 → archetype 미상 → skip.
- primary 가 등록 전략(watcher 스펙)에 없음 → archetype 미상 → skip.
- ``scenario_entry`` / ``scenario_stop`` 부재·비유한·≤0 → 진입/손절 좌표 없음 → skip.
- 좌표 geometry 위반(stop >= entry1 등) → :class:`ScenarioRecordError` → skip(로그).

archetype 매핑은 watcher 와 **단일 SSOT**(``derive_watcher_spec`` — strategy_spec) 를 공유한다
(재구현 금지). style/scan_strategy/entry_strategy/gap_reason/invalidation 은 후보의 값 그대로 승계.
"""
from __future__ import annotations

from collections.abc import Sequence
from typing import Any

from trade.entry.scenario_queue import ScenarioRecord, ScenarioRecordError
from trade.entry.watch.models import Archetype
from trade.shared.contracts.candidate_schema import STYLES, CandidateItem
from trade.shared.utils.logging import get_logger
from trade.strategy.strategy_spec import derive_watcher_spec, select_primary_playbook

log = get_logger(__name__)

# playbook → Archetype. watcher._PLAYBOOK_SPEC 와 동일 파생 소스(derive_watcher_spec) — 드리프트 0.
# archetype 은 uppercase 라벨(BREAKOUT/RECLAIM/PULLBACK) → enum name 인덱싱(watcher 와 동형).
_PLAYBOOK_ARCHETYPE: dict[str, Archetype] = {
    pb: Archetype[arch] for pb, (arch, _chain) in derive_watcher_spec().items()
}


def _finite_pos(v: Any) -> bool:
    """유한·양수(>0)인가. None/NaN/inf/음수/bool = False."""
    if not isinstance(v, (int, float)) or isinstance(v, bool):
        return False
    f = float(v)
    return f == f and f not in (float("inf"), float("-inf")) and f > 0.0


def candidate_to_scenario(
    item: CandidateItem,
    *,
    scan_profile: str | None = None,
    trading_date: str | None = None,
) -> ScenarioRecord | None:
    """상위 후보 1건을 시나리오 큐 좌표로 변환(주문 0·R4). 좌표 불충분/손상 = ``None``(honest-skip).

    수명 필드(scenario_id/created_at/expires_at/state)는 부여하지 않는다 — ``enqueue`` 가 채운다.
    entry1 = ``scenario_entry``(스캐너 단일 앵커), entry2 = ``ladder_leg2``(깊은 사다리 leg)를
    ``stop < leg2 < entry1`` 일 때만 채택(아니면 단일 leg). trading_date/scan_profile 은 provenance.
    """
    primary = select_primary_playbook(item.allowed_playbooks, style=item.style)
    if primary is None:
        return None
    archetype = _PLAYBOOK_ARCHETYPE.get(primary)
    if archetype is None:
        return None  # 미등록 playbook → archetype 미상(honest-skip)
    entry1 = item.scenario_entry
    stop = item.scenario_stop
    if not _finite_pos(entry1) or not _finite_pos(stop):
        return None  # 진입/손절 좌표 부재 → 시나리오 없음
    entry2 = (
        item.ladder_leg2
        if _finite_pos(item.ladder_leg2) and stop < item.ladder_leg2 < entry1
        else None
    )
    target = item.scenario_target if _finite_pos(item.scenario_target) else None
    style = item.style if item.style in STYLES else None
    try:
        return ScenarioRecord(
            symbol=item.symbol,
            playbook=primary,
            archetype=archetype,
            entry1=float(entry1),
            stop=float(stop),
            entry2=None if entry2 is None else float(entry2),
            target=None if target is None else float(target),
            scan_strategy=item.scan_strategy,
            entry_strategy=item.entry_strategy,
            style=style,
            scenario_gap_reason=item.scenario_gap_reason,
            scan_profile=scan_profile,
            trading_date=trading_date,
            invalidation=tuple(str(x) for x in item.invalidation),
        )
    except ScenarioRecordError as exc:
        # degenerate geometry(stop>=entry1 등) — 스캔 abort 금지, 그 후보만 skip.
        log.debug(
            "candidate_scenario_skip_degenerate",
            extra={"symbol": item.symbol, "reason": str(exc)[:160]},
        )
        return None


def scenarios_from_candidates(
    items: Sequence[CandidateItem],
    *,
    scan_profile: str | None = None,
    trading_date: str | None = None,
) -> list[ScenarioRecord]:
    """상위 후보 목록을 시나리오 좌표로 변환(순수·주문 0). 변환 불가 후보는 생략(honest-skip)."""
    out: list[ScenarioRecord] = []
    for item in items:
        rec = candidate_to_scenario(
            item, scan_profile=scan_profile, trading_date=trading_date
        )
        if rec is not None:
            out.append(rec)
    return out


__all__ = ["candidate_to_scenario", "scenarios_from_candidates"]
