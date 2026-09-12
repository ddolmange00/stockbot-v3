# Entry — Phase 1 계획

> **소유 SH:** SH-3. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

시나리오 좌표와 확정 사건으로 진입 intent를 만들고, 진입·대기·거절·만료의 이유를 영속한다.
Entry는 주문 제출이나 체결 판정을 소유하지 않는다.

## ✅ 검증된 기준선

- watcher·activation·entry decision·scenario queue가 구현돼 있다.
- conviction·retest·setup invalidation·re-intake 관련 다수 배선이 존재한다.
- 모든 필수 전략의 평일 발화와 Shadow/Live intent parity는 아직 완료 증거가 없다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-3.1 | 시나리오 좌표·무효화·대기·expiry 결손 제거 | 분기표 + runtime record |
| SH-3.2 | 확정 사건과 watcher intent의 단일 권위 확정 | order/observe 순서 parity 테스트 |
| SH-3.3 | RETEST·LIMIT_UP·DAY_SCALP·종가 계열 평일 발화/skip 실측 | 평일 로그·코호트 |
| SH-3.4 | block/reject/wait/expire·강등 이유 영속 | deny/event ledger round-trip |
| SH-3.5 | Shadow와 향후 Live의 동일 intent | shared fixture parity |
| SH-1.3 | **SectorAlignment 복리완화 latent 종결**(`trade/entry/conviction.py`의 미배선 축 — 구 situational 설계가 "배선하지 말고 제거"로 판정한 정리 지시·같은 사실 중복 가산 금지 계약) — 구현/제외/삭제 중 하나로 귀속 | grep 잔존 0 또는 배선 근거 |
| SH-3.6 | **진입 이진 게이트 → 스케일러 전환 판정**(아래 인벤토리 절) — 1단계는 유지율 r 계측 배선 | 게이트별 r 실측 + 곱수 백테스트(표본 유지) |


## SH-3.0e 진입 기하 통일 — archetype 하드코딩 제거 (owner 2026-07-21 지시 · 설계 확정)

> owner: **"눌림계열까지 넓히고 모든 과정은 하드코딩되면 안 돼. 뭐는 뭐 적용하고 뭐는 뭐 적용
> 안 하고 그런 게 있으면 안 돼. 그런 게 되려면 타당한 근거가 있어야 해."**
> + "진입을 너무 안전하게만 하지 말자 — 스캔 전략을 믿고 1차 진입을 잘 해서 2차까지 열어놨으니."

### 문제: `archetype is BREAKOUT` 은 근거 없는 범주 분기였다

loose entry v1(2026-07-21)은 `watch.archetype is Archetype.BREAKOUT` 을 하드 게이트로 썼다.
안전 검수 S2-1(리클레임 전제 반전) 봉합으로는 맞았지만, **"돌파는 되고 눌림은 안 된다"는 규칙
자체에 근거가 없다** — owner 철학("완벽점을 기다리지 말고 작게 먼저")은 archetype 과 무관하다.

### 실측한 기하 비대칭 (근거 — 이것이 진짜 이유다)

`watcher._breakout` / `_pullback` 을 대조하면 **같은 `WATCH` 가 정반대 의미**다:

| archetype | anchor(`trigger_ref`) | `price < anchor` 의 의미 | 논지 상태 |
|---|---|---|---|
| BREAKOUT / RECLAIM | 저항·VWAP (**위**) | 아직 안 뚫림 — 상승 대기 | **유효** |
| PULLBACK | 지지·zone_hi (**아래**) | 지지 이탈 | **훼손** |

즉 눌림의 `WATCH` 에 loose 를 붙이면 **깨진 지지를 시장가로 받는 낙하칼**이 된다. 배제 자체는
옳았고, 틀린 것은 **배제를 archetype 이름으로 표현한 것**이다. 눌림의 "널널한 1차"는 다른 자리에
있다 — `PULLBACK_LIMIT`(지지 위 밴드에서 지정가 대기)이 그것이다.

### 통일 원리 (archetype 이름을 쓰지 않는다)

**널널한 1차 = 진입 기준선(anchor)에 근접했고 논지가 유효하면, 정확한 터치·돌파를 기다리지 않고
소액 1차를 즉시 체결한다. 나머지는 계획된 아래 구조 사다리.**

archetype 은 **정책이 아니라 기하 3요소를 공급**할 뿐이다(`EntryGeometry`):

```
anchor        = watch.trigger_ref                 # 진입 기준선
approach_side = BELOW | ABOVE                     # 논지가 기대하는 접근 방향
                  BELOW  = 아래에서 anchor 로 상승 (돌파·리클레임)
                  ABOVE  = 위에서 anchor 로 하락  (눌림)
band_pct      = 해당 archetype 의 기존 밴드 파라미터 재사용(새 상수 금지)
                  BREAKOUT chase_cap_pct 3.0 · RECLAIM reclaim_chase_cap_pct 1.5
                  PULLBACK pullback_band_pct 1.0
```

loose 판정은 **전 archetype 공통 단일 식**:

```
① 현재 intent 가 대기 계열(WATCH · QUEUE · PULLBACK_LIMIT)
② 논지 유효  : approach_side==BELOW → price < anchor / ABOVE → price >= anchor
③ 근접       : |price - anchor| / anchor <= band_pct
④ grade ∈ eligible_grades   ⑤ 과열 아님(extension >= 0)
⇒ IMMEDIATE + 1/3 트랜치, 2·3차는 아래 구조 rung
```

②가 눌림의 낙하칼을 막는다 — **archetype 이름이 아니라 논지 유효성으로** 막으므로 근거가 명시된다.
거절 사유도 `archetype_not_breakout`(범주) 대신 `thesis_invalidated_below_anchor`(사실)로 나온다.

### 이 설계가 owner 요구를 만족하는 근거

- **하드코딩 제거**: archetype 별 if 분기 0. 각 archetype 은 데이터(기하 3요소)만 공급한다.
- **눌림 포함**: 눌림은 `PULLBACK_LIMIT`(지지 위 밴드) 상태에서 loose 승격 → 지정가가 안 채워져
  놓치던 후보를 소액으로 잡는다. 2·3차는 기존 사다리가 더 아래 지지에 건다.
- **근거 있는 배제만 남음**: 지지 이탈(②) · 과열(⑤) · 등급 미달(④). 전부 사실 기반이며 사유가 영속된다.
- **너무 안전하게만 하지 않음**: 기존엔 "정확한 터치/돌파" 없이는 진입 0이었다. 이제 근접만 해도
  1/3 이 들어가고, 정확한 레벨은 2차가 받는다(스캔 전략을 믿고 1차를 여는 것).

### 불변식 (변경 없음)

총 리스크 1R 고정 · anti-martingale(non-increasing leg) · SL 상향만 · 구조 손절 ·
RiskEngine 단일 초크포인트 · kill_switch · shadow 주문 0.

### 잔여

- [ ] 밴드 값은 archetype 기존 파라미터를 재사용하되, **실측 표본으로 재교정**(SH-3.0b RVOL 표본이
  쌓인 뒤 진입 빈도·체결 품질로). 현 값은 prior 이며 하드코딩 확정이 아니다.
- [ ] `support_floor` live/shadow 이원 리터럴 통일(safety-audit U-1 — 눌림 loose 로 이제 도달 가능).

## SH-3.1a 시나리오 현실성 — 도달성·수명·상태 정직 (owner 2026-07-21 지시 · 실사고 기반)

> owner: **"진입 대기류 판정도 이상한 것 같다. 저 정도면 워치리스트에 들어가야 하고, 30만원까지
> 떨어지는 거 기다렸다가 60만원에 판다는 그 시나리오 자체도 좀 비현실적인데 싹 다 뜯어서 고쳐야
> 할 것 같다."** (011070 LG이노텍 시나리오 화면을 보고)

### 실사고 (2026-07-21 실측 — 전부 1차 출처 확인)

- **011070**: 07-15 생성 SWING_PULLBACK_BUY. 전일종가 661,000 인데 `key_levels.support=340,000`(−48%)
  이 그대로 entry1 — 바로 아래 `ma_support=572,691` 이 있는데도 단일선 verbatim. expires 07-20 이
  지났는데 watching 큐 생존, state=TRIGGERED(가격이 진입가보다 +74% 위).
- **눌림 5건 전건 즉시 TRIGGERED**: 07-20 마크 폴링 수리(`22f96fee`)로 마크가 흐르는 첫날, band
  FORCE(`mark ≥ worst`)가 WATCH 에서도 격발 — 눌림은 가격이 밴드 **위**에서 시작하는 게 정상이라
  전건 오격발(사유 `force_at_edge` 실기록).
- **오늘 후보에도 동류**: 039030 −55% · 126340 −37% · 067080 −35% 진입 대기(`structure_generic`).
- **006660(삼성공조)**: 큐 state=ENTERED_LEG1("체결·포지션 有")인데 shadow book 보유 0 —
  `fire_entry` 가 **발주 직전**(체결 아님)에 record_fire 를 커밋해, 지정가 대기 leg 의
  발주≠체결이 상태에서 융합된다. 대시보드에 "진입 후 1건" vs "반사실 보유 0" 동시 표시.

### 결함 클래스 (§3-K 전수)

| ID | 결함 | 상태 |
|---|---|---|
| C1 | 진입 앵커 무한 깊이 — 도달성 무검증 (−43%~−55% 대기) | ✅ 수리(도달성 veto·워치리스트 라우팅) |
| C2 | band FORCE 방향 오류 — WATCH/APPROACH 에서 `mark≥worst` 즉시 격발 | ✅ 수리(IN_BAND 한정) |
| C3 | TRIGGERED TTL 무조건 면제 → 만료 지난 좀비 불멸 | ✅ 수리(fired_legs 빈 TRIGGERED 만료) |
| C4 | 지지 선택이 거리 무시(661k 에 340k 지지 채택) — 단일선 verbatim | ✅ 현재가 아래 최근접 level-map zone 선택 |
| C5 | `support_floor` live/shadow 이원(safety-audit U-1, SH-3.0e 잔여 승계) | ✅ `select_pullback_support_zone` 단일 SSOT |
| C7 | 발주≠체결 융합 — ENTERED_LEG1 이 미체결에서 성립·큐-원장 불일치 | ✅ SUBMITTED 전이·보유/미체결 분리 reconcile |

### 수리 계약

- **슬라이스 A(✅ 2026-07-21)**: ①`band_advance.decide_band_advance` FORCE 를 IN_BAND 한정 —
  "밴드 경유 후 위로 이탈"만 격발, WATCH 위-gap 추격은 계획(마지노선) 위반이라 금지, 미체결 방치는
  TTL 소관. 점 구간 첫 터치 = ENTER_BAND(2-tick). ②`scenario_queue._advance` TTL 을
  `TRIGGERED ∧ fired_legs 빈` 에도 적용. 기존 좀비 5건은 재기동 후 첫 advance 패스에서 자동
  EXPIRED(state 파일 수동 수술 없음 — 동시 writer 금지).
- **슬라이스 B(✅ 2026-07-21)**: 진입 앵커 도달성 게이트 — `build_trade_plan` 에 ST4(stale_breakout)
  자매 게이트로 구현. 지평 = **min(1.5 ATR × style TTL 세션[단타1·스윙5], 30% × price)** —
  ATR 항 = 변동성 적응, 가격 상한 항 = 급등주 ATR 부풀림(당일 실측 039030 14%·126340 21%) 방어
  ("도달해도 논지가 파괴되는 깊이"·KR 하한가 30%/일 정합 prior·shadow 보정). 차단 시 좌표 전 None +
  `entry_unreachable` + `evaluate_auto_registration` 이 `deep_entry:unreachable` 사유로 **워치리스트
  자동 등록**(owner: "저 정도면 워치리스트"). rescue allowlist 밖 고정(재날조 금지). **당일 후보
  68건 재판정 실측: 병리 3건(−55%·−37%·−35%) 차단·정상 60건 통과(최심 −15.9% 통과)·011070 −43%
  는 ATR 미상이어도 가격 상한으로 차단.** S2 불변식은 "값 변조 금지·타당성 veto(전 None)만 허용"
  으로 정직화(ST4 도입 시점부터 사실이던 계약의 명문화). 잔여 = "가까운 대안 지지(level map) 앵커
  우선" 은 슬라이스 C(zone 합성)와 통합.
  **quant-review S3 관측 잔여(2026-07-21 · 전부 안전 방향)**: ①style 스탬프(SWING)와 `_spec.eod_flatten`
  (primary 폴백=DAY)이 어긋나면 스윙 눌림이 타이트한 DAY 지평으로 over-gate 될 수 있음(pre-existing
  결합 상속·빈도 미측정) — 관측일 표본에서 `entry_unreachable` 계수를 style 별 분해해 실측 후 교정
  ②intake `skipped_by_reason` 은 이 사유를 `no_entry_or_stop_coords` 와 병합 집계(후보 export 에는
  per-candidate 사유 영속 — 검열 아님·분리 소비는 필요 시) ③워치리스트 라우팅은 품질 게이트 무조건
  우회(owner 의도 정합·저품질 딥대기는 auto stale 프룬이 정리).
- **슬라이스 C(✅ 코드·테스트 2026-07-21, 런타임 재기동 잔여)**: C7은 `SUBMITTED_LEG1/2`를 durable 제출 상태로 추가하고, Shadow는
  포지션 생성 후·Live는 broker fill 적용 후에만 `handoff_to_manage` 하도록 종결했다. 부팅 reconcile도
  `real_symbols`와 `submitted_symbols`를 분리해 미체결 주문을 MANAGED/ABORTED로 오판하지 않는다.
  paired support는 같은 paired zone을 쓴다. C4/C5는 `select_pullback_support_zone`이 explicit support와
  flat/paired level-map zone 중 현재가 아래 최근접 zone을 선택하고, trade-plan과 watcher가 동일한
  zone high(entry)·zone low(`support_floor`)를 소비하도록 종결했다. 011070(340k 원격 support vs
  572,691 근접 level) 회귀 테스트는 entry 575,000·floor 570,191 및 live/Shadow parity를 고정한다.

### 검증

- `tests/unit/test_band_advance.py`(011070 재현 `test_watch_mark_far_above_band_no_force` 포함)·
  `tests/unit/test_scenario_queue.py`(`test_advance_ttl_expires_triggered_without_fired_legs`) 통과.
- 재기동 후: 큐 좀비 5건 EXPIRED 확인 + 눌림 신규 시나리오가 첫 마크에 TRIGGERED 되지 않음 확인.
- 슬라이스 B 완료 시: 당일 후보 파일에 도달 불가 진입 대기 0건 + 워치리스트 라우팅 기록.

## SH-3.6 진입 이진 게이트 전수 인벤토리 → 스케일러 전환 판정표 (2026-09-13 · 코드 변경 0)

> 근거 백과: aibrain `domains/invest/stocks/README.md` "필터 대신 스케일러 — 레짐 필터의 √n 함정" ·
> "자동 전략 탐색 루프 + 직무 분리 백테스트" · "백테스트 과최적화 함정".
> 실행 계획 = aibrain `sources/final/x-likes-2026-09-system-upgrades.md` §F1.
> 이 절은 **판정표만** 담는다. 코드·설정·임계는 이 세션에서 손대지 않았다(전환은 별도 SH 승격 후).

### 왜 지금 세는가

@buildalpha 논증 = 이진 필터의 두 결함. ①임계값 과적합(19.9 완전진입 / 20.1 완전정지라는 절벽은
어떤 시장도 갖지 않는다) ②**표본 축소 → 통계적 확신 손실**. 신뢰도가 √n 에 비례하므로 거래 유지율
r 로 걸러내면 같은 t-stat 을 유지하는 데 필요한 엣지가 **1/√r − 1** 만큼 늘어난다.

| 유지율 r | 0.9 | 0.8 | 0.7 | 0.6 | 0.5 | 0.4 | 0.3 | 0.2 |
|---|---|---|---|---|---|---|---|---|
| 필요 엣지 증가분 | +5.4% | +11.8% | +19.5% | +29.1% | +41.4% | +58.1% | +82.6% | +123.6% |

우리 실사고와 동형 = PRINCIPLES §3-O④(소프트 사이징 다이얼 4-state 를 이진 차단 게이트로 이식해
봇이 정지). 규칙 = **게이트는 안전 불변식에만, 품질·방향 판단은 스케일러로.**

### 이 저장소의 출발점 (선행 사실 — 새로 만들 것이 아니다)

- 시장 레짐은 **이미 게이트가 아니다**: `KospiTrendOk`·`MarketRegimeOk` 는 2026-06-15 영구 제거되고
  RiskEngine `REGIME_WEAK` soft penalty + KospiRegimeState 측정 라벨로만 남았다
  (`trade/strategy/ranking/activation_policy.py:18-25` · `trade/entry/activation/conditions.py:84` ·
  `trade/shared/contracts/candidate_schema.py:103`). regime/RSI/MTF/volume/sector 는 전부 soft weight.
- **사이즈 차등 레일이 이미 있다**: graded conviction → sizer `risk_multiplier`
  (`trade/entry/entry_decider.py:20-21`) · US 진입 리스크 예산 배수 `entry_size_mult`
  (`us_trade/infra/us_shadow_runner.py:741`) · 참여율 상한의 사다리 레그 비례 축소.
- US 거시 이벤트 게이트는 **이미 이진 → 다이얼로 전환된 선례**다(`US_EVENT_SOON_SIZE_MULT` 기본 0.5,
  0 으로 내리면 구 전면 보류와 동치 — `us_trade/infra/us_shadow_runner.py:727-735`).

즉 남은 이진 게이트 대부분은 **안전·규제·미시구조 위생**이고 전환 후보는 그보다 적다. 아래 표가
그 판정을 게이트 1건 단위로 고정한다.

### 실측 기반 (§3-N — 확인한 만큼만)

`data/**/entry_deny-*.jsonl` 10파일 **104행**(2026-09-03~09-10 · counterfactual/shadow 원장) 전수 집계:

| stage | 행수 | 사유 분포 |
|---|---:|---|
| `entry_gate` | 90 | `rr_too_low` 61 (67.8%) · `not_sizable: allocator_budget_exhausted` 29 (32.2%) |
| `rescue_stop` | 10 | `bar_integrity_degraded` 10 |
| `FILL_GATE` | 2 | `fill_rejected_realized_cost_r` 2 |
| `TOUCH_FILL` | 2 | `us_macro_event_soon` 2 |

⚠️ **이 숫자는 "버리는 거래 비율"이 아니다.** 원장은 armed-but-denied 만 담으므로
(`trade/learn/deny_ledger.py:46-63`) 분모(그 게이트가 없었다면 진입했을 후보 수)가 원장 안에 없다.
유니버스·scout·activation 단계 탈락은 이 원장에 **한 줄도 없다**. 따라서 아래 표의 비율 컬럼은
**deny 원장 점유율**이고, 진짜 버림 비율과 유지율 r 은 전 게이트 `미측정`이다 — r 측정 자체가
전환 판정의 선행 작업이다. 표본 6세션·104행은 어떤 정책 판정에도 부족하다(§3-N② 인과 단정 금지).

### A. 안전 불변식 — 전환 대상 **제외** (via-negativa 예외 · PRINCIPLES §7-3)

| # | 게이트 | file:line | 조건 | 유형 | 제외 사유 |
|---|---|---|---|---|---|
| A1 | `KILL_SWITCH_ON` | `trade/risk/models.py:14` | kill 파일 active | 하드블록 | red line |
| A2 | `DATA_STALE_OR_CORRUPT` | `trade/risk/models.py:15` | data_quality_status ∈ STALE/CORRUPT | 하드블록 | 거짓 입력 위 결정 금지 |
| A3 | `INVALID_PROPOSAL` | `trade/risk/models.py:16` | qty≤0 또는 price≤0 | 하드블록 | 정의 오류 |
| A4 | `MISSING_STOP_LOSS` | `trade/risk/models.py:17` | stop 부재 | 하드블록 | 손실 상한 정의 불가 |
| A5 | `DUPLICATE_POSITION` | `trade/risk/models.py:18` | 동일 심볼 보유 중 | 하드블록 | 중복 노출 |
| A6 | `MAX_POSITIONS_REACHED` | `trade/risk/models.py:24` | 동시 보유 수 캡 | 하드블록 | 리스크 캡 + 신선도 SLA |
| A7 | `GROSS_EXPOSURE_EXCEEDED` | `trade/risk/models.py:25` | gross 노출 합 > 상한 | 하드블록 | 리스크 캡 |
| A8 | `DAILY_LOSS_LIMIT_REACHED` | `trade/risk/models.py:26` | 일손실 ≤ −limit | 하드블록 | circuit breaker |
| A9 | `CUMULATIVE_DRAWDOWN_LIMIT_REACHED` | `trade/risk/models.py:27` | peak 대비 DD ≥ limit | 하드블록 | circuit breaker |
| A10 | `EQUITY_SOURCE_STALE` | `trade/risk/models.py:31` | equity 소싱 실패 | 하드블록 | 사이징 분모 불신 |
| A11 | `DISCLOSURE_RISK` | `trade/risk/models.py:37` | DART block 등급 공시(상폐·횡령·감사거절·부도·정지) | 하드블록 | 거래불가급 객관 리스크 |
| A12 | `LIQUIDATION_BUFFER_BAD` | `trade/risk/models.py:39` | 청산 버퍼 불량 | 하드블록 | 리스크 캡 |
| A13 | `PORTFOLIO_HEAT` | `trade/risk/models.py:44` | 총-R heat > equity×limit | 하드블록 | 리스크 캡 |
| A14 | TradingArm(신규 진입 전용) | `trade/risk/trading_arm.py:48` | 신선한 arm 부재 = DISARMED(fail-closed) | 운영 게이트 | 무인 자동매매 방지 |
| A15 | KR 연속매매 세션 창 | `trade/shared/utils/time_utils.py:59` (소비 `trade/infra/runtime/observe_loop.py:1127`) | 평일 09:00–15:20 KST 밖 | 시간 게이트 | 체결시킬 프린트 부재(물리) |
| A16 | 종목상태 차단 | `trade/observe/gates/stock_status.py:124-140` | 관리·투자위험·경고·거래정지·정리매매 | 규제 게이트 | 거래 불가·법적 |
| A17 | 데이터품질 dirty 제외 | `trade/observe/orchestration/scan_orchestrator.py:418` | corrupt∪stale 심볼 scout 제외 | 데이터 게이트 | A2 와 동축 |
| A18 | US `kill_switch_active` | `us_trade/infra/us_shadow_runner.py:731` | US kill 파일 active | 하드블록 | red line |
| A19 | US `EVENT_GATE_UNREADABLE` | `us_trade/infra/us_shadow_runner.py:736` | 이벤트 캐시 판독 실패 | fail-safe | 깨진 캐시의 "일정 없음" 위장 차단 |
| A20 | US `US_PLAN_GATE_ENV_INVALID` | `us_trade/infra/us_shadow_runner.py:738` | 계획 게이트 env 오설정 | fail-safe | 근거 불명 계획 금지 |

### B. 전환 판정 대상 — 품질·방향 판단(스케일러 후보)

비율 = **deny 원장 점유율**(위 주석 — 버림 비율 아님). 유지율 r 은 전부 `미측정`이므로 필요 엣지
증가분도 `미측정`(r 확보 후 위 √n 표로 즉시 환산).

**`미측정` 열 채우는 절차(2026-09-13 계측 배선 완료 · 값은 실가동 표본이 쌓인 뒤 채운다)**:
`python scripts/report_gate_funnel.py --since <시작일>` 산출의 `r`·`필요 엣지 증가분`을 stage→행 매핑
(스캔 `universe_filter`→B21·B22 / `data_quality`→A17 / `scout_score`→B23·B24 / `stock_status`→A16,
진입 `activation`→B7–B14 / `entry_confirm`→B15–B18 / `entry_gate`→B1–B6)으로 옮겨 적는다 — 스캔 단계는
기존 `reject_records`(분모 완비)에서, 진입 단계는 신설 `gate_funnel.v1` 원장
(`<mode 파티션 log_dir>/gate_funnel-<date>.jsonl` · `trade/learn/gate_funnel.py`)에서 온다.

| # | 게이트 | file:line | 조건 | 유형 | 원장 점유율 | 필요 엣지 증가분 | 스케일러 대체안(연속 곱수 후보) |
|---|---|---|---|---|---|---|---|
| B1 | `SPREAD_TOO_WIDE` | `trade/risk/models.py:32` | tier별 스프레드 bps 초과(25/30/40/50) | 하드블록 | 0/90 | 미측정 | 미시구조 위생 — **유지 권고**. tier 경계를 `min(1, bps_cap/bps)` 사이즈 감쇠로 연속화 가능 |
| B2 | `LIQUIDITY_TOO_LOW` | `trade/risk/models.py:33` | 유동성 하한 미달 | 하드블록 | 0/90 | 미측정 | 참여율 상한(1% ADV)이 이미 연속 축 — 차단 대신 `size×(turnover/floor)^γ` |
| B3 | `RR_BELOW_ABSOLUTE_MIN` | `trade/risk/models.py:38` | caller rr_ratio < 절대 floor 1.5 | 하드블록 | 0/90 | 미측정 | B4 와 동축(절대 바닥은 유지하고 그 위를 연속화) |
| B4 | `RR_TOO_LOW` | `trade/risk/models.py:53` | scenario_target R:R < sleeve 최소(DAY 2.0 / SWING 3.0) | 하드블록 | **61/90 (67.8%)** | 미측정(r 필요) | **1순위 후보.** 실측 최대 거절 축이며 전형적 절벽(1.99 전량거부 / 2.01 전량진입). `mult = clip((rr−rr_floor)/(rr_target−rr_floor), 0, 1)` — 절대 바닥만 남기고 연속 사이징 |
| B5 | `STOP_TOO_WIDE` | `trade/risk/models.py:48` | 손절폭 > sleeve 상한(DAY 3% / SWING 8%) | 하드블록 | 0/90 | 미측정 | 시나리오-백드 경로는 이미 1R 사이징으로 흡수(면제 존재) — 나머지도 `size×(cap/stop_pct)` 로 일반화 |
| B6 | `not_sizable: allocator_budget_exhausted` | `trade/infra/runtime/order_loop.py:4373` (shadow 동형 `trade/infra/runtime/shadow_lifecycle.py:2012`) | 배분 예산 소진 | 사이징 거절 | **29/90 (32.2%)** | 미측정 | 이미 연속량(예산)의 이산 결과 — 전환 대상 아님. 단 **예산 배분 정책 자체가 실질 게이트**라 r 측정 대상에 포함 |
| B7 | activation `spread_ok` | `trade/strategy/ranking/activation_policy.py:48` (판정 `trade/entry/activation/activation_engine.py:118`) | 전 KR long 후보 universal 요구 | activation 필수조건 | 미측정 | 미측정 | B1 과 중복 축(RiskEngine 이 이미 하드블록) — 스케일러화보다 **중복 게이트 해소**가 우선 |
| B8 | activation `rvol_confirm` | `trade/strategy/ranking/activation_policy.py:51,52,54` | RVOL 3밴드(WEAK·UNKNOWN 차단, SOFT_ZONE 은 corroboration 필요) | activation 필수조건 | 미측정 | 미측정 | 3밴드는 이미 준-연속 — `rvol/rvol_ref` 를 사이즈 곱수로 내보내면 SOFT_ZONE corroboration 분기 자체가 소멸 |
| B9 | activation `vwap_control` | `trade/strategy/ranking/activation_policy.py:51,53` (임계 `trade/entry/activation/conditions.py:74-77`) | VWAP 위 + tier 과열 상한(22~30%) | activation 필수조건 | 미측정 | 미측정 | `(close−vwap)/ATR` = 백과가 든 대표 스케일러. 과열 상한도 연속 감쇠 |
| B10 | activation `orb_hold` | `trade/strategy/ranking/activation_policy.py:52` (임계 `trade/entry/activation/conditions.py:104`) | price ≥ OR high (tol 0.0 = strict) | activation 필수조건 | 미측정 | 미측정 | 셋업 정의(트리거)라 전환보다 `(price−or_high)/ATR` 강도 곱수 **병행** |
| B11 | activation `level_respect` | `trade/strategy/ranking/activation_policy.py:54,56` (임계 `trade/entry/activation/conditions.py:96-97`) | support tol 1.0% / breakout buffer 0.1% | activation 필수조건 | 미측정 | 미측정 | 동상 — 돌파 여유폭을 ATR 정규화 강도로 |
| B12 | activation `catalyst_confirm` | `trade/strategy/ranking/activation_policy.py:58` (임계 `trade/entry/activation/conditions.py:115`) | 촉매 age ≤ 23,400s | activation 필수조건 | 미측정 | 미측정 | age 지수감쇠 `exp(−age/τ)` 곱수 |
| B13 | activation `pre_range_hold` | `trade/entry/activation/defaults.py:42` (임계 `trade/entry/activation/conditions.py:109-110`) | PMH tol 0.3% + intraday drift cap 3% | activation 필수조건 | 미측정 | 미측정 | drift cap 은 전형적 절벽 — `1−drift/cap` 선형 감쇠 |
| B14 | activation `sector_alignment` | `trade/shared/contracts/candidate_schema.py:96` (임계 `trade/entry/activation/conditions.py:82`) | 섹터 점수 ≥ 7.0 (0–10) | activation 필수조건(화이트리스트) | 미측정 | 미측정 | **현 baseline 금지·producer 부재**(`activation_policy.py:25`) = 사실상 dead. 부활시킨다면 `score/10` 곱수로만 |
| B15 | X-1 `HOLD_RVOL` | `trade/entry/watch/entry_confirm.py:82` (임계 `:111` rvol_min 2.0) | breakout 계열 발화 틱 RVOL < 2.0 | 소프트 보류(틱 억제) | 미측정 | 미측정 | B8 과 같은 축 — 곱수로 합치면 이중 게이트 소멸 |
| B16 | X-1 `HOLD_TURNOVER` | `trade/entry/watch/entry_confirm.py:83` (임계 `:120`, 월별 재교정 주입) | 장중 누적 거래대금 < 하한 | 소프트 보류 | 미측정 | 미측정 | B2 와 같은 축 — `turnover/floor` 곱수 |
| B17 | X-3 `HOLD_VI_ACTIVE` | `trade/entry/watch/entry_confirm.py:84` | VI 발동 중(단일가 정지) | 소프트 보류 | 미측정 | 미측정 | **유지 권고** — 정지 중엔 시장가 체결 자체가 불가(물리 제약, A15 동류) |
| B18 | X-3 `HOLD_VI_RESUME` | `trade/entry/watch/entry_confirm.py:85` (임계 `:122` 60s) | VI 재개 후 60s 창 | 소프트 보류 | 미측정 | 미측정 | 60s 절벽 → 재개 경과시간 선형 회복 곱수 |
| B19 | retest bypass RVOL | `trade/entry/watch/entry_confirm.py:131` | bypass rvol < 3.0 이면 강등 적용(fail-closed) | 강도 게이트 | 미측정 | 미측정 | 이미 "강등 vs 통과" 이진 — 강등 폭을 rvol 연속함수로 |
| B20 | retest bypass 거래대금 | `trade/entry/watch/entry_confirm.py:132` (배수 `:91` = 2.0×적용 하한) | 하한 2배 미만이면 강등 | 강도 게이트 | 미측정 | 미측정 | 동상 |
| B21 | KR universe 시총 하한 | `trade/observe/providers/krx_universe.py:49` | 시총 < 1,000억 KRW 제외 | 유니버스 필터 | 원장 부재 | 미측정 | 유니버스 축소는 폴링·분석 비용이 실제로 줄어드는 자리 — **유지 권고**, 단 r 측정은 필요 |
| B22 | KR universe 일거래대금 하한 | `trade/observe/providers/krx_universe.py:50` (월별 재교정 `refresh_kr_liquidity_floor`) | 일거래대금 < 적용 하한 | 유니버스 필터 | 원장 부재 | 미측정 | 이미 **고정→분위 재교정**으로 연속화 1단계 완료(2026-09-07 L1: 50억→28.1억, 통과 +22%). 다음 = 하한 근처 구간 사이즈 감쇠 |
| B23 | scout 1차 게이트 | `trade/observe/gates/cheap_scout_runner.py:11-12` | RVOL ≥ 1.5 **및** score ≥ 40 | 후보 생성 게이트 | 원장 부재 | 미측정 | score 는 이미 연속값인데 40 에서 절단 — **score 를 랭킹·사이즈 곱수로 쓰고 절단은 예산 상한으로** |
| B24 | scout rescue 분기 | `trade/observe/gates/cheap_scout_runner.py:18-19` | 피벗근접 ≥ 70 **및** RVOL ≥ 1.0 | 완화 분기 | 원장 부재 | 미측정 | 절벽을 2단으로 쪼갠 형태 = 연속화의 중간 형태. 곱수로 통합 가능 |
| B25 | 시나리오 재적재 cooldown | `trade/entry/scenario_intake.py:811` | cooldown 창 내 재적재 차단 | 시간 게이트 | 미측정 | 미측정 | 재진입 억제 = 상관 리스크 통제 — 차단 대신 쿨다운 경과 비례 사이즈 회복 |
| B26 | US `us_macro_event_soon` | `us_trade/infra/us_shadow_runner.py:733` | 지표 임박 **and** `US_EVENT_SOON_SIZE_MULT`==0 | 다이얼(0 일 때만 차단) | 2/104 | 미측정 | **전환 완료 선례** — 기본 0.5 배수. 남은 일은 "0 설정 금지"의 규약화 |
| B27 | US FILL_GATE `rung_not_below_average` | `us_trade/manage/us_shadow_book.py:212` | 사다리 rung 불변식 위반 | 체결 게이트 | 0/2 | 미측정 | 사다리 기하 불변식 = 정의 — **유지 권고** |
| B28 | US FILL_GATE `realized_cost_r` | `us_trade/manage/us_shadow_book.py:213` | 실현 비용/R 초과 | 체결 게이트 | 2/2 | 미측정 | 비용/R 은 연속량 — `1−cost_r/cap` 감쇠 후보(비용은 확정 손실이므로 바닥은 유지) |
| B29 | US FILL_GATE `stop_atr_floor` | `us_trade/manage/us_shadow_book.py:214` | 스톱 ATR 하한 미달 | 체결 게이트 | 0/2 | 미측정 | B5 와 동축 |

### 인벤토리 재현 검증 (건수 = 표 행수)

```bash
# A1-A13,B1-B5 : HardBlockCode 18개 == A(13) + B(5)
sed -n '/^class HardBlockCode/,/^class SoftPenaltyCode/p' trade/risk/models.py | grep -cE '^    [A-Z_]+ = "'   # 18
# B7-B14 : ACTIVATION_CONDITIONS 화이트리스트 8개
grep -A9 '^ACTIVATION_CONDITIONS = frozenset' trade/shared/contracts/candidate_schema.py | grep -c '^    "'   # 8
# B15-B18 : EntryConfirmOutcome HOLD_* 4개
grep -cE '^    HOLD_[A-Z_]+ = ' trade/entry/watch/entry_confirm.py    # 4
# A18-A20,B26 : US entry_holds 4개
grep -cE '^        \*\(\[' us_trade/infra/us_shadow_runner.py         # 4
# B27-B29 : US FILL_GATE 사유 3개
grep -cE '^FILL_GATE_[A-Z_]+ = ' us_trade/manage/us_shadow_book.py    # 3
# B23-B24 : scout 임계 4개(게이트 2건)
grep -cE '^DEFAULT_SCOUT_[A-Z_]+ = ' trade/observe/gates/cheap_scout_runner.py  # 4
# B21-B22 : KR universe 하한 2개
grep -cE '^KR_MIN_(MARKET_CAP|TURNOVER)_KRW = ' trade/observe/providers/krx_universe.py  # 2
# B19-B20 : retest bypass 임계 2개
grep -cE '^    retest_bypass_[a-z_]+: float' trade/entry/watch/entry_confirm.py  # 2
```
단건 6건(A14 arm · A15 세션창 · A16 종목상태 · A17 dirty · B6 allocator · B25 cooldown)은 표의
`file:line` 을 직접 연다.

**계수 계약** — grep 건수 → 표 행수 매핑(전 행이 1차 출처 1건에 대응, 누락·창작 0):

| 출처 grep | 건수 | 대응 행 | 행수 |
|---|---:|---|---:|
| HardBlockCode | 18 | A1–A13 + B1–B5 | 18 |
| ACTIVATION_CONDITIONS | 8 | B7–B14 | 8 |
| EntryConfirmOutcome HOLD_* | 4 | B15–B18 | 4 |
| US entry_holds | 4 | A18·A19·A20 + B26 | 4 |
| FILL_GATE_* | 3 | B27–B29 | 3 |
| DEFAULT_SCOUT_* (상수 4 = 게이트 2) | 4 | B23–B24 | 2 |
| KR_MIN_*_KRW | 2 | B21–B22 | 2 |
| retest_bypass_* | 2 | B19–B20 | 2 |
| 단건 6 | 6 | A14–A17 + B6 + B25 | 6 |
| **합계** | | **A 20 + B 29** | **49** |

### 판정 요약 (§3-M — 이 표가 owner 목표에 기여하는 방식)

- **전환 1순위 = B4 `RR_TOO_LOW`** — 실측 거절의 67.8%를 단독 점유하는 유일한 절벽이다.
- **2순위 = RVOL·거래대금 삼중 게이트**(B8 activation · B15/B16 X-1 · B2 risk) — 같은 사실을 세 층에서
  세 번 차단하면 √n 손실이 복리로 붙는다. 곱수 통합이 곧 표본 회복이다.
- **제거가 아니라 구현**(§3-M②): 이 표의 결론은 "무엇을 지울까"가 아니라 "**어떤 게이트를 사이즈
  곱수로 바꿔 표본을 되찾을까**"다. A 계열 20건은 손대지 않는다.
- **다음 작업(별도 SH 승격 필요)**: ①B4·B8·B15·B16 의 **유지율 r 실측** — 계측 배선은 2026-09-13
  완료(진입 단계 `gate_funnel.v1` 신설 + 스캔 단계는 기존 `reject_records` 재사용·중복 생산 0), 남은
  것은 **실가동 표본 축적**이다 ②r 확보 후 √n 환산(위 절차) ③곱수 설계 → 백테스트(표본 유지 확인) →
  strategy-reviewer 홀드아웃 3요소. **계측 없이 임계만 만지지 않는다**(§7-8②·⑤).

## 잔여 세부 계약

- watchlist re-intake가 모든 대상과 재시작에서 실제 커버되는지 실측한다.
- RVOL transient-None과 강도 bypass는 관측 빈도 없이 정책을 바꾸지 않는다.
- watcher 강등 축은 reason을 잃지 않고 entry event까지 전달한다.
- 시나리오가 없는 후보를 진입 가능한 것으로 날조하지 않는다.

## 완료 조건

필수 전략의 후보가 진입·대기·거절·만료 중 하나로 결정되고, 동일 입력의 양 런타임 결과와 이유가
일치하며 재시작 후에도 중복·유실 없이 복원돼야 한다.
