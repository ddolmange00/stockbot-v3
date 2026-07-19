# Shared — Phase 1 계획

> **소유 SH:** SH-2.4, SH-3.5, SH-4, SH-5.1의 공통 계약. 구현 사실은
> [README.md](README.md)를 따른다.

## 목표와 경계

시간·시장 세션·스키마·경로·비용·수량·KIS read-only 기저를 한 곳에서 제공해 producer와 consumer의
묵시적 복제와 파라미터 드리프트를 막는다.

## ✅ 검증된 기준선

- `trade/shared/`에 contracts·quant·KIS·paths·market session 기저가 존재한다.
- 여러 Shadow/Live·scanner/measurement 경로가 공통 계약을 사용한다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.4 | timestamp·watermark·provenance 공통 스키마 | producer/consumer round-trip |
| SH-3.5 | Shadow/Live intent 계약 parity | 동일 fixture byte/semantic 비교 |
| SH-4.1 | tick·cost·fill parameter 단일 소스 | shadow/measurement 비용 parity |
| SH-4.5 | atomic path·schema migration·corruption 정책 | 구스키마·손상 테스트 |

## 규칙

- 비즈니스 전략이나 orchestration을 shared로 옮기지 않는다.
- 소비자 없는 선제 추상화와 두 번째 데이터 모델을 만들지 않는다.
- 공통 상수의 복제가 불가피하면 드리프트 가드를 먼저 둔다.

## 완료 조건

동일 사실을 두 계층이 서로 다른 단위·시점·기본값으로 해석하지 않고, 깨진 payload가 조용히 정상값으로
변환되지 않아야 한다.
