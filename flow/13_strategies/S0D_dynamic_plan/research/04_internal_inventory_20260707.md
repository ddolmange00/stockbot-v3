# 내부 인벤토리 — 레벨 생산·시나리오·뉴스·집행 현황 (2026-07-07, opus 2기 실코드 감사·verbatim 박제)

---

# [I1_레벨생산인벤토리]

Confirmed: `prior_high/low` = the prior daily bar's high/low (single prior session = daily timeframe). I have complete coverage. Producing the final inventory.

---

# 지지/저항 레벨 생산 인벤토리 — STOCKBOT V3 (worktree: skeleton-audit)

**Inspected scope**: `engine/signals/specialists/` (전 40 모듈 + adapters), `engine/ranking/candidate_ranker.py`, `engine/strategy/{trade_plan,strategy_spec}.py`, `engine/risk/risk_sizer.py`, `engine/activation/watch/watcher.py`, `engine/orchestration/runtime/shadow_lifecycle.py`, `engine/shared/contracts/candidate_schema.py`, `engine/discovery/providers/krx_bar_provider.py`, `engine/signals/indicator_feed/kis_indicator_feed.py`, `engine/signals/enrich/intraday.py`, 실 candidate 파일(`shared/candidates/KR_INTRADAY_2026-07-07.json`).
**Files changed**: none (read-only).

## 1. 레벨 SSOT 계약 = `KeyLevels` dataclass
`engine/shared/contracts/candidate_schema.py:195-246` — 후보가 운반하는 모든 레벨 필드:
- 스칼라: `prior_high/low`, `premarket_high/low`, `support`, `resistance`, `vwap`, `orb_high/low`, `orb_high_15m/low_15m`, `limit_up_price`, `catalyst_age_sec`
- zone(범위+강도): `support_zone_{lo,hi,count}`, `resistance_zone_{lo,hi,count}`, `supply_zone_{lo,hi,strength}`

## 2. 레벨 생산 엔진 — 데이터·알고리즘·타임프레임

| 생산자 (file:line) | 방출 레벨 | 데이터 | 알고리즘 | TF |
|---|---|---|---|---|
| **차트패턴 16종** (`adapters/chart_patterns.py`, `_helpers.py:47-56`, `breakout_volume.py`) | `resistance`=pivot/box_top/neckline/52w-high/flag_upper, `support`=base_low/handle_low/box_bottom | `completed_daily_history` (일봉 420캘린더일≈290봉, `krx_bar_provider.py:102,330`) | 스윙(`_swings.py` causal ATR zigzag) 기반 패턴 탐지 | **일봉만** |
| **breakout_volume MA 소스** (`adapters/breakout_volume.py:287,323`) | `support`=**ma20 / ma_fast_value** | 일봉 | 이동평균을 지지로 방출 | **일봉** |
| **anchored_vwap_engine** (`adapters/reversion.py:84-111`) | `support`=vwap_now (high/low anchor) | 일봉 | 이벤트-앵커 누적 VWAP → 동적 지지 | **일봉** |
| **intraday ORB** (`enrich/intraday.py:138-170`) | `orb_high/low`(5m 트리거), `orb_high_15m/low_15m`(측정) | **분봉**(`kis_minute_records.py`) | 5분/15분 오프닝 레인지 | **분봉(당일)** |
| **intraday VWAP** (`enrich/intraday.py`) | `vwap` | 분봉(당일) | 세션 누적 VWAP | 분봉(당일) |
| **level_confluence** (`specialists/level_confluence.py`) | (아래 zone 계산 엔진) | — | ATR-비례 greedy 클러스터링 → zone [lo,hi,center,count] | 입력 TF 상속 |
| **htf_support** (`specialists/htf_support.py:42-84`) | ConfluenceZone (일봉+**주봉** swing-low 병합) | 일봉→주봉 집계 | `detect_swings(일봉 lows) + detect_swings(주봉 lows)` → confluence, **주봉 swing-low 1개 이상 필수** | **일봉∧주봉** ✅ 유일 |
| **weekly_bars** (`specialists/weekly_bars.py`) | (레벨 아님 — `MtfGrade` ALIGNED/DAILY_ONLY/NONE만) | 일봉→ISO주 집계 | 주봉 OHLC 집계 + 일∧주 추세 일치 | 주봉 |
| **overhead_supply** (`specialists/overhead_supply.py`) | `supply_zone_{lo,hi,strength}` | 일봉 OHLCV(120일) | **daily-OHLCV imputed VAP**(bar volume을 [low,high]에 균등분배·tick 아님) → prominence peak | **일봉** |
| **limit_up** (`specialists/limit_up.py`) | `limit_up_price` | prior_close | prior_close×1.30 호가내림 | 일봉 |
| **universe bar backfill** (`candidate_writer.py:200-203`, `krx_bar_provider.py:311`) | `prior_high/low`=직전 세션 H/L | 일봉 | 전일 바 그대로 | **일봉(전일)** |

## 3. 타임프레임 커버리지 판정 — 대표님 인식 **사실 확인됨**

- **일봉**: 거의 모든 레벨의 원천 (패턴·MA·VAP·prior·anchored VWAP).
- **주봉**: `htf_support.py`가 **유일하게** 주봉 swing-low를 confluence에 병합 → `support_zone_*`로 소비 가능. 그러나 `weekly_bars.py`는 주봉 **레벨(가격)을 방출하지 않고** 추세일치 **등급만** 낸다. 즉 "주봉 저항선"은 코드상 부재.
- **분봉(장중)**: `orb_high/low`, `orb_high_15m/low_15m`, intraday `vwap` **당일만** (멀티데이 분봉 저장층 없음 — `htf_support.py:4-5` 명시: "4H/1H는 분봉 멀티데이 저장층이 없어 별 트랙(데이터-게이트)"). 실 candidate 데이터: orb_*는 INTRADAY 스캔 20중 11개만.
- **판정**: "타임프레임별 지지선/저항선 체크를 제대로 못한다"는 **코드상 사실**. 실질적으로 일봉 단일 TF 중심이고, 주봉은 지지 한 축(htf_support)에만 부분 반영·주봉 저항 없음, 4H/1H 스윙 부재, 분봉은 당일 오프닝 레인지로만.

## 4. 부재 확인 (grep 근거)

- **피보나치**: `fib|fibonacci|retracement|0.618|0.382|golden` → 코드 매치 0 (`pullback.py:7`·`volume_dryup.py:228`은 산문 "retracement"만). **완전 부재 ❌**
- **measured-move 목표가**: `measured_move|target_price|price_target|projected_target` → 매치 0. 차트패턴 detector는 **탐지만** 하고 패턴 높이 투영 목표를 산출하지 않음. 목표가는 오직 `_scenario_target`(`trade_plan.py:112-128`)이 "entry 위 가장 가까운 구조 저항"으로 계산. **패턴 measured-move 부재 ❌**
- **MA를 지지/저항으로**: `breakout_volume.py:287,323`에서 ma20·ma_fast를 `support`로 방출. **부분 존재 🔶**(전용 MA-레벨 엔진 없이 2개 어댑터에만 산발)
- **Anchored VWAP**: 존재하고 `support`로 confluence에 소비됨 ✅

## 5. confluence(겹침 병합·강도) — **존재 ✅**
`level_confluence.py:compute_level_confluence` — ATR-비례 톨러런스로 greedy 클러스터링, count(겹친 독립 레벨 수)를 강도로. `candidate_ranker.py:387-439`가 support(`_LEVEL_MIN_KEYS`)와 resistance(`_RESISTANCE_CONFLUENCE_KEYS`) 별도 호출 → `support_zone_*`/`resistance_zone_*` 스탬프. **단, 소스가 전부 일봉 파생 레벨** — 멀티TF 겹침(주봉+일봉+분봉)은 htf_support 한 곳만.

## 6. 소비 경로 — 실사용 vs dangling

**손절/목표에 실제 소비되는 레벨** (`trade_plan.py`·`risk_sizer.py`·`watcher.py`·`shadow_lifecycle.py`):
- **손절(stop)**: 3 basis (`risk_sizer.py:247-278`, `stop_basis` 필드):
  - `atr_tier`(기본): `entry − atr_mult×ATR` — **레벨 미사용, 순수 tier-ATR = 감사가 지목한 22~44% 과대 culprit** (`risk_sizer.py:8,37`, tier 배수 V2 이식).
  - `structure`: `structure_stop − buffer×ATR` — structure_stop = `spec.stop_source` 필드값(`resolve_stop_source_level`). **레지스트리에서 stop_source 지정 전략은 S01(`orb_low`)·S02(`vwap`)·S05(`prior_high`)뿐** (`strategy_spec.py:131-212`). S03/S04/S06/S07/S08 = None → tier-ATR 폴백.
  - `atr_tier+floor`: `support_floor(=support_zone_lo) − buffer×ATR` lowering-only (`risk_sizer.py:267-275`, watcher가 zone 운반).
- **목표(target)**: `_scenario_target`(`trade_plan.py:112-128`) — breakout=`(resistance_zone_hi, supply_zone_lo, prior_high)` 최소, pullback/reclaim=`(resistance, resistance_zone_lo)` 최소, limit_up 클램프.
- **진입 앵커**: `resolve_scenario_trigger`(`trade_plan.py:74-109`) — trigger_chain 순 + support_zone 안이면 zone_hi 앵커·zone_lo floor.
- **watcher zone override**: `watcher.py:109-110` (`support_zone_lo/hi`).
- **shadow 사다리**: `shadow_lifecycle.py:902,932` (PULLBACK류 + `support_zone_lo/hi`).

**Dangling / cohort-태그 전용(진입·손절·목표에 미소비)**:
- `support_zone_count`·`resistance_zone_count`·`supply_zone_strength` = 측정 cohort 축만 (LEVEL_CONFLUENCE_n·RESISTANCE_CONFLUENCE_n·OVERHEAD_SUPPLY_* 태그).
- `resistance_zone_hi`는 breakout target에만, `resistance_zone_lo`는 pullback target에만 소비 — 부분.
- `orb_high_15m/low_15m` = 측정 층화 전용, 트리거 미사용 (`candidate_schema.py:206-207`).
- `weekly_bars` MtfGrade = vote 태그만 (레벨화 안 됨).
- `premarket_high/low` = 전 파이프라인 **미생산**(`strategy_spec.py:198` 명시, 실 candidate 0건).

## 7. 데이터 가용성

| 데이터 | 가용 | 근거 |
|---|---|---|
| 일봉 이력 | ✅ 420캘린더일(~290봉) | `krx_bar_provider.py:102,330` `history_lookback_days=420` |
| 주봉 | ✅ 일봉 집계 파생(저장층 아님) | `weekly_bars.py:aggregate_weekly` (진행중 주 드롭·look-ahead-safe) |
| 분봉(당일) | ✅ fetch만 | `kis_minute_records.py:fetch_minute_bars` (당일 세션 페이지네이션) |
| 분봉 멀티데이 저장 | ❌ 없음 | `htf_support.py:4-5` "4H/1H는 분봉 멀티데이 저장층 없어 데이터-게이트". `first5m_volume`는 첫5분 거래량만(레벨 아님) |

---

## 3분류 인벤토리 + 멀티TF 레벨 맵 신규 목록

### ✅ 재사용 가능
- `level_confluence.py` — confluence 클러스터링 엔진(멀티TF 레벨 병합의 핵심 primitive, 소스만 확장하면 됨).
- `htf_support.py` — 일봉+주봉 병합 패턴의 **레퍼런스 구현**(주봉 swing-low 필수·근접 판정 내장).
- `weekly_bars.py:aggregate_weekly` — 순수 주봉 집계기(레벨 추출 add-on만 필요).
- `_swings.py` — causal ATR zigzag 스윙 (전 TF 재사용 가능).
- `overhead_supply.py` — 거래량 매물대(VAP) 축.
- `risk_sizer.py`의 `structure`·`atr_tier+floor` stop_basis 경로 + `stop_basis` 관측 필드 (구조 스톱 배선점 이미 존재).
- KeyLevels `support_zone_*`/`resistance_zone_*` 계약 + writer/watcher/trade_plan 소비 배선.

### 🔶 수정 필요
- **risk_sizer 기본 stop_basis=`atr_tier`** — 감사 지목 대상. 구조 스톱을 기본으로 전환하려면 `strategy_spec.stop_source`를 전 전략에 배선(현재 3/9만) + `_scenario_target`/`resolve_stop_source_level` 확장.
- `weekly_bars.py` — 주봉 **레벨(swing high/low)** 방출 add-on 필요(현재 등급만).
- MA-레벨 — `breakout_volume.py`에 산발(ma20/ma_fast) → 전용 MA-레벨 소스로 승격 검토.
- confluence 소스 — 현재 전부 일봉 파생. 주봉/분봉 레벨을 confluence 입력에 합류시켜야 진짜 멀티TF 겹침.
- `trade_plan.py:41 _K_STOP_ATR=0.5` — 여전히 ATR 버퍼 하드코딩(구조 스톱에도 ATR 항 잔존).

### ❌ 부재 (신규 구축 목록)
1. **피보나치 리트레이스먼트/익스텐션** 엔진 (0.382/0.5/0.618/1.272/1.618 레벨) — 진입·목표.
2. **차트패턴 measured-move 목표가** — 16 detector에 패턴 높이 투영 추가(현재 탐지만).
3. **주봉 지지/저항 레벨** — swing high/low·주봉 MA (htf_support는 지지 한 축만).
4. **분봉 멀티데이 저장층** — 4H/1H 스윙 레벨 (데이터-게이트, 저장 인프라 신규).
5. **MA-레벨 전용 엔진** — 20/50/120/200일 MA를 동적 지지/저항으로 통합 방출.
6. **멀티TF confluence 병합기** — 주봉+일봉+분봉 레벨을 한 좌표계로 통합(현 level_confluence는 소스-불문 단일 TF 입력).
7. **라운드넘버/호가 레벨** — `level_confluence.py:11` 명시 미구현("라운드넘버 confluence는 후속").
8. **premarket 레벨 생산자** — 필드 존재하나 미생산.

**Recommendation**: `level_confluence.py`·`htf_support.py`·`_swings.py`·`aggregate_weekly`를 골격으로 멀티TF 레벨 맵을 재사용 확장(신규 최소화). 신규는 피보나치·measured-move·주봉레벨·MA엔진에 집중. 구조 스톱 전환은 `risk_sizer` 기본 basis + `strategy_spec.stop_source` 전 전략 배선이 핵심 배선점 — 이미 관측 필드(`stop_basis`)와 3-basis 경로가 존재해 재설계가 아닌 확장. **후보** — lead가 대조 후 채택.
---

# [I2_시나리오_뉴스_집행인벤토리]

실측 데이터가 감사의 핵심 결함을 그대로 드러냅니다. 조사가 완료되었습니다. 종합 인벤토리를 산출합니다.

---

# 인벤토리: 시나리오 산출 알고리즘 + 뉴스/공시 인프라 + 진입 집행 + 관리 seam

**Role/goal**: STOCKBOT V3 재설계(ATR 고정 폐기→구조 기반)를 위한 "재사용 가능 자산 vs 신규 필요" 지도화. READ-ONLY.
**Inspected scope**: `engine/strategy/{trade_plan,strategy_spec}.py`, `engine/boundary/candidate_writer.py`, `engine/signals/{event/news_velocity,enrich/news,enrich/enrich_runner,fundamentals/dart_disclosure}.py`, `engine/discovery/providers/{naver_news,dart_client}.py`, `engine/discovery/orchestration/{scan_orchestrator,live_providers}.py`, `engine/orchestration/runtime/{shadow_lifecycle,observe_loop}.py`, `engine/activation/watch/watcher.py`, `engine/position/models.py`, 실측 `shared/candidates/*.json`.
**Files changed**: none.

---

## 1. 시나리오 필드별 현행 산출 알고리즘 (재설계 baseline)

전 계산 단일지점 = `engine/strategy/trade_plan.py::build_trade_plan` (스캐너·트레이더 공유). **핵심: 진입 앵커/목표는 이미 구조 레벨 기반이나, 스톱만 tier-ATR 폐기 대상이 섞여 있음.**

| 필드 | 산출 알고리즘 (file:line) | 구조기반? |
|---|---|---|
| **entry_anchor** | `resolve_scenario_trigger` (trade_plan.py:74-109). archetype별 trigger_chain 소스(strategy_spec) 순회 → **첫 유한 양수 레벨**이 진입가. paired(playbook_levels) > flat 우선. PULLBACK이고 앵커가 support_zone 안이면 `zone_hi`로 전환. `round_to_kr_tick(nearest)`. | ✅ 이미 레벨 기반 |
| **plan_stop** | trade_plan.py:164-179. floor = (트레이더경로면 `resolve_stop_source_level` = spec.stop_source 레벨) 또는 support_floor(zone_lo) 또는 `_first_finite(support_zone_lo, support)`. **`stop = floor − 0.5×daily_atr`** (`_K_STOP_ATR=0.5`, trade_plan.py:41,173). round down. `0 < stop < entry` 가드. | ⚠️ **레벨은 구조기반이나 −0.5×ATR 버퍼가 남음** — 감사 대상. 단 여기 시나리오 stop과 **실사이징 stop은 별개**(§4 참조 — 실 진입 stop은 risk_sizer의 `atr_mult×ATR`) |
| **target** | `_scenario_target` (trade_plan.py:112-128). breakout=`min(resistance_zone_hi, supply_zone_lo, prior_high)` 중 entry 초과 최솟값. pullback/reclaim=`min(resistance, resistance_zone_lo)`. `limit_up_price` 클램프. round down. entry 이하면 None. | ✅ 순수 구조 저항 |
| **rr** | trade_plan.py:183-190. `(target−entry)/(entry−stop)` round 2dp. `rr<=0`이면 None. | 파생 |
| **basis** | `_ARCHETYPE_BASIS` (trade_plan.py:36-40): breakout→`breakout_level`, reclaim→`vwap_reclaim`, pullback→`pullback_zone`. | 라벨 |

### 전략별 오버라이드 전체 표 (strategy_spec.py:128-213)

`STRATEGY_REGISTRY` 9개 전략. `trigger_chain`/`stop_source`/`manage`/`eod_flatten`:

| id | playbook | archetype | trigger_chain | stop_source | manage (tp1_r/frac·tp2_r/frac·trail_r) | eod_flatten |
|---|---|---|---|---|---|---|
| S01_orb | INTRADAY_ORB | BREAKOUT | `orb_high` | `orb_low` | 글로벌(None) | ✅ |
| S02_vwap_reclaim | INTRADAY_VWAP_RECLAIM | RECLAIM | `snapshot.vwap`,`key_levels.vwap` | `vwap` | 1.0/0.5·2.0/0.5·1.0 | ✅ |
| S03d_pullback_day | INTRADAY_PULLBACK_RETEST | PULLBACK | `support` | None | 글로벌 | ✅ |
| S03s_pullback_swing | SWING_PULLBACK_BUY | PULLBACK | `support` | None | 1.0/0.6·1.5/0.5·1.0 | ✗ |
| S04_swing_breakout | SWING_BREAKOUT | BREAKOUT | `resistance`,`prior_high` | None | 1.0/0.25·3.0/0.33·2.0 | ✗ |
| S05_momentum_chase | INTRADAY_MOMENTUM_CHASE | BREAKOUT | `prior_high` | `prior_high` | 1.5/0.5·2.0/0.5·1.0 | ✅ |
| S06_trend_follow | SWING_TREND_FOLLOW | PULLBACK | `support` | None | 1.0/0.25·2.5/0.4·1.5 | ✗ |
| S07_gap_fill | EVENT_GAP_FILL | PULLBACK | `premarket_low`,`support` | None | 1.0/0.5·2.0/0.5·1.0 | ✗ |
| S08_event_continuation | EVENT_CONTINUATION | BREAKOUT | `resistance`,`prior_high` | None | 글로벌 | ✗ |

- `_STOP_SOURCES` 화이트리스트(strategy_spec.py:32) = `{orb_low, support_zone_lo, support, vwap, prior_high}` — **재설계 시 여기 확장이 구조 스톱 필드 추가점**.
- `activation_required`도 spec에 선언(진입 게이트 — `derive_activation_by_playbook`).

---

## 2. 시나리오 생성 범위 — **top_N 후보만** (전 스캔 종목 아님)

- `write_candidate_file` (candidate_writer.py:110-116): `for r in ranked: if len(items) >= top_n: break` → **랭킹 상위 top_n(기본 10, `write_candidate_file(top_n=)`)만** `_to_candidate_item`에서 `classify_thesis`(candidate_writer.py:253-260)를 통해 시나리오 생성. 나머지 랭킹 종목은 파일에 기록조차 안 됨.
- **실측 채움률** (shared/candidates/, 파일당 후보 24~52개 — top_n이 파일별로 다르게 설정된 듯):

| 파일 | 후보 | entry | stop | target | rr | basis |
|---|---|---|---|---|---|---|
| INTRADAY 07-07 | 27 | 24 | 23 | **14** | **12** | 24 |
| INTRADAY 07-06 | 28 | 26 | 24 | **15** | **13** | 26 |
| INTRADAY 07-03 | 52 | 44 | 43 | **31** | **30** | 44 |

- **basis 분포는 거의 전부 `breakout_level`** (07-07: 23/24 breakout, pullback 1). pullback/reclaim 시나리오는 실질적으로 안 나옴.
- **target 채움률 ~55%, rr ~50%** — entry 위 구조 저항(resistance_zone/supply/prior_high)이 없으면 target=None→rr=None. 재설계 시 저항 산출 강화 필요.
- **실측 rr이 감사 결함 확증**: 07-06 샘플 `(entry=2305, stop=1928, target=2340, rr=0.09)` — stop이 entry 대비 −16.4%(2305→1928)로 과대, target은 +1.5%뿐 → rr 0.09. 이 시나리오 stop이 `floor−0.5ATR` 유래(§1). **R:R이 붕괴한 실사례**.

---

## 3. 뉴스/공시 인프라 재사용성 판정

### Naver 뉴스 — **보유중 종목 반복 체크에 재사용 가능** ✅ (단, observe 루프 미배선 = 신규 배선 필요)

- 클라이언트: `engine/discovery/providers/naver_news.py`. `NaverNewsProvider.get_articles(symbol)` (naver_news.py:182-202) = **심볼별 조회 가능** — 티커→종목명 변환(캐시 `_name_cache`) 후 `fetch_naver_news`.
- **레이트리밋**: 무료 25k/일(naver_news.py:11), display≤100, 종목별 종목명 캐시로 반복호출 절감. `fetch_naver_news`는 httpx 동기 1회 GET(timeout 10s, naver_news.py:105). fail-soft(예외→`[]`).
- **순수 로직 분리**: `compute_news_velocity`·`classify_catalyst_type`(news_velocity.py:81,64) — provider와 분리된 순수함수. 보유중 종목에 velocity/catalyst 재평가 가능.
- **재사용성 판정**: 심볼별 조회·fail-soft·레이트리밋 여유 모두 observe 루프 관리 액션(뉴스 지속 체크)에 **적합**. 단 **현재 배선은 스캔 시점 enrich 전용**(`enrich_news`, scan_orchestrator.py:338-361, scout 통과 전 종목) — observe/shadow 관리 루프에는 **뉴스 provider 호출 seam이 전혀 없음**(신규 배선). catalyst_age_sec는 스캔 시점 후보에 동결 stamp될 뿐(shadow_lifecycle.py:587), 보유중 갱신 없음.

### DART 공시 — 재사용 가능 ✅ (동일 패턴, 관리 루프 미배선)

- 클라이언트: `engine/discovery/providers/dart_client.py::DartDisclosureProvider` (:128). corp_code 맵 1회 캐시(수천 상장사), `get_assessment(symbol, bgn_de, end_de)` → `DisclosureAssessment(block_entry, ...)`.
- 순수 분류: `dart_disclosure.py::classify_disclosure`/`assess_recent_disclosures` — 상폐/횡령/거래정지 severity. `_NON_REVERSIBLE_CATEGORIES` hard-block.
- **수명 계약**: provider는 scan-run 단위 생성·폐기(dart_client.py:133-135) — 상주 재사용 금지 주석. observe 관리 루프에서 쓰려면 run 수명 재검토 필요.
- 현재 스캔서만 소비: `disclosure_provider`→`enrich_disclosure`(enrich_runner.py:124), risk_flag `disclosure_block` 생성 → shadow 진입 veto(shadow_lifecycle.py:640). **보유중 신규 공시 감시 배선 없음**.

---

## 4. 진입 집행 현황

**would_trigger 기반 "고정 진입선 도달 시 집행" 맞음** (observe_loop.py:1024):
```
would_trigger = activation.activated and triggering and gate_allowed and disabled_id is None
```
- `activation.activated` = ActivationEngine(rvol_confirm·orb_hold 등 조건, observe_loop.py:963 앞). **진입 시점 거래량 확인 있음** — rvol는 tri-band(conditions.py:18)로 activation에 편입.
- `triggering` = watcher intent가 트리거존(`watch.intent in _TRIGGERING_INTENTS`, observe_loop.py:964). watcher가 **가격이 고정 trigger 레벨 도달했는지** 판정:
  - **breakout** (watcher.py:182-197): `price >= trigger` → IMMEDIATE(단 `chase_high` 초과면 QUEUE resting). `chase_cap_pct=3.0`(RECLAIM은 1.5).
  - **pullback** (watcher.py:199-228): `price < anchor`→WATCH, `<=band_high`→PULLBACK_LIMIT(anchor에 resting), `<=chase_high`→QUEUE.
- **gate_allowed** = 시장 컨텍스트(session_open — observe_loop.py:870 `candidates if session_open else ()`). 시장 regime 하드게이트는 폐기됨(soft만).
- **chase cap 존재** ✅: `WatcherParams.chase_cap_pct=3.0`/`reclaim_chase_cap_pct=1.5` (watcher.py:58-60). trigger×1.03 초과 진입은 IMMEDIATE 안 되고 QUEUE(resting limit)로 강등.
- **분할/프로브 진입**: `TranchePlan`은 눌림(PULLBACK) 전용 확인 — `_LADDER_PLAYBOOKS = ("INTRADAY_PULLBACK_RETEST", "SWING_PULLBACK_BUY")` (observe_loop.py:884, `_shadow_enter_or_plan` 906). 2-leg 사다리(zone_hi/zone_lo, `build_ladder_plan` trade_plan.py:195). **그 외 전략은 단일 진입만** — breakout/momentum 프로브 진입 없음.
- **실 진입 stop = tier-ATR** (감사 결함의 진짜 위치): `_resolve_stop_qty`(shadow_lifecycle.py:679-720)가 sizer 주입 시 `RiskSizer.size_long(atr_mult×ATR)` 사용 — 이것이 22~44% 과대 stop의 원천. `structure_stop`(spec.stop_source) 주입 시 우선하나 9전략 중 3개(S01/S02/S05)만 stop_source 설정, 나머지는 ATR fallback.

---

## 5. 관리 루프 확장 seam (뉴스체크·부분손절·피라미딩)

### 호출부 seam (observe_loop.py:820-865, `_shadow_manage_pass` 계열)
매 패스 순서:
1. `shadow_book.consider_eod` (820) — EOD 강제청산
2. `shadow_book.consider_plan` (834) — 사다리 leg 체결/앞당김
3. **`shadow_book.consider_manage(sym, snap, now)` (842)** — priced 포지션 관리/청산 ← **주 확장점**
4. `shadow_book.consider_stale` (854) — blind 포지션 stale-protection
5. `shadow_book.consider_pending` (862) — resting limit 체결/reap

### `consider_manage` 내부 (shadow_lifecycle.py:1578-1692)
- 핵심: `self._manager.manage(pos, ManageContext(last_price, data_ok))` (shadow_lifecycle.py:1602) → `ManageResult`. 결과에 따라 STOP_MOVED/EXIT emit.
- **새 관리 액션 삽입 seam** = `consider_manage` 본문 내 `self._manager.manage(...)` 호출 **전후**. 뉴스 체크(provider 호출)·부분손절·피라미딩은 여기서 `ManageContext` 확장 or 별도 순수 평가기 삽입.
- **이미 있는 확장 선례**: `AnticipatoryState`/`evaluate_anticipatory_exit`(선제손절, shadow_lifecycle.py:35-39, 261) — 구조 레벨 이탈 시 선제청산. **이것이 "구조기반 동적 관리" 확장의 실작동 템플릿**(뉴스체크·부분손절 추가 시 동형 패턴).

### ManageResult/ManageAction enum 확장 비용
- `PositionAction` (models.py:44-49): 현재 `HOLD/PARTIAL_EXIT/FULL_EXIT/TIGHTEN_SL/TRAIL` 5종 StrEnum. **새 액션(예: 뉴스기반 청산·피라미딩 ADD) 추가 = enum 값 1줄 + consider_manage에서 분기 처리**. 단 `is_exit` 판정(shadow_lifecycle.py:1629)은 PARTIAL/FULL만 포함 — 신규 exit류 액션 추가 시 이 튜플 갱신 필요.
- `ManageResult`(models.py:172~) — run_id/evaluated_at_utc/new_stop_loss/new_qty_open/new_state/new_high_water/exit_qty/action/reason 운반. **피라미딩(ADD)은 현 스키마에 add_qty 필드 없음** → ManageResult 확장 필요(qty 증가 방향 = 현 구조는 감소 전용, `new_qty_open <= 0` 완전청산 로직·`current_stop < initial_stop` raise-only 가드가 add를 가정 안 함 — **피라미딩은 중간 비용**).
- **뉴스체크·부분손절은 저비용**(기존 EXIT 액션 재사용), **피라미딩은 중간~고비용**(models.py의 Position 불변식 `qty_open <= qty_initial`, raise-only stop이 add-to-position과 충돌).

---

## Findings (재설계 착수용 지도)

1. **재사용 (구조 이미 존재)**: entry_anchor·target은 이미 순수 구조 레벨 기반(trade_plan.py). `stop_source` 화이트리스트(strategy_spec.py:32)·`resolve_stop_source_level`이 구조 스톱 배선점 = **확장만 하면 됨**(신규 아님). `AnticipatoryState` = 구조 레벨 동적 청산 실작동 선례.
2. **폐기 대상 위치 특정**: 시나리오 stop의 `_K_STOP_ATR=0.5×daily_atr`(trade_plan.py:41,173) + 실사이징 stop의 `atr_mult×ATR`(risk_sizer, shadow_lifecycle.py:698). 후자가 진짜 22~44% 과대의 원천. stop_source 미설정 6전략(S03d/S03s/S04/S06/S07/S08)이 전부 ATR fallback.
3. **신규 필요**: (a) 시나리오를 top_n 넘어 전 스캔 종목에? — 현재 top_n break(candidate_writer.py:112). (b) 뉴스/공시 provider의 **observe 관리 루프 배선**(현재 스캔 전용, 심볼별 조회 인프라는 재사용 가능). (c) **피라미딩용 ManageResult/Position 스키마 확장**(현 구조는 감소·raise-only 전용). (d) target/rr 채움률 50~55% — 구조 저항 산출 강화.
4. **latent coupling(§3-J)**: 시나리오 stop(trade_plan `−0.5ATR`)과 실 진입 stop(sizer `atr_mult×ATR`)이 **이원화** — 두 stop 소스가 다름(trade_plan.py:146-148 주석이 "prefer_stop_source=False면 scenario_* byte-identical" 명시). 재설계 시 SSOT 통일 필요(§7-8 ③).

**Recommendation**: apply now (조사 완료·후보 지도). 재설계는 ①stop_source 화이트리스트 확장 + 전 전략 구조 스톱 배선(폐기 tier-ATR을 fallback으로만) ②시나리오/실사이징 stop SSOT 통일 ③뉴스·공시 observe 관리 seam 신규 배선(`consider_manage` 전후, AnticipatoryState 패턴 미러)으로 진행 권장. lead가 대조 후 채택.
