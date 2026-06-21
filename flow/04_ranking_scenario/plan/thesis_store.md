# 구현계획 — ranking/thesis_store (← scanner/thesis_store)

> Stage 04 thesis. 워치리스트/thesis 상태 영속 substrate byte-identical 이동.
> 자료조사: 코드분석(이동 mechanical). order-path 소비 없음(plain Codex 검수).

## 대상
`thesis_store.py`(279줄): ThesisStoreError·ThesisState(StrEnum)·ThesisScorePoint·ThesisRecord·WatchlistStore(파일 I/O).
내부 import: engine.shared.utils.atomic_json(read_json_or_none·write_json·이미 engine)·순환 0. 임계 동결.

## 직접 소비처 (12)
- engine: scan_orchestrator:75(engine→engine).
- v3_discord(forward ref): ops.py:37·ops_formatter:19·scan_runner:95·candidate_writer:27·thesis_cohort:44·thesis_tracker:32.
- tests 6: test_ops_commands·test_thesis_cohort·test_thesis_store·test_thesis_tracker·test_thesis_wiring(+ thesis_cohort).
- order-path(order_loop/observe_loop) 소비 없음 확인.

## 방식
1. `git mv v3_discord/scanner/thesis_store.py engine/ranking/thesis_store.py`(engine/ranking 기존).
2. 재배선 `v3_discord.scanner.thesis_store` → `engine.ranking.thesis_store`(dot+패키지+슬래시).
3. 로직 변경 0. ThesisState StrEnum 값 byte-identical. WatchlistStore 파일 I/O 동작 불변.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·12 소비처 재배선·순환 0·atomic_json 계약·StrEnum 값·날짜/aware-utc 가드).

## 완료 (Stage 04 thesis · 커밋 예정)
- 이동: thesis_store.py `git mv` scanner → engine/ranking(R100 SHA 동일·279줄). 로직 변경 0. 재배선 소비처 12 전부.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(11 import-order). Codex 적대검수 **A 이동 순수성 clean**(R100·잔여 0·12 재배선).
- Codex B-1 MAJOR(이동 무관 latent·**기각→§5b-K**): WatchlistStore.load():254가 json.JSONDecodeError만 ThesisStoreError로 감쌈 →
  atomic_json read 경로 OSError/ValueError/TypeError/RecursionError(non-UTF8·unreadable·huge-int) 누설=fail-loud 계약 타입 깨짐.
  기각근거: pre-existing·byte-identity 우선·scan 경로 broad-catch 안전망·ops /watchlist·/journal 에러메시지 친화성만(rare corrupt edge).
  권고 fix(owner): except 범위를 (OSError,ValueError,TypeError,RecursionError)로 확장(killswitch fail-safe 선례 동형).

## 다음
thesis_tracker(thesis_store 소비·forward ref 유지). §5b-K는 store/data-pipeline 하드닝 패스서(owner).
