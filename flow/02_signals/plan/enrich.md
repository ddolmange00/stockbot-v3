# 구현계획 — signals/enrich

> Stage 3. enrich 패키지(signal_enrichment 6 + enrich_runner) byte-identical 이동. breadth=2-step(03 재이관).

## 방식
1. `git mv v3_discord/scanner/signal_enrichment engine/signals/enrich`(패키지 통째·breadth 포함·__init__ 보존).
2. `git mv v3_discord/scanner/pipeline/enrich_runner.py engine/signals/enrich/enrich_runner.py`.
3. import 재배선: `v3_discord.scanner.signal_enrichment` → `engine.signals.enrich`(패키지+전 서브모듈) ·
   `v3_discord.scanner.pipeline.enrich_runner` → `engine.signals.enrich.enrich_runner` (~25 소비처).
4. 로직 변경 0(임계 동결). breadth는 03 market_context 유닛서 engine/signals/enrich → engine/market_context 재이관.

## 검증
pytest 4327 회귀 0 + ruff + import smoke + Codex 적대(이동 순수성·__init__ re-export·순환·div0/None).

## 완료 (Stage 3 · 커밋 예정)
- 이동: signal_enrichment 패키지(6 서브 + __init__) + enrich_runner `git mv` → engine/signals/enrich(R100). import 재배선
  ~25 소비처(`from pipeline import enrich_runner` 패키지스타일 1건 포함 수정). 로직 변경 0.
- 검증: import smoke OK · pytest 4327 회귀 0 · ruff clean · manifest OK.
- Codex 적대검수: **clean** — A)이동 순수 R100 B)__init__ re-export 73 공개 API 보존(breadth 포함) C)순환 0 D)div0/None clean.
- ⚠️ **breadth(03 소속) transitional 동거** → **03 market_context 유닛에서** `engine/signals/enrich/breadth` →
  `engine/market_context/breadth` 재이관 + __init__ breadth re-export 정리 필요.
