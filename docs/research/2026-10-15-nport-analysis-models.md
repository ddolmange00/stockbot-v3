# N-PORT 분석 모델 — 계획과 UI 스키마 (8f, 2026-10-15)

정민님 지시(10-15 "같이하자"): N-PORT 를 이번 릴리스에서 수집이 아니라 **분석**으로 보인다 — 종목 분석, ETF 분석, 섹터 화면.
8f = 백엔드 읽기 모델(stock-analysis)과 경로, 84 = 화면. 화면은 계산하지 않는다(프론트엔드 = 투영). 이 문서는 모델마다
**읽는 것 · UI 스키마(그 자체가 serde 구조) · 예시 JSON · 정의 · 답하지 않는 질문**을 적는다.

상태: 계획 7fc5aaa6f 리드 승인(10-15). §1·§2 는 **코드 확정**(`rust/stock-analysis/src/nport_models.rs`, 24df1b15d — 아래 스키마는
그 구조체 그대로). §3 섹터는 스키마 확정·구현 중. §4 KR 은 데이터셋 작업 순서대로. 전부 미빌드(10-14 정민님: 마지막에 빌드 1회).

## 0. 공통 규칙

- **시점(PIT)**: 모든 모델은 `as_of_ns` 하나를 받는다. 그 순간까지 공개(available_at)된 제출만 읽는다. 같은 펀드·같은
  보고일의 정정 제출은 `stock_analysis::nport::latest_filings` 규칙(제출일, 접수번호 최대)으로 하나만 산다 — 원본과
  정정판이 둘 다 세지는 일은 없다.
- **모든 숫자에 날짜 셋**: `report_date`(보고 기준일) · `filing_date`(SEC 제출일) · `available_at_ns`(데이터셋 공개 순간).
- **지연을 말로**: `lag` = "가장 늦은 보고일 {d}, 데이터셋 공개 {t}. 보고일부터 공개까지 약 {n}일 늦은 자료입니다." (보고가
  없으면 "{날짜} 기준 공개된 N-PORT 보고가 없습니다."). 화면이 이 문장을 만들지 않는다.
- **범위 공백**: `coverage_gaps` = 간선은 lake 에 있으나 기여(parts)가 아직 없는 데이터셋과 그 분기 끝
  (`{data_set, affects_report_dates_through}`). 그 날짜 이전 보고일의 합에는 해당 데이터셋 펀드가 빠져 있을 수 있다.
  백필(`sec-nport --received --force-merge`) 뒤에는 비어야 한다.
- **정확한 수 `Exact`** = `{raw, scale, n}`: 값 = raw / 10^scale(정규화 — 끝의 0 을 뗀다, 7.50 → `{raw:75, scale:1}`),
  `n` = 숫자였던 보유 행 수. 숫자가 하나도 없으면 `raw: null`(그때 `n` 이 0 이면 보유 행이 없었던 것).
  **`Scaled`** = `{raw, scale}`(합이 아닌 사실 하나).
- **비율·없을 수 있는 값 `Measured`** = `{"value": x}` 또는 `{"missing": CODE, "detail": "..."}`. 비율은 0–1
  (`pct_of_outstanding` 0.0116 = 1.16 %), `*_pct` 이름만 퍼센트 단위(`weight_pct` 2.5 = 2.5 %).
- **티커**: 링크용 표시 심볼 `ticker`(심볼 마스터, 미판정이면 `null`)를 펀드·보유·겹침 행마다 싣는다.
- **메모리**: 종목 = `nport_contributions` 그 종목의 ISSUER 행(행 그룹 가지치기) + 그 종목을 보유한 펀드들의 FILING 행만.
  펀드 = 그 펀드의 FILING 행 + 최근 두 보고가 제출된 분기 파티션(과 기여 공백 분기)의 `relations` 간선 중
  `src_instrument_id` 행만(행 그룹 가지치기). 요청마다 lake 전체 색인을 들지 않는다.

### `missing` 코드 (데스크 사유 레지스트리 — `nport_models::MISSING_CODES`)

| 코드 | 뜻 |
|---|---|
| `SHARES_OUTSTANDING_UNKNOWN` | 그 시점까지 알 수 있는 발행주식수가 analysis lake 에 없음 |
| `NO_TICKER` | 심볼 마스터에 그 종목의 미국 티커가 없음(발행주식수는 티커 키) |
| `SHARES_UNKNOWN` | 그 위치의 주식 수가 숫자가 아님(주식 외 단위 보유) |
| `NOT_HELD` | 그 펀드가 더는 보유하지 않음(이탈) |
| `VALUE_UNKNOWN` | 그 위치의 달러 가치가 숫자가 아님 |
| `NET_ASSETS_UNKNOWN` | 그 펀드 제출에 순자산이 없거나 제출 행이 lake 에 없음 |
| `NO_SHARES` | 현재 위치 중 주식 수를 밝힌 것이 없음(집중도 계산 불가) |
| `NO_EDGES_FOR_FUND` | 그 시점까지 알 수 있는 이 펀드의 N-PORT 보유가 없음(클래스 티커 미판정이거나 제출 없음) |
| `NOT_A_FUND` | 심볼 마스터가 펀드가 아닌 분류(주식·리츠·ETN 등)를 밝힘 |
| `NO_REPORT` | 겹침의 두 펀드 중 하나가 그 시점까지 보고가 없음 |
| `NO_LONG_HOLDINGS` | 겹침의 두 펀드 중 하나의 보고에 Long 보유가 없음 |

섹터 모델 코드(§3)와 KR 코드(`NOT_AVAILABLE_KR`, §4)는 해당 단계에서 이 표에 더한다.

## 1. 종목 — `ui.nport_stock_holders.v1` (US)

**읽는 것**: `nport_contributions.v1`(이 종목의 ISSUER 행 + 그 보유 펀드들의 FILING 행 전부), 발행주식수 = analysis lake
`instrument_reference.listed_shares`(티커 키, 시점 달과 앞 두 달 파티션, `available_at_ns ≤ as_of` 인 가장 새 행,
`SEC_COMMON_OUTSTANDING`(dei `EntityCommonStockSharesOutstanding`) → 기준을 밝힌 행(`SEC_DILUTED_WAVG` 등) → 기준 미기재 행(`UNDECLARED`) 순 —
실측 10-15: US `listed_shares` 4,339 티커 중 대부분이 `sec_facts_compact` 의 미기재 행이고 같은 수를 `sec_companyfacts_book` 이
`SEC_DILUTED_WAVG`(기준일 포함)로 밝힌다. 기준 이름과 기준일을 싣는다).

**규칙**
- 펀드(holder = 시리즈, 없으면 `cik:`)마다 **최신 보고일**(as_of 까지 산 제출이 있는 가장 늦은 보고일)의 위치 = `current`.
  그 펀드 **자기 직전 보고일**(달력 분기가 아니다 — 펀드마다 회계분기가 다르다)의 위치 = `previous`.
- 상태: `NEW`(직전 보고에는 없고 현재 보유) · `ADDED` · `CUT` · `UNCHANGED`(주식 수, 없으면 가치 비교) · `EXITED`(직전 보유,
  현재 없음) · `FIRST_SEEN`(lake 에 그 펀드의 직전 보고가 없다 — NEW 와 구별).
- `pct_of_outstanding` = 펀드 주식 수 / 발행주식수(0–1). 발행주식수의 기준·날짜(`as_of`, `as_of_kind`)·공개 순간을 응답에 싣는다.
- 집중도(현재 위치 기준): `top10_share` = 상위 10 펀드 주식 수 합 / 보유 펀드 전체 주식 수 합 · `hhi` = 10,000 × Σ (sᵢ / S)².
- 주식 수 = `UNIT = NS` 행만(채권·계약 수 단위는 주식 수 합에서 빠지고 가치 합에는 들어간다 — 숫자마다 `n`).
- `funds` = 현재 보유(주식 수 내림차순) 다음 이탈, 앞 `limit`(기본 100) 개. `funds_total` = 자르기 전 수. `summary` 는 전부를 센다.
- `by_report_month` = 보고월마다 그때 산 제출의 합(오래된 달부터).

**스키마**(Rust serde 그대로, 필드 순서도 같다)
```rust
pub struct StockHolders {
    pub schema: &'static str,                // "ui.nport_stock_holders.v1"
    pub market: &'static str,                // "US"
    pub instrument_id: String,
    pub as_of_ns: i64,
    pub lag: String,
    pub coverage_gaps: Vec<CoverageGap>,     // { data_set, affects_report_dates_through }
    pub shares_outstanding: SharesOutstanding, // { value: Scaled, basis, as_of, as_of_kind, available_at_ns } | { missing, detail }
    pub summary: HoldersSummary,
    pub funds_total: i64,
    pub funds: Vec<FundPosition>,
    pub by_report_month: Vec<MonthAggregate>, // { report_month: "YYYY-MM", holders, shares: Exact, value_usd: Exact }
}
pub struct HoldersSummary {
    pub holders: i64, pub shares: Exact, pub value_usd: Exact,
    pub pct_of_outstanding: Measured<f64>, pub top10_share: Measured<f64>, pub hhi: Measured<i64>,
    pub report_dates: Option<DateRange>,     // { from, to } — 현재 위치들의 보고일 범위, 없으면 null
    pub latest_available_at_ns: i64,
    pub changes: ChangeCounts,               // { new, added, cut, unchanged, exited, first_seen }
    pub net_shares_change: Exact,            // 직전이 있는 펀드들의 Σ(현재 − 직전)
}
pub struct FundPosition {
    pub holder_key: String, pub holder_name: Option<String>,
    pub fund_instrument_id: Option<String>, pub ticker: Option<String>,
    pub status: &'static str,                // NEW | ADDED | CUT | UNCHANGED | EXITED | FIRST_SEEN
    pub current: Option<Position>, pub previous: Option<Position>,
    pub shares_change: Option<Exact>,        // 직전 보고가 있을 때만
    pub pct_of_outstanding: Measured<f64>,   // 이탈 = NOT_HELD
    pub weight_in_fund: Measured<f64>,       // 가치 / 순자산(0–1)
}
pub struct Position {
    pub report_date: String, pub filing_date: Option<String>, pub available_at_ns: i64, pub accession: String,
    pub shares: Exact, pub value_usd: Exact, pub holdings_n: i64,
}
```

**예시**
```json
{"schema":"ui.nport_stock_holders.v1","market":"US","instrument_id":"US-000000015","as_of_ns":1791900000000000000,
 "lag":"가장 늦은 보고일 2026-07-31, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 68일 늦은 자료입니다.",
 "coverage_gaps":[],
 "shares_outstanding":{"value":{"raw":14840390000,"scale":0},"basis":"SEC_COMMON_OUTSTANDING","as_of":"2026-07-18",
   "as_of_kind":"SHARES_AS_OF","available_at_ns":1785100000000000000},
 "summary":{"holders":1873,"shares":{"raw":2911554210,"scale":0,"n":2301},"value_usd":{"raw":62145000000012,"scale":2,"n":2310},
   "pct_of_outstanding":{"value":0.1962},"top10_share":{"value":0.441},"hhi":{"value":612},
   "report_dates":{"from":"2026-04-30","to":"2026-07-31"},"latest_available_at_ns":1791389601000000000,
   "changes":{"new":41,"added":822,"cut":610,"unchanged":307,"exited":29,"first_seen":93},
   "net_shares_change":{"raw":18233100,"scale":0,"n":1739}},
 "funds_total":1902,
 "funds":[
  {"holder_key":"S000002277","holder_name":"SPDR S&P 500 ETF TRUST","fund_instrument_id":"US-000000018","ticker":"SPY",
   "status":"ADDED",
   "current":{"report_date":"2026-06-30","filing_date":"2026-08-27","available_at_ns":1791389601000000000,
     "accession":"0000884394-26-001234","shares":{"raw":171882910,"scale":0,"n":1},"value_usd":{"raw":3668441000000,"scale":2,"n":1},"holdings_n":1},
   "previous":{"report_date":"2026-03-31","filing_date":"2026-05-28","available_at_ns":1783000000000000000,
     "accession":"0000884394-26-000777","shares":{"raw":170001200,"scale":0,"n":1},"value_usd":{"raw":35010000000,"scale":0,"n":1},"holdings_n":1},
   "shares_change":{"raw":1881710,"scale":0,"n":2},"pct_of_outstanding":{"value":0.01158},"weight_in_fund":{"value":0.0692}},
  {"holder_key":"S000011111","holder_name":"EXAMPLE GROWTH FUND","fund_instrument_id":null,"ticker":null,
   "status":"EXITED","current":null,
   "previous":{"report_date":"2026-03-31","filing_date":"2026-05-29","available_at_ns":1783000000000000000,
     "accession":"0000000000-26-000001","shares":{"raw":120000,"scale":0,"n":1},"value_usd":{"raw":26400000,"scale":0,"n":1},"holdings_n":1},
   "shares_change":{"raw":-120000,"scale":0,"n":1},
   "pct_of_outstanding":{"missing":"NOT_HELD","detail":"exited"},"weight_in_fund":{"missing":"NOT_HELD","detail":"exited"}}],
 "by_report_month":[{"report_month":"2026-06","holders":1402,"shares":{"raw":2101100000,"scale":0,"n":1700},
   "value_usd":{"raw":44100000000000,"scale":2,"n":1702}}]}
```

**답하지 않는 것**: 13F·내부자·비공개 보유(N-PORT 공개분 = 등록 펀드·ETF 의 분기 셋째 달 보고뿐) · 보고일 이후 매매 ·
심볼 마스터가 판정하지 못한 티커로 적힌 보유(그 종목에 귀속 안 됨).

## 2. ETF·펀드 — `ui.nport_fund.v1`, 겹침 — `ui.nport_fund_overlap.v1` (US)

**읽는 것**: `relations.v1 source=sec_nport` 간선 중 `src_instrument_id` = 이 펀드(클래스 티커가 판정된 펀드만 간선이 있다),
펀드 이름·순자산 = 기여 FILING 행(없으면 간선의 `series_name`).

**규칙**
- 구성 = as_of 까지 산 가장 늦은 보고의 보유 전부(같은 키의 여러 lot 은 합). 비중 = N-PORT `PERCENTAGE`(순자산 대비 %, 원문).
  키 = `instrument_id`, 없으면 발행사 노드(`cusip:` · `isin:` · `lei:` · `name:`).
- 직전 보고 대비: 키별 상태 `NEW`/`ADDED`/`CUT`/`UNCHANGED`(잔고, 없으면 비중 비교)/`EXITED`, 직전이 없으면 `FIRST_SEEN`.
- `top` = 비중 내림차순 앞 N(기본 25), `top_weight_sum_pct` = 그 비중 합(정확). `movers` = |비중 변화| 큰 순 앞 N(이탈 포함).
- 데이터 없음: `missing` = `NO_EDGES_FOR_FUND`. 심볼 마스터 분류가 밝혀져 있고 펀드(ETF·ETP)가 아니면 경로가 읽지 않고
  `NOT_A_FUND` 를 준다(분류 미기재는 읽어 본다 — 간선이 없으면 `NO_EDGES_FOR_FUND`).
- 겹침: 각 펀드의 최신 보고의 `Long` 보유만. `weighted_overlap_pct` = Σ_공통키 min(w_A, w_B)(%, 정확) ·
  `count_overlap` = 공통 보유 수 / min(Long 보유 수 A, B)(0–1). 두 펀드의 보고일은 서로 다를 수 있다(각자 `report`).

**스키마**
```rust
pub struct FundView {
    pub schema: &'static str,                // "ui.nport_fund.v1"
    pub market: &'static str,                // "US"
    pub fund_instrument_id: String, pub ticker: Option<String>,
    pub holder_key: Option<String>,          // "nport_series:S…", missing 일 때만 null
    pub holder_name: Option<String>,
    pub as_of_ns: i64, pub lag: String,
    pub report: Option<ReportRef>,           // { report_date, filing_date, available_at_ns, accession, net_assets_usd: Measured<Scaled> }
    pub previous_report: Option<ReportRef>,
    pub holdings_n: i64,
    pub top: Vec<FundHolding>,
    pub top_weight_sum_pct: Exact,
    pub changes: ChangeCounts,
    pub movers: Vec<FundHolding>,
    pub missing: Option<Missing>,            // { missing: NO_EDGES_FOR_FUND | NOT_A_FUND, detail }
}
pub struct FundHolding {
    pub key: String, pub instrument_id: Option<String>, pub ticker: Option<String>, pub issuer_name: Option<String>,
    pub weight_pct: Exact,                   // 이탈 행은 {raw:null,scale:0,n:0}
    pub weight_pct_previous: Option<Exact>, pub value_usd: Exact,
    pub shares: Exact,                       // 잔고(unit 단위)
    pub unit: Option<String>, pub asset_cat: Option<String>, pub status: &'static str,
}
pub struct Overlap {
    pub schema: &'static str,                // "ui.nport_fund_overlap.v1"
    pub market: &'static str, pub as_of_ns: i64,
    pub a: OverlapSide, pub b: OverlapSide,  // { fund_instrument_id, ticker, holder_name, report: Option<ReportRef>, long_holdings_n }
    pub weighted_overlap_pct: Measured<Exact>,
    pub count_overlap: Measured<f64>,
    pub common_n: i64,
    pub common: Vec<OverlapRow>,             // { key, instrument_id, ticker, issuer_name, weight_a: Exact, weight_b: Exact } min 비중 큰 순 앞 N
}
```

**예시**
```json
{"schema":"ui.nport_fund.v1","market":"US","fund_instrument_id":"US-000000018","ticker":"SPY",
 "holder_key":"nport_series:S000002277","holder_name":"SPDR S&P 500 ETF TRUST","as_of_ns":1791900000000000000,
 "lag":"가장 늦은 보고일 2026-06-30, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 99일 늦은 자료입니다.",
 "report":{"report_date":"2026-06-30","filing_date":"2026-08-27","available_at_ns":1791389601000000000,
   "accession":"0000884394-26-001234","net_assets_usd":{"value":{"raw":5301234567890,"scale":0}}},
 "previous_report":{"report_date":"2026-03-31","filing_date":"2026-05-28","available_at_ns":1783000000000000000,
   "accession":"0000884394-26-000777","net_assets_usd":{"missing":"NET_ASSETS_UNKNOWN","detail":"the filing's net assets are not in the lake"}},
 "holdings_n":504,
 "top":[{"key":"US-000000015","instrument_id":"US-000000015","ticker":"AAPL","issuer_name":"Apple Inc",
   "weight_pct":{"raw":692,"scale":2,"n":1},"weight_pct_previous":{"raw":67,"scale":1,"n":1},
   "value_usd":{"raw":3668441000000,"scale":2,"n":1},"shares":{"raw":171882910,"scale":0,"n":1},
   "unit":"NS","asset_cat":"EC","status":"ADDED"}],
 "top_weight_sum_pct":{"raw":3961,"scale":2,"n":25},
 "changes":{"new":3,"added":250,"cut":240,"unchanged":11,"exited":2,"first_seen":0},
 "movers":[{"key":"cusip:000000AA0","instrument_id":null,"ticker":null,"issuer_name":"EXAMPLE CORP",
   "weight_pct":{"raw":null,"scale":0,"n":0},"weight_pct_previous":{"raw":12,"scale":2,"n":1},
   "value_usd":{"raw":1000000,"scale":0,"n":1},"shares":{"raw":5000,"scale":0,"n":1},"unit":"NS","asset_cat":"EC","status":"EXITED"}],
 "missing":null}
```
```json
{"schema":"ui.nport_fund.v1","market":"US","fund_instrument_id":"US-000000015","ticker":"AAPL","holder_key":null,"holder_name":null,
 "as_of_ns":1791900000000000000,"lag":"2026-10-08 기준 공개된 N-PORT 보고가 없습니다.","report":null,"previous_report":null,
 "holdings_n":0,"top":[],"top_weight_sum_pct":{"raw":null,"scale":0,"n":0},
 "changes":{"new":0,"added":0,"cut":0,"unchanged":0,"exited":0,"first_seen":0},"movers":[],
 "missing":{"missing":"NOT_A_FUND","detail":"the symbol master states class STOCK, not a fund"}}
```
```json
{"schema":"ui.nport_fund_overlap.v1","market":"US","as_of_ns":1791900000000000000,
 "a":{"fund_instrument_id":"US-000000018","ticker":"SPY","holder_name":"SPDR S&P 500 ETF TRUST","report":{"report_date":"2026-06-30",
   "filing_date":"2026-08-27","available_at_ns":1791389601000000000,"accession":"0000884394-26-001234",
   "net_assets_usd":{"value":{"raw":5301234567890,"scale":0}}},"long_holdings_n":503},
 "b":{"fund_instrument_id":"US-000000044","ticker":"QQQ","holder_name":"INVESCO QQQ TRUST, SERIES 1","report":{"report_date":"2026-07-31",
   "filing_date":"2026-09-26","available_at_ns":1791389601000000000,"accession":"0001067839-26-000321",
   "net_assets_usd":{"value":{"raw":3301234567890,"scale":0}}},"long_holdings_n":101},
 "weighted_overlap_pct":{"value":{"raw":4412,"scale":2,"n":88}},"count_overlap":{"value":0.8713},"common_n":88,
 "common":[{"key":"US-000000015","instrument_id":"US-000000015","ticker":"AAPL","issuer_name":"Apple Inc",
   "weight_a":{"raw":692,"scale":2,"n":1},"weight_b":{"raw":881,"scale":2,"n":1}}]}
```

**답하지 않는 것**: 판정되지 않은 펀드(뮤추얼펀드 대부분)의 구성 — 간선이 없다(`NO_EDGES_FOR_FUND`) · 일별 구성(N-PORT 는
분기 보고) · 숏·파생 노출의 경제적 크기.

## 3. 섹터 — `ui.nport_sector_flow.v1` (US, 보고분기별)

**만드는 것**: N-PORT 실행(`stock-filings sec-nport`)이 기여를 커밋한 뒤 한 번 계산해 analysis lake 데이터셋
`nport_sector_flow.v1`(시장 파티션, 작은 표)에 둔다. 행 = (계산 데이터셋, 섹터, 보고분기). 계산 시점의 공개 순간을 싣고,
경로는 as_of 까지 공개된 가장 늦은 계산을 읽는다(재계산 이력이 남아 PIT 그대로).

**읽는 것**: 기여 FILING 색인 + ISSUER 행 전부(파티션마다 배치 하나씩, 산 제출만 디스크 SQLite 스테이징 — 펀드×종목 짝짓기를
메모리에 들지 않는다), 섹터 = analysis lake `instrument_reference.sector`(계산 시점까지 공개된 행, 티커 키) → 아틀라스 12 섹터
(`config/atlas_taxonomy.v1.json` 의 `sectors[].us_sector` → `id`; 이 파일은 PIT 버전이 아니라 손으로 올리는 버전 — 응답에 `version`).

**규칙**
- 보고분기 = 보고일의 달력 분기. 펀드는 분기마다 보고 하나(정정은 산 제출 하나만).
- (섹터, 분기)마다: 가치 합 `value_usd`(정확), `share` = 섹터 가치 / 섹터가 정해진 전체 가치(0–1), `share_change` = share Q − share Q−1,
  보유 펀드 수, 종목 수.
- **흐름(가격 효과 제외)**: 패널 = Q 와 Q−1 에 모두 보고한 펀드. 펀드×종목마다 (주식 수 Q − 주식 수 Q−1) × 가격, **가격 = 그 펀드가
  Q 보고에 적은 그 종목 가치 ÷ 주식 수**(그 펀드 보고일의 N-PORT 평가). Q 에 다 판 펀드(주식 수 0)는 그 종목의 Q 내재 가격
  (Q 의 모든 산 제출 Σ가치 ÷ Σ주식 수)으로 값을 매긴다. `price_basis` = `"IMPLIED_NPORT_VALUE_PER_SHARE"` 와 문장.
  `flow_pct` = 흐름 / 패널의 Q−1 섹터 가치.
- `value_change` = 가치 Q − 가치 Q−1(전체, 가격 효과 포함).
- 진행 중 분기: 보고일 창(분기 끝 + 제출 기한 60일)이 아직 공개 자료로 덮이지 않은 분기는 `in_progress: true`(펀드 수가 더 늘어난다).
- 이끈 종목 `drivers` = |종목 흐름| 상위 5.

**스키마**(코드 확정 — `rust/stock-analysis/src/nport_sector.rs`, 6fbf07a96)
```rust
pub struct SectorFlow {
    pub schema: &'static str,                // "ui.nport_sector_flow.v1"
    pub market: &'static str,                // "US"
    pub as_of_ns: i64,
    pub computed: Option<Computed>,          // { computed_on: "2026-10-07", available_at_ns, source_revision } — 읽은 계산
    pub lag: String,
    pub coverage_gaps: Vec<CoverageGap>,
    pub taxonomy: Option<TaxonomyRef>,       // { file: "config/atlas_taxonomy.v1.json", version: "1.1.0" }
    pub price_basis: &'static str,           // "IMPLIED_NPORT_VALUE_PER_SHARE"
    pub price_basis_text: &'static str,
    pub quarters: Vec<QuarterInfo>,          // { quarter: "2026q2", funds, panel_funds, in_progress } 오래된 것부터
    pub sectors: Vec<SectorSeries>,          // 최신 분기 가치 큰 순
    pub unmapped: Vec<UnmappedPoint>,        // { quarter, value_usd: Exact, instruments } — 섹터를 모르는 종목
    pub missing: Option<Missing>,            // NO_SECTOR_COMPUTATION
}
pub struct SectorSeries { pub sector: String, pub name: String, pub points: Vec<SectorPoint> }  // 분기마다 점 하나
pub struct SectorPoint {
    pub quarter: String,
    pub value_usd: Exact, pub share: Measured<f64>, pub share_change: Measured<f64>,
    pub holders: i64, pub instruments: i64,
    pub value_change: Measured<Exact>,
    pub flow_usd: Measured<f64>, pub flow_pct: Measured<f64>, pub panel_funds: i64,
    pub unpriced: i64,                       // 가격을 정할 수 없었던 패널 위치 수
    pub drivers: Vec<Driver>,                // { instrument_id, ticker, flow_usd: f64, shares_change: f64 } |흐름| 큰 순 5
}
```
섹터 missing 코드(§0 표에 더함): `NO_PREVIOUS_QUARTER`(첫 분기) · `SECTOR_ABSENT_PREVIOUS`(Q−1 에 그 섹터 가치 없음) ·
`NO_PANEL`(두 분기 모두 보고한 펀드 없음) · `NO_SECTOR_VALUE`(그 분기에 섹터가 정해진 가치가 없음 — share 분모 없음) ·
`NO_SECTOR_COMPUTATION`(그 시점까지 알 수 있는 계산 없음, 최상위 `missing`).

**만드는 시점**: `stock-filings sec-nport` 가 기여를 커밋한 실행 끝에 자동(`--taxonomy`, 기본 `<data>/../config/atlas_taxonomy.v1.json`),
또는 `stock-filings nport-sector --data-root <data> [--as-of-ns N] [--dry-run]` 단독(백필 뒤 한 번). 스테이징 SQLite 는
`<data>/state/open_data/sec_nport/` 에 만들고 끝나면 지운다. 정확 합이 i64/소수 18자리 범위를 넘으면 센트로 반올림해 싣는다
(버리지 않는다 — `DecimalSum::rounded`).

**답하지 않는 것**: 패널 밖 펀드의 흐름(처음 보고·보고 중단은 흐름이 아니다) · 분기 안의 시점 · 비공개 기관 보유.

## 4. KR — 같은 깊이(원천·시점과 함께, 못 맞추는 것은 값으로)

| 모델 | KR 에서 보일 수 있는 것 | 원천 · 시점 | 못 맞추는 것(스키마 값) |
|---|---|---|---|
| 종목 | ETF 보유(ETF 마다 비중) · 5% 대량보유자·최대주주(국민연금공단 포함) · 외국인 보유 수량 | (a) 새 lake 데이터셋 `kr_etf_holdings` — KIS `FHKST121600C0`(ETF 구성종목, PDF) 전 ETF 매일, 수집 순간 = available; (b) `ownership.v1` MAJOR_HOLDER·LARGEST(DART, `filed_on`·`available_at_ns`, 범위 종목만); (c) features `kr_status__frgn_hldn_qty`(KIS 일별) | 공모펀드 종목별 보유(1차 원천 없음) → `NOT_AVAILABLE_KR: no first-party fund holdings disclosure` |
| ETF | ETF 구성·비중·전일/전월 대비·겹침(같은 정의) | (a) 위 데이터셋 — 매일이라 US 보다 촘촘 | 순자산 대비 비중이 아니라 PDF 비중(평가액 기준) — 정의를 응답에 싣는다 |
| 섹터 | (1) ETF 보유의 섹터 노출 합, (2) 투자자별 순매수 흐름의 섹터 합(분기) | (a) + `kis_sector_master`(아틀라스 KR 축); (2) `investor_flows.v1`(KRX/KIS 일별, PIT) | 보유 잔고 기준 섹터 비중(기관 보유 공시 없음) → 흐름(매매) 기준임을 값으로 표기 |

KR 응답은 **같은 세 스키마 이름에 `market: "KR"`** 로 낸다. 펀드 = ETF(PDF 일자를 `report_date` 로, `filing_date` = null, 공개 =
수집 순간), 비중 정의는 `weight_basis` 값으로 싣는다. KR 에 원천이 없는 필드는 `NOT_AVAILABLE_KR` 값. 데이터셋이 들어오기 전에는
데스크가 계획된 원천을 이름으로 적은 공백("KIS ETF 구성종목 수집 전")을 보인다.
현재 `kr_sector_etf_holdings.json`(TIGER 200 섹터 ETF 만, JSON 스냅샷, lake·PIT 아님)은 이 데이터셋의 일부가 된다. pykrx 경로는 쓰지 않는다.

## 5. 화면 연결(84)

- 경로(8f 가 `surface_http` 에 쓴다, 시장+심볼 키 — 서버가 id 로 판정):
  - `GET /api/v1/instrument/fund-holders?market=US&symbol=AAPL[&limit=100]` → `ui.nport_stock_holders.v1`
  - `GET /api/v1/instrument/fund?market=US&symbol=SPY[&top=25]` → `ui.nport_fund.v1`(분류가 밝혀진 비펀드 = `NOT_A_FUND`)
  - `GET /api/v1/instrument/fund-overlap?market=US&a=SPY&b=QQQ[&top=25]` → `ui.nport_fund_overlap.v1`
  - `GET /api/v1/atlas/fund-positioning?market=US` → `ui.nport_sector_flow.v1`
- 회사 리포트 주주 절의 새 표 `fund_holders`(layout `TABLES`, US, 범용 List 렌더, 열 = 보유 주식 수 · 지분율 · 직전 보고 대비 ·
  펀드 내 비중 · 평가액 · 상태 · 보고일) + `LAYOUT_REVISION` 올림 — 올린 문자열은 커밋 때 84 에 알린다. 분석 화면 펀드 탭은
  전용 응답을 그린다.

## 6. 순서

1. ~~이 문서 확인~~(승인 10-15) → 2. ~~`nport_models`(종목·ETF·겹침) + 픽스처 테스트~~(24df1b15d) → 3. 섹터 계산 + analysis lake
커밋 경로 + 읽기 모델 → 4. KR `kr_etf_holdings` 데이터셋(계약·수집기) → 5. surface 경로 + 리포트 `fund_holders` 표(84 와 계약 시험).
