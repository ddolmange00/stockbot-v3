# entry 계층 — 진입 결정 파이프라인 (작동원리 한눈에 보기)

> **이 파일 = "관측 후보가 하나의 진입 결정이 되기까지 각 부품이 어떤 원리로 작동하나"의 단일 SSOT.**
> entry 는 **① 감시 자격 게이트(activation) ② 트리거 감시·intent 산출(watch) ③ 진입 결정 매핑
> (entry_decider·conviction·loose_entry) ④ 진입 권위 원장·사다리·조립(scenario_queue·tranche_plan·assembly)**
> 를 담당한다 — 스캔 펀넬(observe)이 낸 후보와 시나리오 좌표를 받아, 라이브 시세와 대조해 "지금 어떻게
> 들어가나"를 결정하되 **주문은 0건 낸다**(발주 유일 지점 = execute 층). 코드에 흩어진 docstring·설계 근거를
> 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 파일/상태/게이트를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = design_C1.md(C1a 시나리오-우선·C1b intent 게이트).
> **흐름·시나리오 완전성** = [../FLOW_MAP.md](../FLOW_MAP.md) · **작업 순서** = [../PLAN.md](../PLAN.md) Phase E
> (진입 전 YES/WATCH/DISCARD · do_not_chase E2).

**규모(실측 2026-07-12): `trade/entry/` 하위 Python 파일 총 23개 · 그룹 4개**(루트 8 · activation 6 · assembly 3 ·
watch 6). `__init__.py` 4개는 패키지 마커/재수출(루트·activation·assembly·watch) — 로직 파일 = 19개.

## 0. 전체 진입 파이프라인 (관측 후보 → 진입 결정 → 발주 seam)

```
observe candidate(§observe) + PriceSnapshot/IndicatorFeed(feed seam)
        │
        ▼
┌────────────────────────── trade/entry (진입 결정 파이프라인) ──────────────────────────┐
│                                                                                        │
│  §1 activation      CONTEXT_ONLY ─▶ ACTIVATION_PENDING ─▶ ACTIVATED  (감시 자격 게이트)   │
│    (activation_engine·conditions×8·rvol_band 트리밴드) 모든 required 조건 PASS 여야 활성   │
│        │ ACTIVATED (ARMED)                                                              │
│        ▼                                                                                │
│  §2 watch          Watcher.evaluate(candidate + snapshot) ─▶ TriggerIntent              │
│    (breakout/reclaim/pullback 아키타입 · chase-demote · lunch · C1a 시나리오-우선 해석)    │
│      IMMEDIATE / PULLBACK_LIMIT / QUEUE / WATCH                                          │
│        │  entry_confirm(발화 틱 소프트 보류) · invalidation(thesis veto)  ↘              │
│        ▼                                                                                │
│  §3 결정          C1b demote_immediate_for_conviction(watch, grade)  (B/C IMMEDIATE→QUEUE)│
│    (conviction A/B/C·risk_mult) ─▶ EntryDecider.decide (RISK_CHECK 노드)                 │
│      hard_block? ─▶ BLOCK · 미활성 ─▶ REJECT · qty<1 ─▶ REJECT                           │
│      ─▶ EntryDecision: ENTER_NOW / ENTER_LIMIT_PULLBACK / WATCH_TRIGGER / QUEUE_PULLBACK │
│        │                                                                                │
│        ▼                                                                                │
│  §4 큐·사다리·조립   ScenarioQueue(진입 권위 원장·crash-only 영속) ─▶ zone 도달(TRIGGERED)  │
│    (scenario_intake 좌표변환 · tranche_plan 1·2·3차 사다리 · limit_reaper reap)          │
│      러너가 risk.evaluate() 통과 확인 ─▶ record_fire(fire-after-save) ─▶ 발주(execute 층) │
│        │ broker fill                                                                     │
│        ▼                                                                                │
│  assembly    build_position(fill, decision) ─▶ Position (R 재계산 W1·stop 방어 W2)       │
└─────────────────────────────────────────────────────────────────────────────────────────┘
        │ managed Position ─▶ trade/manage (§manage)
```

- **상태 다이어그램**(architecture.md 정합): `CONTEXT_ONLY → ACTIVATION_PENDING → ACTIVATED → ARMED
  → WATCH_TRIGGER / QUEUE_PULLBACK → TRIGGERED → RISK_CHECK → ENTER_NOW / ENTER_LIMIT_PULLBACK → ORDER`.
- **매수 신호 아님(R4)**: 시나리오 큐 적재·활성화·트리거는 전부 *계획*이며, 이 계층의 어떤 경로도 주문을
  제출하지 않는다. 실제 발주는 zone 도달(TRIGGERED) → risk 통과 → record_fire → execute 층에서만.
- **순수·결정론 원칙**: watcher·entry_decider·conviction·loose_entry·invalidation·entry_confirm 은 전부
  시세 피드 없이 완전 단위테스트 가능한 순수 함수 — order_loop(live)과 observe(shadow dry-run)가 **같은
  함수**를 소비해 P0 동형(shadow==live)을 보장한다.
- **불변식**: SL 은 올리기만(진입 후 손실 회피 확대 금지)·1R 리스크 예산 고정·anti-martingale(계획된 사다리만).

---

## 1. activation — 감시 자격 게이트 (6파일) — [../../trade/entry/activation/](../../trade/entry/activation/)

> `ACTIVATION_PENDING → ACTIVATED` 승격층. 후보의 `activation_required` 가 지정한 조건이 **전부 PASS** 여야만
> 활성(하나라도 FAIL/NA 면 PENDING 유지·strict gating). tri-state 규율(PASS/FAIL/NA — NA="못 확인함"은 절대
> 침묵 통과 금지)로 데이터 부재가 조용한 PASS 로 새지 않게 한다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **activation_engine** | required 조건 오케스트레이션 + 상태 전이 — rvol_confirm 은 트리밴드(CONFIRMED=PASS·WEAK=FAIL·SOFT_ZONE=corroboration 통과 시만 PASS)로 RvolBandClassifier 에 배선, 나머지 8조건은 pluggable ActivationCondition 주입. 구 paper-only soft_conditions 는 regime 게이트 제거(2026-06-15)로 폐기 | Q2 결정(상태기계+조건 인터페이스)·regime soft-gate 전환 | [activation_engine.py:39](../../trade/entry/activation/activation_engine.py) |
| **conditions** | RVOL 외 8조건(vwap_control·orb_hold·level_respect·catalyst_confirm·pre_range_hold·spread_ok·sector_alignment 등) — ActivationContext.signals 에서 필요 지표 읽어 tri-state 반환. 비유한 지표 = NA(RiskSizer 미러) | 임계 = Quant-Researcher-reviewed V2 값(PHASES.md)·V2 앵커 없는 값은 env 튜닝 prior | [conditions.py:315](../../trade/entry/activation/conditions.py) |
| **defaults** | candidate_type → SOFT_ZONE RVOL 을 확증할 단일 조건 매핑(DEFAULT_CORROBORATION_MAP) — 각 페어링은 그 셋업의 trade thesis 근거(momentum→vwap_control·ORB→orb_hold·swing→level_respect) | Quant Researcher review(2026-05-29)·V2 directional logic·regime≠게이트(2026-06-13) | [defaults.py:29](../../trade/entry/activation/defaults.py) |
| **models** | 상태·조건 인터페이스 SSOT — ActivationState(CONTEXT_ONLY/PENDING/ACTIVATED)·ConditionOutcome(PASS/FAIL/NA)·ActivationContext·ActivationCondition Protocol | architecture.md 상태 다이어그램·tri-state honest-NA 계약 | [models.py:24](../../trade/entry/activation/models.py) |
| **rvol_band** | RVOL 단일 하드컷을 3밴드(레짐 인식·p65/p45 백분위)로 교체 + candidate_type 별 baseline 정규화(EVENT/GAP 편향·SWING 저평가 방지). 계수 default 1.0(실측 분포로 캘리브레이션 전 날조 금지) | Q3 결정(밴드>포인트·기회비용)·Q1(type별 RVOL 구조적 불균형)·DynamicThresholdTracker | [rvol_band.py:83](../../trade/entry/activation/rvol_band.py) |
| activation/__init__ | 패키지 재수출(엔진·조건·모델·rvol_band 심볼 공개) | 2026 역할별 그룹화 | [activation/__init__.py:1](../../trade/entry/activation/__init__.py) |

---

## 2. watch — 트리거 감시·intent 산출 (6파일) — [../../trade/entry/watch/](../../trade/entry/watch/)

> ACTIVATED·armed 후보를 라이브 시세와 대조해 `TriggerIntent`(IMMEDIATE/PULLBACK_LIMIT/QUEUE/WATCH)를 낸다.
> 순수·결정론·feed-agnostic — 안전 폴백은 항상 WATCH(레퍼런스 레벨 부재·비유한이면 트리거를 날조하지 않음).
> 발화 틱 소프트 보류(entry_confirm)·thesis veto(invalidation)는 별도 순수 함수로 격리(가격기하 책임경계 보존).

### 2-1. watcher — 3 아키타입 + C1a/C1b (트리거 해석의 심장)
| 파일·심볼 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **watcher.Watcher.evaluate** | candidate key_levels + PriceSnapshot → WatchResult(intent+trigger_ref+archetype). **BREAKOUT**(레벨 돌파·chase band 내 진입·초과 시 pullback QUEUE) / **RECLAIM**(vwap 회복·더 좁은 chase cap 1.5%) / **PULLBACK**(지지/갭필로 resting-limit) 3형상. chase-demote(X-2 R:R·상한가·VI)·lunch-suppress(11:30~13:00 breakout 강등)·과열 캡 | V2(entry band 0.97~1.03·wait-zone trip 1.005)·Quant review(2026-05-29: MOMENTUM_CHASE 는 resistance 폴백 금지)·E3 §4-3 | [watcher.py:252](../../trade/entry/watch/watcher.py) |
| **watcher._scenario_evaluate / _SCENARIO_ARCHETYPE** (C1a) | 2차 라벨(entry_strategy)이 유효하고 시나리오 좌표가 있으면 playbook 파생 _PLAYBOOK_SPEC 대신 **라벨이 지시하는 archetype + 시나리오 진입가**로 기존 _breakout/_pullback 핸들러 구동(신규 시맨틱 발명 0). SUPPORT/TRENDLINE/REVERSAL_CONFIRM/**RETEST**_WAIT=pullback·BREAKOUT/IMMEDIATE=breakout·VWAP_RECLAIM=위임. **정합 게이트**: 라벨 아키타입 ≡ playbook 아키타입일 때만(Grok 교차 MAJOR-1) — 불일치 = 폴백 byte-보존 | design_C1.md §C1a(라벨=집행 SSOT·§3-J 이원화 해소)·RETEST=pullback 정정(safety-audit S2) | [watcher.py:329](../../trade/entry/watch/watcher.py) |
| **watcher.demote_immediate_for_conviction** (C1b) | caller-side 순수 함수 — conviction 등급이 intent 를 **강등만**(격상 금지·새 진입 경로 0): A=무변경·B/C=IMMEDIATE(시장가 추격)만 금지 → QUEUE(리테스트 대기·limit=trigger_ref) 강등, 앵커 무효 시 WATCH 폴백. C 사이징 0.5×는 별도 축 아닌 기존 risk_mult_c 담당(이원화 방지). order_loop·observe 동일 소비(단일 소스 parity) | design_C1.md §C1b(owner 승인 대안: C=사이징 0.5×+IMMEDIATE만 금지)·chase-demote X-2 형상 상속 | [watcher.py:92](../../trade/entry/watch/watcher.py) |

### 2-2. watch 보조 게이트·모델
| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **entry_confirm** | would_trigger 산출 후 제출 前 "이 틱에 발화해도 되나" 소프트 보류(하드 reject 아님·셋업 유지·다음 틱 재평가). X-1(돌파계열 RVOL≥2.0 ∧ 장중 거래대금≥유동성 하한 병행)·X-3(VI 정지 중·재개 후 60s 추가 보류). 순수 함수 + ViResumeTracker 상태 격리 | research/03 §1-1·§4-3(E3 최다 합의 prior 2.0·유동성 하한 재사용)·VI 급변 재확인 | [entry_confirm.py:147](../../trade/entry/watch/entry_confirm.py) |
| **invalidation** | 진입 대기 후보의 thesis 무효화 여부를 매 틱 tri-state 판정(순수·stateless·watcher 동형). 청산 절대 무접촉(PositionManager 단일경로·EXIT 무조건 허용 불변). *_break_close 는 장중가만 있어 intraday_approx 로 정직 표기·데이터 부재=SKIPPED(fail-open)·regime_flip_bearish=항상 SKIPPED(소프트게이트 정책) | 슬라이스2 매매논리 레이어·5-관점 설계+owner 4결정(2026-06-15)·kospi_trend_ok 전역 게이트 제거 정합 | [invalidation.py:175](../../trade/entry/watch/invalidation.py) |
| **engine_lens** | 스캐너 engine_votes 를 "이 종목은 ○○엔진 포착 → △△ 주시" 관측 렌즈로 매핑(curated positive/risk 태그만·나머지 침묵 skip). **trade-inert**(랭킹/진입/주문 무영향·read-only observe 투영만) — 어휘는 스캐너 emitter+실 candidate 파일 대조 검증 | 원칙 A(어휘 검증·날조 금지)·원칙 G(측정·표시축) | [engine_lens.py:110](../../trade/entry/watch/engine_lens.py) |
| **models** | Watcher 출력 모델 SSOT — Archetype(BREAKOUT/RECLAIM/PULLBACK) enum + WatchResult(intent·limit_price·archetype·trigger_ref·ref_source·support_floor[지지 zone L1]) | architecture.md 진입 상태 흐름·L1/L2 지지 zone 사이징 | [models.py:10](../../trade/entry/watch/models.py) |
| watch/__init__ | 패키지 재수출(Archetype·WatchResult·Watcher·WatcherParams). 진입 前 워치 상태 영속은 시나리오 큐 소유(사문 WatchQueue 는 S4-6b 폐기) | S4 §1-3(WatchQueue=사문·큐 대체) | [watch/__init__.py:1](../../trade/entry/watch/__init__.py) |

---

## 2-3. EntryGateProfile — 전략별 진입 게이트 정책 (2026-07-15)

> SSOT = [`trade/strategy/entry_gate.py`](../../trade/strategy/entry_gate.py). archetype 파생:
> **BREAKOUT=`open_upside`** (고정 nearest-TP **R:R hard 면제** · chase RR demote OFF — 돌파 후 상방은 열림) ·
> **RECLAIM/PULLBACK=`fixed_target`** (sleeve min RR hard ON). 품질 게이트 본체는
> `StrategySpec.activation_required`(rvol/hold/…) + watcher % chase · dnc · VI · 상한가 NEAR.
> 소비: RiskEngine._chk_min_rr · shadow `_min_rr_blocked` · watcher `_chase_demoted`. 미등록=보수 기본.

## 3. 진입 결정 — entry_decider · conviction · loose_entry (3파일) — [../../trade/entry/](../../trade/entry/)

> RISK_CHECK → action 노드. watcher 의 TriggerIntent + activation + risk + sizing 을 받아 EntryDecision 으로
> 매핑한다(시장 데이터 감시 없음·전부 순수 매퍼). 사이즈 차등은 graded conviction 이 사이저 risk_multiplier 로
> 담당(등급=사이즈 tier·차단 아님).

| 파일·심볼 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **entry_decider.EntryDecider.decide** | 우선순위표(원칙 H·열거 후 계산): ①hard_block→BLOCK ②미활성→REJECT ③WATCH→WATCH_TRIGGER ④QUEUE→QUEUE_PULLBACK(target 필요) ⑤qty<1→REJECT ⑥PULLBACK_LIMIT→ENTER_LIMIT_PULLBACK(limit 필요) ⑦IMMEDIATE→ENTER_NOW. 구 ENTER_NOW/ENTER_SMALL 동적 임계·rr 반감 폐기(P2·flow/13 S00)·ENTER_SMALL 은 스키마 하위호환만 | architecture.md 상태규칙 H·graded conviction 이 사이즈 담당 | [entry_decider.py:53](../../trade/entry/entry_decider.py) |
| **conviction.grade_entry** | 결정론 5축 점수 → A/B/C 등급 + 리스크 배수(A=1.5/B=1.0/C=0.5, base 0.5% 기준). 연속 confidence/ML 금지(V2 Conviction AUC 0.49 사고)·신호 부재=0점(honest-absent)·등급=사이즈 tier(C=scout floor 0.5×로 진입해 표본 계속 생산·死의 나선 차단). 순수 함수(order_loop·shadow 공유) | prior-first([[feedback-kill-measure-first-20260702]])·research 02(Qullamaggie envelope 0.25~1%·이산 등급 강건) | [conviction.py:84](../../trade/entry/conviction.py) |
| **loose_entry.decide_loose_entry** | "널널한 1차 진입" 결정(순수 함수) — grade∈{A,B} ∧ ¬과열 ∧ breakout ∧ 트리거 아래 근접밴드 내 → LOOSE_IMMEDIATE(현재가 즉시·트랜치=1/3). 그 외=loose 없음(추격 금지·기존 WAIT 경로 유지). 총 리스크 1R·anti-martingale·SL 상향만 보존(결정만·사다리/스톱 무접촉). 기본 enabled=False(shadow 검증 후 on) | owner 2026-07-09([[feedback-us-priority-aggressive-20260709]] 비대칭 공격·AB-0009 진입모드 매트릭스) | [loose_entry.py:75](../../trade/entry/loose_entry.py) |
| entry/__init__ | 루트 재수출(ConvictionGrade·ConvictionParams·EntryDecider·TriggerIntent·grade_entry) | 진입 결정 계층 공개 API | [__init__.py:1](../../trade/entry/__init__.py) |

---

## 4. 시나리오 큐 · 사다리 · 조립 (7파일) — [../../trade/entry/](../../trade/entry/) · [assembly/](../../trade/entry/assembly/)

> 진입 권위 원장(S4/S5). strategy 가 낸 진입 시나리오를 즉시 발주하지 않고 큐에 적재해 zone 도달을 기다린다.
> 사다리(1·2·3차)는 첫 체결 前에 전부 계획되어 충동 물타기를 **구조적으로 불가능**하게 만든다(anti-martingale).

### 4-1. 시나리오 큐 (진입 권위 원장)
| 파일·심볼 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **scenario_queue.ScenarioQueueStore** | 진입 前 시나리오 상태의 crash-only 영속 프리미티브(`data/state/scenario_queue.json`·atomic+file lock). 사문 WatchQueue+candidate_loader 대체. **R4=매수 신호 아님**(enqueue 주문 0)·record_fire 는 TRIGGERED/ENTERED_LEG1 일 때만 허용(zone 도달 전 발주 금지). 승계 불변식: 진입 후 abort-evict 금지·fire-after-save 멱등·style-aware TTL·쿨다운·per-record 격리 | S4 §1-3·§1-6·E3(크립토 큐 불변식 승계·KR/KIS 롱온리 재정의) | [scenario_queue.py:426](../../trade/entry/scenario_queue.py) |
| **scenario_intake.scenarios_from_candidates** | CandidateItem → ScenarioRecord 좌표 변환(순수). honest-None 규율: 진입 좌표 불충분/손상이면 조용히 skip(export abort 안 함·trade-inert). skip 사유 4종 계측(no_primary_playbook·unregistered·no_entry_or_stop·degenerate_geometry). archetype 매핑은 watcher 와 단일 SSOT(derive_watcher_spec 공유·재구현 금지) | 원칙 A/G(honest-None)·원칙 H(분기표)·watcher 파생 소스 공유 | [scenario_intake.py:122](../../trade/entry/scenario_intake.py) |

### 4-2. 사다리 (planned scale-in · anti-martingale)
| 파일·심볼 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **tranche_plan.build_tranche_plan** | 1·2·3차 scale-in 을 첫 체결 前 전부 계획(순수·trade-inert·MAX_TRANCHES=3). **anti-martingale 구조 보증**: 트랜치 가격 DESCEND(지지 사다리) ∧ 수량 NON-INCREASING(q1≥q2≥q3) — 저가 트랜치가 더 많은 수량을 갖는 "물타기로 손익분기 낮추기" 경로가 __post_init__ 불변식으로 구조적 부재. **총 리스크=1R 사전 고정**(전 트랜치 단일 plan-level stop 공유·예산 사다리 전체 커밋) | architecture.md 포지션 규칙 4(계획된 사다리만)·design catalog 근원(예약 자본 회계) | [tranche_plan.py:287](../../trade/shared/quant/tranche_plan.py) |
| **limit_reaper** | resting LIMIT BUY 의 reap(취소) 결정 순수 로직 — STALE_TIMEOUT(풀백 미도래·수명 만료)·PLAN_INVALIDATED(가격이 plan_stop 관통 → 전 pending 트랜치 취소). 브로커 cancel API 무호출(KIS resting-limit 세션 수명 미검증 probe → 가정 배선 금지·원칙 A). tranche_plan 이 두 결정 함수 소비(원칙 D·dead code 방지) | P4 L3 substrate·PHASES.md L3 probe(수명 미검증)·kill-switch transition-dedup 패턴 | [limit_reaper.py:114](../../trade/shared/quant/limit_reaper.py) |

### 4-3. assembly (fill → Position 조립)
| 파일·심볼 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **position_factory.build_position** | fill → Position 조립(순수·Position 탄생 단일 지점). **W1**: per_share_risk(R)를 실제 fill_price 로 재계산(pre-fill decision.R 복사 금지 — 모든 R-앵커 target/trail 이 stale R 이면 오류). **W2**: fill 이 stop 이하면 no-trade reject(무보호 고아 방지). 시장 슬리피지 예산 초과는 flag(사후 교정 불가·침묵 흡수 안 함) | PHASES.md hazards W1+W2·Risk Reviewer 노트(market-fill budget overrun) | [position_factory.py:67](../../trade/entry/assembly/position_factory.py) |
| **signals_assembler.assemble_signals** | 8 activation 조건이 읽는 flat signals 맵 조립(W3) — candidate key_levels + live snapshot 병합·라이브 생산자 없는 키는 **OMIT**(조건이 NA 로 매핑·날조 PASS 방지). 12키 중 8키 sourced(price/vwap/spread/support/resistance/orb_high/premarket_high/catalyst_age)·ma20/fear_index/sector_score/drift=미배선 OMIT. vwap 은 live-only(static 백필 금지) | PHASES.md hazard W3·honest-absent(원칙 A·strictness 선택) | [signals_assembler.py:50](../../trade/entry/assembly/signals_assembler.py) |
| assembly/__init__ | 패키지 마커 | 2026 역할별 그룹화 | [assembly/__init__.py:1](../../trade/entry/assembly/__init__.py) |

---

## 5. 잔여·미해결 (알파 루프·평일 게이트 귀속 — design_C1.md·plan.md 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **C1c RETEST 2-phase** — RETEST_WAIT 는 v1 에서 pullback 매핑(레벨 복귀 대기 지정가). 정식 "돌파 관측 → 리테스트 limit 재무장" 2-phase 미구현 | 돌파 관측 상태 추가 후 리테스트 재무장 배선 | C1c(design_C1) |
| 2 | **라벨↔playbook↔candidate_types 3축 상류 통일** — 현재는 집행측 정합 게이트(C1a)가 방어. 랭커/매트릭스에서 라벨 부여 시 playbook 아키타입 검증(상류)은 미통일 | 랭커·매트릭스 라벨 부여 시 아키타입 검증 배선 | C1b 병행 설계(§3-J) |
| 3 | **C1b intent 분포·강등 빈도·net-R 미측정** — replay 표본 n≈5(원칙 G 불충분) → 분기표 41건+통합 probe 로 대체 검증. 실제 분포는 forward shadow | 평일 재가동 후 intent 분포 diff(EntryEvalRow.intent_demoted_by 로 C1b 강등만 분리 계수) | 알파 루프·forward shadow |
| 4 | ~~**C4 3rd tranche 실배선**~~ ✅ **완료(2026-07-12 C4a)** — placement leg3(구조-only: 3번째 구조 레벨 ∧ anchor-1.5×ATR 이내 ∧ invalidation 비충돌·ATR 폴백 없음) → 조립 2종 `_try_three_leg_plan` 공유(성립=plan_stop leg3 기준·불성립=2-leg 폴백) → shadow pending 순회 fill-through·앞당김 band 일반화 → live `LadderTrigger.leg3_*`+grow 후 rearm(leg3→leg2 승격)+boot 크래시-윈도우 rearm(감사 S3 해소). 불변식(anti-martingale·1R·strict 내림) = build_tranche_plan SSOT 무접촉 | 잔여 3건(latent) = BACKLOG "C4a 3-leg 잔여" — 점화 게이트에 replay probe·rearm 실확인 등재 | ✅(2026-07-12) |
| 5 | **loose_entry 실배선** — 결정 순수 함수는 완비되나 order_loop WATCH 드롭 지점 override·1/3 트랜치·나머지 ladder 추가·shadow parity 배선은 소비 슬라이스2 소관(기본 enabled=False) | 소비 슬라이스2 배선 + shadow 검증 후 on | AB-0009 후속 |
| 6 | **limit_reaper order-path 배선** — reap 결정 순수 로직만 존재. 실제 cancel(kis_order_client.cancel + OSM request/confirm_cancel) 배선은 KIS resting-limit 세션 수명 미검증 probe 대기 | L3 라이브 probe(평일)로 수명 확정 후 cancel cadence 배선 | 평일 probe 게이트 |
| 7 | **activation 조건·rvol_band 임계 미검증** — conditions V2-앵커 없는 값·rvol_band candidate_type 정규화 계수 default 1.0(실측 분포 캘리브레이션 전) | forward 측정 후 조정(원칙 G·env 튜닝·auto-tune 금지) | 알파 루프 |

> C1a/C1b/C2/C3/C4a 검수 = safety-auditor MERGE-OK/FIX-FIRST·verdict `self-reviewed, no cross-model`
> (C1a 만 Grok 교차 실소환 = `+ cross-model (grok-4.5)`). order-path 사이징 변경(C1b/C3/C4a)의 Grok 교차는
> **라이브 점화 직전 예약**(BACKLOG §점화 게이트).

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 감시 자격 게이트 | [activation/activation_engine.py](../../trade/entry/activation/activation_engine.py) · [activation/rvol_band.py](../../trade/entry/activation/rvol_band.py) | required 조건 오케스트레이션·RVOL 트리밴드 |
| 트리거 해석 | [watch/watcher.py](../../trade/entry/watch/watcher.py) | 라벨+좌표 → 시장가/지정가/대기(C1a·C1b·chase-demote·lunch) |
| 발화 틱 게이트·veto | [watch/entry_confirm.py](../../trade/entry/watch/entry_confirm.py) · [watch/invalidation.py](../../trade/entry/watch/invalidation.py) | RVOL/거래대금/VI 소프트 보류·thesis 무효화 |
| 진입 결정 매퍼 | [entry_decider.py](../../trade/entry/entry_decider.py) · [conviction.py](../../trade/entry/conviction.py) | TriggerIntent→EntryAction·A/B/C 등급×risk_mult |
| 널널한 1차 진입 | [loose_entry.py](../../trade/entry/loose_entry.py) | LOOSE_IMMEDIATE 결정(1/3 트랜치·비대칭 공격) |
| 진입 권위 원장 | [scenario_queue.py](../../trade/entry/scenario_queue.py) · [scenario_intake.py](../../trade/entry/scenario_intake.py) | crash-only 영속 큐·좌표 변환(발주 seam) |
| 사다리·reap | [tranche_plan.py](../../trade/shared/quant/tranche_plan.py) · [limit_reaper.py](../../trade/shared/quant/limit_reaper.py) | 1·2·3차 anti-martingale 계획·resting-limit 취소 결정 |
| fill→Position 조립 | [assembly/position_factory.py](../../trade/entry/assembly/position_factory.py) · [assembly/signals_assembler.py](../../trade/entry/assembly/signals_assembler.py) | R 재계산(W1)·stop 방어(W2)·signals 맵(W3) |
| **소비(execute·manage)** | [../../trade/execute/](../../trade/execute/) · [../../trade/manage/](../../trade/manage/) | 발주 유일 지점·Position 생애주기(entry 밖) |
