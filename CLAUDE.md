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

현재: **[2026-07-12 (attended) — ★U1 완료: 미장 커널 3종 + us_trade 골격 (owner "us_flow에 엔진별 계획·조사·완료설명 만들며 진행")]**
**us_flow 문서 체계 확립**: flow_V2 동형 계층 사전 — 계층 폴더당 research(자료조사)→plan(구현계약)→
README(완료설명) 3종·슬라이스 착수 시 생성(us_flow/README.md 규약·shared/ 첫 완주). **자료조사 2트랙
병렬**: 외부(1차출처 — SEC fee $20.60/1M=0.00206% 매도/2026-04-04·TAF $0.000195/주 cap $9.79 매도/
2026-01-01·틱 Rule 612 2단만[$0.005 개정=2027-11 재연장·미구현 판정]·KIS 미국 0.25%·2026 단축장=11/27·
12/24 2일뿐[7/3=전일 휴장]) + 내부(researcher — 재사용 확정: MARKET_TIMEZONES US·market_trading_date·
Market enum·TradingDayCalendar Protocol / 신설 판정: 세션·틱·비용 전부 별도 모듈·paths 무접촉[us_trade
루트 파라미터화]·경계 가드 사각). **U1 ✅구현**: us_session(ET 앵커·DST zoneinfo·단축장 13:00·완료판정
look-ahead 차단)·us_tick(Decimal 정확 산술 — FP 미끄러짐 0 probe)·UsCostModel(round_trip price 환산·
TAF cap·분할매도 비선형 정직)·us_trade 8계층 골격+paths·test_us_layer_boundary(KR 코어+kr_tick/
cost_model import 기계 차단·from-parent AST 홀 폐쇄=KR 가드보다 강함)·pyproject/Makefile/CLAUDE §4
현행화(stale 5종 제거+us_trade). **검수**: quant-reviewer **MERGE-OK**(S0~S2 0·수치 전량 1차출처 일치
실증·KR 커널 diff 0 실증·적대 FP probe 전 통과). latent 4건 = us_flow/plan.md §3-b 귀속(CostModel
Protocol=U4·early_close 소스=U2 선결·경매 phase=U5·KR 가드 홀=flow_V2/BACKLOG). duck-호환 오버클레임
문구 3곳 정직화. verdict = `self-reviewed, no cross-model`(커널-측·Grok 비예약). 신규 테스트 91.
검증: **전체 pytest 10,132 수집·실패 0·skip 2·exit 0·ruff clean**. ⚠️ .claude/agents 변경 3건
(strategy-reviewer 신설 등) = 이 세션 작업 아님·커밋 제외(owner 확인 대상).
**다음**: ①U2(데이터/캘린더 — KIS 해외 read-only TR·NYSE 휴장/단축장 provider[early_close 소스 설계
선결 §3-b②]·us_flow/observe 문서 사이클) ②(평일) 봇 재가동 — 배치2 발화율·주입 랭킹 diff 실관측
③owner 액션: Alpaca 가입(probe ④).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — 구 flow/ 삭제 + us_flow 미장 구축 킥오프 (owner "flow 지우고 us_flow 구축 시작")]**
①**flow/ 삭제(151aedf)**: 뼈대 캠페인 과정 일지 14폴더+system_flow_map 삭제(632K·git 이력 보존 — 열린
항목은 flow_V2/BACKLOG 승계 기확인). 거버넌스 포인터 5곳 현행화(PHASES 박제 선언·CLAUDE 부트스트랩 =
"알파 확장+us_flow 구축"·workflow 계획 SSOT = flow_V2/BACKLOG+us_flow/plan·principles §G 인용·STATUS
다음시드). 코드 docstring "flow/10" 류 = 이력 인용 보존(실행성 0). validate_state ✅.
②**us_flow 킥오프**: 기존 자산 정독(plan 2026-07-05 구판·research 397줄) + **커널 실사(researcher·
file:line)** → plan.md 신 세계관 전면 재기준. 핵심 발견: **구 착수 게이트(R5/R6) 사실상 충족** —
BrokerOrderClient Protocol 실재·transport tr_id 파라미터·candidate MARKETS US 기지원·risk_sizer FX
참조율 기존재 → 재사용 그대로(사다리/사이저/결정핵 순수 수학·측정 스택·auth/transport). 신설 최소 =
세션(ET·DST)·tick($ 서브페니)·UsCostModel 3종 + US order 어댑터(U5). **재기준 2건**: 구 us_engine/
us_shared → `us_trade/`+`data/us/`(권장 확정 제안)·US_KIS_* 전제 폐기(KIS 해외 = 동일 appkey/계좌 →
KIS_*+TraderEnvGuard 재사용·프로세스 분리로 정합). U0 probe = 비차단(③해소·①②실거래 시점 이월·④=owner
Alpaca 가입 수동). **U1(커널 확장 3종+us_trade 골격) = 게이트 없음·착수 가능** — 다음 세션 첫 단위.
**다음**: ①U1 구현(fresh 세션 — us_session·us_tick·us_cost_model·paths US 루트·us_trade 골격+경계 테스트)
②(평일) 봇 재가동 — 배치2 발화율·주입 랭킹 diff 실관측 ③owner 액션: Alpaca 가입(probe ④).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — 랭킹 "전부 주입": 묵힌 enrich 신호 → raw_factors 채널 스윙 質 배선 (owner 승인)]**
owner "전부 주입 시작하자" 이행. **핵심 교정(researcher 지형 조사)**: family_scores 는 랭킹 dead
channel(owner D1) — 실 주입 채널 = raw_factors → SWING_FAMILIES. **주입 3축**: ①momentum family 확장 —
residual/dynamic momentum rating(1-99·signal 에 있으나 버려지던 연속값)을 rs_rating 동형 **무조건 raw
emit**(중립도 votes=[]+raw = selection-conditioned 편향 방지) + momentum_affine BYPASS 소비 ②sector_rs_
pctile = (n-rank)/(n-1)x100 무조건 emit(섹터 universe percentile·pass-through 재rank 금지) ③**flow
family 신설**(구 accumulation defer #5 를 owner 승인으로 해제) — 수급 태그 6종 binary ordinal(supply
streak/accel·short surge0/cover1·credit·broker·foreign_member distrib0/accum1 — value_quality coarse-
binary 패턴 동형·부재=absent 무벌점·연속값 스케일링은 shadow 후속). **검수**: quant-reviewer **MERGE-OK·
apply now**(S0~S2 0 — §G 비위반[owner 승인 prior-first]·look-ahead 무신규·SHORT surge/cover 구조적
배타 실증[threshold disjoint]·sector 이원화 아님[한 소스 두 표현]·rating 1 클램프로 absent 경계 정직).
latent 2건(momentum 3-rating 고상관 삼중가중·단방향 flow 태그 비변별 가능) → BACKLOG "랭킹 주입 잔여"
등재(shadow 상관 실측·flow_cohort edge 검증 귀속). verdict = `self-reviewed, no cross-model`(scanner-측).
테스트: vote 계약 갱신(중립 emit) + e2e 5종(flow lift·양방향 분리·무벌점·momentum blend·sector
passthrough). 검증: 전체 pytest exit 0·ruff clean(커밋 시 인용). **다음**: (평일) 봇 재가동 — 배치2
검색식 발화율 + 주입 후 랭킹 순위 diff 실관측·flow/momentum family 실효 shadow 계측.
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — 전략 확장 배치2: 검색식 5종 + 진입전략 S10 Wyckoff Spring (owner "스캔·진입 전략 더 만들자")]**
조사 2트랙 병렬(내부 커버리지 갭 지도 researcher + aibrain/02_external_ideas 아이디어 수확 34장) → 등급화
→ 구현. **배치2-a(커밋 b1f26f0) 검색식 5종**: 태그 emit·per-tag 측정까지 배선돼 있는데 SELECT 만 부재하던
갭 — SUPPLY_LEADER(외인/기관 streak∧리더/가속)·SHORT_SQUEEZE_SETUP(숏커버 연료∧점화)·EARNINGS_SURPRISE_
DRIFT(SUE∧방향확인 = PEAD)·52W_HIGH_LEADER(신고가∧RS∧천장clear)·SECTOR_ROTATION_LEADER(섹터주도∧종목RS).
전부 순수 태그-조합(producer 0·env 0·랭커 무접촉)·trade-inert·matrix 시드 5행. **배치2-b S10 Wyckoff
Spring(진입전략 11번째)**: wyckoff_spring.py 디텍터(레인지 지지 고거래량[1.5x] 거짓 이탈 → 2봉 내 종가
복귀 = spring·저거래[0.7x] Test 확인 — traders_classic.md 수치 prior·전부 params 노출) → adapter/runner/
engine_registry(58) → catalog S10 행(grant=WYCKOFF_SPRING_DETECTED·PLAYBOOK_ORDER 11 파생 확장) →
spec(PULLBACK·oversold_reversion·S09 manage 승계·stop=support_zone_lo)·labels(REVERSAL_CONFIRM_WAIT).
watcher = S09 byte-동형 경로 실행(파생 자동). pin 계약 갱신 6종(HEAD order·firewall 2·frozen 4).
**검수**: quant-reviewer **MERGE-OK**(S0~S2 0·look-ahead/측정무결/grant 5자 정합/경계/prior 전부 PASS —
Python 실행 실증). latent 4건 = 전부 S3 → BACKLOG "배치2 잔여" 등재(support 병합 분포 관측·shadow 보정)
+ 권고 look-ahead pin 테스트 즉시 추가. verdict = `self-reviewed, no cross-model`(scanner-측 = Grok
비예약 대상). 신규 테스트: screener 14 + wyckoff 12. 검증: 전체 pytest exit 0·ruff clean(커밋 시 인용).
카탈로그 현황 = 검색식 15·엔진 58·playbook 11(README 사전 동기). **다음**: (평일) 봇 재가동·배치2 발화율
실관측 + C급 보류(분봉 계열 = B2 probe 게이트·TD Sequential/일목/다이버전스 = 다음 배치·Douglas 표본격리
= prior-first 충돌·owner 게이트).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — ①② 커밋 + C4a 3rd tranche 배선 완료 (owner 승인 4건 전부 소화·알파 C 트랙 종결)]**
owner "manifest 재생성 실행했어. ①② 커밋하고 ③ C4a 배선 마저 진행해" 지시 이행.
**①커밋(50439c5)**: 계층 경계 정리 — shared→코어 역의존 6건 해소(순수 어휘 3모듈 git mv: strategy_catalog·
daily_bar→shared/contracts·market_session→shared)+test_layer_boundary AST 가드+execute 미배선 2종 git rm+
levels "의도된 분리" 판정. **②커밋(901acdf)**: validate_state 경로 현행화+MANIFEST(owner 재생성분) —
aibrain 테스트 2건 예상실패 해소. **③C4a ✅구현**: placement leg3(구조-only — 3번째 구조 레벨 ∧ 1.5×ATR
이내 ∧ invalidation 비충돌·ATR 폴백 없음=좌표 날조 금지) → 조립 2종 _try_three_leg_plan 공유(성립=plan_stop
leg3 기준·불성립=2-leg 폴백 스톱 재도출) → **shadow pending 순회 일반화**(legs[-1] 하드코딩이 3-leg 중간
leg 를 침묵 누락하던 지뢰 해소·fill-through·앞당김 band=(다음 pending, 최저 FILLED 계획가)) → **live
LadderTrigger leg3_* + rearm**(grow 후 leg3→leg2 승격·트리거는 항상 다음 rung 1개·구파일 하위호환).
불변식(anti-martingale·1R·strict 내림) = build_tranche_plan SSOT 무접촉. **검수**: safety-auditor
MERGE-OK(S0~S2 0·S3 1건 = boot 크래시-윈도우 leg3 침묵 소실[under-exposure·fail-safe 방향] → **즉시 근본
수정**: boot recovery 가 leg3 보유 트리거를 라이브 rearm 동형으로 재구성+pin 테스트 2). latent 3건 =
BACKLOG "C4a 3-leg 잔여" 등재(해소 메커니즘 명시). verdict = `self-reviewed, no cross-model`(Grok = 점화
체크리스트 예약 — BACKLOG 점화 게이트에 C4a+경계 replay probe+rearm 실확인 추가). 신규 테스트 28.
검증: **전체 pytest exit 0(10,011 수집·실패 0)·ruff clean**. **다음**: (평일) 봇 재가동+장중 실관측·
B2/B3집행 probe — 주말 가용 백로그 소진. C1c/C1-3축 = 설계 선행(lead).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — flow_V2 재편: 재설계 과정 일지 → 계층별 엔진 사전(trade/ 미러)]**
owner 지시: flow_V2가 "재설계 과정 단계(S0~S7)"로 나뉘어 엔진을 한눈에 못 봄 → **trade/ 코드 계층을 미러**한
엔진 사전으로 재편. **산출**: ①`flow_V2/{observe,levels,strategy,entry,risk,execute,manage,learn,infra,shared,
surface}/README.md` 11종(계층당 1문서·엔진별 표[뭘 하나·원리·자료조사 근거·file:line]·병렬 서브에이전트 생성·
개수 전수 실측) ②`flow_V2/README.md` = 계층 지도 인덱스 ③`flow_V2/BACKLOG.md` = 열린 항목만(B2·B3집행·C1c·
C4·잔여 위험) ④strategy README = 구 CATALOG(스캔전략 10·탐지엔진 57·진입전략 10·매트릭스) 이관. **제거**:
구 S0~S7 스테이지 폴더 9개 + CROSS_REVIEW(과정 일지 — 자료조사·구현 내용은 계층 README로 흡수·git 이력 보존).
**보존**: 00_MASTER_PLAN(D1~D5 아키텍처)·02_external_ideas. design_C1.md → entry/(C1c 미완·코드 참조).
참조 갱신: 계층 문서 구폴더 링크 제거·코드/테스트 주석 경로 11건·STATUS/CLAUDE/trade-README/AB-0009 evidence.
**부산물 결함 표면화**(BACKLOG 등재): shared→코어 역의존 6건·execute 미배선 모듈 2종·levels 이중 클러스터.
검증: 계층 문서 11/11·구경로 실행참조 0·pytest·drift audit(별도 확인). 실코드 무접촉(주석 경로만).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #18 — 알파 C3 구현: Allocator 배분층 배선 (승인 루프 3/4·AB-0008 닫힘)]**
/loop 순차 계속. **C3 ✅구현**: allocator_cap_for_entry 어댑터(allocate_portfolio 수식 SSOT 소비·
drawdown 부호 변환 -pct/100 단일 차단 지점·ADV v1 제외[정직 소스 부재]) → 4지점 배선 = live 단일진입
(size_long 직후 qty 축소·**경계 1주 margin**[cap==잔여 일치 시 heat backstop >= 가 축소 진입을 차단하는
결함 근본 수정])·live 사다리 budget·shadow 단일(_resolve_stop_qty)·shadow 사다리 2지점. budget = heat
6% 단일 소스(이중화 0)·Allocator=배분(resize)·heat=차단 backstop 층 분리. open_risk = R2-b grow 집계
재사용·shadow 는 _open_risk_committed_krw 추출(gate 와 공유). 기존 heat 차단 4테스트 = "축소 진입+총합
≤예산 불변식" 계약 갱신(owner 비대칭 공격 정합 — 감사 렌즈6 = 완화 아님 판정). **검수**: safety-auditor
**FIX-FIRST→즉시 해소**(S2: live base=사이징 예산(risk_amount_krw)→실현 risk(psr x qty) 1줄 수정 —
notional-cap binding 포지션에서 live 만 과축소되는 shadow 파리티 위반 적발·파리티 pin 테스트 추가).
verdict = `self-reviewed, no cross-model`(Grok = 점화 체크리스트 예약·C1b/C2 와 일괄). 잔여 귀속 =
plan.md(S3 사다리 경계 replay probe·pyramid add=backstop 전담·ADV producer 후속). 검증: **10024
passed/2 skipped·ruff clean**(예상 실패 2 = validate_state MANIFEST 대기·무관). **다음**: C4 3rd
tranche(placement 2-leg→3-leg 설계) → 이후 owner manifest --generate 시 validate_state 커밋 마무리.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #17 — 알파 C1b 구현: conviction intent 게이트 (승인 4건 순차 루프 1/4·2/4)]**
owner /loop 지시(승인 4건 순차·바로바로). **C1b ✅구현+커밋(1f7f7a9)**: 순수 함수 demote_immediate_for_
conviction(강등-only 기계증명: A=무변경·B/C=IMMEDIATE→QUEUE[limit=trigger_ref]·앵커무효=WATCH) →
order_loop/observe 단일 소스 소비(conviction 계산 watcher 직후 상향 = 제출경로 byte-identical) → 강등
B/C 돌파는 기존 리테스트 사다리(완전 리스크게이트)로 자연 라우팅. C 0.5x = 기존 risk_mult_c 체인(축
신설 0). EntryEvalRow.intent_demoted_by provenance + order eval row grade/score 스탬프(측정 parity 갭
동시 해소). **검수**: safety-auditor MERGE-OK(6렌즈·S0/S1 0·latent 2건 design_C1 lock)·verdict =
`self-reviewed, no cross-model`(Grok = 점화 체크리스트 예약·C2 와 일괄). 오프라인 검증 정직 기록:
replay 표본 n≈5 불가(원칙 G) → 분기표 41건+통합 probe 대체·분포/net-R = forward shadow(intent_demoted_
by 로 분리 계수). 검증: **커밋 HEAD 10016 passed/2 skipped/0 failed·ruff clean**.
**validate_state 경로 현행화(2/4) 코드 완료·게이트 대기**: PATH_IMPACT trade/4계층+data/state 교체·
evidence whitelist data/learning/verdict_reports·파생 impact probe 13/13 OK — 단 **MANIFEST 재생성 =
owner 직접 실행 경계(훅)**: `.venv/bin/python scripts/aibrain/manifest.py --generate` 1회 실행 후 커밋
가능(그 전까지 working tree 에 aibrain 테스트 2건 예상 실패 잔존). **다음**: C3 Allocator 배선(§7-8⑤
오프라인 검증 선행) → C4 3rd tranche(placement 2-leg → 3-leg 설계·substrate MAX_TRANCHES=3 지원 확인).
─────────────────────────────────────────
현재: **[2026-07-12 — owner 승인 4건 + 진행 마커 최신화(문서 sync·코드 무접촉)]**
owner가 승인 대기 4건 **전부 승인**(C1b intent 게이트=대안 후보[C등급 사이징 0.5×+IMMEDIATE만 금지·
지정가 진입 허용]·validate_state 경로 현행화·C3 Allocator·C4 3rd tranche) — 각 §7-8⑤ 오프라인 검증
선행 후 구현. 진행 마커 stale 최신화: ①**trade/README.md** 이주 지도 = status skeleton→migrated·경고
"이주 0건·전부 engine/"→"이주 완료 S1~S7·engine/·v3_trader/ 소멸(fs 확인)"·표 10행 ◻→✅ ②design_C1.md
§C1b owner 승인안 잠금 ③alpha plan.md C1b/C3/C4 게이트 승인 반영 ④STATUS 승인 대기→승인됨 이관.
코드·테스트 무접촉(문서 sync only). **다음**: 승인 4건 오프라인 검증 착수(C1b shadow replay 우선) 또는
평일 게이트(봇 재가동·장중 실관측).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #16 — 알파 C2: chandelier·target-TP1 live 파리티 (FIX-FIRST 즉시 수정 포함)]**
/loop 자율 계속. **산출**: live 진입 시 Position에 atr_at_entry(chandelier 앵커)·target_at_entry(target-
TP1)를 스탬프 — shadow가 실평가하는 트레일을 live가 안 하던 충실도 위반(net-R 예측 계통 이탈) 해소.
경로 = EntryDecision carrier 2필드(비직렬화) → decide/사다리 leg1 스탬프(shadow와 동일 소스: indicators.
get_atr + scenario_target·finite>0 이중가드) → factory 통과. **검수**: safety-auditor FIX-FIRST —
불변식은 S0/S1 0(raise-only = max+raise_only 구조 증명·발주게이트/kill/risk 무접촉·경로 정합)이나
**position_store 미영속 적발**(재시작 시 파리티 침묵 소실+docstring overclaim) → lead 즉시 수정(2필드
영속+구파일 None 하위호환+roundtrip 테스트+정직 docstring). Grok = "이 diff 한정 불필요·점화 직전 예약"
의견 채택. verdict = `self-reviewed, no cross-model`(+점화 게이트에 Grok 예약 등재).
검증: **9976 passed/2 skipped/0 failed·ruff clean**. 잔여 = crash-window 앵커(안전 방향 폴백)·
risk_cut_done 미영속(pre-existing) → plan.md 귀속.
**주말 가용 백로그 소진** — 이후 루프는 평일 게이트 대기 모드(봇 재가동·장중 실관측·B2/B3 집행 probe·
intent 분포 diff·prior shadow 보정) + C1b 설계 준비.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #15 — 알파 B3(측정분): 종가배팅 Whiplash cohort + velocity 상한 정렬]**
/loop 자율 계속. **산출**: ①SCREENER_CLOSE_BET_WHIPLASH(10번째 cohort — 시가<전일저 ∧ 종가>중심선 ∧ 양봉
∧ turnover≥50억[env prior]·OHLC/전일저 결측=honest-skip·systrader79 단일출처 정직 표기·JFE overnight
문헌 근거) — v0=태그만(집행 0·family={}·trade-inert), 기존 per-tag forward 측정이 자동 커버 ②matrix seed
= IMMEDIATE·**RECLAIM**(갭다운 회복=리클레임 기하 — BREAKOUT 오분류 회피, coder 판단 lead 수용) ③이월
수정: compute_news_velocity `<= now` 상한(replay 미래 표제 계상 차단·라이브 불변) ④종가 단일가 세션 모델
(15:20-15:30) 실재 확인 — 집행 배선 기반 존재. 검증: **9962 passed/2 skipped/0 failed·ruff clean**.
verdict = `self-reviewed, no cross-model`(측정층·동일 세션 quant-review 패턴 반복 — lead 좁은 대조).
**다음**: ①C2 chandelier live atr_at_entry 스탬프(order-path 소검수) ②(평일) 봇 재가동+장중 실관측+B2/B3
집행 probe+intent 분포 diff ③C1b 설계 준비(owner 게이트).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #14 — 알파 C1a: 시나리오-우선 트리거 (라벨+좌표=집행 SSOT · Grok 교차 실소환)]**
/loop 자율 계속. **§3-J 최대 갭 해소**: entry_strategy(2차 라벨)가 표시 전용이던 것을 집행 구동축으로 승격
— watcher.evaluate에 시나리오-우선 해석(라벨→아키타입 매핑으로 기존 _breakout/_pullback 핸들러를
trigger_ref=scenario_entry로 구동·시나리오-less는 _PLAYBOOK_SPEC byte-보존 파리티). **검수 체인 완주**:
①safety-auditor 최상(MERGE-OK·S2 적발: RETEST_WAIT→breakout 오분류가 눌림 지정가 대기를 시장가로 뒤집음
→ **RETEST=pullback 정정**[리테스트=레벨 복귀 대기 지정가]) ②**Grok 교차 실소환**(MAJOR-1 적발: 라벨↔
playbook 기하 불일치 시 지지가 위 시장가 격상 → **정합 게이트**[라벨 아키타입≡playbook 아키타입일 때만
시나리오-우선] 근본수정·반증 과제 3건 전부 반증 실패=건전[stop≥entry 침묵진입 불가·사다리 불변식 fail-
closed]) ③S3: IMMEDIATE inert 주석 정정(DAY_SCALP로 도달 가능). verdict = **`self-reviewed + cross-model
(grok-4.5)`**. 검증: **9954 passed/2 skipped/0 failed·ruff clean**(+43 테스트·파리티 5종).
**잔여 귀속(design_C1)**: C1b(grade×과열 intent 게이트 — 정책급·오프라인 검증+owner)·C1c(RETEST 2-phase)·
3축(라벨/playbook/types) 상류 통일·intent 분포 shadow 관측(평일).
**다음**: ①(평일) 봇 재가동+장중 실관측(S7 잔여)+intent 분포 diff+B2 probe ②B3 종가배팅(krx_session
재확인) ③C1b 설계(owner 승인 게이트).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #13 — 알파 B1: 빗각 추세선(TRENDLINE) producer + TRENDLINE_WAIT 발급 (2단 라벨 진입축 공백 해소)]**
/loop 자율 계속. **산출**: ①trade/levels/trendline.py 신설 — detect_swings 재사용(피벗 SSOT)·동측 피벗쌍
O(P²)·유효선 = ≥3터치 ∧ 무관통 ∧ 방향정합(지지<현재가)·score=touches/mean_dist×recency·**as-of 투영**
(완료봉만 — look-ahead 테스트 증명)·TrendlineParams(tol 0.25×ATR·lookback 120봉 env prior) ②level_map
배선(스칼라→_collect 계약 준수·weight 1.5 prior·candidate_schema trendline_support/resistance)
③**TRENDLINE_WAIT 가산 refine** — base 라벨 SUPPORT_WAIT ∧ trendline이 현재가 아래 최강 지지일 때만
정밀화(BREAKOUT 등 flip 금지·trendline 미보유 후보 byte-무변경 실측) ④시나리오 자연 연결(지지-눌림
generic 경로가 레벨 풀에서 자연 소비 — 통합 테스트). **order-path 인접 lead 검증**: 사다리 leg 배치
(build_structures_below)가 신규 좌표를 소비하나 build_tranche_plan이 불변식(strict 내림·plan_stop<전
leg·1R cap)을 입력 무관 독립 강제함을 실코드 확인 — 침해 구조적 불가. verdict = `self-reviewed, no
cross-model`. 검증: **9930 passed/2 skipped/0 failed·ruff clean**(신규 15 테스트).
**다음**: ①C1 entry_strategy→집행 차별화 설계(lead — §3-J 최대 갭) ②(평일) 봇 재가동+장중 실관측+B2
probe+trendline/theme prior shadow 보정 ③B3 종가배팅(krx_session 재확인 후).
─────────────────────────────────────────
현재: **[2026-07-12 /loop #12 — 알파 구체화 A1~A3: THEME_LEADER 배선 + 검색식 2종 (조사 2트랙→구현→검수)]**
/loop 자율 계속(캠페인 후속 = owner 알파 루프). **조사 2트랙**: 내부 researcher(전략 커버리지 지형 —
THEME=배선만 부재·TRENDLINE=producer 부재·AB-0009=이미 배선[stale]·entry_strategy 2차 라벨=집행 무연결
[§3-J 최대 갭]) + **Grok research 실소환**(SEPA/CANSLIM 수치·네이버테마·JFE overnight·ignition 실무컷·
추세선 실코드 3종 — 신뢰도 등급). **구현(A1~A3·coder 1기)**: ①THEME_LEADER — detect_theme_clusters
orchestration 배선(스캔당 1회·no-double-fetch)+리더 판정(turnover rank≤2∨RS_LEADER)+SCREENER_THEME_LEADER
+MPL 대장주 게이트 v1 확장(superset 증명) ②SCREENER_DAY_SCALP_VOLATILITY(rvol≥2·300억·atr3%·CLOSE_STRONG)
③SCREENER_LIMIT_UP_IMMINENT daily-proxy(머니서지∧종가강∧매물대∧상한근접∧시총≤2조) — 전부 측정축
cohort(family={}·trade-inert)·env prior 4종·theme 패밀리 CMH 등록. **검수**: quant-reviewer MERGE-OK
(S0~S2 0·측정무결/look-ahead/CMH 강제 프로그램 probe 증명) → S3 3건 즉시 수정(결측 turnover 알파벳
리더 차단·mcap honest-skip·docstring). verdict = `self-reviewed, no cross-model`(측정층. 단 외부 조사는
Grok 실소환). 검증: **9917 passed/2 skipped/0 failed·ruff clean**. 백로그 재동기화(AB-0009 절반흡수 →
C1 귀속). SSOT = flow_V2/BACKLOG.md(열린 백로그) + flow_V2 계층 README(엔진 사전).
**다음**: ①**B1 TRENDLINE producer**(빗각 좌표 신설 — 2단 라벨 마지막 공백·pytrendline/neurotrader prior)
②C1 entry_strategy→집행 차별화 설계(lead) ③(평일) 봇 재가동+장중 실관측+B2 probe.
─────────────────────────────────────────
현재: **[2026-07-12 /loop #11 — ★S7 완료 = flow_V2 캠페인 코드 완주 (v3_trader 소멸·D5 일원화·재기준선 9875)]**
/loop 자율 계속. S7 = 캠페인 최종 청산: ①**v3_trader/ 완전 소멸**(shim 8 삭제·프로덕션 4 직결·테스트
24 repath — 구 네임스페이스 실행성 참조 0) ②**2중 영속 루트 해소(D5 완결)**: 구 shared/ 14종 →
data/{state,ledger,learning,observe} 물리 이동(193파일 무결)·경로 SSOT=trade/shared/paths.py·
**legacy SHARED_* env=부팅 fail-loud**(4점 배선·alias 금지=조용한 이원화 차단) ③DiscordEnvGuard 폐기
(KIS 8스크립트=trade.env+TraderEnvGuard·로컬 6=무가드·파일별 KIS 사용 분류표 판정) ④scan CLI 러너
heartbeat 차단(cross-process 레이스 구조 마감·손상 스탬프=보수 차단) ⑤launchd scan plist 3종 폐기
(러너 _SCAN_SLOTS 흡수 실증) ⑥provenance="trade.infra.scan_runner" ⑦**스캔 quote 자격증명 수렴**
(build_quote_client가 KIS_QUOTE_* split 우선 — 러너 in-process 스캔이 trade.env에서 KIS 신호 omit하던
S4 이월 잠복 결함 재가동 전 제거) ⑧architecture.md/security.md 신 세계관 재작성.
**검수**: safety-auditor **MERGE-OK**(kill/arm/heartbeat/order-state 시맨틱 byte-동형·발주 게이트
diff 0·불변식 6/6) + closeout 3건 즉시 집행(protected_paths=data/ 복구·restart_bot scan env·PROFILE
checks). verdict = `self-reviewed, no cross-model`(로직 diff 0·Grok 예약 미해당).
검증: **9875 passed/2 skipped/0 failed·ruff clean·validate_state ✅·shared/ 소멸**.
**잔여 귀속(result.md 5건)**: 장중 실관측+KIS_QUOTE_* 실키(→평일 재가동 절차)·validate_state 경로
(→owner 승인 게이트)·설치 launchd(→owner 재가동)·문서 역사서술(보존 판정).
**다음**: ①**알파 구체화 루프**(owner 2026-07-11 — 캠페인 완주 후 스캔 전략·세부 진입 전략 추가:
S3 이월[264봉 probe·MPL prior shadow 재보정·theme provider·TRENDLINE]·신규 스캔/진입 전략 조사·설계)
②(평일) 봇 재가동 + 장중 실관측(S7 잔여 1) + rate/264봉/TR_ID probe.
─────────────────────────────────────────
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
