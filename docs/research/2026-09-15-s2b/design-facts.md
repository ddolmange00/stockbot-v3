---
type: research
status: final
date: 2026-09-15
owner_id: STR-*
source: session 8517b372 scratchpad/research/design_facts.md
---

# design_facts — 매매 파이프라인 설계 사실 전량 추출 (2026-09-14)

> 조사자 = researcher(내부 문서 조사). 읽기 전용. 모든 항목에 1차 출처 `파일:줄`.
> 상태 라벨: `[구현됨]` 코드에서 값·배선 확인 · `[설계만]` 문서에만 존재(코드 미확인/미배선) ·
> `[폐기됨]` 명시적 폐기·삭제 · `[불일치]` 문서≠코드 · `[미확인]` 이 조사 범위에서 확인 못 함.
> 코드 대조는 이 세션에서 직접 grep/Read 한 것만 `[구현됨]` 으로 표기했고, 문서가 `file:line` 을
> 제시했으나 내가 그 줄을 직접 열지 않은 것은 `[설계만]`(문서 주장)으로 남겼다.

---

## 1. 유니버스·데이터 품질·유동성 하한

- [구현됨] KR 유니버스 시총 하한 = 1,000억 KRW (`KR_MIN_MARKET_CAP_KRW = 100_000_000_000`) — trade/observe/providers/krx_universe.py:49
- [구현됨] KR 유니버스 일거래대금 고정 하한 = 50억 KRW (`KR_MIN_TURNOVER_KRW = 5_000_000_000`) — trade/observe/providers/krx_universe.py:50
- [구현됨] 유동성 하한 **월별 재교정**: 최근 20 완료세션 시총적격 코호트의 하위 `0.6513` 분위로 산출(`KR_LIQUIDITY_FLOOR_QUANTILE=0.6513`·`KR_LIQUIDITY_LOOKBACK_DAYS=20`) — trade/observe/providers/krx_universe.py:332-333
- [구현됨] 재교정 클램프 = [10억(`KR_MEASUREMENT_MIN_TURNOVER_KRW`), 50억] — 넓히기만. basis 라벨 `quantile_clamped_low`/`quantile_clamped_high` — trade/observe/providers/krx_universe.py:322,342-343
- [설계만] 재교정 원장 = `data/state/kr_liquidity_floor.json`, 쓰기 = 라이브 스캔 1지점, 읽기 = 유니버스 하한·발화 확인 게이트·데스크 해설 3곳 — flow_V2/observe/README.md:98
- [설계만] 실측: 같은 50억이 2026-01 하위 0.651 → 2026-08 하위 0.736 분위로 이동(시총적격 통과 549→359종목). 8월 재교정 결과 50억→28.1억 = 통과 381→465(+22%) — flow_V2/observe/README.md:98 · flow_V2/PLAN.md:2146
- [설계만] 재교정 실값 첫 실물 = 2026-09-07 06:37 원장 28.07억 `quantile_recalibrated` — flow_V2/PLAN.md:2150
- [구현됨] 유동성 축 env 키: `KR_LIQUIDITY_FLOOR_MODE`(기본 quantile · `fixed`=구 고정 50억)·`KR_LIQUIDITY_FLOOR_QUANTILE`(0.6513)·`KR_LIQUIDITY_LOOKBACK_DAYS`(20)·`KR_MIN_TURNOVER_KRW`(운영자 오버라이드)·`ENTRY_CONFIRM_TURNOVER_MIN`·`KR_MAX_PARTICIPATION_PCT`(1.0) — flow_V2/observe/README.md:274-283
- [설계만] 참여율 상한 = 주문 notional 의 ADV 1.0% 초과분 **수량 축소**(차단 아님). ADV 결손 = NaN 스탬프·clip 미적용, 1주 미만 = 무진입 — flow_V2/observe/README.md:283 · flow_V2/PLAN.md:2146
- [설계만] 참여율 clip 이 사다리 경로(눌림/리테스트)를 우회하던 S2 결함 → L1-fix 로 tranche_plan 레그 비례 축소 수리 — flow_V2/PLAN.md:2147 · flow_V2/PLAN.md:2146(3b74761d)
- [설계만] X-1 발화 확인 게이트의 `turnover_min` 도 같은 재교정 하한을 쓰므로 50억→28.07억(−44%)으로 동반 완화됨(설계 의도 = 두 게이트 한 잣대) — flow_V2/PLAN.md:2147
- [구현됨] 펀넬 hard 필터 4종만 실제 BLOCK: `UNIVERSE_FILTER`·`DATA_QUALITY`·`SCOUT_SCORE`·`RANK_QUOTA`. LIQUIDITY/SPREAD 는 universe predicate 에 통합돼 `NOT_EVALUATED` — flow_V2/observe/README.md:45-46 (근거 scan_orchestrator.py:123-128)
- [설계만] DataQualityGate = STALE·CORRUPT 병렬 수집·둘 다 보고, 우선순위 CORRUPT>STALE>OK — flow_V2/observe/README.md:59 (data_quality_gate.py:51)
- [설계만] StockStatus hard 필터 = 거래정지/관리종목/투자위험·경고/정리매매 차단(KIS `inquire-price` 1콜 안의 `temp_stop_yn`·`mang_issu_cls_code`) — flow_V2/observe/README.md:61 · flow_V2/entry/plan.md:243 (trade/observe/gates/stock_status.py:124-140)
- [구현됨] cheap scout 1차 게이트 = RVOL ≥ 1.5 **및** scout score ≥ 40 (`DEFAULT_SCOUT_RVOL_MIN=1.5`·`DEFAULT_SCOUT_SCORE_MIN=40.0`) — trade/observe/gates/cheap_scout_runner.py:11-12
- [구현됨] scout rescue 분기 = 피벗근접 ≥ 70 **및** RVOL ≥ 1.0 (`DEFAULT_SCOUT_RESCUE_LEVEL_MIN=70.0`·`DEFAULT_SCOUT_RESCUE_RVOL_MIN=1.0`) — trade/observe/gates/cheap_scout_runner.py:18-19
- [설계만] scout 임계는 "Quant Researcher review pending" 미검증 prior — flow_V2/observe/README.md:60
- [설계만] 유니버스 실측 규모(2026-08-04): 2,608(펀넬 356→177→87) / 2026-08-16 실화면: 2,590→390→163→후보 116 / 2026-09-04 KR INTRADAY 219후보 — flow_V2/PLAN.md:743 · :1412 · :2550
- [설계만] US 유니버스 = `data/state/us_universe_master.json`(NASDAQ 심볼 디렉터리 파생·ETF/Test 제외) **6,175종목**(구 6,970 은 필터 v3 이전 수치) — flow_V2/PLAN.md:1036-1037 · us_flow/plan.md:281
- [설계만] US 스캔 유동성 하드컷 = 20일 평균 `US_SCAN_MIN_ADV_USD`(기본 1e7 USD), 스크린 표시축은 60세션 `close×volume` 중앙값 `median_dollar_volume_usd`(<$10M = `thin_liquidity` 태그만) — us_flow/plan.md:201-205 · :362

---

## 2. 스캔 전략·검색식·후보 등급·family_scores·2단 라벨

### 2-1. 검색식(SCREENER) 15종 — trade/strategy/ranking/screeners.py
- [설계만] 전 15종은 **측정축(family={} · trade-inert)** — 랭킹/진입 직접 가중 0, forward edge 측정 후 승격 — flow_V2/strategy/README.md:39-40
- [설계만] **SWING_QUALITY** 우량주 눌림 재진입 = 정배열 ∧ 지지 confluence ∧ 거래량 dry-up 풀백 ∧ 펀더 우량 ∧ 반전 확정 ∧ RS 리더 → SUPPORT_WAIT — flow_V2/strategy/README.md:44
- [설계만] **SEPA_STAGE2** = Trend Template 7기준 PASS ∧ RS 리더(RS≥80) → BREAKOUT_WAIT — flow_V2/strategy/README.md:45
- [설계만] **MEGA_MULTIDAY** = Template PASS ∧ (VCP∨52주신고가) ∧ (거래량 dry-up∨대금급증) ∧ RS리더 ∧ 천장 비혼잡 ∧ 상방 여유 → BREAKOUT_WAIT — flow_V2/strategy/README.md:46
- [설계만] **MEGA_MULTIDAY_NEAR**(상방게이트 NEAR 포함)·**MEGA_MULTIDAY_TEMPLATE_NEAR**(추세게이트 NEAR 포함) 2변종 — flow_V2/strategy/README.md:47-48
- [설계만] **PULLBACK_MOMENTUM_LEADER** = 급등-되돌림 tier(MPL_T1/T2/T3) ∧ 대장주 → SUPPORT_WAIT — flow_V2/strategy/README.md:49
- [설계만] **THEME_LEADER** = 테마 멤버 ∧ 테마 리더(클러스터 내 거래대금 rank≤2 ∨ RS리더) ∧ 거래대금 floor ∧ NOT 상한가임박 → BREAKOUT_WAIT — flow_V2/strategy/README.md:50
- [설계만] **DAY_SCALP_VOLATILITY** = rvol≥2 ∧ 거래대금≥floor ∧ ATR14/종가≥3% ∧ CLOSE_STRONG → IMMEDIATE — flow_V2/strategy/README.md:51
- [설계만] **LIMIT_UP_IMMINENT** = 대금급증 ∧ 강마감 ∧ 천장 비혼잡 ∧ 상한가 근접(NEAR∨MID) ∧ 시총≤상한 → BREAKOUT_WAIT — flow_V2/strategy/README.md:52
- [설계만] **CLOSE_BET_WHIPLASH** 종가배팅 = 시가<전일저 ∧ 종가>(고+저)/2 ∧ 양봉 ∧ 거래대금≥floor → IMMEDIATE — flow_V2/strategy/README.md:53
- [설계만] **SUPPLY_LEADER**(배치2) = 외인/기관 연속 순매수 streak ∧ (RS리더 ∨ 수급 가속) → SUPPORT_WAIT — flow_V2/strategy/README.md:54
- [설계만] **SHORT_SQUEEZE_SETUP**(배치2) = 숏커버 후보(공매도/대차 감소) ∧ (강마감 ∨ 대금급증) → BREAKOUT_WAIT — flow_V2/strategy/README.md:55
- [설계만] **EARNINGS_SURPRISE_DRIFT**(배치2) PEAD = SUE 프리미엄 ∧ (정배열 ∨ RS리더) → SUPPORT_WAIT — flow_V2/strategy/README.md:56
- [설계만] **52W_HIGH_LEADER**(배치2) = 52주 신고가 돌파 ∧ RS리더 ∧ 천장 비혼잡 → BREAKOUT_WAIT — flow_V2/strategy/README.md:57
- [설계만] **SECTOR_ROTATION_LEADER**(배치2) = 섹터 주도(SECTOR_LEADING) ∧ 종목 RS리더 → BREAKOUT_WAIT — flow_V2/strategy/README.md:58
- [설계만] 신뢰도 출처: SEPA/MEGA=Minervini · MPL=donsan 블로그 3-tier · THEME/DAY_SCALP/LIMIT_UP=alpha_loop Grok 실무컷 prior · CLOSE_BET=systrader79 블로그+JFE 2019 overnight · 배치2 5종=기존 태그 AND 조합 — flow_V2/strategy/README.md:60-63
- [설계만] **실측 발화 0 = "꿀종목" 검색식 5종**(SWING_QUALITY·MEGA_MULTIDAY×3·52W_HIGH_LEADER): 근본 = 전부 `RS_LEADER` 필수인데 RS/팩터 provider self-sourcing 파싱 실패로 11일 중 9일 RS 맵 공백 — flow_V2/PLAN.md:2582-2585 (krx_rs_provider.py:32-36 · candidate_ranker.py:413)
- [설계만] 2026-09-04 INTRADAY 219 후보에서 검색식 3종(SUPPLY_LEADER·SHORT_SQUEEZE·EARNINGS_DRIFT) 전량 단일 게이트 사망 — flow_V2/PLAN.md:2550
- [설계만] `SCREENER_MEGA_MULTIDAY` 14일 0발화 임계 실측 필요 등재 — flow_V2/PLAN.md:2575

### 2-2. 탐지 엔진 58종 — trade/strategy/engine_registry.py
- [설계만] 역할 구성 = INFRA 1 · COHORT_AXIS 4 · CONTEXT 29 · ENTRY_SETUP 24 = 58. 실행 cadence = ALWAYS 3 · DAILY 42 · ENRICH 12 — flow_V2/strategy/README.md:71-72
- [불일치] 같은 README 부록은 엔진 수를 **57**로 적는다(본문 58) — flow_V2/strategy/README.md:683 vs :68
- [설계만] ENTRY_SETUP → playbook 부여: vcp/cup_handle/rectangle/ascending_triangle/bull_flag/falling_wedge/symmetrical_triangle/bull_pennant/double_bottom/inverse_H&S/triple_bottom/rounding_bottom/island_bottom/momentum_breakout/bb_squeeze/ttm_squeeze → SWING_BREAKOUT · volume_money_surge → SWING_TREND_FOLLOW · oversold_reversal/volume_dryup/pullback_52w/momentum_pullback → SWING_PULLBACK_BUY · gapdown_reclaim → EVENT_GAP_FILL · intraday_signals → INTRADAY_ORB·VWAP_RECLAIM·MOMENTUM_CHASE·PULLBACK_RETEST — flow_V2/strategy/README.md:110-122
- [설계만] CONTEXT vote-only(진입권한 없음) 29종: close_strength·overhead_supply·limit_up·descending_triangle·double_top·head_shoulders_top·price_channel·gap_up_continuation·pocket_pivot·tail_reversion·connors_rsi·crr·anchored_vwap·mtf_confluence + 레벨맵 4(weekly_levels·ma_levels·fibonacci·trendline) + ENRICH 9 — flow_V2/strategy/README.md:84-136
- [설계만] ENRICH provider-gated 9종: supply_short·news_velocity·order_book_imbalance·broker_flow/foreign_member·sector_rs/rs_rating·factor_momentum·fundamentals·dart_disclosure·credit_balance — flow_V2/strategy/README.md:126-135
- [설계만] orphan(참조 0) 엔진 = 0. drift-guard(`test_engine_registry.py:53`)가 등록-무함수 차단 — flow_V2/strategy/plan.md:31-32
- [설계만] 6주 표본 실발화 편중: `allowed_playbooks` 1,642후보 중 SWING_BREAKOUT 75%+ 단일 지배, SWING_TREND_FOLLOW 197·SWING_PULLBACK_BUY 64·WYCKOFF_SPRING 47 — flow_V2/strategy/plan.md:36-37
- [설계만] 희소 발화 3종(EVENT_CONTINUATION·VALUE_PULLBACK_BUY·INTRADAY_PULLBACK_RETEST) 6주 0회, INTRADAY_ORB 는 같은 슬롯에서 48회 — flow_V2/strategy/plan.md:66-68

### 2-3. family_scores / 후보 등급
- [설계만] `family_scores` 8축(liquidity/volume/trend/level/event/regime/risk/playbook)은 **랭킹 전면 제외**(emit·calibration 전용) — 1,642/1,642 전부 0 — flow_V2/strategy/plan.md:38-39 (candidate_ranker.py:5-8) · flow_V2/PLAN.md:2446
- [설계만] 랭킹 주입구 = `raw_factors` percentile 단일 — flow_V2/PLAN.md:748
- [설계만] 후보 등급 A/B/C = 결정론 `candidate_grade` 커널(`trade/shared/quant/candidate_grade.py` 로 승격) — screener hit 수·candidate_types 수·support_zone_count·섹터 RS 축. 실측 2026-09-04 KR INTRADAY 219 = A13/B54/C152 — flow_V2/PLAN.md:2530 · :2550 · :2569
- [설계만] US `candidate_grade` = screener/support 축 부재 → `axes_missing` = A 도달 구조적 불가(2026-09-04 = B 1/C 23) — flow_V2/PLAN.md:2531
- [설계만] "3축 이상 = A" 시 후보 173 중 13건(7.5%); A 그룹의 역행 잔차 ≥75분위 비율 58% vs 나머지 32% — flow_V2/PLAN.md:2589-2590

### 2-4. 2단 라벨 · 매트릭스
- [설계만] 1차 라벨 = 스캔 전략(왜 뽑혔나) · 2차 라벨 = 진입 전략(어떻게 들어가나). 둘 다 표시 계약 — flow_V2/strategy/README.md:28-30
- [설계만] 진입 대기 라벨 7종: SUPPORT_WAIT · TRENDLINE_WAIT · BREAKOUT_WAIT · RETEST_WAIT · VWAP_RECLAIM_WAIT · REVERSAL_CONFIRM_WAIT · IMMEDIATE — flow_V2/strategy/README.md:168-176 (trade/strategy/labels.py)
- [설계만] 스캔→진입 매트릭스 SSOT = `trade/strategy/matrix.py` `SCAN_ENTRY_MATRIX`, 32행(11 playbook identity + 15 SCREENER provenance + 6 candidate_type fallback) — flow_V2/strategy/plan.md:33 · flow_V2/strategy/README.md:178-187
- [설계만] 정합 게이트(C1a) = 라벨 아키타입 ≡ playbook 아키타입일 때만 시나리오-우선 해석, 불일치는 폴백 — flow_V2/strategy/README.md:189-190
- [설계만] C1b intent 게이트 = conviction 등급이 intent 를 **강등만**(A 무변경·B IMMEDIATE→QUEUE·C 사이징 0.5×+IMMEDIATE 금지) — flow_V2/strategy/README.md:191
- [설계만] SCREENER 15종은 grant=() 이라 **단독 큐 적재 불가**(TRADE-INERT), candidate_type fallback 6종도 동일 — flow_V2/FLOW_MAP.md:142-176
- [설계만] W2-3(2026-09) 지평 1축 재키잉: 시나리오 style 이 후보 union style 복사 → 부착 셋업의 `resolve_horizon`(=`StrategySpec.eod_flatten`) 파생으로 교체. 9/4 큐 479건 전량 SWING → 107건(22.3%) DAY 로 정정, TTL 합 57,480h→47,208h — flow_V2/PLAN.md:1921-1925

---

## 3. 시나리오 — 매처·셋업·무효화·큐·rescue

- [설계만] 시나리오 생산 체인: engine DETECTED → ranker grant 재구성 → SCREENER cohort 태그 → derive_scan_strategy → resolve_entry_strategy → classify_thesis → `build_trade_plan` → scenario_entry/stop/target/rr/gap_reason + invalidation + do_not_chase_above → candidate_writer → `scenarios_from_candidates` → `scenario_queue.enqueue` — flow_V2/FLOW_MAP.md:68-81
- [설계만] 큐 적재 hard gate 4종 skip 사유: `no_primary_playbook`·`unregistered_playbook`·`no_entry_or_stop_coords`·`degenerate_geometry`. target 부재는 허용(trail_mode) — flow_V2/FLOW_MAP.md:85-92 · flow_V2/entry/README.md:135
- [설계만] TTL = DAY 24h / SWING 120h (enqueue style 기준) — flow_V2/FLOW_MAP.md:80
- [설계만] 좌표 SSOT 3파일 = `trade/strategy/scenario_template.py`·`trade_plan.py`·`strategy_spec.py` — flow_V2/PLAN.md:1870-1871
- [설계만] W2 감사 구조 결함(2026-09): 좌표 6축이 4키(playbook/scan_strategy/thesis/strategy_id)에 분산 → 단타 목표+스윙 관리 공존 · 479 시나리오 전부 style=SWING · 스캔 라벨↔playbook 불일치 상시 · 무효화 어휘 2개(rvol_collapse 232·trigger_break 230)가 발화 전량 · leg2 86% 부재 · stop 재유도 퇴화 36% — flow_V2/PLAN.md:1871-1874
- [설계만] **stop 은 floor==entry 라 ATR 배수 1개가 구조를 완전 대체**(target·사다리는 25소스 confluence 소비) — flow_V2/PLAN.md:1874
- [설계만] W2-4 무효화 재키잉: 어휘 소유권을 thesis → **셋업**으로 이관(`StrategySpec.invalidation` 11행 분기표), 신규 토큰 `structure_break_intraday` 기준선 = 셋업 구조 레벨(ORB=orb_low·눌림=support_zone_lo·돌파=base_low) — flow_V2/PLAN.md:1926-1929
- [설계만] W2-4 가 고친 오배선 3건: VWAP 리클레임이 VWAP 미참조 · 눌림이 자기 존 하단 아닌 flat support 참조 · 갭필(PULLBACK)이 trigger_ref=entry1 로 "진입가 아래=정상 대기"를 무효화로 오독 — flow_V2/PLAN.md:1929-1931
- [설계만] W2-5 돌파 base_low: `stop_structure="base_low"`(S04/S05/S08) + 멀티TF 최근접 지지존 하단 + ATR 하한 widen-only. 계획 스톱 거리(ATR) p10 0.40→1.00·p50 1.00→1.25·p90 1.02→1.80 — flow_V2/PLAN.md:1932-1936
- [설계만] W2-8: 무효화 기준선 경로 분열(후보 경로가 union `allowed_playbooks` 에서 primary 재유도) 152/427(35.6%)→0. 잔여 = 토큰 축 primary 소유 83/427 → C-E 로 0 종결 — flow_V2/PLAN.md:2180-2184 · :2149
- [설계만] W2-6 좌표 안정: pre-entry 재작성이 호가 정렬 없이 각인 → 시나리오 stop 이 격자 밖(전이 원장 1,168행 중 450행·479 시나리오 중 218건 45.5%) → `round_to_kr_tick(down)` 정렬로 450→0 — flow_V2/PLAN.md:1942-1946
- [설계만] `ScenarioRecord.plan_fingerprint`/`current_plan_fingerprint`/`plan_coords_drifted` 좌표 지문 신설 — flow_V2/PLAN.md:1950-1952
- [설계만] 큐 = `data/state/scenario_queue.json` crash-only 영속(atomic+file lock). `record_fire` 는 TRIGGERED/ENTERED_LEG1 일 때만 허용(zone 도달 전 발주 금지·R4) — flow_V2/entry/README.md:134
- [설계만] 상태 전이: `_PRE_POSITION` → SUBMITTED_LEG1/LEG2 → ENTERED. `records_fireable()` = `_PRE_POSITION | _SUBMITTED` — flow_V2/PLAN.md:3042-3045 · :3085-3087
- [설계만] 밴드 상태기계 = `band_advance.decide_band_advance`(IN_BAND/FORCE/ABORT). FORCE 는 IN_BAND 한정(WATCH 위-gap 추격 금지) — flow_V2/entry/plan.md:136-139
- [설계만] S10-a 실측: `loose_fill` 250건 전건이 트리거 아래(중앙 3.36%) → `EntryZone` SSOT(상방 = 트리거~트리거·(1+chase_cap)) 도입 — flow_V2/PLAN.md:2404-2406
- [설계만] S3 판정 SSOT = `band_advance.evaluate_setup_phase_guard`(archetype × pre-touch/post-touch 분기표) 하나. 상방 트리거 셋업 pre-touch 에서 `trigger_level_break_*` 제외 + `mark<=stop` ABORT 비적용 — flow_V2/PLAN.md:2261-2266
- [설계만] S3 A/B 리플레이(KR_PREMARKET_2026-09-03 173후보→154시나리오): before 103 ABORT(66.9%) → after **0 ABORT**(WATCH 77·IN_BAND 71·APPROACH 6) — flow_V2/PLAN.md:2280-2284
- [설계만] `ScenarioRecord.first_touch_at` 신설(영속·write-once), 쿨다운 앵커 `cooldown_anchors` 영속(band/retest/pre-entry/EXPIRED 4경로 통일) — flow_V2/PLAN.md:2266-2269
- [설계만] 쿨다운 키 = `symbol|playbook`. `_fresh_evidence_bypasses_cooldown` 시각 규칙이 같은 좌표 재적재를 허용(9/4 000430 4회 재등재) — flow_V2/PLAN.md:2407-2409
- [설계만] rescue = 장중 재산출 경로(`intraday_rescue`). 2026-09-08 실사고: rescue 가 match-set REJECTED 셋업을 재적재 → observe 루프 crash-loop → rescue 적격에서 REJECTED 셋업 제외(`_match_set_rejects`) + `UnsupportedScenarioSetup` 후보단위 skip — flow_V2/PLAN.md:2154
- [설계만] 시나리오 완전성 표(2026-07-14 실측): playbook 11행 전부 **PARTIAL**(scenario_stop 이 spec stop_source 아닌 ATR-floor) · EVENT_GAP_FILL 은 `premarket_low` 미생산으로 PARTIAL/BROKEN — flow_V2/FLOW_MAP.md:126-138
- [설계만] 갭 G4(SCREENER 단독 진입 불가·설계)·G6(premarket_low 활성 게이트)·G7(스캔 scenario_stop ≠ 라이브 sizer 구조 스탑 = 표시 잔여)·G9(사다리 invalidation 가격 미스탬프 ABSENT)·G10(generic 시나리오 display only) — flow_V2/FLOW_MAP.md:185-191

---

## 4. 진입 — 게이트 전량·하드블록·소프트·사다리·1R·참여율·계획 사이징

### 4-1. 파이프라인
- [설계만] 상태 흐름 = CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED → ARMED → WATCH_TRIGGER/QUEUE_PULLBACK → TRIGGERED → RISK_CHECK → ENTER_NOW/ENTER_LIMIT_PULLBACK → ORDER — flow_V2/entry/README.md:51-52
- [설계만] EntryDecision 우선순위표: ①hard_block→BLOCK ②미활성→REJECT ③WATCH→WATCH_TRIGGER ④QUEUE→QUEUE_PULLBACK ⑤qty<1→REJECT ⑥PULLBACK_LIMIT→ENTER_LIMIT_PULLBACK ⑦IMMEDIATE→ENTER_NOW — flow_V2/entry/README.md:119
- [폐기됨] 구 ENTER_NOW/ENTER_SMALL 동적 임계·rr 반감은 폐기(ENTER_SMALL 은 스키마 하위호환만) — flow_V2/entry/README.md:119
- [설계만] watcher 3 아키타입 = BREAKOUT(chase band 3.0%)·RECLAIM(chase cap 1.5%)·PULLBACK(resting limit, band 1.0%) — flow_V2/entry/README.md:88 · flow_V2/entry/plan.md:66-68
- [설계만] lunch-suppress = 11:30~13:00 breakout 강등 — flow_V2/entry/README.md:88
- [설계만] loose entry(널널한 1차) = grade∈{A,B} ∧ ¬과열 ∧ 근접밴드 내 → LOOSE_IMMEDIATE, 트랜치 1/3. on/off 플래그 제거(기본 경로) — flow_V2/entry/README.md:121 · flow_V2/PLAN.md:2672-2678
- [설계만] SH-3.0e 통일 원리: archetype 은 정책이 아니라 기하 3요소(anchor·approach_side·band_pct) 공급. loose 판정 = 대기 계열 ∧ 논지 유효 ∧ 근접 ∧ 등급 ∧ 비과열 단일식 — flow_V2/entry/plan.md:59-79

### 4-2. 안전 불변식 게이트 A계열 20건(전환 제외 — entry/plan.md §SH-3.6)
- [구현됨] A1 `KILL_SWITCH_ON` / A2 `DATA_STALE_OR_CORRUPT` / A3 `INVALID_PROPOSAL` / A4 `MISSING_STOP_LOSS` / A5 `DUPLICATE_POSITION` — trade/risk/models.py:14-18 (표 = flow_V2/entry/plan.md:228-232)
- [구현됨] A6 `MAX_POSITIONS_REACHED`(models.py:24) · A7 `GROSS_EXPOSURE_EXCEEDED`(:25) · A8 `DAILY_LOSS_LIMIT_REACHED`(:26) · A9 `CUMULATIVE_DRAWDOWN_LIMIT_REACHED`(:27) · A10 `EQUITY_SOURCE_STALE`(:31) · A11 `DISCLOSURE_RISK`(:37) · A12 `LIQUIDATION_BUFFER_BAD`(:39) · A13 `PORTFOLIO_HEAT`(:44) — flow_V2/entry/plan.md:233-240
- [설계만] A14 TradingArm(신선 arm 부재 = DISARMED fail-closed) — trade/risk/trading_arm.py:48
- [설계만] A15 KR 연속매매 세션 창 09:00–15:20 KST 밖 차단 — trade/shared/utils/time_utils.py:59 · 소비 observe_loop.py:1127
- [설계만] A16 종목상태 차단(관리·투자위험·경고·거래정지·정리매매) — trade/observe/gates/stock_status.py:124-140
- [설계만] A17 데이터품질 dirty 제외(corrupt∪stale 심볼 scout 제외) — trade/observe/orchestration/scan_orchestrator.py:418
- [설계만] A18 US `kill_switch_active` · A19 `EVENT_GATE_UNREADABLE` · A20 `US_PLAN_GATE_ENV_INVALID` — us_trade/infra/us_shadow_runner.py:731,736,738

### 4-3. 전환 판정 대상 B계열 29건(품질·방향 = 스케일러 후보)
- [구현됨] B1 `SPREAD_TOO_WIDE`(tier별 25/30/40/50 bps) · B2 `LIQUIDITY_TOO_LOW` · B3 `RR_BELOW_ABSOLUTE_MIN`(절대 floor 1.5) · B4 `RR_TOO_LOW`(sleeve 최소 DAY 2.0/SWING 3.0) · B5 `STOP_TOO_WIDE`(DAY 3%/SWING 8%) — trade/risk/models.py:32,33,38,53,48 · 값 확인 risk_engine.py:52,68-69,75-76
- [설계만] B6 `not_sizable: allocator_budget_exhausted` — order_loop.py:4373 · shadow_lifecycle.py:2012
- [설계만] B7~B14 activation 8조건 = spread_ok · rvol_confirm(3밴드) · vwap_control(VWAP 위 + tier 과열 22~30%) · orb_hold(price ≥ OR high, tol 0.0) · level_respect(support tol 1.0%/breakout buffer 0.1%) · catalyst_confirm(age ≤ 23,400s) · pre_range_hold(PMH tol 0.3% + drift cap 3%) · sector_alignment(섹터점수 ≥7.0) — flow_V2/entry/plan.md:269-276 (activation_policy.py:48-58 · conditions.py:74-115 · defaults.py:42 · candidate_schema.py:96)
- [설계만] B14 `sector_alignment` 은 현 baseline 금지·producer 부재 = 사실상 dead — flow_V2/entry/plan.md:276 (activation_policy.py:25)
- [설계만] B15 X-1 `HOLD_RVOL`(돌파계열 발화 틱 RVOL < 2.0) · B16 X-1 `HOLD_TURNOVER`(장중 누적 거래대금 < 재교정 하한) · B17 X-3 `HOLD_VI_ACTIVE` · B18 X-3 `HOLD_VI_RESUME`(재개 후 60s) — trade/entry/watch/entry_confirm.py:82-85,111,120,122
- [설계만] B19 retest bypass RVOL < 3.0 강등 · B20 retest bypass 거래대금 < 적용 하한 2.0배 강등 — trade/entry/watch/entry_confirm.py:131-132,91
- [설계만] B25 시나리오 재적재 cooldown — trade/entry/scenario_intake.py:811
- [설계만] B26 US `us_macro_event_soon`(`US_EVENT_SOON_SIZE_MULT`==0 일 때만 차단) — us_trade/infra/us_shadow_runner.py:733
- [설계만] B27~B29 US FILL_GATE 3종: `rung_not_below_average` · `realized_cost_r` · `stop_atr_floor` — us_trade/manage/us_shadow_book.py:212-214
- [설계만] deny 원장 실측(2026-09-03~09-10 · 10파일 104행): entry_gate 90(rr_too_low 61=67.8% · not_sizable 29=32.2%) · rescue_stop 10(bar_integrity_degraded) · FILL_GATE 2 · TOUCH_FILL 2 — flow_V2/entry/plan.md:211-217
- [설계만] 유지율 r 은 전 게이트 **미측정**(deny 원장에 분모 없음). 계측 배선 = `gate_funnel.v1`(`trade/learn/gate_funnel.py`) 2026-09-13 완료, 값은 표본 축적 후 — flow_V2/entry/plan.md:218-222,254-259
- [설계만] 전환 1순위 = B4 `RR_TOO_LOW`(거절의 67.8% 단독 점유) · 2순위 = RVOL·거래대금 삼중 게이트(B8·B15/B16·B2) 곱수 통합 — flow_V2/entry/plan.md:333-335

### 4-4. 사이징·사다리
- [구현됨] 1R 예산 = `risk_per_trade_pct` 기본 **0.5%**, grade 배수(A 1.5/B 1.0/C 0.5) → A 0.75%/B 0.5%/C 0.25% — trade/shared/quant/risk_sizer.py:128 (주석 :124-127)
- [구현됨] 단일 포지션 notional 캡 `max_position_pct = 20.0%` — trade/shared/quant/risk_sizer.py:129
- [구현됨] 초기 stop 배치 3택 = structure(구조 하단 − `structure_buffer_atr`, floor `stop_min_atr`) / support-zone(zone 하단 − `zone_stop_buffer_atr=0.5`, lowering-only) / tier-ATR(`atr_mult_by_tier`, unknown = `atr_mult_fallback=2.0`) — trade/shared/quant/risk_sizer.py:130-145
- [설계만] qty = floor(equity·risk% · grade_mult / per_share_risk) — 넓은 stop → 작은 qty(예산 불변) — flow_V2/risk/README.md:63
- [설계만] 사다리 `MAX_TRANCHES=3`, 가격 DESCEND ∧ 수량 NON-INCREASING(q1≥q2≥q3) `__post_init__` 불변식, 총 리스크 1R 사전 고정(전 트랜치 단일 plan-level stop) — flow_V2/entry/README.md:140 (trade/shared/quant/tranche_plan.py:287)
- [설계만] `limit_reaper` = resting LIMIT BUY reap(STALE_TIMEOUT·PLAN_INVALIDATED). 브로커 cancel API 무호출 — flow_V2/entry/README.md:141
- [설계만] 계획 사이징(SH-4.3-plan-sizing): 구 미배선(`plan_qty_leg1/leg2`·`plan_risk_krw` 라이브 46/46 전부 None) → **배선 완료 확인**(`trade/infra/scan_orchestration.py:1328` 이 `plan_sizing.risk_budget_krw` 전달) — flow_V2/PLAN.md:2728 · :2145(대조 종결)
- [구현됨] Allocator = 총-R 예산(equity·budget_pct 6%) × drawdown throttle(Bridgewater) → qty **축소만**(증액 0) — flow_V2/risk/README.md:90 (portfolio_allocator.py:77) · budget_pct = risk_engine portfolio_heat_limit_pct 재사용
- [설계만] `compute_liquidity_cap`(ADV 참여율 sqrt-law)은 구 v1 미적용 → 2026-09-06 L1 에서 1% ADV 로 프로덕션 배선 — flow_V2/risk/README.md:90 · flow_V2/PLAN.md:2146

---

## 5. 포지션 관리

- [설계만] 분기 우선순위 1~7(고정): ①EXITED→HOLD ②¬data_ok→HOLD ③price≤current_stop→FULL_EXIT ③.4 giveback→FULL_EXIT ③.45 risk_cut(기본 OFF)→PARTIAL_EXIT ③.5 pre-TP1 breakeven arm→TRAIL ④TP1→PARTIAL+스톱 BE ⑤TP2→PARTIAL+트레일 개시 ⑥RUNNER 트레일 ⑥.5 신고가 피라미딩 ⑦time_stop — flow_V2/manage/README.md:22-34
- [구현됨] TP 사다리 기본값: `tp1_r=1.0`·`tp1_fraction=0.4`·`tp2_r=2.0`·`tp2_fraction=0.5`·`trail_r=1.0` — trade/manage/models.py:75-79
- [구현됨] `chandelier_mult = 3.0`, 트레일 = `max(fixed-R, high_water − chandelier_mult×atr_at_entry)` 후 raise-only — trade/manage/models.py:86 · flow_V2/manage/README.md:61
- [구현됨] giveback 이익보호: `giveback_arm_r=1.0`·`giveback_frac=0.4` — trade/manage/models.py:99-100
- [구현됨] time-stop: `time_stop_stall_bars=5`·`time_stop_min_mfe_r=0.5`(MFE 게이트가 winner 보호), 최하위 우선순위 — trade/manage/models.py:105-106 · flow_V2/manage/README.md:63
- [구현됨] 피라미딩(불타기): `pyramid_max_adds=3`·`pyramid_size_ratio=0.5`(직전 leg × 0.5 = 축소)·`pyramid_arm_r=1.0`·`pyramid_conviction_gated=True`·`pyramid_conviction_add_thr=1.2` — trade/manage/models.py:117-129
- [구현됨] 기타 prior: `reverse_signal_min_mfe_r=0.5`·`promote_min_mfe_r=1.0`·`rescenario_min_mfe_r=0.5`·`strategy_remap_min_mfe_r=0.5` — trade/manage/models.py:179-194
- [설계만] pre-TP1 breakeven arm `arm_r` = 0.75→**0.35** 로 하향(M-U9 prior-first), 불변식 `arm_r < tp1_r` — trade/manage/models.py:91
- [설계만] raise-only 불변식의 유일한 집 = `raise_only(cur,cand)=max(cur,cand)` — trade/manage/stop_manager.py:21 · Position `__post_init__` current_stop<initial_stop = PositionError(models.py:305)
- [설계만] 피라미드 후 스톱 = `new_avg − 총1R/new_qty`(총손실 ≤ 최초 1R 유지) — trade/manage/stop_manager.py:126
- [설계만] book-level sweep 4종(position_manager 분기 밖): 선제손절(anticipatory_exit — 지속 이탈 confirm_polls ∧ rvol≥min 2게이트 AND) · 종가확정 이탈(close_confirm_break, 15:20~) · 악재공시 즉시청산(news_invalidation — DART 감사거절·횡령·상폐·부도·거래정지·감자·유증) · 단타 EOD 하드컷(eod_flatten 15:19) — flow_V2/manage/README.md:38,76-79
- [설계만] 관리 원칙 7조(architecture.md): ①SL 확대 절대 금지 ②SL 올리기만 ③SL 넓어지면 수량 축소 ④물타기 = 계획된 사다리만·anti-martingale ⑤불타기 허용 ⑥손절 = 차트 구조 사전계획 + 보유 중 동적 수정 ⑦손실 단타→스윙 전환 금지·수익 잔량만 EXTEND/PROMOTE — flow_V2/manage/README.md:98-106
- [설계만] 승격(단타→스윙) = MFE·ADD lean·bars 게이트, `promote_min_bars_held=0`(당일 승격 가능), 동족 스윙 strategy 주입·EOD flatten 면제 — flow_V2/SYSTEM_CHECKLIST.md:118-126
- [설계만] `pyramid_add_unwired` = 명시적으로 닫힌 경로로 유지(활성화 전 별도 계약 검증) — flow_V2/manage/README.md:119 · flow_V2/PLAN.md:2727
- [설계만] W2-1 실현손실 직결 결함(KR 2/2): `structure_trail_lo` 소스가 사다리 마지막 leg 가격이라 진입 +87/+98초에 stop 을 −0.84%/−2.51% 로 이동 → 확정 분봉 스윙 저 SSOT + MFE≥0.5R arm(`STRUCTURE_LO_RAISE_ARM_R`) — flow_V2/PLAN.md:1875-1876 · :1912-1914
- [설계만] SH-10 장외 관리 차단: `is_kr_manage_session`(거래일 09:00–15:40 KST) + shadow 2겹 게이트 + live 봉 집계 게이트. 실사고 = 자정 `TIME_STOP` 합성 청산(2026-08-03·2026-07-28) — flow_V2/PLAN.md:3409-3423

---

## 6. 리스크 — daily loss·kill·pause·circuit·exposure

- [구현됨] `daily_loss_limit_pct = 2.0` — trade/risk/risk_engine.py:46
- [구현됨] `cumulative_drawdown_limit_pct = 8.0`(= daily 2%의 4배) — trade/risk/risk_engine.py:51
- [구현됨] `min_rr_ratio = 1.5`(절대 floor) · `min_rr_day = 2.0` · `min_rr_swing = 3.0` — trade/risk/risk_engine.py:52,75-76
- [구현됨] `max_gross_exposure_pct = 100.0` · `portfolio_heat_limit_pct = 6.0`(= equity 6R) · `max_positions = None`(기본 무제한) — trade/risk/risk_engine.py:58,63,83
- [구현됨] `max_stop_pct_day = 0.03` · `max_stop_pct_swing = 0.08` — trade/risk/risk_engine.py:68-69
- [설계만] hard block **17종** 순차 검증(첫 매치 즉시 차단), soft penalty 7종은 risk_score 누적만 — flow_V2/risk/README.md:62,98
- [불일치] entry/plan.md §SH-3.6 은 `HardBlockCode` 를 **18개**로 세고(A13+B5), risk/README.md 는 **17종**으로 적는다 — flow_V2/entry/plan.md:296-297,320 vs flow_V2/risk/README.md:62
- [설계만] kill_switch = fail-**SAFE**(파일 부재=inactive · 판독불가/non-dict/non-bool=**ACTIVE**), 매 틱 재읽기, 해제=수동만, **청산·보호 SELL 은 절대 kill 게이트 안 됨** — flow_V2/risk/README.md:64 (kill_switch.py:22,57-97,123-130)
- [설계만] trading_arm = fail-CLOSED(부재/만료/손상=DISARMED), `MAX_ARM_MINUTES=720`(12h) clamp, entry-only — flow_V2/risk/README.md:65 (trading_arm.py:48,14-17)
- [설계만] entry_pause(운영자 진입 스위치) = 데스크 토글 소유(`POST /api/control/bot` ON=런처 start 위임 후 진입 개방 / OFF=진입 잠금 후 stop 위임) — flow_V2/PLAN.md:1322-1326
- [설계만] budget(Allocator resize) ↔ heat(RiskEngine backstop) 층 분리, **6% 단일 소스**(이중화 0) — flow_V2/risk/README.md:44-47,118
- [설계만] shadow 표본 수집기 계약: 부류 A(자본보존 시간차단기 = daily_loss·cumulative_drawdown) 완화+would-halt 마킹(`capital_halt_mode=record` 기본) / 부류 B(구조제약 = portfolio_heat·max_positions) shadow 에서도 enforce 유지 — flow_V2/risk/plan.md:37-50
- [설계만] kill_switch auto-trip = live 전용(order_loop). shadow 는 operator/live 트립만 반영 — flow_V2/risk/plan.md:52-53
- [설계만] 거버너 sell-down = **영구 기각**(owner) — 거버너는 매수 스로틀 전용 확정 — flow_V2/strategy/plan.md:197-199
- [설계만] 노출 거버너 = 자본곡선 합산 HWM Grossman-Zhou + KOSPI 전월말 종가 vs 200일 SMA(월말 판정·Faber) — flow_V2/PLAN.md:723-725 · flow_V2/strategy/plan.md:151-154
- [설계만] US shadow 자본 노브: `US_SHADOW_EQUITY_USD`=100,000 · `US_SHADOW_RISK_PCT`=0.5 · `US_SHADOW_MAX_POSITION_PCT`=20.0 · `US_SHADOW_MAX_SCENARIOS`=10 · `US_SHADOW_MAX_COST_R`=0.35 · `US_SHADOW_MIN_STOP_ATR`=0.5 · `US_SHADOW_MAX_PER_SECTOR`=2 · `US_SHADOW_BAND_WAIT_MAX_TICKS`=6 · `US_SHADOW_BAND_WAIT_GAP_ATR`=0.3 · `US_SHADOW_POLL_SEC`=10.0 — us_trade/infra/us_shadow_runner.py:8-17
- [구현됨] `US_SHADOW_MAX_OPEN_RISK_PCT` 기본 2.0% — us_trade/infra/us_shadow_runner.py:899,934
- [설계만] US 실제 동시계획 천장 = `max_position_pct` 20% × `US_SHADOW_MAX_OPEN_RISK_PCT` 2% 조합(4~5개) — `US_SHADOW_MAX_SCENARIOS=10` 은 미바인딩 — flow_V2/PLAN.md:1863-1864
- [설계만] `US_EVENT_SOON_SIZE_MULT` 기본 0.5([0,1] 클램프·0 = 구 전면 보류와 동치) — flow_V2/PLAN.md:1803-1806

---

## 7. 포트폴리오·자본 (KP 트랙)

- [설계만] KP 운용 루프 v1 §① 자본배분: core ≥ 총자산 50% 하드 불변식 · satellite(단타) = TE 예산 ÷ 단독 TE(4~7% 착지) · Euler 변동성 기여도 캡 25~30% · 현금 = 운영 버퍼만(dry powder 금지) · **레버리지 1.0 고정** — flow_V2/strategy/plan.md:120-125
- [설계만] §② 종목선정 복합 z-score: 퀄리티 0.35(GP/A+QMJ) · 밸류 0.35(E/P·CF/P·S/P·B/P 산업내) · 모멘텀 0.20(KR 12-7 · US 12-1) · 투자(자산성장 역) 0.10 · 사이즈/저변동성 0. 팩터 기대치 40% 축소 후 사이징 — flow_V2/strategy/plan.md:126-131
- [설계만] §③ 비중: 20~25종목 동일가중 · 단일종목 8~10% 캡 · 5% 초과 합계 ≤40%(UCITS 5/10/40) · 평가익 성장분은 15% 초과 시만 10%로 트림(승자 강제매도 금지) · 섹터 캡 = 60~120일 상관 클러스터(ρ≈0.7)별 25% — flow_V2/strategy/plan.md:133-137
- [설계만] §④ 재평가 시계: 모멘텀 월간 · 재구성 분기 · 퀄리티 반기 · 밸류 연간 + MSCI식 변동성 급등 임시 트리거 + 보유 실적발표일 강제 재평가 — flow_V2/strategy/plan.md:138-141
- [설계만] §⑤ 리밸런스: 관찰 매일·거래는 밴드 이탈만(5/25 룰)·밴드 경계까지만 복귀·신규 현금은 최대 언더웨이트 먼저·12분할 트랜치·월말/분기말 회피. 회전율 하드캡 core 월 3%·모멘텀 sleeve 월 15% 편측 — flow_V2/strategy/plan.md:142-145
- [설계만] §⑥ 매도 하드 차단 입력 = 포폴 내 수익률 순위·현재가/평단(`FORBIDDEN_REMOVE_INPUTS` = pnl_rank·평단대비·미실현손익). LLM/재량은 매도 VETO만 — flow_V2/strategy/plan.md:146-148 · flow_V2/strategy/README.md:203-205
- [설계만] §⑦ 낙폭 통제 sleeve별 정반대: core = 종목별 하드 스탑 **금지**(Kaminski-Lo) + 노출 거버너 / satellite = 종목별 스탑 유지 — flow_V2/strategy/plan.md:151-154
- [설계만] §⑧ 세금: KR 제거 문턱 = 거래세 0.20%+스프레드+수수료 · US 문턱 = 스프레드+수수료+0.22×(250만원 초과 미실현이익) — flow_V2/strategy/plan.md:155-157
- [설계만] 구현 판정 3건(적대검수 후): ①매수는 §⑥ 적립 산식으로 **목표까지**(경계복귀는 감축 전용) ②§③ 승자 트림 carve-out(15% 초과 시만 10%까지) ③신규 현금 매수는 회전율 캡 면제 — flow_V2/strategy/plan.md:164-173
- [설계만] CORE 목표 가중 = 종목당 고정 0.04(1/25 동일가중) — flow_V2/PLAN.md:688-689
- [설계만] 포트폴리오 원장 = `data/ledger/<mode>/portfolio_events.jsonl`(append-only SSOT) + `portfolio_targets.json`(파생 스냅샷·revision 후퇴 거부) — flow_V2/strategy/README.md:206-207
- [설계만] `PortfolioTargetSet` 계약: sleeve CORE|DAY|SWING · 단일종목 ≤10% · 5/10/40 집중 · satellite 합 ≤50% · 총합 ≤1.0 — flow_V2/strategy/README.md:200-201
- [설계만] 편입 게이트 = `PortfolioAdmission`(CompanyAnalysis revision 또는 candidate run_id 없으면 목표 생성 불가) — flow_V2/strategy/README.md:201-202
- [설계만] `ExitThesis`(KP-5a) = 목표가·도달행동 `TRIM_TO_HALF|FULL_EXIT`·편입 논지·무효화 조건·재평가 기한(기본 90일). ADMIT job 이 의무화 — flow_V2/strategy/README.md:212-215
- [설계만] KP-5b 계획 익절 집행: 러너 장중(09:30~14:30), 신선 세션내 마크 ≥ 목표가 → TRIM_TO_HALF(절반 절사 SELL + 목표비중 절반 RETARGET) 또는 FULL_EXIT(전량 + TARGET_REMOVE). **계획 1회 실행** · ±30% 타당성 밴드 미적용 · 1주 보유는 무행동 · 회전율 캡 대상 아님(분자에는 계상) — flow_V2/PLAN.md:1156-1168
- [설계만] core 집행기(`core_rebalance`) = 세션 게이트 09:30~14:30 · 거래일 1회 마커 · 12분할 트랜치 + 1주 바닥 · 마크 타당성 밴드 ±30% · 회전율 core 원장 기반 — flow_V2/PLAN.md:720-725
- [설계만] 3슬리브 배분 현행값(lead 결정) = 단타 15 · 스윙 30 · 장투 35 · 현금 20 — flow_V2/PLAN.md:2145 ⑥
- [설계만] 자본곡선 = `trade/learn/measurement/equity_curve.py`, basis=`MARK_TO_MARKET_EQUITY`(백필 금지), 레이스 보드 MTM 승격 게이트 5일(`MIN_MARK_TO_MARKET_DAYS`) — flow_V2/PLAN.md:647-650
- [설계만] 봇 곡선 최초 basis = 청산 실현손익 누적(시가평가 아님) — 일별 mark-to-market 시계열 부재 실측 확정 — flow_V2/PLAN.md:642-643
- [설계만] KP-2a 결함 실집행: realized `-151,463.69 → 9,147.27` · peak `20,004,556.52 → 20,160,610.96` 정정, 백업 `shadow_book.json.bak-20260803` — flow_V2/PLAN.md:651-661
- [설계만] NAV 실측 = `PortfolioReader.state()` 20,011,397.27(2026-08-03) — flow_V2/PLAN.md:660-661
- [설계만] 토스 계좌 = `MANUAL_EXTERNAL`/`ADVISORY_ONLY` lane, GET-only, 주문 POST/DELETE 0. 실보유 표본 = ATOM 1주뿐이라 투자분 합계 제외를 테스트로 잠금 — flow_V2/PLAN.md:149-162 · :1444-1445
- [설계만] 토스 일별 손익은 holdings `dailyProfitLoss` 사용, 주/월/년은 로컬 표본이 창을 덮을 때만(아니면 `INSUFFICIENT`) — flow_V2/infra/plan.md:107,137-139
- [설계만] US CORE = `US_LEDGER_SLEEVES` 신설(시드 경로 비경유), 월 1회 등가중 counterfactual 장부 — flow_V2/PLAN.md:2007-2011 · :2145 ⑥
- [🔴 설계만] live 승격 게이트 필수 2건: ①두 book(단타·core)이 같은 명목 현금을 각자 계산 → 현금 예약 없이는 합산 배분이 명목자본 초과 가능 ②core 집행기 kill_switch 미연동 — flow_V2/PLAN.md:1193-1196

---

## 8. 데이터 소스 인벤토리

### 8-1. KR
- [설계만] KIS read-only quote 스택 8: kis_quote_feed · kis_stock_status_provider(FHKST01010100) · kis_intraday_provider · kis_order_book_provider(FHKST01010200) · kis_broker_provider(FHKST01010600) · kis_credit_provider(FHPST04760000) · kis_frgnmem_provider(FHKST644400C0) · kis_fundamentals(재무 5종) — flow_V2/observe/README.md:78-85
- [설계만] KRX 스택: krx_session(MDC 인증) · krx_universe · krx_ohlcv · krx_bar_provider · krx_short_balance_inbox · krx_sector · kis_sector_master(분류 1차) · kis_value_master(밸류 벌크) · krx_rs_provider · krx_factor_provider · krx_breadth_provider · krx_board_context — flow_V2/observe/README.md:97-108
- [폐기됨] `krx_investor_flow`·`KrxSupplyFlowProvider`·`krx_session`·`probe_krx_auth`·`krx_short_interest` 삭제(S8 purge 커밋 4e3d9d36), pyproject `pykrx`·`finance-datareader` 선언 삭제, containment 테스트 = 저장소 0 강제 — flow_V2/PLAN.md:2598-2606
- [설계만] 공매도 **순보유잔고** = KRX MDC `[33001]` 수동 CSV → 인박스 → 원장. 실적재 482파일 = 241세션(20250905~20260902) → LIVE(마지막 공표일 3거래일 이내) — flow_V2/observe/README.md:101,110-127 · flow_V2/PLAN.md:2092-2100
- [설계만] 섹터 분류 1차 = KIS 마스터 zip(무인증·콜 0) + 업종명 스윕(일 1회 10콜). 커버리지 KOSPI 915/915 · KOSDAQ 1529/1557(98.2%) · 합계 2,472 — flow_V2/observe/README.md:103 · flow_V2/PLAN.md:3348-3351
- [MISSING] **섹터 RS 수치 축**(세션 등락률·시총)은 KRX 제거 후 소스 부재 → `SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE` 상시 omit(후보 sector 태그·`exit_forecast.sector_bias` 무발화). 후보 소스 = 아카이브 `index_bars` 또는 KIS `FHPUP02140000` — flow_V2/PLAN.md:2607-2610. ※ S9(a) 639e901b 에서 캐시 envelope v2 + KIS 마스터로 API 콜 0 복원 보고(20260903 앵커 21세션·분류 2,472/멤버 2,265·24섹터) — flow_V2/PLAN.md:2543-2545 → **[불일치] 두 서술 공존**
- [설계만] 뉴스·공시: naver_news(종목명 해소 = KIS 마스터 직독) · dart_client(450일 목록 1회) · dart_structured_risk(`accnutAdtorNmNdAdtOpinion` + dfOcr/ctrcvsBgrq/bsnSp/dsRsOcr) · kr_earnings_calendar(추정 라벨) · dart_deep_financials(SC-3 상위 N TTM) — flow_V2/observe/README.md:132-136
- [설계만] ECOS 매크로 9지표 실검증(기준금리 722Y001·국고 817Y002·환율 731Y001·M2 161Y005/BBHS00·CPI/근원·BSI·선행지수) 전부 OBSERVED — flow_V2/PLAN.md:308-312
- [설계만] 관세청 순별 수출 4서비스 `resultCode=00` 확정, 헤드라인 = 반도체 수출 2026-07 411.7억$·YoY +176.3%. ⚠️ owner: data.go.kr 키 재발급 권고(첫 probe 에서 URL 노출) — flow_V2/PLAN.md:313-320
- [설계만] KR 지표 캘린더 = mods.go.kr 월간 HTML + 연간 XLSX, `KR_MACRO_CALENDAR_ENABLED` env(KOGL 유형 미확인 → 기본 OFF 로 출발 → 2026-09-06 owner 포괄 승인으로 ON) — flow_V2/PLAN.md:1999-2002 · :2089-2090 · :2145 ①
- [MISSING] 금통위(BOK) 일정 = 미probe 결손 — flow_V2/PLAN.md:2002
- [MISSING] KIS 카탈로그 334 API 전수 수색 결과 **부재 확정**: 공매도 잔고·외국인 보유율/소진율 — flow_V2/PLAN.md:280
- [설계만] 미채택 후보 5종(KIS 카탈로그·전부 보유 키): 신용잔고 일별추이 `daily_credit_balance` · ETF NAV/괴리율 · 배당일정 `ksdinfo_dividend` · 체결강도 `volume_power` · 우선주 괴리율 `prefer_disparate_ratio` — flow_V2/PLAN.md:276-279
- [MISSING] 배당락/배당기준일 producer 0(저장소 전수 grep 0건) · 관리종목·거래정지 실시간 판정은 있으나 영속 0 — flow_V2/PLAN.md:1293-1303
- [설계만] KRX MDC 공매도는 T+2 공표(2026-09-05 기준 최신 = 20260902) — flow_V2/observe/README.md:118

### 8-2. US
- [설계만] KIS 해외 3TR: 현재가 `HHDFS00000300` · 일봉 `HHDFS76240000` · 분봉 `HHDFS76950200`, EXCD 시세계 `NAS/NYS/AMS` — us_flow/observe/plan.md(§2 상수 블록) · flow_V2/PLAN.md:1023-1028
- [설계만] Finnhub 무료 200 OK: `/stock/metric?metric=all`·`/stock/profile2`·`/company-news`·`/stock/recommendation`. **403 프리미엄** = `/stock/price-target` — flow_V2/PLAN.md:1054-1057
- [설계만] SEC EDGAR 무키(UA + 10 req/s 파일락 스로틀): companyfacts(분기 8기+연간 3기) · submissions · Form 4 · Schedule 13D/G · 8-K 32 item(9섹션) · 13F bulk(2026-03-31 CUSIP 24,790·holding 2,565,189행) · FTD · N-PORT — flow_V2/PLAN.md:1067-1077 · :1095-1104 · :1121-1122 · us_flow/plan.md:261-265,477-488
- [설계만] FINRA 반월 short interest + RegSHO · 13F QoQ(AAPL 8,596기관·coverage 97.33%) — flow_V2/PLAN.md:1095-1101 · :1135-1138
- [설계만] yfinance = US 스캔 벌크 일봉(6,164~6,174종목). 구조적으로 항상 `data_quality=WARN` — flow_V2/PLAN.md:1129-1130 · us_flow/plan.md:154-155
- [설계만] US 일봉 원장 실적용 = 2,514파일(20160906~20260904, 1.03GB) · `price_basis=adjusted` 2,514/2,514 · seam 252심볼 2024-08-22 이전 결측 — flow_V2/PLAN.md:2109-2112
- [설계만] SU-7 7축(2026-08-13 승인): SEC XBRL 자본배분·S-3/424B5/144/10b5-1 희석·inline XBRL 사업부축·Finnhub surprise+반응·FTD·ClinicalTrials/openFDA/USAspending·N-PORT — us_flow/observe/plan.md(§SU-7 0. 목적)
- [MISSING] US 종목별 신용잔고·KR식 일별 투자자 순매수 = 공식 공개 원장 부재 → `investor_flow`/`credit_balance` UNSUPPORTED 영구 — flow_V2/PLAN.md:1102-1104 · :1141
- [설계만] US 컨센서스 목표가 = 무료 정본 부재(Finnhub 403) → `recommendations` 집계만 — flow_V2/PLAN.md:1060-1062

### 8-3. 무료 소스 W4 조사(2026-09-05) 채택/기각
- [설계만] 채택 6축: US breadth 내부계산(콜 0) · VIX 기간구조 Yahoo caret 5~8종 · BEA `release_dates.json` · KR 캘린더 mods.go.kr+BOK · EDGAR FTS · ForexFactory 다통화 — flow_V2/PLAN.md:1894-1902
- [설계만] 기각: CNN F&G(418+robots Disallow) · Cboe put/call(2019 종료·API 금지) · Nasdaq 옵션체인 · FRED breadth — flow_V2/PLAN.md:1898-1899
- [설계만] **잣대 불일치(lead 판정 필요)**: 저장소가 이미 `api.nasdaq.com`(robots Disallow)을 US 섹터/시총 소스로 사용 중 — flow_V2/PLAN.md:1899-1900
- [설계만] 플래그 3종 owner 포괄 승인으로 ON: `KR_MACRO_CALENDAR_ENABLED`·`SPDR_SECTOR_HOLDINGS_ENABLED`·`AAII_SENTIMENT_ENABLED`(env/trade.env append) — flow_V2/PLAN.md:2088-2090
- [설계만] BEA GDP/PCE 이벤트 게이트 **ON** = 유일한 거래 동작 변경(발표 당일 US 신규 진입 보류·KR ADD 거부), 취소 = `PUBLIC_MACRO_BEA_SCHEDULE_ENABLED=false` — flow_V2/PLAN.md:2104-2105 · :2145 ②
- [설계만] SPDR XLK 74종목 vs NASDAQ 라벨 불일치 17/73 = 23.3%. lead 결정 = **US 섹터 SSOT = NASDAQ 유지·SPDR 교차검증 전용** — flow_V2/PLAN.md:2060-2061 · :2145 ④
- [설계만] AAII = 13:27 robots 허용 → 21:40 Imperva 403 봇 벽(기본 OFF 로 출발·우회 0) — flow_V2/PLAN.md:2061-2062
- [설계만] Alpha Vantage 무료 키(NEWS_SENTIMENT·SPY put/call, 25/일 하드캡) — flow_V2/PLAN.md:2102 · CLAUDE.md 상태블록
- [설계만] Polymarket = **기본 OFF + 서면 권한 확인값 + 버전 레지스트리 exact identity 3중 게이트**, 현재 레지스트리 의도적 0건(한국 서버 HTTP 451) · Kalshi 제외(사전 서면동의 필요) — flow_V2/PLAN.md:1695-1715
- [설계만] 로컬 LLM = gemma4:12b(2026-09-05 전환) · 구 qwen2.5:14b · 임베딩 qwen3-embedding:0.6b — flow_V2/PLAN.md:1856 · :927
- [설계만] 외부 컨텍스트 provider 12종(DK-8): market_flow_analysis·stock_ownership_radar·stock_whale_positions(Hyperliquid HIP-3)·macro_interpretation·official_macro_releases·discover_broker_reports·fnspace_consensus·watchlist_disclosure_feed·public_figure_feed·open_gap_forecast·linked_ideas·tokenized_markets — flow_V2/PLAN.md:1496-1502
- [설계만] 소스 헬스 실측(2026-08-23): 9소스 = OK 7 · EMPTY 1(linked_ideas — registry 비활성 설계대로) · UNAVAILABLE 1(open_gap_forecast) — flow_V2/PLAN.md:1506-1510

---

## 9. 측정·학습 계약

- [설계만] **SC-2 forward 판정 계약(결과 확인 전 동결)**: primary = +21거래일 · `NEXT_OPEN_TO_CLOSE` · 전 단면 rank-IC(Spearman) 하나. 판정 시점 = 월 단위 독립 관측 12개 후 mean IC t ≥ 2. secondary = 5분위 스프레드·+5/+63·2군 비교·2층 L2 컬럼 — flow_V2/strategy/plan.md:247-260
- [설계만] 헤드라인은 평균이 아니라 중앙값·IC(분산·p10/p90 병기), 지표 변경은 사유 등재 필수 — flow_V2/strategy/plan.md:261-263
- [설계만] KR 방향 등급 계약 `sdg.r1`: 피처 3축 역행 prior · vol_20 배제 · 날짜별 5분위+시총 5분위 · KR 보통주 · PIT 진입가 · **2팔**(rank-IC NW t≥2 ∧ 비용 후 Q5 초과 단순수익 NW t≥2) · min 24관측 · 확률 어휘 AST 락 · weight≠0 생성 거부 — flow_V2/PLAN.md:2073-2074
- [설계만] KR 실측 17/24관측 = `UNDETECTABLE_AT_THIS_N`(IC +0.040 NW t 1.8 · net 초과 −0.92%p/월 NW t −1.6 · MDD −51.7%) — flow_V2/PLAN.md:2076-2077
- [설계만] US 방향 등급 `usdg.r2`(시총 하한 3e8 USD) 116관측 = **FAIL**(rank-IC +0.0018 NW t 0.200 · 비용 후 초과 −0.28%p/월 NW t −1.478 · Q5 MDD −40.7%) — us_flow/plan.md:419-428
- [설계만] `usdg` 실현 왕복 비용 평균 0.6026%(계약 요율 아닌 관측별 실차감 평균) — us_flow/plan.md:376,427
- [설계만] 스코어카드(신호 발행→정산): 시장별 거래일 게이트(KR=XKRX·US=NYSE), 심볼 풀 178→204, 지평 5세션, 워커 정산 슬롯 `desk-signal-scorecard-settle` — flow_V2/PLAN.md:1539-1541 · us_flow/plan.md:173-176
- [설계만] W6-a 스코어카드 기준선: 41.3% 적중의 정직한 번역 = 세션쌍 기준선 대비 가중 +2.4pp·코호트 평균 −5.4pp·독립 관측 6 세션쌍(하한 12)·부호 혼재 = **판정 불가**. Brier = `NOT_A_PROBABILITY` — flow_V2/PLAN.md:2034-2036
- [설계만] W6 quant 적대검수: 월 rank-IC 실재(정직축 V3 IC 0.0955·NW t 9.2)이나 **롱온리 net 초과수익 = −0.016%p(t −0.08)** → F19 = 계약에 비용 후 초과수익 팔 부재 · 5분위 단조는 로그-상대 아티팩트 · MDD −45.7%·9개월 연속손실 미보고 — flow_V2/PLAN.md:2025-2032
- [설계만] 이벤트 창 태그 14종(DAY_LEVEL 구획·진입 스탬프 `would_block` 기록만·행동 변화 0 락). MSCI 발효일 = MSCI 공표 표(규칙 폐기) — flow_V2/PLAN.md:2146 L4 · :2148 ③
- [설계만] 실가동 세션 자동 감사(L3): KR 9·US 6 항목 커널 → 워커 EOD 슬롯 15:40 KST/16:10 ET → `/api/live_session_audit` → 시스템 화면 카드. 임계 3종 UNMEASURED prior — flow_V2/PLAN.md:2146 L3
- [설계만] 2026-09-07 KR 세션 감사 실물: PASS 5 · FAIL 3(runner_liveness 심박 0·breadth 세션 행 없음·bar_integrity 결함 76%) · INSUFFICIENT 2 — flow_V2/PLAN.md:2150
- [설계만] look-ahead 3중 집행: ①forward.py 는 reject_time 이후 bar 만 ②premarket 게이트(created_at_utc < 09:00 KST ∧ scan-day ≤ trading_date) ③historical replay 2중 배리어 — flow_V2/learn/README.md:148-152
- [설계만] day-stratified CMH(exact conditional, MH risk difference) — pooled binomial 은 anti-conservative. DAY_LEVEL(breadth·regime)은 between-day 설계로 라우팅 — flow_V2/learn/README.md:153-158
- [설계만] net-of-cost = size-aware 왕복비용(`round_trip_for(turnover)`) 차감 후 hit 판정, turnover 미상 = flat fallback — flow_V2/learn/README.md:162-165
- [설계만] shrinkage = `shrunk = (n/(n+k))·mean_r + (k/(n+k))·global_mean`(k=10), 승격 유일 관문 `prior_write_gate` 3조건 AND = n_closed ≥ 50(`MIN_CLOSED_N`) ∧ disjoint cohort ≥ 2 ∧ top trade share < 30% — flow_V2/learn/README.md:166-171
- [설계만] 승격 2단: Tier 1(Phase 1 졸업) n ≥ 30 · net expectancy ≥ 0 · MDD k ≤ 1.5 · 최대 편중 ≤50% · cushion ≥ 2.0 / Tier 2(실자본) CI 하한 > 0 · Sharpe ≥ 0.4 · MDD k ≤ 1.2 · 편중 ≤40% · DSR 0.95·PBO 0.20 — flow_V2/risk/plan.md:77-87 · flow_V2/learn/plan.md:38-43
- [설계만] MDD 계약식 = `MDD_obs / E[MDD](σ̂,T) ≤ k`, `E[MDD]≈1.2533·σ̂·√T` · 연속손실 `x₉₅ = ln(n·q/ln(1/0.95))/ln(1/p)` — flow_V2/risk/plan.md:81-82
- [설계만] 안정성(SH-7.3): 가용성 = (stale ≤120s ∧ reconcile 정상 ∧ 주문왕복 한도내) 장중 시간 / 전체 장중 시간 ≥ 99% · heartbeat 단절 >180s 0회 · 상태 손상 0 · 누락 event 0 · supervisor HALTED 0 — flow_V2/risk/plan.md:96-104
- [설계만] ⚠️ 120s 연속성 임계는 **미검증 가정**(실측 틱은 수십 초~수 분) — 개장 후 p95/p99 보고 확정 — flow_V2/infra/plan.md:69-76
- [설계만] 판정 모집단 = `alpha_eligible ∧ setup`. 운영 청산 5종 제외(MANUAL_OVERRIDE·RISK_GOVERNOR_FLATTEN·DATA_STALE_FORCED_EXIT·EVICTED_NO_STRATEGY·UNKNOWN_RECONCILED_EXIT) — flow_V2/risk/plan.md:108-127
- [설계만] 제외 효과 실측: 포함 시 −0.05R FAIL → +0.255R PASS · n=27 INSUFFICIENT → n=30 PASS — flow_V2/risk/plan.md:134-135
- [설계만] tag_edge FDR(BHY q-values) 통과만 랭킹 가중 자격. probe 8일 표본: n_tags 89 · FDR family 57 · 유의 1(`VOLUME_MONEY_SURGE_DETECTED` q 0.032) — flow_V2/learn/README.md:132 · flow_V2/PLAN.md:2508
- [설계만] 3-arm 비교(LLM_SELECTED / DETERMINISTIC_BASELINE / ELIGIBLE_NOT_SELECTED): 같은 pass 의 candidate/evaluation/snapshot/news 소비, 별도 claim·book·run ID·자본. `comparison_ready` = 각 arm 적격 청산 표본 최소치 도달 시에만 true — flow_V2/PLAN.md:498-507 · flow_V2/learn/README.md:188-194
- [설계만] ⚠️ 측정 해석 주의(safety S2-1): 외부 컨텍스트가 trader 사실시트(PROMPT_REVISION v5)를 경유해 shadow allow-list 선정에 이미 들어가므로 counterfactual 스탬프는 깨끗한 무처치 대조가 아니다 — flow_V2/PLAN.md:1566-1570

---

## 10. KR/US 차이 (세션·슬롯·게이트·체결 가정·비용)

- [설계만] KR 정규장 09:00~15:30 KST, 연속매매 09:00~15:20, 관리 세션 09:00~15:40(`is_kr_manage_session`), 단타 EOD 하드컷 15:19 — flow_V2/entry/plan.md:242 · flow_V2/PLAN.md:3416-3417 · flow_V2/manage/README.md:79
- [설계만] US 정규장 = KST 22:30~05:00(EDT) / 23:30~06:00(EST) — ET 앵커·zoneinfo — us_flow/plan.md:25
- [구현됨] US 캘린더 = NYSE 규칙(computus·Rule 7.2 관측·단축장 3조건 = Black Friday/7월3일/12월24일) + `US_AD_HOC_CLOSURES` = {2018-12-05, 2025-01-09}(National Day of Mourning) — us_flow/observe/plan.md(§1) · us_flow/plan.md:311-314
- [설계만] US 진입 = **롱온리 + limit-only** 강제 — us_flow/plan.md:27
- [설계만] US 체결 게이트 3종(FILL_GATE): rung_not_below_average · realized_cost_r · stop_atr_floor. cost/R ≡ round_trip% / stop_dist%(순수 기하) — us_trade/manage/us_shadow_book.py:212-214 · flow_V2/PLAN.md:2375-2376
- [설계만] US cost/R 분포(후보 n=211) 중앙 0.438, cap 0.35 통과 35%. cap 0.35→0.50 한계 효과 = +0/+0/+1 플랜(섹터 캡으로 즉시 이동) — flow_V2/PLAN.md:2376-2378
- [구현됨] KR 비용 모델: `commission_rate_pct=0.015`(양측) · `tax_rate_pct=0.20`(매도측 · 2026 증권거래세 KOSPI 0.05+농특세 0.15 / KOSDAQ 0.20) · `slippage_bps=5.0`(MARKET 측당) — trade/shared/quant/cost_model.py:55-57
- [구현됨] US 비용 모델: `commission_rate_pct=0.25`(양측·KIS US 온라인) · `sec_fee_rate_pct=0.00206`(매도측·$20.60/1M, 2026-04-04~) · `taf_per_share_usd=0.000195`(매도측·FINRA 2026-01-01~) · `taf_cap_per_trade_usd=9.79` · `slippage_bps=5.0`. `round_trip_pct` 는 TAF 가 주당 정액이라 **price 필수** — trade/shared/quant/us_cost_model.py:38-42,60-71
- [설계만] KR 체결 모델 계보 = `kr_l1_counterfactual.v3`(등록 후 위 프린트 확인된 resting leg 만 계획가 LIMIT_TOUCH, 그 외 관측가 MARKETABLE_LIMIT_AT_LAST, 구 book 키 부재 = LIMIT_TOUCH_ASSUMED) — flow_V2/learn/README.md:180-182
- [설계만] 상·하한가 lock: 현재 세션 상·하한가와 executable-side 잔량으로 분류해 체결을 발명하지 않고 pending 영속, 복구 시 SELL 은 최초 blocked 가격과 복구 가격 중 불리한 값 — flow_V2/infra/README.md:91
- [설계만] KR 가격밴드 필드 실측 확정: `stck_mxpr`(상한)·`stck_llam`(하한)·`stck_sdpr`(기준가), ±30% 검산 일치, 장 마감 후에도 조회 가능 — flow_V2/PLAN.md:2720
- [설계만] US 세션 phase = DAY/PRE/REGULAR/AFTER/CLOSED, 활성 세션 가격 하나 + 최근 완료 정규장 종가만 표시. 확장장 등락률은 검증된 정규장 종가 대비만 — flow_V2/PLAN.md:1126-1127 · flow_V2/infra/README.md:224-226
- [설계만] US 관리 사다리 = KR 파리티(TP1 1.0R/40%·본전 래칫·TP2·trail 1.0R·우선순위 격자·스톱 3분기 verbatim 복사) — us_flow/plan.md:184-185
- [설계만] US 트레일 = `max(fixed-R, high_water−3×entry_ATR, confirmed_swing_low−0.3×entry_ATR)` 후 raise-only, higher-low 만 승격 — us_flow/plan.md:224-227
- [설계만] US 전략 시드 5종: US-S01 gap-up continuation · US-S02 52w-high pullback · US-S03 ORB · US-S04 volume surge · US-S05 PEAD → 이후 US-S05_EVENT_CONTINUATION 추가(U-C) — us_flow/plan.md:457-459 · flow_V2/PLAN.md:2474-2476
- [설계만] US 실발화 편중: 전 이력 903 후보 중 시드 매칭 S02 765 / 무시드(EVENT_DRIVEN) 138 / **S01·S04 탄생 이래 0** — flow_V2/PLAN.md:2425-2426
- [설계만] US INTRADAY 슬롯 prior = 10:00 / 11:30 / 14:00 ET(`US_SCAN_INTRADAY_SLOTS` env), floor = 개장+15분 — scripts/ops/stock_analysis_worker.py:3896-3899
- [설계만] US CLOSE 후보 유효기간 = 다음 NYSE 거래일 20:00 ET, `us_target_session_date`(대상 세션) / `observed_trading_date`(관측일) 분리 — flow_V2/PLAN.md:1127-1128 · :1978-1980
- [설계만] KR/US R 단위 통일(U7-i): 청산 분모를 동결 계획 R → 실제 `Position.entry_price−initial_stop` 로 전환, `ClosedOutcome` 이 실제·계획·basis 가산 보존 — us_flow/plan.md:238-243

---

## 11. 일과표 (스캔 슬롯·EOD 배치·워커·다이제스트)

- [구현됨] KR 스캔 슬롯 6개 `_SCAN_SLOTS` = (premarket_early, PREMARKET, **06:30**, expiry `_PREMARKET_LATEST_START_HHMM`) · (premarket, PREMARKET, **08:00**, 동) · (orb0906, INTRADAY, **09:06–10:00**) · (intraday1, INTRADAY, **10:00–11:30**) · (intraday2, INTRADAY, **11:30–15:20**) · (measurement, MEASUREMENT, **16:10–23:59**) — trade/infra/runner.py:138-161
- [구현됨] PREMARKET 슬롯 만료 = 개장 − `_PREMARKET_SCAN_BUDGET_MIN`(W8: 개장−50분) — trade/infra/runner.py:136 · flow_V2/PLAN.md:1909
- [설계만] 구 08:30 시작은 실측상 구조적으로 개장을 넘김(9/4 premarket 44m17s) → 08:00 으로 앞당김 — trade/infra/runner.py:148-155 · flow_V2/PLAN.md:1909
- [구현됨] EOD 배치 5종 슬롯(KST): cohort **03:00** · verdict **16:00** · review **16:10** · daily digest **16:20** · improvement **16:40**. env `<배치>_SLOT_KST` 로 조정, 마감 전 값 거부 — scripts/ops/stock_analysis_worker.py:415-419
- [설계만] improvement 는 `interrupt_main`+SIGALRM 이라 in-process 금지 → subprocess 슬롯 — flow_V2/PLAN.md:2513 · :2536-2537
- [설계만] EOD 5종은 구 macOS launchd plist 소유였고 Windows 에서 0회 실행 → 워커 슬롯으로 이관(S12-a2 256c813e), 첫 실사격 = 2026-09-07 — flow_V2/PLAN.md:2535-2538
- [설계만] 워커 백그라운드 슬롯(`_start_*`): live_chart_stream · surface_enrichment(60s) · interpretation_refresh · sector_flow_refresh · watchlist_disclosures · filing_digest(300s) · public_figure_digest(300s) · external_judgment · scenario_evaluations(300s·5건/사이클) · signal_scorecard_settle · bar_integrity_census · kr_ohlcv_backfill · eod_batches · retention · us_research_bulk_refresh · kr_research_scan · us_auto_scan · us_core_screen · regime_plan(600s) · runner_watchdog — scripts/ops/stock_analysis_worker.py:979-5073
- [설계만] 시세 폴 2단: 기본 60초(보유∪목표∪관심 상한 50) + 활성 조회 7초(데스크 "보는 중" 마커 TTL 2분·30초 재발행). 장외 기본 폴 0 — flow_V2/infra/README.md:206-211 · flow_V2/PLAN.md:932-939
- [설계만] surface export 주기 = 장중 10s / 절전 60s — flow_V2/infra/README.md:31 · :167-168
- [설계만] 텔레그램 일일 다이제스트 = 16:20 KST 슬롯, env 미지정 시 OFF(2026-09-05 owner 결정 항목) → 2026-09-05 재개(19b6a4d1) — flow_V2/PLAN.md:2538 · :1857
- [설계만] 러너 워치독 = 워커 5분 슬롯. 가동 요구 창 = KR 평일 06:00~16:30 KST, 그 외는 ET 날짜가 US 개장일일 때만. 죽음 = heartbeat stale(900s) ∧ 프로세스 부재, breaker 30분 3회 halted — flow_V2/PLAN.md:1970-1976
- [설계만] 절전 정책 `idle_policy.py`: kr_active 현행 / us_only / all_closed 120s(LLM 보류) — 주말 CPU 36.4%→0.0% — flow_V2/PLAN.md:1229-1230
- [설계만] 로그온 자동 기동 = `stock_desk.py --boot`(데스크 보장 + 러너는 마지막 토글 ON 일 때만) · 등록 = 사용자 Startup 폴더 `STOCKBOT Desk Boot.lnk` — flow_V2/PLAN.md:2150

---

## 12. 실행 경계·안전

- [설계만] 발주 4중 방어: ①3중 게이트(env=="prod" ∧ ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING — `KisOrderClient` 생성자 + 매 호출 재확인) ②kill_switch 매 틱 ③risk 단일 초크포인트 ④발주 유일 지점 1곳 — flow_V2/infra/README.md:54-61 (kis_order_client.py:90,113,117-118,122-123 · order_loop.py:4490,4893,5240 · risk_engine.py:159,172 · kis_order_client.py:72)
- [설계만] 발주 유일 지점 = `KisOrderClient` 하나(코드베이스 전체에서 KIS 상태변경 요청 유일) — flow_V2/execute/README.md:65-67
- [설계만] `BrokerOrderClient` Protocol 안전계약 6항: 예외 2종만 · submit 실패 = 미확정 취급 · 게이트 무조건 · tick 정렬 구현체 소관 · 재시도 자체 금지 · 주문ID fail-closed — flow_V2/execute/README.md:77
- [설계만] shadow 경로는 `KisOrderClient` 생성 구조적 불가(env!="prod"), `PaperBroker.market_fill_price` 만 소비(인스턴스화 1곳 = shadow_lifecycle.py:424) — flow_V2/execute/README.md:35-40,121
- [설계만] EXIT 비대칭: `entry_gate.evaluate_gate` 는 **EXIT 무조건 허용**, ENTRY 만 kill∨blocked∨external 차단 — flow_V2/execute/README.md:108
- [설계만] 소유권 분류 `classify_holdings`: bot-owned 집합에 없으면 무조건 external(자동청산 금지) — flow_V2/execute/README.md:109
- [설계만] OSM 13-state, `UNKNOWN`/`FAILED_SAFE_MODE` = 신규 진입 차단(`BLOCKING_STATES`), per-symbol lock — flow_V2/execute/README.md:85
- [설계만] reconcile = 브로커가 진실·로컬 OSM 은 캐시. `classify()` → IN_SYNC/CAUGHT_UP/DIVERGED, DIVERGED 는 symbols_blocked 편입 — flow_V2/execute/README.md:91-98
- [설계만] 표면 경계: 표면→코어 = 요청 마커 파일만(`/scan refresh`·`/watch_add`·`/watch_remove`), 코어→표면 = export 스냅샷만. discord = **완전 무키**(`SurfaceEnvGuard` 가 `KIS_` prefix 전 네임스페이스 + ENABLE_TRADING=true 거부) — .claude/rules/architecture.md:20-24 · .claude/rules/security.md(Discord Boot Guard)
- [설계만] 경계 강제 = `tests/unit/test_process_boundary.py`(trade 코어 ↛ surface.discord · surface ↛ order-path) — .claude/rules/architecture.md:25-26
- [설계만] 토스 = GET-only allowlist(accounts/holdings/orders/buying-power/sellable-quantity/commissions), POST/DELETE 주문·정정·취소·조건주문 전부 금지, 대시보드/워커에 OAuth 주입 금지 — flow_V2/infra/plan.md:112-117,135
- [설계만] 토스 secret = same-fd `O_NOFOLLOW`·regular-file·0600·owner·size 검증, attempt 원장 `STARTED → COMMITTING → terminal` — flow_V2/infra/README.md:134-137
- [설계만] shadow/counterfactual 모드 = `run_mode` 파티션 방화벽(`<root>/<mode>/...` + 디렉터리별 `.run_mode` sentinel, 이종모드/심링크/손상 boot FAIL-CLOSED) — flow_V2/infra/README.md:78
- [설계만] counterfactual 비교 arm 격리 경로 = `counterfactual/comparison_arms/{deterministic_baseline,eligible_not_selected}` — flow_V2/PLAN.md:504-505
- [설계만] 승인 매니페스트 `approved_shadow_scenario_manifest.v1` = `SHADOW_ONLY` 권한 · `eligible_for_live=false` · order calls 0 · manifest id = 정규화 payload hash · expires_at = 선택 시나리오 `valid_until` 최솟값 — flow_V2/PLAN.md:356-363
- [설계만] `shadow_scenario_claims.v1` = `(manifest_id, symbol)` 당 FIRST_VALID_WINS durable claim(파일 잠금 + atomic replace) — flow_V2/PLAN.md:364-368
- [설계만] LLM 권한 경계: 장전 계획 = `PROPOSAL_ONLY`, 기업 리서치 = `RESEARCH_ONLY`, 보유 조언 = `ADVISORY_ONLY`, 전부 order_calls=0 — flow_V2/PLAN.md:326-329 · flow_V2/strategy/README.md:623-624,644
- [설계만] 외부 컨텍스트 초기 정책 = shadow-only 관측(`min_entry_coverage` 0.75 · `llm_max_abs_delta` 10.0), config 에 "not approved for paper or live entry" 각인 — flow_V2/PLAN.md:1503-1505
- [설계만] 지식 주입(KN-2) 안전 불변: 사용자 payload 의 자료 블록 한 키까지만, 시스템 프롬프트·출력 스키마·허용 어휘·검증기 무변경, 0건이면 블록 자체 없음 — flow_V2/strategy/README.md:467-470
- [설계만] env 로딩 규칙: `load_dotenv()` 기본 탐색 절대 금지, `load_env(explicit_path)` 만. 한 프로세스 한 종류 KIS 키(예외 = `KIS_QUOTE_*` 계좌 없는 시세 전용 2번째 앱키) — .claude/rules/security.md(Env 로딩 규칙·P2-6)

---

## 13. 문서 ≠ 코드 불일치 / 내부 모순 목록

1. [불일치] 엔진 수: strategy/README 본문 **58**(§2 머리) vs 부록 SSOT 지도 **57** — flow_V2/strategy/README.md:68 vs :683
2. [불일치] HardBlockCode 개수: risk/README "**17종**" vs entry/plan §SH-3.6 재현 검증 "`HardBlockCode` 18개 == A(13) + B(5)" — flow_V2/risk/README.md:62 vs flow_V2/entry/plan.md:296-297
3. [불일치] 섹터 RS 수치축 상태 2중 서술: S8 절 "`SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE` 상시 omit(미해결 등재)" vs S9(a) "캐시 envelope v2+KIS 마스터로 콜 0 복원·실측 24섹터" — flow_V2/PLAN.md:2607-2610 vs :2543-2545
4. [불일치] risk/README.md 파일 끝에 XML 잔재 `</content></invoke>` 2줄이 본문에 섞여 있다(문서 생성 사고) — flow_V2/risk/README.md:145-147
5. [불일치·해소기록] US 유니버스 종목수: PLAN "6,970" → 실물 **6,175**(필터 v3) 로 정정 등재 — us_flow/plan.md:281 · flow_V2/PLAN.md:1036-1037
6. [불일치·해소기록] KIS `FID_ORG_ADJ_PRC` 의미: "0=수정주가·1=원주가"가 일자별시세와 **반대**라 `adjusted=False` 로 라벨링돼 있던 것 → `adjusted=True` 정정 — flow_V2/PLAN.md:1368-1370
- [불일치·해소기록] 구 주석 "backtest.py 의 Calmar 기존 함수 재사용"은 `calMar` 부분문자열 오매칭이 낳은 거짓 전제(저장소에 Sortino/Calmar 정본 부재 확정) — flow_V2/PLAN.md:1229-1231
7. [불일치·해소기록] 구 판정 "KRX 가 우리를 차단했다"(2026-07-20) → 실제는 **스캔 경로에 MDC 로그인 호출이 없었던 것**(오진 각인) — flow_V2/PLAN.md:2638
8. [불일치·해소기록] `surface_export.py` 주석이 `FHMIF10000000` 이 "코스피·코스닥·KOSPI200"을 준다고 적었으나 실덤프는 코스피·KOSPI200 뿐 — flow_V2/PLAN.md:3302-3303
9. [불일치·해소기록] KP-4.1② 구 서술 "KIS TR 지수 TR_ID 미확인"은 부정확 — 미확인인 것은 **ISCD(지수 코드)** — flow_V2/PLAN.md:1212-1219
10. [불일치] `shadow_lifecycle.py:4952` `entry_fill_slippage_krw` 는 이름과 달리 **주당 가격차**(총액 아님) — 총액 소비자가 생기면 오배선(§3-J 잠재) — flow_V2/PLAN.md:1240-1241
11. [불일치] `LadderSizing` docstring 의 "normalized" 표기가 거짓 — trade/shared/quant/tranche_plan.py:307 (등재 = flow_V2/PLAN.md:2296)
12. [불일치] `foreign_cum*_krw` 라벨 결함(값은 **주식수**) — 표시 차단 + 테스트 잠금, 생산자 필드명 수리는 별건 — flow_V2/PLAN.md:1422-1424
13. [불일치] DK-8 실물 17모듈 중 15종이 저장소 md 138개 전수 검색에서 **0건**이었다(문서 부재 드리프트 — DK-8 항목이 사후 각인) — flow_V2/PLAN.md:1489-1492
14. [불일치·해소기록] KP-5c 목표 표 각주 "도달 판정·익절 집행 미배선(KP-5b)" = 거짓 문구 → 현행화 — flow_V2/PLAN.md:1175-1176
15. [불일치·해소기록] `improvement_loop.py:904` 도움말의 죽은 경로 `shared/improvement/` → `data/learning/improvement` — HANDOFF-sb4-audit-freeze.md:18-19
16. [불일치] infra/README 구 문구 3건(SB-4 지적): ①"order-path import 없음"은 거짓(observe_loop.py:107-116 이 trade.execute 5모듈 import) ②shadow 는 KIS read-only 키 보유 ③runner.py:988 지연 import 로 정적 도달성 존재 — HANDOFF-sb4-audit-freeze.md:14-17 → flow_V2/infra/README.md:89 에서 정정 확인
17. [불일치] `docs/module_map.md` 는 구 경로가 혼재한 역사 카탈로그(현재 존재 여부는 실파일로 확인) — CLAUDE.md §1
18. [불일치] `historical_replay` docstring "LIVE scanner funnel" = 실제는 provider 25종 미주입 **축소 펀넬** — HANDOFF-sb4-audit-freeze.md:42-44
19. [미확인] PHASES.md 는 "현재 실행 Phase = Phase 2" 이고 AGENTS.md·CLAUDE.md 권위 체인은 `flow_V2/PLAN.md` 를 "현재 Phase **1** Shadow 실행 큐"로 부른다(PLAN.md 자체 헤더는 "Phase 2 Research Desk 실행 계획") — PHASES.md:5 vs AGENTS.md:20 vs flow_V2/PLAN.md:3
20. [불일치] `SYSTEM_CHECKLIST.md` 최종 갱신 2026-07-15 기준이라 DK/W 캠페인(2026-08~09) 반영 안 됨 — flow_V2/SYSTEM_CHECKLIST.md:6
21. [불일치] `FLOW_MAP.md` 완전성 표 실측일 2026-07-14 기준(W2-3/4/5/6/7/8 이후 좌표·무효화 재설계 미반영) — flow_V2/FLOW_MAP.md:113
22. [불일치] entry/README §1 "8조건" vs 본문 나열은 "RVOL 외 8조건"(= 총 9로 읽힐 여지). `ACTIVATION_CONDITIONS` 화이트리스트 실측은 **8개** — flow_V2/entry/README.md:71 vs flow_V2/entry/plan.md:298-299
23. [미확인] 발주 TR_ID 구세대 의심(`TTTC0802U` 잔존 vs 현행 `TTTC0012U` + `EXCG_ID_DVSN_CD`) — 라이브 점화 전 필수 확인 — flow_V2/SYSTEM_CHECKLIST.md:204 · 건의사항.md:31
24. [미확인] kill 파일 경로 split-brain: `DATA_STATE_DIR`(러너)·`DASHBOARD_STATE_DIR`(대시보드) 둘 다 미설정+cwd 상대 — HANDOFF-sb4-audit-freeze.md:20-22

---

## 부록 — 이 조사에서 **직접 코드로 확인한** 수치 목록(교차대조용)

| 값 | 코드 위치 |
|---|---|
| KR 시총 하한 1,000억 / 거래대금 50억 | trade/observe/providers/krx_universe.py:49-50 |
| 유동성 분위 0.6513 / 창 20세션 | trade/observe/providers/krx_universe.py:332-333 |
| scout RVOL 1.5 / score 40 / rescue 70·1.0 | trade/observe/gates/cheap_scout_runner.py:11-19 |
| daily 2% / DD 8% / min_rr 1.5 / gross 100% / heat 6% | trade/risk/risk_engine.py:46,51,52,58,63 |
| min_rr_day 2.0 / min_rr_swing 3.0 | trade/risk/risk_engine.py:75-76 |
| stop cap DAY 3% / SWING 8% | trade/risk/risk_engine.py:68-69 |
| risk_per_trade 0.5% / max_position 20% / atr_fallback 2.0 / zone buffer 0.5 | trade/shared/quant/risk_sizer.py:128-137 |
| tp1 1.0R/40% · tp2 2.0R/50% · trail 1.0R · chandelier 3.0 | trade/manage/models.py:75-86 |
| giveback 1.0R/40% · time-stop 5봉/0.5R | trade/manage/models.py:99-106 |
| pyramid 3회/0.5배/1.0R arm | trade/manage/models.py:117-119 |
| KR 수수료 0.015%×2 · 거래세 0.20% · 슬리피지 5bp | trade/shared/quant/cost_model.py:55-57 |
| US 수수료 0.25%×2 · SEC 0.00206% · TAF $0.000195/주(캡 $9.79) · 5bp | trade/shared/quant/us_cost_model.py:38-42 |
| KR 스캔 슬롯 6개 시각 | trade/infra/runner.py:138-161 |
| EOD 배치 5슬롯(03:00/16:00/16:10/16:20/16:40 KST) | scripts/ops/stock_analysis_worker.py:415-419 |
| US INTRADAY 슬롯 10:00/11:30/14:00 ET | scripts/ops/stock_analysis_worker.py:3896 |
| US shadow env 기본값 9종 | us_trade/infra/us_shadow_runner.py:8-17 |
| US open risk 2.0% | us_trade/infra/us_shadow_runner.py:899,934 |
