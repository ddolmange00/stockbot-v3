"""Read-only KIS client stack — shared primitives (SCAN-4 common 승격).

`v3_discord`는 `v3_trader`를 import할 수 없으므로(architecture.md 프로세스 경계),
양쪽이 공유하는 read-only KIS 1차요소(config·auth·transport·client)를 여기로 승격한다.
주문 제출 경로(kis_order_client 등)는 engine.entry.execution 으로 분리된다 — 여기엔 상태 변경 코드가 없다.

v3_trader.execution.* 의 기존 import는 thin 재export shim으로 무동작 보장(원칙 D).
"""
