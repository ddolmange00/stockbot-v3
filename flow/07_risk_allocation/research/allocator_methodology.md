# Allocator (포트폴리오 자본 배분) 방법론 자료조사 — flow/07 risk_allocation

> 자료조사: GPT Pro(codex gpt-5.5 xhigh, read-only repo + 외부 원문) 2026-06-21. 핵심 repo 사실은 메인이
> grep 1차 검증(맹신 금지·원칙 A/E). 설계 결정은 `docs/trading_system_skeleton.md`(D·C0-6·CX-3)에 이미
> 상세 — 이 문서는 그 위 방법론 종합 + 구현 우선순위.

## 0. repo 사실관계 (grep 검증 완료)

| 항목 | 사실 |
|---|---|
| 현 사이징 | `v3_trader/position/risk_sizer.py`: `risk_per_trade_pct=1.0`(1R = equity 1%)·`max_position_pct=20.0`(단일 notional cap). ATR/tier stop 기반 단일 종목 qty. **cross-candidate Allocator 없음**(검증). |
| Position | `v3_trader/position/models.py`: `per_share_risk = entry - initial_stop`(1R)·qty_initial/open·raise-only stop·TP1/TP2 R배수. |
| RiskEngine | `v3_trader/risk/risk_engine.py`: 일일손실·누적 DD·max positions·gross exposure를 **per-order hard block**으로 처리(배분자 아님). |
| 단일 자본풀 | 미완성. gross=order_loop private `_compute_gross_exposure`(order_loop.py:1868), `ord_psbl_cash`(주문가능현금) 미배선(`order_records.py:142` dnca_tot_amt=gross deposit만). |
| skeleton 결정 | **D**: Allocator = Risk 앞 별도 cross-candidate 자본배분 층(`ranking → Allocator → Risk → Execution`). **C0-6**: 사이징 앞 read-only 격리(P3/P4)·**read-only cap-dict 생산자**·T7 분해와 분리. **CX-3**: 선결 = `capital_accounting` 순수모듈 추출(Risk·Allocator·report 공유)·buying-power는 ord_psbl_cash probe 전까지 **SHADOW-only**. |
| 재사용 | `risk_metrics.drawdown_throttle`(Bridgewater 1/3 rule)·`slippage.square_root_impact_bps`(sqrt-law)·`market_regime`(trend/vol/composite·label/soft cohort, gate 아님). |

## 1. 방법론 판정 (V3 적용)

| 방법 | 판정 |
|---|---|
| **Fixed-fractional / fixed-R** | **초기 실전 기본값.** 이미 1R 구조·stop 기반 qty 있음 → 가장 강건. Allocator = 그 위에 "포트폴리오 총 R 예산 + 후보별 cap"을 얹음. |
| Kelly / fractional Kelly | **초기 금지·후속 advisory.** 추정오차에 취약(full Kelly 금지). closed-trade cohort 충분히 쌓인 뒤 `≤0.25 Kelly` soft multiplier만. (Kelly 원전·DeMiguel 1/N 강건성) |
| Risk parity / ERC | **개념 채택·full optimizer 보류.** 동일 KR 주식군엔 asset-class risk parity보다 **cluster/sector/theme별 R budget**이 안전. |
| Volatility targeting | **drawdown throttle과 결합해 soft gross/R multiplier.** completed-bar trailing vol만·live 적용은 SHADOW 측정 후. |
| Mean-variance / Markowitz | **초기 live 부적합**(추정오차·covariance inversion·turnover). offline benchmark까지만. |

## 2. 설계 방향 (pure 함수)

```python
allocate_portfolio(
    equity, available_cash,        # ord_psbl_cash 확인 전엔 SHADOW only
    open_positions, open_buy_intents,
    ranked_candidates, candidate_base_sizes,  # RiskSizer 출력 또는 pre-sizing 입력
    market_context, drawdown_state,
    correlation_or_clusters, liquidity_stats,
) -> AllocationPlan   # symbol -> {cap_risk_krw, cap_notional_krw, max_qty, reason_codes, shadow_only}
```
현 `RiskSizer.size_long()`은 내부 fixed `risk_per_trade_pct` → 후속 구현 시 **risk_budget_krw·notional_cap_krw를
외부 주입하는 pure sizing seam** 필요.

## 3. Allocator 핵심 로직

1. **capital_accounting 순수 모듈 신설**(CX-3 선결): held gross·pending BUY notional·tranche reservation·
   cash/deposit/orderable을 한 곳에서. 기존 `_compute_gross_exposure`(order_loop.py:1868)를 공유 substrate로 추출.
2. 총 R 예산: `open_R = Σ qty_open·per_share_risk`, `pending_R`, `reserved_tranche_R` 차감 후 신규 예산.
3. drawdown throttle: Bridgewater 1/3 rule을 hard block 전 **soft 축소**로.
4. 후보 배분: 초기 = ranked top에 **equal-R / passthrough SHADOW**. 측정 전 sector/corr 가중 금지(원칙 G).
5. 상관·쏠림: sector/theme/rolling-corr cluster별 `remaining_R`·`remaining_gross`. KR 소형주 테마 동조성 = 설계상
   중요하나 정량 외부수치 **web-unverified → V3 forward cohort로 측정**.
6. 유동성 cap: `notional/ADV`·spread·sqrt-law slippage로 주문크기 cap. **소형주는 liquidity cap이 alpha score보다 우선.**
7. regime 연동: `bear_calm`=분할매수 기회 label·`bear_panic`=gross/R 축소 label. **hard gate 금지**·multiplier는 SHADOW 후.
8. Tranche 정합: `tranche_plan.py` fixed-1R anti-martingale은 "leg별 새 예산"이 아니라 **한 포지션의 예약 예산**.

## 4. KR 특화

- **T+2 결제**(KRX 공식): 스윙 보유·미체결·미정산 매도대금은 단일 자본풀에서 분리.
- 증권거래세: cost_model 기본값 있으나 2026 세율 공식텍스트 미확정(web-unverified) → live 전 law.go.kr 재검증.
- 소형주: 수익률보다 ADV 참여율·spread·impact 우선 → Allocator cap = liquidity cap > alpha.

## 5. 구현 우선순위 (pure substrate부터·order-path 배선은 attended 게이트)

1. **`capital_accounting` 순수 모듈**: `_compute_gross_exposure` 공유 추출(order-path byte-identity 리팩토링·검수 최상·attended).
2. **`portfolio_allocator.py` pure** dataclass + passthrough/equal-R SHADOW(cap-dict 생산자).
3. entry phase에 `would_allocate` 기록만 연결(SHADOW·주문 qty 불변).
4. sector/theme/correlation substrate(shrinkage covariance 또는 단순 cluster cap).
5. `ord_psbl_cash` probe/parser → buying-power cap SHADOW→real 승격.
6. 충분한 forward verdict 뒤 fractional Kelly·vol targeting·cluster cap 단계 적용.

> ⚠️ **봇 off / order-path 게이트**: ①capital_accounting 추출은 order_loop 리팩토링(byte-identity·attended·
> 검수 최상). ②portfolio_allocator pure는 substrate(테스트 가능)이나 소비자(entry phase) 배선은 SHADOW/attended.
> 초기 임계(1R·throttle·equal-R)는 측정 후 튜닝(원칙 G). Kelly/vol/corr는 forward cohort 누적 후.

## 6. 출처
Markowitz MPT([JSTOR 2975974])·Kelly 원전([Internet Archive bstj35])·추정오차/1-N 강건성([DeMiguel et al. RFS])·
tactical vol regime([Faber SSRN 962461])·covariance shrinkage([scikit-learn])·KRX T+2([KRX Guide PDF]).
⚠️ KR 소형주 테마 상관 정량수치·2026 증권거래세 공식텍스트 = web-unverified → forward 측정·law.go.kr 재검증.
