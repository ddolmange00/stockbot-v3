# 테마 Heat · 순환매 · 자금 쏠림 (주도 테마 식별) — market_context 레이어 조사

> 목적: STOCKBOT V3의 `market_context` 신호 레이어 설계용 심층 조사.
> 핵심 질문: **이 시장맥락 신호를 어떻게 측정·정량화해 자동매매의 진입/랭킹에 활용하면 수익률이 오르는가? KR(KOSPI/KOSDAQ) 특성은?**
> 규율: 모든 주장에 출처 인용. 확인 못 한 것은 **[미확인]** 표기. 추정 금지(원칙 A).
> 조사일: 2026-06-20. 도구: Twitter/X(실전 트레이더), WebSearch(학술/방법론), Codex GPT-5.5 xhigh ×2(심층 정리), KRX/KIS 공식 데이터 확인.
> ⚠️ YouTube 자막: yt-dlp 2025.05.22가 YouTube SABR 스트리밍 강제로 자막 추출 실패(영상 제목만 확보, 본문 미확보 → **[자막 미확보]** 표기). 관련 영상 ID는 §8에 기록.

---

## 0. 핵심 결론 (한 줄 요약)

**테마 heat는 스캐너의 hard gate(진입 차단)가 아니라 후보의 "환경 점수"인 soft market-context 레이어로 둔다.** KR 시장은 개별 종목 장기 모멘텀이 약하고(오히려 반전), **테마/업종 단위 상대강도 + 거래대금(turnover) 집중 + breadth + 대장주 지속성**이 실전·학술 양쪽에서 더 견고하다. 모든 신호는 관측 시점 저장 후 `T+30m / EOD / T+1 / T+3` forward net-of-cost로 검증(measure-first, family 비움).

학술 근거 핵심:
- **개별주 모멘텀은 한국에서 약하거나 반전(reversal), 그러나 산업/업종 모멘텀은 견고** — Moskowitz & Grinblatt (1999) "Do Industries Explain Momentum?" J.Finance 54:1249-1290: 개별주 모멘텀의 상당 부분이 산업 모멘텀으로 설명되며, 산업 모멘텀은 size/B-M/개별 모멘텀/미시구조 통제 후에도 수익성 유지. **산업 모멘텀 수익은 "가장 크고 유동성 높은 종목"에서 나온다.** ([Wiley](https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00146), [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Do-Industries-Explain-Momentum))
- KR 실증: "Portfolios based on individual stock momentum exhibit a **reversal effect**, while industry momentum strategies show no significant effects... reversal in individual stocks is strongly attributable to firm-specific factors" — Momentum and reversal effects in the Korean stock market, Investment Analysts Journal Vol.54 No.4 (2024/2025). ([ResearchGate](https://www.researchgate.net/publication/388410691_Momentum_and_reversal_effects_in_the_Korean_stock_market), [T&F](https://www.tandfonline.com/doi/full/10.1080/10293523.2024.2448054))
- KR 모멘텀은 universe 의존: KOSPI50 대형주 universe가 모멘텀 성과를 약화시켰고 외국인 거래 패턴이 관련 — "Momentum universe shrinkage effect in price momentum" ([arXiv 1211.6517](https://arxiv.org/abs/1211.6517))

→ **함의: 개별주를 쫓지 말고 "테마/업종 단위 RS + 거래대금 집중 + 대형·유동 종목의 대장주 지속성"을 측정 축으로.**

---

## 1. Cross-sectional 모멘텀 & 섹터 상대강도 (RS)

### 작동원리
테마/섹터 g의 상대강도를 시장 대비로 측정. 개별주가 아닌 **그룹(테마/업종) 단위**가 핵심(§0 학술 근거).

### 정의 (look-ahead-safe: 완료봉만, 장중은 해당 timestamp까지 누적값만)
- 테마 수익률: `R_g,L = Σ_i w_i · r_i,L`, `r_i,L = ln(P_i,t / P_i,t-L)`
- **가중치 w_i = equal-weight + 거래대금 cap 권장** (시총가중은 삼성전자/하이닉스 단일 대형주에 지배됨 — Codex 지적, KR 특수성)
- 상대강도: `RS_g,L = R_g,L − R_mkt,L` 또는 `Δ ln(Index_g / Index_mkt)`
- 랭크: `RS_rank_g = percentile_rank(RS_g,L across themes)`
- Residual momentum(시장·섹터 beta 제거): `r_i,t = α + β_m·r_mkt,t + β_s·r_sector,t + ε_i,t`; `resmom = Σ decay_k·ε_{t-k}` — 한국에서 개별주 raw 모멘텀이 반전이므로 residual/그룹화가 중요.

### RS-rating (O'Neil/IBD)
정확한 상용 공식은 비공개. **"52주 상대성과 percentile rating(1–99)"으로 해석**하고, V3는 단기형(`5D/20D/60D`)으로 별도 측정 권장(Codex). 원조 IBD RS-rating은 장기(12개월) 가중. → KR 단타·스윙엔 단기 RS가 더 적합.

### 수치 파라미터 후보 (사후 튜닝용)
- lookback `L`: intraday `30m, 60m`; daily `1D, 3D, 5D, 10D, 20D, 60D`
- EWMA half-life: `3D, 5D, 10D`
- hot threshold: `RS_rank ≥ 80 / 90 / 95`
- rotation-up(개선 진입): `RS_rank 50 이하 → 80 이상` within 3–5 sessions

### KR caveat
- 개별주 모멘텀 universe 의존(KOSPI50 대형주는 모멘텀 약화, [arXiv 1211.6517]). → 테마/업종 레벨 + 유동성 조정 설계.
- 거래대금이 raw return보다 attention proxy로 우월(아래 §3).

---

## 2. 섹터/테마 순환매 탐지 (RRG · breadth · 자금 집중)

### 2.1 RRG-style relative rotation
Julius de Kempenaer(2004–05) 개발. 상대강도(x축)와 그 변화율/모멘텀(y축)을 2D 평면에. ([StockCharts ChartSchool](https://chartschool.stockcharts.com/table-of-contents/chart-analysis/chart-types/relative-rotation-graphs-rrg-charts))
- `rel_g,t = Index_g,t / Index_mkt,t`
- `RS_ratio_g = zscore(EMA(rel_g, n))` (x축, >100/>0 = 상대강세)
- `RS_mom_g = zscore(ROC(EMA(rel_g, n), m))` (y축, 상대강도 변화 속도)
- 4사분면(시계방향 회전): **Leading**(강+가속) → **Weakening**(강+감속) → **Lagging**(약+감속) → **Improving**(약+가속)
- 파라미터: `n = 10/20D`, `m = 3/5D`. 1M(4주)=단기 회전, 3M(12주)=중기, 6M(26주)=구조적([WebSearch RRG]).
- **로버스트성: 단독 alpha는 약함. 상태분류/시각화 용도가 적합(Codex 랭킹: RRG 5위/8).** → "Improving 진입, Weakening 익절 강화" 같은 state label로.

### 2.2 Leadership breadth (테마 내부 폭)
- `breadth_up_g = #{i∈g: r_i,t > 0} / N_g`
- `new_high_g = #{i: close_i ≥ rolling_high_i,60D} / N_g`
- `above_vwap_g = #{i: price_i > vwap_i} / N_g`
- hot: `up% ≥ 60/70%`, `above_vwap ≥ 60%`

### 2.3 자금 쏠림 = turnover 집중도 (HHI)
DOJ/CFI 표준 HHI = 점유율 제곱합. ([DOJ](https://www.justice.gov/atr/herfindahl-hirschman-index), [CFI](https://corporatefinanceinstitute.com/resources/valuation/herfindahl-hirschman-index-hhi/))
- 테마별 거래대금: `turnover_g = Σ_i price_i·volume_i`
- 점유율: `share_g = turnover_g / Σ_all turnover`
- **테마간 집중**: `HHI_theme = Σ_g share_g²` (높으면 시장 자금이 소수 테마에 쏠림)
- **테마내 집중**: `HHI_within_g = Σ_i (turnover_i/turnover_g)²` (높으면 단일주 squeeze/crowding)
- hot: 테마 turnover share top 5% 또는 `HHI zscore ≥ 2`; 내부 crowding: `top1 share ≥ 40%`, `top3 ≥ 70%`
- crowding 측정에서 inverse-HHI = "effective dimensionality" 개념도 유효([Acadian](https://www.acadian-asset.com/investment-insights/systematic-methods/misplaced-anxiety-a-reassessment-of-crowding-in-systematic-investing)).

### KR caveat (핵심)
- **테마 태그 중복** → 거래대금 중복 집계 금지. `allocated_turnover_i = stock_turnover_i · theme_weight / Σ(active theme weights for i)` 로 배분(Codex).
- **단일 대장주만 오른 테마는 "주도 테마"가 아니라 "단일주 집중"으로 분리** → `single_leader_event` 태깅(active member <3 또는 top1 turnover share ≥55%).
- 장중 누적 HHI ≠ EOD HHI. 장중 스캔이 EOD 거래대금 보면 look-ahead.

---

## 3. KR 자금흐름/관심도 proxy (거래대금이 왕)

### 3.1 거래대금 surge — KR attention proxy의 핵심
한국장은 raw volume보다 **거래대금**이 관심도 proxy로 우월. 실전 트레이더가 일관되게 "거래대금 상위" 필터 사용:
- @trend_tiger_ (likes 4128): "거래대금 상위 100 중 신고가 '이제 막' 뚫은 종목 산다 (시총 상위 100 이내면 더 좋음) → -10% 손절 → +20%부터 trailing" ([X](https://x.com/trend_tiger_/status/2058217761386672509))
- @studying_stock (likes 1505): "삼성증권 <테마 스크리닝>·<실시간 거래상위>에서 52주 신고가 + <정규장순위> 거래대금 필터 비교" ([X](https://x.com/studying_stock/status/2047506361156862104))
- @Livermore_LM (70억 트레이더 인용, likes 1935): "거래대금 높은 종목" 첫 원칙 ([X](https://x.com/Livermore_LM/status/2063217551472202126))

정의:
- `turnover_z_i = zscore(log(turnover_i,t), lookback=60D)`
- `turnover_rvol_i = turnover_i,t / median(turnover_{t-20:t-1})`
- 테마 단위: `Σ turnover_i` 후 동일
- 파라미터: `turnover_rvol ≥ 2/3/5`, `turnover_z ≥ 1.5/2/3`

### 3.2 투자자별 순매수 집중 (외국인/기관)
- `flow_type,g = Σ net_buy_value_type,i` (type = foreign/institution/retail)
- 정규화: `flow_intensity = flow_type,g / turnover_g` 또는 `/ free_float_mcap_g`
- 지속성: `flow_persist = EMA(sign(flow), 3D/5D)`
- 파라미터: foreign/inst `flow_intensity ≥ 10/20/30% of turnover`; `3D 누적 flow > 0`
- 실전: @NNN_INV "외국인·기관 순매수 순위에 **반복** 등장 종목 리스트"(likes 367, [X](https://x.com/NNN_INV/status/2049769719889305962)); @working_00_home "외인 집중 매수 5섹터: 반도체·원자력·전력기기·2차전지·…"([X](https://x.com/working_00_home/status/2067966952191262999))
- **외국인 지배력**: 코스피 시총 외국인 비중 38.3% 역대최고(2026-06, @Techni_ssu likes 14 [X](https://x.com/Techni_ssu/status/2068247729273516398)); 삼성전자 외국인 지분 ~49%(@Livermore_LM [X](https://x.com/Livermore_LM/status/2068133551045071066)). → KOSPI 대형 테마는 외국인 순매수 지속성이 결정적.

### 3.3 상한가/급등 clustering, VI
- `limit_up_count_g`, `ret_gt_10_count_g`, `VI_count_g` 를 `N_g`로 정규화
- KR 가격제한폭: **2015-06-15에 ±15% → ±30%로 확대**, 확대 후 intraday volatility 증가 실증 ([arXiv 1805.04728](https://arxiv.org/pdf/1805.04728))
- 파라미터: limit-up count ≥2 또는 구성원 ≥10%; 급등 count `ret > +7/+10/+15%`

### 3.4 테마 레벨 VWAP/OBV/OFI
- VWAP: `Σ price·volume / Σ volume` (기관 execution benchmark)
- OBV: 상승마감일 volume 누적+, 하락마감일 −
- **OFI 주의(원칙 A)**: 진짜 OFI는 호가잔량(best bid/ask depth) 필요. **현 입력이 가격/거래량뿐이면 OFI 명명 금지 → `trade-signed volume proxy`로 별도 표기**(Codex).

### KR caveat
- **KOSDAQ 테마주: 개인 거래대금 먼저, 외국인/기관 부재 or 후행** → KOSDAQ에선 flow 신호 약·잡음. KOSPI 대형 테마는 flow 지속성 중요.
- 정치 테마: 수급/뉴스 비정상, 상한가 후 익일 체결 가능성 급락.

---

## 4. 테마 리더십 (대장주 식별 · lead-lag)

### 4.1 대장주(Leader) 스코어 — 0~100 (default weight는 TUNABLE)
`LeaderScore = 25·RS + 20·TurnoverShare + 15·TurnoverPace + 15·PriceQuality + 15·Persistence + 10·MarketAttention`
- `RS`: 테마 내 수익률 percentile + 시장 대비 초과
- `TurnoverShare = turnover_i / Σ_{j∈g} allocated_turnover_j`
- `TurnoverPace = 현재 거래대금 pace / 20일 동일시각 평균`
- `PriceQuality`: VWAP 위 + 고가 대비 이탈 작음 + 신고가
- `Persistence`: 최근 30분 중 top3 유지 비율
- `MarketAttention`: 거래대금/등락률/조회상위/VI 등 ranking 노출
- 판정: top1 LeaderScore + `turnover_share ≥ 25/35%` 또는 5항목 중 3개 이상 테마 내 1위. **대장주 없으면 theme label만 hot, 종목 chase 금지.**

worked example(Codex): HBM 6종목 10:30 — A(+7.2%, turnover share 42%, pace 3.8×, VWAP+1.1%, 고가이탈−0.8%, 40분 top1) = **86점** vs B(+10%지만 share 12%, 고가이탈−5%, VWAP 이탈) = **63점** → A가 대장(높은 등락률 ≠ 대장).

### 4.2 장중 대장 handover (오전 → 오후)
순간 역전이 아님. **challenger가 8점↑ 우위를 20분 지속 + 최근 30분 테마 거래대금 25%↑ 흡수 + 기존 대장 VWAP 이탈 or 고가−3%↑** 일 때만 handover 인정(Codex). → "오전 대장/오후 대장" 별도 저장.

### 4.3 Lead-lag (후발주 따라잡기)
- `corr_k = Corr(ret_leader[t−k], ret_laggard[t])`, `k = 1,3,5,10,30min`
- **correlation보다 event study가 낫다**: "대장주 +1.5 ATR 또는 +5% 돌파 & VWAP 위 유지" 시점 이후 laggard `5/15/30/60m net return` 측정.
- **로버스트성 낮음(Codex 랭킹 6위)**: 비용 차감 후 약해질 가능성. naive market-order는 bid-ask spread로 이익 소멸 가능. 후발주는 평균회귀가 아니라 **확산 confirmation** 필요.
- 실전 경고: @coin_anywhere_9 "코스닥이 코스피 신고가 잔치에 뒤늦게 들썩 = 전형적 순환매 후반부, **늦게 타면 설거지**"([X](https://x.com/coin_anywhere_9/status/2068139605120200937))

---

## 5. 과열/순환매-OUT (crowding & exhaustion)

### 작동원리
Momentum crash 연구(AQR): 정상 환경에선 momentum 강하나 급반등/전환 환경에선 과거 loser 급등으로 momentum crash. ([AQR Momentum Crashes](https://www.aqr.com/Insights/Research/Journal-Article/Momentum-Crashes)) KR 테마는 반대편 = "과열 테마의 breadth 붕괴 + 순환매 이탈".

### 측정 체크리스트 (Codex, 수치 TUNABLE)
- leader 1일 +20%↑ 또는 2일 +35%↑
- 테마 거래대금 pace 5×↑인데 상승종목 비율 <40%
- top1 거래대금 share ≥55%
- VWAP 위 비율 50% → 35% 이하로 하락
- 대장주 고가 대비 −4%↑ + VWAP 이탈
- **주변주/저유동 KOSDAQ만 후발 급등, 핵심 대형주는 신고가 실패** (= 순환매 후반부)
- VI 반복 후 체결 가능 호가 얇음
- weak close: `close_location = (close−low)/(high−low) < 0.35` + 고거래대금
- breadth divergence: theme index 신고가인데 breadth_up/above_vwap/new_high 미확인
- flow divergence: 가격↑인데 외국인/기관 flow 음수 or retail-only spike

### 액션 (숏이 아니라 진입억제)
- exhaustion 50–69: 신규 size 0.5×, stop을 VWAP/1ATR로 당김
- ≥70: 신규 진입 block, 보유만 trailing
- ≥85: add 금지, partial exit, 종가베팅 금지

실전: @Trader_Jesse_ "코스피 7000 돌파했지만 시장 내부는 더 좁아졌다 = 삼전+하이닉스가 끌고 대부분 못 따라옴 = 건강하지 않다"([X](https://x.com/Trader_Jesse_/status/2051918974909395329)); @skjs1357 "쏠림 또 쏠림... 장초반 폭락 때 기존 주도섹터 줍는 것이 수익"([X](https://x.com/skjs1357/status/2061731220963402128))

### KR caveat
상한가/VI가 crowding을 더 오래 지속 → fade 빨라도 체결 안 되거나 익일 갭손실. 정치 테마는 exhaustion 후 새 루머로 재점화 → direct fade 금지에 가까움.

---

## 6. Regime/Breadth 게이팅 (테마 모멘텀이 통하는 환경인가)

### 정의
- `ADR = (advancers+1)/(decliners+1)` (실전: @gunbameeee "ADR 100↑ 상승장 골고루, 100↓ 쏠림" [X](https://x.com/gunbameeee/status/2009097239432695841))
- AD Line: `AD_t = AD_{t−1} + advancers − decliners` (누적 breadth, [StockCharts](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line))
- Up-volume: `AD_volume_pct = (adv_vol − dec_vol)/total_vol`; 70%↑ = 강한 매수압 ([StockCharts AD Volume Percent](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-volume-percent))
- 상태: `risk_on = ADR_5D > 1.2 & upvol_5D > 0.55 & KOSPI/KOSDAQ > MA20`; `narrow_theme = theme heat 높은데 시장 breadth 약함`; `risk_off = ADR_5D<0.8 & upvol_5D<0.45`
- 파라미터: ADR `1.1/1.2/1.5`; up-vol `55/60/70%`; `%above MA20 = 45/50/60%`

### KR caveat
- KOSPI는 대형주 몇 개가 지수 왜곡 → **KOSDAQ breadth가 테마 환경을 더 잘 반영**할 수 있음. 둘 다 별도 계산.
- NXT 연장세션은 정규장 breadth와 분리(프리 08:00–08:50, 메인 09:00:30–15:20, 애프터 15:40–20:00 — [Nextrade](https://www.nextrade.co.kr/), 단 세부시각 **[미확인 — probe 필요]**).

---

## 7. 학술 매핑 (단기 KR 테마 trading으로의 변환)

| 학술 | 원래 horizon | KR 단기 테마 trading 변환 | 출처 |
|---|---|---|---|
| Jegadeesh-Titman cross-sectional momentum | 월간 3–12개월 | 개별주 장기승자 ❌ → `theme RS + turnover persistence + breadth confirmation` | [AQR TSMOM](https://www.aqr.com/Insights/Research/Journal-Article/Time-Series-Momentum) |
| Moskowitz-Grinblatt 산업 모멘텀 | 월간 | **테마/업종에 가장 직접 대응**. KR은 업종보다 테마가 더 빨리 움직임 → 둘 다 측정. 산업momentum 수익=대형·유동주 | [Wiley](https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00146) |
| Moskowitz-Ooi-Pedersen time-series momentum | 12개월 | 자기 과거수익 trend → `1D/3D/5D/20D` 단기 persistence로 별도 검증 | [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Time-Series-Momentum) |
| Short-term reversal | 1주~1개월 | 5–30분 chase는 bid-ask bounce/과열반전 강함 → **spread/slippage 차감 후 측정 필수** | KR 반전 실증 [T&F 2024](https://www.tandfonline.com/doi/full/10.1080/10293523.2024.2448054) |
| **KR break point** | — | KOSPI 대형 universe가 모멘텀 약화 + 개별주 반전 → `theme-level + liquidity-adjusted + flow-aware` 설계 | [arXiv 1211.6517](https://arxiv.org/abs/1211.6517) |

**핵심**: 한국에서 개별주 모멘텀 그대로 적용 = 위험(반전). 산업/테마 모멘텀 + 거래대금 attention = 견고. 단기 chase는 반전 리스크 → net-of-cost 측정이 생사 결정.

---

## 8. 데이터 소스 현실 (intraday vs EOD — look-ahead 핵심)

| 입력 | 가용성 | 비고 |
|---|---|---|
| 가격/거래량/거래대금 pace, VWAP | **Intraday 실시간** | KIS WebSocket 실시간 시세 |
| 등락률 상위, 거래상위, 조회상위, VI현황, 상하한가, 프로그램매매 당일 | **Intraday** | KIS ranking API 샘플 존재 ([KIS GitHub](https://github.com/koreainvestment/open-trading-api), [KIS apiportal](https://apiportal.koreainvestment.com/apiservice-sample)) |
| **종목별 확정 외국인/기관 순매수** | **EOD-only** ⚠️ | KIS "주식현재가 투자자" = 당일분 **장 종료 후** 제공. 장중 실시간 취급 = look-ahead |
| 종목별 외국인/기관 **추정가집계** | **Intraday(지연·추정)** | 직원 입력 누계. 입력시각: 외국인 09:30/11:20/13:20/14:30, 기관 10:00/11:20/13:20/14:30, ±10분 오차 → real-time 아님, timestamp+confidence haircut 후 별도 family |
| 신고가 라벨 | 직접계산 권장 | "현재가 ≥ 전일까지 52주 고가"로 계산. "확정 신고가" 라벨은 장마감 후만 |

→ **확정 투자자 flow는 EOD-only로 처리(intraday 신호로 쓰면 look-ahead). 장중엔 추정가집계만 timestamp 붙여 보조.** pykrx 등 스크래핑은 지연 **[미확인 — probe 전까지 보수적]**.

KRX 공식 데이터: 전종목 시세·등락률·투자자별 거래실적·**투자자별 순매수상위종목(MDCSTAT024)** 제공 ([KRX Data](https://data.krx.co.kr/contents/MDC/MAIN/main/index.cmd), [KRX MDCSTAT024](https://data.krx.co.kr/contents/MDC/MDI/mdiLoader/index.cmd?menuId=MDC0201020303)).

### [자막 미확보] YouTube 영상 (제목만 — SABR로 자막 추출 실패)
- "당일 주도 테마, 빠르게 찾는 법 3가지 [대왕개미 홍인기]" (ID: lD7TFBtIGhg)
- "Day trading know-how, thematic stock rotation" (ID: CSVl6qN5EQs)
→ 본문 미확보, 주장 인용 불가.

---

## 9. 테마 taxonomy 구성 (멤버십 유지)

정적 curated + 동적 클러스터 병행(Codex):
- **정적 curated**: 전선/원전/HBM/2차전지/로봇/액침냉각/우주항공/방산/전력기기/정치테마. 스키마: `theme_id, symbol, membership_weight, source, confidence, effective_from/to, known_at, taxonomy_version`. **백테스트는 `known_at ≤ signal_time`만 조인**(나중에 뜬 종목 과거 테마 삽입 = look-ahead).
- **동적 클러스터(보강용, curated 대체 아님)** 레시피:
  - universe: ADV20 ≥10억, 거래정지/관리 제외
  - feature: 시장+섹터 중립 residual daily return, `log(today_turnover/ADV20)` shock
  - window: 최근 40거래일(최소 30일), correlation = Spearman
  - edge = `0.7·residual_return_corr + 0.3·turnover_shock_corr`, threshold ≥0.45 (단 return corr ≥0.40 또는 turnover corr ≥0.35)
  - cluster: Louvain/connected components, min size 4종목
  - promotion: 최근 5일 중 3일 반복 또는 20일 중 5회 반복 시 본채택
  - single-stock 폭등 = theme 아님 → `single_leader_event`
- 멀티테마 허용, 단 거래대금은 allocated_turnover로 배분(§3 KR caveat).

배경 실전: 실시간 섹터 순환매 점수 시스템을 KRX API + 수급분석으로 자작하는 트레이더 존재 — @Goldenapple_7 ([X](https://x.com/Goldenapple_7/status/2018673538430115889)).

---

## 10. Composite theme-heat score (V3 적용 설계)

### 출력 = family scores (hard filter 금지, tag/score/rank만)
`theme_heat_family_scores`: `relative_strength, turnover_attention, breadth, investor_flow, leadership, crowding_risk, market_breadth_context`

### 합성식 (default weight = TUNABLE 후보, 고정 진실 아님)
```
ThemeHeatRaw = 0.25·RelativeStrength + 0.25·TurnoverAttention
             + 0.20·Breadth + 0.15·Leadership + 0.15·InvestorFlow
ThemeHeat = MarketBreadthGate · clamp(ThemeHeatRaw − CrowdingRiskPenalty, 0, 100)
```
- MarketBreadthGate: breadth 약하면 0.5–0.75, 붕괴면 신규진입 0
- InvestorFlow: 전일 확정(EOD) + 장중 추정(timestamp 없으면 None/confidence haircut)
- CrowdingRiskPenalty: 상한가 unbuyable, top1 집중, 스프레드, VI 반복, 정치테마, 저유동 확산

### measure-first 검증 (각 weight를 forward label로 튜닝)
각 scan event 저장: `timestamp_kst, theme_id, theme_members_hash, family_values, params_id, available_data_flags, market_phase, NXT/KRX source, top_leader, crowding_score`
forward labels: `ret_30m_net, ret_eod_net, ret_t1_open_net, ret_t1_high_excursion, ret_t3_close_net, max_adverse_excursion, fillability_flag, limit_up_unbuyable_flag, spread_cost_bps`
- RS weight ← 30/60/120m & EOD 테마 초과수익
- Turnover weight ← net-of-cost MFE, 실제 체결가능 수익
- Breadth weight ← 후속 확산률, 다음 leader 발생률
- InvestorFlow weight ← 익일 gap/continuation, 장중 drawdown 감소
- Leadership weight ← 대장주 forward return, handover 후 challenger 승률
- Crowding penalty ← fill failure, slippage, MAE, 익일 갭다운, VI후 급락률
- Market gate ← breadth regime별 hit rate, payoff, MAE

---

## 11. 실패 모드 & net-of-cost 가드 (KR에서 돈 잃는 경로)

| 실패 모드 | 가드 |
|---|---|
| 상한가/VI chase (체결불가·호가공백) | 점수 높아도 entry block. `limit_up_unbuyable_flag` 먼저 기록 |
| 정치테마 whipsaw | theme confidence haircut, overnight 금지, size 0.5×, catalyst TTL 짧게 |
| 단일주를 광범위 테마로 오인 | active member <3 또는 top1 turnover share ≥55% → `single_leader_event` |
| 개인 주도 KOSDAQ 펌프 | investor_flow 없음 + 스프레드/ADV/호가 얇음 → crowding penalty |
| 얇은 종목 슬리피지 | 주문 참여율 cap, 최소 거래대금/스프레드 guard, net-of-cost label로만 채택 |
| 수급 지연 오인(EOD를 intraday로) | 확정 외국인/기관 = EOD; 장중 추정은 timestamp+confidence 별도 family |
| 멀티테마 중복 집계 | allocated turnover로 전역 비교; raw turnover는 테마 내부 진단만 |
| 동적 클러스터 과적합 | sector/market neutral residual, as-of snapshot, 반복 관측 전 본채택 금지 |

상한가 후 익일 손실 실전 경고: @VanCan146551 "전선주 랠리 끝물, 윗꼬리 + 추세 꺾임"([X](https://x.com/VanCan146551/status/2054388569343672744)); @Livermore_LM "역망치 음봉 = 고점 판독기"([X](https://x.com/Livermore_LM/status/2067839024157651439)).

---

## 12. V3 적용 시사점 (요약)

1. **레이어 위치**: market_context soft layer. 스캐너 hard filter ❌, family score + tag + rank만. 진입 최종판단은 기존 activation/entry(VWAP/체결가능/스프레드/리스크).
2. **측정 단위**: 개별주 ❌ → **테마/업종 그룹**(학술·실전 합치). equal-weight + turnover cap(시총가중 금지 — 삼전/하이닉스 지배).
3. **KR 1순위 신호**: 거래대금 집중 + breadth + RS 결합(Codex 로버스트 1위). 2순위 테마/업종 RS. 3순위 대장주 지속성. 4순위 투자자 flow(KOSPI 대형 테마에서만 강함, KOSDAQ 후행/잡음).
4. **look-ahead 방화벽**: 확정 외국인/기관 = EOD-only. 장중 추정가집계만 timestamp+confidence로 보조. as-of theme membership.
5. **measure-first**: family 비우고 forward net-of-cost(체결가능성 먼저, 수익률 다음)로 weight 튜닝. 상한가/VI는 "수익률"보다 "체결 가능성" 먼저 기록.
6. **과열은 숏 아니라 진입억제**: exhaustion score → block/size↓/stop↑. 정치테마·KOSDAQ 후반 순환매 = "늦게 타면 설거지" → late-entry 차단.

---

## 부록: 출처 목록

### 학술/방법론
- Moskowitz & Grinblatt (1999) "Do Industries Explain Momentum?" J.Finance 54:1249-1290 — [Wiley](https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00146), [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Do-Industries-Explain-Momentum)
- "Momentum and reversal effects in the Korean stock market" Investment Analysts Journal 54(4) 2024/25 — [T&F](https://www.tandfonline.com/doi/full/10.1080/10293523.2024.2448054), [ResearchGate](https://www.researchgate.net/publication/388410691_Momentum_and_reversal_effects_in_the_Korean_stock_market)
- "Momentum universe shrinkage effect in price momentum" — [arXiv 1211.6517](https://arxiv.org/abs/1211.6517)
- "Investor attention, firm-specific characteristic, and momentum: Korean stock market" — [ScienceDirect](https://www.sciencedirect.com/science/article/abs/pii/S0275531921000258) (본문 403 paywall, abstract만)
- AQR "Time Series Momentum" — [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Time-Series-Momentum); "Momentum Crashes" — [AQR](https://www.aqr.com/Insights/Research/Journal-Article/Momentum-Crashes)
- 가격제한폭 ±30% 확대 효과 — [arXiv 1805.04728](https://arxiv.org/pdf/1805.04728)
- RRG (de Kempenaer) — [StockCharts ChartSchool](https://chartschool.stockcharts.com/table-of-contents/chart-analysis/chart-types/relative-rotation-graphs-rrg-charts)
- AD Line / AD Volume Percent — [StockCharts ADL](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line), [AD Vol%](https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-volume-percent)
- HHI — [DOJ](https://www.justice.gov/atr/herfindahl-hirschman-index), [CFI](https://corporatefinanceinstitute.com/resources/valuation/herfindahl-hirschman-index-hhi/); crowding inverse-HHI — [Acadian](https://www.acadian-asset.com/investment-insights/systematic-methods/misplaced-anxiety-a-reassessment-of-crowding-in-systematic-investing)

### 데이터 소스
- KRX Data Marketplace — [data.krx.co.kr](https://data.krx.co.kr/contents/MDC/MAIN/main/index.cmd); 투자자별 순매수상위종목 MDCSTAT024 — [KRX](https://data.krx.co.kr/contents/MDC/MDI/mdiLoader/index.cmd?menuId=MDC0201020303)
- KIS OpenAPI — [GitHub](https://github.com/koreainvestment/open-trading-api), [apiportal 샘플](https://apiportal.koreainvestment.com/apiservice-sample)
- NXT(넥스트레이드) — [nextrade.co.kr](https://www.nextrade.co.kr/) (세부 세션시각 [미확인])

### 실전 트레이더 (X/Twitter)
- @trend_tiger_ 거래대금상위+신고가 룰 (2058217761386672509), @studying_stock 삼성증권 테마스크리닝 (2047506361156862104), @Livermore_LM 거래대금 원칙·역망치 (2063217551472202126, 2067839024157651439), @NNN_INV 외인·기관 반복 순매수 (2049769719889305962), @working_00_home 외인 5섹터 (2067966952191262999), @Techni_ssu 외인비중 38.3% (2068247729273516398), @coin_anywhere_9 순환매 후반부 설거지 (2068139605120200937), @Trader_Jesse_ breadth 협소화 (2051918974909395329), @skjs1357 쏠림·주도섹터 줍기 (2061731220963402128), @gunbameeee ADR 지표 (2009097239432695841), @VanCan146551 테마 끝물 (2054388569343672744), @Goldenapple_7 KRX API 순환매 점수 자작 (2018673538430115889)

### AI 도구
- Codex GPT-5.5 (xhigh) 심층 정리 ×2 (threadId 019ee51e-..., 019ee52c-...) — 위 인용 사실은 실코드/1차출처 교차확인, 미확인은 [미확인] 표기.
