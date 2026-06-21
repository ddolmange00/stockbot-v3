# flow/07 would_allocate SHADOW 배선 구현계획 (Allocator 라이브화 ③·order-path·attended)

> Allocator pure substrate(자료조사·portfolio_allocator·liquidity·통합·capital_accounting) **완결** → ③ entry
> phase에 allocate_portfolio SHADOW 배선(would_allocate 기록·주문 qty 무변경). **order-path·attended·검수 최상·
> 봇 가동(SHADOW 측정) 단계** — skeleton "order-path 배선은 SHADOW 데이터 후·attended". 봇 off선 이 plan만(구현은
> 대표님 봇 가동 결정/attended 세션). [[research/allocator_methodology.md]] §5 우선순위 ③.

## 현황 (grep 확정, 2026-06-21)
- entry phase: order_tick 이 ranked candidates 순회 → 각 `_evaluate_and_submit_entry`(order_loop.py:1860).
- sizer: `RiskSizer.size_long`(v3_trader/position/risk_sizer.py) — fixed-R per_share_risk·notional·qty.
  candidate_risks `(symbol, base_risk_krw, base_notional_krw)` 출처.
- gross: `compute_gross_exposure`(capital_accounting, 추출 완료 `cc3e64c`) → committed gross.
- equity: `account_equity`(order_loop:1823). drawdown: `cumulative_drawdown_pct`(음수 변환→signed_drawdown_frac).
- risk_engine: RiskEngine gross hard-block(cap) — Allocator 와 별개(Risk=차단·Allocator=배분).

## 배선 (SHADOW·주문 qty 무변경 — counterfactual 측정만)
1. order_tick entry phase 시작(ranked 순회 **전**): ranked candidates → 각 `sizer.size_long` → `candidate_risks`
   리스트(ranked 순서).
2. `open_risk_krw` = Σ(managed position qty·per_share_risk). `equity_krw` = account_equity.
   `signed_drawdown_frac` = -(cumulative_drawdown_pct/100). `liquidity_stats` = {symbol: ADV_krw}(turnover 데이터).
3. `allocate_portfolio(candidate_risks, equity_krw=…, open_risk_krw=…, signed_drawdown_frac=…,
   liquidity_stats=…)` → `AllocationPlan`(cap-dict).
4. **would_allocate 기록**: OrderTickReport 에 `allocation_plan`(plan.to_dict) 필드 추가 — SHADOW. 각 candidate
   의 allocator cap vs 실제 sizer notional 비교를 provenance/report 로 박제(forward 측정 = "Allocator cap이
   실제 진입 대비 얼마나 제약했나·그 제약이 net R 을 개선했나").

## 불변식 (SHADOW·byte-identity)
- **주문 qty·진입 결정 절대 무변경**(would_allocate = 기록·counterfactual). RiskEngine gross hard-block 무변경.
- allocate_portfolio 는 pure(order_loop 무접촉 검증됨). 배선 = report 필드 추가 + 순회 전 1회 호출만.
- 봇 가동 후 SHADOW 측정(would_allocate cap vs 실제 fill) 누적 → forward edge(measure-then-weight·원칙 G) →
  라이브 cap 승격은 별 슬라이스(attended·forward 통과 후).

## 검수단 (order-path 최상 — internal_review §3)
- 전체 baseline + `/codex-safety`(order-path·**주문 경로 무변경 byte-identity** 검증) + ultracode Workflow
  deep-review(order-path 6렌즈) + git diff(주문 qty/RiskEngine 무변경 실증). attended·봇 가동 SHADOW 단계.

## 구현 순서 (봇 가동/attended 세션)
1. candidate_risks 추출(sizer.size_long·ranked) + open_risk/equity/drawdown/liquidity 집계 헬퍼.
2. allocate_portfolio 호출(순회 전 1회) + OrderTickReport.allocation_plan SHADOW 필드.
3. 주문 qty/진입 무변경 검증(byte-identity) → /codex-safety + Workflow.
4. SHADOW 측정 누적 → forward edge → 라이브 cap 승격(별 슬라이스·forward 통과 후).
