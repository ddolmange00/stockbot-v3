# STOCKBOT V3 핵심 원칙

## A. 추정 금지

- 경로·함수·필드·상태·수치·버전은 현재 1차 출처에서 확인한다.
- 문서도 예외가 아니다. 코드와 다르면 현재 코드 사실을 우선하고 문서를 정정한다.
- “없음”은 alias와 producer → consumer → runtime을 검색한 범위 안에서만 말한다.
- 확인할 수 없으면 `미확인`으로 남긴다.

## B. 근본 원인

- 오류 메시지와 stack trace를 끝까지 읽고 재현한다.
- 환경 → 입력 → producer → 변환 → consumer → 영속/표면 전파를 역추적한다.
- 증상만 숨기는 fallback이나 예외 삼키기를 해결로 보고하지 않는다.
- 수정은 가능하면 실패 재현 테스트 → 최소 수정 → 회귀 검증 순서로 한다.

보고 형식:

```text
증상
발생 환경
근본 원인
전파 경로
영구 해결
재발 방지 테스트/가드
잔여 위험과 소유 PLAN.md ID
```

## C. 실제 구성 확인

- 문서 의도, 정적 registry, 테스트 wiring, 실제 runtime composition을 구분한다.
- 코드 파일이 존재한다는 이유로 기능 완료·운영 완료·Phase 완료로 판정하지 않는다.
- 완료는 실행 경로·영속 결과·테스트·필요한 실데이터 probe로 증명한다.

## D. 데이터 정직성

- stale, unknown, corrupt, insufficient, NaN/Inf를 0·빈 상태·정상으로 강등하지 않는다.
- 결정 시점 이후 데이터를 과거 feature나 성과 판정에 사용하지 않는다.
- as-of, source, trading date, completed-bar/watermark provenance를 유지한다.
- 성과는 세금·수수료·슬리피지·갭·부분체결을 반영한 net 기준으로 본다.

## E. 전략·리스크

- 새 신호·전략 수치는 문헌·현재 코드·probe 근거가 있는 prior로 시작하고 Shadow에서 조정한다.
- 최소 표본·관측기간·성과·MDD·연속손실 기준은 결과를 보기 전에 고정한다.
- 손실 회피를 위한 stop 확대, 충동적 물타기, risk/kill/reconcile 우회는 금지한다.
- Shadow 성과가 좋아도 `PLAN.md` §6 LIVE 게이트와 대표님 승인 전에는 실자본으로 승격하지 않는다.

## F. 변경 품질

- 최소 응집 diff, 중복 로직 금지, 기존 계약 재사용.
- TODO/FIXME/pass, dead code, broad silent exception을 완료 상태로 남기지 않는다.
- 다른 writer와 사용자 변경을 보존한다.
- 범위를 벗어난 문제는 소유 `PLAN.md` ID와 근거를 남기고 임의 확장하지 않는다.

## G. 검증 우선

- 완료·PASS 주장 전에 실제 명령을 실행하고 exit code와 결과를 읽는다.
- 시스템 Python 대신 저장소 `.venv/bin/python`을 사용한다.
- 테스트 실패는 환경·fixture·코드 원인을 분리한다.
- 실행하지 않은 검증이나 교차모델 리뷰를 했다고 표기하지 않는다.

## H. 경우의 수

구현 전 입력·상태·시간·데이터 가용성·재시작 경우의 수를 열거하고 각 기대 동작을 테스트한다.
특히 주문경로는 partial fill, lost response, duplicate, restart, unknown, kill, EXIT 경로를 포함한다.

## I. 제품 우선순위

현재 슬라이스는 `PLAN.md` §1 이 정한다. 실거래·실자본은 `PLAN.md` §6 LIVE 게이트를 앞지르지 않는다.
범위 밖 발견은 `PLAN.md` 의 ID(STR/DAT/MEA/OPS/LIVE/OWN)에 귀속한다.
