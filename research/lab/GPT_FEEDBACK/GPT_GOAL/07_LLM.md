# 07 LLM — Discussion Baseline

현행 계획의 경계: 공시·뉴스 원문을 severity/방향/신뢰도로 해석하고 데스크/보유 context를 보조하되 선정·진입·사이징 authority는 갖지 않는다. 오늘 설계에서는 이를 Semantic Intelligence Provider로 일반화한다.

## 역할
뉴스/공시/transcript/guidance의 의미, catalyst type, thesis change, event risk, durability를 구조화 state로 변환.

## 입력
전체 raw dump가 아니라 코드가 만든 compact candidate/event packet + 필요한 문서 section.

## 출력
엄격한 schema + confidence + provenance. 결과는 cache/state에 저장해 delta update.

## 비용/속도
1종목=1호출을 기본으로 하지 않는다. 여러 compact packet batch, 변화된 내용만 재분석.

## 실패
timeout/blank/invalid JSON/provider outage → deterministic numeric path 계속. LLM 빈칸이 매매 중단을 의미하지 않는다.

## 토론 필요
LLM이 PM weight에 어디까지 관여 가능한지, schema, batch size, confidence calibration, model routing.
