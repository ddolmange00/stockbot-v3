# S4 — 진입·집행 직결 (계약)

> research = [research.md](research.md) (판정 E1~E6). **order-path 최대 수술 — 검수 최상 강도**(safety-auditor +
> 🔴 지점 Grok 교차 의무: kis_order_client 게이트·risk byte-identical·시나리오 큐 시맨틱·러너 단일화).

1. **목표 결과**: ①trade/{entry,risk,execute,manage,infra}에 실코드(러너 포함 — E1 편입분까지) ②candidate
   파일 프로세스 경계 소멸(스캔→큐 in-process 직결·C3/C6/C7/C8 승계·표시용 export는 과도기 유지 E5)
   ③시나리오 큐 영속(`data/state/scenario_queue.json` — 사문 WatchQueue·candidate_loader 폐기·ladder 통합·
   크립토 불변식 승계) ④단일 trade-tick 러너(브로커 어댑터 모드 게이트 shadow|live — shadow_lifecycle 이원
   수렴) ⑤모드 = shadow|live 2개(KIS 모의 제출 폐기·**live는 ENABLE_TRADING=false 기본으로 잠김**)
   ⑥env/trade.env 단일 + 무키 표면 가드 + restart_bot 단일 spawn(launchd 9→축소).
2. **검증**: 슬라이스별 pytest 오프라인 완결(경계 테스트 재작성 → 실패집합 ⊆ 비교 R2) + 안전 불변식 증명
   (risk/kill_switch byte-identical·발주 유일 지점·fire-after-save 멱등·진입후 abort 금지·boot HALT/clamp 보존)
   + safety-auditor 검수 + 🔴 Grok 교차 + 부팅 스모크(shadow 모드 기동·주문 0 확인).
3. **제약(red line)**: ENABLE_TRADING+CONFIRM_LIVE 이중 게이트·kill_switch fail-safe·risk evaluate 단일
   초크포인트·발주 유일 지점 = **교체의 제약**(개선은 Grok 게이트 통과 후만). 실매매 금지 불변(shadow 기본).
   zone 도달 전 발주 금지(R4 승계). look-ahead 계약 보존.
4. **경계**: 쓰기 = trade/*·engine/{entry,activation,risk,position,orchestration,boundary,exit_attribution,
   strategy,signals(indicator_feed)}(이주·삭제)·v3_discord/scan_runner.py(러너 흡수)·scripts/restart_bot.sh·
   launchd·env_loader(가드 재작성)·tests/. env/ 실파일(비밀값) 무접촉 — 신 env 파일은 example만.
5. **반복 전략**: E6 슬라이스 순서(1→2→3→4→5→6→7). 병렬은 1·2·3까지(파일 분리), 4 이후 순차. 슬라이스마다
   커밋. 러너(6)는 단일 세션 완결 후 즉시 교체(관측-병행 금지).
6. **완료 조건**: 1의 ①~⑥ + 2 검증 출력 + safety-auditor verdict + 🔴 Grok verdict + result.md + 커밋.
7. **일시정지**: 안전 불변식 byte-diff 발견(의도 외)·boot 복구 시맨틱 변화·발주 지점 2개 이상 검출 시 STOP.
   같은 blocker 3연속 = 아키텍처 재검.
8. **증거**: result.md.

## 점화 게이트 (S4 종합검수 후속 — live 전환 전 필수)

1. **TR_ID side-귀속 probe**: prod 계좌에서 1주 far-touch LIMIT BUY 제출 → 일별 체결내역에서 side(매수/매도)
   실검증 → 즉시 cancel. PROD_TR_IDS 의 매수/매도 코드가 실제 side 로 귀속되는지 라이브 확인(principle A —
   현재 V->T 관례 파생값은 미검증). probe 실패 시 live 잠금 유지.
2. **state/paper 잔존 durable 검사**: live 전환 전 `shared/state/live/` 파티션이 clean(구 paper 레코드
   미혼입)인지 + run_id 가 `live-*` 스탬프인지 확인(F5 파티션 방화벽 — 물리 disjoint 실증).
3. **Grok + v3-safety verdict 병합 완료**: order-path 최상 강도 검수(kis_order_client 게이트·risk
   byte-identical·시나리오 큐 시맨틱·러너 단일화)의 두 verdict 가 병합·잔여 S0/S1 0 확인 후에만 점화.
4. **지표피드 env 게이팅 재검(fix 세션 적발 latent)**: observe_loop.py:707 지표피드가 `env=="paper"` 게이트 —
   LIVE 부팅 시 NullIndicatorFeed(rvol/atr 0 → 진입 억제) 가능. 점화 전 env 게이팅을 모드-정합으로 교정.
