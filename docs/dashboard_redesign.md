# 주식 대시보드 재설계 — 다세션 프로그램 (2026-06-28 확정)

> 대표님 결정: 크립토는 **그대로 두고**(나중에 크립토 세션에서 CRYPTO_PROJECT로 이전) **주식만 개선**. 후보 메뉴
> "다 너무 좋다 전부 진행". 한 세션 한 슬라이스. 통합 `dashboard/templates/index.html`의 **주식 부분만** 수술
> (크립토 탭/`crypto_reader`/crypto 라우트 무접촉). SSOT = 이 문서.
>
> 배경 감사(2026-06-28): 체결기록 2세대 — **Gen1**(TradingLoop→EventLogWriter→4 event_logs) **라이브 死**(인스턴스화
> production 0), 라이브 writer = **Gen2**(order_loop/observe→`trade_events.jsonl`). dashboard가 Gen1을 읽어 빈 패널.
> shadow 모드=observe가 **counterfactual 파티션**(`shared/logs/counterfactual/`)에 trade_events 기록.

## 철학 (대표님)
- **후보 잘 뽑아도 매매 못하면 꽝** → 후보 성과가 아니라 **실제 매매 성과**가 핵심. + **후보→매매 전환율**.
- UI 슬림: 핵심만, 투머치 제거. 시기상조(데이터 수주 후) 패널은 '측정' 탭으로 접어두기(보존+슬림).

## 확정 후보 (전부 진행)
**제거**: ①채택후보 성과 그래프(spQualKpis+spTrendChart) ②게이트 기회비용 막대그래프(자세한진단 맨 위 shGateChart)
③트레이딩 루프 Gen1 주문/이벤트 행(stOrders·stEvents) ④시기상조 측정패널(forward lift·과필터·promotion·게이트
기회비용)=**'측정' 탭으로 접기**(제거 아님).
**고침**: 💰 매매 손익 패널 → **Gen2(trade_events·counterfactual)** 배선(실매매 성과 진짜로).
**추가(대표님 명시·크립토 차용)**: PnL 그래프(일별 막대+누적 선·일/주/월) · 성장추세 3그래프(시드대비 TWR·롤링
net-R·언더워터 drawdown).
**추가(V2 채굴+제안)**: 후보→매매 전환율 · 운영 KPI(승률·PF·기대값 R·평균보유·MaxDD·SQN) · 반사실 오픈 포지션
실시간(진입가·현재가·MFE_R·stop·상태) · 반사실 청산 피드(진입→청산·exit_reason·R·보유) · setup/playbook별 성과 ·
일별 수익률 히트맵 · AI Reasoning Feed(진입 이유) · 진입 위치 차트(캔들+진입/청산 마커).

## ⚠️ 데이터 의존 (정직)
S2~ 대부분 **shadow trade_events 데이터 필요** → 봇 가동 후 채워짐. 봇-off선 **구조+렌더+offline 처리**를 구축
(빈 상태 honest). net-R/비용은 **D2 후**(현재 gross R만). setup_archetype은 S1 stamp 완료(D0-S1). 진입위치차트=과거
OHLCV 소스 추가 필요. AI Reasoning=EntrySnapshot.feature_snapshot/decision provenance 소비.

## 슬라이스 분해 (순서)
- **S1 (토대·이 세션)**: ①Gen2 실매매 성과 reader 신설(`trade_events`→`build_closed_trades`→ClosedTrade[]→P&L
  시계열·KPI·오픈/청산·archetype 집계, counterfactual 파티션 log_dir) + 라우트 + 테스트. **백엔드 키스톤**(모든 패널
  소비처). index.html 프론트 수술은 S2.
- **S2 (프론트 수술) ✅**: index.html 주식 수술 완료 — 제거(채택후보 성과 `spQualKpis`/`spTrendChart`+`paintScannerQuality`/
  `renderPerfTrend`·게이트 막대 `shGateChart`+`renderGateChart`·Gen1 행 `stOrders`/`stEvents`) + "자세한 진단"→**"측정"
  탭** 개명(시기상조 과필터·게이트표·forward lift·활성화·promotion 통합; 과필터는 핵심진단→측정으로 이동) + 💰 패널을
  **Gen2 `/api/shadow_perf`(S1 reader)** 배선(신규 `paintShadowPerf`·gross KPI 8종·`renderStockPnl`을 gross
  `realized_gross_krw`/`cumulative_gross_krw`로 적응·offline-honest). fetch 목록 `/api/shadow_perf` 추가·죽은
  `/api/orders`·`/api/events` 소비 제거(라우트는 D6서 백엔드 retire·테스트 커플링 보존). 크립토 무접촉. **검증**: 전체
  pytest 4486 회귀 0·ruff clean·`node --check` JS OK·제거 식별자 잔여 grep 0·대시보드 라우트 테스트 통과. (.py 무변경.)
- **S3 ✅**: PnL 그래프 일/주/월 토글(`#spPnlToggle`·crypto `aggregatePnl` 재사용·gross 필드 정규화) + **성장추세
  3그래프**(crypto `growthLine` 차용·신규 `renderStockGrowth`): 누적 gross R / 롤링20 gross-R / 언더워터 R. 데이터=S1
  reader 확장 `growth`(신규 `_growth`·**R-multiple equity curve**·시드 무관·Van Tharp·gross_r 산출 가능 청산만·체결일·
  trade_id 결정론 정렬·cum_r/rolling_r/underwater_r/final_cum_r/max_drawdown_r). 운영 KPI(승률·PF·기대값R·평균보유·
  MaxDD·SQN)=S2 💰 `spfKpis` 8종에 이미 surfaced → 중복 패널 미신설(원칙 D). 정직: 섀도우는 계좌/시드 부재→TWR
  대신 R-equity(seed-invariant)·net=D2. **검증**: pytest 4486→4488(reader growth 2테스트)·회귀 0·ruff clean·`node --check`
  JS OK. (.py=shadow_perf_reader.py만.)
- **S4 ✅**: ①후보→매매 전환 퍼널(🔄·`paintConversion`: 오늘 후보[scan candidate_count] vs 반사실 진입[reader 신규
  `entries`=n_open/n_closed/n_total/n_symbols·전수 distinct]·정직노트="다일 누적·동일일 1:1 아님→일별 링크는 후속")
  ②반사실 오픈 포지션 표(📂·`open_positions`·진입 동결값; 현재가·MFE는 섀도우 in-memory→라이브 join 후속 명시)
  ③반사실 청산 피드 표(📜·`closed_feed` 최근50·종목/셋업/진입·청산가/사유/수량/gross손익/gross R/보유·최신 먼저).
  `reasonBadge`에 Gen2 ExitReason 6종 매핑 추가(PROTECTIVE/TRAILING_STOP_HIT·SIGNAL_INVALIDATION·DATA_STALE·
  UNKNOWN_RECONCILED·UNKNOWN). **검증**: pytest 4488→4490(entries 2테스트)·회귀 0·ruff clean·`node --check` JS OK.
- **S5 ✅**: ①🏷️ 셋업(playbook)별 성과 표(`by_archetype`·표본/승률/평균 gross R/총 gross·소표본 주의 G)
  ②🗓️ 일별 수익률 히트맵(`renderHeatmap`·GitHub식 달력 주=열·요일=행·셀색=청산일 gross 강도 🟩/🟥·`pnl_series`
  만으로 렌더·월요일 정렬·강도=절대손익/maxAbs). reader 무변경(기존 데이터). **검증**: pytest 4490 회귀 0·ruff
  clean·`node --check` JS OK. (.py 무변경.)
- **S6 ✅**: ①**S6a AI Reasoning Feed**(🧠·reader 신규 `_reasoning_feed`/`_reasoning_row`=EntrySnapshot.
  feature_snapshot provenance·candidate_types/playbooks/scenario/market_cap+결과·`renderReasoningFeed` 카드·R:R)
  ②**S6b 진입 위치 차트**(📍·신규 `dashboard/stock_chart_reader.py` `StockChartReader`=pykrx 무인증 일봉·
  ticker_names 동형 백그라운드 캐시·fetch 주입가능·offline-honest·시크릿 0[no-secrets 불변 보존] + `/api/stock/chart`
  라우트 + Lightweight Charts `renderStockEntryChart`=일봉 캔들 + 반사실 진입▲/청산▼/오픈 마커[latestShadowPerf
  오버레이·closed_row에 entry_ts 추가]·심볼 셀렉터=매매종목). **검증**: pytest 4492→4497(chart reader 4 + route 1)·
  회귀 0·ruff clean·`node --check` JS OK.
- (크립토 이전 = 별도 크립토 세션·cross-repo·완료 후 주식서 크립토 제거.)

## ⇒ 프로그램 완료 (2026-06-28, S2~S6 전부)
S1(reader 토대)~S6(차트) 전 슬라이스 완료. 크립토 무접촉·read-only 불변 유지. **봇-off 한계(정직)**: 모든 패널은
shadow 가동 후 trade_events가 쌓여야 데이터 표시(현재 빈 상태 honest); net/비용=D2 후(현 gross R); 진입위치차트는
실 매매종목이 있어야 차트(없으면 빈 상태). 진입위치차트 OHLCV=pykrx(KIS 앱키 불요·대시보드 no-secrets 유지).
잔여 후속(데이터 누적/봇 가동 게이트): 동일일 후보↔진입 전환율 일별링크·오픈포지션 현재가/MFE 라이브 join(섀도우
in-memory persist)·swing 청산일 정밀화(D7)·net 비용(D2).

## 불변
- 크립토 무접촉(이번 프로그램). read-only 대시보드(주문/액션 버튼 금지). order-path 무관.
- shadow는 counterfactual 파티션 — paper와 disjoint(reader도 모드별 파티션 인지).

## S7 — 전략 카드 · 섹터 우세 · 국장/미장 페이지 분리 (2026-07-12 owner "진행하자" + "국장/미장 딱 분류")

- **전략별 후보 카드**(국장 탭): 검색식(SCREENER_* 15종)별 박스 — primary(`scan_strategy`) 기준 1곳 배치·
  나머지 전략 +N 뱃지·**발화 0 전략도 회색 카드**(배치2 발화율 관측 표면). 데이터 = surface 스냅샷
  candidates.items(신규 화이트리스트 투영: 2단 라벨·types·style·sector_rs_flag) + strategy_vocab
  (SSOT = trade.strategy.ranking.screeners.SCREENER_TAGS 레지스트리 파생). 구파일(라벨 도입 전) = "미라벨" 카드.
- **섹터 우세**(국장 탭): ①후보 섹터 정합 스택바(items의 SECTOR_LEADING/LAGGING 태그 조성 — 즉시)
  ②섹터별 RS 센터-제로 바 보드 — 스캐너가 매 스캔 계산하고 버리던 per-sector RS 맵을 **producer가
  `data/observe/sector_rs_snapshot.json`(sector_rs.v1)으로 영속**(scan_runner fail-soft 1지점) →
  surface 스냅샷 sector_rs 섹션 → 대시보드는 읽기만(재계산 0). 첫 스캔 후 채워짐.
- **국장/미장 페이지 분리**: 스톡 탭 3종 리네임(국장 매매현황/핵심 진단/측정) + **🇺🇸 미장 관측 탭 신설** —
  `UsObserveReader`가 U3 산출(`data/us/observe/candidates/US_*.json`) 최신 파일 직독(/api/us/scan·
  offline-honest). 미장은 scan_strategy 부재(U4 시드 소관) → candidate_types가 카드 축 + 전체 랭킹 표
  (종합/스윙/단타·신호 percentile). US 표면 export 생기면(U4+) 국장 동형 스냅샷 직독으로 전환(라우트 계약 유지).
- 검증: 신규 테스트(surface_export 4·routes 4·scan_runner 2) + 실데이터 렌더 스모크(KR items 38·vocab 15·
  US 후보 25) · 전체 pytest 10247 passed · ruff clean. read-only 불변 유지(POST 무라우트).

## D2 — 탭 활성 로드 분리 · 상단 상태 바 (2026-07-15)

- **페이지별 fetch**: 10s 폴링이 전 API(8개)를 돌리지 않음. `TAB_APIS` 맵으로 **활성 탭 + surface** 만
  `Promise.allSettled`. 탭 전환 시 해당 탭 경로만 즉시 갱신. 비활성 탭 데이터는 캐시 유지.
  - brief/watch/cands → `/api/surface`
  - returns → surface + `/api/shadow_perf`
  - live → surface + `/api/alerts`
  - review → surface + shadow_perf + `/api/observation_history`
  - diag → surface + `/api/shadow` + `/api/improvement`
  - usStock → surface + `/api/us/scan` + `/api/us/shadow_perf`
- **상단 상태 바**: 별도 sticky `risk-banner` + `stockPill` 제거 → header 내 `#statusStrip` 한 줄
  (SHADOW/LIVE · env · 러너 · kill · 스캔 age · fetch 노트). sticky 층 2단(header+nav)으로 정리.

## D3 — 카드/표 polish · template_id · 2단 라벨 (2026-07-15)

- **후보 top 표**: rank/점수만이 아니라 `scan→entry` 2단 뱃지 · style · sector LEAD/LAG ·
  `scenario_template_id`(T01~T12). surface_export `top`/`items` 화이트리스트 확장(구 스냅샷은 items 조인
  폴백).
- **시나리오 큐 표**: `scenario_template_id` 컬럼 + 2단 라벨 뱃지(scan blue / entry green / tmpl purple).
  재스캔 전 큐는 template `—` 정직 표시(ST6 stamp 후 채워짐).
- **전략 카드 칩**: entry_strategy·style·sector 뱃지 노출.
- **차트/다크**: Chart.js `defaults` 다크 토큰 동기 + CSS `:root` 팔레트 정비(전면 라이브러리 교체는
  후속 슬라이스 — 캔들은 이미 Lightweight Charts).
