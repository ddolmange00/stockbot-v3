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

현재: **[2026-07-11 /loop #7 — ★S2 완료: 워치리스트 1급 큐레이션 SSOT (7da35dc — 통점 a·b·c 해소)]**
/loop 자율 계속. 조사 1기 → lead 판정 Q1~Q8 → coder 3기 순차(a/b 코어·규칙 → c seed+러너) → v3-quant
**FIX-FIRST 3건** → fix coder → 재검 green.
**산출(7da35dc)**: ①`trade/strategy/watchlist.py` 큐레이션 원장(등록=screener cohort∨maturation 태그∨score컷
[기본 off — **grade는 스캔시점 미가용 확정, D2 재정의**]·제거=block-risk 즉시[수동 포함]/stale 5일[자동만]/
retention 30일·R6=thesis 측정치 미소유 조인) ②`trade/shared/paths.py` D5 경로 SSOT 첫 조각 ③universe seed
역배선 — **측정 무결 설계**(측정 모집단 byte-identical lock·seed 별도 rank·WATCHLIST_SEED 태그·honest-skip)
④러너 활성(durable/on-demand 양쪽·on-demand 미기록 해소·판별자 결함[production dormant] coder 적발→교정).
**검수 적발 근본수정 3**: 테스트 실파일 오염(prune이 실레코드 삭제 가능)→tmp_path 격리+data/ gitignore ·
seed 무음절단→stale 오제거 연쇄→top_n 가산 슬롯 · 측정판독 seed 미제외→tag_verdict 기본 제외.
검증: **9460 passed/0 failed**·ruff clean·신규 테스트 45+. self-reviewed, no cross-model.
잔여 귀속(result.md): scout 게이트 감시 비대칭·score 스케일(→S3)·오명/리터럴(→S5/S7)·env 문서화(→S4)·
discord 수동 명령(→S6).
**다음**: ①**S3 전략 결정핵**(2단 라벨·스캔→진입 정합 매트릭스·PULLBACK_MOMENTUM_LEADER 신설·Signal 인터
페이스·시나리오 보장·regime canonical·theme 대장주 게이트 — 최대 스테이지) ②(평일) rate probe.
─────────────────────────────────────────
**[2026-07-11 /loop #6 — ★S1 완료: 커널·관측·좌표 재설계 (W1 이주 4c28179 + W2 업그레이드 ae5ee66)]**
/loop 자율 모드(owner: S1부터 자율 진행·Fable 지휘·opus/Grok 작업·실매매 금지 불변). 조사 3트랙(opus) →
lead 판정 P1~P14 → W1 coder 1기 → W2 coder 3기 병렬 → v3-quant 검수 **MERGE-OK(S0~S2 0)**.
**W1(4c28179)**: 91모듈 이주(engine/shared 5폴더→trade/shared·market_data+피드4+discovery+market_context→
trade/observe·level_map+생산자6→trade/levels)·import 재배선 408파일/1113건·구 파일 삭제(shim 0)·order-path
AST 로직差 0. **W2(ae5ee66)**: 클러스터 프리미티브 SSOT(레벨 이원화 해소·70k probe diverge 0)·LevelZone
{tf,role,zone_id}+vol_strength(멀티TF 1급·A3 스키마 — 소비자 0 inert)·분봉 리샘플(60m/240m 비용 0)·quality
gate corrupt/stale 병렬수집(단일결함 byte-identical)·DailyBar 통일·quant/_numeric 통합(200k probe 비트동일).
**판정 정정 2**: P9 철회(breadth↔kospi_regime은 직교 신호 — 진짜 중복은 kospi_regime vs market_regime trend
→S3 canonical)·theme 배선은 S3 눌림목 "테마 대장주" 게이트와 결합 설계로 귀속.
검증: 9413 중 9378 passed(실패 33 = 주말 KIS 네트워크 의존 — HEAD와 실패집합 IDENTICAL 2중 증명·신규 회귀 0)
·신규 테스트 +25·ruff clean. self-reviewed, no cross-model.
**잔여 귀속(result.md §위험 9건)**: regime canonical·theme(→S3)·tf 규칙·분라벨 probe(→S3)·DataQuality 필드
분리(→S4)·**validate_state PATH_IMPACT 구경로 = owner 승인 대기**(엔진 보호)·rate probe(평일 장중)·
pre-existing order_loop 3-fail 근본조사(별도 트랙).
**다음**: ①S2 워치리스트 1급 SSOT(등록/제거 기준·universe seed 역배선·영속·직독) ②(평일) rate probe ③S3
전략 결정핵(2단 라벨·정합 매트릭스·눌림목 신설).
─────────────────────────────────────────
**[2026-07-11 attended #5 — 좋아요 배치 후속: 미장 승계(§15)·aibrain 저장·unlike 100 집행(Grok 위임)]**
owner 후속 3지시 완료: ①**미장 아이디어 승계** → `us_flow/research.md` **§15 신설**(US 소스맵 9종[Finviz·FRED 등
— probe 게이트]·BostonRob **regime 사이징 오버레이**[vol 1년평균×세션/주간 VWAP 정렬→유닛 ±1·전략 자체 불변·
자기보고 효과라 shadow 실측 게이트·KR sleeve 이식 후보]·ZorveX 포트폴리오>전략[수렴 확인]·regime lookup 표·
Heston[옵션 진출 시]). ②**비주식 유용분 aibrain 저장** → `domains/ai/coding/README.md` 백과사전 2항목(위생
감사 축[tech-debt 9차원+vulture/pip-audit — 무라이선스=레시피만]·하네스 자동화 3종[instinct 학습·strategic-
compact·planner 노드 — IDEA-ONLY]) + LEDGER 승계 행 2 추가. ③**검토 완료 좋아요 100건 unlike** — invoke-grok
free 모드 위임(twitter unlike ×100·sleep 1)·Grok 보고 100/100·**독립 검증 = 현 likes 목록에 배치 잔존 0**.
LEDGER 관례 갱신(owner override: 검토·기록 완료 배치는 unlike 집행 — absorbed 기록 선행 조건).
**다음**: ①S1 커널·관측 재설계(A3 레벨 차용·rate probe·U8 재확인) ②S2 워치리스트 ③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #4 — owner 트위터 좋아요 100건 vetting → 외부 차용 등록부 (flow_V2/02_external_ideas.md)]**
owner 지시("좋아요에 주식 깃허브·작업 스킬 모아둠, 검토·차용, aibrain 활용") → agent-reach(twitter-cli 본인계정)
좋아요 100건 수집 → opus researcher 3트랙 병렬 실검증(레포 직접 열람·아티클 전문 정독·설치 0) → lead 종합.
**채택 4(스테이지 귀속)**: ①**donsan_4 눌림목 3-tier**(고점-8~15%·3/5일선"첫투매"/-15~30%·15/20일선 다일분할/
-33·55% 통발[CRR 게이트 유지]) + **`PULLBACK_MOMENTUM_LEADER` 스캔 신설**(거래대금 급증+15% 장대양봉 급등일
되돌림 — **현 pullback.py=52주고 얕은눌림, 급등일-눌림 부재 확인**·별도 archetype 분리)→S3 ②ai-hedge-fund v2
`Signal` 인터페이스(conviction[-1,1]+thesis+abstain·date-as-of lookahead 계약화·61k★ 실코드 인용)→S3 ③BigBeluga
거래량 임계 피벗 게이트+종가돌파 S/R 역할반전(기존 VAP/level_map 중복 대조 선행)→S1 ④tech-debt 위생감사
레시피(9차원+vulture/pip-audit·무라이선스→아이디어만)→S7. **참고 5·기각 8**(Kronos·vnpy.alpha·RL regime 표·
DeerFlow·ECC / nose 미확인·크립토 3종·잡화 스킬팩·last30days 유료게이트). aibrain LEDGER §1 흡수 행 6 등재
(환류 완료). donsan 미확정값(거래대금 컷·손절%·첫투매 판정·intraday 신호)=S3 research prior+shadow 실측 귀속.
**다음**: ①S1 커널·관측 재설계(A3 레벨 차용 포함·rate probe·U8 재확인) ②S2 워치리스트 ③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #3 — owner 이주철학 교정 + 후보 2단 라벨·스캔→진입 정합 매트릭스 등재]**
owner 2교정 반영(memory `feedback-redesign-upgrade-not-move-20260711`): ①**이주=재배치 아님** — 각 단계에서
신 구조 파일 신설+변형·보완·업그레이드(안전 불변식 구현체만 거동보존). migration_map은 유실방지 인벤토리로
역할 격하(MOVE=로직 승계+개선 재작성). MASTER §5 이주철학·flow_V2 README 규율6·migration_map 헤더 등재.
②**후보 표시 2단 라벨** — 종목명→스캔전략(1차·어떤 검색식이 뽑았나)→유력 진입전략(2차·지지선터치/추세선
(빗각)/돌파/리테스트 대기). 진입 계획(레벨 타임프레임 일봉/4h/1h·대기방식)은 **스캔→진입 정합 매트릭스**로
스캔 전략에 조건부(돌파 후보를 4h 지지선 대기로 보내는 일률 금지). MASTER §0 2행·§4-D3·trade/strategy
DESIGN.md D3(2단 라벨+매트릭스)·trade/levels DESIGN.md(멀티TF 1급·소비TF는 매트릭스 소관) 등재. S3 구현 계약.
**다음**: ①S1 커널·관측 재설계 이주(신 파일 재작성 기준·KIS_QUOTE_* rate probe·U8 재확인) ②S2 워치리스트
③(병행) 봇 재기동.
─────────────────────────────────────────
**[2026-07-11 attended #2 — 재설계 D1 승인 + S0 뼈대 확정 완료 (trade/ 트리·이주지도 353파일·러너/env 설계)]**
**D1 owner 승인**: "스캐너 프로세스에 계좌키 금지" 프로세스-분리 방화벽 폐지(shadow 모드·live 전환 단순화 우선).
실거래 안전 = trade 프로세스 내 4중 방어(ENABLE_TRADING+CONFIRM 이중게이트·kill_switch·risk 단일 초크포인트·발주
유일 지점)가 전담. **S0 완료(opus coder ×3 병렬 + Fable 판정)**: ①trade/ 트리 골격(폴더 10+DESIGN.md 11 — 입출력
계약·불변식) ②이주지도 `flow_V2/01_S0_skeleton/migration_map.md`(353파일 전수·누락 0·shim 5종 실열람 판별·MOVE 176/
MOVE-BI 26/REWRITE 33/RETIRE 12) ③러너/env 설계(단일 trade 프로세스 데몬 구성·env/trade.env 통합·**shadow→live=env
2줄 flip**·guard 폐기/승계/신설표). **lead 판정 전건 확정**(migration_map §2-b): 주문머신 8종→execute(U1)·thesis_store→
learn(U3·D2 역할분리)·시세 피드→observe+KIS read 1차요소→shared/kis(U7·MASTER §2-A 동기수정)·Q2=live 실계좌 제출
(feedback-two-trading-modes 승계). 코드 이동 0(문서만). result = `flow_V2/01_S0_skeleton/result.md`.
**다음**: ①**S1 커널·관측 이주**(trade/shared+observe+levels — byte-identical 우선·import 재배선·KIS_QUOTE_* rate
probe·U8 실파일 재확인) ②S2 워치리스트 SSOT ③(병행 가능) 봇 재기동+신 랭킹 장전 관측.
─────────────────────────────────────────
**[2026-07-11 attended — ★V3 재설계 캠페인 착수: flow_V2 마스터플랜 (trade/ 단일 파이프라인 + 운영표면 분리)]**
owner 재설계 결정(워치리스트 미기록·감시 합류·등록/제거 기준 부재·전략 억지 배선·대시보드 빈칸 → "크립토처럼
trade/ 내 스캔→트레이드 직결 + discord/telegram/dashboard 분리. 설계=Fable·구현=opus 서브"). 자료조사 3트랙
병렬(opus researcher: ①V3 현행 구조 ②통점 근본원인 ③CRYPTO_PROJECT 참조) → Fable 설계 종합 → **flow_V2/
신설(README.md 캠페인 규율 + 00_MASTER_PLAN.md 설계 SSOT)**. 코드 무접촉(문서만).
**확정 사실(조사)**: ①이원화는 껍데기 3곳만 잔존(env guard·진입점·shared/candidates 파일경계 — v3_trader/main.py
부재·로직은 engine/ 통합 완료) ②워치리스트는 341건 영속 실재하나 대시보드 미소싱·on-demand 미기록·universe
seed 역배선 부재·수동 등록/제거 0건 ③빈칸 상류=playbook 엔진별 하드코딩 태그가 랭킹과 어긋남(vote-only 다수)
④크립토=단일 프로세스+시나리오 큐 in-process+대시보드 JSON export 디커플(단 크립토 trade/ 트리는 골격만).
**설계 핵심(D1~D5)**: D1 단일 프로세스+방화벽 재정의(주문능력=trade 1곳 4중 방어·운영표면 무키 — **★owner
승인 게이트**) · D2 워치리스트 1급 큐레이션 SSOT(등록=질게이트+수동/제거=invalidation·stale·수동/universe
seed/직독) · D3 전략 결정핵 통일(부착 테이블·상위 후보 시나리오 보장) · D4 표면 export 디커플 · D5 data/ 4계층
crash-only. 로드맵 S0(뼈대·승인)~S7(청산·shadow 재가동), S2·S3(owner 통점)를 S4(order-path 수술) 앞 배치.
**다음**: ①owner D1 방화벽 재정의 승인 → S0 착수(trade/ 트리·이주 지도 전수 매핑) ②S0 완료 후 S1 커널·관측
이주 ③(병행 가능·기존) 봇 재기동+신 랭킹 장전 관측.
─────────────────────────────────────────
**[2026-07-10 attended — 랭킹 코어 prior-first 배선: 質·타이밍 결합 (알파-살 R1·대표님 지적 근본해소)]**
대표님 지적("family 또 빈칸·이론값 채워라") 근본조사 → **랭킹이 scout_score 단독이고 day/swing 質(이론 prior
산출)이 정렬 미배선·inert**임을 확인(measure-first 잔재·flow/04 plan "표본 2~3주 게이트"가 원흉·내가 반복 미룸).
자료조사 이중트랙(내부 배선지형·KR family 이론 prior 문헌) → 구현 → v3-quant 검수 → S2 수정.
**완료·미커밋**:
①**質·타이밍 결합 배선**(candidate_ranker._apply_profile_scores): context_score(정렬키)=質(day/swing
available-mean·research.md §3~4 이론 prior)·타이밍(scout) equal-weight 결합(각 횡단면 rank pct). **이제 이론
prior가 실제 랭킹 순위 변경**(종전 inert 해소). aggregate family_scores(8-family)는 owner D1대로 raw_factors
채널 우회(억지 안 채움·통로 결함). selection_policy scout_score_v0→quality_scout_v1(reject cohort 분리). 표본게이트 폐기.
②**S2 수정**(검수 발견·reversion_band 밴드밖 0→None absent): available-mean이 직교전략(reversion↔momentum)을
평균해 **돌파 리더를 "reversion 셋업 아니라서" 34점 강등**하던 것(대표님 철학 위반) 근본해소 — 밴드밖=absent라
momentum/trend family만으로 質. falling knife 위험은 REVERSAL_CONFIRMED·risk family가 별도 커버.
③drift-guard 재작성(s3b4/b5/b7이 "質이 정렬 결정"[UPTREND>DOWNTREND] 실검증·tautological assert 제거).
**검수 v3-quant PASS**(계약 6항: 결합식 curve-fit0·이중계상0·fail-soft·reject 재키잉·prior 근거·drift-guard 정직)·
S2/S3-1 반영. 검증 9386 passed·ruff clean. self-reviewed, no cross-model(scanner-side·Grok 라이브 점화 시 예약).
**잔여위험(flow/04 plan 등재)**: ①sleeve 완전 독립 랭킹(day/swing 안 섞음·검수 권고②·별도 트랙) ②rank-IC 정책-era
해석(S3-4) ③shadow momentum vs reversion net-R 실측(S2 편향 정직화) ④orb_vol↔RVOL mild 이중가중(S3-3) ⑤봇 재기동.
**다음**: ①봇 재기동+장전 관측(신 랭킹·質 반영 후보 순위) ②sleeve 독립 랭킹 검토(owner) ③검색식 cohort forward
edge(SEPA/MEGA/변종·프리마켓-데일리) ④B-1 슬라이스2·②-s2 컷오버.
─────────────────────────────────────────
**[2026-07-10 attended — MEGA_MULTIDAY 완화 변종 2 (측정축) + flow-upgrades 브랜치 처리]**
검색식 변종 2개 추가(브랜치 screener_design.md:52 명세·measure-first "엄격 vs 완화" forward edge 비교). MEGA_MULTIDAY 무변경.
①**SCREENER_MEGA_MULTIDAY_NEAR**(상방게이트 완화 — LIMIT_UP_NEAR 허용·near-limit 러너 포착) ②**SCREENER_MEGA_MULTIDAY_
TEMPLATE_NEAR**(추세게이트 완화 — TREND_TEMPLATE_NEAR 허용). 공통 4게이트 `_mega_shared_gates` 헬퍼 추출(matches_mega_
multiday 거동보존·AND 결합법칙 byte-equivalent). 둘 다 import 상수·MEGA ⊂ 각 변종(포함관계)·변종끼리 직교. SCREENER_TAGS
3→5·PER_STOCK 70→72·테스트 변종 5. **v3-quant PASS S0~2 0**(계약 6항: 리팩터 거동보존·완화 직교·명세 일치·포함관계·
trade-inert·사문아님[limit 버킷 상호배타라 실재 후보군 추가 포착]). 검증 9386 passed·ruff clean. self-reviewed, no cross-model.
**③flow-upgrades 브랜치 최종 스캔**: 완성 검색식 3종(SWING_QUALITY·MEGA_MULTIDAY·SEPA/trend_template) **전부 main 이식 완료**.
미완성 3종(LIMIT_UP_IMMINENT·DAY_SCALP·THEME_LEADER)=브랜치서도 under-constrained/intraday-gated/blocked → 별도 설계 트랙.
**처리 완료**(owner 승인 "설계문서 이식 후 삭제"): `screener_design.md`→`flow/01_discovery/screener_design.md` verbatim 이식
(아카이브 헤더+경로 stale 경고 — 브랜치 pipeline/screener_runner.py 서술은 main engine/ranking과 불일치 명시)·**feat/flow-upgrades
브랜치 삭제**. 브랜치 72→4(preserve×2·wip-botched만 잔존·재구현 참조 종료).
**잔여위험**: S3(세 cohort 포함관계 → 엄격 매칭 후보 3태그 동시부착 → forward edge 해석 시 완화 순효과는 disjoint 분해
필요·family 승격 시 이중계상 위험. 현재 family={}라 무해 → shadow 관측/승격 트랙 귀속).
**다음**: ①shadow 관측(SEPA_STAGE2·MEGA_MULTIDAY·변종 cohort forward edge·프리마켓-데일리 모집단·disjoint 분해)
②검색식 레이어 미완성 3종(LIMIT_UP_IMMINENT·DAY_SCALP=intraday gated·THEME_LEADER=theme_cluster 배선 선결) 별도 트랙
③(기존) B-1 슬라이스2·②-s2 컷오버·heat cap.
─────────────────────────────────────────
**[2026-07-10 attended — candidate_loader C6 expiry hermeticity 버그 근본수정 (슬라이스3 잔여① 해소)]**
슬라이스3 세션서 발견한 date-bug(KST 자정 이후 candidate_loader 12 테스트 EXPIRED 실패) 근본조사·수정.
**근본원인(원칙 I·backward trace)**: loader 만료검사 **hermeticity 비대칭** — `load_report`는 `today` 주입받아
C5(trading_date)를 결정론화하나, C6 만료검사 `is_expired(cf.expires_at)`는 clock 미주입→wall-clock. `is_expired`는
이미 now 주입 지원(order_loop:5249·observe_loop:1720이 loop clock 주입)인데 **loader만 누락**. fixture는
`candidate_expires_at("2026-05-29", 999h)=07-09T15:00Z` 절대시각을 미래로 가정한 time-bomb(wall-clock이 그 시각 지나며 발화).
**수정(옵션1 근본·거동보존)**: `load_report`/`_classify`에 `now` 파라미터 추가(default None=wall-clock)→is_expired 전달.
프로덕션 호출부(main.py:105·observe_loop:1834) now 미전달→**byte-identical**. 테스트 21곳 결정론 `now=_NOW` 주입 +
now=None wall-clock 경로 커버 1(2000-01-01 영원과거).
**검수 v3-safety MERGE-OK**: 불변식 5/5(프로덕션 byte-identical·fail-safe 보존·order-path 완화0방향·근본원인 정확·
테스트 정합)·**S0~S2 0**. S3(now=None 경로 loader테스트 공백)→커버 테스트 추가로 해소. Grok 미소환(거동보존 저위험
권고). self-reviewed, no cross-model.
검증: candidate_loader **12fail→25pass** · 전체 **9381 passed** · ruff clean.
**다음**: ①shadow 관측=SEPA_STAGE2·MEGA_MULTIDAY cohort forward edge(프리마켓-데일리 eligible 모집단) ②검색식 변종
(MEGA_MULTIDAY_NEAR·TEMPLATE_NEAR — 브랜치 미구현·owner 판단) ③flow-upgrades 브랜치 잔여 처리 ④(기존) B-1 슬라이스2·
②-s2 컷오버·heat cap.
─────────────────────────────────────────
**[2026-07-10 attended — 검색식 레이어 슬라이스3(MEGA_MULTIDAY) + 완전 SEPA-8 조합 완성]**
슬라이스2 producer(TREND_TEMPLATE_*) 위에 screener 조합 2개 추가(screeners.py 얇은 태그 조합·slice1 SWING_QUALITY 동형).
자료조사(브랜치 MEGA 명세·태그 가용성) 1기 → 원칙A 태그 8종 producer 직접 대조 → 구현 → v3-quant 적대검수 MERGE-OK.
**완료·미커밋(이 블록 직후 커밋 예정)**:
①**MEGA_MULTIDAY**(`SCREENER_MEGA_MULTIDAY` — 브랜치 `feat/flow-upgrades:mega_multiday.py` byte-identical 6게이트 AND·
내부 OR): `TREND_TEMPLATE_PASS ∧ (VCP∨MOMENTUM_52W) ∧ (VOLUME_DRYUP∨VOLUME_MONEY_SURGE) ∧ RS_LEADER ∧
(LIMIT_UP_FAR∨MID) ∧ (OVERHEAD_CLEAR∨LIGHT)` = "며칠 크게 갈 강세"(SEPA성숙+베이스돌파+거래량+RS+상방여유+천장비혼잡).
②**완전 SEPA-8**(`SCREENER_SEPA_STAGE2` = `TREND_TEMPLATE_PASS ∧ RS_LEADER` — 슬라이스2 가격구조 7기준 + RS #8[RS≥80]).
③배선: screeners.py `_SCREENERS` 2행 추가(SCREENER_TAGS 1→3 자동 파생)·candidate_ranker/signal_unit_registry 무접촉
(자동 관통). 리터럴 3종(VCP·MOMENTUM_52W·VOLUME_MONEY_SURGE)=registry 튜플 멤버십 transitive drift-guard(import 상수 5종).
④테스트: SEPA 5 + MEGA 9 = 14 신규(내부 OR 대체·NEAR/HEAVY 배제·포함관계·drift-guard). test_signal_unit_registry
카운트 갱신(PER_STOCK 68→70). **screener 34 pass·ruff clean.**
⑤v3-quant 적대검수 **MERGE-OK**: 계약 5항(조합로직·태그8/8정확·trade-inert 구조증명·포함관계 무해·커버리지 사문아님)
전부 통과·**S0~S2 결함 0**. S3-a(주석경로 축약=cosmetic·slice1/2 일관)·S3-b(프리마켓-데일리 scoping 정직표기)=조치불필요/
잔여위험. self-reviewed, no cross-model(scanner-side 저위험·Grok 고위험 예약 미소환).
**⚠️ 발견(내 변경 무관·별도 트랙) = candidate_loader date-bug**: `tests/unit/test_candidate_loader.py` 12개가
`RejectReason.EXPIRED`로 실패 — 근본원인=candidate 만료 판정이 **벽시계 now 의존**, UTC 15:00(=KST 07-10 자정) 경계 넘어
fixture 만료시각이 과거화. **stash 격리로 내 ①② 변경과 무관 확인**(slice2 커밋 9366 pass였던 게 날짜만 롤오버돼 실패).
프로덕션 expiry 로직인지 테스트 fixture 결함인지 별도 조사 필요.
**다음**: ①**candidate_loader date-bug 근본조사·수정**(별도 세션·프로덕션 expiry vs fixture 판정·KST/UTF 자정 경계 hermeticity)
②shadow 관측=SEPA_STAGE2·MEGA_MULTIDAY cohort forward edge(프리마켓-데일리 eligible 모집단 내 tagged vs untagged·
SWING_QUALITY와 동일 측정 사이클) ③검색식 레이어 추가 변종(MEGA_MULTIDAY_NEAR·TEMPLATE_NEAR — 브랜치 미구현·owner 판단)
④flow-upgrades 브랜치 잔여 처리(슬라이스 완주 후) ⑤(기존 잔여) B-1 슬라이스2·②-s2 컷오버·heat cap.
**잔여위험(귀속)**: S3-b(cohort 프리마켓-데일리 scoping → forward edge 판독 시 모집단 명시·②shadow 트랙)·candidate_loader
date-bug(①별도 조사 트랙).
─────────────────────────────────────────
**[2026-07-09 attended #3 — flow-upgrades 재구현 슬라이스2: Minervini Trend Template(SEPA 7기준) producer 신설]**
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
~35 실패·별도 task chip). self-reviewed, no cross-model.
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
