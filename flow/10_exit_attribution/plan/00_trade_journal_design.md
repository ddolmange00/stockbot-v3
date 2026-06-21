# flow/10 — Trade Journal Substrate 구현계획 (수익 학습 루프 복구)

> 자료조사 4건 종합(메인 직접 — Workflow synth가 API 529로 불발 → research 4건 정독 후 수기 종합).
> research SSOT: `research/exit_attribution.md`(taxonomy·6분해·schema40), `research/trade_journal_standard.md`
> (필드 택소노미 9그룹·V3 매핑), `research/mfe_mae.md`(MFE/MAE 재사용), `research/net_cost_counterfactual.md`.
> 이 문서 = **무엇을·어떤 순서로·어느 파일에·어떤 시그니처/불변식으로** (research 상세는 참조, 중복 최소).

## 0. 문제 (물리 단절 — grep 확정, 추정 아님)

flow/00 진단의 핵심 결함: **수익 학습 루프(19 청산 → attribution → 04 랭킹 환류)가 물리적으로 끊겨 있다.**

- 현 청산 경로 `order_loop._apply_exit_fills`(order_loop.py:1559)는 SELL 체결을 Position에 적용하고
  `ExitFillRow(symbol, osm_order_id, closed, filled_qty, fill_price, **realized_krw**, new_qty_open)`만 만든다.
- `realized_krw = (fill_price - entry_price) * cum` = **gross**(수수료·증권거래세·슬리피지 **미차감**).
- **버려지는 것**: ① `exit_reason` 라벨(왜 청산했나 — stop? trail? TP? time? invalidation?) ② MFE/MAE 경로
  (보유 중 best/worst excursion) ③ 비용 6분해(commission/STT/surtax/slippage/impact) ④ 진입 feature snapshot
  (어느 setup·regime이었나). `ExitFillRow`는 OrderTickReport 관측에만 실리고 **영속되지 않는다**.
- `shared/events/`는 **빈 디렉토리** — closed-trade를 봉인하는 sink가 아예 없다.
- 결과: forward edge를 net R로 측정할 원천 데이터가 라이브에서 생산되지 않는다 → 04 랭킹은 영원히
  scout_score(RVOL+레벨)만으로 정렬, "어느 셋업이 실제로 돈 버나"를 학습할 substrate가 없다.

## 1. 설계 원칙 (research §7 pitfalls + 원칙 A/G)

1. **look-ahead 구조 분리**: `entry_snapshot`(진입 시점 동결 — setup·regime·arrival price·R)과
   `closed_outcome`(청산 후에만 아는 것 — exit_reason·MFE/MAE·realized·triple-barrier label)을
   **다른 dataclass로 분리**. V3 `TradeAttribution`이 이미 features(진입)·excursions/realized(청산)를
   나눠 보존 — 그 패턴 계승. entry_snapshot에 청산 후 값 섞으면 거짓 edge.
2. **per-leg exit_reason, trade-level 뭉개기 금지**: TP1/TP2 scale-out은 `exit_tier`로 leg 보존.
   exit_reason은 "체결 후 가격 모양"이 아니라 **"청산 주문을 만든 원인"** (research §1).
3. **6-way IS = Σ children (no double-count)**: `implementation_shortfall`은 별도 6번째 조각이 아니라
   `paper_gross - realized_net`의 **부모**. slippage·cost·tax·impact를 IS와 나란히 더하면 중복(Perold).
4. **None = 산출 불가 정직**(날조 금지): commission 미상 None, 진짜 0만 0. surtax 미분리 None.
5. **trade-inert 먼저**: ①~④(스키마·pure 함수·빌더·집계기)는 전부 라이브 미배선. order_loop 무접촉.
   ⑤ sink 배선만 order-path(별 슬라이스). 봇 off 상태에서 ①~④ 완성 = byte-identity·동작불변.
6. **세율 (date, market) 테이블 지향**: 하드코딩 상수 금지(원칙 A/D). 현 `cost_model.tax_rate_pct=0.20`
   합산은 STT/surtax 분리 필드로 보존(KOSPI 0.05%+농특세 0.15% vs KOSDAQ 0.20%+0%, 향후 분해·법개정 추적).

## 2. 갭 우선순위 (research §6 — trade-inert부터, 원칙 G)

| # | 슬라이스 | 파일(신규/확장) | 라이브? | 검수 |
|---|---|---|---|---|
| ① | `ExitReason` enum(10종) + `ClosedTrade`/`EntrySnapshot`/`ClosedOutcome` dataclass + 이벤트 스키마 | `common/contracts/trade_journal.py`(신규) | ✗ inert | Codex /codex-quant |
| ② | efficiency/etd/edge_ratio/giveback **pure 함수**(MFE/MAE 위 파생) | `common/quant/trade_attribution.py`(확장) | ✗ inert | Codex /codex-quant |
| ③ | 6-way IS 분해 **pure 함수** (parent identity 검증 포함) | `common/quant/trade_attribution.py`(확장) | ✗ inert | Codex /codex-quant |
| ④ | cohort 집계기(ClosedTrade[] → setup_archetype별 expectancy_R/SQN/profit_factor/payoff/net R·소표본 shrinkage) | `common/quant/trade_journal_cohort.py`(신규) | ✗ inert | Codex |
| ⑤ | `closed_trades` 빌더(events → ClosedTrade, payload 계약 정의) + order_loop 청산 sink 배선 = 라이브 데이터 생산 | builder + `order_loop._apply_exit_fills` sink | ✓ order-path | **/codex-safety 필수** |
| ⑥ | 데이터 누적 후 forward 검증 → 04 랭킹 환류(net R cohort) | reject_tracker 측정기 재사용 | 데이터-게이트 | Codex /codex-quant |

**이번 트랙 범위 = ①②③④**(전부 pure·trade-inert·order_loop 무접촉). ⑤는 라이브 점화와 묶어 별도(봇 off).
⑥은 데이터 누적 후.

## 3. ① 스키마 상세 (common/contracts/trade_journal.py)

### 3.1 `ExitReason` enum (research §1 taxonomy, V3 실어휘 verbatim 매핑)
```
PROTECTIVE_STOP_HIT     # current_stop == initial_stop 에서 stop 발화 (보호 stop)
TRAILING_STOP_HIT       # current_stop > initial_stop (trail raise 이력) 에서 발화
TAKE_PROFIT             # TP1/TP2 target 도달 (exit_tier 로 leg 구분)
TIME_STOP               # max bars/days 초과 (V3 미구현 — enum 만 예약)
SIGNAL_INVALIDATION     # thesis 무효화 (flow/09 invalidation 레이어 연계)
SESSION_FORCED_FLAT     # 장 마감 강제청산 (DAY 스타일)
RISK_GOVERNOR_FLATTEN   # kill-switch / daily-loss / gross cap / drawdown breaker
DATA_STALE_FORCED_EXIT  # quote/bar age > threshold (stale_protective_exit)
MANUAL_OVERRIDE         # 사람 명령 → 랭킹 학습 제외
UNKNOWN_RECONCILED_EXIT # broker 잔고 변동 + 신뢰가능 exit intent 없음 → alpha 분석 금지
```
> V3 `position_manager.py` 실 reason 문자열(`stop_hit`/TP1/TP2/trail/`data_unreliable_hold`/`already_exited`)을
> 이 enum으로 매핑하는 함수는 ⑤ 배선 시 작성(현 reason은 추정 금지 — ⑤에서 실코드 grep 후 verbatim).
> **핵심 분리**: `stop_hit` 하나가 보호 stop + 트레일을 혼재 → `current_stop` vs `initial_stop` 비교로 분리
> (Position 모델에 두 필드 **이미 존재** = 추가 데이터 없이 분류 가능).

### 3.2 `EntrySnapshot` (진입 시점 동결 — look-ahead 차단)
identity/timing/sizing/entry-execution/context 중 **진입 때 아는 것만**:
`trade_id, symbol, market, side(LONG), setup_archetype, entry_decision_ts(KST), target_qty(Q),
entry_arrival_price_krw(a_e), entry_avg_fill_price_krw(f_e), initial_stop_price_krw,
initial_risk_per_share_krw(R = entry - initial_stop), feature_snapshot(scan-time: market_regime/scan_profile/
scout_score/rank/turnover_krw — provenance에서 동결), policy_version`.

### 3.3 `ClosedOutcome` (청산 후에만 아는 것)
`exit_reason, exit_tier(TP1/TP2/FINAL/NONE), exit_decision_ts, exit_arrival_price_krw(a_x),
exit_avg_fill_price_krw(f_x), final_stop_price_krw, closed_qty(q), holding_seconds, max_data_age_seconds,
Excursions(mfe/mae pct·R·bar — V3 trade_attribution 전체 재사용), giveback_r,
PnlAttribution(아래 ③ 6분해 결과)`.

### 3.4 `ClosedTrade` = EntrySnapshot + ClosedOutcome (1 logical trade = 1 row)
`to_dict`/`from_dict` tolerant(market_context PR 패턴 — isinstance 가드·enum 검증). nested `fills[]`로 부분체결.
**불변식**: trade_id 안정(run_id+symbol+entry_ts), never None. open trade는 `OPEN` 상태로 명시(cohort 제외).

### 3.5 이벤트 원장 스키마 (append-only SSOT)
`trade_events.jsonl`: `ORDER_SUBMITTED/ORDER_ACKED/FILL/PARTIAL_FILL/STOP_MOVED/EXIT_SIGNAL/TRADE_CLOSED/
CORRECTION`. `event_id = hash(source, broker_order_id, fill_id, qty, price, ts)` 멱등. 정정 = correction event
(`correction_of`), overwrite 아님. sink = `atomic_json.append_jsonl`(단일 writer = order_loop 프로세스, 실재).

## 4. ②③ pure 함수 (common/quant/trade_attribution.py 확장)

### ② efficiency/edge (MFE/MAE 위 파생 — Chande/Sweeney)
`entry_efficiency, exit_efficiency, total_efficiency, etd(end-trade-drawdown), capture_ratio,
edge_ratio(E-Ratio = mean(MFE/ATR) / mean(|MAE|/ATR)), giveback_r(mfe_r - realized_r)`.
전부 `Excursions` + realized 입력의 순수 산술. None-safe(분모 0/결손 → None).

### ③ 6-way IS 분해 (parent identity 강제)
```
paper_gross_pnl   = s·Q·(a_x - a_e)
realized_gross    = s·q·(f_x - f_e)
realized_net_pnl  = realized_gross - commission - stt - surtax
implementation_shortfall = paper_gross - realized_net          # 부모
IS = arrival_drift_slippage + fill_quality_residual + missed_opportunity_cost
   + commission + securities_transaction_tax + agriculture_surtax
   + temporary_market_impact + permanent_market_impact          # = 자식들의 합 (검증)
```
- 재사용: `cost_model.KrCostModel`(commission 양방향·STT 매도측·slippage), `slippage.square_root_impact_bps`
  (Bouchaud/Almgren temp vs perm). `Y`/`kappa`/impact는 **calibration 전 None**(원칙 A — 기본값 박지 말 것).
- **불변식(테스트 핀)**: `abs(IS - Σchildren) < ε`. drift/fill-quality/impact 합산 중복 금지(raw_slippage는
  로깅용만, impact와 더하지 않음). 이 항등식이 ③의 정확성 게이트.

## 5. ④ cohort 집계기 (common/quant/trade_journal_cohort.py — ClosedTrade[] 입력, 순수)

> **자율 재설계(2026-06-21)**: 빌더(events→ClosedTrade)는 ⑤ sink의 payload 계약에 의존(payload 구조를
> sink가 정의) → 빌더를 ⑤로 이동(소비자 없는 dangling 선제생성 회피·원칙 D). ④는 ① 스키마가 정의한
> ClosedTrade[]만 입력으로 받는 순수 집계기로 한정(trade-inert·즉시 검증 가능).

- 입력: `Sequence[ClosedTrade]`. **alpha_eligible(CLOSED ∧ outcome ∧ 비제외 사유) ∧ realized_r 존재 ∧
  setup_archetype 존재**만 집계(미청산·risk/data/manual/unknown 청산·R 결손·미상 setup은 alpha 랭킹 오염).
- 그룹: `entry.setup_archetype` → per setup `CohortStats`: `n, win_rate, expectancy_r=mean(R),
  expectancy_r_shrunk, sqn(=√n·mean/sample-std[ddof=1], n>=2·std>0 else None; Van Tharp N>30 해석=소표본
  SQN 참고용), profit_factor(=Σwin R/|Σloss R|, loss 0 →
  None=무한대 정직), payoff_ratio(=mean(win)/|mean(loss)|, win·loss 둘다 필요), net_r_total`. **net R로 랭킹**.
- **소표본 반과적합(원칙 G)**: shrinkage `shrunk = n/(n+k)·mean_g + k/(n+k)·global_mean`(전체 eligible R
  평균으로 수축 — 소표본 cohort의 극단 expectancy를 global로 끌어당겨 과적합 차단). 랭킹 키 = `expectancy_r_shrunk`.
- **forward 유의성(⑥, 별 슬라이스)**: day-clustering·multiple-testing(BHY q)·DSR/PBO는 가중 *전* 검정 책임 —
  이미 있는 `stratified_test.py`(exact 2x2)·`multiple_testing.py`(bhy_qvalues)에 realized_R cohort을 R>0
  binary로 연결. ④ 집계기는 기술통계 + shrinkage(소표본 핵심)까지, family 가중은 ⑥ 통과 후.

## 6. 검증·커밋 규율

- ①②③④ 각 슬라이스: pytest 전체 baseline 회귀 0 + ruff clean + **Codex /codex-quant xhigh**(parent identity·
  look-ahead 분리·None-semantics·재사용 시그니처 실대조) + ④는 deep-review(cohort 통계 다관점).
- order_loop 무접촉(byte-identity) — ①~④는 common/ 만 추가, v3_trader/v3_discord 미수정.
- 커밋 명시 pathspec(`git add -A` 금지). 봇 off 유지(⑤ 라이브 배선 전까지 데이터 미생산).

## 7. 다음 액션 (자율 루프)
1. ① `common/contracts/trade_journal.py` 구현(enum + 3 dataclass + 이벤트 스키마) → Codex → 커밋.
2. ②③ `common/quant/trade_attribution.py` 확장(efficiency + 6-way IS, parent identity 핀) → Codex → 커밋.
3. ④ `common/quant/trade_journal_cohort.py`(빌더 + 집계기) → Codex + deep-review → 커밋.
4. ⑤⑥은 라이브 점화(별 슬라이스)·데이터 누적 후 — 이번 트랙 범위 밖.
