# STOCKBOT V3 개발 인프라 업그레이드 계획 (2026-06-08)

> 목표: 매 세션이 **하나의 뇌·회사처럼** 일관·체계적으로 작동하도록 agents/skills/hooks/context/aibrain 인프라를 정비.
> 방법: 6차원 독립설계 → Codex(독립모델) 적대검증 → 종합. 척추 사실 4건 메인 Claude 직접 검증(file:line).
> 절대 준수: `aibrain/engine/*` 불변 · 중복 SSOT 0(전부 기존 권위 가리킴) · `protected_paths` APPROVAL(env/·shared/candidates/·scripts/launchd/·aibrain/engine/) · measure-then-weight(가중 승격=주인님 승인).

---

## 0. 현 상태 핵심 문제 4가지 (정찰로 확정)

1. **SSOT 표류** — 진짜 커서 `aibrain/state/STATUS.md`는 HEAD(T6c, 06-08)까지 전진했으나, 인간 포인터 `CLAUDE.md`(**137KB / 매세션 ~34k 토큰**)는 "T3에서 멈춤"으로 ~10커밋 뒤처짐. `/goal` 자율사이클이 brain state는 갱신하나 CLAUDE 세션종료 의무는 인간 세션에서만 실행 → 동기화 메커니즘 부재.
2. **조직 0개** — `.claude/agents/` 디렉터리 부재 확정. workflow.md 위임 매트릭스(Risk Reviewer·QA·Quant·Code Mapper)는 산문뿐, 재사용 페르소나 0.
3. **기계강제 0건** — 프로젝트 `.claude/settings.json`·hooks 부재. 비밀출력금지·완료게이트·APPROVAL경계가 전부 LLM 준수 의존. 실 prod KIS 키가 약한 discord 프로세스에 있어 출력 1회 = 비가역 누출.
4. **두뇌가 명시호출 전용** — aibrain OODA는 `/loop`·`/goal`만 깨움. 매 세션 자동 부트/연속성 메커니즘 부재.

> **강점(유지)**: aibrain OODA·hash-chain META_LOG·backlog 파일DB·validate_state 강제기·CHECKS class별 Codex 의무는 이미 정교. codex 슬래시 6종은 "맹신금지 2단계판단" 가드 내장. → 뼈대는 좋고, **부서(agents)·신경(hooks)·기억정리(context)·각성(매세션 부트)**만 빠진 상태.

## 0-1. 검증된 척추 사실 (추정 아님, file:line)

- `scripts/aibrain/manifest.py:29-31` — `_engine_files()`가 engine/*.md + `validate_state.py`·`manifest.py`를 sha256 핀. → **sync 로직을 validate_state.py에 넣으면 `manifest --verify` 부트게이트가 깨짐**. 반드시 별도 비핀 스크립트로 분리.
- `aibrain/engine/LOOP.md:25-26` / `STATE_SCHEMA.md:103` — 부트 pre-flight가 `scripts/aibrain_validate_state.py`(언더스코어/루트) 참조. 실파일은 `scripts/aibrain/validate_state.py`(subdir). **루트 파일 부재 = 명령 글자대로 실행 시 file-not-found 잠복버그**. engine 불변 → 루트 thin wrapper가 유일 해법.
- `v3_discord/scanner/reject_tracker/tag_verdict.py:338-349` — CLI `--candidates-file`(required, nargs+)·`--env-file`(required)·`--git-sha`·`--out`·`--log-json`.
- `.gitignore` — `.claude/settings.local.json` 패턴 부재 → hooks 도입 전 선결.

---

## 1. WS1 — 단일 SSOT 척추 (선행, 다른 모든 WS의 전제)

> CLAUDE.md "현재 단계" 세션로그 셀을 STATUS 미러로 강등 + sync 기계화. CLAUDE 매세션 ~34k→~6k 토큰.

| ID | 우선 | 노력 | 내용 | 산출물 |
|---|---|---|---|---|
| WS1-0 | **P0** | S | 불변 engine의 stale 부트경로 양립 — 루트 thin re-export wrapper 2개 신설(`from aibrain... import main` 위임). 실로직은 subdir 유지. ⚠️ wrapper가 manifest 핀 대상 아닌지 `_engine_files()` 재확인 | `scripts/aibrain_validate_state.py`, `scripts/aibrain_manifest.py` |
| WS1-1 | **P0** | M | CLAUDE.md §1 표 축소(세션로그 4셀 제거, 안정 포인터만) + `<!-- AIBRAIN-CURSOR:BEGIN/END -->` 센티넬에 STATUS '현재:'·baseline 미러. ⚠️ owner_decision #1 확정 전 착수 금지 | CLAUDE.md, aibrain/AUTHORITY.md |
| WS1-2 | **P0** | M | **(적대검증 핵심)** sync를 manifest-핀된 validate_state가 아닌 신규 비핀 `sync_claude_cursor.py`로 분리. `--check`=drift시 exit≠0(별도 lint, 부트게이트 무손상)·HEAD↔CLAUDE↔STATUS 3자 일치 검사. test에 drift 케이스 | `scripts/aibrain/sync_claude_cursor.py`, `tests/unit/test_aibrain_state.py` |
| WS1-3 | **P0** | S | 근본원인(세션종료 의무가 인간 세션에서만) 차단 — CHECKS RECORD·CLAUDE §5·workflow.md 세션종료를 "STATUS 갱신→sync_claude_cursor(CLAUDE 자동)"로 단일진입점화. engine 불변 미수정 | aibrain/CHECKS.md, CLAUDE.md, .claude/rules/workflow.md |
| WS1-4 | P1 | S | AUTHORITY.md SSOT 라우팅 표(정보종류별 권위 1곳+미러 N곳) + "다음 작업" 4중표현 역할분리(라벨만) | AUTHORITY.md, PHASES.md, docs/v2_migration/00_MASTER_PLAN.md |
| WS1-5 | P1 | M | MEMORY.md 1줄-인덱스 재건(현 33KB→≤6KB) + 완료-Phase 메모리 ~20개 `memory/archive/` 이동(삭제 아님). consolidate-memory 스킬 | memory/MEMORY.md, memory/archive/ |
| WS1-6 | P1 | S | 컨텍스트 로드 3계층 규약 명문화(ALWAYS≤6k / ON-DEMAND / AUTO) | CLAUDE.md, .claude/rules/workflow.md |

## 2. WS2 — 코드화된 조직 (`.claude/agents/` 페르소나)

> 검증류는 read-only 구조강제(tools에서 Edit/Write 제외) + 기존 codex-*·CHECKS·v3-quant-design 가리킴(새 기준 정의 금지=중복SSOT 0).

| ID | 우선 | 내용 |
|---|---|---|
| WS2-1 | **P0** | `v3-safety-reviewer` — 주문경로/risk read-only 적대감사. tools=Read/Grep/Glob/Bash(pytest)/**mcp__codex__codex**/ToolSearch(★Edit/Write 없음). codex-safety 불변식(naked·EXIT무게이트·이중주문·게이트우회·미귀속HALT·체결가날조) 검증. 셰이크아웃(월) 전 즉효 |
| WS2-2 | **P0** | `v3-quant-verifier` — 스캐너 신호/measure-then-weight read-only 검증. family_scores 비움·net-of-cost·look-ahead·premarket 시간게이트·표본하한. v3-quant-design을 검증 체크리스트로. /codex-quant 5축 |
| WS2-3 | P1 | `v3-state-keeper` — 세션종료 SSOT 동기화 실행자. WS1-2 sync_claude_cursor 호출(재구현 안 함). aibrain STATUS=read-only. WS1-2+WS3-3 의존 |
| WS2-4~6 | **P2** | `v3-explore`(병렬·무쿼터·Codex 안부름)·`v3-test-hunter`(발견=Codex/작성=tests만)·`v3-porter`(V2→V3 이식, measure-then-weight·필드명 probe 강제). ⚠️ ad-hoc로 충분히 돌던 것 → 반복 spawn 관측 후 가치 확정 시 승격 |
| WS2-7 | P2 | `.claude/agents/README.md` — 카탈로그+VERIFY 호출 매핑(권위 아닌 색인, 각 항목 "권위=<원본>" 링크) |

> ⚠️ **agent frontmatter 한계(검증)**: tools는 flat allowlist라 path-scoped Write(예: tests/만) 미지원 → Write 보유 에이전트(state-keeper/test-hunter/porter)의 경로경계는 "본문 규약 + 사후 Files-changed 감사 + WS3-3 hook 백스톱"으로 강제.

## 3. WS3 — 기계강제 (`.claude/settings.json` + hooks)

> 글로벌 `~/.claude/settings.json`이 전 이벤트에 matcher="" hook 등록 확인 → 프로젝트 hook과 직렬 실행. 모든 hook **fail-open·conservative(워크플로우 무차단)**.

| ID | 우선 | 내용 |
|---|---|---|
| WS3-0 | **P0** | (선결) 글로벌+프로젝트 hook 공존 smoke-test — 더미 PreToolUse 1개로 직렬실행·exit code 전파·additionalContext merge 실측. exit2 vs JSON permissionDecision 정확형식 현버전 docs 확정 |
| WS3-1 | **P0** | 비밀유출 차단 PreToolUse(Bash) — env/*.env cat/echo, KIS/DISCORD/TELEGRAM/NAVER/KRX 키 출력, `git add env`, `rm -rf`/`git reset --hard`/`git clean -fd` deny. fail-open. 패턴 좁게(오탐 마비 방지). **비가역 누출 차단 = 최우선** |
| WS3-2 | **P0** | SessionStart hook — aibrain 부트 컨텍스트(STATUS 커서·PITFALLS·미커밋·SSOT drift) 수백토큰 cap 주입. **stale CLAUDE 대신 살아있는 커서** = "매 세션 하나의 뇌" 핵심. 평소세션 ⛔대기와 정합(컨텍스트만) |
| WS3-3 | P1 | PreToolUse(Edit/Write) — PROFILE.yaml protected_paths 동적 read해 deny(aibrain/engine=hard-deny). agent별 allowed-write 화이트리스트로 frontmatter 한계 백스톱. ⚠️ 자기 자신(.claude/hooks/) 차단 안 하게 |
| WS3-4 | P1 | 권한 allowlist + **gitignore 선결**(.claude/settings.local.json 추가). read-only 반복명령(pytest/ruff/git status/grep/codex) 승인프롬프트 제거. 쓰기/위험(git commit/push·env·launchd·pip)은 의도적 미등록=APPROVAL 보존 |
| WS3-5 | P2 | Stop hook — 완료게이트 미확인+미커밋 reminder(★exit0 비차단으로 시작=무인 /goal 무방해). 강제력은 운영후 calibration |

## 4. WS4 — 스킬·커맨드 정련

> **신규 review 도구 안 만듦**(codex-* 6종 이미 충분). 실측 공백만 도구화.

| ID | 우선 | 내용 |
|---|---|---|
| WS4-1 | **P0** | `/verdict` 커맨드 — verdict_runner·tag_verdict 정확 CLI(실파일 확정) + net-of-cost·표본하한·created_at<09:00 게이트 해석가드. "실행전 --help 1줄 확인"(추정금지 자기적용) |
| WS4-2 | P1 | `kis-probe` 스킬 — KIS/KRX 어댑터 작성 전 필드명 live-probe 강제(원칙 A·VWAP 사고 재발방지). read-only 게이트·산출물 docs/kis_*_probe |
| WS4-3 | P1 | v3-quant-design 스킬 정련 — 데이터맵 이식완료(DART·체결강도·RS·common/quant) 반영, V2 포팅 5단계 흡수, "완료=STATUS가 SSOT" drift 방지 1줄 |
| WS4-4 | P2 | /boot·/session-close → CLAUDE 상단 1줄 흡수(1줄 wrapper에 불과+평소 ⛔대기). 명시 슬래시 빈도 발생 시 command화 |

## 5. WS5 — 측정루프·RECORD 기계화

> 가중 승격은 candidate 스키마/랭킹 영향 = measure-then-weight·APPROVAL상 **주인님 승인**. 자동화는 "측정 표면화"까지만.

| ID | 우선 | 내용 |
|---|---|---|
| WS5-1 | **P0** | `record_cycle.py` — backlog→done 전이 + JOURNAL append + META_LOG 이벤트 + STATUS 재생성 헬퍼. 회고적 T1~T6c done 백필(git 해시=evidence). engine 불변→PROFILE/CHECKS에만 배선 |
| WS5-2 | P1 | tag_verdict EOD 스케줄러 — 기존 run_eod_verdict 패턴 복제(평일 16:05 KST). net-of-cost·FDR significant 표면화. ★가중 승격 절대 자동 안함. plist=주인님 승인 |
| WS5-3~4 | P2 | migrate-scan / preflight-ignition — **단발 command(.md, 검증된 패턴) 1차**, .js fan-out은 런타임 smoke-test 통과 시에만(원칙 A "작동 단정 금지") |
| WS5-5 | P2 | MCP/플러그인 적합성 → architecture.md 2-3줄 흡수(ADR 디렉터리 신설 회피). 고정=codex, 배제=massive-market-data(US중심)·crypto.com(별개봇)·notion(중복SSOT), 조건부=ollama·github |

---

## 6. 권장 실행 순서

1. **owner_decision #1 확정**(권위역전 방향) → WS1-0 → WS1-1 → WS1-2 → WS1-3 (척추, 직렬)
2. WS3-0(공존 smoke-test) → WS3-1(비밀차단)·WS3-2(부트컨텍스트)
3. WS2-1·WS2-2(검증 페르소나)·WS4-1(/verdict)·WS5-1(RECORD) — 서로 독립, 병렬
4. P1 정련(WS1-4~6·WS2-3·WS3-3~4·WS4-2~3·WS5-2)
5. P2 보류(explore/porter/test-hunter·.js 워크플로우·Stop hook·MCP ADR) — 반복패턴 관측·smoke-test 통과 후

## 7. 주인님 결정 필요 (owner decisions)

1. **[척추 전제] 권위역전 방향** — "현재 진행 커서"를 STATUS 권위로 두고 CLAUDE를 미러로 강등(권장). 의도가 "현재 단계도 CLAUDE 최종권위"였다면 반대. **WS1 전체가 여기 달림.**
2. **[hook 강제력 + 무인 cron]** Stop hook을 block 강제 vs 비차단 reminder(권장). 야간 무인 `/goal` cron 활성화 여부(셰이크아웃 임박 → 보수적으로 "관측+측정 환류만 무인, 처리는 attended" 권장).
3. **[agent Write 경계]** Write 보유 에이전트를 다층 가드(본문규약+사후감사+hook 백스톱) 수용 vs 아예 read-only 강등.
4. **[측정→가중 게이트]** tag_verdict 스케줄러가 significant 태그를 표면화해도 family 가중 승격은 주인님 승인(자동화는 표면화에서 멈춤) 확인.
5. **[scope]** P0(WS1 척추+WS3-0/1/2+WS2-1/2+WS4-1+WS5-1) 즉시 착수 vs 일부 P2 당김.
