# IMP-50-DATA — DATA PLANE 구현 사양

## 목적

외부 provider와 live feed를 canonical data contract로 정규화하고, Arrow/Parquet/PIT/revision을 단일 규칙으로 운영한다.

## 1. Python provider package

권장:

    python/stockbot_io/
      providers/
        kr/
          dart.py
          krx.py
          kis_reference.py
        us/
          sec.py
          finnhub.py
          massive.py
      normalize/
      semantic/
      integrations/

provider process는 전략 package를 import하지 않는다.

## 2. Provider adapter

Python 예시:

    class ProviderAdapter(Protocol):
        provider_id: str
        version: str

        async def fetch(self, request: RawRequest) -> RawBatch: ...
        def normalize(self, raw: RawBatch) -> pa.RecordBatch: ...

normalize output에는:
- instrument_id
- occurred_at
- available_at
- ingested_at
- source_id
- source_revision
- quality
- canonical fields

## 3. Provider Registry

예:

    {
      "capability": "FUNDAMENTALS.EPS_TTM",
      "primary": "SEC_XBRL",
      "fallback": ["FINNHUB"],
      "semantic_equivalence": "PARTIAL",
      "timestamp_semantics": "filing_acceptance",
      "revision_policy": "append_revision",
      "unit": "USD_PER_SHARE",
      "retention": "provider_contract_v3"
    }

fallback을 값이 있다는 이유만으로 자동 동등 취급 금지.

## 4. raw immutable

    data/lake/raw/
      provider=SEC/
        ingest_date=2026-09-20/
          batch-<uuid>.json.gz

raw는 수정하지 않는다.
correction/backfill은 새 raw generation.

## 5. canonical Parquet write

Rust pseudo:

    pub fn commit_partition(
        tmp_dir: &Path,
        final_dir: &Path,
        batch: RecordBatch,
        schema_version: &str,
    ) -> Result<GenerationManifest, DataError> {
        // 1. write temp file
        // 2. close writer
        // 3. fsync file + directory
        // 4. checksum
        // 5. validate row_count/schema/key uniqueness
        // 6. write generation manifest temp
        // 7. atomic rename/swap manifest
        // 8. only then visible
    }

reader는 directory glob 전체가 아니라 committed manifest file list만 읽는다.

## 6. manifest

    {
      "dataset": "bars",
      "partition": "market=KR/tf=D1/date=2026-09-20",
      "generation": 42,
      "schema_version": "bars.v2",
      "files": [
        {"path":"part-0000.parquet","sha256":"...","rows":8500}
      ],
      "committed_at":"...",
      "source_revisions":["..."]
    }

## 7. compaction

`fundamental_periods` 원 근거 이행(10-02): v1 schema와 기존 generation은 유지한다. 원 SEC 계정별 flow/KR 현금흐름 차감 receipt가 있는 새 snapshot은 v2를 등록·사용하며, `flow_receipt`/`cash_flow_derivation`의 canonical UTF-8와 각각의 SHA256을 nullable 압축 Parquet 열에 저장한다. 수치 계산 열은 기존대로 유지하며 개별 JSON 파일을 늘리지 않는다. 혼합 snapshot의 과거 v1 행은 원 근거 부재 그대로이며 Rust reader는 두 schema를 읽는다. SQLite는 기존 행을 수정하지 않는 additive 열 추가, native reader는 read-only와 구 열 부재를 지원한다. 새 작성/읽기에서 hash·period 정체성·원 수치를 대조하고 KR 누적 차분을 재생한다. source receipt는 provider 진위나 시스템 available_at의 증명으로 쓰지 않는다.

old generation + deltas -> new generation.
`analysis_universe` 밸류 입력 이행(10-02): v1 계약/세대는 유지하고 v2는 nullable `valuation_input_receipt`/`valuation_input_sha256`/`valuation_bps_shares`/`valuation_bps_shares_basis` 네 열만 추가한다. 원 receipt는 실제 계산 분기에서 캡처한 원 값/기간/범위/통화/단위/가격·각 source/lake revision과 보류 사유를 압축 Parquet에 저장하며 개별 JSON 자료 저장을 늘리지 않는다. 묶음 `valuation_fundamentals_revision`은 exact source SHA를 가리킨다. reader는 SHA·identity/결과·가격을 검산하고 source UTF-8을 유지해 float 재직렬화로 원 지문을 바꾸지 않는다. old v1의 미보존 input/shares kind/field date를 소급 생성하지 않는다. 새 세대 게시 후에도 이전 manifest/Parquet bytes 유지와 재적재 멱등을 검증했다. 당시 시스템 availability/upstream 진위·전 산식 독립 재생은 별도 미인수다.
새 generation commit 전 old 삭제 금지.
`instrument_reference` 원 metadata 이행(10-02): v1 그대로, v2는 nullable shares_basis UTF-8와 shares_as_of/equity_as_of Date32 세 열을 추가한다. 실제 producer에 있는 원 종류/기준일만 저장하며 metadata가 없으면 v1을 유지한다. 새 mixed snapshot의 옛 행은 세 열 null로 유지, 새 원 메타데이터는 same_fact/revision에 포함해 정정으로 append한다. Python source revision도 새 metadata를 포함하되 원 데이터에 없는 세 열 null만 추가한 경우 기존 digest를 유지한다. SQLite additive 이행/구 열 없는 read-only native read와 두 schema catalog/실제 원 bytes 유지·재적재 멱등을 검증했다. 관측 기준일로 원 reporting dates를 대체하지 않는다. source metadata가 있는 양수 BPS는 count/basis를 원 receipt에 묶어 native/typed/UI에서 대조하며 미래 날짜와 손상/부재를 분리한다.
commit 후 grace period/tombstone 뒤 old delete.

retry가 duplicate row를 만들지 않게 primary key uniqueness 검증.

## 8. bars

Bar identity:
- instrument
- market
- tf
- interval
- revision

no trade vs missing:
- NO_TRADE: feed 정상, 거래 없음
- MISSING: feed/coverage 결손

같은 값으로 처리 금지.

## 9. late tick

정책 예:
- grace window 안 late tick -> bar revision +1
- grace 이후 -> correction event/new generation
- 이미 그 bar로 decision이 있었다면 past decision rewrite 금지

replay에서 old/new data revision을 선택 가능.

## 10. live feed sequence

상태:

    Healthy { last_seq }
    GapDetected { expected, received }
    Resyncing
    DegradedNoSequence
    Stale

gap:
- delta 계속 적용 금지
- snapshot fetch
- snapshot revision 확인
- buffered delta replay
- contiguous 확인
- Healthy

## 11. HOT subscription allocator

priority:
1. open position
2. pending broker order
3. entry-near candidate
4. on-demand UI

같은 symbol 다전략 = 1 subscription.

UI가 subscription limit을 차지해 포지션 quote를 밀어내면 실패.

같은 rank 안의 순서(2026-09-28): `hot_demand.v1` entry 의 선택 필드 `priority`(SCENARIO_READY 1 < OBSERVING 2)·
`distance_bp`(|trigger − 최신 trigger_tf 종가| / 종가, bp) → allocator `urgency`(상위 = tier, 하위 = 거리) → FIFO →
코드. 보유 중인 claim 은 50bp 여유(히스테리시스)를 받아 거리 교차로 매 주기 교체되지 않는다. 두 필드가 없으면 예전 순서 그대로.

### 11-1. 계층 테이프(tiered tape, 2026-09-28)

한도는 app key 당 웹소켓 **40 wire 구독**(`KIS_WS_SUBSCRIPTION_CAP_DEFAULT`, 벤더 샘플 출처 — 공식 확인 전 기본값).
KR 1종목 = 체결 `H0STCNT0` + 호가 `H0STASP0` = 2 wire(`--quotes`, NXT 미구독) → **20종목**, US = `D`·`R` 체결 2(+호가 1) →
13~20종목. HOT 수요(2026-09-28 11:23 KST 118건)는 이를 넘으므로 두 계층으로 전부 공급한다:

| 계층 | 누가 | 무엇 | 원천 |
|---|---|---|---|
| WS | allocator 상위(보유 > 미체결 > 준비된 시나리오 > 가까운 트리거) | `S1` 체결(마크·실행 이벤트) + 실시간 호가 | `H0STCNT0`·`H0STASP0` / `HDFSCNT0`·`HDFSASP0` |
| REST | **모든** 공급 가능 HOT 수요 | 완료 `M1` 봉(분마다, 첫 접촉은 장 시작까지 역페이징) | KR `FHKST03010200`(30행/콜) · US `HHDFS76950200`(120행/콜) |
| REST 호가 | WS 에 없는 종목, **M15 경계 주기마다** 그 종목의 분봉 직전 | 최우선 호가 1행(`quotes.v1`, `source_id=kis-rest`) | KR `FHKST01010200` · US `HHDFS76200100` |

* **봉 원천은 종목당 하나(KR = M1).** KR 러너의 `M15`/`M30`/`H1` lane 과 `SESSION.ACTIVITY` 는 모든 HOT 종목에 대해 REST
  `M1` 테이프에서 만든다(`bar_lanes.source = {"KR": "M1"}`, `stockctl deploy init` 가 KR lane route·SESSION.ACTIVITY 를
  `OHLCV.M1` provider 로 등록). **US 는 S1 lane 유지** — US REST 분봉 거래량은 통합 체결이 아니라 전 봉 DEGRADED 이고,
  DEGRADED lane 은 필수 capability 게이트(HEALTHY)를 통과하지 못한다. 그래서 US 의 REST 계층 종목은 봉·세션 활동이 없고
  (DATA_NOT_READY, 정직), US 에서 이번 작업의 효과는 WS 40 wire 를 트리거 가까운 순으로 배정하는 것이다. WS 슬롯을 얻거나 잃어도 봉의 원천이 바뀌지 않는다 — S1 lane 과 M1 lane 을
  섞으면 전환 구간의 같은 봉이 두 번 파생돼 common truth 가 MaterialConflict 로 잠그고, 세션 합계가 겹친다. `S1` 은 실행
  이벤트 나이(`OHLCV.S1` + `OHLCV.M1` 중 오래된 쪽)와 보유 마크에만 쓴다.
* **M1 은 M1 이라고 쓴다.** lake = `bars_rest/market=<M>/tf=M1/date=<D>/bucket=<NN>`(bars.v2, 쓰는 자 = 수집기 하나),
  `bars/…/tf=M1/date=<D>`(분봉 백필의 파티션: 이미 있는 종목은 건너뛰고 충돌 행은 거부)와 섞지 않는다. 러너 fact =
  `OHLCV.M1`(route `<m>-m1`, provider `KIS_REST`), 사건 시각 = 분 끝. 완료되지 않은 분(응답 수신 1초 전까지 끝나지 않은
  분)·체결 0 분은 행이 아니다. KR 거래대금 = 당일 누적 차분(끊기면 없음 + DEGRADED), US 는 통합 거래량이 아니므로 전 봉
  DEGRADED. M15 는 마지막 분봉이 도착하면 닫힌다(분 끝 = witness).
* **호출 예산.** 한 프로세스 페이서 8콜/초 기본(`--rest-rate`, 1..=20), `EGW00201` 이면 30초간 절반. KIS 한도는 app key 합산
  20콜/초이고 Python 데이터 작업은 각자 0.07초(≈14/초) 간격 — 프로세스 간 공유 버킷은 없다(양쪽 모두 거부 시 backoff 하고
  수집기는 `rate_limited` 로 센다). 토큰 = Python 시세 클라이언트와 같은 캐시·잠금(`kis_token.<env>.<fp16>.json`).
  예상 부하: 118종목 × 분당 1콜 ≈ 2콜/초 + M15 경계마다 REST 계층 호가 ≈ 100콜 + 첫 접촉 역페이징(KR 오후 기동 시 종목당 ≈ 12콜).
* **health.** 수집기 스냅샷 `tiers {ws, rest, unfed}`(unfed = 슬롯도 살아 있는 테이프도 없음 — 역페이징 중·폴링 실패·지원
  안 되는 id) + `tape`(live/backfilling/failing·콜 수·rate_limited·마지막 주기 ms·오류 5건).

## 12. quote schema

    CanonicalQuote {
      instrument_id,
      venue,
      bid_price,
      bid_size,
      ask_price,
      ask_size,
      occurred_at,
      available_at,
      ingested_at,
      source_seq,
      quality,
      revision,
    }

locked/crossed/one-sided/stale 별도 quality.

## 13. PIT event data

DART:
- exact acceptance time 있으면 available_at = acceptance
- 날짜만 있고 intraday time 모르면 당일 00:00 가짜 stamp 금지
- policy에 따라 next session available

SEC:
- acceptance timestamp

restatement:
- overwrite 금지
- revision +1

## 14. corporate actions

4층:
1. raw corporate event
2. adjustment factor
3. strategy price policy
4. account mutation event

split이 오면:
- historical adjusted chart
- live qty/avg cost
- open orders
- stops/targets
를 각각 올바른 계층에서 처리.

## 15. data conflict

    EquivalentWithinTolerance
    MaterialConflict
    Malformed

MaterialConflict:
- winner 자동 선택 금지
- REQUIRED -> package unknown policy
- CONTEXT -> 표시/abstain

resolution도 new revision.

## 16. capability health

    pub enum CapabilityHealth {
        Healthy,
        Degraded,
        Stale,
        Missing,
        Unsupported,
        Conflicted,
        GapDetected,
        Resyncing,
    }

필요하면 schema의 canonical 6종과 runtime transient state를 분리해서 표현한다.
정본 vocabulary를 깨지 않는다.

## 17. provider process lifecycle

one-shot:
    spawn
      -> load one provider
      -> fetch
      -> normalize
      -> commit output
      -> manifest
      -> exit

24h stock_analysis_worker에 모든 provider를 import시키지 않는다.

## 18. retention

data class별:
- owner/provider
- entitlement
- retention
- archive allowed
- surface/export allowed

provider 약관 위반 파일을 Google Drive에 올리지 않는다.

## Acceptance

- PIT lookahead fixture
- source revision fixture
- gap/resync fixture
- fallback conflict fixture
- atomic commit crash fixture
- compaction retry fixture
- corrupt file quarantine
- 8,500 universe file-count/RSS benchmark
- full JSON snapshot new write 0
- long-lived Python enrichment daemon 0

`analysis_universe.v3` Piotroski 근거 이행(10-02): v1/v2를 그대로 등록·조회하며 v3는 nullable UTF-8 다섯 열(current/prior 원 fundamentals revision, rule_version, period_basis, component_reasons)을 추가한다. 사유는 최대9 쌍의 compact 열이며 수치/nullable criterion 열은 그대로 계산 경로다. 원 계정 receipt의 최소 name/basis/start/end/value만 계산 입력에 투영한다. read는 숫자·coverage·제외 사유와 실제 보존된 annual 원 기간/두 pin·receipt 부재 상태를 대조한다. 손상은 Result 오류, 종목 부재와 구분한다. 기존 v2 manifest/Parquet bytes 유지 인수와 legacy 근거 부재를 보존했다. 신규 독립 JSON 데이터/원장을 만들지 않으며 fixture JSON은 합성 교차 언어 인수용이다. compute `.4`/Piotroski `v2.account_duration`, S04/ACC 가중/권한은 변경하지 않는다.

원 후보 관찰 receipt 후속(10-03, DAT-15): 새 independent ledger 없이 기존 research/packet의 macro_review에 `company_candidate_review.v1`을 보존한다. source_inputs는 typed CompanyAnalysis 전문+whitelist 표면 candidate inputs, canonical SHA와 원 행/시나리오 SHA·모든 원 조건/제외 사유를 포함한다. Python은 원 입력으로 cache를 재생하고 Rust는 동일 전문 hash/ID/시각·원 조건·거리/분모를 검증한 공개 투영만 읽는다. prompt/UI 공개 투영은 원 raw inputs를 SHA/path 참조로 바꾸며 기존 archive 전문을 유지한다. legacy identity-only pin이나 현재 same-symbol 행으로 원 입력을 만들지 않는다. 선언 scan 작성시각은 commit/과거 시스템 가용성 proof가 아니다. 매크로 회사 노출/현재 runtime 자격의 실제 대조와 source publication fence/full CAS는 미완료다.

## 금지

- provider response를 strategy가 직접 읽기
- current file overwrite
- date-only disclosure를 midnight로 위장
- symbol partition 수백만 생성
- raw payload correction overwrite
- reconnect 후 blind delta continue
