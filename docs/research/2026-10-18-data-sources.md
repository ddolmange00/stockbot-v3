# 신규 수집기 데이터 원천 사실 확인 (2026-10-18, 읽기 전용)

범위: 코드 = `C:\t\6e-int`(통합 헤드 6a14831de). 일정 = 이 PC 의 Windows 예약 작업(`Get-ScheduledTask`, 읽기만). 실가동 lake = `C:\Users\ddolm\orca\stockbot-v3\data\lake\canonical`(디렉터리 이름만 봄). KIS 1차 근거 = `koreainvestment/open-trading-api` main(`examples_llm/**`, `MCP/KIS Code Assistant MCP/data.csv` 334개 API 목록, 2026-10-18 GitHub API로 받음). 실호출은 하지 않았다(키 미사용). 비밀 파일은 열지 않았다(`stockctl.toml` 은 collector 인자만, 비밀 이름 칸 제외).

표기: **[확인]** = 1차 원천·코드에서 직접 봄, **[추론]** = 근거에서 끌어낸 판단, **미확인** = 확인 안 함.

모의/실전 키: 공식 예제는 모의 지원 TR 에만 `env_dv`(real/demo) 인자를 둔다. 아래에서 "env_dv 없음" = 공식 예제에 모의 경로가 없다는 뜻이다 **[추론 — KIS 정책 문서로 확인한 것 아님]**. 지수옵션 실시간 두 개만 설명문에 "실전계좌만 지원"이 명시돼 있다 **[확인]**. 우리는 실전 키(시세 전용)만 쓰므로 모의 미지원은 걸림돌이 아니다.

공통 KIS 한도: 앱키 합산 20콜/초(`rust/stock-stream/README.md:212`), 수집기 페이서 기본 8/초, `EGW00201` 시 30초 절반. 시세 TR 비용 = 0원(실전 계좌 키). 각 TR 의 "1회 응답 행 수 상한"은 아래 따로 적은 것 말고 미확인.

---

## 1. 시간대별 투자자 매매동향 (종목 단위 장중)

### 1-1. 저장소가 이미 받는 것

| 무엇 | TR | 코드 | 저장 | 일정(예약 작업) |
|---|---|---|---|---|
| 종목별 외인·기관 **추정 가집계**(장중) | `HHPTJ04160200` `/quotations/investor-trend-estimate`, 인자 `MKSC_SHRN_ISCD` | `scripts/ops/data_jobs/investor_flow.py:65-66, 226-257` | **JSON 파일** `data/observe/investor_flow/KR/<종목>.json`(`investor_flow.v1` `intraday_estimate`) — lake 아님 | `STOCK Ref investor_flow KR intraday` 09:40(독스트링 권장 09:40·11:30·13:30·14:40, `investor_flow.py:44`) |
| 종목별 투자자 **일별 확정**(15군) | `FHPTJ04160001` `/quotations/investor-trade-by-stock-daily` | `scripts/ops/ingest_investor_flows.py:68-69` | lake canonical `investor_flows`(월 파티션), 1콜=30행 | `STOCK Data investor_flows KR` 18:40 |
| 시장별 투자자 **일별** | `FHPTJ04040000` | `investor_flow.py:63-64` | JSON `observe/investor_flow/KR_market.json` | `STOCK Ref investor_flow KR close` 18:10 |
| 종목별 프로그램매매 **일별** | `FHPPG04650201` | `scripts/ops/data_jobs/symbol_features.py:13` | lake features `set=kr_pgm_stk` | `STOCK Data symbol_features kr_flow` 20:30 |
| 프로그램매매 종합(일별, 시장) | `FHPPG04600001` | `python/stockbot_io/providers/kis_observe.py:96` | features `kr_pgm_kospi_*` | `STOCK Data market_context KR kis_obs` 19:20 |

추정 가집계 응답 칸 **[확인]** (`chk_investor_trend_estimate.py`): `bsop_hour_gb`(입력구분) · `frgn_fake_ntby_qty` · `orgn_fake_ntby_qty` · `sum_fake_ntby_qty`. 입력 시각 외국인 09:30·11:20·13:20·14:30, 기관 10:00·11:20·13:20·14:30(`foreign_institution_total.py` 독스트링 + `investor_flow.py:24-26`) — 하루 4점, 확정치 아님.

문제점 **[확인]**: 추정 가집계는 종목마다 JSON 파일 하나에 덮어쓴다(`_merge_symbol`, `investor_flow.py:166-175`) → 장중 슬롯 이력이 남지 않고, 전역 원칙(열 지향 저장)과도 어긋난다.

### 1-2. KIS 에 있는 장중·시간대 TR (공식 예제 기준) — 저장소 미사용

| TR | 이름(공식) | 단위 | 시간축 | 주요 칸 | env_dv |
|---|---|---|---|---|---|
| `FHPTJ04030000` `/quotations/inquire-investor-time-by-market` | 시장별 투자자매매동향(시세) [v1_국내주식-074], HTS [0403] | **시장·업종**(`FID_INPUT_ISCD` 시장, `FID_INPUT_ISCD_2` 업종) | **시각 칸 없음 [확인: chk 칸 목록]**. 응답 행 수(누계 1행인지 여러 행인지)는 **미확인**. 시각이 찍힌 시계열은 폴링(수신 시각)으로 만들어야 함 | 외국인·개인·기관계·증권·투신·사모·은행·보험·종금·기금·기타단체·기타법인 × 매도/매수 거래량·대금·순매수 | 없음 |
| `FHKST644400C0` `/quotations/frgnmem-pchs-trend` | 종목별 외국계 순매수추이 [국내주식-164], HTS [0433] | **종목**(`FID_INPUT_ISCD`, `FID_INPUT_ISCD_2=99999`) | `bsop_hour` 행 → 장중 시계열 | `frgn_seln_vol` · `frgn_shnu_vol` · `glob_ntby_qty`(외국계 순매수) · `frgn_ntby_qty_icdc` | 없음 |
| `FHPST04320000` `/quotations/frgnmem-trade-trend` | 회원사 실시간 매매동향(틱) [국내주식-163] | 종목 또는 시장 × 회원사(`99999`=전체) | 틱(`bsop_hour`), `tr_cont` 연속조회 | `total_seln_qty` · `total_shnu_qty` · `cntg_vol` · `acml_ntby_qty` · `glob_ntby_qty` | 없음 |
| `FHPPG04650101` `/quotations/program-trade-by-stock` | 종목별 프로그램매매추이(체결) [v1_국내주식-044], HTS [0465] | 종목(`J`/`NX`/`UN`) | `bsop_hour` 행 | `whol_smtn_seln/shnu_vol`·`_tr_pbmn`·`whol_smtn_ntby_qty`·`_tr_pbmn` 등 (금액 = 원 — 문서에 단위 없음, 2026-10-25 저장 행 108,010개로 잼: 금액 ÷ 수량 ÷ 현재가 중앙값 0.999) | 없음 |
| `FHKST644100C0` | 외국계 매매종목 가집계 [국내주식-161] | 시장 순위(종목 목록) | 현재 | — | 없음 |
| `FHPTJ04400000` | 국내기관_외국인 매매종목가집계 [국내주식-037] | 시장 순위 | 가집계 입력 시각 4회 | 외국인·기관계·투신·은행·보험·종금·기금·기타 순매수 수량·대금 | 없음 |
| `FHPPG04600101` | 프로그램매매 종합현황(시간) [국내주식-114] | 시장(K/Q) | 시간 | 미확인 | 미확인 |
| `HHPPG046600C1` | 프로그램매매 투자자매매동향(당일) [국내주식-116] | 시장 | 당일 | 미확인 | 없음 |
| 웹소켓 `H0STPGM0`(KRX)·`H0NXPGM0`·`H0UNPGM0`(통합) | 실시간 프로그램매매 [실시간-048] | 종목 | 실시간 | `seln_cnqn`·`seln_tr_pbmn`·`shnu_cnqn`·`shnu_tr_pbmn`·`ntby_cnqn`·`ntby_tr_pbmn`·호가잔량 | 없음 |
| 웹소켓 `H0STMBC0`(KRX)·`H0NXMBC0`·`H0UNMBC0` | 실시간 회원사 [실시간-047] | 종목 | 실시간 | 매도·매수 상위 5 회원사(이름·번호·**외국계 여부**·수량·비중·증감) + `glob_total_seln/shnu_qty`·`glob_ntby_qty` | 없음 |
| `FHKST01010900` | 주식현재가 투자자 | 종목 일별 | **"당일 데이터는 장 종료 후 제공"** [확인, 카탈로그 설명] | — | 있음 |

결론:
- **종목 단위 "투자자 유형별(개인/외국인/기관) 시간대별" TR 은 KIS 공식 목록에 없다** **[확인 — 334개 카탈로그를 투자자|외국|기관|회원사|프로그램 으로 훑은 결과]**. 종목 장중에 쓸 수 있는 것은 (a) 추정 가집계 4점(이미 받음), (b) **외국계 회원사** 순매수 시계열(`FHKST644400C0`, `H0STMBC0`), (c) **프로그램** 순매수 시계열(`FHPPG04650101`, `H0STPGM0`) 뿐이다. 개인·기관 확정 분해는 장 마감 뒤 `FHPTJ04160001`(이미 받음).
- 시장 단위 시간대는 `FHPTJ04030000` 을 주기 폴링해 만든다(시각 칸이 없으므로 수신 시각이 관측 시각, 행 구성은 첫 실호출로 확인).
- 웹소켓 `H0STPGM0`/`H0STMBC0` 는 종목당 wire 1개씩 더 든다 → 현재 한도 40 wire(KR 체결+NXT+호가 = 3/종목, README:117-120)로는 HOT 13종목도 꽉 참 **[확인]**. REST 폴링(`FHPPG04650101`·`FHKST644400C0`)이 현실적 **[추론]**.
- 이력 깊이: 위 장중 TR 들은 당일분만 보이는 것으로 보인다(과거 일자 인자 없음) — **미확인**. 즉 지금부터 쌓아야 한다.

### 1-3. 미장
- 투자자 유형별 순매수: **공개 1차 원천 없음** — 저장소 판단 `investor_flow.py:37-39` (거래소·FINRA 미공표, 13F 는 분기 잔고). **[확인]** KIS `examples_llm/overseas_stock/` 디렉터리 목록(약 70개)에 투자자·회원사 TR 이 하나도 없다(`volume_power` `HHDFS76280000` 체결강도 순위, `volume_surge` `HHDFS76270000` 등은 순위일 뿐). `overseas_futureoption/investor_unpd_trend` 는 해외선물 미결제 추이(종목 주식 아님).
- 대신 이미 받는 것: FINRA Reg SHO 일별 공매도 거래량(`STOCK Ref short_volume US` 07:40, `investor_flow.py --market US`; `open_data us_regsho` Rust 단계는 코드에 있으나 예약 작업 목록에 없음), FINRA 공매도 잔고 `us_shint`(07:45).

---

## 2. 대량체결

### 2-1. 저장소 현재
- `trade_flow.v1`(`rust/stock-lake/src/schema.rs:494-515`, 작성기 `rust/stock-stream/src/flow.rs`): 종목·**초당 1행**, `buy_volume`·`sell_volume`·`other_volume`·`trades`(체결 수)·`cttr`(마지막 체결 체결강도)·`side_source`. **체결 1건 크기는 버린다** → 이 데이터셋으로는 대량체결을 찾을 수 없다(1초 합계·건수만 남음) **[확인]**. 대량체결 = 새 행 종류(체결 단위 또는 초당 최대 체결 칸 추가)가 필요 **[추론]**.
- 실가동 lake 에 `trade_flow` 디렉터리가 **없다**(2026-10-18 canonical 목록: bars, bars_ext, bars_rest, bars_rest_ext, break_verdicts, corporate_actions, daily_values, events, fundamentals, investor_flows, quotes, relations, symbol_master, vi_state, volume_profiles) **[확인]** → 설치된 수집기가 아직 쓰지 않는다(SB-64 af 10-13 코드가 배포 전이거나 꺼짐 — 어느 쪽인지 미확인).

### 2-2. KR 원천
- **`H0STCNT0` 실시간 체결(46칸)** **[확인]** `rust/stock-provider/src/kis/fields.rs:37-84`: `STCK_CNTG_HOUR`·`STCK_PRPR`·**`CNTG_VOL`(건별 체결량)**·`ACML_VOL`·`ACML_TR_PBMN`·`SELN_CNTG_CSNU`/`SHNU_CNTG_CSNU`(매도·매수 체결 건수 누계)·`CTTR`·`SELN_CNTG_SMTN`/`SHNU_CNTG_SMTN`·**`CCLD_DVSN`(체결 구분 = 매수/매도 주도)**·`ASKP1`/`BIDP1` 등. → 건별 금액 = `CNTG_VOL × STCK_PRPR` 로 대량체결을 **직접 만들 수 있다**. 단 웹소켓 구독 종목(HOT ≤ 20/13)만.
- `FHPST01060000` 주식현재가 당일시간대별체결 [v1_국내주식-023] **[확인]**: 칸 `stck_cntg_hour`·`stck_prpr`·`askp`·`bidp`·`tday_rltv`(체결강도)·`acml_vol`·**`cnqn`(체결량)** — REST 로 당일 체결 목록을 거슬러 받기(웹소켓 밖 종목·결손 보충). 칸 목록은 chk 매핑 기준이고 같은 키가 두 번 나와(output1·output2 합쳐짐) **output 별 구분·누락 칸 미확인**; 그 목록 안에는 매수/매도 구분 칸이 없음. 한 행이 체결 1건인지 시간대 묶음인지 미확인. env_dv 있음(모의 지원). 쪽 수·깊이 미확인.
- `FHKST190900C0` `/uapi/domestic-stock/v1/ranking/bulk-trans-num` 대량체결건수 상위 [국내주식-107] **[확인]**: **순위** TR. 인자 `FID_INPUT_PRICE_1`(건별금액 ~), `FID_VOL_CNT`(거래량 ~), `FID_INPUT_ISCD`(0000 전체·0001·1001·2001 K200·4001 KRX100), `FID_RANK_SORT_CLS_CODE`(0 매수상위·1 매도상위), `FID_INPUT_ISCD_2`(개별 종목 지정 가능), `J`/`NX`. 칸 `shnu_cntg_csnu`(매수 대량체결 건수)·`seln_cntg_csnu`·`ntby_cnqn`(순매수 체결량)·`acml_vol`. 당일 누계, 이력 없음 [추론]. env_dv 없음. 저장소 미사용.
- **`FHKST111900C0` `/quotations/tradprt-byamt` 체결금액별 매매비중 [국내주식-192]** **[확인]** — 질문에 가장 가까운 TR: 종목 하나의 **체결 금액 구간별**(`prpr_name` 가격명) 매도·매수 거래량·비율·건수(`seln_cnqn_smtn`·`shnu_cnqn_smtn`·`seln_cntg_csnu`·`shnu_cntg_csnu`·`whol_ntby_qty_rate`). 구간 경계값은 미확인(실호출 필요). 당일분. env_dv 없음. 저장소 미사용.

### 2-3. US 원천
- **`HDFSCNT0` 해외 실시간(지연)체결(25칸)** **[확인]** `fields.rs:166-170`: `SYMB ZDIV TYMD XYMD XHMS KYMD KHMS OPEN HIGH LOW LAST SIGN DIFF RATE PBID PASK VBID VASK` **`EVOL`(체결량)** `TVOL TAMT` **`BIVL ASVL`(매수·매도 체결량 누계)** `STRN`(체결강도) `MTYP`. 건별 방향 칸은 없고, 방향은 `BIVL/ASVL` 증분으로만 읽음(저장소 `[U]` 표기, `flow.rs:19-21`). 미국은 "실시간무료(0분지연)" — 단 "장중 당일 시가는 상이할 수 있으며 익일 정정" **[확인, 카탈로그 delayed_ccnl 설명]**. 대량체결 = `EVOL × LAST` 로 직접 산출 가능 [추론]. 이 피드가 통합 체결(SIP 전체)인지 미확인 — 저장소는 US 분 거래량이 통합 체결이 아니라고 보고 전 봉 DEGRADED(`README.md:182`).
- `HHDFS76200300` 해외주식 체결추이(REST) — 저장소가 `stockbot/markets/us/sources/kis_us_quote_feed.py:50-52` 에서 씀. 칸 미확인.
- US 대량체결 순위 TR: 공식 목록에 없음(`volume_surge` 거래량 급증, `trade_vol` 등 순위뿐) **[확인 — 디렉터리 이름 목록]**.

---

## 3. 호가 잔량 변화 저장

### 3-1. 지금 저장하는 것 **[확인]**
- 데이터셋 `quotes`, 판 `quotes.v3`(`schema.rs:462-492`): v1 열(최우선 호가 가격·잔량, `price_scale`, `quality`, 시각 4종, revision) + v2 `bid_depth`/`ask_depth`(상위 5단 잔량 합) + v3 `bid_ladder_price`·`bid_ladder_size`·`ask_ladder_price`·`ask_ladder_size`(`List<Int64>`, 최대 10단).
- 주기: **종목·초당 1행, 그 초에 마지막으로 받은 호가만**. 호가가 안 바뀐 초는 쓰지 않음. 초 안의 중간 호가는 버림(`README.md:124-133`).
- KR = `H0STASP0` 59칸(10단 가격·잔량, 총잔량, 시간외 총잔량, 예상체결 `ANTC_*`, 총잔량 증감 `TOTAL_*_ICDC`) — v3 는 10단 사다리만 담고 예상체결·총잔량 증감 칸은 담지 않음 [schema 열 목록 대조].
- US = `HDFSASP0` **1호가만 무료**("미국시세 실시간 1호가 무료 제공, 미국은 유료시세 제공 X" — 공식 `asking_price.py` 독스트링). 실제 선(wire)은 71칸이 와서 문서화된 앞 17칸만 읽고 나머지 54칸은 읽지도 이름 짓지도 않음(`fields.rs:215-234`). 54 = 9단 × 6칸이라 2–10단일 가능성 — **미확인 추론, 문서 근거 없음**. US 행은 깊이 열이 NULL.
- 웹소켓 범위: 40 wire 한도 → KR 호가 포함 13종목(README:117-120). 나머지는 REST `FHKST01010200`/`HHDFS76200100` 최우선 1행을 M15 경계 또는 진입 대기 중 10초마다(README:185-195).
- 실가동: 수집기 인자에 `--quotes` 켜짐(`C:\stock\deploy\stockctl.toml` [collector], `--market KR,US --quotes --rest-tape`) **[확인]**. 수집기 작업 `STOCK Collector standalone` Running.
- 디스크: `quotes/market=KR/tf=S1/date=…` 점유 10-08 22.8 MB · 10-12 24.0 MB · 10-13 147 MB · 10-14 782 MB · 10-15 32.5 MB — **세대(스냅샷) 파일 포함 디스크 점유이지 행 수가 아니다. 행 수·하루 순증 미측정**. (스냅샷 작성기는 커밋마다 누적 전체를 다시 씀, README:139-142.)

### 3-2. "초당 잔량 변화"에 대한 사실
- 지금 규칙으로 얻는 것 = 초 끝 10단 상태(KR HOT 13종목). 초 안 변화(취소·정정 흐름)는 남지 않는다.
- `H0STASP0` 자체가 총잔량 증감(`TOTAL_ASKP_RSQN_ICDC`·`TOTAL_BIDP_RSQN_ICDC`)을 준다 — 지금 v3 에 없다.
- 행 수 상한 추정 [추론]: 정규장 6.5시간 = 23,400초 × 13종목 ≈ 30만 행/일(KR). 행당 비압축 ≈ 15칸 + 40정수 ≈ 0.4–0.5 KB → 비압축 ≈ 130 MB/일, Parquet 압축 뒤 몇 십 MB 수준 — **실측 아님**. 위 10-15 32.5 MB(세대 포함)와 같은 자릿수.
- 권고(사실만): 이미 Parquet 열 지향(stock-lake 세대 커밋)이다. 증분 저장을 하려면 (a) 초 끝 상태 유지 + `*_ICDC`·예상체결 칸 추가(v4), 또는 (b) 호가 이벤트 단위 원장 — 둘 다 스냅샷 세대 재작성 비용(10-14 782 MB 사례)을 먼저 재야 한다. 결정은 측정 뒤.

---

## 4. 테마 바스켓

### 4-1. US
- **N-PORT 이미 수집** **[확인]**: Rust `rust/stock-filings/src/sec_nport.rs` → `relations.v1 source=sec_nport`(펀드→보유 종목 간선, `relations source=sec_nport/period=<분기>`), 예약 작업 `STOCK Data open_data us_nport` 일 05:00(마지막 10-18 05:00). 저장 칸에 `series_id`·`series_name`·`net_assets`·보고일·제출일(`sec_nport.rs:469-514, 848-851`).
- **테마 표지 없음** **[확인]**: N-PORT 데이터셋에서 쓰는 분류 칸은 `series_name` 뿐. 테마 ETF 식별 = 이름 규칙(예: "Semiconductor", "Uranium", "Robotics") 또는 운용사(Global X·ARK 등) — 정확도 **미확인**. ETF 여부는 저장소가 종목 마스터의 `NOT_A_FUND` 판정으로 따로 처리(`docs/research/2026-10-15-nport-analysis-models.md:313`).
- 지연 **[확인]**: 공개 = 분기 셋째 달 보고분, 분기 끝 + 60일(문서 :254). SEC 2026-02-18 최종규칙(IC-35963)으로 월별 공개(30일 제출·60일 공개) 개정의 시행일을 2027-11-17(순자산 100억달러 이상)/2028-05-18 로 다시 연기, 같은 날 그 월별 공개를 되돌리는 개정안 제안(sec.gov/files/rules/final/2026/ic-35963.pdf, Vedder·AIMA 요약 — 검색 결과 발췌로 확인, 원문 미열람). → **당분간 최대 약 5개월 묵은 분기 자료**.
- 운용사 일별 보유 CSV(iShares·Global X·ARK 등): 파일이 매일 공개되는 것은 알려져 있으나 **약관 미확인**(Global X 미국 약관 URL `/terms-of-use/` 는 404, 유럽 법인 약관만 검색됨). 저장소 선례: SPDR 섹터 보유는 "약관 확인 전 기본 OFF"(`sector_etf_holdings.py:27-30`, `--enable-spdr`). → 같은 방식, **정민님 승인 대상(약관 확인)**.
- 유료 대안: Massive 파트너 "ETF Global" 데이터셋 **$99/월/데이터셋**(massive.com/pricing, 2026-10-18 열람) — ETF 분류·구성 포함 여부 세부 미확인. **정민님 승인 대상**.
- KIS `HHDFS76370000` 해외주식 업종별시세(`industry_theme`): 거래소 × **업종코드**(`icod`) 종목 목록·시세(이름은 theme 이지만 인자는 업종코드) — 테마 바스켓이 아니라 업종 [확인: 인자 목록]. 업종코드표 = 공식 `industry_price`(해외주식 업종별코드조회, tr_id 미확인). 저장소 `us_rank` 의 `us_ind`(업종 구성)가 비슷한 것을 이미 받음(`symbol_features.py:15`).

### 4-2. KR
- **KIS `FHKST121600C0` `/uapi/etfetn/v1/quotations/inquire-component-stock-price`** ETF 구성종목시세 [국내주식-073], HTS [0245] **[확인]**. 인자 `FID_COND_MRKT_DIV_CODE=J`·`FID_INPUT_ISCD=<ETF>`·`FID_COND_SCR_DIV_CODE=11216`. `output1` = 펀드(가격·NAV·순자산·CU·`etf_cnfg_issu_cnt`), `output2` = 구성 종목(`stck_shrn_iscd`·`hts_kor_isnm`·`etf_cnfg_issu_rlim` 비중%). 기준일 칸 없음 → 수신일이 as-of. env_dv 없음.
- 저장소 두 갈래:
  1. Python `scripts/ops/data_jobs/sector_etf_holdings.py --market KR` — `config/kr_sector_etfs.json` 의 TIGER 200 섹터 계열만 → `data/state/kr_sector_etf_holdings.json`(JSON). 예약 작업 `STOCK Ref sector_etf KR` 18:30 가동 중.
  2. **Rust `stock-filings kis-etf-holdings`**(`rust/stock-filings/src/kis_etf_holdings.rs:1-43`) — **전 KR ETF(≈1,000) 매일**, `kr_etf_holdings.v1`(analysis lake, `stock_analysis::kr_etf_holdings`), 상한 1,500콜. **예약 작업 목록에 없음** → 코드만 있고 미가동 **[확인 — 작업 116개 이름 대조]**.
- 테마 식별 KR: ETF 이름(예: "2차전지", "반도체", "AI")이 사실상 테마 표지 — 분류 표 없음, 이름 규칙 정확도 미확인.
- KRX: **KRX Open API 서비스 목록에 ETF 구성(PDF) 엔드포인트 없음** — ETF·ETN 일별매매정보만('10-01-04~, '14-11-17~) **[확인 openapi.krx.co.kr OPPINFO004, 2026-10-18]**. data.krx.co.kr 정보데이터시스템 화면의 ETF PDF 는 웹 화면(비공개 JSON 호출) — 화면 번호·약관 **미확인**. KIS 로 충분하므로 필요성 낮음 [추론].
- 실시간 `H0STNAV0` 국내 ETF NAV 추이(웹소켓) 존재 **[확인]** — 저장소 미사용.

---

## 5. 매크로 노출

### 5-1. 이미 받는 계열 **[확인]**

| 계열 | 원천 | 코드 | lake | 예약 작업 |
|---|---|---|---|---|
| KTB 3y·10y, 회사채 AA-·BBB- 3y | 한국은행 ECOS `817Y002`(항목 010200000·010210000·010300000·010320000), 키 `BOK_API_KEY` | `python/stockbot_io/providers/kr/ecos_rates.py:46-54` | features `MKT:KR` `kr_rate_ktb_3y/10y`·`kr_rate_corp_aa_3y/bbb_3y` | `market_context KR ecos` 07:50 |
| UST 10y 파 수익률 | US Treasury Daily Par Yield CSV(키 없음) | `rust/stock-filings/src/treasury.rs:1-41` | features `MKT:US` `us_rate_ust_10y` | 하위 명령 `stock-filings treasury-yields`(`rust/stock-filings/src/bin/stock-filings.rs:4,219`). treasury 이름 작업 없음, `C:\stock\bin\*.cmd|ps1`·`scripts/` 에 호출 없음, `company_analysis US`·`us_market_daily`·`macro_schedule` 작업 인자에도 없음 → **정기 실행 근거 못 찾음** |
| VIX·VIX1D·VIX9D·VIX3M·VIX6M·VVIX·SKEW·VXN·RVX·**OVX**(원유 변동성)·**GVZ**(금 변동성) + P/C 아카이브 | Cboe CDN CSV(키 없음) | `python/stockbot_io/providers/us/cboe_history.py:33-48` | features `cboe_*` | `open_data us_cboe` 화–토 07:50 |
| CFTC COT(legacy futures-only, **전 계약** — 원유·금·구리·국채·달러지수 선물 포지션 포함 [추론: 계약 필터 없음]) | publicreporting.cftc.gov `6dca-aqww`(키 없음) | `cftc_cot.py:30` | features `cot_<계약>_*` | `open_data us_cot` 토 08:20 |
| USD/KRW 일별 | KIS `FHKST03030100`(`X`, `FX@KRW`) | `kis_observe.py:15, 102-107` | features `kr_fx_*` | `market_context KR kis_obs` 19:20 — 코드 독스트링상 "기본 코드 실호출 전"(`kis_observe.py:18-19`) |
| 해외지수 DJI·COMP·SPX 일별 | KIS `FHKST03030100`(`N`) | 같은 곳 | features `us_idx_*` | `market_context US kis_obs` 화–토 08:10 — 같은 "실호출 전" 표기 |
| QQQ + SPDR 11 섹터 D1 | KIS 해외 일봉 | `scripts/ops/data_jobs/reference_etfs.py` | canonical bars D1 | `reference_etfs US` 07:30 |
| KR 업종지수 장중 스냅 | KIS 업종 | `stock-lake` `sector_index_snap.v1`(`schema.rs:214-216`) | `sector_index_snap` — 실가동 lake 에 디렉터리 없음 | 수집기 플래그(미확인) |
| VKOSPI·KOSPI·KOSDAQ, 국고채10년 ETF(148070) | KIS `FHPUP02100000`·`FHPUP02120000`·`FHKST01010100` | `kis_market_context.py:9-18, 52-56` | features | `market_context KR session/daily` |
| KOSPI200 옵션 P/C 거래량·OI·IV | KRX Open API `drv/opt_bydd_trd` | `krx_market_context.py:1-21, 57` | features `kr_opt_k200_*` | `STOCK Ingest D1 KR morning` → `C:\stock\bin\kr-morning-chain.cmd:44` 4단계 `market_context --phase krx` |
| 증시자금·신용(KOFIA) | KIS `FHKST649100C0`, data.go.kr KOFIA | `kis_observe.py:97`, `open_data kr_kofia` | features | 19:20 / 08:05 |
| CNN 공포·탐욕 | CNN | `market_context --phase cnn` | features | 매시 |
| FOMC 일정 | `fed_fomc_calendar.py` | — | — | `STOCK Data fomc_schedule` |

### 5-2. 없는 것과 무료 1차 원천
- **UST 2y**: 이미 받는 Treasury CSV 머리에 `"2 Yr"` 열이 있다 **[확인 — 2026 CSV 머리: `Date,"1 Mo","1.5 Month","2 Mo","3 Mo","4 Mo","6 Mo","1 Yr","2 Yr","3 Yr","5 Yr","7 Yr","10 Yr","20 Yr","30 Yr"`, 10-16 2 Yr 4.74]**. `treasury.rs` 에 열 하나 추가로 끝(가장 싼 추가). 곡선 전체(1M–30Y)도 같은 파일.
- **달러지수**: ICE DXY 는 라이선스 지수(무료 1차 미확인). 대체 = 연준 H.10 Nominal Broad Dollar Index, FRED `DTWEXBGS`(키 없는 CSV `fredgraph.csv?id=` 응답 확인, 최신 2026-10-09 121.60) — 주간 갱신·일별 값 **[확인]**.
- **원유**: FRED `DCOILWTICO`·`DCOILBRENTEU`(원 출처 EIA) 응답 확인(2026-10-14) **[확인]**. EIA API 직접은 미확인.
- **구리**: FRED `PCOPPUSDM`(IMF 월간) 응답 확인(최신 2026-07) — 일별 아님 **[확인]**. 일별 COMEX HG 는 KIS 해외선물인데 저장소 실측상 이 계정은 해외선물 시세가 빈 응답(유료 시세 신청 필요, `scripts/probe_kis_realtime_global.py:35-49`, GC·CL 포함) **[확인]** → **정민님 승인 대상(KIS 해외선물 CME 시세 신청, 가격 미확인)**.
- **금**: 무료 일별 1차 원천 **미확인**(LBMA 는 라이선스). GVZ(금 변동성)·COT 금 포지션은 이미 있음.
- **BTC**: FRED `CBBTCUSD`(Coinbase) 응답 확인(2026-10-16) **[확인]**. 거래소 공개 API(Coinbase·Upbit)는 미확인.
- **현재 일별 P/C**: Cboe CDN P/C CSV 는 2019-10-04 에서 끝난 아카이브(`cboe_history.py:5-7`). 현재값은 Cboe Daily Market Statistics HTML 페이지에 있음(Total 0.92 · Equity 0.65 · Index 1.05 등, 2026-10-18 열람) — 페이지 주석 "for the convenience of site visitors…", 재사용 약관 **미확인**.
- FRED 이용 조건: 계열별 저작권 표지가 다름(FRED 정책) — 상업·재배포 조건 미확인. 내부 연구·관측용 수집은 저장소 선례(SEC·CFTC 무키)와 같은 범주 [추론].

---

## 6. 옵션 체인 원천

### 6-1. KR (KOSPI200 옵션)
- 저장소: 일별 집계만(KRX Open API `drv/opt_bydd_trd` → P/C 거래량·OI·월물 IV 가중평균, `krx_market_context.py`). 체인(행사가별) 저장 없음 **[확인]**.
- **KIS `FHPIF05030100` `/uapi/domestic-futureoption/v1/quotations/display-board-callput`** 국내옵션전광판_콜풋 [국내선물-022], HTS [0503] **[확인]**: 인자 `FID_COND_MRKT_DIV_CODE=O`·`FID_COND_SCR_DIV_CODE=20503`·`FID_MRKT_CLS_CODE=CO`(콜)·`FID_MRKT_CLS_CODE1=PO`(풋)·`FID_MTRT_CNT`(만기 YYYYMM). 칸: `acpr`(행사가)·`optn_shrn_iscd`·`optn_prpr`·`optn_bidp`/`optn_askp`·`acml_vol`·`acml_tr_pbmn`·**`hts_otst_stpl_qty`(미결제)·`otst_stpl_qty_icdc`**·**`delta_val`·`gama`·`vega`·`theta`·`rho`·`hts_ints_vltl`(IV)**·`hist_vltl`·`hts_thpr`(이론가)·`tmvl_val`·`invl_val`·`atm_cls_name`·`total_askp/bidp_rsqn` 등. **output1·output2 각 100건까지, 1초당 1건 권장** **[확인 카탈로그]**. 현재 스냅샷(이력 인자 없음 [추론]). env_dv 없음.
- `FHPIO056104C0` 옵션 월물 리스트 [국내선물-020], `FHPIF05030200` 전광판 선물 [국내선물-023], `FHPIF05030000` 기초자산 시세 [국내선물-021] **[확인]**.
- 실시간: `H0IOCNT0` 지수옵션 체결(그릭스·IV·미결제·체결강도 포함 57칸), `H0IOASP0` 지수옵션 호가(5단) — **"실전계좌만 지원, 모의 미지원"** 명시 **[확인]**. 주식옵션 `H0ZOCNT0`. 야간 `krx_ngt_option_*` 도 있음.
- KRX Open API: 옵션 일별매매정보(주식옵션 외, '10-01-04~)·주식옵션(유가 '10-01-04~·코스닥 '17-06-26~) **[확인 OPPINFO004]** — 종목(행사가)별 일별 → **일별 체인 이력은 KRX Open API 로 2010년부터 백필 가능** [추론: 저장소가 같은 엔드포인트로 2026-09-23 하루 16,724행을 받음, `krx_market_context.py:7`]. 키 `KRX_OPENAPI_KEY` 이미 있음. 비용 0.

### 6-2. US 주식옵션
- 저장소: 없음(Cboe P/C 아카이브만) **[확인]**.
- **KIS**: `overseas_futureoption/opt_*`(`HHDFO55010000` 해외옵션현재가, `HHDFO55010100` 상세, `HHDFO55200000` 상품기본정보 등)는 **거래소 선물옵션(CME·SGX 등)** 이고 미국 **주식옵션 아님** — CME·SGX 실시간은 유료 시세 신청 필수("미신청 시 SUBSCRIBE ERROR") **[확인 카탈로그]**. 저장소 실측(2026-07-22)도 해외선물 빈 응답 **[확인]**. `overseas_stock/` 목록에 옵션 TR 없음 **[확인]**. → KIS 로 US 주식옵션 체인 불가.
- 무료 1차: Cboe Daily Market Statistics(시장 P/C·거래량 요약, 체인 아님) **[확인]**. Cboe delayed quotes 체인 페이지 약관 **미확인**(검색 실패). OCC 거래량·미결제 조회(theocc.org Volume Query) — 페이지 열람 실패, **미확인**.
- **유료(정민님 승인 대상)** — Massive(구 Polygon, 저장소 `massive_corporate_actions` 이미 사용) 옵션 요금 **[확인 massive.com/pricing, 2026-10-18]**. **걸림돌: 아래 네 요금 전부 "Individual use"(개인 이용) 표시 — 봇·상업 이용 요금은 별도(미확인)이므로 아래 금액을 우리 비용으로 읽으면 안 된다.**
  - Options Basic **$0/월**: 전 US 옵션 티커, 5콜/분, 2년 이력, **일말(EOD)**, 분 집계.
  - Options Starter **$29/월**: 무제한 콜, 2년, **15분 지연**, 실시간 그릭스·IV, **일별 미결제**, Flat Files, WebSocket, 스냅샷, 초 집계.
  - Options Developer **$79/월**: + 4년 이력, Trades.
  - Options Advanced **$199/월**: 5년+, **실시간**.
  - 무료 Basic(EOD·5콜/분)로 일말 체인·OI 를 받을 수 있는지(OI 는 Starter 부터 표기) **미확인**.
- 그 밖(Databento OPRA, ORATS, Cboe DataShop/LiveVol, Tradier): 가격 **미확인**(이번에 열람 안 함).

---

## 부록 — 근거 파일
- 공식 예제 사본·카탈로그(`MCP/KIS Code Assistant MCP/data.csv`)·트리는 조사 세션 scratch 에 받았다가 정리했다(2026-10-18) — 다시 볼 때는 GitHub `koreainvestment/open-trading-api` main 의 같은 경로.
- KRX Open API 목록 = openapi.krx.co.kr 서비스 목록(OPPINFO004). 웹 열람 사본은 정리함.
- 예약 작업은 `Get-ScheduledTask` 읽기만, 수집기 인자는 `C:\stock\deploy\stockctl.toml` `[collector].args`(비밀 칸 제외).
