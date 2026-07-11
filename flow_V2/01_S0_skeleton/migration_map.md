# S0 이주 지도 — engine/ 309 + 운영표면 + shared/ 데이터 전수 매핑표

> 작성 2026-07-11 (S0 coder). 산출물 = 이 문서 1개. **코드 이동·수정 0건** (설계만).
> 근거 = [00_MASTER_PLAN.md](../00_MASTER_PLAN.md) §2-A 목표 트리 · §4 D1~D5 · §5 로드맵.
> 원칙 A 준수: 파일 경로·처분은 `git ls-files` 실측 + shim 판별은 파일을 직접 열어 확인(v3_trader/execution 각 파일 docstring 인용).
> **처분·목표위치는 제안(proposal)** — 폴더 규칙과 어긋나는 판정·소유권 모호 항목은 §2 UNRESOLVED로 분리, lead 확정 대기(임의 확정 금지).

> **★역할 재정의 (owner 2026-07-11 #2 — 이 문서의 지위)**: 이 지도는 **재배치 명령서가 아니라 로직 유실 방지
> 인벤토리**다. 재설계 목표 = 각 단계에서 신 구조 파일을 새로 만들며 변형·보완·업그레이드(무작정 옮기기 금지 —
> MASTER §5 이주 철학). 따라서 처분 enum을 이렇게 읽는다: **MOVE = "로직 승계 대상(신 파일로 재작성하며 개선,
> 원본은 참조 원료)"** / **MOVE-BI = 안전 불변식 구현체만 거동 보존(진짜 byte-identical)** / REWRITE·RETIRE·
> KEEP+REPATH·DATA는 종전 의미. 각 단계 착수 시 이 표로 "빠뜨린 로직 없음"을 검증하되, 승계 형태(개선·통합·
> 분해)는 그 단계 research→plan이 결정한다.

---

## §1. 요약 카운트

### 1-A. 처분(disposition)별 — 매핑 대상 총계

| 처분 | 뜻 | 파일 수 |
|---|---|---|
| **MOVE** | 그대로 + import 재배선 | 176 |
| **MOVE-BI** | byte-identical (안전코어: risk·quant) | 26 |
| **REWRITE** | 신 구조 재작성 | 33 |
| **RETIRE** | 폐기 (shim·중복 진입점) | 12 |
| **KEEP+REPATH** | 테스트 — 로직 보존·경로만 갱신 | ~206 (tests) |
| **REWRITE(test)** | 테스트 — 경계 결합 재작성 | ~92 (tests) |
| **DATA** | 데이터 디렉터리 재편 | 3 dir |

> 코드(비-test) 총계 = MOVE 176 + MOVE-BI 26 + REWRITE 33 + RETIRE 12 = **247 코드 파일** + 데이터 3 dir.
> tests 311 = KEEP+REPATH ~206 + REWRITE(test) ~92 + fixtures/conftest 13(경로만). tests 정확 분할은 S4/S7 확정(§2-U9).

### 1-B. 귀속 스테이지별 (코드 파일)

| 스테이지 | 범위 | 코드 파일 수 |
|---|---|---|
| **S1** shared·observe·levels | trade/shared 37 + observe 48 + levels 1 | 86 |
| **S3** strategy | signals 82 + ranking 9 + strategy 3 + strategy_catalog 1 | 95 |
| **S4** entry·risk·execute·infra 러너 | entry 20 + activation 14 + risk 10 + execute(kis8+entry-exec2+v3_trader real·shim 9) + infra 19 + candidate 경계 5 | 82 |
| **S5** manage·learn | position 12 + measurement 29 + exit_attribution 6 + thesis(store·tracker) 2 | 49 |
| **S6** 표면 | discord(main+out_discord 12) + telegram 2 + dashboard 12 | 26 |
| **S2** 워치리스트 | (신설 SSOT — 이주 아님·기존 파일 0) | 0 |

> S2는 신설(D2 watchlist SSOT)이라 이주 대상 파일이 없음. thesis_store/tracker는 D2에 따라 learn(S5) 귀속(§2-U3).
> 합계 = 86+95+82+49+26 = **338** (일부 파일이 execute/observe 경유로 2 스테이지 표에 중복 계상 — 실 파일 247, §전수검증 참조).

---

## §2. UNRESOLVED — lead 판정 대기 (임의 확정 금지)

| # | 항목 | 쟁점 | 후보 |
|---|---|---|---|
| **U1** | `engine/entry/execution/` 주문머신 8종 (broker_order_client·broker_order_view·order_state_machine·order_reconciler·order_sidecar·protective_order_manager·position_ownership·paper_broker) | 폴더 규칙 = "engine/entry 22 → trade/entry/, 단 kis_order_client* → execute". 그러나 이들은 의미상 **주문 집행 머신**(execute/ 성격)이지 진입 결정(entry/)이 아님. §3-J latent coupling — entry/ 배치 시 execute 단일화 원칙과 어긋남 | (a) 규칙대로 trade/entry/execution/ 유지 (b) trade/execute/로 승격 → **lead 판정** |
| **U2** | `kis_order_view.py`·`kis_paper_broker_view.py` | 플랜 glob `kis_order_client*`는 view 미포함. 두 파일은 KIS 주문 응답 view = execute 스택 소속 자연스러움 | trade/execute/ 제안(§본문 표기) 확정 필요 |
| **U3** | `engine/ranking/thesis_store.py`·`thesis_tracker.py` | 폴더 규칙 ranking→strategy vs D2 "thesis_store는 측정 저널로 존치(learn/ 귀속)". 두 규칙 충돌 | D2 우선 → trade/learn/ 제안. thesis_classifier.py는 전략 판정 → strategy 유지 |
| **U4** | `engine/shared/contracts/strategy_catalog.py` | 실 위치=shared/contracts, 플랜 텍스트는 "strategy_catalog…→trade/strategy/"(D3 결정핵). firewall 파생(entry authority)과 결합 | trade/strategy/ 제안. shared 잔류 시 D3 결정핵 분산 |
| **U5** | `engine/shared/contracts/candidate_schema.py`·`candidate_brief.py` | candidate 파일경계 폐기(S4)로 candidate 계약이 시나리오 큐 스키마로 승계. schema를 MOVE(shared)할지 REWRITE(scenario_queue 스키마)할지 | S4에서 확정 — 잠정 MOVE+S4재검 |
| **U6** | `engine/signals/indicator_feed/kis_indicator_feed.py` | signals→strategy 규칙이나 실체는 KIS 라이브 피드(observe/execute 데이터 성격) | trade/strategy/ 제안 vs observe/ 재배치 — lead |
| **U7** | `v3_trader/execution/{kis_daily_records,kis_feed,kis_minute_feed}.py`·`feed/replay_feed.py` | 실구현 확인(docstring). 시세 read 피드 = observe/ 성격 vs 플랜 "실구현→trade/execute/" | trade/execute/ 제안, observe/ 대안 — lead |
| **U8** | `engine/orchestration/{orchestrator,engine_registry,scan_profile}.py` | orchestration→infra 규칙이나 engine_registry는 signals/route 소속(EngineSpec 등록)·orchestrator는 스캔 파이프라인 | infra 제안. engine_registry→strategy 대안 검토 |
| **U9** | tests ~92 boundary 집합의 KEEP-vs-REWRITE 정확 분할 | 플랜 추정 ~92. 순수 파서 성격(test_kis_daily_records·test_kis_minute_records·test_kis_order_records)은 KEEP+REPATH 가능. 정확 멤버십은 S4/S7 재기준선 시 확정 | S4/S7 — §4 본문은 패턴 집합만 제시 |
| **U10** | `out_telegram/alerts.py` 분할 지점 | 플랜 "코어 sink=trade/infra/notify · 표면=telegram/". 단일 파일을 2폴더로 분할 = REWRITE. 분할 경계(BackgroundNotifier 4주입점 vs 포맷) 확정 필요 | S6 — REWRITE로 표기 |

### §2-b. lead 판정 (Fable 2026-07-11 — 전건 확정, 이주 착수 가능)

| # | 판정 | 근거 |
|---|---|---|
| U1 | **(b) trade/execute/** — 주문머신 8종 전부(paper_broker 포함: shadow 체결 모델도 브로커 어댑터의 한 모드) | entry/=결정(시나리오 큐·진입 판단)만, 주문 생애주기=집행. §3 불변식 3(발주 단일 지점) 정합 — §3-J latent coupling 사전 제거 |
| U2 | **trade/execute/** 확정 | U1과 동일 스택 |
| U3 | **trade/learn/** 확정 (thesis_classifier는 strategy/ 유지) | D2 역할분리 우선(측정 저널 vs 워치리스트 SSOT) — R6 이원화 방지의 물리적 집행 |
| U4 | **trade/strategy/** 확정 | D3 결정핵 집중. entry-authority 파생의 소비처(risk/execute) 재배선은 S3에서 검증 |
| U5 | 잠정 **MOVE(S1, trade/shared/contracts)** + S4 REWRITE 재검 확정 | 파일경계 폐기 전까지 계약은 유효. S4에서 시나리오 큐 스키마로 승계 판정 |
| U6 | **trade/observe/** — KIS 라이브 피드는 관측 데이터 소스 | 경계 기준 = "데이터 수집(observe) vs 신호 계산(strategy)". 폴더규칙(signals→strategy)보다 의미 우선 |
| U7 | **trade/observe/feed/** — 시세 read 피드 4종(replay 포함) | execute/는 주문 측 어댑터 전용. 시세는 관측. ⚠️ 이에 따라 **KIS read 1차요소(config·auth·transport·read client·rate_limiter)는 trade/shared/kis/로 귀속**(observe·execute가 공용 의존, 상호 의존 0 — MASTER §2-A 동기 수정) |
| U8 | scan_profile → **trade/observe/**(S1 이주 완료) · engine_registry → **trade/strategy/**(S3 REWRITE) · **orchestrator.py = LoopParams(order-path config·order_loop 소비) → S4 order-path 귀속(트랙B 반증 2026-07-11)** — observe 아님 | 스캔 실행 구성=관측, EngineSpec 등록=신호 라우팅. orchestrator.py는 폐기된 Phase-5A 루프의 order-path risk config 잔재(소비자 order_loop.py 유일)로 재확인 → observe 취소 |
| U9 | 승인 — S4/S7 확정(패턴 집합만 유지) | 재기준선 시 실패집합 ⊆ 비교(R2)와 함께 |
| U10 | 승인 — S6 REWRITE. 분할 경계 원칙 확정: trade 내부=채널-중립 sink 인터페이스+BackgroundNotifier 비차단 계약만, Telegram HTTP·포맷=telegram/ | alerts.py:11-19 안전계약("trading에 절대 영향 없음") 승계 |

---

## §3. 본문 매핑표 (폴더별)

> 표 열: 현 경로 | 새 위치 | 처분 | 스테이지 | 비고. 그룹 행은 [n파일]로 파일 수 명기.

### 3-1. engine/shared/ → trade/shared/ (kis·market_data 제외) — S1

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/__init__.py | trade/__init__.py | MOVE | S1 | 패키지 루트 |
| engine/shared/__init__.py | trade/shared/__init__.py | MOVE | S1 | |
| engine/shared/contracts/ [10파일: __init__·candidate_brief·candidate_schema·dashboard_state·entry_decision_schema·feed_models·grant_reconstruction·market_context·scanner_models·trade_journal] | trade/shared/contracts/ | MOVE | S1 | candidate_schema·candidate_brief S4 재검(U5) |
| engine/shared/contracts/strategy_catalog.py | trade/strategy/ | MOVE | S3 | **폴더규칙 이탈** — D3 결정핵(U4) |
| engine/shared/indicators/ [2파일: __init__·daily_indicators] | trade/shared/indicators/ | MOVE | S1 | |
| engine/shared/quant/ [16파일: __init__·backtest·chandelier·cost_model·cross_validation·information_coefficient·market_regime·multi_horizon·multiple_testing·overfitting·risk_metrics·slippage·stratified_test·trade_attribution·trade_journal_cohort·triple_barrier] | trade/shared/quant/ | MOVE-BI | S1 | 순수 quant 커널 |
| engine/shared/utils/ [7파일: __init__·atomic_json·kr_tick·log_partition·logging·provenance·time_utils] | trade/shared/utils/ | MOVE | S1 | |
| engine/shared/utils/env_loader.py | trade/shared/utils/env_loader.py | REWRITE | S4 | Discord/Trader EnvGuard = 방화벽 재정의(§2-C D1) — 단일 프로세스 boot guard 재작성 |

### 3-2. engine/shared/kis/ → trade/shared/kis/ — S1 (U7·2026-07-11 S1 확정)

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/shared/kis/ [8파일: __init__·auth·client·config·holiday_calendar·order_records·rate_limiter·transport] | trade/shared/kis/ (U7·2026-07-11 S1 확정) | MOVE | S1 | read-only KIS 공유 스택 — observe·execute 양쪽 공용 의존(상호 의존 0)이라 shared 귀속(§2-b U7). httpx 로거 음소거 순서 보존(feedback-http-client-secret-leak). **S1-W1 이주 완료(경로)** |

### 3-3. engine/discovery/ + market_context/ + shared/market_data/ → trade/observe/ — S1

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/discovery/__init__.py | trade/observe/__init__.py | MOVE | S1 | |
| engine/discovery/classify/ [2파일: __init__·candidate_type_classifier] | trade/observe/classify/ | MOVE | S1 | |
| engine/discovery/gates/ [5파일: __init__·cheap_scout_runner·data_quality_gate·stock_status·universe_filter] | trade/observe/gates/ | MOVE | S1 | |
| engine/discovery/orchestration/ [4파일: __init__·live_providers·provider_bundle·scan_orchestrator] | trade/observe/orchestration/ | MOVE | S1 | scan_orchestrator S4 러너 통합 시 호출부 재배선 |
| engine/discovery/providers/ [23파일: __init__·dart_client·kis_broker_provider·kis_credit_provider·kis_frgnmem_provider·kis_fundamentals·kis_intraday_provider·kis_order_book_provider·kis_quote_feed·kis_stock_status_provider·krx_bar_provider·krx_board_context·krx_breadth_provider·krx_factor_provider·krx_investor_flow·krx_ohlcv·krx_rs_provider·krx_sector·krx_session·krx_short_interest·krx_universe·naver_news] | trade/observe/providers/ | MOVE | S1 | KIS provider는 execute/kis 스택 의존 → import 재배선 |
| engine/market_context/ [10파일: __init__·board_context·breadth·kis_index_records·kospi_regime·kospi_regime_feed·market_breadth·market_context_builder·sector_rs·theme_cluster] | trade/observe/market_context/ | MOVE | S1 | kospi_regime_feed·kis_index_records = KIS 의존 재배선 |
| engine/shared/market_data/ [4파일: __init__·daily_bar·kis_minute_records·market_session] | trade/observe/market_data/ | MOVE | S1 | |

### 3-4. engine/strategy/ → trade/levels/ + trade/strategy/ — S1/S3

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/strategy/level_map.py | trade/levels/level_map.py | MOVE | S1 | 가격 좌표 SSOT (소비처 로컬 재계산 금지) |
| engine/strategy/__init__.py | trade/strategy/__init__.py | MOVE | S3 | |
| engine/strategy/strategy_spec.py | trade/strategy/strategy_spec.py | MOVE | S3 | |
| engine/strategy/trade_plan.py | trade/strategy/trade_plan.py | MOVE | S3 | 시나리오 산출(D3) — all-None 조건은 D3서 해소, 파일은 MOVE |

### 3-5. engine/signals/ → trade/strategy/ — S3

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/signals/__init__.py | trade/strategy/signals/__init__.py | MOVE | S3 | |
| engine/signals/enrich/ [6파일: __init__·enrich_runner·flow·fundamentals·intraday·momentum·news] | trade/strategy/signals/enrich/ | MOVE | S3 | |
| engine/signals/event/ [2파일: __init__·news_velocity] | trade/strategy/signals/event/ | MOVE | S3 | |
| engine/signals/factors/ [3파일: __init__·factor_momentum·rs_rating] | trade/strategy/signals/factors/ | MOVE | S3 | |
| engine/signals/flow_signals/ [9파일: __init__·broker_flow·close_strength·credit_balance·execution_strength·foreign_member_trend·order_book_imbalance·short_interest·supply_flow] | trade/strategy/signals/flow_signals/ | MOVE | S3 | |
| engine/signals/fundamentals/ [4파일: __init__·dart_disclosure·piotroski·sue_pead] | trade/strategy/signals/fundamentals/ | MOVE | S3 | |
| engine/signals/indicator_feed/ [2파일: __init__·kis_indicator_feed] | trade/strategy/signals/indicator_feed/ | MOVE | S3 | **kis_indicator_feed KIS 라이브 피드**(U6 — observe/ 재배치 후보) |
| engine/signals/route/ [3파일: __init__·engine_router·specialist_runner] | trade/strategy/signals/route/ | MOVE | S3 | D3 전략 부착 결정핵 재작성 시 specialist_runner 하드코딩 태그 정리 대상 |
| engine/signals/specialists/ [50파일: __init__·_swings·_util + adapters/[6: __init__·_helpers·breakout_volume·chart_patterns·cohort·reversion] + 41 패턴/지표: anchored_vwap·ascending_triangle·bull_flag·bull_pennant·connors_rsi·crr·cup_handle·descending_triangle·double_bottom·double_top·falling_wedge·fibonacci_levels·gapdown·gapup_continuation·head_shoulders_top·htf_support·intraday_signals·inverse_head_shoulders·island_bottom·level_confluence·limit_up·ma_levels·momentum·overhead_supply·oversold·price_channel·pullback·rectangle_breakout·reversal_confirmation·rounding_bottom·squeeze·swing_measurement·symmetrical_triangle·tail_reversion·trend_state·trend_template·triple_bottom·vcp·volume_dryup·volume_surge·weekly_bars·weekly_levels] | trade/strategy/signals/specialists/ | MOVE | S3 | 순수 신호 로직. chart_patterns.py 하드코딩 allowed_playbooks 태그는 D3 부착테이블로 이관(파일 MOVE 후 결정핵 재배선) |

### 3-6. engine/ranking/ → trade/strategy/ (thesis_store·tracker 예외) — S3/S5

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/ranking/ [9파일: __init__·activation_policy·candidate_ranker·factor_normalize·family_score_aggregator·quality_reversal_cohort·screeners·swing_score·thesis_classifier] | trade/strategy/ranking/ | MOVE | S3 | D3 결정핵 통일 — candidate_ranker·screeners 부착 배선 재작성 대상 |
| engine/ranking/thesis_store.py | trade/learn/thesis_store.py | MOVE | S5 | **폴더규칙 이탈** — D2 측정 저널로 존치(U3) |
| engine/ranking/thesis_tracker.py | trade/learn/thesis_tracker.py | MOVE | S5 | D2 측정 저널(U3). 신 watchlist SSOT와 역할 분리 |

### 3-7. engine/entry/ → trade/entry/ (kis_order_client* → execute) — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/entry/ [7파일: __init__·conviction·entry_decider·limit_reaper·loose_entry·tranche_plan + assembly/[3: __init__·position_factory·signals_assembler]] | trade/entry/ | MOVE | S4 | 진입 결정 로직 |
| engine/entry/execution/kis_order_client.py | trade/execute/kis_order_client.py | MOVE-BI | S4 | **실거래 차단 게이트**(OrderGateError 생성자 구조 게이트) byte-identical 이주(§3 불변식 1) |
| engine/entry/execution/kis_order_view.py | trade/execute/kis_order_view.py | MOVE | S4 | U2 |
| engine/entry/execution/kis_paper_broker_view.py | trade/execute/kis_paper_broker_view.py | MOVE | S4 | U2 |
| engine/entry/execution/ 주문머신 [9파일: __init__·broker_order_client·broker_order_view·entry_gate·order_reconciler·order_sidecar·order_state_machine·paper_broker·position_ownership·protective_order_manager] | trade/entry/execution/ (또는 execute/ — U1) | MOVE | S4 | **U1 판정 대기** — 주문 집행 머신 소유 폴더. order-path 최상검수 대상 |

### 3-8. engine/activation/ → trade/entry/ (candidate_loader 예외) — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/activation/__init__.py | trade/entry/activation/__init__.py | MOVE | S4 | |
| engine/activation/activation/ [6파일: __init__·activation_engine·conditions·defaults·models·rvol_band] | trade/entry/activation/ | MOVE | S4 | |
| engine/activation/watch/ [7파일: __init__·engine_lens·entry_confirm·invalidation·models·watch_queue·watcher] | trade/entry/watch/ | MOVE | S4 | 시나리오 큐 워처와 통합(S4 in-process). watcher.py = zone 도달 감시 |
| engine/activation/candidate_loader/ [3파일: __init__·loader·models] | (폐기 → 시나리오 큐) | REWRITE | S4 | **candidate 파일경계 소비자**(C1~C10 게이트) → in-process 시나리오 큐로 대체(§2-B·R4) |

### 3-9. engine/risk/ → trade/risk/ (byte-identical) — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/risk/ [10파일: __init__·capital_accounting·kill_switch·models·portfolio_allocator·portfolio_gates·risk_engine·risk_score_tracker·risk_sizer·trading_arm] | trade/risk/ | MOVE-BI | S4 | **안전 불변식 코어**(§3-2·3-3): kill_switch fail-SAFE·risk_engine evaluate 단일 게이트 byte-identical 이주. order-path 최상검수 + Grok 교차 |

### 3-10. engine/position/ → trade/manage/ — S5

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/position/ [12파일: __init__·anticipatory_exit·close_confirm_break·eod_flatten·keys·models·news_invalidation·position_manager·position_store·stop_manager·take_profit_manager·time_stop] | trade/manage/ | MOVE | S5 | SL no-retreat·anti-martingale 불변식(§3-4) 보존. shadow parity 검수 |

### 3-11. engine/measurement/ + exit_attribution/ → trade/learn/ — S5

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/measurement/ [29파일: __init__·calibration_report·dynamic_threshold·event_logs·factor_snapshot·first5m_volume·historical_replay·observation_history·reject_rollup·shadow_trade_summary·thesis_cohort + reject_tracker/[18: __init__·backtest_overfitting_runner·baseline·breadth_cohort·flow_cohort·forward·improvement_loop·loader·models·recorder·report·sector_cohort·signal_unit_registry·tag_day_stratified·tag_edge_report·tag_verdict·verdict·verdict_runner]] | trade/learn/measurement/ | MOVE | S5 | 측정·환류 폐회로. 측정 무결 검수 |
| engine/exit_attribution/ [6파일: __init__·closed_trade_builder·cohort_report·exit_reason_map·journal_writer·retention] | trade/learn/exit_attribution/ | MOVE | S5 | |

### 3-12. engine/orchestration/ → trade/infra/ — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/orchestration/__init__.py | trade/infra/__init__.py | MOVE | S4 | |
| engine/orchestration/engine_registry.py | trade/infra/engine_registry.py | MOVE | S4 | U8 (strategy/route 소속 검토) |
| engine/orchestration/orchestrator.py | trade/infra/orchestrator.py | MOVE | S4 | U8 — 스캔 파이프라인 오케스트레이터 |
| engine/orchestration/scan_profile.py | trade/infra/scan_profile.py | MOVE | S4 | |
| engine/orchestration/runtime/ 지원 [9파일: __init__·heartbeat·heartbeat_check·run_context·run_mode·shadow_lifecycle·trade_journal_sink·transitions·observe_scheduler] | trade/infra/ | MOVE | S4 | trade_journal_sink=notify sink 성격. observe_scheduler=스케줄러 |
| engine/orchestration/runtime/main.py | trade/infra/main.py | REWRITE | S4 | **러너 단일화** — 단일 trade 프로세스 진입점 재작성(§5 S4) |
| engine/orchestration/runtime/supervisor.py | trade/infra/supervisor.py | REWRITE | S4 | 2프로세스 감시 → 1프로세스 재작성 |
| engine/orchestration/runtime/order_loop.py | trade/infra/ (러너 통합) | REWRITE | S4 | candidate 파일경계 소비 → 시나리오 큐 in-process 재작성 |
| engine/orchestration/runtime/observe_loop.py | trade/infra/ (러너 통합) | REWRITE | S4 | order_loop과 단일 루프 통합 |
| engine/orchestration/runtime/live_boot.py | trade/infra/live_boot.py | REWRITE | S4 | 단일 프로세스 boot·키 지도 재정의(§2-C) |
| engine/orchestration/runtime/candidate_state.py | trade/infra/ | REWRITE | S4 | candidate 파일경계 상태 → 큐 상태 재작성 |

### 3-13. engine/boundary/ → REWRITE (candidate 파일경계 폐기) — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| engine/boundary/ [2파일: __init__·candidate_writer] | (폐기 → 시나리오 큐 enqueue) | REWRITE | S4 | **candidate 파일경계 producer**(shared/candidates/*.json 쓰기) → in-process enqueue로 대체(§2-B·R4) |

### 3-14. v3_trader/ → 청산·이주 — S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| v3_trader/__init__.py | (폐기) | RETIRE | S4 | 빈 패키지 마커 |
| v3_trader/execution/__init__.py | (폐기) | RETIRE | S4 | engine.entry.execution 재export 애그리게이터(파일 확인) |
| v3_trader/execution/kis_auth.py | (폐기) | RETIRE | S4 | **shim** — docstring "Re-export shim — KisTokenManager promoted to engine/shared/kis/auth.py" |
| v3_trader/execution/kis_client.py | (폐기) | RETIRE | S4 | **shim** — "Re-export shim — KisReadOnlyClient promoted to engine/shared/kis/client.py" |
| v3_trader/execution/kis_config.py | (폐기) | RETIRE | S4 | **shim** — "Re-export shim — KIS config promoted to engine/shared/kis/config.py" |
| v3_trader/execution/kis_order_records.py | (폐기) | RETIRE | S4 | **shim** — "Re-export shim — KIS read parsers promoted to engine/shared/kis/order_records.py" |
| v3_trader/execution/kis_transport.py | (폐기) | RETIRE | S4 | **shim** — "Re-export shim — KisTransport promoted to engine/shared/kis/transport.py" |
| v3_trader/execution/kis_daily_records.py | trade/execute/ (또는 observe/ — U7) | MOVE | S4 | **실구현** — "KIS daily-bar response parser" (재export 아님) |
| v3_trader/execution/kis_feed.py | trade/execute/ (또는 observe/ — U7) | MOVE | S4 | **실구현** — "KIS price feed — DataFeedProtocol" |
| v3_trader/execution/kis_minute_feed.py | trade/execute/ (또는 observe/ — U7) | MOVE | S4 | **실구현** — "Live KIS minute-bar fetch" trader-side 바인딩 |
| v3_trader/feed/__init__.py | (폐기) | RETIRE | S4 | seam 마커 |
| v3_trader/feed/replay_feed.py | trade/execute/ (또는 infra/ — U7) | MOVE | S4 | **실구현** — "Deterministic replay + null feeds" (테스트/오프라인 replay) |

### 3-15. v3_discord/ → discord/ + infra — S6/S4

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| v3_discord/__init__.py | (폐기) | RETIRE | S6 | 빈 패키지 마커 |
| v3_discord/main.py | discord/main.py | REWRITE | S6 | 진입점 — 무키화(§2-C: KIS 키 0)·export 소비만 재작성 |
| v3_discord/scan_runner.py | trade/infra/ (러너 흡수) | REWRITE | S4 | 스캔 러너 → 단일 trade 프로세스 흡수(§2-A) |

### 3-16. out_discord/ → discord/ — S6

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| out_discord/ [12파일: __init__·brief_writer + bot/[__init__ + commands/[__init__·ops·scan]] + formatters/[__init__·brief_formatter·discord_scan_formatter·ops_formatter] + llm/[__init__·ollama_advisor]] | discord/ | MOVE | S6 | 코어 import 0 재배선. ops/scan 명령은 export 스냅샷 소비로 전환(D4). 워치리스트 수동 add/remove 명령 신설(D2·S2)은 별도 |

### 3-17. out_telegram/ → telegram/ + infra/notify — S6

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| out_telegram/__init__.py | (폐기/telegram) | RETIRE | S6 | 마커 |
| out_telegram/alerts.py | trade/infra/notify/ (sink) + telegram/ (표면) | REWRITE | S6 | **분할**(U10) — BackgroundNotifier 4주입점 안전계약은 코어 sink로, 포맷/전송 표면은 telegram/(D4) |

### 3-18. dashboard/ → dashboard/ (재소싱) — S6

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| dashboard/ [12파일: __init__·app·crypto_reader·improvement_reader·observation_reader·scan_reader·shadow_perf_reader·shadow_reader·state_reader·stock_chart_reader·ticker_names + templates/index.html] | dashboard/ | REWRITE | S6 | 소스를 durable 4계층 export로 재소싱(D4·R7). honest-blank/broken-blank 구분. state_reader의 loop state.json 종속(§1-B e) 해소 |

### 3-19. shared/ 데이터 디렉터리 → data/ 4계층 — DATA

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| shared/candidates/ (.gitkeep) | data/state/ (시나리오 큐로 대체) | DATA | S4 | candidate 파일경계 폐기 → 큐는 data/state crash-only(§2-B) |
| shared/state/ (.gitkeep) | data/state/ | DATA | S5 | 루프/book 상태 |
| shared/logs/ (.gitkeep) | data/observe/ (또는 로그 계층) | DATA | S5 | |

> **런타임 산재 디렉터리(git 미추적, 코드가 생성)**: `shared/watchlist_thesis/`·`shared/measurement_*/` 등은 .gitkeep 없어 `git ls-files` 미포착 → data/{learning,observe} 매핑은 D5 경로 SSOT 모듈에서 코드상 재지정(S5). 4계층 제안: **state**(큐·book·워치리스트) · **ledger**(체결·closed trade) · **learning**(thesis 저널·측정·cohort) · **observe**(스캔 로그·관측 히스토리).

### 3-20. tests/ → tests/ (경로 mirror) — S1~S7

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| tests/__init__.py · tests/conftest.py · tests/integration/__init__.py | tests/ (동형) | KEEP+REPATH | S1 | conftest hermetic fixture 경로 갱신 |
| tests/fixtures/kis/ [10 JSON] | tests/fixtures/kis/ | KEEP+REPATH | S1 | KIS 응답 fixture(계약 충실) 경로 유지 |
| tests/unit/ 순수 로직 [~206파일] — 신호/스페셜리스트(test_*_specialist·test_trend_state·test_vcp 등)·quant(test_quant_*)·랭킹(test_screeners·test_swing_score·test_candidate_ranker 계열)·position/risk 순수(test_stop_manager·test_time_stop·test_kill_switch·test_risk_sizer 등)·측정(test_reject_tracker·test_tag_edge_report 등)·contracts(test_candidate_schema·test_strategy_catalog 등) | tests/ (모듈 mirror) | KEEP+REPATH | S1·S3·S5 | 대상 모듈 새 위치로 import 경로만 갱신 |
| tests/unit/ 경계 결합 [~92파일] — test_order_loop*·test_observe_loop·test_observe_scheduler·test_observe_shadow_wiring·test_observe_dashboard·test_candidate_loader·test_candidate_writer·test_candidate_state·test_env_loader·test_p3_env_wiring·test_quote_split·test_process_boundary·test_entry_authority_firewall·test_live_boot·test_live_*·test_supervisor·test_heartbeat·test_trader_main·test_scan_runner·test_scan_command·test_scan_orchestrator·test_shadow_*·test_broker_order_client·test_broker_flow·test_credit_broker_enrichment·test_entry_gate·test_order_state_machine·test_order_sidecar·test_reconciler·test_paper_broker·test_position_ownership·test_protective_order_manager·test_kis_*·test_krx_*·test_kospi_regime_feed·test_thesis_wiring·test_promotion_gate·test_gross_exposure·test_live_providers·test_provider_bundle·test_dashboard_routes·test_*_reader 등 | tests/ (신 구조 시맨틱) | REWRITE(test) | S4·S7 | candidate 파일경계·process 경계·order-path 재작성. **정확 멤버십 U9 — S4/S7 재기준선서 확정**(순수 파서 test_kis_daily_records 등은 KEEP+REPATH 승격 가능) |

---

## §4. 전수성 검증

```
$ git ls-files engine/ v3_discord/ v3_trader/ out_discord/ out_telegram/ dashboard/ shared/ | wc -l
353
```

내역(§본문 커버 대조):
| 범위 | git 실측 | 매핑 커버 |
|---|---|---|
| engine/ | 309 | 309 (shared 50 + discovery 34 + market_context 10 + strategy 4 + signals 82 + ranking 11 + entry 22 + activation 17 + risk 10 + position 12 + measurement 29 + exit_attribution 6 + orchestration 19 + boundary 2 + engine/__init__ 1 + kis 이동분은 shared 50에 포함) |
| v3_discord/ | 3 | 3 (§3-15) |
| v3_trader/ | 12 | 12 (§3-14 — shim 5 RETIRE + 실구현 3 MOVE + __init__·feed 3 RETIRE + replay_feed 1 MOVE = 12) |
| out_discord/ | 12 | 12 (§3-16) |
| out_telegram/ | 2 | 2 (§3-17) |
| dashboard/ | 12 | 12 (§3-18) |
| shared/ | 3 | 3 (§3-19 — .gitkeep 3) |
| **소계(범위 명령)** | **353** | **353 — 누락 0** |

engine 하위 합 재검: 1(__init__)+50+34+10+4+82+11+22+17+10+12+29+6+19+2 = **309** ✓ (`git ls-files engine/ | wc -l` = 309 일치)

범위 밖(별도 매핑, 검증 명령 353에 미포함):
```
$ git ls-files scripts/ | wc -l   → 34   (§부록 아래)
$ git ls-files tests/   | wc -l   → 311  (§3-20)
```

### 4-1. scripts/ 매핑 (재설계 영향분 개별 · 나머지 그룹)

| 현 경로 | 새 위치 | 처분 | S | 비고 |
|---|---|---|---|---|
| scripts/restart_bot.sh | scripts/ (러너 단일화 반영) | REWRITE | S4 | 2진입점(discord·trader) → 단일 trade 프로세스 기동 |
| scripts/launchd/ [9 plist: boot·digest·discord.bot·discord.scan(+intraday·measurement)·discord.verdict·trader.cohort·trader.retention] | scripts/launchd/ | REWRITE | S4·S7 | discord.scan/trader.* 이원 스케줄 → trade 단일 프로세스 + 무키 discord 봇으로 재작성 |
| scripts/run_eod_cohort.py·run_eod_verdict.py·run_retention.py·run_calibration_report.py·run_daily_digest.py [5] | scripts/ | MOVE | S5 | learn/ 모듈 import 경로 갱신 |
| scripts/probe_*.py [9: bok·dart·kis_auction_firstbar·kis_fundamentals·kis_holiday·kis_kosdaq_index·kis_microstructure·kis_orderbook·kis_tick] | scripts/ | MOVE | S1 | observe/execute import 경로 갱신(개발 probe) |
| scripts/llm/independent_review.py | scripts/ | MOVE | — | 검수 도구(재설계 무관·import만) |
| scripts/aibrain_manifest.py·aibrain_validate_state.py + scripts/aibrain/ [7] | scripts/ (무접촉) | MOVE | — | aibrain 거버넌스(재설계 영향 없음·경로 참조만) |

> scripts 34 = restart_bot 1 + launchd 9 + run_* 5 + probe_* 9 + llm 1 + aibrain 2 + aibrain/ 7 = **34 (누락 0)**. **핵심 재설계 영향분(restart_bot·launchd·run_eod)만 개별 처분 명시**, 나머지는 import 경로 갱신(MOVE).

---

## §5. 잔여 위험 (이 문서 자체)

| # | 위험 | 해소 |
|---|---|---|
| M1 | 목표 위치 제안이 폴더 규칙과 이탈한 6건(strategy_catalog·thesis_store·thesis_tracker·주문머신·kis feed·candidate schema) | §2 UNRESOLVED 등재 — lead 확정 전 이주 착수 금지 |
| M2 | tests ~92 boundary 정확 분할 미확정 | U9 — S4/S7 재기준선 시 실패집합 ⊆ 비교로 확정(R2) |
| M3 | 런타임 산재 디렉터리(git 미추적 watchlist_thesis·measurement_*)는 ls-files 미포착 | §3-19 각주 — D5 경로 SSOT 모듈서 코드상 재지정(S5) |
| M4 | 처분 카운트(§1-A)는 그룹 행 합산 추정 | 실 이주 시 파일 단위 재집계(각 스테이지 착수 시) |
