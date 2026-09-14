# stockbot/position — 보유 관리

체결된 포지션 1건 + 가격 틱 1개 → `ManageResult`(HOLD/트레일/익절/사다리/청산) 를 만든다.
입력 = `Position` 스냅샷 + `ManageContext` · 출력 = `ManageResult` → `stockbot/risk` hard check → `stockbot/execution`.

## 1. 핵심 결정

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `position_manager.py` | `PositionManager`(틱 → `ManageResult`) | `app.runtime.order_loop`·`observe_loop`·`learning.measurement.manage_resim`·`execution.us_shadow_book`(US shadow 관리 격자) |
| `models.py` | `Position`·`PositionState`·`PositionAction`·`ManageParams`·`ManageContext`·`ManageResult`·`ManageAlternative`·`load_manage_params()` | position·learning·app·surface·analysis·entry·strategies |
| `keys.py` | `make_position_key()`·`split_position_key()`·`symbol_of_key()` — (symbol, strategy_id) 복합 키 | app·risk·position |
| `position_store.py` | `RuntimeStateStore`·`RuntimeState`·`OpenBuyIntent`·`PyramidAddMarker`·`LadderTrigger`·`build_rehydrate_plan()` | `order_loop`·portfolio·surface |

## 2. 스탑·트레일·익절

| 파일 | 진입점 | 역할 |
|---|---|---|
| `stop_manager.py` | `raise_only()`·`breakeven_stop()`·`trail_stop()`·`structure_trail_lo()`·`arm_breakeven_stop()`·`pyramid_new_stop()` | **raise-only 불변식의 단일 집** |
| `chandelier.py` | `chandelier_stop()`·`chandelier_exit_outcome()`·`tier_atr_mult()` | ATR 트레일(순수·look-ahead 안전 labeler) |
| `trail_defer.py` | `should_defer_trail_raise()` | 트레일 조임 보류 |
| `take_profit_manager.py` | `tp_target()`·`tp1_target_price()`·`scale_out_qty()` | TP1/TP2 순수 수학 |
| `time_stop.py` | `compute_time_stop()`·`TimeStopParams`·`TimeStopDecision` | 정체 구간 시간 손절 |
| `eod_flatten.py` | `eod_flatten_due()`·`EodFlattenParams` | 장마감 하드컷 |

## 3. 재판정·선제 청산

| 파일 | 진입점 | 역할 |
|---|---|---|
| `anticipatory_exit.py` | `evaluate_anticipatory_exit()` | 구조 붕괴 확정 시 스톱 도달 前 청산 |
| `close_confirm_break.py` | `close_confirm_window_due()` | 레벨 이탈 종가 확정 판정 |
| `exit_forecast.py` | `compute_exit_forecast()`·`ForecastLean`·`ExitForecastParams` | 다요인 exit 성향(순수) |
| `ladder_forecast_gate.py` | `should_allow_ladder_leg_add()`·`should_reap_volume_gone_forecast()` | 2차 leg·VOLUME_GONE 게이트 |
| `intraday_reeval.py` | `reeval_intraday_structure()`·`is_day_style()` | 당일 구조 재판정 |
| `pattern_reeval.py` | `reeval_patterns()`·`PatternHit` | 보유 중 차트패턴 재판정 |
| `news_invalidation.py` | `evaluate_news_invalidation()`·`NewsDisclosureMonitor` | 악재 공시 즉시 청산 트리거 |
| `rescenario.py` | `decide_rescenario()`·`select_rescenario_snapshot()` | 재진입 없는 시나리오 갱신 |
| `strategy_remap.py` | `decide_pattern_strategy_remap()` | 보유 중 패턴 → `strategy_id` 재매핑(재진입 0) |
| `dynamic_manage.py` | `should_reverse_signal_exit()`·`modulate_tp_ladder()`·`should_promote_to_swing()` | 역신호·동적 TP·스윙 승격 |
| `conviction_modulate.py` | `modulate_levers()`·`structure_lo_raise_candidate()` | conviction 기반 승자측 레버 변조 |

## 4. 계약·불변식

- **raise-only**: 롱 스탑은 올릴 수만 있다. 모든 스탑 변경은 `stop_manager.raise_only()` 한 함수를 통과한다. 손실 회피용 스탑 확대는 금지.
- **주문 능력 0**: 브로커 호출 없음. 실제 청산 발주는 `stockbot/execution`.
- **시장 중립**: KR/US 가 같은 decider 를 쓴다 — 시장별 차이는 `ManageParams` 주입과 `ManageContext` 축 유무로만 표현한다(US 는 `bars_held` 미주입 = KR 완료봉 time-stop 미발화, `execution/us_shadow_book.py`).
- **순수 판정 층**: `anticipatory_exit`·`close_confirm_break`·`exit_forecast`·`intraday_reeval`·`pattern_reeval`·`rescenario`·`strategy_remap`·`trail_defer`·`conviction_modulate`·`dynamic_manage`·`ladder_forecast_gate`·`chandelier`·`time_stop`·`take_profit_manager` 는 I/O 0(`pure · trade-inert`).
- **경로 비의존**: `stockbot.shared.paths` 를 import 하지 않는다. `RuntimeStateStore(state_dir)` 처럼 디렉터리를 주입받는다.
- **사다리 = 계획된 2차 진입만**. 충동적 물타기 경로는 없다(`ladder_forecast_gate` 가 계획 leg 만 허용).
- 청산 경로는 kill switch·entry pause 로 막지 않는다(그 게이트는 신규 진입 전용).

## 5. 상태 파일·원장

| 대상 | 위치 |
|---|---|
| 런타임 상태(포지션·open intent·사다리 트리거) | `RuntimeStateStore` → `<state_dir>/runtime_state.json` (state_dir 은 `app` 이 `resolve_state_dir()`·`run_mode` 파티션으로 주입) |
| 청산 사유·net R 저널 | `../learning/exit_attribution/journal_writer.py`(TradeEvent 원장) |

## 6. 테스트

`tests/unit/` — `test_position_manager.py`·`test_position_store.py`·`test_stop_manager.py`·`test_time_stop.py`·`test_trail_defer.py`·`test_exit_forecast.py`·`test_anticipatory_exit.py`·`test_news_invalidation.py`·`test_rescenario.py`·`test_rescenario_manage.py`·`test_ladder_forecast_gate.py`·`test_manage_freshness.py`·`test_manage_resim*.py`.

## 7. 알려진 한계 (코드 주석에서 확인된 것만)

- `models.py:87` — pre-TP1 giveback 보호(`arm_r`)는 **미검증 prior** 다.
- `exit_forecast.py:16,302` — `regime_state` 가 None(264봉 미충족)이면 레짐 축은 bias 0 으로 무시된다.
- `models.py:437,447` — chandelier·트레일 스탬프가 없는 구 포지션은 해당 항을 평가하지 않고 fixed-R 로 폴백한다.
- `anticipatory_exit.py:107` — RVOL 미확인이면 보수적으로 HOLD.
- `dynamic_manage.py:123` — `bars_held` 가 None 이면 스윙 승격은 항상 False.

관련 문서: `../../ARCHITECTURE.md` §1 · `../../STRATEGY.md`(관리 규칙 정본) · `../../PLAN.md`.
