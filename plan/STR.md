# plan/STR — 전략 배선 (`STRATEGY.md` 규칙 → Rust, 사다리 40 LIFECYCLE)

> **보관(2026-10-18)**: 실행 계획 = `plan/FINAL-FORM.md` T1. 매매 의미는 `STRATEGY.md` · `plan/impl/STR-31-setups.md` · `plan/impl/STR-32-playbooks.md` · `plan/impl/TRADING-PIPELINE.md` 가 대신한다(STR-23 ACC 는 10-06 폐지). 이 문서의 STR-ID 는 코드 주석이 인용하는 근거로만 남는다.

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 정의 = `PLAN.md` 머리·§0-1. 설계 원문을 길이 때문에 요약하지 않는다 — 항목 아래 들여쓴 불릿이 단계 세부다(계획 페이지가 3단으로 읽는다).
> 원칙: STR 항목은 Python 을 고치지 않고 S8 D(Rust position/capital/safety) 사양으로 흡수한다(IN-0011 §1-8, 이중 구현 금지). 현행 Python 은 S8 G 패리티 기준선으로만 남는다.

## 2. STR — 전략 배선

- [ ] STR-1 `[100·C]` 잔여: 입출금 flow-adjusted 자본곡선·HWM(`STRATEGY.md` §1, 현행 = 원장까지만 구현) · 계좌별 외부 유입(매월 시드 투입) → 계좌 총액 분모 갱신.
  - 40 D: `stock-position` capital accounting 에 `CAPITAL_FLOW_EVENT`(입금·출금·환전) 를 P&L 과 분리 기록, 자본곡선은 flow-adjusted 로 계산, HWM 은 flow 반영 뒤 갱신.
  - (IN-0023) 계좌 보존식 `cash_available + cash_reserved + deployed_cost + unsettled + fees/tax + external_flow` 를 불변식으로 검사 · cancel ack 전·UNKNOWN_RECOVERY 중 예약 해제 금지 · 음수 현금/수량 = fail-close.
  - 70: S4 리플레이 입력에 `CAPITAL_FLOW_EVENT` 포함(`STRATEGY.md` §11 버전 축 7 행).
- [ ] STR-2 `[100·C]` 자본 = KR/US 계좌 완전 독립(OWN-10, `STRATEGY.md` §1 에 코드 지점): 합산 NAV 분모·7:3·`market_band`·HWM 환율 재평가·교차 kill 판독 제거 → 계좌 총액이 분모, 상대 계좌 무지. CORE 레인·`SLEEVE_CAPITAL_BUCKET` 지평 태그 통합. 잔여: US 세션별 실현 이력·OWN-9 청산분 표시 분자 제외.
  - 10 A(완료): `MarketId` 별 `CapitalAccount` 는 서로를 모른다 — 도메인 타입에 교차 참조 필드 없음.
  - 40 D: `stock-position` `CapitalAccount{market}` 두 인스턴스, 분모 = 자기 계좌 총액(+외부 유입), kill 은 `state/runtime.sqlite` 계좌별 행(OPS-7).
  - 95 H: Python `portfolio_gates`·`market_band`·합산 NAV 코드 삭제(구 경로 OFF 와 함께).
- [ ] STR-20 `[100·C]` 본절 구조 우선(§7-1): 구조 본절 사다리 1순위 · 0.75R 폴백 · 0.35R 고정 폐지(`position_manager` ③.5). 설계 승인 2026-09-19, 집행은 S8 D 에서 순서대로.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: PM 정책 = `이전 상태 + 이벤트 + 알 수 있던 데이터 → 다음 상태 + intent + reason`; 본절 후보 = 구조 레벨(멀티TF S/R) 우선, 없으면 0.75R, 0.35R 상수 제거. SL 은 롱 기준 올리기만(불변식).
- [ ] STR-21 `[100·C]` Candidate Registry 객체(§3-1·§4): `candidate_id = instrument_id:strategy_id@strategy_version:structural_scope:horizon:discovery_epoch`(§3-5:151 identity 6요소, 4차 수정) · `opportunity_reason` · `originating_strategy_id/version` · `scenario_ref` · `horizon` · `revision`(thesis 객체 없음), 상태 `DISCOVERED→OBSERVING→SCENARIO_READY→CLOSED(+terminal_reason 6종, ended_at)`, 후보 파일 = Registry export.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 10 A(완료): `CandidateId`·`CandidateState`·`CandidateTerminalReason`·Arrow `candidates` 스키마(discovery_epoch·terminal_reason·ended_at_engine_ns).
  - 30 C: Registry = `stock-strategy` 소유, Scanner Core 는 플러그인 의미론을 하드코딩하지 않음(`STRATEGY.md` §3-5 Family 1:N).
  - 60 F: 후보 파일 export 는 Registry 스냅샷(표시·측정용, 진입 권위 아님 — `.claude/rules/security.md` 후보 계약 유지).
- [ ] STR-22 `[100·C]` 손실 한도 표시화(§8): A8·A9·A13 차단·`AUTO_KILL_ON_BREACH` 제거, `risk_sizer` dd·loss_streak·market_band 축 삭제(5축), Allocator throttle·heat clip 제거.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: `stock-position` safety = HARD_GATE 17종만 차단(§5-1); daily-loss auto-stop·DD/loss-streak 곱수·market-band throttle 은 관측 축(§8 표시)으로만 남김.
  - 60 F: 데스크가 표시축을 읽는다(차단 아님).
- [ ] STR-4 `[100·C]` 잔여: leg2/3 집행층 resting LIMIT(`_submit_ladder_leg2` 는 터치 후 MARKET) · 스타터만 체결 시 `total_1r`=1/3R 피라미딩 스톱 과타이트(측정 후) · reader net-R 분모 이원(진입 psr vs 재앵커 psr).
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: 사다리 leg 는 `OrderKind::Limit` + 유효 창(트리거 밴드·시간) 밖이면 회수(`STRATEGY.md` §14 호가 기반 지정가), 미체결 leg 는 `PENDING/UNKNOWN` 원장.
  - 70: net-R 분모 = 진입 시점 planned loss 로 단일화(재앵커는 별도 지표).
- [ ] STR-14 `[100·C]` 잔여: US 사이징도 `final_size_multiplier` 경유 · ACCUMULATE 는 별도 계약(§7-2 매수 계획, grade×regime 2축만) · rr 축 `min_rr_swing` 3.0 뒤라 거의 미발화. market_band·loss_streak 는 STR-22.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
- [ ] STR-23 `[100·C]` ACCUMULATE(꿀종목) 실가동 막힘 4건 — **대표님 결정 대기**(2026-09-29 실측: `ACC_HIDDEN_GEM` 배포 revision 1 ACTIVE 이나 후보 0; acc_inputs 첫 생산 KR 2,638·US 135, 스냅샷 평가 KR 241종목 전부 C·A 0, US 확정 0).
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - ① 발견 규칙 없음: 패키지에 `discovery.policy_ref` 부재 → 후보 미생성. 안 (가) 매일 acc_inputs 수집 뒤 전 종목 등급, A = 후보·B = 관찰 (나) SWING 승격만. **추천 (가)** — §7-2 편입 자격이 "A 또는 승격" 두 경로.
  - ② 필수 입력 `PROMOTION.SWING_TO_ACCUMULATE` 생산자 없음 → 항상 NOT_READY. 안 (가) 승격 입력을 A 직접 경로에서는 선택 입력으로 (나) 승격 생산자 먼저(§7-3: TP1 +1R ∧ HIDDEN_GEM ≥ 3 ∧ 시장 방향 게이트). **추천 (가) 먼저, (나)는 SWING 체결이 생긴 뒤.**
  - ③ W1 200봉 요구 vs 이력 약 69주(2025-06~). 안 (가) 패키지 요구를 §3-2 ④(완료 일봉: SMA50/150/200·252일 고가·8주 박스)에 맞춤 (나) 주봉 4년 백필. **추천 (가)** — W1 200 요구의 출처는 코드 재확인 필요.
  - ④ 조건 ② 소외의 "외국인·기관 합산 보유율" 원천 없음 → A 등급 원천 불가. 안 (가) "최근 6개월 리포트 0건 ∧ 외국인 보유율 하위 절반"으로 규칙 변경(STRATEGY §3-2 개정, 승인 필요) (나) 기관 보유율 원천 확보 (다) 유지. **추천 (가)**; US 는 13F(최대 45일 지연) 검토.
  - 결정 뒤: ①②③ 코드·패키지 수정 → Shadow 에서 KR A 등급 수·후보·트랜치 계획 실측 보고. 실거래 여부는 별도 결정.
  - **2026-10-06 대표님 결정으로 방향 바뀜**: ACC 별도 경로 폐지·Shadow 제외(`STRATEGY.md` §7-2) — 위 4건은 고치지 않는다. 남은 일 = 배포에서 `ACC_HIDDEN_GEM` 비활성(STR-28 배포 단계와 함께), 선별 기준 연구는 `docs/research/2026-10-06-acc-factor-search/`.
  - 30 C: `CapitalPolicy` 에서 SWING = `RISK_BASED`, ACCUMULATE = `TARGET_WEIGHT`(12 tranche 균등, `STRATEGY.md` §7-2) 로 선언.
  - 40 D: runtime 이 `CapitalRequest` 인스턴스 생성 — 곱수 5축(§5-3)은 SWING 만, ACCUMULATE 는 grade×regime 2축.
- [ ] STR-16 `[100·C]` 잔여: ~~US `trading_days_held` 미주입~~ **[코드 2026-10-05]** 레거시 Python 시절 기록 — Rust 러너는 429aefc4(09-24)부터 모든 시장에 계산; 실제 결함은 보유 시작일 = 계획 순간의 거래일(전날 저녁 계획은 하루 일찍, US 일요일 ET 계획은 영영 None) → 첫 체결의 거래일로 정정(`composition/manage.rs` `manage_facts`, 테스트 `the_holding_limit_counts_from_the_first_fill_not_the_plan`) · §7-3 승격 조건 입력이 `ManageContext` 에 없어 60일 초과 시 기본 청산 · `decide_scenario_verdict` 큐 상태 전이 미소비.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: `ManageContext` 를 Rust 타입으로(§7-2 논지 영향 축 포함), 세션 달력 기반 `trading_days_held` 는 `stock-data` calendar 커널(20 B).
- [ ] STR-10 `[100·C]` 잔여: §7-2 "재평가 미처리 시 신규 트랜치 정지" 집행 미배선 — `forced_agenda`(`enforced:false`) 만, 트랜치 경로가 기한을 읽지 않음.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: ACCUMULATE 트랜치 실행 전 재평가 기한 검사 → 미처리면 `WAIT` intent + reason.
- [ ] STR-19 `[100·C]` 잔여: live 진입 경로가 진입 유형(즉시·leg·지정가)을 운반하지 않아 FILL `reason_code` 미각인(shadow 완료) · 보유 카드 사유 미부착 · `us_order_runner` emit 미각인.
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 40 D: `OrderIntentV1` 에 진입 유형은 `execution_mode`/`kind` + `entry_decision_id` 로 각인(`ipc_domain`), FILL 이벤트가 `reason_code` 를 원장에 남김.
- [ ] STR-7 `[R]` 진입 밴드 재교정: BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% prior 를 실측 표본으로(S4 뒤, `STRATEGY.md` §15 [U]).
  - 2026-10-01 검수 반영 상세: [STR 실행 범위·선행 조건·인수 기준](STR.md#검수-반영--s04-실배선과-교체-연구-2026-10-01). 기존 ID에 병합하며 규칙 변경·운영 승인은 별도다.
  - 70: 표본이 쌓인 뒤 prior 표 "현행값·측정값" 열로 교정(BP-7). 100 전 필수 아님.
- [ ] STR-24 `[100·C]` **지지·저항 존 엔진**(대표님 2026-10-03 "선으로만, 하나만 표시돼서 아쉽다" · 조사 `docs/research/2026-10-03-open-data/`): 현행 산출 로직(스윙·매물대·주봉 등, 대표님 평가 "내가 쓰는 것과 같다")은 유지하고 **개수와 표현**을 넓힌다. 실측 2026-10-03: 차트 `ui/desk/.../CandleChart.svelte:341-349` 가 지지·저항 각 1개를 점선 가로선으로만 그림 · 백엔드 `surface_http/outlook.rs`·`scenario.rs` 는 `zones_above/below/at` 목록을 이미 생산하나 차트 미소비.
  - Rust 계약: 존마다 `lo/hi`·`created_at`·`confirmed_at`(피벗 확정 지연 분리)·접촉 횟수·마지막 반응·출처(swing/VP/weekly/AVWAP/OB/FVG/sweep — DAT-25)·TF·상태(ACTIVE/BROKEN/FLIPPED)·`available_at`. 위·아래 각 N개(기본 3) 순위.
  - 손절·사다리 좌표를 같은 존에서: stop = 진입 존 아래 다음 유효 지지존 하단 − 변동성 여유, leg2/3 = `zones_below` 계획가 → STR-4 사다리 Rust 배선의 입력. **손절 산식 변경은 `STRATEGY.md` 절차·승인 별도**(존 표시·계약은 선행 가능).
  - UI: 생성 시점부터 현재까지 박스, 강도 = 진하기, 깨진 존 흐리게, 호버 = 근거·통계(MEA-16). UI 는 존을 만들지 않는다(백엔드 투영).
  - 심볼 화면 조건부 계획(대표님 "대기대기 말고 어느 자리에서 어떤 조건을 기다리는지·근거·손절·1/2/3차"): 존·트리거·무효화·사다리·손익비를 코드 템플릿 문장으로(LLM 0).
  - 인수: 손계산 fixture(존 병합·확정 지연·돌파/역할 전환) · 미래 봉이 과거 존을 바꾸지 않음 · 화면 박스 = 러너 stop/leg 좌표 동일 값.
- [ ] STR-25 `[100·C]` **구 Python 판단 코드 Rust 이관 후 제거**(대표님 2026-10-03 "구 파이썬 구현 전부 러스트로 바꿔 넣고 구 코드는 제거"): 2026-10-03 확인 = Rust 러너 미배선이고 구 `stockbot/` 에만 있는 판단 — 스타터 `loose_entry`/`ENTER_SMALL` · `tranche_plan.py`·`trade_plan.place_dynamic_ladder` · OBI(`order_book_imbalance.py`) · `decision_feature_bundle.py` · FINRA short(`markets/us/sources/finra_short.py`) · 수급 job · 공시 블록(STR-26). Rust 러너는 `PLANNED_TRANCHES=1`(한 leg 1R).
  - 순서: 목록 확정 → 항목별 Rust 구현 + Python 실측 fixture parity(`rust-python-parity` 함정) → 소비자 0 확인 → 삭제(삭제 대상 목록은 대표님 확인 후). `ARCHITECTURE.md` §3 이관 규칙, 미이관 경로 추정 삭제 금지.
  - 범위(대표님 2026-10-03 "대부분 러스트, 파이썬이 뛰어난 부분만 파이썬 — 유동적으로 판단"): Rust = 판단·계산·투영·상주 경로 전부. Python 유지 = 외부 API 수집·HTML/XBRL 파싱(`markets/*/sources`·`stockbot_io/providers·jobs`), 로컬 LLM semantic, 통계 연구, `exchange_calendars` 달력 export. 수집의 계산부(`normalize/bars.py`·`derive/*`·KIS 시세 REST)는 Rust 로.
  - 인벤토리(2026-10-03 AST 도달 분석): `stockbot/` ≈600파일·298,764줄(가동 진입점 도달 208,792) · 메모리 최대 = `surface_refresh`(2분 주기, WS 1,536MB, `surface_snapshot.json` 143MB) — `surface_export` 를 끊으면 57모듈·38,711줄이 가동 그래프에서 빠짐.
  - 단계: S0 parity fixture 동결(생성기가 Python 원본 import → 원본보다 먼저) → S1 죽은 코드 삭제 ≈42,000줄(구 러너·order/observe loop·execution 14파일·분석 워커·stock_desk·discord/telegram·live_chart, Rust 대체 확인분; Toss 코드는 `ARCHITECTURE.md` §2 별도 승인 문구 정리 후) → S2 `surface_refresh` 분해(수집은 Python, 투영은 Rust `stock-surface` 직접) → S3 분석 경로를 legacy 시나리오에서 분리 → S4 US 표시 스캔을 Rust 발굴로(legacy 후보 export 계약 변경 = 승인) → S5 (C) 판단 로직 이식(스타터·사다리·공시 HARD_GATE·decision bundle·호가 불균형) → S6 수집 계산부 Rust → S7 분석 계산 Rust·FastAPI 퇴역(UI 9단계 승인 뒤). 안전 가드(`TraderEnvGuard`·`SurfaceEnvGuard`·`KisQuoteOnlyConfig`)·`legacy_retirement` 울타리는 마지막까지 유지.
  - 진행(2026-10-04 태그 edge Rust 이관 · `wk/tag-edge-rust`): `tag_edge` 작업이 Rust `stock-analysis tag-edge`(러너 후보 태그 = `runtime.sqlite` 세대 15 `candidate_tag`, 국장·미장) 를 띄우기만 하게 되며 `improvement_loop --last-n-days` → `historical_replay` → `scan_orchestrator` 간선이 끊겼다. 같은 정적 폐포(가동 진입 루트 + 수동 `scripts/*.py` 포함 넓은 폐포) 밖이 된 legacy 측정·구 스캔 34모듈 삭제(−11,100줄, 테스트 25파일 −10,414줄 · `reject_tracker` 18 · `historical_replay`·`factor_snapshot`·`first5m_volume`·`thesis_cohort` · `app/scan/{scan_orchestrator,candidate_writer}` · 구 스캔 게이트·provider·분류기(`market_data/gates`·`markets/kr/gates/universe_filter`·`board_context`·`krx_bar_provider`·`kis_krx_fallback`·`classify`·`swing_measurement`·`provenance`)) — 태그 측정 층·FDR·층화 검정·KR 측정비용은 Python 원본 출력과 bit 단위 parity(`rust/stock-analysis/tests/tag_edge_parity.rs`). 폐포 밖이지만 Rust 에 같은 규칙이 없어 유지 = 구 스캔 랭킹·라우팅(`candidate_ranker`·`engine_registry`·`signals/route/*`·`enrich_runner`·`signal_contract`·`quality_reversal_cohort`·`flow_signals/close_strength`) · 진입·시나리오(`entry/activation/activation_policy`·`scenario/scenario_matcher`·`thesis_classifier`·`strategies/ranking/approach_router`) · `position/chandelier`(position 패키지 = 다른 작업자) · Python 연구 프리미티브(`backtest`·`triple_barrier`·`multi_horizon`·`overfitting`·`multiple_testing`·`stratified_test`·`shared/quant/risk_metrics` — `test_measurement_substrate_present` 가드).
  - 진행(2026-10-04 정리 sweep): 가동 진입 루트 127모듈(예약작업 `\STOCK\` 85건이 `data-job`·`py-module`·`ingest-daily` 등 래퍼로 부르는 Python 대상 전부를 덮도록 `scripts/ops/data_jobs/*` 31·`scripts/ops/*.py` 8·`python/stockbot_io/**` 88 전체; Rust·stockctl 은 Python 을 띄우지 않음)의 정적 import 폐포(함수 안 지연 import·`importlib.import_module` 리터럴·`spec_from_file_location` 대상 포함) = `stockbot/` 476모듈 중 446·147,098줄. 폐포 밖이고 Rust 포트가 끝난 7모듈 삭제(−1,784줄: `markets/kr/feed/kis_indicator_feed`·`entry/loose_entry`·`position/{take_profit_manager,time_stop,trail_defer}`·`market_data/us_gates`·`markets/kr/sources/krx_rs_provider`). 폐포 밖이지만 Rust 미이식 함수가 있어 유지 = `position/stop_manager`(`pyramid_new_stop`)·`exit_forecast`(`ForecastLean` 생산자)·`conviction_modulate`·`dynamic_manage`·`markets/kr/feed/kis_feed`(VI 필드 파서). → 같은 날 ⑥ 격자 이식(`wk/manage-grid`): ③.42/⑥ defer/⑥.5 conviction 의 exit-forecast 생산자(`stock-position` `policies/forecast.rs` + `stock-host` `manage.rs` "Exit forecast" — 완료봉·세션 activity·D1 RSI 만, LLM 해석 채널 제외)·⑥.5 피라미딩(`policies/pyramid.rs` + `PositionEvent::PyramidRequested` + manage 진입 동급 게이트·사다리 선회수, KR 만)을 Python `db8a9920` 실측 fixture(`manage_grid_parity.json`)에 고정하고 `stop_manager.py` 삭제. 남은 결정 = (가) lean 레버/TP 변조(`conviction_modulate`·`dynamic_manage`, §7-1 고정값과 충돌해 미이식 — 명세 개정 후 이식 또는 3파일 폐기) (나) ⑥.6 재시나리오(명세 미정의 → `RESCENARIO_NOT_READY`) (다) forecast 의 레짐·선제손절 streak·호재 공시·섹터 RS 입력 생산자 부재(현재 0 기여) + 러너 진입이 `entry_structure_lo` 를 동결하지 않음(시나리오 envelope 에 구조 레벨 없음 → ③.42 러너 미발화, 계약 확장 필요) (라) 피라미딩 파라미터의 패키지 grammar 편입 여부(현재 §7-1 리터럴) (마) 스타터만 체결 lot 의 피라미딩 1R 분모(플랜 1R vs 체결분, STR-4) — `kis_feed`(VI)는 Rust 러너에 VI 소비자가 없어 이식 대상 아님·유지. 감사 후속(같은 브랜치): 틱 단위 현금 누적(같은 결정 시각의 호출들이 계좌 현금 공유)·직전 커밋 거부 후 exits-first 틱은 신규 매수 0·추가 주문 정규장 종료 1분 전 회수·VI 게이트·1R 상향 stop 호가 틱 올림·reducer 거부 = `ADD_REFUSED` 보류. (바) **실시간 VI 원천 없음 = NOT_READY**: KIS VI 현황(`kis_vi`, FHPST01390000)은 16:10 KST 일 1회 수집이라 60초 보류에 못 쓰고, 러너의 WS(H0STCNT0/H0STASP0)·REST 분봉은 VI 칸을 해석하지 않는다(H0STASP0 `HOUR_CLS_CODE` 값표는 실호출 확인 전) → KR 추가 주문은 `VI_UNKNOWN` 으로 보류(피라미딩 사실상 미가동), §5-1 진입의 VI 60초 보류·추격 강등 VI 축도 미구현 — 원천 결정(REST `inquire-price` `vi_cls_code` 폴링 vs WS 호가 `HOUR_CLS_CODE` 실측 확인) 필요. → **해소(2026-10-04 `wk/vi-live`, 리드 결정 = `inquire-price` 폴링)**: 수집기 `stock-stream` `vi.rs` 가 러너 `hot_demand.v1` 의 KR 보유·주문·시나리오 준비 후보만 10초마다(40개 초과 시 `ceil(n/4)`초 — VI 몫 ≤ 4콜/초, 테이프와 같은 `KisRest` 페이서 8/초 안) `FHKST01010100` 의 `vi_cls_code`/`ovtm_vi_cls_code` 를 판정해(10-04 d5890f67: 정규장은 `vi_cls_code` 만, 그 밖은 두 코드 [U] — 애프터마켓 VI 가 정규장 진입을 붙잡지 않게; 행에 `session_phase`·`stck_prpr` 원문) lake `vi_state.v1`(stock-lake 등록, runtime.sqlite 세대·IPC 무변경)에 쓰고, 러너 `composition/vi.rs` `LakeVi`(`LakeQuotes` 와 같은 루트)가 판독 — 30초 넘은 행·무응답·판독 불가 = `VI_UNKNOWN`(보류), `ACTIVE` = 보류, `CLEAR` 는 끊김 없는 CLEAR 연속의 첫 행부터 60초 보류. X-3 를 진입 전부(계획 진입 gate 3: `SAFETY_DENY` `VI_ACTIVE`/`VI_RESUME_HOLD`, `DATA_NOT_READY` `VI_UNKNOWN` — replay 에서 VI 기록이 아예 없으면 `vi_unobserved` 각인 후 통과, 스타터·스타터 lot 본진입·사다리 leg·⑥.5 추가 = `add_gate`)에 적용, 보호 청산은 읽지 않는다. 추격 강등 VI 축(상방 VI 최근 관측 → QUEUE)은 구 코드가 같은 60초 창(`vi_recent` = `cleared_recently`)을 써서 그 창의 진입이 X-3 로 이미 전부 보류되므로 주문을 바꿀 수 없다 — 별도 '최근' 창은 명세 미정의 = NOT_READY(대표님 결정). 남은 것: `N` 아닌 코드의 실관측 없음(첫 실 VI 때 행의 원문 코드로 확인), VI 중 이미 걸려 있는 진입·사다리 leg 주문의 회수 규칙 없음(⑥.5 추가만 `ADD_VI_HALT`), Shadow 체결 모델의 VI 단일가 미모델(S8 8c 잔여 그대로). 구 스캔/시나리오/진입 그래프(`app/scan`·`scenario`·`entry`·specialists 등 78모듈·26,414줄)는 `tag_edge` 작업 → `improvement_loop` CLI `--last-n-days` 분기의 함수 안 import → `historical_replay` → `scan_orchestrator` 한 간선으로 가동 폐포에 남는다 — 측정 재현 분기를 끊을지는 대표님 결정. parity 생성기 12개를 Python 원본 HEAD import 대신 생성 리비전 지정 동결로 바꾸고(각 리비전에서 커밋 바이트 재현 확인), 기존 동결 노트의 분기 밖 sha 3개(2944ffd9·aa350644·ebb0c16a)를 분기 위 커밋으로 정정.
- [ ] STR-26 `[100·C]` **공시 하드블록·악재공시 청산 Rust 배선**(안전 공백, 2026-10-03 확인): `STRATEGY.md` A11 진입 차단·§7-1 ⑤ 악재공시 청산이 Rust `composition/plan.rs` 게이트·manage·`stock-execution` 에 없음(검색 0). 입력 = OpenDART DS005 주요사항보고서·SEC 8-K(DAT-24) + `available_at`(DAT-11, 시각 없으면 다음 세션). 신규 진입 차단이 보호 청산을 막지 않는다. 인수 = 차단·청산 fixture + 시각 없는 공시 룩어헤드 거부.

- [ ] STR-27 `[100·S04]` **무효화 모델·손절 X/H·사다리 대역·집중관찰·피라미딩 패키지 키 Rust 배선**(대표님 2026-10-04 결정 A·J·K·N, 정본 `STRATEGY.md` §4-1). 2026-10-04 코드 대조(읽기 전용) 차이: 실제 무효화 = S04 `entry.invalidate` 단일 규칙(터치 후 M15 종가 < T×0.995, `composition/scan.rs:113`)·보유 중 시나리오 무효화 평가 없음·무효화 시 평단 무관 MARKET 전량(`manage.rs:6456-6566`) · leg 가 손절과 존 하단 사이(① 선제손절 발동 구간)에 놓일 수 있음(`swing_ladder.rs:170-255`) · 얕은 베이스 스타터 `LADDER_LEGS_UNPLACEABLE` 거절(`plan.rs:2773-2793`) · 미체결 DAY leg 재무장 없음(REAPED) · 본진입 시 사다리 회수(`manage.rs:6432-6447`) · 손절 = 존 하단 − 0.4 ATR·최소 1.0 ATR(`factory.rs:30-31`) · RR<1.5 floor(`plan.rs:1734-1753`, S04 target 없음 → 현재 미발동) · 8% 상한이 실제 차단 · 피라미딩 리터럴(`pyramid.rs:73`·`manage.rs:1513`·`state.rs:49`) · 근접 관찰 개념 없음.
  - 구현 소유 = 업그레이드 레인(stockbot-v3-73, 러너 `composition/`·`stock-position`·`stock-strategy` 문법). 패키지 = S04 새 버전(1.2.0) + 새 PM 정책 버전(같은 핀 아래 기본값 변경 금지). 다른 스윙 플레이북은 패키지 생성 시 §4-1 X 표를 따른다.
  - 인수: ① 불변식 H < X < 모든 leg < 앵커 fixture(위반 leg 미배치·leg 0개 → 단일 1R 진입, 스타터 거절 0) ② X 위 하락 + 지표 악화(RSI·VWAP·RVOL·역신호)만으로 무효화·leg 거절 0 ③ X 종가 확인 이탈 → EXIT_BY_AVG(평단 아래 손절 / 이상 익절·본절) · H 장중 터치 → 보호 청산 ④ DAY leg 재무장(X 유지·Horizon 안) · 갭 관통 leg 폐기 유지 ⑤ 사다리 대기 중 time-stop 미계수 ⑥ RR 거절 0, rr_mult = 계획 평단·H 기준 ⑦ FOCUS_ENTER/EXIT 이벤트 + ① 선제손절이 X 구간 밖에서 미평가 ⑧ 피라미딩 값이 패키지 키에서 오고 기존 lot 핀 불변 ⑨ Σqᵢ(pᵢ−H) ≤ 1R. 대조표 `plan/impl/strategy-conformance.md` 4.3·4.9·5.24·5.26·7.10·7.17 갱신.
  - 진행(2026-10-04 `wk/pkg-pyramid-watch`, J·K 만): 새 관리 정책 `SWING_PM_V2@1.0.0`(`SWING_PM_V1` 격자 + 키 8개: `pyramid_arm_mfe_r`·`pyramid_max_adds`(≤ 리듀서 3)·`pyramid_size_ratio`·`pyramid_conviction_min`·`focus_band_atr`·`anticipatory_observation_tf`(= `entry.trigger_tf` 강제)·`anticipatory_confirm_bars`·`anticipatory_rvol_min`) + 패키지 `S04_SWING_BREAKOUT@1.2.0`(position_policy 2.0.0, 피라미딩 값 = §7-1 리터럴 → 거동 불변). 1.0.0·1.1.0 package hash·fingerprint 불변(골든 고정, 기존 lot 핀 그대로 V1 관리). 러너 = 레벨(H = 현재 stop · X = 진입 동결 구조 레벨 · leg · 다음 TP rung · 스타터 본진입 트리거; 존 경계 자리만) ± 0.3 ATR [U] 진입 시 `FOCUS_ENTER`(체결 틱·종가), 닫힌 트리거 봉 종가가 구간 밖이면 `FOCUS_EXIT`, sidecar 영속, ③ 무관 · ① = X 구간 안 종가만 계수·판정(M15·3·RVOL 1.5 [U]). 인수 ⑦·⑧ 부분 충족 — 남은 것: FOCUS 이벤트 내구 기록(현재 틱 리포트·sidecar), leg/TP/트리거 종류별 판단 규칙(§4-1 미정의), 존 경계 생산자, X/H 본체·EXIT_BY_AVG·사다리 재무장·RR floor 폐지·STOP_TOO_WIDE 기준·`entry.invalidate` 폐지(다음 워커), 1.2.0 활성 전환(배포 결정).
  - 진행(2026-10-04 `wk/str27-invalidation`, 본체): 패키지 `S04_SWING_BREAKOUT@1.3.0` = 네 정책이 한 단위(하나만 핀하면 컴파일 거부) — `SWING_SCENARIO_FACTORY_V2`(X = 발견된 베이스 존 하단, stop 좌표 = H = X − `hard_stop_cushion_atr` 0.5 ATR [U], 존 없음·너무 깊음 = `NO_INVALIDATION_STRUCTURE` 로 시나리오 미생성) · `SWING_INVALIDATION_LADDER_V1`(leg 는 X 초과·앵커 미만, 전 트랜치 체결 가정 계획 평단으로 Σqᵢ(pᵢ−H) ≤ 1R, 가중 3:2:2:2 [U], leg 0개 = 스타터가 1R 단일 진입) · `INVALIDATION_HARD_STOP_V1` · `SWING_PM_V3`(V2 + `invalidation_confirm_tf` D1 · `_bars` 1 · `_buffer_bps` 50 · `stop_width_cap_pct` 8, 모두 사전등록 값), `entry.invalidate` 없음. 러너: ③ 자리의 X 종가 확인 → EXIT_BY_AVG(평단 아래 `EXIT_BY_AVG_STOP_LOSS` · 이상 `EXIT_BY_AVG_TAKE_PROFIT`, 보류 시 결정 유지·재시도), H = 기존 ③ 보호 청산, STOP_TOO_WIDE = (앵커 − H) / 앵커 ≤ 패키지 상한, RR floor 폐지(×0.5 곱수), 본진입 뒤 leg 유지, 미체결 DAY leg 다음 거래일 재무장(reducer `RungRearmed` — 그 이벤트에만 rung 역행 허용), Horizon 지나면 계획 leg 폐기, leg 대기 세션은 time-stop 미계수, 트리거 재이탈 = `SCENARIO_WEAKENED` 테이프 링크(무효화 아님), 종가 판정 창이 VI 연장 종가(완료 후 2분 [U], 그 종목 VI `ACTIVE`)를 따름(전 버전), 측정 분류에 EXIT_BY_AVG 2종. envelope·IPC·DB 세대 무변경(H = stop, X = `structure_floor`), 1.0.0~1.2.0 hash·fingerprint 불변. 인수 ①②③④⑤⑥⑨ 충족, ⑦⑧ 은 J/K 그대로(남은 것 = FOCUS 내구 기록·종류별 판단·존 경계 생산자). 남은 결정 = `plan/impl/strategy-conformance.md` 결정 대기 9~14(leg 0개 단일 진입의 뜻 · RR<1.5 곱수 값 · 트랜치 가중 · kill 시 미발송 계획 leg · US X 확인 창 · 종목 성격 스케일), 미확인 = Shadow 체결기가 15:30 이후 VI 연장 단일가 주문을 받는지(`execution/**` 범위 밖), 1.3.0 활성 전환 = 배포 결정.
  - 진행(2026-10-04 `wk/symbol-plan-v13`, 종목 화면 계획): `ui.symbol_plan.v1`(`surface_http/symbol_plan.rs`, 규칙 `symbol_plan.2026-10-04.1`)이 시나리오가 고정된 판본의 계획 모델을 러너와 같은 규칙으로 고른다(`SWING_PM_V3` → §4-1, 스타터 정책 → §5-2, 그 밖 1트랜치) — 1.3.0 은 X(러너 `structure_floor`·요청 평가 `floor`)·H(= stop)·쿠션·D1 종가 확인(`manage.rs` `x_broken` 문턱, US = NOT_READY)·EXIT_BY_AVG 2갈래·`anchor − H` 폭 상한·러너 `SCENARIO_WEAKENED` 테이프 기록을 `invalidation_model` 로, 사다리를 `plan_invalidation_ladder` 직접 호출(기준 계좌 = 1R 0.5%·종목당 20%·곱수 중립, 비중·계획 평단·계획 위험 몫)로 싣고, 1.0.0~1.2.0 은 기존 계획 그대로(가산 필드만). 다른 판본에 고정된 러너 후보는 그 판본의 등록 패키지(`package_record` 읽기 전용 + `load_spkg` 재검증)로 계획하고 `PIN_NOT_ACTIVE`, 못 읽으면 활성 판본 요청 평가 + gap. 후보 행(`candidate_row`)에 `structure_floor` 가산. 차트 = X·H 선 + 정상 눌림(X~트리거)·쿠션(H~X) 상자(서버 lo·hi). 골든: 같은 시나리오 → 러너 `plan_starters` 와 화면 계획이 1.3.0(leg 있음·없음 + 종목당 한도 결속) 수량·가격·1R·Σq·Σqp·Σq(p−H)·X 까지, 폭 상한 경계(통과·거부), 1.1.0 가격·`LADDER_LEGS_UNPLACEABLE` 거부까지 일치. 구 계획 문구 수정 1건: 사다리 거부(`NO_LADDER_STRUCTURE`·`LADDER_LEGS_UNPLACEABLE`)는 러너가 스타터 자체를 받지 않는다고 명시.
  - 진행(2026-10-04 `wk/str27-fixes`, 안전 감사 M1~M8 + §4-1 확정 문구 079f0dab): EXIT_BY_AVG 결정(`x_exit`)은 lot 이 닫힐 때까지 유지 — 결정 순간 계획 본진입·leg 폐기, 청산 주문이 체결 없이 끝나 `OPEN` 으로 돌아오면 다음 체결가에 재매도, 그동안 모든 신규 매수 `SCENARIO_INVALIDATED`(M1·M3), 동결·UNKNOWN 중 확정도 기록 후 해소 뒤 재시도(M2) · 재무장 = 진짜 DAY 만기(보낸 날 세션 완료 이후 종료)만, kill 이 한 번 걸린 lot·후보가 닫힌 lot·최근 판정이 X 이탈인 lot 은 재무장 안 함(M4·M5) · leg 0개 = 스타터 1/3 + 본진입 2/3, 본진입도 없으면 스타터 단독 1/3(M6) · X 확정·H 터치(1.3.0) = 후보 `THESIS_INVALIDATED` 닫힘(쿨다운 그대로, 1.1.0 손절은 불변)(M7) · VI 연장 종가창은 1.3.0 lot 만(M8) · US X 종가 확인 = 정규장 마지막 10분(4.19 IMPLEMENTED) · 판정 체결가 vs 실제 D1 종가 오차 기록(열린 lot) · 비actionable 판정 = `INVALIDATION_JUDGEMENT` 보류 기록 · 종목 화면(`symbol_plan.rs`) 규칙·US 판정 문구 동기화. 대조표 `plan/impl/strategy-conformance.md` 4.11·4.13·4.14·4.15·4.19·4.20.

- [x] STR-28 `[100·S04]` **보유 시간 없는 구조 관리 Rust 배선** — **닫음 2026-10-06**(인수 ①~⑧ 구현·골든, 배포 o 단계 1.4.0 기본값 + `ACC_HIDDEN_GEM` 퇴역 3da8e6c7(`-RetireStrategies`)·기준지수 ACC 분리 f05b6e26 — 둘 다 첫 Shadow 기동 때 실행; 실가동 효과는 Shadow 재측정)(대표님 2026-10-06, 정본 `STRATEGY.md` §7 · 결정 `docs/research/2026-10-06-owner-decision-no-holding-time.md`). 현행 `SWING_PM_V3`(S04 1.3.0)의 TP1·TP2·time-stop·보유 상한 60·0.75R 본절·chandelier·giveback·R 배수 피라미딩을 걷어내고 구조 손절선 사다리(§7-1: 0 H → 1 장중 H1 확정 저점 본절 [U] → 1′ MFE 1.5R 폴백 본절 → 2 일봉 HL − 0.3 ATR 트레일 → 3 과열 조임 [U·기본 끔])와 구조 불타기(§7-1b: 손절선 ≥ 평단 ∧ 새 HL ∧ 직전 스윙 고점 돌파 종가, 직전 leg × 0.5, ≤ 3회, 추가 뒤 (평단 − 손절선) × 수량 ≤ 최초 1R)를 넣는다.
  - 근거: 관리 시뮬레이션(`scripts/research/acc_management_sim.py`, 국장 일봉 2011~2026, 같은 진입) — 거래당 순 R 학습/봉인: 현행 +0.11/−0.06 vs 구조 +0.44/+0.19(`near_high+vol_contract+turnover_surge`), 다른 두 진입 집합에서도 구조 관리가 높다. 구조 안은 사후 추가 비교 → Shadow 재측정.
  - 코드 차이(2026-10-06 읽기): `stock-strategy/src/policy_params.rs` 가 `tp1_*`·`tp2_*`·`time_stop_stall_bars`(1~100)·`holding_limit_trading_days`(1~250)의 0/생략을 거부하고 `priority_order` 가 문법의 정규 순서 전체를 요구 → 새 관리 문법(예: `SWING_PM_V4`, 시간·익절 rung 없음) + S04 새 판(1.4.0). 확정 저점(좌우 2봉, 완료봉)·HL 판정은 일봉·H1 공통 함수로.
  - 배포: 배포 o 단계가 1.3.0 을 활성으로 올리게 되어 있음 → 1.4.0 으로 바꾸거나 1.3.0 활성 뒤 이관(결정 필요). 기존 lot 은 진입 시점 핀 유지. 대조표 `plan/impl/strategy-conformance.md` §7 행 갱신.
  - 인수: ① 시간 경과만으로 청산 0(보유 1·60·250거래일 fixture) ② 익절 매도 0(+1R·+3R 도달 fixture) ③ 일봉 HL 확정 → 손절선 = HL − 0.3 ATR(raise-only, 낮은 저점은 변경 없음 + WEAKENED) ④ H1 저점은 본절까지만 ⑤ MFE 1.5R 폴백 본절 ⑥ 불타기 조건 하나라도 거짓이면 추가 0, 손실 중 추가 0, 추가 뒤 계획 위험 ≤ 1R ⑦ 손절선이 평단 위일 때 터치 = 익절 기록 ⑧ X 확인 이탈·H 터치·block 공시 청산은 그대로.
  - cargo: 여러 세션 상한(무거운 cargo 1개) — 시작 전 빌드 슬롯 소유 세션 확인.
  - 진행(2026-10-06, 이 세션): `SWING_PM_V4`(`policy_params.rs` `PositionGrammar::SwingLadder`·`SwingLadderParams`, 키 20개) + `STRUCTURE_LADDER_V1`(`ExitPriority::StructureLadder`) 등록 · `stock-position::policies::ladder`(손절선 후보·구조 불타기) + 격자 분기(`StrategyParams.ladder`·`ManageFactsInput.ladder`) · 리듀서 불타기 검사 = "새 손절선 < 추가 매수가"(손절선 ≥ 새 평단 허용) · `manage.rs` `ladder_facts`(D1·H1 완료봉 `fractal_pivots` 좌우 2봉, D1 Wilder ATR14, EMA20), 한 HL 에 불타기 1회(`ladder_add_pivot_ns`), V4 에서 US 계획 target 청산 생략·집중관찰 TP 레벨 생략 · 러너 H1 보관 70봉(V4 활성 시) · 화면 `exits`·`plan_model` V4 분기 · 패키지 `S04_SWING_BREAKOUT@1.4.0` · 배포 o 단계 기본값 1.4.0. 인수 ①②③⑤⑥ 골든(`stock-host/tests/manage.rs` 사다리 5건, `stock-position` ladder 단위 10건, `stock-strategy/tests/golden_structure_ladder.rs`). 후속(2026-10-06): ④ H1 본절 러너 골든 · ⑦ 회고 귀속 `PROFIT_STOP` · 반사실 경로의 일봉 구조(`manage::daily_higher_low` 공유) · 대조표 §7 행(7.40~7.49) · 데스크 시나리오 화면 V4 관리 표시 · 매매 회고 "다른 청산 규칙이었다면"(`review_alternative_exits.v1`, 과열 3·4ATR·O'Neil 25 %·7/8일 상승 — 대표님 10-06: 실매매 대신 회고에서 비교). 단계 3 과열 조임·고정 익절은 측정(`docs/research/2026-10-06-acc-factor-search/README.md` 전략 유형별 익절 규칙)에서 이득이 없어 넣지 않음.
- [ ] STR-29 `[R]` **급등주 포착 — 확률 등급 + 발견 패키지**(대표님 2026-10-06 "우리 검출기로 그날 상한가 가는 종목, 일주일내 상한가 및 몇십프로·몇백프로 오르는 종목 국장·미장 상관없이 싹 다 잡아내고 진입까지 … 점수도 정확하게 … 점수보다는 등급, 점수를 구간으로"). 측정 기준선 = MEA-17, 첫 입력 태그 = DAT-27.
  - 모형: 결정 시점 특성 → P(라벨) (MEA-17 라벨별). 특성 = 기존 커널(구조·RVOL·RS·추세 템플릿·검색식 태그·상한가 거리 태그) + **수집만 하고 아무 Rust 경로도 읽지 않는 데이터**: `kr_pgm_stk`(프로그램매매)·`kr_trdvol`(매수/매도 체결량)·`kr_est`(추정실적)·`us_rank_*`(미장 순위)·`kr_slb*`(예탁원 대차)·DAT-27 공매도 대용·공시 이벤트·뉴스 속도·섹터/테마 모멘텀.
  - **잔차 설명 루프**(대표님 "반영 못한 데이터들은 약간의 설명을 해주는 느낌으로 비율이 1에 근접"): 현재 모형이 놓친 사건(MEA-17 ④)을 보고 특성 묶음을 하나씩 더한다. 묶음마다 walk-forward 홀드아웃에서 증분 개선(로그 손실·상위 등급 정밀도·재현율)이 사전 기준을 넘을 때만 채택, 실패도 trial 원장에 남긴다(MinBTL·DSR, STRATEGY §11).
  - **등급 = 보정된 확률 구간**: S/A/B/C/D 를 P 구간으로 정하고 구간마다 n·정밀도·재현 몫(coverage)을 함께 게시(Calibration Registry, §11). "비율 → 1" 은 상위 등급의 정밀도를 올리는 것이고, 구간을 좁히면 정밀도는 오르고 잡는 수는 준다 — 두 숫자를 같이 본다.
  - 권한 사다리(§11 그대로): ① `SHADOW_PROBABILITY_SURFACE` 데스크 표시(가중 0) ② Shadow 발견 소스 = 새 전략 패키지(Family, TOML 플러그인 — 하드코딩 검출기 아님)로 가상 진입, 진입·손절·관리 = 기존 §4-1 무효화·§5 게이트·§7 구조 사다리 그대로 ③ 사이징 곱수 ④ live 는 LIVE 게이트.
  - 결정 대기(대표님): (a) **당일 상한가**는 07:00 일봉 스캔으로는 못 잡는다 — 장중 발견(M1 스트림, 수집기 있음)과 장중 진입 트리거가 필요하고, §5-1 추격 강등(상한가 5% 이내 → QUEUE)과 부딪친다. 보유는 스윙(§7) 그대로 두는 장중 진입을 허용할지. (b) 승률 100%는 도달할 수 없다. 측정 목표 = 등급별 정밀도(+ 잡는 수), 승률만 좇으면 §0 이 수익원이라 한 오른쪽 꼬리를 자른다. (c) 등급 → 사이징 곱수는 지금 미배선(`plan.rs:108`) — 연결은 별도 승인.
  - 인수(단계 ①): MEA-17 기준선 대비 상위 등급 정밀도·재현율 개선이 홀드아웃에서 사전 기준 통과, 보정 오차(reliability) 표 게시.
  - 진행(10-06): 트랙 A(가격·거래대금 40특성) 홀드아웃 `UL_W1` 배수 3~7(C6 2.29·러너 1.23)이나 다음 날 시가 매수 5세션 순수익 −2~0% — 잡기 ≠ 먹기, 결과 `docs/research/2026-10-06-mover-precursors`. 트랙 B = KIS 투자자별 일별 2006-09 까지 확인, 전 종목 2010~ 백필 진행(`kr_flow_backfill.py`) → 수급 특성 추가가 다음. 방향(§10, README §8): 시장·업종·DART 특성 홀드아웃 합격 3/112 — 방향 정보 없음. 수급(§11, README §10): 백필 2010~ 3,486종목 완료 · 방향 조건 0 · 전조에선 "기관 부재"(기관 순매수일 ≤ 2/20) ∧ 모멘텀이 홀드아웃 3.5~4.4배(수급 없는 최고 6.75배보다 낮음). 관리 시뮬(사전등록 §9, README §7): 6집합 × 60안 중 학습 t ≥ 2 양수 0 — 먹기 미입증. 사후 진단: 이 조건들은 +30 % 와 −20·−30 % 확률을 함께 4~10배로 올려 방향 기대값 ≈ 0. 1.4.0 초기 손절은 급등 직후 중앙값 24~46 % 아래라 8 % 상한에서 진입 거의 0 → 급등주 무효화 앵커는 대표님 결정, 방향은 수급(트랙 B)으로 가설 검증.

- [ ] STR-31 `[100·S04+]` **셋업 카탈로그 22종 + D3 → 러너 발굴·셋업별 시나리오·진입 방식·데스크 차트**(정민님 2026-10-11 "추가로 넣어야지 지금은 너무 부실해 52주 모멘텀, 박스돌파, 급등 뒤 눌림, 하락 지지선 분할 매수, 더블바텀, 삼각수렴돌파 … 각 패턴을 충족시킬 그때의 지표조건 싹 연결해서 검색식을 두고 … 차트에 그려지게 … 이거에 맞는 시나리오만 만들어놓고 매매에 넣어놔도 매우 정확해질거야"; 결정 = `docs/research/2026-10-05-owner-decisions.md` 2026-10-11 절: 전부 연결 뒤 Shadow·모의 기동, 새 셋업은 Shadow·모의 바로 매매, 자본 = 측정 기대값 순 + 셋업별 상한). 계약 = `plan/impl/STR-31-setups.md`(동결 v1, WP-A~F). 인수 = 그 문서 §7 골든·e2e 11건 + 8 패키지 컴파일 + S04 1.4.0 지문 불변 + 데스크 overlays.setups·ui.setup_screen.v1 실화면. 측정 = c2 L2 하네스(사전등록 v2) → `strategies/capital/setup_priority.v1.json`.
  - 계약 이력: v1 8110d896(동결) · v1.1 eb23c801(B↔C 인터페이스) · v1.2 ff7bf757(트리거 TF = T1 없는 패키지 M15, S08 만 M1 —
    `anticipatory_observation_tf` 는 `entry.trigger_tf` 와 같아야 해서, c2 WP-F 발견).
  - WP-F(c2, 10-11): 패키지 8개 + 자본 순서 표 eba6efa6 — 계약 §2 공통 항목 그대로(관리·청산·자본·무효화 어휘 = S04 1.4.0 값, primary D1 · context
    W1 · D1 warmup 260). cargo 없는 사전 점검 통과(스키마 · 8개가 33쌍을 겹침 없이 분할 · 1.4.0 값 일치). 컴파일은 WP-B 착지 뒤 —
    `golden_setup_packages` 가 각 패키지의 pm 지문 축을 표와 대조(표에 canonical text 동봉). 표 = PREREGISTERED 33행(사전 순서 rank 1–33,
    C8, 쌍별 상한 2, 사다리 의존 14행 `LADDER_UNMEASURABLE_V1`, measurement null). 문서: STRATEGY §3-2b(S04R 행 · 셋업 패키지 표 · D3) ·
    §4-1(S04R · D3 행 · 셋업 X 문단) · IMP-50 §19 C · scan-setups README §6-3. 남음: tag-edge `scan_setup` 64 → 67(c2).
  - 측정(c2): 사전등록 v2.1 64d35374(결과 전 계약 정렬) → `stock-research l2-daily`(브랜치 c2-l2-daily, BAR_ONLY — 매니페스트가 패키지
    pm 축을 기록) → `setup_priority.v1.json` RESEARCH_L2 행(DEV 거래 ≥ 100 인 쌍만 MEASURED, (cap, pm) 그룹 안 DerSimonian–Laird 수축,
    순위는 표 전체 — 값 내림차순·prereg_rank 동점). 사다리 의존 쌍은 하네스 v2(균등 3분할 leg) 뒤.
- [ ] STR-30 `[R→S04]` **선정 품질 축 — 차트 핵심 + 재무 거르개, 관측 태그(가중 0)**(대표님 승인 2026-10-07, 정본 `STRATEGY.md` §3-2a,
  근거 `docs/research/2026-10-06-acc-factor-search/README.md`).
  - 생산자: 단면 값 `near_high` · `trend_tpl` · `cash_quality` · `earn_yield`(연간 재무, 공개일 ≤ 판정일, 연결 우선 — 연구 스크립트
    `acc_factor_search.py` 의 정의 그대로) → 후보 규칙 ⓐ `near_high + trend_tpl + cash_quality` · ⓑ `near_high + earn_yield` 의 단면
    백분위 평균 상위 10 % 여부. 자리 = `stock-analysis screen-inputs`(기존 단면 생산자, 아침 연쇄 3단계) — 재무는 분석 lake
    `fundamental_periods` CURRENT.
  - 연결: 러너 후보 태그 2개(가칭 `SELECT_QUALITY_TREND_CASH` · `SELECT_QUALITY_HIGH_VALUE`) + 축 값 태그는 만들지 않는다(규칙 둘만) ·
    `candidate_tags` 등록·규칙 판본 올림 · tag edge FDR 가족은 따로(셋업 태그와 같은 방식, 13e37963). 검색식 게이트·등급 축·사이징은
    읽지 않는다.
  - 데스크: 종목분석 심층에 재무 거르개 결과(규칙 ⓐ·ⓑ 판정과 규칙 점수 백분위 `pctile_a`·`pctile_b`, 재무 값 `cash_quality`·`earn_yield`)
    표시 — 값은 백엔드가 낸다. 지표별(`cash_quality`·`earn_yield`) 백분위는 내지 않는다(리드 결정 2026-10-07).
  - 인수: ① 연구 패널의 한 기준일 단면과 생산자 출력의 규칙 판정 일치(골든) ② 재무 없음 = Unknown(0 아님), 공개일 뒤 값 미사용 fixture
    ③ 아침 연쇄 뒤 태그 행 존재 ④ tag edge 에 두 태그가 따로 잡힘. 승격(가중)은 §11 기준을 넘은 뒤 대표님 확인.
  - 나눔: Rust 생산자·러너 태그는 리드 배정(stock-analysis·stock-strategy·stock-host), 연구 정의·골든 표본은 세션 35.
  - **생산자 완료(세션 35, 2026-10-07)** — `stock-analysis screen-inputs` 가족 `select`(기본 켜짐, KR), features 세트 `scrin_select`:
    QTY `rule_a_trend_cash` · `rule_b_high_value`(1/0, 모집단 밖·재무 입력 없음 = MISSING) · `rule_a_reason` · `rule_b_reason`
    (그 규칙이 MISSING 일 때만, 판정 순서대로 1 `outside_population` · 2 `no_annual_statement` · 3 `financial_input_missing` ·
    4 `no_score` — `screen_inputs::SELECT_MISSING_REASONS`, 규칙 `screen-inputs.2026-10-07.2`) · `eligible`(1/0) · `ineligible_bits`
    (1 그 세션 봉 없음 · 2 종가 < ₩1,000 · 4 `adv20_research` < ₩10억 · 8 한 구간 252세션 미달·단절 · 16 기술 지표 8개 중 계산 불가) ·
    `session`(판정한 D1 세션 YYYYMMDD) · `fund_fiscal_year` · `fund_scope`(1 연결 · 2 별도 대체) / STAT `near_high` · `trend_tpl` ·
    `adv20_research` · `cash_quality` · `earn_yield` · `pctile_a` · `pctile_b`(점수 내림차순 백분위, 낮을수록 좋음).
    **`adv20_research` ≠ 러너의 유동성 하한 입력** — 연구 정의(봉의 저장 거래대금, 없으면 뷰의 종가 × 거래량) 그대로라 모집단이
    연구와 같다. 러너 하한은 `daily_values` 공식 값으로 빈 거래대금을 채운다(DAT-28) — 다음 사전등록이 공식 값으로 재측정하면
    바꾼다. 재무 = DAT-11 규칙(공개일 ≤ D1 세션, 가장 새 사업연도 → 가장 늦은 접수, 두 API 행 칸별 합침, 연결 우선).
    D1 = 연구와 같은 읽기(`stock_analysis::daily_view::read_daily_panel` — `stockcore.bars_view_panel` 이 같은 함수를 부른다).
    골든(`scripts/research/acc_selection_golden.py`, 306ef0fe, 기준일 2023-08-31): 단면 1,072종목 규칙 판정·백분위 연구와 일치
    (ⓐ 98 · ⓑ 88), 8종목 기술 지표 일치(f32 허용오차), 옛 연도 정정이 새 연도를 밀어내지 않음·두 API 합침 고정.
  - **러너·데스크 완료(4239413b, 리드)** — 후보 태그 `SELECT_QUALITY_TREND_CASH` · `SELECT_QUALITY_HIGH_VALUE` · 관문
    `SELECT_QUALITY_JUDGED`(가족 `select_quality`, 등록 121 → 124, 규칙 `candidate-tags.2026-10-07.1`, 가중 0), 데스크 재무 탭
    `selection_quality` 블록. **tag edge 완료(세션 35)** — FDR 가족 `select_quality` 따로(기본 가족 57 그대로), 두 집단 = 관문
    `SELECT_QUALITY_JUDGED` 있음 ∧ 그 규칙 미판정 아님(ⓐ·ⓑ 가 따로 MISSING 이 되므로 태그별 기준률), 규칙 `tag-edge.2026-10-07.1`.
    **10-07 밤 추가(대표님 결정 — 수급 연속 태그 측정 대상)**: 데스크 MISSING 사유 = 생산자 `rule_a_reason`·`rule_b_reason`(005f96cc) 완료 ·
    수급 `SUPPLY_FOREIGN_INST_STREAK`·`SUPPLY_ACCELERATING` + 관문 `SUPPLY_FLOW_JUDGED`(가족 `supply_flow`, 등록 124 → 127, 규칙
    `candidate-tags.2026-10-07.2`, tag edge `tag-edge.2026-10-07.2`, FDR 묶음 base 57·scan_setup 64·select_quality 3·supply_flow 3 고정, dc3e58b6, b7) ·
    데스크 종목 관측 태그 + 측정값(055f5a15, 러너와 같은 판독 규칙 `feature_knowable_ns`). ~~결정 대기: FUND_QUALITY_STRONG·SUE_EARNINGS_PREMIUM 측정 여부~~
    → **대표님 결정 2026-10-08("태그 엣지 측정 대상에 FUND_QUALITY_STRONG·SUE_EARNINGS_PREMIUM 추가(권장대로) — 측정만, 가중 0")
    코드(qfresh)**: 가족 `fundamentals` = 관문 `FUNDAMENTALS_JUDGED` + 두 태그(등록 127 → 130, 규칙 `candidate-tags.2026-10-08.1`, tag
    edge `tag-edge.2026-10-08.1`, FDR 묶음 base 57·scan_setup 64·select_quality 3·supply_flow 3·fundamentals 3 고정). 관문 = 둘 중
    **하나라도** 판정됨(수급의 "둘 다"와 다름 — SUE 가 따로 MISSING 이 되는 일이 많아서: 10-08 KR 최신 세션 SUE MISSING 875/2,638,
    US 3,898/5,360; "둘 다"면 US Piotroski 태그가 많아야 27 % 종목에서만 재진다), 태그별 미판정은 tag edge `judged_for` 가 그 태그만
    두 집단에서 뺀다. KR·US 둘 다(`runner_inputs::SCREEN_TAGS` 가 `scrin_fund` 를 두 시장에 채택). 생산자 = `stock-analysis
    screen-inputs` `scrin_fund`(KR 10-08 09:20 KST 세대 7 · US 10-07 20:45 KST 세대 6 커밋 확인).
    (SHORT_COVER_CANDIDATE 는 판정 불가 유지로 제외). 이전 남음 줄:
    남음: ~~데스크가 MISSING 사유를 `rule_a_reason`·`rule_b_reason` 에서 읽도록 전환(리드)~~ · 인수 ③ **생산자 쪽 확인(10-08,
    세션 35, 읽기 전용)**: 08:15 아침 연쇄(`STOCK Ingest D1 KR morning` 결과 0, 3단계 `screen_inputs` exit 0) 규칙
    `screen-inputs.2026-10-07.2` · `select: session 2026-10-07 · lanes 2735 · eligible 801` · `scrin_select` CURRENT 1(40,308행) —
    ⓐ 1 = 75 · 0 = 683 · MISSING 1,862, ⓑ 1 = 73 · 0 = 663 · MISSING 1,884; 사유 행은 그 규칙이 MISSING 인 종목에만(판정된 규칙에 사유 0,
    MISSING 인데 사유 없음 0), 코드 분포 ⓐ 1 `outside_population` 1,819 · 2 `no_annual_statement` 5 · 3 `financial_input_missing` 38,
    ⓑ 1,819 · 5 · 60(4 `no_score` 0) = run report 의 unknown 사유 수와 일치. **러너 태그 행(인수 ③ 나머지)·tag edge 두 태그 측정(인수 ④)은
    러너가 도는 Shadow 시작 뒤** — 지금은 러너 미가동이라 확인 대상이 없다.

## 검수 반영 — S04 실배선과 교체 연구 (2026-10-01)

SB-6는 DAT 통합표의 STR-18·20·21·23에 병합한다. 기업 질/가격 부담/매매 자리/자료 충족/실제 자격을 분리하고, 독립 지평의 원점수·제한·근거·미확인을 표시한다. LLM은 근거 있는 설명만 작성한다. 조건부 시나리오·경제환경 후보는 실제 유니버스·완료봉·PIT 기업 노출·정산 수급으로 만들며 반대 근거/가격거리/무효화/만료/후보없음을 운반한다. 분석 요청 완료와 ACC 입력·S04 결정은 별도다. 연구 가중/진입 규칙·임계·사이징을 승격 검증 없이 변경하지 않는다.

원 후보 조건 연결 후속(10-03, DAT-15): 연구 packet/기업 macro 조회는 기존 스캔의 정확한 후보/봉/PIT 입력 문서와 시나리오 생산자 조건을 관찰 영수증으로 보존한다. `SUPPORTED`/`CONDITIONAL_SETUP_OBSERVED`는 현재 entry/activation/capability 판정이 아니며 LLM은 해당 원 조건만 설명한다. 같은 종목의 다른 스캔을 대신 연결하지 않고 보류/거절/만료/미보존을 유지한다. S04/ACC 규칙·선정/사이징/발주 권한·매매 가중은 변경하지 않는다. 기업 노출→실제 후보→현재 패키지 자격의 완전한 대조 및 승격/경제성은 여전히 열린다.

이 절은 기존 STR ID/S8 D의 상세이며 STRATEGY의 규칙을 변경하지 않는다. 데이터 계약은 DAT 상세, 모듈 계약은 S8 상세, 실험 판정은 MEA 상세를 참조한다. owner = Rust strategy/position/host; Python은 provider·연구, UI는 read model 표현이다. 고정 손실/DD/heat/상관 경고를 신규 차단으로 되돌리는 변경은 STR-22 결정과 충돌하므로 포함하지 않는다.

### 1. 현재 경로를 기준선으로 고정 — STR-21 / S8 C·D

- 확인 범위: authored 패키지 S04/ACC 각 1.0.0. 실제 discovery enum은 D1BreakoutDetectorsV1, detector는 momentum52w/rectangle 두 개, family classifier는 F02 또는 UNRESOLVED. legacy US 스캔의 많은 검색식은 표시·관측이며 Rust 진입 경로가 아니다.
- 작업: package→required capability→producer→feature/family→discovery→candidate→scenario→entry→capital→PM→intent까지 dependency map을 compiled package/read model에서 생성. 코드 존재/registry 등록/호스트 공급/실행 관측을 각각 표시한다. 추적되지 않는 legacy 결과를 거래 입력으로 섞지 않는다.
- 인수: S04 한 종목의 원천 row부터 주문 의도까지 correlation chain과 핀/시각/탈락 사유를 조회. unsupported family는 UNRESOLVED, 미배선 policy는 NOT_READY/명시 거부. candidate 수를 늘리기 위해 미지원 family를 F02로 자동 승격하지 않는다.

### 2. 스캔·구조·시나리오 정합성 — STR-21·20 / MEA-12

- 현행 보존: momentum52w는 252봉, 이전 고가 근접·이전 30 close CV·이전 20 volume 기준; rectangle은 완료봉·확정 swing·터치/폭/추세/돌파 여유 규칙. 판단 봉을 기준 창에 넣지 않는 causal 경계, 탐지 TTL 및 두 탐지 합성의 현재 선택 규칙을 fixture로 고정한다.
- 작업: detector policy/version/파라미터/사용된 reference window/봉 revision/trigger/base/선택 이유를 scenario에 연결. 새로운 detector 추가는 S8 Tier B extension, existing primitive 조합은 Tier A package. 알고리즘 수 확장은 `[R]`이며 두 detector의 정본 배선 완료와 분리한다.
- 구조: `stock-data/structure/key_levels.rs`의 prior-day/weekly swing/MA/trendline/탐지 레벨과 `level_map.rs`의 군집화·출처를 유지. H1은 현재 D1/W1 구조를 완료 H1 close에 anchor하는 경로이므로 실제 H1 swing 구조와 구분한다. `STRUCTURE.SWINGS`·SWING_LOW 소비 입력은 producer/readiness/available_at까지 연결한다.
- 인수: 미래 봉 추가 전후 이미 확정된 판단 불변, pivot 발생 시각과 confirmation 가용 시각 구분, 동일 tick/bar tape의 동일 레벨/시나리오 hash. nearest support/TooDeep/Absent fallback의 provenance 노출. 동일 고가에서 파생된 여러 레벨을 독립 증거로 과장하지 않는다.

### 3. 진입 입력·guard 의미를 완전 전개 — STR-19·21 / DAT-12

- 현행: `level_respect`는 완료 close가 frozen trigger×1.001 이상인 조건이며 실제 retest/매수 흡수 판정이 아니다. `resistance_break`는 close≥trigger, invalidation은 touch 후 close<trigger×0.995. 이름과 실제 식/단위/시점을 설명에 함께 표시한다.
- 현행 `tick_rvol`은 틱 직전 burst가 아니라 누적 거래량의 시간 진행률 보정 pace. 이전 20 세션 baseline·elapsed floor 0.05·session cumulative 범위·turnover floor의 고정/KR 기준을 snapshot으로 전개한다. 마감·세션 길이는 DAT 달력 수정과 같은 원천이다.
- 작업: M15/M30/H1/D1/W1별 필수 입력의 실제 공급을 대조. 각 guard TRUE/FALSE/UNKNOWN, 현재 값·기준값·차이·사용 quote/bar revision·staleness를 backend Decision Memory에 기록. 고빈도 raw snapshot을 매번 JSON으로 쓰지 않고 상태/조건 변화·결정 시점과 bounded 집계를 남긴다.
- 인수: 장 시작 직후·장중 첫 구독·history gap·조기폐장·낮은/비교불가 volume·호가 stale·trigger touch 후 이탈·candidate TTL 경계 fixture. 입력 결손과 조건 미충족을 구분하고, 거래 0건을 곧바로 버그/전략 무효로 판정하지 않는다. 레벨 재테스트 조건을 도입하려면 새 entry policy/version과 연구 결과가 필요하다.

### 4. 사이징·유동성·사다리 실제 배선 — STR-4·14·22

- 근거: `composition/runner.rs`의 InstrumentFacts에서 adv_turnover/sector가 None, `composition/plan.rs`의 SWING grade/vol/regime/overheat는 1. target NONE이면 RR multiplier도 1. planner는 전체 1R 단일 leg이며 SWING_3_TRANCHE 선언을 여기서 결정하지 않는다.
- 먼저 정본 대조표: 축별 규칙/현재 producer/현재 fallback/필수 여부/수량 효과/변경 권한을 작성한다. HG grade를 SWING grade로 임의 대체하거나 generic regime을 ACC benchmark 게이트로 치환하지 않는다. 연결할 수 없는 축은 계산식과 결손 사유를 드러내고, required면 거부, optional이면 정본 정책을 따른다.
- 입력 배선: 계좌별 NAV/현금/예약/기존 lot/pending, 구조 invalidation stop, point-in-time grade/ATR/유동성/sector/승인된 시장 context. ADV는 missing 시 clip 생략+stamp가 현재 정본에 허용되어 있으므로 이를 계약 위반으로 기록하지 않는다. 실제 ADV source/date/통화·단위가 생기면 기존 clipping과 일관되게 연결한다.
- 사다리: `STRATEGY.md` §14의 starter/leg2/leg3 배분·resting LIMIT·유효창·총 예약·partial/cancel/UNKNOWN을 패키지→CapitalRequest→실행으로 연결. 한 leg만 체결한 lot의 initial planned R와 추가 이후 관측 R를 구분; net-R 성과 분모는 승인된 진입 동결 정의로 통일한다.
- 인수: 손으로 계산한 NAV/stop/곱수/lot/fee rounding 수량 fixture; KR/US 서로 독립; missing ADV stamp; starter partial+leg cancel/UNKNOWN에서 예약 조기 해제 없음; pending exposure 이중 계산 없음; 총 위험/수량/현금 보존. 기존 spread/quote/kill/진실성 게이트 유지.
- 연구용 보고: gross planned loss 외 gap·slippage·fee 포함 stressed loss/notional/ADV participation을 표시. 관측 축을 자동 loss 차단으로 바꾸지 않는다. 계산된 0.5% planned risk를 최악 실제 손실 보장으로 표현하지 않는다.

### 5. PM·청산의 producer와 단위 — STR-16·20·19 / S8 D

- 보존할 경로: lot별 policy pin, entry ATR, SL raise-only, protective/discretionary 구분, partial fill·oversell 방지·cancel/deadline·세션 밖 carry, 체결 전 high를 MFE에 섞지 않는 처리. kill의 신규 위험 차단과 보호 exit 분리를 유지한다. 수량 truth 자체가 UNKNOWN/모순이면 무조건 가상 전량매도로 해결하지 않고 reconcile/escalation 계약을 따른다.
- gap 배선: `manage.on_bar`의 forecast None은 forecast 미공급으로 표시; `STRUCTURE.SWINGS` 입력은 DAT 구조 producer부터 연결. forecast를 안전 보호의 필수 입력으로 새로 만들지 않는다. 피라미딩 reducer 존재와 실제 add signal/예산/체결 producer 연결은 별도 인수다.
- 단위 대조: 현 time_stop `bars_held`는 host에서 distinct trading sessions 기반이며 M15 봉 5개를 뜻하지 않는다. 세션 누락/휴장/재시작/거래정지를 포함한 trading_days 계산을 명시하고 정본과 비교. ATR entry-fixed와 신규 dynamic ATR policy는 다른 버전으로 실험한다.
- TP 의미: 현재 TP1 25%, TP2 33%는 발동 시 remaining qty 기준. 100주→TP1 25주→TP2 floor(75×0.33)=24주. 초기 수량 기준으로 바꾸거나 TP/BE 임계를 바꾸는 것은 새 PM 버전 연구이며 조용한 버그 수정으로 처리하지 않는다. 가격=entry인 BE와 수수료 포함 net BE도 구분한다.
- 인수: 보호 exit와 TP/SL raise 동시 발화의 정책 lattice 우선순위, first/partial fill 전후 MFE/MAE, TP partial→cancel/retry, halt/gap/limit lock의 미체결, 재시작 다음 세션 deadline, pin 교체 금지, 초기/remaining qty 분모 fixture. 신규 risk gate가 가능한 보호를 막는 사례 0, 수량 불명에서 oversell 0.

### 6. 교체해 비교할 연구 묶음 — STR-7 및 S4 `[R]`

공통 선행 = DAT 가격/PIT/품질 정합성, S8 교체 계약, MEA L1/L2/L3. 아래는 연구 후보이며 현재 임계 변경·판단 가중 활성 승인이 아니다. 사전등록된 baseline 대비 단일 축부터 평가하고, 조합은 interaction 가설을 등록한 별도 trial이다.

| 교체 축 | 후보 비교와 질문 | 비교 출력·부작용 |
|---|---|---|
| Discovery | 현 momentum52w/rectangle 분리·합성·ablation, 추가 구조 detector | 기회 수/중복/진입 전환/net R/coverage; 특정 detector가 선택을 독점하는지 |
| RVOL | 선형 pace / 과거 같은 시각 volume profile / 최근 burst | 시간대별 발화·누락·비용 후 결과; 오픈 floor/중도 구독 민감도 |
| Turnover | 현재 고정 floor / ADV 비율 / 같은 시각 기대 turnover | 유동성·체결률·시장별 단위; 저유동 종목 확대 손실 |
| S/R | 기존 confluence / TF별 분리 / role flip·accept/retest/fail | bounce·돌파 실패·MAE·stop distance·가용시각; 레벨 중복 제거 |
| Entry | 현재 close 확인 / retest 확인 / breakout 후 지연 | fill/no-fill·갭·추격·missed opportunity; 비용 증가 |
| Regime | benchmark gate/context / 기존 5-vote trend / breadth·factor | 국면별 증분 정보·turnover·tail loss; 상관된 vote를 확률로 취급 금지 |
| PM/Exit | 기존 PM / 구조 trail / fixed vs dynamic ATR / TP·BE·time 규칙 | net R/MFE capture/MAE/holding/TP 기여/재진입 비용/미체결 보호 |

지지저항에 VWAP/anchored VWAP/volume profile/개장 범위/장전 레벨을 추가할 때 거래량·세션·anchor 정의와 최소 입력 품질을 먼저 고정한다. 매물대·호가 흡수·체결 강도는 tick/book 깊이와 통합 volume 품질을 확인한 연구만 등록한다. 과거 레벨로 미래 구간을 설명하는 그림과 실제 당시 사용 가능한 신호를 구분한다.

### 7. ACC 결정과 완전한 관리 경로 — STR-23·10·14·16

- 기존 4결정 선택지는 위 STR-23 그대로이며 승인되지 않았다. 4건 해결만으로 ACC 실가동 완료라고 하지 않는다: discovery 없음/승격 required 부재/W1 warmup/holdings 결손 외에도 현재 planner는 ACCUMULATE_UNMANAGED로 거부하며 ACC 관리·트랜치 orchestration이 필요하다.
- 결정 뒤 작업 순서: grade field coverage·unknown bounds 검증 → direct-A 또는 promotion별 dependency 분리 → discovery/candidate → ACC scenario → target-weight·grade×benchmark 방향·12 tranche 일정 → 자본 예약/partial/UNKNOWN → 재평가 미처리 신규 tranche WAIT → thesis invalidation/승격/청산 → lot accounting·Shadow E2E.
- 승격은 기존 SWING TP1/grade/benchmark 정본 조건, lot owner 이전·수량/현금·성과 귀속·핀 migration event를 일관되게 처리한다. 승격 때문에 기존 보호 stop을 넓히는 변경은 허용하지 않는다. 기존 leverage upper/lower bound의 UNKNOWN 처리를 debt=0으로 단순화하지 않는다.
- 인수: A 직접 경로와 승격 경로의 required 입력을 각각 제거한 거부 fixture; grade C/UNKNOWN 거부; 12 tranche 중 partial/restart/calendar skip/agenda overdue; 승격 동시 이벤트 중복 0; thesis 악화 후 추가매수 0; all pending/lot/account 보존. 모델·패키지 통과, 후보 생성, 가상 체결, 관리 지속을 각각 입증한 뒤에만 ACC Shadow 경로 완료다.
