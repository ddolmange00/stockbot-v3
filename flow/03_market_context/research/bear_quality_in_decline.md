# 하락장 우량주 선별 (재무건전성·낙폭과대·생존종목·실적견조) — 매수기회化 리서치

> 작성: 2026-06-20 · 트랙: flow/03 (market_context 인접 — 종목선별/진입 archetype)
> 목적: 대표님 방향 — "하락장 = 매수차단이 아니라, **장기 지지선에서 좋은 종목을 줍는 기회**"를
> 정량화·구현해 **자동매매 수익률**을 올린다. 짧은 TF 이평/지지 대신 **긴 TF(주봉·4h·1h) 지지구간**에서
> 1·2차 분할매수. 스캔 = 차트만이 아니라 "좋은 회사를 싸게 줍는" 선별.
> 규율(원칙 A): 모든 비자명 주장에 출처(URL/핸들/영상ID) 인용. 미확인은 "미확인/synthesis" 표기. 추정 금지.
> 조사 도구(총동원): X(twitter -c) 실전 트레이더 / WebSearch+codex(GPT-5.5 xhigh) 심층 / (YouTube=환경에서 format 추출 불가, 아래 §출처 한계 참조).
> measure-first 잔재(원칙 G): 신규 신호는 family={} 분리생산 → forward verdict 통과 후 가중. hard-gate 금지.

---

## 0. 핵심 결론 (V3 적용 형태)

이 전략을 "하락장이라 산다"로 정의하면 안 된다. 정확한 정의는 **5중 교집합**이다:

```text
BEAR_QUALITY_ACCUMULATE =
  ① QUALITY survivor   (재무건전성 — 망하지 않을 회사: F-score·Altman·coverage·FCF)
  ∧ ② DISCOUNT         (낙폭과대 — 자기이력 대비 싸짐: 52w 고점대비 drawdown·5y 밸류 percentile)
  ∧ ③ MAJOR SUPPORT    (장기 지지 — 주봉/200주/매물대 노드, 1h 단기지지 아님)
  ∧ ④ CONFIRMED HOLD   (떨어지는 칼날 아님 — reclaim·higher-low·거래량 dry-up·반전봉·시간확인)
  ∧ ⑤ CAPPED TRANCHE   (anti-martingale — 총 risk ≤ 1R, 1·2차 분할, 하락이유로 추매 금지)
```

> **단일 조건만으로는 전부 실패한다.** ①만 = 가치함정(value trap), ②만 = 칼날, ③만 = 지지 이탈,
> ④만 = 펀더 무시한 차트매매, ⑤ 누락 = 마틴게일 파산. **교집합이 alpha**이고, 각 축을 V3는
> **soft archetype + cohort 축**으로 분리생산해 forward edge를 측정한다(원칙 G).

**hard block은 "객관적 거래불가"만**(regime_detection.md §0 수렴): 서킷브레이커·VI·data-quality 실패.
나머지(quality 점수·drawdown·support score·reversal 신호)는 전부 **soft + cohort**. 과거 kospi_trend_ok
영구제거 교훈([[project-shadow-default-trading-20260615]])과 정합 — "bear인데 강한 우량주 기회"를 막지 않는다.

**대표님 방향과의 핵심 정합**: 봇이 하락장에 매수를 끄는 게 아니라, 위 ①~⑤ 교집합에 든 종목을
**랭킹 상위로 올리고** 장기지지 도달 시 1차 진입권을 주는 구조 = "줍는 기회"의 자동화.

---

## 1. QUALITY / 재무건전성 — 하락장 생존 종목 선별

### 1.1 핵심 지표 (인용가능 근거 + KR 적용)

| 지표 | 결정 규칙 (시작점) | KR 적용 주의 | 출처 |
|---|---|---|---|
| **Piotroski F-score** | 0-9. `F≥7` strong / `F≥6` 후보 / `F≤3` avoid. **binary gate 금지**(값으로 노출) | V3 이미 구현(`piotroski.py`, coverage 동반해석 필수) | Piotroski 2000; Stockopedia/QuantifiedStrategies 백테스트 ↓ |
| **Altman Z-score** | 제조업: `Z>3.0` safe / `Z<1.8` distress. 비제조=Z'' 변형. **금융주 적용불가** | KR 제조업(반도체·화학·철강) 多 → 적용성 좋음. 금융/지주 제외 | Altman 1968 (synthesis 인용) |
| **Ohlson O-score** | logit 부도확률. `P<0.2` prefer / `P>0.5` avoid. sector/period 재보정 필요 | KR 상장사 재보정 전엔 보조신호 | Ohlson 1980 (codex synthesis) |
| **Beneish M-score** | 회계조작 위험. `M<-2.22` clean / `>-1.78` 위험(자료마다 -2.22~-1.78 혼용) | DART 재무제표 8변수(DSRI·GMI·AQI·SGI·DEPI·SGAI·LVGI·TATA) | Beneish 1999; Investopedia(임계 -1.78) |
| **Sloan accruals** | high-accrual avoid. `CFO>NI` 가점(이익의 질). N/A와 0 분리 | KIS는 CFO 결측 多 → DART 보강 | Sloan 1996 (codex synthesis) |
| **이자보상배율(interest coverage)** | `>3` 최소 / `>5` strong (영업이익/이자비용) | KR 한계기업(좀비) 판별 핵심. **V3 미구현** | 표준 신용분석 |
| **부채/레버리지** | net debt/EBITDA `<2.5`; debt/equity `<100%`(일반제조); current ratio `>1.2` | V3 `debt_ratio`·`current_ratio` 이미 존재 | 표준 |
| **FCF 안정성** | CFO TTM 양(+); FCF 양 `≥3/5년`; **배당/자사주가 부채로 조달 아님** | DART 현금흐름표 | synthesis |
| **Gross profitability** (Novy-Marx) | gross profit/assets sector 상위 30-50% | Fama-French 5요인(수익성·투자)이 3요인보다 설명력↑ | Novy-Marx 2013; Fama-French 2015 |
| **Quality Minus Junk (QMJ)** | quality = safe·profitable·growing·well-managed. global premium | "quality 가격이 쌀 때(=스트레스/버블말기) 미래 QMJ 수익↑" → **하락장에 우량주가 가장 싸다**는 이론적 뒷받침 | Asness/Frazzini/Pedersen, *Review of Accounting Studies* (SSRN 2312432) |

### 1.2 인용가능 백테스트 증거 (하락장 우량주 = 실증 우위)

- **Piotroski는 하락장에서 유일하게 +수익 낸 전략**: 약 10년간 연 **24.9%** (S&P500 **2.6%** 대비).
  최소 F-score 필터(특히 **F≥7**)는 재무 최약체를 제거해 **drawdown을 줄이고 risk-adjusted return 개선**.
  (Source: Stockopedia "Piotroski F-Scores" splash, stockopedia.com/splash/piotroski; QuantifiedStrategies
  "Piotroski F-Score Strategy", quantifiedstrategies.com/piotroski-f-score-strategy/)
- Piotroski 원논문: high book-to-market(싼) 종목 안에서 회계강건 회사 선별 → 평균 가치전략 대비 **연 +7.5%↑**,
  롱숏 **연 23%**. (Source: Piotroski 2000, 위 2차 재인용)
- **고-F + 6/12개월 양(+)모멘텀 결합**이 타이밍 개선 = "이미 재평가가 시작된 싼 우량주"를 산다 →
  순수 저점매수보다 성공률↑. **단순 falling-knife 회피와 동일 원리**(아래 §3). (Source: Stockopedia/QuantifiedStrategies)
- **QMJ**: 미국 + 24개국에서 유의한 risk-adjusted return. "quality 가격이 낮을 때(인터넷버블 저점) 미래 QMJ 수익이 높다."
  → 하락장 = quality가 싸지는 국면 = 줍는 타이밍의 학술적 정합. (Source: Asness/Frazzini/Pedersen, SSRN 2312432;
  econ.yale.edu/~shiller/behfin/2013_04-10/asness-frazzini-pedersen.pdf)

### 1.3 실전 트레이더(X) 관점 — 펀더 우선·차트 후순위

- **@Xgngu12**: "차트만 보고 진입 안 함. **펀더멘탈 공부(1순위)** → 그 대비 주가위치 파악 → 싸보이면 진입 →
  더 떨어질 수 있으니 **분할** → 오르면 냅두고 더 떨구면 분할매수 → **큰 악재 발생 시** (추매 중단)."
  (Source: X @Xgngu12, 검색 "주봉 지지선 분할매수 손절")
- **@jjang0619 (95♥)**: "국장 = **우량주(삼성전자·SK하이닉스·대한항공 등) 위주로 많이 떨어질 때 분할매수**. 개별주 불안하면 KODEX200 지수."
  (Source: X @jjang0619, "장기 지지선 매수 우량주")
- **⚠️ 반례·리스크 경고 @KyleKim84 (18♥)**: "**우량주 장기투자가 위험한 이유** — 1990년 시총상위(한전·포스코·'조상제한서'
  은행들)는 지금 다 사라졌다(제일은행 등)." → **"우량주"는 시점-상대적**이며 영원하지 않다. **재무건전성은 재평가
  필수**(과거 우량 ≠ 현재 우량). family={} measure-first + 분기 재산출이 이 함정의 방어. (Source: X @KyleKim84)

---

## 2. QUALITY AT A DISCOUNT — 낙폭과대 우량주 (가치함정과 구분)

핵심 원리: **quality floor 먼저, oversold 둘째.** 순수 mean-reversion을 junk/고부채/이익붕괴 종목에 적용하면
death-spiral(가치함정). 좋은 조합 = ①의 quality 통과 ∧ 자기이력 대비 싼 가격.

| 축 | 시작점 임계 | 근거/주의 |
|---|---|---|
| **52w 고점대비 drawdown** | KOSPI 우량주 `20~40%` / 경기민감·KOSDAQ `25~50%`. **`>60%`는 bargain보다 distress 적신호** | codex synthesis. 너무 깊은 낙폭 = 펀더 훼손 가능성 |
| **자기 밸류 percentile** | 자사 5년 P/B 또는 EV/EBITDA percentile `<30%` | "P/B<1"은 **Korea discount** 때문에 흔함 → 단독 매수신호 아님(§5) |
| **수익성 동반** | ROE `>8~10%` ∧ FCF 양(+) ∧ 주주환원 개선 | P/B 싸다 + ROE/FCF 좋다 = 진짜 할인. P/B만 싸면 가치함정 |
| **oversold 태그** | 주봉 RSI `30~40`, 일봉 RSI `<30`, 200d 대비 `-10~-30%` | **RSI 단독 = 진입 아님**(보조 cohort). near 200주/주봉 지지와 결합해야 |

> **drawdown 밴드의 의미**: 너무 얕으면(<15%) 기회 아님, 너무 깊으면(>60%) 펀더 의심. **U자형 sweet spot**.
> 정확한 밴드는 KR forward 측정으로 calibration(시작점일 뿐). (Source: codex GPT-5.5 xhigh synthesis)

**V3 기존 자산**: `pullback.py`(52w 고점대비 5-10% 얕은 풀백, 추세주 dip), `oversold.py`(깊은 dip mean-reversion,
이미 secular uptrend 필터 보유), `tail_reversion.py`(꼬리위험 반전). → **drawdown 밴드(15-60%)는 pullback(얕음)과
oversold(깊음) 사이의 중간대를 비워둠** = 신규 "discounted-quality" 축의 자리(§7 갭).

---

## 3. FALLING KNIFE 회피 — 칼날 vs 줍는 자리 구분

이 전략의 **생사를 가르는 부분.** 대표님 핵심 질문이기도 함.

### 3.1 실전 트레이더(X) — 가장 응축된 방법론

- **@moneynena (99♥) — 핵심**: "**'저점'은 실시간으로 절대 판단 불가.** 추세 반전 신호는 **후행 지표**(MACD·거래량
  모두 돌아선 뒤에야 기준선 넘음). 저점 맞추기 게임이 아니라면 → **지지선 근처 분할매수 + 추세 전환 확인 후
  추매** 전략." → V3 ④ CONFIRMED HOLD의 정의 그 자체. (Source: X @moneynena)
- **@dongdongtaem**: "**떨어지는 속도가 가파르면 추가매수 신중히, 느슨하면 적당히**" → **하락 속도(velocity) gating**.
  급락 중 추매 금지, 감속(deceleration) 후 진입. (Source: X @dongdongtaem)
- **@nine_dodob**: "1차 지지선 부근 **반등 신호 나오면** 소량 매수, 추가하락 시 2차 지지선에서 분할" → 신호-게이팅된 tranche. (Source: X @nine_dodob)
- **@nandeyare (166♥)**: 손절 원칙 — "추세선 보고 진입한 경우 **바로 이탈 시 손절**" → 지지 이탈 = 가설 무효 = 즉시 손절(마틴게일 금지). (Source: X @nandeyare)

### 3.2 reversal confirmation 스택 (codex synthesis + V3 자산)

매수는 **하락이 시장/섹터/수급 주도(펀더 정상)일 때만**. 다음 중 N개 확인:
1. **거래량 dry-up**: 지지 retest 시 거래량이 20d 평균 미만 / percentile `<30` (매도 소진). → V3 `volume_dryup.py` 보유.
2. **reclaim**: 4h 또는 일봉 종가가 지지구간 상단 재돌파.
3. **higher-low**: 4h/일봉 2차 저점이 1차 저점 위.
4. **bullish divergence**: 가격 저점↓ but RSI/MACD 저점↑ (확정용, 단독 아님).
5. **반전봉**: 주봉 지지 부근 hammer/engulfing + 다음봉 종가가 그 고가 위. → V3 `reversal_confirmation.py` 보유(반등봉 + 항복거래량).
6. **시간확인**: 최소 `2×4h 종가` 또는 `3~5 일봉 세션` 지지 유지.

**회피 신호(매수 금지)**: 거래량 늘며 신저가 / 지지 이탈 후 무-reclaim / VI·서킷브레이커 패닉 종가 /
F-score 악화 / accrual 급증 / 레버리지 상승 / 외국인·프로그램 매도 가속.

### 3.3 학술 — "support 매수"는 약하지만 존재하는 우위 + 시간감쇠

- support/resistance는 일부 실증적 근거 있으나 **시간이 지나며 감쇠**. 과거 bounce가 많은 레벨일수록 다시 bounce할
  확률↑(단, decay 존재). (Source: codex synthesis 인용 Chung/Bellotti류 — **미확인**: 정확한 논문 식별 못 함, 보조 근거로만)
- Fibonacci 고정레벨은 **증거 약함** — 흔히 쓰이나 통계적 유의성 미확인. → V3는 **낮은 가중**만. (Source: codex synthesis)

---

## 4. 장기 지지 정량화 — 긴 TF (주봉·4h·1h·200주·매물대)

대표님 핵심: **짧은 TF 이평/지지 대신 긴 TF 지지구간.** support를 "선"이 아닌 "구간(zone)"으로 점수화.

### 4.1 support score 구성 (시작점 가중, 100점)

| 요소 | 가중 | 정의 |
|---|---|---|
| **TF 가중** | 25 | 주봉/200주 > 일봉 > 4h > 1h (긴 TF일수록 강함 — 대표님 방향) |
| **touch 수** | 20 | `≥3` 터치 / `≥6개월` 기간. 터치 후 반등폭 클수록 강함 |
| **매물대(VAP/volume node)** | 20 | high-volume node / 직전 베이스 / price-by-volume 클러스터. → V3 `overhead_supply.py`의 **support측 대칭**(현 매물대는 천장만) |
| **confluence** | 15 | 전저항→지지 전환 / 200주·200일 / 주요저점 anchored VWAP / 라운드넘버 / 직전 횡보 |
| **confirmation** | 15 | reclaim·higher-low·dry-up·반등거래량 (§3.2) |
| **data/유동성** | 5 | tight spread·non-stale |
| **페널티** | − | 이미 이탈 −25 / 이벤트 갭 관통 −20 / 약한 터치 과다 −10 / zone 폭 >10-12% −10 |

(Source: codex GPT-5.5 xhigh synthesis. 가중치는 시작점, forward 측정으로 재보정 — 원칙 G)

### 4.2 핵심 구분: "주요 장기지지" vs "사소한 지지"

- **major**: 주봉/200주 + 매물대 노드 + 다중터치(≥3, ≥6개월) + confluence. → tranche 1차 진입권.
- **minor**: 1h/4h 단발 지지, 터치 1-2회, 거래량 근거 없음. → 진입권 없음(관찰만).
- ⚠️ "4h support ≠ 장기지지" — 주봉/200주/베이스 거래량이 지배해야 major. (Source: codex synthesis)

---

## 5. KOREA-SPECIFIC (KOSPI/KOSDAQ 하락장 특성)

| 주제 | 사실 | 함의 / 출처 |
|---|---|---|
| **Korea discount** | 2024년 KOSPI 기업 약 **2/3가 PBR<1**(장부가 미만). Value-up 프로그램 = 자본효율·주주환원 개선 목표 | **P/B<1 단독 = 매수신호 아님**. 주주환원/ROE 개선 catalyst 동반 필요. (Source: FT, ft.com/content/c42551d9-1580-4e63-b52a-000b132a185d) |
| **지주사/재벌 가치함정** | NAV 할인은 배당·자사주소각·소액주주보호·자본배분 변화 없으면 지속 | 지주사 할인 = **catalyst-dependent**, 싸다고 사면 함정 |
| **외국인 매도** | 광범위 외국인 outflow가 반도체·수출주 quality discount 유발. 단 FX/금리 스트레스 지속 시 하락 연장 | discount의 원천이지만 **칼날 가속 요인**이기도(§3 회피신호) |
| **반도체 집중** | 메모리 사이클 — 사이클 고점 ROE/FCF가 quality를 **과대표시** | margin을 사이클 통해 normalize. peak-earnings 함정(§8) |
| **KOSDAQ** | 더 엄격: 유상증자·CB/BW 희석·음(-)FCF·테마뉴스 스파이크·VI 빈도·유동성 갭 | KOSDAQ quality 필터 강화 |
| **대주주 양도세 12월 매도** | 연말 공급 효과 실재. **단 임계/세법 매년 변동** | seasonal **context**(cohort 축), **자동 매수신호 아님**. 세법 매년 검증. (Source: X @twyoungjin 대주주 양도세 회피물량 — 실전 인지) |
| **서킷브레이커** | KOSPI 지수 **−8%(20분 정지)·−15%·−20%(당일 종료)** 3단계 | 패닉일 종가는 **연속거래 정상화 후 확인** 필요. (Source: WebSearch tradingkey/koreatimes; KRX) |
| **VI(변동성완화장치)** | static VI = 직전 호가 대비 `±10%` 괴리 / dynamic VI = 직전 체결 대비 `±2~6%` → **2분 단일가 콜옥션** | 패닉 단일가 = 매수 금지(hard). (Source: WebSearch mdpi.com/1911-8074/15/3/105; Kwon-Eom-La-Park VI 논문) |
| **±30% 일일 가격제한** | 2015년 ±15%→±30% 확대. 하한가 락 = 다음 세션까지 탈출 불가 | drawdown 밴드·stop 거리 산정에 반영. (Source: WebSearch) |
| **DART(OpenDART)** | 정기보고서·재무제표·주요계정·비율·XBRL. fundamentals 양호 | **단 공시 timing/정정/매핑 명시처리**(look-ahead). V3 `dart_disclosure.py` 보유. (Source: codex synthesis) |

---

## 6. 분할/DCA/사이징 수학 — 마틴게일 없이 하락에 담기

핵심 원칙: **risk 단위로 산다, "떨어져서" 더 사지 않는다.**

```text
q1 * (E1 - S) + q2 * (E2 - S) <= R_total
```
- `E1/E2` = 1·2차 진입가, `S` = 무효화 스톱(주봉 지지하단 − 1~1.5 주봉 ATR),
  `R_total` = 종목당 최대손실(예: 계좌의 0.5~1.0%).
- 예: 계좌 1억, `R_total=100만`, E1=10만, E2=9.4만, stop=9만, risk 40/60 분할 → q1=40, q2=150, 총 스톱손실=100만.
  **단 투입자본 1,810만 → 종목당 자본 cap도 동시 적용**(risk cap만으로는 집중 위험).
- cap 시작점: 종목당 risk `≤1R`, **하락장 총 open risk `≤3~5R`**, 종목당 자본 `5~8%`(우량·고유동만 `≤10%`).
- **1차** = 가격이 major 주봉지지 진입 + reclaim/hold 확인 후만.
- **2차** = 사전정의된 더 깊은 지지 + 펀더 불변, **또는** higher-low/reclaim 확인. **가설 무효 후 추매 절대 금지.**
- **anti-martingale 구조보장**: 가격 strict 내림차순 ∧ 수량 non-increasing(불타기 아닌 계획적 평단 관리). → V3 `tranche_plan.py`가 **이미 이 불변식을 __post_init__에서 강제**(아래 §7).
- value-averaging은 risk/capital cap 동반 시만 허용 — 아니면 강제 마틴게일이 됨.

(Source: codex GPT-5.5 xhigh synthesis; X @nandeyare 손절원칙, @moneynena 추세확인후추매)

---

## 7. V3 기존 자산 재사용 / 갭 (grep 실측)

### 7.1 재사용 가능 (이미 존재 — 신규 구현 불필요)

| 자산 | 위치 (grep 확인) | 이 전략에서의 역할 |
|---|---|---|
| `piotroski.py` | `v3_discord/scanner/piotroski.py` | ① QUALITY core. `FundamentalsSnapshot`에 debt_ratio·current_ratio·total_assets·sales·operating_profit·gross_margin_rate 존재 |
| `sue_pead.py` | `v3_discord/scanner/sue_pead.py` | ① 실적 견조(SUE surprise) |
| `dart_disclosure.py` | `v3_discord/scanner/dart_disclosure.py` | ① 펀더 적신호(증자·정정) = 칼날 회피 입력 |
| `oversold.py` | `specialists/oversold.py` | ② 깊은 dip mean-reversion (이미 secular uptrend 필터 보유) |
| `pullback.py` | `specialists/pullback.py` | ② 얕은(5-10%) 52w 풀백 |
| `tail_reversion.py` | `specialists/tail_reversion.py` | ② 꼬리위험 반전 |
| `reversal_confirmation.py` | `specialists/reversal_confirmation.py` | ④ 반등봉 + 항복거래량 (`compute_reversal_signal`) |
| `volume_dryup.py` | `specialists/volume_dryup.py` | ④ 매도소진(dry-up `vrat<0.7`) |
| `weekly_bars.py` (`compute_mtf_confluence`) | `v3_discord/scanner/weekly_bars.py` | ④ 주봉 추세 confluence (소비처=`adapters/reversion.py`, 실배선됨) |
| `level_confluence.py` (`compute_level_confluence`) | `v3_discord/scanner/level_confluence.py` | ③ 지지/저항 confluence zone (소비처=`candidate_ranker.py`) |
| `trend_state.py` | `specialists/trend_state.py` | secular 추세 3-state (가치함정 vs 추세 우량 구분축) |
| `overhead_supply.py` | `specialists/overhead_supply.py` | ③ **매물대(천장)** — support측 대칭 미구현(갭 ↓) |
| `tranche_plan.py` | `v3_trader/entry/tranche_plan.py` | ⑤ **anti-martingale 분할(가격↓·수량 non-increasing·plan_stop 단일·1R cap)을 이미 강제** |
| `anchored_vwap.py` | `v3_discord/scanner/anchored_vwap.py` | ③ 주요저점 anchored VWAP = 장기지지 confluence |

### 7.2 진짜 갭 (신규 제안 — family={} 분리생산, measure-first)

1. **재무 생존지표 확장** (`piotroski.py` 인접 신규): **Altman Z(제조)·이자보상배율(영업이익/이자)·FCF 안정성·
   net debt/EBITDA**. grep 결과 `altman|z_score|ohlson|beneish|interest_coverage|gross_profit` = **전부 부재**.
   `FundamentalsSnapshot`에 이미 sales·total_assets·debt_ratio·current_ratio가 있어 Altman-style·coverage proxy 산출 가능.
   → 신규 `financial_strength.py`(StrengthSnapshot + 좀비/distress 태그). **F-score처럼 값으로 노출, gate 금지.**
2. **"discounted-quality" 축** (drawdown 밴드 15-60% 중간대): pullback(얕음 5-10%)과 oversold(깊음) 사이가 비어있음.
   → 신규 `discount_drawdown.py`(52w 고점대비 drawdown 버킷 + 자기 밸류 percentile, cohort 태그). quality와의 교집합은
   adapter/ranking에서.
3. **장기지지 score (TF 가중)**: 현 `level_confluence`는 일봉 pivot 기반, **TF 가중·touch수·매물대 결합 없음**.
   → `compute_level_confluence`에 주봉 bars + `overhead_supply` support측을 합성하는 **major_support_score**(§4.1 가중표).
4. **매물대 support측 대칭**: `overhead_supply.py`는 천장(저항)만 산출 → **현재가 아래 high-volume support node** 산출 추가.
5. **하락속도(velocity) gating**: @dongdongtaem 급락중 추매금지 → 4h/일봉 하락 가속도 측정(reversal_confirmation 보강).
6. **archetype 통합 어댑터**: 위 ①~⑤를 묶어 `BEAR_QUALITY_ACCUMULATE` cohort 태그 1개로 — 교집합이 성립할 때만 점등.

---

## 8. 리스크 / 실패모드 + 완화

| 실패모드 | 완화 |
|---|---|
| **가치함정(value trap)** | 거버넌스/자본배분 구조불량으로 싼 것. → 주주환원/catalyst 동반 요구, P/B 단독 금지 |
| **경기민감 peak-earnings** | 반도체/화학/철강 사이클 고점 이익이 "quality"로 위장. → margin 사이클 normalize, gross profitability 사이클조정 |
| **회계함정** | high accrual / Beneish 경고인데 oversold로 보임. → accruals·Beneish를 quality 게이트에 포함 |
| **유동성함정** | KOSDAQ 지지가 VI/갭으로 붕괴. → KOSDAQ 엄격필터·spread·VI 빈도 |
| **과도한 hard-gate** | 게이트 많으면 recall 사망(kospi_trend_ok 재발). → quality는 대부분 **soft ranked** |
| **look-ahead** | DART 재무제표는 기간 후 공개. → 전부 timestamp(as-of), V3 윈도우 validity 패턴 |
| **support 착시** | 4h를 장기지지로 오인. → 주봉/200주/매물대 지배 강제(§4.2) |
| **마틴게일 잠식** | risk/reward 개선 없이 "떨어져서" 추매. → tranche_plan 불변식 + 가설무효 시 손절 |
| **섹터 쏠림** | 하락장 "우량주 리스트"가 전부 반도체/은행. → sector cap |
| **"우량주" 시점성** | 과거 우량(1990 한전·은행)이 소멸(@KyleKim84). → 분기 재산출·family={} 측정, 영구가중 금지 |
| **정책/제도 변경** | Value-up·세법·공매도·VI 룰 변경. → 라이브 배포 전 현행 룰 검증 |

---

## 9. 수치 후보 (calibration 시작점 — 측정 전 gate 금지)

> 전부 **시작점**. forward verdict(DSR/PBO/≥2 disjoint cohort) 통과 후 가중. 측정 전 ON/OFF·파라미터 변경 금지(원칙 G).

- **universe**: KOSPI200 / KOSDAQ150 quality subset, 일평균 거래대금 `>50~100억`(자동화 유동성).
- **quality**: F-score `≥6`(strong `≥7`); Altman safe zone(제조); Ohlson `<0.2`; Beneish `<-2.22`;
  이자보상배율 `>3`; net debt/EBITDA `<2.5`; FCF 양 `3/5년`; gross profitability sector 상위 50%(선호 30%).
- **discount**: 52w 고점대비 drawdown `20~40%`(KOSDAQ `25~50%`); 자기 5y 밸류 percentile `<30%`;
  P/B<1은 ROE/FCF/주주환원 confirm 동반 시만.
- **support**: support score `≥70/100`; zone이 현재가 `0~5%`(대형주)·`0~8%`(변동성); 터치 `≥3`; age `≥6개월`.
- **confirmation**: 4h reclaim + 일봉 hold; retest 거래량 < 20d avg; 반등 거래량 > 20d avg; DART/펀더 신규 적신호 없음.
- **risk**: 1차 = 계획 risk의 30~50%, 2차 = 50~70%; 총 계획손실 `≤1R`; 하락장 총 open risk `≤3~5R`.
- **KR 미시구조(hard, 검증됨)**: 서킷브레이커 −8/−15/−20%; static VI ±10% / dynamic VI ±2~6%; ±30% 일일제한 → 패닉 단일가 매수 금지.

---

## 출처 한계 (정직 표기, 원칙 A)

- **YouTube**: 이 환경의 `yt-dlp`가 모든 영상에서 `Requested format is not available` 오류로 **제목/자막 추출 실패**
  (검색은 ID 5건 반환: K29YtaJf03U·e1KT8oCi8vw·OqIJbQAABX0·S4hvCQbLfVg·dLy8o1iLucA, 단 메타데이터 미확인). → 본 리서치는
  YouTube 강의 인용 없음. 추후 환경 정상화 시 보강 권장.
- **ollama_web_search**: OLLAMA_API_KEY 미설정으로 실행 불가 → WebSearch + codex로 대체.
- **codex(GPT-5.5 xhigh)**: §1·2·4·6·8의 다수 synthesis는 codex 종합(threadId 019ee556) — **인용 논문/저자명은
  맞으나 정확한 임계 수치·논문 식별은 1차출처 미대조분 多** → 전부 "시작점/synthesis"로 표기, 측정 전 gate 금지.
- **X(twitter)**: 실전 인용은 핸들·하트수 명기. 익명 트레이더 = 권위 아닌 **현장 관행** 신호.
- 학술 1차 확인분: Stockopedia/QuantifiedStrategies(Piotroski 하락장), Asness/Frazzini/Pedersen QMJ(SSRN 2312432),
  FT(Korea discount/Value-up), WebSearch(서킷브레이커·VI 수치).
