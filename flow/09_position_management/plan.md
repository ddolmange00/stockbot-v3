# flow/09 position_management — stage plan (구현현황·계약·잔여)

> 관통 계약·불변식·로드맵 = `flow/system_flow_map.md`(SSOT). 이 문서 = **stage 09 세부만**(중복 서술 금지).
> 방법론 근거·수치 prior = `flow/09_position_management/research.md`. 검수 = self-reviewed, no cross-model.
> 표기 = ✅ 가동 / 🔶 부분 / ◻ 목표형. 구 plan/ 3파일(time_stop·breakeven_arm·wiring_blueprint) 흡수·정정본.

## 1. 역할·계약

08의 진입 포지션을 매 manage-tick 재평가해 **stop/TP/trail/청산 결정**을 낸다(순수 decider → order_loop 집행).
입력 = ManageContext(현 last_price·data_ok) + PositionState. 출력 = ManageResult(PositionAction). 결정은 ACT 아님 —
governor는 순수 함수, 발주는 order_loop manage-tick(PROTECT phase) 소관.

## 2. 현구현 매핑 (실측 file:line 2026-07-05·`engine/position/`)

구 `v3_trader/position` migration 완료. manage-chain 우선순위 = `position_manager.py`:
| governor | 위치 | 상태 | phase |
|---|---|---|---|
| protective stop | `position_manager.py:74`(price≤current_stop→FULL_EXIT) | ✅ live | 전 상태 최우선 |
| TP1 partial + breakeven | `position_manager.py:84-94`(`breakeven_stop`) | ✅ live | INITIAL_RISK |
| TP2 partial + trail 시작 | `position_manager.py:97-104`(`trail_stop`) | ✅ live | TP1_LOCKED |
| RUNNER fixed-R trail | `position_manager.py:111-118`(high_water−trail_r·R) | ✅ live | RUNNER |
| eod_flatten(EOD 강제청산) | `engine/position/eod_flatten.py`(15:19 하드컷·L1 위임) | ✅ live+shadow | 전 상태 |
| anticipatory_exit(선제 손절) | `evaluate_anticipatory_exit`(order_loop.py:2699) | ✅ live+shadow | 관리틱 |
| stop_source(구조 스톱) | StrategySpec 훅(S00 D0) | 🔶 S01만 실값 | 진입 geometry |
| **chandelier(ATR trail)** | `common/quant/chandelier.py:113`(HighestHigh22−k·ATR) | ✅ **측정만**(backtest) | RUNNER 후보 |
| **time-stop** | `time_stop.compute_time_stop` | ◻ pure·**미배선(호출자 0)** | INITIAL_RISK |
| **arm_breakeven_stop** | `stop_manager.py:37` | ◻ pure·**미배선(호출자 0)** | INITIAL_RISK |

## 3. 구현 현황 (압축)

- ✅ protective/TP1/TP2/trail 4단 체인 live · SL raise-only(`raise_only` 클램프).
- ✅ eod_flatten·anticipatory_exit·stop_source(전략별 관리 차등 일부) shadow+live 실배선(R-트랙 성과).
- ◻ **time-stop·arm_breakeven_stop = 순수 함수만 완비, 배선 0** — grep 호출자 0건 실증(§5 F12).
- 죽은 돈(stall) 청산·+1R 반납 방지 primitive는 있으나 레버 미연결 = pure substrate 완비·attended 배선 대기.

## 4. 잔여·owner 대기 (전부 order-path·attended·SHADOW 측정 후 live)

**메타데이터 단일 확장 (모든 governor 공통 선결)**: 현 ManageContext=last_price+data_ok만. 한 번에 확장(중복 방지):
- `bars_held:int|None`(time-stop) = Position.opened_session + asof_session 완료봉. **entry terminal 후만 카운트**.
- `mfe_r:float|None`(time-stop+arm 공유·드리프트 방지) = inclusive high-water(`new_high=max(high_water,price)`)로
  `(new_high−entry)/per_share_risk`. **entry-finalized 후만 actionable**(성장 중 VWAP 재도출로 불안정).
- `atr:float|None`(chandelier) = day-cached 또는 rolling period-22. 전부 honest-None·**manage 구간 네트워크 I/O 금지**.

**배선 제약(§3.5 order_loop 실복잡도 — 전건 실코드 검증, 각 HIGH)**:
1. live-action을 `not has_working_buy`(entry_finalized)로 게이트 — working-BUY 성장 중 stop 올림 방지(shadow는 기록 가능).
2·3. mfe_r·bars_held = entry terminal 후 유효(첫 partial fill 기준 금지).
4. fail-soft: manage 구간 예외 = supervisor crash. 신규 필드 finite-guard·honest-None·config 오류는 boot에서 fail.
5. **giveback-before-TP1 비선점**: TP1 체크를 arm TIGHTEN_SL보다 먼저 또는 `price<tp1_target`일 때만 arm.
7. **TIME_EXIT→PositionAction 변환**: TimeStopAction.TIME_EXIT은 PositionAction 아님 → `FULL_EXIT(reason=time_stop)` 변환.

**상호작용 불변식**: `0≤lock_r≤arm_r<tp1_r`(armed_stop 레벨 TP1 아래) · time-stop(mfe_r<min)⊥arm(mfe_r≥arm)
상호배타 · chandelier vs fixed-R 둘 다 raise_only → max=보수. chandelier RUNNER-only(entry terminal 후 안전).

**chandelier parity(§5)**: live도 rolling period-22 high+ATR 공급해 backtest 동일규칙(권장) 또는 scalar를 별 cohort로.
신규 chandelier_stop 작성 금지(기존 재사용·`common.indicators.wilder_atr`).

## 5. 감사 findings (2026-07-05 — §11 등록부 귀속)

- ◻ **time_stop 미배선**: `compute_time_stop` 호출자 0·`ExitReason.TIME_STOP` emit 0(§4-A3 귀속).
- **S2 §4-A3** **arm_breakeven_stop 미배선**: `stop_manager.py:37` 호출자 0 — **+1R→−1R 반납 구간이 live·shadow
  양쪽 개방**(architecture "SL 올릴-수만" 위반의 구멍). +0.9R까지 갔다 되돌리면 stop은 여전히 entry-R(1.9R swing 무방비).
- **S3** anticipatory exit가 manage 작동 틱에 스킵: `order_loop.py:2694` `exit_sub is None and not has_ws and not has_wb`
  게이트 — manage 틱과 비대칭·테스트 부재. 배선 정합 시 명시 결정 필요.

## 6. 불변식 (위반 시 설계 무효)

- **SL raise-only**: long stop은 올리기만(`raise_only`) — 손실 회피 목적 SL 확대 절대 금지(architecture #1-3).
- protective(current_stop) 최우선·불변 — governor 추가는 그 다음.
- **exit ⊥ kill/session**: 청산은 차단 무관(자본 보존 직결).
- governor는 순수 함수 — position_manager/order_loop 미접촉(byte-identity). 배선은 attended·SHADOW 후.
- **measure-then-act(원칙 G)**: breakeven/time/chandelier stop 모두 보편적 선 아님(Kaminski-Lo·whipsaw) →
  forward cohort net expectancy 개선 입증 후에만 live(만들고 default off로 묵히기 금지·SHADOW는 켜되 live는 측정 후).

## §R2-c — arm_breakeven 배선 스펙 (2026-07-05·07 plan §R2와 동커밋)

- `ManageParams` += `arm_r: float = 0.75`·`lock_r: float = 0.0` — **미검증 prior**(+0.9R→-1R 무방비 갭
  차단 사고 서술의 중간값·0≤lock_r≤arm_r<tp1_r `__post_init__` fail-loud — S04 tp1 1.0과 정합 확인).
  env `ARM_R`/`LOCK_R`(TP1_R 패턴 — order/observe 양 main)·전략 오버라이드 자동 파급(_params_for 경유).
- 배선 = `position_manager.manage` 분기 3(protective)과 4(TP1) **사이**·`INITIAL_RISK` 한정:
  `mfe_r=(new_high−entry)/r` 즉석 계산(기존 값만) → `arm_breakeven_stop(...)` → 스톱 상향 시
  `PositionAction.TRAIL`/reason="breakeven_armed"(매도 없음·raise-only clamp 기존).
- arm_r ≥ tp1_r인 오버라이드 조합은 StrategySpec 교차검증에 등재(tp2>tp1 검증과 동형).
- live·shadow 동일 PositionManager 재사용 = 자동 파급(추가 배선 불요·기존 실증).


### §R2-c 검수 결과·잔여 귀속 (2026-07-06 v3-safety PASS — S0/S1/MAJOR 0·MINOR 5)
- 즉시 반영 3: open_risk 주석 정정(F1 — OpenBuyIntent로 계산 가능 사실 명시)·문서/docstring 정정(F2)·
  Position high_water≥entry 검증(F3 — 손상 영속이 arm fail-loud 재시작 루프化하던 latent 폐쇄).
- **귀속 2(공지-only 금지)**:
  | 위험 | 해소 | 귀속 |
  |---|---|---|
  | env ARM_R/LOCK_R가 전략 manage 오버라이드 6종에 비전파(F4 — 하드코딩 default·TP1_R env 동형 관행) | shadow arm 조정 시 오버라이드 값 직접 갱신이 경로임을 인지 — 카탈로그 조정 슬라이스에서 처리 | 11 plan §④ 환류(조정 절차에 명기) |
  | auto-kill 래치 공백(F5 — activate 쓰기 OSError 후 회복 틱에 breach 동결 퇴화·희귀) | 라이브 점화 attended 전제 + 재발 시 activate 재시도 루프는 이미 매 틱 — 점화 체크리스트 인지 항목 | system_flow_map §10 |
- live heat 과소집계 창(in-flight BUY 제외 — 기본값 우회 불가 bound) = open_buys 포함 후속 슬라이스 후보(F1 주석 명시).
