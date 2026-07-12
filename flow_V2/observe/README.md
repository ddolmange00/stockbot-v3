# observe 계층 — 스캔 펀넬·데이터 provider·시장맥락 사전 (작동원리 한눈에 보기)

> **이 파일 = "관측층의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> observe 는 **① 외부 데이터 조달(providers/feed) ② 펀넬 hard 필터(gates) ③ 후보 분류(classify) ④ 시장맥락 산출
> (market_context) ⑤ 스캔 조립·후보 export(orchestration)** 를 담당한다 — 신호/패턴 탐지 엔진(vote 찍기)은
> strategy 계층(`trade/strategy/signals`) 소관이며 여기서는 그 엔진에 **먹일 데이터를 만들고 펀넬을 흐르게** 한다.
> 코드에 흩어진 docstring·라이브 probe 근거를 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일/provider 를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../03_S1_kernel_observe/research.md · ../03_S1_kernel_observe/result.md.

**규모(실측 2026-07-12): `trade/observe/` 하위 Python 파일 총 57개 · 그룹 8개**(루트 2 · gates 5 · classify 2 ·
market_data 5 · feed 6 · providers 22 · market_context 10 · orchestration 5). `__init__.py` 8개는 패키지 마커/서브모듈
docstring(gates·providers 는 그룹 설명 보유).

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
| **universe_filter** | 지표 산출 후 BarData 를 시총·거래대금·가격으로 좁힘 — 판정 술어(`passes_kr_universe`)는 krx_universe 단일 소스 재사용(정의 이원화 방지) | krx_universe SSOT 공유 | [universe_filter.py:35](../../trade/observe/gates/universe_filter.py) |
| **data_quality_gate** | STALE·CORRUPT 를 **병렬 수집**해 둘 다 보고(구 단일-status 반환이 corrupt 존재 시 stale 을 가리던 결함 해소·P11) — 스캔 status 우선순위 CORRUPT>STALE>OK | S1-W2b P11 계약 | [data_quality_gate.py:51](../../trade/observe/gates/data_quality_gate.py) |
| **cheap_scout_runner** | RVOL + 레벨 근접 경량 scout — specialist 분석 가치 있는 종목만 통과 | Phase1 prior(min_rvol 1.5·min_scout 40 — "Quant Researcher review pending" 미검증 잔존) | [cheap_scout_runner.py:18](../../trade/observe/gates/cheap_scout_runner.py) |
| **stock_status** | 거래정지/관리종목/투자위험·경고/정리매매 = 거래불가 객관사실 hard 차단(매력도 아님) — quote 와 동일 inquire-price 응답 1콜에 상태 필드 포함 | 2026-06-01 paper probe(005930 등 4종·temp_stop_yn/mang_issu_cls_code) | [stock_status.py:93](../../trade/observe/gates/stock_status.py) |
| gates/__init__ | 그룹 역할 주석(gate 엔진 전용 파일·동작 불변) | 2026-06-14 역할별 그룹화 | [gates/__init__.py:1](../../trade/observe/gates/__init__.py) |

---

## 2. providers — 외부 API 데이터 조달 (22파일) — [../../trade/observe/providers/](../../trade/observe/providers/)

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

### 2-2. KRX (pykrx) 데이터 스택 (11파일)
> KRX MDC 엔드포인트는 익명 접근 차단 → 로그인 세션 선행 필수. OHLCV 만 naver 백엔드라 익명 동작.

| 파일 | 뭘 하나 (원리) | 자료조사 근거(probe·함정) | file:line |
|---|---|---|---|
| **krx_session** | pykrx MDC 데이터용 인증 세션 명시 주입(import-시 자동 로그인 회피) | 2026-05-31 probe(익명 POST → HTTP 400 'LOGOUT') | [krx_session.py:34](../../trade/observe/providers/krx_session.py) |
| **krx_universe** | 시총 universe 진입점 — 시총·거래대금·가격으로 "자격"만 판정 | get_market_cap_by_ticker·2026-05-31 authed probe | [krx_universe.py:94](../../trade/observe/providers/krx_universe.py) |
| **krx_ohlcv** | 전 종목 일봉 OHLCV+시총 1콜 + per-ticker history 파서 | get_market_ohlcv_by_ticker·2026-06-02 authed probe(시총 포함) | [krx_ohlcv.py:68](../../trade/observe/providers/krx_ohlcv.py) |
| **krx_bar_provider** | 라이브 BarProvider(get_universe_bars)+DailyHistoryProvider — KRX-first premarket | 비거래일 함정(주말 close=0 948행 → 레퍼런스 ticker 캘린더 확인) | [krx_bar_provider.py:85](../../trade/observe/providers/krx_bar_provider.py) |
| **krx_investor_flow** | 종목·일자별 투자자 순매수(외국인/기관 KRW 부호有) → InvestorFlowDay | get_market_trading_value_by_date·2026-05-31 authed 컬럼 실측 | [krx_investor_flow.py:53](../../trade/observe/providers/krx_investor_flow.py) |
| **krx_short_interest** | 공매도 잔고/비중 시계열 → ShortBalanceDay | get_shorting_balance_by_date·2026-05-31 authed probe | [krx_short_interest.py:46](../../trade/observe/providers/krx_short_interest.py) |
| **krx_sector** | 업종 분류(종가·시총·등락률 1콜) → SectorMemberReturn(sector RS 입력) | get_market_sector_classifications(업종명 taxonomy·1일 return v1) | [krx_sector.py:93](../../trade/observe/providers/krx_sector.py) |
| **krx_rs_provider** | 완료-종가 맵 1회 → IBD RS Rating lookup(cross-sectional 모멘텀) | 순수 rs_rating 수식(strategy)에 라이브 소스 배선 | [krx_rs_provider.py:80](../../trade/observe/providers/krx_rs_provider.py) |
| **krx_factor_provider** | residual + dynamic 팩터 모멘텀 맵(시장·섹터 제거) | 순수 factor_momentum 수식(strategy)에 KOSPI 인덱스+종목 종가 배선 | [krx_factor_provider.py:109](../../trade/observe/providers/krx_factor_provider.py) |
| **krx_breadth_provider** | 전-시장 완료세션 스냅샷 → MarketBreadthSnapshot 1/scan(scan-level context) | 순수 compute_market_breadth 에 라이브 KRX 배선 | [krx_breadth_provider.py:66](../../trade/observe/providers/krx_breadth_provider.py) |
| **krx_board_context** | KOSPI/KOSDAQ 인덱스 봉 + 시장 투자자 flow → build_market_context board 서브상태 배선 | get_index_ohlcv_by_date(soft cohort·zero weight) | [krx_board_context.py:79](../../trade/observe/providers/krx_board_context.py) |

### 2-3. 뉴스·공시 (2파일)
| 파일 | 뭘 하나 (원리) | 자료조사 근거(probe) | file:line |
|---|---|---|---|
| **naver_news** | 종목명/티커 뉴스 검색 → NewsArticleRow(velocity·theme 키워드 원료) | GET openapi.naver.com/v1/search/news·2026-06-02 probe(005930) | [naver_news.py:40](../../trade/observe/providers/naver_news.py) |
| **dart_client** | corp_code 매핑(ZIP 캐시) + 공시검색 표제 → 부정공시 판정 입력 | opendart.fss.or.kr/api·crtfc_key·순수 zipfile/ElementTree 파서 | [dart_client.py:131](../../trade/observe/providers/dart_client.py) |

*(+ providers/__init__ 그룹 역할 주석 [providers/__init__.py:1](../../trade/observe/providers/__init__.py) — 21 provider + 1 마커 = 22)*

---

## 3. market_data — 봉·세션·리샘플 기저 primitive (5파일) — [../../trade/observe/market_data/](../../trade/observe/market_data/)

> 상위 레이어 의존 0 의 공용 타입/유틸. 모든 소비자(펀넬·specialist·feed)가 한 타입을 공유.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **daily_bar** | 일봉 OHLCV 정본 타입(DailyBar) — S1 이중정의 통일 | ⚠️ parse 는 당일 partial 봉을 최신 원소로 포함할 수 있음(KIS probe·소비자가 완료봉만 써야) | [daily_bar.py:23](../../trade/observe/market_data/daily_bar.py) |
| **kis_minute_records** | 1분봉(output2) → tz-aware MinuteBar 파서 + 페이지네이션 | inquire-time-itemchartprice FHKST03010200 | [kis_minute_records.py:113](../../trade/observe/market_data/kis_minute_records.py) |
| **market_session** | KRX+NXT 세션 캘린더 — 현재 phase·적용 scan profile·최근 완료세션 판정 | NXT(넥스트레이드 2025-03-04 출범) 12시간 스케줄 + KRX | [market_session.py:116](../../trade/observe/market_data/market_session.py) |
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
| **kis_minute_feed** | read-only 클라이언트를 공용 paginator 에 바인딩 → 라이브 분봉 fetch | 공용 paginator seam(양 프로세스 공유·layering 동일) | [kis_minute_feed.py:32](../../trade/observe/feed/kis_minute_feed.py) |
| **replay_feed** | 스크립트 결정론 ReplayFeed + NullIndicatorFeed(테스트·오프라인 replay 루프 구동) | 라이브 어댑터 부재 시 stand-in(두 seam 대체) | [replay_feed.py:44](../../trade/observe/feed/replay_feed.py) |

*(+ feed/__init__ 마커)*

---

## 6. market_context — 스캔레벨 시장맥락 (10파일) — [../../trade/observe/market_context/](../../trade/observe/market_context/)

> 종목별 vote 가 아니라 **스캔당 1값**(시장이 넓은가/좁은가·레짐·섹터·테마). 전부 **soft cohort 축**(랭킹 무영향·
> hard gate 아님·trade-inert — flow/03 §0). scan_orchestrator 가 스캔당 1회 읽어 provenance 에 stamp.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **market_context_builder** | board별 index OHLCV→trend/volatility/composite_regime + 투자자 flow→kr_flow_state 단일 생산자 | flow/03 §1.3 layer_design·breadth 단일문자열의 superset | [market_context_builder.py:43](../../trade/observe/market_context/market_context_builder.py) |
| **board_context** | KOSPI/KOSDAQ index bars + 시장 flow → board 서브상태 seam(None=미측정) | scan-level seam(MarketBreadthProvider 미러·1 fetch/board) | [board_context.py:23](../../trade/observe/market_context/board_context.py) |
| **breadth** | 시장 폭 scan-level seam(MarketBreadthProvider Protocol·per-candidate 아님) | signal_enrichment 분할(2026-06-14·API 불변) | [breadth.py:13](../../trade/observe/market_context/breadth.py) |
| **market_breadth** | A/D 비율 + top-N 시총 집중도 → 4단계 건전성(STRONG/NORMAL/WEAK/DETERIORATING) | V2 BreadthEngine port·Zweig A/D·fake-rally/breadth-divergence 문헌 | [market_breadth.py:123](../../trade/observe/market_context/market_breadth.py) |
| **kospi_regime** | regime NUMBERS(ma20/20일수익률/realized-vol) + canonical BULL/SIDEWAYS/BEAR LABEL(2 출력) | V2-parity·D3-4 regime canonical single-source | [kospi_regime.py:83](../../trade/observe/market_context/kospi_regime.py) |
| **kospi_regime_feed** | KIS 인덱스 일봉 1회/거래일 → KospiRegime numbers + state label(당일 partial drop) | inquire-daily-indexchartprice FHKUP03500100·kospi_trend_ok 게이트 2026-06-15 영구제거(라벨화) | [kospi_regime_feed.py:68](../../trade/observe/market_context/kospi_regime_feed.py) |
| **kis_index_records** | 인덱스 일봉(output2) → 시간순 IndexBar(regime feed 입력) | FHKUP03500100·2026-06-03 paper probe(KOSPI 0001) | [kis_index_records.py:54](../../trade/observe/market_context/kis_index_records.py) |
| **sector_rs** | 섹터별 cap-weighted N일 수익률 − 시장 수익률 = 섹터 RS → LEADING/LAGGING | SCAN-9·V2 sector_macro F1·cross-sectional | [sector_rs.py:86](../../trade/observe/market_context/sector_rs.py) |
| **theme_cluster** | 같은 스캔에서 ≥min_symbols 후보가 공유한 뉴스 키워드 → 테마 클러스터·멤버십(대장주 태그) | P8-2·"전쟁→석유/건설" 비전·⚠️Codex 경고(테마 신호는 per-stock 태그보다 위험) | [theme_cluster.py:137](../../trade/observe/market_context/theme_cluster.py) |

*(+ market_context/__init__ 마커. breadth.py=seam Protocol·market_breadth.py=순수 수식 — 별개 파일.)*

---

## 7. orchestration — 스캔 조립·후보 export (5파일) + 루트 정책 (2파일)

> 순수 부품들을 하나의 스캔 실행으로 엮고(§0 다이어그램), strategy(route/specialist/rank)로 위임했다가 ranked 를
> 받아 export 한다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **scan_orchestrator** | 펀넬 전 단계 배선(§0 체인)·데이터소스 BarProvider seam 주입·reject 기록·시나리오 큐 enqueue·워치리스트 seed/큐레이션 | Phase 1-B·look-ahead 3계약(partial 제외·expected_bar_date stale 게이트·now_iso 강제) | [scan_orchestrator.py:194](../../trade/observe/orchestration/scan_orchestrator.py) |
| **candidate_writer** | ranked → candidate.v1 JSON atomic write(provenance 각인) — S4 이후 트레이더 입력경계 아닌 표시·감사 export | E5 EXPORT ARTIFACT 역할(진입 좌표는 시나리오 큐) | [candidate_writer.py:82](../../trade/observe/orchestration/candidate_writer.py) |
| **live_providers** | settings → KIS/KRX authed provider 14종 조립(build_*_provider) | scan_runner 라이브 wiring 추출(2026-06-14·byte-identical) | [live_providers.py:52](../../trade/observe/orchestration/live_providers.py) |
| **provider_bundle** | enrichment provider 객체들의 typed 컨테이너(run_scan 19 kwargs 반복 제거) | skeleton §6 U1·coupling_map T1/T3 | [provider_bundle.py:52](../../trade/observe/orchestration/provider_bundle.py) |
| **scan_profile** (루트) | profile별 실행정책(필요 데이터·라벨·만료·출력) 선언 + capability 게이팅("데이터 없는 profile fail-loud") | SCAN-2(SCAN-1 이 profile 깔았으나 미분기하던 것 배선) | [scan_profile.py:60](../../trade/observe/scan_profile.py) |

*(+ orchestration/__init__ 마커 · 루트 observe/__init__ 마커)*

---

## 8. 잔여·미해결 (평일 게이트·후속 트랙 귀속 — S1 result.md §남은위험 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **regime canonical 미판정** — kospi_regime(ma20) vs quant/market_regime(5-factor trend) 이원 | S3 결정핵 설계서 canonical 단일화(order-path·소유권 걸침) | S3 |
| 2 | **theme prior 미검증** — theme_cluster 는 A1~A3 로 뉴스-키워드 기반 배선됨(구 "미배선" 해소), 그러나 대장주 게이트 weight·전용 theme provider 는 prior | THEME_LEADER cohort forward shadow 로 조정 + 전용 provider 설계 | S3·알파 루프 |
| 3 | **MinuteBar 분 라벨 관례 미확정**(시작분/종료분) → 60m/240m 경계 ±1분 | 실봉 probe 로 확정(look-ahead 는 어느 관례든 불가 — 검수 확인) | S3(소비 배선 전) |
| 4 | **scout·classifier 임계 미검증** — "Quant Researcher review pending" prior(min_rvol 1.5·scout 40·classify 임계) | forward 측정 후 조정(원칙 G·auto-tune 금지) | S2/S3 |
| 5 | **universe 하드컷** — 시총 1000억·거래대금 50억(소형 성장주 원천 배제) | 워치리스트 seed union 으로 완화 배선됨(scan_orchestrator seed) + research prior 재정초 | S2/S3 |
| 6 | **DataQuality.stale_symbols 필드명 legacy byte-compat** codify | candidate 스키마 차기 rev 에서 필드 분리 | S4(스키마 승계) |
| 7 | **KIS_QUOTE_* rate 실한도 미측정** — quote 2번째 앱키 실한도·캐시 무간섭·order 예산 비잠식·장중 게이트 4항 미측정 | probe 스크립트 신설·**평일 09:00~15:20 KST 장중에만 실행** | 독립 probe(다음 평일) |
| 8 | **주말 네트워크 의존 테스트** — KIS/pykrx 라이브 의존 테스트는 장외 404(HEAD 실패집합과 IDENTICAL = 신규 회귀 0) | 평일 재가동 시 라이브 검증 | 평일 게이트 |

> 라이브 probe 근거(memory): NEWEST-FIRST 정렬·당일 partial 봉 index0 포함·rate-limit 5순차 OK ~1.5-2.2s/콜 =
> `reference-kis-paper-probe-20260601` / KRX MDC 익명차단(HTTP 400 LOGOUT) = krx_session probe. 264봉 등 정확한
> 페이지백 한도는 **미측정**(잔여 #7 rate probe 로 확정).

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 스캔 조립(오케스트레이터) | [orchestration/scan_orchestrator.py](../../trade/observe/orchestration/scan_orchestrator.py) | 펀넬 전 단계 배선·reject·시나리오 큐 enqueue |
| 후보 export | [orchestration/candidate_writer.py](../../trade/observe/orchestration/candidate_writer.py) | candidate.v1 JSON(표시·감사 아티팩트) |
| 라이브 provider 조립 | [orchestration/live_providers.py](../../trade/observe/orchestration/live_providers.py) · [orchestration/provider_bundle.py](../../trade/observe/orchestration/provider_bundle.py) | settings→provider 14종·typed 컨테이너 |
| hard 필터 | [gates/](../../trade/observe/gates/) | universe·quality·scout·status |
| 후보 분류 | [classify/candidate_type_classifier.py](../../trade/observe/classify/candidate_type_classifier.py) | CANDIDATE_TYPES(activation 구동) |
| 기저 봉·세션 | [market_data/](../../trade/observe/market_data/) | DailyBar·MinuteBar·세션·리샘플 |
| 라이브 루프 feed | [feed/](../../trade/observe/feed/) | PriceSnapshot·IndicatorFeed(trade/entry 소비) |
| 외부 데이터소스 | [providers/](../../trade/observe/providers/) | KIS 8·KRX 11·Naver/DART 2 |
| 시장맥락 | [market_context/](../../trade/observe/market_context/) | board/breadth/regime/sector/theme(soft cohort) |
| 실행정책 | [scan_profile.py](../../trade/observe/scan_profile.py) | profile별 필요데이터·capability 게이팅 |
| **위임(strategy)** | [../../trade/strategy/signals/route/engine_router.py](../../trade/strategy/signals/route/engine_router.py) · [../../trade/strategy/ranking/family_score_aggregator.py](../../trade/strategy/ranking/family_score_aggregator.py) · [../../trade/strategy/ranking/candidate_ranker.py](../../trade/strategy/ranking/candidate_ranker.py) | 엔진 vote·family 점수·랭킹(observe 밖·§ strategy README) |
