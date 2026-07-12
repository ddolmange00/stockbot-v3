# Claude Handoff — US Auto-Trading Postmortem (2026-05-14 Regular Session)
> [!IMPORTANT]
> 이 문서는 과거 사고 분석 아카이브입니다. 새 Codex 세션의 현재 SSOT가 아닙니다.
> 현재 기준은 `/Users/ljm/STOCKBOT_V2/AGENTS.md` + `/Users/ljm/STOCKBOT_V2/PHASE_STATUS.md`입니다.
> 이 문서의 Claude 협업/후속 구현 표현은 현재 Codex 보고 양식을 override 하지 않습니다.

작성자: Codex
대상: Claude
협업 원칙: 앞으로 Codex는 Claude의 협력자로 참여합니다. Codex는 로그 포렌식, 회귀 테스트, 코드 경계 검증, 운영 리포트 작성을 맡고, Claude가 구현/설계 판단을 이어갈 때 근거 자료와 재현 경로를 제공합니다.

후속 반영: 사용자 확인 결과 KIS 모의투자 계좌에서는 매도가 실제 완료됐고, 문제는 로컬 SELL 확정 기록/Reactive 알림 누락이었습니다. Codex가 2026-05-15에 `BrokerAdapter`의 `PENDING` 접수 semantics와 orchestrator 매도 알림 경로를 hotfix했습니다. 다만 fill poller 기반 최종 체결 반영, ledger reconciliation, STUB churn 근본 차단은 여전히 Claude 후속 구현 대상입니다.

## 1. 결론

운영 판정: **FULL AUTOEXEC NO-GO / 제한 운영만 허용**

2026-05-14 미장 정규장 자동매매는 시장 레짐 자체는 우호적이었고, stale quote/fat-finger/섹터 집중 차단 등 일부 방어 장치는 작동했습니다. 하지만 reactive 매매 계층에서 KIS 해외 모의투자 주문의 `PENDING` 상태를 실패로 해석하면서, 실제로는 주문이 접수됐는데 시스템은 실패로 판단하는 상태 불일치가 발생했습니다. 이로 인해 STUB에서 반복 매도/재매수 churn이 발생했고, 이후 `daily_dd_-9.01%` 및 `daily_dd_-15.90%` 리스크 차단이 발동했습니다.

다음 미장 전까지는 reactive scale-in/partial-out/full-exit 자동 발주를 중지하거나 pending-order lock을 넣어야 합니다. 초기 자동매수도 score floor/중복 매수 제한/세션 포지션 수 제한을 강화해야 합니다.

## 2. 분석 범위와 자료

- 기준 시간: 2026-05-14 22:25 KST ~ 2026-05-15 05:05 KST
- 주요 파일:
  - `data/shadow_trades.jsonl`
  - `data/trade_log.json`
  - `data/reject_pending.json`
  - `data/reactive_states.json`
  - `bot_system.log`
  - `bot_system.log.2026-05-14`

## 3. 숫자 요약

### Shadow/Trade 로그 기준

- `shadow_trades.jsonl`: 총 30건
  - BUY accepted/executed: 19건
  - BUY rejected: 11건
- `trade_log.json`: 정규장 구간 BUY 20건, SELL 기록 없음
- 신규 편입/증액 종목: RDW, STUB, F, IREN, NVTS, MXL(backfill), LUMN, SAIL, QUBT, KNX, ARX, FIGR, ONDS, FRMI, KLAR
- 중복 매수:
  - F: 3회
  - KNX: 3회
  - RDW: 2회
- 저점수 체결:
  - score 35: NVTS
  - score 40: KNX, FIGR
  - score 45: STUB, F, IREN, SAIL, QUBT

### KISBroker 로그 기준

`bot_system.log`에서 KIS 해외 주문번호 기준 dedupe 시 00:12 이후에만 54건이 접수됐습니다.

- BUY PENDING: 28건
- SELL PENDING: 26건
- STUB 단일 종목:
  - 03:58~04:16 사이 BUY 19건 / SELL 7건
  - 반복적으로 `resistance_breakout_hold` 알림 직후 매도/재매수 접수
  - 대략적인 체결가 로그: 매수 8.78~8.85, 매도 8.57~8.66

## 4. 정상 작동한 방어 장치

1. Fat-finger/stale quote 차단
   - 6건 차단: HPE, DELL, LUMN, NBTX, RDW, F
   - 주문가와 5분 VWAP/실시간 가격 괴리 검증이 작동했습니다.

2. 섹터 집중 차단
   - LUMN/KLAR 2건 차단
   - `클라우드/SaaS` 3/3 보유 제한이 작동했습니다.

3. 리스크 거버너
   - 04:37 이후 `daily_dd_-9.01%_limit_-2.0%`
   - 04:42 이후 `daily_dd_-15.90%_limit_-2.0%`
   - 이후 SNDR, SAIL, SEDG, ENPH, ASTS, ARCB, CELC 등 신규 후보가 차단됐습니다.

4. 시장 레짐 판단
   - 로그상 US regime은 `BULL(strong)`, 20d +6.6~6.7%, VIX 18 normal로 기록됐습니다.
   - 따라서 큰 방향 판단보다 실행/상태관리 문제가 주된 원인입니다.

## 5. P0 결함

### P0-1. KIS `PENDING` 주문을 reactive adapter가 실패로 해석

관련 코드:

- `data/brokers/kis.py:637-643`
  - KIS 해외 모의투자 주문은 `rt_cd=0`이면 `OrderStatus.PENDING`, `filled_qty=0.0`, `filled_price=None`으로 반환합니다.
- `engine/reactive/broker_adapter.py:252-265`
  - 현재 성공 판정은 `FILLED` 또는 `PENDING and filled_qty > 0`만 true입니다.
  - KIS의 정상 접수 `PENDING/filled_qty=0`이 `success=False`로 변환됩니다.
- `engine/reactive/orchestrator.py:1062-1108`
  - `sell_r.get("success")`가 false라서 로그에 `EXIT(...) 실패`가 찍힙니다.
  - 하지만 broker 로그에는 실제 주문 접수와 주문번호가 남습니다.

증거:

- `bot_system.log:14573` MXL SELL PENDING 접수
- `bot_system.log:14575` 바로 뒤 `MXL EXIT(intraday_close_soon) 실패`
- `bot_system.log:14647` IREN SELL PENDING 접수
- `bot_system.log:14649` 바로 뒤 `IREN EXIT(intraday_close_soon) 실패`

판단:

주문은 접수됐는데 orchestrator는 실패로 믿습니다. 이 상태에서는 동일 조건이 다음 cycle에 재발동할 수 있고, 포지션 수량/상태/로그가 모두 갈라집니다.

### P0-2. STUB reactive churn

증거:

- `bot_system.log:11535` STUB 674주 SELL PENDING
- `bot_system.log:11543` STUB 337주 BUY PENDING
- 이후 04:16까지 유사 패턴 반복
- `resistance_breakout_hold` action은 `qty=0` 알림성 이벤트인데, 주변 로직에서 매도/재매수 주문이 반복 접수됩니다.

판단:

pending 주문 lock, trigger idempotency, filled confirmation이 모두 약합니다. KIS pending을 실패로 보는 문제와 결합되어 단일 종목 churn으로 확대됐습니다.

### P0-3. 체결 로그/브로커 로그/Reactive state 불일치

증거:

- `trade_log.json`에는 정규장 SELL 기록이 없습니다.
- 하지만 KISBroker 로그에는 SELL PENDING 26건이 있습니다.
- `reactive_states.json`에는 IREN/LUMN/MXL/FIGR/KNX가 `EXITING`으로 남아 있습니다.
- `bot_system.log:295-303`에서 broker_us reconciliation 결과 `ledger_only=4`: LUMN, KNX, NVDA, F

판단:

현재 `trade_log.json`만 보고 PnL/포지션을 판단하면 틀립니다. 다음 장 전 broker 실제 잔고와 local ledger를 반드시 reconciliation해야 합니다.

## 6. P1 결함

1. score gate 불일치
   - `STRONG_BUY`인데 score 35~45가 실제 발주됐습니다.
   - DAY 자동집행은 최소 score 55 또는 60, 보수적으로는 65 이상만 허용해야 합니다.

2. 중복 매수/scale-in 제한 부족
   - F 3회, KNX 3회, RDW 2회.
   - 명시적 scale-in 상태, 최대 leg 수, ticker/session cooldown 없이는 동일 종목 반복 노출이 커집니다.

3. `$0` 매도 주문
   - KIS 해외 매도에서 `price=None`이 `OVRS_ORD_UNPR=0`으로 전달됩니다.
   - 로그상 접수는 되지만 평가/리스크 산정/체결 추적이 왜곡됩니다.
   - 해외 모의투자에서 진짜 시장가로 처리되는지 확인하고, 아니면 latest quote 기반 limit price를 넣어야 합니다.

4. After-hours 가격 provider 실패
   - 06:52 이후 다수 종목에서 `모든 provider 실패`로 autosell SL 평가가 보류됩니다.
   - 장후 모니터링 상태를 "active"로 보여주면 안 되고, stale/unknown 상태를 운영자에게 명확히 표시해야 합니다.

5. 로그 중복
   - `bot_system.log`에서 동일 로그가 2회씩 반복됩니다.
   - 분석 시 dedupe가 필요하고, 운영 알림도 중복 가능성을 확인해야 합니다.

## 7. 다음 장 전 필수 조치

1. Reactive pending-order lock 추가
   - ticker + action + side 단위로 PENDING 주문이 있으면 재발주 금지.
   - timeout 또는 fill_poller/reconciliation으로만 해제.

2. `BrokerAdapter` 반환 구조 분리
   - `accepted`: `PENDING` 또는 `FILLED`
   - `filled`: `FILLED` 또는 `filled_qty > 0`
   - `success` 하나로 접수/체결을 함께 표현하지 말 것.

3. Orchestrator 상태 전이 수정
   - PENDING이면 포지션 수량을 즉시 바꾸지 말고 `ORDER_PENDING` 상태로 둡니다.
   - fill confirm 후에만 legs/qty/EXITING 정리.

4. STUB 재현 테스트 추가
   - KIS mock broker가 `PENDING/filled_qty=0`을 반환하는 상황에서 `resistance_breakout_hold`가 10회 반복되어도 broker order는 1건만 나가야 합니다.

5. 자동매수 임시 제한
   - score < 60 차단.
   - 동일 ticker 세션당 1회만 허용.
   - 세션 신규 종목 cap 5개 이하.
   - ledger/broker mismatch 존재 시 신규 매수 차단.

6. 장 시작 전 reconciliation
   - KIS mock 실제 잔고, `trade_log.json`, `reactive_states.json`, fill poller pending state를 대조.
   - mismatched ticker가 있으면 autoexec off 또는 entry_only off 상태 유지.

## 8. Claude에게 요청할 구현 우선순위

1. P0: `engine/reactive/broker_adapter.py` pending semantics 수정
2. P0: `engine/reactive/orchestrator.py` pending order idempotency 및 state transition 수정
3. P0: KIS 해외 주문 fill poller와 reactive state 연결
4. P1: DAY autoexec score floor/duplicate ticker/session cap 추가
5. P1: `$0` sell order 정책 확정 및 KIS 해외 market/limit 처리 검증
6. P1: reconciliation mismatch 시 신규 매수 자동 차단

## 9. Codex 협업 메모

Codex는 이후 Claude 작업을 보조하며 다음 역할을 맡겠습니다.

- 변경 전후 로그 재현과 주문 수 dedupe 집계
- pytest 및 import 무결성 검증
- `PENDING`/`FILLED`/`REJECTED` 상태 조합 테스트 작성
- 운영 리포트 및 AGENTS.md 후속 문서화
- Claude 구현 결과에 대한 code review와 회귀 위험 점검
