# 구현계획 — activation/watch (← trader/watch)

> Stage 06 activation **마지막**. 주시/트리거/무효화 패키지 통째 byte-identical 이동. ⚠️order-path→/codex-safety.
> 완료 시 06 stage 종료. 자료조사: 코드분석.

## 대상 (패키지 통째)
`v3_trader/watch/`{__init__(19)·engine_lens(131)·invalidation(335)·models(36)·watch_queue(85)·watcher(234)}:
Watcher·WatcherParams·evaluate_candidate_invalidation·lens_labels·watch_queue 등. 외부 의존: engine.shared.*(이미) +
**과도기 backward ref**: models/watch_queue/watcher→v3_trader.entry.entry_decider(TriggerIntent)·watcher→v3_trader.feed.models
(PriceSnapshot). 순환 0 검증(entry_decider/feed가 watch 역참조 없음·dashboard_state watch 참조=주석). 임계 동결.

## 타깃 = engine/activation/watch/ (sub-package·models.py 충돌 회피)

## 직접 소비처 (order-path 핵심)
- **order_loop.py:178**(evaluate_candidate_invalidation)·**observe_loop.py:117-119**(lens_labels·evaluate_candidate_invalidation·
  Watcher·WatcherParams)·orchestrator·observe_scheduler + tests 다수. dashboard_state=주석만.

## 방식
1. `git mv v3_trader/watch engine/activation/watch`(패키지 dir 통째).
2. 재배선 `v3_trader.watch` → `engine.activation.watch`(dot+슬래시·intra-package + 외부 전부). entry_decider/feed 과도기 유지.
3. 로직 변경 0.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(order_loop/observe_loop import 변경·watcher/invalidation 계약·
주시/무효화 동작 불변) + 순환 0.

## 완료 (Stage 06 마지막 · 커밋 예정)
- 이동: trader/watch 패키지 6파일 `git mv` → engine/activation/watch(engine_lens/invalidation/models R100·__init__/watch_queue/watcher
  =intra-package import만). 로직 변경 0. 재배선 order-path 소비처(order_loop:178·observe_loop:117-119·orchestrator·observe_scheduler).
- 검증: import smoke OK(order-path intact) · pytest 4331 회귀 0 · ruff clean(15 import-order).
- **Codex /codex-safety(xhigh) clean** — order-path import-only·invalidation veto 위치 불변(order_loop:1974 sizing 전)·
  순환 0(watch→entry_decider/feed 과도기·역참조 0·dashboard_state=주석만)·invalidation None/빈 fail-soft·SKIPPED 보존.
- ⇒ **06 activation_watch stage 종료**(candidate_loader·activation·watch 3 ✅).
