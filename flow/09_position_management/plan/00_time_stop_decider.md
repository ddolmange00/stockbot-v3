# flow/09 time-stop 순수 decider 구현계획 (봇 off·order_loop 무접촉)

> [[research/00_time_stop_methodology.md]] 결론 → 순수 decider 구현. 배선(메타 생산·position_manager 분기)은
> order-path·attended·SHADOW 후. 이번 슬라이스 = `v3_trader/position/time_stop.py` + 테스트만.

## 모듈: `v3_trader/position/time_stop.py`

### TimeStopAction (StrEnum)
- `HOLD = "hold"`
- `TIME_EXIT = "time_exit"`

### TimeStopParams (frozen dataclass, env-tunable·__post_init__ fail-loud) — Design 1 단일 임계
- `stall_bars: int` — 조건부 vertical barrier(이후 dead-money stall 평가). 검증: `isinstance(int) and >= 1`.
- `min_mfe_r: float` — dead-money 임계(mfe_r < 이것 = dead). 검증: `isfinite and > 0`(**0 거부**=stall unreachable
  footgun, deep-review Finding 1). triple_barrier.py:48 idiom을 bool 가드로 **확장**(triple_barrier 자체는 True 통과).
- ~~max_bars~~ **제거**: MFE-독립 hard horizon은 INITIAL_RISK의 high-MFE winner를 flush(deep-review Finding 2,
  실코드 검증). MFE 게이트를 horizon에도 적용하면 mfe monotonic이라 redundant → 단일 stall로 수렴.

### TimeStopContext (frozen dataclass)
- `state: PositionState` — INITIAL_RISK만 평가 대상.
- `bars_held: int | None` — 진입 후 완료봉 수(메타 생산은 order-path). None=메타 미가용.
- `mfe_r: float | None` — 보유 중 최대 유리 excursion(R, ≥0, inclusive high-water). None=미가용.
- `current_r: float | None` — 현 미실현 R. **결정 미사용**(record·코호트 분석용만, Codex Q2).

### TimeStopDecision (frozen dataclass)
- `action: TimeStopAction`
- `reason: str` — no_holding_data | not_applicable_state | too_early | no_mfe_data | making_progress | time_stop_stall | time_stop_max_horizon
- `exit_reason: ExitReason | None` — TIME_EXIT일 때 `ExitReason.TIME_STOP`, 아니면 None.
- `to_dict()` — 저널/SHADOW 기록용(current_r 포함).

### compute_time_stop(ctx, params) -> TimeStopDecision — 분기 테이블 (원칙 H, 순서 고정·Design 1)
| # | 조건 | 결과 |
|---|---|---|
| 0 | `not isinstance(state, PositionState)` | **raise TimeStopError** — StrEnum 값-동등 footgun(raw "initial_risk") 차단 |
| 1 | `state is not INITIAL_RISK` | HOLD(not_applicable_state) — TP1+ winner는 trail 소유 |
| 2 | `bars_held is None` | HOLD(no_holding_data) — 메타 미가용, 절대 청산 안 함 |
| 3 | `type(bars_held) is bool` or not int or `< 0` | **raise TimeStopError**(계약위반·fail-loud) |
| 4 | `bars_held < stall_bars` | HOLD(too_early) |
| 5 | (past horizon) `mfe_r is None` | HOLD(no_mfe_data) — 판정불가, **calendar-only flush 없음** |
| 6 | `mfe_r` bool / non-finite / `< 0` | **raise TimeStopError**(MFE≥0 불변 위반) |
| 7 | `mfe_r < min_mfe_r` | **TIME_EXIT(time_stop_stall)** — 죽은 돈 |
| 8 | else (`mfe_r ≥ min_mfe_r`) | HOLD(making_progress) — 움직인 winner/giveback, MFE 게이트가 보호 |

- **MFE 게이트가 horizon에서도 winner 보호**(high MFE in INITIAL_RISK = BUY working/partial 미booking →
  trail 소유, flush 금지). current_r은 record echo만(결정 미사용). TIME_EXIT `exit_reason=ExitReason.TIME_STOP`.

## 불변식 (봇 off·order_loop 무접촉)
- `time_stop.py`는 순수 함수만. order_loop/position_manager 미import·미접촉(byte-identity·invalidation.py 선례).
- 결정은 ACT 아님(이번 슬라이스). 배선(position_manager 분기·메타 생산)은 별 슬라이스·attended·SHADOW 후.
- 임계값=env 설정(라이브 배선 시), measure-then-act(원칙 G): forward 코호트(time_stop된 자본 회수가 net R
  개선했나)로 튜닝 후 라이브.

## 테스트: `tests/unit/test_time_stop.py`
- 분기 9건 각 1+ 케이스(state gate·None·fail-loud bool/음수/non-finite·too_early·max_horizon·no_mfe·stall·progress).
- params 검증(soft≥max·min_mfe_r 음수/비유한·bool 거부).
- TP1_LOCKED/RUNNER → 항상 HOLD(not_applicable) — winner 보호 회귀핀.
- max_horizon이 mfe_r None에서도 발화(duration backstop) + stall은 mfe_r None에서 HOLD(no_mfe_data) 구분.
- to_dict round-trip + exit_reason 매핑.

## 검수단 (position-management·order-path-adjacent → 강도 상)
- 전체 baseline + `/codex-safety`(time-stop이 winner·protective stop과 double-jeopardy 없는지·순수성·order_loop
  무접촉) + ultracode Workflow deep-review(order-path 렌즈: state gate 누수·fail-loud·계약). 맹신 금지 ground-truth.

## 배선 게이트 (다음·order-path·attended — 이번 슬라이스 아님)
1. 09 metadata: Position.opened_at(진입 session) + ManageContext.asof → bars_held 생산.
2. position_manager.evaluate: protective stop 다음·TP1 전 우선순위에 time-stop 분기(INITIAL_RISK만).
3. inclusive high-water(`new_high`)로 mfe_r 산출해 ctx 구성.
4. SHADOW 기록(would_time_stop) → forward 코호트 → 임계값 튜닝 → 라이브.
