# Entry — Phase 1 계획

> **소유 SH:** SH-3. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

시나리오 좌표와 확정 사건으로 진입 intent를 만들고, 진입·대기·거절·만료의 이유를 영속한다.
Entry는 주문 제출이나 체결 판정을 소유하지 않는다.

## ✅ 검증된 기준선

- watcher·activation·entry decision·scenario queue가 구현돼 있다.
- conviction·retest·setup invalidation·re-intake 관련 다수 배선이 존재한다.
- 모든 필수 전략의 평일 발화와 Shadow/Live intent parity는 아직 완료 증거가 없다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-3.1 | 시나리오 좌표·무효화·대기·expiry 결손 제거 | 분기표 + runtime record |
| SH-3.2 | 확정 사건과 watcher intent의 단일 권위 확정 | order/observe 순서 parity 테스트 |
| SH-3.3 | RETEST·LIMIT_UP·DAY_SCALP·종가 계열 평일 발화/skip 실측 | 평일 로그·코호트 |
| SH-3.4 | block/reject/wait/expire·강등 이유 영속 | deny/event ledger round-trip |
| SH-3.5 | Shadow와 향후 Live의 동일 intent | shared fixture parity |
| SH-1.3 | **SectorAlignment 복리완화 latent 종결**(`trade/entry/conviction.py`의 미배선 축 — 구 situational 설계가 "배선하지 말고 제거"로 판정한 정리 지시·같은 사실 중복 가산 금지 계약) — 구현/제외/삭제 중 하나로 귀속 | grep 잔존 0 또는 배선 근거 |

## 잔여 세부 계약

- watchlist re-intake가 모든 대상과 재시작에서 실제 커버되는지 실측한다.
- RVOL transient-None과 강도 bypass는 관측 빈도 없이 정책을 바꾸지 않는다.
- watcher 강등 축은 reason을 잃지 않고 entry event까지 전달한다.
- 시나리오가 없는 후보를 진입 가능한 것으로 날조하지 않는다.

## 완료 조건

필수 전략의 후보가 진입·대기·거절·만료 중 하나로 결정되고, 동일 입력의 양 런타임 결과와 이유가
일치하며 재시작 후에도 중복·유실 없이 복원돼야 한다.
