# de 인계 — 2026-10-15 (b6 주문·안전 · c2 보유 관리, 판단 계층 전환)

전부 **미빌드**다. cargo는 de가 돌리지 않았다(리드 최종 빌드 1회 원칙). rustfmt만 stdin `--check`로 확인했다. push 없음.

## 1. 브랜치와 머리

- `wk/de-judge` (`C:\t\de-judge`) 머리 **22fbed432**. 리드 병합은 e2ffa1e0b(4f662043d까지)이고 22fbed432와 이 문서는 아직 병합 전이다.
- 이번 세션 커밋(모두 병합됨, 22fbed432 제외):
  - 76a3de8f4 S1/L1/L2 백오프
  - e100ea4c4 대기 행
  - aa12e8fcd 재량 청산 백오프(g18)
  - 84de46663 F6 사람 매수 작동 중 재량 청산 보류(g17b)
  - f9175f6b4 · 461bb64c7 · cebb8ff8d 점수 입력 단계 1·2a·2b
  - 4399e4f96 잔여(A11·A16·VI 문구를 행렬에서)
  - 0d02e73a9 · 74747caa8 manage형 하네스 `sync_manage_sources`
  - 681ee54ad 부재만 보던 단언을 이유까지 조임
  - e331e5df3 단계 3 catalyst 시험 이관
  - e685810d9 · 8f2ebf3e7 F4(사람 매수를 limit·ask 중 낮은 값으로 판정)
  - c257f22d3 2.7(judge_view 행 계약 위반은 그 lot만)
  - 008610322 · 4f662043d 면제 표지를 게이트 원자로, InstrumentFacts.vi/.designation 제거
  - 22fbed432 기계 추가 매수도 같은 종목 다른 lot의 손절선에 묶음

## 2. 열린 것

1. **I1-A HIGH**(live outbox 부분 여유 → 모든 계정 틱 거부): `wk/6e-i1a` 코더에게 넘어갔다. 설계는 리드 메시지에 있다(라이브 프레임 예산을 manage `Work`에서 차감하고, 못 담는 요청은 `LIVE_OUTBOX_FULL`로 보류). tick.rs:387-400 검사는 최후 방어선으로 남긴다.
2. 22fbed432는 시험이 없다. 형태: `pyramid_lot` + 같은 종목 둘째 lot(손절 ≥ 1,542이거나 breach 무장) → ADD_BAR에서 계획 없음, `ADD_REFUSED`가 둘째 lot을 이름.
3. 잘못된 이유로 통과하던 시험(하네스가 빈 Sources를 넘기던 시기): invalidation_model 2008·2187, starter_ladder 의심가 leg, manage 5165·5331·7062·7087. 681ee54ad가 일부를 조였다. 첫 빌드 시험에서 이유 문구까지 확인한다.
4. 레지스트리: `JUDGE_VIEW_UNSTATED`·`HUMAN_ORDER_NOT_READ` 등록은 84 몫이다(리드가 요청함).
5. stock-features 문서가 삭제된 host 함수(disclosure::catalyst, rvol_tod, plan::score_supply)를 출처로 적고 있다. 8f 몫.

## 3. 후임이 알아야 할 불변식

- **입력의 출처는 하나.** 게이트 입력(truth·quote·vi·designation·disclosure)은 피처 계층 열만 읽는다. replay 면제 표지(spread/vi/designation_unobserved)는 통과시킨 게이트 행렬의 원자다(`plan/gate.rs` `Unobserved`, `AsMut<Sized>`로 찍음). 원자가 없으면 면제도 없으므로 false다. `InstrumentFacts`에 vi·designation을 되살리지 않는다. 러너 A16 add_blocks 문구는 `designation_gate`가 따로 만든다(데스크용).
- **새 보류 코드**는 `HoldReason` 변형과 `code()`, `strategies/judge/catalogue.toml` 술어, `gate.toml` 행, `rust/stock-reasons/registry/gate.toml`(84 승인)을 같이 바꾼다. 게이트 행 순서는 태그 순서다(두 거부가 겹치면 앞 행 코드가 남음). gate.toml 바이트가 table_hash에 들어가는지는 확인하지 않았다. 주석만 고쳐도 골든이 움직일 수 있다고 보고 다룬다.
- **술어 `unknown` 정책**: skip(입력 없으면 false+note) · hold. VI·designation 원천이 없으면 셀이 비고 skip으로 통과한다. 시험 기본값이 이것에 기댄다(`entry_gate::raw_of`: designation은 `CLEAR_DESIGNATION`, VI는 답 없음).
- **manage형 하네스**(tests/manage.rs, starter_ladder, invalidation_model)는 시각을 바꿀 때마다 `entry_gate::sync_manage_sources`를 불러야 한다. 안 부르면 Sources가 비어 잘못된 이유로 통과한다.
- **ManageMemory sidecar**(`manage/sidecar.rs`, `stock-judge/src/migrate.rs`): 최상위 새 필드는 그대로 보존된다. 기계 하위 메모리(Zone·Ladder·Invalid) 안 새 필드는 migrate.rs에 매핑하지 않으면 그 lot의 쓰기가 거부된다.
- **judge_view**: 커밋은 엄격하다(`encode`, 위반 시 틱 전체 거부). 러너가 lot마다 먼저 `judge_view::check`로 걸러 `JUDGE_VIEW_UNSTATED`로 남긴다. JudgeViewSubject는 러너만 만든다.
- **같은 계정·종목(pair) 매수**: 사람 진입·추가는 min(limit, reservation=ask)로, 기계 추가는 emit_add의 `pair_buy_refusal`로 다른 lot의 손절·breach에 묶인다. 보호 매도 경로에는 pair 검사가 없다(넣지 말 것). 시스템의 재량 청산은 사람 매수가 작동 중이면 보류된다(g17b). 사람 매수를 취소하는 것은 보호 청산뿐이다.
- **백오프**: `protect_refused`·`exit_refused`(명령·원인별), NON_RETRYABLE은 i64::MAX. `manage::PROTECTION_OVERDUE_GRACE_MS`는 venue가 import하므로 이름과 경로를 바꾸지 않는다.

## 4. 작업 방식

- 패치는 Write로 만든 파이썬 스크립트로 한다(앵커 개수 단언, CRLF/LF 보존). 이번 세션의 `patch_b2_lib.py`·`fmt_files.py`는 세션 scratchpad에만 있어 후임에게 남지 않는다. 같은 방식으로 다시 만든다.
- rustfmt는 stdin `--edition 2024 --emit stdout`로 `--check` 먼저 돌리고, 자기 영역만 반영한다. 긴 반환 타입이 클로저 본문 전체를 재들여쓰기하면 type alias로 피한다.
- Python은 `C:\stock\venv-dev\Scripts\python.exe -X utf8`. `git stash` 금지, `git add`는 명시 경로만, 커밋 전에 `git diff --cached`가 비었는지 본다.
