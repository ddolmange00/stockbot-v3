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

현재: **[2026-07-13 (attended) — ★U5 코어(오프라인) 완료: 미장 주문경로 OSM·클라이언트·reconciler·churn (owner "다 해보자 차근차근 정확하게·안되면 opus")]**
**정리 선행**: ①API 키 = V3 env 에 데이터공급자 10종+KIS 이미 채워짐(V2 마이그레이션 불필요·값 미출력
실측)·미발급=Alpaca/USD_KRW ②V2/V2_1/backup 391M 삭제(휴지통·U5 급소 2건 docs/reference 수확 후).
**U5 실전 주문 계약 1차출처 확정**(open-trading-api byte 검증 — us_flow/execute/research.md §2): TR
TTTT1002U/1006U·OVRS_EXCG_CD 주문계 NASD/NYSE/AMEX·매수 ORD_DVSN 00/32/34(시장가 매수 부재=limit-only
정합)·hashkey 미사용·rt_cd=0=접수≠체결·ccnl ft_ccld_qty=체결진실. 정정 1건=모의 매도 TR 자기모순 미확인.
**U5 ✅구현**(us_trade/execute·전부 미러 — KR 라이브 안전코어 무접촉): us_order_state(PENDING 합법
OSM·PENDING_SUBMIT→FILL 직행 전이 부재로 postmortem -15.9% 오인 구조차단·overfill/UNKNOWN blocking/
fail-safe)·us_kis_order_client(4중 게이트 KR 미러·§2 body verbatim·발주 재시도 금지·ODNO fail-closed·
us_tick 매수내림/매도올림)·us_order_query(nccs/ccnl 파서·KIS error=raise)·us_fill_reconcile(ccnl 델타
멱등·lost-ack 복구·불일치=UNKNOWN 동결)·us_order_churn(멱등키+rate cap). **검수 safety-auditor
MERGE-OK**(오프라인 게이트·콜러 0=실피해 경로 부재) — F1 sub-$1 포맷 즉시수정·F3 org_no 정합화·F4
latent 등재. 신규 테스트 78. verdict=`self-reviewed, no cross-model`(Grok=라이브 점화 직전 예약).
검증: **전체 pytest 10322 passed·2 skipped·ruff clean·KR 무접촉**.
**U5 잔여(라이브 점화 게이트·비타협)**: ①러너 통합(OSM+client+reconciler 배선·daily-loss auto-kill·
F4 cum 정합)·②Grok 모델-독립 교차·③점화 체크리스트 US판·④실계좌 probe P-U5-1~5(rt_cd=0→ccnl 지연·
부분체결·LOC·rate·EXCD 코드 불일치)·⑤owner ENABLE_TRADING 게이트. **오프라인까진 완성·라이브는 전부
게이트 뒤.**
**남은 프로그램(owner "다 해보자")**: U4b(분봉 fill 상향·ORB 시드)·레짐 v1(SPY/QQQ ETF)·표면 2종
(discord 무키 브리핑/검색/포지션/스캔알림/추천 + telegram 자동매매 알림)·launchd 야간·대시보드 shadow
패널. **다음 세션/Opus 이어받기 지점 = 이 목록**(각 us_flow 계층 research/plan 규약).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — ★U4 완료: 미장 shadow 매매 v1 (owner "미장 매매 구축 이어서 진행")]**
**실사 반증이 슬라이스를 재기준**(researcher·lead 대조): 킥오프 "ShadowBook 재사용(tick_fn 주입)" =
존재하지 않는 seam(grep 0건·코어 8계층+kr_tick/cost_model 결합 = 경계 양립 불가) → **US 미러 신설**.
"tranche_plan·risk_sizer 순수" = 실증 → **trade/shared/quant 승격**(git mv 순수 이동·43참조 일괄·
KR/US 불변식[anti-martingale·1R] 단일 SSOT — quant 검수 diff 본문 0 실증). entry_decider 순수 주장 =
FALSE·risk_sizer "FX 참조율" = KR tier 상수(오해 정정). plan.md §1 반증 주석 등재.
**U4 ✅구현**(us_trade/{strategy,entry,manage,infra} + tests 31): us_catalog(시드 3종 — S01 gap·S04
volume surge·S02 52w pullback = 데이터 가용 honest gate·ORB/PEAD 제외·playbook 어휘 shared 재사용 =
KR pin 무접촉)·us_scenario(널널한 1차+계획 2차 사다리[shared build_tranche_plan]·구조 stop·1R·us_tick·
honest gap 6종)·us_shadow_book(touch-fill[낙관 편향 P-U4-1 문서화]·stop=관측 last/target=지정가 보수
비대칭·SL raise-only·plan invalidation 선행·crash-only)·us_trade_journal(shared TradeEvent — **KR 리더
round-trip 실계약 테스트** 통과·data/us/ledger/counterfactual)·us_shadow_runner(--once/--loop·오늘
trading_date 등록 게이트). **검수 2렌즈 병렬**: quant-reviewer FIX-FIRST(S2 시간외 leg 체결) →
**fills_enabled 세션 플래그로 즉시 해소** · strategy-reviewer(F1 S0 포트폴리오 거버너 부재 → **gross
100%/at-risk 2% cap 즉시 배선**·F4 거래정지 생존편향 sink → **stale 강제청산+DATA_STALE 태깅**·F5 gap
시드 무효화 센서 어긋남 → **stop anchor=prior_high 정합**·F2/F3/F6/L1/L2 = research §5 P-U4-4~8 등재 +
**U5 라이브 hard gate 신설**[전역 plan §6-6 — 현금/BP 원장 없이 실자본 금지]). 검수 pin 테스트 4 동반.
verdict = `self-reviewed, no cross-model`(shadow/측정-측·Grok 비예약 — net-R 편향 검증은 U6 체크리스트
귀속). 문서 = us_flow/entry/{research,plan,README} 3종 신설.
검증: **전체 pytest 10278 passed·2 skipped·실패 0·ruff clean**·KR 승격 = 순수 이동 실증.
**다음**: ①(평일) 봇 재가동 + **미장 야간 사이클 첫 가동**(저녁 us_scan → us_shadow_runner --loop 관측)
②U4b(분봉 fill 상향 — P-U3-4/P-U4-1) 또는 U5 주문경로(hard gate 3종 선결) ③owner: Alpaca(probe ④).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — 대시보드 S7: 전략 카드 + 섹터 우세 + 국장/미장 페이지 분리 (owner "진행하자"+"국장/미장 딱 분류")]**
**owner 질문("표면 3종 마무리?")로 표면화**: KR 표면 3종 = 재설계 S6 완료(실확인만 평일 게이트)·US 표면 =
미배선(계획 미등재 gap → us_flow/plan.md §5 등재). 이어 owner 지시로 S7 슬라이스 실행.
**①전략별 후보 카드**(국장 탭): 검색식별 박스 — primary(scan_strategy) 1곳 배치·나머지 +N 뱃지·**발화 0
전략도 회색 카드**(배치2 발화율 관측 표면). 데이터 = surface 스냅샷 candidates.items(신규 화이트리스트
투영: 2단 라벨·types·style·sector_rs_flag) + strategy_vocab(SSOT = screeners.SCREENER_TAGS 15종 파생).
**②섹터 우세**: 후보 섹터 정합 스택바(SECTOR_LEADING/LAGGING 태그 조성) + 섹터별 RS 센터-제로 바 보드 —
스캐너가 매 스캔 계산 후 버리던 per-sector RS 맵을 **producer 영속**(scan_runner fail-soft 1지점 →
`sector_rs_snapshot_{market}.json` sector_rs.v1) → surface 스냅샷 sector_rs 섹션 → 대시보드 재계산 0.
**③국장/미장 페이지 분리**: 스톡 탭 리네임(국장 3종) + 🇺🇸 미장 관측 탭 신설 — UsObserveReader(U3 산출
US_*.json 최신 직독·/api/us/scan·offline-honest)·타입별 카드(미장 라벨은 U4 시드 소관) + 전체 랭킹 표.
**검수**: code-reviewer **MERGE-OK**(S0~S2 0) — S3(예외 폭 계약 불일치)+latent L1(스냅샷 시장 미분리
last-writer-wins)+NIT 2 = **전부 즉시 수정**(except Exception 계약 일치·market 네임스페이스 producer/
consumer 대칭·esc/정렬 tiebreak). verdict = `self-reviewed, no cross-model`(관측/표시-측). 신규 테스트 10.
검증: **전체 pytest 10247 passed·2 skipped·실패 0·ruff clean** + 실데이터 렌더 스모크(KR items 38·
vocab 15·섹터 플래그/한글명 조인 작동·US 후보 25 = TD/JNJ/CSCO/AAPL…). 라벨·섹터 보드 실채움은 평일
재가동 첫 스캔부터(구 스냅샷은 정직 문구 폴백).
**다음**: ①U4(미장 shadow 매매) ②(평일) 봇 재가동 — 배치2 발화율(전략 카드로 실관측)·주입 랭킹 diff·
US 장중 스캔(P-U3-6)·섹터 RS 스냅샷 첫 생성 확인 ③owner: Alpaca 가입(probe ④).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — ★U3 완료: 미장 스캐너 v1 (owner "U3 진행하자" — 유니버스→gate→scout→후보 쓰기 + 라이브 실측 스모크)]**
**선결 probe 실측 해소(read-only·scripts/probe_kis_us_pagination.py)**: P-U2-1(일봉 = **BYMD 자체가
커서**·경계 포함 중복 1행 → date-dedupe / 분봉 = NEXT="1"+KEYB[**ET축**·最古봉−nmin] 공식 legacy 정답지
실측 일치·KST축 커서는 오배치)·P-U2-2(rate = US-only 30콜@33/s 거절 7 vs KR/US 교차@50/s 거절 3 —
완전 합산 아닌 정황·설계는 보수적 합산 가정 유지). **자료조사 2트랙**: 외부(open-trading-api verbatim —
조건검색 HHDFS76410000·순위 TR 9종·분봉 연속조회 정답지) + 내부(researcher — 퍼널 로직 전부 FORBIDDEN
네임스페이스 = 미러 신설·candidate.v1/atomic_json/provenance/market_trading_date 재사용·BarData.market_
cap_krw 오염 함정 식별). **라이브 실측 3건이 설계를 뒤집음**: ①조건검색 = 서버 100행 캡·**가격 내림차순**
정렬(유동성 소스 불가) → **거래대금순위 HHDFS76320010 = 유니버스 주축**(top~100/거래소) 재설계 ②단위
교차 확정(avol==tamt=USD·valx=천USD — SNDK 동일값) ③1차 스캔 상위 = ETF 도배(SGOV T-bill이 저변동
랭크 100으로 1위 = 계통 편향) → ename 토큰 펀드 제외(기본 on·IVZ 오탐 1건 수용 문서화). **U3 ✅구현**
(us_trade/observe + infra): kis_us_screener(2TR·단위 정규화·crec/trec 절단 표면화)·fetch_us_daily_bars_
paged(BYMD 커서·no-progress 중단)·us_universe(2축 합집합·펀드 제외·turnover-desc cut)·us_gates(look-
ahead 절단·L3 무결성 전수·$1+ADV20)·us_scout(모멘텀12-1 위험조정·RVOL20·52w근접[모멘텀 confluence]·
저변동126·gap → demeaned-rank·ordinal prior 강2/중1/보조0.5·**absent=중립 무벌점**)·us_candidate_writer
(candidate.v1 재사용·mcap_krw 미주입·쓰기직전 parse round-trip·expires ET20:00)·us_scan+us_scan_runner
(퍼널 카운트 1급·US_SCAN_* env). **라이브 스모크 2회**: universe 390→deep 150→quality 148→typed 65→
후보 25 **전부 개별주**(TD/JNJ/CSCO/AAPL/GOOG/NVDA…)·US_CLOSE_2026-07-12.json 스키마 round-trip 통과.
**검수**: quant-reviewer **MERGE-OK**(S0~S2 0·산술 probe 전량 통과·look-ahead 이중 방어 실증). findings
#1 중복로그·#2 excd="?" 정크핀·#3 top_n 컷 미카운트 = **즉시 수정+pin 테스트**. latent U3-L1(gap as-of
→U-learn)·L3(ename 소실→U4)·L4(중립50 모호→U4) = observe/research.md §6 귀속. verdict = `self-reviewed,
no cross-model`(scanner-측·Grok 비예약). 신규 테스트 71.
검증: **전체 pytest 10236 passed·2 skipped·실패 0·ruff clean·KR trade/ diff 0**.
**다음**: ①U4(shadow 매매 — ShadowBook 재사용·UsCostModel 주입·US 진입전략 시드 + 분봉 pagination
병합기[P-U3-4]·USD 시총 스키마 확장[P-U3-3]) ②(평일) 봇 재가동 — 배치2 발화율·주입 랭킹 diff + **US 장중
스캔 실관측(P-U3-6·스크리닝 TR 재확정)** ③owner 액션: Alpaca 가입(probe ④).
─────────────────────────────────────────
현재: **[2026-07-12 (attended) — ★U2 완료: 미장 데이터/캘린더 (owner "U2 진행하자" — us_flow/observe 사이클 완주)]**
**자료조사 2트랙 병렬**: 외부(NYSE 캘린더 = 100% 규칙 계산 가능 판정 — Rule 7.2 관측[토→전금·일→익월]·
New Year's 토 미관측 특례[nyse.com 2028 각주+선례 4건]·computus Good Friday·단축장 3조건[BF 무조건·
7/3·12/24 월~목만]·2026/2027/2028 공표치 = V2 테이블과 독립 2소스 전 항목 일치) + 내부(researcher —
V2 캘린더 = 정적테이블 지뢰[미커버 연도 = 빈 셋 → 전 평일 개장 오판]라 데이터만 재사용·KIS query seam
TR-agnostic 재사용·TraderEnvGuard US 충돌 없음 본문 확인). **해외 3TR 공식 verbatim 재확정**(open-
trading-api 직접 fetch): 현재가 HHDFS00000300 output 11필드(rsym~ordy)·일봉 76240000 output2 xymd/
clos·분봉 76950200 xymd/xhms(ET축 채택 — V2는 KST축)·**EXCD 시세계 정본 = NAS/NYS/AMS**(V2의 주문계
NASD류 혼용 비승계)·PINC = 전일포함여부(V2 주석 오독 정정). **U2 ✅구현**: us_calendar(커널 4호 —
규칙 캘린더+US_AD_HOC_CLOSURES override+UsTradingCalendar[Protocol 만족+is_early_close_day 가산 =
**§3-b② 선결 해소**])·kis_us_quote_feed(빌더 KR 미러·토큰캐시 KR 공유 = 단일 발급·현재가/일봉/분봉
honest-None/empty·KEYB pagination 미구현 = P-U2-1 probe 대기)·us_market_clock(phase·완료 거래일 —
단축장 13:00 완료 look-ahead 경계). **검수**: quant-reviewer **MERGE-OK**(S0~S2 0·캘린더 2029~2039
독립 계산 반례 공격 전부 방어·KIS 계약 원칙 A 전 대조·토큰캐시 byte-identical 실증). latent 4건 =
L1 즉시 정직화(분봉 partial caveat)·L2~L4 observe/research.md §4 귀속(U3/Protocol 확장). verdict =
`self-reviewed, no cross-model`(데이터/캘린더-측·Grok 비예약). 신규 테스트 35.
검증: **전체 pytest 10165 passed·2 skipped·실패 0·ruff clean·KR 커널 diff 0**.
**다음**: ①U3(스캐너 v1 — US 유니버스·gate·scout·후보 쓰기 + 선결 probe P-U2-1[분봉 KEYB]·P-U2-2
[rate 합산]) ②(평일) 봇 재가동 — 배치2 발화율·주입 랭킹 diff 실관측 ③owner 액션: Alpaca 가입(probe ④).
─────────────────────────────────────────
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
