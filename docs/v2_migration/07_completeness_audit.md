# V2→V3 완전성 감사 (V2-deletability) — 2026-06-08

> 생성: 5-auditor 병렬 Workflow(engine/pipeline/data/bot/utils 전수) → synthesis 재검증(전 MISSED
> 항목 V3 재grep + Codex 독립 반증). T1-T7 tranche 계획이 **놓친** 알고리즘을 확정한 권위 인벤토리.

## ⚠️ 감사 범위 보정 (2026-06-08 후속): 미감사 V2 디렉토리 전수 sweep
초기 5-auditor는 engine/pipeline/data/bot/utils만 감사 → **web/·tradingview/·scheduled_tasks/·
scripts/·contracts/ 누락**. 후속 sweep 결과:
- **web/**(섀도우 대시보드): 유일한 미이식 *알고리즘* → **동시 트랙이 이식**(`951c7e7` shadow_reader,
  net-of-cost P&L·look-ahead 게이트·honest-offline). 감사 누락분 커버됨.
- **scheduled_tasks/**(nightly_backtest·walk_forward_audit·alpha_monitor·bracket_watcher·fill_poller):
  task-runner 인프라 = V3 improvement_loop/backtest/replay/verdict/ic_tracker + 주문경로(Phase5)가 대체.
  launchd 스케줄링은 **owner-approval 게이트**(guard_protected_paths가 scripts/launchd/ 차단).
- **scripts/**(walk_forward_oos·grid_sweep·alpha_validation): 도구 = V3 improvement_loop/cross_validation/
  backtest_overfitting_runner가 대체. **contracts/**=스키마(common/contracts). **tradingview/**=통합.
→ **전수 결론: 미감사 디렉토리에 미이식 CORE 알고리즘 없음**(인프라/도구뿐, 알고리즘은 audited dir에
이식 완료; web/ 섀도우는 동시 트랙). 핵심 알고리즘 이식은 **V2 전 디렉토리 기준 완료**.

## 평결: **V2는 아직 안전하게 삭제 불가**
V2 거래표면의 대부분은 이식됐고 US/과적합 모듈은 정당 기각됐으나, **V2 소스에만 있는 가치-보유
미이식 알고리즘이 남아있다**. (감사 오탐 정정: OFI/OBI·CSCV-PBO는 이번 턴에 이식 완료 → MISSED 아님.)

## 자율 이식 가능 (순수·order-path 무관·probe 불요) — **우선 이식 대상**
### 측정/클로즈드루프 (DSR/PBO와 동류 = common/quant)
- **walk_forward.py + cpcv.py** — rolling chronological IS→OOS + **purged/embargoed CPCV**(serial-
  correlation-safe). CSCV-PBO(overfitting.py)는 있으나 walk-forward·purged-CPCV는 없음.
- **ic_tracker.py** — rank-IC/ICIR(tag_verdict는 per-tag lift만, 표준 IC 없음).
- **trade_attribution.py** — per-trade MFE/MAE + feature-snapshot(event_logs는 이벤트만).
- **slippage_model.py** — depth/size-aware 슬리피지(cost_model은 flat 5bps).
### 스캐너 신호 (순수 일/분봉 디텍터 = v3_discord/scanner)
- **connors_rsi.py** — Connors RSI(2) 합성(RSI2+streakRSI+percentrank). V3 oversold는 RSI2만.
- **anchored_vwap.py** — Event-Anchored VWAP(52w-high/20d-low 피벗). V3는 session-open VWAP만.
- **mtf_confluence.py + 주봉 producer** — V3 is_mtf_aligned은 주봉 producer 부재로 hardwired False(死).

## 게이트됨 (자율 불가)
- **order-path / 셰이크아웃-gated** (진입/청산/리스크 변경=월요일 attended 후):
  chandelier_exit.py(live-ATR trail vs V3 frozen-R)·drawdown_state.py(equity DD throttle)·
  reentry_guard.py·portfolio_correlation.py·cvar.py/var_cvar.py(tail sizing)·**VKOSPI fear gate+
  regime sizing**(3번째 알려진 게이트, 라이브 소스 전멸).
- **데이터-probe-gated** (KIS/KRX TR 미배선, 데이터 가용성 불확실=VKOSPI 선례처럼 paper read-only
  키서 막힐 수 있음 → probe 선행 필수). **probe 타깃 TR 매핑(V2 소스서 추출)**:
  - kr_program_net_acceleration → `FHKST644400C0`(프로그램매매 동향)
  - kr_broker_foreign_top → `FHKST01010600`(거래원 정보)
  - kr_credit_balance_drop → `FHPST04760000`/`FHPST04830000`/`FHPST04830200` + KRX `MDCSTAT11801`(신용잔고)
  - kr_vi_status_pre_surge → `FHPST01390000`(VI 발동)
  - kr_bulk_trade_surge → `FHPST190900C0`(대량체결)
  - kr_afterhours_gap_up → `FHKST3010300`/`FHPST02300000`/`FHPST02320000`(시간외)
  - 분봉 dual-buy(intraday 수급, AB-0002 잔여).
  → 다음 세션: 각 TR을 read-only 키로 probe(rt_cd+필드 실측, 원칙 A)→가용분만 순수 신호+enrichment 이식.

  **probe 실측 결과(2026-06-08, `ee8d3f5`·`934331a`)**:
  - ✅ **이식 완료**: credit_balance(FHPST04760000, 신용잔고율 whol_loan_gvrt 실데이터)·
    broker_flow(FHKST01010600, 외국계 glob_ntby_qty 실데이터). measure-then-weight soft 태그.
  - ⏳ **장중 데이터 대기**: frgnmem_trend(FHKST644400C0)·vi_status(FHPST01390000) — TR rt_cd=0이나
    애프터아워 output empty(orderbook처럼 장중 populate). 다음 장중 세션에 필드 probe→이식.
  - ⛔ **non-viable**: 대량체결(FHPST190900C0)=V2 자체가 미구현 stub(주석만, 신호로직 없음)→이식대상
    아님. 시간외(FHKST3010300/FHPST023*)=V2 자체가 500/404 기록=dead.
- **backtest-feed-gated** (AB-0001 historical replay 선행): minute_backtest_harness·integrated_backtest·
  hypothesis_engine·paper_probation·daily_retrospect·swing_diagnostics·trial_registry (= V2 자가발전
  엔진, V3 aibrain T2가 의도된 대체이나 replay 루프 미구축).

## 정당 기각 (이식 금지)
OBV divergence·NR7(V2 저자 백테스트 FAIL R39)·hmm/gmm regime·fama_macbeth·garch_volatility·
bayesian_kelly·portfolio_risk(Ledoit-Wolf/HRP, 단타 MAX_POS=2엔 과설계)·US providers·config/contracts
(V3 재설계).

## 이미 이식됨 (감사 확인)
RS Rating·체결강도·gap-up·market_regime(kospi_trend_ok)·sector RS·Piotroski·SUE·DART 공시·OFI/OBI·
CSCV-PBO·triple_barrier·cost_model·multiple_testing.

## 이식 순서 (자율 우선 → 게이트)
1. **측정 primitive 4종**(walk_forward/cpcv·ic_tracker·trade_attribution·slippage_model) — 최고 레버리지,
   순수, DSR/PBO 동류.
2. **스캐너 신호 3종**(connors_rsi·anchored_vwap·mtf 주봉).
3. (게이트) order-path 리스크(셰이크아웃 후)·데이터 probe·backtest feed.
