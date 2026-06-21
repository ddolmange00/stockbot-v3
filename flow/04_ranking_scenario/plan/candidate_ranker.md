# 구현계획 — ranking/candidate_ranker (← scanner/pipeline/candidate_ranker)

> Stage 04 ranking. **scanner 핵심 랭킹기** byte-identical 이동. family_scores={} 동결(원칙 G·측정 전 가중 금지·랭킹 미사용).
> 자료조사: 코드분석(이동 mechanical·로직 변경 0).

## 대상
`candidate_ranker.py`(239줄): SELECTION_POLICY·rank(+ _merge_specialist_votes·_tag_confluence_cohorts·_tag_value_cohorts 등
분해 산물). scout_score로만 정렬(family_scores는 emit/calibration·랭킹 배제·line 202). 임계 동결.

## 내부 import
- engine.\*(이미 engine): family_score_aggregator(engine.ranking)·candidate_schema·logging·specialists.{htf_support,level_confluence}.
- **3 과도기 backward ref**(이동 후 engine→v3_discord·전부 미이동·순환 0 검증[docstring 언급만]):
  scanner.activation_policy(merge_activation_conditions·04 unit)·scanner.models(RankedCandidate·ScoredCandidate)·
  scanner.quality_reversal_cohort(04 unit). → 각 모듈 이동 시 해소.

## 직접 소비처 (3)
- scan_orchestrator.py:66(이미 engine·SELECTION_POLICY·rank) · test_ranking_honesty:19 · verdict_runner.py:51(reject_tracker·미이동→forward ref).
- order-path 직접 소비 없음.

## 방식
1. `git mv v3_discord/scanner/pipeline/candidate_ranker.py engine/ranking/candidate_ranker.py`(engine/ranking 기존).
2. 재배선 `v3_discord.scanner.pipeline.candidate_ranker` → `engine.ranking.candidate_ranker`(dot+패키지+슬래시).
   ⚠️ 자기 transitional import(activation_policy·models·quality_reversal_cohort) 재배선 안 함(과도기 유지).
3. 로직 변경 0. family_scores 동결 불변. **§5b-H(candidate_ranker:115 None-vote)는 이동서 건드리지 말 것**(byte-identity).

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·family 동결·None-vote=§5b 유지·div0).

## 완료 (Stage 04 · 커밋 예정)
- 이동: candidate_ranker.py `git mv` scanner/pipeline → engine/ranking(R100 SHA 동일·239줄). 로직 변경 0.
- 재배선: 소비처 3(scan_orchestrator:66·test·verdict_runner:51). 자기 과도기 import 3(activation_policy·models·quality_reversal_cohort) 유지.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(3 import-order). Codex 적대검수 **clean** — R100 SHA·잔여 0·
  순환 import 0(3 backward ref=docstring 언급뿐)·family 동결 유지(정렬=(-context_score,symbol)만·aggregate emit-only)·tie-break 안정.
- §5b-H(candidate_ranker:115 None-vote) 이동서 무접촉 유지(byte-identity).
