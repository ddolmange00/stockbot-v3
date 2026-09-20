# 12 CAPITAL / PORTFOLIO — Extracted Detail Baseline

> MASTER에서 자본 lifecycle, allocation, risk 측정 세부를 분리한 보존본.

## Capital Lifecycle
`FREE → PLANNED → CONDITIONAL_RESERVE → DEPLOYED → RELEASING → FREE`.
`deployed`, `reserved`, `conditional`, `free`를 분리해 N차 진입의 미래 자본수요를 숨기지 않으면서 필요 이상 현금을 묶지 않는다.

## Scenario-first Risk
Risk budget이 scenario를 만들지 않는다. Scenario의 구조적 invalidation이 먼저이며, 그 계획을 실제 돈으로 구현했을 때 감당 가능한지를 측정한다.
핵심 관측값은 `Structural Risk`, `Capital-at-Risk`, `NAV Impact`, 그리고 full-build `Loss-at-Invalidation`이다.
정확한 허용 임계는 전략별 Validation/Shadow에서 정한다.

## Portfolio Admission / Allocation
Portfolio layer는 alpha를 만들지 않고 후보 간 자본 배치, 집중도, 기회비용을 조정한다.
좋은 sector/theme이라고 후보를 모두 조금씩 사지 않고 상대평가/leader/exposure 차이를 보고 소수 우수 후보에 효율적으로 배치할 수 있어야 한다.
Knowledge Graph hidden exposure와 전통 factor exposure는 별도 축으로 본다.

## Capital Utilization
holding horizon, capital occupancy, fees/slippage, idle capital, opportunity cost를 기록한다.
목표는 강제 풀투자가 아니라 검증된 opportunity가 있을 때 유휴자본과 비효율을 줄이는 것이다. 좋은 기회가 없을 때 현금은 정상 position이다.

## 후속 심화
KR/US sleeve, FX/환전, strategy budget, tranche capital curve, reservation policy, authoritative NAV/available cash reconciliation, concentration/factor limits, capital-time validation.
