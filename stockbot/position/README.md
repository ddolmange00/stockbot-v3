# stockbot/position — 보유 관리

보유 관리 계약(`Position`·`ManageContext`·`ManageParams`·`ManageResult`)과 그 순수 정책 커널이다.
보유 관리의 정본은 Rust(`stock-position` 정책·`stock-host` 러너)이고, 틱 → `ManageResult` 를 내던 Python 결정기 `position_manager.py`(`PositionManager`)는 STR-25 S3(2026-10-03)에서 삭제됐다. Rust 포트가 끝난 정책 커널 `take_profit_manager`·`time_stop`·`trail_defer` 는 가동 진입점 import 폐포 밖이라 STR-25 정리(2026-10-04)에서 삭제됐다 — 정본 = Rust `stock-position` `policies/take_profit.rs`·`time_stop.rs`·`trail.rs`, 원본 대조값 = `rust/stock-position/tests/fixtures/policy_parity.json`(생성기 `scripts/parity/gen_policy_parity.py` 는 `e7229a5d` 에 동결). ⑥.5 피라미딩(`stop_manager.pyramid_new_stop`·구 결정기 `_maybe_pyramid`)과 다요인 exit-forecast(`exit_forecast.compute_exit_forecast`)는 Rust 로 이식됐다(2026-10-04) — 정본 = `stock-position` `policies/{forecast,pyramid}.rs`·`PositionEvent::PyramidRequested`, 호스트 생산자 = `stock-host` `composition/manage.rs`("Exit forecast"·"Pyramiding"), 원본 대조값 = `rust/stock-position/tests/fixtures/manage_grid_parity.json`(생성기 `scripts/parity/gen_manage_grid_parity.py`, 원본 리비전 `db8a9920`). `stop_manager.py` 는 삭제됐다. 남은 `conviction_modulate.modulate_levers`·`dynamic_manage.modulate_tp_ladder`(lean 으로 트레일·본절 arm·giveback·time-stop·TP 거리/비율을 변조)는 `STRATEGY.md` §7-1 이 그 값들을 고정 수치로 정하고 변조를 정의하지 않아 Rust 에 **이식하지 않았다** — 대표님 결정(명세 개정 후 이식 또는 폐기) 전까지 보존하며, 두 모듈이 `ForecastLean` 을 import 하므로 `exit_forecast.py` 도 함께 남는다(Rust 이식 완료·가동 소비자 0). 매매 권한은 없다. 패키지 루트는 아무것도 재노출하지 않는다 — 하위 모듈을 직접 import 한다.

`ManageResult.reason` 은 판정 어휘이고 `ManageResult.reason_facts` 는 **그 분기가 실제로 소비한 숫자**
(스톱 레벨·MFE R·목표가·거래일 수·정체 봉 수…)다(STR-19 — 원장에 문장을 저장하지 않는다).

## 1. 핵심 결정

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `models.py` | `Position`·`PositionState`·`PositionAction`·`ManageParams`·`ManageContext`·`ManageResult`·`ManageAlternative`·`load_manage_params()` | position·learning·entry·strategies |

## 2. 스탑·트레일·익절

| 파일 | 진입점 | 역할 |
|---|---|---|
| `chandelier.py` | `chandelier_stop()`·`chandelier_exit_outcome()`·`tier_atr_mult()` | ATR 트레일(순수·look-ahead 안전 labeler) |

## 3. 재판정·선제 청산

악재 공시 즉시 청산(구 `news_invalidation.py`)은 Rust `stock-strategy` `disclosure::exit_trigger`(STR-26)가 소유한다 — Python 원본은 STR-25 (C)에서 삭제.

| 파일 | 진입점 | 역할 |
|---|---|---|
| `exit_forecast.py` | `compute_exit_forecast()`·`ForecastLean`·`ExitForecastParams` | 다요인 exit 성향(순수) — Rust 이식 완료, 아래 두 모듈의 import 때문에 보존 |
| `pattern_reeval.py` | `reeval_patterns()`·`PatternHit` | 보유 중 차트패턴 재판정 |
| `dynamic_manage.py` | `should_reverse_signal_exit()`·`modulate_tp_ladder()` | 역신호·동적 TP |
| `conviction_modulate.py` | `modulate_levers()`·`structure_lo_raise_candidate()` | conviction 기반 승자측 레버 변조 |

## 4. 계약·불변식

- **raise-only**: 롱 스탑은 올릴 수만 있다. 손실 회피용 스탑 확대는 금지(정본 = Rust `stock-position` `breakeven::raise_only`·reducer 불변식).
- **주문 능력 0**: 브로커 호출 없음. 청산 발주는 Rust `stock-execd` 뿐이다.
- **시장 중립**: KR/US 가 같은 decider 를 쓴다 — 시장별 차이는 `ManageParams` 주입과 `ManageContext` 축 유무로만 표현한다.
- **순수 판정 층**: `exit_forecast`·`pattern_reeval`·`conviction_modulate`·`dynamic_manage`·`chandelier` 는 I/O 0(`pure · trade-inert`).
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

`tests/unit/` — `test_position_manager.py`·`test_stop_manager.py`·`test_exit_forecast.py`·`test_conviction_modulate.py`·`test_dynamic_manage.py`·`test_rescenario.py`(`pattern_reeval`). 삭제된 커널(`take_profit_manager`·`time_stop`·`trail_defer`)의 동작은 `rust/stock-position/tests/golden_policies.rs` 가 검사한다.

## 7. 알려진 한계 (코드 주석에서 확인된 것만)

- `models.py:87` — pre-TP1 giveback 보호(`arm_r`)는 **미검증 prior** 다.
- `exit_forecast.py:16,302` — `regime_state` 가 None(264봉 미충족)이면 레짐 축은 bias 0 으로 무시된다.
- `models.py:437,447` — chandelier·트레일 스탬프가 없는 구 포지션은 해당 항을 평가하지 않고 fixed-R 로 폴백한다.
- 보유 상한 — §7-3 ACCUMULATE 승격 조건(TP1 실현 ∧ HIDDEN_GEM ≥3 ∧ 시장 방향 게이트)은 `ManageContext` 에
  입력이 없어 "승격 미충족"을 기본값으로 본다(PLAN STR-10, 집행은 Rust 러너).

관련 문서: `../../ARCHITECTURE.md` §1 · `../../STRATEGY.md`(관리 규칙 정본) · `../../PLAN.md`.
