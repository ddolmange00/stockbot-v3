# stockbot/execution — 집행 (발주 유일 지점)

주문의 수명주기를 소유한다: 상태기계 → 브로커 제출 → 체결/거절 대조 → 소유권 판정.
입력 = `EntryDecision`/청산 결정 · 출력 = 체결(fill) + OSM 전이 → `stockbot/position`·`stockbot/learning`.
브로커에 상태를 바꾸는 호출을 내는 코드는 **이 패키지에만** 있다.

## 1. 주문 수명주기 (KR)

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `order_state_machine.py` | `OrderStateMachine`·`OrderState`·`OrderEvent`·`OrderRecord`·`TransitionResult` | `app.runtime.order_loop`·execution |
| `order_sidecar.py` | `OrderSidecarRegistry`·`OrderSidecar` | `order_loop` |
| `order_reconciler.py` | `Reconciler`·`classify()`·`ReconcileFinding`·`MismatchCause` | `order_loop` |
| `position_ownership.py` | `classify_holdings()`·`OwnershipStatus`·`OwnershipReport` | `order_loop` |

## 2. 브로커 씸 (`brokers/`)

| 파일 | 진입점 | 역할 |
|---|---|---|
| `brokers/broker_order_client.py` | `BrokerOrderClient` | 상태 변경 브로커 경로의 **유일한 구조적 타이핑 씸** |
| `brokers/kis_order_client.py` | `KisOrderClient`(`submit_buy`/`submit_sell`/`cancel`/`replace`)·`OrderGateError`·`OrderAck` | KR 실주문 클라이언트(기본 잠김) |
| `brokers/shadow_broker.py` | `PaperBroker`·`PaperBrokerParams`·`PaperFill` | 결정론 체결 시뮬레이터(shadow) |
| `brokers/broker_order_view.py` | `BrokerOrderView`·`BrokerOrderStatus` | 브로커 진실 스냅샷(대조 씸) |
| `brokers/kis_holding_view.py` | `build_paper_broker_views()`·`build_paper_entry_view()`·`build_paper_exit_view()` | 잔고 기반 브로커-뷰 추론 |

## 3. US 레인 (`us_*` 규약)

| 파일 | 진입점 | 역할 |
|---|---|---|
| `us_kis_order_client.py` | `UsKisOrderClient`·`UsOrderType`·`UsOrderGateError`·`order_excd()` | US 실주문(라이브 전용·지정가 전용) |
| `us_order_state.py` | `UsOrderStateMachine`·`UsOrderState`·`UsOrderEvent`·`allowed_events()` | 순수·오프라인 OSM(PENDING 합법) |
| `us_order_query.py` | `fetch_open_orders()`·`fetch_fills()`·`fetch_holdings()`·`parse_*()` | 미체결(nccs)·체결(ccnl)·잔고 read side |
| `us_fill_reconcile.py` | `apply_fills()`·`reconcile_open_orders()` | 체결 진실 → OSM 델타(fail-closed) |
| `us_order_churn.py` | `ChurnGuard` | 반복 발주 원천 차단 |
| `us_shadow_book.py` | `UsShadowBook`·`UsEntryRiskGate`·`UsPendingLeg`·`UsShadowPosition`·`us_manage_params()`·`replay_journal()` | US 반사실 장부(실주문 0·crash-only) |

## 4. 계약·불변식

- **발주 유일 지점**: 상태를 바꾸는 브로커 호출은 `brokers/kis_order_client.py`·`us_kis_order_client.py` 두 클라이언트뿐이고, 이를 호출하는 곳은 `../app/runtime/order_loop.py`(KR)·`../app/us_order_runner.py`(US) 다.
- **3중 게이트(기본 잠김)**: `KIS_ENV=prod` ∧ `ENABLE_TRADING=true` ∧ `CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`. 조건마다 **각자의** `OrderGateError` / `UsOrderGateError` 를 던진다(`_assert_can_trade`).
- **발주 재시도 금지**: 제출 경로는 `retry_on_transport_error=False`·`retry_on_rate_limit=False` — 중복 발주 위험 차단.
- **제출 실패 = UNKNOWN(fail-closed)**: `submit_buy`/`submit_sell` 이 raise 하면 OSM 은 UNKNOWN 으로 표시되고 reconcile 이 운명을 소유한다. 성공으로 강등하지 않는다.
- **브로커가 진실**: 로컬 상태기계는 캐시다(`order_reconciler.py` docstring).
- **kill·일손실 발동 = 미체결 BUY 전량 취소(STR-15 · `STRATEGY.md` §8)**: `order_loop._cancel_resting_buys_on_halt` 가 OSM 의 non-terminal BUY 마다 sidecar 의 ODNO/org_no 로 `KisOrderClient.cancel` 을 요청하고 `request_cancel`(→`PENDING_CANCEL`)로 전이시킨다. **취소 ACK 는 종결이 아니다** — `PENDING_CANCEL` 은 non-terminal 이라 그 심볼의 working-order 게이트가 살아 신규 진입이 계속 막히고, 종결은 reconcile 의 ODNO 조회만 확정한다. 취소할 수 없는 주문(ACK 전 제출 = 브로커 id 부재, 또는 cancel API 실패)은 성공으로 강등하지 않고 `mark_unknown` 으로 고정해 `symbols_blocking_new_orders` 에 올린다. SELL 은 한 건도 건드리지 않는다(EXIT-always-allowed). 사유 어휘 = `kill_cancel`.
- **US limit-only**: US 매수는 지정가 계열(`00`/`32` LOO/`34` LOC)만 — 시장가 매수 코드가 KIS 계약에 없다. `limit_price` ≤ 0 이면 제출 전에 `ValueError`.
- **토스 격리**: 주문·포지션 관리 그래프는 `stockbot/integrations/toss` 를 import 하지 않는다(`tests/unit/test_process_boundary.py`).
- **경로 비의존**: `stockbot.shared.paths` 를 import 하지 않는다 — 장부·사이드카 경로는 호출자가 주입한다(`UsShadowBook(path=...)`).
- **US 등록 거버너 = 단일 장부**: `UsShadowBook.register_scenarios(gate=UsEntryRiskGate)` 는 KR+US 합산 NAV(KRW)를 분모로 계획별 gross·총-R heat 를 판정한다(판정식 = `../risk/portfolio_gates.py`, 임계 = KR 과 같은 env SSOT `load_portfolio_risk_limits`). 한 틱에 여러 계획을 등록해도 앞서 등록한 몫이 projected 에 누적된다. 게이트 조립 실패(환율 stale·NAV<=0)는 **등록 전체 보류**이며 캡 무력화가 아니다(`UsEntryRiskGate.__post_init__` fail-loud).
- **US 게이트 회계 영속**: book `equity` 블록(`realized_net_usd_today`·`today_trading_date`·`peak_nav_krw`·`session_anchor_nav_krw`·`anchor_trading_date`)이 재기동 후에도 일손실·누적 DD 를 잇는다. 당일 누적·앵커 롤은 `reap_expired_pending`(D-day 경계) 한 지점이 소유하고, peak 은 HWM 이라 날짜로 리셋하지 않는다. 구 book(키 부재)은 0/None 으로 정직 복원한다.
- **스톱 래칫 = leg 회수**: 스톱이 오르면 **사유와 무관하게** 새 스톱 이하의 미체결 지정가 leg 을 취소한다(`_reap_pending_under_stop`) — 스톱 아래 매수는 체결 즉시 스톱아웃이라 왕복 비용만 남는다. 계획 무효화가 아니므로 `invalidated_symbols` 에 넣지 않는다.
- **US 관리 판정 = KR 위임**: `UsShadowBook._manage_open_position` 은 본전 arm·TP1/TP2·트레일·giveback 을 `../position/position_manager.py` 의 `PositionManager.manage()` 로 넘기고 체결·원장·영속만 소유한다. 시장 파라미터는 필수 인자 `manage_params`(기본값 없음) 로 주입하며 `us_manage_params()` 가 US 가 집행할 수 없는 제안(ADD·승격·재시나리오·전략 재매핑)을 끈다. 스톱 관통·계획 target·보유 **세션** time-stop 3 단은 US 고유 체결 규약/축이라 위임 밖에 남는다.

## 5. 상태 파일·원장

| 대상 | 경로 함수(`stockbot/shared/paths.py`) |
|---|---|
| KR shadow 장부 | `shadow_book_path()` · 비교팔 `shadow_comparison_book_dir()` |
| US shadow 장부 | `stockbot/shared/us_paths.py` `US_SHADOW_BOOK_FILENAME = "us_shadow_book.json"` 을 러너가 state 루트 아래로 주입(KR observe 패스도 같은 상수로 **판독**) |
| 런타임 주문·포지션 상태 | `../position/position_store.py` `RuntimeStateStore` → `<state_dir>/runtime_state.json` |
| 체결·전이 저널 | `../learning/exit_attribution/journal_writer.py` |

## 6. 테스트

`tests/unit/` — `test_order_state_machine.py`·`test_order_sidecar.py`·`test_reconciler.py`·`test_broker_order_client.py`·`test_kis_order_client.py`·`test_kis_order_records.py`·`test_shadow_broker.py`·`test_broker_flow.py`·`test_position_ownership.py`·`test_us_order_state.py`·`test_us_order_reconcile.py`·`test_us_shadow_book.py`, 경계 = `test_process_boundary.py`.

## 7. 알려진 한계 (코드 주석에서 확인된 것만)

- `us_kis_order_client.py:33` — 모의(paper) 매도 TR 은 저장소 기준이 자기모순이라 **미확인**. 실전 TR 만 1차 출처로 확정돼 있다.
- `us_order_query.py:8` — 잔고/미체결의 `OVRS_EXCG_CD` 코드 불일치는 미확인이며 조회측이 흡수한다.
- `us_shadow_book.py:1330,3132` — 마지막 mark 가 장외/미확인(None)이면 무시세 강제청산을 사유와 함께 **유예**한다.
- `us_shadow_book.py:1427` — 자본 기준 전환 정리 청산(OWN-9 `flatten_nav_basis`)도 같은 mark 규율을 쓰고, 유예가 `US_SHADOW_STALE_SESSIONS` 를 넘으면 마지막 관측가로 닫으며 체결가 출처를 `reason_facts.mark_basis` 로 각인한다. 대상은 요청 시점 소유 스냅샷(`symbols_at_request`·`plan_ids_at_request`)뿐이고, 미완결 동안 러너는 등록 자체를 보류한다(`nav_basis_flatten_pending`).
- US 주문 러너는 별도 프로세스이며 현재 미기동이다(`../../ARCHITECTURE.md` §2).

관련 문서: `../../ARCHITECTURE.md` §2·§5 · `../../PLAN.md`(LIVE 게이트).
