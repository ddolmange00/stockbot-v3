# flow/07 risk_allocation — research (Allocator 방법론·근거)

> 자료조사: GPT Pro(codex gpt-5.5 xhigh·read-only repo + 외부 원문) 2026-06-21. repo 사실은 메인이 grep
> 1차 검증(맹신 금지·원칙 A/E). ⛔Codex 중단 후 = 자체 스택. 설계 결정 D/C0-6/CX-3 = 구
> `docs/trading_system_skeleton.md`. 구 `research/allocator_methodology.md` 흡수(2026-07-05 재편).

## 0. repo 사실관계 (grep 검증)
| 항목 | 사실 |
|---|---|
| 현 사이징 | `engine/risk/risk_sizer.py`: `risk_per_trade_pct=1.0`(1R=equity 1%)·`max_position_pct=20.0`(단일 notional cap)·ATR/tier stop 기반 단일 종목 qty. cross-candidate Allocator 없음. |
| Position | `per_share_risk = entry - initial_stop`(1R)·qty_initial/open·raise-only stop·TP1/TP2 R배수. |
| RiskEngine | 일일손실·누적 DD·max positions·gross exposure를 **per-order hard block**으로 처리(배분자 아님). |
| 단일 자본풀 | gross=`compute_gross_exposure`(engine/risk/capital_accounting·추출본)·`ord_psbl_cash` 미배선(dnca_tot_amt=gross deposit만). |
| skeleton 결정 | **D**: Allocator = Risk 앞 cross-candidate 층. **C0-6**: 사이징 앞 read-only cap-dict 생산자. **CX-3**: 선결 = capital_accounting 순수모듈 추출·buying-power는 ord_psbl_cash probe 전까지 SHADOW-only. |
| 재사용 | `risk_metrics.drawdown_throttle`(Bridgewater 1/3)·`slippage.square_root_impact_bps`(sqrt-law)·`market_regime`(label/soft cohort·gate 아님). |

## 1. 방법론 판정 (V3 적용)
| 방법 | 판정 |
|---|---|
| Fixed-fractional / fixed-R | **초기 실전 기본값** — 이미 1R 구조·stop 기반 qty. Allocator = 그 위에 "총 R 예산 + 후보별 cap". |
| Kelly / fractional Kelly | 초기 금지·후속 advisory. closed-trade cohort 후 `≤0.25 Kelly` soft multiplier만(추정오차 취약·full Kelly 금지). |
| Risk parity / ERC | 개념 채택·full optimizer 보류. KR 주식군엔 cluster/sector/theme별 R budget이 안전. |
| Volatility targeting | drawdown throttle 결합 soft gross/R multiplier. completed-bar trailing vol만·live는 SHADOW 후. |
| Mean-variance / Markowitz | 초기 live 부적합(추정오차·covariance inversion·turnover). offline benchmark까지만. |

## 2. Allocator 핵심 로직
1. **capital_accounting 순수모듈**(CX-3 선결·완료): held gross·pending BUY notional·tranche reservation을 한 곳.
2. **총 R 예산**: `open_R=Σ qty_open·per_share_risk`·pending_R·reserved_tranche_R 차감 후 신규 예산.
3. **drawdown throttle**: Bridgewater 1/3 rule을 hard block 전 soft 축소로.
4. **후보 배분**: 초기 = ranked top에 equal-R / passthrough SHADOW(측정 전 sector/corr 가중 금지·원칙 G).
5. **상관·쏠림**: sector/theme/rolling-corr cluster별 remaining_R·remaining_gross. KR 소형주 테마 동조성 =
   정량 외부수치 web-unverified → V3 forward cohort로 측정.
6. **유동성 cap**: notional/ADV·spread·sqrt-law slippage로 주문크기 cap. 소형주는 liquidity cap > alpha score.
7. **regime 연동**: bear_calm=분할매수 label·bear_panic=gross/R 축소 label(hard gate 금지·multiplier는 SHADOW 후).
8. **Tranche 정합**: fixed-1R anti-martingale은 "leg별 새 예산"이 아니라 한 포지션의 예약 예산.

## 3. 설계 시그니처 (pure)
```python
allocate_portfolio(*, equity_krw, open_risk_krw, candidate_risks[(symbol, base_risk, base_notional) ranked],
    signed_drawdown_frac, liquidity_stats) -> AllocationPlan  # symbol -> AllocationCap(cap_risk·cap_notional·reason_codes·shadow_only)
```
현 `RiskSizer.size_long()`은 내부 fixed risk_per_trade_pct → 후속 = risk_budget_krw·notional_cap_krw를 외부 주입하는 pure sizing seam 필요.

## 4. KR 특화
- **T+2 결제**(KRX 공식): 스윙 보유·미체결·미정산 매도대금은 단일 자본풀에서 분리.
- 증권거래세: cost_model 기본값 있으나 2026 세율 공식텍스트 미확정(web-unverified) → live 전 law.go.kr 재검증.
- 소형주: 수익률보다 ADV 참여율·spread·impact 우선 → Allocator cap = liquidity cap > alpha.

## 5. 구현 우선순위 (pure substrate부터·order-path 배선은 attended 게이트)
1. capital_accounting 순수모듈(order-path byte-identity 리팩토링·검수 최상·attended) — ✅ 완료.
2. portfolio_allocator.py pure + passthrough/equal-R SHADOW(cap-dict 생산자) — ✅ 완료.
3. entry phase `would_allocate` 기록만 연결(SHADOW·주문 qty 불변) — ◻ attended·봇 가동(plan.md 통합제약 6건).
4. sector/theme/correlation substrate(shrinkage covariance 또는 단순 cluster cap).
5. ord_psbl_cash probe/parser → buying-power cap SHADOW→real 승격.
6. forward verdict 후 fractional Kelly·vol targeting·cluster cap.

> ⚠️ 봇 off / order-path 게이트: capital_accounting 추출·portfolio_allocator pure는 substrate(테스트 가능)이나
> 소비자(entry phase) 배선은 SHADOW/attended. 초기 임계(1R·throttle·equal-R)는 측정 후 튜닝(원칙 G).

## 6. 출처 URL
Markowitz MPT(JSTOR 2975974)·Kelly 원전(Internet Archive bstj35)·추정오차/1-N 강건성(DeMiguel et al. RFS)·
tactical vol regime(Faber SSRN 962461)·covariance shrinkage(scikit-learn)·KRX T+2(KRX Guide PDF).
⚠️ KR 소형주 테마 상관 정량수치·2026 증권거래세 공식텍스트 = web-unverified → forward 측정·law.go.kr 재검증.
