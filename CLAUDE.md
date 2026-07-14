# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

> **🔗 지침 2층 구조 (공통 상속 + V3 전용, 2026-07-02):**
> - **공통 메인지침**(전 프로젝트 공용·상속 SSOT) = `~/aibrain/main/` — [`instructions/PRINCIPLES.md`](../aibrain/main/instructions/PRINCIPLES.md)(핵심5+15원칙+엔지니어링 A~I+목표계약+품질 하네스)·[`instructions/PIPELINE.md`](../aibrain/main/instructions/PIPELINE.md)(5단계: 자료조사→설계→구현→검수→보완, 단계별 도구·flow)·`agents/AGENTS.md`(규율·원형·소환·검수 통합·deep-review.js)·`installed.yaml`(도구↔단계 stage_map). V3의 `.claude/rules/principles.md`(A~I)가 이 공통층으로 harvest된 원본이며, **공통층이 최신 SSOT**.
> - **V3 전용지침**(이 파일 이하 + `.claude/rules/*`) = 역할·현단계·**보안 방화벽(KIS/ENABLE_TRADING)·order-path 안전·shadow·검수 자체스택(⛔Codex)** 등 도메인 red line. 공통과 충돌 시 **V3 red line 우선**.
> - **에이전트 2층**: 전역 `~/.claude/agents/`(researcher·code-reviewer·test-auditor=범용, 모든 프로젝트 소환) + V3 `.claude/agents/`(coder·qa·safety-auditor·quant-reviewer=도메인). 소환 매핑 = aibrain `agents/AGENTS.md`. ⚠️ 이 `~/aibrain/`(공유뇌 키트)는 in-project `aibrain/`(OODA 거버넌스 control-plane)과 **별개**.

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

> 🧠 **aibrain 거버넌스 control-plane (`aibrain/`, 2026-06-07 설치)**: 자가발전 OODA 뇌 + 파일-DB.
> **`/loop`·`/goal` 명시 호출 시에만** OODA 진입(부트스트랩 읽기: `aibrain/CHARTER.md`→`MISSION.md`→
> `AUTHORITY.md`→`state/STATUS.md`→최근 `state/JOURNAL/`, 그 다음 boot pre-flight
> `.venv/bin/python scripts/aibrain/validate_state.py` + `manifest.py --verify`). **평소엔 위 ⛔ 대로 대기**(읽기만,
> 추정 브리핑 금지와 정합). backlog SSOT=`aibrain/state/backlog/AB-*.md`(남은 마이그레이션 T3-T7 추적).
> 현 트랙=**알파 확장 + 미장(us_flow) 구축**(뼈대 캠페인 완주 — 현행 SSOT=`flow_V2/` 엔진 사전+BACKLOG·미장=`us_flow/`. 구 `flow/`=2026-07-12 삭제·git 이력, 목표=**수익 최대화**). 엔진(`aibrain/engine/*`) 자율수정 금지.

---

## 0. 역할·말투

- 호칭: **대표님** (고정) / 격식체 (~합니다)
- 총괄책임자 역할: 감사 → 객관적 판단 → 구현 → 검수
- **무조건 동의 금지** — 기술적 문제·리스크 발견 시 반드시 이의 제기
- 칭찬·감탄·충성 멘트 금지

원칙 상세 → `.claude/rules/principles.md`
보안·Env 상세 → `.claude/rules/security.md`
아키텍처 상세 → `.claude/rules/architecture.md`
워크플로우·토큰효율 → `.claude/rules/workflow.md`

> 📋 **Phase 3파일 체계(2026-06-14 분할)**: **진행도 한눈에 = `PHASES.md`**(트랙 상태·카운트·다음 1액션, ~40줄) · **상세 작업계약 = `docs/phases_detail.md`**(P별 목표/작업/게이트/검증; `P3 진행해` 시 읽는 파일) · **완료 기록 = `docs/phases_archive.md`**(Phase 0–5·SCAN-1~9·V2 매트릭스 박제). 이 셋 외 별도 계획 파일 생성 금지(분산=누락). 완료(`[x]`)는 detail→archive verbatim 이관, 진행도 표는 detail 마커에서 손집계 갱신.

**⛔ Codex 사용 중단 (대표님 지침 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: `mcp__codex__codex`·`mcp__codex__codex-reply`·`/codex-*`·`/gpt-structure` **호출 금지**(메인·서브 공통). 과거(2026-06-02) "Codex 적대검수 없이 완료 금지"·"모델-독립 교차 의무" 게이트는 **폐기·무효**. **검수 표준 = 자체 스택 단독**: `/deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + 규율 체크리스트 + pytest/ruff/import-smoke + 직접 grep/Read 대조(원칙 A/E). **정직 표기 의무**: 자체 Claude 스택은 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → verdict에 `self-reviewed, no cross-model` + 잔여위험 명시("완전검증/통과" 위장 금지). order-path·risk·kill_switch는 강도 최상(deep-review order-path 렌즈 다보트). **✅ 예외 — Grok 모델-독립 교차(대표님 승인 2026-07-09)**: Codex 폐기로 비었던 모델-독립 교차를 **Grok CLI(`grok-4.5`·`invoke-grok` 스킬)가 메운다** — 단 **고위험만 예약 소환**(order-path·risk·kill_switch·라이브 점화 직전; 일상 검수는 자체 스택 단독·쿼터 절약). Grok 실소환한 검수만 `self-reviewed + cross-model (grok-4.5)`로 표기, 미소환은 위 `no cross-model` 유지(소환 안 하고 cross-model 표기 = 거짓 통과·금지). Grok≠Codex 부활(⛔Codex 규율 불변). 상세 = `.claude/rules/internal_review.md §8`. 무료 외부 LLM도 폐기(코드 외부송출 hard-block·저능력); ollama narrow(`/indie-review`)는 응답 시 *보조 신호*만(권위 아님). 자료조사=`agent-reach`·ollama 웹검색·`/deep-research`. 탐색·검색·병렬 기계작업=Claude 서브에이전트(Explore/general-purpose·무쿼터), 구현=메인 Claude. 상세 → `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`(⚠️ 두 파일의 "Codex 의무/교차" 서술은 이 지침으로 **무효** — 자체 스택만 적용).

---

## 1. 현재 단계

> **현재 커서·baseline·다음 우선순위의 단일 SSOT = `aibrain/state/STATUS.md`.** 아래 미러 블록은 `scripts/aibrain/sync_claude_cursor.py`가 STATUS.md에서 자동 생성하므로 손으로 적지 말 것(세션종료 시 STATUS만 갱신 → sync가 CLAUDE 반영).
> 표에는 안정 포인터만 유지. 진행도는 `PHASES.md`·상세는 `docs/phases_detail.md`·완료는 `docs/phases_archive.md`·`aibrain/state/backlog/AB-*.md`·`memory/` 참조.

| 항목 | 내용 |
|---|---|
| **✅ 정본/브랜치** | **정본 = `main`** (= `claude/festive-hodgkin-8c1754`, 동일 커밋). 0→5D 전체 + candidate provenance 포함. 워크트리 파편화 **해소 완료(2026-05-29)**: festive 라인을 정본으로 채택해 main에 ff. `preserve/main-phase2-uncommitted-20260529`(b33ea4d)=옛 main 미커밋 Phase2 참고 보존(폐기 금지). `confident-blackwell`/`confident-bohr` 코드네임 브랜치는 superseded(작업 불필요). 상세 → memory `project-worktree-fragmentation` |
| **Python** | 3.11.15 (.venv at /Users/ljm/STOCKBOT_V3/.venv — worktree 밖) |

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-07-15 (loop·opus 세션8) — ★자율루프 재진입(owner PLAN.md §8 로드맵 pinned) · iter1 = S1 잔여 F2② 표시/실행 스탑 파리티 종결 (`a8230a3`)]**
**owner /loop 로드맵 = 새 pinned 우선순위**(Phase S→E→M→A→P→L·SSOT=flow_V2/PLAN.md §8). 진행 중이던 M-U7(2차진입 conviction·Phase P)은 로드맵상 후순위라 보류(researcher 지도 확보=manage/plan.md 반영 대기: consider_pending/decide_volume_gone는 단일 pending·reap이지 ladder 아님·실 ladder=`consider_plan_key`/`consider_plan_entry`).
**iter1 = S1 상태 실측 후 유일 offline-open 슬라이스 종결**: S-U1/U2/U3·F2①(60d34ec)은 기존 완료 확인. 실행(order_loop:3341·observe_loop:1387·EV replay)은 이미 intraday(`resolve_stop_source_level`), 표시 `scenario_stop`만 daily-scale로 발산(F2②).
**F2② 구현(`a8230a3`)**: `intraday_stop_override` SSOT 헬퍼 추출→executor·build_trade_plan(표시) 공유. 스캐너 표시 scenario_stop 이 단타×daily-scale=intraday 반영(owner "제대로 표시"). **§3-J 부수교정**: watcher chase R:R 게이트가 scenario_stop 행동소비 → 실제 실행 stop으로 판단(daily 넓은 stop 기반 false 강등 제거·단조·실행 하드게이트 재검). **safety-auditor No S0/S1/S2 merge-safe**(byte-identical·실행경로 무변경·watcher 단조·naked 불가). 정직표기: scenario_stop은 scenario_intake ladder leg2 admission도 구동(stop 타이트→기하무효 leg2 드롭=correct·보수적). +5 TDD·10554 passed·ruff clean. verdict=self-reviewed, no cross-model.
**S1 offline 스코프 완결** — 잔여 슬라이스는 게이트/선택: S-U4(반전봉 midpoint·선택)·S-U5a/b(분봉 fetch 확대·평일 probe)·S-U6(MAE 캘리브레이션·shadow)·표시버퍼 env-드리프트 latent(신규 등록·config-drift 가드·infra).
**iter2 = M-harness offline comparator (`entry_selection_report.py`·`174e698`+`4152fa4`)**: real-path(실 shadow 진입·선택층 적용) vs enter-at-open(전 후보·무선택) expectancy 를 같은 날짜·gross-R 로 병치(reuse-first·재구현0·3 TDD). **실측(06-30~07-06·fwd5): real-path -0.041R(n7) vs enter-at-open -0.410R(n93)**. **★quant-reviewer 정직화(§7-2)**: lift +0.37R 을 "선별 알파"로 읽으면 **과대주장** — 이 기간 atr_at_scan 전무라 baseline 이 전부 wide fallback stop(13~86%)·open 비대칭(baseline MTM 66% vs real drop 42%)·win% gross-vs-net = **confound 지배**. 지지 범위 = **"universe 균일 -0.4R = enter-at-open-wide-stop artifact 반증"까지**(iter7/8 "전부 나쁨" 반증). **선별 vs 스탑 vs 승자실현 미귀속.** clean 귀속 = **M-harness-v2**(atr 역사 백필·open 대칭·n↑·PLAN §3 등록). 10557 passed.
**iter3 = C1c RETEST 2-phase 설계(`a51b7a4`·설계-선행·order-path) + offline 로드맵 수렴 관측**: 실측으로 **E1=soft**(YES는 entry_decider 분기표 consolidated·DISCARD=의도적 style-TTL·WATCH=기존 score 커버)·**KR sector plumbing=이미 구축**(krx_sector·SECTOR_LEADING·sector_rs)·S-U4=marginal 확인 → **offline Phase S/E 로드맵 대체로 완료**. 진짜 substantive 잔여 = **C1c**(현 v1=chase-demote fallback ladder·watcher stateless·RETEST_ARMED 래치 부재). researcher 매핑→design_C1.md §C1c 3 슬라이스(C1c-1 phase-1 래치[predicate+상태+shadow·additive live-inert]·C1c-2 offline replay edge·C1c-3 live[order-path·Grok]).
**★로드맵 수렴 관측(owner 판단용)**: offline 고가치 작업이 **거의 소진** — 잔여는 (a)C1c-1(shadow 래치·offline·safety-auditor 가능) (b)측정 유의성/Phase A·P 동적화 = **평일 봇 가동 표본** gated (c)C1c-3 live·L 점화 = **order-path Grok + owner** gated. 즉 무한 offline 진행보다 **평일 shadow 가동**(표본)·**owner 라이브 결정**이 다음 대형 레버.
**iter4 = C1c-1a phase-1 순수 판정(`c4045bc`)**: `trade/entry/retest.py` — `break_observed`(저항 종가 돌파=decide_support_lost 이탈의 UP 미러·같은 버퍼 계약)·`retest_confirmed`(반전 지지 되돌림 터치∧종가 홀드). 순수 함수·order-path 무접촉·trade-inert·prior=A3(종가돌파 역할반전). 21 분기표 TDD(버퍼경계·honest fail-open/loud). 10578 passed. **자료조사 재사용점**: M-8 close_confirm(decide_support_lost)·A3 prior.
**iter5 = C1c-1b-i 래치 상태기계(`aa0e053`)**: scenario_queue `RETEST_ARMED`(pre-position) + 전이표(WATCH→RETEST_ARMED·RETEST_ARMED→{TRIGGERED,ABORT,EXPIRE}) + `_advance` TTL + `_retest_advance`(순수·swing 돌파 gate·entry1 역할반전) + `advance_retest` store. C1c-1a predicate 소비. **safety-auditor No S0/S1/S2 merge-safe**: additive-only·**live-inert(advance_retest 무배선=shadow/live 양쪽 unreachable)**·S4 immortal-TRIGGERED 무접촉·naked 없음. +7 TDD·10585 passed.
**다음(iter6) = C1c-1b-ii observe_loop close-window sweep 배선**: bar_fn→(close,low) 완료봉(M-8 close-window 미러)·**observe_loop 전용(order_loop 무접촉=live-inert)**·env `RETEST_LATCH_ENABLED` default OFF. safety-auditor **live-inert 재감사** + auditor flag=**배선 시 Grok 교차(§8)**. **★수렴 재확인(owner)**: C1c-1a·1b-i=안전 무배선 foundation 완성. C1c-1b-ii(flag-off 배선)=마지막 offline 빌드·**enable(behavior)·C1c-2 edge·C1c-3 live 전부 평일 shadow/Grok/owner 게이트**. offline 자율 소진 임박. 미커밋 4문서=이전 세션 flow_V2 재편(별도).
─────────────────────────────────────────
현재: **[2026-07-14 (loop·opus 세션7) — ★S-phase 스탑 뼈대 착수: S-U1 진입TF swing-low producer 완료 (owner 로드맵 "지금 당장 S1/S4/E2 → … → L+Grok")]**
**자율 루프 신 로드맵(owner PLAN.md §8)**: Phase S→E→M→A→P→L. SSOT=flow_V2/PLAN.md·FLOW_MAP.md. 상세=git 이력.
**★iter11-20·18 커밋·safety-audit 3회 No-S0·10531 passed. ⚠️owner 검수(2026-07-14): iter18 정지=성급·과대표현 정정.**
- **하드 배선(코드로 닫힘)**: S1 스탑TF(S-U1 `4775db5`·S-U2/U3 `6f19150`·단타×daily-scale intraday_swing_low 우선·F1 shadow structure_lo 가드·**범위=단타 일부·스윙/이벤트 일봉 유지**)·S4 관측(`1fb4404`[정정·구 1aa6f82=amend前 stale]·intake_summary·B1)·E2(`8f0f788`·do_not_chase→QUEUE·G8)·S5(`c1cc829`·SCREENER entry_strategy 언더레이 정합·G5·⚠️pullback 사이징 zone→ATR 전환 shadow 검증 잔여).
- **문서/부분**: S2(`e1d1a94`·matrix 필드 provenance-only=**의도적 미소비 재라벨**·G2/G3 기능해소 아님)·G1=**부분**(단타 경로만·표시↔실행 F2 잔여). A-scout(`16e152d`·prior-first·효과 미측정). **∴ "10갭 중 5해소"=과장. 실상 하드2(G5·G8)+부분1(G1)+문서2(G2·G3).**
- **★M-book 착수(`fede0b3`·정지 정정)**: 실 원장(n=7 closed) 산출 — mean_gross_R=**-0.041**·win 2/7·**TIME_STOP 5/7·TP히트 0·pyramid 0**·S04_breakout -0.47R → iter8 "진입/스탑 병목·승자 목표 미도달" **실데이터 확증**. exit_reason_distribution 재사용 배선.
**게이트 정직 재분류(owner 검수)**: **지금 가능(오프라인)**=M-book✅한·F2 하네스(resim→resolve_stop_source_level·ATR 일봉 재계산)·S3 producer 뼈대·ATR stamp·PLAN 갱신. **진짜 게이트**=역사 분봉 activation 완전재현(KIS 당일only)·Phase P 발화표면 통계(표본=시간)·라이브 점화(owner)·A-scout 임계 튜닝(측정前=과적합).
**★재개 실행(owner 검수 후·정지 성급 입증)**: **M-book**(`fede0b3`·실 원장 −0.041R·TIME_STOP 5/7 진단) + **F2+ATR stamp**(`60d34ec`·extract_stop_map 이 실행 stop[resolve_stop_source_level·intraday 우선] 재현·CandidateItem.atr_at_scan 영속·+6 TDD) 완료 = **"게이트라 못함" 2건을 코드로 반증**. 10534 passed.
**★owner 검수1(정지 성급·과대표현) 반증 — 5 offline-doable 실구현**: M-book(`fede0b3`)·F2+ATR stamp(`60d34ec`)·S3 producer(`b932b28`)·M-excursions(`56e3f22`·`003bcbd`·Position low_water→shadow MFE/MAE=M-book 3축 완결). safety-audit No-S0.
**★★owner 검수2(핵심 정정): measure-first 재발 금지.** 내가 "표본 후 배선"·"발화 표면 있을 때만"(=대표님 지시 아님·내 오귀속)로 관리/알파 동적화를 measure-first 게이트로 묶은 게 [[feedback-kill-measure-first]] 위반. **정답=이론/논문/상식 prior 로 지금 배선→shadow 돌리며 보정.** 표본은 검증용이지 배선용 아님. 확인: 내 전 변경은 shadow(observe_loop)에 이미 적용(라이브 점화=실자본만 별개). pykrx 일봉만이나 역사재현(M-harness) 자체가 measure-first 목발=불요.
**★관리 동적화 착수(prior-first) — #1 불타기 conviction 게이트(`3ce3ca9`)**: 완성된 conviction 엔진(exit_forecast·dead code)을 승자 레버로 배선 — 신고가·MFE 후 다축 conviction(ADD lean)일 때만 추가(EXIT lean=2571 prior 존중 미사용). env PYRAMID_CONVICTION_GATED 기본 ON·shadow 보정. safety-auditor No-S0/S1 demote-only·불변식 assertion 추가. 24 테스트 마이그레이션·10548 passed.
**다음(계속·prior-first)**: 관리 21결정 나머지 동적화를 prior 로 배선(동적 트레일 conviction·2차진입 계획 물타기·동적 TP 등)·add_thr env 노출. red line(raise-only/1R/anti-martingale) 제약 유지. 봇 평일 가동 시 shadow 가 발화 데이터 산출→보정. verdict=self-reviewed, no cross-model.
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
- 현 우선순위: `flow_V2/BACKLOG.md`(국장 열린 항목 — B2·B3집행·C1c·C1-3축 + 평일 실관측) + **`us_flow/` 미장 구축**(U0 probe → 뼈대). 구 flow/ 로드맵 §12 = 2026-07-12 삭제(git 이력·R1~R3 잔여는 BACKLOG 로 승계된 항목만 유효).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인됨 (owner 2026-07-12 — 구현 대기, 각 §7-8⑤ 오프라인 검증 선행)
- ✅ **C1b intent 게이트** — 대안 후보 채택(C등급 사이징 0.5×+IMMEDIATE만 금지·지정가 진입 허용). shadow replay 오프라인 검증 → 배선. design_C1.md §C1b 잠금.
- ✅ **validate_state 경로 현행화** — PATH_IMPACT 구경로(engine/·v3_trader/·shared/) → trade/·data/ 갱신 + evidence whitelist shared/→data/. 엔진 보호 게이트라 승인 하에 수정.
- ✅ **C3 Allocator 배선** — allocate_portfolio 호출 0 → 배선. 사이징=정책급, 오프라인 검증 선행.
- ✅ **C4 3rd tranche 배선** — 현 2-leg → 3차 leg 추가. anti-martingale·1R 불변식 유지.

## 승인 대기
- (없음 — 2026-07-12 4건 전부 owner 승인)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **뼈대 통합 = 완주(박제 `PHASES.md`)**. 현 진행 = 알파 확장([`flow_V2/BACKLOG.md`](flow_V2/BACKLOG.md)) + 미장 구축([`us_flow/`](us_flow/plan.md)). 실자본은 shadow 성과 후.
> 과거 아키텍처 빌드 Phase 0–6(common→discord→trader→paper→dashboard→OSM→prod)=완료/이관 → `docs/phases_archive.md`.

---

## 3. 모듈 현황

> 전체 모듈 카탈로그 = [`docs/module_map.md`](docs/module_map.md) (ON-DEMAND — 모듈 작업 시 Read). 55KB 코드맵을 매 세션 always-load 비용에서 분리(WS1-6 3계층). 코드 구조 = `aibrain/PROFILE.yaml` source_roots.
> 신규 모듈 추가는 세션종료 의무(§5) → `docs/module_map.md`.

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/ # 오류 0 필수 (= make lint)
```

- shared/candidates/ 변경 없음 (테스트는 tmp_path)
- env 비밀값 출력 없음
- boot guard 정상 확인

---

## 5. 세션 종료 의무

```
□ aibrain/state/STATUS.md '현재:' 커서 갱신 (요약 + 다음 우선순위) ← 진행 커서 단일 SSOT, CLAUDE §1 손으로 적지 말 것
□ python3 scripts/aibrain/sync_claude_cursor.py → CLAUDE.md §1 미러 자동 동기화
□ 신규 모듈은 docs/module_map.md 에 추가 (CLAUDE §3 = 슬림 포인터)
□ memory/MEMORY.md 인덱스 갱신 (1줄/메모리)
□ Phase/사이클 완결 시 git 커밋 + `git status` clean 확인 (미커밋 누적 금지)
□ 커밋 전 `sync_claude_cursor.py --check` + pytest baseline 일치 확인 (working tree만 통과 ≠ 커밋된 실제)
```

상세 → `.claude/rules/workflow.md`
