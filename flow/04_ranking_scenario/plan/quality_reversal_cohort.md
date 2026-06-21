# 구현계획 — ranking/quality_reversal_cohort (← scanner/quality_reversal_cohort)

> Stage 04 **cohorts·마지막**. 품질 반전 + bear-accumulate cohort 태깅(measure-first·랭킹 inert) byte-identical 이동.
> 완료 시 04 ranking_scenario stage 종료. 자료조사: 코드분석.

## 대상
`quality_reversal_cohort.py`(92줄): compute_quality_reversal_cohort·compute_bear_accumulate. 내부 import 전부 engine.*:
engine.signals.enrich·engine.signals.specialists.{level_confluence[ConfluenceZone],reversal_confirmation}. 과도기 ref 0·순환 0.
family={} cohort 태그(원칙 G inert). 임계 동결.

## 직접 소비처 (3)
- **engine/ranking/candidate_ranker.py:28**(이미 engine.ranking) → 이동 시 candidate_ranker 과도기 ref **engine→engine 해소**
  (잔여 과도기 ref=scanner.models만·별도 후속).
- tests: test_bear_accumulate·test_quality_reversal_cohort.

## 방식
1. `git mv v3_discord/scanner/quality_reversal_cohort.py engine/ranking/quality_reversal_cohort.py`.
2. 재배선 `v3_discord.scanner.quality_reversal_cohort` → `engine.ranking.quality_reversal_cohort`(dot+패키지+슬래시).
3. 로직 변경 0. 순환 0(engine.ranking→engine.signals forward·intra-package).

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·cohort 태깅 None/빈 votes·family inert·lookahead).

## 완료 (Stage 04 마지막 · 커밋 예정)
- 이동: quality_reversal_cohort.py `git mv` scanner → engine/ranking(R100 blob SHA 동일·92줄). 로직 변경 0. 재배선 소비처 3.
- **candidate_ranker 과도기 ref engine→engine 해소**(잔여 과도기=scanner.models만·별도 후속).
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(3 import-order). Codex 적대검수 **clean** — R100·잔여 0·순환 0·
  cohort None/empty honest·family inert(랭킹 미반영)·targeted 13 pass.
- ⇒ **04 ranking_scenario stage 종료**(04/ranking·04/thesis·04/cohorts 전부 ✅). 다음 = 05 boundary.
