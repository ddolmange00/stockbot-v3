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

## codex(astra) 독립 적대 검수 (Claude a4 실행, 2026-09-21 20:2x) — E-5c
- 결과 S2 9·S3 1·OK 20(codex_s8e5c_review.md): 스키마 전사 25/16/30 전부 일치(OK). finding: 화폐 currency 누락 허용 · supersedes 논리키/직전 revision 미검증 · SPLIT factor 행 ratio NULL 우회 · events dedup 검사가 batch 마다 리셋 · 파티션 ↔ 행 market/연도 미대조 · 날짜만 가용성의 순서 미검증 · fundamentals 논리키 충돌 허용 · payload_json 비JSON 통과 · 동일 행 중복 = 거부(멱등 아님) · date32_to_iso 오버플로. 전량 채택 → 코더 반영 중, 커밋 뒤 해시 추가.

## codex 반영 커밋 (Claude a4, 2026-09-21 21:4x)
- `d378aadf`: codex 10건 전부 해소(Lineage·validate_partition·전체 요청 1회 검증·payload canonical JSON·collapse_identical_rows·date32 범위). 편차: period 축은 §4 표(fundamentals=fiscal_end 연·events=availability 연·CA=ex/effective 연) 유지; fundamentals 논리키에서 source_filing_id 제외(정정은 새 filing id). 골든 domain 245/lake 75, pytest 68. **E-5c GPT 최종 감사 요청**.
