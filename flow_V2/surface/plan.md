---
component: surface
updated: 2026-07-17
---

# surface — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음.

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W6 — 대시보드 트레이더 화면 (lead 승인 2026-07-17 iter-26)

> 3-part 사전 검수 완료. 판독 의심 R1(R/MFE/MAE None 하드코딩 — shadow_book에 high/low_water 영속 실재·shadow_perf_reader와 이원화)·R2(계획 stop vs 실행 stop 대조 부재)·R3(stale mark 라이브 위장)·R4(ApproachFacts 화이트리스트 드롭). 신규 데이터 도달: 완전 배선=gap_reason·state뿐, situation/target_policy=무저장 재파생 가능, entry2_source·강등/skip 사유=로그만.

| 슬라이스 | 내용 | 상태 |
|---|---|---|
| W6-S1 | 포지션 R/MFE/MAE/high_water 배선(shadow_book 직독·**shadow_perf와 R 산출 SSOT 단일화**=risk_metrics.unrealized_r_multiple) + marks asof/age(stale 정직 표시). ⚠️MAE=honest-None(low_water_price 미직렬화·shadow_lifecycle 무접촉) | [x] |
| W6-S2 | situation·target_policy 재파생 주입(positions=strategy_id·scenarios=playbook·candidates=primary playbook 재파생 — 전부 strategy_spec 레지스트리 SSOT·신규 저장 0) | [x] |
| W6-S3 | ApproachFacts 화이트리스트 + 시나리오 도면 완성(band/zone/R:R/plan_risk/state 의미 뱃지) | [x] approach_facts(rvol·체결·레벨ATR) top/items 투영·후보 "접근" 열 · 시나리오 진입밴드(best~worst)·2차·손절·목표/trail·R:R·계획리스크(+qty)·state 한글 뱃지(관찰→접근→돌파관측→존진입→발화)·gap 사유 전종 한글 매핑. row-additive(offline 미러 parity 무변). `-k surface/dashboard` 156 PASS·전체 11262·ruff 0·JS 3블록 OK |
| W6-S4 | intake_summary durable화 → 전환 퍼널+skip/강등 사유 패널(+entry2_by_source) | [x] scenario_intake `scenarios_from_candidates(observe_dir=)` 주입 시 전환요약(scenario_intake_summary.v1)을 durable JSON 으로도 fail-soft write(디스크오류 삼킴·스캔/큐 무영향)·paths.py `intake_summary_path` additive·scan_orchestrator 가 `output_dir.parent`(env-오버라이드 observe 루트) 배선. surface_export 신규 `intake_funnel` 섹션(build/reader·구스키마=broken·카운트맵 sanitize) + offline 미러(_offline_snapshot·_SECTION_KEYS) 동시 갱신. 프론트 🔻전환 퍼널 패널(후보 N→적재 M→전환율→사유별 skip 한글 라벨[SKIP_REASON_LABELS]→entry2 소스 1줄). `-k scenario_intake/surface/dashboard` 195 PASS·전체 11314 passed·ruff 0·JS 3블록 OK·dashboard.app import OK. verdict=self-reviewed, no cross-model |
| W6-S5 | situation cohort EOD 리더(측정 탭) + plan-stop vs resolved-stop 대조(R2) | [x] ① 신규 `dashboard/cohort_reader.py`(shadow_perf_reader 패턴 직독 리더 — cohort_report_<date>.json 최신 mtime·v2=live·구버전v1=broken 정직·부재=offline) → `/api/cohort` 라우트 → diag(측정)탭 🧮 패널: 축별(setup·grade·situation·regimexside) n·net-R 평균·승률·sparse(표본부족) 표. **surface_export 미얹음 근거**=cohort=EOD 배치 산출·ledger 파티션·봇 export 주기 독립 → 직독이 봇-off 최신성 우수+기존 측정패널(ShadowReader/ShadowPerfReader) 동형 → surface offline 미러 무접촉. ② `annotate_position_plan_stops`(surface_export)로 포지션 행에 소속 시나리오 계획 stop + 괴리율(%)+divergent 플래그 각인(entered 우선 심볼 조인·기존 필드 조합·신규 durable 저장 0). **조인=export 1회 파생 근거**=프론트 크로스-패널 의존 회피=리더 이원화 없음·positions 미러 rows=[] → 미러 무변. 프론트 실행SL/계획SL/괴리 열(음=이상 red·임계>1% 강조). `-k surface/dashboard/cohort` 323 PASS·전체 11362 passed/2 skipped·ruff 0·JS OK·app import OK. verdict=self-reviewed, no cross-model |

위험 lock: offline 미러(_offline_snapshot·_SECTION_KEYS) 동시 갱신 의무(§6 일괄)·R 산출 단일 소스·전 슬라이스 GET-only.
- W6-S1b [x]: low_water_price를 shadow_lifecycle._serialize_position에 additive 영속(+역직렬화 하위호환 None 폴백·live position_store 동형) → `_shadow_position_view` mae_r = min(0, R(low_water)) 실소싱(mfe 동형·unrealized_r_multiple SSOT·부재=honest-None). crash-only 라운드트립(persist/restore/구레코드 부재) + MAE 실소싱/floor TDD +5. `-k shadow_lifecycle or surface` PASS·전체 11295 passed·ruff clean. verdict=self-reviewed, no cross-model.
