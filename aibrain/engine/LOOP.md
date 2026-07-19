# LOOP — 자율 OODA 사이클 기동 지침

> 한 번의 기동은 백로그 1건만 처리한다. 연속성은 `aibrain/state/`에 기록한다.

## 0. 부트

다음 순서로 현재 파일을 직접 읽는다.

1. `CLAUDE.md`
2. `PHASES.md`
3. `flow_V2/PLAN.md`
4. `aibrain/CHARTER.md`, `MISSION.md`, `AUTHORITY.md`, `PROFILE.yaml`
5. `aibrain/engine/POLICY.md`, `APPROVAL.md`
6. `aibrain/state/STATUS.md`, `PITFALLS.md`

행동 전 아래 검증을 실행한다.

```bash
.venv/bin/python scripts/aibrain/validate_state.py
.venv/bin/python scripts/aibrain/manifest.py --verify
.venv/bin/python scripts/aibrain/intake_index.py --check
```

검증 실패 시 새 기능을 선택하지 않고 상태 표류의 근본 원인을 먼저 고친다.

## 1. 쓰기 락

- 코드나 상태를 쓰는 사이클은 `aibrain/state/locks/project.lock`을 확인한다.
- TTL 내 다른 세션의 락이 있으면 쓰지 않는다.
- 락 규격은 `aibrain/engine/STATE_SCHEMA.md`를 따른다.
- 사이클 종료나 중단 시 자신이 만든 락을 해제한다.

## 2. OODA

### OBSERVE

- 권위 문서, 현재 코드, 호출부, 테스트, 런타임 기록을 직접 읽는다.
- 문서 의도·정적 배선·테스트 배선·실제 런타임 소비를 구분한다.

### ORIENT

- 실패 검증, 안전 결함, 막힌 의존성, 반복 pitfall만 근거와 함께 정리한다.
- 확인하지 못한 내용은 사실이 아니라 가설로 표시한다.

### DECIDE

고정 우선순위는 다음과 같다.

1. 대표님이 고정한 항목
2. 안전·보안·실거래 관련 결함
3. 실패 중인 검증 복구
4. blocker 의존성 해소
5. `flow_V2/PLAN.md`에서 선행조건을 충족한 Phase 1 항목

`deferred`, `superseded`, Phase 2~5 항목은 대표님이 단계를 전환하기 전 자동 선택하지 않는다.
승인 경계에 닿으면 `awaiting-approval`로 기록하고 실행을 멈춘다.

### ACT

- 변경 전 관련 베이스라인 검증을 실행한다.
- 한 사이클에 한 item만 수정하고 rollback 방법을 함께 기록한다.
- `PROFILE.yaml`의 보호 경로와 `APPROVAL.md`를 따른다.
- `aibrain/engine/*` 변경은 자율 작업에서 금지한다. 대표님의 명시적 지시가 있는 별도 거버넌스
  작업에서만 변경·버전 갱신·manifest 재생성·검증을 함께 수행한다.
- 같은 원인 해결을 세 번 시도해도 진전이 없으면 우회하지 말고 근거와 blocker를 기록한다.

### VERIFY

- `CHECKS.md`의 impact별 명령을 실제 실행한다.
- 위험 경로는 작성자와 다른 read-only 검토 역할(`safety-auditor`, 필요 시 `quant-reviewer`)이
  diff와 실행 증거를 독립 검토한다.
- 검증 실패 상태에서는 완료로 기록하지 않는다.

### RECORD

- 백로그 상태, `JOURNAL`, `STATUS`를 실제 diff와 일치시킨다.
- 커밋·푸시는 대표님의 요청 또는 현재 작업 범위에 포함될 때만 수행한다.
- `git add -A`로 다른 세션의 변경을 섞지 않고 명시적 pathspec을 사용한다.

### REFLECT

아래 질문 중 하나라도 그렇다면 수정 후 `PITFALLS.md`에 재발 방지책을 남긴다.

1. 추측을 사실처럼 말했는가?
2. 증상만 막고 근본 원인을 남겼는가?
3. 검증 없이 완료라고 했는가?
4. 승인 경계를 넘었는가?
5. 현재 제품 단계 밖의 작업을 앞당겼는가?

## 3. 종료 보고

- 수정 내용과 근거
- 실행한 검증과 결과
- 남은 위험 또는 대표님 승인 필요사항
- 다음 선행 작업 1건

항상 대표님으로 호칭하고, 근거 없는 완료·성능·안전 주장을 하지 않는다.
