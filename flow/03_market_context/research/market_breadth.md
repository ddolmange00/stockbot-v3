# Market Breadth & Market Health 조사 — `market_context` 레이어 설계용

> 작성: 2026-06-20 · 조사 도구: X(twitter CLI) 실전 트레이더 + Codex(GPT-5.5 xhigh, 웹 검증 2-pass) + V3 실코드 grep
> 목적: 시장 폭/건강도 신호를 **어떻게 측정·정량화**해 자동매매 진입/랭킹에 쓰면 수익이 오르는가 + **KR(KOSPI/KOSDAQ) 특성**
> 규율: 모든 주장에 출처 인용. 미검증은 "미확인" 명시. 원칙 A(추정 금지)·원칙 G(측정 전 가중 금지) 준수.

---

## 0. 핵심 결론 (TL;DR)

1. **breadth는 "예언"이 아니라 "참여도/체력 묘사"다.** 강한 증거가 있는 것은 (a) **드문 breadth thrust**(심한 약세 직후의 급반등 신호)와 (b) **추세 필터**(지수 vs 200일선)뿐. "A/D선이 항상 천장을 예고한다", Hindenburg Omen, 임의의 다이버전스 라인은 **거짓신호가 많은 민담(folklore)** 수준 — V3에서 hard gate 금지, 측정용 soft feature로만.
2. **KR 핵심 특성 = 지수 ≠ 시장.** KOSPI는 삼성전자+SK하이닉스 반도체 쏠림으로 **지수가 오르는데 중앙값 종목은 빠지는** 구조가 만성화. 실측 예: 2026-06-19 KOSPI +2.5%인데 상승 ~250 / 하락 ~2,300 (하락이 상승의 **10배**) — 출처 @blazingbees. → **지수 한 줄로 시장을 읽으면 안 됨.** KOSPI/KOSDAQ 분리 측정 + 중앙값/등가중 수익 + 외국인·기관 수급 breadth가 필수.
3. **V3는 이미 substrate를 갖고 있다.** `MarketBreadthSnapshot`(A/D + top-N 집중도 + health 분류 STRONG/NORMAL/WEAK/DETERIORATING)와 `breadth_cohort.py`(RG-M1 forward edge 측정, day-level permutation)가 존재. 이번 조사의 결론은 **새 신호를 이 measure-first 축에 올려 forward edge가 증명된 것만 가중**하는 것(원칙 G).

---

## 1. 고전 Breadth 지표 — 공식·해석·증거등급

> 표기: `U_t`=당일 거래대상 보통주 유니버스, `A`=상승종목수, `D`=하락종목수, `UpVol`=상승종목 거래량 합, `DnVol`=하락종목 거래량 합. KR 생산 시 ETF/ETN/SPAC/우선주는 명시 전략이 아니면 유니버스에서 제외.

| 지표 | 공식 | 용도/파라미터 | 증거등급 |
|---|---|---|---|
| **A/D Line** | `ADL_t = ADL_{t-1} + (A−D)` | 광범위 참여도. 지수↑인데 ADL↓ = 좁은 랠리. A/D ratio=`A/D`, AD%=`(A−D)/(A+D)` | 진단용 유용. "천장을 예고"는 거짓신호 多 |
| **A/D Volume Line** | `ADVOL_t = ADVOL_{t-1} + (UpVol−DnVol)` | 매수/매도 압력. Up/Down Vol ratio=`UpVol/DnVol` | 압력 확인엔 good, 단 대형주 거래량이 지배 → 순수 breadth 아님 |
| **McClellan Oscillator** | `RANA = 1000×(A−D)/(A+D)`; `MCO = EMA19(RANA) − EMA39(RANA)` (10%/5% smoothing) | breadth의 MACD. thrust = MCO가 `<−50`→`>+50` | 정규화 양호. 변동 큼 → 컨텍스트용, 주문 트리거 X |
| **McClellan Summation** | `MSI_t = MSI_{t-1} + MCO_t` | 중기 regime. 일부 벤더 중립값 ~+1000 보정 | 느림·신호 적음 → 리스크 regime용 |
| **Zweig Breadth Thrust** | `ZBT = EMA10(A/(A+D))`; 신호 = `<0.40`→`>0.615`를 **10거래일 내** | 드문 강세 thrust. NYSE 원본; KR 재보정 필수 | **실무 기록 강함, 표본 작음** (§4) |
| **% Above MA** | `100×count(Close_i > SMA_N_i)/count(유효_i)`, N=20/50/150/200 | 20d=단기 과열, 50d=스윙, 200d=장기 regime. 밴드 50 중심 / 70·30 OB·OS | breadth feature 중 깨끗한 편, 사실상 추세/모멘텀 포착 |
| **New Highs/Lows** | `NetNH = NH52 − NL52`; HLLine 누적; `HighLowIndex = SMA10(100×NH52/(NH52+NL52))` | 장기 참여 강·약. >50 강세, >70 강함, <30 약함 | 전환점 근처 후행 |
| **Hindenburg Omen** | NYSE판: `NH/U>2.2%` ∧ `NL/U>2.2%` ∧ 지수 50일전보다 위 ∧ McClellan<0 ∧ `NH≤2×NL`, ~30거래일 유효 | 고점·저점 동시多 = 분열 시장 탐지 | **약함. 거짓양성 多** → "불안정 플래그"로만 |
| **TRIN / Arms Index** | `TRIN = (A/D) / (UpVol/DnVol)` | 단기 압력. `<1` 강세압력 `>1` 약세압력. raw `<0.5` 과열 `>3` 과매도, 10d SMA 밴드 ~0.8/1.2 | 단기·노이즈 多 → 추세필터와 병용 |
| **Breakaway Momentum (Deemer)** | `sum_10(A) > 1.97 × sum_10(D)` (변형 `sum_20(A)>1.72×sum_20(D)`) | 강력한 상방 thrust | **primary source 문서화** (§4) |
| **Whaley breadth thrust** | 실무판: `sum_5(A)/sum_5(A+D) > ~0.70` | 5일 급속 breadth surge | 공개 원공식 표준화 약함 → KR 자체검증 필요 |
| **10d Up-Volume Thrust** | `sum_10(UpVol)/sum_10(UpVol+DnVol)`; 트리거 `>0.80`(엄격 `>0.90`) | 거래량으로 thrust 확인 | 실무 증거, 90% days와 중복 |
| **Lowry 90% Days** | 90% Up Day = `UpVol/(UpVol+DnVol) ≥ .90` ∧ 상승 포인트 비중 ≥ .90 (90% Down 대칭) | 항복/축적 시퀀스 | 실무 도구, 벤더별 정의 차이 |
| **Breadth Divergence** | 예: 지수가 60일 신고가인데 ADL/`%Above50`/NetNH는 직전고점 못 넘음 | 리더십 협소화 측정 | 진단용, 정밀 타이밍 X. rolling-high로 정식화해 차트해석 편향 제거 |

**공식 출처 (Codex 웹검증):** StockCharts ChartSchool — [A/D Line](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line), [A/D Percent](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-percent), [A/D Volume](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-volume-line), [TRIN](https://chartschool.stockcharts.com/table-of-contents/market-indicators/arms-index-trin), [McClellan Oscillator](https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-oscillator), [Summation Index](https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-summation-index), [High-Low Index](https://chartschool.stockcharts.com/table-of-contents/market-indicators/high-low-index), [Percent Above MA](https://chartschool.stockcharts.com/table-of-contents/market-indicators/percent-above-moving-average); McClellan Financial — [EMA 10%/5% = 19/39-day 계산](https://www.mcoscillator.com/learning_center/kb/mcclellan_oscillator/Calculating_the_McClellan_Oscillator/); Deemer — [Breakaway Momentum](https://www.walterdeemer.com/bam.htm); Investopedia — [Zweig Breadth Thrust](https://www.investopedia.com/terms/b/breadth-thrust-indicator.asp).

> **⚠️ 다중공선성 경고 (가장 중요한 설계 함정):** A/D Line · McClellan · %Above50 · High-Low · thrust들은 **대부분 같은 "참여도 상태"의 다른 변환**이다. 13개를 다 넣으면 13개 독립 신호가 아니라 1~2개 잠재인자를 13번 센 것. → V3에선 **소수의 비상관 축**(참여도·거래량 압력·집중도·신고저·수급)만 측정하고 FDR(`breadth_cohort`/`tag_edge_report`)로 진짜 edge만 살림.

---

## 2. Breadth를 넘어선 Market Health / Risk-Regime 지표

| 레이어 | 공식 / 메트릭 | 시작 용도 |
|---|---|---|
| **지수 추세** | `Close/SMA50 − 1`, `Close/SMA200 − 1`; golden cross `SMA50>SMA200`, death cross 반대 | 이진 regime 또는 연속 리스크 배수. **추세필터는 breadth 민담보다 증거가 넓음** |
| **등가중 vs 시총가중** | `R_cap = Σ w_i r_i`, `R_eq = mean(r_i)`, `Spread = R_cap − R_eq` | 양수 spread = 대형 리더가 중앙값 종목 압도 (= 쏠림) |
| **집중도** | `HHI = Σ w_i²`, `EffectiveN = 1/HHI`, `TopKWeight = Σ_topK w_i`, 기여도 `Σ_topK(w_i r_i)/R_cap` | "소수 종목이 지수를 끌고 가는가" 정량화 |
| **중앙값 건강도** | `median_return`, `%positive`, `%below_20d/60d`, `median_drawdown_from_252d_high` | **KR에서 지수보다 중요** |
| **조정/약세 breadth** | `%Correction = count(DD_i ≤ −10%)/U`, `%Bear = count(DD_i ≤ −20%)/U` | 직접적 시장 건강 게이지 |
| **변동성 regime** | `RV_N = sqrt(252)×stdev(log(C_t/C_{t-1}), N)`; EWMA `σ²_t=(1−λ)r²_t+λσ²_{t-1}`, 일간 `λ≈0.94` | 리스크 사이징·스톱폭·최대노출 |
| **내재변동성** | KR proxy = **V-KOSPI 200**(KOSPI200 옵션 내재변동성). raw 레벨 말고 **percentile rank** 사용 | 리스크 regime |

**추세필터 증거:** Faber의 tactical allocation 논문 — 단순 MA 리스크 필터로 위험조정수익 개선·드로다운 감소 보고. 단, KR의 모든 국소 MA/breadth 게이트가 작동한다는 증명은 아님. 출처 [Faber SSRN](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461).

---

## 3. KR 실전 트레이더가 실제로 보는 신호 (X 1차 출처)

> 한국 시장 참여자가 **실제로 쓰는** market context. 학술이 아닌 실전 관찰 — 그래서 KR 특수성을 직접 드러냄.

- **지수↑ vs breadth 붕괴 (핵심 현상)** — @blazingbees「머니플로우」2026-06-19: "코스피는 2.5% 상승, 코스닥은 −3% 하락... **상승 종목 수는 250여개뿐, 하락 종목 수가 2,300개로 하락이 상승 대비 10배**... 코스피 지수는 9,285pt로 9,300 턱밑인 것과 대조." (likes 156) → 지수 한 줄이 시장을 완전히 가린 실측. (tweet 2067810725398184267)
- **쏠림(concentration)을 위험신호로 인식** — @PolarisLog 인용 KB증권 이은택: "지금 코스피는 삼성전자, SK하이닉스 같은 반도체만 끌고 가는 극단적 쏠림장... 건강하지 못한 상승이라는 비판" (likes 350). @mercy_kwonu: "오를 때는 안 오르다가 내릴 때는 더 많이 내리는 종목들이 현재 70%도 넘는다." → 실전 트레이더 답글 다수가 "쏠림 = 리스크 관리" 반응. (2067885850277384338, 2067820737537409413)
- **외국인 보유비중을 sentiment regime 게이지로** — @miwoo2505: "실시간 코스피 외국인보유비율 40.92%, 역사적고점인 IT버블 44.12%에 근접" (likes 27). @Livermore_LM: "코스피를 움직이는 가장 큰 힘... 외국인의 무게는 압도적. 삼성전자 외국인 지분 약 49%... 최근 외국인 19거래일 연속 매도." → **외국인 순매수/보유율이 KR의 1차 regime 변수.** (2067806310205476981, 2068133551045071066)
- **KOSPI/KOSDAQ 수급 분리 (breadth의 수급 버전)** — @newwwwwwow: "코스닥지수 3.01% 하락... 개인이 3,928억 순매수, 외국인·기관은 각각 1,323억·2,650억 순매도." → 같은 날 두 시장의 자금 흐름이 정반대 = **KOSPI·KOSDAQ 따로 측정해야 하는 직접 근거.** (2067652142903803914)
- **MSCI 이벤트發 대형주 쏠림 가속 전망** — @dubidubabap: "MSCI 자금은 '싸 보이는 소외주'를 하나하나 사지 않음. 시가총액·유동시총·거래대금·지수 비중을 봄... 주도주는 더 주도주가, 소외주는 더 소외." → 외국인 패시브 구조가 breadth 협소화를 구조적으로 강화. (2068275094519177345)
- **ADR을 변수로 인식** — @tmmrwseoul: "ATR은 최근 14일, ADR은 최근 20일의 변수값. 불변값이 아닌 변수... 변동성을 죽이며 셋업을 만들고 있었다면 이 숫자는 왜곡된다." → 실전에서 ADR(평균일간변동률, 종목레벨)을 시장상황 보정에 사용. (2066879353007349879 인접; ADR 트윗 2066859773602177075)
- **KR 자동매매 커뮤니티가 이미 "시장 게이트"를 운영** — @DeepDive_KR「지표견 자동매매봇 개발일기」: "요즘 시장 상황이 안 좋다 보니 **시그널 기반 매수도 대부분 시장 게이트에서 차단**되고 있는데요." → KR 리테일 봇이 시장필터로 진입을 막는 실사례(V3 regime gate와 동형). (2038854737081389469)

**유튜브 (제목·채널·videoID, 자막은 YouTube SABR 차단으로 본문 추출 실패 — 미확인):**
- `U9kE6icTfR8` 「코스피 사상 첫 9000선 돌파! 화려한 지수 뒤 깊어진 소외감… 순환매 전략」 한국경제TV — 지수 신고가가 광범위 소외를 가린다는 본 주제와 정확히 일치(제목 기준).
- `8o84N3ffj9U` 「널뛰는 2차전지주에 코스닥 급락… 투자 쏠림이 변동성 키워」 YTN — 쏠림→변동성 증폭(제목 기준).
- 영문: `x5fCzaK6Mj8` (Trade Risk, market internals/breadth), `mfQZChKW9uI`·`xHi9RCBopeE` (Dave Keller, McClellan) — 자막 미확보, 제목 레벨 참조만.

---

## 4. 실증 증거 — 무엇이 진짜 edge이고 무엇이 민담인가 (Codex 웹 2-pass 검증)

### Zweig Breadth Thrust (ZBT)
- **공식**: `EMA10(A/(A+D))`가 `<0.40`에서 `>0.615`로 10거래일 내 상승.
- **Zweig 원본**: Investopedia가 "Zweig에 따르면 1945~2000년 14회, 평균 +24.6%, 평균 ~11개월"로 정리. **판정: reputable secondary, 책 원문 직접검증 아님.**
- **Carson/Detrick 인용**: Investopedia 2025-04-25 — 2025-04-24 ZBT 완료, "최근 80년 19회, **6개월 평균 +14.8% / 12개월 +23.4%, 전부 상승**"(Detrick 자료 인용). Business Insider 동일 이벤트는 "1945년 이후 18회, 6m +15.3% / 12m +24.0%"(확정 전 18회 vs 후 19회 차이).
- **반례/주의**: McClellan Financial은 1928~2015 장기샘플에서 ZBT 성과를 "great 11 / meh 4 / horrible 12"로 **혼재** 분류. → **"항상 맞는다"는 표본·정의 의존. post-WWII 표본에서만 강함.**
- **판정: 드문 강세 thrust로 실무 기록 강함, 단 표본 작고 미국/NYSE 중심.** KR 적용 시 임계값(0.40/0.615/10일) 재보정 필수.

### Breakaway Momentum (Walter Deemer)
- **공식**: `sum_10(A) > 1.97 × sum_10(D)`. Deemer 공식 페이지에 1949-07-14~2023-01-12 신호 나열, "WWII 이후 25회"(2016-03-11은 20-day ratio 특례 → 엄격 10-day는 **24회**).
- **forward(페이지 게재 @twillo1 표)**: 대략 1개월 +3.3% / 3개월 +7.9% / 6개월 +14.0% / 1년 +20.7%. **단 1987·1992 음수 사례 존재 → 100% 적중 아님.**
- **판정: 신호 정의·횟수 primary source 문서화. forward 표는 게재되었으나 제3자 미감사.** 출처 [walterdeemer.com/bam.htm](https://www.walterdeemer.com/bam.htm).

### % Stocks Above 200-DMA (forward 예측력)
- **검증 결과**: "<15~20%면 forward return이 얼마"라는 **정확한 표(NDR/SentimenTrader/학술)는 공개웹에서 검증 실패.** MarketWatch가 NDR Ed Clissold "multicap basket 70%가 200DMA 위" 식의 **상태 해석**만 인용 — 극단 저점 forward-return 표 아님.
- **판정: "극단 저 breadth → 좋은 forward return"은 그럴듯한 capitulation thesis지만 exact threshold/return은 unverifiable folklore에 가까움.** → V3에선 hard gate 금지, **측정용 soft feature**로만.

### McClellan 구성상수
- McClellan Financial 공식: 10% Trend=19-day EMA, 5% Trend=39-day EMA(`2/(n+1)` 관계). RANA `=(A−D)/(A+D)`(×1000 정수화), Oscillator = `EMA19(RANA)−EMA39(RANA)`. **판정: primary source well-documented.** 출처 [mcoscillator.com](https://www.mcoscillator.com/learning_center/kb/mcclellan_oscillator/Calculating_the_McClellan_Oscillator/), [StockCharts](https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-oscillator).

### 증거등급 종합
- **강함**: 심한 약세 직후의 드문 thrust(Zweig·Breakaway, post-WWII 표본) + 지수 추세필터(200일선).
- **중간**: %Above200, High-Low Index, Summation Index — "예언"이 아니라 **참여도/추세 상태 묘사**로서.
- **약함**: "A/D선이 천장 예고", Hindenburg Omen, 임의 다이버전스 라인 — 거짓양성 多. 불안정 경고로만.

---

## 5. 자동매매 적용 — breadth를 어떻게 "쓰는가" + 실패모드

### 적용 패턴 (강→약 권장 순)
1. **이진 disaster gate (심한 regime 한정):** 예) 지수 < SMA200 ∧ %Above200 < 30 ∧ High-Low Index < 30 ∧ 실현변동성 percentile > 80. **신규 롱만 차단, 청산/관리는 무접촉.**
2. **연속 리스크 배수 (position size multiplier):** 예) `risk_mult = 0.35 / 0.70 / 1.00 / 1.15` (bad / weak / normal / thrust regime). hard on/off보다 부드러움.
3. **랭킹 틸트:** 후보의 섹터 breadth와 시장 breadth가 일치하면 소량 soft boost.
4. **플레이북 셀렉터:** weak breadth → mean-reversion/방어, strong breadth → 돌파. (V3의 archetype 선택과 동형)
5. **post-thrust 상태:** ZBT/BAM 후 1~3개월 후보 recall 확대·숏 편향 축소. **단 무지성 전종목 매수 금지.**

### 실패모드 (반드시 가드)
- **다중공선성** — §1 경고. 상관 신호 묶음을 독립 신호로 착각.
- **rare-signal 과적합** — thrust는 신호가 너무 적어(수십 년 24~19회) 백테스트 통계력 빈약. KR 표본은 더 작음.
- **look-ahead** — 당일 종가 breadth를 장중에 쓰면 누수. 장중엔 "직전 완료봉 breadth"만.
- **survivorship/stale universe** — 상장폐지·신규상장으로 유니버스가 날마다 바뀜. delisted가 사라지며 breadth 왜곡.
- **유니버스 오염** — ETF/ETN/우선주가 advancers/decliners 카운트에 섞임.
- **거래량 지배** — UpVol/DnVol을 대형주가 장악 → "순수 breadth" 아님.
- **KR 가격제한(±30%)** — limit-down 무체결 프린트로 "종가-종가 breadth"가 폭락을 가릴 수 있음 → near-limit 카운트 별도 측정.

---

## 6. KR(KOSPI/KOSDAQ) 시장 구조 — breadth 적응

### KRX 사실 (출처 인용)
- **KOSPI**: KRX 본보드 시총가중 종합지수, 1980-01-04 기준 100. ([KRX](https://global.krx.co.kr/contents/GLB/02/0201/0201010100/GLB0201010100.jsp))
- **KOSDAQ**: 스타트업/SME·기술성장(IT/BT/CT) 시장 → **리테일/소형성장 성격**, KOSPI와 자주 디커플. ([KRX](https://global.krx.co.kr/contents/GLB/02/0201/0201010301/GLB0201010301.jsp))
- **일일 가격제한 ±30%** (2015-06-15부터, 레버리지 ETF 배수 예외). ([KRX](https://global.krx.co.kr/contents/GLB/06/0602/0602010201/GLB0602010201T5.jsp))
- **V-KOSPI 200** = KOSPI200 옵션 내재변동성(KR의 VIX 대응). ([KRX](https://global.krx.co.kr/contents/GLB/02/0201/0201040301/GLB0201040301.jsp))

### KR 데이터 가용성 (pykrx/KRX 실코드 확인 — Codex)
- **일별 advancers/decliners 계산 가능**: pykrx가 KRX `MDCSTAT01602`(전종목 등락률) 호출, `FLUC_TP`·`FLUC_RT` 필드로 상승/하락 카운트 산출. (`pykrx/website/krx/market/core.py:232`)
- **투자자별 종목 순매수 가용**: 시장/종목별 투자자 거래대금·순매수 상위 — 구분에 `기관합계`·`개인`·`외국인` 포함 → **수급 breadth 산출 가능.** (`pykrx/stock/stock_api.py:1002`)
- **종목별 외국인 지분율 가용** (예: 삼성전자 특정일 55.53%) — 단 **KOSPI aggregate 40%+ 시계열은 KRX/FSS/BOK primary로 미확인** (개별→집계 직접 계산 필요). (`stock_api.py:432`)
- **미확인**: KOSPI top-2/top-10 정확 비중·삼성전자 지수 내 가중치(공개 KRX factsheet 미도달) → **하드코딩 금지, 날짜별 직접 산출**(원칙 A).

### KR 적응 설계 (이 조사의 핵심 시사점)
1. **KOSPI·KOSDAQ·KOSPI200·KOSDAQ150 분리 측정** 후 선택적 결합. 한 지수 breadth로 다른 시장 판단 금지(§3 디커플 실측).
2. **쏠림 직접 측정**: `R_cap − R_eq`(시총가중−등가중 수익), `median_return`, top-2/top-5 기여도. → 삼성전자+SK하이닉스 반도체 주도 랠리(지수↑·중앙값↓)를 직접 포착. **이것이 KR breadth의 1순위 축.**
3. **가격제한 카운트 추가**: `limit_up_pct`, `limit_down_pct`, `near_limit_down_pct`. 무체결 limit-down이 가린 폭락 탐지.
4. **수급 breadth 추가**: `% 외국인 순매수>0 종목`, `% 기관 순매수>0 종목`, 시장·섹터별 순매수금액/유동시총. → KR은 외국인 수급이 1차 regime 변수(§3).
5. **외국인 보유율을 sentiment regime 게이지로** (gauge, gate 아님): 역사적 고점 근접(IT버블 ~44%) = 과열 라벨. 단 aggregate 시계열은 직접 산출·검증 후.

---

## 7. V3 현 상태 매핑 + 갭 (실코드 grep)

V3는 이미 measure-first breadth substrate를 갖고 있다:

- **`v3_discord/scanner/market_breadth.py`** — `MarketBreadthSnapshot`: `advance_count`/`decline_count`/`unchanged_count`/`advance_decline_ratio`/`top_n_concentration_pct`/`member_count`. `MarketBreadthParams`(ad_strong=2.0·ad_normal=1.2·ad_weak=0.8·top_n_concentration=10·concentration_pct_max=40.0·min_members=20). `_classify_health` → STRONG/NORMAL/WEAK/**DETERIORATING**.
  - **이미 §6의 쏠림 포착이 부분 구현**: top-heavy override = `concentration_pct ≥ 40 ∧ ad_ratio < 1.2 → DETERIORATING`(시총가중 지수가 소수 대형주로 오르는데 대다수 종목 lag). `concentration_pct is None`(시총 부재)이면 narrowness 단정 안 함(honest UNMEASURABLE). → §6-2 쏠림 측정의 1차 구현.
- **`v3_discord/scanner/datasources/krx_breadth_provider.py`** — `KrxMarketBreadthProvider.get_market_breadth() → MarketBreadthSnapshot | None`(§6 KRX 데이터 가용성과 정합).
- **`v3_discord/scanner/reject_tracker/breadth_cohort.py`** — RG-M1: `provenance.market_regime`(scan-time breadth health)를 **읽기만** 하고 forward hit-rate와 Spearman rho + **day-level permutation** 유의성 측정. day-clustering이 confound가 아닌 SIGNAL이라 day 단위 셔플(올바른 측정 단위). **verdict 시점 재계산 금지**(RG-M1 Codex caveat = look-ahead 차단).
- **`v3_discord/scanner/signal_enrichment/breadth.py`** — 후보에 breadth health 스탬프(cohort 축).

**갭 (이 조사가 제안하는 후속, 전부 family={} measure-first):**
1. **KOSPI/KOSDAQ 분리** — 현 snapshot이 단일 유니버스면 시장별 분리 측정 축 추가.
2. **`R_cap − R_eq` + median_return + top-K 기여도** — top_n_concentration_pct(현재 cap share)는 "비중"만 측정, "기여 수익"은 미측정 → 쏠림의 수익 버전 추가.
3. **수급 breadth** (% 외국인/기관 순매수>0) — `kis_frgnmem_provider.py`가 이미 있음, 종목별→시장 집계 축으로.
4. **가격제한 카운트** (limit_down_pct/near_limit) — KR 특수, 폭락 마스킹 탐지.
5. **%Above MA(50/200)** — 추세 참여도, snapshot에 미존재. 단 §4에서 forward 예측력은 folklore → **측정만, gate 금지.**
6. **thrust 신호(ZBT·BAM)** — KR 재보정 임계값으로, 신호 희소성 때문에 **장기 데이터 누적 후** 측정.

전부 `breadth_cohort` 동형 forward edge(day-level permutation·FDR) 통과 후에만 가중(원칙 G).

---

## 8. 수치 파라미터 후보 (사후 튜닝용 — 측정 전 신뢰 금지)

> 모두 **시작값**일 뿐. KR forward edge 측정 후 보정. 출처: McClellan/Zweig/Deemer 공식(§1·§4) + V3 현 `MarketBreadthParams` + Codex 권장.

| 파라미터 | 시작값 | 근거 |
|---|---|---|
| A/D ratio strong / normal / weak | 2.0 / 1.2 / 0.8 | V3 현행 `MarketBreadthParams` |
| top-N 집중도 / cap-share 임계 | top-10 / ≥40% | V3 현행 (DETERIORATING override) |
| min_members (측정 하한) | 20 | V3 현행 (이하 honest None) |
| McClellan EMA | 19-day(10%) / 39-day(5%) | McClellan Financial primary |
| RANA 스케일 | ×1000 | StockCharts 표준 |
| ZBT 임계 | EMA10, <0.40→>0.615, 10거래일 | Zweig 원본 (KR 재보정 대상) |
| Breakaway Momentum | sum_10(A) > 1.97×sum_10(D) | Deemer primary |
| %Above MA 윈도우 / OB·OS 밴드 | 20·50·200 / 70·30 | StockCharts 표준 |
| New-High/Low 윈도우 | 52주 / HLIndex SMA10 | StockCharts 표준 |
| TRIN OB·OS / 10d 밴드 | <0.5 · >3 / ~0.8 · 1.2 | StockCharts 표준 |
| 실현변동성 윈도우 / EWMA λ | N=20 / λ=0.94 | RiskMetrics 표준 |
| risk_mult (bad/weak/normal/thrust) | 0.35 / 0.70 / 1.00 / 1.15 | Codex 권장 시작값 |
| disaster gate (신규 롱 차단) | 지수<SMA200 ∧ %Above200<30 ∧ HLIndex<30 ∧ RV pctile>80 | Codex 권장 (청산 무접촉) |
| 외국인 보유율 과열 라벨 | 역사적 고점 근접(IT버블 ~44% 참고) | @miwoo2505 실측 (aggregate 직접 산출 필요) |

---

## 9. 출처 목록

**X (1차, 실전 KR 트레이더):** @blazingbees(2067810725398184267, 머니플로우 지수↑breadth↓ 실측), @PolarisLog(2067885850277384338, KB증권 쏠림 인용), @miwoo2505(2067806310205476981, 외국인 보유율 40.92%), @Livermore_LM(2068133551045071066, 외국인=최대변수), @newwwwwwow(2067652142903803914, 코스닥 수급 분리), @dubidubabap(2068275094519177345, MSCI 대형주 쏠림), @tmmrwseoul(2066859773602177075, ADR=변수), @DeepDive_KR(2038854737081389469, 지표견 시장게이트), @mercy_kwonu(2067820737537409413, 70% 소외주).

**웹 (Codex 검증):** StockCharts ChartSchool(공식), McClellan Financial(EMA 상수), walterdeemer.com(BAM), Investopedia(ZBT), Faber SSRN 962461(추세필터), KRX global(KOSPI/KOSDAQ/가격제한/V-KOSPI), pykrx 소스(KR 데이터 가용성).

**V3 실코드:** market_breadth.py · krx_breadth_provider.py · breadth_cohort.py · signal_enrichment/breadth.py.

**미확인(명시):** Zweig 책 원문 14회/+24.6% (secondary만) · %Above200 극단값 forward-return 정확 표(folklore) · KOSPI aggregate 외국인 40%+ 시계열 · KOSPI top-2/top-10·삼성전자 지수 가중치 · 유튜브 자막 본문(SABR 차단).
