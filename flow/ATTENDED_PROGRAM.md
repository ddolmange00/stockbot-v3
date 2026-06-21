# attended order-path 구현 프로그램 — 4 plan 교차정합 + 순서 (capstone)

> 봇-off에서 작성된 4 attended-prep plan을 **하나의 일관된 attended 구현 프로그램**으로 통합. 독립 작성된
> plan 간 공유 계약·모순·구현 순서를 고정해 attended 세션이 충돌 없이 진행. 봇 가동 결정 후 이 문서대로.
> ⚠️ 전부 order-path·검수 최상(/codex-safety + Workflow deep-review·byte-identity). 봇 off선 이 spec만.

## 1. 4 plan 인벤토리
| plan | 대상 | 성격 |
|---|---|---|
| flow/09/plan/02 (§3.5) | manage governor 배선(time-stop·giveback·chandelier) | entry-terminal 게이트·SHADOW-first |
| flow/07/plan/02 | would_allocate(Allocator) entry-phase SHADOW | 가산·counterfactual |
| flow/08/plan/00 | order_tick(733줄) 4-phase 분해 | byte-identity·동작불변 |
| flow/10/plan/01 | 수익학습 sink+builder | 가산 emit·멱등 |

## 2. 교차 공유 계약 (plan 간 일치 필수 — 한 번 생산해 공유)
1. **entry-terminal 게이트 (flow/09 ∧ flow/10 공유)**: BUY가 terminal(`has_working_buy=False`·entry_applied_cum
   최종 = 최종 VWAP entry 확정)인지. **flow/09** governor(mfe_r/bars_held actionable)·**flow/10** EntrySnapshot
   finalize 둘 다 이 게이트에 의존 → **position lifecycle 플래그(`entry_finalized`)를 1회 생산해 양쪽 공급**
   (중복·드리프트 차단). 교차정합 충돌이던 flow/10 "첫 build emit"을 terminal로 정정(완료).
2. **high_water 단일 출처**: flow/09 `mfe_r=(high_water-entry)/R` · flow/10 `excursions`(MFE/MAE) 둘 다
   `position.high_water_price`(monotonic·order_loop:1026)에서 파생 → **동일 출처**(별도 계산 금지·일치 보장).
3. **reason→ExitReason 매핑 (flow/10) 은 governor(flow/09) 배선 시 확장**: 현 position_manager reason
   (stop_hit/tp1/tp2)에 더해 time_stop→TIME_STOP·giveback armed-exit→PROTECTIVE_STOP_HIT(BE)·invalidation→
   SIGNAL_INVALIDATION 추가. **단일 `map_exit_reason` 순수함수**(flow/10)가 governor reason도 커버하도록 확장.
4. **ManageContext 확장 단일화**: flow/09(bars_held·mfe_r·atr·entry_finalized) 한 번에 확장 → flow/10 sink도
   같은 context 메타 재사용(중복 배선 금지·청사진 §3.5 #2).
5. **공통 불변식**: 전 plan **가산·fail-soft·order_loop crash 회피·기존 주문/체결/realized 경로 byte-identity**.
   sink/SHADOW/governor-shadow 어느 것도 주문 결정 1bit 변경 금지.

## 3. 마스터 구현 순서 (의존·안전 순)
> 원칙: **동작불변 구조 먼저(분해) → 공유 계약 생산 → 가산 관측(sink/SHADOW) → governor shadow → 측정 후 승격.**
1. **flow/08 분해** (byte-identity·동작 0변경) — order_tick → SYNC/PROTECT/ASSESS/ENTRY 클린 phase 함수.
   *먼저 하는 이유*: 이후 sink/governor를 **작고 감사가능한 phase 함수**에 배선(monolith에 끼우면 위험·재검 어려움).
2. **공유 계약 생산**: `entry_finalized` lifecycle 플래그 + ManageContext 메타 확장(bars_held·mfe_r·atr) — §2.1·2.4.
   flow/09·flow/10 둘 다의 선결.
3. **flow/10 sink** (PROTECT/SYNC phase에 가산 emit) — 라이브 trade journal 데이터 생성 시작(이후 측정 substrate).
   *먼저 하는 이유*: governor SHADOW 측정이 trade_journal cohort를 소비하므로 sink가 데이터를 먼저 흘려야.
4. **flow/09 governor SHADOW** (entry-terminal 게이트·would-fire 기록·§3.5 7제약) + **flow/07 would_allocate SHADOW**
   (entry-phase·6제약). 둘 다 주문 무변경 가산.
5. **봇 가동 → SHADOW 데이터 누적 → forward cohort(build_cohort_stats) → governor/allocator 승격**
   (measure-then-act·원칙 G·net expectancy 입증 후 별 슬라이스로 live action). 04 랭킹 환류.

## 4. 검증 (각 단계·order-path 최상)
- 단계마다: 전체 baseline 회귀 0 + `/codex-safety`(byte-identity·주문 경로 무변경 직접실행 대조) + ultracode
  Workflow deep-review(order-path 6렌즈) + git diff. 1-2단계는 동작불변(분해/메타)·3-4는 가산(주문 무변경) 실증.
- 봇 가동(라이브 trade)·SHADOW 측정·승격은 **대표님 봇 가동 결정** 게이트.

## 5. 봇-off vs attended 경계 (정직)
- **봇-off 완료**: 4 plan + 본 교차정합·순서 + 통합제약(§3.5·6위험·byte-identity 전략). 순수 substrate 전부.
- **attended 게이트**: 위 1-5 구현은 라이브 주문경로 변경(분해도 order-path)·봇 가동 SHADOW 데이터 → 대표님 결정.
- 봇-off 추가 신규 substrate = 중복/marginal(검증됨: chandelier·carry-seed·cutoff_ts) → 만들지 않음.
