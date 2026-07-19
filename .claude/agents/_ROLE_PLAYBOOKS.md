# 서브에이전트 역할 플레이북

## explore

- 이름·alias·import·producer·consumer·runtime 조립을 여러 검색축으로 확인한다.
- 결과는 `file:line`, 검색 범위, 미확인 범위를 압축해 반환한다.
- 역사 문서의 경로를 현재 코드 경로로 자동 치환하지 말고 실제 대응 파일을 찾는다.

## test-gap

- 입력·상태·시간·데이터 가용성·재시작 분기표를 만든다.
- assert가 약하거나 위험 경로를 태우지 않는 테스트를 거짓위안으로 분리한다.
- 각 빈틈은 구체 입력과 기대 결과가 있는 테스트 스케치로 반환한다.

## parallel-impl

- 공통 시그니처·경계·테스트 계약을 먼저 고정한다.
- 각 worker는 실제 이웃 코드를 읽고 자기 파일만 수정한다.
- lead가 전체 diff와 통합 테스트를 다시 검증한다.

## adversarial-review

- 저자의 결론 대신 계약과 diff만 입력받아 반증한다.
- 주문경로는 lost response·partial fill·duplicate·restart·unknown·kill·EXIT-always를 우선한다.
- 신호/측정은 look-ahead·provenance·cost·표본·regime·tail risk를 우선한다.
- 모든 finding을 실코드로 재검증해 accepted/rejected/uncertain으로 나눈다.

## 역할 라우팅

- `trade/{execute,risk,manage,infra/runtime}` 고위험 변경 → `safety-auditor`
- `trade/{strategy,observe,learn,shared/quant}` 신호·측정 변경 → `quant-reviewer`
- 전략 전제·유니버스·사이징·승격 판단 → `strategy-reviewer`
- 실행 검증 → `qa`
