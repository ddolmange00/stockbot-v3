# CHECKS — STOCKBOT V3 검증 매트릭스

> 변경 영향에 맞는 검증을 실행한다. 증거 없이 PASS를 선언하지 않는다.

| 분류 | 필수 검증 | 추가 감사 |
|---|---|---|
| `docs-only` | 현행 링크·삭제 참조·권위 드리프트·`git diff --check` | 필요 시 instruction audit |
| `internal-logic` | 영향 pytest + ruff + import smoke | deep-review 선택 |
| `signal/quant` | pytest + ruff + look-ahead·NaN·비용·표본·provenance | `quant-reviewer` |
| `risk/safety` | pytest + ruff + entry/exit gate·kill·reconcile·ownership·복구 | `safety-auditor` + deep-review |
| `learning-loop` | net-of-cost·MFE/MAE·cohort·거절 반사실·표본하한 | `quant-reviewer` |
| `infra/config` | import smoke + mode/boot guard + 경로·권한 + 영향 pytest | 필요 시 `safety-auditor` |
| `external/security` | 비밀 미출력·키 스코프·redaction·boot guard | `safety-auditor` |

## 공통 규칙

- Python은 저장소 venv(Windows `.venv/Scripts/python.exe`, macOS `.venv/bin/python`)를 사용한다.
- 테스트가 실패하면 환경과 호출 스택을 먼저 추적한다. 실패를 무관하다고 숨기지 않는다.
- 검수 에이전트는 finding을 직접 코드로 재검증하고, 확인·기각·미확인을 구분한다.
- 외부 모델 호출은 의무가 아니다. 실행하지 않은 교차검증을 했다고 표기하지 않는다.
- 실제 runtime composition이 확인되지 않으면 구현 완료로 승격하지 않는다.

## 세션 종료

- STATUS 변경 시 `python3 scripts/aibrain/sync_claude_cursor.py` 후 `--check`.
- `python3 scripts/aibrain/validate_state.py`.
- 계획 변경 위치는 `PLAN.md`(전략은 `STRATEGY.md`); 구현 사실은 패키지 README.
- 신규 모듈은 해당 패키지 README와 실제 source tree에 반영한다.
