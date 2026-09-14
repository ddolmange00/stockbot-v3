# trade/risk — 리스크 게이트·자본 배분

진입 제안을 **하드 블록 / 소프트 페널티**로 판정하고, 포트폴리오 수준의 노출·배분·비상 정지를 소유한다.

```
EntryDecision 제안 → RiskEngine(hard block ∧ soft penalty) → RiskResult
        ↑                       ↑
  PortfolioState        portfolio_gates(판정식 SSOT) · capital_accounting(gross 노출)
                        kill_switch / trading_arm (파일 상태)
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `risk_engine.py` | 진입 제안을 하드 블록·소프트 페널티로 평가하는 단일 초크포인트 | `RiskEngine`, `RiskParams` | observe_loop, order_loop, shadow_lifecycle, regime_plan, desk_methodology |
| `models.py` | `PortfolioState`·`RiskContext`·`RiskResult`·블록/페널티 코드 | `HardBlockCode`, `SoftPenaltyCode`, `RiskResult` | risk_engine, entry_decider, order_loop, regime_plan, desk_methodology |
| `portfolio_gates.py` | 일손실·누적DD·gross 노출·heat·스톱폭·RR·stale 판정식 SSOT | `daily_loss_breached`, `gross_exposure_breached`, `portfolio_heat_breached`, `stale_danger_zone` | risk_engine, order_loop, shadow_lifecycle, equity_curve |
| `capital_accounting.py` | 포트폴리오 gross 노출 계산 단일 소유 | `compute_gross_exposure`, `GrossExposure` | order_loop |
| `portfolio_allocator.py` | 후보 간 자본 배분 cap-dict 생산(순수) | `allocate_portfolio`, `allocator_cap_for_entry` | order_loop, shadow_lifecycle |
| `portfolio_rebalance.py` | 장기 적립(CORE) 리밸런스 **제안** 생성(주문 아님·I/O 0) + 노출 거버너 | `build_rebalance_plan`, `review_due`, `ExposureGovernor` | runtime/core_rebalance |
| `kill_switch.py` | 신규 진입을 전면 차단하는 durable binary gate + 운영자 진입 일시정지 | `KillSwitch`, `read_active`, `read_pause_active` | observe_loop, order_loop, surface_export, stock_analysis_worker |
| `trading_arm.py` | 세션마다 만료되는 신규 진입 확인(arm) | `read_trading_arm`, `write_trading_arm`, `arm_for_minutes` | order_loop |
| `risk_score_tracker.py` | rolling risk_score 기록(측정·대시보드 입력) | `RiskScoreTracker` | order_loop |

## 계약·불변식

- **kill은 fail-safe ACTIVE**: 상태 파일이 없으면 비활성(정상), 읽기 불가·비-dict·`active`가 bool이 아니면 **ACTIVE**로 간주해 신규 진입을 얼린다. `read_active()`는 절대 예외를 던지지 않는다(백스톱 포함).
- **kill은 청산을 막지 않는다**. ACTIVE는 신규 진입만 동결하며 보호 매도(synthetic stop)는 무조건 허용된다.
- 하드 블록은 최소·이진이며 첫 일치에서 즉시 종료한다. 소프트 페널티는 차단이 아니다.
- 운영자 진입 일시정지(`entry_pause`)는 kill의 형제이지만 auto-trip 의무가 없는 소프트 컨트롤이며, 의미는 "신규 진입만 동결"이다.
- `portfolio_rebalance`는 **제안만** 만든다 — 주문도, 파일 I/O도 하지 않는다. 집행은 `trade/infra/runtime/core_rebalance.py`.
- 생산자가 배선되지 않은 신호는 페널티를 **날조하지 않는다**(honest-absent: `None` = 미발화).

## 상태 파일

`trade/shared/paths.py` 함수를 직접 쓰지 않고 호출부가 state 루트를 주입한다.

| 파일(공유 state 루트) | 소유 | 쓰는 쪽 |
|---|---|---|
| `kill_switch.json` | `kill_switch.KillSwitch` | order_loop(auto-trip), dashboard(`POST /api/control/kill`) |
| `entry_pause.json` (`ENTRY_PAUSE_FILE`) | `kill_switch.read_pause_active` | dashboard(`POST /api/control/pause`) |
| `trading_arm.json` (`TRADING_ARM_FILE`) | `trading_arm` | 운영자 arm → order_loop read |

CORE 레인 원장(`core_book_path`·`core_fills_path`·`portfolio_targets_path`)은 이 패키지가 아니라 `trade/infra/runtime/core_rebalance.py`가 쓴다.

## 테스트

`tests/unit/` 중 `trade.risk` 를 import 하는 파일 26개 — `test_risk_engine.py`, `test_kill_switch.py`, `test_portfolio_gates.py`, `test_portfolio_rebalance.py`, `test_trading_arm.py` 계열.

## 알려진 한계

- `RiskContext`의 다수 축(`committed open-risk`, MTF 정렬, strategy_id dedup 축 등)은 생산자 미배선 시 기본값으로 비활성화된다 — 호출부가 값을 넘기지 않으면 그 게이트는 no-op이다.
- `portfolio_rebalance`의 보유 축소(sell-down) 경로는 미구현 대기가 아니라 owner 판정으로 기각·종결된 범위다.
