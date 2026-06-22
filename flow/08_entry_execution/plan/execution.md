# 구현계획 — entry/execution/* (← trader/execution order-path 11) ★최고위험·파일별

> Stage 08 execution. trader/execution 20파일 중 **11 order-path** → engine/entry/execution/ sub-package(파일별·bases-first
> 토폴로지컬). **8 KIS read-only stack**(kis_auth·kis_client·kis_config·kis_transport·kis_feed·kis_daily_records·
> kis_minute_feed·kis_order_records)는 **잔류**(architecture.md: engine/shared/kis 승격=discord 라이브피드 배선과 묶어 deferred·
> 선제이동 dangling 금지). 11→8 KIS 과도기 ref 3파일(kis_order_client→auth/config/transport·position_ownership/
> kis_paper_broker_view→order_records)·8 KIS→11 역참조 0(순환 0).

## bases-first 순서(backward-transitional 최소)
paper_broker(base·25소비·engine.shared만)→order_state_machine(12)→broker_order_view(7)→나머지(reconciler·sidecar·
protective·entry_gate·position_ownership·kis_order_view·kis_paper_broker_view·kis_order_client). base 먼저=소비처가 engine forward 참조.

## 이번 유닛: paper_broker
218줄·Side·OrderType·PaperBrokerError·PaperBrokerParams·PaperFill·PaperBroker. import=engine.shared.*(entry_decision_schema·
cost_model·logging·time_utils)만=순수 base(transitional 0). order-path 소비(order_loop:125·fills). 임계 동결.

## 방식
1. engine/entry/execution/__init__.py 신설(mkdir -p+__init__ 선생성).
2. `git mv v3_trader/execution/paper_broker.py engine/entry/execution/paper_broker.py`.
3. 재배선 `v3_trader.execution.paper_broker` → `engine.entry.execution.paper_broker`(dot+슬래시·25 소비처 + execution/__init__ re-export).
4. 로직 변경 0. Side/OrderType/PaperFill 계약·체결 시뮬 동작 불변.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety + /codex-redteam**(order_loop import·체결 계약·cost model·동작 불변) + drift audit + 순환 0.

## 완료 (paper_broker · 커밋 예정)
- 신설: engine/entry/execution/__init__.py(빈 sub-package). 이동: paper_broker.py `git mv` → R100·byte-identical·218줄.
  재배선 25 소비처(order_loop:125·execution 형제 10·execution/__init__ re-export·external). 로직 변경 0.
- 검증: import smoke OK · pytest 4331 회귀 0 · ruff clean(23) · drift 통과 · 구경로 잔여 0.
- **Codex /codex-safety + /codex-redteam(xhigh)**: A/B worktree clean(R100·order_loop import-only·순환 0·체결 계약 동일).
  #1 staging 지적=절차적(커밋 add가 전체 스테이징·porcelain 검증). #2/#3/#4 paper_broker 입력검증 갭=**pre-existing byte-identical→§5b-M**
  (음수 limit/fill·float qty·과대 slippage·비현실 입력·shadow·byte-identity 우선 기각·owner 하드닝).
## order_state_machine ✅(커밋 예정)
OSM(493줄·OrderStateMachine·OrderState·OrderEvent·OrderRecord) git mv → engine/entry/execution(R100 SHA-256 cmp_exit=0).
재배선 12 소비처(order_loop·reconciler·protective·kis_paper_broker_view·observe_loop·test). 자기 의존=paper_broker[이미 engine]+shared·transitional 0.
/codex-safety+/codex-redteam clean(전이 계약 보존·불법→ok=False·overfill fail-closed·순환 0). pytest 4331·drift 통과.

## broker_order_view ✅(커밋 예정)
broker_order_view.py(90줄·BrokerOrderView·BrokerOrderStatus) git mv → engine/entry/execution(R100 SHA256 cmp_exit=0).
재배선 7 소비처(kis_order_view·kis_paper_broker_view·order_reconciler·test). 자기 의존=paper_broker[이미 engine]·transitional 0.
/codex-safety+/codex-redteam clean(import-only·순환 0). pytest 4331·drift 통과.

## order_reconciler ✅(커밋 예정)
order_reconciler.py(512줄·Reconciler) git mv → engine/entry/execution(R100 SHA256). 재배선 5(order_loop·observe_loop·test).
자기 의존=broker_order_view·OSM[이미 engine]·transitional 0. +codex-safety.md order_reconciler 경로 갱신(drift).
/codex-safety+/codex-redteam clean(PRICE_UNAVAILABLE fail-closed·divergence blocked-set·naked guard 보존·순환 0). pytest 4331.

## order_sidecar ✅(커밋 예정)
order_sidecar.py(271줄·OrderSidecarRegistry) git mv → engine/entry/execution(R100 blob 동일). 재배선 2(order_loop·test).
자기 의존=paper_broker[engine]·entry_decision_schema + **kis_paper_broker_view(미이동 형제)=engine→v3_trader 과도기 backward ref**(순환 0).
/codex-safety+/codex-redteam clean(import-only·과도기 단방향). pytest 4331.

## protective_order_manager ✅(커밋 예정)
protective_order_manager.py(348줄·ProtectiveOrderManager) git mv → engine/entry/execution(R100 SHA256). 재배선 test만(미배선·
order_loop은 _stale_protection 별도). 자기 의존=OSM·paper_broker[engine]·transitional 0. /codex-safety+/codex-redteam:
이동 순수성 clean. Codex B-1=check_all() blocked-set staleness(incremental·배치 부재 심볼 잔존)=pre-existing·POM 미배선·계약 모호→§5b-N. pytest 4331.

## entry_gate ✅(커밋 예정)
entry_gate.py(76줄·GateAction·evaluate_gate·union_blocked_symbols) git mv → engine/entry/execution(R100 SHA256·자기완결).
재배선 4(order_loop·observe_loop·test). transitional 0·순환 0. /codex-safety+/codex-redteam clean(import-only·naked 차단 합집합 보존).

## position_ownership ✅(커밋 예정)
position_ownership.py(76줄·bot/external 소유권 격리) git mv → engine/entry/execution(R100 hash 동일). 재배선 5(order_loop·observe_loop·test).
자기 의존=v3_trader.execution.kis_order_records(Holding·KIS shim·engine.shared.kis re-export)=과도기 backward ref(순환 0).
/codex-safety+/codex-redteam clean(import-only·BOT_OWNED/EXTERNAL 격리 보존). pytest 4331.

## kis_order_view ✅(커밋 예정)
kis_order_view.py(100줄) git mv → engine/entry/execution(R100 SHA 동일). 재배선 test만(order_loop 미배선). 자기 의존 둘 다 engine.entry.execution·transitional 0. Codex clean(순환 0·None 가드). pytest 4331.

## kis_paper_broker_view ✅(커밋·검수 완료)
kis_paper_broker_view.py(239줄·build_paper_broker_views·ExitContext) git mv → engine/entry/execution(R100·byte-identical).
재배선 5(order_loop·observe_loop·order_sidecar[engine]·test). **order_sidecar 과도기 ref engine→engine 해소**. 자기 의존
kis_order_records(KIS stack) 과도기 유지·순환 0. 검증: pytest 4331·ruff·drift·import smoke·구경로 잔여 0.
✅ **/codex-safety+/codex-redteam[xhigh] clean**: CRITICAL/MAJOR 0·byte-identity 확정(old/new blob 동일·diff exit0)·순환 import 재현 안 됨·re-export surface 변경 0·SELL exit-view 행위 불변. MINOR=문서 stale ref 2건(AGENTS.md:149·docs/module_map.md:134 구경로)=런타임 무관→migration-end 일괄.

## kis_order_client ✅(커밋·검수 완료·gated submit 마지막)
kis_order_client.py(KisOrderClient — gated buy/sell/cancel/replace·OrderGateError) git mv → engine/entry/execution(R100·byte-identical·blob 동일).
재배선 4(order_loop:124+test 3). 자기 의존 kis_auth/kis_config/kis_transport(8 KIS read-only stack) 과도기 backward ref(engine→v3_trader·순환 0). 부수 갱신:
codex-safety.md:9 경로(drift 가드)·kis_client.py/__init__.py docstring·test_shadow_default 드리프트 가드 경로. 검증: pytest 4331·ruff·drift·import smoke·구경로 잔여 0.
✅ **/codex-safety+/codex-redteam[xhigh] clean**(order-path 최상): CRITICAL/MAJOR 0·byte-identity 확정·게이트 불변(env!='paper'·not enable_trading→OrderGateError·매 호출 재검사)·tick 방향(buy↓sell↑)·주문 POST no-retry(이중제출 가드)·ODNO/ORGNO 부재 fail-closed·순환 0. MINOR=문서 stale 3건(AGENTS.md·module_map.md·phases_archive.md)→migration-end 일괄.

## ⇒ 08/execution sub-package 종료 (11 order-path 모듈 ✅)
paper_broker·order_state_machine·broker_order_view·order_reconciler·order_sidecar·protective_order_manager·entry_gate·position_ownership·kis_order_view·kis_paper_broker_view·kis_order_client.
8 KIS read-only stack(kis_auth/client/config/transport/feed/daily_records/minute_feed/order_records)=architecture.md대로 잔류(engine/shared/kis 승격 deferred).

## 다음
08/assembly[trader/loop/position_factory·signals_assembler] · 08/order_loop 분해[order_tick 733줄·★D11 attended] · 그 후 09 position.
