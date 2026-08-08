# Grok 독립검수 — Phase 2 Position Review

검수일: 2026-07-30  
모드: 읽기 전용, web/memory/subagent 비활성, 코드 수정 금지

## 1차 판정

`PASS`

- CRITICAL: 0
- HIGH: 0
- MEDIUM: 2
- LOW: 2
- 동일 symbol `BOT_SHADOW`/`MANUAL_EXTERNAL` 분리와 `positions.rows` bot-only: 성립
- pin된 bot 시나리오와 manual `MISSING`, 가격·평균가·authority 상세: 성립
- 실제 Toss OAuth probe를 Phase 3에 남긴 채 Phase 2 오프라인 게이트를 체크하는 판정: 정당

Grok은 집중 통합 테스트 1건과 capture 테스트 2건을 실행했고, 당시 fixture SHA와 3개 캡처 SHA의
재생성 일치를 확인했다.

## 발견 사항과 처리

1. **MEDIUM — bot authority fixture가 실제 producer보다 풍부함**
   - 당시 fixture는 bot `execution_authority=SHADOW_ONLY`와 PositionReview를 표시했으나 실제 exporter의
     bot 상세은 authority를 내보내지 않았고 PositionReview도 없었다.
   - 처리: bot producer·lane·detail에 `SHADOW_ONLY` authority를 명시했다. bot PositionReview는 실제 관리
     원장과 다른 개념이므로 fixture에서 제거했으며 새 값을 합성하지 않는다.
2. **MEDIUM — 160열 목록에서 긴 scenario ID가 가격·평균가를 잘라냄**
   - 처리: POSITIONS 행의 가격·평균가·stop을 scenario identity보다 먼저 배치했다. 두 lane의 가격과
     평균가가 목록에서 보이는 통합·capture 회귀를 추가하고 증거를 재생성했다.
3. **LOW — capture unit test가 dual fixture 내용을 직접 pin하지 않음**
   - 처리: 고정 fixture로 목록과 양쪽 상세를 다시 캡처해 두 lane의 가격·평균가·scenario/MISSING·authority를
     검증하는 unit regression을 추가했다.
4. **LOW — 실제 review decision은 evidence freshness에 따라 fixture의 HOLD와 달라질 수 있음**
   - 판정: 정상 계약이다. 실제 producer는 evidence가 유효하지 않으면 `REVIEW/BLOCKED`로 닫으며,
     fixture는 UI의 두 ownership 표시를 검증한다. live 판단을 대표하지 않는다는 README 경계를 유지한다.

## 수정 후 상태

- 목록은 `BOT_SHADOW px=105.0 avg=100.0`, `MANUAL_EXTERNAL px=103.50 avg=95.00`을 모두 표시한다.
- bot 상세의 `SHADOW_ONLY`는 실제 producer 계약과 일치한다.
- bot에 존재하지 않는 advisory PositionReview는 fixture에서 제거했다.
- manual은 계속 `ADVISORY_ONLY`, 원 시나리오 `MISSING`, operator thesis를 표시한다.
- 실제 Toss 계좌 조회·운영 채택을 완료했다고 주장하지 않는다.

## 수정 후 Grok 재검수

`PASS`

- CRITICAL: 0
- HIGH: 0
- MEDIUM: 0
- 실제 live/shadow producer, lane, detail의 `SHADOW_ONLY`와 external-only PositionReview 범위를 확인했다.
- 160×40 목록에서 두 lane의 `px/avg`가 scenario 생략보다 앞에 있고 byte-identical 재생성됨을 확인했다.
- dual fixture capture unit regression과 producer→Desk 통합 회귀를 확인했다.
- fixture SHA `87249241e36ce95e3754942fe713f65c4d805fbe84cc6a1b6a700893bb74ace1` 및
  세 캡처가 manifest와 재생성 결과에 일치했다.
- Grok 실행 검증: capture unit 3건 + same-symbol 통합 1건, 총 4건 통과.
