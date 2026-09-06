# observe 계층 — 스캔 펀넬·데이터 provider·시장맥락 사전 (작동원리 한눈에 보기)

> **이 파일 = "관측층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> observe 는 **① 외부 데이터 조달(providers/feed) ② 펀넬 hard 필터(gates) ③ 후보 분류(classify) ④ 시장맥락 산출
> (market_context) ⑤ 스캔 조립·후보 export(orchestration)** 를 담당한다 — 신호/패턴 탐지 엔진(vote 찍기)은
> strategy 계층(`trade/strategy/signals`) 소관이며 여기서는 그 엔진에 **먹일 데이터를 만들고 펀넬을 흐르게** 한다.
> 코드에 흩어진 docstring·라이브 probe 근거를 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일/provider 를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 현행 계획과 완료 조건 = [plan.md](plan.md).

파일 수·줄 수 스냅샷은 유지하지 않는다. 현재 구성은 아래 코드 지도와
`find trade/observe -type f -name '*.py'` 결과로 확인한다.

## 0. 전체 관측 파이프라인 (외부 데이터 → candidate 후보)

```
┌──────────────────────────── trade/observe (스캔 펀넬) ────────────────────────────┐
│                                                                                   │
│  providers(§2)      universe        UNIVERSE_FILTER    DataQualityGate   CheapScout │
│  KRX/KIS/Naver/DART ─▶ (krx_universe) ─▶ (시총·거래대금·가격) ─▶ (STALE/CORRUPT) ─▶ (RVOL+레벨) │
│    데이터 조달         Universe 단계      dirty 심볼 scout서 제외 ↘        run_scout      │
│                                                          StockStatus(hard 필터)     │
│                                        거래정지/관리/투자위험·정리매매 차단 ◀───────────┘   │
│                                                          │ per scout 통과분           │
│                              Classify(§4) candidate_type ─┤                          │
└──────────────────────────────────────────────────────────┼──────────────────────────┘
                    ┌─────────── trade/strategy 위임 ───────────┐
                    │  EngineRouter ─▶ Specialist ─▶ FamilyScore │  (route·specialist_runner·
                    │  (route)         (run_all_*)   (aggregator) │   family_score_aggregator)
                    └───────────────────────────┬────────────────┘
                                     Ranker(rank·candidate_ranker) ── SELECTION_POLICY
                                                 │ ranked (observe 로 복귀)
┌──────────────────────────────────────────────┼──────────────────────────────────────┐
│  CandidateWriter(§7) ─▶ candidate.v1 JSON (표시·감사용 export 아티팩트, S4 이후 입력경계 아님) │
│                       └▶ ScenarioQueue (진입 권위 원장 — trade/entry, in-process)          │
└───────────────────────────────────────────────────────────────────────────────────────┘

  · scan-level 병렬 산출: MarketContext(§6 board/breadth/regime/theme) — 스캔당 1 fetch, soft cohort(trade-inert)
  · 라이브 진입 루프 전용 seam: feed(§5 PriceSnapshot·IndicatorFeed) — 스캔 펀넬이 아니라 trade/entry order loop 소비
```

- **경계**: 펀넬의 *데이터·hard 필터·분류·조립*(universe·filter·quality·scout·status·classify·context·writer)은 observe,
  *엔진 vote·specialist·family 점수·랭킹*(route·specialist_runner·family_score_aggregator·rank)은 strategy 위임.
  scan_orchestrator 가 두 계층을 하나의 실행으로 엮는다([../../trade/observe/orchestration/scan_orchestrator.py:194](../../trade/observe/orchestration/scan_orchestrator.py)).
- **실제 BLOCK 게이트는 4개뿐**: `UNIVERSE_FILTER`·`DATA_QUALITY`·`SCOUT_SCORE`·`RANK_QUOTA`
  (LIQUIDITY/SPREAD 는 universe predicate 에 통합·미분리 → 날조 금지로 `NOT_EVALUATED` 유지 — [scan_orchestrator.py:123-128](../../trade/observe/orchestration/scan_orchestrator.py)).
- candidate.v1 파일은 **매수 신호 아님**(표시·측정용 export). 진입 권위는 시나리오 큐(S4).

---

## 1. gates — 펀넬 hard 필터 (5파일) — [../../trade/observe/gates/](../../trade/observe/gates/)

> "쓰레기 거르기" 층(원칙 D). 매력도 판단이 아니라 **객관적 자격/품질/거래가능성**만 0/1 로 본다. soft 신호는
> strategy enrich 소관.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **universe_filter** | 지표 산출 후 BarData 를 시총·거래대금으로 좁힘 — 판정 술어(`passes_kr_universe`)는 krx_universe 단일 소스 재사용(정의 이원화 방지). 적용 하한은 조립부(`_load_universe_params`)가 재교정 원장에서 읽어 주입 | krx_universe SSOT 공유 | [universe_filter.py:35](../../trade/observe/gates/universe_filter.py) |
| **data_quality_gate** | STALE·CORRUPT 를 **병렬 수집**해 둘 다 보고(구 단일-status 반환이 corrupt 존재 시 stale 을 가리던 결함 해소·P11) — 스캔 status 우선순위 CORRUPT>STALE>OK | S1-W2b P11 계약 | [data_quality_gate.py:51](../../trade/observe/gates/data_quality_gate.py) |
| **cheap_scout_runner** | RVOL + 레벨 근접 경량 scout — specialist 분석 가치 있는 종목만 통과 | Phase1 prior(min_rvol 1.5·min_scout 40 — "Quant Researcher review pending" 미검증 잔존) | [cheap_scout_runner.py:18](../../trade/observe/gates/cheap_scout_runner.py) |
| **stock_status** | 거래정지/관리종목/투자위험·경고/정리매매 = 거래불가 객관사실 hard 차단(매력도 아님) — quote 와 동일 inquire-price 응답 1콜에 상태 필드 포함 | 2026-06-01 paper probe(005930 등 4종·temp_stop_yn/mang_issu_cls_code) | [stock_status.py:93](../../trade/observe/gates/stock_status.py) |
| gates/__init__ | 그룹 역할 주석(gate 엔진 전용 파일·동작 불변) | 2026-06-14 역할별 그룹화 | [gates/__init__.py:1](../../trade/observe/gates/__init__.py) |

---

## 2. providers — 외부 API 데이터 조달 (41 provider + `__init__` = 42파일, 2026-08-04 실측) — [../../trade/observe/providers/](../../trade/observe/providers/)

> 순수 파서(라이브 실측 컬럼·fail-loud) + thin fetch 래퍼(fetch_fn/query_fn 주입 = 무네트워크 테스트) 분리 패턴.
> 신호 수식(broker_flow·news_velocity 등)은 strategy 에 있고 provider 는 **데이터만** 조달한다. 필드명은 전부
> 라이브 probe 실측(원칙 A·추정 0).

### 2-1. KIS read-only quote 스택 (8파일)
> `KisQuoteOnlyConfig`(계좌 필드 없음 → 주문 구조적 불가)로 빌드한 시세 전용 스택 위에서 동작. 표면(discord)은
> v3_trader 를 import 못 하므로 자기 read-only 스택을 별도 조립.

| 파일 | 뭘 하나 (원리) | 자료조사 근거(TR·probe) | file:line |
|---|---|---|---|
| **kis_quote_feed** | 계좌 없는 read-only quote 클라이언트 빌더 + 공용 paginator 분봉 fetch | account-less KisQuoteOnlyConfig(balance/order 불가) | [kis_quote_feed.py:43](../../trade/observe/providers/kis_quote_feed.py) |
| **kis_stock_status_provider** | scout 통과분에 종목상태 조회 → hard-filter 입력(§1 stock_status 배선) | inquire-price FHKST01010100 | [kis_stock_status_provider.py:48](../../trade/observe/providers/kis_stock_status_provider.py) |
| **kis_intraday_provider** | 종목별 당일 1분봉 → ORB/VWAP soft 태그 원료 | UN 통합시세(현재 KST 시각 앵커 페이지백) | [kis_intraday_provider.py:42](../../trade/observe/providers/kis_intraday_provider.py) |
| **kis_order_book_provider** | top-10 호가 스냅샷 → OBI(호가 임밸런스) 태그 | inquire-asking-price-exp-ccn FHKST01010200 probe | [kis_order_book_provider.py:78](../../trade/observe/providers/kis_order_book_provider.py) |
| **kis_broker_provider** | 거래원(회원사) 스냅샷 → 외국계 순매수 우위 태그 | FHKST01010600·FULL 68-key dump probe | [kis_broker_provider.py:137](../../trade/observe/providers/kis_broker_provider.py) |
| **kis_credit_provider** | 일별 신용잔고 시계열 → 신용잔고 급감 태그 | daily-credit-balance FHPST04760000 probe | [kis_credit_provider.py:88](../../trade/observe/providers/kis_credit_provider.py) |
| **kis_frgnmem_provider** | 외국계 순매수 추세 시계열 → ACCUMULATION/DISTRIBUTION 태그 | frgnmem-pchs-trend FHKST644400C0·2026-06-08 장중 probe | [kis_frgnmem_provider.py:82](../../trade/observe/providers/kis_frgnmem_provider.py) |
| **kis_fundamentals** | 재무 5종 endpoint → Piotroski/SUE 입력 조립 | 2026-06-08 paper 실측 필드명(income/balance/profit/financial/stability) | [kis_fundamentals.py:133](../../trade/observe/providers/kis_fundamentals.py) |

### 2-2. KRX (pykrx) 데이터 스택 (10파일)
> KRX MDC 엔드포인트는 익명 접근 차단 → 로그인 세션 선행 필수. OHLCV 만 naver 백엔드라 익명 동작.
> ⚠️ **RD-8.9(2026-08-02)**: KRX 공지(2026-06-01) 비공식 라이브러리 금지 → 대체 가능한 축은 전부 KIS 로
> 이관했다. 삭제 = `krx_investor_flow`(종목·시장 수급 폴백 · 소비처 0 → 모듈 제거)·`KrxSupplyFlowProvider`.
> 잔존 = 이 표의 나머지(일봉/유니버스/RS/팩터/breadth/섹터 수치축 = KIS 대체 미발견). 공매도 **잔고**는
> pykrx 를 떠나 **인박스 수집**으로 갈아탔다(W11-C — 아래 `krx_short_balance_inbox` 행·§2-2b 절차).
> 봉쇄 가드 = [tests/unit/test_pykrx_containment.py](../../tests/unit/test_pykrx_containment.py) 허용목록 동결.

| 파일 | 뭘 하나 (원리) | 자료조사 근거(probe·함정) | file:line |
|---|---|---|---|
| **krx_session** | pykrx MDC 데이터용 인증 세션 명시 주입(import-시 자동 로그인 회피) | 2026-05-31 probe(익명 POST → HTTP 400 'LOGOUT') | [krx_session.py:34](../../trade/observe/providers/krx_session.py) |
| **krx_universe** | 시총 universe 진입점 — 시총·거래대금으로 "자격"만 판정(가격필터 폐지) + **유동성 하한 재교정**: 거래대금 하한을 절대 50억이 아니라 최근 20세션 시총적격 코호트의 하위 0.6513 분위(= 2026-01 에 50억이 놓이던 분위)로 월별 산출해 `data/state/kr_liquidity_floor.json` 에 영속. 값은 [10억, 50억] 클램프(넓히기만)·표본 부족 시 고정 50억 정직 폴백. 쓰기 = 라이브 스캔 1지점, 읽기 = 유니버스 하한·발화 확인 게이트·데스크 해설 | 2026-01→08 실측: 같은 50억이 하위 0.651→0.736 분위로 이동(시총적격 통과 549→359종목) — `scripts/measure_kr_liquidity_floor.py` 재현 | [krx_universe.py:94](../../trade/observe/providers/krx_universe.py) |
| **krx_ohlcv** | 전 종목 일봉 OHLCV+시총 1콜 + per-ticker history 파서 | get_market_ohlcv_by_ticker·2026-06-02 authed probe(시총 포함) | [krx_ohlcv.py:68](../../trade/observe/providers/krx_ohlcv.py) |
| **krx_bar_provider** | 라이브 BarProvider(get_universe_bars)+DailyHistoryProvider — KRX-first premarket | 비거래일 함정(주말 close=0 948행 → 레퍼런스 ticker 캘린더 확인) | [krx_bar_provider.py:85](../../trade/observe/providers/krx_bar_provider.py) |
| **krx_short_balance_inbox** (W11-C 2026-09-06) | 공매도 **순보유잔고** — owner/lead 가 MDC 세션으로 받은 CSV 를 인박스에서 원장으로 옮기고(임포터) 그 원장만 읽어 ShortBalanceDay 시계열을 만든다(**네트워크 0**). 구 `krx_short_interest`(pykrx `get_shorting_balance_by_date`)는 S8 에서 삭제됐다 — 이 provider 는 pykrx 를 쓰지 않는다 | MDC `[33001]`(bld `dbms/MDC/STAT/srt/MDCSTAT30501`) T+2 공표·실 CSV 2본 실측(KOSPI 943행·KOSDAQ 1,822행·cp949) | [krx_short_balance_inbox.py](../../trade/observe/providers/krx_short_balance_inbox.py) |
| **krx_sector** | 등락률·시총(sector RS 수치 축) + KIS 분류 오버레이 → SectorMemberReturn | get_market_sector_classifications. ⚠️SH-8.15 이후 **업종명은 KIS 1차·이 프레임은 폴백**(`apply_kis_sector_taxonomy`); 수치 축은 여전히 KRX 유일 | [krx_sector.py:154](../../trade/observe/providers/krx_sector.py) |
| **kis_sector_master** | 종목→업종 분류 **1차 소스**(SH-8.15) — 마스터 zip(무인증·콜0) + 업종명 스윕(일1회 10콜) → KisSectorTaxonomy | `{kospi,kosdaq}_code.mst.zip` 바이트 파싱 + `FHPUP02140000`. 실측 2472종목·한글명 2444/2472(98.9%·미해석 `1010` 28종목은 코드 노출) | [kis_sector_master.py](../../trade/observe/providers/kis_sector_master.py) |
| **kis_sector_master (밸류 벌크)** | 같은 마스터 레코드에서 **전 유니버스 밸류**(SC-1②) — 시총·E/P·S/P·OP/P·B/P·ROE → `kis_value_master.json`. 같은 zip 1회 다운로드가 업종+밸류 동시 갱신(2회 다운로드 금지) | 오프셋 2026-08-04 실측 확정(앞 블록 KOSDAQ −5·뒤 블록 레코드 끝 기준 동일). 자가검증 = `기준가 x 상장주수/1e5 = 시총`(2,712/2,716). 손익은 기준년월까지 **누적** → `12/누적개월` 연환산 후 비율. ⚠️당기순이익 5바이트 절단(005930·000660) → 복원 없이 폐기+사유 · ROE sentinel `-36100000` 17건 폐기. 커버리지 2,716행 중 E/P 2,404·S/P 2,394·B/P 1,887(B/P = ROE 역산 추정) | [kis_sector_master.py](../../trade/observe/providers/kis_sector_master.py) |
| **krx_rs_provider** | 완료-종가 맵 1회 → IBD RS Rating lookup(cross-sectional 모멘텀) | 순수 rs_rating 수식(strategy)에 라이브 소스 배선 | [krx_rs_provider.py:80](../../trade/observe/providers/krx_rs_provider.py) |
| **krx_factor_provider** | residual + dynamic 팩터 모멘텀 맵(시장·섹터 제거) | 순수 factor_momentum 수식(strategy)에 KOSPI 인덱스+종목 종가 배선 | [krx_factor_provider.py:109](../../trade/observe/providers/krx_factor_provider.py) |
| **krx_breadth_provider** | 전-시장 완료세션 스냅샷 → MarketBreadthSnapshot 1/scan(scan-level context) | 순수 compute_market_breadth 에 라이브 KRX 배선 | [krx_breadth_provider.py:66](../../trade/observe/providers/krx_breadth_provider.py) |
| **krx_board_context** | KOSPI/KOSDAQ 인덱스 봉(KIS 캐시 read) + 시장 투자자 flow(**KIS `FHPTJ04040000` 단일**) → build_market_context board 서브상태 배선 | soft cohort·zero weight. RD-8.9: pykrx board 폴백 삭제 → 빈 결과 = `blank_reasons` 사유 + 축 omit | [krx_board_context.py:71](../../trade/observe/providers/krx_board_context.py) |

### 2-2b. 공매도 순보유잔고 수집 절차 (W11-C · 사람 손 수집 + 기계 처리)

KR 에서 마지막까지 `UNSUPPORTED` 로 비어 있던 축이다. 정본은 KRX MDC `[33001] 개별종목 공매도
순보유잔고` 하나뿐이고 그 화면은 **로그인 세션**이 있어야 열려 자동 수집이 불가하다(S8 purge 사유).
세션 자동화는 하지 않는다 — 사람이 받아 넣고 봇이 처리한다.

| 단계 | 하는 일 | 비고 |
|---|---|---|
| ① 다운로드 | MDC `[33001]` 에서 시장(KOSPI/KOSDAQ)·조회일자 선택 → 다운로드 팝업 → CSV | **T+2 공표**가 정상(2026-09-05 시점 최신 = 20260902). lead 실측: 무세션 `getJsonData.cmd` = HTTP 400 `LOGOUT` · 세션 fetch = 200 · OTP 경로 `/comm/fileDn/GenerateOTP/generate.cmd` → `/comm/fileDn/download_csv/download.cmd`(Chrome 다중 다운로드 권한 필요) |
| ② 드롭 | `data/inbox/krx_mdc/short_balance/<KOSPI\|KOSDAQ>_<YYYYMMDD>.csv` | 날짜 = **공표 기준일**. 인박스 = owner 자산이라 봇이 지우지 않는다(처리 후 `processed/` 이동만) |
| ③ 임포트 | `drain_short_balance_inbox()` → `data/state/krx_supply_short/short_balance/KR_short_balance_<공표일>.json` | 같은 sha256 재임포트 = `DUPLICATE`(바이트 무변경) · 같은 날 다른 값 = `CONFLICT`(기존 유지 + 양쪽 기록, **덮어쓰기 0**) · 헤더/파일명 위반 = `SKIPPED`(사유 + 인박스 잔류) |
| ④ 소비 | 스캔 = `_build_short_balance_provider_or_none`(**LIVE 일 때만 주입**) · 종목분석 = `scripts/analyze_stock.py`(STALE 도 표시, 섹션 health 가 사실을 말함) | LIVE = 마지막 공표일이 3 거래일 이내. 그 이상 = `SHORT_INTEREST_STALE` 사유 로그 + 신호 무발화(과거 변화를 오늘 신호로 팔지 않는다) |

원장 형상은 구 MDC 일 캐시와 같은 골격(`{"version":1,"bars":{"<종목코드>":[{date,short_ratio_pct,
balance_qty,...}]}}`)이라 `ShortBalanceDay` 로 그대로 복원된다. 다른 점 = 파일 1개가 **공표일 1개**이고
행에 분모(`listed_shares`)·시장을 병기하며 파일 머리에 원본 sha256 영수증이 남는다. `비중`은 정본 값을
그대로 싣고(재계산 금지) 적재 시 `잔고/상장주식수` 와 대조해 컬럼 오정렬을 잡는다. 종목코드는 숫자
6자리가 아니라 **영문 섞인 6자리**가 섞인다(신형우선주 — 실측 KOSPI 27건·KOSDAQ 53건).

### 2-3. 뉴스·공시
| 파일 | 뭘 하나 (원리) | 자료조사 근거(probe) | file:line |
|---|---|---|---|
| **naver_news** | 종목명/티커 뉴스 검색 → NewsArticleRow(velocity·theme 키워드 원료). 티커→종목명은 **KIS 마스터 캐시 lookup 주입**(RD-8.9 — 구 pykrx 기본값 삭제, 미해소면 조회 omit) | GET openapi.naver.com/v1/search/news·2026-06-02 probe(005930) | [naver_news.py:40](../../trade/observe/providers/naver_news.py) |
| **dart_client** | corp_code 매핑 + 최근 450일 공시목록 1회 → 90일 표제 위험과 최신 사업보고서 감사상태를 함께 판정. 구조화 endpoint 미확인은 CLEAR가 아닌 PARTIAL/WARN | list.json·corpCode.xml + `dart_structured_risk` | [dart_client.py](../../trade/observe/providers/dart_client.py) |
| **dart_structured_risk** (2026-08-12) | `accnutAdtorNmNdAdtOpinion` 감사의견 + 온디맨드 `dfOcr`·`ctrcvsBgrq`·`bsnSp`·`dsRsOcr`. PIT receipt 필터·정확 요청 캐시·COMPLETE/PARTIAL 영수증 | OpenDART DS002/DS005 공식 필드 | [dart_structured_risk.py](../../trade/observe/providers/dart_structured_risk.py) |
| **kr_earnings_calendar** | 국장 실적 예정일 추정(KST 일 캐시) — DART 과거 실적공시 패턴 역산(L3·연차/분기 버킷 중앙값·기한 클램프)+법정기한 폴백(L4)·estimated 정직 라벨. 소비 = export `kr_earnings`+불타기 보류 채널(`load_kr_earnings_soon`·pattern 만) | dart_client 재사용·일 1배치(후보 60 상한·same-day 0콜·fail-soft 구캐시) | [kr_earnings_calendar.py](../../trade/observe/providers/kr_earnings_calendar.py) |
| **dart_deep_financials** (SC-3 2026-08-04) | core 스크린 **상위 N 만** 정본 재무로 — TTM(당기 누적+직전 사업연도−전년 동기 누적)·지배주주지분·연간 자산성장 + 어느 공시/계정에서 왔는지. 콜 예산 유한(소진 = `DeepBudgetExhausted` → 부분 수집 + 사유)·as-of 이후 접수 공시 배제 | fnlttSinglAcntAll 기간 basis 실측 확정(캐시 분기보고서 48건 전수: IS/CIS `thstrm_add_amount`=누적 · CF `thstrm_amount`=누적 · BS=분기말) → 종목당 분기 1콜+연간 1콜 | [dart_deep_financials.py](../../trade/observe/providers/dart_deep_financials.py) |

*(그룹 역할 주석 = [providers/__init__.py:1](../../trade/observe/providers/__init__.py). ⚠️ 위 표 3개는
provider **전수가 아니라 대표**다 — 실측 2026-08-04 기준 `trade/observe/providers/*.py` = 41 provider
+ `__init__` = 42파일이고, 표에 없는 것은 SSOT 지도(부록)와 각 파일 docstring 이 소유한다. 구 "22파일"
표기는 그 시점 실측이었고 지금은 낡았다 — 숫자는 `ls trade/observe/providers/*.py \| wc -l` 로 확인한다.)*

---

## 3. market_data — 봉·리샘플 기저 primitive (3파일) — [../../trade/observe/market_data/](../../trade/observe/market_data/)

> 상위 레이어 의존 0 의 공용 타입/유틸. 모든 소비자(펀넬·specialist·feed)가 한 타입을 공유.
> ⚠️ 2026-07-12 역의존 해소: `daily_bar`(→`trade/shared/contracts/`)·`market_session`(→`trade/shared/` 루트)은
> import 0의 순수 어휘 모듈이라 shared 기저로 이동(코어 잔류 = shared→코어 역의존 유발). 현 위치 = shared README §1·§3-b.
> `kis_minute_records`(MinuteBar)는 observe 잔류 — shared가 의존하지 않으므로 이동 대상 아님.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **kis_minute_records** | 1분봉(output2) → tz-aware MinuteBar 파서 + 페이지네이션 | inquire-time-itemchartprice FHKST03010200 | [kis_minute_records.py:113](../../trade/observe/market_data/kis_minute_records.py) |
| **resample** | 1분봉 → 60m/240m 상위 TF 집계(멀티TF 좌표 원료·증분 API 비용 0) | KIS 4h/1h 네이티브 부재·09:00 세션오픈 정렬(look-ahead-safe)·P7 | [resample.py:45](../../trade/observe/market_data/resample.py) |

---

## 4. classify — 후보 타입 분류 (2파일) — [../../trade/observe/classify/](../../trade/observe/classify/)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **candidate_type_classifier** | ScoutResult → CANDIDATE_TYPES 다중분류(트레이더 activation_policy 구동) — 임계는 env 튜닝 dataclass(코드변경 없이 forward 측정) | heuristic 시작점("Quant Researcher review pending"·원칙 G: config-ize·auto-tune 금지) | [candidate_type_classifier.py:64](../../trade/observe/classify/candidate_type_classifier.py) |

*(+ classify/__init__ 마커)*

---

## 5. feed — 라이브 진입 루프 전용 데이터 seam (6파일) — [../../trade/observe/feed/](../../trade/observe/feed/)

> ⚠️ **스캔 펀넬이 아니라 `trade/entry` order loop 이 소비**한다. 루프는 두 seam(가격 feed=PriceSnapshot,
> 지표 feed=rvol/atr)에 배선되며 여기가 그 구현체. 단일 가격 스냅샷이 못 싣는 파생지표(ATR·RVOL)를 완료봉에서 산출.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **kis_feed** | KIS quote → PriceSnapshot(가격·VWAP·고저·누적거래량·최우선 호가) DataFeedProtocol | inquire-price/orderbook 필드 라이브 확인(stck_prpr·wghn_avrg_stck_prc 등) | [kis_feed.py:58](../../trade/observe/feed/kis_feed.py) |
| **kis_indicator_feed** | 완료 일봉에서 ATR(14)=초기 스톱 거리 · RVOL=activation 밴드 산출(당일 partial 봉 drop) | inquire-daily FHKST03010100·NEWEST-FIRST·당일 partial 제외 | [kis_indicator_feed.py:107](../../trade/observe/feed/kis_indicator_feed.py) |
| **kis_daily_records** | 일봉 output2 → 시간순 DailyBar(지표 feed 의 ATR/RVOL baseline) | V2 확정 KIS 키(stck_bsop_date/oprc/hgpr…) | [kis_daily_records.py:39](../../trade/observe/feed/kis_daily_records.py) |
| **kis_minute_records** | KIS 분봉 응답을 시간순 bar로 정규화하는 공용 파서 | provider·feed가 공유하는 분봉 payload 계약 | [kis_minute_records.py](../../trade/observe/market_data/kis_minute_records.py) |
| **replay_feed** | 스크립트 결정론 ReplayFeed + NullIndicatorFeed(테스트·오프라인 replay 루프 구동) | 라이브 어댑터 부재 시 stand-in(두 seam 대체) | [replay_feed.py:44](../../trade/observe/feed/replay_feed.py) |

*(+ feed/__init__ 마커)*

---

## 6. market_context — 스캔레벨 시장맥락 (10파일) — [../../trade/observe/market_context/](../../trade/observe/market_context/)

> 종목별 vote 가 아니라 **스캔당 1값**(시장이 넓은가/좁은가·레짐·섹터·테마). 전부 **soft cohort 축**(랭킹 무영향·
> hard gate 아님·trade-inert — flow/03 §0). scan_orchestrator 가 스캔당 1회 읽어 provenance 에 stamp.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **market_context_builder** | board별 index OHLCV→trend/volatility/composite_regime + 투자자 flow→kr_flow_state 단일 생산자. board provider의 실제 `kis|krx` 선택과 winning series 마지막 완료 거래일도 함께 동결해 scan date로 수급 최신일을 위장하지 않는다 | flow/03 §1.3 layer_design·breadth 단일문자열의 superset | [market_context_builder.py](../../trade/observe/market_context/market_context_builder.py) |
| **board_context** | KOSPI/KOSDAQ index bars + 시장 flow → board 서브상태 seam(None=미측정) | scan-level seam(MarketBreadthProvider 미러·1 fetch/board) | [board_context.py:23](../../trade/observe/market_context/board_context.py) |
| **breadth** | 시장 폭 scan-level seam(MarketBreadthProvider Protocol·per-candidate 아님) | signal_enrichment 분할(2026-06-14·API 불변) | [breadth.py:13](../../trade/observe/market_context/breadth.py) |
| **market_breadth** | A/D 비율 + top-N 시총 집중도 → 4단계 건전성(STRONG/NORMAL/WEAK/DETERIORATING) | V2 BreadthEngine port·Zweig A/D·fake-rally/breadth-divergence 문헌 | [market_breadth.py:123](../../trade/observe/market_context/market_breadth.py) |
| **kospi_regime** | regime NUMBERS(ma20/20일수익률/realized-vol) + canonical BULL/SIDEWAYS/BEAR LABEL(2 출력) | V2-parity·D3-4 regime canonical single-source | [kospi_regime.py:83](../../trade/observe/market_context/kospi_regime.py) |
| **kospi_regime_feed** | KIS 인덱스 일봉 1회/거래일 → KospiRegime numbers + state label(당일 partial drop) | inquire-daily-indexchartprice FHKUP03500100·kospi_trend_ok 게이트 2026-06-15 영구제거(라벨화) | [kospi_regime_feed.py:68](../../trade/observe/market_context/kospi_regime_feed.py) |
| **kis_index_records** | 인덱스 일봉(output2) → 시간순 IndexBar(regime feed 입력) | FHKUP03500100·2026-06-03 paper probe(KOSPI 0001) | [kis_index_records.py:54](../../trade/observe/market_context/kis_index_records.py) |
| **sector_rs provider** | 섹터 구성·수익률을 `trade.shared.quant.sector_rs`로 계산해 스캔 enrichment에 주입 | scan-level cross-sectional context | [live_providers.py](../../trade/observe/orchestration/live_providers.py) |
| **theme_cluster** | 같은 스캔에서 ≥min_symbols 후보가 공유한 뉴스 키워드 → 테마 클러스터·멤버십(대장주 태그) | P8-2·"전쟁→석유/건설" 비전·⚠️Codex 경고(테마 신호는 per-stock 태그보다 위험) | [theme_cluster.py:137](../../trade/observe/market_context/theme_cluster.py) |

*(+ market_context/__init__ 마커. breadth.py=seam Protocol·market_breadth.py=순수 수식 — 별개 파일.)*

---

## 7. orchestration — 스캔 조립·후보 export (5파일) + 루트 정책 (2파일)

> 순수 부품들을 하나의 스캔 실행으로 엮고(§0 다이어그램), strategy(route/specialist/rank)로 위임했다가 ranked 를
> 받아 export 한다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **scan_orchestrator** | 펀넬 전 단계 배선(§0 체인)·데이터소스 BarProvider seam 주입·reject 기록·시나리오 큐 enqueue·워치리스트 seed/큐레이션 | Phase 1-B·look-ahead 3계약(partial 제외·expected_bar_date stale 게이트·now_iso 강제) | [scan_orchestrator.py:194](../../trade/observe/orchestration/scan_orchestrator.py) |
| **candidate_writer** | ranked → candidate.v1 JSON atomic write. `ScanRunEvidence`/`CandidateEvidence` identity와 후보×playbook `ScenarioMatchSet`을 함께 영속하고 같은 match set을 scenario intake에 전달 | Phase 1 Research identity 폐회로 | [candidate_writer.py](../../trade/observe/orchestration/candidate_writer.py) |
| **live_providers** | settings → KIS/KRX authed provider 14종 조립(build_*_provider) | scan_runner 라이브 wiring 추출(2026-06-14·byte-identical) | [live_providers.py:52](../../trade/observe/orchestration/live_providers.py) |
| **provider_bundle** | enrichment provider 객체들의 typed 컨테이너(run_scan 19 kwargs 반복 제거) | skeleton §6 U1·coupling_map T1/T3 | [provider_bundle.py:52](../../trade/observe/orchestration/provider_bundle.py) |
| **scan_profile** (루트) | profile별 실행정책(필요 데이터·라벨·만료·출력) 선언 + capability 게이팅("데이터 없는 profile fail-loud") | SCAN-2(SCAN-1 이 profile 깔았으나 미분기하던 것 배선) | [scan_profile.py:60](../../trade/observe/scan_profile.py) |

*(+ orchestration/__init__ 마커 · 루트 observe/__init__ 마커)*

---

## 8. RD-8.18 스캔 정합성 보완 (2026-08-09)

- 장전 daily 후보의 `realtime_seed`는 실제 websocket/minute 관측으로 대체하지 않고 seed 출처·기준시각을
  명시한다. 장중 scout가 fresh snapshot을 결합할 때만 realtime provenance로 승격하며, 결손은 기존 daily
  값으로 조용히 위장하지 않는다.
- opening gap은 당일 open 대 `prior_close`로만 계산한다. current/capture price 대 prior close를 gap으로
  재명명하는 경로를 제거했고, `prior_close` 결손 시 GAP 후보를 만들지 않는다.
- 후보 타입이 비면 모멘텀 타입을 기본 주입하지 않는다. 데이터 coverage가 낮은 family score는 50점 쪽으로
  shrink하고, top-N은 family cap을 적용해 단일 momentum 군집이 워치리스트를 독점하지 못하게 한다.
- EOD 값만 있는 US 스카우트는 완료봉 RVOL·수익률을 `EVENT_DRIVEN` 관찰 후보로만 내며 GAP_FOLLOW와
  INTRADAY_MOMENTUM을 생성하지 않는다. 해당 시드도 actual opening/intraday capability 전까지
  `OBSERVATION_ONLY`다.

---

## 9. 잔여·미해결

현재 열린 계약은 [plan.md](plan.md)가 단일 기준이다.

- 호출 예산과 rate limiter를 측정하고 provider별 평일 장중 probe를 완료한다.
- NXT 지원 여부를 명시적으로 결정하고 데이터 provenance와 품질 상태를 보존한다.
- 임계값은 forward shadow 분포가 확보되기 전까지 prior로 표시하며 자동 승격하지 않는다.

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 스캔 조립(오케스트레이터) | [orchestration/scan_orchestrator.py](../../trade/observe/orchestration/scan_orchestrator.py) | 펀넬 전 단계 배선·reject·시나리오 큐 enqueue |
| 후보 export | [orchestration/candidate_writer.py](../../trade/observe/orchestration/candidate_writer.py) | candidate.v1 JSON(표시·감사 아티팩트) |
| 라이브 provider 조립 | [orchestration/live_providers.py](../../trade/observe/orchestration/live_providers.py) · [orchestration/provider_bundle.py](../../trade/observe/orchestration/provider_bundle.py) | settings→provider 14종·typed 컨테이너 |
| hard 필터 | [gates/](../../trade/observe/gates/) | universe·quality·scout·status |
| 후보 분류 | [classify/candidate_type_classifier.py](../../trade/observe/classify/candidate_type_classifier.py) | CANDIDATE_TYPES(activation 구동) |
| 기저 봉 | [market_data/](../../trade/observe/market_data/) | MinuteBar·리샘플 (DailyBar·세션캘린더는 2026-07-12 shared로 이동) |
| 라이브 루프 feed | [feed/](../../trade/observe/feed/) | PriceSnapshot·IndicatorFeed(trade/entry 소비) |
| 외부 데이터소스 | [providers/](../../trade/observe/providers/) | KIS/KRX/Naver/DART와 CompanyAnalysis용 KIS 5종·OpenDART 회사/전체재무 정규화·cache. KIS 컨센서스 빈 결과에만 FnSpace 유료 집계 대체(`FNSPACE_API_KEY`), Naver 웹검색은 공식 발행처 PDF 발견에만 사용 |
| 시장맥락 | [market_context/](../../trade/observe/market_context/) | board/breadth/regime/sector/theme(soft cohort) |
| 실행정책 | [scan_profile.py](../../trade/observe/scan_profile.py) | profile별 필요데이터·capability 게이팅 |
| **위임(strategy)** | [../../trade/strategy/signals/route/engine_router.py](../../trade/strategy/signals/route/engine_router.py) · [../../trade/strategy/ranking/family_score_aggregator.py](../../trade/strategy/ranking/family_score_aggregator.py) · [../../trade/strategy/ranking/candidate_ranker.py](../../trade/strategy/ranking/candidate_ranker.py) | 엔진 vote·family 점수·랭킹(observe 밖·§ strategy README) |
# 데스크 인터랙티브 차트 공통화 (2026-08-06)

국장 분석 차트도 미장과 같은 Lightweight Charts/`LiveChartBook` 계약을 사용한다. 활성 종목은 KIS
`H0STCNT0`, 저장된 분석은 `ChartSeries(1d/1m/5m/15m)`가 정본이다. 화면은 확대·이동·십자선과 기존
지지·저항·존·진입·손절·목표·평단 오버레이를 제공하지만 값을 새로 계산해 봇으로 돌려보내지 않는다.
실시간 봉은 KST 09:00~15:30 정규장만 채택하고 중복·역순·장외·stale·부분봉을 명시한다. 2026-08-06
005930 실분석에서 동일 1분 원천으로 1m 1,550봉·5m 313봉·15m 109봉을 영속했고, 각 exact revision을
실데스크 `/api/stock/chart`가 200으로 반환했다. WebSocket 실수신은 별도 bounded probe의 46필드 계약으로
검증하며 과거봉 생성 성공을 실시간 수신 성공으로 바꿔 말하지 않는다.

## 부록 — 유동성 축 env 키(2026-09-06 추가 · `env/*.env` 는 미수정, 기본값이 곧 운영값)

| 키 | 기본값 | 뜻 |
|---|---|---|
| `KR_LIQUIDITY_FLOOR_MODE` | `quantile` | `fixed` 로 두면 재교정을 끄고 고정 50억(구 동작). |
| `KR_LIQUIDITY_FLOOR_QUANTILE` | `0.6513` | 시총적격 코호트에서 하한이 놓일 분위(2026-01 실측 anchor). |
| `KR_LIQUIDITY_LOOKBACK_DAYS` | `20` | 표본 창(완료 거래일). 10세션 미만이면 고정 폴백. |
| `KR_MIN_TURNOVER_KRW` | (미설정) | 설정하면 재교정을 무시하고 그 값을 쓴다(운영자 오버라이드). |
| `ENTRY_CONFIRM_TURNOVER_MIN` | (미설정) | 발화 확인 게이트 X-1 하한 오버라이드. 미설정 = 재교정 하한과 동일. |
| `KR_MAX_PARTICIPATION_PCT` | `1.0` | 주문 notional 의 ADV 참여율 상한(%). 초과분은 **수량 축소**(차단 아님). |
