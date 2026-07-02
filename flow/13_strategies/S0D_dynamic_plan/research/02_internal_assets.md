# S0D 자료조사 ② — 내부 자산 지도 (2026-07-03·researcher/opus·read-only)

> 전 항목 실코드 file:line. 검수: self-reviewed, no cross-model.

## 재사용 vs 신규 (요약표 — plan 입력)

| 니즈 | 재사용 자산 | 신규 필요 |
|---|---|---|
| 구조 손절 **계획**(사다리·plan_stop) | TranchePlan(tranche_plan.py:169-371 — 1R 고정·가격 내림차순·수량 비증가 __post_init__ 강제)·support_floor(risk_sizer:218-227)·zone_lo 운반(watcher:212) | **order-path 배선**(P6-4 DUPLICATE_POSITION plan_id 예외 risk_engine:257·P6-5 _grow_position[같은 주문 cum]과 트랜치[별개 주문] 책임 분리)·Position↔plan 회계 |
| 계획 무효화 reap | plan_reap_targets(:382 — PLAN_INVALIDATED>STALE 순서)·limit_reaper(clock-skew fail-loud) | live KIS cancel cadence(L3·probe 게이트)·shadow 는 즉시 가능 |
| **선제 손절**(신호 기반) | `evaluate_invalidation`(invalidation.py:175 — **순수 값 입력이라 후보 만료 후에도 판정 가능**)·TIGHTEN_SL enum(models.py:48 예약)·_stale_protection 선례(order_loop:1204) | 진입 시점 invalidation 토큰·key_levels·trigger_ref 를 **Position 곁에 stash**(현 계약에 없음)+루프 레벨 pure decider 배선 |
| 스톱 **구조 레벨로 올림**(tighten) | breakeven/trail(raise-only 선례)·arm_breakeven_stop(stop_manager:37 — 미배선) | **전무** — support_floor 는 lowering-only(진입 시점 전용). 신규 훅 |
| 2차 진입 **앞당김** | TrancheTrigger IMMEDIATE/PULLBACK(tranche_plan:82-88)·진입 고려 경로(order_loop:1968-2011) | tranche 상태 전이(pullback→즉시) 조건 로직 — **청산측 아닌 진입측 소관** |
| 저항 zone 기반 TP | resistance_zone_*(schema:192·confluence:44 — 데이터 존재) | **exit 소비자 0** — 현 TP 는 R-multiple 고정(position_manager:97,111) |

## 핵심 사실

1. **TranchePlan substrate = 완성·소비자 0**(grep 정의/테스트 외 0). 불변식 전부 __post_init__ 기계
   강제: plan_stop<최저 트랜치가·가격 strict 내림차순·수량 non-increasing·1R 단일 base 바인딩·
   미달 시 honest None. phases_detail P6 경로 표기는 stale(실경로 engine/entry/).
2. **보유 중 invalidation 재평가 = 구조적으로 열려 있음**: 상위 `evaluate_candidate_invalidation`은
   candidate 입력이지만 하위 `evaluate_invalidation`(:175)는 price/key_levels/vwap/raw_rvol/
   trigger_ref 순수 값만 → stash 만 하면 재사용. order/observe 공통 소스(정직성 자산).
3. **관리 파이프라인 역할 경계(선례)**: manage=PRICED 틱 R-사다리(ManageContext=last_price·data_ok
   뿐), 루프 레벨=신호/시각 판정기(_stale_protection·time_stop·limit_reaper 패턴). → 선제 손절은
   **루프 레벨 pure decider 신설**이 지배 패턴 정합(ManageContext 비대화 회피).
4. **미배선 governor 재사용 후보**: time_stop(compute_time_stop — 소비 0)·arm_breakeven_stop(소비 0).
5. **Position 회계 제약**: per_share_risk==entry−initial_stop 불변식(models:114) — 2차 체결 시
   weighted_entry·plan_stop 으로 rebuild 필요, TP 발화 후 R 재정의 금지(_grow_position:1382 동형 경고).
   _grow_position 은 INITIAL_RISK 한정·같은 주문 cum 전용이라 트랜치 합류에 재사용 불가.

## 잔여(unverified)
- dashboard `_setup_risk_reward` 현 위치 미확정(청산 로직 무관 판단·프리뷰 전용).
