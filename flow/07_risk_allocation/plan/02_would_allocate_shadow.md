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

## 통합 제약 (order_loop entry-path 실제 — Codex 감사 thread 019ee9c1·전건 실코드 검증)
> ⚠️ entry sizing은 후보 전체가 아니라 `_evaluate_and_submit_entry`(:1860) **내부에서 per-candidate**
> (tier→activation→watcher→invalidation→entry_px→size_long) 호출되고, 제출은 **순차**(각 BUY가 gross 변경).
> 아래 6 제약 없이 plan 그대로 넣으면 위험.
1. **candidate_risks scope + 실현 risk (HIGH)**: ranked **전체 upfront sizing**은 entry_px/support_floor/tier가
   live path(:1929/1952/1991)에서 확정돼 불가/중복 → **dedup+non-expired+polled+priced+동일 watcher entry_px**
   범위만 shadow size, 불가 후보는 `not_evaluable:<reason>` 기록. base_risk_krw=**`sizing.qty*sizing.per_share_risk`**
   (실현 risk·entry_decider.py:180 동일), `risk_amount_krw`(예산) 아님(floor/cap으로 과대).
2. **fail-soft (HIGH)**: `allocate_portfolio`는 bad input/dup/liquidity에 **ValueError throw**(portfolio_allocator.py:99
   등). entry phase **local catch 없음**(order_loop:3140→supervisor restart). SHADOW 전체를 `try/except Exception`→
   `allocation_plan=None`·`allocation_error=<reason>`(honest-None). 관측 실패가 주문 tick을 죽이면 안 됨.
3. **SHADOW 불변(LOW·제약시)**: allocator output은 **OrderTickReport에만**(report-only). `_evaluate_and_submit_entry`/
   RiskEngine/EntryDecider/ledger/committed_open/제출 qty에 **절대 전달 금지**.
4. **start-of-tick counterfactual 라벨 (MEDIUM)**: live gross는 후보마다 재계산(same-tick open_buys 포함, :2823/2848).
   SHADOW cap은 entry-phase 시작 스냅샷 기준 → `gross_start_krw`·`open_risk_start_krw`·`candidate_scope`·
   `computed_before_sequential_submissions=true` 스탬프. "RiskEngine이 했어야 할 것" 아님(batch counterfactual).
5. **open_risk 완전성 (MEDIUM)**: open_risk = managed positions **AND `ledger.open_buys`**(in-flight BUY intent·
   :2162)·동일심볼 partial은 `max(managed, open_buy)`(double-count 차단). allocator doc(portfolio_allocator.py:95
   "보유/주문중")과 정합. commit/stop/qty 결손/non-finite → allocation unavailable(날조 금지).
6. **equity/drawdown 재사용 (LOW-MED)**: entry-phase **이미 계산된** account_equity·cumulative_drawdown_pct
   재사용(:2039·재계산 금지). `equity_source_stale`면 `allocation_plan=None`/`equity_stale` 상태(정상 cap 아님).

## 검수단 (order-path 최상 — internal_review §3)
- 전체 baseline + `/codex-safety`(order-path·**주문 경로 무변경 byte-identity** 검증) + ultracode Workflow
  deep-review(order-path 6렌즈) + git diff(주문 qty/RiskEngine 무변경 실증) + **위 통합 제약 6건 체크**. attended·봇 가동 SHADOW 단계.

## 구현 순서 (봇 가동/attended 세션 — **통합 제약 6건 준수**)
1. candidate_risks 추출(**scope-limited** sizer.size_long·실현 risk=qty·per_share_risk §1) + open_risk(managed
   **+open_buys** §5)/equity·drawdown(재사용 §6)/liquidity 집계 헬퍼.
2. allocate_portfolio 호출(순회 전 1회·**try/except fail-soft** §2) + OrderTickReport.allocation_plan SHADOW 필드
   (report-only §3·counterfactual 라벨+basis 스탬프 §4).
3. 주문 qty/진입 무변경 검증(byte-identity) → /codex-safety + Workflow + 제약 6건 체크.
4. SHADOW 측정 누적 → forward edge → 라이브 cap 승격(별 슬라이스·forward 통과 후).
