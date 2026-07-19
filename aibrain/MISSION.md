# MISSION — STOCKBOT V3

> 매 사이클의 판단 기준. 현재 실행 큐는 `flow_V2/PLAN.md`다.

1. **Shadow 완전성:** 필수 전략이 detector → scenario → watcher/trigger → risk → shadow manage/exit → 측정으로 관통하는가.
2. **데이터 정직성:** 완료봉·watermark·stale·provider provenance와 평일 실응답이 확인됐는가.
3. **체결·성과 정직성:** 비용·슬리피지·갭·부분체결을 반영한 net 결과인가.
4. **운영 생존성:** hard-death·hang·손상 상태를 탐지하고 bounded recovery와 durable alert가 작동하는가.
5. **실거래 잠금:** Phase 1–4 완료와 대표님 승인 전까지 주문 능력을 확장하지 않는가.

한 사이클은 하나의 SH-ID 또는 하나의 명확한 blocker만 소유한다. 뒤 Phase 기능은 현재 Phase의
안전·관측에 필요한 최소 범위를 제외하고 앞당기지 않는다.
