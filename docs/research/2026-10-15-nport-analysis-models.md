# N-PORT 분석 모델 — 계획과 UI 스키마 (8f, 2026-10-15, 승인 전 초안)

정민님 지시(10-15 "같이하자"): N-PORT 를 이번 릴리스에서 수집이 아니라 **분석**으로 보인다 — 종목 분석, ETF 분석, 섹터 화면.
8f = 백엔드 읽기 모델(stock-analysis), 84 = 화면. 화면은 계산하지 않는다(프론트엔드 = 투영). 이 문서는 모델마다
**읽는 것 · UI 스키마(그 자체가 serde 구조) · 예시 JSON · 정의 · 답하지 않는 질문**을 적는다. 리드와 84 확인 전에는
모델 코드를 쓰지 않는다.

## 0. 공통 규칙

- **시점(PIT)**: 모든 모델은 `as_of_ns` 하나를 받는다. 그 순간까지 공개(available_at)된 제출만 읽는다. 같은 펀드·같은
  보고일의 정정 제출은 `stock_analysis::nport::latest_filings` 규칙(제출일, 접수번호 최대)으로 하나만 산다 — 원본과
  정정판이 둘 다 세지는 일은 없다.
- **모든 숫자에 날짜 셋**: `report_date`(보고 기준일) · `filing_date`(SEC 제출일) · `available_at_ns`(데이터셋 공개 순간).
- **지연을 말로**: N-PORT 공개분은 펀드 회계분기 셋째 달 말 기준이고 보고일 뒤 60일 안에 제출되어 SEC 분기 데이터셋으로
  공개된다. 각 응답의 `lag` 문장 = "가장 늦은 보고일 {d}, 데이터셋 공개 {t}. 보고일부터 공개까지 약 {n}일 늦은
  자료입니다." 화면이 이 문장을 만들지 않는다.
- **범위 공백**: `coverage_gaps` = 간선은 lake 에 있으나 기여(parts)가 아직 없는 데이터셋(`Holdings.missing`)과 그 분기 끝.
  그 분기 끝 이전 보고일의 합에는 해당 데이터셋 펀드가 빠져 있을 수 있다 → 숫자 옆에 원인으로 표기. 백필
  (`sec-nport --received --force-merge`) 뒤에는 비어야 한다.
- **메모리**: 종목 읽기 = `nport_contributions` 행 그룹 가지치기(FILING 행 `row_kind`, 종목 ISSUER 행 `instrument_id` 정렬).
  펀드 읽기 = `relations` 파티션을 `visit_partition` 으로 배치 하나씩(`src_instrument_id` 거름). 섹터 = ISSUER 행 스트리밍,
  메모리 상한 = (종목 × 보고분기) 표. 분기 전체를 한꺼번에 들지 않는다.
- **없는 값은 원인과 함께**: `null` 이 아니라 `{ "missing": "<CODE>", "detail": "..." }`. KR 에 원천이 없는 항목은
  `NOT_AVAILABLE_KR` 값이다(빈칸 아님).

## 1. 종목 — `ui.nport_stock_holders.v1` (US)

**읽는 것**: `nport_contributions.v1`(FILING 색인 전부 + 이 종목의 ISSUER 행), 발행주식수 = analysis lake
`instrument_reference.listed_shares`(`shares_basis` — `SEC_COMMON_OUTSTANDING` = dei `EntityCommonStockSharesOutstanding`,
없으면 `SEC_DILUTED_WAVG` — 와 `shares_as_of`, `available_at_ns ≤ as_of`; 키는 티커라 심볼 마스터로 id→티커).

**규칙**
- 펀드(holder = 시리즈, 없으면 cik)마다 **최신 보고일**(as_of 까지 산 제출이 있는 가장 늦은 보고일)의 위치 = "현재".
  그 펀드 **자기 직전 보고일**(달력 분기가 아니다 — 펀드마다 회계분기가 다르다)의 위치 = "직전".
- 상태: `NEW`(직전 보고에는 없고 현재 보유) · `ADDED` · `CUT` · `UNCHANGED`(주식 수 기준) · `EXITED`(직전 보유, 현재 없음)
  · `FIRST_SEEN`(lake 에 그 펀드의 직전 보고가 없다 — NEW 와 구별).
- `pct_of_outstanding` = 펀드 주식 수 / `listed_shares`. 두 날짜(`report_date`, `shares_as_of`)를 같이 싣는다. 보간·조정 없음.
  발행주식수가 없으면 `missing: SHARES_OUTSTANDING_UNKNOWN`.
- 집중도(현재 위치 기준, 정의를 스키마 문서에 둔다):
  - `top10_share` = 상위 10 펀드 주식 수 합 / 보유 펀드 전체 주식 수 합.
  - `hhi` = 10,000 × Σ (sᵢ / S)², sᵢ = 펀드 i 주식 수, S = 합(0~10,000).
- 주식 수 단위 = `UNIT = NS` 행만(채권·계약 수 단위는 주식 수 합에서 빠지고 가치 합에는 들어간다 — 숫자마다 `n` 표기).

**스키마**(Rust serde 그대로)
```rust
pub struct StockHolders {
    pub schema: &'static str,            // "ui.nport_stock_holders.v1"
    pub market: &'static str,            // "US"
    pub instrument_id: String,
    pub as_of_ns: i64,
    pub lag: String,                     // 말로 쓴 지연
    pub coverage_gaps: Vec<CoverageGap>, // { data_set: "2025q3", affects_report_dates_through: "2025-09-30" }
    pub shares_outstanding: Measured<Shares>,      // { value, basis, as_of } | missing
    pub summary: HoldersSummary,
    pub funds: Vec<FundPosition>,        // 현재 보유 + EXITED, 주식 수 내림차순
    pub by_report_month: Vec<MonthAggregate>,      // 보고월(월말) 별 합 — 시계열
}
pub struct HoldersSummary {
    pub holders: i64, pub shares: Exact, pub value_usd: Exact,
    pub pct_of_outstanding: Measured<Ratio>,
    pub top10_share: Ratio, pub hhi: i64,
    pub report_dates: DateRange,         // 현재 위치들의 보고일 범위
    pub latest_available_at_ns: i64,
    pub changes: ChangeCounts,           // new, added, cut, unchanged, exited, first_seen
    pub net_shares_change: Exact,        // 직전이 있는 펀드들의 현재 − 직전
}
pub struct FundPosition {
    pub holder_key: String, pub holder_name: Option<String>, pub fund_instrument_id: Option<String>,
    pub status: &'static str,            // NEW | ADDED | CUT | UNCHANGED | EXITED | FIRST_SEEN
    pub current: Option<Position>, pub previous: Option<Position>,
    pub shares_change: Option<Exact>, pub pct_of_outstanding: Measured<Ratio>,
    pub weight_in_fund: Measured<Ratio>, // 가치 / 순자산(FILING net_assets)
}
pub struct Position {
    pub report_date: String, pub filing_date: Option<String>, pub available_at_ns: i64, pub accession: String,
    pub shares: Exact, pub value_usd: Exact, pub holdings_n: i64,
}
pub struct Exact { pub raw: Option<i64>, pub scale: u8, pub n: i64 }   // 숫자 아닌 행 수는 n 으로
```

**예시**
```json
{"schema":"ui.nport_stock_holders.v1","market":"US","instrument_id":"US-000000015","as_of_ns":1791900000000000000,
 "lag":"가장 늦은 보고일 2026-07-31, 데이터셋 공개 2026-10-07. 보고일부터 공개까지 약 68일 늦은 자료입니다.",
 "coverage_gaps":[],
 "shares_outstanding":{"value":{"raw":14840390000,"scale":0},"basis":"SEC_COMMON_OUTSTANDING","as_of":"2026-07-18"},
 "summary":{"holders":1873,"shares":{"raw":2911554210,"scale":0,"n":2301},"value_usd":{"raw":62145000000012,"scale":2,"n":2310},
   "pct_of_outstanding":{"value":0.1962},"top10_share":0.4410,"hhi":612,
   "report_dates":{"from":"2026-04-30","to":"2026-07-31"},"latest_available_at_ns":1791389601000000000,
   "changes":{"new":41,"added":822,"cut":610,"unchanged":307,"exited":29,"first_seen":93},
   "net_shares_change":{"raw":18233100,"scale":0,"n":1739}},
 "funds":[{"holder_key":"S000002277","holder_name":"SPDR S&P 500 ETF TRUST","fund_instrument_id":"US-000000018",
   "status":"ADDED","current":{"report_date":"2026-06-30","filing_date":"2026-08-27","available_at_ns":1791389601000000000,
   "accession":"0000884394-26-001234","shares":{"raw":171882910,"scale":0,"n":1},"value_usd":{"raw":3668441000000,"scale":2,"n":1},"holdings_n":1},
   "previous":{"report_date":"2026-03-31","filing_date":"2026-05-28","available_at_ns":1783000000000000000,"accession":"0000884394-26-000777",
   "shares":{"raw":170001200,"scale":0,"n":1},"value_usd":{"raw":3501000000000,"scale":2,"n":1},"holdings_n":1},
   "shares_change":{"raw":1881710,"scale":0,"n":2},"pct_of_outstanding":{"value":0.01158},"weight_in_fund":{"value":0.0692}}],
 "by_report_month":[{"report_month":"2026-06","holders":1402,"shares":{"raw":2101100000,"scale":0,"n":1700},"value_usd":{"raw":44100000000000,"scale":2,"n":1702}}]}
```

**답하지 않는 것**: 13F·내부자·비공개 보유(N-PORT 공개분 = 등록 펀드·ETF 의 분기 셋째 달 보고뿐) · 보고일 이후 매매 ·
심볼 마스터가 판정하지 못한 티커로 적힌 보유(그 종목에 귀속 안 됨 — 수를 셀 수 없어 문서에만 적는다).

## 2. ETF·펀드 — `ui.nport_fund.v1` (US)

**읽는 것**: `relations.v1 source=sec_nport` 간선 중 `src_instrument_id` = 이 펀드(클래스 티커가 판정된 펀드만 간선이 있다),
`edge_is_live` 로 보고 단위 판정, 펀드 이름·순자산 = 기여 FILING 행.

**규칙**
- 구성 = as_of 까지 산 가장 늦은 보고의 보유 전부. 비중 = N-PORT `PERCENTAGE`(순자산 대비 %, 원문 그대로).
  키 = `dst_instrument_id`, 없으면 `dst_node`(cusip:/isin:/lei:/name:).
- 직전 보고 대비: 키별 비중·주식 수 변화, 상태 `NEW`/`ADDED`/`CUT`/`EXITED`/`UNCHANGED`.
- 겹침(요청 시 두 펀드): `weighted_overlap` = Σ_공통키 min(w_A, w_B)(%, 0~100) · `count_overlap` = 공통 보유 수 /
  min(보유 수 A, B). 각 펀드의 보고일을 같이 싣는다(서로 다를 수 있다). `Long` 보유만(`payoff_profile`).

**스키마**
```rust
pub struct FundView {
    pub schema: &'static str,          // "ui.nport_fund.v1"
    pub fund_instrument_id: String, pub holder_key: String, pub holder_name: Option<String>,
    pub as_of_ns: i64, pub lag: String,
    pub report: Option<ReportRef>,     // { report_date, filing_date, available_at_ns, accession, net_assets_usd: Exact }
    pub previous_report: Option<ReportRef>,
    pub holdings_n: i64, pub top: Vec<FundHolding>,          // 비중 내림차순 상위 N(기본 25)
    pub top_weight_sum: Ratio,                               // 상위 N 비중 합
    pub changes: ChangeCounts, pub movers: Vec<FundHolding>, // |비중 변화| 상위
    pub missing: Option<Missing>,      // NO_EDGES_FOR_FUND (클래스 티커 미판정 등)
}
pub struct FundHolding {
    pub key: String, pub instrument_id: Option<String>, pub issuer_name: Option<String>,
    pub weight_pct: Exact, pub weight_pct_previous: Option<Exact>, pub value_usd: Exact,
    pub shares: Exact, pub unit: Option<String>, pub asset_cat: Option<String>, pub status: &'static str,
}
pub struct Overlap {                   // "ui.nport_fund_overlap.v1"
    pub a: ReportRef, pub b: ReportRef, pub weighted_overlap_pct: Exact, pub count_overlap: Ratio,
    pub common: Vec<OverlapRow>,       // { key, instrument_id, weight_a, weight_b } min 내림차순 상위 N
}
```

**답하지 않는 것**: 판정되지 않은 펀드(뮤추얼펀드 대부분)의 구성 — 간선이 없다(원인 `NO_EDGES_FOR_FUND`) · 일별 구성(N-PORT 는
분기 보고) · 숏·파생 노출의 경제적 크기.

## 3. 섹터 — `ui.nport_sector_flow.v1` (US, 보고분기별)

**읽는 것**: 기여 ISSUER 행 스트리밍 + FILING 색인, 섹터 = analysis lake `instrument_reference.sector`(as_of PIT) →
아틀라스 12 섹터 어휘(`config/atlas_taxonomy.v1.json` 의 스크리너 섹터 → 코드, 버전을 응답에 싣는다 — 이 표는 PIT
버전이 아니라 손으로 버전을 올리는 파일임을 문서에 적는다).

**규칙**
- 보고분기 = 보고일의 달력 분기. (섹터, 보고분기)마다 산 제출의 가치 합 · 전체 대비 비중 · 보유 펀드 수.
- 직전 분기 대비: 가치 변화와 **흐름** 을 나눈다. 흐름(가격 효과 제외) = 두 분기 모두 보고한 펀드(패널)에 대해
  Σ_종목 (주식 수 Q − 주식 수 Q−1) × 가격 Q, 가격 Q = 그 종목 가치 Q / 주식 수 Q. 패널 크기를 싣는다.
  메모리 = (종목 × 분기) 합 표뿐(펀드×종목 표를 들지 않는다).
- 이끈 종목 = 섹터 흐름에 대한 |종목 흐름| 상위 N.
- 데스크 회전 지도 입력(정민님 10-08): 섹터별 흐름의 시계열.

**스키마**
```rust
pub struct SectorFlow {
    pub schema: &'static str,              // "ui.nport_sector_flow.v1"
    pub as_of_ns: i64, pub lag: String, pub coverage_gaps: Vec<CoverageGap>,
    pub taxonomy: TaxonomyRef,             // { file: "config/atlas_taxonomy.v1.json", version: "1.1.0" }
    pub quarters: Vec<String>,             // ["2025q2", …] 오래된 것부터
    pub sectors: Vec<SectorSeries>,
    pub unmapped: Exact,                   // 섹터를 모르는 종목의 가치 합
}
pub struct SectorSeries {
    pub sector: &'static str,              // TECH … MISC
    pub points: Vec<SectorPoint>,
}
pub struct SectorPoint {
    pub quarter: String, pub value_usd: Exact, pub share: Ratio, pub holders: i64,
    pub value_change: Option<Exact>, pub flow_usd: Option<Exact>, pub panel_funds: i64,
    pub drivers: Vec<Driver>,              // { instrument_id, ticker, flow_usd, shares_change }
}
```

**답하지 않는 것**: 패널 밖 펀드의 흐름(처음 보고·보고 중단은 흐름이 아니라 진입·이탈로 따로 센다) · 분기 안의 시점 ·
비공개 기관 보유.

## 4. KR — 같은 깊이 제안(원천·시점과 함께, 못 맞추는 것은 값으로)

| 모델 | KR 에서 보일 수 있는 것 | 원천 · 시점 | 못 맞추는 것(스키마 값) |
|---|---|---|---|
| 종목 | ETF 보유(ETF 마다 비중) · 5% 대량보유자·최대주주(국민연금공단 포함) · 외국인 보유 수량 | (a) **새 lake 데이터셋 제안** `kr_etf_holdings` — KIS `FHKST121600C0`(ETF 구성종목, PDF) 전 ETF 매일, 수집 순간 = available; (b) `ownership.v1` MAJOR_HOLDER·LARGEST(DART, `filed_on`·`available_at_ns`, 범위 종목만); (c) features `kr_status__frgn_hldn_qty`(KIS 일별) | 공모펀드 종목별 보유(1차 원천 없음) → `NOT_AVAILABLE_KR: no first-party fund holdings disclosure` |
| ETF | ETF 구성·비중·전일/전월 대비·겹침(같은 정의) | (a) 위 데이터셋 — 매일이라 US 보다 촘촘 | 순자산 대비 비중이 아니라 PDF 비중(평가액 기준) — 정의를 응답에 싣는다 |
| 섹터 | (1) ETF 보유의 섹터 노출 합, (2) 투자자별 순매수 흐름의 섹터 합(분기) | (a) + `kis_sector_master`(아틀라스 KR 축); (2) `investor_flows.v1`(KRX/KIS 일별, PIT) | 보유 잔고 기준 섹터 비중(기관 보유 공시 없음) → 흐름(매매) 기준임을 값으로 표기 |

현재 `kr_sector_etf_holdings.json`(TIGER 200 섹터 ETF 만, JSON 스냅샷, lake·PIT 아님)은 이 데이터셋의 일부가 된다.
pykrx 경로는 쓰지 않는다.

## 5. 화면 연결(84 와 맞출 것)

- 종목 모델 → (a) 회사 리포트 주주 절의 새 표 `fund_holders`(layout `TABLES` + `LAYOUT_REVISION` 올림, 범용 렌더) 와
  (b) 전용 응답 `ui.nport_stock_holders.v1`(분석 화면 펀드 탭).
- ETF·겹침·섹터 → 새 응답 3개(`surface_http` 분석 경로), 84 가 화면.
- 섹터 모델은 요청마다 계산하지 않고 N-PORT 실행 뒤 한 번 만들어 analysis lake 에 둔다(작은 표, 공개 순간 = 그 실행의
  데이터셋 공개). 종목·ETF 는 요청 시 계산(가지치기·스트리밍).

## 6. 순서

1. 이 문서 확인(리드·84) → 2. stock-analysis `nport_models`(종목·ETF·겹침) + 픽스처 테스트 → 3. 섹터 모델 + 커밋 경로 →
4. KR `kr_etf_holdings` 데이터셋(계약·수집기) — 리드 승인 시 → 5. surface 경로(84 와 계약 시험).
