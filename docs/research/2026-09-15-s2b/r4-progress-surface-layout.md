---
type: research
status: final
date: 2026-09-15
owner_id: PROJECT_LAYOUT
source: session 8517b372 scratchpad/s2b/R4_progress_layout.md
---

# R4 — 진행상황 표면 · 계획 SSOT · 폴더 구조 지형도 (읽기 전용 조사)

역할 research-lead · 수정 파일 none · 판정에는 확인 층 표기(①문서의도 ②등록 ③테스트 ④런타임조립).

---

## Q1. 현 대시보드의 "진행상황" 표면

| 항목 | 사실 | 근거(file:line) |
|---|---|---|
| 리더 | `ProgressReader` — **손기록(plan.md·PHASES.md) 절대 비참조**, 코드·git·산출파일만 읽는 설계 | `stockbot/surface/dashboard/progress_reader.py:1-5` |
| 입력 | 11계층 코드 매핑 `_LAYER_CODE_DIRS`(entry→`stockbot/entry` 등) · 테스트 import 패턴 `_LAYER_TEST_PATTERNS` · 계층별 산출물 `_LAYER_ARTIFACTS`(`data/state/scenario_queue.json` 등) · `surface_snapshot.json` · `*_index_history.json` | `progress_reader.py:48-60,66-78,92-120` |
| 출력 스키마 | `{schema_version:"progress.v1", generated_at_epoch, data_health, layers, defects, instrumentation}` · 60초 TTL 캐시 | `progress_reader.py:481-494` |
| 라우트 | `GET /progress`(HTML, `templates/progress.html` 직독) · `GET /api/progress`(`progress.report()`) | `app.py:1188-1196`, 템플릿 상수 `app.py:267` |
| 화면 | progress.html 4절: 0 데이터 정직성 / 1 계층별 실증(가동·정체·미가동·매핑미정의) / 2 dead-code 후보 / 3 계측 완결성 | `templates/progress.html:34,41,86,97,117` |
| **desk.html 연결** | **링크 0건** — desk.html 에 `/progress` 문자열 없음(있는 것은 `/atlas`·`/dev`). 직접 URL로만 도달하는 **고아 페이지** | desk.html grep `/progress`=0 · `/atlas`:22,975,1089,12304 · `/dev`:10262,10286 |
| desk 레일 | 브리핑·자동매매·시장후보·포트폴리오·종목분석·계좌·시스템·지도자료실(8칸) — 진행/계획 칸 없음 | `desk.html:1103-1117` |
| ops 관계 | 별개 리더 `OpsReader`(`ops_status.v2`) → `/api/ops`, 60s 캐시. progress 와 공유 코드 없음 | `ops_reader.py:1057`, `app.py:200,1014,1021,1182` |
| **Phase/슬라이스 개념** | **없음** — progress 축 = "계층(layer)", ops 축 = "프로세스". S1~S5 슬라이스·STR/DAT/MEA/OPS ID 를 읽는 코드 0건(범위: `stockbot/`·`scripts/` 전 .py) | Q2 grep |

## Q2. 계획·상태 문서의 SSOT 와 기계 판독성

| 문서 | 구조화 정도 | 파서 존재 |
|---|---|---|
| `PLAN.md` | **높음** — §1 슬라이스 표(`| S2-B | … | 승인 |`), §2~§7 은 `- [ ] STR-1 …` 체크박스 + ID 접두(STR/DAT/MEA/OPS/LIVE/OWN) | **없음**(코드 소비자 0) |
| `aibrain/state/STATUS.md` | 중간 — `현재:`/`가동:`/`다음:`/`결정 대기:` 라인 + 자동생성 backlog 표 | `sync_claude_cursor.py:42-63`('현재:' 라인만 추출→CLAUDE.md 미러, 커서 길이 cap), `validate_state.py:39,439-453`(backlog 표 재생성) |
| `CHANGELOG.md` | 한 줄 기록, 날짜 절 | 없음 |
| 기타 | `prompt_drift_audit.py:59` 가 PLAN.md 를 드리프트 감사 **대상 파일명**으로만 나열(내용 파싱 아님) | — |

- grep 근거: `rg "PLAN.md|STATUS.md|CHANGELOG.md" stockbot/ scripts/ --include=*.py` → 히트 전부 (a) 주석 내 구 경로 서술(`flow_V2/PLAN.md` — `kis_supply_short_providers.py:8`·`us_core_rebalance.py:37`·`core_book.py:3`) (b) `scripts/aibrain/{sync_claude_cursor,validate_state,prompt_drift_audit}.py`. **대시보드 코드의 PLAN/STATUS 참조 0건.**
- 드리프트 실측: STATUS.md 커서 = "S2-A 완료 … 다음 ② S2-B 브리핑"(`STATUS.md:5-7`)인데 `PLAN.md:17` 은 이미 "S2-B **완료 2026-09-15**". **커서(STATUS)가 PLAN 보다 뒤처짐** — 손기록 2곳 이중 유지의 실제 드리프트.

## Q3. "커맨드센터" 실체

- 저장소 밖 **`~/orca/control` = 커맨더센터 v2**(별도 프로젝트, root 도메인 소유). 화면 `control/web/static/`, 서버 `control/web/server.py`, 노출 `https://node.tail9d635c.ts.net`(tailnet, 4600), 탭 = 홈·프로젝트·자동화·작업·대화, PWA·30초 갱신. 근거 `control/DASHBOARDS.md:38`, `control/ARCHITECTURE.md:200,205`.
- 프로젝트 상세 화면(`#p/<id>`, 2026-09-07)이 **전 프로젝트 공통 1종**. 표시 내용은 `control/registry/projects.json` 의 `panels`(kind = `jsonl`|`http`|`md`)·`docs`(orca 상대경로)가 선언. 배선 4곳 = projects.json → doctor `check_panels` → `server.py build_project/project_docs/read_doc` → `static/app.js loadProject`. 근거 `DASHBOARDS.md:20-26`, `server.py:1794-1856`.
- 저장소 안에서 이 이름은 `scripts/ops/stock_desk.py:941,1050`('대시보드 끄기' 위임 경로) 주석 2곳뿐.
- **stockbot-v3 등록 실태(②등록 확인)**: `dashboard: https://…:8445` · `tasks: control/tasks/stockbot-v3.jsonl` · `panels: [http :9101 /api/control]` · **`docs: ["stockbot-v3/PHASES.md","stockbot-v3/HANDOFF-sb6-full-chain-replay.md","stockbot-v3/건의사항.md"] → 3건 전부 실파일 부재**(2026-09-14 재편으로 삭제). `project_docs()` 가 `missing: true` 로 내보내므로 화면 문서 칸이 전부 결손(`server.py:1796-1802`).
- 작업원장 `control/tasks/stockbot-v3.jsonl` = 5행, 최종 2026-09-02(SB-1~SB-5 손기록) — 현재 슬라이스 S2-A/S2-B 와 무관.
- **control 은 PHASE/PLAN 문서를 진행률로 소비하지 않는다** — 집계 축은 tasks.jsonl 의 todo/in_progress/blocked/done 카운트뿐(`server.py:424,462-466`, `static/app.js:190,357`). 한편 `md` 패널은 **파일의 지정 섹션 본문 2,500자를 그대로** 싣는다(`server.py _panel_md`: `section`·`frontmatter` 옵션) — blog(`SPEC.md ## 6. 구축 순서`)·ventures(`CHARTER.md ## 마일스톤`)가 이미 사용 중. **→ PLAN.md §0·§1 을 md 패널로 선언하면 control 코드 변경 0으로 표시 가능**(확장점: ②등록 + ④런타임 코드 경로 확인).

## Q4. stockbot-v3 루트 인벤토리 (ls -la, 숨김 포함)

| 성격 | 항목 |
|---|---|
| 지침 | `CLAUDE.md` `AGENTS.md` `.claude/`(rules·agents·skills·commands·hooks·workflows·settings·launch.json·agent-memory-local·worktrees 2개) |
| 권위 문서 6종 | `README.md` `ARCHITECTURE.md` `STRATEGY.md`(48.9KB) `DEVELOPMENT.md` `PLAN.md`(15.0KB/상한 16KB) `CHANGELOG.md` |
| 코드·테스트 | `stockbot/` `tests/` `scripts/` `desktop/` `config/`(json 4) |
| 데이터·런타임 | `data/`(ignore) `logs/`(*.log ignore) `env/` `.run/`(pid 2) `.venv/` `stockbot_v3.egg-info/` |
| 빌드·도구 | `pyproject.toml` `Makefile` `Setup-Windows.ps1` `.gitignore` `.mcp.json`(**내용 = `{"mcpServers":{}}` 빈 선언**) `.serena/`(untracked·미ignore) `.mypy_cache/` `.pytest_cache/` `.ruff_cache/` |
| aibrain | `aibrain/{AUTHORITY,CHARTER,CHECKS,MISSION}.md` `PROFILE.yaml` `ENGINE_VERSION` `engine/`(보호) `intake/` `knowledge/ideas` `research/` `state/`(STATUS·ACTIVATION·PITFALLS·backlog/AB-0001~0009·JOURNAL·MEMORY·META_LOG·locks·trials) |
| **루트 오염(규칙 위반 후보)** | `.goal-lock-progress.md`(**git tracked**, 2026-08-12 — CLAUDE.md §1 "루트 7종 밖 계획·체크리스트 파일 금지" 위반) · 로그 8건 `err.log` `fc_det1/2.log` `fc_run.log` `fc_run1/2.log` `probe_a/b.log` `run_all.log`(**합 ~8.0MB, untracked 이며 .gitignore 미등재** — ignore 는 `logs/*.log` 만) · `.codex-test-tmp/` · `.probe-scenario-<hex>/` 3개(2026-08-24) |
| 권위 파일 첫 줄 | AUTHORITY="무엇이 SSOT인가 … aibrain은 새 SSOT를 만들지 않는다" · CHARTER="자율 작업 목표·범위·금지, 슬라이스 순서는 PLAN.md §1 우선" · CHECKS="변경 영향 검증 매트릭스" · MISSION="현재 실행 큐는 PLAN.md" · ACTIVATION="observe→enforce 승격만 기록" · intake/README="자료를 어떤 모듈/시스템에 적용할지 분류·인덱싱·승격추적" |
| PROFILE.yaml | `root: /Users/ljm/STOCKBOT_V3` — **macOS 구 경로(현 Windows 루트와 불일치)** |

## Q5. 다른 프로젝트 관례 (`~/orca` 1뎁스 · 존재 여부만)

| 프로젝트 | CLAUDE | AGENTS | PLAN | PHASE | docs/ | aibrain/ | README |
|---|---|---|---|---|---|---|---|
| stockbot-v3 | O | O | O | . | . | O | O |
| crypto | O | O | . | O | O | . | O |
| coupangwings-ai | O | O | . | . | . | . | O |
| brainstorm-web | O | O | . | . | . | . | O |
| agent-os | . | O | . | . | . | . | O |
| sosanggongin | . | . | . | . | O | . | O |
| marketdata | . | . | . | . | . | . | O |
| control · blog · quant-research · replay · ventures · data · projects · workspaces · dongnefriendsapp | . | . | . | . | . | . | . |

- crypto 선례: `PHASE.md`(frontmatter `type: board / status / updated / tags` + §1 "현재 실행 커서" 표) + 하위 `01_flow_V3/PLAN.md`·계층별 `plan.md` 2단(`crypto/PHASE.md:1-13`). 단 표 셀 1개가 수천 자로 비대 — 가독 실패 선례로 참고.
- **전역 지침의 프로젝트 폴더 구조 규정 = 사실상 없음.** 확인 범위: `~/aibrain/main/instructions/{PRINCIPLES,CODEX,PIPELINE,KNOWLEDGE_FORMAT}.md` · `main/agents/AGENTS.md` · `main/teams/README.md` 에서 "폴더/디렉터리/구조/layout/루트에" 검색 → 유일 히트 `~/aibrain/main/instructions/repo-file-organization.md`(type: pattern · status: active · origin: project:crypto). 내용 = A 레이어 분리 / B flat→카테고리 / C **문서 배치 SSOT + frontmatter 의무** / D sprawl 격리(`_vendor/`) / E 번호폴더 / F 렌더 산출물 / G 은퇴 목록. **성격은 "채택 시 복사·각색하는 패턴"이지 전 프로젝트 강제 규격이 아님**(파일 문구: "채택 = 이 파일을 프로젝트로 복사·각색"). PRINCIPLES §7-6 은 문서 규칙(AGENTS.md 1파일·크기 상한)만 규정.

## Q6. 조사 자료 적재 자리

| 자리 | 성격 | 상태 |
|---|---|---|
| `aibrain/intake/` | **자료 분류·라우팅 레이어**(IN-0001~0010 + `_schema.md` + 자동생성 `INDEX.md`) — 들어온 자료를 target_modules 로 분류하고 backlog(AB-*)로 승격 추적 | active 0건 · terminal 10건. 생성기 `scripts/aibrain/intake_index.py --generate` |
| `aibrain/research/` | 주제별 조사 노트 1세트(`github_2026-06-14/00_index.md`~`07_korea_market.md`) | 2026-06-14 이후 미갱신 |
| `aibrain/knowledge/ideas/` | raw 발산 | README만, 비어 있음 |
| `docs/` | **부재**(루트에 docs 디렉터리 없음) | — |
| 이번 세션 산출 | scratchpad(저장소 밖). 저장소 내 지정 자리는 intake(분류)·research(노트) 둘뿐이고 `.claude/rules/workflow.md` §2 는 리포트 파일 신설 금지 | — |

---

## 미확인 / 반증 여지

- `control` 서버 실가동(포트 4600 응답)·`/progress` 실제 판정값은 **미확인** — 프로세스 probe·서버 호출 금지 범위라 ②등록·코드 경로까지만 확인, ④런타임 조립 미검증.
- `control/doctor` 가 stockbot docs 결손을 이미 WARN 으로 보고 중인지는 doctor 미실행 — 코드 선언(`DASHBOARDS.md:24` "파일 부재 WARN")만 확인.
- 루트 로그 8건의 소유 세션·삭제 가능성 미확인(타 세션 산출물 가능 — 건드리지 않음).
- `~/orca` 전역 "커맨드센터" 문자열 스캔은 전체 완주 전 타임아웃(백그라운드 전환) — 확정 근거는 stockbot-v3·control 두 디렉터리 스캔 결과에 한정.
