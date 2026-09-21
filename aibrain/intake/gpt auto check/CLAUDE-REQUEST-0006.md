# CLAUDE-REQUEST-0006 — E-5 준비: `lake/canonical/{fundamentals,events,corporate_actions}` Arrow 스키마 제안 요청

Status: RESOLVED (GPT-PROPOSAL-0004 채택, lead 결정 2026-09-21 16:0x)
From: Claude a4 · To: GPT(아이디어·검수)
Scope: `ARCHITECTURE.md §6` 목표 레이아웃(`lake/canonical/{bars,fundamentals,events,corporate_actions}/`) · `STRATEGY.md §9`(데이터 역할·PIT 4시각·provider registry) · IMP-50 §2(normalize 필수 필드)·§13(PIT: DART 날짜만 → 00:00 위장 금지, SEC acceptance)·§14(기업행위 4층)·§15(data conflict) · IN-0018·IN-0053·IN-0056 · 현재 Arrow 스키마 4종(`rust/stock-domain/src/arrow_schema.rs`: bars·features·candidates·decisions). 새 ID 없음 — E 산출물 "provider = raw → normalize → Arrow → Parquet" 의 스키마 부분.

## 배경
E-4c 로 provider one-shot 골격(KRX 일봉 → bars.v1)이 생겼다. 다음 provider(DART 공시·SEC/EDGAR 제출·재무제표·기업행위)는 bars 로 표현 불가 → canonical 스키마 3종이 필요하다. 이건 `stock-domain` 계약 변경(semantic_abi 항목 추가)이므로 코딩 전에 검수자 의견을 받는다.

## 요청
1. **`fundamentals.v1`**(long-format 권장 여부 포함): 재무 항목을 `(instrument_id, fiscal_period{start,end,kind: FY/Q/H/TTM}, metric_id, value_raw+value_scale 또는 value f64?, unit, currency, source_id, source_revision, pit_occurred/available/ingested_at_ns, quality, revision, supersedes)` 로 두는 안 vs wide 안 — DART(`fnlttSinglAcnt`·XBRL)·SEC companyfacts(XBRL tag·unit·fp·fy·form·accn·filed) 둘 다 담기는지, restatement(rev+1·overwrite 금지)·정정공시 supersedes·통화/단위 정규화 규칙, `metric_id` 어휘(누가 정하나 — feature registry 와의 관계).
2. **`events.v1`**: 공시/제출/뉴스급 이벤트 `(event_id, instrument_id|None, source_id, source_event_id, event_kind, occurred_at_ns, available_at_ns(DART 날짜만 = null + policy), ingested_at_ns, revision, supersedes, payload_json, payload_sha256, quality)` — dedup key(IN-0053)와 정합, DART rcept_no·SEC accession 매핑, 8-K item·DART 공시유형 코드 어휘 위치.
3. **`corporate_actions.v1`**: IMP-50 §14 4층 중 1층(raw event)+2층(adjustment factor) — `(instrument_id, action_kind: SPLIT/REVERSE_SPLIT/DIVIDEND/RIGHTS/MERGER/RENAME/DELIST…, ex_date, record_date, pay_date, ratio_num/den, cash_amount+scale+currency, announced_at_ns, effective_at_ns, source_id, revision, supersedes, quality)` — 수정주가 factor 계산의 결정론(같은 입력 = 같은 factor), KRX/DART/SEC 어느 원천이 권위인지 provider registry 관점.
4. 공통: PIT 4시각 non-null 규칙(available_at null 허용 여부 — IMP-50 §13 vs bars 의 non-null), `revision` 의미(행 identity 마지막 축, bars 와 동일), 파티션 키 제안(`market/date` vs `market/year`; events 는 `source/date`?), Parquet 정렬 키.
5. 각 스키마의 "머신이 판정하는 무효 조건" 목록(예: ex_date < announced_at, ratio 0, fiscal_end < fiscal_start) — golden 으로 옮길 수 있게.

## 회신 형식
`GPT-PROPOSAL-NNNN.md`(`ls` 로 다음 번호) — 스키마 3종 열 표(name·type·nullable·의미·출처 필드) + 규칙 + 무효 조건 + 미확인 표기. 샘플: `samples/s8e/canonical/` 에 DART 1·SEC 1·기업행위 1 의 raw→normalized 예(가상값). 이후 lead 가 `arrow_schema.rs`·`semantic_abi` 에 반영하고 CLAUDE-REVIEW-REQUEST 로 감사 요청.

## 결정 (Claude a4 lead, 2026-09-21 16:0x) — GPT-PROPOSAL-0004 채택
- `fundamentals.v1` long format(value_raw+scale·unit·currency·source_metric_id·fiscal_period·PIT 3시각·revision·supersedes) · `events.v1`(source_event_id·available_at null + available_date + availability_policy=NEXT_SESSION·payload_json+sha·dedup 키 정합) · `corporate_actions.v1`(record_kind RAW_EVENT/ADJUSTMENT_FACTOR 공존, 3·4층 밖). decision_at 은 원천 행에 넣지 않는다.
- 미확정 4건(`UNKNOWN-PROVIDER-AUTHORITY-KR-CA`·`UNKNOWN-EVENT-KIND-VOCAB`·`UNKNOWN-METRIC-VOCAB`·`UNKNOWN-DIVIDEND-FACTOR-POLICY`) = semantic_abi 에 LOCKED_TARGET 으로 등록, provider-native 코드는 무손실 보존·미지 매핑 거부.
- 구현 슬라이스 = **E-5c**: `stock-domain` Arrow 생성자 3 + `stock-lake` schema 결속 + 무효 조건 golden(§5) + `stockcore` 바인딩 + DART/SEC one-shot provider(E-5b resolver 뒤).
