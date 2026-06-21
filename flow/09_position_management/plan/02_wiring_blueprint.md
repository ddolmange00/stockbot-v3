# flow/09 position-management 통합 배선 청사진 (attended·order-path·SHADOW 측정 후 live)

> 축적된 pure governor들이 order-path에 **일관 배선**되는 단일 설계. 봇 off에서 더 만들면 중복(원칙 D — 기존
> chandelier/trail 존재). 이 청사진 = attended 배선 세션의 blueprint(메타 단일확장·우선순위·상호작용·parity·게이트).
> ⚠️ 전부 order-path(order_loop manage-tick·ManageContext 계약·position_manager 체인) → attended + 봇 가동
> SHADOW 측정 단계. 봇 off선 이 설계만.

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
- `0 ≤ lock_r ≤ arm_r < tp1_r`(giveback plan) → armed_stop이 TP1 partial을 선점 못 함.
- time-stop(mfe_r<min_mfe_r=죽은 돈)과 giveback-arm(mfe_r≥arm_r=움직임)은 **상호배타**(mfe 조건 반대) →
  같은 틱 충돌 없음. arm_r ≤ min_mfe_r이면 경계 중첩 0(권장 제약: arm_r ≤ min_mfe_r 또는 명시 우선순위).
- chandelier vs fixed-R trail: 둘 다 raise_only → `max(둘)`은 항상 더 타이트(보수). 측정으로 단일 선택 or 병행.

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

## 6. 배선 순서 (attended 세션)
1. ManageContext 확장(bars_held·mfe_r·atr) + Position.opened_session — order_loop manage-tick 생산.
2. position_manager 체인에 giveback-arm·time-stop 분기(§3 우선순위) + RUNNER chandelier 옵션(parity §5).
3. SHADOW would-fire 기록(OrderTickReport 필드) → trade_journal sink(⑤).
4. forward cohort 측정 → governor별 승격(별 슬라이스·측정 통과 후).
- 검수 최상: /codex-safety(order-path) + Workflow deep-review(byte-identity 주문 무변경 실증).

## 결론
flow/09 position-management의 **pure substrate(protective/TP/trail 기존 + chandelier 기존 + time-stop·giveback
신규)는 완비**. 남은 건 전부 이 청사진의 **attended 배선 + 봇 가동 SHADOW 측정**. 봇 off 추가 governor 구현은
중복(원칙 D) → 중단. 다음 봇-off 가치는 다른 레이어(carry-seed·cutoff_ts) 또는 대표님 봇 가동 결정.
