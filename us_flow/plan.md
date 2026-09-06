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
  +5/+21/+63 도래 지평 자동 정산) → 워커 슬롯 2(`desk-us-facts-bulk`·`desk-us-core-screen`) →
  `/api/us/screen`.
  TTM = 직전FY+당기누적−전년동기누적(10-Q Q4 부재) · PIT = period_filed(TTM 앵커 기간 최신 접수일).
- **신호층 US 대칭**: 심볼 풀 178→204(US 관심종목·후보·북 3소스)·market 각인(UNKNOWN 발행 보류)·
  발행/정산 시장별 캘린더 분리(KR=XKRX·US=NYSE)·US 종가 정산(`UsMarketOhlcvStore`)·죽어 있던 US
  기준가 레인 배선(quote_poll US mark overlay·stale 제외)·저널 상한 6,000. 어댑터 판정: ownership=
  Form4 부호 성립·flow=`US_NO_INVESTOR_FLOW_PRIMARY` 정직 부재·derivative=KR 표면 등록집합 제약.
- **G7·G9·G10** 섀도우 안전·측정: counterfactual 스탬프 DI(합성 루트 = runner.py — us_trade 계층
  경계상 직접 import 불가)·kill 판독(신규 진입만 차단·청산 불변)·이벤트 임박 보류(+세션 폴/체결
  분리로 reap 생존) — 실 KR 생산자 주입 테스트로 관통 실증.
  **G10 개정(2026-09-03, owner "비중을 줄이던가")**: `us_macro_event_soon` 전면 보류 →
  `US_EVENT_SOON_SIZE_MULT`(기본 0.5·[0,1] 클램프·0=구 보류) 리스크 예산 축소 진입. 승인 identity
  는 원본 sizing 대조(다이얼 분리 — identity mismatch 실측 후), kill·판독불가 보류와 EXIT-always·
  거버너 상한 불변. 각인 = `entry_gate.entry_size_mult`/`size_dials`. 상세 = `flow_V2/PLAN.md` DK-16.
- **G8** 관리 사다리 KR 파리티: TP1 1.0R/40%·본전 래칫·TP2·trail 1.0R·우선순위 격자·스톱 3분기
  verbatim 복사 — 폴 해상도 제약은 전부 보수 방향 강등(판정표 = 구현 보고), leg 단위 비용 계상.
- **B10** US 베타·변동성: SPY 일봉 캐시(KIS·`us_index_history`) + `_benchmark_for_symbol` US 분기
  — 6필드 결손 해소(하드코딩 None 제거).
- **A6** 관심종목 US 뉴스: Finnhub company-news 배선(예산 KR/US 합산 10/사이클 불변·0건 정직) +
  데스크 "미지원" 하드코딩 폐기.
- 화면: US 스크린 카드·성과 카드 현행화(별도 슬라이스).

**등재 잔여(미구현 — 사유·소유 명시)**:
- [x] **U7-a 전략 다변화·장중 스캔(G3·G4, 2026-08-27)**: 기존 전 유니버스 yfinance 일봉 패스가
  먼저 유동성·품질·횡단면 점수를 만들고, 정규장에만 상위 10종목을 기존 account-less KIS 분봉으로
  보강한다. 09:30 ET 실제 시가와 완성 1분봉(형성 중 최신봉 제외), 5/15분 opening range, `eamt/evol`
  VWAP, 20일 일평균 대비 경과시간 보정 RVOL을 계산해 `GAP_FOLLOW`·`INTRADAY_MOMENTUM`을 생산한다.
  시가봉/15분 연속축 결손·corporate action 의심은 무신호, provider 실패는 일봉 후보 보존 fail-soft다.
  S01/S04는 실제 producer 생성 뒤 Shadow 자격으로 승격했고 exact US approval manifest·limit-only·kill/event
  게이트는 그대로다. 워커는 10:00 ET 이후 `INTRADAY` 하루 1회만 실행하며 늦은 기동은 최대 390분을
  역페이지해 시가를 추정하지 않는다. 실 KIS 정규장 산출 확인은 재시작 승인 후 운영 검증으로 분리한다.
- [x] **U7-b 스크린 유동성 축**(2026-08-27): `UsMarketOhlcvStore.bar_series` 벌크 OHLCV 판독을
  신설하고 스크린 producer가 모멘텀·최근가·최근 60 완료세션의 `close×volume` 중앙값(USD)을 한 번의
  원장 순회로 조립한다. 값은 US 전용 `median_dollar_volume_usd`로 직렬화해 Desk에 표시하고,
  `$10M` 미만은 `thin_liquidity` 태그만 단다. 순위·등재에는 주입하지 않으며 체결 가능성 하드컷은
  기존 스캔의 20일 평균 `US_SCAN_MIN_ADV_USD`가 계속 소유한다(스냅샷 notes 각인).
- [x] **U7-c forward 정산 구현**(2026-08-27): 사전 동결된 계약을 바꾸지 않고 등록 스냅샷의
  전 단면 점수와 거래소 캘린더·per-date US OHLCV 원장을 결합해 +5/+21/+63 거래일
  `NEXT_OPEN_TO_CLOSE`를 자동 정산한다. 지평 구간의 원장 날짜 파일이 하나라도 없으면 값을 만들지
  않고 `PENDING`으로 유지하며, 종목별 다음 시가/종료 봉 결손·비정상 가격·조정기준 불연속은
  drop 사유와 n/listed로 남긴다. 산출은 L1 Spearman rank-IC·5분위 Q1-Q5·상위/중위 대조군이고,
  이미 `MEASURED`인 셀은 재조회하지 않는다. 동일 계약·축 구성 코호트에서 월별 마지막 +21일
  측정 1건만 독립 관측으로 세며 12건 전에는 결론을 내지 않는다. producer·API·Desk까지 배선 완료.
- [x] **U7-d 레이더 US 등록**(2026-08-27): `surface_export`가 KR 표면 관심종목과 US 활성
  관심종목 원장을 하나의 시장 각인 등록집합으로 조립하고, 같은 집합을 SEC/DART 지분 radar와
  HIP-3 derivative 프록시 조회에 함께 넘긴다. US 원장 부재는 정상 빈 상태, 손상은 `PARTIAL`로
  노출하며 US SEC 이벤트에도 `market=US`를 보존한다.
- [x] **U7-e macro actual 생산자**(2026-08-27): BLS Public Data API의 CPI·CORE_CPI·PPI
  월간 변화와 NFP 월간 증감을 공식 일정 행에 PIT로 결합하고, `CURRENT_OFFICIAL_SERIES`(개정 가능)
  basis·원문 receipt를 각인했다. 공식 일정과 날짜가 맞는 발표에만 붙고 미래 발표에는 붙지 않는다.
- [x] **U7-f Chandelier·구조 트레일**(2026-08-27): 순수 causal zigzag detector를
  `trade.shared.quant.swings`로 승격하고 구 KR `_swings` 경로는 호환 재수출해 계산식 이원화를 막았다.
  US 스캔은 완료 일봉의 Wilder ATR14와 현재가 아래 최근접 확정 swing-low를 candidate에 스탬프하고,
  scenario revision이 두 값을 해시하므로 구 승인으로 새 좌표를 실행할 수 없다. scenario→pending→
  position→ENTRY_SNAPSHOT 영속 계보를 관통하며, RUNNER 스톱은 KR과 같은
  `max(fixed-R, high_water−3×entry_ATR, confirmed_swing_low−0.3×entry_ATR)` 후 raise-only로 계산한다.
  러너는 per-date US 원장에서 최신 완료 일봉 swing-low를 세션·심볼 캐시로 갱신하되 higher-low만
  승격한다. US 관리 러너에는 장중 swing 소비 배선이 없으므로 이를 근사하지 않으며, 축 부재/판독 실패는 기존 fixed-R+
  Chandelier(ATR도 없으면 fixed-R)로 강등해 보호 청산을 막지 않는다.
- [x] **U7-g KR/US 테스트 tripwire 스레드 갭**(2026-08-27 문서 정정): 실 `data/` 아래
  file lock과 `data/us/{ledger,state,observe,learning}` durable write를 호출 시점에 fail-loud로 막는다.
  워커 `main()` 테스트는 `_start_*` 접두 스타터를 동적으로 전수 차단하므로 신규 백그라운드 슬롯도
  실 스레드·자식 프로세스를 띄우지 않는다. 회귀 2건으로 가드 자체와 동적 차단을 재검증했다.
- [x] **U7-h shadow deny 대응 원장**(2026-08-27): US 격리 계층에 KR과 byte-compatible한
  `entry_deny.v1`/health writer를 두고, 단순 후보 수가 아니라 정규장에서 pending limit이 실제 touch됐지만
  kill·주요지표·이벤트 캘린더 판독실패 gate로 막힌 leg만 `would_trigger=true`로 영속한다. plan·leg·사유
  결정키로 재시작 중복을 막고 비교 arm도 별도 파티션에 기록한다. US 성과 reader/Desk는 체결 성과와
  섞지 않은 deny 총계·사유별 분해·최근 계획가/관측가를 표시한다.
- [x] **U7-i KR/US 정산 R 단위 통일(2026-08-27)**: KR shadow의 부분체결 사다리·피라미딩
  청산 분모를 동결 계획 R에서 실제 `Position.entry_price−initial_stop`으로 전환해 관리 좌표와
  net/gross/MFE/MAE/giveback 단위를 통일했다. shared `ClosedOutcome`은 실제 분모·계획 분모·basis를
  가산 보존하고 구 무표식 원장은 기존 값 그대로 복원한다. US 생산자도 같은 typed 계약을 쓰며,
  성과 reader가 producer의 실제 R을 버리고 ENTRY_SNAPSHOT 계획 R로 재계산하던 형제 결함을 닫았다.
  cutover 전 read-only 실사에서 KR trade_events 0건·세 book 포지션/대기 0건(조회 전후 해시 동일)을
  확인해 현재 측정 이력 혼합 없이 시작한다.
- [x] **U7-j 승인 manifest degradation cohort**(2026-08-27): `us_shadow_approval` v2가
  `degraded_cohort`·`cohort_tags`를 해시 보호 1급 필드로 보존한다. Advisor 플랜에서 manifest로
  직접 전달하고, LLM_SELECTED·DETERMINISTIC_BASELINE·ELIGIBLE_NOT_SELECTED의 selection lineage를
  거쳐 pending/position 저널 계보까지 관통한다. 구 v1은 축 결손 때문에 새 gate에서 fail-closed다.
- [x] **U7-k 스크린 신규 산출 소비 배선**(2026-08-27): reader가
  `realized_axis_exposure`·`family_row_counts`·`total_equity_asof`·`shares_asof`를 투영한다.
  desk는 실현 노출을 정본으로 표시하면서 설계상 유효 노출·family 표본 수를 분리하고,
  `SECTOR_WITH_MARKET_FALLBACK` 혼합 모집단과 자본·주식수 기준일을 행에 명시한다.
- [x] **U7-l A13 KR 기준가 동류 결함**(2026-08-27): `SignalScorecardStore.record_signal`의 유일한
  생산자를 전수 추적한 결과 US에만 있던 발행세션↔mark세션 일치 가드가 KR에는 없어, 전 세션
  live mark가 오늘 기준가로 귀속될 수 있음을 확인·수리했다. 두 시장 모두 같은 세션 가드를 쓰고,
  KR watchlist의 `YYYY-MM-DD` EOD 폴백은 명시 완료세션으로 인정하되 timezone 없는 datetime은
  계속 거부한다. 전 세션 거부·동일 EOD 세션 보존 회귀를 함께 잠갔다.
- [x] **U7-m 낡은 교차참조 주석**(2026-08-27): `market_context_builder.py`의 제거된
  `load_us_event_soon` 교차참조를 실제 fail-open 보조 관측 계약으로 교체하고, 외부 컨텍스트
  스탬프의 12키 표기를 현행 14키 SSOT에 맞췄다(동류 테스트 설명 포함).
- [x] **U7-n SEC 합산 스로틀**(2026-08-27): 기존 `sec_edgar_client`의 프로세스 메모리 시각을
  OS 임시경로의 파일락+마지막 요청 epoch 슬롯으로 교체했다. companyfacts 벌크 자식·워커 본체와
  submissions/Form4/Schedule13/원문 등 `fetch_sec_document` 기본 소비자는 전부 같은 0.1초 요청 시작
  간격을 공유한다. 상태 손상은 즉시 호출 대신 한 간격 대기 후 복구(fail-closed)하며, 주입 fetch를
  쓰는 무네트워크 테스트는 영향을 받지 않는다. 실제 SEC 네트워크 probe는 수행하지 않았다.
- **2026-08-27 재검증:** U7-d/e/g/h/j/k/m과 DK-12~15·중단 복구분을 합친 전체 unit
  **16,012 tests collected·100%·exit 0**, Ruff 전체·import smoke·Node script parse·영향 회귀 green.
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

## §W6-f. US 전유니버스 일봉 **다년 백필** (2026-09-06 — 구현·리허설 완료 / 실적용 lead 판정 대기)

**문제(실측)**: `data/us/state/us_market_ohlcv_history/` = 511 파일(2024-08-22~2026-09-04)이고 그중
**501 파일이 단일 백필**(`fetched_at` 2026-08-24T08:03:09Z, `price_basis=adjusted` 511/511·불일치 0).
15 개월 깊이로는 US 종목 방향 등급(KR `sdg.r1` 자매 — 월 관측 24개 계약)·breadth 250 관측·KR/US 교차
국면 측정이 **판정 불가**다.

**구현**: `us_trade/observe/providers/us_ohlcv_backfill.py`(계획·spool·재시작·조정기준 대조·병합) +
`scripts/backfill_us_ohlcv_history.py`(CLI 3모드) + `tests/unit/test_us_ohlcv_backfill.py`(24건).
쓰기는 기존 `UsMarketOhlcvStore.write_through` 한 지점만 지난다(스키마·불변성·PIT·atomic 재사용).

- **콜 예산**: yfinance 1.5.2 는 **티커당 HTTP 1회**(`multi.py::_download_one`) → 10년을 한 번에 받는
  것이 1년씩 10회보다 10배 싸다. 전 유니버스 1패스 = **6,170 요청**(배치는 스레드 묶음일 뿐).
- **spool**: 6,170×10년 ≈ 1,500만 봉이라 메모리 불가 → 월 샤드로 흩뿌리고 한 달씩 병합. 배치 단위
  진행 스탬프로 재시작 복구.
- **조정기준 봉합 방어**: `history_fetch_with_integrity` 는 `price_basis` **문자열**만 비교해 서로 다른
  `fetched_at` 의 봉합면을 탐지하지 못한다. 10년 fetch 는 기존 원장 날짜도 함께 돌려주므로 겹치는
  날짜의 종가를 대조해 |log 드리프트| ≥ 2% 인 심볼(그 사이 분할·대형배당)은 **spool 단계에서 제외**한다.
- **정직성**: 유니버스 = 오늘 상장 목록 → 구조적 **생존편향**(계획·스탬프에 각인). 수집 실패 심볼 전수
  열거. 샤드 손상·수집 미완료·심볼 커버리지 미달이면 **병합을 거부**한다(불변 원장에 열화 동결 금지).

**리허설(50 심볼 × 10년, 복제본 `C:/tmp/w6f_replica`)**: fetch 11.5s · 수집 49/50(seam 1: AACG
드리프트 3.35%) · 미확인 2 · 드리프트 밴드 <0.1% 37 / <0.5% 6 / <1% 2 / <2% 2 / ≥2% 1 · 병합 5.5s ·
날짜 2,501 신규 + 13 기보유 + **2 empty**. 그 2 = 2018-12-05·2025-01-09(아래 캘린더 결함).
63세션 월말 격자에서 **관측 117개**(현 원장 대비 최대 24 → 117) · CA 점프 제외 4.99% · 63세션 전
봉 결측 1.60%.

**부수 수리(같은 커밋)**: `US_AD_HOC_CLOSURES` 가 빈 셋이라 2018-12-05·2025-01-09(National Day of
Mourning — NYSE 휴장)이 개장일로 계산됐다. 그 날짜를 지나는 모든 창이 `daily_series_integrity` 에서
영구 결번으로 잡힌다. 근거 3중(10년 probe 4종목 전부 결번 · 운영 원장에 `US_20250109.json` 부재 ·
`us_flow/observe/research.md §1` 이 예로 명시) → 두 날짜 등재 + 회귀 락.

**실적용 절차(lead 실행 — 러너 정지 구간 필요, 단일 writer)**:

```bash
.venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode plan --offline-universe
.venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode fetch --offline-universe     --spool-dir C:/tmp/w6f_spool_full --batch-size 100 --batch-sleep 2 --timeout 60
.venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode merge --offline-universe     --spool-dir C:/tmp/w6f_spool_full --min-rows-per-date 500        # 먼저 미적용 표
.venv/Scripts/python.exe scripts/backfill_us_ohlcv_history.py --mode merge --offline-universe     --spool-dir C:/tmp/w6f_spool_full --min-rows-per-date 500 --apply
```

예산 = 요청 6,170 · fetch 약 15~25분 · spool 약 1.2GB · 신규 날짜 2,005개 약 0.8~1.07GB
(현 여유 90GB). 백업 = `C:/tmp/us_ohlcv_backup`(511 파일·263MB).

**열린 결정(owner/lead)**:

1. `ohlcv_issue_values` 의 OHLC 범위 검사가 **ULP 오차**(소급조정 부동소수 1e-16)를 위반으로 보고
   그 봉을 통째로 버린다 — 실측 ACCO 10년 중 14봉·평균 내부 결번 0.47%. 원장이 **불변**이라 이 수리는
   백필 **전에** 해야 그 봉들이 들어간다. 기저 계약(KR 공용) 변경이라 별도 판정 대상.
2. 백필 깊이 10년 vs `max`(생존편향은 어느 쪽이든 동일 — 유니버스가 오늘 기준).
3. ~~US 방향 등급 자매 착수 여부~~ → **§W6-g 로 종결**(2026-09-06). seam 3종(가격 판독 벌크화·
   CA 가드 래퍼·USD 비용/멤버십 축) 전부 해소하고 실데이터 116관측 판정까지 냈다.

## §W6-g. US 종목 **방향 등급** 자매 `usdg.r1` (2026-09-06 — 구현·실데이터 판정 완료 · 계약은 §W6-h 에서 `usdg.r2` 로 승계)

> **현행 계약은 `usdg.r2` 다(§W6-h).** 이 절은 축·seam·판정 근거의 원본 기록이고, 유니버스 임계 한 축만 r2 에서 바뀌었다.

**전제 갱신**: §W6-f 백필은 **실적용됐다**(HEAD a766e102 — 원장 2,514 파일 `20160906~20260904` ·
`price_basis=adjusted` 2,514/2,514 · seam 252 심볼은 2024-08-22 이전 결측). 그래서 §W6-f 열린 결정 ③
"US 방향 등급 자매 착수 여부"는 이 절로 종결된다(seam 3종 전부 해소 — 아래).

**계산 이원화 원천 차단(커널 승격)**: US 실행 계층은 `trade.learn` 을 import 할 수 없어서
(`tests/unit/test_us_layer_boundary.py`) 그대로 두면 look-ahead 잠금·분위 경계·정산·2팔 통계가 시장마다
따로 구현된다. KR W6-b 모듈의 **순수 계산부 전량**을 `trade/shared/quant/direction_grade.py` 로 올리고
KR/US 가 같은 함수 객체를 돌게 했다. **KR 산출 byte 동일 락**: W6-b 실데이터 원장 18행을 리팩터 전/후로
재정산해 리포트 digest `sha256:4db6393d…5a5e` 가 동일함을 확인했고, 그 값은 W6-b 코더가 남긴
`C:\tmp\w6b\stock_direction_grade_forward.json` 과도 일치한다.

**계약 `usdg.r1`(결과 확인 전 동결)** — 피처 3축(`mom_63`/`mom_21`/`rev_5`, 가중 −1 = 역행 prior)·
±3 winsorized z·날짜별 Q1~Q5 + 시총 S1~S5·+21거래일 `NEXT_OPEN_TO_CLOSE`·대조군 = 같은 날 유니버스
등가중·최소 24관측·NW(lag 3) |t| ≥ 2·**가중 0(≠0 이면 생성 거부)** 은 KR `sdg.r1` 과 **같은 값**이다
(미장 데이터를 보고 고른 것이 아니라 KR 축을 옮긴 prior — 그래서 비교 가능하다). 시장이 바꾼 것 5개:

| 축 | US 값 | 근거 |
|---|---|---|
| 멤버십 | `us_universe_master.json` − dot 형 클래스 주식 26종 | KR 우선주 규약의 자매(같은 기업 이중 관측 차단) |
| 가격 판독 | `store.bar_series` 벌크 패널 | 심볼별 `history_fetch` 실측 16.7~22.9s/심볼(W6-f) → 관측 1회 30시간+ |
| CA 가드 | 소비자 측 `has_corporate_action_jump`(|Δlog| ≥ 0.4), 창 전체 무효 | US 원장 판독기에 가드 없음(`us_ohlcv_history_store.py:498-508` 명시) |
| 유니버스 임계 | 거래대금 ≥ **1e7 USD**(스캔 SSOT `US_SCAN_MIN_ADV_USD` 기본값 동결) · 시총 하한 = r1 **없음** → r2 **3e8 USD**(§W6-h) | 거래대금은 스캔 SSOT 동결 · 시총 하한은 owner 결정(2026-09-06)으로 r2 에서 도입 |
| 왕복 비용 | **상수 아님** — `UsCostModel.round_trip_pct(price=상위분위 진입 시가 중앙값)` | TAF 가 주당 정액이라 가격의 함수(§3-b ①의 latent 가 여기서 실체화) |

**실데이터 판정(read-only probe · 산출 `C:\tmp\w6g\`)**: 월말 격자 120 중 **117 등록**(앞 3개는 63세션
창 미충족) · **116 측정 / 1 미도래** · 소요 **270.8s / 337.0s**(연속 2회 실측 · 관측당 2.3~2.9s) ·
전건 `BACKFILLED_SNAPSHOT` · 두 실행의 팔 수치·판정 동일(재현성).

| 팔 | n | 평균 | NW t(lag3) | iid t | 양(+) 비율 | 결론 |
|---|---|---|---|---|---|---|
| rank-IC | 116 | **+0.0020** | **0.22** | 0.17 | 49.1% | `NOT_SIGNIFICANT` |
| 비용 후 초과(Q5 vs 유니버스 등가중) | 116 | **−0.32%p/월** | **−1.59** | −1.29 | 37.9% | `NOT_SIGNIFICANT` |

→ **종합 `FAIL`**(두 팔 동시 통과 실패). 꼬리: Q5 net MDD **−43.3%** · 최대 연속손실 4 · 최악월
−27.2% · skew +0.34 · 평균 회전 0.678 · **실현 왕복 비용 평균 0.6026%**(계약 요율이 아니라
관측마다 실제로 뺀 값의 평균 — 팔 detail 에 항상 동봉). 등급별 평균 수익은 Q1 +1.00% ~
Q5 +1.13% 로 **사실상 평탄**하다(KR 에서 관측된 역행 정렬이 미장에서는 나타나지 않는다).
규모별 rank-IC 도 전부 |t| < 1.3(S1 +0.012/t 1.24 … S5 −0.006/t −0.45). **가중은 0 이고, 이 판정은
그 가중을 올릴 근거가 없다는 뜻이다.**

정직 유보: ①전건 소급 표본이라 **생존편향**이 있다(유니버스·시총 모두 오늘의 스냅샷) — 상장폐지 종목이
과거 날짜에도 없으므로 이 `FAIL` 은 "생존자만 남은 표본에서도 신호가 없다"는 진술이다. ②seam 252 심볼은
2024-08-22 이전 구간 결측이라 그 기간 관측에서 사유 있는 탈락으로 빠진다. ③`corporate_action_gap_or_
no_history` 는 두 사건을 한 이름으로 센다 — 실측 분해(`C:\tmp\w6g\ca_split_diagnostic.txt`): 2016-12
창에서는 이력 없음 2,941 / CA 점프 85(2.65%), 2026-07 창에서는 이력 없음 54 / CA 점프 439(**7.21%**).
초기 연도의 큰 숫자는 CA 오염이 아니라 **미상장**이다.

**산출 파일**: `trade/shared/quant/direction_grade.py`(신규 커널) ·
`us_trade/learn/measurement/us_stock_direction_grade.py`(신규) · `trade/shared/paths.py`(US 원장·리포트
경로 2종) · `trade/learn/measurement/stock_direction_grade.py`(커널 위임 리팩터 — 값 불변) ·
`tests/unit/test_us_stock_direction_grade.py`(47건 → §W6-h 에서 57건).

**미배선(lead 판정 — diff 제안만, 적용 안 함)**: 분석 워커 슬롯 `_run_us_stock_direction_grade_once`
(`C:\tmp\w6g\diff_proposal_worker_slot.md`) · 데스크 카드(`C:\tmp\w6g\diff_proposal_desk_card.md` —
KR 형제도 카드가 없어 **두 시장 공용 카드 신설** 제안, 표시는 PASS/FAIL 일 때만 수치·확률 숫자 금지).
두 파일 모두 타 코더 편집 중이라 읽기만 했다.

## §W6-h. 계약 `usdg.r2` — 시총 하한 3e8 USD + revision 분리 정산 (2026-09-06 · 구현·실데이터 재판정 완료)

**owner 결정 원문**: *"미장은 시총 범위를 좀 크게 잡아야 수익 먹을 기회가 커질거같아"* · *"US섹터는
나스닥 기준으로 가야하나?"* (2026-09-06). lead 판정으로 ①측정 계약을 `usdg.r2` 로 올려 시총 하한
**3e8 USD**(마이크로/나노캡 제외 · 범위는 스몰캡 이상 전부 유지)를 넣고 ②섹터 소속 SSOT 는 **NASDAQ
스크리너 유지**(SPDR = 교차검증 전용, 교체 없음)로 각인했다. 시총 하한 값은 측정 결과가 아니라
**등록된 prior(`UNMEASURED_PRIOR`)** 다 — 미장 시총 임계 SSOT 는 여전히 이 저장소에 없고, 근거는
KR `sdg.r1` 의 300억원(≈2,200만 USD)보다 크되 거래대금 하한 1e7 USD 와 같은 자릿수라는 정합뿐이다.

**revision 분리(원장 append-only 의 필연)**: 실원장 `data/us/learning/us_stock_direction_grade_
observations.jsonl` 에는 r1 117행이 이미 있다. r2 를 등록하면 **한 파일에 두 계약이 공존**하므로
정산 리포트는 현행 revision 행만 집계하고 구 revision 행은 `superseded_revision_rows` 로 **수만**
낸다(합쳐 세면 유니버스가 다른 관측이 한 시계열이 되어 NW t 가 위조된다). 구 행은 **지우지 않는다** —
지운 표본은 나중에 검증할 수 없다. 같은 revision 라벨로 다른 임계를 쓰는 것은 `FROZEN_UNIVERSE_
FLOORS` 가 계약 생성 시점에 막는다.

**실데이터 재probe(read-only · 산출 `C:\tmp\w6h\` · 실원장 사본에 r2 를 append 해 두 revision 을
같은 파일에서 각각 정산)**: r2 등록 117 · 486.5s · 정산 116 / 미도래 1 · 전건 `BACKFILLED_SNAPSHOT`.
r1 재정산은 W6-g baseline 과 **팔 수치가 소수점까지 동일**(rank-IC 평균 +0.0020 · NW t 0.222 ·
net −0.3225%p · NW t −1.586) — revision 분리가 구 관측의 값을 건드리지 않았다는 증거다.

| 축 | `usdg.r1` | `usdg.r2` |
|---|---|---|
| 관측당 자격 심볼(평균) | 1,705.8 | **1,662.7** (−43.1 · 97.5%) |
| 자격 심볼 합계(117관측) | 199,579 | 194,535 (−5,044 = 유니버스 하한 탈락 증가분과 정확히 일치) |
| rank-IC 평균 / NW t(lag3) / 양(+) | +0.0020 / 0.222 / 49.1% | +0.0018 / 0.200 / 47.4% |
| 비용 후 초과 평균 / NW t / 양(+) | −0.32%p / −1.586 / 37.9% | −0.28%p / −1.478 / 36.2% |
| Q5 net MDD / 최악월 / 최대 연속손실 | −43.3% / −27.2% / 4 | −40.7% / −27.4% / 4 |
| 규모 S1 rank-IC(평균/t) | +0.0122 / 1.24 | **+0.0069 / 0.70** |
| 실현 왕복 비용 평균 | 0.6026% | 0.6026% |
| **판정** | `FAIL`(두 팔 미통과) | **`FAIL`**(두 팔 미통과 — 계약대로) |

읽는 법(진단·판정 아님): ①하한이 자른 것은 유니버스의 **2.5%뿐**이다 — 거래대금 하한 1e7 USD 가
이미 마이크로캡 대부분을 걷어내고 있어서, 시총 하한은 그 여집합만 자른다(최대 절삭은 2021-02
−7.3%, SPAC·밈 구간). ②가장 크게 움직인 진단축은 **S1 규모 버킷의 IC**(+0.0122 t 1.24 →
+0.0069 t 0.70)로, r1 의 소형주 기울기가 상당 부분 마이크로캡에서 왔다는 뜻이다. 둘 다 |t| < 2 라
**어느 쪽도 신호가 아니다**. ③판정은 계약대로 `FAIL` 이고 **가중은 0 이다** — 이 개정은 유니버스
정의를 owner 결정에 맞춘 것이지 신호를 만든 것이 아니다.

**미배선(lead 판정 — diff 제안만)**: 데스크 카드는 계약 revision 을 **이미 표시한다**(`w5bDirection
GradeMarket` 머리글) — r2 는 자동 반영된다. 새 키 `superseded_revision_rows` 의 판독기·카드 배선은
`C:\tmp\w6h\diff_proposal_desk_revision.md`(다른 코더가 `dashboard/**` 편집 중이라 미적용).

**잔여(정직)**: r2 관측은 **실원장에 아직 없다** — 다음 분석 워커 슬롯(`_run_us_stock_direction_
grade_once`, ET 일 1회)이 돌면 117행이 등록되고 그때부터 실원장에 두 revision 이 공존한다(그 실행은
owner 승인 대기 중인 워커 재기동에 딸린다). 생존편향·seam 252 심볼 결측·`corporate_action_gap_or_
no_history` 의 두 사건 합산은 §W6-g 그대로 유효하다.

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
