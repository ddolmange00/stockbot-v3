# flow/09 time-stop governor — 자료조사 (MISSING 채움·자본효율 수익직결)

> 진단(flow/00 §79-80): **09 time-stop·MFE/MAE MISSING** — `ManageContext`=`last_price`/`data_ok`만
> (`position/models.py:127`). Position 모델에 시간 메타(opened_at/bars_held) 전무. 현 exit 체인=
> protective stop > TP1 > TP2 > trail (`position_manager.py`). 죽은 자본(오래 보유·MFE 미달=기회비용)을
> 회수하는 governor 부재.
> **수익 직결 논거**: 손실=protective stop, 수익=trail/TP가 처리. time-stop은 그 **중간(flat/stall)**을
> 담당 — TP1조차 못 간 채 자본만 점유하는 포지션을 청산해 더 나은 셋업에 재배치(opportunity cost).
> 목표=최고 수익률(안전 아님)에 정합: 자본 회전율↑ = 단위시간당 expectancy↑.

## 자료조사 경로 (정직 표기)
- **ollama 웹서치 불발**: `OLLAMA_API_KEY` 부재(키 없음) → 외부 라이브 검색 미수행. 날조 금지.
- **Codex GPT-5.5 xhigh 방법론 자문**(read-only, thread 019ee8cc): 설계 적대검토 + 인용. **맹신 금지**로
  핵심 코드 주장 5건 직접 grep 대조(아래 전건 TRUE 확인).
- **코드베이스 선례**: `common/quant/triple_barrier.py`(이미 존재) = López de Prado triple-barrier의
  **vertical barrier**(시간 만료) 직접 구현. time-stop = 이 vertical barrier를 라이브 포지션-관리로 가져온 것.

## 방법론 근거 (Codex 인용 + 코드 대조)
1. **Triple-barrier vertical barrier** (López de Prado, AFML): `common/quant/triple_barrier.py:28`
   `VERTICAL = "둘 다 안 닿고 시간 만료"`, `max_bars:int`(line 38, `isinstance(int) and >=1` 검증 line 48).
   → time-stop의 max_bars = 이 vertical barrier와 동형. **검증 idiom 재사용**(코드 정합).
2. **MFE/MAE by-bar (Build Alpha E-Ratio)**: bar별 MFE/MAE 기록 → 특정 bar 이후 E-Ratio 붕괴 시 더 보유
   이유 없음. V3 `compute_trade_efficiency`(trade_attribution.py)가 이미 MFE/MAE excursion in R 산출.
   mfe_r 정의 대조: `trade_attribution.py:50` `mfe_r = mfe/|entry-stop| (R, >= 0)`. **MFE >= 0 불변**(line 78)
   → mfe_r 음수=계약위반(fail-loud 근거).
3. **Tharp expectancy-per-unit-time / AmiBroker avg bars held**: backtest 핵심 통계로 expectancy + 평균
   보유봉수. time-stop은 보유봉수를 직접 줄이는 lever.
4. **Turtle/Donchian**: canonical은 elapsed-time stop이 아니라 **N-day price-channel exit**. → "사전정의
   systematic exit" 근거로만 인용, elapsed-time 직접근거로는 부적합(정직 표기).
5. **Chande efficiency**: `trade_attribution.py` Chande 공식 주석=book formula web-unverified →
   **live trigger 근거 금지, SHADOW diagnostic만**. 그래서 time-stop 결정로직에 efficiency 미포함
   (mfe_r + bars_held만으로 판정).

## Codex 적대검토 채택 결정 (각 사실검증 + V3 적합성 2단계)
| Codex 지적 | 검증 | 채택 |
|---|---|---|
| **soft stall은 INITIAL_RISK 전용** (TP1 도달=움직임 입증=trail 소유; max_bars를 RUNNER에 걸면 winner 끊음) | `position_manager.py` 우선순위 체인·`stop_manager.py` trail raise-only 대조 TRUE | **채택**: time-stop **전체를 INITIAL_RISK state-gate**. TP1_LOCKED/RUNNER는 절대 time-stop 안 함(trail/TP 소유). |
| **current_r는 결정 입력 제외** (current_r ≤ mfe_r 항상; mfe 높음+current 낮음=giveback=별도 exit) | mfe_r 정의상 current ≤ mfe TRUE | **채택**: current_r는 결정 분기 미사용, **저널 record에만**(추후 giveback vs stall 코호트 분석용). |
| **mfe_r는 현재틱 inclusive high-water** (stale high_water 보면 막 움직인 종목 오청산) | `position_manager.py:72` `new_high=max(high_water,price)` TRUE | **채택**: 배선 시 caller가 inclusive high-water로 mfe_r 산출(배선 계약 노트). 순수함수는 입력만 받음. |
| **reason 이름 분리** (`watch/invalidation.py:279` `time_stop_expired`=C1 후보만료 upstream) | invalidation.py:279 TRUE | **채택**: `time_stop_stall` / `time_stop_max_horizon`(라이브 포지션 전용, 충돌 회피). |
| **위치 = v3_trader/position/time_stop.py** (common은 상위 PositionState 정책 모름) | `architecture.md` 단방향 TRUE | **채택**: position_manager 옆 순수 decider. common/quant 금지. |
| **params 검증**: soft_bars≥max_bars 거부·min_mfe_r 음수/비유한 거부·bars_held bool/음수 fail-loud | triple_barrier 검증 idiom 대조 | **채택**: `__post_init__` fail-loud(triple_barrier 동형). |

## 설계 결론 (deep-review 후 Design 1 — 단일 조건부 vertical barrier)
- **순수 decider** `compute_time_stop(ctx, params) -> TimeStopDecision` — order_loop 무접촉(invalidation.py 선례).
- **INITIAL_RISK 전용**: state≠INITIAL_RISK → HOLD(not_applicable). 비-enum state(StrEnum 값-동등 footgun)=fail-loud.
- **단일 dead-money 트리거(조건부 vertical barrier)**: state=INITIAL_RISK ∧ bars≥stall_bars ∧ mfe_r<min_mfe_r
  → TIME_EXIT(time_stop_stall). **MFE 게이트가 모든 분기에서 winner 보호** — horizon에서도 mfe_r≥min_mfe_r이면
  HOLD(making_progress). mfe_r None=판정불가 HOLD(no_mfe_data, **calendar-only flush 없음**). bars<stall_bars=
  HOLD(too_early). honest-None(bars_held None→HOLD). bool/음수/non-int/non-finite=fail-loud.
- **min_mfe_r > 0 강제**: 0이면 mfe<0 불가라 stall 영구 unreachable=governor 무력화(deep-review Finding 1·3).
- **SHADOW-first / measure-then-act**(원칙 G): 결정은 trade_journal cohort에 counterfactual 기록 → forward
  데이터(time-stop된 자본 회수가 실제 net R 개선했나)로 임계값(stall_bars·min_mfe_r=env) 튜닝 후 라이브.
  ExitReason.TIME_STOP(예약·`trade_journal.py:67`)이 소비처.
- **배선 게이트(order-path·attended)**: ① Position.opened_at/asof→bars_held(완료봉) 메타 생산(09 metadata)
  ② position_manager.evaluate에 time-stop 분기(protective stop 다음·TP 전) ③ inclusive high-water(`new_high`)로
  mfe_r 산출. 전부 SHADOW 후·attended. 순수 decider만 봇 off 이번 슬라이스.

## deep-review(ultracode Workflow 23 agent) 적발 → Design 1 채택 (각 ground-truth 검증)
1. **winner-flush 모순(MINOR, 실재 latent)**: 초안의 MFE-독립 hard horizon(bars≥max_bars→exit)이
   "INITIAL_RISK=TP1 못 감=dead money by construction"을 근거로 했으나 **거짓**. position_manager.py:84-95
   (TP1 전이는 `price≥target ∧ scale_qty≥1`)·order_loop.py:954-961(WORKING-BUY EXIT GATE: BUY working 중
   포지션은 INITIAL_RISK인 채 성장)·:1026(high_water=monotonic 순수관측, state 무관)을 직접 대조 →
   **INITIAL_RISK가 high MFE 보유 가능 TRUE**. MFE-독립 flush = trail이 관리할 winner를 calendar로 절단.
   → **수정**: MFE 게이트를 horizon에도 적용. 그러면 mfe monotonic 때문에 hard horizon이 stall보다 먼저
   발화해 near-dead-code → **MFE-독립 hard horizon 제거, 단일 stall로 수렴**. winner 보호 완전 정합.
2. **min_mfe_r=0 footgun(MINOR+NIT)**: 검증이 0 허용 → stall 영구 unreachable. → **min_mfe_r>0 강제**.
3. **docstring 부정확(completeness critic)**: "mirrors triple_barrier.py:48" 거짓 — triple_barrier는 bool
   가드 없어 `max_bars=True` 통과, 내 코드가 **더 엄격**(SAFE 방향). → "extends triple_barrier idiom with
   bool guard"로 정정. (triple_barrier 자체 bool footgun은 별건·out-of-scope.)
- **out-of-scope 명시(giveback gap)**: high MFE→flat giveback(INITIAL_RISK·stop 멀리 아래)은 time-stop 소관
  아님(Codex 자문 #1 정합: current_r 낮음+mfe 높음=별도 exit). stop-management/giveback governor=후속 measure-first.
- **검수 backend**: Codex gpt-5.5 xhigh(모델-독립) MAJOR 1[StrEnum state footgun]→수정 + deep-review(context-독립
  23 agent) 3 confirmed→Design 1 수렴. 둘 다(internal_review §3 order-path). 맹신 금지 ground-truth 전건 대조.
