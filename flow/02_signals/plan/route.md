# 구현계획 — signals/route

> Stage 3. engine_router·specialist_runner byte-identical 이동.

## 방식
1. `engine/signals/route/__init__.py` + `git mv` engine_router·specialist_runner → engine/signals/route/.
2. import 재배선: dot(`v3_discord.scanner.pipeline.{engine_router,specialist_runner}` → `engine.signals.route.{…}`)
   + **패키지-import**(`from v3_discord.scanner.pipeline import engine_router` → `from engine.signals.route import engine_router`, 2 테스트).
3. 로직 변경 0. 잔여 0 확인(dot+package) + pytest collection.

## 검증
pytest 4327 회귀 0 + ruff + import smoke + Codex 적대(이동 순수성·패키지import 잔여·fail-soft/div0).

## 완료 (Stage 3 · 커밋 예정)
- 이동: engine_router·specialist_runner `git mv` → engine/signals/route/(R100)+`__init__`. 재배선 dot+패키지-import(2 테스트). 로직 변경 0.
- 검증: import smoke OK · pytest 4327 회귀 0 · ruff clean. (패키지-import 이번엔 perl에서 함께 처리·collection 통과)
- **Codex 적대검수**: A)이동 순수 **clean**(R100·dot+패키지 잔여 0·재배선 완전). B 2건은 §5b:
  - **G(MAJOR·availability)**: `run_all_specialists`(specialist_runner:72)가 handler 예외 미감쌈·comprehension → 한 엔진
    예외가 전체 스캔 죽임. scan_orchestrator:318 호출이 try 밖. ⚠️**enricher는 의도적 fail-soft**(scan_orchestrator:317-325
    주석·과거 Codex 감사 대응)인데 specialist는 미하드닝=평행 리스크. **권고**: enricher 패턴 정렬(per-engine try→loud log+
    ranking-inert error vote, `_not_implemented_engine` 동형) + 회귀테스트. behavior 변경이라 focused 보완.
  - **H(MEDIUM·latent)**: family_score_aggregator:28·candidate_ranker:115가 vote.family_scores/votes 무조건 접근→`None` vote
    crash. 단 현 38 엔진은 None 미생산(latent). 04 ranking 영역.
- 맹신 검증: G는 실코드 확인(specialist_runner:69,73·scan_orchestrator:318 try 밖). route 이동은 byte-identical 무관.
