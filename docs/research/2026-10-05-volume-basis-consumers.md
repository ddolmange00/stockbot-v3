# 거래량·거래대금 소비자 대조표 = 수정 목록 (2026-10-05, stockbot-v3-8f)

> 대표님 지시(2026-10-05): "거래량이 왜 다르게 집계되는지 원인 파악·해결 · 다른 곳에서도 이런지 파악" · "애프터마켓 분봉도 따로 저장하고 다 반영해".
> 원인(데이터 측) = `docs/research/2026-10-05-volume-basis.md`(lead 73): ① US KIS 장중 거래량(WS·REST·분봉 이력) = 거래소 체결만, FINRA 장외 약 40% 없음 — KIS 일봉은 통합 ② 우리 US 정규장 필터가 16:00:00 종가 동시호가 분봉을 버림 ③ KR 일봉(krx_openapi)은 09-14 부터 KRX 애프터마켓(16:00~20:00) 포함, 분봉은 09:00~15:30 만 ④ WS = REST = 분봉 이력(분 단위 일치), NXT 는 어디에도 합치지 않음.
> 이 문서 = 소비 측. 방법: 읽기 전용 코드 감사 4개(러너·커널/분석·데스크·Python 작업)를 합치고, 핵심 줄과 ADV 단위 결함은 8f 가 코드와 lake 실측으로 직접 확인. 코드 변경 없음. 기준 = 본선 HEAD(감사 시점 05182e2a~18b07d32). 가동 배포본 = `release-bundle-31dcbb64`(KR 하한 재교정 3498cc5a·2a478fe4 미포함).

**표기** — ★ = US 거래소 체결만 장중 분자 ÷ 통합 일봉 분모(또는 통합 일봉에서 나온 상수). **써야 할 기준**: 정규장만(시각별 장중 페이스) / 하루 전체(애프터마켓 포함 — 일봉 거래량·거래대금과 맞추는 비교) / 통합(장외 포함, US 일봉 기준). 경로 약어: `C/` = `rust/stock-host/src/composition/`, `SH/` = `rust/stock-host/src/surface_http/`, `UI/` = `ui/desk/src/lib/`.

## 1. 러너 결정 경로(가동) — 수정 우선

| # | 파일:줄 | 소비자 | 분자 원천·기준 | 분모 원천·기준 | 같은 기준? | 써야 할 기준 | 영향 |
|---|---|---|---|---|---|---|---|
| 1 ★ | `C/derive.rs:1037-1080` (분모 `volume_baseline` `:1510-1535`, 평균 `:1527`; 테이프 선택 `:600-609`·`:950-958`) | US `tick_rvol`·`rvol_band` 생산(SESSION.ACTIVITY) — #2·#4·#5·#16·#18 이 이 값을 씀 | KIS WS `HDFSCNT0` 체결 1초봉 합(`rust/stock-provider/src/kis/frame.rs:134`, `aggregate.rs:355-356·386-387`): 거래소 체결만, 정규장 `[09:30,16:00)`(`rust/stock-stream/src/pipeline.rs:229-236` RegularOnly, `rust/stock-data/src/intraday.rs:280-283`) | lake D1 직전 20세션 평균(원시 레인, 분할 미조정, `source_id` 필터 없음 `rust/stock-lake/src/d1_session.rs:21-48`): `kis_overseas_dailyprice` 통합 + 이관 yfinance·kis_us_daily | 아니오 | 정규장만 — 분모를 분자와 같은 원천의 정규장 20세션(분봉 이력, 거래소 체결만)으로. 16:00 동시호가는 분자 누산기와 같은 규칙 | ×0.49(p10 0.38·p90 0.68). 가동: US 레인 = S1(`rust/stock-host/src/deploy.rs:27-29`), HEALTHY 라 게이트 통과(`C/truth.rs:912-919`) |
| 2 ★ | `strategies/packages/S04_SWING_BREAKOUT/1.0.0/strategy.toml:137-138` · `1.3.0/strategy.toml:175-176` (바인딩 `rust/stock-strategy/src/registry/inputs.rs:176-200`, 밴드 `rust/stock-data/src/intraday.rs:73-76·601-611`) | S04 US `can_arm`(rvol_band CONFIRMED·SOFT_ZONE)·`can_trigger`(tick_rvol ≥ 2.0) | #1 | #1 | 아니오(상속) | 정규장만 — #1 수정으로 해결, 임계 수치는 그대로 | 통합 기준으로 발화 ≈4.1배·SOFT ≈2.4배 페이스가 필요 → US 진입 억제 |
| 3 ★ | `C/derive.rs:1049-1052·1071·1075` (하한 `:268-274`·`:330-335`) | US X-1 `session_turnover ≥ turnover_floor` | WS 체결 가격×수량 누적(`rust/stock-provider/src/aggregate.rs:990`): 거래소 체결만, 정규장 | 고정 $10M = 레거시 20일 평균 **일봉** 달러거래대금 컷(통합 일봉 기준, `:268-273` 주석) | 아니오 | 정규장만 — 하한을 거래소 체결·정규장 누적 기준으로 다시 정의 | 통합 기준 약 $20M 를 요구하는 셈 → US 진입 억제 |
| 4 ★ | `C/manage.rs:6340-6344` (임계 `:5836`·`:1655`, V2 `:1738` ← `rust/stock-strategy/src/policy_params.rs:1622`) | ① 선제손절 tick_rvol ≥ 1.5 | #1 | #1 | 아니오(상속) | 정규장만(#1) | 통합 기준 ≈3.1배 필요 → US 선제손절 덜 발동. `C/manage.rs:3442-3444` 가 DEGRADED 도 받아 품질로 안 걸러짐 |
| 5 ★ | `C/manage.rs:5931-5936` → `rust/stock-position/src/policies/forecast.rs:325-335` (0.5·2.0 = `:161-163`) | 청산 예측 거래량 축(③.42·⑥·⑥.5), 결정 근거 `forecast_score`(`C/manage.rs:7696`) | #1 | #1 | 아니오(상속) | 정규장만(#1) | US 평범한 날이 '거래량 고갈'로 읽혀 매도 쪽으로 기움 |
| 6 | `C/derive.rs:1068` (분자 `rust/stock-data/src/intraday.rs:280-283`, 테이프 `rust/stock-stream/src/tape.rs:985`·`:693-703` 구분 J) | KR `tick_rvol`·`rvol_band` → S04 KR 진입·관리 | KIS REST 분봉 `FHKST03010200`(J = KRX 만): 연속매매 09:00~15:19(15:30 종가 단일가 제외), NXT 없음 | lake D1 20세션 평균 = `krx_openapi` ACC_TRDVOL(`python/stockbot_io/providers/kr/krx_daily.py:68`) = KRX 하루 전체(종가 단일가 + 09-14 부터 애프터마켓) + 일부 이관 KIS | 아니오 | 정규장만 — 분모를 KRX 정규장 분봉 합으로(애프터마켓 제외), 15:30 단일가는 분자·분모 같은 규칙 | 낮게 치우침: 애프터마켓 2.5~4% + 종가 단일가 몫(미측정) |
| 7 | `C/derive.rs:1071` (배포 31dcbb64: 고정 50억 `:264`·`:326` / 본선 HEAD: `:628-660` ← `C/liquidity_floor.rs:177-193` ← `C/runner.rs:4202-4265`) | KR X-1 `session_turnover ≥ turnover_floor` | 분봉 `acml_tr_pbmn` 차분 누적(`rust/stock-stream/src/tape.rs:693-703`), J, 연속매매만 | 배포 = 고정 50억 / HEAD = 공식 하루 거래대금 코호트 0.6513 분위(애프터마켓 포함, 09-14 전후 혼재, turnover 없는 이관 행 제외 `rust/stock-strategy/src/universe.rs:134-141`) | 아니오(장중 누적 vs 하루 전체 = 레거시 설계 + 애프터마켓) | 정규장만(X-1 용). 유니버스용 하한(하루 전체)과 분리 | HEAD 하한은 09-14 뒤 표본 비중만큼 +2.5~4%(추정) |
| 8 | `rust/stock-data/src/quant/risk_sizer.rs:1110-1116` ← `C/forecast_inputs.rs:315-324` ← `C/runner.rs:4755-4768` → `C/plan.rs:1874-1890·2006·2860-2863·3094-3097`, `C/manage.rs:7833-7836` | 참여율 1% ADV 상한(진입·추가매수·ACC 회차 사이징) | 주문 수량 | 20세션 ADV: 공식 turnover 있는 날 = `turnover as f64` = **가격 scale 원시값**(US scale 4 → ×10⁴), 없는 날 = close×volume(달러). `C/runner.rs:4763-4766` 에서 ×10^scale 을 한 번 더 | **단위 결함**(기준 문제와 별개) | 통화 단위로 — `C/derive_grade.rs:233` 처럼 `turnover / scale_factor(price_scale)`. 기준은 통합·하루 전체 공식 거래대금(§6, 아래 결정 1) | **US 1% 상한 사실상 무효**(창 전부가 공식일이면 ×10⁴). 8f 실측: lake AAPL·MSFT `turnover_raw ÷ (close×volume)` = 10,022~10,057, KR 005930 = 0.997~1.007. 골든은 scale 0 만(`rust/stock-data/tests/golden_risk_sizer.rs:898-1000`). 배포본 같은 코드 |
| 9 | (#8 같은 함수) | KR ADV | krx_openapi 공식(09-14 부터 애프터마켓 포함) + 이관 행 close×volume 혼합 → `AdvBasis::Mixed` | — | 대체로 | 하루 전체 | 수 % 이내 |
| 10 | `rust/stock-data/src/structure/breakout.rs:444-463` ← `C/derive.rs:1182`(원장) / 등급 조정 뷰 / `rust/stock-analysis/src/scan_setups.rs:328` | momentum_52w 거래량비 ≥ 2.0(발견·등급·연구) | 당일 D1 | 직전 20 D1(같은 레인) | 예 | KR 하루 전체·US 통합(현행) | 미미(KR 09-14 경계, 원장 레인은 분할 미조정) |
| 11 | `C/derive_grade.rs:239-258` → `rust/stock-strategy/src/candidate_grade.rs:800-805` · `rust/stock-data/src/screen/confluence.rs:168` | 완료 일봉 RVOL → 등급 RVOL 축·EVENT_DRIVEN | D1 | D1 20일 평균(조정 뷰) | 예 | 하루 전체·통합 | 미미. 이름이 tick_rvol 과 같은 'RVOL' — 표기 구분 필요 |
| 12 | `C/derive_grade.rs:231-236` → `:301-319`·`:856-889` | KR RS 풀·테마 하한 ≥ 50억 | D1 공식, 없으면 close×volume | 상수 | 혼합 | 하루 전체 | 경계 종목만 |
| 13 | `C/derive_grade.rs:507-517` | US 유동성 패널 20일 close×volume ≥ $10M | D1 통합 근사 | 상수 | 예 | 통합 | 없음(공식 tamt 미사용) |
| 14 | `rust/stock-host/src/execution/market_feed.rs:741-782`·`:343-346` → `rust/stock-execution/src/fill_model/realistic.rs:205` | Shadow 체결: 충격 qty/V, 지정가 소진량 | 주문 수량 / S1 거래량 ÷ 4 | V = D1 20일 평균(통합) | 예(서로 나누지 않음) | 충격 = 통합, 소진량 = 거래소 체결 | 없음 |
| 15 | `C/manage.rs:5937-5943` | 청산 예측 VWAP = session_turnover ÷ session_volume | 같은 테이프 | 같은 테이프 | 예 | 정규장만 | 없음 |

미배선(배선하면 장중 분자 → ★ 후보): `rust/stock-strategy/src/universe.rs:272-298` · `wait_better.rs:20·233-255` · `rust/stock-data/src/quant/limit_reaper.rs:301-315` · THESIS `rvol_collapse`(S04 `strategy.toml:134`, 평가기 없음).

## 2. 데스크(표시)

데스크는 RVOL·거래량 이동평균을 직접 계산하지 않는다(`SH/live.rs:456·490` 은 공급자 값 그대로, UI 는 원값 막대). ★ 표시는 러너 값을 보여 주는 곳이라 고칠 곳은 #1·#3·#5.

| # | 파일:줄 | 소비자(화면·값) | 값(분자) 원천·기준 | 분모 | 같은 기준? | 써야 할 기준 | 영향 |
|---|---|---|---|---|---|---|---|
| 16 ★ | `SH/symbol_plan.rs:1107-1116`·`:1817`·`:3004`, `UI/glossary.ts:2052-2053` | 종목 계획 카드 "거래량 배수 구간 확인·중간이면 무장", "발화 틱 거래량 배수 2.0 이상" | 러너 session_volume(#1·#6) | #1·#6 | 아니오 | 정규장만(#1·#6) + 값·기준 표기 | 값이 화면에 없어 치우침이 안 보임(결정 링크에 tick_rvol·session_turnover 미각인 `SH/runtime/evidence.rs:160-164`) |
| 17 ★ | `SH/symbol_plan.rs:726-731` | "장중 누적 거래대금 1000만 달러 이상" | #3 | #3 | 아니오 | 정규장만(#3) | 하한 통과가 약 2배 어려움 |
| 18 ★ | `SH/runtime/evidence.rs:109` → `UI/glossary.ts:880` '예측 점수' | 보유 결정 근거 forecast_score | #5 | #5 | 아니오(상속) | #1 | US 거래량 축 낮게 |
| 19 | `SH/symbol_plan.rs:726-728` | KR "장중 누적 거래대금 50억원 이상" 문장 | 고정 50억(`C/derive.rs:264`) | HEAD 러너 문턱 = 세션별 재교정(`C/liquidity_floor.rs`, 2026-09 = 28.07억) | 아니오(HEAD 기준 값 자체가 다름) | 러너가 그 세션에 쓴 turnover_floor·basis 를 그대로 표시 | HEAD 배포 시 화면 50억 vs 실제 약 28억 |
| 20 | `rust/stock-stream/src/live/session.rs:135-139` ← `SH/analysis/chart.rs:2043·2068-2070` (SESSION_RULE `:1976-1979`) | 차트 분봉 세션 음영·장외 숨김 | US 16:00:00 봉(종가 동시호가)을 AFTER 로 분류 | — | 아니오 | 정규장(16:00 동시호가 포함), 문구 "거래소 체결만" | 미장 분봉 정규장 거래량에서 약 8% 빠지고 하루 최대 체결 봉이 장후로 보임 |
| 21 | `SH/analysis/chart.rs:1919-1965`(5분 합 `:1937`)·`:2017-2061`·`:2064-2106`(`:2135`), `UI/pages/analysis/liveChart.ts:69-96`, `CandleChart.svelte:321·334·769·787·801` | 미장 분봉 거래량 막대·판독줄 | lake kis_overseas_minute + 수집기 캐시 = 거래소 체결만, 16:00 봉 없음 | — | (일봉과 맞대면 아니오) | 정규장(동시호가 포함) + "거래소 체결만" 표기 | 막대 합 ≈ 일봉의 0.49, 판독줄엔 이유 없이 "품질 이상"만(`CandleChart.svelte:788`) |
| 22 | `SH/analysis/chart.rs:1297-1367`(호출 `:1268`, 분봉 `:2141→:2171`), `CandleChart.svelte:401`, `ChartPanel.svelte:314` | 차트 매물대 | 일봉 120봉 / 분봉 120봉(ext=1 장외 포함) | — | 일봉 예·분봉 아니오 | 일봉 = 하루 전체·통합 / 분봉 = 정규장 한 원천 | 미장 분봉 매물대 POC 이동 가능, 국장 ext=1 은 J·UN 혼재 |
| 23 | `UI/pages/analysis/liveChart.ts:61` (서버 `SH/live.rs:469-492`·`:490`, 수집기 `live/fetch.rs:413`) | 일봉 차트 '형성 중' 봉 거래량(US) | 값 없음 → 0 으로 그림(`formingVolumeUnknown` 플래그는 있음) | — | 없는 값을 0 으로(AGENTS §3) | 값이 없으면 막대를 그리지 않음 | 미장 장중 오늘 막대가 0 |
| 24 | `SH/live.rs:469-492`(`:472`), `live/fetch.rs:371-384`(`:380`) | 일봉 차트 '형성 중' 봉(KR) | acml_vol, J 정규장 누적 | (옆 확정 일봉 = krx_openapi 애프터마켓 포함) | 범위만 다름 | 형성 봉에 '정규장 누적' 표기 | 확정 일봉보다 2.5~4% 작음 |
| 25 | `rust/stock-stream/src/live/session.rs:6·8`(KR 장전·장후 = UN), `SH/analysis/chart.rs:2064-2070` | 국장 분봉 ext=1 장전·장후 막대 | UN = KRX 장후 + NXT | (일봉 = KRX 만, NXT 없음) | 아니오 | 애프터마켓 = KRX(J) 별도 세션, NXT 는 따로 표기 | 정규장 J + 장후 UN 합 > 일봉(NXT 만큼) |
| 26 | `SH/analysis/chart.rs:2350-2518`(`:2513`·`:2514`) | 일·주·월봉 거래량·거래대금 | lake 일봉(날짜별 최고 revision `:2435-2442`) | — | 예 | 하루 전체·통합 | 국장 09-14 부터 2.5~4% 계단 |
| 27 | `UI/…/SummaryPanel.svelte:130-131`, `OverviewTab.svelte:218-219`, `ChartTab.svelte:73` vs `SH/analysis/chart.rs:1297` | '거래 집중 가격(POC)' vs 차트 '매물대' | 종목분석 생산자 일봉 VAP(`build_company_analysis.py:130-145`, KR = KIS 일봉 기록) | lake 일봉 120봉 | 원천·창이 다름 | 같은 원천·같은 창 | 한 화면에 다른 매물대 값 둘 |

같은 기준이라 문제 없음: `SH/scenario.rs:955-976` "거래량 N배"(D1÷D1) · `SH/candidate_detail.rs:538` rvol(10-03 동결본) · 결정 근거 `adv_cap_qty`(#8 결함을 그대로 보여 줌) · 수급 공매도 비중(같은 행) · FINRA 장외 공매도(장외÷장외) · 공포탐욕 폭·풋콜.

## 3. Python 작업(생산 포함)

Python 예약 경로의 ★ = 0건(lake US M1 을 읽는 Python 소비자 없음).

| # | 파일:줄 | 생산/소비(예약작업) | 내용 | 써야 할 기준 | 영향 |
|---|---|---|---|---|---|
| 28 | `python/stockbot_io/providers/kis_minute.py:279`(상수 `:77-78`) | 생산 US M1(Ingest M1 US) | `093000 <= hms < 160000` → 확장장·16:00:00 동시호가 봉 버림, 조기폐장 분기 없음(13:00 마감일은 시간외 봉이 정규장으로) | 정규장 + 16:00:00 포함, 마감 = 달력 값(`scripts/ops/backfill_minute_bars.py:218-225`), "거래소 체결만" 표지 | 16:00 ≈8% 누락 — 데이터 작업자 진행 중 |
| 29 | `rust/stock-stream/src/tape.rs:1076-1079`(`regular_hours` `:398-405`) | 수집기 US REST 분봉 꼬리 | #28 과 같은 필터 | #28 과 같은 규칙 | 같음 |
| 30 | `kis_minute.py:68·180·185`(앵커 15:30) · `:183`(J) · `:69·:203` | 생산 KR M1(Ingest M1 KR) | 애프터마켓 미요청, NXT 없음 | 정규장(현행) + 애프터마켓 별도 세션(작업자 진행) | 분봉 합/일봉 0.96~0.975 |
| 31 | `python/stockbot_io/providers/kr/krx_daily.py:56·68-69·228-257` | 생산 KR D1 krx_openapi | ACC_TRDVOL·ACC_TRDVAL(09-14 부터 애프터마켓 포함) | 하루 전체 + "09-14 정의 변경" 표지 | 같은 날 분봉 합보다 2.6~4.2% 큼 |
| 32 | `scripts/run_core_screen.py:182` → `stockbot/strategies/ranking/core_screen.py:337-352` | 소비 KR core 유동성 표시(Ref core_screen KR) | close×volume 근사 중앙값(공식 ACC_TRDVAL 이 lake 에 있는데도) | 하루 전체 = 공식 ACC_TRDVAL(`kr_lake_daily.py:28-29` 가 제공) | 표시 전용, 쉬운 수정 |
| 33 | `stockbot/markets/us/analysis/produce_us_company_analysis.py:454-523` · `:539-544` | 소비 US 장중 차트(직접 조회) / '정규장 종가' | evol = 거래소 체결만(확장장·16:00 포함, 표기 없음) / `093000<=t<160000` → 16:00 봉 제외 | 차트: "거래소 체결만" 표기·확장장 분리 / 종가: 16:00:00 봉 포함 | '정규장 종가'가 실제로 15:59 봉 종가(가격 문제) |
| 34 | `stockbot/analysis/horizon_scoring.py:330-360·379-384` | 소비 장중 유동성·rvol 축(Ref analysis_scores) | 지금 비활성(context 없이 호출) | 정규장만 | ★ 잠재(US 장중 값을 배선하면 해당) |

## 4. 한 시계열 안에서 원천·정의가 섞이는 곳

- **KR D1**: `krx_openapi`(공식 turnover) + 이관 `kis_daily@membership…`·`krx_kis_fallback_daily_history`(수정주가, turnover 없음). 세션마다 한 원천, 읽기(`rust/stock-lake/src/d1_session.rs:21-48`)는 `source_id` 필터 없음. `krx_openapi` 자체가 09-14 부터 애프터마켓 포함 → 20세션 기준선은 10월 중순까지, 60세션 하한 표본은 12월쯤까지 두 정의가 섞임(추정).
- **US D1**: `kis_overseas_dailyprice`(원가·통합·turnover) + `kis_us_daily_history`·`yfinance_adjusted_history`(이관·조정) + `tiingo_eod` — 종목마다 이음매(`scripts/ops/backfill_us_daily.py:374-376·628-631`).
- **품질 표지 엇갈림**: 같은 US 체결인데 WS S1 = HEALTHY, REST·이력 분봉 = DEGRADED(`rust/stock-stream/src/tape.rs:47-52·706-721`, `kis_minute.py:26-28·292-293`) → ★ 경로가 품질 게이트를 통과하고, 분모를 이력 분봉으로 바꾸면 DEGRADED 가 번지는 함정. 데스크 `UI/pages/analysis/liveChart.ts:33` 이 서버 품질 규칙(`SH/analysis/chart.rs:2094-2100`)을 복제.
- **NXT**: 일봉·분봉·S1 어디에도 합치지 않음(`rust/stock-stream/src/pipeline.rs:78-86`) — 데스크 ext=1 UN 막대만 예외(#25).

## 5. 수정 순서(제안)

1. #1 분모(`C/derive.rs:1510-1535`)를 분자와 같은 원천·정규장으로 → #2·#4·#5·#16·#18 이 함께 풀림. 16:00 동시호가·KR 15:30 단일가는 분자 누산기(`rust/stock-data/src/intraday.rs:280-283`)와 같은 규칙. 분모를 이력 분봉으로 바꿀 땐 품질 표지(위 4절)를 먼저 한 규칙으로.
2. #3 US X-1 하한(`C/derive.rs:274·330-335`) 재정의.
3. #8 ADV 단위(`risk_sizer.rs:1111-1113`, `scale_factor` 로 나눔) + scale 4 골든.
4. #6·#7 KR 분모·하한을 정규장으로, 유니버스 하한과 X-1 하한 분리.
5. 데스크 #20(16:00 = 정규장) · #21·#22 기준 표기 · #23(없는 거래량 0 → 미표시) · #19(러너가 쓴 문턱 표시).
6. Python #28~#31(작업자 진행) · #32·#33.

## 6. 정본 결정이 필요한 것

1. **ADV(§6 참여율 1%)를 통합 기준으로 둘지 거래소 체결 기준으로 둘지** — KIS 경유 주문이 장외 약 40% 에 닿는지는 확인되지 않았다.
2. **레거시 임계(1.5·1.2·2.0, X-1)의 원래 기준** — KIS 누적 acml_vol(동시호가 포함 여부 미상)로 정해진 것으로 보인다(`rust/stock-data/src/intraday.rs:18-20·459-462`, 추정). 분자를 같은 기준으로 다시 맞추면 임계를 그대로 둘지 결정.

## 7. 확인하지 못한 것

- KR 15:30 종가 단일가가 하루 거래량에서 차지하는 몫(KR 치우침 크기).
- 실제 Shadow 결정에 미친 건수 — 결정 링크에 SESSION.ACTIVITY 값이 남지 않아(`SH/runtime/evidence.rs:160-164`) 테이프를 다시 계산해야 한다.
- 이관 KIS 일봉의 구분코드·애프터마켓 포함, yfinance·tiingo·KIS `tvol` 의 연장시간 포함 여부, 배포 러너가 지금 31dcbb64 인지(런타임 미확인), 레거시 Python 데스크 9101.
- 감사자 4명은 저장소·git 을 바꾸지 않았다. 각자 git 이 무시하는 에이전트 메모리(`.claude/agent-memory-local/researcher/`)에 메모를 남겼다.
