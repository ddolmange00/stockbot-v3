# flow/03/plan/01 — BEAR_ACCUMULATION playbook 이론 설계

> 작성: 2026-06-20 · 트랙: flow/03 market_context → regime-conditioned 진입전략 전환
> 입력: `flow/03/research/{bear_bear_market_buying, bear_multi_tf_support, bear_quality_in_decline, bear_scale_in_support}.md` (4종 종합)
> 상위 결정: `flow/03/plan/00_layer_design.md` §★대표님 결정 Q3 — "하락장 = 장기 지지선에서 우량주 담을 기회.
> composite_regime(하락장)은 차단이 아니라 **regime-conditioned 진입 전략 전환 트리거**".
> 정합: 메모리 VALUE_PULLBACK 아키타입([[project-trader-audit-20260608]]·[[feedback-shadow-first-weighting-20260614]]).
>
> 규율: 원칙 A(식별자·임계값 전부 실코드 grep 확정 — 본 설계 식별자는 §7 매핑표가 출처)·prior-first(이론 prior→shadow 조정·
> 손추측 가중 금지·family={} 분리생산)·architecture.md(물타기 금지·SL 확대 금지). **본 문서는 이론 설계서다. 코드는 한 줄도 안 쓴다.**

---

## ★ 핵심 사실 (설계를 가르는 grep 확정 — 추정 금지)

설계 전체를 가르는 단 하나의 사실: **이 playbook의 ~80%는 이미 V3에 존재한다.** 신규는 (a) 진입전략 전환을 켜는
regime trigger 1개 + (b) 긴 TF 지지구간 confluence를 stamp하는 producer 배선 + (c) regime-conditioned 사이저 1개다.
나머지(우량 필터·반전확정·anti-martingale 분할·ATR 손절·지지 zone·주봉 MTF)는 전부 grep으로 실재 확인됨(§7 매핑표).

**가장 중요한 grep 결과 3건:**

1. **`composite_regime` 라벨은 아직 없다** (grep: `class MarketContext` → common/contracts 0건). `00_layer_design.md`가
   설계한 `MarketContext.composite_regime`(bull|bear|range|high_vol|panic, **gate 아닌 LABEL**)은 미구현이다. →
   **본 playbook은 그 라벨의 downstream 소비자**다. 즉 BEAR_ACCUMULATION은 `00_layer_design` MarketContext가 켜질 때
   비로소 자동 trigger되며, 그전까지는 **항상-ON soft cohort**(regime 무관 측정)로 산다(§2 dual-mode).

2. **`SWING_PULLBACK_BUY`는 이미 canonical playbook이다** (`candidate_schema.py:50` PLAYBOOK_ORDER 확인). 풀백·지지
   되돌림 매수의 진입 토큰·watcher `_PLAYBOOK_SPEC`(돌파/VWAP리클레임/풀백 3축, `tranche_plan.py:84` PULLBACK_LIMIT
   semantics)·L1/L2 resting-LIMIT order-path가 전부 배선돼 있다. → **신규 진입 토큰을 만들 필요가 없다.** BEAR_ACCUMULATION은
   `SWING_PULLBACK_BUY`를 **긴 TF zone + regime-conditioned 사이징으로 특수화**하는 것이지 새 playbook enum이 아니다.

3. **`quality_reversal_cohort.py`가 VALUE_PULLBACK thesis 그 자체다** (실코드: VALUE_PULLBACK_COHORT / QUALITY_DIP_ONLY /
   REVERSAL_ONLY 3층). 우량(Piotroski STRONG ∧ disclosure 평가됨 ∧ block 아님) ∧ 반전확정의 forward edge를 이미 측정 중.
   → 우량 필터(④)는 **신규 구현 0**. 이 cohort 축을 그대로 소비한다.

> 함의: 이 설계의 진짜 신규 표면은 **3개**다 — ① regime trigger 배선(00_layer MarketContext 소비) ② 긴 TF(4H/1H)
> 지지 confluence producer(데이터-게이트) ③ regime-conditioned tranche 사이저(order-path, attended). 나머지는 조립이다.

---

## ① playbook 구조

### 1.1 정의 — 5중 교집합 (단일 조건은 전부 실패)

`bear_quality_in_decline.md`의 핵심 결론: "하락장이라 산다"는 정의는 파산경로다. 단일 조건은 각각 고유 실패모드를 갖는다
(가치함정 / 칼날 / 지지이탈 / 펀더무시 / 마틴게일). **교집합이 alpha**다. BEAR_ACCUMULATION = 다음 5축의 AND:

```text
BEAR_ACCUMULATE (= regime-conditioned 특수화된 SWING_PULLBACK_BUY)
  ① QUALITY      : 우량 survivor (Piotroski STRONG ∧ disclosure 평가·non-block)   ← quality_reversal_cohort 재사용
  ② DISCOUNT     : 낙폭과대 (52w 고점대비 −15~−40%, oversold RSI14<35 ∧ MA200 위 OR HTF major support 근접)
  ③ MAJOR SUPPORT: 긴 TF 지지구간 (주봉/일봉/4H/1H zone confluence ≥2 겹침)      ← ★신규 HTF producer + level_confluence
  ④ CONFIRMED HOLD: falling-knife 회피 (reclaim/dry-up→expansion/반전봉, 터치 ≠ 진입)  ← reversal_confirmation 재사용
  ⑤ CAPPED TRANCHE: anti-martingale 1·2·3차 (1R 고정·stop 불변·plan_stop 관통 시 reap)  ← tranche_plan 재사용
```

각 축은 **독립 sub-state로 분리 생산**(family={}, 원칙 G). hard-gate는 "거래소가 거래불가를 선언한 4종"(CB/사이드카/
market-closed/data-fail, `00_layer_design §0.2`)만. 나머지는 전부 soft + cohort 축 → regime별·board별 forward edge 측정.

### 1.2 playbook이 산출하는 것 — candidate 계약 위 stamp (trade-inert)

BEAR_ACCUMULATE는 **새 스키마 필드를 거의 안 만든다.** 기존 계약 위에 stamp한다:

| 계약 필드 (실재) | BEAR_ACCUMULATE가 채우는 값 | 근거 |
|---|---|---|
| `allowed_playbooks` | `SWING_PULLBACK_BUY` (canonical, 신규 토큰 0) | candidate_schema:50 |
| `activation_required` | `level_respect` (canonical activation cond) | candidate_schema:62 |
| `scenario_basis` | `pullback_zone` (SCENARIO_BASES 실재) | candidate_schema:142 |
| `scenario_entry/stop/target/rr` | HTF zone 기반 진입 geometry (thesis_classifier.derive_scenario 경유) | [[project-trade-scenario-layer-20260615]] |
| `key_levels.support_zone_lo/hi` | 긴 TF confluence zone (★HTF producer 출력) | level_confluence 패턴 |
| `engine_votes` (cohort 태그) | `VALUE_PULLBACK_COHORT` 등 3층 + (신규) HTF zone strength 태그 | quality_reversal_cohort 재사용 |

> 핵심: **진입 토큰·activation·scenario는 전부 기존 어휘를 쓴다.** BEAR_ACCUMULATE의 신규성은 (a) 어느 환경에서 이
> 풀백 진입의 가중·사이즈가 **상대적으로 커지고**(regime §2) (b) 지지 zone을 **얼마나 긴 TF에서** 잡고(§3) (c) regime에서
> 사이즈를 **얼마나 줄이고**(§5) (d) 우량을 **AND로 강제**(§4)하는 정책 레이어다.
>
> ⚠️ **HTF zone producer는 trade-inert가 아니다 (Codex MAJOR / CX-5 firewall).** `support_zone_lo/hi`는 단순 태그가
> 아니라 **진입 권한 표면**이다 — `watcher._support_zone_override`(`watcher.py:179`, 진입 zone geometry)와
> `conditions.py:226` `level_respect`(activation gate)가 직접 소비한다. `family_scores={}`만으로는 trade-inert가 *아님*을
> `test_entry_authority_firewall.py`(CX-5)가 못박는다. → **HTF zone을 support_zone_lo/hi에 stamp하면 그 즉시
> 실진입 geometry가 바뀐다.** 따라서 1차(측정) 단계에서는 HTF zone을 **별도 측정 전용 필드/cohort 태그로만** 산출하고
> (예: engine_vote `HTF_SUPPORT_ZONE_NEAR`), **기존 support_zone_lo/hi 직결은 forward edge 통과 후 order-path 단계에서만**
> 연결한다(§부록 1단계 vs 3단계 분리). 여기에 look-ahead가 섞이면 "측정 전 태그"가 아니라 "미검증 HTF zone 기반 실진입"으로
> 즉시 변질된다(= 최고 잔여위험, §8 말미).

---

## ② regime trigger — market_context의 어느 신호가 하락장 playbook을 켜나

### 2.1 trigger 소스 = `00_layer_design` MarketContext.composite_regime (★ 아직 미구현)

`00_layer_design.md §1.1`: `composite_regime: bull | bear | range | high_vol | panic`(후처리 **LABEL only, gate 아님**).

> ⚠️ **regime은 ON/OFF 불리언 게이트가 아니다 (Codex CRITICAL — 정정).** 초안의 `bear_accumulate_active := composite_regime
> ∈ {...} AND trend_state ∈ {...}` 불리언 ON 조건은 **regime hard-gate 재도입**이며 `test_shadow_default.py:3`·
> `activation_policy.py:18`(kospi_trend_ok 영구제거 CI 가드)와 직접 충돌한다. → **BEAR_ACCUMULATE는 모든 regime에서
> 항상 켜져 있고**, composite_regime은 **진입을 차단하지 않고 (a) 04 ranking soft delta(우선순위)와 (b) §5 사이즈
> multiplier만 조절**하는 *연속 스칼라*다. "bear playbook이 켜진다"는 표현은 "bear에서 풀백 진입의 *가중·사이즈가
> 상대적으로 커진다*"의 줄임이지 다른 regime에서 진입이 막힌다는 뜻이 아니다.

regime이 조절하는 두 연속량(불리언 게이트 아님):

```text
priority_delta(board, regime)  → 04 ranking soft +δ   (bear/range → SWING_PULLBACK_BUY 후보 +δ / bull → SWING_BREAKOUT +δ)
size_mult(board, regime)       → §5 tranche R 배수      (bull/range 1.0 / bear 0.5 / panic 0.25 — 차단 아닌 축소)
# 단 하나의 hard 차단: MarketContext.hard_block(거래소 객관 4종 CB/사이드카/market-closed/data-fail, §0.2)뿐.
```

- **bull**이면 BEAR_ACCUMULATE는 **꺼지는 게 아니라 가중이 낮아진다**(상승장은 돌파/모멘텀 playbook이 우위). 정확히는
  composite_regime이 진입을 *차단*하지 않고 **진입 전략 우선순위를 전환**한다(대표님 Q3): bull→SWING_BREAKOUT 우대,
  bear/range→SWING_PULLBACK_BUY(=BEAR_ACCUMULATE) 우대. 이 "우대"는 04 ranking soft delta(§5 사이징과 별개)다.
- **panic**(VKOSPI+RV+breadth 2+ 동시, `00_layer_design §0.2`)은 **차단 아님**(대표님 Q3 확정). 단 사이즈를 가장 강하게
  축소(§5 0.25R)하고 ⑤ confirmed-HOLD를 ≥2 confirm으로 강제. = "패닉일수록 더 신중히 줍되 손 떼지 않음".

### 2.2 board 분리 (KOSPI / KOSDAQ)

`00_layer_design §0.3`·`bear_quality_in_decline.md`: KOSDAQ 변동성 1.3~2.0배·소형주 꼬리위험. → composite_regime·사이징을
**board별 분리**. KOSDAQ BEAR_ACCUMULATE는 tranche 축소·유동성 floor 엄격·confirm 버퍼 확대(§6). ⚠️ **선결 = candidate에
board 필드**(`00_layer_design Q4` 대표님 채택: board 필드 추가). board 매핑 없으면 1차는 KR 1세트(전시장 동일 regime).

### 2.3 trigger의 dual-mode (★ MarketContext 미구현 기간 대응)

composite_regime이 아직 없으므로(§★핵심사실 1), BEAR_ACCUMULATE는 **2-모드**로 산다:

- **Mode A (지금, MarketContext 전)**: regime trigger 없이 **항상-ON soft cohort**. 우량∧긴TF지지∧반전확정 후보를
  `VALUE_PULLBACK_COHORT` 등으로 태그만 하고 forward edge 측정(원칙 G). regime 가중·사이징 전환 없음. = 현 V3 상태의 확장.
- **Mode B (MarketContext 켜진 후)**: composite_regime을 read → §2.1 trigger로 ranking soft delta + §5 regime 사이징 활성.
  이때 Mode A에서 쌓인 cohort forward edge로 weight prior를 보정한다(prior-first).

> 이 dual-mode가 **의존성 순서를 정직하게** 만든다: BEAR_ACCUMULATE는 MarketContext를 *블록*하지 않고, MarketContext가
> 켜지면 자동 격상된다. Mode A 데이터가 Mode B 가중의 prior가 된다([[feedback-shadow-first-weighting-20260614]] 섀도우-first).

---

## ③ entry logic — 긴 TF 지지구간 식별 + 진입 타이밍

### 3.1 지지는 선이 아니라 zone — 긴 TF confluence

`bear_multi_tf_support.md`·`bear_scale_in_support.md` 만장일치: 지지선 한 점 fit = 과적합 실패모드. zone(폭) + multi-TF
confluence로. **상위 TF(주/일)가 zone을 정의, 하위 TF(4H/1H/일봉 종가)가 트리거.**

```text
support_zone = cluster of {weekly swing-low, daily swing-low, 4H zone, 1H zone, below-price VAP node*, 구저항→지지}
  *★ overhead_supply.py는 현재가 "위" 매물대 전용 → 아래쪽 VAP support node는 신규 producer(VAP 기법만 재사용, §7 정정)
  zone 반폭 = max(1.0×ATR14, 1.5~3%)           # bear_*.md numeric 수렴
  confluence = ≥2 TF 겹침 (단일 TF = WATCH, ≥2 = ARMED)
  긴 TF 우위: weekly/일봉 zone이 4H/1H보다 가중 높음 (긴 TF가 "장기 지지"의 본체 — 대표님 방향)
```

- **즉시 가능**(데이터 보유): 일봉 + 주봉 zone. `weekly_bars.aggregate_weekly`(완료봉-only, look-ahead-safe)로 주봉 집계 →
  `level_confluence.compute_level_confluence`로 일봉·주봉 support 좌표 클러스터링 → `nearest_support_zone`.
- **★ 데이터-게이트**(4H/1H): `kis_intraday_provider.get_intraday_bars` = **당일 1분봉만** 반환(grep: `bear_multi_tf_support.md`
  파일:94-99 확인). 수주치 4H/1H zone 불가 → **분봉 멀티데이 히스토리 저장층이 신규 인프라**(별 트랙). 1차는 일봉/주봉으로 시작.
- **한국 세션 정정**(`bear_multi_tf_support.md §method7`): 정규장 390분 → 미국식 4H(=1.6봉) 무의미. **session_half**
  (09:00–13:00 / 13:00–15:30)로 재정의하거나 일/주봉 구조축 + 1H 전술. `common/market_data/market_session.py`가 세션 SSOT.

### 3.2 진입 타이밍 — 터치가 아니라 "확인" 후 (falling-knife 회피의 본체)

`bear_bear_market_buying.md`·`bear_quality_in_decline.md`: **지지 터치 매수 = 칼날 구간.** 진입은 reclaim·divergence·
dry-up→expansion·반전봉 등 confirmation 후. hold/broken/reclaim 3-상태기로 정직 표기(`bear_multi_tf_support.md §method4`):

```text
hold    : 종가 >= zone_lo − hold_buffer  AND  close_position >= 0.45     # zone 사수 중
broken  : N_break 연속 종가 < zone_lo − break_buffer (일봉2/1H3/주봉1)   # 무효화 → reap
reclaim : 직전 종가 < zone_lo  AND  현 종가 > zone_mid  AND  vol >= 1.2x  # 이탈 후 회복 = 진입 트리거
```

- **인트라바 꼬리는 깨짐 아님** — 단 ★**트레이더에는 종가가 없다**(Codex MAJOR 정정): `PriceSnapshot`은 장중가만,
  종가는 장중 미확정. `invalidation.py:13,71`의 `*_break_close`는 **장중가 근사**(`price < level·(1−buffer)`, `SEM_INTRADAY_APPROX`)로
  평가하고 그 semantics를 정직 표기한다([[project-trading-logic-layer-20260614]] S2-a — "종가 정직화"는 *어휘를 intraday로
  정직 표기*했다는 뜻이지 실제 종가 비교가 아님). → HOLD/BROKEN 판정도 트레이더 측은 **장중가 근사**임을 명시해야 하고,
  진짜 일봉 종가 무효화는 **스캐너 측(완료 일봉)에서만** 가능하다(둘의 semantics를 섞으면 안 됨).
- **B-국면 강제**(200DMA 아래): ≥2 confirm + 사이즈 0.25~0.5R(§5). A-국면(200DMA 위)은 문서화된 edge라 1 confirm 허용.
- **재사용**: `reversal_confirmation.compute_reversal_signal`(반등봉 + 항복거래량 capitulation_vrat≥2.0)·`volume_dryup.detect_volume_dryup`
  (retest dry-up)·`oversold`(RSI14<35 ∧ MA200 위 falling-knife 필터)·`tail_reversion`(패닉 항복 흡수). 전부 실재(§7).

---

## ④ quality filter — 우량주 선별

### 4.1 우량 = 측정가능 펀더멘털 (브랜드·재벌 ≠ 자동우량)

`bear_quality_in_decline.md`·`bear_scale_in_support.md`: P/B<1 단독 = Korea discount(KOSPI ~2/3가 PBR<1)로 흔함 → 매수신호
아님. 우량 floor = Piotroski + going-concern. **신규 구현 0 — `quality_reversal_cohort.py`가 이미 그 정의다:**

```text
is_quality := FUND_QUALITY_STRONG  AND  disclosure_evaluated  AND  NOT DISCLOSURE_BLOCK_RISK
   (= Piotroski 상위 ∧ DART 공시 평가됨 ∧ 상폐/횡령 차단공시 없음 — quality_reversal_cohort.py:60 실코드)
```

3층 cohort(VALUE_PULLBACK_COHORT=우량∧반전 / QUALITY_DIP_ONLY=우량∧미반전 / REVERSAL_ONLY=비우량∧반전)로 **"우량 필터가
reversal 진입에 edge를 더하는가"를 forward로 측정** 중. BEAR_ACCUMULATE는 이 cohort를 ④ 축으로 그대로 소비.

### 4.2 갭 — 재무 생존지표 (Altman Z·이자보상배율·net debt/EBITDA)

`bear_quality_in_decline.md §method3` grep 실측: Altman/Ohlson/Beneish/interest_coverage = **V3 부재 = 핵심 갭**. 단
`FundamentalsSnapshot`(piotroski.py) 기존 필드(debt_ratio·current_ratio·total_assets·sales·gross_margin)로 Altman-style·
coverage proxy 산출 가능. → **별 슬라이스**(우량 floor 강화). 1차는 Piotroski + DART로 충분(가치함정 1차 방어).

### 4.3 "우량주 시점성" 함정 (@KyleKim84: 1990 시총상위 소멸)

`bear_quality_in_decline.md` risk: 과거우량 ≠ 현재우량. → **분기 재산출·family={} soft cohort·영구가중 금지.** quality는
대부분 soft ranked. peak-earnings 함정(반도체/화학 사이클 고점이 quality 위장)·accrual 함정도 prior-first(이론 prior→shadow forward 보정).

---

## ⑤ scale-in — 1·2차 분할 (anti-martingale, 물타기 아님)

### 5.1 tranche_plan.py 재사용 — 신규 작성 0 (구조 보장 확인)

`bear_scale_in_support.md §design`: tranche_plan.py가 anti-martingale 불변식을 `__post_init__`으로 **이미 구조 강제**
(grep 확인):

```text
TranchePlan.__post_init__ (tranche_plan.py:183 실코드) — 구조 불변식 강제:
  - 가격 strict 내림차순 ∧ 수량 NON-INCREASING (q1 >= q2 >= q3)   # __post_init__이 reject (:219-224)
  - 단일 plan_stop, 모든 tranche 아래 (plan_stop < prices[-1])     # :213-216 단일 공유 스톱
  - plan_stop 관통 시 PLAN_INVALIDATED → limit_reaper가 잔여 reap   # limit_reaper.py:47

build_tranche_plan (tranche_plan.py:272 실코드) — 1R 예산 상한 강제(★ __post_init__ 아님):
  - Σ per-tranche risk ≤ total_risk_budget_krw  AND  Σ notional ≤ equity×max_position_pct
    를 단일 base scalar로 동시 바인딩 (:60-66). total_risk_krw()는 audit용 합계지 상한 검증 아님.
```

> ★ **1R 보장의 출처 정정 (Codex MAJOR):** `TranchePlan` dataclass를 **직접 생성**하면 1R 상한이 없다 — 1R은
> `build_tranche_plan` 플래너의 base sizing에서만 보장된다(:66). → BEAR_ACCUMULATE는 **반드시 `build_tranche_plan`을
> 경유**해 plan을 만들어야 하며, raw `TranchePlan(...)` 직접 구성 경로를 열면 안 된다(order-path 가드 대상, §8).

→ KR 리테일 관행 30/50/20·1:2:7(중간/하단 최대 = martingale)을 **구조적으로 reject**. 이게 안전강화이자 KR 관행과의
의도된 충돌(설계에 명시). **물타기 ≠ anti-martingale 분할**의 구분이 생명선(architecture.md "손실 중 물타기 금지").

### 5.2 BEAR_ACCUMULATE tranche 배분 + regime 사이저 (★신규 = order-path)

```text
tranche 배분 (bear_*.md 수렴):  50/30/20 (보수) 또는 40/30/30 (균형) — non-increasing 강제
  1차 = major 지지 zone reclaim 후 (≤33~50% 계획risk)
  2차 = 더 깊은 지지 + 펀더 불변 OR higher-low 후
  3차 = reclaim/강세 확인 후
plan_stop = zone_lo − max(0.75~1.25×ATR14, 1.5%, 3틱)   # KOSDAQ 1.0ATR/2.5%/5틱 (넓은 버퍼)

regime_size_mult (★신규 사이저, composite_regime 입력):
  bull/range    : 1.0R    (정상)
  bear          : 0.5R    (절반 — 차단 아닌 축소, bear_scale_in_support §method5)
  panic         : 0.25R   (최소 — 손 떼지 않되 가장 신중)
  + size_mult = clamp(0.04 / zone_width_pct, 0.25, 1.0)   # zone 넓으면 사이즈↓ (bear_multi_tf §numeric)
```

이 사이저는 **regime을 hard block이 아니라 risk scaler로** 쓴다(대표님 "하락장 차단 아님" 정량화). `risk_engine.py:423`의
현 `market_regime_bearish` → `REGIME_WEAK` soft penalty와 정합(게이트 아님). order-path라 **attended + Codex /codex-safety
비타협**(§8 risk).

---

## ⑥ risk — falling knife / 지지 깨짐 / 손절

| 위험 | 방어 (실재 모듈) | 임계 (bear_*.md 수렴, forward 측정 후 보정) |
|---|---|---|
| **falling knife** | reversal_confirmation + ≥1 confirm (B-국면 ≥2) + 하락속도 gating(갭) | confirm 부재 시 진입 금지 (터치 ≠ 진입) |
| **지지 깨짐(무효화)** | hold/broken/reclaim 상태기 + limit_reaper PLAN_INVALIDATED | 일봉 종가 < zone_lo − buffer 2연속 OR 주봉 종가 하회 |
| **손절** | chandelier(common/quant, ATR stop, look-ahead-safe 청산 sim) | zone_lo − 0.75~1.25×ATR14; SL 확대 절대 금지(architecture.md) |
| **value trap** | quality_reversal_cohort 우량 floor + DART block 공시 hard 제외 | P/B 단독 금지·catalyst 동반 |
| **마틴게일 잠식** | tranche_plan 1R 고정·stop 불변·무효화 reap | 가설무효(지지이탈) 시 추매 금지·즉시 손절 |
| **VI/하한가/관리종목** | hard risk flag (limit_up.py 대칭·DART) | VI=안전신호 아님→cooldown·재호가; ±30% 하한가 print=거짓 zone 제외 |
| **time-stop** | 미reclaim 시 청산/타이트닝 (신규 — order-path) | 5~10 세션 미reclaim → exit |
| **KOSDAQ 소형주 꼬리** | tranche 축소·유동성 floor·confirm 버퍼 확대 | 일평균 거래대금 > 50~100억 floor |

- **무효화 = 진입 전 게이트** + reclaim 요구. `bear_scale_in_support §method4`: real breakdown(2연속 종가 하회 OR 주봉종가
  하회 OR 2x volume+reclaim無) vs false break(종가 zone 복귀·lower low無·거부) 구분. order-path veto는 [[project-trading-logic-layer-20260614]]
  S2-d invalidation veto(`if inval.invalidated: return EntrySubmissionRow(no_submit, reason=invalidated_veto)`) 패턴 재사용.
- **하한가 미체결 / gap 무효화 건너뜀** = KR 실현 칼날위험(`bear_bear_market_buying §risk`). gap 무효화 시 시장가 청산
  fallback 설계 필요(★열린질문 Q5).

---

## ⑦ 기존 V3 재사용 매핑표 (원칙 A — 식별자 출처)

> 본 설계의 모든 모듈명·클래스·함수·임계값의 1차 출처. grep으로 실재 확인(파일경로 절대). **신규 구현은 ★ 3개뿐.**

| 축 | 재사용 모듈 (실재·grep 확인) | 핵심 식별자 | 상태 |
|---|---|---|---|
| ① 우량 | `v3_discord/scanner/quality_reversal_cohort.py` | VALUE_PULLBACK_COHORT/QUALITY_DIP_ONLY/REVERSAL_ONLY, is_quality | ✅ 재사용 |
| ① 우량 | `v3_discord/scanner/piotroski.py` | FundamentalsSnapshot, F-score | ✅ 재사용 |
| ① 우량 | `v3_discord/scanner/signal_enrichment/fundamentals.py` (DISCLOSURE_BLOCK_RISK 정의·emit) · `dart_disclosure.py`(block_entry 평가) · `sue_pead.py` | DISCLOSURE_BLOCK_RISK, SUE | ✅ 재사용 (★path 정정) |
| ② 낙폭 | `v3_discord/scanner/specialists/oversold.py` | RSI14 + MA200 falling-knife 필터 | ✅ 재사용 |
| ② 낙폭 | `v3_discord/scanner/specialists/pullback.py` | 52w 고점대비 5~10%, MA50/200 | ✅ 재사용 |
| ② 낙폭 | `v3_discord/scanner/specialists/tail_reversion.py` | 패닉 항복 흡수, 52w저점 위 | ✅ 재사용 |
| ③ 지지 zone | `v3_discord/scanner/level_confluence.py` | ConfluenceZone, nearest_support_zone, ATR-비례 클러스터 | ✅ 재사용 |
| ③ 긴 TF | `v3_discord/scanner/weekly_bars.py` | aggregate_weekly(완료봉-only), MtfResult | ✅ 재사용 (주봉) |
| ③ 매물대 | `v3_discord/scanner/specialists/overhead_supply.py` | imputed VAP — ★**현재가 위 매물대 전용**(아래쪽 support는 미구현) | ⚠️ 신규 producer 필요 |
| ③ 트렌드 | `v3_discord/scanner/specialists/trend_state.py` | UPTREND/DOWNTREND/SIDEWAYS, MA50/200 | ✅ 재사용 |
| ④ 확인 | `v3_discord/scanner/specialists/reversal_confirmation.py` | capitulation_vrat≥2.0, 반등봉 | ✅ 재사용 |
| ④ 확인 | `v3_discord/scanner/specialists/volume_dryup.py` | detect_volume_dryup (retest dry-up) | ✅ 재사용 |
| ⑤ 분할 | `v3_trader/entry/tranche_plan.py` | TranchePlan(anti-martingale·1R·plan_stop), build_tranche_plan | ✅ 재사용 |
| ⑤ reap | `v3_trader/entry/limit_reaper.py` | PLAN_INVALIDATED, STALE_TIMEOUT | ✅ 재사용 |
| ⑤ 진입 | `v3_trader/entry/entry_decider.py` | PULLBACK_LIMIT → ENTER_LIMIT_PULLBACK (L1/L2) | ✅ 재사용 |
| ⑥ 손절 | `common/quant/chandelier.py` | ATR stop, look-ahead-safe | ✅ 재사용 |
| ⑥ 무효화 | `v3_trader/watch/invalidation.py` | *_break_close = ★**장중가 근사**(SEM_INTRADAY_APPROX, 종가 아님), S2-d veto | ✅ 재사용 |
| 토큰 | `common/contracts/candidate_schema.py` | SWING_PULLBACK_BUY, level_respect, pullback_zone | ✅ 재사용 (신규 토큰 0) |
| **regime** | `flow/03/plan/00_layer_design.md` MarketContext | **composite_regime, BoardContext** | ★ **신규 (미구현·선결)** |
| **긴 TF zone** | 4H/1H zone producer + 분봉 멀티데이 히스토리 | (없음) | ★ **신규 (데이터-게이트)** |
| **regime 사이저** | regime_size_mult (composite_regime → tranche R) | (없음) | ★ **신규 (order-path·attended)** |

---

## ⑧ 열린 질문 (대표님 결정 필요)

**Q1. 진입 토큰 — 기존 `SWING_PULLBACK_BUY` 특수화 vs 신규 `VALUE_PULLBACK_BUY` 토큰.**
권고 = **기존 `SWING_PULLBACK_BUY` 재사용**(신규 enum 0, watcher/L1/L2 배선 그대로). `quality_reversal_cohort.py:20`이 "진입
토큰(VALUE_PULLBACK_BUY)은 S7b(게이트, 측정 후)"를 예고했으나, **측정 전 신규 토큰 = dangling**(원칙 D). BEAR_ACCUMULATE는
cohort 태그 + regime 사이징으로 시작하고, 신규 토큰은 forward edge 통과 후 검토. **대표님 확인: 이 해석이 맞나?**

**Q2. dual-mode 우선순위 — Mode A(항상-ON cohort)를 지금 켤지, MarketContext(§2) 완성을 기다릴지.**
권고 = **Mode A 즉시**(quality∧긴TF지지∧반전을 **별도 측정 전용 cohort 태그/필드로만** 산출 — ★ `support_zone_lo/hi`
직결 금지[CX-5 authority surface], family={}, 측정만). MarketContext는 `00_layer_design`의 별
트랙이므로, BEAR_ACCUMULATE를 그 완성에 묶으면 데이터 누적이 늦어진다. Mode A 데이터가 Mode B 가중의 prior가 된다
([[feedback-shadow-first-weighting-20260614]]). **대표님: Mode A를 지금 켜고 측정 시작할지?**

**Q3. 긴 TF의 범위 — 1차를 어디까지.** 4H/1H는 분봉 멀티데이 히스토리 부재로 **데이터-게이트**(§3.1, grep 확인). 권고 =
**1차는 일봉+주봉 zone**(즉시 가능·look-ahead-safe), 4H/1H는 분봉 저장층 인프라(별 트랙) 후. 대표님 thesis가 "긴 4H/1H TF"를
명시했으나 데이터가 없다(원칙 A — 추정 생성 금지). **대표님: 일봉/주봉으로 시작 후 4H/1H 인프라를 별 트랙으로 미룰지?**

**Q4. regime 사이저 R-multiplier 초기값.** bear=0.5R / panic=0.25R(§5)은 `bear_scale_in_support.md` synthesis prior(KR
forward 미검증). config 출발점으로 켜되(섀도우-first), forward edge로 보정(원칙 G). **대표님이 초기 R 값을 지정할지, 아니면
보수값(bear 0.5/panic 0.25)으로 자동 시작 후 측정 튜닝할지?**

**Q5. gap 무효화 / 하한가 미체결 fallback.** ±30% 하한가 근처 손절 미체결·gap이 plan_stop을 건너뜀 = KR 실현 칼날위험
(§6). 권고 = plan_stop gap-through 시 **시장가 청산 fallback**(order-path). 단 이건 진입이 아니라 청산 경로라 EXIT 불변식
([[project-trading-logic-layer-20260614]] "EXIT 무접촉")과 정합 확인 필요. **대표님: gap 청산 fallback을 이 트랙에 넣을지,
별도 order-path 슬라이스로 분리할지?**

**Q6. 재무 생존지표(Altman Z·이자보상배율) 신규 구현 — 이 트랙 vs 별 트랙.** §4.2 grep: V3 부재(핵심 갭). 1차는 Piotroski+
DART로 충분(권고)하나, 가치함정 2차 방어로 Altman-style proxy(FundamentalsSnapshot 기존필드)가 가치. **대표님: 우량 floor
강화(Altman/coverage)를 BEAR_ACCUMULATE에 포함할지 별 슬라이스로 미룰지?**

**Q7. board 분리 선결.** §2.2 — candidate board(KOSPI/KOSDAQ) 필드는 `00_layer_design Q4`에서 대표님이 "board 필드 추가"
채택. BEAR_ACCUMULATE board별 사이징은 그 매핑(pykrx `get_market_ticker_list`)에 의존. 현 `CandidateItem`에는 board
필드가 **없고**(`candidate_schema.py:229`), `market="KR"`이 KOSPI/KOSDAQ 통합이다(Codex 확인). 또한 board별 context 한쪽
실패 시 처리 정책 필요(기존 sector provider는 한쪽 실패 시 전체 omit, `live_providers.py:133`). **1차는 KR 1세트로
시작하고 board 분리는 board 매핑 완성 후 활성할지(권고), 아니면 board 선결을 이 트랙 범위에 넣을지?**

---

## 부록 — 구현 순서 (원칙 G·섀도우-first, 봇 off 유지)

> 전부 family={} 분리생산 → forward 측정 → 측정 통과(DSR/PBO/≥2 disjoint cohort) 후에만 가중. 측정 전 hard-gate/켜기 금지.

**1단계 (scanner-side, 자급 검수 — deep-review + ollama narrow):**
1. 긴 TF support zone producer: `weekly_bars.aggregate_weekly` → `level_confluence` 일봉+주봉 클러스터 → `support_zone_lo/hi`
   stamp. 긴 TF 우위 가중. look-ahead-safe(완료봉-only) 핀. (Q3 일봉/주봉 한정)
2. BEAR_ACCUMULATE cohort 태그: quality_reversal_cohort(④) ∧ HTF zone 근접(③) ∧ reversal_confirmation(④) 교집합을
   engine_vote 태그로 (family={}·trade-inert). = Mode A 항상-ON 측정(Q2).
3. hold/broken/reclaim 상태기(순수 함수, scanner-side 측정 라벨). invalidation.py 정합.

**2단계 (측정, 데이터 누적 후):**
4. cohort forward edge stratify(VALUE_PULLBACK_COHORT vs REVERSAL_ONLY·regime별·board별). MarketContext composite_regime
   stratify 축(§2 Mode B 준비).

**3단계 (order-path, ★attended + Codex /codex-safety 비타협):**
5. regime_size_mult 사이저(§5) — composite_regime → tranche R. MarketContext 완성 + 측정 통과 후.
6. BEAR_ACCUMULATE tranche order-path 배선(`build_tranche_plan` + L1/L2 PULLBACK_LIMIT + limit_reaper). gap 청산 fallback(Q5).
7. time-stop / 무효화 veto 라이브.

각 단계 Codex 모델-독립 적대검수(scanner-side는 자급, order-path는 Codex 의무).
