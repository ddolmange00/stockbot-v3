# STOCKBOT V3 매매 과정 흐름 뼈대 구분 감사

> **SUPERSEDED / 역사 참고자료.** 이 감사는 2026-06 당시 삭제된 `engine/`·`v3_trader/` 구조를
> 대상으로 하며 현재 런타임 판정이 아니다. 현행 끝→끝 지도는
> [`flow_V2/FLOW_MAP.md`](../flow_V2/FLOW_MAP.md), 현재 계획은 [`PHASES.md`](../PHASES.md)와
> [`flow_V2/PLAN.md`](../flow_V2/PLAN.md)를 따른다.
>
> 작성: 2026-06-19 · 종합 입력 = 5 구간 병렬 감사(구간1 intake/funnel · 구간2 enrich/market · 구간3 출력 · 구간4 진입경로 · 구간5 포지션/청산+시간대)
> 근거: 전건 감사관 file:line 실측(원칙 A). 본 감사관이 5 구간의 load-bearing 주장을 교차 grep으로 일관성 검토(맹신 금지) — 전건 일치 확인.
> **범위**: 흐름 단계 간 분리(separation of concerns)와 각 단계의 개념 완성도(A→A')만. **측정-우선 weighting 정합(family={})은 범위 밖**(원칙 G).
> 코드네임: skeleton = `docs/trading_system_skeleton.md` · research = `docs/design_research_findings.md`(R1–R6) · spine = skeleton §1.1 9단계 흐름 · coupling = `docs/module_coupling_map.md`(T1–T9).

---

## 0. 요약 판정

**A→B→C→D 흐름은 스캐너 구간(1–10)에서는 대체로 깨끗하게 구분되어 있고, 트레이더 구간(11–19)에서 단 하나의 god-function(`order_tick`)으로 붕괴한다.** 스캐너 펀넬은 god-function이 없다 — 단계 1–10이 순수함수 직렬로 배치되고(`scan_orchestrator.run_scan`), enrich 디스패치(U2)·provider 번들(U1) 분리가 이미 landed되어 skeleton/coupling 문서의 "엉킴" 주장 다수가 이미 stale하다(ENRICH_RUNNERS 테이블 실재·MTF confluence 등록 완료). 유일한 스캐너 엉킴은 `candidate_ranker._build_ranked`가 랭킹(8)과 emission 준비(vote 병합·cohort 태깅·level_confluence S-R zone[7]·게이트 합성)를 한 함수에 흡수한 것이고, 이로 인해 "시장분석(7)"이 독립 레이어로 존재하지 않고 5·6·8·scan-level·trader-side 다섯 곳에 흩어진다. 트레이더 쪽은 정반대다: 진입 평가 단계(11–16)의 *순수 로직*은 각각 CLEAN한 단일책임 모듈(`activation_engine`/`watcher`/`invalidation`/`risk_engine`/`risk_sizer`/`entry_decider`)인데, `order_tick`(~733줄, `:2291`)이 11·13–18·reconcile·naked·MTM·gross·청산까지 전부 한 몸으로 조립한다 — 엉킴은 *로직 혼합*이 아니라 *조립자 비대*라서 동작불변 분해가 가능하다(stage 모듈이 이미 순수). 마지막으로 흐름의 닫는 고리(19 EXIT→ATTRIBUTION)가 물리적으로 끊겨 있다: 청산은 raw P&L만 실현하고 exit-reason·MFE/MAE·cost/tax를 버리며, 그것을 받을 `trade_journal`이 코드·런타임 양쪽에 부재(`shared/events/`=`.gitkeep`만)다. 단 이 미완의 상당부는 skeleton이 "봇 off·데이터-게이트·measure-first 연기"로 정직하게 명시한 **계획된 미구현**이지 발견된 결함이 아니다.

**한 줄 결론**: 스캐너=건강(엉킴 1·레이어 분산 1), 트레이더=`order_tick` 단일 god-function에 6단계 압착, 흐름 종단 닫힘=물리적 단절(trade_journal 부재). 첫 타깃은 order-path가 아니라 **흐름 첫머리의 stale 문서 정정 + MARKET-CONTEXT 레이어 추출 + `_build_ranked` 분해**(전부 scanner-side·동작불변·봇 off shadow).

---

## 1. 단계별 감사표 (19단계 + 4-job)

분리상태 범례: **CLEAN**(단일책임·명확 계약) · **PARTIAL**(분리됐으나 개념/배선 미완) · **TANGLED**(단계 경계가 함수 안에서 붕괴) · **MISSING**(레이어/단계 부재) · **DANGLING**(구현됐으나 소비자 0).

### 스캐너 (1–10)

| 단계 | 모듈 file:line | 분리상태 | 입력→출력 | A' 빠진 개념 |
|---|---|---|---|---|
| **1 UNIVERSE** | `datasources/krx_universe.py:94 passes_kr_universe`·`:177 fetch_universe` | **CLEAN** | pykrx 시총 DF → `list[UniverseRow]`. predicate SSOT 단일화(`universe_filter.py:46` 재사용·중복0) | NXT venue 필드 부재(C0-A, 데이터-게이트라 정당) |
| **2 DATA-QUALITY** | `gates/data_quality_gate.py:11 check_quality`·`gates/stock_status.py:93 classify_status` | **CLEAN** | `dict[str,BarData]`→`DataQuality`; KIS price→`StockStatus(tradeable, block_reasons)`. CORRUPT>STALE 우선, 거래불가 객관사실만 hard | corrupt early-return이 stale 가림(docstring 정직표기) |
| **2 LIQUIDITY/SPREAD** | `reject_tracker/models.py:47-48`(Gate.LIQUIDITY_FILTER bit2·SPREAD_FILTER bit3 **선언만**) | **MISSING** | — (펀넬 emit 0) | 유동성=universe 흡수·스프레드=depth 부재로 트레이더 `spread_ok` 이연. enum의 declared-but-unwired 슬롯 |
| **3 SCOUT** | `gates/cheap_scout_runner.py:18 run_scout` | **CLEAN** | clean bars → `list[ScoutResult]`(scout_score). RVOL 0.50+level 0.50 2축 | R5 Minervini 성숙도(추세템플릿·VCP수축·공급고갈·RS개선) 단계3엔 없음(설계상 단계5/thesis 이연) |
| **4 CLASSIFY** | `pipeline/candidate_type_classifier.py:61 classify` | **CLEAN** | `ScoutResult`→`ClassifiedCandidate(candidate_types[])`. 7임계 config화(`SCAN_CLASSIFY_*`)·결정론 | type→트레이더 activation 분기 선택자(파일경계·config-fixed 안전) |
| **5 ROUTE→SPECIALIST** | `pipeline/engine_router.py:31 route`·`specialist_runner.py:72 run_all_specialists`·`engine_registry.py:103 ENGINE_REGISTRY` | **CLEAN(분리) / PARTIAL(개념)** | `ClassifiedCandidate`→엔진명→`list[SpecialistVote(family_scores={})]`. registry SSOT+드리프트 가드(전 시스템 최고 분리) | **TF/lookback/hold_horizon 메타 EngineSpec 부재**(grep 0건; detector self-declare는 있으나 중앙 미가시화→effective-trials deflation 불가). type-routed 엔진=의도적 미등록 stub |
| **6 ENRICH** | `pipeline/enrich_runner.py:91 ENRICH_RUNNERS`(12행)·`:133 run_enrichers`·`signal_enrichment/{flow,momentum,intraday,fundamentals,news}.py` | **CLEAN** | `(votes, EnrichContext, toggle)`→in-place vote 확장. thin 래퍼 over pure `compute_*`·전부 `family_scores={}`·provider 미주입→`[]`·per-symbol 격리 | **(NIT)** ENRICH_RUNNERS 행순서=수동 리터럴(registry-driven 아님)→1글자 드리프트 시 tag join 깨짐 |
| **7 MARKET-CONTEXT** | breadth `market_breadth.py`·regime `specialist_runner.py:109 _regime_engine`·sector `sector_rs.py`·theme `theme_cluster.py`·매물대 `specialists/overhead_supply.py`·상한가 `specialists/limit_up.py`·S-R `level_confluence.py` | **SCATTERED (레이어로 MISSING)** | 4 메커니즘 분산: per-symbol specialist(regime/매물대/상한가) + scan-level(breadth) + enrich(sector) + ranker 내부(level_confluence). **"시장분석 단일 stage" 부재** | regime=정적 마커뿐(라이브 KOSPI 피드 없음→실평가는 trader-side). **VI 하위상태·테마heat MISSING**(theme_cluster 소비자0). R4 매물대=단일 scalar bucket(retest 4상태·feature 분해·POC/VA·AVWAP confluence 전부 부재) |
| **8 AGGREGATE→RANK** | `family_score_aggregator.py:16 aggregate`·`candidate_ranker.py:64 rank`·`:76 _build_ranked` | **AGGREGATE CLEAN / RANK PARTIAL(TANGLED)** | votes→8 family(MAX·risk invert); `list[ScoredCandidate]`→`list[RankedCandidate]`. **정렬 자체는 순수**(scout_score desc) | `_build_ranked`가 랭킹 외 7책임 흡수(↓핫스팟). `compute_level_confluence` 2회 호출(`:129`,`:157`)·key_levels를 ranker↔writer 왕복 |
| **9 WRITE** | `candidate_writer.py:38 write_candidate_file`·`:148 _to_candidate_item`·schema `common/contracts/candidate_schema.py` | **CLEAN** | `list[RankedCandidate]`→atomic JSON. quarantine 화이트리스트+round-trip self-validate+provenance. `_FORBIDDEN_FIELDS`(action/order_type/buy/sell) 견고 | — |
| **9 SCENARIO** | `thesis_classifier.py:248 derive_scenario`·`:191 resolve_scenario_trigger` | **PARTIAL** | `(playbook, KeyLevels, paired, atr)`→`(entry,stop,target,rr,basis)`. watcher geometry 미러+드리프트 가드·look-ahead-safe | **`order_type_semantics` MISSING**(buy_stop=돌파확인 vs buy_limit=풀백·미체결위험). **`entry_mechanism` 명시 enum 부재**(scenario_basis로 암묵). ScenarioObject 9필드 중 6충족 |
| **10 THESIS-TRACK** | `thesis_tracker.py:202 update_thesis_tracking`·store `thesis_store.py`·wire `scan_orchestrator.py:473`·cohort `thesis_cohort.py` | **CLEAN (cohort DANGLING)** | `(prior, today)`→updated map(WATCHING/READY/RETIRED). write **후** re-read→update→save=원칙G 구조보장. cohort=프로덕션 runner 미배선(데이터-게이트) | retire 트리거 2/6종만(stale·block-risk; 랭크쇠퇴·반복실패·섹터붕괴 부재). MTF/주봉 성숙도 라벨 부재 |

### 프로세스 경계 — `shared/candidates/*.json` (파일 단일 경계, import 0)

| 결합 | 위치 | 상태 |
|---|---|---|
| candidate_type → 트레이더 activation 분기 | `candidate_writer.py:248` → `v3_trader/activation/conditions.py:228` | 파일경계 계약(정상). classify 임계가 진입 분기에 직접 영향→config-ize+default 고정으로 안전 |
| do_not_chase_above stamp → 트레이더 소비 | `candidate_writer.py:280` stamp / schema `:273` 검증 → **소비자 0** | **흐름 미닫힘**(↓3) |

### 트레이더 (11–19)

| 단계 | 모듈 file:line | 분리상태 | 입력→출력 | A' 빠진 개념 |
|---|---|---|---|---|
| **11 CANDIDATE-LOAD** | `candidate_loader/loader.py:50 load_report`(C1-C10 분류)·`observe_loop.py:1098 CandidateReloader` | **CLEAN(모듈) / TANGLED(위치)** | `shared/candidates`→`LoadReport`; reloader `current()`→`list[CandidateItem]`(변경시만·fail-soft `[]`=진입PAUSE) | **manifest/PIT 인지 부재**(reloader 시그니처=mtime/size만 `:1145`, asof_session·code_sha 미검증→stale carry 진입가능, CX-4). reloader가 observe 모듈에 정의→order cross-import |
| **12 ACTIVATION** | `activation/activation_engine.py:62 evaluate` | **CLEAN** | `ActivationContext`→`ActivationResult(state,unmet,rvol_band)`. 모든 required=HARD block·순수 | **세션-인지 부재**(`is_kr_continuous_session` 미참조; session 게이트는 order_tick에만). **VI 2분 단일가 진입배제 신호 MISSING**(C0-1(b), probe 게이트) |
| **13 WATCHER/TRIGGER** | `watch/watcher.py:160 evaluate`(`_PLAYBOOK_SPEC:37`) | **CLEAN** | `(candidate, snapshot)`→`WatchResult(intent,limit_price,trigger_ref,support_floor)`. playbook→archetype→가격기하·fail-safe=WATCH | `order_type_semantics` MISSING. **`do_not_chase_above` 명시 소비 부재**(자체 `chase_cap_pct=3.0` % 캡만 `:64`, O'Neil pivot+5~10% 절대축 안읽음). MTF confluence 미반영 |
| **14 INVALIDATION** | `watch/invalidation.py:210 evaluate_candidate_invalidation`(순수기 `:175`) | **CLEAN** | `(candidate,snapshot,raw_rvol,trigger)`→`InvalidationReport`(tri-state INVALIDATED/NOT/SKIPPED)·순수·fail-open | **retest 4상태 부재**(naked/touched-rejected/accepted/invalidated-flip→단일 `price<level·(1-buffer)` 장중근사). `*_break_close`=종가확정 미지원 |
| **15 RISK/SIZING** | `risk/risk_engine.py:124 evaluate`(14 hard checks)·`position/risk_sizer.py:178 size_long` | **CLEAN** | `(RiskContext,PortfolioState,rr)`→`RiskResult`; `(entry,atr,equity,tier,floor)`→`SizingResult(qty,stop,sizable)`. stateless·fail-closed 범위검증 | **Allocator(cross-candidate 배분) 층 MISSING**(R6-#1 최대갭: sector 집중·correlation·T+2 가용현금 seam 없음). **`ord_psbl_cash` 미배선**(buying-power cap 부재, CX-3) |
| **16 ENTRY-DECISION** | `entry/entry_decider.py:78 decide` | **CLEAN** | `(activation,trigger,risk,sizing,entry,limit)`→`EntryDecision`. 7-precedence·시장데이터 무관·완전 단위테스트 가능 | **triple-barrier 라벨 계약 미연결**(R6-#6: event_start=entry 동결·stop_barrier=structural_stop). anti-martingale tranche(`TranchePlan`) order-path 미배선 |
| **17 ORDER-SUBMIT** | `order_loop.py:2178 _submit_entry_buy`·`execution/{order_state_machine,order_sidecar,kis_order_client}` | **PARTIAL** | `EntryDecision`→`EntrySubmissionRow`+side-effects(OSM/sidecar/ledger.open_buys/KIS). 단일경로·UNKNOWN/auth fold 견고 | **L3 cancel/reaper 미배선**(`entry/limit_reaper.py` 순수기 존재·order_tick 미호출). FIX cancel/replace non-terminal(`PENDING_CANCEL`/`PENDING_REPLACE` 상태有·consumer 0, CX-6·probe BLOCKED) |
| **18 POSITION-MANAGE** | `position/position_manager.py:47 manage`(순수)·라이브 `order_loop.py:2563 섹션F` | **core CLEAN / live TANGLED** | `(Position,ManageContext)`→`ManageResult`(action·exit_qty·new_stop·new_state)·무상태 순수. 라이브=order_tick 섹션F에 압착 | **time-stop 구조적 불가**(`ManageContext`=`last_price`/`data_ok`만 `:128`, bars_held/entry_time 필드 부재). **post-entry invalidation-exit 부재**(grep 0). MFE/MAE 라이브 미추적 |
| **19 EXIT→ATTRIBUTION** | EXIT `order_loop.py:1559 _apply_exit_fills`(`realized=(price-entry)×cum`)·ATTR `common/quant/trade_attribution.py` | **EXIT PARTIAL / ATTR MISSING** | SELL 체결→`managed` 축소+`realized_pnl_krw`+`ExitFillRow`(exit_reason 필드 없음). attribution=backtest만 소비·라이브 소비자0 | **`shared/events/`=빈 디렉토리**(`.gitkeep`만). trade_journal·entry_eligibility 코드0. exit-reason taxonomy·net-of-cost/tax·triple-barrier 라벨·counterfactual fill 전무. **흐름 닫는 고리 물리적 단절** |

### 시간대 오케스트레이션 (4-job)

| Job | 모듈 file:line | 분리상태 | 입력→출력 | A' 빠진 개념 |
|---|---|---|---|---|
| **EOD_PRECOMPUTE** | 16:10 `scan.measurement.plist`·`scan_runner.py:360 execute_measurement_scan`(`scan_profile="measurement_close"`) | **MISSING (carry-seed로서)** | 출력=`shared/measurement_*`(측정-전용, 거래 코호트와 구조적 분리 `:336`) | **내일 거래 carry-seed 생성 안 함**(C0-2). thesis 전이·pre-open delta 체인 부재 |
| **PRE_OPEN_DELTA** | 08:30 `scan.plist`·`scan_runner.py:560 execute_live_scan` | **MISSING** | full premarket rescan(252봉/symbol) | 전일 carry seed에 대한 invalidation **delta layer 부재**. carry+delta 불변식·`evaluate_candidate_invalidation` 재사용 미배선 |
| **INTRADAY** | 09:00 `order.plist`·`order_tick` | **주문권 CLEAN / 내부 TANGLED** | `shared/candidates` glob→order_tick→log jsonl. **주문권 단독 소유**=방화벽 시간축 정합 | 내부=order_tick god-function(위 18 TANGLED) |
| **CLOSE_REVIEW** | 16:00 `verdict.plist`·`run_eod_verdict.py` + 16:10 measurement | **PARTIAL (생성/측정 혼선·2분할)** | verdict=over-filter forward 리포트·measurement=cohort. 둘 다 **측정**이지 seed/attribution 생성 아님 | tomorrow seed·thesis 전이·missed-winner attribution 생성0. close→eod 순서 lock 미구현 |

**4-job 공통 A'**: manifest/PIT(asof_session·cutoff_ts·source_snapshot·code_sha) 헤더 부재→look-ahead 가드 불가. carry 단방향 불변식(EOD권위→pre-open 무효화만) 미존재. launchd flock+manifest 멱등 부재→ad-hoc 재실행 시 코호트 이중 누적 위험(`scan_runner.py:389` 자인).

---

## 2. 엉킴 핫스팟 (TANGLED 단계가 어떻게 섞였나·분리 난이도)

### 핫스팟 #1 — `order_tick` god-function (`order_loop.py:2291`, ~733줄) — **최고위험·CX-2**

**섞인 단계**: 11(reload `:3213`) · 13/14/15/16/17(진입 H-loop `:2867-2944`) · 18(manage 섹션F `:2563-2595`) · 19(exit-fill D'' `:2484`) · reconcile(D `:2463`) · naked(`:2537`) · MTM/daily-loss/drawdown/gross(`:2675-2966`) · UNKNOWN/deferred-exit escalation(`:2597-2647`).

**어떻게 섞였나**: 포지션 관리(18)=섹션F와 진입(15–17)=섹션G/H가 **동일 함수 로컬 스코프**(snapshots·holdings·ledger·gross)를 공유한다. 18을 독립 테스트하려면 진입 경로 전체를 stub해야 한다. 청산 P&L(19, `:2484`)이 assess(MTM/gross `:2675`)·daily-loss 게이트 분모(`:2863`)와 같은 틱에서 `ledger.realized_pnl_krw`를 공유 — 청산이 진입 게이트로 즉시 환류(설계 의도지만 분리 불가).

**골든 불변식(분해 시 핀 필수)**: 휴장 calendar blocking read가 **protect(F) 뒤·진입 게이트(G) 직전**(`:2819-2833`, 안전주석 명시)에 배치 — 합성스톱 지연 방지(CX-2). protect⊥entry 순서가 현재는 *주석·배치*로만 보존되며 구조로 안 박혀 있다.

**분리 난이도 = 중간(로직 변경 0)**: 진입 stage(12–16)가 이미 순수 모듈이고 호출이 선형이라, skeleton §4.1 phase 추출(`sync_minimal→protect→assess→entry_pre_gate→entry`)은 **조립자 분할**로 달성 가능 — 엉킴은 *로직 혼합*이 아니라 *호출 나열*이다. 단 (a)CX-2 순서 핀 테스트, (b)`_evaluate_and_submit_entry`(`:1950`, T8)의 sizing/PULLBACK_LIMIT KR-tick 정렬(`:2081-2104`)이 watcher↔결정 경계를 모호하게 함, (c)봇 off·SHADOW 데이터 후·attended 게이트라 **후순위**.

### 핫스팟 #2 — `candidate_ranker._build_ranked` (`candidate_ranker.py:76`, ~120줄) — **스캐너 유일 엉킴**

**섞인 책임 7종**: `aggregate()` 호출(8) · vote/key_level/playbook/activation/risk 합집합 병합(`:89-108`) · `_merge_level` min/max 방향(`:44-61`) · `PLAYBOOK_ORDER` 정렬 · **support confluence cohort**(`compute_level_confluence` `:129`) · **resistance confluence cohort**(`:157`) · **VALUE_PULLBACK cohort**(`compute_quality_reversal_cohort` `:169`) · `merge_activation_conditions`(게이트 합성 `:172-180`).

**어떻게 섞였나**: 이름은 "랭크 빌더"인데 cohort 측정 태그·활성 게이트 병합은 랭킹과 무관한 **단계-9 emission 준비**다. 결정적으로 **시장분석(7)의 S-R zone 계산이 랭킹(8) 함수 안에서 실행**(`compute_level_confluence` 2회 호출)되어 시장분석이 독립 stage가 아니라 ranker의 부수효과가 된다. key_levels를 여기서 stamp하지만 `_to_candidate_item`(`candidate_writer.py:170`)이 다시 읽어 `KeyLevels`로 재조립 = 좌표가 두 모듈 왕복.

**분리 난이도 = 낮음(scanner-side·동작불변)**: god-function 아님(120줄). "vote 병합 + cohort 태깅 + 게이트 합성"을 별도 stage로 추출하면 `rank`=순수 정렬만 남는다. coupling_map은 스캐너 엉킴을 provider 폭증 T1–T5로만 잡았고 **ranker 내부 혼합은 미측정**(coupling 갭).

### 핫스팟 #3 — MARKET-CONTEXT(7) 5곳 분산 — **레이어 부재로서의 엉킴**

**섞인 위치**: ①per-symbol specialist(매물대/상한가/regime)가 차트패턴 detector와 **같은 `_ENGINES`·같은 `route()→run_all_specialists()` 경로**(role=CONTEXT 라벨만 다름, 실행 위치 동일) ②sector_rs가 시장-context인데 enrich(6b)로 흐름 ③level_confluence가 ranker(8) 내부 ④breadth만 scan-level 격리(의도적 CLEAN) ⑤regime 실평가는 trader-side(`v3_trader/activation/kospi_regime.py`, 프로세스 경계 밖).

**어떻게 섞였나**: skeleton stage 7이 가정하는 "MARKET-CONTEXT 단일 stage"가 코드에 없다. 진짜 시장-WIDE 분석(regime·breadth)과 per-stock 시장-맵(매물대·상한가)이 같은 펀넬 위치(specialist)에 섞이고, S-R confluence는 랭킹에 인라인.

**분리 난이도 = 중간(byte-identity 핀 주의)**: overhead/limit_up은 specialist 출력이 candidate_writer로 직결되므로 routing 위치 변경 시 측정 누적 호환을 깨면 안 됨(vote byte-identity 핀 필수).

### 핫스팟 #4 — 11 CANDIDATE-LOAD 위치 cross-import

`CandidateReloader`가 `v3_trader/runtime/observe_loop.py:1098`에 정의되고 `order_loop.py:153`이 cross-import. load 책임이 `candidate_loader` 패키지 밖 observe 모듈에 있어 observe↔order 결합. **분리 난이도 = 낮음**(reloader를 candidate_loader 패키지로 이관하면 해소).

---

## 3. 누락/미완 (MISSING / PARTIAL 단계)

### MISSING (레이어·단계·계약 자체 부재)

1. **2 LIQUIDITY/SPREAD 펀넬 단계** — `Gate` enum이 `LIQUIDITY_FILTER`/`SPREAD_FILTER`를 별도 단계로 선언만(`reject_tracker/models.py:47-48`)하고 펀넬 emit 0(grep 확인). 유동성=universe 흡수, 스프레드=depth 데이터 부재로 트레이더 `spread_ok`(activation)로 이연. **의도적 미분리**지만 skeleton 흐름표의 독립 "단계 2 LIQUIDITY 게이트"는 펀넬에 부재(향후 depth 데이터 게이트 슬롯).

2. **7 MARKET-CONTEXT 레이어** — 단일 모듈/seam 없음(↑핫스팟 #3). **VI 하위상태**(vi_cls_code는 `stock_status.py:19-20` 주석에만, 진입배제 미사용)·**테마heat**(theme_cluster substrate만·소비자 0) MISSING. **스캐너측 regime 분석**(라이브 KOSPI 피드 없음→정적 마커뿐).

3. **15 Allocator / capital_accounting 층** — R6-#1 최대갭. RiskEngine은 per-order 차단만; cross-candidate sector 집중·correlation·T+2 가용현금 배분 seam 부재. `ord_psbl_cash` 미배선(buying-power cap 없음→gross cap이 settled/unsettled 무구분, CX-3).

4. **18 time-stop** — `ManageContext`(`position/models.py:128`)에 시간 필드(bars_held/entry_time)가 없어 **구조적 불가**. DAY/SWING 자본회전(결정 B·spine §4)의 핵심 도구 부재. `time_stop_expired`는 진입-veto 어휘로만 존재(`invalidation.py:279`).

5. **18 post-entry invalidation-exit** — 진입 후 thesis 붕괴 시 청산 미설계(grep 0). 진입-veto(S2-d)는 있으나 보유 청산은 의도적 연기(§3.2 "EXIT 불변").

6. **19 ATTRIBUTION 파이프** — `trade_journal`·`entry_eligibility` 코드·런타임 양쪽 부재(`shared/events/`=`.gitkeep`만). attribution 6분해(slippage·fill_quality·missed_opportunity·cost·tax·market_impact) 라이브 산출 0. spine 1.1의 "Post-trade attribution→Research feedback" 물리적 미연결.

7. **9 SCENARIO order_type_semantics / entry_mechanism enum** — buy_stop(돌파확인·양보) vs buy_limit(통제·미체결위험) 의미론 계약 부재. `order_type`은 `_FORBIDDEN_FIELDS`로 금지(매수신호 차단)라 별도 어휘(`entry_mechanism ∈ {BREAKOUT_STOP, PULLBACK_LIMIT, VWAP_RECLAIM}`) 필요한데 미구현(현재 scenario_basis로 암묵).

8. **17 L3 cancel/reaper 라이브 배선** — `limit_reaper.py` 순수기 존재·order_tick 미호출. FIX cancel/replace non-terminal(CX-6) KIS paper 미체결 가시성 probe BLOCKED.

9. **EOD carry-seed / PRE_OPEN delta / CLOSE attribution-생성** — 현 마감후 2 job(16:00 verdict·16:10 measurement)은 측정-전용. 내일 거래 seed·invalidation delta·missed-winner attribution 생성 0.

### PARTIAL (분리됐으나 개념/배선 미완)

- **5 ROUTE**: TF/lookback/hold_horizon 메타가 EngineSpec(`engine_registry.py:77`)에 부재(grep 0). detector는 윈도우를 self-declare(bull_flag 60봉·H&S 160봉)하나 중앙 미가시화→effective-trials deflation·TF 미스매치 점검 불가.
- **8 RANK**: `_build_ranked` 책임 혼합(↑핫스팟 #2).
- **9 SCENARIO**: ScenarioObject 9필드 중 6충족. `do_not_chase_above`=생산O 소비X.
- **10 THESIS-TRACK**: retire 트리거 2/6종(stale·block-risk만; 랭크쇠퇴·반복실패·섹터붕괴 부재). cohort=DANGLING(데이터-게이트, 삭제 금지).
- **11 LOAD**: manifest/PIT 인지 부재(reloader 시그니처=mtime/size).
- **14 INVALIDATION**: retest 4상태 부재(단일 임계 장중근사).
- **CLOSE_REVIEW**: 생성/측정 혼선(verdict+measurement 2분할이나 둘 다 측정).

### measure-first 방화벽 갭 (CX-5 실측 — 흐름 안전 직결)

`family_scores={}`만으론 미측정 신호 차단 불충분이 실코드로 확인됨: 미측정 엔진이 vote의 **권한 필드**(`activation_required`→activation HARD block `activation_engine.py:52` / `risk_flags`→`_chk_liquidity` HARD block `risk_engine.py:343` / `key_levels`·`allowed_playbooks[0]`→watcher trigger `watcher.py:166`)를 채우면 family가 비어도 진입 게이트에 직접 영향. allowlist strip 방화벽이 order-path 4필드까지 덮어야 함(skeleton S-E2b 대상, 미구현).

### skeleton 문서 stale 정정 (원칙 A — 코드 우선)

흐름 감사가 적발한 **이미 완료됐는데 문서가 "엉킴/신규"로 적은 항목**(맹신 말고 일관성 검토 결과):
- skeleton §9 Phase 1 **U2 ENRICH_RUNNERS** + coupling **T2(ENRICH 12분기)** = **완료**(`enrich_runner.py:91` 테이블 실재·`scan_orchestrator.py:325` 소비). coupling **T1**(32kw 시그니처)도 U1 ProviderBundle(`3aa77af`)·U2로 결합 아닌 시그니처 비대로 정정.
- skeleton §3.1 R3 **MTF "신규 주봉 detector 금지·일봉서 주봉라벨 먼저"** = **이미 구현**(`weekly_bars.py:102 aggregate_weekly`·`:173 compute_mtf_confluence`·`engine_registry.py:220 mtf_confluence_engine`). Elder Triple Screen 실재 → R3 MTF 갭 주장 부분 기각.
- **S-B1 `runtime_candidate_state` reducer** = 완료(`candidate_state.py`)이나 observe_loop만 소비, order_loop 미연결(derived-only라 주문 무영향=정상).

---

## 4. A→A' 업그레이드 순서 (흐름 첫 단계부터·점진·order-path 후순위·봇 off shadow)

원칙: **흐름 첫머리부터 · 각 모듈 점진 · order-path는 후순위(SHADOW 데이터+attended 후) · 봇 off shadow 유지**. 측정-우선 weighting은 범위 밖이라 모든 신규 개념은 family={} cohort로만 추가(원칙 G).

### 첫 타깃: **문서 stale 정정 + 단계 5 TF/lookback 메타 선언** (근거 ↓)

**왜 이것이 첫 타깃인가**:
1. **흐름 첫머리 원칙** — 5단계(ROUTE)는 스캐너 funnel 흐름의 첫 PARTIAL이고, 그 위 1–4는 CLEAN이라 손댈 게 없다. 11–19(트레이더)는 order-path라 후순위 원칙에 의해 배제.
2. **위험 0** — EngineSpec에 `(timeframe, lookback_min, lookback_max, hold_horizon)` 필드 추가는 순수 메타 선언(detector 로직·vote 출력 무변경·동작불변). 봇 off에서 완전 안전.
3. **하류 잠금해제** — 이 메타가 있어야 ① horizon별 effective-trials deflation(§5.2) ② "플래그≤15봉 vs H&S 160봉 TF 미스매치" 코드 레벨 점검 ③ 측정-우선 forward verdict가 horizon-aware해진다. 즉 다른 단계의 A'가 전부 이 메타에 의존.
4. **문서 정정이 선행** — stale 문서(U2/T1/T2/R3-MTF)를 먼저 정정하지 않으면 후속 작업이 이미 한 일을 재작업한다(원칙 A·재작업 방지).

### 점진 순서

**Phase A (scanner-side · 흐름 첫머리 · 동작불변 · 봇 off)**

1. **[즉시] 문서 stale 정정** — skeleton §9 Phase 1 U2·coupling T1/T2·skeleton §3.1 R3-MTF을 "완료" 마킹. 코드(`enrich_runner.py:91`·`weekly_bars.py`·`mtf_confluence_engine`) verbatim 인용. (위험 0·재작업 차단)

2. **[첫 타깃] 단계 5 — EngineSpec TF/lookback/hold_horizon 메타 선언** — `engine_registry.py:77 EngineSpec`에 4필드 추가, 16 detector self-declare 윈도우를 메타로 끌어올림. 드리프트 가드(detector params == EngineSpec 메타) 테스트. (순수 메타·동작불변)

3. **[핫스팟 #2 분해] 단계 8 — `_build_ranked`에서 cohort 태깅·게이트 합성 추출** — `compute_level_confluence`·`compute_quality_reversal_cohort`·`merge_activation_conditions`를 별도 stage 함수로. `rank`=순수 정렬만. vote byte-identity 핀 테스트(측정 누적 호환). (scanner-side·동작불변)

4. **[핫스팟 #3 분해] 단계 7 — MARKET-CONTEXT seam 추출** — 매물대/상한가/level_confluence/sector/breadth를 단일 market-context stage로 응집. **byte-identity vote 핀 필수**(overhead/limit_up이 candidate_writer 직결). regime의 trader-side 평가는 그대로(프로세스 경계 정합). (동작불변·측정 호환 주의)

5. **[단계 9 additive] SCENARIO `entry_mechanism` enum + `order_type_semantics`** — `_FORBIDDEN_FIELDS`(주문지시)와 구분되는 시나리오 메타 어휘 추가(family-inert·트레이더 소비는 별 슬라이스). (scanner-side·trade-inert)

6. **[단계 7 보강] R4 매물대 정통화** — retest 4상태 → strength feature 7축 분해 → AVWAP confluence → POC/Value Area(전부 family={} cohort). 단일 scalar bucket이 R4 대비 최대 갭. (scanner-side·측정-우선)

**Phase B (계약 추가 · 트레이더 read-only · 봇 off shadow)**

7. **[단계 11] manifest/PIT 헤더** — 산출물에 `asof_session·cutoff_ts·source_snapshot·code_sha` + reloader 시그니처에 asof_session 검증 추가(stale carry 진입 차단, CX-4). (read-only 가드)

8. **[4-job] EOD carry-seed + PRE_OPEN delta layer** — 16:10 measurement 위에 carry-seed 생성 + 08:30 job에 `evaluate_candidate_invalidation` delta 재사용 + launchd flock/manifest 멱등. carry 단방향 불변식(EOD권위→pre-open 무효화만). (scan-side·측정-우선)

9. **[단계 19] trade_journal substrate** — `shared/events/` 빈 디렉토리에 exit-reason taxonomy·MFE/MAE·net-of-cost를 쌓는 라이브 trade_journal writer. attribution 소비자 배선(closed-loop 닫기). 봇 off shadow에선 0건이지만 첫 양성경로 점화 시 즉시 누적. (관찰-only·order_tick 무변경)

**Phase C (order-path · SHADOW 데이터 누적 + attended 후 · Codex 비타협)**

10. **[핫스팟 #1] order_tick phase 분해** — skeleton §4.1 `sync_minimal→protect→assess→entry_pre_gate→entry`. CX-2 골든 순서(blocking read는 protect 뒤) 핀 테스트 필수. 11 LOAD reloader를 candidate_loader 패키지로 이관(cross-import 해소).
11. **[단계 15] Allocator/capital_accounting 신규 층** + `ord_psbl_cash` 배선(CX-3 선결).
12. **[단계 18] time-stop** — `ManageContext`에 시간 계약 추가 + DAY/SWING carry 정책.
13. **[단계 14] retest 4상태** + **[단계 17] L3 reaper 배선**(probe unblock 후).
14. **[단계 13/4] order_type_semantics 트레이더 소비 + do_not_chase_above 진입 차단 배선** + VI/세션-인지 진입배제(probe 게이트).

**근거 요약**: Phase A는 흐름 첫머리(스캐너)·동작불변·봇 off라 즉시 가능, 첫 타깃(TF/lookback 메타)이 하류 전부의 선결조건. Phase B는 계약 추가(carry/manifest/journal)로 흐름의 끊긴 고리를 read-only로 잇고 양성경로 데이터가 쌓일 substrate 준비. Phase C는 order-path라 SHADOW 데이터 누적+attended+Codex 교차 게이트 뒤(skeleton §4·§9 Phase 3와 정합).

---

## 5. 각 단계의 A' 목표 (전문가 이론으로 무엇을 보완하면 완벽해지나)

research findings(R1–R6)·skeleton 명세 인용. 측정-우선이라 전부 family={} cohort로 추가 후 forward edge로만 정당화(원칙 G).

| 단계 | A' 목표 | research/이론 인용 |
|---|---|---|
| **1 UNIVERSE** | NXT venue 축(거래소 식별)을 read-only cohort로 — 같은 종목 KRX/NXT 세션·기준가 비대칭 측정 | R1(`design_research_findings.md` KR/NXT 세션: NXT 08:00–20:00·기준가 KRX·VI 비대칭). C0-A 데이터-게이트 |
| **2 LIQUIDITY/SPREAD** | depth 데이터 확보 시 size-aware impact를 펀넬 cohort로(단일 hard 컷 아닌 Bouchaud sqrt-impact 등급). 현재는 universe 흡수 | R4 호가/유동성. A2 size-aware round-trip(이미 verdict 쪽 존재, 펀넬 미연결) |
| **3 SCOUT** | Minervini Trend Template + VCP 수축률 + RS 개선을 scout 보조축으로(현 RVOL+level 2축 보강). 단 성숙도는 thesis(10)와 분담 | R5(Minervini SEPA: 추세템플릿·VCP·공급고갈). 현 설계는 측정-우선 정합 |
| **4 CLASSIFY** | archetype별 expected_hold_horizon(DAY/SWING) 명시 분류축 — 현 `style` 도출은 있으나 소비자 0 | skeleton 결정 B(DAY/SWING 2종)·spine §6.1(expected_hold_horizon 부재) |
| **5 ROUTE→SPECIALIST** | EngineSpec에 `(timeframe, lookback_min/max, hold_horizon)` 선언 → horizon별 effective-trials deflation·TF 미스매치 점검. MTF는 이미 구현 | R3(Bulkowski/Edwards-Magee 패턴별 TF·lookback). skeleton §3.4-1·§5.2 N·H deflation |
| **6 ENRICH** | ENRICH_RUNNERS 테이블을 registry-driven으로(수동 리터럴→engine_registry ENRICH 14 join). 드리프트 차단 | skeleton U2 byte-identity 핀. (NIT) |
| **7 MARKET-CONTEXT** | Volume Profile 정통화: POC(자석)·Value Area 70%(VAH/VAL)·HVN(합의 S/R)·LVN(돌파가속)·Naked POC(mean-reversion target) + retest 4상태 + strength 7축 분해 + AVWAP×매물대 confluence + VI/테마heat | R4(`:117-131` Volume Profile·retest·strength 분해). 현 단일 scalar bucket이 최대 갭 |
| **8 AGGREGATE→RANK** | rank=순수 정렬로 환원(cohort/게이트 합성 분리). family MAX 통합은 유지 | architecture §"점수 통합: 전체 평균 금지→Family별". 분리만 |
| **9 SCENARIO** | ScenarioObject 9필드 완성: `order_type_semantics`(buy_stop=돌파확인·가격양보 / buy_limit=풀백·통제·미체결위험) + `entry_mechanism` enum + `no_entry_reason` enum | R5(Van Tharp 주문유형 의미론·"왜 못 샀나 기록"). skeleton §3.1 ScenarioObject |
| **10 THESIS-TRACK** | retire 트리거 6종 완성(구조무효화·촉매stale·랭크쇠퇴·반복실패·섹터붕괴·측정edge부재) + 주봉(추세)→일봉(셋업) 다층 confluence 성숙도 축 | spine §3.4 retire 6종. R3 Elder Triple Screen |
| **11 CANDIDATE-LOAD** | manifest/PIT 인지(asof_session·code_sha) → `availability_time > cutoff_ts` look-ahead 가드·late-data revision 정책 | R2(event/availability/decision_time). CX-4 |
| **12 ACTIVATION** | 세션-인지(단일가/VI 구간 진입배제)를 activation 계약으로 흡수 | R1(KRX VI 2분 단일가 vs NXT 거래정지 비대칭). C0-1(b) |
| **13 WATCHER** | order_type_semantics 소비 + do_not_chase_above 절대 캡(O'Neil pivot+5~10%) + MTF confluence 트리거 반영 | R5(Van Tharp)·R3(Elder)·O'Neil do-not-chase |
| **14 INVALIDATION** | retest 4상태(naked/untested·touched-rejected·accepted/absorbed·invalidated-flip) + 종가확정 `*_break_close` + N틱 지속 | R4(retest taxonomy `:123`). skeleton §3.1 |
| **15 RISK/SIZING** | Allocator 층: sector 집중 cap·correlation 배분·T+2 가용현금(`ord_psbl_cash` settled/unsettled 구분) | R6-#1(포트폴리오 배분 최대갭). skeleton 결정 D(Allocator 별도층)·CX-3 |
| **16 ENTRY-DECISION** | triple-barrier 라벨 계약(event_start=entry 동결·stop_barrier=structural_stop) + anti-martingale tranche 배선 | R6-#6(López de Prado triple-barrier). TranchePlan(P6) |
| **17 ORDER-SUBMIT** | FIX cancel/replace non-terminal 라이브 consumer(`PENDING_CANCEL`/`PENDING_REPLACE`) + L3 reaper | R6-#7(주문 생명주기). CX-6·probe BLOCKED |
| **18 POSITION-MANAGE** | time-stop(`ManageContext` 시간 계약) + post-entry invalidation-exit(보유 청산 더 엄격) + 라이브 MFE/MAE 추적("stop이 필요보다 넓은가") | spine §5.1(time stop·invalidation after entry). R4/R5 MAE |
| **19 EXIT→ATTRIBUTION** | trade_journal substrate + attribution 6분해(slippage·fill_quality·missed_opportunity·cost·tax·market_impact) + counterfactual fill 측정(no-entry 기회비용) + PromotionGate 입력 배선 | R6-#5(attribution 분해)·R5(counterfactual). spine §S6·skeleton §5 |
| **EOD_PRECOMPUTE** | carry-seed 생성(thesis 전이·내일 후보) + manifest 멱등 | R2(EOD precompute). skeleton C0-2 |
| **PRE_OPEN_DELTA** | carry+delta 불변식(EOD권위→pre-open 무효화만·byte-동일 look-ahead 탐지) | skeleton §1.1 carry 단방향 |
| **INTRADAY** | (구조 정합) 내부 order_tick 분해만 | skeleton §4.1 |
| **CLOSE_REVIEW** | tomorrow seed·missed-winner attribution 생성 + close→eod 순서 lock(attribution 실패가 seed 생성 안 막게 분리) | spine §3.3. skeleton C0/§1.3 |

---

## 부록 — 검증 한계 (정직 표기)

- 본 감사는 read-only 흐름 분리 + 개념 완성도만. 측정-우선 weighting 정합(family={})은 실코드로 확인했으나 신규 개념의 forward edge는 별개(원칙 G).
- 5 구간 감사관의 load-bearing file:line(LIQUIDITY/SPREAD emit 0·do_not_chase 소비 0·shared/events 빈 디렉토리·order_tick 범위·ManageContext 시간필드 부재·EngineSpec TF필드 부재·ENRICH_RUNNERS 실재·MTF 등록·level_confluence 2회 호출·measurement scan 분리)을 본 감사관이 grep으로 교차 재확인 — 전건 일치. 5 구간은 상호 정합(같은 god-function `order_tick`을 구간4·5가 동일 식별, 같은 stale 문서를 구간1·2가 동일 적발).
- 모델-독립 교차(Codex/Gemini) 미수행 — 같은 Claude 계열 맹점 잔존. order-path 분해(Phase C) 착수 시 `/codex-safety` 비타협(internal_review §3).
- 16 detector의 *실제* 단일-lookback 가정 여부는 미점검(EngineSpec에 TF/lookback 필드 부재까지만 확인). detector self-declare 윈도우(bull_flag·H&S)는 샘플 2건만 직접 확인.
