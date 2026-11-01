# COMPANY-REPORT — 종목분석 '분석' 탭: 증권사급 기업 리포트

> 정민님 결정 2026-10-13 22:3x·22:5x (`docs/research/2026-10-05-owner-decisions.md` 맨 위, 003b517db). 설계 5a, 리드 46 승인 2026-10-13 (a–e, 개정 c·e'·f·g·h).
> 기준 사례 = `~/orca/ValueUp` (ValueUp Studio: 증거 등급 정책, verifier-0.2.0, 시스템 프롬프트 v0.3).
> 이 문서 = 구현 계약. 화면은 ec(`plan/UI.md` §19 하위 탭 '분석'), 백엔드는 5a. **전부 Rust**(리포트 경로 Python 0).

## 0. 경계 (AGENTS §3·§4)

- 리포트는 정민님이 읽는 **LLM 의견**이다. 러너의 선정·진입·사이징·발주 입력이 아니다. `stock-host/src/composition/`·`stock-runtime` 은 `company_report` 를 읽지 않는다(정적 검사 시험). 러너가 읽는 LLM 출력은 AI 최종 선정(`ai_selection.v1`, DESK-1101) 하나이고, 이 리포트·큐와 저장소를 따로 쓴다.
- 외부 API(Claude)로 나가는 것은 **공개 기업 데이터 묶음**뿐이다. 러너 상태(보유·계획·후보·순위·lot·주문·NAV)·계좌·키는 묶음에 없다(금지 키 시험). 차트 셋업·레벨·시나리오는 lake 봉으로 계산한 데스크 `DESK_PATTERN` 값만(결정 a).
- 표와 숫자는 **전부 코드**가 만든다. LLM 은 묶음을 읽고 해석 문장만 쓴다(숫자는 묶음에서 복사, 문장마다 근거 id).
- 키(결정 b): 워커가 `env/llm.env` 를 명시 경로 로더로 열어 **`ANTHROPIC_API_KEY` 한 이름만** 받는다(다른 이름은 버림). 값은 요청 헤더에만 들어가고 로그·오류·저장 문서에 나오지 않는다. 작업자는 그 파일을 열지 않는다.
- 프로세스(결정 f): 데스크(`stock-surface serve`)는 키 없는 표면 그대로다. 리포트는 별도 상주 `stock-surface report-worker` 가 만든다. 데스크 ↔ 워커 = 큐 sqlite(데스크는 POST 로 넣고 GET 으로 읽기만). 워커는 lane·캐시를 미리 올리지 않는다: 요청 종목의 묶음만 lake·read model 함수로 읽고 버린다. 상주 RSS 상한 [U], 유휴·생성 중 증분을 실측한다.
- 대량 공시 요약은 로컬 LLM(`semantic_disclosures`) 그대로. Claude 는 데스크 요청 리포트만.

## 1. 리포트 형식 (증권사형)

절 `sections[].id` (순서 고정) — 각 절 = 코드 표 `tables[]` + LLM 문장 `sentences[]`:

| id | 제목 | 코드 표 (묶음 입력) | LLM 문장 |
|---|---|---|---|
| `cover` | 투자 요약 | 시나리오 적정가 bull/base/bear·방법별 표(가정 D 명시)·현재가 괴리 (`valuation`, `quote`) | 단·중·장기 의견(`role = VIEW`, `horizon`), 핵심 투자 포인트 3(`role = POINT`), 요약 |
| `earnings` | 실적 | 연 5년·분기 8개 손익(매출·영업이익·순이익·마진), 컨센서스 전망과 수정 추이, 서프라이즈 이력 (`financials_*`, `consensus`) | 해석 |
| `statements` | 재무제표 요약 | IS·BS·CF 요약, 이익의 질(OCF/NI·발생액), 부채·이자보상, 운전자본 일수, capex·FCF (`statements`) | 해석 |
| `business` | 사업 | 부문별 매출·이익, 경쟁 구도(아틀라스 분야 피어), 공급망 관계 (`profile`, `segments`, `peers`, `relations`) | 사업 모델·경쟁·공급망 해석 |
| `valuation` | 밸류에이션 | PER·PBR·EV/EBITDA·PSR 현재·5년 밴드 분위, 피어 비교표, DCF·RIM 민감도표 (`valuation`, `valuation_history`, `peers`) | 해석 |
| `shareholder` | 주주환원·지배구조 | 배당 이력·성향, 자사주 취득·소각, 최대주주·특수관계인 지분 변동, 임원 소유 변동, 5 % 변동 (`ownership`, `dividends`) | 해석·지배구조 이슈 |
| `dilution` | 희석·오버행 | CB·BW·EB 미전환 잔액·현 전환가·리픽싱 하한·전환 가능일, 유상증자, 보호예수 해제 일정, 대량보유 (`dilution`) | 해석 |
| `market` | 수급·시장 | 외인·기관 누적, 공매도·대차, 신용, 외인 한도 소진율, 52주 위치, 셋업·레벨·시나리오 (`flows`, `shorting`, `chart`, `sector`) | 해석 |
| `calendar` | 이벤트 달력 | 실적 발표일(추정이면 표지)·배당 기준일·주총·보호예수 해제·전환 가능 시작일 (`calendar`) | — |
| `risks` | 리스크 | 위험 요인 원문 발췌 목록(KR 사업보고서·US 10-K Item 1A), 공시 리스크 (`risk_factors`, `disclosures`, `news`) | 리스크 해석 |

- 표가 비면 그 표는 입력의 원인 코드(`inputs[].cause`)를 갖는다. 원천이 정말 없을 때만 원인 코드다(없는 생산자는 만든다 — §4).
- `views` 표지: 화면에 'LLM 의견 — 봇 판단과 무관'.

### 1-1. 배치 계약 `report_layout.v1` (리드 08 2026-10-14 — 데스크가 짓는 기준)

- 정본 = `rust/stock-analysis/src/report/layout.rs` `TABLES`(절마다 표·행·열·칸 종류, 시장별). 데스크가 읽는 문서 = `layout::document()` → 골든 `rust/stock-analysis/tests/fixtures/report/report_layout.v1.json`. 합성 예시 문서 = 같은 폴더 `company_report.example.{kr,us}.json`(KR = R2/R3 입력 결측으로 빈 표 포함, US = 거의 채움) — 배치에 맞고, 저장된 검사 결과가 검사기 그대로이며, 워커가 같은 모양으로 조립함을 시험이 잡는다.
- 닫힘: 묶음은 그 시장의 표를 이 순서로 전부, 그것만 갖는다(다른 시장 표는 없음 — KR `flows`, US `institutional_holders`). 빌더의 마지막 단계 `layout::shape`: 못 만든 표는 `blank` = 첫 결측 입력의 원인 + 모든 칸 빈칸, 못 만든 고정 행은 빈칸 행(입력이 다 있는데 비면 `LAYOUT_NOT_BUILT` = 빌더 공백). `layout::conform` 위반이 하나라도 있으면 빌더가 묶음을 거부한다(데스크는 배치만 그린다).
- 주소: 칸 = `<표>.<행>.<열>`. 항목 행의 id = 항목 자신의 식별(티커·접수번호·보유자), 없으면 묶음이 적은 순번. 근거 id = 사실 하나에 id 하나(`FIN-2025A-REVENUE`) — 같은 사실을 보이는 모든 표와 문장이 같은 id 를 인용한다. 기간 열 = `<YYYY>A`·`<YYYY>E`, `<YYYY>Q<n>`·`<YYYY>Q<n>E`(오래된 것부터, 컨센서스는 뒤).
- 그리기 종류: `PERIOD_GRID`(기간 가로·지표 세로) · `SCENARIO`(bear·base·bull) · `STATS`(라벨 → 값) · `MATRIX`(민감도 격자, `r0`·`c0` = 기준, 축 값은 묶음의 행·열 라벨) · `LIST`(항목 행). 칸 종류 = 열의 것 → 행의 것 → 표의 것, 근거 `unit` 과 맞아야 한다(`money`·`per_share` = 시장 통화).
- 투자 의견 = cover `VIEW` 문장의 `stance`(`POSITIVE` 매수 관점 · `NEUTRAL` 관망 · `NEGATIVE` 비중 축소 관점, 기간마다 하나) — 문장 첫 말과 같아야 하고 아니면 재작성 요청(`worker::missing_cover`). 화면 표지 'LLM 의견 — 봇 판단과 무관', 데스크는 자체 등급을 만들지 않는다.
- 배수 기준(G4): `valuation_basis` 가 기준 가격·날짜·EPS·BPS·주당 매출과 그 기간(TTM / 회계연도)을 적는다 — 리포트와 데스크의 모든 PER·PBR·PSR 은 이 기준 하나로 나눈 값이다.
- 공시 행(G11·G12): 날짜·제목·분류(공시 커널 범주, 공개 제목에서 읽음 — 러너 상태 아님)·규칙 효과·요지 상태(있음 / 대기 — 원인). 보유 여부 표지는 묶음에 넣지 않는다(금지 키 — 데스크가 자기 보유 뷰와 합친다).
- 바꾸면 `LAYOUT_REVISION` 을 올리고 골든을 다시 만들며(`STOCK_ANALYSIS_UPDATE_GOLDEN=report_layout`), 데스크(84)에 알린다.

## 2. 데이터 묶음 `company_report_bundle.v1` (코드만, PIT)

만드는 곳: stock-host `report::bundle` (데스크 read model 의 읽기 함수 재사용). 진단용 CLI `stock-surface report-bundle --market --symbol [--as-of]` → stdout JSON.

```jsonc
{
  "schema": "company_report_bundle.v1", "builder_revision": "report-bundle.<date>.<n>",
  "market": "KR", "symbol": "005930", "name": "삼성전자",
  "as_of": "2026-10-13T12:00:00.000000Z",
  "bundle_id": "<sha256 of the content: inputs + evidence + tables + context — not as_of, so the same data reuses its report>",
  "inputs": [ { "id": "consensus", "status": "OK" | "MISSING", "cause": null | {"code", "detail"} } ],
  "evidence": [
    { "id": "FIN-2025A-REV", "input": "financials_annual", "label": "2025 매출",
      "value": 1200000000000, "unit": "KRW", "decimals": 0, "display": "1조 2,000억원",
      "grade": "A", "source": "DART 사업보고서 rcept 20260315000123", "source_url": null,
      "available_at": "2026-03-15T00:00:00.000000Z" }
  ],
  "tables": [
    { "id": "earnings_annual", "section": "earnings", "title": "연간 손익", "inputs": ["financials_annual"],
      "columns": [ {"id": "2021A", "label": "2021"} ],
      "rows": [ { "id": "revenue", "label": "매출", "cells": [ {"evidence_id": "FIN-2021A-REV"} | {"blank": {"code", "detail"}} ] } ],
      "note": "가정·기준 설명 (코드 문장)" }
  ],
  "context": [ { "id": "CTX-…", "of": "DISC-…", "kind": "DISCLOSURE_DIGEST" | "RISK_DIGEST" | "NEWS_MEMO", "grade": "L", "text": "…" } ]
}
```

- `available_at > as_of` 인 항목은 넣지 않는다. 같은 내용 = 같은 `bundle_id`(as_of 는 해시에 넣지 않음 — 데이터가 그대로면 리포트를 재사용).
- `unit` ∈ `KRW` `USD`(금액·주가) · `pct`(% 단위 값) · `pp` · `bp` · `multiple` · `shares` · `count` · `days` · `text`(값이 문자열) · `date`.
- `grade`: **A** 1차 공식(DART·SEC 공시, 거래소·KIS·KSD·FINRA 데이터, 공시 재무에서 코드가 계산한 값) · **B** 신뢰 2차(컨센서스, 허용 목록 언론, Finnhub·Alpha Vantage) · **C** 이해관계(분쟁 당사자·옹호 단체·공매도 리서치; 언론이 당사자를 인용한 부분) · **D** 우리 가정(밸류에이션 가정 표, 날짜 [U]). `context` 의 **L**(로컬 LLM 다이제스트)은 맥락이고 인용 근거가 아니다(인용하면 `EVIDENCE_UNREGISTERED`).
- 파생값(YoY·마진·CAGR·배수·분위·레벨 거리·민감도·괴리)은 코드가 미리 계산해 evidence 로 넣는다.

입력 `inputs[].id` 와 출처 (✓ 있음 · N# 새 생산자, §4):

| id | 출처 |
|---|---|
| `profile` | ✓ analysis_deep `company_analysis.v1` identity |
| `quote` | ✓ lake D1 마지막 완료 봉·52주 (analysis_universe) |
| `financials_annual` · `financials_quarterly` | ✓ fundamental_periods (5년·8분기) |
| `statements` | N1 `statements.v1` (KR 전 라인) · ✓ US FSDS/companyfacts |
| `consensus` | N3 `consensus.v1` (KR kr_est·KIS 의견·목표가, US Alpha Vantage·Finnhub; as-of 이력 = 수정 추이, 서프라이즈) |
| `valuation` | valuation.rs: 배수·DCF(FCFF)·RIM·bull/base/bear (가정 D, 베타 = lake D1 대 지수) |
| `valuation_history` | **요청 때 종목 하나만 계산**(리드 6e 10-14: 유니버스 일괄 N2 는 만들지 않음): 창 안의 매 거래일 원주가(수정주가 아님) ÷ 그날까지 공시된 연간 EPS · BPS(자본 ÷ 그날 상장주식수) · SPS(매출 ÷ 그날 상장주식수) — 상장주식수 이력 = `instrument_reference.listed_shares`(그 종목 행만 `read_partition_where`, 격리 파일 있으면 거부), 없으면 `SHARES_HISTORY_MISSING`. 요청 지연이 수 초를 넘으면 다시 본다 |
| `peers` | 같은 업종 1단 분석 스냅샷의 현재 배수 — 피어 밴드가 아니라 현재값 비교(스냅샷 as-of 표기) |
| `segments` | N8 `segments.v1` (KR DART 부문) · ✓ US XBRL 부문 사실 |
| `relations` | N8 `relations.v1` KR CUSTOMER/SUPPLIER · ✓ US |
| `ownership` | N5 `ownership.v1` (최대주주·특수관계인·임원·5 %·자사주 소각, US Form 4 전체 이력) · ✓ 13F |
| `dividends` | ✓ corporate_actions DIVIDEND + 성향(코드 계산) |
| `dilution` | N4 `dilution.v1` (CB·BW·EB 잔액·전환가·리픽싱·전환 가능일, 유증, KSD 의무예치 → 보호예수 해제) + ✓ events.v1 결정 |
| `flows` | ✓ investor_flows (외인·기관 누적) |
| `shorting` | ✓ features kr_ssts·kr_loan·KRX 공매도 잔고 인박스, US us_shint·us_shvol · N7 외인 한도 소진율 |
| `chart` | ✓ desk_pattern/symbol_plan (셋업·CONFLUENCE·시나리오) |
| `sector` | ✓ 섹터 지수 lane (RS·레짐·오늘) |
| `calendar` | ✓ events.v1 (KSD 배당·주총·의무예치) + kr_earnings_calendar(추정 표지) + N4 전환 가능일 · US Finnhub 실적일 |
| `risk_factors` | N6 위험 요인 원문 (KR 사업보고서 위험 절, US 10-K Item 1A) |
| `disclosures` · `news` | ✓ analysis_deep 공시 + semantic facts(spans); 다이제스트·메모는 context L |

## 3. LLM 출력 · 검사 · 엔진

### 3-1. 출력 (`output_config.format` json_schema, 쓰기·재작성 같은 스키마)

```jsonc
{ "sentences": [ { "section": "cover", "index": 0, "role": "VIEW" | "POINT" | "BODY", "horizon": "SHORT" | "MID" | "LONG" | null,
                   "kind": "FACT" | "ASSUMPTION" | "OPINION" | "UNAVAILABLE",
                   "text": "…", "evidence_ids": ["…"], "needs": null | "필요한 자료" } ] }
```

- 강제 tool_choice 는 Opus·Sonnet 5.5 가 거부한다(400) → 구조화 출력. 형식을 바꾸면 캐시가 깨지므로 재작성도 같은 스키마로 실패 문장만 돌려받는다(`section`·`index` 로 교체).
- `UNAVAILABLE` 외의 문장은 근거 id 1개 이상. `UNAVAILABLE` = '확인 불가 — 필요한 자료' 문형, 숫자 없음.
- `VIEW` 는 `kind = OPINION` + `horizon`. `POINT` 는 `cover` 에 3개.

### 3-2. 검사기 (`stock_analysis::report::checker`, 결정적)

문장마다 코드 하나(첫 실패) + 세부 목록:

| 코드 | 뜻 |
|---|---|
| `PASS` | |
| `EVIDENCE_MISSING` | `UNAVAILABLE` 이 아닌데 근거 id 없음 |
| `EVIDENCE_UNREGISTERED` | 묶음 evidence 에 없는 id(context L 포함) |
| `NUMBER_UNITLESS` | 단위·조수사 없는 숫자(연도·날짜·분기·기간·식별자 제외) |
| `NUMBER_UNSOURCED` | 단위 붙은 숫자와 같은 단위 계열의 인용 근거 값이 없음 |
| `NUMBER_MISMATCH` | 같은 계열 값은 있으나 반올림 허용 범위 밖(허용 = 문장에 쓴 마지막 자리의 ½) |
| `ATTRIBUTION` | 인용 근거가 모두 C 등급인데 '…에 따르면 / 밝혔다 / 주장 / 보도' 문형 없음 |
| `UNAVAILABLE_WITH_NUMBER` | `UNAVAILABLE` 문장에 숫자 |

- 단위 계열: 금액 KRW(`조·억·만·천·원`), USD(`$`·`US$`·`달러`, `mn·million·bn·billion·k`), `%`, `%p`·`%포인트`, `bp`, `배`·`x`, `주`(주식 수, `만주`), 조수사 `건·개·개사·곳·명·회·위` = count, `일`(운전자본 일수 등 `days` 근거가 있을 때만; 그 밖의 `N일` 은 기간으로 제외). 금액은 기준 단위로 환산해 비교, 부호 무시('12% 감소' ↔ −12), 범위 `8–12배` 는 앞 숫자가 뒤 단위를 따른다.
- 제외: 4자리 연도(+`년`), 날짜(`2026-10-13`·`2026.10.13`·`10월 13일`), 분기·반기(`1분기`·`Q3`·`3Q25`·`1H`), 기간(`N년·N개월·N주간·N거래일`), 영문자에 붙은 식별자(`FY2025`·`M15`), 6자리 종목 코드.
- 실패 문장만 사유와 함께 1회 재작성. 다시 실패면 문장을 남기고 `check.code` = 실패 코드, `rewritten = true` → 화면 '검증 실패'. 검사 결과는 문서에 저장.

### 3-3. 엔진 (`stock_host::report::engine`, reqwest async + rustls)

- `POST https://api.anthropic.com/v1/messages`, `anthropic-version: 2023-06-01`, `x-api-key`.
- 모델 = config `model` = **`claude-sonnet-5-5`, `output_config.effort` = `xhigh`**(정민님 10-14 01:5x "그정도면 충분할듯", 리드 6e 전달; 대안 `claude-opus-5-5`). `thinking` 은 보내지 않는다(적응형이 기본 — Sonnet 5.5 는 `disabled`·`budget_tokens` 가 400, 기본값 밖 temperature/top_p/top_k 도 400). 강제 `tool_choice` 없이 `output_config.format` json_schema. 재작성 턴은 user 로 끝난다(assistant prefill 400). 응답은 `text` 블록만 읽는다(thinking 블록은 비어 오고 건너뜀).
- **스트리밍(SSE)**: xhigh 의 thinking 은 `max_tokens` 안에서 쓰이므로 `max_tokens` = 64,000 [U](모델 상한 128K), 비스트리밍이면 잘림·HTTP 시간 초과 위험 → `stream: true`. 정지 판정 = 바이트 사이 유휴 180 s, 전체 상한 1,800 s [U]. 스트림 중 `error` 이벤트(overloaded·rate_limit·api)는 원인 코드로, `message_stop` 전에 끊기면 `REPORT_API_UNREACHABLE`, 실패한 호출도 받은 사용량만큼 장부에 기록.
- **거절 대비**: `fallbacks: "default"` + 헤더 `anthropic-beta: server-side-fallback-2026-07-01`(스칼라 형식; 배열 형식·`-06-01` 헤더와 섞으면 400, Claude API 전용). Sonnet 5.5 는 `cyber`·`frontier_llm` 거절을 Sonnet 5 로 재실행하고 `bio`·`reasoning_extraction`·`general_harms` 는 거절 그대로(`REPORT_OUTPUT_REFUSED`, 분류 표기). 대체 모델이 응답하면 호출 사용량의 `model` = 응답한 모델, `fallback_from` = 요청 모델, 비용 = `usage.iterations` 시도별로 그 모델의 단가(표에 없는 모델은 표의 최고가로 상한 기록 + `cost_note` `UNPRICED_MODEL`, 0 금지). 단가표에 Sonnet 5 행 추가(공식 가격표 10-14: $2 / 쓰기 $2.50 / 읽기 $0.20 / $10; Sonnet 5.5 읽기 = $0.10, 0.05×).
- 캐시: 정적 system 블록(규칙·형식·용어, ≥ 512 토큰) 끝과 묶음 user 블록에 `cache_control: ephemeral`. 재작성 호출은 같은 system·묶음 위에 이어 쓴다. `cache_read_input_tokens` 로 절감을 잰다.
- 원인 코드: `REPORT_ENGINE_NOT_CONFIGURED`(파일·이름 없음) · `REPORT_ENGINE_AUTH_FAILED`(401; 키 접두 표지 `sk-ant-api03` / `other` — 값 아님) · `REPORT_ENGINE_FORBIDDEN`(403) · `REPORT_BILLING`(402) · `REPORT_RATE_LIMITED`(429; `enforced_spend_limit_reached` 는 `REPORT_SPEND_LIMIT`) · `REPORT_OVERLOADED`(529) · `REPORT_API_REJECTED`(그 밖 4xx, error.type) · `REPORT_API_ERROR`(5xx) · `REPORT_API_UNREACHABLE`(연결·시간 초과·스트림이 `message_stop` 전에 끝남) · `REPORT_OUTPUT_TRUNCATED`(`stop_reason = max_tokens`, thinking 포함) · `REPORT_OUTPUT_REFUSED`(`stop_reason = refusal`, 대체 없음·대체도 거절) · `REPORT_OUTPUT_INVALID`(스키마 밖) · `REPORT_BUNDLE_FAILED` · `REPORT_BUDGET_EXHAUSTED`.
- 예산: config 단가표(모델별 입력·5분 캐시 쓰기·캐시 읽기·출력 USD/MTok, `price_revision` = 날짜 + 출처 URL, [U]). 하루 = KST 날짜, `daily_cap_usd` 10 [U]. 호출 전 `(입력 토큰 추정 × 입력 단가 + max_tokens × 출력 단가)` 가 남은 예산을 넘으면 `REPORT_BUDGET_EXHAUSTED`(호출 안 함). 호출마다 `report_usage` 행.

## 4. 새 생산자 (전부 Rust, crate `stock-filings` = OpenDART·SEC·KIS 공개 API 클라이언트 + 정규화, bin 하위 명령)

엔드포인트·필드 이름은 구현 때 1차 응답으로 확인한다.

| # | 데이터셋 | 내용 |
|---|---|---|
| N1 | `statements.v1` | KR 재무 전 라인(매출채권·재고·매입채무·D&A·이자비용·배당지급·capex…): provider_cache 의 fnlttSinglAcntAll 원본 + 빠진 것 호출 |
| ~~N2~~ | ~~`valuation_history.v1`~~ | **만들지 않음**(리드 6e 10-14) — 자기 밴드는 요청 때 계산(위 `valuation_history` 행), 피어는 1단 스냅샷 현재값 |
| N3 | `consensus.v1` | 전망치 as-of 이력(수정 추이), 의견·목표가, 서프라이즈(발표 직전 컨센서스 대비 실적·잠정실적) |
| N4 | `dilution.v1` | 발행 결정 + 전환가액 조정 + 전환청구 → 잔액·현 전환가·하한·전환 가능일; 유증; KSD 의무예치 해석 → 보호예수 해제일·수량 |
| N5 | `ownership.v1` | 최대주주·특수관계인, 임원·5 % 전체 이력(지금 30일 창 JSON 대체), 자사주 소각, US Form 4 전체 이력 |
| N6 | `risk_factors.v1` | KR 사업보고서 위험 절, US 10-K Item 1A 원문 절(quick-xml 해석) |
| N7 | (shorting 입력) | 외인 한도 소진율: KIS 현재가 응답 필드 1차 확인, 없으면 원인 코드 |
| N8 | `segments.v1` · `relations.v1` | kr-relations(C:\t\krrel) 를 Rust 로 옮겨 마무리 |

## 5. 큐 · 저장 · 수명

큐 = `<state>/report_requests.sqlite` (WAL, `report_requests.v1`; 데스크·워커 같은 DDL 상수 하나). 상태 `QUEUED → BUNDLING → WRITING → CHECKING → REWRITING → DONE | FAILED | EXPIRED`, 종목당 활성 1개, 72시간 안에 안 끝나면 `EXPIRED`. 표: `meta`, `requests`, `usage`(호출당 토큰·비용·결과), `worker`(마지막 확인·엔진 상태·현재 요청·RSS).

저장 = lake `analysis/company_report` (`company_report.v1`, deep.rs docstore 패턴, append-only, 버킷 32). 행 = 문서 원문 + (instrument, as_of, bundle_id, model, prompt_revision, report_id).

```jsonc
{
  "schema": "company_report.v1", "report_id": "<sha256>",
  "market", "symbol", "name", "as_of", "bundle_id", "model", "prompt_revision", "checker_revision", "created_at",
  "sections": [ { "id", "title", "inputs": [ {"id", "status", "cause"} ], "tables": ["<table id>"],
                  "sentences": [ { "index", "role", "horizon", "kind", "text", "evidence_ids", "needs",
                                   "check": {"code", "details": []}, "rewritten": false } ] } ],
  "check": { "status": "PASS" | "PARTIAL", "sentences", "passed", "failed", "rewritten", "codes": {} },
  "usage": { "calls": [ { "purpose": "WRITE" | "REWRITE", "model", "input_tokens", "output_tokens",
                          "cache_creation_input_tokens", "cache_read_input_tokens", "cost_usd",
                          "fallback_from"?, "cost_note"? } ],
             "cost_usd", "price_revision" },
  "bundle": { /* company_report_bundle.v1 그대로 (tables·evidence 포함) */ }
}
```

- 재사용: 같은 `bundle_id`·모델·prompt_revision 리포트가 있으면 API 를 부르지 않고 `DONE`(`reused`). 저장 `prompt_revision` = `<PROMPT_REVISION>+effort.<effort>` — effort 가 바뀌면 재사용하지 않는다.
- 갱신 가능: 읽을 때 판정 — 리포트 `as_of` 뒤에 공시(DART 접수·8-K)나 실적 행이 있으면.

## 6. 데스크 read model `ui.company_report.v1`

`GET /api/v1/instrument/report?market=&symbol=[&report_id=]` · `POST /api/v1/instrument/report` `{market, symbol}` (analysis_request 와 같은 Host·Origin·`X-Desk-Token`·본문 상한·속도·큐 상한 검사; `202 CREATED` / `200 MERGED`). 데스크는 큐와 lake 를 읽기만 한다.

```jsonc
{
  "data": {
    "market": "KR", "symbol": "005930", "csrf_token": "…",
    "requestable": true, "blank_reason": null,
    "engine": { "status": "CONFIGURED" | "NOT_CONFIGURED" | "AUTH_FAILED" | "UNKNOWN_YET",
                "model": "claude-sonnet-5-5", "checked_at": "…", "cause": null | {"code", "detail"} },
    "budget": { "day_kst": "2026-10-14", "cap_usd": 10.0, "spent_usd": 1.23, "remaining_usd": 8.77,
                "calls_today": 3, "status": "OK" | "EXHAUSTED", "price_revision": "…" },
    "request": null | { "request_id", "state", "stage_started_at", "requested_at", "started_at",
                        "completed_at", "queue_position", "reused", "failure": null | {"code", "detail"} },
    "worker": { "checked_at", "silent", "rss_mb", "blank_reason" },
    "report": null | {
      "report_id", "as_of", "created_at", "model", "prompt_revision",
      "refresh": { "status": "CURRENT" | "REFRESHABLE",
                   "reasons": [ { "kind": "DISCLOSURE" | "EARNINGS", "id", "title", "available_at" } ] },
      "check": { "status", "sentences", "passed", "failed", "rewritten", "codes" },
      "usage": { "cost_usd", "input_tokens", "output_tokens", "cache_read_input_tokens", "calls",
                 "fallback_calls", "cost_notes": [] },
      "sections": [ /* 문서 sections 그대로 */ ],
      "tables": { "<table id>": { /* 묶음 표 그대로 */ } },
      "evidence": { "<id>": { "label", "value", "decimals", "display", "unit", "grade", "source", "source_url", "available_at", "input" } }
    },
    "revisions": [ { "report_id", "as_of", "model", "check_status", "created_at" } ]
  },
  "files": [ /* company_report lake 파티션, report_requests.sqlite */ ]
}
```

- `report = null` 이면 `blank_reason` 이 이유(`REPORT_NONE` 아직 요청 없음 등). 빈 칸은 모두 원인 코드다.
- 화면(ec): `cover` 첫 장(시나리오 적정가 표·괴리·의견·핵심 포인트), 이어 절 순서대로 표 → 문장. 문장마다 근거 칩(라벨·표시값·등급·출처·시각), 표 칸도 근거 id 로 같은 칩. `check.code ≠ PASS` 는 '검증 실패' + 코드 설명. `VIEW` 머리 'LLM 의견 — 봇 판단과 무관'. `refresh.status = REFRESHABLE` 이면 '갱신 가능' + 이유. 진행 중이면 단계(`state`)·대기 순번, 실패면 `failure.code` 문장, 오늘 예산 줄.

## 7. 시험

- 검사기 골든(합성 묶음 → 고정 응답): PASS · NUMBER_MISMATCH · EVIDENCE_UNREGISTERED · NUMBER_UNSOURCED · ATTRIBUTION · NUMBER_UNITLESS · EVIDENCE_MISSING · UNAVAILABLE_WITH_NUMBER, 숫자 추출 표(조·억 결합, $bn, %p, 범위, 날짜·분기·연도·코드 제외).
- 워커(로컬 가짜 HTTP 서버): 1차 통과 · 재작성 통과 · 재작성도 실패 → 검증 실패 · 예산 소진(호출 0) · 키 파일 없음 · 401 · max_tokens 잘림 · 같은 bundle_id 재사용 · 429 spend limit.
- 키 로더: 임시 경로 가짜 파일, 다른 이름은 버림, 로그·오류에 값 없음.
- 묶음 금지 키 · valuation.rs 손계산 값 · 묶음 빌더 골든 · 러너 격리 정적 검사 · 새 생산자 1차 응답 픽스처.
- 실제 API 1회 = 46 (키 설치 뒤).

## 8. 단계 (결정 d·개정, 전부 이번 최종형)

R1 엔진·검사기·큐·저장·라우트·워커 + 묶음(있는 데이터·차트 사실·요청 때 밴드) + valuation.rs → §16 B → R2 (N3·N4·N5) → R3 (N1·N6·N7·N8).

- **배치 적합(내용 단계) — 최종 빌드 전 필수**(리드 08 2026-10-14): 배치 계약(§1-1, 53213aa96) 뒤 `Builder::finish` 가 배치를 어긴 묶음을 거부한다. 지금 배치에 맞는 R1 절은 차트(`chart`·`chart_levels`)뿐이라, 나머지 R1 절(실적·재무·사업·밸류에이션·주주·희석·수급·달력·리스크)을 배치의 표·행·열로 옮기고 R2/R3 생산자를 붙이는 일이 끝나기 전에는 실제 리포트가 나오지 않는다. 새 동작은 큰 파일에 덧붙이지 않고 절마다 자기 모듈(`report/bundle/sections/<절>.rs`)에 둔다. 완료 = 실제 묶음 고정 입력(KR·US)에서 `conform` 위반 0 · `LAYOUT_NOT_BUILT` 0.

## 9. v2 — 기간별 논지 카드 · 미래 기준 밸류 · 글 → 숫자 추출 (정민님 2026-10-20 21:2x)

> 정민님: "단기·중기·장기 관점을 말하고 그 근거를 풀어주는 게 필요" · "점수는 코드로 되지 않나 — LLM 은 어따 쓰지" · 공시 해석 비용 질문 뒤 "그렇게 가자".
> 계기: 2026-10-20 첫 실제 리포트(KR 005930, $0.77, 검사 55/55 PASS)가 묶음 요약 수준 — 표 35 중 13 이 빈칸, 적정가 기본 94,036원(현재가 −56.4 %)이 FY2025 연간 기준이라 2026 분기 이익 급증이 빠짐, 세 기간 의견이 모두 '관망'.

### 9-1. 역할 나눔 (§0 그대로 — LLM 은 해석·설명, 러너 입력 아님)

| 누가 | 무엇 |
|---|---|
| 코드 | 기간별 점수와 그 분해(어느 값이 몇 점), 미래 기준 밸류(9-3), 가격 역산(9-4), 논지 채점(9-6) |
| LLM ① 추출 | 글로만 있는 자료 → 정형 행(9-5). 행마다 원문 위치 근거, 코드 대조 검사 |
| LLM ② 해석 | 점수가 엇갈리는 이유·핵심 쟁점 한 줄·판단이 뒤집히는 조건과 확인 날짜·가장 강한 반론(9-2). 점수를 바꿀 권한 없음 |

### 9-2. 기간별 논지 카드 (`cover` 의 `VIEW` 를 대체)

기간 = `SHORT`(1–4주) · `MID`(1–2분기) · `LONG`(1–3년). 카드 = 코드 표 `horizon_<기간>` + LLM 문장.

- 코드 표(기간마다): 축별 점수와 근거 칩.
  - SHORT = 수급(외인·기관·개인 5·20일, 공매도·대차·신용) · 순위·상대강도 · 차트 존 거리 · 2주 안 이벤트.
  - MID = 실적 추세(분기 YoY·마진 변화) · 컨센서스 수정(1·3개월) · 서프라이즈 · 업종지수·동종사 상대.
  - LONG = 재무 체력(순현금·이자보상·FCF) · 이익의 질 · 사이클 이력(최대 감익 폭) · 밸류 위치(미래 기준 분위) · 가격 역산(9-4).
  - 축 점수 = 분위 또는 규칙 값 ∈ [−1, 1]. **가중치는 측정 전 동일 가중의 표시값**이고 `weight_status = UNMEASURED` 를 표에 적는다 — 측정(9-6) 전에는 어느 곳의 입력도 아니다. 빈 입력 축은 원인 코드, 0 으로 메우지 않는다.
- LLM 문장(기간마다 필수, 검사기 §3-2 그대로):
  - `role = VIEW` 1 — `stance` + 확신(`HIGH|MID|LOW`) + 핵심 쟁점 한 줄.
  - `role = BULL` ≥ 1 · `role = BEAR` ≥ 1 — 근거 id 필수.
  - `role = FLIP` ≥ 1 — "<조건>이면 이 판단을 버린다", 조건은 근거 id 가 있는 지표 + 확인 날짜(달력 근거 `CAL-*` 또는 날짜 문자열). 날짜 없는 FLIP 은 재작성.
  - `role = COUNTER` 1 — 이 판단에 대한 가장 강한 반론(반대편 검토, 같은 호출 안에서; 별도 호출은 측정 뒤 결정).
  - '관망'(`NEUTRAL`)이면 FLIP 이 "무엇을 기다리는지"가 된다 — 기다리는 것 없이 '관망' 만 쓰면 `VIEW_WITHOUT_FLIP` 재작성.
- 새 검사 코드: `FLIP_UNDATED` · `VIEW_WITHOUT_FLIP` · `CARD_INCOMPLETE`(기간의 BULL·BEAR·FLIP·COUNTER 하나라도 없음).

### 9-3. 미래 기준 밸류 (`valuation.rs` 수정 — 지금 리포트의 '과거 기준' 오류)

- 기준 세 개를 나란히: `TTM`(최근 4분기 합) · `FY1E`(컨센서스, 작성 수·최신 작성일 표기 — 단일 추정이면 표지) · `RUNRATE`(최근 분기 × 4, 계절성 표지). PER·PSR·EV/EBIT·S-RIM·DCF 각각 세 기준.
- DCF 성장 가정: 연간 공시 매출 CAGR 하나(지금 3.3 %)가 아니라 기준별(TTM YoY · FY1E 대비 · 5년 사이클 중앙값) — 가정 표(D 등급)에 기준을 적는다.
- 5년 밴드 분위도 같은 기준(TTM)으로 다시 계산 — FY2025 EPS 기준 PER 32.6배 ↔ TTM 기준을 둘 다 보인다.
- 동종사 표(SK하이닉스 등)도 같은 TTM 기준.

### 9-4. 가격 역산 (reverse DCF, 코드)

- 현재가가 정당화되려면 필요한 (a) 영업이익률 유지 연수 또는 (b) 영구 성장률을 기준 WACC 로 푼다. evidence `REV-*`.
- LLM 은 그 가정이 사이클 이력(9-2 LONG 의 최대 감익 폭)·업황에 비춰 현실적인지만 쓴다.

### 9-5. 글 → 숫자 추출 (LLM ①, 데이터 공백 메우기)

- 정형 API 로 되는 것은 코드로 받는다(비용 0): 주요사항보고서 구조화 API(유상증자·자기주식·CB/BW/EB·합병 결정 등), 배당·최대주주·임원 소유 API — 생산자 N4·N5 의 API 호출 범위와 예약 상태를 먼저 고친다(조사 결과 9-7).
- LLM 추출 대상 = 글로만 있는 것: 사업보고서 '사업의 내용'(부문 매출·이익·주요 고객·증설·수주잔고) · 위험 요인 · 단일판매·공급계약 체결 본문 · 실적·가이던스 공시 · IR 자료 · 뉴스.
- 출력 = 정형 행(`extracted_facts.v1`: 종목·공시 접수번호·항목·값·단위·기준일·원문 위치(문단·문자 범위)·모델·prompt_revision). 코드 검사: 값이 원문 범위 안 문자열에서 다시 읽히는가(숫자 대조, §3-2 단위 계열), 아니면 버림 + 원인.
- 모델 = 추출용 낮은 effort(측정 뒤 결정), 지시문 캐시. 원장 = 기존 `usage` 표에 `purpose = EXTRACT`.
- 범위 단계: 후보·워치·보유 + 시총 상위부터, 사업보고서 전체 채움은 비용 실측 뒤.
- 비용 (추정, 실측 전): 공시 1건 입력 ≈ 4K·출력 ≈ 0.4K 토큰 → Sonnet 5.5 ≈ $0.012/건; KR I·B 목록 10-19 = 97건 → 일상 공시 제목 필터 뒤 하루 $1 안팎. 사업보고서 '사업의 내용' 2–4만 토큰/사 × 2,500 ≈ $150 일회(추정) — 관심 종목부터.
- 지금 꺼진 로컬 `semantic_disclosures`(§0 마지막 줄)는 이 추출로 바꾼다(정민님 10-20) — 요약 문단이 아니라 정형 행 + 호재·악재 내용.

### 9-6. 논지 채점 (자가발전)

- 리포트마다 카드의 (기간, stance, FLIP 조건·날짜, 기준 가격)을 `report_theses.v1` 에 남긴다.
- 1·4·12주 뒤 코드가 채점: 기간 수익률(지수 대비) 부호 vs stance, FLIP 조건 충족 여부. 결과는 리포트 다음 판의 근거(`THS-*`)와 데스크 표.
- 축 가중치(9-2)는 이 채점이 충분히 쌓인 뒤 측정으로 정한다 — 그 전 동일 가중 표시값 유지.

### 9-7. 데이터 공백 원인 (2026-10-20 005930 빈칸 13표, 조사 결과)

| 원인 | 빈칸 | 조치 |
|---|---|---|
| **Rust DART 접속 불가**: 서버 = TLS 1.2 RSA 키교환만(openssl 실측), rustls 미지원 → `stock-filings` dart-* 전부 `*_TRANSPORT`(10-19·20, 호출당 ≈ 30 s, 작업이 받기 상한까지 소모) | segments · relations · major_holders · insider_trades · risk_factors · risk_disclosures(공시 목록) · dart-documents 본문 | 25deca45d `dart_client()` = native-tls(schannel), 정민님 승인 10-20 — 설치 뒤 각 작업 첫 실행으로 확인 |
| `statements` 생산 = 결산월(`kis_value_master.fiscal_month`)이 10-20 08:17 처음 적재(전 종목 `without_fiscal_month`) | 손익·재무상태·현금흐름 세부 행(매출원가·capex…) | 10-20 22:20 생산 결과 확인(미확인) |
| 생산 코드 없음 | KR 실적 서프라이즈(SURPRISE 는 US Finnhub 만) · 배당 이력(`alotMatter` 미호출, KSD 행 금액 없음) · 상장일 · 임직원 수(`empSttus`) | 코드 추가 |
| 실제로 없음 | CB·BW·EB(삼성 2015 뒤 발행 없음) · 유상증자 · 보호예수 | 문구: '미수집' 과 '발행 없음' 구분 |
| 묶음 진단 CLI 를 `--runtime-state`·`--shadow-config` 없이 돌림 | chart · chart_levels (진단 출력만; 워커 실행은 두 플래그 있음) | 없음 |

공시 본문 크기(옛 Python `filing_documents.v1` KR 8,816건 표본, 태그 제거 글자 수 중앙값): 주요사항보고서 5.2k · 임원소유 1.5k · 대량보유 6.5k · 주총소집 14.5k · 반기 175k · 사업보고서 218k(최대 984k). 토큰 수는 미측정 — 9-5 비용 추정은 이 표본으로 다시 잰다.

### 9-8. 순서

공백 원인 수정(9-7, 설정·예약 먼저) → 미래 기준 밸류(9-3·9-4) → 논지 카드(9-2, 검사 코드 셋) → 추출(9-5) → 채점(9-6). 각 단계 완료 = 005930·US 1종목 실제 리포트에서 해당 빈칸 0 또는 원인 코드, 검사 PASS.
