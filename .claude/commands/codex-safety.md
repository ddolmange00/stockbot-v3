---
description: Codex에게 라이브 주문경로 안전 감사를 위임한다(합성스톱·naked·KIS게이트·killswitch). 인자=선택적 추가 범위
---

너는 Codex MCP 에이전트(`mcp__codex__codex`)를 **라이브 매매 안전 감사관**으로 소환한다. 이 경로는 실계좌(KIS 모의투자 실주문)에 닿는 킬존이라, 너 혼자 검수로 끝내지 않고 독립 2차 모델로 교차한다.

## 감사 범위 (기본)
- `engine/orchestration/runtime/order_loop.py` — order_tick A~I, 합성스톱(`_stale_protection`), naked 감지, MTM, build-on-fill, apply-exit-fill, resurrection 가드
- `engine/entry/execution/kis_order_client.py` — paper AND enable_trading 이중게이트, prod 이중차단, ODNO 부재 fail-closed
- `engine/entry/execution/order_reconciler.py` + `kis_paper_broker_view.py` — 체결가 소싱(SELL exit_context, PRICE_UNAVAILABLE diverge halt)
- `engine/position/position_store.py` + `engine/orchestration/runtime/supervisor.py` — boot-rehydrate 6버킷, 재시작 합성스톱 재무장, crash-loop 서킷브레이커
- `engine/risk/kill_switch.py` — 매틱 재독, fail-safe active
$ARGUMENTS

## 실행
`mcp__codex__codex` 호출: `cwd=/Users/ljm/STOCKBOT_V3`, `sandbox=read-only`, `approval-policy=never`.
프롬프트에 위 파일들을 직접 읽고 다음 **안전 불변식 위반**을 적대적으로 찾으라고 지시:
1. 봇 보유분이 합성 보호스톱 없이 노출되는 경로(naked) — 부분체결·크래시윈도우·exit pop 후 재빌드 포함
2. 진입 차단이 청산까지 막는가 (EXIT는 kill/session 무관 무게이트여야 함)
3. 주문 이중제출 / 중복 / transport-error 재시도로 인한 phantom
4. env/enable_trading 게이트 우회 가능 경로, prod로 주문이 새는 경로
5. 미귀속 보유분이 조용히 무시되는가 (반드시 HALT/표면화여야)
6. 체결가 날조(없는데 추정) — None→halt가 아니라 가짜 가격으로 진행하는 경로
출력: `[CRITICAL/MAJOR/MINOR] 파일:라인 — 위반 불변식 — 실현 시나리오 — 권고`. 발견만, 칭찬 금지.

## 감사 후 (원칙 A/I)
각 지적을 실제 코드로 직접 대조 검증 → 진짜 결함만 채택 → 버그 4요소(증상/근본원인/전파경로/수정범위)로 정리 → 대표님 보고. CRITICAL은 라이브 점화 전 반드시 해소. 이 결과는 workflow.md의 Risk Reviewer 게이트를 **대체하지 않고 보강**한다.
