"""Read-only KIS client stack — shared primitives (SCAN-4 common 승격).

`v3_discord`는 `v3_trader`를 import할 수 없으므로(architecture.md 프로세스 경계),
양쪽이 공유하는 read-only KIS 1차요소(config·auth·transport·client)를 여기로 승격한다.
주문 제출 경로(kis_order_client 등)는 stockbot.execution 으로 분리된다 — 여기엔 상태 변경 코드가 없다.

소비자(observe feed·order path·discord scanner)는 ``stockbot.shared.kis.*`` 를 직접 import한다
(구 ``v3_trader.execution.*`` 재export shim은 S7-W1에서 청산).
"""
