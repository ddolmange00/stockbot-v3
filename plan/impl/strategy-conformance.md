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
| `RETIRED` | 정본이 폐지한 규칙 — 판단 표가 발화하지 않는다. 폐지 근거와 커밋을 적음(코드의 사유 철자는 옛 행 읽기용으로만 남는다) |

## 집계

| 상태 | 건수 |
|---|---|
| PRESENT | 58 |
| IMPLEMENTED | 37 (+ 측정 분류 1건 부분, 11.1) |
| NOT_READY | 7 |
| DIFFERENT (유지) | 5 |
| N/A | 6 |
| RETIRED | 1 (7.26, 2026-10-15) |
| 합계 | 115 행 |

> 2026-10-06 갱신(STR-28, `a690c3d7`, 정본 §7 보유 시간·고정 익절 폐지): §7 구조 손절선 사다리 절(7.40~7.49)을 더했다 — IMPLEMENTED 8 · NOT_READY 2(7.46 과열 조임 = 측정에서 이득 없음, 7.48 익절 귀속). 7.28·7.29 는 ACC 경로 폐지로 N/A. 1.0.0~1.3.0 lot 은 7.1~7.32 그대로.

> 2026-10-05 갱신(`wk/runner-wiring-a`, 감사 `screeners-strategies.md` 1.3·1.15·1.17 · `desk-vs-runner.md`): 5.6·5.11·7.21 → IMPLEMENTED, 5.12(A16)·6.3~6.5·6.12 비고 갱신. 표에 행이 없는 것: §9 매크로 이벤트 창 다이얼(`plan.rs` `MacroDial` — 창 열림 = 1R 예산 ×0.5 · `macro_mult` 500000, 닫힘 = ×1.0 · `macro_mult` 1000000, 판정 불가 = ×1.0 · `macro_mult_not_ready` 각인, 판정 불가 때 적용값 = 대표님 결정 대기, `TARGET_WEIGHT` 미적용 — 골든 `tests/plan.rs` `the_macro_dial_halves_the_budget_while_a_window_is_open`) · §5-2 스타터의 지지 근거(`CAPITAL_DECISION` `supports_below`·`planned_rungs_main`·`planned_rungs_ladder`, 지지 없음 = `supports_absent_<no_key_levels|unreadable|none_below|unstated>`; V1 사다리가 지지 없음으로 거절한 스타터는 `STARTER_REFUSED` 사유 끝에 같은 표기 — 골든 `tests/invalidation_model.rs` `no_placeable_leg_is_a_third_now_and_two_thirds_at_the_trigger` · `tests/starter_ladder.rs` `no_support_below_means_no_starter_never_an_atr_invented_ladder`) · §3-3 검색식 입력 태그(DAT-24 `scrin_*`, 등급 규칙 v4 — US 공매도 FINRA 변형은 대표님 결정 대기로 미결) · 패키지 버전 전환 보고(`stockctl packages handover`, 정본 = NO_NEW 소진 후 재버전, 공존·명시 전환은 NOT_READY).

> 2026-10-04 갱신(`wk/us-x-fixed-instant`, §4-1 문구 9124998b): 4.19 를 고쳤다 — 4c8814bb 의 US X 판정(정규장 마지막 10분 매 체결가, `confirm_bars` = 1 이면 창 안 첫 이탈 체결가에서 확정)은 장중 터치 판정이라 결함이었다. 이제 정규장 종료 5분 전(조기 폐장일 포함, 세션 엔진 캘린더) 고정 시점 1회 판정, 판정할 체결가가 없으면 NOT_READY 기록. KR·1.0.0~1.2.0 불변, 계약(envelope·IPC·DB 스키마) 변경 없음 — sidecar 새 필드 `x_not_ready` 는 serde 기본값·빈 값 미기록.

> 2026-10-04 갱신(`wk/str27-fixes`, STR-27 안전 감사 M1~M8 + §4-1 문구 확정 079f0dab): 4.11·4.13·4.14·4.15·4.19·4.20 을 고쳤다 — EXIT_BY_AVG 결정은 lot 이 닫힐 때까지 유지(M1·M2·M3), 재무장은 진짜 `DAY` 만기·시나리오 유효·kill 이력 없음일 때만(M4·M5), leg 0개 = 스타터 1/3 + 본진입 2/3(M6), X 확정·H 터치 = 후보 `THESIS_INVALIDATED` 닫힘(M7), VI 연장 종가창은 1.3.0 lot 만(M8), US X 종가 확인(4.19 NOT_READY → IMPLEMENTED). 1.0.0~1.2.0 핀·동작 불변(M8·M7 음성 골든). 계약(envelope·IPC·DB 스키마) 변경 없음 — sidecar 새 필드는 serde 기본값·빈 값 미기록.

> 2026-10-04 갱신(`wk/str27-invalidation`, PLAN STR-27, `STRATEGY.md` §4-1 X·H 무효화 모델 = 대표님 결정 A·N): §4-1 절(4.10~4.20)을 더했고 4.3·4.9·5.14·5.24·5.26·6.11 을 IMPLEMENTED 로, 7.10·7.17·7.19·11.1 비고를 고쳤다. 새 행·IMPLEMENTED 는 `S04_SWING_BREAKOUT@1.3.0`(`SWING_PM_V3` · `SWING_SCENARIO_FACTORY_V2` · `SWING_INVALIDATION_LADDER_V1` · `INVALIDATION_HARD_STOP_V1`, 넷이 한 단위 — 하나만 핀하면 컴파일 거부) 기준이며 1.0.0~1.2.0 은 package hash·fingerprint 불변, 기존 lot 은 진입 시점 핀 그대로 관리된다. 시나리오 envelope·IPC·`runtime.sqlite` 스키마는 바꾸지 않았다(H = 기존 stop 좌표, X = 기존 `structure_floor`; sidecar 새 필드는 비어 있으면 기록하지 않음) — 계약 항목 등록·세대 변경 없음.

> 2026-10-04 갱신(`wk/pkg-pyramid-watch`, `STRATEGY.md` §4-1 J·K): 7.31(⑥.5 값 패키지 키)·7.32(집중관찰 구간)를 더했고 7.10·7.17 비고를 고쳤다. 새 행의 위치는 `S04_SWING_BREAKOUT@1.2.0`(관리 정책 `SWING_PM_V2`) 기준이며 1.0.0·1.1.0(`SWING_PM_V1`) lot 은 이전 행 그대로 관리된다.

`IMPLEMENTED` 9 = §4-1 J 피라미딩 패키지 키(7.31) · §4-1 K 집중관찰(7.32, 부분) · ① 선제손절(7.17) · ③ 종가확정 이탈(7.19) · US 계획 target 도달 전량청산(7.26) · §5-3 `vol_mult`(6.3) · `regime_mult`(6.4) · `overheat_mult`(6.5) · §6 참여율 ADV 분모 생산(6.8, 이전 `None`). ①·③ 은 구현했지만 각각 관측 단위·판정 창 끝에 레거시와의 차이를 비고에 남겼고, US target 단은 활성 팩토리가 target 을 두지 않아 운영에선 아직 발화 대상이 없다. 청산 분류 4종(`ANTICIPATORY_STOP`·`CLOSE_CONFIRM_BREAK`·`THESIS_INVALIDATED`·`TARGET_REACHED`)을 측정 표본에 넣었다(11.1).

---

## §4 시나리오

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 4.1 | 좌표 6축(entry·stop·target·invalidation·wait·expiry) 진입 전 확정 | §4 | `rust/stock-strategy/src/lifecycle/factory.rs:13-46` (`SWING_SCENARIO_FACTORY_V1`) · `rust/stock-domain/src/scenario.rs` `ScenarioCoordinates` | PRESENT | S04 target = `NONE`(trail mode, §4 "target 부재 허용") |
| 4.2 | 큐 적재 hard gate(entry+stop 필수) | §4 | `factory.rs:89-115` 거부 코드표 · `plan.rs:1621` "no price stop (HARD_GATE)" | PRESENT | |
| 4.3 | stop 소유 = 돌파 base_low, ATR widen-only | §4 · §6 | `factory.rs:30-31` (`floor − 0.4 ATR`, ≥ 1.0 ATR) | IMPLEMENTED | §6 0.4 ATR vs §7-1 0.5 ATR 은 4.9 참조 · **§4-1 (STR-27, `S04_SWING_BREAKOUT@1.3.0`)**: `SWING_SCENARIO_FACTORY_V2` (`stock-strategy/src/lifecycle/factory.rs` `swing_v2`) — X = 발견된 베이스 존 하단(`base_low` verdict `Found`), stop 좌표 = 하드 손절 H = X − `hard_stop_cushion_atr` × ATR(0.5 [U], 델타 올림·H 틱 내림), 0.4 ATR 버퍼·1.0 ATR floor 없음. 존 없음·너무 깊음 = `NO_INVALIDATION_STRUCTURE` → 후보 `STRUCTURE_LOST`(트리거 레벨·ATR 로 X 를 만들지 않음). 1.0.0~1.2.0 은 V1 그대로(pin 골든 불변). 골든: `stock-strategy/tests/golden_invalidation_model.rs` `x_is_the_base_zone_low_and_h_is_half_an_atr_under_it` · `no_structure_no_scenario` · `each_factory_refuses_the_other_pin_and_the_dispatcher_picks_by_pin` |
| 4.4 | 큐 TTL 5 거래일 | §4 | `factory.rs:157-159` `QUEUE_TTL_TRADING_DAYS` | PRESENT | |
| 4.5 | 추격 금지 cap BREAKOUT 3.0 · RECLAIM 1.5 · PULLBACK 1.0 % | §4 | `rust/stock-host/src/composition/plan.rs:367-418` `ChaseArchetype`/`chase_archetype` · S04 `chase_cap_pct = 3.0` | PRESENT | |
| 4.6 | 워치리스트 만료 = 논지 무효화 ∨ TTL | §4 | scan 후보 terminal(`CandidateTerminalReason`) · `factory.rs` expiry | PRESENT | |
| 4.7 | 워치리스트 만료 = 등급 C 강등 | §4 | — (`GRADE_DEMOTED` 어휘만 `stock-domain/src/candidate.rs:206`) | NOT_READY | 레거시 `decide_scenario_verdict` 의 grade = **conviction 등급**(13dc15eb `invalidation.py:194-221`·`order_loop.py:4359`)이고 그 판정도 큐 전이에 쓰이지 않았다(`plan/STR.md` STR-16 잔여). conviction 정의는 6.2 의 대표님 결정에 묶임 |
| 4.8 | rescue(장중 재산출 REJECTED 제외) | §4 | — | N/A | Rust 발견은 D1 검출기(`D1_BREAKOUT_DETECTORS_V1`)이고 장중 재산출 경로가 없다 |
| 4.9 | 초기 stop 버퍼: 사이저 구조 − 0.4 ATR vs §7-1 구조 하단 − 0.5 ATR | §6 · §7-1 | `factory.rs:31` (0.4 ATR) | IMPLEMENTED | 정본 스스로 "두 값 … 하나로(MEA-12)" 로 미결 표시. Rust = 레거시 `trade_plan.py:88-89` 의 0.4. 통일은 MEA-12 결정 · **§4-1 (1.3.0)**: 정본 개정으로 두 값 모두 폐기 대상 — 1.3.0 은 H = X − 패키지 쿠션(0.5 ATR [U])만 쓴다. 1.0.0~1.2.0 lot 은 0.4 그대로(MEA-12 통일 결정은 구 핀에만 남음) |

## §4-1 무효화 모델 · 손절 · 사다리 대역 (STR-27 인수 ①~⑨)

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 4.10 | 플레이북별 무효화선 X(S04 = 돌파한 베이스 존 하단), 구조 없으면 시나리오 미생성 | §4-1 X 표 | `stock-strategy/src/lifecycle/factory.rs` `swing_v2` · `swing_scenario`(핀 디스패치) · `stock-host` `discovery.rs` `compose` · `surface_http/scenario.rs`(`stop_basis` = `HARD_STOP`) | IMPLEMENTED | S04 만(다른 스윙 플레이북 패키지 없음 → 생길 때 같은 팩토리 계약). 4.3 골든 |
| 4.11 | ③ X 종가 확인 이탈 → EXIT_BY_AVG(평단 아래 손절 · 이상 익절/본절, 전량) | §4-1 확인 이탈 · EXIT_BY_AVG | `manage.rs` "Invalidation model" · `x_confirm_step` · `x_broken` · `exit_by_avg` · `retry_x_exit` · sidecar `x_confirm`·`x_exit` | IMPLEMENTED | KR 종가 단일가 창(15:20~완료)에서 거래일당 마지막 판정 1개, `invalidation_confirm_bars`(1 [U]) 연속, 버퍼 `invalidation_confirm_buffer_bps`(50 = 구 ③ 0.5 % [U]) — `price × 10⁴ < X × (10⁴ − bps)` 정수. 평단 아래 = `EXIT_BY_AVG_STOP_LOSS`(reducer `THESIS_INVALIDATED`), 이상 = `EXIT_BY_AVG_TAKE_PROFIT`(`TAKE_PROFIT`), 재량 `MARKET` 전량 — kill·A11·VI 무관, 다른 게이트에 보류되면 결정 유지·다음 체결가마다 재시도. **결정 유지(STR-27 M1·M2·M3)**: `x_exit` 는 lot 이 `CLOSED` 될 때까지 남는다 — 결정 순간 계획 본진입·leg 를 폐기하고, 청산 주문이 체결 없이 끝나 lot 이 `OPEN` 으로 돌아오면 다음 체결가에 다시 매도, 그동안 모든 신규 매수(leg·본진입·⑥.5)는 `SCENARIO_INVALIDATED` 로 보류. lot 동결(`LOT_CONTRADICTION`)·`UNKNOWN_RECOVERY` 중 확정돼도 결정은 기록되고 매도만 보류 → 해소 뒤 재시도. 미체결 lot 은 걸린 매수마다 취소 1회. 판정 불가 체결가(비actionable)는 `INVALIDATION_JUDGEMENT` + `DATA_NOT_ACTIONABLE` 보류로 남긴다. **판정 시점 근사(§4-1 확정 문구)**: KR = 종가 단일가 직전 마지막 체결가, VI 연장 시 연장 종료까지(4.20), US = 4.19. 근사 오차 기록: 판정 체결가(`XConfirm.price`)를 그날 D1 종가가 뷰에 들어온 첫 봉에서 실제 종가와 나란히 sidecar(`actual_close`)·테이프(PM 링크 `INVALIDATION_JUDGEMENT`, `x_judged_print`·`x_actual_close`·`x_close_gap_bp`)에 1회 기록 — **한계**: 판정으로 청산돼 닫힌 lot 은 다음 봉을 받지 않아 기록되지 않는다(청산 결정 링크의 체결가 사실 id 와 레이크 D1 종가로 사후 대조). 골든: `invalidation_model.rs` `an_x_close_break_under_the_average_is_the_stop_loss_exit`(9,751 미발화·9,750 발화) · `an_x_close_break_at_or_above_the_average_is_the_take_profit_exit` · `a_held_exit_by_average_is_tried_again_on_the_next_print` · `an_exit_that_ends_unfilled_keeps_the_scenario_invalidated`(M1) · `an_x_break_confirmed_under_unknown_truth_is_sent_once_it_resolves`(M2) · `a_decided_exit_blocks_the_main_entry_and_the_legs`(M3) · `a_closing_print_no_decision_may_read_is_held_and_said` · `the_judged_print_is_set_beside_the_actual_close` |
| 4.12 | H = X − 쿠션, 장중 H 터치 = 보호 청산, 1R 분모 = 계획 평단 − H, Σqᵢ(pᵢ−H) ≤ 1R(전 트랜치 체결 가정) | §4-1 H · 사다리 대역 | factory `swing_v2` · `swing_ladder.rs` `plan_invalidation_ladder` · `plan.rs` `size_starter_x` · `size`(X 모델 분기) · reducer `RiskBudgetFixed` | IMPLEMENTED | 보호 청산 = 기존 ③(stop = H) 그대로 — kill·A11·VI·pause 가 막지 않음. 1R 분모: 스타터 계획은 가중(3개 이하 균등, 4개 = 3:2:2:2 [U]) 계획 평단, 트리거 단일 진입은 지정가(= 계획 평단). 골든: `an_h_touch_is_protective_under_kill_a11_and_vi` · `the_starter_plan_sizes_every_tranche_at_the_planned_average`(98,900 ≤ 100,000) · `golden_invalidation_rearm.rs` `every_fill_sequence_stays_inside_one_r` |
| 4.13 | 사다리 leg 0개 → 스타터 거절 없이 스타터 1/3 + 본진입(트리거 확인) 2/3, 추격 금지 | §4-1 사다리 대역(079f0dab 확정) | `plan_invalidation_ladder`(leg 없으면 가중 1:2, 본진입도 없으면 스타터 단독으로 B' 의 1/3, 스타터가 0주면 나머지를 빼고 단독 1/3 재계산, 그래도 0주 = `NO_SHARES`) | IMPLEMENTED | STR-27 M6: 이전 구현(스타터가 1R 전부 즉시)은 확정 문구 "1R 전부를 스타터에 즉시 싣지 않는다"와 어긋나 고쳤다. 1.1.0 은 같은 경우 `NO_LADDER_STRUCTURE` 로 스타터 거절(불변). 골든: `invalidation_model.rs` `no_placeable_leg_is_a_third_now_and_two_thirds_at_the_trigger`(45 + 본진입 90 @10,500, 위험 99,000) · `golden_invalidation_model.rs` `no_placeable_leg_is_a_third_now_and_two_thirds_at_the_trigger`(9 + 19, 단독 14) · `a_budget_too_small_for_the_split_is_a_third_alone_and_none_is_no_plan` · `the_time_stop_does_not_count_while_legs_wait`(단일 lot 45주) |
| 4.14 | 미체결 DAY leg 재무장(X 유지 ∧ Horizon 안), 갭 관통 폐기 유지 | §4-1 사다리 대역 | reducer `PositionEvent::RungRearmed`(+ 불변식 예외는 그 이벤트에만) · `manage.rs` `rearm_legs`(cause `LADDER_REARM`) · LadderMemory `leg_sent_on`·`horizon_ns` | IMPLEMENTED | 대상 = `REAPED`·체결 0·주문 `CANCELLED` 이고 이 모듈이 취소를 요청하지 않았으며 **그 주문이 보낸 날의 세션 완료(`session_interval(D1).end_ns`, Shadow 의 DAY 만기 시각) 이후에 끝난** leg(= 진짜 DAY 만기, STR-27 M4 — 장중에 끝난 취소는 execd kill sweep·운영자·drain 취소로 보고 재무장 안 함; 끝난 시각 = sidecar `leg_ended_at`), 보낸 날보다 뒤 거래일. **시나리오 유효(STR-27 M5)**: EXIT_BY_AVG 미결정 ∧ 최근 종가 판정이 X 이탈 아님(`confirm_bars` > 1 의 확인 전 이탈 포함) ∧ 후보가 닫히지 않음(SUPERSEDED·EVIDENCE_STALE·GRADE_DEMOTED·만료·무효화 모두 → `rearm_off = SCENARIO_CLOSED`, REAPED leg 는 그대로 폐기 상태). **kill(§4-1 확정 문구)**: kill 이 한 번이라도 걸린 X 모델 lot 은 해제 뒤에도 재무장하지 않는다(`rearm_off = KILL`); 아직 안 보낸 계획 leg 는 kill 동안 보류였다가 해제 뒤 원래 계획대로 걸릴 수 있다(재무장 아님). 피라미딩 arm·청산이 회수한 leg, 일부 체결 leg 는 재무장 안 함(보수). Horizon = 시나리오 만료(진입 시 동결) 지나면 계획 leg 폐기. 골든: `an_unfilled_day_leg_is_re_armed_the_next_session_with_x_unchanged` · `a_leg_the_kill_withdrew_is_not_re_armed` · `a_leg_cancelled_during_the_session_is_not_re_armed`(M4) · `a_kill_released_never_re_arms_a_leg`(M4) · `a_closed_scenario_never_re_arms_a_leg`(M5) · `an_unconfirmed_x_break_holds_the_re_arm`(M5, 2종가 확인 패키지) · `past_the_horizon_the_planned_legs_are_discarded` · `golden_invalidation_rearm.rs` 3건 |
| 4.15 | 본진입 뒤에도 남은 leg 유지(회수 = 피라미딩 arm · 무효화 · kill) | §4-1 사다리 대역 · §7-1 | `manage.rs` `main_step`(X 모델은 `MAIN_WITHDRAWS_LEGS` 없음) · 전량 청산(보호 청산 포함) 회수 = `stock-position` `reducer.rs` `reduce_position` 꼬리 `emits_full_exit` → `reap_working_buys`(같은 transition, `manage.rs` `EXIT_WITHDRAWS_BUY`, 아직 거래소에 걸린 주문만 취소 요청 — 같은 스텝에 가격 순서로 먼저 체결된 leg 는 대상 아님) | IMPLEMENTED | 계획이 전 트랜치 동시 체결로 크기 잡혀 있어 1R 안. kill = 걸린 leg 취소(기존) + 그 lot 재무장 영구 제외(4.14), 아직 안 보낸 계획 leg 는 kill 동안 신규 위험 게이트에 보류(§4-1 확정 문구 "미송신 계획 leg 는 보류"). 무효화 = EXIT_BY_AVG 결정 순간 계획 본진입·leg 폐기(4.11), X 확정·H 터치 = 후보 닫힘(STR-27 M7: `CandidateMove::Invalidated` → 러너 `close_candidate(THESIS_INVALIDATED)`, 기존 쿨다운, 이미 닫힌 후보는 그대로 — 1.1.0 의 손절은 이전과 같이 후보를 닫지 않음). 골든: `golden_manage_host_prereq` `every_full_exit_withdraws_the_working_buys_and_a_take_profit_does_not` · `the_main_entry_keeps_the_remaining_legs` · `an_x_break_or_an_h_touch_invalidates_the_candidate`(M7) · `starter_ladder.rs` `a_v1_stop_exit_never_invalidates_the_candidate`(구 핀 음성) |
| 4.16 | 약화(무효화 아님): 돌파 후 트리거 아래 재진입 = `SCENARIO_WEAKENED` | §4-1 S04 행 · 약화 | `scan.rs` "Weakening" · `ScanOutput::Weakened` · `runner.rs` `TickReport::weakened` + 테이프 링크 | IMPLEMENTED | 정의 = 구 guard 와 같은 기하(`touched ∧ close < T × 0.995`)의 거짓→참 전이 봉(같은 에피소드 중복 없음). 기록 = 루트 `CANDIDATE_TRANSITION` 링크(시나리오 revision 객체 변경 없음 — revision 원장은 STR-21). 집중관찰 연결·warn 공시 약화는 미구현. 골든: `a_breakout_back_under_its_trigger_weakens_and_never_invalidates` |
| 4.17 | 사다리 leg 가 X 위에 대기 중이면 time-stop 미계수 | §4-1 시간 무효화 | `manage.rs` `note_session`·`legs_waiting` · sidecar `ladder_wait_sessions` · `manage_facts` `bars_held − wait` | IMPLEMENTED | 진입 세션 뒤 세션 중 leg(PLANNED/WORKING) 가 남아 있던 세션은 ⑧ 의 `bars_held` 에서 뺀다(forecast 의 보유 봉 수는 그대로). 골든: `the_time_stop_does_not_count_while_legs_wait`(대기 5세션 → 미발화, leg 없는 lot 은 6번째 세션 TIME_STOP) |
| 4.18 | 종목 성격(시총 tier·실현 변동성)으로 쿠션·확인 버퍼 스케일, STOP_TOO_WIDE tier 분리 | §4-1 종목 성격 · 손절 폭 상한 | — | NOT_READY | 정본이 스케일 규칙·값을 정하지 않음(“[U]”, “Shadow 거절 사유 표본 보고 정한다”). 현재 패키지 단일 값 |
| 4.19 | US lot 의 X 종가 확인 | §4-1 확인 이탈 · 판정 시점 근사(9124998b 확정: 정규장 종료 5분 전 **고정 시점 1회**) | `manage.rs` `close_confirm_window`(US = X 모델 lot 만) · `US_CLOSE_JUDGEMENT_LEAD_MINUTES` = 5 [U] · `us_judgement_minute` · `in_us_close_span` · `x_confirm_step`(US 거래일당 1회) · `x_judged_on` · `x_not_ready` · `ManageRuntime::on_close_unprinted` · sidecar `x_not_ready` · `runner.rs` `close_confirm`(KR·US 순회, US 는 `judges_invalidation` 패키지 lot 만, 체결가 없으면 `on_close_unprinted`) | IMPLEMENTED | 판정 시점 = 세션 엔진 캘린더의 그날 정규장 완료 − 5분(15:55 ET, 조기 폐장일 12:55 ET). 그 시점 이후 첫 러너 틱이 그때 알려진(PIT: `occurred`·`available` ≤ 틱, 같은 거래일) 최신 체결가 1개로 X × (1 − 버퍼) 판정 — 그날 판정(또는 NOT_READY)이 한 번 나면 그날 이후 체결가는 판정하지 않는다(장중 터치 판정 아님: 15:51 이탈 뒤 15:55 회복 = 무효화 없음, 15:55 이후 이탈도 그날은 판정 없음). `confirm_bars` 연속 충족이면 EXIT_BY_AVG 결정 → 남은 5분 안에 기존 재량 청산 주문(전량, 4.11 과 같은 경로·게이트)으로 매도, 보내지 못하면 결정 유지·재시도(M1·M2 그대로). **NOT_READY(조용한 통과 금지)**: 판정 시점에 판정할 체결가가 없으면 — 러너 뷰에 체결가 없음·가격 거부, 최신 체결가가 이전 거래일, 아직 알 수 없는 체결가, 비actionable 품질 — 그날을 sidecar `x_not_ready` 로 판정 완료 처리하고 `INVALIDATION_JUDGEMENT` 보류(`DATA_NOT_ACTIONABLE`, 증거 `X_CONFIRM_NOT_READY <날짜> <판정 시각> US: …`)를 1회 기록한다. 그날의 연속 종가 수(`XConfirm`)는 건드리지 않는다(모르는 종가 = 이탈도 회복도 아님). 근사 오차 기록(판정 체결가 vs 실제 D1 종가)은 4.11 그대로. KR(종가 단일가 직전 마지막 체결가, 1.3.0 VI 연장)은 불변 — `on_close_unprinted` 는 KR 에 아무것도 하지 않는다. 1.0.0~1.2.0 US lot 은 이전처럼 판정·NOT_READY 없음(§7-1 ③ 은 KR 만). **해석**: "고정 시점"의 실행 = 판정 시점 이후 첫 러너 틱(틱 간격만큼 늦을 수 있고, 그 사이 체결가가 들어오면 그 틱의 최신 체결가를 읽는다 — 진실 투영이 최신 1개만 보관해 판정 시점 정확 시각의 체결가를 따로 복원할 수 없음). 골든: `tests/manage.rs` `a_us_dip_that_recovers_by_the_instant_never_invalidates`(15:51 $144 미판정·15:55 $146 판정 비이탈·15:57 $144 미판정) · `a_us_break_at_the_instant_sells_before_the_close`(15:54:59 미판정·15:55 이탈 → 16:00 전 손절 매도, CANONICAL US 판정·NOT_READY 없음) · `a_us_early_close_is_judged_five_minutes_before_it`(조기 폐장 캘린더 fixture: 12:54:59 미판정·12:55 매도) · `a_us_instant_without_a_print_is_not_ready`(무체결가·전일 체결가·STALE = NOT_READY 1회, 그날 뒤 체결가 미판정, 다음 날 정상 판정, KR 무기록) — 앞 셋과 NOT_READY 골든은 수정을 되돌리면(5분 → 10분 창, 1회 판정 가드 제거) 실패함을 변이로 확인 |
| 4.20 | 종가 판정 창이 VI 연장 종가를 따른다 | §7-1 ③ · §4-1 | `manage.rs` `in_close_vi_span`·`closing_judgement`(`CLOSE_VI_EXTENSION_MINUTES` = 2 [U]) · `runner.rs` `close_confirm` | IMPLEMENTED | 원천 = 수집기 10초 VI 폴(`vi_state`, 15:30 이후 행은 `OUTSIDE_REGULAR` → 두 코드). 완료 시각 후 2분 동안 그 종목 VI 가 `ACTIVE` 면 판정·체결 창 유지 — **1.3.0(X 모델) lot 만**(STR-27 M8: 구 핀 1.0.0~1.2.0 의 ③ 은 이전과 같이 날짜 창 안에서만, 골든 `tests/manage.rs` `the_vi_extended_close_is_not_judged_for_the_older_pins`). **미확인**: Shadow 체결기(`execution/**`, 이 작업 범위 밖)가 15:30 이후 단일가 주문을 받는지 — 거절되면 EXIT_BY_AVG 결정은 남아 다음 체결가에 재시도. 골든: `the_closing_judgement_follows_a_vi_extended_close` |

## §5-1 게이트

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 5.1 | A1/A18 비상정지(kill) fail-safe: 부재=inactive, 판독불가=ACTIVE | §5-1 · §8 | `plan.rs:533-555` (`KillView::Engaged/Unreadable` → `SAFETY_DENY`) | PRESENT | |
| 5.2 | A2 데이터 신선도 · 15분 신규 진입 정지 | §5-1 · §8 | `plan.rs:1488-1492` (`ENTRY_BLOCK_TIER_NS`) · quote 나이 · capability gate | PRESENT | |
| 5.3 | A3 제안 무효(수량·가격 ≤ 0) | §5-1 | `plan.rs:1762` "below one share" 등 sizing 거부 | PRESENT | |
| 5.4 | A4 손절선 존재 | §5-1 | `plan.rs:1621` | PRESENT | ACC 는 정본대로 제외 |
| 5.5 | A5 중복 진입(보유·working BUY) | §5-1 | `plan.rs:1607-1610` | PRESENT | |
| 5.6 | 유동성 하한(유니버스) | §2 · §5-1 | KR 발견 신호의 §2 유니버스 게이트 `universe_gate.rs`(`runner.rs` `gate_kr_discoveries`) · 장중 누적 하한 = 5.15 | IMPLEMENTED | 2026-10-05 `wk/runner-wiring-a`(이전 PRESENT 는 코드 근거 없음 — 감사 1.15): 탐지 봉의 세션 L 기준 시총(KRX 일별 보드, 없으면 KIS 밸류 마스터) ≥ 1,000억 · L 의 공식 거래대금 ≥ L 의 재교정 하한(5.15 와 같은 규칙) · HARD 지정 없음(5.12 A16 과 같은 `kr_status`) — 미달은 사유와 함께, 판단 불가는 `NOT_READY` 로 제외(`TickReport.universe_excluded`·`SHADOW_RUNNER_TICK`), 통과 아님. 골든 `tests/runner_inputs.rs` `a_kr_discovery_must_belong_to_the_universe_or_says_why_not`. US(2026-10-05 `wk/us-universe`, 대표님 결정 — 135 종목 레거시 목록 대체): 규칙 하나 `stock_strategy::us_universe`(시총 $3억 · 20세션 평균 공식 거래대금 $10M, 세션 기준 평균, 무체결 표지 = 0, 봉·공식 값 없음 = `NOT_READY`)를 두 곳이 읽는다 — 월 판본 생성기(`stock-host` `us_universe` · bin `us-universe`: 상장 마스터 보통주 × NASDAQ/NYSE/AMEX × 두 하한, 후보 전부의 판정·수치 = 근거 Parquet, 판본 덮어쓰기 없음)와 러너 게이트(`us_universe_gate.rs` · `runner.rs` `gate_us_discoveries`: 탐지 세션의 두 하한, 제외 코드는 KR 과 같은 `BELOW_MARKET_CAP`·`BELOW_LIQUIDITY`·`NOT_READY`). 배포는 판본 폴더에서 다음 거래 세션에 유효한 판본을 읽고, 보유 lot 종목은 판본에서 빠져도 남긴다(`deploy.rs` `keep_held`, 종목마다 경고). 골든 `stock-strategy/tests/golden_us_universe.rs` · `stock-host/tests/us_universe.rs` · `tests/deploy.rs` `a_versions_folder_reads_the_version_valid_next_and_a_held_lot_stays`. 차이 1: 러너 게이트는 무체결 표지를 갖지 않아 그 세션을 미상(`NOT_READY`)으로 읽는다 — US 일봉 lake 에는 그 표지가 아직 없어(2026-06~10) 두 판독이 같다 |
| 5.7 | A6 보유 수 기본 무제한 | §5-1 | 상한 없음 | PRESENT | 정본 기본값 `None` 과 같음 |
| 5.8 | A7 총 노출 | §5-1 | arbitration 현금·노출(`stock-position/src/arbitration.rs`) | PRESENT | |
| 5.9 | A8 일손실 · A9 누적 DD · A13 heat — 차단 폐지(표시만) | §5-1 · §8 | 러너에 차단·감쇠 경로 없음 | PRESENT | 표시 계약은 UI/MEA-14 소관 |
| 5.10 | A10 자본값 정체 | §5-1 | Shadow 자본 = host 원장(`CapitalView`), 외부 equity 원천 없음 | N/A | LIVE(토스 NAV) 경로의 게이트 |
| 5.11 | A11 공시 하드블록(90일 block 5종, 판정 불가 = 진입 보류) | §5-1 · §7-1 ⑤ | `rust/stock-host/src/composition/disclosure.rs` `entry_gate` · `plan.rs` gate 3 · 피라미딩 add(`runner.rs` add_blocks) | IMPLEMENTED | US = 정본에 RISK_ONLY 원천 없음 → `NotApplicable`(미장 8-K = 결정 F). 2026-10-05: 300초 폴(`dart_list_poll`, `runner_inputs.rs`) 이 본 block 공시는 수신 시각(+입장 지연 [U]) 부터 같은 세션에 차단 — 날짜 피드 스냅샷이 없어도. 폴 무음은 "clear" 증명이 아님(창 커버리지는 날짜 피드). 골든 `golden_disclosure`(커널) · `tests/runner_inputs.rs` `a_polled_block_filing_blocks_new_risk_the_same_session` |
| 5.12 | A12 청산 여유 · A14 매매 팔 · A16 종목 상태 · A17 dirty · A19/A20 US | §5-1 | 실행 모드 핸드오프(plan gate 0) · capability `DATA_NOT_READY` · A16 = `plan.rs` gate 3 `DesignationGate` · preflight(`stock-execution/src/preflight.rs`) | PRESENT | A-번호 ↔ 레거시 enum 대응표가 저장소에 없어 정본의 명칭으로 대조. **A16 2026-10-05 IMPLEMENTED**(이전 "발견 유니버스의 상태 제외"는 코드 근거 없음): 당일 `kr_status` 관측(07:40 장전 전 종목 + 장중 15분 HOT, `runner_inputs.rs`)의 HARD 지정(관리·투자위험·경고·거래정지·정리매매) = `SAFETY_DENY` `DESIGNATION_BLOCK`, 판정 불가(당일 관측 없음·칸 결손·표 밖 코드) = `DATA_NOT_READY` `DESIGNATION_UNKNOWN`, replay 무관측 = `designation_unobserved` 각인 후 통과(VI·spread 와 같은 규칙), 피라미딩 add 동일, 청산 무관. 골든 `tests/plan.rs` `the_designation_hard_gate_refuses_new_risk` · `tests/runner_inputs.rs` `the_designation_is_the_observation_of_the_date_once_admitted`. US = 지정 원천 없음 → `NotApplicable`(정본 "동일" — 원천 결정 대기) |
| 5.13 | A15 세션 창(신규 진입 = 정규장) | §5-1 | `plan.rs:1587` `SessionState::Regular` | PRESENT | |
| 5.14 | RR < 1.5 차단, 1.5~3.0 ×0.5, ≥ 3.0 ×1.0, target 없음 ×1.0 | §5-1 B | `plan.rs:1734-1753` · 스타터 `:2712` (정수 정확 비교) | IMPLEMENTED | **§4-1 (1.3.0)**: floor 차단 폐지 — RR 은 곱수로만. 단일 진입은 지정가가 계획 평단, 스타터 계획은 `plan_invalidation_ladder` 계획 평단 기준 `(target − avg)/(avg − H)` < 3 이면 ×0.5(1.5 미만도 ×0.5 — 정본이 floor 폐지만 정하고 1.5 미만 구간 값은 정하지 않음 [U]). S04 는 target 없음 → ×1.0. 골든: `stock-host/tests/invalidation_model.rs` `the_trigger_entry_is_sized_on_h_without_a_reward_risk_floor`(RR 1.0 → ×0.5, 45주). 구 핀은 floor 유지 |
| 5.15 | X-1 발화 틱 RVOL ≥ 2.0 · 장중 누적 거래대금 ≥ 하한 | §5-1 | S04 `can_trigger`(`strategies/packages/S04_SWING_BREAKOUT/1.1.0/strategy.toml:152`) · `derive.rs` `SessionInputs`·`Derivation::set_session_inputs` · `regular_sessions.rs` · `stock_strategy::x1_floor` · `runner.rs` `ensure_session_inputs` | IMPLEMENTED | 2026-10-05 `wk/volume-basis-wiring`(리드 결정, `docs/research/2026-10-05-volume-basis-consumers.md` 1·2·4): 분자와 분모가 같은 기준 — 같은 원천·정규장·경매 제외. 지난 세션 분봉(lake M1, 장 마감 뒤 완결 세대만)을 라이브 `SessionAccumulator` 그대로 합산해 KR 15:30 단일가·US 16:00 크로스가 분자처럼 빠진다. RVOL 분모 = 종목의 최근 20개 알려진 세션(60세션 안) 정규장 거래량 평균, 레거시 선형 페이스(390분)·임계 1.5/1.2/2.0 유지, 부족하면 `tick_rvol` 없음·`rvol_baseline_basis = regular_basis_not_ready`(가드는 판정 불가 — 거짓 아님). X-1 하한 = KR: §2 재교정 규칙(0.6513 분위·[10억, 50억])을 시총적격 코호트의 정규장 거래대금(분봉 합)에 적용, 유니버스와 같은 월 앵커, 사용 가능 단면 10 미만 = NOT_READY(고정 50억 없음) · US: 1,000만 USD × 종목의 정규장 **거래량** 비중(거래소 체결 정규장 분봉 거래량 합 — 16:00 크로스 제외 — ÷ 통합 일봉 거래량) 최근 20세션 중앙값, `regular_volume_share_of_threshold`, 10 미만 = NOT_READY(리드 결정 2026-10-05: 실 lake 실측에서 US 분봉 거래대금은 한 분만 신뢰 못 해도 그날이 모름이라 종목-일의 22~37% 만 있음, 거래량은 늘 있음). 종목·세션마다 한 번 정해 그 세션 동안 유지한다. 장부는 날짜마다 진행 중 세션의 개장 시점에 CURRENT 였던 세대를 읽는다(세션 밖이면 읽는 시각) — 개장 뒤 재수집(`--revise`)은 다음 세션부터, lake 가 회수한 세대는 캐시에서 — 그래서 재시작의 저널 재생이 연속 실행과 같은 값을 정한다(골든 `tests/runner.rs` `a_restart_after_an_after_open_recollect_measures_the_session_as_the_run_did`). 읽은 날짜는 상태 디렉터리의 캐시(`regular_sessions_<시장>.arrow`, Arrow IPC, (날짜, 세대) 키, 규칙(`stock_data::intraday::REGULAR_SESSION_TOTALS_RULE` — 집계가 바뀌면 올림)·시장·내용 SHA-256 — 하나라도 다르면 믿지 않고 lake 에서 다시 읽음)에 두어 부팅은 새 날만 읽는다. 파생 체크포인트 `intraday_derivation.v3` 가 입력을 싣지만 러너는 이 체크포인트로 복구하지 않는다. 증거 `TickReport.x1_floors`·`session_inputs`·`regular_sessions`(`SHADOW_RUNNER_TICK`). §2 유니버스 하한(발견 게이트, 공식 하루 전체)은 그대로(`liquidity_floors`). 이전(2026-10-04): X-1 하한 = 유니버스 하한 재사용(애프터마켓·단일가·US 장외 포함 기준 — 불일치). 골든 `golden_intraday` `a_finished_sessions_totals_count_what_the_live_accumulation_counts` · `golden_x1_floor` 4 · `tests/regular_sessions.rs` 9(개장 시점 세대·캐시·다른 규칙의 캐시·회수된 세대 포함) · `tests/derive.rs` `a_session_without_inputs_is_published_not_ready`·`session_activity_runs_on_each_markets_session_against_its_inputs`·`session_inputs_are_one_per_instrument_and_session_and_ride_the_checkpoint` |
| 5.16 | X-3 VI 발동/재개 60초 보류(KR) | §5-1 | `rust/stock-host/src/composition/vi.rs:70` · plan gate 3 · `manage.rs` `add_gate` | PRESENT | |
| 5.17 | RVOL tri-band(CONFIRMED / SOFT_ZONE+level_respect / WEAK) · NA ≠ PASS | §5-1 | S04 `can_arm` (`strategy.toml:151`) · `SESSION.ACTIVITY` `rvol_band` | PRESENT | |
| 5.18 | 미상 시총 tier 의 활성화 행(spread 25 bp · VWAP 확장 22 %) — tier 표 | §5-1 | `plan.rs:386` `MAX_SPREAD_BP = 50` (평탄) | DIFFERENT | 레거시 `activation/conditions.py:62-77` 은 tier 별 spread(mega 25·large 30·mid 40·small/micro 50·미상 25 bp). Rust 는 `WAVE2_CONTRACT` §6 이 채택한 50 bp 단일. 미상 tier 가 레거시보다 느슨. 시총 tier 입력(`derive_reference.rs` market_cap)은 있으나 채택 계약 변경 = 대표님/lead 결정 |
| 5.19 | 추격 강등 4축(상방 VI 최근 · 점심 11:30~13:00 돌파 · 발화 RR < 2.0 · 상한가 5 % 이내) → IMMEDIATE→QUEUE | §5-1 | — | DIFFERENT | Rust 진입은 트리거 봉 종가 확인 후 `trigger × (1+cap)` 지정가 DAY 1종(`plan.rs` `size`). IMMEDIATE/QUEUE/wait_trip 의도 구분·다일 resting QUEUE 가 없다. 리테스트 진입 도입은 "새 entry policy/version 과 연구 결과 필요"(`plan/STR.md` §3 인수 기준) — 별도 슬라이스·결정 |
| 5.20 | 돌파 기하: 트리거~×1.03 IMMEDIATE, +0.5 % wait_trip, 그 위 QUEUE(limit=트리거) | §5-1 | `plan.rs` chase limit(= cap 지정가) | DIFFERENT | cap 위에서 발화하면 Rust 는 cap 에 DAY 지정가를 걸고(체결 안 되면 당일 소멸), 레거시는 트리거에 QUEUE. 5.19 와 같은 결정 |
| 5.21 | 눌림 기하(지지존 상단 앵커, band 1 % resting, chase 3 % QUEUE) | §5-1 | 사다리 leg 의 band 만(`manage.rs:530` `LEG_ARMING_BAND_BP`) | N/A | 활성 패키지에 눌림 플레이북 없음(S04 만) |

## §5-2 스타터 + 사다리

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 5.22 | 스타터: 등급 A ∧ 소스(HIDDEN_GEM·SWING_QUALITY/SEPA/MEGA) ∧ 비과열 → 1R 의 1/3 | §5-2 | `rust/stock-strategy/src/swing_ladder.rs:322` `decide_starter` · `:451` `plan_starter_ladder` · `plan.rs:2963` `size_starter` | PRESENT | `swing_ladder.rs` 문서 "Where this differs from Python" — 정본 우선(A 만) |
| 5.23 | 본 진입(leg 1) = 트리거 도달, 1R 잔여 | §5-2 | `swing_ladder.rs:515` `main_leg_qty` · `manage.rs:6338` `main_step` | PRESENT | |
| 5.24 | 2·3차 resting LIMIT · 가격 하강 · 수량 비증가 · 단일 stop · 총 1R · 갭 관통 = 체결 발명 없이 폐기 | §5-2 | `swing_ladder.rs:170` `place_ladder` · `manage.rs:6242` `ladder_step` | IMPLEMENTED | **§4-1 (1.3.0, `SWING_INVALIDATION_LADDER_V1`)**: leg 는 X 초과·앵커 미만만(`place_ladder` leg1·leg2 를 틱 내림 후 X 이하 제외), 전 트랜치(스타터·본진입·leg) 체결 가정 계획 평단으로 Σqᵢ(pᵢ−H) ≤ 1R(가중 3:2:2:2 / 3개 이하 균등 [U]), 미체결 DAY leg 재무장(`RungRearmed`), 본진입 뒤 leg 유지, Horizon(시나리오 만료) 지나면 계획 leg 폐기, 갭 관통 폐기 유지. 골든: `golden_invalidation_model.rs` 사다리 6건 · `stock-position/tests/golden_invalidation_rearm.rs` 4건 · `invalidation_model.rs` `the_starter_plan_sizes_every_tranche_at_the_planned_average` · `an_unfilled_day_leg_is_re_armed_the_next_session_with_x_unchanged` · `the_main_entry_keeps_the_remaining_legs` · `past_the_horizon_the_planned_legs_are_discarded` |
| 5.25 | MAX_TRANCHES = 3 | §5-2 | `swing_ladder.rs:84` | PRESENT | |
| 5.26 | 스타터 후 시나리오 무효화 → 스타터도 같은 stop 청산 | §5-2 | `manage.rs:6456` `candidate_closed_step` · `:6496` `retry_invalidation_exit` | IMPLEMENTED | **§4-1 (1.3.0)**: `entry.invalidate` 없음 — 무효화 = X 종가 확인 이탈(EXIT_BY_AVG) · H 장중 터치(보호) · block 공시(⑤). 돌파 후 트리거 아래 재진입은 `SCENARIO_WEAKENED`(scan `ScanOutput::Weakened`, 루트 `CANDIDATE_TRANSITION` 링크 `scenario-weakened:…`, 후보·진입 상태 불변). 골든: `stock-host/tests/scan.rs` `a_breakout_back_under_its_trigger_weakens_and_never_invalidates`(구 guard = 같은 봉에서 `THESIS_INVALIDATED` 대조) |
| 5.27 | 추격 강등 돌파 후보의 M-5 리테스트 2-leg 사다리 | §5-2 | — | DIFFERENT | 5.19(강등 없음)에 종속 |
| 5.28 | 2·3차 예약금 CONDITIONAL_CLAIM → 제출 직전 HARD_RESERVED | §6 | `manage.rs` 모듈 문서 "Starter lots" · `PositionState::conditional_claim` | PRESENT | |

## §5-3 · §6 사이징

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 6.1 | 1R = 0.5 % 계좌자본 | §6 | `NAV_RISK_0P5PCT_V1` (`plan.rs` `RISK_BUDGETS`) | PRESENT | |
| 6.2 | `grade_mult` = conviction 등급 A 1.5 / B 1.0 / C 0.5 | §3-3 · §5-3 · §6 | `plan.rs:732` `context_axes` (`grade_mult: None` = 1.0) | NOT_READY | **대표님 결정**: 정본 §3-3 은 6축(confluence·rvol·trend·sector·extension ±·playbook)이라 쓰고, 정본이 가리키는 코드(13dc15eb `entry/conviction.py`)는 safety-audit S2 이후 3축(playbook_tier 0/+1/+2 · rvol +1 · extension −1, A ≥ 3 · B ≥ 1)이다. 어느 쪽인지 정본이 정하지 않았다 |
| 6.3 | `vol_mult = clamp(target / 실현 연변동성, 1.0, 1.5)` (하한 0.5→1.0 대표님 2026-10-05, 3c23719b — 변동성 큰 종목은 줄이지 않는다) — target = 종목의 **레짐 기준 지수별 장기 중앙값**(대표님 2026-10-06 "3번 미장 레짐 — 권고대로" (나) · "국장 변동성 목표도 같은 원칙", `docs/research/2026-10-05-owner-decisions.md` 2026-10-06 절; 레거시 12 % 대체) | §5-3 · §6 | `plan.rs:732-790` `context_axes` · 입력 `forecast_inputs.rs:115` `realized_vol_annual_pct` · `runner.rs:4155` `sizing_context` · 기준·목표 = `composition/regime_basis.rs`(표 `python/stockbot_io/universe/regime_basis.v1.json` 1.3.0, deploy init 이 shadow config 에 sha256 과 함께 고정) | IMPLEMENTED | 기준: KR = KOSPI(KR 벤치마크) · US = NASDAQ 스크리너 섹터 → Technology·Telecommunications = QQQ, 나머지·섹터 없음 = SPY. 목표(1.3.0, 019445bf·f05b6e26): KOSPI 14.0 · SPY 12.4 · QQQ 16.2. 목표가 없거나 표가 없는 배포 = `vol_mult` 1.0 `NOT_READY`. 레거시 입력 = KOSPI 지수의 20일 실현변동성(`kospi_realized_vol_pct`, `kospi_regime.py`). 골든: `tests/forecast_inputs.rs` `the_manage_regime_matches_the_legacy_kospi_feed`(14 케이스 비트 일치) · `tests/plan.rs` `the_vol_regime_and_overheat_axes_size_by_hand` · `tests/regime_basis.rs` `the_repository_table_maps_sectors_to_their_basis`·`the_book_reads_each_sector_its_basis_from_the_lake`. 2026-10-05: 입력 결측 = 축 1.0 + `CAPITAL_DECISION` `<축>_not_ready` = 1 각인(조용한 1.0 없음), 입력값 각인(`realized_vol_annual_pct`·`rsi_14` 배율 4 · `regime_<bull|sideways|bear>`) — 골든 `tests/plan.rs` `missing_axis_inputs_are_stamped_not_ready`. (2026-10-11 정정: 이전 문구 "US = 정의된 지수 없음 → 1.0"·"12 %" 는 10-06 결정 전의 것) |
| 6.4 | `regime_mult`: BREAKOUT bear 0.6 · sideways 0.8, 그 외 bear 0.8 · sideways 0.9, 하한 0.5 | §3-4 · §5-3 | 같은 곳 · 라벨 = `stock-data/src/regime.rs:809` `compute_trend_state` — KR 기준 KOSPI(`forecast_inputs::regime_of`) · US 기준 = 섹터별 QQQ/SPY 를 lake D1 에서 읽음(`regime_basis.rs` `RegimeBasisBook`) · archetype = Family(`chase_archetype`) | IMPLEMENTED | 레거시는 KOSDAQ 종목에 KOSDAQ 지수 레짐(피드 있을 때)을 썼다 — Rust 는 KOSDAQ 지수 D1 원천이 없어 레거시의 피드 부재 폴백(KOSPI)과 같다(아래 6.13). US = 대표님 2026-10-06 (가′) 섹터 → 기준(위 6.3 과 같은 표, `docs/research/2026-10-05-us-regime-design.md` §2-1), 기준 행이 거부된 세션에 닿는 창 = `NOT_READY`(`regime_basis_refused`). 2026-10-05: 입력 결측 = 축 1.0 + `CAPITAL_DECISION` `<축>_not_ready` = 1 각인(조용한 1.0 없음), 입력값 각인(`realized_vol_annual_pct`·`rsi_14` 배율 4 · `regime_<bull|sideways|bear>`) — 골든 `tests/plan.rs` `missing_axis_inputs_are_stamped_not_ready` · `tests/regime_basis.rs` `a_basis_reads_the_benchmark_labeler_step_for_step`. (2026-10-11 정정: 이전 문구 "US = 1.0" 은 10-06 결정 전의 것) |
| 6.5 | `overheat_mult`: RSI 70 이하 1.0 → 85 에서 0.6 선형 | §5-3 [코드] | 같은 곳 · 입력 `forecast_inputs.rs:296` `indicator_rsi`(레거시 지표 피드의 일봉 Wilder RSI14, 80일 창) | IMPLEMENTED | 양 시장(종목 RSI 는 시장 무관). 골든: `tests/plan.rs` 위 테스트 · RSI 창은 `manage_grid_parity` forecast 패리티와 같은 함수 · 2026-10-05: 입력 결측 = 축 1.0 + `CAPITAL_DECISION` `<축>_not_ready` = 1 각인(조용한 1.0 없음), 입력값 각인(`realized_vol_annual_pct`·`rsi_14` 배율 4 · `regime_<bull|sideways|bear>`) — 골든 `tests/plan.rs` `missing_axis_inputs_are_stamped_not_ready` |
| 6.6 | `rr_mult` · clamp 0.25~2.0 · 곱수 0 불가 | §5-3 | `plan.rs:1734-1758` | PRESENT | 곱은 `round(product × 10⁶)` ppm × rr — 레거시 float 대비 ±0.5 ppm |
| 6.7 | dd · loss_streak · market_band 축 없음(폐지) | §5-3 · §8 | 체인에 없음 | PRESENT | |
| 6.8 | 참여율: 주문 notional ≤ ADV × 1 % | §6 | `plan.rs:1770` clip · ADV 생산 `forecast_inputs.rs:315` `indicator_adv` · `runner.rs:4192` `adv_turnover` | IMPLEMENTED | 이전엔 러너가 ADV 를 `None`(clip 미적용)으로 넘겼다. 이제 레거시 `_avg_turnover_krw` = `average_daily_turnover(지표 baseline, 20)`(공식 거래대금 우선, 없으면 종가×거래량). 진입·스타터·⑥.5 추가에 공급. 골든: `tests/manage.rs` `the_participation_denominator_is_the_legacy_twenty_session_average` · 커널은 `stock-data/tests/golden_risk_sizer.rs` 패리티. 2026-10-05 단위 결함 수정(`docs/research/2026-10-05-volume-basis-consumers.md` #8): 공식 거래대금(`Bar::turnover`)은 가격 격자(lake `turnover` = `price_scale`) 값인데 커널이 그대로 더하고 러너가 10^scale 을 또 곱해, US(scale 4) ADV 가 10⁴ 배 → 1 % 상한이 사실상 꺼져 있었다. 이제 커널이 격자에서 내려 통화 단위로 더한다(KR scale 0 은 불변). 기준 = 통합·하루 전체 공식 거래대금(리드 결정 2026-10-05: 실제 유동성은 장외 포함). 골든 `golden_risk_sizer.rs` `a_reported_traded_value_is_read_off_its_price_grid` · `tests/manage.rs` `the_participation_denominator_reads_a_reported_value_off_its_price_grid` |
| 6.9 | notional 캡 20 % | §6 | `plan.rs:354` `NOTIONAL_CAP_PPM` | PRESENT | |
| 6.10 | 1주 미만 = 무진입 | §5-3 | `plan.rs:1762` | PRESENT | |
| 6.11 | stop 폭 상한 SWING 8 % (STOP_TOO_WIDE) | §6 | `plan.rs:341` `MAX_STOP_WIDTH_BP` | IMPLEMENTED | **§4-1 (1.3.0)**: 기준 = (진입 앵커 − H) / 앵커, 상한 = 패키지 `stop_width_cap_pct`(8 [prior]) — 정확 정수 `(anchor − H) × 10⁶ > cap_ppm × anchor`. 트리거 경로(지정가 = chase limit)도 같은 기준이라 구 규칙(지정가 대비)보다 넓은 H 를 받는다. 골든: `stop_too_wide_is_the_anchor_to_h_under_the_package_cap`(8.0 % 통과·8.04 % 거절) · `the_trigger_entry_is_sized_on_h_without_a_reward_risk_floor`(구 10.5 % 거절 → 7.84 % 통과). 구 핀은 지정가 대비 8 % |
| 6.12 | heat 6 % · 상관 25 % · 섹터 40 % = 경고선(차단 아님) | §6 · §8 | 러너 차단 없음 · `PlanPolicy::v1` 섹터 ceiling 비구속 | PRESENT | 표시는 MEA-14. 2026-10-05: 진입의 섹터 버킷 = 등급 섹터축과 같은 원천(`derive_grade::sector_of` — KR KIS 섹터 마스터, US NASDAQ screener 스냅샷), `UNCLASSIFIED` 는 스냅샷이 분류하지 않거나 없을 때만 |
| 6.13 | 레짐의 보드 라우팅(KOSDAQ 종목 = KOSDAQ 지수) | §3-4 [코드] | — | NOT_READY | KOSDAQ 지수 D1 이 `benchmarks.v1.json` 에 없다(KR = KOSPI 하나). 데이터 항목(DAT) — 원천이 생기면 `sizing_context` 에 보드 선택만 추가 |
| 6.14 | ACCUMULATE 사이징(목표비중·12분할·grade×regime) | §7-2 | `plan.rs:2107` `size_tranche_one` → `ACCUMULATE_UNMANAGED` 거부 | NOT_READY | STR-23 대표님 결정 4건 + ACC 관리 경로 부재. tranche 의 regime 곱수도 그때 |
| 6.15 | Kelly 미채택 | §6 | 없음 | PRESENT | |

## §7-1 SWING 관리 — 분기 우선순위

> **2026-10-06 (STR-28)**: 정본 §7 이 보유 시간·고정 익절을 폐지했다. 아래 7.1~7.32 는 1.0.0~1.3.0 핀(`SWING_PM_V1~V3`)의 격자이고 그 lot 은 진입 시점 핀대로 관리된다. `S04_SWING_BREAKOUT@1.4.0`(`SWING_PM_V4`) 은 아래 "§7 (2026-10-06) 구조 손절선 사다리" 절(7.40~)을 따른다.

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
| 7.10 | ⑥.5 피라미딩(MFE ≥ 1R · 최대 3 · ×0.5 · conviction lean · stop = new_avg − 1R/new_qty · 미체결 leg 회수 먼저) | §7-1 | `pyramid.rs:185` · `manage.rs:6621` `pyramid_step` · reducer `stock-position/src/reducer.rs:1592-1606` | PRESENT | KR 만(`manage.rs:5493`, §7-1 US 관리 off). 값(arm 1.0R·최대 3·×0.5·conviction 1.2)의 출처 = `SWING_PM_V1` 핀이면 §7-1 리터럴(`PyramidParams::canonical`), `SWING_PM_V2` 핀(S04 1.2.0)이면 패키지 키 — 7.31 · `SWING_PM_V3`(1.3.0)는 V2 의 피라미딩 키를 그대로 상속(같은 값). 피라미딩 arm 이 회수한 leg 는 §4-1 재무장 대상이 아니다(`PYRAMID_WITHDRAWS_PLAN` 취소) |
| 7.11 | ⑥.6 재시나리오 | §7-1 | `policies/mod.rs:117` `RESCENARIO_NOT_READY` | NOT_READY | 정본이 이름만 두고 트리거·입력·효과를 정의하지 않음 |
| 7.12 | ⑦ 보유 상한 60거래일 | §7-1 | `mod.rs:909` · `manage.rs:3066` `trading_days_between` | PRESENT | §7-3 승격 판정 입력 부재 → 정본 서술대로 "승격 미충족"으로 청산. ACCUMULATE 제외 |
| 7.13 | ⑧ time-stop 5봉 정체 ∧ MFE < 0.5R | §7-1 | `time_stop.rs:51` · `mod.rs:924` · `bars_held` = 보유 중 관측한 거래 세션 수 | PRESENT | "봉" = 세션(레거시 `seen_trading_dates`) |

## §7-1 표 행 · 조기청산 6종

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 7.14 | stop 불변식 raise-only · current < initial = 오류 | §7-1 | `stock-position/src/safety.rs:411-425` `Invariant::StopRaiseOnly` · `breakeven.rs:25` `raise_only` | PRESENT | |
| 7.15 | 당일 청산은 3경우뿐(EOD 강제청산 없음) | §7-1 | EOD flatten 경로 없음 | PRESENT | |
| 7.16 | 물타기 = 계획 사다리 외 금지 | §7-1 | `Invariant::PlannedLadderOnly` · `PyramidWhileLosing` | PRESENT | |
| 7.17 | 조기청산 ① 선제손절: 연속 3폴 관측가 < 구조 레벨 ∧ RVOL ≥ 1.5 | §7-1 | `manage.rs:5531-5568`(bar_step) · `:7359` `early_exit` · streak `:5486` · 상수 `ANTICIPATORY_CONFIRM_POLLS`/`ANTICIPATORY_RVOL_MIN` | IMPLEMENTED | 원본 13dc15eb `position/anticipatory_exit.py`(3 · 1.5). 격자가 청산·익절·주문을 내지 않은 봉(올림·추가만)에서 평가, 재량 `MARKET` 전량(`ANTICIPATORY_STOP`), kill·A11·VI 가 막지 않음, RVOL 미상 = HOLD. 골든: `tests/manage.rs` `the_anticipatory_stop_follows_the_python_close_by_close`(fixture `anticipatory_exit` 4 케이스) · `the_anticipatory_stop_ignores_the_entry_gates_and_waits_for_fresh_truth` · `no_frozen_level_no_anticipatory_stop`. **차이**: "폴" = 레거시 5초 KIS 폴(3폴 ≈ 15초)인데 러너엔 폴이 없어 관측 = 닫힌 트리거 봉(M15) 종가(3봉 = 45분, ad2f6d68 의 streak 정의). **대표님 결정 K(2026-10-04) → §4-1**: 단일 단위 선택이 아니라 근접 단계 관찰 — `SWING_PM_V2`(S04 1.2.0)에서 관측 단위·봉 수·RVOL 은 패키지 키(`anticipatory_observation_tf` = `entry.trigger_tf` 강제·`anticipatory_confirm_bars`·`anticipatory_rvol_min`, 초기값 M15·3·1.5 [U])이고 ① 은 **X(진입 동결 구조 레벨) 집중관찰 구간(X ± 0.3 ATR) 안의 종가만** 세고 그 안에서만 판정한다 — X 아래라도 구간 밖 종가는 streak 를 0 으로(7.32). 오늘의 M15×3 과의 차이 = X − 0.3 ATR 보다 깊은 종가가 더는 ① 을 채우지 않는다(그 깊이는 H·③ 의 몫), ATR 없는 lot 은 구간이 없어 ① 이 없다. `SWING_PM_V1` lot 은 이전 정의 그대로. 골든 `the_anticipatory_stop_counts_only_inside_the_invalidation_zone`(V1 = 3번째 종가 청산, V2 = 구간 밖 종가에서 리셋 후 3 종가 뒤 청산, 재시작 연속) · `SWING_PM_V3`(1.3.0)는 V2 와 같고, X = `SWING_SCENARIO_FACTORY_V2` 의 X(베이스 존 하단) |
| 7.18 | ② giveback | §7-1 | 7.4 | PRESENT | |
| 7.19 | 조기청산 ③ 종가확정 이탈: 15:20~15:30 종가 < 구조 하단 × (1 − 0.5 %) | §7-1 | `manage.rs:2482` `on_close_confirm` · `:7442` `close_confirm_window` · `:7454` `close_confirm_step` · `runner.rs:5509` `close_confirm` | IMPLEMENTED | 원본 13dc15eb `position/close_confirm_break.py` + `limit_reaper.decide_support_lost`(0.5). 창 = 달력의 종가 단일가(15:20) ~ 체결 가능(15:30), 기준가 = 같은 거래일의 최신 `OHLCV.S1` 체결가(공통 진실, 재시작 복원). 재량 `MARKET` 전량이 단일가에 들어가 종가 체결. 미체결 진입만 있는 lot 은 진입 취소. KR 만(US 창 정의 없음). 골든: `tests/manage.rs` `the_close_confirm_break_follows_the_python_in_the_closing_auction` · `…reads_today_and_retries_while_held` · `a_close_confirm_break_withdraws_an_unfilled_entry` · `a_restored_runtime_takes_the_same_close_confirm_exit` · `tests/forecast_inputs.rs` `the_close_confirm_judgement_is_the_legacy_support_lost_rule` · `tests/runner.rs` `the_close_confirm_break_sells_into_the_closing_auction_across_a_restart`. **차이**: 레거시 섀도는 15:30~15:40 에도 반사실 체결로 판정했으나 그 시각엔 주문이 체결될 수 없어 러너는 15:30 에서 닫는다 · **§4-1 (1.3.0)**: `SWING_PM_V3` lot 의 ③ 은 X 확인(EXIT_BY_AVG, 4.11)으로 대체된다. 같은 창이 VI 연장 종가를 따른다(4.20, 전 버전 공통) |
| 7.20 | ④ time-stop | §7-1 | 7.13 | PRESENT | |
| 7.21 | ⑤ 악재공시 즉시 전량청산(block 5종, 판정 불가 = 발동 안 함) | §7-1 | `manage.rs` `on_disclosure` · `disclosure_step` · `disclosure.rs` `ExitMemo::exit_trigger` | IMPLEMENTED | 보호 청산(kill 무관). US = 원천 없음. 2026-10-05: 300초 폴 수신 공시(⑤ 7종)는 같은 세션에 발동 — 스냅샷 없어도(폴 = 자체 판정). lot 의 진입 시각을 보존하지 않아 진입일 이후 날짜의 폴 공시를 새 소식으로 본다(보호 쪽). 골든 `tests/runner_inputs.rs` `a_polled_exit_filing_fires_the_exit_the_same_session` · `golden_disclosure` |
| 7.22 | ⑥ 부분 손절 M-9(R 60 % 침투 시 잔량 50 % 1회) — **기본 OFF** | §7-1 | 없음 | PRESENT | 정본 기본값(OFF)과 같은 거동. 켜는 것은 A/B 후 대표님 결정 |
| 7.23 | attended 게이트(실자본 첫 ADD·news 청산·time-stop 관측) | §7-1 | — | N/A | 실자본(LIVE) 전용 |
| 7.24 | 세션 창 KR 09:00~15:40 / US REGULAR, 장외 합성 청산 금지 | §7-1 | `manage.rs:2903` `manage_window` · `:2916` `matching_window` | PRESENT | |
| 7.25 | US 관리: 같은 격자, 피라미딩·승격·재시나리오 off | §7-1 | `manage.rs:5493` (⑥.5 KR 만) | PRESENT | |
| 7.26 | US 고유 단: 계획 target 도달 → 잔량 전량 | §7-1 | `manage.rs:5499-5530` bar_step "§7-1 US 관리" 블록(격자 평가 직후, ③ stop 다음·나머지 앞) · `early_exit` (`TARGET_REACHED`, `ExitRequested{TAKE_PROFIT}`) | RETIRED | **폐지(de 63912c25f, 리드 6e 10-15): 고정 익절 — 정민님 10-06 "시간·고정 익절 청산 없음, 구조로 관리"** · 원본 13dc15eb `execution/us_shadow_book.py:2213-2257` (stop → target → 위임 격자 → 세션 time-stop). 레거시는 target 가격 체결로 기록했고 러너는 재량 `MARKET` 전량. **현재 활성 S04 팩토리는 `target = NONE` 이라 운영에선 발화 대상이 없다**(target 을 선언한 시나리오에서만). 골든: `tests/manage.rs` `a_kr_close_over_the_target_takes_neither_the_us_rung_nor_a_take_profit`(KR 은 target 위 종가에서도 아무것도 팔지 않음). US target 골든 `a_us_close_at_the_planned_target_sells_the_whole_lot_before_the_grid` · `the_us_target_exit_waits_for_fresh_truth_and_never_preempts_the_stop` 은 삭제됨 — `TARGET_REACHED` 폐기(고정 익절, 정민님 10-06; de 63912c25f: 판단 표가 발화하지 않고 `Cause::TargetReached` 는 옛 행 읽기용), TP sweep 2026-10-15 |
| 7.27 | US 고유 단: 보유 **세션** 수 time-stop | §7-1 | `bars_held` = 세션 수(양 시장 공통) | PRESENT | |
| 7.31 | §4-1 J 피라미딩 파라미터 = 패키지 키(새 정책 버전·새 패키지 버전, 기존 lot 핀 유지, 리듀서 최대 3회 = 안전 상한) | §4-1 · §7-1 | 문법 `stock-strategy/src/policy_params.rs` `PositionGrammar::SwingV2`(`pyramid_arm_mfe_r`·`pyramid_max_adds` 1..=3·`pyramid_size_ratio` 0<v<1·`pyramid_conviction_min` 0<v≤3) · 정의 `registry/policy.rs` `SWING_PM_V2@1.0.0` · 패키지 `strategies/packages/S04_SWING_BREAKOUT/1.2.0`(position_policy 2.0.0) · 러너 `manage.rs` `swing_params`·`swing_watch`(conviction = forecast `add_thr`, ⑥ defer 도 같은 문턱 — Python `add_thr` 와 같음) | IMPLEMENTED | 값 = §7-1 리터럴 그대로라 거동 불변. 골든: `stock-strategy/tests/golden_pm_v2.rs`(1.0.0·1.1.0 package hash·fingerprint 고정, 1.2.0 = 1.1.0 + position_policy 만, 범위 경계, V1 본문의 V2 키 거부, 값 변경 = 새 fingerprint) · `stock-host/tests/manage.rs` `the_package_pyramid_values_reach_the_lattice` · `a_lot_far_from_every_level_decides_what_the_v1_lot_decides`. `the_declared_conviction_threshold_gates_the_add`(1.2/1.5 추가, 1.6 무추가)는 삭제됨 — K3 로 V1~V3 격자 불타기가 은퇴했고 구조 불타기(V4)는 lean 을 읽지 않음, TP sweep 2026-10-15 |
| 7.32 | §4-1 K 집중관찰 구간: 레벨(H·X·leg·TP rung·트리거·존 경계) ± 근접폭 진입 시 `FOCUS_ENTER`, 문제 없으면 `FOCUS_EXIT` 만, ① 은 X 구간 안에서만 | §4-1 | 커널 `stock-position/src/policies/focus.rs` · 러너 `manage.rs` "Focus"(`focus_levels`·`observe_focus`·`in_invalidation_zone`, mark_step·bar_step) · 출력 `ManageOutput::Focus` → `TickReport::focus` · sidecar `focus`(빈 값 미기록) | IMPLEMENTED(부분) | 근접폭 = `focus_band_atr` × 진입 동결 D1 ATR(0.3 [U]), 양쪽 대칭·올림. 체결 틱은 진입만, 닫힌 트리거 봉 종가가 진입·이탈(경계 깜빡임 방지). 레벨: H = 현재 stop, X = 진입 동결 구조 레벨(S04 = 베이스 존 하단, STR-27 X 모델이 생산자를 대체할 자리), leg = PLANNED/WORKING 사다리, TP = 남은 다음 rung, 트리거 = 스타터 lot 의 계획 본진입. **NOT_READY 잔여**: 존 경계 레벨 생산자 없음(종류 자리만), leg·TP·트리거 근처의 "종류별 판단(상위 TF 조회)" 은 §4-1 이 규칙을 정의하지 않아 기록만(행동 없음), `FOCUS_ENTER/EXIT` 는 틱 리포트·sidecar 에만 있고 결정 테이프·내구 원장 행이 아니다(Shadow 측정 "집중관찰 진입 대비 행동률" 은 내구 기록 필요 — STR-27). ATR 없는 lot = 구간 없음. ③ 은 구간과 무관하게 매 체결 틱. 골든: `golden_focus.rs` 7 · `manage.rs` `a_print_enters_the_stop_zone_and_only_a_close_outside_leaves_it`(재시작 보존·V1 sidecar 불변) · `the_protective_stop_fires_on_a_mark_in_either_focus_state` · 7.17 골든 |

## §7 (2026-10-06) 구조 손절선 사다리 — `SWING_PM_V4` · `STRUCTURE_LADDER_V1` · S04 1.4.0 (STR-28)

청산 순서 = 패키지 `STRUCTURE_LADDER_V1` `priority_order`(EXITED · DATA_BAD_HOLD · STOP_HIT · REVERSE_SIGNAL · STRUCT_TRAIL · BREAKEVEN_ARM · PYRAMID · RESCENARIO); `manage.rs` `load` 는 V4 격자에 이 순서만 받는다. 격자 = `stock-position/src/policies/mod.rs` `walk` → `walk_ladder`, 커널 `policies/ladder.rs`.

| # | 규칙 | 정본 값 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|---|
| 7.40 | 보유 시간으로 청산 안 함(보유 상한·time-stop·재평가 기한 없음) | §7 원칙 · §7-1d | `walk_ladder` 가 ⑦·⑧ 을 평가하지 않음 · 문법에 `time_stop_*`·`holding_limit_*` 키 없음(선언하면 컴파일 거부) | IMPLEMENTED | 골든 `tests/manage.rs` `time_alone_never_exits_a_ladder_lot`(70 거래일) · `golden_structure_ladder.rs` `a_take_profit_or_holding_key_is_not_in_the_ladder_grammar` |
| 7.41 | 고정 익절 없음(TP1·TP2·giveback·chandelier 없음) | §7-1d | `walk_ladder` · 문법에 해당 키 없음 | IMPLEMENTED | 골든 `a_ladder_lot_takes_no_profit_and_locks_break_even_at_one_and_a_half_r`. 근거 연구: 9개 익절 규칙 모두 L0 보다 낫지 않음(`docs/research/2026-10-06-acc-factor-search/README.md` "전략 유형별 익절 규칙") |
| 7.42 | 단계 0: H = X − 쿠션, X 위 하락 = 정상 눌림 | §7-1 · §4-1 | 1.3.0 과 같음(`SWING_SCENARIO_FACTORY_V2`, `invalidation_model()`) | IMPLEMENTED | |
| 7.43 | 단계 1: H1 확정 저점 ≥ 평단 + 왕복비용 → 본절까지만(일봉 HL 전) | §7-1 | `ladder.rs` `raise_candidate` · `manage.rs` `ladder_facts`(`ladder_intraday_tf`, 러너 H1 보관 70봉) | IMPLEMENTED | 단위 골든 `ladder.rs` `an_intraday_low_lifts_only_to_breakeven_and_only_before_a_daily_higher_low` · 러너 골든 `an_intraday_confirmed_low_above_break_even_lifts_the_stop_to_break_even_only`(1,505) |
| 7.44 | 단계 1′: MFE ≥ 1.5R → 본절(평단 + 30bp) | §7-1 | `raise_candidate` | IMPLEMENTED | 러너 골든 1,505. 30bp = KR 왕복, US 는 낮게 잡힘 [U] |
| 7.45 | 단계 2: 일봉 HL − 0.3 × D1 ATR14 | §7-1 | `raise_candidate` · `ladder_facts`(`fractal_pivots` 좌우 2봉, 진입일부터, Wilder ATR14) | IMPLEMENTED | 러너 골든 `a_daily_higher_low_raises_the_stop_under_it`(1,476). 완료 일봉만 → 오늘 확정된 HL 은 다음 세션 첫 판정 봉에 반영(정본 §7-1 판단 시점) |
| 7.46 | 단계 3: 과열 조임 [U, 기본 끔] | §7-1 | 없음 | NOT_READY | 측정(`CLX_TIGHT3`)에서 L0 보다 낫지 않음 — 넣지 않음 |
| 7.47 | 구조 불타기: 손절선 ≥ 평단 ∧ 새 HL ∧ 일봉 종가·결정가 > 직전 스윙 고점 ∧ 종가 ≤ EMA20 + 3 ATR, 직전 leg × 0.5, ≤ 3, HL 하나에 1회 | §7-1b | `ladder.rs` `propose_structural_add` · `manage.rs` `ladder_add_pivot_ns` · 리듀서 "새 손절선 < 추가 매수가" | IMPLEMENTED | 러너 골든 `a_structural_add_follows_a_higher_low_and_a_close_above_the_swing_high`(50 @ 1,542, 같은 HL 재추가 0) · `no_structural_add_while_the_lot_can_still_lose`. KR 만(US 장부 미집행) |
| 7.48 | 손절선이 평단 위일 때 터치 = 익절 기록 | §7-1 | 회고 귀속 `attribution/kernel.rs` `classify`: TP 전 평단 위 손절선 터치 = `PROFIT_STOP`(PROFIT 묶음, 익절 뒤 추적 대상) | IMPLEMENTED | 매도 원인 코드는 `PROTECTIVE_STOP` 그대로(주문 경로 불변), 회고 분류만 익절. 기존 골든의 평단 위 RAISED_STOP 행이 PROFIT_STOP 으로 바뀜 |
| 7.49 | US: 계획 target 전량청산·세션 time-stop 없음 | §7-1c | `bar_step` US target 블록이 V4 에서 생략 · 7.40 | IMPLEMENTED | 대표님 확인 "미장도 같은 원칙"(2026-10-06) |

## §7-2 · §7-3 ACCUMULATE · 승격

| # | 규칙 | Rust 위치 | 상태 | 비고 |
|---|---|---|---|---|
| 7.28 | ACC 편입·트랜치·재평가·청산 사유 ①~④ | `plan.rs:2107` 거부(`ACCUMULATE_UNMANAGED`) · `manage.rs` `NO_STOP_ACCUMULATE` | N/A | **2026-10-06 폐지**(정본 §7-2: 장투 = 관리 결과, ACC Shadow 제외) |
| 7.29 | §7-3 승격(TP1 ∧ HIDDEN_GEM ≥ 3 ∧ 시장 방향) | `PROMOTION.SWING_TO_ACCUMULATE` 생산자 없음 | N/A | **2026-10-06 폐지**(정본 §7-3 삭제) |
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
| 11.1 | `alpha_eligible` 측정 모집단(수동·미상 제외) | `rust/stock-host/src/surface_http/runtime/attribution/kernel.rs` `ExitClass::eligible` | IMPLEMENTED-부분 | 이번에 `ANTICIPATORY_STOP`·`CLOSE_CONFIRM_BREAK`·`THESIS_INVALIDATED`(§5-2 스타터 무효화 청산)를 `SIGNAL` 군, `TARGET_REACHED` 를 `PROFIT` 군 측정 대상으로 분류. 이전엔 `THESIS_INVALIDATED` 가 `UNKNOWN` 으로 떨어져 표본에서 빠졌다. 레거시 제외 사유 5종(RISK_GOVERNOR_FLATTEN 등)은 러너에 대응 청산이 없어 수동·미상만 남는다. IMPLEMENTED 6 은 매매 규칙만 센다 · STR-27: `EXIT_BY_AVG_STOP_LOSS` = `STOP` 군(손절 후 반등 추적), `EXIT_BY_AVG_TAKE_PROFIT` = `PROFIT` 군(익절 후 추가 상승 추적), 둘 다 측정 대상(`kernel.rs` `classify` 단위 테스트) |
| 11.2 | 반사실 U5 갈래(D1 시뮬)의 청산 | `composition/counterfactual.rs` | DIFFERENT | 측정 도구 — 일봉 시뮬이라 ①(장중 봉 streak)·③(종가 단일가 직전 체결가)를 재현하지 않는다. 러너 매매 거동과 무관, U5 판독에 그 차이를 적어 둘 것 |

---

## 대표님 결정 대기 (이 표에서 나온 것)

1. **conviction 등급(6.2)** — 정본 §3-3 6축 vs 코드 3축. 정해지면 `grade_mult`(사이징)·워치리스트 C 강등 만료(4.7)·추격 강등의 등급 축이 같이 열린다.
2. ~~**① 관측 단위(7.17)**~~ — 대표님 결정 K(2026-10-04) → `STRATEGY.md` §4-1 집중관찰로 해소, S04 1.2.0 에 구현(7.17·7.32). 남은 [U] = 근접폭 0.3 ATR · M15 종가 3개 · RVOL 1.5(Shadow 표본으로 조정).
3. **추격 강등·IMMEDIATE/QUEUE·리테스트 사다리(5.19·5.20·5.27)** — 새 entry policy/version 과 연구 필요(`plan/STR.md` §3).
4. ~~**활성화 spread tier 표(5.18)**~~ — 대표님 2026-10-08 "나머지도 쭉 권장대로"(`docs/research/2026-10-05-owner-decisions.md` #15 권고 ①): **50 bp 단일 유지 + 정본 문구 정정**(`STRATEGY.md` §5-1, 2026-10-11 정정). tier 표는 Shadow 거절 표본이 쌓인 뒤 재검토(권고 ③).
5. **초기 stop 버퍼 0.4 vs 0.5 ATR(4.9)** — MEA-12. (1.3.0 은 §4-1 H 쿠션으로 대체 — 구 핀 1.0.0~1.2.0 에만 남음)
6. ~~**US 사이징 레짐·변동성 지수(6.3·6.4)**~~ — 대표님 2026-10-06 "3번 미장 레짐 — 권고대로": 섹터 → 기준(QQQ/SPY), vol 목표 = 기준별 장기 중앙값(KR 같은 원칙). 구현 = `composition/regime_basis.rs`·`regime_basis.v1.json` 1.3.0(6.3·6.4 행).
7. **KOSDAQ 지수 원천(6.13)** — 데이터 수집 추가 여부.
8. **ACC 4건(STR-23)·⑥.6 재시나리오·M-9 활성화** — 기존 결정 대기 그대로.

STR-27(§4-1) 에서 나온 것 — 9~14:

9. ~~**leg 0개 "계획 1R 단일 진입"의 뜻(4.13)**~~ — §4-1 확정(079f0dab): 스타터 1/3 + 본진입 2/3, STR-27 M6 로 구현.
10. **RR 1.5 미만 곱수(5.14)** — floor 폐지만 정해짐. 구현 = ×0.5(1.5~3.0 구간과 같음) [U].
11. **트랜치 가중(4.12)** — 구현 = 3개 이하 균등, 4개(스타터·본진입·leg2·leg3) = 3:2:2:2(스타터 ≥ 1/3·사다리 수량 비증가 유지) [U].
12. ~~**kill 시 아직 안 보낸 계획 leg(4.15)**~~ — §4-1 확정: 보류, kill 해제 뒤 자동 재무장 없음(STR-27 M4 구현).
13. ~~**US X 종가 확인 창(4.19)**~~ — §4-1 확정(9124998b): 정규장 종료 5분 전 고정 시점 1회(구현, `wk/us-x-fixed-instant`). 남은 [U] = 5분·오차 기록 뒤 조정.
14. **종목 성격 스케일(4.18)** — 쿠션·버퍼·STOP_TOO_WIDE tier 표.

## 안전 자기 점검 (STR-27 변경)

- 거부될 진입을 사는 BUY 경로 없음: X 모델 스타터·트리거 진입은 기존 게이트(kill·pause·A11·VI·세션·신선도·호가·중복·spread·ADV·notional) 를 그대로 지난다. 바뀐 것은 STOP_TOO_WIDE 기준(앵커 − H, 패키지 8 %)과 RR floor 폐지(×0.5 곱수) 둘이고, 둘 다 정본 §4-1 개정 사항이다. 재무장은 주문이 아니라 PLANNED 복원이며 다시 보낼 때 같은 신규 위험 게이트·현금 검사·reducer 1R 검사를 지난다.
- stop 을 내리는 경로 없음: H 는 시나리오 stop 좌표(진입 시 고정, `StopRaiseOnly` 그대로), X 는 진입 시 동결(sidecar `entry_structure_lo`)이고 재무장·사다리 체결·재시작이 X·H 를 바꾸지 않는다(`an_unfilled_day_leg_…_with_x_unchanged`, `a_restart_mid_ladder_decides_the_same`).
- 보호 청산을 막는 경로 없음: H 터치는 기존 ③(보호 열) — kill·A11·VI·pause 미참조(`an_h_touch_is_protective_under_kill_a11_and_vi`). EXIT_BY_AVG 는 재량 열(kill·A11·VI 미참조)이고 보류돼도 결정이 남아 재시도된다.
- 총 위험 ≤ 1R: 계획은 전 트랜치 체결 가정으로 Σqᵢ(pᵢ−H) ≤ 1R 정수 증명(`plan_invalidation_ladder` 주석), reducer 의 `RiskBudgetFixed`(체결분 + 걸린 주문 최악) 가 매 이벤트를 다시 막는다. 부분 체결은 계획 이하, 재무장은 체결 0 leg 만이라 같은 주식을 두 번 계획하지 않음, 재시작은 같은 결정(`every_fill_sequence_stays_inside_one_r`, `golden_invalidation_rearm.rs`).

## 안전 자기 점검 (STR-27 안전 감사 수정, `wk/str27-fixes`)

- 새 매수 경로 없음, 막는 매수만 늘었다: `add_gate` 첫 검사 = 결정된 EXIT_BY_AVG(`SCENARIO_INVALIDATED`), 재무장 조건이 좁아졌다(진짜 만기·시나리오 유효·kill 이력 없음), leg 0개 계획은 즉시 매수가 1R 전부 → 1/3 로 줄었다(나머지 2/3 는 트리거 확인 뒤 같은 본진입 게이트).
- 보호 청산을 막는 경로 없음: H 터치·③ 은 그대로. 후보 무효화 신호(M7)는 매도 뒤의 기록이라 매도를 지연·보류하지 않는다. `on_candidate_closed(invalidated)` 는 결정된 EXIT_BY_AVG 가 있으면 두 번째 청산을 만들지 않는다.
- 청산을 잃는 경로 없음: EXIT_BY_AVG 결정은 동결·UNKNOWN 중에도 기록되고(M2), 청산 주문이 체결 없이 끝나도 사라지지 않는다(M1) — 재시도는 lot 이 `EXITING` 이면 쉬고 `CLOSED` 에서 끝난다. 미체결 lot 은 이미 취소를 요청한 매수에 다시 요청하지 않는다(중복 취소 없음).
- stop·X 를 내리는 경로 없음, 1R 불변: 바뀐 사이징(M6)도 Σqᵢ(pᵢ−H) ≤ B' ≤ 1R 증명 그대로(가중만 1:2·단독 1/3).
- 구 핀 불변: VI 연장 창(M8)·US 판정·후보 무효화(M7)·재무장은 `SWING_PM_V3` 패키지 lot 에만. 1.0.0~1.2.0 의 package hash·골든 그대로.
- 남은 불확실성: Shadow 체결기가 KR 15:30 이후·VI 연장 단일가 주문을 받는지(4.20, 범위 밖), ~~US 판정이 창 안 첫 이탈 체결가에서 확정되는 해석(4.19)~~ — 장중 터치 판정이라 결함, `wk/us-x-fixed-instant` 에서 고정 시점 1회로 수정, 닫힌 lot 의 근사 오차 미기록(4.11).

## 안전 자기 점검 (이 작업의 변경)

- 새 BUY 경로 없음: ①·③·US target 은 SELL(또는 미체결 BUY 취소)만 낸다. 사이징 축은 기존 진입·스타터·⑥.5 경로의 수량만 줄이거나(0.25 하한) 늘린다(vol 최대 1.5, 클램프 2.0) — 진입 게이트·HARD_GATE 는 그대로이고 거부될 진입을 통과시키는 경로가 없다. ADV clip 은 수량을 줄이기만 한다.
- stop 을 내리는 경로 없음: ①·③·US target 은 stop 을 움직이지 않고(보류 시 `HoldPolicy` 로 가격만 공급), 기존 raise-only 불변식(`StopRaiseOnly`) 그대로.
- 보호 청산을 막는 경로 없음: ①·③·US target 은 재량 열의 게이트만 보며 kill·A11·VI·pause 를 읽지 않는다. ③ 의 미체결 진입 취소도 주문 게이트 없이 나간다. US target 은 같은 봉의 ③ stop 이 먼저다. 보호 청산(③ stop·폴백·⑤·사람 명령)은 이번 변경과 무관한 경로다.
