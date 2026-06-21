# 자료조사 — discovery/providers (← scanner/datasources, rename)

> Stage 2. 외부 API provider/adapter 20모듈을 engine/discovery/providers로 이동(폴더 rename datasources→providers, D7).

## 1. 대상 (20 모듈)

전부 **외부 API fetch + parse/adapter**(scanner-side·trade-inert·I/O 배관):
- **KIS**: kis_quote_feed·kis_intraday_provider·kis_order_book_provider·kis_broker_provider·kis_credit_provider·
  kis_frgnmem_provider·kis_fundamentals·kis_stock_status_provider
- **KRX**(pykrx/MDC): krx_universe·krx_ohlcv·krx_bar_provider·krx_breadth_provider·krx_factor_provider·
  krx_rs_provider·krx_sector·krx_investor_flow·krx_short_interest·krx_session
- **기타**: naver_news·dart_client

## 2. 의존 구조 (사전 측정)

- 외부 의존 대부분 **engine.shared**(이동완료): logging(10)·kis.client(7)·kis.auth(7)·market_data.kis_minute_records(6)·
  daily_bar(4)·time_utils·env_loader.
- 내부 cross-ref(5): krx_ohlcv·krx_universe를 형제 provider가 import → 같은 패키지 동시 이동으로 자동 보존.
- 과도기 ref: v3_discord.scanner.scan_profile(2) — scan_profile은 12/orchestration 미이동 → 일시 유지.
- **참조 충격 = 41 파일**(`v3_discord.scanner.datasources` → `engine.discovery.providers`).
- ✅ 이 이동이 gates/universe_filter의 과도기 ref(`scanner.datasources.krx_universe`)를 해소.

## 3. 알고리즘 검토 (정직한 범위 선언)

- 20모듈 = **순수 I/O 배관**(API fetch·응답 parse·도메인 어댑터). 점수 가중·임계 **없음**(측정-게이트 대상 0).
- 보완 후보 = parser의 None/빈응답/숫자 결손 처리(div-by-zero·KeyError). 단 이들은 다수 prior 하드닝 흔적
  (honest-None·fail-open). **20 I/O 파일 전수 심층 재작성은 1유닛 범위 초과** → 이동 무결성 우선 + **Codex 적대
  배치 스캔**으로 잠재 parser 결함(None/div0/lookahead)을 횡단 적출(발견 시 보완+회귀테스트).
- 데이터-fetch 계열이라 forward 측정-게이트 보완항 없음(점수 산출 아님).

## 4. 이동 방식

- `git mv scanner/datasources engine/discovery/providers`(history 보존·20파일 일괄) + import 재배선 41참조.
- rename(datasources→providers)이라 import 토큰 `v3_discord.scanner.datasources` → `engine.discovery.providers`.
- 잔여 `scanner.datasources` 0 검증 → pytest 4324 회귀 0.
