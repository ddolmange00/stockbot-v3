"""장중 stop 재산출 rescue (W7-1b, order-path 인접·순수).

WHY THIS EXISTS
===============
스캔 시점에 진입/손절 좌표를 못 산출해 시나리오 큐 적재가 스킵된 후보(scenario-less)를, 장중 분봉
구조(``intraday_swing_low``)와 확정 현재가가 갖춰지면 :func:`trade.strategy.trade_plan.build_trade_plan`
**재호출**로 그 시점에 좌표를 재산출한다. 07-17 실측: CLOSE 70후보 중 fixable 21건(no_stop_level 13·
stale_breakout 7·no_support_zone 1) — 스캔 슬롯에만 묶여 다음 스캔까지 재시도 0이던 갭을 닫는다.

SSOT 재사용(§7-8③ data-source fork 방지)
========================================
stop 을 직접 산술 재구현하지 않는다 — ``build_trade_plan`` 이 세 fixable 사유를 **같은 함수**로 푼다:
no_stop_level(fresh ``intraday_swing_low`` floor)·stale_breakout(눌린 fresh price 로 stale 해소)·
no_support_zone(fresh 구조로 generic 지지-눌림 산출). 재산출 stop == build_trade_plan 직접 호출 stop.

매수 신호 아님(R4)·honest-None
==============================
좌표는 진입을 *노릴* 계획일 뿐 주문을 내지 않는다(발주 유일 지점 = execute 층). fixable gap 이 아니거나
fresh 근거로도 좌표가 안 나오면 ``None``(honest-skip 유지 — 날조 0).
"""
from __future__ import annotations

import math
from dataclasses import replace

from stockbot.scenario.trade_plan import build_trade_plan
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.strategies.strategy_spec import select_primary_playbook

# 장중 구조로 해소 가능한 **데이터 갭**만 rescue 대상. rr_below_floor·evidence_conflict 는 좌표가 유효한데
# 손익비/접근성격 결격으로 진입 자격에서 뺀 **선별 deny**(불나방 방지 정책)이고, no_primary_playbook·
# unregistered_playbook 은 playbook 자체가 없어 재산출 불가 — 넷 다 절대 rescue 금지. trail_mode·None 은
# 이미 큐 적재 가능(대상 아님). entry_unreachable(SH-3.1a) 도 선별 deny 계열 — 도달 불가 판정을 rescue 가
# 재날조하면 게이트가 무효화되므로 절대 rescue 금지(워치리스트 라우팅이 소관).
RESCUE_FIXABLE_GAP_REASONS: frozenset[str] = frozenset(
    {"no_stop_level", "stale_breakout", "no_support_zone"}
)


def _finite_pos(v: object) -> bool:
    """유한·양수(>0)인가. None/NaN/inf/음수/bool = False."""
    if not isinstance(v, (int, float)) or isinstance(v, bool):
        return False
    f = float(v)
    return math.isfinite(f) and f > 0.0


def rescue_scenarioless_candidate(
    item: CandidateItem,
    *,
    intraday_swing_low: float | None,
    last_confirmed_price: float | None,
) -> CandidateItem | None:
    """scenario-less 후보 1건을 장중 구조로 재산출(honest-None). 순수·trade-inert·주문 0.

    반환:
      - fixable gap 이고 fresh 근거로 진입/손절 좌표가 나오면 → 좌표를 갱신한 새 :class:`CandidateItem`.
      - fixable gap 이 아님 / fresh 확정가 부재 / primary 부재 / 재산출 실패 → ``None``.

    게이트(원칙 H):
      ① ``scenario_gap_reason`` ∈ :data:`RESCUE_FIXABLE_GAP_REASONS` 만 rescue.
      ② ``last_confirmed_price`` finite>0 필수 — fresh 시장 관측 전제. price 부재로 build_trade_plan 을
         호출하면 breakout stale 판정이 **skip**(fail-open)돼 "이미 달린 뒤 깊은 대기" 가짜 시나리오가
         부활한다(stale_breakout deny 우회 loophole 차단). no_support_zone·no_stop_level 도 fresh 근거
         없이 되살리지 않는다.
      ③ fresh ``intraday_swing_low`` 를 key_levels 에 override → ``build_trade_plan`` 이
         ``resolve_stop_source_level`` 로 이 값을 stop floor 로 소비(직접 stop_source 또는 단타xdaily-scale
         override). swing None → 원본 key_levels 유지(no_stop_level 은 여전히 no_stop_level → None).
    invalidation 등 나머지 필드는 ``replace`` 가 승계 보존(무수정).
    """
    if item.scenario_gap_reason not in RESCUE_FIXABLE_GAP_REASONS:
        return None
    if not _finite_pos(last_confirmed_price):
        return None
    primary = select_primary_playbook(item.allowed_playbooks, style=item.style)
    if primary is None:
        return None
    # no_stop_level은 fresh intraday swing으로 stop만 복구하는 계약이다. C4의 최근접 zone이
    # 기존 key-level support만으로 새 stop을 만들어 주면 feed 실패/구조 부재를 정상으로 위장한다.
    if item.scenario_gap_reason == "no_stop_level" and not _finite_pos(intraday_swing_low):
        return None
    paired_kl = item.playbook_levels.get(primary) if item.playbook_levels else None
    kl = (
        replace(item.key_levels, intraday_swing_low=float(intraday_swing_low))
        if _finite_pos(intraday_swing_low)
        else item.key_levels
    )
    plan = build_trade_plan(
        primary,
        kl,
        paired_kl,
        item.atr_at_scan,
        price=float(last_confirmed_price),
        scan_strategy=item.scan_strategy,
        preserve_entry_anchor=True,
    )
    if not (_finite_pos(plan.entry_anchor) and _finite_pos(plan.plan_stop)):
        return None  # fresh 근거로도 좌표 없음 = honest-skip 유지
    # 좌표 6필드를 재산출본으로 일괄 갱신 — entry/stop/target 만 바꾸고 rr/basis 를 스캔 시점 값(대개
    # None)으로 두면 candidate_view 표시가 어긋난다(§3-J latent coupling). plan 이 같은 산식으로 이미
    # 계산하므로 새 데이터 소스 도입 없이 정합 유지. gap_reason 은 재산출 결과 그대로 승계(예: 재산출 후
    # rr_below_floor 면 deny 는 소비자 몫 — 여기서 재구현하지 않는다. 그 deny 를 하던 후보→시나리오
    # 변환은 2026-10-14 삭제).
    return replace(
        item,
        scenario_entry=float(plan.entry_anchor),
        scenario_stop=float(plan.plan_stop),
        scenario_target=None if plan.target is None else float(plan.target),
        scenario_rr=None if plan.rr is None else float(plan.rr),
        scenario_basis=plan.basis,
        scenario_gap_reason=plan.gap_reason,
    )
