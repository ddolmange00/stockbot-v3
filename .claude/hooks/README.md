# .claude/hooks — V3 기계 강제 (산문 규칙 → hook)

> 산문(`.claude/rules/security.md`·`aibrain/PROFILE.yaml`)에만 있던 규율을 기계가 강제한다.
> 대표님 "전면 무인 /goal" 결정상, 사람 눈 없는 사이클에서 이 hooks 가 유일 방어선이 된다.
> 보안/경계 규칙의 SSOT 는 여전히 security.md / PROFILE.yaml — hook 은 **집행만**(동적 read).

## 구성 (`.claude/settings.json` 에서 배선)

| hook | event / matcher | 역할 |
|---|---|---|
| `guard_bash_secrets.py` | PreToolUse / `Bash` | env/*.env 출력·비밀변수 echo·`rm -rf`·`git reset --hard`·`git clean -f`·env 커밋 차단 |
| `guard_repo_venv.py` | PreToolUse / `Bash`·`PowerShell` | 저장소 안 venv 인터프리터(`.venv/Scripts/python·pytest`)·`uv run` 실행 차단 — 개발 Python = `C:\stock\venv-dev`(정민님 2026-10-11, AGENTS §5; 러너 컷오버 가드가 저장소 안 인터프리터를 구 매매 데몬으로 셈) |
| `guard_kill_release.py` | PreToolUse / `Bash`·`PowerShell` | `stockctl release\|resume`(킬 해제·재개) 실행 차단 — 정민님 사안(AGENTS §2), 에이전트는 비대화식으로 못 함(wk/2a-paper 안전 감사 2026-10-11). `kill`·`pause` 는 통과 |
| `guard_protected_paths.py` | PreToolUse / `Edit\|Write\|MultiEdit` | PROFILE.yaml protected_paths(env/·data/state/·data/ledger/·data/observe/candidates/·scripts/launchd/) 쓰기 차단, `aibrain/engine/` hard-deny |
| `guard_live_trading_code.py` | PreToolUse / `Edit\|Write\|MultiEdit` | 현행 `trade/·us_trade/·scripts/`에서 실거래 플립·시크릿 리터럴 도입 차단 |
| `session_boot_context.py` | SessionStart / `*` | aibrain 진행 커서(STATUS)·PITFALLS·미커밋·SSOT drift 를 매 세션 주입('하나의 뇌') |

## 계약 (공식 Claude Code hooks, 2026-06-08 확인)

- **stdin** = JSON. `tool_name`, `tool_input.command`(Bash), `tool_input.file_path`(Edit/Write).
- **차단(deny)** = stdout `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"…"}}` + `exit 0`. (exit 2 도 차단이나 JSON 형식 채택.)
- **SessionStart 컨텍스트 주입** = stdout `{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"…"}}` + `exit 0`.
- **fail-open** = 스크립트 에러/timeout/비-2 exit → 도구 **통과**(차단 안 함). 모든 hook 이 fail-open 으로 작성됨(워크플로우 마비 금지).
- **경로** = `${CLAUDE_PROJECT_DIR}` placeholder(절대경로 하드코딩 금지, cwd 미보장).
- **런타임** = system `python3`(3.9). stdlib 만 사용(의존성 0).

## 전역 hook 공존

전역 `~/.claude/settings.json` 이 전 이벤트에 `matcher:""` 로 pixel-agents hook 을 등록한다.
프로젝트 hook 은 전역과 **직렬(additive) 실행**된다(공식: 같은 이벤트 다중 hook 모두 실행).
프로젝트 hook 은 전부 좁은 패턴 + fail-open 이라 전역과 충돌하지 않는다(deny 는 해당 패턴에서만).

## 권한 allowlist (`settings.json` permissions.allow)

read-only 반복 명령(pytest/ruff/validate/sync/git status·log·diff/grep/ls)만 승인 프롬프트 제거.
**쓰기/위험(git commit/push·git add·env·launchd·pip)은 의도적 미등록 = APPROVAL 경계 보존.**
실제 빈번 명령은 `/fewer-permission-prompts` 로 calibration 가능(이 목록은 보수적 seed).
PreToolUse 비밀차단 hook 은 allow 통과 Bash 에도 평가된다(2층 방어).

## 변경 시

- hook 로직 수정 후 `tests/unit/test_claude_hook_guards.py`와 stdin JSON smoke로 block/allow를 검증한다.
- 새 비밀 변수/protected path 는 security.md / PROFILE.yaml(SSOT)에 먼저 추가 → hook 이 자동 반영(PROFILE 동적 read) 또는 `_SECRET_VARS` 갱신.
