# flow/10 plan 03 — D0 faithful-shadow 청산 라이프사이클 (구현 계획)

> 신설 2026-06-27. DATA_LIFECYCLE §5 **D0**(선결·owner 확정)의 구현 plan. 봇-off·order-path 인접(순수
> deciders·journal 재사용·**주문 0**). 한 슬라이스/세션. 상위 SSOT = `flow/DATA_LIFECYCLE.md` §5 D0 / §7.
> ⚠️ 이 문서는 **설계·구현계획**(코드 0). 실제 구현은 별 세션·슬라이스별 자체+Codex(가용 시) 적대검수.

---

## 0. 목표 (한 줄)

`observe_loop`(런처 기본 `MODE=shadow`)는 현재 **진입-측 shadow만** 한다(`would_trigger` 패스별 기록·
포지션 0·청산 0). D0 = 여기에 **반사실(counterfactual) 포지션 진입→관리→청산 전 라이프사이클**을 가산해,
가짜 호가창 없이 **실관측가**로 would-have-traded 결과를 `trade_events.jsonl`(counterfactual 파티션)로
흘려 cohort 학습 데이터를 생성한다. D1~D3(archetype·비용·runner)의 **선결**(이게 없으면 죽은 배선).

---

## 1. 현 상태 grounding (실코드 file:line — 추정 0)

| 사실 | 근거 |
|---|---|
| observe = 순수 read-only·주문 0·**포지션 관리/청산 없음** | `observe_loop.py:761-762`("positions are the order loop's domain")·`:846`(`positions=()`)·`:831`(`daily_pnl_krw=0.0`) |
| would_trigger = activated ∧ triggering ∧ gate | `observe_loop.py:655` |
| 패스 가격 출처 = `obs.feed.get_snapshot(s)` → `PriceSnapshot.price` | `observe_loop.py:532`·`feed_models.py:18-30`(`price: float`·`has_finite_price()`) |
| 패스 간 **포지션 상태 영속 0**(reports/cache/scheduler만) | `run_observe_loop` `observe_loop.py:864-1036` |
| `TradeJournalSink`은 `order_loop.py:3367` 단 1곳(=paper) 생성·observe 부재 | grep 검증(DATA_LIFECYCLE §5 D0 CRITICAL) |
| 기존 sink `observe_sync/observe_protect`은 **order_loop 구조 결합** | `trade_journal_sink.py:163,100`(`rt.observe.osm.all_orders()`·`rt.sidecar`·`FillBuildRow/ExitFillRow/ManageEvalRow/ExitSubmissionRow`) |
| **position deciders 전부 broker-free 순수함수** | `position_manager.manage(Position, ManageContext(last_price,data_ok))→ManageResult`(`position_manager.py:47`)·`stop_manager`·`take_profit_manager`·`time_stop` 전부 가격/상태만 |
| Position = frozen·자가검증(per_share_risk·raise-only·qty) | `engine/position/models.py:79-125` |
| observe `main()`은 `build_live_runtime` → **mode=PAPER 하드코딩** | `observe_loop.py:1234`·`live_boot.py:169`("single live mode in 5D") |
| RunMode.COUNTERFACTUAL 존재하나 "offline-only replay over recorded real results"로 정의 | `run_mode.py:64-78` |
| 파티션 = `<root>/<mode>/` 물리 분리·sentinel·fail-closed boot guard(V2 dual-ledger 死 교훈) | `run_mode.py:1-25,133-233` |
| candidate 필드(반사실 진입·D1용) | `candidate_schema.py:238`(`allowed_playbooks`·`candidate_types`·`activation_required`·`market_cap_krw`·`scenario_entry/stop/target`) |
| watcher 출력 | `watch/models.py:19-31`(`WatchResult.intent/limit_price/trigger_ref`) |
| EntrySnapshot.setup_archetype 필드 이미 존재 | `trade_journal.py:214` |

---

## 2. 핵심 설계 결정 (4)

### DD-1 — 순수 deciders **그대로** 재사용 (faithful mirror, 새 manage 로직 금지)
반사실 관리는 `PositionManager.manage(pos, ManageContext(last_price=snap.price, data_ok=True))`를 **order_loop와
동일하게** 호출한다(stop_hit/tp1/tp2/trail). ⚠️ **time_stop·arm_breakeven_stop은 D0에서 배선 안 함** — 이 둘은
순수 deciders로 존재하나 **order_loop의 현 live manage에도 미배선**(flow/09 governor SHADOW·post-launch). D0가
미배선 governor를 추가하면 "현 라이브의 충실한 반사실"이 아니라 "더 부유한 가설"이 되어 측정이 오염된다. →
**D0 = 현 `PositionManager.manage`가 하는 것의 정확한 거울**. governor 슬라이스는 별도(flow/09·봇 가동 후).
근거: 두 Explore 매핑(deciders 전부 broker-free·time_stop은 order_loop 미사용)·ATTENDED_PROGRAM(ManageContext
메타 보류). **✅ 직접 검증(2026-06-27 메인·맹신금지)**: order_loop `_manage_position`이 `rt.position_manager.manage(
position, ManageContext(last_price=snapshot.price, data_ok=True))` 호출(`order_loop.py:964-965`) — shadow 제안 시그니처와
**byte-identical**. `position_manager.manage`는 breakeven_stop/trail_stop/scale_out_qty/tp_target만 사용(`position_manager.py:35-36,85-113`)·
time_stop/arm_breakeven_stop **미호출**. `ManageContext`=`(last_price, data_ok)`만(`models.py:128-132`·bars_held/mfe_r 없음)
→ time_stop이 구조적으로 미배선임을 확정.

### DD-2 — 신규 thin shadow 이미터 (order_loop-결합 sink 메서드 **재사용 안 함**)
기존 `observe_sync/observe_protect`는 OSM·sidecar·OrderRecord·`*Row` dataclass에 결합 — shadow엔 이것들이 **없다**
(반사실은 KIS fill·주문 0). 이걸 재사용하려면 OSM/sidecar/OrderRecord를 **위조**해야 함(취약·임피던스 불일치).
→ **신규 모듈**(예: `engine/orchestration/runtime/shadow_lifecycle.py`)이 **계약과 substrate만 재사용**:
`TradeJournalWriter`(=sink 내부 `_writer` `trade_journal_sink.py:78`과 동일 클래스)·`EntrySnapshot`·`ClosedOutcome`·
`TradeEvent`·`make_event_id`·`compute_pnl_attribution`·`map_exit_reason`. order_loop-특화 glue(`*Row`·OSM 읽기)는
**미사용**. 이점: ①결합 0 ②shadow는 candidate를 직접 보유 → D1 `setup_archetype=allowed_playbooks[0]` **native
stamp** ③D2 비용도 native 적용 ④sink와 동일 event 스키마(builder round-trip 호환).

### DD-3 — 반사실 fill 가격 = **실관측가** (시뮬 broker 금지, D0 owner 결정)
모든 반사실 체결가 = 트리거/청산 감지 패스의 `snap.price`(market-style). stop_hit FULL_EXIT은 stop을 깬
**관측가**로 체결(gap-through 현실 반영·날조 금지). TP PARTIAL_EXIT은 target≤관측가인 관측가로 체결. ⚠️
QUEUE/PULLBACK_LIMIT intent의 limit-fill 정밀모델(가격이 limit에 실제 도달했을 때만 체결)은 **v2 정밀화**로 연기 —
D0 v1 = would_trigger 패스의 관측가로 시장 진입(honest 근사·문서 명시). slippage는 관측가에 미반영 → D2에서 별도
모델(DATA_LIFECYCLE §5 D2 line 131).

### DD-4 — in-memory shadow book (cross-restart/swing = D7)
반사실 포지션 store는 in-memory(기존 sink의 in-memory 페어링 `trade_journal_sink.py:80` 선례·동일 한계). 종목당
동시 1 반사실 포지션(order_loop already-managed gate 거울). **intraday day-sleeve = 완전 동작**. 재시작/overnight
swing 페어링 = **D7**(durable bridge·다음 슬라이스·DATA_LIFECYCLE §7-2). D0는 정직 경계를 sink와 동일하게 둔다.

---

## 3. ⚠️ owner 결정 필요 — 파티션 방화벽 (안전-크리티컬·V2 死 교훈)

**문제**: observe는 `build_live_runtime`로 **PAPER 파티션**에 부팅된다(`live_boot.py:169` 하드코딩). 런처
`MODE=shadow`도 실제로는 paper 파티션. 반사실 trade_events를 `runtime.partition.log_dir/trade_events.jsonl`로
쓰면 = `shared/logs/paper/trade_events.jsonl` = **실 paper order_loop의 trade_events.jsonl과 같은 파일 경로**
(`order_loop.py:3367` 동일 경로). 실 paper 체결과 반사실 would-have를 한 원장에 섞는 것 = **V2가 죽은 그
dual-writer-one-ledger 오염**(run_mode 방화벽이 막으려던 바로 그것 `run_mode.py:3-4`).

**권고(메인 판단)**: faithful-shadow를 **COUNTERFACTUAL 파티션**으로 라우팅 → `shared/logs/counterfactual/
trade_events.jsonl`(paper와 물리 disjoint·방화벽 정신 보존). 필요 변경:
- COUNTERFACTUAL 정의를 "offline replay over recorded results"에서 **"실주문 0인 모든 반사실 run(offline
  replay ∨ live shadow)"**으로 **확장**(run_mode.py docstring·semantics).
- `build_live_runtime`에 `mode` 파라미터화(또는 counterfactual boot 경로 추가) — 현재 PAPER 하드코딩.
- 런처 `MODE=shadow` → observe를 counterfactual 파티션으로 부팅.
- 부작용 검토: observe가 partition에 쓰는 것 = reconcile/alerts log(`observe_loop.py:1239,1246`)뿐(dashboard·
  observation_history·heartbeat은 **shared ROOT**·파티션 아님 `:1296-1304`). rvol_band는 observe가 **read-only**
  (`build_observe_runtime` `:455-457` "dry-run writes nothing") → counterfactual partition에선 fallback threshold
  (영향 미미·dry-run rvol은 이미 honest-0). ⇒ observe를 counterfactual로 옮기는 충격 = 작음.

**왜 owner인가**: run_mode 방화벽 semantics(COUNTERFACTUAL 정의 확장)는 V2 死 교훈의 키스톤 = 안전-크리티컬.
대안(shadow를 paper 파티션에 쓰기)은 V2 오염 재도입 = 받아들일 수 없음 → 권고는 counterfactual. **owner
사인오프 후 구현**(이 결정이 D0-S1의 첫 단계).

---

## 4. 컴포넌트 설계 (신규 `shadow_lifecycle.py`)

### 4-1. `ShadowBook` (반사실 store + 이미터)
- 상태: `positions: dict[str, Position]`(symbol→반사실 포지션)·`trade_id_by_symbol`·`entry_ctx_by_trade`(holding/leg
  누적)·`_writer = TradeJournalWriter(counterfactual_log_dir)`. **모두 in-memory**(DD-4).
- `trade_id` = 결정론 유일 id(예: `f"{run_id}:{symbol}:{entry_seq}"`·재진입=새 seq=새 trade_id). ⚠️ `Math.random`/
  wall-clock 금지(결정론)·진입 패스 식별자에서 도출.

### 4-2. 진입 (`observe_step` 내·would_trigger 처리)
패스의 candidate 중 `would_trigger=True` ∧ symbol이 book에 없음 ∧ `scenario_stop`로 `per_share_risk =
entry − scenario_stop > 0` 성립 시:
- `entry_price = snap.price`(관측가·DD-3).
- `qty` = **nominal fixed-R 사이징**(config R예산 / per_share_risk·`risk_sizer` 순수 재사용). R-multiple cohort
  지표는 scale-invariant이므로 nominal R은 측정 노브(KRW net은 qty 의존이나 net-R 재정규화). ⚠️ risk_sizer 시그니처
  실측 후 배선(원칙 A).
- `Position(...)` **직접 생성**(frozen·__post_init__ 검증): `initial_stop=scenario_stop`·`current_stop=initial_stop`·
  `high_water_price=entry_price`·`state=INITIAL_RISK`. (build_position은 PaperFill+EntryDecision 요구 → shadow엔
  없음 → 직접 생성으로 위조 회피.)
- emit: **ENTRY_SNAPSHOT**(setup_archetype=`candidate.allowed_playbooks[0]` if present — D1 native·D0는 placeholder
  None 두고 D1에서 채움도 가능·아래 §6 슬라이스 참조) + 진입 **FILL**.
- book에 등록.

### 4-3. 관리 (book의 각 열린 포지션·이번 패스 priced)
- `result = position_manager.manage(pos, ManageContext(last_price=snap.price, data_ok=True))`(DD-1).
- 적용(반사실·관측가 체결):
  - **HOLD/TRAIL**: `replace(pos, current_stop=result.new_stop_loss, high_water_price=result.new_high_water,
    state=result.new_state)`. stop 상향(`new>prev`) 시 **STOP_MOVED** emit.
  - **PARTIAL_EXIT**(tp1/tp2): 관측가 부분 체결 → `qty_open` 감소·stop raise·state 전이. **EXIT_SIGNAL** + 부분
    **FILL** emit·`closed_qty_sum`/`exit_notional_sum` 누적(전 leg 충실·sink `:233-237` 거울).
  - **FULL_EXIT**(stop_hit): 관측가 전량 체결 → **EXIT_SIGNAL** + **FILL** + **TRADE_CLOSED**+`ClosedOutcome`
    (gross·D0; net은 D2) emit. book에서 제거(페어링 clear·재진입=새 trade_id·[[project-stale-ledger-reentry-fix-20260612]] 정합).
- ClosedOutcome 조립 = `compute_pnl_attribution`(전 leg 합산 notional VWAP)·`map_exit_reason(reason, current_stop,
  initial_stop)`(sink와 동일 substrate). `excursions`/`giveback_r` = honest None(경로 1스냅샷/패스)·`holding_seconds`
  = 진입 패스 ts → 청산 패스 ts(근사·sink 동형).

### 4-4. observe_loop 배선 (가산·읽기 경로 byte-identity)
`run_observe_loop`/`observe_once`에 `shadow_sink: ShadowBook | None` 주입(=`dashboard_sink` 패턴·`observe_loop.py:875`).
기존 read-only observe(report·would_trigger·dashboard·observation_history) **무변경**. shadow는 report 산출 **후**
가산 호출. 호출 전체를 try/except로 감싸 **fail-soft**(shadow 예외가 관찰 패스를 죽이지 않음·observe=데이터 수집).

---

## 5. 불변식·안전 (구현 시 강제)

1. **주문 0**: shadow는 order client를 생성/호출하지 않는다(observe엔 구조적으로 order client 없음·방어 유지).
2. **order_loop/paper 파티션 무접촉**: 반사실은 counterfactual 파티션에만 쓴다(§3 owner 결정 후).
3. **읽기 observe 경로 byte-identity**: 기존 observe_once report/would_trigger/dashboard/observation_history 1bit
   무변경. shadow = 신규 가산 sink(report 후).
4. **fail-soft**: per-position·per-emit try/except + 호출부 전체 try/except(이중). shadow 실패 = honest 로그 + skip,
   관찰 패스 생존.
5. **멱등**: event_id = `make_event_id`(fill 데이터·ts 제외) — 재관측/재시작 시 dedup(sink 선례).
6. **honest-None**: D0는 realized_gross만(net/cost=D2)·archetype placeholder(D1)·excursions None(경로 미보존). 날조 0.
7. **결정론**: trade_id·event_id 결정론(wall-clock/random 금지).
8. **관측가만**: 반사실 체결가 = snap.price(시뮬 broker·better-than-market 날조 금지).

---

## 6. 구현 슬라이스 (한 세션/슬라이스 — order-path 인접·검수 최상)

| 슬라이스 | 내용 | 검수 |
|---|---|---|
| **D0-S1** | §3 owner 결정 배선(counterfactual 파티션·build_live_runtime mode 파라미터화·런처) + `ShadowBook` 골격 + **진입**(would_trigger→반사실 Position+ENTRY_SNAPSHOT/FILL emit) + counterfactual 파티션 라우팅. 단위테스트. | 자체 deep-review + **Codex 가용 시 /codex-safety**(파티션 방화벽·order-path 인접) |
| **D0-S2** | **관리·청산**(`PositionManager.manage` 재사용→STOP_MOVED/TRAIL/PARTIAL/FULL exit 반사실 + EXIT_SIGNAL + TRADE_CLOSED + ClosedOutcome gross). 단위테스트(stop_hit·tp1·tp2·trail·재진입). | 자체 + Codex 가용 시 |
| **D0-S3** | observe_loop 배선(`shadow_sink` 주입·fail-soft 2층) + **round-trip 테스트**(shadow emit→counterfactual/trade_events.jsonl→build_closed_trades→ClosedTrade) + 회귀 0(observe 읽기 경로 byte-identity) + ruff. | 자체 + Codex 가용 시 |

> D0 완료 후: **D7**(durable 페어링·swing) → **D1**(archetype native stamp·S1의 placeholder 채움) → **D2**(비용
> realized_net) → **D3**(cohort runner). DATA_LIFECYCLE §7 순서.

---

## 7. 테스트 계획

- **진입**: would_trigger ∧ scenario_stop 유효 → 반사실 Position 생성·ENTRY_SNAPSHOT(archetype 포함 시)·FILL emit.
  would_trigger=False / 이미 book에 존재 / scenario_stop 무효(per_share_risk≤0) → 진입 0.
- **관리**: 관측가별 manage 분기 — stop_hit→FULL_EXIT+TRADE_CLOSED·tp1→PARTIAL+STOP_MOVED(breakeven)·tp2→PARTIAL+
  trail·trail raise→STOP_MOVED·HOLD→무emit. 전 leg notional 누적 → ClosedOutcome closed_qty/VWAP 정확(부분익절
  winner ~0R 왜곡 회귀핀).
- **페어링**: 완전청산→book clear→재진입=새 trade_id. in-memory 한계(boot-recovered orphan skip) 명시 테스트.
- **fail-soft**: emit/manage 예외 주입 → 관찰 패스 생존·honest 로그.
- **멱등**: 동일 fill 재emit → 동일 event_id → dedup.
- **파티션**: 반사실 trade_events가 counterfactual 파티션에만·paper 파티션 무접촉(방화벽 sentinel).
- **round-trip**: writer→file→`build_closed_trades`→ClosedTrade(학습루프 물리 경로 E2E·sink 선례 `59ec00a` 동형).
- **회귀**: 전체 baseline(현 **4438**) 회귀 0·observe 읽기 경로 byte-identity(shadow_sink=None이면 기존과 동일).

---

## 8. 리스크·정직 경계

- **모델-독립 교차**: DATA_LIFECYCLE §203 — Codex 쿼터 소진 시 자체 스택만(맥락-독립·모델-독립 아님). 구현
  슬라이스에서 Codex/gemini 가용하면 적대검수 **가산 필수**(파티션 방화벽·order-path 인접=internal_review 최상 강도).
- **in-memory(D0)**: cross-restart/overnight swing 미저널 = D7 선결(DATA_LIFECYCLE §7-2). day-sleeve는 완전.
- **gross-only(D0)**: realized_net/R = None → cohort ineligible until D2. D0는 **물리 경로 증명**이 목표(sink 선례
  동형: 경로 먼저·enrich 후).
- **limit-fill 근사(DD-3)**: QUEUE/PULLBACK_LIMIT을 관측가 시장진입으로 근사 → 정밀 limit-fill은 v2.
- **nominal R 사이징**: R-multiple cohort는 scale-invariant라 OK·실 자본 사이징 아님(측정 노브). **✅ 직접 검증
  (2026-06-27)**: `build_cohort_stats`는 전부 `realized_r_multiple` 기반(`trade_journal_cohort.py:72`·expectancy_r/sqn/
  payoff/win_rate/net_R)·KRW-절대 지표 0. 비용도 qty 소거(수수료/세금=qty×price×rate, initial_risk=qty×per_share_risk
  → net-R도 qty-독립). cohort 적격 = `realized_r 존재 ∧ setup_archetype 존재`(`:9`) → D0 gross(net None)→D2까지·
  archetype None→D1까지 ineligible(정직 경계 일치).
- **rate-limit**: 반사실 포지션 심볼도 패스마다 priced 필요(held처럼 force-poll) → quote 콜 증가. observe는 이미
  candidate 전수 폴(또는 adaptive) → 반사실 포지션 = candidate subset이라 추가 부하 작음·계측 필요.

---

## 9. 출처

- 현 상태 매핑: order_loop 라이프사이클 + engine/position deciders 순수성(2026-06-27 Explore 2건·file:line)·
  sink/observe/run_mode/live_boot/candidate_schema 메인 직접 정독(원칙 A).
- 상위 SSOT: `flow/DATA_LIFECYCLE.md §5 D0·§7`·`flow/ATTENDED_PROGRAM.md`(step4 governor SHADOW 경계)·
  `flow/10_exit_attribution/plan/02_emit_wiring.md`(order_loop emit 선례).
