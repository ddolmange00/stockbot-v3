# flow/10 ⑥ order_loop call-site emit 배선 — 구현계획 (attended·order-path·최고위험)

> stage 10 마지막 조각. 순수 레이어(map_exit_reason·build_closed_trades·TradeJournalWriter·ENTRY_SNAPSHOT
> 계약·round-trip 증명)는 완비(`c1f7842`·`59ec00a`). 남은 것 = **order_loop fill/manage/exit 경로가 TradeEvent를
> emit(sink)**. 19 청산→attribution→04 환류 물리 배선의 마지막. 01_sink_builder.md 의 §2 sink 표를 실코드 정독으로 확정.

## 0. 불가침 계약 (검증 게이트)
- **기존 주문/체결/realized/포지션 경로 1bit 무변경**(가산 emit). git diff로 실증.
- **fail-soft**: emit 실패가 order tick을 죽이면 안 됨(order_loop local try 없음→supervisor crash). 모든 emit
  호출을 phase에서 try/except로 감싼다(주문 보호 우선·flow/10 §7).
- emit은 결정·체결 확정 **후** 관측(결정 전 emit 0 → 결정 영향 0).
- **멱등**: event_id = `make_event_id(source, order_id, fill_id, qty, price, ts="")` — ts는 식별에서 제외(stable
  identity), 재관측/재시작 시 동일 fill=동일 id=dedup. TradeEvent.ts = 관측 시각(정보용·hidden-clock 금지→틱 now 주입).

## 1. 아키텍처 — helper 본문 무접촉, phase 합성층 격리
**세 order-path helper 본문은 byte-identical(편집 0)**: `_build_position_on_fill`(D')·`_apply_exit_fills`(D'')·
`_manage_position`(F). emit은 전부 신규 `TradeJournalSink`(별 모듈)와 phase의 가산 호출로 격리.

신규 `v3_trader/runtime/trade_journal_sink.py` — `TradeJournalSink`:
- `engine.exit_attribution.TradeJournalWriter`(I/O) + `make_event_id`/`map_exit_reason` + trade_journal 레코드 래핑.
- cross-tick 페어링 상태 보유(LoopLedger 무변경): `trade_id_by_symbol`·`finalized_entry_orders`(set)·
  `exit_reason_by_order`(SELL order_id→reason)·`entry_ctx_by_trade`(trade_id→{entry_decision_ts·arrival·feature}).
- 메서드: `observe_protect(...)`·`observe_sync(...)` — phase가 호출. 모든 emit fail-soft(내부 + call-site 이중).

order_loop.py 변경(최소·가산):
1. `order_tick(..., journal: TradeJournalSink | None = None)` 기본 None(standalone/기존 테스트 무emit).
2. `journal` + 틱 `now` 를 `_tick_sync`·`_tick_protect`에 전달.
3. `_tick_sync`: D'' 직전 `pre_exit_positions = dict(managed)`(frozen 스냅샷) → D'/D'' 후
   `journal.observe_sync(rt, managed, fill_rows, exit_fills, pre_exit_positions, now)` (try/except).
4. `_tick_protect`: manage 루프 직전 `pre_manage_stops = {s:p.current_stop}` → 루프 후
   `journal.observe_protect(rt, managed, manage_evals, exit_submissions, pre_manage_stops, now)` (try/except).
5. `run_order_loop`: `journal = TradeJournalSink(runtime.partition.log_dir)` 생성 후 매 order_tick 전달
   (alerts.jsonl·risk_score.jsonl 형제 위치 = `partition.log_dir/trade_events.jsonl`).

## 2. emit 매핑 (실코드 가용 데이터 기준)
**observe_protect**(PROTECT phase):
- exit_reason 스탬프: `exit_submissions` submitted 행(action∈{full_exit,partial_exit,stale_protective_exit})의
  `osm_order_id → reason` 저장(청산 fill 시 ClosedOutcome용·SELL sidecar는 decision=None이라 reason 미운반=실측).
- **STOP_MOVED**: `manage_evals` action∈{TRAIL,TIGHTEN_SL} ∧ `new_stop_loss > pre_manage_stops[sym]`(raise만)
  → payload{new_stop, prev_stop}. trade_id=trade_id_by_symbol[sym].
- **EXIT_SIGNAL**: `manage_evals` would_exit → `map_exit_reason(reason, current_stop, initial_stop)` → payload
  {exit_reason, exit_tier, exit_qty, reason}. (builder round-trip 미사용=경로분석용.)

**observe_sync**(SYNC phase, D'/D'' 후):
- trade_id 배정: `fill_rows` built∧¬grown(첫 build) → `trade_id_by_symbol[sym] = osm_order_id`(진입 BUY id=안정·유일).
- **FILL/PARTIAL_FILL**: `fill_rows` built/grown 행 → payload{side=LONG, qty=cum, price_krw=fill_price, fill_id=order_id}.
  order terminal(osm)→FILL, 아니면 PARTIAL_FILL. id=make_event_id("entry_fill",order_id,None,qty,price,"").
- **ENTRY_SNAPSHOT**(terminal 1회): osm BUY terminal ∧ sym∈managed ∧ trade_id 有 ∧ ¬finalized →
  managed[sym](최종 VWAP entry_price·initial_stop·per_share_risk·qty_initial) + sidecar.decision
  (decided_at_utc·qty·entry_price=arrival·rvol_band·activation_state·risk_score) → EntrySnapshot. finalized 등록·
  entry_ctx 저장. (market=UNKNOWN·setup_archetype=None — loop 레벨 provenance 부재=honest.)
- **exit FILL**(SELL) + **TRADE_CLOSED**: `exit_fills` 행 → SELL FILL emit. closed=True 행 →
  pre_exit_positions[sym](entry_price·current_stop=final·high_water·per_share_risk·qty_initial) + entry_ctx +
  exit_reason_by_order[order_id] + realized → ClosedOutcome → TRADE_CLOSED. trade_id/ctx/reason clear(재진입 분리).

## 3. honest-None 범위 (1차·날조 금지·원칙 honest)
- excursions: MFE만 `high_water_price`에서 파생(§2.2 단일출처). MAE/bar=경로 미보존→None(loop는 틱당 1스냅샷).
- pnl: `compute_pnl_attribution`에 realized_gross(=loop realized)·entry/exit avg·target/closed_qty·
  initial_risk 전달. 비용(commission/STT) loop 미보유→realized_net/R=None(추정 금지). paper_gross=arrival 有 시.
- holding_seconds: entry_decision_ts(ctx)↔exit ts wall-clock 차. ts 없으면 None.
- exit_reason 미페어링(reason 부재)→ClosedOutcome.from_dict default UNKNOWN_RECONCILED_EXIT(honest).

## 4. ManageContext 메타(bars_held·mfe_r·atr) — **이 슬라이스서 보류(원칙 D)**
ATTENDED §2.4가 "한 번에 확장"을 말하나 **소비자=governor(flow/09 time_stop/giveback)=별 슬라이스(봇 가동 게이트)**.
지금 추가하면 _manage_position이 채워야 하나(bars 추적·atr feed) 소비자 0 → dangling. flow/10 emit은 MFE를
high_water에서 직접 파생(§2.2)·holding_seconds는 wall-clock → ManageContext 불요. → **governor 슬라이스서
producer+consumer 함께 확장**(현 슬라이스 deviation·owner 통지). entry-terminal "계약"은 osm.is_terminal +
sink.finalized_entry_orders(멱등)로 flow/10 절반 구현(governor가 같은 신호 재사용·드리프트 0).

## 5. 검증 (order-path 최상·자체 스택만 — Codex 금지=owner)
- git diff: 세 helper 본문 편집 0(byte-identical·hunk 전부 helper 밖) + order_tick/phase/run_order_loop 가산 라인만.
- 전체 baseline 4421→4438 회귀 0 + ruff clean. 신규 17 테스트: 진입→FILL→ENTRY_SNAPSHOT→stop raise→
  STOP_MOVED→청산→TRADE_CLOSED→trade_events.jsonl→build_closed_trades→ClosedTrade(물리 학습경로 E2E) +
  order_tick 2틱 실 pop TRADE_CLOSED(pre_exit capture-before-pop) + journal=None/예외 가산성·fail-soft(이중).
- **deep-review(7렌즈 find→refute→completeness) + thinking-models(pre-mortem/red-team) 완료**. 모델-독립
  교차 없음(Codex 금지=owner) → 잔여위험 명시. 적출 후 반영:
  - **scale-out realized 누락(MAJOR→fix)**: ClosedOutcome 가 전 leg 누적(closed_qty·realized_gross·exit VWAP).
  - **cumulative-fill double-count(검토 중 자체 fix→refute NOT_A_BUG)**: FILL 을 주문-terminal 1회만 emit.
  - **orphan/restart 페어링(MAJOR→untracked-skip 으로 메커니즘 무력화→refute MINOR)**: trade_id 없으면 청산
    미emit(orphan 0). 잔여=cross-session 미저널 honest 한계(§4).
  - **STOP_MOVED breakeven 누락(MINOR→fix)**: action 무관 new_stop>prev 면 emit(TP1 breakeven 포착).
  - **exit_reason_by_order unbounded(MINOR→fix)**: partial leg terminal 시 prune.
  - **entry_decision_ts write-read 비대칭(MINOR→fix)**: 빈 ts 면 skip(builder reject 전 차단).
  - **cohort 비활성(MINOR)**: setup_archetype/비용 미배선 → cohort 0(설계상 honest·post-launch). §4 명시.

## 6. 정직한 한계 (post-launch 후속 — 이 슬라이스 범위 밖)
1. **물리경로(writer→file→builder→ClosedTrade)는 배선·E2E 증명**. **cohort→04 랭킹 환류는 아직 비활성**:
   ``setup_archetype``(loop 미plumb)·``realized_r``(KR 비용 미배선→net None) → build_cohort_stats 전부 필터.
   → 후속 슬라이스: setup_archetype 결정-경로 plumbing + KR 비용 모델(원칙 G·forward 측정).
2. **cross-restart/overnight(swing) trade 미저널**: 페어링 in-memory. day-sleeve(intraday) 완전 동작.
   swing 저널은 durable 페어링 bridge(boot rehydrate→EntrySnapshot 재구성) 필요.
3. **excursions(MFE/MAE)·giveback_r None**: loop 가 틱당 1스냅샷(경로 미보존). 봇 가동 후 path 추적 enrich.
4. **모델-독립 교차 부재**: Codex 금지(owner) → byte-identity 증명 + 자체 7렌즈로 보강, frontier 교차는 없음.
