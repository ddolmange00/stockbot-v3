# trade/manage — 포지션 관리 (흐름 7)

> S0 골격. 상세 설계는 S5에서 채운다.

## 역할
진입 후 포지션의 동적 관리 — SL/TP 갱신·트레일링·부분청산·시간손절·종가확정 이탈·뉴스 무효화·EOD flatten·
스윙 승격. "보유 중 무엇을 어떻게 조정하나"를 소유(전문 트레이더 동적 방식).

## 입력 → 출력
- 입력: execute의 체결·포지션 상태, levels의 LevelMap(SL/TP 앵커), observe의 실시간 시세·뉴스.
- 출력: 관리 액션(SL 이동·부분청산·청산 요청) → execute/(청산 발주)·learn/(관리 이벤트 기록).
- 인접 계약: 청산 발주도 execute/ 유일 지점 경유. manage는 "무엇을 조정할지" 판정만.

## 이주 소스 (engine/ 현 위치)
- `engine/position/` (~12) — position_manager·stop_manager·take_profit_manager·time_stop·
  anticipatory_exit·close_confirm_break·news_invalidation·eod_flatten·position_store·keys·models.
- 대략 ~12파일.

## 불변식 / red line
- **SL no-retreat**: 롱 기준 SL은 올리기만(손실 회피 목적 확대 절대 금지). SL 폭 넓어지면 수량 축소.
- **손실 중 물타기 금지**(anti-martingale) · 불타기는 수익 중만 · 손실 단타→스윙 전환 금지.
- 청산은 kill_switch로 게이트되지 않음(보호 SELL 무조건 허용 — execute 발주 유일 지점 경유).
- lookahead 금지(종가확정 이탈 등 미래 봉 사용 금지).

## 귀속 스테이지
S5(관리·학습 이주 — shadow parity 보존).

## 미해결 설계 질문
- (없음 — 기존 관리 로직 이주. 신 관리 정책은 별도 트랙.)
