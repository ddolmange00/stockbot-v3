# Stage 11_measurement_promotion — 측정·승격 (환류 폐회로)

> 매매흐름 stage 11(환류 E). "어느 신호·셋업이 실제 net으로 돈 버나"를 forward 측정하고, 표본·유의성 게이트를
> 통과한 것만 04 랭킹 prior로 승격. 관통 계약·감사 = `flow/system_flow_map.md`(§4-A4 학습 폐회로·§11 F5/F11).
> 이 문서 = stage 실체·현구현 매핑·잔여. (구 README 포인터 승격 — 2026-06-20 폴더 생성 후 문서가 여기서 진행 안 됨.)

## ① 역할·입출력 계약

- **역할**: reject/closed-trade cohort → net-of-cost verdict → forward edge 검정(DSR/PBO/BHY·≥2 disjoint cohort) →
  **evidence 생산**(가중 자동 flip 금지·원칙 G). 측정은 이 stage 소유, 가중 반영은 04.
- **입력**: 10의 `trade_events`→cohort · scanner-side `reject_records`(KR_<date>.jsonl) · `factor_snapshot` · thesis.
- **출력**: verdict_reports · cohort net-R · edge evidence(promotion record). **불변식**: measure-then-weight(raw→04 weight 직결 금지)·
  look-ahead firewall(2-phase: 캡처 시점 미래값 0·window 경과 후 verdict)·소표본 shrinkage·다중검정 통제.

## ② 현구현 파일 매핑 (engine/measurement/ — 실체는 코드로 실존)

| 파일 | 역할·상태 |
|---|---|
| `reject_tracker/{recorder,models,baseline,loader}.py` | reject 캡처·2-phase 원장(RejectRecord ⊥ RejectVerdict) ✅ |
| `reject_tracker/verdict.py`·`verdict_runner.py`(582줄) | net-of-cost MISSED 판정(`is_missed`·`round_trip_for`)·**트랙 A** over-filter runner ✅ |
| `reject_tracker/tag_verdict.py`(421줄)·`tag_edge_report.py`·`tag_day_stratified.py` | **트랙 B** per-tag lift·day-clustering exact 2x2 CMH·BHY q-value ✅ |
| `reject_tracker/{breadth,sector,flow}_cohort.py`·`forward.py` | regime/sector/flow cohort·forward IC ✅ 산출 |
| `reject_tracker/signal_unit_registry.py`(150줄)·`improvement_loop.py`(1,001줄) | 신호 사전등록·DSR/PBO/≥2 cohort probation(evidence-only·never flips weight) 🔶 production 배선 0 |
| `reject_tracker/backtest_overfitting_runner.py` | DSR/PBO/purged-PBO/rank-IC 리포트 🔶 소비자 0 |
| `factor_snapshot.py`(65줄)·`thesis_cohort.py`(270줄)·`historical_replay.py`(493줄) | factor 스냅샷 write·thesis cohort·replay 🔶 production importer 0 |
| `dynamic_threshold.py`·`observation_history.py`·`reject_rollup.py`·`event_logs.py` | 동적 임계·관측 이력·reject parquet 롤업·이벤트 로그 ✅ |

## ③ 구현 현황

- **측정 스택은 실존·부분 가동**: reject 트랙 A/B·cohort·verdict·BHY FDR 실가동(launchd measurement 스캔 `com.stockbot.v3.discord.scan.measurement.plist`).
- **폐회로 마지막 고리는 미폐합**(§4-A4·F5): cohort/verdict evidence → 04 랭킹/사이징 prior 보정 **소비 0**. improvement_loop이 "evidence 생산, weight flip 안 함"으로 설계됐으나 그 evidence를 owner 승인→레지스트리 갱신으로 잇는 절차가 없음.

## ④ 잔여 작업 (이 stage 소유 — F5 학습 폐회로 미폐합)

- **cohort→04 환류 절차**(도구 완료·2026-07-06): 주간 캘리브레이션 리포트 생성기 = `engine/measurement/calibration_report.py`
  (순수·evidence-only) + `scripts/run_calibration_report.py`(`--days 7` 래퍼·read-only·D3 파티션 규약 동형). 리포트는
  전략(strategy_id 축)별 net-R 합/평균/승률 + 현 레지스트리 prior 값 표 + §9.7 divergence/fallback 진단을 산출하고
  **판정 라벨만**(n<30 → HOLD(표본 부족)·n≥30 → REVIEW(owner 검토)) 낸다 — **자동 조정 제안 값은 생성하지 않는다**
  (가중 자동 flip 금지·원칙 G). **절차 = 리포트 → owner 검토 → 레지스트리 값 갱신**(각 전략 3단 research 근거 갱신 동반).
  자동 승격은 표본하한(n≥30/100)·BHY q·DSR/PBO·≥2 disjoint cohort 게이트 후(미도입).
- **factor_snapshot 처분 판정**: reader 전무·write-only 3주째(65줄) → S4 forward-IC runner 1개 신설 **또는 수집 중단**(via-negativa 후보·owner 판정).
- **improvement_loop(1,001줄)·backtest_overfitting_runner 처분**: production 소비자 0 → 배선하거나 §11 등록부에 "유지 사유" 명시 or 은퇴.
- **[F2 파생·2026-07-05] setup_archetype cohort 축 단절 처리**: 2026-07-05 이전 shadow trade 중 SWING
  복수-playbook 표본은 INTRADAY_*로 오스탬프(+EOD 강제청산 net-R 포함) → 구 INTRADAY cohort에 음의 편향.
  **해소 = cohort 캘리브레이션 소비 시점(위 환류 절차 첫 실행)에 결정론 재라벨**: provenance의
  `candidate_types`(SWING_* prefix)+`allowed_playbooks`로 sleeve-aware primary를 소급 재계산 가능
  (`select_primary_playbook` 재사용) — 재라벨 불가 레코드는 필터(asof < 2026-07-05 ∧ 복수-playbook).
  이 항목을 닫기 전 구간 혼합 cohort로 prior 조정 금지.
  **[도구 반영·2026-07-06]** `calibration_report.py`가 이 필터를 결정론 적용: asof < 2026-07-05 ∧ 복수-playbook
  표본은 `relabel_pending` 버킷으로 **분리 표기**하고 전략 net-R 캘리브레이션(main 버킷)에서 제외한다(혼합 집계 금지).
  소급 재라벨(select_primary_playbook 소환 후 main 재편입)은 owner 판단으로 별도 슬라이스에서 수행.

## ⑤ 감사 findings 귀속 (2026-07-05)

- **F5 학습 폐회로 미폐합(S2·§4-A4)**: cohort 리포트 매일 생성되나 04 소비 0·factor_snapshot write-only(reader 전무)·improvement_loop production 배선 0. "수익 학습"이 설계 핵심인데 마지막 고리 전부 단절.
- **F11 라이브 reject 판정 EOD-only 오염 basis(S2)**: 라이브 reject verdict가 EOD(일봉) basis만 사용 → **분봉 어댑터 미배선**·same-day 고가 look-ahead 위험·premarket만 안전. verdict basis에 분봉 경로 배선 or premarket-only 판정으로 제한.
- **트랙 A(verdict_runner) vs 트랙 B(tag_verdict) 드리프트 위험(S3)**: forward-join·cost 계산을 두 runner가 병렬 재구현 → 한쪽만 고치면 조용히 어긋남. 공통 forward-join/cost primitive로 단일화 검토.
- **미배선 측정 계층 ~5,000줄 인벤토리(S3)**: cohort 3종·tag_edge·signal_registry·thesis_cohort(270)·historical_replay(493)·improvement_loop(1,001) — production importer 0. 은퇴 vs 배선을 §11 등록부에서 owner 택1.

## ⑥ 불변식·latent coupling

- **불변식**: measure-then-weight(원칙 G)·look-ahead 2-phase firewall·다중검정 BHY 통제·소표본 shrinkage·evidence-only(자동 weight flip 금지).
- **latent coupling(§3-J)**: ①트랙 A/B 병렬 재구현은 "지금은 결과 같아도" 미래 cost/forward 로직 수정 시 발산 → primitive 단일화 미루면 F11 basis 수정 때 두 트랙이 어긋남. ②미배선 5,000줄을 "언젠가 쓸지도"로 방치하면 dead infra 누적(§7-6 via-negativa) → factor_snapshot부터 처분 판정.
