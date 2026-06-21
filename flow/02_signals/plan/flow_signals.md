# 구현계획 — signals/flow_signals

> Stage 3. 8 수급/microstructure 모듈 byte-identical 이동.

## 방식
1. `engine/signals/flow_signals/__init__.py` 신설 + `git mv` 8파일 → engine/signals/flow_signals/.
2. import 재배선: `v3_discord.scanner.{broker_flow,supply_flow,foreign_member_trend,credit_balance,short_interest,
   execution_strength,order_book_imbalance,close_strength}` → `engine.signals.flow_signals.{…}` (~20 소비처).
3. 로직 변경 0(임계/streak/z-score 동결·원칙 G).

## 검증
- pytest 4327 회귀 0 + ruff clean + import smoke. Codex 적대(이동 순수성 + lookahead/div0 배치).

## 완료 (Stage 3 · 커밋 예정)
- **이동**: 8모듈 `git mv` → engine/signals/flow_signals/(R100 0-diff)+`__init__`. import 재배선 ~20 소비처. 로직 변경 0(임계 동결).
- **검증**: import smoke OK · pytest 4327 회귀 0 · ruff clean(7 isort). manifest 무결성 OK(perl mtime 오탐).
- **Codex 적대검수**(gpt-5.5 xhigh): A)이동 순수 **clean**(R100·소비처 재배선·코드 잔여 0) B)8모듈 수치 **clean**
  (div0/std0/NaN 가드·None/False 경로). C)MEDIUM 1건 = **credit lookahead**(이 unit 무관·providers 유닛).
- **Codex C 검증(맹신 금지)**: `kis_credit_provider.get_credit_balances(symbol,trading_date)`가 trading_date 받지만
  `FID_INPUT_DATE_1=""`(최신 30건·probe)·파서 date-cap 없음 → 과거 replay/backfill에 **미래 신용잔고 부착(lookahead)**.
  단 **라이브 scan은 정상**(trading_date=today→latest=today)·historical replay에 이 live provider 주입 시만 = conditional
  MEDIUM. 결함 위치=engine/discovery/providers(이동완료, **flow_signals 무관**). → **§5b 추적**(권고: 파서 date-cap
  `date<=trading_date`=API-knowledge-free 안전수정 + replay 주입경로 확인 + 회귀테스트).
