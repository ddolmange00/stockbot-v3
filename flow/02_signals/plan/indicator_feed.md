# 구현계획 — signals/indicator_feed

> Stage 3. kis_indicator_feed byte-identical 이동. order-path 인접→검수 최상.

## 방식
1. `engine/signals/indicator_feed/__init__.py` + `git mv kis_indicator_feed.py → engine/signals/indicator_feed/`.
2. import 재배선: `v3_trader.execution.kis_indicator_feed` → `engine.signals.indicator_feed.kis_indicator_feed`(dot+패키지-import 점검).
3. 로직 변경 0(rvol/atr 룩백·완료봉 동결).

## 검증
pytest 4327 회귀 0(+test_order_loop·order_loop_entry) + ruff + import smoke + **Codex /codex-safety 최상**(order-path 인접:
이동 R100·order_loop import 정합·KisIndicatorFeed API 보존·read-only 불변·lookahead/div0).

## 완료 (Stage 3 · 커밋 예정)
- 이동: kis_indicator_feed `git mv` → engine/signals/indicator_feed/(R100·첫 v3_trader 이동)+`__init__`. 재배선 dot+패키지-import. 로직 변경 0.
- 검증: import smoke OK · pytest 4327 회귀 0(test_order_loop·order_loop_entry 포함) · ruff clean.
- **Codex /codex-safety 최상(order-path 인접)**: **clean** — A)이동 R100 B)order_loop import 정합(line 394·395 동일
  생성자·rvol snapshot.volume·atr get_atr·IndicatorFeed 프로토콜 일치·API 100% 보존) C)read-only 불변(KisReadOnlyClient만·
  daily chart+price quote만·주문/계좌 호출 0) D)div0(avg_volume None/<=0→None)·lookahead(오늘봉 _drop_todays_bar) 가드.
- v3_trader.execution.kis_client(read-only) 과도기 ref → shared/kis 이동 시 해소.
