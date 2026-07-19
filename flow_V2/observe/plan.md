# Observe — Phase 1 계획

> **소유 SH:** SH-2, SH-5 일부. 현재 구현 사실은 [README.md](README.md), 전체 순서는
> [../PLAN.md](../PLAN.md)를 따른다.

## 목표와 경계

완료봉·시점·출처가 검증된 시장 데이터를 제한된 호출 예산 안에서 생산한다. Observe는 후보와
시장 컨텍스트를 만들지만 주문·포지션 결정을 소유하지 않는다.

## ✅ 검증된 기준선

- 일봉·분봉·호가·시장 컨텍스트용 provider와 scan orchestration의 기본 구조가 `trade/observe/`에 있다.
- 완료봉·watermark·stale·provenance 계약 일부가 구현돼 있다.
- 존재하는 provider가 모두 프로덕션 런타임에서 조립·발화된 것은 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.1 | 동일 KIS 앱키 limiter의 단일 cap 계약과 충돌 시 boot failure | 설정 분기 테스트 + 실제 조립 경로 대조 |
| SH-2.2 | foreign-member·short·sector·microstructure provider 생산자/소비자 배선과 평일 응답 검증 | fixture + 평일 probe + candidate provenance |
| SH-2.3 | NXT pre/after-hours 기능을 필수/보류/제외로 확정 | 대표님 범위 결정 + dangling 경고 0 |
| SH-2.4 | 완료봉·watermark·stale·provider provenance를 후보와 판단까지 유지 | round-trip·재시작 테스트 |
| SH-2.5 | 실제 앱키 단위 호출 예산과 tick budget 고정 | 호출 카운터·rate-limit 실측 |
| SH-5.3 | reject/accepted 코호트에 같은 시점 계약 제공 | look-ahead 회귀 테스트 |

## 보류 후보

- KIND/DART 기반 실적 예정일 보강은 현재 provider·캐시·소비 경로를 먼저 재검증한 뒤 SH-2.2로만 연다.
- 거래량 피벗·NXT 신호·추가 외부 API는 SH-1 범위 승인 전 선제 구현하지 않는다.

## 완료 조건

`provider → orchestration → candidate/context → scenario/measurement consumer`가 실제 런타임에서
관통하고, 결측·지연·휴장·호출 실패가 문서화된 정책대로 처리돼야 한다.
