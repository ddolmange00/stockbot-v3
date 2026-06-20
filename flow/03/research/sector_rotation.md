# 섹터 상대강도 · 자금 순환(rotation) · 주도섹터 — market_context 레이어 조사

> 작성: 2026-06-20 · 목적: STOCKBOT V3 `flow/03_market_context` 레이어 설계용 방대 조사
> 핵심 질문: 시장맥락 신호(섹터 RS / money rotation / 주도주도)를 어떻게 측정·정량화해
> 자동매매의 진입/랭킹에 활용하면 수익률이 오르는가? KOSPI/KOSDAQ 특성은?
> 규율(원칙 A): 모든 주장에 출처 인용. 확인 못 한 것은 "미확인" 명시. 추정 금지.
> 정책(원칙 G): 이 신호들은 **hard gate가 아니라 soft market-context feature**.
> 일별 point-in-time feature로 저장 → forward verdict로 검증 → 검증된 항목만 랭킹 가중.

---

## 0. 조사 방법 / 출처 등급

| 출처 | 종류 | 신뢰도 |
|---|---|---|
| Codex GPT-5.5 xhigh 심층조사 2회 (학술 인용 포함) | 합성+학술 | 인용 검증 필요 |
| X(트위터) 실전 트레이더 (핸들·tweet ID 인용) | 실전 관행 | 경험적·일화적 |
| pykrx 로컬 소스 (함수 직접 grep 검증) | 데이터 가용성 | 확정 |
| 학술 논문 (arxiv/저널, DOI) | 학술 | 1차 출처 |

> ⚠️ **YouTube 자막 조사는 실패**: yt-dlp(2025.05.22)가 YouTube SABR 스트리밍 + PO-token
> 요구로 자막 다운로드 불가(원본 `ko` 트랙은 PO token 필요, 포맷 에러). 검색으로 영상
> 5건은 식별했으나(아래 §7 목록) 자막 본문 미확보 = **자막 인용 없음**(추정 금지).

---

## 1. 섹터 상대강도(Relative Strength) 측정 방법론

### 1.1 RS 비율 / 기울기 / 모멘텀 (가장 기본)

**작동원리**: 섹터 가격을 시장(벤치마크)으로 나눈 상대가격의 추세를 본다.

```
RS_s,t        = log(P_sector_s,t / P_market,t)          # 상대가격(로그)
active_ret_L  = Σ_{k=0..L-1} (r_s,t-k − r_m,t-k)        # 누적 초과수익(L일)
rs_slope_L    = OLS_slope(RS_s, 최근 L일)               # 상대강도 기울기
rs_z          = (RS_t − mean_L(RS)) / std_L(RS)         # 정규화
```

- **데이터**: KRX 업종지수 OHLCV 또는 업종 구성종목의 cap/equal-weighted 섹터 가격, + 시장지수(KOSPI/KOSDAQ).
- **파라미터 후보(L)**: 20 / 60 / 120 / 252 거래일.
- **실패모드**: 벤치마크 선택 오류, survivorship bias(상폐/휴장), cap-weight 업종지수가 삼성전자·SK하이닉스 같은 초대형주를 과대반영.
- **look-ahead-free**: 가능. `t` 종가 feature는 `t+1` 또는 post-close 스캔에만 사용.

(출처: Codex GPT-5.5 합성, 표준 RS 정의)

### 1.2 Mansfield RS / Levy RSL / IBD식 percentile / Dorsey Wright

**Mansfield RS** (Stan Weinstein 계열 투명 proxy):
```
MRS_s,t = 100 × ( (P_s/P_m) / SMA_N(P_s/P_m) − 1 )     # 보통 N = 52주 또는 200일
```
**Levy RSL**: `P/SMA_N(P)` 또는 상대버전 `(P_s/P_m)/SMA_N(P_s/P_m)`.

**IBD RS Rating**: 12개월 상대 가격성과를 1–99 percentile로 매기며 최근 3개월에 더 큰 가중. 정확한 산식은 proprietary(비공개). 투명 대체식:
```
score = percentile_rank( 0.4·R63 + 0.2·R126 + 0.2·R189 + 0.2·R252 )
```
(R63=최근 63거래일 수익률 등. 최근 분기에 가중 = IBD가 공개한 "최근 3개월 가중" 개념의 재현)

**Dorsey Wright식**: Point&Figure 상대강도 철학. vendor 산식 재현 금지, `ratio_ij = P_i/P_j`를 P&F 3-box reversal로 판정해 `pairwise_win_count_i/(N-1)`로 구성 가능. P&F는 box size·reversal 값에 민감하고 lagging.

- **실패모드**: IBD 정확공식 비공개(재현 불가), P&F 파라미터 민감·후행성.
- **look-ahead-free**: 가능.

(출처: IBD RS Rating 개념 = Investopedia/IBD 공개 설명; P&F = Investopedia point-and-figure; Codex 합성 산식)

### 1.3 단면(cross-sectional) 섹터 모멘텀

```
mom_12_1_s,t = P_s,t-21 / P_s,t-252 − 1        # 최근 1개월 skip한 12개월 모멘텀(표준)
짧은 후보:   mom_3m, mom_1m, mom_20d, mom_5d
```
섹터 전체를 percentile/decile로 랭킹. Jegadeesh-Titman(1993) 류: 3–12개월 승자 지속, 12개월 이후 약화, ~24개월 소멸.

- **실패모드**: 단기 reversal 구간, 리밸런싱 비용, 휴장/상한가로 인한 가격발견 지연.
- **look-ahead-free**: 가능.

(출처: Jegadeesh & Titman 1993 요약 = en.wikipedia.org/wiki/Momentum_investing; Moskowitz & Grinblatt 1999 — §5)

### 1.4 Relative Rotation Graph (RRG) — JdK RS-Ratio / RS-Momentum

**작동원리** (Julius de Kempenaer / StockCharts): x축 = 상대강도 비율(RS-Ratio), y축 = 상대강도 모멘텀(RS-Momentum). 둘 다 100 중심으로 정규화. 100 초과 = 벤치마크 대비 outperform.

**4분면** (문서화 확정):
| 분면 | RS-Ratio | RS-Momentum | 의미 |
|---|---|---|---|
| **Leading** | > 100 | > 100 | 주도(강세·가속) |
| **Weakening** | > 100 | < 100 | 약화(강하나 둔화) |
| **Lagging** | < 100 | < 100 | 후행(약세) |
| **Improving** | < 100 | > 100 | 개선(약하나 회복) |

정상 로테이션 순환: Improving → Leading → Weakening → Lagging → (다시) Improving (시계방향).

- **정확한 proprietary normalization 상수(`101±?` 등)**: StockCharts 공개문서에서 **미확인**. 확인 가능한 수준 = "벤치마크 대비 RS를 100 중심 정규화, RS-Momentum은 RS-Ratio의 변화율을 100 중심 표시".
- **tail-length 기본값**: 공식 문서 **미확인**(실무 weekly에서 10 periods 흔히 사용하나 공식값 단정 안 함).
- **V3 대체식**(투명 재현):
```
rrg_ratio = 100 + 10·z_N( EMA_short(RS) − EMA_long(RS) )
rrg_mom   = 100 + 10·z_N( rrg_ratio − rrg_ratio_lag_m )
# 후보: weekly short=10w/long=30w/mom=10w; daily 50/150/20d
# tail = (Δrrg_ratio, Δrrg_mom) 벡터의 길이·방향
```
- **실패모드**: 시각 착시, relative-only라 시장 전체 하락 중에도 "Leading"이 나올 수 있음(절대 강세 아님), smoothing lag.
- **look-ahead-free**: 가능.

(출처: Investopedia "Relative Rotation Graph" /relative-rotation-graph-8418457; Codex 합성 대체식)

### 1.5 Breadth 기반 섹터 강도

```
%above_MA_N        = count(close_i > SMA_N_i) / N_s             # 섹터 내 MA 상회 비율
AD_s               = (advancers − decliners)/(advancers + decliners)
NH_s               = count(close_i ≥ rolling_high_252_i) / N_s   # 신고가 비율
sector_NH_share    = NH_count_s / Σ_s NH_count_s                 # 신고가 점유율
```
- **데이터**: point-in-time 업종 구성종목 OHLCV (구성종목도 `t` 기준 고정 필수).
- **파라미터 후보(N)**: 20 / 50 / 120 / 200일.
- **실패모드**: 구성종목 변경, 거래정지, 저유동 stale close, KOSDAQ 테마 급등주 상한가 왜곡.
- **look-ahead-free**: 가능(구성종목 membership을 `t`로 고정해야).

### 1.6 위험조정 상대강도

```
info_ratio_L = mean(r_s − r_m) / std(r_s − r_m) × √252
vol_adj_mom  = active_ret_L / realized_vol_L
residual_mom = Σ residual_s,  단 r_s − r_f = α + β(r_m − r_f) + ε  (잔차 모멘텀)
```
Blitz-Martens residual momentum: 시장/공통요인 노출 제거한 stock-specific momentum.

- **실패모드**: 짧은 표본 β/vol 추정 불안정, 저변동 방어섹터 편향, 변동성 급등 후 과소평가.
- **look-ahead-free**: 가능.

(출처: residual momentum 개념 = en.wikipedia.org/wiki/Momentum_investing; Codex 합성)

---

## 2. 자금 순환(Money Rotation / Flow) 정량화

### 2.1 거래대금 집중도 / 점유율 이동 (한국에서 핵심)

```
TV_s,t      = Σ_i close_i,t × volume_i,t            # 섹터 거래대금
share_s,t   = TV_s,t / Σ_all TV_s,t                 # 섹터 거래대금 점유율
share_z     = (share − mean_60)/std_60
Δshare_1d   = share_t − share_t-1                   # 일간 점유율 이동 = "돈이 어디로"
HHI_TV      = Σ_s share_s²                          # 집중도(허핀달)
entropy     = −Σ_s share_s·log(share_s)             # 분산도(낮을수록 쏠림)
```
> **KR 핵심**: 한국은 **volume보다 거래대금(TV)**이 낫다 — 가격대가 다른 종목이 많아 주수(volume)는 비교 불가. (X 트레이더들도 "거래대금 상위"를 표준 필터로 사용 — §4.2)

- **실패모드**: 대형 IPO / 지수 리밸런싱 / 만기일 / 단일 대형주 거래대금 폭증이 섹터 전체 로테이션처럼 오인됨.
- **look-ahead-free**: 장중도 가능(현재까지 누적 거래대금만 사용).

### 2.2 섹터 거래대금 서지(surge)

```
surge_s      = TV_s,t / median(TV_s, 최근 20일)   또는   z_TV_60
turnover_rate = TV_s / sector_mcap_s   (free-float 없으면 시총 proxy + flag)
```
- **파라미터 후보**: 5 / 20 / 60일 baseline. `z > 2`는 "관측 태그"만(hard gate 아님).
- **실패모드**: 지수 리밸런싱, 블록딜, ETF/ETN 왜곡.

### 2.3 MFI / OBV 섹터 집계

```
# Money Flow Index (통상 14기간)
typical    = (H+L+C)/3 ;  raw_money = typical × volume
MFI = 100 − 100/(1 + positive_flow/negative_flow)

# OBV — V3는 거래대금 버전이 더 정직:
OBV_TV_s,t = OBV_TV_s,t-1 + sign(r_s,t) × TV_s,t
```
섹터엔 공식 업종지수 OHLCV로 계산하거나 종목별 MFI를 cap/equal-weight 평균.
- **실패모드**: 누적값 시작점 의존(OBV), 강추세에서 divergence 조기경고 오작동.

### 2.4 주도권 전환(leadership regime shift) 탐지 — V3 합성(established 단일공식 아님)

```
topK_turnover_churn = 1 − |TopK_t ∩ TopK_t-h| / K   # 상위 섹터 교체율
rank_corr           = Spearman(rank_t, rank_t-h)     # 랭킹 안정성
leader_spread       = ret_topK − ret_bottomK
CUSUM_t             = max(0, CUSUM_{t-1} + leader_spread_t − μ − k)
# rank_corr 급락 + HHI_TV 상승 + new_high_HHI 상승  ⟹  로테이션 regime 후보
```
- **실패모드**: K 작을수록 noise, 이벤트 테마 하루짜리 급등 오탐.
- ⚠️ **Codex 명시**: 이 부분은 established formula가 아니라 합성 — 채택 매우 보수적.

### 2.5 분산도(dispersion) / 상관 — 로테이션 regime

```
cross_sector_disp_t = std_s(r_s,t)   또는   std_s(active_ret_s,20)
avg_corr_60         = mean_{i<j} corr(r_i, r_j)
rotation_regime     = (high dispersion) & (falling avg_corr)
```
> **KR 경고(중요)**: 한국 주식 군집 분석(2005 MST 연구)은 **한국 주식의 co-movement 군집이 기존 업종분류와 잘 안 맞을 수 있다**고 보고 — MSCI 기준을 쓰면 군집이 나타남. ⟹ **KRX 업종만 맹신 말고 co-movement cluster도 보조 측정**.

(출처: Eom et al. 2005, arxiv physics/0504009)

### 2.6 섹터 간 lead-lag

```
ρ_{a→b,k} = corr(r_a,t-k, r_b,t)   for k=1..10    # rolling 252d, 오늘은 과거 추정만 사용
expected_follow_strength_b = max_a ρ_{a→b,k} × recent_active_a
```
- ⚠️ **다중검정 함정**: Harvey-Liu-Zhu 경고 — t-stat 낮은 factor 채택은 허위발견 위험 큼. **계산은 look-ahead-free 가능하나 채택은 극도로 보수적**.

(출처: Harvey, Liu & Zhu "...and the Cross-Section of Expected Returns" 다중검정 경고; Codex 합성)

---

## 3. 주도주(Leadership) 식별

### 3.1 주도섹터의 정량 정의 = 단일조건 아닌 **벡터**

하나의 100점으로 뭉개지 말 것. family별 feature로 저장:
```
active_ret_20/60/120 percentile ·  Mansfield > 0  ·  RRG(leading/improving)
%above_MA50/200  ·  NH_share  ·  TV_share_z  ·  foreign/institution_flow_z
index_contribution_breadth
```
IBD식 RS ≥ 80 같은 threshold는 **후보 태그일 뿐 hard gate 아님**.

### 3.2 주도주(개별종목) 정의

다음 중 몇 개가 동시 충족되는 종목:
```
stock_market_RS_pct ≥ 80 · stock_sector_RS_pct ≥ 80 · sector_RS_pct ≥ 70
· close가 52주 신고가 근접 · MA50/MA200 상회 · turnover_z > 2
· foreign/institution netbuy_z > 0 · index_contribution_rank 상위
```
> **V3 원칙 정합**: "섹터가 약하면 제외"(hard) ❌ → "섹터 약함 = context penalty 후보"(soft).

**RS line 신고가 (IBD / O'Neil / Minervini)**: RS line(S&P 대비 상대성과 선)이 **주가보다 먼저** 신고가를 만들면 "exceptional sign of strength". IBD MarketSurge의 **"Blue Dot"** = RS line이 52주 신고가이고 종목이 base 형성/breakout 근처일 때 표시.
(출처: investors.com — "bullish relative strength lines" / MarketSurge 설명)

### 3.3 주도권 지속성(persistence)

- 글로벌 모멘텀 문헌: 3–12개월 지속 후 감쇠(en.wikipedia momentum).
- **한국 KOSPI200 연구**(Kim 2012, arxiv 1211.6517): KOSPI200 내부에 모멘텀 존재하되 **KOSPI50(초대형주) 포함이 성과를 악화**시키고 **중형 영역이 더 강하게 작동**할 수 있음.
  ⟹ **한국에서는 "주도섹터 지속"과 "초대형주 집중 지속"을 분리 측정**해야 한다.

### 3.4 좁은 breadth 주도 / 메가캡 집중 (KOSPI 핵심 특성)

```
contrib_i,t           = weight_i,t-1 × r_i,t                      # 지수 기여도
topN_contrib_share    = Σ_topN_positive(contrib) / Σ_positive(contrib)
effective_leaders     = 1 / Σ(p_i²)                              # 유효 주도종목 수
EW_minus_CW_sector    = equal_weight_ret − cap_weight_ret        # breadth 척도
index_up_breadth_down = 1[index_ret > 0 & AD < 0]                # 쏠림 경보
```
- KOSPI 계열 = capitalization-weighted, KOSPI200은 200대 대형주, 전체 시장가치 ~70% 추적.
- ⟹ 삼성전자/SK하이닉스 기여도는 **매일 계산**(고정 가정 금지).
- **X 실측 사례**: "코스피 8470까지 올랐는데 상승 210 / 하락 688" — 지수는 오르나 실제는 삼전·하이닉스·AI밸류체인 같은 대형주 쏠림 (@zuntwopepe00700, tweet 2060864063195037906).

(출처: Investopedia KOSPI; X 사례)

### 3.5 섹터별 신고가 집중

```
NH_count_s = count(close_i ≥ max(close_i, t-251..t))
NH_rate_s  = NH_count_s / N_s
NH_share_s = NH_count_s / Σ_s NH_count_s
NH_HHI     = Σ_s NH_share_s²
```
주도섹터는 price RS와 breadth가 함께 올라야 신뢰도 높음. 단, 상한가/VI 많은 테마주는 신고가 과잉 발생 ⟹ limit/VI flag 동반 저장.

---

## 4. 한국시장(KOSPI/KOSDAQ) 고유 특성

### 4.1 업종 분류 / 데이터 가용성 (pykrx 로컬 검증)

V3 `.venv`의 pykrx에 다음 함수 **실재 확인**(직접 grep):
| 함수 | 위치(검증) | 용도 |
|---|---|---|
| `get_market_sector_classifications(date, market)` | `pykrx/stock/stock_api.py:1717` | 업종 분류(종목→업종명) |
| `get_market_trading_value_by_investor(...)` | `pykrx/stock/stock_api.py:857` | 투자자별 거래대금 |
| `get_market_trading_value_by_date(on="순매수", ...)` | `pykrx/stock/stock_api.py:~1002` | 투자자별 일자별 순매수 |
| `get_market_ticker_list(date, market)` | `pykrx/stock/stock_api.py:72` | point-in-time 유니버스 |
| `get_market_fundamental_by_*` | `:683 / :747` | 시총·펀더멘털 |

- **WICS**(민간 taxonomy, 실무 광범위 사용): 공개·공식 산식/매핑은 **이번 조사 미검증**. ⟹ V3 정본 = KRX 업종, WICS는 별도 라이선스 feed 있을 때만 보조.

### 4.2 외국인/기관/개인 수급(수급)을 선행지표로? — **단독 강한 예측력은 미확인**

> 한국은 KRX가 외국인/기관/개인 일별 순매매를 공개 → 연구 표본 우수. 그러나:

- **TE 네트워크 연구**(2020–2025 한국 100종목): 투자자유형 flow와 익일수익률의 mutual information ≈ 0, centrality 알파 ≈ 0. **daily horizon에서 외국인 flow가 독자 alpha라는 증거 약함**. (arxiv 2603.20271)
- **Choe, Kho & Stulz**(1999/2005): 외국인이 가격을 체계적으로 불안정화하지 않았고, 국내 투자자가 소형/저유동 종목에서 정보우위 가능. (= "외국인 = 항상 정보우위" 아님)
- **KRX 회원사 연구**(arxiv 2004.11148): foreign members가 가격변화 방향으로 herding, member inventory가 정보성 가짐 — 단 "외국인 순매수 자체가 단기수익 예측"의 직접 결론은 아님.
- **최근 한국 preprint**(arxiv 2512.14134): **기관 매수 intensity / 시총 정규화**가 미래수익과 단조 관계. retail은 역방향. ⟹ **강한 근거는 foreign보다 institutional**.

**판정**: 외국인 순매수는 confirmation/flow regime feature 후보는 가능하나, **단기 stock/sector return의 독립 선행지표로는 미확인**. raw net buy ❌ → `net_buy / market_cap`, `net_buy / turnover`, 투자자유형별 nonlinear bucket으로 **forward 검증 필수**.

> **X 실전 관행과의 대비**: 트레이더들은 외인/기관 수급을 강하게 신뢰("외인 순매수→익일 상승" @trend_tiger_ 2066466111164686749; HPSP "기관 지속 순매수 = 구조적 흡수" @nyasu00001). **이 일화적 신념과 학술 증거가 충돌** ⟹ 정확히 measure-first로 검증할 대상.

### 4.3 테마주(theme) 문화 — 급속 순환 (KR 개인시장 고유)

- 한국 개인투자자 시장에서 실무적으로 중요. 단 **"테마주 로테이션이 구조적으로 alpha를 낸다"는 강한 공개 학술근거 미확인**.
- ⟹ hard-coded theme list = 과적합 위험. feature화 후보: 뉴스 키워드 co-mention, 동일 테마군 동시 급등, 거래대금 share 급증, 상한가/VI cluster.
- **X 실측**: "코스닥 = 바이오, 2차전지, 로봇이 전부" (@pqpqyou 2048903974892519917); 테마 순환매를 경계하는 의견도 다수("안 오르는 섹터에 순환매 기대 = 시장이 처벌" @gimduha77994334 2063013864946725375; "강세장에선 싼 게 아니라 돈 몰리는 곳" @won_story 2067948719677607973).

> V3 자산: `theme_cluster.py`(cross-symbol 테마 발굴 substrate, measure-first), `broker_flow.py`(외국계 회원사 순매수 = foreign accumulation soft scout) 이미 존재.

### 4.4 가격제한(±30%) / VI(변동성완화장치) — 모멘텀 측정 왜곡

- KRX: 일일 ±30% 가격제한, VI 발동 시 2분 단일가 전환. 정규장 09:00–15:30.
- **Kim & Jun(2018, arxiv 1805.04728)**: 2015년 가격제한 확대(±15%→±30%) 이후 KRX intraday volatility 증가 증거.
- ⟹ `limit_up/down`, `VI_count`, `halted`, `unpriced_minutes`를 sector/stock context에 저장. 상한가 마감 종목은 신고가/모멘텀이 과대측정됨.

(출처: KRX trading guide global.krx.co.kr; Kim & Jun 2018)

### 4.5 시간 정합(NXT/세션) 참고

- 모든 feature에 `as_of_date`, `source_close_date`, `market`, `sector_taxonomy`, `membership_date` 동반 저장. 장전 스캔 = 전일 완료봉만, 장중 = 그 시점까지 확정된 분봉/체결대금만.

---

## 5. 학술 증거 — RS/로테이션/주도가 alpha를 더하는가?

| 연구 | 핵심 결론 | 함의 |
|---|---|---|
| **Jegadeesh & Titman 1993** | 3–12개월 승자매수/패자매도, gross 월 ~1%; 12개월 후 약화, ~24개월 소멸 | 모멘텀 존재하나 horizon 민감 |
| **Moskowitz & Grinblatt 1999** "Do Industries Explain Momentum?" (JF, DOI 10.1111/0022-1082.00146) | 개별주 모멘텀의 상당부분이 **산업(섹터) 모멘텀**으로 설명; 과거 winning industry 매수가 유의한 gross alpha | **섹터 모멘텀의 학술적 근거 = 강함** |
| **Asness, Moskowitz & Pedersen 2013** | value·momentum premia가 여러 자산군에 존재 | 모멘텀 robustness |
| **Korajczyk & Sadka 2004** | momentum의 거래비용 robustness 검증(논쟁적) | **비용 차감이 핵심 리스크** |
| **Harvey, Liu & Zhu** | 다중검정 — 낮은 t-stat factor 채택 위험 | lead-lag 등 채택 보수 |
| **한국 KOSPI200**(Kim 2012, arxiv 1211.6517) | KOSPI200 모멘텀 존재; winner/loser 각 ~35bp(총 70bp) 비용 차감 후에도 일부 장기전략 유의(표본 2000–2011) | **현재 edge로 가정 금지**(표본 오래됨) |

- "industry momentum이 micro-cap에 집중된다"는 구체 명제 = **미확인**(momentum 일반론에서 bid-ask spread/turnover/비용이 반복 지적될 뿐).

**현실적 edge 기대치(보수적, Codex 제안 — 문헌 결론 아님)**: 장기 long-short 논문 수익률을 단기 스캐너 랭킹 edge로 그대로 이전 = 과적합. V3에서는 `sector_context_decile`별 accepted hit-rate / rejected missed-rate / forward +3/+5/+10d high·close return lift를 측정하고, baseline 대비 **안정적으로 +0.5~2.0%p hit-rate 또는 top-decile monotonicity가 반복**될 때만 가중 후보.

---

## 6. V3 적용 시사점

### 6.1 정책 정합 (원칙 G — measure-first)
- 이 신호 전부 **soft tag로 저장 + 초기 랭킹 weight = 0**. forward verdict(DSR/PBO/≥2 disjoint cohort) 통과 후에만 가중.
- hard gate ❌. "섹터 약함 → 제외"가 아니라 "섹터 약함 → context penalty 후보".

### 6.2 V3 기존 자산 (직접 grep 확인)
| 모듈 | 역할 | 본 조사와 연결 |
|---|---|---|
| `reject_tracker/sector_cohort.py` | SECTOR_LEADING edge 측정 | §1.3 섹터 모멘텀 측정축 |
| `reject_tracker/flow_cohort.py` | 외인·기관 수급 cohort | §4.2 수급 검증(독립 선행 미확인) |
| `reject_tracker/breadth_cohort.py` | breadth between-day edge | §1.5 / §3.4 |
| `scanner/broker_flow.py` | 외국계 회원사 순매수 soft scout | §4.2 |
| `scanner/theme_cluster.py` | cross-symbol 테마 발굴 | §4.3 |
| `provenance.market_regime` (RG-M1) | scan-time breadth_health cohort 축 | §3.4 쏠림 측정 |

> ⟹ **새 레이어 = 위 cohort를 "섹터 RS / 거래대금 share / 집중도(HHI)" feature로 확장**하는 것이 자연스럽다. 완전 신규 아님.

### 6.3 최소 feature set (Codex 권고 7종 — 전부 soft, weight 0으로 시작)
```
1. sector_active_ret_20/60/120_pctile        # §1.1 섹터 RS percentile
2. sector_mansfield_200                       # §1.2 Mansfield
3. sector_breadth_above50/200                 # §1.5 breadth
4. sector_turnover_share_z20/60               # §2.1 거래대금 share(KR 핵심)
5. sector_foreign/institution_netbuy_mcap_z20 # §4.2 수급(정규화·검증대상)
6. sector_new_high_share                      # §3.5 신고가 점유율
7. index_contribution_top3_share              # §3.4 메가캡 쏠림(KOSPI 핵심)
```

### 6.4 KR 특화 주의 (설계 시 반드시)
- **거래대금(TV) > volume**: 섹터 flow는 거래대금 기준.
- **메가캡 기여도 매일 계산**: 삼전·하이닉스 고정 가정 금지.
- **상한가/VI flag 동반**: 테마 급등주 신고가/모멘텀 과대측정 차단.
- **업종분류 ≠ co-movement 군집**(2005 MST): KRX 업종 보조로 cluster도.
- **수급 정규화 필수**: raw net buy ❌ → /mcap, /TV, z-score.
- **초대형주 지속 vs 주도섹터 지속 분리**(한국 모멘텀 특이성).

---

## 7. 출처 목록

### 학술 / 1차
- Jegadeesh & Titman (1993) momentum — en.wikipedia.org/wiki/Momentum_investing (요약)
- Moskowitz & Grinblatt (1999) "Do Industries Explain Momentum?" JF, DOI 10.1111/0022-1082.00146
- Asness, Moskowitz & Pedersen (2013) value & momentum everywhere
- Korajczyk & Sadka (2004) momentum trading-cost robustness
- Harvey, Liu & Zhu — 다중검정 cross-section 경고
- 한국 KOSPI200 모멘텀: Kim (2012) arxiv 1211.6517
- 한국 투자자유형 flow TE 네트워크: arxiv 2603.20271 (daily flow alpha ≈ 0)
- 한국 KRX 회원사 herding/inventory: arxiv 2004.11148
- 한국 기관 매수 intensity 예측력: arxiv 2512.14134
- 한국 주식 군집 ≠ 업종(MST): Eom et al. (2005) arxiv physics/0504009
- KRX 가격제한·VI: global.krx.co.kr trading guide; 변동성: Kim & Jun (2018) arxiv 1805.04728
- RRG: Investopedia /relative-rotation-graph-8418457 (4분면 정의 확정; 산식 상수 미확인)
- IBD RS line / Blue Dot: investors.com (relative strength lines, MarketSurge)
- P&F: Investopedia point-and-figure

### 데이터 가용성 (로컬 직접 검증)
- pykrx `get_market_sector_classifications` (stock_api.py:1717), `get_market_trading_value_by_investor` (:857), `get_market_trading_value_by_date` (~:1002), `get_market_ticker_list` (:72)

### X(트위터) 실전 트레이더 (핸들 · tweet ID)
- @working_00_home 2067859374589219072 — "7월 주도주 바뀐다", 하반기 3대 섹터(조선/…)
- @frendcmvb 2061628437215990006 — 기존 주도주 흔들릴 때 3가지 대응
- @gimduha77994334 2063013864946725375 — 루저 섹터 순환매 기대 = 처벌
- @won_story 2067948719677607973 — "강세장에선 싼 게 아니라 돈 몰리는 곳"
- @skjs1357 2061731220963402128 — 장 초반 폭락 때 기존 주도섹터 줍기
- @studying_stock 2018839321357517233 — 반등 시 먼저 빠져나오는 섹터 = 다음 주도섹터
- @zuntwopepe00700 2060864063195037906 — 쏠림장(상승 210/하락 688), 대형주 쏠림
- @trend_tiger_ 2058217761386672509 — 거래대금 상위 100 + 신고가 막 뚫은 종목(주도주 진입)
- @trend_tiger_ 2066466111164686749 — 외인 순매수 → 익일 상승 패턴(일화적)
- @nyasu00001 2012392347032748538 — HPSP 기관 지속 순매수 = 구조적 흡수
- @working_00_home 2067966952191262999 — 26상반기 외인 매수 5섹터(반도체/원자력/전력/2차전지/…)
- @VanCan146551 2058884412306313309 — 지수 이기는 주도섹터(삼성전기 거래대금상위+급등)
- @pqpqyou 2048903974892519917 — 코스닥 = 바이오/2차전지/로봇이 전부
- @jiminious_1013 2065321502577483988 — 거래대금상위100 + 시총상위100 + 신고가돌파 진입
- @4muel34 2068255685666623870 — 좁은 강세장(반도체·AI인프라·전력인프라 주도)
- @dubidubabap 2068275094519177345 — 시총·유동성·주도성 높은 종목 압축

### YouTube (식별만, 자막 미확보 = 본문 인용 없음)
- QIbxzCNxlAw 여의도호랑이 "매일매일 주도섹터 포착법 3개"
- WRrzdZOJ-v0 와조스키 "남들보다 빠르게 주도주 찾는법"
- lD7TFBtIGhg 대왕개미 홍인기 "당일 주도 테마 빠르게 찾는 3가지"
- wh02LLRynIw 슈퍼개미 차트픽 "순환매의 원리"
- Q21bEFVwIhc 올투스탁랩 "섹터 순환매"

### AI 합성
- Codex GPT-5.5 xhigh 심층조사 2회 (산식 합성·학술 인용 정리; thread 019ee51e / 019ee52b)
