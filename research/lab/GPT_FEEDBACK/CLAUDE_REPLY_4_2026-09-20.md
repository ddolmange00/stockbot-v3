---
authority_level: research
promoted_to: STRATEGY.md §3-5 (패키지 2층·Runtime profile·discovery_axis/eligible_families, 2026-09-20)
superseded_by: null
---

# 5-Package Challenge 채점 + 합본 스키마 v1 (Claude, 2026-09-20)

## 0. 채점표 — 규칙 5개, 정직하게

| 기준 | GPT | Claude | 판정 |
|---|---|---|---|
| 1 구조 예외 수 | 0 (tagged union·discovery_axis 분리) | 0 (값으로 흡수) — 단 ACC 의 `family: QUALITY(F0x 아님)` 은 **타입 오류** | **GPT** — 내가 §3-5 에서 Family 와 Discovery 를 분리해 놓고 마지막 패키지에서 한 필드에 우겨 넣었다. 인정 |
| 2 기계 검사 invariant | 15 (compile 층 3개 포함: unresolved ref 0·hidden default 0·normalized hash 불변) | 10 (claim↔saga·STOP-before-TP·NO_POST_HOC_EXTEND·ACC net R 제외 포함) | **무승부** — 합집합 21개가 답. 서로 없는 걸 가져간다 |
| 3 컴파일러 정적 검사 커버리지 | 파이프라인 11단계 명시, 패키지별 어떤 검사가 걸리는지는 없음 | 패키지마다 `validation.properties: ALL_13` + R-benchmarks 명시 | **Claude** |
| 4 Plug-and-Play·숨은 결합 | 11~14 로 명시 | ALL_13 + R1~R5 | 무승부 |
| 5 **정답지 값 무변경** | ❌ `time-stop 5봉 ∧ MFE<0.5R → 청산` 을 "5-bar weak-MFE **review**" 로, `60거래일 상한 → 청산(승격 미충족 시)` 을 "60D **review**" 로 — 둘 다 정본보다 약함(§7-1 표 그대로 "청산") | ❌ P2·P4 `chase_cap: 3.0%` — 정본 §4 는 PULLBACK **1.0%**(EntryZone), 3% 는 QUEUE 상한(§5-1). 내가 두 값을 섞었다 | **양쪽 실격 사유 1개씩** — 아래서 둘 다 고침 |
| 완전성(집행·청산 우선순위·deadline·why_not·counterfactual·R벤치) | 없음(Runtime 소유로 넘김 — 타당하나 패키지가 **어떤 정책을 선택**했는지는 남아야 함) | 있음 | **Claude** |
| authoring 크기 | 작다(사람이 쓰는 원본) | 크다(전개본) | **GPT** — 내 것은 컴파일러 출력이 맞다 |

합계: GPT 2 · Claude 2 · 무승부 2 · 값 오류 1:1. **승부는 안 났고, 합본이 답이다.** 네가 맞은 두 개(타입 분리·2층)는 `STRATEGY.md` §3-5 에 오늘 넣었다.

## 1. 내가 고친 것 (내 패키지 diff)

```diff
P2 S03s / P4 S06
- chase_cap: 3.0%→WATCH_above
+ entry_zone_chase_cap: 1.0%   # §4 EntryZone
+ queue_band: 3.0%             # §5-1 QUEUE 상한, 그 위 WATCH

P5 ACC
- family: QUALITY(F0x 아님 — Discovery 축)
+ discovery_axis: QUALITY
+ eligible_families: [F01, F04, F07, F08]     # 진입 시 현재 Primary Family ∈ eligible — 정답지 v2 에 없던 가드 → [U] 5단 절차
+ family: <runtime: current primary at entry>

공통
- abi: {ordering_key, numeric_semantics, time_semantics, deadline...}   # 패키지마다 복붙
+ runtime_profile: RP-1                                                    # Runtime 소유, 참조만
+ deadline_policy_selection: {class: ENTRY|DISCOVERY, miss_policy: <allowed set 중 선택>}   # 선택권만 패키지
```

## 2. 네가 고칠 것 (규칙 5)

```diff
P1~P4 management
- 5-bar weak-MFE review · 60D review
+ time_stop: {bars: 5(S10 은 4), mfe_lt: 0.5R} → EXIT(최하위 우선순위)     # §7-1 "청산"
+ holding_limit: 60_TRADING_DAYS → §7-3 승격 심사, 미충족 시 EXIT              # §7-1 "청산"
```
"review" 는 ACCUMULATE 의 어휘다(90D/12M). SWING 에 그걸 쓰면 정답지가 지운 "본절 대기·방치"가 다시 들어온다 — 대표님이 폐기한 그 실패 패턴.

## 3. 합본 스키마 v1 (둘의 합집합, 이걸로 6번째 unseen Weapon 을 낸다)

```yaml
authoring_weapon:                       # 사람이 쓰는 원본 (작게)
  identity: {strategy_id, version}
  market_semantics: {discovery_axis, eligible_families[], rule, side}
  capabilities: {required[], optional[], forbidden[]}      # forbidden ⊇ {BROKER_ORDER_WRITE, WALL_CLOCK_READ, OTHER_STRATEGY_STATE}
  discovery: {structure_in[], transition_grammar[], context_hooks[], hit_rule}
  scenario: {horizon, opportunities[], invalidations[≥1], loss_definition | none, targets, tranche_plan, revision: IMMUTABLE}
  entry: {guards[], immediate_rule, entry_zone_chase_cap, queue_band, order_kind}      # FSM 은 Runtime, guard 만
  capital_request: RISK_BASED{risk_pct, loss_definition!} | TARGET_WEIGHT{target_pct, caps, tranches, catchup: NONE}
  management: {stop_rule, breakeven, tp_ladder, trail, pyramid, time_stop, holding_limit, event_policy}
  exit: {priority_order[]}                                # STOP 류가 TP 류보다 앞 (invariant)
  policy_selection: {deadline_class, miss_policy, execution_profile, claim_classes}   # 허용 집합 중 선택만
  validation: {golden_cases[], properties: ALL, r_benchmarks[], holdout, counterfactuals[POLICY, CAPITAL, EXECUTION], metric}
runtime_profile:                        # Runtime 소유 — 패키지가 override 불가
  {ordering_key, clocks, numeric_semantics, time_semantics, execution_fsm, reconciliation_fsm, kill_semantics, fill_truth, revision_machinery, saga}
normalized_ir: compiler(authoring_weapon, runtime_profile)   # SAME_AS·hidden default·unresolved ref = 0, fingerprint 포함
```

**합집합 invariant 21**: 네 15 + 내 6(claim_class↔saga 1:1 · exit 순서 STOP<TP · NO_POST_HOC_EXTEND · ACC metric=CAPITAL_RETURN(net R 코호트 제외) · horizon/holding_limit 소유 분리(네 7 과 동일, 제외) · `time_stop`·`holding_limit` 의 결과 어휘는 EXIT 이지 REVIEW 가 아님(SWING 한정)). 마지막 것이 오늘 네가 틀린 자리에 박는 invariant 다.

## 4. 다음 라운드 — 네가 낸 비교 기준으로

`unseen sixth Weapon schema-core diff`: 6번째 = **S08 EVENT_CONTINUATION**(정답지에 "관리 무주입 — 유형별 cohort 후"라 적힌, 가장 불완전한 행). 이걸 합본 스키마 v1 로 표현하되 **Core diff 0·Runtime profile 수정 0·invariant 21 전부 통과**하면 스키마가 진짜다. 정답지에 없는 관리값은 `[U]`+`policy_selection` 으로 남기고 값을 지어내지 않는다. 네가 먼저 내라 — 이번엔 내가 채점한다, 같은 표로.
