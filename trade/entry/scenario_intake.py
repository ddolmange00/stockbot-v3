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


# honest-skip 사유 라벨(F2 관측 등재 — 큐 미적재 후보의 빈도·기회비용 측정용). 각 사유 = 진입 자격
# 정책의 한 분기(원칙 H 분기표). scenario-less 후보는 큐 미적재 = 진입 대상 제외(export 파일엔 잔존).
SKIP_NO_PRIMARY_PLAYBOOK = "no_primary_playbook"        # allowed_playbooks 부재 → primary 없음
SKIP_UNREGISTERED_PLAYBOOK = "unregistered_playbook"    # primary 가 watcher 등록 전략에 없음(archetype 미상)
SKIP_NO_ENTRY_OR_STOP = "no_entry_or_stop_coords"       # scenario_entry/stop 부재·비유한·≤0
SKIP_DEGENERATE_GEOMETRY = "degenerate_geometry"        # 좌표 geometry 위반(stop>=entry1 등)


def _convert(
    item: CandidateItem, *, scan_profile: str | None, trading_date: str | None
) -> tuple[ScenarioRecord | None, str | None]:
    """후보 1건 변환 → (record, skip_reason). 성공 = (record, None), skip = (None, reason)."""
    primary = select_primary_playbook(item.allowed_playbooks, style=item.style)
    if primary is None:
        return None, SKIP_NO_PRIMARY_PLAYBOOK
    archetype = _PLAYBOOK_ARCHETYPE.get(primary)
    if archetype is None:
        return None, SKIP_UNREGISTERED_PLAYBOOK  # 미등록 playbook → archetype 미상
    entry1 = item.scenario_entry
    stop = item.scenario_stop
    if not _finite_pos(entry1) or not _finite_pos(stop):
        return None, SKIP_NO_ENTRY_OR_STOP  # 진입/손절 좌표 부재 → 시나리오 없음
    entry2 = (
        item.ladder_leg2
        if _finite_pos(item.ladder_leg2) and stop < item.ladder_leg2 < entry1
        else None
    )
    target = item.scenario_target if _finite_pos(item.scenario_target) else None
    style = item.style if item.style in STYLES else None
    try:
        rec = ScenarioRecord(
            symbol=item.symbol,
            playbook=primary,
            archetype=archetype,
            entry1=float(entry1),
            stop=float(stop),
            candidate_view=item,  # F1: opaque 임베드(재파생 0·게이트 충실도 100%)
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
        return None, SKIP_DEGENERATE_GEOMETRY
    return rec, None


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
    후보 스냅샷 전체를 ``candidate_view`` 로 임베드(F1) — 트레이더 tick 이 이 뷰로 진입 평가한다.
    """
    rec, _reason = _convert(item, scan_profile=scan_profile, trading_date=trading_date)
    return rec


def scenarios_from_candidates(
    items: Sequence[CandidateItem],
    *,
    scan_profile: str | None = None,
    trading_date: str | None = None,
) -> list[ScenarioRecord]:
    """상위 후보 목록을 시나리오 좌표로 변환(순수·주문 0). 변환 불가 후보는 생략(honest-skip).

    F2 관측 등재: skip 된 후보 수·사유별 카운트를 구조화 로그로 스탬프(scenario-less 후보 = 큐 미적재 =
    진입 대상 제외의 빈도·기회비용 실측용). skip 은 export 파일에는 무영향(후보 표시·감시는 잔존)."""
    out: list[ScenarioRecord] = []
    skipped: dict[str, int] = {}
    for item in items:
        rec, reason = _convert(item, scan_profile=scan_profile, trading_date=trading_date)
        if rec is not None:
            out.append(rec)
        elif reason is not None:
            skipped[reason] = skipped.get(reason, 0) + 1
    if skipped:
        log.info(
            "scenario_intake_skipped",
            extra={
                "converted": len(out),
                "skipped_total": sum(skipped.values()),
                "skipped_by_reason": skipped,
                "candidates": len(items),
            },
        )
    return out


__all__ = ["candidate_to_scenario", "scenarios_from_candidates"]
