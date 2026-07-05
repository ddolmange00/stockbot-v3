# Stage 06_activation_watch — engine/activation

> 실행 진입(B): candidate 파일 로드 → 활성화 게이트 → 주시/트리거/무효화. → WatchResult.
> 관통 계약·불변식 = `flow/system_flow_map.md`(SSOT §2 stage 06 = ✅ activation→watch→trigger 관통).
> 이 문서 = stage 세부·구현현황. ⚠️order-path 인접(observe/order loop 소비). research/ 없음(자료조사 = 코드분석).

## ① 역할·입출력 계약

- **입력**: `shared/candidates/*.json`(05 산출) → **출력**: WatchResult(활성화 상태·트리거·무효화 veto).
- 3 유닛: candidate_loader(입력 경계·LoadReport) → activation(게이트 엔진·CONTEXT_ONLY→ARMED) →
  watch(주시/트리거/무효화). 임계 동결(원칙 G).

## ② 현구현 파일 매핑 (구 `v3_trader/*` → 현행)

| 서브패키지 | 구 경로 | 모듈 |
|---|---|---|
| `engine/activation/candidate_loader/` | v3_trader/candidate_loader | loader(164)·models(81)·`load_report`·LoadReport·RejectReason |
| `engine/activation/activation/` | v3_trader/activation | activation_engine(150)·conditions(333)·defaults(38)·models(87)·rvol_band(174) |
| `engine/activation/watch/` | v3_trader/watch | watcher(234)·invalidation(335)·engine_lens(131)·watch_queue(85)·models(36) |

- **models.py 충돌 회피**: 3 유닛 모두 models.py 보유 → **sub-package 유지**(flat 불가).
- 직접 소비처(order-path·현행 경로): `engine/orchestration/runtime/order_loop.py`·`observe_loop.py` ·
  `engine/entry/entry_decider.py` · orchestrator·observe_scheduler + tests. (구 문서의 `v3_trader.*` 경로는
  engine 마이그레이션으로 현행화됨.)

## ③ 구현 현황 (Stage 06 · 3 유닛 완료)

- **candidate_loader**(첫 유닛): engine/activation 패키지 신설 + 패키지 통째 `git mv`(models R100). 재배선 소비처 6.
  로직 변경 0. ⚠️ CandidateReloader 이관·candidate_state reducer = byte-identity 초과 → **별도 슬라이스 보류**.
- **activation**(order-path 핵심): 패키지 6파일 통째 `git mv`(전부 R100) → engine/activation/activation. 재배선 다수.
  rvol_band→`v3_trader.adaptive`(DynamicThresholdTracker) 과도기 backward ref 유지·순환 0.
- **watch**(마지막): 패키지 6파일 통째 `git mv`(engine_lens/invalidation/models R100). watch→`entry.entry_decider`
  (TriggerIntent)·`feed.models`(PriceSnapshot) 과도기 ref·순환 0(역참조 없음·dashboard_state=주석만).
- **검증**: 3 유닛 전부 import smoke OK(order-path intact)·**pytest 4331 회귀 0**·ruff clean.
  검수 = 당시 Codex `/codex-safety` xhigh(이후 ⛔중단) **전부 clean** — import 경로만 변경·게이트/veto 계약 보존
  (RVOL 경계 불변·invalidation veto 위치 불변[sizing 전·order_loop:1974]·corrupt/만료 reject·fail-soft 보존).
- ⇒ **06 activation_watch stage 종료**.

## ④ 잔여 작업·owner 결정 대기

- **CandidateReloader 이관 + candidate_state reducer**: byte-identity 초과 슬라이스로 보류(별도 작업).
- rvol_band → `v3_trader.adaptive` 과도기 ref: adaptive 이동 시 해소(순환 0 유지 중).

## ⑤ 감사 findings 귀속 (2026-07-05)

- **특이 findings 없음** — activation→watch→trigger 관통 ✅(map §2 stage 06). 인접 order-path의 S3 잠복
  (shadow kill_switch 미참조·candidate_types[0] 미정렬 등)은 소비측(09/runtime·13) plan에 귀속·이 stage 아님.

## ⑥ 불변식·latent coupling

- **불변식**: 활성화 게이트 계약 보존(unwired condition NA→pending·빈 activation_required 활성화)·invalidation veto가
  sizing **전**(protect ⊥ entry 순서와 정합)·임계 동결(측정 전 튜닝 금지).
- **latent coupling**: order-path 소비처(order_loop·observe_loop)가 이 3 유닛에 강결합 — 향후 activation/watch
  계약 변경은 order-path 검수 최상 필요. 과도기 backward ref(adaptive·entry_decider·feed)는 순환 0이나 해당
  모듈 이동 시 동반 재배선 대상.
