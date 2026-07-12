# 작업 워크플로우 원칙 (상세)

## 토큰 효율 — Read 습관

**grep 먼저, Read는 범위 좁혀서.**

```bash
# Step 1: 위치 확인 (토큰 0)
grep -n "def parse_candidate\|class CandidateFile" trade/shared/contracts/candidate_schema.py

# Step 2: 해당 줄만 Read
Read("trade/shared/contracts/candidate_schema.py", offset=155, limit=40)
```

전체 파일 Read는 최후 수단. 400줄 파일을 통째로 읽으면 ~300 토큰 즉시 소비.
필요한 함수/클래스 줄 번호를 grep으로 먼저 확인 후 offset 지정.

## 토큰 효율 — 세션 분리 기준

세션은 작업 단위(flow stage 또는 슬라이스)로 분리한다 — 한 세션에 한 단위(자료조사→구현계획→갈아엎기→검수).

| 세션 | 내용 |
|---|---|
| 세션 A | flow stage 1개 완결 (자료조사→구현계획→갈아엎기→검수) |
| 세션 B | 다음 stage 완결 |
| 세션 C | 다음 stage 완결 |

한 세션에 두 stage 이상 담지 않는다.
세션이 길어지면 컨텍스트 압축이 발생해 이전 결정이 뭉개진다.

세션 시작 루틴:
1. CLAUDE.md 섹션 "현재 단계" 읽기 (포인터만 따라가면 됨)
2. 필요한 rules/*.md를 그때그때 Read
3. 바로 작업 진입

## 토큰 효율 — CLAUDE.md 200줄 상한

CLAUDE.md는 "지금 뭘 해야 하는지"만 담는다.
200줄 초과 시 관련 내용을 `.claude/rules/` 로 이관 후 포인터 한 줄로 대체.

```markdown
원칙 상세 → .claude/rules/principles.md 참조
보안 상세 → .claude/rules/security.md 참조
```

세션마다 CLAUDE.md 전체가 컨텍스트에 올라오므로, 여기에 원칙 전문을 두면
Phase가 쌓일수록 매 세션 수백 토큰씩 낭비된다.

## 서브 에이전트 위임 매트릭스

**원칙:** 독립 검증 / 컨텍스트 보호 / 진짜 병렬 — 세 가지 중 하나라도 해당할 때만 spawn.

### 에이전트 종류 및 트리거

| 에이전트 | spawn 조건 | 금지 사항 |
|---|---|---|
| **Risk/Safety Reviewer** | risk_engine / kill_switch / order_state_machine / PositionManager SL·TP 수정 후 | 코드 수정 금지, 검토만 |
| **QA Tester** | OrderStateMachine / paper loop / ProtectiveOrderManager 완성 후 | 구현 범위 밖 파일 수정 금지 |
| **Quant Researcher** | scanner 알고리즘 설계 / family score 가중치 결정 / activation gate 조건 결정 시 | 코드 수정 금지, 분석만 |
| **Code Mapper (Explore)** | V2/V2_1 참조 탐색 / 영향 범위 파악 / 메인 컨텍스트 오염 방지 | 코드 수정 금지 |

### ~~Codex/GPT 교차 호출~~ — ⛔ 영구 중단 (2026-06-28·[[feedback-no-codex-20260628]])

`mcp__codex__*`·`/codex-*`·`/gpt-structure`·`/gemini-review` 호출 금지(메인·서브 공통). "Codex 검수 없이 완료 금지"·"모델-독립 교차 의무" 폐기 → **현행 검수 = 자체 스택 단독**(아래 라우팅 표 + `/deep-review` + 자체 narrow-verifier + pytest/ruff/grep) + `self-reviewed, no cross-model` 정직 표기. 원문(의무화 지침·모드표·자동 위임 매핑)= `docs/rules_archive_codex.md` 보존(재도입 시 부활).

### 단일 패스로 처리하는 것

- engine/shared/ 스키마·유틸 수정
- env_loader, atomic_json 같은 독립 유틸
- 오탈자, 문서, env example 수정
- 테스트 파일 추가 (신규 모듈과 같이 작성할 때)

### sub-agent output 필수 포함 항목

1. Role / goal
2. Inspected scope (파일, 함수, grep 검색어)
3. Facts checked (직접 확인한 사실만)
4. Files changed (없으면 `none`)
5. Risks found
6. 검증 backend + 채택/기각 (deep-review / narrow-verifier + 채택·기각 1줄씩, 맹신 금지 · ⛔ Codex 중단 2026-06-28)
7. Recommendation: apply now / defer / reject

### 작업유형별 라우팅 (현행 — Codex 중단 2026-06-28 후)

> 원 매트릭스(Codex/GPT 행·모드표·자동 위임 매핑 포함, 재도입 대비 원문)= `docs/rules_archive_codex.md`.

**원리**: Claude 서브에이전트의 가치 = **병렬성**(넓이·속도). 자체 검수는 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → 모든 verdict 에 `self-reviewed, no cross-model` + 잔여위험 정직 표기.

| 작업 | 라우팅 |
|---|---|
| 코드 작성·수정 | 🟦 메인 Claude (항상) |
| 검수 — 안전 크리티컬·퀀트 포함 | `/deep-review`(다관점 find→refute·order-path 렌즈 다보트) + 자체 narrow-verifier(blind TRUE/FALSE) + pytest/ruff/import-smoke + 직접 grep/Read 대조. **order-path·risk·kill_switch = 강도 최상** |
| 코드베이스 탐색·검색·V2 레퍼런스 | 🟦 Claude Explore (병렬·읽기전용) |
| 병렬 기계작업(다발 구현·스캐폴딩) | 🟦 Claude general-purpose ×N |
| 깊은 외부 리서치 | `agent-reach`·ollama 웹검색·`/deep-research` |
| 저가치 발산·체크리스트 | ⬜ Ollama (무료·응답 시 보조 신호만, 권위 아님) |

**의사결정 트리:** ①코드 쓰나→메인 Claude ②검수→자체 스택(`/deep-review`+narrow, 정직 표기) ③많이 읽고/찾고/매핑→Explore ④병렬 기계작업→general-purpose ×N ⑤외부/웹 리서치→agent-reach·deep-research ⑥버리는 발산→Ollama.

### 차용 글로벌 스킬 (2026-06-26, ~/aibrain) + V3 우선 규칙

대표님 "공격적 차용" 지시로 외부 ~/aibrain의 superpowers·sovereign·cc-thinking 팩을 글로벌 설치(`~/.claude/skills/`, 자동로드). 유용 스킬: **systematic-debugging**(root-cause-tracing·defense-in-depth 기법)·**test-driven-development**·**writing-plans**/**executing-plans**·**verification-before-completion**·**dispatching-parallel-agents**·**subagent-driven-development**·**requesting/receiving-code-review**·**using-git-worktrees**·**code-autopsy**·**pre-push**(push 전 시크릿 12패턴 차단=V3 누출 paranoia와 정합)·**session-checkpoint**·**scope**/**freeze**(스코프 락)·**stepback**·**goal-lock**·**project-check/init**·**thinking-models**(38 멘탈모델)·프로젝트 **brainstorming**(V3-적응).

⚠️**이들은 raw 업스트림 = 다른 하니스 철학**. 호출해 따르되, **V3 SSOT가 항상 우선**(충돌 시 V3 승):
- **불가침 floor 무시 금지**: 시크릿/KIS키/ENABLE_TRADING 방화벽·order-path 안전(합성스톱·kill·naked)·원칙 A(날조 금지)·원칙 G(미측정 팩터 라이브 가중 금지). 스킬이 이걸 건드리면 floor 우선.
- **자율루프**: 스킬의 "유저 승인 전 코드 금지" HARD-GATE는 `/loop` 자율권한과 충돌 → autonomous 모드선 설계기록·자가검토만 하고 진행([[feedback-autonomous-loop-20260621]]).
- **계획 SSOT**: spec/plan은 스킬 기본경로(`docs/superpowers/...`)가 아니라 **`flow_V2/BACKLOG.md`(국장 열린 항목)·`us_flow/plan.md`(미장)**. 별도 계획파일 금지. (구 `flow/NN_*/plan` 체계 = 2026-07-12 삭제·git 이력.)
- **검수 SSOT**: requesting/receiving-code-review·verification은 보조. order-path 검수는 ⛔Codex 중단(2026-06-28) → `/deep-review` order-path 렌즈 다보트 + 자체 narrow-verifier + read-only 구조강제(internal_review.md 최상 강도·모델-독립 부재 정직 표기). (옛 `/codex-safety`+`/codex-redteam` 의무는 폐기·[[feedback-no-codex-20260628]].)
- `using-superpowers`(세션 시작 탈취 메타스킬)는 ⛔세션 대기 프로토콜과 충돌 → **비활성**.

---

## PHASES 업데이트 규칙 (2026-06-14 3파일 체계)

> **진행도 한눈에 = `PHASES.md`**(트랙 상태·카운트·다음 1액션). **상세 작업계약 = `docs/phases_detail.md`**(P별 목표/작업/게이트/검증; 살아있는 미완 작업). **완료 박제 = `docs/phases_archive.md`**(역사·근거, 완료 단일 SSOT). 이 셋 외 별도 계획 파일 금지. 진행 커서(이번 턴·baseline)=`aibrain/state/STATUS.md`(별개 SSOT).

**대화 중 "Phase N에서 고려" 언급이 나오면 즉시 `docs/phases_detail.md` 해당 절에 항목 추가.**
말로만 언급하고 파일 미업데이트 = 잊어버린 것과 같다.

업데이트 트리거(→ `docs/phases_detail.md`):
- "Phase N에서 ~해야 한다" 발언
- 설계 결정으로 파생된 후속 작업
- 대표님이 나중에 하자고 결정한 항목
- 리스크 발견 → 해당 절 주의사항 추가

**완료 시 이관 규칙**: 작업 완료 시 `docs/phases_detail.md` 본문에 장황한 완료 로그를 누적하지 말고 → 1줄 `[x]` 처리 후 상세는 `docs/phases_archive.md` 하단에 verbatim 이관(완료 근거는 archive에 보존, detail은 슬림 유지). 큰 블록은 추정 재작성 대신 `sed`로 원본 추출(원칙 A).

**진행도 갱신**: `PHASES.md` 트랙 표는 `docs/phases_detail.md`의 `[x]`/`[~]`/`[ ]` 마커 수에서 **손집계**(자동화=과설계). **`[~]`(부분=게이트 대기)는 완료에 합산 금지**(진척 과대표시 차단).

---

## 작업 완료 보고 필수 필드

코드/문서/검증에 영향을 준 작업 완료 시:

- **변경 범위**: 수정 파일 + 핵심 함수/모듈
- **검증**: 실행 명령 + PASS/FAIL 수치
- **shared/ 영향**: 변경 여부 또는 tmp_path 사용 여부
- **boot guard 확인**: discord/trader env guard 정상 여부
- **다음 작업**: Phase 로드맵 기준 다음 항목

## 세션 종료 의무 체크리스트

```
□ aibrain/state/STATUS.md '현재:' 커서 갱신 (진행 커서 단일 SSOT) → python3 scripts/aibrain/sync_claude_cursor.py (CLAUDE §1 미러 자동)
□ 신규 모듈은 docs/module_map.md 추가 (CLAUDE §3 = 슬림 포인터)
□ pytest -q baseline 업데이트
□ memory/MEMORY.md 인덱스 갱신
□ Phase 완결 시 git 커밋 + `git status` clean 확인 (Phase 단위로 커밋, 미커밋 누적 금지)
□ 커밋 후 커밋된 상태에서 pytest 재실행 = baseline 일치 확인
```

**왜 커밋 확인이 의무인가 (2026-05-29 사고):** Phase 0+1만 커밋된 채 Phase 2~4 작업 전체가
미커밋으로 쌓여, working tree는 490 passed였으나 커밋된 HEAD는 37 fail이었다(테스트가 추적 안 된
shared 샘플 파일을 읽음). baseline 기록은 working tree 기준이라 "기록 vs 커밋된 실제"가 어긋났다.
→ working tree 통과 ≠ 커밋된 실제. Phase 완결마다 커밋하고 커밋된 상태로 재검증해야 한다.

## 자가 점검 (종료 전)

1. 추측 발언("아마 ~일 것")을 한 번이라도 했는가?
2. root cause 추적 없이 우회로 끝냈는가?
3. 검증 없이 "완료" 선언했는가?
4. shared/candidates/ 파일을 테스트 코드에서 직접 수정했는가?
5. env 비밀값을 출력했는가?
6. boot guard 없이 주문 관련 코드를 작성했는가?
7. 부재 주장 시 grep 검색어와 inspected scope를 남겼는가?
8. Phase 완결 작업을 커밋하지 않고 working tree에만 남겼는가?

하나라도 YES → 정정 후 종료.
