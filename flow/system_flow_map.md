# STOCKBOT — 시스템 최종 설계 지도 (system_flow_map)

> **이 문서 = 전체 시스템 설계의 단일 최종 문서(SSOT).** 2026-07-05 전면 감사(스캔측·트레이더측·설계-구현
> 드리프트·V2 미장자산·미장 외부조사 — 5축 병렬 + 최상위 문서 6종 정독)를 근거로 작성. 구 최상위 설계문서
> 5종(00_OVERVIEW·MULTI_SLEEVE_BOOK·MIGRATION·DATA_LIFECYCLE·ATTENDED_PROGRAM)은 이 문서로 흡수 후 삭제
> (§13 기록·git 이력 보존). 각 stage 세부는 `flow/NN_*/plan.md`(구현현황·계약)와 `research.md`(근거)가 보유.
>
> **표기 규율(원칙 A·드리프트 감사 반영)**: 모든 설계 요소에 상태 마킹 — ✅ 구현·가동 / 🔶 부분(한쪽 경로만
> 또는 훅만) / ◻ 목표형(설계만, 코드 없음). **◻를 사실처럼 서술 금지.** 검수 표기 = self-reviewed, no cross-model.

---

## §0. 목표와 판정 기준

**목표 함수 = 장기 기대수익 극대화 × 통제된 드로다운(복리).** "완벽한 예측"이 아니라:
지속 양(+)의 기대값(EV) · 리스크 대비 수익 최대화 · 시장 적응(레짐 조건화) · 재현 가능(결정론·PIT) ·
검증 가능(측정 폐회로) · 확장 가능(전략·시장 추가 비용 최소) · 실전 운용 가능(무인 내성·장애 복구).

**확정 제약 (2026-07-05 대표님)**:
- **롱온리** — KR 개인 공매도 불가 + 미장도 한국 증권사 경유 공매도 불가(신한 유의사항·KIS 외화증권 설명서).
  숏 신호 = 현금화/청산/진입회피로 소화. 인버스 ETF·선물 확장은 로드맵 슬롯만(§12) — 현 설계 안 함.
- **브로커**: KR 테스트 = KIS(현행). 실거래 주문 = 토스증권 API 가능성(KR/US 양쪽 주문 지원 확인) →
  **브로커 어댑터 경계(§4-A2)가 필수 선결**. 미장 = KIS 해외주식 API 1순위(§9).
- **미장 = 독립 시스템**(`us_flow/`): 국장 09:00~15:30 KST / 미장 22:30~05:00 KST(서머 기준·§9 시간표).
  코드·프로세스·데이터 분리, 공유는 커널 계층만(§1).
- **prior-first**: 자료조사→이론값 prior 채움→shadow 실매매로 조정. 실자본만 shadow 성과 후.

---

## §1. 최상위 구조 — 이중 시스템 + 공유 커널

```
┌────────────────────────── 공유 커널 (market-agnostic) ──────────────────────────┐
│ engine/shared/ (contracts·utils·quant·indicators·KIS auth/transport)             │
│ 결정핵 순수함수(§4-A1)·측정 코어(forward/cost/cohort)·차트패턴 detector           │
│ 브로커 어댑터 Protocol(§4-A2)·retention/저널 규약(§8)                             │
└────────────────┬─────────────────────────────────────────┬──────────────────────┘
                 │                                          │
   [KR 시스템 = flow/ + engine/]                [US 시스템 = us_flow/ + (신설 패키지)]
   09:00~15:30 KST · KIS(→토스)                 22:30~05:00 KST(서머) · KIS 해외주식
   12 stage + L1 전략축 (§2)                     독립 파이프라인·독립 프로세스 (§9)
   상태: shadow 실가동 중                        상태: 설계 착수 (V2 자산 재활용)
```

- **분리 원칙**: 두 시스템은 서로 import 0. 공유는 커널(engine/shared/ 및 §4-A1 결정핵)만. 데이터 파티션
  분리(`shared/` vs `us_shared/` — us_flow plan에서 확정). 한 시스템 장애가 다른 쪽을 못 죽인다.
- **시간 직교**: KR 장(주간)과 US 장(심야)이 겹치지 않아 단일 머신 순차 운용 가능. 스케줄러는 시스템별 독립
  (launchd 네임스페이스 분리) — KR 스케줄러가 US job을 모른다.
- **3계층 아키텍처는 양 시스템 공통 원칙**: L1 전략(선언+순수 결정) / L2 포트폴리오(전략-불문 하드블록) /
  L3 실행(단일 발주 경로). 불변식: 전략은 주문을 모른다 · 실행은 전략을 모른다 · 리스크 한도는 전략 위 ·
  정체성 키 = strategy_id 단일 · 같은 기하 계산은 한 곳.

---

## §2. KR 파이프라인 지도 (12 stage + 전략축 — 현행)

```text
[발굴 A] 01 discovery → 02 signals → 03 market_context → 04 ranking_scenario
                                                                │
                       [경계] 05 boundary_write_manifest (atomic WRITE + shared/candidates, import 0)
                                                                │
[실행 B·C·D] 06 activation_watch → 07 risk_allocation → 08 entry_execution
                              → 09 position_management → 10 exit_attribution
                                                                │
[환류 E] 11 measurement_promotion ──(forward edge)──┘  (10의 trade_journal → 04 랭킹 환류 ◻ 미폐합)
[시간축] 12 time_orchestration : 스캔 4-job + order/observe 루프
[전략축] 13 strategies (L1) : StrategySpec 레지스트리 → 02·06~10에 축을 얹음
```

| stage | 계약(입→출) | 상태 (2026-07-05 감사) |
|---|---|---|
| 01 discovery | 시총DF → ClassifiedCandidate[] | ✅ CLEAN — funnel: universe→filter→quality→scout→status HARD(`scan_orchestrator.py:234-321`) |
| 02 signals | → SpecialistVote[]+enrich | ✅ 규율 강(look-ahead/PIT·honest-None) · 🔶 type-routed 스텁 6종 미라우팅(`engine_router.py:9-13` — SWING_BREAKOUT 편향의 구조 원천) |
| 03 market_context | → MarketContext | 🔶 kospi_regime(BULL/SIDEWAYS/BEAR)만 실가동 · board-level builder는 dormant(입력 미전달·confidence 1/7 고정 `market_context_builder.py:90,128`) — regime 이원화 잠복(§11-F7) |
| 04 ranking_scenario | → RankedCandidate[]+scenario | ✅ rank 가동 · 🔶 day/swing 분리 점수 산출됨(`candidate_ranker.py:220-221`)이나 정렬키는 scout_score(선별 미구동) |
| 05 boundary | → candidates/*.json | ✅ atomic·provenance·quarantine·_FORBIDDEN_FIELDS(`candidate_schema.py:146`) · ◻ manifest/PIT 헤더 잔여(cutoff_ts) |
| 06 activation_watch | → WatchResult | ✅ activation→watch→trigger 관통 |
| 07 risk_allocation | → RiskResult+SizingResult | ✅ per-order 하드블록 16종(`risk_engine.py`·R2-b PORTFOLIO_HEAT 추가)·고정-R 사이징·✅ 포트폴리오 총-R(heat) 진입 게이트 캡(R2-b) · ◻ allocate_portfolio 풀소비(AB-0008) |
| 08 entry_execution | → 주문 제출 | ✅ order_tick 4-phase(SYNC/PROTECT/ASSESS/ENTRY `order_loop.py:3188`) · 🔶 사다리(tranche)는 shadow만 |
| 09 position_management | → ManageResult | ✅ stop→(arm_breakeven 0.75R·R2-c)→TP1→TP2→trail decider · ◻ time_stop 미배선(호출자 0) |
| 10 exit_attribution | → TradeJournal | ✅ trade_events 저널·closed_trades·cohort_report 실가동(launchd 03:00) · 🔶 exit_reason 라벨 편향 1건(§11-F8) |
| 11 measurement_promotion | → 환류 | ◻ **미폐합** — cohort→04 가중 환류 없음·factor_snapshot write-only·improvement_loop 소비자 0 (§3 S2) |
| 12 time_orchestration | → job 산출물 | ✅ 스캔 4-job + observe(shadow)·order 루프 가동 · 단일 스레드 5s 폴링(§3 관찰) |
| 13 strategies (L1) | → 결정 정책(순수) | ✅ 레지스트리 9 playbook 전량커버 import-assert · 🔶 manage/grade_risk_mult 훅 = **값 0(inert)** · S01만 stop_source 실값 |

---

## §3. 전면 감사 결과 (2026-07-05 — 판정과 결함 등록부)

### 3.1 종합 판정

**구조 골격(3계층·12 stage·파일 경계·PIT 규율)은 건강 — 폐기 사유 없음.** 00~13 단계 구분은 책임 분리가
명확하고 과도하지 않다(11·12는 문서만 빈약했을 뿐 코드는 실존). **이벤트 기반 전환 불필요** — KIS REST 폴링
(5s)이 데이터 상한이라 이벤트 아키텍처는 이득 없이 복잡도만 추가(웹소켓 도입 시 재검, §12). 병렬화도 rate-limit
바운드라 무의미. **따라서 재설계는 "갈아엎기"가 아니라 §4의 교정 5축이다.**

강점(감사 실증): ① look-ahead/PIT 규율이 정교(완결봉 전용·strictly-after forward join·tz-strict·git_sha
fail-closed) ② honest-None(미구현 신호 날조 0) ③ 테이블 주도 SSOT(레지스트리 파생+import-time fail-loud)
④ 장애 복구 견고(boot reconcile fail-closed·crash-window 재입양·atomic 영속) ⑤ 프로세스·파티션 방화벽.

### 3.2 결함 등록부 (신규 감사 — file:line 실증)

**S1 (실자본 전 필수 해결)**
- **F1 무인 방어 공백 ✅ R2 해소**: daily-loss(2%)·DD(8%) 돌파 시 루프층 auto-kill 이 `KillSwitch.activate`
  를 호출(env `AUTO_KILL_ON_BREACH` 기본 true·breach→activate→다음 틱 read_active True 왕복·해제 수동).
  포트폴리오 강제청산은 여전히 미배선(청산=자본보존, 차단 무관)이나 신규진입 동결은 자동. → §4-A3 R2.

**S2 (설계 결함·누락)**
- **F2 primary=allowed_playbooks[0] 단일 소비**(6개 사이트: `watcher.py:160`·`conviction.py:128`·
  `order_loop.py:2071,2078,2141`·`strategy_spec.py:225`): 복수 playbook 후보의 2번째 진입경로가 구조적으로
  없음 + SWING×RECLAIM 동시 시 스윙 후보가 단타 EOD 강제청산(실측 006040·241710). → sleeve-aware primary(§7).
- **F3 이중 엔진 발산 리스크**: live `order_loop`(4,239줄·휴면)와 shadow `ShadowBook`(1,894줄·실가동)이
  리스크게이트·MTM·사이징을 각각 재구현("order_loop.py:NNN 미러" 주석 의존). 한쪽만 고치면 조용히 어긋남 —
  shadow-live 충실도 작업이 반복되는 근원. → §4-A1.
- **F4 브로커 submit 추상화 부재**: reconcile측은 브로커-중립 완성(`broker_order_view.py:46`), submit측은
  `KisOrderClient` 하드타입(`order_loop.py:301,439`)+OrderAck.org_no=KRX 고유+Holding KIS 형상. 토스/미장
  브로커 추가의 직접 장벽. → §4-A2.
- **F5 학습 폐회로 미폐합**: cohort 리포트는 매일 생성되나 04 랭킹 환류 소비 0 · factor_snapshot write-only
  (reader 전무) · improvement_loop(1,001줄) production 배선 0. "수익 학습"이 설계 핵심인데 마지막 고리 전부
  단절. → §4-A4.
- **F6 단일시장 가정 + KRW baking**: route/registry/vote/측정에 market 차원 없음 · core contract에
  `market_cap_krw`/`turnover_krw` 각인(`scanner_models.py:23,34`·`candidate_schema.py:270`). us_flow 선결.
  → §4-A5.
- 기타 S2: ~~arm_breakeven 미배선~~(✅ R2-c 배선·position_manager 분기 3.5) · time_stop 미배선 ·
  ~~총-R heat 캡 미집행~~(✅ R2-b 진입 게이트 캡·allocate_portfolio 풀소비만 AB-0008 잔여) · KIS 주문 어댑터 위치 비정합
  (`engine/entry/execution/kis_order_client.py` — shared/kis 밖) · thesis_classifier 매핑이 레지스트리 파생
  밖(신규 전략 시 무효화조건 0으로 진입하는 드리프트 비대칭) · ENRICH 드리프트 무가드 · 라이브 reject 판정
  EOD-only 오염 basis.

**S3 (잠복·측정정합 — §11 등록부에 전수 승계)**: engine→v3_trader shim 상향 import 4건 · exit_reason
breakeven/trail 미구분(cohort 편향) · shadow kill_switch 미참조 · candidate_types[0] 정렬 미보장 ·
family_scores 죽은 계층(전 엔진 {} → aggregate가 0.0만 생산·소비 0) · theme_cluster dormant ·
premarket breadth spurious WEAK · 공휴일 캘린더 미인식 · KIS transport 명시 timeout 미확인.

### 3.3 드리프트 정직화 (문서 vs 코드 — 양방향)

**코드가 진실(문서 과장 정정)** — 아래는 전부 ◻ 목표형이며 구현 아님(§6에 그렇게 승계):
blended-RR 게이트(코드 0건) · Triple-Barrier 라이브 청산(time_stop 순수함수만·배선 0) · setup_archetype별
청산 분기(측정만) · Chandelier 라이브 트레일(chandelier.py=측정 라벨러) · momentum fade 청산 ·
전략별 manage/사이징 차등(훅만·레지스트리 값 0) · sleeve 실행 분리(생산측 라벨만·소비 0) · F2 해소.

**현실이 문서보다 앞섬(문서 stale 정정)**: cohort/retention launchd = **가동 중**(평일 03:00/03:30 KST 실행
증거 — "승인 대기" 아님) · day/swing 분리 점수 = 실제 산출 중 · S02 VWAP 리클레임 진입권한 = 개방 완료
(b0977a8) · 라이브 청산 경로에 EOD 15:19 하드컷·anticipatory exit 실배선(구 문서 미반영).

---

## §4. 목표 아키텍처 — 교정 5축 (골격 유지 + 외과수술)

> 감사 결론: 폐기·재작성이 아니라 **5개 교정축**. 각 축은 거동보존 슬라이스 우선(§7-⑤ 규율),
> order-path 접촉분은 검수 최상. 실행 순서·모델 배분 = §12.

### A1. 결정핵 SSOT — 이중 엔진 해소 (F3) ◻
**원칙: "결정은 순수함수 한 곳, 실행은 어댑터 두 곳."** live/shadow가 각각 재구현 중인 판정 로직
(리스크게이트·MTM·사이징 전처리·EOD/anticipatory 판정)을 `engine/` 순수 결정핵으로 단일화하고,
order_loop(실주문)와 ShadowBook(반사실 체결)은 **집행 어댑터**로 얇아진다.
- 이미 순수화된 부품(PositionManager·eod_flatten·anticipatory_exit·risk_sizer)은 그대로 결정핵 소속 —
  남은 것은 shadow 쪽 미러 3종(`_entry_risk_gate_blocked`↔RiskEngine·`_unrealized_mark_krw`↔`_compute_mtm`·
  gross 미러)의 공통 함수 추출.
- 진행 규율: shadow가 실가동 경로이므로 **byte-identical 계산-only 슬라이스**부터(체결·주문 거동 무변경 기계증명).
- 완료 정의: "order_loop.py:NNN 미러" 주석 0건 — 미러가 아니라 같은 함수 호출.

### A2. 브로커 어댑터 완성 (F4) ◻ — 토스·미장 선결
- `BrokerOrderClient` Protocol 추출(submit_buy/sell/cancel/replace → OrderAck) + `order_loop.py:301,439` 재타입.
- OrderAck·Holding·sidecar의 KIS 식별자(org_no·pdno·hldg_qty) 일반화 — 브로커별 raw→중립 매퍼로 격리
  (reconcile측 `BrokerOrderView` 패턴을 submit측에 미러).
- `kis_order_client.py`를 `engine/shared/kis/`로 co-locate(주문 리터럴이 정확히 1모듈이라 이동 비용 낮음 —
  감사 실증) + v3_trader shim 상향 import 4건 청산.
- 완료 정의: 토스 어댑터(또는 KIS 해외 어댑터)를 **order_loop 무수정**으로 주입 가능.

### A3. 안전 거버너 완성 (F1) ✅ R2 — 실자본 게이트
- ✅ daily-loss/DD 돌파 시 `KillSwitch.activate` 자동 발동 = **루프층**(order_loop 메인 while·env
  AUTO_KILL_ON_BREACH 기본 true·breach→activate→다음 틱 read 왕복). 신규진입은 이미 RiskEngine 차단·kill 은
  다음 틱부터 동결(해제 수동). 강제 flatten 경로는 여전히 별도 승인 게이트(청산은 kill 무차단 불변식과 정합).
- ✅ 포트폴리오 총-R(heat) 캡 = RiskEngine 16번째 하드블록 `PORTFOLIO_HEAT`(진입 게이트·shadow 미러). 단
  allocate_portfolio 풀-heat 소비(cap-dict·throttle·AB-0008)는 별도 슬라이스(L2·이번 = 진입 게이트 캡만).
- ✅ arm_breakeven_stop 배선(position_manager 분기 3.5·INITIAL_RISK·pre-TP1·live+shadow 자동 파급 —
  +1R 반납 누수 폐쇄). arm_r=0.75 는 미검증 prior(shadow 조정·원칙 G).
- **이 축 전부 완료 전 실자본 점화 금지**(§10 체크리스트) — R2 로 auto-kill·heat·arm 3부품 배선 완료,
  잔여 = arm_r shadow 조정·allocate_portfolio 풀소비·강제 flatten 승인.

### A4. 학습 폐회로 폐합 (F5) ◻ — prior-first의 후반부
```
trade_events(✅) → closed_trades(✅) → cohort_report(✅ 평일 03:00) → [단절] → 04 랭킹/사이징 prior 보정
```
- 남은 고리: cohort net-R → 전략별 grade_risk_mult/manage prior 조정의 **명시 절차**(자동 아니어도 됨 —
  주간 캘리브레이션 리포트→owner 승인→레지스트리 값 갱신). 자동 승격은 표본하한(n≥30/100)·BHY 게이트 후.
- factor_snapshot reader(S4 forward-IC runner) 1개 신설 또는 **수집 중단 결정**(write-only 3주째 — via-negativa
  후보로 owner 판정).
- improvement_loop/backtest_overfitting_runner: 소비자 없으면 §11 등록부에 "유지 사유" 명시 or 은퇴.

### A5. market 차원 1급화 (F6) ◻ — us_flow 선결(공유 커널만)
- core contract 통화중립화: `market_cap_krw`→`market_cap`+currency 메타(전 소비자 횡단 일괄 — 반쪽 금지 §6 규칙).
- 세션/틱/상한가 파라미터화: SSOT가 이미 중앙집중(market_session·kr_tick)이라 저비용.
- **범위 제한**: KR 파이프라인에 US를 끼워넣는 게 아니라(§1 독립 원칙), **공유 커널이 market을 받을 수 있게만**
  정화. KR 시스템 거동 byte-identical 기계증명 필수.

---

## §5. 골든 불변식 (통합 — 위반 시 설계 무효)

**시스템 구조 (전부 ✅ 배선 실증)**
1. 프로세스 경계 — scanner↔trader import 0·candidate 파일은 매수신호 아님(`_FORBIDDEN_FIELDS` 강제).
2. protect ⊥ entry 순서 — 합성스톱 무장이 진입 평가보다 먼저(order_tick 4-phase 핀).
3. **exit은 kill/session 게이트에 막히지 않는다** — 보유 청산은 차단 무관(자본 보존 직결).
4. env 방화벽 — KIS_ENV fail-closed·ENABLE_TRADING+CONFIRM 이중 게이트·거래가능 키 2개 동시 주입 금지.
5. market_context vote byte-identity — 측정 누적 호환.
6. manifest/PIT 없이 time orchestration "닫힘" 선언 금지(asof_session·cutoff_ts·code_sha).

**매매 로직 (I1~I5 — §6과 세트)**
- I1 조기익절 EV함정: 추세엔 runner 유지, 조기익절은 평균회귀·fade 확인 시에만(Kaminski-Lo 2014).
- I2 계획된 사다리만: 2차 진입 = 사전 설계 leg(2차≤1차·총1R). 손실 중 즉흥 물타기 금지(anti-martingale).
- I3 재분류 금지: leg/style/sleeve는 진입 시점 확정 — 손실 사유 단타↔스윙 라벨갈이 금지.
- I4 KR 주문 정합: tick 정렬+상한가(±30%) 클램프·왕복 break-even ≈0.24%. (US판 = §9: 지정가-only·T+1·세션별 게이트.)
- I5 prior 검증도: 미검증 prior는 shadow로 보정 — **live load-bearing 금지**.
- I6 (신설·감사 도출) SL raise-only·수익 중 포지션만 불타기·손실 스윙전환 금지 — 포지션 관리 5원칙 승계.

**멀티전략/sleeve (§7과 세트 — 설계 확정·배선 ◻)**
- 단일계좌 multi-sleeve(계좌분리 금지·(종목×sleeve) 가상원장) · 공유펀넬→sleeve 포크(데이터수집 복제 금지) ·
  진입 문턱 = 쓰레기 거르기만(전략신호 soft-gate) · 관리 = 매 틱 재평가+ratchet(결정 latch 금지) ·
  자본배분 = 리스크·엣지·레짐·드로다운(최근 P&L 추종 금지) · 승격 = 비대칭(승자만).

**안전 (L2 — 전략-불문)**
- 계좌단위 GLOBAL: kill(+auto-kill R2-a)·gross cap·daily-loss·naked guard·종목별 합산 노출 cap·총-R heat cap(R2-b).
- 하드블록은 안전+진짜 쓰레기만 — 전략 신호는 전부 소프트 가중(하드차단 금지).

---

## §6. 매매 로직 관통 최종형태 (진입→관리→청산 — ◻ 목표형)

> **정직화(드리프트 감사)**: 이 절 전체는 **목표형**이다. 현 라이브/shadow 청산 = 전략 무관 고정 R배수
> TP1/TP2+trail + EOD 15:19 + anticipatory + stop 뿐. 아래 요소별 현황 마킹이 구현의 체크리스트다.
> 근거 = flow/{08,09,10,13}/research (크립토 zone_scenario·Kaminski-Lo 2014·López de Prado triple-barrier·
> Turtle/Van Tharp·KR 비용구조). 구현 Stage 누적 = 각 stage plan.md.

```
지지/저항 zone 테제 (KeyLevels.support_zone ✅ substrate)
 → [진입·08] enter1(첫 접촉·단기)+enter2(깊은 지지·장기) 2-leg   🔶 shadow만(build_ladder_plan)·live ◻
            · anti-martingale: 2차≤1차·총 1R 고정                 ✅ tranche_plan 기계 강제
            · blended-RR 게이트: 평단 RR≥1.5~2, enter2 없으면 무효  ◻ 코드 0건
            · KR 하드: tick 정렬+상한가 클램프                     ✅
 → [목표·10] Triple-Barrier: TP+SL+Time-stop 동시                 ◻ time_stop 순수함수만·배선 0
            · TP = 구조저항 바로 아래/measured move/R:R 배수       ◻
            · SL = 구조하단−0.3~0.5×ATR(스윙 2.5~3×)              🔶 stop_source 훅 ✅·S01만 실값
 → [청산·10] setup_archetype별 분기 (조기익절 EV함정 회피 핵심)    ◻ 측정에만 존재
            · 추세 → 트레일링(Chandelier류)·runner 유지            ◻ (현 trail은 high_water−k·R)
            · 평균회귀 → 고정 TP·조기익절 허용                     ◻
            · momentum fade + MFE giveback 감지                    ◻ 측정 지표만
 → [관리·09] leg별 청산 차등·SL raise-only·2차 앞당김·갭 이중로직  🔶 raise-only ✅·앞당김 shadow ✅·차등 ◻
```

**F2 해소 연결(◻)**: 청산정책을 playbook[0]이 아니라 setup_archetype/style/leg에서 결정 — sleeve-aware
primary(§7)와 동일 뿌리. 구현 Stage: ①style 청산배선 → ②zone 좌표 → ③blended-RR → ④동적청산.

---

## §7. Multi-Sleeve Book (단타/스윙 이원 운용 — 설계 확정 2026-06-23·배선 ◻)

**모토: "안정적 고수익 — 비대칭 공격."** 승자에게 공격적, 패자에게 무자비. 레이어 분할선:
**데이터수집 = 공유 / 선별·실행 = sleeve 포크 / 안전·자본 = 글로벌 1개.**

```
[공유 스캐너 펀넬] → DAY sleeve(day 가중 선별→단타 실행) + SWING sleeve(swing 가중→스윙 실행)
[포지션 회계] (종목×sleeve) 가상원장·단일계좌·브로커 단일합산과 reconcile   ★최난관(부분체결 귀속)
[글로벌 거버너] 계좌단위 kill/gross/daily-loss/종목합산 cap
[메타-배분기] Equal-Risk-Contribution 베이스 + ¼-Kelly 엣지틸트 + 레짐 조건화 + 드로다운 즉시회수(일 리밸런스)
```

**확정 결정(owner)**: 동적 메타-배분기(위 구성) · 종목 충돌 = 공존+글로벌 종목 cap · 승격 = 수익 중 포지션만
day→swing(내부 원장 이체·주문 0), 손실 라벨갈이 금지.

**배선 현황(감사)**: eligible_sleeves 라벨 생산 ✅(`thesis_classifier.py:209,237`→candidates JSON) ·
day/swing 분리 점수 산출 ✅ · **트레이더 소비 0**(포크·원장·배분기 전부 ◻). F2 sleeve-aware primary가
첫 배선 슬라이스(§12). 출처: LEAN(공유 universe→독립 alpha)·nautilus(NETTING `{instrument}-{sleeve}`)·
pod-shop 자본배분 — 원문 링크는 `flow/13_strategies/research.md`에 승계.

---

## §8. 데이터 라이프사이클 (생성→저장→환류→정리 — D0~D7 현행)

**방화벽 2중 ✅**: ①RunMode 물리 파티션(`<root>/<mode>/`·paper vs counterfactual·`.run_mode` sentinel
fail-closed) ②측정 스캔 분리(`shared/measurement_*`·production 누수 ValueError). 다중프로세스 공유 파일
(dashboard·heartbeat·kill_switch·토큰)만 ROOT 예외.

**생성 카탈로그(현행 요지)**: 후보 `shared/candidates/*.json`(atomic·provenance) · reject/factor jsonl ·
thesis(30d prune) · **trade_events-YYYY-MM-DD.jsonl**(Gen2·날짜파티션·event_id 멱등·shadow=counterfactual
파티션 실가동) · shadow_book.json(atomic·재시작 복원) · runtime_state.json(live·schema v3).

**완료 상태(✅ 전부 실증)**: D0 faithful-shadow 청산 라이프사이클 · D1 setup_archetype shadow native stamp ·
D2 KR 비용모델(수수료 0.015%/side·거래세 0.20%·slippage 이중계상 차단) · D3-flat cohort runner ·
D4 retention(클래스별 티어·90d gzip·삭제금지 코드-집행·**launchd 평일(월~금) 03:00/03:30 가동 중** — 구 문서
"승인 대기"는 stale) · D6 Gen1 retire · D7 cross-restart durable 페어링.

**잔여(◻)**: 계층 shrinkage(global→style→playbook — D1 taxonomy·표본 후) · paper(order_loop) 경로 동형
배선(가동 시) · **cohort→04 환류 = §4-A4**(이 문서의 최대 미완).

**retention 티어(불변)**: trade_events=무한(90d후 압축·삭제 금지) · reconciliation 1-2년 · alerts 14-30d ·
risk/rvol 30-90d · reject 90-180d(parquet 롤업 후 drop) · 전부 앱레벨 날짜파티션+오프타임 배치.

---

## §9. US 독립 시스템 (us_flow) — 설계 골격

> 세부 계약·stage 구성 = `us_flow/plan.md` · 조사 근거 = `us_flow/research.md`(V2 자산 인벤토리 +
> 외부 사실조사 2026-07-05). 여기는 확정 골격만.

### 9.1 확정 사실 (조사 실증)
- **브로커 1순위 = KIS 해외주식 API**: 기존 KIS auth/transport 스택 재사용 · 해외 **모의투자 TR 실존**
  (VTTT1002U/1006U) · 미국 체결가 **0분지연 무료**(HDFSCNT0·축약피드 커버리지 ~50% 유의) · 1호가 무료
  (HDFSASP0·심도 1단계 상한) · 조건검색/순위 스크리닝 API · 주간거래 API(10:00~16:00 KST 대체거래소).
  토스 API = US 주문 지원 확정이나 WS 부재·모의 API 부재 → 실거래 승격 후보(§0)·단타 시세원 부적합.
- **주문 제약(설계 강제)**: 미국 매수 = **지정가 계열만**(00/LOO/LOC — 시장가 코드 없음) → **limit-only
  진입 설계**(V3 PULLBACK resting-limit 계보와 정합). 모의투자는 지정가만.
- **롱온리 강제**: 한국 증권사 경유 미국주식 공매도 불가. KR과 동일 비대칭(숏자리=현금/청산).
- **PDT 제약 소멸**: FINRA 2026-06-04 폐지 + 원래 한국 경유 미적용 — 당일 왕복 자유.
- **T+1 결제**: 매도대금 즉시 재사용 가능(회전 제약 아님). 환전 = 통합증거금(자동환전)·환리스크 별도 축.
- **세션(KST·서머)**: 프리 17:00~22:30 / **정규 22:30~05:00** / 애프터 05:00~09:00(+신청 연장).
  시간외 = 유동성↓·스프레드↑·실적 장중 발표 → 세션별 게이트 차등 + 실적 캘린더 진입게이트 입력.

### 9.2 아키텍처 결정
- **독립 시스템**: 별도 패키지(가칭 `us_engine/` — us_flow plan에서 확정)·별도 프로세스·별도 데이터 루트
  (`us_shared/`)·별도 launchd 네임스페이스. KR과 상호 import 0. 공유 = 커널(§1)만.
- **골격 = V2_1, 실동작 레퍼런스 = V2** (자산 조사 판정): V2_1 `session.py`(ET zoneinfo phase)·
  MARKETS enum·`kis_readonly.py`(KR/US 통합 read-only) = REUSE. V2 NYSE 캘린더(휴일/단축장/DST) = REUSE.
  V2 provider rate-limit 패턴(429 backoff·daily 한도 추적·Lock 밖 sleep) = REUSE. V2 미장 스캐너 11종
  (gap-up·52w pullback·ORB·PEAD·13F·WSB)= 신호 아이디어만 ADAPT(StrategySpec 3계층으로 재작성).
  V2 backtest 40+ = DISCARD.
- **데이터 스택**: KIS(주 — 비용 0·기존 스택 동형) + Alpaca 무료 WS(교차검증·IEX 단일피드) 이중화 검토.
  yfinance 프로덕션 부적합·IEX Cloud 종료(2024-08)·Polygon 무료티어 존속 미확인.
- **KR 파이프라인 이식 원칙**: 3계층·PIT 규율·honest-None·후보 계약(atomic·_FORBIDDEN_FIELDS)·shadow-first는
  그대로. KR-alpha(수급 flow_signals·상한가·KOSPI regime)는 이식 불가 — US-alpha는 자료조사로 재구축.

### 9.3 최우선 함정 (V2 postmortem 2026-05-15 승계 — 설계 입력)
KIS 해외 모의투자 실매매에서 **주문 PENDING 상태를 실패로 오해석 → 반복 매도/재매수 churn → daily DD
-15.9% → FULL AUTOEXEC NO-GO 판정**. us_flow 주문경로 설계 §1 요건 = KIS 해외 주문 상태 semantics·fill
poller·ledger reconciliation을 V3 order-path 안전규율(OSM·reconciler·boot rehydrate) 위에 재구축. V2
코드 직이식 금지.

### 9.4 점화 전 probe 목록 (미확인 사실 — 설계에 박기 전 실측)
① KIS API 프리/애프터 주문 접수 여부(문서 미명시) ② 해외 모의투자 체결 충실도 ③ rate limit 실측
(REST 20/s 주장·계정 등급별 상이 가능) ④ Alpaca 한국 거주자 계좌/데이터 가능 범위 ⑤ 무료피드 커버리지
(~50%)가 RVOL류 신호에 주는 왜곡.

---

## §10. 라이브 점화 프로그램 (attended — 순서·게이트)

**마스터 순서(불변)**: 동작불변 구조 먼저(분해 ✅ 완료) → 공유 계약 생산(entry_finalized·ManageContext 확장
◻) → 가산 관측(sink ✅) → governor SHADOW(◻) → 측정 후 승격. 전 단계 공통: 가산·fail-soft·주문 결정
1bit 불변 기계증명.

**실자본 점화 체크리스트(누적 SSOT — 여기가 유일 목록)**:
- [ ] **shadow-live 거동 파리티 전수 확인 (owner 2026-07-08 — 거래 모드 = shadow|live 2개뿐·paper 폐기,
      memory feedback-two-trading-modes-20260708)**: shadow에만 배선된 매매 거동을 live에 배선 완료해야 점화.
      2026-07-08 기준 파리티 완료 = 판정식 8쌍(R3)·time-stop·NEWS_INVALIDATION·피라미딩 ADD·**2-leg
      사다리+동적배치 ✅**(live QUEUE 진입 개통·arm×leg2 whipsaw disarm 게이트 양측 공동) / **잔여 갭 =
      복수 setup 공존 live 단 1개**(설계 확정 2026-07-08: 귀속=심볼당 in-flight 주문 1개 직렬화[기존 불변식
      명시화·부분체결 귀속 결정론]·SELL 직렬화 포함[제2 setup 청산 지연 ≤1틱 — prod order-level 원장
      5D-2b 승격 시 완화]·2슬라이스[재키잉→개방]) + MODE=paper 명칭·의미 정리(restart_bot.sh — 소슬라이스).
- [x] §4-A3 안전 거버너 완성(auto kill·heat cap·arm_breakeven) — R2 구현(order_loop 루프층 auto-kill·
      RiskEngine 16번째 하드블록 PORTFOLIO_HEAT·position_manager arm_breakeven 배선·shadow 미러). arm_r=0.75
      는 미검증 prior(shadow 조정)·allocate_portfolio 풀-heat 소비(AB-0008)는 별도 슬라이스.
- [ ] 구버전 in-flight LIMIT strategy_id 전수(R1 검수 S3-4)
- [ ] `--account-equity` 미사용(=0) 확인 — R3-s2 L1 분모 앵커가 주입값에 동결되는 경로 차단(v3-safety
      F1 2026-07-06: 1회 치유 재동결 구현됐어도 점화 정본 = live 소싱 단독)
- [ ] live order_loop strategy-less 진입 미러 검토(shadow f6d94cc 동형 — 7/03 검수 S3-①)
- [ ] anticipatory state live 영속(durable)
- [ ] KIS transport 명시 timeout 실증(감사 미확인 — 단일 스레드에서 hang=스톱 마비)
- [ ] live fill 시 structure_lo 재가드(유리 슬리피지로 fill<structure_lo<결정가 극단 시 첫 폴 breach —
      S02 재검 이월 2026-07-05·`order_loop.py:2263` decision.structure_lo verbatim 운반)
- [x] shadow kill_switch 미참조의 명시 결정 = **by-design lock**(R2-a): shadow `_entry_risk_gate_blocked`
      가 breach 시 진입을 이미 차단(auto-kill 효과 보유)하므로 kill 파일 추종은 측정 수집까지 정지 —
      미참조 유지가 데이터 관점 정합(1줄 가역). live-only auto-kill.
- [ ] paper 경로 D1/D2 동형 배선(가동 시)
- [ ] 검수: order-path 렌즈 최상 + `self-reviewed, no cross-model` 잔여위험 명시

---

## §11. 결함·이연 등록부 (owner 게이트 — 유실 금지 승계)

### 11.1 MIGRATION §5b 승계 (2026-06-22 Codex 적출·검증됨 — 원문 삭제로 여기가 유일 기록)
| # | 위치 | 요지 | 상태 |
|---|---|---|---|
| ~~1~~ | `krx_bar_provider.get_universe_bars` | ~~KOSDAQ outage 둔갑~~ **✅ 해소(2026-07-06 c88d323)**: per-submarket floor fail-loud(owner 위임 판정 = fail-loud 권고안 채택) | ✅ |
| ~~C2~~ | `scan_orchestrator.py` reject baseline | **✅ 해소(c88d323)**: writer written_symbols 노출 + reject 캡처를 write 후 실기록 기준으로 재배치 | ✅ |
| ~~D~~ | `kis_credit_provider.py` | **✅ 해소(c88d323)**: 파서 date-cap(>trading_date 행 drop·라이브 무영향) | ✅ |
| E | `kis_fundamentals.py` | 최신 annual EPS 결측 시 prior year 승격 → SUE-PEAD stale — 🔶 provider 단독 구현은 dangling 판정(2026-07-06·소비=enrich/fundamentals 배선 필요) | ⏳ 다음 스캔측 슬라이스 |
| ~~F~~ | DART as_of | **✅ 해소(c88d323·owner 위임 판정)**: 부정공시 risk 필터만 scan-time 앵커 분리(공개 정보 = look-ahead 아님)·가격/측정은 완료봉 유지 | ✅ |
| ~~G~~ | `specialist_runner.py` | **✅ 해소(c88d323)**: per-engine fail-soft(ENGINE_ERROR vote·family={} 위장 없음 검수 확인) | ✅ |
| ~~H/J~~ | family_score_aggregator | **✅ 해소(c88d323)**: None-skip + 0-100 clamp(risk invert 포함) | ✅ |
| ~~K~~ | `thesis_store.load()` | **✅ 해소(c88d323)**: OSError/UnicodeDecodeError → ThesisStoreError wrap | ✅ |
| ~~L~~ | `entry_decider.py` | **✅ 해소(3150a7c)**: 미인식 trigger fail-CLOSED(raise) | ✅ |
| ~~M~~ | paper_broker 입력검증 | **✅ 해소(3150a7c)**: qty int≥1·LIMIT price finite>0·slippage 500bps sanity 상한 | ✅ |
| ~~N~~ | protective_order_manager.check_all | **✅ 계약 확정(3150a7c)**: 스냅샷 의미 명시 + 부재 심볼 evict(실배선은 여전히 POM 착수 시) | ✅(계약) |

### 11.2 신규 감사 findings (2026-07-05 — §3.2 상세의 등록부 항목화)
| # | 요지 | 심각도 | 귀속 |
|---|---|---|---|
| ~~F1~~ | ~~무인 방어 공백(auto kill 부재)~~ **✅ R2 해소**(루프층 auto-kill·env AUTO_KILL_ON_BREACH 기본 true·breach→activate→next-tick read 왕복·해제 수동) | ~~S1~~ | §4-A3 R2 |
| ~~F2~~ | ~~primary[0] 단일 소비·스윙 EOD 탈취~~ **✅ R1-① 해소**(select_primary_playbook 16사이트·2026-07-05) + 확장 스윙 style-flip 도 union 파생으로 폐쇄(S05 검수) | ~~S2~~ | §7 |
| ~~F3~~ | ~~live/shadow 이중 엔진 발산~~ **✅ 해소**: 판정식 8쌍 공통화(R3-s1·1,071케이스 기계증명) + 입력 발산 3건 폐합(R3-s2 e49d205 — L1 세션앵커 분모·L2 D2-net 공유함수·L3 open_buys heat·v3-safety PASS+F1/F2 반영 75938af) + anticipatory 비대칭 = inert 증명(Wave-2b 분석 — 부분청산 틱 price≥entry+1R>structure_lo→HOLD) | ~~S2~~ | §4-A1 |
| F4 | submit측 브로커 추상화 — 🔶 R5 슬라이스 1 ✅(3150a7c): BrokerOrderClient Protocol(안전 계약 docstring — 예외 2형·reconcile 의무·OrderGateError 불변식)+order_loop 타입 주석 교체(런타임 0). 잔여 = OrderAck/org_no 중립화·US 구상 어댑터·kis_feed 등 3모듈 실승격(us_flow U5 귀속) | S2→S3 | §4-A2 |
| F5 | 학습 폐회로 미폐합 — 🔶 도구 완비(R4 캘리브레이션 리포트 생성기)+첫 실행 ✅(2026-07-06·전 전략 HOLD n<30)·실폐합 = 표본 후 첫 레지스트리 갱신 사이클(11 plan §④) | S2 | §4-A4 |
| ~~F6~~ | ~~단일시장 가정·KRW baking~~ **✅ 해소(재정의 스코프·R6 298825e)**: 세션/tz SSOT 우회 소거·Market enum US·캘린더 옵션 표면·live_boot market env. 비-목표 = KR-내부 `*_krw` rename(근거 §12 R6 행 — US 는 U2 독립 계약) | ~~S2~~ | §4-A5 |
| ~~F7~~ | ~~regime 이원화·board 입력 미전달~~ **✅ 해소(e887e10·owner 결정 A)**: KrxBoardContextProvider(pykrx 지수 1001/2001+시장 flow — KIS 는 264봉 요건 미충족이라 mechanism 교체) 배선으로 dormant builder 가동·confidence 1/7 고정 해소. 역할 분리 확정 = kospi_regime(실효 SSOT·conviction 소비) / board context(soft cohort 층화축·provenance) — 소비 승격은 표본 후 | ~~S3~~ | 03 plan |
| ~~F8~~ | ~~exit_reason breakeven/trail 미구분~~ **✅ 해소(3150a7c)**: BREAKEVEN_STOP_HIT additive(INITIAL_RISK∧stop>initial 만 — 구 라벨 무재해석·alpha-excluded 아님) | ~~S3~~ | 10 plan |
| ~~F9~~ | ~~thesis_classifier 매핑 레지스트리 파생 밖~~ **✅ R1-③ 해소**(StrategySpec.thesis_type 파생·값 EQUAL AST 기계증명·커버 가드 4조건·2026-07-05) — 잔여 dead row 어휘 개정은 13 plan 백로그 | ~~S2~~ | 13 plan |
| ~~F10~~ | ~~ENRICH 드리프트 무가드~~ **✅ 해소(e0ddae1)**: registry ENRICH ↔ ENRICH_RUNNERS 1:1 커버 가드 | ~~S3~~ | 02 plan |
| F11 | 라이브 reject 판정 EOD-only 오염 basis | S2 | 11 plan |
| F12 | inert 훅 — 🔶 manage 실값 7/9 + S03d 개방 + **S08 개방 ✅(e0ddae1 — catalyst 인프라·AB-0004 해소)**. 잔여 = S08 manage 값(유형별 shadow 표본 후 — 반대방향 유형이라 중도보간 기각)·**time_stop 미배선**(09 plan·AB-0003) | S2→S3 | 13/09 plan |
| F13 | 잔여 2/10 — a kill ✅lock·b anticipatory **✅inert 증명**(Wave-2b)·c 정렬 ✅(c88d323)·d shim repoint ✅(3150a7c·실승격 3모듈 R5 잔여)·e timeout ✅(주석 정직화 — 프로덕션 15s 기실존)·f 공휴일 스캔 ✅(c88d323)·g breadth ✅(c88d323)·h theme_cluster **✅소비자 생김**(S08 classify_catalyst_type 재사용)·**i family_scores = ✅ owner 결정 B(2026-07-06): 활용 채택** — 質축(family 대표점수)×타이밍축(scout_score) 2축 후보평면(7/4 구상)의 그릇으로 승격. **착수 게이트 = cohort 표본 2~3주**(가중 설계를 표본으로 — 04 plan 백로그 등재)·**j factor_snapshot reader = ⏳ 데이터 게이트**(A4 폐회로) | S3 | 각 stage plan |

---

### 11.3 결함 ↔ 로드맵 매핑 (한눈 인덱스 — owner 요청 2026-07-06)

> 위 11.1/11.2 상세 행의 시각 인덱스. 상태 = ✅ 해소(커밋) / 🔶 부분(잔여+게이트) / ⏳ 게이트 대기.
> 이 표가 전부 ✅ 가 되면 등록부 소진 = 잔여 위험 0 수렴(원칙 §B).

| 결함 | 요지 | 해소 트랙 | 상태·증거 |
|---|---|---|---|
| F1 | 무인 방어 공백(auto-kill) | **R2** 안전 거버너 | ✅ R2 커밋 |
| F2 | primary[0] 스윙 EOD 탈취 | **R1-①** sleeve-aware primary | ✅ 07-05 |
| F3 | live/shadow 이중엔진 발산 | **R3** 결정핵(s1 판정식+s2 입력 3건) | ✅ e49d205+75938af |
| F4 | submit 브로커 추상화 부재 | **R5** Protocol(s1)→us_flow U5(어댑터) | 🔶 s1 ✅ 3150a7c·잔여=U5 |
| F5 | 학습 폐회로 미폐합 | **R4** 캘리브레이션 | 🔶 도구+첫실행 ✅·실폐합=표본 n≥30 |
| F6 | 단일시장·KRW baking | **R6** market 정화(재정의 스코프) | ✅ 298825e |
| F7 | regime 이원화·board dormant | owner 결정 **A**(배선) | ✅ e887e10+22f142b |
| F8 | exit_reason be/trail 미구분 | 트레이더측 F-wave(Wave-2b) | ✅ 3150a7c |
| F9 | thesis 매핑 레지스트리 밖 | **R1-③** | ✅ 07-05 |
| F10 | ENRICH 드리프트 무가드 | S08 슬라이스 동승 | ✅ e0ddae1 |
| F11 | 라이브 reject EOD-only basis | 분봉 forward provider(데이터 계층) | ⏳ 데이터 게이트 |
| F12 | inert 훅(manage/stop/time_stop) | **R1-②**(7/9)+S03d+S08 개방 | 🔶 잔여=S08 값(표본)·time_stop(AB-0003) |
| F13-a | shadow kill 미참조 | R2-a by-design lock | ✅ 결정 |
| F13-b | anticipatory 비대칭 | Wave-2b 분석(inert 증명) | ✅ 분석 해소 |
| F13-c | candidate_types[0] 미정렬 | 스캔측 F-wave | ✅ c88d323 |
| F13-d | shim 상향 import | Wave-2b repoint(실승격 3모듈=R5/U5) | ✅ 3150a7c(잔여 U5) |
| F13-e | KIS timeout | Wave-2b(프로덕션 15s 기실존 확인) | ✅ 주석 정직화 |
| F13-f | 공휴일 스캔 blind | 스캔측 F-wave(캘린더 배선) | ✅ c88d323 |
| F13-g | premarket breadth 오탐 | 스캔측 F-wave | ✅ c88d323 |
| F13-h | theme_cluster dormant | S08 유형 분류가 소비자화 | ✅ e0ddae1 |
| F13-i | family_scores 죽은 계층 | owner 결정 **B**(질축 활용·04 plan) | ⏳ cohort 표본 2~3주 게이트 |
| F13-j | factor_snapshot write-only | **A4** 학습 폐회로(reader) | ⏳ 데이터 게이트 |
| §11.1-1 | KOSDAQ outage 둔갑 | 스캔측 F-wave(per-submarket floor) | ✅ c88d323 |
| §11.1-C2 | reject baseline pre-write | 스캔측 F-wave | ✅ c88d323 |
| §11.1-D | credit lookahead | 스캔측 F-wave(date-cap) | ✅ c88d323 |
| §11.1-E | fundamentals stale EPS | 다음 스캔측 슬라이스(enrich 배선 필요) | ⏳ 배선 잔여 |
| §11.1-F | DART risk fail-open | 스캔측 F-wave(scan-time 앵커) | ✅ c88d323 |
| §11.1-G | specialist 예외=스캔 사망 | 스캔측 F-wave(fail-soft) | ✅ c88d323 |
| §11.1-H/J | family_score crash/clamp | 스캔측 F-wave | ✅ c88d323 |
| §11.1-K | thesis_store 예외 누출 | 스캔측 F-wave | ✅ c88d323 |
| §11.1-L | entry fail-OPEN | Wave-2b(fail-CLOSED) | ✅ 3150a7c |
| §11.1-M | paper_broker 검증 | Wave-2b | ✅ 3150a7c |
| §11.1-N | POM 계약 모호 | Wave-2b(스냅샷 계약+evict) | ✅ 3150a7c(실배선=POM 착수 시) |

**집계(2026-07-06 마감)**: 33건 중 ✅ **26** · 🔶 3(F4·F5·F12 — 전부 게이트 명시) · ⏳ **4**(F11·
F13-i·F13-j·§11.1-E — 데이터/표본/배선 게이트). owner 미결정 항목 = 0.

## §12. 로드맵 + 모델 티어 작업 분배

> 원칙: 비용 우선 3-티어(대표님 2026-07-04) — 고난도 사고=Fable / 일반 구현·분석=Opus / 대량 기계작업=Sonnet.
> 각 슬라이스 = 자료조사→계획→구현→검수(자체 스택·정직 표기)→보완→재검수. 거동보존 우선.

### 진행 현황 (2026-07-06 마감 기준 — 각 트랙 상세 근거는 STATUS 커서·§11.3)

| 트랙 | 상태 | 완료 내용 / 잔여 게이트 |
|---|---|---|
| R1 전략 채우기 | ✅ **완주** | 실값 7/9(S01~S07)+S03d 디텍터+S08 개방 = 9/9 전략 생존 + F2/F9 해소 + A-1 공급 확충(Connors/QS/52주고). 잔여 값(S03d·S08 manage) = shadow 표본 게이트 |
| R2 안전 거버너 | ✅ 완료 | auto-kill·heat cap·arm_breakeven (F1 폐쇄·실자본 게이트 1순위) |
| R3 결정핵 SSOT | ✅ **완주** | s1 판정식 8쌍 공통화(1,071케이스 기계증명)+s2 입력 3건(L1 앵커·L2 D2-net·L3 open_buys heat) — F3 폐쇄 |
| R4 학습 폐회로 | 🔶 도구 완비 | 캘리브레이션 리포트 생성기+첫 실행 ✅. **실폐합 = 표본 n≥30 후 첫 레지스트리 갱신 사이클** |
| R5 브로커 어댑터 | 🔶 s1 완료 | BrokerOrderClient Protocol+안전 계약 6조(런타임 0). 잔여 = OrderAck 중립화·US/토스 구상 어댑터(→U5/R9) |
| R6 market 정화 | ✅ 완료 | 재정의 스코프(세션 SSOT·enum US·캘린더 표면·env — `*_krw` rename 기각 근거 아래 행) |
| R7 운영 표면 | ✅ 완료 | shadow 전이 푸시·/pnl Gen2·거버너 노출 계약·strategy 축·일일 digest(16:20 launchd) |
| R8 us_flow | 🔶 이론 골격 | TR 전량 공식 확정(V2 매도 TR 오류 판정)+rate 확정+도달성 probe 3/3. **코드 골격 = probe ①②(미장 개장+해외 모의계좌 리그 선택=owner 액션) 게이트** |
| R9 토스 실거래 | ◻ | shadow 성과 + 실자본 게이트(§10) — 설계상 대기가 정답 |
| 상시 §11 등록부 | 26/33 ✅ | §11.3 인덱스: 🔶3(F4·F5·F12)·⏳4(F11·F13-i/j·E) — 전부 게이트 명시·owner 미결정 0 |

**▶ 현재 위치(2026-07-06 저녁 갱신)**: **US 설계 착수 관문 통과** — ①owner 재정의(모의투자 전면
배제 → US 도 shadow-first·R8 모의계좌 게이트 소멸) ②KR 최종 통합검수 2기 양축 PASS("US 착수 차단
결함 0"·반영 3건 = heat 틱내 grow·entry 가드·catalyst 저널 동결) ③US 데이터 축 확정(분봉 이력
HHDFS76950200·시세원 = KIS 해외 단독·토스 = 스코프 결함 S2 로 보조만).
다음 = ①**us_flow 설계 재편(shadow-first 판) 착수** ②KR 병행 관측(cohort 표본 → R4 실폐합·전략 값·
F13-i) ③time_stop 배선(AB-0003) ④미장 개장 probe(KIS 해외 시세 지연 등급·토스 rate).

| 순서 | 트랙 | 내용 | 게이트 | 모델 |
|---|---|---|---|---|
| R1 | **KR 전략 채우기(현행 계속)** | S01~S08 카탈로그(prior-first)·F2 sleeve-aware primary·inert 훅 실값 채움(F12) | 없음(shadow) | 설계 Fable·구현 Opus·검수 Opus↑ |
| R2 | **안전 거버너(§4-A3)** | auto kill·heat cap·arm_breakeven — F1 폐쇄 | order-path 검수 최상 | 설계 Fable·구현 Opus |
| R3 | **결정핵 SSOT(§4-A1)** | shadow/live 미러 3종 공통 함수 추출(byte-identical 슬라이스) | 거동보존 기계증명 | 설계 Fable·구현 Opus·기계증명 Sonnet |
| R4 | **학습 폐회로(§4-A4)** | cohort→prior 캘리브레이션 절차·factor_snapshot 판정 | 표본하한 | Opus |
| R5 | **브로커 어댑터(§4-A2)** | submit Protocol·식별자 일반화·kis_order_client co-locate | order-path 최상 | 설계 Fable·구현 Opus |
| R6 | **market 정화(§4-A5)** | **스코프 확정(2026-07-06 Fable 판정)**: ①세션/tz SSOT 우회 리터럴 소거 ②Market enum US additive ③weekday-only 3곳 캘린더 옵션 주입 ④live_boot market env 승격. **비-목표 = `*_krw` 565건 rename 기각**(두 시스템 데이터/계약 분리·공유 커널은 이미 스칼라-중립·rename 은 D7/저널 하위호환만 파괴 — US 계약은 U2 에서 신설). KR byte-identical | 횡단 일괄(반쪽 금지) | 설계 Fable·구현 Opus |
| R7 | **운영 표면 정비(신설 2026-07-05)** | ①텔레그램 알림 재설계(현행 엉망 — owner 평가·다파일)·②대시보드 정비. 이번 감사 범위 밖(out_telegram/·dashboard/ 미감사) → **착수 시 상태 감사 선행** 후 재설계. AB-0005(Discord ops·예약 브리핑)와 합류 검토 | 없음(관측·통지 = trade-inert) | 감사 Opus·설계 Fable·구현 Opus·기계작업 Sonnet |
| R8 | **us_flow 구축(§9)** | probe 5건 → us_flow stage 설계 → 스캐너→shadow → 주문경로(postmortem 요건) | R5·R6 선결 + probe | 설계 Fable·조사 Opus·구현 Opus |
| R9 | **토스 실거래 승격 검토** | 토스 어댑터(R5 Protocol 구현)·rate/약관 실측 | shadow 성과 + 실자본 게이트(§10) | Fable |
| 상시 | 잔재 결함 소진 | §11 등록부(G 우선·owner 항목 승인 대기) | 항목별 | Sonnet/Opus |

**Sonnet 상시 위임**: 문서 동기화·stale file:line 갱신·구조 시각화·대량 rename/재배선·기계증명 스크립트.
**Fable 전속**: 이 지도의 개정·아키텍처 판정·리스크 모델·비가역 결정·us_flow 골격.

**이벤트 기반/병렬화 판정(§3.1 재확인)**: 현 폴링 유지. 재검 트리거 = KIS/토스 웹소켓 실사용 도입 시
(그때 결정핵 SSOT(§4-A1)가 완성돼 있으면 전환 비용이 어댑터 계층에 국한된다 — 지금 A1을 하는 이유).

---

## §13. 문서 규약 + 흡수·삭제 기록 (2026-07-05 재편)

**새 체계 (이번 재편 이후)**:
- `flow/system_flow_map.md` = **유일한 최상위 최종설계**(이 문서). 시스템 전체 지도·불변식·감사·로드맵.
- `flow/NN_stage/plan.md` = stage 세부 설계·구현현황·잔여(구 plan/ 디렉토리 통합) ·
  `flow/NN_stage/research.md` = 자료조사 근거·출처·prior 검증도(구 research/ 통합).
- `flow/13_strategies/S##_*/` = 전략별 research→plan→result 3단 유지(대표님 기록 계약 2026-07-02).
- `us_flow/plan.md`·`us_flow/research.md` = US 시스템(§9의 세부).
- 갱신 규율: 관통 계약·불변식·로드맵 = 이 문서만 / stage 세부 = 해당 plan.md만(중복 서술 금지·포인터로 연결).
  구현 완료 시 ◻→✅ 마킹은 검증 출력 인용과 함께.

**흡수·삭제 기록 (git 이력 보존 — 복원 필요 시 이 커밋 직전)**:
| 구 문서 | 흡수처 |
|---|---|
| flow/00_OVERVIEW.md | §0~§6·§13(뼈대 지도→§2·골든 불변식→§5·§8 관통→§6·워크플로우→각 plan.md) |
| flow/MULTI_SLEEVE_BOOK.md | §7(불변식 9·확정 결정·메커니즘 요지) + 13_strategies/plan.md·research.md(상세·출처) |
| flow/DATA_LIFECYCLE.md | §8(현행) + 10/11 stage plan.md(D별 상세) |
| flow/ATTENDED_PROGRAM.md | §10(순서·공유 계약·체크리스트) |
| flow/MIGRATION.md | §11.1(deferred 결함 12건 승계) — 이관 자체는 12/12 완료된 역사(git 이력) |
| flow/11·12 README(포인터) | 해당 stage plan.md로 승격 |

**검증 명령(이 재편의 DONE EVIDENCE)**: `test -f flow/system_flow_map.md` · 삭제 파일 잔존참조 grep 0 ·
`git diff --stat` 문서-only · `.venv/bin/pytest tests/ -q` baseline 무변(코드 무접촉 증명).
