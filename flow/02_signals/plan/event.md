# 구현계획 — signals/event

> Stage 3. news_velocity 1모듈 byte-identical 이동.

## 방식
1. `engine/signals/event/__init__.py` + `git mv news_velocity.py → engine/signals/event/`.
2. import 재배선 `v3_discord.scanner.news_velocity` → `engine.signals.event.news_velocity`(~4 소비처).
3. 로직 변경 0(임계 동결).

## 검증
pytest 4327 회귀 0 + ruff + import smoke + Codex 적대(이동 순수성 + div0/None).

## 완료 (Stage 3 · 커밋 예정)
- 이동: news_velocity `git mv` → engine/signals/event/(R100 similarity 100%)+`__init__`. 재배선 ~4 소비처. 로직 변경 0.
- 검증: import smoke OK · pytest 4327 회귀 0 · ruff clean.
- Codex 적대검수: **clean** — A)이동 순수 R100·잔여 0·소비처 재배선 완전 B)div0(window_hours<=0 가드)·빈 리스트 처리.
