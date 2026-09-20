# 06 DASHBOARD — Discussion Baseline

현행 목표에는 장부 총위험, 당일 손익, DD, 섹터/팩터 노출, 유효 베팅 수, 비상정지, stale 3단 등 운영 표시가 포함된다. 기존 계획 UI는 데이터/운영/전략 정보가 한 화면에 과밀해질 위험이 있어 차세대는 decision-first로 재설계한다.

## 원칙
`사용자 결정 → 필요한 정보 → 최소 위젯` 순서. 데이터가 존재한다는 이유만으로 위젯을 추가하지 않는다.

## 화면 family 초안
- Command Center: market/session/system health + 오늘 해야 할 일.
- Scanner: funnel, strategy candidates, rank, 승격/탈락 이유.
- Positions: thesis/scenario, risk, PM state, next action.
- Stock Analysis: market/technical/corporate/options/news/filings를 탭/계층화.
- Validation: shadow/backtest/ablation 결과.
- Data Health: provider/rate budget/stale/coverage/latency.

## ON-DEMAND HOT
사용자가 임의 종목을 검색하면 cache 확인 → 필요한 provider refresh → 임시 HOT → 상세 위젯 표시 → 비활성 후 WARM/COLD 하향.
Dashboard는 provider 직접 호출 금지; Data Orchestrator만 경유.

## 토론 필요
정보 위계, 첫 화면 KPI, 종목 상세 레이아웃, 모바일/PC, 실시간 refresh UX.
