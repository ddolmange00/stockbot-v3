# flow_V2 Document Consolidation Implementation Plan

**Goal:** `flow_V2/`를 제품 Phase 1의 읽기 쉬운 실행 문서 집합으로 축소하고, 구식·중복·빈 뼈대 문서가 Claude나 서브에이전트의 근거로 재사용되지 않게 한다.

**Architecture:** 루트 SSOT는 `PHASES.md → flow_V2/PLAN.md`로 유지한다. 각 계층은 `plan.md`(열린 작업·완료 게이트)와 `README.md`(현재 구현 사실)만 남기고, 완료 캠페인 로그는 `docs/phases_archive.md`로 압축한다. 실제 참조 그래프와 파일 존재 검증을 통과한 뒤에만 중복 파일을 삭제한다.

**Tech Stack:** Markdown, `rg`, Git, Python 기반 링크·드리프트 검사, pytest

---

### Task 1: 참조 그래프와 보존 기준 고정

**Files:**
- Modify: `flow_V2/README.md`
- Modify: `flow_V2/PLAN.md`

- [x] `flow_V2/**/*.md`의 실제 Markdown 링크를 상대경로로 해석해 inbound 참조를 집계한다.
- [x] `PLAN.md`, `FLOW_MAP.md`, `SYSTEM_CHECKLIST.md`, 계층별 `plan.md`·`README.md`를 보존 대상으로 고정한다.
- [x] 완료 기록은 archive, 열린 작업은 SH-ID, 구현 사실은 README라는 소유 규칙을 명시한다.

### Task 2: 계층별 계획 통합

**Files:**
- Modify: `flow_V2/{observe,levels,strategy,entry,risk,execute,manage,learn,infra,shared,surface}/plan.md`
- Modify: `flow_V2/{observe,levels,strategy,entry,risk,execute,manage,learn,infra,shared,surface}/README.md`
- Modify: `docs/phases_archive.md`

- [x] 각 `plan.md`를 관련 SH-ID, 검증된 기준선, 열린 작업, 완료 게이트, 구현 README 포인터로 축약한다.
- [x] 완료 캠페인 서술에서 현재에도 필요한 사실만 README에 남기고 장문 완료 로그는 archive 한 섹션으로 압축한다.
- [x] 전략·진입·관리의 분산 설계문서에서 아직 열린 계약만 소유 계층 `plan.md`로 병합한다.

### Task 3: 중복·빈·구식 파일 제거

**Files:**
- Delete: `flow_V2/00_MASTER_PLAN.md`
- Delete: `flow_V2/02_external_ideas.md`
- Delete: `flow_V2/*/goal.md`
- Delete: `flow_V2/*/research.md`
- Delete: `flow_V2/entry/design_C1.md`
- Delete: `flow_V2/manage/plan_rescenario_pattern.md`
- Delete: `flow_V2/manage/plan_situational_context.md`
- Delete: `flow_V2/strategy/plan_entry_band_invalidation.md`
- Delete: `flow_V2/strategy/plan_scenario_templates.md`
- Delete: `flow_V2/strategy/plan_stop_placement.md`
- Delete: `flow_V2/plan_desk_report.md`

- [x] 삭제 전 열린 항목과 근거 포인터가 보존 파일에 병합됐는지 대조한다.
- [x] 모든 현행 inbound 링크를 새 SSOT로 교체한다.
- [x] `.DS_Store`는 추적 대상이 아니며 문서 수 집계에서 제외한다.

### Task 4: 전역 지침과 참조 갱신

**Files:**
- Modify: `AGENTS.md`
- Modify: `CLAUDE.md`
- Modify: `.claude/agents/_SHARED_DOCTRINE.md`
- Modify: `.claude/rules/workflow.md`
- Modify: `PHASES.md`
- Modify: `trade/README.md`
- Modify: `us_flow/README.md`
- Modify: `scripts/aibrain/prompt_drift_audit.py`
- Test: `tests/unit/test_prompt_drift_audit.py`

- [x] 지침의 문서 읽기 순서를 `PLAN.md → 계층 plan.md → 계층 README.md`로 통일한다.
- [x] prompt drift 감사 범위에 `AGENTS.md`, `CLAUDE.md`, `flow_V2/PLAN.md`를 포함한다.
- [x] 삭제 파일명과 구 패키지명을 현행 지침에서 0건으로 만든다. 역사 archive는 실행 근거에서 제외한다.

### Task 5: 검증

**Files:**
- Verify only

- [x] `.venv/bin/python scripts/aibrain/prompt_drift_audit.py`가 성공하는지 확인한다.
- [x] `.venv/bin/python -m pytest tests/unit/test_prompt_drift_audit.py tests/unit/test_aibrain_state.py tests/unit/test_claude_hook_guards.py -q`를 실행한다.
- [x] 삭제한 파일의 현행 inbound 링크가 0인지 재집계한다.
- [x] Markdown 로컬 링크, aibrain manifest/state/intake/cursor, plist, Ruff, `git diff --check`를 검증한다.
