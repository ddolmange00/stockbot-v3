# STATUS — STOCKBOT V3 aibrain 커서

> 사람이 읽는 대시보드. backlog 표는 SSOT 아님 = `aibrain_validate_state.py --fix-status`로 생성된 view.
> 손으로 status 적지 말 것.


현재: **[2026-07-02 AI-OS 정리 루프 STEP 2~5 — 컨텍스트 다이어트→삭제 배치→drift 가드→docs 정리 (대표님 /loop 5분·owner 승인)]**
대기 중 메인 트랙 = **알파-살 A graded conviction 진입 딥리서치**(대표님 시작 확정 시 착수·memory
project-kr-alpha-flesh-track-20260630). 이 루프 = 2026-07-02 AI-OS 전면감사(아래 블록)의 owner 결정 항목 (a)~(i) 집행:
**STEP 2** 컨텍스트 다이어트(STATUS 완료분 phases_archive verbatim 이관 + sync_claude_cursor 캡 + boot hook
tail-anchor + validate_state 상한 가드) → **STEP 3** 삭제 배치(AGENTS.md·.codex/·.agents/·gemini-review.md·logs/
plist 3종+설치본 bootout·dashboard_producer.py·빈 scanner 패키지) → **STEP 4** drift 가드 강화(dotted-path) +
pyproject backend 수정 + Makefile 스코프 → **STEP 5** module_map 일괄 갱신 + rules 死절 아카이브 병합 + memory
고아 정리. 진행 근거 = 아래 2026-07-02 블록 2건 + `docs/phases_archive.md` "aibrain STATUS 커서 아카이브(2026-07-02)".

**진행(2026-07-02 루프)**: STEP 2 ✅(STATUS 142→8KB·CLAUDE 150→16KB·sync 캡 20k fail-loud·hook tail-anchor·
validate_state [status-cursor-cap] 가드) · STEP 3 ✅(AGENTS.md·.codex·.agents·gemini-review·plist 3종[tracked+설치본
bootout·live cohort/retention 무접촉]·dashboard_producer·빈 scanner 2종 — 전부 소비자 0 검증 후 제거·pytest 4648
passed·ruff clean) · STEP 4 ✅(drift 가드 dotted-path+테스트 4·pyproject build_meta·Makefile/CLAUDE §4 lint 스코프
scripts/ 추가) · STEP 5 ✅(module_map 죽은 경로 182건[파일 171+dir 11] 기계 치환·dead 0·rules 死절 12.6KB→
docs/rules_archive_codex.md 이관·memory 고아 43건→archive/ 이동). ⚠️커밋 대기 = **owner manifest 재bless**
(validate_state 가드 추가로 엔진 해시 재확정 필요 — owner 가 `!` 로 manifest 재생성 직접 실행·hook 이 owner-T1
경계로 자동실행 차단·test_aibrain_state 2건이 이 때문에 FAIL, 그 외 전부 green). 검수=self-reviewed, no cross-model.

**[2026-07-02 살 붙이기 前 정지작업 — aibrain 공통키트 상속 배선 + codex/docs/중복 정리 (대표님 지시·커밋 5건)]**: 알파-살
착수 前 프로젝트 정지·정리. **①aibrain 통합키트 상속 배선(`195a991`)**: 오늘 `~/aibrain/main/`(MAIN·PIPELINE·agents
DOCTRINE/ROLES/DISPATCH·deep-review.js·installed.yaml stage_map)로 통합한 공통 메인지침을 V3가 상속하도록 배선 —
CLAUDE.md "지침 2층 구조" 배너(공통 상속 + V3 전용 red line: 보안 방화벽·order-path·shadow), `_SHARED_DOCTRINE`/
`_ROLE_PLAYBOOKS`/README 상속 배너(무손실). **build 팀 완전배선**: `coder`(maker)·`qa`(verifier) V3 배포(DISPATCH/
PIPELINE 로스터가 전엔 크립토만 소환 가능하던 것 해소)·backtester 미배포(V3 backtest.py 없음·원칙 A). 전역 배포
`~/.claude/agents/`(researcher·code-reviewer·test-auditor)·`~/.claude/skills/`(investigate·root-cause-trace·safe-probe
심링크→aibrain SSOT). **②codex 검수 제거(`054d690`)**: `.claude/commands/codex-*`(5)+gpt-structure.md 삭제([[feedback-no-codex-20260628]])·
6안전불변식/5퀀트축은 verifier 본문 인라인이라 유실 0·verifier tools에서 mcp__codex 제거·CHECKS 자체스택 전환. **🔧
prompt_drift_audit.py 근본수정**: `~/aibrain/main/...` 홈/외부 참조를 repo-상대로 오인 MISSING 오탐(오늘 재배선 잠복버그)
→ finditer로 절대/홈경로 skip. **③docs·중복 정리(`143e3d7`)**: 죽은/흡수 설계문서 8삭제(DEAD 6 inbound 0/superseded
+ 선행초안 2 skeleton 흡수·git 이력 보존)·dangling 참조 4건 후속 SSOT 재지정(24개 live SSOT 보존·"싹 삭제" 아님).
워크트리 2개(p2-6·festive) remove --force=**20M 회수**·잔재파일(log.prev·token.lock ×2) 삭제. **④사전존재 변경 커밋**:
intake 백로그 갱신(`c1fd5f5`·engine/ 경로 정정+신규 5건)·dashboard day 배지(`1c3572b`). **scripts vs engine 근거 규명**:
정상 분리(engine=라이브러리 단방향↔scripts=엔트리포인트/배치/probe)·probe 7종=점화前 재검증용 의도보존. **도구 점검**:
CLI(agent-reach·mcporter·yt-dlp·gemini·ollama·codex) 호출 확인·exa/insane-search 미설치=키 필요/Jina 커버→투기적 설치
안 함. 검증: pytest 4522 전체 통과·drift audit ✅·ruff clean·`git status` clean. 검수=self-reviewed, no cross-model
(정지작업·order-path 무접촉). **다음=알파-살 A graded conviction 진입 딥리서치(대표님 시작 확정 시).**

**[2026-07-02 AI-OS 전면감사 (대표님 /goal — Agentic System Architect 감사·Phase1~7 보고) + 안전수정 5건]**:
4 병렬 감사(코드구조·.claude/지침·aibrain·docs/dead-asset)+메인 직접 재검증(맹신금지). **핵심 적출**: ①CRITICAL
codex MCP 여전히 등록·활성(.mcp.json+settings.local)=금지가 prose-only→**등록 해제 완료(기계 집행)** ②CRITICAL
컨텍스트 주입 unbounded — CLAUDE.md 94.8%(140KB)=STATUS `현재:` 전문 미러(sync_claude_cursor 캡 없음·일 ~11KB
증가)+rules 52KB+MEMORY.md 26KB≈226KB/세션·workflow.md "200줄 상한" 5.4배 위반 ③CRITICAL session_boot_context
hook이 head-anchored 발췌([:9000][:1600])로 **11일 stale 커서**(6/21 개시문) 주입=목적 반전(이 세션서 실증)
④CRITICAL logs/ tracked plist 3종+~/Library/LaunchAgents 설치본이 소멸 모듈(v3_trader.runtime.*) 참조=재기동 시
crash landmine(현재 bootstrap은 cohort·retention만=안전) ⑤MAJOR: AGENTS.md 124KB dead(Codex 의무 강제 서술·
`.Codex/rules/` 부재 참조·소비자 0)·dashboard_producer.py 참조 0 dead·docs/module_map.md 죽은 경로 99건·
phases_archive/detail 6-14 이후 방치(STATUS 비대의 근본원인=완료 이관 계약 파기)·pyproject build-backend 실존
안 함(`setuptools.backends.legacy:build`)·aibrain 배출계층 미가동(JOURNAL 1파일 사멸·record_cycle/housekeeping
고아)·memory/ 고아 43파일(47%). **안전수정 실행 5건(order-path 무접촉·가역)**: codex MCP 등록해제(.mcp.json
비움+settings.local enabledMcpjsonServers 정리)·/verdict 커맨드 죽은 모듈경로→engine.measurement.* 정정·
CLAUDE §4 죽은 완료게이트(`ruff check common/`)→make lint 스코프 정정·agents/README dangling codex-* 정정·
PHASES.md 6일 stale 동기화(10·11·12 ✅·Codex 문구 제거·현 트랙=알파-살). 검증: drift audit ✅·관련 pytest 21
passed·validate_state/manifest ✅. **owner 결정 대기(보고서 Phase 6)**: (a)sync_claude_cursor 캡+커서/저널 분리
(STATUS→archive GC 재가동=컨텍스트 -100KB+/세션) (b)boot hook tail-anchor 수정 (c)AGENTS.md·.codex/·.agents/
삭제 (d)logs/ plist 3종+설치본 정리 (e)gemini-review.md 폐기 (f)module_map 일괄 갱신 (g)dashboard_producer.py
+빈 scanner 패키지 제거 (h)pyproject backend 수정 (i)rules 死 Codex 절 아카이브 이관(~20KB). 검수=self-reviewed,
no cross-model(감사·설정변경·코드 무접촉). **다음=알파-살 A 딥리서치 or 감사 owner 결정 항목 집행.**

─────────────────────────────────────────
> **완료 트랙 history 는 커서에 남기지 않는다(2026-07-02 컨텍스트 다이어트).**
> 2026-06-20~2026-06-30 완료 블록(engine/ 12단계 갈아엎기·multi-sleeve·DATA_LIFECYCLE D0~D7·대시보드 재설계·
> 진입게이트 슬라이스 1~2.6·뼈대 substrate)= `docs/phases_archive.md` "## aibrain STATUS 커서 아카이브" 로 verbatim 이관.
> 2026-06-19 이전(measure-first 철학 기록)= 기존 슬림화로 제거. 완료 근거·이력 = `memory/MEMORY.md`·`docs/phases_archive.md`·git log.
> 커서 상한 = sync_claude_cursor.py 캡 + validate_state.py 가드가 기계 강제 — 초과 시 완료 블록을 archive 로 이관.

## backlog 요약
> generated by `aibrain_validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | T4 KR 미시구조/수급 신호 (체결강도·OFI·dual-bu | backlog | P2 |
| AB-0003 | T5 청산/리스크 거버너 (chandelier·time-sto | backlog | P1 |
| AB-0004 | T6 DART 펀더멘털 + BOK 매크로 (Piotroski  | backlog | P2 |
| AB-0005 | T7 운영 표면 (Discord ops 커맨드·예약 브리핑·d | backlog | P3 |
| AB-0006 | §6.3 aibrain 자가강제 강화 (pytest attes | backlog | P2 |
| AB-0007 | T-env Discord 채널 ID 이관 (GUILD/SCAN | backlog | P3 |
| AB-0008 | PM portfolio-level Allocator 배선 (w | backlog | P1 |
| AB-0009 | 확신도×과열도 진입 매트릭스 배선 + 단타/스윙 차별화 (th | backlog | P1 |

> done: AB-0001

## 다음 시드
- 고정 우선순위(LOOP ④): owner-pinned > safety/실거래 > failing checks > blocker > impact backlog.
- 현 우선순위: ①AI-OS 정리 루프 STEP 2~5(진행 중) → ②**알파-살 A graded conviction 딥리서치**(memory project-kr-alpha-flesh-track-20260630·대표님 확정 시).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. 봇 가동·실자본은 살 완성 후.

## 승인 대기
- **owner manifest 재bless**: validate_state.py 에 [status-cursor-cap] 가드 추가(강화) → 엔진 해시 재확정 필요. 대표님이 `!` 로 manifest 재생성 실행(hook 이 자동실행을 owner-T1 경계로 차단). 완료 시 test_aibrain_state 2건 green → STEP 2~5 일괄 커밋.
