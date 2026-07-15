# 시나리오 우선 진입 — 무효화 · 진입 구간 · 대기/강매수 설계

> **상태**: 설계 잠금 (2026-07-15 owner D1–D5) · **EB-0…EB-7 완료** (WAIT 기본 OFF · shadow 측정 시 `ENTRY_BAND_WAIT_ENABLED=true`)  








> **문제**: 시나리오(1·2·3차 + 손절)를 세워 가격이 왔는데, 집행 직전 **전역 stop-width %** 로 매수 거절 → 시나리오 우선 설계와 충돌.  
> **방향**: 무효화(필수) + 진입 **구간** + 구간 안 “조금만 더” 대기 + 마지노선 강매수/폐기 + 전체 leg **1R** 배분. 전략별 차등.  
> **관련 SSOT**: [plan_scenario_templates.md](plan_scenario_templates.md) · [plan_stop_placement.md](plan_stop_placement.md) · [../entry/design_C1.md](../entry/design_C1.md) · [../entry/README.md](../entry/README.md) · 코드 `scenario_queue` · `tranche_plan` · `EntryGateProfile` · `build_trade_plan`  
> **외부 조사**: 본 문서 §5 (2026-07-15 web; prior — shadow 보정)

---

## 0. 한 줄 북극성

```text
스캔 후보마다 시나리오 =
  INVALIDATION(필수: 가격 stop 및/또는 비가격 조건)
  + ENTRY_BAND_1..N (점 가격이 아닌 구간)
  + 1R 예산으로 전 leg 수량·비중 사전 고정
  + 구간 안: WAIT_BETTER | 느슨 체결 | 마지노선 FORCE_FILL
  + 무효 시: DISCARD (구간 밖 무한 대기 금지)
```

**집행 순간 전역 `STOP_TOO_WIDE`(스타일 8% 등) 하드 거절은 제거·강등한다.**  
넓은 구조 stop → **수량 축소 / 시나리오 미적재**, “살 때 거절” 아님.

---

## 1. 문제 정의 (실측 + 철학)

### 1-1. 실측 사고 (2026-07-15)

| 사실 | 의미 |
|---|---|
| 큐 `ENTERED_LEG1` 6건 · shadow 포지션 0 | fire-after-save 후 진입 거절 residual |
| 기하 stop_pct 11.8~30% vs `max_stop_pct_swing=0.08` | **1차 결정가 vs stop 단일 점 %** 판정 |
| 2차/평단/1R 합산 미사용 | 시나리오 전체 비고려 |
| 전략별 EntryGateProfile 은 RR·chase만 차등 | **stop-width는 전 전략 공통** |

### 1-2. 철학 충돌

| 시나리오 우선 (owner) | 현 게이트 |
|---|---|
| 스캔 때 계획 세우고 가격 오면 **그 계획 집행** | 계획과 무관한 **전역 %** 로 집행 차단 |
| 무효 = 전략 논지 붕괴 | 무효 ≠ stop-width |
| 2·3차·비중·대기 = 진입 전략 | 점 `entry1` + IMMEDIATE/LIMIT 위주 |

### 1-3. 이미 맞는 문서 (재사용)

- [plan_stop_placement.md](plan_stop_placement.md): 스탑 = **thesis invalidation** · 진입TF 구조 · **사이즈는 거리 파생** · 하드% 캡은 band-aid.  
- [tranche_plan.py](../../trade/shared/quant/tranche_plan.py): 1·2·3차 **사전 계획** · **총 리스크 1R** · anti-martingale.  
- [plan_scenario_templates.md](plan_scenario_templates.md): 템플릿 family별 1·2·3차·stop·게이트.  
- [design_C1.md](../entry/design_C1.md): entry_strategy → 집행 해석 · 강등-only.

→ **신규 = 구간·대기 상태기계 + stop-width 정리 + 무효/1R를 계획 시점으로 승격.** 골격은 대부분 있음.

---

## 2. 목표 모델

### 2-1. 시나리오 계약 (필수 필드 개념)

```text
ScenarioPlan (논리 모델; 물리 필드는 §6 매핑)
  invalidation:
    price_stop: float | None          # 가격 무효선 (대부분 필수에 가깝)
    conditions: list[InvCondition]    # 비가격: TTL · 레벨 재이탈 · VI · 악재 · retest fail …
    # 최소 1개: price_stop 또는 conditions 비어 있지 않음. 둘 다 없음 = intake skip.

  legs[i]:  # i=1..3
    band_best: float    # 롱: 더 유리(낮은) 가격
    band_worst: float   # 롱: 마지노선(높은/덜 유리) — 이 선 넘어 무한 대기 금지
    weight: float       # 사전 비중 (비증가)
    qty: int            # 1R 배분 결과 (worst-case 평단 또는 plan_stop 거리 기준)

  wait_better: WaitBetterPolicy   # 전략/템플릿 prior
  force_at_edge: bool = True      # band_worst 도달 시 강매수 (기본)
  discard_only_on_invalidation: bool = True
```

**롱 구간 규약:** `plan_stop < … ≤ band_best ≤ band_worst` (leg마다; leg2는 더 깊은 쪽).

### 2-2. 1R (전체 시나리오)

```text
plan_risk = Σ_i qty_i × (entry_ref_i − plan_stop)
entry_ref_i = band_worst_i     # 보수: 마지노선 체결 가정 (worst-case 1R)
# 선택 개선: 유리 체결 시 잔여 예산으로 qty 상향 (같은 1R 상한)

허용: plan_risk ≤ risk_budget_1R
불가: qty 전 leg 0 → intake skip (사유: risk_budget_infeasible)
```

**하지 않는 것:** `(entry1 − stop)/entry1 > 8% → 매수 거절`.

### 2-3. 구간 안 상태기계 (leg1; leg2 동형)

```text
                 ┌────────────── invalidation ──────────────► ABORT/DISCARD
                 │
WATCH ──(price enters band)──► IN_BAND
                                 │
                    ┌────────────┼────────────────────────────┐
                    ▼            ▼                            ▼
              FILL_LOOSE   WAIT_BETTER                  (edge hit)
              (조건 충족    (개선 기대·미체결)              FORCE_FILL
               즉시/지정가)        │                            │
                    │              ├─ 더 유리 가격 → FILL     │
                    │              └─ edge → FORCE_FILL ──────┘
                    ▼
                 FILLED ──► (leg2 band arm or manage)
```

**결과 이분법 (owner):** 구간을 넘기기 전에 **체결 또는 폐기**.  
“구간 밖에서도 조금만 더” = **금지** (무효가 아닌 한 edge에서 FORCE).

### 2-4. WAIT_BETTER (“조금만 더”) — 관측 가능 · **유하게**

날조 금지. 템플릿 prior → **실체결·매매 결과 보며 튜닝**(owner 2026-07-15: 빡센 AND 게이트 금지).

**왜 유하게 가나:** 스캔이 이미 수천→수백 후보로 거르고, 그 위에 stop·1·2차 기하까지 깐 뒤다.  
WAIT는 “조금 더 좋은 자리” **소프트 힌트**이지 두 번째 스캐너가 아니다.

#### 합성 = 가중 합 (AND 다단 금지)

```text
# invalidation 은 WAIT와 별개 HARD (무효면 즉시 DISCARD — 가중합 밖)
if invalidation: DISCARD

score = Σ_i  w_i × s_i     # s_i ∈ [0,1], w_i ≥ 0, family별 활성 신호만
WAIT_BETTER  ⇔  score ≥ thr_family   # thr 낮게(유함)·env/shadow 보정

# HARD edge (가중합과 무관 — owner 잠금, 실측 후 튜닝 가능)
if mark at/beyond band_worst: FORCE_FILL   # WAIT true여도 강제
```

| 규칙 | 내용 |
|---|---|
| **AND 금지** | “rvol AND level AND hold AND time …” 다단 hard-AND 쓰지 않음 |
| **가중 합** | family가 고른 신호만 가중; 결측 신호 = 0 기여(그 축 skip, 전체 fail 아님) |
| **thr 유함** | prior thr 낮게(예 0.35~0.5 스케일) — 조금만 힌트 있어도 WAIT 가능 |
| **전략별 신호 세트** | family마다 **성격 맞는 신호만** 등록(§2-5·§5-5). 전 전략 동일 지표 금지 |
| **edge FORCE** | WAIT true여도 `band_worst` = FORCE_FILL. **실체결 보며 thr·edge 정책 튜닝**(지금은 이대로) |
| **invalidation** | 유일하게 WAIT 경로 밖 HARD |

#### 신호 군 (가중 입력 후보 — family가 골라 씀)

| 신호 군 | 예시 지표/조건 (후보) | 용도 |
|---|---|---|
| **모멘텀 소진** | rvol 피크 후 감속, \|Δprice\|/ATR 감소 | 추격 대신 되돌림 대기 |
| **레벨 미도달** | OR mid / VWAP / 리테스트 레벨 미터치 | “아직 이상적 자리 전” |
| **호가·체결** | 스프레드, 잔량 (가능 시) | 체결 품질 |
| **시간** | band 진입 후 t (약한 가중) | 즉발 완화 |
| **돌파 품질** | level hold, VI/상한가 NEAR 아님 | 돌파 family |
| **리테스트** | 레벨 터치·홀드 (C1c 공유) | RETEST family |

invalidation true = **DISCARD** (FORCE 아님 · 가중합 무관).

### 2-5. 전략 차등 (템플릿 family)

| Family (기존 T01…) | 무효 예 | band 성격 | WAIT 기본 |
|---|---|---|---|
| OPEN_UPSIDE / ORB 돌파 | 돌파 레벨 재이탈, ORB low | 레벨 위 ~ chase cap 아래 | 짧음; retest 템플릿은 길게 |
| RETEST | 리테스트 실패·레벨 붕괴 | 레벨±ε | 리테스트 확인 후 체결 |
| SUPPORT / 눌림 | zone_lo 이탈 | zone_hi → zone 하단 방향 | zone 안 되돌림 대기 |
| RECLAIM | VWAP 재이탈 | VWAP±ε | VWAP hold |
| IMMEDIATE_SCALP | 타이트 스탑·time | band 좁음 또는 점 | WAIT 거의 off |
| EVENT | 이벤트 무효·시간 | 정책별 | 짧음 |

`EntryGateProfile` 확장 후보:

```text
EntryGateProfile (현행 + 추가)
  enforce_min_rr, chase_rr_gate, policy_id   # 유지
  stop_width_hard: bool = False              # 시나리오 백드 = False (본 설계)
  wait_better_enabled: bool
  force_at_edge: bool = True                 # owner 잠금: edge=FORCE (실측 튜닝 예약)
  band_atr_frac: float                       # band 폭 prior
  wait_signal_ids: tuple[str, ...]           # family 활성 WB-* (가중 합 입력)
  wait_weights: tuple[float, ...]            # 동일 길이; prior
  wait_thr: float                            # 유함 prior (낮을수록 WAIT 쉬움)
```

---

## 3. 기존 자산: 유지 · 보완 · 삭제 · 추가

### 3-1. 유지 (재사용·강화)

| 자산 | 역할 |
|---|---|
| `ScenarioRecord` entry1/2, stop, zone_lo/hi, invalidation | 좌표·무효 라벨 원장 — **구간 필드로 승격** |
| `ScenarioTemplate` / `resolve_scenario_template` | family·leg2·stop·gate |
| `build_trade_plan` / `place_dynamic_ladder` | 기하 산출 |
| `build_tranche_plan` / `TranchePlan` | **1R·anti-martingale SSOT** |
| `plan_stop_placement` + 진입TF swing-low | 무효 stop의 구조 출처 |
| `EntryGateProfile` | 전략별 RR/chase — **stop-width·WAIT 정책 확장** |
| C1 entry_strategy 해석 · C1b 강등-only · C1c retest latch | 집행 해석·리테스트 |
| watcher chase-demote · do_not_chase · lunch | 추격 억제 (band_worst와 정합) |
| risk 1R sizer · heat · gross · kill · naked 금지 | 계좌 불변식 **유지** |
| fire-after-fill (shadow 수정분) · void_orphan | 고아 마커 residual 해소 |

### 3-2. 보완 (기존 개조)

| 대상 | 보완 내용 |
|---|---|
| `ScenarioRecord` | `entry1` → `entry1_best/worst` (또는 entry1=worst 앵커 + band_lo 별도). `entry2` 동형. zone과 중복 시 **leg band가 집행 SSOT**, zone은 APPROACH 감시 대역으로 유지 가능 |
| `scenario_intake` / `build_trade_plan` | 점 기하 → **band + 1R worst-case 수량**; stop-width hard 없이 예산 불가면 **skip** |
| `watcher` / entry_decider | IN_BAND · WAIT_BETTER · FORCE_FILL 분기; limit = band 안 지정가 |
| `shadow_lifecycle` / order_loop | 시나리오 백드 경로: **stop-width 하드 스킵**; 사이징만 1R |
| `EntryGateProfile` | §2-5 필드 추가 · archetype별 prior |
| surface export / 대시보드 | band·WAIT 상태·plan_risk·void 사유 표시 |
| `invalidation` 튜플 | 라벨만이 아니라 **평가 가능한 predicate** 배선 (reap/news/TTL과 연결) |

### 3-3. 삭제·강등 (명시)

| 항목 | 조치 | 이유 |
|---|---|---|
| **시나리오 백드 진입** 시 `STOP_TOO_WIDE` / `_stop_width_blocked` **하드 REJECT** | **제거 또는 demote** (sizing-only / intake-only) | 시나리오 우선 충돌 · 2차·1R 무시 |
| fire-before-fill 후 거절로 인한 **영구 ENTERED 고아** | 이미 void_orphan; shadow는 fire-after-fill 유지 | residual |
| “스탑 멀다 = 매수 거절” 운영 메시지 | “1R 불가 → 시나리오 미적재” 또는 “수량 축소”로 교체 | 정직 표기 |
| 전 전략 공통 max_stop%를 **유일한** 진입 판단 | 폐지 | 전략 무효·구간이 SSOT |

**유지하는 관련 안전장치 (삭제 아님):**

- stop 없음 / stop ≥ entry → 거절 (계약)  
- heat / daily loss / gross / kill  
- anti-martingale  
- 수량 0 (1R에 안 맞음) → 스킵  

### 3-4. 신규 추가

| 신규 | 설명 |
|---|---|
| **EntryBand** 모델 | best/worst · leg_id · weight |
| **WaitBetterPolicy + evaluate_wait_better()** | 순수 함수 · 지표 입력 · 템플릿 prior |
| **BandAdvance 상태기계** | IN_BAND / WAIT / FORCE / FILL / ABORT (큐 상태 확장 또는 별도 leg state) |
| **plan_risk_from_bands()** | worst-case 1R 검사 · qty 스케일 |
| **intake skip 사유 enum** | `no_invalidation` · `risk_budget_infeasible` · `band_invalid` … |
| 테스트 분기표 | 구간 경계·WAIT·FORCE·무효·1R 스케일 전수 |
| (선택) 관측 지표 모듈 | rvol decay, level distance ATR, band dwell time |

---

## 4. 알고리즘 스케치 (구현 계약)

### 4-1. Intake (시나리오 수립)

```text
1. resolve template + stop_source → plan_stop (및/또는 inv conditions)
2. if no invalidation → skip(no_invalidation)
3. build bands from template (level ± ATR frac, zone_hi→lo, ORB high→cap, …)
4. weights from TRANCHE_SPLIT / template (non-increasing)
5. qty = size_ladder_1R(bands, plan_stop, budget)  # worst-case entry_ref = band_worst
6. if all qty < 1 → skip(risk_budget_infeasible)
7. enqueue ScenarioRecord(bands, stop, inv, template_id, …)
```

### 4-2. Observe tick (leg1)

```text
if invalidation_hit(mark, bars, news, …): abort; return
if mark not in expanded_watch: return  # 아직 band 접근 전
if mark in [band_best, band_worst] or crossed into band:
  # edge HARD (WAIT 점수 무관)
  if mark >= band_worst (long 마지노선):
    FORCE_FILL; fire ledger; return
  score = weighted_wait_score(features, family_signals)  # 결측 축=0
  if score >= thr_family:
    state = WAIT_BETTER; rest limit toward band_best
  else:
    FILL_LOOSE (지정가/즉시 — family 정책)
if mark left band without fill and without invalidation:
  FORCE_FILL at edge  # force_at_edge=True 잠금
```

### 4-3. 유리 체결 시 수량 (EB-5 — owner 승인, 제대로 구현)

```text
# v1 intake: qty는 band_worst 기준 1R로 고정(보수)
# EB-5: 실제 fill_price < band_worst (롱·유리) 이면
fill_price better than band_worst →
  residual_risk = budget - already_committed_risk
  qty' = floor(residual_risk / (fill_price - plan_stop))
  qty' = min(qty', planned_qty_cap)   # anti-martingale·노출 캡
  # 1R 상한 절대 초과 금지 · 테스트 의무
```

---

## 5. 외부 자료 조사 요약 → V3 구체화

> 조사일 2026-07-15. 문헌/실무 관행을 **prior** 로 쓰고, 수치는 shadow로 보정(원칙 G).  
> 웹 스니펫·실무 가이드 수준 — 논문 전수 아님. 맹신 금지.

### 5-1. 계획된 scale-in / 1R / anti-martingale

| 출처 요지 | V3 채택 |
|---|---|
| 손실 구간에서 물량 확대(martingale) = 파산 경로; **이긴 뒤 증량 / 계획된 사다리**가 정석 | 기존 `TranchePlan` anti-martingale·**계획 물타기만** 유지. “2차 비중 > 1차” 금지 유지 |
| 포지션 사이즈 = risk$ / (entry−stop) | 기존 sizer; **band worst-case**로 확장 |
| Probe small → add when right (pyramiding) | **수익 중 불타기**는 manage; **사전 2·3차는 intake 계획** — 혼동 금지 |

### 5-2. Limit / “가격이 오면” / miss the trade

| 출처 요지 | V3 채택 |
|---|---|
| Limit = 특정 가격 **또는 그 이상 유리**에서만; 안 오면 셋업 무효에 가깝다 | band 안 limit; **edge 넘기 전 FORCE or DISCARD** |
| Pullback = limit at level; breakout = 속도 필요 시 market/near-ask | family별: 눌림=WAIT+limit, 돌파=좁은 band 또는 IMMEDIATE 옵션 |
| “안 오면 셋업 변함” | TTL + invalidation + edge 정책 |

### 5-3. ORB / VWAP retest (구간·대기의 전형)

| 출처 요지 | V3 채택 |
|---|---|
| Clean breakout vs **retest entry** (ORH 재터치 후 진입 = 고확률 서술) | T02/T06·C1c RETEST와 정합: band = 레벨±ε, WAIT = retest confirm |
| 거래량·RVOL·VWAP 방향 필터 | WAIT_BETTER / activation 지표 후보 |
| 휩쏘 회피 = 돌파 직후 추격 금지, 되돌림 대기 | chase-demote·do_not_chase·band_worst cap |

### 5-4. Invalidation vs “% 손절”

| 출처 요지 | V3 채택 |
|---|---|
| 구조 붕괴 = thesis wrong (plan_stop_placement 동일) | stop = 무효 레벨; **% 캡으로 thesis 대체 금지** |
| 넓은 구조 stop → size down | 1R 사이징; hard reject 아님 |

### 5-5. WAIT_BETTER 지표 카탈로그 (prior 목록)

구현 시 env·템플릿으로 켜고 shadow로 살릴 것.

| ID | 지표/조건 | 입력 | 비고 |
|---|---|---|---|
| WB-RVOL-DECAY | rvol_now < rvol_peak × k | 분봉 volume | 추격 과열 후 대기 |
| WB-ATR-EXT | (mark−level)/ATR < thr | ATR, level | 아직 과신전 아님(또는 과신전이면 WAIT 해제→FORCE 쪽) |
| WB-LEVEL-GAP | dist(mark, ideal_level) > ε | VWAP/OR mid/zone | 이상 자리 미도달 |
| WB-HOLD-N | level hold N closes | 분봉 close | 돌파 품질 |
| WB-SPREAD | spread_bps < max | 호가 | 유동성 |
| WB-TIME-MIN | t_in_band ≥ t0 | clock | 최소 관측 |
| WB-NO-INV | not invalidation | inv engine | 필수 AND |
| WB-RETEST-TOUCH | low≤level≤high 터치 | 분봉 | C1c와 공유 |

**family별 활성 신호 prior** (가중 합 입력 집합 — AND 아님 · thr 유함 · shadow·실체결 튜닝):

| Family | 활성 WB (예) | thr 성격 | 비고 |
|---|---|---|---|
| SUPPORT / 눌림 | LEVEL-GAP, RVOL-DECAY (약), TIME (약) | 낮음(유함) | zone 안 되돌림 선호 |
| RETEST | RETEST-TOUCH, HOLD-N, LEVEL-GAP | 중 | C1c와 공유; 터치 가중 높게 |
| OPEN_UPSIDE | RVOL-DECAY, ATR-EXT | 낮음·WAIT 짧음 | 추격 구간 빨리 edge |
| RECLAIM | LEVEL-GAP(VWAP), HOLD-N | 중 | VWAP hold |
| ORB | RETEST-TOUCH or RVOL, HOLD | 중 | clean vs retest 템플릿 분기 |
| SCALP / EVENT | (거의 없음) wait_enabled=false | — | WAIT off |
| 공통 | invalidation = HARD 밖 | — | 가중합에 넣지 않음 |

> WB-NO-INV를 가중합에 넣지 않는다 — 무효는 상위 HARD.  

---

## 6. 코드 매핑 (필드 승격안)

| 논리 | 현재 | 목표 |
|---|---|---|
| 1차 앵커 | `entry1` | `entry1_worst` (마지노선) + `entry1_best` |
| 2차 | `entry2` | `entry2_best/worst` |
| 감시 대역 | `zone_lo/hi` | APPROACH용 유지; leg band와 불일치 시 **leg band 우선 집행** |
| 손절 | `stop` | `plan_stop` = invalidation price |
| 무효 라벨 | `invalidation: tuple[str]` | + 평가기 `evaluate_invalidation(rec, ctx)` |
| 상태 | WATCH/APPROACH/TRIGGERED/ENTERED… | + `IN_BAND` / `WAIT_BETTER` 또는 TRIGGERED 세분 provenance |
| 1R | sizer 단일 entry | `build_tranche_plan` + band worst-case |
| 템플릿 | ScenarioTemplate | band_atr_frac · wait_policy_id · force_at_edge |

**호환:** 구 스냅샷 `entry1` only → `best=worst=entry1` (점 구간 = 즉시 기존 거동에 가깝게).

---

## 7. 구현 슬라이스 (권장 순서)

| ID | 내용 | 위험 | 완료 조건 |
|---|---|---|---|
| **EB-0** | ✅ 시나리오 백드 경로 stop-width **하드 제거**; 1R/heat/naked 유지; 테스트 | 중 (사이징 회귀) | 넓은 stop도 qty>0이면 진입 가능·qty=0이면 skip |
| **EB-1** | ✅ EntryBand 스키마 + intake worst-case 1R + surface 표시 | 중 | 큐/export 필드·구파일 호환 |
| **EB-2** | ✅ Band 상태기계 (IN_BAND / FORCE / ABORT) · FORCE at edge | 고 (order-path) | 분기표 TDD · shadow first |
| **EB-3** | ✅ WaitBetter **가중 합** 순수 함수 + family별 신호 세트·유 thr | 중 | AND 0 · 결측=0 기여 · 지표 전무 시 score=0→loose fill |
| **EB-4** | ✅ 전략별 EntryGateProfile 확장 · invalidation evaluator 배선 | 중 | family 표 §2-5 최소 3 family |
| **EB-5** | ✅ 유리 체결 qty **리스케일** (owner 승인·제대로) | 중 | 1R 상한·anti-martingale·캡 테스트 전수 |
| **EB-6** | ✅ live order-path parity · Grok 교차 (점화 전) | 고 | safety-auditor + cross-model |
| **EB-7** | ✅ WaitBetter **틱 피처 producer** → `wait_features_fn` 배선 (observe/order 동일) | 중 | v1 5신호 · 결측=0 · flag · TDD |

**EB-0을 먼저** — 설계 충돌을 즉시 제거하고, band 없이도 시나리오 집행이 1R 철학과 맞음.  
**FORCE/WAIT thr 튜닝** = 평일 실체결·shadow 결과 본 뒤 (구현 동결값으로 시작).

### 7-1. EB-7 WaitBetter 틱 피처 배선 (2026-07-15)

**문제:** EB-3 순수 함수·family 표는 있으나, 틱마다 `wait_features` 를 채우는 producer 가 없어
`ENTRY_BAND_WAIT_ENABLED=true` 시 score=0→loose 만 발화(WAIT 의미 없음).

**목표:** observe·order 의 `ScenarioQueueReloader.advance` 가 동일 함수로 피처를 조립해
`advance_band(wait_features_fn=…)` 에 주입. shadow/live 이원화 0.

**v1 활성 신호 (실측 가능 피드만 — 분봉 완료봉 의존 제외):**

| ID | 입력 소스 (실측) | 상태 필요 |
|---|---|---|
| WB-LEVEL-GAP | mark vs ideal(entry1_best 또는 vwap/key_levels) | 0 |
| WB-ATR-EXT | mark, level(entry1), `IndicatorFeed.get_atr` | 0 |
| WB-RVOL-DECAY | `get_rvol` + **세션 peak 추적** | peak 갱신 |
| WB-SPREAD | snapshot bid/ask → bps | 0 |
| WB-TIME-MIN | **IN_BAND 최초 진입 시각** 대비 now | entered_at |

**v1 보류 (분봉 완료봉 버스 부재 — 결측=0 기여, 전체 fail 아님):**

| ID | 이유 |
|---|---|
| WB-HOLD-N | N봉 close 시계열 producer 없음 |
| WB-RETEST-TOUCH | 완료봉 high/low 전용 경로 없음 (day_high/low 근사는 과대 → 날조 금지) |

**상태 저장:** `ScenarioQueueReloader` 인메모리 `dict[scenario_id → WaitFeatureState]`  
(rvol_peak, band_entered_at). 재시작 시 peak/entered_at 리셋 = 정직 fail-open(WAIT 약화·loose 쪽).

**env:**

| 키 | 기본 | 의미 |
|---|---|---|
| `ENTRY_BAND_ADVANCE_ENABLED` | true | band SM |
| `ENTRY_BAND_WAIT_ENABLED` | **false** → 배선 후 shadow 측정 시 true 권장 | WaitBetter 점수 경로 |
| (선택) `WAIT_RVOL_DECAY_K` | 0.7 | score_rvol_decay k |
| (선택) `WAIT_TIME_T0_SEC` | 30 | score_time_min t0 |

**불변식:** edge FORCE · invalidation ABORT 는 WAIT 점수 무관. 결측 축=0. 주문 0(advance 만).

**완료 조건:** `build_wait_features` 순수 + reloader 배선 + order/observe 동일 ctx + 분기표 TDD.

**✅ 구현 완료 (2026-07-15):**
- `trade/entry/wait_features.py` — `WaitTickContext` · `WaitFeatureState` · `build_wait_features` · `score_spread_bps` · `ideal_entry_level`
- `ScenarioQueueReloader.advance(wait_ctx_fn=…)` — 피처 조립 + `_wait_feature_state` 인메모리
- `observe_loop` / `order_loop` — 동일 `_wait_ctx` (스냅샷+indicators, 추가 KIS 콜 0)
- 테스트: `tests/unit/test_wait_features.py`
- 기본 `ENTRY_BAND_WAIT_ENABLED=false` 유지 (배선 후 thr 측정 전 loose-only 회귀 방지)

---

## 8. 불변식 (검수 체크리스트)

1. 시나리오 백드 진입에 **전역 stop-width hard reject 없음**.  
2. invalidation 없는 시나리오 **enqueue 금지**.  
3. `plan_risk(worst-case) ≤ 1R` 또는 skip.  
4. anti-martingale: leg 가격 내림·수량 비증가.  
5. band 안: 체결 또는 폐기; **구간 밖 무한 WAIT 금지**; edge=FORCE (WAIT 점수 무관).  
6. invalidation → DISCARD (FORCE로 물타기 금지); WAIT = **가중합·유 thr** (다단 AND 금지).  
7. raise-only SL · naked 금지 · kill 경로 무변경.  
8. shadow/live 동일 해석 함수 (C1 parity).  
9. 구 `entry1` only 파일 byte-호환 또는 명시적 마이그레이션.  
10. 측정: fill_price vs band_worst 개선분 · WAIT 후 FORCE 비율 · skip 사유 분포.

---

## 9. Owner 결정 잠금 (2026-07-15)

| # | 질문 | **잠금** |
|---|---|---|
| D1 | band_worst 도달 시 FORCE vs ABORT? | **FORCE_FILL** (WAIT true여도). 실체결·결과 보며 thr/edge **튜닝 예약** — 지금은 이대로 |
| D2 | 1R entry_ref / rescale? | intake = **worst-case 1R**; **EB-5에서 유리 체결 리스케일 제대로 구현** (owner OK) |
| D3 | 돌파 family band vs 점 IMMEDIATE? | **lead 결정**: SCALP/EVENT = 점 또는 극소 band · OPEN_UPSIDE/ORB = 좁은 band · RETEST = 레벨±ε band |
| D4 | stop-width 잔존? | **시나리오 백드 hard 제거**. 표시·측정 지표로만 잔존 가능 (거절 사유 아님) |
| D5 | WAIT 합성? | **가중합** (AND 다단 금지). thr 유함. **family마다 성격 맞는 신호 세트**. 스캔 이미 강필터 → WAIT 소프트 |
| D6 | 나머지 | **lead 결정 위임** (본 문서 §2–4·§7 기본값) |

### 튜닝 루프 (D1 후속)

```text
shadow/live 체결 로그:
  · fill vs band_best/worst
  · WAIT 진입 후 FORCE 비율
  · FORCE 직후 MAE / 승률
  · skip·DISCARD 사유 분포
→ thr_family · w_i · force 정책 shadow 보정 (원칙 G · 과적합 가드)
```

---

## 10. 문서·로드맵 연결

- 본 문서 = **진입 구간·무효·대기** SSOT (신규).  
- stop 구조 = [plan_stop_placement.md](plan_stop_placement.md) (유지).  
- 템플릿 family = [plan_scenario_templates.md](plan_scenario_templates.md) (band/wait 필드 추가 예정).  
- 집행 라벨 = [design_C1.md](../entry/design_C1.md) (IN_BAND 해석 추가 예정).  
- BACKLOG: EB-0…EB-6 항목 등록 시 `flow_V2/BACKLOG.md`에 한 줄씩 승격.

---

## 11. 요약

| 질문 | 답 |
|---|---|
| 어떻게 설계? | 무효화 필수 + leg 진입 구간 + 1R 사전 배분 + 구간 안 WAIT/FORCE + 무효 시 폐기 |
| 기존 보완? | 큐·템플릿·tranche·watcher·EntryGateProfile·C1/C1c 승격 |
| 뭐 지우나? | 시나리오 백드 **전역 stop-width 하드 거절** (및 “살 때 %로 자르기” 운영 관행) |
| 뭐 추가? | EntryBand · WaitBetter · Band 상태기계 · plan_risk_from_bands · inv evaluator |
| 외부 조사? | 1R·anti-martingale·limit miss-trade·ORB/VWAP retest·구조 무효 → §5 지표 카탈로그 |

**다음 액션:** shadow 에서 `ENTRY_BAND_WAIT_ENABLED=true` 측정 → thr 보정 → owner 점화.  
**잔여 해소:** ladder fire-after-risk 정렬 완료(Grok HIGH residual · risk 통과 후 fire 마커).
