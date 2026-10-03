# 오픈소스·무료 시장 데이터 조사 (2026-10-03)

대표님 지시(2026-10-03): LuxAlgo 오픈소스와 KR·US 전용 오픈소스·무료 원천을 조사해 계획에 반영한다. 원칙 = **수집·관측 먼저(매매 가중 0), 판단 반영은 검증 뒤**. 개인 계좌·비배포 데스크.

조사 방법: GitHub 메타(라이선스·별·push)는 2026-10-03 `gh api` 실측. 웹은 moli(DuckDuckGo; Google·Brave CAPTCHA). X(트위터)·Reddit 은 자격증명 부재로 직접 조사 못 함 — GitHub 별·생성일로 대체. "미확인"은 확인하지 못한 것이다.

계획 반영: `plan/DAT.md` DAT-24·25 · `plan/STR.md` STR-24~26 · `plan/MEA.md` MEA-16.

## 1. LuxAlgo

| 자원 | 라이선스 | 판단 |
|---|---|---|
| Library(luxalgo.com/library) — 개념 페이지·공식·지표 카탈로그·**Pine 원본 소스** | 지표 = CC BY-NC-SA 4.0. 본인 계좌 매매 = 비상업으로 명시(luxalgo.com/library/license) | **채택** — 존 엔진·시장구조 지표의 Rust 재구현 명세. 코드 복사 아님, 출처 표기 유지 |
| LuxAlgo MCP(`https://mcp.luxalgo.com/mcp`) | MIT | 2026-10-03 Claude Code local 설정에 연결(키 없음, 공개 Library 조회만). 비밀·계좌 정보 전송 금지 |
| edge-stats | MIT | **방법론 채택** — `P(outcome | conditions)` + N·Wilson 95% CI·최소표본(30 경고/10 미만 무추정)·전후반 안정성·연도별·최근 250 vs 전체. TS+DuckDB 코드는 쓰지 않고 Rust/Parquet 로 재구현(MEA-16) |
| market-trackers-data | CC0 | **채택 후보** — 18종 1차 출처 일별 덤프: Form 3/4/5, 13F, FINRA Reg SHO 공매도량, CFTC COT, Fed 발언, FDA, 임상, 정부계약·보조금, 로비, 의회 매매, 특허, 위키 조회수. 행마다 원문 링크 |
| whale-options | MIT | 참고 — 옵션 sweep/block 점수 공개. OPRA 체결 피드 필요(ThetaData·Massive·Tradier 등, Alpaca 무료 = indicative) → U13 유료 판단 때 |
| Vela(Apache-2.0) / PineTS·vela-pinets·pinets-cli(AGPL-3.0) | — | 표시·연구 한정. PineTS 는 `request.security` lookahead 를 TV 그대로 재현 → 판단 경로 금지 |
| broker-sdk·trade-relay·trade-journal·prop-firm-sim | MIT | 제외 — 주문·측정 경로는 우리 계약 |

미래정보 함정: 피벗은 N봉 뒤 확정(`confirmed_at` 별도) · SMC MTF FVG 가 `lookahead_on` + `high[0]` → 제외 · Trendlines 기본 backpaint(끄는 모드만) · PyPI `smartmoneyconcepts`(MIT)는 중심 윈도우라 그대로 쓰면 누설.

## 2. KR

| 원천 | 축 | 내용 | 판단 |
|---|---|---|---|
| KIS 추가 엔드포인트 | ③⑦ | 종목투자의견(188)·증권사별 의견(189)·추정실적(`estimate_perform`)·종목별 대차 추이(135)·일별 공매도·프로그램매매 일별·신용잔고·옵션 전광판 | **채택 후보** — 기존 계약 원천. 과거 이력 깊이 미확인 → 매일 스냅샷 적재로 revision PIT 성립 |
| KRX Open API | ①④⑨ | 32 엔드포인트 일별(지수·주식·ETP·채권·선물/옵션, 옵션 `IMP_VOLT`·`ACC_OPNINT_QTY`). 키당 일 10,000, 대부분 2010-01-04~, 전일분 익영업일 08:00 갱신 → available_at. 투자자별·공매도 없음 | **채택 후보** — KR 옵션 IV·OI 유일 무료 1차. 서비스별 신청 필요 |
| OpenDART DS005 | ⑥ | 주요사항보고서 36종 구조화 필드 | **채택 후보** — STR-26 입력. 접수 시각(HH:MM) 공백은 DAT-11 |
| KOFIA 종합통계 | ③⑪ | 신용공여잔고·투자자예탁금·증시자금 | 채택 후보 — 시장 레버리지 |
| KSD 증권대차(data.go.kr 15001149) | ③ | 종목별 대차 | 채택 후보 — KIS 대차 교차검증(필드·이력 미확인) |
| 금융위 KRX 상장종목정보(data.go.kr 15094775) | ① | 종목 마스터 일 1회, 공공누리 4유형 | 마스터 교차검증 |
| marcap(GitHub FinanceData) | ①④ | 1995-05~ 일자별 전 종목(상폐 포함 추정) | 연구 백필 한정(라이선스 미표기) |
| FinanceDataReader·OpenDartReader·dart-fss(MIT) | — | 래퍼 | 참고 |
| pykrx | — | KRX 회원 로그인 자동화(2025-12-27 회원제) | 제외 — 약관 위험 |
| 네이버·FnGuide 컨센서스 크롤러, WICS 크롤, 테마주 매핑 | ⑦⑩ | — | 제외 — 약관 위험·공개 정본 없음. 테마는 DAT-18 자체 구축 |

## 3. US

| 원천 | 축 | 내용 | 판단 |
|---|---|---|---|
| SEC Financial Statement (and Notes) Data Sets | ⑤ | 2009-04~ 분기, accession 별 as-filed(정정 전 값 보존) | **채택 후보** — companyfacts PIT 보강(`accepted` 필드 미확인) |
| SEC N-PORT Data Sets | ③⑩ | 펀드·ETF 보유 분기 | 채택 후보 — 지연 ETF 구성·기관 보유 |
| SEC Form 4·13F | ③ | (market-trackers-data 로 대체 가능) | 채택 후보 |
| FINRA short interest(월 2회)·Reg SHO 일별 short volume | ③ | 장외 보고분만(거래소 전체 아님) | 채택 후보 |
| CFTC COT | ③⑪ | 주간 선물 포지션 | 채택 후보 |
| Cboe VIX 등 지수 히스토리·P/C 아카이브 CSV | ⑨⑪ | VIX 1990~ | 채택 후보(체인 지연 JSON 은 사전 승인 필요 → 제외) |
| Hoberg-Phillips TNIC/VTNIC | ⑩ | 10-K 텍스트 경쟁·수직 관계 1989~2023 연 단위 | 채택 후보(연 1회 지연) |
| Sampoq 10-K 공급망 그래프 | ⑩ | 고객·공급사 16,223행, CC BY 4.0, 행마다 filing | 채택 후보(AI 추출 — 정확도 미검증, 가중 낮춤) |
| Alpha Vantage `EARNINGS_ESTIMATES` | ⑦ | revision 이력 포함, 무료 일 25회 | 관심 종목 한정 후보(계정 = 대표님 승인) |
| DoltHub earnings/options | ⑦⑨ | eps_estimate 스냅샷 2017~ | 참고 — 원천·라이선스 미확인, 운영 금지 |
| edgartools(MIT) | ⑤⑥ | EDGAR·XBRL 파서 | Python 연구 측 후보 |
| defeatbeta·HF transcripts | ⑧ | Yahoo 유래·저작권 위험 | 연구 참고만 |
| ApeWisdom·StockTwits | ⑫ | 멘션 수 / 센티먼트 유료 | 참고·유료 |

## 4. 공통 도구

- 지표 기준값: TA-Lib(BSD) — Rust parity fixture 기준(MEA-12). talipp(MIT, 증분) — 라이브 parity 비교.
- Rust 지표 크레이트: kand(Apache-2.0, 2025~) 참고, ta-rs·yata 는 2024 이후 정체.
- PIT 설계 참고: qlib PITProvider. 이벤트 스터디 성숙 오픈소스 없음 → 자체.
- 2025~26 GitHub 화제작(TradingAgents·ai-hedge-fund·daily_stock_analysis·Kronos 등)은 같은 원천을 감싼 LLM 에이전트 → 새 데이터 없음, LLM 권한 경계상 제외.

## 5. 무료로는 불가(유료 판단 대상)

KR 컨센서스 revision 과거 이력·테마 정본·WICS/GICS·실시간 Level2 · US 추정치 정본(I/B/E/S·FactSet·Zacks)·옵션 체인/IV 이력(OptionMetrics·Cboe DataShop·ORATS)·OPRA 실시간 · 라이선스 정리된 transcripts · ETF 일별 보유 통합 · 공급망 정본(FactSet Revere·Bloomberg SPLC). openmarket.xyz 는 코인·CME·Polymarket 전용(무료 이력 7일) → 주식 해당 없음.

## 6. 미확인

KIS WebSocket 41건 공식 근거·API별 이력 깊이·187~189 원천/약관 · OpenDART 일 한도 · KRX Open API 옵션 이력 시작일·저장 허용 범위 · KSD 대차 필드 · SEC FSDS `accepted` · DoltHub 원천 · Sampoq 정확도 · Liquidity Sweeps·Fractal 지표 리페인트 여부.
