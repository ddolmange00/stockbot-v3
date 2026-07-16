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
| W6-S4 | intake_summary durable화 → 전환 퍼널+skip/강등 사유 패널(+entry2_by_source) | [ ] W2-S4·W5-I2 후 |
| W6-S5 | situation cohort EOD 리더(측정 탭) + plan-stop vs resolved-stop 대조(R2) | [ ] |

위험 lock: offline 미러(_offline_snapshot·_SECTION_KEYS) 동시 갱신 의무(§6 일괄)·R 산출 단일 소스·전 슬라이스 GET-only.
- W6-S1b [x]: low_water_price를 shadow_lifecycle._serialize_position에 additive 영속(+역직렬화 하위호환 None 폴백·live position_store 동형) → `_shadow_position_view` mae_r = min(0, R(low_water)) 실소싱(mfe 동형·unrealized_r_multiple SSOT·부재=honest-None). crash-only 라운드트립(persist/restore/구레코드 부재) + MAE 실소싱/floor TDD +5. `-k shadow_lifecycle or surface` PASS·전체 11295 passed·ruff clean. verdict=self-reviewed, no cross-model.
