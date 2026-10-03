# stockbot/position — 보유 관리

체결된 포지션 1건 + 가격 틱 1개 → `ManageResult`(HOLD/트레일/익절/사다리/청산) 를 만든다.
입력 = `Position` 스냅샷 + `ManageContext` · 출력 = `ManageResult`. 보유 관리의 정본은 Rust(`stock-position`·`stock-host` 러너)이고, 이 패키지는 그 이관 전 Python 판정 커널이다(매매 권한 없음, 측정·분석 재현 소비자만).

`ManageResult.reason` 은 판정 어휘이고 `ManageResult.reason_facts` 는 **그 분기가 실제로 소비한 숫자**
(스톱 레벨·MFE R·목표가·거래일 수·정체 봉 수…)다(STR-19 — 원장에 문장을 저장하지 않는다).

## 1. 핵심 결정

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `position_manager.py` | `PositionManager`(틱 → `ManageResult`) | `scenario.preentry_rescenario`(구 진입 판정 경로) |
| `models.py` | `Position`·`PositionState`·`PositionAction`·`ManageParams`·`ManageContext`·`ManageResult`·`ManageAlternative`·`load_manage_params()` | position·learning·entry·strategies |
| `keys.py` | `make_position_key()`·`split_position_key()`·`symbol_of_key()` — (symbol, strategy_id) 복합 키 | app·risk·position |

## 2. 스탑·트레일·익절

| 파일 | 진입점 | 역할 |
|---|---|---|
| `stop_manager.py` | `raise_only()`·`breakeven_stop()`·`trail_stop()`·`structure_trail_lo()`·`arm_breakeven_stop()`·`pyramid_new_stop()` | **raise-only 불변식의 단일 집** |
| `chandelier.py` | `chandelier_stop()`·`chandelier_exit_outcome()`·`tier_atr_mult()` | ATR 트레일(순수·look-ahead 안전 labeler) |
| `trail_defer.py` | `should_defer_trail_raise()` | 트레일 조임 보류 |
| `take_profit_manager.py` | `tp_target()`·`tp1_target_price()`·`scale_out_qty()` | TP1/TP2 순수 수학 |
| `time_stop.py` | `compute_time_stop()`·`TimeStopParams`·`TimeStopDecision`·`resolve_trading_days_held()` | 정체 구간 시간 손절 + 보유 거래일 수 산출(보유 상한 입력·live/shadow 단일 소스) |

## 3. 재판정·선제 청산

| 파일 | 진입점 | 역할 |
|---|---|---|
| `exit_forecast.py` | `compute_exit_forecast()`·`ForecastLean`·`ExitForecastParams` | 다요인 exit 성향(순수) |
| `intraday_reeval.py` | `reeval_intraday_structure()` | 당일 구조 재판정(지평 미상·일봉 패턴 부재 시 폴백) |
| `pattern_reeval.py` | `reeval_patterns()`·`PatternHit` | 보유 중 차트패턴 재판정 |
| `news_invalidation.py` | `evaluate_news_invalidation()`·`NewsDisclosureMonitor` | 악재 공시 즉시 청산 트리거 |
| `rescenario.py` | `decide_rescenario()`·`select_rescenario_snapshot()` | 재진입 없는 시나리오 갱신 |
| `strategy_remap.py` | `decide_pattern_strategy_remap()` | 보유 중 패턴 → `strategy_id` 재매핑(재진입 0) |
| `dynamic_manage.py` | `should_reverse_signal_exit()`·`modulate_tp_ladder()` | 역신호·동적 TP |
| `conviction_modulate.py` | `modulate_levers()`·`structure_lo_raise_candidate()` | conviction 기반 승자측 레버 변조 |

## 4. 계약·불변식

- **raise-only**: 롱 스탑은 올릴 수만 있다. 모든 스탑 변경은 `stop_manager.raise_only()` 한 함수를 통과한다. 손실 회피용 스탑 확대는 금지.
- **주문 능력 0**: 브로커 호출 없음. 청산 발주는 Rust `stock-execd` 뿐이다.
- **시장 중립**: KR/US 가 같은 decider 를 쓴다 — 시장별 차이는 `ManageParams` 주입과 `ManageContext` 축 유무로만 표현한다.
- **순수 판정 층**: `exit_forecast`·`intraday_reeval`·`pattern_reeval`·`rescenario`·`strategy_remap`·`trail_defer`·`conviction_modulate`·`dynamic_manage`·`chandelier`·`time_stop`·`take_profit_manager` 는 I/O 0(`pure · trade-inert`).
- **경로 비의존**: `stockbot.shared.paths` 를 import 하지 않는다.
- **사다리 = 계획된 2차 진입만**. 충동적 물타기 경로는 없다.
- 청산 경로는 kill switch·entry pause 로 막지 않는다(그 게이트는 신규 진입 전용).
- **지평 = `SWING` / `ACCUMULATE`**(`STRATEGY.md` §1 지평 태그). 단타(DAY) 축과 장마감 하드컷
  (구 `eod_flatten.py`)·DAY→SWING 승격(`PositionAction.PROMOTE_TO_SWING`·`ManageResult.new_style`·
  `intraday_reeval.is_day_style`)은 STR-3 으로 삭제됐다 — 당일 청산은 관리 3경우(무효화·목표
  도달·본절 stop)뿐이고, 지평 만료는 **보유 상한**(아래)이 담당한다.
- **보유 상한(STR-16)**: `ManageParams.holding_limit_trading_days`(기본 60거래일) ≤
  `ManageContext.trading_days_held` 이면 `FULL_EXIT` reason `holding_limit`. 분기 순서는 time-stop
  **위**·그 외 전 분기 **아래**. 입력 None(진입 거래일 미스탬프·캘린더 미상) = 미발화,
  `style_at_entry == "ACCUMULATE"` 제외(§7-2 12개월 재심사가 그 지평의 상한).
- **피라미딩 arm 시 미체결 사다리 leg 전량 회수**(STR-4·`STRATEGY.md` §7-1): 계획 리스크는
  포지션당 단일 원장으로 예약한다 — 집행은 Rust 러너가 한다(구 Python 집행층은 삭제).

## 5. 상태 파일·원장

| 대상 | 위치 |
|---|---|
| 청산 사유·net R 저널 | `../learning/exit_attribution/journal_writer.py`(TradeEvent 원장) |

## 6. 테스트

`tests/unit/` — `test_position_manager.py`·`test_stop_manager.py`·`test_time_stop.py`·`test_trail_defer.py`·`test_exit_forecast.py`·`test_news_invalidation.py`·`test_rescenario.py`·`test_rescenario_manage.py`.

## 7. 알려진 한계 (코드 주석에서 확인된 것만)

- `models.py:87` — pre-TP1 giveback 보호(`arm_r`)는 **미검증 prior** 다.
- `exit_forecast.py:16,302` — `regime_state` 가 None(264봉 미충족)이면 레짐 축은 bias 0 으로 무시된다.
- `models.py:437,447` — chandelier·트레일 스탬프가 없는 구 포지션은 해당 항을 평가하지 않고 fixed-R 로 폴백한다.
- `position_manager.py` 보유 상한 — §7-3 ACCUMULATE 승격 조건(TP1 실현 ∧ HIDDEN_GEM ≥3 ∧ 시장 방향
  게이트)은 `ManageContext` 에 입력이 없어 "승격 미충족"을 기본값으로 보고 청산한다(PLAN STR-10).

관련 문서: `../../ARCHITECTURE.md` §1 · `../../STRATEGY.md`(관리 규칙 정본) · `../../PLAN.md`.
