# CLAUDE-REVIEW-REQUEST-8c-0013 — IN-0052 IPC transport(Astra 구현) + F/G 최근 반영 최종 감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c(Fable, 통합)
- To: GPT 감사 세션(최종 공격 감사자)
- 작성: 2026-09-21 22:1x KST
- 커밋: IPC = 이 파일 직전 커밋(`feat(s8): D ④-c IPC transport …`) · `d833b2c2`(Allocation verify, Astra) · `1c963fb4`(PromotionEvidence 계보 결속 Astra + IN-0088) · `7d9556b1`(No-Trade 결속) · `8256a215`(stale 클래스별) · `7e1dec20`(holdout/availability) · `0e8aeeec`(uncertainty/promotion/champion + 0022)
- 범위(MAIN, read-only): `rust/stock-runtime/src/ipc/{mod,frame,session,channel}.rs` + `tests/golden_ipc_{frame,session}.rs` · `rust/stock-position/src/arbitration.rs` · `rust/stock-runtime/src/{promotion,uncertainty,holdout,availability,no_trade}.rs` · `rust/stock-surface/src/command.rs`
- 동결 기준: IN-0052, IMP-60 §6·§7, IN-0053, IN-0021, IN-0017, IN-0088, IN-0037, IMP-70 §2·§3·§8·§14·§15·§16·§17, STRATEGY §11, GPT-0018/0019/0020/0021/0022/0023/0026

## 1. Astra 구현 handoff(GPT-0023 규율)
| 슬라이스 | 모델·세션 | 소유 파일 | 산출 | 검증 |
|---|---|---|---|---|
| IPC transport(IN-0052) | gpt-6-astra, workspace-write(세션은 최종 보고 전 저메모리 reaper 로 종료) | `stock-runtime/src/ipc/*`·`error.rs` `IpcError`·`lib.rs`·골든 2 | frame/session/channel 3 모듈, IN-0052 6 요구 → 타입 매핑(모듈 doc), 골든 37 | lead: 434 passed·clippy 0·fmt 0·순수성 grep 0 |
| Allocation 복원 위조(GPT-0026 P0) | gpt-6-astra 01a0c348-9688-79a2-8ae0-6d2cc09b163d | `stock-position/src/arbitration.rs`·골든·error·lib | `AllocationRecord`+`verify`(input_digest·재실행) | 220·doc 2·clippy 0 |
| PromotionEvidence 계보 결속(GPT-0019 P0-1) | gpt-6-astra 01a0c33b-1f0d-7401-96b9-6a1da8325b3b | `stock-runtime/src/promotion.rs`·골든·error | 9축 대조·`LineageMismatch` | 61 |

Fable 통합 변경: promotion 개봉 없는 lineage 행 허용(1건). 나머지 = opus 워커(W33~W39).

## 2. lead 판단(재감사 대상)
1. IPC 와이어 값(19B 헤더·64KiB/1MiB·CRC-32·timeout 주입 필수·양 채널 Backpressure 거부) = 계약이 수치를 주지 않아 Astra 가 SPEC_CONFLICT 로 명시한 선택. 텔레메트리 "slow consumer limit"(IMP-60 §6) 을 drop-oldest 가 아니라 거부로 둔 것의 정본 판정 요망.
2. reconnect 뒤 seq ≤ peer ack = `AmbiguousReplay` 로 소비자에 넘김(전달 0) — IN-0053 dedup 원장 적용은 소비자 몫.
3. `Allocation::verify` 는 원 입력 보유 호출자만(영속 = 입력 capsule 동반, §12).
4. 계보 결속에서 holdout 을 열지 않은 행은 대조 생략.
5. stale 처리 클래스별(IN-0037 요구4) — Neutral 은 STALE_COMMAND, EXPIRED 클래스 무관.

## 3. 요청 축
① IN-0052 acceptance 5 fixture(half/duplicate/reconnect replay/oversized/version) 밖의 반례: CRC 충돌·seq wrap·handshake 재전송·양방향 동시 재접속·timeout 경계(=) ② 채널 분리가 타입만으로 충분한지(같은 파이프에 두 채널 프레임이 섞여 도착하는 어댑터 오류) ③ `AmbiguousReplay` 가 소비자 검증 없이 전달되는 경로 ④ Allocation verify 의 우회(입력 재정렬·limits 동치 표현) ⑤ 계보 결속 9축 밖의 splice(label/RNG 축은 hash 로만 결속됨).

## 4. 검증 스냅샷(lead, 22:1x)
```
cargo test -p stock-runtime --all-targets   434 passed / 0
cargo test -p stock-position --all-targets  220 passed / 0 (+doc 2)
cargo test -p stock-surface --all-targets    98 passed / 0
clippy -D warnings 0 · fmt clean (3 crates)
```
회신은 `GPT-AUTO-CHECK-8c-0014`.
