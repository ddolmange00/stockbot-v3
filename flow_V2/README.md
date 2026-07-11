# flow_V2 — V3 시스템 재설계 캠페인 (2026-07-11 착수)

> **owner 지시(2026-07-11)**: "trade 폴더 내에서 바로 스캔→트레이드가 한 번에. discord/telegram/dashboard는
> 별도 폴더로 분리 운영. 크립토 프로젝트처럼 재설계. 설계·지휘=Fable, 구현=opus 서브에이전트. 뼈대부터."
>
> **설계 SSOT = [`00_MASTER_PLAN.md`](00_MASTER_PLAN.md).** 기존 `flow/`는 구 설계 아카이브로 보존(수정 금지),
> 각 스테이지 research.md가 필요한 문서를 흡수·승계한다.

## 캠페인 규율 (CRYPTO_PROJECT flow_V2 규율 이식)

1. **3파일 규율**: 각 스테이지 = `flow_V2/NN_<stage>/` 폴더에 `research.md`(조사 사실·file:line) →
   `plan.md`(계약 8항목·슬라이스) → `result.md`(검증 출력 인용·잔여위험 귀속) 누적. 다음 세션이 그 지점에서 이어받는다.
2. **전면 교체 도리** (전역 §9② = 크립토 도리 B): 구 시스템 살려두고 신 로직 병행 관측(shadow/record-only) 이행
   금지. 검증(pytest·REFUTE·replay)은 **교체 전 오프라인** 완료 → 기존 파일 수정 또는 삭제-후-신규로 갈아엎기 →
   교체 후 구 코드·플래그 잔존 0.
3. **안전 불변식은 교체의 제약**(교체 대상 아님): MASTER §3 참조. 안전코어(risk·kill_switch)는 byte-identical 이주만.
4. **작업 체제**: Fable(lead) = 설계·지휘·검수 ground-truth / opus coder ×N = 슬라이스 구현(워크트리 격리) /
   opus researcher = 스테이지 research.md. 검수 = safety-auditor·quant-reviewer 선행 + order-path는 Grok 교차(고위험 예약).
5. **세션 단위 = 스테이지(또는 슬라이스) 1개** 완결(자료조사→계획→구현→검수→커밋). 한 세션 두 스테이지 금지.
6. **이주 = 재설계·업그레이드, 재배치 아님(owner 2026-07-11 #2)**: 각 단계는 신 구조에 맞는 파일을 새로
   만들며 변형·보완·최적화한다. migration_map = 로직 유실 방지 인벤토리(커버리지 추적용). 예외 = 안전 불변식
   구현체만 거동 보존(MASTER §5 이주 철학).

> 외부 아이디어 차용 등록부 = [02_external_ideas.md](02_external_ideas.md) (owner 트위터 좋아요 검증 2026-07-11 —
> 눌림목 3-tier→S3·Signal 인터페이스→S3·거래량 피벗/역할반전→S1·위생감사 레시피→S7. aibrain LEDGER §1 동기 등재).

## 진행 현황

| 스테이지 | 내용 | 상태 |
|---|---|---|
| S0 | 뼈대 확정: trade/ 트리·이주 지도·env/키 지도 (D1 방화벽 재정의 ✅owner 승인 2026-07-11) | ✅ ([01_S0_skeleton/result.md](01_S0_skeleton/result.md)) |
| S1 | 커널·관측·좌표 재설계 (shared·observe·levels — W1 이주+W2 업그레이드) | ✅ ([03_S1_kernel_observe/result.md](03_S1_kernel_observe/result.md) · rate probe는 평일 장중 독립 태스크) |
| S2 | 워치리스트 1급 SSOT (등록/제거 기준·universe seed·영속·러너 활성) | ✅ ([04_S2_watchlist/result.md](04_S2_watchlist/result.md)) |
| S3 | 전략 결정핵 통일 (2단 라벨·매트릭스 SSOT·regime canonical·Signal 계약·시나리오 보장·눌림목 신설+진입권한) | ✅ ([05_S3_strategy_core/result.md](05_S3_strategy_core/result.md)) |
| S4 | 진입·집행 직결 (큐 경계 컷오버·E2 게이트·단일 러너·RunMode.LIVE — v3-safety+Grok 교차) | ✅ ([06_S4_execution/result.md](06_S4_execution/result.md)) |
| S5 | 관리·학습 재설계 (plant 센서·fill SSOT·큐 원장·hard gate·벌크 이주) | ✅ ([07_S5_manage_learn/result.md](07_S5_manage_learn/result.md)) |
| S6 | 운영표면 분리 (dashboard export 디커플·discord 무키·telegram sink·수동 워치 명령) | ✅ ([08_S6_surfaces/result.md](08_S6_surfaces/result.md)) |
| S7 | 구조 청산·재기준선·shadow 재가동 검증 | ✅ ([09_S7_cleanup/result.md](09_S7_cleanup/result.md) · 장중 실관측만 평일 이월) |
