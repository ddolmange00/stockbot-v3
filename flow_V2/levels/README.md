# levels 계층 — 지지/저항 좌표 생산 사전 (작동원리 한눈에 보기)

> **이 파일 = "각 레벨 producer 가 어떤 원리로 좌표를 내나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> levels 는 **지지/저항 좌표의 생산·병합**만 담당한다 — 좌표를 소비해 트리거/손절/타깃으로 매핑하는 것은
> strategy 계층([../strategy/README.md](../strategy/README.md)) 소관("존을 생산/질의 = levels, entry/stop/target
> 매핑 = strategy" 경계 절단선, research.md:55).
> 코드에 흩어진 docstring·자료조사 근거를 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: producer/조립기를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../03_S1_kernel_observe/research.md(트랙C·§2 P6~P8)
> · ../03_S1_kernel_observe/result.md(W2-a) ·
> ../10_alpha_loop/plan.md(B1 TRENDLINE).

**규모(실측 2026-07-12): `trade/levels/` 하위 Python 파일 총 11개.** 루트 3(`__init__`·`cluster.py`·`level_map.py`·
`trendline.py` — ⚠️ `trendline.py` 는 `producers/` 서브패키지 **밖** 루트에 위치, 나머지 producer 5종은
`producers/` 안) + `producers/` 8(`__init__`·`_swings.py`·`fibonacci_levels.py`·`level_confluence.py`·
`ma_levels.py`·`overhead_supply.py`·`weekly_levels.py`). `__init__.py` 2개는 빈 패키지 마커(내용 0줄).

## 0. 전체 레벨 파이프라인 (완료봉 → 좌표 → 조립)

```
완료 일봉/주봉 (look-ahead-safe: 당일 partial 봉 제외 — 각 producer 가 개별 확인)
        │
        ▼
 producers/_swings.py ── detect_swings() (ATR-정규화 causal zigzag·확정 스윙만·피벗 SSOT)
        │
        ├──────────────┬────────────────────────┬─────────────────────────────┐
        ▼              ▼                        ▼                             │
 weekly_levels.py   trendline.py         fibonacci_levels.py                   │
 (L-1·주봉 스윙)     (L-8·빗각 추세선)     (L-3·되돌림/확장)                     │
        │              │                        │                             │
        └──────────────┴────────────┬───────────┘                             │
                                     │                    ma_levels.py(L-2·SMA 직접, swing 미사용)
                                     │                    overhead_supply.py(매물대·VAP 히스토그램, swing 미사용)
                                     ▼                             │
                        각자 KeyLevels 스칼라 방출 ◀────────────────┘
                (weekly_support/ma_support/fib_support/trendline_support/supply_zone_lo …)
                                     │
                                     ▼
                       trade/levels/level_map.py ── build_level_map()
              (L-6 조립 SSOT — cluster.py 의 greedy 프리미티브 재사용 · TF 가중Σ+diversity → LevelZone)
                                     │
                                     ▼
          LevelMap(zones=…strength 내림차순, hard_ceiling=limit_up_price, vi_static_up=prior_close×1.10)
                                     │
                       (strategy 소비: nearest_support_zone_below · build_structures_below)

  [별도 소비 경로 — level_map 과 다른 호출] ⚠️ 잔여 §3 참조
  producers/level_confluence.py ── compute_level_confluence()
        cluster.py 의 **동일 프리미티브를 별도 호출**(P6: primitive 만 통일·투영은 각자 소유)
        입력 = candidate_ranker 가 모은 support/resistance 후보 스칼라(vote 당 1개)
        출력 = ConfluenceZone(count 내림차순) → candidate_ranker.py:585,613 직접 소비(랭킹 cohort 측정축)
```

- **기저(모든 producer 공유)**: `producers/_swings.py`(피벗)·`cluster.py`(그리디 클러스터) — 상위 레이어 import 0.
- **좌표 producer 5종**: weekly(L-1)·ma(L-2)·fib(L-3)·trendline(L-8)·overhead_supply(매물대) — 전부
  scanner-side·trade-inert·`family={}`(측정축, 랭킹/진입 직접 가중 아님). 전부 honest-None(날조 0).
- **조립 SSOT**: `level_map.py` 가 5종의 스칼라를 하나의 멀티TF confluence 존 맵으로 병합.
- **별도 측정축**: `level_confluence.py` 는 level_map 과 무관한 별도 호출 경로(랭킹 cohort 전용) — §3 잔여 참조.

---

## 1. 기저 프리미티브 (2파일) — [../../trade/levels/producers/_swings.py](../../trade/levels/producers/_swings.py) · [../../trade/levels/cluster.py](../../trade/levels/cluster.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **\_swings** | ATR-정규화 causal zigzag — 모든 차트패턴·레벨 producer 가 공유하는 **유일한** 피벗 탐지기(VCP 디텍터에서 추출·원칙 D 중복금지). 방향 전환은 종가가 running extreme 대비 ATR-스케일 임계 이상 되돌릴 때만 확정. trailing active leg 는 스윙으로 방출 안 함(미래-확정 피벗 방지 = look-ahead-safe) | VCP 디텍터 공유 추출(원칙 D) | [_swings.py:95](../../trade/levels/producers/_swings.py) |
| **cluster** | 단일 greedy 클러스터 프리미티브(첫값(최저)+tol 이내 = 같은 zone, transitive-drift 차단) — `level_map._zones_from_raws` 와 `level_confluence.compute_level_confluence` 가 각자 중복 구현하던 동일 로직을 한 곳으로 통일(P6·§9③ 이원화 해소). 투영(count vs weighted-strength)은 각 소비자가 소유 | deep-review 2026-06-11 MINOR(직전-최고값 기준이면 wide zone 이 폭>2×tol 로 부풀려짐) 해소 + research.md:47-48 P6 판정 | [cluster.py:27](../../trade/levels/cluster.py) |

---

## 2. 좌표 producer 5종 — [../../trade/levels/producers/](../../trade/levels/producers/) + [../../trade/levels/trendline.py](../../trade/levels/trendline.py)

> 전부 **scanner-side·trade-inert·family={}**(측정축 — 랭킹/진입 직접 가중 아님). 좌표는 어댑터가
> **네임스페이스 키**(`weekly_support`/`ma_support`/`fib_support`/`trendline_support`/`supply_zone_lo` 등)로
> 방출해 plain `support`/`resistance`(셋업 종속)와 격리(검수 F1 — plain 키 오염 시 activation arming·
> support_break veto 임계가 흔들림). L-6(`level_map.py`)이 의도적으로 소비할 원료다.

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **weekly_levels** (L-1) | 완료 일봉을 주봉 집계(진행중 주 드롭) 후 `detect_swings`(min_leg_bars=3)로 확정 스윙 산출 — 현재가 **아래 최근접 swing-low = support**·**위 최근접 swing-high = resistance**. htf_support 가 주봉 지지만 병합하고 저항은 코드상 부재하던 공백을 처음 채움 | flow/13 S0D §2 L-1·research/03 E1 §1(스윙)·§2(멀티TF) — swing_n=3·min_weeks=20 은 문헌 prior | [weekly_levels.py:79](../../trade/levels/producers/weekly_levels.py) |
| **ma_levels** (L-2) | KR HTS 표준 이평 {5,20,60,120,224}일 SMA 중 `\|price-MA\|<=2×ATR14`(근접 게이트)만 동적 S/R 로 방출 — 원거리 MA 는 whipsaw 노이즈라 배제. `ma==price` 정확 일치는 방향 미정의라 양쪽 제외(strict 경계) | research/03 E1 §4 — "현혹적, 실이 많다"는 실전 이견 존재 → 단독 트리거 금지·confluence 가점만(CONTEXT role) | [ma_levels.py:69](../../trade/levels/producers/ma_levels.py) |
| **fibonacci_levels** (L-3) | 최근 확정 상승 임펄스(마지막 swing-low → 그 뒤 마지막 swing-high, 진폭≥3×ATR14)에서 되돌림 38.2/50/61.8%(현재가 아래=support 후보)와 확장 127.2/161.8%(위=resistance 후보) 산출. 스윙 선택 자의성 축소 = "마지막 low 뒤의 마지막 high"만 채택 | research/03 E1 §5 — [합의] "단독 사용 금지, 반드시 다른 소스와 confluence 확인"(CONTEXT role) | [fibonacci_levels.py:78](../../trade/levels/producers/fibonacci_levels.py) |
| **trendline** (L-8·B1 신설) | `_swings.detect_swings` 재사용(신규 피벗기 신설 금지) → 동측 피벗 쌍(지지=swing-low 쌍·저항=swing-high 쌍)으로 후보 직선 O(P²) 생성 → 유효선 = 터치≥3(피벗/봉 저·고가가 tol=0.25×ATR14 이내) ∧ 무관통(종가 이탈 봉 비율≤10%) ∧ 방향정합(지지 투영<현재가·저항>현재가, 이미 관통된 선 배제) → 점수=touches/mean_dist×recency, side 당 최고점 1선만 채택 → **as-of 투영**(선의 오늘 값=레벨가, 피벗/터치/관통 판정은 완료봉만) | plan.md B1 — 오픈소스 prior 종합(pytrendline: pivot분리 0.2×range·터치오차 0.06×range·돌파 0.08×range / neurotrader888·GregoryMorse/trendln: 회귀 residual pivot+무관통 기울기 최적화) — Grok 조사 "방법 높음" 신뢰도 | [trendline.py:189](../../trade/levels/trendline.py) |
| **overhead_supply** (매물대) | 완료 일봉 각 봉의 volume 을 [low,high] 구간에 균등 분배(maximum-entropy 근사)한 **daily-OHLCV imputed VAP** 히스토그램(⚠️ tick 단위 진짜 VAP 아님·정직 명칭) — 현재가 위 prominence≥1.5×평균 bin 이면서 기여 세션≥3(단일 spike 가드)인 최근접 zone 을 HEAVY/LIGHT/CLEAR 로 분류. `compute_value_area` 가 동일 히스토그램으로 POC/VAH/VAL(시장 프로파일 Value Area 70%) 도 별도 산출 | 5 박사 토론(경제/주식/퀀트/데이터/아키텍처) + Codex 검수(overhead prominence 강화·명칭 정직화·degenerate 필터·CLEAR=upside-test 측정신호) | [overhead_supply.py:191](../../trade/levels/producers/overhead_supply.py)(compute_overhead_supply) · [overhead_supply.py:303](../../trade/levels/producers/overhead_supply.py)(compute_value_area) |

**신뢰도·출처 정직 표기**: weekly/ma/fib/trendline 의 임계(swing_n·max_dist_atr·min_impulse_atr·touch_tol 등)는
전부 **문헌/오픈소스 prior**(KR 실측 forward 검증 전) — shadow cohort net-R/hit-rate 로 조정한다(원칙 G). 검색
수치(예: confluence "70%/40%")는 블로그 단일출처라 **방향성만**, 가중 근거로 쓰지 않는다.

---

## 3. 조립 SSOT + 별도 측정축 (level_map.py · level_confluence.py)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **level_map** (L-6) | 종목 하나의 KeyLevels 스칼라 8계열(weekly/daily_struct/volume/ma/trendline/pattern/fib/intraday)을 소스계열·TF 가중과 함께 수집(`_collect`, finite>0 만) → price 정렬 후 `cluster_levels`(간격≤merge_atr_mult(0.5)×daily_atr, 첫값 기준)로 병합 → `LevelZone(strength=Σ member weight + diversity_bonus×(고유계열수-1), center=가중평균)`. `limit_up_price`(KR ±30% 하드 천장)·`vi_static_up`(prior_close×1.10 정적 VI 상방 트리거)은 zone 이 아닌 별도 안내 레벨(클램프/매매정지 벽) | research/03 §7 Step3 권장 초기값(TF 가중 W:3.0/D:2.0/60m:1.3/30m:1.0/5m:0.7 문헌 합의를 V3 KeyLevels 필드로 사상) + research.md:44-45(P6 트랙C) | [level_map.py:262](../../trade/levels/level_map.py) (build_level_map) |
| **level_confluence** (측정축·level_map 과 별개 호출) | `candidate_ranker` 가 모은 support/resistance 후보 스칼라(vote 당 1개, source당 중복 없음)를 ATR×0.5 톨러런스로 `cluster_levels` 클러스터링 → count≥2 인 zone 만 confluence 로 방출. "단일 지지선 vs 겹친 지지대(confluence zone)가 더 robust 한가"를 측정 가능하게 하는 cohort 분류축(랭킹 가중 아님) | 대표님 질문2("단일 vs 범위") — 검색 수치 70%/40%는 블로그 출처라 가중 근거 금지·방향성만 | [level_confluence.py:53](../../trade/levels/producers/level_confluence.py) (compute_level_confluence) · 소비 = [candidate_ranker.py:585,613](../../trade/strategy/ranking/candidate_ranker.py) |

### LevelZone 계약 (멀티TF 1급 필드)

| 필드/타입 | 계약 | file:line |
|---|---|---|
| `RawLevel(price, source, family, weight, tf="D")` | 수집된 원시 레벨 1개. `family` = 다양성 카운트 단위(같은 계열 복수 레벨은 다양성 1) | [level_map.py:85](../../trade/levels/level_map.py) |
| `LevelZone(lo,hi,center,strength,sources,side,tf="D",role="auto",zone_id=None)` | 병합된 존. `tf` = 멤버 중 **가장 긴 TF 채택**(W>D>1m — majority 아닌 max-rule). `role`/`zone_id`(A3-② 역할반전 스키마)는 **스키마만 존재, 전이 집행 미배선**(스캔마다 stateless rebuild·정적 side 만 산출) | [level_map.py:100](../../trade/levels/level_map.py) |
| `LevelMap(zones=(), hard_ceiling=None, vi_static_up=None)` | zones = strength 내림차순(동률 center 오름차순). 수집 0개 → zones=()(honest 빈 맵) | [level_map.py:120](../../trade/levels/level_map.py) |
| `_FAMILY_TF` 소스계열→TF 라벨 맵 | weekly=W · daily_struct/volume/ma/trendline/pattern/fib=D · intraday=1m | [level_map.py:144](../../trade/levels/level_map.py) |
| 순수 geometry 소비 함수 | `build_structures_below`(anchor 아래 구조 레벨 리스트 — 사다리 배치 SSOT) · `nearest_support_zone_below`(price 아래 최근접 존) — 둘 다 strategy 가 소비하는 순수 함수, levels 귀속(경계 절단선 정합) | [level_map.py:202](../../trade/levels/level_map.py) · [level_map.py:224](../../trade/levels/level_map.py) |

---

## 4. 잔여·미해결 (S1 result.md·plan.md B1 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **이중 클러스터 → ✅ 판정 "의도된 분리(결함 아님)"(2026-07-12·lead)** — `level_confluence`=측정 cohort(count 투영)·`level_map`=집행 좌표(TF가중+diversity strength 투영). 프리미티브 `cluster.py`는 이미 SSOT(P6·§9③ 소스 분기 해소 완료). 두 tolerance 노브(confluence 0.5·map 0.5)는 용도 상이(측정 튜닝 vs 집행 좌표)라 독립 튜닝이 정당 — 병합 시 측정 튜닝이 집행 좌표에 파급되는 결합 발생. 재통합 불요 | 판정 완료(설계상 분리 유지) | — (닫힘) |
| 2 | **LevelZone.tf = max-규칙**(majority 아님)·거래량창 literal 20(`_trailing_vol_strength`)·리샘플 버킷 커버리지 미확정 | S3 매트릭스 소비자 배선 시 계약 재확인·파라미터화 | S3 |
| 3 | **MinuteBar 분 라벨 관례**(시작분/종료분) 미확정 → 60m/240m 리샘플 경계 ±1분(tf="1m" intraday 계열에 영향) | 실봉 probe 로 확정(look-ahead 는 어느 관례든 불가 — 검수 확인) | S3(소비 배선 전) |
| 4 | **trendline prior 미검증**(weight_trendline=1.5·touch_tol_atr_mult=0.25·max_penetration_frac=0.1) | shadow forward 로 조정(원칙 G) | 평일 게이트 |
| 5 | **TRENDLINE_WAIT refine 발동률**(candidate_ranker._refine_entry_strategy_trendline)·기존 SUPPORT_WAIT 대비 forward edge 미측정 | shadow cohort 측정 | 평일 게이트 |
| 6 | **A3-① 거래량 임계 피벗 게이트 = 부재 확정**(`_swings.py` 는 순수 가격 zigzag, `vol_strength` 는 메타 태깅만·가중 승격 계수 미배선) | prior-first — env 노출 계수로 후속 배선(현재는 보수적 미가중) | S3/알파 루프 |
| 7 | **LEVELMAP_\*/TRENDLINE_\* env 로더 = 현재 dead config**(스캐너 경로 소비자가 Settings 미전파 확인 — S0D 2026-07-07·B1 판정 승계) | 트레이더 경로 소비자(live ladder·prefer_stop_source)가 생기면 그때 배선 | S3/S4 |

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| 피벗 SSOT | [producers/_swings.py](../../trade/levels/producers/_swings.py) | 모든 차트패턴·레벨 producer 공유 causal zigzag |
| 클러스터 프리미티브 | [cluster.py](../../trade/levels/cluster.py) | greedy 첫값+tol 그룹핑(level_map·level_confluence 공유) |
| 주봉 레벨(L-1) | [producers/weekly_levels.py](../../trade/levels/producers/weekly_levels.py) | 주봉 스윙 지지/저항 |
| 이평 레벨(L-2) | [producers/ma_levels.py](../../trade/levels/producers/ma_levels.py) | {5,20,60,120,224}일 SMA 근접 동적 S/R |
| 피보나치 레벨(L-3) | [producers/fibonacci_levels.py](../../trade/levels/producers/fibonacci_levels.py) | 임펄스 되돌림/확장 |
| 빗각 추세선(L-8·B1) | [trendline.py](../../trade/levels/trendline.py) | 동측 피벗쌍 직선·as-of 투영(producers/ 밖 루트 위치) |
| 매물대 | [producers/overhead_supply.py](../../trade/levels/producers/overhead_supply.py) | daily-OHLCV imputed VAP·Value Area(POC/VAH/VAL) |
| 조립 SSOT(L-6) | [level_map.py](../../trade/levels/level_map.py) | 멀티TF confluence 존 병합·LevelZone/LevelMap·순수 geometry 소비 함수 |
| 별도 측정축 | [producers/level_confluence.py](../../trade/levels/producers/level_confluence.py) | 랭킹 cohort 전용 confluence(level_map 과 별개 호출) |
| KeyLevels 스키마 | [../../trade/shared/contracts/candidate_schema.py](../../trade/shared/contracts/candidate_schema.py) | 각 producer 방출 필드의 정본 dataclass(§2 표 필드 정의) |
| 소비(strategy) | [../../trade/strategy/ranking/candidate_ranker.py](../../trade/strategy/ranking/candidate_ranker.py) · [../../trade/strategy/signals/specialists/adapters/cohort.py](../../trade/strategy/signals/specialists/adapters/cohort.py) | 5종 producer 를 엔진으로 배선(engine_votes)·TRENDLINE_WAIT 정밀화·level_confluence 직접 호출(levels 밖·strategy README §2 참조) |
