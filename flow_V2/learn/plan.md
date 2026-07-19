# Learn — Phase 1 계획

> **소유 SH:** SH-5, SH-7. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

체결·미체결·거절을 비용 차감 성과와 원인에 연결한다. 학습층은 측정과 제안만 수행하며 risk·주문
정책을 자동 변경하지 않는다.

## ✅ 검증된 기준선

- trade journal·attribution·reject tracker·cohort·verdict·prior 관련 모듈이 존재한다.
- entry deny 원장과 EOD 측정 경로 일부가 배선돼 있다.
- 표본 하한과 시장 국면별 승격 기준, 첫 실데이터 폐회로 실행은 아직 완료되지 않았다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-5.1 | 세금·수수료·슬리피지·갭을 반영한 strategy/regime별 net-R | 비용 parity 테스트 + 리포트 |
| SH-5.2 | 입력 provenance·MFE/MAE·관리·청산 사유 연결 | 거래 1건 end-to-end 재생 |
| SH-5.3 | 거절 후보 반사실 성과와 과필터 측정 | reject/accepted 동시 cohort |
| SH-5.4 | 일일 edge → prior 제안 → 승인된 적용 → 재측정 첫 사이클 | 버전·rollback 포함 실행 기록 |
| SH-5.5 | alpha prior와 risk/sizing 정책 변경 분리 | validator·승인 경계 |
| SH-7 | 표본·성과·안정성 승격 리포트 | PASS/FAIL/표본부족 자동 판정 |

## 잔여 세부 계약

- deny 원장이 모든 armed-but-denied 경로를 빠짐없이 포착하는지 확인한다.
- 미래 데이터, reject 이전 분봉, 생존 종목만 남은 universe를 성과 계산에 섞지 않는다.
- 측정 결과가 좋더라도 사전 기준과 변경 규칙 없이 가중을 올리지 않는다.

## 완료 조건

거래와 거절 각각에서 “어떤 입력으로 어떤 결정을 했고 비용 후 결과가 어땠는가”를 재현할 수 있고,
승격 판정이 데이터 변경 뒤 유리하게 움직이지 않아야 한다.
