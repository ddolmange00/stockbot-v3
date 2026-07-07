# 외부 리서치 — 전문 트레이더 방식 4축 (2026-07-07, opus 4기 다출처 조사·verbatim 박제)

> 발주: 대표님 /loop 지시(ATR 고정 폐기·차트 구조 기반·동적 진입/관리). 종합·채택은 plan/02_dynamic_trading_program.md.

---

# [E1_멀티TF지지저항]

충분한 다출처 조사가 완료됐습니다. 강도 스코어링의 정확한 수식은 상용 지표들이 비공개이므로, 합의된 구성요소(터치 횟수·최근성 decay·거래량·근접도)를 종합해 구현 가능한 스펙으로 정리하고, 불확실한 부분은 명시하겠습니다. 최종 종합을 작성합니다.

---

**Role/goal**: 외부 자료조사원(analyst). "전문 트레이더의 멀티TF 지지/저항 산출법"을 V3 봇이 코드화할 수 있는 스펙(입력→계산규칙→파라미터→예외)으로 정리. 코드 미수정.

**Inspected scope**: WebSearch/WebFetch 9회 fan-out(swing/fractal 정의·S/R 강도 스코어링·Volume Profile·MTF confluence·Anchored VWAP·Fibonacci·한국 이평선·pivot/HTF 우선·Value Area 알고리즘·호가단위/VI·round number). 출처 정독. 코드 grep 없음(외부 조사 과업).

**Files changed**: none

---

# 멀티 TF 지지·저항 산출 스펙 (V3 구현용)

> **불확실성 표기 규칙**: `[합의]`=다출처 일치 · `[관행]`=업계 표준이나 값 편차 존재 · `[unverified-exact]`=상용 지표가 수식 비공개라 구성요소만 합의, 정확한 가중치는 봇이 정하고 forward 튜닝 대상. 하드코딩 수치 단독 결정 금지(원칙 G) — 아래 값은 문헌 prior이며 shadow forward 보정 대상.

---

## 1. 스윙 하이/로우 (구조 레벨의 원자 단위)

**①정의**: 스윙 하이 = 좌우 N봉보다 고가가 높은 중심봉. 스윙 로우 = 좌우 N봉보다 저가가 낮은 중심봉.

**②계산 규칙 (파라미터 합의값)**:
```
is_swing_high(i, N) = high[i] > high[i-k] AND high[i] > high[i+k]  for all k in 1..N
is_swing_low(i, N)  = low[i]  < low[i-k]  AND low[i]  < low[i+k]   for all k in 1..N
```
- **N 합의값 `[합의]`**:
  - 표준/기본 = **N=5** (좌5·우5, 10봉 윈도우) — TradingView/MT5 지표 기본값.
  - Bill Williams Fractal = **N=2** (좌2·우2, 5봉) — 가장 널리 인용되는 최소 정의.
  - 데이 트레이더(빠름) = N=3, 스윙 트레이더(강함) = N=7~10.
  - **원칙: N 클수록 스윙 수↓ 강도↑.** V3 권장 = **일봉 N=5, 주봉 N=3, 분봉(60m) N=3**.
- **look-ahead 주의 (봇 필수)**: 스윙은 우측 N봉이 마감돼야 **확정**된다 → 마지막 봉 기준 최근 N봉 내 스윙은 미확정. V3의 기존 `detect_swings(base[:-1])` 패턴(look-ahead 차단)과 정합 — 반드시 확정 스윙만 레벨화.

**③적용 조건**: 모든 레벨 소스의 기반. 스윙 로우 군집 = 지지, 스윙 하이 군집 = 저항.

**④실패 모드**: (a) N 너무 작으면 노이즈 스윙 남발 → 레벨 인플레이션. (b) 급등락 구간에서 우측 확정 지연 → 최신 반전점을 못 잡음. (c) 갭·상한가 봉이 단일봉 극값 → 고립 스윙(터치 1회, 강도 낮게 처리해야).

**⑤출처**: [TradingSim swing high guide](https://www.tradingsim.com/blog/swing-high) · [Linn Software Fractals](https://www.linnsoft.com/techind/fractals-swing-highs-swing-lows) · [ForexMT4 Swing indicator](https://forexmt4indicators.com/swing-high-swing-low-indicator-mt5/)

---

## 2. 타임프레임별 레벨 체계 + HTF 우선 규칙

**②계산 규칙**:
- 각 TF에서 **독립적으로** 스윙 기반 레벨 추출: 주봉 → 일봉 → 60m → 30m → 5m.
- V3 데이터 제약상 실제 산출 가능: **주봉(일봉 파생)·일봉·60m/30m 분봉(제한적)**. 5m·틱은 없음/제한 → 분봉은 가용 범위만.
- **TF별 lookback `[관행]`**: 주봉 ~2년(104봉), 일봉 ~250봉(1년), 60m ~최근 20일. (레벨은 "최근성"이 강도에 반영되므로 오래된 것도 두되 decay).

**HTF 우선 규칙 `[합의]`** — 실무 형태:
- 다수 지표가 **점수 가산**으로 구현: 같은 가격대가 상위 TF에서 나타나면 강도 큰 가중. "3개 TF 모두 등장 = score 3, 5+ = 예외적 강confluence" ([MTF Confluence 지표](https://grandalgo.com/indicators/mtf-confluence-key-levels)).
- **가중 권장 `[unverified-exact]`**: TF_weight = {주봉: 3.0, 일봉: 2.0, 60m: 1.3, 30m: 1.0, 5m: 0.7}. 상위 TF 레벨은 하위 TF 진입의 "상위 벽"으로 작동 → 진입 방향이 상위 TF 레벨을 정면으로 마주하면 감점(진입 억제), 등에 업으면 가점.

**④실패 모드**: TF마다 스윙 파라미터 동일 적용 시 분봉이 과다 레벨 생성 → confluence 병합 전 TF별 상위 M개(예: 각 TF 최대 8레벨)로 캡 필요.

**⑤출처**: [MTF S/R Confluence Enhanced (TradingView)](https://www.tradingview.com/script/nlnTaxjS-Multi-Timeframe-S-R-Confluence-Enhanced/) · [NinjaTrader intraday S/R](https://ninjatrader.com/futures/blogs/how-to-identify-intraday-support-and-resistance-levels-in-your-trading/) · [XS confluence guide](https://www.xs.com/en/blog/confluence-in-trading/)

---

## 3. 볼륨 기반 — Volume Profile (POC/VAH/VAL) 일봉 OHLCV 근사

> V3에 이미 `overhead_supply.py`(imputed VAP) 존재 — 아래는 그 방법론의 문헌 근거 + 정식 Value Area 알고리즘.

**②계산 규칙 (틱 없이 OHLCV로 근사)**:

**Step A — 가격 bin 생성**: 대상 구간(예: 최근 60~120 일봉)의 [min low, max high]를 **B개 bin**으로 분할. `[관행]` B = 24~50 (V3 매물대는 ATR bin 사용 중 — 정합).

**Step B — 봉별 볼륨을 가격대에 분배 `[합의]`**: 틱 없으므로 각 일봉의 volume을 [low, high]에 **uniform 분배**(각 봉이 지나간 가격 bin에 균등). 정교화 옵션: 삼각형/OHLC 가중.
- **매수/매도 분해(옵션) `[합의]`**: (a) *Up/Down Candle* = close≥open이면 100% 매수, 아니면 매도. (b) *Body Proportional* = |close−open| 비율로 분할.

**Step C — POC**: 누적 볼륨 최대 bin. `[합의]` 동률이면 range 중앙에 가까운 쪽(TPO 규칙 차용).

**Step D — Value Area(70%) 확장 `[합의, 정확 알고리즘]`**:
```
target = total_volume * 0.70
VA = {POC_bin};  running = vol[POC]
while running < target:
    up   = vol[bin 바로 위 2칸 합]   # 표준은 "위 2행" 묶음
    down = vol[bin 바로 아래 2칸 합]
    확장 방향 = argmax(up, down)     # 더 큰 쪽 2행을 VA에 편입
    running += 편입한 볼륨
VAH = VA 최상단 가격, VAL = VA 최하단 가격
```
- **HVN/LVN**: 평균 대비 높은 bin=HVN(강한 S/R·자석), 낮은 bin=LVN(빠르게 통과·gap 위험).

**③적용 조건**: POC·VAH·VAL·HVN = 강한 정적 레벨. 현재가 위쪽 HVN = "매물대 저항"(V3 overhead_supply와 동일 개념).

**④실패 모드**: (a) uniform 분배는 실제 체결분포와 다름 → POC 위치 오차. (b) 상한가/VI 정지 봉은 volume 왜곡 → 이상 bin. (c) 무상증자·액면분할 시 가격축 붕괴 → 수정주가 필요.

**⑤출처**: [MyPivots Value Area 계산](https://www.mypivots.com/dictionary/definition/40/calculating-market-profile-value-area) · [CQG MPVA](https://help.cqg.com/cqgic/25/Documents/marketprofilevalueareasmpva.htm) · [AlphaFlow Volume Profile guide](https://alphaflowtrader.com/volume-profile-trading-guide/) · 매수/매도 분해 = [Volume Profile S/R Matrix (TradingView)](https://www.tradingview.com/script/p9qM6rTh-Volume-Profile-Support-Resistance-Matrix-HexaTrades/)

---

## 4. 동적 S/R — 이동평균 + Anchored VWAP

**이동평균 `[관행, 한국 시장]`**:
- **한국 HTS 기본 = 5·20·60·120일선** (전 증권사 공통 default). 추가: 3·10·224(또는 240)·448(480)일선.
- 구간 의미: **≤20 단기, ~60 중기, ≥120 장기**. 224일선(≈1년 영업일) = 장기 대세 지지선으로 실무 사용.
- 눌림목 매수 관행: 상승 정배열에서 **20일선 되돌림 지지**를 매수 자리로. 5→20 상향돌파=중기 상승, 20→120 상향돌파=대세 상승.
- **주의 `[상충]`**: 일부 실전 트레이더는 이평선 매매를 "현혹적, 실이 많다"며 배제 → 이평선은 **단독 트리거 아님, confluence 가점 소스**로만.

**Anchored VWAP `[합의]`**:
- **누적식** (표준 VWAP과 동일, 앵커봉부터 누적):
```
typical_price[t] = (high[t] + low[t] + close[t]) / 3
AVWAP[t] = Σ(typical_price[k] * volume[k]) / Σ(volume[k])   for k = anchor..t
```
- **앵커 3대 신뢰 지점 `[합의]`**: ① 스윙 고점/저점 ② 실적발표(earnings)·주요 뉴스 ③ 갭업/갭다운(기관 포지션 전환). 추가: 연초, 추세 시작점.
- **트레이딩 규칙**: 가격이 AVWAP 위=매수자 우위, 아래=매도자 우위. 상승 중 AVWAP 되돌림=매수 기회. 여러 앵커 AVWAP이 수렴=강한 S/R 존.
- **V3 정합**: 기존 `anchored_vwap` specialist와 동일 축 — 앵커 규칙만 위로 표준화 권장.

**③적용 조건**: 이평선·AVWAP은 **매 봉 값이 변하는 동적 레벨** → 정적 스윙/VP 레벨과 별도 레이어로 confluence에 합산.

**④실패 모드**: 이평선은 횡보장에서 whipsaw. AVWAP은 앵커 선택에 민감(잘못된 앵커=무의미 선). 거래량 결측/상한가 봉이 AVWAP 왜곡.

**⑤출처**: [삼성증권 이평선 강의노트](https://www.samsungpop.com/amode/upload/trading/study/tech_lec2.pdf) · [나무위키 이동평균선](https://namu.wiki/w/%EC%9D%B4%EB%8F%99%ED%8F%89%EA%B7%A0%EC%84%A0) · [StockCharts Anchored VWAP](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/anchored-vwap) · [TrendSpider AVWAP](https://trendspider.com/learning-center/anchored-vwap-trading-strategies/)

---

## 5. 피보나치 되돌림 / 확장

**②계산 규칙**:
- **되돌림 레벨 `[합의]`**: 신뢰 3레벨 = **38.2% · 50% · 61.8%** (50%는 엄밀히 피보나치 아니나 관행 포함). 보조 = 23.6%, 78.6%.
- **스윙 선택 규칙 `[합의]`**: 상승추세 → 최저 스윙로우(시작) → 최고 스윙하이(끝)에 도구 부착 → 되돌림 지지 예측. 하락추세 → 반대. **"가장 최근의 명확한 임펄스 스윙"** 을 선택(§1 확정 스윙 사용).
- **확장 레벨 `[합의]`**: **127.2% · 161.8%** (목표가). 되돌림 끝에서 다음 임펄스 크기 추정 → 익절 목표로.
- 가격: `retr_level = swing_high - (swing_high - swing_low) * ratio` (상승추세 되돌림).

**③적용 조건**: 뚜렷한 임펄스 후 되돌림 구간에서만. **단독 사용 금지 `[합의]` — 반드시 다른 소스와 confluence 확인**(피보 레벨이 스윙/VP/이평과 겹칠 때만 유효).

**④실패 모드**: 스윙 선택 자의성(어느 스윙을 쓰냐로 레벨 전체 이동). 변동성 큰 코스닥 소형주에서 되돌림 무시하고 관통.

**⑤출처**: [FX Replay Fib swing strategy](https://fxreplay.com/strategies/fibonacci-retracement-forex-swing-trading-strategy) · [QuantifiedStrategies Fib backtest](https://www.quantifiedstrategies.com/fibonacci-trading-strategy/) · [swing-trade-stocks Fib guide](https://www.swing-trade-stocks.com/fibonacci-retracements.html)

---

## 6. Intraday 레벨 (Pivot / 전일고저 / round number)

**②계산 규칙 `[합의]`**:
- **Classic Pivot** (전일 H/L/C 사용, 당일 고정):
```
PP = (H + L + C) / 3
R1 = 2*PP - L ,  S1 = 2*PP - H
R2 = PP + (H - L) ,  S2 = PP - (H - L)
R3 = H + 2*(PP - L) , S3 = L - 2*(PP - H)
```
- **Woodie 변형**: PP = (H + L + 2*C)/4.
- **전일 고/저, 당일 시가** = 핵심 intraday 레벨(고정, 종일 유지).
- **Round number `[합의, 약함]`**: 정수 자리(1000·10000·100000원 등)·중간(500·5000). 한국 주식은 호가단위 경계(§8)와도 겹침. **영향 일관성 낮음 → 보조 가점만**, 변동성 큰 장에서 관통 빈번.

**③적용 조건**: intraday(분봉) 진입 타이밍. Pivot은 1·5·15분 차트 표준.

**④실패 모드**: 갭 큰 날 pivot 무의미. round number는 뉴스/급등 시 무시됨(behavioral finance 연구가 "비일관" 확인).

**⑤출처**: [StockCharts Pivot Points](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/pivot-points) · [Strike.money Pivot](https://www.strike.money/technical-analysis/pivot-points) · [TradingSim round numbers](https://www.tradingsim.com/blog/finding-psychological-support-and-resistance-levels) · round number 비일관성 = [Journal of Behavioral Finance via FasterCapital](https://fastercapital.com/content/Round-Numbers--The-Psychology-of-Round-Numbers-in-Support-and-Resistance-Level-Trading.html)

---

## 7. ★ Confluence 스코어링 — 멀티소스 레벨 → 존 병합 + 강도

이것이 최종 산출물의 핵심. 문헌 합의는 **구성요소는 일치하나 정확한 가중치는 상용 지표가 비공개** → 아래는 합의 구성요소 + 구현 가능한 조립 (`[unverified-exact]` 가중치는 forward 튜닝).

**Step 1 — 원시 레벨 수집**: §1~6의 모든 소스에서 `(price, source, tf, raw_meta)` 리스트 생성. 각 레벨에 소스 태그(swing/vp_poc/vp_va/ma/avwap/fib/pivot/pdh_pdl/round).

**Step 2 — 존 병합 (ATR 기준) `[합의]`**:
```
merge_threshold = 0.5 * ATR(14)   # 실무 표준: "half an ATR 안이면 같은 존"
정렬 후, 인접 레벨 간격 ≤ merge_threshold 이면 같은 zone으로 클러스터링
zone_price = 구성 레벨의 (강도 가중) 평균
zone_lo, zone_hi = 구성 레벨 min/max
```
- 한국 시장 정합: 병합 임계는 ATR 기반이 호가단위/가격대별 변동성을 자동 반영(고정 % 대신).

**Step 3 — 존 강도 스코어 `[합의 구성요소 / unverified-exact 가중]`**:
```
strength = Σ over member levels [ source_weight × tf_weight × recency_factor × volume_factor ]
         + confluence_bonus(존에 속한 서로 다른 소스 종류 수)
```
합의된 구성요소 (다출처 일치):
- **터치 횟수** `[합의]`: 레벨이 retest될 때마다 +1 (별 등급 1~5, 터치 많을수록 강). 단, 과다 터치(6+)는 "약해지는 벽" 논쟁 있음 → 상한 캡 권장.
- **최근성 decay** `[합의]`: `recency_factor = 0.5^(age_bars / half_life)`, floor 설정(오래된 레벨도 완전 소멸 X). `[관행]` half_life ≈ lookback의 1/3.
- **거래량 가중** `[합의]`: 레벨 형성/터치 시 거래량이 avg의 2배↑면 강. VP 소스는 POC 대비 볼륨 %로 등급(예: "Support 82%").
- **소스 다양성 보너스** `[합의]`: 서로 다른 소스 종류가 겹칠수록 급가점 — "3소스=strong, 5+=exceptional". **이게 confluence의 본질**.
- **근접도(현재가 대비)**: 존 자체 강도와 별개로, 진입 판단 시 거리 가중(V3 `compute_proximity`와 연결).

**권장 초기 가중치 (prior, forward 보정 대상)** `[unverified-exact]`:
```
source_weight = {vp_poc:1.5, swing:1.3, vp_va:1.2, avwap:1.1, fib(38/50/61):1.0, ma:0.9, pivot:0.8, pdh_pdl:1.0, round:0.5}
tf_weight     = {W:3.0, D:2.0, 60m:1.3, 30m:1.0, 5m:0.7}
confluence_bonus = {1소스:0, 2:+0.5, 3:+1.5, 4:+3, 5+:+5}  # 비선형 급증
touch_cap = 5
half_life = lookback_bars / 3, floor = 0.2
```

**Step 4 — 존 등급화**: 최종 strength를 1~5★ 또는 0~100 정규화. 현재가 위 최근접 강존 = "저항/매물대 천장", 아래 = "지지".

**④실패 모드**: (a) 소스 인플레이션 — 분봉 스윙이 존을 지나치게 채우면 confluence_bonus 오작동 → TF별 레벨 캡(§2). (b) merge_threshold 너무 크면 별개 레벨 뭉개짐, 작으면 병합 실패. (c) 가중치 자의성 → **원칙 G: 문헌 prior로 시작, shadow forward로 어느 소스가 실제 반응 예측하는지 측정 후 조정**(V3 measure-first 폐기 후 prior-first SOP와 정합).

**⑤출처**: ATR 0.5 병합 + 터치→별등급 = [S/R 강도 스코어링 종합(search)](https://www.tradingview.com/scripts/supportandresistance/) · half-life decay + volume weighting = [Volume Profile S/R Matrix](https://www.tradingview.com/script/p9qM6rTh-Volume-Profile-Support-Resistance-Matrix-HexaTrades/) · confluence score(3=all TF, 5+=exceptional) = [MTF Confluence Key Levels](https://grandalgo.com/indicators/mtf-confluence-key-levels) · zone merge margin = [XS confluence](https://www.xs.com/en/blog/confluence-in-trading/)

---

## 8. 한국 시장 특성 (레벨 산출 시 반드시 반영)

- **가격제한폭 ±30%** `[합의]`: 전일 종가 기준 상/하한가 = 하드 레벨. V3 `limit_up.py`와 정합. 상한가 봉은 volume/스윙 왜곡 → 레벨화에서 특수 처리.
- **호가단위 (2023.01.25 개정, 코스피·코스닥 통일)** `[합의]`:
  | 가격대 | 호가단위 |
  |---|---|
  | <2,000원 | 1원 |
  | 2,000~5,000 | 5원 |
  | 5,000~20,000 | 10원 |
  | 20,000~50,000 | 50원 |
  | 50,000~200,000 | 100원 |
  | 200,000~500,000 | 500원 |
  | ≥500,000 | 1,000원 |
  → **모든 산출 레벨은 호가단위로 스냅**(V3 `round_to_kr_tick` SSOT 사용). round number 소스도 호가단위 경계와 정렬.
- **VI (변동성완화장치)** `[합의]`:
  - **정적 VI**: 직전 단일가(전일 종가 포함) 대비 **±10%** 변동 시 2분 단일가. → **±10% 지점은 사실상 하드 S/R 유사 벽**(도달 시 매매 정지) → 레벨 맵에 "VI 트리거 가격" 표시 권장.
  - **동적 VI**: 직전 체결가 대비 단기 급변 완화(호가대별 기준 상이). 분봉 레벨 관통 판단 시 VI 정지 구간은 데이터 공백으로 처리.
- **정규장 09:00–15:30**(15:20 동시호가) `[합의]`: intraday 레벨(pivot·전일고저·시가)은 이 세션 기준. NXT 등 연장세션은 별도(V3는 read-only 측정).
- **코스닥 소형주 고변동성**: 스윙 N·merge_threshold의 ATR 기반이 이를 자동 흡수 — 고정 % 임계 금지.

**⑤출처**: [나무위키 가격제한폭](https://namu.wiki/w/%EA%B0%80%EA%B2%A9%EC%A0%9C%ED%95%9C%ED%8F%AD) · [신한투자 가격안정화장치 안내](https://open.shinhansec.com/notice/notice_150605_02.html) · [삼성증권 호가단위 변경 안내](https://samsungpop.com/ux/kor/customer/notice/notice/noticeViewContent.do?MenuSeqNo=19236) · [KRX 정적VI 연구](http://www.korfin.org/korfin_file/forum/30-2-01.pdf)

---

## 최종 산출물 스펙 요약 (종목 → 멀티TF 레벨 맵)

```
입력: 종목 일봉 OHLCV(≥250봉), 주봉(파생), 60m/30m 분봉(가용분), 실시간 현재가/호가, ATR(14)
처리:
  1) 각 TF에서 확정 스윙(§1, look-ahead 차단) → 원시 레벨
  2) VP 근사(§3): POC/VAH/VAL/HVN 추가
  3) 동적: MA(5/20/60/120/224) + Anchored VWAP(스윙/실적/갭 앵커) 현재값 (§4)
  4) Fib 되돌림/확장(최근 임펄스 스윙) (§5)
  5) Intraday: pivot/전일고저/시가/round (§6)
  6) 모든 레벨 → 호가단위 스냅(§8) → ATR 0.5 병합으로 존 클러스터링(§7 Step2)
  7) 존별 strength 스코어(§7 Step3: 터치·최근성 decay·볼륨·TF·소스다양성 보너스)
출력: List[Zone(price, lo, hi, sources[], tfs[], strength_0_100, star_1_5, touch_count,
             is_above_price, distance_atr, vi_trigger?, limit_up_price?)]
```

---

## 구현 우선순위 추천 (V3에 바로 넣을 상위 5개)

1. **스윙 기반 멀티TF 레벨 + ATR 0.5 존 병합 (§1·§7 Step2)** — 모든 레벨의 원자 단위이자 confluence의 뼈대. V3 `_swings.py`가 이미 있어 재사용 최소변경으로 가능. **이게 없으면 나머지가 조립 불가.**
2. **Confluence 스코어링 엔진 (§7 Step3, prior 가중 + forward 보정)** — "여러 소스가 겹치면 강하다"가 실무 합의의 핵심이자 V3의 진짜 갭. prior로 켜고 shadow로 어느 소스가 예측력 있는지 측정(prior-first SOP 정합).
3. **Volume Profile 근사 POC/VAH/HVN (§3)** — 이미 `overhead_supply.py` 존재 → 정식 Value Area(70%) 알고리즘으로 승격. 매물대는 한국 트레이더가 가장 신뢰하는 거래량 기반 저항.
4. **Anchored VWAP 앵커 표준화 (§4)** — `anchored_vwap` specialist 존재 → 앵커 규칙(스윙/실적/갭)만 문헌 표준으로 통일하면 저비용 고효과. 기관 평단 근사로 지지/저항 신뢰도 높음.
5. **한국 하드 레벨 오버레이 (§8: 상한가 ±30%·정적 VI ±10%·호가 스냅)** — `limit_up.py`·`round_to_kr_tick` 존재. 정적 VI ±10% 지점을 레벨 맵에 명시하면 한국 시장 특유의 "매매 정지 벽"을 봇이 인지 → 진입/청산 계획의 실패 모드 사전 차단.

> **잔여 불확실성 (정직 표기)**: confluence 강도의 **정확한 가중치·decay half_life·touch cap**은 상용 지표가 전부 비공개 → 문헌은 *구성요소 합의*까지만 제공. 이 값들은 하드코딩 확정 금지(원칙 G), prior로 넣고 shadow forward 데이터로 검증·보정해야 함. Volume Profile 매수/매도 분해·uniform 분배는 틱 부재의 근본 근사라 POC 위치에 오차 내재 — 강도 판단에만 쓰고 정밀 진입가로 쓰지 말 것.
---

# [E2_손절익절산출]

충분한 다출처 수렴을 확보했습니다. 조사 결과를 알고리즘화 가능한 스펙으로 종합합니다.

---

# 손절선·익절선 산출 — 전문 트레이더 방식 (ATR 단독 대체) : STOCKBOT V3 구현 스펙

**Role/goal**: 외부 자료조사원 — "실제 증권 트레이더가 쓰는 손절/익절 산출 방식"을 (입력→계산규칙→파라미터→예외처리)로 알고리즘화. **코드 미수정.**
**Inspected scope**: WebSearch/WebFetch 8콜, 7개 각도. 1차성 출처 = StockCharts ChartSchool(Chandelier 공식), Van Tharp Institute(R-multiple), KRX 공식 가이드(±30%/VI/호가), Trader's Second Brain·Trade That Swing·TradeZella·Daily Price Action 등 실무 방법론.
**Files changed**: none.

상충 지점은 양쪽 다 기록하고 **[합의]**/**[이견]** 표기했습니다.

---

## 1. 구조 기반 손절 — "진입 근거 무효화 지점 + 버퍼"

### ①정의
손절은 "고정 거리(%나 ATR 단독)"가 아니라 **진입 논리가 틀렸음이 증명되는 가격**에 둔다. **[강한 합의]** — 다수 실무 출처가 "structure sets the stop, position size matches the risk"를 공통 원칙으로 제시.

### ②계산 규칙 (진입 유형별 무효화 레벨)

| 진입 유형 | 무효화 레벨 (raw) | 근거 |
|---|---|---|
| **돌파(breakout)** | 돌파한 레벨(=직전 스윙고/저항/박스 상단) | 되돌아 레벨 아래로 종가/가격 복귀 = 돌파 실패 |
| **눌림(pullback)** | 지지 존 하단 (또는 되돌림 스윙로우) | 지지 붕괴 = 눌림 논리 무효 |
| **스윙 추세추종** | 직전 확정 스윙로우 (좌우 N봉 최저) | 스윙 구조 반전 |

**스윙로우/하이 정의 합의값**: 좌우 대칭 fractal, **N=2** (좌 2봉·우 2봉보다 낮은 봉)이 가장 흔한 기본값. 더 큰 구조는 N=3~5.

**버퍼 (raw 레벨 아래로 얼마나)** — **[합의: ATR 분수]**:
```
stop = 무효화레벨 − buffer
buffer = 0.3 ~ 0.5 × ATR(14)     # 실무 지배적 합의
```
- 근거: 레벨 정확히 = stop-hunt/wick-out 표적. 0.3~0.5 ATR가 "정상 변동성 wick"은 버티고 진짜 붕괴만 잡는 노이즈 버퍼.
- **대안 버퍼**(합의 약함): 호가단위 × k틱, 또는 레벨의 고정 % (0.5~1%). ATR 버퍼가 불가할 때의 fallback.
- **[중요·이견]** 한 출처는 "structure with a **minimum 1× ATR floor**" 권장 — 버퍼가 아니라 손절폭 자체의 **최소 하한**. 즉 (진입가−stop)이 1×ATR보다 좁으면 너무 타이트 → 1×ATR로 벌린다. V3에 fl5 넣을 가치 있음(과도 타이트 stop 방지).

### ③언제 쓰나
레벨 맵(support_zone/resistance_zone/breakout level)이 존재하는 모든 진입. **V3는 이미 key_levels·scenario_stop 인프라 보유** → raw 무효화레벨 소싱은 됨. 버퍼 규칙만 표준화하면 됨.

### ④실패 모드
- 레벨이 없거나 honest-None → 구조 stop 산출 불가 → % fallback 또는 셋업 skip.
- 갭 (특히 한국 ±30%·오버나이트) → stop 아래로 갭하면 stop 무의미 → §6 이벤트/시간 stop과 사이징으로 보완.
- 버퍼가 너무 크면(변동성 폭발기 ATR 급증) 손절폭 폭주 → §2 상한 게이트로 컷.

### ⑤출처
[Trader's Second Brain — Stop Loss Placement Methods](https://traderssecondbrain.com/guides/stop-loss-placement-methods), [CrossTrade — Stop Loss Placement](https://crosstrade.io/learn/risk-management/stop-loss-placement), [Journalplus — Stop Loss Strategy Guide](https://journalplus.co/learn/guides/stop-loss-strategy-guide/)

---

## 2. 손절폭 상한 실무 (셋업 skip 게이트)

### ①정의
손절폭이 특정 % 초과면 리스크/보상 붕괴 → **셋업 자체를 skip**. 사이징으로 못 구제하는 이유 = R:R가 죽거나(§4), 사이즈가 무의미하게 작아짐.

### ②계산 규칙 — **[핵심 상충 발견, 양쪽 다 기록]**

두 계층을 **분리**해야 함:

**(A) 계좌 리스크 규칙 (1% 법칙) — [강한 합의]**
- 트레이드당 계좌 리스크 = **1%** (데이/스윙 공통, 초보 0.5%). 이건 손절폭 %가 아니라 **사이징으로 맞추는 값**.
- 즉 손절폭이 넓어도 → 수량 줄여서 계좌 1%로 고정. 이게 "structure sets stop, size matches risk"의 정확한 형태.

**(B) 손절폭(price %) 상한 = skip 게이트 — [이견 있음]**
- 질문에 제시된 **"스윙 7-8%, 단타 2-3%"**: 조사 결과 이건 **일부 유파(특히 CANSLIM/Minervini 계열)의 규칙**이지 universal 합의 아님.
  - **[이견]** 검색된 다수 출처는 "고정 % 상한"보다 **ATR 배수**를 권장: 스윙 = 종가 기준 **3×ATR 이상**도 정상. 즉 7-8% 상한과 충돌.
  - **[합의되는 스윙 상한 밴드]**: 실무에서 스윙 stop은 대체로 **5~8%** 범위, 단타는 **1~3%**. 7-8%는 스윙 상한의 **상단**.
- **CANSLIM/Minervini 원칙(주식 특화, 참고가치 높음)**: 손절 **7-8% 하드 상한** (William O'Neil). Minervini는 실무에서 더 타이트(평균 손절 훨씬 낮게 관리). 한국 개별주 스윙에 적용 가능.

**권장 게이트 형태 (V3용, 두 계층 결합)**:
```
# 구조 stop 산출 후
stop_pct = (entry − stop) / entry
IF sleeve == DAY  and stop_pct > MAX_STOP_DAY  (env, 기본 0.03):   SKIP
IF sleeve == SWING and stop_pct > MAX_STOP_SWING (env, 기본 0.08): SKIP
# 통과분은 사이징이 계좌 1% 리스크로 수량 축소
```
- **[정직 표기]** 정확한 상한 숫자는 유파별로 갈림 → **env 파라미터화 + prior 값**으로 두고 shadow forward로 조정(원칙 G / prior-first SOP). 하드코딩 단정 금지.

### ④실패 모드
- 저변동 종목에서 상한이 과도 타이트 → 정상 셋업 과다 skip. → §1 min-1×ATR floor와 상한 사이 밴드로 완충.
- 한국 소형주(코스닥)는 ATR% 자체가 높아 상한 자주 걸림 → sleeve별·변동성 tier별 상한 차등 필요.

### ⑤출처
[Trade That Swing — 1% Risk Rule](https://tradethatswing.com/the-1-risk-rule-for-day-trading-and-swing-trading/), [QuantifiedStrategies — Best Stop for Swing](https://www.quantifiedstrategies.com/what-is-the-best-stop-or-exit-for-swing-trading/), [Market-Bulls — Best Stop Loss Swing](https://market-bulls.com/best-stop-loss-for-swing-trading/)

---

## 3. 익절/목표가 — 4방식 혼합

### ③-1 다음 저항 존 (structure target) — **[1순위 합의]**
- **규칙**: 첫 목표 = 진입 위 **최근접 저항/스윙고 존 하단** (레벨 맵에서). V3는 이미 `scenario_target = 최근접 저항` 구현됨.
- 실패 모드: 신고가 돌파는 위에 저항 없음 → §3-5 트레일로 대체.

### ③-2 패턴 measured move (패턴별 공식) — **[합의, 공식 명확]**

| 패턴 | 목표 공식 | 출처 |
|---|---|---|
| **깃발/페넌트(flag/pennant)** | target = 돌파점 + **flagpole 높이** (직전 급등 수직폭) | [Forex Training Group](https://forextraininggroup.com/trade-bearish-bullish-flag-patterns-like-pro/), [Strike.money](https://www.strike.money/technical-analysis/flag-pattern) |
| **컵앤핸들(cup&handle)** | target = 돌파가 + **컵 깊이** (컵 바닥→돌파선) | [XS — Cup and Handle](https://www.xs.com/en/blog/cup-and-handle-pattern/), [TrendSpider](https://trendspider.com/learning-center/chart-patterns-cup-and-handle/) |
| **삼각형(triangle)** | target = 돌파레벨 + **삼각형 최대 높이(base)** 투영 | [QuantifiedStrategies — Triangle](https://www.quantifiedstrategies.com/breakout-triangle-strategy/), [TradingSim](https://app.tradingsim.com/blog/symmetrical-triangle/) |
| **박스(rectangle)** | target = 돌파 + **박스 높이** | 삼각형과 동형 |
| **더블바텀/역H&S** | target = 넥라인 + **패턴 높이** | 공통 measured-move 원리 |

- **공통 원리**: 모든 measured move = "패턴 형성 폭을 돌파점에서 투영". V3 detector들이 base_low/base_high·pivot 이미 산출 → 각 패턴 target 공식 배선 가능.
- **[주의]** V3 look-ahead-safe 규율과 정합: 패턴 높이는 확정봉 기준으로만.

### ③-3 피보나치 확장 — **[보조 합의]**
- 되돌림의 **1.272 / 1.618 확장**을 목표로. structure target·measured move가 없을 때 보조. 단독 사용은 합의 약함.

### ③-4 R-multiple 사다리 (1R/2R/3R) — **[Van Tharp, 합의]**
- **정의**: R = 초기 리스크(진입−stop). 목표를 R 배수로.
- **실무 혼합 패턴** (검색 합의):
  - `50% @ 1R + 50% trailing` (러너 보존)
  - `50% @ 2R + 50% breakeven-trail` (Minervini: "이익=2×초기stop이면 절반 매도+나머지 breakeven")
  - `33/33/34 @ 1R/2R/3R`
- 사다리는 blended R을 만듦 (50%@1R + 50%@2R = 평균 1.5R).
- 출처: [Van Tharp Institute](https://vantharpinstitute.com/tharp-think-trading-concepts/), [TraderLion — R and R-Multiples](https://traderlion.com/risk-management/r-and-r-multiples/), [Trader's Second Brain — Take Profit Methods](https://traderssecondbrain.com/guides/take-profit-methods)

### 혼합 방식 (실무 종합)
- **구조 target을 R로 검증**: 첫 목표 = min(다음 저항, measured-move) → 그 target이 몇 R인지 계산. R:R 미달이면 §4 게이트로 skip.
- **목표 없는 신고가 돌파** → §3-5 트레일 전환.

### ③-5 목표 없을 때 트레일 대체 — **[합의]**
- 규칙: 위에 저항 없음(신고가) → 고정 target 대신 **트레일링 스톱** (§5). "let winners run".

---

## 4. 최소 R:R 필터 (진입 게이트)

### ①규칙 — **[스타일별 합의값]**
```
R:R = (target − entry) / (entry − stop)
```
| 스타일 | 최소 R:R [합의] |
|---|---|
| 스캘핑 | 1:1 ~ 1.5:1 (고승률 전제) |
| **데이트레이드** | **2:1** (표준) |
| **스윙** | **3:1** (최고 셋업 3~5:1) |

### ②미달 처리 — **[합의]**
- **1순위: skip** ("define ratio before entry, don't take below minimum"). 프로의 규율.
- **2순위: 진입가 개선 대기** — 눌림/resting-limit으로 더 좋은 진입가를 기다려 R:R 회복 (V3의 PULLBACK_LIMIT과 정합).

### ④실패 모드
- 2:1은 승률 67% 필요 → 낮은 R:R를 승률로 못 메우면 파산. 한 출처가 "3:1인데도 파산하는 법" 경고 = R:R만 보고 승률·빈도 무시 금지.

### ⑤출처
[TradeZella — Risk-Reward Ratio](https://www.tradezella.com/blog/risk-reward-ratio), [Tradeciety — Reward Risk Like a Pro](https://tradeciety.com/how-to-use-reward-risk-ratio-guide), [The Transparent Trader](https://www.thetransparenttrader.com/strategy/go-broke-taking-31-reward-risk-ratio-trades/)

---

## 5. 진입 후 손절 수정

### 5-1 Breakeven 이동 시점 — **[핵심 이견, 실무 강력 경고]**
- **[강한 경고 합의]**: **+1R에서 즉시 breakeven = 흔한 값비싼 실수** ("premature breakeven trap"). 1R은 너무 타이트해 정상 눌림에 털림.
- **[실무 합의 시점]**:
  - **Minervini(주식)**: "이익 = 2×초기stop(즉 +2R)이면 절반 매도 + 나머지 breakeven". → **+2R 권장**.
  - **구조 기반(더 우월)**: 기계적 +1R/+2R보다 **새 확정 higher-low(롱)가 생긴 후** stop을 그 아래로 올림. "wait for confirmed higher low before shifting."
- **V3 권장**: `breakeven_at_R` env(기본 **2.0**, 1.0 금지) + 구조 higher-low 우선. prior-first로 shadow 조정.

### 5-2 트레일링 방식별 사용 조건 — **[합의]**

| 방식 | 공식/파라미터 | 언제 [합의] | 실패 모드 |
|---|---|---|---|
| **구조 트레일** (스윙로우 따라 올리기) | 새 확정 스윙로우 − 버퍼 | 명확한 계단식 추세. 가장 논리적 | 스윙 확정 지연 → 늦음 |
| **Chandelier Exit** | `stop = HighestHigh(22) − ATR(22)×3` (기본). 스윙 4H=2×, 저변동=1.5× | 강추세·돌파 후 러너. "keep in trend" | 횡보서 자주 털림. [이견] 백테스트 return/risk 낮다는 지적도 |
| **이평 트레일** | 20EMA/20SMA 하회 이탈 | 부드러운 추세 | [이견] 효과 낮다는 백테스트 |
| **Parabolic SAR** | Wilder 기본 (AF 0.02, max 0.2) | 가속 추세, 시간+속도 반영 | 횡보서 whipsaw 다발 |

- **[중요]** Chandelier는 **"stop은 올리기만(롱)"** 규율이 문헌에 명시적이지 않음 → V3가 **명시적으로 monotone-up 강제**해야 함 (아키텍처 §"SL은 올릴 수만" 원칙과 정합, 코드로 보장).
- **[백테스트 이견 정직 표기]**: 한 출처는 Chandelier·MA 트레일의 return-to-risk가 낮다고 보고, 다른 출처는 ATR 트레일이 고정 트레일 대비 profit factor 26-48% 우수라 보고. → **단일 트레일 맹신 금지, prior 값으로 두고 shadow 측정**.
- 출처: [StockCharts — Chandelier Exit](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/chandelier-exit), [Traders Mastermind — Trailing Stop](https://tradersmastermind.com/trailing-stop-loss-strategies/), [Daily Price Action — Breakeven Timing](https://dailypriceaction.com/blog/the-best-time-move-stop-loss-breakeven/)

---

## 6. 시간 손절·이벤트 손절 — **[합의]**

### 시간 손절 (time stop)
- 규칙: 진입 후 **N봉/N일 내 +X R 미도달이면 청산** (자본 회전·죽은 돈 방지). 구체 N은 유파별 → env 파라미터화.
- 데이: 셋업이 예정 시간 내 안 움직이면 장 마감 전 정리.

### 이벤트 손절 (실적발표) — **[강한 합의]**
- 규칙: 보유기간 내 실적발표 예정이면 → **발표 2~3거래일 전 청산 또는 skip**. 근거: 실적 갭 10-20%가 stop 관통.
- 발표 방향 베팅 시: 사이즈 **정상의 50-75%** 또는 계좌리스크 0.25-0.5%로 축소.
- 출처: [TradeZella — Swing Strategies](https://www.tradezella.com/blog/swing-trading-strategies), [Trade That Swing — Earnings Drift](https://tradethatswing.com/capitalizing-on-earnings-drift-better-than-expected-earnings-trading-strategy/)

---

## 7. 한국 시장 특성 반영 (구현 제약)

- **가격제한폭 ±30%**: stop이 하한가 아래면 무의미 → 갭-through 리스크. 오버나이트 스윙은 갭 사이징 보정 필요. 상한가 근접 종목은 target을 상한가로 클램프(V3 limit_up 로직 정합).
- **VI(변동성완화장치)**: 정적 VI = 직전 체결 대비 ±10%, 동적 VI = KOSPI200 3%/기타 6%(연속거래). VI 발동 시 2~2.5분 랜덤 단일가 → **이 구간 stop 체결 불가/슬리피지 폭증**. stop을 VI 밴드 안쪽에만 두는 건 위험(발동 시 못 빠짐). 실무 함의: **VI 근접 구간에서는 시장가 청산 로직 필요**, 지정가 stop 신뢰 금지. 첫 반기 2026 VI 29,357회 = 소형주 빈발.
- **호가단위 밴드**: stop/target은 KRX 호가단위로 라운딩(V3 `round_to_kr_tick` SSOT 이미 있음). 3,000원=5원, 60만원=1,000원 스텝.
- **코스닥 소형주 고변동**: ATR% 높음 → §2 상한 게이트 자주 발동. tier별 상한 차등 필수.
- 출처: [KRX — Guide to Trading](https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf), [MDPI — Korean VI Study](https://www.mdpi.com/1911-8074/15/3/105)

---

## 산출 스펙 (알고리즘 요약 — "레벨 맵 → 손절/익절 사다리")

```
INPUT: entry_type(BREAKOUT|PULLBACK|SWING), entry_price, key_levels(support/resistance/breakout),
       pattern(flag|cup|triangle|...+geometry), atr14, sleeve(DAY|SWING), tick_band, earnings_date

STEP 1  raw 무효화레벨 = 진입유형별 레벨 (표 §1②).  없으면→ % fallback 또는 SKIP.
STEP 2  stop = raw − (0.3~0.5 × atr14);  손절폭 < 1×atr14 이면 stop = entry − 1×atr14 (min floor)
STEP 3  stop = round_to_kr_tick(stop, tick_band)
STEP 4  stop_pct = (entry−stop)/entry
        GATE: stop_pct > MAX_STOP[sleeve] → SKIP  (DAY~0.03 / SWING~0.08, env·prior)
STEP 5  R = entry − stop
        target_struct = 최근접 저항존 하단
        target_pattern = 돌파점 + 패턴폭 (flag=pole, cup=depth, triangle=base)
        target1 = min(target_struct, target_pattern);  없으면(신고가)→ trailing 모드
        target1 = round_to_kr_tick(...) ; 상한가 클램프
STEP 6  RR = (target1 − entry)/R
        GATE: RR < MIN_RR[sleeve] (DAY 2.0 / SWING 3.0) → SKIP 또는 진입가개선 대기
STEP 7  사다리: 50% @ target1(≈1~2R) + 50% trail;  또는 33/33/34 @ 1R/2R/3R (env)
STEP 8  사이징: 수량 = (계좌×0.01) / R    # 계좌 1% 리스크 고정
POST-ENTRY:
  - breakeven: +2R 도달 또는 새 higher-low 확정 시 (1R 금지)
  - trail: 신고가 러너 → Chandelier(22,3) 또는 구조 스윙로우; monotone-up 강제(롱)
  - time stop: N봉 내 미도달 청산 (env)
  - event stop: earnings 2~3일 전 청산/축소
KR overlay: VI 근접→시장가 청산; ±30% 갭 사이징 보정; 전 레벨 호가라운딩
```

---

## 구현 우선순위 추천 (V3 즉시 투입 상위 5)

1. **구조 stop + 0.3~0.5×ATR 버퍼 + 1×ATR min-floor** — ATR 단독 대체의 핵심. V3에 key_levels·scenario_stop 인프라 이미 있어 버퍼/floor 규칙만 표준화하면 됨. **[합의 최강]**.
2. **손절폭 상한 skip 게이트 (sleeve별, env+prior)** — "너무 넓으면 skip" 규율이 R:R·사이징을 구조적으로 보호. multi-sleeve book(day/swing)과 직결.
3. **최소 R:R 게이트 (DAY 2.0 / SWING 3.0) + 미달 시 진입가개선 대기** — 진입 전 결정론 필터. PULLBACK_LIMIT 로직과 자연 결합.
4. **패턴별 measured-move target 공식 배선** — V3 detector들이 base/pivot 이미 산출 → flag=pole·cup=depth·triangle=base 투영만 추가하면 target 정밀도 급상승.
5. **breakeven=+2R(1R 금지) + Chandelier(22,3) monotone-up 트레일** — 진입 후 관리의 실무 표준. "premature breakeven trap" 회피가 수익 러너 보존의 핵심. VI/±30% KR overlay와 함께.

**정직 표기(원칙 A/G)**: 손절폭 상한·breakeven R·트레일 배수·time-stop N은 **유파별로 갈리는 파라미터** → 하드코딩 단정 금지, 문헌 prior 값으로 env 노출 후 shadow forward로 조정. 트레일 방식 우열은 백테스트 출처 간 상충(Chandelier 우수 vs 낮음) → 단일 방식 맹신 금지.
---

# [E3_동적진입집행]

I now have exact Korean VI thresholds from multiple sources. I have sufficient material across all 6 sub-topics. Producing the final spec.

---

**Role/goal**: 외부 자료조사원(analyst). 장중 동적 진입 집행을 알고리즘화 가능한 스펙으로 정리. 코드 미수정.

**Inspected scope**: WebSearch 6회 + WebFetch 5회(2 성공, 3 실패=403/PDF-binary). 출처 = tradethatswing/orbsetups/tradingsim/quantstrategy.io/MDPI(KR VI 논문)/KRX/chartguys 등. 아래 각 항목에 출처 링크 인용.

**Files changed**: none (조사 전용).

---

# 장중 동적 진입 집행 스펙 (KR 자동매매)

> 데이터 제약 반영: 일봉 OHLCV(수년)·분봉(제한)·실시간 현재가/호가·주봉파생. **틱데이터 없음** → order-flow(체결강도/absorption)는 KIS 실시간 체결·호가 API로 근사(원본 tape보다 저해상도)하거나 소프트-가중으로만 사용.

---

## 1. 진입 확인(Confirmation) 기법

### 1-1. 거래량 확인 (RVOL) — 돌파의 1차 게이트

**정의**: 현재 거래량이 같은 시간대 과거 평균 대비 몇 배인가.

**계산 규칙 (합의)**:
```
RVOL = 현재봉 누적거래량 / 과거 N일 "동일 시간대까지의" 누적거래량 평균
  N = 10~20 (합의값 20이 보수적)
  ※ intraday는 time-of-day-weighted 필수 (09:05 거래량은 과거 09:05까지 누적 평균과 비교)
```
[TradingSim RVOL](https://www.tradingsim.com/blog/relative-volume-rvol)

**임계 합의값 (돌파 확인)**:
| 용도 | RVOL 임계 | 출처 합의 |
|---|---|---|
| 필터 하한 (미만=무시) | **1.5** | 강 합의 (프로 스캐너가 <1.5 필터) |
| 유효 돌파 확인 | **≥2.0** (100% 증가) | **최다 합의값** |
| 모멘텀/강돌파 | ≥3.0 | 뉴스·촉매 동반 |
| 갭앤고 시초 | ≥2~3x (프리마켓 기준) | [Gap-and-Go](https://orbsetups.com/research/gap-and-go-trading-strategy-how-to-combine-pre-market-gaps-with-opening-range-breakouts/) |

**대안 규칙 (상충 기록)**: "돌파봉 거래량 ≥ 직전 5~10봉 중 최대" (절대비교) vs "20봉 평균의 ≥120%"(상대비교). → 합의는 **RVOL≥2.0 (=평균의 200%)**이 주류. 120%는 최소 하한선일 뿐.

**실패 모드**: (a) intraday time-weighting 없이 일 누적만 쓰면 오전엔 RVOL 항상 낮게, 오후엔 항상 높게 나옴 → 반드시 시간대 정규화. (b) 저유동 코스닥 소형주는 RVOL이 단일 대량체결로 튐 → 거래대금(turnover_krw) 병행 게이트 권장.

### 1-2. 캔들 마감 확인 (돌파봉 품질)

**규칙 (합의)**:
- 돌파봉이 **레벨 위에서 마감**(종가 > 돌파선), 봉 몸통이 극단 근처(near high)로 마감 = wide-range 캔들.
- **wick 거부 금지**: 돌파선을 찍고 되꽂힌 긴 윗꼬리(도지) = 실패 신호.
- **재반전 없음**: 돌파 후 다음 1~2봉이 레벨 위 유지.
- 프레임: **5분봉**(공격적·신호 多) vs **15분봉**(보수적·확률↑). 30분 ORB가 win-rate 최고(52.9%)이나 신호 少.

[Day Trading Breakouts](https://www.tradingsim.com/blog/day-trading-breakouts) · [ORB 5/15/30분 win-rate](https://orbsetups.com/research/gap-and-go-trading-strategy-how-to-combine-pre-market-gaps-with-opening-range-breakouts/)

**봇 구현**: 실시간 현재가만 있고 봉 마감을 기다리려면 "5분/15분 경계에서만 진입 판정" 스케줄 필요. 마감 전 순간돌파(intra-bar)로 진입하면 whipsaw 노출.

### 1-3. 즉시 진입 vs 리테스트 대기 (실무 판단 기준)

| 방식 | 진입 시점 | 특성 | 언제 |
|---|---|---|---|
| **즉시(clean breakout)** | 돌파봉 마감 즉시 시장/지정가 | 신호 多·slippage·false-break 노출 | RVOL≥2.5 강돌파, 이미 확장 前 |
| **리테스트 대기** | 돌파 후 레벨로 눌림→지지확인 후 지정가 | 확률↑·신호 少·놓칠 위험 | 기본 권장, 특히 chase-cap 초과 시 유일 진입로 |

**합의**: 리테스트가 higher-probability but fewer signals. [TradingSim Breakouts]. → **봇 결정 트리 핵심**: 돌파 시 이미 chase-cap 초과면 즉시 진입 금지, **리테스트 지정가로만** 전환.

### 1-4. 호가창/체결강도 (틱데이터 제약 하 근사)

**원본 규칙** [ChartGuys Order Flow](https://www.chartguys.com/articles/order-flow-trading) · [DXP L2](https://www.dxpa.in/resources/level-2-order-book-reading):
- **Delta = ask체결량 − bid체결량**. 양(+)=매수 공격 우위.
- **Stacked imbalance**(연속 가격대에 방향성 대량) = 돌파 지속 예측.
- **Absorption**: 대량이 한쪽 치는데 가격 정체 = 반전 선행(매물벽).

**KR 봇 근사(틱 없음)**: KIS 실시간 체결API의 **체결강도(매수체결/매도체결 비율)**·호가 잔량(총매수잔량 vs 총매도잔량 imbalance)로 delta·absorption을 저해상도 근사. **소프트-가중만** 사용(hard 게이트 부적합 — 데이터 노이즈·스푸핑). 합의: "확인 기다리면 늦는다"지만 자동봇은 노이즈 때문에 보조신호로 격하.

---

## 2. 분할 진입 (Scale-In / Pyramiding)

> ⚠️ **CLAUDE.md 아키텍처 원칙 정합**: 여기서 "계획된 하방 트랜치(눌림 사다리)"는 프로젝트 원칙의 anti-martingale·"손실 중 물타기 금지"와 **반드시 조화**되어야 한다. 아래 §2-3에서 명시 구분.

### 2-1. 프로브(정찰) 진입 → 확인 후 증량

**규칙 (강 합의)** [QuantStrategy Pyramiding Math](https://quantstrategy.io/blog/the-mathematics-of-pyramiding-calculating-position-sizes/):
```
Entry 1 (base/probe): 100% 리스크 배분, 1.0R
  트리거 = 추세/셋업 확인
Add 1: 50% 크기, 첫 눌림 후 재개/higher-high
Add 2: 25% 크기, 컨솔 재돌파
Add 3: 12.5% ... (기하급수 절반)
```
표준 비율 = **1.0R / 0.5R / 0.25R / 0.125R** (매 추가 = 직전의 절반). 대안 = upright pyramid **4-3-2-1** 단위.

### 2-2. 총 리스크 1R 고정 수학 (핵심 — 봇이 반드시 구현)

**규칙**: 매 추가 시 stop을 올려 **총 손실 ≤ 최초 1R** 유지.
```
초기 유닛:  U1 = (계좌 × 리스크%) / (진입가 − 손절가)
추가 후 신규 손절:  New Stop = 신규평단 − (총1R리스크 ÷ 총주식수)
검증식:  총주식수 × (신규평단 − New Stop) ≤ 최초 1R (원화)
```
예: 100주@100(stop90, 리스크$1000) → 110에서 50주 추가 → 평단103.33, stop을 96.67로 상향 → 150주×6.66=$1000 (불변). [QuantStrategy Math]

**Free-trade(무위험) 규칙**: 첫 유닛 이익이 둘째 유닛 잠재손실을 덮으면 추가분 net-zero 리스크. → 대부분 프로는 **첫 scale 직후 stop을 손익분기(break-even) 이상으로 이동**. [Curved Trading Pyramiding](https://curvedtrading.com/articles/en/how/adding-to-winners-pyramiding/)

### 2-3. 계획된 하방 트랜치 (눌림 사다리) — 프로토콜과 안전 구분

**두 개념을 엄격 분리**:

| 구분 | 정의 | 프로젝트 허용? |
|---|---|---|
| **Pyramiding (위로 물타기)** | 가격 유리하게 움직인 뒤 추가(add to winners) | ✅ 허용 (§2-1,2-2, anti-martingale) |
| **계획된 눌림 사다리(아래로)** | **진입 前** 지지 구간에 미리 지정가 여러 개 깔고 눌림에서 채우는 것 | ⚠️ 조건부 (사전 계획 & 총리스크 1R 고정 시만) |
| **손실 중 물타기(averaging down)** | 진입 후 손실 상태에서 즉흥적으로 추가 | ❌ 절대 금지 (프로젝트 red line) |

**계획된 눌림 사다리 허용 프로토콜** (프로젝트 memory `feedback-dynamic-entry-exit-20260703`와 정합 — "1차/2차 사다리 사전 계획, 1R 고정, anti-martingale"):
- **깔 조건**: 진입 前에 지지 구조(support_zone, level_confluence) 기반으로 트랜치 가격·수량을 **미리 확정**. 전체 트랜치 합산 리스크가 최악(최하단 트랜치 stop 기준)에도 **≤1R**. 수량은 위→아래 non-increasing 아님(눌림 사다리는 가격 낮을수록 R:R 좋아 동일/증량 가능하나, **stop은 사다리 최하단 아래 단일선**으로 총리스크 고정).
- **취소 조건 (reap)**: (a) 지지선 **종가 이탈**(하단 트랜치 아래 마감) → 남은 미체결 트랜치 전량 취소 + 이미 체결분 손절. (b) 셋업 무효화 트리거 발동(§5). (c) 시간 경과(§5).

**실패 모드**: 눌림 사다리를 "손실 물타기"로 변질시키는 것 = 계획에 없던 추가·stop 하향. 봇은 **사전 계획 외 하방 추가를 구조적으로 차단**해야 함(프로젝트 `L1/L2 resting-LIMIT` 스택이 이미 이 형태).

### 2-4. 깊이 제한

**합의**: 추세는 3~4 leg 후 소진 → **피라미딩 최대 3~4단계**. [QuantStrategy Math]

---

## 3. 추격 금지선 (Chase Cap)

**정의**: 트리거(돌파선) 대비 가격이 X% 위면 즉시 진입 포기, 리테스트 지정가로만.

**합의 상태**: 출처들이 **정성적**("too far extended → skip or wait pullback")으로만 언급, 명시 %는 드묾. 실무 관행 종합:
- **스톱 기반 정규화(권장 규칙)**: chase-cap = **진입가가 stop에서 멀어져 R:R < 최소기준(예 2:1)이 되는 지점**. 즉 "몇 %"가 아니라 "이 가격에 사면 목표까지 R:R이 깨지나"로 판정 → 데이터 독립·소형주/대형주 자동 적응.
- **ATR 기반 보조**: 트리거 + **0.5~1.0 ATR** 초과 확장 시 chase로 간주(ORB stop 버퍼가 0.25~0.5 ATR인 것과 대칭). [ORB Gap-and-Go]

**KR 특수 — 갭 상황별 수정**:
| 갭 | 최소 갭% (진입 자격) | 처리 |
|---|---|---|
| 갭업 (소/중형·코스닥) | **2~4%** | 시초 ORB 돌파 롱. 갭 과대(예 >15%, 상한가 근접)면 skip |
| 갭업 (대형) | 1~2% | 동일, 임계 낮음 |
| 갭다운 | 대칭 | 롱봇이면 **fade 금지 기본**, 지지 리클레임 확인 시만 |
[TradeZella Gap-and-Go](https://www.tradezella.com/blog/gap-and-go-strategy) · [Gap-and-Go orbsetups]

**KR 상한가 상호작용 (프로젝트 고유)**: chase-cap은 **상한가(prior_close×1.30) 거리**와 결합 — 상한가 NEAR(≤5%) 후보는 남은 상방이 없어 chase 위험 극대. 프로젝트 `limit_up.py`·`overhead_supply.py`(매물대)를 chase-cap 판정에 소비.

**실패 모드**: 갭 크기만 보고 진입 → 시초 30분 spike-and-fade에 물림. 반드시 ORB 마감·RVOL 병행.

---

## 4. 진입 타이밍 컨텍스트

### 4-1. 시장·섹터 동조 (소프트 가중, hard 게이트 금지)

프로젝트 원칙(`feedback-soft-gate-philosophy`): 시장방향·섹터동조는 **소프트 가중치**(regime hard-block은 이미 영구 제거됨). 코스피/코스닥 방향, 섹터 RS를 진입 **크기·우선순위**에 반영하되 진입 자체를 hard 차단하지 않음.

### 4-2. 시간대 (강 합의)

| 시간대 (KR 09:00–15:30) | 특성 | 진입 규칙 |
|---|---|---|
| **시초 09:00–09:30** | 최고 변동성·유동성, ORB 형성 | ORB 돌파 주 사냥터. 단 첫 5분 whipsaw 주의 |
| **오전 09:30–11:30** | 모멘텀 지속 | 돌파·리테스트 유효 |
| **점심 11:30–13:00** | 모멘텀 소진·저유동 | 신규 진입 억제. "11:30까지 목표 미달 시 청산 고려"(US룰, KR도 점심 전 모멘텀 페이드) |
| **오후~마감 15:30** | 종가 베팅·재활성 | 스윙 전환·EOD 셋업 |
[Gap-and-Go 11:30 룰](https://orbsetups.com/research/gap-and-go-trading-strategy-how-to-combine-pre-market-gaps-with-opening-range-breakouts/)

### 4-3. VI(변동성완화장치) 발동 후 대응 — KR 핵심

**정확 파라미터** (다출처 확정):
| VI 종류 | 트리거 임계 | 기준가 |
|---|---|---|
| **정적 VI** | 직전 단일가(호가/체결) 대비 **±10%** 이탈 | 직전 콜옥션 가격 |
| **동적 VI (연속매매중)** | KOSPI200 구성 **±3%** / 그 외 KOSPI·KOSDAQ 전종목 **±6%** | 직전 체결가 |
| **동적 VI (종가 콜옥션)** | KOSPI200 **±2%** / 그 외 **±4%** | |

**발동 시 거동**: 2분간 **단일가 매매** 전환, **랜덤 종료(2분~2분30초)** 후 연속매매 재개. 신규 상장일엔 VI 미적용. [MDPI KR VI 논문](https://www.mdpi.com/1911-8074/15/3/105) · [SSRN Eom et al.](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=3975722) · [KRX Global](https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf)

**봇 대응 규칙**:
1. **VI 중 진입 금지**: 단일가 구간엔 지정가만 접수·체결 불가 → 진입 판정 **일시정지**(대기 주문 유지, 신규 시장가 금지).
2. **재개 직후 1봉 대기**: VI 재개 시점은 가격 급변 직후 → **재개 후 첫 봉 확정까지 진입 보류**(재확인). 논문상 동적 VI는 가격안정·발견에 효과적 → 재개 후 방향 지속 여부를 봉으로 재확인.
3. **상방 VI(급등) 후 chase 금지**: VI는 이미 ±3~10% 급등한 지점 → chase-cap 자동 초과 상태로 간주, 리테스트만.
4. **KIS API 상태필드 소비**: probe 확인된 `temp_stop_yn`(VI/거래정지 상태)·`vi_cls_code`를 실시간 판독해 진입 게이트(프로젝트 memory `reference-kis-paper-probe`).

**2026 KR 환경 경고**: VI 발동이 반기 29,357회로 사상 최고(반도체 편중·단일종목 레버리지 ETF). VI 대응 로직은 선택 아닌 **필수**. [Seoul Economic Daily](https://en.sedaily.com/news/2026/07/05/kospi-volatility-hits-record-as-circuit-breakers-reach-all)

---

## 5. 진입 취소/무효화 (대기 주문 Reap)

**대기 중 셋업이 상하는 조건 (합의 종합)**:
| 무효화 트리거 | 판정 | 조치 |
|---|---|---|
| **지지 이탈** | 진입 기준 지지선 **종가 이탈**(하단 트랜치/support_zone 아래 마감) | 미체결 대기주문 전량 취소 |
| **거래량 실종** | RVOL이 셋업 시점 대비 급감(<1.0)·건조 | 돌파 동력 소실 → 취소 |
| **시간 경과** | 대기 주문이 N분/N봉 미체결(STALE_TIMEOUT) | reap. + "11:30까지 미발동 시 폐기"(모멘텀 셋업) |
| **레벨 상실** | "price breaks a certain level → setup almost invalid" | 취소 |
[Highstrike Pullback](https://highstrike.com/pullback-trading/) · [Altrady Scaled Ladders](https://www.altrady.com/features/advanced-trading)

**reap 규칙 (프로젝트 `limit_reaper.py`·`invalidation.py` 정합)**:
- **STALE_TIMEOUT**: 지정가 접수 후 X분 미체결 → 취소 (X는 셋업 타임프레임 종속, 5분봉 셋업이면 ~2~3봉).
- **PLAN_INVALIDATED**: 지지 종가이탈·무효화 토큰 발동 → 즉시 취소.
- **reap cooldown**: 취소 직후 재접수 방지(레이스 차단).
- **부분체결 중 취소**: 이미 체결분은 손절 규칙으로 관리, 미체결 잔량만 취소 (프로젝트 CRITICAL — 부분체결+cancel 레이스 처리 필수).

**실패 모드**: 대기 주문을 관리 안 하면 stale 지지선에서 나중에 체결→이미 무효화된 셋업 진입. 반드시 **매 틱 무효화 재평가 후 미체결 주문 유효성 확인**.

---

## 6. 주문 집행 (시장가 vs 지정가)

**합의 (강)** [American Century](https://www.americancentury.com/insights/market-orders-vs-limit-orders/) · [TradersSecondBrain](https://traderssecondbrain.com/guides/order-types-trading):

| 상황 | 주문 | 근거 |
|---|---|---|
| **진입 (기본)** | **지정가** | "Use limit orders for entries—every time." 프로는 진입에 지정가 기본 |
| 초유동·spread 미미·즉시성 필수 | 시장가 (예외) | true emergency·ultra-liquid만 |
| 손절 | stop-market | 안전망은 반드시 발동 |

**지정가 배치 위치**:
- **돌파 즉시 진입**: 돌파선 + 소폭(체결 확실성 위해 현재가 살짝 위 marketable-limit) — KR 호가단위 스냅 필수.
- **리테스트/눌림**: 지지선·돌파선 리테스트 가격에 resting-limit (계획 진입가 = 트레이더가 노릴 가격, 프로젝트 `scenario_entry` 동일축).

**KR 호가단위(tick) 스냅 — 필수**: 지정가는 반드시 호가단위에 스냅(프로젝트 `round_to_kr_tick` SSOT 존재). 가격대별 tick(2023 개편 후 대략): ~2천원 1원, ~5천원 5원, ~2만원 10원, ~5만원 50원, ~20만원 100원, ~50만원 500원, 그 이상 1000원. ⚠️ 정확 tick 표는 KRX 룰북 1차 확인 필요(PDF 바이너리로 자동추출 실패 — `unverified`, 코드의 `round_to_kr_tick` 구현이 SSOT).

**부분체결 처리 (합의)**:
- 대량 주문은 유동성 따라 부분체결, 미체결분은 time-in-force에 따라 대기/취소.
- **봇 규칙**: 부분체결 즉시 포지션 빌드 + 합성스톱 무장(프로젝트 C3 `_build_position_on_fill` — cum>0이면 즉시 빌드). 미체결 잔량은 chase-cap/무효화 재평가 후 유지 or 취소.
- **slippage 경고**: 변동성 코스닥 소형주 시장가 = 0.10~0.50/주 슬리피지, 연 수익 3~8% 잠식 → 소형주 시장가 회피, 지정가 우선. [TradeThatSwing Slippage](https://tradethatswing.com/slippage-in-trading-what-it-is-how-to-navigate-it/)

---

## 7. 통합 결정 트리 (후보+시나리오 → 동적 진입)

```
IN: 후보(scenario_entry/stop/target/rr, support_zone, limit_up_dist), 실시간(price, RVOL_now, 호가imbalance, VI상태, 시간대, 시장/섹터)

0. GATE — 진입 불가 상태 즉시 배제:
   IF VI/거래정지(temp_stop_yn) → 진입 PAUSE (대기주문 유지, 재개+1봉까지 보류)
   IF 시간대 in [점심 11:30–13:00] AND 셋업=모멘텀 → 신규진입 억제
   IF 무효화 트리거(§5: 지지 종가이탈 / RVOL<1.0 / stale) → 취소 & EXIT 대기주문

1. CONFIRM — 돌파 품질:
   RVOL_now ≥ 2.0 (time-weighted) ?  ── NO → WATCH (진입 안 함)
   돌파봉 near-high 마감 & wick거부 없음 & 재반전 없음 ?  ── NO → WATCH
   (호가 imbalance / 체결강도 = 소프트 가점, hard 게이트 아님)

2. CHASE-CAP — 얼마나 확장됐나:
   현재가로 진입 시 R:R = (target-price)/(price-stop)
   IF R:R < 2.0  OR  price > trigger + 1.0*ATR  OR  상한가 NEAR(≤5%):
       → 즉시진입 금지. RETEST 지정가로만 전환 (돌파선/지지 리테스트가에 resting-limit)
   ELSE → 즉시진입 후보

3. SIZE & METHOD — 방식·수량:
   진입방식 = 지정가 (기본). marketable-limit for 돌파즉시 / resting-limit for 리테스트·눌림.
   호가단위 스냅 (round_to_kr_tick).
   수량:
     probe(Entry1) = (계좌×리스크%)/(entry−stop), 1.0R
     계획된 눌림 사다리 있으면: 사전 확정 트랜치들, 총합 리스크 ≤1R (최하단 stop 기준)
   부분체결 → 즉시 빌드+합성스톱, 잔량 §2·§5 재평가.

4. SCALE-IN (진입 후, add-to-winner만):
   가격 유리 이동 & (첫눌림 재개 / higher-high / 컨솔 재돌파) 확인 시:
     Add = 직전의 50% (1.0R/0.5R/0.25R), 최대 3~4단계
     매 add 후 New Stop = 신규평단 − (총1R ÷ 총주식수)  → 총리스크 1R 불변
     첫 scale 후 stop ≥ break-even
   ❌ 손실 상태 즉흥 추가(물타기) = 구조적 차단

5. 지속 무효화 감시 (매 틱):
   §5 트리거 재평가 → 미체결 대기주문 유효성 확인 → 상하면 reap
```

---

## 구현 우선순위 추천 (V3 즉시 반영 상위 5)

1. **RVOL≥2.0 time-weighted 진입 게이트** — 가장 합의 강하고 데이터 제약(분봉/실시간) 내 구현 가능. 프로젝트에 rvol 실값 이미 흐름(라이브 KisIndicatorFeed). *이유: false-break 1차 필터가 진입 품질의 절반.*
2. **VI 상태 진입 게이트 + 재개+1봉 보류** — KR 2026 VI 사상최고 환경에서 필수. `temp_stop_yn`/`vi_cls_code` probe 이미 확인됨. *이유: VI 중 급변 지점 진입은 즉각 손실, KR 특유 red line.*
3. **R:R 기반 chase-cap (%아님)** — 스톱-정규화로 소형주/대형주 자동 적응, 상한가·매물대(`limit_up.py`/`overhead_supply.py`) 소비. *이유: 추격 진입이 코스닥 spike-fade 최대 손실원.*
4. **무효화 기반 대기주문 reap (STALE_TIMEOUT + 지지 종가이탈)** — 프로젝트 `limit_reaper.py`/`invalidation.py` 이미 존재, 배선만. *이유: stale 지정가 체결이 무효 셋업 진입을 만듦.*
5. **총리스크 1R 고정 scale-in 수학 (add-to-winner)** — `New Stop = 신규평단 − 총1R/총주식수` 공식. 프로젝트 anti-martingale·"물타기 금지"와 정합. *이유: 검증된 math로 수익 극대화하되 리스크 상한 불변 = 원칙 준수 하에 알파.*

---

**정직 표기**: KR 호가단위(tick) 정확 표는 KRX PDF 자동추출 실패로 `unverified` — 코드 `round_to_kr_tick`가 SSOT. VI 임계·거동은 다출처(MDPI/SSRN/KRX Global) 교차확인 완료. chase-cap 명시 %는 출처가 정성적이라 R:R·ATR 정규화로 재구성(단일출처 단정 아님). order-flow(체결강도/absorption)는 틱데이터 부재로 KIS 호가/체결 API 저해상도 근사·소프트가중 권고. 이 결과는 후보이며 lead가 실코드 대조 후 채택 요망.
---

# [E4_동적포지션관리]

I have sufficient multi-source consensus across 10 sources. Synthesizing into an algorithm-ready spec.

---

# 진입 후 동적 포지션 관리 — 알고리즘화 스펙 (외부 조사 종합)

**조사원 노트:** WebSearch/WebFetch 10출처 교차. 상충 지점은 양쪽 기록 + consensus 표기. 모든 수치는 봇 데이터 제약(일봉 OHLCV 수년 · 분봉 제한 · 실시간 현재가/호가 · **틱 없음**) 안에서 구현 가능한 것만.

---

## 1. 관리 액션 카탈로그 (보유 중 실제 액션)

각 액션 = (트리거 → 계산 → 파라미터 → 예외).

| 액션 | 트리거 (알고리즘) | 계산 규칙 | 파라미터 합의값 | 실패 모드 |
|---|---|---|---|---|
| **부분익절 (scale-out)** | 미실현 이익이 목표 R 도달 | 목표가 = entry + N·R, R = entry−initial_stop | consensus: **1차 50%를 +1R 또는 +1.5R**에서, 잔량 러너 [1] [3]. 대안: 1/3씩 @1R/2R/러너 [3] | 너무 빨리 전량 익절 → 러너 못 남김. 러너 없이 큰 추세 놓침 |
| **스탑 상향 (BE 이동)** | 이익 ≥ +1R | 잔량 스탑 = entry (또는 +약간) | consensus: **+1R에서 BE로** [2] [3] | 너무 이른 이동 = whipsaw로 털림; 너무 늦으면 반락에 이익 반납 [2] |
| **트레일 스탑 (구조)** | 신규 higher-low 확정 | 스탑 = 직전 스윙로우 (롱) | 스윙로우 = 좌우 N봉 최저, N=2~3 (fractal). 종가 확정 후 이동 | 노이즈 스윙에 조기 이탈 |
| **트레일 스탑 (이평)** | 매 봉 마감 | 스탑 = EMA 아래 | **21 EMA (스윙) / 50 SMA (장기추세)** [3] | 횡보장에서 잦은 이탈 |
| **트레일 스탑 (ATR/Chandelier)** | 신고가 갱신 시만 상승(ratchet) | `롱스탑 = HighestHigh(22) − 3×ATR(22)` [4] | 기본 **22기간, 3×ATR**. 고변동(테크/코스닥 소형주) **5×**, 저변동 1.5~2× [4] [5] | 3×는 코스닥 소형주엔 좁을 수 있음 → 배수 상향 |
| **불타기 (피라미딩)** | §2 참조 | §2 참조 | §2 참조 | 평단 상승 함정·과노출 |
| **계획된 물타기** | ⚠️ 원칙적 금지 (아래) | — | — | martingale = 손실 확대 |
| **부분 손절 (리스크 축소)** | 변동성 급증 / 부분 무효화 | 수량 축소해 절대 리스크 유지 | 스탑폭 확대 시 수량 ↓ (리스크 예산 고정) | — |
| **전량 조기 청산 (선제 손절)** | 진입 논리 무효화(§5) / 악재(§3-①) | 스탑 도달 전 즉시 시장가 | invalidation level 이탈 종가 확정 [7] [9] | 노이즈 이탈에 성급 청산 |
| **보유 연장 (단타→스윙)** | 이익 중 러너만 + 추세 지속 | 잔량만 EXTEND | ⚠️ **손실 포지션은 절대 전환 금지** (프로젝트 red line과 일치) | 손실 물타기 위장 |
| **헤지** | (봇 롱온리 구조상 해당 약함) | 지수 인버스 등 | — | 조사 자료 빈약 → `unverified` |

> **물타기 경계 (consensus 강함):** 조사 전 출처가 "average-up(불타기)은 규율, average-down(물타기)은 함정"으로 수렴 [1] [8]. 손실 중 추가는 "cumulative risk 무시한 평단 개선 착각"으로 명시 배격. → **계획된 물타기는 안전방향(리스크 예산 고정·사전계획된 사다리 진입가)에서만, 손실 중 스탑완화 동반 추가는 구조적 금지.**

---

## 2. 피라미딩(불타기) 실무 상세 — 알고리즘

**3대 철칙 (전 출처 consensus [1] [8]):** ①확인된 강세에만 추가 ②추가는 이전보다 작게 ③매 추가 시 전체 포지션 스탑 상향.

**핵심 안전규칙 (non-negotiable):** *새 추가분의 리스크는 기존 포지션의 미실현 이익으로 전액 커버되어야 한다* [1]. → 첫 추가 전 이미 스탑을 BE 이상으로 올릴 수 있는 상태여야 함.

### 파라미터 (알고리즘 값)

- **추가 크기 비율** (초기=1.0 기준):
  - consensus 기본: **1.0 / 0.5 / 0.25 / 0.125** (각 절반) [1] [4]
  - conservative: 1.0 / 0.4 / 0.2 · aggressive: 1.0 / 0.6 / 0.4 [8]
  - 축소율 범위 **40~65%** 유지 [1]
- **추가 트리거** (3택1):
  - 고정 R거리: **+1R, +2R, +3R** 지점 [8]
  - 구조 확인: 직전 스윙고 돌파 / 저항→지지 리테스트 / 통합 돌파 [8]
  - 변동성 스케일: **1.5×ATR, 3×ATR, 4.5×ATR** 거리 [1] [8]
- **최대 피라미드 횟수:** 고정 상한 명시는 없으나 실무 **3~4단** [1]. 실질 상한 = 합산 리스크 캡이 자동 제어.
- **추가 후 재계산:**
  - **평단:** cum-VWAP로 상승(불리하지 않음 — 추세 확인 대가) [8]
  - **스탑:** **단일 무효화 레벨** — 레이어별 개별 스탑 금지. 전체를 원 초기스탑 또는 트레일 스탑 하나로 [8]. → 프로젝트 `TranchePlan`의 단일 plan_stop 설계와 정확히 일치.
- **"추가 = 새 셋업처럼 취급"** [1]: 각 추가는 낙관이 아니라 **고유 시그널**로 정당화. 트리거 미충족 시 추가 안 함.

### 합산 리스크 캡

- 전체 포지션 합산 리스크: 소매 **1.5~2%**, 프랍 1~1.5%, 초보 0.75~1% [1]
- 포트폴리오 heat(전 포지션 open risk 합) ≤ **5~6%** [3]
- 캡 도달 시 추세 강도 무관 추가 중단 [8]

---

## 3. 보유 중 모니터링 신호 (관리 루프 입력)

### ① 뉴스/공시 — **즉시 청산감 유형** (한국시장 특화)

consensus [1(profit warning)] [한국공시]: **큰 갭다운 유발 뉴스는 보유·희망 금지, 즉시 이탈** [1].

**한국시장 "즉시 청산" 공시 유형** (DART/KIND 소싱 가능 항목):
- **유상증자 / 전환사채(CB)·신주인수권부사채(BW) 발행** — 희석·오버행, "쉽게 주가 움직임" [한국공시]
- **감자 (자본감소)** — 매매거래정지 동반 [한국공시]
- **실적 악화 / profit warning** — 즉시 갭다운 위험 [1]
- **불성실공시법인 지정·관리종목·상장폐지 실질심사** (KIND 상장관리)
- **대량보유 변동(5% 룰) 대량 매도 신고** (DART) [한국공시]

> **알고리즘 형태:** 관리 루프가 매 폴마다 보유종목의 **DART 최신 공시 + 네이버 뉴스 velocity**(메모리 `reference-naver-datalab-probe` = 실시간 관심도 승자) 를 조회 → 위 유형 키워드 매칭 시 `NEWS_INVALIDATION` 액션. 봇 제약상 뉴스=텍스트 분류 필요 → 키워드 화이트리스트(유상증자/CB/BW/감자/관리종목/상폐/횡령·배임) 우선.

### ② 거래량 이상
- **클라이맥스(exhaustion)**: 신고가 + 이상 거래량 급증 후 반전 → 러너 청산 신호. 봇: 거래량 급증 + 상단 꼬리봉.
- **드라이업(dry-up)**: 거래량 위축 = 추세 동력 소진 → 트레일 타이트닝.
- (틱 없어도 일/분봉 volume으로 측정 가능)

### ③ 시장/섹터 반전 — 소프트 신호 (프로젝트 규율상 hard-gate 금지). 노출 축소 편향.

### ④ 레벨 이탈 **확인 규칙** (consensus 중요):
- **종가 확인 > 장중 터치** [3] [7]. 장중 순간 이탈(VI·스탑헌팅)은 무효화 오판 유발.
- 실무: **종가 기준 이탈** 또는 **연속 N봉 이탈** (N=1~2). 봇: 15:30 종가 확정 후 판정이 정석, 장중은 근사(`_intraday` 정직표기 — 프로젝트 기존 패턴과 일치).

### ⑤ 체결강도/호가 급변
- 실시간 호가/체결로 매도벽·체결강도 급락 감지. **틱 없어 정밀도 제한** → 현재가/호가 스냅샷 기반 근사만. `unverified` 정밀도.

---

## 4. 이익 보호 (Giveback / MFE)

- **MFE(최대 미실현 이익)** = 보유 중 도달한 최고 미실현 이익 [MFE출처].
- **Capture ratio** = 실현이익 / MFE. **>60% = 규율적 청산, <40% = 노이즈 청산(edge 유실)** [MFE출처]. 브레이크아웃/추세 ≥0.60, 평균회귀 0.40~0.50 목표.
- **Giveback 규칙 (알고리즘):** MFE 대비 **X% 반납 시 청산** 또는 **peak−N×R 반납 시 청산**. 조사 수치는 소스별 편차 → 프로젝트는 shadow로 캘리브레이트(prior-first). 실무 흔한 값: **고점 대비 30~50% 반납**(브레이크아웃), 타이트 러너는 20%.
- **데이트레이드 EOD**: 단타는 **15:20~15:30 종가 전 정리** (한국 정규장 15:30 마감·종가 단일가 고려). 오버나이트 갭 리스크 회피.

---

## 5. 손실 관리 — 선제 청산 / 시간 손절

- **선제 청산(진입논리 무효화):** 스탑 도달 전이라도 *진입 근거(thesis)가 깨지면* 즉시 청산 [7] [9]. "invalidation은 손실이 아니라 규율" [9]. → 봇 기존 `invalidation.py` veto와 정합.
- **"가장 먼저 틀렸다 인정" 규칙:** 무효화 레벨 = thesis가 객관적으로 틀렸음을 증명하는 가격 [9]. 감정(지루함/giveback 공포/FOMO)은 무효 사유 아님 [3].
- **시간 손절:** *가격이 통상 거래 주기를 넘겨 정체*하면 청산 — 모멘텀 thesis 만료 [7]. 봇: 진입 후 M봉/M일 내 +Y R 미달 시 청산. → 프로젝트 flow/09 time-stop과 정합.

---

## 6. 상태머신화 — 관리 결정 매트릭스 (산출물)

**상태(State):** `INITIAL` → `PARTIAL_1_TAKEN` → `RUNNER` (+ `PYRAMIDING` 병렬 플래그)

**입력:** (position, 현재가, R배수, DART공시, 뉴스velocity, volume, 시장regime, 레벨상태[종가확정])

| 상태 | 트리거 | 액션 | 스탑 재배치 |
|---|---|---|---|
| INITIAL | 이익 <+1R | 대기 | 원 초기스탑 |
| INITIAL | +1R 도달 | 50% 익절 → PARTIAL_1 | **BE로 이동** |
| INITIAL | 구조/ATR 추가 트리거 ∧ BE가능 | 피라미딩 add (0.5×) | 전체 단일스탑 상향 |
| PARTIAL_1 | +2R 도달 | 옵션 2차 부분(1/3) | 1R 레벨로 트레일 |
| PARTIAL_1 → RUNNER | +2R 초과 | 러너 유지 | 스윙로우/21EMA/Chandelier(3×ATR) 트레일 |
| RUNNER | 신고가+거래량 클라이맥스 | 러너 청산 | — |
| RUNNER | MFE 대비 X% 반납 | giveback 청산 | — |
| **any** | **DART 악재공시(유증/CB/감자/관리·상폐)** | **즉시 전량 청산 (NEWS_INVALIDATION)** | override |
| any | 무효화 레벨 **종가** 이탈 | 선제 전량 청산 | override |
| any | 시간손절 (M일 내 진전 없음) | 청산 | override |
| any | 데이트레이드 EOD (15:20+) | 단타 전량 정리 | override |
| any | 변동성 급증 (ATR spike) | 부분 손절(수량↓) | 리스크 예산 고정 |

**뉴스 모니터링 관리 루프 형태 (실무):** 매 관리 폴 → ①보유종목 DART 신규 공시 fetch → 키워드 화이트리스트 분류 → 악재면 즉시 override 청산 ②네이버 뉴스 velocity 급등 감지 → 관심(추세지속) vs 악재 판별. **KRX VI 발동 시:** 2분 단일가 정지 → 봇은 재개 후 호가/거래량 재평가 후 액션(즉시 반응 금지) [VI출처].

**한국시장 특화 처리:**
- **가격제한폭 ±30%**: 상한가 근접 시 러너 giveback 타이트(상방 소진), 하한가 갭다운은 유동성 증발 → 시장가 청산 슬리피지 감안.
- **VI(동적 3%/6%, 정적 전일종가±10%)** [VI출처]: 발동=2분 단일가. 봇은 발동 중 주문 판단 보류, 재개 후 재평가.
- **호가단위·15:30 마감·종가 단일가(15:20~15:30)**: EOD 정리는 15:20 전, 종가확정 무효화 판정은 15:30 후.

---

## 구현 우선순위 추천 (V3 즉시 반영 상위 5)

1. **BE-이동 + 50%@1R 부분익절 상태머신** — 전 출처 강한 consensus [1][2][3]. 러너 개념이 프로젝트 기존 scenario 레이어와 바로 배선됨. 데이터 제약 무관(가격만).
2. **DART 악재공시 관리 루프 즉시청산(NEWS_INVALIDATION)** — 한국시장 최대 갭리스크(유증/CB/감자/관리·상폐). 기존 `invalidation.py` veto·네이버 velocity probe 인프라 재사용. 실무 트레이더가 실제로 매 폴 하는 것.
3. **Chandelier(22, 3×ATR, 코스닥 소형주 5×) 러너 트레일** — 일봉 OHLCV만으로 완전 구현·look-ahead-safe(프로젝트에 이미 `chandelier` primitive 이식됨). ratchet-only가 SL 올리기만 원칙과 정합.
4. **레벨 이탈 종가확정 규칙 (장중=`_intraday` 정직표기)** — VI·스탑헌팅 오판 차단. 프로젝트 기존 `_intraday` 패턴과 동형.
5. **피라미딩 단일 plan_stop + 0.5× 축소 add** — 기존 `TranchePlan`(anti-martingale·단일 plan_stop)과 정확히 일치, "추가=새 셋업" 트리거만 추가하면 됨.

**보류(데이터/정밀도 게이트):** 체결강도/호가 급변(틱 없음 → 스냅샷 근사만, `unverified`) · 헤지(롱온리 구조상 자료 빈약) · giveback X% 정확값(shadow 캘리브레이트 대상, prior-first).

---

**Sources:**
- [1] [Traders Second Brain — Pyramiding](https://traderssecondbrain.com/guides/pyramiding-strategy) · [heygotrade](https://www.heygotrade.com/en/blog/what-is-pyramiding-in-trading/)
- [2] [ChartMini — Trade Management After Entry](https://chartmini.com/blog/trade-management-what-to-do-after-you-enter-2026)
- [3] [The Trapped Trader — Trailing/Partials/Breakeven](https://thetrappedtrader.com/learn/foundations/risk-management/9) · [ForexTester — Scaling In/Out](https://forextester.com/blog/scale-out-and-scale-in-trading/) · [Traders Second Brain — Take Profit Methods](https://traderssecondbrain.com/guides/take-profit-methods)
- [4] [StockCharts — Chandelier Exit](https://chartschool.stockcharts.com/table-of-contents/technical-indicators-and-overlays/technical-overlays/chandelier-exit)
- [5] [StratBase — ATR Trailing Stop](https://stratbase.ai/en/blog/average-true-range-trailing-stop) · [QuantifiedStrategies — Chandelier](https://www.quantifiedstrategies.com/chandelier-exit-strategy/)
- [7] [Airdrop Alert — Trade Invalidation](https://airdropalert.com/blogs/trade-invalidation-guide/)
- [8] [QuantStrategy — Pyramiding Golden Rules](https://quantstrategy.io/blog/the-3-golden-rules-for-pyramiding-success-entry-points/) · [LuxAlgo — Pyramiding](https://www.luxalgo.com/blog/pyramiding-strategies-scaling-into-trades-to-boost-returns/)
- [9] [Elite CurrenSea — Invalidation Point](https://elitecurrensea.com/education/determine-confirmations-invalidation-levels-on-price-charts)
- [MFE] [QuantifiedStrategies — MAE/MFE](https://www.quantifiedstrategies.com/maximum-adverse-excursion-and-maximum-favorable-excursion/) · [JournalPlus — MFE](https://journalplus.co/metrics/maximum-favorable-excursion/)
- [한국공시] [KIND 코스닥 공시·상장관리 해설서](https://kind.krx.co.kr/external/dst/reference/11499/) · [DART 대량보유 보고](https://dart.fss.or.kr/info/main.do?menu=310)
- [VI] [KB — VI 발동 조건](https://kbthink.com/stock/vi.html) · [KRX VI 발동종목 현황](http://data.krx.co.kr/contents/MDC/MDI/mdiLoader/index.cmd?menuId=MDC02021501)
- [1(profit warning)] [Cabot — 5 Rules Earnings Season](https://www.cabotwealth.com/daily/stock-market/rules-handling-earnings-season) · [Wikipedia — Profit Warning](https://en.wikipedia.org/wiki/Profit_warning)
