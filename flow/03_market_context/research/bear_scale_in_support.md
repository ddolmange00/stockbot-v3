# 하락장 = 장기 지지구간 우량주 계획 분할매수 — 방대 조사

> 목적: STOCKBOT V3가 "하락장에 매수를 차단하는 게 아니라, 좋은 종목이 **장기 지지구간**에 닿으면 계획적으로 1·2차 분할매수하되 falling knife는 막는다"를 **정량화·구현**하기 위한 근거 조사.
> 규율(원칙 A): 모든 주장에 출처 인용. 확인 못 한 것은 "미확인"으로 명시. 모든 시작 수치는 **전진검증(forward measure) 대상 가설**이지 진리 아님(원칙 G).
> 작성: 2026-06-20. 도구: Codex(GPT-5.5 xhigh 심층) + WebSearch(학술/실무) + X(@핸들 KR 실전 트레이더) + V3 코드 grep.
> ⚠️ yt-dlp 자막 추출은 YouTube SABR/nsig 오류로 **이번 환경에서 불발**(영상 ID는 검색됨, 자막 본문 미확보 → 해당 출처는 "제목·채널만 확인, 본문 미확인"으로 표기).

---

## 핵심 한 줄 (Codex 결론, 채택)

> 대표님 논제는 **이 형태로만** 방어 가능하다: **"하락장은 매수 차단(block)이 아니라 리스크 사이즈 축소(size-down)다."** 좋은 회사가 객관적으로 정의된 장기 지지구간에 들어올 때 스캔 → 유한(2·3차) 계획 분할 + 단일 1R 공유 스톱 + 확정/무효화 규칙 + 한국 특유 거래정지/VI/세금/슬리피지 모델링. 위의 모든 수치는 alpha가 아니라 **전진검증용 통제 가설**이다.
> — Codex GPT-5.5 xhigh (threadId 019ee556), 사실검증 후 채택. V3 measure-first 원칙(G)과 정합.

---

## 1. Scale-In / 피라미딩 방법론 — 분류

### 1.1 Anti-martingale vs Martingale(물타기)

| 구분 | 정의 | 실패 모드 | 출처 |
|---|---|---|---|
| **Anti-martingale (피라미딩)** | 이기는 포지션/확인된 우호적 움직임에만 추가, 손실엔 축소 | 큰 후행 반전이 누적 이익을 지움 → 스톱 규율 필요 | [Investopedia, Anti-Martingale](https://www.investopedia.com/terms/a/antimartingale.asp) |
| **Martingale (물타기/averaging down)** | 손실에 추가해 평단 낮춤 | 긴 역추세 구간에서 **자본 소진(capital exhaustion)** = 최악의 시점에 리스크 누적 | [Investopedia, Martingale](https://www.investopedia.com/articles/forex/06/martingale.asp), [Capital.com](https://capital.com/en-int/analysis/the-martingale-approach-and-averaging-down) |

핵심(WebSearch 합성): "Adding to a loser improves the average entry price, but it also **stacks risk at the worst time**. If the market keeps moving against us, the stop loss becomes a cliff." — [fxopen](https://fxopen.com/blog/en/martingale-and-anti-martingale-strategies-in-trading/). 피라미딩은 스톱이 항상 시장을 추격하며 이전 이익을 보호하므로 손실을 구조적으로 제한 — [quantstrategy.io](https://quantstrategy.io/blog/pyramiding-strategies-how-to-safely-add-to-winning-trades/).

### 1.2 Turtle 피라미딩 (anti-martingale의 교과서 모델 — 정확한 수치)

WebSearch로 확인된 Turtle 규칙(여러 2차 출처 일치):
- **추가(add) 트리거**: 가격이 직전 진입 기준 **0.5N(=½ ATR)** 우호적으로 움직이면 1유닛 추가. 총 **4~5유닛**까지. — [alchemymarkets](https://alchemymarkets.com/education/strategies/turtle-trading-guide/), [tradingblox Turtle System Rules](https://www.tradingblox.com/Manuals/UsersGuideHTML/turtlesystem.htm)
- **스톱**: 롱은 진입가 **−2N(2 ATR)**에서 청산. 추가할 때마다 **전체 포지션의 스톱을 "가장 최근 진입가" −2N으로 상향** → 각 추가가 전체 리스크를 **타이트하게** 만든다. — 위 동일 출처
- **사이징**: 최대 손실 ≈ 계좌의 **2%**, ATR(변동성)로 수량 결정. — [definedge](https://www.definedge.com/turtle-trading-system/)
- Curtis Faith, *Way of the Turtle*(2007): 진입 트리거보다 **트레이드 관리·청산·추세 정렬**이 더 중요. — [litefinance](https://www.litefinance.org/blog/for-beginners/trading-strategies/turtle-trading-strategy/)

> ⚠️ 정확한 0.5N/2N 라인은 Curtis Faith *Way of the Turtle* + 원본 Turtle 규칙 booklet이 1차 출처(Codex: 공식 페이지에서 직접 노출 못 봄). 2차 출처 다수 일치 → **practitioner-cited(고신뢰)이나 1차 미확인**.

### 1.3 ⭐ "지지선 분할매수"는 순수 anti-martingale이 **아니다** (가장 중요한 구분)

지지구간 사다리는 가격이 이익을 증명하기 **전에** 더 낮은 가격에 사들이므로 = **통제된 averaging down**(controlled). Codex 판정(채택): 다음을 **전부** 충족할 때만 허용:

1. 사다리가 **유한**: 보통 2~3차
2. 후행 tranche가 선행보다 **크지 않음**(non-increasing)
3. 무효화 시 **미체결 주문 전부 취소**
4. 모든 가능한 체결의 총 손실이 **단일 공유 리스크 예산(1R)**으로 캡
5. 차트 로직 **전에** 펀더멘털·상폐 리스크 하드 필터

KR 실증(X): @Xgngu12 가 대표님 논제와 **거의 동일한 자기 규칙**을 진술 — "펀더멘탈 공부한다(1순위). 그것 대비 주가 위치 파악. 싸보이면 진입. 더 떨어질 수 있으니 **분할로 진입**. 오르면 냅두고 더 떨구면 분할 매수. **큰 악재 발생 시** [중단]" — [@Xgngu12, X 2068173222202523877, 2026-06-20](https://x.com/Xgngu12). → "큰 악재 = 무효화 게이트"가 falling-knife 방어의 핵심(§3과 정합).

### 1.4 공유 스톱 사이징 공식 (Codex, 채택 — V3 `tranche_plan.py`가 이미 구현)

```text
E         = 계좌 자본
r         = 트레이드당 리스크 비율 (하락장 0.5~0.75%, 정상장 1~2%)
R_budget  = E * r
L_i       = tranche i 지정가
q_i       = tranche i 수량
S         = 지지구간 아래 단일 공유 스톱
TotalRisk = Σ_i q_i * max(0, L_i - S) + 매수수수료 + 스톱매도수수료 + 거래세(매도) + 슬리피지버퍼
규칙:        TotalRisk <= R_budget   (초과 시 스톱 폭이 아니라 '수량'을 줄인다)
```
출처: Van K. Tharp R-multiple/포지션 사이징(*Trade Your Way to Financial Freedom*, *The Definitive Guide to Position Sizing*); 1~2% 룰 [Investopedia position sizing](https://www.investopedia.com/terms/p/positionsizing.asp). 거래세 0.20% = §4.2.

### 1.5 Tranche 분할 비율 (관행 — 학술적 최적 아님)

| 비율 | 용도 | 트레이드오프 | 판정 |
|---|---|---|---|
| `50/30/20` | 보수 사다리 | 좋은 가격(1차)에 최대 노출, 약세에 과매수 위험↓ | **V3 default 권장** |
| `40/30/30` | 균형 | 전 구간 테스트 시 참여↑ | 대안 |
| `33/33/34` | 균등 | 단순, 단 3차가 클 수 있음 | Turtle식 균등 |
| `30/30/40`·`30/50/20` | **기본 사용 금지** | 마지막/중간이 가장 큼 = **martingale 근접** | ❌ |

⚠️ **KR 실증 충돌(중요)**: 한국 블로그 관행은 종종 **중간을 가장 무겁게** 싣는다 — 예: "1차 30% / 2차 50% / 3차 20%" 또는 "2600/2500/2400 = 1:2:7"(하단 최대) — [brunch 분할매수](https://brunch.co.kr/@00b68069c88e4c0/117) 합성. 이는 Codex가 경고한 **하락에 비중 증대 = martingale**이다. **V3는 이 KR 관행을 구조적으로 거부**(§7 참조 — `tranche_plan.py`가 non-increasing qty 강제).

---

## 2. 지지구간(Support Zone) 정량화 — 봇 구현의 난점

### 2.1 선(line)이 아니라 구간(zone)

지지/저항은 가격이 과거 뚫기 어려웠던 **영역**이며 **더 긴 타임프레임일수록 유의**. — [Investopedia support/resistance basics](https://www.investopedia.com/trading/support-and-resistance-basics/), [zone of support](https://www.investopedia.com/terms/z/zone-of-support.asp). V3 자산: `level_confluence.py`가 이미 단일 선이 아닌 **ConfluenceZone**(zone_lo/hi)을 산출.

### 2.2 객관적 구성요소 (robust → overfit 순)

**가장 robust (저-overfit):**
1. **Swing-low 클러스터** — 주봉/일봉 국소 저점, `max(1.5%, 0.5*ATR20, 3틱)` 이내 클러스터. 테스트(반등) 횟수↑ = 강도↑. 학술: 이전 반등 많을수록 재반등 확률↑, 단 시간 경과로 **감쇠(decay)** — [Chung & Bellotti 2021, arXiv:2101.07410](https://arxiv.org/abs/2101.07410)
2. **이전 횡보 베이스(consolidation base)** — 상승 전 타이트 레인지. bars-in-range·폭·거래량 집중
3. **Volume-by-Price / VAP high-volume node (POC)** — 가격대별 거래대금 히스토그램, swing-low 근처 고거래량 노드 = confluence. — Market Profile 전통(J. Peter Steidlmayer), [Wikipedia S/R](https://en.wikipedia.org/wiki/Support_and_resistance). V3 자산: `overhead_supply.py`(위쪽 매물대, daily-OHLCV imputed VAP — 같은 기법을 **아래쪽 지지**로 대칭 적용 가능)

**유용하나 overfit 주의(confluence로만):**
4. 주/월 피벗 — 공식적·널리 추종, 단 종목 비특이적 — [Wikipedia Pivot point](https://en.wikipedia.org/wiki/Pivot_point_(technical_analysis))
5. **MA200** — confluence이지 정의 아님. **대표님 논제 정확**: 짧은 MA는 장기 지지를 정의하면 안 됨. "군중이 보는 참조선"으로만.
6. 피보나치 되돌림 — anchor 선택이 주관적 → overfit↑. swing/VAP/base와 **겹칠 때만**.
7. 라운드 넘버 — 단독 신호 약함.

학술 경고(채택): S/R 돌파의 실증 근거는 **혼재(mixed)** — 반드시 측정해야 함. — [Lo, Mamaysky & Wang 2000, J. Finance](https://onlinelibrary.wiley.com/doi/10.1111/0022-1082.00265), [Chung & Bellotti 2021](https://arxiv.org/abs/2101.07410). 단, **공표된(많이 추종되는) 레벨**의 반등률이 규칙기반 임의 레벨보다 유의하게 높음 = **"power of agreement"** — [Osler 2000](https://www.mdpi.com/2227-7390/10/20/3888) 인용(MDPI 2022 리뷰 경유, Osler 원문 미직접확인). → 더 많이 테스트된 zone에 가중.

### 2.3 멀티 타임프레임 정렬

- **상위 TF가 zone 정의**: 주봉/일봉/4시간 (대표님 "긴 TF 지지" 직접 반영)
- **하위 TF가 트리거 정의**: 1시간/30분/일봉 종가
- **짧은 MA는 지지를 정의하지 않음** — 트리거 컨텍스트로만
근거: 장기 S/R이 단기 인트라데이 레벨보다 유의 — [Investopedia S/R basics](https://www.investopedia.com/trading/support-and-resistance-basics/). V3 자산: `weekly_bars.py`(MTF confluence — `compute_mtf_confluence`).

### 2.4 Confluence 스코어 제안 (Codex, **소프트 점수**이지 하드 게이트 아님)

```text
zone_strength = 0.30*swing_cluster + 0.20*volume_profile + 0.15*consolidation_base
              + 0.10*weekly_monthly_pivot + 0.10*MA200_confluence
              + 0.05*round_number + 0.05*fib + 0.05*recency_decay
```
V3 규칙: confluence가 불완전하다고 **좋은 회사를 하드 필터하지 말 것**. 랭킹·트레이더측 리스크 사이징에만 사용. (가중치 = 측정전 가설, 원칙 G.)

---

## 3. Falling Knife(떨어지는 칼) 방어 — 결정적

### 3.1 무엇이 "칼 잡기"를 막나

지지 터치만으론 불충분. **최소 하나** 요구:
- 인트라데이 침투 후 일봉/1시간 종가가 **zone 안으로 복귀(reclaim)**
- zone에서 **반전 캔들**(hammer/engulfing) + **다음 봉 확인**
- **거래량 항복(capitulation)**: `volume >= 1.5~2.0x` 20일 중앙값(관행 시작값)
- breadth/regime이 **가속 하락 아님**
- **신규 펀더멘털 파탄 없음**: 실적 경고·신용 이벤트·유상증자·거래정지·감사 이슈
거래량 확인 = 표준 — [Wikipedia Volume analysis](https://en.wikipedia.org/wiki/Volume_analysis). 1.5~2.0x는 **관행**(증명된 보편 임계 아님).

KR 실증(X):
- "남들이 피철철 흘리며 **떨어지는 칼날 잡으며 바닥 만들어 줄 때까지 기다렸다가** 그 이후의 달리는 말에 올라타기" — [@simplspark, X 1995375586412470783](https://x.com/simplspark) → reclaim/확인 후 진입 정서
- "떨어지는 칼날 잡아서 눈물의 손절쇼했던 LIG넥스원이 손절기준가에서 12만원 올랐다... 순환매 속도" — [@khyo_oo, X 2010324966642995694](https://x.com/khyo_oo) → 손절 후 반등 = 무효화의 양면성(실증적 고통)

### 3.2 정량 무효화 규칙 (Codex, 시작 가설)

```text
# KOSPI 기본
zone_invalidated if daily_close < zone_low - max(0.75*ATR14, 1.5%, 3틱)

# KOSDAQ / 고변동
buffer = max(1.0*ATR14, 2.5%, 5틱)

# 엄격 확인(real breakdown):
real_breakdown if
   2연속 일봉 종가 < buffered zone_low
   OR 주봉 종가 < zone_low
   OR (종가 < zone_low AND volume >= 2.0x 20d median AND 다음날 reclaim 없음)
```
컨텍스트: O'Neil/IBD는 매입가 −**7~8%** 최대손실 룰, 약세장엔 −**3~5%** 더 타이트 — [IBD when to sell](https://www.investors.com/how-to-invest/when-to-sell-stocks/). ATR 스톱·Chandelier는 보통 **3 ATR** 관행(StockCharts/LeBeau, Codex 직접 미확인 → practitioner convention). KR 실증: "기계적 손절 라인을 **−10~20%**로 세팅(복구 수익률 차이가 크지 않은 구간)" — [@nakjumon, X 2067935066198777977](https://x.com/nakjumon); "손절 기준 명확히, **20일선 이탈 시 매도**" — [@byungjun7218, X 2067935066198777977 인접](https://x.com/byungjun7218).

### 3.3 False break(흔들기) vs Real breakdown

| | False break / 셰이크아웃 | Real breakdown |
|---|---|---|
| 저가 | zone_low 하회 | zone_low 하회 |
| 종가 | zone 안/위로 **복귀** | buffered zone_low **아래 마감** |
| 다음 봉 | lower low 안 만듦 | 후속 하락 종가 / 리테스트 실패 |
| 거래량 | 高이나 가격 **거부(rejection)** | 매도 거래량 `2x` median 초과 |
| 시장 | — | breadth·섹터 동반 약화 |

V3 자산: `reversal_confirmation.py`(반등봉 + 항복거래량), `tail_reversion.py`, `oversold.py` — 이미 confirmation 후보를 산출.

---

## 4. 한국 시장(KOSPI/KOSDAQ) 특성 — 구체

### 4.1 거래 규칙 (KRX 공식)

- 정규장 **09:00–15:30**, 호가접수 **08:00–15:30**, 매매단위 **1주**, 가격제한 **±30%**, 결제 **T+2**
- 틱 사이즈는 가격대별 상이(고가구간 KOSPI vs KOSDAQ 차이)
- **VI(변동성완화장치)**: 연속매매 → 2분 단일가. **NXT는 VI 시 2분 거래정지(신규 주문 불가)** — [asiae 2025-04-03](https://www.asiae.co.kr/article/2025040315170045038)
- 서킷브레이커: 지수 **−8%/−15%/−20%** 단계 발동
- 출처: [KRX Guide to Trading PDF](https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf)
- **NXT(넥스트레이드)**: 프리 08:00–08:50 / 메인 09:00:30–15:20 / 애프터 15:40–20:00(총 12h). mid-price·stop-limit 주문 — [nextrade.co.kr](https://www.nextrade.co.kr/). ⚠️ V3 방침(뼈대 결정)=**NXT 시세 read-only 측정만**.

### 4.2 거래세 (2026 확정)

- 2024년 0.18% → 2025년 0.15% → **2026-01-01부터 KOSPI/KOSDAQ 상장주식 양도 0.20%**(농특세 포함). KONEX 0.10%. **매도측만**. — [PwC Korea other taxes](https://taxsummaries.pwc.com/republic-of-korea/corporate/other-taxes) (2026-06-04 리뷰). V3 자산: A1 슬라이스에서 0.20% 이미 검증·반영.

### 4.3 KOSPI vs KOSDAQ 함의 (사이징)

- KOSDAQ = SME/성장 시장(NASDAQ 유사), KOSPI = 대형·성숙 — [Wikipedia KOSDAQ](https://en.wikipedia.org/wiki/KOSDAQ)
- 봇 함의: **KOSDAQ 사다리는 더 넓은 변동성 버퍼 + 엄격 유동성 필터**. KOSPI 대형주는 타이트한 틱/슬리피지 가정 가능하나 섹터 집중·재벌 거버넌스 리스크. **"KOSDAQ=항상 나쁨/KOSPI=항상 안전" 가정 금지** — 종목별 ATR·갭빈도·회전율·거래정지 이력 측정.

### 4.4 "우량주" 정의 (브랜드 아닌 측정 가능 펀더멘털)

- QMJ(Quality Minus Junk): profitable·growing·safe·well-managed — [Asness, Frazzini, Pedersen, SSRN 2312432](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2312432)
- **Piotroski F-score 0–9** — V3 자산 `piotroski.py` 이미 존재 — [Wikipedia F-score](https://en.wikipedia.org/wiki/Piotroski_F-score)
- KOSPI200 멤버십/free-float = **유동성** 프록시이지 quality 아님 — [Wikipedia KOSPI 200](https://en.wikipedia.org/wiki/KOSPI_200)
- **재벌 ≠ 자동 우량**: 지배구조·소액주주 리스크 — [Investopedia chaebol](https://www.investopedia.com/terms/c/chaebol-structure.asp)
- **value trap 경고(X)**: "우량주에 장기투자 하라는 말이 위험한 이유 — 1990년 시총상위 한전·포스코·조상제한서(은행) 지금 다 사라짐" — [@KyleKim84, X 2067983834290024954](https://x.com/KyleKim84). → 낮은 PBR 단독 ≠ quality. 실적안정·현금흐름·재무안전·구조적 쇠퇴 태그 부재 요구.

### 4.5 NPS(국민연금) "지지매수" 신화 — 인코딩 금지

Codex: NPS가 예측 가능한 "지지매수"를 제공한다는 **신뢰할 규칙 미확인**. → "연기금 support"를 **구조적 지지로 인코딩하지 말 것**. 관측된 연기금 순매수는 **소프트 flow 피처로만**, 전진검증 후. (DART로 NPS 포트 추적 가능 — [@JINBA126771, X 2041874805251830092](https://x.com/JINBA126771) — 단 시차·일부만.)

### 4.6 KR 리테일 개념

| 용어 | 의미 | V3 판정 |
|---|---|---|
| **물타기** | 손실 포지션 평단 낮추기 | 무한·펀더 악화 시 위험 |
| **분할매수** | 계획적 단계 매수 | 유한·사전사이징·무효화 바운드면 **허용** |
| **무한매수법(라오어)** | 미국 ETF 반복매수 | 라오어 *라오어의 미국주식 무한매수법*(1차 미확인). **martingale-like** — 모든 추가가 캡·리스크예산·청산안전이 아니면 위험. X 화제: [@mad_dogdebt, X 2055279390812938538](https://x.com/mad_dogdebt) |

---

## 5. V3 측정용 구체 파라미터 후보 (시작값 + 근거 — 전진검증 대상, 가정된 진리 아님)

| 컴포넌트 | 시작값 | 근거 |
|---|---|---|
| Universe | KOSPI/KOSDAQ, **거래정지/관리/투자위험/경고 제외** | KRX 거래정지·관리종목 hazard |
| Quality 하드 floor | 영업CF 양수, 추세 EPS 비음수(또는 명시 turnaround 태그), 섹터별 부채/자본 캡, going-concern/감사 red flag 없음 | value trap 회피 |
| Quality 소프트 점수 | QMJ(profit/growth/safety/payout) + Piotroski 0–9 | 학술/실무 quality |
| 지지 lookback | 일봉 252–756, 주봉 52–156 | 장기 지지만 |
| Swing low pivot | 일봉 5L/5R, 주봉 3L/3R | 봇-객관 국소최소 |
| 클러스터 tol | `max(1.5%, 0.5*ATR20, 3틱)` | 단일선 정밀 회피 |
| Zone 폭 캡 | `<= 6%` 또는 `<= 1.5*ATR20`; 초과 시 분할 | 거대·미정의 "지지" 방지 |
| VAP | 252d 거래대금, bin `0.5~1.0%` | 고거래량 노드 |
| 최소 confluence | ARMED=2 독립지지, WATCH=1 | 스캐너 recall↑, 트레이더 precision |
| Tranche 수 | **2~3 max** | 유한 사다리 |
| Split | **`50/30/20` default**, `40/30/30` aggressive | 하락에 비중증대 회피 |
| Spacing | 균등 or `0.3~0.5*ATR14` | 변동성 정규화 |
| 1차 진입 | 터치 + 1시간/일봉 거부(rejection) 선호; 옵션 소형 20–40% probe | falling-knife 통제 |
| Add 규칙 | 하위 tranche는 **무효화 아닐 때만**; 마지막 tranche는 **reclaim/reversal 요구** | 맹목 averaging 방지 |
| 공유 스톱 | `zone_low - max(0.75*ATR14, 1.5%, 3틱)` | 가격+변동성 버퍼 |
| KOSDAQ 스톱 | `zone_low - max(1.0*ATR14, 2.5%, 5틱)` | 고변동/유동성 불확실 |
| 아이디어당 리스크 | 정상 **1.0% E**, **하락장 0.25–0.75% E** | 하락장=사이즈 축소(차단 아님) |
| Time stop | `5~10` 세션 내 zone 중간 reclaim 없으면 / `10~20` 세션 무반등 → 청산·타이트닝 | 자본 교착 회피 |
| Regime 게이트 | **차단 아님**; KOSPI < MA200(또는 10개월 SMA)면 리스크 절반+확인 요구 | Faber 추세필터를 **리스크 스케일러**로 — [Faber, SSRN 962461](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461) |
| Breadth 게이트 | 심한 악화 시 사이즈↓, quality 지지 **자동차단 안 함** | over-filter 회피. Zweig breadth thrust 관행=10일 breadth 40%→61.5% — [Investopedia](https://www.investopedia.com/terms/b/breadth-thrust-indicator.asp) |
| 동시 종목 수 | 4–8, 섹터 캡 25–35% | 상관 통제 |
| 갭/슬리피지 | 백테스트에 `>= 0.5*ATR_daily` 스트레스 | ±30% 한도·갭 리스크 |

---

## 6. Pitfalls — 봇이 피해야 할 것

1. **모든 하락을 "지지"라 부름** → swing/VAP/base confluence + zone 폭 캡 요구. 지지강도는 반등 횟수↑로 상승하나 시간 감쇠 — [Chung & Bellotti](https://arxiv.org/abs/2101.07410)
2. **무한 물타기** → max 2–3 tranche, 1R 공유 스톱, 무효화 시 잔여 취소 — [Investopedia Martingale](https://www.investopedia.com/articles/forex/06/martingale.asp)
3. **하드 스톱 부재** → 첫 주문 전에 공유 스톱 존재 — [Investopedia risk mgmt](https://www.investopedia.com/articles/trading/09/risk-management.asp)
4. **"우량주" = 브랜드 숭배** → profit·safety·growth·payout·회계강도·유동성으로 — QMJ/Piotroski
5. **노대형주 value trap** → 낮은 PBR ≠ quality. 실적안정·CF·재무안전·구조적쇠퇴 태그 부재 요구 (X @KyleKim84 사례)
6. **KR hazard 무시** → 거래정지·관리종목·상폐심사·투자위험 하드 제외. 유상증자=상폐회피 신호일 수 있음 — [easylaw 관리종목/상폐](https://easylaw.go.kr/CSP/CnpClsMain.laf?popMenu=ov&csmSeq=1701&ccfNo=1&cciNo=2&cnpClsNo=2)
7. **VI·가격한도·갭** → 스톱 미체결·하한가 시나리오·지연청산 모델링 — KRX guide
8. **NPS 신화** → 연기금 순매수는 측정 소프트 flow 태그로만. "NPS floor" 가정 금지
9. **생존편향** → 백테스트에 상폐·정지·관리·증자·구조적 손상 종목 포함(데이터 가용 시)
10. **스캐너 recall 과필터** → 지지-quality 후보는 WATCH/ARMED 소프트 기회 태그로. 최종 precision은 트레이더 activation+리스크엔진(V3 설계 원칙: 하드필터는 객관적 거래불가 차단만)

---

## 7. V3 기존 자산 재사용 vs 갭 (grep 확인)

### ✅ 이미 존재 — 재사용 (코드 grep 실측)

| 필요 기능 | V3 자산 | 확인 |
|---|---|---|
| **anti-martingale 사다리 + 1R 공유 스톱** | `v3_trader/entry/tranche_plan.py` | ⭐ **핵심**: `TranchePlan.__post_init__`가 (a) **trigger_price 엄격 하강**(L209–212), (b) **plan_stop < 최저 tranche**(L213–216), (c) **qty NON-INCREASING**(L219–225 `pairwise`, "anti-martingale violated" raise)를 강제. `build_tranche_plan(weights=...)`은 **non-increasing weights** 요구(증가=martingale **거부, 묵시수정 안 함**), 단일 `base` 스칼라로 **총리스크 ≤ 1R 예산 AND 총노셔널 ≤ equity×max_position_pct** 동시 바인딩, sub-1주 trailing tranche는 정직 drop. → §1.4 공식 + §1.5 50/30/20(=non-increasing) **그대로 구현됨**. KR 관행 30/50/20·1:2:7(§1.5 ❌)은 **구조적으로 reject**. |
| 사다리 무효화 reaper | `v3_trader/entry/limit_reaper.py` | `STALE_TIMEOUT`(미체결 수명) + `PLAN_INVALIDATED`(plan_stop 관통 시 fan-out, `decide_plan_invalidation`). §3 무효화 게이트의 order-path 절반. |
| 지지 **구간(zone)** confluence | `v3_discord/scanner/level_confluence.py` | `ConfluenceZone`(zone_lo/hi), `nearest_support_zone`. §2.1·§2.4 zone 본체. |
| 위쪽 매물대(VAP 기법) | `v3_discord/scanner/specialists/overhead_supply.py` | daily-OHLCV imputed VAP → **아래쪽 지지 VAP로 대칭 적용 가능**(§2.2-③). |
| MTF(주봉) 정렬 | `v3_discord/scanner/weekly_bars.py` | `compute_mtf_confluence`, `aggregate_weekly`. §2.3 상위 TF zone. |
| 풀백/되돌림 진입 | `pullback.py`(52w high pullback) | §2 되돌림. |
| 과매도/반전 확인 | `oversold.py`, `tail_reversion.py`, `reversal_confirmation.py` | §3.1 확인 캔들·항복거래량(`compute_reversal_signal`=반등봉+항복). |
| Falling-knife 반전확정 | `reversal_confirmation.py` + 직전 트랙 `reversal_confirmation`(S4 트랙) | §3.3 false-break vs breakdown 부분. |
| 우량주 펀더멘털 | `piotroski.py`, `sue_pead.py`, `dart_disclosure.py` | §4.4 quality 하드 floor + 소프트 점수. |
| 리스크 사이징/스톱 | `v3_trader/risk/*`, RiskEngine, A2 size-aware 비용, A3 drawdown breaker | §1.4·§5 리스크. |
| Regime 코호트 LABEL | KospiRegime(BULL/SIDEWAYS/BEAR 라벨, 게이트 아님) | §5 regime=리스크 스케일러(차단 금지)와 정합 — 단 현재는 라벨만. |

### 🔲 갭 — 신규 제안 (측정전 가설·order-path는 attended+Codex)

| 갭 | 제안 | 위험도 |
|---|---|---|
| **G1. 장기 지지 zone PRODUCER** | swing-low(252–756d/52–156w 클러스터) + base + 아래쪽 VAP node를 **`zone_strength` 소프트 점수**(§2.4)로 통합하는 specialist(`long_support_zone.py` 류). `level_confluence`/`overhead_supply` 기법 재활용. family={} measure-first. | 저(scanner-side·trade-inert) |
| **G2. zone → ladder_prices/plan_stop 산출** | quality+zone 후보를 `build_tranche_plan`의 입력(ladder_prices=zone 내 균등 or 0.3–0.5 ATR 간격, plan_stop=§3.2 공식)으로 매핑하는 어댑터. **`tranche_plan.py` 자체는 무수정**(이미 완비). | 중(트레이더 진입경로 연결) |
| **G3. Falling-knife 무효화 GATE(scanner+trader)** | §3.2 `zone_invalidated`(close < zone_low − max(0.75ATR14,1.5%,3틱)) + reclaim/확인 요구를 진입 전 게이트로. `reversal_confirmation` 소비. `limit_reaper.PLAN_INVALIDATED`와 정합. | 중–고(진입 차단 로직, attended) |
| **G4. 하락장 리스크 스케일러** | KospiRegime BEAR 라벨 → r=0.25–0.75% E로 **사이즈 축소**(차단 아님, §5). RiskEngine 사이징에 regime 곱셈자. Faber 근거. | 중(order-path, Codex /codex-safety) |
| **G5. KR hazard 하드 제외 필터** | 관리종목·거래정지·투자위험·상폐심사·최근 유상증자(상폐회피 의심)를 universe에서 하드 제외. DART/KRX probe. | 저–중(데이터 게이트) |
| **G6. Time-stop / 자본교착 청산** | §5 time-stop(5–10세션 미reclaim → 청산/타이트닝). 보유관리 로직. | 중(order-path, attended) |

> 모든 신규 family는 **family={} 비우고 forward edge 측정 후 가중**(원칙 G). order-path(G2/G3/G4/G6)는 attended 점화 + Codex /codex-safety 비타협. scanner-side(G1/G5)는 자급 검수.

---

## 출처 신뢰도 표기

- **교과서/학술(고신뢰)**: Investopedia(정의), Chung & Bellotti 2021(arXiv), Lo/Mamaysky/Wang 2000(J.Finance), Asness/Frazzini/Pedersen QMJ(SSRN), Faber(SSRN), Piotroski(Wikipedia 경유), PwC(세금), KRX/NXT 공식.
- **practitioner-cited(1차 일부 미확인)**: Turtle 0.5N/2N(2차 다수 일치), Tharp R-multiple(서적), O'Neil 7–8% / 3 ATR Chandelier(관행), Osler 2000(MDPI 리뷰 경유 인용), 라오어 무한매수법(서적).
- **KR 실전 정성(X — 본문 인용, 일반화 금지)**: @Xgngu12(펀더+분할+악재중단), @simplspark(reclaim 후 진입), @khyo_oo(칼날 손절 후 반등), @nakjumon(기계적 −10~20% 스톱), @byungjun7218(20일선 이탈 매도), @KyleKim84(value trap), @mad_dogdebt(무한매수법 화제).
- **미확인(yt-dlp 자막 불발)**: O4kSwD93XCM "초보와 고수의 분할매수 차이", K29YtaJf03U "분할매수 제대로 배우면 손해 볼 일 없다", eGsARbxufB0 "Split buying: 90% of the time this is a failure" — **제목·존재만 확인, 본문 미확인** → 결론 도출에 미사용.
- **모든 수치 = 전진검증 대상 가설**(원칙 G). alpha 아님.
