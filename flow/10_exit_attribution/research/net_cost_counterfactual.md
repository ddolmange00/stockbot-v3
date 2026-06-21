# flow/10 exit_attribution — net-of-cost·counterfactual·promotion-gate 연구

> 목적: `trade_journal` substrate(수익 학습 루프) 설계 재료. 청산이 raw P&L만 실현하고
> exit-reason·MFE/MAE·cost/tax·attribution 을 버리는(`shared/events/`=빈 디렉토리) 종단 단절을
> 잇는 schema·sink 설계 입력.
> 규율(원칙 A): 출처 인용. 코드 사실은 grep/Read 직접 확인. 미확인은 미확인으로 표기.
> 봇 off — **schema·sink substrate(라이브 미배선·trade-inert)부터.**
>
> 조사 도구: Codex(gpt-5.5 xhigh, repo read-only 직접 검증) · Twitter(`twitter -c search`) ·
> ollama web search(OLLAMA_API_KEY 부재로 불발) · yt-dlp(제목 확보, 자막 다운로드는 환경
> throttle로 불발). YouTube 강의는 **제목만** 출처로 사용(자막 미확보=미확인).

---

## 0. 핵심 발견 요약 (V3 현 상태)

| 차원 | V3 현 상태(코드 확인) | 단절 |
|---|---|---|
| 실현 P&L | `_apply_exit_fills` → `realized = (price - position.entry_price) * cum` (`order_loop.py:1644`) | **GROSS** — 수수료/세금/슬리피지 미차감 |
| 종단 record | `ExitFillRow`(symbol·filled_qty·fill_price·realized_krw·new_qty_open) | **exit_reason·MFE/MAE·cost 분해·attribution key 전무** |
| exit reason | manage path의 자유문자열 `stop_hit`/`tp`/`trail_raise`/`stale_protective_exit`/`data_unreliable_hold` | **canonical enum 없음·종단 row에 미보존(드롭됨)** |
| sink | `shared/events/`=`.gitkeep`만 | **journal sink 부재** |
| no-entry 반사실 | `RejectVerdict`+`VerdictParams.is_missed()`(net-of-cost) = **이미 존재** | (gap 아님) — 단, filled-trade 쪽과 같은 분석축으로 못 묶임 |

→ **결론: REJECTED 후보의 no-entry counterfactual은 이미 구현됨. 진짜 갭 = 체결된(FILLED)
포지션의 closed-trade attribution(exit_reason·MFE/MAE·net P&L·cohort key) 한 row로 모으는
`trade_journal` schema + append-only sink.**

---

## 1. Net-of-cost / Net-of-tax 실현 P&L 분해 (방법론)

### 1.1 표준 분해식 (출처: Codex 합성 + 인용)
거래 단위 = "closed trade lifecycle"(부분청산은 `exit_legs[]`로 보관). long `side=+1`, short `side=-1`.

```text
gross_price_pnl     = side * closed_qty * (exit_fill_vwap - entry_fill_vwap)

# alpha vs execution 분리 (신호의 엣지 vs 주문 품질)
strategy_alpha_pnl  = side * closed_qty * (exit_decision_px - entry_decision_px)
entry_execution_cost= side * closed_qty * (entry_fill_vwap  - entry_decision_px)
exit_execution_cost = side * closed_qty * (exit_decision_px  - exit_fill_vwap)
gross_price_pnl     = strategy_alpha_pnl - entry_execution_cost - exit_execution_cost

net_realized_pnl    = gross_price_pnl
                      - commission_entry - commission_exit
                      - venue_fee_entry  - venue_fee_exit
                      + maker_rebate_entry + maker_rebate_exit
                      - sell_side_transaction_tax     # 증권거래세(매도측)
                      - rural_special_tax             # 농어촌특별세
                      - borrow_fee - financing_interest
                      - other_settlement_or_broker_fees
```

**핵심 = alpha와 execution 분리.** `entry_decision_px` = 신호가 "사겠다"고 판단한 시점의 사전
정의 benchmark(mid/last/close), `exit_decision_px` = exit trigger 발생 시점 benchmark. 그러면
신호/보유/청산 로직 성과 = `strategy_alpha_pnl`, 주문 품질 문제 = entry/exit execution cost로
귀속된다. 이것이 "어느 거래가 왜 돈 벌었나"의 첫 분해축(신호 엣지 vs 체결 손실).

- **Implementation Shortfall (Perold 1988)**: paper portfolio(결정시점 가격으로 체결 가정) vs
  actual execution 차이를 비용으로 보는 틀. 비용 = 수수료+세금+slippage(시장충격+지연).
  출처: Wikipedia "Implementation shortfall"(Codex 인용). 보강 미확인 출처(자막 미확보, 제목만):
  YouTube "Implementation Shortfall - Trading Basics"(id `PiwjlWEd5cs`), "Implementation Shortfall
  Explained from Start to Finish | CFA Level III"(id `Okzx4_oFc6w`).
- **Almgren-Chriss / TCA**: arrival price 대비 시장충격 vs 위험 trade-off. 출처: Wikipedia
  "Transaction cost analysis"(Codex 인용).

### 1.2 한국 시장 특성 (실현 P&L에 들어가는 항목)
- **증권거래세 총 0.20%**(2026 시행, **매도측만**): KOSPI 0.05%+농어촌특별세 0.15% = 0.20%,
  KOSDAQ 0.20%, KONEX 0.10%, 비상장 0.35%. **매수측 stamp duty 없음.**
  출처: PwC 2026 KR tax summary(`taxsummaries.pwc.com/republic-of-korea/corporate/other-taxes`,
  Codex 인용). **⚠️미확인 디테일**: 증권거래세 본세 vs 농특세의 시장별 정확 분해는 브로커
  원장/법령 원문 최종확인 후 config화 권장. → **V3 `KrCostModel.tax_rate_pct=0.20` 코드 주석에
  동일 근거가 이미 박혀 있음**(`cost_model.py:45`, "KOSPI 0.05%+농특세 0.15%, KOSDAQ 0.20%").
- **거래단위 1주·T+2 결제·일일 가격제한 ±30%(상한가/하한가)·가격대별 tick size**.
  출처: KRX 공식 가이드 PDF(`global.krx.co.kr/.../guide_to_trading_in_the_korean_stock_market.pdf`,
  Codex 인용).
- **VI(변동성완화장치)**: 연속매매 중 발동 시 2분 단일가 전환, VI 유발 호가는 즉시 체결 안 됨
  → journal에 `vi_state`/`halt_state`/`price_band_state`/`session_phase` 필요. 출처: KRX 가이드.
- **NXT(넥스트레이드) venue**: 08:00~08:50 프리, 09:00:30~15:20 메인, 15:40~20:00 애프터.
  KRX와 동일 가격변동폭·시장조치. 수수료 maker 0.00134%/taker 0.00182%/단일가 0.00158%
  → **venue별 fee attribution 필요**. 출처: `nextrade.co.kr/marketOverview/content.do`,
  `nextrade.co.kr/html/charge-info.html`(Codex 인용). (V3 결정: NXT는 read-only 측정만 — CLAUDE §1.)

### 1.3 V3 재사용 (확인됨)
- `KrCostModel`/`DEFAULT_KR_COST`/`round_trip_pct()`(`cost_model.py:35`): commission(양측)·
  tax(매도)·slippage(MARKET leg) 모델. `tax_rate_pct=0.20` 검증된 statutory rate.
- `PaperFill`(`paper_broker.py:88`): `slippage_krw`·`commission_krw`·`tax_krw`·`net_cash_krw`
  — paper 경로는 이미 비용 분해 필드 보유. `PaperBrokerParams`가 `DEFAULT_KR_COST`에서
  field-for-field 파생(`paper_broker.py:62-74`) = 단일 소스.
- **갭**: 라이브 `ExitFillRow.realized_krw`·`LoopLedger.realized_pnl_krw`는 GROSS(`order_loop.py:765`,
  `:1656`). 라이브 exit에 commission/tax/slippage/alpha-vs-execution 분해 필드 없음.

---

## 2. Counterfactual fill / Opportunity cost

### 2.1 방법론
no-entry counterfactual = "안 샀는데 올랐다"를 감정적으로 기록하는 게 아니라, **사전 고정된
fill policy + exit policy로 shadow trade를 닫는 것**. 원칙:
1. `candidate_seen_at` 시점에만 존재한 데이터로 `cf_entry_policy_id`/`cf_sizing_policy_id`/
   `cf_exit_policy_id`를 고정(look-ahead-safe).
2. 미진입이면 `actual_net_pnl=0`, `opportunity_cost = cf_net_pnl - actual_net_pnl`.
   양수=놓친 이익, 음수=회피한 손실.
3. **resting limit = adverse selection**: "저가가 limit을 찍었다"만으로 fill 처리 금지. 체결되는
   limit order는 불리하게 움직이는 것들(채워진 limit = 역방향 간 것). 출처: Lehalle & Mounjid
   `arxiv.org/abs/1610.00261`(Codex 인용).
4. 분봉/호가 depth 없으면 fill state를 **tri-state+**로: `FILL_CONFIRMED`/`FILL_POSSIBLE`/
   `UNKNOWN`/`NO_FILL`. **`UNKNOWN`을 수익으로 세면 look-ahead 오염.**

권장 반사실 종류:
- `marketable_cf`: 다음 eligible quote에서 spread+fee+tax 포함 시장가 가정.
- `limit_cf_conservative`: buy limit은 `low < limit_px`처럼 1 tick 이상 관통 OR 호가잔량/체결량으로
  queue 소진 확인 시에만 fill.
- `paper_vs_actual_portfolio`: 무제한 매수가 아니라 실제 capital/risk/quota 제약을 적용한 shadow
  portfolio(자본풀 경합 반영).

### 2.2 V3 재사용 (확인됨) — **이 차원은 이미 구현**
- `RejectRecord`(`reject_tracker/models.py:164`): reject 시점 후보 저장.
- `RejectVerdict`(`models.py:320`): 사후 upside/drawdown/cost 저장 + `cost_pct` 각인.
- `VerdictParams.round_trip_for(turnover)`(`models.py:433`) + `is_missed(up, cost_pct=)`(`models.py:455`):
  **net-of-cost MISSED 판정** = REJECTED 후보의 no-entry 반사실 그 자체. size-aware(Bouchaud
  sqrt-impact + tiered spread) 비용까지 차감.
- `judge()`(`verdict.py:42-53`): `_classify`가 `is_missed`로 net-of-cost MISSED 분류. 부분 데이터
  결손은 UNKNOWN(`did_hit` None) — look-ahead-safe.
- **갭**: REJECTED 쪽은 gap 아님. 갭 = **FILLED 포지션의 closed-trade attribution**과 reject/
  opportunity universe를 **같은 분석축**으로 묶는 link 부재(어느 candidate/thesis/playbook에서
  온 체결인가 → exit 후 net outcome). reject_tracker 재구현 금지 — `trade_journal`에 nullable
  link 필드(`scan_id`/`candidate_id`/`counterfactual_group_id`)만 두고 rejected side는 기존
  `RejectVerdict`를 SSOT로 유지.

---

## 3. Per-trade path 통계 (attribution)

### 3.1 방법론
```text
mfe_per_share          = max_t  side * (path_price_t - entry_fill_vwap)   # >= 0
mae_per_share          = max_t  side * (entry_fill_vwap - path_price_t)   # >= 0 magnitude
realized_per_share     = side * (exit_fill_vwap - entry_fill_vwap)
initial_risk_per_share = abs(entry_fill_vwap - initial_stop_px)
mfe_R = mfe_per_share / initial_risk_per_share      # R-multiple (Van Tharp basis)
mae_R = mae_per_share / initial_risk_per_share
net_R = net_realized_pnl / initial_risk_money
ETD   = mfe_per_share - realized_per_share           # end-trade drawdown / give-back
capture_efficiency = realized_per_share / mfe_per_share
```

진단 매핑(어느 단계가 문제인가):
- 높은 `MFE_R` + 낮은 `net_R` + 높은 `ETD` → **exit/target/trailing 문제**(번 걸 돌려줌).
- 낮은 `MFE_R` + 높은 `MAE_R` → **entry 신호 또는 regime filter 문제**(엔트리가 나쁨).
- 승률 좋은데 `avg_win_R/avg_loss_R` 나쁨 → **stop/target 비대칭**.
- `bars_to_mfe` 매우 짧고 ETD 큼 → 빠른 partial/트레일링 필요.
- `MAE_R`가 stop 직전까지 반복되나 결국 이기는 유형 → entry가 이르거나 stop이 과도하게 타이트.

출처: MFE/MAE = Sweeney(Maximum Adverse/Favorable Excursion). **⚠️Sweeney 1996 원문 서지는
미확인**(Codex 명시), 개념은 업계 표준. 실무 보강(Twitter, 직접 확인):
- `@apterostrading`(2026-06-05): "True risk management means looking deeper into the behavior
  behind the numbers. Tracking Maximum Adverse Excursion (MAE) is how we separate..." (likes 22).
- `@kieran__duff`(2026-06-02): "MAE and MFE are two of my favourite metrics for optimisation.
  Maximum adverse excursion shows how much heat each trade took before it wo[rked]..." (likes 36).
- `@spicyofc`(2025-10-11): "Traders can use their maximum adverse excursion (MAE) data to see how
  much their average winners go against them before pric[e]..." (likes 118).
- 강의 제목만(자막 미확보=미확인): "How To Use Maximum Adverse Excursion To Optimize Your Stop
  Loss"(yt `BbbJNt7dheg`), "Maximum Adverse Excursion: Optimizing Stop Placements"(yt `9f7fsGGu1po`).

**look-ahead 경고**: OHLC 일봉으로 intraday exit 이후의 고가/저가를 MFE/MAE에 넣으면 look-ahead.
entry/exit timestamp 사이의 실제 path만 사용. bar 내부 stop/target 순서 불명확 시 `path_ambiguous=true`.

### 3.2 V3 재사용 (확인됨)
- `Excursions`/`compute_mfe_mae()`(`trade_attribution.py:39`,`:66`): **MFE/MAE R-normalized 순수
  수학 이미 존재**. mfe_bar/mae_bar(bars-to-MFE/MAE)·R floor/cap·honest-None(빈 path)·entry baseline.
- `TradeAttribution`(`trade_attribution.py:150`): entry feature snapshot + excursions + realized
  컨테이너(순수/백테스트용).
- `Position.high_water_price`(`v3_trader/position/models.py:79`): MFE 재료 일부(high만, low-water 없음).
- **갭**: 런타임 `Position`에 `entry_date`/path buffer/low-water(MAE)/bars-to-MFE/ETD/efficiency/
  R-multiple 누적 필드 없음. `compute_mfe_mae()`가 라이브 order_loop에 미배선.
  → trade-inert `PositionPathState` sidecar(symbol/order_id별 entry_ts·high_water·low_water·
  bars_seen·bars_to_mfe/mae **관측만**, 결정 미사용)로 매 틱 갱신 → close 시 journal row 채움.

---

## 4. Exit-reason taxonomy (가장 중요한 attribution 차원)

### 4.1 방법론
exit reason은 "왜 돈을 벌었나/잃었나"의 **1순위 attribution key**. signal별 P&L보다 먼저
`exit_reason × signal_id`를 봐야 함. 권장 canonical enum(Codex 제안, **Edgewonk/TraderVue 내부
enum 세부는 미확인** — V3 독자 설계):

```
INITIAL_STOP, BREAKEVEN_STOP, TRAILING_STOP, TARGET_FULL, TARGET_PARTIAL_FINAL,
TIME_STOP, EOD_FLATTEN, SIGNAL_INVALIDATION, REGIME_INVALIDATION,
DATA_STALE_PROTECTION, DAILY_LOSS_RISK_OFF, KILL_SWITCH, MANUAL_EXIT,
BROKER_REJECT_RECOVERY, CORPORATE_ACTION, TRADING_HALT_OR_LIMIT_LOCK, UNKNOWN_FORCED
```

**동시 발생 처리**: `exit_reason_primary` + `exit_triggers_all[]` 둘 다 저장. 예: stop과 kill-switch가
같은 tick → primary precedence는 사전 정의하되 둘 다 기록(attribution이 죽지 않게).

### 4.2 V3 현 상태 (확인됨) — **자유문자열만, canonical enum 없음**
- `PositionAction` enum(`v3_trader/position/models.py:44`): **`PARTIAL_EXIT`/`FULL_EXIT` 두 개뿐**.
  무엇 때문에 청산했는지(stop/tp/time/invalidation)는 enum이 아님.
- 실제 emit되는 reason 자유문자열(grep 확인): `stop_hit`·`tp`·`trail_raise`·`stale_protective_exit`·
  `stale_protective_exit_deferred`·`data_unreliable_hold`·`already_exited`·`exit`·`hold`·`submitted`·
  `pullback_limit_missing_price`·`pullback_limit_rounds_to_zero`. **time-stop·signal_invalidation·
  kill_switch·EOD·regime_invalidation 사유 어휘 부재**(grep: manage path에 `time_stop`/`invalidat`/
  `kill_switch`/`eod` 0건).
- `ExitSubmissionRow`(`order_loop.py:730`)는 `action`+`reason` 보유하나, **종단 `ExitFillRow`
  (`order_loop.py:765`)에는 `exit_reason` 없음 = 정산 시점에 사유가 드롭됨.** SELL sidecar는
  `decision=None` 구조라 exit reason이 체결정산까지 미보존.
- → `ExitReason` StrEnum 추가 + 기존 action/reason 문자열 보존 매핑. SELL 제출 시 `exit_intent`
  sidecar에 `exit_reason_primary`/`exit_reason_detail`/`submitted_at` 저장 → `_apply_exit_fills`가
  journal row에 **복사만**(주문 동작 무변경).

---

## 5. Promotion-gate 입력 (forward-only shadow journal 최소 정직 세트)

### 5.1 방법론
- `signal_id + config_hash`를 수집 시작 **전에** 고정. 사후 파라미터 변경 = 새 signal.
- closed trade뿐 아니라 rejected/unfilled/no-entry **denominator**도 보관(V3 reject recovery 핵심).
- 성과 지표 묶음: `net_R`·`net_pnl`·`expectancy_R`·`median_R`·`hit_rate`·`avg_win_R/avg_loss_R`·
  `max_drawdown_R`·`ETD`·`execution_drag_bps`.
- **≥2 disjoint cohort**에서 양의 net expectancy(날짜 분리/KOSPI regime 분리/large·small cap 분리).
- multiple-testing 통제: **Benjamini-Hochberg FDR**(출처: Wikipedia "False discovery rate", Codex).
- Sharpe류는 표본길이·비정규성·selection bias 취약 → **Deflated Sharpe Ratio**(Bailey & López de
  Prado, selection bias + non-normality 보정). 출처: Wikipedia "Deflated Sharpe ratio"/"Sharpe
  ratio"(Lo의 serial-correlation 문제, Codex 인용).
- **PBO/CSCV는 backtest selection 위험용** — forward-only에서는 "PBO 계산했다"고 주장하지 말 것.
  대신 pre-registration·disjoint cohort·FDR·bootstrap lower CI·top-trade concentration cap 사용.

실무 gate 예시(통계 법칙 아닌 운영 기준): `n_closed >= 50` AND `n_opportunities >= 100`을
입구로, 승급은 동시 만족 시에만 — `net_expectancy_R lower_ci > 0` AND `2 cohorts positive` AND
`execution_drag not dominant` AND `top_1_trade_contribution < 30%` AND `FDR-adjusted q <= threshold`.

### 5.2 V3 재사용 (확인됨) — **promotion infra 이미 완비**
- `risk_metrics.py`: VaR/CVaR(`:130`,`:169`)·max_drawdown(`:238`)·drawdown_throttle(`:286`).
- `backtest_overfitting_runner.py`: DSR/PBO/purged-PBO/rank-IC report 생산.
- `improvement_loop.py`: hypothesis→**≥2 disjoint cohort probation**→promotion record
  (`:28`,`:38`,`:44`: "DSR > dsr_promote AND purged-PBO <= pbo_promote AND ... on >= min_cohorts
  independently-windowed cohorts"; "PRODUCES EVIDENCE, never flips a weight" — family auto-flip 안 함).
- **갭**: promotion infra가 scanner/reject/backtest cohort 중심. **closed live trade의 net_R·
  exit_reason·cost_drag·MFE/MAE를 promotion-gate 입력으로 먹이는 loader/sink 부재.**
  → `trade_journal` reader를 별도 evidence producer로(`signal_id/config_hash/archetype/playbook/
  exit_reason`별 net expectancy·R 분포·CVaR·drawdown 계산, **`ranking_weight_effect=none` 고정**).
  forward 표본 충분 후 기존 `improvement_loop` 계열로 연결(원칙 G: 측정 통과 전 가중 금지).

---

## 6. `trade_journal` row 필드 후보 (그룹별)

> 한 closed trade = 한 row. 부분청산은 `exit_legs[]`. 전부 optional/nullable로 시작(trade-inert).
> 라이브 미배선 — closed fill 발생 시 JSONL append-only sink로만 기록(no-op injectable, 기본 disabled).

**identity**: `journal_id`·`trade_id`·`position_id`·`run_id`·`env`·`git_sha`·`config_hash`·
`signal_id`·`signal_config_hash`·`selection_policy`·`scan_id`·`candidate_id`·`symbol`·`market`·
`side`·`currency`·`timezone`

**entry_context**: `entry_decision_ts`·`entry_decision_px`·`entry_arrival_bid/ask/mid`·
`entry_spread_bps`·`entry_order_type`·`entry_limit_px`·`entry_session_phase`·`entry_venue`·
`entry_fills[]`·`entry_vwap`·`entry_qty`·`initial_stop_px`·`initial_risk_per_share`·`sizing_policy_id`

**exit_context**: `exit_decision_ts`·`exit_decision_px`·`exit_reason_primary`·`exit_triggers_all[]`·
`exit_order_type`·`exit_session_phase`·`exit_venue`·`exit_fills[]`·`exit_vwap`·`exit_qty`·
`exit_legs[]`·`holding_seconds`

**cost_tax**: `buy_notional`·`sell_notional`·`gross_price_pnl`·`strategy_alpha_pnl`·
`entry_execution_cost`·`exit_execution_cost`·`commission_total`·`venue_fee_total`·`maker_rebate_total`·
`sell_side_transaction_tax`·`rural_special_tax`·`borrow_fee`·`financing_interest`·`net_realized_pnl`·
`gross_return_bps`·`net_return_bps`·`gross_R`·`net_R`·`fee_schedule_id`·`tax_schedule_id`·
`cost_source`(estimated/actual)

**path_stats**: `path_source`·`path_granularity`·`mfe_bps`·`mfe_R`·`mfe_ts`·`bars_to_mfe`·`mae_bps`·
`mae_R`·`mae_ts`·`bars_to_mae`·`ETD_bps`·`ETD_R`·`capture_efficiency`·`path_ambiguous`·`vi_seen`·
`halt_seen`·`limit_lock_seen`

**attribution_keys**: `archetype`·`playbook`·`candidate_rank`·`scout_score`·`family_scores`·
`engine_votes`·`activation_reason`·`market_regime_key`·`kospi_trend_state`·`volatility_regime`·
`sector`·`liquidity_bucket`·`spread_bucket`·`rvol_bucket`·`news_velocity_bucket`

**counterfactual_link**: `opportunity_set_id`·`watched_event_id`·`reject_reason`·`cf_policy_id`·
`cf_fill_state`(FILL_CONFIRMED/POSSIBLE/UNKNOWN/NO_FILL)·`cf_entry_px`·`cf_exit_px`·`cf_net_pnl`·
`cf_net_R`·`opportunity_cost_pnl`·`opportunity_cost_R`·`fill_model_version`·`shadow_portfolio_id`·
`lookahead_safe_asof`

**event sink 함의(append-only)**: `CANDIDATE_OBSERVED → ENTRY_DECISION → ORDER_SUBMITTED → FILL
→ POSITION_OPENED → PATH_SNAPSHOT → EXIT_TRIGGERED → EXIT_FILL → POSITION_CLOSED →
COST_TAX_FINALIZED → JOURNAL_ROW_MATERIALIZED`. counterfactual 이벤트는 별도 stream,
`opportunity_set_id`로 link.

---

## 7. V3 재사용 vs 갭 (한눈에) + 최단 substrate 경로

| 차원 | 재사용(확인) | 갭 | 최단 trade-inert 경로 |
|---|---|---|---|
| net-cost P&L | `KrCostModel`·`DEFAULT_KR_COST`(`cost_model.py`), `PaperFill` 비용필드 | 라이브 `ExitFillRow`/`LoopLedger` GROSS | journal row에 `gross_pnl_krw`·`estimated_{commission,tax,slippage}_krw`·`net_pnl_krw`·`cost_model_id`·`cost_source` (KrCostModel 재계산), JSONL sink만 |
| counterfactual | `RejectVerdict`·`is_missed`·`round_trip_for`(reject_tracker) = **완비** | filled-trade와 동일 분석축 link | journal에 nullable link 필드만; rejected는 RejectVerdict SSOT 유지 |
| path stats | `Excursions`·`compute_mfe_mae`(`trade_attribution.py`), `high_water_price` | low-water/bars-to/ETD 런타임 미추적·미배선 | `PositionPathState` sidecar(관측만)→close 시 `compute_mfe_mae` 호출 |
| exit reason | `PositionAction`·`ManageResult.reason`·`ExitSubmissionRow.reason` | canonical enum 없음·`ExitFillRow`서 드롭 | `ExitReason` StrEnum + 매핑 + SELL sidecar 보존 → row 복사 |
| promotion gate | DSR/PBO/purged-PBO·≥2 disjoint cohort(`improvement_loop`·`backtest_overfitting_runner`)·VaR/CVaR/maxDD(`risk_metrics`) | closed live trade를 먹이는 loader 부재 | journal reader = evidence producer(`ranking_weight_effect=none`) |
| sink | (없음) | `shared/events/`=빈 디렉토리 | append-only JSONL writer(기본 disabled·no-op injectable·synthetic unit test) |

**2단계 계획(flow/00 §90, §96–99 정합)**: ①스키마/sink 먼저(저렴·무위험·trade-inert) →
②08/09(entry_time·bars_held·MFE/MAE 계약) 완료 후 full attribution → 11 promotion → 04 랭킹 환류
연결(원칙 G: forward edge 통과 후 가중).

---

## 8. 출처 목록

| 종류 | 출처 | 핵심 |
|---|---|---|
| code | `common/quant/cost_model.py:35,45` | KrCostModel·tax 0.20 statutory·DEFAULT_KR_COST |
| code | `common/quant/trade_attribution.py:39,66,150` | Excursions·compute_mfe_mae(R-norm)·TradeAttribution |
| code | `common/quant/risk_metrics.py:130,169,238` | VaR·CVaR·max_drawdown |
| code | `v3_trader/runtime/order_loop.py:765,1644,1656` | ExitFillRow·GROSS realized·LoopLedger gross 누적 |
| code | `v3_trader/position/models.py:44,79` | PositionAction(2개뿐)·Position 필드(reason/MFE/MAE/entry_date 없음) |
| code | `v3_discord/scanner/reject_tracker/models.py:320,433,455`·`verdict.py:42` | RejectVerdict·round_trip_for·is_missed(net-of-cost 반사실 완비) |
| code | `improvement_loop.py:28,38,44`·`backtest_overfitting_runner.py` | DSR/PBO/≥2 disjoint cohort promotion(evidence-only) |
| code | `v3_trader/execution/paper_broker.py:62,88` | PaperFill 비용필드·DEFAULT_KR_COST 파생 |
| web | PwC 2026 KR tax summary | 증권거래세 총 0.20% 2026 매도측(KOSPI 0.05+농특 0.15) |
| web | KRX trading guide PDF | ±30% 가격제한·tick·T+2·VI 2분 단일가 |
| web | nextrade.co.kr (overview·charge-info) | NXT 세션시간·venue 수수료(maker 0.00134%) |
| web | Wikipedia Implementation shortfall·TCA·DSR·Sharpe·FDR | Perold IS·Almgren-Chriss·Bailey-LdP DSR·BH FDR |
| web | arxiv 1610.00261 (Lehalle & Mounjid) | limit order fill adverse selection |
| twitter | @apterostrading·@kieran__duff·@spicyofc | MAE/MFE 실무(heat·winners go against·stop 최적화) |
| yt(제목만·미확인) | `BbbJNt7dheg`·`9f7fsGGu1po`·`PiwjlWEd5cs`·`Okzx4_oFc6w` | MAE stop 최적화·Implementation Shortfall 강의 |

**미확인(원칙 A)**: Sweeney 1996 MAE/MFE 원문 서지 · Edgewonk/TraderVue 내부 exit enum 세부 ·
증권거래세 본세 vs 농특세 시장별 정확 분해(브로커 원장 확인 필요) · YouTube 강의 본문(자막
다운로드 환경 throttle로 미확보, 제목만).
