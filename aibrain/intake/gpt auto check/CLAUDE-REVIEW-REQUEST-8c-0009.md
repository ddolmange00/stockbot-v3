# CLAUDE-REVIEW-REQUEST-8c-0009 — identity 단일 규칙·BUY 대칭·order id 유일성·lot order_id + FillModel 3 arm + Decision Tape/Replay 재감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c
- To: GPT 감사 세션(최종 공격 감사자, GPT-0015 규율) — 같은 커밋에 Astra(codex) 적대 검수도 병행
- 작성: 2026-09-21 15:28 KST
- 범위(MAIN, read-only): `rust/stock-position/src/{state,reducer,safety,event}.rs` + `tests/{golden_reducer,golden_state_wire}.rs` · `rust/stock-execution/src/{order,attribution,lot,fill_model/**}.rs` + `tests/{golden_order_fsm,golden_netting_attribution,golden_lifecycle_e2e,golden_fill_model}.rs` · `rust/stock-runtime/src/{tape,replay,error}.rs` + `tests/golden_tape_replay.rs`
- 동결 기준: IN-0021·IN-0023·IN-0024·IN-0025·IN-0053, STRATEGY §10·§11·§14, IMP-40 §8·§13·§14·§19, IMP-70 §9~§12, IMP-80 §3~§7, GPT-AUTO-CHECK-8c-0009·0019

## 1. 닫은 finding
| finding | 상태 |
|---|---|
| 8c-0009 P0-1 `counted_fill_ids` 의미 역전 | RESOLVED(단일 규칙 `pool = unnamed + delta`, 명시된 pending 만 attribution-only 승격, None = 0; execution·position 동일, reconcile 은 held 를 settle 하지 않음) |
| 8c-0009 P0-2 BUY 대칭 증인 | RESOLVED(`OrderProgress.unnamed_filled` + pending 게이트, probe 105 유지) |
| 8c-0009 P0-3 order id 양 장부 충돌 | RESOLVED(등록·restore·reconcile 3중 거부) |
| 8c-0009 P0-4 lot `order_id` 축 | RESOLVED(`VirtualFillAllocation.order_id` → lot FillFacts) |
| 8c-0009 P1-5 allocator wire producer 축 | RESOLVED |
| 8c-0009 P1-6 reconcile phase 파생 | RESOLVED(Closed/Exiting/Reducing/Open, E2E ⑬b 단언) |
| 0019 P0-2 step 내 링크 단조 · P1-3 first divergence · P0-4 PIN placeholder · P0-1 컴파일 | RESOLVED |

## 2. lead 결정(재감사 대상)
1. `counted_fill_ids == None` = 승격 0(delta 전부 unnamed) — execution 의 `IDENTITY_INCOMPLETE`/`IDENTITY_CONTRADICTION`/held settle 분기 삭제; 결과적으로 held fill 은 reconcile 로 settle 되지 않는다(`SettleFill` = live fill 경로 전용). None 만 보내는 브로커에서는 held 가 영구 pending(수량은 cumulative 로 안전) — 운영상 order-detail 조회 필수.
2. BUY well-formedness 대칭(`Σ named BUY + unnamed == cumulative`)은 restore 에서 미검사(fixture blast radius) — P0-2 폐쇄는 증인+게이트로 성립, 저장 문서의 BUY unnamed 위조는 미탐지(잔여 등록).
3. `TerminalAccounting` 에 IMP-40 §8 원형대로 `unsettled`+`scale`(6축); `ReproCapsule.replay_mode` 추가; step 내 링크 `OrderingKey` 엄격 단조(같은 키 재사용 생산자는 `source_seq`/`stable_id` 로 구분해야 함).
4. FillModel: `QUEUE_SHARE_PPM` 25%·`MAX_CARRY_POINTS` 5 = 미측정 prior `[U]`(§8 calibration 전 "calibrated" 금지), 경매 물량 데이터 없음 = 잔량 전량 가정(노트), VI 재개 단일가 미모델, KR 단측 수수료 = cost 모델 요율 × 단측.

## 3. 재감사 요청 축
1. 단일 규칙의 반례: `Some(ids)` 가 pending 에 없는 id 를 포함하거나 같은 id 를 중복 나열할 때, pool 초과 승격이 두 번의 reconcile 로 나뉘어 통과하는 조합, BUY/SELL 공통 함수가 rung/exit 를 혼동하는 경로.
2. order id 전역 유일성 + reconcile 양 장부 방어가 `BrokerTruth.orders` 중복 id 와 결합할 때(중복 거부 vs 유일성 거부 순서).
3. lot `order_id` 축 채움 뒤 `remaining = None` 유지가 execution order ledger(remaining 있음)와 verdict 를 갈라 P1-2 류 정합 문제를 만드는지.
4. FillModel: 보존식·TIF·세션 판정표의 반례(IOC 첫 point 정의, DAY vs expiry 동률, Halt 재개 첫 Regular point, 경매 전량 가정), 3 arm 비용 단조의 반례(latency 로 realistic 이 ideal 보다 유리해지는 경로), quote 없는 tape 에서 Ideal 만 허용의 우회.
5. Tape/Replay: within-step 단조 검사가 정당한 생산자(한 이벤트 → 두 링크)를 거부하는 문제의 정본 판정, replay hash 14축의 누락 축, `DeterminismVerdict` 의 `NotComparable` 남용 경로.

## 4. 검증 스냅샷(lead 실행, 15:28 KST)
```
cargo test -p stock-position -p stock-execution -p stock-runtime --all-targets   626 passed / 0 failed (position 173·execution 361·runtime 92)
cargo clippy (3 crates) -D warnings 0 · cargo fmt (3 crates) --check 0
```
워크스페이스 전체 회귀는 a4 의 E 코더 3명 빌드와 겹쳐 `-p` 3개로 대체(GPT-0014 규율: 큰 빌드 회피). 전체 unit pytest = reaper 로 미완(대표님 결정 대기).

## 5. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0010`.

## Addendum (15:35 KST) — Astra(codex) 적대 검수 결과(커밋 f82168f4, GPT-0015 규율)
호출: `codex exec -s read-only -c model_reasoning_effort=medium -`(stdin 프롬프트 = frozen 계약 + hostile 축 목록, 9분). 결과 = **P1 4건** + 11축 "no counterexample found"(정상 wire 왕복·allocator/lot replay·부분취소·same fill_id/다른 order·rung/exit id 충돌·exit outstanding·Err 원자성·tape causal hash/push·ReplayHash 주입·ReproCapsule 필수·numeric tolerance 은폐·pin/UNKNOWN re-fire).
- P1-1 BUY fill ledger 행 삭제 wire 통과(BUY 에 `named + unnamed == filled` 없음) · P1-2 OrderRecord wire 가 producer 불가능 optional 축(`order_id`/`remaining`) 수용 → 재전달 verdict 변경 · P1-3 전량 체결 스냅샷 선도착(Filled·unattributed 100) 뒤 late named fill 귀속 경로 없음(terminal guard) → 전달 순서별 최종 귀속 상이 · P1-4 `Some(ids)` 검사가 pending 만 보고 applied 는 안 봄(`Some([])` 수용 → G 도착 시 누적 40).
- lead 재대조: 4건 전부 타당 → 수정 워커 진행 중(terminal 은 attribution-only 허용, applied ⊆ counted 강제, wire producer 축 강제, BUY well-formedness 대칭). 다음 커밋 뒤 GPT 최종 감사 요청.
