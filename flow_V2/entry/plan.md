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

## 잔여 세부 계약

- watchlist re-intake가 모든 대상과 재시작에서 실제 커버되는지 실측한다.
- RVOL transient-None과 강도 bypass는 관측 빈도 없이 정책을 바꾸지 않는다.
- watcher 강등 축은 reason을 잃지 않고 entry event까지 전달한다.
- 시나리오가 없는 후보를 진입 가능한 것으로 날조하지 않는다.

## 완료 조건

필수 전략의 후보가 진입·대기·거절·만료 중 하나로 결정되고, 동일 입력의 양 런타임 결과와 이유가
일치하며 재시작 후에도 중복·유실 없이 복원돼야 한다.
