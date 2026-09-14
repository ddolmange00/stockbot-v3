---
type: research
status: final
date: 2026-09-15
owner_id: S2-B ①
source: session 8517b372 scratchpad/s2b/R1_position.md
---

# R1 — US 관리 수명주기 ↔ stockbot/position 1:1 매핑 (read-only 조사)

확인 범위: `stockbot/execution/us_shadow_book.py`(2,515줄 — 지시문의 "2,356줄"과 다름, 실측), `stockbot/position/*.py`(22파일 5,645줄), `stockbot/app/us_shadow_runner.py`, `stockbot/app/us_order_runner.py`, `stockbot/scenario/us_scenario.py`, `tests/unit/test_us_shadow_book.py`·`test_us_layer_boundary.py`·`test_layer_boundary.py`. 검사 층 = ①문서 ②정적 import ③테스트 배선 ④런타임 조립(러너 호출지점). 미실행 = pytest.

## 1. us_shadow_book 관리 기능 인벤토리

| 기능 | 함수:줄 | 규칙(수치) | 호출자 | 원장 필드 |
|---|---|---|---|---|
| 관리 격자 진입점 | `_manage_open_position` us_shadow_book.py:1466-1627 | 한 틱 = 한 단, 첫 발화 return. 정규장(`manage_enabled`)에서만 | `on_quote`:1158 | — |
| P0 스톱 관통 | :1495-1506 | `last <= pos.stop` → 잔량 전량, 체결가=관측 last(슬리피지 `_close`:2171-2177) | 격자 | EXIT_SIGNAL+FILL+TRADE_CLOSED |
| P0.5 target 도달 | :1508-1520 | `last >= pos.target` → 전량, 체결가=target(보수) | 격자 | 동상, `execution_condition=TARGET_LIMIT_FILL` |
| pre-TP1 본전 arm | :1525-1551 | INITIAL_RISK ∧ `last<tp1` ∧ MFE≥0.35R(`US_ARM_R`:153) ∧ `last>lock_level`(lock_r=0) → 스톱=평단 | 격자 | STOP_MOVED(reason=`breakeven_armed`) |
| TP1 부분익절 | :1552-1582 | `last>=avg+1.0R` → 열린수량 40% 매도(`US_TP1_*`:146-147), 스톱=평단, state→tp1_locked, 미체결 leg reap | 격자 | EXIT_SIGNAL(tier=TP1)+FILL+STOP_MOVED |
| TP2 부분익절 | :1583-1607 | tp1_locked ∧ `last>=avg+2.0R` → 잔량 50%, state→runner, 트레일 개시 | 격자 | EXIT_SIGNAL(tier=TP2)+FILL+STOP_MOVED |
| RUNNER 트레일 | :1608-1613 + `_runner_trail_stop`:167-180 | `max(MFE-1.0R, MFE-3.0×ATR, swing-0.3×ATR)` 후 raise-only | 격자 | STOP_MOVED(`trail_raise`) |
| time-stop | :1615-1627 | 최하위. `sessions_held_fn(entry_date, today) >= time_stop_sessions` → 전량(관측가) | 격자(러너가 `held_fn` 주입) | TRADE_CLOSED(TIME_STOP) |
| 스톱 변경 단일 지점 | `raise_stop`:806-850 | 하향·동일·비유한 = no-op + 로그. 상향만 | 격자 3경로 전부 | STOP_MOVED(`{tid}:stop:{seq}`) |
| 청산 사유 분류 | `_stop_exit_reason`:1629-1650 | 스톱 미이동=PROTECTIVE, INITIAL_RISK ∧ 스톱≥평단(1e-9 tol)=BREAKEVEN, 그 외 TRAILING | `_close` | `exit_reason` |
| 부분익절 수량 | `_scale_out_qty`:181-187 | floor(qty×frac), 0주면 홀드 + `exit_qty_below_one` 영수증(:1581·1607) | TP1/TP2 | report.rejects(원장 아님) |
| 미체결 leg reap | `_reap_pending`:1651-1662 / `_reap_pending_under_stop`:1663-1678 | TP1 상태이탈 시 전 leg / 스톱 이하 지정가 leg 취소 | 격자 | report.reaped |
| stale 강제청산 | `force_close_stale`:752-805 | N세션(기본 3, 러너 env `US_SHADOW_STALE_SESSIONS`) 무시세 → 마지막 **정규장** mark 청산, phase≠regular/None이면 유예 | 러너 us_shadow_runner.py:1093·1105 | TRADE_CLOSED(DATA_STALE_FORCED_EXIT) |
| 세션경계 정리 | `reap_expired_pending`:733-751 | 거래일 불일치 pending + consumed_plan_ids 정리 | 러너:773·783 | — |
| 계획 등록·거버너 | `register_scenarios`:632-732 | 심볼 busy·plan 1회 소비·gross notional·집계 at-risk cap | 러너:893·928 | — |
| 진입 체결·게이트 | `on_quote` step1~2:956-1157 | 밴드 상태기계, rung<평단 가드, 실현 cost/R cap, ATR 스톱하한 재적용 | 러너:994·1041 | ENTRY_SNAPSHOT/FILL + entry_deny.v1 |
| 영속·원장 순서 | `persist`:519-535 / `_commit`:566-585 | schema `us_shadow_book.v2`, persist→emit | 모든 변이 경계 | `<state_root>/us_shadow_book.json` |
| 청산 leg 기록 | `_book_exit_leg`:1924-2010 / `_finalize`:2042-2157 | leg 단위 비용(TAF per-trade cap), R = 실체결 평단−최초스톱 | 부분·최종 공용 | TRADE_CLOSED payload(net_usd·risk_basis 등) |

호출 주기: `run_tick`(us_shadow_runner.py:630) 루프 = `US_SHADOW_POLL_SEC` 기본 10.0초(:12·1319). book 조립 = :1275-1300(emit=UsTradeJournalWriter, band sink, stamp 주입). **별도 라이브 경로** `stockbot/app/us_order_runner.py`는 관리 로직을 공유하지 않는다 — `_exit_trigger`:549-563 = stop/target/time_stop/stale 4종뿐, TP사다리·본전·트레일 **없음**.

## 2. stockbot/position 공개 계약

| 모듈 | 공개 | 입력 | 출력 | 시장 의존값 주입 |
|---|---|---|---|---|
| `position_manager.py:126` | `PositionManager(params).manage(position, ctx)` | `Position`(불변 스냅샷)+`ManageContext`(틱 1개) | `ManageResult`(action·exit_qty·exit_price·new_stop_loss·new_qty_open·new_state·add_qty·reviewed_alternatives) | 순수 — 브로커·피드·캘린더·비용 0. 전략 오버라이드만 `_params_for`:130-138 → `strategies.strategy_spec` |
| `models.py:404` | `Position` | entry/initial_stop/per_share_risk/qty/current_stop/high_water/state + atr_at_entry·structure_lo·orb_*·target_at_entry·strategy_id | 불변식 검증(:473-575) | 통화 중립(`total_1r_krw`:576 = 명명 유산) |
| `models.py:585` | `ManageContext` | last_price·data_ok·bars_held·rvol/rsi/vwap/day_high/day_low·regime_state·pattern_snapshot·live_swing_low·catalyst/sector | — | 전부 caller 주입, 기본 None = 무기여 |
| `models.py:70` | `ManageParams`(tp1_r 1.0·frac .4·tp2_r 2.0·frac .5·trail_r 1.0·chandelier 3.0·arm_r .35·lock_r 0 …) + `load_manage_params(settings)`:736 | env(TP1_R·TRAIL_R·ARM_R …) | frozen params | env 키가 시장 중립(KR/US 접두 없음) |
| `stop_manager.py` | `raise_only`:23·`breakeven_stop`:28·`trail_stop`:33-112·`structure_trail_lo`:113·`arm_breakeven_stop`:145·`pyramid_new_stop`:217 | 순수 float | 새 스톱 | 하드코딩 0 |
| `take_profit_manager.py` | `tp_target`:12·`tp1_target_price`:17·`scale_out_qty`:44 | 순수 | 가격·수량 | 0 |
| `time_stop.py` | `compute_time_stop(ctx, params)`:123 / `TimeStopContext`:97(state·**bars_held**·mfe_r) | 완료봉 수 | TIME_EXIT/HOLD | **봉 축**(세션 축 아님) |
| `chandelier.py`·`exit_forecast.py`·`trail_defer.py`·`dynamic_manage.py`·`conviction_modulate.py`·`ladder_forecast_gate.py`·`rescenario.py`·`strategy_remap.py`·`pattern_reeval.py`·`intraday_reeval.py`·`anticipatory_exit.py` | README.md §3 표 | 순수 판정층(I/O 0) | 결정 dataclass | 하드코딩 0(패턴 detector는 `DailyBarLike`) |
| `eod_flatten.py:17·31` | `eod_flatten_due` | — | bool | **KST·KR_CONTINUOUS_OPEN/CLOSE 하드코딩** |
| `close_confirm_break.py:35-41,88` | `close_confirm_window_due` | — | bool | **KST 15:20** |
| `news_invalidation.py:28,172` | `evaluate_news_invalidation` | DART 공시 | 청산 트리거 | **DART(KR)·KST** |
| `position_store.py:37,852` | `RuntimeStateStore`·`build_rehydrate_plan(holdings)` | `stockbot.shared.kis.order_records.Holding` | runtime_state.json | **KIS(KR 브로커) 결합**, state_dir 주입 |

KR 런타임 조립: `order_loop.py:768`(PositionManager 생성)·:1858(manage 호출), `shadow_lifecycle.py:755`·:4481, 재시뮬 `learning/measurement/manage_resim.py:129·167`. **PositionManager import 폐쇄에 KST·DART·KIS 모듈은 없다**(position_manager.py:72-122 + 각 의존 모듈 import 실측).

## 3. 대응표 (US 기능 → position)

| US 기능 | position 대응 | 판정 | 차이 1줄 |
|---|---|---|---|
| P0 스톱 관통 | position_manager.py:257-266 | DONE | 판정 동일, US는 같은 함수에서 체결·원장까지 수행 |
| P0.5 target 전량 | 대응 없음(`tp1_target_price` anchor 용도만, take_profit_manager.py:17-43) | MISSING | KR 격자에 "계획 target 도달 전량청산" 단이 없음 — US 고유 단 |
| TP1 40%+본전 | position_manager.py:471-489 | DONE | 수치 동일(테스트 잠금 test_us_shadow_book.py:616-630) |
| TP2 50%+트레일 | :491-513 | DONE | 동일 |
| pre-TP1 arm(0.35R, mark 가드) | `stop_manager.arm_breakeven_stop`:145-216 + position_manager.py:417-469 | DONE | KR도 `mark_price` 가드 보유 = 파리티 |
| RUNNER 트레일 3항 max | `stop_manager.trail_stop`:33-112 | PARTIAL | 산식 동일. KR은 `trail_defer`(보류)·conviction 변조 추가, US는 없음 |
| raise-only | `stop_manager.raise_only`:23-27 | DONE | US `_raise_only`:162는 문자 그대로 미러 |
| `exit_qty_below_one` 영수증 | `_reject`/`ManageAlternative`(position_manager.py:486-490) | DONE | US는 문자열 report, KR은 typed alternative |
| time-stop | `time_stop.compute_time_stop`(bars_held+MFE) | PARTIAL | **축이 다름**: US=보유 세션수≥계획치, KR=완료봉 정체+MFE<0.5R |
| stale 강제청산 | 없음(position 전수 grep: 해당 판정 0) | MISSING | KR은 상위(shadow_lifecycle/order_loop)가 담당 |
| 사다리 2차 rung 가드·체결 게이트 | `ladder_forecast_gate.should_allow_ladder_leg_add`(position/README.md §3) | PARTIAL | US 가드는 "평단 하회"·cost/R·ATR 하한(진입 계층), KR은 forecast 게이트 |
| 부분청산 누계·net 정산 | 없음(execution/learning 소관) | MISSING(설계상) | position은 결정만, 집행·원장 비보유 → 교체 대상 아님 |
| — | giveback(:270-296)·reverse_signal(:298-321)·risk-cut(:401)·structure_lo raise(:329-370)·피라미딩(:719-820)·rescenario·strategy_remap·promote_to_swing | US MISSING | 교체 시 US에 **새 거동 8종이 자동 유입**(파라미터로 off 가능: `pyramid_max_adds=0`·`*_enabled=False`) |

## 4. 교체 차단 요인(반증)

1. **time-stop 축 불일치**: KR은 `bars_held`(완료봉, time_stop.py:99)+`mfe_r`. US는 분봉 소스가 없다고 코드가 명시(us_shadow_book.py:64-66) → `bars_held=None`이면 KR 브랜치7은 영구 미발화(position_manager.py:694-711), US의 `time_stop_sessions`(us_scenario.py:272) 축은 KR 격자에 없음. 그대로 교체하면 **US time-stop이 조용히 사라진다**.
2. **전략 오버라이드 조인 실패**: `_params_for`(position_manager.py:130-138) → `resolve_strategy_id`(strategy_spec.py:551-553)는 미등록 id에 `None` 반환 = 글로벌 기본 폴백. US id는 `us_catalog` 소속이라 미등록 → 전략별 관리 프로파일이 조용히 무시된다.
3. **Position 불변식 vs US 상태**: `per_share_risk>0`·`initial_stop<entry_price`·per_share_risk==entry−stop 재검증(models.py:473-500, frozen dataclass). US는 사다리 2차 체결로 평단이 바뀌어 매 틱 Position 재구성이 필요하고, US 고유 필드(`last_price_phase`·`closed_qty_sum`·`exit_notional_sum`·`consumed_plan_ids` — us_shadow_book.py:330-371·484)는 Position에 대응 필드가 없어 래퍼가 그대로 보유해야 한다.
4. **패키지 내 KR 하드코딩 동거**: `eod_flatten.py:17,31,36`(KST·KR_CONTINUOUS_OPEN/CLOSE)·`close_confirm_break.py:35-41,88`(KST 15:20)·`news_invalidation.py:28,167-172`(DART·KST)·`position_store.py:37,852`(KIS Holding). PositionManager 폐쇄 밖이지만 **패키지 단위 재사용·`from stockbot.position import *` 경로에서는 KR 달력이 따라온다**.
5. **세션 게이트는 position 밖**: US 관리 창(정규장 한정)은 `on_quote` step0(us_shadow_book.py:944-954 조기 반환)이 강제. position에는 세션 개념이 없으므로 교체 후에도 이 게이트는 호출자(US 러너/래퍼)가 계속 소유해야 한다 — 빠지면 2026-09-02 PBA 시간외 오청산 형태가 재발한다(us_shadow_book.py:51-57 사고 기록).
6. **비용·통화**: position은 비용 모델을 모른다(정산은 `realized_net_usd`, us_shadow_book.py:1944-1950 + `markets/us/us_cost_model`). `Position.total_1r_krw`(models.py:576)는 KRW 명명 유산이나 값 중립. **틱 그리드·가격 라운딩은 position 전수 grep에서 0** → 이 축은 차단요인 아님.
7. **stale 주석(문서 드리프트)**: us_shadow_book.py:142는 "us_trade는 stockbot.position을 import 할 수 없다(test_us_layer_boundary.py:31)"고 적었으나 현재 그 테스트의 금지 접두는 `markets.kr.kr_tick`·`markets.kr.cost_model`·`stockbot.surface` 3개뿐(tests/unit/test_us_layer_boundary.py:26-32). **`stockbot.position` import는 현재 어떤 테스트도 막지 않는다.** 선례: `risk/risk_engine.py:17`·`portfolio/capital_accounting.py:16`이 position을 import. 단 `stockbot/execution/*.py` 중 position을 import하는 모듈은 현재 0(grep 실측) — ARCHITECTURE 의존 방향(`…position·risk → execution`)상 execution→position 소비가 의도된 방향인지는 **미확인**(lead 판정 필요).
8. **파리티 테스트 결합**: `TestManageParity`(tests/unit/test_us_shadow_book.py:608-638)가 US 상수를 KR `ManageParams`/`PositionState`와 대조한다. 상수를 지우고 위임으로 바꾸면 이 테스트 2건은 의미를 잃는다(교체 시 함께 재정의 대상).

## 5. 권장 최소 변경안(후보 — lead 판정)

| 대상 | 무엇을 | 근거 |
|---|---|---|
| `stockbot/execution/us_shadow_book.py` | `_manage_open_position`(1466-1628)을 **어댑터로 축소**: ①`UsShadowPosition`→`Position` 빌드 ②`ManageContext(last_price, data_ok=True, live_swing_low=…, bars_held=None)` ③`PositionManager(params).manage()` ④`ManageResult` → 기존 `_partial_exit`/`_close`/`raise_stop` 집행·원장 재사용 | 결정만 위임, 체결모델·원장·영속은 US 고유(§3 MISSING 행)라 유지 |
| 동 파일 | P0.5 target 단은 어댑터 **앞단**에 남긴다(1508-1519) | KR 격자에 대응 단 없음 — 위임하면 계획 target이 사라진다 |
| 동 파일 | time-stop(1615-1627)도 어댑터 뒤 폴백으로 남긴다 | §4-1 축 불일치 |
| 동 파일 | 상수 US_TP1_R…US_LOCK_R(146-154) 삭제 → `ManageParams` 주입(US env로 `load_manage_params` 재사용 또는 `replace()`) | 복사본 드리프트 표면 제거 |
| `stockbot/app/us_shadow_runner.py` | `UsShadowBook(..., manage_params=…)` 주입 1줄(현 조립 1275-1300) | 시장 파라미터 = 주입, 코드 분기 0 |
| `tests/unit/test_us_shadow_book.py` | `TestManageParity`를 "위임 확인"으로 재정의, `TestManageLadder` 회귀는 유지 | 거동 동일성 증거 보존 |
| 신규 파일 | **0 권장**. 어댑터는 us_shadow_book 내부 private 함수로 충분 | 최소 변경 원칙 |

기본값으로 새로 유입되는 KR 거동(giveback·reverse_signal·pyramiding·risk_cut·rescenario·remap·promote)은 **명시적으로 off한 ManageParams**로 시작하고(§4-2 조용한 폴백 회피), 켤지는 별도 슬라이스에서 측정 후 결정 — 이 판단은 lead/전략 소관.

## 6. 미확인 영역

- `pytest` 미실행(읽기 전용 지시). 위 판정은 전부 정적 대조 + 런타임 조립 지점 확인이며 **실행 증거 없음**.
- `stockbot/execution` → `stockbot/position` import가 ARCHITECTURE 의존 방향에서 허용인지 미확인(§4-7).
- `ManageResult` → US 원장 필드 매핑(예: `reason` 문자열 ↔ `ExitReason`/`ExitTier` 변환표)의 완전성 미검증 — KR은 `exit_reason_map`을 쓰고 US는 `_stop_exit_reason`(1629-1650) 사본이라 양쪽 어휘 교집합을 따로 대조해야 한다.
- `us_order_runner`(라이브 경로)의 관리 단순화(§1 각주)를 같은 교체로 끌어올릴지 여부는 범위 밖 — 실주문 경로라 별도 승인 소관.
- `ladder_forecast_gate`/`rescenario` 등 KR 전용 판정층이 US 데이터(분봉·패턴 스냅샷 부재)에서 어떻게 degrade 하는지 미측정.
