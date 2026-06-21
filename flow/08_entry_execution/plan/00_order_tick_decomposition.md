# flow/08 order_tick god-function(733줄) 분해 구현계획 (attended·order-path·byte-identity)

> 진단 최대 order-path 구조 이슈: `order_tick`(order_loop.py:2201-2934, **733줄**)이 sync·protect·assess·entry를
> 한 함수에 압착 → 가독·감사·테스트 난이도 최고. skeleton CX-2 골든순서(protect 뒤 calendar read) 보존하며
> **4-phase 추출**. ⚠️ **byte-identity 필수**(라이브 주문경로·동작 1bit 무변경) → attended·검수 최상. 봇 off선 이 plan만.

## 1. 현 4-phase 맵 (실측 라인·docstring A-I)
| phase | 라인(대략) | 책임 | 핵심 호출 |
|---|---|---|---|
| **SYNC** | 2275-2470 | DAILY-RESET·A auth·B balance·C ownership·E snapshots·poll budget·D reconcile·D' build/grow fill·D'' apply exit·working-sets·naked·prune intents | `reconciler.reconcile_all`·`_apply_exit_fills` |
| **PROTECT** | 2473-2575 | F manage+execute(synthetic stop·protective SELL)·deferred-exit escalation·unknown escalation·prune last_price cache | `_manage_position`(per managed) |
| **ASSESS** | 2585-2755 | MTM(realized+unrealized)·daily-loss gate·A3 cumulative drawdown·G-0 kill vs resting BUY·휴장일 인지 | `_compute_mtm`·`_compute_gross_exposure` |
| **ENTRY** | 2756-2934 | G/H continuous-session gate·entry submission(per candidate)·OrderTickReport 조립 | `_evaluate_and_submit_entry`(per candidate) |
- 순서 불변: **SYNC→PROTECT→ASSESS→ENTRY**(CX-2: EXIT/protect는 kill/session 무관 항상, entry만 게이트).

## 2. shared-state 의존 그래프 (분해의 핵심 난제)
order_tick은 **가변상태를 in-place 변경**하며 phase 간 전달 → 추출 시 명시적 threading 필수(byte-identity 위험원).
- `managed: dict[str,Position]` (인자·**in-place 변경**): SYNC(D' build/grow·D'' pop)·PROTECT(_manage replace)·
  ASSESS(MTM read)·ENTRY(open_symbols read). → 4 phase 전부 공유. 추출 시 **동일 dict 참조** 전달(복사 금지=동작변경).
- `ledger: LoopLedger` (인자·변경): SYNC(open_buys prune)·ENTRY(open_buys add·alert flags). 공유 참조.
- **로컬 누적**: snapshots·views·findings·working_order_symbols·has_working_buy/sell·naked·eval/submission rows·
  gross_exposure·mtm_*·daily_loss_breached·cumulative_drawdown → SYNC/PROTECT가 만들고 ASSESS/ENTRY가 읽음.
  → 추출 시 **phase 반환값(dataclass)으로 명시 전달**. ⚠️ working-sets는 **reconcile 후 재-read**(D'/D'' 다음)라
  SYNC 내부 순서 고정.
- `OrderTickReport`: 전 phase가 필드 기여 → ENTRY 끝에서 조립. 추출 시 phase별 부분결과 → 최종 조립.

## 3. 분해 전략 (byte-identity·capital_accounting 추출 선례)
- 각 phase를 헬퍼로 **verbatim 추출**(sed·코드 1bit 무변경, name만): `_tick_sync(...)->SyncResult`·
  `_tick_protect(...)->ProtectResult`·`_tick_assess(...)->AssessResult`·`_tick_entry(...)->EntryResult`.
- `order_tick` = **composition**(4 호출 + 반환 조립). 인자(managed·ledger)는 동일 참조 전달.
- phase 결과 dataclass = 다음 phase가 읽는 로컬을 명시 필드로(추정 금지·실제 읽기 의존만).
- **추출 단위는 1 phase씩**(SYNC→커밋→PROTECT→… 점진), 각 단계 byte-identity 검증 후 다음(대규모 일괄 금지).

## 4. 불변식 (절대 보존)
- **CX-2 골든순서**: protect(F)는 entry(G/H) 前·kill/session 무관 실행. MTM/calendar는 protect 後.
- managed/ledger **동일 객체 참조**(복사 시 in-place 변경 소실=동작변경). reconcile→D'→D''→working-sets 재read 순서.
- 주문 제출 횟수·조건·시퀀스 1bit 무변경. RiskEngine/kill/stale-protection 무접촉.

## 5. byte-identity 위험 (추출 시 깨지기 쉬움)
- 가변 dict 참조 복사 → 변경 소실. **반드시 동일 참조**.
- 로컬 read 순서 의존(working-sets reconcile 후 재read) → phase 경계가 그 순서를 끊으면 안 됨.
- early-return(auth 실패·balance 오류 등 SYNC 중 OrderTickReport 조기반환) → 추출 phase가 early-return 경로 보존.
- report 누적 필드 누락 → phase 결과에 전부 명시.

## 6. 검증 (order-path 최상)
- 단계별: 전체 baseline(회귀 0) + **Codex /codex-safety**(추출 phase의 CLASS/FUNCTION IDENTICAL·call-site 동일·
  주문 시퀀스 byte-identity 직접실행 대조, capital_accounting `cc3e64c` 선례) + ultracode Workflow deep-review
  (order-path 6렌즈·shared-state 누수) + git diff(동작 무변경 실증).
- attended·봇 가동 SHADOW 무관(순수 구조 리팩토링·동작불변)이나 라이브 주문경로라 검수 강도 최상.

## 7. 가치·범위
- 가치: god-function → 4 감사가능 phase. 향후 governor 배선(청사진 plan/02)·버그 격리 용이. **동작 무변경**(수익 직접
  영향 0, 유지보수성·안전성↑).
- 범위: attended(order-path)·점진 1-phase씩. 봇 off선 이 plan. 우선순위는 governor 배선(수익 직결) 後.
