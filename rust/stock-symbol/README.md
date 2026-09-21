# stock-symbol — revisioned symbol master (S8 E-5b, 현재 구현 사실만)

`STRATEGY.md` §2(영구 `instrument_id` + `venue_symbol` 이력) · IN-0018(심볼 마스터 변경·상장·
상폐·venue 이동 = revisioned event) · GPT-PROPOSAL-0003 §1·§2 결정 ①의 코드 자리.

## 답하는 질문 하나

**이 티커는 이 시각에 어느 종목인가**, 그리고 그 역방향 **이 종목은 어떤 티커로 찍혔나**.
둘 다 시간에 따라 바뀌고 id 는 바뀌지 않는다.

```text
  ListingEvent[]  ──▶ SymbolMaster ──▶ Resolver
  (append-only)        (파생 색인)      (provider, venue?, symbol, at_ns)
       │                                    ├─ Resolved(id, window)
       ▼                                    ├─ Ambiguous([id, ...])
 symbol_master.v1 ──▶ stock-lake 세대        └─ Unknown
 lake/canonical/symbol_master/market=KR/period=2026
```

## 모듈

| 모듈 | 내용 |
|---|---|
| `id` | `CanonicalId` — `^(KR|US)-[0-9]{9}$`. 네임스페이스는 venue 도 라우팅도 아니다. 도메인 `InstrumentId` 는 생성 시점에 한 번 만들어 두므로 `to_instrument_id()` 는 실패하지 않는다. **숫자 생성자 `mint(market, sequence)` 는 `pub(crate)`** — crate 밖 입구는 `CanonicalId::parse`(이미 발급된 id 복원)뿐이다 |
| `venue` | `Venue`(KRX·NXT·NAS·NYS·AMS·ARCA·BATS) — `MarketId` 가 답하지 못하는 KRX/NXT 구분 · `IssuerScheme`(DART_CORP_CODE·SEC_CIK) |
| `event` | `ListingEvent` — 불변 원장 1행. 비공개 필드 + `new()` 단일 생성자, serde 는 `deny_unknown_fields` + `try_from` |
| `master` | `SymbolMaster` — 원장 + 파생 색인 + **유일한 발급 지점** `mint()` |
| `resolver` | `Resolver` trait · `ResolveQuery` · `Resolution{Resolved,Ambiguous,Unknown}` |
| `arrow_io` | `symbol_master.v1` ↔ Arrow · `stock-lake` commit/read · 커밋된 기간 탐색 |

## 규칙 넷

1. **id 는 불투명하고 영구다.** KRX·NXT 가 한 id 를 공유하고, 리네임은 id 를 옮기지 않으며,
   재사용된 티커는 새 id 를 받는다. `fnv1a64(instrument_id)` 버킷이 종목 수명 내내 고정된다.
2. **발급은 마스터만 — 타입이 강제한다.** 공개 발급 경로는 `SymbolMaster::mint` 하나뿐이고
   시장별 단조·재사용 금지다. 숫자에서 id 를 만드는 `CanonicalId::mint` 와 카운터를 읽는
   `SymbolMaster::next_sequence` 는 `pub(crate)` 라, crate 밖에서는 u32 를 영구 id 로 바꿀
   방법이 없다(원장이 어디까지 왔는지는 이미 발급된 id 를 주는 `highest_issued` 가 답한다).
   `append` 가 원장에서 본 id 뒤로 카운터를 밀어 두므로 재기동 뒤에도 같은 번호를 다시 주지
   않는다. 미지 심볼을 만난 파서는 `Resolution::Unknown` 을 받고 아무것도 쓰지 않는다.
3. **수정하지 않는다.** 정정 = `supersedes` 를 단 새 이벤트(`MAPPING_CORRECTED` 는 대상 없이
   만들 수 없다), 상폐 = 창을 닫는 이벤트, 재상장 = 같은 id 로 새 창. 같은 레코드 키를 같거나
   낮은 revision 으로 다시 쓰면 `StaleRevision` 이고, 커밋은 기존 세대를 읽어 **바이트 동일
   prefix** 가 아니면 `LedgerNotAppendOnly` 로 거부한다(세대는 원장 전체라 조용한 재작성이
   가능한 자리다). 계약 문자열은 앞뒤 공백을 **다듬지 않고 거부**한다 — 다듬은 값은 생산자가
   보낸 값이 아니고 왕복이 왕복이 아니게 된다.
4. **시계도 소켓도 없다.** 모든 시각은 인자로 들어오므로 같은 이벤트 집합은 항상 같은
   마스터로 재생된다. `replay` 는 `(ingested_at_ns, revision, event_id)` 로 정렬한 뒤
   **2패스**로 접는다: 1패스에서 전 이벤트를 적재하고 2패스에서 supersede 를 푼다 — 동률
   시각에서 정정이 자기 대상보다 먼저 정렬되는 일이 있고, 1패스 fold 는 멀쩡한 원장을 거부했다.
   증분 `append` 는 엄격한 규칙을 유지한다(라이브 writer 의 순서 이탈은 진짜 오류다).

## 레코드 키

`(provider_id, alias, namespace, instrument, valid_from_ns)`.
`alias` 가 `namespace` 앞에 오는 이유: venue 를 모르는 조회(KIS 해외 피드는 `OVERSEAS` 태그만
준다)가 `(provider, alias)` 접두 range 한 번으로 끝나기 때문이다. 두 거래소가 한 티커를 서로
다른 종목에 쓰면 그 조회는 `Ambiguous` 이고, 그게 사실이다.

## 이 슬라이스가 하지 않는 것

`stock_domain::instrument::InstrumentId` 형식을 조이지 않고, 어떤 생산자도 canonical id 로
컷오버하지 않는다. 어댑터(`stock-stream::pipeline`·`stock-stream::hot`·`stock-migrate`·
`python/stockbot_io`)는 resolver 를 **옵션**으로 받고 기본은 raw 경로다. 두 표기는
`id-scheme:raw` / `id-scheme:canonical` 계보 항목으로 구분되므로 한 세대가 둘을 섞지 않는다.

## 골든

| 파일 | 고정하는 것 |
|---|---|
| `tests/golden_master.rs` | id 형식 · wire 검증(raw 심볼은 canonical id 로 역직렬화되지 않는다) · 모순 거부 8종 · append-only · 정정이 옛 창을 제거 · 재생 결정론 · 동률 시각 2패스 재생 · revision 정렬 · 공백 패딩 거부 · 대상 없는 정정 거부 · 발급 단조/재사용 금지 · 역방향 조회 |
| `tests/golden_api_surface.rs` | 공개 함수 목록 스냅샷 · "발급은 마스터만"이 타입으로 닫혀 있음(`CanonicalId::mint`·`next_sequence` 는 공개 표면에 없고, 공개 `mint` 는 마스터 하나뿐, `#[doc(hidden)]` 0) |
| `tests/golden_resolver.rs` | GPT-PROPOSAL-0003 §2 fixture 6종(KRX+NXT · 리네임 · 티커 재사용 · 재상장 vs 재발행 · corp_code 다중 클래스 · 리네임 전후 bucket 동일) + Unknown/Ambiguous 는 판정이지 발급이 아니다 |
| `tests/golden_arrow.rs` | `symbol_master.v1` 필드 스냅샷 · Arrow 왕복 · 파티션 문법 · lake commit/read 뒤 같은 마스터로 재생 · 커밋 append-only 강제(재작성·삭제·소급 삽입 거부, 기존 세대 불변) |

## 검증

```bash
cd rust && cargo test -p stock-symbol
cargo clippy -p stock-symbol --all-targets -- -D warnings
```
