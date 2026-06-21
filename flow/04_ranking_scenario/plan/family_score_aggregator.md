# 구현계획 — ranking/family_score_aggregator (← scanner/pipeline/family_score_aggregator)

> Stage 04 ranking **첫 유닛**. specialist votes → EngineFamilyScores 통합기 byte-identical 이동.
> engine/ranking 패키지 신설(flat·03 market_context 선례). 자료조사: 코드분석(이동 mechanical).

## 대상
`family_score_aggregator.py`(46줄): `aggregate(candidate: ScoredCandidate) -> EngineFamilyScores`. 1 함수.
import: engine.shared.contracts.candidate_schema(EngineFamilyScores·이미 engine)·v3_discord.scanner.models
(ScoredCandidate·**과도기 backward ref**·scanner/models 미이동·순환 0 검증). family_scores=emit/calibration 용도·
**랭킹 미사용**(candidate_ranker:202 확인·원칙 G family 동결).

## 직접 소비처 (2)
- candidate_ranker.py:27(다음 유닛·아직 scanner) — import 재배선.
- test_family_score_aggregator.py:10.
- scanner/pipeline/__init__.py:4=docstring 언급만(re-export 아님·migration-end).

## 방식
1. engine/ranking/__init__.py 신설(빈 패키지·market_context 선례).
2. `git mv v3_discord/scanner/pipeline/family_score_aggregator.py engine/ranking/family_score_aggregator.py`.
3. 재배선 `v3_discord.scanner.pipeline.family_score_aggregator` → `engine.ranking.family_score_aggregator`(dot+패키지+슬래시).
   ⚠️ 자기 import(scanner.models)는 재배선 안 함(과도기 유지).
4. 로직 변경 0.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·aggregate None/빈 votes·family 동결).

## 완료 (Stage 04 첫 유닛 · 커밋 예정)
- 신설: engine/ranking/__init__.py(빈 패키지·market_context 선례). 이동: family_score_aggregator.py `git mv`
  scanner/pipeline → engine/ranking(flat·R100). 재배선 소비처 2(candidate_ranker:27·test). 자기 import(scanner.models) 과도기 유지.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean. Codex 적대검수 **A 이동 순수성 clean**(R100·잔여 0·순환 0·빈 패키지).
- Codex B 2건(이동 무관 latent·**기각→§5b**): ①aggregate None/malformed 입력 AttributeError(§5b-H None-vote 재확인) ②aggregate가
  EngineFamilyScores 0-100 자체보장 안 함(§5b-J 신규). 기각근거: pre-existing·family={} 동결로 production inert·candidate 항상
  생성·0-100은 candidate_writer:122 self-validate가 실경계. byte-identity 우선 → 보완 보류(owner).
- ⚠️ 교훈: 신규 engine 패키지 이동 시 **mkdir -p+__init__ 선생성 후 git mv**(set -e cp 부모디렉터리 부재 실패 → 깨진 중간상태 → 복구함).

## 다음
candidate_ranker(scanner 핵심·family={} 동결·원칙 G). §5b-H/J는 candidate_ranker/aggregate 하드닝 패스서 함께(owner).
