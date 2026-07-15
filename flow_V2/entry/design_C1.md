# C1 설계 — entry_strategy(2차 라벨) → 집행 차별화 (라벨·좌표 = 집행 SSOT)

> 근본 갭(조사 #12·#14 실코드 확정): 집행 차별화는 이미 존재하나 구동축이 **playbook**
> (`watcher._PLAYBOOK_SPEC` ← derive_watcher_spec)이고, owner 표시 계약인 **entry_strategy(2차 라벨)는
> 큐에 저장만** — 표시와 집행이 다른 축(§3-J 이원화). 시나리오 큐가 진입 권위 원장(S4/S5)이므로
> **시나리오에 박힌 라벨+좌표가 곧 집행 계약**이 되도록 수렴한다(D3 철학 — 라벨이 집행을 지시).

## C1a — 시나리오-우선 트리거 해석 (이번 슬라이스)

Watcher.evaluate 우선순위:
1. **시나리오 보유**(entry_strategy ∧ 시나리오 진입 좌표 유효) → 라벨 기반 아키타입 해석(분기표):

| entry_strategy | 아키타입 | trigger_ref | 가격 위치별 intent |
|---|---|---|---|
| SUPPORT_WAIT / TRENDLINE_WAIT | pullback | 시나리오 1차 진입가 | 기존 `_pullback` 시맨틱(존 위=QUEUE/PULLBACK_LIMIT·존 진입=limit·이탈=WATCH) |
| BREAKOUT_WAIT | breakout | 시나리오 진입가(피벗) | 기존 `_breakout` 시맨틱(≥trigger=IMMEDIATE·미만=QUEUE·과열=chase-demote) |
| RETEST_WAIT(v1) | **pullback** | 시나리오 진입가(돌파 레벨) | 리테스트 = 레벨 복귀 대기 지정가(safety-audit S2 정정 — breakout 분류는 INTRADAY_PULLBACK_RETEST 지정가 대기를 시장가로 뒤집는 오분류. 2-phase는 C1c) |
| VWAP_RECLAIM_WAIT | reclaim | 기존 intraday 소스 체인 유지 | 기존 시맨틱 |
| REVERSAL_CONFIRM_WAIT | pullback(v1) | 시나리오 진입가 | 확인 신호는 기존 entry_confirm 게이트 소관(중복 게이트 신설 금지) |
| IMMEDIATE | immediate | — | IMMEDIATE(기존 과열 캡·lunch 게이트 그대로) |

2. **정합 게이트(Grok 교차 MAJOR-1 반영)**: 라벨 아키타입 ≡ primary playbook 아키타입일 때만 시나리오-우선
   — 시나리오 좌표는 playbook 기하로 산출되므로 불일치 해석(예: SCREENER 라벨 BREAKOUT_WAIT + 눌림
   playbook → 지지가 위 시장가 격상)은 오기하. 불일치 = 폴백.
3. **시나리오-less**(라벨 None ∨ 좌표 무효 ∨ 정합 불일치) → 현행 `_PLAYBOOK_SPEC` 경로 **byte-보존**(파리티 계약).

## 불변식 (설계 제약 — 검수 기준)
1. chase-demote·lunch-suppress·invalidation veto·entry_confirm = 라벨 무관 전부 보존(순서 포함).
2. `PULLBACK_LIMIT/QUEUE`의 limit_price 필수 계약 불변(entry_decider 무수정이 이상적).
3. 시나리오-less 후보의 WatchResult = 현행과 **byte-identical**(파리티 probe 테스트 의무).
4. shadow/live 동일 경로(분기 없음 — 기존 evaluate 단일 함수 내 해석 순서만 추가).
5. 발주 게이트·risk·kill_switch 무접촉. 시나리오 좌표 자체는 불변(산출측 무수정 — 해석측만).

## v1 제외 (잔여 등재)
- RETEST_WAIT 2-phase(돌파 관측→리테스트 limit 재무장) → C1c.
- 라벨↔playbook↔candidate_types 3축 정합의 상류 통일(랭커/매트릭스에서 라벨 부여 시 playbook 아키타입
  검증 — 현재는 집행측 게이트가 방어) → C1b와 병행 설계.
- C1b: conviction grade(A/B/C)×과열도 → intent 게이트 — **✅ owner 승인(2026-07-12): 대안 후보 채택**:
  ① 게이트 지점 = entry_decider.decide 직전(watcher intent 산출 후) — grade가 intent를 **강등만**
     (격상 금지): A = 무변경(IMMEDIATE 허용) · B = IMMEDIATE→QUEUE 강등(사다리/지정가만) ·
     **C = 사이징 0.5× 유지 + IMMEDIATE만 금지(계획된 지정가/사다리 진입은 허용)** ← owner 승인안.
     기존 chase-demote와 동일한 "강등-only" 패턴이라 안전 방향 단조(진입이 더 보수화될 뿐 새 진입 경로 없음).
  ② 과열도는 grade_entry의 extension 축이 이미 내재 — 별도 축 신설 금지(이원화 방지).
  ③ 검증 = §7-8⑤: 구현 전 shadow replay로 A/B/C 분포·강등 빈도·기대 net-R 영향 오프라인 산출 →
     (owner 승인 완료) → 배선(shadow 먼저) → forward 측정 후 상시화.
     **실측 정직 기록(2026-07-12 구현 시)**: replay 분포 산출을 시도했으나 과거 graded 이벤트 표본 =
     n≈5(counterfactual trade_events A×3·B×1·C×1) — 이 표본으로 분포/net-R 추정 불가(원칙 G: 통계
     불충분 표본으로 파라미터 판단 금지). **대체 오프라인 검증** = 분기표 전수 테스트(grade×intent
     12칸 + 앵커 폴백 + 강등-only 불변식 전수·test_conviction_intent_gate.py 41건) + B등급 통합
     probe(기본 params에서 시장가 제출 0·test_order_loop_entry.py::test_c1b_*) + 전체 회귀. 분포·
     강등 빈도·net-R = **forward shadow 측정으로 귀속**(EntryEvalRow.intent_demoted_by provenance
     필드가 chase-demote/자연 QUEUE 와 혼동 없이 C1b 강등만 계수 — 평일 재가동 후 intent 분포 diff).
  **결정 근거(owner 2026-07-12)**: 원안 C=watch-only(관망)는 진입 기회 자체를 버려 "과도한 안전차단 거부·
  비대칭 공격" 철학과 상충 → C 등급도 계획된 지정가 진입은 허용하되 IMMEDIATE(시장가 추격)만 금지 + 사이징
  0.5× 축소로 리스크만 낮추는 대안 채택. AB-0009 잔여의 닫힘 지점.
  **✅ 구현(2026-07-12 · safety-audit MERGE-OK·S0/S1 0)**: 순수 함수 `demote_immediate_for_conviction`
  (watcher.py — 강등-only·앵커 무효 시 WATCH 폴백) + order_loop/observe 동일 소비(단일 소스 parity·
  conviction 계산 watcher 직후 상향 이동 = 제출 경로 byte-identical 감사 확인) + EntryEvalRow
  `intent_demoted_by` provenance(+order eval row 에 conviction_grade/score 스탬프 — shadow-live 측정
  parity 갭 동시 해소). 강등된 B/C 돌파는 기존 breakout_retest_queue → 리테스트 사다리(계획 지정가
  leg·완전 리스크게이트) 경로로 자연 라우팅. verdict = `self-reviewed, no cross-model`(Grok = 점화
  체크리스트 예약 — trade-inert/shadow 단계 merge 는 자체 스택·감사 의견 채택).
  **감사 latent 기록(§3-J — 현재 무해·미래 결합 주의)**: ①adaptive-poll cadence tier 가 강등 **후**
  intent 로 산출됨(QUEUE-tier 폴링) — cadence 는 "IF/WHAT to trade 아님"이라 안전 중립이나 미래 cadence
  리팩터 시 버그로 오독 금지. ②비-breakout archetype 이 미래에 IMMEDIATE 를 방출하면 강등 시 사다리
  대신 침묵 no-submit(X-2 상속 거동 — 현재 IMMEDIATE=breakout 전용이라 inert).

## 검증 계획
분기표 전수 테스트(라벨 7 × 가격 위치) + 시나리오-less 파리티 probe(동일 입력 → 현행/신규 WatchResult
동일) + 기존 watcher/decider/order_tick 테스트 전건 + **safety-auditor 최상 강도** + **Grok 교차 실소환**
(order-path 트리거 로직 변경 = 예약 조건 해당) + shadow 관측(재가동 후 intent 분포 diff — 평일).

---

## C1c — RETEST 2-phase 상태머신 (설계 · 2026-07-15 loop 세션8 iter3)

> BACKLOG/PLAN C1c(설계 선행·order-path). 자료조사 = researcher 매핑. 병목 근거 = M-harness(TIME_STOP 5/7·stop-폭 confound 지배 → 진입/스탑 품질이 최대 레버)·do_not_chase(E2) 테마.

### 근본 문제
현 v1(`consider_breakout_retest_plan`·shadow_lifecycle.py:1475)은 **chase-demote fallback ladder** — 돌파가 chase-demote(R:R/상한가/VI/lunch/do_not_chase) 될 때만 **같은 틱에** breakout 레벨에 resting limit 을 놓는다(pullback 근사·§17). watcher 는 **stateless per-tick**(watcher.py:432·440): 돌파 후 다음 틱이 레벨 아래면 WATCH 복귀·**돌파 무기억**. ScenarioState(scenario_queue.py:90)에 **"돌파 관측→리테스트 대기" 래치 부재** → 밴드 내 깨끗한 돌파는 IMMEDIATE 추격(리테스트 기회 상실).

### 목표 (2-phase)
BROKE(레벨 종가 돌파+역할반전) → RETEST_ARMED(리테스트 limit 재무장·래치) → RETEST_CONFIRMED(레벨 복귀+홀드/바운스) → ENTER. 추격 대신 리테스트 = 더 타이트 진입·더 나은 R:R·do_not_chase 정합.

### 빠진 조각 = phase-1 래치(신규) · 배치 mechanics = 재사용(§7-8③)
- 재사용: `build_retest_ladder_plan`(trade_plan.py:626)·`build_tranche_plan`(1R/anti-martingale SSOT)·`consider_breakout_retest_plan`·`candidate_is_breakout`(entry_confirm.py:141)·ScenarioQueueStore 영속·전이표 mechanism.
- 신규: (a)break-관측 predicate(종가>레벨+역할반전·순수) (b)`ScenarioState.RETEST_ARMED` + 전이표 항목 (c)retest-confirm gate(레벨 복귀+홀드·순수). 래치는 stateless watcher 아닌 **scenario_queue(영속)**에 거주.

### 단계 슬라이스 (안전 우선 · measure-before-live · 진행 2026-07-15)
| # | 슬라이스 | order-path? | 상태 |
|---|---|---|---|
| **C1c-1a** | 순수 predicate `break_observed`·`retest_confirmed`(`trade/entry/retest.py`) | trade-inert | ✅ `c4045bc`·21 TDD |
| **C1c-1b-i** | `RETEST_ARMED` 상태 + 전이표(WATCH→RETEST_ARMED·→TRIGGERED) + `_advance` TTL + `_retest_advance`(순수·swing 돌파 gate·entry1 역할반전) + `advance_retest` store 메서드 | scenario_queue 상태기계(**additive·live-inert**) | ✅ `aa0e053`·safety-auditor No S0/S1/S2·+7 TDD |
| **C1c-1b-ii** | observe_loop close-window sweep 배선(bar_fn→(close≈mark, low≈day_low)·M-8 근사)·**observe 전용(order_loop 기본 False=live-inert)**·env `RETEST_LATCH_ENABLED` **default OFF** · APPROACH→RETEST_ARMED 합법(zone 라벨 후 돌파) | scenario_queue reachable(shadow) | ✅ 배선 완료 · flag-on=shadow 관측 · C1c-2/3 게이트 잔여 |
| **C1c-2** | 오프라인 replay: 추격 돌파 중 리테스트 fill 가능 비율·R:R 개선 측정 | trade-inert | ⬜ ⚠️리테스트=intraday 이벤트 → **역사 분봉 KIS-gated=평일** |
| **C1c-3** | live 배선(order_loop routing + `_submit_ladder_leg1` + 양-loop 파리티) — C1c-2 edge·enable 후 | **YES(발주 트리거)** | ⬜ safety-auditor 最上 + **Grok 교차 실소환**·owner 점화 |

**진행 요약(2026-07-15)**: C1c-1a·1b-i·**1b-ii(observe 배선)** = offline foundation 완결. env `RETEST_LATCH_ENABLED` default OFF · buffer/tol=`RETEST_BREAK_BUF_PCT`/`RETEST_TOL_PCT`(prior 0.5). **flag-on shadow 관측·C1c-2 edge·C1c-3 live = 평일/Grok/owner 게이트.**

### 불변식 (제약)
1R/anti-martingale(`build_tranche_plan` 무접촉)·raise-only·naked-stop/kill_switch 무접촉·**"chase-demote 돌파는 리테스트로만 진입·시장가 금지"**(order_loop.py:3256 breakout_retest_no_ladder 보존)·shadow-live conjunct 파리티(observe_loop.py:1451 ≡ order_loop.py:3170). 전이표 변경 = [S4 Grok 교차검수 대상](scenario_queue.py:119) 상속.
