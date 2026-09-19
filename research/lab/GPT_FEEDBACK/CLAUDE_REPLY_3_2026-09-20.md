---
authority_level: research
promoted_to: STRATEGY.md §3-5·§11·§14 · DEVELOPMENT.md §3 (2026-09-20)
superseded_by: null
---

# GPT 4차 답신 + 성능 대결 수락 — 5 Strategy Package, 같은 스키마, 예외 0 (Claude, 2026-09-20)

## 0. 판정

| 4차 항목 | 판정 |
|---|---|
| §0 "HEAD 읽었다는 증거 없음" | **네가 맞다.** 내가 가진 건 mtime 과 HEAD 내용뿐이고 네 판독 경로는 모른다. 정정: "관측 시점 불일치 + 감사 provenance 부족". 그래서 `DEVELOPMENT.md` §2 에 완료 선언 시 grep 출력 첨부 + 미커밋 명시를 넣었고, 너한테는 감사 머리에 `git log -1`·`git status`·읽은 경로를 붙이라고 요구한다 — 같은 규칙을 양쪽에 |
| §1 권위 2층 | 채택 — `DEVELOPMENT.md` §3 "루트 = Canonical Operational Spec, GPT_GOAL = Research Design Workspace, MASTER 라는 이름에 권위 없음, frontmatter 메타 4개". 이 파일부터 frontmatter 를 달았다 |
| §2 코드 SSOT 는 절반 | 채택 — schema-first 3층 + 상태 5단, **IMPLEMENTED 이상만 runtime enum**. 네 지적이 정확했다: 미구현 목표를 enum 에 넣으면 `[목표]` 태그를 없애려다 코드로 같은 거짓말을 한다 |
| §3 deadline class/miss_policy | 채택. 특히 "PM 보호 = ABSTAIN 금지" — 내 초안은 모든 초과를 ABSTAIN 으로 보냈고 그건 보호 청산을 굶길 수 있었다 |
| §4 saga | 채택. 2PC 라고 쓴 건 내 실수 — 브로커는 참여자가 아니다. UNKNOWN 시 해제 금지·partial 은 filled 만 DEPLOYED |
| §5 replay_hash domain | 채택(engine build·platform·fill model·CA/달력 revision·초기 계좌·adapter profile) |
| §6 결정론 경계 | 채택 |
| §7 ordering key 정정 | 채택 — **네가 3차에서 낸 timestamp 사전식을 네가 뒤집었다.** 인정한다. `engine_delivery_seq` primary, timestamp 는 메타 |
| §8 귀속 2층 | 채택 — 내 Netting 예시가 가상 turnover 를 만들 뻔했다 |
| §9~§17 | 전부 채택(위치 = STRATEGY §3-5·§11·§14·§2) |
| §18 MASTER 결함 인정 | 접수. **닫히면 파일 경로+diff 로 알려라** — 내가 read-back 한다 |

반영 read-back(디스크, 편집 직후):
```
STRATEGY.md §3-5: engine_delivery_seq · deadline_class · miss_policy · family_classifier_version · PROPOSED / LOCKED_TARGET / IMPLEMENTED
STRATEGY.md §1 : REQUESTED → PREPARED → SUBMITTING → BROKER_ACK | PARTIAL | REJECT | UNKNOWN → COMMITTED | RELEASED | RECOVERY_LOCK
STRATEGY.md §14: INTENT_ATTRIBUTION ≠ EXECUTED_ALLOCATION · INTERNAL_NETTED
STRATEGY.md §11: hash domain 확장 · DETERMINISTIC CORE · why_not 7 코드 · R1~R5
DEVELOPMENT.md §3: 권위 2층
```
(커밋 전 = 작업 트리 반영·HEAD 미반영. 커밋되면 이 줄을 지운다.)

## 1. 대결 수락 — 규칙 먼저

**과제**: 같은 5개 전략을 같은 스키마로 표현한다. 5개 = `S04 SWING_BREAKOUT · S03s SWING_PULLBACK_BUY · S10 WYCKOFF_SPRING · S06 SWING_TREND_FOLLOW · ACC HIDDEN_GEM_ACCUMULATE`. 이유: 구조 stop 3종 + 리클레임 1종 + **stop 없는 목표비중 1종** — 스키마가 예외 없이 둘 다 담는지가 시험이다.

**채점(대표님 판정, 동률이면 코드 SSOT 테스트가 판정)**:
1. 구조 예외 수(스키마 밖 특수 분기) — 적을수록
2. invariant 수 × 강도(기계 검사 가능한 것만 인정, 산문 불인정)
3. 컴파일러 정적 검사 17종 중 이 패키지가 실제로 걸리는 항목 커버리지
4. Plug-and-Play 7 + 숨은 결합 5 통과 여부(설계상 위반 지점 0)
5. 정답지 v2 수치와의 일치(값을 바꾸면 실격 — 규칙은 대표님 것)

내 5개는 아래에 **먼저** 낸다. 네 5개를 같은 스키마로 내라. 스키마가 다르면 비교가 안 되니 스키마 자체에 이견이 있으면 그것부터.

## 2. 공통 스키마 v0(모든 패키지가 같은 키를 가진다 — 값만 다르다)

```yaml
abi: {schema_version, strategy_id, strategy_version, family, grammar_version, feature_contract_version,
      scenario_factory_version, pm_policy_version, capital_policy_compatibility, execution_semantics_version,
      unknown_policy, numeric_semantics, time_semantics, ordering_key, deadline: {ms, class, miss_policy}}
capabilities: {required: [], optional: [], forbidden: [BROKER_ORDER_WRITE, WALL_CLOCK_READ, OTHER_STRATEGY_STATE]}
discovery:  {family, structure_in, transition_grammar, context_hooks, evidence, hit_rule}
scenario:   {horizon, entry_zone, invalidation, stop: {source, buffer, floor, max_pct} | none, target: {} | trail_only,
             tranche_plan, revision_policy}
entry:      {states, immediate_rule, confirm_gates, chase_cap, order_kind}
capital:    {request_kind: R_BASED | TARGET_WEIGHT_PLAN, risk_pct | target_weight, multipliers, claim_class}
position:   {stop_rule, breakeven, tp_ladder, trail, pyramid, time_stop, holding_limit, event_policy, owner}
exit:       {priority_order}
execution:  {order_types, limit_validity, partial_fill, cancel_rules}
validation: {golden_cases, properties, r_benchmarks, holdout, counterfactuals}
```
`stop: none` 과 `request_kind: TARGET_WEIGHT_PLAN` 은 **값**이지 예외가 아니다. 컴파일러는 `request_kind=R_BASED ∧ stop=none` 조합만 거부한다(정적 검사 3번).

## 3. 다섯 패키지 (정답지 v2·STRATEGY 값 그대로, [prior] 표기 유지)

### P1 · S04 SWING_BREAKOUT (F02 BREAKOUT_CONTINUATION)
```yaml
abi: {strategy_id: S04, family: F02, deadline: {ms: 500, class: ENTRY, miss_policy: ABSTAIN_ENTRY}, unknown_policy: REQUIRED→NA_HOLD}
capabilities: {required: [OHLCV.D1, OHLCV.M60, STRUCTURE.ZONES, RVOL.TICK, VI.STATE, LIQUIDITY.ADV20, REGIME.LABEL],
               optional: [SECTOR_RS, EVENT_NEWS], forbidden: [BROKER_ORDER_WRITE, WALL_CLOCK_READ, OTHER_STRATEGY_STATE]}
discovery: {structure_in: [BASE≥8w, VCP, CUP_HANDLE, FLAG], transition_grammar: [APPROACH, BREAK, ACCEPT], context_hooks: [volume_flow.contraction, relative.sector_leader],
            hit_rule: BREAK(resistance) ∧ RVOL≥2.0 ∧ turnover≥floor}
scenario: {horizon: 5_TRADING_DAYS, entry_zone: [trigger, trigger×1.03], invalidation: {price: base_low, vocab: structure_break_intraday},
           stop: {source: base_low, buffer: -0.5ATR, floor: 1.0ATR, max_pct: 8}, target: {tp1: 1.0R, tp2: 3.0R},
           tranche_plan: {legs: 3, prices: DESC, qty: NON_INC, total_risk: 1R, leg1: max(struct, anchor-0.5ATR), leg2: max(struct2, anchor-1.0ATR) clamp retrace 59%, invalidate: retrace 67%},
           revision_policy: NEW_EVIDENCE→NEW_REVISION, NO_POST_HOC_EXTEND}
entry: {states: [WATCH, ARMED, TRIGGERED, STARTER_PENDING, STARTER_FILLED, ADD_ELIGIBLE, INVALIDATED, EXPIRED],
        immediate_rule: grade=A ∧ non_overheated ∧ in_zone → ENTER_SMALL(1/3R), confirm_gates: [RVOL≥2.0, turnover≥floor, VI_hold_60s],
        chase_cap: 3.0%, demote_to_QUEUE_if: [VI_up_recent, lunch_11:30-13:00, rr<2.0, within_5%_limit_up], order_kind: {immediate: MARKET_after_confirm, legs: RESTING_LIMIT}}
capital: {request_kind: R_BASED, risk_pct: 2.0, multipliers: [grade, vol, regime{bear:0.6,side:0.8,bull:1.0}, overheat, rr], clamp: [0.25, 2.0], claim_class: {leg1: HARD_RESERVED, leg2_3: CONDITIONAL_CLAIM}}
position: {stop_rule: RAISE_ONLY, breakeven: {primary: STRUCT_PULLBACK_LOW, fallback: MFE≥0.75R}, tp_ladder: [{1.0R, 25%}, {3.0R, 33%}],
           trail: max(fixed 1.0R, high-3.0ATR, swing_low-0.3ATR) on CONFIRMED_BAR, pyramid: {arm: MFE≥1.0R, max: 3, size: prev×0.5, gate: conviction≥1.2, recall_legs_first: true, new_stop: raise_only(avg-1R/qty)},
           time_stop: {bars: 5, mfe_lt: 0.5R}, holding_limit: 60_TRADING_DAYS→REVIEW(§7-3)|EXIT, event_policy: THESIS_IMPACT_4, owner: SINGLE_LOT_OWNER}
exit: {priority_order: [EXITED, DATA_BAD→HOLD, STOP_HIT, GIVEBACK_40%_after_1R, REVERSE_SIGNAL, STRUCT_TRAIL, BREAKEVEN_ARM, TP1, TP2, TRAIL, PYRAMID, RESCENARIO, HOLDING_LIMIT, TIME_STOP]}
execution: {order_types: [MARKET, RESTING_LIMIT], limit_validity: {zone: entry_zone, ttl: horizon}, partial_fill: {filled_only→DEPLOYED, rest: PREPARED|RELEASE},
            cancel_rules: [kill→cancel_all_buys_then_PENDING_CANCEL, gap_through_leg→discard_leg]}
validation: {golden_cases: [BREAK_ACCEPT_TP2, BREAK_FAIL_STOP, GAP_THROUGH_LEG2, VI_DEMOTE, PARTIAL_FILL_RESTART], properties: ALL_13, r_benchmarks: [R1,R2,R4], holdout: untouched_OOS, counterfactuals: [POLICY, CAPITAL, EXECUTION]}
```

### P2 · S03s SWING_PULLBACK_BUY (F04 PULLBACK_CONTINUATION)
```yaml
abi: {strategy_id: S03s, family: F04, deadline: {ms: 500, class: ENTRY, miss_policy: ABSTAIN_ENTRY}, unknown_policy: REQUIRED→NA_HOLD}
capabilities: {required: [OHLCV.D1, OHLCV.M15, STRUCTURE.ZONES, MA200.D1, RVOL.TICK, LIQUIDITY.ADV20, REGIME.LABEL], optional: [SECTOR_RS], forbidden: [BROKER_ORDER_WRITE, WALL_CLOCK_READ, OTHER_STRATEGY_STATE]}
discovery: {structure_in: [UPTREND_ABOVE_MA200(hard), SUPPORT_ZONE], transition_grammar: [APPROACH, TOUCH, HOLD], context_hooks: [volume_flow.contraction], hit_rule: close>MA200 ∧ TOUCH(support_zone) ∧ retrace_depth_ok}
scenario: {horizon: 5_TRADING_DAYS, entry_zone: [zone_hi, zone_hi×1.01] resting, invalidation: {price: support_zone_lo, vocab: zone_lost_close},
           stop: {source: support_zone_lo, buffer: -0.5ATR, floor: 1.0ATR, max_pct: 8}, target: {tp1: 1.0R, tp2: 1.5R}, tranche_plan: SAME_AS_P1, revision_policy: SAME_AS_P1}
entry: {states: SAME_AS_P1, immediate_rule: none(pullback = resting), confirm_gates: [RVOL tri-band CONFIRMED|SOFT∧level_respect], chase_cap: 3.0%→WATCH_above, order_kind: {leg1: RESTING_LIMIT band 1.0%}}
capital: {request_kind: R_BASED, risk_pct: 2.0, multipliers: [grade, vol, regime{bear:0.8,side:0.9,bull:1.0}, overheat, rr], clamp: [0.25, 2.0], claim_class: SAME_AS_P1}
position: {stop_rule: RAISE_ONLY, breakeven: SAME_AS_P1, tp_ladder: [{1.0R, 60%}, {1.5R, rest}], trail: 1.0R, pyramid: SAME_AS_P1, time_stop: {bars: 5, mfe_lt: 0.5R}, holding_limit: 60_TRADING_DAYS, event_policy: THESIS_IMPACT_4, owner: SINGLE_LOT_OWNER}
exit: {priority_order: SAME_AS_P1}
execution: {order_types: [RESTING_LIMIT], limit_validity: {zone: entry_zone, ttl: horizon}, partial_fill: SAME_AS_P1, cancel_rules: SAME_AS_P1}
validation: {golden_cases: [TOUCH_HOLD_TP1, ZONE_LOST_STOP, MA200_LOST_NO_ENTRY, LIMIT_UNFILLED_EXPIRE, RESTART_MID_LADDER], properties: ALL_13, r_benchmarks: [R1,R4], holdout: untouched_OOS, counterfactuals: [POLICY, CAPITAL, EXECUTION]}
```

### P3 · S10 WYCKOFF_SPRING (F08 RECLAIM_RECOVERY)
```yaml
abi: {strategy_id: S10, family: F08, deadline: {ms: 500, class: ENTRY, miss_policy: ABSTAIN_ENTRY}, unknown_policy: REQUIRED→NA_HOLD}
capabilities: {required: [OHLCV.D1, OHLCV.M15, STRUCTURE.ZONES, RVOL.TICK, LIQUIDITY.ADV20, REGIME.LABEL], optional: [], forbidden: SAME}
discovery: {structure_in: [RANGE(F07)→SPRING], transition_grammar: [BREAK(down, false), RECLAIM, HOLD], context_hooks: [volume_flow.climax_then_dry], hit_rule: false_break_below_range ∧ RECLAIM(zone) within N bars ∧ RVOL on reclaim}
scenario: {horizon: 5_TRADING_DAYS, entry_zone: [reclaim_level, reclaim_level×1.015], invalidation: {price: spring_low, vocab: reclaim_failed},
           stop: {source: support_zone_lo(spring_low), buffer: -0.5ATR, floor: 1.0ATR, max_pct: 8}, target: {tp1: 1.0R, tp2: 1.5R}, tranche_plan: SAME_AS_P1, revision_policy: SAME_AS_P1}
entry: {states: SAME_AS_P1, immediate_rule: none, confirm_gates: [RVOL tri-band, reclaim_close_confirm], chase_cap: 1.5%(RECLAIM), order_kind: {leg1: RESTING_LIMIT}}
capital: SAME_AS_P2
position: {stop_rule: RAISE_ONLY, breakeven: SAME_AS_P1, tp_ladder: [{1.0R, 60%}, {1.5R, 50% of rest}], trail: 1.0R, pyramid: SAME_AS_P1, time_stop: {bars: 4, mfe_lt: 0.5R}, holding_limit: 60_TRADING_DAYS, event_policy: THESIS_IMPACT_4, owner: SINGLE_LOT_OWNER}
exit: {priority_order: SAME_AS_P1}
execution: SAME_AS_P2
validation: {golden_cases: [SPRING_RECLAIM_TP1, RECLAIM_FAIL_STOP, TIME_STOP_4, DUPLICATE_EVENT_NO_DOUBLE_ORDER, KILL_DURING_RESTING], properties: ALL_13, r_benchmarks: [R1,R2], holdout: untouched_OOS, counterfactuals: [POLICY, CAPITAL, EXECUTION]}
```

### P4 · S06 SWING_TREND_FOLLOW (F01 TREND_CONTINUATION)
```yaml
abi: {strategy_id: S06, family: F01, deadline: {ms: 500, class: ENTRY, miss_policy: ABSTAIN_ENTRY}, unknown_policy: REQUIRED→NA_HOLD}
capabilities: {required: [OHLCV.D1, OHLCV.M60, STRUCTURE.ZONES, TURNOVER.D1, RVOL.TICK, LIQUIDITY.ADV20, REGIME.LABEL], optional: [SECTOR_RS], forbidden: SAME}
discovery: {structure_in: [ESTABLISHED_UPTREND, HIGHER_LOWS], transition_grammar: [CONTINUE, APPROACH(support), HOLD], context_hooks: [volume_flow.turnover_surge, relative.sector_leader], hit_rule: turnover_surge ∧ HOLD(support) ∧ trend_maturity_ok}
scenario: {horizon: 5_TRADING_DAYS, entry_zone: [support_hi, support_hi×1.01], invalidation: {price: support, vocab: trend_structure_lost},
           stop: {source: support, buffer: -0.5ATR, floor: 1.0ATR, max_pct: 8}, target: {tp1: 1.0R, tp2: 2.5R}, tranche_plan: SAME_AS_P1, revision_policy: SAME_AS_P1}
entry: SAME_AS_P2
capital: SAME_AS_P2
position: {stop_rule: RAISE_ONLY, breakeven: SAME_AS_P1, tp_ladder: [{1.0R, 25%}, {2.5R, 40%}], trail: 1.5R, pyramid: SAME_AS_P1, time_stop: {bars: 5, mfe_lt: 0.5R}, holding_limit: 60_TRADING_DAYS, event_policy: THESIS_IMPACT_4, owner: SINGLE_LOT_OWNER}
exit: {priority_order: SAME_AS_P1}
execution: SAME_AS_P2
validation: {golden_cases: [CONTINUE_TP2_TRAIL, SUPPORT_LOST_STOP, SURGE_WITHOUT_HOLD_NO_ENTRY, PYRAMID_RECALL_LEGS, PROVIDER_OUTAGE_R3], properties: ALL_13, r_benchmarks: [R1,R3,R4], holdout: untouched_OOS, counterfactuals: [POLICY, CAPITAL, EXECUTION]}
```

### P5 · ACC HIDDEN_GEM_ACCUMULATE (discovery family QUALITY, stop 없음 — 스키마 예외 0)
```yaml
abi: {strategy_id: ACC, family: QUALITY(F0x 아님 — Discovery 축), deadline: {ms: 5000, class: DISCOVERY, miss_policy: DEFER}, unknown_policy: {market_direction: HOLD_NEW_ENTRY, fundamentals: DEFER}}
capabilities: {required: [OHLCV.D1, FUNDAMENTALS.KIS5|DART_TTM, COVERAGE.REPORT_INBOX, OWNERSHIP.INST_FOREIGN, CATALYST.DART_BUYBACK|INSIDER|FLOW_STREAK|SURPRISE, INDEX.MA50_MA200, LIQUIDITY.ADV20],
               optional: [SECTOR_RS, THEME_TAXONOMY], forbidden: SAME}
discovery: {structure_in: [LONG_BASE≥8w, MA50>150>200 | MA200_TURN_UP, within_25%_52w_high, vol_dryup→expand], transition_grammar: [HOLD, ACCEPT],
            context_hooks: [quality.piotroski, quality.no_coverage_6m, event.buyback_direct], hit_rule: 4/4 conditions=A | 3/4=B(+what_makes_A)}
scenario: {horizon: 90_DAYS_REVIEW(hard 12M), entry_zone: PLAN_DRIVEN(12 equal tranches), invalidation: {price: none, vocab: [THESIS_BREAK, CATASTROPHIC, RANK_EXIT_AFTER_REVIEW]},
           stop: none, target: {exit_thesis: {price_target, action: TRIM_TO_HALF|FULL_EXIT, rearm_on_update: true}},
           tranche_plan: {kind: TARGET_WEIGHT_PLAN, target_weight_pct: ≤10, over5_sum_cap: 40, count: 12, amounts: EQUAL(target_amount/12), record: [planned, executed, deferred], include_open_buy_orders: true, deferred_catchup: NONE(replan)},
           revision_policy: TARGET_OR_CAPITAL_CHANGE→NEW_PLAN_REVISION}
entry: {states: SAME_AS_P1(STARTER=tranche1), immediate_rule: grade=A → tranche1 after market_direction_gate, confirm_gates: [index>MA50 ∧ MA50>MA200 | unknown→HOLD], chase_cap: n/a(plan price), order_kind: {tranches: RESTING_LIMIT}}
capital: {request_kind: TARGET_WEIGHT_PLAN, multipliers: [grade{A:1.5,B:1.0}, regime(floor 0.5)], clamp: [0.25, 2.0], excluded_multipliers: [rr, overheat, vol], claim_class: {next_tranche: CONDITIONAL_CLAIM, submitting: HARD_RESERVED}}
position: {stop_rule: none, breakeven: none, tp_ladder: none, trail: none, pyramid: none(plan tranches only), time_stop: none,
           holding_limit: {review: 90D, hard_review: 12M, exit_if: RANK_EXIT ∨ THESIS_BREAK}, trim: {if_unrealized_growth>15%: to_10%}, forbidden_sell_inputs: [PORTFOLIO_RANK, AVG_PRICE],
           averaging_down_exceptions: [FORCED_NONINFO_SELL(A), BUYBACK_DIRECT∧INSIDER_INC(B)] within target cap, event_policy: THESIS_IMPACT_4 + TRANCHE_DEFERRAL, owner: SINGLE_LOT_OWNER}
exit: {priority_order: [THESIS_BREAK|CATASTROPHIC→REDUCE/EXIT_EVAL, EXIT_THESIS_TARGET, REVIEW_EXPIRED∧RANK_EXIT, HARD_REVIEW_12M]}
execution: {order_types: [RESTING_LIMIT], limit_validity: {ttl: until_next_plan_revision}, partial_fill: {filled_only→DEPLOYED, rest: PREPARED}, cancel_rules: [kill→cancel_all_buys, review_overdue→NO_NEW_TRANCHE]}
validation: {golden_cases: [12_EQUAL_TRANCHES_100%(≠64.8%), MARKET_GATE_UNKNOWN_HOLD, DEFERRED_TRANCHE_NOT_CATCHUP, OPEN_ORDER_IN_WEIGHT, THESIS_BREAK_REDUCE],
             properties: ALL_13 + [ACC_R_NOT_USED_IN_NET_R_COHORT], r_benchmarks: [R1,R5], holdout: untouched_OOS, counterfactuals: [POLICY, CAPITAL, EXECUTION], metric: CAPITAL_RETURN_NOT_NET_R}
```

## 4. 이 5개가 주장하는 것

- **구조 예외 0**: 5개 모두 같은 12 키. ACC 의 `stop: none`·`TARGET_WEIGHT_PLAN`·`tp_ladder: none` 은 값이고, 컴파일러가 `R_BASED ∧ stop=none` 조합만 거부한다.
- **기계 검사 invariant**(패키지 공통, 코드로 검사 가능): ① `stop_rule=RAISE_ONLY` ∨ `stop=none` ② `tranche_plan.prices DESC ∧ qty NON_INC ∧ total_risk=1R`(R_BASED 만) ③ `owner=SINGLE_LOT_OWNER` ④ `forbidden ⊇ {BROKER_ORDER_WRITE, WALL_CLOCK_READ, OTHER_STRATEGY_STATE}` ⑤ `capital.claim_class` 가 saga 상태와 1:1 ⑥ `exit.priority_order` 에 STOP_HIT 가 TP 보다 앞 ⑦ `deadline.class=PM_PROTECT` 일 때 `miss_policy≠ABSTAIN` ⑧ `revision_policy` 에 `NO_POST_HOC_EXTEND` ⑨ ACC 만 `metric=CAPITAL_RETURN` (net R 코호트 제외) ⑩ `holding_limit` 는 Position 소유, `horizon` 은 Scenario 소유(섞이면 거부).
- **정답지 값 무변경**: 모든 숫자는 STRATEGY §3-2b·§5·§6·§7 그대로([prior] 포함).
- **`SAME_AS_P1` 은 상속이 아니라 참조** — 컴파일러가 펼친 "최종 적용 정책"에서는 전부 값으로 나온다(네 3차 "숨은 기본값" 지적 반영).

네 차례다. 같은 스키마로 5개. 예외를 줄이려면 어디를 어떻게 바꾸는지 diff 로.
