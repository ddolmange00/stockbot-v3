# us_flow/shared — 완료 시스템 설명 (U1 · 2026-07-12)

> 커널 확장 3종 + us_trade 골격. 검수 = quant-reviewer **MERGE-OK**(S0~S2 0·latent 4건 → plan.md §3-b
> 귀속). verdict = `self-reviewed, no cross-model`(커널/측정-측 — Grok 예약 비해당). 코드가 SSOT.

## 엔진 표

| 엔진 | 뭘 하나 | 원리·근거 | 구현 세부 | 위치 |
|---|---|---|---|---|
| **us_session** | ET 앵커 세션 phase 분류(PRE 04:00·REGULAR 09:30~16:00·AFTER ~20:00)·단축장(13:00)·최근 완료 거래일 판정 | 거래소 스케줄 1차출처(research Ⅱ)·DST는 zoneinfo 위임(하드코딩 0)·KR market_session 순수 규약 동형(캘린더는 주입·naive ValueError) | `UsSessionPhase` 4상·`us_session_phase(now,*,is_trading_day,early_close)`·`latest_completed_us_session(…,early_close_days)` — 완료 = 정규 마감(16:00/13:00) 경과·애프터는 일봉 미재개(look-ahead 차단) | `trade/shared/us_session.py` |
| **us_tick** | $ 가격을 Rule 612 격자로 정렬(≥$1→$0.01·<$1→$0.0001) | 17 CFR 242.612 — 서브페니 주문은 거래소가 거부하므로 제출 전 자체 라운딩. $0.005 개정 = 2027-11 재연장·분기 미구현(원칙 A) | kr_tick 동형 3함수·float 반환·`Decimal(str(price))` 정확 산술(150.03류 FP 미끄러짐 검수 probe 0)·밴드 경계 $1.00 = 양 그리드 공배수 | `trade/shared/utils/us_tick.py` |
| **UsCostModel** | US 왕복 비용 SSOT(shadow 체결·측정 공용) | KIS 수수료 0.25%·SEC fee 0.00206%(매도·2026-04-04)·TAF $0.000195/주 cap $9.79(매도·2026-01-01) — 전부 1차출처(research Ⅱ)·TAF 전가 미확정은 보수 포함 | frozen dataclass + `round_trip_pct(*,price,…)`(TAF per-share→% 환산·cap 무시 = 보수 1차근사)·`realized_costs_usd`(cap 반영·분할매도 비선형 정직 주석)·`realized_net_usd`(slippage 체결가 내재화 — KR 규약 동형)·**price 필수라 KrCostModel drop-in 아님**(U4 Protocol 통일) | `trade/shared/quant/us_cost_model.py` |
| **us_trade 골격** | US 실행 계층 패키지(8계층 미러)·`data/us/` 4계층 루트 상수 | KR trade 코어와 상호 import 0(plan §0)·paths는 이원화 아닌 루트 파라미터화(shared 리졸버의 dir-override 소비) | 빈 `__init__` 9개(KR 관행)+`us_trade/paths.py` US_DATA_* 상수 5종 | `us_trade/` |
| **경계 가드** | us_trade → KR 코어 9계층·surface·dashboard·**kr_tick·cost_model(KR 전용 커널)** import 기계 차단 | $가 원 격자/증권거래세로 침묵 오염되는 함정(research Ⅰ 함정 2·3) 원천 차단 | AST 정적 스캔·from-parent import 홀 폐쇄(검수 반영 — KR 가드보다 강함)·비-vacuous 가드 | `tests/unit/test_us_layer_boundary.py` |

재사용 확정(신규 0): `MARKET_TIMEZONES["US"]`·`market_trading_date(market)`·`Market` enum(NASDAQ/NYSE/AMEX)·
`KNOWN_MARKETS`·`TradingDayCalendar` Protocol. 현행화: pyproject ruff src(stale 5종 제거+us_trade)·
Makefile lint/fmt·CLAUDE §4 명령.

## 검증 (완료 게이트 증거)

- 전체 `pytest tests/ -q` = **10,132 수집·실패 0·skip 2·exit 0** (신규 91 포함).
- `ruff check trade/ us_trade/ surface/ dashboard/ tests/ scripts/` = **All checks passed**.
- KR 커널(market_session·kr_tick·cost_model·paths.py) **diff 0**(검수 git-diff 실증 — 순수 additive).

## 잔여/미해결

- plan.md §3-b(U1 잔여 4건): CostModel Protocol(U4)·early_close 소스(U2 선결)·경매 phase(U5)·KR 가드
  홀(flow_V2/BACKLOG). 요율 UNCERTAIN(전가 반올림·TAF 전가·서브페니 창구 처리)은 research Ⅱ → U5 probe.
