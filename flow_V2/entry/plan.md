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

## 잔여 세부 계약

- watchlist re-intake가 모든 대상과 재시작에서 실제 커버되는지 실측한다.
- RVOL transient-None과 강도 bypass는 관측 빈도 없이 정책을 바꾸지 않는다.
- watcher 강등 축은 reason을 잃지 않고 entry event까지 전달한다.
- 시나리오가 없는 후보를 진입 가능한 것으로 날조하지 않는다.

## 완료 조건

필수 전략의 후보가 진입·대기·거절·만료 중 하나로 결정되고, 동일 입력의 양 런타임 결과와 이유가
일치하며 재시작 후에도 중복·유실 없이 복원돼야 한다.
