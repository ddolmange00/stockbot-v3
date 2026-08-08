# Phase 2 Position Review 오프라인 인수 증거

이 디렉터리는 `tests/fixtures/stock_desk_dual_position_surface.json`을 동일 시각에 읽어 만든 결정적
텍스트 캡처다. 동일 종목 `005930`을 `BOT_SHADOW`와 `MANUAL_EXTERNAL` 두 ownership lane에 독립
position ID로 두고 다음을 검증한다.

- 목록에서 두 lane·현재가·실제 평균진입가·원 시나리오 identity를 합산 없이 구분한다.
- 봇 포지션 상세는 정확히 pin된 `scenario_id/revision`, 계획 진입구간·stop·target을 표시한다.
- 수동 외부 포지션 상세는 실제 평균가·현재가·operator stop/target·thesis와
  `ADVISORY_ONLY` PositionReview를 표시한다.
- 수동 외부 포지션에 원 시나리오가 없으면 `MISSING`으로 표시하고 시나리오 좌표를 합성하지 않는다.
- snapshot은 `SHADOW`, `loop_running=false`, `ORDER=DISABLED(NOT_OBSERVED)`다.

`manifest.json`은 입력 fixture의 SHA256, 캡처 시각·크기·선택 index·상세 mode와 각 출력 SHA256을
기록한다. 이 증거는 **무네트워크·무자격증명 오프라인 수용 증거**이며 토스 실계좌 조회, 토스 API 운영
채택, 봇 재기동 또는 주문 능력을 입증하지 않는다. 실제 OAuth holdings probe와 운영 채택은 Phase 3의
별도 승인 게이트다.
