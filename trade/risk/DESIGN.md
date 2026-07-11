# trade/risk — evaluate 단일 게이트·kill_switch·사이징 (흐름 5)

> S0 골격. 상세 설계는 S4에서 채운다. **안전코어 — 개선 대상이 아니라 제약(byte-identical 이주만).**

## 역할
발주 직전 유일 chokepoint. 진입·증액 요청을 kill_switch·일일손실한도·유동성·중복포지션·포트폴리오 heat·
사이징으로 판정. hard block(최소화)과 soft penalty(차단 아님)를 분리. "이 주문을 내도 되나·얼마나"를 소유.

## 입력 → 출력
- 입력: entry의 진입 요청(zone 도달·조건 충족분), 포지션·자본 상태.
- 출력: 승인(사이즈 포함) → **execute/**(발주 유일 지점). 거부/차단 → 로그·사유.
- 인접 계약: risk 통과 없이 execute 진입 불가(주문 단일경로 chokepoint).

## 이주 소스 (engine/ 현 위치)
- `engine/risk/` (~10) — risk_engine·kill_switch·risk_sizer·portfolio_allocator·portfolio_gates·
  capital_accounting·trading_arm·risk_score_tracker·models.
- 대략 ~10파일. **byte-identical 이주만**(로직 무변경 — import 경로만 재배선).

## 불변식 / red line
- **kill_switch 우회 금지 + read fail-SAFE**: read 실패 시 fail OPEN 아니라 fail SAFE(active). 좁은 catch
  `(OSError,ValueError,TypeError,RecursionError)` + bool-strict(memory project-killswitch-failsafe-read).
  Exit/보호스톱은 kill_switch로 게이트되지 않음(청산은 무조건 허용).
- **evaluate_order = 발주 직전 유일 chokepoint**: 모든 진입·증액이 통과. 사이즈 증가 = 리스크 재통과.
- SL no-retreat·anti-martingale·1R 불변(사이징 계약).
- hard block 최소화(kill_switch·data_stale·유동성·spread·missing_stop·daily_loss·duplicate), 나머지는 soft penalty.
- **byte-identical 이주**: order-path 안전 로직 변경 금지 — 변경 시 lead 승인 + AST-without-imports diff 증명.

## 귀속 스테이지
S4(진입·집행 직결). order-path 최상검수 + Grok 교차 의무.

## 미해결 설계 질문
- (없음 — byte-identical 이주가 원칙. 신 리스크 정책은 별도 트랙·이 재설계 범위 밖.)
