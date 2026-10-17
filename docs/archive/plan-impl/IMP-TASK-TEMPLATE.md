# IMP-TASK-TEMPLATE — Claude/Codex 구현 작업 양식

> 이 양식은 계획을 새로 만드는 문서가 아니다. 고정된 PLAN/STRATEGY/ARCHITECTURE를 코드로 옮길 때 빠뜨리지 않게 하는 작업 템플릿이다.

## 1. 작업 시작 선언

    TASK:
    ladder_stage:
    plan_ids:
    canonical_sections:
    implementation_guide:
    files_expected_to_change:
    files_forbidden_to_change:

## 2. 구현 전 6개

    INPUT:
    OUTPUT:
    OWNER:
    INVARIANTS:
    ACCEPTANCE:
    FORBIDDEN:

예시:

    INPUT:
      ValidatedOrderIntent + broker/account snapshot
    OUTPUT:
      PreflightPermit | PreflightDeny
    OWNER:
      stock-execution
    INVARIANTS:
      no strategy scoring
      no broker submit
      expected position/account revision required
    ACCEPTANCE:
      stale revision / invalid tick / no buying power fixtures
    FORBIDDEN:
      default allow on provider/broker error

## 3. 기존 코드 대조

반드시 표 작성:

| 의미 | 기존 Python source | 새 Rust owner | parity fixture | retire stage |
|---|---|---|---|---|
| 예: ATR | stockbot/... | stock-data | fixture/atr.json | 95 |
| 예: stop PM | stockbot/... | stock-position | golden_pm.rs | 95 |

기존 코드가 이상해도 임의로 "개선"해서 parity를 깨지 않는다.
기존이 명확한 버그면:
- legacy expected
- corrected target
두 결과를 fixture로 남기고 SPEC_CONFLICT/KNOWN_LEGACY_BUG로 분류한다.

## 4. 코드 작성 순서

    type/schema
      -> constructor validation
      -> pure reducer/function
      -> persistence serialization
      -> adapter
      -> orchestration
      -> surface
      -> test

순서를 거꾸로 하지 않는다.

## 5. 파일별 구현 리뷰

각 수정 파일마다 답한다.

    owner:
    pure_or_io:
    authoritative_state:
    failure_mode:
    duplicate_behavior:
    restart_behavior:
    version/revision axis:
    metrics:
    tests:

## 6. 테스트 목록

최소:

    HAPPY:
    BOUNDARY:
    MISSING/MALFORMED:
    DUPLICATE:
    RESTART:
    RACE/CONCURRENCY:
    VERSION-MISMATCH:
    PERFORMANCE (해당 시):

실행하지 않았으면 NOT_RUN.

## 7. SPEC_CONFLICT 템플릿

    SPEC_CONFLICT
    canonical:
    current_code:
    conflict:
    proposed:
    why:
    affected_plan_ids:
    affected_checks:
    blocked_files:
    status: WAIT

이 상태에서 임의 구현 계속 금지.

## 8. 완료 보고

    [원인]
    [구현]
    [불변식]
    [변경 파일]
    [테스트 명령]
    [PASS/FAIL/NOT_RUN]
    [성능]
    [evidence paths]
    [retired legacy path]
    [remaining risk]

"완료"라는 단어는 acceptance evidence가 있을 때만.

## 9. 코드 리뷰어가 확인할 grep

Rust trading core:

    unbounded_channel
    unwrap(
    expect(
    SystemTime::now
    std::fs::
    reqwest::
    f64
    TODO
    FIXME

각 grep 결과는 문맥을 봐야 한다. 무조건 0이 목표가 아니라 금지 경계 위반 0이 목표다.

## 10. 변경 후 문서

코드가 canonical spec과 정확히 일치하면 문서 재작성 필요 없다.
구현 사실/경로가 새로 생겼다면 [목표]→[코드] 표기와 실제 symbol/path만 최소 갱신.
완료 이력은 CHANGELOG로 이동.
