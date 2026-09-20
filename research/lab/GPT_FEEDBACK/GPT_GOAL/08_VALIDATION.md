# 08 VALIDATION — Discussion Baseline

현행 목표: family(스캔 전략+scenario+관리 세트)별 replay/backtest/holdout, parameter sensitivity, point-in-time/look-ahead 감사, shadow/live parity와 사전 고정 acceptance 기준.

## 검증 계층
1. Unit/fixture: indicator/feature 기준값.
2. PIT audit: available_at ≤ decision_at.
3. Backtest/replay: strategy family 단위.
4. Cost stress: fee/slippage/spread/partial-fill 현실화.
5. Ablation: Options/Corporate/LLM/PM/filter ON-OFF.
6. Regime: 시장/섹터/변동성/이벤트 국면.
7. Shadow: 실시간 무주문 관찰.
8. Live dry run/parity.
9. Untouched validation/승인 후 live.

## 원칙
- 기능이 멋있다는 이유로 weight 부여 금지.
- parameter sensitivity를 표로 남기고 brittle optimum 경계.
- 실패 후보/실험도 기록.
- 데이터/feature/decision provenance를 결과와 함께 저장.

## 토론 필요
family registry, acceptance tiers, 최소 표본, holdout 정책, promotion/demotion 절차.


## MASTER EXTRACT — Replay / Promotion / Human Comparison
Replay는 특정 `decision_at` 당시 available data/graph/event/candidate/scenario/config revision으로 Brain state를 재구성하고 미래 outcome을 당시 입력과 분리한다. Backtest/Shadow/Live는 가능한 동일 decision contract를 재사용한다.

새 feature/graph relation/strategy/PM rule은 즉시 production을 바꾸지 않고 `PROVISIONAL → REPLAY/RESEARCH → SHADOW → VALIDATION → 승인 → LIVE maturity` 절차를 거친다.
Untouched holdout/OOS는 Replay 기능이 좋아져도 별도 evidence로 유지하고 사전등록/제한된 사용 원칙을 보존한다.

Validation은 net return만 보지 않고 MFE/MAE, holding time, capital occupancy, capital-time, fees/slippage, opportunity cost, regime, concentration/factor exposure, decision quality/outcome quality를 함께 측정할 수 있어야 한다.
Human-only / Brain-only / agreement / disagreement cohort도 별도 분석해 수동개입의 incremental effect를 분리한다.
