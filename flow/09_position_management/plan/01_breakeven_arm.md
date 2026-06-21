# flow/09 MFE-armed breakeven stop 구현계획 (봇 off·pure stop geometry)

> [[research/01_giveback_breakeven_arm.md]] 결론 → 순수 함수만 구현(stop_manager.py). 배선(position_manager
> 분기·ManageParams 필드·tp1_r 교차제약·신규-포지션-한정 rollout)은 order-path·attended·SHADOW 측정 후.
> 이번 슬라이스 = `stop_manager.arm_breakeven_stop` + 테스트만.

## 함수: `v3_trader/position/stop_manager.py` 에 추가
```
arm_breakeven_stop(current_stop, entry_price, per_share_risk, mfe_r, arm_r, lock_r=0.0) -> float
```
- 순수 stop geometry(raise_only/breakeven_stop/trail_stop 같은 계열·float 반환). `raise_only` 재사용.
- 분기(원칙 H, 순서 고정 — config·geometry 먼저 unconditional, 그 다음 data):
  | # | 조건 | 결과 |
  |---|---|---|
  | 1 | `arm_r` bool / non-finite / `<= 0` | **raise ValueError** — arm_r=0=진입직후 항상 BE footgun |
  | 2 | `lock_r` bool / non-finite / `< 0` or `> arm_r` | **raise ValueError** — partial-loss/관측초과 lock |
  | 3 | `entry_price` bool / non-finite | **raise ValueError** — stop 스케일 입력 |
  | 4 | `per_share_risk` bool / non-finite / `<= 0` | **raise ValueError** — +inf→강제청산·음수→loss-lock·nan→silent no-op 차단(deep-review) |
  | 5 | `mfe_r is None` | **return current_stop**(no-op) — 데이터 부재로 stop 안 올림 |
  | 6 | `mfe_r` bool / non-finite / `< 0` | **raise ValueError** — MFE≥0 불변(trade_attribution.py:50) |
  | 7 | `mfe_r >= arm_r` | `raise_only(current_stop, entry_price + lock_r * per_share_risk)` — arm |
  | 8 | else (`mfe_r < arm_r`) | `return current_stop` — 아직 arm 안 됨 |
- bool은 int 서브클래스 footgun → `type(x) is bool` 명시 거부(time_stop·cohort 가드와 일관).
- **자기방어(deep-review)**: fail-loud 계약을 광고하므로 stop을 스케일하는 entry/R도 **무조건 검증**(Position
  경계 우회 caller가 corrupt R 전달 시 `max(stop,NaN)==stop` silent no-op / +inf stop을 차단). config·geometry는
  data(mfe_r) 유무와 무관하게 항상 검증.

## 불변식 (봇 off·order_loop 무접촉)
- 순수 함수만. position_manager/order_loop 미접촉(byte-identity). raise_only로 SL 올리기만(architecture #1-3).
- 미배선(time_stop·invalidation 선례): 호출은 attended/SHADOW 후. 이번엔 함수+테스트만.

## 테스트: `tests/unit/test_stop_manager.py` (기존 있으면 추가, 없으면 신규)
- arm 발화(mfe_r≥arm_r→entry+lock_r·R, raise-only)·미발화(mfe_r<arm_r→불변)·no-op(None)·fail-loud
  (mfe_r 음수/bool/non-finite·arm_r≤0/non-finite·lock_r 음수/bool/>arm_r).
- raise-only: candidate가 current_stop보다 낮으면 current_stop 유지(되돌림이 stop 못 내림).
- lock_r=0=breakeven(entry)·lock_r>0=부분 lock·경계(mfe_r==arm_r=발화·lock_r==arm_r=허용).
- armed stop이 현재가 위(이미 되돌림): 함수는 stop level만 계산(즉시 exit은 wiring의 protective 체크 소관).
- 기존 raise_only/breakeven_stop/trail_stop 회귀 불변.

## 검수단 (order-path-adjacent·강도 상)
- 전체 baseline + Codex `/codex-safety`(stop geometry·raise-only 불변·double-jeopardy) + ultracode Workflow
  deep-review(order-path 렌즈). 맹신 금지 ground-truth.

## 배선 게이트 (다음·order-path·attended — 이번 슬라이스 아님)
1. ManageParams에 `be_arm_r: float|None=None`(None=비활성)·`be_lock_r: float=0.0` 추가 + __post_init__에서
   `0≤lock_r≤arm_r<tp1_r` 교차제약(tp1_r과 같은 dataclass라 여기서 강제).
2. position_manager INITIAL_RISK 분기: protective(current_stop) 다음·TP1 전에 armed_stop 계산 →
   `price≤armed_stop`이면 FULL_EXIT, 아니면 `armed_stop>current_stop`일 때 TIGHTEN_SL(무브로커).
3. SHADOW 기록(would_arm) → forward cohort(arm된 포지션의 net expectancy vs 미arm) → 측정 통과 시 live
   (신규 포지션 한정 rollout). 통과 못 하면 비활성 유지(원칙 G).
4. **고수익 비교(후속)**: BE-lock(이번) vs MFE-giveback trail vs ATR-Chandelier 3정책 동일 cohort SHADOW 비교.
