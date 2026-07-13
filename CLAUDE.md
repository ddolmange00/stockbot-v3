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

현재: **[2026-07-14 (attended·opus) — ★관리 완성기준=코인봇 21결정 + S0 하네스 코어 완성 + 미장 shadow 파탄 진단·데이터 wipe (owner "5개는 §3-K 예시·큰틀은 21결정"·"미장 개판·데이터 지우고 국장부터")]**
**긴 세션 다중 트랙. ①국장 관리 완성기준 확정**: owner가 코인봇 `CRYPTO_PROJECT/flow_V2/06_manage/POSITION_MGMT_REDESIGN.md §8`
**"관리 21결정 전수 동적화"**를 SSOT로 지정 — 내 5레버(불타기·조기익절·조기손절·2차진입·손절끌어올리기)는 그 §3-K 부분집합.
국장 1차 매핑(plan.md §11 확장): ~19결정 관련(#15청산가·#18펀딩비=현물 N/A)·**대부분 "배선 O·정적(conviction 미소비)"**·발견=#11
불타기 conviction게이트無·#12 2차진입 실발화 미추적(FILL에 leg_index/tranche/pyramid 메타 0=미장 holding_seconds와 동류
traceability 결함). 코인봇 방법론(slice별 replay +EV→2-lens→배선, slice1=결정3·4·9·17 +0.0864R)=내 S0 하네스와 동형.
**3차진입 정정**: STATUS 구 승인됨 "C4 미구현"은 stale — BACKLOG 진실=C4a 3-leg **구현완료(2026-07-12·28테스트)**. 단 실발화는
점화게이트 귀속(미검증). **②S0 manage-resim 하네스 코어 완성**(`trade/learn/measurement/manage_resim.py`·순수 resim·12 TDD·
실 manage+Position기하+D2비용 재사용·규약 adverse-first/gap=bar.open/bar당 불타기1회). 커밋 `792c8fd`. **③미장 대시보드 매매
패널 신설**(coder·`us_shadow_perf_reader.py`·경계준수·offline-honest·커밋 792c8fd) + 구 대시보드 2인스턴스(py3.9 stray) 정리·
3.11 단일 재기동(9101). **④미장 shadow 파탄 진단**: PLSM 1종목 10회 판박이 재진입(진입$7.67·−47%스탑·−1R ×10 = −$4837 적자
거의 전부). 근본=**us_trade가 국장 프로세스를 재구현(이원화)해 안전장치 누락** — us_shadow_book이 PositionManager.manage 미사용
(grep 0)·재진입 가드無·평단 동결(capture_price 재사용)·보유시간 null·스탑 −47%(KR §0 스탑병 동형). **owner 원칙=[[feedback-shared-trading-process-20260714]]**
(매매프로세스 시장무관 공유·데이터만 차이). **미장 러너 OFF·data/us/ 전부 wipe(휴지통)·통합fix=국장 마무리 후 backlog.**
**검증**: 전체 pytest 실패 0·ruff clean·경계 PASS·KR 무변경. verdict=`self-reviewed, no cross-model`.
**다음(국장 우선·fresh 세션)**: **국장 21결정 검증 커버리지 맵**(각 결정 file:line·정적/동적 판정 verified) → ❌/⚠️ gap을 conviction
엔진으로 동적화(S0 하네스 slice별 replay +EV 검증 선행·2-lens·§7-9②전면교체) → #11 conviction게이트·#12 leg 메타 태깅+실발화 검증 우선.
**운영 정리 필요**: 봇 ad-hoc detached 금지·전부 restart_bot.sh PID관리(off-스위치 `--stop`/`sweep`). 도는 봇=66999 KR러너·58353 discord·77659 대시보드.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★U3c 섹터-RS family 배선 완료 + market_cap 관통 (owner "창의 아이디어 승인·남은 위험 처리·다음 작업 이어가")]**
**소스 판정(앞 커서) 이어받아 구현.** 신설/변경 6: ①`us_sector_provider.py`(NASDAQ 스크리너 download fetch/same-day캐시/
파싱·클래스주 `/`→`.` 정규화·blank 섹터 격리·marketCap[빈/0→None]·counts 가드·NASDAQ 12 taxonomy SSOT) ②`sector_rs.py`
**순수엔진 승격**(`trade/observe/market_context/`→`trade/shared/quant/` — us_trade 레이어경계[kernel-only] 준수·git mv R100
0-diff·KR 무변경·7 importer 일괄) ③`us_scout` sector_rs family prior 배선(FAMILY_WEIGHTS=1.0[중·AMP 2013]·이미 0-100
직접 fold·context+swing·**sector 없으면 byte-identical**) ④`us_scan` fail-soft load_sectors·`_return_pct_nday`(21일·완료봉)·
market_cap_usd 관통 ⑤`candidate_schema.market_cap_usd`(additive·통화명시·omit=KR byte불변·**P-U3-3 해소**) ⑥러너 주입.
**창의(owner 승인)**: 스크리너가 sector와 함께 주는 marketCap을 후보파일 각인 → 향후 시총-버킷 유동성/사이징 게이트 무료 개통.
**대형주 편향 완화 메커니즘 라이브 실증**: 강섹터(Energy) 극소형주 GBR = 메가캡 XOM 동일 sector_rs_pctile=100(직교 축이
소형주 동등 부양). **검수 quant-reviewer MERGE-OK**(S0/1/2=0·look-ahead REFUTED·이중정규화 REFUTED·fail-soft byte-identical
확인). **S3 2건 즉시 수정**: S3-1(pctile 발화 임계를 엔진 min_sectors_for_rank=3에 정렬·섹터<3 미발화·§3-J 결합제거)·
S3-2(paths.py 옛경로 주석). 테스트 +26·**전체 pytest 10399 passed·2 skipped·0 fail·ruff clean·러너 dry-run 정상**.
verdict=`self-reviewed, no cross-model`(scanner-side). sector_rs 가중=shadow net-R 실측 전까지 prior(미검증 edge).
**다음(별도 세션)**: ①**불타기 conviction**(exit_forecast 엔진 청산→승자선별 재타깃·"강섹터×승자"=이 sector_rs를 add 신호로
소비·대량표본 검증 후 배선) ②US sector_rs 스냅샷 export(대시보드 S7) ③평일 shadow 커토버로 sector_rs prior 보정(owner 게이트).
잔여=plan §U3c 잔여위험 (a)~(e)·R-U3b-1~4. **커밋 예정(main)**.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★U3c 섹터-RS 매핑 소스 판정 확정 + 설계 잠금 (제1 관문 완결 · owner "섹터 매핑 소스 판정=착수 제1 관문·진행하자")]**
**게이트 = 소스 판정(구현 아님).** 3트랙 자료조사 병렬(내부 researcher[KR sector_rs 인프라·US 펀넬 지형 file:line] +
외부 investigate[GICS/yfinance/스크리너/SIC 실사] + 직접 라이브 probe) → **적대 교차검증까지 수렴**.
**★판정 = NASDAQ 스크리너 download API** (`api.nasdaq.com/api/screener/stocks?download=true`) — 라이브 실측(2회 독립
0.46s/1.8s): **1콜·7018행·sector+industry+marketCap 동시 공급**·커버리지 89.8%(blank 10.2%=워런트/우선주/SPAC=이미
필터되는 비보통주)·12섹터·무료·무키·동일 nasdaq.com 소스계열. **결정적**: US 펀넬이 없는 load-bearing 필드(sector**와**
market_cap) 둘 다 한 콜로 공급 = KR pykrx "single authed call" 이점 재현. **기각**: yfinance `.info`(422~970ms/종목→콜드
49분~1.9h·429 rate-limit·벌크 우회 전부 부적합 → 갭필 폴백만)·정적 GICS CSV(지수 구성종목만)·SEC SIC(제조공정 기준·
GICS 크로스워크 없음)·FMP(250콜/일). **재사용성**: `sector_rs.py` RS엔진=순수·통화중립 완전 재사용(`SectorMemberReturn`만
조립)·`krx_sector.py`+pykrx provider=US 재사용 불가(신규 provider 필요)·현 US 펀넬엔 sector·cap 둘 다 0.
**설계 잠금**(`us_flow/observe/plan.md §U3c` 박제): ①신규 `us_sector_provider.py`(스크리너 fetch/same-day캐시/파싱·
blank="Unknown" 격리·counts 표면화 가드) ②taxonomy SSOT=NASDAQ 12섹터 1개 못박기(§3-J 혼용차단) ③삽입=quality/liquidity
루프 직후·score_cross_section 직전 US SectorRsLookup 1회 구성 ④랭킹=sector-momentum 문헌 prior로 family 즉시 채움(빈칸
금지·[[feedback-prior-first-not-defer]]·정책급→오프라인 검증 선행) ⑤불타기 conviction 축 주입("강섹터×승자"=피라미드 add).
**검증**: 코드 무변경(판정+설계 문서만)·라이브 probe 실측 인용·`self-reviewed, no cross-model`(scanner-side).
**다음 슬라이스(별도 세션)**: ①`us_sector_provider.py` 빌드(read-only 데이터 plumbing·비정책급·pytest 동반) →
②펀넬 삽입 + family prior 배선(정책급 → 백테·2-lens REFUTE 오프라인 검증 선행) → ③불타기 conviction 재타깃 병행.
잔여 위험=plan §U3c 잔여 위험 (a)~(e) 전부 귀속 등록됨.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★미장 전-유니버스 스캔 전면교체 완료: NASDAQ 상장파일 + yfinance 벌크 → 전종목 스캔 (owner "전-유니버스 US 스캔 빌드·나스닥 전종목·KR 방식 접목·진행하자")]**
**배경**: 미장 스캔이 KIS 거래대금순위 top-slice(오늘 57행·정규장 ~390)에 갇혀 breadth 부재였음(전 세션 진단). §7-9②
전면교체·§7-8③ 펀넬 무변경 재사용. 이중트랙 자료조사(내부 KR 전-유니버스 패턴 + 외부 NASDAQ파일/yfinance 1차출처) +
라이브 probe 실측(nasdaqlisted 5562·otherlisted 7461·yfinance 1.4.0 벌크 40ms/종목).
**구현(신설 2 + 전면교체 2 + 은퇴 3)**: ①`nasdaq_universe.py`(nasdaqlisted+otherlisted 다운로드/same-day캐시/파싱 —
footer절단·Test/ETF/특수심볼 필터·`.→-` 정규화·counts 표면화·**하드 ETF플래그가 ename 휴리스틱 대체**) ②`yf_bar_provider.py`
(배치 yf.download→DailyBar 어댑터·재시도·silent-drop 표면화·download 주입 offline테스트) ③`us_scan.py` **전면교체**
(run_us_scan DI·펀넬[gate/scout/writer] 무변경 재사용·deep_limit 제거·gap_pct=바에서 계산) ④러너 배선. 은퇴=`us_universe.py`
(build_us_universe 삭제)·`fetch_us_daily_bars_paged`+`_resolve_excd`(제거)+테스트.
**★대량검증(라이브 전종목 1회)**: 13023 raw→**6962 개별주**(ETF 5510 하드분리)→yfinance 6945 반환(17 empty 정직표면화·
failed_batches 0)→quality 6460→**liquidity 2758**→typed 1192→written 25, **348초(5.8분)**. Top=TD/TRP/JNJ/SPG/RY 등
실 강추세 대형주. **핵심 도약**: ctx=96.2가 이제 "상위150 중"이 아니라 **전 시장 2758 유동종목 중 상위 4%**(cross-section
품질 도약). **검수 quant-reviewer**: S0/S1=0·S2 1(flat N>1 fan-out latent)·S3 3(파일덮어씀·EOD타이밍·docstring과장) 전부
수정+pin, 키분기 테스트 추가. look-ahead/prior-first/경계/silent-drop/계약 clean 확인. verdict=`self-reviewed, no cross-model`
(scanner-side). **검증**: 전체 pytest **10373 passed·2 skipped·0 fail·ruff clean·KR diff 0**.
**다음(fresh 세션 — owner 승인 병행)**: ①**불타기 conviction + 섹터-RS 병행**(불타기=exit_forecast 엔진을 청산→승자선별
재타깃·대량표본 검증 후 배선 / 섹터-RS=U3c 시드 승인 = 전-유니버스 횡단면에 sector_rs family 추가로 대형주 편향 완화 + 강섹터×승자
conviction 입력 — 두 트랙 시너지, plan §U3c) ②스탑배치(진입TF·strategy층) ③평일 라이브 shadow 커토버(owner 게이트 — 러너
다음 호출부터 전-유니버스). 잔여=R-U3b-1~4(plan §U3b 귀속·심볼 정규화 잔여·yfinance 신뢰성·EOD 타이밍·CEF/REIT 펀드성 종목). **커밋됨(main)**.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★관리 edge 재발견(청산 아닌 승자/불타기) + 미장 shadow 라이브 + 미장 스캔 유니버스 진단 (owner "대량표본으로·토글금지·전면교체"·"승자쪽"·"미장 접목"·"나스닥 전종목 스캔")]**
**① exit-forecast 소프트청산 = 잘못된 레버(폐기)**: 다요인 4축 청산 설계·구현·safety-auditor(S0~S2=0) 통과했으나
**대량표본 백테스트(2571 trades·스캔후보 63종목×여러 진입점)에서 baseline 대비 −0.062R 열위**(승자 잘림·평균회귀
역edge·exit_thr/MFE/persist 스윕 전패). 7건 replay는 과적합 착시였음. **owner 지적 3건 교정**: measure-first
없이 배선(§7-9② 위반)·토글 설계 금지(전면교체)·대량표본 필수. → **소프트청산 wire-in 되돌림**(baseline 복원·green).
**② 진짜 승자 레버 실측**: 승자트레일 +0.027R·**불타기(pyramid) +0.087R·win% 41.9→51%** = baseline 압도.
크립토 conviction과 동형(승자 타고·불타기). **불타기는 이미 KR M-4로 배선·기본ON**(`PYRAMID_MAX_ADDS`3·shadow
실집행) = KR 관리는 win레버 있음(shadow 표본이 승자청산 미축적이라 안 보였을 뿐). 진짜 손실원인 = **−43% 스탑배치**(strategy층).
exit_forecast 엔진·축(ctx rvol/rsi/vwap/day_hl/regime)·RSI piggyback·caller 배선 = **보존**(불타기 conviction용 재타깃 예정).
**③ 미장 shadow 라이브(오늘밤)**: `us_scan` 저녁 1회 → `US_PREMARKET_2026-07-13.json` 23후보 → `us_shadow_runner --loop`
백그라운드 기동(12 pending·phase 게이트·PID 73860). US 개장(22:30 KST) 후 원장 축적 = KR 방식 shadow 데이터.
**④ 미장 스캔 유니버스 부실 진단(owner)**: 하드코딩 아님이나 universe=**KIS 거래대금순위 top-slice**(전 나스닥 아님·
오늘 57=pre-market 얇음·정규장 ~390). 근본=V3에 **전 유니버스 소스 없음**(U3가 yfinance/Finnhub 버림). Fix 무료 확인:
**NASDAQ 상장파일(5563+otherlisted≈8000) + yfinance 1.4.0 벌크 일봉 → 기본게이트 → 전-유니버스 스캔**(KR 방식 접목).
**검증**: 전체 pytest 10372 passed·2 skipped·ruff clean(되돌림 후). 신규=exit_forecast.py+test(17)·RSI piggyback.
**다음(fresh 세션)**: ①**전-유니버스 US 스캔 빌드**(NASDAQ파일+yfinance→게이트→스캔·대량검증 동반) ②**불타기 conviction**
(exit_forecast 엔진을 청산→승자선별 재타깃·conviction-pyramid vs plain 대량표본 검증 후 배선) ③스탑배치(진입TF·strategy층).
owner 액션: US 정규장 재스캔 관측·불타기 shadow 승자 확인. **커밋됨(main)**·US shadow 러너 백그라운드 유지 중.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus) — ★국장 포지션 관리 전면 업그레이드 *설계* + shadow 성과분석/giveback 완성 (owner "포지션관리 형편없으니 제대로 설계·자료조사 후 종합"·"예시=원리로 행동")]**
**① shadow 성과분석 완성·봇 재기동**: 대시보드 분석 3블록(R분포·월별·전략별)+`giveback_r` 측정(leg1-R 정규화=
대시보드 gross_r byte동일 단위). code-reviewer S0/1/2=0·S3 4건 전부 ground-truth 후 수정(giveback 단위 이원화·
avg_hold 렌더·monthly docstring·실경로 테스트). 봇 3종 재기동(대시보드 py3.11 단일=2인스턴스 이상 해소·discord·
러너 shadow auth_ok) — 중 env/trade.env line1 malformed 크래시(owner 수정). 검증 전체 pytest exit0·ruff clean.
**② replay 캘리브레이션(오프라인)**: 청산 7건(2승5손·**5손 전부 TIME_STOP**) 일봉 MFE 복원(pykrx)+
`PositionManager.manage` 재시뮬 → **arm_r 0.75→0.35 확정**(구제가능 2손 breakeven·2승 구조적 불변). env `ARM_R`
레버 실재. 정직: 일봉 fidelity 한계·7건 과적합 경계.
**★포지션 관리 업그레이드 설계(원리 수준·flow SSOT·4트랙 자료조사+7건 실측 종합)**:
 · **동적 관리** = `flow_V2/manage/plan.md`: 다요인 **exit-forecast**(구조·모멘텀·거래량·레짐 ≤4 무상관축·연속
   가중)로 hold/add/trim/exit를 **판단**(AND게이트 아님·안전 1R/anti-martingale만 하드 clamp). 현 관리 결정면=
   price/rvol/DART/시간뿐=knife-edge → RSI(wilder_rsi piggyback)·레짐(라우팅)·snapshot 무료입력 저비용 4축. 과적합
   방어=축 상한·상관>0.9 배제·shadow-tune. 4축 forecast 실측(승자 홀드/add·흔들기 생존·회복 add·dead money는 time_stop).
 · **진입 스탑** = `flow_V2/strategy/plan_stop_placement.md`: 근본=stop_source가 **일봉 스케일**이라 변동성종목
   −22~43%. **진입시각 30m 전저점=−2~9% 실측** → 스탑TF=진입TF(`detect_swings` 분봉 재호출 재사용). hybrid
   wider-of-two+ATR floor·R:R게이트/1R사이징(기존 배선). **전 후보 분봉**(top-20캡 폐기·arm-time fetch·quote-split키
   1순위/토스 조건부 폴백[order-scope 함정]).
**메타 교훈**([[feedback-example-is-principle-not-target-20260713]]): 예시 point-fix·표본 curve-fit 금지 = 든 이유(원리)로 설계.
**다음 우선순위**: ①env `ARM_R=0.35` A/B 플립은 즉시 가능(owner env 편집) ②슬라이스 착수(M-U/S-U) — **분봉 fetch
rate probe(평일 게이트)가 진입TF 스탑 실현의 제1 관문** ③설계는 오프라인 검증 선행 후 shadow·라이브는 owner 게이트.
─────────────────────────────────────────
현재: **[2026-07-13 (attended·opus 이어받음) — ★U5 러너 통합(완전 미러·오프라인) 완료: 라이브 주문 러너 배선 (owner "STATUS 이어받아 U5 러너 통합부터"·"완전 미러" 선택)]**
**자료조사**: execute 5모듈 인터페이스 실사 + researcher(KR `order_loop.py` 6725줄 배선 지도 — OSM
ephemeral·durability=durable state 소유·equity 분모=실계좌 잔고+anchor 동결·kill_switch 시장중립). 설계
잠금 = `us_flow/execute/plan.md`(신설·계층 문서 규약). owner 게이트 = **완전 미러**(via-negativa: KR 6725줄
복제 아님·US v1 안전 불변식 전부 갖춘 얇은 러너).
**U5 ✅구현**(전부 `prod∧ENABLE_TRADING∧CONFIRM_LIVE` 게이트 뒤·오프라인 발주 0·KR 무접촉):
①`us_trade/infra/us_order_runner.py`(러너 — boot rehydrate[귀속불가=HALT fail-closed]·per-tick
reconcile→assess→exit[always]→entry[gated]·submit 예외=sentinel UNKNOWN freeze[never assume flat]·
daily-loss/DD auto-kill[anchor 분모·durable HWM]·ODNO 키 일원화·합성 stop=marketable limit)
②`us_cash_ledger.py`(현금/BP 원장 §6-6 hard gate — 체결 시 equity 차감·can_afford BP 게이트)
③`us_kill_switch.py`(US kill 미러 — boundary상 trade.risk import 불가) ④OSM `resolve_from_broker`(F4 cum
정합) ⑤`fetch_holdings`(boot 포지션 귀속) ⑥cost model 편측 비용 헬퍼.
**검수 safety-auditor 완료**(order-path 최고강도·deep-review 렌즈+narrow-repro): S2 3건·uncertain 1·
S3 4건. **결정론적 버그 3건 즉시 수정+pin 4**: S2-1(broker 살아있는 UNKNOWN 조기 CANCELLED→naked resting
→ nccs 재확인 후 재입양)·S2-2(청산 churn 키 비대칭→재청산 영구 차단 → `_churn_plan` 대칭화)·S3-1(세션 중
유령=로그-only → 진입 freeze). 나머지(S2-3 합성 stop 미재가격·S2-4 excd 완전성·S3-2/3/4)=점화 게이트
귀속(plan §6). **Grok 모델-독립 교차 = 소환 시도했으나 채널 네트워크 장애(proxy)로 미교차** — 원래 점화
직전 예약이라 오프라인 비차단·점화 직전 재시도. verdict=`self-reviewed, no cross-model`(정직 표기).
검증: **전체 pytest 10358 passed·2 skipped·0 fail·ruff clean·KR 무접촉(boundary PASS)**. 신규 테스트 36.
**U5 잔여(라이브 점화 게이트·비타협·plan §6 전부 등재)**: ①Grok 교차(채널 복구 후)·②점화 체크리스트
US판·③실계좌 probe P-U5-1~5(rt_cd=0→ccnl 지연·부분·LOC·rate·**excd 완전성 S2-4**·**합성 stop fill 거동
S2-3**)·④owner ENABLE_TRADING 게이트·⑤phantom/boot clamp 자동회복(U6). **오프라인 완성·라이브는 전부 게이트 뒤.**
**다음(owner "다 해보자" 목록)**: U4b(분봉 fill 상향·ORB 시드)·레짐 v1(SPY/QQQ)·표면 2종·launchd 야간·
대시보드 shadow 패널.
─────────────────────────────────────────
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
