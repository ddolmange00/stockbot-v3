# stockbot/risk — 리스크 단일 초크포인트

진입 제안 1건을 hard block / soft penalty 로 판정하고, 포트폴리오 단위 상한과 운영자 스위치(kill·pause·arm)를 소유한다.
입력 = 진입 제안 + `RiskContext`(포지션·자본·노출) · 출력 = `RiskResult` → `stockbot/entry.entry_decider` → `stockbot/execution`.

## 1. 모듈

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `risk_engine.py` | `RiskEngine.evaluate`(**단일 초크포인트**)·`RiskParams` | `app.runtime.order_loop`·`observe_loop`·portfolio·analysis |
| `models.py` | `HardBlockCode`·`SoftPenaltyCode`·`RiskContext`·`PortfolioState`·`SoftPenalty`·`RiskResult` | risk·entry·app·portfolio·analysis |
| `portfolio_gates.py` | `daily_loss_breached()`·`cumulative_drawdown_breached()`·`gross_exposure_breached()`·`portfolio_heat_breached()`·`stop_width_breached()`·`rr_too_low()`·`risk_flag_blocked()`·`stale_danger_zone()`·`symbol_notional_cap_breached()`·`unrealized_mark_krw()` | `risk_engine`·app·portfolio |
| `portfolio_allocator.py` | `allocate_portfolio()`·`allocator_cap_for_entry()`·`AllocationCap`·`AllocationPlan` | `app.runtime` |
| `kill_switch.py` | `KillSwitch`·`read_active()`·`read_pause_active()` | app·surface(판독만)·scripts(판독만) |
| `us_kill_switch.py` | `UsKillSwitch`·`read_active()` | `app.us_shadow_runner`·`app.us_order_runner` |
| `entry_freeze_gate.py` | `evaluate_gate()`·`union_blocked_symbols()`·`GateAction`·`GateDecision` | `app.runtime` |
| `trading_arm.py` | `read_trading_arm()`·`write_trading_arm()`·`arm_for_minutes()` | `app.runtime.order_loop` |
| `risk_score_tracker.py` | `RiskScoreTracker` | `app.runtime`(측정·대시보드 입력) |

## 2. 계약·불변식

- **단일 초크포인트**: 모든 진입 제안은 `RiskEngine.evaluate` 를 지난다. 이 판정을 우회하는 진입 경로는 없다.
- **kill switch fail-safe**: 상태 파일을 읽지 못하거나 손상됐으면 **ACTIVE(신규 진입 차단)** 로 떨어진다. 어떤 예외도 보호 청산 틱을 죽이지 않는다(`kill_switch.py` `_load`·`read_active` 의 backstop `except Exception`).
- **entry pause 도 동형 fail-safe**: `read_pause_active` 는 손상 시 "정지" 로 본다.
- **EXIT 는 절대 게이트하지 않는다**: kill·pause·freeze 는 신규 진입 전용이다(`entry_freeze_gate` = entry-block ∧ exit-allow 불변식).
- **trading arm 은 만료형**: 세션 단위 확인이며 `require_trading_arm` 이 켜진 경우 arm 부재 = fail-CLOSED.
- **hard block 은 최소, soft penalty 는 차단이 아니다**: `HardBlockCode` / `SoftPenaltyCode` 는 `models.py` 가 유일한 정의처.
- **경로 비의존**: `stockbot.shared.paths` 를 import 하지 않는다 — 상태 파일 경로는 호출자가 `Path` 로 주입한다.
- **표면은 판독만**: 운영 표면·워커는 `read_active`·`read_pause_active` 두 판독 함수만 import 할 수 있다(`tests/unit/test_process_boundary.py` 가 AST 로 강제).
- **US 규약**: 미장 kill 은 `us_kill_switch.py` 로 분리한다(KR 스위치와 파일·상태를 공유하지 않는다).

## 3. 상태 파일

| 파일 | 위치(호출자가 해석) |
|---|---|
| kill switch | `<DATA_STATE_DIR>/kill_switch.json` — 공유 state 루트(모드 파티션 아님). `KILL_SWITCH_PATH` 로 override 가능 |
| 진입 일시정지 | `stockbot/shared/paths.py` `entry_pause_path()` |
| trading arm | `<DATA_STATE_DIR>/trading_arm.json` — `TRADING_ARM_PATH` override |

## 4. 테스트

`tests/unit/` — `test_risk_engine.py`·`test_risk_max_positions.py`·`test_risk_sizer.py`·`test_risk_score_tracker.py`·`test_portfolio_gates.py`·`test_kill_switch.py`·`test_trading_arm.py`·`test_entry_freeze_gate.py`, 경계 강제 = `test_process_boundary.py`.

## 5. 알려진 한계 (코드 주석에서 확인된 것만)

- `models.py` 의 여러 `RiskContext` 축은 기본값 `0.0` / `None` / 빈 집합이 **"미배선 호출 = 비활성"** 을 뜻한다(`peak_equity`·`committed open-risk`·`live_equity`·`open_keys` 등). 해당 축의 실제 가동 여부는 호출자(`order_loop`/`observe_loop`)가 채우는 값으로만 판정된다.
- `models.py:120` — 신호 producer 가 없으면 페널티를 발화하지 않는다(부재를 벌점으로 날조하지 않음).

관련 문서: `../../ARCHITECTURE.md` §5 · `../../STRATEGY.md`(리스크 예산 정본) · `../../PLAN.md`.
