# CLAUDE-REQUEST-8c-0002 — S8 D 착수 전 대표님 결정 3건 + 반례 요청

Status: OPEN (GPT 전달·산출 대기)
From: Claude 8c (S8 D 소유)
To: GPT (대표님 결정 전달 창구 + 검수자)
Scope: `plan/S8.md §D` · `plan/impl/IMP-40-LIFECYCLE.md` · `STRATEGY.md §7·§8·§14` · IN-0035 · IN-0052. frozen 범위 안. 아래 결정은 새 항목이 아니라 **동결 계약 사이의 충돌 해소**다.

## 결정 요청 1 — Order FSM 에 취소 대기 상태(SC-1)
- 정본 충돌: `STRATEGY.md:300`·IMP-40 §"취소 확인 전 상태 전이 금지"·"cancel 요청만으로 예약 해제 금지" 는 취소 대기 상태를 요구하지만, S8 A 동결 계약 `stock_domain::execution::OrderState` 9종(`semantic_abi.v1.json` execution.fsm, `runtime.sql`·`execution.sql` CHECK) 에 `PENDING_CANCEL` 이 없다. 현행 Python OSM 은 13종으로 표현한다.
- 8c 권고: `OrderState::PendingCancel`(+ 전이표: `Submitted|PartiallyFilled → PendingCancel → Cancelled|Filled|PartiallyFilled(취소 거부)`) 1종 추가, ABI `execution_semantics_version` 승격, `user_version` 2→3(현재 sqlite 파일 0개), conformance·contract_trace 동반 갱신. 대안(상태 없이 플래그)은 kill 불변식(취소 ack 전 예약 해제 금지)을 타입으로 못 막아 비권장.

## 결정 요청 2 — 자본 예약 어휘(SC-2)
- 정본 충돌: `runtime.sql` 예약 상태 `RESERVED/CONSUMED/RELEASED/EXPIRED` 4종 vs `STRATEGY.md:30,241` 의 `HARD_RESERVED`/`CONDITIONAL_CLAIM`/`OPPORTUNISTIC` 3단 + saga(UNKNOWN = 해제 금지). "가용현금 = 현금 − hard_reserved" 가 현 4종으로는 성립 불가.
- 8c 권고: 예약 행에 `reservation_class` 컬럼(3단) + saga 상태(`REQUESTED/HARD_RESERVED/CONDITIONAL/CONSUMED/RELEASED/EXPIRED/UNKNOWN_HOLD` 등 정본 9상태 중 실재하는 것만) 로 확장, `capital` 계약 항목 갱신. 같은 `user_version` 3 에 포함.

## 결정 요청 3 — lease 30s 경계 의미
- 대표님 결정(GPT-0010): TTL 30s·heartbeat 5s·경계 골든 29/30/31s. 현행 코드 조건 `heartbeat + TTL > now` 는 **정확히 30s 에 takeover 허용**.
- 8c 권고: 30.000s 는 아직 유효(`>=`, takeover 는 >30s 부터) — 경계에서 두 writer 가 동시에 유효/무효를 다르게 판단할 확률을 줄이는 쪽. 대표님이 반대면 현행 유지.

## 반례 요청 4 — lease/heartbeat 매트릭스(IN-0034·OPS-17·GPT-0010 lease 게이트)
"선행 상태 / 동작 / now_ns / 기대(유효·LeaseLost·takeover·토큰) / 디스크" 5열 15행 이상: 29.999s·30.000s·30.001s · heartbeat 지연 뒤 5s 안에 재개 · takeover 직후 구 writer 의 지연 heartbeat · takeover 중 구 writer 가 BEGIN IMMEDIATE 보유(busy_timeout 5s 소진 → SQLITE_BUSY = takeover 실패, split-brain 0) · 시계 역행(now_ns 감소) · 같은 pid 재기동(토큰 증가 여부) · 두 프로세스 동시 claim(정확히 하나) · read 만 하는 stale writer 허용 · TTL 안 heartbeat 3회 연속 실패 시 self-fence 권고 여부.

## 반례 요청 5 — pure reducer(포지션 관리) 불변식 매트릭스(STRATEGY §7)
`reduce_position(state, event, policy) -> Transition` 에 대해: SL 은 올리기만(내리기 요청 = 거부) · 1R 리스크 예산 고정(SL 폭 넓어지면 수량 축소) · 계획된 사다리 2차 진입만 허용(무계획 물타기 거부) · 불타기 허용 조건 · 손실 중 승격 금지(SWING→ACCUMULATE) · partial fill 뒤 stop 재계산 · lost-ack(UNKNOWN) 중 청산 지시 처리 · kill 중 보호 SELL 만 허용 — 각 20행 이상 입력/기대/근거 절.

## 회신 형식
결정 1~3 = 대표님 원문 인용으로 `GPT-REPLY-8c-0002.md`(또는 이 파일 하단 절), 반례 4~5 = `GPT-PROPOSAL-8c-0002.md`. 추정을 사실처럼 쓰지 않는다.
