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
  재기동에 반영**. C7(발주≠체결)은 SUBMITTED 전이와 보유/미체결 분리 reconcile로 구현 완료.
  C4/C5도 `select_pullback_support_zone` 단일 SSOT로 종결(전체 pullback 현재가 아래 최근접 zone,
  live/Shadow 동일 entry=zone high·`support_floor`=zone low; 011070 회귀 테스트). **잔여는 현재 구
  Shadow 프로세스 재기동 반영과 실데이터 관측뿐**이다.
- [ ] **SH-3.2 사건 기반 발화:** 단순 점수 임계가 아니라 전략별 확인 사건과 무효화로 YES/WATCH/DISCARD 결정
- [~] **SH-3.3 평일 발화 검증:** RETEST·LIMIT_UP·DAY_SCALP·종가 계열의 실데이터 발화와 skip 이유 확인
- [ ] **SH-3.4 미진입 정직성:** block/reject/wait/expire 이유를 누락 없이 영속하고 Dashboard에서 재생 가능
- [ ] **SH-3.5 parity:** Shadow와 향후 Live가 동일 입력에서 같은 진입 intent를 생성하는 계약 테스트
  - [~] **11전략 Shadow 관통은 완료(2026-07-21):** 실제 producer→rank→writer→Observe→Shadow→
    전략별 관리→청산→dashboard/promotion 단일 흐름을 11전략 모두 검증했다. 잔여 parity 1건은 loose
    사다리 조립 실패 시 Shadow가 원 `PULLBACK_LIMIT`을 복원하지만 live는 `no_submit`으로 끝나는 차이다.

상세: [`entry/plan.md`](entry/plan.md), [`strategy/plan.md`](strategy/plan.md).

### SH-4 — 체결 충실도·리스크·포지션 관리

- [ ] **SH-4.1 체결 모델:** 호가/분봉 기반 touch, gap-through, 지연, 부분체결과 거래비용의 보수적 Shadow 모델 확정
  - [x] **SH-4.1-partial(2026-07-21):** L1 수량까지만 BUY/SELL 체결하고 잔량·누적체결·fill seq를
    D7 영속한다. 재시작 누적, 사다리 잔여 risk/gross, 최종 closed_qty, depth 미상 `UNKNOWN_DEPTH`
    표기를 회귀 테스트로 고정했다. 전체 SH-4.1은 gap-through·지연 모델과 실런타임 관측이 남아 열린다.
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
- [~] **SH-4.5 상태 복구:** 손상 Shadow book은 원본 백업 후 `BROKEN`으로 신규 노출을 fail-closed하고,
  deny/closed-trade 조립 손실을 typed health counter로 승격했다. persist 전후 전 크래시 창·실런타임
  손상 주입과 Live parity가 남아 전체 완료로 닫지 않는다.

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
    조여진다. EOD LaunchAgent는 등재됐으나 07-21 실행은 외부 일봉 read hang으로 결과 파일 없이 종료됐다.
    requests/socket timeout과 일반 `except Exception`이 삼킬 수 없는 전체 deadline을 추가했으며, 잔여는
    수정 코드 반영 후 성공 실행 증거다.
- [~] **SH-5.5 정책 경계:** 비밀 제외 config+소스 fingerprint의 policy lineage, 단일 정책 cohort 승격
  게이트, `APPROVE/EDIT/REJECT` 감사 마커를 구현했다. 승인은 전략 파일을 자동 수정하지 않고 Shadow
  trial 계약만 동결한다. 잔여는 재기동 후 stamped 신규 cohort와 실제 승인/rollback 한 사이클이다.

상세: [`learn/plan.md`](learn/plan.md).

### SH-6 — 장기 무인 Shadow 운영

- [x] **SH-6.1 active runtime manifest(정적 검증):** mode·boot ID·PID·OS 시작시각·expected loop/thread·
  generation을 `active_runtime.json`에 atomic 영속. PID 재사용/start mismatch·clean stop 테스트 통과.
- [x] **SH-6.2 외부 watchdog(2026-07-21 운영 실증):** current manifest와 OS process identity를 대조하고
  alive-stale는 경보만, proven-dead만 재기동한다. 설치 LaunchAgent를 `runtime_watchdog`으로 교체했고
  `AbandonProcessGroup=true`로 one-shot 종료가 복구 러너를 죽이던 근본 원인을 제거했다. controlled
  SIGKILL 후 새 PID·boot ID·fresh heartbeat까지 71초에 자동복구, 중복 러너 0개를 확인했다.
- [x] **SH-6.3 자동복구(2026-07-21 운영 실증):** 5회/300초 durable breaker·선기록·flock 단일실행과
  새 manifest/OS identity 30초 bounded 재검증을 적용했다. restart 스크립트 exit 0만으로 성공 처리하던
  거짓 양성을 회귀 테스트로 차단했고, healthy 재확인이 durable `last_result`를 정정한다.
- [x] **SH-6.4 알림 신뢰성:** durable 기록 후 전송, 실패 재시도, 성공 후 dedup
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
  - [x] **⑤ watchdog 실전송·terminal receipt(2026-07-21)**: controlled hard-death 복구 incident가
    `ENQUEUED → SENT`로 영속됐고, healthy 반복 실행은 receipt를 추가하지 않았다. 메시지 ID는
    boot ID+판정으로 episode dedup된다.
  - [ ] **⑥ (owner 정책) shadow would-halt 알림**: 현재 `capital_halt_episodes` 는 record+표면 노출만이고
    텔레그램 fan-out 없음. 폰에서 would-halt 를 받고 싶은지 owner 판단 후 배선.
- [x] **SH-6.5 환경 위생:** 완료(2026-07-19). 토큰 캐시(access_token=비밀 at-rest)는 mkstemp 로 이미 0600 이었으나 회귀 락이 부재 → atomic_json primitive + KIS 토큰 캐시 E2E 양쪽에 0600 락 신설(chmod 0644·비-mkstemp 리팩터 시 world-readable 회귀 차단). 비밀 redaction 은 기존 다층 커버(`test_kis_config` repr/redacted·`test_live_boot`·`test_order_loop` boot_redacted·`test_logging`), httpx 라이브러리 로거 음소거는 [[feedback-http-client-secret-leak]]로 기배선. env/*.env 는 사용자 소유(앱 미기록)
- [~] **SH-6.7 kill 경로가 취소에 의존하지 않을 것:** KRX CB 3단계(−20%)는 취소호가 포함 전 호가 접수 불가. **현재 shadow 시스템은 코어 만족(2026-07-20 직접 조사)** — `kill_switch.py` 에 cancel/flatten 로직 전무(상태 플래그일 뿐), kill=**신규 진입 동결**(거래소 수락 무의존 → CB-3 에서도 작동), resting BUY 는 phantom-flat 주장 없이 CRITICAL 수동취소 알림(`order_loop.py:5139-5152`). 테스트 락 = `test_kill_switch_blocks_entry`·`test_kill_switch_alerts_on_resting_buy`(자동취소 L3 deferred 명시)·`test_risk_engine` KILL_SWITCH_ON. **잔여=L3 자동취소 slice(라이브 점화)**: 그때 CB-3/하한가 lock 거부를 phantom-flat 로 처리 금지(거부=여전히 위험·재개 시 재시도·operator 알림·브로커 truth reconcile) — 요구사항 [`execute/plan.md`](execute/plan.md) 등재
- [x] **SH-6.6-coverage 품질게이트 사망 교정(2026-07-21):** `[tool.coverage.run] source` 가 flow_V2
  재설계로 **삭제된 3패키지**(engine·v3_discord·v3_trader)를 가리켜 coverage 가 아무 파일도 계측하지
  않았고 `fail_under=70` 이 공허하게 통과해 왔다. 현행 경로(trade·us_trade·surface·dashboard)로 교정 →
  **실측 92%**. 2026-07-21 현행 전체 mypy 재검증은 **100파일 556건** 실패(아래 SH-6.6 본항).
- [ ] **SH-6.6 품질 게이트:** 2026-07-22 pytest **12,387 collected/full run exit 0(2 skip)**,
  변경파일 Ruff·import smoke·문서/상태 게이트는 통과. 전체 Ruff는 기존 probe unused-noqa 7건,
  mypy는 100파일 556건으로 실패하므로 본항은 열어 둔다.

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
    - [~] **가용성 비율(복합 계측 코드·리포트 배선 완료, 운영 증거 잔여)**: 명시적 실제 세션 open/close
      분모, same-boot·seq+1·wall+monotonic 순증·bounded-gap GOOD 구간만 분자로 인정하는 보수 rollup과
      progress heartbeat JSONL을 `<partition.log_dir>`에 구현했다. stale/reconcile/order-rtt raw 입력을
      저장하고 rollup 때 derived state를 불신·재계산하며, Shadow 무주문은 attempt=0∧outstanding=0∧
      telemetry_complete일 때만 N/A다. 대시보드 `promotion_report`도 이를 소비한다. 세션 권위/체크포인트
      부재·부분 coverage·불완전·손상은 INSUFFICIENT라 PASS 불가. KRX 공식 09:00~15:30 규정과 KIS
      CTCA0903R 전 날짜 개장/휴장 실측으로 2026-06-30..07-22 coverage authority를 생성했다.
      **2026-07-21 운영 반영 완료**: 현재 boot 첫 reconcile 전 입력은 UNKNOWN, 완료 후만 GOOD으로
      승격됨을 확인했다. 잔여는 **정규 개장 전체 구간의 실측 간격으로 bounded-gap 임계 확정**이다.
      원 계약: 분모=확정 KRX 세션표(관측파일 아님 —
      죽은 시간이 100%로 계산되는 함정 차단) · 분자=같은 boot_id·seq+1·Δ≤120s 연속 체크포인트가
      증명한 GOOD 구간만. tri-state(stale/reconcile/order-rtt): UNKNOWN은 분자 0(GOOD 승격 금지). shadow
      무주문 order-rtt는 검증된 attempt=0∧outstanding=0일 때만 N/A-중립. 30s 주기 체크포인트를
      `availability-YYYY-MM-DD.jsonl`(append_dated_jsonl)로. 상세 = [`infra/plan.md`](infra/plan.md).
      선결 3건 중 ①계측 대상=observe 파티션, ②reconcile cycle 완료+blocking/divergence count, ③Shadow
      HALT alert/receipt 소비는 코드·테스트로 종결. 운영 반영은 owner 승인 재기동/LaunchAgent reload 소관.
    - [ ] **상태손상 카운트 = SH-4.5**. heartbeat 스케줄+availability 누적과 supervisor HALT 영속·
      alert는 **2026-07-21 운영 실증으로 종결**. builder ENTRY-없는-EXIT(`closed_trade_builder.py:96`)
      typed diagnostics = SH-5.2 — **경고는 남기되 미집계**가 정확한 서술이다(적대검수 정정: "조용히
      drop"은 부정확). 전부 사후 창 판정 가능(관측일 유실 위험 0)이라 개장 후 배선. 부재 데이터로
      지표 날조 금지.
    - [x] **deny 원장 손실 계측(2026-07-21):** `DenyLedger.record` 실패를 health sidecar와 pending retry,
      단조 counter로 승격했고 promotion은 `TRACKED` 및 손실 counter 0이 아니면 fail-closed한다.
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

### SH-8 — 개발 루프 가속·판단 계층 (owner 지시 2026-07-21)

owner 문제제기 3건에서 등재. ①"뭐 하나 수정하면 다음날 기다리고, 또 결함 발견하면 또 다음날 —
한 달이 후딱 간다" ②"작업만 하고 plan/phase 기록을 안 한다" ③"내가 일일이 확인 못 하는 부분을
LLM 이 브리핑해달라". 근본 원인은 동일하다 — **수정과 검증 사이에 하루가 끼고, 진척이 손기록에
의존한다.**

- [x] **SH-8.1 오프라인 검증 하네스(2026-07-22 완료):** `scripts/replay_candidates.py` — 저장된 후보를
  현재 코드의 `build_trade_plan` 에 재투입해 4분류(불변/좌표변경/신규차단/신규허용)로 diff. 테스트 4건.
  **첫 사용에서 실결함 검출**: 눌림 앵커가 현재가를 걸치는 존을 버리고 -72.5% 단일선 존을 채택 →
  도달성 게이트가 차단 → 시나리오 소멸(217590 실증). 그 수리의 전후 비교도 이 하네스로 5초에 했다.
  **적용 대상** = 순수함수 계열(시나리오 좌표·랭킹·진입 판정·리스크·사이징). **대상 밖** = 체결·호가·
  세션 경계·외부 데이터 가용성(실장중 필요).
  실증(2026-07-21): 도달성 게이트(dd555aab, 15:39 커밋)를 당일 08:44/11:44 후보 131건에 소급
  적용해 5초 만에 판정 — 병리 3건(-55.2%/-37.1%/-35.4%) 차단·정상 56건 통과·과차단 0.
  적용 대상 = 순수함수 계열(시나리오 좌표·랭킹·진입 판정·리스크·사이징). **대상 밖 = 체결·호가·
  세션 경계가 개입하는 것**(슬리피지·부분체결·장중 타이밍) — 이건 실장중이 필요하다고 명시한다.
- [x] **SH-8.2 개발상황 자동 도출 표면(2026-07-22 완료):** `dashboard/progress_reader.py` +
  `/progress`·`/api/progress`. **손기록 미참조**(plan/PHASES 를 읽지 않음 — 기록 누락이 화면에
  재현되는 것을 구조적으로 차단). 3섹션 = ①계층 11개 실증(코드 규모·테스트 참조수·런타임 산출물·
  최신 mtime·최근 커밋 → 가동/정체/미가동/매핑미정의 판정, 계층→산출물 매핑은 producer `file:line`
  근거 주석 명시) ②자동 검출(호출부 0건 후보 10건·자백형 dead code) ③계측 완결성(원장 필드 채움률).
  검증 = lead 독립 측정값과 일치(07-21 policy_version 0/2 · excursions 1/1 · 07-02·07-13 excursions 0/N).
  **잔여**: `execute`·`risk` 의 "미가동" 판정이 이벤트-조건부 산출물(kill 토글·reconcile 발생시에만
  생성)이라 오독 소지 — 문구 세분화 필요. 자백 키워드 `deferred` 가 정상 용어와 충돌해 241건 오탐.
- [ ] **SH-8.3 로컬 LLM 장마감 브리핑:** 실시간성을 포기하고 로컬 14b 를 **장마감 후 배치**로
  한정한다(실측 근거: M4 에서 판단 1건 57~91초 — 장중 불가). ①당일 매매 복기 ②자가 회고
  ③owner 브리핑(코드 어디가 문제인지·어디서 데이터가 안 들어오는지·무엇을 보완할지).
  SH-8.2 산출 위에 얹는다. **모델 하한 = 14b**(실측: 7b 판단 정확도 1/8 vs 14b 7/8, Fisher p=0.0101).
  **기계적 비교(밴드 안/밖·임계 초과)는 LLM 에 시키지 않고 코드가 계산해 넘긴다** — 14b 도 1/8 틀렸다.
- [ ] **SH-8.4 LLM 판단 계층 (하드웨어 선행):** 진입 파라미터 산출·시나리오 구체화. RTX 3090 24GB
  도착 후 착수. 출력 계약 = **2단계**(도구 루프는 자유형식·최종 수치만 스키마 강제 — 같은 턴에
  둘 다 요구하면 도구 호출이 0으로 붕괴, 실측). 코드가 받을 때 **교차 불변식 검증 필수**
  (action=WAIT ⇒ size_fraction 무시·entry 는 밴드 안·stop 은 계획값 일치, 위반 시 fail-closed).

- [x] **SH-8.5 코스닥 인덱스 일봉 공급 수리(2026-07-22 완료):** 결손 실측 = kosdaq 5거래일 연속
  (마지막 값 07-14 · 292 평일 중 23일 8%) · kospi 19일(7%). 이 결손이 `market_context` 의
  trend/volatility/composite 를 전부 null 로 만들어 "오늘의 판"이 "—" 였다 — **계산 결함이 아니라
  입력 부재.** 근본원인 = `refresh_cache` 가 `d not in cache` 로 재시도 판정하는데 `_fetch_one` 이
  실패도 `None` 으로 반환해 **한 번 실패하면 영구 고착**(주석은 "재시도 가능"이라 잘못 믿고 있었다 —
  두 함수의 가정 불일치). 수리 = `FetchFailed` sentinel(예외·빈 응답 = 실패 → 캐시 안 함) + 최근
  10거래일 창의 기존 None 강제 재시도(마이그레이션 없이 자동 복구·139건 중 10건 전환) +
  `failures` envelope 영속(SH-8.7 이 소비). **잔여**: KRX 실응답 형태 가정(빈 응답=실패)은 미검증 —
  재기동 첫 관측에서 `failures` 필드로 확인.
- [~] **SH-8.6 워치리스트 시세 마크 수리(2026-07-22 부분):** 실측 = 50행 중 47행이 39.8시간 경과
  (이틀 전 종가 표시) · 25행은 `current_price == capture_price`(등록 후 한 번도 마크 안 됨).
  소비 구조(라이브 마크 → EOD 폴백 2단)는 정상 배선돼 있었다. **원인 2건 중 1건만 수리**:
  ②EOD 마크가 장 마감 후 갱신 안 됨 — 정규 스캔 마지막 창이 15:20 마감이라 당일 완료봉을 못 잡고,
  16:10 MEASUREMENT 슬롯은 `watchlist_store` 가 Q6(코호트 오염 방지)로 **구조적 미주입**이라 마크 훅
  자체가 안 돌았다. 수리 = `watch_marks_store` 신설(등록/제거는 여전히 미주입 — Q6 불변식 유지,
  `run_measurement_scan_once` 시그니처에 `watchlist_store` 부재를 테스트가 강제) + `run_scan` 에
  상호배타 `elif` 분기 + read-only `store.load()` 만. 날짜 판정은 provider 층
  `latest_completed_session` 재사용(이원화 0). **미수리 = 원인 ①** 라이브 마크가 프로세스 메모리라
  재기동 시 소실·장중 최신성 미개선(별도 SH 필요). **미검증**: 안전 검수기 불가로 테스트 실행·실
  데이터 시뮬레이션을 lead 가 재현하지 못함(코드 리뷰만 완료) — 검수기 복구 후 재검증 필요.
- [x] **SH-8.7 데이터 사망 검출기(2026-07-22 완료):** owner 문제제기 — *"실시간이 없어진 채로
  남아있는게 너무 많아, 내가 일일이 다 찾아야 하냐"*. 근본 원인 = **정직-실패 규약(`blank_reason`)이
  반만 적용**. `us_market` 은 쓰지만 죽은 경로들은 아무것도 남기지 않아 화면의 "—" 가 "정상적 부재"인지
  "사망"인지 구분 불가. `dashboard/progress_reader.py` 에 `data_health` 섹션 신설(read-only ·
  `/progress` 최상단) — A 신선도 위반(섹션별 근거 기반 임계, 워치리스트 eod_close=33h·라이브 마크는
  producer 의 기존 `current_price_stale` 승계·candidates/sector_rs/intake_funnel 은 producer
  `scan_freshness()` 승계·us_futures=600s) B 결손 연속일(평일만·기본 2일·env
  `DATA_HEALTH_HISTORY_GAP_MIN_DAYS`) C blank_reason 미설정(상단 10섹션 + `market_context` regime
  필드 특칙) D `krx_index_history.py` 의 `failures` envelope(SH-8.5 가 남긴 것 — 이전엔 아무도
  안 읽었다) 소비. 실 저장소 재현(2026-07-22): A=워치리스트 47/50행(39.8h대 경과) B=kosdaq 5거래일
  연속(마지막 값 07-14) C=`candidates.market_context.{kospi,kosdaq}` regime 필드 전부 None 인데
  blank_reason 은 None(SH-8.9 폴백 데몬이 아직 가동 프로세스[PID 14070]에 미적용이라 실제로 계속
  발생 중인 증상 — SH-8.9 항목의 "잔여" 참조) · 위반 0건(오탐 미관측, 임계는 전부 producer 코드
  file:line 근거 또는 파생 evidence). 잔여 위험: 워치리스트/결손-연속일 임계는 KRX 공휴일 캘린더를
  모른다(주말만 제외) — 공휴일 인접 주에는 과탐지 가능(문서화된 한계, 미해소).
- [ ] **SH-8.8 KR 지수선물 실시간:** 코스피200·코스닥150 선물. **신규 기능**(사라진 게 아니라 미구현 —
  코드 심볼 참조 0건 확인). 현재 실시간 선물은 US(ES=F·NQ=F·Yahoo)만 존재. KIS 선물 시세 가용성은
  `scripts/probe_kis_futures.py` 계열로 먼저 판정한 뒤 착수.
- [x] **SH-8.9 시장 레짐 스캔-비의존 폴백(2026-07-22 완료):** owner — *"비어있으면 알아서 채워넣게
  해야하는거 아니야? 봇이 스캔 안하고 나중에 켜지면 그 다음날은 스캔전까지 계속 빈칸으로 있냐?"*.
  근본원인 = `market_context`(코스피/코스닥 trend/vol/composite)의 유일 producer(`build_market_context`)
  가 scan_orchestrator 안에서만 호출돼, 스캔이 안 돈 동안(재기동 직후·야간) 계산할 데이터
  (`index_history_cache_path` 캐시 264봉↑)가 이미 있어도 아무도 계산을 안 시켰다 — 계산 결함이 아니라
  스캔 종속. 수리 = `market_context_builder.refresh_market_context_cache_fallback`(저장된 지수 캐시만
  으로 네트워크 0 재계산·fingerprint 캐시) + 러너 상시 데몬(`_MarketContextFallbackScheduler`, 기동
  즉시 1회 + 300s 폴, env `MARKET_CONTEXT_FALLBACK_SEC`) + `market_context_fallback_path`(SSOT
  `trade/shared/paths.py`, `data/state/market_context_fallback.json`) + `surface_export._read_market_context`
  가 후보 파일에 market_context 가 없을 때만 이 폴백을 조회(**후보 파일 산출 우선 — 스캔 시점 사실이
  캐시 재계산보다 정확**)해 `source.kind="index_cache_fallback"`+계산시각+봉수를 스탬프. 대시보드
  "오늘의 판" 메타 문구가 스캔 산출과 캐시 폴백을 시각적으로 구분(`index.html` mcMeta). 실측(2026-07-22
  scratchpad 복사본): kospi 273봉→trend_state=bull·kosdaq 269봉→trend_state=sideways, blank_reason=None.
  **잔여**: 가동 중 프로세스(PID 14070)는 재기동 전까지 신 데몬 미적용(무접촉 제약 — owner 재기동
  승인 후 반영) · 스캔이 돌았으나 board index bars 만 결손인 경우(전량 null)는 이 폴백이 개입하지
  않음(현재 진단된 결함 클래스 밖 — board_context_provider[pykrx]는 별도 데이터 소스).

- [x] **SH-8.11 지수 소스 KIS 1차 전환(2026-07-22 완료 — SH-8.12 의 첫 조각):** SH-8.5 의 재시도
  로직은 방향이 틀렸다 — **KRX 가 애초에 안 주면 재시도로 못 고친다.** 그래서 소스를 뒤집었다.
  `krx_index_history.py` 에 KIS 1차 fetch(`build_kis_index_fetch_one` — 날짜범위 **1콜**을 메모이즈해
  KRX 의 "날짜당 1콜" 백필비용을 제거) + 실패 시에만 KRX 폴백(`build_kis_then_krx_fetch_one`) +
  출처를 날짜별로 `provenance` envelope(`{date: "kis"|"krx"}`)에 기록. 캐시/재시도/저장 스켈레톤을
  `build_regime_bar_source_from_fetch_one_factory` 로 추출해 KRX전용·KIS+KRX합성이 **단일 소스를
  공유**(이원화 0). `live_providers.build_krx_regime_bar_source` 가 기존 `_shared_quote_client_or_none`
  (P2-5 limiter 공유·자격증명 없으면 None fail-soft)로 KIS client 를 얻어 있으면 KIS 1차, 없으면
  KRX 단독으로 강등. 미래 캘린더일이 "확인된 비거래일"로 고착되는 SH-8.5류 회귀는 KIS 범위조회에
  `max_date` 상한을 구조적으로 강제해 차단. 기존 공개 계약(`build_regime_bar_source`·`refresh_cache`·
  `save_cache`·`load_cache`) 불변 = 기존 23개 테스트 무수정 통과, 신규 6개 추가.
  **검증(lead 재실행)**: `pytest tests/` **12199 passed / 2 skipped / 0 failed** · `ruff check` 통과.
  **실측(에이전트, KIS 콜 총 1회·원본 무접촉 사본)**: 결손 10건 중 5건(20260713/15/16/20/21)을 KIS 가
  메움 — 20260721 close=**753.34** (lead probe 값과 교차 일치). regime 재계산 BEFORE→AFTER:
  kosdaq `vol=None·composite=None` → **`vol='elevated'·composite='bear_elevated'`** (269→274봉),
  kospi 대조군 불변. **owner 가 지적한 "코스닥만 빈칸"이 실제로 해소됐다.**
  **잔여**: ①`KIS_RANGE_CHUNK_CAL_DAYS=120` 은 1콜당 실제 row cap 미확인 상태의 보수값(초과해도
  다음 청크가 이어받아 유실 0, 다만 백필 콜 수가 예상 ≈4회보다 늘 수 있음 — 실측 필요)
  ②`kospi_regime_feed.py` 의 KOSDAQ ISCD "1001·미확인 prior" 주석은 이번에 실측 확정됐으므로 정정
  대상이나 범위 밖(별도 SH) ③가동 중 PID 14070 은 재기동 전까지 미적용.

- [ ] **SH-8.14 실시간 축 전면 정직화 (owner 2026-07-22 지시):** *"봇이 실시간으로 보는게 뭔지 제대로
  확실히 하고 … 봇이 읽는거 확실하게 하자 코스피 코스닥 야간선물 변동성, 미국지수 변동성, 미국 우량
  섹터 (이거도 실시간) 진짜 좀 제대로 실시간으로 하라고"*. 화면의 미장 블록이 `표시 전용(코어 미소비)`
  라벨을 달고 있던 것이 발단 — **표시가 아니라 봇 소비가 본체**다.

  **⛔ 해외 지수선물(ES·NQ) = KIS 불가 확정 — 재조사 금지(2026-07-22, 20+콜 소진)**
  근거 전문 = `scripts/probe_kis_realtime_global.py` docstring. 요약:
  · 심볼은 **정확했다** — KIS 공식 마스터 `ffcode.mst`(`https://new.real.download.dws.co.kr/common/
    master/ffcode.mst.zip`) 대조 결과 `ESU26` = `E-mini S&P500-202609 · exch=CME` 실존.
  · TR·path·파라미터명도 KIS **공식 예제**(`examples_llm/overseas_futureoption/inquire_price`)와 완전 일치.
  · **공식 예제 심볼 `BONU25/BONU26` 조차 `rt_cd=0 "정상처리"` + 유효필드 0개**(빈 응답).
  · 앱키 2종(`KIS_QUOTE_*` 시세전용 · 주 키[계좌 보유]) **둘 다 동일**. 15+ 심볼 × 만기월 4종 시도 →
    응답은 둘뿐: 수용 심볼 = rt_cd=0 + 빈 데이터 · 비수용 = http 500.
  → **API 는 붙는데 데이터를 안 준다** = 계정 측 해외선물 **실시간시세 신청**(거래소별 유료 시세료 —
    해외선물 *거래* 권한과 별개) 미개통. **owner 만 해결 가능**(내가 코드로 뚫을 수 없다).
  → 그때까지 미장 선물은 **Yahoo 유지**. 억지 전환하면 화면이 빈칸이 된다.
  ⛔ **국내 지수선물**도 동일하게 불가 — `FHMIF10000000`+`101W09` 는 `output1`(선물) 이 비고 지수만
    준다. 다만 owner 의 "장중 실제 지수값·마감 후 마감값 유지" 요구는 **실시간 지수로 충족**된다.

- [x] **SH-8.20 대시보드 3화면 불일치 — owner "감시상태 개판" (2026-07-22 · 전수 실측·1건 수리):**
  owner 지적 3건을 실데이터로 전수 추적. 각각 성격이 다르다:
  - [x] **① "미스탬프" = 표시 결함(수리 완료)**: 반사실 오픈 포지션 "전략" 컬럼이 `strategy_id`
        부재를 "미스탬프"로 렌더(`index.html:1617`)하는데, `shadow_perf_reader._open_row`(:361)가
        **오픈 행에 `strategy_id`/`policy_version` 을 안 실었다**(청산 행 `_closed_row`:406 은 실음).
        원장엔 실값이 있는데 표시만 빠졌다. **수리 = `_open_row` 에 두 필드 추가**. 실측 확인:
        002020→`S06_trend_follow`·policy `policy-v1-5e979a…`(스탬프됨) · 012690→`S04_swing_breakout`·
        스탬프됨 · 413630→`S04`·policy None(구코드 진입분). 즉 정책은 실제로 대부분 스탬프돼 있었다.
  - [ ] **② 두 목록이 다른 종목 = 다른 시스템(정상 설계 + 좀비 1건)**: "반사실 오픈 포지션"
        (shadow_book·`positions`)=002020·012690·413630 **체결 포지션** vs "진입 후"(scenario queue·
        `scenarios.entered`)=261520 **SUBMITTED 미체결**. 둘은 다른 것을 추적한다(체결된 반사실
        포지션 vs 미체결 시나리오 상태) — 002020·012690 은 **정상 체결돼** shadow_book 으로 넘어가
        scenario_queue 에서 정상 evict 됨(좀비 아님). **261520 만 진짜 좀비**(현재가 None·SUBMITTED
        고착) = SH-8.18 이 설명하는 종목, 봇 구코드(PID 17012)라 미반영. **잔여**: 화면이 두 목록을
        나란히 놓아 "같은 것의 안 맞는 두 목록"으로 오독됨 — UX 구분 라벨 필요(체결/미체결).
  - [ ] **③ 워치리스트 "감시상태 개판" = 로테이션 5시간 밀림**: 95종목 중 현재가 값있음 71·None 24
        (24종목은 오늘 장중 **한 번도 폴링 안 됨** — EOD마크만·라이브마크 0). age 최소 0~**최대 340분**
        (5.6시간), 대부분 stale. `WatchSweeper`(observe_loop.py:883)는 owner 설계 "60분에 한 바퀴
        로테이션"인데 **실측 340분 = 5바퀴 넘게 밀림**. 원인 후보 = `due_symbols`(:942)의 버스트 캡
        `k=min(3, elapsed/step)` + step 게이팅(`step=interval_sec/n_total`≈38초 > 패스간격 20초라
        대부분 패스 k=0)이 로테이션을 설계보다 훨씬 느리게 함(이론상 11분인데 실측 340분 = 30배).
        세션 게이트는 `True`(장중 정상)라 게이트 문제 아님. **미수리 — 로테이션 속도 로직 수리 필요**
        (SH-8.6 워치마크 수리가 못 잡은 축). 정밀 원인(step 게이팅 vs 큐 재정렬)은 수리 시 확정.

- [~] **SH-8.19 leg2 fire idempotency 가 큐 원장을 우회 — 실거래 중복발주 위험 (2026-07-22 수정 ·
  safety 검수 대기):** SH-8.18 safety 검수가 잠재결함으로 짚었고, owner 가 *"발견하면
  해결해야지 얼렁뚱땅 넘기지 마라 · 내가 안 만들었다고 이 프로젝트 결함이 아니냐"* 고 지시 →
  별건이 아니라 **해결 대상**이다.
  **결함**: `fire_entry`(observe_loop.py:2775)의 double-fire 가드는 `scenario_id_for`→`_side_map`
  으로 큐 레코드를 찾아 `record_fire` idempotency 를 태운다. 그런데 `_side_map` 은
  `records_watching`(=**pre-position only**)에서 빌드된다(observe_loop.py:2691·2702). leg1 발화로
  종목이 `SUBMITTED_LEG1` 이 되면 **pre-position 이 아니라 side_map 에서 빠진다** → leg2 시도 시
  `scenario_id_for=None` → **line 2788 `return True`(발주 진행)로 idempotency 가드를 우회.**
  **영향**: shadow 는 ShadowBook dedup 이 막지만, **live 로 가면 leg2 재발화가 큐에서 안 막힌다**
  (pre-patch 부터 존재 — SH-8.18 이 만든 게 아니나 이 프로젝트 결함). 계획 사다리 2차가 중복 발주될
  수 있다 = 리스크 예산 초과.
  **수정 완료(2026-07-22, 2 hunk)**: ①`scenario_queue.ScenarioQueueStore.records_fireable()` 신설 =
  `_PRE_POSITION | {SUBMITTED_LEG1}`(leg2 는 SUBMITTED_LEG1 에서만 발화 — 전이표). `records_watching`
  (pre-position only) **불변**. ②`observe_loop` side_map 빌드를 `records`(=records_watching) →
  `self._store.records_fireable()` 로 변경. **`_cache`(candidate_view 재투입)는 여전히 records_watching**
  — 물리 분리(fireable 확대가 재투입에 안 샌다).
  **safety-auditor 재검수 결과(2026-07-22)**: **S0 없음 — 승인**. Q1(재투입 double-fire)·Q2(leg1
  오재발화) 반증 성공: SUBMITTED_LEG1 은 `candidates`(fire 루프)에 안 들어가고(재투입 불변), leg1
  재시도가 SUBMITTED_LEG1 에 도달해도 `mark_triggered` 가 불법전이 raise → `fire_entry` except →
  **return False(fail-CLOSED)** = 구 `return True`(fail-OPEN)보다 **안전 강화**. 238 테스트 통과.
  ⚠️ **정직 정정(S3 — lead 자기정정)**: 최초 "leg2 fail-CLOSED 두 번째 방벽 **달성**" 주장은
  **거짓이었다.** 검수가 잡았다 — **현 런타임 leg2 발주(`_submit_ladder_leg2`, order_loop.py:6378)는
  `fire_gate`/`record_fire(LEG2)` 를 아예 안 부른다**(`fire_gate` 는 leg1 에만 배선 — :3570·:4365,
  LEG2 는 order_loop 에 import 조차 안 됨 :110). 즉 큐 방벽은 **store·unit 에서만 참**이고 실제
  leg2 중복은 여전히 `ladder_leg2_markers`(fail-OPEN·마커 유실 시 이중매수) **단독** 방어다.
  이번 수정은 leg1 재시도 축의 안전 강화 + 미래 leg2 배선 대비 **defense-in-depth** 로만 실효.
  **실측**: 261520(SUBMITTED_LEG1) records_fireable 복구(25) · records_watching 24 불변 · 회귀 2건 ·
  전체 12387 통과·lint 통과.

- [~] **SH-8.19b leg2 큐 방벽 런타임 배선 (2026-07-22 배선 완료 · safety 검수 대기):**
  SH-8.19 가 store 층 방벽을 준비했으나 런타임 leg2 발주(`_submit_ladder_leg2`)에 배선 안 됐던 것을
  **실제로 배선**했다(4단): ①`import LEG2` ②`_submit_ladder_leg2` 게이트 체인에 `fire_gate(symbol,
  trig.strategy_id, LEG2)` 추가 — 모든 리스크/노출 게이트 통과 후·마커 persist **직전**(fire-after-risk,
  leg1 :3570 동형), 막히면 `reason="leg2_refire_blocked"` no_submit ③`_tick_ladder` 파라미터 + 두
  leg2 호출(leg2_fill·leg2_early)에 전달 ④`order_tick` 의 `_fire_gate`(leg1 이 쓰던 것) 정의를
  `_tick_ladder` 호출 위로 이동(구 위치가 아래라 UnboundLocalError — 테스트가 잡음) + 전달.
  이제 leg2 재발화가 `ladder_leg2_markers`(fail-OPEN) + **큐 record_fire(fail-CLOSED)** 두 겹으로
  막힌다 — 마커 유실 시에도 큐가 이중매수를 봉쇄.
  ⚠️ **첫 배선(위 4단)은 런타임 no-op 이었다 — safety 검수가 적발(2026-07-22)**: leg2 만
  `trig.strategy_id`("S01_orb")를 넘기는데 side_map 은 **playbook**("INTRADAY_ORB") 키라 항상 miss →
  `fire_entry` 가 "큐 무관"으로 `return True` → leg2 큐 idempotency **한 번도 안 탐**. 내 회귀 테스트가
  `fire_gate` 를 직접 람다로 주입해 **실경로를 우회**한 탓에 통과로 보였다(거짓 실효). owner 지시로
  진짜 해결 = **3건 묶음(하나만 고치면 latent S0 — 정상 leg2 전량 차단)**:
  · **(a) side_map 축 이중 인덱싱**(`observe_loop` side_map 빌더): 각 record 를 `(symbol,playbook)`과
    `(symbol,strategy_id=resolve_strategy(playbook).strategy_id)` **두 키**로 등록 → leg1(playbook)·
    leg2(strategy_id) 둘 다 HIT. 두 문자열 서로소라 충돌 0·leg2 호출부 무변경.
  · **(b) fire_entry leg2-aware**(`observe_loop`): `leg==LEG1` 일 때만 `mark_triggered` 호출. leg2 는
    이미 SUBMITTED_LEG1(발화 완료 지점)이라 mark_triggered 를 부르면 SUBMITTED_LEG1→TRIGGERED **불법
    전이**로 정상 leg2 전량 차단됐다(검수 latent S0). 스킵 후 `record_fire(LEG2)` 직행(SUBMITTED_LEG1
    요구 충족·멱등은 record_fire 첫 줄이라 무관하게 작동).
  · **(c) persist 순서 대칭**(`_submit_ladder_leg2`): fire_gate 호출을 **마커 persist 성공 후·broker
    발주 전**으로 이동. 구 위치(마커 前)면 record_fire 가 큐 SUBMITTED_LEG2 를 먼저 커밋한 뒤 마커
    persist 실패 시 큐만 오염돼 정상 재시도가 영구 차단됐다(검수 S2). fire_gate=False 면 방금 쓴 마커
    롤백+re-persist+no_submit.
  · **(파생) records_fireable 확대**: `+SUBMITTED_LEG1` → `_PRE_POSITION | _SUBMITTED`(LEG1+LEG2).
    E2E 가 잡음 — 첫 leg2 fire 후 SUBMITTED_LEG2 가 side_map 에서 빠지면 재시도가 다시 우회. LEG2 도
    매핑해야 record_fire 멱등이 재시도를 막는다. terminal 만 제외(handoff 는 별도 조회·직교).
  **실경로 E2E(검수 지적 테스트공백 봉합)**: `test_fire_entry_leg2_hits_queue_idempotency_via_
  strategy_id` — leg1 발화→SUBMITTED_LEG1→**strategy_id 축**으로 leg2 fire_entry: 첫 True(SUBMITTED_LEG2
  커밋)·재시도 False(멱등 차단). `fire_gate` stub 이 아니라 **실제 fire_entry→record_fire** 를 구동한다.
  + `test_side_map_indexes_both_playbook_and_strategy_id_axis`(양축 HIT) + fireable 테스트 갱신.
  전체 **12390 통과·lint 통과**. **잔여**: safety-auditor 3건 최종 재검증(진짜 fail-CLOSED·persist 대칭)
  대기 → 통과 후 봇 재기동 일괄 반영. live 무발주(Phase 4)에서 실증.

- [x] **SH-8.20③ 워치 로테이션 5시간 밀림 수정(2026-07-22 완료):** SH-8.20③ 결함(설계 60분인데 실측
  321분)의 근본 = `WatchSweeper.due_symbols`(observe_loop.py:942)의 `k=min(3, int(elapsed/step))` 이
  `step=interval/n`(≈38초) > 패스 주기(≈20초)라 절반 이상 패스가 0종목을 냈다(실측: 첫 66분 200패스
  중 142패스가 0종목). **수정 = 진도 기반 방출**: 사이클 시작 시각·크기·방출누계를 추적해
  "경과비율×사이클크기" 목표 진도에 못 미친 만큼 방출(패스 주기·k=0 반복과 무관하게 interval 완주).
  버스트 캡은 유지(콜 폭증 방지)하되 진도 따라잡기 허용. **실측 시뮬: 321분 → 60분(설계 목표 일치)**.
  회귀 테스트 1건(실제 20초 패스 주기로 전 큐가 interval 안 완주 — 기존 테스트는 25분 큰 스텝이라
  이 결함을 못 잡았다). 전체 통과·lint 통과.

- [~] **SH-8.18 SUBMITTED 좀비 — 시세 폴링이 pre-position only 라 제출 종목이 시세를 잃음
  (2026-07-22 · owner 화면 발견 · safety 검수 통과):**
  owner 화면 "진입 후 3건"(002020·261520·012690)이 **전부 미체결·현재가 빈칸**. 실측 추적 결과:
  · 세 종목 다 `SUBMITTED_LEG1`·`fired_legs=['leg1']` 인데 체결 안 됨(shadow 인데도).
  · 라이브 마크(`data/state/marks.json`): 002020 = 5시간 전(00:02) 멈춤·`stale` · 261520/012690 = 마크
    아예 없음. 같은 파일에 방금 갱신된 종목(005380 등 36개)은 멀쩡 → 관측 루프는 살아있는데 이 셋만 빠짐.
  **근본원인**: 시세 폴링 심볼 집합(`observe_loop.py:1095` `entry_ledger.watching_symbols()`)이
  `ScenarioReloader._records_fn`(=`records_watching` = **pre-position only**)에서 왔다. 종목이
  `SUBMITTED_LEG1` 이 되는 순간 폴링에서 빠짐 → **시세 갱신 정지 → shadow 체결 판정 불가 →
  SUBMITTED 영구 고착(좀비)**. 화면엔 "진입 후"인데 현재가 빈칸. **2026-07-20 스윙-후보이탈 실사고와
  같은 병의 SUBMITTED 판**(그때는 후보이탈만 부분 수리하고 상태-이탈은 안 잡음).
  ⚠️ owner 질문 *"닿았는지 반등했는지"* = **판정 불가가 맞다** — 애초에 장중 시세를 안 받았으니
  진입가 도달 여부를 알 데이터가 없다. lead 최초 "가격 미도달" 단정은 **틀렸다**(현재가 한 점으로 넘겨짚음).
  **수정(2 hunk)**: ①`scenario_queue.ScenarioQueueStore.symbols_live_for_polling()` 신설 —
  `state not in _TERMINAL` 인 모든 레코드의 **심볼만** 반환(pre-position+SUBMITTED+IN_POSITION).
  ②`observe_loop.ScenarioReloader.watching_symbols()`(폴링용)가 `_records_fn`(리로더) 대신 store 의
  새 함수를 **직결** 호출. **리로더 경로(`current()`→`_records_fn`=records_watching)는 불변** —
  재진입 double-fire 방지 유지(두 관심사 물리 분리).
  **실측 증명**: 구 폴링 22종목(SUBMITTED 3종 빠짐) → 신 폴링 25종목(002020·261520·012690 복구),
  리로더는 22 그대로. 회귀 테스트 2건(SUBMITTED 폴링 포함·리로더 제외 · terminal 폴링 제외).
  **safety-auditor 검수 통과(2026-07-22 · SH-8.18)**: **S0 없음**. 적대 검증 5축 전부 accepted —
  ①리로더/재투입 경로(`current()`→`records_watching`) 불변 ②폴링 확대는 `get_snapshot()` 순수
  시세조회에만 닿고 게이트(`candidate_symbols`)·진입 dry-run(`candidates`)·fire 루프는 안 닿음
  (lead 코드 재확인: observe_loop.py:1103-1104 폴링→시세만 · :1124 게이트=candidate_symbols ·
  :1114 no order client) ③`_scn_syms`(2516)는 대시보드 현재가 표시 전용 ④4중 방어는 observe 루프가
  아예 주문 능력 없음(order_loop 소관·폴링 메서드 미참조) ⑤shadow fill 은 별개 경로라 오가격 체결
  없음. **검수가 짚은 잔여 2건은 이 수정이 만든 게 아님**: (S2 잠재) leg2 fire idempotency 가 큐가
  아닌 ShadowBook/order_loop dedup 에 의존 — pre-patch 와 동일(회귀 아님·S5-4 큐 소관) · SUBMITTED
  상태기계 도입은 이 worktree 의 더 넓은 변경이나 double-fire 속성은 보존(SUBMITTED 도 ENTERED 처럼
  `records_watching`·`_PRE_POSITION` 양쪽에서 제외).
  **잔여**: 전체 pytest·봇 재기동 반영 = SH-8.16 완료 후 일괄. **"진입 후" 표시 구분**(제출 vs 체결)은
  별건(아래).
  이 폴링 수정으로 좀비가 풀리면 SUBMITTED→ENTERED 로 자연 전이돼 대부분 해소되나, owner 가 원한
  "제출/체결 화면 구분"은 `surface_export.py:1369`(`records_pending_reconcile` 을 entered 로) 별도 판정 필요.

- [x] **SH-8.17 STRONG breadth 모순 조사 — 거짓 경보(2026-07-22 종결):** lead 가 후보 파일에서
  `provenance.market_regime="STRONG"` vs `market_context.breadth_health=None` 을 "모순"이라 의심했으나
  **파일 스키마 오독이었다.** `build_market_context` 가 만드는 `MarketContext` 에는 `breadth_health`
  필드가 **애초에 없다**(board별 sub-state[kospi/kosdaq]만 담음). breadth 스칼라는 별도로 provenance
  최상위 `market_regime` 에 실린다(`scan_orchestrator.py:683` `market_regime=breadth_health`,
  `:684` `market_context=market_context_dict` — **다른 슬롯**). `mc.get("breadth_health")` 가 None 인
  것은 정상이고, 찾을 위치가 틀렸다.
  **STRONG 은 진짜 산출값이다(로그 실증)**: `market_breadth_regime health=STRONG · ad_ratio=2.132 ·
  members=2650`. **2650 종목 전량 tape** 에서 계산됐고 ad_ratio 2.132 는 SH-8.12-B 가 경고한 30행
  붕괴값(30.0)과 전혀 다르다 — **그 함정은 터지지 않았다.** 시장이 실제로 강세(상승 2:하락 1)여서
  STRONG 이 나온 것.
  **KRX 죽음 ↔ breadth 생존 공존 해소**: 오늘 죽은 `KRX data blocked→KIS fallback` 은 **스캔 종목
  bars 경로**(membership)이고, breadth(등락종목수 2650)는 별개 KRX 엔드포인트라 살아남았다. 즉
  오늘 실제로 빈 것은 board_context(지수+수급) 한 축뿐이고(=SH-8.16 대상), breadth·사이징 레짐은
  살아있었다. **측정 코호트 오염 없음 — 심각도 없음.**

  **✅ 가능 — 미국 지수·섹터 실시간**: KIS 해외주식 `HHDFS00000300` ·
  `/uapi/overseas-price/v1/quotations/price` · `{"AUTH":"","EXCD":"AMS","SYMB":...}` → `output.last`.
  실측 **SPY 748.07 · XLK 180.73**(같은 시각 Yahoo SPY 746.70 과 달라 실시간 반영 확인).
  대상 = 지수 SPY·QQQ·DIA + SPDR 우량섹터 11종(현재 화면의 섹터 로테이션과 같은 구성).
  ⚠️ 14콜/주기라 **TTL 을 축별 분리**(지수 짧게·섹터 길게) — rate-limit 은 앱키 전역·러너와 공유.

  - [x] 8.14-A 미국 지수·섹터 KIS provider + **봇 소비 배선** — **완료(2026-07-22)**.
        producer = `trade/observe/providers/kis_us_realtime.py`(SPY·QQQ·DIA + SPDR 11종) →
        `trade/infra/surface_export.py::_us_realtime_live`(지수 60s·섹터 300s TTL·축별 분리) →
        스냅샷 `us_market.index_live`/`sectors_live` →
        **봇 소비 = `trade/observe/market_context/interpretation_brief.py:94,100`**
        (`실시간_미국지수`·`실시간_미국섹터` 사실 입력) + `_fingerprint` 가 두 축의 관측시각을
        추적(넣고도 지문 누락 시 브리핑이 얼어 "반영 안 됨"이 된다).
        실콜 실증(2026-07-22): 14종목 전량 수신 · SPY 747.93 · QQQ 708.18 · XLK +2.85% ·
        수 초 간격 재조회에서 값 변동(일 캐시 아님).
        ⚠️ **EXCD 는 심볼마다 다르다** — QQQ 만 `NAS`, 나머지 13종 `AMS`(전수 실측).
        `QQQ@AMS` 는 `rt_cd=0` 인데 **전 필드 빈 문자열**이라 rt_cd 만 보면 오독한다.
        진위 2중 검증 = `rsym`(="D"+EXCD+SYMB) 신원 대조 + 심볼별 기대 범위.
        Yahoo 선물은 **KIS 대체 불가 확정**이라 유지하되 소비는 이미 배선돼 있다(`실시간_미국선물`).
  - [x] 8.14-B 대시보드 **가동 PID·코드 신선도** 표시 + 한국 지수 UI 정리 **(완료 2026-07-22)**.
        구현 = `dashboard/ops_reader.py` `runtime` 구획(`/api/ops` 응답) + 운영 탭 "🆔 가동 런타임"
        카드 + `paintKrIndexLive` 전면 재작성(`dashboard/templates/index.html`).
        **신원 1차 출처**: 대시보드 = `os.getpid()`(자기 PID — 자기 자신엔 argv 모듈 대조를 걸지
        않는다. 걸면 uvicorn CLI 기동 시 "내가 내가 아니다"라는 거짓 판정이 난다) · 러너 =
        `.run/trade_runner.pid`. **`ps` 전체 스캔 이름매칭 미사용**(타 프로젝트 오인 방지) — pidfile
        PID 가 살아있어도 argv 가 `-m trade.infra.runner` 가 아니면 기각(PID 재사용 방어).
        **코드 신선도** = 프로세스 기동시각(`ps etime`, 로케일 무관) vs 감시 트리 최신 mtime
        (대시보드=`dashboard/` 템플릿 포함 · 러너=`trade/`+`surface/`) → 기동 후 소스가 바뀌었으면
        `stale=true` + `STALE_CODE` critical 경고 + 카드에 "⚠ 재기동 필요". 실가동 검증에서
        러너 PID 62476 이 실제 stale 로 검출됨(기동 04:25 < 소스 05:44).
        **한국 지수**: 헤드라인 3종만 크게(코스피 종합 6,747.95 · KOSPI200 1,073.39 · 코스닥
        753.34 실측 렌더 확인) + 업종 38행은 상·하위 5칩 요약 + 전체 토글(35행 = 38 − 실측 확인된
        규모지수 3종 `0001·0002·0003`). 관측시각으로 상태를 판정해 라벨한다: 실시간 갱신 중 /
        갱신 중단(휴장 vs 피드중단은 대시보드가 구분 못 함을 명시) / 마감 동시호가 / 장 마감 —
        종가 유지 / 장 시작 전. 세션 경계는 `trade/shared/market_session.py` 상수를 따르고
        **표시 라벨 전용**(매매 게이트 복제 아님). 선물 축은 미배선 사유를 그대로 표기.
        검증 = `tests/unit/test_ops_reader.py` +8건(etime 3형식·자기 PID·stale 양/음성·pidfile
        부재·타 프로세스 기각·라우트 계약) · 전체 `12337 passed, 2 skipped` · ruff 통과.

- [~] **SH-8.13 코스닥 레짐 피드 사망 — env 한 줄 오타 (2026-07-22 발견·수리·검증 · 잔여=부팅 배선):**
  `env/trade.env` 90 행에서 `KOSDAQ_INDEX_ISCD=1001` 이 **앞 변수와 같은 줄에 붙어 있어** 파서가
  읽지 못한다. 실측: `load_env('env/trade.env').get('KOSDAQ_INDEX_ISCD')` → **`None`**.
  결과 = `kosdaq_index_iscd=None` → KOSDAQ regime feed 미구성 → **board 라우팅이 코스피로 폴백**
  → **코스닥 종목이 코스피 레짐으로 판정되고 있다.** 코드는 정상이고 env 표기만 깨졌다.
  **이것이 SH-8.11 과 같은 병이다**(§N① 생산자만 살고 소비자가 죽음): SH-8.11 이 코스닥 지수
  데이터를 복구했으나 그 데이터를 소비할 피드가 켜져 있지 않았다. ISCD "1001" 은 이제 실측
  확정이므로(위 SH-8.11) 남은 것은 표기 수리뿐이다.
  **수리 = 그 줄을 개행으로 분리**(1줄 변경) — **owner 가 직접 수행(2026-07-22)**.
  **검증(lead)**: `scripts/audit_env_contract.py` → 선언 키 47개 · **미파싱 0 · 다중선언 0**
  (수리 전 46개/미파싱 1/다중선언 1). 봇 재기동으로 발효 완료(PID 62476, shadow·주문 0 유지).
  **재발 방지 = `scripts/audit_env_contract.py` 신설**(선언 키가 실제로 파싱되는지 감사 · 값은 어떤
  경로로도 출력 안 함 — 비밀 red line). 회귀 테스트 6건(`tests/unit/test_env_contract_audit.py`)으로
  도구 자체의 거짓 통과를 막았다: 붙은 키 검출 · 정상 파일 통과 · **값 안의 `KEY=` 문자열은 거짓
  양성 아님**(최초 구현이 2건이라 보고했으나 1건은 URL 쿼리스트링 오인이었다 — 그 실수를 테스트로
  고정) · 주석/빈줄 무시 · 없는 파일 실패 · **출력에 값 미포함**.
  **잔여**: 이 감사를 **부팅 시퀀스에 배선**하는 것(지금은 수동 실행 도구다). 조용히 None 이 되어
  기능이 통째로 꺼지는 클래스를 부팅에서 잡으려면 `TraderEnvGuard` 합류가 필요하다 — 미착수.

- [ ] **SH-8.12 KRX → KIS 전면 전환 (owner 2026-07-22 지시):** *"krx가 하고있는거 kis로 대체할수있는거
  전부 대체하자 실시간으로 파악가능하게"*. KRX 는 스크래핑(pykrx/MDC 로그인) 의존이라 **코스닥 지수를
  5거래일 연속 못 줬고**(SH-8.5), 같은 시각 KIS 는 정상 반환했다. 역할 7종 전부 **KIS 가 응답한다는
  것**을 실응답으로 확정(`scripts/probe_kis_krx_replacement.py` — 역할당 1콜·2026-07-22).

  ⚠️ **정정(2026-07-22, lead 자기정정)**: 최초 이 표를 "7종 전부 대체 가능"으로 적은 것은 **부정확**
  했다. probe 가 판정한 것은 *"KIS 가 rt_cd=0 로 응답하는가"* 뿐이고, *"소비자 계약을 만족하는가"*는
  보지 않았다. 실제로 breadth 는 **응답하지만 대체하면 안 된다**(아래 표 참조). API 응답 가능성과
  대체 가능성은 다른 질문이다 — 이 구분을 흐린 채로 두면 다음 세션이 표를 믿고 봇을 망가뜨린다.

  | KRX 역할 | 현재 provider | KIS TR | 실응답 |
  |---|---|---|---|
  | 지수 일봉(regime) | `krx_index_history`·`krx_board_context` | `FHKUP03500100` | output2 5행·코스닥 753.34 |
  | 실시간 지수 | `krx_board_context` | `FHMIF10000000` | output2 종합 6747.95 |
  | 섹터(업종) 시세 | `krx_sector`·`sector_rs` | `FHPUP02140000` | output1 정상 |
  | 등락률 순위 | ⛔ **breadth 대체 불가** — 실시간 seed 전용 | `FHPST01700000` | output 30행 |
  | 거래량 순위 | ⛔ **universe 대체 불가** — 실시간 seed 전용 | `FHPST01710000` | output 30행 |
  | 종목별 투자자(수급) | `krx_investor_flow`·`supply_flow` | `FHKST01010900` | output 30행·20260721 |
  | 공매도 **거래** | ⛔ **잔고 대체 불가** — 다른 지표(아래 8.12-A) | `FHPST04830000` | output1 정상 |
  | 코스닥 실시간 | `krx_board_context` | `FHPUP02140000` + `ISCD=1001` | **753.34**(2026-07-22 실측) |

  **KIS 1차 · KRX 폴백**으로 뒤집는다(KRX 삭제 아님 — 이중화 유지). SH-8.11(지수)이 첫 조각이다.
  ⚠️ KIS rate-limit 은 앱키 단위 프로세스 전역(EGW00201)이라 **전환 시 콜 예산 재계산 필수**(SH-2.5 합류).

  - [x] **8.12-B 순위 TR = 대체 아님 · 실시간 seed 로 추가(2026-07-22 완료)**: 30행 상한을 판정한
    결과 **(b) 보완**이었다. 근거는 소비자의 기대 카디널리티가 30행과 차원이 다르다는 것:
    · **universe** — `fetch_universe` 는 시장 전체를 주고 `run_scan` 이 시총 1000억·거래대금 50억으로
      **걸러 쓴다**. 입력이 전체여야 필터가 의미를 갖는다. 30행으로 갈면 거래 유니버스가 30종목이 된다.
    · **breadth** — 더 위험하다. `krx_breadth_provider` 는 명시적으로 전체 tape 를 요구한다(*"a narrow
      rally is precisely 'the index rises while most of the ~2700 names fall'"*). 등락률 순위 상위 30 은
      **정의상 전부 advance** 라 `adv=30·dec=0 → ad_ratio=30.0 ≥ ad_strong(2.0) → health="STRONG" 영구
      고정`. 게다가 `min_members=20` 이라 표본부족 가드(<20→None)에 **안 걸린다** = fail-loud 없는
      조용한 거짓값. 측정 대상(등락)으로 정렬한 표본을 그 등락의 모집단 통계로 쓰는 selection bias.
    · **(a) 페이징 불가** — `KisReadOnlyClient.query` 는 `params` 만 전달하고 `transport.request` 에
      `tr_cont` 가 없으며 응답 헤더도 노출 안 한다. (KIS API 자체의 페이징 지원 여부는 **미확인**.)
    **산출** = `trade/observe/providers/kis_ranking.py` 신규(`fetch_volume_rank`·`fetch_fluctuation_rank`
    ·`realtime_seed_symbols`·`parse_rank_rows`, 각 1콜). 배선 지점 = `scan_orchestrator` seed seam —
    seed 는 universe/quality/scouts/ranked/reject 모집단에 **섞이지 않아** 측정 무결을 지키면서 실시간
    축만 얹는다(순위 TR 은 장중 실시간이라 완료봉 계약과 다르므로 이 경계 유지가 look-ahead 방지 전제).
    판정 근거를 주석이 아니라 **실행되는 테스트**(`TestBreadthReplacementIsUnsafe`)로 고정 — 같은 날
    데이터로 전체 tape=WEAK vs 상위30행=STRONG 을 수치로 잠갔다.
    **미확인**: 순위 응답의 가격·거래량·등락률·순위번호 **필드명 전부**(티커·종목명만 실측). 수치
    필드가 필요해지면 probe 선행 필수 — 지금 배선은 티커만 쓰므로 추측 없이 완결된다.
    **잔여**: 순위 2콜이 **INTRADAY_HOT 스캔마다** 추가된다 → 앱키 전역 예산 합산(SH-2.5).

  - [x] **8.12-A 수급 = 대체 완료 · 공매도 = 다른 지표라 대체 불가(2026-07-22)**:
    · **수급** — KRX pykrx 순매수 **거래대금** ↔ KIS `frgn/orgn_ntby_tr_pbmn` = **동일 지표**라 대체.
      산출 `trade/observe/providers/kis_supply_short_providers.py`
      (`build_kis_krx_supply_flow_provider(cache_dir, client, krx_provider, **kw)` → `SupplyFlowProvider`
      seam 만족). ⚠️ 지수(SH-8.11)와 **의도적으로 다른 점**: 지수는 종가라 날짜별로 소스를 섞어도
      무해하지만, 수급은 **KRX=원 · KIS=백만원** 이라 한 시계열에 섞으면 `accelerating` 판정이 스케일
      점프로 오염된다 → 폴백을 **심볼 단위 전면 전환**으로 만들고 회귀 테스트로 잠갔다
      (`test_fallback_series_is_never_mixed_across_sources`).
    · **공매도** — ⛔ **이름만 같고 다른 지표**다. KRX `get_shorting_balance_by_date` = **잔고**
      (미상환/상장주식수 %) vs KIS `daily-short-sale` = **거래**(체결량/거래량 %). `compute_short_signal`
      은 비중 급감을 *"커버=스퀴즈 연료"* 로 읽는데(`short_interest.py:15-17`), **거래** 비중 감소는
      커버가 아니라 신규 유입 감소일 뿐이라 잔고는 그대로일 수 있다 → 잔고 seam(`get_short_balances`)에
      **끼우지 않았다**. 잔고의 유일 소스는 `KrxShortInterestProvider` 로 유지. KIS 에 공매도 *잔고*
      TR 이 있는지는 **미확인**.
      단 KIS 강점은 실재한다 — KRX 잔고는 공시지연 **T+6** 인데 KIS 거래는 **당일 행**을 준다
      (owner "실시간으로 파악가능하게"에 해당) → 별도 타입 `ShortSaleDay`·별도 메서드
      `get_short_sale_days` 로 살려뒀다. **소비자 배선은 8.12-D 에서도 의도적으로 하지 않았다** —
      잔고 seam 에 끼우면 지표 의미가 뒤바뀌므로, 이 축은 "새 신호를 어디에 쓸지"라는 **전략 판정**
      (owner/strategy 소관)이 선행해야 한다. 미배선 사유가 이 줄에 명시돼 있으므로 dead code 가
      아니라 **판정 대기 자산**이다.
    **미확인**: `_tr_pbmn` 단위 백만원은 **실측 대조 추론**(1,943,936주 × 259,000원 = 503,479백만원 vs
    필드 500,751 — 평균단가 차 범위 내 정합). KIS 공식 문서 단위 표기 미확인. 계약상 무해(절대 임계
    없음·시리즈 내 상대크기만 사용)하나 docstring 에 명시.

  - [x] **8.12-C 실시간 지수·섹터 + 코스닥 파라미터 확정(2026-07-22)**:
    산출 `trade/observe/providers/kis_index_realtime.py`(`KisIndexRealtimeProvider.get_index/get_sectors`,
    `IndexSnapshot(quotes, fetched_at_utc, source, blank_reason)`). **불변식(테스트 강제)**:
    `bool(quotes) == (fetched_at_utc is not None) == (blank_reason is None)`. 조회 실패 시 마지막 성공
    스냅샷을 **그때의 `fetched_at_utc` 그대로** 반환한다 — 현재시각으로 갱신하면 옛 값이 방금 값으로
    위장되고 **그게 owner 가 지적한 바로 그 결함**이다.
    · **코스닥 실시간 확정(lead probe, `scripts/probe_kis_kosdaq_realtime.py`)**: `FHPUP02140000` +
      `FID_INPUT_ISCD=1001` → **753.34**. `FID_MRKT_CLS_CODE` 는 K/Q 무관(ISCD 가 결정)이고 **생략하면
      `OPSQ2001` 오류**라 필수. 판별법 = **지수 레벨 범위**(코스닥 700~900 vs 코스피 6000대) — KIS 는
      틀린 파라미터에도 rt_cd=0 으로 그럴듯한 값을 주는 전례가 있어 rt_cd 만으로 판정하면 코스피 값을
      코스닥이라 믿는 사고가 난다. 값 자체로 진위를 갈랐다.
    · ~~⛔ **`krx_sector` 는 대체 불가**~~ **판정 번복(SH-8.15, 2026-07-22)**: 이 TR 이 종목→업종
      매핑을 안 준다는 것은 맞았으나, 거기서 *"그러므로 분류 축은 KRX 가 계속 필요"* 로 간 것이
      **틀렸다** — 조사 범위를 이 TR 하나로 좁힌 결과였다. KIS 는 그 매핑을 **마스터 파일**로
      배포하고 있었다(`{kospi,kosdaq}_code.mst.zip` · 로그인·API 콜 0). taxonomy 일치 "미확인"도
      해소 — 마스터 업종코드와 `bstp_cls_code` 는 **같은 체계**다(코드 join, 이름 join 아님).
      → SH-8.15 로 교체 완료.
    **미확인**: 하락일 부호(상승일 `sign=2` 만 관측) — 원본 `bstp_nmix_prdy_vrss` 가 음수인지 절대값인지
    미확인이라 `abs()` 후 `prdy_vrss_sign` 으로만 부호 판정하고 **원본이 어느 쪽이어도 결과 동일**함을
    파라미터화 테스트로 증명. 미지 부호코드는 0 강등이 아니라 행 폐기.
    **주석 정정(§8)**: `surface_export.py` 가 `FHMIF10000000` 이 "코스피·**코스닥**·KOSPI200"을 준다고
    적었으나 실덤프상 **거짓**(코스피·KOSPI200 뿐) → 정정.

  - [x] **8.12-D 배선 통합 — 소비자까지 연결(2026-07-22 완료)**: 위 A/B/C 는 provider 만 만들었고
    **호출부가 0개**였다. 이 저장소의 반복 실사고(생산자만 만들고 소비자를 재배선하지 않아 봇이 죽은
    소스를 계속 읽음)를 재생산하지 않도록 세 축 전부 실소비 경로를 붙였다.
    · **수급** — `build_supply_flow_provider(settings, *, client)` 가 KIS 1차 합성 provider 를 조립하고
      `_build_krx_flow_providers` 가 공유 quote client(P2-5 limiter)를 흘린다. KIS 가 1차라 **KRX MDC
      로그인 실패에도 수급이 살아남는다**(게이트 분리 — 공매도 **잔고**는 KIS 대체재가 없어 KRX 인증
      필수 그대로). KIS 자격증명 부재 = KRX 단독 fail-soft 강등(구 거동 회귀 0).
    · **실시간 지수** — `surface_export._kr_index_live`(60s TTL·모듈 싱글턴·3콜) → 스냅샷
      `kr_index_live` → 대시보드 판독층 + **`interpretation_brief` 의 `실시간_국장지수` = 봇 실소비**
      (표시 전용 아님). 코스닥 종합도 함께 배선(`fetch_kosdaq_index`). 컨테이너 배치가 미확인이라
      `output1` → `output2` 의 `종합` 행 순으로 **둘 다 보고**, 없으면 값을 지어내지 않고 blank_reason.
    · **실시간 seed** — `_build_realtime_seed_symbols`(INTRADAY_HOT·KR 전용 2콜) → `run_scan` 의
      `realtime_seed_symbols` → seed lane. **universe/breadth 대체 아님**을 배선 층에서도 유지하고,
      seed 유무로 두 번 스캔해 universe 후보·rank·engine_votes·reject 모집단이 **불변**임을 대조하는
      테스트로 잠갔다(소스 문자열 검사 아닌 거동 대조).
    · **provenance 정직성** — seed 태그를 소스별로 분리(`REALTIME_SEED_TAG` 신설). 합쳤다면 워치리스트에
      등록된 적 없는 종목이 `scenario_intake` 에서 origin="watchlist" 로 보고돼 lane 축이 거짓이 된다.
      소비자 3곳(`candidate_writer` top_n 가산 슬롯 · `tag_verdict` forward 모집단 제외 ·
      `scenario_intake` lane)을 `SEED_PROVENANCE_TAGS` SSOT 로 재배선했다.
    · **관측 표면** — `supply_flow_systemic_failure` back-stop 신설(두 소스 동시 전멸 시만 trip ·
      `blank_reasons`/`provenance` 동반). 같은 결함 클래스인 **공매도 잔고 축도 함께** 닫고
      (`short_interest_systemic_failure`), 다음 축에서 재발하지 않도록 **클래스 가드 테스트**로 잠갔다
      (`had_systemic_failure` 를 계산하는 provider 8종 전부 back-stop 보유 강제).
    **잔여**: ①`kr_index_live` 는 스냅샷·해석 입력까지 배선됐고 **대시보드 화면 렌더는 미배선**
    (`templates/index.html` 은 타 작업자 dirty — 데이터는 이미 흐르므로 표시만 남음)
    ②KRX 인증 실패 시에도 수급이 살아나는 경로는 **라이브 미검증**(유닛만).

  - [x] **8.15 종목→업종 분류 = KIS 마스터 파일로 교체(2026-07-22 완료 · 8.12-C 판정 번복)**:
    실사고 — 2026-07-21 21:00 `runner_krx_mdc_login_failed`(JSONDecodeError) → `sector_rs lookup for
    session skipped (fail-soft): '지수명'` → **섹터 축을 쓰는 전략이 눈이 먼 채 스캔이 돌았다**.
    owner: *"etf상품이나 그런거 조사해서 직접 종목들 섹터별로 구축하면되는거 아니야? kis로?"* →
    ETF 를 볼 것도 없이 KIS 가 **마스터 파일**로 직접 배포 중이었다 → *"교체 진행해 한글로 직접변환까지"*.
    **산출** = `trade/observe/providers/kis_sector_master.py` 신규(마스터 다운로드·파싱·업종명 스윕·
    일 캐시) + `krx_sector.apply_kis_sector_taxonomy`(오버레이) + `live_providers.build_kis_sector_taxonomy`.
    **KIS 1차 · KRX 폴백**(삭제 아님 — 이중화 유지). 소비자(`SectorRsLookup`) 무수정.
    · **⚠️ 파싱은 바이트 기준** — KIS 공식 파서는 *cp949 디코드 문자열*에서 `row[-228:]` 을 자르는데
      한글이 2바이트→1글자라 줄 길이가 종목마다 변한다(디코드 후 281~284자). 꼬리 실측 =
      KOSPI **227** · KOSDAQ **221**(공식 파서의 228/222 아님). 테스트 픽스처를 실제 바이트
      레이아웃으로 만들어 이 결함 클래스를 잠갔다(문자열 픽스처면 그대로 통과한다).
    · **RS 그룹핑 축 = 중분류 우선·대분류 폴백**(실측으로 확정, 착수안의 대분류에서 정정). 대분류만
      쓰면 코스피 `제조` 61% · 코스닥 `1009` 72% 가 한 그룹 → 그 그룹의 cap-weighted return 이 곧
      시장 수익률이라 **RS 가 0 으로 붕괴**한다. 중분류로 가면 그룹 11/7종 → 24/19종, 최대그룹
      61%/72% → 13%/20%, 코스닥 한글명 26.5% → **98.2%**. 커버리지(분류 종목수)는 동일.
    · **실측 커버리지** — KOSPI 915/915(100.0%) · KOSDAQ 1529/1557(98.2%) · 합계 2472 종목.
      한글명 미해석 = 코스닥 `1010` 1종(28종목) — 업종지수 TR 이 이 코드의 이름을 발행하지 않아
      (파라미터 그리드 24조합·344코드 수집에서 부재) **코드값을 그대로 노출**하고 '이름 미확인'
      표기. 날조 금지.
    · **콜 예산** — 마스터 = 무인증 정적 zip 2개(일 1회 · rate-limit 무관). 업종명 스윕 = 인증
      10콜(일 1회 · 기존 `_shared_quote_client_or_none` 재사용으로 가동 러너와 토큰/스로틀 공유).
      캐시 신선하면 스캔당 **0콜**. 실패 시 마지막 성공본을 **그 취득 시각 그대로** 사용.
    **잔여(소유 = SH-8.12 후속)**: 섹터 RS 의 **수치 축**(등락률·시가총액)은 여전히 KRX 분류
    프레임이 유일 소스다 — 즉 KRX MDC 가 죽으면 분류는 살아도 RS 는 여전히 못 만든다. 이번 교체는
    taxonomy 축 한정이며, 수치 축 KIS 화(벌크 시세 필드 실측 선행 필요)는 미착수. 또한 실사고의
    직접 트리거였던 **캘린더 anchor**(`krx_bar_provider._default_calendar_fn` = pykrx MDC)도 별개
    축으로 미교체.

상세: [`strategy/plan.md`](strategy/plan.md)(8.1 대상 함수)·[`surface/plan.md`](surface/plan.md)(8.2·8.3)·
[`observe/plan.md`](observe/plan.md)(8.5·8.7·8.8).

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
