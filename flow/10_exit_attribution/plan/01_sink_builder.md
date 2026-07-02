# flow/10 ⑤ 수익학습 sink + builder 구현계획 (attended·order-path·학습루프 live 배선)

> 학습루프 **물리 단절** 복구의 마지막 조각. substrate ①②③④(스키마·attribution·efficiency·cohort) 완비
> ([[project-flow-substrate-track-20260621]]). ⑤=order_loop가 TradeEvent를 **emit**(sink) + events→ClosedTrade
> **builder** → cohort. 빌더는 sink payload 의존이라 보류됐던 것(원칙 A) → 이 plan이 payload 계약을 특정해 해소.
> ⚠️ order-path(fill 경로 가산 emit)·attended·검수 최상. 봇 off선 이 plan만. 19 청산→attribution→04 환류 연결.

## 1. 물리 단절 현황 (실측)
- 현 청산: `_apply_exit_fills`(order_loop)가 **gross realized P&L만** 남기고 exit_reason/MFE-MAE/비용분해/
  entry snapshot 폐기. 진입: `_build_position_on_fill`(:666)/`build_position`(:443)이 Position만 짓고
  scan-time feature·decision_ts 폐기. → 청산 후 "어느 셋업이 실제 돈 벌었나" 재구성 불가(학습 불가).
- substrate는 그릇만 있고 채워줄 sink 부재.

## 2. SINK — order_loop fill 경로 가산 emit (`trade_events.jsonl` append-only)
> **계약: 기존 fill/realized/포지션 경로 1bit 무변경**. sink는 순수 **가산 관측**(emit만, 결정 무영향).
| emit 지점 (order_loop) | 이벤트 | payload(EntrySnapshot/ClosedOutcome 필드) |
|---|---|---|
| `_build_position_on_fill` 각 fill(build·grow) | FILL/PARTIAL_FILL | qty·price·fill_id (멱등·체결 이력) |
| **entry BUY terminal**(has_working_buy=False·entry_applied_cum 최종) | **EntrySnapshot** | trade_id·symbol·side·entry_decision_ts·target_qty·entry_avg_fill_price(**최종 VWAP**)·initial_stop·initial_risk_per_share(=VWAP entry-stop)·setup_archetype·**feature_snapshot**(candidate provenance: market_regime/scan_profile/scout_score/rank/turnover — scan-time 동결)·policy_version(git_sha) |
> ⚠️ **EntrySnapshot은 entry-terminal에서 finalize**(첫 partial 아님): `_grow_position`이 VWAP 재도출하므로
> entry_avg_fill_price/initial_risk_per_share는 BUY가 terminal일 때만 최종(flow/09 §3.5 #2 정합·교차정합 충돌
> 해소). FILL 이벤트는 각 partial마다(이력), EntrySnapshot은 terminal 1회. **flow/09 governor와 동일한
> entry-terminal 게이트를 공유**(→ flow/ATTENDED_PROGRAM.md).
| manage stop raise(TRAIL/TIGHTEN_SL) | STOP_MOVED | new_stop·이전 stop (MFE/trail 추적) |
| manage exit 결정(FULL/PARTIAL_EXIT) | EXIT_SIGNAL | reason→ExitReason(§3)·exit_decision_ts |
| `_apply_exit_fills` 부분/완전 청산 | FILL/PARTIAL_FILL; **완전 청산→TRADE_CLOSED + ClosedOutcome** | exit_reason·exit_tier·closed_qty·exit_avg_fill_price·final_stop·holding_seconds·excursions(high_water→MFE/MAE)·giveback_r·pnl(`compute_pnl_attribution`) |
- **멱등**: 모든 event_id=`make_event_id(source, broker_order_id, fill_id, qty, price, ts)` → 재수신 no-op.
  정정은 overwrite 아니라 CORRECTION(correction_of) 이벤트.

## 3. reason → ExitReason 매핑 (실코드 verbatim·추정 금지·스키마 docstring 지시)
position_manager.py 실 reason → ExitReason:
- `stop_hit` → **current_stop==initial_stop이면 PROTECTIVE_STOP_HIT, > 면 TRAILING_STOP_HIT**(Position 두 필드로
  추가데이터 없이 분류·스키마 docstring 명시).
- `tp1_partial_breakeven_stop` → TAKE_PROFIT(exit_tier=TP1). `tp2_partial_start_trail` → TAKE_PROFIT(exit_tier=TP2).
- `trail_raise`·`hold`·`data_unreliable_hold`·`already_exited` → **exit 아님**(STOP_MOVED 또는 무이벤트).
- governor 배선 시(청사진 plan/02): time_stop→TIME_STOP·giveback armed-exit→PROTECTIVE_STOP_HIT(BE 레벨)·
  invalidation veto→SIGNAL_INVALIDATION·risk governor flatten→RISK_GOVERNOR_FLATTEN·stale 강제→DATA_STALE_FORCED_EXIT.
- 매핑은 `map_exit_reason(position_manager_reason, current_stop, initial_stop, governor_ctx)` 순수함수로
  추출(테스트핀·미매핑 reason은 UNKNOWN_RECONCILED_EXIT fail-loud 아닌 honest 라벨).

## 4. trade_id 도출 (entry → exits 페어링 키)
- 1 logical trade = 진입 BUY → 그 포지션의 청산(들). trade_id = **안정 키**(entry broker_order_id 또는
  symbol+entry_session+run_id). 진입·STOP_MOVED·EXIT·청산 이벤트 전부 동일 trade_id stamp → builder 페어링.
- 재진입(같은 symbol 새 진입)은 새 trade_id(stale-ledger 재진입 분리·[[project-stale-ledger-reentry-fix-20260612]] 정합).

## 5. BUILDER — events → ClosedTrade (순수·멱등)
- `build_closed_trades(events: Iterable[TradeEvent]) -> list[ClosedTrade]`: event_id dedup → trade_id 그룹 →
  EntrySnapshot(진입) + fills + ClosedOutcome(완전청산 시) 조립. status=OPEN(미청산)은 cohort 제외(round-trip 오염).
- 출력 ClosedTrade[] → `build_cohort_stats`(④·완비) → setup_archetype별 expectancy_R/SQN → 04 랭킹 환류
  (prior-first: 이론 prior→shadow 성과로 family 가중 조정). **빌더는 sink payload만 의존**(이 plan이 계약 고정 → dangling 해소).

## 6. 불변식
- **look-ahead 구조분리**: EntrySnapshot=진입 시점 동결(feature_snapshot=scan-time provenance·청산 후 값 절대 금지)·
  ClosedOutcome=청산 후. EntrySnapshot.__post_init__ look-ahead 가드 이미 존재.
- **멱등 append-only**: 재수신/재시작 no-op(make_event_id). 정정=CORRECTION.
- **honest-None**: MFE/pnl/excursions 산출 불가 시 None(날조 금지). exit_reason 미매핑=honest 라벨.

## 7. order-path 통합 제약 (audit 패턴·청사진 §3.5 동형)
- **기존 fill/realized/포지션/주문 경로 1bit 무변경**(sink=가산 emit·byte-identity). git diff로 실증.
- **fail-soft**: event emit/직렬화 실패가 order tick을 죽이면 안 됨(order_loop local catch 없음→supervisor crash) →
  emit을 try/except로 감싸 실패 시 honest 로그+skip(주문 보호 우선).
- emit은 manage/fill 경로 **후**(결정·체결 확정 후 관측) — 결정 전 emit이 결정에 영향 0.
- 비용분해(compute_pnl_attribution)·excursions는 manage 구간 네트워크 I/O 0(이미 가진 데이터로).

## 8. 검증 (order-path 최상)
- 전체 baseline + `/codex-safety`(fill/realized 경로 byte-identity·sink 가산성 실증) + ultracode Workflow
  deep-review(order-path 6렌즈·멱등·look-ahead) + builder 순수 단위테스트(events→ClosedTrade 멱등·OPEN 제외·페어링).
- attended·봇 가동(라이브 trade 생성)·SHADOW 측정 단계. 봇 off선 이 plan.
