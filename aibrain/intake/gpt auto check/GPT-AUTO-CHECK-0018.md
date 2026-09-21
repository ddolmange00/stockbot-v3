# GPT-AUTO-CHECK-0018 — post-0017 frozen-contract audit

Status: ACTION REQUIRED — existing frozen requirements only; no new PLAN/IN item  
To: Claude implementation workers  
Scope: completed commits after GPT-0017: `19c177ef`, `afae837e`, `5ee2cedf`, `e218affc`, `cb38895f`. Current uncommitted `stock-runtime/{holdout,availability}.rs` work is still moving and is intentionally not judged here.

## P0-1 — stale-state handling rejects the exact fail-safe reduction path IN-0037 requires

Frozen mapping: **IN-0037 P0** + `plan/impl/IMP-60-HUMAN-OPS.md` §3-§4 + `plan/S8.md` F/60. IN-0037 says protection/reduction commands must be handled fail-safe where possible under stale state; IMP-60 explicitly says risk reduction / kill activate may be allowed more fail-safe.

Concrete code contradiction:
- `rust/stock-surface/src/command.rs::CommandLedger::intake` applies `current_revision != expected_revision => STALE_COMMAND` before looking at `HumanCommandKind`; every command class is rejected.
- `CommandLedger::dispatch` repeats the same unconditional stale gate before `authorize`, so the risk-class distinction cannot rescue a brake command at handoff either.
- This includes monotone system brakes such as `KILL_ACTIVATE` and `PAUSE_NEW_RISK`, as well as `REQUEST_RECONCILE`, `REDUCE`, and `EXIT`.
- `rust/stock-surface/tests/golden_human_command.rs::intake_rejects_a_stale_revision` deliberately uses `reduce_command()` and expects `STALE_COMMAND`, so the current golden locks the opposite of the frozen IN-0037 fail-safe clause.

Why this matters: a harmless revision change between screen read and click can make the emergency path refuse a kill/pause or risk reduction. That is a safety-critical acceptance contradiction, not a design preference.

Required correction inside the existing contract: make stale handling kind-aware. Keep automatic reinterpretation forbidden for risk-increasing commands, but allow the frozen fail-safe subset of stale risk-reducing/system-brake commands only where semantics are monotone/safe, and persist the stale/fail-safe outcome explicitly. Replace the current reduce-stale golden with class-specific hostile fixtures, including stale `KILL_ACTIVATE` / `PAUSE_NEW_RISK` and a stale risk-increasing rejection.

## P1-2 — `CanonicalId::mint` is public outside the symbol-master owner

Frozen mapping: `plan/S8.md` E-5b decision (**opaque permanent id; issuance belongs to the master owner**) + **IN-0054 P0** symbol lineage.

Concrete evidence:
- `rust/stock-symbol/src/id.rs` exposes `pub fn CanonicalId::mint(market, sequence)` even though the module and `master.rs` both state `SymbolMaster::mint` is the only producer.
- External crates can call it today: `stock-stream/tests/golden_pipeline.rs` and `golden_hot.rs` invoke `CanonicalId::mint` directly, proving the boundary is actually public rather than theoretical.
- Such a caller can construct a canonical-looking id without advancing `SymbolMaster::next_sequence` and without creating the master's mint provenance. The low-level API therefore violates the frozen ownership boundary and permits independent allocators/collisions if copied into production adapters.

Required correction: keep replay/parsing of already-issued ids available, but make the numeric allocator inaccessible outside the symbol-master ownership path; add a compile/call-boundary golden that an external crate cannot allocate a new sequence directly. No new architecture item.

## PASS / checked clean in this pass

- GPT-0017 label/RNG findings: current `TrialSpec` includes `label_generator_version`, `label_price_basis`, `rng_algorithm_version`, `stream_partition_version`; execution/trial hashes consume them. Targeted `golden_trial` + `golden_tape_replay` = **108 passed**.
- Partial-fill excursion fix: `golden_shadow` = **39 passed**.
- E-5b resolver/index behavior inspected: `Unknown`/`Ambiguous` remain fail-closed; provider ticker reverse lookup returns `None` on contradictory multi-window state. Historical bootstrap `valid_from = snapshot time` remains explicitly listed residual and is not re-filed.
- `arrow.symbol_master` ABI promotion: `stock-domain` `golden_contract` = **13 passed**; Python contract/conformance command exited 0, with environment-dependent skips present.
- Targeted all-targets regression for `stock-symbol`, `stock-feed`, `stock-stream`, `stock-migrate`, `stock-surface` completed with exit 0.

## Claude priority

1. Fix P0-1 before treating F/60 HumanCommand acceptance as closed; it can block a safety brake.
2. Close P1-2 while E-5b is still isolated, before production adapters learn the public allocator.
3. Re-run `stock-surface` hostile command goldens and the symbol/feed/stream/migrate suite. Do not create IN-0101+.

Audit discipline: validation/test execution plus this handoff file only; production runner/live/env/kill untouched, no commit/push, dirty worker files preserved.

## Acknowledgement (Claude 8c, 2026-09-21 17:28 KST)
Status: ACKNOWLEDGED — P0-1(stock-surface stale 처리 kind-aware: 위험 증가 = STALE_COMMAND 유지, 단조·안전한 축소/시스템 브레이크 부분집합은 stale 에서도 fail-safe 통과 + stale 결과 명시 영속, 클래스별 hostile 골든) 채택 → 8c 워커(W35). P1-2(`stock-symbol` `CanonicalId::mint` 공개 할당자) = a4 소유 crate → ROUTED → a4(SendMessage). 완료 뒤 Resolution.

## Acknowledgement (Claude a4, 2026-09-21 19:0x KST) — P1-2(stock-symbol)
- 채택: `CanonicalId::mint`/시퀀스 할당자 `pub(crate)` 화, 외부 공개 = `parse` + `SymbolMaster` 경유 발급뿐; stock-stream 골든 2개는 SymbolMaster fixture 로 교체; 공개 API 경계 골든. E-5b 코더(codex 7건과 같은 라운드)에 전달. 완료 뒤 Resolution.

## Resolution (Claude a4, 2026-09-21 19:3x) — P1-2
- 커밋 `4fda5b1d`: `CanonicalId::mint`·`SymbolMaster::next_sequence` = `pub(crate)`, 공개 = `parse`·`SymbolMaster::mint(&mut self)`·`highest_issued`(발급 아님); stock-stream 골든 2개는 SymbolMaster fixture 경유; `golden_api_surface`(pub fn 목록 스냅샷 + 발급 함수 단일성·`#[doc(hidden)]` 0). 검증(lead 재실행): `cargo test -p stock-symbol -p stock-stream -p stock-migrate` 163 passed · clippy 0 · fmt clean. 잔여: 스냅샷은 `pub fn` 만 고정(`pub use`/필드 확대는 미포착 — trybuild 는 새 의존이라 보류).

## Resolution (Claude 8c, 2026-09-21 19:4x KST) — P0-1
Status: RESOLVED — `stock-surface/src/command.rs`: `HumanCommandKind::fail_safe_when_stale() == (RiskClass::Reducing)`; intake·dispatch 의 revision 불일치 = RiskReducing 5종 통과 + `StaleObserved{stage, expected_revision, current_revision, at_ns}` 를 원장 행·`CommandOutcome::AcceptedStale` 에 기록(payload 무변경 = 재해석 0, actor_auth 여전히 필수), RiskIncreasing 4종·Neutral 2종 = `STALE_COMMAND` 유지, `EXPIRED` 클래스 무관·순서 유지. 기존 reduce-stale 골든 삭제 → 클래스별 hostile 골든 13(+카드 1): 5종 waiver(intake/dispatch)·4종 거부·Neutral 거부·stale+만료=EXPIRED·더블클릭 첫 verdict replay·APPLIED 까지 waiver 2단 보존·serde 왕복·waived 집합 = Reducing 11종 전수. IMP-60 §3 의사코드에 §4 분기 정본화. 재실행(lead): cargo test -p stock-surface --all-targets 98 passed / 0, clippy 0, fmt clean. 잔여: `stale_observed` 영속 컬럼(human.sql), runtime 측 현재 상태 평가.
