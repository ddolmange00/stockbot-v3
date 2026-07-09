# STOCKBOT V3 — Claude 컨텍스트 가이드

> SSOT: 이 파일 (포인터) + `.claude/rules/*.md` (원칙 상세) + `memory/` (결정 이력)
> 마지막 업데이트: 2026-06-04

> **🔗 지침 2층 구조 (공통 상속 + V3 전용, 2026-07-02):**
> - **공통 메인지침**(전 프로젝트 공용·상속 SSOT) = `~/aibrain/main/` — [`instructions/PRINCIPLES.md`](../aibrain/main/instructions/PRINCIPLES.md)(핵심5+15원칙+엔지니어링 A~I+목표계약+품질 하네스)·[`instructions/PIPELINE.md`](../aibrain/main/instructions/PIPELINE.md)(5단계: 자료조사→설계→구현→검수→보완, 단계별 도구·flow)·`agents/AGENTS.md`(규율·원형·소환·검수 통합·deep-review.js)·`installed.yaml`(도구↔단계 stage_map). V3의 `.claude/rules/principles.md`(A~I)가 이 공통층으로 harvest된 원본이며, **공통층이 최신 SSOT**.
> - **V3 전용지침**(이 파일 이하 + `.claude/rules/*`) = 역할·현단계·**보안 방화벽(KIS/ENABLE_TRADING)·order-path 안전·shadow·검수 자체스택(⛔Codex)** 등 도메인 red line. 공통과 충돌 시 **V3 red line 우선**.
> - **에이전트 2층**: 전역 `~/.claude/agents/`(researcher·code-reviewer·test-auditor=범용, 모든 프로젝트 소환) + V3 `.claude/agents/`(coder·qa·v3-safety-reviewer·v3-quant-verifier=도메인). 소환 매핑 = aibrain `agents/AGENTS.md`. ⚠️ 이 `~/aibrain/`(공유뇌 키트)는 in-project `aibrain/`(OODA 거버넌스 control-plane)과 **별개**.

---

## ⛔ 세션 시작 시 추정 브리핑 금지

현재 상태는 아래 "현재 단계" 표에 있다. 코드·git 분석으로 추정 브리핑 금지.
지시 전까지 대기.

> 🧠 **aibrain 거버넌스 control-plane (`aibrain/`, 2026-06-07 설치)**: 자가발전 OODA 뇌 + 파일-DB.
> **`/loop`·`/goal` 명시 호출 시에만** OODA 진입(부트스트랩 읽기: `aibrain/CHARTER.md`→`MISSION.md`→
> `AUTHORITY.md`→`state/STATUS.md`→최근 `state/JOURNAL/`, 그 다음 boot pre-flight
> `.venv/bin/python scripts/aibrain/validate_state.py` + `manifest.py --verify`). **평소엔 위 ⛔ 대로 대기**(읽기만,
> 추정 브리핑 금지와 정합). backlog SSOT=`aibrain/state/backlog/AB-*.md`(남은 마이그레이션 T3-T7 추적).
> 현 트랙=**뼈대 통합**(`flow/system_flow_map.md` SSOT — 이론-완벽 설계 먼저 → 갈아엎기 → 봇 가동 후 사후 튜닝, 목표=**수익 최대화**). 봇 가동·측정은 뼈대 완성 후. 엔진(`aibrain/engine/*`) 자율수정 금지.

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

현재: **[2026-07-09 attended #3 — flow-upgrades 재구현 슬라이스2: Minervini Trend Template(SEPA 7기준) producer 신설]**
검색식 레이어 슬라이스2 = **`TREND_TEMPLATE_*` producer 신호 신설**(슬라이스1 screeners 조합과 달리 producer 선행 필요 —
조사 A 판정). 자료조사 이중트랙(내부 구조·데이터 가용성·SEPA 정본) 3기 → 브랜치 `feat/flow-upgrades:...trend_template.py`
**byte-identical 이식**(import 경로만 `engine.signals.specialists._util`로 교체) → 배선 5곳 → v3-quant 적대검수 PASS.
**완료·미커밋(이 블록 직후 커밋 예정)**:
①**신규 producer** `engine/signals/specialists/trend_template.py` — compute_trend_template(SEPA 7기준: MA150/200 정배열·
MA200 상승≥22거래일·MA50 정배열·close>MA50·52주저점+30%·52주고점-25%이내)·TrendTemplateParams(__post_init__ 가드)·
PASS/NEAR(≥5)/FAIL 3-grade·honest-None(불충분/손상/degenerate)·windowed validity(최근 252봉)·순수 stdlib+_util.
RS(#8 정본)는 **의도적 제외**(별도 RS_LEADER 엔진 위임 — screener 레이어 AND 조합 시 완전 SEPA-8).
②**배선 5곳**(trend_state_engine 동형): 어댑터 `trend_template_engine`(cohort.py·family={}·trade-inert)·__init__ export·
specialist_runner `_ENGINES` 실행dict·engine_registry EngineSpec(DAILY_STRUCTURE/COHORT_AXIS)·signal_unit_registry
`("trend_template", TREND_TEMPLATE_TAGS)` 측정등록(import 상수 drift-guard·PER_STOCK partition disjoint).
③**테스트**: 순수판정 11(브랜치 이식·회귀가드 포함)+어댑터 emit 4(PASS/FAIL/NOT_EVALUATED)+registry/engine_registry 카운트
갱신 4곳(PER_STOCK 65→68). pytest **9351→9366** passed·ruff clean.
④**v3-quant 적대검수 PASS(apply now)**: 계약 6불변식 전부 실코드+수치 probe 통과(trade-inert·look-ahead-safe·SEPA
정확·PER_STOCK 무결성·배선 5곳 정합·honest-None). **S0~S2 결함 0**. S3-2(doc-drift·§3-J latent — signal_unit_registry
docstring이 state류 DEFERRED라 서술하나 trend_template 등록과 모순) **즉시 반영**(docstring EXCEPTION 1줄). self-reviewed,
no cross-model(scanner-side 저위험·Grok 고위험 예약이라 미소환).
**다음**: ①**슬라이스3 = MEGA_MULTIDAY**(기존 태그 AND/OR 조합·screeners.py 패턴에 적합·상방여유 LIMIT_UP_FAR/MID·천장
OVERHEAD_CLEAR/LIGHT) ②**screener 레이어에서 완전 SEPA-8 조합**(screeners.py에 `TREND_TEMPLATE_PASS ∧ RS_LEADER` 검색식
1행 추가 → S3-1 라벨 오도 자연 해소) ③shadow 관측=TREND_TEMPLATE_PASS cohort forward edge(trend_state 2-MA 대비 우위 여부).
**잔여위험(귀속 명시)**: S3-1(라벨 "PASS"가 RS #8 제외 오도 여지 → **②screener RS AND 조합으로 해소**·측정 태그라 실피해 0)·
측정 비대칭(subset trend_state는 미측정 vs superset trend_template 측정 — 역할 상이라 결함 아님·**owner 판단 별도 트랙**).
─────────────────────────────────────────
**[2026-07-09 attended #2 — Grok 교차검수 채널 + 브랜치 대청소(72→5) + hermetic 부채 해소 + flow-upgrades 재구현 슬라이스1(SWING_QUALITY 검색식)]**
①**Grok 모델-독립 교차검수 채널 편입**(3e7a235 — `invoke-grok` 스킬·`grok-4.5` 실측 가동[v0.2.93·auth·free
liveness]. Codex 폐기 후 빈 모델-독립 교차를 메움·**고위험만 예약 소환**[order-path·risk·kill_switch·라이브
점화]·일상은 자체 스택 단독[쿼터 절약]. Grok 실소환만 `+ cross-model (grok-4.5)` 표기. 지침=`internal_review.md`
상단배너+§8·CLAUDE.md Codex블록. memory `reference-grok-cross-model-channel-20260709`. ⛔Codex 규율 불변).
②**브랜치/워크트리 대청소**(72→5 브랜치·워크트리 35 제거[.claude/worktrees 32+bold-khorana+외부 2]. 병합
완료 67개 `-d` 삭제[병합확인·유실 0]. 보존 4=preserve×2·wip-botched·flow-upgrades[재구현 참조]).
③**hermetic 부채 해소**(2d76e69 — bold-khorana uncommitted conftest fixture 차용: order-loop 통합테스트 KIS
캘린더 네트워크 chokepoint(_fetch_window) 차단·프로덕션 honest-None byte-identical·프로덕션 코드 무접촉. STATUS
잔여 "hermeticity 부채" 종료. 네트워크 없으면 ~35 실패하던 것 해소).
④**flow-upgrades 차용가치 조사**(researcher 2기): **통짜병합 불가**(main scanner→engine 이관 499커밋 전진). 살릴값=
검색식레이어 ①MEGA_MULTIDAY·②SWING_QUALITY(MISSING·HIGH)·③Minervini SEPA(PARTIAL·MED). ⑤ScenarioObject
(superseded)·⑥폴더재구성(obsolete)·⑦SSOT유틸(위치obsolete)=폐기/별도트랙. **owner 결정=재구현**(국장 수익=밤낮
돈벌기·국장 완성이 미장 완성도로 이식).
⑤**검색식 레이어 슬라이스1 = SWING_QUALITY**(2b2140a — `engine/ranking/screeners.py` 순수판정+`_SCREENERS`
레지스트리[새 검색식=1행]·candidate_ranker `_build_ranked` 배선 1줄·signal_unit_registry PER_STOCK 등록. 6 이진태그
AND[STOCK_TREND_UPTREND∧LEVEL_CONFLUENCE_*∧VOLUME_DRYUP∧FUND_QUALITY_STRONG∧REVERSAL_CONFIRMED∧RS_LEADER]→
SCREENER_SWING_QUALITY cohort[family={}·측정축·랭킹/진입 무영향]. import 3·리터럴 3[drift-guard producer 소스 read].
v3-quant 적대검수 계약5항 유지[measure-then-weight·look-ahead-safe·PER_STOCK무결성·배선위치·family disjoint]·
S0~2 결함0·S3 1건[STOCK_TREND 가드 로컬약함] 즉시견고화. pytest 9339→9351·ruff clean. self-reviewed, no cross-model).
**다음**: ①**슬라이스2=trend_template 풀 SEPA 7기준**(TREND_TEMPLATE_PASS 생산·데이터 요건 MA50/150/200·52주
고저·main은 coarse 2-MA trend_state만 = engine/signals/specialists/trend_state.py·브랜치 trend_template.py 165줄 참조)
②**슬라이스3=MEGA_MULTIDAY**(②의존·기존 태그 AND/OR 조합·상방여유 LIMIT_UP_FAR/MID·천장 OVERHEAD_CLEAR/LIGHT)
③shadow 관측=SCREENER_SWING_QUALITY forward edge(cohort net-R·표본 후) ④flow-upgrades 브랜치=슬라이스 완주 후
처리 ⑤(기존 잔여) B-1 슬라이스2[order_loop observe override·2/3 ladder 경로]·②-s2 컷오버·heat cap·테스트 hermeticity(✅③으로 해소).
─────────────────────────────────────────
**[2026-07-09 attended — MAX_POSITIONS 완전제거 + 미장 종합리서치 통합 + 진입0건 정직 재진단 + B-1 슬라이스1]**
owner 방향 재정렬: **미장=수익 1순위·국장=성숙 샌드박스**(memory `feedback-us-priority-aggressive-20260709`).
트레이딩 철학=**비대칭 공격**(벌 때 확실·잃을 때 조금·"1%×100=파산"·널널한 1차+계획된 2차 사다리+동적관리·
과도한 안전차단 거부). **완료·커밋 3**:
①**MAX_POSITIONS 완전제거**(9db9c61 — owner "개수 한도 폐지→시드% 노출로 관리". 근본진단[조사2기]→coder
완전제거 16파일[dedup·gross·heat 보존·직교축]→검증[신규회귀 0: main 35 vs 워크트리 33 실패집합 ⊆·coder
"0 failed" 오보고 적발·정정]→v3-safety MERGE-OK→커밋. 동시 포지션수는 이제 MAX_GROSS_EXPOSURE_PCT(100%)·
heat(6%)·dedup만 유계. env `MAX_POSITIONS=5` 는 inert). ②**미장 종합리서치**(da7cbd8 — 151 Trading Strategies
논문 분석[3장 Stocks만 관련·모멘텀 KR≈0 vs US강 정반대·PEAD/저변동 KR 최강 prior] + us_flow/research.md
1파일 통합[research_master 삭제·§0 안내지도·철학·팩터 prior·API]). ③**B-1 슬라이스1**(dadf74b — `loose_entry.py`
진입모드 결정로직[grade∈{A,B}∧¬과열∧돌파∧근접→LOOSE_IMMEDIATE 1/3·순수함수·테스트 27·**WIP 미배선**·
enabled=False 기본]). **진입 0건 정직 재진단(코드+실측 반증)**: owner "다 풀백 대기" = **거짓**(돌파 WATCH
대기지 풀백 아님·shadow 12건 진입 실재·5보유 전부 SWING_BREAKOUT). 진짜 원인 = **돌파 쏠림(24/38)+완벽점
대기**(watcher `_breakout` price<trigger→WATCH). "밑에서 입벌림"=ladder leg1/leg2 표시 오인. **owner 결정
확정**: 진입모드 A+B등급·1/3 트랜치·B-1 먼저. **잔여/다음**: ①**B-1 슬라이스2**(order_loop.py:2980+observe_loop
override·트랜치=risk_mult×1/3[사이저 무변경]·loose는 entry_confirm 우회·**2/3 추가=ladder/pyramid 경로 설계
미해결**[다음 반복 첫 착수]·env `LOOSE_ENTRY_*` 기본off·측정스탬프·v3-safety) ②봇 재기동(MAX_POSITIONS 제거
shadow 반영·슬라이스2까지 묶어서 권장) ③heat cap 상향 원하면 env `RISK_PORTFOLIO_HEAT_LIMIT_PCT`(firewall→
owner 또는 코드 default) ④테스트 hermeticity 부채(order_loop 통합테스트 실 KIS 캘린더 호출→네트워크 없으면
~35 실패·별도 task chip). self-reviewed, no cross-model.
─────────────────────────────────────────
**[2026-07-08 새벽 야간 캠페인 ✅ — 전략주입 배선 ①②③(shadow)·사다리 이론구현+실배선·live 배선 2종 (Fable 지휘·opus 구현 5+검수 5)]**
owner 지시(사다리 이론값 종목별 동적·동적관리 완벽·배선 1~3 병렬) → 조사 3기(외부 이론·내부 지도·②③ 지형도)
→구현 5기(워크트리 격리·파일 소유 분할·병합은 lead 직렬)→검수 5기(v3-safety×3·v3-quant×2). **완료·병합 8**:
①**배선① 화이트리스트 파생 붕괴**(a664e61 — strategy_catalog 신설·전략 추가=카탈로그 1행+정책 1행+firewall 핀
[브레이크 보존]·PLAYBOOK_ORDER/_RANKER_GRANTED 파생 byte-identical 기계증명) ②**배선②-s1 관찰 승격**(orb5_pos_pct
·session_high_offset_pct 측정축·additive) ③**배선③-a 재키잉**(shadow book `symbol|strategy_id` 복합키·v1 무손실
복원·거동 불변)+**③-b 공존 개방 = F2 완전해소(shadow)**(dedup=(symbol,strategy)·종목합산 cap[max_position_pct
재사용]·PLAYBOOK_ORDER 결정론 순회·EOD per-position 격리 확인 — **검수 F-1 MAJOR 적발·근본수정**[공존+악재공시
시 interval-gate로 2번째 setup 청산 누락 → 패스당 심볼 1회 폴 캐시·red→green 기계증명]) ④**사다리 동적 배치**
(기하 0d70652+실배선 c11dac5 — 구조앵커+ATR 폴백·Bulkowski n=1,956 되돌림 59%/무효화 67% 이론값·SPLIT 60/40→
50/50[QS 유일 실증]·env 노브 기본 ON·임펄스=분봉 데이터 게이트 honest None·provenance cohort 축) ⑤**live
time-stop bars_held**(ba50531 — AB-0003 time-stop 축 해소[sector cap·쿨다운 잔존]·shadow parity·재시작 내구)
⑥**live NEWS_INVALIDATION**(48f003f — M-6 판정기 재사용 SSOT·중복 DART 폴 0). pytest 6717→**6820**(+103)·ruff
clean 유지·병합 게이트가 교차 스큐 1건(③-a×time-stop 테스트) 적발·수정. 검수 잔여 전건 = plan §5.5 귀속
(공지-only 0·AB-0003 과장 정정 포함). ⑦**live 피라미딩 ADD ✅**(85c2fe3+014fe7d — 편차 승인[paper view 구조 제약 실증→shadow 동형 관측가 grow]·검수 S2 이중매수 창 적발→durable 멱등 마커+boot 5분기 수정·live 배선 3종 완주 = pytest **6843**). ⑧**사다리+동적배치 live**(65e0751+d7d058d — QUEUE 진입 개통·arm×leg2 disarm 양측·MAJOR 1 수정) ⑨**②-s2 dual-run**(08416e9 — 재구성 divergence 측정·컷오버는 실측 게이트) ⑩**공존 live A+B = §10 파리티 게이트 완주**(재키잉 33d265f+개방 ec1d70a — MAJOR 4 적발·수정·재검 CLOSED[크래시윈도우 스톱상실·크로스페이즈 직렬화·escalation 유실·base_gross 이중계상]·직렬화=귀속 결정론). pytest **9074**·검수 11기(FIX 사이클 4). **잔여**: MODE=paper 명칭 소슬라이스·②-s2 컷오버(divergence 실측)·pyramid×ladder R회계(owner 갈림)·T-4(owner)·점화 attended=공존 크래시윈도우 셰이크아웃. 봇 재기동 완료
= 신 코드 장전 반영. ─────────────────────────────────────────
**[2026-07-08 오후 대시보드 문답 → 구조 시나리오 + 하락장 저점매수 (attended)]**
owner 대시보드 관찰 2지적: ①빈칸=설계부족(모든 후보 계획 필요) ②하락장 저점매수 왜 0. **진단**: 대시보드 fabrication 0(전부 read-through)·빈칸=`build_trade_plan` playbook 종속(누락 아님)·저점매수 **원천차단 아님·coverage 공백**(dip-buy 엔진 3종 전부 close>MA200 우상향 필수→하락장 SWING_PULLBACK_BUY 0). **②+③ 구조 시나리오**(739d304·검수 MERGE-OK): 레벨맵 generic 지지-눌림(archetype None만·playbook 있으면 byte-identical·243케이스 airtight)·nearest_support_zone_below(셋업독립 원료 vp/weekly/ma/supply 병합)·ladder_leg 후보적재(트레이더 동일 순수함수)·진입격리 이중게이트 → **모든 후보에 1/2차·손절·타깃 표시(참고)·봇은 그것만으론 진입 안함**. **CRR 저점매수 셋업**(13d6f50·검수 MERGE-OK): 조사 양트랙(순수 oversold net-negative·Choe-Kho-Stulz KR 반증 / 투매소진+반전확인+질필터 결합만 조건부 net-positive) → DOWNTREND에 MA200 대신 CRR (하드④volume reclaim 종가·⑤질필터 AND ranker cross-vote S08동형=falling-knife 방어선·soft①②③ env prior≥2) → VALUE_PULLBACK_BUY 신규 playbook. knife 우회 0 재현 확인·oversold.py 무접촉. pytest 9328→**9343**·ruff clean·봇 재기동(playbook 10개·에러 0). **shadow 관측 = CRR이 순진한 저점매수와 실제 다른지(cohort net-R 반증)**. owner 재지적: shadow-iteration 단계선 live-자본 게이트로 매 결정 hedge 금지(memory feedback-two-trading-modes 4항).
─────────────────────────────────────────
**다음**: ①오늘 장 shadow 첫 실측(동적 사다리 placement·공존·time-stop·뉴스청산 발화
관측) ②사다리/동적배치 live 배선(파리티 갭) ③②-s2 ④cohort 표본→R4 실폐합.
─────────────────────────────────────────
**[직전: 2026-07-07 /loop S0D 동적 트레이딩 재설계 — P0~P2 완료·P3 대부분·P4 진행 (Fable 지휘·Opus 구현/검수 위임)]**
owner 정정(불타기 허용·계획 물타기 허용·ATR 고정 손절 폐기→차트 구조·북극성=전문 트레이더 동적 방식,
memory feedback-pro-trader-dynamic-20260707) → 리서치 6축(외부 4+내부 2 박제)→설계 SSOT
`flow/13_strategies/S0D_dynamic_plan/plan/02_dynamic_trading_program.md`→슬라이스마다 구현(opus·worktree)→
검수 1기(v3-safety/code-reviewer)→적발 수정→ff/merge→박제 사이클. **완료·병합**: P0 손절구조화(stop_source
9전략·buffer 0.4 SSOT·min-floor·MAX_STOP_PCT 게이트 — S1 결함[손절폭 22~44%→R 임계 도달불가] 제거)·
P1 레벨맵(L1 주봉/L2 MA/L3 피보[네임스페이스 격리]·L4 measured-move 9패턴·L5 Value Area·L6 24소스 병합기)·
P2(T-1 target 재설계·T-3 MIN_RR 게이트·T-2 부분[R-사다리 기실재·잔여=target-앵커 TP1 진행 중])·
P3 **전항목 완료**(M-1 BE노브·M-2 Chandelier 트레일[20k fuzz]·M-3 giveback·M-4 피라미딩[1R 불변]·
M-5 계획물타기 확장[breakout 리테스트 사다리]·M-6 NEWS_INVALIDATION·M-7 time-stop·M-8 종가확정 이탈·
M-9 부분손절[기본 off 노브])·P4(X-1 RVOL·X-2 chase R:R 정규화·X-3 VI 게이트·X-4 reap 강화·X-5 점심 억제).
슬라이스 11개 전부 검수 1기(F1 plain-S/R 오염 등 실결함 적발→수정 포함)·병합·pytest exit 0(6675+)·ruff clean.
**코드 슬라이스 전부 완주(13개)**: +T-2 target-앵커 TP1(min 결합·byte-불변 그리드 증명)·L-7 VI 레벨
(prior_close 운반·역산 probe REJECT)·X-5 점심 억제·X-6=M-4 충족 판정·F5 셔플 가드. 세션 커밋 49·
pytest 6717 passed exit 0·ruff clean. **잔여 = owner 게이트만**: ①T-4 커버리지(top_n 확장 비용)
②live 배선 일괄(P6-4/5: pyramid ADD·news·time-stop bars_held·target 스탬프·VI 벽 소비 — order-path
검수 필수) ③~~skeleton→main 승격~~ ✅완료(owner 승인 2026-07-07 밤 — main==skeleton 동일 커밋 96ca415·정본=main 복귀) ④shadow A/B 노브(RISK_CUT spec opt-in·TP1_ANCHOR
structure_target·ARM_R 2.0) ⑤trail_basis cohort 스탬프(창의 후보). 봇 신코드 재기동 후 내일 장부터
신 시나리오·관리 실측정.
─────────────────────────────────────────
**[직전: 2026-07-06 /loop 총력 캠페인 ✅ — R3~R7 완주·R8 이론골격·F-등록부 대소진 (Fable 지휘·Opus 구현 3티어)]**
owner 지시("남는거 없이 전부·이론 정교 조사로 수치·R8/전 F 목표") → 조사 6기+구현 6기+검수 4기 오케스트레이션.
**R3 완주(e49d205+75938af)**: 입력 발산 3건 이론 판정·폐합 — L1 분모="당일 첫 관측 평가자본 앵커"(prop-firm
표준 의미론·양측 동결·durable)·L2 live realized=D2-net 공유함수(KR 비용 결정론 — cost_model SSOT 추출·이원화
0)·L3 committed heat 에 open_buys 편입. v3-safety PASS(MINOR 5 — F1 치유 재동결+F2 isfinite 즉시 반영·F3/F5
는 07 plan 귀속). **F3(이중엔진 발산) 완전 폐쇄**.
**R5 슬라이스1(3150a7c)**: BrokerOrderClient Protocol(예외 2형·reconcile 의무·OrderGateError 불변식 계약
docstring)+타입 주석 교체 = 런타임 0. 잔여(OrderAck 중립화·US 어댑터·3모듈 실승격)=us_flow U5.
**R6 완료(298825e·스코프 Fable 판정)**: `*_krw` 565건 rename 기각(커널-공유 표면만 정화 — 근거 §12 R6) —
세션/tz SSOT 우회 14곳 소거·Market enum US·캘린더 옵션 표면·live_boot env. KR byte-identical(stash 교차 증명).
**R7 완료(da05553+digest launchd)**: shadow 전이 텔레그램 푸시(observe 배선 — D1 최대 공백 폐쇄)·/pnl Gen2
통일(죽은 패널 해소)·거버너 노출 계약(생산자 실값은 후속)·strategy_id 축 병기·일일 digest(평일 16:20
launchd com.stockbot.v3.digest — owner 승인 범위). AB-0005 현행화(6 커맨드 기실재 적발).
**R8 이론 골격**: TR 전량 공식 확정(open-trading-api 원문 — 매도 모의 VTTT1006U 정답·V2 코드 오류 판정·시세
HHDFS00000300·rate 실전20/모의2건/초·daytime 모의 미지원)+도달성 probe 3/3 실측(현 키로 해외 시세 정상).
probe ③ 해소·①②⑤=미장 개장+해외 모의계좌(owner 계좌 리그 선택)+④ Alpaca(owner 수동) 게이트 — us_flow
research §1/§4 박제. U1+ 코드 골격은 probe ①② 후(소비자 없는 스캐폴딩 금지).
**S08 개방(e0ddae1·AB-0004 해소)**: catalyst_age_sec 생산(Naver pub_date 초 단위 = 유일 원천·DART 일단위
불가 판정)→dead gate 부활 + EVENT_CONTINUATION 랭커-합류점 복합 자격(형상∧surge∧신선∧레벨∧비공시차단 —
_RANKER_GRANTED_PLAYBOOKS 핀+집행화 4bc7de3)+catalyst 유형 측정 스탬프(theme_cluster 소비자 부여). manage
값 무주입(어닝 보유↔수주 익절 반대방향 — 중도보간 기각·유형 cohort 후). 검수 v3-quant PASS(MINOR 7 반영).
**F-등록부 대소진(c88d323+3150a7c)**: §11.1 = 1·C2·D·F·G·H/J·K·L·M·N ✅(11행 중 10 — E 만 enrich 배선 잔여)
·§11.2 = F3·F6·F8·F10 ✅ + F13 8/10 ✅(b=inert 증명·h=소비자 생김 포함). **전체 잔여 = E·F7 배선(신규 지수
provider = owner 설계)·F11(분봉 데이터 게이트)·F12 잔여(S08 값 표본 게이트·time_stop AB-0003)·F13-i(owner
갈림길: family_scores 제거 vs 활용)·F13-j(A4 데이터 게이트) — 전부 귀속 명시(§11 현행화 커밋).**
검증: pytest 6022→**6152**(+130·전 병합 게이트 재실행)·ruff clean·워크트리 4기 직렬 병합(충돌 1건 해소)·
검수 4기(v3-safety×2 PASS·v3-quant×2 PASS·FAIL 0)·봇 신코드 재기동(전 기능 라이브). self-reviewed, no
cross-model(상시 — 흡수 게이트 = 실자본 점화 체크리스트·`--account-equity=0` 항목 신설).
**owner 결정 2건 처리(동세션 오후)**: F13-i=**B 활용**(質×타이밍 2축 후보평면 그릇·착수=cohort 표본
2~3주·04 plan 등재) · F7=**A 배선 완료(e887e10+22f142b)** — KrxBoardContextProvider(pykrx 지수
1001/2001+시장 flow·KIS 는 264봉 요건 미충족이라 mechanism 교체 승인)로 dormant builder 가동·
confidence 1/7 해소. 검수 v3-quant PASS with fix(MAJOR-1 pin tautology 즉시 수정·MINOR 2건 03 plan
귀속). pytest 6152→**6169**. **§11 잔여 = E(enrich 배선)·F11/F13-j(데이터 게이트)·F12 잔여(표본 게이트·
time_stop AB-0003)뿐 — owner 갈림길 0.**
**A축 편중 해소 1차(동세션 오후·owner 문답 "왜 S04만 진입")**: 근본원인 실측 = 후보 생산 편중(돌파
엔진 emit-band 비대칭: detected OR near 255건 vs 비돌파 완전확정만 6/433 — 엔진 수 16:5 는 표면).
재분류 기각(베이스 6종 = 돌파 기하·tail_reversion 선례)·V2 재활용분 없음(전량 기이식) 확정. 2트랙
조사(외부 문헌 4병렬 — QS 눌림 SPY 28y 승률 82% 규칙·Connors RSI2·KR 반전 우세 A/B 정합 / 내부
실측) → **A-1 구현(2d859aa)**: Connors 반전 대안 경로+QS 눌림 경로(detect_swings 재사용·피보 기각)+
52주고 근접존 0.88-0.97(G-H 파생 prior). 검수 v3-quant PASS(4축 기각·MINOR 3 — F1 박제 반영).
pytest 6169→**6186**. B축(archetype min-guarantee floor)은 설계 확정·착수 게이트 = 절단 발생 시
(현재 28<60 = inert 정직 — 04 plan 박제). 잔여 = SWING_BASE 신설 defer(C급)·태그 _DETECTED 승격
owner 판단·16:10 measurement 스캔이 신 경로 첫 실전.
**EOD 실전 사고→근본수정(b9124c5·동세션 저녁)**: 16:10 measurement 스캔이 **미세 RR round-to-0.0**
(신규 눌림 기하: 타깃 entry+10원·원거리 스톱 → rr 0.002→round→0.0→schema positive-finite 거부)로
파일 전체 write 사망 — A-1 이 첫 실전에서 1달 잠복 결함을 노출. rr<=0→honest None 가드(동함수
raw_stop 가드와 동일 계급)+정확 재현 회귀 테스트(TDD red→green)·derive_scenario=thin adapter 라 전
경로 커버. 수동 재실행 성공(17:00 KR_CLOSE 파일·rr==0.0 0건 실증). pytest 6187.
**신규 경로 첫 관측(정직)**: 오늘 EOD 30후보에서 A-1 태그(OVERSOLD_CONNORS/QS_PULLBACK) 발화 0·
SWING_PULLBACK_BUY 0 — bear 레짐 1표본이라 사문 단정 불가(내일 장전 전체 유니버스가 실측정).
연속 0이면 scout 계층 편향(눌림=저RVOL이 scout 에서 탈락?) 을 reject_tracker 로 조사. 16:20 digest
첫 실행 ✅(정각·정상 출력)·전이 푸시 = 오후 무진입이라 검증 이월(모니터 상시).
**저녁: US 착수 관문 통과(owner 재정의+최종 통합검수)**: ①owner 결정 = **모의투자 전면 배제·US 도
shadow-first**(R8 최대 게이트 해소·probe ①② 실거래 전환 시점 이월) + TOSS_API_KEY 주입 보고.
②API 매트릭스 조사 = **US 분봉 이력 TR 실존**(HHDFS76950200·120봉/콜·다일 소급 — US shadow 봉 축
단독 충족)·US 시세원 = KIS 해외 단독 판정·**토스 스코프 결함 S2**(시세-only 없음 — discord 주입 절대
금지·보조만). ③KR 최종 통합검수 2기(35커밋 상호작용/측정계보 fresh-context) = **양축 PASS·US 차단 0**
— 반영 3건(82625af): heat 틱내 grow(S2·비-tautology 실증)·entry post-round 가드·catalyst 유형 저널
동결(MAJOR — 4단 계보 단절 폐쇄). pytest **6188**·재기동 완료.
**다음**: ①US 자동매매 설계(us_flow — shadow-first 재정의판) 착수 ②내일 장전 A-1/S03d/S08 후보 발화
관측(연속 0 = scout 편향 조사)·cohort 첫 전략별 표본 ③time_stop 배선(AB-0003) ④KIS 해외 시세 지연
등급·토스 rate probe(미장 개장 시).
─────────────────────────────────────────
**[2026-07-06 월요일 장 게이트 4건 완료 + S03d 디텍터 개방 ✅ (첫 장중 세션·attended)]**
**재기동**: Mac 07:08 재부팅으로 봇 전체 다운(크래시 아님·boottime 실측) → restart_bot.sh shadow 재기동·
premarket/orb0906 catch-up 스캔 정상(후보 56 로드·observe 평가 가동). 봇 데몬 = launchd 미관리라 재부팅
자동복구 없음(수동 재기동 필요 — 재발 시 동일 절차).
**①auction probe ✅(268a1f5)**: 장중 실측 확정 — 동시호가 물량 = 09:00 첫봉 포함(J 계열 Σ분봉≈acml_vol
결손 0.25~-2.9%·첫봉 4~8x 스파이크 3종목) + `stck_cntg_hour`=봉 시작 라벨(같은 분 2회 조회 vol 증가 실증)
→ `KR_AUCTION_IN_FIRST_BAR=True` 실값화·S01 plan lock [x]. hazard 3건 research 박제(UN=NXT 프리마켓 혼입·
J 개장-이하 페이지네이션 전일봉 당일 오스탬프·미래 anchor placeholder). probe 스크립트 =
scripts/probe_kis_auction_firstbar.py. .gitignore first5m_volume 누락 보수.
**②첫 캘리브레이션 리포트 ✅**: run_calibration_report --days 7 첫 실행 — 창 내 12 trade(본 9·재라벨 3)·
전 전략 HOLD(insufficient_sample) = evidence-only 설계대로. F5 = 도구+첫 실행 완료(🔶) — **실폐합은
표본(n≥30) 후 첫 레지스트리 갱신 사이클**("완전 폐쇄" 표기는 과장이라 정정·owner 문답 2026-07-06).
**③divergence·cohort 표본 ✅관찰**: R1 카탈로그 첫 가동 실증 — 오늘 스캔 RECLAIM 5·CHASE 4·ORB 7 emit
(7/4 감사 'RECLAIM 0' 해소)·shadow 진입 2건 strategy_id 1급 각인 정상. divergence 0·전략 cohort 빈값 =
세션 초반/데이터 시차(자동 축적·내일 03:00 cohort부터 유의).
**④S03d 디텍터 신설 ✅(0372fa2·백로그 해소)**: 사문 전략(emit 생산자 0) 개방 — intraday_vote 자격 게이트
(above_vwap∧비리클레임[S02 귀속 보호]∧고가밴드밖[CHASE 정확 보수=새 매직넘버 0]∧VWAP 근접 dev≤2%[V2
anchored_vwap 승계 prior]) + registry emits + firewall 핀 3점 동커밋. 검수 v3-quant PASS(REFUTE 5축
[look-ahead·dead-open·CHASE byte-동등·배타 반례·style-flip 반례] 전부 기각·MINOR 2 즉시 반영 — 문서
드리프트 4곳 + support-None dead-arm 관찰 귀속). plan = S03_pullback/plan/02_s03d_detector.md. **정직
lock 잔여 = S08 1건**. pytest 6022→6026·ruff clean·order-path 무접촉. self-reviewed, no cross-model.
**⑤재부팅 자동 시동 ✅(233d247·owner 승인 방식 B·동세션)**: launchd `com.stockbot.v3.boot` —
RunAtLoad 1회→sleep 25→restart_bot.sh start. KeepAlive 없음(수동 --stop/--force 제어권 보존)·
AbandonProcessGroup=true(nohup 데몬 SIGKILL 침묵 실패 차단). bootstrap 발화로 멱등 경로 실증(기존
PID 무접촉·exit 0). 한계: 로그인 시 실행(미로그인 안 뜸)·크래시 복구 비범위(healthcheck 별도 트랙).
실재부팅 검증 = 다음 재부팅 launchd_boot.out. 구세대 데몬 plist 8종은 override disabled 확인(충돌 0).
**다음 우선순위**: ①10:00+ 스캔에서 S03d 첫 RETEST 후보/진입 확인(+support-None 카운트) ②내일 03:00
cohort 첫 전략별 표본 → 주간 캘리브레이션 폐회로 ③백로그(dead row 어휘 개정·intraday 태그 등록 검토·
zone 품질·S08 인프라 AB-0004·open_buys heat·L1~L3 owner 판단) ④다음 재부팅 시 launchd_boot.out 확인.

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
- 현 우선순위: `flow/system_flow_map.md §12` 로드맵 — ①R1 전략 채우기(S01~S08·F2 sleeve-aware primary·inert 훅 실값) ②R2 안전 거버너(F1 auto kill·heat cap·arm_breakeven=실자본 게이트) ③R3 결정핵 SSOT(이중엔진 해소) ④us_flow U0 probe.
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인 대기
- (없음)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **현 진행 = 뼈대 통합 12단계** → `PHASES.md` + [`flow/system_flow_map.md`](flow/system_flow_map.md)(SSOT). 봇 가동·실자본은 뼈대 완성 후.
> 과거 아키텍처 빌드 Phase 0–6(common→discord→trader→paper→dashboard→OSM→prod)=완료/이관 → `docs/phases_archive.md`.

---

## 3. 모듈 현황

> 전체 모듈 카탈로그 = [`docs/module_map.md`](docs/module_map.md) (ON-DEMAND — 모듈 작업 시 Read). 55KB 코드맵을 매 세션 always-load 비용에서 분리(WS1-6 3계층). 코드 구조 = `aibrain/PROFILE.yaml` source_roots.
> 신규 모듈 추가는 세션종료 의무(§5) → `docs/module_map.md`.

---

## 4. 완료 선언 조건

```bash
.venv/bin/pytest tests/ -q          # 전체 PASS 필수
.venv/bin/ruff check engine/ v3_discord/ v3_trader/ dashboard/ tests/ scripts/ # 오류 0 필수 (= make lint)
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
