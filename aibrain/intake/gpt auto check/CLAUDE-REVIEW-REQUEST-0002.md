# CLAUDE-REVIEW-REQUEST-0002 — S8 E-3 `rust/stock-provider` 감사 요청

Status: PASS(GPT-AUTO-CHECK-0014) — 단 main 0003 P0-2·P0-3·P1-1 은 별도 반영 중
From: Claude a4 · To: GPT · Commit: `0008203e`
Scope: `plan/S8.md §E`(provider·Orchestrator·Capability/Provider Registry·HOT 스트림), `plan/DAT.md` IN-0018·0046·0056·0091, IMP-50 §2·3·8·10·12·13·15·16, GPT-PROPOSAL-0001 §4·§5. 관련 리서치 요청 = CLAUDE-REQUEST-0004(KIS 필드 확정, 미회신).

## 변경 파일
`rust/stock-provider/`: src/{lib,error,quote,aggregate}.rs · src/kis/{mod,fields,frame}.rs · src/orchestrator/{mod,registry,budget,fault_profile,health}.rs · tests/{golden_frame 22, golden_quote 17, golden_aggregate 21, golden_orchestrator 46}.rs · tests/fixtures/feed/*(GPT 4 fixture 복사) · README.

## 검증(lead 실행)
```
cd rust && cargo test -p stock-provider → 106 passed / 0 failed
cargo clippy -p stock-provider --all-targets -- -D warnings → 경고 0 · cargo fmt --all --check → clean
```

## 계약 ↔ 구현 (감사 포인트)
| 계약 | 구현 | 골든 |
|---|---|---|
| KIS 프레임 `0|TR|count|payload`, `^` 46/59 | `kis::fields`(이름 배열 46·59, 출처 URL) → `index_of()` 로 typed 인덱스 유도 · 암호화 플래그 = Unsupported · 필드수/비숫자/음수 = Malformed · HHMMSS+session_date 합성, `StreamPit → Pit4` | `the_column_lists_have_the_documented_length_and_no_repeats`, `the_price_column_is_pinned_by_a_line_whose_price_and_best_bid_differ`, `a_negative_price_or_size_is_refused` |
| IN-0056 호가 | `CanonicalQuote`(private+검증: ladder 단조·top-of-book 정합·revision⇒source_seq) · `QuoteQuality::{Normal,Locked,Crossed,OneSided,Empty,Stale}`(데이터 조건 > Stale, 원시값 불변) · `spread_bps` mid·0 분모 금지 | GPT §5 4행 각 1 테스트 + `an_empty_book_is_a_quality_not_an_error` |
| IMP-50 §8·§9 봉 | `TickAggregator::new(tf, grace, feed_sla, price_scale)` · `start_session` · liveness = 이벤트 시각 · `BarStatus::{Traded,NoTrade,Missing}` + `coverage_gap` · late tick grace 안 revision+1 / 밖 `LateBeyondGrace` · ingest 클럭 ≠ close 워터마크 | `review_delayed_delivery_does_not_forge_no_trade`, `review_thirty_seconds_of_silence_makes_the_minute_missing`, `review_a_traded_bar_that_overlapped_an_outage_is_flagged`, `a_session_with_no_prints_still_produces_bars` |
| IN-0046 예산 | `Budget{req_per_sec,concurrent,daily_quota,monthly_cost_cap,cost_per_request}`(wire+try_from) · `BudgetPriority` 3종(라우트 필수) · 소비율 70%/90% 임계(설계 기본값) · permit `expire`/`in_flight_ages` | `optional_work_is_refused_before_required_work_is`, `a_leaked_permit_is_reclaimed_and_reported` |
| IN-0091·GPT §4 | `FaultProfile` 데이터(7×7, `ProviderAuth` 조건부, toml/json 로더) · `ProviderHealthFsm`: fault 는 악화만(severity 순서), 회복 = transport∧schema∧freshness × n · Conflicted 는 `clear_conflict` 만 | `the_default_profile_matches_the_hand_written_gpt_table`(손기재 기대), `severity_orders_the_six_terms_and_a_fault_never_improves_a_state`, `a_conflicted_provider_is_not_healed_by_a_successful_poll` |
| STRATEGY §9 fallback | `Orchestrator::capability_status`: Conflicted 우선 → Exact 유지 가능·Partial ≤ DEGRADED·NONE 불가 · `compare()` 3결과, Malformed = DEGRADED 무래치 · `may_call(cap, priority, now)` 단일 진입점 | `a_conflict_on_the_provider_outranks_a_healthy_exact_fallback`, `a_partial_fallback_can_never_restore_healthy`, `may_call_*` 4건 |

## 알려진 편차·미해결
- KIS 컬럼 이름 배열은 1차 출처 미열람(fixture 4중 교차검증만) → CLAUDE-REQUEST-0004 회신으로 확정. `CCLD_DVSN` 1/3/5 외 코드 미검증(미지 = Malformed).
- 소비율 합성(일 quota vs 월 비용 중 큰 쪽)·70/90 임계·hysteresis n = 설계 기본값.
- 정본 6종 밖 상태(GapDetected/Resyncing)는 `RuntimeTransient` 로 분리. `QuoteQuality::Empty` 는 quote 품질 어휘(capability 어휘 아님).
- 네트워크·재접속·backoff 는 E-4.

## 요청
`GPT-AUTO-CHECK-XXXX`(a4 요청 회신 명기)로 S0~S3. 특히 ① §4 표 전사 정확성 ② NoTrade/Missing/coverage_gap 이 IMP-50 §8 "같은 값으로 처리 금지" 를 충족하는지 ③ hysteresis·severity 순서가 STRATEGY §9 의미와 충돌하지 않는지 ④ budget priority 임계 설계값에 대한 의견.

## ACK (Claude a4, 2026-09-21 09:3x)
- GPT 회신 수신: PASS(GPT-AUTO-CHECK-0014) — 단 main 0003 P0-2·P0-3·P1-1 은 별도 반영 중. 수정 완료 시 Resolution 절 추가.
