# S4 research — 진입·집행 직결 (2026-07-11)

> opus researcher 2트랙(A: 러너·이주 지형 / B: 파일경계·시나리오 큐) → Fable lead 판정. file:line 근거는
> 트랙 보고(세션 산출) — 본 문서가 박제 SSOT.

## §1. 확정 사실
1. **루프 상하 구조**: order_loop이 observe_loop의 런타임 빌더·read-path(AUTH·BALANCE·RECONCILE·SNAPSHOT·
   dry-run entry)를 직접 import — read-path는 이미 단일. 구조분기 = 주문 제출·fill·assess·boot 복구뿐.
   **통합의 정답 = 브로커 어댑터 모드 게이트**(shadow=paper_broker 합성체결 | live=KisOrderClient 실제출) —
   U1 판정("paper_broker=브로커 어댑터의 한 모드")과 정합.
2. **관리 로직 이원 구현(최대 리스크)**: shadow_lifecycle(193KB 반사실 엔진) vs order_tick+position_manager —
   결정핵(position·risk·entry_decider·watcher)은 공유하나 생애주기 실행이 2경로. 어댑터 게이트로 수렴 필요.
3. **WatchQueue = 사문**(프로덕션 인스턴스화 0): 진입 전 워치 상태는 매 틱 candidate 파일에서 재구성·비영속.
   진짜 영속 = runtime_state.json의 ladder_triggers·pyramid markers. **시나리오 큐 = 사문 큐 대체 + ladder
   영속과 통합 수렴**(신규 시스템 아님).
4. **C1~C10 분류**: 본질 승계 = C3(스키마→큐 deser)·C6(만료→style-aware TTL)·C7/C8(데이터 안전 게이트) +
   조건부 C4(시장 라우팅). 파일경계 소멸 = C1·C2·C5·C9(C5의 "어제 계획 금지" 본질은 TTL+세션 게이트로,
   C2/C9는 crash-recovery deser 방어로 형태변경).
5. **candidate 파일 소비자 이원 대체**: 트레이더/렌즈 = in-process handoff(재로드·mtime 감지 소멸) /
   대시보드·discord = D4 export 아티팩트(별도 스키마·매수계약 아님). candidate_writer = enqueue + export writer
   2갈래 분해.
6. **크립토 큐 이식 매핑**: fcntl+atomic 영속·상태기계(V3는 archetype·chase band가 더 풍부 — 매트릭스와 통합)·
   2-leg(V3 ladder와 동형·공유 stop)·TTL(C6 승계)+**쿨다운(신규 획득)**·fire-after-save 멱등·진입후 abort 금지.
7. **러너 역의존**: 러너가 engine.position(8)·exit_attribution·strategy{trade_plan,strategy_spec}·
   signals.indicator_feed를 import — S4 컷오버에 동반 이주 필요.
8. **kis_order_client `_assert_can_trade` = `env!="paper"` 하드코딩**(:105) — live=prod 정합 시 로직 변경 발생.
9. **order_loop 3-fail = 해소 완료**(conftest hermetic fixture — HEAD 9730 passed·13s 무네트워크). S4 무관.
10. env 7파일·restart_bot.sh MODE 스위치·launchd 9종 실측 = S0 표와 일치. MODE=paper(KIS 모의 제출) 잔존 =
    two-trading-modes 위반 — S4 청산 대상.

## §2. lead 판정
| # | 판정 | 근거 |
|---|---|---|
| E1 | **S4/S5 경계 재조정**: position·exit_attribution·strategy{trade_plan,strategy_spec}·signals.indicator_feed를 S4에 편입(러너 컷오버 선결). S5 = measurement·thesis_store/tracker·learn 재배선만 잔류 | §1-7 |
| E2 | **Q2 집행**: 모드 = shadow(제출 0)\|live(prod 실계좌 제출) 딱 2개 — kis_order_client 게이트를 "live ∧ ENABLE_TRADING ∧ CONFIRM_LIVE"로 재작성(KIS 모의 제출 경로 폐기). **live 제출은 ENABLE_TRADING=false 기본으로 계속 잠김(실매매 금지 불변)**. 이 게이트 변경 = 안전코어 로직 변경 → **Grok 교차검수 의무**(MASTER §5 예외 절차) | owner 기결정(feedback-two-trading-modes)·§1-8 |
| E3 | 시나리오 큐 = trade/entry 소유(`data/state/scenario_queue.json`·paths.py) — WatchQueue+candidate_loader 폐기, ladder_triggers 영속과 통합, 크립토 불변식 승계(zone 도달 전 발주 금지=R4·fire-after-save·진입후 abort 금지·쿨다운) | §1-3·6 |
| E4 | 브로커 어댑터 seam = trade/execute `BrokerAdapter`(shadow=paper_broker\|live=kis) — shadow_lifecycle 반사실 관리를 order_tick 단일 경로로 수렴(구조분기→게이트분기 붕괴). 결정핵 공유 유지 | §1-1·2 |
| E5 | 대시보드/discord 소비 = S6까지 **과도기 export 유지**: 러너가 기존 candidate 파일 포맷을 export 아티팩트로 계속 산출(경계 아님·표시용) → S6에서 D4 스키마로 교체(표면 무중단) | §1-5 |
| E6 | 슬라이스 = 트랙A ⑥ 채택(S4-1 execute 하부 → S4-2 risk MOVE-BI → S4-3 entry/activation → S4-4 큐 → S4-5 역의존 편입 → S4-6 러너 단일화 🔴 → S4-7 런처·env). 🔴 지점(kis_order_client·risk byte-identical·큐 시맨틱·러너)은 v3-safety+Grok | §7-8⑤ |

## §3. 슬라이스 (plan.md 계약화) — 검증은 각 슬라이스 오프라인 완결 후 전면 교체(도리 B)
