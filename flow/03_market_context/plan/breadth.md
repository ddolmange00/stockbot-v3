# 구현계획 — market_context/breadth (재이관)

> Stage 4. breadth byte-identical 재이관(02 enrich transitional → 03 market_context).

## 방식
1. `engine/market_context/__init__.py` + `git mv engine/signals/enrich/breadth.py engine/market_context/breadth.py`.
2. perl `engine.signals.enrich.breadth` → `engine.market_context.breadth`(전 .py·enrich __init__ re-export + direct 둘 다).
3. 로직 변경 0. 잔여 0 + pytest collection. 순환 0 확인.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·re-export·순환).

## 완료 (Stage 4 · 커밋 예정)
- 이동: breadth.py `git mv` engine/signals/enrich → engine/market_context(R100)·engine/market_context 패키지 정착.
  perl `engine.signals.enrich.breadth` → `engine.market_context.breadth`(enrich __init__ re-export + direct 둘 다).
- 검증: import smoke OK(re-export·순환 0) · pytest 4329 회귀 0 · ruff clean.
- Codex 적대검수: **clean** — R100·잔여 0·enrich __init__이 market_context.breadth에서 MarketBreadthProvider re-export·
  소비처(`from engine.signals.enrich import MarketBreadthProvider`) 유지·순환 0(enrich→market_context.breadth→scanner.market_breadth 단방향).
- ⚠️ 과도기: breadth → v3_discord.scanner.market_breadth(03 다음 유닛) · enrich __init__ breadth re-export는 cleanup 대상(소비처 업데이트 후).
- **02 enrich breadth transitional 동거 해소**.
