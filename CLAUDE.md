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

현재: **[2026-07-11 attended — ★V3 재설계 캠페인 착수: flow_V2 마스터플랜 (trade/ 단일 파이프라인 + 운영표면 분리)]**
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
