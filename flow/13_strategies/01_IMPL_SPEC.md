# 구현 스펙 (통합) — S0D 동적 계획 + S01 잔여 (2026-07-03 설계 확정)

> **이 문서 = Opus 구현 세션의 단일 진입점.** 대표님 지시: 설계(Fable)와 구현(Opus) 분리 —
> 여기 스펙대로 기계적으로 집행한다. 배경 근거는 각 트랙 research/·plan/ 참조(중복 서술 안 함).
>
> **구현 세션 부트 절차**: ①이 문서 정독 ②`S0D_dynamic_plan/plan/01_s0d_plan.md`·`S01_orb/plan/
> 01_s01_plan.md` §0 결정 확인 ③각 단계 착수 전 "구현 전 확인 포인트" 해소(원칙 A — 스펙의
> file:line 은 2026-07-03 HEAD 기준·drift 가능) ④단계당 1커밋·pytest 전체 green·make lint clean
> ⑤order-adjacent 단계는 v3-safety-reviewer, D1·D3 은 +deep-review order-path 렌즈 ⑥완료 시
> plan 체크박스 [x]·result 갱신. **불가침**: 총 1R 고정·가격 내림차순·수량 비증가·SL raise-only·
> ENABLE_TRADING/KIS 방화벽 무접촉·전 수치 env 또는 StrategySpec(전략 선언) 노출.

---

## 단계 0 — D0: 전략별 구조 스톱 훅 ✅ 완료(2026-07-03·검수 PROVISIONAL-PASS→FINDING 반영·ATR floor 잉여 제거)

**목표**: 손절 = 구조 레벨(orb_low·지지 zone) 기반 + ATR 최소거리 가드. S01 이 첫 소비자.

### 변경 명세

1. `engine/strategy/strategy_spec.py`
   - `_STOP_SOURCES = frozenset({"orb_low", "support_zone_lo", "support"})` (어휘 화이트리스트).
   - `StrategySpec.stop_source: str | None = None` — `__post_init__`: None 또는 ∈ _STOP_SOURCES
     (아니면 ValueError·boot fail-loud).
   - 신규 순수 함수:
     ```python
     def resolve_stop_source_level(spec: StrategySpec | None, key_levels) -> float | None:
         """spec.stop_source → 후보 key_levels 의 해당 레벨 값. spec/source/레벨 부재·비유한·<=0
         → None(honest — 호출부는 기존 tier ATR 경로 fallback)."""
     ```
     (key_levels 는 KeyLevels dataclass — getattr(key_levels, source, None) 후 유한·양수 검증.)
   - 레지스트리: `S01_orb` 에 `stop_source="orb_low"` 설정. 다른 전략은 None(v1 — S03 은 D3 에서).

2. `engine/risk/risk_sizer.py`
   - `SizingParams` += `structure_buffer_atr: float = 0.4`(구조 하단 아래 버퍼·research S0D-01
     0.3~0.5 중앙) · `structure_floor_atr_mult: float = 0.3`(최소 스톱 거리 — 과타이트 방지).
     `__post_init__`: 둘 다 finite>0.
   - `size_long(..., structure_stop: float | None = None)` 파라미터 추가. 로직(기존 support_floor
     분기 **이전**, atr_mult 산출 이후):
     ```python
     if structure_stop is not None and math.isfinite(structure_stop) and 0 < structure_stop < entry_price:
         stop_structure = structure_stop - p.structure_buffer_atr * atr
         stop_floor_cap = entry_price - p.structure_floor_atr_mult * atr
         stop_loss = min(stop_structure, stop_floor_cap)   # 롱: 낮은 값 = 넓은 쪽 (최소거리 보장)
         if stop_loss <= 0: return self._no_entry(atr_mult, "structure_stop_non_positive", ...)
     else:  # 기존 경로 그대로(tier ATR + support_floor lowering)
     ```
   - **상호배타 계약**: `structure_stop` 과 `support_floor` 동시 전달 = ValueError(설계 충돌 —
     structure 는 "구조 기준 배치", support_floor 는 "ATR 스톱을 zone 아래로 심화". 호출부가 전략
     stop_source 유무로 하나만 택함). 기존 호출부는 전부 support_floor 경로 = byte-불변.
   - `SizingResult` += `stop_basis: str`("structure:<source>" | "atr_tier" | "atr_tier+floor") —
     측정 스탬프용(additive·기존 생성자 default "atr_tier").

3. 호출부(order_loop `_evaluate_and_submit_entry` 사이징 직전 / observe `_dry_run_entry` →
   EntryEvalRow / shadow `_resolve_stop_qty`):
   - `spec = resolve_strategy(primary_playbook)` → `structure_level =
     resolve_stop_source_level(spec, candidate.key_levels)` → `size_long(...,
     structure_stop=structure_level)`(구조 경로일 땐 support_floor 전달 안 함).
   - EntryEvalRow += `stop_basis: str | None = None`(additive) — shadow conviction meta 와 함께
     feature_snapshot 에 스탬프(`"stop_basis"` 키).
   - env: `STRUCTURE_BUFFER_ATR`·`STRUCTURE_FLOOR_ATR_MULT` — 양 main() SizingParams 빌드에 추가
     (기존 SIZING_* env 블록과 동일 패턴·observe/order SAME env).

### 분기표(테스트 필수)
| 케이스 | 기대 |
|---|---|
| stop_source=None(타 전략) | 기존 tier ATR 경로 byte-불변(핀) |
| orb_low 유효(< entry) | stop=min(orb_low−0.4A, entry−0.3A)·per_share_risk 재계산·qty 축소 |
| orb_low ≥ entry / 비유한 / ≤0 | resolve→None → tier ATR fallback |
| 구조 스톱 후보 ≤ 0(저가주) | no_entry("structure_stop_non_positive") |
| structure_stop+support_floor 동시 | ValueError |
| floor cap 발동(orb_low 가 entry 바로 밑) | stop = entry−0.3A (최소거리 강제) |
| parity | order/observe/shadow 동일 입력→동일 stop·basis |

### 구현 전 확인 포인트
- SizingResult 소비처 전수(grep)에서 stop_basis additive 가 깨는 생성자 호출 없는지.
- watcher PULLBACK 의 support_floor 운반 경로(현행)와 신규 structure 경로가 같은 후보에서 겹치지
  않는지(현 stop_source 설정은 S01 만 → PULLBACK 계열 무접촉 확인).

---

## 단계 1 — Q2: S03 분리 + EOD 15:19 하드컷 ✅ 완료(2026-07-03·`0a435f1`shadow+split·`96acdd9`live·검수 진행)

**목표**: 단타 전략의 장마감 강제청산(연속체결 내) — ORB 규칙의 일부이자 단타 공통 관리축.

### 변경 명세

1. `engine/strategy/strategy_spec.py`
   - `StrategySpec.eod_flatten: bool = False`.
   - **S03 분리**: `S03_pullback` 삭제 → `S03d_pullback_day`(("INTRADAY_PULLBACK_RETEST",),
     "PULLBACK") + `S03s_pullback_swing`(("SWING_PULLBACK_BUY",), "PULLBACK").
   - `eod_flatten=True`: S01_orb·S02_vwap_reclaim·S03d_pullback_day·S05_momentum_chase.
     EVENT(S07·S08)·스윙(S03s·S04·S06)=False(측정 후 재검·plan §0-3).
   - 갱신 필요 테스트: `test_strategy_spec.py::test_resolve_strategy`(S03_pullback→S03d/S03s)·
     레지스트리 커버리지 테스트는 자동 통과(9 playbook 유일 매핑 유지).

2. 신규 순수 판정 `engine/position/eod_flatten.py`
   ```python
   @dataclass(frozen=True)
   class EodFlattenParams:
       cutoff: time = time(15, 19)   # env EOD_FLATTEN_HHMM="1519" 파싱(HHMM·범위검증 0900~1519)
   def eod_flatten_due(now_kst: datetime, params) -> bool:
       """연속체결 마감 직전 컷 — now(KST) 시각 >= cutoff. 날짜/휴장 판정은 호출부(세션 게이트)."""
   ```
   근거 상수는 market_session.KR_CONTINUOUS_CLOSE(15:20) 주석 참조(컷은 그 1분 전 prior).

3. `engine/shared/contracts/trade_journal.py`
   - ~~`ExitReason` += `EOD_FLATTEN`~~ **→ 구현 세션 확정(2026-07-03·Opus): 신설 불필요.** 기존
     `ExitReason.SESSION_FORCED_FLAT`("장 마감 강제청산(DAY 스타일)", trade_journal.py:69)이 정확히
     이 의미이고 **ALPHA_EXCLUDED_EXIT_REASONS 에 이미 미포함**(:102-104 주석: DAY 표본 보존 위해
     의도적 제외) → alpha_eligible 유지. **재사용**(원칙 3·코드 중복 금지). ExitTier.NONE(단일 청산).

4. shadow 배선(`shadow_lifecycle.py` + `observe_loop.py`)
   - ShadowBook 신규 `consider_eod(symbol, snapshot, *, now) -> None`: 해당 심볼 spec =
     `resolve_strategy_id(position.strategy_id)`; `spec and spec.eod_flatten and eod_flatten_due`
     → 기존 강제청산 경로(consider_stale 이 쓰는 flatten 내부 — `_force_flatten` 계열) 재사용,
     exit_reason=EOD_FLATTEN·체결가=관측가(slippage 적용 — stale 강제청산과 동일 규약).
   - pending(사다리/PULLBACK resting): cutoff 이후 해당 전략의 pending_limits **reap**(체결 없이
     소멸 — 15:19 후 신규 체결 없음). `consider_pending` 에 cutoff 게이트 추가 또는 consider_eod
     가 pending 도 정리(단일 책임: consider_eod 가 둘 다).
   - `_run_shadow_step` step-1 인근(관리 후·pending 전): priced/unpriced 무관 시각 판정이므로
     snapshot 없어도 reap 은 수행, flatten 은 priced 시(가격 필요 — unpriced 면 다음 priced 패스,
     stale-protection 이 백스톱).
   - EodFlattenParams: observe main env 로드 → ShadowBook 생성자 param(additive·기본값).
- 5. live 배선(`order_loop.py` PROTECT 루프): 관리 dispatch 직전 — `eod_flatten_due(effective_now)`
     ∧ spec.eod_flatten → `_submit_market_sell(전량)` (기존 보호청산 경로 재사용·사유 로깅).
     동일 env. **주의**: 같은 틱 중복 제출 방지 — 이미 working SELL 있으면 skip(기존 보호경로
     dedup 규약 재사용).

### 분기표
| 케이스 | 기대 |
|---|---|
| 15:18:59 | no-op |
| 15:19:00 단타 포지션 | 전량 청산(EOD_FLATTEN·slippage 적용) |
| 스윙(S03s/S04/S06)·EVENT | 무접촉 |
| strategy_id=None(복원 구포지션) | 무접촉(글로벌=False 안전) |
| pending 사다리 잔량 | reap(체결 아님) |
| 휴장/세션 밖 | 세션 게이트로 미도달 |
| 이미 EXITED / working SELL 존재(live) | no-op/skip |
| cohort | EOD_FLATTEN trade 가 alpha_eligible=True 로 집계 |

### 구현 전 확인 포인트 (2026-07-03 Opus 세션 해소 완료)
- ✅ shadow 재사용 헬퍼 = `ShadowBook._force_full_exit(symbol, sp, *, exit_price, reason, now)`
  (shadow_lifecycle.py:994 — slippage 적용·EXIT_SIGNAL/FILL/TRADE_CLOSED emit·_accrue_realized·
  book pop). consider_eod 가 이걸 `reason=SESSION_FORCED_FLAT` 로 호출. exit_price=관측가(snapshot.price).
- ✅ live 재사용 = `_submit_market_sell(runtime, rt, position, qty_at_submit, *, sell_qty, reason,
  action, alert)`(order_loop.py:1076). PROTECT 루프 `_tick_protect`(:2578) 의 manage 디스패치 루프
  (:2616) 맨 앞에서 eod 판정 → 조건 충족 시 full SELL + `continue`(정상 manage 스킵). dedup =
  `has_working_sell`(working_sell_symbols) 이미 루프에 있음. now 는 `_tick_protect(now=...)` 파라미터.
- ✅ 마감 상수 = `KR_CONTINUOUS_CLOSE`(market_session.py:47 = 15:20). cutoff prior = **15:19**(1분 전).
- `EOD_FLATTEN_HHMM` 파싱: 양 main(observe/order) — 기존 env 파싱 패턴 동형(HHMM 문자열→time 검증).

---

## 단계 2 — D1: 선제 손절 ✅ 완료(2026-07-03·`63c0825`shadow+순수·`76eba98`live·검수 진행)

**목표**: "손절선에 무조건 닿을 하락 시그널" = 3중 게이트 충족 시 원 스톱 전 선제 청산.
반대 증거 실존 → **비교 측정 스탬프 필수**(EV 개선 여부는 cohort 가 판정).

### 변경 명세

1. **진입 시점 thesis stash** (보유 중 재평가 입력 동결·look-ahead-safe)
   - 신규 계약 `engine/position/position_thesis.py`:
     ```python
     @dataclass(frozen=True)
     class PositionThesis:
         invalidation: tuple[str, ...]      # candidate.invalidation 토큰(진입 시점)
         support_zone_lo: float | None      # 선제손절 기준 구조 하단(stop_source 레벨과 동일 소스)
         trigger_ref: float | None
         entry_rvol: float | None           # 진입 시점 rvol(볼륨 게이트 비교 기준)
         def to_dict / from_dict            # D7/store 왕복(additive)
     ```
   - shadow: `ShadowPosition` 에 `thesis: PositionThesis | None = None`(consider_entry/arm 시
     candidate 에서 생성) + `_persist/_restore` 왕복(구 book 파일 None=미적용 안전).
   - live: `RuntimeStateStore` payload 에 `position_thesis: dict[sym, dict]` additive 섹션 —
     `_submit_entry_buy` 시 기록·fill 후 유지·전량 청산 시 제거(store 계약 확인 포인트).

2. **순수 판정기** `engine/position/anticipatory_exit.py`
   ```python
   @dataclass(frozen=True)
   class AnticipatoryParams:
       confirm_polls: int = 3        # 연속 관측가 < 구조 하단 (종가 확정 프록시 — 폴링 한계 정직)
       rvol_min: float = 1.5         # 이탈 시 rvol 게이트(분봉 없는 v1 볼륨 프록시 — 한계 명기)
       defense_fail_min: int = 2     # 하단 회복→재이탈 사이클 수
   @dataclass(frozen=True)
   class AnticipatoryState:          # per-position·shadow D7/store 영속(additive)
       below_streak: int = 0
       defense_fails: int = 0
       was_below: bool = False
   def evaluate_anticipatory_exit(state, *, price, structure_lo, raw_rvol, params
       ) -> tuple[Verdict("EXIT"|"HOLD"), AnticipatoryState, str]:
       """게이트: below_streak>=confirm_polls ∧ defense_fails>=defense_fail_min ∧ rvol>=rvol_min.
       structure_lo None → 항상 HOLD(미적용·honest). 상태 전이: price<lo → streak+1, was_below=True;
       price>=lo ∧ was_below → defense_fails+1(회복), streak=0, was_below=False."""
   ```
   ⚠️ 게이트 ③(defense_fail)은 "회복 후 재이탈"이 streak 재축적으로 표현됨 — EXIT 조건은
   (streak 충족 ∧ 과거 defense_fails 충족 ∧ rvol 충족) AND 전부. env:
   `ANTICIPATORY_CONFIRM_POLLS`·`ANTICIPATORY_RVOL_MIN`·`ANTICIPATORY_DEFENSE_FAILS`·
   `ANTICIPATORY_EXIT_ENABLED`(기본 **true** — enabled 기본 가동 원칙, 격리는 env).

3. **배선(루프 레벨·stale-protection 선례 동형)**
   - shadow: `_run_shadow_step` step-1 — priced 포지션에 대해 thesis.support_zone_lo 기준 평가,
     EXIT → 강제청산(exit_reason 신규 `ANTICIPATORY_EXIT`·alpha_eligible 유지·slippage 적용).
     state 는 ShadowPosition 에 영속.
   - live: PROTECT 루프 동형(state 는 store 사이드맵). **raw_rvol**: order 루프는 이미 산출,
     observe 는 `_dry_run_entry` 산출분을 쓸 수 없음(보유 심볼은 후보 아닐 수 있음) →
     `obs.indicators.get_rvol(sym, today_volume=snapshot.volume)` 직접 호출(force-poll 심볼 —
     콜 예산 영향 확인 포인트).
   - **비교 측정 스탬프**: EXIT 발화 시 trade_events 에 `anticipatory` 메타(feature 또는
     ClosedOutcome 인접): {fired_at_price, original_stop, saved_r_estimate=(exit−stop)/psr}.
     cohort 판정 = ANTICIPATORY_EXIT trades net-R vs STOP_HIT trades net-R (집계 비교 —
     per-trade counterfactual 은 청산 후 미관측이라 v1 불가·정직 명기).

### 분기표
| 케이스 | 기대 |
|---|---|
| 꼬리 1회 관통(streak<3) | HOLD |
| 3연속 이탈 ∧ defense 0회 | HOLD(게이트 ③ 미충족) |
| 회복→재이탈 2회 ∧ 3연속 ∧ rvol 1.6 | EXIT |
| rvol<1.5 나머지 충족 | HOLD(무거래량 하락 = 게이트 ②) |
| thesis 없음(구 포지션) | HOLD 영구(미적용) |
| ENABLED=false | 판정기 미호출 |
| 재시작 | state/thesis 왕복 후 이어서 카운트 |
| stop 이 먼저 닿음 | 기존 stop_hit 우선(관리 사다리 선행 — 호출 순서: manage 후 anticipatory) |

### 구현 전 확인 포인트
- ExitReason 신규 2종(EOD_FLATTEN·ANTICIPATORY_EXIT)의 map_exit_reason/exit tier 매핑 영향 전수.
- ShadowPosition dataclass 확장(thesis·anticipatory state) 시 _persist 스키마 하위호환.
- live PROTECT 루프에서 rvol 호출의 rate-limit 영향(보유 수 소량이라 미미 예상 — 실측 확인).

---

## 단계 3 — D3: TranchePlan shadow 사다리 + 2차 앞당김 (검수 최상 + deep-review)

**목표**: 눌림 전략(S03d/S03s)의 1차/2차 사전 계획 사다리를 shadow 에 가동. live 는 P6-4/5+
L3(cancel probe) 후속 — v1 shadow 전용(주문 0·reap 즉시 가능).

### 변경 명세

1. **plan 생성(진입측)** — observe `_run_shadow_step` entries 단계:
   - 대상: primary ∈ {INTRADAY_PULLBACK_RETEST, SWING_PULLBACK_BUY} ∧ `support_zone_lo/hi` 유효
     ∧ zone_hi > zone_lo(진짜 구간). 그 외(기존 단일 PULLBACK_LIMIT 경로) 불변.
   - legs: 1차 = zone_hi(현 anchor 와 동일)·2차 = zone_lo. qty 배분 prior = **60/40**
     (env `TRANCHE_SPLIT="60,40"` — 비증가 검증은 TranchePlan 이 기계 강제).
     plan_stop = zone_lo − structure_buffer_atr×ATR(D0 와 동일 버퍼·plan_stop<leg2 검증 통과 필요
     — buffer>0 이면 자동 충족). `build_tranche_plan` 기존 시그니처 재사용(확인 포인트: 입력 형태).
   - ShadowBook 신규 상태 `plans: dict[sym, ShadowPlan]`(plan + leg status + D7 영속).
     기존 `pending_limits`(단일)와 겹치지 않게: **plan 경로는 pending_limits 미사용**(plan 이
     자체 leg resting 을 관리) — 종목당 plan 1개·plan 있으면 단일 pending 경로 비활성.

2. **체결·회계**
   - leg1 fill(price≤leg1): `_open(qty1, entry=leg1가, stop=plan_stop)` — per_share_risk =
     leg1 − plan_stop.
   - leg2 fill(price≤leg2 ∧ position open ∧ state==INITIAL_RISK): **Position rebuild** —
     entry=가중평균(leg1가·leg2가), initial_stop=plan_stop, per_share_risk=weighted−plan_stop,
     qty_initial=qty_open=합계, current_stop=max(기존 current_stop, plan_stop)(raise-only 유지·
     기존이 breakeven 으로 올라간 상태면 state≠INITIAL_RISK 라 도달 불가), high_water=max 유지.
     ENTRY FILL 이벤트 추가 emit(같은 trade_id·leg 메타).
   - **reap 규칙**: position 전량 청산 시 plan 잔여 leg 소멸 · state 가 INITIAL_RISK 이탈(TP1)
     시 leg2 소멸 · plan_reap_targets(PLAN_INVALIDATED: 관측가≤plan_stop) 시 미체결 전량 소멸 ·
     EOD(단계 1)·stale-reap horizon 준용.
     > ⚠️ **2026-07-03 R3-S3 검수 정정**: PLAN_INVALIDATED 취소는 **체결 평가 후 잔여 미체결 leg 에만**
     > 적용한다(fill-through 선행). leg 는 각 지정가 resting BUY LIMIT 이므로 관측가가 plan_stop 아래로
     > 관통하려면 반드시 각 leg 지정가를 먼저 통과 = live 라면 이미 체결됐다. 취소를 체결보다 선행하면
     > gap-through 손실 trade 를 cohort 에서 삭제해 expectancy 상방 편향. 근거=consider_pending 확립 규약
     > (invalidation reap 이 체결을 선점하지 않음)·[[feedback-shadow-faithful-to-live-20260629]]. 모든 leg
     > trigger>plan_stop 불변식(build_tranche_plan) 하에 이 취소 분기는 defense-in-depth(불변식 붕괴 시만 도달).
   - 측정: ENTRY_SNAPSHOT 은 plan 생성/leg1 체결 시 1회(target_qty=계획 총량), leg fill 은
     FILL 이벤트(builder 가 fills 에서 entry VWAP 재도출하는지 **구현 전 확인 포인트** —
     안 하면 closed_trade_builder 확장 또는 leg2 rebuild 시 SNAPSHOT 보정 이벤트 설계 재검토).

3. **2차 앞당김** (plan §0-4 해소안 그대로 — 불변식 보존이 핵심)
   - 조건(전부 AND): leg2 pending ∧ position open ∧ INITIAL_RISK ∧ 관측가 p ∈ (leg2가, leg1가)
     ∧ **지지 확인** = (leg1 체결 후 최저 관측가가 zone 폭의 50% 이상 침투했다가) ∧ (직전 2연속
     관측가 상승) ∧ raw_rvol ≥ `EARLY_TRANCHE_RVOL_MIN(1.5)`.
   - 체결: fill at p. **qty_early = min(qty2_planned, floor(잔여리스크 / (p − plan_stop)))**,
     잔여리스크 = 계획 총 리스크(1R) − leg1 리스크(qty1×(leg1−plan_stop)). qty_early < 1 → skip
     (앞당김 무산·leg2 pending 유지). → 1R 고정·수량 비증가(qty_early ≤ qty2 ≤ qty1)·가격
     내림차순(p < leg1가) 전부 보존 — **이 세 가지를 property 테스트로 핀**.
   - 측정: LEG_EARLY 메타(p, 계획가, qty 축소분) — "앞당김 vs 계획가 대기" 비교 cohort 축.
   - VI 게이트: 시그널 부재 → v1 미적용(정직 명기·웹소켓 후).

### 분기표(핵심)
| 케이스 | 기대 |
|---|---|
| zone 유효 눌림 후보 | 2-leg plan 생성(단일 pending 경로 비활성) |
| zone 부재/degenerate | 기존 단일 PULLBACK 경로 불변(핀) |
| leg1 만 체결 후 반등 TP1 | leg2 소멸(INITIAL_RISK 이탈) |
| gap-down ≤ plan_stop | leg2(및 미체결 leg1)는 지정가 체결(fill-through)·포지션은 다음 manage 패스가 stop_hit 청산(R3-S3 정정) |
| 앞당김 조건 충족 | p 체결·qty 재계산·불변식 3종 유지 |
| 앞당김 후 잔여리스크<1주 | skip·pending 유지 |
| 재시작 | plan/leg 상태 D7 왕복 |
| 총손실 | 어떤 경로든 ≤ 1R(property: 모든 체결 조합에서 Σqty×(entry−plan_stop) ≤ 계획 리스크) |

### 구현 전 확인 포인트 (2026-07-03 Opus 세션 검증 완료)
- ✅ **substrate 준비 완료** = `engine/entry/tranche_plan.py`. `build_tranche_plan(*, plan_id, symbol,
  ladder_prices[강한 내림차순], plan_stop[<최저가], total_risk_budget_krw[1R], account_equity,
  created_at_utc, max_position_pct=20, weights[비증가·기본equal], first_is_immediate=True) →
  TranchePlan | None`. **불변식 전부 기계 강제**(내림차순·비증가 anti-martingale·plan_stop<모든 leg·
  1R budget·notional cap·trailing leg <1주 DROP). TrancheLeg{tranche_id,trigger_price,qty,trigger,
  status(PENDING/FILLED/CANCELLED)}·weighted_entry()·total_risk_krw()·pending_legs()·with_status()·
  to_dict/from_dict. 소비자 0 확인(limit_reaper 만 참조). **→ D3 legs 입력 = ladder_prices=[zone_hi,
  zone_lo], weights=TRANCHE_SPLIT(60,40), plan_stop=zone_lo-buffer*ATR, budget=1R.**
- ⚠️ **closed_trade_builder(closed_trade_builder.py:81) = 첫 ENTRY_SNAPSHOT 채택·fills 에서 VWAP
  재도출 안 함**. → **설계 결정**: leg2 rebuild 시 Position.entry_price 는 weighted 로 갱신되고
  TRADE_CLOSED(ClosedOutcome)의 realized R 은 Position 실 entry 기준(정확). 단 ENTRY_SNAPSHOT 의
  entry_avg_fill_price 는 leg1 가로 동결(provenance 표시용·R 산출 미사용). **택: SNAPSHOT 은 계획
  총량(target_qty)·leg1 가로 1회 emit(immutable 유지), 실 평단·R 은 Position/ClosedOutcome 이 담당**
  (measurement 정직: SNAPSHOT=계획, CLOSED=실현). 불일치는 leg 메타로 표기.
- ✅ **gross/committed 회계**: `_committed()=len(positions)+len(pending_limits)`(:288)·gross 는
  pending_limits 합산(:320). **plan 은 별도 dict 이므로 _committed/gross 에 plan 의 미체결 leg 도
  더해야 함**(안 그러면 과노출 cap bypass = 과거 MAJOR). → **결정: `_committed`·`_compute_gross`
  에 plan pending leg(qty×trigger_price) 가산**(pending_limits 규약과 정합·센다).

---

## 단계 4 — Q3: 측정 축 + 첫5분 vol persist (scanner-side·저위험)

1. 진입 feature 스탬프 확장(shadow provenance): `orb_range_pct`(5m 폭/시가)·`vs_orb15`(진입가의
   15m 레벨 대비 위치)·gap 신호(기존 태그 재사용) — conviction dict 와 병렬 키.
2. 첫5분 거래량 persist: 신규 `shared/logs/<mode>/first5m_volume-YYYY-MM-DD.jsonl`
   (log_partition `dated_log_filename` 재사용·retention 규약 c90/d없음-gzip) — 09:06 스캔 시
   심볼당 1줄 {symbol, vol_5m, auction_in_first_bar: bool|None}. 소비자 = v2 RVOL(14일 warm-up 후).
   **probe 선행**(plan §0-6): 09:00 봉 auction 할당 — 산출 코드에 TODO 금지, probe 결과 반영
   필드(auction_in_first_bar)로 정직 처리.

---

## 구현 순서·검증 게이트 요약

| 순서 | 단계 | 위험 | 검수 |
|---|---|---|---|
| 1 | D0 구조 스톱 | order-adjacent | v3-safety-reviewer + narrow("배수/구조스톱이 예산·기하 계약 유지") |
| 2 | Q2 EOD+S03 분리 | 신규 청산 경로 | v3-safety-reviewer |
| 3 | D1 선제 손절 | 신규 청산 경로+상태 | v3-safety-reviewer + **deep-review order-path 렌즈** |
| 4 | D3 사다리+앞당김 | 진입·회계 최상 | v3-safety-reviewer + **deep-review** + property 테스트(1R·내림차순·비증가) |
| 5 | Q3 측정·persist | 저위험 | pytest+lint |
| 6 | result.md(S01·S0D) 박제 + OVERVIEW 갱신 + STATUS 커서 | — | 전체 pytest·재검 |

**공통**: 각 단계 커밋 green·기본값 byte-safety(오버라이드/신규 경로 미사용 시 기존 동작 불변)를
테스트로 핀·모든 신규 수치는 env 또는 StrategySpec·검수 verdict 에 `self-reviewed, no cross-model`.
