# MIGRATION — engine/ 단일 패키지 재구축 SSOT

> Stage 0 산출물 (2026-06-21 자율루프). v3_discord + v3_trader + common → 단일 `engine/` 12단계 패키지.
> 봇 off · shadow 매매 · 실거래 API 키(모의계좌 X) · 단일 프로세스. 라이브 = env 키 교체 + ENABLE_TRADING 플립.
> **이 파일 = 진행 SSOT.** 매 루프 시작 시 Read → 다음 `❎` 1개 선택 → 완료 시 `✅` 마킹.
> 근거: 248개 .py 전수 분류(4 병렬 에이전트, 각 1차 Read) + DEAD 후보 직접 grep 확정.

---

## 0. 핵심 발견 (Stage 0 결론)

- **진짜 중복 = 0건.** 전 트리 public 함수명 교차 스캔(`common/quant`·`common/indicators` ∩ scanner·trader) = 공집합.
  이름 비슷한 쌍(market_breadth/market_regime, supply_flow/kr_flow_state, thesis_store/trade_journal 등) 8쌍 전부
  **역할분리**(scanner=배선·per-stock vs common=순수계산·market-wide / thesis=진입前 vs journal=청산後). 합치기 금지.
- **제거 대상 = 0건.** "산으로 간" 실체 = scanner 루트 35파일 방치 + 빈 폴더 6개 = **배치 무질서**(삭제 아닌 재배치).
- **미배선 substrate 3종(유지·제거 금지)**: `portfolio_allocator`·`trade_journal_cohort`·`trade_journal`·`thesis_cohort`
  — importer 0(테스트만)이나 flow/07·10 attended 게이트 substrate. 제거 시 트랙 붕괴.
- **이동 충격 핫스팟**(import 갱신 부담 大): `scanner/models.py`(80 참조)·`datasources/`(46)·`specialists/`(77)·
  `reject_tracker/models`(20)·`thesis_store`(20)·`supply_flow`(16)·`dart_disclosure`(14).
- 35개 scanner 루트 파일 **단 1개도 v3_trader 미import** = 이동 시 프로세스 경계 위반 0.

---

## 1. 이동 전략·순서 (위상정렬)

```
shared(=common) 먼저 → 01→12 흐름순 → 출력폴더(discord/telegram/dashboard) 마지막
```
- **shared 먼저**: 의존 base. common 내부 위상순(logging→utils→market_session→time_utils→market_data→quant[triple_barrier→backtest/chandelier]→contracts[trade_journal는 quant 後]).
- 각 이동 = ①대상 파일 engine/로 복사·수정(로직 byte-identical, 경로만) ②`grep -rln` 참조 전건 갱신 ③`.venv/bin/pytest tests/ -q` 회귀 0 ④ruff.
- **import 재배선 규칙**: `common.` → `engine.shared.` / `v3_discord.scanner.<X>` → `engine.<NN>.<sub>.<X>` / `v3_trader.<X>` → `engine.<NN>.<sub>.<X>`. 한 stage 이관 동안 과도기 re-export shim 허용(이관 완료 시 제거).
- **order-path(07·08·09) = 검수 강도 최상**(/codex-safety + deep-review). shadow 불변식: 실주문 submit은 ENABLE_TRADING 게이트 뒤.
- 예상 루프 수 ≈ 35–40 (각 = engine 하위폴더 1개).

---

## 1.5 engine/ 패키지명 — 숫자 제거 (대표님 결정 2026-06-22)

Python 패키지명은 숫자로 시작 불가(`import engine.01_discovery` = SyntaxError, 검증됨).
→ engine/ **코드** 폴더 = 유효 식별자(clean name). flow/ **문서** 폴더는 `01_discovery` 등 숫자 유지(import 안 됨).
**이하 체크리스트의 `engine/NN_stage/`·`NN/...` 표기는 아래 clean name으로 생성한다:**

| flow stage(문서) | engine 코드 패키지 | flow stage(문서) | engine 코드 패키지 |
|---|---|---|---|
| 00 shared | `engine/shared` ✅ | 06 activation_watch | `engine/activation` |
| 01 discovery | `engine/discovery` | 07 risk_allocation | `engine/risk` |
| 02 signals | `engine/signals` | 08 entry_execution | `engine/entry` |
| 03 market_context | `engine/market_context` | 09 position_management | `engine/position` |
| 04 ranking_scenario | `engine/ranking` | 10 exit_attribution | `engine/exit_attribution` |
| 05 boundary_write | `engine/boundary` | 11 measurement_promotion | `engine/measurement` |
|  |  | 12 time_orchestration | `engine/orchestration` |

import 재배선: `v3_discord.scanner.<X>`/`v3_trader.<X>` → `engine.<stage>.<sub>.<X>`. 순서/번호는 flow/ 문서 + 이 표로 보존.

---

## 2. 배치 매핑 + 진행 체크리스트

> 각 `■ engine/<경로>` = 1 루프 단위. 상태: `❎` 미착수 / `🔧` 진행중 / `✅` 완료.

### engine/shared/  (← common/ — Stage 1 ✅ 통째 이동 `git mv common engine/shared` · `eb8f00c`+다음커밋 · 4323 회귀 0)
- [x] ✅ **shared/utils** ← common/utils/* (logging·env_loader·kr_tick·provenance·time_utils·atomic_json)
- [x] ✅ **shared/market_data** ← common/market_data/* (daily_bar·kis_minute_records·market_session)
- [x] ✅ **shared/indicators** ← common/indicators/daily_indicators
- [x] ✅ **shared/quant** ← common/quant/* (portfolio_allocator·trade_journal_cohort 미배선 유지)
- [x] ✅ **shared/contracts** ← common/contracts/* (candidate_schema 경계계약 포함)
- [x] ✅ **shared/kis** ← common/kis/* (8, secret)
- [~] 🔄 **shared/+합류 대기**(각 소스 stage 이동 시): **scanner/models.py(펀넬 DTO) ✅**(`281edde`→engine/shared/contracts/scanner_models·R100 byte-identical·소비처 38 import-only·과도기 backward ref 다수 해소[historical_replay BarData 등]·순환 0·Codex clean) · **feed/models.py(PriceSnapshot) ✅**(`dcfffaa`→engine/shared/contracts/feed_models·R100 byte-identical·소비처 17 import-only[order-path 다수]·feed/__init__ 재export+replay_feed 잔류·과도기 backward ref 다수 해소·capital_accounting docstring 정정·Codex clean) · **잔여**: execution/kis read-only 스택(kis_feed/minute/daily/index)·execution/kis_{auth,client,config,transport,order_records} re-export shim 폐기(=engine/shared/kis 승격·discord 라이브피드 배선과 묶음·attended)

### engine/01_discovery/  (universe·gate·scout·classify)
- [x] ✅ **discovery/gates** ← scanner/gates/* (4모듈·byte-identical·7 소비처 재배선·Codex clean·4323 회귀 0)
- [x] ✅ **discovery/classify** ← scanner/pipeline/candidate_type_classifier (byte-identical + 보완[vwap div-by-zero 가드]·Codex clean·pytest 4324)
- [x] ✅ **discovery/orchestration** ← scanner/pipeline/{scan_orchestrator,provider_bundle} + scanner/live_providers (3모듈 byte-identical·Codex 이동 clean·순환 0·4327 회귀 0) ⚠️Codex C count-mismatch→§5b deferred(05)
  - **⇒ discovery stage 완료** (gates·classify·providers·orchestration ✅)
- [x] ✅ **discovery/providers** ← scanner/datasources/ (20파일·rename datasources→providers·41 재배선·Codex 이동 clean·4324 회귀 0) ⚠️3 MAJOR parser 버그 적출→§5 보완 backlog

### engine/02_signals/  (route·specialist·enrich)
- [x] ✅ **signals/specialists** ← scanner/specialists/ 폴더(39) + 루트 6(anchored_vwap·connors_rsi·htf_support·weekly_bars·level_confluence·intraday_signals) (45파일 R100·Codex 이동 clean·순환 0·4327) ⚠️Codex I lookahead(6 디텍터)→§5b
  - **⇒ 02 signals stage 완료** (factors·flow_signals·fundamentals·event·enrich·route·indicator_feed·specialists ✅ · breadth만 03 재이관)
- [x] ✅ **signals/factors** ← scanner/{rs_rating,factor_momentum} (byte-identical R100·Codex clean[이동+lookahead/div0/NaN]·4327 회귀 0)
- [x] ✅ **signals/flow_signals** ← scanner/{broker_flow,supply_flow,foreign_member_trend,credit_balance,short_interest,execution_strength,order_book_imbalance,close_strength} (8모듈 byte-identical R100·Codex 이동 clean·4327) ⚠️Codex credit lookahead(providers)→§5b
- [x] ✅ **signals/fundamentals** ← scanner/{piotroski,sue_pead,dart_disclosure} (3모듈 byte-identical R100·Codex 이동 clean·4327) ⚠️Codex E/F(인접 모듈)→§5b
- [x] ✅ **signals/event** ← scanner/news_velocity (byte-identical R100·Codex clean·4327)
- [x] ✅ **signals/enrich** ← scanner/signal_enrichment/ 패키지(6 서브+__init__) + scanner/pipeline/enrich_runner (R100·Codex clean·re-export 73 보존·4327) ⚠️breadth transitional 동거→03서 engine/market_context로 재이관
- [x] ✅ **signals/route** ← scanner/pipeline/{engine_router,specialist_runner} (byte-identical R100·Codex 이동 clean·dot+패키지-import·4327) ⚠️Codex G/H→§5b
- [x] ✅ **signals/indicator_feed** ← execution/kis_indicator_feed (byte-identical R100·**Codex /codex-safety clean**[order-path 인접·order_loop API 보존·read-only 불변]·4327)

### engine/03_market_context/  (regime·breadth·sector·매물대)
- [x] ✅ **03/market_context** (완료 8/8): **breadth ✅**(enrich→market_context 재이관·R100) · **market_breadth ✅**(scanner→market_context·R100·breadth 과도기 ref 해소·Codex clean) · **sector_rs ✅**(scanner→market_context·R100·소비처 3+test·Codex clean) · **theme_cluster ✅**(scanner→market_context·R100·measure-first substrate·inventory 경로 갱신·Codex clean) · **market_context_builder ✅**(scanner/pipeline→market_context flat·R100·소비처 2[scan_orchestrator·test]·순환 없음·Codex clean) · **kospi_regime ✅**(v3_trader/activation→market_context·R100·첫 v3_trader→engine·order_loop/observe_loop 무변경[regime=LABEL only]·/codex-safety clean) · **kospi_regime_feed ✅**(v3_trader/execution→market_context·R100·order_loop:108/observe_loop:81 import-only 변경·과도기 ref[kis_client/kis_index_records]·순환 0·/codex-safety clean) · **kis_index_records ✅**(v3_trader/execution→market_context·R100·kospi_regime_feed 과도기 ref engine→engine 해소·순환 0·Codex clean) · shared/quant/market_regime 소비 · **⇒ 03 stage 종료**
  - 참고: scanner/specialists/{overhead_supply,limit_up}는 per-candidate라 02 잔류 ★D3(권고: 02)

### engine/04_ranking_scenario/  (aggregate·rank·scenario·thesis)
- [x] ✅ **04/ranking** (완료): **family_score_aggregator ✅**(scanner/pipeline→engine/ranking flat·R100·engine/ranking 패키지 신설·Codex 이동 clean·B 2건[H 재확인·J 신규]→§5b) · **candidate_ranker ✅**(scanner/pipeline→engine/ranking·R100 SHA·소비처 3·순환 0·family 동결 유지·Codex clean·과도기 ref 3[models·quality_reversal_cohort 잔여]) · **activation_policy ✅**(scanner→engine/ranking·R100 SHA·소비처 3·candidate_ranker 과도기 ref engine→engine 해소·순환 0·Codex clean)
- [x] ✅ **04/thesis** (완료): **thesis_store ✅**(scanner→engine/ranking·R100 SHA·소비처 12 재배선·순환 0·Codex 이동 clean·B-1 MAJOR[load() corrupt-file 예외 정규화 누락]→§5b-K) · **thesis_tracker ✅**(scanner→engine/ranking·R100 SHA·소비처 2·순환 0·lookahead 없음·Codex clean) · **thesis_classifier ✅**(scanner/pipeline→engine/ranking·R100 SHA·소비처 2·순환 0·geometry 가드·Codex clean)
- [x] ✅ **04/cohorts** ← scanner/quality_reversal_cohort (R100 blob SHA·소비처 3·candidate_ranker 과도기 ref engine→engine 해소·순환 0·family inert·Codex clean) · **⇒ 04 ranking_scenario stage 종료(3 work-unit ✅)**

### engine/05_boundary_write_manifest/  (WRITE)
- [x] ✅ **05/write** ← scanner/pipeline/candidate_writer → engine/boundary (이동 R100 `9d2c0f9` + §5b-C fix[CandidateWriteResult written_count·ScanReport.candidate_count truthful·회귀 2·4331]·Codex A/B clean·§5b-C2[reject-side] deferred) · ⚠️shared/candidates/*.json 계약·atomic 보존 · **⇒ 05 boundary stage 종료**

### engine/06_activation_watch/  (load·activation·watch·invalidation)
- [~] 🔧 **06/candidate_loader**: **패키지 이동 ✅**(trader/candidate_loader{loader,models,__init__} 통째→engine/activation/candidate_loader·models R100·소비처 6 재배선·observe_loop lazy import·/codex-safety clean) · ⏳ candidate_state(S-B1 reducer)+observe_loop CandidateReloader 이관(위치결합 해소)=byte-identity 초과 별도 슬라이스 보류
- [x] ✅ **06/activation** ← trader/activation/{activation_engine,conditions,defaults,models,rvol_band} → engine/activation/activation (패키지 통째 R100·order-path 소비처[order_loop:94-95·observe_loop:66-70·entry_decider·orchestrator] import-only·rvol_band→adaptive 과도기·순환 0·/codex-safety clean·게이트 계약 보존)
- [x] ✅ **06/watch** ← trader/watch/{watcher,watch_queue,invalidation,engine_lens,models} → engine/activation/watch (패키지 통째·engine_lens/invalidation/models R100·order-path[order_loop:178·observe_loop:117-119·orchestrator·observe_scheduler] import-only·watch→entry_decider/feed 과도기·순환 0·/codex-safety clean·invalidation veto 위치 불변) · **⇒ 06 activation_watch stage 종료(3 work-unit ✅)**

### engine/07_risk_allocation/  (risk·sizing·allocator·capital) ★order-path 검수 최상
- [x] ✅ **07/risk** ← trader/risk/{risk_engine,risk_score_tracker,kill_switch,trading_arm,models} → engine/risk (flat·collision-free·4 byte-identical+risk_engine intra-import·order-path[order_loop:135-139·entry_decider·orchestrator] import-only·adaptive 과도기·순환 0·hard-block 순서 보존·kill_switch fail-safe·MAX_ARM_MINUTES=720·**/codex-safety+/codex-redteam clean**·codex-safety.md 경로 갱신[drift audit])
- [x] ✅ **07/sizing** ← trader/position/risk_sizer → engine/risk/risk_sizer (★D14·R100 SHA256·order-path[order_loop:144·entry_decider·orchestrator·observe_loop·position __init__ re-export] import-only·SL↔수량 역비례+1R 고정·tier 경계 불변·순환 0·/codex-safety clean)
- [x] ✅ **07/capital**: **capital_accounting ✅**(trader/runtime→engine/risk·byte-identical cmp_exit=0·gross SSOT·order_loop:145 import-only·feed/position_store 과도기·순환 0·/codex-safety clean) · **portfolio_allocator ✅**(engine.shared.quant→engine/risk·R100 SHA-256·measure-first substrate·소비처 test만·순환 0·계약 fail-loud·Codex clean) · **⇒ 07 risk_allocation stage 종료(risk·sizing·capital 3 work-unit ✅)**

### engine/08_entry_execution/  (decide·submit·OSM·reaper·tranche) ★order-path 검수 최상
- [x] ✅ **08/entry** ← trader/entry/{entry_decider,limit_reaper,tranche_plan} → engine/entry (패키지 통째·entry_decider R100·order-path[order_loop:109·observe_loop:75·orchestrator·observe_scheduler] import-only·watch 과도기 ref engine→engine 해소·순환 0·/codex-safety+/codex-redteam: migration clean·B-1 MAJOR[trigger fail-open·pre-existing·unreachable]→§5b-L)
- [x] ✅ **08/execution** (파일별·bases-first→engine/entry/execution/ sub-package·11 order-path 모듈 완료): **paper_broker ✅**(R100·base·25 소비처·§5b-M) · **order_state_machine ✅**(R100·OSM·12 소비처·전이 계약 보존·/codex-safety+/codex-redteam clean) · **broker_order_view ✅**(R100·base·7 소비처 import-only·/codex-safety+/codex-redteam clean) · **order_reconciler ✅**(R100 SHA256·512줄·5 소비처 import-only·PRICE_UNAVAILABLE fail-closed 보존·codex-safety.md 경로 갱신·/codex-safety+/codex-redteam clean) · **order_sidecar ✅**(R100 blob·271줄·2 소비처 import-only·kis_paper_broker_view 과도기 backward ref[순환 0]·/codex-safety+/codex-redteam clean) · **protective_order_manager ✅**(R100 SHA256·348줄·미배선[test만]·Codex 이동 clean·B-1 check_all staleness[unwired·계약모호]→§5b-N) · **entry_gate ✅**(R100 SHA256·76줄·자기완결·4 소비처 import-only·naked 차단 합집합 보존·/codex-safety+/codex-redteam clean) · **position_ownership ✅**(R100 hash·76줄·5 소비처 import-only·kis_order_records 과도기[shim·순환 0]·BOT_OWNED/EXTERNAL 격리 보존·/codex-safety+/codex-redteam clean) · **kis_order_view ✅**(R100 SHA·100줄·소비처 test만·transitional 0·순환 0·Codex clean) · **kis_paper_broker_view ✅**(R100·239줄·5 소비처 import-only·order_sidecar 과도기 ref engine→engine 해소·kis_order_records 과도기·순환 0·green·/codex-safety+/codex-redteam[xhigh] clean·byte-identity 확정·exit-view 행위 불변; MINOR=문서 stale ref 2건[AGENTS.md:149·module_map.md:134]→migration-end 일괄) · **kis_order_client ✅**(R100·gated submit·소비처 4[order_loop:124+test 3]·kis_auth/config/transport 과도기 backward ref[engine→v3_trader·순환 0]·codex-safety.md+kis_client/__init__ docstring 갱신·/codex-safety+/codex-redteam[xhigh] clean·게이트 불변[env!=paper·enable_trading·매호출]·tick[buy↓sell↑]·no-retry·fail-closed 보존)·**⇒ 11 order-path 모듈 전부 ✅** · ⚠️**8 KIS read-only stack**(kis_auth/client/config/transport/feed/daily_records/minute_feed/order_records)=architecture.md대로 잔류(engine/shared/kis 승격 deferred)
- [x] ✅ **08/assembly** ← trader/loop/{position_factory,signals_assembler} → engine/entry/assembly/ (R100 byte-identical·소비처 4 재배선[orchestrator·order_loop:135·observe_loop·test]·position.models/feed.models 과도기 backward ref[engine→v3_trader·순환 0]·/codex-safety+/codex-redteam[xhigh] clean·build_position W1[fill에서 R 재계산]/W2[stop≥fill reject]/typed-reject 불변·signals_assembler W3[sourceless 5키 미날조] 보존·pytest 4331; ⚠️validate_state.py:81 PATH_IMPACT regex의 `v3_trader/loop/position_factory` stale→owner T1 거버넌스 regex 일괄[Stage1 선례]·docs stale[module_map:110·phases_archive:588]→migration-end)
- [x] ✅ **08/order_loop(order_tick 4-phase 분해 완료)** ← trader/runtime/order_loop의 order_tick 733줄 4-phase 추출 ★D11 attended·flow/08 plan(27f7ee8)·tail-first(ENTRY→ASSESS→PROTECT→SYNC)·order_tick 734→198줄(순수 composition)·각 단계 byte-identity SHA-256+pytest 4331 회귀 0+/codex-safety+/codex-redteam clean — **step1 ENTRY ✅**(`2a3eb47`·G 진입게이트+H 진입제출+RG-M2 gross→`_tick_entry`·verbatim byte-identity[헬퍼 파라미터명=로컬명·HEAD 2744-2877과 Codex "identical True"]·managed/ledger 동일 참조·CX-2 순서 보존·order_tick 734→618줄·pytest 4331 회귀 0·/codex-safety+/codex-redteam clean). **step2 ASSESS ✅**(`acdecf8`·MTM+daily-loss+equity-stale+A3 drawdown+G-0 kill-resting+holiday→`_tick_assess`·verbatim SHA-256 동일·session_open 입력↔출력 flip threading·ledger 참조 변형 지속·7 출력 unpack·CX-2 순서 보존·order_tick 618→474줄·pytest 4331 회귀 0·/codex-safety+/codex-redteam clean). **step3 PROTECT ✅**(`aec5d4e`·F manage+execute→`_tick_protect`·SHA-256 동일·managed in-place 보존·보호 SELL 시퀀스 불변·474→371줄·Codex clean) · **step4 SYNC ✅(분해 완료)**(`3f618b6`·daily-reset·auth·balance·ownership·snapshot/poll·reconcile·D'/D''·working-sets·naked·prune intents→`_tick_sync(...)->SyncPhaseResult`[16 출력]·verbatim SHA-256 동일[본문·preamble·post-SYNC tail 3구간]·16 출력 재주입 1:1·account_equity 입력↔출력·managed/ledger 참조 D'/D''/prune 지속·**fail-loud 보존**[AST try-block 0·auth/balance 예외 전파·durable save는 반환 後]·AccountCash import·order_tick 371→198줄·pytest 4331 회귀 0·/codex-safety+/codex-redteam clean[서브에이전트 적대검토 일치]). **⇒ order_tick god-function(733줄) 4-phase composition 분해 완료**(_tick_sync·_tick_protect·_tick_assess·_tick_entry·order_tick 734→198줄·동작 1bit 불변). **잔여 08분해**: order_loop 자체의 engine/ 이관은 12/runtime(observe_loop+order_loop 시간축 12-part)과 묶음·attended

### engine/09_position_management/  (manage·stop·TP·time-stop) ★order-path 검수 최상
- [x] ✅ **09/position** ← trader/position/{models,position_manager,stop_manager,take_profit_manager,time_stop} → engine/position (`b3a1a10`·git mv 패키지 통째·5파일 R100 byte-identical[import 경로/정렬만·AST-without-imports 항등 Codex 독립확인]·소비처 6 재배선[order_loop·orchestrator·position_store·position_factory·event_logs·dashboard_producer] import-only+test 12·**08/assembly 과도기 ref engine→engine 해소**[position_factory→position.models]·순환 0[engine.shared/risk/contracts 미참조]·불변식 보존[롱 stop raise-only·보호stop 우선·scale-out floor→HOLD·time_stop INITIAL_RISK-only+MFE 게이트·fail-loud]·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]; 잔여 stale ref=validate_state.py:79 주석·docs/module_map·phases_archive→migration-end/owner T1)
- [x] ✅ **09/position_store** ← trader/runtime/position_store → engine/position (`8f98380`·git mv 단일파일·**R100 SHA-256 byte-identical·편집 0**[self-ref 없음·engine.position.models 이미 engine·Holding 과도기 backward ref 유지]·소비처 6 재배선[capital_accounting·order_loop+test 4] import-only·**★07/capital 과도기 ref engine→engine 해소**[capital_accounting→position_store]·순환 0[capital_accounting→engine.position.__init__→engine.risk.risk_sizer deadlock 없음·risk/__init__ 빈·import smoke green·Codex trace]·durable-state 계약 보존[RuntimeStateStore fail-loud vs cold-boot·build_rehydrate_plan 6버킷 fail-closed]·drift codex-safety.md 경로 갱신[test 강제]·pytest 4331 회귀 0·ruff clean·/codex-safety+/codex-redteam[xhigh] clean[C/M/m 0]; 부수: b3a1a10 test 7파일 I001 ruff 정정[직전 ruff 범위 tests/ 누락 미스]·잔여 stale=thesis_store.py:21 docstring→migration-end). **⇒ 09 position_management stage 종료(position·position_store 2 ✅).**

### engine/10_exit_attribution/  (exit·trade_journal·attribution)
- [ ] ❎ **10/attribution** ← shared/contracts/trade_journal + shared/quant/{trade_attribution,trade_journal_cohort} 소비 + **exit sink 신설**(order_loop fill 경로 emit·flow/10 plan e123717) ★attended·order-path

### engine/11_measurement_promotion/  (verdict·cohort·edge·promotion)
- [x] ✅ **11/reject_tracker** ← scanner/reject_tracker/* (17) → engine/measurement/reject_tracker (`1b94ae4`·engine/measurement 신설[첫 11 유닛]·git mv 패키지 통째 18파일·**전부 import-only**[AST-without-imports 항등 Codex 독립확인·models·signal_unit_registry 순수 rename·나머지 경로/정렬만]·측정 무결성[verdict·forward·cohort·stratified·FDR·look-ahead] 로직 무변경·소비처 재배선[scan_orchestrator ★engine→engine·scan_runner·thesis_cohort·run_eod_verdict+test 17]·과도기 backward ref 1건[improvement_loop:907 deferred 함수내부 `v3_discord.scanner.historical_replay`=미래 11/cohort·import-time 순환 0]·순환 0[engine.shared/discovery/quant 미역참조·smoke green]·git ls-files로 worktree 무접촉·pytest 4331 회귀 0·touched-set ruff clean·Codex 적대검수 clean·__init__ stale 주석 정정; 잔여 kis_minute_records:31 docstring→migration-end·무관 pre-existing scripts/probe_*.py I001 6건)
- [x] ✅ **11/cohort** ← scanner/{thesis_cohort,historical_replay} + trader/{adaptive/dynamic_threshold,audit/event_logs,runtime/observation_history} → engine/measurement (`26a2922`·5파일 git mv flat·**전부 R100 byte-identical·편집 0**[self-ref 없음]·빈 패키지 2개[v3_trader/adaptive·audit] __init__ git rm[각 1모듈뿐]·소비처 재배선 import-only[dynamic_threshold 패키지-레벨 `from v3_trader.adaptive import`→`from engine.measurement.dynamic_threshold import`=**★risk_score_tracker·rvol_band 과도기 backward ref engine→engine 해소**·event_logs:orchestrator/dashboard·observation_history:observe_loop·test 10]·**★improvement_loop:907 deferred historical_replay 과도기 ref engine→engine 해소**·순환 0[measurement/__init__ docstring-only=submodule import가 reject_tracker eager load 안 함·dynamic_threshold/event_logs 가 risk/activation/entry/position 역참조 0·smoke green·Codex trace]·git ls-files로 worktree 무접촉·pytest 4331 회귀 0·touched-set ruff clean·Codex 적대검수 clean[C/M/m 0]; 잔여 historical_replay→v3_discord.scanner.models.BarData 과도기[미래 scanner.models]·docs/flow prose→migration-end). **⇒ 11 measurement_promotion stage 종료(reject_tracker·cohort 2 ✅).**

### engine/12_time_orchestration/  (4-job·loop·scheduling·carry)
- [~] 🔄 **12/runtime** ← trader/runtime/{...} → `engine/orchestration/runtime/` (sub-package·docstring-only __init__). **leaf 인프라 7파일 ✅**(heartbeat·heartbeat_check·run_mode·run_context·observe_scheduler·candidate_state·supervisor·git mv R100·**로직 byte-identical**[원본 blob 대비 비-import/비-pathref 변경 0]·intra-deps[heartbeat_check→heartbeat·run_context→run_mode] engine→engine clean·transitional backward ref 0·소비처 15 재배선 import-only·codex-safety.md supervisor 경로 갱신[drift test 강제]·순환 0·import smoke·pytest 4438 회귀 0·ruff clean·자체검수[Codex 금지=owner]). **live_boot ✅**(git mv R100·로직 byte-identical[비-import/비-pathref 변경 0]·run_context/run_mode 이미 engine·v3_trader.execution.kis_* transitional backward ref[순환 0]·소비처 11 재배선 import-only[observe_loop·order_loop·probe·test 7]·rate_limiter docstring ref 갱신·pytest 4438 회귀 0·ruff clean). **잔여**: observe_loop(15·loop)·order_loop+trade_journal_sink(★order-path crown·4000줄·byte-identity 최후·focused 세션)·orchestrator·boot.
- [~] 🔄 **12/orchestration** ← trader/loop/orchestrator(TradingLoop) + scanner/{engine_registry,scan_profile} ★D8(오케스트레이션 메타) — **scanner-config 부분 완료**(`0f83c39`·engine/orchestration 신설·engine_registry+scan_profile 2파일 R100 byte-identical·편집 0·소비처 재배선 import-only[engine.discovery·engine.signals·v3_discord·test 7]·순환 0[__init__ docstring-only→orchestrator eager load 없음]·pytest 4331 회귀 0·Codex clean). **잔여 orchestrator.py(TradingLoop·31K) 연기**=미이동 v3_trader.feed/loop 참조 + order-path 인접 → feed/loop 이동 후 또는 attended.
- [ ] ❎ **12/boot** ← trader/main.py(엔트리포인트)

### 출력폴더 (얇게, 마지막)
> 🚨 **네이밍 충돌 발견(2026-06-22·owner 결정 대기)**: `pyproject.toml`이 `discord.py>=2.3`·`python-telegram-bot[job-queue]>=20.0`를 의존성으로 설치(known-first-party=engine·v3_discord·v3_trader·dashboard, **telegram/discord 제외**). sys.path[0]=''(repo root)가 site-packages보다 앞서므로 최상위 **`discord/`·`telegram/` 패키지는 설치 패키지를 shadow**한다 — **`discord/`는 v3_discord가 `import discord`(discord.py) 실사용 → 하드 브레이크**, `telegram/`은 python-telegram-bot shadow(현재 repo 직접 미사용이나 footgun). **dashboard/는 PyPI 아님→안전.** → discord/telegram 출력폴더는 비충돌 이름 필요(예: `out_discord/`·`notifiers/` 등) — 대표님 네이밍 결정 후 진행.
- [x] ✅ **out_discord/**(네이밍 owner 결정: discord/→**out_discord/**·discord.py shadow 회피) ← v3_discord/interface/{bot/commands/{scan,ops},formatters/{brief_formatter,discord_scan_formatter,ops_formatter},llm/ollama_advisor} + scanner/brief_writer (`997e101`·interface 서브트리+brief_writer git mv·9 R100 byte-identical+3 RM[ops/scan/llm __init__=내부 cross-ref rewire only]·★discord.py shadow 회피 검증[import discord→site-packages·out_discord.ext 오염 0]·소비처 import-only[main.py boot 잔류·test 5·내부 cross-ref repoint]·pyproject src+known-first-party 등록·순환 0·pytest 4331 회귀 0·Codex clean[C/M 0·__init__ docstring 정정]; coverage.run.source 미포함=dashboard/out_telegram 동일 패턴) — **v3_discord 잔류: main.py(boot·attended)·scan_runner·scanner/{__init__,pipeline}**
- [x] ✅ **out_telegram/**(네이밍 owner 결정: telegram/→**out_telegram/**·python-telegram-bot shadow 회피) ← trader/interface/telegram/alerts (`3fcaf9a`·패키지 통째 git mv·alerts.py R100 byte-identical[SHA-256·self-ref 0]·__init__ import-only·v3_trader/interface 제거[dead]·소비처 재배선 import-only[main·order_loop(order-path)·observe_loop·heartbeat_check+test 2]·pyproject ruff src+isort known-first-party 등록·충돌 해소 확인[import out_telegram→repo·telegram→site-packages 독립]·순환 0·pytest 4331 회귀 0·Codex clean[C/M 0])
- [x] ✅ **dashboard/** ← trader/loop/dashboard_producer → dashboard/ (`1ede7d0`·기존 first-party dashboard/ 패키지에 producer 합류·R100 byte-identical·편집 0·소비처 1[orchestrator] import-only·순환 0[dashboard.app eager load 없음]·pytest 4331 회귀 0·Codex clean; dashboard_state 계약은 engine.shared.contracts 잔류[이미 이동]·잔여 docs prose→migration-end)

---

## 3. 결정 확정 (LOCKED — 대표님 승인 2026-06-21)

| # | 결정 | **확정** | 이유 |
|---|---|---|---|
| D1 | `02/flow_signals` 별 폴더 신설(수급/microstructure 8개) | ✅ **신설** | KR 수급·호가 = 차트패턴과 직교축 |
| D3 | overhead_supply·limit_up = 02 vs 03 | ✅ **02 잔류** | per-candidate KeyLevels(스캔-와이드 아님) |
| D7 | datasources(fetch 20) = shared vs 01/providers | ✅ **01/providers** | 데이터 fetch=발굴 입구 |
| D11 | order_loop 08/12 분해 | ✅ **attended·후순위** | 733줄 god-fn·order-path. ⚠️**나중에 제대로 처리**(대표님 지침) — 봇가동 後 flow/08 plan |

> 그 외(D2 dart→02·fundamentals, D4 breadth 폴더쪼갬→03, D5 orchestrator→01, D6 provider_bundle→01, D8 registry/profile→12,
> D14 risk_sizer→07/sizing, kospi_regime→03 유지, thesis_cohort→11 유지, re-export shim 폐기)도 권고대로 확정.

---

## 4. 안전·검증 규율

- 각 루프: 자료조사(flow/NN/research/<폴더>.md) → 구현계획(flow/NN/plan/<폴더>.md) → 이동·보완 → 검수(Codex+자체, order-path 최상) → 재검수 → pytest 회귀 0 + ruff → plan을 완료보고서로 → 이 파일 ✅ → 커밋(명시 pathspec).
- **로직 불변**: 단순 이관은 byte-identical(경로만). 알고리즘 보완은 별도 표기·검수.
- **shadow 불변식 보존**: 실주문 submit(`kis_order_client`)은 ENABLE_TRADING 게이트 뒤. 0원·off라도 게이트 유지.
- **dead 아닌 미배선 substrate 4종 제거 금지**: portfolio_allocator·trade_journal_cohort·trade_journal·thesis_cohort.

---

## 5. Deferred (owner 게이트)

| 항목 | 사유 | 처리 |
|---|---|---|
| `scripts/aibrain/validate_state.py` regex `common/kis\|common/quant` → `engine/shared/kis\|quant` + `aibrain/engine/MANIFEST.sha256` re-bless | manifest 보호 파일 + protected_path(T1) · 훅이 자율 `manifest.py --generate` 차단 | **owner T1**: 순수 경로 rename 한정 자동 re-bless 승인됨(2026-06-22). owner가 `python scripts/aibrain/manifest.py --generate` 1회(또는 훅 우회) 실행 시 묶어 적용. order-path 안전분류는 파일명 기반이라 현재 무영향 |
| 서술 문서의 구경로 참조(`docs/module_map.md`·flow research citation 등 `v3_discord.scanner.*`/`v3_trader.*`) | v3_discord/v3_trader 구조 전체가 이동 중 → per-stage 갱신=낭비·일관성 깨짐 | **migration-end 일괄 재조정**(module_map은 engine/ 구조로 재작성). 드리프트 감사(.claude/ 범위)·pytest 무영향이라 비차단. provenance 표기("← scanner/X")는 정상=유지 |

## 5b. 데이터무결성 보완 (Codex 적출 2026-06-22 · 부분시장 빈응답 계약위반)

providers 이동 검수 중 Codex 배치 스캔이 적출한 **부분시장(KOSDAQ) 빈응답** 3건(KOSPI-only가 KR-wide로 둔갑 →
breadth/sector cohort·Track2 측정 오염). 맹신 금지로 3건 실코드 검증 → **#2·#3 수정완료, #1=owner 정책결정**.

| # | 위치 | 상태 | 처리 |
|---|---|---|---|
| 2 | `krx_breadth_provider.py` | ✅ **fix** | per-submarket `if not sub_rows: return None`(merge 전)·docstring "any-submarket-empty→None"·회귀 test_partial_submarket_empty_is_none. Codex clean(both-present 불변) |
| 3 | `live_providers.build_sector_rs_provider` | ✅ **fix** | per-market `if not mkt_rows: return None`(build_sector_members 전)·신규 test_live_providers.py(valid SectorClassRow로 실버그 충실 재현·Codex 지적 반영). Codex clean |
| 1 | `krx_bar_provider.get_universe_bars` | ⚠️ **owner 결정**(미적용·REVERT) | **실제 production 위험**(KR 계약=KOSPI+KOSDAQ인데 floor가 merged TOTAL만 검사→KOSDAQ outage 시 KOSPI-only universe로 소형주 통째 누락). 단 #2/#3 같은 docstring 계약 부재 + 기존 test fixture가 KOSDAQ={} 의존 + **universe provider 실패정책=정책결정**(fail-loud abort=그날 후보 0 vs degraded KOSPI-only+alert). 권고=fail-loud(데이터무결성). owner 택1 시 가드+fixture rework |
| C | `engine/boundary/candidate_writer.py` + `scan_orchestrator.py:464` | ✅ **fix 완료**(05·`<커밋>`) | **ScanReport.candidate_count** 부분 해소: write_candidate_file → `CandidateWriteResult(path, written_count)` 반환(written_count=실제 기록 수·quarantine 반영)·orchestrator candidate_count=written_count. 회귀테스트 2(thin-ranked written_count<min·==파일수). baseline 4329→**4331**. Codex 검수(A/B clean). |
| C2 | `scan_orchestrator.py:363` reject baseline + `reject_tracker`(RANK_QUOTA) | ⏳ **deferred**(MED·measure-integrity·focused/owner) | reject `UniverseBaseline.accepted_count`(="후보로 채택된 수")·RANK_QUOTA(=ranked[top_n:] 위치)는 여전히 pre-write `min(len(ranked),top_n)` 추정 → quarantine∧backfill 시 실제 written set과 어긋나 accepted_hit_rate 분모/RANK_QUOTA 분류 왜곡(verdict_runner:364). **근본**: writer가 accepted_symbols 노출 + reject를 실제 written set 기준 계산(+reject 블록을 write 후로 재배치=feasible[market_breadth:404<write:430]). measure-integrity 재설계라 분리. Codex 적출(2026-06-22 §5b-C 검수 중·내 "reorder 불가" 오판 정정) |
| D | `kis_credit_provider.py:119,142,54` (providers) | ⏳ **deferred**(MEDIUM·conditional) | `get_credit_balances(symbol,trading_date)`가 trading_date 받지만 `FID_INPUT_DATE_1=""`(최신 30건)·파서 date-cap 없음 → 과거 replay/backfill에 **미래 신용잔고 부착(lookahead)**. ⚠️라이브 scan은 정상(trading_date=today). **권고**: 파서 date-cap `date<=trading_date`(API-knowledge-free·안전) + replay에 live provider 주입경로 실재 확인 + 회귀테스트. Codex 적출·검증완료(2026-06-22 flow_signals 검수 중) |
| E | `kis_fundamentals.py:115-124` + `signal_enrichment/fundamentals.py:69` | ⏳ **deferred**(MEDIUM) | 최신 annual EPS None이면 `continue`→prior year를 latest로 승격 → SUE-PEAD가 stale EPS를 "현재 실적"으로 계산·태그. **권고**: 최신 결산 결측 시 stale 플래그/SUE omit. Codex 적출·검증완료(fundamentals 검수 중·이동 파일 무관) |
| F | `scan_runner.py:408,416,732` + `dart_client.py:172` + `live_providers.py:345` | ⏳ **deferred**(MEDIUM-HIGH·risk·owner 설계) | DART 공시 as_of=`latest_completed_date`(가격봉 완료일)로 고정 → 월요일 장전 스캔이 금요일까지만 조회 → **주말/장전 hard-risk 공시(상폐·횡령) fail-open**. ⚠️**설계결정**: PIT 일관성(완료봉 앵커) vs hard-risk 신선도(scan-time DART) — owner 택1. 권고=risk 필터는 scan-time as-of. Codex 적출·검증완료(fundamentals 검수 중·이동 파일 무관) |
| G | `specialist_runner.py:69,72` + `scan_orchestrator.py:318` | ⏳ **deferred**(MAJOR·availability·우선) | `run_all_specialists` handler 예외 미감쌈·comprehension → **한 specialist 엔진 예외가 전체 스캔 죽임**(zero candidates). enricher는 의도적 fail-soft(scan_orchestrator:317-325 주석·과거 Codex 감사)인데 specialist 미하드닝=평행 리스크(오버사이트 추정). **권고**: enricher 패턴 정렬(per-engine try→loud log+ranking-inert error vote `_not_implemented_engine` 동형)+회귀테스트. behavior 변경→focused 보완. Codex 적출·실코드 검증완료(2026-06-22 route 검수 중) |
| H | `engine/ranking/family_score_aggregator.py:27-28` + `candidate_ranker.py:115` (04) | ⏳ **deferred**(MEDIUM·latent) | `None` SpecialistVote → vote.family_scores/votes 무조건 접근 crash. 단 현 38 엔진 None 미생산=latent(빈 vote는 clean). 04 ranking 하드닝 패스서 가드. **Codex 재확인**(2026-06-22 family_score_aggregator 이동 검수·byte-identity 우선 보류). |
| J | `engine/ranking/family_score_aggregator.py:30` (04) | ⏳ **deferred**(LOW·latent) | `aggregate`가 `EngineFamilyScores` 0-100 계약 자체보장 안 함(`float(score)` passthrough). 실경계=`candidate_writer.py:122` self-validate가 쓰기 직전 차단 + family={} 동결로 production inert. Codex 적출(2026-06-22)·byte-identity 우선 보류(owner). |
| K | `engine/ranking/thesis_store.py:254` (04) | ⏳ **deferred**(MAJOR·contract·owner) | `WatchlistStore.load()`가 `json.JSONDecodeError`만 `ThesisStoreError`로 감쌈 → atomic_json read 경로의 `OSError/ValueError/TypeError/RecursionError`(non-UTF8·unreadable·huge-int digit-limit) 누설=fail-loud 계약 타입 깨짐. 영향=ops `/watchlist`·`/journal`만 `ThesisStoreError` 번역(scan 경로 broad-catch 안전망). **권고**: except 범위 `(OSError,ValueError,TypeError,RecursionError)`로 확장(killswitch fail-safe read 선례 동형)+회귀테스트. byte-identity 우선 보류. Codex 적출(2026-06-22 thesis_store 이동 검수) |
| L | `engine/entry/entry_decider.py:181-185` (08) | ⏳ **deferred**(MAJOR·order-path fail-open·owner) | `EntryDecider`가 `PULLBACK_LIMIT`만 분기하고 그 외(`else`)는 전부 `IMMEDIATE`(ENTER_NOW full_size). → `trigger=None`/`"bogus"` 등 `TriggerIntent` 계약 위반 시 **fail-OPEN(시장가 진입)**, fail-closed 아님(Codex 재현). 단 현 `Watcher`(watcher.py:49,195,223)는 항상 enum 반환→**production 미도달**(unreachable·이동으로 새로 생긴 결함 아님). **권고**: 명시 `IMMEDIATE` 분기 + `else`는 REJECT/BLOCK fail-closed(방어심층)+회귀테스트. byte-identity 우선 보류. Codex 적출(2026-06-22 entry 이동 /codex-redteam) |
| M | `engine/entry/execution/paper_broker.py:139,169,179,193` (08) | ⏳ **deferred**(MED·paper-broker 입력검증·owner) | paper_broker 입력검증 갭 3종(Codex 적출·전부 pre-existing byte-identical·비현실 입력): ①음수 `limit_price`(BUY/SELL LIMIT이 `_slip` 검증 없이 `_fill`→음수 gross·net_cash 부호반전) ②`qty` float 미강제(entry_decision_schema:107은 `<1`만·kis_order_client `int(qty)` 절삭) ③과대 `slippage_bps`(MARKET SELL `price-delta` 후 재검증 없음→음수 fill_price). shadow paper·계약경계 robustness. **권고**: limit_price>0·qty int·fill_price>0 fail-loud 가드+회귀테스트. byte-identity 우선 보류. Codex 적출(2026-06-22 paper_broker 이동 /codex-redteam) |
| N | `engine/entry/execution/protective_order_manager.py:299,330` (08) | ⏳ **deferred**(LOW·unwired·contract-ambiguous·owner) | `check_all()`이 incremental(전달 intent만 갱신)이라 배치서 사라진 기존 blocked 심볼 미제거(`check_all([])` 후 `symbols_blocked()`=["AAA"] 잔존·Codex 재현). **snapshot 계약이면** 청산/제거 심볼이 신규진입 계속 차단=staleness. 단 POM **미배선**(소비처 test만·order_loop은 `_stale_protection`+`protective_blocked()` 콜백 별도)·현 test가 incremental 계약 인코딩(by-design 가능). POM 배선(Phase 5C·attended) 시 owner가 snapshot vs incremental 확정. byte-identity 우선 보류. Codex 적출(2026-06-22 POM 이동) |
| I | `engine/signals/specialists/{head_shoulders_top,triple_bottom,symmetrical_triangle,price_channel,descending_triangle,vcp}.py` | ✅ **fix 완료**(Codex 2R) · ⏳ 4 drift-guard 후속 | 최신봉을 pivot 구조 확정∧breakout 동시사용=circular leak. **6 디텍터 구조 확정을 `base[:-1]`/`bars[:-1]`로 정렬**(double_top/rectangle 동형·최신봉은 breakout 트리거만). Codex R1(pivot 6 정확·repro 무효화)→**잔여 leak 2건 적발**(price_channel containment range(n)·vcp base_vols)→R2 수정 검증. 회귀테스트 2(head_shoulders·triple_bottom·pytest 4329). ⏳follow-up: sym/channel/desc/vcp drift-guard(custom short-final-leg, 테스트 커버리지만·fix는 검증됨). 봇 off |

> 검증: pytest 4327(4324+신규 3)·ruff clean·Codex 재검수(#2/#3 clean·#1 risk 인정·#3 테스트 충실화 반영).
