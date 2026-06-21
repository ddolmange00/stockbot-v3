# 멀티 타임프레임 장기 지지구간 식별 — 하락장 우량주 분할매수 조사

> 대상: STOCKBOT V3 — "하락장 = 장기 지지선에서 우량주를 분할 매수하는 기회"(대표님 방향) 구현.
> 작성 2026-06-20.
> 핵심 질문: 4시간/1시간/일봉/주봉 주요 지지선·지지영역을 **어떻게 정량화·구현**해 자동매매 수익률을 높이는가? falling knife(지지선 깨짐)는 어떻게 막는가? KOSPI/KOSDAQ 특성은?
> 규율(원칙 A/E/G): 모든 사실 주장에 출처(URL/핸들/영상ID/파일:라인) 인용. 미확인은 "미확인" 표기. 봇 로직 가중은 forward 측정 후(family={} 우선). 백테스트≠봇로직이면 ON/OFF 금지.
>
> **방향 정정(이 조사의 결론 선언)**: 이 신호는 **소프트 스캐너 축**이어야 한다 — 하드 매수 룰이 아니다. 하락장이 매집 국면일 수 있는 것은 **장기 지구간이 hold/reclaim될 때, 구간이 넓어질수록 사이즈를 줄일 때, 1h/4h를 일봉/주봉 지지 하위의 전술적 확인으로만 쓸 때**에 한한다(Codex GPT-5.5 xhigh 검수 수렴, §출처 [C]).

---

## 0. 요약 (대표님 1분 브리핑)

- **지지선은 선(line)이 아니라 구간(interval/zone)으로 정의해야 한다** — 학술 정설. Chung & Bellotti 2021은 S/R을 구간 `[a,b]`로 정의하고, **이전 바운스 횟수↑ → 미래 바운스 확률↑**, 효과는 **시간이 지나면 감쇠(decay)**, 그리고 discovered S/R 구간에서의 추세 반전이 **통계적으로 유의**함을 보였다(출처 [A]).
- **MTF 표준 프레임**(top-down): 주봉/일봉=구조적 추세·대형 지지대 / 4h·일봉=셋업(풀백·돌파) / 1h·15m=정밀 진입·손절·익절. swing 트레이더는 통상 일봉+4h+1h을 쓴다(출처 [D]).
- **★한국 세션의 치명적 제약**: 정규장 **09:00–15:30 KST = 6.5h = 390분**(연속경쟁매매 09:00–15:20 + 종가단일가 15:20–15:30, KRX 공식 [B]). → **1h봉/일 = 390/60 = 6 풀바 + 30분 잔여바**, **4h봉/일 = 390/240 = 1 풀바 + 150분 잔여바**. 미국식 "4h 캔들"은 한국 현금장에 구조적으로 어색하다. → **4h은 `session_half`(09:00–13:00 / 13:00–15:30) 세션-앵커 바로 재정의**하거나 일봉/주봉을 구조축으로, 1h을 전술 확인으로 쓰는 것이 정직하다(Codex 권고 [C], session 시각은 V3 `common/market_data/market_session.py`가 SSOT).
- **★V3 데이터 현실(구현 게이트)**: V3 intraday 공급자(`kis_intraday_provider.py`)는 **당일 1분봉만** 반환한다(`get_intraday_bars` = "Today's 1-minute bars", 09:00부터 현재까지 페이지백 — 파일:94-99). **수 주에 걸친 1h/4h 지지구간을 쌓으려면 멀티-데이 분봉 히스토리가 필요한데 현재 미배선 = 핵심 갭.** → 즉시 구현 가능 = **일봉·주봉 MTF 지지구간**(데이터 보유). 1h/4h 진입-타이밍 구간 = 데이터-게이트(분봉 히스토리 인프라 신규).
- **falling-knife 방어 = "hold/broken/reclaim" 3-상태 + N-바 종가 확인 + ATR 버퍼**. 인트라바 꼬리는 깨짐 아님(종가 확인). 손절=`zone_low − k·ATR`(k 기본 0.5), 사이즈는 zone 폭에 반비례(`size_mult = clamp(0.04/zone_width_pct, 0.25, 1.0)`).
- **KR 특성**: ±30% 일일 상하한이 imputed pivot/저점을 왜곡(상한가·하한가 print는 평범한 pivot로 취급 금지). 외국인은 매수가 대비 10~20% 손실 시 자동 손절(룰성 매도, X/검색 [E])·하락장일수록 외국인·기관 집중 핵심 우량주로 압축(검색 [E]). 호가단위(tick)가 zone bin 하한 — V3 `common/utils/kr_tick.py`가 이미 SSOT(2023-01-25 개편 격자).
- **V3 재사용**: `weekly_bars.py`(일→주봉 MTF), `level_confluence.py`(ATR-비례 지지 클러스터링·confluence_count), `pullback.py`/`tail_reversion.py`/`reversal_confirmation.py`(반전 확인), `kr_tick.py`/`daily_indicators.py`(ATR/RSI). **신규 갭 = ①명시적 zone 객체 + zone-touch/hold/broken/reclaim 상태기 ②TF-간 confluence 스코어(주↔일 overlap) ③멀티-데이 분봉 인프라(1h/4h) ④`support_zone_strength` ∈(0,1] 통합 스코어.**

---

## 1. 핵심 방법론 (작동 원리 + 정확한 산식)

### 1.1 지지선이 아니라 지지구간 (학술 근거)

- **출처 [A]** Chung, Ken & Bellotti, Anthony (2021). *"Evidence and Behaviour of Support and Resistance Levels in Financial Time Series."* arXiv:2101.07410 (https://arxiv.org/abs/2101.07410). **독립 검증함**(WebFetch): ⓐS/R을 일시적 가격 장벽으로 정의(구간 의미) ⓑ"진입 전 바운스 횟수가 많은 S/R일수록 다시 바운스할 확률이 높다" ⓒ"discovered S/R의 바운스 확률은 시간 경과로 감소(decay)" ⓓ"추세를 통계적으로 유의하게 반전시키는 S/R을 발견" ⓔS/R은 AR(1)로 설명되지 않는 시계열 feature.
- **함의**: V3는 단일 레벨이 아니라 `[zone_lo, zone_hi]` 구간 + **유효 바운스 횟수(N_eff)** + **age decay**를 모델링해야 한다. V3 `level_confluence.py`가 이미 ATR-비례 클러스터링으로 zone을 만들지만 **바운스 횟수·age decay·hold/broken 상태**는 미모델(갭).

### 1.2 ATR (변동성 스케일 — zone 톨러런스의 기준 단위)

```
TR_t   = max(H_t − L_t, |H_t − C_{t-1}|, |L_t − C_{t-1}|)
ATR_t  = (ATR_{t-1}·(n−1) + TR_t) / n,   n=14 (Wilder)
```
V3 보유: `common/indicators/daily_indicators.py:43 wilder_atr(bars, period=14)`. ATR은 변동성 측정이지 추세 지표가 아님(Wilder 정의, Codex 확인 [C]).

### 1.3 스윙-로우 pivot 검출 (TF별 lookback 차등)

확정 스윙-로우 pivot(타임프레임 T):
```
pivot_low_i = (L_i == min(L_{i−Lp_T : i+Rp_T}))                      # 좌 Lp, 우 Rp 봉의 최저
바운스 확인 = max(H_{i+1 : i+Rp_T+K_T}) − L_i  >=  A_T · ATR_T(i)     # 진짜 반등이 뒤따랐는가
```
**라이브 룰**: pivot은 `Rp_T` 봉이 지난 뒤에만 usable(아니면 look-ahead). V3 `_swings.py`(causal ATR zigzag, VCP에서 추출 — `specialists/_swings.py`)가 이 causal pivot 검출의 기반으로 재사용 가능.

**TF별 파라미터 후보**(Codex GPT-5.5 xhigh 제안 [C] — 전부 측정 후 재보정, §G):

| TF | 역할 | `Lp/Rp` 기본 | ZigZag 임계(excursion) | zone 반폭 `τ_T` |
|---|---|---|---|---|
| 주봉(Weekly) | 구조적 매집 | 8 / 3 주 | max(10%, 2.5·ATRw) | max(0.75·ATRw, 3.5%, 5틱) |
| 일봉(Daily) | 1차 스캔 | 15 / 4 일 | max(6%, 1.75·ATRd) | max(0.50·ATRd, 2.0%, 4틱) |
| 4h(session_half, KR 전술만) | 전술 | 20 / 5 봉 | max(4%, 1.25·ATR4h) | max(0.45·ATR4h, 1.5%, 3틱) |
| 1h | 진입 타이밍 | 35 / 7 봉 | max(2.5%, 1.0·ATR1h) | max(0.35·ATR1h, 1.0%, 3틱) |

> ZigZag은 단독 예측 시스템이 아니라 **노이즈 필터**로만 가치(통상 5% 이상 변동만 남김, Codex/일반 레퍼런스 [C]).

### 1.4 pivot → zone 클러스터링

각 pivot `j`로 구간 `I_j = [p_j − τ_T(p_j), p_j + τ_T(p_j)]`. 겹치면(또는 `|p_j − median(cluster)| <= max(τ_j, τ_cluster)`) 같은 클러스터.
```
center C = weighted_median(p_j, weight_j)
width  H = max(weighted_MAD(p_j)·1.4826, median(τ_j), 3·tick_size)
zone     = [C − H, C + H]
```
pivot 가중(바운스 횟수·거래량·age를 모두 반영):
```
weight_j = exp(−age_j / half_life_T)
         · min(1.5, sqrt(volume_j / median_volume_20_T))
         · min(2.0, bounce_after_j / (2·ATR_T))
half_life: 주봉 104주 / 일봉 252일 / 4h 120봉 / 1h 210봉
```
> ⚠️ V3 `level_confluence.py`는 **set-dedup을 의도적으로 안 한다**(서로 다른 specialist가 EXACT 동일 support를 emit하면 가장 강한 corroboration인데 set-dedup이 1로 합쳐 confluence를 깎음 — deep-review 2026-06-11 MINOR, 파일:65-66). 신규 zone 클러스터도 이 규율 계승. 또 클러스터는 "첫값(최저)+tol 이내" 기준으로 묶어 chaining(폭 폭증)을 차단(파일:76-78).

### 1.5 zone 내부 앵커(anchor) 가산 — confluence의 핵심

zone 구간 `[zone_lo, zone_hi]` 안에 떨어지면 앵커 가산:
- **MA 앵커**: 일봉 MA50/MA100/MA200, 주봉 MA20/MA40. (V3 `pullback.py`가 이미 MA50/MA200·Stage-2 게이트 보유, 파일:43-56.)
- **라운드 넘버**: 가장 가까운 1k/5k/10k/50k KRW 티어를 **호가단위로 정렬**(V3 `kr_tick.py`).
- **볼륨 프로파일**: POC/VAL/VAH(126/252 세션) — V3 `overhead_supply.py`(천장)·`volume_profile.md` 조사의 support 버전. POC/VAL은 무가중이 아니라 **앵커 가중 0.6~0.8**로 가장 강한 앵커.
- **이전 스윙로우 / 갭 로우 / 하한가 회복 저점**.

> Osler(2000)는 실제 6개 FX 딜링펌이 고객에게 제공한 S/R 레벨이 **인트라데이 추세 중단을 예측**했고(예측력 최소 5영업일 지속), 주문 실행가가 **라운드 넘버(끝자리 0/5)에 통계적으로 유의하게 군집**함을 보였다 — 라운드 넘버 앵커의 학술 근거. **독립 검증함**: Osler, Carol L. (2000). *"Support for Resistance: Technical Analysis and Intraday Exchange Rates."* FRBNY Economic Policy Review, July 2000, vol.6 no.2, pp.53–68 (출처 [F]: https://www.researchgate.net/profile/Carol-Osler/publication/5050393 / SSRN abstract_id=888805 / ideas.repec.org/a/fip/fednep/y2000ijulp53-68nv.6no.2.html). ⚠️ FX 시장 결과 — KR 주식 일반화는 미확인(원칙 G로 측정).

### 1.6 TF-간 confluence 스코어 (주↔일 overlap)

```
timeframe_confluence_score = Σ_T (tf_weight_T · overlap(zone, nearest_zone_T)) / Σ_T tf_weight_T
tf_weight = {weekly:0.40, daily:0.30, session_half:0.18, 1h:0.12}
overlap(A,B) = max(0, min(A_hi,B_hi) − max(A_lo,B_lo)) / min(width(A), width(B))
```
> "strength score ≥5 = 강한 multi-TF 합의"는 일부 TradingView 인디케이터 관습(출처 [D], WebSearch — "strength score 5 or above = strong agreement", "5-10% 거리 필터")이나 **검증된 보편 법칙 아님**. Chung-Bellotti가 검증한 건 "바운스 횟수↑→확률↑"의 **단조성**이지 하드 임계 5가 아니다(출처 [A]). → 5는 게이트가 아니라 **포화점(saturation)**으로 쓴다(`1 − exp(−N_eff/3)`).

### 1.7 ★한국 세션 바 집계 (구조적 분석 — 가장 중요)

KRX 공식: 정규장 09:00–15:30 KST = **390분**, 연속경쟁매매 09:00–15:20, 종가단일가 15:20–15:30, 일일제한 ±30%, 호가단위 가격·시장별(출처 [B]: https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf — ⚠️ 단 이 영문 PDF는 일일제한을 15%로 오기[현 ±30%]·구 호가표라 stale, V3 `kr_tick.py:6`이 정정 기록).

```
1h봉/일 = 390 / 60  = 6 풀바 + 30분 잔여바
4h봉/일 = 390 / 240 = 1 풀바 + 150분 잔여바   ← 미국식 4h는 한국장에 구조적으로 무의미
```
**권고**(Codex [C]):
- 주봉/일봉 = 구조적 지지(즉시 구현 가능, 데이터 보유).
- 1h = 전술 확인.
- "4h"는 **세션-앵커** 시에만: `bar1 = 09:00–13:00`, `bar2 = 13:00–15:30`(short_bar=True 표기). V3에선 `4h` 대신 **`session_half`** 명명 권장(원칙 D·정직성).
- raw 4h/1h 거래량은 경과분(elapsed minutes)으로 정규화하지 않으면 비교 금지(잔여바 거래량 왜곡).

---

## 2. Falling-Knife 방어 (지지선 깨짐) — 정량 정의

### 2.1 hold / broken / reclaim 3-상태

버퍼:
```
hold_buffer  = max(0.20·ATRd, 3틱)
break_buffer = max(0.50·ATRd, 0.8%·price, 5틱)
```
지지 터치: `low_t <= zone_hi + hold_buffer`
지지 hold:
```
close_t >= zone_lo − hold_buffer
AND close_position_t = (C−L)/(H−L) >= 0.45         # 종가가 봉 중상단 = 매수 흡수
```
지지 broken(N-바 종가 확인):
```
close_t < zone_lo − break_buffer  for  N_break 연속 종가
N_break: 일봉 2 / 1h 3 / 주봉 1
```
**인트라바 꼬리가 지지 아래로 내려가도 종가가 확인 안 하면 깨짐 아님**(V3 무효화 레이어 `invalidation.py`의 `*_break_close` 정직화 정합 — 종가 부재 시 장중 근사 `_intraday` 표기).

### 2.2 reclaim(되돌림 재탈환) 확인봉

```
직전 종가 < zone_lo
현재 종가 > zone_mid
close_position >= 0.60
volume >= 1.2 · median_volume_20
```
> V3 `reversal_confirmation.py`가 이미 `is_reversal_candle = (latest.close > latest.open) AND (latest.close > prior.close)`를 보유(파일:64) — reclaim 확인의 기반. `tail_reversion.py`는 패닉 반전(>=5% on >=2x volume into RSI<30, 52주 저점 위 hold)을 검출(파일:1-8) = capitulation 흡수 신호.

### 2.3 capitulation 흡수 vs continuation 붕괴 (거래량 시그니처)

```
capitulation 흡수(=falling knife 끝, 매수 가능 신호):
  volume >= 2.0~3.0 · median_volume_20
  range  >= 1.5 · ATRd
  lower_wick / range >= 0.40                # 긴 아래꼬리 = 저점 매수 흡수
  close_position >= 0.55
  다음 봉 종가 > zone_mid

continuation 붕괴(=칼 계속 떨어짐, 매수 금지):
  close < zone_lo − break_buffer
  close_position <= 0.25                     # 종가가 봉 하단 = 매도 우위
  volume >= 1.5 · median_volume_20
  1~3봉 내 reclaim 없음
```

### 2.4 주봉 하락 추세에서도 사야 하는가? (봇 thesis의 핵심 가드)

대표님 thesis = "하락장이라도 장기 지지에서 산다". **주봉 하락만으로 하드 차단하지 않는다.** 단:
```
weekly_down = (Cw < MA40w) AND (slope(MA40w, 8주) < 0)
```
이면 **다음을 전부 충족할 때만** 매집 허용(Codex [C], V3 적용 시 family={} 측정 후 게이트):
```
support_zone_strength >= 0.70
quality_score >= universe_p70             # 우량주 압축(아래 §3 KR 근거와 정합)
liquidity OK
1차 tranche <= 목표 포지션의 33%
2차 tranche는 reclaim 또는 higher-low 확인 후에만
```
> 이것이 thesis("지지에서 매집")와 무한 falling-knife averaging(물타기) 사이의 안전 분리. **V3 아키텍처 규율 정합**: `architecture.md` "손실 중 물타기 금지"·"SL 손실 회피 목적 확대 금지"와 충돌하지 않음 — 여기서 2차 진입은 **사전 계획된 분할(anti-martingale tranche_plan)** + **reclaim/higher-low 확인 게이트**이지 물타기가 아니다. V3 `tranche_plan.py`가 이미 anti-martingale 구조보장(q1>=q2>=q3, 총리스크 1R, 단일 plan_stop, 파일:16-22)·`PLAN_INVALIDATED`(가격이 plan_stop 관통 시 잔여 tranche 전량 reap, 파일:25-27)를 보유 = 이 가드의 order-path 기반.

### 2.5 손절·사이징 (zone 폭에 반비례)

```
stop = zone_lo − k_stop · ATRd       (k_stop 기본 0.50, 범위 0.35~0.80)
risk_per_trade = equity · 0.25%~0.50%
shares = floor(risk_per_trade / (entry_price − stop))
zone_width_pct = (zone_hi − zone_lo) / zone_mid
size_multiplier = clamp(0.04 / zone_width_pct, 0.25, 1.0)    # 넓은 zone = 자동 축소
```
> V3 정합: `tranche_plan.py`가 총리스크 1R 고정(단일 plan_stop·base scalar로 risk+notional cap 동시 바인딩, 파일:20-22). A3 drawdown breaker·RG-M2 gross exposure cap이 상위 자본 보존층.

---

## 3. 한국 시장 특성 (KOSPI/KOSDAQ)

### 3.1 ±30% 일일 상하한 → pivot/저점 왜곡
하한가 print는 인위적으로 truncate된 저점이므로 **평범한 pivot으로 취급 금지**. 스캐너는 `limit_down_hit` 플래그 후 후속 reclaim/단일가-해소 봉이 확인할 때까지 그 print를 pivot에서 제외(Codex 구현 추론 [C], KRX 가격제한 룰 [B] 기반). V3 `limit_up.py`가 이미 상한가 거리(`close-to-close > ±30.5% → NON_STANDARD None` 게이트, [[project-marketmap-supply-zone-20260615]])를 보유 — 하한가 대칭으로 재사용.

### 3.2 호가단위(tick) = zone bin 하한
zone 폭은 최소 **3~5틱**. V3 `common/utils/kr_tick.py`가 **이미 SSOT**(2023-01-25 개편 격자, 독립 2출처[Samsung POP·Hanwha] 수렴, 파일:30-38):

| 가격대(원) | 호가단위(원) |
|---|---|
| < 2,000 | 1 |
| 2,000 ~ < 5,000 | 5 |
| 5,000 ~ < 20,000 | 10 |
| 20,000 ~ < 50,000 | 50 |
| 50,000 ~ < 200,000 | 100 |
| 200,000 ~ < 500,000 | 500 |
| >= 500,000 | 1,000 |

WebSearch 독립 확인(출처 [G]: samsungpop.com 개편공지 / infominblog 가격대표 / 2023-01-25 시행, 2010 이후 첫 개편·KOSPI/KOSDAQ/KONEX 일원화)이 V3 `kr_tick.py` 표와 **정확히 일치**(원칙 A 교차검증 통과).

### 3.3 KOSPI vs KOSDAQ
**일괄 "KOSDAQ 지지가 더 약하다" 룰 금지**(Codex [C]). 대신 realized volatility·turnover·spread·시총·투자자 구성으로 판단. 한국 small-cap이 large-cap보다 fat tail(꼬리 위험 큼)이라는 증거 → small-cap엔 **더 넓은 버퍼·작은 사이즈**(출처 [H]: arXiv:1904.02567, Codex 인용 — ⚠️ 원문 미독립검증, "unverified-by-me" 표기).

### 3.4 KR 리테일 "지지선"·라운드넘버 salience
- **한국 특수 edge로는 미검증**(Codex [C]). 검증된 것: KRX는 개인 참여율이 높고(특히 소형주), 외국인 회원 거래는 가격과 동행·국내 개인성 회원은 역행 경향(출처 [I]: arXiv:2004.11148, Codex 인용 — ⚠️ 원문 미독립검증). → **지지 근처 외국인·기관 순매수는 소프트 확인이지 하드 게이트 아님.**
- **하락장 우량주 압축**(검색 [E], moneta 블로그 요약): "하락장 매매에서는 매매 대상의 범위를 외국인과 기관이 집중적으로 다루는 핵심 우량주로 한정", "펀더멘털 확실한 종목은 기관 중심 반발매가 들어온다" → V3 우량주 필터(`piotroski.py`/`sue_pead.py`/`dart_disclosure.py`)와 정확히 정합. 외국인 자동 손절: "매수가에서 10~20% 이상 손실 시 컴퓨터 자동 매도"(검색 [E] — ⚠️ 블로그 일반론, 정량 미검증).
- **분할매수 KR 관습**(검색 [E]): "안정적 분할매수 = 애초에 분할 매수할 구간을 설정" → tranche_plan의 사전 계획 ladder와 정합. ⚠️ 같은 검색이 "분할매수 = 손실 중 추가매수로 평단 낮추기"(물타기)도 언급 — V3는 **이 정의를 거부**하고 anti-martingale + reclaim 게이트만 채택(§2.4, architecture.md 물타기 금지).

---

## 4. 학술·실증 증거 (정직한 강약 표기)

| 출처 | 주장 | 독립검증 | 강도 |
|---|---|---|---|
| **[A] Chung & Bellotti 2021** (arXiv:2101.07410) | S/R 구간이 추세를 통계적 유의하게 반전·바운스횟수↑→확률↑·시간 decay | ✅ WebFetch 직접 확인 | **강** (S/R 자체의 가장 직접적 정량 증거) |
| **[F] Osler 2000** (FRBNY EPR v6n2) | 실제 딜링펌 S/R이 인트라데이 추세중단 예측·라운드넘버 군집 유의 | ✅ WebSearch 다출처 확인 | **강** (단 FX·인트라데이 — KR주식 일반화 미확인) |
| **[J] Lo, Mamaysky & Wang 2000** (J.Finance, DOI:10.1111/0022-1082.00265) | 일부 기술적 패턴이 incremental 정보 보유 | ⚠️ DOI만, 본문 미독립검증 | **중** (비용 차감 후 지속 edge 증명은 아님) |
| **[K] Odean 1998** (DOI:10.1111/0022-1082.00072) | disposition effect(승자 조기매도·패자 보유) | ⚠️ DOI만 | **강**(행동근거) — overhead supply의 역=support memory 근거 |
| **[L] Grinblatt & Han 2005** (DOI:10.1016/j.jfineco.2004.10.006) | capital-gains overhang→momentum/underreaction | ⚠️ DOI만 | **중-강**(행동근거) |

> **정직 선언**: S/R이 바운스를 예측한다는 증거는 [A][F]로 **존재하나 비용 차감 후 production edge는 자동 보장 안 됨**([J] 교훈). disposition effect([K][L])는 overhead supply(매도 대기 물량=저항)와 그 역(본전 회복 매수 대기 없음 → 저점 매수 흡수)의 **행동적 토대**이지, "모든 지지가 작동한다"는 증명이 아니다. → **원칙 G: family={}로 forward 측정 후에만 가중.**

---

## 5. 구현-레디 통합 스코어 + V3 배선

### 5.1 `support_zone_strength` ∈ (0,1] (Codex 제안 [C])
```
support_zone_strength =
  clamp01( 0.35·pivot_memory_score
         + 0.25·timeframe_confluence_score
         + 0.15·anchor_score
         + 0.15·hold_reclaim_score
         + 0.10·volume_absorption_score )
  · break_penalty
  · data_confidence

pivot_memory_score        = 1 − exp(−N_eff / 3)          # N_eff = Σ pivot weight (§1.4)
timeframe_confluence_score= §1.6
anchor_score              = 1 − exp(−Σ anchor_weights)
  anchor_weights = {일봉MA50:0.30, MA100:0.40, MA200:0.60, 주봉MA20:0.60, MA40:0.80,
                    round_number:0.25, volume_POC:0.80, volume_VAL:0.60, prior_gap_low:0.40}
hold_reclaim_score        = 0.40·held + 0.35·reclaim + 0.25·wick_absorption
volume_absorption_score   = clamp01(0.5·volume_ratio_score + 0.5·zone_vp_percentile)
break_penalty             = 0.25 if broken_confirmed / 0.60 if (close<zone_lo, N-bar 미확인) / 1.00 else
data_confidence           = 데이터 결손 tri-state(honest-skip, SKIPPED는 절대 발동 안 함)
```
> 가중치는 **전부 placeholder** — 측정 전 가중 금지(원칙 G). V3 패턴: `level/support_zone` specialist 출력 → `family_scores.level` + `key_levels.support_zones` + `support_zone_strength`, **하드필터 금지**(stale/corrupt/no-liquidity만). reject_tracker/forward verdict로 캘리브레이션 후에만 rank 가중(Codex [C]).

### 5.2 V3 재사용 ↔ 신규 갭 매트릭스

| 구성물 | V3 기존 자산 | 상태 |
|---|---|---|
| 일→주봉 집계·MTF 추세 합의 | `v3_discord/scanner/weekly_bars.py`(aggregate_weekly·compute_mtf_confluence, look-ahead-safe) | ✅ 재사용 |
| ATR-비례 지지 클러스터링·confluence_count | `v3_discord/scanner/level_confluence.py`(ConfluenceZone·nearest_support_zone) | ✅ 재사용(zone 클러스터 코어) |
| causal 스윙 검출 | `specialists/_swings.py`(causal ATR zigzag) | ✅ 재사용(pivot 검출) |
| 호가단위 격자 | `common/utils/kr_tick.py` | ✅ 재사용(bin 하한·round number) |
| ATR/RSI | `common/indicators/daily_indicators.py`(wilder_atr/wilder_rsi)·`_util.sma` | ✅ 재사용 |
| 52주 풀백·Stage-2·MA50/200 | `specialists/pullback.py` | ✅ 재사용(앵커·trend filter) |
| 반전/capitulation 확인 | `reversal_confirmation.py`·`tail_reversion.py` | ✅ 재사용(reclaim·흡수) |
| 매물대(천장)·상한가 거리 | `overhead_supply.py`·`limit_up.py` | ✅ 재사용(VP support 버전·하한가 대칭) |
| anti-martingale 분할진입·plan_stop·reap | `v3_trader/entry/tranche_plan.py` | ✅ 재사용(1·2차 tranche order-path) |
| 우량주 필터 | `piotroski.py`/`sue_pead.py`/`dart_disclosure.py` | ✅ 재사용(quality_score) |
| **명시 zone 객체 + touch/hold/broken/reclaim 상태기** | — | ❌ **신규**(§2.1-2.3, daily 즉시 가능) |
| **TF-간 confluence 스코어(주↔일 zone overlap)** | weekly_bars는 *추세* 합의만, *zone* overlap 아님 | ❌ **신규**(§1.6) |
| **`support_zone_strength` 통합 스코어** | level_confluence는 count만 | ❌ **신규**(§5.1) |
| **멀티-데이 분봉(1h/4h) 히스토리 인프라** | `kis_intraday_provider.py` = **당일 1분봉만**(파일:94-99) | ❌ **신규·데이터-게이트**(수주 1h/4h zone 불가) |
| **N_eff 바운스횟수·age decay·pivot weight** | level_confluence는 count만, age/volume 가중 없음 | ❌ **신규**(§1.4) |

---

## 6. 리스크 / 과적합 / look-ahead 함정 (MTF 지지 특유)

1. **look-ahead**: pivot은 우측 `Rp_T` 봉이 확정된 뒤에만 usable. weekly_bars는 이미 완료봉만 집계(미래봉 차단, 파일:113-144). 신규 zone 검출도 동일 — **확정 안 된 우측 봉으로 pivot 잡으면 즉시 누수.**
2. **분봉 멀티-데이 히스토리 부재**: 1h/4h zone은 데이터가 없으면 **만들지 말 것**(추정 금지·원칙 A). 일봉/주봉으로 시작.
3. **4h 의미 왜곡**: KR 6.5h 세션에서 raw 4h은 1.6봉 — 절대 미국식 4h 라이브러리 그대로 쓰지 말 것(§1.7).
4. **±30% 상하한 왜곡**: 하한가/상한가 print를 pivot으로 넣으면 거짓 zone.
5. **과적합 노브 폭증**: TF 4개 × (Lp/Rp/τ/half-life/buffer/N_break) = 수십 노브 → **family={} 측정 게이트 전엔 가중 0**. DSR/PBO/≥2 disjoint cohort 통과 전 rank 반영 금지(원칙 G, V3 measure-first substrate 재사용).
6. **straddle zone**: 현재가를 가로지르는 zone은 support·resistance 동시분류 금지(level_confluence가 이미 `z.hi<=price`/`z.lo>=price`로 차단, 파일:96-114 — 신규 zone도 계승).
7. **strength≥5 미신뢰**: 검증된 건 단조성이지 하드 임계 5 아님 — 포화 함수로(§1.6).
8. **하락장 매수의 근본 위험**: thesis 자체가 역추세 — 주봉 하락 게이트(§2.4) + 사이즈 축소 + reclaim 확인 없이는 falling knife. **물타기와 anti-martingale 분할의 구분이 생명선.**

---

## 출처 일람 (인용 키)

- **[A]** Chung & Bellotti (2021), arXiv:2101.07410 — https://arxiv.org/abs/2101.07410 (✅ WebFetch 독립검증)
- **[B]** KRX Guide to Trading PDF — https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf (세션 09:00–15:30·±30% — ⚠️ 영문 PDF 일일제한 15% 오기·구 호가표 stale, V3 kr_tick.py:6 정정)
- **[C]** Codex GPT-5.5 xhigh 심층 브리핑(2026-06-20, threadId 019ee557, read-only) — 산식·파라미터 후보·KR 세션 math. 맹신 금지: 검증가능 항목은 본문서 직접 대조; 미검증 인용은 표기.
- **[D]** WebSearch "MTF S/R confluence" — tradefundrr.com / acy.com swing-trader-toolkit / grandalgo.com (top-down 프레임·strength≥5·5-10% 거리필터 관습). ⚠️ tradefundrr 본문엔 정량 파라미터 없음(WebFetch 확인 — 철학적 원칙만).
- **[E]** WebSearch "하락장 우량주 지지선 분할매수" — blog.moneta.co.kr(하락장 우량주 압축·반발매)·ppss.kr/archives/214264·ktown1st.com(떨어지는 칼)·검색 요약(외국인 10~20% 자동손절·분할매수 구간 사전설정). ⚠️ 블로그 일반론, 정량 미검증.
- **[F]** Osler (2000), FRBNY EPR v6n2 pp.53-68 — researchgate.net/publication/5050393 / SSRN 888805 / ideas.repec.org/a/fip/fednep/y2000ijulp53-68nv.6no.2.html (✅ WebSearch 다출처 확인)
- **[G]** WebSearch "KRX 호가단위 2026" — samsungpop.com 개편공지 / infominblog 가격대표 (✅ V3 kr_tick.py 표와 일치 교차검증)
- **[H]** arXiv:1904.02567 (KR small-cap fat tail) — Codex 인용, ⚠️ 원문 미독립검증
- **[I]** arXiv:2004.11148 (KRX 투자자 구성·외국인 거래) — Codex 인용, ⚠️ 원문 미독립검증
- **[J]** Lo, Mamaysky & Wang (2000), J.Finance, DOI:10.1111/0022-1082.00265 — Codex 인용, ⚠️ DOI만
- **[K]** Odean (1998), DOI:10.1111/0022-1082.00072 — Codex 인용, ⚠️ DOI만
- **[L]** Grinblatt & Han (2005), JFE, DOI:10.1016/j.jfineco.2004.10.006 — Codex 인용, ⚠️ DOI만
- **YouTube(참고, 자막 미확보)**: nKaZvJNxPSM(슬기로운매매 분할매수)·mzmg, 4MJFdrkv0iU(이황 적립식 분할매수 지지/저항)·이황주식, sQtGT3QPYUs(주식단테 눌림목). ⚠️ ko 자막 추출 실패(yt-dlp nsig/포맷 제약) → 제목 메타만, 내용 미인용.
- **X/Twitter**: @Future__Walker(우량주 지수 장투+외생변수 시 현금 분할매수)·@yu_99gi(지지선 이탈 룰). 정성적 정서만, 정량 근거 아님.

---

## 부록: 데이터 가용성 결론 (구현 순서 결정)

| 단계 | 데이터 | 즉시 가능? |
|---|---|---|
| 일봉·주봉 MTF 지지구간 + 통합 스코어 | 완료 일봉 보유(weekly_bars 집계) | ✅ **즉시**(family={} 측정-우선) |
| daily hold/broken/reclaim 상태기 | 완료 일봉 | ✅ **즉시** |
| 1h(session_half) 전술 zone | 당일 1분봉만(`kis_intraday_provider`) | ⚠️ **당일만 가능**(수주 누적 불가) |
| 4h/1h 멀티-데이 zone | 미배선 | ❌ **데이터-게이트**(분봉 히스토리 인프라 신규 — 라이브 probe + 저장층) |
| order-path 1·2차 분할 실집행 | tranche_plan 보유, L3 reaper probe BLOCKED | ⚠️ attended + Codex /codex-safety |

**→ 권고 구현 순서**: ①daily/weekly zone + 상태기 + strength(scanner-side·trade-inert·family={}) → ②forward 측정(reject_tracker/verdict) → ③측정 통과 후 rank 가중 + tranche order-path(attended) → ④분봉 멀티-데이 인프라(별 트랙, 데이터-게이트). 1h/4h은 인프라 갖춰진 뒤. 봇 off 유지(데이터 미생산 중).
