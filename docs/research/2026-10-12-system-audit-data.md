# 2026-10-12 전체 시스템 점검 — 데이터 (af, 읽기 전용)

리드 46(=97) 지시(정민님 '전체 시스템 점검·검수')의 데이터 몫이다. 세 갈래(적재 완전성 · PIT · 원천)를 병렬로 봤고, 점검 중 생긴 급한 항목 셋(분봉 exit 4 · 애프터마켓 · DEGRADED 레인)을 먼저 처리했다. lake · 원장은 바꾸지 않았다(고친 것은 코드 브랜치와 리드의 1회성 작업뿐).

- **표기**: [확인] = af 가 직접 대조 · [측정] = 점검 에이전트가 읽기 전용으로 잰 값(파일 · 줄 근거 포함, af 가 일부 재확인) · [미확인] = 보지 않음.
- 시각은 KST. 작업 로그 파일명은 UTC 날짜다(`data/state/logs/<job>/<UTC 날짜>.log`).

## 0. 결론 (먼저)

| # | 항목 | 판정 | 처리 |
|---|---|---|---|
| 1 | 오늘 KR 분봉 | lake 반영됨(598,112 + 연장 141,961). exit 4 = 5 종목 incomplete(보드 없는 저녁이라 정지·무거래 판정 불가) | 10-13 09:35 재적재 1회성(46), af 가 09:4x 확인 |
| 2 | DEGRADED 일봉 때문에 발견 안 되던 레인 | 가격 의심 아님 — 이관 시계열의 파일 단위 결손 표지 + 거래대금 없음 | SB-32 코드(브랜치), 러너 기준 KR 179 → 0 · US 61 → 0 |
| 3 | 애프터마켓(KRX 16:00~20:00) 전에 읽는 KR 작업 | 18:10 시장 투자자 · 18:40 종목 투자자 · 19:40 업종 수급이 잠정값을 확정처럼 저장 | 시각 탐침 1회성(46), 10-13 22:00 뒤 옮기는 안 확정 |
| 4 | PIT '미확정 값이 굳는' 경로 | 8 곳(주문·판단 직결 0, 러너 입력 후보 1 = DART 일 목록 — 확인 필요) | 고칠 안 §3 |
| 5 | 이르게 찍힌 available_at | 0 (모든 features set 에서 available_at < ts 0 행) | — |
| 6 | 원천 한도 | 하루 한도에 가까운 원천 없음. KIS 토큰 발급 1 | — |

## 1. 급한 항목

### 1-1. Ingest M1 KR exit 4 (20:05~20:28) [확인]

- 로그 `data/state/logs/backfill_minute/KR-2026-10-12.log` done 줄: calls 7,553 · rows 598,112(degraded 149 · dropped 5) · bars_ext 141,961 · left [] · empty 0 · token_issued false. `bars market=KR/tf=M1/date=2026-10-12` 세대 1→54, `bars_ext` 1→53 모두 committed.
- exit 4 는 `incomplete` 5 뿐: 210120 · 418620 · 473050 · 005030 · 472230(2,654 중). 스크립트 머리말 `scripts/ops/backfill_minute_bars.py:54-65` — 저녁 실행에는 그날 KR 일봉 보드가 없어(다음 날 08:15 적재, 로그 '일봉 보드가 있는 세션 0/1') 정지·무거래를 `structural_no_trade` 로 거르지 못한다.
- [측정] 같은 꼴이 09-27 뒤 매일 저녁(10-09 휴일 제외) 반복된다. 10-07 · 10-08 도 incomplete 2 · 5. 005030 · 472230 은 같은 저녁 kr_trdvol 에서도 '날짜 칸 없음'으로 실패했다(정지·무거래 시사, 미확인).
- Shadow 시작(16:19~16:31 step b·c)과 무관하다: 분봉은 수집기가 아니라 KIS REST(FHKST03010230)이고 실행은 20:05.
- 처리: 46 이 `STOCK OneOff 46 minute KR refill 20261013`(10-13 09:35, 08:15 보드 뒤)을 등록했다. 이어 하기 = lake 라 5 종목만 부른다. af 가 결과(structural_no_trade 인지, 진짜 결손인지)를 확인하고 작업을 해제한다.
- 고칠 안: 저녁 실행의 exit 4 가 매일 '경보'가 되지 않게, 보드 없는 날의 incomplete 를 '판정 보류'로 따로 세고 종료코드 0, 다음 날 아침 재확인 단계를 정기 작업으로 둔다(지금은 1회성으로 대신함).

### 1-2. company_analysis KR 0x41306 (16:10) [확인]

- 실행은 17:02:51 done exit=0(succeeded 100 · failed 0), `C:\stock\logs\data-job-exits.log` 도 exit=0. 작업 제한 PT50M 을 넘겨(52.8 분) 스케줄러가 17:00 에 '종료'로 찍었다. deploy step b·c 와 무관하다.
- [측정] 실행 시간이 늘고 있다: 38m45s(12:10) · 46m45s(10-11 밤) · 52m51s.
- 처리: 46 이 KR·US 제한을 PT75M 으로 늘렸다.

### 1-3. DEGRADED 일봉 레인 (02 발견 a299a93a) [확인]

- 뜻: `rust/stock-migrate/src/bars.rs:739-745` 가 legacy 시계열 파일 하나에 품질 하나를 준다 — `gap_count == 0` 일 때만 HEALTHY, `gap_count > 0`(빠진 세션 — `stockbot/market_data/bar_integrity.py:214-251`) 또는 null 이면 그 파일의 모든 봉이 DEGRADED. 봉 값(OHLCV)에 대한 의심이 아니다.
- lake(D1 2025-06~2026-10, DEGRADED 행): KR 52,168 행 · 179 종목 — krx_kis_fallback_daily_history 25,403 · krx_daily_history 22,146 · kis_daily@membership=20260904_daily_history 4,312 · kis_daily_history 307(모두 turnover null). US 102,352 · 534 — yfinance_adjusted_history 84,936(러너 경로는 F2 로 이미 HEALTHY) · kis_us_daily_history 15,533 · tiingo_eod 1,883.
- 다시 받기(a)는 보류: `scripts/ops/backfill_krx_board.py:35` 가 '그 세션에 행이 있는 종목은 원천 무관 건드리지 않음'이라 replace 모드 + KR 이관 원천 merge 예외(C0 처럼)가 필요하고, 매매 입력 의미 변경(수정주가 → 원가 + 원장)이다. 호출은 ≈ 620(KRX 보드 310 거래일 × 2 시장).
- (b) 구현 = **SB-32**(브랜치 `wk/af-sb31` 2a1f4164 골든 먼저 · d366af18 코드, 컴파일 대기): `stock_data::volume_basis::TURNOVER_ABSENT_DAILY` 에 이관 차트 시계열 다섯(KR 넷 + US kis_us_daily_history, membership 날짜는 `*` 패턴)을 사유 `SERIES_GAP_LABEL` 로 더했다. 가격·거래량 사실 HEALTHY, 거래대금 기반은 계속 모름.
- 풀리는 레인(러너 사실 품질 — 레인마다 마지막 310 세션, 최고 revision, 거래량 0 세션 제외): **KR 179 → 0 · US 61 → 0**(배포 instruments 기준 US 42 → 0). 02 의 US 498 은 lake 원 품질 기준이다(5b · d8 에 보정 전달).
- 같이 풀리는 사실: discovery 의 `healthy_fact` = BREAKOUT(`rust/stock-host/src/composition/discovery.rs:492`) · SETUPS(:562) · ATR(:1042) — derive 골든으로 고정.

### 1-4. 애프터마켓 전에 읽는 KR 작업 [측정, 일부 확인]

KRX 애프터마켓(16:00~20:00)이 대상이다. NXT 는 어느 값에도 들어가지 않는다.

| 작업 | 시각 | 원천 · 저장 | 애프터 포함 | 근거 |
|---|---|---|---|---|
| investor_flow KR close | 18:10 | FHPTJ04040000 → `data/observe/investor_flow/KR_market.json`(통째 교체, 이력 없음) | **예** — 18:10 개인 합계 1,699,678 대 18:40 종목 합 1,716,246(백만원). settle 150 분 가정이 틀림 | `scripts/ops/data_jobs/investor_flow.py:14,63-64,205-218` |
| investor_flows KR | 18:40 | FHPTJ04160001 → lake `investor_flows` (다른 값 = revision) | **예**, 18:40 에는 아직 없음 — 10-07 · 10-08 이 다음 날 2,477/2,658 · 2,474/2,654 종목 정정(매수 수량 증가 중앙 +3.7 %), 정정 뒤 합계 = krx_openapi 일봉 거래량 100 % | `scripts/ops/ingest_investor_flows.py:68-69,154-181` |
| sector_flow KR | 19:40 · 22:10 | 호출 없음, 그 시각 investor_flows 를 합침 → `data/observe/sector_flow_snapshot_KR.json` | 잠정값을 이어받고, 대상 날짜가 매일 넘어가 다시 계산되지 않음 | `run_eod_sector_flow.py:163,189-191,205-209` |
| market_context kis_obs | 19:20 | FHPPG04600001 · FHKST649100C0 · FHKST03030100 → features `scope=MARKET` | 미상(다음 날 바뀌는 것은 KOSDAQ 프로그램 칸뿐, 부호 반전 = 정정에 가까움). '첫 값 유지'라 어느 쪽이든 잠정값이 굳음 | `python/stockbot_io/providers/kis_observe.py:24,132,356` |

- 시각 탐침: 46 이 `STOCK OneOff 46 investor_flows timing probe 20261012`(10-12 22:30, 10-13 20:05 · 20:35 · 21:05 · 22:00, `--dry-run --max-symbols 200`)를 등록했다. `data/state/logs/ingest_investor_flows/KR-<날짜>.log` 의 `dry_run=True` 줄이 '정정 revision' 이면 도착, '재관측'뿐이면 아직이다.
- 옮기는 안(탐침 뒤 확정): 20:35 까지 들어오면 investor_flows 21:05 · investor_flow close 20:35(둘 다 `--settle-minutes 300`). 내려가는 소비자: ACC inputs KR 19:30 → ~21:45(`ingest_acc_inputs.py:198`), sector_flow → ~21:45(재시도 ~22:40). company_analysis KR 은 다음 날 읽어 자동으로 고쳐짐. 밤사이에만 들어오면 옮겨도 얻는 게 없고(다음 날 revision 이 답) '잠정' 표지와 소비자가 문제다.
- kis_obs '첫 값 유지'는 코드 결함 — af 가 다음 릴리스용으로 고친다(정정 revision 으로 다시 받기 + 잠정 표지).
- 비교 스크립트: `C:\t\af-audit\afterhours\`(flows_rev.py · diff_json.py 등).

## 2. 오늘 적재 완전성 [측정]

| 데이터 | 기대 | 실제 | 비고 |
|---|---|---|---|
| KR D1 10-12 | 다음 날 08:15 적재(설계) | 없음 | 최신 10-08 2,655 행 HEALTHY. 18:30 KR 일봉 실행은 없다(`kr-morning-chain.cmd`) |
| US D1 10-09 | 유니버스 2,549 | 2,545 | 빠진 4 = BLFS · PSKY · QRVO · WBD(KIS 거래소 미해결) |
| KR M1 10-12 | 2,654 | 2,649(381 분, 무거래 분 생략) | §1-1 |
| KR 연장 분봉 10-12 | — | 141,961 / 2,393 종목(15:32~19:59) | DEGRADED 1,124(16:00~16:04 몰림) |
| US M1 10-09 | 2,549 | 2,545(+비유니버스), 994,450 행 | 연장 146,886 |
| daily_values | 채움 전용(일 시계열 아님) | 기대 행 없음 | `backfill_kr_values.py` 머리말 |
| features 오늘 | — | kr_status 13,835(2,767) · kr_est 20,721 · kr_pgm_stk 37,996 · kr_trdvol 5,420 · kr_ssts 54,280 · kr_slb 594 | available_at < ts 0 |

- 이상:
  - KR 유니버스 2,854 대 10-08 일봉 2,654 — NO_TRADE 표지 79 · 설명 없음 121, 그중 107 은 08-01 뒤 일봉 0(상장폐지 추정, 미확인).
  - US 10-09 manifest(gen 212)의 NO_TRADE 표지 174 개가 HEALTHY 거래량>0 봉과 공존(10-10 20:29~20:36 backfill_us_daily 추정). 러너 유니버스 0.
  - `scrin_short` 의 short_cover · short_surge 100 % MISSING(5,514) · `kr_slb_rank` 네 특성 100 % MISSING(233) · `scrin_flow` 93 % DEGRADED(flows_age_days value null) · `kr_loan` 오늘 0 행(마지막 10-09) · kr_trdvol 34+ 종목 '날짜 칸 없음' · `scrin_*` 가 08:15 · 09:20 두 번 써짐.
  - US M1 exit 4 도 매일 반복: 미해결 거래소 4 종목이 unsupported 로 남아 종료코드를 4 로 만든다(10-10 은 EGW00201 9 건도).
- [미확인] 5 종목 정지 여부(10-13 보드 뒤) · 107 개 상장폐지 여부 · kr_loan · scrin_flow 원인 · quotes · corporate_actions · fundamentals · S1.

## 3. PIT — '미확정 값이 굳는' 경로 [측정]

지수 캐시(4e98e2a4 · 3f1b113a)와 같은 꼴. 위험한 순.

1. **market_context 스냅샷 지문이 값을 안 본다** — `stockbot/markets/kr/market_context/market_context_builder.py:519-529`(지문 = 마지막 봉 날짜 · 개수 · 흐름 날짜 · 행 수 · provenance). 정정된 지수 봉·흐름이 들어와도 `return cached`(:528-529) — 4e98e2a4 의 revision 이 데스크 시장 맥락에 반영되지 않는다. 데스크 표시. 안: 봉·흐름 값의 해시를 지문에 넣는다.
2. **US SPY 기준 캐시** — `stockbot/markets/us/us_index_history.py:100-105`, 16:00 ET 커서(`us_session.py:39,103`)라 최신 봉이 애프터 잠정값일 수 있다(`scripts/ops/ingest_daily.py:25-30`). 다음 세션 상단 보충(:129)이 덮는다. 종목분석 베타·잔차변동성.
3. **public_figure_digest KR 반응** — `stockbot/analysis/public_figure_digest.py:820-907`, 15:30 커서 + Yahoo 지연, `final=True` 로 재조회 중단(:930-937). 데스크 레이더.
4. **러너 NAV 점** — `rust/stock-host/src/composition/nav_history.rs:97-140`(`runner.rs:4130-4160` 이 세션 끝 첫 표시에 기록), `durable/valuation.rs:105-140` 이 한 번만 쓴다. KR 종가 동시호가 소비 전·US 애프터 호가일 수 있다. P2 곡선 표시.
5. **kis_observe 18:30 settle + 첫 값 유지** — §1-4.
6. **kis_symbol_observe 18:30 settle** — `kis_symbol_observe.py:30,86,375`(kr_pgm_stk · kr_trdvol · kr_ssts). 20:30 · 20:50 일정이 지켜 주지만 18:30~20:00 수동 실행이면 영구히 굳는다. kr_ssts 는 `scrin_short` 입력(`rust/stock-analysis/src/screen_inputs.rs:13,736`).
7. **KR breadth 첫 값 유지** — `stockbot/markets/kr/market_context/kr_breadth_daily.py:139-142`(US 는 재계산). 데스크.
8. **DART 일 목록 캐시** — `python/stockbot_io/jobs/ingest_ownership.py:62-84`(19:00 을 그날 마감으로 봄) + `providers/kr/dart_index.py:3-5,107,136`(한 번 캐시, 다시 안 읽음). 그날 접수인데 늦게 공개된 공시가 영구히 빠질 수 있다. **러너 입력**(HIDDEN_GEM.GRADE · §7-2 논지 무효 공시 목록, `acc_inputs.rs`) — 발생 여부 확인이 먼저다.
- 낮음: KR 장중 분봉 캐시(`produce_kr_company_analysis.py:181-185,299-319`, 15:30 봉 있으면 완료로 봄).
- 반대 방향(이르게 찍힘): 찾지 못함. [미확인] 연구·백테스트가 KR 지수 캐시의 D 봉을 15:30 에 안다고 읽는지, 러너 lake 판독 전수.

## 4. 원천별 오류 · 재시도 · 한도 [측정]

| 원천 | 오늘 호출 | 오류 | 한도 · 여유 |
|---|---|---|---|
| KIS REST(시세 키) | 기록된 것 ≈ 18.9k(M1 KR 7,553 · investor_flows 2,654 · kr_status 2,767 · kr_est 2,719 · kr_pgm_stk 2,719 · KSD 456 · VI 78 · kis_obs 5) + 기록 없는 작업 | EGW00201 1(kr_est 20:18, M1 KR · kr_flow 와 같은 키 겹침) · kr_trdvol 형식 실패 41~62 · VI 쪽당 30 잘림 4 일 · KSD 주총 반복 쪽 ~170 창 잘림 · 재시도 0 | 초당 20/키 |
| KIS WebSocket | 구독 40 | 13:39 끊김 1 · rate_limited 10 · LIMIT_EXCEEDED KR 117 · **US 1,144**(러너 16:39~20:10) | 40 구독 = 상한 |
| KIS 토큰 | 발급 1(09:10) | — | — |
| KRX OPEN API | 추정 ≤ 3,300(지수 캐시 수정 전 553 회 × 최대 6) | 0 | 10,000/일 |
| DART · SEC | 203 · 736(+기록 없는 runner_inputs) | 0 | 여유 큼 |
| Tiingo | EOD 60(02:34~04:06) | 0 | 월 고유 315/500(키 하나 가정) |
| Alpha Vantage | 20 | 내부 예산 소진 20/20, 10 종목 이월 | 25/일 |
| FINRA | 1 | HTTP 403(09-30 파일 목록만, 미게시) → shint 커밋 없음 | — |
| CNN · ECOS | 22 · 2 | '첫 값 유지'로 새 값 88 · 금리 정정 3 계열 버림 | — |

- 예약 작업 실패 넷: M1 KR(§1-1) · company_analysis KR(§1-2) · M1 US 10-10(EGW00201 9 + unsupported 4) · ACC inputs US 10-10 0x8007042B(작업은 정상 종료, `py-module.cmd` 가 Python 종료코드를 남기지 않아 원인 불명 — `plan/DAT.md` 에 기록된 증상).
- 운영: KR 장중 러너 없음(수집기 08:00~16:19 DEMAND_STALE, 10-04 수요 파일) — Shadow 는 16:3x 시작. 13:13:52~13:15:37 재부팅으로 시세 ~2 분 공백, 13:18~13:21 프레임 6 거부(부팅 뒤 시계 늦음). 지수 캐시는 마지막 호출만 남겨 KRX 일 합계를 못 잰다.
- [미확인] CBOE · FRED · yfinance · 16:37 전 러너 로그 · 2a OneOff exit 0x9(21:48).

## 5. 고칠 안 요약

| 안 | 대상 | 몫 |
|---|---|---|
| SB-32 이관 시계열 결손 표지 | volume_basis | af — 브랜치, 컴파일 대기(SB-31 과 한 슬롯) |
| kis_obs 첫 값 유지 → 정정 revision + 잠정 표지 | kis_observe · ingest_market_context | af — 다음 릴리스 |
| 애프터 의존 작업 옮기기 | 예약 작업 4 + 소비자 2 | 탐침 뒤 af 안 → 46 |
| market_context 지문에 값 해시 | market_context_builder.py | 데스크 담당 |
| DART 일 목록 재확인 창 | ingest_ownership · dart_index | 발생 실측 먼저 |
| 분봉 저녁 exit 4 = 판정 보류 + 아침 재확인 | backfill_minute_bars · 예약 | 46 결정 |
| US 미해결 거래소 4 종목 | kis 거래소 해석 · 유니버스 | 결정 필요 |
| py-module.cmd 가 종료코드 기록 | 래퍼 | 운영 |

측정 스크립트는 작업자 scratch(`scratchpad/audit-degraded/lanes.py` · `deg.py` · `sources.py`)와 `C:\t\af-audit\`(애프터 비교) 에 있다.
