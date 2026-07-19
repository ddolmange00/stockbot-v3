# Strategy — Phase 1 계획

> **소유 SH:** SH-1, SH-3.1~3.2, SH-5. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

대표님이 사용할 전략 카탈로그를 확정하고 각 detector를 실행 가능한 시나리오 계약으로 변환한다.
전략은 의견·셋업·무효화 의미를 소유하고 주문 제출은 소유하지 않는다.

## ✅ 검증된 기준선

- 전략 spec·signal·ranking·scenario template 계층이 `trade/strategy/`와 관련 entry 조립부에 존재한다.
- situation·entry strategy·stop/target policy 등 다수 계약이 구현돼 있다.
- 과거 캠페인에서 구현된 항목과 실제 필수 전략 전체의 runtime 관통 여부는 아직 별개다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-1.1 | detector·playbook·관리·청산을 필수/보류/제외로 분류 | 대표님 승인 인벤토리 |
| SH-1.2 | detector → scenario → watcher → risk → shadow consumer 1:1 추적 | 파일·함수·runtime 근거 표 |
| SH-1.3 | placeholder·generic fallback·미배선 producer를 구현/제외/삭제로 귀속 | 미소유 항목 0 |
| SH-3.1 | 필수 전략의 entry/stop/target/invalidation/wait/expiry 완전성 | 시나리오 분기표 테스트 |
| SH-3.2 | 전략별 확인 사건으로 YES/WATCH/DISCARD 판정 | 사건 어휘·확정봉 테스트 |
| SH-5 | strategy/situation/regime별 비용 차감 성과 귀인 | forward cohort 리포트 |

## SH-1에서 반드시 재판정할 후보

- 강도 bypass와 RVOL 부재 처리의 평일 발화율
- generic scenario 점유율과 별도 playbook 확대 필요성
- 급등일 되돌림형 셋업, 거래량 피벗, 추가 펀더멘털/수급 신호
- 다중 sleeve 확장 여부

이 후보들은 과거 문서에 있었다는 이유만으로 구현 대상으로 간주하지 않는다.

## 완료 조건

필수 전략마다 단 하나의 전략 정의와 시나리오 변환 경로가 있고, 정적 등록·테스트 전용·실런타임
배선을 구분한 1:1 표가 완성돼야 한다.
