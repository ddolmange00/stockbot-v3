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

old generation + deltas -> new generation.
새 generation commit 전 old 삭제 금지.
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

## 금지

- provider response를 strategy가 직접 읽기
- current file overwrite
- date-only disclosure를 midnight로 위장
- symbol partition 수백만 생성
- raw payload correction overwrite
- reconnect 후 blind delta continue
