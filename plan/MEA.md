# plan/MEA — 측정 (사다리 70 VALIDATION ENGINE · 60 HUMAN)

> **보관(2026-10-18)**: 실행 계획 = `plan/FINAL-FORM.md`(MEA 단위 없음). 측정 방향은 10-12 정민님 결정(백테스트 = 검색식 선정력만, `docs/research/2026-10-05-owner-decisions.md`)이 대신한다. MEA-ID 는 코드 주석이 인용하는 근거로만 남는다.

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 = `PLAN.md`. 설계 원문을 길이 때문에 요약하지 않는다.
> 판정: `[100·C]` = 판단 정확성·리플레이 정직성·Human loop 원장(S4 하네스가 90 acceptance runner 가 되기 위해 필요). `[R]` = 알파·코호트 탐색 측정(100 이후 전략 튜닝 단계에서 수행).

## 4. MEA — 측정

- [ ] MEA-12 `[100·C]` 지표 검산(대표님 2026-09-15): 지표마다 기준값 fixture(수작업 계산·문헌 예제)로 단위 테스트 + look-ahead 감사(완료봉·as_of)를 quant-reviewer 가 1회 전수. 결과 = STRATEGY prior 표(BP-7) 의 "현행값" 열.
  - 2026-10-01 검수 반영 상세: [MEA 실행 범위·선행 조건·인수 기준](MEA.md#검수-반영--실험을-끝까지-실행하는-상세-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 20 B: Rust 커널 이식 시 같은 fixture 로 Python parity(`stockcore` PyO3) — 지표 정의(결손 처리·최소 관측 수·세션 경계·봉 종료 시각·조정 기준·반올림)는 `STRATEGY.md`·전략 패키지가 소유.
  - SB-6 재무 산술/소비 검증(10-01): DAT-11·22의 전체 financial bundle → 분기/TTM 연구 receipt → 연구 사실/공통 판단 패킷을 격리 DART 생산자·Parquet 저장/재조회로 검증했다. 호환 범위·단위·회계연도·네 분기·중복·누락·비양수 분모·proxy·overflow·원입력 hash/옛 판본 보존을 대조하며 계정 결손은 0이나 과거 연간 TTM으로 메우지 않는다. READY는 산술 충족이고 source health/공개시각·원공시 독립 검증·예측력은 별도다. 기존 점수/자격 가중·승격 기준 변화 없음. 실제 두 저장본 읽기 대조·최종 관련 회귀와 중간 실패는 OPS; 기업별 노출/조건부 후보 및 비용·공유자본/OOS 효과 인수는 남는다.
  - SB-6 재무 표시 시점(10-01): Python 계산→기존 연구 Parquet→Rust→Svelte를 같은 입력 receipt로 대조했다. 실제 0/결손·미지원 정책/다른 분석 SHA/계정/aware cutoff 거절·가격만 갱신된 재무 cutoff 보존·재무 자체 교체 시 보류를 검증했다. 한미/NVDA 새 재무 파생의 이전/현재 이력과 점수 불변은 확인했으며 원공시 독립 검증·공개시각·경제성·현재 가동 인수와 분리한다(OPS).
- [ ] MEA-4 `[100·C]` ASOF 태그 무한 카디널리티 → provenance 필드 이관(구 F3, quant).
- [ ] MEA-10 `[100·C]` SB-4: replay 산출 라이브 덮어쓰기 가드·resim n=0 위장·"LIVE funnel" 라벨·`/api/shadow` 소비자 0. S4 선행.
  - 2026-10-01 검수 반영 상세: [MEA 실행 범위·선행 조건·인수 기준](MEA.md#검수-반영--실험을-끝까지-실행하는-상세-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 70: 리플레이 산출은 `outcomes/` 별도 파티션, 라이브 원장과 writer 분리(single writer).
- [ ] MEA-11 `[100·C]` DK-8 잔여: shadow deny 원장 스탬프·us_shadow_book 무배선·사다리 스탬프 누락·번들 2-writer TOCTOU.
  - 2026-10-01 검수 반영 상세: [MEA 실행 범위·선행 조건·인수 기준](MEA.md#검수-반영--실험을-끝까지-실행하는-상세-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: deny/no-trade 도 `StateTransition` 이벤트로 Decision Tape 에 남김(why-not provenance, 100 조건 7).
- [ ] MEA-14 `[100·C]` 관측 5축(`ARCHITECTURE.md` §8) + 유효 베팅 수·섹터 합산 노출 표시(§8 표) — `gate_funnel.v1`·`data_completeness.v1` 확장 + 의미 단위 지표(`decision_age_ms`·`unknown_rate_by_capability`·`capital_denial_reason` 등).
  - 2026-10-01 검수 반영 상세: [MEA 실행 범위·선행 조건·인수 기준](MEA.md#검수-반영--실험을-끝까지-실행하는-상세-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - (IN-0036) 노출 집계 축 = gross/net·sector·theme·factor·issuer·currency·event-risk, pending order/reservation 포함 · 화면은 어느 전략·lot 이 노출을 만들었는지 drill-down.
- [ ] MEA-13 `[100·C]` Human/Brain cohort(§11·§14): 토스 수동 체결 → `HUMAN_DECISION_EVENT` + Brain intent 스냅샷 + divergence, Decision/Outcome Quality 분리(60 HUMAN — `human.sqlite` `human_decision_events`).
- [ ] MEA-1 `[R]` conviction A등급 도달률 실측.
- [ ] MEA-2 `[R]` 강등·loose 사유 디스크 영속.
- [ ] MEA-3 `[R]` 슬리피지 분해 영속(체결 모델 3 arm 과 함께 — `STRATEGY.md` §11).
- [ ] MEA-5 `[R]` tag_edge 데스크 카드.
  - 1차 구현(2026-10-04, `wk/tag-edge-rust`, 측정 전용): 러너가 발견한 후보마다 그 종목 스크린의 태그를 `runtime.sqlite` 세대 15 `candidate_tag`(`candidate_tags.v1`, 표시 발행기 1분 주기, `screened_at_ns` ≥ 발견 시각, 발견 세션이 지났으면 `SESSION_PASSED`)에 기록 → `stock-analysis tag-edge --market KR|US`(규칙 `tag-edge.2026-10-04.1`): forward = 스크린 시각 뒤 처음 여는 세션의 고가 vs 그 앞 세션 종가, 왕복비용(국장 = legacy size-aware 측정비용 그대로 · 미장 = 러너 미장 비용표) 뺀 ≥5 % = 적중, 미도래 = PENDING, 봉 결손·가격 단절 = UNKNOWN. 두 층(VERDICT 이항 lift · STRATIFIED 세션 층화 정확 검정, 둘 다 BHY 0.10)이 legacy `tag_verdict`·`tag_edge_report` 와 bit 단위 parity. 출력 = 분석 lake `tag_edge_obs`·`tag_edge_stats`(`market=<M>`), 데스크 = 발굴 › 검색식 "태그 적중 한 줄"(§17 `tag_edge` 같은 형상, 미장 포함). 실데이터(읽기 전용, 2026-10-04): 배포 러너 기록 세대 10 → 태그 행 0(NOT_READY) — 세대 15 배포 뒤 쌓인다. 미완: 복기·검증 카드(두 층 표), 기존 후보(배포 전 발견분)는 SESSION_PASSED 라 태그 없음.
- [ ] MEA-6 `[R]` 잔여: narrative_coverage 분자·정산기·COUNTER_TREND registry 등록.
- [ ] MEA-7 `[R]` DK-16 이벤트 창 forward 성과 비교(조정은 측정 후).
- [ ] MEA-8 `[R]` DK-17 국면 판정 정산기(+5/+21 세션)·US SPY 축.
- [ ] MEA-9 `[R]` S11 US 역행 강도 발화 분포·`min_symbols/min_down_days` 적정성.
- [ ] MEA-15 `[100·C]` **연구 유효성·승격 거버넌스**(IN-0017, 70 — `STRATEGY.md` §11 [목표]): 데이터 구간 = DEV / VALIDATION / FINAL_UNTOUCHED, FINAL_UNTOUCHED 는 promotion 직전 제한 횟수만 개봉 · holdout_id 마다 개봉 횟수·주체·strategy_version append-only 원장 · holdout 결과를 본 뒤 전략/피처/PM/비용모델이 바뀌면 그 holdout 은 untouched 아님(새 버전 = 새 검증 경로) · overlapping horizon 은 availability 기반 purge/embargo 검증 · Shadow 튜닝도 데이터 사용(같은 기간을 다시 OOS 라 부르지 않음) · promotion evidence bundle = trial lineage·failed_siblings·data/feature/package/fill/cost version·untouched 결과·realistic/stressed Shadow 결과 · 미달 전략은 낮은 authority 유지 또는 NO_NEW/RETIRED, 결과 삭제 금지 · 수익성 기준 ≠ 플랫폼 correctness 기준(서로 덮지 못함). 종결 = 100 이후 튜닝이 새 Package/version + evidence bundle 생성으로만 반복.
  - 2026-10-01 검수 반영 상세: [MEA 실행 범위·선행 조건·인수 기준](MEA.md#검수-반영--실험을-끝까지-실행하는-상세-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - (IN-0083) 난수 규율: RNG algorithm/version + seed 를 trial manifest 에, 병렬 worker 는 stable stream partitioning · seed 미지정 실행은 promotion evidence 생성 불가 · live core 는 RNG 의존 결정 금지.
  - (IN-0087) 라벨 계약: horizon 종료 전 상폐·거래정지·데이터 종료는 censored 로 구분(강제 win/loss 금지) · intrabar target/stop 동시 도달은 ambiguous precision tier · label generator version 을 trial fingerprint 에.
  - (IN-0088) 유효표본: 겹치는 보유기간·동일 섹터 군집·반복 심볼 노출을 반영한 effective n 을 raw n 과 구분해 승격 게이트에 사용 · 상위 1~2 거래 기여율 보고, slice 표본 부족은 shrinkage 또는 ABSTAIN.
  - (IN-0089) champion/challenger: Registry 에 champion·challenger 명시, challenger 는 evidence 통과 전 authority 0(shadow-only) · 같은 시장 기간 decision divergence·결과 차이 비교 · 승격 후 기존 champion 은 NO_NEW + open position pin 유지, rollback 조건·evidence 무효 범위 사전 정의(staged allocation 은 `[R]`).
  - (IN-0098) 재현 capsule: ReleaseBundle id + package set + RuntimeConfig hash + dataset generation + universe/calendar/corporate-action revision + fill/cost model + seed 를 한 capsule 로, 입력이 retention 으로 삭제되면 restore 위치·checksum 을 capsule 에 기록 · capsule 하나로 isolated 환경 replay 명령 생성, 월 1회 샘플 복원 재현 검증.
- [ ] MEA-16 `[R]` **조건부 빈도 통계 — "이 자리 승률"을 정직하게**(대표님 2026-10-03 "어느 자리에서 어떤 조건을 기다리면 승률이 높다"; 방법론 = LuxAlgo edge-stats, Rust·Parquet 로 재구현): 존·증거 단위 `P(결과 | 조건)` — 예: 존 리테스트 HELD/BROKEN, 돌파 후 리테스트 성공. 모든 값에 N·Wilson 95% CI·최소표본(30 미만 경고, 10 미만 무추정)·전후반 안정성·연도별·최근 250 vs 전체, 질의 원문 + 해당 세션 drill-down. 비용 후 R 분포는 MFE/MAE·time-to-target 과 함께. 완료봉·`confirmed_at` 이후만 라벨(IN-0087 censored). 결과는 표시·연구용 — 매매 반영은 MEA-15 승격 경로.
  - 1차 구현(2026-10-03, `wk/mea16-stats`): 사건·라벨 `edge-events.2026-10-03.1`(존 리테스트 FIRST/REPEAT·OB 재방문·BOS 리테스트·스윕 되돌림·FVG 채움, 10봉·1 ATR, 사건 봉 종가만, 가격 단절·20일 공백·거래량 0·데이터 끝 = censored), 통계 `edge-stats.2026-10-03.1`(군집 보정 유효표본·Wilson 95%·10/30 규칙·전후반·연도·최근 250세션), 분절 `edge-segments.2026-10-03.1` — `rust/stock-data/src/edge/`. 시장 단면 = `stock-analysis edge` → `edge_events.v1`/`edge_stats.v1`(분석 lake), 종목 자체 = 차트 조회 시 계산(`overlays.edge_stats`), 데스크 = 존 호버 한 줄. 미완: 비용 후 R 분포, 질의 원문 drill-down 화면, 정기 실행 슬롯.
  - **[코드 2026-10-04, wk/hist-depth]** 분절 `edge-segments.2026-10-04.2` · 가격정책 `price-policy.2026-10-04.4`(2-G 회전대금 척도 재조정과 합본): KR 가격 단절 = 그 세션의 가격제한폭 밖(`rust/stock-data/src/price_limit.rs` 날짜표 — 2015-06-15 전 ±15 %, 이후 ±30 %, 기준가 = 앞 종가(계수가 끼면 계수로 옮긴 값 + 기준가 호가 한 틱), 이관 이력 원 단위 반올림 1.15원(앞 종가 0.1 % 상한)) · US = 비율 규칙 그대로. 실 lake 측정(읽기 전용, as-of 2026-10-04, 원장 2,430행): KR 저장 단절 512 → 466(이관 47 → 1), 설명 285 → 287(권리락일 2), 남은 227 → 179 — ±30 % 경계 반올림 48 해소, 원가↔원가 455 그대로 · US 2,825 그대로. edge(KR) 사건 471,777 → 471,913(+0.03 %), 묶음 비율 소수 셋째 자리까지 같음. 남음: 정리매매(가격제한 없음)·재상장 첫날 시초가는 여전히 단절로 잘린다 — 상장 달력(symbol master 폐지일) 필요 · `kr_derive/highs_lows` 의 ±30 % 자격은 평평한 값 그대로(2015 전 창을 계산할 때 같은 표로 옮길 것).
  - U5 스타터 1/3 vs 전량 대기(대표님 2026-10-03 "좋은 종목 자리 기다리다 놓치지 않나"): Shadow 반사실 2 arm(스캔 즉시 다음 봉 시가·비용 포함 vs 현행 대기)을 셋업별로 기록, `no_trade_forward_d1.v1`·`ENTRY_FILTER_COSTLY/PROTECTIVE` 와 함께 놓친 R vs 피한 R 비교.
    - 1차 구현(2026-10-03, `wk/u5-arms`, 관측 전용): 세 갈래 `IMMEDIATE`(발견·계획 준비 뒤 첫 세션 시가 1R) · `ACTIVE_RULE`(러너 실제 체결, 활성 버전 그대로; 미진입 = 0R) · `STARTER_ONLY`(러너 스타터 체결만, 없으면 즉시의 ⌈1/3⌉)를 같은 손절·§7-1 격자·수수료/세금/슬리피지로 완료 일봉 위에서 진행 — `rust/stock-host/src/composition/counterfactual.rs`(`entry_arms_d1.v1` · 체결 `d1_bar_fill.v1` 지정가 관통만 체결 · 관리 `swing_lattice_d1.v1`), 원장 `counterfactual_arm`(runtime.sqlite 세대 14, 결론 난 갈래만 1회 기록, censored = 끊김/데이터 끝/120 세션), 요약 `entry_arms_summary.v1`(시장 × 전략 × 발견축, 비용 후 R 분포, 짝 비교 R 합·유효 n·Wilson·10/30 규칙, 판정 `WAITING_COSTLY/PROTECTIVE` 등 유효 ≥ 30), 조회 `ui.runtime_review.v1.entry_arms` + 복기·검증 구획. 결정 무영향 = 켜고 끈 같은 하루의 결정 표 동일(`tests/runner.rs`). 미완: 분봉 정밀도(러너 관리 TF M15 대비 일봉 근사), 검출기 귀속(`detector_record` 공백), 시나리오 개정 후보(`SCENARIO_REVISED` 미라벨), 실제 데이터 표본(가동 후 축적).
- [ ] MEA-17 `[R]` **급등주 라벨 원장 + 발견 재현율·등급 정밀도 기준선**(대표님 2026-10-06 "그날 상한가, 일주일 내 상한가·몇십 %, 몇백 % 오르는 종목을 국장·미장 상관없이 싹 다 잡아내고 진입까지 … 점수보다 등급, 점수를 구간으로"). 계획 = STR-29, 이 항목은 측정만 소유한다.
  - 라벨(사전 고정, 완료 일봉만, 결정 시점 = KR 07:00·US 21:00 스캔 = 직전 완료봉까지 사용): KR `UL_D0` 당일 상한가 마감(상한가 = 전일 종가 × 1.30 을 호가단위로 내림한 값, 실제 종가 = 상한가) · `UL_TOUCH_D0` 당일 고가가 상한가 도달 · `UL_W1` 5세션 안 상한가 마감 1회 이상 · `UP30_W1`/`UP50_W1` 5세션 안 고가 ≥ 결정 종가 +30%/+50% · `UP100_M1` 20세션 안 +100% · `UP200_Q1` 60세션 안 +200%. US = 가격제한 없음 → `UP20_D0`(당일 종가 +20%) 와 나머지 같은 창·같은 배율. 기업행위 조정 가격(DAT-13), 유동성 하한은 결정 시점 값(as-of), 거래정지·관리 종목은 별도 표시.
  - 측정: ① 기저율(라벨별 연간 사건 수·종목 비율) ② **재현율** = 사건 종목이 결정 시점에 우리 후보였던 비율(발견 검출기 2종·검색식 13종·등급별) ③ **정밀도** = 등급·검출기별 P(라벨) ④ 놓친 사건의 결정 시점 상태(어떤 데이터·패턴이 있었나)를 표로 — STR-29 특성 후보의 입력. 기간 = 2010~ 일봉 lake, 매월 "한 달 전 시점 후보 → 이후 추적"(대표님 2026-10-04 측정 방식). 출력 = analysis lake `mover_labels`·`mover_recall`.
  - 판정 어휘: 숫자만 보고(PENDING/HOLD 규약 그대로), 자동 조정 값 생성 금지(STRATEGY §11 evidence-only).

## 검수 반영 — 실험을 끝까지 실행하는 상세 (2026-10-01)

기존 TrialSpec/holdout/uncertainty/promotion/tape/replay/lake pin을 배선하는 MEA-10·11·12·14·15/S4 상세다. 새 통계 원장이나 결과 전용 전략 엔진을 만들지 않는다. 10-01 확인 DB에는 trial_registry 10, trial_lake_pin 226, repro_capsules 0이었으며 이는 확인 시점/DB 범위의 영속 관측이다. 순수 커널 존재나 trial 행 수로 재현 하네스 완료를 주장하지 않는다.

### 1. 실험의 입력과 등록 — MEA-15

- SB-6 판단 보존은 P0부터 시작한다: 후보와 제외 모두 당시 입력·available_at·원천/공식/후보 정책 판본·점수 원값/상한·조건·미확인/제외 이유·자본 상태를 유지한다. 새 계산/설명은 새 판본이며 과거 판단을 덮지 않는다. P2에서 공시/수급/최근 재무/비교군/매크로를 한 축씩 같은 후보·시점·비용·공유자본으로 비교하고 실패 탐색/놓친 기회/불필요한 차단·OOS·표본 불확실성을 포함한다. 코드 회귀 성공은 경제성 입증이 아니다.
- SB-6 P0 입력 보존 구현(10-01): 새 후보 분석의 candidate_analysis_source.v2는 수신 pin 원문·SHA와 원래 후보 cutoff/가격 시각을 보존하며 workspace의 candidate_input_ref는 actual 원본/완료 archive body·내용 주소/멤버십 대조 뒤만 관계를 낸다. 이는 이후 연구 입력의 추적이지 당시 선정/시나리오의 재작성이나 승격이 아니다. 구 v1의 해시에서 원문·전체 스캔/제외 이력을 추정하지 않는다. Source/pin/달력/시각·관계 회귀와 shadow 주문/OOS 경제성은 별개이며 후자는 미입증이다(DAT/OPS 상세).
- 성공 분석 job의 status만으로 원래 후보 분석과의 일치/교체를 판단하지 않는다. 실제 결과/current content ID·수신 pin·원본/완료 archive 대조로 보류 사유를 구분하며 새 완료 receipt의 NOT_READY/미확인·손상은 공통 평가/후보 등록 gate에서 거절한다. terminal job과 당시 입력/결과를 보존한 회귀를 확인했다. 정책 교체 실험의 새 요청 판본·기존 평가 재검증·전체 입력 graph·OOS 효과는 남아 있다. 상세 구현/실행 근거는 DAT/OPS이며 S04/ACC 선정 가중·승격 규칙은 변경하지 않았다.
- 보정/당시 판단 분리 소비(10-01): quick/full/evaluation/frozen proof에 실제 reprocessing receipt/PIT를 전달하며 후보 cutoff 뒤의 정보/보정은 과거 exact 근거로 쓰지 않는다. fresh Shadow 승인은 동결 입력을 재검사하고 health-only/시각·완료 증거 부재는 제외 사유로 남긴다. 생성 전 평가/관측 전 state와 미래 발행 manifest도 거절한다. 이후 계산·판본 교체는 이후 시각의 새 실험 경로에서 평가하며 과거 기록을 바꾸지 않는다. 실제 두 저장 보정판의 원래 cutoff 거절과 코드 회귀는 경제성/OOS·Rust 실행 replay 인수가 아니다. 정책 교체 요청 판본/전체 archived evidence 가용 시각·공유자본 비교는 여전히 남는다.
- 내용 변경과 매크로 재생 보존(10-01): 동일 generator revision의 다른 분석 내용/근거는 독립 평가 요청이고 옛 job/원문/동결 판단을 덮지 않는다. 구 ID와 새 ID 모두 원래 시나리오의 종료 결정을 보존하며 새 등록 쓰기 실패가 기존 active 판단을 종료시키지 않는다. 매크로 조회는 지정 cutoff 이후 수집된 정정/반응·발표 뒤 예상으로 당시 사실/서프라이즈를 재구성하지 않는다. 격리 재생 회귀는 input chronology/보존 증거이며 기능별 비용 후 비교·공유자본/OOS·경제성은 미입증이다.

- 매크로 반응 근거 분리 보완(10-01): 생산자 v2의 기준/종료 가격·시각·단위/부호·수신 해시를 v3 해석에서 대조하며 raw 숫자/문구와 배제 사유를 유지한다. 기존 실제 v1 11건은 기록된 시각 근거이며 새 산술/독립 원문 검증으로 소급하지 않는다. 시각·단위·산술 회귀 PASS와 가격 동행 확인은 경제적 인과·기업별 실적 효과·매매 기대수익의 증거가 아니다. 비용·공유자본·표본외 대조 및 P1 실제 후보 조건 연결은 계속 미완료이고 연구/매매 가중은 그대로다.
- 연구 가설은 기대 효과·변경 축·관측 단위·대조군·표본 기준·실패/중단 기준·탐색 범위를 실행 전에 고정. 기존 parameter registry/prior와 package hash를 사용한다. DEV 결과를 보고 고른 최종 수치를 최초 사전등록처럼 소급하지 않는다.
- TrialSpec에 package/feature/PM/capital/execution/cost/universe/calendar/corporate-action/dataset generation, label generator/price basis, 기간 역할, seed/RNG partition, variants_tested를 완전 전개한다. label horizon/embargo/중복 기회 처리와 market-local 날짜도 고정한다.
- 제출 직후 append-only 등록/입력 pin을 확보하고 RUNNING→SUCCEEDED/FAILED/CANCELLED/INSUFFICIENT_DATA 상태와 결과를 연결한다. 현 Shadow run-open/seal 흐름에서 durable 등록 시점 차이를 확인해 crash 시 실패 trial 누락을 막는다. 동일 hash 재실행은 attempt로 기록하고 독립 탐색 횟수를 부풀리지 않는다.
- 인수: 실행 중 crash해도 시작 사실과 입력 핀 복원; 실패/중단/빈 표본도 남음; 동일 spec 재시도 독립 n 증가 없음; input 변경/의존 모델 변경은 다른 hash. 운영 lake는 읽기 전용, 산출은 isolated/outcomes 전용 writer다.

### 2. L1 — 수학 정확성과 증분 정보 분리 — MEA-12 / DAT·STR `[R]`

- SB-6 경제 관측 검산(10-01): 같은 BLS 수집의 월간 정의/단위·직전 달 계산값을 사용하며 가격 상승률 둔화/가격 하락, 고용 증가폭 둔화/일자리 감소, 실제0/결손을 구분한다. 정정의 자기 수신 시각/hash, cutoff 이전 재생·schedule-only 단위 혼합, NaN/Inf 원값 오류 표식과 NOT_READY를 대조했다. Python→semantic 저장→Rust→UI 합성 fixture/현재 원장 HTML 검증은 입력 전달·설명 범위 증거다. 대안 조건은 충족 미판정이며 기업 노출/조건부 실제 후보·인과/비용/공유자본/표본외 효과는 미입증, 기존 S04/ACC와 연구 가중은 유지한다(DAT-15·OPS 실행 기록).
- correctness: 수작업 작은 fixture로 ATR/RVOL/252 high/box/swing/level clustering/size/fee/반올림/달력/정정 확인. forming/future/late correction·결손·원천 변경 fixture를 포함한다. Python parity는 기준 정의와 일치할 때 증거로 쓰며 동일 오류 복제 가능성을 고려한다.
- information: 동일 PIT universe/기간/가격 기준에서 feature 추가/제거가 horizon별 결과에 주는 증분 차이를 측정. 국면·시장·시간대·유동성·symbol/sector slice별 raw/effective n·coverage·CI·MFE/MAE·time-to-target·invalidation을 표시한다. 검산 통과를 예측력 입증으로 바꾸지 않는다.
- 인수: 입력 제거/시각 이동이 기대한 결손/차이를 만들고 이미 지난 판단을 바꾸지 않음; 전체 기간 평균 외 tail/slice/소수 거래 기여율 출력; 사전 고정 표본 미달은 INSUFFICIENT/ABSTAIN. confluence 점수와 가격 도달 확률을 동일시하지 않는다.

- DAT-15 고용 구성 L1 추가(10-01): 같은 capture의 CPS 실업률/참가율 % 수준·%p 변화와 CES 명목 평균 보수 월간%·주당 시간 차이를 분리 검산했다. 급여 증가/감소와 실업률 상승의 서로 다른 관측·실업률/참가율 동반 하락·평균 보수/시간 방향 불일치·실제0/직전 보수0/부분 결손·정정 때 구 구성 미차용·NaN/중복/기간/단위 오류를 대조했다. semantic 저장과 공개 표본 HTML까지 전달을 확인했지만 통계적 유의성·국면 확정·기업/종목 효과·매매 자격·L2/L3/OOS 인수로 승격하지 않는다. 새 조건부 설명과 원천 판본은 보존하며 기존 가중은0/미승격 상태다(OPS).

- DAT-15 기업 노출 원입력 L1 추가(10-01): SEC 실제 단위 정의와 2015/2020/2022 숫자 변환·scale/sign·기간 시작/종료·축/구성원·문서 지문을 비교했다. USD/EUR·실제0/nil·미지원 변환·overflow/underflow·잘못된 태그 namespace/CIK·중복/혼합 context·동일 수치 다른 축 및 원 분석과 packet 변조를 대조한다. source coverage와 숫자 비교 가능성을 구분하고 접수 metadata만으로 과거 가용성을 입증하지 않는다. 실제 NVDA4문서의 현재 추출 상한 내 값·Python→Parquet→Rust→UI 전달은 확인 범위 증거이며, 전체 노출 coverage·환율/금리 순효과·조건부 종목 후보·매매 자격·L2/L3/OOS 경제성은 미입증이다(OPS).

- DAT-15 회사 PIT 매크로 L1 추가(10-01): 격리 BLS 실제 생산자/append-only 원장·실제 반응 collector fixture→기업 기준시점 원장 조회→두 대안 조건→공통 packet/연구 API를 대조했다. 미래 정정 차단·DB/WAL 내용 보존/SQLite shm read marks 구분·일정만 있는 행·최신 오류의 과거 대체 금지·같은 시각 충돌·기간 불일치·실제0/UNKNOWN·명시 만료·원 회사/조건/입력 변조·예산 전체 생략의 원 지문/수 보존·패킷 전체 review 유지·기간 누락 XBRL의 명확한 계약 실패/카탈로그 분리를 검증했다. 합성 입력의 PARTIAL_SUPPORT와 실제 한미 원장의 INSUFFICIENT_INPUTS, 실제 NVDA 판독 실패를 구분하며 노출·후보·전략 자격·운영 표시/가동·L2/L3/OOS 효과는 미입증이다(OPS).

- DAT-15 SEC source restoration/CAS L1 추가(10-01): 동일 retained bytes와 기존 fact의 비기간 필드·metrics가 일치할 때만 기간 복원, 원 지문/메타데이터/단위/원값/행 위치/부분 기간 충돌·미래 복원 시각·evidence pin 거절을 검증했다. v2 receipt의 basis/부모 SHA·연구-only nomination 차단·quick/full/Parquet 보존·기존 job preview/write·오류 exit·상한·멱등 재시도·경쟁 부모 거절을 대조했다. Rust commit lock의 동시 작성자2개 중1개만 저장되는 실제 경쟁 회귀를 포함한다. 예산의 동일 재무 flow 참조는 실제0/null·전체 원 input·position 값 동일 및 참조 변조 거절을 검증한다. 실제 NVDA preview/typed40행/packet 성공은 확인 범위이며 당시 LLM 요청 실패는 후속 전송 검증으로 이어간다. 기본 설치 binding/운영 저장·전체 writer CAS·P2 경제성/P3 성능은 별도 잔여다(OPS).
- DAT-15 전송 L1 후속(10-02): 회사 연구만 opt-in 공통 열/긴 원 문자열 사전 전송, bool/int/float·0/null/부재·빈 공통 행 수·중첩 표·원문 줄바꿈/인용부호 보존, 참조 범위/타입/중복 열/index·원 예약 키 충돌 거절 및 120개 재현 가능한 혼합 입력을 검증했다. 기존 중첩 표의 wrapper를 재구성 후 다시 풀지 않던 audit decoder도 보완했다. 관련6 suites222 PASS/14.99s, Ruff4 PASS. 실제 NVDA의 현재 해당 참고자료1건을 붙인 요청 required22317≤22528, 원 사실·참고자료 전체 동일/추가 projection 없음은 preflight 증거이며 정확한 모델 prompt_eval_count/새 설명은 미실행이다. 별도 broad run225 PASS/1 FAIL: 데스크 최근 재무 투영 기대1건은 HEAD 전송 코드에서도 같은 rung2/재무 제외로 재현, 종목당2800-byte/필수 축 배치 후속 보완을 남긴다. 실패를 PASS나 이번 변경의 회귀 해소로 바꾸지 않는다(OPS).

- DAT-15/데스크 같은 입력 L1 후속(10-02): 위 데스크 실패는 중복 공시 인용/선택 정책을 한 곳에 두어 원2800-byte 예산과 gate/필수 축을 유지한 뒤 해소했다. 당시 broad11 suites364 PASS19.53s; 이후 quick pin/저장 fact fingerprint 보강의 최종 데스크53 PASS4.83s 및 연구/macro/packet95 PASS6.82s, 관련9files Ruff PASS다. 전체 최종 트리를364건 다시 실행했다고 주장하지 않는다. 지정 과거 본문/최신 교체·pin/cutoff 충돌·gate 이유/6개 영수증·stale·전체 수/locator/hash, 패킷 변조의 부수효과 전 거절, 같은 ID 참고자료 내용 정정·macro 정정의 재생성, quote 변경 시 원 연구/현재 packet 분리, 저장 macro/기준/facts의 지문·계보·권한/NaN 손상과 원 캐시 파일 보존을 검증했다. 실제 NVDA 메모리 복원 child의 동일 생산자 packet 재계산 및 참고자료 포함 무손실 요청 required22317≤22528은 preflight이며 실제 모델 생성/운영 저장/화면·가동·경제성 증거가 아니다. 운영 캐시4건의 NOT_CAPTURED를 전체 반응 미관측으로 바꾸지 않는다(OPS).

- 기업 macro Rust/UI 소비 L1 추가(10-02): 격리 실제 Python 발표/기업/연구 생산자와 모의 LLM의 두 조건 사례를 Rust receipt/hash 소비·전체 컨센서스 조회·paired surface fixture→UI guard→Svelte HTML로 검증했다. 원 연구/현재 DEEP 판본 불일치·현재 원문 손상 UNKNOWN·캐시 내용/계보/권한/JSON 타입 손상은 원 조건 재조인 없이 분리된다. UI는 실제0/UNKNOWN·1μs 미래 입력·수집/반응 시각·분모·단위/조건 타입 오류·비영 작은 반응값·구 서버 부재를 검증하며 새 판단을 계산하지 않는다. Rust stock-host library165 PASS1.50s(새 macro3건 포함), surface_analysis16 PASS4.06s, Clippy/rustfmt PASS, UI 관련3files25 PASS1.39s/check0오류·0경고다. 두 원 생산 사례 SSR HTML20601/20518bytes와 결손/과거/작은 비영값 표시를 확인했다. 첫 SSR 실패는 별도 Svelte runtime 인스턴스의 검증 도구 구성 오류였고 동일 Vite SSR graph의 renderer로 수정한 뒤 통과했다. 브라우저/모바일·운영 캐시 재생성/표시·LLM 새 설명·기업 실노출/조건부 후보/가격거리·L2/L3 효과는 미인수다(OPS).

- P0 연구/패킷 원문 보존 L1 후속(10-02): 원 오탐/새 설명의 원문 bytes와 입력·조건·제외/타입·0/null 보존, 최초 캡처 멱등성·소급 조회 차단, source header/SHA/시장/권한·미래 cutoff/잘못된 partition/손상 거절을 검증했다. 실제 Python 연구/패킷 생산자와 모의 LLM 경로에서 macro 변경의 두 판본·연구 생성 중 경쟁 게시·두 작성자의 같은 predecessor·detached IO 중 입력 객체 변경·보존 실패/미설치 binding을 대조한다. 이력 조회는 현재 분석 없이도 정확한 SHA를 제공하고 private 사실을 제외하며 미캡처404/미준비503/공개 ns 정밀도와 캡처 범위·게시 미입증을 구분한다. 캡처 시각은 commit 가시성/실제 판단의 가용 시각이 아니므로 OOS replay 입력의 availability proof로 자동 채택하지 않는다. 실행 수치/최종 검증·정리는 OPS, 전체 입력 graph/게시 receipt·운영 인수·L2/L3 비용·공유자본/OOS 효과는 미완료다.

- P0 원 연구 Rust/화면 소비 L1 후속(10-02): 실제 Parquet 원문을 현재 분석 없이 SHA로 선택하고 두 상반 조건의 원 입력 지문·원 설명·캡처 clock 문자열·페이지 분모를 대조했다. 현재 연구/DEEP 손상은 이력을 바꾸지 않으며 지정 원문 부재/이력 손상/잘못된 좌표를404/503/422로 구분한다. 공개 문자열/객체·출처/판본/권한·private 사실 제외와 미래 capture 필터를 검증한다. 실제 Rust HTTP route·Worker·AnalysisPage와 두 Rust 골든 응답으로 현재 분석404에서 이력 열기, 빠른 선택/늦은 응답 보호·키보드 Enter·원문 재조회404의 같은 판본 보존/실패 표기·최신 캐시 폴백 없음 및375px 가로 넘침0을 확인했다. 원문 캡처는 commit/게시 가용성·원 설명의 정확성·현재 전략 자격·경제성 증거가 아니다. 정량/중간 검증 도구 실패·잔여 성능/운영 인수·정리는 OPS이며 L2/L3/OOS 및 전체 판단 input graph/원문 availability receipt는 미완료다.

- P0 CompanyAnalysis 원천 게시 보호 L1 후속(10-02): 실제 원천 Parquet 작성자와 모델 생성 중/원문 보존 직후 정정, atomic 캐시 쓰기 동안 작성자 대기/게시 뒤 진행, cache hit의 오래된 source pin, callback 실패 뒤 lock release, 원천 결손·같은 ID 다른 내용·guard 미설치·원천 CURRENT 손상을 대조했다. 실제 연구 POST409/503 및 교체 전 기존 원문 보존/생성 결과 archive를 확인했다. 원 source bytes/typed 지문을 담은 새 requirement는 성공/availability receipt가 아니며 구 미캡처 cache를 소급 수정하지 않고 새 판본을 생성한다; 지문 변조는 게시 전 거절한다. native source lock의 정확한 현재 ID/hash·row 본문/컬럼·옛 이력과 source/caller source 관계를 검증했으며 lock은 모델 호출 동안 held 상태가 아니다. 원천 교체 뒤 이미 게시된 파생의 자동 무효화·전체 graph/다른 입력의 동시 보호/성공 게시 receipt·운영 설치/가동·L2/L3/OOS 효과는 별도 미인수다. 수치·중간 실패·임시물은 OPS.

- P0 macro 원천/전체 입력 L1 후속(10-02): 실제 immutable SQLite writer와 기준시점의 전체 접힌 입력을 재대조하고 archive 직후/모델 생성 중 정정·atomic 쓰기 동안 writer 대기/이후 진행·cache hit의 옛 pin·callback 뒤 두 원천 guard release·SQLite/JSON corrupt·실제 API409/503을 검증한다. 미래 capture 제외·동일 instant의 cutoff 표기 보존·NOT_READY 원천의 원 상태 보존과 읽기 가능한 source만 보호한다는 범위를 대조한다. 새 full receipt/기대 source 조건 변조는 Python/Rust에서 현재 ledger 재조인 없이 NOT_READY이며 실제 API/store/packet/research 생산 fixture를 Rust macro/history route가 읽고 private 입력을 원 archive에 유지한다. typed 입력 캡처/기대 조건은 commit availability·성공 게시·전체 graph/없는 원천 생성 보호·실제 전략/주문·L2/L3/OOS 경제성 증거가 아니다. 입력 미캡처 구 연구를 소급 수정하지 않고 새 판본만 생성한다. 원장 main bytes 검사는 writer 연결의 GC 지연 checkpoint를 진단해 명시 commit/close로 고치며 기대 계약을 완화하지 않는다. 실행 수치·미통과 중간 결과/정리·잔여는 OPS.

- P0 macro 부재/미준비 source-state L1 후속(10-02): 원장 없음과 기존 SQL schema 미준비의 정상 생성/DDL이 모델 호출 중에는 완료되나 게시 때 old pin의409를 확인한다. 실제 atomic cache 쓰기 동안 생성자는 기다리고 끝난 뒤 진행한다. cross-process source ownership과 프로세스 강제 exit 뒤 OS 해제, callback 실패 뒤 macro/company 해제·cache hit old absence 거절 및 읽을 수 없는 원천 SHA 획득 실패의 미준비를 대조한다. 동일 BROKEN 입력 설명에 다른 raw main bytes는 지문/packet 판본/원 archive가 별개다. 상태 기대 조건 v2와 구 v1을 실제 Python 생성 fixture→Rust 소비에서 검산하며 unknown을 OBSERVED로 둔갑시키거나 SHA/size bool 변조를 허용하지 않는다. 협력 작성자 fence이지 임의 OS 교체/비협력 복구·당시 availability·현재 전략/경제성 증거는 아니다. 수치·초기 readonly 예외 회귀/정리·잔여는 OPS.

- P0 DAT-15 같은 수집 판본 L1 후속(10-02): 실제 BLS attachment→원장으로 새 값의 직전 월 결측이 옛0.4로 채워짐, 실제 official/supplemental collector의 forecast 결측이 옛0.2를12:05로 재스탬프함, 새 설문/모델 값에 옛12:00 capture 차용의4 FAIL을 재현했다. 원 수집 묶음 교체 뒤 current0.3/직전 월None/UNKNOWN과 구 cutoff의 원0.2/0.4를 구분한다. nil 기대 묶음의 이전 값/시각 유지+미채택 raw/source/hash, 숫자 없는 해외 일정의 최신 원문·raw SQL 원행/키 불변도 대조한다. 실제 연구 API의 새 packet/연구 두 판본·원 SHA 이력 동일, 구 fold 캐시의 원 bytes 보존/새 v2 정책 연구 및 Python 생산 source fixture→Rust/화면 parser 전달을 검증했다. 화면에 영수증 없는 옛 비교치를 삽입하는 누락도3 PASS/1 FAIL로 재현해 same-receipt 값/기간·결측 사유 소비를 연결했다. 이 범위는 입력·설명 L1이며 국면/기업 수혜 확정·선정/주문·L2/L3/OOS 성과로 승격하지 않는다. 최종/중간 수치·범위·정리는 OPS.

- DAT-15/P0 참고자료 L1 후속(10-02): canonical 등록/교체 중 생성·실제 cache atomic write 동안 등록자 대기·callback 실패 뒤 owner 해제·변경 없는 cache 원 clock/bytes·깨진 원문 보존/모델 호출 전 거절을 검증했다. 실제 API409와 원 SHA 이력/private 제외, 게시 뒤 응답 전 교체 시 이미 저장된 원 cache/archive가 남는 계약을 대조했다. Python 원 source의 탭/CRLF와 typed 입력/manifest 지문 fixture를 Rust 조회·Parquet 원문 이력 소비까지 연결해 손상·미래 capture·부분 영수증·PUBLISHED 위조를 NOT_READY로 구분한다. 생성시각 경계 후속 전 Python 관련6 suites167 PASS72.82s, 응답 전 교체 사례 포함 새 suite9 PASS7.97s; 마지막 생성시각 누락/미래 capture의 Python/Rust 정합 및 API 최종 응답 검산 보완 뒤 연구/참고2 suites48 PASS9.77s; Rust macro7/조회18 PASS, UI2files18 PASS/check0오류0경고, Clippy/Ruff PASS(중첩 실행 합산 금지). 처음 consumer registry 미등록1 FAIL은 새 explanation-only 소비자를 등록해 해소했다. 현재 참고 조회는 과거 cutoff 가용성/전체 retrieval 재현/성공 게시·commit receipt/경제성 증거가 아니며 scope·IO/성능·운영 및 P1/P2 잔여는 DAT/OPS다.

- DAT-15/P0 검색 조건 재생 L1 후속(10-02): 캡처 corpus의 kind 필터 누락·시각 제한 미지원·후편집 오염의 embedding 노출3 FAIL, 전체 FTS 상한의 외부 종목 배제·dense query 중 cache 교체 혼입·embedding 동안 SQLite writer 유지3 FAIL을 재현하고 해소했다. full disposition/제외 canonical 요약 JSON·원 clock/bytes·시간 경계 cache 재생성, 순위/일부 dense 및 index 실패와 모델/index IO 없는 조건/RRF 재생·hash 재계산 뒤 disposition 위조 거절을 검증했다. 나중의 UTC 발행일 가정 오류는 같은 한국 날짜 입력의 옛 제외/새 미제외를 직접 대조했으며 시각·시간대 불명 날짜 범위 정책과 원 날짜 규칙을 구분했다. broad10 suites318 PASS72.13s 뒤 엄격 rank shape의3 suites81 PASS14.56s, 마지막 날짜/실제 guarded 생산자까지3 suites83 PASS13.57s다.318을 마지막 날짜 보완 후 전체 회귀로 쓰거나 중첩 수를 합산하지 않는다. 기존 Starlette/캘린더 deprecations 유지. 실제 두 producer/원 규칙 fixture와 Rust8/HTTP18·UI2files19 및 구/새 날짜·macro 유/무4개 SSR 소비는 OPS에 기록한다. 현재 선언 시각/날짜·canonical capture·RRF 재생은 upstream 정확한 공시/PDF publish/available_at·commit visibility/전 vector 숫자 replay/전체 graph·경제성 증거가 아니다.

- DAT-15/P0 등록 원입력 L1 후속(10-02): native `knowledge_events.v1`에 교체 전/제안/게시 관측을 원 bytes로 보존하는 실제 등록 경로를 검증했다. 탭/CRLF·unknown 선언 시각·관측 cutoff·A→B→A·변경 없는 재등록, missing capability/깨진 원문·archive·atomic write 실패/게시 기록 실패·다른 readback·종류 ID 충돌을 대조한다. 게시 실패 뒤 이전 A hash와 새 A의 실패한 시도를 혼동하지 않고 새 관측으로 확인한다. native는 same-batch 미커밋 preparation·원문/작성자/clock 불일치·반복 key input 위조·미래/역행 관측·foreign partition/고아 publication/중복 header를 거절한다. 첫 구현은 lake registry 미배선으로3 FAIL이었고 registry를 연결했다. 이후 다른 반복 hex ID도 같은 bucket에 들어간다는 fixture 가정1 FAIL을 교정했다(분포를 source identity로 오인하지 않음).
  - 마지막 변경 전7 Python suites206 PASS70.69s; 최종 registration/publication/company research/injection4 suites69 PASS40.89s(기존 Starlette1 warning), native knowledge4/artifact4/manifest13 PASS, stock-analysis/lake/py Clippy-Dwarnings PASS6.34s다. 겹치는 실행 수를 합산하거나206을 최종 모든 변경 후 회귀로 쓰지 않는다. 개발 DLL을 직접 로드한 격리 인수이고 기본 installed core의 두 binding은 미설치다. 8-note 실제 registration 부하의 p50/max 및 저장량은 OPS 부분 측정이며 운영 SLA·과거 upstream availability·전체 corpus historical 선택·경제성의 증거가 아니다.

- DAT-15/P0 등록 사건 연구 연결 L1 후속(10-02): 실제 native 원 판본→cutoff-safe compact batch→연구 receipt v3/basis→archive/API→Rust/UI를 대조했다. 원문 일치/등록 미관측/준비만 확인/현재 bytes 불일치와 선택·제외 전체 corpus를 보존하고 미래 actual 관측을 과거 참고 proof로 빌리지 않는다. 동일 최종 원문 A→B→A의 생성 중/게시 후 응답 경합은409이며 원 cache/archive는 보존한다. corrupt native는 모델 전에 거절하고 전체 지문을 재계산한 future/parent/ID/상태·구 schema 위장·명시 null 날짜 정책도 NOT_READY다. 기존 v1/v2 original fixtures는 유지한다. 새 test callback을 실제 `(model,facts)` 계약과 다르게 쓴1 FAIL·Rust test String/Value 컴파일4 오류는 테스트를 교정했으며 계약을 약화하지 않았다.
  - 최종 Python publication/research/history/link4 suites67 PASS20.96s(Starlette1 warning), native knowledge5 PASS0.19s·Rust macro9 PASS0.05s/HTTP18 PASS3.21s, UI2files20 PASS1.13s·check0오류0경고·actual Svelte SSR4 PASS다. Clippy analysis/lake/py/host libs-Dwarnings PASS31.32s와 지정 Rustfmt/Ruff를 확인했다. 겹치는 이전 회귀를 합산하지 않는다. 실제 LLM·운영 installed core/캐시/새 화면·실기업 조건부 후보·경제성은 이 격리 근거로 인정하지 않는다. source간 추가 회귀·부분 측정·정리는 OPS다.

- DAT-15/P1 사업 구성 원 값 비교 L1 후속(10-02): native trading 의미와 분리한 실제 SEC XML→QName declarations→typed immutable records→같은 기업/해독 계정·차원/단위/보고 경계의 전년 비교→macro company facts→실제 source pin/연구 생성(mock LLM)·원 Parquet/cache 재사용까지 대조했다. 준비/수정 보고 충돌·미확인 source/legacy는 정상0/과거 availability로 만들지 않는다. exact source_inputs 재생과 원 company packet 대조는 산술/QName 위조를 거절한다. 원 계정/다른 차원·통화·YTD/분기를 합산해 수혜/비중/peer/후보를 만들지 않으며 회사 순효과/후보 미평가는 유지한다.
  - 검증: 최초3 suites2 FAIL81 PASS15.35s의 새 테스트 지수 표기/packet keyword 가정은 실제 입력 format/company_facts 계약으로 교정했다. 이후5 suites144 PASS15.48s, 실제 연구 이력 test의 잘못된 kind와 v17로 바뀐 prompt의 옛 고정 assertion을 수정한 뒤5 suites145 PASS16.45s다. 토큰/원장/산술 안전 계약은 완화하지 않았다. 마지막 source regex/type 보완 뒤8 suites285 PASS57.28s(기존 Starlette/캘린더 warnings5); prefix alias/윤년을 추가한 최종 business13 PASS2.85s다. Rust macro10 PASS0.06s는 새 원 입력을 재조인 없이 그대로 전달한 증거이며 새로운 비교 산술의 Rust 독립 검산 증거가 아니다. UI3files33 PASS/check0오류0경고는 QName source guard 포함이고 사업 비교 전용 화면/실제 모델·운영/후보/경제성 인수는 남는다. 전체 host test Clippy 실패·lib 한정 PASS·부분 성능/정리는 OPS에 구분한다.

  - 모델/Rust/화면 후속 인수(10-02): v18 프로젝트 전송의 참조 표/공통 상수를 확장해 원 비교20개·원 기록40개의 수치/단위/기간/ID/hash·원 docs를 대조했고 packet은 전체 원 macro를 그대로 보존한다. 실제 source→native 회사 pin→모의 모델 연구→Rust typed/QName/산술 재생→공개 조회·기존 기업 화면으로 연결한 새 fixture503054B를 옛 원 fixture와 구분한다. 원문 재추출/수신·historical availability/운영 파생/실제 LLM/기업 순효과·후보/가격 조건/경제성은 인수하지 않는다. 최종 실행 수와 회귀 실패 원인·host fixture migration 보완은 OPS에 기록한다.

- DAT-15/P0·P1 재무 기간 L1 후속(10-02): 선택 SEC 원 사실·taxonomy/계정/단위·각 보고 경계와 YTD 차분/제외 predecessor, 현재/직전 동기를 보존한 typed receipt에서 수치/기간/원 지문 변조를 거절한다. 손으로 계산한 OCF65−30=35, 같은 분기 CAPEX5→FCF30, OP32/현금 이자2→대리16과 실제0/누적 EPS·현금/손익 혼합·전년 basis 혼합·산술 범위 초과·원 file 무변경/typed round-trip을 대조했다. compact TTM은 누적 순이익을 3개월로 합산하지 않으며 큰 유한 자산 평균을 Inf→ROA0으로 바꾸지 않는다.
  - 실제 SEC 형상10개→원 분석 native pin/Parquet→v19 모의 연구 게시→기존 score_document→Rust 원입력 metadata/SHA 대조→Svelte 새/구11 HTML을 검증했다. 새 fixture951083B, 사실 시트 최대41593B이며 실제 LLM·운영 파생·가동·경제성/전체 corpus 성능 증거가 아니다. Rust는 원 분석과 보존 receipt/표시 metadata의 일치를 검증하며 원 SEC 응답 진위·수신 시각·정규화/TTM 산술의 독립 재생으로 주장하지 않는다. 기존 v1 fixture는 유지했다. 실행 수/한계/정리는 OPS에 둔다. 기존 L2/L3/OOS와 실제 기업 노출·조건부 후보/가격 조건 인수는 열려 있다.

L1 유니버스 재무 근거 후속(10-02): 실제 Python 정규화/period_row의 SEC11·KR2 synthetic 사례를 SQLite→Rust 적재→v2 Parquet→시장별 실제 compute/종목 응답에서 원 receipt/배제 사유/숫자와 대조했다. 원 v1 manifest와 Parquet bytes 유지, nullable 열의 기존 DB 이행, 재적재 무변경, hash/통화/재무 값 변조 거절, KR 원 누적 차분 재생, 공시일 미확인·미래 제외, 연간 매출/OP 기간 불일치의 NOT_READY/사유를 인수했다. 원 금융 응답 진위·당시 available_at·모든 재무 비율의 기간 독립 검산·실제 가동/전 종목 성능/비용 후 경제성을 대신하지 않는다. 실행 수와 한계는 OPS에 둔다.

L1 지표별 밸류 입력 후속(10-02): actual native compute→v2 Parquet→종목 응답에서 KR 연간 순이익20/분기 자본400/완료 종가10000/주식수1000의 PER500000·PBR25000·BPS0.4와 각각의 원 판본을 대조했다. EUR/UNKNOWN 범위/scaled 1e308×1000 입력은 원 값을 유지하며 보류했다. US는 자본400/시총1000에서 PBR2.5·다른 compact 주식수999를 분모로 표시하지 않음, 같은 자본 행의 주식수10이면 BPS40·PBR2.5, 원 통화 EUR/미확인 또는 cap 통화 미확인은 보류다. exact UTF-8/SHA·identity/가격/결과 mutation 거절과 v1→v2 전 원 manifest/Parquet 바이트 보존을 검증했다. 원천 주식 종류 미보존의 양수 BPS는 기존 typed basis 계약에서 계속 거절한다. 저장/연결의 정확성은 원 금융 응답 진위·과거 시스템 가용성·전 산식 독립 재생·실제 종목 적합성·P2 비용/공유자본/OOS 경제성 증거가 아니다. OPS 실행과 UI19 표시 범위를 분리한다.

L1 SEC 종류/기준일 전달 후속(10-02): 실제 Python SEC parser/book 정규화→sec_status/export 두 사례와 native read-only SQLite→reference v1/v2 upgrade→compute/Parquet/read의 결과를 대조했다. 자본400(2025-06-30)/주식수10(2025-09-30)/완료가100에서 BPS40·PBR2.5, WAVG/COMMON의 서로 다른 원 종류를 유지하며 ValuationSnapshot의 양수 BPS 인수와 exact receipt round-trip을 통과했다. 종류/count 바꿔 표시·없는 BPS의 분모 선언은 거절, 원 기준일2100의 두 경우는 원 입력을 유지하고 보류다. 원 v1 manifest/Parquet bytes·옛 메타데이터 부재·기존 revision 유지와 새 metadata 변경의 restatement/재적재 무변경을 검증했다. valid Parquet 안의 count 치환은 document 오류이며 종목 부재 Ok(None)와 구분한다. native receipt 손상을 표면 UNREADABLE로 표시하고 유효한 deep 자료를 보존하는 검증은 OPS에 둔다. 이 사례는 실제 provider 접근/전체 CompanyAnalysis pin·당시 가용성/실제 기업 후보·P2 경제성 인수가 아니다.

### 3. L2 — 주문·관리·비용까지 — MEA-10·11 / S4

L1 Piotroski 계정기간 후속(10-02): 실제 Python SEC parser/normalizer→원 period writer/SQLite→Rust Parquet compute/read를 11합성 사례로 대조했다. 정상9/9, CFO·NI의 연간 시작일 충돌은 해당 비교만 제외해8/8, NI·전년 NI/총이익·매출의 경계 충돌은 관련 항목만 보류한다. CFO 실제0은 coverage9/점수7이며 미관측0점이 아니다. 연간 CFO에 3개월 금액을 넣지 않는 생산자와 기존 연간 OP proxy 표시를 구분한다. 과거 receipt 부재·한쪽 부재/UNKNOWN 범위·NaN/Inf CFO·무한 회전율·음수 Date32·위조 coverage/사유/원 판본·v2→v3 bytes 유지와 typed 전체 CompanyAnalysis의 양쪽 원 기간 binding을 검증했다. 원 선택/정규화/연결 검증이며 balance instant·전체 산식 독립 재생/SEC 진위·역사적 가용성·후보 조건·경제성·실운영 증거는 아니다. 실행 수·플랫폼 제한은 OPS다.


L1 원 후보 관찰 조건 후속(10-03, DAT-15): 실제 시나리오 생산자/표면 export/typed 원 분석·연구 패킷을 합성 입력에서 연결했다. 서로 다른 후보·중복·봉/PIT/가격 불일치·미확인/미래/순서 충돌·옛 input 미보존은 보류하며 정상100→110 거리+10%와 모든 원 조건·만료·생산자 거절을 유지한다. 원 inputs와 행/가설 SHA·dispositions를 보존해 Python cache와 Rust가 거리·분모·출처를 다시 대조하고 외곽 지문만 재서명한 잘못된 거리도 거절한다. prompt에는 원 source SHA/path를 보내며 full packet/archive를 바꾸지 않는다. 관찰 셋업은 후보 선정·현재 진입 가능·매크로 수혜 판정이 아니다. 운영 데이터 진위/과거 가용성·전 유니버스 후보 대조·비용/공유자본/OOS 효과와 경제성은 미입증이다. 실행 증거/플랫폼 범위는 OPS다.

- discovery→candidate→scenario→entry→capital→fill→PM→exit→closed lot을 같은 Rust 의미론으로 실행한다. random entry control·entry ablation·PM variant 및 기존 정본 대조군 3종을 해당 계약에 맞춰 연결한다. trigger hit만으로 전략 통과 판정하지 않는다.
- 기존 FillModel Ideal/Realistic/Stressed를 그대로 활용. REALISTIC을 headline, IDEAL은 낙관 상한/진단이며 승격 증거 불가. latency/book/queue/partial/fees/tax/slippage/gap/미체결/미관측 precision을 모델 버전으로 고정한다. 데이터가 없으면 정확한 fill을 만들어내지 않는다.
- 동일 봉 stop/target 동시 도달, 상폐/거래정지/데이터 끝을 ambiguous/censored로 표시. 시장별 비용/호가/주문 semantics 차이는 LIVE-12와 연결한다. US MARKET sell의 실제 marketable LIMIT payload와 Shadow MARKET 체결 차이도 gap/미체결 fixture로 검증한다.
- 인수: 손으로 계산한 partial·fee·tax·stop gap·no-fill 기대 회계; entry frozen planned R 분모·realized/mark-to-market 구분; 같은 tape 2회 intent/terminal-accounting hash 동일. 비용 stress로 우위가 사라지면 전략의 한계로 보고하며 비용 모델을 낮춰 통과시키지 않는다.

### 4. L3 — 공유자본과 실제 기회 경쟁 — MEA-14·15 / STR-1·2

- 같은 시장 계좌/NAV/외부 flow/현금/예약/lot/pending을 전략들이 공유하고 deterministic allocator로 경쟁한다. 개별 전략 equity curve의 단순 합산 금지. KR/US 계좌는 독립이며 화폐 수익을 환율 근거 없이 합산하지 않는다.
- 보고: filled/rejected/no-fill·기회 경쟁·turnover·시간별 capital utilization·gross/net exposure·sector/theme/factor/issuer/event-risk·pending 포함·net R/equity/MDD/tail/effective bets. concentration/heat는 기존 표시 규칙을 유지한다.
- 인수: 동시 request 입력 순서/worker 실행 순열 변화에도 동일 배정 hash, 예약/partial/UNKNOWN에서 보존식 통과, 한 전략 제거 시 다른 전략의 기회/자본 결과 변화 설명. 경고선을 새 blocking cap으로 바꾸지 않는다.

### 5. No-trade와 전략 진단 — MEA-11·14

- 근거: `composition/scan.rs`의 no-trade dedup은 candidate+why-not code 중심이라 같은 ENTRY_NOT_TRIGGERED 안의 다른 guard 상태 변화를 합칠 수 있다. raw 틱마다 영속화하는 대신 condition bitset/단위·기준 거리/최초·최종·누적 지속/입력 quality의 bounded episode 집계를 설계한다.
- output: 데이터 미준비/조건 미충족/무효화/자본 거부/체결 불가를 stage별 분리. 후보 수→scenario→ARM→TRIGGER→intent→fill의 분모/기간/시장 날짜를 고정하고 정확히 어느 조건에서 정체되는지 조회한다.
- 현재 정본 no-trade 반사실은 10거래일·touch entry·동일 봉 entry/stop은 stop-first·미진입 0R·gross pre-fee다. 이 값을 비용 포함 실제 전략 수익과 같은 headline에 섞지 않는다. realistic shadow counterfactual을 추가하면 별 label/fill/cost version으로 trial 등록한다.
- 인수: 같은 why-not 안 guard 교체/threshold 근접/quality 악화가 episode/집계에 반영; 무의미한 같은 상태 반복은 bounded; 결손 구간 라벨 pending/censored; 미발화 기회 분석과 실제 lot 성과를 구분.

### 6. 선택 편향·홀드아웃·승격 — MEA-15

- DEV/VALIDATION/FINAL_UNTOUCHED를 고정하고 feature/label availability에 따라 purge/embargo. 겹친 horizon·동일 symbol/sector·반복 버전의 effective n과 raw n을 분리한다. 사후 성공 slice 선택은 새 탐색이다.
- 기존 DSR/effective-N/CI/PBO 입력 검증 커널을 활용한다. PBO/CSCV는 전체 configuration×fold 성과 행렬이 필요한 별 하네스 작업이며 닫힌 거래 목록만으로 계산했다고 표시하지 않는다. 탐색 후보·탈락·실패 sibling과 상관된 variant까지 기록한다. DSR 분산/Sharpe 관측 주기·단위·baseline은 명시한다.
- holdout 개봉은 기존 append-only 원장에 actor/버전/목적/result ref/횟수를 기록. 결과 확인 후 feature/PM/cost/전략 변경은 해당 구간 untouched 자격을 상실한다. 표본이 부족하면 새 기간을 기다리거나 낮은 authority로 유지하며 같은 기간을 다시 OOS로 부르지 않는다.
- 승격은 STRATEGY §11 기존 Tier 수치/표본/cohort/realistic/stressed/evidence 조건을 그대로 소비. 플랫폼 correctness PASS와 전략 수익성 PASS를 구분한다. champion/challenger 같은 기간 비교 후에도 기존 open position pin은 유지; rollback은 사전 규칙/버전/무효 증거 범위로 기록한다.
- 인수: 탈락 trial 제거·holdout 사후 budget 증가·비용/PM 교체 뒤 untouched 재사용·Ideal 결과 승격·표본 중복 증가가 거부됨. PBO matrix가 없으면 NOT_RUN/INSUFFICIENT이며 임의 PBO=0 금지.

### 7. Capsule·복원·성과 보고 — MEA-15 / OPS-16·19

- capsule = ReleaseBundle/완전 config/module graph/데이터 핀·restore checksum/PIT universe/calendar/corporate action/label/fill/cost/RNG/tape/terminal accounting hashes. 실행 명령은 broker write 없는 isolated replay만 생성한다.
- lake retention은 기존 pin/restore guard와 연결하고 복구 검증 전 연구 입력을 삭제하지 않는다. 최초 baseline·최초 module challenger·실제 실패/recovery 사례를 capsule로 재현해 경로를 검증한 뒤 정기 복원으로 넘어간다.
- 보고는 baseline/challenger 변화 축, 비용 후 성과와 CI/tail/coverage/effective n, 체결·자본·관리 귀인, 실패 sibling/holdout 상태, 적용 중 package와 열린 lot pin을 함께 보여 준다. 실제 거래 0이면 경제성은 미입증으로 표시한다.
- 인수: 한 capsule에서 같은 mode의 intent/회계 hash 복원, 빠진 generation/checksum/모델 버전은 명시 거부, 사용한 최신 artifact와 evidence 연결. UI summary 행 존재만으로 재현 인수 통과로 집계하지 않는다.
- 단계 1 연구 수직(`stock-research`, 10-08): capsule 하나 = (causal, accounting) hash 한 쌍이라 trial 하나 = 봉인된 run 하나다. 사전등록 계좌의 run은 spec 창 끝까지 봉인을 미루고, 창이 끝날 때 보유 중이면 봉인할 수 없어 attempt를 FAILED `WINDOW_ENDED_HOLDING`으로 남긴다(삭제·제외 금지). **단계 2 과제**: 보유 중 창 종료를 버리면 제때 청산된 거래 쪽으로 결과가 편향되므로, spec에 선언한 신규 진입 금지 drain 꼬리(평탄해질 때까지 또는 상한까지 창 연장) 또는 선언된 가격 규칙으로 평가하는 mark-to-market 봉인 중 하나를 설계한다. holdout_id 거절·L2/L3 arm도 단계 2다. 단계 1 trial pin은 재생 feed(REPLAY 전용, TAIL 거절)와 S1 이력뿐이고, D1 backfill·호가·공시/VI 이벤트·features·acc_inputs·analysis·regime basis는 manifest의 `unpinned_inputs` 스냅샷(창 날짜의 partition CURRENT 세대·입력 파일 sha256)으로만 대조한다. 복원 때 움직였으면 `INPUTS_MOVED`로 partition을 지명해 거절한다. **단계 2 pin 순서**: ① D1 먼저(warmup 252·구조·ADV를 결정하고 US 확정 재수집·기업행위 view로 가장 자주 움직인다). ② 10-08부터 수집기 gc가 pin 없는 superseded 호가·S1 세대를 지우므로, 미고정 입력은 보호받지 못해 복원이 불가능해질 수 있다. 보호는 trial_lake_pin을 통한 pin뿐이며, 그 전까지 `INPUTS_MOVED`는 수거된 partition을 "collected"로 지명한다.

### 첫 비교 결과의 전달 계약

기존 MEA-10·11·12·14·15/S4의 결과물 상세다. S8의 실험 제출·호환성·상태 준비 프로토콜에서 실행된 trial을 대상으로 한다. 아래 표는 결과 schema/read model에 반영할 의미이며 현재 모두 조회 가능한 필드라는 뜻이 아니다. 수익성 합격 수치를 새로 만들지 않고 STRATEGY §11의 표본·승격 기준을 소비한다.

**대표님에게 전달하는 비교표의 열**은 `항목 / baseline / challenger / 차이 / 비교 분모·coverage / 입력·판본 근거 / 판정`으로 고정한다. 계좌별 통화를 유지하고 Realistic headline과 Stressed tail, ReplayMode를 명시한다. 결과를 본 뒤 유리한 metric을 primary로 교체하지 않는다.

| 비교 영역 | 반드시 포함할 관측 | 해석 조건 |
|---|---|---|
| 입력과 표본 | universe/기간/market-local session, warmup, required coverage, 결손 시간, raw/effective n | challenger만 준비된 구간을 골라 baseline 전체 기간과 비교하지 않는다. 공통 평가 구간과 각 모듈의 전체 가용 구간을 함께 보고, 제외 사유와 비용을 보존한다 |
| 발견과 진입 | detector별 발견·중복, scenario/ARM/TRIGGER/intent/fill 수, stage별 탈락과 guard 거리 | candidate·trade·종목·세션은 서로 다른 분모다. 같은 why-not에서도 조건 상태 차이를 episode로 조회한다. 거래 수 증가를 곧바로 성과 개선으로 보지 않는다 |
| 구조와 레벨 | TF·anchor·confirmation, breakout/fail/retest 판정, stop 거리, invalidation, 가용 시각 | 도달/bounce 라벨의 horizon과 ambiguous/censored를 명시한다. 더 먼 stop으로 성공률만 높인 결과는 수량·R·자본 점유 변화와 함께 비교한다 |
| 체결과 비용 | no-fill/partial, latency/queue 모델, spread/slippage/fee/tax, entry gap, stop gap, 체결 precision | 데이터 해상도 밖의 fill을 정확한 사실로 만들지 않는다. 같은 fill/cost 모델을 고정하고 gross와 net을 분리한다 |
| 자본과 포트폴리오 | requested/granted/denied, 예약·pending, capital utilization, competing opportunity, 계좌별 exposure | cash가 묶여 놓친 기회까지 L3에 반영한다. 개별 전략 합산 성과와 공유자본 실행 성과를 구분한다. 관측 경고를 새 차단선으로 바꾸지 않는다 |
| PM와 청산 | initial/remaining qty, SL/TP/trail/time 사유, MFE/MAE와 capture, holding, 보호 의도/미체결 | 동일 entry와 초기 lot을 고정한 PM 비교를 먼저 보고한다. TP의 초기/remaining 분모와 entry-fixed/dynamic ATR, 가격/net BE를 명시한다 |
| 결과와 불확실성 | net R·실현/평가손익·낙폭·tail·turnover, CI, 상위 거래 기여율, market/regime/time/liquidity slice | raw n과 effective n을 구분한다. 드문 slice나 소수 거래가 우위를 만든 경우 이를 숨기지 않고 표본 부족을 판정한다. 사후 slice 탐색은 추가 trial lineage다 |
| 재현과 선택 이력 | semantic diff, 최초 decision divergence, 실패 sibling, holdout 상태, capsule/intent/accounting hash | 교체·재현 인수와 경제성 판정은 각각 출력한다. 결과 불리·0거래·중단 attempt도 비교 목록에 남긴다 |

**서로 다른 비교 질문을 한 숫자로 합치지 않는다**:

1. **지표 비교**: 공통 당시 입력에서 값·정보량·coverage를 비교하고, 별 L2에서 실제 entry/PM의 의사결정 효과를 측정한다. 지표 상관이나 라벨 적중만으로 비용 후 전략 우위를 주장하지 않는다.
2. **진입 비교**: 같은 candidate/scenario 기회 집합을 기준으로 양쪽 진입, baseline만 진입, challenger만 진입, 둘 다 미진입을 나눈다. 공통 체결 거래의 조건부 결과와 전체 기회의 순결과를 모두 보고한다. 미진입을 임의 수익/손실로 채우지 않고 기존 counterfactual label과 실제 회계를 구분한다.
3. **PM 비교**: 먼저 동일 entry·initial quantity·entry fill을 고정해 exit 차이를 측정한다. 이후 entry/size/자본을 다시 실행한 별 L2/L3에서 holding 변화가 다음 기회·현금·동시 포지션에 미친 영향을 측정한다. 두 연구의 분모와 hash를 별도로 둔다.
4. **미시/거시 비교**: context-only 관측→해당 축 제거/추가 L1 ablation→정책 권위가 명시된 L2→공유자본 L3 순서다. 입력 quality·발표 시각·정정·국면 coverage부터 확인한다. LLM 설명의 설득력을 selection/entry/size의 경제성 증거로 쓰지 않는다.

**민감도와 조합 실험의 진행 방식**:

- 최초 baseline과 단일 challenger로 계산·배선·재현을 통과한 뒤 기존 parameter registry의 허용 범위에서 local sensitivity를 사전등록한다. 선택한 최적 한 점 외 이웃 설정의 성과·발화·holding·coverage를 함께 표시한다. 결과를 보고 늘린 탐색은 별 sibling이며 탐색 횟수에 포함한다.
- 임계·창 길이·TF가 변해 warmup/가용 표본이 바뀌면 공통 구간의 paired 비교와 전체 운영 구간 결과를 분리한다. 동일 seed만으로 다른 모델/stream partition 결과가 같은 실험이라고 판단하지 않는다.
- 단일 축 결과로 interaction 가설이 생긴 경우 baseline, A만, B만, A+B를 같은 입력·평가 계약으로 비교한다. 양 축이 개선됐다는 이유만으로 조합도 개선됐다고 추정하지 않는다. 지표/정책 수가 늘 때 상관·중복 증거와 비용·turnover·자본 효과를 함께 본다.
- configuration×fold 행렬이 준비된 경우에만 기존 PBO/CSCV 경로를 평가한다. 데이터 결손으로 실패한 variant를 조용히 제거하지 않는다. 행렬·fold·비교 가능성이 충족되지 않으면 이유를 기록하고 해당 통계는 NOT_RUN/INSUFFICIENT다.
- 최종 결과는 **correctness / 재현 / 표본 충분성 / 비용 후 경제성 / holdout·승격 자격**을 각각 판정한다. 충분한 증거가 없는 challenger는 유지·기각·추가 연구 중 근거 있는 상태로 남기며, 자동으로 champion을 교체하지 않는다.

최초 전달물은 S8의 Feature RVOL·Entry retest·PM 구조 trail 세 비교에 이 형식을 적용한다. profile volume·확정 구조 등 입력이 준비되지 않은 비교는 결손 보고와 선행 작업까지 전달하고, 실행하지 않은 결과를 수익 그래프로 채우지 않는다.
