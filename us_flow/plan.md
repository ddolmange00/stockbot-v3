# us_flow — 미장 독립 시스템 구축 plan (2026-07-12 신 세계관 재기준)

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
| **SU-6 설계** | 미장 종목분석 심화 | 포지셔닝 카드화(α)·보유키 확대(β)·유료 γ. 세부=`us_flow/observe/plan.md` §SU-6 · 큐=`flow_V2/PLAN.md` | owner α 승인 |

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
