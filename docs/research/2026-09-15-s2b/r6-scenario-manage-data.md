---
type: research
status: final
date: 2026-09-15
owner_id: atlas
source: session 8517b372 scratchpad/atlas/R6_scenario_manage_data.md
---

# R6 — 시나리오·진입·사이징·관리·리스크·집행/측정·데이터 파이프라인 사실 원료

> 조사자 = research-lead(researcher) · 읽기 전용 · 2026-09-15 · 브랜치 `s2a-stockbot` HEAD 932d6ca8
> 모든 수치에 `파일:줄`. 라인 번호는 이번 세션에서 직접 읽은 위치. 존재 판정은 4층(①문서 의도 ②registry 등록 ③테스트 배선 ④런타임 조립) 중 **어디까지 확인했는지** 명시.
> 스캔 깔때기·지표 산출식(ATR·RVOL·RSI·패턴·레짐·팩터)은 다른 조사원 소관 — 여기서는 **소비 지점만** 적는다.

---

## 0. 확인 범위와 층위 고지

| 층 | 이 보고서에서 확인한 것 |
|---|---|
| ① 문서 의도 | `STRATEGY.md`·`PLAN.md`·패키지 `README.md` 읽음 |
| ② registry/상수 등록 | dataclass 기본값·모듈 상수를 **소스 직독**(아래 전 수치) |
| ③ 테스트 배선 | 패키지 README 의 테스트 목록만 확인. **테스트 실행 0**(읽기 전용 지시) |
| ④ 런타임 조립 | `observe_loop`·`shadow_lifecycle`·`us_shadow_runner` 의 실제 생성자/호출부를 읽어 **주입 경로가 있는지**까지만 확인. **프로세스 가동 probe 0** |

즉 이 문서의 모든 "값"은 **②까지 확정 + ④ 조립 경로 확인**이며, "지금 이 값으로 돌고 있다"는 실측(env 실값·프로세스 상태)은 **미확인**이다. env 오버라이드 키는 각 절에 병기했다.

---

## 1. 시나리오 (`stockbot/scenario/`)

### 1-1. 파이프라인 순서 (README 선언 + 모듈 실재 확인)

```
CandidateItem ─▶ thesis_classifier.classify_thesis (논지 메타·무효화 어휘)
   ─▶ trade_plan.build_trade_plan (진입 앵커·구조 스톱·목표·R:R·leg 분할)
   ─▶ scenario_template.resolve_scenario_template (12가족 전투 양식)
   ─▶ scenario_intake.scenarios_from_candidates ─▶ ScenarioQueue(crash-only 원장)
   ─▶ entry/ 활성화·감시 ─▶ invalidation / scenario_rescue / preentry_rescenario
```
출처: `stockbot/scenario/README.md` 상단 블록. 각 함수 실재는 `scenario_template.py:290`(`resolve_scenario_template`), `trade_plan.py:542`(`build_trade_plan`), `trade_plan.py:198`(`resolve_structure_stop_floor`), `trade_plan.py:131`(`resolve_target_policy`), `trade_plan.py:843`(`resolve_leg_split`) 에서 확인.

### 1-2. 시나리오 큐 상태기계 (`scenario_queue.py:137-171`)

| 상태 | 의미 | 분류 |
|---|---|---|
| `WATCH` | zone 에서 멂 | pre-position |
| `APPROACH` | zone 대역 근접 | pre-position |
| `RETEST_ARMED` | 돌파 관측 후 리테스트 대기(C1c) | pre-position · **flag-gated·shadow-only(live 미생산)** (`scenario_queue.py:142-145`, README "알려진 한계") |
| `IN_BAND` | leg EntryBand 안 대기(EB-2) | pre-position |
| `TRIGGERED` | zone 도달 — 발주 후보(주문 0) | pre-position |
| `SUBMITTED_LEG1/2` | 제출 커밋·체결 미확정(중복제출 구조 차단) | submitted |
| `ENTERED_LEG1/2` | 체결(평단) | in-position |
| `MANAGED` / `ABORTED` / `EXPIRED` | terminal 3종(재전이 불가) | `_TERMINAL` (`:159-161`) |

- 불법 전이·zone 미도달 발주 = `ScenarioStateError` (`:258-283`, `is_legal_transition` `:276`).
- **TTL(style-aware)**: `_TTL_HOURS_BY_STYLE = {"DAY": 24.0, "SWING": 120.0}` · 기본 24.0h (`scenario_queue.py:125-126`), env `SCENARIO_TTL_HOURS` (`:1068`). 만료 시 `EXPIRED` + 쿨다운 (`:2427-2430`).
  - ⚠️ **달력시간 TTL** — 거래일 기준 아님. `PLAN.md:33` STR-16 이 "거래일 기준 큐 TTL(5거래일)"로 열려 있다.
- 스토어 전체 손상 = `ScenarioStoreError` fail-loud, 일시적 경합 = `ScenarioStoreUnavailableError`(손상 아님, `:262-273`).

### 1-3. 12가족 템플릿 전수 (`scenario_template.py:158-210`)

| id | family | leg2 정책 | leg3 | target 정책 | 게이트 | style_hint | leg2_range_frac |
|---|---|---|---|---|---|---|---|
| T01 | OPEN_UPSIDE | range_mid | structure_only | trail | open_upside | SWING | 0.5 |
| T02 | ORB | range_mid | off | trail | open_upside | DAY | 0.5 |
| T03 | CHASE | range_mid | off | trail | open_upside | DAY | **0.35**(얕은 되돌림) |
| T04 | RECLAIM | range_mid | off | nearest_resistance | fixed_target | DAY | 0.45 |
| T05 | FIXED_SUPPORT | range_mid | structure_only | nearest_resistance | fixed_target | SWING | 0.5 |
| T06 | RETEST | range_mid | off | nearest_resistance | fixed_target | DAY | 0.5 |
| T07 | REVERSAL | range_mid | off | nearest_resistance | fixed_target | SWING | 0.5 |
| T08 | IMMEDIATE_SCALP | off | off | session_close | open_upside | DAY | 0.5 |
| T09 | IMMEDIATE_CLOSE | off | off | session_close | fixed_target | DAY | 0.5 |
| T10 | GAP | range_mid | off | nearest_resistance | fixed_target | SWING | 0.4 |
| T11 | EVENT | range_mid | off | trail | open_upside | SWING | 0.5 |
| T12 | TREND | structure_2 | structure_only | nearest_resistance | fixed_target | SWING | 0.5 |
| T00 | DEFAULT_CONSERVATIVE | range_mid | off | nearest_resistance | fixed_target | — | 0.5 |

- 매핑 우선순위 = SCREENER → playbook → candidate_type → T00 (`:290-315`).
- SCREENER 오버라이드 3종 (`:236-246`): `MEGA_MULTIDAY_NEAR`/`_TEMPLATE_NEAR` → chase_cap 1.5% · `LIMIT_UP_IMMINENT` → chase_cap 1.0%·stale 0.03/0.05·limit_up_near 8.0% · `THEME_LEADER` → chase_cap 2.0%.
- **import-time 전수 커버 강제**(누락 시 `RuntimeError`): PLAYBOOKS·SCREENER_TAGS·CANDIDATE_TYPES (`:279-287`).
- `style_hint` 는 **권위 아님** — 지평 SSOT 는 `strategy_spec.resolve_horizon`(`eod_flatten`) (`:117-121`). 지평-구속 정책 = `session_close`(DAY 전용), 위반 시 `nearest_resistance` 로 강등 (`:62-81`).

### 1-4. 좌표 산출 상수 (`trade_plan.py`)

| 상수 | 값 | 줄 | 의미 |
|---|---|---|---|
| `_K_STOP_ATR` | 0.4 | `:86` | 구조 스톱 버퍼 ATR 배수(= `risk_sizer.DEFAULT_STOP_BUFFER_ATR`, 드리프트 가드 테스트로 강제) |
| `_K_STOP_MIN_ATR` | 1.0 | `:87` | SWING min-floor |
| `_K_STOP_MIN_ATR_DAY` | 0.5 | `:92` | 단타(eod_flatten) min-floor |
| `_K_TARGET_MIN_DIST_ATR` | 0.25 | `:100` | 목표 탐색 eps(진입 앵커 자기참조 배제). **env 미배선**(소비자 = 스캐너 단독, dead config 회피) |
| `_RR_FLOOR` | 1.0 | `:108` | gross RR 결격 floor — 미달 시 `gap_reason=rr_below_floor` 로 큐 미적재 |
| `_MEASURED_MOVE_LEG_MULT` | 3.0 | `:112` | impulse measured-move 투영 상한(recent-leg 높이 ×3) |
| `BREAKOUT_BASE_MAX_ATR` | 3.0 | `:175` | 돌파 base_low 채택 최대 깊이. env `BREAKOUT_BASE_MAX_ATR`(`:186-196`). **UNMEASURED_PRIOR** 로 주석에 명시 |

- **stop floor provenance 5값**(조용한 폴백 금지): `stop_source`·`base_low`·`base_low_absent`·`base_low_too_deep`·`base_low_no_input` (`:179-183`), 판정 = `resolve_structure_stop_floor` (`:198-237`).
- situation → target 오버라이드 3행 (`:124-129`): IMPULSE→`measured_move_capped` · MEAN_REVERT→`opposite_band` · TREND_CONTINUATION→`trail`.

### 1-5. 사다리 leg 좌표 (`trade_plan.py:762-815`, `entry/tranche_plan.py`)

| 상수 | 값 | 줄 | 근거 표기 |
|---|---|---|---|
| `_LADDER_K1_ATR` | 0.5 | `trade_plan.py:770` | 【이론 prior — Alvarez B급·미재검】 |
| `_LADDER_K2_ATR` | 1.0 | `:771` | 【미검증 prior】 |
| `_LADDER_K3_ATR` | 1.5 | `:775` | leg3 = **구조-only**(ATR 단독 폴백 없음) |
| `_LADDER_MIN_GAP_ATR` | 0.25 | `:785` | 미달 시 **2차 생략·1차 전액** |
| `_LADDER_RETRACE_MID` | 0.59 | `:787` | 【실증 — Bulkowski n=1,956】 |
| `_LADDER_RETRACE_INVALID` | 0.67 | `:789` | 【실증 — Bulkowski 67% 스톱】 무효화 = `swing_hi - 0.67×(hi-lo)` |
| `MAX_TRANCHES` | 3 | `entry/tranche_plan.py:70` | legs 1..3 강제 (`:214-216`) |

situation 별 leg1:leg2 분배 (`trade_plan.py:802-811`):
BREAKOUT_RETEST 55:45 · PULLBACK_LADDER 45:55 · IMPULSE 90:10 · TREND_CONTINUATION 60:40 · MEAN_REVERT / SWEEP_RECLAIM / BOUNCE_RETEST / GAP_FILL 각 50:50. env `SITUATION_LEG_SPLIT` (`:868`).
**anti-martingale clamp**: leg2_frac > leg1_frac 인 prior(PULLBACK_LADDER)는 `resolve_leg_split` 이 leg2 를 leg1 로 clamp 하고 split_reason 에 원 prior+clamp 를 기록 (`:797-801`). 미지정 = `SPLIT_DEFAULT_EVEN` (`:814`).

### 1-6. 무효화 어휘

- 무효화 조건의 SSOT = **셋업 선언** `StrategySpec.invalidation` → `derive_setup_invalidation()` (`strategies/strategy_spec.py:703-713`), 소비 = `thesis_classifier._SETUP_INVALIDATION` (`:48`)·`derive_playbook_invalidation` (`:185-197`). 미등록 playbook = 빈 tuple("조건을 지어내지 않는다", `:192`).
- 판정 tri-state = `InvalidationStatus` (`invalidation.py:44`). 판정불가 사유 어휘 11종 (`:54-64`): `no_level`·`no_trigger_ref`·`no_structure_ref`·`no_vwap`·`no_price`·`rvol_no_producer`·`sector_rs_unsupported`·`excluded_by_owner_policy`·`handled_upstream_c1`·`unknown_condition`·`setup_phase_not_applicable`. semantics 6종 `:67-72`.
- 실제 셋업별 무효화 토큰(전 11행은 §2-1 표) 예: S01_orb = `(trigger_level_break_intraday, structure_break_intraday, rvol_collapse)` (`strategy_spec.py:244-245`).

### 1-7. US 시나리오 차이 (`scenario/us_scenario.py`)

| 항목 | 값 | 줄 |
|---|---|---|
| `UsShadowSizing.equity_usd` | 100,000 (env `US_SHADOW_EQUITY_USD`) | `:52` |
| `risk_per_trade_pct` | 0.5 (KR SizingParams 동일 prior) | `:53` |
| `max_position_pct` | 20.0 | `:54` |
| `DEFAULT_US_MAX_COST_R` | 0.35 (계획 왕복비용/총리스크 상한, `inf`=해제) | `:76` |
| `DEFAULT_US_MIN_STOP_ATR` | 0.5 (계획 스톱거리 ATR 하한) | `:84` |
| `DEFAULT_US_MAX_PER_SECTOR` | 2 (섹터당 동시 계획) | `:91` |
| 동시 계획 상한 | `US_SHADOW_MAX_SCENARIOS` 기본 10 | `app/us_shadow_runner.py:11,1009` |

- 계획 provenance 어휘: `STOP_WIDENED_TO_ATR_FLOOR`·`SECTOR_UNKNOWN_CAP_NOT_APPLIED`·`PROV_SIZED_BY` (`:105-110`).
- 게이트 3종은 `UsPlanGates.from_settings` 로 **한 번** 읽어 권위 book·비교 arm 이 같은 객체 사용 (`us_shadow_runner.py:18-19`).
- US 는 **limit-only**(시장가 매수 코드가 KIS 계약에 없음, `execution/README.md` §4).

### 1-8. 부재/미확인 (§1)

- **승인 매니페스트**: 요청한 "시나리오 승인 매니페스트"는 scenario 패키지에 없다. 실재하는 것은 ①KR 프리마켓 shadow 승인 매니페스트 `app/runtime/shadow_approval.py`(`publish_approved_shadow_manifest`·`deactivate_shadow_manifest`, 호출 = `app/runner.py:1303-1347`, 경로 = `shadow_approval_manifest_path()`/`_claims_path()` `app/README.md` §7) ②US `app/us_shadow_approval.py` ③`analysis/us_trader_advisor.py:627,746` `_publish_plan`. **시나리오 큐 자체에는 승인 단계가 없다**(검색 범위: `stockbot/**/*.py` grep `manifest`).
- `RETEST_ARMED` 의 **현재 런타임 플래그 값 미확인**(README 자체가 "미확인" 표기).
- `scenario_rescue.rescue_scenarioless_candidate` 의 직접 소비자는 테스트만(README 한계절). 러너 경로는 `scenario_intake.rescue_scenarioless_candidates` 경유.
- 지시문의 "플레이북 7행"은 코드와 불일치 — 실제 **11 playbook / 11 StrategySpec**(§2-1).

---

## 2. 진입 (`stockbot/entry/`)

### 2-0. 전략 레지스트리 11행 (§1·§2 공통 뼈대, `strategies/strategy_spec.py:237-434`)

| # | strategy_id | playbook | archetype | stop_source | eod_flatten | activation_required | invalidation |
|---|---|---|---|---|---|---|---|
| 1 | `S01_orb` (`:240`) | INTRADAY_ORB | BREAKOUT | `orb_low` | True | orb_hold, rvol_confirm | trigger_level_break_intraday, structure_break_intraday, rvol_collapse |
| 2 | `S02_vwap_reclaim` (`:252`) | INTRADAY_VWAP_RECLAIM | RECLAIM | `vwap` | True | vwap_control | vwap_loss_intraday, rvol_collapse |
| 3 | `S03d_pullback_day` (`:268`) | INTRADAY_PULLBACK_RETEST | PULLBACK | `support_zone_lo` | True | level_respect | structure_break_intraday, sector_rs_break |
| 4 | `S03s_pullback_swing` (`:285`) | SWING_PULLBACK_BUY | PULLBACK | `support_zone_lo` | False | level_respect | structure_break_intraday, sector_rs_break |
| 5 | `S09_crr_dip_buy` (`:302`) | VALUE_PULLBACK_BUY | PULLBACK | `support_zone_lo` | — | level_respect | structure_break_intraday, rvol_collapse |
| 6 | `S10_wyckoff_spring` (`:318`) | WYCKOFF_SPRING | PULLBACK | `support_zone_lo` | False | level_respect | structure_break_intraday, rvol_collapse |
| 7 | `S04_swing_breakout` (`:335`) | SWING_BREAKOUT | BREAKOUT | `resistance` + `stop_structure=BASE_LOW` | — | level_respect, rvol_confirm | trigger_level_break_intraday, structure_break_intraday, … |
| 8 | `S05_momentum_chase` (`:352`) | INTRADAY_MOMENTUM_CHASE | BREAKOUT | `prior_high` + BASE_LOW | True | vwap_control, rvol_confirm | trigger_level_break_intraday, rvol_collapse |
| 9 | `S06_trend_follow` (`:378`) | SWING_TREND_FOLLOW | PULLBACK | `support`(surge_low) | — | (없음) | vwap_loss_intraday, sector_rs_break |
| 10 | `S07_gap_fill` (`:404`) | EVENT_GAP_FILL | PULLBACK | `support` | — | vwap_control | vwap_loss_intraday, sector_rs_break |
| 11 | `S08_event_continuation` (`:423`) | EVENT_CONTINUATION | BREAKOUT | `resistance` + BASE_LOW | — | catalyst_confirm, rvol_confirm | trigger_level_break_intraday, structure_break_intraday |

전략별 `ManageParams` 오버라이드(같은 블록에서 확인): S01 tp1 1.0R/0.5·tp2 2.0R/0.5·trail 1.0 · S02 tp1 1.0R/**0.6**·tp2 1.5R/0.5 · S03d/S03s tp1 1.0R/0.6·tp2 1.5R/0.5 · S04 tp1 1.0R/**0.25**·tp2 **3.0R**/0.33·trail **2.0** · S05 tp1 **1.5R**/0.5·tp2 2.0R/0.5 · S06 tp1 1.0R/0.25·tp2 2.5R/0.4·trail 1.5 · S07 tp1 1.0R/0.5·tp2 2.0R/0.5.

### 2-1. 상태 흐름

`ARCHITECTURE.md` 선언(`.claude/rules/architecture.md` "진입 상태 흐름"):
`CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED → ARMED → WATCH_TRIGGER/QUEUE_PULLBACK → TRIGGERED → RISK_CHECK → ENTER_SMALL/ENTER_NOW/ENTER_LIMIT → ORDER`.
코드상 실 결정은 `EntryDecider.decide` (`entry/entry_decider.py:142`)가 **하드 우선순위 사다리**로 낸다 (`:12-16`, `:177-261`):

| 순 | 조건 | 결과 |
|---|---|---|
| 1 | `RiskResult.hard_block` 존재 | `BLOCK`(코드 운반) `:177` |
| 2 | activation ≠ ACTIVATED | `REJECT`(미충족 조건) `:188` |
| 3 | watch intent = WATCH | `WATCH_TRIGGER` `:198` |
| 4 | watch intent = QUEUE | `QUEUE_PULLBACK` `:208` |
| 5 | sizing 불가(qty<1) | `REJECT` `:218,231` |
| 6 | PULLBACK_LIMIT | `ENTER_LIMIT_PULLBACK` `:247` |
| 7 | 그 외 | `ENTER_NOW` `:249` |

`ENTER_SMALL` 은 `PositionAction`/`EntryAction` 어휘엔 있으나(README §5) 이 사다리에서 생성 지점 **미발견**(inspected scope: `entry_decider.py` 전체) — 스타터 축은 `PLAN.md:29` STR-4 로 열려 있다.

### 2-2. 활성화 조건 (`entry/activation/`)

- 비-RVOL 조건 7종 = `SpreadOk`·`VwapControl`·`SectorAlignment`·`LevelRespect`·`OrbHold`·`PreRangeHold`·`CatalystConfirm` (`activation/conditions.py`, README §1). `build_default_conditions()`.
- **corroboration 맵**(SOFT_ZONE 보강 조건) `activation/defaults.py:29-43`: INTRADAY_MOMENTUM→vwap_control · INTRADAY_ORB→orb_hold · INTRADAY_VWAP→vwap_control · SWING_BREAKOUT/PULLBACK/TREND→level_respect · EVENT_DRIVEN→catalyst_confirm · GAP_FOLLOW→pre_range_hold.
  - EVENT_DRIVEN 행은 **도달 불가**로 코드가 자인(`:36-41`): rvol≥5.0(EVENT) ⇒ rvol≥1.5(ORB) 이라 ORB 가 항상 primary. 삭제하지 않고 주석 lock.
- `SectorAlignmentCondition` 은 sector_score placeholder(None/50)로 **현재 inert** (`conviction.py:104-107` 이 §3-J latent 로 명시).

### 2-3. RVOL tri-band (`activation/rvol_band.py`)

| 항목 | 값 | 줄 |
|---|---|---|
| 밴드 4종 | `CONFIRMED`·`SOFT_ZONE`·`WEAK`·`UNKNOWN` | `:84-88` |
| high/low percentile | p65 / p45 | `:95-96` |
| window / min_samples | 200 / 20 | `:97-98` |
| cold-start fallback | high 1.5 · low 1.2 | `:100-101` |
| 절대 floor | high 1.2 · low 1.0 | `:103-104` |
| type_coefficients | `{}` = identity 1.0 (**캘리브레이션 미완**, "never fabricated here") | `:105-106` |

- `raw_rvol ≤ 0` 또는 None = **UNKNOWN**(WEAK 아님) `:141-153`. 근거로 2026-09-03 러너 로그 실측 인용: 07시대 100%·08시대 90% 가 0, p45/p65 가 0 으로 눌려 8,084 콜 중 8,065 가 floor 로 clamp 됐다(`:16-30`).
- SOFT_ZONE = `requires_extra_condition` (`:120-123`) → corroboration 1건 필요.

### 2-4. 추격(chase) 밴드와 강등 축 (`entry/watch/watcher.py`)

`WatcherParams` (`:194-242`):

| 필드 | 값 | 줄 |
|---|---|---|
| `chase_cap_pct` | 3.0 | `:199` |
| `wait_buffer_pct` | 0.5 | `:200` |
| `reclaim_chase_cap_pct` | 1.5 | `:201` |
| `pullback_band_pct` | 1.0 | `:202` |
| `chase_min_rr` | 2.0 | `:209` |
| `limit_up_near_pct` | 5.0 | `:213` |
| `lunch_suppress_enabled` / 창 | True / 11:30–13:00 KST | `:220-222` |
| `sector_chase_demote_enabled` | True | `:228` |
| `morning_sector_caution_enabled` | True | `:231` |
| ATR 정규화 | enabled True · ref 3.0% · scale [0.5, 2.0] | `:239-242` |

**강등 축은 4축이 아니라 7축**(`_chase_demoted` `:630-700`, any True → IMMEDIATE→QUEUE):
①상방 VI 최근 발생(`vi_recent`) `:659` ②점심 창 `:661` ③후행섹터 `SECTOR_LAGGING` vote `:663` ④D-3 아침 섹터 caution `:668` ⑤R:R < `chase_min_rr` (단 `EntryGateProfile.chase_rr_gate=True` 인 fixed-target 계열만) `:673-679` ⑥상한가 NEAR(템플릿 override 우선) `:680-697` ⑦`do_not_chase_above` 절대가 초과 `:699-700`.
추가로 등급 강등 `demote_immediate_for_conviction`(B/C 등급은 IMMEDIATE 금지) `:107-132`, 리테스트 강등 `demote_immediate_for_retest`(SWING×BREAKOUT, 강돌파 bypass) `:134-189`.

브레이크아웃 기하 (`:702-721`): `entry_high = trigger×(1+cap/100)` · `wait_trip = entry_high×(1+0.5/100)` · price<trigger→WATCH · ≤wait_trip ∧ 미강등→IMMEDIATE · 그 외→QUEUE(limit=trigger).
풀백 기하 (`:723-752`): zone 있으면 anchor=zone_hi·support_floor=zone_lo · band_high=anchor×1.01 · chase_high=anchor×1.03 · <anchor→WATCH · ≤band→PULLBACK_LIMIT · ≤chase→QUEUE · 초과→WATCH.

아키타입 3종 = `BREAKOUT`·`RECLAIM`·`PULLBACK` (`watch/models.py:10-15`). `IMMEDIATE` 라벨은 breakout 기하 재사용 (`watcher.py:76`).

### 2-5. 확인 게이트 (`entry/watch/entry_confirm.py:99-151`)

| 필드 | 기본값 | 줄 |
|---|---|---|
| `rvol_min` | 2.0 | `:111` |
| `turnover_min` | 5,000,000,000 KRW(장중 누적) | `:120` — **라이브 로더는 재교정된 유니버스 유동성 하한을 주입**(`observe_loop.load_entry_confirm_params`, `:116-119`) |
| `vi_resume_hold_sec` | 60.0 | `:122` |
| `retest_bypass_rvol` | 3.0 | `:131` |
| `retest_bypass_turnover_krw` | 50억 × `RETEST_BYPASS_TURNOVER_MULT` | `:132` |

rvol 생산자 부재 = bypass 불가(**fail-CLOSED** → 강등 적용) `:130`. 월 경계 재교정 재판독 = `with_liquidity_floor` (`:152-159`).

### 2-6. 스타터 + 동적 사다리

- 좌표 = §1-5(k1 0.5 / k2 1.0 / k3 1.5 ATR · min gap 0.25 ATR · retrace 0.59 / invalidation 0.67).
- 트랜치 계약 = `MAX_TRANCHES=3` (`tranche_plan.py:70`), cap 어휘 `CAP_MAX_POSITION`·`CAP_PARTICIPATION` (`:65-66`), 조립 `build_tranche_plan` (`:428`)·`solve_ladder_base` (`:356`)·`plan_reap_targets` (`:583`).
- **스타터(즉시 소량) 경로는 미배선**: `PLAN.md:29` STR-4 가 "확신 등급 상위 즉시 스타터, 시나리오 자리에서 본 물량 / leg2·3 을 resting LIMIT 로 일치(현행 터치 후 MARKET)" 로 열려 있다.

### 2-7. US 밴드·체결 게이트

- US 밴드 상태 4종 `WATCH`/`IN_BAND`/`TRIGGERED`/`ABORTED` (`entry/us_entry_band.py:71-77`), intent 5종 `IMMEDIATE`/`ENTER_BAND`/`WAIT`/`ABORT`/`WATCH` (`:491-495`).
- WAIT-BETTER 신호 7종: `WB-RVOL-DECAY`·`WB-ATR-EXT`·`WB-LEVEL-GAP`·`WB-HOLD-N`·`WB-SPREAD`·`WB-TIME-MIN`·`WB-RETEST-TOUCH` (`:159-165`). 기본 대기 `DEFAULT_US_BAND_WAIT_GAP_ATR = 0.3` (`:324`) · `DEFAULT_US_BAND_WAIT_MAX_TICKS = 6` (`:328`), env `US_SHADOW_BAND_WAIT_*` (`us_shadow_runner.py:16-17`).
- **FILL_GATE 3종**(`execution/us_shadow_book.py:290-293`, 적용 `:1301-1370`):
  ① `fill_rejected_rung_not_below_average` — 체결가 ≥ 현 평단이면 거절(물타기 방지)
  ② `fill_rejected_realized_cost_r` — **체결 시점** 재평가 `realized_cost_r(fill, stop) > max_fill_cost_r`(기본 0.35) 거절
  ③ `fill_rejected_stop_atr_floor` — 혼합 평단 기준 스톱거리가 ATR floor 미달이면 거절

### 2-8. 부재/미확인 (§2)

- `ENTER_SMALL` 생성 지점 미발견(inspected scope: `entry/entry_decider.py`).
- `conviction.py:235` sideways floor = **미검증 prior**(README 한계절).
- `activation_engine.py:26` — RVOL 측정 불가 시 hard-block 여부 "결손 = 미확인".
- `retest.py:94` — 레벨/저가/종가 None·비유한·≤0 이면 확인을 False(보수)로.
- 밴드 prior(BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0%) 실측 재교정은 `PLAN.md:36` STR-7 미완.

---

## 3. 사이징

### 3-1. 1R 예산·명목 캡 (`shared/quant/risk_sizer.py`)

| 항목 | 값 | 줄 |
|---|---|---|
| `risk_per_trade_pct` | 0.5 (env `SIZING_RISK_PER_TRADE_PCT`) | `:128`, 로더 `:565` |
| `max_position_pct` | 20.0 (env `SIZING_MAX_POSITION_PCT`) | `:129`, `:566` |
| tier ATR 배수 | mega 1.0 / large 1.2 / mid 1.5 / small 2.0 / micro 2.5 | `:41-47` |
| 기본 tier | `large` | `:48` |
| `atr_mult_fallback`(unknown tier) | 2.0 | `:133` |
| `zone_stop_buffer_atr` | 0.5 | `:137` |
| `structure_buffer_atr` | `DEFAULT_STOP_BUFFER_ATR` = 0.4 | `:71,141` |
| `stop_min_atr`(SWING) | 1.0 | `:72,145` |
| `stop_min_atr_day` | 0.5 | `:78,149` |
| `max_participation_pct` | `DEFAULT_MAX_PARTICIPATION_PCT` = **1.0% ADV** (env `KR_MAX_PARTICIPATION_PCT`) | `shared/quant/slippage.py:129`, `risk_sizer.py:156,575` |

### 3-2. `size_long` 계산 체인 (`risk_sizer.py:255-445`)

1. `structure_stop` ∧ `support_floor` 동시 지정 = `ValueError`(호출부가 전략 `stop_source` 로 택일) `:293-297`.
2. 비유한/≤0 입력 → `invalid_inputs` 무진입 `:304-314`.
3. 기본 stop = `entry - atr_mult(tier)×ATR`, basis `atr_tier` `:316-318`.
4. 구조 경로: `stop = structure_stop - 0.4×ATR`, basis `structure`; min-floor 적용 시 `structure+floor` (`:325-344`, floor 커널 = `setup_geometry.apply_stop_atr_floor` — 스캐너 표시 stop·US 계획과 **한 구현**).
5. zone 경로: `support_floor - 0.5×ATR`, **lowering-only** (ATR stop 보다 깊을 때만) `:349-357`.
6. `per_share_risk = entry - stop` (재계산 — zone-floored 깊은 stop 에서 qty 미축소 버그 수리) `:366`.
7. **`risk_amount = equity × 0.5% × risk_multiplier`** — 배수는 예산에만 곱하고 stop 기하는 불변 `:367-369`.
8. `raw_qty = floor(risk_amount / per_share_risk)`; <1 → `risk_budget_below_one_share` `:370-375`.
9. notional cap: `qty×entry > equity×20%` → clip, `capped_by="max_position"` `:377-388`.
10. participation cap: ADV 주어지면 `1%×ADV` 로 clip, 동시 적용 시 `"max_position+participation"` 로 **둘 다 기록** `:390-414`. ADV 부재 = 미적용 + `participation_pct=NaN`(조용한 강등 금지).
11. 결과 스탬프는 진입 저널 `ENTRY_SNAPSHOT.feature_snapshot.entry_meta.liquidity` 와 deny 원장 `features` 로 영속 `:290-292`.

### 3-3. 등급 배수 (`entry/conviction.py`)

5축 결정론 점수(각 -1/0/+1) → 등급 (`:89-161`):
①confluence: `key_levels.support_zone_count ≥ 2` → +1 (`:112-113`, `confluence_min_count=2` `:47`)
②rvol: 밴드 == CONFIRMED → +1 (`:115`)
③trend: `STOCK_TREND_UPTREND` +1 / `DOWNTREND` -1 (`:118-123`)
④sector: `SECTOR_LEADING` +1 / `SECTOR_LAGGING` -1 (`:127-132`)
⑤extension: `(entry-trigger)/trigger×100` ≤ 1.0% → +1 · > 2.5% → -1 (`:134-146`, 임계 `:48-49`)

등급 경계 `grade_a_min=3`·`grade_b_min=1` (`:42-43`), 배수 A 1.5 / B 1.0 / C 0.5 (`:44-46`, 단조 A≥B≥C 를 `__post_init__` 강제 `:63-67`). 전략별 `StrategySpec.grade_risk_mult` 오버라이드 우선 (`:157-160`). env = `CONVICTION_GRADE_A_MIN`·`GRADE_RISK_MULT_A/B/C` 등 (`:164-180`).

### 3-4. 컨텍스트 곱수 체인 (`conviction.py:183-310`)

`final = clamp(grade_mult × vol_mult × regime_mult × overheat_mult, 0.25, 2.0)` (`:304-307`)

| 축 | 규칙 | 값 | 줄 |
|---|---|---|---|
| vol-targeting | `clamp(12.0 / realized_vol_annual_pct, 0.5, 1.5)` | target 12.0% | `:192-194`, `:279-284` |
| regime × BREAKOUT | bear 0.6 · sideways 0.8 | | `:195-196`, `:287-291` |
| regime × 非BREAKOUT | bear 0.8 · sideways 0.9 (R4, 구 1.0 폐기) | | `:201-202`, `:292-298` |
| RSI 과열 | ≤70 → 1.0 · ≥85 → floor 0.6 · 사이 선형 | | `:206-208`, `:299-303` |
| 체인 clamp | [0.25, 2.0] | | `:209-210` |

신호 부재 = 1.0(중립·honest). 레짐 감쇠 하한 0.5 를 `__post_init__` 가 강제 `:234-241`.

### 3-5. 포트폴리오 allocator (`risk/portfolio_allocator.py`)

- 총 R 예산 기본 `_DEFAULT_PORTFOLIO_RISK_BUDGET_PCT = 6.0%` — `RiskParams.portfolio_heat_limit_pct`(6.0)와 정합 `:28-31`.
- `budget_r = equity × pct/100 × drawdown_throttle(signed_dd).multiplier` `:115-116`; 비유한 곱 = `ValueError` `:117-120`.
- ranked-priority 소진, 초과분 축소(`budget_constrained`)·0, **증액 없음** `:96-97`. 심볼 중복 = fail-loud `:98`.
- ADV 참여율 cap 재export `_DEFAULT_MAX_PARTICIPATION_PCT` (SSOT = `shared/quant/slippage`) `:32-36`.
- `shadow_only: bool = True` 기본 — **cap-dict 는 SHADOW 생산자**이고 주문 qty 를 바꾸지 않는다고 모듈 docstring 이 선언 `:1-6`, `:91`.

### 3-6. 명목자본(shadow)

- KR: 자본곡선 shadow 명목 = `STRATEGY.md:29` "현 2,000만원". 코드상 equity 소싱은 `RiskContext`/`order_loop` 주입(§5).
- US: `US_SHADOW_EQUITY_USD` 기본 100,000 (`us_shadow_runner.py:8,1002`).
- 단일 장부 합산 = `portfolio/capital_accounting.compose_shadow_nav_krw` (`:335-380`) — KR(KRW) + US(USD×FX). `kr=None` → `nav_basis=US_ONLY` 로 **KR 항 제외**(0 가산 아님 = 더 빡빡) `:345-347`. FX 비유한/≤0 = `ValueError` `:357-358`. KR 당일 실현은 US 거래일 첫 판독값으로 **동결**(`kr_realized_today_override`) — ET/KST 롤 차이로 hold 가 스스로 풀리던 경로 차단 `:351-355`.

### 3-7. 부재/미확인 (§3)

- `PLAN.md:31` **STR-14**: rr·market_band·dd·streak 곱수가 `context_multipliers` 체인에 **미통합**(문서 곱수 4종 코드 미반영, `STRATEGY.md:322` 감사 요지 ①).
- `PLAN.md:27` STR-2 잔여: **US 사이징 분모가 `US_SHADOW_EQUITY_USD` 고정** — 합산 NAV 비례 아님.
- allocator 의 sector/correlation/liquidity/regime/gross cap 은 후속(`portfolio_allocator.py:8-10`).

---

## 4. 포지션 관리 (`stockbot/position/`)

### 4-1. `PositionManager.manage` 분기 순서 전수 (`position_manager.py:141-722`)

| 순 | 분기 | 조건 | 결과 | 줄 |
|---|---|---|---|---|
| 0 | forecast 1회 계산 | `winner_conviction_modulated ∨ pyramid_conviction_gated ∨ reverse_signal ∨ dynamic_tp ∨ promote` 중 하나라도 ON | `lean`·`n_axes`·`_fc_trace` | `:154-190` |
| 0b | 레버 변조 | `modulate_levers`(trail_r·chandelier·arm_r·giveback_frac·stall_bars) | eff_* | `:201-215` |
| 0c | 동적 TP | `modulate_tp_ladder`(tp1_r·tp1_frac·tp2_r·tp2_frac) | eff_tp* | `:216-228` |
| 0d | TP1 발동가 | `tp1_target_price(entry, r, eff_tp1_r, anchor, target_at_entry)` | tp1_price | `:231-233` |
| 1 | already flat | state == EXITED | HOLD `already_exited` | `:236-242` |
| 2 | 불신 틱 | `not data_ok ∨ not isfinite(price)` | HOLD `data_unreliable_hold`, **state 불변** | `:247-253` |
| 3 | 보호 스톱 | `price ≤ current_stop` | FULL_EXIT `stop_hit` @ stop | `:258-264` |
| 3.4 | giveback | MFE ≥ `giveback_arm_r`(1.0) ∧ 고점대비 반납 ≥ `eff_gb_frac`(0.4) | FULL_EXIT `giveback` @ 관측가 | `:276-291` |
| 3.42 | 역신호 | EXIT lean ∧ structure 붕괴 ∧ MFE < 0.5R | FULL_EXIT `reverse_signal` | `:300-319` |
| 3.43 | 구조 트레일 | INITIAL_RISK ∧ price<tp1 ∧ MFE ≥ `structure_lo_raise_arm_r`(0.5) ∧ `structure_trail_lo(live_swing_low, mark)` 존재 | TRAIL `structure_lo_raise` | `:350-368` |
| 3.45 | 부분 손절 | **기본 OFF** · INITIAL_RISK ∧ 미실행 ∧ price<entry ∧ (entry-price) ≥ 0.6R | PARTIAL_EXIT `partial_risk_cut`(잔량 50%) | `:388-405` |
| 3.5 | 본전 arm | INITIAL_RISK ∧ price<tp1 ∧ MFE ≥ `eff_arm_r`(0.35) ∧ 잠금레벨 < 마크 | TRAIL `breakeven_armed` | `:424-435` |
| 4 | TP1 | INITIAL_RISK ∧ price ≥ tp1_price | PARTIAL_EXIT `tp1_partial_breakeven_stop`(40%) + stop→BE | `:472-489` |
| 5 | TP2 | TP1_LOCKED ∧ price ≥ `tp_target(entry,r,eff_tp2_r)` | PARTIAL_EXIT `tp2_partial_start_trail`(잔량 50%) → RUNNER | `:492-513` |
| 6 | RUNNER 트레일 | 후보 = max(fixed-R, chandelier, 구조) > 현 stop, `should_defer_trail_raise` 미발동 | TRAIL `trail_raise` | `:518-578` |
| 6.5 | 피라미딩 | `_maybe_pyramid` 6게이트(§4-3) | ADD `pyramid_add` | `:597-599` |
| 6.6 | 스윙 승격 | `should_promote_to_swing`(MFE≥1.0R, ADD lean, bars_held≥0) | PROMOTE_TO_SWING | `:604-619` |
| 6.7 | 재시나리오 | 스냅샷 존재 ∧ RAISE_TARGET/RAISE_STRUCTURE/remap | RESCENARIO | `:629-687` |
| 7 | time-stop | `bars_held` 있고 `compute_time_stop` TIME_EXIT | FULL_EXIT `time_stop` | `:695-714` |
| 8 | 그 외 | | HOLD `hold` | `:717-722` |

**우선순위 lattice** = P0 청산안전 > P1 EXIT > P2 PARTIAL > P3 TIGHTEN (`:329-332`) — M-L1 정정으로 구조 TIGHTEN 이 giveback/reverse EXIT 뒤로 이동.
미선택 분기는 `_reject()` 로 `ManageAlternative` 원장에 남는다(무성 보류 금지, `:724-736`, 직렬화 `models.py:666-672`).

### 4-2. `ManageParams` 기본값 전수 (`position/models.py:69-226`)

| 필드 | 기본 | 줄 | env |
|---|---|---|---|
| `tp1_r` / `tp1_fraction` | 1.0 / 0.4 | `:75-76` | `TP1_R`/`TP1_FRACTION` `:747-748` |
| `tp2_r` / `tp2_fraction` | 2.0 / 0.5 | `:77-78` | `TP2_R`/`TP2_FRACTION` `:749-750` |
| `trail_r` | 1.0 | `:79` | `TRAIL_R` `:751` |
| `chandelier_mult` | 3.0 (None=off) | `:86` | `TRAIL_CHANDELIER_MULT` `:753` |
| `arm_r` / `lock_r` | **0.35** / 0.0 | `:92-93` | `ARM_R`/`LOCK_R` `:754-755` |
| `giveback_arm_r` / `giveback_frac` | 1.0 / 0.4 | `:99-100` | `GIVEBACK_*` `:756-757` |
| `time_stop_stall_bars` / `min_mfe_r` | 5 / 0.5 | `:105-106` | `TIME_STOP_*` `:758-759` |
| `pyramid_max_adds` / `size_ratio` / `arm_r` | 3 / 0.5 / 1.0 | `:117-119` | `PYRAMID_*` `:764-766` |
| `pyramid_conviction_gated` / `_add_thr` | True / 1.2 | `:125,129` | `PYRAMID_CONVICTION_*` `:767-770` |
| `catalyst_conviction_enabled` | True | `:135` | `CATALYST_CONVICTION_ENABLED` `:771` |
| `w_catalyst` / `catalyst_cap` / `severity_scale` | 0.4 / 0.4 / 30.0 | `:141-143` | `CATALYST_W`/`_CAP`/`_SEVERITY_SCALE` `:773-774,785` |
| `velocity_catalyst_severity` / `_max_age_sec` | 10.0 / 23400.0 | `:150-151` | `VELOCITY_CATALYST_*` `:777-780` |
| `interpretation_catalyst_max` | 5.0 | `:154` | `INTERPRETATION_CATALYST_MAX` `:781` |
| `interpretation_add_veto_enabled` | True | `:157` | `INTERPRETATION_ADD_VETO_ENABLED` `:783` |
| `w_sector` / `sector_cap` | 0.3 / 0.3 | `:163-164` | `SECTOR_BIAS_W`/`_CAP` `:775-776` |
| `winner_conviction_modulated` | True | `:167` | — |
| `structure_lo_raise_enabled` / `_arm_r` | True / **0.5** | `:169,175` | `STRUCTURE_LO_RAISE_ARM_R` `:762` |
| `reverse_signal_enabled` / `_min_mfe_r` | True / 0.5 | `:178-179` | — |
| `dynamic_tp_enabled` | True | `:181` | — |
| `promote_to_swing_enabled` / `min_mfe_r` / `min_bars_held` | True / 1.0 / **0** | `:183-187` | — |
| `rescenario_enabled` / `_min_mfe_r` | True / 0.5 | `:190-191` | — |
| `strategy_remap_enabled` / `_min_mfe_r` | True / 0.5 | `:193-194` | — |
| `trail_defer_enabled` / `danger_r` | True / 0.35 | `:197-198` | — |
| `runner_structure_trail_enabled` / `buffer_atr_mult` | True / 0.3 | `:205-206` | — |
| `risk_cut_enabled` / `trigger_frac` / `frac` | **False** / 0.6 / 0.5 | `:217-219` | **의도적 env 제외**(live 영속 미배선 — 재기동 재컷 위험) `:740-743` |
| `tp1_anchor` | `"r_multiple"` (허용 `structure_target`) | `:66,226` | `TP1_ANCHOR` |

`__post_init__` 가 비유한/≤0 을 boot fail-loud 로 거부 (`:228-240` 이하).

**W2-1 실사고 근거 각인**(`:170-175`, `position_manager.py:334-349`): 구 구조 트레일이 `position.structure_lo`(계획 좌표)를 썼고, 2026-09-04 KR 실체결 2/2 에서 진입 +87초/+98초에 stop 이 그 레벨 0.1% 아래로 붙어 실리스크:사이징R = **1:21 · 1:2.4** 로 계획 리스크가 소멸. 수리 = 소스를 **확정 스윙 저**(`ctx.live_swing_low`)로 교체 + MFE arm 0.5R.

### 4-3. 피라미딩 6게이트 (`position_manager.py:738-821`)

순서대로 (하나라도 실패 → None, 다른 액션에 양보):
① `pyramid_count < pyramid_max_adds`(0 = 기능 off) `:751-756`
② LLM 해석 `interpretation_add_caution` veto (게이트 = `interpretation_add_veto_enabled`) `:760-763`
③ 신고가 갱신 `price > high_water_price`(동일 고점 재터치는 강세 아님) `:766-771`
④ `mfe_r ≥ pyramid_arm_r`(1.0R = BE 확보) `:774-780`
⑤ conviction lean == ADD (`pyramid_conviction_gated`) `:788-793`
⑥ `new_avg > current_stop` ∧ `new_stop < new_avg`(Position 계약) `:801-815`
수량 = `max(1, floor(직전 leg × 0.5))`, 직전 leg = `qty_initial`(첫 추가) 또는 `last_add_qty` `:794-796`. 새 스톱 = `pyramid_new_stop(new_avg, total_1r_krw, new_qty, current_stop)` = **총-1R 고정·raise-only** `:807`.
상호작용 각인: high_water 는 max 유지 → giveback 분모가 new_avg 상승으로 축소돼 **giveback 이 더 민감해진다**(보수) `:590-592`.

### 4-4. `ManageContext` 입력 생산자 (④ 런타임 조립 확인)

| 축 | 생산자 | 줄 |
|---|---|---|
| `last_price`·`vwap`·`day_high`·`day_low` | `PriceSnapshot` 직독 | `shadow_lifecycle.py:4484,4488` |
| `data_ok` | `snapshot.has_finite_price() ∧ (stop_hit_now ∨ not stale)` — **stale+스톱아래는 청산 허용**(비대칭) | `:4485`, 근거 `:4435-4441` |
| `bars_held` | `len(sp.seen_trading_dates)-1`, 세션 게이트 통과 후에만 가산 | `:4420-4423` |
| `rvol` | `indicators.get_rvol(sym, today_volume=snap.volume)` | `observe_loop.py:2116-2118` |
| `rsi` | `indicators.get_rsi(sym)` (같은 baseline piggyback·추가 fetch 0) | `:2119` |
| `regime_state` | pass-level closure(KOSPI 폴백) | `:2111-2112`, 주입 `:2186` |
| `pattern_snapshot` | `reeval_patterns(indicators.get_completed_bars(sym))` | `:2120-2127` |
| `live_swing_low` | `indicators.get_intraday_swing_low(sym)`, **`intraday_bars_degraded` 면 폐기** | `:2128-2142` |
| `orb_low/high` | `pos.orb_low/high`(진입 동결) | `shadow_lifecycle.py:4493-4494` |
| `positive_catalyst_severity` | `positive_catalyst_severity(_check_news_once(sym))` — 패스당 심볼당 DART 1콜 캐시 | `observe_loop.py:2101-2105,2147-2149` |
| `sector_strength` | `normalize_sector_strength(sector_rs_lookup.get_sector_rs(sym))` | `:2153-2157` |
| `news_velocity_surge`·`_age_sec` | 보유 심볼의 이번 패스 candidate 직독(`TAG_NEWS_VELOCITY`·`key_levels.catalyst_age_sec`) | `:2158-2162` |
| `interpretation_catalyst_severity` | `load_severity_map(interpretation_path).get(sym)` | `:2163-2168` |
| `interpretation_add_caution` | `load_add_caution ∨ load_us_event_soon ∨ load_kr_earnings_soon` | `:2169-2179` |

**decider fetch 0** red line: 전 축은 caller-computed 이고 `PositionManager` 는 소비만 한다(`models.py:594-599`).

### 4-5. 세션 창·조기 청산

- 관리 세션 게이트: `is_kr_manage_session(now)` 미통과면 **즉시 반환**(관리·체결·bars_held 가산 전부 없음) `shadow_lifecycle.py:4394-4395`. 근거 = 2026-08-03 자정 오청산 실사고(달력 자정마다 +1 되는 유령 거래일로 TIME_STOP 오발화) `:4385-4392`.
- 세션 상수 (`markets/kr/calendar/market_session.py`): 연속매매 09:00–15:20 (`:58-59`) · 일봉 확정 15:30 (`:60`) · **관리 윈도우 종점 15:40** (`:68`) · 점심 억제 11:30–13:00 (`:76-77`) · 아침 프라임 09:00–09:30 (`:74-75`).
- EOD 하드컷 = **15:19**(`position/eod_flatten.py:24`, env `EOD_FLATTEN_HHMM`, 범위 [09:00,15:20) `:38-41`). 근거 = KAIS 2022 마감 동시호가 구간39 반전 -0.0267% (`:4-6`).
- **조기 청산 경로**(`consider_*` 진입점, `shadow_lifecycle.py`): `consider_stale`/`_key` `:5035,5043` · `consider_operator_exit` `:5123` · `consider_eod` `:5172` · `consider_close_confirm_break` `:5260` · `consider_anticipatory`/`_key` `:5396,5406` · `consider_news_invalidation`/`_key` `:5439,5457` — **6종**(stale·operator·EOD·종가확정이탈·선제손절·뉴스무효화). `consider_manage_key` 본체의 time_stop·giveback·reverse_signal 은 §4-1 격자 안.
- 뉴스 무효화 (`position/news_invalidation.py`): 즉시청산 카테고리 9종 `:45-57` = `audit_rejection`·`embezzlement`·`delisting`·`bankruptcy`·`trading_halt`(block 등급 severity ≤ -70) + `capital_reduction`·`rights_issue`·`dilutive_bond`·`unfaithful_disclosure`(warn -40~-50). **제외 명시**: 5%룰 대량매도(키워드 부재)·`inquiry`·`litigation`(방향 불명 = 승자컷 위험) `:42-44`.
  - 폴 주기 `DEFAULT_NEWS_CHECK_INTERVAL_SEC = 300.0` (`:63`, env `NEWS_CHECK_INTERVAL_SEC`, 소비 `observe_loop.py:4517`·`order_loop.py:8295`).
  - `enabled=True` 기본 `:70`, `require_block_grade=False` 기본(화이트리스트 매칭 자체가 트리거) `:78`.
  - Naver velocity 는 **트리거 아님**(텍스트 감성 오탐 차단, `:12-14`) — 관측 라벨로만.

### 4-6. US 위임 프로파일 (`execution/us_shadow_book.py:201-221`)

`us_manage_params(base)` = `replace(base, pyramid_max_adds=0, promote_to_swing_enabled=False, rescenario_enabled=False, strategy_remap_enabled=False)`.
끄는 이유(각각 명시): ①US book 에 추가매수 leg 체결 경로 없음 ②US 포지션에 DAY/SWING style 축 없음 ③보유 중 패턴 재판정은 KR 일봉/분봉 계약 ④US 전략 id 가 KR `strategy_spec` 레지스트리에 없음.
**나머지는 KR 기본 그대로**(giveback·reverse_signal·structure raise·trail_defer·dynamic_tp) — 입력 없는 축은 None-계약으로 자동 미발화 `:212-213`.
US 고유 3단(위임 밖): **스톱 관통 체결** · **계획 target** · **보유 세션 time-stop** (`execution/README.md` §4 마지막 항). US 는 `bars_held` 미주입 = KR 완료봉 time-stop 미발화 (`position/README.md` §4).

### 4-7. 부재/미확인 (§4)

- `models.py:87` pre-TP1 giveback(`arm_r`) = **미검증 prior**. `models.py:437,447` chandelier/트레일 스탬프 없는 구 포지션은 fixed-R 폴백.
- `exit_forecast.py:16,302` `regime_state=None`(264봉 미충족) → 레짐 축 bias 0.
- `anticipatory_exit.py:107` RVOL 미확인 = 보수 HOLD. `dynamic_manage.py:123` `bars_held=None` → 스윙 승격 항상 False.
- `risk_cut_*` 3필드는 live 영속 미배선(`PLAN` Phase L 잔여) — shadow 만 overlay (`models.py:740-743`).
- `PLAN.md:28` STR-3(단타 폐기: `eod_flatten` 경로 제거)·`:33` STR-16(SWING 60거래일 보유 상한 hard exit) 미구현.

---

## 5. 리스크·서킷 (`stockbot/risk/`)

### 5-1. Hard block 체인 — **순서대로 18개** (`risk_engine.py:272-296`)

`kill_switch → data_quality → equity_source_stale → proposal_valid → stop_loss → stop_width → min_rr → duplicate → max_positions → gross_exposure → portfolio_heat → daily_loss_limit → cumulative_drawdown → spread → liquidity → disclosure → rr_ratio → liquidation_buffer`
첫 히트에서 즉시 반환(`:292-296`), 블록이면 soft penalty 미수집(`:239-249`).

코드 어휘 `HardBlockCode` (`risk/models.py:13-53`): `KILL_SWITCH_ON`·`DATA_STALE_OR_CORRUPT`·`INVALID_PROPOSAL`·`MISSING_STOP_LOSS`·`DUPLICATE_POSITION`·`MAX_POSITIONS_REACHED`·`GROSS_EXPOSURE_EXCEEDED`·`DAILY_LOSS_LIMIT_REACHED`·`CUMULATIVE_DRAWDOWN_LIMIT_REACHED`·`EQUITY_SOURCE_STALE`·`SPREAD_TOO_WIDE`·`LIQUIDITY_TOO_LOW`·`DISCLOSURE_RISK`·`RR_BELOW_ABSOLUTE_MIN`·`LIQUIDATION_BUFFER_BAD`·`PORTFOLIO_HEAT`·`STOP_TOO_WIDE`·`RR_TOO_LOW`.

### 5-2. 임계 (`RiskParams`, `risk_engine.py:48-182`)

| 필드 | 값 | 줄 | env |
|---|---|---|---|
| `spread_max_pct` | 0.5 | `:52` | |
| `daily_loss_limit_pct` | **2.0** | `:53` | `DAILY_LOSS_LIMIT_PCT` `:200` |
| `cumulative_drawdown_limit_pct` | **8.0** | `:58` | `CUMULATIVE_DRAWDOWN_LIMIT_PCT` `:203` |
| `min_rr_ratio`(절대 floor) | 1.5 | `:59` | |
| `liquidation_buffer_pct` | 3.0 | `:60` | |
| `max_gross_exposure_pct` | **100.0**(무레버리지) | `:65` | `MAX_GROSS_EXPOSURE_PCT` `:206` |
| `portfolio_heat_limit_pct` | **6.0**(= allocator 총-R 예산) | `:70` | `RISK_PORTFOLIO_HEAT_LIMIT_PCT` `:209` |
| `max_stop_pct_day` / `_swing` | 0.03 / 0.08 | `:75-76` | `MAX_STOP_PCT_DAY/SWING` |
| `min_rr_day` / `min_rr_swing` | 2.0 / 3.0 | `:82-83` | `MIN_RR_DAY/SWING` |
| `max_positions` | **None (= off)** — "캡 값은 정책(owner 소관)" | `:90`, 근거 `:84-89` | `MAX_POSITIONS` |
| soft 임계 | rsi_overbought 70.0 · volume_ratio_min 1.2 · sector_score_weak 40.0 | `:171-173` | |
| soft 가중 | data_warn 12 · rsi 15 · mtf 20 · volume 10 · sector 10 · regime 15 · risk_flag 8(플래그당) | `:176-182` | |

**fail-CLOSED 검증**: `max_gross_exposure_pct`·`portfolio_heat_limit_pct` 가 비유한/≤0 이면 boot `ValueError`(NaN 비교가 cap 을 침묵 무력화한 교훈) `:99-111`. `max_positions` 는 bool 배제 + int≥1 `:115-122`. stop_pct 는 (0,0.5) `:149-158`, sleeve RR 은 (0,20) `:159-168`.
포트폴리오 4축 env 로더 SSOT = `load_portfolio_risk_limits` (`:185-212`) — 소비처 3곳(order 러너·KR 섀도우·US 섀도우)이 같은 키를 읽게 해 "단일 장부인데 한도가 갈리는" 드리프트 차단.

### 5-3. Kill 스위치 3상 (`risk/kill_switch.py`)

| 상태 | 판정 |
|---|---|
| ACTIVE | 파일 `active=true` — 신규 진입 차단 |
| INACTIVE | `active=false` |
| **손상/판독불가 → ACTIVE 로 강등**(fail-safe) | `:8-10`, `_load` `:66-70` |

- 활성화 = RiskEngine 일손실 트립 또는 수동; **해제는 수동만**(의도적 번거로움) `:3-4`.
- 원자적 쓰기(`write_json`) — 부분 파일 판독 차단 `:48-51`; deactivate 크래시 시 old(=active) 보존 `:58-61`.
- 경로 = `<DATA_STATE_DIR>/kill_switch.json`(공유 루트, 모드 파티션 아님), override `KILL_SWITCH_PATH` `:24-28`.
- **KR↔US 교차 판독**: US 섀도우 러너는 `read_active(US) or read_active(KR)` (`risk/README.md` §2 · `us_shadow_runner.py:44-46`).
- ⚠️ `PLAN.md:80` OPS-7 = kill 파일 경로 split-brain 봉쇄 미완. `PLAN.md:93` LIVE-10 = US kill 경로가 cwd 상대(`book.path.parent`) → 절대화 필요.

### 5-4. Entry freeze · trading arm

- `entry_freeze_gate.evaluate_gate` (`:52-60`): ENTRY 는 kill ∨ blocked union ∨ external 보유 ∨ entry_paused 로 차단, **EXIT 는 무조건 허용**(`:12-13` "there is no condition under which this gate blocks an exit"). union = `union_blocked_symbols(OSM, reconciler diverged, protective)` `:40-49`.
- `trading_arm` = 만료형 세션 확인, `require_trading_arm` 켜지면 arm 부재 = **fail-CLOSED** (`risk/README.md` §2). 경로 `<DATA_STATE_DIR>/trading_arm.json`, override `TRADING_ARM_PATH`.
- entry pause 판독도 손상 시 "정지"로 (fail-safe 동형).

### 5-5. US 등록 게이트 조립 (`app/us_shadow_runner.py:1060-1095`)

1. `compose_shadow_nav_krw(kr, us, fx_rate, fx_as_of, kr_realized_today_override=book.freeze_kr_realized_today(...))` `:1066-1070`
2. 실패(`ValueError`) → `nav_holds.append(US_NAV_UNAVAILABLE)` — **조용한 폴백 금지** `:1071-1073`
3. `book.observe_nav(...)` 가 anchor/peak 을 **구성분 쌍으로 저장 후 이 틱 환율로 재평가**(환율 변동 단독으로 DD 발화 방지) `:1075-1083`
4. `daily_loss_breached(daily_pnl_pct, limits.daily_loss_limit_pct)` → `US_PORTFOLIO_DAILY_LOSS` `:1086-1089`
5. `cumulative_drawdown_breached(...)` → `US_PORTFOLIO_DRAWDOWN` `:1090-1093`
6. `UsEntryRiskGate(...)` 조립 `:1095` — 판정식 = `risk/portfolio_gates.py`, 임계 = KR 과 같은 env SSOT (`execution/README.md` §4).
게이트 조립 실패 = **등록 전체 보류**이며 캡 무력화가 아니다(`UsEntryRiskGate.__post_init__` fail-loud).
US 진입 보류 게이트 3종 = kill(교차) · 단일 장부 리스크 · 이벤트 임박(`EVENT_GATE_UNREADABLE` 포함) (`us_shadow_runner.py:43-53`).

### 5-6. 부재/미확인 (§5)

- `RiskContext` 의 여러 축(`peak_equity`·committed open-risk·`live_equity`·`open_keys`)은 기본값이 "미배선 호출 = 비활성" — **실 가동 여부는 호출자가 채우는 값으로만 판정**(`risk/README.md` §5). 이번 조사에서 order_loop 실주입 전수는 **미확인**.
- `PLAN.md:30` STR-5: 누적 DD 차단 → 경고+0.5× 사이징 전환, 일손실 초과 시 `AUTO_KILL_ON_BREACH` 자동 트립 — **미배선**(현행은 hard block).
- `PLAN.md:32` STR-15: kill/일손실 발동 시 **미체결 BUY(resting LIMIT·사다리 leg) 전량 취소 미구현** — codex 감사 S0 등급.
- `PLAN.md:56` DAT-12: US 섀도우는 진입 시점 spread·RVOL 입력이 없어 `RiskEngine` 전체 체인을 적용 못 한다(S2-B 는 `portfolio_gates` 4판정식만).
- `PLAN.md:93` LIVE-10: US 실주문 러너의 일손실/DD 임계가 3%/10% 로 `RiskParams` SSOT(2%/8%)와 불일치.

---

## 6. 집행·저널·측정

### 6-1. 섀도우 체결 모델 (KR)

- **체결 모델 revision v3**(`shadow_lifecycle.py:170-171`): leg 체결가가 "무조건 계획가"에서 **"등록 후 관측된 위→아래 관통이 확인된 leg 만 계획가"**로 승격(2026-09-03, DK-18 S1②). 구 표본의 `LIMIT_TOUCH` 는 검증되지 않음.
- 판정 = `honest_leg_fill` (`:612-624`) + `seen_above_by_tranche`(tranche_id → 등록 이후 관측가가 leg trigger **위**에서 프린트된 적 있나) `:580-582`:
  - True = 위→아래 관통 = **계획가(trigger) 체결이 정직**
  - False/키 부재(UNKNOWN) = 놓일 때부터 marketable = **관측가 체결**
- 진입가 3분기 (`:3496-3498`): IMMEDIATE = slipped 관측가 · resting PULLBACK_LIMIT touch = 앵커 · marketable 사다리 leg = 관측가. high_water/low_water 도 이 체결가로 시딩 → **MFE 는 실제 프린트만 반영** `:3324-3325`.
- MARKET BUY 합성 체결가 = arrival↑(불리 slippage·size 항) + **KR 호가 정렬** `:1780`; 합성 체결 SSOT = `PaperBroker` 단일 엔진 `:767`.
- 진입 거부: 체결가 ≤ plan_stop 이면 `ENTRY_REJECTED_BELOW_STOP` 영수증 (`:3078-3083`).

### 6-2. 비용 모델

| 시장 | 항목 | 값 | 줄 |
|---|---|---|---|
| KR | commission_rate_pct | 0.015 (양측, % of notional) | `markets/kr/cost_model.py:55` |
| KR | tax_rate_pct | **0.20** (매도만; 2026-01-01 시행 KOSPI 0.05+농특 0.15 / KOSDAQ 0.20) | `:56` |
| KR | slippage_bps | 5.0 (MARKET 측당) | `:57` |
| US | commission_rate_pct | 0.25 (KIS US 온라인 요율) | `markets/us/us_cost_model.py:38` |
| US | sec_fee_rate_pct | 0.00206 (매도만, $20.60/1M, 2026-04-04~) | `:39` |
| US | taf_per_share_usd / cap | 0.000195 / 9.79 (FINRA 2026) | `:40-41` |
| US | slippage_bps | 5.0 (KR 동형 prior) | `:42` |

`PaperBrokerParams` 는 `DEFAULT_KR_COST` 에서 **필드 대 필드 파생** — 시뮬 체결 비용과 forward verdict net 이 드리프트 불가 (`execution/brokers/shadow_broker.py:78-90`). slippage 500bps 초과 = `PaperBrokerError`(퍼센트를 bps 로 오타 방지) `:101-109`.
`STRATEGY.md:322` 감사 요지 ⑯ = **KR 왕복비용 0.24 → 0.33%** 상향(S0 등급).

### 6-3. 주문 수명주기·안전 (KR/US, `execution/README.md`)

- 발주 유일 지점 2클라이언트 = `brokers/kis_order_client.py`·`us_kis_order_client.py`, 호출자 = `app/runtime/order_loop.py`(KR)·`app/us_order_runner.py`(US).
- **3중 게이트 기본 잠김**: `KIS_ENV=prod ∧ ENABLE_TRADING=true ∧ CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND`, 조건별 각자의 `OrderGateError`/`UsOrderGateError`.
- **발주 재시도 금지**(`retry_on_transport_error=False`·`retry_on_rate_limit=False`), 제출 실패 = OSM UNKNOWN(fail-closed) — 성공으로 강등 안 함.
- 스톱 래칫 = leg 회수: 스톱이 오르면 사유 무관 새 스톱 이하 미체결 지정가 leg 취소(`_reap_pending_under_stop`) — 계획 무효화 아님.
- US 게이트 회계 영속: book `equity` 블록(`realized_net_usd_today`·`today_trading_date`·`peak_nav_krw`·`session_anchor_nav_krw`·`anchor_trading_date`)이 재기동 후 일손실·누적 DD 를 잇는다. peak 은 HWM 이라 날짜 리셋 없음.
- **US 주문 러너 현재 미기동**(`execution/README.md` §7 · `app/README.md` §9).

### 6-4. 저널·코호트·측정 (`stockbot/learning/`)

| 산출 | 모듈 |
|---|---|
| TradeEvent 원장 | `exit_attribution/journal_writer.py`(`TradeJournalWriter`·`trade_events_filename()`), sink `trade_journal_sink.py` |
| ClosedTrade | `exit_attribution/closed_trade_builder.build_closed_trades_with_diagnostics()` |
| 청산 사유 분류 | `exit_attribution/exit_reason_map.map_exit_reason()` |
| net-R 코호트 | `exit_attribution/cohort_report.build_cohort_report()` + `trade_journal_cohort.build_cohort_stats()`·`prior_write_gate()` |
| 거부 원장 | `deny_ledger.py`·`us_entry_deny.py`·`gate_funnel.py` |
| 파티션 retention | `exit_attribution/retention.py`(`plan_partition_dir`·`RetentionPolicy`) |
| 과적합 게이트 | `overfitting.py:165 deflated_sharpe_ratio` · PBO/purged PBO = `measurement/reject_tracker/backtest_overfitting_runner.py:160-166,480,570` (DSR 유의 > 0.95) |
| 다중검정 | `multiple_testing.py`(BH/BHY FDR) · CV `cross_validation.py`(walk-forward·purged CPCV) |
| 리플레이 | `measurement/historical_replay.py`·`full_chain_replay.py`·`manage_resim.py` |

불변식: **trade-inert**(진입·청산 결정에 값 주입 0) · look-ahead 차단(as-of 게이트·triple_barrier first-touch) · **비용 미배선이면 `net=None`**(0 강등 금지) · 오염 코호트 fail-closed (`learning/README.md` §4).

### 6-5. EOD 배치 4종 (무엇을 만드나)

| 스크립트 | 산출 | 슬롯(KST) | 호출자 |
|---|---|---|---|
| `scripts/run_daily_digest.py` | 당일 청산 집계 — 건수·전략별 net-R(+gross 병기)·종목별 복기·거버너 스냅샷 → 텔레그램/stdout | 16:20 (`DAILY_DIGEST_SLOT_KST`) | 분석 워커 `_DAILY_DIGEST_BATCH` |
| `scripts/run_eod_verdict.py` | 오늘 premarket reject 코호트 forward verdict → over-filter 리포트 | 16:00 (`EOD_VERDICT_SLOT_KST`) | 워커 `_run_eod_verdict_once` |
| `scripts/run_eod_cohort.py` | `cohort_report_<date>.json`(setup_archetype 별 net-R, 파티션 span-glob 전체 누적) | 03:00 (`EOD_COHORT_SLOT_KST`) | 워커 `_EOD_COHORT_BATCH` |
| `scripts/run_retention.py` | 닫힌 `trade_events-<date>.jsonl` 90일 후 gzip(**삭제 금지**·감사 필수) + 런타임 로그 age 컷 + chart_series 미참조 revision 정리. `--apply` 없으면 dry-run | launchd/수동 | `com.stockbot.v3.trader.retention.plist` |
| (+1) `scripts/run_eod_review.py` | 로컬 LLM 매매 회고 브리핑(당일 복기·자가회고·owner 브리핑) | 16:10 (`EOD_REVIEW_SLOT_KST`), **verdict 슬롯 완료 후** | 워커 `_EOD_REVIEW_BATCH` |

전부 READ-ONLY(로컬 jsonl/dashboard.json 읽기 + 리포트 쓰기), KIS/계좌/주문 무접촉. launchd plist 는 구 macOS 배포 전용이고 **현행 실행 경로는 Windows 분석 워커 in-process 슬롯**(각 docstring 명시).

### 6-6. 부재/미확인 (§6)

- **MinBTL 코드 구현 0**: `stockbot/**/*.py` 에서 `minbtl|min_btl|minimum backtest length` 검색 결과 0건. 규칙은 `STRATEGY.md:259`(5년→독립구성 ≤45, 2년→≤7)와 `PLAN.md:20`(S4 게이트)에만 존재 = **①문서 의도 층**. DSR·PBO 는 ②코드 존재 확인.
- `trade_journal_sink.py:27` — 비용 미배선이면 net 이 항상 None → `build_cohort_stats` 가 전부 ineligible 로 필터.
- `measurement/entry_selection_report.py:31` — 양측 **gross-R 만** 비교(`net_available=False`).
- `reject_tracker/verdict.py:65`·`verdict_runner.py:536` — 분봉 probe 실패/미배선이면 EOD-only DEGRADED 또는 UNKNOWN.
- `PLAN.md:69` MEA-10 = replay 산출이 라이브를 덮어쓸 수 있는 가드·resim n=0 위장·"LIVE funnel" 라벨 정직화가 S4 선행 조건.

---

## 7. 데이터 처리 파이프라인

### 7-1. 데이터 계층 (`shared/paths.py:264-276`)

| 디렉터리 | 성격 |
|---|---|
| `data/state` | 시나리오 큐·워치리스트·북 (재기동 복구용 내부 영속) `:265` |
| `data/ledger` | 체결·포지션·realized 원장 `:266` |
| `data/learning` | thesis·측정·forward 학습 저널 `:267` |
| `data/observe` | 스캔 산출·reject·factor 관측 `:268` |
| `data/inbox` | **owner 가 넣은 원본 자산**(증권사 리포트 PDF) — 봇이 지우지 않음, 처리 후 `processed/` 이동만 `:272` |
| `data/knowledge` | `:276` |

### 7-2. 소스별 수집·저장·신선도 (표 1)

| 소스 | 어댑터 | 수집 주기/트리거 | 저장 위치(리졸버) | 신선도·stale 규칙 · look-ahead 방지 |
|---|---|---|---|---|
| KIS KR 시세(현재가·호가) | `markets/kr/sources/kis_quote_feed.py`·`kis_order_book_provider.py` | 러너 틱(idle 정책 = 기본 120s, 범위 [10, 300] `app/runtime/idle_policy.py:66-69`) | in-memory + 스냅샷 | `snapshot.age_sec` > `_max_snapshot_age_sec` → `data_ok=False`(단 스톱 아래면 청산 허용) `shadow_lifecycle.py:4443-4454` |
| KIS KR 분봉/일봉 | `markets/kr/feed/kis_minute_records.py`·`kis_daily_records.py` | 지표 요청 시 | 캐시 | **완료봉만**(`get_completed_bars`), `intraday_bars_degraded` 면 swing_low 폐기 `observe_loop.py:2137-2141` |
| KRX/pykrx 아카이브 일봉 | `markets/kr/sources/krx_ohlcv.py`·`krx_ohlcv_cache.py`·`archive_daily_source.py` | 스캔 슬롯·백필 | `market_ohlcv_cache_dir()` | `bar_integrity.daily_series_integrity` 로 "있어야 할 봉이 있나" 판정; 15:30 이후 당일 일봉 확정 `market_session.py:60` |
| KRX 유니버스 | `krx_universe.py` | 스캔 시 | — | 시총 하한 1,000억 KRW(`STRATEGY.md:42`) |
| KR 유동성 하한(재교정) | `measure_kr_liquidity_floor.py` | 월 경계 | `kr_liquidity_floor_path()` | 원장 mtime 감시로 **장중 재판독**(`observe_loop.current_entry_confirm_params`) `entry_confirm.py:102-107` |
| DART 공시 | `markets/kr/sources/dart_client.py`, 판정 `signals/dart_disclosure.py` | **심볼당 300s**(`NEWS_CHECK_INTERVAL_SEC`) `news_invalidation.py:63`, 패스당 심볼당 1콜 캐시 `observe_loop.py:2101-2105` | — | ⚠️ **접수 시각 없는 당일 공시를 00:00 로 stamp = 룩어헤드** → `PLAN.md:55` DAT-11 미수리 |
| Naver 뉴스 | `markets/kr/sources/naver_news.py`, 워치 피드 `analysis/watchlist_disclosure_feed.py:41` POLL 300s | 300s | `data/observe` | velocity 는 **트리거 아님**(관측 라벨) `news_invalidation.py:12-14` |
| ECOS(한국은행) 매크로 | `markets/kr/sources/ecos_macro.py` | 미확인 | — | `macro_release_store` 는 append-only point-in-time — 관측 시점 이후 값으로 과거 덮어쓰기 금지 `market_data/README.md` |
| KR 시장 컨텍스트 폴백 | `markets/kr/market_context/market_context_builder.py:343` | `DEFAULT_MARKET_CONTEXT_FALLBACK_POLL_SEC = 300.0`(env `MARKET_CONTEXT_FALLBACK_SEC` `app/runner.py:704`) | 캐시(일봉) | fingerprint 로 실질 변화 판정 |
| yfinance US 일봉 | `markets/us/sources/yf_bar_provider.py`(`fetch_yf_daily_bars_bulk`) | US 프리마켓 스캔 21:00 KST 슬롯(자식 프로세스, timeout 2400s) `app/README.md` §2 | `us_market_ohlcv_cache_dir()` | **구조적 WARN**(비공식 API) `STRATEGY.md:46`; 룩어헤드 컷 = `market_data/us_gates.check_us_bars_quality` |
| NASDAQ 유니버스 | `markets/us/sources/nasdaq_universe.py` | 스캔 시 | `us_universe_master_cache_path()` | 시총 하한 3억 USD·20일 ADV ≥ 1,000만 USD `STRATEGY.md:42-43` |
| KIS US 시세 | `markets/us/sources/kis_us_quote_feed.py`·`kis_us_realtime.py` | `US_SHADOW_POLL_SEC` 기본 10.0 `us_shadow_runner.py:12` | — | **REGULAR 세션 관측만** 판정에 사용; 장외 폴은 mark 만 갱신 `us_shadow_runner.py:22-34` |
| SEC EDGAR 12종 | `markets/us/sources/sec_*.py` | `_MIN_CALL_INTERVAL_SEC = 0.10` rate limit `sec_edgar_client.py:79` | `us_sec_facts_dir()` 등 | — |
| FRED / 공식 매크로 | `fred_client.py`·`official_macro_releases.py` | 미확인 | `macro_release_store` | append-only PIT |
| VIX 기간구조 | `vix_term_structure.py:74` | `MIN_REFETCH_INTERVAL_SEC = 1800.0` | — | — |
| AAII 심리 | `aaii_sentiment.py:78` | `MIN_REFETCH_INTERVAL_SEC = 21600.0`(6h) | — | `FACTS_STALE_AFTER_DAYS=8`(`PLAN.md:83` OPS-11 시한폭탄 테스트) |
| Yahoo FX(USD/KRW) | **어댑터 파일 미특정** — 소비는 `us_shadow_runner` 의 `fx_rate` | 틱 | — | **환율 미확보/낡음 = 등록 자체 보류**(`fx_stale`) `us_shadow_runner.py:47-49` |
| 토스 실계좌 | `integrations/toss/read_only_client.py`·`scripts/ops/toss_position_poller.py:47-48` | live 90s / idle 300s | `portfolio/toss_account_ledger.py` | read-only |
| 데스크 관심종목 시세 | `analysis/quote_poll.py:83-85` | base 15s · active 7s · 장외 active 7s | `data/observe` | REST 한계 정직 표기 |
| 실시간 1분봉 | `market_data/bars/live_chart_bars.py` | WebSocket | `live_chart_bars_path()` → `data/state` | 현지 시각·정규장·순서·중복 정합 검증. ⚠️ 러너 상시 배선 **미확인**(`market_data/README.md` 한계절) |

### 7-3. 스캔 슬롯(수집 트리거 SSOT, `app/README.md` §2 = `runner._SCAN_SLOTS`)

`premarket_early` 06:30 · `premarket` 08:00 (PREMARKET) · `orb0906` 09:06 · `intraday1` 10:00 · `intraday2` 11:30 (INTRADAY) · **`us_premarket` 21:00~21:45 (US_PREMARKET)** · `measurement` 16:10 (MEASUREMENT). 한 tick 에 한 슬롯, 슬롯별 KST 창·catch-up·일자별 done 마커·**3회 실패 give-up**.
`us_premarket` 만 자식 프로세스(`python -m stockbot.app.us_scan_runner`, cwd=repo, timeout 2400s) — 6천 종목 yfinance 벌크를 매매 프로세스 메모리에 안 올림. NYSE 개장일(`UsTradingCalendar.is_open_day`) True 일 때만. exit 0 이어도 `US_PREMARKET_<거래일>.json` 이 갱신 안 됐으면 `us_scan_no_output` 실패 처리.

### 7-4. 무결성·품질 판정

- `market_data/gates/data_quality_gate.check_quality` → `QualityResult(corrupt_symbols, stale_symbols)` **분리 보고**(구 버전은 corrupt 만 실어 stale 이 조용히 통과했다) `:6-7,24-48`. `_is_stale(exact=True)` = "bar date ≠ 최신 완료 세션" (weekend/holiday-safe) `:129-135`.
- `bar_integrity.py`(순수·무IO, KR/US 공용) = `daily_series_integrity`·`intraday_series_integrity`·`expected_sessions_between`·`session_last_close`.
- 불변식: **STALE·CORRUPT·누락봉을 0·빈 상태로 강등하지 않고 사유 코드를 싣는다**(`market_data/README.md` 계약절).

### 7-5. 부재/미확인 (§7)

- 소스별 **정확한 수집 주기**는 모듈별로 흩어져 있고, 위 표에서 "미확인"으로 적은 칸(ECOS·FRED·FX 어댑터 파일)은 이번 범위에서 확인하지 못했다.
- `bars/kis_live_chart_stream.py` 의 확인된 소비자는 `scripts`·테스트뿐 — **러너 상시 배선 미확인**(`market_data/README.md`).
- `runner.py:147` — 06:30 슬롯의 새벽 KRX/pykrx 응답 가용성 **미검증**.
- `observe_loop.py:410~448` — sector RS·해석 severity·`kr_flow_state`·공식 거래대금 분모는 producer 부재 시 `None = 미배선 inert`.
- 개별 소스의 실제 API 키 보유 여부 = `미확인`(`markets/README.md` 한계절).

---

## 8. 부족한 것·완성 목표 (파이프라인 단계별)

### 8-1. `PLAN.md` 열린 ID → "무엇이 없어서 무엇을 못 하나"

**시나리오 단계**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| STR-6 (`PLAN.md:35`) | 11 플레이북 `stop_source` 완전 배선이 없어 → ATR-floor 단일 대체로 좌표가 눌리고 사건 기반 YES/WATCH/DISCARD 판정을 못 한다 |
| STR-16 (`:33`) | 거래일 기준 TTL·SWING 60거래일 상한이 없어 → 달력 TTL(24h/120h)이 휴장을 소모하고 스윙이 무기한 보유된다 |
| STR-13 (`:34`) | 07:00 주 스캔·08:30 catch-up 재배치가 없어 → 현행 06:30/08:00 슬롯이 `STRATEGY.md` §12 일과표와 불일치 |

**진입 단계**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| STR-4 (`:29`) | 스타터 + leg2/3 resting LIMIT 이 없어 → "확신 상위 즉시 스타터"를 못 하고, leg 체결이 터치 후 MARKET 이라 계획가 파리티가 깨진다. 피라미딩 arm 시 미체결 leg 회수·`pyramid_add_unwired` 정리·R 분모 parity 도 미완 |
| STR-7 (`:36`) | 밴드 실측 표본이 없어 → 3.0/1.5/1.0% prior 를 검증·교정 못 한다 |
| STR-11 (`:40`) | loose 사다리 조립 실패 시 shadow/live 거동 차이(PULLBACK_LIMIT 복원 vs no_submit) → parity 주장 불가 |
| STR-12 (`:41`) | 체결 defer 상태머신 ↔ 상·하한가 lock 계약 대조 미완 |
| MEA-1·2 (`:60-61`) | A등급 도달률 실측·강등/loose 사유 영속이 없어 → 등급 배수 단조성(A>B>C)을 검증 못 한다 |

**사이징 단계**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| STR-14 (`:31`) | 단일 최종배수 함수가 없어 → rr·market_band·dd·streak 곱수가 `context_multipliers` 밖에 있고 스타터·leg·피라미딩·ACCUMULATE 가 서로 다른 배수를 쓴다 |
| STR-1 (`:25`) | 토스 실계좌 NAV·`CAPITAL_DEPOSIT` 원장이 없어 → 입금이 수익으로 잡혀 HWM·DD 가 왜곡된다(flow-adjusted 미구현) |
| STR-2 (`:26-27`) | KR 섀도우 게이트가 US 노출을 안 보고 US 사이징 분모가 고정 → 단일 장부인데 heat 6% 를 합산으로 집행 못 한다 |

**관리 단계**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| STR-3 (`:28`) | DAY 슬리브·`eod_flatten` 제거가 안 돼 → 단타 규칙이 스윙 셋업 위에 얹히는 조합이 남는다(9/4 실측 39/479) |
| STR-9·10 (`:38-39`) | 배당락·관리종목·거래정지 캘린더와 실적발표 재평가 트리거가 없어 → 보유 중 이벤트 리스크를 선제 반영 못 한다 |
| DAT-10 (`:54`) | 신선도 임계 실분포 보정·live 경로가 없어 → `data_ok` 임계가 prior 그대로다 |

**리스크·서킷**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| STR-5 (`:30`) | DD 경고화·자동 kill 트립/자동 해제가 없어 → 8% DD 가 hard block 으로만 작동하고 일손실 초과가 자동 트립되지 않는다 |
| STR-15 (`:32`) | kill 시 resting BUY 취소가 없어 → **kill 이 걸려도 이미 놓인 지정가 leg 이 체결될 수 있다**(codex S0) |
| OPS-7 (`:80`) | kill 경로 split-brain 봉쇄 미완 → 두 프로세스가 다른 파일을 볼 위험 |
| LIVE-10 (`:93`) | US 러너 임계가 3%/10% → 단일 장부인데 시장별 한도가 다르다 |
| DAT-12 (`:56`) | US 후보에 결정 시점 spread/RVOL 생산자 없음 → US 에 `RiskEngine` 전 체인 적용 불가 |

**집행·측정**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| S4 (`:20`) | 리플레이 하네스·대조군 3종·MinBTL/DSR 게이트가 없어 → 가설별 net R 로 엣지 존재를 증명 못 한다 |
| MEA-3 (`:62`) | 슬리피지 분해 영속 없음 → 체결 품질을 사후 귀인 못 한다 |
| MEA-10 (`:69`) | replay 가 라이브 산출을 덮어쓸 수 있는 가드 부재 → S4 선행 |
| MEA-11 (`:70`) | shadow deny 스탬프·us_shadow_book 무배선·order 사다리 스탬프 누락 → 거부 코호트가 불완전 |
| LIVE-1~9 (`:91-100`) | TR_ID 현행화·모드 3종·실잔고 parity·부분체결 실증·귀속·사전 고정 기준·최종 감사 전부 미통과 → **실주문 0 유지** |

**데이터**
| ID | 없는 것 → 못 하는 것 |
|---|---|
| DAT-11 (`:55`) | DART `available_at` 필터 없음 → **당일 공시 00:00 stamp 룩어헤드**로 백테스트가 낙관 편향(codex S0) |
| DAT-2 (`:46`) | 섹터 RS 수치축 소스 없음(KRX 제거 후 omit) → conviction ⑤sector 축·`sector_bias`·후행섹터 강등이 **부재=0 으로 inert** |
| DAT-1 (`:45`) | 수급 종목 단면 예측력 미검증 → 가중 0 |
| DAT-6 (`:50`) | KR 일봉 백필 34세션 결손(381/415) → 리플레이 표본 구멍 |

**운영**
- OPS-11/12/13 (`:83-85`) = **현재 실패 중인 테스트 3종**(S2-A 회귀 전수에서 남은 유일한 실패군, `CLAUDE.md` §2 커서와 일치). OPS-14 (`:86`) = S2-A 후속(SPLIT_LATER 19파일·역행 간선 106건/28쌍).

### 8-2. `STRATEGY.md` 목표와 [U] 미검증 목록

**§0 목표(대표님 원문 `STRATEGY.md:9`)**: "시장을 이기기 위해 최고의 매매 파이프라인 · 국장 미장 동시 운영 · 매일 자가발전 · 과감한 시드 + 안정적 적립식 스윙 · 숨은 꿀종목/차트 좋은 종목 → 후보 → 시나리오 → 자리 오면 매수, 아니면 관심종목 → 매일 재평가 · 단타는 없애는 게 맞다 · 홀딩 1일~1주, 길게 몇 달 · 매일 07시 KR / 21시 US 자동 스캔 · 일요일 회고."
**정직한 기저율(`:22`)**: "위 문헌 어디에도 규칙 기반 자동화가 개인 평균과 다른 분포를 만든다는 증거는 없다. 엣지 존재는 §11 측정으로만 증명된다. **엣지가 없다는 결론도 정당한 산출물**이며, 그때 최선은 매매 횟수를 줄이는 것."
**불변식(`:20`)**: 단타 폐기 · 매매 횟수 최소화 · "커버리지 붙는 순간" 노리기 금지 · 손실 회피 목적 추가매수 금지.

**§15 [U] 목록 10건 (`STRATEGY.md:303-316`)** — 자체 검증 없이 채택 금지:

| # | 항목 | 검증 방법 | 코드 현황(이 조사) |
|---|---|---|---|
| U1 | 외국인·기관 순매수 종목 단면 예측력 | 리플레이 rank-IC, 12개월 t≥2 (DAT-1) | 가중 0 |
| U2 | 시간 손절 5봉/0.5R | 리플레이 A/B, MinBTL 안 | 코드 기본값 = `time_stop_stall_bars=5`·`min_mfe_r=0.5` (`models.py:105-106`) |
| U3 | 본절 arm 0.35R | 동상 | `arm_r=0.35` (`models.py:92`), 주석도 "미검증 prior" |
| U4 | 구조 스탑 vs ATR 스탑 | 동상 | `BREAKOUT_BASE_MAX_ATR=3.0` 이 UNMEASURED_PRIOR, 2-arm 측정 계약 사전 등록됨 (`trade_plan.py:94-99`) |
| U5 | 스타터 1/3 vs 전량 대기 | 동상 | 스타터 경로 자체가 미배선(STR-4) |
| U6 | 수급 streak 5일 임계 | 동상 | — |
| U7 | 토스 수수료·환전 스프레드·소형주 슬리피지 실측 | 실체결 표본 — **내가 못 하는 이유: 대표님 계좌 우대율** | 현행은 KIS 요율 prior(§6-2) |
| U8 | 브로커 PDT 유예 | 토스 정책 확인 — **대표님** | — |
| U9 | KR 공매도 잔고·수급 공표 시차 | KRX 공표 규정 확인 | — |
| U10 | Minervini/O'Neil "2~3% 상승 시 추가" 원저 | 원서 확인 전 [S] | 피라미딩 트리거는 신고가·MFE 로 구현(원저 인용 아님) |

**§16 감사(`:318-323`)**: 1회차 codex 계획 감사 = S0 7 · S1 9 · S2 6 · S3 1 = **23건 전건 채택, 기각 0**. **3단 구현 전 2회차 감사 필요**(S3 착수 시 diff 재감사).

### 8-3. 부재/미확인 (§8)

- PLAN 열린 ID 는 **문서 의도 층**이다. 각 항목의 실제 미구현 여부를 코드로 교차확인한 것은 이 보고서에서 명시한 것(STR-14·STR-15·MinBTL·DAT-11·DAT-2·`ENTER_SMALL`·US 임계)뿐이고, 나머지는 **PLAN 기재를 그대로 인용**했다.
- `aibrain/state/STATUS.md` 커서(`CLAUDE.md` §2 미러)는 "재기동·30분 관측 대기"라고 적혀 있고 `PLAN.md:9` 는 "러너·대시보드·워커·discord 가동 중"이라 **서로 어긋난다**. 어느 쪽이 현행인지는 프로세스 probe 가 필요하며 이번 조사 범위 밖 = **미확인**.

---

## 9. 대시보드 atlas 집필용 메모(사실 전달만)

- 값의 **출처 등급이 코드에 이미 적혀 있다**: `【실증 — Bulkowski n=1,956】`(`trade_plan.py:787`) vs `【이론 prior — 미재검】`(`:770`) vs `UNMEASURED_PRIOR`(`:94`). atlas 가 수치를 보일 때 이 등급을 같이 보이면 "표기 = 상태" 오염을 막을 수 있다.
- **실사고 각인이 코드 주석에 1차 출처로 남아 있다**(그림 설명에 쓸 수 있는 사실): 2026-09-04 KR 실체결 1:21 리스크 괴리(`position_manager.py:334-349`) · 2026-09-03 RVOL 8,065/8,084 floor clamp(`rvol_band.py:16-30`) · 2026-08-03 자정 오청산(`shadow_lifecycle.py:4385-4392`) · 2026-09-02 PBA 시간외 45.0 체결 net -$788.75(`us_shadow_runner.py:25-27`) · 2026-09-04 후보 264건 전부 base_low 미사용(`trade_plan.py:81-83`).
- **결정 원장이 이미 "안 한 이유"를 싣는다**: `ManageResult.reviewed_alternatives`(`models.py:706-707`, `to_dict` `:728-732`)와 `forecast_trace`(`:701-705`, 표면 재계산 금지 red line). atlas 의 "왜 이 판단인가" 화면은 **코어가 이미 낸 이 필드를 투영**하면 되고 표면에서 재계산하면 안 된다.
