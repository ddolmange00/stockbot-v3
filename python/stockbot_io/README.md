# stockbot_io

provider 수집 **one-shot job** 패키지(S8 E-4c). `ARCHITECTURE.md`:56 의 "Python job (one-shot)"
= `spawn → 필요한 provider 만 load → Arrow/Parquet 출력 → manifest → exit`.

정본: `plan/S8.md` §E · `plan/impl/IMP-50-DATA.md` §1(패키지 구조)·§2(ProviderAdapter)·
§13(PIT)·§17(lifecycle) · `ARCHITECTURE.md`:56~57 · bars 계약 = `rust/stock-domain/src/arrow_schema.rs`.

## 경계

| 규칙 | 근거 |
|---|---|
| `stockbot` import 0 | `ARCHITECTURE.md`:57 thin adapter — 이 프로세스는 httpx 수준의 의존만 갖는다 |
| pyarrow 의존 0 | 정규화된 행 dict 를 `stockcore.lake_commit_bars` 에 넘기고 **RecordBatch·Parquet 은 Rust 가 만든다**(`rust/stock-py/src/lake_io.rs`) |
| 판단 권한 0 | 스캔·진입·주문 로직 없음. provider 는 원문을 계약 형태로 옮기기만 한다 |
| 장기 daemon 0 | 프로세스는 커밋·manifest 뒤 종료한다. 재시도는 스케줄러 소관 |
| 계산은 Rust | 파이썬은 원천 호출·원문 파싱·거래소 달력만 한다(STR-25 S6). 봉 scale·틱·스냅샷 병합·정정 revision·계보 표지와 해석·커밋 계획(`normalize/bars.py`·`jobs/ingest_bars.snapshot_for_commit`), KIS 분봉 조립(`providers/kis_minute.py`), 백필 파티션 스캔, 52주 신고가·신저가와 공포·탐욕 산출(`derive/`)은 `stock_data::bars_ingest`·`stock_data::kr_derive`(`stockcore.bars_*`·`kr_*`)이고 파이썬 모듈은 같은 API 의 얇은 층이다. 파이썬 원본과의 동일성 = `rust/stock-data/tests/golden_bars_ingest.rs`·`golden_kr_derive.rs`. events·features·SEC 이벤트·DART 재무의 커밋 전 병합(`normalize/events.py` `merge_events`, `jobs/ingest_market_context.merge_rows` 와 그것을 쓰는 `_open_commit`·`ingest_symbol_features`, `jobs/ingest_events.merge_rows`, `jobs/ingest_fundamentals.merge_rows`)과 일 적재의 파티션 판독(`scripts/ops/ingest_daily.py` `day_states`, `backfill_krx_board.py`)은 `stock_data::rows_merge`·`bars_ingest::scan`(CLEAN-4, 동일성 = `golden_rows_merge.rs`·`golden_day_states.rs`). 일봉 패널(`stockcore.bars_daily_panel` — 구간·종목의 D1 을 알려진 시각의 최고 revision 으로 열 단위 반환, 세션별 종목 수·수집 표지 포함)과 시장 폭(`bars_breadth_internals`)은 `stock_data::bars_ingest::panel`·`stock_data::breadth` 다. 국장 시장 폭(`bars_kr_breadth`)과 기업행위 view 패널(`bars_view_panel`)은 `stock_analysis::market_breadth`(CLEAN-5, 날짜별 가격제한폭 `stock_data::price_limit` · 1세션 스냅샷 `stock_data::market_breadth`) |
| 키는 env **이름**으로만 | `--api-key-env` 가 지목한 환경변수만 읽는다. env 파일 로드 없음, 값 로그 없음 |

## 구조

```text
providers/base.py            ProviderAdapter Protocol · RawRequest/RawBatch/RawPayload · 계보(source_revisions)
providers/kis.py             KIS 시세 전용 REST 클라이언트(quote-split 키 · 시세 경로/TR 만 · 레거시와 같은 토큰 캐시)
providers/kr/krx_daily.py    KRX Open API 일봉(sto/stk_bydd_trd · sto/ksq_bydd_trd)
providers/kr/kis_market_context.py  KIS 국내 시장 맥락 feature(거래일 판정 · 시장 폭 · 장중 현재값 · 지수·채권 ETF 일봉 · 장전 예상)
providers/kr/ecos_rates.py   한국은행 ECOS 시장금리 일별(국고채 3년·10년 · 회사채 3년 AA-·BBB-) — 정크본드 금리차 원자료, 기업 리포트 무위험금리
providers/kr/krx_market_context.py  KRX Open API 시장 맥락(옵션 일별 → KOSPI200 정규장 풋·콜 · 미결제약정 · 월물 내재변동성 · 유가증권 일별 → 종가 기준 KOSPI 상승·하락 종목 수)
providers/kis_observe.py     KIS 관측 전용 시장 범위 계열(DAT-24, 매매 가중 0) — 프로그램매매 종합 일별 · 증시자금 · 지수선물 · 환율(KR) · 해외지수(US), 수치 칸 원문 이름 그대로
providers/kis_symbol_observe.py  KIS 관측 전용 종목 범위 계열(DAT-24, 매매 가중 0) — 추정실적 스냅샷 · 종목 프로그램매매 일별 · 일별 체결량 · 해외 순위 5종 · 해외 업종 소속, 수치 칸 원문 이름 그대로
jobs/ingest_symbol_features.py  종목 범위 feature one-shot CLI(→ lake/features …/scope=INSTRUMENT/set=<묶음>)
providers/us/cnn_fear_greed.py      CNN Fear & Greed 지수 · 구성 7지표 feature
providers/us/kis_daily.py    KIS 해외주식 기간별시세 일봉(HHDFS76240000, US D1 · 원가 · 유니버스가 준 거래소)
universe/                    커밋된 스캔 유니버스(stockbot_universe.v1) — us_legacy_chart_series.v1.json(US 135) · benchmarks.v1.json(시장 방향 기준지수 KR KOSPI · US SPY)
providers/kis_benchmark_daily.py  기준지수 일봉 이력(KIS 업종 FHPUP02120000 0001 · 해외 HHDFS76240000 SPY@AMS, 100행 페이지)
providers/krx_benchmark_daily.py  KOSPI 일봉 백필 원천(KRX Open API idx/kospi_dd_trd, 거래일마다 한 호출)
jobs/ingest_benchmarks.py    기준지수 one-shot(`--to` 이하 최근 N 거래일 · `--from` 범위 백필, 월 파티션마다 커밋)
normalize/bars.py            bars 14 열 계약(정수 틱 + price_scale · ts_ns = 개장 · PIT) + 기간 파티션 병합 · 정정 revision · 체결 없음/결손 계보 표지
normalize/features.py        features.v1 12열 행 부품(kind 별 값 열 · MISSING 표기) + 수·개수 파서
jobs/ingest_bars.py          one-shot CLI
derive/kr_fear_greed.py      KOSPI 공포·탐욕 산출(lake 일봉 이력 + 이번 실행의 장중 값 → 실시간 · 일별 지수와 지표 점수)
derive/kr_breadth.py         국장 시장 폭(보드별 A/D · 20/50/200일선 위 비율 · 52주 신고가·신저가 · 시총 HHI + KR 전체 1세션 스냅샷) — lake KR D1(종목별 기업행위 view) + 분석 lake 참조(보드·시총) → `features` `MKT:KR` `kr_breadth_<kospi|kosdaq|all>_<field>_close`(`stockcore.bars_kr_breadth`). 2026-10-04 에 per-date JSON 원장 `market_ohlcv_history` 를 읽던 데스크 재계산을 대체 — 산출 = `scripts/ops/data_jobs/market_context.py --phase krx`(수집 뒤) · `--phase kr_breadth`
derive/us_breadth.py         미장 시장 폭(A/D · 20/50/200일선 위 비율 · 52주 신고가·신저가) — lake US D1 → `features` `MKT:US` `us_breadth_*`(Rust `stock_data::breadth` 를 `stockcore.bars_breadth_internals` 로, 월 파티션도 Rust 가 읽는다). 2026-10-04 에 `us_breadth_daily.json` 을 대체
jobs/ingest_market_context.py  시장 맥락 one-shot CLI(KIS·CNN → lake features, `--derive` 산출 포함, 병합 = 첫 수신 유지)
manifest.py                  ingest_job.v1 job manifest (atomic write) + 커밋 뒤 gc(job 공통)
providers/kr/dart_major_reports.py  OpenDART DS005 주요사항보고서 36종 → events.v1(DAT-24, 관측 전용 · STR-26 입력)
providers/kr/kis_ksd_schedule.py    KIS 예탁원정보 일정 12종(HHKDB669100C0~669111C0) → events.v1(DAT-24, 관측 전용)
providers/symbols.py         provider 심볼 → symbol master 영구 id 한 건 판정(이벤트 수집기 공통)
providers/kr/listing_dates.py  KR 상장일(KRX 종목기본정보 · KIS CTPF1002R) → symbol_listing_dates.v1 문서(symbol master 상장일 revision 입력)
jobs/collect_listing_dates.py  상장일 one-shot CLI(문서만 씀 — ledger 반영은 stock-migrate symbols listing-dates --apply)
providers/kr/listing_history.py  KRX 종목기본정보 월초 표본 → kr_listing_history.v1(ISIN·상장일·증권구분 — symbol master 과거 종목 신원 증거)
jobs/collect_kr_listing_history.py  위 문서 one-shot CLI(문서만 씀 — ledger 반영은 stock-migrate symbols history --apply)
providers/us/tiingo_daily.py  Tiingo EOD 원가 일봉(US 과거 깊이 — scripts/ops/backfill_us_history.py, 파리티 게이트)
normalize/events.py          events.v1 행 부품 + 병합(재관측 · payload 가 바뀌면 다음 revision · 퇴행 유지)
jobs/ingest_kr_events.py     이벤트 one-shot CLI(dart_ds005 · kis_ksd · kis_vi → market=KR · kis_us_rights → market=US, lake/canonical/events/market=<M>/source=<원천 계열>/period=<해>)
events_layout.py             events 원천 계열 배치(DAT-24c) — 행 → 파티션(Rust 바인딩) · 커밋된 파티션 찾기 · 옛 배치 이관 확인(`require_migrated`)
jobs/migrate_events_layout.py  옛 배치(market/period) → 원천 계열 배치 이관 one-shot(행 그대로 · 옛 세대 보존 · 멱등)
hot_demand.py                러너 hot_demand.v1 판독 하나(장중 필요 집합 = 보유·주문·대기 진입·시나리오 준비 후보 · 문서 produced_at = as-of · 낡은 문서도 따르고 표지) — poll_adverse_disclosures·ingest_symbol_features·scripts/ops/backfill_minute_bars.py 공용
providers/kis_events.py      KIS 사건형 관측(DAT-24) — VI 현황 FHPST01390000(KR) · 해외 권리종합 HHDFS78330900(US) → events.v1, 행 원문 그대로
providers/public_http.py     오픈 원천 공통 전송(간격·재시도·쿼리 키 없는 오류·Last-Modified·스트리밍 다운로드)
providers/open_data.py       오픈 원천 공통 — 수집 결과(Collected)·판정 대기(Pending)·시각 라벨·수 표기
providers/us/market_trackers.py  LuxAlgo market-trackers-data(CC0) 일별 덤프 → events·features(DAT-24 US ①)
providers/us/cftc_cot.py     CFTC COT legacy futures-only(공개 Socrata) → MKT:US features
providers/us/sec_fsds.py     SEC Financial Statement (and Notes) Data Sets → fundamentals.v1(as-filed, accepted 순간)
providers/us/sec_nport.py    SEC N-PORT Data Sets → relations.v1(ETF→구성) + us_nport 보유 집계 features
providers/us/finra_short_interest.py  FINRA 공매도 잔고(월 2회) → us_shint features
providers/us/cboe_history.py Cboe 지수 히스토리·P/C 아카이브 CSV → MKT:US features
providers/us/av_estimates.py Alpha Vantage EARNINGS_ESTIMATES → events(스냅샷 revision 이력, 기존 예산 원장 주입)
providers/us/relations_sources.py  Hoberg-Phillips TNIC-3·VTNIC 10% · Sampoq 10-K 공급망 → relations.v1
providers/kr/datagokr.py     data.go.kr 게이트웨이 응답(JSON·XML·오류 봉투·서비스키 정규화)
providers/kr/kofia_stats.py  금융투자협회 종합통계(15094809) 신용공여·증시자금 → MKT:KR features
providers/kr/ksd_lending.py  예탁결제원 증권대차(15157426) 순위·종목별 이력 → kr_slb_rank·kr_slb features
normalize/relations.py       relations.v1 행 부품 + 병합(재관측 · 내용이 바뀌면 다음 revision)
jobs/ingest_open_data.py     오픈 원천 one-shot CLI(--source, events·features·fundamentals·relations)
jobs/_open_commit.py         오픈 원천 job 의 파티션 커밋(읽기 → 병합 → CAS → gc, 행의 _rev = 파티션 계보)
providers/us/massive_corporate_actions.py  Massive(구 Polygon) /stocks/v1/splits · /dividends 전 종목 날짜 범위 → events.v1(DAT-13, 분당 5회)
normalize/corporate_actions.py  events.v1 → corporate_actions.v1 1층(RAW_EVENT) 행 + 커밋 전 병합 · DART 분할 공시 ↔ 예탁원 액면교체 교차
jobs/commit_corporate_actions.py  events → corporate_actions 증분 커밋 one-shot(시장 하나, 원천 호출 없음)
jobs/backfill_corporate_actions.py  기업행위 과거 이력 백필(DART 8종 + 거래소공시 분할 · 예탁원 5종 · Massive) — 기간 창 단위 재개, 호출 예산 원장
backfill_ledger.py           ca_backfill_ledger.v1 — UTC 일별 호출 예약(reserve-then-call) · 단위별 진행
```

## 실행

```bash
KRX_OPENAPI_KEY=<키> .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_bars \
  --provider krx --market KR --date 2026-09-19 --lake-root data/lake/canonical [--dry-run] \
  [--symbols 005930,000660] [--api-key-env KRX_OPENAPI_KEY] [--allow-empty]   [--symbol-master data/lake/canonical] [--symbol-provider kis] \
  [--pin-authority-db <data/state/runtime.sqlite>] \
  [--pin-evidence <current-evidence.json> --pin-binding-sha256 <trusted-current-digest>] \
  [--pin-registry <producer-export.json>] [--gc-grace-hours 24] [--no-gc]

KIS_QUOTE_APP_KEY=… KIS_QUOTE_APP_SECRET=… KIS_QUOTE_ENV=prod KIS_QUOTE_BASE_URL=https://openapi.koreainvestment.com:9443 \
  .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_bars --provider kis_us --market US --date 2026-09-25 \
  --lake-root data/lake/canonical --token-cache-dir data/state [--universe <file>] [--symbols AAPL,XOM] [--max-missing 0]

# 기준지수(KR KOSPI · US SPY) — 처음 한 번 이력 채움(게이트 창 200 + 여유), 매일은 ingest_daily 가 작은 N 으로
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_benchmarks --market KR|US --to <마감된 거래일> \
  --lake-root data/lake/canonical --token-cache-dir data/state --history-sessions 260

# 기준지수 범위 백필(S04 등급의 잔차 모멘텀 401 거래일) — 거래소 달력의 --from..--to 거래일 전부. 다른 원천이
# 이미 커밋한 날은 요청하지 않는다(같은 원천의 날 = revision 규칙). KR 은 KIS 가 닿지 않는 이력을 KRX 로.
.venv/Scripts/python.exe -m stockbot_io.jobs.ingest_benchmarks --market KR --to <마감된 거래일> --from 2024-07-01 \
  --source krx_openapi --env-file env/trade.env --lake-root data/lake/canonical --token-cache-dir data/state --no-gc
.venv/Scripts/python.exe -m stockbot_io.jobs.ingest_benchmarks --market US --to <마감된 거래일> --from 2024-07-01 \
  --env-file env/trade.env --lake-root data/lake/canonical --token-cache-dir data/state --no-gc

# 매일(예약 작업이 부른다 — 등록은 운영 승인): 마감된 최근 거래일 중 lake 에 없는 날만 + 기준지수
.venv/Scripts/python.exe scripts/ops/ingest_daily.py --market KR|US --lake-root data/lake/canonical \
  --state-dir data/state --env-file env/trade.env [--catch-up 5] [--session-date YYYY-MM-DD]
```

종료코드 = 0 성공·재관측 · 2 provider(자격·HTTP·0행·마감 전 거래일) · 3 lake·충돌 · 4 커밋했지만 결손 > `--max-missing`.

### pin 레지스트리 (`lake_pins.v1`)

GC의 pin 증거는 두 출처 중 **하나**에서만 온다. 둘을 동시에 주면 어느 쪽이 현재인지 알 수
없으므로 `{"skipped": "pin_authority_conflict"}`로 보존한다.

1. `--pin-authority-db <runtime.sqlite>` — 권위 데이터베이스 직독. `stockcore.lake_gc_from_authority`
   가 그 파일의 쓰기 잠금(`BEGIN IMMEDIATE`) 아래에서 `trial_registry`·`repro_capsules` 전량을
   읽고 pin을 생산해 **수거까지 한 호출 안에서** 끝낸다. lease는 잡지 않으므로 살아 있는 러너를
   밀어내지 않는다. 다른 스키마 세대의 파일은 읽지 않고 거부한다 — 세대 7에는 `trial_registry`
   자체가 없어 "trial 0"이 "pin 0"으로 생산되기 때문이다.
2. `--pin-evidence` + **권위 소유자가 별도로 전달한 현재 `--pin-binding-sha256`** — 파일 경로.
   `stockcore.lake_pins(root, evidence_json)`이 같은 생산자의 JSON과 digest를 만든다.
   `--pin-registry`는 그 출력의 선택적 검증용 파일이다.

어느 쪽이든 pin 판정·검증은 Rust `stock_runtime::lake_pins` 한 곳에서 하고, 운영자가 쓴 pin
목록이나 파일 자체의 해시로는 GC를 허용하지 않는다.

데이터베이스 경로에서는 스냅샷과 삭제 사이에 파이썬 줄이 없다. 같은 잠금을 필요로 하는
`record_trial`은 기다렸다가 그 호출이 끝난 뒤 커밋하므로, 등록이 먼저면 스냅샷에 들어오고
판정이 먼저면 등록이 기다린다 — 운영자가 GC 동안 등록을 멈춰 둘 필요는 없다(`plan/OPS.md`
OPS-17 hidden manual step 0). 파일 경로에서 digest는 서명이나 최신성 서비스가 아니고, 그
경로의 배타성은 여전히 증거를 건네준 쪽 책임이다.

출력 형식은 기존 `lake_pins.v1` 그대로다:

```json
{
  "schema_version": "lake_pins.v1",
  "entries": [
    {"dataset": "bars", "partition": "market=KR/tf=D1/period=2026-09", "pinned_generations": [2]}
  ]
}
```

판정은 전부 보존 쪽으로 기운다 (manifest `gc` 필드에 남고 종료코드는 0 그대로):

| 상태 | manifest `gc` | 결과 |
|---|---|---|
| evidence·export·권위 DB 모두 미지정 | `{"skipped": "no_pin_registry"}` | 보존 |
| evidence 또는 별도 trusted binding 누락 | `{"skipped": "no_pin_authority"}` | 수동 빈 pin 목록도 보존 |
| 권위 DB와 파일 증거를 동시에 지정 | `{"skipped": "pin_authority_conflict"}` | 보존 |
| 설치된 `stockcore`에 `lake_gc_from_authority` 없음 | `{"skipped": "pin_authority_unavailable"}` | 다른 출처로 물러서지 않고 보존 |
| 권위 DB를 열 수 없음·잠금 실패·다른 스키마 세대·lake 거부 | `{"error": …}` | 삭제 없음, 종료코드 0 |
| 해당 dataset+partition 항목 없음 | `{"skipped": "no_pin_entry"}` | pin 상태 불명 = 보존 |
| stale·foreign root·변조·미지 schema/field·상충 증거 | `{"skipped": "registry_invalid", "error": …}` | 보존 |
| 현재 binding 검증 성공 | `GcReport` + `pinned` + `pin_binding_sha256` | Rust가 생산한 pin으로 GC |

`lake_generation.v1` 주소는 실제 읽은 dataset·partition·generation을 trial/capsule 양쪽에
기록해야 한다. opaque legacy ID를 역추정하지 않는다. 생산자는 partition과 세대를 정렬하고
동일 증거를 중복 제거한다. 알 수 없는 partition을 빈 pin 목록으로 내보내지 않으며, restore
location/checksum만으로 pin을 해제하지 않는다.

`python/` 이 `sys.path` 에 있어야 한다(`PYTHONPATH=python` 또는 테스트처럼 경로 주입).

| 종료코드 | 뜻 |
|---|---|
| 0 | 커밋 성공 · dry-run 성공 · `--allow-empty` 로 선언한 0행 |
| 2 | provider·정규화 실패(HTTP·응답 형식·행 계약·API 키 부재·설명 없는 0행) |
| 3 | lake 실패(CAS 패배·schema 불일치·I/O) · 이미 커밋된 봉과 값 충돌 |

manifest = `<lake-root>/../jobs/<job_id>.json`(`ingest_job.v1`). **커밋이 없던 실행도 남긴다** —
흔적이 성공한 실행에만 있으면 "돌지 않음"과 "돌았는데 못 넣음"을 구분할 수 없다. 예외는 인자
자체가 틀린 경우(argparse 실패·`--date` 형식·provider 와 맞지 않는 `--market`)뿐이다: 남길 실행이
아직 없고 파티션도 정해지지 않는다. 같은 `job_id` 의 manifest 가 이미 있으면 덮어쓰지 않고
`FileExistsError` 다(실행 기록은 실행마다 하나).

## 계약 판정 (이 패키지가 정하는 것)

| 항목 | 규칙 | 이유 |
|---|---|---|
| `instrument_id` | 기본 = provider 심볼 **원문 그대로** — KR = KRX 단축코드 6자리(`005930`), US = 유니버스 심볼(`AAPL`). `stock-migrate`(기본)·`stock-stream`(resolver 없음, US `NAS:AAPL` → `AAPL`)과 같은 표기. `--symbol-master <lake-root>` 를 주면 커밋된 symbol master(S8 E-5b)가 판정한 불투명 영구 id | 오늘 디스크의 모든 세대가 raw 표기라 기본을 바꾸지 않는다. 컷오버는 명시적인 세대 마이그레이션 한 번이어야 한다(GPT-PROPOSAL-0003 §1) |
| 판정 실패 심볼 | `--symbol-master` 판정이 UNKNOWN·AMBIGUOUS 인 심볼은 **커밋에서 빠지고** manifest `unresolved_symbols` 에 사유와 함께 남는다. 남은 행이 0 이면 종료코드 2 이고 사유가 그렇게 말한다 | 파서가 id 를 지어내면 한 종목이 영구 id 두 개를 갖는다. 판정은 봉마다 그 봉의 `ts_ns` 로 한다 — 지금 시각으로 물으면 이름이 바뀐 종목의 과거 봉이 오늘의 주인에게 붙는다 |
| `id_scheme` | manifest 에 `raw`/`canonical`, generation 계보에 `id-scheme:<표기>`. 커밋된 세대의 표기와 이번 실행의 표기가 다르면 **합치지 않고 종료코드 3** | 기간 파티션은 누적 커밋이라 기존 행과 이번 행이 한 세대에 들어간다. 표기가 다르면 그 세대가 provider 심볼과 영구 id 를 동시에 갖고, 둘은 생긴 게 같고 뜻이 달라 나중 reader 가 구분할 수 없다. 컷오버는 명시적인 세대 마이그레이션 한 번이지 옵션 바뀐 재실행이 아니다 |
| `ts_ns` | 거래일 정규장 개장(KR 09:00 KST) | 봉 라벨 = 구간 시작. 날짜만 아는 값을 00:00 으로 찍는 것은 금지(IMP-50 §13). 상수는 `rust/stock-data/src/calendar/session.rs::KR_CONTINUOUS_OPEN` 과 같다 |
| `pit_available_at_ns` | **응답 수신 완료 시각** | 일봉은 장 마감 후 발행된다. 거래일 00:00 도 개장 시각도 "알려진 순간"이 아니다 |
| `price_scale` | 원문 문자열의 소수 자릿수를 `Decimal` 로 정확히 센 값(행 단위) | float 를 거치면 반올림 출처를 증명할 수 없다. KRX 일봉은 정수 원이라 실측 0 |
| `quality` | 거래대금(`ACC_TRDVAL`) 결손 = `DEGRADED`, 그 외 `HEALTHY` | 결손을 0 으로 쓰지 않는다 |
| 체결 없는 종목 | 가격 4개가 모두 0 + 거래량 0 = **행이 아니다**. 같은 커밋의 generation 계보에 `bar-status:D1:<date>:NO_TRADE:<instrument_id>` 표지 + manifest `no_trade_symbols` | KRX 는 미거래를 가격 0 으로 준다. 0 은 가격이 아니라 부재이고 bars 가격 열은 non-nullable 이다. 일부만 0 이거나 거래량이 있는데 0 이면 손상된 원문이라 오류(KR) · 그 종목만 결손(US) |
| 수집 범위·결손 (IMP-50 §8, GPT B-0018 P0-2) | 커밋마다 계보에 `coverage:D1:<date>:<source_id>:<ALL \| LISTED:<n>:<sha16>>` 한 줄. 종목별로 부르는 provider(US)가 받지 못한 종목 = `bar-status:…:MISSING:<id>` + manifest `missing_symbols`(사유). reader 판정 = 행 있음 → `TRADED` · `NO_TRADE` 표지 → 체결 없음 · 그 밖(표지 `MISSING` 또는 무표지) → 결손 · 그날 `coverage:` 가 없으면 수집되지 않은 날. 우선순위 행 > NO_TRADE > MISSING | job manifest 가 아니라 세대 자체가 말해야 lake reader 가 job 기록 없이 구분한다. 표지는 `id-scheme:` 과 같은 자리(계보)라 행과 원자적으로 커밋되고 재실행에서 같은 바이트다. 체결 행이 있는 봉을 나중에 NO_TRADE 라고 하면 종료코드 3(가격 없는 revision 을 쓸 수 없고 한쪽을 고르지 않는다) |
| `source_revisions` | `krx_openapi:<date>:<endpoint>:<응답 sha256>` 정렬 | 계보는 lake 가 재시도에서 **순서까지** 정확 비교한다. 응답에서 기계적으로 유도돼야 재실행이 멱등하다 |
| 파티션 | `stockcore.bars_partition` 이 준 것 그대로 — `D1` 은 거래일이 아니라 **한 달**(`market=KR/tf=D1/period=2026-09`) | 기간 절삭은 `stock_domain::lake::bars_period` 단일 지점. Python 이 `date[:7]` 을 하면 같은 규칙이 두 곳에 생긴다 |
| 커밋 내용 | 기존 세대를 read-back 해 이번 행과 합친 **전체 스냅샷** | lake 세대는 델타가 아니다. 같은 달 둘째 날을 이번 행만으로 커밋하면 첫째 날 행이 사라진다 |
| `source_revisions` 합집합 | 기존 세대의 계보 ∪ 이번 응답의 계보 | 한 세대의 행이 여러 실행에서 왔으므로 출처도 전부 남아야 하고, lake 의 재시도 검증이 계보를 정확 비교한다 |
| 이미 커밋된 봉을 다른 값으로 다시 받음 (IMP-50 §9, GPT B-0018 P0-1) | 커밋된 **최신 revision** 과 값(open…close·volume·turnover·quality, scale 무관)을 비교. 같으면 재관측(원천이 달라도) · **같은 원천의 다른 값 = 정정**: 기존 행은 그대로, `revision = 최신 + 1` 행을 이번 수신 시각으로 덧붙임, manifest `revised_bars` · 다른 원천의 다른 값, 또는 최신 revision 보다 늦지 않은 수신 시각의 정정 = `BarConflictError` → 종료코드 3 | 과거 결정이 읽은 행은 다시 쓰지 않는다. reader 는 알려진 시각까지의 최고 revision 을 고른다(`lake_daily.rs` backfill). 두 원천의 불일치는 이긴 쪽을 자동으로 고르지 않는다(§15). 누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지 않으므로 이 병합이 조용한 덮어쓰기를 막는 유일한 지점이다 |
| `expected_prev` | 새 파티션 0 · 새 행이나 새 표지 있음 `CURRENT` · 둘 다 없고 응답 계보도 이미 세대에 있음(재실행) `CURRENT - 1` · 둘 다 없는데 응답 계보만 새로움 = **커밋 안 함**(manifest `committed=false`, `skipped` 사유) | 재실행은 lake 의 멱등 경로로 들어가 같은 generation 을 돌려받고, 누적은 CAS 로 다음 세대를 발행한다. 행을 만들지 않은 응답 계보는 세대에 넣지 않는다(응답의 다른 칸만 바뀌어도 세대가 늘거나 재시도 검증이 깨지지 않게) |
| 마감 전 거래일 | 실행 시각이 그날 정규장 완료(KR 15:30 KST · US 16:00 ET) 전이면 호출 없이 종료코드 2 | KIS 는 장중에 그날의 부분 일봉을 준다. reader 도 마감 전 수신을 PIT 위반으로 거부한다 |
| 기준지수 (`ingest_benchmarks`) | `benchmarks.v1.json` 의 시장당 하나 — KR `KOSPI`(KIS 업종 `0001`, `source_id` `kis_index_daily`) · US `SPY`(KIS 해외 `AMS`, `kis_overseas_dailyprice`, `MODP=0`). `--to` 이하 최근 N(≤1,000) 거래일을 100행 페이지로 거슬러(또는 `--from` 범위 백필 — KR 은 `--source krx_openapi` 로 KRX 지수 일별시세, 다른 원천이 커밋한 날은 요청 안 함 · 범위 결손 = 커밋 0 · 세션 표지는 커밋된 그날 봉 라벨을 따름), 날짜마다 `coverage:…:LISTED:1:<sha16>` · 월 파티션마다 `snapshot_for_commit`(정정 = revision, 재관측 = 커밋 없음) · 전부 0 행 = 휴장일 채움이라 건너뜀 · 빈 가격 = 실행 실패 · KOSPI `turnover` 없음·HEALTHY, `volume` = `acml_vol` 원문 | 시장 방향 게이트(`BENCHMARK.MA50_MA200`, `derive_acc.rs`)가 lake D1 200봉 이상을 읽는다. 기준지수는 맥락이라 스캔 유니버스·`instruments[]` 에 넣지 않는다. `acml_tr_pbmn` 단위를 원천이 말하지 않아 원으로 추측하지 않는다 |
| US 일봉 (`kis_us`) | KIS `HHDFS76240000` · `MODP=0` 원가 · 유니버스 파일의 `EXCD`(NAS·NYS·AMS, 추측 없음) · 요청 날짜(뉴욕 날짜) 행만 · `ts_ns` = 09:30 America/New_York · 거래대금(`tamt`, 소수 가능)은 행의 price_scale 로 · 종목별 호출 실패·그날 행 없음·손상 행 = 그 종목 `MISSING`(사유) · 처음 5개 연속 실패면 중단 | KR 일봉(KRX)이 거래소 원가라 같은 뜻으로 맞춘다 — `bars.v1` 에는 수정가/원가 열이 없다. 시세 전용 키(`KIS_QUOTE_*`)만, 호출 간격·초당 한도 재시도·토큰 캐시는 `providers/kis.py` |
| 커밋 뒤 gc | 커밋이 durable 해지면 같은 파티션에 `stockcore.lake_gc`(기본 유예 24h · `--gc-grace-hours` · `--no-gc`). dry-run 은 돌지 않는다 | 세대는 스냅샷이라 커밋마다 직전 세대가 도달 불가가 되고, gc 가 없으면 그대로 남는다 — 월 파티션 실측 16.9× 잔류(`docs/research/2026-09-21-lake-partition-bench/` §결론 4) |
| pin 게이트 | 현재 root-bound 권위 검증과 dataset+partition 매핑이 모두 있어야 gc를 실행한다(위 표) | replay·trial 이 이름한 세대를 모르는 채로 지우면 재생이 깨진다. 모르면 보존이 fail-safe 다 |
| gc 실패 | 종료코드를 바꾸지 않는다(0 유지). manifest `gc` = `{"error": …}` + stderr | 커밋은 이미 durable 하다. 청소 실패로 실패를 보고하면 스케줄러가 멀쩡히 들어간 하루치를 다시 넣으려 한다. 그렇다고 삼키지도 않는다 |
| `_quarantine/*` | 수집 job 은 지우지 않는다(`QUARANTINE_RETAIN_NS`) | 격리물은 "이 파일을 믿을 수 없다"는 사건 증거다. 운영 grace 기본값은 아직 미결정(`plan/S8.md` §E 잔여)이라 결정 전까지 증거를 지우는 주체가 되지 않는다 |

## 시장 맥락 feature (`plan/DAT.md` DAT-22)

```bash
KIS_QUOTE_APP_KEY=… KIS_QUOTE_APP_SECRET=… KIS_QUOTE_ENV=prod KIS_QUOTE_BASE_URL=https://openapi.koreainvestment.com:9443   .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider kis --set intraday [--set daily] [--set preopen]   [--history-sessions 100] [--derive kr_fear_greed]   --lake-root data/lake/features --token-cache-dir data/state [--dry-run | --commit] [gc 인자]
.venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider cnn --lake-root data/lake/features --commit
KRX_OPENAPI_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider krx [--history-sessions 725] [--derive kr_fear_greed] --lake-root data/lake/features --commit
BOK_API_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider ecos [--history-sessions 800] [--derive kr_fear_greed] --lake-root data/lake/features --commit
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider kis_obs --set program_daily --set market_funds --set fx_daily [--set futures_daily --futures-code <코드>] [--history-sessions 5] [--max-calls 300] --lake-root data/lake/features --token-cache-dir data/state --commit
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_market_context --provider kis_obs --set overseas_index [--codes .DJI,COMP,SPX] --lake-root data/lake/features --token-cache-dir data/state --commit
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 저장 | `lake/features/features/market=<KR\|US>/scope=MARKET/period=<ts_ns 의 UTC 달>`, `instrument_id` = `MKT:KR`·`MKT:US` | 러너가 `MKT:<종목 시장>` 키로 읽는다. 5분 주기 시장 행이 종목 범위 행을 다시 쓰지 않게 scope 분리 |
| KIS 키 | 환경변수 이름 `KIS_QUOTE_*` 4개만, 계좌 변수가 있으면 시작하지 않음 | 시세 전용 키만(주문 능력 0 — GET · 시세 경로 · `FH`/`HH` TR 과 휴장일 조회 `CTCA0903R` 만) |
| 토큰 | `--token-cache-dir`(kis 필수)의 `kis_token.<env>.<fp16>.json`(레거시 러너와 같은 파일·형식·잠금). 새로 발급했는지·캐시에 못 쓴 사유 = manifest `token` | 같은 앱키의 발급 한도(분당 1회)를 두 코드가 나눠 쓴다 — 캐시 없이 돌면 실행마다 발급한다 |
| 거래일 | `intraday`·`preopen` 은 먼저 휴장일 조회 — 휴장·창 밖이면 시세 TR 0회 + 사유, 판정은 `kr_mkt_open_day` 행, 모르면 종료코드 2 | 휴장일·마감 뒤 응답의 직전 값을 지금 관측으로 찍지 않는다. 모름을 휴장으로 접지 않는다 |
| 묶음 | `intraday` = 09:01~15:40 KST(`stockcore.kr_session_phase`, 정각 09:00 은 뺀다) 시장 폭 · 지수 현재값과 KIS 전일 대비율 · 채권 ETF 현재가(수신 시각) · `daily` = 요청일 **이전** 거래일 종가와 그날 대비율(개장 시각 라벨, `--history-sessions` 만큼 100행씩 거슬러) · `preopen` = 08:30~09:00 KST 창 안에서만 | 장중 당일 행은 확정 종가가 아니고, 창 밖 예상값은 지난 값이다 |
| KRX | `--provider krx` = 한 요청 한 거래일(옵션 일별 · 유가증권 일별 두 호출), 실행일 이전 `--history-sessions`(기본 5)거래일을 최근 것부터(빈 날 = 휴장·미발행은 사유만, 0거래일이면 종료코드 2) · 실패한 요청은 2번 더 · 키는 `--api-key-env`(기본 `KRX_OPENAPI_KEY`, `KRX_` 이름만)가 지목한 환경변수에서만 · 원문은 날짜마다 곧바로 행으로 줄인다(하루 7MB 안팎) | 매일 최근 5거래일을 다시 받아 아침에 미발행이던 날을 다음 실행이 채운다(이미 있는 날은 재관측). 한 해 채움도 메모리가 날짜 하나 분량. 다른 비밀을 KRX 로 보내지 않는다 |
| ECOS | `--provider ecos` = 한 요청 = 한 항목의 날짜 범위(요청일 전날까지 `--history-sessions`(기본 5)거래일을 덮는 달력 날짜), 응답 항목 코드 대조 · 0 이하 거부 · 자료 없음(INFO-200)은 사유만, 범위에 행 0 = 종료코드 2 · 키는 `--api-key-env`(기본 `BOK_API_KEY`, `BOK_`·`ECOS_` 이름만) — URL 경로에만 들어가 로그·계보·오류 문구에 싣지 않는다 | 공식 일별 금리 이력을 다시 받는다(KIS 금리 종합은 같은 날짜 값이 달라 쓰지 않는다) |
| 52주 신고가·신저가 | `--provider krx --bars-root <canonical>` = 받은 거래일마다 그날 KOSPI 보드(유가증권 일별 응답)를 canonical lake `bars` 의 그 앞 52주 일봉과 대조해 `kr_breadth_kospi_{high52w,low52w}_close`(QTY, `sample_n` = 센 종목 수, 방법 = `derive/kr_highs_lows.py` 설명). 창 안 거래일에 보드 전체 표지(`coverage:…:krx_openapi:ALL`)가 없으면 행 없이 사유 · bars 는 읽기만. 이력 채움 = `scripts/ops/backfill_krx_board.py` | 값 없음 행은 첫 수신으로 자리를 잡아 나중의 값을 막으므로, 창이 덜 찬 날은 행을 쓰지 않고 다음 실행(최근 5거래일 재수집)이 다시 본다 |
| 산출 | `--derive kr_fear_greed` = lake 의 `MKT:KR` 36개월 + 이번 실행 행으로 KOSPI 공포·탐욕 7지표(방법 = `derive/kr_fear_greed.py` 설명, 판본 3.0.0 — 주가 강도 = 52주 신고가·신저가 · 시장 폭 = 상승·하락 거래량) — 같은 커밋. 일별 행은 늦는 일별 원자료(KRX·ECOS)를 최근 5거래일 + 하루까지 기다리고, KRX 원자료(신고가·신저가 · 거래량 · 풋/콜)가 모두 시작되기 전 거래일은 쓰지 않으며, 빠진 지표는 같은 순간의 값 없음 행으로 쓴다 | 과거 창은 lake 가 정본, 장중 점수는 이번 실행의 현재값으로만. 일별 행은 한 번 쓰면 다시 쓰지 않으므로 수집 순서가 구성을 바꾸지 않게 |
| 병합 | 지금 generation 을 읽어 합친다 — 같은 키 같은 값 = 재관측(버림), 같은 키 다른 값 = 첫 수신 유지 + manifest `skipped`. 추가 0행이면 커밋·새 generation 없음(manifest `committed` false, `rows` = 새로 들어간 행 수) | 한 커밋 = 그 달 전체 스냅샷이고 바인딩은 추가만 허용한다 |
| 계보 | 파티션 generation 의 `source_revisions` = 기존 계보 ∪ 이번 실행에서 **그 파티션 행을 만든** 응답의 계보(응답 묶음 단위), 실행 전체 계보는 job manifest | 한 해 채움(KRX 725거래일 ≈ 응답 1,500개)의 계보가 모든 달 파티션에, 이어서 5분 커밋마다 따라붙지 않게 |
| 여러 묶음 | `--set` 여러 개 = 한 프로세스 · 파티션당 한 커밋 — 한 묶음이 실패하면 그 실행 전체가 실패한다 | 묶음끼리 CAS 경쟁하지 않는다. KR 파티션에 쓰는 실행(kis 묶음들 · krx · ecos)끼리는 시각을 겹치지 않게 둔다(겹치면 한쪽 커밋이 generation 경합으로 실패하고, 그 실행 행은 다음 실행이 다시 받는다) |
| 관측 전용 KIS(`kis_obs`, DAT-24) | 매매 가중 0 — 판단 경로가 읽지 않는다. 묶음 = `program_daily`(FHPPG04600001 코스피·코스닥) · `market_funds`(FHKST649100C0, 금투협 자료·억원) · `futures_daily`(FHKIF03020100, `--futures-code` 필수 — 코드를 추측하지 않는다) · `fx_daily`(FHKST03030100 `X`) = KR · `overseas_index`(FHKST03030100 `N`) = US. 응답 필드 이름이 실호출 전이라 **수치 칸 전부를 원문 필드 이름 그대로**(`<접두>_<필드>`, STAT, 원문 단위) — 날짜·시각·이름·코드·Y/N 칸과 글자 칸은 싣지 않고, 늘 빈 칸은 수인지 몰라 사유만, 빈 칸은 MISSING 행. `ts_ns` = 그 날짜 개장, `available_at_ns` = 수신, 그 날짜 정규장 완료 + 여유(KR 3h · US 2h) 전에 받은 행은 쓰지 않는다. KR·US 정규장 창(평일 KR 08:30~15:45 KST · US 09:25~16:05 ET) 안이면 호출 없이 종료코드 2(`--allow-market-hours` = 휴장일 수동). 호출 간격 0.15초(≈6.7건/초)·`--max-calls` 상한·계열 하나의 실패는 사유만(전부 실패 = 종료코드 2) | 러너와 같은 시세 키의 초당 예산(8건 기록)을 넘지 않게. 이력형 TR 이라 매일 최근 5거래일 재수집이면 늦은 확정·누락이 다음 실행에 채워진다(첫 수신이 서므로 잠정치를 받지 않는 쪽으로 기운다) |
| 루트 | `--lake-root` 가 `…/lake/features` 가 아니면 종료코드 3 | canonical 루트 아래나 lake 밖에 `features` 가 생기는 것을 막는다 |

## 종목 범위 관측 feature (DAT-24, 관측 전용)

```bash
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_symbol_features --set kr_est \
  [--set kr_pgm_stk --set kr_trdvol] --universe data/state/kis_sector_master.json [--symbols 005930,…] \
  --lake-root data/lake/features --symbol-master data/lake/canonical --token-cache-dir data/state \
  [--history-sessions 5] [--max-calls 3000] [--dry-run | --commit]
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_symbol_features --set us_rank --set us_ind \
  --lake-root data/lake/features --symbol-master data/lake/canonical --token-cache-dir data/state --commit
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 저장 | `features.v1` 종목 파티션 `market=<M>/scope=INSTRUMENT/set=<묶음>/period=<ts_ns 의 UTC 달>`(`stockcore.instrument_features_partition`), `feature_id` = `<묶음>__<칸>`, `instrument_id` = symbol master 영구 id. 새 데이터셋을 만들지 않았다 — `features.v1` 이 이미 long 형식(id·순간·feature·kind·값·가용 시각·품질)이고 종목 파티션 규칙만 비어 있었다 | 같은 열 계약 두 벌 금지. 묶음 하나 = 수집기 하나라 서로의 달을 다시 쓰거나 CAS 를 겨루지 않는다 |
| 단위·출처 | 단위 = 원문 단위(칸 이름이 곧 원문 필드), 출처 = 파티션 generation 계보(`kis:<TR>:<대상>:<응답 sha16>`)와 job manifest | 열을 늘리지 않고 원문 그대로 |
| 판정 | 수집 시작 순간에 한 번(venue 별 한 번) — 원천이 그 순간의 티커로 답한다. 판정 못 한 종목 = 행 없음 + manifest `unresolved_symbols`. 쓸 행 0 = 종료코드 2 | id 를 지어내지 않는다 |
| `kr_est` | `HHKST668300C0` 종목마다, 스냅샷(`ts_ns` = `available_at_ns` = 수신). 블록 `output1~4` 의 수치 칸 = `o<n>_<칸>`(객체) · `o<n>_r<행 2자리>_<칸>`(목록). 매일 받으면 그날 추정치 판본의 이력(첫 수신이 서는 계약과 충돌 없음 — 순간이 다르다) | 원천이 과거 판본을 주지 않는다 |
| `kr_pgm_stk` · `kr_trdvol` | `FHPPG04650201`(output) · `FHKST03010800`(output2) 종목마다, 이력형 — `ts_ns` = 그 날짜 개장, 정규장 완료 + 3시간 전 수신 행·개장일 아닌 날짜 행 = 쓰지 않음(사유), 기본 최근 5거래일 재수집 | `kis_observe` 와 같은 확정 규칙 |
| `us_rank_*` · `us_ind` | 순위 5종(`HHDFS76290000` 상승·하락 · `76270000` 거래량급증 · `76320010` 거래대금 · `76300000` 신고·신저 · `76260000` 급등락) × NAS·NYS·AMS, 변형 이름이 칸 앞에(`up_`·`down_`…) + 목록 위치 `pos` · 업종 `HHDFS76370100` 목록 → `76370000` 소속, `us_ind__icod` = 업종 코드(수로 옮기면 표기가 바뀌는 코드는 사유만). 판정 = 그 거래소 venue. `MINX`=9(120분)·`VOL_RANG`=0 은 고정값이고 마감 뒤 응답의 뜻은 실호출 전 | 스냅샷형은 매일 쌓아 이력을 만든다 |
| `us_rank_newhl` `OPSQ2001` | 2026-10-03(토) 6조합 전부 거절(같은 실행의 `MINX=9` 순위는 통과, 파라미터 = 공식 예제와 같음). 뉴욕 날짜가 거래일이고 그날 정규장 마감 뒤일 때만 부른다(아니면 사유) · 그래도 첫 호출이 `OPSQ2001` 이면 실행당 한 번 `GUBN2=0` → `MINX=0` 시험, 통과한 변형으로 나머지를 받고 칸 앞에 표지(`high_g0_`·`high_m0_`) · 모두 거절이면 그 실행 신고·신저만 중단. 거절 문구에 KIS `msg1`(80자) | 같은 코드가 여러 원인을 덮는다 — 원인 가설을 실행 기록으로 가른다, 뜻이 다른 값을 같은 이름에 섞지 않는다 |
| 없는 값 | 빈 칸 = MISSING 행, 어느 종목에서도 수가 오지 않은 칸 = 싣지 않음(사유), 2^53 넘는 정수 = DEGRADED | 0 으로 메우지 않는다 |
| 예산 | 0.15초 간격 · `--max-calls`(기본 3,000) · 러너 창 거부 · 처음 5종목 연속 실패면 그 묶음 중단 | 러너와 같은 시세 키 |
| 병합 | 같은 키 같은 값 = 재관측, 다른 값 = 충돌 줄(첫 수신 유지) · 스냅샷은 종목 → feature → 순간 정렬 | 추가만 허용 · row-group 통계로 종목 조회 |

## 기업행위 원장 — events → corporate_actions · 과거 이력 백필 (DAT-13)

```bash
.venv/Scripts/python.exe -m stockbot_io.jobs.commit_corporate_actions --market KR|US --lake-root data/lake/canonical [--dry-run | --commit]
DART_API_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.backfill_corporate_actions --source dart_ds005 --from 2023-08-01   --lake-root data/lake/canonical --symbol-master data/lake/canonical --ledger data/state/ca_backfill/dart_ds005.json [--commit]
POLYGON_API_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_kr_events --provider massive_ca [--back-days 7 --ahead-days 90]   --lake-root data/lake/canonical --symbol-master data/lake/canonical [--commit]
```

| 항목 | 규칙 |
|---|---|
| 1층 행 | 원천 이벤트 판본 하나 = 원장 행 하나(`action_id = <source>:<source_event_id>:e<이벤트 revision>`). 원천 정정 = 새 행(원 행 유지 — 2층이 같은 원천 안 최신을 고름). 정규화기 판이 바뀌어 다르게 읽으면 그 행의 다음 revision(`supersedes`) — 그 행 자신의 계약 파티션(효력일의 해, 직전 행과 다를 수 있다: lake 가 대상 행을 모든 파티션 이력에서 증명). 지우지 않는다 |
| 증분 | 시장의 기업행위 원천 계열(``dart_ds005``·``kis_ksd``·``kis_us_rights``·``massive_ca``) events 파티션 전부 → 정규화 → 커밋된 원장과 병합 → 바뀐 해 파티션만 다음 generation. 같은 입력 재실행 = 새 generation 없음. 13F 등 다른 원천 파티션은 열지 않는다(DAT-24c) |
| PIT | 공개 시각 = 원천 이벤트의 것(DART 접수일 · 예탁원/Massive 분할 = 받은 순간 · Massive 배당 = 선언일). 과거 백필로 받은 예탁원·Massive 분할 행은 **지금** 알게 된 것으로 남는다(IDEAL_PIT 과거 뷰는 쓰지 않음) |
| 백필 단위 | DART 90일 창(기업행위 8종 세부 + 거래소공시 `주식분할결정`·`주식병합결정`) · 예탁원 92일 창(5종) · Massive 분할 1단위 + 배당 92일 창. `DONE` 단위는 다시 부르지 않음 · 호출 실패가 있는 단위는 커밋하지 않고 `FAILED`(`--accept-partial` 예외) |
| 예산 원장 | 호출 **전에** UTC 날짜별 사용량을 예약·기록(`data/state/ca_backfill/<source>.json`). 일 상한(DART 18,000 · KSD 2,000 · Massive 7,000)에 닿으면 멈추고 다음 실행이 이어 감 |
| Massive | `Authorization: Bearer`(키가 URL·next_url·로그에 없음) · 분당 5회 · 429 한 번 61초 뒤 재시도 · 무료 이력 2년(`--from` 하한) · 누적 파생값(`historical_adjustment_factor`·`split_adjusted_cash_amount`)은 payload 에서 뺌. 티커 판정 = 사건 날짜, master 가 그 날짜를 모르면(US 이력 = bootstrap 부터) 받은 순간 + DEGRADED · `resolved_at=RECEIPT` |
| 예탁원 칸 | 이름 = KIS 공식 `chk_ksdinfo_*` COLUMN_MAPPING. 값·단위는 2026-10-03 실 lake 1,070행을 DART 세부와 짝지어 확정(DAT-13c, `normalize.corporate_actions` 모듈 설명): 상장일 `YYYY/MM/DD`(액면교체·자본감소 효력일) · 무상 = 발행사 단위 주식수(비율) · 유상 = 확정발행가 `fix_price`(원, 0 = 미확정) · 감자율은 반올림된 주주 몫이라 비율로 쓰지 않음 · 회사분할·분할합병 = SPINOFF(비율 없음). 품질은 원천 이벤트의 것. 확정발행가·변경상장일은 기준일 **뒤에** 채워지므로 매일 수집은 기준일 -90일부터 다시 받는다(`scripts/ops/data_jobs/kr_events.py` `KSD_BACK_DAYS`) |

## KR 이벤트 — DS005 주요사항보고서 · 예탁원 일정 (DAT-24, 관측 전용)

```bash
DART_API_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_kr_events --provider dart_ds005 [--days 3]   --lake-root data/lake/canonical --symbol-master data/lake/canonical [--dry-run | --commit]
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_kr_events --provider kis_ksd [--back-days 7 --ahead-days 90]   [--only dividend,sharehld-meet] --lake-root data/lake/canonical --symbol-master data/lake/canonical   --token-cache-dir data/state [--dry-run | --commit]
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 판단 권한 | 0 — 분류·호재/악재·점수 없음. 공시 게이트(STR-26)가 `source_event_kind` 로 소비할 입력 | 관측 먼저, 판단은 검증 뒤 |
| 식별 | `events.v1` 은 영구 id(`^KR-[0-9]{9}$`)만 받는다 → `--commit` 은 `--symbol-master` 필수. 판정 못 한 종목은 행 없음 + manifest `unresolved_symbols`, 사건이 있는데 하나도 판정하지 못하면 종료코드 2 | id 를 지어내면 한 종목이 두 id 를 갖는다. symbol master 컷오버 전에는 커밋되지 않는다(조용한 빈 날이 아니라 보이는 실패) |
| DS005 흐름 | `list.json` `pblntf_ty=B`(90일씩) → 보고서명 정규화(`classify_report`: 표지 `[기재정정]`·`[첨부정정]` 등 떼기, `주요사항보고서(…)` 감싸기 있으면 괄호 안·없으면 이름 전체, 공백·가운뎃점·구두점 제거) 후 DS005 36종(`REPORT_TYPES`) 또는 세부 API 없는 종류(`NO_DETAIL_TYPES`)와 **정확히** 대응(부분 문자열 금지 — `유무상증자결정` ⊃ `무상증자결정`) → (회사, 종류)마다 실행 전체에 세부 API 한 번(`bgn_de`/`end_de` = 최초접수일 — 정정판이 있으면 시작을 730일 앞당김, 첨부정정만이면 부르지 않음) → `rcept_no` 로 잇기. 둘 다 아닌 보고서명 = 이름별 건수 · 비상장 = 건수 · 미판정 종목 = DART 법인구분·회사명 | 세부 API 는 회사 단위라 전 종목 × 36 을 부르면 하루 한도를 넘는다 |
| DS005 행 | `source_id=dart_ds005` · `source_event_id`=접수번호 · `event_kind=MAJOR_REPORT` · `source_event_kind=DS005:<endpoint>` · 세부 API 없는 종류 = `DART_B:<정규화 종류명>` · payload = 목록 행 + 세부 원문(`detail`) + `detail_status` + 정정 표지. 세부는 결정의 최신 본문판 접수번호로만 온다 → 못 이은 행 = `SUPERSEDED`(비고 `정`, 이후 정정판에만 세부) · `ATTACHMENT_ONLY`(첨부정정·첨부추가) · `NOT_AVAILABLE`(DS005 세부 API 없음) · `MISSING`(그 밖). 사건은 남기고 DEGRADED, 정정 공시 = DEGRADED(원 보고서와의 연결·다른 판의 세부를 지어내지 않음) | 공시가 났다는 사실을 세부 결손 때문에 버리지 않는다 |
| DS005 시각 | 접수 **날짜**만 → `available_at_ns`=NULL · `available_date`=접수일 · `NEXT_SESSION`(DAT-11). 판정 시각 = 접수일 끝과 수신 중 이른 쪽 | 자정 위장 금지 |
| 예탁원 행 | 응답 칸 이름이 실호출 전이라 행 원문을 payload 에 그대로, 쓰는 칸은 종목코드(`sht_cd` 등 후보) 하나. `source_event_id` = `<TR>:<행 정규 JSON sha256 앞 32자>` — 같은 행 = 재관측, 바뀐 행 = 새 사건(무엇을 고쳤는지 원문이 말하지 않아 잇지 않는다). 시각 = 처음 받은 순간(`EXACT`) | 예탁원 게시 시각·행 번호를 원천이 주지 않는다 |
| 연속조회 | 예탁원은 응답 헤더 `tr_cont`(M·F = 다음 쪽)로 쪽을 넘긴다(`KisQuoteClient.get_page`, 다음 쪽 요청만 헤더 `tr_cont: N`). 2026-10-03 실측: 다음 쪽이 1쪽과 바이트까지 같았다(쪽 루프 — 공식 예제도 `CTS` 공란, 연속 키 칸은 문서에 없음). 그래서 같은 쪽이 돌아오거나 50쪽을 넘으면 창(`F_DT`~`T_DT` = 기준일 `record_date` 범위)을 둘로 나눠 다시 묻고, 하루 창도 넘치면 사유(백필 단위 FAILED). 본문 최상위에 `cts` 칸이 오면 다음 요청 `CTS` 로(미확인). `--max-calls` 예산 넘으면 사유 | 잘린 목록을 전부로 보이지 않게 |
| 병합 | 같은 원천 식별의 최신 revision 과 payload 같음 = 재관측, 다름 = 다음 revision(`supersedes`), DS005 세부가 있던 사건에 세부 없는 응답(MISSING·SUPERSEDED 등) = 유지(퇴행) | 커밋된 행은 고치지 않는다(append-only) |
| 키 | DART = `--api-key-env`(`DART_` 이름만) · KIS = `KIS_QUOTE_*` + 러너 창 거부·0.15초 간격(`kis_obs` 와 같다) | |
| VI (`kis_vi`) | `FHPST01390000` 영업일마다(앞 `--back-days` 일의 평일, 기본 7 — 재수집 = 재관측; 또는 `--from`/`--to` + `--ledger` 날짜 단위 재개 재수집) 전 종목, `tr_cont` 연속조회 + **잘림 나누기**(2026-10-04: 1.0.0 은 날짜마다 1쪽 30행에서 멈춰 정규장 VI 0행 — 마지막 쪽이 30행이면 `FID_MRKT_CLS_CODE` K/Q → `FID_DIV_CLS_CODE` 1/2 → `FID_RANK_SORT_CLS_CODE` 1/2/3 순으로 나눠 다시 묻고, 상승/하락 조각의 방향·조각 합 ⊇ 나누기 전 행을 실행 중 검증, 못 하면 그 날짜 미완; 날짜당 최대 19회 + 연속조회 쪽, 기본 상한 400회/실행; 매 쪽 응답 헤더 `tr_cont` 를 계보에) · `event_kind=VI_TRIGGER` · `source_event_id` = `<TR>:<(날짜 + 행 원문) sha256 앞 32자>`(같은 행이라도 다른 날 = 다른 사건) · 종목 칸 `mksc_shrn_iscd`(실수집) · payload = 원문 `row` + 뜻 칸 `vi`(정적/동적·발동가·기준가·괴리율·방향 UP/DOWN·발동/해제 시각·횟수, `mapping=NOT_VERIFIED` — 칸 이름은 2026-10-03 실수집 13칸, 뜻은 실수집 142행으로 맞춰 본 것만; 발동 직전가·단일가 체결가는 원천에 없음) · 시각 = 첫 수신(EXACT), `occurred_at_ns` = 영업일 + 발동 시각(KST) | 응답 칸의 뜻·나누는 입력 칸 값의 뜻을 저장소 문서로 확인하지 못했다(실행 중 검증) |
| 해외 권리 (`kis_us_rights`) | `HHDFS78330900` 유니버스 종목마다(`--universe`, 기본 패키지 US 135) `NCOD=US` · 뉴욕 날짜 앞 `--back-days` ~ 뒤 `--ahead-days` · `event_kind=CORPORATE_RIGHT` · 판정 = 유니버스의 거래소 venue · `market=US` 파티션 · 처음 5종목 연속 실패면 중단 | 기준일·지급일은 미래일 수 있어 payload 원문 칸 |

## 오픈·무료 원천 (DAT-24 후반, 관측 전용 · 가중 0)

```bash
python -m stockbot_io.jobs.ingest_open_data --source <원천> --canonical-root data/lake/canonical \
  --features-root data/lake/features --symbol-master data/lake/canonical --state-dir data/state \
  [--dry-run | --commit] [원천 인자]
# 예약 작업 = scripts/ops/data_jobs/open_data.py --phase <phase> (아래 표의 슬롯은 제안 — 등록은 운영자)
```

| 원천(``--source``) | 저장 | ``available_at`` | 이력 모양 | 키·신청 |
|---|---|---|---|---|
| ``luxalgo_mt`` (CC0 덤프) | events ``INSIDER_TRANSACTION``·``INSTITUTIONAL_HOLDING``·``CONGRESS_TRADE``·``FED_COMMUNICATION``(GLOBAL)·``FDA_APPLICATION``·``CLINICAL_TRIAL``·``GOV_CONTRACT_AWARD``·``GOV_GRANT_AWARD``·``LOBBYING_FILING`` · features ``us_shvol``·``us_wiki`` · ``MKT:US`` ``cot_*`` | 델타 파일 마지막 커밋 + 15분(수신 이하), 못 얻으면 수신 | 수집일 델타 — 최근 3일 재수집(재관측·정정 revision) | 없음 |
| ``cftc_cot`` | ``MKT:US`` ``cot_<계약>_<칸>`` | Socrata ``:updated_at``(없으면 수신) | 이력(보고일) — 최근 4주 | 없음 |
| ``sec_fsds`` | fundamentals ``sec_fsds`` | ``sub.accepted``(미 동부 → UTC, EXACT) | 분기 데이터셋 — 정정판 다른 값 = revision. ``--period`` 생략 = SEC 데이터셋 페이지의 최근 게시 분기 + ``--backfill-quarters``(기본 8) 안의 원장(``<state>/open_data/sec_quarters/sec_fsds.json``)에 없는 분기, 끝났지만 목록에 없는 분기 = 사유(미게시, 종료코드 0) | ``SEC_USER_AGENT`` |
| ``sec_nport`` | relations ``sec_nport``(ETF→구성) · features ``us_nport`` | zip ``Last-Modified``(없으면 수신) | 분기 데이터셋 — 분기 판정은 ``sec_fsds`` 와 같음(기본 거슬러 4분기). 날짜 칸 = ``DD-MON-YYYY`` | ``SEC_USER_AGENT`` |
| ``finra_shint`` | features ``us_shint`` | 파일 ``Last-Modified``(FINRA 가 올린 순간, 없으면 수신) | 결제일(월 2회) — 최근 45일. 결제일 = 공개 파티션 목록, 자료 = 공개 파일 ``cdn.finra.org/equity/otcmarket/biweekly/shrt<YYYYMMDD>.csv``(Query API 데이터 GET/POST 는 Bearer 토큰 필수 · ``sortFields`` 는 파티션 칸 EQUAL 필터 필요 — 첫 실행 HTTP 400) | 없음 |
| ``cboe`` | ``MKT:US`` ``cboe_<지수>_*``·``cboe_pc_<파일>_*`` | 수신 | 이력 CSV — 기본 최근 10일만 행, ``--backfill`` 전 구간 | 없음 |
| ``av_estimates`` | events ``EARNINGS_ESTIMATE_SNAPSHOT`` | 수신 | 스냅샷 — 내용이 바뀌면 다음 revision. 무료 = 하루 25회(문서) + 응답 본문의 초당 1회 문구(첫 실행) → 호출 2초 간격 · 초당 문구 = 5·20초 쉬고 같은 종목 다시 · 일 한도 문구 = 그 UTC 날 멈춤(기록) · 진행 기록(``<state>/open_data/av_estimates/progress.json``)으로 ``--fresh-days``(기본 7) 안에 받은 종목을 건너뛰어 다음 실행이 이어 감 | ``ALPHA_VANTAGE_API_KEY`` + 기존 예산 원장(래퍼) |
| ``hp_tnic3``·``hp_vtnic10`` | relations | zip ``Last-Modified``(없으면 수신) | 연 단위 — 기본 마지막 해, ``--min-year``(한 번 읽으며 해마다 임시 파일). 자료 항목 = readme 아닌 가장 큰 표 파일 · VTNIC = Deflate64 → ``inflate64`` | 없음(gvkey 판정은 ``--gvkey-map`` 운영자 크로스워크) |
| ``sampoq_sc`` (CC BY 4.0) | relations | max(``collected_at``, 스냅샷 ``Last-Modified``) | 월 스냅샷. 노드 판정 = Sampoq 티커 → 그 CIK 의 SEC 티커(``company_tickers_exchange.json``), 제출일(정오 ET) 기준 먼저 · 없으면 받은 순간 기준(attrs ``src_resolution``·``dst_resolution`` = ``<심볼>@FILING\|RECEIPT``) | 없음(CIK 보조 판정은 ``SEC_USER_AGENT``) |
| ``kofia`` | ``MKT:KR`` ``kofia_credit_*``·``kofia_funds_*`` | 수신 | 이력(기준일) — 최근 7일 평일, ``--backfill`` | data.go.kr 서비스키 + 15094809 활용신청(자동승인) |
| ``ksd_slb`` | features ``kr_slb_rank``·``kr_slb`` | 수신 | 순위 스냅샷(기준일) + 종목별 이력 | data.go.kr 서비스키 + 15157426 활용신청(자동승인) · ``--krx-isin`` = ``KRX_OPENAPI_KEY`` |

| 항목 | 규칙 | 이유 |
|---|---|---|
| 판단 권한 | 0 — 분류·점수·추천 없음, 원문 칸 그대로(이름만 feature 칸 규칙으로) | 관측 먼저, 판단은 검증·승격 뒤 |
| 판정 | 수집 시작 순간 한 번(Sampoq 는 제출일 → 받은 순간), 판정 못 한 종목 = 행 없음 + manifest ``unresolved_symbols``(상한 500줄 + 건수). 관계 간선은 노드가 미판정이어도 남는다(원천 식별자 이름공간 노드) | id 를 지어내지 않는다 · 이름 붙은 상대는 상장 여부와 무관한 자료 |
| 결측 | 빈 칸 = MISSING 행 · 0 = 값 · 원천이 "기본값 0" 이라 밝힌 칸의 0 = DEGRADED · 값 없는 재무 사실 = 행 아님 | 0 과 결측을 섞지 않는다 |
| 병합 | events = 같은 원천 식별 같은 payload 재관측, 다르면 revision · relations = 같은 논리 간선 같은 내용 재관측, 다르면 revision · fundamentals = 같은 논리 사실 같은 값 재관측, 나중 제출의 다른 값 = revision(앞선 공개가 뒤늦게 오면 사유만) · features = 첫 수신 | 커밋된 행은 고치지 않는다 |
| 대량 | 관계 간선은 해(파티션)마다 청크로 커밋 · 같은 릴리스 재실행은 generation 계보(``stockcore.lake_generation_lineage``)만 보고 행을 읽지 않는다(``--force-merge`` 로 다시 병합) · N-PORT 조인은 SQLite 임시 파일 · zip 은 ``<state>/open_data/<원천>/`` 캐시 → 끝나면 지움 | 수십만~수백만 행을 dict 로 들지 않는다 |
| 키 | 환경변수 **이름**만, 값은 오류·계보·manifest 에 없다(쿼리 키 원천은 호스트·경로만 문구) | |

``relations.v1`` = 새 canonical 데이터셋(``rust/stock-domain`` ``relations_schema``·``validate_relation_row``·
``relations_partition`` = ``lake/canonical/relations/source=<원천>/period=<YYYY>``, ``arrow.relations`` 계약 항목). 이 바인딩과
``lake_generation_lineage`` 는 stock-py 재설치 뒤에야 설치본 ``stockcore`` 에 생긴다.

## events 원천 계열 배치 (DAT-24c)

```bash
.venv/Scripts/python.exe -m stockbot_io.jobs.migrate_events_layout --lake-root data/lake/canonical [--dry-run | --commit]
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 배치 | ``lake/canonical/events/market=<KR\|US\|GLOBAL>/source=<원천 계열>/period=<YYYY>`` — 계열 = ``source_id``, 한 덤프가 여러 독립 피드를 싣는 원천(``luxalgo_mt``)만 ``<source_id>_<event_kind 소문자>``(Rust ``events_source_family``·``EVENTS_PER_KIND_SOURCES``). Python 은 ``stockcore.canonical_partition("events", 날짜, market=, source_id=, event_kind=)`` 하나로만 짓는다(``events_layout.partition_of``) | 옛 ``market/period`` 는 한 시장·해 파티션에 모든 원천이 쓰여, 13F 처럼 원천이 커질수록 매 커밋이 그해 전체를 읽고 다시 썼다. 한 수집기의 커밋 = 자기 계열의 해 |
| 기간 | 가용 날짜의 해 그대로(월로 쪼개지 않는다) | 정정 병합은 자기 파티션의 revision 만 본다 — 기간 경계마다 다시 온 정정이 원 판본을 못 찾는다 |
| 소비자 | 쓰기 = ``ingest_kr_events``·``ingest_events``(SEC)·``ingest_open_data``·``backfill_corporate_actions`` · 읽기 = ``commit_corporate_actions``(기업행위 4계열만). Rust 러너 공시 게이트는 events 를 읽지 않는다(``acc_inputs.v1`` 스냅샷 — `rust/stock-host/src/composition/disclosure.rs`) · 데스크·surface 도 읽지 않는다 | |
| 이관 | 옛 파티션의 현재 generation 행을 **그대로**(``event_id``·``revision``·``supersedes``·가용 시각) 새 파티션에 커밋. 옛 파티션은 지우지도 고치지도 않는다(모든 generation·``CURRENT`` — pin·재생 보존). 새 계보 = ``events_layout_migration:v1:<옛 파티션>@gen<g>``. 기록 = ``events/_layout_migration.v1.json``(옛 파티션 → 이관한 generation·행 수·새 파티션) | 세대 보존 · 원천 계보는 옛 manifest 에 있다 |
| 멱등 | 기록된 generation 그대로면 읽지도 않는다 · 같은 ``event_id`` 같은 내용 = 건너뜀(더할 행 없으면 커밋 없음) · 옛 파티션이 다시 커지면 그 generation 을 다시(늘어난 행만) · 같은 ``event_id`` 다른 내용 = 충돌, 그 옛 파티션 기록 안 함(종료코드 2) | |
| 멈춤 | 이관 전(옛 파티션에 기록과 다른 generation)이면 events 를 쓰는·읽는 job 이 **원천을 부르기 전에** 종료코드 3 + ``이관 필요`` 사유 | 새 배치에 옛 행이 없는 채로 병합하면 이미 있는 사건이 revision 0 으로 다시 들어간다 |

## 과거 깊이: KR 2010~ 일봉 · 상장폐지 종목 편입 · US 2010~ (DAT-6 · DAT-17 IN-0086)

```bash
# 1) KR 보드 이력(원가, 날마다 보드 둘 = 호출 둘, 이미 표지가 있는 날은 호출 0)
.venv/Scripts/python.exe scripts/ops/backfill_krx_board.py --lake-root data/lake/canonical --state-dir data/state   --env-file env/trade.env --from 2010-01-04 --to 2024-07-31 --continue-on-error --malformed-as-missing --probe-holidays
# 2) 신원 증거(월초 종목기본정보, ≈404 호출)
.venv/Scripts/python.exe -m stockbot_io.jobs.collect_kr_listing_history --env-file env/trade.env   --out data/state/symbol_master/kr_listing_history.json
# 3) symbol master: 보드에 나온 모든 증권 → id·창(상장·폐지·재상장) — 기본 dry-run
rust/target/release/stock-migrate symbols history --market KR --lake-root data/lake/canonical   --listing-history data/state/symbol_master/kr_listing_history.json --out <보고 폴더> [--apply --approval-file <owner 승인 파일>]
# 4) US 러너 유니버스 + SPY 2010~ (Tiingo 무료, 시간 50 → 쉼 75초)
.venv/Scripts/python.exe scripts/ops/backfill_us_history.py --lake-root data/lake/canonical --state-dir data/state   --env-file env/trade.env
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 생존편향 | 그날 KRX 보드 = 그날 상장된 모든 종목(정지 종목은 체결 없음 표지). `symbols history` 는 보드 전체 표지가 있는 세션에서 6세션 넘게 연달아 안 보이면 구간을 끊고, 끝에서 그렇게 사라지면 상장폐지(`DELISTED`, 창 끝 = 마지막 세션 다음 날 00:00 KST) | 오늘 유니버스로만 만든 master 는 과거의 폐지 종목을 `UNKNOWN` 으로 답한다(IN-0086) |
| 신원 | 같은 코드의 두 구간 = 문서의 ISIN 이 같으면 한 id(`RELISTED`), 다르면 두 id(코드 재사용). 문서가 없으면 구간마다 따로(합치지 않는다). 기존 id·사건은 고치지 않고, 창이 구간보다 늦게 열린 기존 id 는 `MAPPING_CORRECTED` 로 앞당긴다 | 영구 id 는 되돌릴 수 없다 — 잘못 합치기보다 따로 둔다 |
| 클래스 | 증권구분 `주권` = `STOCK`, 그 밖(리츠·인프라펀드·외국주권·DR …) = 미상(클래스 행 없음) | SYM-2: 클래스 없는 id 는 미상, "아마 주식" 아님 |
| US | Tiingo 원가를 lake 의 그 종목 **첫 봉 앞만**, 지난달 KIS 원가와 종가 일치율 99 % 이상인 종목만 | 이관분·KIS 이력 사이를 다른 원천으로 메우지 않는다 · 백업 원천 파리티(providers-backup §3) |

## symbol master 상장일 revision (DAT-24 선행)

```bash
KRX_OPENAPI_KEY=… .venv/Scripts/python.exe -m stockbot_io.jobs.collect_listing_dates --provider krx \
  --out data/state/symbol_master/listing_dates.KR.krx.json [--bas-dd YYYYMMDD]
KIS_QUOTE_…=… .venv/Scripts/python.exe -m stockbot_io.jobs.collect_listing_dates --provider kis \
  --universe data/state/kis_sector_master.json --token-cache-dir data/state \
  --out data/state/symbol_master/listing_dates.KR.kis.json
rust/target/release/stock-migrate symbols listing-dates --from <문서> --market KR \
  --lake-root data/lake/canonical --out <보고 폴더> [--apply --approval-file <owner 승인 파일>]
```

| 항목 | 규칙 | 이유 |
|---|---|---|
| 왜 | 부트스트랩(2026-10-03)은 유니버스 스냅샷 순간에 창을 열었다(파일에 상장일 없음) → 그 전 시각의 공시·봉은 `UNKNOWN`(10-01·10-02 DS005 접수분 전부). resolver 는 사건 시각으로 묻는 계약이라 "지금 상장 + 같은 티커"로 바꾸지 않는다 | 이름이 바뀐·재사용된 티커의 과거 사건이 오늘의 주인에게 붙는다 |
| 반영 | `stock-migrate symbols listing-dates` — 티커마다 `MAPPING_CORRECTED`(같은 id·venue·티커, `valid_from` = 상장일 00:00 KST, `supersedes` = 부트스트랩 사건). id 를 새로 만들지 않는다. 기본 dry-run(보고서), `--apply` = owner 승인 파일 | ledger 는 추가만 — 정정은 새 사건(`stock-symbol` event model) |
| KR 만 | KRX 단축코드는 그 증권의 평생 코드(ISIN 가운데), 두 보드가 master 에서 한 venue(`KRX`). US 는 거부 — 티커가 바뀌고 재사용돼(FB→META) 상장일까지 거슬러 열면 다른 증권의 과거가 이 id 로 간다(티커 이력 원천 없음) | |
| 건너뜀 | 판정 안 됨 · 같은 티커/같은 증권의 다른 창이 사이에 있음 · 상장일이 문서 시각 뒤 · 이미 그 날 이전부터 열림(재실행 = `already_open`) → 보고서 `skipped`·종료코드 1 | 지어내지 않는다 |
| 원천 | `krx` = 기준일 하나에 두 보드(2호출, 1차 원천, 서비스 이용 신청 필요, 보드 이전 종목은 이전일) · `kis` = 종목마다 `CTPF1002R`(≈2,700호출 · 0.15초 · 러너 창 밖), 보드 이전(폐지 뒤 7일 안 다른 보드 상장)은 앞 보드 상장일. **응답 칸 이름은 실호출 전**(`LIST_DD`·`ISU_SRT_CD` · `scts_mket_lstg_dt`·`kosdaq_mket_lstg_dt` = 명세 표기) | |
| 문서 | `symbol_listing_dates.v1` = `schema_version·market·source_id·source_revision(수신일:행 sha16 — 같은 상장일 집합 = 같은 revision)·fetched_at_utc·rows[{symbol,venue,listing_date}]·skipped·source_revisions`, 원자 교체 | Rust 쪽 `deny_unknown_fields` |

## 상태 파일 생산자 — 지분 공시 · 꿀종목 입력 (2026-09-27)

lake 가 아니라 **원자 교체되는 JSON 한 파일**을 쓰는 job 두 개(`jobs/_state_job.py` 공통: `--env-file` 에서 필요한
이름만 · OS 잠금 한 실행 · `<state>/logs/<job>/<UTC 날짜>.log` · 종료코드 0/1/2/3). 레포 venv 밖(`C:\stock\venv-desk`,
`PYTHONPATH=<repo>\python;<repo>`)에서 돈다. 판단 권한 없음.

```bash
# 지분 변동(데스크 이벤트 레이더 지분 행): KR = DART 지분공시 + elestock·majorstock, US = EDGAR Form 4·13D/13G
python -m stockbot_io.jobs.ingest_ownership --market KR|US --state-dir data/state --env-file env/trade.env [--days 30]
#   → data/state/ownership_events/<MARKET>.ownership_events.v1.json   (이름: DART_API_KEY · SEC_USER_AGENT)

# 꿀종목(STRATEGY §3-2) 입력 스냅샷(러너가 HIDDEN_GEM.GRADE 를 판정): KR = DART 재무·자사주·내부자·실적 + KIS 수급·투자의견,
# US = SEC companyfacts · Form 4 · 8-K 2.02 (그 밖 UNSUPPORTED + 필요한 원천)
python -m stockbot_io.jobs.ingest_acc_inputs --market KR|US --state-dir data/state --env-file env/trade.env
#   → data/state/acc_inputs/<MARKET>/<as_of>.<produced_ns>.acc_inputs.v1.json   (이름: DART_API_KEY + KIS_QUOTE_* · SEC_USER_AGENT)
```

권장 일정(각 시장 현지): 지분 KR 12:10·19:10 KST, US 08:00·22:30 ET · 꿀종목 입력 KR 19:30 KST(DART 접수 마감·수급 확정 뒤),
US 06:30 ET(개장 전). 러너는 스냅샷의 `produced_at_ns` + 120초 뒤부터 그 파일로 판정한다. 공시 목록·재무제표·자사주 세부·
수급 이력은 `<state>/{ownership_events,acc_inputs}/cache/` 에 캐시(닫힌 날·접수번호 단위) — 첫 실행만 무겁다(KR 재무제표
수천 호출 · DART 하루 한도 2만). DART 전체 재무제표·자사주 결정·지분 세부의 필드 이름과 금액 열의 뜻은 개발가이드 표기에 따른
가정이다 — 라이브 프로브로 확인(모듈 문서).

## 알려진 한계

- `bars.v1` 에는 NO_TRADE 열이 없다. 체결 없음·결손은 generation 계보 표지(`coverage:`·`bar-status:`)로
  남는다 — 행과 같은 커밋이지만 행 단위 PIT 는 없다(표지의 수신 시각 = 그 표지가 처음 들어간 세대의 커밋
  시각). Rust reader(`stock-host` `lake_daily.rs`)는 아직 표지를 읽지 않는다.
- `stock-migrate` 이관분(`bars.v1`, 레거시 차트 시리즈)은 **수정주가**(`adjusted: true` 만 이관)이고 이 job 의
  KRX·KIS 일봉은 **원가**다. 이관 이후 기업행위(분할·병합)가 생기면 한 종목의 이력에 두 뜻이 이어 붙는다 —
  조정 계수 계층(IMP-50 §14)이 생기기 전까지 그 종목은 운영자가 확인해야 한다.
- job 은 거래일 여부를 판단하지 않는다. KRX 는 휴장일·미발행·인증 문제를 모두 0행으로 주므로 0행은
  기본적으로 실패(종료코드 2)이고, 호출자가 `--allow-empty` 로 예상을 선언해야 정상 종료다. 거래일 선택은
  `scripts/ops/ingest_daily.py`(`exchange_calendars` XKRX·XNYS)가 한다.
- intraday(분봉) 버킷 파티션은 `stockcore.lake_commit_bars(buckets=...)` 로 열려 있으나 이
  job 은 D1 만 수집한다. 저빈도 tf 에 `buckets` 를 주면 `ValueError` 다(기간 파티션은 이미
  경계가 잡혀 있다).
- 월 파티션은 커밋마다 **그 달 전체를 다시 쓴다**(세대 = 스냅샷). 전 종목 한 달이면 약
  8,500 × 21 ≈ 18만 행이고, 매 거래일 read-back + 재작성 비용이 그만큼 늘어난다. 실측 =
  하루 77ms, 월 누적 재작성 30.7 MiB/월(`docs/research/2026-09-21-lake-partition-bench/`).
  디스크 잔류는 커밋 뒤 gc 가 지운다.

## 검증

### 날짜별 세션 달력 export

`python -m stockbot_io.jobs.export_calendar --start YYYY-MM-DD --end YYYY-MM-DD
--output <calendar.json>`은 deploy 달력 입력을 원자적으로 생산한다. 실행 환경은 저장소 venv와
dated-calendar 바인딩이 있는 `stockcore` artifact다. Rust 규칙 달력과 설치된 거래소 달력의
US 정규장 시각을 대조하고 기존 KR 실측 휴장을 보존한다. 자동 활성화·operator 수정은 하지 않는다.

KR 특별 개장/마감이 범위에 있으면 `--kr-phase-hours <json> --phase-revision <source-version>`이
필요하다. JSON은 날짜별 `pre_open/open_auction/regular_open/close_auction/after_hours/closed/
session_complete`의 현지 자정 이후 정수 분이다. 전체 시각표를 Rust에서 검증하고 정규장
open/complete를 거래소 달력과 대조한다. 경매·장외 시각을 정규장 시각 두 개로 추정하지 않으며,
원천 미지정·불일치·미지원 binding은 출력 교체 전에 거부한다. 수능일 원천은 아래 인용 표가 갖는다.

`--kr-standard-grid-through YYYY-MM-DD` = 그 날까지의 KR 특별 개장일 중 인용 표에 없는 날(XKRX 신년 첫
거래일 10:00 — 2023 이전; 2024~2026 은 아래 인용 표)은 시각표 없이 표준 09:00 격자로 쓰고 `source_revisions.kr_standard_grid_days` 에
남긴다. 그 뒤의 특별일(2027-01-04)은 여전히 원천 시각표가 필요하다 — 날짜는 운영자의 진술이지 기본값이
아니다. D1 lake 는 이 날짜에 기대지 않는다: 러너는 일봉 행을 라벨과 무관하게 **세션 날짜의 봉**으로 읽고
(`lake_daily.rs` "The session, not the label", DAT-6 — 보드 2010~2024 의 10:00 행도 이관·이후 수집의 09:00 행도),
개장과 다른 라벨은 수만 센다. 표준 격자가 그날 틀리는 것은 장중 단계(개장·경매·마감)뿐이다.
거래소 달력(exchange_calendars 4.13.2 XKRX)의 특별 개장 = 해마다 첫 거래일 10:00(2009~2027) + 수능일
10:00~16:30 은 **2009~2020 만**(2021~2025 수능일은 09:00~15:30 정규로 들어 있다).

출처 인용 특별일 표 `normalize/kr_special_sessions.v1.json`(기본으로 읽음, 플래그 없음): 원천이 시각을 진술한
날만 `sessions` 에 둔다 — 현재 수능일 2017~2025(KRX 보도자료 "대학수학능력시험일(…) 증권시장 등 거래시간 임시
변경", open.krx.co.kr 보도자료 게시판 `noti_no` + 첨부 sha256). 시각표 = 정규장 10:00~16:30 · 장후 시간외
16:40(진술) + 표준 08:00/08:50/15:20 을 진술된 "정규시장 및 장개시전 시간외시장 1시간 순연"으로 옮긴
09:00/09:50/16:20 · 20:00 불변(필드별 근거 = 파일 `phase_rule`). 그날은 표가 표준 격자보다 우선하고, 거래소
달력은 같은 시각이거나 그날을 모르는 표준(09:00~15:30)이어야 한다(제3의 값 = 거부). `--kr-phase-hours` 가 같은
날을 다르게 주면 거부. 날짜만 공표되고 시각이 미공표인 날(`pending`)은 표준 시각 그대로 두고
`source_revisions.kr_special_sessions.pending` 에 남긴다 — deploy 가 다가오는 날을 경고한다.
잠정 행(`provisional`, 대표님 결정 2026-10-04): 2026-11-19(2027학년도 수능, 교육부 2026-03-31)는 KRX 시각
미공표지만 표준 시각이면 09:00~10:00 을 정규장으로 돌리므로, 인용된 수능일 2017~2025 전부(`basis` = 그 행들,
`basis_noti_no` = KRX 게시판 23220·23231·23240·23774·24313·24853·25407·25968·2023110201·2024103104·2025103001)의
정규장 10:00~16:30 을 `[U]` 로 둔다. 필드별 출처(`fields`): 개장·완료 = `pattern [U]`, 시가·종가 동시호가
09:50·16:20 = `derived [U]`(정규장 1시간 이동이 요구하는 것만), 장전 08:00·장후 시작 16:30·종료 20:00 = `unknown`
(런타임 표가 분을 요구해서 둔 자리값 — 장후는 완료가 허용하는 가장 이른 분; 2026-09-14 KRX 애프터마켓 개설로
바뀐 장후 시각이라 작년 16:40 을 복사하지 않음). 로더 검증: 같은 날짜의 인용 행과 공존 = 거부(인용 행이 대체),
`[U]` 표시·기준 행·게시판 번호·필드 라벨 필수, pattern/derived 값 = 모든 기준 행의 값. export 는 표를 인용
행처럼 쓰고 `kr_provisional_days`(최상위)·`source_revisions.kr_special_sessions.provisional` 에 남긴다 → deploy 가
boot 달력 `calendar.kr.provisional_days` 로 싣고 다가오는 날을 "provisional special session (KRX not yet
announced)" 로 경고, 데스크 세션 칩(`ui.market_session.v1`)은 `special.provisional = true`·"잠정 특별 장시간"
문구. 공용 세션 원천(수집 라벨·마감 전 가드)도 10:00~16:30 을 쓴다. KRX 보도가 나오면 `sessions` 로 옮기고 잠정
행을 지운 뒤 다시 export 한다. 파일에 없는 날은 그대로다.
2017-11-16(수능 전날 밤 연기)은 KRX 2017-11-15 보도 "11월 16일 증권시장 등 10시 개장"대로 10:00 개장 — 11-23 과
둘 다 맞다.

신년 첫 거래일 2024-01-02 · 2025-01-02 · 2026-01-02 (`kind: first_session`): KRX 보도자료 "연말 시장운영 일정 및
연초 개장일(1.2) 매매거래시간 안내"(noti_no 2023121402 · 2024121701 · 2025121801, 첨부 HWP/PDF sha256) — 정규장
"개장시각만 1시간 연기(종료시각은 현행과 동일)" 10:00~15:30, 장개시전 시간외 "1시간 순연", 장종료후 시간외 "현행과
동일". 시각표 = 09:00/09:50/10:00/15:20/15:40/20:00 · 완료 15:30(필드별 근거 = 파일 `phase_rule_first_session`;
2026-01-02 는 NXT 공지 31: 프리마켓 미운영 · 메인 10:00:30~15:20 · 애프터 15:40~20:00 불변). 거래소 달력도 이미
10:00~15:30 이라 값이 같다(대조 = 일치). 2023 이전 첫 거래일은 표에 없어 격자로 남는다.

같은 표를 공용 세션 원천 `stockbot.shared.calendar_sessions` 가 읽는다(로더 = `load_kr_special_sessions`, 사본
없음): `session_bounds_ns`·`exchange_sessions`·`session_close_on_or_before_ns` 의 KR 값 = 표의 정규 개장·완료
(그 위에 수집기 라벨 `normalize.bars.session_open_ns`·마감 전 가드가 선다). 거래소 달력 자체의 값은
`exchange_bounds_ns` — export 가 대조에 쓴다. 표와 거래소 달력이 제3의 값으로 다르면 공용 원천도 거부한다.
결과: 2021~2025 수능일의 새 수집 라벨은 10:00(보드 2017~2020 행과 같음) — 기존 09:00 행은 그대로이고 러너는
세션 날짜로 읽는다(개장 밖 라벨로 셈).

KRX 애프터마켓(2026-09-14~, 16:00~20:00 접속매매 — KRX 보도자료 2026-09-09 "주식시장 애프터마켓 개설(9.14)",
noti_no 260915744; 시간외단일가 16:00~18:00 폐지)은 표준 KR 표의 15:40~20:00 `AFTER_HOURS`(Python
`nxt_after`) 안에 든다 — 달력 상태는 정규장도 장 닫힘도 아니다(정규 전용 리샘플은 빼고, 체결 모델은 정규
호가창 체결이 생기지 않도록 일부러 Closed 단계로 읽는다 — `execution/market_feed.rs::phase_of`). 러너는 정규장만
거래한다.

시대: 2016-07-29 까지 KR 정규장은 09:00~15:00(KRX 2016-07-28 배포 "매매거래시간 연장에 따른 투자자 유의사항
안내": 2016-08-01 부터 15:30). exchange_calendars 는 이를 15:00 으로 갖지만 Rust 규칙 달력의 KR 표는 하나(15:30)라,
그 앞 세션은 `--kr-standard-grid-through` 아래에서만 export 되고 `kr_standard_grid_days` 에 남는다(완료 시각
30분 늦음 — 과거 일봉 수신은 훨씬 뒤라 PIT 거부 없음). 시대별 시각표는 7경계 원천이 시대마다 필요해 넣지 않았다.

### Provider 검증

```bash
.venv/Scripts/python.exe -m pytest tests/unit/test_stockbot_io_*.py -q
.venv/Scripts/ruff.exe check python/
```

실 KRX 호출은 테스트에 없다 — 전부 `httpx.MockTransport` 오프라인이다.
