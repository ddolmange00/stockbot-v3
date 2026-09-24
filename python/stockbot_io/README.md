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
| 키는 env **이름**으로만 | `--api-key-env` 가 지목한 환경변수만 읽는다. env 파일 로드 없음, 값 로그 없음 |

## 구조

```text
providers/base.py            ProviderAdapter Protocol · RawRequest/RawBatch/RawPayload · 계보(source_revisions)
providers/kis.py             KIS 시세 전용 REST 클라이언트(quote-split 키 · 시세 경로/TR 만 · 레거시와 같은 토큰 캐시)
providers/kr/krx_daily.py    KRX Open API 일봉(sto/stk_bydd_trd · sto/ksq_bydd_trd)
providers/kr/kis_market_context.py  KIS 국내 시장 맥락 feature(거래일 판정 · 시장 폭 · 장중 현재값 · 지수·채권 ETF 일봉 · 장전 예상)
providers/kr/ecos_rates.py   한국은행 ECOS 시장금리 일별(국고채 3년 · 회사채 3년 AA-·BBB-) — 정크본드 금리차 원자료
providers/kr/krx_market_context.py  KRX Open API 시장 맥락(옵션 일별 → KOSPI200 정규장 풋·콜 · 유가증권 일별 → 종가 기준 KOSPI 상승·하락 종목 수)
providers/us/cnn_fear_greed.py      CNN Fear & Greed 지수 · 구성 7지표 feature
normalize/bars.py            bars 14 열 계약(정수 틱 + price_scale · ts_ns = 개장 · PIT) + 기간 파티션 병합
normalize/features.py        features.v1 12열 행 부품(kind 별 값 열 · MISSING 표기) + 수·개수 파서
jobs/ingest_bars.py          one-shot CLI
derive/kr_fear_greed.py      KOSPI 공포·탐욕 산출(lake 일봉 이력 + 이번 실행의 장중 값 → 실시간 · 일별 지수와 지표 점수)
jobs/ingest_market_context.py  시장 맥락 one-shot CLI(KIS·CNN → lake features, `--derive` 산출 포함, 병합 = 첫 수신 유지)
manifest.py                  ingest_job.v1 job manifest (atomic write) + 커밋 뒤 gc(job 공통)
```

## 실행

```bash
KRX_OPENAPI_KEY=<키> .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_bars \
  --provider krx --market KR --date 2026-09-19 --lake-root data/lake/canonical [--dry-run] \
  [--symbols 005930,000660] [--api-key-env KRX_OPENAPI_KEY] [--allow-empty]   [--symbol-master data/lake/canonical] [--symbol-provider kis] \
  [--pin-authority-db <data/state/runtime.sqlite>] \
  [--pin-evidence <current-evidence.json> --pin-binding-sha256 <trusted-current-digest>] \
  [--pin-registry <producer-export.json>] [--gc-grace-hours 24] [--no-gc]
```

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
| `instrument_id` | 기본 = KRX 단축코드 6자리 **원문 그대로**. `--symbol-master <lake-root>` 를 주면 커밋된 symbol master(S8 E-5b)가 판정한 불투명 영구 id | 오늘 디스크의 모든 세대가 raw 표기라 기본을 바꾸지 않는다. 컷오버는 명시적인 세대 마이그레이션 한 번이어야 한다(GPT-PROPOSAL-0003 §1) |
| 판정 실패 심볼 | `--symbol-master` 판정이 UNKNOWN·AMBIGUOUS 인 심볼은 **커밋에서 빠지고** manifest `unresolved_symbols` 에 사유와 함께 남는다. 남은 행이 0 이면 종료코드 2 이고 사유가 그렇게 말한다 | 파서가 id 를 지어내면 한 종목이 영구 id 두 개를 갖는다. 판정은 봉마다 그 봉의 `ts_ns` 로 한다 — 지금 시각으로 물으면 이름이 바뀐 종목의 과거 봉이 오늘의 주인에게 붙는다 |
| `id_scheme` | manifest 에 `raw`/`canonical`, generation 계보에 `id-scheme:<표기>`. 커밋된 세대의 표기와 이번 실행의 표기가 다르면 **합치지 않고 종료코드 3** | 기간 파티션은 누적 커밋이라 기존 행과 이번 행이 한 세대에 들어간다. 표기가 다르면 그 세대가 provider 심볼과 영구 id 를 동시에 갖고, 둘은 생긴 게 같고 뜻이 달라 나중 reader 가 구분할 수 없다. 컷오버는 명시적인 세대 마이그레이션 한 번이지 옵션 바뀐 재실행이 아니다 |
| `ts_ns` | 거래일 정규장 개장(KR 09:00 KST) | 봉 라벨 = 구간 시작. 날짜만 아는 값을 00:00 으로 찍는 것은 금지(IMP-50 §13). 상수는 `rust/stock-data/src/calendar/session.rs::KR_CONTINUOUS_OPEN` 과 같다 |
| `pit_available_at_ns` | **응답 수신 완료 시각** | 일봉은 장 마감 후 발행된다. 거래일 00:00 도 개장 시각도 "알려진 순간"이 아니다 |
| `price_scale` | 원문 문자열의 소수 자릿수를 `Decimal` 로 정확히 센 값(행 단위) | float 를 거치면 반올림 출처를 증명할 수 없다. KRX 일봉은 정수 원이라 실측 0 |
| `quality` | 거래대금(`ACC_TRDVAL`) 결손 = `DEGRADED`, 그 외 `HEALTHY` | 결손을 0 으로 쓰지 않는다 |
| 체결 없는 종목 | 가격 4개가 모두 0 + 거래량 0 = **커밋 제외**, manifest `no_trade_symbols` 에 기록 | KRX 는 미거래를 가격 0 으로 준다. 0 은 가격이 아니라 부재이고 bars 가격 열은 non-nullable 이다. 일부만 0 이거나 거래량이 있는데 0 이면 손상된 원문이라 오류 |
| `source_revisions` | `krx_openapi:<date>:<endpoint>:<응답 sha256>` 정렬 | 계보는 lake 가 재시도에서 **순서까지** 정확 비교한다. 응답에서 기계적으로 유도돼야 재실행이 멱등하다 |
| 파티션 | `stockcore.bars_partition` 이 준 것 그대로 — `D1` 은 거래일이 아니라 **한 달**(`market=KR/tf=D1/period=2026-09`) | 기간 절삭은 `stock_domain::lake::bars_period` 단일 지점. Python 이 `date[:7]` 을 하면 같은 규칙이 두 곳에 생긴다 |
| 커밋 내용 | 기존 세대를 read-back 해 이번 행과 합친 **전체 스냅샷** | lake 세대는 델타가 아니다. 같은 달 둘째 날을 이번 행만으로 커밋하면 첫째 날 행이 사라진다 |
| `source_revisions` 합집합 | 기존 세대의 계보 ∪ 이번 응답의 계보 | 한 세대의 행이 여러 실행에서 왔으므로 출처도 전부 남아야 하고, lake 의 재시도 검증이 계보를 정확 비교한다 |
| 이미 커밋된 봉과 값 충돌 | `BarConflictError` → 종료코드 3 | 누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지 않는다. 이 검사가 조용한 덮어쓰기를 막는 유일한 지점이고, 정정은 `revision` 을 올린 새 행이다 |
| `expected_prev` | 새 파티션 0 · 새 행 없음(재실행) `CURRENT - 1` · 새 행 있음(누적) `CURRENT` | 재실행은 lake 의 멱등 경로로 들어가 같은 generation 을 돌려받고, 누적은 CAS 로 다음 세대를 발행한다. `rust/stock-migrate/src/bars.rs` 이관기와 같은 규칙 |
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
| 산출 | `--derive kr_fear_greed` = lake 의 `MKT:KR` 36개월 + 이번 실행 행으로 KOSPI 공포·탐욕 7지표(방법 = `derive/kr_fear_greed.py` 설명, 판본 2.1.0) — 같은 커밋. 일별 행은 늦는 일별 원자료(KRX·ECOS)를 최근 5거래일 + 하루까지 기다리고, KRX 원자료가 시작되기 전 거래일은 쓰지 않는다 | 과거 창은 lake 가 정본, 장중 점수는 이번 실행의 현재값으로만. 일별 행은 한 번 쓰면 다시 쓰지 않으므로 수집 순서가 구성을 바꾸지 않게 |
| 병합 | 지금 generation 을 읽어 합친다 — 같은 키 같은 값 = 재관측(버림), 같은 키 다른 값 = 첫 수신 유지 + manifest `skipped`. 추가 0행이면 커밋·새 generation 없음(manifest `committed` false, `rows` = 새로 들어간 행 수) | 한 커밋 = 그 달 전체 스냅샷이고 바인딩은 추가만 허용한다 |
| 계보 | 파티션 generation 의 `source_revisions` = 기존 계보 ∪ 이번 실행에서 **그 파티션 행을 만든** 응답의 계보(응답 묶음 단위), 실행 전체 계보는 job manifest | 한 해 채움(KRX 725거래일 ≈ 응답 1,500개)의 계보가 모든 달 파티션에, 이어서 5분 커밋마다 따라붙지 않게 |
| 여러 묶음 | `--set` 여러 개 = 한 프로세스 · 파티션당 한 커밋 — 한 묶음이 실패하면 그 실행 전체가 실패한다 | 묶음끼리 CAS 경쟁하지 않는다. KR 파티션에 쓰는 실행(kis 묶음들 · krx · ecos)끼리는 시각을 겹치지 않게 둔다(겹치면 한쪽 커밋이 generation 경합으로 실패하고, 그 실행 행은 다음 실행이 다시 받는다) |
| 루트 | `--lake-root` 가 `…/lake/features` 가 아니면 종료코드 3 | canonical 루트 아래나 lake 밖에 `features` 가 생기는 것을 막는다 |

## 알려진 한계

- `bars.v1` 에는 NO_TRADE 열이 없다. 체결 없는 종목은 **행 자체가 없음**으로만 표현되고, 그
  종목 목록은 job manifest 에만 남는다(IMP-50 §8 의 NO_TRADE ↔ MISSING 구분은 스키마 확장 대기).
- 거래일 여부를 판단하지 않는다. KRX 는 휴장일·미발행·인증 문제를 모두 0행으로 주므로 0행은
  기본적으로 실패(종료코드 2)이고, 호출자가 `--allow-empty` 로 예상을 선언해야 정상 종료다.
- intraday(분봉) 버킷 파티션은 `stockcore.lake_commit_bars(buckets=...)` 로 열려 있으나 이
  job 은 D1 만 수집한다. 저빈도 tf 에 `buckets` 를 주면 `ValueError` 다(기간 파티션은 이미
  경계가 잡혀 있다).
- 월 파티션은 커밋마다 **그 달 전체를 다시 쓴다**(세대 = 스냅샷). 전 종목 한 달이면 약
  8,500 × 21 ≈ 18만 행이고, 매 거래일 read-back + 재작성 비용이 그만큼 늘어난다. 실측 =
  하루 77ms, 월 누적 재작성 30.7 MiB/월(`docs/research/2026-09-21-lake-partition-bench/`).
  디스크 잔류는 커밋 뒤 gc 가 지운다.

## 검증

```bash
.venv/Scripts/python.exe -m pytest tests/unit/test_stockbot_io_*.py -q
.venv/Scripts/ruff.exe check python/
```

실 KRX 호출은 테스트에 없다 — 전부 `httpx.MockTransport` 오프라인이다.
