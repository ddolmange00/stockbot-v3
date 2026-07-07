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

현재: **[2026-07-08 새벽 야간 캠페인 ✅ — 전략주입 배선 ①②③(shadow)·사다리 이론구현+실배선·live 배선 2종 (Fable 지휘·opus 구현 5+검수 5)]**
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
(공지-only 0·AB-0003 과장 정정 포함). ⑦**live 피라미딩 ADD ✅**(85c2fe3+014fe7d — 편차 승인[paper view 구조 제약 실증→shadow 동형 관측가 grow]·검수 S2 이중매수 창 적발→durable 멱등 마커+boot 5분기 수정·live 배선 3종 완주 = pytest **6843**). **잔여**: 사다리/동적배치 live 배선·live 공존(reconcile ★최난관 — §10 파리티 게이트 신설·거래모드=shadow|live 2개 확정 memory 20260708)·②-s2·T-4(owner). 봇 재기동 완료
= 신 코드 장전 반영. **다음**: ①오늘 장 shadow 첫 실측(동적 사다리 placement·공존·time-stop·뉴스청산 발화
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
─────────────────────────────────────────
**[2026-07-05 시스템 최종 아키텍처 재설계·검증(/goal-lock attended) ✅ — flow 재편: system_flow_map 단일 SSOT + us_flow 신설]**
6축 전면 감사(자체 정독 + 병렬 5: 스캔측·트레이더측·드리프트·V2 미장자산·미장 외부조사) → 판정: 골격(3계층·
12 stage·PIT 규율)은 건강 — 갈아엎기 아닌 **교정 5축**(A1 결정핵 SSOT=live/shadow 이중엔진 해소 · A2 브로커
submit Protocol=토스/미장 선결 · A3 안전 거버너=auto kill+heat cap+arm_breakeven · A4 학습 폐회로 폐합 ·
A5 market 1급화). 결함 등록부 F1~F13(**S1 = 무인 방어 공백**: KillSwitch.activate 프로덕션 호출자 0·강제청산
경로 부재) + 구 MIGRATION §5b 12건 승계(system_flow_map §11). 드리프트 정직화: §8 관통형태 대부분 ◻ 목표형
(blended-RR 코드 0건·Triple-Barrier/setup별 청산 미배선·manage/grade_risk_mult 훅 값 0=inert) ↔ 역방향 stale
(cohort/retention launchd 평일 03:00/03:30 가동 중·day/swing 점수 산출 중·S02 개방됨). **문서 재편**: 최상위
설계 5종+stage plan/·research/ 102파일 → `flow/system_flow_map.md`(§0~§13 단일 최종설계) + stage별
plan.md/research.md 26파일로 흡수 후 git rm(출처 URL 119/119 기계검증 승계·git 이력 보존·잔존참조 0).
**us_flow/ 신설**(미장 독립 시스템 plan+research — KIS 해외 API 1순위·매수 지정가-only·롱온리 강제·PDT 폐지
확인(FINRA 2026-06-04)·V2 postmortem(PENDING 오해석 DD-15.9% NO-GO) 요건 승계·probe 5건 선행). 검수: REFUTE
1기 실질 0건(✅/◻ 마킹·file:line 전수 일치·"매일"→"평일" 정밀화 1건 반영)·pytest 4878 passed 2 skipped 무변·
ruff clean. 코드 접촉 = 삭제 문서 포인터 주석 6파일뿐(거동 무변 기계증명). self-reviewed, no cross-model.
**R7 운영표면 신설(f1a990e·동세션)**: 텔레그램 알림 재설계+대시보드 정비를 R6~R8 사이 배선(owner 지시·착수 시
상태 감사 선행). **R1-① F2 sleeve-aware primary ✅(동세션)**: PLAYBOOK_ORDER 정렬 불변 + 소비측 순수함수
`select_primary_playbook(allowed, style)` 신설(스윙우선 = style 정합 규칙·실패모드 비대칭 — owner 문답 후
현행 유지 확정). 16사이트 수렴(실행 11·생산 1·shadow provenance `primary_playbook` 동결+소비 4 fallback=D7
하위호환)·006040 실형상 실패 테스트부터 TDD. 검수 v3-safety **PASS**(REFUTE 5가설 기각·S3-1 latent =
strategy_disabled style keyword 필수화로 즉시 폐쇄·self-reviewed no cross-model). pytest 4878→**4884**·ruff
clean·order-path 무접촉(submit/kill/ENABLE_TRADING diff 0). 스펙·결과 = `flow/13_strategies/plan.md` §9.
divergence 표본(primary≠[0])의 cohort net-R 로 스윙우선 prior 를 shadow 가 측정·반증 가능.
**R1-② 첫 실값 = S04 manage prior ✅(동세션)**: 2트랙 자료조사(내부 계약·Bulkowski/Odean/Kaminski-Lo·
chandelier) → S04 manage=(tp1 1R/25%·tp2 3R/33%·trail 2R=chandelier 3xATR 정합·runner 50% 보존·I1 정합)·
grade_risk_mult=None 유지(등급차 확대 근거 없음). 동반: grade 단조/tp2>tp1 검증 신설(잠재 결함 폐쇄)·순환
import 해소(position_manager 모듈-객체 참조). 검수 v3-safety PASS(REFUTE 5/5 기각·8순서 import 실증·latent
2건 계획 귀속 — 공지-only 금지 신규 지침 §B 준수). pytest 4884→4888·ruff clean. 3단 = `S04_swing_breakout/`.
**R1-② S02 ✅(/loop 1~2회차)**: 2트랙 조사(내부: kl.vwap 생산자 0=stop_source 사문 적발 / 외부: 관리=지속형
[Zarattini&Aziz B급]·절반익절 실무 수렴·재이탈 종가 청산 3출처) → 3점 동커밋(kl.vwap stamp+화이트리스트+
S02 manage tp1_fraction 0.5·stop_source="vwap") = anticipatory 재이탈 청산 근사 활성화. 검수 v3-quant
PASS with fix: **MAJOR-1 즉시 폐쇄**(동결 structure_lo≥entry 무가드 — 기지 잠복의 첫 실도달 경로를 이
diff가 개방 → 양 루프 동결 가드+회귀 테스트)·수정분 재검 PASS·이월 1건(live fill 재가드) 점화 체크리스트
등재. pytest 4888→4892·ruff clean. 3단=`S02_vwap_reclaim/`.
**R1-② S05 ✅(/loop 3~5회차)**: emit 생산자 0 적발(실후보 0/405·개방 전 S02 동형) → 자격 게이트 신설
(above_vwap∧세션 신고가 1%·분봉 자기완결·firewall 핀 동커밋) + stop_source="prior_high"(화이트리스트 확장·
100% 가용) + manage(tp1 1.5R/50% — 문헌 TP1 1.5~2R 하단). 검수 v3-quant **FAIL 적발→근본 수정→재검 PASS**:
MAJOR = F2 style-flip 채널(확장 스윙 돌파주가 CHASE [0] 선점으로 style DAY 플립·실행 재현) → **style/
eligible_sleeves 파생을 union 기반으로 전환**(위치 무관·emit 확장에 구조 불변)+플립 회귀 테스트. 구 F2
테스트의 DAY 대조 픽스처가 플립을 박제하고 있었음(정직화). informational = 혼합 후보(NEAR 패턴+인트라
셋업) 스윙우선 확장 — 방침 정합·shadow 재분류 비율 관찰 귀속. pytest 4892→4897·ruff clean.
**R1-② S03 ✅(/loop 6회차)**: S03s = 평균회귀 프로파일 실값(tp1 60%·tp2 1.5R — QS 82%/RR0.83·Alvarez
6bar 손실전환 근거·S04 러너 보존과 정반대)·stop_source None 유지 결정(사다리 자체 plan_stop·버퍼 통설은
원문 대조 기각). **S03d = 디텍터 부재 적발(emit 0)** → 값 채우면 사문이라 정직 제외·디텍터 신설 백로그
등재(+zone degenerate 품질·태그 등록 — §7 백로그 3건). D3 수확: 2-leg 사다리 실증 지지(QS PF 2.0→3.1)·
60/40 미검증 → 50/50 A/B 환류 귀속. 검수 v3-quant PASS(사다리 rebuild 상호작용 기하 검증). pytest
4897→4898·ruff clean. 3단=`S03_pullback/`.
**R1-② S06 ✅(/loop 7회차)**: 폭증 지속형(Wilcox 18,000트레이드 — 승자 441d vs 175d·win/loss 2.56 =
러너 보존 실증 최강) → manage 보간값(tp1 25%·tp2 2.5R·trail 1.5R — Wilcox↔Llorente 1~5일 지평 보간 명시).
**자가 반증 수확**: stop_source="support" 채택 직후 커밋 전 철회 — PULLBACK 앵커≈support라 구조 스톱
~0.4ATR(tier 대비 3.75x 타이트) = 오버나이트 갭 관통 형상·느슨-스톱 실증 배치(S05 단타와 갈리는 이유 =
보유 지평·검수 수치 재현 성립 확정). 검수 v3-quant PASS(S04↔S06 차등 실효 시뮬 실증)+risk_sizer stale
docstring 정정. pytest 4898→4899. 3단=`S06_trend_follow/`. **실값 6/9**(S01·S02·S03s·S04·S05·S06).
**R1-② 카탈로그 완주 ✅(/loop 8회차·S07/S08 마감)**: S07 = 얇은 실값(tp1 50%만 — 표본 0 과설계 금지·
지속형 thesis 정합·stop 거동 변경 금지). **S08 = 이중 반죽음 적발**(생산자 0 + catalyst_confirm dead gate
[catalyst_age_sec 생산자 부재·NA never passes]) → S03d 동형 무주입·백로그 lock(신설+AB-0004). 유형 분기
prior(어닝 PEAD 보유[KR 양(+) 편향]·수주공시 익일 반전 익절·정치테마 배제·갭 유형 게이트[breakaway 1%만
메움])는 research 박제. 검수 v3-quant PASS(S08 처분 실증 확정·S02 값 일치 = 우연 수렴 허용). pytest
4899→4900. **⇒ R1-② 총결: 실값 7/9(S01 stop·S02·S03s·S04·S05·S06·S07 manage) + 정직 lock 2(S03d·S08 —
디텍터/인프라 선결)·/loop 8사이클·커밋 6개·검수 PASS 6(FAIL 적발 2회 → 근본수정 포함)·pytest 4878→4900.**
**R1-③ F9 ✅(/loop 9회차)**: `_PLAYBOOK_THESIS` 손편집 리터럴 → StrategySpec.thesis_type 레지스트리 파생
(required 필드·THESIS_TYPES fail-loud·커버 가드 편승 = 신규 playbook 침묵 None→무효화조건 0 진입 근본 차단)
+ thesis-키 3테이블 전량 커버 import-가드 4조건 신설. 검수 v3-quant PASS(값 EQUAL AST 기계증명·순환 0·
findings 0). pytest 4900→4902. 스펙=13 plan §10·dead row(range_breakout_long) 백로그.
**S01 Q3 ✅(/loop 10회차)**: 측정축 스탬프 3종(orb_range_pct·vs_orb15[미완성 레인지 구조적 None]·gap 재사용)
+ 첫5분 vol persist(shared/first5m_volume/·retention c90·run_id 각인·auction_in_first_bar=None 정직 고정).
검수 v3-quant PASS(look-ahead 무결 5렌즈). pytest 4902→4914. lock 2건 = 월요일 auction probe·v2 RVOL
소비자 dedupe 명기(S01 plan). **S01 코드 잔여 0 — result 박제는 shadow 성과 후.**
**R2 안전 거버너 ✅(/loop 11~12회차·F1 폐쇄)**: 3부품 배선 — ①auto-kill(루프층·breach→KillSwitch.activate
멱등 왕복·env 기본 true·해제 manual-only·"NOT auto-tripped" 서술 5곳 일괄 갱신) ②포트폴리오 heat cap
(16번째 하드블록·6% 기본·gross 5점 패턴·shadow 미러 3 caller) ③arm_breakeven(0.75R/lock 0 미검증 prior·
분기 3.5·전 전략 파급·+0.9R→-1R 반납 사고 시나리오 폐쇄 재현). shadow kill = by-design lock 결정(자체
게이트 동형 기존재·수집 지속). 검수 v3-safety **order-path 최상 PASS**(S0/S1/MAJOR 0·MINOR 5 — F1~F3
즉시 반영[주석 거짓 정정·Position high_water≥entry 검증 = tick-crash latent 폐쇄]·F4/F5 귀속). **실자본
점화 체크리스트 1순위 항목 닫힘**(§10 [x] §4-A3·[x] shadow kill 결정). pytest 4914→4936·ruff clean.
**R3 슬라이스1 ✅(/loop 13~14회차)**: 미러 8쌍 전수 실측(발산 3건 실재·주석 line-drift 실증 = 미러-by-
comment 실패) → `engine/risk/portfolio_gates.py` 신설(순수 8함수: mark·판정4·MAX_POS·flag·stale danger) —
risk_engine 5곳·shadow 게이트·order_loop 3곳 치환 + 검수 MINOR(루프층 dd 제3 사본)도 소거. **동결 클로저
3자 동등 그리드 1,071케이스**(구 shadow == 구 live == 신 공통·경계 inf/nan 포함) = byte-identical 기계증명.
미러 주석 9건 소거. 입력-레벨 발산 3건(L1 daily 분모·L2 realized net/gross·L3 heat 집계)은 명시 lock(07
plan §R3 표 — 해소는 owner/후속). 검수 v3-safety PASS. pytest 4936→**6007**·ruff clean.
**R4 도구 ✅(/loop 15~16회차)**: 주간 캘리브레이션 리포트 생성기(`engine/measurement/calibration_report.py`
순수 + `scripts/run_calibration_report.py` 래퍼·--days 7) — 전략별 net-R+현 prior 표+**판정 라벨만**(n<30
HOLD/n≥30 REVIEW·자동 조정 값 0 = evidence-only 원칙 G) + §9.7 진단 2종(divergence·fallback) + 재라벨
버킷 분리(혼합 집계 금지). 검수 v3-quant **FAIL 적발→수정→재검 PASS**: MAJOR = fallback style 재구성이
SSOT(_derive_style union) 불일치 → 표적 모집단(확장 스윙) 무음 탈락 → SSOT 재사용+회귀 테스트. MINOR 4
반영(window_end 상한 집행+스탬프+테스트·unknown_strategies_n). 폐회로 절차 = 리포트→owner 검토→레지스트리
갱신(11 plan §④ 현행화). pytest 6007→6021. **F5 의 도구 절반 완료** — 잔여 = 월요일 데이터 후 첫 실행.
**R3 잔여 pin ✅(/loop 17회차·야간 마감)**: gross 집계 cross-side 센티널 — 동일 경제 상태(보유 1+resting 1)
에서 live compute_gross_exposure == shadow 인라인 집계(게이트 브래킷 관측) 3자 일치 pin. 집계 규약이 한쪽만
바뀌면 깨진다(발산 감지). pytest 6021→6022. **⇒ 야간 /loop 총결(17사이클·커밋 18): R1 완주 → R2(실자본
게이트 1순위 폐쇄) → R3-s1+pin(결정핵 판정식 SSOT) → R4 도구(캘리브레이션 evidence-only). 잔여는 전부 장
데이터 게이트.**
**다음 우선순위(월요일 장 09:00~)**: ①divergence·S02~S07 cohort 첫 표본 확인 ②auction probe(첫봉 동시호가)
③첫 캘리브레이션 리포트 실행(run_calibration_report) ④백로그(S03d 디텍터·dead row·open_buys heat·
_derive_style public 승격·L1~L3 owner 판단 항목).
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
