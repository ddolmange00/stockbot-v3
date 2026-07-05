# flow/09 position_management — 자료조사 (time-stop + giveback/breakeven-arm 방법론·수치 prior)

> 구현현황·계약 = `flow/09_position_management/plan.md`. 관통 최종형태 = system_flow_map §6. 이 문서 =
> **governor 방법론 근거·출처·수치 prior·prior 검증도**. 구 research/ 2파일(time_stop_methodology·
> giveback_breakeven_arm) 통합. ⚠️ 검수 backend 표기 정정: 원 조사는 Codex 자문 인용이나 현 표준 = 자체
> 스택 단독(⛔Codex 중단 2026-06-28) — 인용된 방법론 주장은 **맹신 금지·실코드 grep 대조 전건 TRUE 확인분만** 유지.

---

## A. time-stop governor — 죽은 자본(stall) 회수

**수익 논거**: 손실=protective stop, 수익=trail/TP가 처리. time-stop은 **중간(flat/stall)** — TP1조차 못 간 채
자본만 점유하는 포지션을 청산해 더 나은 셋업에 재배치(opportunity cost). 자본 회전율↑ = 단위시간당 expectancy↑.

**방법론 근거(맹신 금지·코드 대조 TRUE)**:
1. **Triple-barrier vertical barrier**(López de Prado, AFML): `common/quant/triple_barrier.py:28` VERTICAL=시간
   만료·`max_bars:int`(:38, `isinstance(int) and >=1` 검증 :48). time-stop = 이 vertical barrier를 라이브
   포지션-관리로 이식. 검증 idiom을 bool 가드로 **확장**(triple_barrier 자체는 bool 미가드=별건 out-of-scope).
2. **MFE/MAE by-bar (Build Alpha E-Ratio)**: bar별 MFE/MAE → 특정 bar 이후 E-Ratio 붕괴 시 보유 무의미.
   V3 `trade_attribution.py:50` `mfe_r = mfe/|entry−stop| (R, ≥0)` 실존·**MFE≥0 불변**(:78) → mfe_r 음수=계약위반(fail-loud 근거).
3. **Tharp expectancy-per-unit-time / AmiBroker avg bars held**: 보유봉수를 직접 줄이는 lever.
4. **Turtle/Donchian**: canonical exit = N-day price-channel(elapsed-time 아님) → "사전정의 systematic exit"
   근거로만 인용, elapsed-time 직접근거로는 부적합(정직 표기).
5. **Chande efficiency**: `trade_attribution.py` 주석 공식 = book·web-unverified → **live trigger 근거 금지·
   SHADOW diagnostic만**. 그래서 time-stop 결정로직에서 efficiency 배제(mfe_r + bars_held만 판정).

**설계 결론 (deep-review 23-agent 후 Design 1 — 단일 조건부 vertical barrier)**:
- INITIAL_RISK 전용 state-gate. state≠INITIAL_RISK → HOLD(TP1+ winner는 trail/TP 소유). 비-enum state=fail-loud.
- 단일 트리거: `bars≥stall_bars ∧ mfe_r<min_mfe_r → TIME_EXIT(time_stop_stall)`.
- **MFE 게이트가 모든 분기에서 winner 보호**: horizon에서도 mfe_r≥min_mfe_r이면 HOLD(making_progress).
  MFE-독립 hard horizon **제거**(deep-review Finding 1·2: INITIAL_RISK도 high MFE 보유 가능=order_loop WORKING-BUY
  성장·high_water monotonic 실증 → hard horizon은 winner를 calendar로 절단). mfe monotonic이라 stall로 수렴.
- **min_mfe_r > 0 강제**: 0이면 mfe<0 불가라 stall 영구 unreachable=governor 무력화(Finding 3).
- mfe_r None=판정불가 HOLD(no_mfe_data·**calendar-only flush 없음**). current_r은 **결정 미사용**(record·코호트만).
- `ExitReason.TIME_STOP`(예약 `trade_journal.py:67`)이 소비처. reason = `time_stop_stall`(라이브 전용·upstream
  `watch/invalidation.py:279` `time_stop_expired`[C1 후보만료]와 충돌 회피).

**수치 prior(env-tunable·measure-then-act)**: stall_bars·min_mfe_r = env 설정. 손추측 금지 → 이론 prior로 시작 →
forward 코호트(time-stop된 자본 회수가 net R 개선했나)로 튜닝 후 라이브.

---

## B. giveback 보호 (MFE-armed breakeven stop) — 되돌린 winner 보호

**갭(실코드 검증)**: INITIAL_RISK(TP1 전)에선 stop이 절대 안 올라감 — breakeven은 TP1에서만
(`position_manager.py:89`), trail은 RUNNER에서만. → +0.9R(TP1=1R 직전)까지 갔다 되돌리면 stop은 여전히 entry-R
→ +0.9R 포지션이 −1R로(1.9R swing) 무방비. 측정 primitive는 존재(`trade_attribution.py:256` `giveback_r =
mfe_r − realized_r`·`etd_pct`)이나 **보호 governor 부재**(grep: arm/giveback/breakeven-arm 0건).

**방법론(정직·중요)**: **breakeven stop은 보편적 선(善)이 아님** — Kaminski & Lo: random-walk서 단순 stop-loss는
기대수익을 **낮춤**, momentum/trend 존재 시에만 가치. Han/Zhou/Zhu: momentum crash 완화엔 유효 가능. Zambelli:
stop threshold는 관행적 임의설정 多, drawdown 분포 기반이어야. → **이 substrate = "측정 도구"**: forward cohort가
net expectancy 개선 입증해야만 live(원칙 G). 입증 못 하면 켜지 않음(SHADOW 측정은 켜되 live action은 보류).

**아키텍처 정합(architecture.md 대조 TRUE)**: long stop `raise_only`로 올리기만 → #1(SL 확대 금지)·#2(올릴 수만)·
#4-5(물타기/평단조작 무관) 전부 정합. 위치 = `stop_manager.py`(순수 stop geometry·float 반환·raise_only 계열).

**설계**:
- `arm_breakeven_stop(current_stop, entry_price, per_share_risk, mfe_r, arm_r, lock_r=0.0) -> float`
  — `mfe_r≥arm_r`면 candidate = `entry + lock_r·R`, `raise_only` 클램프; 아니면 current_stop(no-op).
  lock_r=0→breakeven, 0<lock_r≤arm_r→부분 이익 lock.
- **fail-loud edge(원칙 H·자기방어)**: mfe_r None→no-op · mfe_r bool/음수/non-finite→raise(MFE≥0 불변) ·
  arm_r≤0/non-finite→raise(arm_r=0=진입직후 항상 BE footgun) · lock_r<0 or >arm_r→raise(partial-loss/관측초과
  lock) · entry_price·per_share_risk도 **무조건 검증**(config·geometry는 data 유무와 무관·corrupt R로 인한
  `max(stop,NaN)==stop` silent no-op / +inf stop 차단). bool = `type(x) is bool` 명시 거부(int 서브클래스 footgun).

**wiring 제약(attended·order-path)**: ①`0≤lock_r≤arm_r<tp1_r` 강제(ManageParams __post_init__ 교차제약) ②순서:
protective > armed_stop 체크 > TP1 partial > raise면 TIGHTEN_SL(무브로커 in-place) ③**live rollout = 신규 포지션
한정**(기존 보유분 소급 arm은 첫 tick 대량 exit) ④inclusive high-water로 mfe_r 산출.

---

## C. 고수익 최종형 (forward 비교 후보 — 후속 슬라이스)

arm_breakeven_stop = **최소 누수차단 primitive**. high-return 최종형은 같은 trade_journal cohort에서 3정책 SHADOW
비교 후 채택: ①BE-lock(구현됨) ②MFE-giveback trail(arm 후 `entry+max(lock_r, mfe_r−giveback_r)·R`) ③ATR/Chandelier
(`high_water − k·ATR`·`TIER_ATR_MULT` mega3.0→micro1.7·1차는 `DEFAULT_ATR_MULT=3.0` 고정 측정). ②③은 후보로만.

## D. prior 검증도·조사 한계 (정직 표기)

- ollama 웹서치 불발(OLLAMA_API_KEY 부재) → 외부 라이브 검색 미수행·날조 금지. 방법론 = 코드베이스 선례
  (triple_barrier·trade_attribution) + 문헌 인용을 실코드 grep 대조한 분만 load-bearing.
- 원 조사의 Codex 자문 인용은 이력(⛔중단) — 채택된 결론은 자체 deep-review + grep 대조로 재확정된 것만 유지.
- 임계값(stall_bars·min_mfe_r·arm_r·lock_r)은 전부 미검증 prior → **live load-bearing 금지**, SHADOW forward로 보정(I5).
