# stockbot/portfolio — 자본곡선(측정)·토스 계좌 원장 판독 (잔존)

장부·자본 회계·리밸런스·편입 job·국면 플랜·US 현금 장부의 정본은 Rust(`stock-position`·`stock-host` 러너,
토스 계좌는 `stock-broker-view` 의 `toss_account.sqlite`)다. Python 의 core/US core 리밸런스·자본 회계·
리밸런스 제안·편입 job·국면 플랜·수동/외부 보유 주석·US 현금 장부·US 포트폴리오는 구 러너·구 데스크(9101)와
함께 STR-25 에서 삭제됐다(`core_rebalance`·`us_core_rebalance`·`us_cash_ledger` 는 `RETIRED_MODULES` 등재).

## 1. 남은 모듈

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `equity_curve.py` | `load_equity_curve()`·`EquityCurveLedger`·`reconcile_realized_totals()`·`journal_realized_net_total()` | `learning.measurement.weekly_review`(명목자본 `equity_base_krw` 판독) |
| `toss_account_ledger.py` | `build_capital_view()`·`load_entry_reviews()`·`summarize_pnl_windows()` 등 STR-1 자본 판독 | `learning.measurement.weekly_review`(주간 회고 자본 절) |

## 2. 계약

- **주문 능력 0**. 두 모듈은 판독·측정용이다.
- 자본곡선 경로는 `mode` 키워드를 요구한다(`equity_curve_path(..., mode=)`) — shadow/live 원장이 섞이지 않는다.
- 구 자본곡선 원장의 생산자(구 러너)는 컷오버 뒤 없다 — 주간 회고는 마지막 기록을 읽는다(STR-8 원천 교체는 별도).

## 3. 테스트

`tests/unit/` — `test_equity_curve.py`·`test_toss_account_ledger.py`·`test_capital_ledger.py`.

관련 문서: `../../ARCHITECTURE.md` §4·§6 · `../../STRATEGY.md` §1.
