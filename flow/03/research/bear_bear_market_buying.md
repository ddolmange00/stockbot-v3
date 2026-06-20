# 하락장·약세장 매수 전략 리서치 — 역추세·지지선 매수·낙폭과대 반등·falling-knife 회피

> 작성: 2026-06-20 · 트랙: flow/03 market_context (bear-market buying)
> 목적: 대표님 방향 — "하락장 = 매수 차단이 아니라, 장기 지지선에서 우량주를 분할 매수하는 기회"를
> 정량화·구현. 짧은 TF 이평선/지지선 대신 **긴 4h·1h TF 지지구간**에서 1·2차 분할매수. 스캔 = 차트만이
> 아니라 **좋은 종목을 주울 기회**.
> 규율(원칙 A): 모든 비자명 주장에 출처(URL/저자/연도/핸들/영상ID) 인용. 미확인은 "미확인/synthesis" 표기.
> 측정-우선(원칙 G): 아래 모든 신호는 family={} (랭킹 가중 0)로 도입 → forward verdict로 edge 측정 후에만 가중.
> 조사 도구: Codex(GPT-5.5 xhigh 심층) · X(실전 트레이더) · YouTube(강의 제목/채널) · WebSearch(학술·시장구조).

---

## 0. 핵심 결론 (V3 적용 형태) — measure-first, regime-conditioned

대표님 thesis는 **타당하되, 두 개의 다른 국면으로 쪼개야 한다**(Codex GPT-5.5 종합, thread 019ee556):

```text
A. PULLBACK_MEAN_REVERSION  — 종목·지수 모두 장기추세(200DMA) 위 → "상승추세 속 눌림목"
   = 문서화된 edge 존재(Connors RSI2, De Bondt-Thaler, Faber 추세필터). 표준 가중.
B. BEAR_SUPPORT_ACCUMULATION — 종목·지수가 200DMA 아래 → "하락추세 속 칼날"
   = edge 미확정·음(-)일 수 있음 → 더 엄격한 [우량 ∧ 지지 confluence ∧ 반전확정 ∧ 소액 ∧ 빠른 무효화].
     forward 측정으로 양(+) edge 증명되기 전까지 **낮은 가중·작은 사이즈**.
```

**왜 분리가 핵심인가**: mean reversion은 무조건이 아니다. 추세장/폭락장에서는 심하게 실패한다(아래 §1.1).
"oversold면 다 산다"가 아니라 "**강제·유동성 매도로 통계적으로 늘어난(stretched) 약세를, 구조적으로
부서지지 않은 종목에서, 추세필터·확인트리거를 걸고 산다**"가 edge의 정체다.

**적용 원칙**(과거 kospi_trend_ok 영구제거 교훈 정합, memory [[project-shadow-default-trading-20260615]]):
- 기본 = `hard=false`, `cohort=true`, `soft_score_delta`만. hard block은 거래소가 객관적으로 거래불가/패닉을
  선언한 경우만(VI·서킷·data fail). "하락장이니 매수금지" 같은 전역 hard-gate는 **재도입 금지**.
- 지지선은 **선(line)이 아니라 구간(zone)**. 폭 = `max(1.0×ATR14, 1.5~3.0%)`. weekly+240m+60m zone이 겹치면 강화.
- 진입은 지지 **터치가 아니라 확인(confirmation)** 후. 첫 터치 매수 = 칼날 구간.

---

## 1. 역추세·평균회귀 매수의 edge — 작동 원리와 **언제 실패하는가**

### 1.1 평균회귀(mean reversion) — 문서화된 edge와 regime 의존성

| 근거 | 주장/결과 | 출처 |
|---|---|---|
| 장기 과잉반응 반전 | 극단적 언더퍼폼 후 장기지평 reversal(loser 포트폴리오가 winner 초과) | De Bondt & Thaler 1985 "Does the Stock Market Overreact?" (Journal of Finance) |
| 단기 reversal anomaly | 1주~1개월 단기 수익률 역상관(지난주 패자 반등) | Jegadeesh 1990; Lehmann 1990 |
| 실무 RSI(2) | 매우 짧은 RSI 극단 + 200DMA regime 필터 조합 | Connors & Alvarez, *Short Term Trading Strategies That Work* (2008/2009) |
| **실패 경고** | SOTA 평균회귀 기법도 현실적 마찰비용(거래비용·슬리피지) 포함 시 실패할 수 있음 | Moon, Kim & Moon 2019 (Codex 인용, 정확 cite는 미확인 — synthesis로 취급) |
| 추세필터 효과 | 단순 장기 추세필터(10개월/200DMA)가 위험조정성과 개선·MDD 감소 | Faber 2007 GTAA, SSRN id=962461 ([papers.ssrn.com](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461)) |

**핵심 교훈**: regime 충돌이 중심이다. 따라서 bot은 같은 oversold 신호라도 **200DMA 위/아래로 A/B 분류**하고,
B는 forward 증거가 양(+)으로 나오기 전까지 낮은 가중. (출처: Codex GPT-5.5 종합 + Faber)

### 1.2 낙폭과대(oversold) 필터 — 진입이 아니라 **셋업 태그**

oversold는 그 자체가 매수신호가 아니라 "후보 자격" 태그여야 한다(아래는 모두 calibration 시작점):
- RSI2 ≤ 5(공격) / ≤ 10(관찰), RSI14 ≤ 30~35
- Bollinger %B ≤ 0.05 (하단밴드 태그 후 밴드 안으로 close 회복 = reclaim)
- close가 20DMA 대비 2×ATR 이하
- 5일 수익률이 자기 1년 분포의 하위 decile (self-normalizing, 절대 임계 없음 — 과적합 회피)

> 한국 실전(YouTube): **엔벨로프(envelope) 기반 낙폭과대 매매**가 한국 단타에서 표준 어휘.
> "주식단테 - 엔벨로프를 이용한 낙폭과대 매매법(분봉 일봉 주봉)" (채널 주식단테_20년차트고수, 영상ID
> `fTcobthZaBw`) / 반례 강의 "차트 이런 낙폭과대에 들어가면 무조건 망합니다"(영상ID `IdnE7s7qLgQ`).
> ⚠️ 두 영상 모두 **한국어 원본 자막 없음**(기계번역 auto-caption만 존재) → 본문 내용은 미확인,
> 제목·채널·ID만 출처로 인용(원칙 A). 엔벨로프 = MA±N% 밴드 = V3의 oversold "close vs MA200 거리"와 동축.

### 1.3 "Quality at a discount" — 우량 필터가 value-trap/칼날 위험을 줄인다 (★대표님 thesis 핵심)

| 근거 | 결과 | 출처 |
|---|---|---|
| Piotroski F-score | 저PBR 유니버스 내 고F(8-9) long / 저F(0-1) short = 연 23%(1976-1996); long-only 고F가 평균 value주 대비 연 ~7.5% 초과 | Piotroski 2000, SSRN id=249455 ([papers.ssrn.com](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=249455)) |
| F-score = 2단계 필터 | 싸 보이는(저PBR/저PSR/저EV/EBITDA) 유니버스에 적용해 **cheap-and-improving vs cheap-and-rotting** 분리 = value trap 회피 | [quant-investing.com](https://www.quant-investing.com/blog/piotroski-f-score-complete-guide), [multibaggershares.com](https://multibaggershares.com/the-piotroski-f-score-a-9-point-checklist-that-separates-multibaggers-from-value-traps/) |
| Quality Minus Junk | quality(안전·수익성·성장·지배구조)가 글로벌 위험조정 초과수익 | Asness, Frazzini & Pedersen 2014/2019 QMJ, SSRN id=2312432 ([papers.ssrn.com](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2312432)) |

**결론**: 싼 약세를 사되 **수익성·레버리지·현금흐름·지배구조 필터가 통과될 때만**. 이것이 "떨어지는 칼날을
줍는 것"과 "우량을 디스카운트에 줍는 것"을 가르는 정량 경계다. → **quality + value + reversal 스택**.

---

## 2. FALLING KNIFE 회피 — 가장 중요한 안전 질문

지지 터치는 매수가 아니다. 규율 있는 트레이더/퀀트가 칼날을 피하는 법(Codex 종합 + X 실전):

### 2.1 확인 트리거(confirmation) — 터치 후 "되돌림 증거"를 요구
- 지지 하향이탈(intraday/1h breakdown) 후 **지지 위로 종가 회복**(reclaim)
- failed-breakdown / spring(Wyckoff 2차 테스트·스프링), 2B reversal
- 하위 TF(60m) 첫 higher-high (하락 LL 이후 첫 HH)
- RSI bullish divergence (가격 LL, RSI HL)
- **거래량 dry-up 후 expansion**: retest 때 거래량 말랐다가 reclaim 때 팽창 (V3 `volume_dryup.py` + 항복거래량 = 이미 보유)
- 일봉 reversal candle: 종가가 봉 range 상위 40%

> X 실전(@Xgngu12, id `2068173222202523877`): "차트만 보고 진입 안 함. **펀더멘탈(1순위)** 대비 주가 위치
> 파악 → 싸 보이면 진입, 더 떨어질 수 있으니 **분할 진입**, 오르면 냅두고 더 떨구면 분할 매수, 큰 악재 발생 시
> [대응]." = quality-first + scale-into-support의 retail 버전.
> X 실전(@yu_99gi, id `2064320077009416395`): 고수 5규칙 중 "**바닥 거래량 폭증 → 돈 들어온 자리, 관심**"
> (= 항복거래량/capitulation) · "**지지선 이탈 → [매도]**" (= 무효화).

### 2.2 추세필터/regime 게이트 — A vs B 구분
- KOSPI ∧ 종목 모두 200DMA 위 → A(첫-터치 pullback) 허용.
- 둘 중 하나라도 200DMA 아래 → B. **첫 터치 매수 금지**. 다음 중 ≥2개 동시 충족 요구:
  ① breadth washout(시장 폭 항복) ② 변동성 spike-then-contraction(VKOSPI 급등 후 수축)
  ③ 외국인/기관 순매수 turn ④ 지지 confluence ≥ 2 TF ⑤ 확인된 reclaim.

### 2.3 손절·무효화·시간정지
- 손절 = **구조적 지지(또는 swing low) 아래**, 임의 % 아님: `support_low − max(0.75~1.25×ATR14, VI/tick 노이즈 버퍼)`.
- 무효화 = 지지구간 아래 **일봉 종가** 이탈 / 2차 reclaim 실패 / 악재 / 하한가 터치 / 시간정지 내 무반등.
- 시간정지(time stop) 시작점 = 5~10 세션 또는 20~30 시간봉.

> X 실전(@nandeyare, id `2068126121229754664`, "똑똑하게 손절 하는법"): "추세선 보고 그 자리에서 들어간
> 경우는 **바로 이탈 시 손절**" = 진입근거(지지/추세선)가 깨지면 즉시 무효화 = V3 invalidation 계약과 동축.

### 2.4 상대강도(RS) 필터 — "약한 섹터의 가장 강한 종목"
약세장에서는 차트가 가장 나쁜 종목이 아니라 **가장 강한 종목**을 산다.
- 20D/60D 상대강도 percentile ≥ 60 (일반), bear 모드 ≥ 70.
- 레버리지·관리종목·감사의견·자본잠식·반복 유상증자·투자경고 종목 = hard 제외.

---

## 3. 한국 시장(KOSPI/KOSDAQ) 특성 — 칼날 동역학이 다르다

| 항목 | 내용 | 출처 |
|---|---|---|
| 일일 가격제한 ±30% | 2015.6 ±15%→±30% 확대. 칼날 시 **손절이 하한가 근처서 미체결**·gap이 무효화를 건너뜀 = 실현 칼날위험↑ | KRX guide ([global.krx.co.kr PDF](https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf)); 확대 후 intraday 변동성↑(Codex 인용 Kim&Jun, 정확cite 미확인) |
| 동적 VI | 연속매매 기준 발동 임계 = KOSPI200 종목 **3%**, 그 외 KOSPI·KOSDAQ **6%**(종가단일가 2%/4%) | [MDPI JRFM 15(3):105](https://www.mdpi.com/1911-8074/15/3/105) |
| 정적 VI | 직전 단일가 대비 **±10%** 초과 시 발동(전 KOSPI·KOSDAQ) | [MDPI JRFM 15(3):105](https://www.mdpi.com/1911-8074/15/3/105) |
| VI/서킷/사이드카 | **안전신호 아님 = 시장구조 이벤트**. 하향 VI가 지지 근처서 터지면 → **cooldown + 재호가**, 자동매수 금지. post-VI reclaim + 호가 안정 요구 | Codex 종합 |
| T+2 결제·09:00-15:30 정규장 | 표준 KRX 세션. 종가 단일가(15:20-15:30) 포함 | KRX guide |
| 외국인/기관 순매수 | **soft 확인**이지 단독 트리거 아님. 외국인 2조+ 순매수 → KOSPI +3% 사례 존재. 기관 매수강도(시총정규화)는 예측력 일부, 개인 flow는 평탄/노이즈 | [MDPI/KRX 검색](https://www.mdpi.com/1911-8074/15/3/105); Codex 인용 Korean preprint(정확cite 미확인) |
| KOSDAQ/소형주 꼬리위험 | 한국 수익률 꼬리가 최근 더 두껍고 **소형주가 대형주보다 훨씬 두꺼움** → KOSDAQ bear 모드 tranche는 더 작게·유동성 floor 엄격·하한가 이력 = hard risk flag | Codex 인용 Eom·Kaizoji·Scalas(정확cite 미확인 — synthesis) |
| NXT(넥스트레이드) | 프리 08:00-08:50 / 메인 09:00:30-15:20 / 애프터 15:40-20:00. 연장세션 reclaim 관측엔 유용하나 **얇은 유동성은 1차 손절 기준 삼지 말 것** | [nextrade.co.kr](https://www.nextrade.co.kr/) (memory STATUS NXT read-only 결정 정합) |

> X 실전(@diegoneh, id `2068214505172279550`): "하닉 삼성 지금 매수하면 물릴 위험 높다. 단기는 **7월 하순
> 지지선 확인하고** 들어가는 게 손실 줄이는 방법... 장기 AI 실적 좋지만 [수급] 매도압박 겹쳐 단기 조정." =
> 대형주조차 "지지선 확인 후 진입" + 수급(외국인/연금) 고려 = §3 외국인 flow·§2.1 confirmation 정합.
> X 실전(@Jusick_daiso, id `2025075963974025670`): "**한번에 다 사지 말고**, 생각한 금액을 [분할]" = 분할매수
> 기본 규율(소매 컨센서스).

**한국 특수 위험 어휘(synthesis)**: "삼중 바닥(triple bottom)" 심리 = retail이 바닥 3회 테스트를 매수근거로
삼음 → V3 `triple_bottom.py` 이미 보유(측정축). "물타기(averaging down)" = 손실 중 물타기는 V3
architecture.md §포지션관리 4번에서 **구조적 금지**(anti-martingale만 허용) — 대표님 분할매수는 "손실 회피
물타기"가 아니라 "사전계획된 1R 예산 내 tranche"여야 함(§4).

---

## 4. 분할 진입(scale-in) — 올바른 법 vs 칼날에 물타기

분할이 이 전략의 **가장 큰 위험**이다. anti-martingale(증거가 개선될 때 추가) ≠ 손실회복 물타기.

**올바른 설계**(Codex + Van Tharp R-multiple + Kelly):
- 첫 체결 **전에 총 리스크 확정**(1R). stop은 구조적 지지 아래 **고정**(절대 안 내림 = architecture.md §포지션관리 2번).
- 모든 tranche 합쳐 완전실패 = ≤ 1R. tranche 1만 사이징 후 "더 사기"가 **아님** — 예산을 ladder 전체에 사전 배분.
- 사이징은 fractional Kelly(추정 edge가 noisy하므로 full Kelly 금지). Van Tharp R-multiple이 구현 언어.
- **틀린 버전**: stop을 넓힘 / 무효화 후 추가 / 손실이 아프다고 노출 확대.

> **★V3 자산 정합**: `v3_trader/entry/tranche_plan.py`가 이미 이 계약을 **구조 보장**한다 —
> 가격 strict 내림차순 ∧ 수량 non-increasing(q1≥q2≥q3) ∧ 단일 plan_stop ∧ Σ per-tranche risk ≤ 1R budget,
> `__post_init__`이 위반 거부. PLAN_INVALIDATED = 가격이 plan_stop 관통 시 잔여 tranche 전부 reap.
> → **대표님 "1·2차 분할매수"는 신규 구현이 아니라 tranche_plan.py 배선 문제**(order-path, attended 게이트).

> X 주의(@mad_dogdebt, id `2055279390812938538`, `2055443495096394165`): '무한매수법(라오어)' 화제 +
> "신용 쓰고 몰빵 → 하락장 한 번에 계좌보다 사람이 먼저 무너짐" = **무한 물타기/레버리지의 파국** 실전 경고.
> V3는 1R 고정·무레버리지·물타기 구조금지로 이미 차단(architecture.md). 무한매수법은 **반면교사**.

---

## 5. 정량화·파라미터 후보 (calibration 시작점 — 튜닝값 아님, 측정 후 재보정 §G)

| 컴포넌트 | 시작점 | 근거 |
|---|---|---|
| 아키타입 | `PULLBACK_MEAN_REVERSION`(A) / `BEAR_SUPPORT_ACCUMULATION`(B) / `QUALITY_VALUE_REVERSAL` | Codex §0 분리 |
| RSI | RSI2 ≤ 5(공격)·≤ 10(관찰); RSI14 ≤ 30~35 | Connors-Alvarez; V3 oversold.py 기존값 정합 |
| Bollinger | %B ≤ 0.05, 또는 하단밴드 태그 후 밴드 안 회복 | Codex |
| 지지 근접 | HTF 지지의 `min(2.0%, 1.0×ATR14)` 이내 | Codex; V3 oversold support_proximity_pct=0.08(일봉)보다 타이트(HTF) |
| 지지 confluence | weekly/daily/240m/60m/VAP/구저항→지지 중 ≥2 겹침 | Codex; volume profile POC/VA ([gocharting](https://gocharting.com/docs/orderflow/volume-profile-charts)) |
| 항복거래량 | ≥ 2.0× 20D avg(유동성 floor 위) | V3 reversal_confirmation.py capitulation_vrat_min=2.0 정합 |
| dry-up→reclaim | retest vol ≤ 0.6~0.8×20D, reclaim vol ≥ 1.2~1.5×20D | Codex; V3 volume_dryup.py 보유 |
| 확인(confirmation) | 60m higher-high / zone reclaim 종가 / failed-breakdown·spring / RSI divergence | Codex §2.1; V3 reversal_confirmation.py |
| 손절 | zone 아래 `0.75~1.25×ATR14`; 일봉 종가 이탈 = 무효화 | Codex; V3 chandelier.py(ATR stop) 보유 |
| 시간정지 | 5~10 세션 또는 20~30 시간봉 | Codex |
| tranche 배분 | 첫 확인진입 40% / retest 30% / reclaim·강세 30%; 총손실 ≤ 1R | Codex; V3 tranche_plan.py |
| bear 모드 사이즈 | 0.25R~0.5R (forward edge 양 증명 전까지) | Codex §0 B-국면 |
| 상대강도 | percentile ≥ 60(일반)·≥ 70(bear) | Codex §2.4; V3 factor_momentum residual leader_pct=80 활용 |
| 우량 | Piotroski F ≥ 7, CFO>0, 저레버리지, 무 유상증자, 수익성 상위 절반 | Piotroski 2000; V3 piotroski.py 보유 |
| 한국 hard risk | 관리/투자경고·정지·최근 하한가·유동성/스프레드 fail | KRX; Codex §3 |

---

## 6. 리스크·실패 모드와 완화

| 실패 모드 | 완화 |
|---|---|
| value trap / 영속적 사업쇠퇴 | quality(Piotroski/DART/QMJ) 2단계 필터 — 싼 것 ≠ 안전 |
| 유동성 death-spiral / 상폐로 물타기 | DART 차단공시(상폐/횡령) hard 제외; KOSDAQ 소형주 tranche 축소·유동성 floor |
| 하한가서 손절 미체결 | ±30% 인지; VI/하한가 = hard risk flag; gap 무효화 시 시장가 청산 fallback |
| 지지 레벨 과적합 | 지지를 **zone(폭)** + multi-TF confluence로 — 단일 라인 한 점 fit 금지 |
| regime 오분류 | A/B 분류를 soft feature로, hard gate 아님; ≥2 confirm 요구(B) |
| 평균회귀가 추세장서 실패 | 200DMA regime 분리; B는 낮은 가중·forward 측정 후 승격 |
| 분할이 물타기로 변질 | tranche_plan 1R 고정·stop 불변·무효화 시 reap(구조 보장) |
| **measure-first 누수** | 전부 family={} cohort로 도입 → reject_tracker/verdict forward edge(regime별 MFE/MAE) 측정 후 가중. KOSPI/KOSDAQ 분리 측정 |

> Codex 권고: 이 전략은 **high-recall specialist 태그 + family-score 가중 0**으로 먼저 구현하고,
> reject_tracker/verdict 데이터가 **regime별 양(+) forward edge**를 보인 뒤에만 승격하라.

---

## 7. V3 기존 자산 재사용 / 갭 (grep 실측)

### 7.1 이미 존재 — 재사용 (신규 구현 불필요)

| 자산 | 위치 | 역할 |
|---|---|---|
| oversold 반전 검출 | `specialists/oversold.py` | RSI2/RSI14 + MA200 위 + **prior-support 근접(칼날 차단: 신저가 자유낙하를 support로 안 셈)** + 항복거래량 |
| 52주고 pullback | `specialists/pullback.py` | A-국면(추세 속 눌림). MA50/200 Stage2 + RSI 50~60 |
| 꼬리 반전 | `specialists/tail_reversion.py` | tail-risk reversion |
| 반전 확인 | `specialists/reversal_confirmation.py` | 반등봉 + 항복거래량(capitulation_vrat). §2.1 confirmation |
| reversal 후속확정 | `specialists/reversal_confirmation.py` (TAG_REVERSAL_CONFIRMED) | falling-knife 미확정/확정 분리 |
| 거래량 dry-up | `specialists/volume_dryup.py` | §2.1 retest dry-up |
| 지지 confluence zone | `level_confluence.py` (ConfluenceZone, nearest_support_zone) | 지지를 **구간**으로(단일 라인 아님). §1.1 |
| 매물대(imputed VAP) | `specialists/overhead_supply.py` | 거래량 질량 = 머리 위 저항. POC/VA 대용(volume 가중·turnover 부재) |
| 3-state 추세 | `specialists/trend_state.py` | UPTREND/DOWNTREND/SIDEWAYS = A/B regime 분류축(Stage2 확장) |
| MTF(주봉) 정합 | `weekly_bars.py` (aggregate_weekly, MtfResult ALIGNED) | daily∧weekly 추세 합의. HTF 확인 |
| **우량 반전 cohort** | `quality_reversal_cohort.py` | ★대표님 thesis 그 자체: VALUE_PULLBACK_COHORT(우량∧반전) / QUALITY_DIP_ONLY / REVERSAL_ONLY 3층 forward 측정 |
| 우량 펀더멘탈 | `piotroski.py`·`sue_pead.py`·`dart_disclosure.py` | F-score·SUE·차단공시. §1.3 quality 필터 |
| 상대강도(RS) | `factor_momentum.py` (residual momentum cross-sectional percentile) | §2.4 RS. leader_pct=80 |
| 분할 진입 ladder | `entry/tranche_plan.py` | ★대표님 "1·2차 분할": anti-martingale 구조보장·1R 고정·PLAN_INVALIDATED reap |
| ATR 구조적 손절 | `common/quant/chandelier.py` | §2.3 손절. look-ahead-safe |
| 분봉(1m) 데이터 | `common/market_data/kis_minute_records.py`, `intraday_signals.py` | KIS FHKST03010200, 240봉 LIVE-검증 |
| 3중바닥/패턴 | `specialists/triple_bottom.py`·`double_bottom.py`·`rounding_bottom.py`·`island_bottom.py` 등 | 바닥 패턴(측정축) |

### 7.2 진짜 갭 — 신규 제안 (대표님 4h/1h thesis가 직접 요구)

1. **★최우선: HTF(4h/1h) 바 집계기 부재** — V3엔 `aggregate_weekly`(주봉)만 있고 **시간봉 집계기 없음**(grep 확인:
   `aggregate_hourly`/`aggregate_4h`/`HourlyBar` = 0건). 1분봉(240봉, KIS 검증)은 있으나 **1h/4h로 resample하는
   순수 집계기가 없다**. 대표님 "긴 4h·1h TF 지지구간"은 이 집계기 없이는 불가.
   → 제안: `intraday_bars.py` 순수 집계기(`aggregate_hourly`/`aggregate_4h`, weekly_bars.py 동형 = ISO 그룹핑 대신
   KST 세션-경계 버킷팅·look-ahead-safe·완료봉만). ⚠️정규장 390분은 60m로 비정수 분할(09:00–15:30) → **세션
   경계 버킷 규칙 명시 필요**(예: 09:00-10:00, ..., 14:00-15:00, 15:00-15:30 부분봉 처리 = 설계 결정). intraday_signals.py가
   "정규 연속경쟁매매 세션봉만" 규율을 이미 가지므로 그 위에.

2. **HTF 지지 confluence 확장** — `level_confluence.py`는 일봉 기준. 위 1번 집계기 위에 **240m/60m swing-low
   clustering**을 추가해 daily zone과 겹치면 강화(§5 confluence ≥2 TF). 신규 입력만, 기존 zone 로직 재사용.

3. **regime-conditioned 진입/사이징 레이어(B-국면)** — A/B 분류는 trend_state + KOSPI 200DMA로 가능하나,
   **B-국면 전용 [≥2 confirm 요구 + 0.25~0.5R 사이즈 + ≥2 TF confluence 강제]** 진입 정책이 없다.
   → 제안: scanner-side는 `BEAR_SUPPORT_ACCUMULATION` 태그(family={}), order-path는 tranche_plan에 bear-mode
   사이즈 배수 입력(attended·Codex /codex-safety 게이트). **측정 전 hard-gate 금지**(원칙 G).

4. **외국인/기관 순매수 turn = soft 확인 신호** — V3에 broker_flow/frgnmem provider는 있으나(memory),
   "**bottoming turn**"(순매도→순매수 전환 z-score)을 §2.2 B-게이트의 confirm 카운트에 넣는 cohort 축이 없다.
   → 제안: flow turn cohort 태그(measure-first, 단독 트리거 금지 — Codex §3 "soft only").

5. **VI/하한가 hard risk flag → bear 진입 게이트** — VI/circuit/하한가 이력을 §3대로 **cooldown·hard 제외**로
   진입정책에 연결(현재는 측정 라벨 수준). order-path = Codex 게이트.

### 7.3 신규 구현하지 말 것 (이미 충분 / 과설계)
- 우량+반전 스택, 분할 ladder, ATR 손절, RS percentile, oversold/pullback/reversal 검출, 바닥패턴 = **전부 보유**.
  대표님 thesis의 80%는 **신규 코드가 아니라 (a) HTF 집계기 1개 + (b) regime-conditioned 배선** 문제다.

---

## 8. 출처 목록

- Codex GPT-5.5 xhigh 종합 (thread 019ee556-3e6b, 2026-06-20) — 전 섹션 1차 합성, 아래 학술 cite 다수 제공
- Faber 2007 GTAA — [SSRN id=962461](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461) (추세필터·MDD 감소)
- Piotroski 2000 — [SSRN id=249455](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=249455) (F-score 연23%·value trap 분리)
- Asness/Frazzini/Pedersen QMJ — [SSRN id=2312432](https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2312432)
- Piotroski 2단계 필터 해설 — [quant-investing.com](https://www.quant-investing.com/blog/piotroski-f-score-complete-guide), [multibaggershares.com](https://multibaggershares.com/the-piotroski-f-score-a-9-point-checklist-that-separates-multibaggers-from-value-traps/)
- De Bondt & Thaler 1985 / Jegadeesh 1990 / Lehmann 1990 — Codex 인용(고전, 표준 reference)
- Connors & Alvarez, *Short Term Trading Strategies That Work* — RSI2 + 200DMA 필터 (서적)
- KR VI 임계(동적 3%/6%·정적 ±10%) — [MDPI JRFM 15(3):105](https://www.mdpi.com/1911-8074/15/3/105)
- KRX 거래 가이드(±30%·T+2·세션) — [global.krx.co.kr PDF](https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf)
- Volume Profile(POC/Value Area/HVN) — [gocharting.com](https://gocharting.com/docs/orderflow/volume-profile-charts), [luxalgo.com](https://www.luxalgo.com/blog/volume-based-support-and-resistance-explained/)
- NXT 세션시간 — [nextrade.co.kr](https://www.nextrade.co.kr/)
- ⚠️미확인 cite(Codex 인용, 정확 출처 미검증 → synthesis 취급): Moon-Kim-Moon 2019(평균회귀 마찰비용 실패), Kim&Jun(±30% 확대 후 변동성↑), Eom·Kaizoji·Scalas(KR 소형주 꼬리위험), Korean flow preprint(기관 매수강도 예측력)
- X 실전(@Xgngu12 `2068173222202523877` 펀더+분할 / @yu_99gi `2064320077009416395` 바닥거래량·지지이탈매도 / @nandeyare `2068126121229754664` 추세선이탈 손절 / @diegoneh `2068214505172279550` 지지확인후 진입+수급 / @Jusick_daiso `2025075963974025670` 분할매수 / @mad_dogdebt `2055279390812938538`·`2055443495096394165` 무한매수법·레버리지 파국 반면교사)
- YouTube(제목·채널·ID만, ⚠️한국어 원본자막 없음=내용 미확인): 주식단테 엔벨로프 낙폭과대 `fTcobthZaBw` / "낙폭과대 망함" `IdnE7s7qLgQ` / 차트영웅 하락장 매매법 `vS4P5Lqcj8Q` / 주식공선생 "떨어지는칼날 잡지말자" `wF3PoNaNHv0`

---

## 9. 한 줄 결론

대표님 "하락장 = 지지선 우량주 분할매수 기회"는 **타당하나 무조건이 아니다**. (1) 200DMA 위/아래로 A/B 분리,
(2) 지지는 4h/1h·daily·VAP **multi-TF zone confluence**, (3) 진입은 터치가 아니라 **확인(reclaim/divergence/
dry-up→expansion) 후**, (4) 우량(Piotroski/DART) + RS로 칼날·value-trap 차단, (5) 분할은 **tranche_plan 1R 고정·
anti-martingale**(물타기 구조금지), (6) 전부 family={} cohort로 도입 → **regime별 forward edge 측정 후 가중**(원칙 G).
신규 구현 핵심 = **HTF(4h/1h) 바 집계기 1개** + regime-conditioned 배선. 나머지는 V3에 이미 다 있다.
