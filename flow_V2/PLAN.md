# flow_V2 — Phase 1 Shadow 자동매매 완성 계획

> **지위:** [`PHASES.md`](../PHASES.md) Phase 1의 유일 실행 큐.
> 이 파일은 열린 작업의 순서·완료 게이트·계층별 상세계약 포인터만 소유한다.
> 완료 과정의 장문 로그는 `docs/phases_archive.md`와 git 이력에 남기며 이 파일에 누적하지 않는다.
>
> 사실 대조: 2026-07-19 · `main@ae6ea9e`

## 0. Phase 1 목표

```text
관찰 → 스캔 → 시나리오 → 진입 판단 → Shadow 체결
     → 포지션 관리 → 청산 → net 성과·귀인 → 개선
```

대표님이 원하는 매매 시스템을 실데이터로 장기간 가동 가능한 no-order 폐회로로 완성한다.
전략 파일이나 테스트가 존재하는 것과 실제 runtime composition에 연결된 것은 구분한다.

## 1. 현재 검증된 기준선

### 완료로 인정

- 단일 진입점 `trade.infra.runner`
- 기본 `TRADE_MODE=shadow`; Shadow 경로는 주문 client를 만들지 않음
- in-process 스캔 → candidate/scenario queue → observe loop 재적재
- Shadow 포지션·HWM·손익·trade event 영속
- live/shadow가 다수의 strategy/risk/manage 순수 계약을 공유
- surface snapshot과 Dashboard read-only consumer 기반

### 완료로 인정하지 않음

- 코드에만 존재하고 producer/consumer가 실제 조립되지 않은 provider·전략
- 평일 실데이터 응답을 확인하지 않은 KIS/시장 microstructure 기능
- 테스트 픽스처만 통과한 체결·관리 동작
- 비용·표본·시장 국면을 정의하지 않은 단기 수익
- Dashboard/Discord에만 존재하고 매매 코어가 소비하지 않는 설명

## 2. 작업 큐

상태: `[ ]` 미착수 · `[~]` 진행/실측 대기 · `[x]` 완료. 완료 여부는 코드·테스트·실런타임
증거를 함께 확인한 뒤 바꾼다.

### SH-1 — 원하는 매매 체계의 범위 잠금

- [ ] **SH-1.1 전략 인벤토리:** 모든 스캔 전략·진입 playbook·관리·청산을 `필수/보류/제외`로 분류
- [ ] **SH-1.2 1:1 추적:** 필수 전략마다 detector → scenario/plan → watcher → trigger → risk → shadow consumer 연결표 작성
- [ ] **SH-1.3 불완전 기능 판정:** `NOT_IMPLEMENTED`, placeholder, unwired producer를 구현/제외/삭제 중 하나로 귀속
- [ ] **SH-1.4 대표님 승인:** “원하는 매매 시스템”의 필수 범위와 제외 범위를 문서로 확정

상세: [`strategy/plan.md`](strategy/plan.md), [`entry/plan.md`](entry/plan.md),
[`manage/plan.md`](manage/plan.md), [`FLOW_MAP.md`](FLOW_MAP.md).

### SH-2 — Observe·데이터 공급 완결

- [x] **SH-2.1 KIS limiter 단일화:** 완료(2026-07-19) — TraderEnvGuard 에 cap 일치 부트 검증 추가. main key == quote key 인데 `KIS_CALLS_PER_SEC`≠`KIS_QUOTE_CALLS_PER_SEC`(parse 정규화 후)면 fail-closed. quote-split 별도 키는 무충돌. 콜 경로 `shared_limiter` fail-soft warn 은 runtime backstop 으로 유지(무회귀). 테스트 5건 신설(`test_env_loader.py`)
- [~] **SH-2.2 장중 provider:** foreign-member/short/sector/microstructure 생산자 실배선과 평일 응답 검증
  - [~] **⚠️ SH-2.2-krx-outage(2026-07-20 장중 실사고 — 스캔 데이터 소스 이중화):** KRX 데이터포털이 스크래핑을 차단(직접 재현: 세션 쿠키 받아도 HTTP 400 "LOGOUT")해 pykrx 1.2.8(최신) 전면 사망 → **오늘 스캔 슬롯 전멸**(premarket~intraday2, `KeyError('지수명')` 3-try gave_up). 관측은 별건으로 KIS 간헐 500(EGW00215·분당 1~4회)이 패스를 죽임 → transport 5xx 읽기 재시도로 해소(d03d1a5·주문은 즉시 raise 불변). 대응 = **KrxBarProvider seam(by_ticker/history/calendar)에 KIS 폴백**: 캘린더=FHKUP03500100 지수 일봉, 종목 history=FHKST03010100(top-N만), 유니버스=최신 캐시 티커 리스트 × 종목당 1콜 전종목 스윕(~2651콜·limiter 경유)→per-date 맵 합성+`market_ohlcv_history` write-through 백필. krx-first·KIS-fallback·정직 provenance. pykrx 는 원래 취약한 스크래핑 의존이라 이 폴백이 항구 이중화다. **⚠️ 근본원인 재확정(2026-07-21 06:5x — 아래 07-20 판정은 오진이었다)**: KRX 는 우리를 차단한 적이 없다. `data.krx.co.kr` MDC 는 **원래 로그인이 필요**하고(2026-05-31 확인·`krx_session.authenticate_krx` 도 그때 구현됨), 실패 원인은 **스캔 경로에 그 로그인 호출이 없었던 것**이다(호출부가 verdict/replay 계열뿐). probe 실측: 자격증명 있음 → 로그인 성공 → 지수명 '코스피'·지수 일봉 4행·전종목 943종목 정상. 07-20 의 `KeyError('지수명')` 은 익명으로 MDC 를 두드린 결과였다. **수리 = `execute_live_scan` 에 `authenticate_krx` 배선**(fail-soft·회귀 락 2). lead 의 07-20 진단이 틀린 이유 = 프로덕션 조건(로그인)을 재현하지 않은 맨 pykrx 테스트로 '차단'을 단정(PRINCIPLES §3-N 사례). KIS 폴백은 이중화로 유지(로그인 만료·KRX 장애 대비)하되 **필요했던 것은 로그인 한 줄**이었다. 구 판정 원문 ↓
  ~~근본원인(14:16)~~: pykrx 에러 메시지 실측 — "KRX 로그인 실패: KRX_ID 또는 KRX_PW 환경 변수가 설정되지 않았습니다" = **KRX 데이터포털이 스크래핑에 로그인 계정을 요구하기 시작**(비로그인 = 간헐 차단). 13:36 재시작 봇이 차단 완화 창(13:40~44)에 4개 슬롯 전부 완주(provider=krx·후보 64/63·큐 07-20 4건 유입) → 오늘 스캔 데이터는 확보됨. 잔여 = ①KIS 폴백 실발화 검증(다음 KRX 차단 창에서 자동) ②owner 선택지: KRX 계정 만들어 KRX_ID/KRX_PW env 주입(정식 로그인 경로 — credentials 라 owner 소관) vs KIS 폴백만으로 충분한지 관측 후 판단
  - [x] **foreign_member(외국인 거래원 수급) 실배선 완료(2026-07-20)**: provider(`KisForeignMemberProvider`·probe-verified FHKST644400C0)는 이미 완성돼 있었고 `run_scan_once` 배선만 빠져 스케줄 스캔에서 구조적으로 안 켜졌다 → build 함수+bundle+param 배선(broker 동형·INTRADAY_HOT 전용·additive). **실데이터 검증 = 월요일 장중**(외국계 순매수 태그 실발화 확인)
  - [x] **supply(기관 매집)·short(공매도) provider 구현 완료(2026-07-21)**: KRX MDC 로그인 수리 후
  provider 2종 배선 — 기존 파서 재사용·(symbol,date) 일 캐시·상위후보 한정(전 유니버스 금지)·
  연속실패 breaker·로그인 실패 시 None. **신선도 한계선 신설**(supply 6일·short 12일 초과 시 미발화):
  이 신호들이 `SCREENER_SUPPLY_LEADER`→T05_SUPPORT·`SCREENER_SHORT_SQUEEZE_SETUP`→T01_OPEN_UPSIDE
  로 **진입 기하를 고르기** 때문(as-of 태그는 사후 측정용이지 사전 차단이 아니었다). 근거 = 실측
  지연 수급 T+1·공매도 T+6(`scripts/probe_krx_supply_short.py`) + 국내 연휴 상한. prior 이며 ASOF
  태그 누적으로 재교정 대상. 적대검수 F1(빈 응답이 성공 경로 → breaker 무력화+일 캐시 오염 —
  verdict_runner 와 동일 결함 클래스)·F2(short 창 부족으로 lookback 조용한 폴백)·F4(게이트 fail-open
  무음) 봉합. **잔여 = 라이브 실발화 검증**(다음 daily 스캔에서 SUPPLY/SHORT 태그 확인)
  - [ ] **F3 ASOF 태그 카디널리티(적대검수 S3)**: `SUPPLY_DATA_ASOF_*`·`SHORT_DATA_ASOF_*` 가
    engine_votes 의 첫 무한-카디널리티 태그다(거래일마다 새 태그 2개). `backtest_overfitting_runner.
    discover_configs` 가 태그당 DSR/PBO trial 을 만들어 100% day-clustered 퇴화 trial 이 생긴다.
    스케줄 소비자(tag_edge_report·improvement_loop)는 registry-gated 라 현재 무영향이지만, as-of 는
    votes 가 아니라 provenance 필드로 옮기는 것이 옳다. 소유 = quant-reviewer 스코프: 파싱 함수는 실측 완료(`krx_investor_flow.fetch_investor_flow`·`krx_short_interest.fetch_short_balance` — 2026-05-31 authed probe)이나 **provider 클래스+build 함수가 없어** foreign 보다 미완성. KRX 데이터(KIS 아님)라 인증·캐시 설계 동반. 켜지면 `SCREENER_SUPPLY_LEADER`·`SCREENER_SHORT_SQUEEZE_SETUP` 도 함께 발화. **삭제 아닌 구현 대상**(KR 수급은 정밀 트레이더 필수 축 — owner 2026-07-20)
- [x] **SH-2.3 NXT 범위 판정:** **보류 확정**(owner 위임 판단 2026-07-19). Phase 1은 정규장 shadow 완성이 목표이고 NXT 프리/애프터는 미시구조가 더 얇아 리스크가 크다. 제외가 아니라 보류이며 Phase 1 완료 후 재판단한다. dangling 경고는 실재하지 않았다 — `scan_profile.py`가 `runnable=False` + `not_runnable_reason`으로 이미 정직하게 fail-fast 한다(경고 스팸 아님·코드 무변경)
- [ ] **SH-2.4 데이터 품질:** 완료봉·watermark·stale·provider provenance를 후보와 판단 기록에 유지
- [ ] **SH-2.5 호출 예산:** 벌크 시세 probe 후 실제 앱키 단위 calls/sec·tick 예산을 고정
- [ ] **SH-2.6 매크로 오버레이:** BOK 금리·환율 1차(전면 부재축) — 설계 후 owner 1회 승인
- [ ] **SH-2.7 유동성 임계 재교정 주기:** 코스닥 일평균 거래대금이 2026 상반기에 반토막(01월 14.9조 → 07월 6.9조)이다. `KR_MIN_TURNOVER_KRW` 류 임계를 고정값이 아니라 월별 재교정 대상으로 승격

상세: [`observe/plan.md`](observe/plan.md), [`levels/plan.md`](levels/plan.md).

### SH-3 — 시나리오·진입 계약 완결

> **⚠️ SH-3.0 진입 경로 3중 잠금 해제 (2026-07-21 실사 발견 — 진입 0건의 근본, owner 승인 완료).**
> 2026-07-20 진입 평가 4,904건이 **전부** `would_trigger=false`. 시장 탓이 아니라 **즉시 진입 경로가
> 세 겹으로 잠겨 있었고**, 셋 다 담당 SH-ID 가 없어 아무도 보지 않았다. 공통 뿌리 = **"기능을 만들어
> 놓고 실제 매매 경로에 안 꽂음"**(aibrain PRINCIPLES §7-9② 위반 — 업그레이드는 전면 교체이지
> 플래그 뒤 병행이 아니다). owner 지시: "매매 관련된 건 기본으로 켜놓는 거고 env로 껐다 켰다 하는 게
> 아니라 기존 매매 방식을 업그레이드."
>
> - [x] **SH-3.0a loose entry 전면 배선(2026-07-21):** `decide_loose_entry`("널널한 1차 진입" —
>   owner 2026-07-09 비대칭 공격 지시의 구현)가 **프로덕션 호출부 0건 · `enabled=False`** 로 방치돼
>   있었다(저장소 전 매매 모듈 중 유일한 소비자-0). on/off 플래그·`LOOSE_ENTRY_ENABLED` env 제거 →
>   기본 거동화, live/observe 양 경로에 동일 순수함수·동일 순서로 배선, 1차 1/3 트랜치 + 나머지는
>   **기존 사다리**(TranchePlan/LadderTrigger) 편입. gross/heat 는 1차가 아닌 **사다리 전체 약정**으로
>   선검사(작은 1차로 한도 우회 방지 = 더 보수적). 튜닝값(트랜치 비율·근접밴드·등급)은 env 유지
>   (하드코딩 금지 — on/off 스위치가 아님).
> - [x] **SH-3.0b RVOL 적응형 임계 부활(2026-07-21):** `RvolBandClassifier.record()` 호출부가 저장소
>   전체에 **0건**이라 표본 로그가 영원히 비었고 분류기가 항상 cold start → 설계된 p65/p45 적응형이
>   한 번도 발동 못 하고 **고정 fallback(1.5/1.2)** 으로만 동작(07-20 하루 cold_start 9,830회).
>   코스닥 거래대금 반토막(1월 14.9조→7월 6.9조) 국면에서 고정 임계는 활발한 종목까지 WEAK 로
>   떨어뜨린다. `ActivationEngine` 이 **(거래일, 종목) 1건**으로 적재(매 패스 적재 시 자주 폴링된
>   종목이 백분위 지배 — 07-20 은 36종목이 4,904 평가를 생성). SH-2.7(유동성 임계 재교정)의 형제 축.
> - [ ] **SH-3.0c conviction A등급 도달률 소유:** `grade_a_min=3`(5축 중 3점) 미만이면 IMMEDIATE→QUEUE
>   강등(`demote_immediate_for_conviction`). rvol 축이 막히면 남은 4축 중 3개가 동시에 맞아야 A라
>   **B/C 가 기본값이 되고 IMMEDIATE 가 구조적으로 소멸**한다. 이 게이트의 임계·도달률을 소유한
>   SH-ID 가 없었다. **선행 = SH-3.0b 표본 축적** — rvol 축이 살아난 뒤 A등급 도달률을 실측하고
>   그 결과로 판단한다(표본 없이 임계부터 만지지 않는다).
> - [ ] **SH-3.0d 강등·loose 사유 영속:** `intent_demoted_by` 가 EntryEvalRow 에만 있고 **디스크로
>   안 내려간다**(프로덕션 소비자 0) → 07-20 강등 305건을 durable 산출물에서 재구성 불가(그 수치는
>   `unverified`). shadow 경로엔 강등 로그조차 없다(order_loop 만 log.info). SH-3.4 의 구체 인스턴스.

- [ ] **SH-3.1 시나리오 완전성:** 필수 전략의 entry/stop/target/invalidation/wait/expiry가 진입 전에 결정 가능
- [~] **SH-3.1a 시나리오 현실성(owner 2026-07-21 "싹 다 뜯어라" — 011070 −43% 대기 실사고):** 결함
  클래스 C1~C7 전수·수리 계약 = `flow_V2/entry/plan.md` §SH-3.1a. 슬라이스 A(band FORCE IN_BAND
  한정 + TRIGGERED 좀비 TTL) ✅ 가동 반영(07-21 15:07 재기동·좀비 소멸 확인). 슬라이스 B(도달성
  게이트 min(1.5ATR×TTL, 30%가격) → 워치리스트 라우팅) ✅ 구현·당일 68건 재판정 실측 — **다음
  재기동에 반영**. 잔여 = C(zone 합성 앵커·support_floor 이원 통일·발주≠체결 전이 분리).
- [ ] **SH-3.2 사건 기반 발화:** 단순 점수 임계가 아니라 전략별 확인 사건과 무효화로 YES/WATCH/DISCARD 결정
- [~] **SH-3.3 평일 발화 검증:** RETEST·LIMIT_UP·DAY_SCALP·종가 계열의 실데이터 발화와 skip 이유 확인
- [ ] **SH-3.4 미진입 정직성:** block/reject/wait/expire 이유를 누락 없이 영속하고 Dashboard에서 재생 가능
- [ ] **SH-3.5 parity:** Shadow와 향후 Live가 동일 입력에서 같은 진입 intent를 생성하는 계약 테스트

상세: [`entry/plan.md`](entry/plan.md), [`strategy/plan.md`](strategy/plan.md).

### SH-4 — 체결 충실도·리스크·포지션 관리

- [ ] **SH-4.1 체결 모델:** 호가/분봉 기반 touch, gap-through, 지연, 부분체결과 거래비용의 보수적 Shadow 모델 확정
  - **SH-4.1a 상·하한가 lock-up(±30% 반대호가 소멸 시 shadow가 관측가로 체결 = 손절 과소계상, KR 고유):** Codex 설계(2026-07-19) — CONFIRMED(`shadow_lifecycle.py:3239-3247` 관측가 fill·`test_exit_fill_price_is_observed_not_target`). **전체는 오프라인 불가** — 현재 세션 상·하한가가 fill 스냅샷에 없고 `KeyLevels.prior_close`/`limit_up_price`는 완료봉 `hist[-2]` 기준이라 이름만 보고 재사용하면 잘못된 밴드(§3-A). 3분할:
    - [x] **SH-4.1b 현재 세션 가격밴드 plumbing — 필드 확정(2026-07-20 실측):** probe 실행 결과 `inquire-price` output 에 **`stck_mxpr`=상한가 · `stck_llam`=하한가 · `stck_sdpr`=기준가** 확정. 검산 완전 일치(삼성전자: 상한 331,500 / 하한 178,500 → 기준가 255,000, ±30% 정확히 부합)·tick 격자 정렬 확인(상한 tick=500·하한 tick=100). **장 마감 후에도 조회 가능**(당일 세션 밴드 유지) = 장중 전용 작업 아니었음. 구 계약 원문 ↓
    - [ ] ~~SH-4.1b(구)~~: 당일 상·하한가·기준가 권위 소스. KIS 필드명 미검증 → **발견 probe 스크립트 배치 완료**(`scripts/probe_kis_price_band.py` — 검증된 inquire-price+orderbook 로 전 필드 덤프+밴드 후보[`stck_mxpr`/`stck_llam`/`stck_prdy_clpr` 등] 하이라이트, 후보명은 "미검증" 정직 라벨·kr_tick 격자 적용). **실행=월요일 장중**에 실필드·의미 확정. tick rounding·board(KOSPI/KOSDAQ ±30%) 포함
    - [ ] **SH-4.1a 체결 defer 상태머신:** SH-4.1b 데이터 후. lock 시 no-fill/defer, 첫 tradable에서 `min(반등가,최초block가)` fill(개선 금지), D7 영속·재시작 복원. 구현가능 코어(bid/ask 10단 잔량 파싱 `None≠0.0` = lock 신호 재료)는 Codex diff 확보(`feed_models.py`·`kis_feed.py`) — 소비자(밴드) 착지 시 함께 적용
    - [ ] **SH-4.1c KONEX ±15%:** 현재 universe(KOSPI/KOSDAQ) 밖 — KONEX 편입 시 board 계약 + 밴드 소스 동반
- [ ] **SH-4.2 리스크 불변식:** 1R·gross·heat·동시 포지션·daily/DD would-halt를 모든 진입/추가매수에 적용
- [ ] **SH-4.2b 표본 수집기 분리:** daily/dd 완화+would-halt 마킹은 **R1(owner 2026-07-19)으로 이미 구현**(`_capital_halt_note`·`capital_halt_episodes`·`capital_halt_mode=record`). 잔여=①episodes 대시보드 노출 ②heat/max_positions 거절의 deny_ledger 흐름 검증. heat/max_positions는 **구조제약이라 shadow도 enforce 유지가 옳음**(완화 시 반사실-무효 표본) — 상세 [`risk/plan.md`](risk/plan.md) §표본 수집기 계약. **정정(2026-07-20)**: ①"episodes 노출"은 배선돼 있었으나 `capital_halt_summary`가 book 최상위를 읽고 persist는 equity 하위에 써서 **실런타임 항상 count 0**이었음(658fed2에서 `_equity_block()` 통일 + 실 _persist 배치 락). 손수 픽스처가 프로덕션 중첩 미재현으로 거짓통과 → [[feedback-redesign-mustfix-inheritance-20260717]] 재확인
- [ ] **SH-4.2c 누적 DD 서킷 재검증:** `cumulative_drawdown_limit_pct=8.0`(`risk_engine.py:51`)은 E[MDD]=1.2533·σ·√T 기준 σ연20% 가정 시 3개월이면 12.5%로, 참 엣지가 있는 전략도 조기 차단한다. **owner 결정(2026-07-19) = 실측 σ̂ 재측정 후 상향**. 표본 부족(현 CLOSED 7건) 동안은 문헌 prior + 소표본 shrinkage 잠정값
- [ ] **SH-4.3 계획 추가매수:** 사전 계획된 사다리와 수익 중 증량만 허용하고 `pyramid_add_unwired` 제거
  - [ ] **SH-4.3-plan-sizing(2026-07-20 발견):** EB-1 worst-case 1R **계획 사이징이 미배선**이다. `scenario_intake.py:209` 의 사이징 블록은 `risk_budget_krw`·`account_equity` 가 둘 다 주어질 때만 실행되는데 프로덕션 유일 호출부 `scan_orchestrator.py:837-840` 이 그 인자를 넘기지 않는다 → `plan_qty_leg1/leg2`·`plan_risk_krw` 가 **라이브 46/46 행 전부 None**, `SKIP_RISK_BUDGET_INFEASIBLE`(`:222`)은 프로덕션 도달 불가(라이브 `skipped_by_reason` 에 부재로 실증). **진입 사이징 자체는 정상**(shadow=`_risk_budget_krw`·live=`order_loop.py:3052`) — 미배선인 것은 **시나리오 시점의 계획 사이징 투영**이다. 대시보드 "계획 리스크" 컬럼은 항상 빈 값이라 제거했다(코어가 계산 안 하는 걸 화면에 두지 않음). 배선 시 = scan 경로에 budget/equity 주입 + 컬럼 복원 + `getattr(rec,...,None)`(`surface_export.py:504-506`) 의 조용한 삼킴 제거. 착수는 **개장 후**(scan 경로 변경이라 첫 관측일 전 금지)
  - [ ] **SH-4.3-net-denom(quant-review F7):** net_r(영속 denom=`pos.per_share_risk`)과 gross_r(재계산 denom=`entry.initial_risk_per_share_krw` leg1)이 대시보드/`/pnl`에 나란히 표시된다. 생산자(`shadow_lifecycle.py`)는 피라미딩 시 `pos.per_share_risk`가 leg1에 고정된다고 주장 — 이 불변식이 사다리/불타기에서 실제 성립하는지 검증(깨지면 net_r>gross_r로 net이 gross보다 좋아 보이는 표시 사고). 피라미딩 배선 시 denominator parity 테스트 동반
- [ ] **SH-4.4 동적 관리:** stop 단조상승·부분익절·time-stop·뉴스/패턴 무효화·EOD 정책 관통
- [ ] **SH-4.5 상태 복구:** persist 전후 크래시·중복 event·손상 store에서 phantom position/trade가 생기지 않음

상세: [`risk/plan.md`](risk/plan.md), [`execute/plan.md`](execute/plan.md),
[`manage/plan.md`](manage/plan.md).

### SH-5 — 측정·자가개선 폐회로

- [ ] **SH-5.1 net 성과:** 세금·수수료·슬리피지·갭 손실을 반영한 trade/strategy/regime별 net-R
- [ ] **SH-5.2 귀인:** 진입 당시 데이터·전략·상황·관리 결정과 MFE/MAE·청산 사유 연결
- [~] **SH-5.3 거절 코호트:** 미진입 후보의 반사실 성과와 과필터 여부 측정
  - [x] **forward 소스 사망 수리(2026-07-21):** KRX by_ticker 가 로그인 차단으로 빈 프레임 반환 시
    fail-loud 가드가 "예외"만 잡고 "빈 성공"(빈 dict 도 succeeded 계수)을 못 잡아 **전량 UNKNOWN 을
    조용히 산출**했다(07-17 실증: 2553건 전량 UNKNOWN·rate null·baseline 부재 — 6월엔 정상).
    수리 = ①빈-성공 = 실패 계수 → fail-loud 실발동 ②ForwardSource 공용 계약 + KIS 어댑터
    (kis_krx_fallback 재사용·krx-first) — verdict/improvement **동일 인스턴스** 주입 ③KIS 는
    --kis-env-file opt-in(TraderEnvGuard·account-less) ④partial sweep 미사용 fail-loud.
    실측(07-20): KRX 가동 창에서 완주 — tag_verdict **known 458** 산출(정지 이전 6월 수준 복원).
    eod 리포트 07-20 은 미산출이 **정상**(어제 KRX 사태로 premarket 스캔이 13:40 catch-up →
    premarket 코호트 부재·git_sha 추론 불가 — 코드 결함 아님). 잔여 = ①KIS 폴백 실발화는 다음
    KRX 차단 창에서 검증 ②launchd 재활성화 = owner 소관(설치본 Disabled 상태)
- [ ] **SH-5.6 공매도 레짐 단절 표기:** 공매도가 2025-03-31에 전면 재개됐다. 2020-03~2025-03 구간은 공매도 부재 레짐이라 그 데이터 기반 하방꼬리·MDD는 현 레짐에서 과소추정 — 측정 산출물에 레짐 단절을 명시
- [~] **SH-5.4 prior 환류:** 일일 edge 산출을 누적하고 주기적 조정 절차를 실데이터로 첫 실행
  - [x] **improvement_loop 첫 실데이터 실행(2026-07-21):** runner `scripts/run_eod_improvement.py`
    신설(기존 EOD 4종 공통 패턴 복제) → 첫 promotion record 생성
    (`data/learning/improvement/KR_improvement_2026-07-20.json` — 디렉터리 자체가 처음 생김).
    판정 = **INSUFFICIENT EVIDENCE·promoted 0** — 사용 가능 코호트 1 < min 2 라 승격 거부.
    이것이 올바른 동작(§G — 얇은 증거로 가중치 뒤집지 않음). 폐회로는 개통됐고 일일 누적으로
    조여진다. 잔여 = EOD 스케줄 등재(launchd — owner 소관)
- [ ] **SH-5.5 정책 경계:** 알파 prior 조정과 사이징·리스크 정책 변경을 분리하고 정책급 변경은 owner 승인

상세: [`learn/plan.md`](learn/plan.md).

### SH-6 — 장기 무인 Shadow 운영

- [ ] **SH-6.1 active runtime manifest:** 현재 mode·boot ID·PID·expected loop를 단일 상태로 영속
- [ ] **SH-6.2 외부 watchdog:** hard-death·hang을 탐지하고 잘못된 과거 heartbeat는 무시
- [ ] **SH-6.3 자동복구:** Python 예외뿐 아니라 프로세스 종료 후 bounded restart와 crash-loop breaker
- [~] **SH-6.4 알림 신뢰성:** durable 기록 후 전송, 실패 재시도, 성공 후 dedup
  - **코어 배선은 완성**(2026-07-20 실사): notifier 실전송(httpx POST·비차단 큐·flush·httpx 로거 음소거)·
    `make_alert_sink` durable-before-notify(log.critical → alerts.jsonl → fan-out)·두 루프 producer
    (live ~40 sites·shadow 전이/로드실패/워치승격)·컴포넌트 테스트 39+. chat_id 실값 설정됨.
  - [x] **① 토큰 gate 해소(owner probe 2026-07-20)**: `TelegramNotifier.from_settings(...).enabled`
    = **True**(실토큰). 배선이 실제 폰 전송으로 이어짐이 확정됐다.
  - [x] **② heartbeat_check 배포 완료(2026-07-20)**: `com.stockbot.v3.heartbeat.plist` 신설·사용자
    LaunchAgent 설치. 60초 주기·threshold 180s·`--env-file env/trade.env`·Shadow `--loops observe`로
    등록했고, 최초 실행 `exit code=0`·`observe=fresh`·`alerted=false`를 launchctl/로그에서 확인했다.
  - [x] **③ digest.plist env 배선 완료(2026-07-20)**: 저장소·설치본·launchctl ProgramArguments 모두
    `--env-file /Users/ljm/STOCKBOT_V3/env/trade.env`를 포함한다. 즉시 테스트 발송은 하지 않았으며 다음
    평일 16:20 예약 실행부터 실제 발송 결과를 운영 로그로 확인한다.
  - [x] **④ runner supervise alert 배선 완료(2026-07-20)**: shadow·live 양쪽 supervise 에 partition
    기반 alert sink 주입 → HALT 시 log.critical + alerts.jsonl durable + 텔레그램. SupervisorReport
    구조화 로깅 + flush(10s). lead 실측: runner 조립 partition.log_dir 이 실제 봇 경로
    (`data/ledger/counterfactual`)와 일치 확인·테스트로 박제(shadow/live parametrize).
  - [ ] **⑤ (owner 정책) shadow would-halt 알림**: 현재 `capital_halt_episodes` 는 record+표면 노출만이고
    텔레그램 fan-out 없음. 폰에서 would-halt 를 받고 싶은지 owner 판단 후 배선.
- [x] **SH-6.5 환경 위생:** 완료(2026-07-19). 토큰 캐시(access_token=비밀 at-rest)는 mkstemp 로 이미 0600 이었으나 회귀 락이 부재 → atomic_json primitive + KIS 토큰 캐시 E2E 양쪽에 0600 락 신설(chmod 0644·비-mkstemp 리팩터 시 world-readable 회귀 차단). 비밀 redaction 은 기존 다층 커버(`test_kis_config` repr/redacted·`test_live_boot`·`test_order_loop` boot_redacted·`test_logging`), httpx 라이브러리 로거 음소거는 [[feedback-http-client-secret-leak]]로 기배선. env/*.env 는 사용자 소유(앱 미기록)
- [~] **SH-6.7 kill 경로가 취소에 의존하지 않을 것:** KRX CB 3단계(−20%)는 취소호가 포함 전 호가 접수 불가. **현재 shadow 시스템은 코어 만족(2026-07-20 직접 조사)** — `kill_switch.py` 에 cancel/flatten 로직 전무(상태 플래그일 뿐), kill=**신규 진입 동결**(거래소 수락 무의존 → CB-3 에서도 작동), resting BUY 는 phantom-flat 주장 없이 CRITICAL 수동취소 알림(`order_loop.py:5139-5152`). 테스트 락 = `test_kill_switch_blocks_entry`·`test_kill_switch_alerts_on_resting_buy`(자동취소 L3 deferred 명시)·`test_risk_engine` KILL_SWITCH_ON. **잔여=L3 자동취소 slice(라이브 점화)**: 그때 CB-3/하한가 lock 거부를 phantom-flat 로 처리 금지(거부=여전히 위험·재개 시 재시도·operator 알림·브로커 truth reconcile) — 요구사항 [`execute/plan.md`](execute/plan.md) 등재
- [x] **SH-6.6-coverage 품질게이트 사망 교정(2026-07-21):** `[tool.coverage.run] source` 가 flow_V2
  재설계로 **삭제된 3패키지**(engine·v3_discord·v3_trader)를 가리켜 coverage 가 아무 파일도 계측하지
  않았고 `fail_under=70` 이 공허하게 통과해 왔다. 현행 경로(trade·us_trade·surface·dashboard)로 교정 →
  **실측 92%**. 잔여 = mypy 463건(아래 SH-6.6 본항)
- [ ] **SH-6.6 품질 게이트:** pytest·ruff·mypy·coverage·문서 링크 검사가 실제 현행 source에서 통과

상세: [`infra/plan.md`](infra/plan.md), [`surface/plan.md`](surface/plan.md),
[`SYSTEM_CHECKLIST.md`](SYSTEM_CHECKLIST.md).

### SH-7 — Shadow 성과 승격 기준

**2단 구조 (owner 승인):** Tier 1 = Phase 1 졸업(정확히 작동하고 파산하지 않는가) · Tier 2 =
실자본(엣지가 우연이 아닌가). Phase 1 완료는 **엣지의 통계적 증명이 아니다** — 검정력 기준 필요
표본이 155~619거래라 Phase 1 완료 조건이 될 수 없다. **owner 결정(2026-07-20)**: Tier1 표본 30 ·
Tier1 net expectancy≥0 · Sharpe 0.4·편중 50/40·cushion 절대값 유지 · MDD k 보수적 조임 안 함
(잠정·Tier1 shadow 조정 가능·Tier2 관측 前 고정). 승인 상세 = [`learn/plan.md`](learn/plan.md) 조정 정책.

- [x] **SH-7.1 표본 계약:** 고정 완료 — [`learn/plan.md`](learn/plan.md) §표본 계약
- [x] **SH-7.2 성과 계약:** 고정 완료 — [`risk/plan.md`](risk/plan.md) §승격 판정 계약
- [x] **SH-7.3 안정성 계약:** 고정 완료 — 같은 절(가용성 = 안전 운영 시간 비율, raw uptime 아님)
- [~] **SH-7.4 판정 리포트:** 기준별 PASS/FAIL/INSUFFICIENT 자동 리포트.
  - [x] **지표 1-5(순수 측정):** `promotion_metrics.py`(2026-07-20) — 연속손실(GSW E·x95+관측)·
    P&L집중도(HHI h⁺/h⁻·effN)·최대편중·회전 cushion·net-R MDD(E[MDD]=1.2533σ√T). hand-computed
    13테스트·독립검증. net 기준 MDD 포함(재작성 완료). `shadow_trade_summary` net 승격도 완료(00c5d98).
  - [~] **지표 6(안정성) = 6축 중 "누락 event" 착수(2026-07-20)**: 결함 클래스 = "생산자는 있는데
    누적기가 없다"(조사 2트랙 독립 수렴). 6축 판정: 가용성비율=MISSING · heartbeat 단절수=PARTIAL
    (writer·180s 임계 있음·**스케줄러 plist 부재**·회복 시 마커 삭제로 누적 불가) · supervisor HALTED=
    PARTIAL(supervise 실코드·`runner.py:514`가 shadow 경로서 반환값 폐기+alert 미전달 = live 대비 관측
    비대칭) · 상태손상=MISSING(감지 8곳 전부 log만·카운터 0) · 누락event=MISSING → **일부 착수**.
    - [x] **누락event 비가역분(658fed2)**: `_emit` 원장 기록 실패를 `journal_emit_failure_total`(단조)
      +표본 200캡으로 세어 D7 영속·`performance.journal_health` 미러. 비-dict book 복원 무로그 return
      정직화. **부수 실사고**: `capital_halt_summary`가 최상위 읽어 would-halt 패널 항상 count 0
      (persist는 equity 하위) — `_equity_block()` 통일 + 배치 락 테스트(실 _persist 산출물).
    - [ ] **가용성 비율(설계 확보·hot-path 배선은 개장 후)**: 분모=확정 KRX 세션표(관측파일 아님 —
      죽은 시간이 100%로 계산되는 함정 차단) · 분자=같은 boot_id·seq+1·Δ≤120s 연속 체크포인트가
      증명한 GOOD 구간만. tri-state(stale/reconcile/order-rtt): UNKNOWN은 분자 0(GOOD 승격 금지). shadow
      무주문 order-rtt는 검증된 attempt=0∧outstanding=0일 때만 N/A-중립. 30s 주기 체크포인트를
      `availability-YYYY-MM-DD.jsonl`(append_dated_jsonl)로. 상세 = [`infra/plan.md`](infra/plan.md).
      **선결 3건**(추측 금지): ①shadow 계측 대상 루프 확정(order heartbeat가 6월 유령 stamp라 즉시
      단절 오염) ②"reconcile 정상" 양성 이벤트 정의(현재 무기록=정상↔미실행 구분 불가) ③shadow HALT
      alert 채널(`runner.py:514`).
    - [ ] **상태손상 카운트 = SH-4.5** · **heartbeat 스케줄+누적 = SH-6.2** · **supervisor HALT 영속·
      alert = SH-6.2**(`runner.py:514` 반환값 소비). builder ENTRY-없는-EXIT(`closed_trade_builder.py:96`)
      typed diagnostics = SH-5.2 — **경고는 남기되 미집계**가 정확한 서술이다(적대검수 정정: "조용히
      drop"은 부정확). 전부 사후 창 판정 가능(관측일 유실 위험 0)이라 개장 후 배선. 부재 데이터로
      지표 날조 금지.
    - [ ] **같은 클래스 잔여 인스턴스(적대검수 T6 발견)**: `DenyLedger.record` 가 예외를 삼키고 세지
      않는다 — "생산자는 있는데 누적기가 없다"의 또 다른 미해소 인스턴스(deny 기록 유실 = 반사실
      코호트 SH-5.3 의 표본 손실인데 무인지). 소유 = SH-4.5(상태손상 카운트와 같은 원장에 합류).
    - **집계 경계(오독 방지)**: `journal_emit_failure_total` 은 **emit 호출 실패**만 센다. ENTRY-없는-EXIT
      가 emit 실패가 **아닌** 원인(파티션 reader span 경계·retention eviction)으로 생기면 두 표면 어느
      쪽도 집계하지 않는 **공유 사각**이다. 또 이 수치는 "손실 거래 수"가 아니라 0/비0 방향성 경보다
      (ENTRY_SNAPSHOT 실패만 실제 거래 소멸 · TRADE_CLOSED=OPEN 고착 · FILL=체결 회계 열화).
  - [x] **리포트 생성기 + 대시보드(2026-07-20):** `promotion_report.py`(a0e6b4a) — gross% adapter·
    정렬 소유(생성기)·Tier 임계 config(owner 값)·None≠PASS·표본부족=INSUFFICIENT·net SSOT·테스트 7.
    대시보드 "Tier-1 승격 판정" 패널(74defe3) — 종합+기준별 verdict·측정만·날조 0. owner 결정 반영
    (cost_cushion 절대값·MDD k 잠정·Tier1 30).
  - 잔여 = 지표 6(안정성)만. Tier-2(실자본)는 config·층화 별도(Phase-6·확장점 명시).
- [ ] **SH-7.5 대표님 승인:** Phase 1 완료와 Phase 2 착수 승인

수치 임계는 데이터가 나온 뒤 유리하게 바꾸지 않는다. 먼저 기준과 변경 규칙을 고정하고 측정한다.
임계 변경은 owner 승인 + 변경 시각·사유 기록 + 변경 이후 표본으로만 재판정한다.

## 3. 현재 착수 순서

1. **SH-1 범위 잠금** — 무엇을 완성할지 먼저 확정
2. **SH-2.1 limiter 충돌**과 **SH-6.5 env 권한** — 실데이터 신뢰성·비밀 보호
3. **SH-1.2 + SH-3.1** — 필수 전략의 끝→끝 실제 배선 감사
4. 배선 감사에서 확인된 missing/unwired를 SH-2~SH-5 소유 계층에 배정
5. **SH-6 운영 안정성**을 닫고 장기 Shadow 관측 시작
6. **SH-7 사전 고정 기준**으로 Phase 1 완료 판정

Phase 2 Dashboard의 신규 기능 확장, Phase 4 live 주문 구현, Phase 5 Discord 기능 확장은 이 큐를
앞지르지 않는다. 단 Phase 1의 관찰·안전 검증에 필요한 최소 surface/alert 작업은 허용한다.

### 다음 개장(2026-07-21 월) 첫 실측 확인 — 1회성 조율 (완료 후 이 절 삭제)

주말 배포분(LLM 3채널·R2~R5·O-트랙·KR-EC·14b)의 **첫 실장중 검증**. 코드는 전부 가동 중 —
확인 없이 넘어가면 조용히 스킵되는 것만 모았다. 각 소유 SH에 이미 귀속돼 있고 여기는 조율표다.

- [ ] 유효 레짐·국면(posture) 행 **양성 실렌더**(첫 스캔 provenance 부터 — 대시보드 "오늘의 판")
- [ ] 14b 해석 실생성: 지연(900s 예산 내)·메모리 압력·틱 지연 무영향(`kis_calls_this_tick`·heartbeat)
- [ ] FRED econ_calendar 첫 실적재(아침 fetch = 진짜 키 검증·미적재 시 건의사항 재등재)
- [ ] kr_earnings 첫 장중(불타기 보류 채널 발화 로그) · LLM 3채널·situational bias 첫 실발화 카운트
- [ ] stale/신선도 실분포 수집 시작(SH-2.4 임계 보정 원천)
- [ ] probe: SH-2.5 선결(prod 콜지연 ×20·벌크 시세) · SH-2.2(FHPUP 1콜)
- [x] **owner 액션 2건 완료(2026-07-20)**: ①주/시세 앱키 분리 = **완료**(부팅 검증: 주키·시세키 설정됨·서로 다른 물리키·시세키에 계좌 없음) ②벌크시세 KIS 문서 확인 = **완료**(lead 1차출처 확인 — KIS 공식 저장소 `examples_llm/domestic_stock/intstock_multprice`: path `/uapi/domestic-stock/v1/quotations/intstock-multprice` · params `FID_COND_MRKT_DIV_CODE_1..30`+`FID_INPUT_ISCD_1..30`(J=KRX·NX=NXT·_1만 필수) · output 배열 종목식별 `inter_shrn_iscd`·현재가 `inter2_prpr` · 1콜 30종목). probe 스크립트에 확정 계약 반영 — fail-closed 해제, 장중 그대로 실행 가능
  - ~~legacy 예산 키 env 확인(SH-2.5③)~~ **불필요(2026-07-20 확인)**: `5a63616` 이 이미 "env/*.env 전수 0건(owner 확인)"을 선결로 fallback 을 삭제했고, 구 키 3종은 설정돼도 무시된다는 회귀 락이 실재·통과한다(`test_main_ignores_legacy_budget_keys` 3 파라미터). env 에 잔존해도 예산이 갈리지 않는다
- [ ] EOD: `KR_eod/tag_verdict/edge_2026-07-21.json` 3종 자동 산출 확인(prior 환류 첫 실행은 내주 월)

## 4. 세부 문서 책임

| 계층 | 상세 계획 | 구현 사실 |
|---|---|---|
| observe | `observe/plan.md` | `observe/README.md` |
| levels | `levels/plan.md` | `levels/README.md` |
| strategy | `strategy/plan.md` | `strategy/README.md` |
| entry | `entry/plan.md` | `entry/README.md` |
| risk | `risk/plan.md` | `risk/README.md` |
| execute | `execute/plan.md` | `execute/README.md` |
| manage | `manage/plan.md` | `manage/README.md` |
| learn | `learn/plan.md` | `learn/README.md` |
| infra | `infra/plan.md` | `infra/README.md` |
| shared | `shared/plan.md` | `shared/README.md` |
| surface | `surface/plan.md` | `surface/README.md` |

각 계층은 `plan.md → 코드/테스트 → README.md` 순으로 갱신한다. 계층 `plan.md`의
작업을 시작할 때는 반드시 이 파일의 SH-ID에 연결한다.

## 5. 완료 보고 계약

```text
□ 닫은 SH-ID와 변경 파일
□ detector/producer → consumer/runtime 실제 배선 근거
□ 테스트·정적검사·실데이터 검증 결과
□ Shadow 주문 0 불변식
□ durable state/ledger와 Dashboard mirror 영향
□ 잔여 위험과 소유 SH-ID
□ 다음 착수 SH-ID
```

## 6. 역사

2026-07-19 이전 S/E/M/A/P/L, O-1~O-13, R-track, UPGRADE_CAMPAIGN의 **완료 기록**은
`docs/phases_archive.md`, 계층 README, git 이력에 보존된다. 과거 완료 ID를 열린 작업으로 재등재하지
않는다. 구 체계의 **열린 잔여**는 완료 기록이 아니라 위 SH 큐와 계층 plan에 승계돼 있다(2026-07-19
재편 유실 감사로 6건 재등재 — 이후 잔여는 SH-ID 없이 존재하지 않는다).
