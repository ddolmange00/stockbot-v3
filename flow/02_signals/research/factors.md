# 자료조사 — signals/factors (← scanner/{rs_rating,factor_momentum})

> Stage 3 (02 signals) 첫 유닛. cross-sectional 모멘텀 팩터 2모듈을 engine/signals/factors로 이동(engine/signals 정착).

## 1. 대상

| 모듈 | 줄 | 역할 |
|---|---|---|
| `rs_rating.py` | 133 | IBD Relative Strength Rating 1-99 — per-stock cross-sectional momentum(T4/AB-0002) |
| `factor_momentum.py` | 403 | Residual & Dynamic momentum — cross-sectional factor 신호(V2 engine port) |

## 2. 분석 (relocation·measure-gate 동결)

- 둘 다 **cross-sectional 모멘텀 계산**(RS percentile·residual momentum). 룩백/가중/percentile 임계는 **측정-게이트**
  (원칙 G) → 이동 시 동결. byte-identical.
- ⚠️ **lookahead 민감**(cross-sectional momentum): 현재기 데이터로 과거 신호 산출하면 누수 → 검수 중점.
  단 기존 테스트(test_rs_rating·test_factor_momentum) 존재·prior 검증 → 이동은 byte-identical, lookahead 신규 도입 0.
- div0(percentile rank·분모) 가능성은 Codex 배치 스캔으로 횡단.

## 3. 이동 충격

- 소비처 10/10: signal_enrichment/momentum(enrich) + engine/discovery/providers/{krx_rs_provider,krx_factor_provider}(이동완료
  → engine→engine clean) + 테스트(test_rs_rating·factor_momentum·krx_rs/factor_provider·scan_orchestrator).
- 재배선: `v3_discord.scanner.rs_rating`/`factor_momentum` → `engine.signals.factors.{rs_rating,factor_momentum}`.

## 4. 검수
- Codex 적대: 이동 순수성 + **lookahead/div0 배치 스캔**(momentum 계산의 시점 정합·percentile 분모).
