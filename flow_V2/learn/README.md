# learn 계층 — 측정·귀인·환류 엔진 사전 (학습 폐회로 한눈에 보기)

> **이 파일 = "학습층의 각 부품이 어떤 원리로 측정·귀인·환류하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> learn 은 **① 실행 원장 sink(청산·측정 기록) ② 청산 귀속(net-R cohort) ③ 측정 substrate(factor/shadow/replay/threshold)
> ④ 놓친-후보 추적 + forward edge 검정(CMH·FDR) ⑤ prior 조정 환류(evidence-only·owner 검토)** 를 담당한다 —
> 어떤 파일도 order_loop 를 실시간으로 흔들지 않는다(전부 offline/batch·trade-inert·byte-identity). 코드에 흩어진
> docstring·연구 근거를 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 측정 모듈/코호트를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../07_S5_manage_learn/result.md(센서·fill SSOT·큐 원장·prior-write hard gate).

**규모(실측 2026-07-12): `trade/learn/` 하위 Python 파일 총 38개 · 패키지 4개**(root 3 · exit_attribution 6 ·
measurement 11 · reject_tracker 18). `__init__.py` 4개는 패키지 마커(exit_attribution·reject_tracker 는 그룹 설명
docstring 보유). 측정 규율 SSOT(shrinkage·CMH·prior-write gate)는 상위 레이어 비의존 `trade/shared/quant/` 에 있고
learn 이 **위임 소비**한다(정의 이원화 금지 — §5).

## 0. 학습 폐회로 (진입/청산 → 측정 → 귀인 → forward edge → prior 조정 → 랭킹 환류)

```
┌──────────────────────── trade/learn (학습 폐회로 · 흐름 6 — 전부 trade-inert) ────────────────────────┐
│                                                                                                       │
│  [진입/청산 실행]            journal_writer(sink)            [측정 기록 원장 · 스캔측]                    │
│  order_loop 4-phase ──emit──▶ trade_events.jsonl   ◀── factor_snapshot / first5m_volume /              │
│  (무접촉·byte-identity)       (append-only·멱등·D4 파티션)      observation_history / event_logs(MissedWinner) │
│                                      │                                                                 │
│                                      ▼  (offline/batch — order_loop 무접촉·순수 페어링)                 │
│  closed_trade_builder ──▶ ClosedTrade[] ──▶ build_cohort_stats(flat shrinkage) ──▶ setup별 net-R      │
│  (멱등·OPEN 제외·honest-skip)   exit_attribution/cohort_report · measurement/calibration_report         │
│                                      │                                                                 │
│   reject_tracker(놓친 후보) ─────────┤  forward verdict(look-ahead 게이트) · universe baseline(분모)     │
│   verdict_runner → tag_verdict →     │  → day-stratified CMH edge table(sector/flow) · BHY-FDR          │
│   tag_edge_report · breadth(between-day) · improvement_loop(DSR/PBO 가설루프)                            │
│                                      ▼                                                                 │
│  prior_write_gate (n≥50 ∧ disjoint≥2 ∧ top<30%) ──▶ [owner 검토] ──▶ 레지스트리 prior 직접 수정          │
│  (trade/shared/quant · 유일 승격 관문)              (calibration_report = evidence-only·자동 flip 금지)   │
└──────────────────────────────────────┼─────────────────────────────────────────────────────────────────┘
                                       ▼
                        flow/04 랭킹 prior 환류 (원칙 G: 이론 prior 채움 → shadow 측정 → owner 보정)
```

- **경계**: learn 은 실행하지 않는다. 배선점은 딱 둘 — ①`journal_writer`/측정 sink 가 order_loop·orchestrator 에서
  **fail-soft 로 주입**(emit 실패가 tick/후보생산을 죽이지 않음) ②나머지 전부는 원장(`trade_events.jsonl`·reject jsonl·
  candidate.v1)을 **읽어 리포트만** 낸다(offline/batch·EOD launchd). family_scores 는 비운 채 두고, 승격은
  `prior_write_gate` + owner 검토를 통과한 값만(§5).
- **prior-first 시대 정합(2026-07-02 measure-first 폐기)**: measure-first("측정 전 가중 금지")는 폐기됐으나 learn 층은
  **소멸이 아니라 역할 전환** — 이론 prior 로 채운 값을 shadow 성과로 **보정(calibrate)** 하는 측정 입력이 됐다.
  `calibration_report` 는 판정 라벨(HOLD/REVIEW)만 내고 자동으로 가중을 뒤집지 않으며, auto-flip 은
  `prior_write_gate` 3조건 AND 로 차단된다([feedback-kill-measure-first-20260702] · [feedback-measure-first-sector-edge]).

---

## 1. root — 워치리스트 thesis 저널 (3파일) — [../../trade/learn/](../../trade/learn/)

> 여러 날에 걸친 "성장주 thesis"를 후보 스캔 사이에도 잃지 않게 durable 로 잇는 층(W1/W2). V3 후보는 매 스캔
> 덮어쓰는 stateless 일별 파일이라, 이 저널이 first_seen/days_tracked/maturation state 를 축적한다.
> **scanner-private·trade-inert**: READY 는 라벨이지 매수 신호가 아니며 랭킹/진입에 무영향(forward edge 증명 전).

| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **thesis_store** (W1) | 종목별 thesis 를 여러 날에 걸쳐 durable 저장(first_seen·days_tracked·score history·maturation state) — `days_tracked` 는 `seen_trading_dates` 집합에서 **파생**(재스캔·lost-update 멱등) | 멀티데이 워치리스트 설계 §4·퀀트 MAJOR-5(멱등)·family_scores 비움(원칙 G) | [thesis_store.py:229](../../trade/learn/thesis_store.py) |
| **thesis_tracker** (W2) | "어제 thesis 맵 + 오늘 ranked 후보" → 갱신 맵 순수 전이(WATCHING→READY→RETIRED·trading_date dedup·bounded prune·결정론 thesis_text) — write_candidate_file **이후** 호출(후보 파일이 SSOT) | 퀀트 MAJOR-5(재스캔 멱등)·MAJOR-6(look-ahead-safe: 오늘 필드+직전 맵만) | [thesis_tracker.py:202](../../trade/learn/thesis_tracker.py) |
| learn/__init__ | 패키지 마커(1줄 docstring — "청산 귀속·성과 학습 폐회로, 흐름 6") | 2026 그룹화 | [__init__.py:1](../../trade/learn/__init__.py) |

*(thesis 는 측정 저널 — 다음 §2/§3 의 net-R 측정과 역할 분리: thesis_store 는 "무엇을 관측했나"의 durable 상태,
cohort/verdict 는 "그 관측이 돈을 벌었나"의 forward 검정. thesis 자체의 forward edge 측정은 §3 `thesis_cohort`.)*

---

## 2. exit_attribution — 청산 귀속·net-R 코호트 (6파일) — [../../trade/learn/exit_attribution/](../../trade/learn/exit_attribution/)

> 학습루프 마지막 고리. order_loop 이 흘린 `TradeEvent` 원장(sink)을 읽어 1 logical trade = 1 ClosedTrade 로
> 페어링하고, setup_archetype 별 기대 net-R 을 집계한다. 순수 절반(빌더/리포트)은 I/O 무접촉·결정론·단위테스트 가능,
> I/O 절반(writer/reader)은 `atomic_json`·`read_jsonl` 재사용(신규 I/O 미발명·원칙 D).

| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **journal_writer** | order_loop fill/manage/exit 경로가 `TradeEvent` 를 `trade_events.jsonl` 로 흘리는 append-only sink — 2층 멱등(세션내 first-wins·read 시 event_id dedup). I/O 오류는 정직 raise, tick 보호는 **호출부**가 try/except | flow/10 §5·§7(writer 책임 경계)·`event_logs.EventLogWriter` 패턴 + `append_jsonl` 재사용 | [journal_writer.py:39](../../trade/learn/exit_attribution/journal_writer.py) |
| **closed_trade_builder** | `trade_events.jsonl` → ClosedTrade[] 조립(순수·멱등·offline). ENTRY_SNAPSHOT/FILL/TRADE_CLOSED 페어링·correction_of superseded·미청산=status OPEN 보존(cohort 가 alpha_eligible 로 제외)·ENTRY 없는 trade honest-skip(per-trade 격리·날조 금지) | research §5.1(멱등)·§7-2(OPEN 라벨 round-trip 오염 차단) | [closed_trade_builder.py:41](../../trade/learn/exit_attribution/closed_trade_builder.py) |
| **cohort_report** | ClosedTrade[] → setup_archetype 별 net-R 코호트 스냅샷(순수 절반=TradeEvent[]→dict·I/O 절반=`read_jsonl` 재사용). prior 로 채운 수치를 shadow 로 보정하는 표준 입력 | flow/10 D3·**D3-flat**(owner 2026-06-29 — 계층 shrinkage 는 D1 taxonomy·표본 누적 후) | [cohort_report.py:85](../../trade/learn/exit_attribution/cohort_report.py) |
| **exit_reason_map** | `position_manager.manage` 실 reason 문자열(verbatim grep) → ExitReason/tier taxonomy 순수 매핑 — "청산 주문을 만든 원인"을 기록(가격 모양 아님). stop_hit 은 `current_stop==initial_stop` 여부로 PROTECTIVE/TRAILING 분기(추가 데이터 0) | research §1·position_manager.py 실 reason 8종(2026-06-26 grep) | [exit_reason_map.py:53](../../trade/learn/exit_attribution/exit_reason_map.py) |
| **retention** | 날짜파티션 retention planner(순수·결정론). trade_events 는 **삭제 금지**(감사필수·delete_after_days=None)·90일 후 gzip 압축만(가역)·활성 파티션 2중 가드(파일명 date·mtime date)·legacy 미접촉·멱등 | flow D4-S3·cohort §39(.gz raw-only reader 미포함) | [retention.py:154](../../trade/learn/exit_attribution/retention.py) |
| exit_attribution/__init__ | 그룹 역할 docstring(순수 레이어 3함수 + order_loop 무접촉 계약·스키마 컨테이너=`trade.shared.contracts.trade_journal`) | flow/10 exit_attribution | [__init__.py:1](../../trade/learn/exit_attribution/__init__.py) |

---

## 3. measurement — 측정 substrate·리포트 (11파일) — [../../trade/learn/measurement/](../../trade/learn/measurement/)

> 스캔·shadow·replay 에서 측정 데이터를 만들어 forward return 과 join 가능케 하는 토대. 대부분 **trade-inert**
> (랭킹/write/reject 무영향·가산·측정 전용). sink 류(factor/first5m)는 orchestrator 가 fail-soft 로 주입,
> 리포트 류(calibration/shadow_summary)는 원장을 읽어 evidence 만 낸다.

| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **factor_snapshot** | full ranked(accepted + quota-cut) 후보의 per-factor 측정값 캡처 — candidate.v1 과 별개 scanner-private 채널. reject snapshot 은 quota-cut 만 담아 accepted per-factor IC 측정 불가였던 것 해소. S1부터 `SpecialistVote.raw_factors` 병합 | flow/04 day/swing S0·설계 §2·Codex 검수(full-ranked IC 갭) | [factor_snapshot.py:20](../../trade/learn/measurement/factor_snapshot.py) |
| **first5m_volume** | 09:06 인트라데이 스캔이 intraday-eligible 심볼당 1줄을 `first5m_volume-<date>.jsonl` 로 append(writer-only) — 미래 v2 RVOL(첫5분 14일 warm-up)의 substrate. sink 패턴=factor_snapshot 동형·fail-soft | S01-Q3·trade-inert(원칙 G) | [first5m_volume.py:24](../../trade/learn/measurement/first5m_volume.py) |
| **observation_history** | per (trading_date, symbol) "그날 왜 진입 못했나" 누적(최종 decision·차단 사유+running count·READY_ENTER 도달 여부·관측 가격범위). 순수 update + atomic per-day JSON store(재시작=disk resume) | DASH-4·owner "왜 못했는지 데이터가 쌓이고"·`WatchlistView` 재사용(단일 소스) | [observation_history.py:111](../../trade/learn/measurement/observation_history.py) |
| **event_logs** | MissedWinner 계약(진입 안 된 후보 = 결정거절/armed·queued 후 미트리거) + Gen1 audit-log 파일명 상수. Gen1 EventLogWriter 는 D6 제거(live-dead), 상수는 dashboard reader 가 legacy 파일 정규명으로 참조 유지 | Phase 4 over-blocking 피드백 루프·D6 retire | [event_logs.py:49](../../trade/learn/measurement/event_logs.py) |
| **shadow_trade_summary** | shadow(counterfactual) 실매매 성과 요약 SSOT — `/pnl`(D2)·일일 digest(D5)가 같은 로더·집계 소비. gross 전용(비용 D2 미배선→net/R=None·`net_available=False` 명시)·관용 로드(honest-skip·표시 전용) | R7-D2/D5·dashboard `ShadowPerfReader` 재사용(단일 소스·날조 금지) | [shadow_trade_summary.py:101](../../trade/learn/measurement/shadow_trade_summary.py) |
| **thesis_cohort** | 멀티데이 워치리스트 thesis(§1 W1/W2)가 forward edge 를 예측하는가 측정(순수 코어) — ThesisRecords + 주입 forward session → per-thesis outcome + feature-bucket lift. family 비움(PromotionRecord=calibration evidence only) | 설계 §4(중심 원칙-G 가설)·MAJOR-6 look-ahead(measure_from 이후 세션만)·net-of-cost/FDR 재사용 | [thesis_cohort.py:211](../../trade/learn/measurement/thesis_cohort.py) |
| **calibration_report** | 주간 전략 net-R + §9.7 shape 진단(순수·trade-inert) — **evidence-only**: HOLD/REVIEW 판정 라벨만, 자동 조정값 미생성(prior 갱신=owner 가 레지스트리 직접 수정). 재라벨 필터(2026-07-05 이전 복수-playbook 오라벨 표본 분리·혼합 집계 금지) | flow/11 ④·R4 학습 폐회로(system_flow_map §4-A4)·D3 동형 구조·F2 파생 | [calibration_report.py:193](../../trade/learn/measurement/calibration_report.py) |
| **dynamic_threshold** | generic rolling-percentile 임계(one algorithm·per-metric params) — 고정 절대 임계는 regime-blind, 최근 window percentile 은 regime 과 함께 이동. floor/ceiling 절대 clamp(예: RVOL floor 1.2 로 사장 regime 에서도 최소 상대거래량 강제) | memory feedback-adaptive-thresholds·RiskScoreTracker 일반화·Q2(파라미터 미통일) | [dynamic_threshold.py:45](../../trade/learn/measurement/dynamic_threshold.py) |
| **historical_replay** | 과거 거래일에 LIVE 스캐너 펀넬을 as-of 재생(AB-0001·T3 backtest substrate) — 측정엔진(DSR/PBO/purged-CPCV/rank-IC)이 지금 유의미하도록 관측 T 확보. **NO LOOK-AHEAD 2중 배리어**(as-of 재사용 `KrxBarProvider` premarket now_fn + 독립 재확인) | V2_1 HistoricalMarketDataProvider 패턴·PRIME DIRECTIVE 원칙 A/G | [historical_replay.py:143](../../trade/learn/measurement/historical_replay.py) |
| **reject_rollup** | reject `KR_<date>.jsonl` → 컬럼나 parquet 누적 집계(verdict/edge 쿼리 효율 + 180d raw drop 前 이력 보존)·dedup(scan_id,symbol,reject_time). **graceful-optional**: pyarrow 미설치 시 skip(gzip retention 은 유지) | flow D4 후속·owner 2026-06-29(gzip dep-free vs parquet pyarrow-optional) | [reject_rollup.py:92](../../trade/learn/measurement/reject_rollup.py) |
| measurement/__init__ | 패키지 마커(1줄 docstring — verdict·cohort·edge·promotion / 11_measurement_promotion) | 2026 그룹화 | [__init__.py:1](../../trade/learn/measurement/__init__.py) |

---

## 4. reject_tracker — 놓친-후보 추적·forward edge 검정 (18파일) — [../../trade/learn/measurement/reject_tracker/](../../trade/learn/measurement/reject_tracker/)

> "스캐너가 잡을 수 있었던 종목을 버렸나(over-filter)"를 reject_time **이후** forward 가격으로 측정하고, accepted
> 후보의 각 태그가 forward edge 를 실제로 갖는지 **day-clustering 을 제거한 CMH 검정**으로 판정한다. 전 모듈
> trade-inert·family 비움 — 검정 통과분만 `prior_write_gate`(§5) 후 승격.

### 4-1. reject 측정 코어 (좌표계·모델·기록·판정)
| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **models** | 2층 분리 데이터 모델 — RejectRecord(reject 시점 gate chain·baseline·context, 미래값 없음) / RejectVerdict(forward window 경과 후). 단일 reject_reason 금지: 차단 이후 게이트 NOT_EVALUATED(short-circuit 정직)·size-aware `round_trip_for` 왕복비용 | Phase 1-B P0·recoverable 분석 계약 | [models.py:165](../../trade/learn/measurement/reject_tracker/models.py) |
| **recorder** | 펀넬 통과 중 게이트 결과 누적 → reject 시 RejectRecord 빌더(손조립 순서·BLOCK 불변식 실수 차단). short-circuit(첫 BLOCK 정지·이후 NOT_EVALUATED)·순수(시계 주입 없음) | Phase 1-B P0 step 4·evaluate-all 은 P4 정책 후 확장(과설계 회피) | [recorder.py:24](../../trade/learn/measurement/reject_tracker/recorder.py) |
| **baseline** | universe 기저율 샘플러 — rejected MISSED율은 분모 없이 무의미. accept/reject 무관 동일 hit 정의(forward upside ≥ 임계)로 universe 기회율 + accepted HIT율 동반 산출(순수·forward 주입) | Phase 1-B P0 step 6 | [baseline.py:45](../../trade/learn/measurement/reject_tracker/baseline.py) |
| **forward** | reject_time **이후** window max 계산 — 모듈 존재 이유가 look-ahead 차단(09:30 reject 인데 09:05 High 섞으면 오집계). 순수·MinuteBar 덕타이핑(bar 주입) | Phase 1-B P0·look-ahead 차단 | [forward.py:36](../../trade/learn/measurement/reject_tracker/forward.py) |
| **verdict** | forward window/eod → Verdict 순수 판정(임계=VerdictParams 주입·매직넘버 금지). verdict_source 우선순위 minute>eod>UNKNOWN·"기회는 한 번이면 충분"(어느 window 든 missed 임계 도달=MISSED) | Phase 1-B P0 | [verdict.py:53](../../trade/learn/measurement/reject_tracker/verdict.py) |
| **loader** | reject jsonl 로더 — 오염 cohort **fail-closed** 가드(git_sha·selection_policy 불일치·unknown provenance 제외). 같은 코드버전·같은 랭킹정책 cohort 만 비교(정책 변경 전후 혼합=오염)·dedup (scan_id,symbol) first-wins | Track2 forward verdict 입구·append_jsonl lock-free 중복 방어 | [loader.py:55](../../trade/learn/measurement/reject_tracker/loader.py) |
| **report** | P0 over-filter 리포트 — rejected MISSED율 vs universe 기회율 vs accepted HIT율(분모)·blocked_gate별 분해·게이트 완화 시 회수 추정(상한·downstream 미평가율 동시 노출) | Phase 1-B P0 step 7·원칙 A(회수=상한 정직) | [report.py:93](../../trade/learn/measurement/reject_tracker/report.py) |
| **verdict_runner** | Track2 forward verdict 실행기 — reject cohort + forward → P0 리포트. **premarket reject(<09:00 KST)만 EOD 판정**(당일 일봉 전부 reject 이후=look-ahead 0), intraday reject 제외+건수 표면화. same-day 계약·MISSED=upper bound 정직 | reject EOD verdict look-ahead 게이트·PHASES(거래일 캘린더 defer) | [verdict_runner.py:217](../../trade/learn/measurement/reject_tracker/verdict_runner.py) |

### 4-2. tag forward edge — day-stratified CMH·FDR (accepted 후보 태그 검정)
| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **tag_verdict** | accepted 후보 태그별 forward verdict(engine_votes+trading_date persist → 직전종가→당일고가 hit → tag hit-rate vs 전체 lift). premarket 게이트로 look-ahead 0·intraday skip·full-coverage 재사용(per-symbol 콜 없음) | SCAN-9 follow-up·§G(측정된 edge 만 가중)·binomial lift 는 day-clustering caveat 자인 | [tag_verdict.py:198](../../trade/learn/measurement/reject_tracker/tag_verdict.py) |
| **tag_day_stratified** | sector/flow(및 미래 PER_STOCK 태그)의 **공유 계산 코어** — 같은 forward_date 종목은 regime 공유→독립 Bernoulli 아님(pooled binomial anti-conservative=거짓 edge). per-forward_date 2x2(태그 vs 동일일 other-accepted)×(hit/miss) → `stratified_2x2_test`(exact conditional CMH) 위임. flat 상관일=within-day contrast 0→drop | AUC-0.49 통계적 동족·PER_STOCK ONLY(DAY_LEVEL 라우팅 금지) | [tag_day_stratified.py:109](../../trade/learn/measurement/reject_tracker/tag_day_stratified.py) |
| **sector_cohort** | SECTOR_LEADING 이 실제 돈 버는지(점수 만들기 아님·측정) — tag_verdict pairs → day-stratified 2x2 위임. compute_eod 직접호출 안 함(동일 look-ahead·cost) | IN-0005·tag_verdict.py 명시 defer 의 실소비자·Codex quant 3건(dedup·양실패모드·within-sector 공동변동) | [sector_cohort.py:129](../../trade/learn/measurement/reject_tracker/sector_cohort.py) |
| **flow_cohort** | 외인·기관 ACCUMULATION 4태그(FOREIGN_BROKER_NET_BUY·FOREIGN_MEMBER_ACCUMULATION·SUPPLY_FOREIGN_INST_STREAK·SUPPLY_ACCELERATING) 독립 측정(SAME stratified 방법·share core) | IN-0005 priority ③·Codex quant(trailing window serial autocorrelation·유효 N≈episodes caveat) | [flow_cohort.py:145](../../trade/learn/measurement/reject_tracker/flow_cohort.py) |
| **breadth_cohort** | market-breadth regime 이 forward edge 예측하는가(priority ②) — **방법 반전**: breadth=DAY_LEVEL(시장당 1값)→within-day 2x2 불가→**between-day**(관측단위=DAY·유효 N=days). day-clustering 이 여기선 SIGNAL→day ON 클러스터(whole-day permutation) | IN-0005 RG-M1 consumer·provenance.market_regime READ only(재계산 금지)·Codex quant D(dedup) | [breadth_cohort.py:162](../../trade/learn/measurement/reject_tracker/breadth_cohort.py) |
| **signal_unit_registry** | 각 engine_vote 태그의 분석단위 SSOT — PER_STOCK(within-day stratifiable) vs DAY_LEVEL/FILE_LEVEL. day-stratified 검정을 per-stock 태그로만 라우팅(DAY_LEVEL 을 per-stock 처럼 넣으면 anti-conservative binomial)·detector *_DETECTED 27종 등록·drift-guarded(AST/regex 재파싱 테스트) | 2026-06-14 detector family·breadth.py PRODUCER 불변식(prior Codex MAJOR) | [signal_unit_registry.py:175](../../trade/learn/measurement/reject_tracker/signal_unit_registry.py) |
| **tag_edge_report** | owner "edge table" — 등록 PER_STOCK 태그 전부의 forward edge 를 한 번에(shared stratified core) → BHY q-values(FDR·dependence-robust). significant iff q ≤ fdr_level = 유일하게 랭킹 가중 자격(원칙 G·raw lift 는 noise 추격). one-sided upside | IN-0005 edge table·tag_verdict binomial 의 day-clustering-correct+FDR 상위판·Codex quant C(edge=MH risk diff·Simpson 역전 차단) | [tag_edge_report.py:147](../../trade/learn/measurement/reject_tracker/tag_edge_report.py) |

### 4-3. 자기개선 루프·과적합 게이트 (승격 판정 오케스트레이션)
| 파일/모듈 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **improvement_loop** | V3-native measurement-calibration CLOSED LOOP(AB-0001 capstone) — tag_verdict significant 태그를 defect/edge 신호로 가설(tag/tag2 교집합/topk/baseline·max_hypotheses BOUNDED) → 코호트 분할 probation. V2 와 달리 **가중 flip 안 함·evidence 만 생산**(DSR 는 full searched config count 로 deflate) | V2 hypothesis→probation→auto-apply 를 V3 substrate 로 ADAPT(복사 아님)·완결성 감사 | [improvement_loop.py:150](../../trade/learn/measurement/reject_tracker/improvement_loop.py) |
| **backtest_overfitting_runner** | candidate-SELECTION 규칙을 경쟁 "strategy config"(all/tag:/topk:)로 취급→DSR+PBO(누적 cohort)로 best config 가 진짜 skill 인지 backtest overfitting 인지 정직 측정. tag_verdict 와 동일 look-ahead 게이트·KRX 단일 fetcher·triple-barrier net-of-cost | `trade.shared.quant.overfitting` 의 CONSUMER(DSR/PBO dangling 방지·원칙 D)·V2-migration gate | [backtest_overfitting_runner.py:615](../../trade/learn/measurement/reject_tracker/backtest_overfitting_runner.py) |
| reject_tracker/__init__ | 그룹 역할 docstring(over-filter 측정 좌표계·gate chain 전체 기록·universe baseline 동반·look-ahead 차단) | Phase 1-B P0·11_measurement_promotion | [__init__.py:1](../../trade/learn/measurement/reject_tracker/__init__.py) |

---

## 5. 측정 규율 (look-ahead 금지·CMH·prior-first·net-of-cost·표본 하한·shrinkage)

> learn 층 전반을 관통하는 불변식. 계산 SSOT 는 상위 레이어 비의존 `trade/shared/quant/` 에 있고 learn 이 **위임
> 소비**한다(정의 이원화 금지·§0 경계). 아래는 실코드 대조로 확인한 규율(추정 0).

1. **look-ahead 금지 (측정 무결의 근본)**: 단 하나의 미래-봉 누수가 측정 전체를 조용히 무효화한다. 3중 집행 —
   ①`forward.py` 는 reject_time **이후** bar 만(09:30 reject 에 09:05 High 금지·[forward.py:36](../../trade/learn/measurement/reject_tracker/forward.py))
   ②premarket 게이트: candidate `created_at_utc < 09:00 KST ∧ scan-day ≤ trading_date` 인 후보만 same-day forward 판정
   ([verdict_runner.py:217](../../trade/learn/measurement/reject_tracker/verdict_runner.py) `_is_premarket_eod_eligible`·intraday reject 제외+표면화)
   ③historical replay 2중 배리어(as-of `KrxBarProvider` premarket now_fn + 독립 재확인·[historical_replay.py:143](../../trade/learn/measurement/historical_replay.py)).
2. **day-stratified CMH (day-clustering 제거)**: 같은 forward_date 종목은 시장 regime 을 공유해 독립 Bernoulli 가 아니다 —
   pooled binomial 은 anti-conservative(AUC-0.49 통계적 동족·"시장이 올랐다"를 "태그 edge"로 오인). per-forward_date
   2x2 를 exact conditional CMH(`stratified_2x2_test` — Mantel-Haenszel risk difference·informative stratum=4 margin>0·
   n_informative floor)로 위임 — SSOT [../../trade/shared/quant/stratified_test.py:148](../../trade/shared/quant/stratified_test.py).
   effect 척도는 pooled rate diff 가 아니라 **MH risk difference**(pooled 은 Simpson 역전 가능·significant p 와 부호 보장 일치).
   DAY_LEVEL(breadth·regime)은 여기 라우팅 금지 → between-day 설계(`breadth_cohort`).
3. **prior-first (measure-first 폐기·2026-07-02)**: 새 신호/전략/파라미터는 이론값 prior 로 즉시 채워 shadow 에 태우고,
   learn 층은 그 값을 shadow 성과로 **보정(calibrate)** 한다. 폐기된 것은 "측정 전 가중 금지" 봇-게이트이지 측정 자체가
   아니다. `calibration_report` 는 판정 라벨(HOLD/REVIEW)만 내고 자동 flip 하지 않는다([calibration_report.py:193](../../trade/learn/measurement/calibration_report.py)·evidence-only) — 근거 [feedback-kill-measure-first-20260702].
4. **net-of-cost (gross 부풀림 차단)**: hit 판정은 size-aware 왕복비용(`round_trip_for(turnover)` → `is_missed(cost_pct=)`·
   [models.py:433](../../trade/learn/measurement/reject_tracker/models.py))을 뺀 뒤. turnover 미상=flat fallback(낙관 측정 금지·무날조).
   shadow 요약은 비용 미배선 구간을 `net_available=False` 로 정직 표기([shadow_trade_summary.py:101](../../trade/learn/measurement/shadow_trade_summary.py)).
5. **표본 하한 + shrinkage (소표본 과적합 차단)**: cohort 기대치는 flat Stein/Bayesian shrinkage —
   `shrunk = (n/(n+k))·mean_r + (k/(n+k))·global_mean`(k=10 기본·[../../trade/shared/quant/trade_journal_cohort.py:190](../../trade/shared/quant/trade_journal_cohort.py)).
   shrinkage 가 identity 인지(단일 코호트→global==mean·대표본 n≫k) `shrinkage_effective` 로 정직 라벨(F4).
   랭킹 prior 승격은 유일 관문 `prior_write_gate` 3조건 AND — **n_closed ≥ 50(MIN_CLOSED_N)·disjoint cohort ≥ 2
   (MIN_DISJOINT_COHORTS)·top trade share < 30%**([trade_journal_cohort.py:251](../../trade/shared/quant/trade_journal_cohort.py)).
   더 강한 가중 문턱(DSR/PBO)은 `backtest_overfitting_runner`·`improvement_loop` 하류.
6. **trade-inert·byte-identity (order-path 무접촉)**: 측정 sink 는 fail-soft 로 주입되어 emit 실패가 tick/후보생산을
   죽이지 않고(호출부 try/except), family_scores 는 비운 채 랭커 출력이 측정 저널 유무와 byte-identical 이다.
   thesis/factor/first5m/observation 전부 랭킹·write·reject 무영향(원칙 G).

---

## 6. 잔여·미해결 (표본 축적·승격 게이트·배선 후속 — result.md §잔여 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **forward 표본 축적 미완** — CMH/FDR 검정은 거래일이 많이 쌓여야 유의(n-per-tag 조기엔 작음). shadow 매매 중단 시 폐회로 정지 | shadow 재가동 + launchd forward runner 배선으로 일별 누적 | 평일 재가동·shadow |
| 2 | **family 승격은 owner-attended** — `prior_write_gate`(n≥50∧disjoint≥2) 통과분도 랭킹 가중 flip 은 owner 가 레지스트리 직접 수정(calibration_report=evidence-only) | forward edge 통과 후 owner 검토 절차(flow/11 ④) | owner 게이트 |
| 3 | **계층 shrinkage 미분리** — 현 flat 1단(global→cohort). global→style→playbook 계층은 D1 taxonomy + 표본 누적 선결 | D1 taxonomy 확정 + 표본 누적 후 분리(D3-flat 승계) | D1/D3 |
| 4 | **비-_DETECTED specialist 태그 registry 미등록** — ANCHORED_VWAP_RECLAIM/CONNORS_RSI_OVERSOLD/MTF_ALIGNED 등 heterogeneous(level/state/confirmation) deferred | 단위 정의 후 signal_unit_registry 확장 | 알파 루프 |
| 5 | **IS(implementation shortfall)·ADV 배선 미완** — 잔차 캘리브·√항 상시 활성은 shadow 데이터·소액 실주문 필요 | shadow 배선 후속 + owner 승인 게이트(live 잔차) | S6+/shadow/owner |
| 6 | **분봉 2차 forward source 미배선** — verdict_runner MINUTE source(intraday reject 판정)는 KIS 분봉 라이브 probe 후 | 거래일 분봉 어댑터 probe·배선(A-1-3) | 평일 probe |
| 7 | **theme edge 미검증** — thesis/theme cohort 는 prior, 전용 theme edge 측정은 표본·owner-attended | THEME_LEADER cohort forward + EV/EQS owner 검토 | 알파 루프·owner |

> 근거(memory): stratified/CMH·edge table·MH risk difference·priority ①~④(Sector/Breadth/수급/거래대금) 완성 =
> `project-measure-first-sector-edge-20260614` / prior-first SOP·measure-first 폐기 = `feedback-kill-measure-first-20260702`.
> 이 잔여는 order-path 안전 불변식(실자본 게이트·kill/risk)을 건드리지 않는다 — learn 은 전부 trade-inert.

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 실행 원장 sink | [exit_attribution/journal_writer.py](../../trade/learn/exit_attribution/journal_writer.py) | order_loop→`trade_events.jsonl` append-only(멱등·fail-soft) |
| 청산 페어링·귀속 | [exit_attribution/closed_trade_builder.py](../../trade/learn/exit_attribution/closed_trade_builder.py) · [exit_attribution/exit_reason_map.py](../../trade/learn/exit_attribution/exit_reason_map.py) | ClosedTrade[] 조립·ExitReason taxonomy |
| net-R 코호트 리포트 | [exit_attribution/cohort_report.py](../../trade/learn/exit_attribution/cohort_report.py) · [measurement/calibration_report.py](../../trade/learn/measurement/calibration_report.py) | setup별 기대 net-R·주간 캘리브 evidence |
| shadow 성과 요약 | [measurement/shadow_trade_summary.py](../../trade/learn/measurement/shadow_trade_summary.py) | `/pnl`·digest 단일 로더(gross·honest-skip) |
| 측정 substrate | [measurement/factor_snapshot.py](../../trade/learn/measurement/factor_snapshot.py) · [measurement/first5m_volume.py](../../trade/learn/measurement/first5m_volume.py) · [measurement/observation_history.py](../../trade/learn/measurement/observation_history.py) | per-factor·첫5분·왜-진입-안됨 측정 채널 |
| as-of backtest | [measurement/historical_replay.py](../../trade/learn/measurement/historical_replay.py) | 과거일 LIVE 펀넬 재생(look-ahead 2중 배리어) |
| 놓친-후보 측정 | [measurement/reject_tracker/](../../trade/learn/measurement/reject_tracker/) | RejectRecord·baseline·forward·verdict·report·runner |
| tag forward edge | [measurement/reject_tracker/tag_day_stratified.py](../../trade/learn/measurement/reject_tracker/tag_day_stratified.py) · [tag_edge_report.py](../../trade/learn/measurement/reject_tracker/tag_edge_report.py) · [signal_unit_registry.py](../../trade/learn/measurement/reject_tracker/signal_unit_registry.py) | CMH·FDR edge table·분석단위 SSOT |
| 자기개선·과적합 | [measurement/reject_tracker/improvement_loop.py](../../trade/learn/measurement/reject_tracker/improvement_loop.py) · [backtest_overfitting_runner.py](../../trade/learn/measurement/reject_tracker/backtest_overfitting_runner.py) | 가설 probation·DSR/PBO 게이트 |
| thesis 저널 | [thesis_store.py](../../trade/learn/thesis_store.py) · [thesis_tracker.py](../../trade/learn/thesis_tracker.py) | 멀티데이 durable thesis(W1)·상태머신(W2) |
| **위임 SSOT(shared.quant)** | [../../trade/shared/quant/stratified_test.py](../../trade/shared/quant/stratified_test.py) · [../../trade/shared/quant/trade_journal_cohort.py](../../trade/shared/quant/trade_journal_cohort.py) | CMH 검정·shrinkage·prior_write_gate(learn 이 소비·정의 이원화 금지) |
| 형제 계층 사전 | [../strategy/README.md](../strategy/README.md) · [../observe/README.md](../observe/README.md) | 엔진·전략 / 스캔 펀넬·provider 원리 |
