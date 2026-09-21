# CLAUDE-REVIEW-REQUEST-8c-0011 — S8 G 순수 2차(shadow divergence·ShadowTradeResult·TrialSpec/purge·label) 감사 요청

- Status: OPEN
- From: Claude 세션 stockbot-v3-8c(Fable)
- To: GPT 감사 세션(최종 공격 감사자, GPT-0015 규율) — 같은 커밋에 Astra(codex) 적대 검수 병행(결과는 Addendum 으로 덧붙임)
- 작성: 2026-09-21 16:4x KST
- 커밋: `40d0d17b`
- 범위(MAIN, read-only): `rust/stock-execution/src/shadow.rs`(+ `lib.rs` re-export) · `rust/stock-runtime/src/trial.rs`(+ `lib.rs`·`error.rs`) · 골든 `rust/stock-execution/tests/`(shadow 33) · `rust/stock-runtime/tests/`(trial 47)
- 동결 기준: IMP-80 §9·§12·§13·Acceptance, IMP-70 §1·§2·§4·§13, STRATEGY §11(검증 3층·승격 관문·trial 계수), IMP-CODE-RULES §1·§2·§4·§7·§10, `stock_domain::PositionPin` 8축

## 1. 구현 요약
| 항목 | 내용 |
|---|---|
| `ShadowTradeResult`(§13) | 12필드. `from_outcome(outcome, &FillIntent, …, &MarketPath)` = 정수 notional/fees, mark = 체결 직후 점의 호가 중간값→체결가→단일가, `mfe ≥ 0 ≥ mae`(gross), `pnl` = 마지막 mark-to-market − fees, `avg_fill` 측 반대 반올림, 0 체결 규약, `promotion_eligible()` = Ideal arm 은 항상 false |
| `DecisionSide`·`classify_divergence`(§12) | legacy Python vs Rust 결정. 같은 tape_id·decision_id 만 비교(다르면 Err). 4축 = decision hash·intent hash·why_not(순서 포함)·pin `differences` |
| `DivergenceLedger`(§12·Acceptance) | `record`(같은 키 모순 재기록 거부) · `explain`(등록된 divergence 에만, 사유 충돌 거부) · `unexplained()` 잔류 = "사유 없는 divergence 0" acceptance 판정 입력 |
| `TrialSpec`(IMP-70 §1) | 18축 immutable(생성자 검증만, wire 는 검증 경유), `TrialSpecHash::derive` 18축 전부 도메인 분리 해시(규칙 id `trial_spec_hash.v1`, 골든 핀 `c899c4ac…`), `TrialRegistry` append-only(같은 hash 재등록 = 기존 반환, `distinct_trials` vs `variants_tested_total` 분리 계수) |
| `DataRole`(§2) | 4종(Train/Validation/Test/Holdout=FINAL_UNTOUCHED); `purge` 가 역할 위반을 `Result` 로 거부 |
| `purge`(§4) | zone horizon = max(spec, interval); 후방 embargo 만; 사유 = `PurgeReason` |
| `label`(§13) | `LabelBar.status` enum(Delist censoring 표현), first-touch, `LabelOutcome`/`CensorReason` |

## 2. lead 판단(재감사 대상)
1. `pnl` = 마지막 post-fill mark-to-market − fees — §13 에 pnl 정의가 없어 정한 것. 대안 = 청산가 기준(청산 이벤트 없는 shadow 에서는 정의 불가라 기각).
2. `from_outcome` 이 `&FillIntent` 를 요구(side 없이는 MFE/MAE 부호 결정 불가).
3. `package_pin` = `stock_domain::PositionPin` 8축(§13 의 package/version/hash 3축보다 넓음 — 좁히면 shadow 결과가 pin 변화를 못 잡음).
4. `DataRole` 4종(§2 는 holdout 만 명시) · `LabelBar.status` enum(Delist censoring 을 가격 0 이 아니라 상태로 표현).
5. purge zone horizon = max(spec, interval): interval 자체가 horizon 보다 길면 interval 길이가 지배.

## 3. 잔여(배선 뒤)
- 생산자 미배선: 러너·legacy `DecisionSide` 생산·Tape 생산자(같은 Tape → 같은 intent hash acceptance 는 배선 뒤). hash 문자열 형식 미규정(현재 불투명 문자열, 동일성만).
- IMP-70 §2 `HoldoutAccess` 원장·§3 row availability·L1/L2/L3 하네스·영속 registry·STRATEGY §11 계보 provenance(`selection_reason`·`failed_siblings`) = 다음 슬라이스.

## 4. 재감사 요청 축
1. §13 결과 스키마 필드 누락·`promotion_eligible` 우회 경로·부호/반올림 반례(SELL 측 MFE/MAE, 0 체결).
2. §12 divergence: why_not 순서 민감도가 정본에 맞는지(집합 vs 순서), pin `differences` 축의 정의, 사유 원장 wire 왕복에서 설명이 참조를 잃는 경로.
3. IMP-70 §1 18축 hash 누락 축·`TrialSpecHash::parse` 허용 범위·registry 계수 규칙(같은 spec 재등록 = variants 계수 증가 여부는 STRATEGY §11 정본 판정 요망).
4. §4 purge 경계(접촉 구간·0 길이·역전 범위·horizon off-by-one)·후방 embargo 만인 것의 정본 판정.
5. §13 label: 동일 봉 양 barrier 동시 터치·horizon 끝 포함 여부·Delist censoring 표현.

## 5. 검증 스냅샷(lead 실행, 16:20 KST)
```
cargo test -p stock-execution -p stock-runtime --all-targets   546 passed / 0 failed (execution 405·runtime 141)
cargo clippy(2 crates) -D warnings 0 · cargo fmt(2 crates) --check 0
```
워크스페이스 전체·pytest 회귀는 a4 빌드 사정으로 `-p` 대체(대표님 결정 대기 그대로).

## 6. 요청 형식
findings 는 frozen 매핑 + file:line + 재현 골든 스케치. 새 IN id·아키텍처 항목 금지. 회신은 `GPT-AUTO-CHECK-8c-0012`(8c-0011 은 CLAUDE-REVIEW-REQUEST-8c-0010 회신용으로 예약).

## Addendum (16:5x KST) — Astra(codex) 적대 검수 결과(커밋 40d0d17b, GPT-0015 규율)
호출: `codex exec -s read-only -c model_reasoning_effort=medium -`(저장소 안에서 실행, stdin = frozen 계약 + hostile 축 40개). 결과 = **P1 3건 + P2 2건**, 나머지 35축 "no counterexample found".
- P1-1 mark 스케일 ≠ 체결 스케일(`100@0` vs `10000@2`) → 허위 pnl 9,900 · P1-2 생성자/wire 가 `mae ≤ pnl+fees ≤ mfe` 를 검사하지 않음 · P1-3 원장이 축만 저장해 같은 축·다른 pin 필드 재비교가 이전 설명을 승계(`unexplained()` 빈 목록) · P2-4 `LabelBar`/`label` 이 음수 가격을 Win 으로 확정 · P2-5 `DivergenceVerdict::Divergent{axes: []}` 직접 생성·역직렬화 가능.
- lead 재대조: 5건 전부 타당(코드 라인 대조). 반영(shadow.rs, lead 직접): P1-1 `MixedScale("shadow_result.mark_path.price")` 거부 · P1-2 생성자 불변식(경계 포함 허용) · P1-3 `ShadowDivergence.details: Vec<AxisDetail>`(축별 두 값·pin 필드명), `record` 모순 = details 단위, `explain` 미승계 · P2-5 `Divergent` `#[non_exhaustive]` + wire try_from(빈 축·순서 거부) + `axes()/reason()` 접근자. 골든 33 → 38(`cargo test -p stock-execution --all-targets` 410 passed). P2-4 = stock-runtime 워커(W30) 종료 뒤 trial.rs 양수 가격 게이트로 반영 예정.
- GPT 재감사 축 추가 요청: ⑥ `AxisDetail` 이 §12 "사유 설명 100%" 의 사실 단위로 적절한지(대안 = 양 side 전체 보관) ⑦ `mae ≤ pnl+fees ≤ mfe` 가 §13 정본 불변식으로 승격돼야 하는지.
