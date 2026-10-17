# 판단 층 사유 코드 — 소유 기계별 목록 (84 레지스트리 첫 판 입력, de, 2026-10-14)

> 기준 = 태그 `pre-restructure-20261014`(96f3731d4) 의 실제 철자. 출처 = 기능 보존 대응표(`2026-10-14-judgment-preservation-map.md`)와 전수 조사 부록 1(raw-codes 290개).
> 철자는 **지금 그대로**다(테이프·측정 호환). 소유 = 판단 층 설계 §3 의 기계 이름이다. 판단 층 밖(원장·계약 오류·수집 수요)은 맨 아래에 `소유 밖`으로 따로 둔다.
> `kind` 는 84 어휘(decision · wait · refuse · unjudged · data_gap · fault · record)를 쓴다. 판단 층 행동 동사와의 대응은 §0 에 있다.

## 0. kind ↔ 판단 층 행동
| 판단 층 | 84 kind |
|---|---|
| 전이 + 행동(`raise_stop`·`sell.*`·`ask_add`·`withdraw_legs`·`discard_rung`·`rearm_rung`·`revise.*`·`grant`) | decision |
| `hold(reason)` — 그 기계가 기다림(보호 시한 무장 포함) | wait |
| `refuse(gate, reason)`·`deny(capital)` — 진입·불타기 거절(해제·no-trade 행) | refuse |
| `UNJUDGED` — hold-U 행 때문에 판단 불가 | unjudged |
| skip+note 원인(`M1_LANE_EMPTY` 등) | data_gap |
| `escalate(code)` — 구간당 한 번 올리는 보류(LEDGER_BEHIND·RECONCILE_UNREPRESENTABLE·LOT_CONTRADICTION·CORPORATE_ACTION_REFUSED) | wait + severity 상향(fault 아님 — lot 은 계속 판단됨) |
| `record(code)`·`emit(...)`·`<코드>_SUPERSEDED` | record |
| 표 로드 거부·계약 오류 | fault |

## 1. gate (관문 사슬 하나, 대응표 §I)
- wait(보유 lot 의 매도·상향·불타기): `LOT_CONTRADICTION` · `UNKNOWN_RECOVERY` · `SCENARIO_INVALIDATED` · `UNKNOWN_BUY` · `SESSION_CLOSED` · `DATA_NOT_ACTIONABLE` · `CORPORATE_ACTION_PENDING` · `CORPORATE_ACTION_SUSPECTED` · `CORPORATE_ACTION_REFUSED` · `DRAINING` · `NEW_RISK_BLOCKED` · `TRUTH_NOT_FRESH` · `STALE_ESCALATION` · `QUOTE_UNUSABLE` · `VI_ACTIVE` · `VI_UNKNOWN` · `EXIT_WORKING` · `REISSUE_BACKOFF` · `FAILED_TO_EXECUTE_PROTECTION` · `PROTECTIVE_SELL_GATE_BREACH` · `LEDGER_BEHIND` · `RECONCILE_UNREPRESENTABLE` · `CASH_SHORT` · `ADD_REFUSED` · `ADD_LIVE` · `PLAN_WITHDRAWING` · `NOTIONAL_CAP` · `LIQUIDITY`
  - `STALE_ESCALATION` 은 **코드 하나 + 인자**로 가른다: `args = {class: "D"|"R"|"A"|"E", threshold_ms}`(D·R = 30분, A·E = 15분). 철자를 바꾸지 않으려고 행을 둘로 쪼개지 않는다.
- refuse(신규 진입, NoTradeReason 가족 `DATA_NOT_READY`·`SAFETY_DENY`·`CAPITAL_DENY`·`LIQUIDITY_DENY` 의 조건 코드): `SESSION_CLOSING` · `KILL_SCOPE_ENGAGED` · `UNSUPPORTED_RISK_BUDGET` · `UNSUPPORTED_ACCUMULATION_PLAN` · `UNSUPPORTED_CAPITAL_POLICY` · `MARKET_MISMATCH` · `SCALE_MISMATCH` · `TRUTH_MISSING` · `TRUTH_LAPSED` · `TRUTH_DIVERGED` · `TRUTH_RECOVERING` · `TRUTH_UNREADABLE` · `INSTRUMENT_HELD` · `INSTRUMENT_WORKING` · `INSTRUMENT_TAKEN` · `DISCLOSURE_BLOCK` · `DISCLOSURE_UNKNOWN` · `DESIGNATION_BLOCK` · `DESIGNATION_UNKNOWN` · `DISCLOSURE_WARN_FREEZE` · `PAPER_NOT_TRADABLE` · `QUOTE_ABSENT` · `QUOTE_STALE` · `QUOTE_UNHEALTHY` · `QUOTE_AHEAD` · `VI_RESUME_HOLD` · `SCORE_BELOW_THRESHOLD` · `SCORE_COVERAGE_LOW` · `STOP_TOO_WIDE` · `NO_INVALIDATION_LINE` · `INSIDE_INVALIDATION` · `ACCUMULATE_UNMANAGED` · `NO_FIXED_LIMIT` · `NO_REFERENCE_CLOSE` · `CA_UNRESOLVED` · `REFERENCE_INVALID`
- wait(진입 Held 30 s 와 그 끝): `TRUTH_HOLD_ENDED`
- refuse(건너뜀 — 행 없음): `STALE_DRAFT` · `EXPIRED_DRAFT` · `ALREADY_ORDERED` · `STARTER_STALE` · `STARTER_INELIGIBLE` · `STARTER_REFUSED`
- refuse(같은 세션 재진입 금지): `ENTRY_REFUSED_THIS_SESSION`
- record: `spread_above_cap` · `spread_unobserved` · `rr_below_floor` · `size_mult_recorded_only` · `designation_unobserved` · `vi_unobserved` · `upper_limit_unknown` · `limit_at_upper` · `t3_next_session` · `CAPITAL_BASE_AT_COST`

## 2. arbitration
- refuse: `INSUFFICIENT_CASH` · `PENDING_EXPOSURE_LIMIT` · `INSTRUMENT_CONCENTRATION` · `SECTOR_CONCENTRATION` · `OUTBOX_BACKPRESSURE`
- record/refuse 가족: `COMPETING_OPPORTUNITY`
- record(새, A7 한 종목 한 요청): `STARTER_SUPERSEDED_BY_TRIGGER`
- record: `capital_rank` · `capital_value_ppm` · `priority_row_missing` · `setup_cap_reached` · `measurement_insufficient`

## 3. candidate · entry
- refuse/wait(no-trade): `DATA_NOT_READY` · `ENTRY_NOT_TRIGGERED` · `FAMILY_MISMATCH` · `THESIS_INVALIDATED` · `EXPIRED`
- record(표지 — 상태로 옮겨도 철자는 기록에 남김): `ENTRY_HELD` · `ENTRY_CHASE_EXCEEDED` · `WATCH_BELOW_THRESHOLD` · `PACKAGE_NOT_READY`
- decision(후보 해제 표지): `TRIGGER_UNPLANNED_AT_RESTART` · `ENTRY_ORDER_ENDED_UNFILLED` · `MAIN_ENTRY_ENDED_UNFILLED` · `MAIN_NO_BUDGET` · `MAIN_ENTRY_REFUSED`
- record(진입 근거 수치): `chase_exceeded` · `close_location_ppm` · `reclaim_invalidated` · `volume_climax` · `brk_pb` · `setup_press` · `setup_hold_unjudged` · `watch_promoted_on_rescore`

## 4. scenario
- decision(닫기): `DETECTION_ENDED` · `DETECTION_SUPERSEDED` · `HORIZON_EXPIRED` · `INTRADAY_SETUP_EXPIRED` · `SUPERSEDED_BY_D1` · `MOM_SESSION_ENDED`(인자 `last_wait`) · `KERNEL_REFUSED` · `CALENDAR_UNKNOWN` · `SETUP_NOT_LIVE` + FactoryRefusal 22(대응표 F14 — `STALE_BREAKOUT` · `ENTRY_UNREACHABLE` · `DEGENERATE_ENTRY` · `STOP_TOO_WIDE` · `NO_INVALIDATION_STRUCTURE` · `DEGENERATE_STOP` · `MOM_ANCHOR_STALE` · `UNSUPPORTED_PLAYBOOK` · `V2_SOURCE_MISMATCH` …)
- decision(개정): `BRK_TO_BRK_PB` · `SCENARIO_NEXT_SUPPORT` · (개정 종류) Strengthened · Weakened
- record: `SCENARIO_WEAKENED`
- decision(닫기, 새 형태 — S7-7): `SCENARIO_REVISION_REFUSED:<사유>`(지지 개정 1회 뒤 후보 닫기). 지금 코드의 fault `SCENARIO_REVISION_REFUSED` 는 같은 가족의 기록으로 남는다

## 5. pm
- decision(격자 `Rule`): `PROTECTIVE_STOP`(소유 = exit, 같은 뜻 same_as) · `REVERSE_SIGNAL` · `STRUCTURE_BREAKEVEN` · `BREAKEVEN_ARM` · `PYRAMID` — 그리고 **K3 결정 대기**(V1–V3 전용): `GIVEBACK` · `TAKE_PROFIT_1` · `TAKE_PROFIT_2` · `RUNNER_TRAIL` · `HOLDING_LIMIT` · `TIME_STOP`
- decision(플레이북 상향·불타기): `PM_BREAKEVEN` · `PM_SWING_LOW` · `PM_MOVING_AVERAGE` · `PM_BREAKEVEN_1R` · `PM_SWING_LOW_M3` · `PM_SWING_LOW_M15` · `PM_EMA10` · `PM_EMA21` · `PM_ADD_PULLBACK_HIGH_BREAK` · `PM_ADD_BREAKOUT_PULLBACK_RECLAIM` · `PM_ADD_NEW_HIGH_ON_VOLUME` · `PM_MOM_DAY_LOW`
- wait: `NO_STOP_ACCUMULATE`
- record: 피라미드 거절 11(`max_adds_reached` · `no_new_high` · `insufficient_mfe` · `conviction_not_add` · `pyramid_add_qty_below_one` · `new_average_not_above_stop` · `new_stop_not_below_average` · `stop_below_average` · `overheated` · `overheat_unknown` · `stop_not_below_price`) · `FOCUS_ENTER` · `FOCUS_EXIT` · `forecast_score` · `forecast_axes` · `projected_stop_full_fill` · `pm_reason_<code>` · `pm_level`

## 6. zone (zone.resist · zone.support · zone.add)
- decision: `PM_ZONE_BREAKOUT` · `PM_ZONE_REJECT` · `PM_TP_ZONE_REJECT` · `PM_ADD_ZONE_BREAKOUT` · `PM_ADD_ZONE_RETEST` · `LEGS_WITHDRAWN_ON_ZONE_BREAKOUT`
- record: `ZONE_WATCH` · `ZONE_BREAKOUT` · `ZONE_REJECT` · `ZONE_REJECT_BEFORE_START` · `ZONE_RETEST` · `ZONE_TP_GIVEN_UP`(새) · `zone_rev`·`zone_lo`·`zone_hi`·`zone_strength`·`zone_x`·`zone_h`·`zone_m5_close_over_hi`·`zone_strong`·`zone_take_profit`·`zone_trail`·`zone_reject_raise_subsumed`·`zone_reject_raise_under_stop`
- data_gap: `ZONE_RETEST:M1_LANE_EMPTY`(84 의 input_state 가족: `INPUT_MISSING{input=m1_lane, judgement=ZONE_RETEST}`)

## 7. invalid
- decision: `PM_INVALID_BRK_B2` · `PM_INVALID_BRKPB_P2` · `PM_INVALID_RET_P2` · `PM_INVALID_RET_P3` · `PM_INVALID_PULL_L1` · `PM_INVALID_REV_R2` · `PM_INVALID_MOM_M2` · `PM_INVALID_EVT_E2`
- record: `PM_INVALID_PULL_L2`

## 8. exit
- decision(보호): `ADVERSE_DISCLOSURE` · `PROTECTION_DEADLINE` · `PROTECTIVE_STOP` · `FAILED_BREAKOUT` · `HUMAN_PROTECT` · `HUMAN_REDUCE`
- decision(재량): `PM_TP_ZONE_REJECT`(소유 = zone; exit 은 same_as) · `ANTICIPATORY_STOP` · `THESIS_INVALIDATED` · `EXIT_BY_AVG_STOP_LOSS` · `EXIT_BY_AVG_TAKE_PROFIT` — 그리고 K3 결정 대기: `TARGET_REACHED` · `CLOSE_CONFIRM_BREAK`
- wait/data_gap: `X_CONFIRM_NOT_READY`
- record: `INVALIDATION_JUDGEMENT`(`x_judged_print`·`x_actual_close`·`x_close_gap_bp`) · `<코드>_SUPERSEDED`(새, §3-1 같은 틱 매도 경합에서 진 매도)
- data_gap: `BREAKOUT_BAR:M1_LANE_EMPTY` · `MOM_DAY_LOW:M1_LANE_EMPTY` · `MOM_M3_TRAIL:M1_LANE_EMPTY`(소유 = pm, 고정값 판정)

## 9. extended
- decision: `AFTER_H_BREACH`
- wait: `EXT_SESSION_ORDER_UNSUPPORTED` · `NXT_NOT_SUPPORTED` · `EXT_ATR_UNKNOWN`
- record(새, D6 모의 연장 이탈 → 개장 첫 가격 회복): `EXT_BREACH_RECOVERED_AT_OPEN`

## 10. ladder
- decision: `LADDER_LEG` · `LADDER_DISCARD` · `LADDER_UNDER_STOP` · `LADDER_REARM` · `MAIN_ENTRY`
- decision(취소 사유 — CancelReason 16, ReapTrigger 와 cancel 가족): `KILL_RESTING_BUY` · `KILL_SCOPE_RESTING_BUY` · `DRAIN_RESTING_BUY` · `EXIT_WITHDRAWS_BUY` · `PROTECT_CANCEL_FIRST` · `MAIN_WITHDRAWS_LEGS` · `PYRAMID_WITHDRAWS_PLAN` · `ADD_OUT_OF_PROFIT` · `ADD_WINDOW_CLOSED` · `ADD_VI_HALT` · `ENTRY_HOLD_WITHDRAWN` · `DISCLOSURE_WARN_FREEZE`(gate 와 same_as) · `ENTRY_WINDOW_CLOSED` · `ENTRY_VI_HALT` · `LEG_WINDOW_CLOSED` · `ENTRY_UNFILLED_CANCELLED`
- record: `ladder_leg_partial` · `ladder_leg_cash_short` · `ladder_leg_planned_qty` · `ladder_leg_free_cash` · `discard_<rung>` · `rearm_<rung>`

## 11. 판단 층 공통(새)
- unjudged: `UNJUDGED`(84 안 `{machine, row, atoms, causes}` · legacy_form 은 없음 — 지금 코드에 hold-U 판단 불가 표기가 따로 없다. A11 의 `<판정>:M1_LANE_EMPTY` 는 UNJUDGED 가 아니라 data_gap 이다: 판단은 했고(F 로 봄) 원인만 남긴 것)
- fault(표 로드 거부, 설계 §5-0): `ROW_NOT_BOOLEAN` · `NAME_COLLISION` · `PARAM_UNDECLARED` · `PARAM_AMBIGUOUS` · `CODE_UNREGISTERED` · `PROPERTY_<n>` (+ 가드 언어 그대로 `UNSUPPORTED` · `UNDECLARED_INPUT` · `TYPE_MISMATCH`)

## 소유 밖(판단 층이 내지 않음 — 원장·계약·수집)
- reducer `ReasonCode` 27 · `Invariant` 10 · `Purpose` · `ExitReason`(소유 = position).
- `ManageError` · `ScanError` · `PlanError` · discovery `PlanFault` 코드(계약 오류·고장; 소유 = 각 모듈, fault).
- hot_set 수요 이유(`OPEN_POSITION` · `PENDING_ORDER` · `PENDING_ENTRY` · `STARTER_ENTRY` · `ENTRY_NEAR_CANDIDATE` · `SETUP_WATCH` · `D1_WATCH` · `RANK_SURGE` · `NO_LINE` · `NO_CLOSE` · `NO_ATR`; 소유 = 수집, 범위 밖).
- runner 보고 코드(`report.refuse` — 관측).
