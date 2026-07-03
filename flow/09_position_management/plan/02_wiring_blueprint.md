# flow/09 position-management 통합 배선 청사진 (attended·order-path·SHADOW 측정 후 live)

> 축적된 pure governor들이 order-path에 **일관 배선**되는 단일 설계. 봇 off에서 더 만들면 중복(원칙 D — 기존
> chandelier/trail 존재). 이 청사진 = attended 배선 세션의 blueprint(메타 단일확장·우선순위·상호작용·parity·게이트).
> ⚠️ 전부 order-path(order_loop manage-tick·ManageContext 계약·position_manager 체인) → attended + 봇 가동
> SHADOW 측정 단계. 봇 off선 이 설계만.
>
> ⚠️ **부분 추월(2026-07-03 R0 정정)**: 이 청사진 작성 후 `flow/13_strategies`가 관리 차등을 일부 실배선 —
> 전략별 ManageParams 훅(S00 P4, `position_manager._params_for`)·EOD 강제청산(Q2, `eod_flatten`)·선제 손절
> (D1, `anticipatory_exit`)·구조 스톱(D0, `stop_source`)이 shadow+live 진행됨. 잔여 governor(chandelier·
> time-stop·giveback-arm) 배선은 R-트랙(`docs/phases_detail.md` §R) L1 계약의 전략별 manage 훅 경유로 —
> 인벤토리 표의 "미배선" 표기는 2026-06 기준이므로 착수 시 재실측.

## 1. governor 인벤토리 (실측 file:line)
| governor | 위치 | 상태 | phase |
|---|---|---|---|
| protective stop | position_manager.py:74 (`price<=current_stop`→FULL_EXIT) | ✅ live | 전 상태 최우선 |
| TP1 partial + breakeven | position_manager.py:84-94 (`breakeven_stop`) | ✅ live | INITIAL_RISK |
| TP2 partial + trail 시작 | position_manager.py:97-104 (`trail_stop`) | ✅ live | TP1_LOCKED |
| RUNNER fixed-R trail | position_manager.py:111-118 (`trail_stop`=high_water-trail_r·R) | ✅ live | RUNNER |
| **chandelier(ATR trail)** | `common/quant/chandelier.py:113` (HighestHigh(22)-k·ATR·TIER_ATR_MULT) | ✅ **측정만**(backtest.py:101) | RUNNER 후보 |
| **time-stop** | `time_stop.compute_time_stop` (bars≥stall_bars∧mfe_r<min_mfe_r→TIME_EXIT) | ✅ pure·**미배선** | INITIAL_RISK |
| **giveback-arm** | `stop_manager.arm_breakeven_stop` (mfe_r≥arm_r→stop=entry+lock_r·R) | ✅ pure·**미배선** | INITIAL_RISK |

## 2. 메타데이터 단일 확장 (모든 governor 공통 선결)
현 `ManageContext`=`last_price`+`data_ok`만(models.py:127·order_loop.py:963). 3 governor가 필요로 하는
메타를 **한 번에** 확장(중복 배선 방지):
- `bars_held: int|None` — time-stop. 생산: `Position.opened_session`(신규 필드) + asof_session → 완료봉 카운트.
- `mfe_r: float|None` — time-stop + giveback-arm. 생산: inclusive high-water(`new_high=max(high_water,price)`,
  position_manager.py:72) → `(new_high-entry)/per_share_risk`. **단일 출처로 두 governor 공유**(드리프트 방지).
- `atr: float|None` — chandelier trail. 생산: `KisIndicatorFeed.get_atr`(kis_indicator_feed.py·day-cached) 또는
  rolling period-22 ATR(parity, §5). ⚠️ entry-frozen 아닌 current.
- 전부 honest-None(미가용 시 해당 governor no-op). order_loop manage-tick에서 1회 계산해 ManageContext 주입.

## 3. 통합 manage-chain 우선순위 (상호작용 해소)
```
EXITED                          → HOLD (idempotent)
bad data(data_ok=False)         → HOLD
price ≤ current_stop            → FULL_EXIT (protective·최우선·불변)
INITIAL_RISK:
  ├ giveback-arm: arm_breakeven_stop(mfe_r) → armed_stop
  │   ├ price ≤ armed_stop      → FULL_EXIT (giveback 차단·protective 다음·TP 전)
  │   └ armed_stop > current_stop → TIGHTEN_SL (무브로커·in-place, order_loop:1043)
  ├ price ≥ tp1_target          → PARTIAL_EXIT tp1 + breakeven → TP1_LOCKED
  └ time-stop(bars,mfe_r)=TIME_EXIT → FULL_EXIT (죽은 돈·dead money)
TP1_LOCKED:
  └ price ≥ tp2_target          → PARTIAL_EXIT tp2 + trail 시작 → RUNNER
RUNNER:
  └ trail: max(fixed-R trail_stop, chandelier_stop) [config로 선택·측정 비교] → TRAIL
```
**상호작용 불변식**:
- `0 ≤ lock_r ≤ arm_r < tp1_r`(giveback plan)로 armed_stop **레벨**은 TP1 아래. ⚠️**단 체크 순서 위험**(§3.5 #5):
  price≥tp1_target 틱에서 giveback TIGHTEN_SL이 먼저 돌면 TP1 partial 대신 stop만 올림 → **TP1 체크를
  giveback보다 먼저** 또는 `price<tp1_target`일 때만 arm(Codex #5).
- time-stop(mfe_r<min_mfe_r=죽은 돈)과 giveback-arm(mfe_r≥arm_r=움직임)은 **상호배타**(mfe 조건 반대) →
  같은 틱 충돌 없음. arm_r ≤ min_mfe_r이면 경계 중첩 0(권장 제약: arm_r ≤ min_mfe_r 또는 명시 우선순위).
- chandelier vs fixed-R trail: 둘 다 raise_only → `max(둘)`은 항상 더 타이트(보수). 측정으로 단일 선택 or 병행.

## 3.5 통합 제약 (order_loop 실제 복잡도 — Codex 감사 thread 019ee9a6·전건 실코드 검증)
> ⚠️ §3 체인은 순수 decider(position_manager) 기준. 라이브 manage-tick(order_loop)은 C3 S6b
> build-then-grow·working-BUY exit gate·VWAP 재도출이 있어 아래 제약 없이는 배선 시 위험. 각 HIGH.
1. **entry-terminal 게이트 (HIGH)**: working-BUY exit gate(order_loop.py:966 `would_exit`)는 **exit만** defer하고
   **TIGHTEN_SL은 미게이트**(:1043 in-place). giveback-arm TIGHTEN_SL이 entry BUY working·성장 중 stop을 올림
   → 신규 INITIAL_RISK governor(time-stop·giveback)는 **live-action을 `not has_working_buy`(entry_finalized)로 게이트**.
   SHADOW would-fire 기록은 working 중에도 가능(단 `entry_finalized=false` 스탬프).
2. **mfe_r entry-finalized (HIGH)**: `_grow_position`(:1354)이 entry_price/per_share_risk를 **VWAP 재도출**하는데
   high_water는 monotonic 생존(:1026·max) → 성장 중 mfe_r=(high_water-entry)/R **불안정**(작은 첫 partial의
   high_water가 큰 최종 포지션을 오-arm 가능). actionable mfe_r는 **entry terminal 후만**; 그 전은 shadow-only.
3. **bars_held finalized 기준 (HIGH)**: `bars_held=None` until entry terminal; finalized-entry 세션부터 카운트
   (첫 partial fill 아님) — 안 그러면 갓 완료된 진입을 time-stop이 청산.
4. **fail-soft 메타·I/O 금지 (HIGH/CRITICAL)**: order_tick→_manage_position에 **local catch 없음** → 예외는
   supervisor crash-restart. ManageContext 신규 필드 default None·**finite-guard·honest-None·manage 구간 네트워크
   I/O 금지**(KIS ATR fetch 블록/throw → crash). config 오류는 **boot에서** fail(mid-manage 아님).
5. **giveback-before-TP1 비선점 (HIGH)**: TP1(position_manager.py:83)보다 giveback이 먼저면 TP1 위 틱에서 partial
   대신 stop을 올림 → **TP1 체크를 giveback TIGHTEN_SL보다 먼저** 또는 `price < tp1_target`일 때만 arm. 반전 후
   armed-stop FULL_EXIT은 TP1 전 허용.
6. **chandelier RUNNER-only (확인=안전)**: RUNNER는 TP2 후(entry terminal)라 working-buy 무관. RUNNER-only·
   raise-only·None no-op·manage 구간 동기 ATR fetch 금지 유지.
7. **TIME_EXIT→PositionAction 변환 (blocking)**: `TimeStopAction.TIME_EXIT`은 PositionAction이 아님; `would_exit`은
   PositionAction.PARTIAL/FULL_EXIT만 인식(:966). 배선은 TIME_EXIT을 **`PositionAction.FULL_EXIT`(reason=time_stop)로
   변환**(exit 경로·working-buy gate·executor·report 전부 정합).

## 4. SHADOW 측정 → 승격 게이트 (governor별·원칙 G)
- 각 governor는 **would-fire 기록**(counterfactual·주문 무변경) → trade_journal cohort(`build_cohort_stats`)로
  net R/expectancy delta 측정: time-stop된 자본 회수가 더 벌었나·giveback-arm이 좌측꼬리 줄였나·chandelier가
  fixed-R 대비 net 개선했나.
- 승격(live action)은 forward cohort가 **net expectancy 개선 입증** + 표본하한 후. 입증 못 하면 비활성 유지
  (만들고 default off로 묵히는 게 아니라 SHADOW는 켜되 live는 측정 통과까지 — feedback-shadow-first-weighting).
- ⚠️ breakeven/time/chandelier stop 모두 **보편적 선 아님**(Kaminski&Lo·whipsaw) → 측정이 유일 판정.

## 5. chandelier parity (중복 방지·Codex)
- 기존 `common/quant/chandelier.py`는 **HighestHigh(period=22) - k·ATR(period)**(rolling). live trail로
  `position.high_water_price - k·ATR`(lifetime high)를 쓰면 **backtest와 다른 규칙** → 측정-live parity 깨짐.
- 선택지: ⓐ live도 rolling period-22 high+ATR 메타를 공급해 **백테스트와 동일 규칙** 거래(권장·parity) 또는
  ⓑ live scalar 규칙을 **별도 cohort로 측정**. 신규 chandelier_stop 함수 작성 금지(기존 재사용).
- ATR math = `common.indicators.wilder_atr`(daily_indicators.py:43) 재사용. TIER_ATR_MULT(mega3.0→micro1.7)
  =소형주 타이트(과적합 자유도라 1차는 DEFAULT_ATR_MULT=3.0 고정 측정).

## 6. 배선 순서 (attended 세션 — **§3.5 통합 제약 7건 필수 준수**)
1. ManageContext 확장(bars_held·mfe_r·atr default None·fail-soft §3.5 #4) + Position.opened_session +
   `entry_finalized`(=not has_working_buy) 메타 — order_loop manage-tick 생산(I/O 금지·honest-None).
2. position_manager 체인에 giveback-arm·time-stop 분기(§3 우선순위·**entry-terminal 게이트 §3.5 #1·TP1-우선
   §3.5 #5**) + TIME_EXIT→FULL_EXIT 변환(§3.5 #7) + RUNNER chandelier 옵션(parity §5·RUNNER-only §3.5 #6).
3. SHADOW would-fire 기록(OrderTickReport 필드·working 중도 기록 단 `entry_finalized=false` §3.5 #2·#3) →
   trade_journal sink(⑤).
4. forward cohort 측정 → governor별 승격(별 슬라이스·측정 통과 후).
- 검수 최상: /codex-safety(order-path) + Workflow deep-review(byte-identity 주문 무변경 실증) + §3.5 제약 7건 체크.

## 결론
flow/09 position-management의 **pure substrate(protective/TP/trail 기존 + chandelier 기존 + time-stop·giveback
신규)는 완비**. 남은 건 전부 이 청사진의 **attended 배선 + 봇 가동 SHADOW 측정**. 봇 off 추가 governor 구현은
중복(원칙 D) → 중단. 다음 봇-off 가치는 다른 레이어(carry-seed·cutoff_ts) 또는 대표님 봇 가동 결정.
