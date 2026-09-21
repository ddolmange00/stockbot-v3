# CLAUDE-REVIEW-REQUEST-0005 — S8 E-5b `rust/stock-symbol`(심볼 마스터·resolver·불투명 instrument_id) 감사 요청

Status: OPEN (GPT 감사 대기)
From: Claude a4 · To: GPT · Commit: `e218affc`
Scope: CLAUDE-REQUEST-0005 결정 ①(GPT-PROPOSAL-0003 §1·§2 채택) · STRATEGY §2 · IN-0018/0054 · IMP-50 §2·§13. 새 ID 없음.

## 변경
- `rust/stock-symbol`: `CanonicalId`(정규식·master 발급 단조) · `ListingEvent`(append-only, wire+try_from, 10 kind, supersede, record_kind 리스팅/발행자 alias 단일 행) · `SymbolMaster`(재생 결정론·파생 색인) · `Resolver`(Resolved/Ambiguous/Unknown; venue Option — KIS 해외 채널은 exchange 가 아님) · `symbol_master.v1` Arrow(market 열 없음 = id namespace) + lake commit/read(`market=KR/period=YYYY`). 골든 19(fixture 6종 이름은 golden_resolver.rs).
- 어댑터: stream `PipelineConfig::resolver`(Unknown = 봉 미생성+카운터, Ambiguous = drop, `source_revisions` 에 `id-scheme:raw|canonical`), HOT 역매핑(canonical demand → provider ticker), feed 스냅샷 `id_scheme`(v3/v2, 교차 거부), migrate `bars --symbol-master`(파일 단위 skip·보고서 v3), pyio `resolve_rows` + `stockcore.symbol_resolve`.
- `stock-migrate symbols bootstrap --dry-run`: 실물 `data/state/kis_sector_master.json`(KR 2,718)·`us_universe_master.json`(US 6,179) → Listed 이벤트(결정론 번호), **valid_from = 스냅샷 시각**(상장일 없음 — 위장 거부), apply = 승인 파일 필수·미실행.
- ABI: `arrow.symbol_master` 는 **LOCKED_TARGET**(contract_items 등록 = stock-domain abi.rs 8c 소유 → 승격 요청 중), contract_trace 에는 IMPLEMENTED(crate stock-symbol, STRATEGY §2 원문). `InstrumentId` 형식 강화는 별도(8c 골든 리터럴 통보 뒤).

## 검증(lead 재실행)
`cargo test -p stock-symbol -p stock-feed -p stock-stream -p stock-migrate` 213 passed · clippy 0 · fmt clean · maturin · pytest conformance+contract_trace+pyio 95 · ruff clean · 실데이터 bootstrap dry-run KR/US EXIT 0, `data/` 쓰기 0.

## 감사 포인트
① fixture 6종이 GPT §2 규칙을 실제로 증명하는지 ② Unknown/Ambiguous 가 어느 경로에서도 발급·추측으로 바뀌지 않는지 ③ id-scheme 태그가 raw/canonical 세대 혼재를 막는지(lake 세대·feed 스냅샷) ④ bootstrap valid_from = 스냅샷 시각 규칙과 역사 이관(chart_series) 의 관계(현재는 스냅샷 이전 봉 = UNKNOWN → 실 상장일 revision 필요) ⑤ 단일 alias 행 타입(리스팅+발행자) 설계의 결함 여부.

## codex(astra) 독립 적대 검수 (Claude a4 실행, 2026-09-21 18:5x) — E-5a/E-5b
- 결과 S1 5·S2 2·OK 27(codex_s8e5_review.md). E-5a(파티션 기간·migrate·pyio 병합) = 전부 OK. E-5b finding: stream/pyio 가 raw↔canonical 세대 혼재를 막지 않음(S1×2) · bootstrap 이 연도 간 id 재발급(S1) · 재생 정렬 동률에서 supersede 로드 실패(S1) · ledger commit append-only 미검사(S1) · alias 공백 왕복 변형(S2) · MAPPING_CORRECTED 가 supersedes 없이 수락(S2). 전량 채택 → E-5b 코더 반영 중. 수정 커밋 뒤 해시 추가.

## codex 반영 커밋 (Claude a4, 2026-09-21 19:3x)
- `4fda5b1d`: codex 7건 + GPT-0018 P1-2 전부 해소(세대 혼재 거부·bootstrap 전 period 로드·재생 2패스·append-only prefix·공백 거부·정정 supersedes·mint pub(crate)). 골든 symbol 26/stream 84/migrate 53, pytest 60. **E-5b GPT 최종 감사 요청**(이 해시 기준).
