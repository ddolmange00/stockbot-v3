# flow/04 ranking_scenario — plan (stage 세부·구현현황·잔여)

> 최상위 SSOT = `flow/system_flow_map.md`(§2 stage 04·§11.2 F7·F9·F10). 이 문서 = 04 stage 세부.
> 근거·prior·출처 = `research.md`. 구 `plan/` 9파일 흡수(2026-07-05 재편).
> 표기: ✅ 가동 / 🔶 부분 / ◻ 목표형. 검수 = self-reviewed, no cross-model(⛔Codex 중단 2026-06-28 —
> 아래 이동 이력의 "Codex clean"은 당시 검수자 기록·현 표준은 자체 스택).

## 역할·입출력 계약
- **입력**: ScoredCandidate[](02 signals SpecialistVote + 03 MarketContext) + KeyLevels·bar.
- **출력**: RankedCandidate[](rank·engine_votes·allowed_playbooks·activation_conditions·risk_flags·
  scenario geometry·intraday_potential_score·swing_context_score·confluence/value cohort 태그).
- **책임**: specialist vote 병합 → cohort 태깅 → 결정론 랭킹 → thesis 분류·시나리오 도출. 랭킹은
  scanner-side 각인만(주문경로 activation_engine[06]과 별개). trade-inert·PIT·honest-None.

## 현구현 매핑 (engine/ranking/ — 전 모듈 이동 완료·byte-identical)
| 모듈 | 역할 |
|---|---|
| `candidate_ranker.py` | `rank()` 결정론 정렬 `(-context_score, symbol)`·`_build_ranked` 분해(`_merge_specialist_votes`·`_tag_confluence_cohorts`·`_tag_value_cohorts`)·day/swing 분리 점수(`:220-221`)·`SWING_FAMILIES`/`_swing_family_scores` |
| `family_score_aggregator.py` | `aggregate(ScoredCandidate)→EngineFamilyScores`(family_scores={} 동결·랭킹 미사용·emit/calibration용) |
| `activation_policy.py` | `ActivationPolicy`·`baseline_conditions`·`merge_activation_conditions`(vote activation 합집합 각인) |
| `quality_reversal_cohort.py` | `compute_quality_reversal_cohort`·`compute_bear_accumulate`(cohort 태깅·랭킹 inert) |
| `thesis_classifier.py` | `classify_thesis`·`derive_scenario`·`resolve_scenario_trigger`(thesis→scenario geometry·결정론) |
| `thesis_store.py` | `WatchlistStore`·`ThesisRecord`/`ThesisState`(워치리스트/thesis 영속·atomic_json) |
| `thesis_tracker.py` | `update_thesis_tracking`·`build_thesis_text`(score history 갱신) |
| `factor_normalize.py` | `normalize_batch`(횡단면 mid-rank pct·N≥30 None·zero-disp None)·`combine_profile`(available-weight 재정규화) |
| `swing_score.py` | swing family band/ordinal 스코어러(reversion coarse·trend/support equal-step ordinal·momentum affine) |

## 구현 현황 (압축)
- ✅ **engine/ranking 이동**: family_score_aggregator·candidate_ranker·activation_policy·quality_reversal_cohort·
  thesis_store/tracker/classifier 전량 scanner→engine/ranking `git mv`(R100·로직 0 변경·pytest 4329 회귀 0).
- ✅ **`_build_ranked` 분해**(byte-identity): 병합·confluence/value cohort·activation 합성 함수 추출.
- ✅ **day 분리 점수(S0~S3)**: 측정 snapshot(FactorSnapshot·byte-identical) → `SpecialistVote.raw_factors`
  채널(unconditional `intraday_measurement_vote`·selection-conditioned 편향 차단) → `factor_normalize` →
  `DAY_PROFILE` 결합 → `intraday_potential_score` 실분리(229-230 해소).
- ✅ **swing 분리 점수(S3b-2~7)**: swing measurement vote(raw unconditional) + `SWING_FAMILIES` 스코어러
  (momentum affine·reversion coarse band·trend/support/value equal-step ordinal·sign-only·equal-within-family)
  → `swing_context_score` 분리(231 해소). 과적합 가드 7(신규 상수 0·frozen params 재사용).

## 잔여·owner 대기
- 🔶 **정렬키=scout_score**: day/swing 분리 점수는 산출되나 `rank()` 정렬·top_n·reject·sleeve 선택에
  미진입(선별 미구동) — Phase 3 sleeve 독립 정렬 진입 시 배선(§7 sleeve-aware primary). drift-guard 5테스트가 계약.
- ◻ **S4 per-factor forward IC runner**: `stratified_test`(CMH)·`tag_day_stratified`(BHY FDR)·
  `backtest_overfitting_runner`(DSR/PBO) 재사용·naive Spearman 신설 금지. FDR-significant∧sign-stable∧≥60일
  통과 후에만 차등 weight 승격(`prior_w=k/(k+n_eff)`). 봇-off·forward 데이터 부재로 정의 등록만.
- ◻ **measurement 경로 rs_rating 배선**: momentum edge S4 측정 선결(현 momentum=live PREMARKET_DAILY만).
- ◻ **accumulation family(flow·owner #5 defer)**·**SUE monotone rank**(raw sue_value 미노출·coarse binary가 LIVE)·
  **KR D2 2-prior**(global_momentum vs kr_reversion·forward A/B·KR reversal low-confidence).

### archetype min-guarantee floor (설계 확정 2026-07-06 — 착수 게이트: 후보 수가 top_n 도달)
조사 완료(연구 요지): **admit-only floor** — 글로벌 scout_score top_n(현 60) 선별 후 각 present
archetype(`candidate_types[0]` 축 — 전 후보 존재·결정론·activation/thesis 와 SSOT 공유)의 대표 상위
k(기본 2·env SCAN_ARCHETYPE_FLOOR)를 rank 61+ 에서 **추가 admit**(displace 없음 = scan_orchestrator:739
"미확정 quota 로 accept/reject 불변경" lock 을 admit-only 로 준수·hot 유형 무손실 = 고recall 정합).
hard cap 안(B)은 기각 — good 돌파 후보를 죽이는 over-filter 방향.
필수 동반: ①selection_policy 문자열 bump(`scout_score_v0`→floor 버전 — verdict_runner 가 코호트 매칭
키로 소비·미bump 시 구/신 정책 표본 혼합 오염) ②rescued 후보 provenance 스탬프 = 별도 코호트 버킷
(accepted_hit_rate baseline 불변 유지) ③설계문서 7-어휘(SMALLCAP_MOMENTUM 등 3개 코드 부재) 사용 금지.
**착수 게이트(정직)**: 2026-07-06 실측 — 후보 28 < top_n 60 이라 현재 절단 자체가 없음 = floor 는 지금
inert. 02 plan 엔진 로스터 재균형(생산 A축)으로 후보 수가 늘어 절단이 발생하기 시작하면 착수(스캔
로그 written vs scouts 로 관측).

### 質·타이밍 2축 랭킹 배선 ✅완료 (prior-first·2026-07-10 — 표본게이트 폐기)
F13-i(활용) 실행 완료. ⚠️ owner 결정 B의 "8-family 대표점수" 축은 **채택 안 함** — 박사토론 CRITICAL
(§5 aggregate family_scores 통로 결함: whitelist drop·max 뭉갬·음수 소멸)·owner D1("family에 안 얹고
raw_factors")에 따라 質축 = **day/swing profile(raw_factors 채널)**로 배선. context_score = 質(day/swing
available-mean)·타이밍(scout) equal-weight 결합(각 횡단면 rank pct·candidate_ranker._apply_profile_scores).
**"cohort 표본 2~3주 착수 게이트"는 measure-first 잔재라 폐기**(prior-first: 이론 prior 즉시 배선·shadow 조정).
aggregate family_scores(8-family)는 여전히 랭킹 무소비(measurement/calibration 전용). selection_policy
"scout_score_v0"→"quality_scout_v1"(reject/verdict cohort 분리). v3-quant 검수 — **S2(reversion 0-drag가
돌파 리더 강등) 수정**: reversion_band 밴드밖=absent(None·"반전 셋업 아님"). **잔여위험**: ①sleeve 완전 독립
랭킹(day/swing 안 섞음·검수 권고②·별도 트랙) ②backtest_overfitting_runner rank-IC 정책-era별 해석(S3-4·문서 lock)
③shadow momentum vs reversion cohort net-R 실측(S2 편향 정직화·표본 후) ④day 質 orb_vol↔scout RVOL 상관 mild
이중가중(S3-3·문서 lock).

## 감사 findings (2026-07-05 — §11.2 F7·F9·F10 + 구 MIGRATION §5b 승계)
- **H (latent·family_score_aggregator)**: None vote 입력 시 AttributeError crash. family={} 동결로 production
  inert(candidate 항상 생성)이나 하드닝 패스서 가드(owner).
- **J (latent·family_score_aggregator)**: `aggregate`가 EngineFamilyScores 0-100 자체보장 안 함 — 실경계는
  `candidate_writer:122` self-validate. 미래 family 활성 시 결합.
- **K (deferred·thesis_store.load())**: `json.JSONDecodeError`만 `ThesisStoreError`로 감쌈 → atomic_json read의
  OSError/ValueError/TypeError/RecursionError 누설(fail-loud 계약 타입 깨짐). except를
  `(OSError,ValueError,TypeError,RecursionError)`로 확장 권고(killswitch fail-safe 선례 동형).
- **F9 (S2·thesis_classifier)**: thesis→무효화 매핑이 StrategySpec 레지스트리 파생 밖 → 신규 전략 시 무효화조건
  0으로 진입하는 드리프트 비대칭. → 13 plan.
- **F10 (S3·02 signals ENRICH 드리프트 무가드)**: 인접 stage 승계 — 02 plan.
- **F13 (S3·family_scores 죽은 계층)**: 전 엔진 {} → aggregate가 0.0만 생산·소비 0. via-negativa 후보(은퇴 판정).

## 불변식 (위반 시 설계 무효)
1. 랭킹 정렬 불변 — `context_score == scout_score`·day/swing score는 정렬/quota/sleeve선택/human-label 미진입(drift-guard 계약).
2. byte-identity 이동 — engine/ranking 이관은 로직 0 변경(votes 순서·engine_votes dedup=`dict.fromkeys` 보존).
3. family_scores 동결(원칙 G) — 측정 전 가중 금지·랭킹 미반영.
4. honest-None — 미구현/부재 신호 날조 0(prior는 문헌 근거·sign-only·LIVE 가중은 forward IC 후).
5. look-ahead 없음 — 완결봉 전용·PIT·시나리오 geometry는 `_first_finite` 가드(None/NaN/inf/≤0 제외·entry>stop·target>entry).
6. 과적합 가드 — equal-within-family·sign-only·frozen params 재사용(신규 상수 0)·trapezoid/cardinal/saturating은 shadow/measurement 전용(LIVE 금지).
