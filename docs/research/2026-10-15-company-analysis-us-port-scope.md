# company_analysis US 생산자 → Rust: 범위 표 (8f, 2026-10-15, 리드 6e 결정용)

정민님 지시(10-13 "파이썬 섞여서 메모리 잡아먹는 거 안 나오게 러스트로 최대한 변환해") · 인벤토리 §2 #1·#2.
모두 읽기 전용 실측(운영 lake·로그·표본), 실행·키 사용 없음.

## 0. 지금까지 (같은 릴리스, 미빌드)

| 커밋 | 내용 |
|---|---|
| dbd31bf77 | US 1.1 GB 피크 = 갱신 계획이 현재 문서 전문 564 MB 를 Python 으로 받던 것 → `deep::states` 버킷 단위 |
| 496e0f9ef | `fund_holdings` = Rust N-PORT lake(`nport_contributions.v1`) — 옛 수동 색인은 2026q2(08-13)에 멈춰 있었음 |
| 5bf78d43a | 같은 유형 4곳(`deep::index`·`run_retention`·`refill_company_technicals`·`run_core_screen_deep`) 버킷 단위 |

생산자 자체는 100 분석 46분(분석당 ≈28 s, 네트워크 대기 위주) · WS 200–380 MB. **이관의 이득은 Python 제거·메모리이지 시간이 아니다.**

## 1. 문서 구성 (운영 lake US 현재 문서 1,086건, 평균 352 KB 압축 JSON)

| 최상위 키 | 평균 | 비중 | 원천(지금, Python) |
|---|---|---|---|
| `us_research` | 144 KB | 41 % | 구성요소 7: segment_facts 85 KB · fund_holdings 20 · equity_supply 15 · fails_to_deliver 14 · capital_quality 8.5 · sector_official 1.0 · earnings_history 0.4 |
| `disclosures` | 82 KB | 23 % | SEC submissions + filing documents |
| `financial_periods` | 76 KB | 22 % | SEC companyfacts(989) · Finnhub 재무(73) |
| `governance` | 14 KB | 4 % | SEC 13D/G·Form 4 |
| `institutional_ownership` | 12 KB | 3.4 % | SEC 13F bulk(수동 SQLite 색인) |
| `evidence` | 9 KB | 2.6 % | 영수증 |
| 나머지 18 키 | 각 ≤ 3.5 KB | 7 % | news(Finnhub) · business_facts(10-K Item 1·Finnhub) · technicals·derived·valuation·piotroski(일봉 계산) · market_snapshot(KIS) · consensus·upcoming_earnings(Finnhub) · short_interest·short_flow(FINRA) · identity(NASDAQ) |

## 2. 결함: 수동 SEC 벌크 캐시 셋이 멈춤(예약 작업 없음)

| 캐시 | 마지막 생성 | 크기 | 쓰는 곳 | 상태 |
|---|---|---|---|---|
| `observe/sec_nport` | 2026q2, 08-13 | 3.0 GB | `fund_holdings` | **고침 496e0f9ef**(디렉터리 삭제는 설치 목록) |
| `observe/sec_13f` | 01mar2026–31may2026, 08-13 | 1.6 GB | `institutional_ownership`(문서) → 데스크 MarketFlowBlock · 리포트 `institutional_holders` 표 | **멈춤** — 6–8월 데이터셋(9월 공개) 미반영 → A: Rust `stock-filings sec-13f` · `sec_13f_filings.v1`/`sec_13f_holdings.v1` |
| `observe/sec_ftd` | `cnsfails202608b`, 09-16 손 실행(정정: 08-13 고정 아님 — `current.json` 09-27) | 1.1 GB | `us_research.fails_to_deliver` · 13F CUSIP 연결 | **뒤처짐** — 예약 작업 없음, 202609a/b 미반영 → A: Rust `stock-filings sec-ftd` · `sec_ftd_balances.v1` |

셋 다 `scripts/ingest_sec_*.py` 수동 실행으로만 만들어졌다. 13F·FTD 는 N-PORT 와 같은 처치가 맞다: Rust 생산자 → lake 데이터셋(PIT) → 읽기 바인딩, 예약 작업, 옛 색인 삭제.

## 3. 구획별 표 — Rust 에 같은 사실이 있나 · 누가 읽나 · 할 일

읽는 곳: **D** = 데스크 개요(`surface_http/analysis/overview.rs` + `instrument.ts`), **R** = 리포트 `Sources`(`report/bundle`), **S** = `stock_analysis::read`(1단 위 겹침·점수), **P** = Python(analysis_scores·analysis_universe·semantic 등).

| 구획 | Rust 데이터셋(있음/없음) | 읽는 곳 | 이관 때 할 일 |
|---|---|---|---|
| financial_periods · capital_quality · equity_supply | 있음: `sec_facts.v1` + `statements.v1`(stock-filings sec-facts, RPT-N1) | D R S P | Rust 조립(문서 계약 대응표) |
| segment_facts | 있음: `segments.v1`(RPT-N8) | D | Rust 조립 |
| business_facts | 있음: sec-10k 절단(RPT-N8) · Finnhub 프로필 없음 | D R S | 10-K 는 조립, Finnhub 프로필 = 새 Rust 수집 |
| governance | 있음: `ownership.v1`(Form 4·13D/G, RPT-N5) | D R S | Rust 조립 |
| fund_holdings | 있음: `nport_contributions.v1` | D | Rust 조립(이미 리더 있음) |
| institutional_ownership | **없음** — 13F 수동 색인(멈춤) | D R | **새 Rust 13F 생산자**(N-PORT 와 같은 모양) |
| fails_to_deliver | **없음** — FTD 수동 색인(멈춤) | D | **새 Rust FTD 생산자**(작음) |
| disclosures | 부분: `sec_fetch_receipts`·filing_documents | D R S P | SEC submissions 목록 Rust 수집 + 조립 |
| consensus · upcoming_earnings · earnings_history | 부분: `consensus.v1`(finnhub-earnings) | D R S P | 추천 추세 = 새 Rust 수집 |
| news | 없음(Finnhub company news) | D R P | 새 Rust 수집 |
| short_interest · short_flow | 없음(FINRA) | D R | 새 Rust 수집 |
| sector_official | 없음(공식 API) | D | 새 Rust 수집 |
| price_bars · market_snapshot · technicals · derived · valuation · piotroski | 있음: lake D1 + `stock_analysis::compute`·`piotroski`·`valuation_inputs` | D R S | Rust 계산(이미 있는 커널) |
| intraday 1m·5m·15m 차트 계열(ChartSeriesStore) | 데스크 차트는 lake 분봉 + 수집기 캐시를 직접 읽음 | (차트 저장소) | 필요 여부 확인 후 버림 또는 lake 분봉으로 |
| identity | 있음: 심볼 마스터·참조 | D R S | Rust 조립 |

문서 자체(`company_analysis.v1`)는 D·R·S·P 가 모두 읽는 중심 계약이라 **구획을 빼는 이관은 없다** — 같은 문서를 Rust 가 만든다(Python 계약 `stockbot/shared/contracts/company_analysis.py` 와 대응표·골든 대조).

## 4. 선택지 (리드 결정)

| 안 | 내용 | 크기 |
|---|---|---|
| **A. 데이터 먼저** | 13F·FTD Rust 생산자 + lake 데이터셋 + 읽기 바인딩(Python 생산자가 그대로 씀), 예약 작업, 옛 색인 2.7 GB 삭제(설치 목록) | 중(N-PORT 경험 재사용, 각 1–2 단위) |
| **B. 전부 이관** | A + 새 Rust 수집 6종(Finnhub 뉴스·추천·프로필, FINRA 두 종, 공식 섹터, SEC submissions 목록) + `stock-analysis company-us` 조립기(문서 계약 대응표·골든) + analysis_requests·company_analysis 작업의 Python 제거 | 대(여러 날) — KR 생산자도 같은 길이 남음 |
| C. A 다음 B 를 구획 순으로 | A → 이미 Rust 데이터가 있는 구획부터 조립기(재무·부문·지배구조·N-PORT·계산 구획 ≈ 문서 바이트의 65 %) → 남은 수집 6종 | B 와 같음, 순서만 |

8f 권고: **C** — A 는 지금 틀린 데이터(멈춘 13F·FTD)를 고치는 일이라 먼저, 그다음 조립기는 이미 Rust 원천이 있는 구획부터(문서 바이트의 대부분), 새 수집은 마지막.

## 5. 결정과 진행 (리드 6e 2026-10-15)

**C 순서, B 최종 형태, 이 릴리스.** A(13F·FTD) → 계약 대응표 → `stock-analysis company-us` 조립기(Rust 원천 있는 구획부터)
→ 새 수집 6종(84: Finnhub 뉴스·추천·프로필, FINRA 공매도 잔고·RegSHO / 8f: SEC submissions 목록·공식 섹터) → analysis_requests ·
company_analysis 작업의 Python 제거. KR 생산자가 뒤따른다.

A (8f, 미빌드):
- 13F 규칙은 Python `build_institutional_ownership` 그대로(제출일 다음 UTC 일 PIT, 정정 재생, 48일 대기, 두 분기 모두 제출한
  운용사만 비교) + 하나 추가(리드 승인): 분기는 lake 의 데이터셋 창이 그 분기의 **제출 기한 전체(분기말+1~45일)를 덮을 때만** 센다
  — 늦은 제출·정정만 담긴 뒤 창이 "직전 분기" 가 되지 않게. 그렇게 빠진 분기는 `withheld_periods` 로 문서·리포트 근거에 적는다.
- FTD 는 반월 파일 단위 PIT(`Last-Modified`, 없으면 수신 시각) — 옛 색인의 "세대 생성 시각이 컷오프 뒤면 전부 거부" 규칙 대체.
- 설치 목록: 첫 실행이 읽는 쪽 없음을 보인 뒤 `data/observe/sec_13f`(1.6 GB) · `data/observe/sec_ftd`(1.1 GB) 삭제.
