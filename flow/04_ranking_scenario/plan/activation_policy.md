# 구현계획 — ranking/activation_policy (← scanner/activation_policy)

> Stage 04 ranking. scanner-side activation 각인(vote들의 activation_conditions 합집합) byte-identical 이동.
> 자료조사: 코드분석(이동 mechanical). 주문경로 activation_engine(06)과 별개=scanner-side 각인만.

## 대상
`activation_policy.py`(118줄·자기완결·내부 import 0): ActivationPolicy·baseline_conditions·merge_activation_conditions.
candidate_ranker가 vote activation_conditions 합집합 산출에 사용. 임계 동결(원칙 G).

## 직접 소비처 (3)
- **engine/ranking/candidate_ranker.py:26**(이미 engine·merge_activation_conditions) → 이동 시 candidate_ranker 과도기 ref
  **engine→engine 해소**.
- tests: test_activation_policy:11 · test_shadow_default:51(shadow-default drift-guard).

## 방식
1. `git mv v3_discord/scanner/activation_policy.py engine/ranking/activation_policy.py`(engine/ranking 기존).
2. 재배선 `v3_discord.scanner.activation_policy` → `engine.ranking.activation_policy`(dot+패키지+슬래시).
3. 로직 변경 0. 순환 0(내부 import 없음).

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·merge 합집합 None/중복·div0·순환 0).

## 완료 (Stage 04 · 커밋 예정)
- 이동: activation_policy.py `git mv` scanner → engine/ranking(R100 SHA-256 동일·118줄). 로직 변경 0.
- 재배선: 소비처 3(candidate_ranker:26·test_activation_policy·test_shadow_default). **candidate_ranker 과도기 ref engine→engine 해소**.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(2 import-order). Codex 적대검수 **clean** — R100 SHA-256·잔여 0·
  순환 0(내부 import 없음)·merge/baseline dedup 가드·shadow drift-guard 새 경로 확인.
- ⇒ **04/ranking work-unit 완료**(family_score_aggregator·candidate_ranker·activation_policy 3 ✅).
