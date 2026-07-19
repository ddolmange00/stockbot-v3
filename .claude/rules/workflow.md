# STOCKBOT V3 작업 흐름

## 1. 시작

1. `git status --short`, branch, HEAD를 확인한다.
2. `PHASES.md`, `aibrain/state/STATUS.md`, `flow_V2/PLAN.md`에서 현재 Phase와 SH-ID를 확인한다.
3. 해당 계층 `plan.md`, `README.md`와 실제 코드를 대조한다.
4. dirty worktree의 기존 변경을 사용자 소유로 간주하고 보존한다.

## 2. 계획 문서 위치

- 제품 전체 순서·승격 조건: `PHASES.md`
- Phase 1 열린 작업·우선순위: `flow_V2/PLAN.md`
- 세부 작업계약: `flow_V2/<layer>/plan.md`
- 조사·실사 근거: 같은 계층 `plan.md`
- 구현 사실: 같은 계층 `README.md`
- 완료·폐기 기록: `docs/phases_archive.md`와 git 이력
- 미장 별도 트랙: `us_flow/plan.md`

`docs/phases_detail.md`와 구 설계·감사 문서는 역사 자료다.

**계획 파일 신설 금지 (대표님 2026-07-19 확정 — 우선순위 혼선 방지):**

- 계획의 전 계층 = `PHASES.md` → `flow_V2/PLAN.md`(SH 큐) → `flow_V2/<layer>/plan.md` → 같은 계층
  `README.md`. **이 4층 밖에 계획·설계·체크리스트 파일을 새로 만들지 않는다.**
- 새 작업·발견·잔여는 **기존 파일의 해당 자리에 추가**한다: 전체 순서 변경 → PHASES.md ·
  새 작업 → PLAN.md SH 큐에 ID 부여 · 세부 계약/설계 본문 → 소유 계층 plan.md · 구현 사실 → README.md.
- 별도 트랙 문서(캠페인·리포트·설계 메모)가 필요해 보이면 만들지 말고 소유 계층 plan.md 에 절로
  넣는다. 우선순위는 **PLAN.md 큐 하나**로만 읽힌다 — 여러 파일에 분산된 순서는 곧 유실이다.
- 문서 재편은 열린 잔여의 **항목별 승계 대조 없이 완료 선언 금지**(2026-07-19 재편에서 6건 유실 실사고 —
  granular ID·임계·owner-action 까지 승계 확인).

## 3. 실행 순서

```text
사실 확인 → 문제/성공조건 고정 → 세부 plan → 테스트/재현 → 구현 → 검수 → 문서 동기화
```

- 버그는 stack trace와 데이터 흐름으로 근본 원인을 찾는다.
- 코드 변경은 테스트가 가능한 경우 실패 재현을 먼저 만든다.
- 구현 중 발견한 새 범위는 현재 SH-ID에 속하는지 판정하고, 아니면 작업을 확대하지 않고 소유 SH-ID를 남긴다.
- 실제 runtime composition을 확인하지 않은 기능은 완료 처리하지 않는다.

## 4. 서브에이전트

- 독립적으로 병렬화 가능한 구체 작업에만 사용한다.
- 모든 서브에이전트는 `.claude/agents/_SHARED_DOCTRINE.md`를 먼저 읽는다.
- 탐색은 결론을 주입하지 않고 파일·질문·범위만 전달한다.
- 검증 에이전트는 read-only, 구현 에이전트는 지정 파일만 쓴다.
- lead가 결과와 전체 diff를 직접 재검증한다.

라우팅은 `.claude/agents/README.md`를 따른다.

## 5. 검증

`aibrain/CHECKS.md`의 변경 분류를 따른다. Python 테스트는 시스템 Python이 아니라 `.venv/bin/python`을
사용한다.

```bash
.venv/bin/python -m pytest <영향 테스트> -q
.venv/bin/ruff check <영향 경로>
python3 scripts/aibrain/validate_state.py
python3 scripts/aibrain/sync_claude_cursor.py --check
git diff --check
```

- 실패는 숨기지 않고 환경 문제와 코드 문제를 분리한다.
- 외부 모델/도구 사용은 의무가 아니다. 실행한 검증만 보고한다.
- order-path·risk·kill·recovery는 `safety-auditor`, 신호·측정은 `quant-reviewer`, 전략 승격은
  `strategy-reviewer`의 read-only 감사를 추가한다.

## 6. 문서 동기화

- 전체 Phase 변경 → `PHASES.md`
- 현재 Phase 1 작업 변경 → `flow_V2/PLAN.md`
- 설계·근거 변경 → 해당 계층 `plan.md`; 구현 사실 변경 → `README.md`
- STATUS에는 현재 커서 한 건만 유지
- 장황한 완료 기록 → `docs/phases_archive.md`

삭제한 문서나 경로의 현행 참조가 0인지 검색한다. 역사 기록 안의 문자열은 삭제하지 않되 active instruction과
링크로 사용하지 않는다.

## 7. 보호 작업

대표님 명시 승인 없이는 다음을 수행하지 않는다.

- `env/`·비밀·계좌 설정 변경
- prod/실주문·kill 해제·launchd 활성화
- commit·push·PR
- 사용자 데이터·상태 원장 삭제
- `aibrain/engine/*` 변경

## 8. 완료 보고

- 달성한 결과
- 핵심 변경 파일
- 삭제/병합/역사 격리 항목
- 실행한 검증과 정확한 결과
- 미실행 검증과 잔여 위험
- 다음 SH-ID 또는 대표님 결정 필요사항
