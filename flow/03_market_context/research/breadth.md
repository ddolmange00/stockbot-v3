# 자료조사 — market_context/breadth (← engine/signals/enrich/breadth, 재이관)

> Stage 4 (03 market_context) 첫 유닛. 02 enrich서 패키지째 transitional 동거시킨 breadth를 본래 소속(03)으로 재이관.

## 1. 배경
breadth.py(scan-level 시장폭)는 03 market_context 소속이나, signal_enrichment 패키지 __init__ re-export 엮임 때문에
02 enrich 이동 시 패키지째 동거(engine/signals/enrich/breadth)시켰음(MIGRATION 02/enrich 노트). 이제 본래 위치로.

## 2. 대상·구조
- `breadth.py`: `MarketBreadthProvider`(Protocol) 1개 공개. 의존=`v3_discord.scanner.market_breadth.MarketBreadthSnapshot`
  (market_breadth 컴퓨테이션·03 다음 유닛·과도기).
- enrich `__init__`이 `MarketBreadthProvider`만 re-export(line 8·__all__ 133). 소비처는 enrich __init__ 경유 또는 direct.

## 3. 이동 방식 (단일 패턴)
- `git mv engine/signals/enrich/breadth.py engine/market_context/breadth.py`.
- perl `engine.signals.enrich.breadth` → `engine.market_context.breadth`(전 .py): enrich __init__ re-export line 8 +
  direct importer 동시 처리. **enrich __init__은 MarketBreadthProvider를 market_context.breadth에서 re-export**(과도기
  cross-ref enrich→market_context·소비처 `from engine.signals.enrich import MarketBreadthProvider` 무손상). 순환 없음
  (breadth → scanner.market_breadth, enrich __init__ ← market_context.breadth, 단방향).
- ⚠️ enrich __init__의 breadth re-export는 향후 cleanup 대상(breadth=market_context이라 enrich가 re-export할 이유 없음)
  — 단 소비처 업데이트 필요라 지금은 transitional 유지.

## 4. 검수
- Codex: 이동 순수성·re-export 정합·순환 0·MarketBreadthProvider Protocol 보존.
