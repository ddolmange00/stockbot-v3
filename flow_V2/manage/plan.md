# manage 계층 — 포지션 관리 업그레이드 설계 (다요인 exit-forecast + 2차진입)

> **이 파일 = 관리층 "다음 판(upgrade)"의 설계 SSOT(본문).** 현재 시스템(코드 미러·엔진 사전) = [README.md](README.md).
> 이 plan 은 **뭘·왜·어떻게 바꾸나**(설계 계약)를 담고, 구현 완료 시 그 내용이 README 로 흡수되고 이 plan 의
> 해당 항목이 `[x]` 로 닫힌다. 상위 인덱스 = [../README.md](../README.md).
> **작업 순서·게이트 SSOT(2026-07-14)** = [../PLAN.md](../PLAN.md) Phase P — 시나리오 뼈대(Phase S)·진입전 판정(E)·측정(M) **이후** I6/M3–M4.
> 흐름·시나리오 완전성 = [../FLOW_MAP.md](../FLOW_MAP.md). 열린 항목 포인터 = [../BACKLOG.md](../BACKLOG.md).
>
> **작성 근거 (2026-07-13, attended·opus)**: 국장 shadow 청산 **7건 실측**(2승 5손) + **4트랙 자료조사**
> (외부 Wyckoff/거래량 · 외부 다요인 청산 프레임워크 · 내부 관리-시점 신호 가용성 전수 · 내부 코드지형).
> owner 지시 = "포지션 관리 형편없으니 전면 업그레이드 설계 — 자료조사 + 이미 구현된 알고리즘 싹 조사 후 종합.
> **거래량은 예시 하나일 뿐, 공시·뉴스·시장상황 등 여러 지표를 제대로·자세하게 결합하라.**"
>
> **red line(교체 대상 아님·제약)**: raise-only 불변식 · 1R 리스크 예산 고정 · anti-martingale · kill_switch ·
> prod∧ENABLE_TRADING 발주 게이트 · 순수 decider(shadow-우선).

---

## 0. 문제 진단 — 7건 shadow 실측 + 관리 결정면이 너무 얇다

`data/ledger/counterfactual` 청산 7건(국장·shadow). **2승 5손, 5손 전부 `TIME_STOP`**(소액 손절):

| sym | 결과 | 진입 스탑폭 | MFE(일봉) | 거래량 시그니처 | 성격 |
|---|---|---|---|---|---|
| 111710 | +0.35R | — | 1.29~1.84R | 진입 16.4x→4.3x (고) | 승 |
| 013580 | +1.31R | — | 2.07R | 3.6→34.8x (폭발) | 승 |
| 007610 | −0.23R | −43.6% | 0.36~0.45R | 하락 0.4~0.5x·회복 4.17x | 저거래 흔들기 |
| 006340 | −0.56R | −28.1% | 0.39R | 0.39~0.43x | 저거래 누수 |
| 045100 | −0.21R | −21.8% | 0.07R | 저~중·07-13 2.33x 회복 | 표류→회복 |
| 035890 | −0.67R | −22.3% | 0.04R | 0.51→0.21x 고갈 | dead money |
| 119850 | −0.27R | −23.1% | 0.10~0.41R | 진입 2.93x→감소 | 애매 |

**결함 3개(실측):** ①진입 스탑 −22~−43% 과대(스탑에 안 닿고 흘러 time_stop) ②저거래 흔들기 후 회복에서 2차진입 미발화 ③파라미터 미검증 prior.

**그러나 더 근본 = 관리 결정면(decision surface)이 얇다.** 내부 전수 조사 결과, 매 tick 관리 decider 에 닿는 것은
**price/호가/vwap/day_high/low/volume(PriceSnapshot) + rvol + DART assessment + 시간(bars_held) + 진입-동결 필드뿐**
(researcher 실측·재대조). **모멘텀(RSI)·시장 레짐·live 구조/저항·수급은 전부 스캐너-측만 계산되고 manage 에 안 흐른다.**
즉 지금 관리는 "가격이 스탑 닿았나 + rvol 낮나 + 악재공시 떴나" 3개로만 청산을 판단한다 → **단일-축 knife-edge**.
owner 지적("여러 지표 결합")의 핵심이 이것: **거래량 하나가 아니라, 얇은 결정면을 소수의 무상관 축으로 넓혀야** 한다.

---

## 1. 설계 원리 — 다요인 **exit-forecast**(연속) + hard override (자료조사 종합)

외부 4트랙이 **세 진영(systematic Carver · technical confluence · 과적합 방어)에서 독립적으로 같은 결론**에 수렴:

**A. 청산/홀드/추가 = 이산 트리거가 아니라 연속 exit-forecast.**
각 축을 연속 강도(−N~+N)로 변환 → **hand-crafted 가중합** → 행동 매핑. forecast 감쇠=부분청산, 0↓=청산,
상승=계획 추가(2차진입). **롱온리는 음수 floor=0**(Carver 명시 지원·STOCKBOT 정확 일치). 단일 신호가 약해지면
forecast 가 매끄럽게 내려가 knife-edge 제거. [CONFIRMED: Carver systematic · getpinescript confluence]

**B. 과적합 방어가 중심 규율 — 신호 늘리기는 청산에서 역방향 압력.**
- **소수의 *무상관* 축만**(4개 권장) — 상관>0.9 신호 배제(RSI+Stoch=한 신호). "9개 다 쌓기"는 가짜 confluence.
- **hand-crafted 가중**(상관 그룹핑) > 데이터 최적화 가중(in-sample 과최적). prior-first → shadow 조정.
- 세 진영 삼중 교차 = 최상 신뢰도. [CONFIRMED: Carver · confluence · overfitting 3진영]

**C. 요인은 전부 들어가되 *제 역할·제 비용*으로 배치**(단일 게이트도, 9개 무더기도 아님):

| 배치 | 요인 | 왜 |
|---|---|---|
| **Hard override**(forecast 우회·즉시청산) | 악재공시(DART)·kill_switch·데이터손상·하드스탑·단타 EOD | 객관적·비가역 — 소프트화 금지(§7 red line) |
| **exit-forecast 가산 축(≤4 무상관)** | ①구조 ②모멘텀 ③거래량 ④(레짐=승수) | 알파 신호 = 소프트 연속 가중 |
| **thesis-invalidation**(forecast hard 성분) | 진입 근거 요인별 붕괴 · time-invalidation | "왜 샀나"가 깨지면 forecast 급감 [CONFIRMED] |
| **레짐 승수**(가산 아닌 곱) | 시장/섹터 상태 | 약세=exit 민감도↑·percentile(이산 "약세장 전량청산" 금지) [CONFIRMED] |
| **이벤트 오버레이** | 실적=사전 캘린더 축소·뉴스=advisor 소프트 | "structure over headlines"·실시간 override 지양 [CONFIRMED] |

---

## 2. 관리 시점 신호 가용성 (싹 조사 — 싸게 붙일 것 vs 비싼 것)

내부 전수 조사(9요인族 × DONE/PARTIAL/MISSING·file:line·researcher 실측·재대조):

| # | 요인 | 상태 | manage 배선 방법 · 비용 |
|---|---|---|---|
| 공시(DART) | **DONE** | `news_invalidation`·5분 게이트([observe_loop.py:1101](../../trade/infra/runtime/observe_loop.py)). 악재→exit만(호재 add 미사용) |
| 시간 | **DONE** | `compute_time_stop`·bars_held 배선 |
| 거래량(RVOL) | **DONE** | `get_rvol` day-cache([observe_loop.py:1109](../../trade/infra/runtime/observe_loop.py)) |
| **구조** | PARTIAL | 진입-동결 structure_lo만. **snapshot `vwap/day_high/day_low` 미소비**(무료 입력)·live 저항/higher-low·종가vs wick 부재 |
| **모멘텀(RSI)** | PARTIAL | `wilder_rsi` 순수함수 **존재·런타임 호출 0**(직접 검증·[daily_indicators.py:99](../../trade/shared/indicators/daily_indicators.py)). KisIndicatorFeed 캐시 bars 에 **piggyback = 추가 콜 ~0** |
| **레짐** | PARTIAL | `kospi_regime_feed` 이미 매 pass live 계산([observe_loop.py:846](../../trade/infra/runtime/observe_loop.py))·**entry 전용·manage 미라우팅**(전달만=저비용). ⚠️현재 봇 **inert**(49 bars<264 필요·러너 로그 실측) |
| 거래량族(OBV·매물대·dryup) | PARTIAL | scan-측만. dryup 은 캐시 bars 파생 가능(저비용)·매물대는 비쌈 |
| **수급**(외인/기관·공매도) | PARTIAL | scan-측·**일단위 granularity=per-tick 부적합** → 저빈도 게이트 or 진입-동결 |
| 뉴스 velocity | PARTIAL | scan-측·명시 defer([news_invalidation.py:13](../../trade/manage/news_invalidation.py)) |
| thesis rich snapshot | PARTIAL | provenance 동결(strategy_id·scenario_*·playbook)은 있으나 scan-time family/tag 미보존(feature_snapshot=측정측·decider 접근 불가) |

**결론(v1 축 선정 = 저비용·무상관 4축):**
- **v1 = ①구조(snapshot vwap/day_high/low + structure_lo) ②모멘텀(RSI piggyback) ③거래량(RVOL+dryup) ④레짐(kospi_regime 라우팅·승수)** — 전부 추가 fetch 0~1.
- **v2 이후(저빈도 게이트로)**: 수급·뉴스velocity·매물대·섹터RS(장중 producer 신설 필요)·rich thesis snapshot. **과적합 규율상 v1 에 몰아넣지 않는다.**
- ⚠️`FamilyScoreAggregator` 는 scan 객체 입력이라 **manage confluence 재사용 불가** — 결합기는 manage 전용 신설.

---

## 3. 결정적 코드 결함 (2차진입이 왜 안 됐나)

1. **`VOLUME_GONE reap`(`decide_volume_gone`·rvol<floor 1.0 시 resting leg 취소·[shadow_lifecycle.py:470](../../trade/infra/runtime/shadow_lifecycle.py))이 저거래를 흔들기/dead-money 구분 없이 reap** — 035890(dead)엔 옳으나 007610(흔들기→4.17x 회복)엔 틀림. **exit-forecast 화하면 자동 해소**: 저거래라도 구조·레짐·모멘텀이 살아있으면 forecast 가 안 무너져 leg 유지.
2. **2차 트리거 가격-only**([shadow_lifecycle.py:1783](../../trade/infra/runtime/shadow_lifecycle.py)) — 하락 성격 무판별 발화. → 트리거에 **exit-forecast 게이트**(bearish 아닐 때만 add).
3. **즉시진입 계열(gap/momentum) 사다리 부재** — leg2 자체 없음 → 조건부 사다리 부여.
4. **진입 스탑 max-거리 캡 부재**([trade_plan.py:190](../../trade/strategy/trade_plan.py) min-캡만) → −43% 스탑의 루트.

---

## 4. exit-forecast 설계 (원칙 H·4축 연속·hand-crafted 가중)

**forecast(pos, tick) = clip( Σ wᵢ·axisᵢ , −20, +20 ) × regime_mult**, 롱온리 행동 매핑은 음수 floor.

| 축 | 입력(저비용) | 강세(+)=thesis 살아있음 | 약세(−)=thesis 죽음 |
|---|---|---|---|
| **①구조** | 종가 vs structure_lo·day_high/low·vwap | 지지 위 종가·higher-low·vwap 위 | full-body 지지 이탈·lower-low |
| **②모멘텀** | RSI(piggyback)·가격 vs 이평 | RSI 회복·이평 위 | RSI 붕괴·이평 이탈 |
| **③거래량** | RVOL·dryup·이탈 vs 회복 거래량 | 고거래 회복봉·건강한 저거래 눌림 | 고거래 종가이탈·거래량 고갈 |
| **④레짐(승수)** | kospi/kosdaq regime·(섹터RS v2) | 강세장 → exit 민감도↓(여유) | 약세장 → exit 민감도↑(타이트) |

**행동 = 게이트가 아니라 판단(weighed evidence·owner 2026-07-13 "진짜 동적 관리").** 축들을 *저울질한 강도*로
홀드·불타기를 판단한다 — "몇 개 조건 충족(AND)"이 아니라 "증거 종합이 얼마나 강한가":
- **청산 판단** — forecast **≤ exit_thr**: 약세 증거 종합이 청산 문턱 도달(축 하나가 아니라 합).
- **홀딩해도 되겠다** — **exit_thr < f < add_thr**: 한 축(예 거래량)이 약해도 다른 축(구조·레짐)이 받치면 홀드.
  단일 조건 붕괴로 청산 안 함 = 흔들기 생존. (감정청산 금지·저거래 흔들기 특수해가 여기서 자연 발생)
- **불타도 되겠다** — **f ≥ add_thr ∧ 계획 leg 대기**: 구조·모멘텀·거래량·레짐이 *종합적으로* 강함(=불탈 자격).
  '조건 6개 전부 참'이 아니라 '저울질한 forecast 강도'가 add 문턱을 넘는가.

**판단(불탈까) vs 안전 clamp(얼마나) 분리 — clamp 만 하드·비협상:** add 로 *판단*돼도 **크기**는
anti-martingale(≤0.5× 직전 leg)·합산 stop ≤1R 로 clamp([stop_manager.py:126](../../trade/manage/stop_manager.py)).
충족 불가면 축소하거나 미add. 이건 **알파 판단이 아니라 리스크 예산 red-line**이라 유일하게 하드 — 나머지(거래량·
구조·모멘텀·레짐·thesis)는 전부 forecast 로 *저울질*되지 AND 게이트 아님. free-roll(1차익≥2차리스크)도 add 를
막는 veto 가 아니라 forecast 를 높이는 강세 증거의 하나.

**hard override(forecast 우회·즉시청산·§7 red line):** 악재공시·kill·stale·하드스탑·단타 EOD. 이것만 판단 우회.
**thesis-invalidation(forecast 급감 채널):** 구조 확정이탈(anticipatory·close-confirm 재사용)·time-invalidation(time_stop) → forecast 를 exit_thr 아래로 끌어내리는 강한 약세 증거(자동 청산 아니라 판단에 무겁게 반영).

> **거래량-흔들기 로직은 이 프레임의 특수해**: "저거래 wick 이탈+종가복귀"는 ③거래량 약세 약함 + ①구조 강세
> 유지 → forecast 안 무너짐 → HOLD. "고거래 회복봉"은 ③+① 동반 상승 → forecast≥add_thr → ADD. 단일 규칙이
> 아니라 축 합의 자연스러운 결과. dead money(035890)는 ③거래량 고갈 + ②모멘텀 붕괴 + MFE<min → forecast 급락 → exit.

**임계·가중은 전부 prior(hand-crafted)·shadow-tune** (매직넘버 금지·§6 과적합 규율).

---

## 5. 자료조사 근거 (CONFIRMED 우선 — 매직넘버는 shadow-tune 표기)

| 규칙 | prior | 검증 |
|---|---|---|
| 연속 forecast 가중합·롱온리 floor·부분청산 매핑 | 구조 | CONFIRMED (Carver) |
| 소수 무상관 축·상관>0.9 배제·hand-crafted 가중 | ≤4축 | CONFIRMED (Carver·confluence·overfit 3진영) |
| thesis-invalidation(요인별 붕괴·time-invalidation) = 별도 청산채널 | 구조 | CONFIRMED (ChartMini·TradeProb·SMB) |
| 레짐 = exit 민감도 승수·percentile(이산 전량청산 금지) | 승수 | CONFIRMED (VolatilityBox·LuxAlgo)·⚠️과조절 반대관점 1 |
| 이벤트 = 사전 캘린더 축소(실적 2~3일전)+구조붕괴 조기청산·뉴스 override 지양 | 구조 | CONFIRMED (StockForecast·SharePlanner·Schwab) |
| 진짜붕괴=종가이탈+vol>1.5~2.0x / 흔들기=wick+종가복귀+vol<1.0x (Bulkowski 65/39%) | 임계 | CONFIRMED (Bookmap·LuxAlgo·Bulkowski) |
| 동적스탑=확정 higher-low 아래로만·raise-only·Chandelier 완충 | 5봉/3ATR | CONFIRMED (Darvas·StockCharts) |
| 거래량 고갈→청산 정량임계 | 없음 | ⚠️**문헌 표준 부재**=shadow 발견 |

---

## 6. 검증 계획 + 과적합 규율 (§7-8⑤ 오프라인 선행 → shadow)

**정책급·order-path 인접이므로 교체 전 오프라인 검증 필수. 바로 코딩 금지.**
1. **[오프라인] replay sim 확장** — `PositionManager.manage` 재시뮬(일봉·pykrx)에 exit-forecast(4축)를 모델링해 7건 재현: 5손 개선·2승 불변·045100 흔들기 add 생존 확인. axis 별 기여 분해.
2. **[검수] 적대 2렌즈** — quant-reviewer(측정 정직성·상관 축 검증) + safety-auditor(order-path 인접). 점화 직전 Grok 교차.
3. **[shadow] forward 측정** — 배선 후 shadow 코호트로 가중·임계 조정(prior-first·auto-tune 금지·원칙 G). 축 = giveback_r(①leg1-R 수정 완료)·2차 구제율 vs winner-cap율.
4. **[게이트] 실자본** = owner 승인.

**과적합 방어(v3-quant-design ⑤·최우선·이번 세션 실수에서 배움):**
- **축 개수 상한 4·상관>0.9 배제**(RSI+Stoch 중복 금지). 신호 늘리기 = 청산에서 역방향 압력.
- 임계·가중 = **문헌 prior/hand-crafted → shadow-tune**, 7건 curve-fit 금지.
- 거래량 고갈(dryup) 임계는 문헌 부재 = shadow 없이 load-bearing 금지.
- ⚠️ **이 설계 자체가 과적합 위험**: "예시 하나(거래량)에 꽂혀 단일축 설계"한 것이 이번 세션 실수 → 다요인화가 교정. 반대로 다요인이 "축 무한 추가"로 흐르지 않게 4축 상한이 가드.

---

## 7. 슬라이스 분해 (구현 순서 — 각 단위 오프라인 검증 후)

| # | 슬라이스 | 재사용/신규 | 상태 |
|---|---|---|---|
| M-U0 | ~~`scenario_stop` max-거리 캡~~ **재귀속(제외)** — −43%는 tier-ATR 폴백 산물이고 `risk_engine._chk_stop_width`(3%/8%)가 이미 REJECT(shadow P0-4 미러). manage clamp 중복=REJECT 게이트 충돌 → 진짜 해결은 strategy 층 진입TF 스탑(`../strategy/plan_stop_placement.md`) | — | [—] |
| M-U-ctx | **ManageContext 4축 확장**(rvol/rsi/vwap/day_high/day_low/regime_state·default None=byte-inert) — 순수 decider 경계 보존(caller-computed) | models.py | [x] |
| M-U1 | 구조 축 — snapshot vwap/day_high/low 소비 + 종가vs structure_lo | exit_forecast `_structure_axis`·caller 배선 | [x] |
| M-U2 | 모멘텀 축 — RSI(exit_forecast `_momentum_axis`)·`_Baseline` piggyback + caller | wilder_rsi 재사용 | [x] |
| M-U3 | 거래량 축 — RVOL dryup(soft)/surge(exit_forecast `_volume_axis`)·caller 배선 | 캐시 bars 파생 | [x] |
| M-U4 | 레짐 축 — **가산 bias**·None→0 graceful degrade·caller threading(KOSPI·board v2) | exit_forecast `_regime_bias` | [x] |
| M-U5 | **exit-forecast 결합기** 순수모듈+17테스트+**decider wire-in**(default OFF·replay 검증·precedence 6테스트) | `trade/manage/exit_forecast.py` | [x]† |
| **M-4-CG** | **불타기 conviction 게이트 배선(2026-07-14·prior-first #11)** — exit_forecast ADD lean 을 불타기 4번째 게이트로(신고가·MFE 후). EXIT lean 미사용(2571 prior). env PYRAMID_CONVICTION_GATED(기본 ON)·PYRAMID_CONVICTION_ADD_THR(shadow-tune). demote-only 불변식(arm_r>=time_stop_min_mfe) assertion. safety No-S0/S1. | `position_manager._maybe_pyramid`·`3ce3ca9`·`12cd79c` | **[x]** |
| M-U6 | thesis-invalidation 채널(anticipatory·close-confirm·time → forecast 급감) | `exit_forecast._thesis_invalidation_bias` · ManageContext | **[x]** 2026-07-15 |
| M-U7 | 2차진입 = forecast 게이트 + VOLUME_GONE reap 을 forecast-기반으로 | `ladder_forecast_gate.py`·shadow/live 배선 | **[x]** 2026-07-15 |
| M-U8 | structure_lo 보유 중 raise-only | `structure_lo_raise_candidate`·manage 3.2 | **[x]** P-DYN-1 |
| M-U9 | arm_r prior 0.75→0.35 | ManageParams default | **[x]** P-DYN-1 |
| **P-DYN-1** | **승자측 conviction 변조** trail/arm/giveback/time-stop + structure_lo raise · 소프트청산 금지 | `conviction_modulate.py` | **[x]** 2026-07-15 |
| — | (v2 deferred) 수급·뉴스velocity·매물대·섹터RS·rich thesis = 저빈도 게이트 | 후속 | [ ] |

> M-U9(arm_r=0.35)는 이 세션 replay sim 으로 이미 확정(5손 중 구제가능 2건 breakeven·2승 불변) — env 플립만.

---

## 8. 안전 불변식 (교체 대상 아님 = 제약)

- **raise-only**([stop_manager.py:21](../../trade/manage/stop_manager.py)) — structure_lo raise·트레일·breakeven 전부 통과.
- **1R 리스크 예산 고정** — 2차/3차 add 합산 stop ≤ 최초 1R([stop_manager.py:126](../../trade/manage/stop_manager.py)).
- **anti-martingale** — add ≤ 0.5× 직전 leg.
- **손실 red 충동 add 금지** — 계획 사다리·free-roll·exit-forecast 게이트만.
- **kill_switch · 발주 3중 게이트 · 순수 decider(shadow-우선)** — 무접촉.

## 10. lead 재판단 + 구현 로그 (2026-07-13 세션2 — owner "괜찮아 보여도 다시 판단·갈아엎어")

researcher 로 plan 의 load-bearing 주장 6개를 file:line 재검증 → **설계 방향 SOUND 확정**(ManageContext
가 문자 그대로 last_price/data_ok/bars_held 3필드뿐 = 결정면 얇음 실증). **plan 교정 3건:**
1. **순수 decider 경계 잠금** — 4축은 `ManageContext` caller-computed 필드로(feed/IO 무접촉 red-line). 두
   caller 가 이미 3.5/4축 손에 쥠(구조 snapshot·structure_lo·RVOL[순서만 앞당김]). RSI=`_Baseline` closes-
   retain(신규 API 0)·레짐=param threading.
2. **M-U0 제외·재귀속**(위 §7 표) — −43%는 `_chk_stop_width` 가 이미 REJECT. manage clamp 중복 금지.
3. **레짐 = 곱→가산 bias**(exit_forecast docstring) — 부호 forecast 에 곱은 비대칭 오류. + **min_axes≥2**
   게이트로 단일-축 knife-edge 구조 차단(owner 문제의식 원천 해결).

**구현(byte-inert·검증 10372 passed·ruff clean):** `trade/manage/exit_forecast.py`(순수 4축 결합기·
17 단위테스트 — 흔들기 생존/dead-money/healthy-add/레짐 비대칭/None degrade/min_axes/부재축 중립) +
ManageContext 6축 필드. **표식**: `[x]`=완료 · `[x]*`=축 로직은 결합기에 구현·caller 입력배선 대기 ·
`[~]`=부분. **미배선 = decider wire-in(soft-exit + pyramid add-gate) + caller 축 populate + replay sim
7건 재현이 다음 단위**(order_loop 인접 → safety-auditor 동반·§6 오프라인 선행).

### 세션3 (2026-07-13) — 배선 + replay 검증 + decider wire-in (owner "caller 배선+replay+wire-in" 선택)

**caller 배선 완료(byte-inert·10372 passed)**: shadow(consider_manage_key + observe_loop _manage_then_
anticipatory rvol 앞당김·rsi·regime threading) · live(order_loop _manage_position) 양 경로 4축 populate ·
RSI `_Baseline` piggyback(추가 fetch 0) · IndicatorFeed Protocol + 8 stub get_rsi 일괄(§3-K).

**replay sim(오프라인·pykrx 일봉·§6 게이트 PASS)**: 7건 forecast 궤적 — ✅승자(111710/013580) never
EXIT·초반 ADD·보존 ✅dead-money(035890/006340) **day+2(07-08) EXIT = 07-13 time_stop 보다 5일 조기 청산
손실 축소** ✅007610/045100 day+2~4 EXIT≈breakeven(표류 −0.2R 보다 나음) ⚠️119850 미구제(강세신호 실재·
악화 안 함). ADD-lean 일부 진입일 관측되나 하드 피라미드 게이트(MFE≥1R)가 non-mover 실발화 차단.
**정직 한계**: 일봉 fidelity(vwap≈typical price·last=종가)·structure_lo≈initial_stop 프록시·7표본 —
fitting 아닌 sanity check. sim=scratchpad(비영속·1회 검증).

**decider wire-in 완료(default OFF·10378 passed·ruff clean)**: position_manager `_maybe_pyramid` 直前
소프트 청산 브랜치(`p.exit_forecast_enabled ∧ lean==EXIT → FULL_EXIT reason="forecast_exit"`) — 피라미드
先(청산 시 add 금지)·time-stop 先. **기본 OFF=byte-inert**(order-path 정책급 → safety-auditor + owner
shadow 플립 게이트). precedence 테스트 6종(하드 stop/TP1 선점·min_axes 무해·time-stop 선점).

**safety-auditor 적대검수(order-path 인접) — verdict `apply now`·`self-reviewed, no cross-model`**:
S0/S1/S2=0·결정론버그 0. 안전 불변식(raise-only·1R·anti-martingale·kill_switch·3중게이트) 무접촉 실증·
precedence 정확·default OFF byte-inert·순수 decider·look-ahead 0 전부 PASS. **S3 3건 즉시 수정**:
①**F1**(핵심) live `_manage_position` 이 forecast OFF 여도 feed 3콜 무조건 호출 → 보호 stop 前 KIS
fetch(boot-rehydrate 심볼 ~1.5s·timeout 46s) → `PositionManager.exit_forecast_enabled_for` 게이트 뒤로
이동(OFF=feed 접근 0·pre-change byte-inert). shadow 는 counterfactual+rvol anticipatory 공용이라 미게이트
(§3-J 주석). ②**F2** ManageContext.regime_state 주석 "승수"→가산 bias 정렬. ③**F3** ForecastLean.ADD
미소비=정보성 명시(피라미드 게이트=Phase C). 수정 후 **10378 passed·ruff clean**·gate SSOT 테스트 추가.

**잔여(비차단·owner 게이트) = owner ENABLE 플립 → shadow forward 가중/임계 tune(prior-first·아래 스윕) →
라이브 점화 직전 Grok 모델-독립 교차 → 실자본 owner.** 크립토 검증(2026-07-13 owner): 다인자 conviction
이 naive/단일인자 압도(mean −0.293→−0.049R)·**conv_cut 임계 스윕서 날카로운 개선점**(−0.20~−0.10) — 이
KR forecast 와 동형 패턴. KR 은 7표본(과적합)이라 스윕은 shadow 표본 축적 후(ExitForecastParams 전 노브가
스윕 대상: exit_thr·가중·dryup 등). **다음 단위 = Phase C(2차진입 forecast 게이트·VOLUME_GONE reap forecast화).**

## 9. 잔여·미해결

- README §3-1(파라미터 미검증)·§3-5(트레일 tier) = 이 업그레이드 shadow 조정으로 부분 해소.
- **레짐 feed inert(49 bars<264)** = M-U4 선결(바 축적 or fetch 확장).
- 분봉 부재 → wick/close·intraday 흔들기는 종가확정 기준(안전)으로 시작·분봉(P-U3-4/U4b) 후 정밀화.
- dryup 정량임계·단일출처 prior(Test 40~50%·복귀 3~5봉·5봉 swing) = 실데이터 재보정.
- v2 요인(수급·뉴스·매물대·섹터RS)의 저빈도 게이트 설계 = 후속 슬라이스.

---

## 11. 통합 재설계 — 관리 21결정 = 하나의 conviction-exposure 규칙 (2026-07-13 세션4·07-14 세션5 확장)

> **완성 기준(SSOT·owner 2026-07-14) = 코인봇 `CRYPTO_PROJECT/flow_V2/06_manage/POSITION_MGMT_REDESIGN.md §8` "관리 21결정 전수 동적화"**.
> owner 확인: "5개(불타기·조기익절·조기손절·2차진입·손절끌어올리기)는 §3-K 예시일 뿐, 큰 틀은 코인봇처럼 **21가지 관리 상황**이다"
> → 문제 클래스 = **관리 21결정 통합 동적 관리**(5레버는 그 부분집합). 국장 = 현물·롱온리라 #15(청산가)·#18(펀딩비)=N/A → **~19결정 관련**.
> **국장 1차 커버리지 매핑(file:line 검증은 audit 산출물)**: 대부분 "배선 O·정적(고정임계·conviction 미소비)" — ❌#3/4/9/14/16/17·
> #6/8/13/21 · ⚠️#2/5/12/19/20 · ✅#7/11(배선) · 🔒#1/10. 발견=#11 conviction게이트無·#12 실발화 미추적(leg 메타 부재).
> **방법론 = 코인봇과 동일**(owner 검증): slice별 replay +EV 오프라인 검증(코인봇 slice1 결정3·4·9·17 = +0.0864R) → 2-lens 검수 → 배선.
> **국장은 이 검증을 S0 manage-resim 하네스(§11-5·§11-6·이번 세션 코어 완성)로 수행** — 코인봇 replay 하네스와 동형.
>
> owner 지시: "불타기만이 아니라 **불타기·조기익절·조기손절·2차진입·손절끌어올리기 전부 다 완벽하게
> 동적으로 작동해야 완벽해진다.**" → 예시(불타기)가 대표하는 문제 클래스 = **5레버 통합 동적 관리**(§3-K → 21결정으로 확장).
> 이중트랙 자료조사(내부 5레버 배선 + 외부 4트랙 이론) 완료. **red line(§8) 불변** — 아래는 그 위 알파 재설계.

### 11-1. 이론 종합 — 5레버는 하나의 규칙 (CONFIRMED · 2개 독립 정식화 수렴)
외부 이론이 5레버를 "5개 기법"이 아니라 **하나의 anti-martingale 규칙의 이산 UI**로 명시:
- **Van Tharp R-multiple**: 모든 행위(진입·2차진입·불타기 add·부분익절·트레일·조기컷)를 R 단위로 표현·제한.
  add/trim 은 총 오픈리스크를 ≈1R 예산에 유지하는 한에서만 합법. 연결조직 = anti-martingale(강세→사이즈↑·약세→↓/OUT).
- **Carver `position = forecast strength × risk target`**: 노출이 conviction 의 연속함수. 불타기=forecast↑→확대·
  trim=forecast↓→축소·트레일/조기컷=forecast 0교차/리스크위반→0·2차진입=확인되며 타겟까지 구축.
- **합의 2 불변식**: ①리스크 유계(모든 상태 ≈1R·"스탑 넓어지면 사이즈↓") ②노출이 conviction/추세강도에 단조증가.
  **→ 구현 함의: 5레버 = `target_exposure = f(conviction, 추세강도) @ 일정 1R` 단일 곡선의 다른 지점.**
  현 exit_forecast 4축(구조·모멘텀·거래량·레짐)이 곧 conviction 축 = 이미 깔린 substrate.

### 11-2. 승자/패자 비대칭 (CONFIRMED ≥3출처 · 우리 대량표본과 정합)
- **let winners run = 분포형태(양의 스큐) edge** — 오른쪽 꼬리를 자르는 모든 행위(조기청산·승자컷)가 EV 항 공격.
  우리 실측(조기청산 −0.062R)의 교과서적 실증. 모멘텀 *fade* 신호 청산은 평균회귀 노이즈로 나가 counter-edge 까지 지불.
- **조기익절이 도움되는 경우 = 평균회귀 셋업(음의 스큐)뿐** → 전략타입이 스위치(추세=태우기·MR=즉시익절).
- ⚠️**load-bearing nuance**: 횡단면 주식 모멘텀은 **book 레벨 음의 스큐**(momentum crashes) → per-trade 는 태우되
  좌측꼬리는 **레짐/사이징으로 book 레벨** 관리(개별승자 조기청산 아님). 롱온리 봇 = 둘 다 적용.

### 11-3. 발견 2건 (하네스 실측 필요 — 선입견 배선 금지)
1. **현 고정-R 부분익절(TP1 40%@1R·TP2 50%@2R·giveback)이 net-R 역edge 의심.** 양의 스큐 시스템에서 "임의
   고정-R 부분익절 = 수학이 단죄하는 바로 그것"(runner 축소, CONFIRMED ≥3). 정당한 부분익절 = **진짜 구조/변동성
   신호에서만 + 항상 트레일 runner 유지**(Minervini 2~3R/blow-off, 잔량 트레일). → TP사다리 존폐를 **하네스가 판정**.
2. **직전 세션 승률 41.9→51% 는 표본특이 가능성.** 문헌은 불타기 net-R↑·**승률 모호/흔히↓** 기대 → shadow 검증.
   net-R↑ 는 give-back(에쿼티 변동성)↑ 과 교환.

### 11-4. 레버별 재타깃 (conviction 곡선 위 매핑)
| 레버 | 현 상태(§2·researcher 실측) | 동적 재타깃 |
|---|---|---|
| **불타기** | 신고가+MFE≥arm_r 만·conviction 미소비 | forecast.ADD ∧ sector_rs 강세일 때만 add(약한 신고가 필터·"강섹터×승자") |
| **조기손절** | exit_forecast EXIT wire-in 되돌림(−0.062R)·엔진 보존 | forecast.EXIT 를 **dead-money/패자에만**(승자 컷 금지 — 비대칭) |
| **2차진입** | tranche 가격-only 트리거·`decide_volume_gone` reap | undercut+reclaim+거래량확인 게이트(순수 드로다운 add=martingale 금지) |
| **손절끌어올리기** | 고정-R + Chandelier·확정 higher-low 미배선 | 어린추세=Chandelier 3×ATR 여유·구조=확정 higher-low·climax=조이기 |
| **조기익절** | 고정-R TP사다리(발견 1) | 진짜 구조/변동성 신호에서만·항상 트레일 runner(임의 고정-R 축소) |

- **sector_rs = 독립 alpha 아닌 conviction 배수**(O'Neil "선도그룹 선도주")·skip-a-period·last-close 위생 필수(하드).
- **다요인 결합**: ≤4 직교축·hand-crafted 등가중(fit 금지·DeMiguel 1/N)·상관>0.9~0.95 축 드롭·forecast clamp·AND게이트 아님.

### 11-5. ★결정적 하네스 갭 + 검증-우선 슬라이스 (researcher 실측)
**직전 2571-trade 측정은 ad-hoc·미커밋 — 재현 하네스가 커밋 코드에 없다.** 커밋된 `quant/backtest.py` 는
`TripleBarrier`/`Chandelier` **exit-only**(단일 BarrierOutcome)라 멀티leg(불타기·부분익절·트레일)를 재시뮬 못 함.
→ **선입견 아닌 데이터로 스코프 판정하려면 하네스부터.** (안 지으면 또 7건 curve-fit = 이 세션이 경고한 실수.)

| # | 슬라이스 | 정책급 | 상태 |
|---|---|---|---|
| **S0** | **manage-resim 하네스** — `PositionManager.manage` 를 forward bars(pykrx 일봉·replay 후보)로 구동·멀티leg net-R 누적. **재사용**=실 manage decider+Position 기하(`pyramid_new_stop`)+D2 비용(SSOT 이원화 금지)·**신규**=bar 구동 루프+leg 회계만(전체 ShadowBook 재구동 X). TDD·§G 측정substrate 정확성 필수 | ❌ 오프라인 툴 | [ ] |
| S1 | baseline 대량표본 측정(현 5브랜치)+레버별 기여 분해(pyramid/trail/TP/giveback on-off) | ❌ 측정 | [ ] |
| S2 | 통합 conviction-exposure 변형 오프라인 비교(발견1 TP존폐 포함) → **데이터가 스코프 확정** | ❌ 측정 | [ ] |
| S3+ | 확정 설계 **전면 배선**(§7-9②·not toggle)+2렌즈 검수(quant+safety)+Grok 교차(점화 직전) | ✅ owner 게이트 | [ ] |

**정직 표기**: 일봉 fidelity 한계(intrabar high/low 순서 불명·vwap≈typical·분봉 후 정밀화) — 상대비교(baseline vs 변형)는
유효하나 절대 net-R 는 근사. sector_rs prior 가중은 shadow 실측 전까지 미검증 edge. verdict=`self-reviewed, no cross-model`.
**남은 위험 귀속**: 발견1·2 = S1/S2 실측으로 닫힘 · 하네스 정확성 = S0 TDD+2렌즈 · 배선 거동변경 = S3 owner 점화 게이트.

### 11-6. S0 빌드 스펙 (owner 2026-07-14 "replay 대량표본" 선택 — 결정론 lock·다음 단위 이어받기 지점)
**재사용 경계(SSOT 이원화 금지·§7-8③)**: `replay_dates`(과거 N일·look-ahead-gated) → candidate cohort →
`backtest_overfitting_runner.load_candidate_entries`+`build_signal_paths`(커밋·테스트된 entry_price+forward OHLC 추출)
**재사용**. 신규 = 그 `SignalPath`(+ candidate scenario_stop → initial_stop)를 `PositionManager.manage` 로 bar별 구동하는
**manage-resim driver 1개**(기존 exit-only ExitRule 대체). 실 `manage` decider·`Position` 기하(`pyramid_new_stop` replace)·
D2 `realized_net_krw` 비용 전부 재사용 — driver 는 bar-구동 루프 + 멀티leg R 누적만.

**신규 파일**: `trade/learn/measurement/manage_resim.py`(순수 `resim_campaign`) + `tests/unit/test_manage_resim.py`(TDD).

**결정론 규약(§H 분기표·§G 정확성 — 테스트로 고정)**:
1. **tick 순서 = adverse-first**: bar 당 `[open, low, high, close]`(long 보수 — 하락 먼저 stop 노출 후 상승). 중복 tick skip.
2. **bars_held**: forward_bars[0]=진입일(bars_held=0)·bar i → bars_held=i(shadow `seen_trading_dates` len−1 미러). bar 당 1회 증가.
3. **gap-through 체결**: FULL_EXIT stop_hit 는 manage 가 exit_price=current_stop 반환 → 실제 체결 = `min(current_stop, tick_price)`
   (gap-down 시 stop 아닌 시가로 손실 기재 = 보수·기존 `SignalPath.opens` 로직 미러). PARTIAL/TP 는 지정가 체결(exit_price 그대로).
4. **멀티leg net-R**: 각 청산 leg = `realized_net_krw(entry_avg, fill, qty, D2)` KRW → campaign net-R = Σleg / **initial_1R_krw**
   (=qty_initial×(entry−initial_stop)). pyramid ADD = `Position.replace` 기하 그대로(new_avg·재앵커·total_1r_frozen). win = net_r>0.
5. **baseline ManageContext**: rvol/rsi/regime/vwap/day_high/day_low = None(현 브랜치는 last_price/stop/entry/R/MFE/state/bars_held
   만 소비 — forecast OFF 이라 축 불요). day_high/low 는 tick=high/low 로 이미 표현. **S2 forecast 변형에서만** 축 계산 추가.
6. **출력** `ResimResult`: net_r·gross_r·n_legs·pyramid_adds·n_partials·exit_reason·bars_held·win·per-leg attribution.

**TDD 케이스(최소)**: stop-hit(+gap-down 체결)·TP1/TP2 사다리 부분청산·pyramid add 후 총-1R·RUNNER trail raise·time_stop(bars_held
off-by-one)·멀티leg net-R 합·전량청산 후 잔량0·데이터불량 HOLD. **S0 완료 = 이 케이스 green + replay 소량(2~3일) end-to-end 스모크.**
그 다음 S1(대량 baseline 측정) → S2(변형 비교). **S0 자체는 거동변경 0(측정 툴)이라 owner 게이트 불요 — S3 배선만 게이트.**

**빌드 로그 (2026-07-14 세션5)**: **S0 코어 `trade/learn/measurement/manage_resim.py` 완성**(순수 `resim_campaign`·12 TDD
green·ruff clean). 빌드 중 확정한 추가 규약 2건(결과 영향 → 명시):
  · **gap 판정은 bar-레벨(`bar.open`)**: stop_hit fill = 장중 관통이면 스탑가·**갭다운 시가로 열렸을 때만** 시가(저가로 과대손실
    계상 금지). tick 분해 아티팩트 제거(테스트 `test_stop_hit_intrabar_fills_at_stop_not_low` vs `_gap_down_` 로 고정).
  · **bar 당 불타기 1회 cap**: 합성 [open,low,high,close] tick 이 한 bar 에서 pyramid 를 2회(open·high 둘 다 신고가) 발화시키는
    아티팩트 방지 — 일봉=확인된 강세 1회·**첫 신고가 tick(=open)에 보수 체결**(고가 아님). 실 shadow 는 intraday 다틱이라 이론상
    다회 가능하나 일봉 fidelity 에선 1회가 정석·보수.
  · 검증 중 실측: **TP1 후 giveback(M-3)·TP1_LOCKED 에서 pyramid** 가 실발화 관측(하네스가 5레버 캐스케이드를 정확히 구동 확인).
**S0 잔여 = replay 드라이버**(`replay_dates`→cohort→`build_signal_paths` entry+stop 추출→`resim_campaign`→집계 CLI) + 소량 스모크.

**빌드 로그 (2026-07-14 세션6·루프) — S0 replay 드라이버 완성**: `trade/learn/measurement/manage_resim_replay.py`
(순수 `extract_stop_map`/`assemble_campaign_inputs`/`run_manage_replay`/`attribution_sweep` + `load_and_replay` 오케스트레이션 +
CLI·10 TDD green·ruff clean). SSOT 재사용(이원화 0): look-ahead 게이트+forward OHLC = `load_candidate_entries`/`build_signal_paths`,
단일 캠페인 = `resim_campaign`. **신규 = scenario_stop→initial_stop 매핑 + R-예산 qty 사이징 + 코호트 집계 + 레버 ablation**.
**end-to-end 스모크 실측(2026-07-14)**: 파이프라인 무크래시·honest-skip 회계 작동 확인. **그러나 실 측정(S1)은 2 게이트로 차단**:
  · **(a) KRX auth = attended 전용** — pykrx OHLCV fetch 가 authed KRX 세션 필요(스모크서 `KRX 로그인 실패` → 전 심볼 no_path).
    자율 루프는 credentials 미로드(§7 pause) → S1 대량 baseline 측정은 **attended 세션 게이트**.
  · **(b) scenario_stop × forward 성숙 텐션** — 실측: 06-10 파일=scenario_stop 0/10(필드 도입 전)·06-30~07-10=대부분 존재
    (19/28·23/27·37/38). 그러나 forward_days=20 요구 시 scenario_stop 보유 날짜는 아직 20거래일 미경과 → 완성게이트 탈락.
    **해소**: attended 재가동 시 forward_days=10 + scenario_stop 보유 코호트(06-30~)로 S1 실행(또는 며칠 더 경과 후 =20).

### 11-7. ★검증된 21결정 커버리지 맵 (owner task#1 — 3-researcher file:line 감사·2026-07-14 세션6)
> **판정 갱신(2026-07-15 P-DYN-1)**: 국장 DYNAMIC 축 확장 — **#11 불타기 conviction 게이트** + **#3/#4/#7/#8/#9 승자측 임계 변조**
> + **#M-U8 structure_lo raise**. 소프트 청산(EXIT lean→FULL_EXIT) **금지 유지**(−0.062R prior).
> 잔여 STATIC/MISSING = #2 anticipatory 고정 · #5 close_confirm live · #6 역신호 · #12 ladder forecast · #13–14 · #16–17 동적 TP · #19–21.
> (아래 표 원문 2026-07-14 감사 보존 · 행별 최신 = §11-7b)

| # | 결정 | 검증 file:line | 판정 | conviction 소비? / 실발화 |
|---|---|---|---|---|
| 1 | 하드 SL 백스톱 | `position_manager.py:124-130`(stop_hit) | 🔒불변식(정적이 옳음) | 안전축 — conviction 대상 아님 · ✅live+shadow |
| 2 | 조기손절 | `anticipatory_exit.py:33-34,69`(confirm_polls=3·rvol=1.5 고정 AND) + risk_cut(기본OFF) | STATIC | ✗ · anticipatory ✅live+shadow / risk_cut ❌dead(env OFF) |
| 3 | 조기/부분익절·giveback | `position_manager.py:132-148,200-230`·상수 `models.py:71-95` | STATIC | ✗ · ✅live+shadow |
| 4 | 시간청산(time-stop) | `position_manager.py:274-288`→`time_stop.py:79-80`(5봉/0.5R 고정) | STATIC | ✗(MFE=자기이탈) · ✅live+shadow |
| 5 | thesis 무효화 | `close_confirm_break.py:62,79`(0.5%·15:20 고정) / `news_invalidation.py:41-51,89`(악재 화이트리스트) | STATIC | ✗ · close_confirm ⚠️**shadow-only(live 미배선)** / news ✅live+shadow |
| 6 | 역신호 청산 | **MISSING**(grep reverse/counter/flip/mss 0건, scope=manage+runtime) | MISSING | 신설 필요 · ❌부재 |
| 7 | 손절끌어올리기(트레일) | `stop_manager.py:31`·`position_manager.py:234`·`models.py:75,82`(trail_r=1.0·chandelier=3.0 max결합) | STATIC | ✗ · ✅live |
| 8 | 트레일 조임/보류 | `trail_defer.py` + RUNNER 배선(ADD lean 보류·danger 제외) | **DYNAMIC** | ✅#8 (2026-07-15) |
| 9 | BE 이동 타이밍 | `position_manager.py:185-212`·`stop_manager.py:75`·`models.py:87`(arm_r=0.75 고정) | STATIC | ✗ · ✅live |
| 10 | no-retreat(넓힘거부) | `stop_manager.py:21 raise_only`(max clamp — 전 스탑갱신 경유) | 🔒불변식(정적이 옳음) | red line · ✅상시강제 |
| **11**★ | **불타기(pyramid add)** | `position_manager.py:298-340 _maybe_pyramid`(gate 310/314/319·`models.py:112-114`) | STATIC | ✗ **conviction 게이트無** — 순수 `price>high_water ∧ mfe_r≥1.0 ∧ count<3`(exit_forecast/sector_rs 참조 0) · ✅live shadow `_apply_pyramid_add:1953` |
| **12**★ | **2차진입(계획 ladder)** | plan `tranche_plan.py:287`(가격/리스크-only)·집행 `shadow_lifecycle.py:1441,1527` | STATIC | ✗ 가격-only · ✅live shadow |
| **12t**★ | **↳FILL leg 메타 traceability** | 스키마 `trade_journal.py:168-194 TradeFill`(leg 필드 부재)·emit ad-hoc `shadow_lifecycle.py:1934,2005`·집계 `closed_trade_builder.py:89 from_dict` | **결함 CONFIRMED** | emit엔 `"leg"/"pyramid"` payload 넣으나 **`_assemble_one` 이 스키마 필드만 재파싱→메타 폐기** → ClosedTrade 원장서 add/leg 발화 셀 수 없음(owner "leg 메타 0" 코드확정) |
| 13 | 부분 디레버리징 | `position_manager.py:158-175`·`models.py:125`(risk_cut 기본OFF) | STATIC+dead | ✗ · ❌기본 무발화 |
| 14 | heat/상관 캡 | heat `risk_engine.py:62`(6% 고정)·corr `portfolio_allocator.py:8-9`(후속·부재) | heat STATIC / corr MISSING | ✗ · heat ✅live / corr ❌부재 |
| 15 | 청산가 근접 디레버 | **N/A**(현물·롱온리 — 청산가 없음) | N/A | — |
| 16 | 동적 TP 재설정 | `take_profit_manager.py:17-41`·`position_manager.py:97-99,201,216`(target_at_entry 진입시 동결·tp_r 고정) | STATIC | ✗(reanchor 로직 0) · ✅발화(정적) |
| 17 | 부분청산 사다리 규모 | `models.py:72,74`·`take_profit_manager.py:44-48`(tp1_frac=0.4·tp2_frac=0.5 고정) | STATIC | ✗ · ✅발화(정적) |
| 18 | 펀딩비 관리 | **N/A**(현물) | N/A | — |
| 19 | 이벤트 리스크 디레버 | **MISSING**(manage에 earnings/fomc/event 0건·news=사후 reactive≠사전) | MISSING | 신설(이벤트 캘린더) · ❌부재 |
| 20 | 스타일 승격(단타→스윙) | **MISSING**(PositionAction enum `models.py:47-52` 에 EXTEND/PROMOTE 액션 자체 없음) | MISSING | 신설(액션+게이트) · ❌부재 |
| 21 | 재진입(stop후 재확증) | **MISSING**(`order_loop.py:2189…` re-entry = stale-ledger 청소 배관뿐·전략 판정 0) | MISSING | 신설(재확증 게이트) · ❌기계배관만 |

**요약(2026-07-14 원감사)**: STATIC 다수 · DYNAMIC 0 · #11/#12t 갭.
**★P-DYN-1 후(2026-07-15)**: DYNAMIC = **#3 giveback_frac 변조 · #4 time_stop stall 변조 · #7/#8 trail±chandelier 변조 · #9 arm_r 변조 · #11 pyramid conviction · structure_lo raise**.
#12t ✅M1 · M-U7 ✅ · M-U6 ✅ · **#6 역신호 · #16/#17 동적 TP · #20 승격 ✅** (2026-07-15).
**#20 caller ✅**(entry style 스탬프 + PROMOTE→style_at_entry=SWING + eod_flatten 면제).
**#20 manage 프로파일 ✅**(2026-07-15): 승격 시 동족 스윙 `strategy_id` 주입
(`resolve_promote_swing_strategy`: S01/S05→S04·S03d→S03s·S02→S06) → 다음 틱 `_params_for` 가
스윙 ManageParams(넓은 trail/TP) 소비. live/shadow 복합키 rekey.
**#20 당일 승격 ✅**(2026-07-15): `promote_min_bars_held` 기본 **0**(진입일 bars_held=0 허용).
구 1 은 단타 EOD 前 승격 불발. P-RS(일봉)와 무관 — 승격=틱·MFE·lean.
**P-RS 재시나리오(2026-07-15)**: **#20 승격과 분리**. 이중축 —
단타/당일=`intraday_reeval`(day/vwap/ORB/분봉 스윙) · 스윙=`pattern_reeval`(완료 일봉).
설계 [`plan_rescenario_pattern.md`](plan_rescenario_pattern.md). RESCENARIO apply shadow/live.
**P-RS-day-b ✅**: ORB 영속 · 분봉 swing TTL 주입.
**P-RS-3 ✅**: 패턴→strategy 재매핑 · pre-entry 큐 rewrite/ABORT(observe 배선).
**#8 trail defer ✅**(2026-07-15): RUNNER 에서 ADD lean 이면 trail 상향 보류
(`should_defer_trail_raise`) — danger zone(price≤stop+0.35R) 이면 강제 조임.
EXIT/HOLD=기존 trail_raise. raise-only 불변(보류=미적용≠인하).
**다음 = 점화 게이트 · 평일 shadow 관측**.

### 11-8. 슬라이스 재정렬 (커버리지 맵 → 착수 순서·KR-gate 반영)
**핵심 통찰: conviction 훅은 이미 배관됨**(축 live+shadow 주입 완료) — `manage()` 에 `compute_exit_forecast` **호출 1줄 + 소비 분기**만
추가하면 dead 엔진이 살아난다(최소변경). 단 **소프트청산 재현 금지**(−0.062R 교훈) → conviction 은 **레버 변조**(불타기 게이트·
winner-timing 파라미터)로만 소비, 승자 청산엔 미사용(§11-2 비대칭).

| 슬라이스 | 내용 | KRX/replay 게이트? | 상태 |
|---|---|---|---|
| **M0**(S0) | manage-resim 하네스 코어+replay 드라이버 | 툴(거동0) | ✅완료(세션5·6) |
| **M1**★ | **#12t leg 메타 traceability 복구** — `TradeFill` 에 tranche_id/is_pyramid/pyramid_count 1급 필드 + `from_dict`(구 ad-hoc 폴백) + 생산자 emit 전환 | ❌無(스키마+plumbing·unit test) | ✅**완료(세션6·`5bc2a66`)** — 회귀테스트로 결함 재현→해소 |
| **M2**(S1) | baseline 대량 replay 측정 + 레버 ablation(pyramid/trail/TP/giveback) | ~~KRX attended~~ **OHLCV 익명(KRX 불요)** · forward 성숙만 | 🟡**1차 실측(iter6)** |
| **M3**(S2) | conviction-exposure 변형 오프라인 비교(발견1 TP존폐·#11 게이트·winner-timing) | replay(OHLCV 익명) | M2 표본 확대 후 |
| **M4**(S3) | 확정 설계 전면배선(#11 conviction 게이트 우선)+2렌즈+Grok(점화직전) | ✅owner 게이트 | M3 후 |

**★정정(iter6·2026-07-14)**: M2 는 **KRX auth attended 게이트가 아니었다** — manage-resim replay 가 쓰는 OHLCV 는 pykrx **naver 백엔드 익명**
동작(`krx_session.py` 도크: "OHLCV 만 naver 백엔드라 익명"). owner S1 실행 실패는 순전히 `forward_days=10` 과길어 전량 forward-incomplete
였던 것. **S1 1차 실측(iter6·116 campaign·07-01~07-07·forward 5봉)**: **mean_net_R=-0.40R·win 17.2%·gross -0.37·74/116 open_marked
(5봉 호라이즌 미해결)**. 레버 ablation: pyramid_off Δ-0.0018(불타기 1회만 발화)·**tp_ladder_off Δ-0.0402(=TP 사다리가 이 cohort서
HELP)**·giveback_off Δ-0.0055·trail_off Δ0. **★핵심**: iter5 synthetic 상승추세선("TP 가 불타기 선점·net-R drag")과 **정반대** —
실 cohort(choppy/losing 주간)서 TP 가 보호(§11-2 regime 의존성 실증·measure-first 정당화). **정직 caveat**: 표본 소(116)·호라이즌 단(5봉·
64% 미해결)·단일 약세주간 → 미확정. 표본확대(더 많은 premarket 날짜)+호라이즌 성숙(경과 후 forward 10~20)이 M3 선결.

**남은 위험 귀속**: (a) ~~KRX auth~~ = **해소(OHLCV 익명 실증)** · (b) forward 성숙 = 경과/forward_days=5 로 1차 해소(성숙 시 확대) ·
(c) TP 존폐/소프트청산 = M3 replay EV 가 재판정(iter5 synthetic vs iter6 real 상충 = 표본확대로 수렴) · (d) #12t = M1 완료.

### 11-9. 파이프라인-전과정 알파 로드맵 (manage 밖 — owner "전과정 업그레이드"·2026-07-14 세션6 researcher audit)
> manage 레이어 밖(entry·observe/scan·risk) 알파 갭 file:line 실측. **게이트 분류로 unblocked/attended 를 분리** — 코어 manage
> 동적화(M2~M4)가 KRX-gated 인 동안 루프가 계속 unblocked 알파를 전진하도록. 각 = load-bearing 판정만(문서양산 금지).

| # | 기회 | 게이트 | 노력 | 현재 상태 file:line |
|---|---|---|---|---|
| **P1**★ | **RS/sector_rs → 1급 랭킹 prior 승격**(O'Neil 선도주=비대칭공격 핵심축) | 🟢 PRIOR-FIRST-WIREABLE(KRX 불요) | M | `momentum.py:74·127·191` family_scores={} · `candidate_ranker.py:170-183`(swing 1/6 family 희석)·89-93(day 부재) |
| **P2** | **섹터/클러스터 집중 노출 측정 stamp**(상관가드 선결·잃을때 작게) | 🟢 PURE-INFRA(거동0) | S | 집중 cap grep 0건 · allocator=총R+ADV만 `portfolio_allocator.py:150-172` (P5 EV데이터 무료생산) |
| P3 | conviction→진입 타이밍(chase_cap 차별화·`do_not_chase_above` 활성 AB-0009) | 🔴 MEASUREMENT-GATED(order-path·강도최상) | M | chase_cap 고정 `watcher.py:125` · conviction 사이징만 `order_loop.py:3085` · do_not_chase_above dead |
| P4 | regime-적응 랭킹/사이징 라우팅(bull 돌파·bear 반전) | 🔴 MEASUREMENT-GATED | M | regime=라벨 전용 `order_loop.py:3040` · 랭킹 regime-blind `candidate_ranker.py:436` |
| P5 | 포트폴리오 섹터-클러스터 active cap + breadth throttle(AB-0008) | 🔴 MEASUREMENT-GATED(P2 표본 후) | M | 집중 cap 0건(P2) · breadth=태그전용 `krx_breadth_provider.py:67-97` |

**정정**: AB-0008 "allocate_portfolio 소비자 0" = **stale** — 래퍼 `allocator_cap_for_entry` 는 배선됨(총R+ADV cap·`order_loop.py:2667·3363`).
빠진 것은 섹터/클러스터/상관 **집중** cap(P2→P5). **루프 착수순**: P1(prior-first 랭킹)·P2(pure-infra 측정) = unblocked 즉시 → P3/P4/P5 = attended+replay EV 후.
잔여: P1 sector_rs 라이브 커버리지(평일 스캔 실측 미확인 — 배선 후 shadow 커토버로 확인·prior-first SOP).

### 11-10. ★정적 manage 거동 특성화 (S0 하네스·교과서 시나리오·루프 iter5·2026-07-14)
> KRX-불요 unblocked 진단: `resim_campaign` 으로 교과서 5시나리오 hand-build → 현 정적 decider 거동 특성화 +
> regression fixture(`tests/unit/test_manage_resim_archetypes.py`·6 테스트). **curve-fit 아님**(특성화·파라미터 튜닝 X).
- **4/5 sane 확인**: whipsaw=arm 이 -1R→BE 방어 · gap-down=갭 시가 정직체결(-1.5R) · slow-bleed=time_stop 컷 ·
  v-recovery=눌림 생존 후 TP win. 정적 decider 의 안전 거동(arm/time_stop/gap)은 건전.
- **★structural 발견(§11-3 발견 1 실증)**: 강한 상승추세서 **불타기(pyramid) 전혀 미발화** — TP1(tp1_r=1.0)·불타기
  (pyramid_arm_r=1.0)가 **같은 1R 임계**라 브랜치 우선순위상 TP1 이 선점. ablation 실측: **TP off 시 같은 추세서
  불타기 3발화·net-R +1.90R→+3.71R**. = **iter4 shadow 0-발화의 샘플부족 위 structural 원인**(TP 사다리가 불타기
  원천봉쇄·승자 trim). **S2 crux 로 승격**: 1R 임계서 TP-trim vs 불타기-add 의 순효과.
- **정직 caveat(원칙 A)**: 단일 favorable 추세선 결과 — whipsaw 서 불타기는 손실증폭 → "TP 제거" 결론 금지.
  추세이득 vs whipsaw보호 순효과 = KRX-gated S1/S2 replay 소관(§11-8 M2/M3). 이 특성화가 그 crux 를 정조준.

### 11-11. ★S1/S2 실코호트 replay — I6 crux 판정 (루프 iter7·2026-07-14·measure-first 게이트 집행)
> §11-10 synthetic crux("TP off→불타기 해방→+1.81R")를 **실데이터로 반증검증**. 15개 look-ahead-safe
> premarket 파일(2026-06-03~07-09·09:00 KST 前 생성만) → `manage_resim_replay` attribution sweep ×
> KOSPI regime(coarse: price vs ma20 + 20d) × horizon(H5/H10). **fetch 근본버그 수정**: 원 sequential
> 경로가 socket timeout 無 → 한 stall 종목이 전체 5h hang(실측). per-call ThreadPool timeout 주입으로
> 해소(build_signal_paths fail-soft continue 로 skip). scratchpad `strat_i6_v2.py`.

| horizon/regime | n | base net-R | win% | **TP off Δ** | **pyr off Δ** | base 불타기 |
|---|---|---|---|---|---|---|
| H5 ALL | 157 | −0.399 | 15.3% | **−0.034** | −0.001 | 1 |
| H5 UP | 41 | −0.393 | 9.8% | −0.015 | 0 | 0 |
| H5 CHOP | 43 | −0.317 | 20.9% | −0.042 | 0 | 0 |
| H5 DOWN | 73 | −0.450 | 15.1% | −0.039 | 0 | 0 |
| H10(단일일) | 41 | −0.454 | 9.8% | −0.015 | 0 | 0 |

- **결론 1 — synthetic 반증**: TP off 가 **전 regime·전 horizon 에서 net-R 악화**(−0.015~−0.042R). §11-10 의
  "+1.81R"은 hand-built 상승추세 한정 artifact. 실코호트에서 **TP 사다리 = 유일하게 일관 net-positive 레버**.
- **결론 2 — 불타기 죽은 레버**: baseline 발화 ~0. TP 를 꺼 "해방"해도 157중 4건(2.5%)만 발화·그조차 net-R↓.
  실 candidate 경로가 chop/bleed 라 `high_water+1R MFE` 전제 미충족. **I6(exit_forecast→불타기 conviction)
  = 작동 표면 없음 → 측정가능 알파 ≈ 0.**
- **결론 3 — 1차 병목 = entry/stop, not manage**: 승률 10~21%·평균 −0.4R·exit=open_marked/time_stop/stop_hit
  지배. 레버 Δ(~0.01–0.04R)가 −0.4R bleed 에 압도. = [[feedback-manage-edge-is-winners-not-exit-20260713]]
  실증(승자 부재라 관리 대상 없음·넓은 −22~43% scenario_stop 이 strategy 층 원인).
- **★I6 판정 = 배선 보류(measure-first 게이트 정상)**: synthetic 근거로 배선했으면 시스템 악화. **−0.062R 교훈
  집행됨.** I6 재개 조건 = ①narrower 구조stop 으로 승자 생성(strategy 층 선결) 후 ②불타기 발화율이 유의미해질 때
  재측정. 현 데이터로는 exit_forecast 배선 근거 없음.
- **정직 caveat(원칙 A)**: 표본 작고 day-clustered(H5=5거래일·H10=단일일)·regime 버킷 사실상 1~2일치 → regime별
  미세차 약한 신호. 신뢰근거 = N 아니라 **전 버킷·전 horizon 방향 일관성**. 절대 net-R 은 넓은 stop 탓 근사(상대
  레버 비교만 유효). 표본확대 = forward 성숙(calendar-gated·향후 수주). verdict=`self-reviewed, no cross-model`.

### 11-12. ★entry/stop 재설계 measure-first — production stop 정정 + stop-method ablation (iter8·2026-07-14·owner "바로 진입해")
> **★iter7 오류 정정(원칙 A)**: §11-11 replay 는 `candidate.scenario_stop`(−22~43%)을 썼으나, researcher 감사
> (file:line) 결과 **라이브/shadow 는 `RiskSizer.size_long`(ATR14×tier, atr_tier basis)로 stop 배치**하고
> scenario_stop 은 사이징 미사용(sizer-미주입 테스트 폴백 전용). → iter7 은 **틀린 stop 으로 측정**. production
> primitive(RiskSizer·wilder_atr·classify_market_cap_tier·resim_campaign) 재사용해 재계측(신규 로직 0·
> confound 3정정: stop=ATR sizer·atr_at_entry 주입[trail 활성]·qty=sizer). scratchpad `i6_prodstop.py`·`i6_stopmethod.py`.

- **★결론 A — iter7 전략결론 SURVIVE(정정된 stop 위에서)**: production atr_tier stop(H5 n=386·H10 n=230)에서도
  baseline −0.37R·win ~20%·**TP off 악화(−0.041)·불타기 near-dead(발화 1.5~2%·unlock 해도 net-R↓)**. 즉 iter7
  방향(I6 배선보류·TP 유익·불타기 죽음·entry/stop 병목)은 **옳았다** — production stop 도 ~18-19% 넓기 때문
  (high-ATR 모멘텀 × tier 2.0~2.5×). scenario_stop artifact 아님 확정.
- **★결론 B — stop-method ablation(같은 진입·stop 만 변수)**: **① 타이트닝 REFUTED** — atr_1.0×/1.5× 가 더 나쁨
  (whipsaw·75% 손절·median −1.0R). **② 구조 stop(swinglo10=최근10봉 저가−0.4ATR) 최선**(H5 −0.314·H10 −0.335·
  Δ+0.05R vs atr_tier) — 더 *넓지만* 논리적 위치라 whipsaw 회피(손절 99→78). = **owner 구조-stop 철학 검증**(단
  기제=타이트가 아니라 "지지 하단 논리적 배치"). **③ 전부 여전히 음수(−0.31~−0.48R)** → stop 은 2차 레버(~+0.05R).
- **★결론 C — 1차 병목 = entry 선택, not stop**: 어떤 stop 방법도 이 진입을 흑자로 못 만듦. UP regime 이 전 방법서
  최악(−0.40~−0.64·win 13% = 상승장 extended 모멘텀 체이싱). 알파는 **어느 후보를·언제 진입하는가**에 있음.
- **★측정 한계(load-bearing·원칙 A)**: 이 하네스는 "전 후보 enter-at-open" 가정 — 실 shadow 는 activation/watch/
  trigger 상태머신으로 **선별 진입**(대다수 미진입·pullback trigger 가격). 즉 하네스가 **진입 선택 층을 우회**하므로
  "후보 universe 가 나쁜가"(a) vs "naive enter-at-open 이 나쁜가"(b)를 **구분 못 함**. entry 알파 측정 = watcher/
  activation replay 또는 실 shadow book(data/ledger/counterfactual) 실진입 분석 필요(별도 harness·다음 트랙).
- **다음(entry-selection 트랙)**: ①실 shadow book 실진입 분석(ground-truth·12+trades) ②extension 필터 검증
  (candidate.do_not_chase_above — entry-open>chase 면 제외 시 expectancy 개선?) ③watcher/activation replay harness.
  stop 측면 결론=**swinglo10 구조 stop 채택 후보**(Δ+0.05R·owner 철학·단 measure-first 라 배선은 entry 트랙 후).
  caveat: day-clustered 소표본·relative 비교만 유효·verdict=`self-reviewed, no cross-model`.

## 12. DART 공시 + 미장 섹터 → 국장 매매 전과정 정교화 (owner 2026-07-14 지시·researcher 2기 감사)
> owner: "DART 공시 제대로 이용해 스캔/진입/관리에 싹 구체화·모든 경우의 수 구현 + 미장 섹터도 국장 매매 활용."
> §3-K: "모든 경우의 수" = DART 이벤트타입 × (스캔/진입/관리) 분기표 전수(§H). 유효 openDART 키 확인(status 000).
> **DART 통합 현황(감사)**: fetch=corpCode+list.json 2개뿐. severity=하드코딩 `_SEVERITY_CATEGORIES`(env 미노출).
> 소비=scan hard-block(block만)·manage 즉시청산(block+warn malaise)·**호재 3종 분류만 하고 완전 미사용(최대 갭)**.

| 슬라이스 | 내용 | 게이트 | 상태 |
|---|---|---|---|
| **D1**★ | DART taxonomy 확장(CB/BW·불성실공시·조회공시·소송·실 report_nm 검증) + malaise 편입 | unblocked(SSOT 확장) | ✅**완료(iter6·`2974fe9`)** |
| **D2** | **호재 3종 배선**(자사주·공급계약·무상증자 — 현재 분류만·미사용=최대 알파 갭) — `DisclosureAssessment.best`(positive) 필드 + scan 신호 소비. latent 버그 해결("자기주식취득신탁계약해지결정"=바이백종료가 treasury +30 오탐) | prior-first(buyback drift 문헌)·D1 랭킹설계 유의 | ⬜ 다음 |
| **D3** | DartSeverityParams(block/warn/age+카테고리 severity) env 노출 = shadow 튜닝 | pure-infra | ⬜ |
| **D4** | DART 상세 API(단일회사 주요사항·재무) 배선 — 계약규모/실적수치 파싱(list.json 표제론 불가) | 키 활성(있음) | ⬜ |
| **S-cross** | 미장 섹터→국장: ①US sector_rs 스냅샷 export(us_scan·KR `_export_sector_rs_snapshot` 대칭) ②KR 후보 sector-name 필드 additive ③US12↔KRX업종 crosswalk SSOT | **cross-market prior edge 미검증** → investigate(리드-래그 문헌)+shadow | ⬜ |
| **M-conv** | DART severity·섹터를 ManageContext graded 축 신설(현 binary→연속 conviction·add/trim/hold) — 생성 3곳(order_loop:1519·shadow_lifecycle:2570·manage_resim:151 §6 일괄) | 거동변경→replay EV | ⬜ M2후 |

**착수순**: D2(호재·최대갭·prior-first)→D3(env)→S-cross(미장섹터·investigate 선행)→D4(상세API)→M-conv(측정후).
`sector_rs.py` 순수엔진=KR·US 이미 공유(재사용 즉시). `SectorAlignmentCondition`(진입)=기존 seam. DART 관리청산=존재(binary).

## 13. KRX Open API 데이터 통합 (owner 2026-07-14 전 서비스 구독·"데이터 다 섞어 제대로 활용")
> owner 가 KRX 정보데이터시스템 Open API 전 서비스 구독(지수·주식·증권상품·채권·파생·상품·ESG, 2010~).
> 키 E3C5…(채팅노출→재발급 권고) = 실검증 HTTP200. base=`https://data-dbg.krx.co.kr/svc/apis/`·헤더 `AUTH_KEY`.
> **프로젝트에 KRX Open API 통합 전무 = greenfield**(신규 client `krx_openapi_client.py`·env `KRX_OPENAPI_KEY` owner 추가 필요).
> ⚠️§7-6 via-negativa: 30개 전부 배선 금지 — 매매 알파에 load-bearing 만. prior-first·기존 provider 이원화 유의.

**검증된 엔드포인트(실 probe)**: `sto/stk_bydd_trd`(유가 일별매매·945행·**SECT_TP_NM**·FLUC_RT·OHLC)·`sto/ksq_bydd_trd`(코스닥·1820행)·
`sto/stk_isu_base_info`(종목기본·**SECT_TP_NM**·SECUGRP_NM·LIST_DD)·`idx/kospi_dd_trd`(KOSPI 지수 OHLC·51행).

| 슬라이스 | 데이터 | 매매 활용(알파) | 우선 |
|---|---|---|---|
| **K1**★ | 종목기본정보/일별매매 **SECT_TP_NM** → KR 후보 sector 필드 | **"KR 후보 sector 부재" 갭 해결** → 섹터 conviction(강섹터×승자)·KR sector_rs day랭킹·cross-market 조인 개통 | **최우선(unblocked·두 감사 지목 병목)** |
| **K2** | KOSPI/KOSDAQ **지수 일별시세** → regime feed | plan §2 inert 레짐(49<264 bars) 해결 — 공식 지수 이력(2010~)로 regime 승수 활성 → manage/entry 레짐 라우팅 | 고(unblocked) |
| K3 | 일별매매 공식 OHLCV+FLUC_RT | naver 스크래핑 보완/대체(신뢰성·거래대금) — replay/스캔 데이터 품질 | 중 |
| K4 | 파생(옵션 put/call·선물 basis)·ETF/ETN flow | 시장 sentiment 축(공포/탐욕)·자금 flow — manage 레짐/conviction 보강 | 중(v2) |
| K5 | 채권/상품(금·유가)·ESG | 매크로 context·리스크오프 감지 | 저(v3·과설계 주의) |

**착수순**: K1(sector·최대갭·unblocked)→K2(regime)→K3(OHLCV 품질)→K4(sentiment v2)→K5(macro v3). K1 이 DART D2 와 병행 가능
(둘 다 scanner/manage-side·prior-first). 신규 client 는 순수 fetch/parse 분리(dart_client 패턴)·same-day 캐시·fail-soft.

**★정정(I2 probe·2026-07-14·원칙A)**: KRX Open API 전 컬럼 실probe → **K1 데이터소스 재판정**: `SECT_TP_NM` 채움율 =
**유가(KOSPI) 0/945(완전 empty)·코스닥 1820/1820**. KOSPI 대형주(삼성전자 포함) 섹터 = KRX Open API 로 **불가**.
→ **K1 sector 소스 = 기존 pykrx `krx_sector.py`**(get_market_sector_classifications·양 시장·sector_rs 이미 소비)이지 KRX
Open API 아님. **K1/I3 = KRX Open API client 불요**(기존 provider 로 sector 필드만 candidate 에 additive 각인). **KRX Open API
실가치 = 지수(regime·`idx/kospi_dd_trd` IDX_NM="코스피"=7475.94·2010~ 264봉 warmup)·파생·수급·공식 OHLCV/MKTCAP/거래대금**
(sector 아님). → I2(KRX client) 재우선순위 = K2(regime)·K4(파생/수급) 용도로만·I3(sector)는 greenfield client 없이 선행 가능.

## 14. ★마스터 데이터×flow 설계 종합 (3 flow-design researcher 수렴·owner "모든 데이터 각 flow에 제대로")
> scan/entry/manage 3 flow-design 병렬 감사 종합. 각 flow 배치 원리(load-bearing 제약):
> - **manage**: (A)exit-forecast 소프트청산 축 = **4개 동결**(데이터 추가 금지=−0.062R 재발) · (B)비대칭 레버(불타기 add-gate/trim) = 새 conviction 데이터 전부 여기.
> - **scan**: D1 = family_scores 랭킹 미소비 · 새 신호 = raw_factors profile 또는 스크리너 cohort(measure-then-weight) · market-wide(regime/breadth) = scan-level만(per-candidate day-cluster 오승격 금지).
> - **entry**: soft-gate 철학(hard 차단 최소·red line만) · conviction 축(사이징 tier)·context 배수로 소비 · disclosure_block hard만 유지.

**★수렴 우선순위(3 flow 교차 = 최고 신뢰):**

| 구현순 | 데이터 | scan | entry | manage | 게이트 | 비고 |
|---|---|---|---|---|---|---|
| ~~**I1**~~★ ✅ | **DART 호재**(자사주+30·공급계약+20·무상증자+10) | 양수 태그+스크리너 2(계약모멘텀·자사주지지) | catalyst 촉매 | 불타기 add 촉매 | 🟢PFW | ✅**완료(`2974fe9` taxonomy+`f441606` best_positive)** — `DisclosureAssessment.best_positive`·negation 가드·"해지"오탐 해결·owner 키로 라이브 |
| ~~**I2**~~ ✅ | KRX OpenAPI client(지수+일별매매) | — | — | — | 🟢INFRA | ✅**완료(`ad11f04`)** — 순수 parse+fetch(주입)·실 smoke 지수51/종목945 DailyBar·파생/ESG via-negativa |
| **I3**(a✅/b⬜) | KR sector(SECT_TP_NM)+강섹터×승자 | sector 필드 각인·sector breadth | **conviction 5축**(engine_votes SECTOR_LEADING∧RS_LEADER·신규producer 0) | 불타기 conviction 배수 | 🟢PFW | **I3a ✅완료(`a7f20dd`)** = engine_votes 강섹터×승자 conviction 축(즉시·owner 명시). **I3b ⬜deferred(원칙D)** = candidate sector 필드 각인 — 즉시 소비처 부재(dashboard 섹터보드=sector_rs.v1 스냅샷 소비·per-candidate sector 미소비) → 소비처(sector breadth/portfolio cap P2/P5) 구축 시 배선 |
| **I4** | KRX 지수→regime 활성(★source 재판정 아래) | scan-level 게이트 | 사이징 배수 | exit-forecast 레짐축(inert 해소) | ✅**I4 완결(shadow)** | ⚠️scan per-candidate 금지 · **자료조사(I4 probe)**: pykrx get_index_ohlcv=KRX MDC login(KRX_ID/PW) 필요·미설정 실패 / KRX OpenAPI idx=**단일일(range param 0행)→264봉 warmup=264콜** / KIS=~100봉. **설계**: KRX OpenAPI client(I2)로 264 거래일 single-day 백필→**디스크 캐시(time-series)+증분**(첫 warmup 264콜 1회·이후 1콜/일)→compute_kospi_regime(closes)→regime state→기존 소비(context_multipliers regime_mult·exit_forecast 레짐축). 정책급(사이징)→shadow. **✅I4 완결(`c128ceb`)**: I4a core(`c2fa692`·backfill+regime·264봉 활성 실증)→I4b 런타임통합(build_krx_regime_feeds→observe main 배선·shadow-only·라이브 order_loop 무접촉). **code-review S2 수정**(오늘봉 캐시오염→완료봉만 백필). 활성 조건=owner warmup CLI 1회(`scripts/warmup_regime_index.py`)·미실행 시 fail-soft로 기존 KIS inert 거동. **라이브 order_loop regime 패리티=gated**(calendar+ENABLE_TRADING+safety-auditor). |
| ~~**I5**~~ ✅ | RSI 과열축 → **확신도×과열도**(context_multipliers overheat_mult·RSI>70 사이징 축소·floor 0.6) | — | ✅ get_rsi 진입 배선·soft_code 기록 | (exit-forecast 모멘텀축 별개) | 🟢PFW | ✅**완료(`cc02ddb`)**·order_loop:275 stale 정정·extension(위치)vs 과열(모멘텀) §3-J 분리 |
| **I6**(keystone) | exit-forecast 엔진 활성(4축 dark) | — | — | **불타기 add-gate**(compute_exit_forecast 1줄+ADD lean·소프트청산 금지) | 🔴**보류(측정 §11-11)** | **iter7 실측 판정: 배선 근거 없음** — 불타기=실코호트 죽은 레버(발화 2.5%·net-R 무기여)·TP off 전 regime 악화(synthetic 반증). 재개 조건=narrower stop 으로 승자 생성(strategy 선결)→발화율 유의미화 후 재측정. measure-first 게이트 집행(−0.062R) |
| P-defer | DART 조회/소송 trim·US섹터 cross·투자자flow·put/call | — | 조회=진입보류 | graded trim | 🔴MG/investigate | 측정·외부검증 게이트 |
| ✕reject | 상품(금/유가)·채권·ESG·ETF flow | via-negativa(스캔 알파 미미) | — | — | — | §7-6 빼기 |

**착수순 근거**: I1(최고 ROI·데이터 이미 확보·3 flow 수렴·D1정합) → I2(KRX client 인프라=I3/I4 선결) → I3(섹터·owner 명시·entry 즉시) → I4(regime inert 해소) → I5(과열 매트릭스) → I6(keystone·측정후). 정책급(사이징) 변경 = shadow/replay 검증 선행(§7-8⑤). red line 불변. cross-market/flow/put-call = investigate+shadow 게이트.
**⚠️정합 선결**: entry SectorAlignment(conditions.py:181)=binary hard 게이트 — soft-gate 철학 충돌·I3 conviction 축과 이중(§3-J) → hard 강등/제거 판정 후 I3 배선.
