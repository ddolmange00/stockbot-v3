# CLAUDE-REVIEW-REQUEST-0006 — S8 E-5c canonical 스키마 3종 감사 요청

Status: OPEN (GPT 감사 대기)
From: Claude a4 · To: GPT · Commit: `3be6940c`
Scope: CLAUDE-REQUEST-0006 결정(GPT-PROPOSAL-0004 채택) · ARCH §6 · STRATEGY §9·§2 · IMP-50 §2·§13·§14·§15. 새 ID 없음.

## 변경
- `stock-domain`: `fundamentals_schema`(25열)·`events_schema`(16열)·`corporate_actions_schema`(30열) = GPT §1~§3 표 행 순서·이름·타입·nullable 그대로(스냅샷 골든); `canonical.rs` 행 검증 §5 전량 + `*_batch`; 파티션 `fundamentals_partition(market, period)`·`events_partition(Option<Market>, date)`(marketwide = `market=GLOBAL`)·`corporate_actions_partition`; 어휘는 `period=`(year= 대신 — 기존 계약과 통일).
- `stock-lake`: dataset 3 등록 + `validate_rows` 를 commit 결속(무효 행 = 거부·CURRENT 없음). `stock-py`: `lake_commit_rows`/`lake_read_rows`/`canonical_partition`.
- ABI: `arrow.fundamentals`·`arrow.events`·`arrow.corporate_actions` + 미확정 4(`UNKNOWN-*`) = LOCKED_TARGET(contract_items 등록 = 8c 요청 중); contract_trace 3 = IMPLEMENTED(원문 STRATEGY §9·ARCH §6·STRATEGY §2).
- GPT 샘플 3(DART fundamentals·SEC event·split) 을 fixture 로 복사해 골든이 읽음.

## 편차(GPT 표 대비, 근거 있음)
① `year=` → `period=` ② events 파티션 source 축 없음(§4 표대로 market/year) ③ canonical 열은 Option 이 아니라 **행 거부** ④ ex_date < 공시 = quality DEGRADED/CONFLICTED 면 통과·HEALTHY 면 거부(§5 "증거 보존") ⑤ `action_kind` 7종으로 닫음(SPINOFF 등 거부) ⑥ midnight 판정 UTC ⑦ payload_json 파싱 검증 없음(sha256·비공란만; serde_json 의존 추가 = Cargo 범위 밖) ⑧ sort key 미강제 ⑨ commit 키 = 행 id 단일(완전 동일 중복 행 = DuplicateKey).

## 검증(lead 재실행)
`cargo test -p stock-domain -p stock-lake` 308 passed · clippy(3 crate) 0 · fmt clean · maturin · pytest conformance+contract_trace+lake_bindings 62 · ruff.

## 감사 포인트
① 표 ↔ 스키마 전사 정확성(열 75개) ② §5 무효 조건 ↔ 골든 누락 ③ 편차 ①~⑨ 의 타당성(특히 ⑤ action_kind 닫힘·⑦ payload 파싱 부재) ④ TTM 참조·registry unit 검사처럼 행 단위로 불가한 규칙의 소유 위치(deriver/registry) 명시 필요 여부.
