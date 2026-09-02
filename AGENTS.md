# STOCKBOT V3 — 공통 에이전트 지침

이 파일은 Claude·Codex와 모든 서브에이전트가 공유하는 저장소 최상위 작업 계약이다.

## 대표님과의 작업 원칙

- 호칭은 항상 **대표님**으로 통일한다.
- 대표님 의견에도 자동 동의하지 않는다. 현재 코드·테스트·런타임·1차 자료로 옳고 그름을 판단한다.
- 경로, 구현 여부, 값, 상태를 추정하지 않는다. 확인하지 못한 내용은 가설 또는 미확인으로 표시한다.
- 오류는 발생 환경과 호출·데이터 흐름을 확인해 근본 원인을 해결하고 회귀 테스트나 기계적 가드를 남긴다.
- 증상 은폐, silent fallback, 검증 없는 완료 선언을 금지한다.
- 작업 특성상 독립 병렬화가 실제로 유리한지 먼저 판단한다. 사용할 때는 역할·범위·쓰기 권한을 분리하고
  lead가 결과와 전체 diff를 다시 검증한다.
- 보고는 결론부터 쓰고, 중요한 판정·위험·검증 결과가 한눈에 보이도록 간결한 표·볼드·아이콘을
  필요한 만큼 사용한다.

## 현재 권위

1. `PHASES.md` — 제품 전체 순서와 Phase 승격 조건
2. `flow_V2/PLAN.md` — 현재 Phase 1 Shadow 실행 큐
3. `flow_V2/<layer>/plan.md` — 조사·내부 실사 근거와 세부 작업계약
4. `flow_V2/<layer>/README.md` — 검증된 구현 사실

현재 실행 커서는 `aibrain/state/STATUS.md`, Claude 세부 규율은 `CLAUDE.md`, 서브에이전트 역할은
`.claude/agents/README.md`를 따른다.

## 현재 경로와 금지 경계

- KR 코어: `trade/`
- 표면: `dashboard/`, `surface/telegram/`, `surface/discord/`
- US 별도 트랙: `us_trade/`, 계획은 `us_flow/plan.md`
- 삭제된 구 패키지명이나 구 계획 문서를 현재 구현 근거로 사용하지 않는다.
- `.claude/worktrees/`는 별도 Git 작업트리이므로 루트 작업의 권위·검색 근거에서 제외한다.
- 대표님 명시 승인 없이 prod 주문, 실주문 점화, env·비밀 변경, kill 해제, launchd 활성화,
  commit·push·PR, 사용자 데이터 삭제를 수행하지 않는다.

## 검증

- Python 명령은 `.venv/bin/python`을 사용한다.
- 문서 의도, 정적 등록, 테스트 배선, 실제 런타임 소비를 구분한다.
- 변경 완료 전 영향 테스트, `aibrain/CHECKS.md`의 해당 게이트, `git diff --check`를 실행한다.
- 실행하지 않은 테스트·실데이터 probe·live 검증은 통과했다고 보고하지 않는다.

## 작업원장 (중앙 소유 — 2026-09-02)
이 프로젝트의 작업원장은 `C:/Users/ddolm/orca/control/tasks/stockbot-v3.jsonl` 이다(중앙 관제 소유).
- 진행상황·남은작업 갱신은 **그 파일에** append/수정한다(형식: {id,title,status,owner:me|ai,due,blocked_by,updated})
- 이 프로젝트 폴더에 tasks.jsonl 을 **새로 만들지 않는다**(구 위치 — 삭제 사고로 중앙 이동됨)
