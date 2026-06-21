# MFE/MAE · 거래 품질 측정 · trade_journal 환류 — 조사 (flow/10_exit_attribution)

> 목적: 청산이 raw P&L만 실현하고 exit-reason·MFE/MAE·cost/tax·attribution을 버리는 물리 단절을
> 잇는 `trade_journal` schema·sink substrate 설계 재료. 봇 off · trade-inert · 라이브 미배선.
> 규율(원칙 A): 모든 식별자·수치·출처는 1차 확인. yt-dlp 자막 추출은 SABR/포맷 차단으로 불발 →
> 영상은 제목만 인용(자막 본문 미확인). 코드 주장은 grep/read로 file:line 확정.
> 작성: 2026-06-21. 검증: Codex GPT-5.5 xhigh 적대 합성(file:line 5건 실코드 대조 후 채택).

---

## 0. 핵심 결론 (한 줄)

V3에는 **순수 MFE/MAE 수학(`compute_mfe_mae`)·KR 비용모델(`KrCostModel` tax 0.20%)·append-only JSONL
sink 패턴(`EventLogWriter`)·look-ahead firewall 템플릿(`RejectRecord`/`RejectVerdict` 2-phase)이 이미
존재**한다. 진짜 빈칸은 **청산 시점에 이 조각들이 한 행(`TradeJournalRecord`)으로 결합되지 않는 것**과
**라이브 청산이 gross realized만 남기고 exit-reason·MFE/MAE·세금 분해를 버리는 것**이다. 따라서
substrate 1차 구현 = 순수 schema + 비용분해 헬퍼 + exit-leg sink + 오프라인 로더, 라이브 배선은 후속.

---

## 1. 방법론 (MFE/MAE → 거래 품질 정량화)

### 1.1 정의 (Sweeney 1996 — 1차 개념 원천)

- **MAE (Maximum Adverse Excursion)** = 청산 전, 진입가 대비 가격이 **불리하게** 움직인 최대폭. 롱
  기준 `MAE% = (EntryPrice − LowestPrice) / EntryPrice × 100` (≤0 부호로 V3 저장). 수익 마감한
  거래조차 보유 중 겪은 "최대 고통"을 드러낸다 — 최종 P&L이 영구히 감추는 정보.
  출처: John Sweeney, *Maximum Adverse Excursion: Analyzing Price Fluctuations for Trading
  Management* (Wiley, 1996; Goodreads/Amazon ISBN 9780471141525). 식 verbatim: tradingmetrics.com
  docs (Kaufman 6th Ed.·Sweeney 1996 인용).
- **MFE (Maximum Favorable Excursion)** = 청산 전 도달한 최대 미실현 이익. 높은 MFE + 낮은 최종 =
  "테이블에 두고 온 이익"(target이 너무 짧았다).
- **부호 규약(V3 parity, Sweeney init_tracker)**: 진입가가 baseline → MFE ≥ 0, MAE ≤ 0. 하락만 한
  거래는 MFE=0(음의 "favorable" 아님), 상승만 한 거래는 MAE=0. 경로가 진입가를 한쪽으로 못 넘으면
  그 bar index = −1 (sentinel). → `common/quant/trade_attribution.py:78-84`에 이 규약 그대로 구현됨.

### 1.2 stop이 필요보다 넓은가 / target이 짧은가 — 정량화 절차

1. **R-정규화**: 거래 간 비교를 위해 excursion을 진입 리스크로 나눈다.
   `MFE_R = MFE / |entry − stop|`, `MAE_R = MAE / |entry − stop|`. MAE_R = −1.0R = "스톱까지 다 왔다".
   → V3 `compute_mfe_mae(stop_price=)`가 정확히 이것 (`trade_attribution.py:128-138`), outlier clamp
   `mae_r_floor=-2.0`/`mfe_r_cap=10.0` 포함(2x 스톱 관통 = 데이터품질 의심).
2. **승자/패자 분리(Sweeney scatter)**: 100+ 거래에서 MAE vs 최종 P&L 산점도 → **승자는 특정 MAE
   임계 아래로 군집, 패자는 그 너머로 확장**되는 경계가 보인다. 그 경계가 데이터 기반 스톱 위치.
   출처: QuantifiedStrategies / tradingmetrics docs.
3. **스톱 타이트닝 규칙(실전 rule of thumb)**: "승자의 평균 MAE가 낮은데 스톱은 그보다 훨씬 넓으면
   = 불필요한 리스크." 예: 승자 대부분이 −2% 이상 안 가는데 스톱 −5% → 3% 과잉 리스크.
   출처: tradingmetrics docs (illustrative, 공식규칙 아님). 실무가 합의: @CryptoCred TA thread
   (id 1296516783738945536) "승자의 평균 MAE가 낮으면 더 타이트한 스톱 고려", @kieran__duff
   (id 2061753188060217459) "MAE = 워크오프(woke off) 전 각 거래가 먹은 heat".
4. **target 평가(MFE)**: 승자의 MFE 분포가 실현 이익보다 크게 우측이면 target/trail이 이익을 너무
   일찍 끊는다 → exit efficiency 낮음.

### 1.3 E-Ratio (Edge Ratio) — 진입 신호 품질·보유기간 진단 (Curtis Faith)

- **정의**: `E-Ratio = (평균 MFE/ATR) ÷ (평균 |MAE|/ATR)`. MFE·MAE를 **진입 시점 ATR로 정규화**해
  종목·시장 간 비교 가능하게 한 뒤, 각 time step(bar)마다 평균 비율을 낸다.
  출처: Curtis Faith, *Way of the Turtle* (McGraw-Hill, 2007); buildalpha.com/what-is-e-ratio,
  strategyquant.com Edge Ratio.
- **해석**: E=1.0 균형(엣지 없음), >1.0 우호(높을수록 신호 품질↑), <1.0 불리(역엣지). 랜덤
  baseline 곡선 위에 있어야 의미.
- **보유기간 진단(핵심)**: E-Ratio를 bar별로 그리면 곡선. "bar 6에서 E-Ratio가 절벽처럼 떨어지면
  15 bar 보유는 무의미" → **엣지가 사는 보유기간**을 데이터로 고른다. 출처: buildalpha (verbatim:
  "E-Ratio falls off a cliff at bar 6... then it probably does not make sense to hold for 15 bars").
  → **V3 직접 연결**: `common/quant/multi_horizon.py`가 이미 같은 path를 {1,3,5,10} bar로 truncate해
  horizon별 forward edge를 낸다(`multi_horizon.py:1-22`). E-Ratio 곡선 = multi-horizon의 per-trade
  MFE/MAE 버전. "measurement only, never auto-applied weight"(`:8-9`)도 동일 원칙.

### 1.4 집계 지표 — 거래 시스템 품질 (Van Tharp 1998)

- **Expectancy** = (평균이익 × 승률) − (평균손실 × 패율). R 단위면 R-multiple 분포의 평균.
- **R-multiple** = 결과 ÷ 진입 리스크 R. 모든 거래를 R 단위로 표현.
- **SQN (System Quality Number)** = `(E / σR) × √n`. E=R 기대값, σR=R분포 표준편차, n=거래수.
  거래수 보정 포함된 시스템 품질. 출처: Van Tharp, *Trade Your Way to Financial Freedom*
  (McGraw-Hill, 1998); vantharpinstitute.com, traderssecondbrain expectancy guide.
- **Efficiency 3종(Sweeney/Edgewonk 계열, 자막 미확인·제목만)**: entry efficiency·exit efficiency·
  total efficiency = 실현 이익 ÷ 가능했던 이익(MFE 기준). YT: "Improve Your Entries, Exits & Stop
  Placement with MFE and MAE Analysis" (ProTradeJournal, id XANArXC15AY), "Most important metrics
  about your trading" (Edgewonk, id VD_La5bi9t8). ⚠️ 자막 추출 불발 → 식 미확인, 개념만.

---

## 2. 한국 시장 특성 (거래세·세금)

- **증권거래세 2026 = 0.20%, SELL-side only**. 구성: KOSPI 거래세 0.05% + **농어촌특별세 0.15%** =
  0.20%; KOSDAQ 0.20%; KONEX 0.10%(불변). 2026-01-01 시행(0.15%→0.20% 인상). 약 70%가 개인 부담.
  출처: PwC Korea "Other taxes", EY/신&김/이앤고 2025 세제개편, Bloomberg Tax, socialnews.xyz
  (2025-11-30). → **V3 `common/quant/cost_model.py:45` 필드주석과 정확 일치**(이미 검증된 값).
- **schema 함의**: 세금은 **각 SELL leg의 notional에만** 부과 → 진입 leg는 `entry_tax_alloc_krw=0`,
  각 exit leg는 `exit_tax_krw = exit_gross_notional_krw × 0.20%`. 부분청산(TP1/TP2/runner)은 leg마다
  독립 과세 → leg별 세금 분해 필수(round-trip 단일 합산은 leg별 비용 왜곡).
- **net-of-cost 우선 원칙**: V3는 이미 `RejectVerdict`가 net-of-cost(`cost_pct` 주입)로 MISSED를
  판정한다(`reject_tracker/verdict.py:42-44`). trade_journal도 `net_pnl_krw`/`net_return_pct`/
  `r_multiple_net`를 1급 필드로 두어야 "gross 환상" 차단.
- **slippage**: 시장가 체결 각 leg에 bps. LIMIT leg는 slippage 0(`cost_model.py:81`). 풀백 지정가
  진입은 entry slippage 0, 시장가 스톱청산은 exit slippage 부과 — leg별 market/limit 플래그 필요.

---

## 3. V3 기존 자산 vs 갭 (file:line, 전건 grep 확인)

| 필요 기능 | V3 보유 (file:line) | 실제 갭 |
|---|---|---|
| **(a) per-trade MFE/MAE in R** | 순수 `compute_mfe_mae`→`Excursions(mfe_pct/mae_pct/mfe_r/mae_r/mfe_bar/mae_bar)` `common/quant/trade_attribution.py:39,66`. `Position`이 `entry_price/initial_stop/per_share_risk/high_water_price` 보유 `v3_trader/position/models.py:79-91`. paper orchestrator `_low_water` fill 초기화+tick 갱신 `v3_trader/loop/orchestrator.py:472,285`. dashboard `mfe_r/mae_r` 라이브 계산 `v3_trader/loop/dashboard_producer.py:96-98`. | **청산 시 폐기**: `_apply_manage_result`가 exit 때 `_low_water.pop` `orchestrator.py:325`, `_realize_exit`는 raw P&L만 누적 `orchestrator.py:336-345`. **라이브 `order_loop`은 `high_water_price`만 갱신, low-water/MAE 추적 필드 없음**(running MAE 미존재). |
| **(b) E-Ratio (MFE/MAE ÷ ATR-norm)** | ATR은 entry sizing 입력 `IndicatorFeed.get_atr`; `SizingResult.atr_mult_used/per_share_risk` `v3_trader/position/risk_sizer.py`. multi-horizon 곡선 인프라 `common/quant/multi_horizon.py`. | **entry ATR이 `Position`/`EntryDecision`에 영속 안 됨** → per-trade `mfe_atr/mae_atr` 저장 + 집계 `avg(MFE/ATR)÷avg(\|MAE\|/ATR)` 신설 필요. |
| **(c) exit-reason taxonomy** | `position_manager` reason 문자열 존재: `stop_hit`·`tp1_partial_breakeven_stop`·`tp2_partial_start_trail`·`trail_raise`·`data_unreliable_hold`·`hold` `v3_trader/position/position_manager.py:77,92,106,116,123`. live `ExitSubmissionRow.reason` `v3_trader/runtime/order_loop.py:729`. | **`ExitFillRow`에 reason 없음** `order_loop.py:765-787`; `OrderSidecar`가 SELL reason 미저장 → fill 단독으로 "왜 팔았나" 소실. reason의 durable 전파가 갭. |
| **(d) net cost/tax 분해** | `KrCostModel`(commission both·tax sell-only 0.20%) `common/quant/cost_model.py:36,45,58`. PaperBroker `PaperFill.slippage_krw/commission_krw/tax_krw/net_cash_krw` `v3_trader/execution/paper_broker.py:100-104`. | **라이브 `_apply_exit_fills`는 `(price−entry)×cum` gross만** `order_loop.py:1643`; 코드 주석도 "realized P&L ignores KR fees/tax, a small documented optimism" `order_loop.py:2682` 인정. → journal은 `cost_source`(paper_fill/estimated_kr_cost/broker_statement) 분리 필수. |
| **(e) entry-feature snapshot** | `CandidateItem`(rank/scores/candidate_types/engine_votes/playbooks/risk_flags/thesis) `common/contracts/candidate_schema.py`; `EntryDecision`(action/qty/entry/stop/risk_score/activation_state/rvol_band) `common/contracts/entry_decision_schema.py`. | **`Position`에 attribution용 feature snapshot 없음** `models.py:79`. 진입 시점 feature를 leg에 동결하는 구조 갭. |
| **(f) 보유기간 cliff** | `multi_horizon` {1,3,5,10} bar forward edge, look-ahead truncation `common/quant/multi_horizon.py:1,61`. | journal에 `holding_bars/holding_seconds/holding_horizon_bucket` 없음 → exit과 horizon 연결 갭. |
| **(g) expectancy/R/SQN 집계** | backtest summary `win_rate/avg_net_return_pct/total_net_return_pct/cvar_5pct(<30 honest-None)/max_drawdown` `common/quant/backtest.py:131,229`. DSR/PBO `common/quant/overfitting.py`. | **R-multiple expectancy·SQN을 trade-journal 집계로 미존재**. 먼저 leg-level `r_multiple_net/gross` 필요. |
| **(h) durable JSONL sink** | `append_jsonl`(append-only, upsert 불가, first-wins) `common/utils/atomic_json.py:109`. `EventLogWriter`(`entry_decision_log/position_action_log/paper_order_log/missed_winner_log` + `from_entry_decision` 변환 precedent) `v3_trader/audit/event_logs.py:25,30-33,147,163`. | **`shared/events/`는 빈 디렉토리**(`.gitkeep`만). flow 문서도 sink 부재 명시 `flow/00_OVERVIEW.md`. → `trade_journal.exit_leg.v1.jsonl` 신설 + `EventLogWriter`에 leg 메서드 추가. |

**핵심 갭 요약**: 인프라(수학·비용·sink·firewall 템플릿)는 다 있다. 빈칸은 ① 청산 시점 결합 행
(`TradeJournalRecord`) ② 라이브 청산의 reason/excursion/세금 영속화(라이브 배선 = 후속) ③ entry ATR
+ feature snapshot 동결.

---

## 4. schema 필드 후보 (`TradeJournalRecord` — one row per exit leg)

**leg 단위 권고 근거**: TP1/TP2/runner는 각각 SELL notional·tax·reason·MFE/MAE·R이 다름. round-trip
단일행 + `legs[]`는 부분청산마다 기존 JSONL 행을 rewrite해야 해 append-only(`append_jsonl` upsert 불가)
와 충돌. → **leg당 1행, `trade_id`로 묶어 round-trip view는 나중에 derive**. (reject_tracker가
RejectRecord/Verdict를 분리 보관하는 것과 동형 패턴.)

식별/연결: `schema_version`·`record_type="trade_exit_leg"`·`journal_created_at_utc`·`run_id`·
`trade_id`·`symbol`·`side`·`market`.

진입(동결, R anchor): `entry_order_id`·`entry_broker_order_no`·`entry_decided_at_utc`·
`entry_filled_at_utc`·`entry_trading_date`·`entry_price`·`entry_qty_initial`·`entry_notional_krw`·
`initial_stop`·`per_share_risk`·`entry_atr`·`atr_mult_used`·`risk_amount_krw`.
> ⚠️ R anchor는 **entry 동결값**(`entry_price`/`initial_stop`/`per_share_risk`/`entry_atr`)으로 MFE_R·
> MAE_R·E-ratio 계산 — trailing `current_stop` 쓰면 거래 간 비교 깨짐. `Position`이 이미
> `per_share_risk == entry_price − initial_stop` 불변식 강제(`models.py:106`) → journal도 동일 동결.

청산 leg: `exit_leg_index`·`exit_order_id`·`exit_broker_order_no`·`exit_submitted_at_utc`·
`exit_filled_at_utc`·`exit_action`(partial_exit/full_exit)·`exit_reason`·`is_final_leg`·
`qty_open_before_exit`·`exit_qty`·`qty_open_after_exit`·`exit_price`.

excursion(outcome, **entry 동결 R/ATR 기준**): `high_water_price`·`low_water_price`·`mfe_pct`·
`mae_pct`·`mfe_r`·`mae_r`·`mfe_atr`·`mae_atr`.

비용/손익(KR, net 1급): `entry_gross_notional_alloc_krw`·`entry_commission_alloc_krw`·
`entry_slippage_alloc_krw`·`entry_tax_alloc_krw`(KR buy=항상 0)·`exit_gross_notional_krw`·
`exit_commission_krw`·`exit_tax_krw`(SELL only = sell notional × 0.20%)·`exit_slippage_krw`·
`gross_pnl_krw`·`net_pnl_krw`·`gross_return_pct`·`net_return_pct`·`r_multiple_gross`·`r_multiple_net`·
`cost_model_version`·`cost_source`(paper_fill/estimated_kr_cost/broker_statement).
> 부분청산 비용배분: entry commission/slippage/cost-basis를 `exit_qty/entry_qty_initial` 또는 VWAP
> position basis로 leg에 배분(double-count 방지).

보유/horizon: `holding_seconds`·`holding_bars`·`holding_horizon_bucket`.

attribution(allowlist, §5): `entry_feature_version`·`entry_features: dict`·`data_quality: dict`.

---

## 5. look-ahead / measure-first 방화벽 (원칙 G)

**경고 출처**(twitter @aliaskar92, id 2061799349365973161 verbatim): "MAE/MFE are anti-causal, great
for design, look-ahead bias if you filter entries with them." → MFE/MAE/E-ratio는 **미래 high/low를
본 outcome**이라 entry/ranking 필터로 쓰면 즉시 look-ahead.

구조적 방화벽(V3 `RejectRecord`/`RejectVerdict` 2-phase 미러):
1. **2-phase 분리**: RejectRecord는 캡처 시점 forward 미래값 0(`reject_tracker/models.py:4,185`),
   Verdict는 window 경과 후 계산(`:5`). trade_journal도 leg row를 **closed exit 이후에만** 생성, open
   position 중간 snapshot을 별 record로 안 만든다.
2. **entry_features allowlist**: entry 당시 `CandidateItem`/`EntryDecision`에서 온 필드만. `mfe_*`·
   `mae_*`·`pnl_*`·`exit_reason`은 **절대 entry_features에 금지**(코드/테스트 드리프트 가드로 강제).
3. **outcome log 격리**: `shared/events/trade_journal.*.jsonl`은 outcome 로그 → scanner/ranker가
   직접 import 불가(프로세스 경계: v3_discord ↛ v3_trader, 파일경계만). reject_tracker의
   scanner-side 격리와 동형.
4. **measure-then-weight 단계 강제**: raw journal → flow/04 weight 직결 금지. "snapshot → later
   verdict → edge evidence → promotion" 단계(`multi_horizon` "measurement only" `:8`).

---

## 6. flow/04 ranking 환류 엣지 (어느 거래가 왜 돈 벌었나)

최소 honest attribution key(고카디널리티 회피, entry-time tag):
- `scan_profile`·`scan_mode`·`selection_policy`·`scanner_git_sha`
- `candidate_type_primary`·`allowed_playbook_primary`·`engine_votes` tag set
- `activation_required`·`activation_state`·`rvol_band`·`risk_flags`·`soft_penalty_codes`
- `thesis_type`·`style`·`expected_path`·`scenario_basis`
- `kospi_regime`/`market_context` bucket·`market_cap_tier`·liquidity/turnover/spread bucket
- `rank_bucket`·`context_score_bucket`(정확 score 그룹핑 금지 — 과적합)
- `symbol`·정확가·free-text `thesis_text`는 debug 저장 OK, **ranking key 금지**.

**패턴**: reject_tracker tag→verdict→edge 미러. 종가 closed round-trip을 entry-feature로 그룹핑→
forward edge 측정(net-of-cost).

**샘플 하한(원칙 G, 가중 전)**: improvement_loop 기계최소 `min_obs_per_cohort=4`·`min_cohorts=2`
(≥2 disjoint cohort, `reject_tracker/improvement_loop.py:303-304,311`). backtest tail은 <30이면
honest-None(`backtest.py:229`). → **권고: feature key당 최소 30 closed round-trip + ≥2 독립 cohort +
DSR/PBO gate 통과 전 flow/04 weight 금지(그 전엔 report-only)**. 부분청산 leg를 독립표본으로 세지
말 것(round-trip 단위로 집계).

---

## 7. substrate 지금 구축 시 TOP 3 리스크

1. **consumer-less schema = dead infra (원칙 D)**: `shared/events/` 빈 substrate. 1차는
   dataclass + 비용분해 헬퍼 + sink + 오프라인 로더 fixture까지만, 라이브 order-path import는 차단.
   라이브 배선(exit_reason durable 전파·live low-water 추적·entry feature/ATR 동결)이 선결.
2. **부분청산 P&L double-count**: 라이브 `_apply_exit_fills`는 SELL order별 cumulative filled qty
   기준 realized 계산(`order_loop.py:1559,1643`). journal이 partial-fill delta와 completed leg를 구분
   못하면 TP1/TP2/runner P&L 중복 기록 → `exit_order_id + cum_filled/delta + idempotency` 필수.
3. **net P&L false precision**: PaperBroker는 fee/tax 분해 있으나(`paper_broker.py:100-104`) 라이브
   KIS path는 gross(`order_loop.py:1643`). 처음부터 `cost_source` 박아 추정치(estimated_kr_cost)와
   실정산(broker_statement) 분리 — 안 하면 학습 데이터 오염.

---

## 8. 출처 목록

**1차 서적/학술**:
- Sweeney, J. (1996) *Maximum Adverse Excursion* (Wiley, ISBN 9780471141525) — MAE/MFE 원개념·scatter
  스톱법. [Goodreads/Amazon].
- Faith, C. (2007) *Way of the Turtle* (McGraw-Hill) — E-Ratio = MFE/MAE ÷ ATR-norm·보유기간 cliff.
  [buildalpha.com/what-is-e-ratio, strategyquant.com Edge Ratio].
- Van Tharp (1998) *Trade Your Way to Financial Freedom* (McGraw-Hill) — expectancy·R-multiple·SQN=
  (E/σR)√n. [vantharpinstitute.com, traderssecondbrain expectancy guide].
- tradingmetrics.com docs (MAE 식 verbatim·Kaufman 6th Ed. 인용), QuantifiedStrategies MAE/MFE 설명.

**KR 세금 1차**:
- PwC Korea "Other taxes"; EY/신&김/이앤고 2025 세제개편; Bloomberg Tax; socialnews.xyz(2025-11-30):
  2026-01-01 증권거래세 0.15%→0.20%(KOSPI 0.05%+농특세 0.15%, KOSDAQ 0.20%), SELL-side.

**실무가(twitter, 본문 확인)**:
- @CryptoCred TA thread (id 1296516273413787648/...783738945536/...227420753920) — MAE/MFE 스톱조정.
- @kieran__duff (id 2061753188060217459) — MAE/MFE 최적화·heat 측정.
- @aliaskar92 (id 2061799349365973161) — **MFE/MAE anti-causal, entry 필터 시 look-ahead** 경고.
- @apterostrading (id 2062897744318971914) — MAE 행동 추적.

**영상(제목만, 자막 추출 SABR 차단으로 미확인)**:
- "Improve Your Entries, Exits & Stop Placement with MFE and MAE Analysis" (ProTradeJournal,
  yt XANArXC15AY); "Most important metrics about your trading" (Edgewonk, VD_La5bi9t8); "What is Edge
  Ratio?" (StatOasis/Ali Casey, s8SheOy82nU); "Maximum Favorable Excursion" (UKspreadbetting,
  oWoFnj69eD0).

**V3 코드(grep 확정)**: `common/quant/trade_attribution.py`·`cost_model.py`·`multi_horizon.py`·
`backtest.py`·`overfitting.py`; `v3_trader/loop/orchestrator.py`·`dashboard_producer.py`;
`v3_trader/position/models.py`·`position_manager.py`; `v3_trader/runtime/order_loop.py`;
`v3_trader/execution/paper_broker.py`; `v3_trader/audit/event_logs.py`;
`v3_discord/scanner/reject_tracker/{models,verdict,improvement_loop}.py`; `common/utils/atomic_json.py`.

**도구 가용성 정직 표기**: ollama_web_search = OLLAMA_API_KEY 부재로 불발(WebSearch/WebFetch로 대체).
yt-dlp 2025.05.22 = YouTube SABR/포맷 차단으로 자막 추출 실패(제목만 인용). Codex GPT-5.5 xhigh =
적대 합성, file:line 5건 실코드 대조 후 채택(맹신 아님·원칙 A).
