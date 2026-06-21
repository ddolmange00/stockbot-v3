# 구현계획 — ranking/thesis_classifier (← scanner/pipeline/thesis_classifier)

> Stage 04 thesis. thesis 분류 + 시나리오 도출(결정론·랭킹 무영향) byte-identical 이동. 자료조사: 코드분석.

## 대상
`thesis_classifier.py`(329줄): ThesisMeta·classify_thesis·derive_scenario·resolve_scenario_trigger·_derive_thesis_type·
_derive_style·_derive_do_not_chase·_scenario_target 등. 내부 import 둘 다 engine.*: candidate_schema(KeyLevels)·
kr_tick(round_to_kr_tick). 과도기 ref 0·순환 0. 임계 동결(원칙 G).

## 직접 소비처 (2)
- candidate_writer.py:27(v3_discord·forward ref·classify_thesis) · test_thesis_classifier(2 import). order-path 소비 없음.

## 방식
1. `git mv v3_discord/scanner/pipeline/thesis_classifier.py engine/ranking/thesis_classifier.py`.
2. 재배선 `v3_discord.scanner.pipeline.thesis_classifier` → `engine.ranking.thesis_classifier`(dot+패키지+슬래시).
3. 로직 변경 0.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·시나리오 geometry div0/None·_first_finite·kr_tick·do_not_chase·lookahead).

## 완료 (Stage 04 thesis 마지막 · 커밋 예정)
- 이동: thesis_classifier.py `git mv` scanner/pipeline → engine/ranking(R100 SHA 동일·329줄). 로직 변경 0. 재배선 소비처 2.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(2 import-order). Codex 적대검수 **clean** — R100·잔여 0·순환 0·
  geometry 가드(_first_finite None/NaN/inf/≤0 제외·entry>stop·target>entry·cap-후 None)·드리프트 가드 존재·order-path 소비 없음.
- ⇒ **04/thesis work-unit 완료**(thesis_store·thesis_tracker·thesis_classifier 3 ✅).
