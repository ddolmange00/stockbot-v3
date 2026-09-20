# GPT GOAL — Stockbot V3 Next Architecture Lab

목적: production을 수정하지 않고 `stockbotplan.html`을 기준선으로 다음 세대 최종 구현 목표를 사용자+GPT가 영역별로 설계·벤치마크·검증한다.

## 운영 원칙
- production / 기존 전략 / 기존 scanner 무수정.
- 거대한 단일 문서 대신 영역별 spec을 하나씩 확정.
- 아이디어 → 데이터 가능성 → 비용 → latency/rate limit → PoC → benchmark → shadow → 채택.
- 최적화는 결과 동일성·execution realism·fail-open을 훼손하지 않는다.
- API/LLM 장애가 deterministic trading path를 막지 않는다.

## 기준선
- `stockbot/surface/dashboard/templates/stockbotplan.html` — 현행 계획(2,257 lines)
- `research/mcp_research_poc/` — Bigdata/Alpaca PoC 및 benchmark

## 현재 검증된 핵심
- Bigdata: 100 entity bulk 성공, 200 단일 bulk 실패, 안전 batch=100.
- Bigdata resolved 483: concurrency 2에서 483/483 ≈26.4s.
- Alpaca stock snapshot: 100종목 ≈1s.
- Alpaca options: 5 underlying × 1,000 contracts = 5,000 contracts ≈1.64s.
- 3축 동시 Market100 + Corporate100 + Options5000 = wall-clock 8.89s PASS.
- 차세대 데이터 모델: COLD → WARM → HOT → ON-DEMAND HOT.


## North Star
이 설계 묶음의 상위 목표는 **Stock Market Brain**이다. KR/US 시장을 관찰·연결·기억·가설화·검증·행동하는 Brain Core를 만들고, 자동매매/Dashboard/Graph/Research/Analytics는 그 위의 consumer surface로 본다.
