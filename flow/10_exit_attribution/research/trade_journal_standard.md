# 퀀트 Trade Journal 표준 필드·방법론 조사 — `flow/10` trade_journal substrate 설계용

> 작성: 2026-06-21 · 조사 도구: Codex(GPT-5.5 xhigh, 레포 read-only + 웹검증) + WebSearch/WebFetch(1차 출처) + X(twitter CLI) 실전 트레이더 + yt-dlp 강의 인덱스 + V3 실코드 grep
> 목적: 청산 시 raw P&L만 실현하고 exit-reason·MFE/MAE·cost/tax·attribution을 버리는 현 구조의 단절을 잇는 `trade_journal` schema·sink(라이브 미배선·trade-inert) 설계 재료. "어느 거래가 왜 돈 벌었나 → 04 랭킹 환류"의 측정 기반.
> 규율: 모든 주장에 출처 인용. 1차 검증 못 한 것은 "미확인(web-unverified)" 명시. 원칙 A(추정 금지)·원칙 G(측정 전 가중 금지)·원칙 D(역할분리) 준수.

---

## 0. 핵심 결론 (TL;DR)

1. **이벤트 원장(append-only)과 폐쇄-트레이드 요약(row)을 분리하라.** SSOT = `trade_events.jsonl`(ORDER_SUBMITTED / FILL / PARTIAL_FILL / STOP_MOVED / EXIT / TRADE_CLOSED / CORRECTION). 분석·랭킹 환류는 거기서 파생한 **`closed_trades` materialized view**(1 logical trade = 1 row)가 소비. Backtrader도 trade를 "포지션 0→X→0" 단위로 정의하고 pyfolio·QuantConnect도 round-trip을 독립 bet로 복원한다([backtrader](https://www.backtrader.com/docu/trade/), [pyfolio round_trip](https://quantopian.github.io/pyfolio/notebooks/round_trip_tear_sheet_example/)). 부분체결/분할진입/분할청산은 **`trade_id` 하나 아래 `fills[]` 다수**로 둬야 win-rate·expectancy 중복집계가 안 생긴다.

2. **랭킹 환류로 직행 금지(원칙 G).** 경로는 `entry-time snapshot → closed outcome → cohort 통계 → forward 검증(DSR/PBO/≥2 disjoint cohort) → 가중`. journal에서 바로 weight를 바꾸면 과적합. tag×regime×horizon으로 슬라이스하면 우연히 좋아 보이는 cohort가 나오므로 **FDR(Benjamini-Hochberg)** 필수 — V3엔 이미 `tag_edge_report`/`breadth_cohort`에 BHY q-value 구현이 있다.

3. **R-multiple이 화폐 단위를 1R(initial risk)로 정규화하는 공통 통화.** `realized_R = (exit - entry)/(entry - initial_stop)`. 종목·사이즈·가격대가 달라도 비교 가능해진다. V3는 **이미 Position에 `per_share_risk = entry - initial_stop`(=1R)를 보존**하므로 R 계산의 분모가 라이브 경로에 실재한다(아래 §5).

4. **세 갈래의 측정축이 "왜 돈 벌었나"를 분해한다.** ① outcome(realized R, net P&L, exit_reason) ② path(MFE/MAE/ETD/efficiency — 진입·스톱·청산 중 어디가 새는지) ③ context(setup_tags/archetype/regime/scan_profile — 어느 셋업·국면이 edge인지). 이 세 축의 cohort 통계가 04 랭킹으로 가는 신호.

5. **KR 특화: 비용·세금·거래 메커니즘을 행에 박제하라.** 증권거래세 0.20%(KOSPI 0.05%+농특세 0.15%, KOSDAQ 0.20%, **2026-01-01 시행 — 1차 출처 확인**, 아래 §4), tick-size 반올림, T+2 결제, VI(변동성완화장치)·상한가 ±30%로 인한 **청산 차단(exit_blocked_by_limit)** 같은 미국 journal엔 없는 필드가 필요. net realized return은 매도세·양측 수수료·슬리피지 차감 후.

6. **V3는 substrate의 절반을 이미 갖고 있다.** `compute_mfe_mae`(MFE/MAE/R정규화/bar index, Sweeney 1996 패리티)·`KrCostModel`(round_trip_pct)·`TradeAttribution`(entry feature snapshot + excursions + realized)·triple_barrier·risk_metrics(VaR/CVaR/maxDD)·net-of-cost verdict 경로가 전부 pure로 존재. **진짜 갭 = 라이브 청산 경로가 이들을 호출해 행을 쓰는 sink가 없다는 것**(shared/events 빈 디렉토리). 아래 §6 갭 표.

---

## 1. 표준 Trade-Journal 필드 택소노미

> 그룹별로 정리. 각 필드는 **정규 이름 · 정의 · 공식/단위**. 출처는 그룹 말미. dataclass로 바로 옮길 수 있는 형태.

### 1.1 Identity / Provenance (감사·재현)
| 필드 | 정의 |
|---|---|
| `journal_id` / `trade_id` | 저널 레코드 ID / logical trade ID(여러 fill을 묶는 키) |
| `run_id` / `strategy_id` / `policy_version` | 실행 세션 / 전략 / **정책 버전**(weight 바꾸면 새 버전 → 전후 cohort 분리, §2) |
| `symbol` / `isin` / `market`(KOSPI/KOSDAQ) / `currency`(KRW) | 종목 식별 |
| `schema_version` / `code_git_sha` | 스키마·코드 버전(재계산 재현성) |
| `signal_snapshot_id` / `selection_policy` | 진입을 만든 스캔 후보 스냅샷 참조 |
| `idempotency_key` / `correction_of` | append-only 멱등성 / 정정 레코드 링크 |

### 1.2 Timing (시각·보유기간)
| 필드 | 정의/공식 |
|---|---|
| `entry_decision_ts` / `entry_order_ts` / `entry_fill_ts` (KST) | 결정·주문·체결 3시각 분리(latency 측정용) |
| `exit_decision_ts` / `exit_order_ts` / `exit_fill_ts` (KST) | 동일 3시각 |
| `trade_date` / `settlement_date` | 거래일 / **T+2 결제일**(KR) |
| `holding_calendar_sec` | `exit_fill_ts − entry_fill_ts` (벽시계) |
| `holding_market_minutes` | **장중 시간만**(09:00–15:30 KST, 휴장·점심 제외) — 보유기간의 정직한 측정 |
| `holding_bars` | 보유 봉 수(분/일 봉 기준 — bars ≠ calendar days, AmiBroker도 둘을 구분([amibroker portfolio](https://www.amibroker.com/guide/h_portfolio.html))) |

### 1.3 Sizing / Risk (사이즈·리스크)
| 필드 | 정의/공식 |
|---|---|
| `side` | LONG/SHORT (KR 현물=거의 LONG) |
| `entry_qty` / `exit_qty` / `max_open_qty` / `scale_count` | 수량 + 분할진입 횟수 |
| `entry_notional` / `exit_notional` | `vwap × qty` |
| `account_equity_at_entry` / `risk_budget_pct` / `risk_budget_cash` | 진입 시 자본 + 리스크 예산 |
| `initial_stop_price` | 진입 시 손절가(= 1R 기준선) |
| `initial_risk_per_share` | **`abs(entry_vwap − initial_stop)` = 1R(주당)**. stop이 손실방향 아니면 invalid |
| `initial_risk_cash` | `initial_risk_per_share × entry_qty` = 1R(현금) |
| `position_size_method` | 사이징 방법 라벨 |

### 1.4 Entry (진입 실행·품질)
| 필드 | 정의/공식 |
|---|---|
| `entry_signal_id` / `setup_tags` / `archetype` / `playbook` | 셋업 분류(attribution 축) |
| `intended_entry_price` / `rounded_entry_order_price` / `entry_vwap` | 의도가 / **tick 반올림가**(KR) / 실제 체결 VWAP |
| `entry_order_type` / `entry_time_in_force` / `entry_tick_size` | 주문유형·TIF·호가단위 |
| `entry_slippage_bps` | **`(entry_vwap − intended_entry_price)/intended × 10000`** (롱은 양수=불리) |
| `entry_latency_ms` | `entry_fill_ts − entry_order_ts` |

### 1.5 Exit (청산 실행·사유)
| 필드 | 정의/공식 |
|---|---|
| `exit_reason` | **STOP / TP1 / TP2 / TRAIL / TIME / SIGNAL_FLIP / MANUAL / LIMIT_BLOCKED / DATA_STALE …**(V3 실 어휘 매핑 §5) |
| `intended_exit_price` / `rounded_exit_order_price` / `exit_vwap` | 동일 3가 |
| `exit_order_type` / `exit_tick_size` | |
| `exit_slippage_bps` / `exit_latency_ms` | 진입과 대칭 |
| `triple_barrier_label` | UPPER/LOWER/VERTICAL(triple_barrier 사용 시 — V3에 구현 존재) |

### 1.6 Outcome / Performance (성과)
| 필드 | 정의/공식 |
|---|---|
| `gross_pnl` / `net_pnl` | 비용 전/후 손익(현금) |
| `realized_return_gross_pct` / `realized_return_net_pct` | `net_pnl / (buy_notional + buy_comm)` (§4 KR 공식) |
| `realized_r_gross` | LONG: **`(exit_vwap − entry_vwap)/(entry_vwap − initial_stop)`**. SHORT 부호반전 |
| `realized_r_net` | **`net_pnl / initial_risk_cash`** ← 가장 중요한 단일 환류 지표 |
| `win_loss` | net 기준 승/패 |
| `commission_buy` / `commission_sell` / `tax_sell` / `slippage_cost` / `other_fees` | 비용 분해(§4) |

> **집계(cohort) 지표** — 행이 아니라 cohort 통계: `expectancy_R = mean(realized_r_net) = win_rate·avg_win_R − loss_rate·|avg_loss_R|`; `profit_factor = gross_profit/|gross_loss|`; `payoff_ratio = avg_win/|avg_loss|`; **`SQN = √N · mean(R)/stdev(R)`** (Van Tharp; N>30 권장, 출처 §아래).

### 1.7 Path / Excursion (경로 — 진입·스톱·청산 누수 진단)
| 필드 | 정의/공식 |
|---|---|
| `mfe_pct` / `mae_pct` | LONG: `mfe = max(0, max(high) − entry)`, `mae = min(0, min(low) − entry)`. % of entry |
| `mfe_r` / `mae_r` | `mfe/1R`, `mae/1R`. **mae_r = −1.0이면 "스톱까지 다 갔다"** |
| `mfe_bar` / `mae_bar` | 극값 발생 봉 인덱스(미도달 −1) |
| `etd_pct` / `etd_r` | **End-Trade Drawdown = MFE − 실현 호가이동**(고점에서 얼마를 토했나) |
| `mfe_capture_ratio` | `realized_favorable_move / MFE` (MFE>0일 때). 낮으면 청산/트레일 누수 |
| `entry_efficiency` | LONG: **`(H − entry)/(H − L)`** (Chande) — 진입을 저점 근처서 잡았나 |
| `exit_efficiency` | **`(exit − L)/(H − L)`** — 청산을 고점 근처서 했나 |
| `total_efficiency` | **`(exit − entry)/(H − L)` = entry_eff + exit_eff − 1** |
| `edge_ratio`(cohort) | `mean(mfe_r)/mean(mae_r)` — 진입 edge의 무차원 척도(>1 = 유리한 비대칭) |

### 1.8 Context / Attribution (왜 돈 벌었나의 축)
| 필드 | 정의 |
|---|---|
| `market_regime` / `volatility_regime` / `liquidity_bucket` | 시장 국면(V3 provenance.market_regime 실재) |
| `scan_profile` / `candidate_rank` / `scout_score_at_entry` | 후보 출처·랭크·점수(V3 실재) |
| `feature_snapshot_json` / `family_scores_json` / `gate_outcomes_json` | **진입 시점** 피처/family score/게이트 결과(look-ahead 방지 — exit 후 알 수 있는 값 금지) |

### 1.9 KR Market Mechanics (§4 상세)
`kr_session_phase`, `is_half_or_special_session`, `vi_triggered`, `halt_or_suspend_seen`, `limit_up_price`, `limit_down_price`, `exit_blocked_by_price_limit`, `t_plus_2_cash_available_date`.

**§1 출처:** [Backtrader Trade 객체](https://www.backtrader.com/docu/trade/)(ref/size/price/value/commission/pnl/pnlcomm/dtopen/dtclose/barlen/history, "trade = position 0→X→0"); [pyfolio round-trip tear sheet](https://quantopian.github.io/pyfolio/notebooks/round_trip_tear_sheet_example/)(round-trip을 독립 bet로 PnL/return/duration 복원, symbol/sector 기여도); [AmiBroker Portfolio/Report](https://www.amibroker.com/guide/h_report.html)(expectancy=trade당 평균손익, profit factor, payoff ratio, bars vs calendar days). MFE/MAE 원전 = §1.7 출처(Sweeney). efficiency 공식 = Tushar Chande, *Beyond Technical Analysis* — **book source, 이번 세션 1차 웹검증 못 함(web-unverified)**, 실무 공식은 위와 같이 널리 통용.

---

## 2. Attribution 방법론 — journal → "어느 셋업·국면이 돈 버나" → 환류

**원칙 G 정렬 파이프라인:** `entry-time snapshot → closed outcome → cohort 통계 → forward 검증 → 랭킹 가중`. 고정 weight 즉시 변경 금지, `policy_version`을 새로 내고 전후 cohort 분리.

1. **Cohort 구성.** `setup_tags` × `archetype` × `market_regime` × `scan_profile` × `candidate_rank_bucket`로 그룹화. 각 cohort에서:
   - 표본수 `n`, `expectancy_R`, **median R**, p10/p90, win rate, avg win/loss R, profit factor, max loss, **CVaR**, `mean(mfe_r)`, `mean(mae_r)`, `capture_ratio`, `entry/exit/total_efficiency`.
   - pyfolio도 round-trip을 symbol/sector별 profitability로 나눠 기여도를 본다([pyfolio](https://quantopian.github.io/pyfolio/notebooks/round_trip_tear_sheet_example/)).

2. **누수 위치 진단(path 축).** 
   - `entry_efficiency` 높음 + `exit_efficiency` 낮음 → **청산 룰 문제**(진입은 좋은데 너무 일찍/늦게 나감). 반대면 진입/타이밍 문제.
   - `MFE_r` 큰데 `capture_ratio` 낮음 → entry edge가 아니라 **트레일/타깃 누수**.
   - **MAE 기반 스톱 최적화(Sweeney 1996, §1.7 출처):** *승자들의* MAE 분포를 과도하게 자르지 않으면서 *패자들의* 손실 꼬리를 줄이는 스톱 후보를 찾고 **반드시 walk-forward 검증**. "winning trades cluster below a specific adverse excursion threshold, while losers extend beyond it"([WebSearch: MAE 분포 경계](https://journalplus.co/metrics/maximum-adverse-excursion/)). 실전 트레이더도 MAE를 "각 거래가 얼마나 heat을 받았나"로 보고 최적화 1순위로 꼽음(@kieran__duff: "MAE and MFE are two of my favourite metrics for optimisation … shows how much heat each trade took"; @CryptoCred #TATip: "MAE … what's the maximum amount the trade went against you while it was open"; @holantei: "the single most important number … isn't win rate … it's Maximum Adverse [Excursion]" — X 실전 트레이더 어테스테이션).

3. **win-rate × payoff 분해.** `expectancy_R = win_rate·avg_win_R − loss_rate·|avg_loss_R|` — 낮은 expectancy가 승률 문제인지 payoff 문제인지 분해. **SQN으로 "노이즈 대비 신호"**까지 본다(저변동 = 일관성).

4. **다중비교 통제(가장 치명적인 함정).** tag 30 × regime 5 × horizon 4 = 600 슬라이스면 우연히 유의해 보이는 cohort가 다수. **Benjamini-Hochberg FDR**로 "발견 중 거짓발견 비율"을 통제([FDR](https://en.wikipedia.org/wiki/False_discovery_rate)). V3엔 `common/quant/multiple_testing.py` + `tag_edge_report`/`breadth_cohort`의 BHY q-value가 이미 존재 → **journal cohort를 같은 FDR 기계에 태우면 됨**(재사용).

5. **환류 게이트(원칙 G).** journal-derived feature는 hard filter 금지 → soft ranking 후보로만 04에 올리고, forward verdict 누적 후 `improvement_loop`의 **DSR>0.95·purged-PBO≤0.20·≥2 disjoint cohort** probation을 통과한 것만 채택. V3 `improvement_loop.py`에 이 게이트가 이미 구현.

---

## 3. 강의·실전 인덱스(부가 신호)

> yt-dlp는 자막 다운로드가 차단(image-only/format gate)됐으나 강의 인덱스로 표준 어휘가 일관됨을 확인: "Trading Journal Tutorial — Track Performance, **Expectancy, Win Rate & Profit Factor**"(WzHO3c0lu4o), "Win Rate + **R Multiple** Explained"(c2qPeUHeEtQ), "**Trading Expectancy and R-Multiple**"(7Zettjhmod4), "**How To Calculate Expectancy**"(0ZKy3_cF3Mw), "How To Measure Your Risk & Know Your **R Multiple**"(Y20vc5zZ2lY). → 실무 표준 어휘 = expectancy · win rate · profit factor · R-multiple로 수렴(자막 본문 미확보 = 정량공식은 §1·§2의 1차 출처에 의존).

> X 실전 트레이더(twitter CLI, 본문 ~180자 절단되나 요지 확인): MFE/MAE를 최적화 1순위 metric으로 보는 어테스테이션 다수(@kieran__duff, @CryptoCred, @apterostrading, @holantei). @Gaurav_Cx10(Trading Journal 101 thread)는 "MAE는 stock volatility metric이 아니라 trade metric"이라며 종목 필터가 아닌 **트레이드 진단**용임을 강조 — V3가 MAE를 trade-row path 통계로 두는 설계와 정합.

---

## 4. KR 특화 — 비용·세금·거래 메커니즘

### 4.1 증권거래세(2026) — 1차 출처 확인
2026-01-01 양도분부터 탄력세율 일부 환원:
- **KOSPI: 증권거래세 0.05% + 농어촌특별세 0.15% = 합 0.20%**
- **KOSDAQ·K-OTC: 0.20%**(농특세 없음, 0.15%→0.20%)
- 코넥스 0.1%. **매도 측에만** 부과.

출처: [기획재정부 정책 총정리(2026)](https://govinfoportal2026.com/korea-stock-policy-2026/), [머니투데이 2025-12-01](https://www.mt.co.kr/economy/2025/12/01/2025120108471236062), [KNN 뉴스](https://news.knn.co.kr/news/article_sns/282), [키움투자자산운용 2026 정책](https://www.kiwoomam.com/lounge/KI0502010102M?kijaNo=554). → **V3 `cost_model.py`의 `tax_rate_pct = 0.20` 주석("KOSPI 0.05%+농특세 0.15%, KOSDAQ 0.20%, 2026-01-01 시행")이 정확함을 1차 출처로 재확인**(Codex가 "web-unverified"로 표시했던 항목 해소). 단 원칙 D상 하드코딩 아님 — 설정값 + 출처필드로 유지.

### 4.2 양도소득세
상장 KOSPI/KOSDAQ 주식의 **소액주주(비대주주) 양도차익은 일반적으로 비과세**(금융투자소득세 폐지로 환원). 대주주 예외 별도. 출처: [PwC Korea individual tax summary] — Codex 경유 인용(원문 직접확인은 별도 필요). → trade row엔 **대주주 여부 플래그/양도세 필드는 기본 OFF**, KR 소액주주 전제. 미국 journal의 short/long-term cap-gains 칸은 KR엔 불필요.

### 4.3 거래 메커니즘
- **호가단위(tick size):** 가격대별 차등. KOSPI 예: 10,000~50,000원→50원, 100,000~500,000원→500원, ≥500,000원→1,000원; KOSDAQ은 ≥100,000원도 100원. → `rounded_order_price` / `*_tick_size` 필드 필수. V3엔 `round_to_kr_tick` SSOT가 이미 존재(limit_up.py 등에서 사용).
- **가격제한폭 ±30%**(기준가 대비), **상한가/하한가**. 하한가에서 매수호가 증발 → **청산 차단(`exit_blocked_by_price_limit`)**. 미국엔 없는 행 상태.
- **VI(변동성완화장치):** 연속매매 중 단일가매매 2분 전환. VI 유발 호가는 즉시 체결 안 됨 → `vi_triggered` + 체결 지연 캡처.
- **T+2 결제:** `settlement_date`, `t_plus_2_cash_available_date`(스윙 보유가 단타 매수력 차감 — V3 "단일 유동 자본풀" 설계와 연결).

출처(메커니즘): Codex가 QuantConnect KRX 가이드 경유 인용([QuantConnect order events](https://www.quantconnect.com/docs/v2/writing-algorithms/trading-and-orders/order-events)) — tick/±30%/T+2/VI 구체수치는 KRX 공식문서 직접 재확인 권장(현 단계 schema 설계엔 충분, 라이브 배선 시 1차 재검).

### 4.4 KR round-trip net 공식
```text
buy_notional  = buy_vwap  * qty
sell_notional = sell_vwap * qty
buy_comm      = buy_notional  * commission_buy_rate    # 양측
sell_comm     = sell_notional * commission_sell_rate   # 양측
sell_tax      = sell_notional * securities_transaction_tax_rate  # 매도만, 0.20%
net_pnl       = sell_notional - buy_notional - buy_comm - sell_comm - sell_tax - other_fees
realized_return_net_pct = net_pnl / (buy_notional + buy_comm)
realized_r_net          = net_pnl / initial_risk_cash
```
→ V3 `KrCostModel.round_trip_pct()`(commission 양측 + tax 매도 + slippage 시장측)가 이 비용의 % 근사를 **이미 단일소스로 제공**. journal은 행 단위로 현금 분해(buy_comm/sell_comm/sell_tax)를 명시 저장.

---

## 5. 저장 형태 + V3 실코드 매핑

### 5.1 이벤트 원장 vs 폐쇄 행 (둘 다)
- **`trade_events.jsonl`**(append-only SSOT): `ORDER_SUBMITTED / ORDER_ACKED / FILL / PARTIAL_FILL / STOP_MOVED / EXIT_SIGNAL / TRADE_CLOSED / CORRECTION`. V3엔 `append_jsonl`(common/utils/atomic_json.py:115, "한 writer 프로세스 전제" 명시)가 이미 있음 → **단일 writer = order_loop 프로세스**(프로세스 경계상 정확).
- **`closed_trades`**(파생 행): 1 logical trade = 1 row, 분석·랭킹 환류 소비. nested `fills[]`로 부분체결 보존.
- **부분체결/분할:** `trade_id` 하나 아래 `fills[]` 다수. V3 order_loop은 이미 `_grow_position`(추가체결 VWAP 재산출)·`_apply_exit_fills`(부분/완전 청산)·TP1/TP2 partial을 다룸 → 이벤트 소스가 라이브에 실재.
- **멱등성:** `event_id = hash(source, broker_order_id, fill_id, qty, price, ts)`. 같은 이벤트 재수신=no-op. 정정=overwrite 아니라 correction event(`correction_of`).

### 5.2 V3가 이미 보존하는 trade-row 입력(라이브 경로 실재)
`grep`으로 확인한 Position 모델 실 필드(`v3_trader/position/models.py`):
- `entry_price`, `initial_stop`, **`per_share_risk`(= entry − initial_stop = 1R, __post_init__이 등식 강제)**, `current_stop`(raise-only 불변식), `qty_open`/`qty_initial`.
- `PositionState`: INITIAL_RISK → TP1_LOCKED → RUNNER → EXITED.
- `PositionAction`: PARTIAL_EXIT(TP1/TP2) / FULL_EXIT / TIGHTEN_SL / TRAIL / HOLD.
- **실 exit-reason 어휘**(`position_manager.py`): `stop_hit`(FULL_EXIT), TP1/TP2 partial, breakeven tighten, trail raise, `already_exited`, `data_unreliable_hold`. → journal `exit_reason` enum은 이 실어휘를 **verbatim 매핑**(추정 어휘 금지·원칙 A).
- `order_loop`: `realized_pnl_krw`(매 청산 실현 손익 누적), `daily_realized_pnl_krw`, `_compute_mtm`(realized+unrealized).

→ **즉 entry/stop/1R/qty/state/action/realized_pnl은 라이브 경로에 이미 흐른다. 버려지는 것 = exit_reason 라벨·MFE/MAE 경로·비용분해·진입 feature snapshot을 한 행으로 봉인하는 sink.**

### 5.3 cohort 축도 이미 존재
`provenance.market_regime`(RG-M1 breadth_cohort가 직접 read), `scan_profile`, candidate rank/score, RejectRecord `turnover_krw`/verdict `cost_pct`(net-of-cost 단일소스) — journal context 필드의 생산자가 scanner-side에 실재.

---

## 6. V3 재사용 / 갭 표

| 영역 | V3 기존 자산(재사용) | 갭(신규 필요) |
|---|---|---|
| MFE/MAE 경로 | `common/quant/trade_attribution.py::compute_mfe_mae`(mfe/mae pct·R·bar, Sweeney 패리티) + `Excursions`/`TradeAttribution` | 라이브 보유 중 high/low 경로를 누적해 청산 시 `compute_mfe_mae`에 먹이는 호출부(현재 backtest 전용) |
| 비용·세금 | `common/quant/cost_model.py::KrCostModel.round_trip_pct`(tax 0.20% 확인) + `slippage.py`(size-aware) | 행 단위 **현금 분해**(buy_comm/sell_comm/sell_tax/slippage_cost) 기록 — % 모델은 있으나 per-trade 현금 봉인 sink 없음 |
| 청산 라벨 | `position_manager.py` reason 문자열(stop_hit/TP1/TP2/trail/…) | `exit_reason` enum 표준화 + 행에 stamp(현재 reason은 OrderTickReport 관측에만, 영속 안 됨) |
| 사이즈/리스크/1R | Position `per_share_risk`·`initial_stop`·`qty_*` | realized_r_net 산출·봉인(분모 있음, 행 없음) |
| outcome | order_loop `realized_pnl_krw`/`_compute_mtm` | gross/net 분리·R정규화·win_loss를 closed_trade 행으로 |
| context cohort | provenance.market_regime / scan_profile / scout_score / RejectRecord turnover | **진입 시점** feature_snapshot을 trade에 동결(look-ahead 차단) |
| 집계·환류 | `multiple_testing.py`(BHY)·`tag_edge_report`·`breadth_cohort`·`improvement_loop`(DSR/PBO/≥2 cohort)·`stratified_test` | journal cohort를 이 기계에 태우는 어댑터(trade-row → cohort 통계) |
| sink | `atomic_json.append_jsonl`(단일 writer)·`write_json`(atomic) | `trade_events.jsonl` 이벤트 스키마 + `closed_trades` 파생 빌더(현 shared/events 빈 디렉토리) |
| efficiency/edge ratio | (없음) | `entry/exit/total_efficiency`·`etd`·`capture_ratio`·`edge_ratio` 신규 pure 함수(MFE/MAE에서 파생 — common/quant) |
| SQN/expectancy | risk_metrics에 일부 모멘트 함수 | cohort `expectancy_R`/`SQN`/`profit_factor`/`payoff` 집계기(파생, journal cohort 레이어) |

**갭 우선순위(원칙 G·trade-inert부터):** ① closed_trade dataclass + 이벤트 스키마(pure, common/) ② efficiency/etd/edge_ratio pure 함수(MFE/MAE 위) ③ closed_trades 파생 빌더(이벤트 → 행) ④ cohort 집계기(행 → expectancy/SQN, FDR 기계 재사용) — **여기까지 전부 trade-inert·라이브 미배선**. ⑤(별 슬라이스, attended) order_loop 청산 경로에 sink 호출 배선 = 라이브 데이터 생산 시작. ⑥ 데이터 누적 후 forward 검증 → 04 랭킹 환류.

---

## 7. Pitfalls (설계 함정)

1. **Look-ahead 봉인 금지:** `mfe/mae`/`exit_reason`/`triple_barrier_label`/realized는 exit 후에만 안다 → **entry_snapshot에 섞으면 안 됨**. `entry_snapshot`(진입 시점 동결)과 `closed_outcome`(청산 후)을 구조적으로 분리. V3 `TradeAttribution`이 이미 features(진입)·excursions/realized(청산)를 분리 — 패턴 계승.
2. **realized vs unrealized 혼동:** 미청산 포지션을 마지막 시각에 강제 청산해 R을 매기면 round-trip 통계가 오염(pyfolio 경고성 동작). **open trade는 cohort에서 제외 또는 명시 OPEN 상태**.
3. **부분체결 중복집계:** 한 logical trade를 여러 fill로 쪼개 각각 trade로 세면 win-rate·expectancy 왜곡. `trade_id` 단위 집계.
4. **반올림/화폐:** KRW 원 단위·tick 반올림·수수료/세금 반올림을 broker statement와 정합. % 모델(KrCostModel)은 1차근사(가법) — 정확 net 필요 시 별도 곱셈 메서드(cost_model docstring이 명시).
5. **시간대:** UTC 저장 + KST 파생. `holding_market_minutes`는 장중 시간만(휴장/점심 제외) — calendar 시간으로 보유기간 재면 오해.
6. **same-bar entry/exit:** 같은 봉 진입·청산은 순서정보 없으면 해석 갈림(AmiBroker도 옵션화). 이벤트 ts 순서 보존으로 해소.
7. **정책 버전 혼입:** weight 바꾼 뒤 이전/이후 trade를 한 cohort로 섞으면 거짓 edge. `policy_version`으로 분리.
8. **survivorship/corporate action:** 상장폐지·액면분할·배당락 — analytics는 adjusted, 실제 체결가는 raw로 분리 보존.

---

## 부록 A. 출처 종합

**1차 웹검증 완료:**
- 증권거래세 2026: [정책 총정리](https://govinfoportal2026.com/korea-stock-policy-2026/) · [머니투데이](https://www.mt.co.kr/economy/2025/12/01/2025120108471236062) · [KNN](https://news.knn.co.kr/news/article_sns/282) · [키움자산운용](https://www.kiwoomam.com/lounge/KI0502010102M?kijaNo=554)
- MAE/MFE 원전: John Sweeney, *Campaign Trading*(Wiley, 1996) + *Maximum Adverse Excursion*(Wiley, 1997). "largest unrealized loss … winners cluster below a threshold, losers extend beyond"([Goodreads](https://www.goodreads.com/book/show/1412571.Maximum_Adverse_Excursion), [journalplus MAE](https://journalplus.co/metrics/maximum-adverse-excursion/))
- SQN: `SQN = √N · mean(R)/stdev(R)`, N>30, [Van Tharp Institute Tharp Think](https://vantharpinstitute.com/tharp-think-trading-concepts/)
- Backtrader trade 정의·필드: [backtrader.com/docu/trade](https://www.backtrader.com/docu/trade/)
- round-trip 복원: [pyfolio round_trip tear sheet](https://quantopian.github.io/pyfolio/notebooks/round_trip_tear_sheet_example/)
- expectancy/profit factor/payoff/bars-vs-days: [AmiBroker Report](https://www.amibroker.com/guide/h_report.html) · [Portfolio](https://www.amibroker.com/guide/h_portfolio.html)
- FDR: [Benjamini-Hochberg](https://en.wikipedia.org/wiki/False_discovery_rate)

**Book source(이번 세션 1차 웹검증 못 함 — web-unverified):**
- efficiency(entry/exit/total) 공식: Tushar Chande, *Beyond Technical Analysis* (실무 공식은 §1.7로 통용)
- KR 메커니즘 구체수치(tick/±30%/T+2/VI): Codex가 QuantConnect KRX 가이드 경유 인용 → KRX 공식문서 직접 재확인은 라이브 배선 시 필요(현 schema 설계엔 충분)
- 양도세 비과세(소액주주): PwC Korea individual tax summary, Codex 경유 인용

**실전 어테스테이션(X/twitter CLI, 본문 절단됨):** @kieran__duff·@CryptoCred·@apterostrading·@holantei(MFE/MAE 최적화), @Gaurav_Cx10(Trading Journal 101: MAE=trade metric). 강의 인덱스(yt-dlp, 자막 미확보): expectancy/R-multiple/profit factor/win rate 어휘 수렴.

**V3 실코드(grep 확인):** `common/quant/{trade_attribution,cost_model,triple_barrier,risk_metrics,multiple_testing,slippage}.py`, `v3_trader/position/{models,position_manager}.py`, `v3_trader/runtime/order_loop.py`, `v3_discord/scanner/reject_tracker/{verdict,models,baseline,improvement_loop,tag_edge_report,breadth_cohort}.py`, `common/utils/atomic_json.py`, `common/contracts/candidate_schema.py`.
