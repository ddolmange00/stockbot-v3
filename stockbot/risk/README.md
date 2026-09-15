# stockbot/risk — 리스크 단일 초크포인트

진입 제안 1건을 hard block / soft penalty 로 판정하고, 포트폴리오 단위 상한과 운영자 스위치(kill·pause·arm)를 소유한다.
입력 = 진입 제안 + `RiskContext`(포지션·자본·노출) · 출력 = `RiskResult` → `stockbot/entry.entry_decider` → `stockbot/execution`.

## 1. 모듈

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `risk_engine.py` | `RiskEngine.evaluate`(**단일 초크포인트**)·`RiskParams`·`load_portfolio_risk_limits()` | `app.runtime.order_loop`·`observe_loop`·`app.us_shadow_runner`·portfolio·analysis |
| `models.py` | `HardBlockCode`·`SoftPenaltyCode`·`RiskContext`·`PortfolioState`·`SoftPenalty`·`RiskResult` | risk·entry·app·portfolio·analysis |
| `portfolio_gates.py` | `daily_loss_breached()`·`cumulative_drawdown_breached()`·`gross_exposure_breached()`·`portfolio_heat_breached()`·`stop_width_breached()`·`rr_too_low()`·`risk_flag_blocked()`·`stale_danger_zone()`·`symbol_notional_cap_breached()`·`unrealized_mark_krw()` | `risk_engine`·app·portfolio |
| `portfolio_allocator.py` | `allocate_portfolio()`·`allocator_cap_for_entry()`·`AllocationCap`·`AllocationPlan` | `app.runtime` |
| `kill_switch.py` | `KillSwitch`·`read_active()`·`read_pause_active()`·`resolve_kill_switch_path()`·`KILL_SWITCH_FILE`·`AUTO_RELEASE_KEY` | app(KR·US 공용)·surface(판독만)·scripts(판독만) |
| `review_agenda.py` | `ReviewAgendaLedger`·`ReviewAgendaRecord`·`KIND_CUMULATIVE_DRAWDOWN`·`KIND_DAILY_LOSS`·`KIND_EARNINGS_REVIEW`(STR-10) | `app.runtime.order_loop`·`app.runtime.shadow_lifecycle`·`analysis.holding_events`(생산) · `learning.measurement.weekly_review`(소비 — STR-8 배선 완료) |
| `stale_guard.py` | `stale_stage()`·`StaleStage`·`STALE_WARN_MINUTES`·`STALE_ENTRY_FREEZE_MINUTES`·`STALE_ALERT_MINUTES` | `app.runtime.order_loop` |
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
- **누적 DD 는 차단 축이 아니다(STR-5 · `STRATEGY.md` §8)**: 8% 도달은 ①운영자 경고 fan-out ②신규 진입 사이징 0.5×(`shared/quant/risk_sizer.final_size_multiplier` dd 축) ③회고 의제 원장(`review_agenda.py`)이고, `RiskEngine`·`PortfolioState` 는 이 축을 보지 않는다. 판정식만 `portfolio_gates.cumulative_drawdown_breached` 로 남아 루프층(order_loop·shadow)이 호출한다.
- **일손실 2% 는 '그날만' 정지**: 당일 신규 진입 차단(`DAILY_LOSS_LIMIT_REACHED`) + 미체결 BUY 전량 취소 + kill auto-trip 이고, auto-trip 은 kill 파일의 `auto_release_at`(다음 KR 거래일 **개장 시각**, UTC)로 **자동 해제**된다 — 달력일이 아니라 시각인 이유는 00:00 KST 해제가 미국 정규장 한가운데였기 때문이다(US 레인이 같은 파일을 교차 판독). 거래일·시각 판정이 미상이면 스탬프를 싣지 않아 무기한(수동 해제)으로 잠긴다. 수동 트립은 언제나 무기한.
- **kill·일손실 발동 = 미체결 BUY 회수(STR-15)**: live 는 resting BUY 에 취소를 요청하고(`order_loop._cancel_resting_buys_on_halt`) 취소 **확인 전에는 상태 전이를 금지**한다 — 취소 요청분은 `PENDING_CANCEL`(non-terminal), 취소할 수 없는 주문은 `UNKNOWN`(그 심볼 신규 진입 차단). KR shadow 는 `ShadowBook.reap_open_entries_on_halt` 로 즉시 회수한다. 셋 다 EXIT 무접촉.
- **시세 stale 은 3단(STR-15 · §8)**: 5분 경고 / 15분 신규 진입·피라미딩 정지 / 30분 운영자 호출. 임계·의미의 SSOT = `stale_guard.py`(env 키 없음 — 전략 값). 어느 단계도 청산을 막지 않는다(`StaleStage.blocks_exit` 항상 False).
- **판정 함수는 경로 비의존**: `KillSwitch`·`read_active`·`read_pause_active` 는 경로를 `Path` 로 주입받는다. 그 경로를 env 로 해석하는 지점은 `resolve_kill_switch_path()` 하나뿐이고(`KILL_SWITCH_PATH` override · 기본 `DATA_STATE_DIR/kill_switch.json`), 이 함수만 `stockbot.shared.paths.DATA_STATE_DIR` 를 안다 — order 러너·US 섀도우 러너가 같은 해석을 쓰게 하는 SSOT.
- **표면은 판독만**: 운영 표면·워커는 `read_active`·`read_pause_active` 두 판독 함수만 import 할 수 있다(`tests/unit/test_process_boundary.py` 가 AST 로 강제).
- **kill 은 단일 장부의 한 버튼**: 구현은 `kill_switch.py` 하나이고(KR·US 공용 클래스) 파일만 시장별 state 루트에 둘이다(각 러너가 자기 루트에서 auto-trip). **판독은 교차**한다 — US 섀도우 러너는 `read_active(US) or read_active(KR)` 를 진입 게이트로 쓴다(어느 쪽이든 ACTIVE/손상이면 US 신규 진입 보류).
- **포트폴리오 한도 env 는 로더 하나**: `load_portfolio_risk_limits(settings)` 가 `DAILY_LOSS_LIMIT_PCT`·`CUMULATIVE_DRAWDOWN_LIMIT_PCT`·`MAX_GROSS_EXPOSURE_PCT`·`RISK_PORTFOLIO_HEAT_LIMIT_PCT` 를 읽는 유일 지점이다(order 러너·KR 섀도우·US 섀도우 3소비처 — 단일 장부인데 한도가 갈리는 드리프트 차단, 래칫 = `tests/unit/test_env_parity.py`).

## 3. 상태 파일

| 파일 | 위치(호출자가 해석) |
|---|---|
| kill switch | `<DATA_STATE_DIR>/kill_switch.json` — 공유 state 루트(모드 파티션 아님). `KILL_SWITCH_PATH` 로 override 가능. 일손실 auto-trip 은 `auto_release_at`(ISO-8601 UTC 시각) 을 함께 쓴다. 활성 판정식 SSOT = `shared/contracts/operator_control.py`(무키 표면 공용) |
| 회고 의제 원장 | mode 파티션 log_dir 의 `review_agenda-<date>.jsonl`(`stockbot/shared/paths.py` `review_agenda_log_path()`) |
| 진입 일시정지 | `stockbot/shared/paths.py` `entry_pause_path()` |
| trading arm | `<DATA_STATE_DIR>/trading_arm.json` — `TRADING_ARM_PATH` override |

## 4. 테스트

`tests/unit/` — `test_risk_engine.py`·`test_risk_max_positions.py`·`test_risk_sizer.py`·`test_risk_score_tracker.py`·`test_portfolio_gates.py`·`test_kill_switch.py`·`test_capital_accounting.py`(합산 분모)·`test_trading_arm.py`·`test_entry_freeze_gate.py`·`test_s3b_circuit_warning.py`(STR-5/15 차단 vs 경고 계약), 경계 강제 = `test_process_boundary.py`.

## 5. 알려진 한계 (코드 주석에서 확인된 것만)

- `models.py` 의 여러 `RiskContext` 축은 기본값 `0.0` / `None` / 빈 집합이 **"미배선 호출 = 비활성"** 을 뜻한다(`peak_equity`·`committed open-risk`·`live_equity`·`open_keys` 등). 해당 축의 실제 가동 여부는 호출자(`order_loop`/`observe_loop`)가 채우는 값으로만 판정된다.
- `models.py:120` — 신호 producer 가 없으면 페널티를 발화하지 않는다(부재를 벌점으로 날조하지 않음).

관련 문서: `../../ARCHITECTURE.md` §5 · `../../STRATEGY.md`(리스크 예산 정본) · `../../PLAN.md`.
