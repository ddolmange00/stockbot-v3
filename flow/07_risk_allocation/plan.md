# flow/07 risk_allocation — plan (stage 세부·구현현황·잔여)

> 최상위 SSOT = `flow/system_flow_map.md`(§2 stage 07·§3.2 F1·§4-A3·§5 L2 안전). 이 문서 = 07 stage 세부.
> 근거·방법론 = `research.md`. 구 `plan/` 7파일 흡수(2026-07-05 재편).
> 표기: ✅ 가동 / 🔶 부분 / ◻ 목표형. 검수 = self-reviewed, no cross-model(⛔Codex 중단 2026-06-28 —
> 아래 이동 이력의 "/codex-safety clean"은 당시 검수자 기록·현 표준은 자체 스택). ★order-path 검수 최상.

## 역할·입출력 계약
- **경계 순서**: `ranking(04) → Allocator → Risk → Execution(08)`. Allocator = Risk 앞 cross-candidate 자본배분층.
- **입력**: RankedCandidate[] + RiskContext(equity·gross·drawdown·positions) + EntryProposal(entry/stop/rr).
- **출력**: RiskResult(allowed/blocked + reason) · SizingResult(qty·per_share_risk·notional) ·
  AllocationPlan(symbol→cap·SHADOW). Risk=차단(hard block)·Allocator=배분(cap-dict)·Sizer=수량.

## 현구현 매핑 (engine/risk/ — 전 모듈 이동 완료·byte-identical)
| 모듈 | 역할 |
|---|---|
| `risk_engine.py` | `RiskEngine` per-order 하드블록 15종(`_chk_*` `:191-381`): kill·data_quality·equity_stale·proposal·stop_loss·duplicate·max_positions·gross·daily_loss·drawdown·spread·liquidity·disclosure·rr_ratio·liquidation_buffer |
| `risk_sizer.py` | `RiskSizer.size_long` fixed-R(risk_per_trade_pct=1.0)·SL폭↔수량 역비례·`classify_market_cap_tier`·`SizingParams`/`SizingResult` |
| `kill_switch.py` | read fail-SAFE(missing=false·unreadable=true)·bool-strict·`read_active` |
| `trading_arm.py` | ARM 상태 fail-closed(MAX_ARM_MINUTES=720) |
| `risk_score_tracker.py` | risk score 히스토리 추적(→v3_trader.adaptive 과도기 ref) |
| `models.py` | `RiskParams`·`RiskResult`·`RiskContext` |
| `capital_accounting.py` | `GrossExposure`·`compute_gross_exposure`(gross 노출 SSOT·per-symbol MAX held vs open-BUY·Risk/Allocator/report 공유) |
| `portfolio_allocator.py` | `allocate_portfolio`·`AllocationCap`/`AllocationPlan`·`LiquidityCap`·`compute_liquidity_cap`(총-R 예산+drawdown throttle+ranked-priority passthrough·SHADOW) |

## 구현 현황 (압축)
- ✅ **engine/risk 이동**: risk 5모듈+risk_sizer+capital_accounting+portfolio_allocator → engine/risk flat
  `git mv`(byte-identical·로직 0 변경·pytest 4331 회귀 0·/codex-safety+redteam clean[당시]).
- ✅ **per-order 하드블록 15종**: hard-block 체인 순서 보존(kill→data→equity→…→spread→liquidity→rr→buffer).
- ✅ **고정-R 사이징 + anti-martingale**: 1R=equity 1%·SL폭↔수량 역비례(qty×per_share_risk 불변)·2차≤1차·총1R.
- ✅ **capital_accounting 추출**(gross SSOT `cc3e64c`): `_compute_gross_exposure`(order_loop) → 공유 순수모듈.
- ✅ **portfolio_allocator pure substrate**: 총-R 예산·drawdown throttle(Bridgewater 1/3)·ranked-priority cap-dict·
  liquidity cap·fail-loud(0예산→0cap·중복/ADV0/NaN→ValueError). **소비자 미배선(SHADOW·측정 substrate)**.

## 잔여·owner 대기
- ◻ **would_allocate SHADOW 배선**(Allocator ③·attended·봇 가동 게이트·§10 순서): entry phase에서
  `allocate_portfolio` counterfactual 기록(주문 qty 무변경). **통합 제약 6건 필수**(아래 findings). = 구
  ATTENDED_PROGRAM step4·system_flow_map §10 소속.
- ◻ **ord_psbl_cash buying-power**: `dnca_tot_amt`=gross deposit만 배선 → 주문가능현금 probe/parser 후 SHADOW→real.
- ◻ **sector/theme/correlation cluster cap**(forward cohort 후)·**fractional Kelly(≤0.25)·vol targeting**
  (closed-trade cohort 충분 후·초기 금지·advisory).

## 감사 findings (2026-07-05 — §3.2·§11.2)
- **F1 (S1·§4-A3 안전 거버너)**: 무인 방어 공백 — daily-loss(2%)·DD(8%) 돌파 = 알림+신규진입 차단뿐,
  `KillSwitch.activate` 프로덕션 호출자 0·포트폴리오 강제청산 경로 없음. 실자본 전 필수 해결.
- **S2 포트폴리오 총-R(heat) 캡 미집행**: `portfolio_allocator.allocate_portfolio` 소비자 0(AB-0008·
  system_flow_map §4-A3 귀속). 계좌단위 총-R heat cap이 L2 GLOBAL 거버너에 미배선.
- **risk_sizer 하드코딩 2건(J latent·env 규약 desync 잠재)**: `_V2_ATR_SL_MULT_BY_TIER`(`:39`·tier별 ATR 배수)·
  FX 1400 KRW/USD REFERENCE 고정(`:52`·V2 런타임 FX 대체·V3 FX 피드 부재로 동결). env 노출 없음 → 미래 결합 시 desync.
- **would_allocate 6 통합제약(order_loop entry-path 실코드 검증)**: ①candidate_risks scope-limited(dedup·
  non-expired·polled·priced·동일 watcher entry_px)+실현 risk(qty×per_share_risk) ②fail-soft(try/except→
  allocation_plan=None·honest-None·tick 사망 금지) ③SHADOW 불변(report-only·제출 qty/RiskEngine 무전달)
  ④counterfactual 라벨(start-of-tick 스냅샷·`computed_before_sequential_submissions`) ⑤open_risk 완전성
  (managed AND ledger.open_buys·동일심볼 max로 double-count 차단) ⑥equity/drawdown 재사용(재계산 금지).
- **✅ 정상**: per-order 하드블록 15종·고정-R+anti-martingale·kill fail-safe·trading_arm fail-closed.

## 불변식 (위반 시 설계 무효)
1. 경계 — Allocator는 Risk 앞 cross-candidate 배분층(ranking→Allocator→Risk→Execution). Risk=차단·Allocator=배분(별개).
2. SHADOW 불변 — would_allocate/allocate_portfolio는 주문 qty·진입 결정·RiskEngine 무변경(counterfactual 기록만).
3. 하드블록 최소화(L2·전략-불문) — 안전+진짜 쓰레기만 hard block, 전략 신호(regime/RSI/MTF/volume/sector)는 soft.
4. fixed-R — 1R=equity 1%·SL raise-only·SL폭 넓으면 수량↓·anti-martingale(2차≤1차·총1R·손실 중 물타기 금지).
5. gross SSOT 단일 계산기 — Risk·Allocator·report가 `compute_gross_exposure` 하나 공유(드리프트 차단·per-symbol MAX·fallback 우선순위 불변).
6. pure·primitive 입력 — allocate_portfolio는 order_loop 무접촉·결손/non-finite fail-loud(날조 금지).
7. env 방화벽·kill fail-safe — KIS_ENV fail-closed·거래가능 키 2개 동시 주입 금지·kill read는 missing≠unreadable.
