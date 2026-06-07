# STATE_SCHEMA — 상태 파일 규격 (엔진 불변)

> 무상태 세션이 drift·중복 없이 재개하려면 상태가 **기계 판독 가능**해야 한다.
> Markdown 산문만으로는 merge conflict·표류가 난다.

state 스키마 버전: 1 (`state/VERSION`에 기록)

---

## 1. Backlog item — `state/backlog/<ID>.md`

ID 형식: `AB-0001` (zero-padded, 단조 증가). 한 파일 = 한 item.
YAML frontmatter + 본문(근거·메모).

```markdown
---
id: AB-0001
title: <한 줄>
status: backlog        # backlog | in-progress | awaiting-approval | done | rejected | deferred
priority: P2           # P0(safety) | P1 | P2 | P3
impact_scope: [code-quality]   # 예: revenue | code-quality | infra | docs
tags: []
claimed_by: null       # session_id (in-progress일 때)
lease_until: null       # 점유 만료 시각 (UTC)
depends_on: []          # [AB-0002, ...]
touched_paths: []       # 예상 변경 경로 (protected_paths 교차 체크용)
approval_required: false   # APPROVAL 경계 여부 (true면 자율 진행 금지)
verification_required: [unit]   # CHECKS.md의 check class
rollback: <롤백 방법 한 줄>
evidence_links: []      # journal/검증 결과 경로
created_at: <UTC>
updated_at: <UTC>
---

## 근거
(데이터/코드 기반 사실)

## 방향
(구체적 구현 방식)

## 기대효과 / 검증기준
```

선정은 LOOP ③ 고정 우선순위. owner-pinned는 `priority: P0` + `tags: [owner-pinned]`.

---

## 2. Lock — `state/locks/project.lock`

쓰기 세션 배타 점유. atomic create(없을 때만). 내용:
```yaml
session_id: <고유 id>
acquired_at: <UTC>
lease_until: <UTC, 예: +60min>
holder: <설명>
```
규칙:
- 살아있는 lock(`now < lease_until`, 다른 session_id) 존재 → 쓰기 진입 금지.
- 만료된 lock은 stale로 간주, 덮어쓰기 가능(단 journal에 takeover 기록).
- 사이클 종료/세션 종료 시 본인 lock 해제(삭제).

---

## 3. Journal entry — `state/JOURNAL/<UTC>_<session>.md`

append-only. 사이클 1회 = 1파일. 절대 과거 항목 수정 X (증거 무결성).
```markdown
# <UTC> session <id>
- item: AB-0001
- observed: ...
- decided: ... (왜 이 item)
- acted: ... (diff 요약)
- verified: <checks 결과 / PASS·FAIL + 수치>
- approval: <none | awaiting | granted ...>
- reflect: <자가점검 결과>
- next_seed: <다음 사이클이 볼 것>
```

---

## 4. Memory — `state/MEMORY/<slug>.md`

권위 아님 = **cache**. 재검증 메타 필수.
```markdown
---
slug: <kebab>
scope: <project|domain|reference>
source: <어디서 알았나>
created_at: <UTC>
last_verified_at: <UTC>
expires_at: <UTC 또는 condition>
superseded_by: null
---
<사실 한 가지>
```
코드/API/상태 관련 memory는 `last_verified_at`이 오래됐으면 사용 전 재확인.

---

## 5. STATUS.md (사람이 읽는 커서 — generated view)
기계 상태가 아닌 요약 대시보드. "지금 어디", "활성 item", "다음 시드", "승인 대기 목록".
**SSOT는 backlog item들 — STATUS의 backlog 표는 거기서 생성된 view다(수동 SSOT 금지, Codex S2-2).**
`python3 scripts/aibrain_validate_state.py --fix-status` 로 표를 재생성. 손으로 status 적지 말 것.

## 6. 상태 전환 무결성 (Transaction/Recovery — Codex S1-1)
backlog status·lock·journal·STATUS는 한 트랜잭션으로 묶인다:
- **commit 순서**: 작업 완료 → VERIFY 통과 → item status 갱신 → JOURNAL append → lock 해제 → STATUS 재생성. (역순으로 하지 말 것 — JOURNAL 먼저면 미배송 선언 위험.)
- **crash/중단 회복**: 다음 boot의 `aibrain_validate_state.py`가 stale `in-progress`(claimed_by 없음/죽은 lock)를 탐지 → `backlog`로 reconcile. 이게 atomic-transaction의 실용 대체(파일 단위 멱등).
- 파일 쓰기는 가능한 한 atomic(tmp+rename). 검증기가 drift를 매 boot에서 깨뜨려 선언≠집행을 막는다.
