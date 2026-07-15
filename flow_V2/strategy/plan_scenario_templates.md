# 스캔 전략 → 진입 시나리오 템플릿 설계 (ScenarioTemplate)

> **상태**: ST1~ST3 배선 (2026-07-15) · ST4 stale / ST5 override / ST6 export 잔여  
> **배경**: 스캔 후 좌표가 단일 `_finish_plan`으로 평탄화 → 전략별 1·2·(3)차 / SL / TP / 게이트 차등  
> **선행**: EntryGateProfile · Claude stop_source 정렬(`e3a2e5a`) · leg2 range 동적(`6889568`)  
> **SSOT 코드**: `trade/strategy/scenario_template.py` + `build_trade_plan`(target_policy) + `scenario_intake`(leg2_policy)  
> **흐름**: [FLOW_MAP.md](../FLOW_MAP.md) · 엔진 사전 [README.md](README.md)  
> **후속(진입 구간·무효·대기)**: [plan_entry_band_invalidation.md](plan_entry_band_invalidation.md) — 점 entry → band · stop-width 하드 제거 · WAIT/FORCE

---

## 0. 팩트체크 (코드 실측 2026-07-15)

### 0-1. “스캔 전략 19개”인가?

**정확히 19가 아니다.** 어휘가 겹치는 여러 층이 있다.

| 층 | 개수 | 코드 SSOT | 의미 |
|---|---:|---|---|
| **검색식 SCREENER_*** | **15** | `screeners.SCREENER_TAGS` · matrix `_SCREENER_SEED` | “왜 뽑혔나” 1차 라벨 후보(provenance). **단독 grant=()** |
| **진입 playbook** | **11** | `PLAYBOOKS` · `STRATEGY_REGISTRY` | 실제 진입 권한·watcher 기하·사이징 전략(S01~S10) |
| **matrix 행 키 전체** | **32** | `SCAN_ENTRY_MATRIX` | playbook 11 + SCREENER 15 + candidate_type coarse(겹침 제외) |
| **candidate_type coarse** | **8** | `CANDIDATE_TYPES` | fallback 라벨(부여 0) |
| **탐지 엔진** | **58** | `engine_registry` | INFRA1 + COHORT4 + CONTEXT29 + **ENTRY_SETUP 24** |
| **StrategySpec** | **11** | `strategy_spec.STRATEGY_REGISTRY` | playbook 1:1 전략 선언 |

**19에 가까운 오인 경로(추정 금지·가능 조합만):**  
11 playbook + 8 candidate_type = 19(키 겹침 있음) · 또는 구문서 카운트.  
**운영상 “스캔 1차 라벨”로 쓸 수 있는 키** = SCREENER 15 ∪ playbook 11 = **최대 26**(동시 stamp 가능·primary는 1개).

**primary `scan_strategy` 도출** (`labels.derive_scan_strategy`):

1. SCREENER_* 매칭(있으면 최우선 primary)  
2. 없으면 specialist DETECTED → playbook  
3. 둘 다 없으면 `candidate_type[0]`

### 0-2. 장중에 “스캔 밖” 진입 신호 엔진이 따로 있나?

**별도의 실시간 신호 버스 / 틱마다 신규 종목 발화 엔진은 없다.**

| 경로 | 역할 | 주문? |
|---|---|---|
| **스캔 슬롯** (`runner._SCAN_SLOTS`) | premarket 08:30·orb 09:06·intraday1 10:00·intraday2 11:30·measurement 16:10 | 후보·시나리오 재산출만 |
| **INTRADAY_HOT** | 일봉 + KIS 분봉 · **`intraday_signals` ENRICH**가 ORB/VWAP/모멘텀/눌림 **playbook grant** | 스캔 산출물 |
| **scenario_queue + watcher** | 이미 적재된 시나리오를 **틱 시세로 감시** → IMMEDIATE/QUEUE/LIMIT | 게이트 통과 후 execute만 |
| **activation / confirm / risk** | 감시 자격·발화 보류·hard block | 신호 발명 아님 |
| **loose_entry · retest(C1c)** | 기존 후보/워치 위 진입 방식 보강 | 신규 스캔 아님 |
| **워치리스트 seed** | 질 좋은 종목 매일 유니버스 재합류 → 스캔 재통과 | 관찰 채널 |

**장중 ENTRY_SETUP의 실체 = 스캔 펀넬 안의 `intraday_signals`(1엔진)**  
→ emits: `INTRADAY_ORB` · `INTRADAY_VWAP_RECLAIM` · `INTRADAY_MOMENTUM_CHASE` · `INTRADAY_PULLBACK_RETEST`.  
일봉 ENTRY_SETUP 23개는 스캔 시 패턴 DETECTED → playbook grant(대부분 `SWING_BREAKOUT`/`SWING_PULLBACK_BUY` 등).

```
스캔(슬롯) ──▶ 후보+시나리오 ──▶ 큐 ──▶ 장중 watcher 틱 감시 ──▶ 진입 게이트 ──▶ 발주
     ▲                              │
     └── 워치리스트 seed ───────────┘
(틱 전용 “신규 종목 신호 엔진” 없음)
```

---

## 1. 설계 원칙

1. **스캔 라벨 N ≠ 시나리오 템플릿 N**  
   15+11을 26개 풀템플릿으로 복제하지 않는다. **가족(family) 소수 + 스캔별 오버라이드** (유지보수·측정 가능).
2. **시나리오 = 사전 전투 계획** (1·2·3차 가격·손절 논지·익절 정책·게이트). **매수 신호 아님(R4).**
3. **돌파 open upside**: 고정 nearest-TP **RR hard 금지**(EntryGateProfile 선행). TP=trail/measured 표시.
4. **눌림 fixed target**: 다음 저항 RR·사다리 본진.
5. **3차**: 구조 레벨 실재 시에만(C4a 정합). 전 후보 풀세트 금지.
6. **SCREENER primary**: grant=() 이므로 시나리오는 **underlay primary playbook** 기하 + SCREENER 가족 오버라이드(논지 힌트). S5 라벨 정합과 동일 축.
7. **정직**: 레벨 부재 = honest-None / generic 표시-only(큐 skip) — 가짜 정밀 시나리오 금지.

---

## 2. ScenarioTemplate 스키마 (구현 계약)

```text
ScenarioTemplate
  template_id: str              # 예: T_SWING_BREAKOUT_OPEN
  family: OPEN_UPSIDE | FIXED_SUPPORT | RECLAIM | RETEST | REVERSAL | IMMEDIATE_SCALP | IMMEDIATE_CLOSE | GAP | EVENT | TREND
  # --- 1차 진입 ---
  entry1_source: trigger_chain | support_zone_hi | orb_high | vwap | prior_high | market  # market=IMMEDIATE
  entry1_offset: none | atr_frac | range_frac   # 공격성(돌파=레벨 정타·눌림=zone_hi)
  # --- 사다리 ---
  leg2_policy: off | range_mid | structure_2 | atr_k     # 휩쏘 방지 깊이
  leg3_policy: off | structure_only_k3                   # C4a
  # --- 손절 ---
  stop_source: StrategySpec.stop_source 정합
  stop_buffer_atr: 0.4 (기존 SSOT) · min_floor_atr: 1.0
  # --- 익절 ---
  target_policy: trail | nearest_resistance | measured_move | session_close | fixed_r
  target_r_hint: float | None   # 표시/관리 힌트 · hard gate 아님(돌파)
  # --- 게이트 (이미 EntryGateProfile + activation_required) ---
  entry_gate: open_upside | fixed_target
  activation: StrategySpec.activation_required 재사용
  # --- 수명 ---
  style_hint: DAY | SWING
  ttl: session | multi_day
```

**생산 함수(예정):**  
`resolve_scenario_template(scan_strategy, primary_playbook, style) → ScenarioTemplate`  
`build_trade_plan` / `place_dynamic_ladder` / `scenario_intake` 가 템플릿 파라미터 소비.

---

## 3. 템플릿 가족 표 (본진 12)

| ID | family | 대표 스캔/playbook | 1차 | 2차 | 3차 | 손절 | 익절 | 게이트 |
|---|---|---|---|---|---|---|---|---|
| **T01** | OPEN_UPSIDE | SWING_BREAKOUT · SEPA · MEGA* · THEME · 52W · SQUEEZE · SECTOR · LIMIT_UP | 저항/전고 **돌파 대기** (entry≥level) | 되돌림 시 레벨 재터치(range 안 0.4~0.5) | 구조 3rd only | resistance−buf (재이탈) | **trail** / measured 표시 · RR hard OFF | open_upside + level+rvol |
| **T02** | ORB | INTRADAY_ORB · (장중 스캔) | orb_high 돌파 | OR mid 되돌림 optional | off(단타) | orb_low | session trail / EOD | open_upside + orb_hold+rvol |
| **T03** | CHASE | INTRADAY_MOMENTUM_CHASE · DAY_SCALP underlay | prior_high 돌파 · 추격 cap 타이트 | **off 또는 얕은 1회** | off | prior_high−buf | 짧은 trail · time-stop | open_upside + vwap+rvol · dnc 강 |
| **T04** | RECLAIM | INTRADAY_VWAP_RECLAIM · CLOSE_BET 기하 | VWAP 재탈환 | VWAP−ε 2차 | off | vwap−buf | 다음 저항 or 1~1.5R | fixed_target + vwap_control |
| **T05** | SUPPORT | SWING_PULLBACK_BUY · SWING_QUALITY · SUPPLY · PEAD · MPL · SWING_TREND | 지지 zone_hi **대기** | zone 하단 방향 사다리 | 구조 시 | support_zone_lo | **nearest resistance · RR ON** | fixed_target + level_respect |
| **T06** | RETEST | INTRADAY_PULLBACK_RETEST | 돌파 후 리테스트 터치 | 더 깊은 지지 | off | support_zone_lo | 단기 저항 / 1R | fixed_target + retest latch(C1c) |
| **T07** | REVERSAL | VALUE_PULLBACK_BUY(CRR) · WYCKOFF_SPRING | 반전 확인 후 지지 | 확인봉 저점 방향 | off | support_zone_lo | 빠른 부분익절 1~1.5R | fixed_target + confirm |
| **T08** | IMMEDIATE_SCALP | SCREENER_DAY_SCALP | **현재가/시장가 성격** (시나리오 entry≈capture) | **off** | off | 타이트 intraday stop | time-stop · 작은 R | open_upside + spread/time |
| **T09** | IMMEDIATE_CLOSE | SCREENER_CLOSE_BET_WHIPLASH | 종가 규칙 충족 시 즉시 | off | off | 당일 저/support | **익일 시가 청산** 정책 | reclaim 축 · overnight |
| **T10** | GAP | EVENT_GAP_FILL | premarket_low/support 대기 | 얕은 2차 | off | support | 갭 상단 부분 | fixed + vwap_control |
| **T11** | EVENT | EVENT_CONTINUATION | 저항 돌파(촉매 신선) | 되돌림 optional | off | resistance | trail · catalyst TTL | open_upside + catalyst+rvol |
| **T12** | TREND | SWING_TREND_FOLLOW | 지지/surge_low 눌림 | 구조 2 | 구조 3 | support | runner 보존 tp 소량 | fixed · act 최소 |

---

## 4. 스캔 전략(15+11) → 템플릿 매핑

### 4-A. SCREENER 15 (primary 자주 · grant는 underlay)

| SCREENER | 템플릿 | 비고 |
|---|---|---|
| SWING_QUALITY | T05 | 우량 눌림 · underlay pullback grant 필수 |
| SEPA_STAGE2 | T01 | 돌파 대기 · underlay breakout |
| MEGA_MULTIDAY / _NEAR / _TEMPLATE_NEAR | T01 | 동일 가족 · NEAR는 chase cap 더 타이트 오버라이드 |
| PULLBACK_MOMENTUM_LEADER | T05 (T3 통발은 T07 경유) | MPL 지지 · falling-knife는 CRR |
| THEME_LEADER | T01 | 테마 동시 급등 → dnc/섹터 게이트 강조 |
| LIMIT_UP_IMMINENT | T01 + 상한가 NEAR 강 | 추격 금지 축 최우선 |
| DAY_SCALP_VOLATILITY | T08 | IMMEDIATE · 2차 off |
| CLOSE_BET_WHIPLASH | T09 | IMMEDIATE · 익일 청산 manage |
| SUPPLY_LEADER | T05 | 수급 매집 눌림 |
| SHORT_SQUEEZE_SETUP | T01 | 스퀴즈 돌파 |
| EARNINGS_SURPRISE_DRIFT | T05 | PEAD 완만 · 멀티데이 TTL |
| 52W_HIGH_LEADER | T01 | 신고가 · trail 기본 |
| SECTOR_ROTATION_LEADER | T01 | 섹터 리더 돌파 |

### 4-B. Playbook 11 (grant identity · 시나리오 기하 본체)

| playbook | 템플릿 | StrategySpec |
|---|---|---|
| SWING_BREAKOUT | T01 | S04 |
| INTRADAY_ORB | T02 | S01 |
| INTRADAY_MOMENTUM_CHASE | T03 | S05 |
| INTRADAY_VWAP_RECLAIM | T04 | S02 |
| SWING_PULLBACK_BUY | T05 | S03s |
| INTRADAY_PULLBACK_RETEST | T06 | S03d |
| VALUE_PULLBACK_BUY | T07 | S09 |
| WYCKOFF_SPRING | T07 | S10 |
| SWING_TREND_FOLLOW | T12 | S06 |
| EVENT_GAP_FILL | T10 | S07 |
| EVENT_CONTINUATION | T11 | S08 |

**해석 규칙:**  
`primary_scan = SCREENER_*` 이면 `template = map(SCREENER)` 이고 **좌표 앵커 playbook = select_primary_playbook(underlay)**  
`primary_scan = playbook` 이면 `template = map(playbook)`.

---

## 5. 좌표 산출 규칙 (템플릿 → 숫자)

| 필드 | OPEN_UPSIDE (T01~03,11) | FIXED_SUPPORT (T05~07,10,12) | IMMEDIATE (T08~09) |
|---|---|---|---|
| entry1 | trigger level (돌파 대기: 보통 ≥현재 or 레벨) | support_zone_hi / support | capture≈market |
| entry2 | (entry1−stop)×0.4~0.5 안 · 또는 레벨 리테스트 | 구조 2nd or range mid | **None** |
| entry3 | structure-only if exists | structure-only | None |
| stop | stop_source − 0.4ATR · min 1ATR · 단타=intraday pivot 우선 | zone_lo − buf | 타이트 intraday / 당일 저 |
| target | **None 허용(trail)** · measured optional 표시 | nearest resistance · RR 측정 | session/익일 정책 |
| stale level | entry1 ≪ price → 돌파 폐기 or RECLAIM/추격 재분류 | entry1 ≪ price = 정상 대기 | n/a |

**stale 돌파 게이트(필수 슬라이스):**  
`basis=breakout` ∧ `(price−entry1)/price > stale_break_pct`(prior e.g. 3~5% 단타 / 8~10% 스윙)  
→ 시나리오 skip 또는 template 강등(T04/T03) · **깊은 가짜 1차 대기 금지**.

---

## 6. 구현 슬라이스 (권고 순서)

| # | 슬라이스 | 산출 | 게이트 |
|---|---|---|---|
| **ST0** | 본 문서 잠금 + PLAN/BACKLOG 포인터 | 설계 SSOT | ✅ |
| **ST1** | `scenario_template.py` + `resolve_scenario_template` + 전 playbook/SCREENER 매핑 표 TDD | 순수 매핑 | ✅ 전 키 import 가드 |
| **ST2** | `build_trade_plan` target_policy 소비 (stop_source 는 e3a2e5a 선행) | 돌파 trail · 눌림 nearest | ✅ |
| **ST3** | intake leg2_policy / range_frac (leg3 structure_only 는 place_dynamic_ladder 기존) | IMMEDIATE 2차 off | ✅ partial |
| **ST4** | stale breakout 폐기 (`gap=stale_breakout`) | 단타5%/스윙10% · 좌표 전 None | ✅ |
| **ST5** | SCREENER 오버라이드(MEGA_NEAR chase 1.5%·LIMIT_UP stale/near 등) | watcher+stale 소비 | ✅ |
| **ST6** | `scenario_template_id` 스키마·writer·surface export | 표시 provenance | ✅ |

**비범위(이 설계 문서):** manage 21결정 동적화 · 신규 스캔 엔진 추가 · 라이브 점화.

---

## 7. 잔여 위험 → 닫는 법

| 위험 | 닫는 메커니즘 | 귀속 |
|---|---|---|
| SCREENER-only 후보 시나리오 착각 | grant 없으면 큐 skip 유지 · 표시에 template “underlay 필요” | G4/G10 |
| 템플릿 과분화(26풀세트) | family 12 + override만 | §1 |
| 돌파 trail 후 manage 미연동 | target None = trail_mode manage 힌트 배선 | manage plan |
| cross-model 부재 | order-path 슬라이스 시 Grok 예약 | internal_review §8 |

---

## 8. owner 확인 질문 (구현 전)

1. 시나리오 템플릿 단위를 **가족 12(권고)** 로 갈지, SCREENER 15를 전부 개별 풀스펙으로 갈지.  
2. IMMEDIATE(DAY_SCALP/CLOSE_BET) 2차 **완전 off** 확정 여부.  
3. stale 돌파 임계 prior(단타/스윙 %) owner 선호.

확인 후 ST1 구현 착수.
