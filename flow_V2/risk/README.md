# risk 계층 — 안전 코어·사이징·배분 사전 (작동원리 한눈에 보기)

> **이 파일 = "리스크 안전 코어의 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> risk 는 **① hard-block 게이트(진입 자격 검증) ② 사이징(1R 예산 고정 stop+qty) ③ 배분(총-R 예산×drawdown
> throttle resize) ④ 상태 게이트(kill_switch·trading_arm) ⑤ 결정핵 순수 판정식(shadow·live 공통)** 을 담당한다 —
> 이 계층은 **안전 red line**(원칙 D·security.md)이라 서술은 전부 실코드 대조 후에만 확정했다(추정 0).
> 코드에 흩어진 docstring·검수 이력을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 게이트/파라미터/판정식을 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../06_S4_execution/research.md(E2 발주 게이트·risk 초크포인트) ·
> ../06_S4_execution/result.md · ../10_alpha_loop/plan.md(C3 Allocator 배선).

**규모(실측 2026-07-12): `trade/risk/` Python 파일 총 10개 · 2,022줄**(핵심 게이트·사이징 4 · 결정핵 순수 판정식 2 ·
배분층 1 · 데이터 모델·측정 2 · 패키지 마커 1[`__init__.py` = 빈 파일 0바이트]). 판정식·계산식은 전부 **순수함수**
(부수효과 0)이며 live(order_loop)·shadow(shadow_lifecycle) 가 동일 소스를 소비한다(이원화 차단·byte-identity).

## 0. 리스크 게이트 흐름 (진입 결정 → 발주까지)

```
┌──────────────────────────── trade/entry (진입 결정) ───────────────────────────┐
│  EntryDecision ── watcher 트리거 통과분(진입가·초기 stop 후보·style·strategy_id)      │
└───────────────────────────────────────┬────────────────────────────────────────┘
                                        │ proposed entry
                                        ▼
        RiskSizer.size_long(§1)  ── 초기 stop 배치(structure / support-zone / tier-ATR)
                                     + qty = floor(1R 예산 · grade_mult / per_share_risk)
                                        │ (stop_loss, qty, per_share_risk)
                                        ▼
        Allocator resize(§3)     ── allocator_cap_for_entry: 총-R 예산(heat 6% 단일소스) × drawdown
             [배분층·축소만]           throttle(Bridgewater) → cap_risk 로 qty **축소만**(증액 안 함)
                                        │ (qty' ≤ qty)
                                        ▼
        RiskEngine.evaluate(§1)  ── hard block 17종 순차(첫 매치 즉시 차단):
             [차단 backstop 층]         kill_switch → data_quality → equity_stale → stop_loss →
                                        stop_width → min_rr → duplicate → gross_exposure →
                                        **portfolio_heat(총-R 6% backstop)** → daily_loss →
                                        drawdown → spread → liquidity → disclosure → rr → liq_buffer
                                        │ + soft penalty(risk_score, 차단 아님)
                                        │ allowed?
                                        ▼
        발주 게이트 (trade/execute) ── prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE 3중(기본 잠김)
                                     + kill_switch(read_active 매 틱) + TradingArm(REQUIRE_TRADING_ARM 시)
                                        │
                                        ▼   발주 유일 지점 1곳(shadow=합성체결 | live=KIS 실제출)
```

- **층 분리(C3 핵심·flow/07 경계)**: **budget = Allocator(배분·resize·축소만)** 와 **heat = RiskEngine
  `_chk_portfolio_heat`(차단·hard backstop)** 은 **같은 6% 를 단일 소스로** 공유하되 역할이 다르다 — Allocator 가
  예산 초과분을 미리 깎고(진입 축소), heat 게이트가 그래도 넘는 제안을 최종 차단한다. 6% 이중화 없음
  ([portfolio_allocator.py:24-27](../../trade/risk/portfolio_allocator.py) · [risk_engine.py:59-62](../../trade/risk/risk_engine.py)).
- **RiskEngine = 단일 초크포인트**: hard block 은 minimal·binary(첫 매치 즉시 exit)이고 soft penalty 는
  누적 score 로만 작동(단독 차단 없음) — [risk_engine.py:159-160·235-239](../../trade/risk/risk_engine.py).
- **shadow-live 파리티**: 사이징·allocator·판정식(portfolio_gates)은 두 런타임이 **동일 순수함수**를 소비한다
  (배분 cap 은 `shadow_only=False` 로 shadow 도 실집행 — [portfolio_allocator.py:205-206](../../trade/risk/portfolio_allocator.py)).

---

## 1. 핵심 게이트·사이징 (order-path red line — 4파일)

> 실거래 안전의 심장. 진입 자격 hard-block(RiskEngine)·1R 예산 사이징(RiskSizer)·상태 게이트(kill_switch·
> trading_arm). 전부 fail-safe/fail-closed 방향으로 설계(손상 시 진입 동결·청산은 불변).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **risk_engine** | 진입 제안을 **hard block 17종**(kill/data/equity-stale/stop/stop-width/min-rr/duplicate/gross/heat/daily-loss/drawdown/spread/liquidity/disclosure/rr/liq-buffer)에 순차 검증 — 첫 매치 즉시 차단. soft penalty 는 risk_score 로만 누적(단독 차단 없음). RiskParams `__post_init__` 이 오설정 cap(비유한/≤0)을 boot 에서 fail-loud 거부(침묵 무력화 차단) | RG-M2 gross cap·R2-b heat 6%·P0-4 stop-width·T-3 sleeve R:R·소프트게이트 철학([[feedback-soft-gate-philosophy]]) | [risk_engine.py:159](../../trade/risk/risk_engine.py) |
| **risk_sizer** | **1R 예산 고정 사이징**: 초기 stop = structure(구조하단−buffer·ATR floor) / support-zone(zone하단−buffer·lowering-only) / tier-ATR(시총 tier별 배수) 택일 → per_share_risk = 실제 stop 거리 → qty = floor(equity·risk% · grade_mult / per_share_risk). **넓은 stop → 작은 qty**(예산 불변). max_position_pct(20%) notional cap. risk_multiplier 는 예산에만 곱하고 stop 기하는 불변(불변식) | V2 buy_handler tier ATR(sup_mult_1)·Qullamaggie 0.25~1% envelope·Bulkowski 0.3~0.5 buffer·[[feedback-sl-philosophy]] | [risk_sizer.py:200](../../trade/shared/quant/risk_sizer.py) |
| **kill_switch** | 활성 시 **전 신규 진입 차단**하는 영속 이진 게이트. read fail-**SAFE**: 파일 부재=inactive(정상 미발화), 판독불가/non-dict/non-bool "active"=**ACTIVE**(손상 스위치는 진입 동결·fail-open 금지). MISSING≠UNREADABLE 구분. `read_active` 를 매 틱 재읽어 외부 flip 관측. 해제=수동만(오작동 방지). **청산·보호 SELL 은 절대 kill 로 게이트 안 됨** | audit 2026-06-10(비-atomic write→truncated read)·Codex 2026-06-13 non-bool 가드·memory `project-killswitch-failsafe-read-20260613` | [kill_switch.py:22](../../trade/risk/kill_switch.py) |
| **trading_arm** | **만료형 세션 확인**(B-1-4): `REQUIRE_TRADING_ARM` 시 신규 진입은 **fresh arm**(미래 `armed_until_utc`) 요구 — 운영자가 입회 세션 1회 arm, 만료되면 익일 무인 런은 발주 0(ENABLE_TRADING 롤백 누락 방어). fail-**CLOSED**(부재/만료/손상=DISARMED). `MAX_ARM_MINUTES=720`(12h) clamp — 1키 오타(4800 등)가 다일 무인거래로 못 번지게. **entry-only**(청산·kill·관리 무게이트) | deep-review MAJOR(1키 footgun clamp)·Codex round-3(fromisoformat OverflowError fail-closed) | [trading_arm.py:48](../../trade/risk/trading_arm.py) |

---

## 2. 결정핵 순수 판정식 (shadow·live 공통 — 2파일)

> flow/07 §R3 "결정핵 SSOT 슬라이스" — order_loop·shadow·RiskEngine 이 각자 손으로 들던 **판정식·계산식**을
> 한 곳으로 모은 순수함수(byte-identical 이동·로직 0 변경). 입력 조립·부수효과는 호출측 어댑터에 잔류, 이 모듈은
> **판정·계산만**(스칼라 in / bool·float out·상위 타입 import 0).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **portfolio_gates** | 게이트 **술어·계산식 11종**: daily_loss(`≤ −limit`)·cumulative_drawdown(`≥ limit`)·gross_exposure(`>`)·portfolio_heat(`≥`)·stop_width_breached(sleeve DAY/SWING cap)·rr_too_low(트레일 모드 면제)·risk_flag_blocked·stale_danger_zone·unrealized_mark_krw(None/비유한 skip)·symbol_committed_notional_krw(held+resting·MAX dedup)·symbol_notional_cap_breached(종목 합산 재적용). 비교 방향은 기존 양측과 동일 보존 | flow/07 §R3·capital_accounting 선례·양측 byte-identity 이동 | [portfolio_gates.py:35](../../trade/risk/portfolio_gates.py) |
| **capital_accounting** | 포트폴리오 **gross 노출 SSOT**(RG-M2): bot-owned held(broker holdings−external, naked/clamp 포함)+working/open BUY 커밋을 심볼별 MAX(부분체결 1회 계상)로 합산. 가격 사다리 snap→last→broker prpr(market value)→avg(cost basis) 폴백(skip/날조 없음)·`priced_fully` 로 근사 표면화. Risk·report 공유(드리프트 차단) | Codex /codex-safety CRITICAL(naked 포지션 cap 우회)·MAJOR(avg-only 저평가)·order_loop 추출 verbatim | [capital_accounting.py:33](../../trade/risk/capital_accounting.py) |

---

## 3. 배분층 — C3 Allocator (AB-0008·owner 승인 2026-07-12 — 1파일)

> `ranking → Allocator → Risk → Execution` 사이 **자본 배분 cap 생산자**(Risk 는 차단/축소 전담·배분 안 함). C3
> 배선(2026-07-12)으로 `allocate_portfolio`(배분 수식 SSOT)를 단일 진입 어댑터 `allocator_cap_for_entry` 가 소비 —
> live/shadow 4 call site(order_loop 2·shadow_lifecycle 2)에서 size_long 직후 qty 를 축소한다. **증액은 안 함**(축소만).

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **portfolio_allocator** | `allocate_portfolio`: ranked 후보에 **총-R 예산**(equity·budget_pct·**drawdown throttle**) 을 상위부터 소진(ranked-priority)·초과분 축소(budget_constrained)·증액 금지. 심볼 고유 강제(중복 fail-loud). `allocator_cap_for_entry`(C3 어댑터): 진입 1건을 단일 후보로 소비(순차 소비=배치 2-pass 등가) — **drawdown 부호/단위 단일 변환 지점**(+12.0% magnitude → −0.12 signed fraction). budget_pct = RiskEngine `portfolio_heat_limit_pct`(6%) 재사용(이중 소스 금지). `compute_liquidity_cap`(ADV 참여율 sqrt-law impact)은 **v1 미적용**(평균-ADV 정직 소스 부재·날조 금지) | flow/07 allocator_methodology·research §4(liquidity cap > alpha)·Bridgewater drawdown throttle·../10_alpha_loop/plan.md:20 C3·Codex MAJOR(중복 심볼 붕괴) | [portfolio_allocator.py:77](../../trade/risk/portfolio_allocator.py) |

---

## 4. 데이터 모델·측정 (2파일) + 패키지 마커

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **models** | RiskEngine 데이터 모델: `HardBlockCode`(17 코드)·`SoftPenaltyCode`(7)·`PortfolioState`(kill/daily-pnl/equity/gross/open-risk/equity-stale/setup-keys)·`RiskContext`(제안 price/stop/qty/spread/volume/rsi/style/target/strategy_id)·`RiskResult`(hard_block \| soft+risk_score). 신규 필드 전부 default 하위호환(미배선 호출=비활성) | 각 필드 provenance 는 본문 주석(RG-M2·R2-b·C8·P0-4·T-3·공존 B) | [models.py:13](../../trade/risk/models.py) |
| **risk_score_tracker** | allowed 진입의 risk_score append-only 로그(soft-penalty 분포 관찰·retention·조정 근거 데이터). (구) 동적 percentile 이진 반감 소비는 폐기 — 사이즈 차등은 graded conviction 담당. 재도입 시 generic DynamicThresholdTracker 재사용 | flow/13 S00 P2(get_dynamic_threshold 폐기·graded conviction 이관) | [risk_score_tracker.py:21](../../trade/risk/risk_score_tracker.py) |
| **\_\_init\_\_** | 패키지 마커(빈 파일 0바이트·동작 없음) | — | [\_\_init\_\_.py](../../trade/risk/__init__.py) |

---

## 5. 안전 불변식 (red line — 실코드 대조 후 확정·침범 금지)

> 아래는 전부 실코드에서 확인한 불변식이다(추정 0). 이 계층을 수정할 때 침범 시 실거래 안전이 깨진다
> (architecture.md 포지션 관리 원칙·security.md 실거래 안전장치와 정합).

| # | 불변식 | 실코드 근거 |
|---|---|---|
| 1 | **SL 은 올리기만**(진입 후 손실 회피용 확대 금지) — risk_sizer 는 초기 stop 배치만, ratchet-up 트레일은 stop_manager 별도. support/structure lowering 은 "진입 시점 초기 stop 선택"일 뿐 위반 아님 | [risk_sizer.py:19-21·288-291](../../trade/shared/quant/risk_sizer.py) |
| 2 | **1R 리스크 예산 고정** — per_share_risk = 실제 stop 거리로 재계산, 넓은 stop → 작은 qty. risk_multiplier(grade)는 **예산에만** 곱하고 stop 기하(stop_loss/per_share_risk)는 절대 불변 | [risk_sizer.py:305-313](../../trade/shared/quant/risk_sizer.py) |
| 3 | **anti-martingale(Allocator 축소만·증액 없음)** — AllocationCap `cap_risk/notional ≤ base`. pyramid add 는 allocator 미적용·heat backstop 전담(예산 초과 add=hard-block) | [portfolio_allocator.py:40·141-170](../../trade/risk/portfolio_allocator.py) · ../10_alpha_loop/plan.md:60 |
| 4 | **kill_switch fail-SAFE**(손상=ACTIVE·MISSING≠UNREADABLE·non-bool=ACTIVE) + **청산·보호 SELL 은 kill 로 절대 게이트 안 됨** | [kill_switch.py:9·57-97·123-130](../../trade/risk/kill_switch.py) |
| 5 | **trading_arm fail-CLOSED**(부재/만료/손상=DISARMED·entry-only·MAX 720분 clamp) | [trading_arm.py:14-17·39·95-108](../../trade/risk/trading_arm.py) |
| 6 | **RiskEngine = 단일 초크포인트**(hard block minimal·binary·첫 매치 즉시 차단) + boot fail-loud on 오설정 cap(비유한/≤0 gross·heat cap 은 침묵 무력화 차단 위해 construction 에서 raise) | [risk_engine.py:77-142·210-239](../../trade/risk/risk_engine.py) |
| 7 | **stop_loss ≥ entry = 진입 불가**(MISSING_STOP_LOSS) + non-finite/≤0 equity 는 liq-buffer 에서 fail-CLOSED 차단(standalone safety boundary) | [risk_engine.py:291-301·514-534](../../trade/risk/risk_engine.py) |
| 8 | **budget(Allocator resize) ↔ heat(RiskEngine backstop) 층 분리·6% 단일 소스**(이중화 0) | [portfolio_allocator.py:24-27·192-193](../../trade/risk/portfolio_allocator.py) · [risk_engine.py:59-62](../../trade/risk/risk_engine.py) |
| 9 | **날조 금지(honest-absent)** — equity ≤0/비유한 시 gross·heat 는 inert(계산 불가 시 통과·mark 날조 안 함), MTF/sector 신호 None 은 페널티 미발화(부재를 벌점으로 날조 금지) | [risk_engine.py:393·422·559·574](../../trade/risk/risk_engine.py) |

---

## 6. 잔여·미해결 (후속 트랙·평일 게이트 귀속 — plan.md C3 §잔여 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **ADV liquidity cap v1 미적용** — CandidateItem 에 평균 거래대금 정직 소스 부재(당일 proxy=부정직) → `compute_liquidity_cap`·`liquidity_stats` 비활성 | N일 평균 turnover producer 신설 후 활성화 | 후속 슬라이스(B2 probe 병행) |
| 2 | **C3 사다리 budget 경계 1주 margin** — 단일 진입은 margin 적용, 사다리 cap 은 build_tranche_plan per-leg floor 슬랙 의존(예산이 leg risk 합과 정확히 나눠떨어지는 degenerate 경계에서 armed leg 가 heat backstop `≥` 에 걸릴 가능성) | 라이브 점화 전 사다리 leg1 arm→heat replay probe 1건 | 점화 체크리스트 |
| 3 | **pyramid add 미배선(설계 인정)** — add 경로는 allocator 미적용·heat backstop 전담(예산 초과 add=hard-block) | add 경로 allocator 확장 여부 forward 관측 후 판정 | forward 관측 |
| 4 | **C3 throttle·resize 실효 미측정**(축소 빈도·net-R 영향) | forward shadow 측정 | 평일 재가동 후 |
| 5 | **C3 Grok 교차 미실시** — order-path 사이징 변경이므로 cross-model 필수(C1b·C2 와 일괄) | 점화 직전 예약 소환 | 점화 체크리스트 |
| 6 | **latent(§3-J)** — `capped_by="allocator_budget"` 가 max_position 라벨 덮어씀(로깅 전용·cohort 측정 시 분리 필요) | cohort 측정 소비자에서 분리 | 측정 배선 |
| 7 | **atr_mult dynamic layer 미구현** — CLOSED trade adverse-excursion percentile 기반 동적 배수는 봇 미가동으로 표본 부재(prior tier base 가 정직 현재값) | shadow 성과 축적 후 확장(Phase 4·원칙 G) | 봇 가동 게이트 |
| 8 | **RiskScoreTracker 소비자 축소** — 동적 percentile 임계 소비 폐기(로그 기록만) | 필요 시 generic DynamicThresholdTracker 재사용 | (해소·기록 전용) |

> C3 검수 이력(plan.md·result 승계): safety-auditor **FIX-FIRST→즉시 해소**(S2 = live base 를 사이징 예산에서
> 실현 risk[psr×qty]로 1줄 수정·notional-cap binding 포지션에서 live 과축소되는 shadow 파리티 위반 적발·파리티 pin
> 테스트 추가). verdict = `self-reviewed, no cross-model`(Grok = 점화 체크리스트 예약).

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| hard-block 게이트 | [risk_engine.py](../../trade/risk/risk_engine.py) | 진입 제안 17종 hard block + soft penalty(단일 초크포인트) |
| 사이징 | [risk_sizer.py](../../trade/shared/quant/risk_sizer.py) | 1R 예산 고정 stop+qty(structure/zone/tier-ATR) |
| 상태 게이트 | [kill_switch.py](../../trade/risk/kill_switch.py) · [trading_arm.py](../../trade/risk/trading_arm.py) | 영속 kill(fail-safe) · 만료형 arm(fail-closed) |
| 결정핵 순수 판정식 | [portfolio_gates.py](../../trade/risk/portfolio_gates.py) · [capital_accounting.py](../../trade/risk/capital_accounting.py) | 게이트 술어 11종 · gross 노출 SSOT(shadow·live 공통) |
| 배분(C3) | [portfolio_allocator.py](../../trade/risk/portfolio_allocator.py) | 총-R 예산×drawdown throttle resize(축소만) + liquidity cap(v1 미적용) |
| 데이터 모델·측정 | [models.py](../../trade/risk/models.py) · [risk_score_tracker.py](../../trade/risk/risk_score_tracker.py) | RiskEngine 모델(code/state/context/result) · risk_score 로그 |
| **배선 소비자(밖)** | [../../trade/infra/runtime/order_loop.py](../../trade/infra/runtime/order_loop.py) · [../../trade/infra/runtime/shadow_lifecycle.py](../../trade/infra/runtime/shadow_lifecycle.py) | allocator_cap_for_entry·RiskEngine·RiskSizer 소비(order-path·risk 계층 밖) |
| **발주 게이트(밖)** | [../../trade/execute/](../../trade/execute/) | prod∧ENABLE∧CONFIRM 3중 + kill + arm(§ execute README) |
</content>
</invoke>
