# 구현계획 — market_context/market_context_builder (← scanner/pipeline/market_context_builder)

> Stage 4. 단일 KR breadth + board별 index/수급 → MarketContext 구조화 빌더 byte-identical 이동.
> 자료조사: 기존 substrate 설계 research(flow/03 layer_design·market_context provenance) + 코드분석.

## 대상
`market_context_builder.py`(139줄·scanner/pipeline): build_market_context·_board_context. breadth snapshot →
board별 BoardContext(trend/vol/breadth/kr_flow + raw provenance). **자기 import는 이미 engine.\* 정상**
(engine.shared.contracts.market_context·engine.shared.quant.market_regime·TYPE_CHECKING: engine.market_context.market_breadth
[이미 이동]·engine.shared.market_data.daily_bar·engine.signals.flow_signals.supply_flow). ranking-inert·provenance 동결.

## 방식
1. `git mv v3_discord/scanner/pipeline/market_context_builder.py engine/market_context/market_context_builder.py`(flat).
2. 재배선 = **소비처 경로만**(모듈 자기 import는 무변경): `v3_discord.scanner.pipeline.market_context_builder` →
   `engine.market_context.market_context_builder`(dot+슬래시). 소비처 2: scan_orchestrator:67·test_market_context_builder.
3. 로직 변경 0.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·소비처 재배선·div0[confidence /_N_SUB_STATES]·None honest·순환).

## 완료 (Stage 4 · 커밋 예정)
- 이동: market_context_builder.py `git mv` scanner/pipeline → engine/market_context(flat·R100 similarity 100%). 로직 변경 0.
- 재배선: 소비처 경로만 2(scan_orchestrator:67·test). 모듈 자기 import 무변경(이미 engine.*).
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(2 import-order). Codex 적대검수 **clean** — R100·잔여 0·순환 없음
  (TYPE_CHECKING market_breadth/supply_flow)·div0 불가(_N_SUB_STATES=7)·breadth None→confidence 0.0/state None honest. 12 passed.
