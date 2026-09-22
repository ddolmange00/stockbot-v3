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

import math
from collections.abc import Callable, Sequence
from dataclasses import replace
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.entry.entry_band import point_band, size_bands_worst_case_1r
from stockbot.entry.watch.models import Archetype
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.scenario.scenario_queue import (
    _DATA_REJECT_STATUSES,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioRecordError,
    _cooldown_key,
    _data_quality_status,
)
from stockbot.scenario.scenario_rescue import (
    RESCUE_FIXABLE_GAP_REASONS,
    rescue_scenarioless_candidate,
)
from stockbot.scenario.scenario_template import LEG2_OFF, resolve_scenario_template
from stockbot.scenario.trade_plan import resolve_leg2
from stockbot.scenario.watchlist import WATCHLIST_SEED_TAG
from stockbot.shared.contracts.candidate_schema import (
    CandidateFile,
    CandidateItem,
    CandidateSchemaError,
    parse_candidate_file,
)
from stockbot.shared.contracts.scenario_match import ScenarioHypothesis, ScenarioMatchStatus
from stockbot.shared.paths import DATA_OBSERVE_DIR, candidates_dir, intake_summary_path
from stockbot.shared.quant.setup_geometry import plan_coordinate_fingerprint
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso
from stockbot.strategies.labels import derive_entry_strategy_v0
from stockbot.strategies.matrix import classify_scan_playbook
from stockbot.strategies.strategy_spec import (
    derive_setup_invalidation,
    derive_watcher_spec,
    resolve_horizon,
    resolve_sleeve,
    select_primary_playbook,
)

log = get_logger(__name__)


def _match_set_rejects(it: CandidateItem, playbook: str) -> bool:
    """후보의 scenario_match_set 에 그 playbook 의 outcome 이 있고 SUPPORTED 가 아니면 True.

    match-set 자체가 없거나 그 playbook 의 outcome 이 없으면 False(= 진짜 '시나리오 없음', rescue 가
    다루는 부류). 판정 어휘는 match-set outcome status 가 SSOT 다.
    """
    match_set = getattr(it, "scenario_match_set", None)
    if match_set is None:
        return False
    for outcome in getattr(match_set, "outcomes", ()) or ():
        if outcome.playbook == playbook:
            return outcome.status.value != "SUPPORTED"
    return False

# W6-S4: 전환 요약 durable JSON 스키마 마커(surface_export._read_intake_summary 가 검증). 형상 변경 시 bump.
SCENARIO_INTAKE_SUMMARY_SCHEMA = "scenario_intake_summary.v1"

# playbook → Archetype. watcher._PLAYBOOK_SPEC 와 동일 파생 소스(derive_watcher_spec) — 드리프트 0.
# archetype 은 uppercase 라벨(BREAKOUT/RECLAIM/PULLBACK) → enum name 인덱싱(watcher 와 동형).
_PLAYBOOK_ARCHETYPE: dict[str, Archetype] = {
    pb: Archetype[arch] for pb, (arch, _chain) in derive_watcher_spec().items()
}


def _origin_for(item: CandidateItem) -> str:
    """W7-1a lane 축(심볼 출처) 판정 — 레코드 생성 지점 1곳에서만 스탬프(산재 금지).

    워치리스트 seed 태그(``WATCHLIST_SEED_TAG``, trade/strategy/watchlist.py 가 후보의 ``engine_votes``
    채널에 부착)가 있으면 "watchlist", 아니면 "scan". enqueue 경로 provenance 가 아니라 심볼 출처(대시보드
    2-lane 축)다.

    ⚠️ KIS 실시간 순위 seed(``REALTIME_SEED_TAG``·SH-8.12)는 **의도적으로 "scan"** 이다 — 큐레이션이
    올린 종목이 아니라 스캔이 장중에 발견한 종목이라서다. seed 태그를 하나로 합치지 않은 이유가
    바로 이것이다: 합쳤다면 워치리스트에 등록된 적 없는 종목이 origin="watchlist" 로 보고돼
    2-lane 축이 조용히 거짓이 된다. lane 값 도메인(``scenario_queue._ORIGIN_DOMAIN``)도 불변."""
    return "watchlist" if WATCHLIST_SEED_TAG in item.engine_votes else "scan"


def _finite_pos(v: Any) -> bool:
    """유한·양수(>0)인가. None/NaN/inf/음수/bool = False."""
    if not isinstance(v, (int, float)) or isinstance(v, bool):
        return False
    f = float(v)
    return f == f and f not in (float("inf"), float("-inf")) and f > 0.0


def _horizon_style(primary_playbook: str | None) -> str | None:
    """W2-3 지평 1축 — 이 시나리오가 하루짜리인가 며칠짜리인가(레코드 ``style`` 의 **유일한** 산식).

    값 = 실제 부착된 셋업(``primary_playbook`` -> ``StrategySpec``)뿐이다. 후보의
    ``style`` 로 폴백하지 **않는다**: 그 값은 candidate_types + allowed_playbooks 의 union(SWING
    우선)이라 스캐너의 sleeve 라우팅·primary 선택 축이지 보유 지평이 아니며, 폴백으로 두면 축이
    다시 둘이 된다(9/4 실측 근거 = :func:`~trade.strategy.strategy_spec.resolve_horizon` docstring).

    두 호출부(``_to_record``·``_record_from_hypothesis``)는 직전에 ``_PLAYBOOK_ARCHETYPE``
    (레지스트리 파생)으로 미등록 playbook 을 이미 skip 하므로 여기서 None 은 나오지 않는다. 그래도
    None 이 되는 경로가 생기면 지평 **미상**으로 전파돼 큐가 기본 TTL 을 쓴다(SWING 날조 금지)."""
    return resolve_horizon(primary_playbook)


# 2차 진입 배치 프랙션(휩쏘 방지·동적): 구조적 leg2 가 유효 range (stop, entry1) 밖일 때, 그 range 를
# 이 비율만큼 아래로 내려 2차를 놓는다 — 전략별 [entry1, stop] 폭에 **비례**(정적 ATR 박기 아님).
# 상단(1차)↔손절(전략 무효화) 사이 안쪽 = 얕은 되돌림엔 안 걸리고(휩쏘 방지) 손절 위(구조 안).
# 이론 prior — shadow 로 보정(§G, 하드코딩 단정 아님).
_LEG2_RANGE_FRAC = 0.5

# W2-4: playbook(셋업) → 무효화 조건. 레지스트리 파생 단일 표(thesis_classifier 와 같은 소스).
SETUP_INVALIDATION: dict[str, tuple[str, ...]] = derive_setup_invalidation()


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

    ① 구조적 ``ladder_leg2`` 를 호가 격자에 내림 정렬한 값이 (stop, entry1) 안 → 채택(source=
       ``structure``). **W2-6(2026-09-06)**: 정렬이 여기 붙기 전에는 raw 구조 레벨이 그대로 좌표가 돼
       시나리오 ``entry2`` 가 시장에 없는 가격이었다(9/4 큐 적재 286건 중 8건). 이미 격자 위인 값은
       무변경 = 종전 byte-identical.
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
    # W2-6(2026-09-06) **격자 정렬 소유권**: 구조 후보(``ladder_leg2``)도 range_frac 형제와 같은
    # 규약으로 KRX 호가 격자에 내림 정렬한다. ``place_dynamic_ladder`` 는 "조립 함수가 정렬한다"는
    # 계약으로 raw 를 내는데(docstring), 스캔 경로는 조립 함수를 거치지 않고 후보 파일에 그대로
    # 각인한다 — 그 공백 때문에 시나리오 ``entry2`` 가 시장에 없는 가격이 됐다(9/4 실측: 큐 적재
    # 286건 중 **8건**). 정렬은 여기 한 곳에서만 한다(``resolve_leg2`` 를 건드리면 place 경로의
    # ``has_minimum_leg_gap`` 판정 입력이 바뀌어 사다리 성립 여부가 달라진다 = 기하 변경).
    # 내림이라 후보는 아래로만 움직이고, range 이탈은 아래 ``lower``/``upper`` 가 그대로 기각한다.
    structure_px = (
        float(round_to_kr_tick(float(ladder_leg2), "down"))
        if isinstance(ladder_leg2, (int, float))
        and not isinstance(ladder_leg2, bool)
        and math.isfinite(float(ladder_leg2))
        and float(ladder_leg2) > 0.0
        else ladder_leg2
    )
    return resolve_leg2(
        structure=structure_px,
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
    # W2-3(2026-09-05) **지평 1축 단일 스탬프 지점**. 시나리오의 지평은 실제로 부착된 셋업
    # (primary playbook → StrategySpec)이 정한다 — 후보의 ``style`` 은 candidate_types +
    # allowed_playbooks 의 **union**(SWING 우선)이라 스캐너 sleeve 라우팅·primary 선택 축이지 이
    # 시나리오의 보유 지평이 아니다. 9/4 KR 큐 479건 전부 style="SWING" 이었고 그중 107건(22.3%)의
    # primary 는 단타 셋업이었다 → 그 107건이 스윙 TTL(120h)·스윙 쿨다운으로 관리됐다.
    # 미등록 playbook(지평 미상)만 후보 style 로 폴백한다(honest — 없는 축을 날조하지 않는다).
    style = _horizon_style(primary)
    sleeve = resolve_sleeve(style)
    scan_playbook_match = classify_scan_playbook(item.scan_strategy, primary)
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
            sleeve=sleeve,
            scan_playbook_match=scan_playbook_match,
            scenario_gap_reason=item.scenario_gap_reason,
            scan_profile=scan_profile,
            trading_date=trading_date,
            origin=_origin_for(item),  # W7-1a lane 축(scan|watchlist) — 레코드 생성 단일 지점 스탬프
            # W2-4(2026-09-05): 무효화는 **부착된 셋업**의 선언에서 직접 온다(후보 필드 복사 아님).
            # 값은 신선한 후보 파일과 byte-identical 이다(``classify_thesis`` 도 같은 표를 쓴다) —
            # 이렇게 두는 이유는 ①두 경로가 미래에 갈라질 수 없게 하고 ②구 어휘가 박힌 **어제 파일**을
            # 오늘 적재해도 그 셋업의 현재 조건으로 재키잉되기 때문이다(stale 토큰이 flat support 를
            # 다시 보게 되는 회귀 차단).
            # ⚠️ 범위 정정(2026-09-07 실측): 이 재키잉은 **이 비-match-set 경로 한정**이다.
            # match-set 경로(:func:`_record_from_hypothesis`)는 파일에 얼어 있는
            # ``hypothesis.invalidation`` 을 그대로 승계한다 — 그래야 그 hypothesis 로 계산된 계획
            # 지문(``plan_coordinate_fingerprint``)이 재적재에도 불변이다(W2-6 계약). 대가로 구
            # 어휘가 박힌 파일을 재적재하면 그 어휘가 유지된다(9/4 파일 실측: 427 레코드 전량이
            # match-set 경로 · 그중 417건이 현행 레지스트리와 다른 pre-W2-4 어휘). 어느 쪽을
            # 택할지는 지문 안정성 vs 어휘 신선도 트레이드오프라 별도 슬라이스+safety 소관.
            invalidation=SETUP_INVALIDATION.get(primary, ()),
            # W2-6(2026-09-06) 좌표 지문 각인 — 이 좌표 1벌의 동일성 해시. 같은 후보·같은 완료봉이면
            # 재스캔·재기동·재키잉 후에도 같은 값이다(회귀 락 = tests/unit/test_w2_plan_stability.py).
            # 좌표를 바꾸는 경로는 이 값을 갱신하지 않으므로 갈림이 레코드에 남는다.
            plan_fingerprint=plan_coordinate_fingerprint(
                setup=primary,
                entry1=e1,
                entry2=e2,
                stop=float(stop),
                target=None if target is None else float(target),
                invalidation=SETUP_INVALIDATION.get(primary, ()),
            ),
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


def _record_from_hypothesis(
    item: CandidateItem,
    hypothesis: ScenarioHypothesis,
    *,
    scan_profile: str | None,
    trading_date: str | None,
    risk_budget_krw: float | None,
    account_equity: float | None,
) -> tuple[ScenarioRecord | None, str | None, str | None]:
    """Convert one SUPPORTED machine hypothesis without re-deriving its plan."""
    if hypothesis.status is not ScenarioMatchStatus.SUPPORTED:
        return None, hypothesis.rejection_reason or "rejected", None
    archetype = _PLAYBOOK_ARCHETYPE.get(hypothesis.playbook)
    if archetype is None or hypothesis.entry is None or hypothesis.stop is None:
        return None, SKIP_UNREGISTERED_PLAYBOOK, None
    entry1 = float(hypothesis.entry)
    entry2 = hypothesis.legs[1].entry_price if len(hypothesis.legs) > 1 else None
    entry2_source = hypothesis.legs[1].source if len(hypothesis.legs) > 1 else None
    plan_qty_leg1: int | None = None
    plan_qty_leg2: int | None = None
    plan_risk_krw: float | None = None
    if risk_budget_krw is not None and account_equity is not None:
        bands = [point_band(1, entry1)]
        if entry2 is not None:
            bands.append(point_band(2, entry2))
        sized = size_bands_worst_case_1r(
            bands,
            plan_stop=float(hypothesis.stop),
            risk_budget_krw=float(risk_budget_krw),
            account_equity=float(account_equity),
            plan_id=hypothesis.scenario_id,
            symbol=item.symbol,
        )
        if sized is None:
            return None, SKIP_RISK_BUDGET_INFEASIBLE, None
        plan_qty_leg1 = sized.legs[0].qty
        if len(sized.legs) > 1:
            plan_qty_leg2 = sized.legs[1].qty
        plan_risk_krw = sized.total_risk_krw()
    try:
        record = ScenarioRecord(
            symbol=item.symbol,
            playbook=hypothesis.playbook,
            archetype=archetype,
            entry1=entry1,
            entry2=entry2,
            stop=float(hypothesis.stop),
            target=None if hypothesis.target is None else float(hypothesis.target),
            candidate_view=item,
            entry1_best=entry1,
            entry2_best=entry2,
            plan_qty_leg1=plan_qty_leg1,
            plan_qty_leg2=plan_qty_leg2,
            plan_risk_krw=plan_risk_krw,
            scan_strategy=item.scan_strategy,
            entry_strategy=derive_entry_strategy_v0((hypothesis.playbook,)),
            # W2-3: 지평 1축 — match-set 경로도 같은 규칙(부착 셋업 = hypothesis.playbook).
            style=_horizon_style(hypothesis.playbook),
            sleeve=resolve_sleeve(_horizon_style(hypothesis.playbook)),
            scan_playbook_match=classify_scan_playbook(item.scan_strategy, hypothesis.playbook),
            scan_profile=scan_profile,
            trading_date=trading_date,
            origin=_origin_for(item),
            invalidation=tuple(ref.predicate_id for ref in hypothesis.invalidation),
            scenario_id=hypothesis.scenario_id,
            scenario_revision=hypothesis.revision,
            match_set_id=(
                item.scenario_match_set.match_set_id
                if item.scenario_match_set is not None else None
            ),
            expires_at=hypothesis.valid_until,
            # W2-6: match-set 경로도 같은 축·같은 SSOT 로 각인(경로별 지문 이원화 0).
            plan_fingerprint=plan_coordinate_fingerprint(
                setup=hypothesis.playbook,
                entry1=entry1,
                entry2=entry2,
                stop=float(hypothesis.stop),
                target=None if hypothesis.target is None else float(hypothesis.target),
                invalidation=tuple(ref.predicate_id for ref in hypothesis.invalidation),
            ),
        )
    except ScenarioRecordError:
        return None, SKIP_DEGENERATE_GEOMETRY, None
    return record, None, entry2_source


def _write_intake_summary(payload: dict[str, Any], observe_dir: str | Path) -> None:
    """전환 요약을 durable JSON 으로 영속(fail-soft — 쓰기 실패가 스캔/큐 적재를 절대 차단하지 않게).

    surface_export 가 이 파일을 읽어 대시보드 전환 퍼널에 투영한다(관측 전용·trade-inert·주문 0). 디스크
    오류/직렬화 실패는 삼키고 로그만 남긴다(candidate 산출·큐 적재는 이미 끝난 뒤 호출되므로 무영향)."""
    # S8-H persist boundary: refused after cutover; a transient probe error retries once.
    from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
    require_legacy_authority_for_protective_write()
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
    source: str = "scan",
) -> list[ScenarioRecord]:
    """상위 후보 목록을 시나리오 좌표로 변환(순수·주문 0). 변환 불가 후보는 생략(honest-skip).

    S4 관측 상시화(2026-07-14·B1): 매 스캔마다 **항상** `scenario_intake_summary` 를 구조화 로그로
    스탬프한다(구 `if skipped:` 게이트 폐지 — clean 스캔의 적재율 100% 도 관측 가능해야 상시 관측).
    필드: candidates·converted·skipped_total·**intake_rate**(converted/candidates = honest-skip 기회비용
    수치)·skipped_by_reason·**intake_by_playbook**(playbook별 converted/skipped 적재율)·**entry2_by_source**
    (W2-S3·A-1: 적재된 entry2 를 채택한 소스[structure/range_frac] 분포 — enter2 resolver 채택 비율 상시
    계측·shadow 가동 시 자동 축적). skip 은 export 파일에는 무영향(후보 표시·감시는 잔존).

    W6-S4: ``observe_dir`` 주입 시 이 요약을 durable JSON(``scenario_intake_summary.json``)으로도 fail-soft
    write 한다(surface_export → 대시보드 전환 퍼널). 미주입(테스트/기존 호출부) = 로그만·byte-identical.

    ``source``(W7 item3): 호출 컨텍스트 provenance. ``"scan"``(기본·스캔 슬롯) = ``scenario_intake_summary``
    를 info 로 방출(대시보드 durable 퍼널 소스). ``"reintake"``(re-intake 주기 패스·5분 cadence) = 동일
    파일 재집계라 ``scenario_reintake_summary`` 를 debug 로 분리 방출(durable JSON 은 scan 경로만 —
    reintake 는 observe_dir 미주입이라 원래 write 0). 로그 노이즈만 분리·집계 로직 byte-identical."""
    out: list[ScenarioRecord] = []
    skipped: dict[str, int] = {}
    by_playbook: dict[str, dict[str, int]] = {}
    entry2_by_source: dict[str, int] = {}  # W2-S3(A-1): enter2 소스 채택 분포(측정 훅)
    scenario_attempts = 0
    for item in items:
        if item.scenario_match_set is not None:
            for hypothesis in item.scenario_match_set.outcomes:
                scenario_attempts += 1
                pb = by_playbook.setdefault(
                    hypothesis.playbook, {"converted": 0, "skipped": 0}
                )
                rec, reason, entry2_source = _record_from_hypothesis(
                    item,
                    hypothesis,
                    scan_profile=scan_profile,
                    trading_date=trading_date,
                    risk_budget_krw=risk_budget_krw,
                    account_equity=account_equity,
                )
                if rec is not None:
                    out.append(rec)
                    pb["converted"] += 1
                    if entry2_source is not None:
                        entry2_by_source[entry2_source] = (
                            entry2_by_source.get(entry2_source, 0) + 1
                        )
                else:
                    resolved_reason = reason or "unknown_rejection"
                    skipped[resolved_reason] = skipped.get(resolved_reason, 0) + 1
                    pb["skipped"] += 1
            continue
        scenario_attempts += 1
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
        "scenario_attempts": scenario_attempts,
        "converted": converted,
        "skipped_total": scenario_attempts - converted,
        "intake_rate": round(converted / scenario_attempts, 4) if scenario_attempts else None,
        "skipped_by_reason": skipped,
        "intake_by_playbook": by_playbook,
        "entry2_by_source": entry2_by_source,
        "scan_profile": scan_profile,
    }
    if source == "reintake":
        # re-intake(5분 cadence)는 동일 파일 재집계 재방출 — durable 퍼널 소비자(scan info)를 오염
        # 시키지 않도록 debug + 별도 msg 로 분리(관측 신호는 유지·집계 로직 동일).
        log.debug("scenario_reintake_summary", extra=summary)
    else:
        log.info("scenario_intake_summary", extra=summary)
    # 구조 가드(W7 검수 fix3): durable JSON 은 scan 경로 전용 — 미래 호출자가 reintake+observe_dir 를
    # 같이 넘겨도 스캔 퍼널 JSON 을 재집계로 덮지 못하게 source 게이트를 구조로 강제(docstring 계약 일치).
    if observe_dir is not None and source == "scan":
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


# ── W7-1a: re-intake 패스 (당일 최신 후보 파일 재읽기 → 큐 밖 후보 멱등 재적재) ──────────────────
# 시나리오 생성이 스캔 슬롯에만 묶여 ①재부팅 ②쿨다운 해제 ③큐 퇴출 후 재적재 기회가 다음 스캔까지 0인
# 갭을 닫는다. 파일 좌표 재읽기만(네트워크 fetch 0·KIS/KRX 호출 0·주문 0·trade-inert). 신규 primitive
# 발명 금지 — parse_candidate_file/scenarios_from_candidates/enqueue 재사용(쿨다운·중복·data_quality
# 게이트는 enqueue 가 이미 소유).


def _empty_reintake_summary(reason: str) -> dict[str, Any]:
    """no-op(파일 부재/손상) 요약 — 정직(honest). 관측용·주문 0."""
    return {
        "attempted": 0,
        "enqueued_new": 0,
        "updated": 0,
        "skipped_by_reason": {},
        "candidates": 0,
        "trading_date": None,
        "file": None,
        "noop_reason": reason,
    }


def reintake_from_candidate_file(
    raw_file_dict: dict[str, Any],
    store: ScenarioQueueStore,
    *,
    now: datetime,
    scan_profile: str | None = None,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
) -> dict[str, Any]:
    """파싱된 candidate 파일(dict) 1개를 시나리오 큐에 멱등 재적재(re-intake·주문 0·R4).

    스캔 producer 의 ``_enqueue_written_scenarios`` 와 동일 파이프라인(파일 루트 ``expires_at`` per-item
    stamp → ``scenarios_from_candidates`` 재변환 → ``store.enqueue`` 멱등 적재)을 파일 좌표만으로 재실행
    한다. 쿨다운·활성중복·data_quality 게이트는 ``enqueue`` 가 소유하므로 여기서 재구현하지 않는다.

    반환(관측 요약): ``attempted``(변환 성공 시나리오 수)·``enqueued_new``(신규 적재)·``updated``(활성
    중복 멱등 갱신·포지션 보존)·``skipped_by_reason``(enqueue 거부: cooldown|data_quality)·``candidates``·
    ``trading_date``. ``raw_file_dict`` 이 스키마 위반이면 :class:`CandidateSchemaError` (상위 fail-soft)."""
    cf: CandidateFile = parse_candidate_file(raw_file_dict)
    # 파일 루트 expires_at 을 per-item stamp — candidate_view 가 트레이더 tick 의 per-tick 만료 좌표를
    # 실어 나른다(_enqueue_written_scenarios 와 동형·게이트 충실도 100%).
    stamped = [replace(it, expires_at=cf.expires_at) for it in cf.candidates]
    scenarios = scenarios_from_candidates(
        stamped,
        scan_profile=scan_profile if scan_profile is not None else cf.scan_profile,
        trading_date=cf.trading_date,
        risk_budget_krw=risk_budget_krw,
        account_equity=account_equity,
        source="reintake",  # W7 item3: 재집계 재방출 로그 분리(durable 퍼널 미오염)
    )
    # data_quality 가 파일 전체 CORRUPT/STALE 면 enqueue 는 전 레코드를 거부(None) — 사유 정직 귀속용.
    data_reject = _data_quality_status(cf.data_quality) in _DATA_REJECT_STATUSES
    store.reconcile_candidate_hypotheses(stamped, data_quality=cf.data_quality, now=now)
    # enqueue 前 활성(비-terminal) (symbol, playbook) 키 스냅샷 — 신규 vs 멱등갱신 판별용(state_map=
    # 포지션 보유 레코드 포함 전체 활성).
    pre_keys = set(store.state_map().keys())
    enqueued_new = 0
    updated = 0
    skipped: dict[str, int] = {}
    for rec in scenarios:
        key = (rec.symbol, rec.playbook)
        res = store.enqueue(rec, data_quality=cf.data_quality, now=now)
        if res is None:
            reason = "data_quality" if data_reject else "cooldown"
            skipped[reason] = skipped.get(reason, 0) + 1
        elif key in pre_keys:
            updated += 1  # 활성 중복(멱등 갱신) 또는 포지션 보유(좌표 보존)
        else:
            enqueued_new += 1
            pre_keys.add(key)  # 같은 파일 내 동일 키 후속은 갱신으로 계수
    return {
        "attempted": len(scenarios),
        "enqueued_new": enqueued_new,
        "updated": updated,
        "skipped_by_reason": skipped,
        "candidates": len(cf.candidates),
        "trading_date": cf.trading_date,
    }


def _latest_candidate_file(observe_dir: str | Path | None, *, trading_date: str) -> Path | None:
    """당일(trading_date) ``candidates_dir`` 하의 ``KR_*_<date>.json`` 중 mtime 최신 1개(없으면 None)."""
    cdir = candidates_dir(observe_dir if observe_dir is not None else DATA_OBSERVE_DIR)
    try:
        files = [p for p in cdir.glob(f"KR_*_{trading_date}.json") if p.is_file()]
    except OSError:
        return None
    if not files:
        return None
    return max(files, key=lambda p: p.stat().st_mtime)


def reintake_latest_candidate_file(
    store: ScenarioQueueStore,
    *,
    now: datetime,
    trading_date: str,
    risk_budget_krw: float,
    account_equity: float,
    observe_dir: str | Path | None = None,
    scan_profile: str | None = None,
) -> dict[str, Any]:
    """당일 최신 candidate 파일을 골라 re-intake(파일 부재/손상 = no-op·fail-soft·네트워크 0).

    파일 선택(당일 KR_*_<date>.json mtime 최신) → 읽기 → 파싱 → :func:`reintake_from_candidate_file`.
    부재/읽기 실패/스키마 위반은 삼키고 no-op 요약을 반환한다(스캔·트레이드 tick 절대 무차단)."""
    path = _latest_candidate_file(observe_dir, trading_date=trading_date)
    if path is None:
        return _empty_reintake_summary("no_candidate_file")
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError):  # 손상 JSON(JSONDecodeError=ValueError) 등 → no-op
        return _empty_reintake_summary("unreadable_file")
    if not isinstance(raw, dict):  # 부재(None) 또는 비-object 루트
        return _empty_reintake_summary("empty_or_bad_root")
    try:
        summary = reintake_from_candidate_file(
            raw,
            store,
            now=now,
            scan_profile=scan_profile,
            risk_budget_krw=risk_budget_krw,
            account_equity=account_equity,
        )
    except CandidateSchemaError:
        return _empty_reintake_summary("schema_violation")
    summary["file"] = path.name
    return summary


# ── W7-1b: 장중 stop 재산출 rescue 패스 (scenario-less 후보를 fresh 분봉 구조로 재산출 → 멱등 enqueue) ──
# re-intake(W7-1a)는 좌표가 이미 있는 후보의 파일 좌표 재시도만 커버한다 — 스캔 시점에 좌표를 못 산출한
# scenario-less 후보(no_stop_level 등)는 다음 스캔까지 재시도 0이다. 이 패스는 장중 분봉 구조가 형성되면
# 그 시점에 build_trade_plan 재호출로 좌표를 재산출한다(신규 primitive 발명 0 — rescue_scenarioless_candidate
# + candidate_to_scenario + enqueue 재사용). 쿨다운·중복·data_quality 게이트는 enqueue 가 소유.

_RESCUE_TOP_N_DEFAULT = 15


def _empty_rescue_summary(reason: str) -> dict[str, Any]:
    """no-op(파일 부재/손상/후보 없음) rescue 요약 — 정직(honest). 관측용·주문 0."""
    return {
        "attempted": 0,
        "rescued": 0,
        "enqueued_new": 0,
        "updated": 0,
        "skipped_by_reason": {},
        "candidates": 0,
        "trading_date": None,
        "file": None,
        "noop_reason": reason,
    }


def rescue_scenarioless_candidates(
    store: ScenarioQueueStore,
    *,
    swing_low_fn: Callable[[str], float | None],
    confirmed_price_fn: Callable[[str], float | None],
    now: datetime,
    trading_date: str,
    observe_dir: str | Path | None = None,
    scan_profile: str | None = None,
    top_n: int = _RESCUE_TOP_N_DEFAULT,
    risk_budget_krw: float | None = None,
    account_equity: float | None = None,
) -> dict[str, Any]:
    """당일 최신 candidate 파일의 scenario-less 후보(fixable gap)를 장중 구조로 재산출→멱등 enqueue.

    파일 부재/읽기 실패/스키마 위반 = no-op(fail-soft·주문 0). feed fetch 예산: **큐 비활성 ∧ 비쿨다운 ∧
    fixable** 후보 상위 ``top_n`` 만 feed 조회(``swing_low_fn``/``confirmed_price_fn`` = KisIndicatorFeed
    TTL 캐시 공유). rescue 성공분만 :func:`candidate_to_scenario`(coord_source=intraday_rescue 스탬프) →
    ``store.enqueue``(쿨다운·활성중복·data_quality 게이트는 enqueue 소유 — 여기서 재구현 안 함).

    반환(관측 요약): ``attempted``(feed 조회한 eligible 수)·``rescued``(좌표 재산출 성공)·``enqueued_new``
    (신규 적재)·``updated``(활성 중복 멱등 갱신)·``skipped_by_reason``(rescue_failed|intake_denied|cooldown|
    data_quality)·``candidates``·``trading_date``·``file``.
    """
    path = _latest_candidate_file(observe_dir, trading_date=trading_date)
    if path is None:
        return _empty_rescue_summary("no_candidate_file")
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError):  # 손상 JSON(JSONDecodeError=ValueError) → no-op
        return _empty_rescue_summary("unreadable_file")
    if not isinstance(raw, dict):  # 부재(None) 또는 비-object 루트
        return _empty_rescue_summary("empty_or_bad_root")
    try:
        cf = parse_candidate_file(raw)
    except CandidateSchemaError:
        return _empty_rescue_summary("schema_violation")

    # 큐 비활성 ∧ 비쿨다운 fixable 후보만 선별(feed fetch 예산 절약 — enqueue 가 최종 게이트지만 이미
    # 적재/쿨다운된 심볼에 KIS 분봉 fetch 를 낭비하지 않는다). 파일 순서(rank) 상위부터 top_n cap.
    active_keys = set(store.state_map().keys())
    cooldowns = store.cooldowns(now=now)
    eligible: list[tuple[CandidateItem, str]] = []
    setup_rejected = 0
    cap = max(0, top_n)
    for it in cf.candidates:
        if len(eligible) >= cap:
            break
        if it.scenario_gap_reason not in RESCUE_FIXABLE_GAP_REASONS:
            continue
        primary = select_primary_playbook(it.allowed_playbooks, style=it.style)
        if primary is None:
            continue
        # match-set 이 그 셋업을 이미 REJECTED 로 판정했으면 rescue 대상이 아니다 — 좌표가 없어서가
        # 아니라 thesis 가 기각된 것이고, 재산출해 큐에 넣으면 observe 루프가 projection 불가로
        # 그 후보를 건너뛴다(2026-09-08 22:0x crash-loop 의 발원지).
        if _match_set_rejects(it, primary):
            setup_rejected += 1
            continue
        if (it.symbol, primary) in active_keys:
            continue
        if _cooldown_key(it.symbol, primary) in cooldowns:
            continue
        eligible.append((it, primary))

    # 파일 루트 expires_at 을 per-item stamp(candidate_view 가 트레이더 tick 의 per-tick 만료 좌표를 실어
    # 나른다 — reintake_from_candidate_file 과 동형·게이트 충실도 100%).
    data_reject = _data_quality_status(cf.data_quality) in _DATA_REJECT_STATUSES
    profile = scan_profile if scan_profile is not None else cf.scan_profile
    pre_keys = set(active_keys)
    rescued = 0
    enqueued_new = 0
    updated = 0
    skipped: dict[str, int] = {}
    if setup_rejected:
        skipped["setup_rejected"] = setup_rejected
    for it, primary in eligible:
        try:
            swing = swing_low_fn(it.symbol)
        except Exception:  # feed 실패 = 전진 없음(가비지 재산출 금지·fail-soft)
            swing = None
        try:
            price = confirmed_price_fn(it.symbol)
        except Exception:
            price = None
        fixed = rescue_scenarioless_candidate(
            it, intraday_swing_low=swing, last_confirmed_price=price,
        )
        if fixed is None:
            skipped["rescue_failed"] = skipped.get("rescue_failed", 0) + 1
            continue
        stamped = replace(fixed, expires_at=cf.expires_at)
        rec = candidate_to_scenario(
            stamped, scan_profile=profile, trading_date=cf.trading_date,
            risk_budget_krw=risk_budget_krw, account_equity=account_equity,
        )
        if rec is None:  # 재산출됐으나 intake deny(rr_below_floor 등) — 정직 귀속
            skipped["intake_denied"] = skipped.get("intake_denied", 0) + 1
            continue
        rec = replace(rec, coord_source="intraday_rescue")  # 재산출 provenance(단일 스탬프 지점)
        rescued += 1
        res = store.enqueue(rec, data_quality=cf.data_quality, now=now)
        key = (it.symbol, primary)
        if res is None:
            reason = "data_quality" if data_reject else "cooldown"
            skipped[reason] = skipped.get(reason, 0) + 1
        elif key in pre_keys:
            updated += 1
        else:
            enqueued_new += 1
            pre_keys.add(key)
    return {
        "attempted": len(eligible),
        "rescued": rescued,
        "enqueued_new": enqueued_new,
        "updated": updated,
        "skipped_by_reason": skipped,
        "candidates": len(cf.candidates),
        "trading_date": cf.trading_date,
        "file": path.name,
    }


__all__ = [
    "SCENARIO_INTAKE_SUMMARY_SCHEMA",
    "SKIP_RISK_BUDGET_INFEASIBLE",
    "candidate_to_scenario",
    "reintake_from_candidate_file",
    "reintake_latest_candidate_file",
    "rescue_scenarioless_candidates",
    "scenarios_from_candidates",
]
