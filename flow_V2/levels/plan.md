# Levels — Phase 1 계획

> **소유 SH:** SH-2.4, SH-3.1. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

완료봉 기반 구조·지지·저항·진입·손절·목표 좌표를 provenance와 함께 제공한다. Levels는 좌표를
생산하지만 전략 선택이나 주문을 결정하지 않는다.

## ✅ 검증된 기준선

- `trade/levels/`에 level book·map과 여러 producer가 존재한다.
- entry/stop/target 소비 경로가 있으나 모든 전략의 1:1 완전성을 아직 증명하지 않았다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.4 | 모든 좌표의 as-of·timeframe·producer provenance 보존 | 직렬화 round-trip + 미래봉 차단 테스트 |
| SH-3.1 | 필수 전략별 entry/stop/target/invalidation 좌표 완전성 | 전략 1:1 연결표 + 결손 사유 |
| SH-4.1 | gap-through·호가단위·체결 모델과 좌표 의미 정합 | execute 계약 테스트 |

## 보류 후보

거래량 임계 피벗과 종가 돌파 후 S/R 역할 반전은 기존 level producer와 중복 여부를 먼저 대조한다.
SH-1에서 필수로 승인되기 전에는 신규 producer를 추가하지 않는다.

## 완료 조건

모든 필수 전략이 시나리오 생성 전에 필요한 좌표를 얻고, 결손은 추정값이 아니라 명시적 unsupported로
남으며, 같은 입력에서 Shadow/향후 Live가 같은 좌표를 사용해야 한다.
