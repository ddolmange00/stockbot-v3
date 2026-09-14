# trade/manage — 보유 포지션 관리

체결 이후의 포지션을 틱마다 평가해 **HOLD / 스톱 상향 / 부분익절 / 청산 / 증량**을 판정한다. 순수 결정기이며 브로커를 부르지 않는다.

```
Position(스냅샷) + ManageContext(한 틱) 
   → position_manager (중앙 결정기)
        ├ stop_manager      (스톱 — 상향만)
        ├ take_profit_manager (TP1/TP2 사다리)
        ├ time_stop / trail_defer / dynamic_manage / conviction_modulate
        ├ exit_forecast     (다요인 청산 기울기)
        ├ anticipatory_exit / close_confirm_break / eod_flatten
        └ pattern_reeval / intraday_reeval / rescenario / strategy_remap
   → ManageResult → order_loop(집행) · shadow_lifecycle(반사실)
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `position_manager.py` | (포지션 + 한 틱) → `ManageResult` 중앙 순수 결정기 | `PositionManager` | order_loop, shadow_lifecycle, manage_resim |
| `models.py` | `Position`·`ManageContext`·`ManageResult`·`ManageParams`·액션 enum | `PositionAction`, `Position`, `ManageResult`, `load_manage_params` | order_loop, observe_loop, shadow_lifecycle, trade_journal_sink, surface_export, learn 측정, desk_methodology |
| `position_store.py` | durable 런타임 상태 + 부팅 재수화(rehydrate) 계획 | `RuntimeStateStore`, `RuntimeState`, `build_rehydrate_plan` | order_loop, surface_export, capital_accounting |
| `keys.py` | (symbol, strategy_id) 복합 포지션 신원 | `make_position_key`, `split_position_key` | order_loop, observe_loop, shadow_lifecycle, position_store, risk_engine |
| `stop_manager.py` | 스톱 상향 전용(raise-only) 불변식의 유일한 집 | `raise_only`, `breakeven_stop`, `trail_stop`, `arm_breakeven_stop`, `pyramid_new_stop` | order_loop, shadow_lifecycle, position_manager, manage_resim |
| `take_profit_manager.py` | TP1/TP2 목표가·분할 수량 계산 | `tp_target`, `tp1_target_price`, `scale_out_qty` | position_manager |
| `time_stop.py` | 죽은 돈(dead money) 구간의 시간 손절 | `compute_time_stop`, `TimeStopDecision` | position_manager |
| `exit_forecast.py` | 무상관 다축으로 청산 기울기(lean)를 만드는 순수 예측기 | `compute_exit_forecast`, `ExitForecast`, `ForecastLean` | position_manager, dynamic_manage, conviction_modulate, ladder_forecast_gate, trail_defer |
| `ladder_forecast_gate.py` | 계획 사다리 2차 leg·VOLUME_GONE 의 forecast 게이트 | `evaluate_ladder_forecast`, `should_allow_ladder_leg_add` | order_loop, shadow_lifecycle |
| `conviction_modulate.py` | conviction lean 기반 승자측 레버 변조 | `modulate_levers` | position_manager |
| `dynamic_manage.py` | 역신호 청산·동적 TP 사다리·스타일 승격 판정 | `should_reverse_signal_exit`, `modulate_tp_ladder`, `should_promote_to_swing` | position_manager |
| `trail_defer.py` | 트레일 상향 보류 판정 | `should_defer_trail_raise` | position_manager |
| `anticipatory_exit.py` | 구조 붕괴 확정 시 스톱 도달 前 선제 청산 | `evaluate_anticipatory_exit` | observe/order_loop, shadow_lifecycle |
| `close_confirm_break.py` | 레벨 이탈을 세션 마감 확정가로 최종 판정 | `close_confirm_window_due`, `CloseConfirmParams` | observe_loop, shadow_lifecycle |
| `eod_flatten.py` | 단타 전략의 장마감 하드컷 | `eod_flatten_due` | observe/order_loop, shadow_lifecycle |
| `news_invalidation.py` | 보유 중 악재 공시 즉시청산 결정론 트리거 | `evaluate_news_invalidation`, `NewsDisclosureMonitor` | observe/order_loop, shadow_lifecycle |
| `pattern_reeval.py` | 보유 중 완료 일봉 차트패턴 재판정 | `reeval_patterns`, `PatternHit` | observe/order_loop, intraday_reeval, rescenario, preentry_rescenario |
| `intraday_reeval.py` | 당일(단타) 축 장중 구조 재판정 | `reeval_intraday_structure`, `is_day_style` | observe_loop, rescenario |
| `rescenario.py` | 재진입 없는 관리 시나리오 갱신 제안 | `decide_rescenario`, `select_rescenario_snapshot` | position_manager |
| `strategy_remap.py` | 보유 중 패턴 → 동족 스윙 `strategy_id` 재매핑 | `decide_pattern_strategy_remap` | position_manager |

## 계약·불변식

- **스톱은 올릴 수만 있다.** 모든 스톱 변경이 `stop_manager.raise_only`를 통과한다 — 손실 회피 목적 확대는 구조적으로 불가능하다.
- **1R 리스크 예산 고정**: 스톱 폭이 넓어지면 수량이 줄어든다.
- **물타기는 계획된 사다리만**. 충동적(무계획) 추가매수는 없고 anti-martingale이 유지된다. 수익 중 증량(불타기)은 계획·예산 내에서 허용.
- **손실 단타 → 스윙 전환 금지.** 수익 잔량만 EXTEND/PROMOTE_TO_SWING 대상이다(`dynamic_manage`).
- 이 패키지는 순수하다 — 브로커·네트워크·뮤테이션이 없다. 같은 입력이면 같은 `ManageResult`.
- 데이터 결손은 청산을 날조하지 않는다: 보유일수 미배선이면 time-stop은 HOLD, RVOL 미측정이면 선제청산은 보수적 HOLD.

## 상태 파일

| 파일 | 소유 | 비고 |
|---|---|---|
| `runtime_state.json` (`position_store._STATE_FILENAME`) | `RuntimeStateStore` | 모드 파티션 state dir 하위. 합성 스톱의 안전 기반 — 부팅 재수화 불가 시 HALT |

경로 루트는 호출부(`order_loop`)가 `run_mode.resolve_partition()`으로 주입한다.

## 테스트

`tests/unit/` 중 `trade.manage` 를 import 하는 파일 56개 — `test_position_manager.py`, `test_stop_manager.py`, `test_position_store.py`, `test_time_stop.py`, `test_exit_forecast.py` 계열.

## 알려진 한계

- `ManageContext`의 다수 축(chandelier ATR 스탬프, MAE 추적, 레짐 상태, 섹터 RS, 분봉 스윙 저)은 미스탬프/미배선 시 중립으로 떨어져 해당 항이 평가되지 않는다.
- `risk_cut_done` 영속이 라이브 경로에서 미배선이라, 재기동 시 그 상태가 승계되지 않는다(`models.py` 주석에 명시).
