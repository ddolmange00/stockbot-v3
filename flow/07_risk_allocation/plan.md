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

## §R2 — 안전 거버너 구현 스펙 (2026-07-05 설계 확정·Fable — system_flow_map §4-A3/F1 폐쇄)

> 실측 = /loop 11회차 조사(배선점·패턴 전수 file:line). 3부품 1슬라이스·order-path 검수 최상.
> arm_breakeven 세부 = `flow/09_position_management/plan.md` §R2-c(동커밋).

### R2-a. auto kill (F1 — 실자본 게이트 1순위)
- **집행 위치 = 루프층**(order_loop.py:3604 부근·AssessPhaseResult 소비): `daily_loss_breached ∨
  (dd breach)` 시 `KillSwitch.activate(reason)` 직접 호출(인스턴스 신설 — read_active와 같은 path).
  activate = 멱등·atomic write → 다음 틱 read_active True 자연 왕복. `_tick_assess` 시그니처 무변경.
- DD breach를 루프층에 전달: AssessPhaseResult에 `dd_breached: bool` 필드 추가(현재 pct만 있음 —
  판정은 assess 내부 기존재 :2945 재사용).
- env `AUTO_KILL_ON_BREACH`(기본 **true** — prior-first·shadow는 무관·paper부터 유효). reason 문자열 =
  `"auto:daily_loss_breach(-X.X%)"` / `"auto:drawdown_breach(X.X%)"`.
- **서술 일괄 갱신(반쪽 금지)**: order_loop.py :233·:2848·:2864-2865·:2961 + risk_engine.py:318-320 +
  test_order_loop_exit.py:892-915(계약 서술+assert) — "operator decision" → "auto-trip(env)·해제는 수동".
- 불변식 보존: exit 무차단(`test_full_exit_is_not_gated_by_kill_or_session` = 회귀 센티널)·해제 manual-only·
  kill 중 resting BUY G-0 알림(auto-cancel L3 이연 불변).
- **shadow = by-design lock(결정)**: shadow `_entry_risk_gate_blocked`가 breach 시 진입 차단 동형 기존재
  = auto-kill 효과 이미 보유. kill 파일 추종은 측정 수집까지 정지 → 미참조 유지가 데이터 관점 정합
  (1줄 가역). system_flow_map §10 해당 항목 이 결정으로 닫음(문서 갱신 동커밋).

### R2-b. 포트폴리오 heat cap (16번째 하드블록 — gross cap 5점 패턴 동형)
- ①`PortfolioState.open_risk_krw: float = 0.0`(gross_exposure_krw 동형·default 0=비활성 하위호환)
  ②`RiskParams.portfolio_heat_limit_pct: float = 6.0`(allocator budget 6% 상수 정합·_validate 등재·
  env `RISK_PORTFOLIO_HEAT_LIMIT_PCT`) ③`HardBlockCode.PORTFOLIO_HEAT` ④`_chk_portfolio_heat`
  (open_risk_krw + 신규 포지션 리스크 ≥ equity×limit% → 차단) ⑤live 조립 order_loop.py:2110
  (Σ managed qty_open×per_share_risk) + shadow 미러 `_entry_risk_gate_blocked` 분기 1(gross 미러 :464-478
  순회 재사용 — pending_limits·plan legs 포함 여부는 gross와 동일 규약).
- allocate_portfolio 풀소비(cap-dict·throttle·would_allocate 기록)는 **별도 슬라이스**(AB-0008 잔여 —
  이번은 진입 게이트 캡만).

### R2-c 포인터 — arm_breakeven은 09 plan §R2-c(ManageParams arm_r=0.75/lock_r=0.0 미검증 prior).

### 검증 게이트
- 신규 테스트: breach→activate 파일 왕복(다음 틱 read True)·멱등·env off·DD 경로·heat 3종(exact/exceeded/
  not-reached)+default-0 하위호환·shadow 미러·arm 분기(0.9R 도달→스톱 breakeven·TP1 전·raise-only).
- 검수 = v3-safety-reviewer(order-path 최상) → 수정 → diff 재검. `self-reviewed, no cross-model`.
- 완료 시 system_flow_map §10 체크리스트 2항목(§4-A3·shadow kill 결정) + §11 F1 마킹 갱신.

## §R3 — 결정핵 SSOT 슬라이스 1 구현 스펙 (2026-07-06 설계 확정·system_flow_map §4-A1)

> 실측 = /loop 13회차(미러 8쌍 전수·발산 3건 실재·주석 line-drift 실증). **원칙: 판정식·계산식만
> 공통화(byte-identical), 입력 조립·부수효과(HWM persist)는 측 어댑터 잔류.** 거처 = engine/risk
> (capital_accounting 선례·새 파일 = `engine/risk/portfolio_gates.py` — risk_engine 비대 방지).

### 범위 (슬라이스 1 — 난이도 낮음~중간 묶음)
1. **공통 mark**(②): `unrealized_mark_krw(marks: Iterable[tuple[float|None, float, int]]) -> float`
   — (price, entry, qty_open). live `_compute_mtm` 내부 합산·shadow `_unrealized_mark_krw`가 이걸 호출.
2. **판정 4종 승격**(①): risk_engine `_chk_daily_loss/_chk_cumulative_drawdown/_chk_gross_exposure/
   _chk_portfolio_heat`의 **판정식**을 portfolio_gates 모듈-레벨 순수함수로(입력 = 스칼라·PortfolioState
   불요 — `daily_loss_breached(pnl_pct, limit)` 류). RiskEngine·shadow `_entry_risk_gate_blocked` 양쪽이
   호출. shadow peak HWM 갱신(:462-465 부수효과)은 판정 밖으로 분리(호출 전 갱신).
3. **술어 2종**(⑥⑦): `risk_flag_blocked(flags, flag)` 류 1함수(shadow 3×2 사이트 소거)·
   `stale_danger_zone(last, current_stop, per_share_risk, proximity_r) -> bool`(양측 호출).
4. ⑤ MAX_POSITIONS 비교는 판정 승격에 공짜 편승(비교 1줄)·③ gross **집계**는 범위 밖(판정만 공통 —
   집계 통일은 A2 이후·cross-side property pin만). **[pin ✅ 2026-07-06]** `test_gross_aggregation_
   cross_side_pin_live_equals_shadow` — 동일 경제 상태에서 live compute_gross_exposure == shadow 인라인
   집계(브래킷 관측) 3자 일치 센티널 — 한쪽 집계 규약만 바뀌면 깨진다.

### 입력-레벨 발산 3건 — R3-s2 ✅ 구현 완료 (e49d205 + v3-safety 반영 75938af + 통합검수 heat grow 82625af)
> 아래 스펙 그대로 구현·검수 PASS. L3 는 통합검수 F-1(같은 틱 합산 초과 S2)까지 폐쇄(제출마다 재계산
> — 비-tautology 실증). **검수 이월 잔여(귀속)**: ①부분체결 후 취소된 SELL 의 실현손익 미적립(pre-existing
> latent — prod order-inquiry 트랙에서 FILLED-외 terminal 의 체결분 실현 적립) ②live cost_model =
> DEFAULT_KR_COST 하드 vs shadow 주입 가능 비대칭(env 배선 시 이원화 재발 지점 — 비용 env 슬라이스에서
> 양측 동일 주입으로). 둘 다 이 plan 이 소유.
#### (구현 완료된 스펙 원문)

| # | 발산 | 판정(이론 근거) |
|---|---|---|
| L1 | daily 분모: live=account_equity(변동) vs shadow=nominal 고정 | **양측 = "그 날 첫 관측 평가자본 앵커"로 통일**. 일일 한도 표준 의미론 = start-of-day equity 대비 %(prop-firm/기관 daily drawdown 규약 — 장중 변동 분모는 자기참조적, 영구 고정 nominal 은 자기 장부와 날마다 괴리). live = 당일 첫 성공 소싱된 tot_evlu_amt 동결 · shadow = 당일 첫 게이트 평가 시점 eq_now 동결(tot_evlu_amt 가 미실현 포함 평가액이므로 eq_now 가 대칭 형상). 앵커·날짜는 durable(재시작 생존). 앵커 부재 시 기존 inert 의미 유지 |
| L2 | daily realized: live=gross vs shadow=net(D2) | **live 도 D2 비용모델로 net 적립 — 근본 해소(데이터 게이트 아님)**: KR 비용 = 결정론(commission 양측 0.015%·매도 거래세 0.20% = KrCostModel SSOT). exit-fill 실현 시점에 shadow 와 **동일 순수함수**로 net 계산(이원화 금지 — shadow 의 realized_net 식을 cost_model 로 추출해 양측 공유). slippage_bps 미차감(shadow D2 동일 — live fill 가격에 실 슬리피지 내재) |
| L3 | heat committed: live=managed만 vs shadow=+resting+plan leg | **live committed 에 open_buys(in-flight/resting BUY intent) 계획 리스크 편입**. 리스크 커밋 시점 = 제출 시점(체결 아님 — resting LIMIT 은 언제든 체결 가능). committed = Σ managed(qty_open×per_share_risk) + Σ open_buys((entry−stop)×qty). intent 가 stop/리스크를 미보유 시 제출 시점 값 각인(durable 직렬화+복원 포함). STATUS 백로그 "open_buys heat" 합류 |

공유 규약(발산 아님·현행 유지 — 정직 기록): 분자의 unrealized 는 양측 모두 **entry 기준**(day-open
기준 아님) → 오버나이트 스윙 보유분의 전일 손익이 당일 pnl% 에 섞인다. 양측 동형이라 미러 무결이며,
"당일 순변동 기준 일일한도" 로의 의미 변경은 별도 owner 결정 항목(§관찰).

### 검증 게이트
- **동결 클로저 EQUAL**: 양측 구식을 테스트에 verbatim 동결 → seeded 그리드(경계 0/inf/nan 포함)에서
  `old_shadow == old_live == new_common`(차단 판정+수치 한정 — 로그 문자열 차이는 기존 그대로 lock).
- 미러 주석 소거 카운트: 이 슬라이스가 대체한 지점의 "order_loop.py:NNN 미러" 주석 제거(드리프트
  주석 자체가 결함 — 완료 정의 "미러 주석 0건"으로의 진도 기록).
- 검수 = v3-safety(diff 한정·order-path 인접) → 수정 → 재검. byte-identical = 거동 무변경 슬라이스.
