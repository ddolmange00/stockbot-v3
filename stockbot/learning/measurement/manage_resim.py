"""manage-resim — ``PositionManager.manage`` 를 과거 forward 일봉으로 구동하는 오프라인 멀티-leg 재시뮬.

설계 SSOT = ``flow_V2/manage/plan.md §11-6``. 문제: 커밋된 백테스트(``quant/backtest.py``)는 exit-only
(단일 ``BarrierOutcome``)라 5레버(불타기 add·부분익절·트레일·giveback·time-stop)를 재시뮬 못 한다 —
멀티-leg net-R 비교가 불가능. 이 모듈이 그 갭을 메운다: **실제 ``PositionManager.manage`` decider** 를
한 캠페인의 forward 일봉에 tick-단위로 먹여, 액션 시퀀스(ADD/PARTIAL/TRAIL/FULL_EXIT)를 net-R 로 누적한다.

**SSOT 재사용(이원화 금지·§7-8③)**: 판단 = 실 ``PositionManager.manage``(순수 decider) · 기하 =
``Position``/``pyramid_new_stop`` · 비용 = D2 ``realized_net_krw``. **신규 = 이 bar-구동 루프 + leg 회계뿐**
(전체 ShadowBook 은 재구동하지 않는다 — live 영속·포트폴리오 게이트는 캠페인-단위 measure 와 무관).

**결정론 규약(§H 분기표·§G 정확성·plan §11-6 — 테스트로 고정)**:
  1. tick 순서 = **adverse-first**: bar 당 ``[open, low, high, close]``(long 보수 — 하락 먼저 stop 노출).
  2. **bars_held**: forward_bars[0]=진입일(bars_held=0), bar i → bars_held=i (shadow seen_trading_dates len-1 미러).
  3. **gap-through**: FULL_EXIT stop_hit 는 manage 가 exit_price=current_stop 반환 → 실 체결 = min(stop, tick)
     (gap-down 시 스탑 아닌 시가로 손실 = 보수·기존 SignalPath.opens 미러). PARTIAL/TP 는 지정가(exit_price 그대로).
  4. **멀티-leg net-R**: 각 청산 leg = realized_net_krw(entry_avg, fill, qty, D2) → net-R = Σleg / initial_1r
     (=qty_initialx(entry-initial_stop)). ADD = Position 기하 그대로. win = net_r>0.
  5. **baseline ManageContext**: rvol/rsi/regime = None(현 브랜치 미소비 — forecast OFF). S2 forecast 변형에서만 축 주입.

**정직(일봉 fidelity 한계·plan §11-5)**: intrabar high/low 순서 불명(adverse-first 로 보수화)·pyramid add 는
관측 tick(=고가)에 체결(약간 낙관)·포트폴리오 게이트 미적용(단일 캠페인 measure). 상대비교(baseline vs 변형)는
유효하나 절대 net-R 는 근사. 분봉(P-U3-4/U4b) 후 정밀화.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, replace

from stockbot.markets.kr.cost_model import DEFAULT_KR_COST, KrCostModel, realized_net_krw
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.stop_manager import pyramid_new_stop


@dataclass(frozen=True)
class ResimBar:
    """한 forward 일봉(OHLC). resim 은 종가/고가/저가만 쓰고 volume 등은 caller 가 ManageContext 축으로 넣는다."""

    open: float
    high: float
    low: float
    close: float


@dataclass(frozen=True)
class ResimLeg:
    """캠페인 내 한 체결(attribution). realized_net_krw 는 청산 leg 만 채운다(ADD/entry = 0)."""

    kind: str          # "entry" | "add" | "partial_exit" | "full_exit"
    qty: int
    price: float       # 체결가(add=관측가·exit=fill 가·gap 반영)
    reason: str        # manage reason(pyramid_add·tp1_partial_breakeven_stop·stop_hit·time_stop·open_marked…)
    bar_index: int
    realized_net_krw: float = 0.0
    realized_gross_krw: float = 0.0


@dataclass(frozen=True)
class ResimResult:
    """한 캠페인의 멀티-leg 재시뮬 결과. net_r 이 1급 비교 지표(baseline vs 변형)."""

    net_r: float           # Σleg realized net / initial_1r
    gross_r: float         # Σleg realized gross / initial_1r
    net_krw: float         # Σleg realized net(원화)
    initial_1r_krw: float  # qty_initial x (entry - initial_stop) — R 정규화 분모
    n_fills: int           # 진입 + 추가 leg 수(1 = 무피라미딩)
    pyramid_adds: int
    n_partials: int        # 부분청산 횟수(TP1/TP2/risk_cut)
    exit_reason: str       # 종료 사유(stop_hit·time_stop·giveback·tp*·open_marked·no_bars)
    closed_by: str         # "exit"(청산 발화) | "open_marked"(호라이즌 mark) | "no_bars"
    bars_held: int         # 종료 bar_index(0-based)
    win: bool              # net_r > 0
    legs: tuple[ResimLeg, ...]


def _ticks(bar: ResimBar) -> list[float]:
    """adverse-first tick 시퀀스(long 보수): open→low→high→close. 연속 중복은 제거(manage 재호출 절약)."""
    seq = [bar.open, bar.low, bar.high, bar.close]
    out: list[float] = []
    for px in seq:
        if not out or out[-1] != px:
            out.append(px)
    return out


def resim_campaign(
    entry_price: float,
    initial_stop: float,
    qty: int,
    forward_bars: list[ResimBar],
    *,
    params: ManageParams | None = None,
    structure_lo: float | None = None,
    atr_at_entry: float | None = None,
    target_at_entry: float | None = None,
    strategy_id: str | None = None,
    manager: PositionManager | None = None,
    cost: KrCostModel = DEFAULT_KR_COST,
    run_id: str = "resim",
    symbol: str = "RESIM",
) -> ResimResult:
    """한 진입(entry_price·initial_stop·qty)을 forward 일봉으로 관리 재시뮬 → 멀티-leg net-R.

    진입은 bar 0 시작 시 이미 체결된 것으로 본다(forward_bars[0] = 진입일). 각 bar 는 adverse-first tick 으로
    manage 를 구동하고, 반환 액션을 Position 기하로 적용한다. forward 소진 시 잔량은 마지막 종가로 mark(=호라이즌
    청산·exit_reason="open_marked") → 캠페인마다 완결된 net-R. 순수·결정론(같은 입력 → 같은 결과).
    """
    per_share_risk = entry_price - initial_stop
    if not (math.isfinite(entry_price) and math.isfinite(initial_stop)):
        raise ValueError(f"entry_price/initial_stop must be finite, got {entry_price!r}/{initial_stop!r}")
    if per_share_risk <= 0:
        raise ValueError(f"long per_share_risk must be > 0 (entry {entry_price} > stop {initial_stop})")
    if type(qty) is bool or not isinstance(qty, int) or qty < 1:
        raise ValueError(f"qty must be an int >= 1, got {qty!r}")

    initial_1r = qty * per_share_risk  # R 정규화 분모(진입 시점 동결 — add 무관·plan §11-6-4)
    # M-4 conviction 게이트는 resim 서 강제 OFF(fidelity 제약·adverse-first 동류): resim 은 forward bars
    # 만 있고 conviction 축(rvol/rsi/regime)을 재현 못 하므로 게이트 ON 이면 불타기가 영구 차단돼 레버
    # 측정이 불가. 따라서 **mechanical pyramiding 상한**을 모델한다(축 있는 라이브/shadow 는 게이트 활성).
    if manager is None:
        params = replace(params or ManageParams(), pyramid_conviction_gated=False)
    mgr = manager or PositionManager(params)

    pos: Position | None = Position(
        run_id=run_id, symbol=symbol, entry_price=entry_price, initial_stop=initial_stop,
        per_share_risk=per_share_risk, qty_initial=qty, qty_open=qty, current_stop=initial_stop,
        high_water_price=entry_price, state=PositionState.INITIAL_RISK, strategy_id=strategy_id,
        structure_lo=structure_lo, atr_at_entry=atr_at_entry, target_at_entry=target_at_entry,
    )

    legs: list[ResimLeg] = [ResimLeg(kind="entry", qty=qty, price=entry_price, reason="entry", bar_index=0)]
    net_total = 0.0
    gross_total = 0.0
    pyramid_adds = 0
    n_partials = 0
    exit_reason = "no_bars"
    closed_by = "no_bars"
    last_bar_index = 0

    for bar_index, bar in enumerate(forward_bars):
        if pos is None:
            break
        last_bar_index = bar_index
        added_this_bar = False  # 일봉 fidelity: bar 당 불타기 1회(신고가=확인된 일봉 강세·합성 tick 중복 add 방지)
        for tick in _ticks(bar):
            if pos is None:
                break
            data_ok = math.isfinite(tick)
            ctx = ManageContext(
                last_price=tick, data_ok=data_ok, bars_held=bar_index,
                # baseline: 축 None(현 브랜치 미소비·forecast OFF). day_high/low 는 무해(구조축=OFF).
                rvol=None, rsi=None, regime_state=None,
                vwap=None, day_high=bar.high, day_low=bar.low,
                # A2: replay 는 forward 일봉만 재현 — 보유 중 DART 호재 폴을 재현할 소스가 없다.
                # ∴ positive_catalyst_severity=None(기본·byte-inert). 라이브/shadow 는 매 패스 폴하나
                # resim 은 catalyst 축 미재현 = 정직한 fidelity 갭(§3-J lock·conviction 게이트 OFF 와 동류).
                # 동류 갭(S3-2·§3-J): live_swing_low 도 미설정(None) → M-L3 러너 구조 트레일 미재현(일봉
                # forward 로 분봉 스윙 저 재구성 불가 = 내재 한계) — 이 두 축의 효과 측정은 shadow 경로 의존.
            )
            res = mgr.manage(pos, ctx)
            action = res.action

            if action is PositionAction.ADD and res.add_qty >= 1:
                if added_this_bar:
                    # 이미 이 bar 에서 add 함 → 추가 add 는 skip(일봉 1회 cap)·high_water 만 래칫.
                    pos = replace(pos, high_water_price=res.new_high_water)
                    continue
                new_pos = _apply_add(pos, res.add_qty, tick)  # 첫 신고가 tick 에 체결(보수)
                if new_pos is not pos:  # psr<=0 방어 시 무변(honest skip) → _apply_add 가 판정
                    pyramid_adds += 1
                    added_this_bar = True
                    legs.append(ResimLeg(
                        kind="add", qty=res.add_qty, price=tick, reason="pyramid_add", bar_index=bar_index,
                    ))
                pos = new_pos
                continue

            if action is PositionAction.PARTIAL_EXIT and res.exit_qty >= 1:
                fill = res.exit_price if res.exit_price is not None else tick
                net = realized_net_krw(pos.entry_price, fill, res.exit_qty, cost)
                gross = (fill - pos.entry_price) * res.exit_qty
                net_total += net
                gross_total += gross
                n_partials += 1
                legs.append(ResimLeg(
                    kind="partial_exit", qty=res.exit_qty, price=fill, reason=res.reason,
                    bar_index=bar_index, realized_net_krw=net, realized_gross_krw=gross,
                ))
                if res.new_qty_open <= 0:
                    exit_reason, closed_by, pos = res.reason, "exit", None
                else:
                    pos = replace(
                        pos, qty_open=res.new_qty_open, current_stop=res.new_stop_loss,
                        high_water_price=res.new_high_water, state=res.new_state,
                    )
                continue

            if action is PositionAction.FULL_EXIT:
                fill = res.exit_price if res.exit_price is not None else tick
                # gap-through: stop_hit 은 exit_price=current_stop 반환. 스탑은 스탑가에 체결되나, bar 가 스탑
                # 아래로 **갭다운 시가**로 열렸으면 그 시가에 체결(장중 관통은 스탑가·갭만 시가 — bar.open 로 판정,
                # 저가로 과대손실 계상 금지). 기존 SignalPath.opens 갭 로직 미러.
                if res.reason == "stop_hit" and math.isfinite(bar.open) and bar.open < fill:
                    fill = bar.open
                net = realized_net_krw(pos.entry_price, fill, pos.qty_open, cost)
                gross = (fill - pos.entry_price) * pos.qty_open
                net_total += net
                gross_total += gross
                legs.append(ResimLeg(
                    kind="full_exit", qty=pos.qty_open, price=fill, reason=res.reason,
                    bar_index=bar_index, realized_net_krw=net, realized_gross_krw=gross,
                ))
                exit_reason, closed_by, pos = res.reason, "exit", None
                continue

            # P-RS / #20: RESCENARIO·PROMOTE 는 무체결이지만 structure/target/style/strategy 갱신.
            # 미반영 시 매 틱 동일 RESCENARIO 재발화 → time_stop 등 하위 분기 가로챔.
            if action is PositionAction.RESCENARIO:
                pos = replace(
                    pos,
                    current_stop=res.new_stop_loss,
                    high_water_price=res.new_high_water,
                    state=res.new_state,
                    target_at_entry=(
                        res.new_target_at_entry
                        if res.new_target_at_entry is not None
                        else pos.target_at_entry
                    ),
                    structure_lo=(
                        res.new_structure_lo
                        if res.new_structure_lo is not None
                        else pos.structure_lo
                    ),
                    strategy_id=(
                        res.new_strategy_id
                        if res.new_strategy_id is not None
                        else pos.strategy_id
                    ),
                )
                continue
            if action is PositionAction.PROMOTE_TO_SWING:
                pos = replace(
                    pos,
                    current_stop=res.new_stop_loss,
                    high_water_price=res.new_high_water,
                    state=res.new_state,
                    style_at_entry=res.new_style or "SWING",
                    strategy_id=(
                        res.new_strategy_id
                        if res.new_strategy_id is not None
                        else pos.strategy_id
                    ),
                )
                continue

            # HOLD / TRAIL: 무체결. high_water 래칫 + stop 상향(raise-only) + state 전이만 반영.
            pos = replace(
                pos, current_stop=res.new_stop_loss, high_water_price=res.new_high_water,
                state=res.new_state,
            )

    # forward 소진·잔량 open → 마지막 종가로 mark(호라이즌 청산·완결 net-R).
    # forward_bars 비었으면 진입만·미평가 → no_bars 유지(mark 안 함).
    if pos is not None and forward_bars:
        last_close = forward_bars[-1].close
        net = realized_net_krw(pos.entry_price, last_close, pos.qty_open, cost)
        gross = (last_close - pos.entry_price) * pos.qty_open
        net_total += net
        gross_total += gross
        legs.append(ResimLeg(
            kind="full_exit", qty=pos.qty_open, price=last_close, reason="open_marked",
            bar_index=last_bar_index, realized_net_krw=net, realized_gross_krw=gross,
        ))
        exit_reason, closed_by = "open_marked", "open_marked"

    net_r = net_total / initial_1r
    gross_r = gross_total / initial_1r
    return ResimResult(
        net_r=net_r, gross_r=gross_r, net_krw=net_total, initial_1r_krw=initial_1r,
        n_fills=1 + pyramid_adds, pyramid_adds=pyramid_adds, n_partials=n_partials,
        exit_reason=exit_reason, closed_by=closed_by, bars_held=last_bar_index,
        win=net_r > 0.0, legs=tuple(legs),
    )


def _apply_add(pos: Position, add_qty: int, price: float) -> Position | None:
    """ADD leg 을 관측가로 체결 모델링 + Position replace(총-1R 고정·raise-only) — shadow ``_apply_pyramid_add``
    기하 미러(SSOT = pyramid_new_stop). psr<=0(스탑이 신규 평단 이상)이면 무변(honest skip·decider 가드가 이미 차단)."""
    old_qty = pos.qty_open
    new_qty = old_qty + add_qty
    new_avg = (pos.entry_price * old_qty + price * add_qty) / new_qty
    total_1r = pos.total_1r_krw  # 첫 추가 시 원 진입 파생값(initial_stop 재앵커 前 캡처)
    new_stop = pyramid_new_stop(new_avg, total_1r, new_qty, pos.current_stop)
    per_share_risk = new_avg - new_stop
    if per_share_risk <= 0:
        return pos  # 무변(추가 불가·Position 계약 위반 방어)
    return replace(
        pos, entry_price=new_avg, initial_stop=new_stop, per_share_risk=per_share_risk,
        qty_open=new_qty, current_stop=new_stop, high_water_price=max(pos.high_water_price, price),
        qty_added_total=pos.qty_added_total + add_qty, pyramid_count=pos.pyramid_count + 1,
        last_add_qty=add_qty,
        total_1r_frozen=(pos.total_1r_frozen if pos.total_1r_frozen is not None else total_1r),
    )
