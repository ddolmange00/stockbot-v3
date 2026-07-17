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
from pathlib import Path
from typing import Any

from trade.entry.entry_band import point_band, size_bands_worst_case_1r
from trade.entry.scenario_queue import ScenarioRecord, ScenarioRecordError
from trade.entry.watch.models import Archetype
from trade.shared.contracts.candidate_schema import STYLES, CandidateItem
from trade.shared.paths import intake_summary_path
from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.kr_tick import round_to_kr_tick
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import utc_now_iso
from trade.strategy.scenario_template import LEG2_OFF, resolve_scenario_template
from trade.strategy.strategy_spec import derive_watcher_spec, select_primary_playbook
from trade.strategy.trade_plan import resolve_leg2

log = get_logger(__name__)

# W6-S4: 전환 요약 durable JSON 스키마 마커(surface_export._read_intake_summary 가 검증). 형상 변경 시 bump.
SCENARIO_INTAKE_SUMMARY_SCHEMA = "scenario_intake_summary.v1"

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


# 2차 진입 배치 프랙션(휩쏘 방지·동적): 구조적 leg2 가 유효 range (stop, entry1) 밖일 때, 그 range 를
# 이 비율만큼 아래로 내려 2차를 놓는다 — 전략별 [entry1, stop] 폭에 **비례**(정적 ATR 박기 아님).
# 상단(1차)↔손절(전략 무효화) 사이 안쪽 = 얕은 되돌림엔 안 걸리고(휩쏘 방지) 손절 위(구조 안).
# 이론 prior — shadow 로 보정(§G, 하드코딩 단정 아님).
_LEG2_RANGE_FRAC = 0.5


def _resolve_entry2(
    entry1: float,
    stop: float,
    ladder_leg2: Any,
    *,
    range_frac: float = _LEG2_RANGE_FRAC,
) -> tuple[float, str] | None:
    """2차 진입가 + 채택 소스를 유효 range (stop, entry1) **안에서** 결정(항상 range 내·honest-None).

    W2-S3(A-1): 산출 로직을 :func:`trade.strategy.trade_plan.resolve_leg2` 단일 resolver 로 통합한다
    (place_dynamic_ladder 와 동일 precedence·§7-8③ data-source fork 해소). intake 경로는 ``structure``
    (구조적 ``ladder_leg2``)와 ``range_frac`` 두 소스만 공급(atr_floor/retrace_band 부재) — 따라서
    실효 precedence 는 **구조-in-range > range_frac-in-range** 로 종전과 byte-identical:

    ① 구조적 ``ladder_leg2`` 가 (stop, entry1) 안 → 그대로 채택(source=``structure``; 돌파 등 종전 정상
       경로 byte-identical).
    ② 밖(너무 깊어 stop 아래 / 얕아 entry1 위)이거나 부재 → range 를 ``range_frac`` 으로 동적 분할해
       상단↔손절 **사이**에 배치(source=``range_frac``). 눌림/리버설처럼 구조 2차가 손절 아래로 밀려
       종전 드롭되던 셋업도 유효 구간 내 2차를 갖는다(대표님 2026-07-15: 1차=상단·손절=전략 무효화·
       2차=그 사이 휩쏘 방지 깊이·동적).
    range 퇴화(entry1<=stop) 또는 라운딩 후 range 이탈 → None(honest).
    반환 = (entry2, source) 또는 None. ``range_frac`` = ScenarioTemplate.leg2_range_frac(ST3·깊이 prior)."""
    span = entry1 - stop
    if span <= 0.0:
        return None
    frac = range_frac if 0.0 < range_frac < 1.0 else _LEG2_RANGE_FRAC
    range_frac_px = float(round_to_kr_tick(entry1 - frac * span, "down"))
    return resolve_leg2(
        structure=ladder_leg2,
        range_frac_px=range_frac_px,
        lower=stop,
        upper=entry1,
    )


# honest-skip 사유 라벨(F2 관측 등재 — 큐 미적재 후보의 빈도·기회비용 측정용). 각 사유 = 진입 자격
# 정책의 한 분기(원칙 H 분기표). scenario-less 후보는 큐 미적재 = 진입 대상 제외(export 파일엔 잔존).
SKIP_NO_PRIMARY_PLAYBOOK = "no_primary_playbook"        # allowed_playbooks 부재 → primary 없음
SKIP_UNREGISTERED_PLAYBOOK = "unregistered_playbook"    # primary 가 watcher 등록 전략에 없음(archetype 미상)
SKIP_NO_ENTRY_OR_STOP = "no_entry_or_stop_coords"       # scenario_entry/stop 부재·비유한·≤0
SKIP_DEGENERATE_GEOMETRY = "degenerate_geometry"        # 좌표 geometry 위반(stop>=entry1 등)
SKIP_RISK_BUDGET_INFEASIBLE = "risk_budget_infeasible"  # EB-1: worst-case 1R 로 qty 전 leg 0
# W2-S2(2026-07-17): trade_plan._finish_plan 이 gross RR<1 후보에 스탬프한 rr_below_floor 를 큐 미적재로
# 소비. 좌표는 유효(entry/stop finite)하나 손익비가 뒤집힌 기하 결격이라 진입 대상에서 제외한다. skip
# 라벨 = gap_reason 라벨과 동일 문자열(candidate_schema.SCENARIO_GAP_REASONS 등재분).
SKIP_RR_BELOW_FLOOR = "rr_below_floor"                  # gross RR<1 기하 결격(좌표 유효·큐 미적재)
# W3-5(2026-07-17): approach_router 가 매물대 접근을 돌파·유지 양쪽 강한 증거(coinflip)로 판정하면
# thesis_classifier 가 scenario_gap_reason 을 evidence_conflict 로 스탬프 → 여기서 큐 미적재로 소비한다.
# 좌표는 유효(entry/stop finite)하나 접근 성격이 애매해 선별 deny(불나방 방지·§4.4). skip 라벨 = gap_reason
# 라벨과 동일 문자열(candidate_schema.SCENARIO_GAP_REASONS 등재분·rr_below_floor 선례 동형).
SKIP_EVIDENCE_CONFLICT = "evidence_conflict"            # W3-5: 접근 성격 coinflip 결격(좌표 유효·큐 미적재)


def _convert(
    item: CandidateItem,
    *,
    scan_profile: str | None,
    trading_date: str | None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
) -> tuple[ScenarioRecord | None, str | None, str | None, str | None]:
    """후보 1건 변환 → (record, skip_reason, primary_playbook, entry2_source).

    성공 = (record, None, primary, entry2_source), skip = (None, reason, primary|None, None). primary 는
    S4 관측용(playbook별 적재율) — resolve 실패(no_primary)면 None, 그 외엔 resolve 된 primary(미등록 포함).
    ``entry2_source`` (W2-S3·A-1 provenance) = entry2 를 채택한 소스(structure/range_frac) — entry2 부재
    (LEG2_OFF·resolver None)면 None. 채택 비율은 scenarios_from_candidates 가 summary 로 집계한다.

    EB-1: ``risk_budget_krw`` + ``account_equity`` 가 둘 다 주어지면 worst-case 1R 사이징을
    스탬프하고 전 leg qty=0 이면 skip. 미주입(기본 스캔) = band 점 구간만 스탬프·사이징은 집행 시.
    """
    primary = select_primary_playbook(item.allowed_playbooks, style=item.style)
    if primary is None:
        return None, SKIP_NO_PRIMARY_PLAYBOOK, None, None
    archetype = _PLAYBOOK_ARCHETYPE.get(primary)
    if archetype is None:
        return None, SKIP_UNREGISTERED_PLAYBOOK, primary, None  # 미등록 playbook → archetype 미상
    entry1 = item.scenario_entry
    stop = item.scenario_stop
    if not _finite_pos(entry1) or not _finite_pos(stop):
        return None, SKIP_NO_ENTRY_OR_STOP, primary, None  # 진입/손절 좌표 부재 → 시나리오 없음
    # W2-S2: gross RR<1 기하 결격(trade_plan._finish_plan 스탬프). 좌표는 유효하나 손익비가 뒤집혀 큐
    # 미적재(honest-skip·export 파일엔 잔존). 관측 집계로 검열 방지(deny 기록·skipped_by_reason).
    if item.scenario_gap_reason == SKIP_RR_BELOW_FLOOR:
        return None, SKIP_RR_BELOW_FLOOR, primary, None
    # W3-5: 접근 성격 coinflip(evidence_conflict) — 좌표 유효하나 돌파·유지 애매 → 큐 미적재(선별 deny·
    # honest-skip). 관측 집계(skipped_by_reason)로 검열 방지(deny 기록). rr_below_floor 선례 동형.
    if item.scenario_gap_reason == SKIP_EVIDENCE_CONFLICT:
        return None, SKIP_EVIDENCE_CONFLICT, primary, None
    # ST3: ScenarioTemplate.leg2_policy — IMMEDIATE(scalp/close-bet) 등은 2차 off.
    # 그 외 = 유효 range (stop, entry1) 안 배치(구조 leg2 우선·밖이면 템플릿 range_frac 동적).
    tmpl = resolve_scenario_template(
        scan_strategy=item.scan_strategy, primary_playbook=primary,
    )
    entry2_source: str | None = None
    if tmpl.leg2_policy == LEG2_OFF:
        entry2 = None
    else:
        resolved2 = _resolve_entry2(
            float(entry1), float(stop), item.ladder_leg2,
            range_frac=tmpl.leg2_range_frac,
        )
        if resolved2 is not None:
            entry2, entry2_source = resolved2
        else:
            entry2 = None
    target = item.scenario_target if _finite_pos(item.scenario_target) else None
    style = item.style if item.style in STYLES else None
    # EB-1 v1: 점 구간(best=worst). 넓은 band = EB-2 템플릿 band_atr_frac 후속.
    e1 = float(entry1)
    e2 = None if entry2 is None else float(entry2)
    plan_qty_leg1: int | None = None
    plan_qty_leg2: int | None = None
    plan_risk_krw: float | None = None
    if risk_budget_krw is not None and account_equity is not None:
        bands = [point_band(1, e1)]
        if e2 is not None:
            bands.append(point_band(2, e2))
        sized = size_bands_worst_case_1r(
            bands,
            plan_stop=float(stop),
            risk_budget_krw=float(risk_budget_krw),
            account_equity=float(account_equity),
            plan_id=f"intake-{item.symbol}",
            symbol=item.symbol,
        )
        if sized is None:
            return None, SKIP_RISK_BUDGET_INFEASIBLE, primary, None
        plan_qty_leg1 = sized.legs[0].qty
        if len(sized.legs) > 1:
            plan_qty_leg2 = sized.legs[1].qty
        plan_risk_krw = sized.total_risk_krw()
    try:
        rec = ScenarioRecord(
            symbol=item.symbol,
            playbook=primary,
            archetype=archetype,
            entry1=e1,
            stop=float(stop),
            candidate_view=item,  # F1: opaque 임베드(재파생 0·게이트 충실도 100%)
            entry2=e2,
            target=None if target is None else float(target),
            entry1_best=e1,  # 점 구간 명시(구파일 None 과 구분 가능·표시 안정)
            entry2_best=e2,
            plan_qty_leg1=plan_qty_leg1,
            plan_qty_leg2=plan_qty_leg2,
            plan_risk_krw=plan_risk_krw,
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
        return None, SKIP_DEGENERATE_GEOMETRY, primary, None
    return rec, None, primary, entry2_source


def candidate_to_scenario(
    item: CandidateItem,
    *,
    scan_profile: str | None = None,
    trading_date: str | None = None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
) -> ScenarioRecord | None:
    """상위 후보 1건을 시나리오 큐 좌표로 변환(주문 0·R4). 좌표 불충분/손상 = ``None``(honest-skip).

    수명 필드(scenario_id/created_at/expires_at/state)는 부여하지 않는다 — ``enqueue`` 가 채운다.
    entry1 = ``scenario_entry``(스캐너 단일 앵커·worst), entry2 = 깊은 사다리 leg.
    EB-1: 점 EntryBand 스탬프 + optional worst-case 1R(``risk_budget_krw``∧``account_equity``).
    후보 스냅샷 전체를 ``candidate_view`` 로 임베드(F1) — 트레이더 tick 이 이 뷰로 진입 평가한다.
    """
    rec, _reason, _primary, _entry2_source = _convert(
        item,
        scan_profile=scan_profile,
        trading_date=trading_date,
        risk_budget_krw=risk_budget_krw,
        account_equity=account_equity,
    )
    return rec


def _write_intake_summary(payload: dict[str, Any], observe_dir: str | Path) -> None:
    """전환 요약을 durable JSON 으로 영속(fail-soft — 쓰기 실패가 스캔/큐 적재를 절대 차단하지 않게).

    surface_export 가 이 파일을 읽어 대시보드 전환 퍼널에 투영한다(관측 전용·trade-inert·주문 0). 디스크
    오류/직렬화 실패는 삼키고 로그만 남긴다(candidate 산출·큐 적재는 이미 끝난 뒤 호출되므로 무영향)."""
    try:
        write_json(intake_summary_path(observe_dir), payload)
    except (OSError, ValueError, TypeError):
        log.warning("scenario_intake_summary_write_failed", exc_info=True)


def scenarios_from_candidates(
    items: Sequence[CandidateItem],
    *,
    scan_profile: str | None = None,
    trading_date: str | None = None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
    observe_dir: str | Path | None = None,
) -> list[ScenarioRecord]:
    """상위 후보 목록을 시나리오 좌표로 변환(순수·주문 0). 변환 불가 후보는 생략(honest-skip).

    S4 관측 상시화(2026-07-14·B1): 매 스캔마다 **항상** `scenario_intake_summary` 를 구조화 로그로
    스탬프한다(구 `if skipped:` 게이트 폐지 — clean 스캔의 적재율 100% 도 관측 가능해야 상시 관측).
    필드: candidates·converted·skipped_total·**intake_rate**(converted/candidates = honest-skip 기회비용
    수치)·skipped_by_reason·**intake_by_playbook**(playbook별 converted/skipped 적재율)·**entry2_by_source**
    (W2-S3·A-1: 적재된 entry2 를 채택한 소스[structure/range_frac] 분포 — enter2 resolver 채택 비율 상시
    계측·shadow 가동 시 자동 축적). skip 은 export 파일에는 무영향(후보 표시·감시는 잔존).

    W6-S4: ``observe_dir`` 주입 시 이 요약을 durable JSON(``scenario_intake_summary.json``)으로도 fail-soft
    write 한다(surface_export → 대시보드 전환 퍼널). 미주입(테스트/기존 호출부) = 로그만·byte-identical."""
    out: list[ScenarioRecord] = []
    skipped: dict[str, int] = {}
    by_playbook: dict[str, dict[str, int]] = {}
    entry2_by_source: dict[str, int] = {}  # W2-S3(A-1): enter2 소스 채택 분포(측정 훅)
    for item in items:
        rec, reason, primary, entry2_source = _convert(
            item,
            scan_profile=scan_profile,
            trading_date=trading_date,
            risk_budget_krw=risk_budget_krw,
            account_equity=account_equity,
        )
        if primary is not None:
            pb = by_playbook.setdefault(primary, {"converted": 0, "skipped": 0})
        else:
            pb = None
        if rec is not None:
            out.append(rec)
            if pb is not None:
                pb["converted"] += 1
            if entry2_source is not None:
                entry2_by_source[entry2_source] = entry2_by_source.get(entry2_source, 0) + 1
        elif reason is not None:
            skipped[reason] = skipped.get(reason, 0) + 1
            if pb is not None:
                pb["skipped"] += 1
    n = len(items)
    converted = len(out)
    summary = {
        "candidates": n,
        "converted": converted,
        "skipped_total": n - converted,
        "intake_rate": round(converted / n, 4) if n else None,
        "skipped_by_reason": skipped,
        "intake_by_playbook": by_playbook,
        "entry2_by_source": entry2_by_source,
        "scan_profile": scan_profile,
    }
    log.info("scenario_intake_summary", extra=summary)
    if observe_dir is not None:
        # W6-S4: 로그와 동일 요약 + provenance(schema/asof/trading_date)를 durable 로도 영속(fail-soft).
        _write_intake_summary(
            {
                "schema_version": SCENARIO_INTAKE_SUMMARY_SCHEMA,
                "generated_at_utc": utc_now_iso(),
                "trading_date": trading_date,
                **summary,
            },
            observe_dir,
        )
    return out


__all__ = [
    "SCENARIO_INTAKE_SUMMARY_SCHEMA",
    "SKIP_RISK_BUDGET_INFEASIBLE",
    "candidate_to_scenario",
    "scenarios_from_candidates",
]
