# Stage 10_exit_attribution — Trade Journal + 수익 학습 substrate

> 매매흐름 stage 10. 청산 시점에 exit-reason·MFE/MAE·비용분해·진입 feature를 한 행으로 봉인해
> "어느 셋업이 왜 net으로 돈 벌었나"를 04 랭킹에 환류하는 substrate. 관통 계약·감사·로드맵 = `flow/system_flow_map.md`
> (SSOT §8 데이터 라이프사이클·§4-A4 학습 폐회로). 이 문서 = stage 세부·살아있는 계약·구현현황. 근거 = `research.md`.

## ① 역할·입출력 계약

- **역할**: 09 청산 결정 → TradeEvent emit(가산 관측) → `trade_events.jsonl`(append-only 원장) → `closed_trades`
  materialized view → cohort net-R → (◻ 미폐합) 04 랭킹 prior 보정.
- **입력**: order_loop/shadow 의 fill·manage·exit 경로(가산 emit). **출력**: `trade_events-YYYY-MM-DD.jsonl`(날짜파티션·
  event_id 멱등)·`cohort_report_<date>.json`·`shadow_book.json`(재시작 복원).
- **불변식(계약)**: ①기존 fill/realized/포지션/주문 경로 **1bit 무변경**(sink=가산·byte-identity, git diff 실증)
  ②look-ahead 구조분리(EntrySnapshot=진입 동결 ⊥ ClosedOutcome=청산 후) ③멱등 append-only(재수신 no-op·정정=CORRECTION)
  ④honest-None(산출 불가 시 None·날조 0) ⑤fail-soft(emit 실패가 order tick을 못 죽인다).

## ② 현구현 파일 매핑

| 파일 | 역할 |
|---|---|
| `engine/shared/contracts/trade_journal.py` | `ExitReason`(10종 enum)·`EntrySnapshot`/`ClosedOutcome`/`ClosedTrade` dataclass·`TradeEvent` 스키마·`make_event_id`·`map_exit_reason` |
| `engine/shared/quant/trade_attribution.py` | `Excursions`·`compute_mfe_mae`(R정규화·bar index·floor/cap)·efficiency/etd/edge_ratio·6-way IS `compute_pnl_attribution` |
| `engine/shared/quant/trade_journal_cohort.py` | `build_cohort_stats`(ClosedTrade[]→setup별 expectancy_R/SQN/PF/payoff/net-R·flat shrinkage) |
| `engine/orchestration/runtime/trade_journal_sink.py` | `TradeJournalSink`(order_loop phase 가산 emit·cross-tick 페어링·`TradeJournalWriter` I/O) |
| `engine/orchestration/runtime/shadow_lifecycle.py` | `ShadowBook`(반사실 진입→관리→청산·counterfactual 파티션·순수 deciders 재사용) |
| `engine/exit_attribution/{cohort_report,retention}.py` | cohort 리포트 빌더·retention planner(날짜파티션·클래스 티어) |
| `scripts/run_eod_cohort.py`·`run_retention.py` + launchd | 오프타임 배치(cohort·retention) |

## ③ 구현 현황 — D0~D7 전부 완료 ✅

**substrate ①②③④(스키마·attribution·efficiency·cohort) 완비**(`c1f7842`·`59ec00a` round-trip 증명) →
**⑤⑥ sink+builder 라이브 배선 완료**(order_loop emit·events→ClosedTrade E2E) → **D0~D7 faithful-shadow 라이프사이클
완료**(`efcfcb2`~`106f1eb` 체인). 요지:
- **D0** faithful-shadow 청산 라이프사이클(관측가 체결·순수 deciders 거울) · **D1** setup_archetype shadow native stamp ·
  **D2** KR 비용모델(수수료 0.015%/side·거래세 0.20%·slippage 이중계상 차단) · **D3-flat** cohort runner(launchd **03:00 KST**) ·
  **D4** retention(날짜파티션·클래스 티어·90d gzip·삭제금지 코드집행·launchd **03:30 KST**) · **D6** Gen1 retire · **D7** cross-restart durable 페어링.
- shadow=counterfactual 파티션 실가동 중(trade_events 거래일마다 생성·cohort_report 평일 03:00). pytest baseline 무회귀·검수=자체 v3-safety(`self-reviewed, no cross-model`).

### 살아있는 계약 (상세 보존 — ◻→✅ 배선돼도 이 계약이 SSOT)

**exit_reason 매핑**(순수 `map_exit_reason(reason, current_stop, initial_stop, governor_ctx)`): `stop_hit` →
`current_stop==initial_stop`이면 **PROTECTIVE_STOP_HIT**, `>`면 **TRAILING_STOP_HIT**(Position 두 필드로 추가데이터 없이 분리)·
`tp1_..`→TAKE_PROFIT(TP1)·`tp2_..`→TAKE_PROFIT(TP2)·`trail_raise`/`hold`/`data_unreliable_hold`=exit 아님(STOP_MOVED 또는 무이벤트)·
미매핑=UNKNOWN_RECONCILED_EXIT(honest·alpha 랭킹 제외). governor 배선 시 TIME_STOP·SIGNAL_INVALIDATION·SESSION_FORCED_FLAT·
RISK_GOVERNOR_FLATTEN·DATA_STALE_FORCED_EXIT 매핑(청사진).

**6-way IS parent identity**(③ 정확성 게이트·테스트 핀 `abs(IS − Σchildren) < ε`):
```
paper_gross      = s·Q·(a_x − a_e)
realized_gross   = s·q·(f_x − f_e)
realized_net     = realized_gross − commission − stt − surtax
implementation_shortfall = paper_gross − realized_net    # 부모
IS = arrival_drift_slippage + fill_quality_residual + missed_opportunity_cost
   + commission + securities_transaction_tax + agriculture_surtax
   + temporary_market_impact + permanent_market_impact    # = 자식 합
```
- `raw_slippage`는 로깅용만 — impact와 **더하지 않는다**(Perold double-count 금지). Market impact `Y`/`kappa`=calibration 전 None.
- 세율=하드코딩 상수 금지 → **(date, market) 테이블 지향**: STT/surtax 분리 필드로 보존(KOSPI 0.05%+농특 0.15% vs KOSDAQ 0.20%+0·법개정 추적).

**sink emit 매핑**(order_loop phase 가산·helper 본문 byte-identical·`_build_position_on_fill`/`_apply_exit_fills`/`_manage_position` 무접촉):
- SYNC(D'/D'' 후): 진입 fill→FILL/PARTIAL_FILL·**BUY terminal 1회→ENTRY_SNAPSHOT**(최종 VWAP entry·initial_stop·per_share_risk·
  feature_snapshot=candidate provenance·git_sha) — entry-terminal 게이트는 flow/09 governor와 공유. SELL fill→FILL·완전청산→**TRADE_CLOSED+ClosedOutcome**.
- PROTECT: manage stop raise(`new_stop>prev`)→STOP_MOVED(TP1 breakeven 포함)·would_exit→EXIT_SIGNAL·exit_reason 스탬프(SELL sidecar decision=None이라 order_id→reason 별도 저장).
- trade_id = 진입 BUY osm_order_id(안정·유일)·재진입=새 trade_id(stale-ledger 분리 정합).

**faithful-shadow 결정(4)**: DD-1 순수 deciders **그대로** 재사용(새 manage 금지·time_stop/arm_breakeven 미배선=현 라이브 거울) ·
DD-2 신규 thin 이미터(order_loop-결합 sink 메서드 미재사용·계약/substrate만 공유) · DD-3 반사실 체결가=**실관측가**(시뮬 broker 금지·
gap-through 반영) · DD-4 in-memory shadow book(intraday 완전·cross-restart/swing=D7). 파티션=**counterfactual**(paper와 물리 disjoint·
V2 dual-writer-one-ledger 오염 회피).

**cohort/retention 계약**: cohort 적격 = `realized_r 존재 ∧ setup_archetype 존재`(미청산·risk/data/manual/unknown 청산·R 결손 제외) ·
랭킹 키 = `expectancy_r_shrunk`(flat shrinkage `n/(n+k)·mean + k/(n+k)·global`·계층 shrinkage=표본 후 D1) · net-R은 qty-독립(scale-invariant).
retention 티어(불변): trade_events=**무한·90d後 압축·삭제 금지**(코드집행 `delete_after_days=None`) · reconciliation 1-2년 ·
alerts 14-30d · risk/rvol 30-90d · reject 90-180d(parquet 롤업 후 drop). 활성(오늘) 파티션 미접촉 불변식.

## ④ 잔여 작업 (◻ — §4-A4 학습 폐회로)

- **cohort→04 랭킹/사이징 prior 보정 = 물리 단절**(이 stage 최대 미완): cohort net-R은 매일 생성되나 소비 0. 남은 고리 =
  주간 캘리브레이션 리포트→owner 승인→레지스트리 grade_risk_mult/manage prior 갱신(자동 승격은 표본하한 n≥30/100·BHY 게이트 후).
- excursions(MFE/MAE)·giveback_r = 라이브 None(loop 틱당 1스냅샷·경로 미보존) → 봇 가동 후 path 추적 enrich.
- cross-restart/overnight(swing) 저널 = D7 durable 페어링으로 intraday 넘어 확장(현재 day-sleeve 완전).
- paper(order_loop) 경로 D1/D2 동형 배선(paper 가동 시). 계층 shrinkage(D1 taxonomy 선결).

## ⑤ 감사 findings 귀속 (2026-07-05)

- **F8 exit_reason breakeven/trail 미구분 → cohort 편향(S3)**: `map_exit_reason`이 `current_stop>initial_stop`으로
  PROTECTIVE vs TRAILING을 분리하나, **TP1 breakeven tighten 후 stop 발화**는 여전히 trail로 뭉개질 여지(breakeven latch가
  current_stop을 올려 initial 초과) → cohort의 stop-attribution이 "보호 stop 실패"와 "breakeven 반납"을 혼재. 근본해결 =
  STOP_MOVED에 breakeven-tier 라벨을 실어 ClosedOutcome이 stop 계보(protective/breakeven/trail)를 3분류. 표본 누적 후 우선순위 판정.

## ⑥ 불변식·latent coupling

- **불변식**: sink 가산성(order-path 1bit 불변)·look-ahead 구조분리·멱등 append-only·honest-None·fail-soft 2층·결정론 trade_id.
- **latent coupling(§3-J)**: ①ManageContext 메타(bars_held·mfe_r·atr)는 **보류** — 소비자=governor(flow/09 time_stop/giveback)가
  별 슬라이스라 지금 추가하면 dangling. governor 배선 시 producer+consumer **함께** 확장(entry-terminal "계약"은 osm.is_terminal +
  sink.finalized_entry_orders 멱등으로 flow/10·09 공유 신호 재사용·드리프트 0). ②cohort→04 환류 미폐합을 오래 열어두면 "측정만
  하고 학습 안 하는" prior-first 반쪽 상태 고착 → §4-A4 우선.
