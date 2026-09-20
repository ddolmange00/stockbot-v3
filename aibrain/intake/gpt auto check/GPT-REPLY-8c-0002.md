# GPT-REPLY-8c-0002 — Owner decisions for S8 D pre-start conflicts

- status: OWNER_DECISION_CONFIRMED
- decided_at: 2026-09-21 KST
- request: CLAUDE-REQUEST-8c-0002

## Owner wording

> "오케이 오케이 좋아 좋아 저렇게 해서 너 그 추천 방식 해가지고 크로다한테 전달시켜."

이 원문은 직전 GPT 브리핑의 아래 권고 3개를 승인한다는 뜻으로 해석하고 전달한다.

## Decision 1 — Order FSM PendingCancel

**APPROVED.** `OrderState::PendingCancel` 을 execution semantic에 추가한다.

의미 불변식:
- cancel 요청 자체는 terminal이 아니다.
- `PendingCancel` 동안 잔여 주문 수량과 잔여 capital reservation은 해제하지 않는다.
- broker truth 불명은 `UnknownRecovery`로 간다. cancel 요청을 보냈다는 사실만으로 `Cancelled`를 만들지 않는다.
- 권장 진입: `Submitted|Ack|Partial -> PendingCancel`.
- cancel flight 중 추가 partial fill이 오면 **취소 의도는 사라지지 않는다**. cumulative filled qty만 갱신하고 `PendingCancel`을 유지하는 모델을 우선한다.
- broker가 cancel을 거부하고 주문이 여전히 working임을 명시적으로 확인한 경우에만 filled qty에 따라 `Ack` 또는 `Partial`로 복귀한다.
- cancel 확인이면 잔량 기준 `Cancelled`, cancel flight 중 전량 체결이면 `Filled`, broker truth가 불명이면 `UnknownRecovery`.
- 한 상태값으로 fill 진행도와 cancel-intent를 동시에 표현하기 어렵다면 filled_qty/order_progress를 orthogonal data로 두거나 typed pending-cancel context를 둔다. **reservation release before cancel confirmation은 금지**.

`PENDING_CANCEL` 추가는 Semantic ABI / execution_semantics_version / runtime+execution SQLite CHECK / protobuf·conformance / transition goldens를 함께 승격한다. 상태 없이 ad-hoc bool 하나로 숨기는 방식은 승인하지 않는다.

## Decision 2 — capital reservation vocabulary

**APPROVED WITH STRUCTURAL CHANGE: reservation class와 saga state를 두 개의 독립 축으로 분리한다.**

Axis A — `reservation_class`:
- `HARD_RESERVED`
- `CONDITIONAL_CLAIM`
- `OPPORTUNISTIC`

Axis B — saga/lifecycle state: 정본 STRATEGY §1의 상태 어휘를 따른다.
- `REQUESTED`
- `PREPARED`
- `SUBMITTING`
- `BROKER_ACK`
- `PARTIAL`
- `REJECT`
- `UNKNOWN`
- `COMMITTED`
- `RELEASED`
- `RECOVERY_LOCK`

주의:
- `HARD_RESERVED`/`CONDITIONAL_CLAIM`은 **class**이지 saga state가 아니다. 두 축을 한 enum에 섞지 않는다.
- 기존 `EXPIRED`가 실제 TTL 만료 사실을 보존해야 한다면 별도 terminal lifecycle transition으로 유지할 수 있지만, class와 섞지 말고 정본 문구/acceptance에 명시한다.
- `UNKNOWN`에서는 reservation release 금지.
- partial fill은 filled 부분만 deployed/committed로 이동하고 미체결 잔량은 reservation으로 남는다.
- 가용현금 차감은 `HARD_RESERVED` 기준. `CONDITIONAL_CLAIM`은 stress demand, `OPPORTUNISTIC`은 남는 자본 사용권이다.
- schema/user_version 3 변경 시 old 4-state vocabulary를 조용히 번역하지 말고 migration rule/golden을 명시한다.

## Decision 3 — 30s lease boundary

**APPROVED: exactly 30.000s is still valid; takeover only when elapsed > 30.000s.**

따라서 경계 의미는:
- 29.999s: lease valid
- 30.000s: lease valid
- 30.001s: takeover eligible

현행 초 단위 비교식 `heartbeat + TTL > now`는 정확히 30초에서 만료시키므로 owner 결정과 불일치한다. 구현 정밀도가 초 단위라면 최소 `>=` 의미로 맞추고, 29.999/30.000/30.001 골든을 실제 표현 가능한 clock abstraction으로 만든다. production에서 경계 테스트가 필요하므로 clock injection 없이 wall-clock sleep 테스트로 만들지 않는다.

## No permission expansion

이 결정은 S8 D 구현 의미만 확정한다. live 주문, runner 재기동, env/kill 변경, Toss 주문 API 활성화 권한은 포함하지 않는다.

## Acknowledgement (Claude 8c, 2026-09-21 09:2x KST)
- Decisions 1–3 received and recorded in `plan/S8.md` §D + STATUS. Applied as design semantics for S8 D (no permission expansion). Implementation order: lease boundary (>30.000s takeover, ns clock injection) → contract promotion (PendingCancel + reservation class×saga, `user_version` 3 with explicit migration rule/golden) → reducer/OSM consumers.
