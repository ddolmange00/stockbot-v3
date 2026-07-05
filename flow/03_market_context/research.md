# 03 market_context — research (근거·출처·prior 수치·검증도)

> 상위 지도 = `flow/system_flow_map.md` · stage 구현·잔여 = 동급 `plan.md`. 이 문서 = 03 substate 배선의 **근거
> 자산**(유실 금지). 흡수 원본 = 구 `research/` 12파일(regime_detection·market_breadth·breadth·market_regime_substate·
> sector_rotation·theme_momentum·kr_microstructure·volume_profile·bear_{bear_market_buying,multi_tf_support,
> quality_in_decline,scale_in_support}). 작성 2026-06-20~21(GPT-5.5 codex xhigh 종합·web·X·V3 grep).
>
> **검증도 3분류**(원칙 A·G): **[측정]**=학술 실증/1차 확인 · **[코드]**=V3 grep 확정 · **[prior]**=synthesis(이론
> 도출, 운영전 KRX 실데이터 재보정 필수·측정 전 hard-gate/가중 금지). YouTube 자막 = 전 파일 추출 실패 → 미확인
> (제목만·load-bearing 아님). X 핸들 = 실전 sentiment 보조(일반화 금지·권위 아님).

## §0. 공통 규율 (전 주제 만장일치)

- **prior-first**(measure-first 폐기·`feedback-kill-measure-first-20260702`): 이론 prior로 채워 shadow 가동→조정.
  단, 모든 신규 축은 **family={} 분리생산 → forward verdict(net-of-cost·day-stratified·DSR/PBO·≥2 disjoint cohort)
  통과 후에만 랭킹 가중.** 다중공선성(market_breadth §6: "13지표=1~2 잠재인자 13번 셈")이 절차주의 아닌 진짜 방어.
- **단일 regime 라벨 hard-gate 금지** → 분해된 sub-state bundle. 단일 라벨 차단은 "bear인데 강한 기회"를 통째로
  막는다(kospi_trend_ok 영구제거 교훈 `project-shadow-default-trading-20260615`).
- **hard block = 거래소 객관 "거래불가" 4종만**: circuit_breaker/sidecar/market_closed/data_quality_fail. **이것이
  유일한 [측정]된 hard-gate**(KRX guide). confirmed-panic·bear는 차단 아닌 soft·사이즈 축소.
- **look-ahead firewall**: 일간 sub-state = 완료 KRX 세션 후 계산→다음 세션 적용. 확정 외국인/기관 flow = **EOD-only**
  (장중은 추정가집계 timestamp+confidence haircut). volume profile = 완료봉만, 장중은 incomplete flag. NXT
  프리/애프터 prints를 KRX 정규 ORB/VWAP에 혼입 금지(read-only 측정만). VKOSPI 미가용시 None(0/VIX폴백 금지).
- **KOSPI≠KOSDAQ**: 모든 z-score·threshold·decile board별 분리(KOSDAQ RV ~1.3~2.0× KOSPI·개인 70~90%·꼬리위험).

## §1. 공통 검증 앵커 (≥3파일 수렴·[측정]/[코드])

- **KR 거래규칙**[측정·KRX guide PDF]: 정규장 09:00–15:30(연속 09:00–15:20·종가단일가 15:20–15:30)·호가접수 08:00·
  T+2·가격제한 **±30%**(2015-06-15 ±15%→±30%, Kim&Jun 2018 arXiv 1805.04728: 확대 후 RV +3.6/+9.3/+8.1%, t=3.6/9.3/8.3).
  - **서킷브레이커**: 1단계 **−8%** 1분→20분 정지+10분 단일가 · 2단계 **−15%**(추가 −1%)→정지 · 3단계 **−20%**(추가 −1%)→당일 종료.
  - **사이드카**: 09:05~ 1일1회. KOSPI=KOSPI200선물 **±5%** 1분→프로그램호가 5분정지 · KOSDAQ=KOSDAQ150선물 **±6%** ∧ 지수 **±3%**.
  - **VI**: 연속→단일가 2분(+랜덤 30s). 정적 ±10%(직전 단일가) · 동적 KOSPI200 종목 ±3%(종가 ±2%)·기타 KOSPI+전 KOSDAQ ±6%(±4%). NXT는 VI 시 2분 거래정지.
  - **호가단위**[코드 `kr_tick.py`, 2023-01-25 일원화·2출처 수렴]: <2,000=1·2k~5k=5·5k~20k=10·20k~50k=50·50k~200k=100·200k~500k=500·≥500,000=1,000원. 틱=bin/버퍼 floor.
  - **거래세**: 2026-01-01~ 매도측 **0.20%**(농특세 포함·KOSPI/KOSDAQ)·KONEX 0.10%. (A1 슬라이스 반영됨.)
- **하한가 락**[측정]: ±30% 하한가 print = 인위 truncate 저점 → pivot 취급 금지(`limit_down_hit` flag+reclaim까지 제외)·
  손절 미체결·gap이 무효화 건너뜀 = KR 실현 칼날위험(청산 fallback 필요).
- **외국인 지배**[측정 일부·prior]: 코스피 시총 외국인 ~**38.3%**(2026-06 역대최고·핸들별 40.92% 상충→KRX 재검) · 삼성전자 외국인 ~**49%**(우선주 ~70%) · KOSPI200=코스피 시총 **~70%**. → index_up_breadth_down 알람.
- **표준 학술 앵커**: Faber GTAA(SSRN 962461)·Piotroski 2000(SSRN 249455)·QMJ Asness-Frazzini-Pedersen(SSRN 2312432)·
  Moskowitz-Grinblatt 1999(DOI 10.1111/0022-1082.00146)·Chung-Bellotti 2021(arXiv 2101.07410)·Choe-Kho-Stulz 1999(JFE)/2005(RFS).

## §2. trend_state (bull/sideways/bear) — [코드] 구현·dormant 배선

- **결론**: 초기 robust = rule-based MA/Donchian/ADX vote(HMM 아님·과적합). Faber 근거 = 단순 MA 타이밍의 risk-adj 개선.
- **[측정]**: Faber(S&P500 1900–2005, 200일 SMA): CAGR 10.02 vs 9.75%·**MDD −44.65 vs −83.66%**·노출 ~70%·견고 3~12M(최근 백테 MDD ~26–28%). TSMOM(Moskowitz-Ooi-Pedersen 2012): 58선물 전부 1년 TSMOM 양수·52개 5% 유의.
- **[코드·prior] vote 임계**(`market_regime.compute_trend_state`, 5-metric·측정 후 튜닝): ma200_dist `±1%`·ma50_200_spread
  `±0.5%`·slope20 `±0.5%`·ret63 `±3%`·donchian60 `0.66/0.34`. 분류: bull=vote≥+3 ∧ ADX14≥20 · bear=vote≤−3 ∧ ADX14≥20 ·
  sideways=그 외(ADX<20 포함). dwell=동일 raw state 2연속 완료봉 확정(whipsaw 차단). SMA200 필요→~264봉 미만 honest None.
- 대안: Minervini 정배열(close>SMA50>150>200·200 slope>0·KR 60/120/240)·52주고 근접 prox52(leadership≥0.90)·Donchian N=55/252.
- **[prior]** MA 거리 절대값·slope 임계 = synthesis(rolling percentile 권장). HMM/Markov = look-ahead 오용 위험→Track2 측정 후 soft만.

## §3. volatility_state (calm/normal/elevated/panic) — [코드] 구현·dormant

- **결론**: 기본 = index realized vol + ATR percentile(**VKOSPI 아님 — live source 부재**·v2_migration "KRX/yfinance/FDR/pykrx 전멸"). board별 rolling 3~5y percentile. panic=라벨이지 차단 아님.
- **[코드·prior] percentile rule**(`compute_volatility_state`·research §2): calm=rv20_pctile≤20 ∧ atr_pctile≤30 · elevated=rv20≥75 or atr≥80 · panic=rv20≥95 or (vov_z≥2 ∧ rv20≥75). rv20=20일 log-ret std×√252. history<252 시 절대값 fallback(KOSPI): calm<12·normal<22·elevated<35·panic≥35(%). **KOSDAQ 절대값 금지→None**.
- **[prior] VKOSPI band**(live source 확보 전 미사용): calm<15·normal 15–22·elevated 22–30·fear 30–45·panic-lite 45–60·crisis>60.
  역사 anchor: GFC 2008 ~89·COVID 2020 ~69·floor 10–13·mean ~20–22. KOSPI日수익률 vs ΔVKOSPI corr ≈ −0.6~−0.8. VKOSPI=KRX 2009-04, Jiang-Tian(2005) 방법론(sciencedirect S1566014114000752). ⚠️ 2025-10~ KOSPI-VKOSPI 동반상승(상관 붕괴) 관찰.
- 보조축: GARCH(1,1) α+β>0.95 지속성·BBWidth20 pctile<10 squeeze·term structure backwardation. 전부 [prior].

## §4. breadth (참여도·쏠림) — [코드] substrate 보유

- **결론**: breadth=예언 아닌 참여도/체력 묘사. **강한 증거 = 드문 thrust + 200일선 추세필터뿐**; A/D선 천장예고·Hindenburg·임의 divergence = folklore(hard-gate 금지). **KR #1 함정 = 지수≠시장**(삼전+하이닉스 쏠림).
- **[측정] 실측 예**: 2026-06-19 KOSPI +2.5%(지수 9,285pt)인데 상승 ~250/하락 ~2,300(10배)·코스닥 −3%(@blazingbees). "안 오르다 내릴 때 더 내리는 종목 70%+".
- **[코드] V3 `MarketBreadthParams`**: ad_strong=**2.0**·ad_normal=**1.2**·ad_weak=**0.8**·top_n=**10**·concentration_pct_max=**40.0**·min_members=**20**. Top-heavy override: concentration≥40 ∧ ad_ratio<1.2 → DETERIORATING. concentration None→honest UNMEASURABLE.
- **[prior] 쏠림 1순위 축**(V3 갭): `R_cap−R_eq`(등가중−시총가중 spread)·`HHI=Σw²`·`effective_leaders=1/HHI`·TopK 기여도·`index_up_breadth_down` 플래그·near-limit 카운트·수급 breadth(%외국인/기관 순매수>0)·median_return/%positive.
- **[측정·미국·표본작음] thrust**(KR 재보정 필수): Zweig Breadth Thrust = EMA10(A/(A+D)) <0.40→>0.615를 10일 내(1945~ 14~19회·6M +14.8~15.3%/12M +23.4~24.6%, 전부 상승) · Breakaway Momentum(Deemer) sum10(A)>1.97×sum10(D)(WWII후 24~25회·1M +3.3/3M +7.9/6M +14.0/1Y +20.7%). 출처: StockCharts ChartSchool·Investopedia·McClellan Financial(EMA 19/39-day).
- **[prior] risk_mult**(Codex 시작값): bad/weak/normal/thrust = 0.35/0.70/1.00/1.15. 데이터원: pykrx MDCSTAT01602(등락률)·투자자별·외국인 지분율(전부 [코드] 가용).

## §5. kr_flow (외국인/기관 수급) — dormant

- **결론**: KR 1차 동인이나 **regime-dependent**(crisis서 예측력↑, Choe-Kho-Stulz). raw net buy 금지→`/mcap`·`/turnover`·z-score·streak·반복등장. **확정 flow=EOD-only**(look-ahead 방화벽).
- **⚠️ 학술↔실전 충돌**[측정 대상]: 실전 강신념 "외인 순매수→익일 상승"(@trend_tiger 등) vs **학술 daily flow alpha ≈ 0**(arXiv 2603.20271: mutual info≈0·centrality alpha≈0). 정확히 measure-first 검증 대상(맹신 금지). 근거는 foreign보다 **institutional**이 강함(arXiv 2512.14134 preprint: 기관 net-buy/mcap 50일 CAR Q4 +12.12% vs Q1 +4.65%, 단조).
- **[prior] 파라미터**: net_buy/mcap z(20/60d)≥1.5/2.0 · net_buy/turnover≥3/5/10% · net_buy/mcap≥0.05/0.10/0.30% · streak 2/3/5/10일 · 반복등장 top20/50 hits_5d≥2(강 ≥3) · decay D0 1.00/D-1 0.70/D-2 0.50/D-3 0.35/D-4 0.25. Choe-Kho-Stulz 2005: 외국인 집행열위 매수 +21bp/매도 +16bp. 데이터=pykrx 투자자별 거래대금·KIS(EOD). ⚠️ KOSDAQ 소형주 flow 후행/잡음.

## §6. sector_rotation — [코드] sector_rs 가동

- **결론**: 섹터(산업) 모멘텀 = **강한 학술근거**(Moskowitz-Grinblatt 1999: 개별주 모멘텀 상당부분이 산업 모멘텀으로 설명·수익은 대형·고유동에서). 거래대금(TV)>volume(가격대 다양→주수 비교불가). 메가캡 쏠림 매일 산출. 주도섹터=벡터(단일 100점 아님).
- **⚠️ 충돌**[측정]: 테마 rotation alpha 강한 공개 학술근거 미확인·하드코딩 테마리스트=과적합. KRX 업종분류 ≠ co-movement 군집(Eom 2005 arXiv physics/0504009 MST).
- **[prior] 파라미터**: RS lookback L=20/60/120/252d · Mansfield RS=100×((Ps/Pm)/SMA_N−1)(N=52w/200d) · IBD RS proxy=pct_rank(0.4·R63+0.2·R126+0.2·R189+0.2·R252) 1–99 · mom_12_1=P[t-21]/P[t-252]−1 · 거래대금 share z(60d)·HHI_TV=Σshare² · turnover surge z>2=태그만 · 주도섹터 벡터: active_ret 20/60/120 pctile·Mansfield>0·%above MA50/200·**IBD RS≥80=태그**. equal-weight+거래대금 cap(시총가중 금지=삼전 지배). 최소 feature 7종(Codex·weight 0 시작). realistic edge 기대 = baseline +0.5~2.0%p(Codex 제안·문헌 결론 아님).
- **[코드]** pykrx 확정: `get_market_sector_classifications`(:1717)·`get_market_trading_value_by_investor`(:857)·`get_market_ticker_list`(:72). WICS 산식 미검증→정본=KRX 업종. RRG 4분면(Leading/Weakening/Lagging/Improving·center 100) 정의는 [측정](StockCharts)이나 proprietary 상수 미확인.
- **[측정 조건부]** KOSPI200 모멘텀(Kim 2012 arXiv 1211.6517): winner/loser 각 ~35bp·초대형주 universe가 모멘텀 약화(mid-cap 강)·표본 2000–2011("현재 edge 가정 금지").

## §7. theme_momentum — theme_cluster dormant(소비자 0)

- **결론**[측정]: **개별주 모멘텀 = 약/반전(reversal), 산업/테마 모멘텀 = 견고**(Investment Analysts Journal 54(4) 2024/25: reversal은 firm-specific). → 개별주 chase 금지·측정단위=테마/업종 GROUP. 거래대금=KR attention proxy #1. 과열=진입억제(숏 아님). 대장주 persistence 중요·단일 메가캡 테마=`single_leader_event`(주도 테마 아님).
- **[prior] turnover/crowding**: turnover_z=z(log(turnover),60d)·turnover_rvol=t/median(20d)(≥2/3/5)·HHI_theme=Σshare²·hot=share top5% or HHI z≥2·**internal crowding top1≥40%·top3≥70%**·single_leader top1 turnover share≥55%. breadth hot: up%≥60/70%·above_vwap≥60%.
- **[prior] LeaderScore(0–100, weights TUNABLE)**: 25·RS+20·TurnoverShare+15·TurnoverPace+15·PriceQuality+15·Persistence+10·MarketAttention. 판정 top1+turnover_share≥25/35%. 대장 handover: challenger 8점↑우위 20분 지속+거래대금 25%↑흡수+기존대장 VWAP 이탈. exhaustion: 50–69→size 0.5×·≥70→진입block·≥85→partial exit. weak close (C−L)/(H−L)<0.35.
- **[prior] 동적 클러스터**: universe ADV20≥10억·window 40d·edge=0.7·residual_corr+0.3·turnover_shock_corr·threshold≥0.45(단 return corr≥0.40 or turnover corr≥0.35)·min size 4·promotion 5일중3/20일중5회. Composite=MarketBreadthGate·clamp(0.25RS+0.25Turnover+0.20Breadth+0.15Leadership+0.15Flow − Crowding, 0,100).
- **[측정]** ADR/regime: ADR=(adv+1)/(dec+1)·risk_on ADR_5D>1.2 ∧ upvol>0.55 ∧ 지수>MA20. 데이터: KRX MDCSTAT024(투자자별 순매수상위)·KIS ranking API. 정치 테마=direct fade 금지·overnight 금지·size 0.5×.

## §8. kr_microstructure — 상당수 [코드] 가동(flow_signals)

- **결론**: magnet effect(limit-up 근접 가속·Du-Liu-Rhee 2009 IRF 9(1-2):83-110) 존재하나 계수 미공개→own event study. 외국인≠항상 스마트머니(Choe-Kho-Stulz 2005 집행열위). VI/단일가 print는 정상 분봉과 분리(VWAP/ORB/ATR 학습 오염 차단).
- **[prior] limit-up feature**: distance NEAR≤5%/MID 5~15%/FAR>15%. continuation: locked_ratio≥0.7·unlock_count≤1·close_at_limit=1·queue_to_adv20≥0.20·first_touch≤11:00. IPO 첫날 시가 60~400% 후 ±30%.
- **[코드]** KIS `vi_cls_code`·`ovtm_vi_cls_code`·TR FHKST01010100(inquire-price)·NXT J/NX/UN 코드(`kis_nxt_probe_20260604.md`). probe 스크립트 존재.
- **[prior] KOSPI/KOSDAQ profile**(전부 Codex seed·own decile 필요): KOSDAQ RV 1.3~2.0×·turnover/mcap 2~4×·개인 KOSDAQ 70~90%/KOSPI 45~65%·limit/VI KOSDAQ 수배. 외국인 보유한도(통신/방송/항공)→foreign_room_pct.

## §9. volume_profile — overhead_supply [코드] 가동·POC/VA/HVN/LVN 미구현

- **결론**: VP=가격축 거래량 히스토그램(POC·Value Area 70%·HVN/LVN·naked POC·overhead supply). 메커니즘=경매이론+**disposition effect**(Odean 1998·Grinblatt-Han 2005·Ferris-Haugen-Makhija 1988 JSTOR 2328191)가 가장 견고한 다리 — **VP 자체는 alpha 아닌 관측 proxy**. V3 데이터: KIS 과거 tick VAP 없음·당일 1분봉만(FHKST03010200).
- **[코드] `overhead_supply.py`**(현재가 **위** 매물대 전용·아래 support는 미구현): daily-OHLCV imputed VAP `H_j=ΣVi·overlap/(Hi−Li)`·prominence peak+half-prominence merge·완료봉 계약·`_MAX_BINS=600`·min_zone_sessions=3·prominence_mult=1.5·heavy_strength=0.15·heavy_dist_atr=1.0. HEAVY: strength≥0.15 ∧ dist≤1ATR ∧ zone≥3세션.
- **[prior] 미구현 노드**: HVN prominence θ=1.5–3.0×median or 3–8% total · LVN ρ=0.35–0.60 · VA α=0.70(68/80 비교) · bin 24/50/100 or width=max(tick, ATR·0.25–0.75) · lookback 20/60/120d · naked POC "80% 10세션 재방문"=UNVERIFIED(derivation 미공개). profile_confidence: tick 1.0/minute 0.8/daily 0.35–0.55/close 0.2–0.35.
- **[측정]** Odean: winners ~60% 더 자주 매도(coefficients wiki 경유 미검증). **[prior 주의]** 모든 knob=고위험 과적합("AUC 0.49 함정"). ±30% limit-day → imputed VP 왜곡(uniform 분산 가짜 HVN)→`limit_hit_day` flag+confidence 하향. 거래원(who) vs VP(where)=직교 feature(confluence: overhead_heavy ∧ foreign_net_sell).

## §10. bear accumulation (하락장 우량주 분할매수) — plan/01 설계 근거

- **핵심 재정의**[측정+prior]: 대표님 논제 = **"차단이 아니라 사이즈 축소"**로만 방어 가능. 2국면 분리: **A. PULLBACK_MEAN_REVERSION**(종목·지수 200DMA 위=문서화된 edge→표준 가중) vs **B. BEAR_SUPPORT_ACCUMULATION**(200DMA 아래=칼날·edge 미확정→엄격 5조건·낮은 가중). Edge = "oversold면 산다" 아니라 "강제매도로 stretched된 약세를, 구조 안 부서진 종목에서, 추세필터·확인 걸고".
- **5중 교집합**(단일조건 전부 실패=가치함정/칼날/지지이탈/차트매매/마틴게일): ① QUALITY survivor ∧ ② DISCOUNT ∧ ③ MAJOR SUPPORT(긴 TF) ∧ ④ CONFIRMED HOLD(터치≠진입) ∧ ⑤ CAPPED TRANCHE(≤1R).
- **① 우량**[측정]: Piotroski F≥7(고8-9/저0-1·하락장 유일 +수익 연 24.9% vs S&P 2.6%·원논문 가치전략 대비 +7.5%). QMJ·Novy-Marx gross profitability. **[prior·V3 갭]** Altman Z>3.0/<1.8·Ohlson P<0.2·Beneish M<−2.22·이자보상>3~5·net debt/EBITDA<2.5 = grep 부재(핵심 갭·FundamentalsSnapshot 기존필드로 proxy 가능). **[측정]** Korea discount: KOSPI 2/3이 PBR<1→P/B 단독 신호 아님. peak-earnings 함정(반도체 사이클)·"우량 시점성"(1990 시총상위 소멸→분기 재산출).
- **② 낙폭**[prior]: 52w drawdown KOSPI 우량 20~40%/KOSDAQ 25~50%(>60% distress·<15% 기회아님)·5y P/B percentile<30%·RSI2≤5~10·RSI14≤30~35·%B≤0.05·close<20DMA−2ATR.
- **③ 지지 = zone**[측정 Chung-Bellotti arXiv 2101.07410·Osler 2000]: 선 아닌 구간·긴 TF일수록 유의·상위 TF가 zone/하위 TF가 트리거. **[prior] TF별 파라미터**(Lp/Rp·zone 반폭 τ): 주봉 8/3·τ=max(0.75ATRw,3.5%,5틱) · 일봉 15/4·τ=max(0.50ATRd,2.0%,4틱) · 4h(session_half) 20/5 · 1h 35/7. confluence tf_weight={weekly 0.40·daily 0.30·session_half 0.18·1h 0.12}·≥2 겹침=ARMED. **★KR 세션 제약**[측정]: 390분→미국식 4h(1.6봉) 무의미→`session_half`(09:00–13:00/13:00–15:30) 재정의. **★데이터 게이트**[코드]: intraday provider=당일 1분봉만(`kis_intraday_provider:94-99`)·4H/1H 멀티데이 히스토리 부재→1차는 일봉/주봉(`weekly_bars.aggregate_weekly` 완료봉·`level_confluence`). `aggregate_hourly`/`HourlyBar` grep 0건(HTF 집계기 부재=신규).
- **④ 확인**[prior]: hold/broken/reclaim 3-상태(hold: close_pos≥0.45 · broken: 일봉2/1h3/주봉1 연속 종가<zone_lo−buffer · reclaim: 직전<zone_lo ∧ 현>zone_mid ∧ vol≥1.2×). ⚠️ **트레이더엔 종가 없음**(`invalidation.py` `*_break_close`=장중가 근사 SEM_INTRADAY_APPROX)·진짜 일봉 종가 무효화는 스캐너(완료봉)에서만. capitulation vol ≥2.0×(파일별 1.5~3.0× 상충)·반전봉 종가 range 상위 40%. 재사용: `reversal_confirmation`(capitulation_vrat≥2.0)·`volume_dryup`(vrat<0.7)·`oversold`·`tail_reversion`.
- **⑤ 분할**[코드 불변식]: `tranche_plan.py __post_init__`(L209-225) — trigger 엄격 하강·qty NON-INCREASING(q1≥q2≥q3, "anti-martingale violated" raise)·단일 plan_stop<최저 tranche·PLAN_INVALIDATED→limit_reaper reap. **1R 상한은 `build_tranche_plan` base scalar에서만**(raw TranchePlan 직접생성 금지·order-path 가드). **[prior]** split 50/30/20(default)·40/30/30(대안)·KR 관행 30/50/20·1:2:7(하단 최대=martingale)→구조적 reject. 물타기≠anti-martingale 분할(생명선). Turtle: add 0.5N·stop −2N·최대손실 ~계좌 2%.
- **⑥ 손절·사이징**[prior·파일별 상충→측정 확정]: plan_stop=zone_lo − max(0.75~1.25×ATR14, 1.5%, 3틱)(KOSDAQ 1.0ATR/2.5%/5틱)·SL 확대 금지(architecture.md). regime_size_mult: bull/range 1.0R·bear 0.5R·panic 0.25R(차단 아닌 축소·`risk_engine` REGIME_WEAK soft 정합)·size_mult=clamp(0.04/zone_width_pct,0.25,1.0). idea당 risk 하락장 0.25~0.75% E·총 open risk ≤3~5R·time-stop 5~10세션 미reclaim. universe 일평균 거래대금 floor >50~100억.
- **KR hazard 하드제외**[측정]: 거래정지·관리종목·상폐심사·투자위험·감사의견·자본잠식. VI/서킷=안전신호 아님(cooldown+재호가). NPS "지지매수" 신화 인코딩 금지(soft flow만·DART 추적은 시차). 대주주 양도세 12월 매도=seasonal cohort. `dart_disclosure`(block_entry)·`quality_reversal_cohort`(VALUE_PULLBACK/QUALITY_DIP/REVERSAL 3층) 재사용.

## §11. 배선 시 주의 (미해소 상충·확정 필요)

- **regime taxonomy 이원화**(plan §5-2 F7): `kospi_regime`(state machine·live) vs `trend_state`(5-metric vote·dormant) 라벨 동일·로직 상이 → board builder 활성화 전 단일화 선결.
- **VKOSPI 밴드 ≠ realized-vol 밴드**: §3 VKOSPI(내재) calm<15 vs kernel fallback(realized) calm<12 — 대상 상이·혼동 금지.
- **파일별 수치 상충**(측정으로 확정): 공유 스톱 버퍼(0.75~1.25 vs max(0.75,1.5%,3틱))·capitulation vol(1.5~3.0×)·tranche split(40/30/30 vs 50/30/20)·bear risk(0.25~1.0%).
- **X/YouTube 근거 강도**: X=실전 sentiment(일반화 금지·권위 아님)·YouTube 자막 전량 추출 실패(제목만·미확인). load-bearing=학술+[코드]+실측만.

---

## 부록 — 출처 원장 (구 문서 인용 URL 기계 승계 · 2026-07-05 재편)
> 위 본문 요지의 근거 링크 전수. 구 문서(git 이력 보존)에서 자동 추출 — 항목별 맥락은 git 이력 원문 참조.

- `flow/03_market_context/research/bear_bear_market_buying.md`:
  - <https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf>
  - <https://gocharting.com/docs/orderflow/volume-profile-charts>
  - <https://multibaggershares.com/the-piotroski-f-score-a-9-point-checklist-that-separates-multibaggers-from-value-traps/>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2312432>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=249455>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461>
  - <https://www.luxalgo.com/blog/volume-based-support-and-resistance-explained/>
  - <https://www.mdpi.com/1911-8074/15/3/105>
  - <https://www.nextrade.co.kr/>
  - <https://www.quant-investing.com/blog/piotroski-f-score-complete-guide>
- `flow/03_market_context/research/bear_multi_tf_support.md`:
  - <https://arxiv.org/abs/2101.07410>
  - <https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf>
  - <https://www.researchgate.net/profile/Carol-Osler/publication/5050393>
- `flow/03_market_context/research/bear_scale_in_support.md`:
  - <https://alchemymarkets.com/education/strategies/turtle-trading-guide/>
  - <https://arxiv.org/abs/2101.07410>
  - <https://brunch.co.kr/@00b68069c88e4c0/117>
  - <https://capital.com/en-int/analysis/the-martingale-approach-and-averaging-down>
  - <https://easylaw.go.kr/CSP/CnpClsMain.laf?popMenu=ov&csmSeq=1701&ccfNo=1&cciNo=2&cnpClsNo=2>
  - <https://en.wikipedia.org/wiki/KOSDAQ>
  - <https://en.wikipedia.org/wiki/KOSPI_200>
  - <https://en.wikipedia.org/wiki/Piotroski_F-score>
  - <https://en.wikipedia.org/wiki/Pivot_point_(technical_analysis>
  - <https://en.wikipedia.org/wiki/Support_and_resistance>
  - <https://en.wikipedia.org/wiki/Volume_analysis>
  - <https://fxopen.com/blog/en/martingale-and-anti-martingale-strategies-in-trading/>
  - <https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf>
  - <https://onlinelibrary.wiley.com/doi/10.1111/0022-1082.00265>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=2312432>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461>
  - <https://quantstrategy.io/blog/pyramiding-strategies-how-to-safely-add-to-winning-trades/>
  - <https://taxsummaries.pwc.com/republic-of-korea/corporate/other-taxes>
  - <https://www.asiae.co.kr/article/2025040315170045038>
  - <https://www.definedge.com/turtle-trading-system/>
  - <https://www.investopedia.com/articles/forex/06/martingale.asp>
  - <https://www.investopedia.com/articles/trading/09/risk-management.asp>
  - <https://www.investopedia.com/terms/a/antimartingale.asp>
  - <https://www.investopedia.com/terms/b/breadth-thrust-indicator.asp>
  - <https://www.investopedia.com/terms/c/chaebol-structure.asp>
  - <https://www.investopedia.com/terms/p/positionsizing.asp>
  - <https://www.investopedia.com/terms/z/zone-of-support.asp>
  - <https://www.investopedia.com/trading/support-and-resistance-basics/>
  - <https://www.investors.com/how-to-invest/when-to-sell-stocks/>
  - <https://www.litefinance.org/blog/for-beginners/trading-strategies/turtle-trading-strategy/>
  - <https://www.mdpi.com/2227-7390/10/20/3888>
  - <https://www.nextrade.co.kr/>
  - <https://www.tradingblox.com/Manuals/UsersGuideHTML/turtlesystem.htm>
  - <https://x.com/JINBA126771>
  - <https://x.com/KyleKim84>
  - <https://x.com/Xgngu12>
  - <https://x.com/byungjun7218>
  - <https://x.com/khyo_oo>
  - <https://x.com/mad_dogdebt>
  - <https://x.com/nakjumon>
  - <https://x.com/simplspark>
- `flow/03_market_context/research/kr_microstructure.md`:
  - <https://arxiv.org/pdf/1805.04728>
  - <https://arxiv.org/pdf/2512.14134>
  - <https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf>
  - <https://ideas.repec.org/a/bla/irvfin/v9y2009i1-2p83-110.html>
  - <https://ideas.repec.org/a/eee/jfinec/v54y1999i2p227-264.html>
  - <https://ideas.repec.org/a/oup/rfinst/v18y2005i3p795-829.html>
  - <https://www.lexology.com/library/detail.aspx?g=b7449ec3-44e7-406a-b2dc-2c67bd37dba3>
  - <https://www.mdpi.com/1911-8074/15/3/105>
  - <https://www.nextrade.co.kr/marketOverview/content.do>
- `flow/03_market_context/research/market_breadth.md`:
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-percent>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-volume-line>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/arms-index-trin>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/high-low-index>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-oscillator>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/mcclellan-summation-index>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/percent-above-moving-average>
  - <https://global.krx.co.kr/contents/GLB/02/0201/0201010100/GLB0201010100.jsp>
  - <https://global.krx.co.kr/contents/GLB/02/0201/0201010301/GLB0201010301.jsp>
  - <https://global.krx.co.kr/contents/GLB/02/0201/0201040301/GLB0201040301.jsp>
  - <https://global.krx.co.kr/contents/GLB/06/0602/0602010201/GLB0602010201T5.jsp>
  - <https://papers.ssrn.com/sol3/papers.cfm?abstract_id=962461>
  - <https://www.investopedia.com/terms/b/breadth-thrust-indicator.asp>
  - <https://www.mcoscillator.com/learning_center/kb/mcclellan_oscillator/Calculating_the_McClellan_Oscillator/>
  - <https://www.walterdeemer.com/bam.htm>
- `flow/03_market_context/research/theme_momentum.md`:
  - <https://apiportal.koreainvestment.com/apiservice-sample>
  - <https://arxiv.org/abs/1211.6517>
  - <https://arxiv.org/pdf/1805.04728>
  - <https://chartschool.stockcharts.com/table-of-contents/chart-analysis/chart-types/relative-rotation-graphs-rrg-charts>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-line>
  - <https://chartschool.stockcharts.com/table-of-contents/market-indicators/advance-decline-volume-percent>
  - <https://corporatefinanceinstitute.com/resources/valuation/herfindahl-hirschman-index-hhi/>
  - <https://data.krx.co.kr/contents/MDC/MAIN/main/index.cmd>
  - <https://data.krx.co.kr/contents/MDC/MDI/mdiLoader/index.cmd?menuId=MDC0201020303>
  - <https://github.com/koreainvestment/open-trading-api>
  - <https://onlinelibrary.wiley.com/doi/abs/10.1111/0022-1082.00146>
  - <https://www.acadian-asset.com/investment-insights/systematic-methods/misplaced-anxiety-a-reassessment-of-crowding-in-systematic-investing>
  - <https://www.aqr.com/Insights/Research/Journal-Article/Do-Industries-Explain-Momentum>
  - <https://www.aqr.com/Insights/Research/Journal-Article/Momentum-Crashes>
  - <https://www.aqr.com/Insights/Research/Journal-Article/Time-Series-Momentum>
  - <https://www.justice.gov/atr/herfindahl-hirschman-index>
  - <https://www.nextrade.co.kr/>
  - <https://www.researchgate.net/publication/388410691_Momentum_and_reversal_effects_in_the_Korean_stock_market>
  - <https://www.sciencedirect.com/science/article/abs/pii/S0275531921000258>
  - <https://www.tandfonline.com/doi/full/10.1080/10293523.2024.2448054>
  - <https://x.com/Goldenapple_7/status/2018673538430115889>
  - <https://x.com/Livermore_LM/status/2063217551472202126>
  - <https://x.com/Livermore_LM/status/2067839024157651439>
  - <https://x.com/Livermore_LM/status/2068133551045071066>
  - <https://x.com/NNN_INV/status/2049769719889305962>
  - <https://x.com/Techni_ssu/status/2068247729273516398>
  - <https://x.com/Trader_Jesse_/status/2051918974909395329>
  - <https://x.com/VanCan146551/status/2054388569343672744>
  - <https://x.com/coin_anywhere_9/status/2068139605120200937>
  - <https://x.com/gunbameeee/status/2009097239432695841>
  - <https://x.com/skjs1357/status/2061731220963402128>
  - <https://x.com/studying_stock/status/2047506361156862104>
  - <https://x.com/trend_tiger_/status/2058217761386672509>
  - <https://x.com/working_00_home/status/2067966952191262999>
