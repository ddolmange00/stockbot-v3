# us_flow — 미장 독립 시스템 구축 plan (2026-07-12 신 세계관 재기준)

> **2026-08-23 활성 선언(owner 지시):** *"미장 배선도 다 마무리. 국장 그 이상으로 꼼꼼하게 데이터
> 수집·분석·점수화. 나스닥 전종목·변동성 — 수익 실현에는 미장이 더 핵심. 완성시키고 돌려서 데이터
> 쌓자."* — 아래 "보류 트랙" 서술은 그 시점 사실이고, 현재 US 는 **활성 완성 트랙**이다(단 U5/U6
> 실주문·실자본 잠금은 불변). 당일 캠페인 = 아래 **§U7**.
>
> **2026-07-19 상태 정정:** 이 문서는 `PHASES.md` 현재 Phase 1과 별개인 보류 트랙이다.
> U1~U5 관련 코드는 `us_trade/`에 존재하지만, 코드 존재를 완료나 실자본 준비로 판정하지 않는다.
> 현재 저장소에는 US launchd 운영 배선이 없고 U5의 owner-gated 실계좌 probe·재시작 복원 검증이
> 닫히지 않았으므로 **US live는 잠금**이다.
>
> 근거 = `us_flow/research.md`(§1 북극성·§7 KIS 해외 API 사실·§11 V2 postmortem·§13 probe).
> 이 문서 = US 별도 트랙의 구축 순서·계약. 아래 U2→U3 문구와 미완 표기는 당시 계획 원문이며,
> 현 구현 상태는 [`README.md`](README.md)와 각 계층 README를 우선한다.
> 구판(2026-07-05·engine/·shared/·R5/R6 게이트 전제)은 git 이력 — 2026-07-12 S0~S7 재설계 완주로
> 전면 재기준: 커널 실사(researcher) 결과 **구 게이트는 사실상 충족**됐다(아래 §1).

---

## §0. 확정 결정 (owner 2026-07-05 · 2026-07-12 재기준 주석)

- **독립 시스템**: KR과 프로세스·데이터·스케줄 분리. "공유 = 커널만" = US 실행 계층은 `trade/shared`
  (기저 커널)만 import — trade 코어 9계층과 상호 import 0(경계 = test_layer_boundary 확장으로 기계 강제).
- **가동 시간**: 미장 정규장 = KST 22:30~05:00(서머·표준시 23:30~06:00 — ET 앵커·zoneinfo). KR과 직교.
- **브로커**: KIS 해외주식 API — auth/transport **재사용 확정**(tr_id 파라미터·base_url config, 실사 A).
- **롱온리**(강제) · **limit-only 진입**(강제) · **prior-first + shadow-first**(모의투자 트랙 배제 —
  research §13 배너·probe ①② = 실거래 전환 시점 이월).
- **V2 주문 코드 직이식 금지**(postmortem §11 — PENDING 오해석 churn -15.9% 사고).

## §1. 구 착수 게이트 재판정 (2026-07-12 커널 실사 — researcher·file:line 실증)

| 구 게이트 | 신 세계관 판정 | 근거 |
|---|---|---|
| R5 브로커 어댑터 | **✅ 사실상 충족** — `BrokerOrderClient` Protocol 실재(execute/broker_order_client.py:57·안전계약 6종)·order loop 이 Protocol 에 타입됨. US = 동 Protocol 준수 어댑터 신설만 | 실사 A |
| R6 market 정화 | **부분 충족** — `market_trading_date(market)` 파라미터화·candidate `MARKETS`에 US 이미 유효(candidate_schema.py:23). 미충족 = 세션(KR 하드코딩)·tick(kr 전용 6소비처)·cost(KrCostModel만) → **U1 신설 3종이 곧 잔여분** | 실사 B·C·D |
| U0 probe 5건 | **비차단** — ③ rate limit 해소(공식 20/s·2/s)·①② 실거래 전환 시점 이월(shadow-first)·④ Alpaca = owner 수동·⑤ = ④+정규장 선결 | research §13 |

**재사용 그대로(신규 0)**: ~~tranche_plan·risk_sizer(FX 참조율 기존재)·entry_decider 순수 수학~~ ·
candidate 계약·측정 저널 스택 · kis transport/auth · BrokerOrderClient Protocol.
> ⚠️ **U4 실사 반증(2026-07-12 — us_flow/entry/research.md)**: ①ShadowBook "재사용(tick_fn 주입)"은
> **존재하지 않는 seam 전제**(tick_fn grep 0건·코어 8계층+kr_tick/cost_model 결합 = 경계 양립 불가) →
> US shadow 는 **미러 신설** ②tranche_plan·risk_sizer(+limit_reaper)는 순수 실증 → **trade/shared/quant
> 승격 완료**(2026-07-12 — KR/US 단일 SSOT·43참조 일괄 갱신) ③entry_decider "순수 수학" = FALSE(entry/
> risk 결합 — 미러) ④risk_sizer "FX 참조율"은 KR tier 환산 상수(US FX 피드 아님 — tier 경계 param 주입)
> ⑤BrokerOrderClient Protocol 은 trade.execute 소속 = U5 에서 승격/미러 필요(플래그).

## §2. 구조 (신 세계관 명명 — 구 us_engine/us_shared 폐기)

```
trade/shared/          ← 기저 커널(시장-파라미터) — US 확장 3종이 여기 들어감(us_session·us_tick·us_cost_model)
us_trade/              ← US 실행 계층 신설(top-level·KR trade 코어와 상호 import 0·trade/shared 만 소비)
  observe → strategy → entry → risk → execute → manage → learn → infra   (KR 계층 미러·필요분만)
data/us/{state,ledger,learning,observe}   ← paths.py make/root 확장(F — root-override 패턴 기존재)
launchd com.stockbot.us.*                 ← KR과 분리 스케줄
```

- **env(재기준·실사 E)**: KIS 해외 = 국내와 **동일 appkey/계좌**·TR_ID/경로만 상이 → US 프로세스는
  `KIS_*` + `TraderEnvGuard` **재사용**(구판의 US_KIS_* 네임스페이스 전제 폐기 — 별도 US 브로커 계좌
  도입 시에만 병렬 가드 신설). "한 프로세스 한 종류 KIS 키" 규칙(security.md)과 정합: KR/US = 별도
  프로세스·각자 env 로드·시간 직교.

## §3. 구현 순서 (슬라이스 — 각각 자료조사→구현→검수)

| # | 슬라이스 | 내용 (최소 파일 — 실사 권고) | 게이트 |
|---|---|---|---|
| **U1 ✅** | 커널 확장 3종 + US 골격 | ①`trade/shared/us_session.py`(ET 앵커·DST·프리/정규/애프터 phase·단축장 — TradingDayCalendar Protocol 재사용) ②`time_utils.MARKET_TIMEZONES += US` ③`trade/shared/utils/us_tick.py`($ 소수·서브페니 — tick 을 market seam 으로) ④`trade/shared/quant/us_cost_model.py`(SEC fee·FINRA TAF — 요율 1차출처 조사 동반) ⑤`paths.py` data/us 루트 ⑥`us_trade/` 패키지 골격 + 경계 테스트 | **없음(착수 가능)** |
| **U2 ✅** | 데이터/캘린더 | ①`trade/shared/us_calendar.py`(NYSE 규칙 캘린더 — Rule 7.2 관측·computus·단축장 3조건·ad-hoc override) ②`us_trade/observe/providers/kis_us_quote_feed.py`(현재가/일봉/분봉 3TR — 공식 verbatim·EXCD 시세계 NAS/NYS/AMS) ③`us_trade/observe/us_market_clock.py`(phase·완료 거래일 배선). 완료 설명 = `us_flow/observe/README.md` | U1 |
| **U3 코드 존재** | 스캐너 v1 | `us_scan_runner`→유니버스→gate→scout→후보 쓰기 | 운영 스케줄·실측 잔여 |
| **U4 코드 존재** | shadow 매매 | 독립 `UsShadowBook`·US 시나리오/전략·shadow runner | 성과 폐회로·무인 운영 잔여 |
| **U5 substrate 존재** | 주문경로 | US KIS client·OSM·fill reconcile·churn·cash ledger·kill·order runner | probe·재시작 복원·운영 검증 잔여 |
| **U6 잠금** | 실자본 검토 | shadow 성과 + 점화 체크리스트 US판 | owner 게이트 |
| **SU-6 α ✅** | 미장 종목분석 심화 | 포지셔닝 카드화·13F QoQ·Form4/13D/G·실적 이벤트 완료. 보유키 확대(β)·유료 γ는 미착수. 세부=`us_flow/observe/plan.md` §SU-6 · 사실=`us_flow/observe/README.md` | β 별도 우선순위 · γ owner 승인 |
| **SU-7 🟨** | 무료 정본 7축 확장 | 7축 수집·DB·LLM·US Desk·공식 bulk 실적재·AAPL/PFE 실분석 완료. 세부=`us_flow/observe/plan.md` §SU-7 | Grok 외부검수만 Browser Bridge 연결 대기 |

### U4.1 — US LLM producer·독립 비교 book Implementation Plan (2026-08-09)

> **For agentic workers:** 이 계획은 `/executing-plans`(이 데크)로 태스크 단위 실행한다. Steps use
> checkbox (`- [ ]`) syntax for tracking. 구현 주체는 lead — 기계적 반복 작업만 `coder` 위임하며,
> 서브에이전트는 탐색·검증·병렬 기계작업만 수행한다.

**Goal:** 최신 US 후보와 공유 US CompanyAnalysis를 exact join해 local LLM 승인 manifest를 자동 발행하고,
LLM_SELECTED/DETERMINISTIC_BASELINE/ELIGIBLE_NOT_SELECTED를 동일 시세·독립 자본으로 병행한다.

**Architecture:** US candidate root(`data/us/observe`)와 shared CompanyAnalysis root(`data/observe`)를 명시적으로
분리한다. Advisor는 executable seed가 있는 전 후보를 12개씩 심사하며, 하나의 atomic manifest에 selected와
exact comparison universe를 함께 봉인한다. US tick은 후보·시세를 한 번만 읽어 세 book에 fan-out하고
관심종목 effect는 운영 selected book만 소유한다.

**Tech Stack:** Python 3.13, local Ollama, existing `UsShadowBook`, shared comparison arm contract, pytest.

#### Task 1 — US fact sheet·plan producer

**Files:** Create `us_trade/application/us_trader_advisor.py`; modify
`us_trade/infra/us_shadow_approval.py`, `tests/unit/test_us_shadow_approval.py`; create
`tests/unit/test_us_trader_advisor.py`.

**Interfaces:**

```python
prepare_us_shadow_plan(settings: Settings, *, now: datetime, generate_fn=None) -> UsPlanReport
deactivate_us_shadow_approval(state_dir, *, now: datetime, reason: str) -> dict[str, Any]
```

- [x] 최신 unexpired US candidate만 읽고 executable seed·LIVE analysis가 있는 행과 분석 대기 행을 분리한다.
- [x] 분석이 없으면 shared `data/state/analysis_jobs`에 symbol/candidate 기반 멱등 US job을 제출하며,
  shared `data/observe/company_analysis` 결과만 승인 입력으로 읽는다.
- [x] 25개 eligible fixture를 12/12/1 batch로 전수 심사하고 candidate/scan/bar, analysis revision/PIT,
  strategy/scenario/sizing/expiry를 plan에 고정한다.
- [x] 모델 실패·계약 위반·manifest 검증 실패 시 이전 승인을 inactive manifest로 교체한다.
- [x] advisor/approval 단위 테스트를 통과시킨다.

#### Task 2 — US selected/baseline/non-selected 독립 실행

**Files:** `us_trade/infra/us_shadow_approval.py`, `us_trade/infra/us_shadow_runner.py`,
`tests/unit/test_us_shadow_approval.py`, `tests/unit/test_us_shadow_book.py`.

**Interfaces:**

```python
class UsShadowComparisonGate:
    def authorize(self, identity: UsShadowApprovalIdentity, *, now: datetime) -> str | None: ...
    def selection_lineage(self, identity: UsShadowApprovalIdentity, *, now: datetime) -> dict[str, object] | None: ...

@dataclass(frozen=True)
class UsShadowComparisonRuntime:
    arm: ShadowComparisonArm
    book: UsShadowBook
    approval_gate: UsShadowApprovalGateProtocol
```

- [x] manifest exact universe fingerprint와 두 comparison arm의 complement/order/tamper/expiry 테스트를 쓴다.
- [x] 한 candidate parse와 한 quote poll 결과를 세 book에 fan-out하고 각 book의 pending/position/cash proxy/
  journal 경로가 독립임을 검증한다.
- [x] LLM 전부 기권 시 selected=0, baseline>0, non-selected=baseline이고 비교 book 장애가 다른 book을
  막지 않는지 검증한다.
- [x] 관심종목 promotion/removal은 selected 운영 book에서만 발생하고 비교 arm은 effect 0임을 검증한다.

#### Task 3 — 단일 runner 배선·완료 게이트

**Files:** `trade/infra/runner.py`, `us_trade/infra/us_shadow_runner.py`, `us_flow/README.md`,
`aibrain/state/STATUS.md`, `CLAUDE.md`, `tests/unit/test_runner.py`.

- [x] `TRADE_MODE=shadow`에서 stop-aware US shadow daemon을 하나만 시작하고 live mode·dry-dispatch에서는
  시작하지 않는 테스트를 추가한다.
- [x] closed session idle, 재시작 book 복구, producer retry, quote 1회, order call 0을 통합 검증한다.
- [x] KR/US targeted pytest→전체 pytest→Ruff→import smoke→aibrain→diff check를 통과시킨다.
- [x] live 주문·env·프로세스 재기동·commit/push는 수행하지 않는다.

## §U7. 미장 완성 캠페인 (2026-08-23 — owner 지시 "국장 이상" · 정찰 2팀 + coder 9 + lead 통합)

정찰 전수(스캔·섀도우·신호층 / 데이터·분석·점수화)로 갭 G1~G13·P0~P3 를 확정하고 당일 수리·배선했다.

**핵심 적발**: ①**US 섀도우 진입 0 의 근본원인 = advisor 의 `data_quality != "OK"` 전-파일 폐기**
(6,174 yfinance 벌크는 구조적으로 항상 WARN — 실물 후보 16파일 전량. 8/10부터 "조용한 0")
②테스트가 실 `data/us/ledger/live/` 에 가짜 체결 188행을 오늘까지 누적(SC-0 쌍둥이)
③횡단면 점수화가 가격축뿐(밸류·퀄리티 0) ④신호층·counterfactual 스탬프 US 무배선.

**완료 슬라이스**:
- **G1** advisor WARN 수용(후보는 이미 품질 게이트 통과분·stale∩후보 서로소 실증) + 거부 사유
  카운트 표면화 + 러너 로그 각인 — 실물 probe: 후보 선택 0→21종·분석 잡 자동 제출 개시.
- **G11** 실원장 오염 봉쇄 — 테스트 tmp 주입 12곳·conftest 예방형 write-가로채기 tripwire
  (`data/us/{ledger,state}`)·오염 파일 `_quarantine` 격리(바이트 보존)·sha 대조 재발 0 증명.
- **A2** US 유니버스 일봉 원장 신설(`us_ohlcv_history_store` — 스캔 write-through·신규 콜 0·
  PIT 완료봉만·불변 원장·634KB/일·열화 패스 백필 상한 1) + 스캔 러너 소비 배선.
- **US-1 횡단면 펀더멘털 스크린 신설(이 절이 계약 등재처)**: `sec_facts_store`(compact TTM 캐시
  ~2KB/심볼·crash-safe 재개·`--max-seconds` 예산) → `us_core_screen`(E/P·B/P·GP/A·quality·
  momentum 12-1 — 섹터 내 percentile·KR `CoreScreenSnapshot` additive market="US" 확장·KR 직렬화
  byte-identical) → `us_core_screen_forward`(**판정 계약 사전 등록 = +21거래일 NEXT_OPEN rank-IC**·
  정산 미구현 명시) → 워커 슬롯 2(`desk-us-facts-bulk`·`desk-us-core-screen`) → `/api/us/screen`.
  TTM = 직전FY+당기누적−전년동기누적(10-Q Q4 부재) · PIT = period_filed(TTM 앵커 기간 최신 접수일).
- **신호층 US 대칭**: 심볼 풀 178→204(US 관심종목·후보·북 3소스)·market 각인(UNKNOWN 발행 보류)·
  발행/정산 시장별 캘린더 분리(KR=XKRX·US=NYSE)·US 종가 정산(`UsMarketOhlcvStore`)·죽어 있던 US
  기준가 레인 배선(quote_poll US mark overlay·stale 제외)·저널 상한 6,000. 어댑터 판정: ownership=
  Form4 부호 성립·flow=`US_NO_INVESTOR_FLOW_PRIMARY` 정직 부재·derivative=KR 표면 등록집합 제약.
- **G7·G9·G10** 섀도우 안전·측정: counterfactual 스탬프 DI(합성 루트 = runner.py — us_trade 계층
  경계상 직접 import 불가)·kill 판독(신규 진입만 차단·청산 불변)·이벤트 임박 보류(+세션 폴/체결
  분리로 reap 생존) — 실 KR 생산자 주입 테스트로 관통 실증.
- **G8** 관리 사다리 KR 파리티: TP1 1.0R/40%·본전 래칫·TP2·trail 1.0R·우선순위 격자·스톱 3분기
  verbatim 복사 — 폴 해상도 제약은 전부 보수 방향 강등(판정표 = 구현 보고), leg 단위 비용 계상.
- **B10** US 베타·변동성: SPY 일봉 캐시(KIS·`us_index_history`) + `_benchmark_for_symbol` US 분기
  — 6필드 결손 해소(하드코딩 None 제거).
- **A6** 관심종목 US 뉴스: Finnhub company-news 배선(예산 KR/US 합산 10/사이클 불변·0건 정직) +
  데스크 "미지원" 하드코딩 폐기.
- 화면: US 스크린 카드·성과 카드 현행화(별도 슬라이스).

**등재 잔여(미구현 — 사유·소유 명시)**:
- [ ] **U7-a 전략 다변화·장중 스캔(G3·G4)**: 실전략 1종(S02)뿐 — S01(GAP_FOLLOW)·S04(INTRADAY_
  MOMENTUM)는 스캔이 그 타입을 생성 못 하고 분봉·프리마켓 소스 미배선. §4 prior-first 재검증
  규율에 따라 **설계 선행 슬라이스**(quant 검수 동반)로 진행 — 야간 급조 금지 판정(lead).
- [ ] U7-b 스크린 유동성 축: `UsMarketOhlcvStore` 에 벌크 bars 판독 API 신설 후 거래대금 축 편입
  (v1 은 스캔 ADV 하한이 소유 — 스냅샷 notes 각인).
- [ ] U7-c forward 정산 구현(+21d 도래 시 — 등록은 가동 중).
- [ ] U7-d 레이더 US 등록: derivative 프록시 등록집합이 KR 표면 관심종목뿐 — surface_export 에
  US 원장 심볼 추가.
- [ ] U7-e macro actual 생산자(BLS 실측치 — 서프라이즈 축 전제. KR 캠페인 공통 잔여).
- [ ] U7-f chandelier·구조 트레일: `us_scenario` 가 진입 ATR·스윙저가를 스탬프해야 배선 가능.
- [ ] U7-g KR tripwire 스레드 갭: 백그라운드 스레드의 실 lock 접근이 경고로 삼켜짐(별건 판정).
- [ ] U7-h shadow deny 대응물: US 는 deny 원장이 없어 이벤트 보류·kill 로 막힌 기회가 tick 요약
  밖에서 구분 불가.
- [ ] **U7-i KR 정산 R 형제 결함(§3-K — S팀 실코드 확인)**: KR shadow 정산 R
  (`shadow_lifecycle.py:5550-5556`)이 동결 계획 R 이라 부분체결 사다리에서 US 에서 수리한 것과
  같은 승자 편향 인플레가 잔존 + 이제 US(실체결 R)·KR(계획 R)의 closed-trade R 단위가 갈렸다.
  측정 연속성 판단이 필요해 별도 슬라이스(임의 수리 금지).
- [ ] U7-j 승인 manifest 에 `degraded_cohort` 1급 키(현재 플랜·advice 에만 — `us_shadow_approval`
  스키마 슬롯 필요) · U7-k 스크린 신규 산출 소비 배선(reader 에 `realized_axis_exposure`·
  `family_row_counts`·equity as-of 투영 + desk `SECTOR_WITH_MARKET_FALLBACK` 태그) ·
  U7-l A13 의 KR 기준가 축 동병 여부 미확인 · U7-m 낡은 교차참조 주석 2건
  (`market_context_builder.py:91` load_us_event_soon 서술·`shadow_lifecycle.py:664` "12키"→14키) ·
  U7-n SEC 스로틀이 프로세스 국소(벌크 자식 프로세스 + 워커 본체 SEC 소비 동시 시 합산 10 req/s
  초과 가능 — 구조상 확인, 실측 미시행).
- 검수·수리 종결(2026-08-24 00:5x): quant 감사 A1(S1)~A16 · safety 감사 S2-1/S2-2/S3-1~10 전건
  [재현→수리→락] 완료(A8 포함 — R 실체결 통일·전량체결 항등 대조군). 잔여 임계 5종(0.4·0.5·0.2 등)
  은 전부 미측정 출발점으로 각인 — 효과 주장은 표본 후.
- **실사고·수리(2026-08-24 02:1x — SEC 403 실차단으로 발견)**: 첫 실가동 실측에서 SEC 스윕이
  전건 403 → 역추적 결과 **전수 pytest 가 실 SEC 전량 스윕을 80분간 발화**(00:27~01:48·4,271심볼
  실수집)한 것이 원인. 근본원인 = `test_portfolio_admission_jobs` 의 `worker.main()` 데몬 차단이
  **이름 열거 6개**(2026-08-06 SU-5 수리 당시 목록)라 이후 신설 슬롯 스타터 전부가 목록 밖 →
  `_start_us_facts_bulk` 실기동(감사 U7-g 스레드 갭·S3-5 스로틀 경고의 실현). 수리 = `_start_*`
  접두 **전수 동적 차단**(열거 누락 클래스 봉쇄·명명 관례 변경 시 fail-loud). 부수 효과: 수집된
  4,271심볼 캐시는 실 SEC 정본이라 유효 — 잔여 1,896심볼은 데일리 스탬프에 따라 다음 KST 일자
  스윕이 재시도(403 은 SEC 임시 차단 — 해제 후 자동 완주). 오늘 추가 SEC 콜 = 0(스탬프 게이트
  실증).

**문서 드리프트 정정**: `flow_V2/PLAN.md` "6,970종목" → 실물 6,175(필터 v3) · 본 문서 헤드
"보류 트랙" → 활성 선언(상단).

## §3-b. U1 잔여 (검수 latent 귀속 — 2026-07-12 quant-reviewer MERGE-OK·S0~S2 0)

| # | latent | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| ① | UsCostModel round_trip_pct = price 필수(KrCostModel drop-in 아님 — slippage_pct만 duck-호환) | 다형 소비 시점에 공통 `CostModel` Protocol 추출 + shadow_lifecycle annotation 갱신 | **U4**(ShadowBook 주입) |
| ② | ~~`TradingDayCalendar.is_open_day`만으론 early_close 정보 소스 없음~~ | ✅ **U2에서 해소** — `UsTradingCalendar.is_early_close_day(date)` 가산 메서드(Protocol 무변경·us_market_clock이 duck-소비) | **U2 ✅** |
| ③ | UsSessionPhase에 개장/마감 경매 구분 부재(KR PRE_OPEN/CLOSING 동형 phase 없음) | MOC/LOC 종가배팅·opening cross 타이밍 배선 시 phase 세분(필요 실증 후 — 선제 추가 금지) | **U5**(주문경로·LOC) |
| ④ | 경계 가드 AST 홀은 U1에서 폐쇄(from-parent import도 수집) — 단 KR `test_layer_boundary.py`는 동일 홀 잔존(parity·실사용 evasion 0) | KR 잔여가 현재도 유효하면 코드 재검증 후 해당 `flow_V2/<layer>/plan.md`와 `flow_V2/PLAN.md` SH 작업에 등록 | Phase 1 |

## §4. 전략 카탈로그 시드 (prior-first 재검증 — V2 직이식 금지)

US-S01 gap-up continuation · US-S02 52w-high pullback · US-S03 ORB(개장 22:30 KST) · US-S04 volume
surge(어닝 D-3 제외) · US-S05 PEAD(Finnhub SUE) — 전부 KR StrategySpec/카탈로그 동형 레지스트리
(firewall pin 동커밋). 후순위: insider buy·13F·WSB buzz(데이터 신뢰도 재검증 후).

## §4-b. SEC 공시 활용 축 (외부 조사 2026-08-12 · KR 대응 = `flow_V2/strategy/plan.md` SH-DISC)

현재 소비 = `data.sec.gov`의 `companyfacts`·`companyconcept`·`submissions`, 13F-HR, Form 3/4/5,
`company_tickers.json`, EDGAR Archives. 갭은 **이벤트 층의 해상도**다.

**1순위 — 미분해 상태의 정보 손실**

- **구현 완료(2026-08-12): 8-K 32개 Item을 전수 등록했다.** `submissions.items`를 정규화하고,
  primary document·첨부에서 Item별 최장 본문 구간을 분리한다. metadata는 Item 존재만, BODY finding은
  해당 본문 내용만 증명하도록 근거 basis를 분리했다. `1.03`·`3.01`·`4.02`는 최근 90일 객관적
  hard block이며, LLM 심사는 계속 받되 selected/baseline/not-selected 세 book에서는 모두 제외된다.

  **현행 item 전수 = 32개 / 9개 섹션**(SEC 공식 CDI `Exchange Act Form 8-K` + `form8-k.pdf` 대조,
  2026-08-12). ⚠️ 널리 인용되는 "22개"는 **2004년 규정(Release 33-8400) 시점** 수치다 — 이후
  `1.04`(Mine Safety) · `1.05`(Material Cybersecurity Incidents, 2023 신설) 등이 추가됐다.

  | 섹션 | item |
  |---|---|
  | 1 · 사업·영업 | 1.01 Material Definitive Agreement 체결 · 1.02 동 해지 · **1.03 Bankruptcy or Receivership** · 1.04 Mine Safety · 1.05 Material Cybersecurity Incidents |
  | 2 · 재무 | 2.01 자산 취득·처분 완료 · **2.02 Results of Operations** · 2.03 직접 채무·부외 의무 발생 · 2.04 채무 가속·증가 트리거 · 2.05 Exit/Disposal 비용 · 2.06 Material Impairments |
  | 3 · 증권·거래시장 | **3.01 Notice of Delisting / 상장유지기준 미달** · 3.02 미등록 지분증권 매각 · **3.03 증권보유자 권리의 중대 변경** |
  | 4 · 회계·재무제표 | **4.01 Changes in Certifying Accountant** · **4.02 Non-Reliance on Previously Issued FS** |
  | 5 · 거버넌스 | 5.01 Changes in Control · **5.02 이사·주요임원 사임/선임·보수약정** · 5.03 정관 개정·회계연도 변경 · 5.04 종업원플랜 거래 일시정지 · 5.05 윤리강령 개정·면제 · 5.06 Shell Company 지위 변경 · 5.07 주주총회 표결 결과 · 5.08 주주제안 마감 |
  | 6 · ABS 전용 | 6.01 · 6.02 · 6.03 · 6.04 · 6.05 (유니버스 무관) |
  | 7 · Reg FD | 7.01 Regulation FD Disclosure |
  | 8 · 기타 | 8.01 Other Events |
  | 9 · 첨부 | 9.01 Financial Statements and Exhibits |

  **실제 제출 빈도**(edgar.tools 집계, 분기 기준 — 2차 출처·`미검증`): 9.01 ~20,100 · 2.02 ~9,400 ·
  7.01 ~6,000 · 8.01 ~5,200 · 5.07 ~4,400 · 5.02 ~3,400. 즉 **파싱 우선순위는 빈도가 아니라
  정보량으로 잡아야 한다** — 최다 빈도인 9.01은 첨부 목록이라 신호가 없다.

  **실증(Lerman·Livnat, 2005-2006 표본)**: item 수가 늘수록 abnormal volume 급증(1개 61% → 5개 이상
  **190%**). 평균 abnormal volume 62%(event)/56%(filing)/60%(사이), volatility 2.8/2.5/2.7.
  최고 변동성 3종 = **1.03 Bankruptcy** · **3.03 권리 중대변경** · **2.02 Results of Operations**.
  당시 22개 중 **7개 item이 filing date 거래량 > event date이고 그 7개 전부 filing date 음(-) 수익률**
  = 경영진이 악재를 미리 흘리지 않는다는 증거. 일부 item은 **30~90일 post-filing drift** 잔존.
  8-K로 공시되는 **Wells Notice**는 3일 CAR **-4.5%**(후속 소송 동반 시, Griffin·Sun 2016).

  ⚠️ **item별 개별 부호·크기는 여전히 `미확인`** — Lerman·Livnat 원문 PDF 2종(archive.nyu.edu ·
  pages.stern.nyu.edu)이 WebFetch·exa 양쪽에서 바이너리 파싱 실패했고, SEC 원문은 WebFetch UA를
  403으로 차단한다(exa는 통과). 확보한 것은 **집계 통계와 최고/최저 변동성 item 지목까지**다.
  item별 표(Table 3~5)는 논문 접근 경로를 새로 찾아야 한다.

  **KR 대응 관계** — 4.01 ↔ `adtServcCnclsSttus` · 4.02 ↔ 정정공시/`accnutAdtorNmNdAdtOpinion` ·
  1.03 ↔ `ctrcvsBgrq`/`dfOcr` · 3.01 ↔ 관리종목·상폐 공시 · 5.01 ↔ `hyslrChgSttus` · 2.06 ↔ 손상차손.
- **NT 10-K / Form 12b-25(지연 제출).** 평균 CAR **-1.03%**, **사유 미기재가 최악 -1.44%**,
  재무곤경 사유 **-2.11%**, ICSOX(내부통제) 사유 -1.28%. 내부통제 중요취약 기업의 **50.9%가 10-K
  지연**. 핵심은 발생 여부가 아니라 **사유 텍스트 분류**다(boilerplate/미기재 → 음, 정당 사유 → 양).
  공매도 잔고가 NT 제출에 **선행 증가**(Dai et al. JCF 2021)라 short interest와 결합 가치.

**2순위 — 관측 전용(측정 후 가중)**

- `SC 13D` — 공시 창(-20,+20) abnormal return **+7~8%, 반전 없음**(Brav et al. FAJ 64(6);
  Bessler et al. 2001-2016 전수). 단 **초과수익 대부분이 공시 전 실현**되고 trigger day(5% 돌파일)가
  실제 사건이다. 지분율이 횡단면 최강 예측변수.
- `SC 13G` — 같은 5% 임계지만 **단순투자 목적이라 13D와 신호 성격이 반대**. 구분 없이 묶으면 오염.
- `Form 4` — 보유 중이나 **routine/opportunistic 분류 없음**(분류에 3년 이력 필요).
- `S-1`/`424B` — 424B의 **cautionary tone 증가 → 이후 낮은 abnormal return**, 할인율과 양의 관계.

**진입 설계에 대한 함의(비타협)**

8-K·13D 모두 **가격 발견의 대부분이 filing 이전에 끝난다**(기관은 event date, 개인은 filing date에
반응 — Zhi Da et al.). 따라서 **filing을 진입 트리거로 삼는 설계는 구조적으로 늦다.** US 공시의
자리는 진입 트리거가 아니라 **①리스크 차단 ②일부 item의 30~90일 post-filing drift**다.

미확인 = 현행 8-K **32개** item 각각의 개별 기대수익 부호·크기는 미대조(실증이 지목한 고정보 item만 열거).
펀드·파생·규제 전용 폼은 유니버스 무관으로 제외.

## §5. 열린 결정 (owner)

- ~~us_engine 패키지 실명~~ → **권장안 확정 제안: `us_trade/` + `data/us/`**(§2 — rename 가역·U1 착수 시 채택).
- ~~US_KIS_* 네임스페이스~~ → **KIS_* 재사용**(§2 env 재기준 — 이견 시 U1 전 지적).
- Alpaca 계정(probe ④ — owner 수동 가입) → 시세 이중화·probe ⑤ 선결.
- **US 표면 통합**: ✅ Desk의 검색·분석·KR/US 분리 스캔·자동/수동 출처별 관심종목·USD 연구
  포트폴리오·통합 자동매매 관측판·shadow 성과까지 연결(2026-08-09). 앱 워커의 PRE/AFTER 스캔
  shortlist는 관심종목이 아니라 시나리오 입력이다. 실제 시나리오가 등록됐지만 D-day 미체결로 끝난
  종목만 `좋은 자리 대기`로 자동 승격되고, 구조 무효화/stale이면 제거한다. 직접 등록은 stale 면제
  수동 출처로 보존된다. `코어·유망주` 분류는 출처와 무관하게 날짜·개별 셋업 실패로 제거하지 않고
  기업 가설의 명시적 붕괴 또는 운영자 제거까지 유지한다.
  US 관심/목표는 `data/us/{state,ledger}`에 격리되고 주문 권한은 0이다. 잔여는
  discord `/scan` US 표시·US 알림 sink와, U4 무인 shadow 운영 증거가 쌓인 뒤의 실주문 후보 전환이다.
- 프리/애프터 매매 범위(v1 권고: 정규장만·시간외 = 관측/게이트 입력).
- 미장 레짐 소스(SPX/QQQ — KIS 지수 TR vs ETF vs Finnhub·research §12-A).

## §6. 주문경로 요건 (V2 postmortem 승계 — 비타협·U5 계약)

1. KIS 해외 주문 상태 전이표 **실측 확정** 후 OSM 정의(PENDING = 합법 상태 — 추정 구현 금지).
2. fill poller = 체결통보 + REST 폴링 이중화(단독 신뢰 금지).
3. ledger reconciliation = KR boot rehydrate 동형(귀속불가 = HALT fail-closed).
4. 반복 주문 차단 = intent 멱등키 + churn 감지(동일 심볼 N회/분 상한).
5. 무인 방어(심야) = daily-loss/DD 자동 kill — KR 대비 상위 요건(선결).
6. **사이징 라이브 게이트(U4 검수 F1 — S0)**: 포트폴리오 gross-notional cap·집계 open-risk cap 은
   U4 에 배선됨 — 추가로 **현금/BP 원장(체결 시 equity 차감)·daily-loss 서킷 없이 실자본 배선 금지**
   (shadow 의 고정-equity 장부는 fundable 하지 않은 노출을 기록할 수 있음 — us_flow/entry/research.md
   §5 P-U4-4·P-U4-6).
