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

* **호가 신선도의 기준 시각(대표님 결정 2026-10-08, "REST 호가 신선도 기준 = 조회 시각 기준으로 변경(권장대로)" — 계약 의미
  변경 승인, `docs/research/2026-10-05-owner-decisions.md`).** 호가 한 행은 두 시각을 가진다: `occurred_at`(그 북의 마지막
  변경 = 사건 시각)과 `available_at`(우리가 받은 순간). 러너 `LakeQuotes` 가 내는 호가의 **신선도 시각**(`PreflightQuote::as_of_ns`
  — planner·관리·preflight check 13 의 `quote_max_age_ns` 가 재는 축)은 원천별로 다르다:
  - **REST 스냅샷**(`source_id=kis-rest`, 경계 호가·`pending_book`) = 그 조회 응답의 수신 시각(`available_at`). 스냅샷은
    "조회한 순간 북이 이랬다"는 관측이라, 오래 변하지 않은 얇은 종목의 북도 방금 조회했으면 신선하다.
  - **WS**(`kis-ws`) = 사건 시각(`occurred_at`) 그대로 — 변화가 있을 때만 오므로 조용한 북과 끊긴 북을 구분할 수 없다.
  - 두 경우 모두 사건 시각은 지우지 않고 함께 남는다(`PreflightQuote::event_at_ns`, 기준가 `BOOK_MID` 의 as-of 도 사건 시각).
    오래된 사건 시각을 새 시각으로 덮지 않고, 30 초 예산 자체는 바꾸지 않는다.
  - Shadow 체결 모델·execd preflight 도 같은 신선도 시각을 쓴다(리드 결정 2026-10-08 (가)): `market_feed` 가 점마다 싣는 북 시각
    (`MarketSnapshot::with_book_at`)과 허용 초과(`STALE`) 판정 = `PreflightQuote::as_of_ns`. 방금 조회한 REST 스냅샷은 지금의
    북이다 — 오래된 사건 시각은 "바뀌지 않았다"는 뜻일 뿐 — 그래서 체결 모델이 그 북으로 값을 매기고, planner·check 13 이 같은
    나이로 판정한다. 사건 시각은 lake 행(`occurred_at`)과 `PreflightQuote::event_at_ns` 에 그대로 남는다.
  - 한계: 변하지 않은 북을 다시 조회한 응답은 수집기가 다시 쓰지 않는다(`pending_book` "What a row says" — 행마다 파티션
    세대가 하나씩 늘어서). 그래서 조용한 북의 신선도는 그 북을 **처음 돌려준 조회**의 수신 시각에서 늙는다(10 초마다 다시
    조회해도 30 초 뒤면 다시 STALE). lake 다시 쓰기 규칙은 바꾸지 않는다(리드 2026-10-08) — 재조회 기록은 아래 제안.
  - **제안(미결정, 2026-10-08) — 재조회 확인을 남기는 방법.** 실측: 10-07·10-08 KR 과 10-07 US `quotes` 파티션에 `kis-rest` 행이
    0 이다(러너 정지 → `PENDING_ENTRY` 수요 없음, REST 계층 호가 미가동) — 오늘의 REST 조회율은 **측정값이 없다**. 아래 추정은
    설계 상한(`pending_book` 2 콜/초 · 대상당 10 초, 경계 호가 ≈ 100 콜/M15)과 같은 날 WS 실측(KR 10-08: 버킷 12 의 CURRENT
    세대 합 21,161 · 행 56,817)으로 한다. 수집기는 이미 "다시 물었더니 같은 북" 건수를 센다(`pending_book` view `unchanged`) —
    가동 뒤 그 값이 아래 (iii) 비용의 실측이다.
    - (i) 피드가 메모리에 종목별 `confirmed_at` 을 들고 다니고 저장하지 않는다: 쓰기 0. 그러나 수집기·러너·execd 가 서로 다른
      프로세스이고 셋 다 lake 만 읽는다 — 수집기 메모리를 러너·execd 에 나르는 새 통로가 필요하고, 판단이 lake 에 없는 사실에
      기대므로 replay 가 그 판단을 재현하지 못한다(`occurred_at`·`available_at` PIT 계약과 결정 스냅샷 재현 원칙 위반). 재기동하면
      사라진다. 기각 권고.
    - (ii) 조회 묶음마다 가벼운 확인 표지: `pending_book`·경계 호가의 한 조회 주기에서 **바뀌지 않은** 종목만 모아 작은 데이터셋
      (가칭 `quote_confirms.v1`: `instrument_id` · 확인한 북의 키 `(ts_ns, revision)` · `confirmed_at`(= 그 응답 수신) ·
      `source_id`)에 시장·날짜 파티션 하나로 주기당 한 번 커밋. `LakeQuotes` 는 신선도 = max(행 수신, 그 북 키를 가리키는 확인 중
      `confirmed_at ≤ at`). 북이 바뀌면 새 행이 이기므로 옛 북의 확인은 무의미해진다. PIT 정직(확인도 수신 시각에 알 수 있게 됨)·
      replay 재현·사건 시각 불변·`quotes` 다시 쓰기 규칙 무변경. 비용 = 주기당 세대 1 (버킷 수와 무관), 행은 확인 1건당 4 칸.
      설계 상한 2 콜/초면 주기 ≈ 1 초 → KR 정규장 6.5 시간 ≈ 23,400 세대(파티션 하나, 행은 짧음) — 주기를 묶어(예: 5 초)
      ≈ 4,700 세대로 줄일 수 있고 그만큼 신선도가 늦게 보인다(30 초 예산 안).
    - (iii) 매 조회마다 북을 다시 쓴다(같은 북도 새 행): 같은 북을 다른 수신 시각으로 다시 쓰면 지금 키 `(instrument, ts_ns,
      revision)` 에서 `same_book` 이 무시하므로 `revision` 을 "정정"이 아닌 "재관측"에 써야 한다(의미 변경). 비용 = 설계 상한
      2 콜/초면 KR 정규장 하루 ≤ 46,800 행 추가(같은 날 WS 56,817 행의 약 0.8 배)와, 조회 주기마다 건드린 버킷마다 세대 1 —
      최악 하루 수만 세대(WS 21,161 의 1~2 배 추가). 버킷 커밋은 그날 행 전체를 다시 쓰는 스냅샷이라 쓰기량이 행 수에 비해
      빠르게 늘어난다.
    - **권고 = (ii).** 사실을 lake 에 남겨 replay·PIT 를 지키면서 `quotes` 규칙과 `revision` 의미를 건드리지 않고, 비용이 버킷
      수가 아니라 조회 주기에 비례한다. 채택하면 stock-lake 데이터셋 등록·수집기 쓰기·`LakeQuotes` 병합·골든이 필요하다
      (코드 없음 — 결정 대기).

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

신선도(나이)를 재는 시각 = WS 는 `occurred_at`, REST 스냅샷은 `available_at`(§11-1 "호가 신선도의 기준 시각", 대표님 2026-10-08).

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

## 19. 검색식 셋업 사실 (scan setup facts) — 생산자 계약 v1 (2026-10-06, STR-29 축)

대표님 결정 10-06(`docs/research/2026-10-05-owner-decisions.md` 맨 위 4번: ① 진입선 거리 상한 0.5 ATR + 점수화 ② C5 H2 가중 0 관찰
③ 하한 KR ₩50억·US $1천만 ④ 셋업별 기저율 장기 누적). 소유: **생산자 = STR-29 레인**(`stock_data::screen::setups`,
`stock_analysis::scan_setups`, 이 절의 두 데이터셋) · **소비자 = 리드 레인**(`stock-strategy` DiscoveryRule · `stock-host` discovery).
셋업 정의는 `docs/research/2026-10-04-scan-setups/README.md` §2 표(구현 차이는 그 문서 §6 "검수에서 찾은 다른 구현")를 따른다.

**생산 명령**: `stock-analysis setup-facts --market KR|US --data-root data [--mode commit]`(기본 dry-run = 쓰지 않고 보고만,
`--json <file>` 보고서) — 마지막 완료 일봉(as-of) 하루만 판정해 아래 A 를 쓴다(구현 `stock_analysis::setup_facts`, 2026-10-06). B 는 다음
단계(과거 날짜도 lake 일봉으로 다시 계산되므로 늦게 시작해도 표본을 잃지 않는다). 기존 연구 출력 `scan-setups --out`(여러 날 → Parquet)은
그대로다. 10-06 dry-run 실측: KR as-of 10-02 판정 407·셋업 있는 종목 322·셋업 915·판정 불가 29·9,107행 · US as-of 10-05 판정 2,434·
2,067·5,577·220·55,501행, 해석 실패 0, 같은 키 중복 0.

**판정 범위(③)**: as-of 의 20세션 평균 거래대금 ≥ KR ₩5,000,000,000 · US $10,000,000(거래대금 없는 봉은 종가 × 거래량) 인 보통주.
하한 밖 종목은 행을 쓰지 않는다(범위 밖 = 판정 대상 아님, Unknown 아님).

### A. 러너가 읽는 사실 — features `scope=INSTRUMENT`, 세트 `scan_setup`, `feature_version` 1.0.0

- `ts_ns` = `available_at_ns` = 생산 실행 순간(`screen-inputs` 와 같음). as-of 는 아래 `as_of` 행이 운반한다.
- **종목 키**: `instrument_id` = 종목 마스터 내부 id(`KR-…`/`US-…`). lake 일봉의 원천 코드를 `adjust_check::master_lookup`(screen-inputs 와 같은
  해석기, 컷오프 = as-of)으로 바꾼다. KR 은 `[0-9A-Z]{6}` 원 코드 그대로(영문 섞인 코드 `0220W0` 포함, 대소문자·자릿수 변형 없음), US 클래스주는
  마스터 표기(`BRK.B`)로만 찾는다(KIS 표기 `BRK/B` 는 이 경로에 들어오지 않는다). 해석 못 한 코드는 행을 쓰지 않고 실행 보고서의
  `unresolved` 목록에 남긴다.
- 판정한 종목마다 늘 쓰는 행:
  - `scan_setup__as_of` · `QTY` · 판정 세션 `YYYYMMDD` · HEALTHY.
  - `scan_setup__scanned` · `QTY` · 1 = 판정함. **발화한 셋업이 하나도 없는 판정 종목은 `scan_setup__as_of` 와 `scan_setup__scanned` = 1
    두 행만 갖는다** — 이것이 "판정했고 셋업 없음"이다. 범위 안이지만 봉·ATR 이 부족해 판정 못 하면 `scanned` 를 0 으로 쓰지 않고 `MISSING`
    품질 행으로 쓴다(그때 셋업 행 없음 = Unknown). 행이 아예 없는 종목 = 하한 밖이거나 해석 못 한 코드(판정 대상 아님 — "셋업 없음"이 아니다).
- 발화한 셋업마다(`<ID>` = `SetupHit.setup` 소문자 + `_` + 타이밍 `t1`~`t6`, 예 `c5_h2_pullback_t5` — 한 셋업이 같은 선을 두 타이밍으로
  내는 경우(`A5_HIGH_TIGHT_FLAG` = T2·T3)가 있고 타이밍마다 근접·버킷이 다르다. feature_id 는 `[a-z0-9_]+` 규칙) 다음 행. 셋업이 없으면 그
  셋업 행은 없다:
  - `scan_setup__<ID>__bucket` · `QTY` · 1 = READY · 0 = WATCH — `setups.rs` 의 판정 그대로(READY = 신호가 오늘 성립(`fired`) ∨ 아래
    근접 조건 ∨ 타이밍 `AtClose`).
  - `scan_setup__<ID>__entry` · `PRICE`(`value_raw` = round(가격 × 10⁴), `value_scale` = 4) · 진입선 E(as-of 기준 수정주가 = 그날 기업행위가
    없으면 실제 가격).
  - `scan_setup__<ID>__invalidation` · `PRICE` · 무효화선 X.
  - `scan_setup__<ID>__hard_stop` · `PRICE` · H = X − 0.5 ATR(셋업 표의 H 규칙).
  - `scan_setup__<ID>__atr` · `PRICE` · as-of 의 ATR14.
  - `scan_setup__<ID>__entry_dist_atr` · `RATIO` · (E − as-of 종가) ÷ ATR, 부호 있음(양수 = 종가가 E 아래).
  - `scan_setup__<ID>__proximity_ok` · `QTY` · 1 = 진입선 근접 조건 안(①, `READY_ATR` = 0.5): 타이밍 `LineCross`·`SignalBar`·`OpenRange` =
    종가가 E 아래 0.5 ATR 안 ∧ E × 1.05(`CHASE_CAP`) 이하 · `LimitAtLine` = 종가가 E − 0.25 ATR 이상 ∧ E 위 0.5 ATR 안 · `CloseConfirm` =
    E 아래 0.5 ATR 안 ∧ 종가 ≥ X · `AtClose` = 1. **READY 와 다를 수 있다**: 신호가 오늘 성립한(`fired`) 셋업은 거리와 무관하게 READY 이므로,
    ①의 거리 상한은 소비자가 이 칸으로 건다.
  - `scan_setup__<ID>__proximity_score` · `PROB` · max(0, 1 − |`entry_dist_atr`| ÷ 0.5) — 진입선에 붙을수록 1, 0.5 ATR 에서 0. **표시·정렬용
    사실이며 매매 가중이 아니다**(가중은 B 의 기저율이 쌓인 뒤 별도 결정).
  - `scan_setup__<ID>__observe_only` · `QTY` · 1 = 관찰 전용(②: `C5_H2_PULLBACK` 은 늘 1, 그 밖은 0 — `setups::OBSERVE_ONLY`). 소비자는 1 인 셋업으로 후보를 만들지
    않는다(표시·B 누적만).
    규칙 `.3`(`scan-setups.2026-10-11.3`, STR-31 §0 — 정민님 2026-10-11 "전부")부터 C5 도 0 이다(`OBSERVE_ONLY` 를 벗어남).
- 품질: 값을 계산했으면 HEALTHY. 입력 봉이 수정주가 단절(cut)을 건너면 그 셋업 행을 쓰지 않는다(정상 0 으로 쓰지 않음).

### B. 기저율 원장(④) — analysis lake `setup_events.v1`(`market=KR|US`), 러너는 읽지 않는다

- **명령**: `stock-analysis setup-events --market KR|US --data-root data [--sessions 250] [--horizon 20] [--mode commit] [--json <file>]`
  (기본 dry-run; 구현 `stock_analysis::setup_events`, 규칙 `LEDGER_RULE` = `setup-events.2026-10-07.2` — `.1` 은 2026-10-06 판). 최근 `sessions` 세션을 A 와 같은
  하한(KR ₩50억·US $1천만)으로 판정하고, 사건마다 `horizon` 세션을 연구 하네스의 타이밍 규칙(`setups::track`)으로 따라간다.
- **사건** = (종목, 셋업, 타이밍) 첫 발화 세션. 그 사건이 끝나기 전(`end_after` 세션 = 관찰 종료·청산·horizon 중 먼저) 같은 셋업·타이밍이 다시
  발화하면 새 사건이 아니라 `continued` + 1. 키 = (`instrument_id`, `event_date`, `setup`, `timing`).
- **스냅샷**: 원장은 lake 일봉에서 다시 계산되므로, 실행마다 창 전체를 `market=<M>` 한 파티션의 새 세대로 쓴다(내용이 같으면 쓰지 않음,
  이전 세대는 lake 가 보존 — `edge_events` 와 같은 규칙). 덧붙이기 writer 가 아니다.
- **칸**: `instrument_id`·`source_code`·`id_at_event`·`market`·`as_of_date`·`event_rule`(`SETUP_RULE`)·`ledger_rule`·`event_date`·`setup`·`timing`·
  `archetype`·`playbook`·`bucket`·`fired`·`proximity_ok`·`observe_only`·`entry_dist_atr`·`turnover20`·`price_scale`(4)·`close`·`entry`·
  `invalidation`·`hard_stop`(정수, 가격 × 10⁴)·`atr`·`horizon`·`bars_seen`·`window_complete`·`continued`·`outcome`·`fill_after`·`end_after`·
  `fill`·`exit`(정수)·`gross`·`net`(왕복 비용 뺀 값)·`r`·`mfe_r`·`mae_r`·`computed_at_ns`.
- **결과**: `setups.rs` `Outcome` 그대로(`WATCH_INVALIDATED`·`WATCH_OPEN`·`STOP`·`INVALIDATED`·`TARGET`(+2R)·`TIMEOUT`). 창이 아직 `horizon`
  세션을 다 돌지 않은 사건은 `window_complete` = false — 결과는 잠정이며 기저율 표가 따로 센다(이긴 것도 진 것도 아님).
- **종목 키**(`.2`, DAT-30): D1 레인은 과거 전체를 **마지막 봉 때의 라벨**로 쥔다(US 레인 = 오늘의 티커로 2016 년까지) → 레인 라벨은
  **그 레인의 마지막 봉 시점**으로 종목 마스터에서 찾는다(상장폐지 종목은 마지막 봉 = 상폐 직전이라 제 id 로 — 생존 편향 없음). 사건 세션으로
  찾으면 개명·재사용 티커가 다른 종목을 가리킨다(`.1` 의 규칙). 마지막 봉을 모르면 실행 컷오프로 찾고 `id_at_event` = false(`.2` 에서
  `id_at_event` = "마지막 봉 시점에 찾음"). 못 찾으면 행 없음 + 보고서 `unresolved`. **`.1` 과 `.2` 행은 다른 계열 — 한 기저율로 합치지 않는다**
  (`ledger_rule` 칸으로 가른다).
- 창 안에서 수정주가 단절(cut)·달력 공백을 건너는 사건은 판정하지 않는다(`price_break_or_gap_in_window`, 연구 하네스와 같음).
- 이 원장은 MEA-16 `edge_events` 와 같은 결과 어휘·같은 lake 세대 규칙을 쓰지만 별도 데이터셋이다 — `EdgeKind`/`EdgeEvent` 는 구조물(존·블록·
  갭)의 앵커 번호를 전제하고 호스트 차트가 그 enum 을 읽으므로, 셋업 22종을 그 enum 에 넣지 않는다.
- 가중 0: 기저율 표(셋업 × 타이밍 × 버킷별 n·체결·목표/손절/무효화/만기·평균 R·평균 순수익·잠정 수, 실행 로그와 `--json`)는 연구 출력이다.
  매매 가중·후보 순위 반영은 대표님 결정 뒤.
- 10-06 dry-run 실측(250세션·horizon 20): KR as-of 10-02 셋업 31.2만 → 사건 66,887(이어짐 24.5만)·해석 실패 0·`id_at_event` 전부 true·
  33초·최대 320 MB · US as-of 10-05 176만 → 279,771(이어짐 148만)·`id_at_event` false 277,490·해석 실패 15·약 2분·최대 1.5 GB.

### 소비자 쪽 경계(참고 — 리드 레인이 소유)

- 후보 생성 = `bucket` 1 ∧ `proximity_ok` 1 ∧ `observe_only` 0 인 셋업만. 셋업 사실은 기존 S04 게이트·§4-1 무효화·§5 사이징을 우회하지 않는다.
- `scan_setup__as_of` 가 러너의 결정 세션 직전 완료 세션이 아니면(늦은 생산) 그 종목의 셋업 사실은 오래된 것 = Unknown 으로 다룬다.
- STR-29 측정(10-06): 급등 후보 조건은 방향 기대값이 0 이라 이 데이터셋에 넣지 않는다(`docs/research/2026-10-06-mover-precursors` §7·§8).

### C. 러너 소비 — STR-31 계약(2026-10-11, `plan/impl/STR-31-setups.md` v1.2)

- 러너는 A 를 lake 에서 읽지 않는다. 같은 커널(`setups::scan`)을 자기 일봉 레인(가격 기준서 뷰, 마지막 단절 뒤 봉 — `BREAKOUT` 과 같은 레인)에서
  완료 D1 마다 돌려 사실 `STRUCTURE.SETUPS` 를 낸다(`composition/derive.rs`, 계약 §1). 260봉부터 게시, 최대 310봉을 읽는다. 키 = `setups_judged` ·
  `setups_as_of` · 후보 모양 쌍마다 `<id>__entry` · `__invalidation` · `__detected_at_ns` · `__fired` · `__bucket_ready` · `__proximity_ok`(`<id>` =
  `setups::fact_id` = 이 절 A 의 `<ID>` 철자). lake A 와의 일치는 `setup_parity.rs`(틱 반올림 뒤 같음)가 잰다 — A 는 연구·데스크의 거울이다.
- 후보 모양 = READY ∧ `proximity_ok` ∧ 관측 전용 아님 = 위 첫 줄과 같은 조건(`setups_judged` 가 참인데 쓰이지 않은 쌍 = "모양 아님"으로 판정됨).
  규칙 `.3` 에서 C5 가 들어오고 D3(`D3_DOWNTREND_SUPPORT_LADDER`, T4)가 더해져 러너 쌍 = 33. 옛 32쌍 중 30쌍의 판정은 `.2` 와 바이트
  같다(골든 `old_pairs_identical_to_rule_2`) — D2(존 합류의 두 번째 원천 계열 없음)·E3(`detect_crr` 에 추세 입력 없음)는 `.2` 에서 한 번도
  발화하지 않던 결함을 `.3` 이 고친다(WP-A, 10-11). 그래서 `.2` 로 만든 연구 후보 파일은 그 30쌍에만 유효하고 D2·E3 는 `.3` 으로 다시 만든다. lake `scan_setup` `feature_version` = 1.1.0(읽는 쪽 major "1." 유지).
- 33쌍 → 패키지 8개(계약 §2 표, `strategies/packages/*`), 시나리오 = `SETUP_SCENARIO_FACTORY_V1`(E·X 틱 반올림, H = X − 0.5 ATR, `STOP_TOO_WIDE`),
  진입 = 계약 §4 커널(T1–T6), 같은 틱 안 자본 순서 = `strategies/capital/setup_priority.v1.json`(배포 때 핀, 러너는 저장소 파일을 읽지 않음).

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
