# flow/10 — Exit Reason Taxonomy + Trade Attribution 6-분해 (수익 학습 루프 substrate)

> 조사일 2026-06-21. 목적 = `trade_journal` schema·sink substrate 설계 재료(라이브 미배선·trade-inert,
> 봇 off). 핵심 질문: 청산이 raw P&L만 실현하고 exit-reason·MFE/MAE·cost/tax·attribution을 버리는
> 물리 단절을 어떻게 잇고, "어느 거래가 왜 돈 벌었나"를 04 랭킹에 환류하는가? KR 시장 특성(거래세 0.20%)은?
>
> 도구: Codex GPT-5.5 xhigh 심층 synthesis(핵심) + Twitter(TCA·MFE/MAE·stop-hunt 실전) + yt-dlp(CFA L3
> Reading 24 "Trade Strategy and Execution"·Implementation Shortfall 강의 제목 확인) + V3 코드 grep.
> 원칙 A: 식별자·값은 1차출처 직접 확인. 확인 못 한 것은 "미확인" 표기.

---

## 0. 현 V3 실태 — 물리 단절 위치 (grep 확정, 추정 아님)

| 무엇 | 어디 | 상태 |
|---|---|---|
| 청산 사유(reason) **계산** | `v3_trader/position/position_manager.py` | ✅ 존재: `stop_hit`·`tp1_partial_breakeven_stop`·`tp2_partial_start_trail`·`trail_raise`·`hold`·`data_unreliable_hold`·`already_exited` |
| 청산 사유(reason) **전파** | `ManageResult.reason` (`models.py:144`) → `ExitSubmissionRow.reason` (`order_loop.py:748`) | ✅ submit 시점까지는 살아있음 |
| 청산 사유 **저널 기록** | `ExitFillRow` (`order_loop.py:766`) | ❌ **드롭**: 필드 = symbol/osm_order_id/closed/filled_qty/fill_price/realized_krw/new_qty_open. **reason 없음** |
| 실현 P&L 계산 | `_apply_exit_fills` (`order_loop.py:1642`) | ✅ `realized = (price - entry_price) * cum` — **gross만**, cost/tax 미차감 |
| MFE/MAE per-trade | `common/quant/trade_attribution.py` | ✅ 순수 math 존재 — **그러나 라이브 청산 경로에서 호출 안 됨**(백테스트 전용) |
| 누적 이벤트 sink | `shared/events/` | ❌ **빈 디렉토리**(`.gitkeep`만). JSONL emitter·EVENTS_DIR 코드 전무(grep 0건) |
| `/journal` Discord 커맨드 | — | ❌ 미구현(P8-4 계획 stub에 이름만, 코드 없음) |
| 일별 실현 P&L | `position_store.py:201` `daily_realized_pnl_krw` | ✅ 존재하나 daily-loss **게이트용 누적 스칼라**(per-trade 분해 아님) |

**근본 단절**: 청산 시점에 ① reason ② entry-context(entry/stop/R/high_water/setup) ③ 경로 통계(MFE/MAE)
④ cost/tax 분해를 **한 줄(record)로 묶어 영속하는 sink가 없다**. 데이터는 흩어진 채 매 틱 사라진다.
`realized_krw`(gross)와 daily 누적 스칼라만 남고, "왜·어느 setup이·net으로 벌었나"는 복원 불가.

---

## 1. EXIT REASON TAXONOMY (청산 사유 분류)

**원칙(Codex synthesis)**: exit reason은 "체결 후 가격 모양"이 아니라 **"청산 주문을 만든 원인"**으로
기록한다. per exit-leg 기준 항상 정확히 하나(mutually-exclusive). TP1/TP2 scale-out은 trade-level 단일
reason으로 뭉개지 말고 `exit_tier`로 leg를 보존한다.

| `exit_reason` (enum 후보) | 트리거 조건 | 진단 의미 | 환류 피드백 |
|---|---|---|---|
| `PROTECTIVE_STOP_HIT` | long: price ≤ initial/fixed stop. (V3 현 `stop_hit`이 여기 + 트레일 혼재 → **분리 필요**) | `mae_r` 크거나 stop 직후 회복 = entry late or stop too tight | entry timing·initial stop distance·변동성 사이징 재검토 |
| `TRAILING_STOP_HIT` | high-water 기반 동적 stop hit (V3 현 `trail_raise` 후 stop 발화) | `giveback_r = mfe_r − realized_r` 크면 되돌림 과다 | trail formula·ATR multiplier·step vs continuous trail 조정 |
| `TAKE_PROFIT` + `exit_tier∈{TP1,TP2}` | 사전 target price/R 도달 (V3 `tp1_..`/`tp2_..`) | TP 후 계속 가면 target too close; 미도달 잦으면 too far | tier distance·scale-out 비율·runner 정책 |
| `TIME_STOP` | max bars/minutes/days 초과 (V3 **미구현** — 감사 잔여) | thesis 미작동, 자본만 묶임 | holding horizon·alpha decay·entry quality |
| `SIGNAL_INVALIDATION` | thesis 무효화(VWAP 이탈·breakout fail·regime flip·score collapse). V3 `flow/09`·invalidation 레이어 연계 | 손실 축소인지 false invalidation인지 분리 | invalidation 신호 precision/recall 측정 |
| `SESSION_FORCED_FLAT` | day-trade 정책상 장 마감 강제 청산(KR ~15:20). V3 DAY 스타일 | overnight risk 회피 비용; 다음날 gap = opportunity cost 별도 측정 | 강제청산 컷오프 시각 튜닝 |
| `RISK_GOVERNOR_FLATTEN` | kill-switch·daily-loss·gross exposure cap·drawdown breaker. V3 `stale_protective_exit`/A3 breaker/RG-M2 | setup alpha 아님 = portfolio/system risk 이벤트 | 사이징·correlation·governor 임계 |
| `DATA_STALE_FORCED_EXIT` | quote/bar/order-state age > threshold. V3 `stale_protective_exit`/`unpriced_stale_*` | 전략 문제 아님 = data/SLA 문제 | feed 이중화·stale 정책·alerting |
| `MANUAL_OVERRIDE` | 사람 명령이 청산 원인 | 모델 성과 평가를 오염 | **랭킹 학습에서 제외** or 별도 cohort |
| `UNKNOWN_RECONCILED_EXIT` | broker balance 변동인데 신뢰가능한 exit intent/fill 원인 없음. V3 reconcile/`deficit_no_shares` 경계 | 회계/브로커/reconcile 구멍 | **alpha 분석 금지**·root-cause 티켓 필수 |

**V3 매핑 갭(핵심)**: 현 `position_manager.py`는 `stop_hit` 하나로 **보호 stop과 트레일 stop을 구분 안 함**.
저널 taxonomy는 `current_stop == initial_stop`(보호) vs `current_stop > initial_stop`(트레일 raise 이력)으로
구별 가능 — entry-context 4필드(entry_price/initial_stop/current_stop/high_water_price)가 `Position` 모델에
**이미 존재**(`models.py:85-91`)하므로 분류는 추가 데이터 없이 가능. `TIME_STOP`만 신규 트리거(미구현).

**프레임워크 근거**: MFE/MAE = John Sweeney *Maximum Adverse Excursion* (1996) 계열. R-multiple = Van Tharp
risk-normalized trade evaluation(*Trade Your Way to Financial Freedom*). stop/target/trail 개선은 원화 P&L이
아니라 `mfe_r`·`mae_r`·`giveback_r`·`realized_r`로 본다. (Twitter 실전 corroboration: @ConcretumR thin-stock
liquidity·@WillyAlgoTrade stop-hunt sweep = 보호 stop이 유동성 sweep에 걸리는 false-stop 패턴 = `mae_r`
직후 회복으로 검출.)

---

## 2. TRADE P&L ATTRIBUTION — 6(8)-WAY 분해 (no double-count)

**핵심 교정(Codex)**: Perold의 `implementation_shortfall`은 **별도 6번째 조각이 아니라 paper 대비 realized net의
총차이(parent metric)**다. slippage·cost·tax·impact와 *나란히 더하면 중복*된다. IS = 자식 조각들의 합이 되도록
분해한다. (출처: Perold 1988 *The Implementation Shortfall: Paper vs. Reality*; CFA L3 2025 Reading 24 "Trade
Strategy and Execution"=강의 제목 yt-dlp 확인; TCA 표준 = Wikipedia Transaction_cost_analysis / Implementation_shortfall.)

### 2.1 부호 규약 (positive cost = bad)
```
s        = +1 long, -1 short            (V3는 long-only → s=+1)
Q        = intended target qty (계획 수량)
q        = closed filled qty (실제 체결·청산 수량)
a_e, a_x = entry/exit ARRIVAL price (결정 시점 mid/last = decision price)
f_e, f_x = entry/exit AVG FILL price (VWAP 체결가)
N0       = Q * a_e                       (paper 기준 notional)
```

### 2.2 부모 항등식 (parent identity)
```
paper_gross_pnl   = s * Q * (a_x - a_e)                         # 무비용·무슬리피지 이상치
realized_gross    = s * q * (f_x - f_e)                         # 실체결 gross
realized_net_pnl  = realized_gross - commission - stt - surtax  # 실현 net (KR 비용 차감)
implementation_shortfall = paper_gross_pnl - realized_net_pnl   # = 아래 조각들의 합
```

### 2.3 중복 없는 분해 (IS = Σ children)
```
implementation_shortfall =
    arrival_drift_slippage        (1a) 진입~체결 사이 시장 표류
  + fill_quality_residual         (1b) 표류·임팩트로 설명 안 되는 체결 잔차 (Perold fill quality)
  + missed_opportunity_cost       (3)  미체결분 기회비용 = s*(Q-q)*(a_x-a_e)
  + commission                    (4)  명시 수수료 (양방향)
  + securities_transaction_tax    (5a) 증권거래세 (매도측)
  + agriculture_surtax            (5b) 농어촌특별세 (매도측, KOSPI 구성요소)
  + temporary_market_impact       (6a) 일시적 임팩트 (체결 후 회복)
  + permanent_market_impact       (6b) 영구적 임팩트 (회복 안 됨)
```

### 2.4 leg별 슬리피지 (drift / fill-quality / impact 3분해)
```
b_entry = s ;  b_exit = -s
raw_leg_slippage_l   = b_l * q * (f_l - a_l)          # leg의 총 슬리피지
m_l                  = 체결시점 추정 unimpacted mid
arrival_drift_l      = b_l * q * (m_l - a_l)          # 시장이 알아서 움직인 표류
fill_quality_residual_l = raw_leg_slippage_l - arrival_drift_l - market_impact_l   # 나머지

entry_slippage =  s * q * (f_e - a_e)
exit_slippage  = -s * q * (f_x - a_x)
raw_slippage   = entry_slippage + exit_slippage       # 로깅 OK
missed_opportunity = s * (Q - q) * (a_x - a_e)        # 음수 가능(미체결이 이득이었던 경우)
```
**중복 주의(Codex)**: `raw_slippage`는 로깅용으로 유용하나, market impact도 따로 로깅하면 **raw_slippage + impact를
합하지 말 것**. raw를 drift / fill-quality residual / impact로 쪼개 합산한다.

### 2.5 Market impact (square-root law)
```
impact_price_frac ≈ Y * sigma_daily * sqrt(order_qty / ADV_qty)    # Bouchaud sqrt-impact
impact_cost       ≈ kappa * qty * price * impact_price_frac
```
- `Y`, `kappa` = **calibration 필요**(라이브 측정·기본값 박지 말 것, 원칙 A/G).
- metaorder 평균 실행비용 sqrt-impact 근사 `kappa ≈ 2/3`; 선형 ramp는 `1/2`(Codex; "common" 근사로 표기 — 라이브 calibration 전 확정 금지).
- Almgren-Chriss는 temporary vs permanent 분리: **permanent = decay horizon 후 post-trade mid에서 추정**, 나머지를 temporary로.
- 출처: Almgren & Chriss *Optimal Execution of Portfolio Transactions* (2000); Bucci/Benzaquen/Lillo/Bouchaud
  arxiv:1811.05230 (linear→sqrt crossover); Tóth/Eisler/Bouchaud arxiv:1602.03043 (square-root law).

---

## 3. KR 시장 특성 (거래세·세금) — 1차출처 확인

| 항목 | 값 | 출처 / 비고 |
|---|---|---|
| 증권거래세+농특세 합산 (매도측) | **0.20%** | V3 `common/quant/cost_model.py:45` `tax_rate_pct=0.20` 주석=2026 statutory, 2026-01-01 시행 |
| KOSPI 구성 | 증권거래세 0.05% + 농어촌특별세 0.15% = 0.20% | Codex; `cost_model.py:45` 주석 동일. **라이브 enable 전 현행법 재확인 필수** |
| KOSDAQ 구성 | 증권거래세 0.20% + 농특세 0% = 0.20% | Codex; 동일 |
| 권위 출처 (재확인용) | 증권거래세법 / 농어촌특별세법 (law.go.kr) | Codex 인용. **하드코딩 상수 금지 → date+market effective tax table 권장** |
| 수수료 | KIS broker-schedule rate (V3 기본 0.015% 양방향) | `cost_model.py:44` `commission_rate_pct=0.015` — to-be-tuned |

**설계 함의(Codex)**: 세율은 하드코딩 상수가 아니라 **(date, market) effective tax table**로 — KOSPI/KOSDAQ
분해가 다르고, 법 개정 시 과거 거래는 당시 세율로 귀속해야 forward 측정이 정확. V3는 현재 단일 0.20% 합산 →
저널이 `securities_transaction_tax_krw`와 `agriculture_surtax_krw`를 **분리 필드**로 보존하면 향후 시장별
분해·법 개정 추적이 가능(지금은 합산값을 두 필드에 안분하거나 STT만 채우고 surtax는 None=미분리로 정직 표기).

---

## 4. 저널 record SCHEMA 후보 필드 (per closed-trade)

> 타입/단위/계산법/None-semantics. V3 재사용 가능 출처를 `[V3:...]`로 표기. None = "산출 불가" 정직(원칙 A·날조 금지).

### 4.1 식별·컨텍스트 (8)
| field | type/unit | 계산 / None |
|---|---|---|
| `trade_id` | str | 안정 id(run_id+symbol+entry_ts). never None |
| `symbol` | str | KR 티커. `[V3: Position.symbol]` |
| `market` | enum | `KOSPI`/`KOSDAQ`. 미매핑 시 None |
| `side` | enum | `LONG`(V3 long-only). `[V3: long 기준 가드]` |
| `setup_archetype` | str | 진입 setup 태그(랭킹 환류 키). 미상 None `[V3: candidate playbook/thesis]` |
| `entry_decision_ts` | datetime KST | 신호/주문 결정 시각 `[V3: Position 보강 필요 — opened_at 미보존]` |
| `exit_decision_ts` | datetime KST | 청산 intent 시각 `[V3: ManageResult.evaluated_at_utc]` |
| `holding_seconds` | int sec | exit−entry. ts 결손 시 None |

### 4.2 수량·가격 (10)
| field | type/unit | 계산 / None |
|---|---|---|
| `target_qty` | int shares | 계획 수량 Q `[V3: Position.qty_initial 근사]` |
| `closed_qty` | int shares | 청산 체결 q `[V3: ExitFillRow.filled_qty 누적]` |
| `fill_ratio` | float 0–1 | closed/target. target 0이면 None |
| `entry_arrival_price_krw` | KRW/share | 진입 결정시 mid/last `[V3: candidate capture_price 근사·신규 캡처]` |
| `entry_avg_fill_price_krw` | KRW | VWAP 체결 `[V3: Position.entry_price]` |
| `exit_arrival_price_krw` | KRW | 청산 결정시 mid/last `[V3: ManageResult.exit_price/PriceSnapshot]` |
| `exit_avg_fill_price_krw` | KRW | VWAP 청산 `[V3: ExitFillRow.fill_price]` |
| `initial_stop_price_krw` | KRW | 진입시 stop `[V3: Position.initial_stop]` |
| `final_stop_price_krw` | KRW | 청산시 활성 stop `[V3: Position.current_stop]` |
| `initial_risk_per_share_krw` | KRW | abs(entry−initial_stop) = R `[V3: Position.per_share_risk]` |

### 4.3 청산 분류 (3)
| field | type/unit | 계산 / None |
|---|---|---|
| `exit_reason` | enum | §1 taxonomy 1개. 불명 시 `UNKNOWN_RECONCILED_EXIT` `[V3: ManageResult.reason 매핑]` |
| `exit_tier` | enum | `TP1`/`TP2`/`FINAL`/`NONE` `[V3: PositionAction PARTIAL_EXIT tier]` |
| `max_data_age_seconds` | int sec | 청산 트리거시 최대 데이터 age(stale exit 필수) `[V3: staleness 카운트]` |

### 4.4 경로 통계 MFE/MAE (6) — `[V3: trade_attribution.Excursions 전체 재사용]`
| field | type/unit | 계산 / None |
|---|---|---|
| `mfe_pct` | float % | 보유중 최대 유리 excursion `[V3: Excursions.mfe_pct]` |
| `mae_pct` | float % | 보유중 최대 불리 excursion `[V3: Excursions.mae_pct]` |
| `mfe_r` | float R | mfe/initial_risk. stop 결손 None `[V3: Excursions.mfe_r]` |
| `mae_r` | float R | mae/initial_risk(≤0). None 동일 `[V3: Excursions.mae_r]` |
| `mfe_bar` / `mae_bar` | int | 극값 bar 인덱스(-1=극값 없음) `[V3: Excursions.mfe_bar/mae_bar]` |
| `giveback_r` | float R | `mfe_r − realized_r`(되돌림). mfe 없으면 None |

### 4.5 P&L·분해 (13) — `[V3: cost_model/slippage/risk_metrics 재사용]`
| field | type/unit | 계산 / None |
|---|---|---|
| `paper_gross_pnl_krw` | KRW | s·Q·(a_x−a_e) |
| `realized_gross_pnl_krw` | KRW | s·q·(f_x−f_e) `[V3: 현 realized_krw가 이것]` |
| `realized_net_pnl_krw` | KRW | gross − 비용 − 세금 `[V3: cost_model.round_trip_pct 차감]` |
| `realized_r_multiple` | float R | net / (R·qty) (Van Tharp expectancy 입력) |
| `implementation_shortfall_krw` | KRW | paper_gross − realized_net (부모 = Σ아래) |
| `entry_slippage_krw` | KRW | s·q·(f_e−a_e) `[V3: slippage 모델 검증]` |
| `exit_slippage_krw` | KRW | −s·q·(f_x−a_x) |
| `fill_quality_cost_krw` | KRW | drift·impact 제외 잔차. 벤치마크 없으면 None |
| `missed_opportunity_cost_krw` | KRW | s·(Q−q)·(a_x−a_e). 음수 가능 |
| `commission_krw` | KRW | broker 실비용. 미상 None, 진짜 0만 0 `[V3: cost_model.commission_rate_pct]` |
| `securities_transaction_tax_krw` | KRW | 매도 notional × STT율 `[V3: cost_model.tax_rate_pct 안분]` |
| `agriculture_surtax_krw` | KRW | 매도 notional × 농특세율. 미분리 None `[V3: 현재 합산 → 분리 보강]` |
| `market_impact_temp_krw` / `market_impact_perm_krw` | KRW | `[V3: slippage.square_root_impact_bps 재사용]`. calibration 전 None |

→ 총 ~40 필드. **MFE/MAE 6 + cost/tax/impact 7 = trade_attribution.py·cost_model.py·slippage.py 순수 math
전부 재사용**. 신규 = exit_reason taxonomy 매핑 + arrival-price 캡처 + record 컨테이너 + JSONL sink.

---

## 5. 04 RANKING 환류 (수익 학습 루프)

**원칙(Codex)**: gross hit-rate가 아니라 **net R**로 setup을 랭킹.
```
expected_net_R(setup) = shrink(mean(realized_R | setup))
                      = gross_edge_R − E[slippage_R] − E[commission_R] − E[tax_R] − E[impact_R]
```
attribution이 *무엇을 고칠지* 진단:
- gross+ / net− : setup은 작동하나 유동성/주문방식이 죽인다 → 체결 개선.
- stop exits 지배 + high `mae_r` : entry timing/stop 배치 문제.
- trailing exits + high `giveback_r` : trail too loose or exit latency.
- TP1/TP2 후 큰 post-exit MFE : target too close.
- risk/data/manual exits : alpha 랭킹에서 **제외** or 별도 cohort(오염 차단).

**소표본 반과적합(원칙 G, V3 핵심)**: 수십 거래로 다수 feature 가중치 fitting 금지.
- **shrinkage**: `shrunk_mean_g = n_g/(n_g+k)·mean_g + k/(n_g+k)·global_mean` (Bayesian/Stein 수축).
- **day-clustering**: KR 같은날 종목은 regime·유동성·뉴스·시장 beta 공유 → day-clustered bootstrap /
  cluster-robust CI. `[V3: stratified_test.py·tag_day_stratified.py가 이미 day-clustering-correct exact 2x2
  CMH 구현 — 저널 realized_R을 이 substrate에 먹이면 됨]`
- **multiple-testing**: feature family 사전등록·forward 후에만 갱신·다중검정 페널티. Lo Sharpe inference,
  Bailey/López de Prado Deflated Sharpe·PBO. `[V3: common/quant DSR/PBO·signal_unit_registry·tag_edge_report
  BHY q-value 이미 보유 — realized_R cohort을 동일 측정기에 연결]`

---

## 6. V3 재사용 / 갭 요약

**재사용 (이미 있음, 호출만 배선)**:
- `common/quant/trade_attribution.py` — `compute_mfe_mae`·`Excursions`·`TradeAttribution`(per-trade row 컨테이너 = 저널의 골격!)
- `common/quant/cost_model.py` — `KrCostModel.round_trip_pct`(commission 양방향 + 증권거래세 매도측 + slippage)
- `common/quant/slippage.py` — `size_aware_slippage_bps`·`square_root_impact_bps`(Bouchaud/Almgren market impact)
- `common/quant/risk_metrics.py` — `value_at_risk`·`conditional_value_at_risk`·`max_drawdown`(포트폴리오 집계)
- `v3_discord/scanner/reject_tracker/verdict.py` — `VerdictParams.is_missed`(net-of-cost counterfactual = missed opportunity 측정)
- `v3_discord/scanner/.../stratified_test.py`·`tag_day_stratified.py`·`tag_edge_report.py` — day-clustering·FDR·DSR/PBO 측정기(realized_R cohort 환류처)
- `v3_trader/position/models.py` `Position` — entry_price/initial_stop/per_share_risk(R)/current_stop/high_water_price/qty_initial/state(taxonomy 분류·R 정규화 입력 전부 보유)
- `v3_trader/position/position_manager.py` `ManageResult.reason`/`exit_price` — 청산 사유·청산가(submit까지 살아있음)

**갭 (신규 — substrate 작업)**:
1. **exit_reason taxonomy 매핑** — `stop_hit`을 `PROTECTIVE_STOP_HIT` vs `TRAILING_STOP_HIT`로 분리(current_stop>initial_stop 판정). `TIME_STOP`·`SESSION_FORCED_FLAT`·`SIGNAL_INVALIDATION`·`RISK_GOVERNOR_FLATTEN` enum 정식화.
2. **trade_journal record dataclass** — §4 ~40필드 frozen dataclass + `to_dict`/`from_dict`(하위호환·None-honest). `TradeAttribution`을 superset으로 확장 or 감싸기.
3. **arrival-price 캡처** — entry/exit 결정시점 mid를 저널에 캡처(현 `ExitFillRow`엔 fill만). slippage 분해의 벤치마크.
4. **JSONL sink** — `shared/events/`(현재 빈 디렉토리)에 per-closed-trade 1줄 append(atomic). `_apply_exit_fills`의 FULL_EXIT pop 시점에 emit(trade-inert·관찰만·라이브 P&L 무영향). reason+entry-context+MFE/MAE+cost분해를 한 줄로 묶음.
5. **MFE/MAE 라이브 트래킹** — `compute_mfe_mae`는 forward-bar 경로를 받음. 라이브는 보유중 high/low를 누적(`Position.high_water_price`는 high만 있음 → low_water 보강 필요)해야 청산시 Excursions 산출 가능.
6. **/journal Discord 리더** — `shared/events/` JSONL 읽어 read-only 요약(P8-4 plan, 미구현).
7. **agriculture_surtax 분리** — 현 합산 0.20%를 STT/surtax 분리 필드로(향후 시장별·법개정 추적).

**substrate-우선 권고(봇 off)**: 1·2·5·7은 trade-inert 순수 math/schema → 지금 자율 가능(Codex 검수 슬라이스마다).
3·4는 order-path 인접(`_apply_exit_fills` 배선) → SHADOW 누적 + attended + Codex /codex-safety 후순위. 6은 읽기전용.

---

## 7. 출처

- **Codex GPT-5.5 xhigh synthesis** (2026-06-21, read-only) — exit taxonomy·6-way IS identity·schema 40필드·랭킹 환류·소표본 규율. (cross-check 후 채택; 환각 게이트 = 아래 1차출처·V3 grep 대조)
- Perold (1988) *The Implementation Shortfall: Paper vs. Reality*, J. Portfolio Management — IS 부모 항등식.
- CFA 2025 Level III Reading 24 "Trade Strategy and Execution" — IS 분해 표준(강의 제목 yt-dlp 확인: `P9eIC77FU74`; "Implementation Shortfall Explained CFA Level III" `Okzx4_oFc6w`. **자막은 봇차단으로 미추출** = 제목 레벨 corroboration만).
- Sweeney (1996) *Maximum Adverse Excursion* — MFE/MAE 경로 통계 (V3 trade_attribution.py docstring도 Sweeney 1996 인용).
- Van Tharp *Trade Your Way to Financial Freedom* — R-multiple expectancy.
- Almgren & Chriss (2000) *Optimal Execution of Portfolio Transactions* — temporary/permanent impact 분리.
- Bucci et al. arxiv:1811.05230; Tóth et al. arxiv:1602.03043 — square-root market-impact law.
- Lo (2002) *The Statistics of Sharpe Ratios*; Bailey & López de Prado — Deflated Sharpe / PBO (소표본 과적합).
- 증권거래세법·농어촌특별세법 (law.go.kr) — KR 매도측 세율 권위 출처(라이브 enable 전 현행 재확인).
- Twitter 실전 신호: @macro_synergy(TCA 개요)·@ConcretumR(thin-stock 유동성=execution constraint)·
  @WillyAlgoTrade·@L1vsun(market order repricing=slippage/fill-quality 체감) — 정성 corroboration(권위 아님).
- V3 코드 grep (원칙 A 1차대조): `common/quant/{trade_attribution,cost_model,slippage,risk_metrics}.py`·
  `v3_trader/{position/{models,position_manager}.py,runtime/order_loop.py}`·`v3_discord/scanner/reject_tracker/verdict.py`·`shared/events/`(빈).
