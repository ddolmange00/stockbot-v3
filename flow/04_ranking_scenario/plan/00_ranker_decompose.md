# flow/04 — _build_ranked 분해 구현계획 (핫스팟#2, scanner-side·byte-identity)

> flow_audit 핫스팟#2: `candidate_ranker._build_ranked`(candidate_ranker.py:76, ~130줄)가 랭킹 외
> 다수 책임 흡입 → "랭킹(8)" 함수가 cohort 태깅·시장맥락(7) S-R confluence·게이트 합성을 부수효과로 가짐.
> 분해 = **함수 추출(동작불변·byte-identity)**. rank()는 이미 순수 정렬(scout_score) — _build_ranked 내부만 분해.

## 현 _build_ranked 책임 (정독 file:line, 2026-06-21)
1. `aggregate`(family_scores) :77 — 랭킹 미사용(emit·calibration용)
2. scout_score :80
3. vote/key_level/playbook/activation/risk 합집합 병합 :93-112
4. playbook 결정론 정렬(PLAYBOOK_ORDER) :119-120
5. support confluence cohort(LEVEL_CONFLUENCE_n·support_zone_lo/hi/count) :122-146
6. resistance confluence cohort(RESISTANCE_CONFLUENCE_n·resistance_zone_*) :148-167
7. value cohort(quality_reversal·bear_accumulate=BEAR_ACCUMULATE_NEAR) :169-180
8. activation 합성(merge_activation_conditions) :183-191
9. return RankedCandidate(engine_votes=`dict.fromkeys(votes)` dedup) :193-206

## 분해 (함수 추출, byte-identity)
- `_merge_specialist_votes(candidate) -> (votes, key_levels, playbook_levels, activation_conditions, risk_flags, allowed_playbooks)` (책임 3·4)
- `_tag_confluence_cohorts(votes, key_levels, candidate, bar)` in-place (책임 5·6: support/resistance confluence)
- `_tag_value_cohorts(votes, candidate, bar)` in-place (책임 7: quality_reversal·bear_accumulate)
- `merge_activation_conditions` (책임 8, 기존 함수 그대로)
- `_build_ranked` = 조합(순수): aggregate → _merge_specialist_votes → _tag_confluence_cohorts → _tag_value_cohorts → merge_activation_conditions → RankedCandidate

## 불변식 (byte-identity — 핀 필수)
- votes 순서·값 동일(append 순서 보존, dedup=`dict.fromkeys` 유지) → engine_votes byte 동일
- key_levels·playbook_levels·activation_conditions·risk_flags·allowed_playbooks 동일
- 추출은 **로직 변경 0**(같은 코드를 함수로 이동) → 전체 baseline 회귀 + Codex 검수로 확인

## 구현 순서 (자율 루프, 다음 청크)
1. _tag_value_cohorts 추출(가장 작음·방금 배선) → 회귀
2. _tag_confluence_cohorts 추출(support+resistance) → 회귀
3. _merge_specialist_votes 추출 → 회귀
4. _build_ranked = 조합 정리
5. Codex 검수(추출 byte-identity·로직 변경 0) → 커밋
