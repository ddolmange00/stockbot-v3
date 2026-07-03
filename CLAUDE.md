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
> 현 트랙=**뼈대 통합**(`flow/00_OVERVIEW.md` SSOT — 이론-완벽 설계 먼저 → 갈아엎기 → 봇 가동 후 사후 튜닝, 목표=**수익 최대화**). 봇 가동·측정은 뼈대 완성 후. 엔진(`aibrain/engine/*`) 자율수정 금지.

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

**⛔ Codex 사용 중단 (대표님 지침 2026-06-28 — 비용·"없는 셈 쳐"·[[feedback-no-codex-20260628]])**: `mcp__codex__codex`·`mcp__codex__codex-reply`·`/codex-*`·`/gpt-structure` **호출 금지**(메인·서브 공통). 과거(2026-06-02) "Codex 적대검수 없이 완료 금지"·"모델-독립 교차 의무" 게이트는 **폐기·무효**. **검수 표준 = 자체 스택 단독**: `/deep-review` 하니스(다관점 find→refute) + 자체 narrow-verifier(blind·좁은 TRUE/FALSE) + 규율 체크리스트 + pytest/ruff/import-smoke + 직접 grep/Read 대조(원칙 A/E). **정직 표기 의무**: 자체 Claude 스택은 *맥락-독립*이되 *모델-독립 아님*(맹점 공유) → verdict에 `self-reviewed, no cross-model` + 잔여위험 명시("완전검증/통과" 위장 금지). order-path·risk·kill_switch는 강도 최상(deep-review order-path 렌즈 다보트). 무료 외부 LLM도 폐기(코드 외부송출 hard-block·저능력); ollama narrow(`/indie-review`)는 응답 시 *보조 신호*만(권위 아님). 자료조사=`agent-reach`·ollama 웹검색·`/deep-research`. 탐색·검색·병렬 기계작업=Claude 서브에이전트(Explore/general-purpose·무쿼터), 구현=메인 Claude. 상세 → `.claude/rules/workflow.md`·`.claude/rules/internal_review.md`(⚠️ 두 파일의 "Codex 의무/교차" 서술은 이 지침으로 **무효** — 자체 스택만 적용).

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

현재: **[2026-07-03 전략 아키텍처 재정립 R-트랙 /loop — R0~R4 ✅ · R5 마감 중]**
대표님 지시: "전략이 애매하다(발주와 연관? 전략 내 발주? 전략 제거?) — 기존 설계 비판 수용, 뼈대+간단한
살 설계로 phase.md 갱신". 3병렬 탐색(flow 전수·전략 코드 관통·기존 설계 인벤토리)+메인 직접 대조로 실측:
StrategySpec=반쪽 선언(실소비 3필드·5/8 전략 기본값)·진짜 차별화는 playbook 분산테이블 3개(watcher
`_PLAYBOOK_SPEC`·activation_policy·thesis `_SCENARIO_GEOMETRY` 미러)·측정축(setup_archetype)≠정책축
(strategy_id)·scenario_* 트레이더 소비 0(이중계산)·live는 strategy_id=None 진입 허용(shadow와 비대칭)·
S00/S0D=capability인데 전략 슬롯 점유·미러 사유 주석은 engine/ 통합 이전 유물(지금 단일소스 합법).
**핵심 결정**: 전략 제거도, 전략 내 발주도 기각 — **L1 전략(선언+순수 결정함수)/L2 포트폴리오(전략-불문
하드블록)/L3 실행(단일 발주 경로)** 3계층 + 불변식 5(전략은 주문 모름·실행은 전략 모름·리스크 한도는
전략 위·키=strategy_id 단일·기하 계산 한 곳). **R0(문서 정지)→R1(정체성 통일=저널 1급화+live None거부
미러)→R2(분산테이블 흡수)→R3(TradePlan 단일화=D3 사다리 이 계약 위)→R4(실행 얇게)→R5(flow 재편)**.
산출: `PHASES.md` R-트랙 절 + `docs/phases_detail.md` §R 상세계약(진단 7건 file:line·기각사유·게이트) +
구 Codex 의무 절 무효 정정. 코드 무접촉·설계만. self-reviewed, no cross-model.
**R0 ✅(5분 /loop 1회차)**: 13 OVERVIEW에 L1 계약 배너+S00/S0D capability 재분류(§2/2b 분리)·stale 배너
4곳(08 entry_matrix·09 wiring·MULTI_SLEEVE §7·skeleton 구조스톱 절 — 추월 사실+R-트랙 pointer)·
05_boundary_manifest 빈폴더 삭제(참조 0 확인)·11/12 실SSOT 포인터 README. 전부 문서.
**R1 ✅(Fable 스펙 `flow/13/plan/01_r1_identity.md` → opus 구현 → fable v3-safety 검수)**: EntrySnapshot.
strategy_id 1급 필드(from_dict 구레코드→None 하위호환)·live+shadow sink 양쪽 스탬프·cohort key_fn
파라미터화+strategy_cohorts 섹션·**live order_loop 제출 직전 strategy_id=None 거부 게이트 1블록**(shadow
f6d94cc 동형 미러 — 7/03 좀비 사고 패턴의 live 잔존 해소·유일한 행동 변경). 검수 PROVISIONAL-PASS
(S0~S2 0·불변식 7/7 TRUE)·S3 4건 중 2건 즉시 반영(PULLBACK+None 테스트·key_fn×by_grade ValueError),
S3-1(shadow arm-시점 게이트)=R2 스펙 이월·S3-4(구버전 in-flight LIMIT)=**라이브 점화 체크리스트 등재**
(01_r1_identity.md §검수 결과). pytest 4744→4755(+11)·ruff clean. self-reviewed, no cross-model.
**R2 ✅(opus 구현 → fable v3-safety 검수)**: 분산 테이블 3개(watcher `_PLAYBOOK_SPEC`·thesis
`_SCENARIO_GEOMETRY`·activation `by_playbook`)를 StrategySpec 레지스트리 파생(derive_*) 단일 소스로
흡수 — 신규 전략 추가=레지스트리 1곳. StrategySpec.trigger_chain/activation_required 신설·미러+
드리프트가드 은퇴·shadow ARM-시점 None거부 게이트(R1 S3-1 이월분). 검수 PROVISIONAL-PASS: **값 동등
기계증명**(HEAD 리터럴 AST 추출 vs 파생 — 3테이블 value-equal TRUE·삽입순서 상이하나 순회 소비자 0
실증)·boot fail-loud·사이클 부재·order_loop diff 0. S3 2건 즉시 반영(①EQUAL 테스트 tautology화 →
동결 리터럴 pin으로 정직화 ②레지스트리 전량 커버 import-assert=전략 삭제 침묵 무트리거 차단).
pytest 4759 passed·2 skipped·ruff clean. self-reviewed, no cross-model.
**R3-S1 ✅(opus)**: `engine/strategy/trade_plan.py` 신설(TradePlan+build_trade_plan 순수함수) —
thesis_classifier 기하 4함수·3상수 이동·thin adapter 축소(-111줄)·스캐너 scenario_* byte-identical
36케이스 EQUAL+기존 하드핀 테스트 무수정 green 기계증명·D0 스톱 우선은 트레이더 경로 파라미터로 분리
(prefer_stop_source·스캐너 값 무변경). pytest 4759→4800(+41)·ruff clean.
**R3-S2+S3 ✅**: D3 사다리+2차 앞당김 shadow 가동(눌림 2-leg 60/40·plan_stop=zone_lo−0.4ATR·
build_ladder_plan→build_tranche_plan 위임·D7 왕복·분기표 8/8·property 3종[1R·내림차순·비증가]).
검수 v3-safety(fable) **FAIL 적발**→수정 4건→**수정분 한정 재검 PASS**: ①만석 게이트 부재(S1·실행
재현=캡1에 포지션2) ②PLAN_INVALIDATED가 체결 선점=gap-through 손실 trade 삭제 낙관편향(S2·스펙
자체 결함 → fill-through 정정+IMPL_SPEC note) ③plan 심볼 force-poll 누락 ④docstring. **deep-review
풀하니스는 ~140 에이전트 폭주로 대표님 지적→중단**([[feedback-deep-review-scale-20260703]] 신설:
v3-safety 선행→수정분 좁은 재검이 기본). 잔여 R3-f1(plans↔manage 배선 순서·bounded leg2 과소)=R4로.
pytest 4800→4864(+64)·ruff clean. self-reviewed, no cross-model.
**R4-a ✅(opus 구현+메인 S2 수정 → 원 검수자 diff 한정 3라운드)**: ①eod_flatten_enabled L1 위임
(order_loop 접촉 2점·byte-identical=EOD 26테스트 무수정) ②R4-orphan evict 이벤트화(EVICTED_NO_
STRATEGY·alpha-excluded·이전 run trade_id 페어링 — 검수 S2 적발[복원 도중 _force_full_exit → accrue
가 equity 복원 대입에 덮임·부분 book persist crash 창] → 수집-후처리 이연 수정·재현 실증 gate
-18,269=5000+(-23,269) ✓) ③R3-f1 plans-before-manage 재배선(gap-through leg2 저널 배선 테스트).
R4-b 스펙 확정(researcher 실측 5건: live MTM vs shadow realized-only·시가평가 vs cost-basis·실계좌
vs 고정명목·anticipatory transient/durable·low_liquidity shadow 부재 → b-1 mark-to-market 회계 정합
+b-2 low_liquidity 미러+b-3 문서화·점화 체크리스트). **R4-b ✅(opus+메인 보완 → 검수 PASS)**:
`_unrealized_mark_krw`(PRICED만) → daily-loss/DD/gross/eq_now 시가평가(live `_compute_mtm`·
`compute_gross_exposure` 미러·수치 검산 -20,000 ✓) + 검수 ④ peak-lag 해소(peak도 MTM HWM=live
durable peak 미러) + low_liquidity 진입 3경로 거부. pytest 4876·ruff clean. self-reviewed, no
cross-model. **다음 = R5 마감 커밋(00_OVERVIEW 3계층 지도·검수단 현행화·규약 — 편집 완료).**

**[2026-07-03 0순위 shadow 좀비 만석 해소 ✅ — 데이터 수집 재개 (브리핑+검수 세션)]**
대표님 브리핑 지시(전략 적용 설계 기반 시스템 전면 브리핑+문제점 발굴) → 다관점 적대검수(31에이전트·
19 findings S2:9 S3:10·order-path S0/S1 **0**) + 런타임 실측으로 **최우선 결함=운영 정체** 적발: shadow book
이 6/30 진입 strategy_id=None 포지션 5개로 MAX_POSITIONS(5) 만석 → would_trigger 93회/일 전부 hard-block →
나흘째 trade_events 0(prior-first 데이터 수집 정지). 근본원인=strategy_id=None 은 eod_flatten·anticipatory·
전략 manage 어느 청산정책도 못받아 좀비화(스톱 미도달 시 무한보유)+`_restore` 가 재시작마다 무조건 복원.
**수정(`f6d94cc`·shadow 전용·order_loop/risk/kill 무접촉)**: `_open` resolve_strategy None→진입거부(부작용
이전=오염0)·`_restore` strategy_id=None→evict. 불변식=shadow book은 관리가능(strategy_id 있는) 포지션만
보유(진입·복원 양쪽 강제). 검수 v3-safety **PROVISIONAL-PASS(S0/S1/S2 0·불변식1-6 TRUE·self-narrow 교차
일치)**·S3 2건(①shadow-live divergence=live order_loop 은 strategy-less 진입 허용·실전도달불가[writer/schema/
registry 게이팅]·**라이브 점화 前 order_loop 미러 검토 항목** ②evict 주석 정확화 반영). 신규 4테스트·pytest
4740→4744·lint clean. **재시작 실증**: 5좀비 evict 로그·신규 007610 진입·`trade_events-2026-07-03.jsonl` 생성
(수집 재개). self-reviewed, no cross-model. **다음 우선순위(브리핑 §6)**: ①shadow-live 충실도 비대칭 5건
(daily-loss realized-only·nominal equity·gross cost-basis·anticipatory streak 비영속·low_liquidity 미러 안함)
②counterfactual EV 판정기 구현(D1 ANTICIPATORY vs STOP_HIT net-R 비교=설계의 유일판정자인데 코드 부재)
③order-path 잠복(eod_flatten_due 상한 부재·structure_lo≥entry 시 anticipatory unguarded) ④D3 사다리.

**[2026-07-03 D0·Q2·D1 구현+검수 완료 (Opus 구현 세션) — 다음 D3 사다리+앞당김]**
대표님 지시: 설계(Fable)→구현(Opus) 분리. 구현 스펙 = `flow/13_strategies/01_IMPL_SPEC.md`(D0/Q2/D1/D3/Q3).
**D0 구조 스톱 훅 ✅**(`8f030e1`+`641e39e`): 손절=orb_low(레인지 하단)-버퍼 → 하드코딩 ATR 단독 탈피
(대표님 [[feedback-dynamic-entry-exit-20260703]]). StrategySpec.stop_source·size_long(structure_stop)·
order/observe/shadow parity·stop_basis 측정축. 검수 v3-safety PROVISIONAL-PASS+narrow TRUE→FINDING-1
(ATR floor가 buffer와 잉여)**근본 제거**(원칙D). **Q2 단타 EOD 15:19 청산+S03분리 ✅**(`0a435f1`shadow·
`96acdd9`live·`5359e65`검수반영): 단타(S01/S02/S03d/S05)=장마감 연속체결 前 강제청산·스윙/이벤트=오버
나이트. S03→S03d(단타)/S03s(스윙) 분리. engine/position/eod_flatten.py(순수)·ShadowBook.consider_eod·
order_tick PROTECT EOD 블록·기존 SESSION_FORCED_FLAT 재사용. 검수 v3-safety **PASS(S0/S1/S2 없음·8계약)**
→S3 2건 수정(per-symbol 격리·spread-aware slippage)·2건 점화게이트 defer. **S01-Q0/Q1 ✅**(`798839f`
ORB 트리거 dead 결함 수정·`05ec409` 09:06 슬롯). pytest 4653→4716(+63)·전 커밋 green·lint clean.
**다음 = D3(1차/2차 지지 사다리 shadow 배선 + 2차 앞당김: "1차/2차 진입 가능성 열고... 2차 지지선
닿기 前 충분하면 앞당김" — 신규 진입경로·1R/내림차순/비증가 불변식 property 테스트→deep-review) →
Q3(측정·persist).** 검수=self-reviewed, no cross-model. pytest 4740·전 커밋 green.
**D1 선제 손절 ✅**(`63c0825`shadow+순수·`76eba98`live·`c4fdd37`검수S1반영): 구조(지지=orb_low
진입동결)를 확정 이탈(연속3폴+거래량rvol≥1.5)하면 실제 스톱(구조-버퍼) 前 선제청산 — 대표님 "무조건
닿을 하락이면 미리 손절". 순수 anticipatory_exit.py(2 core gate·Fable 3게이트→2게이트 축약: 깨끗한
일방붕괴 blind spot 제거). ExitReason.ANTICIPATORY_STOP(alpha_eligible·cohort net-R vs stop_hit 비교로
EV 판정). Position.structure_lo 진입경로 관통·shadow ShadowPosition state D7영속·live ledger transient.
검수 v3-safety **PROVISIONAL(주문안전 clean·double-sell 없음 narrow TRUE)** → **S1 근본수정**: 라이브
강제청산 reason 문자열이 sink governor 매핑 부재로 UNKNOWN(alpha-excluded) fallthrough → typed 매핑
(_FORCED_EXIT_GOVERNOR){anticipatory_stop·session_forced_flat}. **Q2 EOD live 동일 잠복결함도 함께 수정.**
**S01-Q0 ✅(`798839f`)**: ORB 이중 dead 결함 수정 — orb 레벨·INTRADAY_ORB playbook 생산자 0(구
measure-first 연기) → intraday_vote 가 **5분 레인지**(트리거 SSOT)를 레벨+진입권한으로 emit·15분은
측정 레벨 병행·**자격 게이트**(마지막가 ∈ [하단, 상단x1.035] — PLAYBOOK_ORDER 1순위 hijack 차단)·
registry ENTRY_SETUP+firewall 핀 동커밋·잠재 결함 가산 수정(derive_scenario 음수 stop crash→honest
None). **S01-Q1 ✅(`05ec409`)**: 09:06 ORB 스캔 슬롯(orb0906|0906|1000 — 09:05 레인지 확정 직후 후보
생성·기존 10:00 첫 스캔은 황금 구간 전체 누락 구조였음·스케줄러 재시작 시 반영). pytest 4690·lint
clean. **다음 = S0D-D0(전략별 구조 스톱 훅: stop_source·버퍼 0.4ATR·ATR floor — S01 stop 이 첫 소비자)
→ S01-Q2(EOD 15:19+S03 분리) → D1(선제 손절 3중게이트) → D3(TranchePlan shadow 사다리+앞당김).**

**[2026-07-03 S01(ORB)+S0D(동적 진입·청산) research·plan 확정 — 구현 착수 단계]**
**S01 plan ✅**(`flow/13/S01_orb/plan/` — 결정: 5m 레인지 primary[Zarattini+KAIS2022 KR 1차 수렴]·
🚨orb_high producer 부재 결함 발견[ORB 트리거 dead — Q0 수정]·EOD 15:19 하드컷[KR 마감 실증]·
09:06 스캔 슬롯 신설·S03 단타/스윙 분리). **S0D 신설+plan ✅**(대표님 지시 [[feedback-dynamic-entry-exit-
20260703]]: 구조 기반 손절 계획·1차/2차 사다리·선제 손절·2차 앞당김 — research 2축: 하이브리드
스톱[구조−0.4ATR 버퍼+ATR floor·Bulkowski +11%]·선제손절 3중게이트[종가확정·거래량·방어실패 —
반대증거 실존→비교 counterfactual cohort 필수]·앞당김 불변식 충돌 해소안[1차가 미만∧계획가 초과·
qty 재계산=1R 고정]·TranchePlan substrate 소비0 확인→shadow 우선 배선). **구현 순서 = S01-Q0/Q1 →
S0D-D0(구조스톱 훅) → S01-Q2(EOD) → D1(선제손절) → D3(사다리)**. 모델 라우팅 정책 신설
([[feedback-model-routing-20260703]]·aibrain DISPATCH SSOT — 크립토 공통). **다음 = S01-Q0 구현.**

**[2026-07-03 S00 완료 🟢 — StrategySpec 1급화 + graded conviction 사이징 P0~P5 전 완결 (/loop 자율·cron)]**
flow/13 S00 구현 완료(`result.md` 박제): **P0** 왜곡 제거(shadow 리스크게이트·MTF/sector 상수·disclosure 생산)
→ **P1** StrategySpec(S01~S08 레지스트리·enabled=true 기본·STRATEGY_DISABLED 격리=진입만·strategy_id 관통)
→ **P2** graded conviction(4축 결정론→A/B/C·base 0.5%x{1.5/1.0/0.5}·**rr_ratio 상시 반토막 버그 구조 해소**·
order/shadow 단일 순수함수 parity·grade_cohorts 측정축) → **P3** 컨텍스트 체인(vol-targeting 12% x 레짐x전략
0.6/0.8·clamp[0.25,2.0]=실효 리스크 [0.125,1.0]% 산술 검증) → **P4** 전략별 ManageParams resolve 훅 →
**P5** 검수(v3-safety-reviewer PASS·6건 수정[strategy_id 라이브 영속 왕복 등]·deep-review 66agent 6렌즈
r1 전부 could-not-break·refute 단계 세션한도 유실→메인 직접 대조 대체[정직 표기]·narrow x2 TRUE·r1 채택 4 수정).
커밋 체인 dd563ee→f1f947e→5d1f673→5448a8d→2a4bb83→07f63a5→3900896→650b6a6. **pytest 4653→4687(+34)·lint clean·
전 커밋 green.** env 노브 15종 전부 문헌 prior(출처)·shadow cohort 조정 체크포인트 등록(등급 net-R 단조성 A>B>C).
검수=self-reviewed, no cross-model(잔여: deep-review refute 미실행 명기). **다음 = shadow 가동으로 S00 조정 데이터
수집 + S01(ORB·research 절반 완료) 착수.**

**[2026-07-02 알파-살 S00 자료조사 완료 — flow/13_strategies 전략 레이어 신설 (대표님 착수 확정·기록 계약)]**
대표님 지시: 전략별 research→plan→result 3단이 flow 한 폴더 정독으로 보이게. **flow/13_strategies/ 신설**:
00_OVERVIEW(전략 카탈로그 S00~S08·StrategySpec 계약·enabled=true 기본) + S00_common/research/ 4축 적재.
**S00 자료조사 4축 ✅**(병렬 researcher·출처 인용·1차/2차 구분): ①크립토 자매봇(/Users/ljm/CRYPTO_PROJECT
실코드 — 등급=사이즈 tier·scout floor 1/8-Kelly·net-R cell Kelly 위생·2-Stage 규율, 수치는 KR 재도출)
②사이징 문헌(MTZ Kelly 원문·Qullamaggie 1차 — 이산 3등급+REJECT·A=1.5×/B=1.0×/C=0.5× base 0.5%·
Kelly=¼ ceiling만·±30% 갭 명목 캡 ≤10%·VI 슬리피지) ③진입 기하(SSRN 4729284 원문 — 현 상수 3%/1.5%/1%
유지 판정·**ORB 15분→5분 1차 반박=수정 검토 1순위**·갭=ATR 배수·KOSPI200 daytime reversal KR 1차)
④레짐 컨텍스트(vol-targeting 학술 최강=1순위 배선·BEAR 돌파 ×0.5~0.7 소프트 감쇠·주도섹터 ×1.1~1.3·
테마 클러스터 사이징 체감·수급=스윙만). plan 결정 대기: C급 scout-floor vs REJECT 상충·ORB 5분 병행
방식·등급 입력 셋. **S00 plan ✅**(`flow/13_strategies/S00_common/plan/01_s00_plan.md` — 결정 3건 확정:
C급=scout floor 0.5×·ORB 5분=S01 이관·등급 입력 5축[confluence/rvol밴드/trend/확장도/레짐정합, 전부 실존
신호 grep 확인] 결정론 점수→A/B/C. 페이즈: P0 왜곡제거[shadow 리스크게이트+MTF/sector 상수+risk_flags]→
P1 StrategySpec overlay[enabled=true 기본·Position strategy_id]→P2 등급 사이징[base 0.5%·A/B/C=1.5/1.0/
0.5×·rr_ratio 반토막 버그 구조 해소·shadow parity 단일소스]→P3 vol-target 12%+레짐 소프트 곱셈 체인
clamp[0.25,2.0]→P4 관리 차등 훅→P5 deep-review order-path 최상+result.md. env 노브 7종 전부 prior).
**P0 구현 ✅(2026-07-02)**: P0-1 shadow 진입 리스크게이트(ShadowBook에 daily-loss/DD/gross 미러·
D2 net 실현손익 book 회계+일자 리셋+D7 영속·ARM에도 적용·legacy inert·신규 15테스트) · P0-2 상수 편향
제거(RiskContext mtf/sector `None`=honest-absent·MTF +20 상시 발화 해소·_NEUTRAL_SECTOR_SCORE 삭제) ·
P0-3 disclosure_block 생산 배선(DART block 등급→risk_flags·RiskEngine DISCLOSURE_RISK hard block·
shadow 미러). pytest 4673 passed·ruff clean·에이전트 산출 실코드 대조 완료. **다음 = P1 StrategySpec**.
검수=self-reviewed, no cross-model.

**[2026-07-02 시스템 전면감사(5축 병렬) + measure-first 정책 전면 폐기 집행 (대표님 지시·완료 `a17f9f8`)]**
**①전면감사**: 5 병렬 감사(진입경로·전략구조·스캐너점수·하드코딩·측정폐회로) — 핵심 적출: 검증된 선별 알파=scout v0
1개뿐(36 specialist 랭킹 기여 0)·라이브 진입 전부 rr_ratio=None→상시 ENTER_SMALL 반토막+MTF 패널티 하드코딩 상시
발화(ENTER_NOW 도달 불가)·진입=REST 폴링+스캔 고정 레벨+±3.5% chase band "존 진입"·전략 차별화=진입 앞단만(스톱/TP/
사이징 단일 글로벌·Position에 playbook 필드 없음)·shadow 진입에 daily-loss/DD/gross 게이트 미배선·risk_flags 생산 0
계약거짓·Ollama advisor=코드 부재(문서만)·tier dict 3종 env 미노출·cost model placeholder. 결론=갈아엎기 아님,
"전략 1급화(StrategySpec)+정밀도 배선+알파-살" 3단 권고. **②measure-first 폐기 집행(대표님 "흔적도 남기지 말고"·
[[feedback-kill-measure-first-20260702]])**: 새 SOP=**prior-first**(자료조사→이론값 prior 채움→shadow 매매로 조정)·
전략 enabled=true 기본(false=부진 격리·수리용만)·실자본 게이트만 잔존. 집행: 원칙 G 재정의(principles.md)·
weights_applied/note 필드 삭제(cohort_report+테스트)·EngineSpec.measured 필드+unmeasured 강제 테스트 삭제·
정책 테스트 2파일 개명(test_entry_authority_firewall/test_measurement_substrate_present — 가드 로직 보존)·
코드 주석/docstring 74+26파일 스윕(AST-modulo-docstrings 항등 기계증명)·flow 12+docs 10 문서 규범 재정의·
phases_detail RG-G/P7 게이트 해금·PHASES/메모리 갱신. 잔여 measure-first=py 0건·md는 "옛 정책" meta-참조/완료
로그 역사만. 검증: **pytest 4653 passed**(−1=정책 테스트 삭제 정합)·ruff clean. 검수=self-reviewed, no cross-model.
**다음=알파-살 A graded conviction 딥리서치(prior-first 이론값 채우기와 통합) — 감사 5보고서가 사실 기반.**

**[2026-07-02 AI-OS 정리 루프 STEP 2~5 — 컨텍스트 다이어트→삭제 배치→drift 가드→docs 정리 (대표님 /loop 5분·owner 승인·완료)]**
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
docs/rules_archive_codex.md 이관·memory 고아 43건→archive/ 이동). **owner manifest 재bless 완료 →
커밋 마감 `930a4ef`(STEP2)·`00828d0`(STEP3~5)·post-commit 재검증 pytest 4654 passed·manifest/validate/sync 전부 OK.
⇒ 루프 완료.** 검수=self-reviewed, no cross-model. **다음=알파-살 A graded conviction 딥리서치(대표님 확정 시).**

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
- 현 우선순위: ①**알파-살 A graded conviction 딥리서치 + prior-first 이론값 채우기**(memory project-kr-alpha-flesh-track-20260630·2026-07-02 감사 5보고서=사실 기반) → ②감사 S1 즉시수정(rr_ratio 반토막·MTF 하드코딩·shadow 리스크게이트·risk_flags 계약).
- 각 작업 = 자료조사→구현계획→구현→검수(자체 스택 단독·`self-reviewed, no cross-model`·⛔Codex)→보완→재검수. prior-first: 이론값으로 채워 shadow 가동·조정([[feedback-kill-measure-first-20260702]]). 실자본만 shadow 성과 후.

## 승인 대기
- (없음)
<!-- AIBRAIN-CURSOR:END -->

---

## 2. Phase 로드맵

> **현 진행 = 뼈대 통합 12단계** → `PHASES.md` + [`flow/00_OVERVIEW.md`](flow/00_OVERVIEW.md)(SSOT). 봇 가동·실자본은 뼈대 완성 후.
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
