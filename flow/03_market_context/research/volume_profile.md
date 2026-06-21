# 매물대 · 거래량 프로파일 (Volume Profile) — market_context 레이어 조사

> 대상: STOCKBOT V3 `market_context` (flow/03_market_context). 작성 2026-06-20.
> 핵심 질문: POC/Value Area/HVN/LVN/naked POC/overhead supply를 **어떻게 측정·정량화**해 자동매매의 진입·랭킹에 넣으면 수익률이 오르는가? KOSPI/KOSDAQ 특성은?
> 규율(원칙 A/E/G): 모든 사실 주장에 출처 인용. 미확인은 "미확인" 표기. 봇 로직 가중은 forward 측정 후(family={} 우선).
>
> **이미 존재하는 V3 자산**: `v3_discord/scanner/specialists/overhead_supply.py` = daily-OHLCV uniform-imputed 매물대(천장) 디텍터. POC/VA/HVN/LVN/naked POC는 **미구현 = 이 조사의 신규 후보**. (grep `value_area|point_of_control|naked_poc|hvn|lvn` → 0 hit; overhead_supply.py만 존재.)

---

## 0. 요약 (대표님 1분 브리핑)

- **Volume Profile = 가격축 거래량 히스토그램**(시간축 아님). 기간 T 동안 각 가격대(bin)에 체결된 거래량을 누적 → 어느 가격에 거래가 쌓였는지("매물대")를 본다.
- **5대 구성물**: ①POC(최대 거래 가격) ②Value Area(거래량 70% 구간, VAH/VAL) ③HVN/LVN(고/저 거래량 노드) ④naked POC(미터치 POC = 자석 가설) ⑤overhead supply(현재가 위 매물벽 = 저항).
- **작동 근거 = auction market theory + disposition effect**: 많이 거래된 가격 = "공정가치(fair value)" → 회귀·지지/저항. 현재가 위 매물 = 손실/본전 매도 대기 물량(disposition effect의 학술 근거가 가장 단단함, Odean 1998 / Grinblatt-Han 2005).
- **V3 데이터 현실**: KIS REST는 **과거 체결틱(tick-by-tick VAP) 미제공**(미확인이지만 V3 probe 증거 없음). **당일 1분봉은 가능**(`FHKST03010200`, V3 `kis_minute_records.py` 검증). → 두 갈래: ⓐ전수 universe = **일봉 imputed VP**(싸다, 이미 보유) ⓑtop-N 후보만 = **분봉 imputed VP**(정확).
- **신규 추가 우선순위(value/risk, Codex)**: ①POC+거리 ②VAH/VAL+in-value 플래그 ③LVN 갭 ④naked POC ⑤profile shape. 전부 family={} 측정-우선.
- **KR 특성**: ±30% 일일 상하한이 imputed VP를 왜곡(상한가일 봉의 거래량을 high-low 전체에 퍼뜨리면 거짓). 호가단위(tick)가 bin 하한. KR 리테일 "매물대" 문화가 강해 **행동적 salience는 있으나 그 자체가 alpha는 아님**(원칙 G).

---

## 1. 핵심 방법론 (작동 원리 + 정확한 산식)

### 1.1 히스토그램 구성 (기본 정의)

기간 T, 가격 bin `B_j = [l_j, u_j)`. 각 bin의 누적 체결량:

**틱/체결 데이터가 있을 때 (이상적):**
```
H_j = Σ_t  q_t · 1[p_t ∈ B_j]      # q_t=체결수량, p_t=체결가
```

**일봉 OHLCV만 있을 때 (V3 현실 — imputation):**
```
H_j = Σ_i  V_i · overlap([Low_i, High_i], B_j) / (High_i − Low_i)
```
각 봉의 거래량 `V_i`를 그 봉의 [저가,고가]에 **균등 분배**(maximum-entropy 근사) 후 bin에 누적.
- 출처: Sierra Chart "Volume by Price"는 historical daily chart에서 OHLCV만 있으면 고저 범위 내 가격별 평균 volume으로 나눈다고 명시하고, 이 방식이 intraday/tick 대비 **정확도가 낮다**고 경고. (sierrachart.com/index.php?ID=141&Name=Volume_by_Price)
- 출처: TradingView "Volume Profile — basic concepts" = 지정 기간·가격대별 거래 활동을 histogram으로 표시; 주식은 trade volume 사용. (tradingview.com/support/solutions/43000502040)
- **V3 `overhead_supply.py`가 정확히 이 식**(line 148-153: `overlap = min(b.high, bin_lo+bin_width) − max(b.low, bin_lo)`, `vols[i] += b.volume * (overlap/span)`).

### 1.2 POC (Point of Control)
```
POC = argmax_j H_j        # 가장 많이 거래된 가격 bin의 중앙값
```
- 동률 tie-break 필요(결정론). Sierra Chart: profile 중앙에 가까운 level, 다시 동률이면 lower level. (sierrachart.com `TimePriceOpportunityCharts`)
- 정의 출처: POC = 주어진 세션/구간/분포에서 단일 최다거래 가격. (gocharting.com/blog/volume-profile/point-of-control-trading-guide; buildix.trade naked-poc guide)

### 1.3 Value Area (VA), VAH/VAL — 70% 확장 알고리즘
```
target = α · ΣH,  기본 α = 0.70
VA = {POC}
loop:
   위쪽 인접 미편입 row 와 아래쪽 인접 미편입 row 의 H 비교
   → volume 큰 쪽 row 를 VA 에 편입 (큰 쪽의 "다음" row 로 포인터 이동)
   누적 volume ≥ target 이면 stop
VAH = VA 최고가 row,  VAL = VA 최저가 row
```
- POC에서 시작해 위/아래 중 거래량 큰 쪽으로 번갈아 확장하는 표준 절차. Sierra·TradingView 모두 이 POC-outward expansion 설명. (sierrachart.com `TimePriceOpportunityCharts`; tradingview.com/43000502040)
- 70% = "1 표준편차" 근사로 설명됨(buildix.trade: "approximately 70% of all traded volume (based on one standard deviation)"). **α=70%는 convention** → V3는 tag-only, 68/80% 대안 측정.

### 1.4 HVN / LVN (High / Low Volume Node)
스무딩된 `H_j`에서 local maxima(HVN)/minima(LVN):
```
HVN_j:  H_j > H_{j−1}  ∧  H_j ≥ H_{j+1}  ∧  prominence_j ≥ θ
LVN_j:  두 HVN 사이 local minimum  ∧  H_j ≤ min(좌peak, 우peak)·ρ
```
- 후보값(Codex): θ = `1.5–3.0 × median_bin_volume` 또는 `prominence ≥ 3–8% of total volume`; ρ = `0.35–0.60`.
- 해석 출처: TradingView = HVN은 fair value/consolidation zone(균형, 양방향 거래 충분), LVN은 빠르게 통과한 unfair area(가격이 머물지 않음). (tradingview.com/43000502040)
- V3 `overhead_supply.py`는 prominence-peak(`_is_local_max` line 213) + half-prominence 병합(line 180-186)으로 HVN zone을 이미 추출 — POC/LVN만 추가하면 됨.

### 1.5 Naked POC / Virgin POC (미터치 POC)
- 정의: 과거 세션의 POC가 이후 봉의 `[low, high]`에 **한 번도 닿지 않은** 상태. (optionstradingiq.com "Anatomy of the Volume Profile and the Virgin POC"; buildix.trade)
- "자석(magnet)" 가설: 가격이 미터치 POC로 회귀하는 경향. **수치 주장**: "approximately 80% of Naked POCs get revisited within 10 trading sessions" — **출처가 도출 방법 미공개**(buildix.trade가 "Historical data shows"라고만 명시, 검증 불가). → **UNVERIFIED as predictive edge**, V3는 tag로 측정 후 판단.

### 1.6 Overhead Supply (현재가 위 매물)
```
overhead_idx = {j : bin_lo_j ≥ price}         # 현재가 위 bin만(straddle bin 제외)
strength = (Σ zone bins) / total_vol  ∈ (0,1]
dist_atr = (zone_lo − price) / ATR
```
- 현재가 위 거래량 질량 = 잠재 손실/본전 매도 물량의 proxy = 저항. V3 `overhead_supply.py`가 이걸 구현(HEAVY/LIGHT/CLEAR, strength≥0.15 ∧ dist≤1ATR ∧ zone≥3세션 → HEAVY).

### 1.7 변종 (variant)
| 변종 | 정의 | V3 적합성 |
|---|---|---|
| **Fixed Range VP** | 명시 시작-끝 구간(swing leg, gap 후, 박스권) | 적합 (완료봉 구간 지정) |
| **Visible Range VP** | 차트 viewport 종속 | **금지** — 화면 상태가 feature를 바꿈(비결정론) |
| **Session VP** | 하루/세션 단위 | day trading context 적합(분봉 필요) |
| **Composite profile** | 20/60/120일 완성 lookback 전체 | swing/scanner 적합(V3 기본) |
| **Developing profile** | 오늘 장중 계속 변함 | look-ahead 위험 — timestamped minute only + incomplete flag |
| **Market Profile / TPO** | volume 아님, **time-price opportunity**(가격대 체류 시간, 알파벳) | 별개 축. Sierra가 TPO≠Volume POC 구분. (sierrachart.com) |
| **VWAP bands** | `VWAP = Σ(price·vol)/Σvol`, 시간축 평균선 | VP와 직교(VWAP=평균체결가, VP=가격대별 거래량 분포). (investopedia.com/ask/answers/031115) |

---

## 2. 왜 작동하는가 (microstructure 근거)

- **Auction Market Theory / fair value**: 시장이 오래·많이 거래한 가격 = "수용된 가치(accepted value)". VA 안 = 균형, VA 밖 = 불균형. acceptance(머묾) vs rejection(빠른 이탈)으로 가격 발견. (tradingview.com/43000502040; internationaltradinginstitute.com "acceptance to rejection")
- **POC mean reversion**: 가격이 VA 밖으로 이탈했으나 acceptance가 없으면 POC로 회귀(실무 가설, 정량 근거 약함 — buildix.trade도 "statistical tendency"만).
- **HVN 지지/저항**: 과거 대량거래 = 재방문 시 체결 의사 + 손익분기 매물 → 가격 정체.
- **LVN breakout**: 거래 빈 구간 = resting interest 적음 → 빠른 통과(돌파 가속).
- **Overhead supply = "trapped buyers"**: 현재가 위에서 산 사람들 → 본전·손실 회피 매도 압력. **이 메커니즘이 학술적으로 가장 단단함**(§6 disposition effect).

---

## 3. 자동화용 정량화 (핵심 — 스캐너가 종목·일별로 계산할 피처)

Codex 제안 + V3 패턴 정합. 전부 `family_scores={}`로 tag만 emit, forward 측정 후 가중.

**거리·위치 피처:**
- `poc_price`, `poc_dist_pct = (close − poc)/close`, `poc_dist_atr = (close − poc)/ATR14`
- `vah`, `val`, `va_width_pct = (VAH−VAL)/close`, `va_width_atr = (VAH−VAL)/ATR14` ← **VA width = 변동성/regime proxy**(좁으면 압축, 넓으면 확산)
- `in_value_flag = (VAL ≤ close ≤ VAH)` ← 가치권 내/외
- `nearest_hvn_above_dist_atr`, `nearest_hvn_below_dist_atr`
- `nearest_lvn_above_dist_atr`, `lvn_gap_through_score`(위로 LVN 갭 = 돌파 시 빈 공간)

**overhead supply (V3 기존 + 확장):**
- `overhead_volume_share_katr = (Σ H_j: close < mid_j ≤ close+k·ATR) / ΣH` ← 위 k·ATR 안의 매물 비율
- `overhead_supply_strength = Σ_{mid_j>close} H_j · exp(−(mid_j−close)/(λ·ATR)) / ΣH` ← **지수감쇠 가중**(가까운 매물에 가중)
- `nearest_overhead_zone = [lo, hi, strength]` (V3 OverheadSupplyResult과 동일)

**naked POC / shape:**
- `naked_poc_flag`, `naked_poc_side(above/below)`, `naked_poc_dist_atr`
- `profile_shape ∈ {D, P, b, double}` (§3 shape 분류 아래)

**confidence 피처(반드시):**
- `profile_confidence`: tick/intraday=1.0 / minute=0.8 / daily_uniform=0.35–0.55 / close_point=0.2–0.35
- `profile_data_source ∈ {tick, minute, daily_uniform, daily_triangular, close_point}` ← 영속 필수(측정 시 source별 stratify)

### Profile shape 분류 (Codex 후보, risk 높음 → 후순위)
- `D-shape`: 단일 우세 HVN, `|skew| < 0.3`, 깊은 LVN 분할 없음 = 균형/박스
- `P-shape`: 상단 무거움+하단 꼬리, `skew < −0.5`, `POC > profile_mid` = 매집/상승 후 균형
- `b-shape`: 하단 무거움+상단 꼬리, `skew > 0.5`, `POC < profile_mid` = 분산/하락 후 균형
- `double_distribution`: 두 HVN을 LVN이 분리, `LVN_vol < 0.5·min(peak)` ∧ peak 거리 `> 1 ATR`

### 일봉 imputation 3방식 (V3가 선택해야 함)
| 방식 | 식 | 장점 | 단점 |
|---|---|---|---|
| **uniform [low,high]** | 거래량을 고저에 균등 | max-entropy, V3 기본, 가정 최소 | 미체결 intraday 가격에도 거래량 도포 |
| **triangular / OHLC-weighted** | close·typical price 근처 가중 | 일부 regime서 현실적 | 가정 주입(과적합) |
| **close-as-point** | 종가 1점에 전량 | intraday 환각 없음 | intraday S/R 소실, 종가동시호가 과대 |
→ **권장 기본 = uniform**(V3 이미 채택). triangular/close는 측정 비교용 대안.

---

## 4. 수치 파라미터 후보 (사후 튜닝용 — 고정 alpha 아님)

| 파라미터 | 후보 범위 | 비고 |
|---|---|---|
| bin 개수 | `24 / 50 / 100` | 또는 `bin_width = max(호가tick, ATR14·0.25–0.75, close·0.25–0.75%)` |
| bin_width 하한 | `호가단위(tick)` | bin_width < tick 무효(§5) |
| composite lookback | `20d`(단기 swing) / `60d`(기본) / `120d`(중기 매물, V3 현재) | |
| Value Area % | `70%`(표준) / `68%` / `80%` | tag-only, 비교 측정 |
| HVN prominence θ | `1.5–3.0 × median_bin_vol` 또는 `3–8% of total` | V3 `prominence_mult=1.5` |
| LVN valley ρ | 인접 HVN peak의 `35–60%` 미만 | |
| near-node 거리 | day `≤ 0.25–0.5 ATR` / swing `≤ 0.5–1.0 ATR` | V3 `heavy_dist_atr=1.0` |
| naked POC 유효 horizon | `5 / 10 / 20 세션` | 터치 후 만료/감쇠 |
| heavy strength | `0.10–0.20` (zone_vol/total) | V3 `heavy_strength=0.15` |
| min_zone_sessions | `3` (단일 spike 가드) | V3 채택 |
| `_MAX_BINS` | `600` (tiny bin 병리 상한) | V3 채택 |

⚠️ **이 knob들은 전부 고위험 과적합 표면**(bin count, VA%, prominence, ATR threshold). reject_tracker/forward verdict 통과 전 랭킹 가중 금지(원칙 G, "AUC 0.49 함정").

---

## 5. 한국 시장 (KOSPI/KOSDAQ) 특성

### 5.1 호가단위(tick) ↔ bin 상호작용
KR 보통주 호가단위 (V3 `common/utils/kr_tick.py` 검증 — 2023-01-25 개편, Samsung POP + Hanwha 출처 수렴, 코스피·코스닥·코넥스·NXT **동일 격자**):

| 가격대(원) | 호가단위(원) |
|---:|---:|
| < 2,000 | 1 |
| 2,000 ~ < 5,000 | 5 |
| 5,000 ~ < 20,000 | 10 |
| 20,000 ~ < 50,000 | 50 |
| 50,000 ~ < 200,000 | 100 |
| 200,000 ~ < 500,000 | 500 |
| >= 500,000 | 1,000 |

- **bin 규칙**: bin 가장자리를 호가단위에 정렬, `bin_width < tick` 무효. 가격대가 bin 범위 내에서 tick 밴드를 넘으면 가변 tick 격자 또는 bin 중앙값 기준 라운딩.
- ⚠️ KRX 영문 global guide PDF는 구(pre-2023) 표 + 일일제한 15% 오기 → **stale, 미채택**(V3 kr_tick.py가 정정 기록). ETF/ETN/ELW는 별도(미확인) — V3 universe는 보통주.

### 5.2 ±30% 일일 상하한이 imputed VP를 왜곡
- 상한가/하한가 일은 거래가 제약된 가격 근처에 집중. **일봉 uniform 분배는 그 거래량을 고저 전체에 거짓 도포** → 가짜 HVN.
- **권장**: `limit_hit_day` 플래그 → confidence 격하 또는 그 세션은 분봉 필요. (V3 측정 시 source별 stratify와 정합.)
- gap 빈번(KOSDAQ 소형주) → 갭 구간은 LVN으로 잡힘(정상), 단 봉 자체 거래량은 갭 양끝에 분배되어 노이즈.

### 5.3 KR 리테일 "매물대" 문화 (행동적 salience, alpha 아님)
- KR 리테일은 **매물대(가격대별 거래량 / 본전매물)를 광범위하게 읽음** — 키움 영웅문·삼성 mPOP HTS의 "매물대 차트"(수평 price-by-volume 히스토그램). **HTS 기본 산식·lookback의 하드 출처는 미확인**(Codex/조사 모두 1차 문서 확보 실패). best estimate: **주식수(share volume) 기준**(거래대금이면 보통 별도 "거래대금" 표기), lookback은 차트 표시 구간/사용자 설정 봉수 기반(추정).
- X(트위터) 실사용 증거(KR 트레이더가 POC/매물대 용어 실사용):
  - @Yonsei_dent: "VRVP 상의 POC level인 26k 부근에서 횡보 지속" (id 1696308544423797030) — VRVP(Visible Range VP)·POC를 한국어로 실거래 맥락에 사용.
  - @thisisnotyadong: "박스 매물대 poc 리테스트 작업이 필요하지 않을까" (id 2044604253935944110) — "매물대 = 박스" + "POC 리테스트" 동일축 사용.
  - @showmethebit: "수평 매물대 도달 / 추세의 바닥 / 찰나의 거래량 발생" (id 1989194505170612450) — 매물대 도달+거래량 동반을 진입 근거로.
- YouTube KR 강의 다수(매물대 매매법): "차트보이TV"(ti_s__sVbCA), "블록캠퍼스 — 단타로 매일 15만원 매물대 매매법"(ewhBdoueLaE), "엘리트강사 — 언제 사고 팔지 매물대 차트"(gAHq42EQ4YE), "주식단테 20년차트고수 — 지지저항 매물대"(CtdLV3VWuV8).
  - ewhBdoueLaE 자막 핵심(KR 리테일 매물대 플레이북): "매물대 = 수많은 거래가 이루어진 구간 = 지지저항 밀집 → 박스권 횡보 → 박스 하단 롱/상단 숏은 위험, **근거 중첩(매물대 + 패턴 + 직전 지지저항 라인)** + **명확한 손절** + **리테스트(되돌림) 진입**이 핵심." → V3의 **confluence(level_confluence) + invalidation + scenario(풀백/리테스트)** 레이어와 정확히 동형. (block캠퍼스/최코인, video ewhBdoueLaE)
- **함의(원칙 G)**: "리테일이 본다"를 alpha로 쓰지 말 것. 그 가격이 **행동적으로 salient**하다(자기실현적 S/R 가능)는 이유로만 사용, edge는 forward 측정으로 확정.

### 5.4 거래원/수급 vs Volume Profile vs 거래대금
- **거래원/수급**(외국인·기관 순매수) = "누가 샀나"(행위자·시간 flow). **Volume Profile** = "어디서 거래됐나"(가격-위치 inventory). → **별개 피처**. confluence는 `overhead_supply_heavy AND foreign_net_sell` 같은 교차로.
- **거래량 vs 거래대금**: 표준 주식 VP = **주식수(share volume)** 기준(TradingView 명시). KR 횡단면 스캐너 랭킹엔 거래대금 변종 `KRW_H_j = H_j · bin_mid`도 유용하나 share-volume POC와 **섞지 말 것**(별도 명명). V3 `overhead_supply.py`도 거래대금 history 부재로 **주식수 가중**(line 9-10 명시).

---

## 6. 학술 / 실증 근거

**가장 단단한 학술 다리 = "Volume Profile 알파"가 아니라 reference-price / disposition-effect 압력:**
- **Odean (1998), disposition effect**: 투자자는 이익을 손실보다 더 빨리 실현. 12월 외 기간에 winner가 loser보다 약 60% 더 자주 매도됨. (en.wikipedia.org/wiki/Disposition_effect 경유 — 원논문 Odean "Are Investors Reluctant to Realize Their Losses?" Journal of Finance 1998, 효과크기는 위키 경유라 **세부 계수 UNVERIFIED**)
- **Grinblatt & Han (2005), capital gains overhang**: 미실현 이익/손실(reference price 대비)을 모멘텀과 연결. = "trapped buyers가 저항을 만든다"의 학술 기초. (en.wikipedia.org/wiki/Disposition_effect 경유)
- **Frazzini (2008)**: disposition effect를 뉴스 후 underreaction과 연결.
- **Ferris, Haugen, Makhija (1988)** "Predicting Contemporary Volume with Historic Volume at Differential Price Levels: Evidence Supporting the Disposition Effect," Journal of Finance — **제목·출처는 JSTOR에 실재 확인**(jstor.org/stable/2328191), 단 접근 페이지에서 **전체 계수는 UNVERIFIED**. ← 이것이 "과거 가격대별 거래량이 현재 거래·저항을 예측"의 가장 직접적 실증.

**Volume Profile 자체의 predictive edge:**
- naked POC "80% revisit / 10 sessions"(buildix.trade) = **도출 방법 미공개 = UNVERIFIED**.
- 한 플랫폼이 prior-day VA 대비 value-edge/POC-stretch reversion 이벤트의 realized hit-rate를 95% CI로 로깅하나, "explicitly not a backtest and not a forecast"(descriptive only)라 명시. (WebSearch 결과)
- → **결론: VP는 alpha가 검증된 신호가 아니라, disposition-effect라는 견고한 행동 메커니즘의 "관측 가능한 proxy"**. V3는 measure-first로 forward edge를 직접 확정해야 한다.

---

## 7. 자동화 함정 (pitfalls)

- **look-ahead**: composite는 완료봉만. developing intraday profile은 timestamped minute only + incomplete flag(원칙 A). V3 overhead_supply.py가 이미 완료봉 계약(`bars`=결정시점까지, line 115-117).
- **survivorship**: 상장폐지·거래정지 종목을 backtest universe에 포함하거나 universe bias 명시.
- **corporate action**: OHLC·volume split-aware 조정(미조정 시 가짜 노드).
- **imputed VP 신뢰도**: 일봉-imputed << 분봉 << tick. `profile_data_source` 영속 + source별 stratify 측정 필수.
- **thin liquidity (KOSDAQ 소형)**: 빈 bin 다수 → `min_total_turnover`, `min_nonzero_bins`, `min_zone_sessions`(단일 spike가 가짜 HVN 되는 것 차단, V3 이미 적용).
- **overfitting**: bin count·VA%·prominence·ATR threshold 전부 고위험 knob → family={} 유지, forward verdict 통과 후만 가중.
- **±30% 상한가일**: `limit_hit_day` 플래그 + confidence 격하(§5.2).

---

## 8. V3 적용 시사점 (market_context 레이어)

**현황**: `overhead_supply.py` = 일봉 uniform-imputed 매물대 천장(HEAVY/LIGHT/CLEAR). POC/VA/HVN/LVN/naked POC 미구현.

**데이터 2단 구조 (Codex, V3 파일 검증):**
- **ⓐ 전수 universe = 일봉 imputed VP** (싸다, 이미 보유). 매일 daily-OHLCV panel 1회 append → 로컬 계산. (cold-start 120일 profile은 per-symbol history 필요 — "1 call" 아님, warm rolling cache일 때만.)
- **ⓑ top-N 후보(20–30개)만 = 분봉 imputed VP** (정확). KIS `inquire-time-itemchartprice`(`FHKST03010200`, V3 `common/market_data/kis_minute_records.py` 검증: cntg_vol=분당거래량, 30봉/page newest-first, 390분 full session = ~13 page/종목). **당일/최근 거래일만**(date 파라미터 없음 → N일 백필 UNVERIFIED). 보유종목은 별도 always-refresh.
- ⚠️ KIS REST는 **과거 tick-by-tick VAP 미제공**(V3 probe 증거 없음 = UNVERIFIED/unavailable 취급). 분봉 VP도 "진짜 VAP" 아닌 더 미세한 imputation(분당 거래량을 그 분의 고저에 분배).

**신규 추가 우선순위 (value/risk, Codex 랭킹):**
1. **POC + distance-to-POC** — value 高 / risk 低. `POC = argmax_bin(vol)`, `dist = (price−poc)/ATR`. 기존 히스토그램 재사용, 거의 공짜.
2. **VAH/VAL + in/out-of-value** — value 高 / risk 中低. 70% 확장. 70%는 convention → tag-only.
3. **LVN breakout gap** — value 中 / risk 中高. "위가 비었다" path context. min width·prominence 없으면 과적합.
4. **naked/virgin POC magnet** — value 中 / risk 高. sessionized 분봉 profile + 이후 high/low touch 추적 있어야 정직. 일봉-imputed로는 tag만.
5. **profile shape (P/b/D/double)** — value 低 / risk 高. 재량·과적합 큼. 후순위.

**구현 규율(원칙 G·D·A)**: 전부 `family_scores={}`로 emit, forward validation 전 랭킹/activation 가중 금지. `profile_confidence`·`profile_data_source` 영속. bin 하한=호가단위. `limit_hit_day` 격하. signal_unit_registry 등록 → tag_edge_report day-stratified 자동측정(V3 measure-first substrate 재사용). naked POC·shape는 분봉 source 확보 후.

**confluence(V3 기존 레이어와 결합)**: ewhBdoueLaE(KR 강의)·X 증거가 보여주듯 매물대 단독이 아니라 **매물대 + level_confluence(직전 지지저항) + scenario(풀백/리테스트) + invalidation(명확 손절)** 중첩이 KR 리테일 실전 플레이북. V3는 이미 level_confluence/scenario/invalidation 보유 → POC/VA를 이 축에 **measure-first 코호트로 추가**(VP가 confluence를 강화하는지 forward 측정).
