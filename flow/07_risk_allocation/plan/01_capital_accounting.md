# flow/07 capital_accounting 추출 구현계획 (CX-3 선결·order-path byte-identity)

> skeleton CX-3: Allocator 선결 = `capital_accounting` 순수모듈 추출(Risk·Allocator·report 공유 gross SSOT).
> 자료조사 = research/allocator_methodology.md §3-1. **order-path(order_loop=라이브 주문경로) byte-identity
> 리팩토링 — 검수 최상·신선 집중 세션·attended. 긴 세션 중 압축 시 byte-identity 깨질 위험 → 별 세션.**

## 현황 (grep 확정, 2026-06-21)
- `_compute_gross_exposure`(order_loop.py:1868) — holdings·external·open_buys·snapshots·last_price →
  GrossExposure(gross_krw·priced_fully). per-symbol MAX(held vs open-BUY), fallback 우선순위
  snap>last_price>current_price(prpr)>avg_price. RG-M2 Codex /codex-safety 하드닝 이력 다수(주석에 박힘).
- `GrossExposure`(order_loop.py:1856) — order_loop 내부 전용(1874 반환·1944 생성). 다른 v3_trader 미사용.
- 호출부 **2곳**: order_loop.py:2913, 2961.
- 의존 타입: `Holding`(common/kis/order_records:65)·`OpenBuyIntent`(v3_trader/position_store:111)·
  `PriceSnapshot`(v3_trader/feed/models:18) → **v3_trader 타입 의존이라 capital_accounting는 v3_trader 내부**
  (common 불가·단방향 규칙). `external: frozenset[str]`은 primitive.
- risk_engine: `max_gross_exposure_pct`·`_chk_gross_exposure`(risk_engine.py:272) — gross **값(krw)을 param**으로
  받아 check만(계산 안 함). 공유 SSOT 추출 시 Risk/Allocator/report 가 같은 계산기를 쓰게 되어 드리프트 차단.

## 추출 (byte-identity·코드 이동·로직 0 변경)
1. **`v3_trader/runtime/capital_accounting.py`(신규)**: `GrossExposure`(이동) + `compute_gross_exposure`
   (=`_compute_gross_exposure` 이동, docstring/로직 **verbatim — sed 로 원본 추출, 추정 재작성 금지·원칙 A**).
   의존 import: Holding·OpenBuyIntent·PriceSnapshot.
2. **order_loop**: `_compute_gross_exposure`·`GrossExposure` 정의 제거 → `from v3_trader.runtime.capital_accounting
   import GrossExposure, compute_gross_exposure`. 호출부 2곳(2913·2961)을 `compute_gross_exposure(...)`로(인자 동일).
3. (후속·선택) Allocator(portfolio_allocator open_risk_krw/gross)·report 가 같은 계산기 소비 — 현재 order_loop만.

## 불변식 (byte-identity 핀 — 필수)
- compute_gross_exposure 반환(gross_krw·priced_fully)·per-symbol MAX·fallback 우선순위 **완전 동일**.
- order_loop 호출부 결과 동일 → OrderTickReport.gross_exposure_krw·RiskEngine gross hard-block 동일.
- 순환 의존 0(capital_accounting → Holding/OpenBuyIntent/PriceSnapshot, order_loop → capital_accounting 단방향).

## 검수단 (order-path 최상 — internal_review §3 order-path)
- 전체 baseline 회귀 0 + **`/codex-safety`(Codex gold·모델-독립)** + **ultracode Workflow deep-review(order-path
  6렌즈: money-loss·동시성/재시작/부분체결·stop/kill·contract-lie·coverage·boundary)** + git diff byte-identity
  (Codex가 HEAD 원본 vs 현재를 동일 입력으로 직접 실행 비교 — 04 분해 패턴). 봇 off·동작불변·attended.

## 구현 순서 (다음 신선 세션)
1. `sed`로 GrossExposure(1856-)·_compute_gross_exposure(1868-1944) 원본 추출 → capital_accounting.py(verbatim).
2. order_loop import 추가 + 두 정의 제거 + 호출부 2곳 교체.
3. baseline + /codex-safety + Workflow(order-path) + byte-identity 직접실행 대조 → 커밋.
