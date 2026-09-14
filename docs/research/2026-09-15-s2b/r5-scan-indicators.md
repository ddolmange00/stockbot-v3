---
type: research
status: final
date: 2026-09-15
owner_id: atlas
source: session 8517b372 scratchpad/atlas/R5_scan_indicators.md
---

# R5 — 스캔 깔때기·지표 산출 알고리즘 전수 (KR 기준, US 는 차이만)

- 조사 대상: 루트 작업트리 `C:\Users\ddolm\orca\stockbot-v3`, 브랜치 `s2a-stockbot`, HEAD `932d6ca8`.
- 모든 수치는 **현재 코드 1차 출처**에서 복사. 경로는 `stockbot/` 단일 패키지 기준.
- 확인 층위 표기: (설정)=dataclass 기본값 · (등록)=registry/catalog 선언 · (런타임)=실제 산출물 파일에서 확인.
- 실데이터 대조 = `data/observe/candidates/KR_INTRADAY_2026-09-14.json` (후보 1위 `446540` 레코드 전수 확인).

---

## 0. 전체 흐름 (런타임 조립 확인)

`stockbot/app/scan/scan_orchestrator.py:7-21` 이 선언한 체인 = 실제 `run_scan` 호출 순서.

| # | 단계 | 함수 | 파일:줄 |
|---|---|---|---|
| 1 | 유니버스 일봉 수집 | `provider.get_universe_bars` | `stockbot/app/scan/scan_orchestrator.py:190` |
| 2 | 유동성·시총 필터 | `filter_universe` | `scan_orchestrator.py:406-411` → `stockbot/markets/kr/gates/universe_filter.py:33-48` |
| 3 | 데이터 품질 게이트 | `check_quality` | `scan_orchestrator.py:413` → `stockbot/market_data/gates/data_quality_gate.py:51-101` |
| 4 | 저가 스카우트 | `run_scout` | `scan_orchestrator.py:431` → `stockbot/strategies/signals/route/cheap_scout_runner.py:25-54` |
| 5 | 후보 유형 분류 | `classify` | `scan_orchestrator.py:539` → `stockbot/strategies/classify/candidate_type_classifier.py:64-116` |
| 6 | 엔진 라우팅 | `route` | `scan_orchestrator.py:567` → `stockbot/strategies/signals/route/engine_router.py:31-48` |
| 7 | 스페셜리스트 실행 | `run_all_specialists` | `stockbot/strategies/signals/route/specialist_runner.py:83` |
| 8 | family 점수 집계 | `aggregate` | `stockbot/strategies/ranking/family_score_aggregator.py:18-56` |
| 9 | 랭킹 | `rank` | `scan_orchestrator.py:655` → `stockbot/strategies/ranking/candidate_ranker.py:485-513` |
| 10 | family 균형 재배치 | `prioritize_family_balanced_candidates` | `scan_orchestrator.py:811` → `candidate_ranker.py:519-567` |
| 11 | 후보 파일 기록(atomic) | `write_candidate_file` | `stockbot/app/scan/candidate_writer.py` |

- 기록 폭 `top_n` = env `SCAN_TOP_N` 기본 **60** (`stockbot/app/scan/scan_runner.py:220`, `stockbot/app/runner.py:1199,1228`).
- 분봉 fetch 폭 = `top_n + 5` (`scan_orchestration.py:384 _INTRADAY_FETCH_MARGIN`).
- 측정 전용 스캔(소형주)은 `top_n=30`, 유니버스 하한을 낮춘 별 경로(`scan_orchestration.py:582-585`, `runner.py:1193`).
- 스캔 프로파일 3종 가동: `PREMARKET_DAILY`(일봉만) · `INTRADAY_HOT`(일봉+분봉+호가) · `CLOSE_REVIEW`(일봉만). NXT 프리/애프터 2종은 `runnable=False`. `stockbot/markets/kr/scan_profile.py:87-130`.

---

## 1. 단계별 게이트 — 입력·판정식·임계

| 단계 | 시간봉 | 봉 수·기간 | 판정식 | 임계 | 소비자 | 파일:줄 |
|---|---|---|---|---|---|---|
| 유니버스 원료(BarData) | 일봉 | 완료봉 ≥ **21**, 캘린더 60일 조회 | ATR14=Wilder, avg_vol20=최신 제외 직전 20봉 평균, rvol=최신봉 거래량/avg_vol20 | 지표 산출 불가(ATR≤0·avg_vol≤0) → 종목 제외(None) | 전 단계 | `stockbot/markets/kr/sources/krx_bar_provider.py:120,361-406` |
| 시총 필터 | 일봉 | 최신 완료봉 | `market_cap_krw ≥ min_market_cap` | **1,000억 원**(`KR_MIN_MARKET_CAP_KRW`) | filter_universe | `stockbot/markets/kr/sources/krx_universe.py:49` |
| 거래대금 필터 | 일봉 | 최신 완료봉 공식 ACC_TRDVAL(없으면 close×volume) | `turnover ≥ min_turnover` | 고정값 **50억 원**(`KR_MIN_TURNOVER_KRW`) / 재교정 적용 시 원장값 | filter_universe | `krx_universe.py:50,117-131` · `stockbot/markets/kr/gates/universe_filter.py:20-48` |
| **유동성 하한 월별 재교정** | 일봉 | 최근 **20세션**(최소 표본 10세션·세션 횡단면 ≥500종목) | 시총적격 코호트의 **분위 0.6513** 값(세션별 분위의 중앙값), `[10억, 50억]` 클램프 | **실적용값 = 2,807,045,030원**(2026-09-06 산출, 표본 2026-08-04~09-01, 20세션, skipped 3, 코호트 중앙값 1,326.5종목, basis=`quantile_recalibrated`) | universe 하한 | 산식 `krx_universe.py:330-345` · 실값 `data/state/kr_liquidity_floor.json` |
| 가격 필터 | — | — | **폐지**(대표님 2026-07-14) | 없음 | — | `krx_universe.py:126` |
| 데이터 품질 CORRUPT | 일봉 | 최신봉 1개 | 비유한 값 OR `open/high/low/close ≤0` OR `volume<0` OR `high<low` OR `high<open` OR `high<close` OR `low>open` OR `low>close` OR `atr_14<0` OR `avg_volume_20<0` | 하나라도 참 → CORRUPT | scout 제외 + 파일 스탬프 | `stockbot/market_data/gates/data_quality_gate.py:104-126` |
| 데이터 품질 STALE | 일봉 | 최신봉 날짜 | `expected_bar_date` 주어지면 **날짜 불일치(과거·미래 모두)** = stale, 아니면 "reference-1일보다 과거" | 정확 일치 요구 | 동상 | `data_quality_gate.py:129-143` |
| 스캔 verdict | — | — | CORRUPT > STALE > OK, corrupt/stale 은 **병렬 수집** | — | 후보 파일 `data_quality` | `data_quality_gate.py:90-101` |

---

## 2. 스카우트(저가 1차 스크린) — 실제 산식

`stockbot/strategies/signals/route/cheap_scout_runner.py`

| 항목 | 시간봉 | 봉 수 | 산출식 | 임계 | 파일:줄 |
|---|---|---|---|---|---|
| `rvol_score` | 일봉 | 최신 1봉 / 직전 20봉 평균 | `min(rvol/10, 1)×100` (10배 RVOL = 100점 상한) | — | `:22,43` |
| `level_proximity_score` | 일봉 + 당일 | 레벨 후보 = `prior_high·prior_low·vwap·premarket_high·premarket_low` | 각 레벨에 대해 `dist_atr=|close-level|/ATR14`, `proximity=max(0,(2-dist_atr)/2)×100`, **최댓값** 채택 | 0.5ATR 이내≈100, 2ATR=0 | `:57-70` |
| `scout_score` | — | — | `0.50×rvol_score + 0.50×level_score` | `≥ 40.0`(`SCOUT_SCORE_MIN`) 통과 | `:12,20-21,44-45` |
| RVOL 하한 | 일봉 | — | `rvol ≥ min_rvol` | **1.5**(`SCOUT_RVOL_MIN`) | `:11,41` |
| 구조 구제(A-scout) | 일봉 | — | `level_score ≥ 70` 이면 RVOL 하한 완화 | 완화 하한 **1.0** | `:18-19,40` |

⚠️ 실제 스카우트는 **RVOL + 레벨근접 2축뿐**이다. `ARCHITECTURE.md` §스캐너 Funnel 의 "SCOUT: RVOL, ATR, 레벨 근접, **뉴스 존재**"는 코드와 불일치 — 뉴스는 scout 이 아니라 enrich 계층(`news_velocity`)이다(§10 부재 참조).

---

## 3. 후보 유형 분류(CandidateType) — 7종 규칙

`stockbot/strategies/classify/candidate_type_classifier.py:25-31`(임계) `:64-116`(판정). 전부 env `SCAN_CLASSIFY_*` 로 재정의 가능(`:42-61`).

| 유형 | 조건 | 임계 |
|---|---|---|
| `EVENT_DRIVEN` | `rvol ≥ rvol_event_min` | **5.0** |
| `GAP_FOLLOW` | `|시가-전일종가|/전일종가 ≥ gap_pct` **AND** 시가가 전일 레인지(고/저) 밖 | **0.01(1%)** |
| `INTRADAY_MOMENTUM` | `rvol ≥ 2.0` **AND** GAP_FOLLOW 아님 | **2.0** |
| `INTRADAY_ORB` | `rvol ≥ 1.5` | **1.5** |
| `INTRADAY_VWAP` | `|close-vwap|/vwap < 0.005` | **0.5%** |
| `SWING_BREAKOUT` | `|close - prior_high| ≤ ATR14 × 0.5` | **0.5 ATR** |
| `SWING_PULLBACK` | `level_proximity_score ≥ 50` AND `prior_low` 존재 | **50.0** |

- 분류는 **가산적**(복수 유형 동시 성립). 정렬 = `CANDIDATE_TYPE_ORDER` 선언 순 → `[0]`=primary(`:105-115`).
- 어느 규칙에도 안 걸리면 **빈 리스트가 정직한 결과**(2026-09-03 173건 중 2건). 활성화 계층이 `UNCLASSIFIED_TYPE` 로 정규화(`:109-113`).

---

## 4. 지표 산출 알고리즘 전수

### 4-1. 커널 수학 (`stockbot/market_data/indicators/daily_indicators.py`)

| 지표 | 시간봉 | 봉 수 | 산출식 | honest-None 조건 | 소비자 | 파일:줄 |
|---|---|---|---|---|---|---|
| **ATR (Wilder)** | 일봉(호출자에 따라 1분봉도) | `period+1` 이상, 기본 **14** | `TR=max(H-L,|H-PC|,|L-PC|)`; seed=처음 14 TR 의 SMA; 이후 `ATR=(ATR×13+TR)/14` | 봉 부족·비유한·결과 ≤0 → None | 스윙 탐지·모든 패턴·사이징·레벨 tol | `:41-77` |
| **avg_volume (RVOL 분모)** | 일봉 | 기본 **20** 완료봉 | 직전 window 거래량 산술평균 | 표본 부족·음수·평균≤0 → None | RVOL·스카우트 | `:80-96` |
| **RSI (Wilder)** | 일봉 | `period+1`, 기본 **14** (Connors 는 2) | 평균상승/평균하락 Wilder RMA, `100-100/(1+RS)`; 손실 0 → 100, 평탄 → 50 | 종가 부족·비유한 → None | oversold·pullback·CRR·tail_reversion | `:99-131` |
| **SMA** | 일봉 | 호출자 지정(KR 관례 5/20/60/120/240) | 최근 window 종가 산술평균 | 표본 부족·비유한·≤0 → None | MA 레벨·추세·패턴 | `:134-150` |
| **Bollinger** | 일봉 | window **20**, `k=2.0`(모집단 std) | `mid=SMA20`, `upper/lower=mid±2σ` | 표본 부족 → None | BB 스퀴즈 | `:153-178` |

### 4-2. 스윙 피벗(모든 구조 판정의 뿌리) — `stockbot/structure/swings.py`

| 파라미터 | 값 | 의미 | 줄 |
|---|---|---|---|
| `atr_period` | 14 | 반전 임계용 ATR | `:37` |
| `reversal_min_pct` | **0.04** | 최소 반전폭 4% | `:38` |
| `reversal_atr_mult` | **2.0** | ATR 기반 반전폭 배수 | `:39` |
| `min_leg_bars` | **3** | 극점 이후 최소 경과 봉 수 | `:40` |

- 반전 임계 = `max(0.04, 2.0 × ATR14/close)` — **인과적**(해당 인덱스까지의 봉만 사용). `:43-51`
- 확정 규칙: 상승 중 `close ≤ 극고 × (1-임계)` 이고 `index-극고인덱스 ≥ 3` → **극고를 확정 스윙H**로 방출, 방향 반전. 하락은 대칭. `:101-128`
- **미확정 진행 중 leg 는 절대 방출 안 함**(look-ahead 차단). `:84`
- 피벗 거래량 강도 = 피벗봉 거래량 / 직전 **20봉** 평균(피벗 제외). `:54-75`
- 주봉 스윙은 같은 detector 에 `min_leg_bars=3`(주 단위)로 재사용. `producers/weekly_levels.py:41,115`
- 분봉(진입TF) 스윙은 `reversal_min_pct=0.015 · atr_mult=2.0 · min_leg_bars=5 · atr_period=14`. `specialists/intraday_signals.py:84-87`

### 4-3. 지지·저항 레벨 producer 6종 (+ 병합기)

| producer | 시간봉 | 봉 수·윈도우 | 산출식 | 임계 | 방출 키 | 파일:줄 |
|---|---|---|---|---|---|---|
| **주봉 스윙** `weekly_levels` | 주봉(일봉 집계, 진행 주 드롭) | 주봉 **≥20주** 필요 | 확정 주봉 스윙 중 현재가 아래 최고 low = support, 위 최저 high = resistance | `swing_n=3`, `min_weeks=20` | `weekly_support/weekly_resistance` | `producers/weekly_levels.py:41-42,79-123` |
| **이동평균** `ma_levels` | 일봉 | **5·20·60·120·224** 종가 SMA | 현재가 **아래 strict** 최근접 MA=support, **위 strict** 최근접=resistance(동가 제외) | 근접 게이트 `|price-MA| ≤ 2.0 × ATR14` | `ma_support/ma_resistance` | `producers/ma_levels.py:36,44-45,94-117` |
| **피보나치** `fibonacci_levels` | 일봉 | 최근 확정 스윙 low → 그 뒤 마지막 확정 high(임펄스) | 되돌림 = `high - span×r`, 확장 = `low + span×r` | 되돌림 **0.382/0.5/0.618**, 확장 **1.272/1.618**, 임펄스 진폭 `span ≥ 3.0×ATR14` | `fib_support/fib_resistance` | `producers/fibonacci_levels.py:38-39,46-48,78-134` |
| **빗각(추세선)** `trendline` | 일봉 | 최근 **120봉** 윈도우, 최소 20봉 | 동측 스윙 피벗 쌍 O(P²) 직선 → 터치·관통 평가 → as-of 투영(`x=n`) | 터치 tol `0.25×ATR14` · 최소 터치 **3** · 관통비율 ≤ **0.1** · 방향 정합(지지<현재가) | `trendline_support/trendline_resistance` (+ slope·touches·age 진단) | `stockbot/structure/trendline.py:59-63,114-186,189-229` |
| **매물대(VAP)** `overhead_supply` | 일봉 | 최근 **120일**(최소 60봉) | 각 봉 거래량을 `[low,high]` 에 균등 분배한 히스토그램 → 현재가 **위** 영역의 local-max peak | bin 폭 `max(0.5×ATR, price×0.005)` · peak = overhead 평균 bin 거래량×**1.5** · HEAVY = zone 강도 ≥ **0.15** ∧ 거리 ≤ **1.0 ATR** ∧ 기여 세션 ≥ **3** | `supply_zone_lo/hi/strength`, 태그 CLEAR/LIGHT/HEAVY | `producers/overhead_supply.py:44-52,139-187,191-273` |
| **거래량 Value Area** | 일봉 | 같은 120일 VAP | POC(최대 bin) 중심으로 총거래량 **70%** 포함 구간 | `value_area_fraction=0.70` | `vp_poc/vp_vah/vp_val` | `producers/overhead_supply.py:52,303+` |
| **수평 confluence** `level_confluence` | 일봉 | 입력 레벨 리스트 | 오름차순 greedy 클러스터 | tol = `0.5 × ATR` · confluence 인정 `count ≥ 2` | zone(lo,hi,center,count) | `producers/level_confluence.py:23-27,76-80` |
| **클러스터 프리미티브** | — | — | **첫값 기준** greedy(`key(x)-key(cluster[0]) ≤ tol`) — transitive drift 차단, zone 폭 ≤ tol 보장 | — | 위 둘 공유 SSOT | `stockbot/structure/cluster.py:27-43` |

### 4-4. 멀티TF 레벨 존 병합기 `build_level_map` — `stockbot/structure/level_map.py`

- 수집 대상 **25개 KeyLevels 필드**(`_collect`, `:206-243`): weekly 2 · daily_struct 6 · volume 5 · ma 2 · trendline 2 · pattern 1 · fib 2 · intraday 5.
- 소스계열별 TF 가중(prior): weekly **3.0** · daily_struct **2.0** · volume **2.0** · ma **1.5** · trendline **1.5** · pattern **1.5** · fib **1.0** · intraday **1.0**. `:43-50`
- 병합 tol = `0.5 × daily_ATR`(`merge_atr_mult`), ATR 없으면 tol=0(정확 동가만). `:52,490`
- **존 강도** = `Σ(멤버 가중) + 0.5 × (고유 소스계열 수 - 1)`. `:53,519-520`
- **center** = 가중평균 `Σ(price×weight)/Σweight`. `:509`
- 존 폭 하한 = `0.25 × ATR`(미만이면 중점 기준 대칭 확장). `:60,514-517`
- 존 TF = 멤버 중 최장 TF(W>D>1m). `:187,523`
- side = below / above / **at**(현재가 걸침). `:372-381`
- 터치 evidence(일봉 history 주입 시): `touch_count`(연속 터치 run=1 이벤트) · `age_bars`(존 내 최초 확정 스윙 기준) · `is_first_touch`. `:403-433`
- 정렬 = strength 내림차순, 동률은 center 오름차순. `:541`
- 별도 안내 레벨(존 아님): `hard_ceiling = limit_up_price`(KR ±30% 천장), `vi_static_up = prior_close × 1.10`(정적 VI 상방 트리거). `:68,462-467`
- 눌림 지지 선택: `nearest_support_zone_below`(hi 최대 = 가장 가까운 지지), `include_at=True` 면 걸친 존도 후보이되 **지지 계열 소스가 실재하는 존만**(`_SUPPORT_FAMILY_SOURCES`, `:197-200`). 진입 앵커 = `hi ≥ price` 면 현재가 즉시, 아니면 존 상단 대기(`zone_entry_price`, `:309-316`).

### 4-5. 추세·기울기 판정

| 지표 | 시간봉 | 봉 수 | 산출식 | 임계 | 파일:줄 |
|---|---|---|---|---|---|
| **종목 추세 3-state** | 일봉 | 최근 **200봉** 윈도우 | UPTREND = `close>MA50 ∧ close>MA200 ∧ MA50>MA200`; DOWNTREND = 전부 반대; 그 외 SIDEWAYS | MA **50/200** | `specialists/trend_state.py:33-37,47-80` |
| **Minervini Trend Template 7기준** | 일봉 | **252봉** 윈도우 | ①`close>MA150 ∧ close>MA200` ②`MA150>MA200` ③`MA200 > 22봉 전 MA200`(**MA200 기울기**) ④`MA50>MA150 ∧ MA50>MA200` ⑤`close>MA50` ⑥`52주 저점 대비 ≥ +30%` ⑦`52주 고점 대비 ≤ -25%` | 7/7=PASS, **≥5**=NEAR, 그 외 FAIL | `specialists/trend_template.py:54-63,138-164` |
| **추세선 기울기(빗각)** | 일봉 | 120봉 | 스윙 피벗 쌍 직선 `slope=(p_b-p_a)/(idx_b-idx_a)` 원/봉; 점수 = `touches / mean_dist(ATR정규화, floor 0.02) × recency`, `recency=(마지막터치+1)/n` | 터치≥3·관통≤10% | `structure/trendline.py:141-186` |
| **시장 레짐 추세(지수)** | 지수 일봉 | **≥264봉** | 5개 축 투표: `MA200 이격%`(±1.0) · `MA50/200 스프레드%`(±0.5) · **MA200 20봉 기울기%**(±0.5) · `63일 수익률%`(±3.0) · `Donchian60 위치`(0.66/0.34) → 합산 | `vote≥+3 ∧ ADX14≥20` = bull · `vote≤-3 ∧ ADX14≥20` = bear · 그 외 sideways | `market_data/market_regime.py:22-31,144-209` |
| **MTF(일/주) 합치** | 일봉+주봉 | 완전 주봉 **≥12주** | 일봉 MA20/MA50 + 주봉 MA10 + 주봉 종가 4주 전 대비 기울기 | `MTF_ALIGNED` 태그 | `specialists/weekly_bars.py:56-71` |

### 4-6. 시장 레짐 부가 축

| 축 | 기준 | 봉 수 | 산출식 | 임계 어휘 | 파일:줄 |
|---|---|---|---|---|---|
| 변동성 state | KOSPI/KOSDAQ 지수 일봉 | ≥61봉(퍼센타일은 ≥252 rv20 표본) | `rv20/rv60` = 로그수익 표준편차 × √252, ATR%14 | `panic` = rv_pct≥95 또는 (vov_z≥2 ∧ rv_pct≥75) · `elevated` = rv_pct≥75 또는 atr_pct≥80 · `calm` = rv_pct≤20 ∧ atr_pct≤30 · 그 외 normal. 퍼센타일 불가 시 KOSPI 절대값 `12/22/35%` fallback, **KOSDAQ 은 절대값 금지→None** | `market_regime.py:356-362,448-533` |
| composite regime | — | — | `f"{trend}_{vol}"` 라벨 | 게이트 아님(cohort 축) | `:534-545` |
| market posture | 지수 일봉 | ≥61봉 | 20일 수익률 ≤ **-10%** 또는 60일 고점 대비 ≤ **-15%** = 단기 급락; 20일 ≥ **+5%** ∧ MA20 위 = 단기 상승 | 표시 전용 | `:220-223` |
| kr_flow_state | 외인/기관 순매수 | 20일 | z-score | `|z| ≥ 1.0` | `:546-547` |
| 후보 레벨 레짐 부착 | — | — | regime engine 은 **점수화하지 않고** `KOSPI_REGIME_SOFT_WEIGHT` 감사 마커만 emit | family 무영향 | `signals/route/specialist_runner.py:156-176` |

### 4-7. 횡단면 상대강도·모멘텀

| 지표 | 시간봉 | 창 | 산출식 | 임계 | 소비자 | 파일:줄 |
|---|---|---|---|---|---|---|
| **RS Rating(IBD)** | 일봉 | **63/126/189/252** 거래일 | `score = 2×Q1 + Q2 + Q3 + Q4`(Qi = `close[-1]/close[-lb_i]-1`, base≤0→0) → 자기포함 percentile ×99, clamp[1,99] | leader ≥**80** · laggard ≤**20** · 표본 **<20종목이면 무랭크** | `RS_LEADER/RS_LAGGARD` 태그 + swing momentum family | `signals/factors/rs_rating.py:26-43,60-99` |
| **잔차 모멘텀(12-1)** | 일봉 | lookback **252**, skip **21**, β 창 **126**(rolling OLS) | 시장 β 제거 잔차 누적 → 횡단면 percentile | leader≥80 · laggard≤20 · 최소 잔차일 **60** · 최소 β 표본 20 · 표본 <20종목 무랭크 | `RESIDUAL_MOMENTUM_LEADER/LAGGARD` | `market_data/factor_momentum.py:129-147` |
| **역행 강도(하락일 파티션)** | 일봉 | 같은 252/21 창의 **지수 하락일만** | 하락일 잔차 누적 횡단면 | 최소 하락일 수 = env(`_DOWN_DAYS_MIN_PRIOR=20`) | `COUNTER_TREND_LEADER/LAGGARD` — 매트릭스 **행 아님**, 근거 오버레이 | `factor_momentum.py:73,129-147` · `strategies/matrix.py:281-322` |
| **동적 모멘텀** | 일봉 | lookback 252, skip 21, vol 창 **126** | 12-1 raw 모멘텀 / 실현변동성 타깃 스케일 | vol_target **0.12**, scale clamp [0.25, 4.0] | `DYNAMIC_MOMENTUM_*` | `factor_momentum.py:165-177` |
| **섹터 RS** | 일봉 | N일 수익률(KR 스캔 배선값은 provider 주입) | 섹터 시총가중 수익률 − 전체 시총가중 수익률 → 섹터 랭크 | 최소 멤버 **3**, 랭크 최소 섹터 **3**, 상위 **33%**=LEADING·하위 33%=LAGGING | `SECTOR_LEADING/LAGGING` 태그 + 섹터 percentile raw | `market_data/sector_rs.py:33-47` |

**섹터 RS 현재 상태(런타임)**: 2026-09-14 실후보 파일에 `SECTOR_LEADING` 태그가 실려 있음 — 생산자·소비자 모두 가동 확인.

### 4-8. 장중(분봉) 지표 — `stockbot/strategies/signals/specialists/intraday_signals.py`

| 지표 | 시간봉 | 창 | 산출식 | 임계 | 파일:줄 |
|---|---|---|---|---|---|
| **ORB(트리거 SSOT)** | 1분봉 | 오프닝 **09:00–09:05 (5분)** | range_high/low = 오프닝 구간 고/저 | 돌파 = 최신 연속체결 종가 > range_high | `signals/enrich/intraday.py:38(_ORB_RANGE_END_5M)`, `intraday_signals.py:152-236` |
| ORB 측정 레벨(15분) | 1분봉 | 09:00–09:15 | 같은 함수, `orb_range_end=09:15` | **트리거 미사용**, `orb_high_15m/orb_low_15m` 스탬프만 | `intraday_signals.py:71`, `enrich/intraday.py:207-210` |
| ORB 거래량 서지 | 1분봉 | 돌파 평가봉 직전 **14봉**(09:15 이후 연속세션만) | `최신봉 거래량 / 직전14봉 평균` | **≥2.0** | `intraday_signals.py:72-73,205-215` |
| ORB 거래대금 게이트 | 1분봉 | 정규장 전체 `Σ(close×volume)`(종가 단일가 포함) | — | **≥50억 원** | `intraday_signals.py:74,217-218` |
| ORB 진입권한 자격 | — | — | 마지막 연속체결가 ∈ `[range_low, range_high×1.035]` | **+3.5%**(watcher chase band 정합) | `enrich/intraday.py:43,201-206` |
| **VWAP(앵커 누적)** | 1분봉 | 정규장 시가~최신봉 | `TP=(H+L+C)/3`, `VWAP=Σ(TP×V)/ΣV` | Σvol=0 → None | `intraday_signals.py:335-393` |
| VWAP reclaim | 1분봉 | 동상 | 이전 어느 봉이 **그 시점 running VWAP 아래 종가** ∧ 최신 종가 > 최종 VWAP | strict below | `intraday_signals.py:369-385` |
| `vwap_dev_pct` | 1분봉 | — | `(close-vwap)/vwap×100` | — | `intraday_signals.py:386` |
| 모멘텀 추격 자격 | 1분봉 | 정규장 max(high) | `last_close ≥ session_high×(1-1.0%)` ∧ above_vwap | **1.0%** | `enrich/intraday.py:48,236-243` |
| 눌림 리테스트 자격 | 1분봉 | — | above_vwap ∧ **추격밴드 밖** ∧ reclaim 이력 없음 ∧ `vwap_dev_pct ≤ 2.0` | **2.0%** | `enrich/intraday.py:54,244-252` |
| 진입TF 구조 스탑 | 1분봉 | 정규장 전 구간 | 최신 종가 **아래** 확정 분봉 swing-low 중 **최고값** | 스윙 params(4-2) | `intraday_signals.py:245-283` |
| 프리마켓 저가 | 1분봉 | 08:00–09:00 | 최저가 | ⚠️ 현 provider 가 09:00부터만 fetch → **실측 None**(fail-soft) | `intraday_signals.py:285-320` |
| 세션 경과율(RVOL pace) | — | 390분(09:00–15:30) | 경과분/390, floor 0.05 | — | `intraday_signals.py:77-78,400+` |
| 호가 임밸런스 OBI | 호가 스냅샷 | 상위 **5레벨** | OFI/OBI | `|OBI| ≥ 0.3` → BID/ASK_HEAVY | `signals/flow_signals/order_book_imbalance.py:37-41` |
| 체결강도 | 분봉 | 최소 5봉 | 매수체결 비율 | 강매수 ≥**70**, 강매도 ≤**30** | `signals/flow_signals/execution_strength.py:34-39` |

### 4-9. 일봉 패턴·셋업 디텍터 전수 (파라미터 = `stockbot/strategies/signals/specialists/`)

| 엔진 | 윈도우(봉) | 핵심 판정 | 주요 임계 | 파일:줄 |
|---|---|---|---|---|
| VCP | base 130, 52주고 252(당일 제외), min_bars 253 | 수축 2~4회 단조 축소 + 거래량 고갈 | 최종 수축 깊이 ≤**10%**, 최종/최초 ≤**0.75**, dryup 비율 ≤**0.85**, pivot 근접 8% | `vcp.py:52-84` |
| 컵앤핸들 | base 150, MA 50/150, min_bars 151 | U자 컵 + 얕은 핸들 | 컵 깊이 **12~50%**, 컵 ≥15봉, 핸들 깊이 ≤**15%** ∧ 컵의 ≤**0.5**, 림 대칭 12%, pivot 근접 8% | `cup_handle.py:36-63` |
| 사각형 박스 | base 80, MA50 | 수평 레일 2터치+ | 레일 tol 4%, 박스 폭 **4~35%**, 돌파 확인 +0.5%, 근접 3% | `rectangle_breakout.py:51-76` |
| 상승삼각형 | base 130, MA 50/150 | 평평 상단 + 상승 저점 | 상단 tol 4%, 상단 기울기 ≤0.0012/봉, 지지 기울기 ≥0.0008/봉, 수렴비 ≥1.15, 확인 +0.5% | `ascending_triangle.py:50-88` |
| 하락삼각형(bearish) | base 130 | 평평 하단 + 하락 고점 | 바닥 tol 4%, 상단 기울기 ≤-0.0008/봉, 이탈 -0.5% | `descending_triangle.py:52-90` |
| 대칭삼각형 | base 90 | 고점↓ ∧ 저점↑ 수렴 | 폭 수축비 ≥**0.20**, 돌파 ±0.5%, 근접 3%; **상방 돌파만 grant** | `symmetrical_triangle.py:62-101` |
| 불 플래그 | pole 15 + flag 10, MA50, min_bars 60 | 강한 폴 후 좁은 평행 채널 | 폴 상승 ≥**15%** ∧ ≥**4 ATR**, 되돌림 ≤**50%**, 채널 폭 ≤12%, 기울기 [-0.03, +0.005]/봉, 평행 tol 2%, 근접 6% | `bull_flag.py:47-74` |
| 불 페넌트 | pole 15 + pennant 10 | 폴 후 수렴 삼각 | 상단 기울기 <-0.001, 하단 >+0.001, 폭 수축 ≥**0.30** | `bull_pennant.py:57-85` |
| 하락쐐기 | base 90 | 두 선 모두 하락·수렴 | 폭 수축비 ≥0.10, 돌파 +0.5%, 근접 3% | `falling_wedge.py:55-88` |
| 더블바텀 | base 130 | 두 유사 저점 + 넥라인 돌파 | 저점 tol **4%**, 중간 반등 **8~50%**, 선행 하락 ≥8%, 근접 8% | `double_bottom.py:47-71` |
| 트리플바텀 | base 180 | 세 유사 저점 | 저점 tol 4%, 중간 반등 6~50% | `triple_bottom.py:55-80` |
| 역헤드앤숄더 | base 160 | 좌/머리/우 + 넥라인 | 머리 깊이 ≥3%, 어깨 대칭 tol 6%, 넥라인 기울기 ≤2% | `inverse_head_shoulders.py:56-80` |
| 헤드앤숄더 탑(bearish) | base 160 | 대칭 반전 | 동일 임계 부호 반대 | `head_shoulders_top.py:60-84` |
| 더블탑(bearish) | base 130 | 두 유사 고점 + 넥라인 이탈 | 고점 tol 4%, 중간 하락 8~50% | `double_top.py:55-79` |
| 라운딩바텀 | base 120, 평활 SMA5 | 완만한 U(좌 하락·중 평탄·우 상승) | 좌 기울기 ≤-0.0008, 우 ≥+0.0008, 중 |기울기|≤0.0015, 곡률 ≥5e-6, 깊이 **12~50%**, 우측 회복 ≥50% | `rounding_bottom.py:51-98` |
| 아일랜드 바텀 | base 60 | 갭다운+갭업 고립 섬 | 섬 ≤5봉, 섬 레인지 ≤12%, 양 갭 ≥**2%**, 완성 후 ≤10봉 | `island_bottom.py:55-77` |
| 가격 채널 | base 90 | 평행 추세선 | 기울기 차 tol 0.004, 폭 드리프트 ≤0.35, 내부 봉 비율 ≥**0.70**, 폭 ≥2% | `price_channel.py:69-113` |
| 52주 신고가 돌파 | high 252(당일 제외), base 30, vol 20 | 신고가 돌파 + 타이트 베이스 + 거래량 | `close ≥ 52wH×0.99`, base CV <**6%**, vol 비 ≥**2.0** | `momentum.py:26-41` |
| 포켓 피벗 | ≥63봉, 하락 거래량 창 10, 모멘텀 63 | 매집 재개 | 3M 수익률 ≥**10%** | `momentum.py:38-41` |
| BB 스퀴즈 | BB 20/2.0, 폭 퍼센타일 창 **63**, min_bars 70 | 밴드폭 하위 10% → 돌파 | 폭 퍼센타일 ≤**10**, 표본 ≥30, vol 비 ≥**2.0** | `squeeze.py:43-57` |
| TTM 스퀴즈 | KC ATR14 ×**1.5**, min_bars 30 | BB⊂KC 해제 발화 | 모멘텀 ≥ mid 의 **0.5%** | `squeeze.py:52-57` |
| 거래대금 폭증 | 21봉, avg_vol 20 | 대금 급증 + 양봉 | 거래대금 ≥**100억**, 거래량 ≥**5×** 직전20평균 | `volume_surge.py:33-37` |
| 거래량 고갈 눌림 | 22봉, vol 20, high/chg 5 | 강한 상승 후 dry-up 얕은 눌림 | 5일 수익률 >**10%**, vrat ≤**0.7**, 눌림 **3~8%**, RSI14 **50~65**, MA20 위 | `volume_dryup.py:51-67` |
| QS 눌림 | 210봉, MA200/MA20, RSI5 | 되돌림 + 거래량 고갈 | RSI5 ≤**45**, 되돌림 ≤**0.67**, 눌림 거래량 < **0.6×**50일 평균 | `volume_dryup.py:180-196` |
| 52주고 풀백 | high 252, min_bars 253 | 신고가 후 얕은 되돌림 | 비율 **0.88~0.97**(swing band 는 0.90~0.95), RSI14 **50~60**, MA50/MA200 | `pullback.py:32-47` |
| 과매도 반전 | 210봉, MA200 | 상승추세 내 과매도 | RSI14 ≤**35**, RSI2 ≤**15**(또는 Connors RSI2 <10 ∧ close>MA200), 지지 창 60봉·근접 8%, 항복 거래량 ≥**1.5×** | `oversold.py:38-58` |
| 갭다운 리클레임 | 210봉, MA200 | 갭다운 후 장중 회복 | 갭 ≥**3%**, 종가가 레인지 상위 **60%**, vol ≥**2.0×** | `gapdown.py:29-35` |
| 갭업 지속 | 25봉 | 갭업 유지 마감 | 갭 **3~8%**, `(high-close)/high ≤1%`, vol ≥**5.0×** | `gapup_continuation.py:29-34` |
| 꼬리 반전(패닉) | 253봉 | 52주 저점 근처 급락 반전 | 당일 ≤**-5%**, vol ≥**2.0×**, RSI14 <**30**, `close > 52wL×1.05` | `tail_reversion.py:34-42` |
| Connors RSI | RSI2 + streak RSI2 + PR 100일 | 단기 과매도/과매수 | strong OS <**5**, OS <**15**, OB ≥85, strong OB ≥95 | `connors_rsi.py:70-82` |
| CRR(투매-반전-리클레임) | 리클레임 참조 20봉, avg_vol 20 | 하락추세 저점매수 | 리클레임 RVOL ≥**1.5**, 클라이맥스 RVOL ≥**2.5**, dry-up RVOL <**1.0**(3봉), RSI2 <**10**, 소프트 3중 ≥**2** | `crr.py:68-94` |
| 급등일-되돌림(MPL) | 급등 탐색 20봉, avg_vol 20 | donsan 3-tier 눌림 | 급등봉: 등락 ≥**15%** ∧ 대금 ≥**100억** ∧ 거래량 ≥**5×**. Tier: T1 **8~15%** · T2 **15~30%** · T3 **33~55%**. 지지 이평 T1=MA5(보조 MA3)·T2=MA20(보조 MA15), near = `|close-MA| ≤ 1.0×ATR14` | `momentum_pullback.py:50-76` |
| Wyckoff Spring | min 30, 레인지 20, 탐색 5 | 지지 거짓 이탈 후 복귀 | 이탈봉 거래량 ≥**1.5×**avg20, **2봉 내** 종가 복귀, Test 거래량 ≤**0.7×** | `wyckoff_spring.py:40-54` |
| Anchored VWAP | 고 앵커 **252**, 저 앵커 **20**, min 30 | 이벤트 앵커 VWAP 근접 | `|dev%| ≤ 2.0` = near | `anchored_vwap.py:45-51` |
| HTF 지지 존 | 일봉 스윙 + 주봉 스윙 | 긴 TF confluence 존 | 근접 = `zone_lo ≤ price ≤ zone_hi×1.05`, **주봉 swing-low 1개 이상 필수** | `htf_support.py:20,40-86` |
| 지지 존 상태 | 일봉 | break 2봉 연속, avg_vol 20 | hold / broken / reclaim | 이탈 버퍼 **0.5%**, reclaim 거래량 ≥**1.2×**, 종가 위치 ≥**0.45** | `htf_support.py:88-96` |
| 반전 확정 | 일봉 | 항복 5봉, avg_vol 20 | 반등봉 + 항복 거래량 | vrat ≥**2.0** | `reversal_confirmation.py:32-35` |
| 종가 강도 | 일봉 | 1봉 + ATR | 종가의 레인지 내 위치 | 강 ≥**0.70**, 약 ≤**0.30**, 레인지 확장 ≥**1.5×ATR** | `flow_signals/close_strength.py:31-36` |
| 상한가 거리 | 일봉 | 20봉 정합 검사 | `(상한가-price)/price` | NEAR ≤**5%**, FAR >**15%**, 그 사이 MID. 일일 제한 **±30%**, 비표준 감지 0.305 | `markets/kr/signals/limit_up.py:37-44` |

### 4-10. 수급·이벤트 enrich 신호

| 신호 | 창 | 판정 | 임계 | 파일:줄 |
|---|---|---|---|---|
| 수급 streak(외인/기관) | 일별 | 연속 순매수 | 최소 **3일**, 상한 5 | `flow_signals/supply_flow.py:46-55` |
| 공매도 | **5일** 누적 | 잔고 급감/급증 | 커버 **-30%**, 급증 **+30%** | `flow_signals/short_interest.py:53-63` |
| 신용잔고 | 일별 | 급감 | **-5%**, streak 상한 5 | `flow_signals/credit_balance.py:56-66` |
| 외국계 거래원 | 최근 **5행** | 순매수 우위 | 최소 표본 3, 우세도 ≥**0.6** | `flow_signals/foreign_member_trend.py:45-55` |
| 외국계 브로커 flow | — | 순매수 브로커 수 | ≥**2** | `flow_signals/broker_flow.py:58-65` |
| 뉴스 속도 | **3시간** 창 | 기사/시간 | ≥**5.0** = surge | `signals/event/news_velocity.py:32-35` |
| 테마 클러스터 | 당일 뉴스 토큰 | 키워드 클러스터 | 최소 **3종목**(`THEME_MIN_CLUSTER_SIZE`), 대장주 = 거래대금 **상위 2위 이내** | `market_data/market_context/theme_cluster.py:51-58,83-85` |
| 촉매 신선도 | — | 기사 나이 | ≤**23,400초**(6.5시간 = 1세션) | `candidate_ranker.py:311` · `entry/activation/conditions.py:115` |

---

## 5. 점수 통합 — family 8축과 실제 랭킹식

### 5-1. family 8축 (liquidity/volume/trend/level/event/regime/risk/playbook)

- 집계 규칙 = **family 별 MAX**(평균 아님), risk 만 측정됐을 때 `100-x` 로 반전, 이후 [0,100] clamp. `stockbot/strategies/ranking/family_score_aggregator.py:18-56`
- **⚠️ 현재 전 엔진이 `family_scores={}` 를 방출한다**(측정 전 점수 날조 금지 규율). `signals/route/specialist_runner.py:3-10,114-208` · 전 adapter grep 결과 비어있지 않은 `family_scores=` **0건**.
- 결과: 후보 파일의 8축이 **전부 0.0**. 2026-09-14 후보 1위 실측 `{"liquidity":0.0,...,"playbook":0.0}`.
- family 점수는 **랭킹에 쓰이지 않는다**(`candidate_ranker.py:5-9` 명시: "aggregate family_scores 는 여전히 랭킹 무소비"). 용도 = emit·미래 calibration.

### 5-2. 실제 랭킹식 (`selection_policy = "quality_scout_reliability_v2"`, `candidate_ranker.py:96`)

1. **raw_factors 수집** — 스페셜리스트 vote 의 `raw_factors` union + engine_votes 태그를 ordinal 로 환산. `:620-640`
2. **day 質**: `DAY_PROFILE = {vwap_dev_pct:1.0, orb_vol_ratio:1.0, buy_strength_pct:1.0}` 각 factor 를 횡단면 mid-rank percentile 로 정규화 후 available-weight 가중평균. `:122-126,641-646`
3. **swing 質**: family 2단 합성(family 내 available-mean → family 간 available-mean). 비단조 신호는 band/ordinal 스코어러 사용 — reversion band(Connors 5~15 half-open, pullback 0.90~0.95 closed) = 밴드 안 100·밖 **None(absent, 0 아님)**; categorical 은 equal-step ordinal; rs_rating 은 `((r-1)/98)×100` affine(재rank 금지). `ranking/swing_score.py:20-72` · `candidate_ranker.py:197-263,647`
4. **신뢰도 수축**: coverage 만큼 중립 50 으로 shrink. `:650-667`
5. **결합**: `scout_score` 와 `quality`(day·swing available-mean)를 각각 **횡단면 rank pct** 로 바꾼 뒤 **available-mean(등가중)** → `context_score`. 質 결측이면 scout rank 단독, 표본 부족이면 scout raw fallback. `:668-683`
6. **정렬**: `(-context_score, symbol)` → `rank = 1..N`. `:508-511`
7. **family 균형 재배치**: intraday/swing/event 3 family 에 대해 `(family score + context_score)/2` 최대값으로 상위 재배열(rank 숫자는 재작성하지 않음). `:516-567`
8. 정규화 규율: 횡단면 표본 **<30 종목**이면 rank None, zero-dispersion 도 None; profile coverage <**0.60** 이면 None. `ranking/factor_normalize.py:19-20,40-44,76`

실측(2026-09-14 1위): `context_score 99.67 · intraday_potential_score 97.48 · swing_context_score 97.22`.

### 5-3. 후보 등급 A/B/C — 4축 confluence (`stockbot/shared/quant/candidate_grade.py`)

| 축 | 적중 조건 | 결측(= 못 쟀다) 조건 |
|---|---|---|
| `SCREENER_HIT` | 15종 SCREENER 태그 중 1개 이상 | `screener_tags=None`(그 시장에 검색식 층 없음 = US) |
| `CANDIDATE_TYPES` | `len(candidate_types) ≥ 3` | 없음 |
| `SUPPORT_CONFLUENCE` | `support_zone_count ≥ 2` | zone 자체 미산출 → None |
| `LEADERSHIP` | 리더 태그(KR: `RS_LEADER`/`COUNTER_TREND_LEADER`) 보유 | 횡단면 rating 미측정 |

- 컷 = **절대 적중 축 수**: A ≥**3**, B ≥**2**, 그 외 C (env `CANDIDATE_GRADE_A_MIN_AXES`/`_B_MIN_AXES`). `:66-67,85-89`
- 결측은 0 으로 강등하지 않고 `axes_missing` 에 기록 → 커버리지로 정규화하지 않는다. `:31-41,114-127`
- **가중 0**: 랭킹·사이징·진입 게이트에 들어가지 않음. 측정 계약 동결 = `GradeMeasurementContract`(rank_ic_spearman · horizon 21일 · NEXT_OPEN_TO_CLOSE · 월 단위 · 최소 12관측 · |t|≥2.0). 실측 확인.
- 실측(2026-09-14 1위): `grade B · axes_hit=[CANDIDATE_TYPES, SUPPORT_CONFLUENCE] · axes_missing=[LEADERSHIP] · basis=UNMEASURED_PRIOR`.

### 5-4. 검색식(SCREENER) 15종 — AND 게이트 목록

`stockbot/strategies/ranking/screeners.py:216-305`. 각 검색식 = **이름 붙은 게이트의 순서 있는 AND**, 첫 실패 게이트가 `SCREENER_*_DIED_AT_<게이트>` 태그로 후보에 각인된다(실측 확인).

| 태그 | 게이트(AND 순서) | 숫자 임계 |
|---|---|---|
| `SCREENER_SWING_QUALITY` | TREND_UPTREND ∧ SUPPORT_CONFLUENCE ∧ VOLUME_DRYUP_PULLBACK ∧ FUND_QUALITY_STRONG ∧ REVERSAL_CONFIRMED ∧ RS_LEADER | — |
| `SCREENER_SEPA_STAGE2` | TREND_TEMPLATE_PASS ∧ RS_LEADER | 7/7 + RS≥80 |
| `SCREENER_MEGA_MULTIDAY` | TEMPLATE_PASS ∧ BASE_BREAKOUT(VCP∨52W) ∧ VOLUME_SUPPORT(dryup∨money surge) ∧ RS_LEADER ∧ OVERHEAD_NOT_HEAVY ∧ UPSIDE_ROOM(LIMIT_UP FAR∨MID) | — |
| `..._NEAR` | 위와 동일, 상방게이트에 NEAR 허용 | — |
| `..._TEMPLATE_NEAR` | 위와 동일, 추세게이트에 TEMPLATE_NEAR 허용 | — |
| `SCREENER_PULLBACK_MOMENTUM_LEADER` | (MPL_T1∨T2∨T3) ∧ (RS_LEADER∨THEME_LEADER_CANDIDATE) | — |
| `SCREENER_SUPPLY_LEADER` | SUPPLY_STREAK ∧ (RS_LEADER∨SUPPLY_ACCEL) | — |
| `SCREENER_SHORT_SQUEEZE_SETUP` | SHORT_COVER ∧ (CLOSE_STRONG∨VOLUME_MONEY_SURGE) | — |
| `SCREENER_EARNINGS_SURPRISE_DRIFT` | SUE_PREMIUM ∧ (TREND_UPTREND∨RS_LEADER) | — |
| `SCREENER_52W_HIGH_LEADER` | MOMENTUM_52W ∧ RS_LEADER ∧ OVERHEAD_NOT_HEAVY | — |
| `SCREENER_SECTOR_ROTATION_LEADER` | SECTOR_LEADING ∧ RS_LEADER | — |
| `SCREENER_THEME_LEADER` | THEME_CLUSTER_MEMBER ∧ THEME_LEADER_CANDIDATE ∧ TURNOVER_FLOOR ∧ NOT LIMIT_UP_NEAR | 거래대금 ≥**50억** |
| `SCREENER_DAY_SCALP_VOLATILITY` | RVOL_MIN ∧ TURNOVER_FLOOR ∧ ATR_PCT_MIN ∧ CLOSE_STRONG | RVOL ≥**2.0**, 거래대금 ≥**300억**, `ATR14/close ≥ 3%` |
| `SCREENER_LIMIT_UP_IMMINENT` | VOLUME_MONEY_SURGE ∧ CLOSE_STRONG ∧ OVERHEAD_NOT_HEAVY ∧ (LIMIT_UP NEAR∨MID) ∧ MCAP_CAP | 시총 ≤**2조** |
| `SCREENER_CLOSE_BET_WHIPLASH` | OHLC_USABLE ∧ GAP_DOWN_OPEN ∧ MIDPOINT_RECLAIM ∧ BULL_CANDLE ∧ TURNOVER_FLOOR | 거래대금 ≥**50억** |

임계 dataclass = `ScreenerThresholds`(`:126-135`), RVOL 상수 `:116`.

### 5-5. 접근 성격 라우터(돌파 vs 유지) — `stockbot/strategies/ranking/approach_router.py:82-104`

4축 이진 증거: ①거래량 `rvol≥2.0`→돌파 / `≤0.8`→유지 ②매물대 CLEAR→돌파 / HEAVY→유지 ③호가 BID_HEAVY→돌파 / ASK_HEAVY→유지 ④체결강도 `≥60`→돌파 / `≤40`→유지. 돌파축 ≥**2** ∧ 유지축 <2 = `BREAK_LEAN`, 반대 = `HOLD_LEAN`, 둘 다 강함 = `CONFLICT`(선별 deny), 그 외 `NEUTRAL`. env `W3_5_*` 로 조정. 실측 1위 = `BREAK_LEAN`.

---

## 6. 2단 라벨 — 스캔 전략 ↔ 진입 전략 매트릭스

### 6-1. 1차 라벨(scan_strategy) 도출 우선순위 — `stockbot/strategies/labels.py:59-89`

① `SCREENER_*` cohort(SCREENER_TAGS 선언 순 tie-break) → ② specialist DETECTED 태그 → playbook(`PLAYBOOK_ORDER` 순) → ③ `candidate_type[0]` fallback(①②가 전무할 때만). primary = 결과 tuple 의 `[0]`.

### 6-2. 매트릭스 구조 — `stockbot/strategies/matrix.py:188-208`

행 키 = 34개 소스 중 충돌 dedup 후 **총 32행**: playbook 11행(진입권한 identity 부여) + SCREENER 15행(부여 0, provenance) + candidate_type 6행(동명 충돌 `INTRADAY_ORB`·`SWING_BREAKOUT` 제외, 부여 0).

**2차 라벨 어휘(EntryStrategyLabel, 7종)** — `labels.py:26-40`:
`SUPPORT_WAIT`(지지선/지지존 터치 대기) · `BREAKOUT_WAIT`(돌파 트리거 대기) · `VWAP_RECLAIM_WAIT` · `RETEST_WAIT` · `REVERSAL_CONFIRM_WAIT` · `IMMEDIATE`(즉시 진입) · `TRENDLINE_WAIT`(빗각 터치 대기).

**playbook 11행** (entry 라벨은 `archetype`/override 파생, `labels.py:95-106`; archetype 은 `strategy_spec.py:236-432`):

| playbook | 전략 id | archetype | 2차 라벨 | 트리거 체인 | activation 요구 | 스톱 소스 | EOD 강제청산 |
|---|---|---|---|---|---|---|---|
| `INTRADAY_ORB` | S01_orb | BREAKOUT | BREAKOUT_WAIT | `orb_high` | orb_hold, rvol_confirm | `orb_low` | ✅ 15:19 |
| `INTRADAY_VWAP_RECLAIM` | S02_vwap_reclaim | RECLAIM | VWAP_RECLAIM_WAIT | `snapshot.vwap`→`key_levels.vwap` | vwap_control | `vwap` | ✅ |
| `INTRADAY_PULLBACK_RETEST` | S03d_pullback_day | PULLBACK | **RETEST_WAIT**(override) | `support` | level_respect | `support_zone_lo` | ✅ |
| `INTRADAY_MOMENTUM_CHASE` | S05_momentum_chase | BREAKOUT | BREAKOUT_WAIT | `prior_high` | vwap_control, rvol_confirm | `prior_high` | ✅ |
| `SWING_BREAKOUT` | S04_swing_breakout | BREAKOUT | BREAKOUT_WAIT | `resistance`→`prior_high` | level_respect, rvol_confirm | `resistance` | ✗ |
| `SWING_PULLBACK_BUY` | S03s_pullback_swing | PULLBACK | SUPPORT_WAIT | `support` | level_respect | `support_zone_lo` | ✗ |
| `VALUE_PULLBACK_BUY` | S09_crr_dip_buy | PULLBACK | **REVERSAL_CONFIRM_WAIT**(override) | `support` | — | `support_zone_lo` | ✗ |
| `SWING_TREND_FOLLOW` | S06_trend_follow | PULLBACK | SUPPORT_WAIT | — | — | `support`(급등봉 저가) | ✗ |
| `WYCKOFF_SPRING` | S10_wyckoff_spring | PULLBACK | **REVERSAL_CONFIRM_WAIT**(override) | `support` | — | `support_zone_lo` | ✗ |
| `EVENT_GAP_FILL` | S07_gap_fill | PULLBACK | SUPPORT_WAIT | `premarket_low`→`support` | — | `support` | ✗ |
| `EVENT_CONTINUATION` | S08_event_continuation | BREAKOUT | BREAKOUT_WAIT | `resistance`→`prior_high` | catalyst_confirm, rvol_confirm | `resistance` | ✗ |

**SCREENER 15행 → 2차 라벨 시드** (`matrix.py:147-176`, 전부 `granted_playbooks=()`):

| SCREENER | 2차 라벨 |
|---|---|
| SWING_QUALITY · PULLBACK_MOMENTUM_LEADER · SUPPLY_LEADER · EARNINGS_SURPRISE_DRIFT | **SUPPORT_WAIT** |
| SEPA_STAGE2 · MEGA_MULTIDAY · MEGA_MULTIDAY_NEAR · MEGA_MULTIDAY_TEMPLATE_NEAR · THEME_LEADER · LIMIT_UP_IMMINENT · SHORT_SQUEEZE_SETUP · 52W_HIGH_LEADER · SECTOR_ROTATION_LEADER | **BREAKOUT_WAIT** |
| DAY_SCALP_VOLATILITY · CLOSE_BET_WHIPLASH | **IMMEDIATE** |

**candidate_type 6행 → 대표 playbook 파생**(`matrix.py:133-142`): `INTRADAY_VWAP→INTRADAY_VWAP_RECLAIM` · `INTRADAY_MOMENTUM→INTRADAY_MOMENTUM_CHASE` · `SWING_PULLBACK→SWING_PULLBACK_BUY` · `SWING_TREND→SWING_TREND_FOLLOW` · `GAP_FOLLOW→EVENT_GAP_FILL` · `EVENT_DRIVEN→EVENT_CONTINUATION`.

- `TRENDLINE_WAIT` 는 매트릭스가 직접 내지 않고, 랭커 후단 `_refine_entry_strategy_trendline`(`candidate_ranker.py:454-484`)이 **추세선이 최근접 지지인 SUPPORT_WAIT/None 후보만** 정밀화해 발급한다.
- 정합 판정 4분류: `granted`/`provenance`/`mismatch`/`unknown` — 판정일 뿐 차단 아님(`matrix.py:396-425`).
- 리더십 근거 오버레이(`COUNTER_TREND_LEADER/LAGGARD`)는 **행이 아니라 문자열 근거**이며 import-time 에 "근거 태그 ∩ 매트릭스 키 = ∅" 를 강제한다(`matrix.py:325-349`).

---

## 7. 진입 활성화(참고 지표의 최종 소비 지점)

| 조건 | 산출식·임계 | 파일:줄 |
|---|---|---|
| `rvol_confirm` | 정규화 RVOL 퍼센타일 밴드: high **65p**, low **45p**, 창 **200**세션, 최소 표본 20; 표본 부족 시 fallback high **1.5**/low **1.2**, floor 1.2/1.0 | `stockbot/entry/activation/rvol_band.py:92-104` |
| `spread_ok` | 스프레드 bps 상한 fallback **25.0** | `entry/activation/conditions.py:70` |
| `vwap_control` | VWAP 과확장 캡 fallback **22.0%** | `conditions.py:77` |
| `level_respect` | 지지 tol **1.0%**, 돌파 버퍼 **0.1%** | `conditions.py:96-97` |
| `orb_hold` | ORB tol **0.0%** | `conditions.py:104` |
| `catalyst_confirm` | 촉매 나이 ≤ **23,400초** | `conditions.py:115` |
| 섹터 정합 | 통과 점수 **7.0** | `conditions.py:82` |

---

## 8. CORE(장기 편입) 스크린 — 스캔 랭킹과 분리된 별 계층

`stockbot/strategies/ranking/core_screen.py`

| 항목 | 값 | 줄 |
|---|---|---|
| 모멘텀 창 | **12-7 중간 모멘텀**(t-252 ~ t-147), 앵커 허용 오차 5일, 최소 80봉 | `:197-200` |
| 유동성 창 | 60거래일 거래대금 중앙값, 최소 30봉 | `:201-202` |
| percentile 기준 | 산업(중분류) 내 최소 **10종목**, 전시장 최소 30 | `:203-204` |
| 설계 가중 | 퀄리티 0.35 · 밸류 0.35 · 모멘텀 0.20 · 투자(자산성장 역) 0.10 → **투자 축 부재로 실가중 합 0.90** | `:20-38` |
| 상위 표시 | top_n **50** | `:206` |
| 경계 | **스캔 랭킹·family_scores·raw_factors 어디에도 주입 금지**(테스트로 import 금지 잠금) | `:14-22` |

---

## 9. US 차이 (같은 항목의 다른 값만)

| 항목 | KR | US | 파일:줄 |
|---|---|---|---|
| 유니버스 하드컷 | 시총 1,000억 ∧ 거래대금 50억(월별 재교정 28.07억) | 구조 컷만: **ETF 제외 · Test Issue 제외**(시총 컷 없음) | `markets/us/sources/nasdaq_universe.py:69-75` |
| 유동성 게이트 | 일 거래대금 절대값 | `close ≥ $1.0` ∧ **ADV20(close×volume) ≥ $10M** | `market_data/us_gates.py:106-128` · `strategies/us_scan.py:149-150` · `app/us_scan_runner.py:112-113` |
| 데이터 품질 | corrupt/stale 병렬 수집, 날짜 정확 일치 | 완료봉 look-ahead 컷 + 무결성 + **최신 완료세션 일치** + 최소 **21봉** + 중간 구멍(세션 갭 >5+4일) 거부 | `us_gates.py:48-96` · `us_scan.py:121` |
| 스카우트 | RVOL 0.5 + 레벨근접 0.5 | **6신호 횡단면 percentile 가중평균**: momentum_12_1(252/skip21, 위험조정) w=**2.0** · vol_126(역순) w=**2.0** · rvol_20 w=1.0 · high_52w_prox w=1.0 · sector_rs w=1.0 · eod_continuation w=0.5 · liquidity w=0.5 · intraday w=**0.0** | `strategies/us_scout.py:47-76` |
| 결측 처리 | available-weight 재정규화(coverage 0.60 게이트) | 결측 = 분자·분모 동시 제외(neutral omission), 페널티 없음 | `us_scout.py:18-23` |
| 후보 유형 임계 | rvol 5/2/1.5, gap 1%, vwap 0.5% | trend percentile ≥**70** → SWING_TREND · 52w 근접 ≥**0.95** → SWING_BREAKOUT · 완료세션 RVOL ≥**2.0** ∧ 종가수익률 ≥**2.0%** → EVENT_DRIVEN · 분리컷 `|수익률| ≥ 40%` = 기업행위 의심 제외 | `us_scout.py:72-76` |
| 장중 임계 | ORB 5분·추격 1.0%·눌림 2.0% | 갭업 **2.0%** · 갭유지 버퍼 1.0% · 시가대비 모멘텀 **2.0%** · 투영 RVOL **2.0** · 세션고가 근접 **1.0%** | `strategies/us_intraday.py:56-64` |
| 폭(top_n) | SCAN_TOP_N 60 | top_n **25** · swing 20 · event 5 · 분봉 prior 상위 **10** → 실제 분봉 5 · 팩터 횡단면 **500**(ADV 상위) · 팩터 이력 **700 캘린더일** | `us_scan.py:141-167` |
| 섹터 RS 지평 | provider 주입 | **21세션**(≈1개월) | `us_scan.py:154-156` |
| 검색식 층 | SCREENER 15종 | **없음** → 등급 `SCREENER_HIT` 축 구조적 결측 | `shared/quant/candidate_grade.py:14-16,36-41` |
| 리더 태그 | `RS_LEADER`/`COUNTER_TREND_LEADER` | `RESIDUAL_MOMENTUM_LEADER`/`COUNTER_TREND_LEADER`(RS rating 생산자 부재) | `candidate_grade.py:16-19` |
| 전략 카탈로그 | 11 playbook × StrategySpec | **시드 4종**(별 레지스트리, playbook 어휘만 공유): US-S01_GAP_CONTINUATION(leg1 0.1R1·leg2 0.4R1·stop 0.2R1·target 2.0R·time 2세션·DAY) · US-S04_VOLUME_SURGE(0.15/0.35/0.2/2.0R/2세션·DAY) · US-S02_52W_HIGH_PULLBACK(0.25/0.5/0.3/2.5R/8세션·SWING·**대기 허용**) · US-S05_EVENT_CONTINUATION(0.15/0.5/0.3/2.0R/4세션·SWING) | `strategies/us_catalog.py:187-346` |
| EOD 강제청산 | S01/S02/S03d/S05 = 15:19 하드컷 | **없음**(DAY = "≤2세션 초단기", 오버나이트 가능) | `us_catalog.py:196-201` |
| CORE 슬리브 | 스캐너는 DAY/SWING 만 emit | 시드는 DAY/SWING 만 선언 가능, CORE 는 별 원장(`us_core_book`) | `us_catalog.py:55-66` |
| 스윙 레벨 | level_map 25필드 병합 | `nearest_swing_levels`(공용 커널) 사용 | `us_scan.py:114` → `structure/swings.py:132-139` |

---

## 10. 코드에 없어 설명 불가한 것 (부재 — 근거 포함)

1. **family 8축 실점수**: 전 엔진이 `family_scores={}` 를 emit → 후보 파일의 8축이 전부 0.0. "family 별 대표 점수"는 **선언만 있고 생산자가 없다**. 근거: `specialist_runner.py:3-10,114-208`, adapter 전수 grep 결과 비어있지 않은 `family_scores=` 0건, 실후보 파일 실측. → 지도에서 "8축 점수로 순위를 매긴다"고 쓰면 오설명.
2. **스카우트의 "뉴스 존재" 축**: `run_scout` 는 RVOL·레벨근접 2축뿐(`cheap_scout_runner.py:38-54`). 뉴스는 enrich 계층(`news_velocity`)에서 상위 후보에만 붙는다. `ARCHITECTURE.md` 의 SCOUT 설명(ATR·뉴스 존재 포함)은 코드와 불일치.
3. **프리마켓 저가(`premarket_low`) 생산자**: detector 는 있으나 현 분봉 provider 가 09:00부터만 fetch → 실값 None(fail-soft). `intraday_signals.py:285-300` 주석이 명시.
4. **LEVELMAP_* env 로더**: `LevelMapParams` 는 env 노출을 의도했으나 **배선하지 않았다**(트레이더 경로 소비자 0 = dead config). 현재 dataclass 기본값이 SSOT. `structure/level_map.py:75-81`.
5. **TrendlineParams env**: `TRENDLINE_TOUCH_TOL_ATR_MULT`/`TRENDLINE_LOOKBACK_BARS` 가 SSOT로 선언돼 있으나 **스캐너 경로는 Settings 미전파** → 현재 default 가 실효값. `structure/trendline.py:54-57`.
6. **type-routed stage-2 엔진**(momentum/orb/vwap/gap/swing/event 전용 스페셜리스트): 스텁 상태로 **라우팅하지 않는다**(NOT_IMPLEMENTED 노이즈 차단). `engine_router.py:9-13`.
7. **NXT 프리/애프터 스캔 프로파일**: 데이터는 있으나 신호 펀넬 미배선 → `runnable=False`. NXT 프리 분봉은 probe 조차 안 됨. `scan_profile.py:115-130`.
8. **US 검색식(SCREENER) 층·US RS rating 생산자**: 부재(등급 축 결측으로 정직 각인). `candidate_grade.py:14-19,36-41`.
9. **라운드넘버 레벨**: 근거 약함으로 **미구현**(명시 처분). `level_map.py:66-67`.
10. **`stop_source` 가 겹칠 때의 대체 구조(`base_low`)**: 어휘는 선언됐으나 해석 지점은 `trade_plan.resolve_structure_stop_floor` 단일 — 스캔 단계 산출물 아님. `strategy_spec.py:100-102`.

---

## 11. 미확인 (이번 조사 범위에서 확인 못 함)

1. **KR 유동성 하한 재교정이 지금 러너에서 실제로 소비되는지**: 원장 파일(2026-09-06 생성)과 산출 코드는 확인했으나, 스캔 프로세스가 `filter_universe` 에 원장값을 주입하는 런타임 경로(호출 인자)를 끝까지 추적하지 않았다 — `filter_universe` 기본 인자는 여전히 고정 50억이다(`universe_filter.py:35-36`). **호출부 실인자 미확인**.
2. **`DAY_PROFILE` 3개 factor(`vwap_dev_pct`·`orb_vol_ratio`·`buy_strength_pct`)의 실제 채움률**: raw_factors 생산자 배선은 확인했으나 일자별 커버리지(횡단면 30종목 최소 표본 충족 여부)를 실데이터로 세지 않았다.
3. **`overhead_supply` value area(VAH/VAL) 산출 함수 본문**: 파라미터(0.70)와 시그니처만 확인, `compute_value_area` 내부 루프는 미독(`producers/overhead_supply.py:303+`).
4. **`breadth_internals`·`event_windows`·`market_context/breadth` 모듈**: 스캔 펀넬의 어느 단계가 소비하는지 추적하지 않음(범위 밖으로 남김).
5. **US 러너의 env 실적용값**: `us_scan_runner.py` 기본값만 읽었고 `env/` 파일의 실제 오버라이드는 읽지 않았다(비밀 파일 접근 금지 규율).
6. **엔진 토글 `SCAN_DISABLED_ENGINES` 의 현재 운영값**: 코드 경로만 확인, 실 env 미확인.
7. **`scan_orchestrator.py` 내부 1,961줄 중 미독 구간**: 시나리오 enqueue·watchlist curation·EOD 마크 등 후단 로직은 지표 산출과 무관 판단으로 건너뜀.
