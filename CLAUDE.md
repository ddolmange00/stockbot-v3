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

현재: **[2026-07-06 월요일 장 게이트 4건 완료 + S03d 디텍터 개방 ✅ (첫 장중 세션·attended)]**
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
─────────────────────────────────────────
**[2026-07-04 전략 토론(attended)→S02 VWAP 리클레임 진입권한 개방 ✅]**
대표님 크립토봇 전략노트를 스톡봇 성격에 맞춰 비판 토론(4턴): **스캔 이원화**(주간 우량주 質축 + 장전 모멘텀
타이밍축)·**2축 후보평면**(質×타이밍, A/B/C/D discrete 박스 대신 연속 스코어)·**조건부 플레이북**(발동조건=스캔
/골격=시나리오/트리거=실행 3계층 관통)·스윙우선·sleeve 진입시확정 재분류금지·단타 RR=고정타겟 대신 구조손절
내재화·2차진입=계획된 1R 사다리만(즉흥 물타기 금지)·롱온리 비대칭(숏자리=현금/청산). **배선 확인(b)**: allowed_
playbooks 스캔→트레이더 전경로 실증(DONE·watcher/conviction 소비)이나 실제 후보 SWING_BREAKOUT 편향(4파일 4/4·
RECLAIM 0·PULLBACK≈0·empty 10~16개 진입불가). **근본원인**: RECLAIM 신호는 intraday_vote가 votes로 감지하나
allowed_playbooks 미승격 = entry-authority firewall 미등록(누락 아닌 의도적 게이트). **구현(b0977a8)**: 리클레임
진입권한 3곳 정합 개방(intraday.py 승격+registry emits+firewall pin)+대칭 테스트2. 검수 v3-quant-verifier
(self-reviewed,no cross-model): **dead-open REFUTED**(라이브 snapshot.vwap 실존→진입 실제 열림)·firewall 3계층
정합·look-ahead 없음. **F2 CONFIRMED[S2] defer**: SWING_BREAKOUT×RECLAIM 동시 시 primary[0] 탈취로 스윙 후보에
eod_flatten 강제청산(pre-existing·RECLAIM 자격게이트 부재)→근본해결=multi-sleeve sleeve-aware primary([[project-
multi-sleeve-book-20260623]] F2 기록). pytest 4876→4878·ruff clean·order-path 무접촉. **다음 우선순위**: ①F2
sleeve-aware primary 소비(allowed_playbooks[0]-only 해소) ②PULLBACK 조건 튜닝(prior-first) ③스캔 설계 문서화
(주간/장전 항목 자료조사·기준·근거) ④RECLAIM/PULLBACK 실제 후보 등장 shadow 확인.
─────────────────────────────────────────
**[2026-07-03 R-트랙 완주 ✅ R0~R5 전부 완료]** 대표님 지시: "전략이 애매하다(발주와 연관? 전략 내 발주? 전략 제거?) — 기존 설계 비판 수용, 뼈대+간단한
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
cross-model. **R5 ✅**: 00_OVERVIEW 현행화(13 전략축+3계층 지도·검수단 자체스택 정정·§6 규약·크로스컷
지위·폴더==지도 검증)+module_map 등재(strategy_spec·trade_plan). **⇒ R-트랙 R0~R5 완주** — 커밋 체인
9a9e9f1(R0)→00f21b8(R1)→ffb2738(R2)→4868cdf(R3-S1)→e10a154(R3)→efc8bda(R4-a)→106f1eb(R4-b)→R5.
pytest 4744→4876(+132)·전 커밋 green·검수 = v3-safety(fable) 라운드 6회(FAIL 2회 적발→수정→PASS).
**다음 = 이 구조 위에서 S01~S08 전략 카탈로그 채우기(prior-first·S01 Q3/Q4 잔여부터) + 라이브 점화
체크리스트 2건(in-flight LIMIT strategy_id 전수·anticipatory live 영속) 유지.**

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
