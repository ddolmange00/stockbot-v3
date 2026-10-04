# strategy-conformance — `STRATEGY.md` 규칙 ↔ Rust 러너 대조표

> 2026-10-04 · 기준 = `wk/strategy-conformance` (s2a-stockbot `ad2f6d68` + 이 작업 커밋). 줄 번호는 이 브랜치 HEAD 기준이며 이후 편집으로 밀릴 수 있다.
> 권위: 규칙의 의미는 `STRATEGY.md`, 이 표는 그 의미가 Rust 러너(`rust/stock-host` composition · `stock-position` · `stock-strategy` · `stock-data`)의 어디에 있는지와 차이만 적는다. 새 규칙·수치를 만들지 않는다(`plan/impl/README.md` 금지 조항).
> 범위: 러너가 집행하는 SWING 매매 규칙(§4 시나리오·§5 진입·§5-3/§6 사이징·§7-1 관리·청산·§8 게이트). §2 유니버스 생산·§9 데이터 수집·§11 측정·§12 일과표·§13 회고·§14 실집행(LIVE)은 러너 매매 규칙이 아니라 이 표에서 뺐다(필요한 곳만 비고).

## 상태 어휘

| 상태 | 뜻 |
|---|---|
| `PRESENT` | 이 작업 전부터 Rust 에 있고 정본과 같다(Python 원본 패리티 골든이 있으면 함께 적음) |
| `IMPLEMENTED` | 이 작업에서 구현했다(근거 골든을 적음) |
| `NOT_READY` | 정본이 값·조건·입력을 정의하지 않았거나 생산자/원천이 없어 구현하지 않았다 — 사유와 결정 주체를 적음 |
| `DIFFERENT` | Rust 가 정본과 다르게 동작하고, 이 작업에서 바꾸지 않았다 — 차이와 유지 이유를 적음 |
| `N/A` | Shadow 러너에 해당 없음(LIVE 전용 등) 또는 대상 패키지 없음 |

## 집계

| 상태 | 건수 |
|---|---|
| PRESENT | 67 |
| IMPLEMENTED | 9 (+ 측정 분류 1건 부분, 11.1) |
| NOT_READY | 7 |
| DIFFERENT (유지) | 6 |
| N/A | 4 |
| 합계 | 94 행 |

> 2026-10-04 갱신(`wk/pkg-pyramid-watch`, `STRATEGY.md` §4-1 J·K): 7.31(⑥.5 값 패키지 키)·7.32(집중관찰 구간)를 더했고 7.10·7.17 비고를 고쳤다. 새 행의 위치는 `S04_SWING_BREAKOUT@1.2.0`(관리 정책 `SWING_PM_V2`) 기준이며 1.0.0·1.1.0(`SWING_PM_V1`) lot 은 이전 행 그대로 관리된다.

`IMPLEMENTED` 9 = §4-1 J 피라미딩 패키지 키(7.31) · §4-1 K 집중관찰(7.32, 부분) · ① 선제손절(7.17) · ③ 종가확정 이탈(7.19) · US 계획 target 도달 전량청산(7.26) · §5-3 `vol_mult`(6.3) · `regime_mult`(6.4) · `overheat_mult`(6.5) · §6 참여율 ADV 분모 생산(6.8, 이전 `None`). ①·③ 은 구현했지만 각각 관측 단위·판정 창 끝에 레거시와의 차이를 비고에 남겼고, US target 단은 활성 팩토리가 target 을 두지 않아 운영에선 아직 발화 대상이 없다. 청산 분류 4종(`ANTICIPATORY_STOP`·`CLOSE_CONFIRM_BREAK`·`THESIS_INVALIDATED`·`TARGET_REACHED`)을 측정 표본에 넣었다(11.1).

---

## §4 시나리오

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 4.1 | 좌표 6축(entry·stop·target·invalidation·wait·expiry) 진입 전 확정 | §4 | `rust/stock-strategy/src/lifecycle/factory.rs:13-46` (`SWING_SCENARIO_FACTORY_V1`) · `rust/stock-domain/src/scenario.rs` `ScenarioCoordinates` | PRESENT | S04 target = `NONE`(trail mode, §4 "target 부재 허용") |
| 4.2 | 큐 적재 hard gate(entry+stop 필수) | §4 | `factory.rs:89-115` 거부 코드표 · `plan.rs:1621` "no price stop (HARD_GATE)" | PRESENT | |
| 4.3 | stop 소유 = 돌파 base_low, ATR widen-only | §4 · §6 | `factory.rs:30-31` (`floor − 0.4 ATR`, ≥ 1.0 ATR) | PRESENT | §6 0.4 ATR vs §7-1 0.5 ATR 은 4.9 참조 |
| 4.4 | 큐 TTL 5 거래일 | §4 | `factory.rs:157-159` `QUEUE_TTL_TRADING_DAYS` | PRESENT | |
| 4.5 | 추격 금지 cap BREAKOUT 3.0 · RECLAIM 1.5 · PULLBACK 1.0 % | §4 | `rust/stock-host/src/composition/plan.rs:367-418` `ChaseArchetype`/`chase_archetype` · S04 `chase_cap_pct = 3.0` | PRESENT | |
| 4.6 | 워치리스트 만료 = 논지 무효화 ∨ TTL | §4 | scan 후보 terminal(`CandidateTerminalReason`) · `factory.rs` expiry | PRESENT | |
| 4.7 | 워치리스트 만료 = 등급 C 강등 | §4 | — (`GRADE_DEMOTED` 어휘만 `stock-domain/src/candidate.rs:206`) | NOT_READY | 레거시 `decide_scenario_verdict` 의 grade = **conviction 등급**(13dc15eb `invalidation.py:194-221`·`order_loop.py:4359`)이고 그 판정도 큐 전이에 쓰이지 않았다(`plan/STR.md` STR-16 잔여). conviction 정의는 6.2 의 대표님 결정에 묶임 |
| 4.8 | rescue(장중 재산출 REJECTED 제외) | §4 | — | N/A | Rust 발견은 D1 검출기(`D1_BREAKOUT_DETECTORS_V1`)이고 장중 재산출 경로가 없다 |
| 4.9 | 초기 stop 버퍼: 사이저 구조 − 0.4 ATR vs §7-1 구조 하단 − 0.5 ATR | §6 · §7-1 | `factory.rs:31` (0.4 ATR) | DIFFERENT | 정본 스스로 "두 값 … 하나로(MEA-12)" 로 미결 표시. Rust = 레거시 `trade_plan.py:88-89` 의 0.4. 통일은 MEA-12 결정 |

## §5-1 게이트

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 5.1 | A1/A18 비상정지(kill) fail-safe: 부재=inactive, 판독불가=ACTIVE | §5-1 · §8 | `plan.rs:533-555` (`KillView::Engaged/Unreadable` → `SAFETY_DENY`) | PRESENT | |
| 5.2 | A2 데이터 신선도 · 15분 신규 진입 정지 | §5-1 · §8 | `plan.rs:1488-1492` (`ENTRY_BLOCK_TIER_NS`) · quote 나이 · capability gate | PRESENT | |
| 5.3 | A3 제안 무효(수량·가격 ≤ 0) | §5-1 | `plan.rs:1762` "below one share" 등 sizing 거부 | PRESENT | |
| 5.4 | A4 손절선 존재 | §5-1 | `plan.rs:1621` | PRESENT | ACC 는 정본대로 제외 |
| 5.5 | A5 중복 진입(보유·working BUY) | §5-1 | `plan.rs:1607-1610` | PRESENT | |
| 5.6 | 유동성 하한(유니버스) | §2 · §5-1 | 발견 유니버스(`derive_reference.rs`) · `derive.rs:262` 장중 누적 하한 | PRESENT | 장중 X-1 행 참조 |
| 5.7 | A6 보유 수 기본 무제한 | §5-1 | 상한 없음 | PRESENT | 정본 기본값 `None` 과 같음 |
| 5.8 | A7 총 노출 | §5-1 | arbitration 현금·노출(`stock-position/src/arbitration.rs`) | PRESENT | |
| 5.9 | A8 일손실 · A9 누적 DD · A13 heat — 차단 폐지(표시만) | §5-1 · §8 | 러너에 차단·감쇠 경로 없음 | PRESENT | 표시 계약은 UI/MEA-14 소관 |
| 5.10 | A10 자본값 정체 | §5-1 | Shadow 자본 = host 원장(`CapitalView`), 외부 equity 원천 없음 | N/A | LIVE(토스 NAV) 경로의 게이트 |
| 5.11 | A11 공시 하드블록(90일 block 5종, 판정 불가 = 진입 보류) | §5-1 · §7-1 ⑤ | `rust/stock-host/src/composition/disclosure.rs:90` `entry_gate` · `plan.rs:1630-1638` | PRESENT | US = 정본에 RISK_ONLY 원천 없음 → `NotApplicable` |
| 5.12 | A12 청산 여유 · A14 매매 팔 · A16 종목 상태 · A17 dirty · A19/A20 US | §5-1 | 실행 모드 핸드오프(plan gate 0) · capability `DATA_NOT_READY` · 유니버스 상태 제외 · preflight(`stock-execution/src/preflight.rs`) | PRESENT | A-번호 ↔ 레거시 enum 대응표가 저장소에 없어 정본의 명칭으로 대조. A16 은 발견 유니버스의 상태 제외로만 확인 |
| 5.13 | A15 세션 창(신규 진입 = 정규장) | §5-1 | `plan.rs:1587` `SessionState::Regular` | PRESENT | |
| 5.14 | RR < 1.5 차단, 1.5~3.0 ×0.5, ≥ 3.0 ×1.0, target 없음 ×1.0 | §5-1 B | `plan.rs:1734-1753` · 스타터 `:2712` (정수 정확 비교) | PRESENT | |
| 5.15 | X-1 발화 틱 RVOL ≥ 2.0 · 장중 누적 거래대금 ≥ 하한(KR 50억 고정, US 1,000만 USD) | §5-1 | S04 `can_trigger`(`strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml:152`) · `derive.rs:112-120,262` | PRESENT | |
| 5.16 | X-3 VI 발동/재개 60초 보류(KR) | §5-1 | `rust/stock-host/src/composition/vi.rs:70` · plan gate 3 · `manage.rs` `add_gate` | PRESENT | |
| 5.17 | RVOL tri-band(CONFIRMED / SOFT_ZONE+level_respect / WEAK) · NA ≠ PASS | §5-1 | S04 `can_arm` (`strategy.toml:151`) · `SESSION.ACTIVITY` `rvol_band` | PRESENT | |
| 5.18 | 미상 시총 tier 의 활성화 행(spread 25 bp · VWAP 확장 22 %) — tier 표 | §5-1 | `plan.rs:348` `MAX_SPREAD_BP = 50` (평탄) | DIFFERENT | 레거시 `activation/conditions.py:62-77` 은 tier 별 spread(mega 25·large 30·mid 40·small/micro 50·미상 25 bp). Rust 는 `WAVE2_CONTRACT` §6 이 채택한 50 bp 단일. 미상 tier 가 레거시보다 느슨. 시총 tier 입력(`derive_reference.rs` market_cap)은 있으나 채택 계약 변경 = 대표님/lead 결정 |
| 5.19 | 추격 강등 4축(상방 VI 최근 · 점심 11:30~13:00 돌파 · 발화 RR < 2.0 · 상한가 5 % 이내) → IMMEDIATE→QUEUE | §5-1 | — | DIFFERENT | Rust 진입은 트리거 봉 종가 확인 후 `trigger × (1+cap)` 지정가 DAY 1종(`plan.rs` `size`). IMMEDIATE/QUEUE/wait_trip 의도 구분·다일 resting QUEUE 가 없다. 리테스트 진입 도입은 "새 entry policy/version 과 연구 결과 필요"(`plan/STR.md` §3 인수 기준) — 별도 슬라이스·결정 |
| 5.20 | 돌파 기하: 트리거~×1.03 IMMEDIATE, +0.5 % wait_trip, 그 위 QUEUE(limit=트리거) | §5-1 | `plan.rs` chase limit(= cap 지정가) | DIFFERENT | cap 위에서 발화하면 Rust 는 cap 에 DAY 지정가를 걸고(체결 안 되면 당일 소멸), 레거시는 트리거에 QUEUE. 5.19 와 같은 결정 |
| 5.21 | 눌림 기하(지지존 상단 앵커, band 1 % resting, chase 3 % QUEUE) | §5-1 | 사다리 leg 의 band 만(`manage.rs:530` `LEG_ARMING_BAND_BP`) | N/A | 활성 패키지에 눌림 플레이북 없음(S04 만) |

## §5-2 스타터 + 사다리

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 5.22 | 스타터: 등급 A ∧ 소스(HIDDEN_GEM·SWING_QUALITY/SEPA/MEGA) ∧ 비과열 → 1R 의 1/3 | §5-2 | `rust/stock-strategy/src/swing_ladder.rs:322` `decide_starter` · `:451` `plan_starter_ladder` · `plan.rs:2648` `size_starter` | PRESENT | `swing_ladder.rs` 문서 "Where this differs from Python" — 정본 우선(A 만) |
| 5.23 | 본 진입(leg 1) = 트리거 도달, 1R 잔여 | §5-2 | `swing_ladder.rs:515` `main_leg_qty` · `manage.rs:6338` `main_step` | PRESENT | |
| 5.24 | 2·3차 resting LIMIT · 가격 하강 · 수량 비증가 · 단일 stop · 총 1R · 갭 관통 = 체결 발명 없이 폐기 | §5-2 | `swing_ladder.rs:170` `place_ladder` · `manage.rs:6242` `ladder_step` | PRESENT | |
| 5.25 | MAX_TRANCHES = 3 | §5-2 | `swing_ladder.rs:84` | PRESENT | |
| 5.26 | 스타터 후 시나리오 무효화 → 스타터도 같은 stop 청산 | §5-2 | `manage.rs:6456` `candidate_closed_step` · `:6496` `retry_invalidation_exit` | PRESENT | |
| 5.27 | 추격 강등 돌파 후보의 M-5 리테스트 2-leg 사다리 | §5-2 | — | DIFFERENT | 5.19(강등 없음)에 종속 |
| 5.28 | 2·3차 예약금 CONDITIONAL_CLAIM → 제출 직전 HARD_RESERVED | §6 | `manage.rs` 모듈 문서 "Starter lots" · `PositionState::conditional_claim` | PRESENT | |

## §5-3 · §6 사이징

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 6.1 | 1R = 0.5 % 계좌자본 | §6 | `NAV_RISK_0P5PCT_V1` (`plan.rs` `RISK_BUDGETS`) | PRESENT | |
| 6.2 | `grade_mult` = conviction 등급 A 1.5 / B 1.0 / C 0.5 | §3-3 · §5-3 · §6 | `plan.rs:635` `context_axes` (`grade_mult: None` = 1.0) | NOT_READY | **대표님 결정**: 정본 §3-3 은 6축(confluence·rvol·trend·sector·extension ±·playbook)이라 쓰고, 정본이 가리키는 코드(13dc15eb `entry/conviction.py`)는 safety-audit S2 이후 3축(playbook_tier 0/+1/+2 · rvol +1 · extension −1, A ≥ 3 · B ≥ 1)이다. 어느 쪽인지 정본이 정하지 않았다 |
| 6.3 | `vol_mult = clamp(12 % / 실현 연변동성, 0.5, 1.5)` | §5-3 · §6 | `plan.rs:635-690` `context_axes` · 입력 `forecast_inputs.rs:115` `realized_vol_annual_pct` · `runner.rs:4155` `sizing_context` | IMPLEMENTED | 레거시 입력 = KOSPI 지수의 20일 실현변동성(`kospi_realized_vol_pct`, `kospi_regime.py`). 골든: `tests/forecast_inputs.rs` `the_manage_regime_matches_the_legacy_kospi_feed`(14 케이스 비트 일치) · `tests/plan.rs` `the_vol_regime_and_overheat_axes_size_by_hand`. US = 정의된 지수 없음 → 1.0 |
| 6.4 | `regime_mult`: BREAKOUT bear 0.6 · sideways 0.8, 그 외 bear 0.8 · sideways 0.9, 하한 0.5 | §3-4 · §5-3 | 같은 곳 · 라벨 = `stock-data/src/regime.rs:809` `compute_trend_state`(KOSPI) · archetype = Family(`chase_archetype`) | IMPLEMENTED | 레거시는 KOSDAQ 종목에 KOSDAQ 지수 레짐(피드 있을 때)을 썼다 — Rust 는 KOSDAQ 지수 D1 원천이 없어 레거시의 피드 부재 폴백(KOSPI)과 같다(아래 6.13). US = 1.0 |
| 6.5 | `overheat_mult`: RSI 70 이하 1.0 → 85 에서 0.6 선형 | §5-3 [코드] | 같은 곳 · 입력 `forecast_inputs.rs:296` `indicator_rsi`(레거시 지표 피드의 일봉 Wilder RSI14, 80일 창) | IMPLEMENTED | 양 시장(종목 RSI 는 시장 무관). 골든: `tests/plan.rs` 위 테스트 · RSI 창은 `manage_grid_parity` forecast 패리티와 같은 함수 |
| 6.6 | `rr_mult` · clamp 0.25~2.0 · 곱수 0 불가 | §5-3 | `plan.rs:1734-1758` | PRESENT | 곱은 `round(product × 10⁶)` ppm × rr — 레거시 float 대비 ±0.5 ppm |
| 6.7 | dd · loss_streak · market_band 축 없음(폐지) | §5-3 · §8 | 체인에 없음 | PRESENT | |
| 6.8 | 참여율: 주문 notional ≤ ADV × 1 % | §6 | `plan.rs:1770` clip · ADV 생산 `forecast_inputs.rs:315` `indicator_adv` · `runner.rs:4192` `adv_turnover` | IMPLEMENTED | 이전엔 러너가 ADV 를 `None`(clip 미적용)으로 넘겼다. 이제 레거시 `_avg_turnover_krw` = `average_daily_turnover(지표 baseline, 20)`(공식 거래대금 우선, 없으면 종가×거래량). 진입·스타터·⑥.5 추가에 공급. 골든: `tests/manage.rs` `the_participation_denominator_is_the_legacy_twenty_session_average` · 커널은 `stock-data/tests/golden_risk_sizer.rs` 패리티 |
| 6.9 | notional 캡 20 % | §6 | `plan.rs:354` `NOTIONAL_CAP_PPM` | PRESENT | |
| 6.10 | 1주 미만 = 무진입 | §5-3 | `plan.rs:1762` | PRESENT | |
| 6.11 | stop 폭 상한 SWING 8 % (STOP_TOO_WIDE) | §6 | `plan.rs:341` `MAX_STOP_WIDTH_BP` | PRESENT | |
| 6.12 | heat 6 % · 상관 25 % · 섹터 40 % = 경고선(차단 아님) | §6 · §8 | 러너 차단 없음 · `PlanPolicy::v1` 섹터 ceiling 비구속 | PRESENT | 표시는 MEA-14 |
| 6.13 | 레짐의 보드 라우팅(KOSDAQ 종목 = KOSDAQ 지수) | §3-4 [코드] | — | NOT_READY | KOSDAQ 지수 D1 이 `benchmarks.v1.json` 에 없다(KR = KOSPI 하나). 데이터 항목(DAT) — 원천이 생기면 `sizing_context` 에 보드 선택만 추가 |
| 6.14 | ACCUMULATE 사이징(목표비중·12분할·grade×regime) | §7-2 | `plan.rs:1842` `size_tranche_one` → `ACCUMULATE_UNMANAGED` 거부 | NOT_READY | STR-23 대표님 결정 4건 + ACC 관리 경로 부재. tranche 의 regime 곱수도 그때 |
| 6.15 | Kelly 미채택 | §6 | 없음 | PRESENT | |

## §7-1 SWING 관리 — 분기 우선순위

`STRATEGY.md` §7-1 순서 = `rust/stock-host/src/composition/manage.rs:554` `LATTICE_ORDER` = 패키지 `STRUCTURE_FIRST_V1` `priority_order`(불일치 패키지는 `PACKAGE_UNREADABLE`). 격자 = `rust/stock-position/src/policies/mod.rs:718` `walk`.

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 7.1 | ① EXITED | §7-1 | `policies/mod.rs:629-658` `inputs` · `manage.rs` bar/mark 단계 phase 검사 | PRESENT | |
| 7.2 | ② 데이터 불량 → HOLD | §7-1 | `policies/mod.rs:1015` `actionable` · `manage.rs` `DATA_NOT_ACTIONABLE` | PRESENT | |
| 7.3 | ③ 가격 ≤ stop → FULL_EXIT(보호) | §7-1 | `policies/mod.rs:719` · `manage.rs:5693` `mark_step` · `:3791` PM_PROTECTION 폴백 | PRESENT | kill·A11·VI·draining 이 막지 않음 |
| 7.4 | ③.4 giveback: MFE ≥ 1.0R 후 40 % 반납 | §7-1 | `policies/giveback.rs:53` · `mod.rs:729` | PRESENT | 패리티 `stock-position/tests/fixtures/policy_parity.json` |
| 7.5 | ③.42 역신호 | §7-1 | `giveback.rs:114` · `mod.rs:746` · forecast `manage.rs:5250` | PRESENT | `manage_grid_parity.json` |
| 7.6 | ③.43 구조 트레일(본절 1순위) | §7-1 | `trail.rs:136` · `mod.rs:778` | PRESENT | |
| 7.7 | ③.5 본절 arm 폴백 MFE ≥ 0.75R(0.35R 폐지) | §7-1 | `breakeven.rs:116` · `mod.rs:800` | PRESENT | 정본대로 "유효 구조 0개일 때만" |
| 7.8 | ④ TP1 · ⑤ TP2 | §7-1 · §3-2b | `take_profit.rs:75,101` · `mod.rs:823,840` | PRESENT | S04 패키지 값 = §3-2b S04 행(1.0R·25 % / 3.0R·33 % / trail 2.0R·chandelier 3.0). §7-1 표의 40 %/50 %/1.0R 은 공통 격자 기본(`StrategyParams::canonical`)이고 플레이북 행이 우선 |
| 7.9 | ⑥ 트레일: max(고정 R, 고점 − 3 ATR, 확정 스윙저 − 0.3 ATR) raise-only | §7-1 | `trail.rs:80` · `mod.rs:873` · defer `trail.rs:201` | PRESENT | |
| 7.10 | ⑥.5 피라미딩(MFE ≥ 1R · 최대 3 · ×0.5 · conviction lean · stop = new_avg − 1R/new_qty · 미체결 leg 회수 먼저) | §7-1 | `pyramid.rs:185` · `manage.rs:6621` `pyramid_step` · reducer `stock-position/src/reducer.rs:1592-1606` | PRESENT | KR 만(`manage.rs:5493`, §7-1 US 관리 off). 값(arm 1.0R·최대 3·×0.5·conviction 1.2)의 출처 = `SWING_PM_V1` 핀이면 §7-1 리터럴(`PyramidParams::canonical`), `SWING_PM_V2` 핀(S04 1.2.0)이면 패키지 키 — 7.31 |
| 7.11 | ⑥.6 재시나리오 | §7-1 | `policies/mod.rs:117` `RESCENARIO_NOT_READY` | NOT_READY | 정본이 이름만 두고 트리거·입력·효과를 정의하지 않음 |
| 7.12 | ⑦ 보유 상한 60거래일 | §7-1 | `mod.rs:909` · `manage.rs:3066` `trading_days_between` | PRESENT | §7-3 승격 판정 입력 부재 → 정본 서술대로 "승격 미충족"으로 청산. ACCUMULATE 제외 |
| 7.13 | ⑧ time-stop 5봉 정체 ∧ MFE < 0.5R | §7-1 | `time_stop.rs:51` · `mod.rs:924` · `bars_held` = 보유 중 관측한 거래 세션 수 | PRESENT | "봉" = 세션(레거시 `seen_trading_dates`) |

## §7-1 표 행 · 조기청산 6종

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 7.14 | stop 불변식 raise-only · current < initial = 오류 | §7-1 | `stock-position/src/safety.rs:411-425` `Invariant::StopRaiseOnly` · `breakeven.rs:25` `raise_only` | PRESENT | |
| 7.15 | 당일 청산은 3경우뿐(EOD 강제청산 없음) | §7-1 | EOD flatten 경로 없음 | PRESENT | |
| 7.16 | 물타기 = 계획 사다리 외 금지 | §7-1 | `Invariant::PlannedLadderOnly` · `PyramidWhileLosing` | PRESENT | |
| 7.17 | 조기청산 ① 선제손절: 연속 3폴 관측가 < 구조 레벨 ∧ RVOL ≥ 1.5 | §7-1 | `manage.rs:5531-5568`(bar_step) · `:7359` `early_exit` · streak `:5486` · 상수 `ANTICIPATORY_CONFIRM_POLLS`/`ANTICIPATORY_RVOL_MIN` | IMPLEMENTED | 원본 13dc15eb `position/anticipatory_exit.py`(3 · 1.5). 격자가 청산·익절·주문을 내지 않은 봉(올림·추가만)에서 평가, 재량 `MARKET` 전량(`ANTICIPATORY_STOP`), kill·A11·VI 가 막지 않음, RVOL 미상 = HOLD. 골든: `tests/manage.rs` `the_anticipatory_stop_follows_the_python_close_by_close`(fixture `anticipatory_exit` 4 케이스) · `the_anticipatory_stop_ignores_the_entry_gates_and_waits_for_fresh_truth` · `no_frozen_level_no_anticipatory_stop`. **차이**: "폴" = 레거시 5초 KIS 폴(3폴 ≈ 15초)인데 러너엔 폴이 없어 관측 = 닫힌 트리거 봉(M15) 종가(3봉 = 45분, ad2f6d68 의 streak 정의). **대표님 결정 K(2026-10-04) → §4-1**: 단일 단위 선택이 아니라 근접 단계 관찰 — `SWING_PM_V2`(S04 1.2.0)에서 관측 단위·봉 수·RVOL 은 패키지 키(`anticipatory_observation_tf` = `entry.trigger_tf` 강제·`anticipatory_confirm_bars`·`anticipatory_rvol_min`, 초기값 M15·3·1.5 [U])이고 ① 은 **X(진입 동결 구조 레벨) 집중관찰 구간(X ± 0.3 ATR) 안의 종가만** 세고 그 안에서만 판정한다 — X 아래라도 구간 밖 종가는 streak 를 0 으로(7.32). 오늘의 M15×3 과의 차이 = X − 0.3 ATR 보다 깊은 종가가 더는 ① 을 채우지 않는다(그 깊이는 H·③ 의 몫), ATR 없는 lot 은 구간이 없어 ① 이 없다. `SWING_PM_V1` lot 은 이전 정의 그대로. 골든 `the_anticipatory_stop_counts_only_inside_the_invalidation_zone`(V1 = 3번째 종가 청산, V2 = 구간 밖 종가에서 리셋 후 3 종가 뒤 청산, 재시작 연속) |
| 7.18 | ② giveback | §7-1 | 7.4 | PRESENT | |
| 7.19 | 조기청산 ③ 종가확정 이탈: 15:20~15:30 종가 < 구조 하단 × (1 − 0.5 %) | §7-1 | `manage.rs:2482` `on_close_confirm` · `:7442` `close_confirm_window` · `:7454` `close_confirm_step` · `runner.rs:5509` `close_confirm` | IMPLEMENTED | 원본 13dc15eb `position/close_confirm_break.py` + `limit_reaper.decide_support_lost`(0.5). 창 = 달력의 종가 단일가(15:20) ~ 체결 가능(15:30), 기준가 = 같은 거래일의 최신 `OHLCV.S1` 체결가(공통 진실, 재시작 복원). 재량 `MARKET` 전량이 단일가에 들어가 종가 체결. 미체결 진입만 있는 lot 은 진입 취소. KR 만(US 창 정의 없음). 골든: `tests/manage.rs` `the_close_confirm_break_follows_the_python_in_the_closing_auction` · `…reads_today_and_retries_while_held` · `a_close_confirm_break_withdraws_an_unfilled_entry` · `a_restored_runtime_takes_the_same_close_confirm_exit` · `tests/forecast_inputs.rs` `the_close_confirm_judgement_is_the_legacy_support_lost_rule` · `tests/runner.rs` `the_close_confirm_break_sells_into_the_closing_auction_across_a_restart`. **차이**: 레거시 섀도는 15:30~15:40 에도 반사실 체결로 판정했으나 그 시각엔 주문이 체결될 수 없어 러너는 15:30 에서 닫는다 |
| 7.20 | ④ time-stop | §7-1 | 7.13 | PRESENT | |
| 7.21 | ⑤ 악재공시 즉시 전량청산(block 5종, 판정 불가 = 발동 안 함) | §7-1 | `manage.rs:2426` `on_disclosure` · `:7269` `disclosure_step` · `disclosure.rs:142` `exit_trigger` | PRESENT | 보호 청산(kill 무관). US = 원천 없음 |
| 7.22 | ⑥ 부분 손절 M-9(R 60 % 침투 시 잔량 50 % 1회) — **기본 OFF** | §7-1 | 없음 | PRESENT | 정본 기본값(OFF)과 같은 거동. 켜는 것은 A/B 후 대표님 결정 |
| 7.23 | attended 게이트(실자본 첫 ADD·news 청산·time-stop 관측) | §7-1 | — | N/A | 실자본(LIVE) 전용 |
| 7.24 | 세션 창 KR 09:00~15:40 / US REGULAR, 장외 합성 청산 금지 | §7-1 | `manage.rs:2903` `manage_window` · `:2916` `matching_window` | PRESENT | |
| 7.25 | US 관리: 같은 격자, 피라미딩·승격·재시나리오 off | §7-1 | `manage.rs:5493` (⑥.5 KR 만) | PRESENT | |
| 7.26 | US 고유 단: 계획 target 도달 → 잔량 전량 | §7-1 | `manage.rs:5499-5530` bar_step "§7-1 US 관리" 블록(격자 평가 직후, ③ stop 다음·나머지 앞) · `early_exit` (`TARGET_REACHED`, `ExitRequested{TAKE_PROFIT}`) | IMPLEMENTED | 원본 13dc15eb `execution/us_shadow_book.py:2213-2257` (stop → target → 위임 격자 → 세션 time-stop). 레거시는 target 가격 체결로 기록했고 러너는 재량 `MARKET` 전량. **현재 활성 S04 팩토리는 `target = NONE` 이라 운영에선 발화 대상이 없다**(target 을 선언한 시나리오에서만). 골든: `tests/manage.rs` `a_us_close_at_the_planned_target_sells_the_whole_lot_before_the_grid` · `the_us_target_exit_waits_for_fresh_truth_and_never_preempts_the_stop` · `a_kr_close_over_the_target_takes_the_ladder_not_the_us_rung` (US 하네스 = 센트·뉴욕 세션을 이번에 추가) |
| 7.27 | US 고유 단: 보유 **세션** 수 time-stop | §7-1 | `bars_held` = 세션 수(양 시장 공통) | PRESENT | |
| 7.31 | §4-1 J 피라미딩 파라미터 = 패키지 키(새 정책 버전·새 패키지 버전, 기존 lot 핀 유지, 리듀서 최대 3회 = 안전 상한) | §4-1 · §7-1 | 문법 `stock-strategy/src/policy_params.rs` `PositionGrammar::SwingV2`(`pyramid_arm_mfe_r`·`pyramid_max_adds` 1..=3·`pyramid_size_ratio` 0<v<1·`pyramid_conviction_min` 0<v≤3) · 정의 `registry/policy.rs` `SWING_PM_V2@1.0.0` · 패키지 `strategies/packages/S04_SWING_BREAKOUT/1.2.0`(position_policy 2.0.0) · 러너 `manage.rs` `swing_params`·`swing_watch`(conviction = forecast `add_thr`, ⑥ defer 도 같은 문턱 — Python `add_thr` 와 같음) | IMPLEMENTED | 값 = §7-1 리터럴 그대로라 거동 불변. 골든: `stock-strategy/tests/golden_pm_v2.rs`(1.0.0·1.1.0 package hash·fingerprint 고정, 1.2.0 = 1.1.0 + position_policy 만, 범위 경계, V1 본문의 V2 키 거부, 값 변경 = 새 fingerprint) · `stock-host/tests/manage.rs` `the_package_pyramid_values_reach_the_lattice` · `the_declared_conviction_threshold_gates_the_add`(1.2/1.5 추가, 1.6 무추가) · `a_lot_far_from_every_level_decides_what_the_v1_lot_decides` |
| 7.32 | §4-1 K 집중관찰 구간: 레벨(H·X·leg·TP rung·트리거·존 경계) ± 근접폭 진입 시 `FOCUS_ENTER`, 문제 없으면 `FOCUS_EXIT` 만, ① 은 X 구간 안에서만 | §4-1 | 커널 `stock-position/src/policies/focus.rs` · 러너 `manage.rs` "Focus"(`focus_levels`·`observe_focus`·`in_invalidation_zone`, mark_step·bar_step) · 출력 `ManageOutput::Focus` → `TickReport::focus` · sidecar `focus`(빈 값 미기록) | IMPLEMENTED(부분) | 근접폭 = `focus_band_atr` × 진입 동결 D1 ATR(0.3 [U]), 양쪽 대칭·올림. 체결 틱은 진입만, 닫힌 트리거 봉 종가가 진입·이탈(경계 깜빡임 방지). 레벨: H = 현재 stop, X = 진입 동결 구조 레벨(S04 = 베이스 존 하단, STR-27 X 모델이 생산자를 대체할 자리), leg = PLANNED/WORKING 사다리, TP = 남은 다음 rung, 트리거 = 스타터 lot 의 계획 본진입. **NOT_READY 잔여**: 존 경계 레벨 생산자 없음(종류 자리만), leg·TP·트리거 근처의 "종류별 판단(상위 TF 조회)" 은 §4-1 이 규칙을 정의하지 않아 기록만(행동 없음), `FOCUS_ENTER/EXIT` 는 틱 리포트·sidecar 에만 있고 결정 테이프·내구 원장 행이 아니다(Shadow 측정 "집중관찰 진입 대비 행동률" 은 내구 기록 필요 — STR-27). ATR 없는 lot = 구간 없음. ③ 은 구간과 무관하게 매 체결 틱. 골든: `golden_focus.rs` 7 · `manage.rs` `a_print_enters_the_stop_zone_and_only_a_close_outside_leaves_it`(재시작 보존·V1 sidecar 불변) · `the_protective_stop_fires_on_a_mark_in_either_focus_state` · 7.17 골든 |

## §7-2 · §7-3 ACCUMULATE · 승격

| # | 규칙 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|
| 7.28 | ACC 편입·트랜치·재평가·청산 사유 ①~④ | `plan.rs:1842` 거부(`ACCUMULATE_UNMANAGED`) · `manage.rs` `NO_STOP_ACCUMULATE` | NOT_READY | STR-23 대표님 결정 4건(발견 규칙·승격 입력·W1 200봉·보유율 원천) |
| 7.29 | §7-3 승격(TP1 ∧ HIDDEN_GEM ≥ 3 ∧ 시장 방향) | `PROMOTION.SWING_TO_ACCUMULATE` 생산자 없음 | NOT_READY | 같은 결정 |
| 7.30 | 강등 금지·손실 중 승격 금지 | `stock-position/src/error.rs` `SleeveDowngrade`·`PromotionWhileLosing` | PRESENT | 불변식만 |

## §8 리스크·서킷

| # | 규칙 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|
| 8.1 | kill: 매 틱 재읽기, 해제 수동, 손실 자동 트립 없음 | runner gates(매 틱 `CapitalView.kill`) · 자동 트립 경로 없음 | PRESENT | |
| 8.2 | kill 시 미체결 BUY 전량 취소, 청산·보호 SELL 은 kill 밖 | `manage.rs:2344` `on_kill` · `:7095` `kill_step`(`KILL_RESTING_BUY`) | PRESENT | |
| 8.3 | 계좌별 스위치(교차 판독 없음) | 계좌별 `CapitalView` | PRESENT | |
| 8.4 | 시세 stale: 보유는 stale 틱에 HOLD · 5분 경고 · 15분 신규 진입·피라미딩 정지 · 30분 운영자 호출 | `stock-execution/src/preflight.rs:824-828,1596-1680` · `plan.rs:1488` · `manage.rs` `STALE_ESCALATION`(30분, 재량만) | PRESENT | 보호 청산은 무접촉 |
| 8.5 | entry pause(데스크 토글) | `plan.rs:546` paused | PRESENT | |
| 8.6 | 노출 거버너 = 매수 스로틀 전용(sell-down 없음) | arbitration | PRESENT | |
| 8.7 | 기능 저하: 관련 없는 포지션 자동청산 금지 | 청산은 lot 단위 사실로만 | PRESENT | |

## §10 비용 · §11 측정 (러너가 닿는 부분만)

| # | 규칙 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|
| 10.1 | 매도 세금·수수료·슬리피지 차감 | Shadow venue `FeeSchedule`(`stock-data/src/cost.rs` `KrCostModel::default_2026`) | PRESENT | 토스 실요율 [U] |
| 11.1 | `alpha_eligible` 측정 모집단(수동·미상 제외) | `rust/stock-host/src/surface_http/runtime/attribution/kernel.rs` `ExitClass::eligible` | IMPLEMENTED-부분 | 이번에 `ANTICIPATORY_STOP`·`CLOSE_CONFIRM_BREAK`·`THESIS_INVALIDATED`(§5-2 스타터 무효화 청산)를 `SIGNAL` 군, `TARGET_REACHED` 를 `PROFIT` 군 측정 대상으로 분류. 이전엔 `THESIS_INVALIDATED` 가 `UNKNOWN` 으로 떨어져 표본에서 빠졌다. 레거시 제외 사유 5종(RISK_GOVERNOR_FLATTEN 등)은 러너에 대응 청산이 없어 수동·미상만 남는다. IMPLEMENTED 6 은 매매 규칙만 센다 |
| 11.2 | 반사실 U5 갈래(D1 시뮬)의 청산 | `composition/counterfactual.rs` | DIFFERENT | 측정 도구 — 일봉 시뮬이라 ①(장중 봉 streak)·③(종가 단일가 직전 체결가)를 재현하지 않는다. 러너 매매 거동과 무관, U5 판독에 그 차이를 적어 둘 것 |

---

## 대표님 결정 대기 (이 표에서 나온 것)

1. **conviction 등급(6.2)** — 정본 §3-3 6축 vs 코드 3축. 정해지면 `grade_mult`(사이징)·워치리스트 C 강등 만료(4.7)·추격 강등의 등급 축이 같이 열린다.
2. ~~**① 관측 단위(7.17)**~~ — 대표님 결정 K(2026-10-04) → `STRATEGY.md` §4-1 집중관찰로 해소, S04 1.2.0 에 구현(7.17·7.32). 남은 [U] = 근접폭 0.3 ATR · M15 종가 3개 · RVOL 1.5(Shadow 표본으로 조정).
3. **추격 강등·IMMEDIATE/QUEUE·리테스트 사다리(5.19·5.20·5.27)** — 새 entry policy/version 과 연구 필요(`plan/STR.md` §3).
4. **활성화 spread tier 표(5.18)** — `WAVE2_CONTRACT` §6 의 50 bp 단일 vs 레거시 tier 표(미상 25 bp).
5. **초기 stop 버퍼 0.4 vs 0.5 ATR(4.9)** — MEA-12.
6. **US 사이징 레짐·변동성 지수(6.3·6.4)** — US 에 정의된 레짐 지수가 없다(SPY 를 §3-4 레짐에 쓸지).
7. **KOSDAQ 지수 원천(6.13)** — 데이터 수집 추가 여부.
8. **ACC 4건(STR-23)·⑥.6 재시나리오·M-9 활성화** — 기존 결정 대기 그대로.

## 안전 자기 점검 (이 작업의 변경)

- 새 BUY 경로 없음: ①·③·US target 은 SELL(또는 미체결 BUY 취소)만 낸다. 사이징 축은 기존 진입·스타터·⑥.5 경로의 수량만 줄이거나(0.25 하한) 늘린다(vol 최대 1.5, 클램프 2.0) — 진입 게이트·HARD_GATE 는 그대로이고 거부될 진입을 통과시키는 경로가 없다. ADV clip 은 수량을 줄이기만 한다.
- stop 을 내리는 경로 없음: ①·③·US target 은 stop 을 움직이지 않고(보류 시 `HoldPolicy` 로 가격만 공급), 기존 raise-only 불변식(`StopRaiseOnly`) 그대로.
- 보호 청산을 막는 경로 없음: ①·③·US target 은 재량 열의 게이트만 보며 kill·A11·VI·pause 를 읽지 않는다. ③ 의 미체결 진입 취소도 주문 게이트 없이 나간다. US target 은 같은 봉의 ③ stop 이 먼저다. 보호 청산(③ stop·폴백·⑤·사람 명령)은 이번 변경과 무관한 경로다.
