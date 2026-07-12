# us_flow/shared — U1 구현 계약 (커널 확장 3종 + us_trade 골격)

> 입력 = `research.md`(Ⅰ 내부 판정표·Ⅱ 확정값). 전부 **가산 신설**(KR 커널 무접촉 — 예외: pyproject/Makefile 현행화).
> 검증 = `.venv/bin/pytest tests/ -q` 전체 PASS · `make lint`(us_trade 포함) 0.

## 파일별 계약

| # | 파일 | 계약 |
|---|---|---|
| 1 | `trade/shared/us_session.py` **신설** | market_session.py 동형 순수 모듈(ET 앵커). `ET=ZoneInfo("America/New_York")` 공개(DST=zoneinfo 자동·하드코딩 금지)·세션 경계 상수(ET): 프리 04:00·정규 09:30~16:00·애프터 ~20:00·단축장 마감 13:00. `UsSessionPhase` StrEnum(PRE/REGULAR/AFTER/CLOSED)·`us_session_phase(now,*,is_trading_day,early_close=False)`(tz-aware 강제=naive ValueError·비거래일=CLOSED·early_close=정규 13:00 마감+애프터 시작 13:00)·`latest_completed_us_session(now,trading_days,*,early_close_days=frozenset())`(완료 기준=정규 마감). `TradingDayCalendar` Protocol은 market_session에서 **재사용**(휴장 캘린더 구현체는 U2) |
| 2 | `trade/shared/utils/us_tick.py` **신설** | kr_tick 동형 3함수·**float 반환**($). 밴드 2단: ≥$1.00→$0.01·<$1.00→$0.0001(연구 Ⅱ — $0.005 분기 없음). FP 오차 차단 = 정수 스케일 산술(cents/서브페니 단위 반올림 후 복원). `us_tick_size(price)->float`·`round_to_us_tick(price,direction)->float`(down/up/nearest half-up·price≤0/비유한 ValueError)·`is_us_tick_aligned(price)->bool`. 경계 $1.00은 양 밴드 공배수(0.01=100×0.0001)=경계 라운딩 항상 유효 |
| 3 | `trade/shared/quant/us_cost_model.py` **신설** | `UsCostModel` frozen dataclass(KrCostModel 동형 검증·slippage_pct만 duck-호환 — round_trip_pct는 price 필수라 drop-in 아님·U4 Protocol 통일): `commission_rate_pct=0.25`(KIS 온라인)·`sec_fee_rate_pct=0.00206`(SELL만)·`taf_per_share_usd=0.000195`(SELL만)·`taf_cap_per_trade_usd=9.79`·`slippage_bps=5.0`(KR 동형 to-be-tuned prior·limit-only 설계라 진입측 보통 0). `round_trip_pct(*,price,market_entry=False,market_exit=True)` — TAF는 per-share라 **price 필수**(pct 환산=taf/price×100·cap 무시=보수 1차근사 명시). 자유함수 `realized_costs_usd(entry,exit,qty,model)->(commission,sec_fee,taf)`(taf=min(qty×rate,cap)·sec=rate%×매도대금)·`realized_net_usd`(slippage는 체결가 내재화 — KR 규약 동형). 요율 전부 env 아님(모델 default) — 소비 시점(U4) env prior 노출 재론 |
| 4 | `us_trade/` 골격 **신설** | `us_trade/__init__.py` + 8계층(observe·strategy·entry·risk·execute·manage·learn·infra) 빈 `__init__.py`(KR 관행) + `us_trade/paths.py`(`US_DATA_ROOT="data/us"`·4계층 상수 state/ledger/learning/observe — trade/shared/paths.py 리졸버의 dir-override 파라미터로 소비하는 규약 docstring) |
| 5 | `tests/unit/test_us_layer_boundary.py` **신설** | AST 가드(test_layer_boundary 동형): us_trade → ①trade 코어 9계층 import 금지 ②surface·dashboard 금지 ③**KR 전용 심볼 금지**(`trade.shared.utils.kr_tick`·`trade.shared.quant.cost_model` — $가 원 격자/세금으로 침묵 오염되는 함정 차단) ④비-vacuous 가드. trade/shared·기타 trade.shared.* 는 허용(커널 소비 = 설계) |
| 6 | 단위 테스트 3종 **신설** | test_us_session(경계 H표: phase 전이·DST 양편 날짜·단축장·naive 거부·비거래일)·test_us_tick(밴드·경계 $1.00·FP 대표값 $150.03 왕복·direction·정렬판정·ValueError)·test_us_cost_model(TAF cap 발동/미발동·SELL-only 배타·round_trip price 환산·frozen·검증) |
| 7 | `pyproject.toml`·`Makefile`·`CLAUDE.md §4` **현행화** | ruff src/known-first-party = 실재 루트(trade·us_trade·surface·dashboard·tests·scripts)로 교체(stale 5종 fs 소멸 실측)·`make lint`에 `us_trade/` 추가·CLAUDE §4 완료조건 명령 동기 |

## 분기표 핵심 (원칙 H — 상세는 테스트가 SSOT)

- **us_session_phase**: (거래일 여부)×(프리/정규/애프터/밖)×(early_close 여부)×(naive/aware) = CLOSED 우선 →
  시각 밴드. early_close=True면 REGULAR 상한 13:00·AFTER=[13:00,20:00). DST 전환일은 zoneinfo가 ET 절대시각
  으로 처리(테스트로 3-08/11-01 양편 증명).
- **round_to_us_tick**: 밴드 선택은 **입력가 기준**(kr_tick 동형) → 스케일 정수화 → floor/ceil/half-up →
  복원. $0.9999 up → $1.00(유효). sub-$1 nearest는 서브페니 격자.
- **TAF cap**: qty ≥ 50,206주(9.79/0.000195)에서 cap 발동 — 양편 테스트.

## 경계 (건드리지 않는 것)

- KR 커널 로직 일체(market_session·kr_tick·cost_model·paths.py) — diff 0.
- order-path·env 값·기존 테스트 계약.
- 휴장 캘린더 구현체·KIS 해외 시세 배선 = U2(이 슬라이스 아님).
