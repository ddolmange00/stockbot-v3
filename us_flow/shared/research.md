# us_flow/shared — U1 자료조사 (커널 확장 3종 + us_trade 골격)

> 상속: `us_flow/research.md`(§7 KIS API·§11 postmortem·§13 probe). 이 파일 = U1 특화 사실만.
> Ⅰ = 내부 커널 실사(researcher 2026-07-12·file:line 실증). Ⅱ = 외부 1차출처(요율·틱·캘린더).

---

## Ⅰ. 내부 커널 계약 실사 — 재사용 vs 신설 판정

| 계약 | file:line | U1 조치 | 근거 |
|---|---|---|---|
| `MARKET_TIMEZONES["US"]` | time_utils.py:18-21 | **재사용** | US 엔트리 실재(America/New_York) |
| `market_trading_date(market)` | time_utils.py:43 | **재사용** | market-generic — US 즉동작 |
| `Market` enum(NASDAQ/NYSE/AMEX) | trade_journal.py:48-50 | **재사용** | additive 완료·테스트 존재 |
| `KNOWN_MARKETS "US"` | run_context.py:47 | **재사용** | 검증 통과 |
| `TradingDayCalendar` Protocol | market_session.py:36-44 | **재사용**(US 구현체 별개) | `is_open_day(yyyymmdd)->bool\|None` seam |
| `trade/shared/paths.py` | 전체 | **무접촉** | 리졸버가 root-override 파라미터 기지원 — US 상수는 us_trade 소유 |
| `market_session.py`(KR) | 전체 | **신설**(`us_session.py`) | KRX/NXT 하드코딩·market seam 0. 한 파일 합치면 10+ 소비처 회귀 위험(§3-J 분리) |
| `kr_tick.py` | 전체 | **신설**(`us_tick.py`) | KR 원 밴드표·int 반환. 소비처 7곳 전부 KR 직호출 |
| `KrCostModel` | cost_model.py:32-84 | **신설**(`us_cost_model.py`) | 증권거래세(KRW·SELL) 산식 하드코딩·base Protocol 부재 |
| `test_layer_boundary.py` | 전체 | **신규 가드**(`test_us_layer_boundary.py`) | `trade/shared` 루트 하드코딩 — us_trade 미커버 사각 |
| pyproject ruff `src` | pyproject.toml:57 | `us_trade` 추가 + stale 3종(engine·v3_discord·v3_trader) 정리 | isort 정합·§3-J |

세부 형상(구현 계약에 그대로 인용):
- **kr_tick 공개면**: `kr_tick_size(price)->int` · `round_to_kr_tick(price, direction="nearest")->int` ·
  `is_kr_tick_aligned(price)->bool` — us_tick은 동형 3함수·**float 반환**($ 소수)로 미러.
- **KrCostModel 공개면**: frozen dataclass(commission_rate_pct=0.015·tax_rate_pct=0.20 SELL·slippage_bps=5.0)
  + `slippage_pct()` · `round_trip_pct(*, market_entry, market_exit)` + 자유함수 `realized_costs_krw`/
  `realized_net_krw`. UsCostModel은 동형 공개면으로 신설하되 **호환은 부분적**(검수 정직화: slippage_pct만
  duck-호환·round_trip_pct는 TAF per-share라 price 키워드 필수 = drop-in 아님) — 공통 Protocol 추출은
  U4(KR shadow 스택에 주입하는 시점)로 이월.
- **holiday_calendar**: `KrTradingCalendar`(kis/holiday_calendar.py:58)는 KIS CTCA0903R 기반·소비처가
  concrete 클래스명 직참조. US 캘린더는 Protocol 경유 주입 설계(구현은 U2 — U1은 정적 2026 표 아님·범위 밖).

### 함정 (latent coupling — 착수 시점 처리 판정)

1. **MARKETS 3원화**: `run_context.KNOWN_MARKETS{KR,US}` vs `candidate_schema.MARKETS{US,KR,CRYPTO}` vs
   `main.parse_markets`(후자 소비). → U1 범위 밖(코드 무접촉)·**us_trade는 candidate_schema.MARKETS를 SSOT로
   소비**(계약 계층이 소유). plan.md에 등재.
2. **kr_tick 오용 위험**: us_trade가 실수로 `round_to_kr_tick`을 import하면 $가 원 밴드표로 침묵 라운딩(int).
   → **us_trade 경계 테스트에 kr_tick import 금지 규칙 포함**(기계 강제).
3. **CostModel base 부재**: shadow_lifecycle 주입 seam(:369)이 `KrCostModel|None` annotation. → U4에서
   Protocol 추출(위 판정). U1은 duck-호환만 보장.
4. **경계 가드 공백**: 신규 top-level 패키지는 기존 AST 가드 미커버. → U1에서 `test_us_layer_boundary.py`
   동반 신설(us_trade → trade.{observe..infra}·surface import 금지 + kr_tick/KrCostModel/market_session
   KR 전용 심볼 금지).

---

## Ⅱ. 외부 1차출처 사실 (요율·틱·캘린더 — 조사 2026-07-12)

### 구현 확정값 (전부 CONFIRMED — 1차출처 + 다출처 교차)

| 상수 | 값 | 발효 | 출처 |
|---|---|---|---|
| SEC Section 31 fee(**매도만**) | $20.60/백만 = **0.00206%** of 매도대금 | 2026-04-04(trade date) | SEC Fee Rate Advisory FY2026·Federal Register 2026-04233·FINRA Info Notice 3/17/26(원문 인용)·KIS 공식 페이지 "매도 시 0.00206%" 일치 |
| FINRA TAF(**매도만**) | **$0.000195/주**·per-trade 상한 **$9.79** | 2026-01-01 | FINRA SR-FINRA-2024-019 fee schedule(원문: 2025=$0.000166/$8.30→2026 인상)·SEC 34-101696 |
| 틱 ≥$1.00 | **$0.01** | 현행(최소 2027-11 첫 영업일까지) | 17 CFR 242.612 |
| 틱 <$1.00 | **$0.0001** | 현행 | 동상 |
| **$0.005 틱 분기** | **구현 불필요** | 컴플라이언스 2027-11로 재연장(2026-06-11 Atkins 성명·34-105656) + 612 자체 재검토 지시 → 폐기 가능성 실재 | SEC exemptive order |
| KIS 미국 위탁수수료(온라인) | **0.25%** (최소수수료 없음·오프라인 0.50%) | 현행 | truefriend.com 공식 수수료 페이지 직접 확인 |
| 2026 전일 휴장 | 10일: 01-01·01-19·02-16·04-03·05-25·06-19·**07-03**·09-07·11-26·12-25 | — | NYSE/ICE 공식 |
| 2026 단축장(13:00 ET) | **11-27·12-24 2일뿐**(07-03은 단축 아닌 **전일 휴장** — 7/4=토 관측) | — | NYSE·StockTitan·당일 기사 교차 |
| DST | 2026: 03-08~11-01 · 2027: 03-14~11-07 | 법정규칙(3월 2째 일~11월 1째 일) | zoneinfo가 자동 처리 — 코드 하드코딩 금지 |

- TAF는 규정상 **집계 부과·반올림 규칙 없음**(FINRA FAQ 원문) — 브로커 전가는 브로커 소관.
- Rule 612는 ≥$1 종목의 서브페니 주문 **display/rank/accept 자체를 금지** → 제출 전 자체 라운딩 필수.
  라운딩 방향은 규정 아닌 설계 선택(매수=내림·매도=올림 보수).

### UNCERTAIN 잔여 (→ 귀속)

1. SEC fee 고객 전가 반올림 방향(규정 없음·KIS 정산 관행 미확인) → **실거래 전환 probe ①②에 병합**(plan.md §3 U5 게이트). 코드 기본 = 소수점 유지(집계 감산)·정산 대조 시 확정.
2. KIS의 TAF 고객 전가 여부(공식 페이지 SEC fee만 명시) → 동상 probe 병합. **비용모델엔 보수적으로 포함**(과대비용 = 안전 방향).
3. KIS 주문 창구 서브페니 처리(거부 vs 자동 라운딩) → U5 실주문 probe. 자체 라운딩 후 제출이 안전(설계 확정).
4. TAF 2027+ 단계 인상 값 → 2027 갱신 시 재조사(요율은 env 노출로 무배포 갱신 가능).
