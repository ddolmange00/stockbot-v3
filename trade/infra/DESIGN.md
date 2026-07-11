# trade/infra — 러너·supervisor·영속·notify sink·표면 export (횡단)

> S0 골격. 상세 설계는 S4(러너 단일화)·S6(운영표면 export)에서 채운다.

## 역할
파이프라인 오케스트레이션 횡단 계층. 단일 프로세스 러너(스캔·관측·주문 루프 통합)·supervisor·heartbeat·
crash-only 영속(4계층)·notify sink(telegram push)·운영표면 export(discord/telegram/dashboard가 소비할
주기 JSON 스냅샷·이벤트). "파이프라인을 돌리고·상태를 영속하고·표면에 내보내는" 배관을 소유.

## 입력 → 출력
- 입력: 각 흐름 폴더(observe~learn)의 상태·이벤트.
- 출력: ①data/ 영속(state·ledger·learning·observe 4계층) ②운영표면 export JSON 스냅샷(단방향 — 표면은
  파일만 읽음, 코어 import 0·KIS 키 0) ③telegram push(코어 내 sink).
- 인접 계약: 운영표면(discord/·telegram/·dashboard/)은 trade/ 밖 — infra가 export한 파일만 소비.

## 이주 소스 (engine/ 현 위치)
- `engine/orchestration/runtime/` (~15) — main·supervisor·order_loop·observe_loop·observe_scheduler·
  live_boot·heartbeat·run_context·run_mode·shadow_lifecycle·trade_journal_sink·transitions·candidate_state.
- `engine/orchestration/` — engine_registry·orchestrator·scan_profile.
- `engine/boundary/candidate_writer.py` — 구 candidate 파일 producer(파일경계 폐기 시 시나리오 큐/영속으로 흡수).
- 대략 ~17파일.

## 불변식 / red line
- **crash-only 영속**: 정상 종료와 크래시 재기동이 동일 복구 경로. data/ 4계층 경로 SSOT 모듈 1개(D5).
- **표면 export 단방향**: 코어 → JSON 스냅샷 → 표면(역방향 import·명령 주입 없음). 표면 코드는 KIS 키 0.
- **honest-blank vs broken-blank 구분**: export 스키마가 "데이터 미생산(정상 빈칸)"과 "배선 끊김(결함 빈칸)"을
  구분 표시(통점 e 완결 계약). export 소스 = durable 영속(loop 스냅샷 종속 금지).
- notify sink 안전계약 승계(BackgroundNotifier — 보호 SELL 전 블록 차단·비차단 push).
- 비밀값 로깅·출력 금지. atomic write.

## 귀속 스테이지
S4(러너 단일화·영속 4계층), S6(운영표면 export 디커플·honest/broken-blank).

## 미해결 설계 질문
- candidate_writer(구 파일 producer)를 시나리오 큐 in-process 전환 시 완전 폐기할지, 운영표면 export의 한
  소스로 흡수할지 → S4/S6 확정.
- export 스냅샷 주기·스키마(크립토 crypto_dashboard_state 패턴 참조) → S6에서 표면 요구와 함께 확정.
