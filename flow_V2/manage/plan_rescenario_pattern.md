# 보유 중 시나리오 재작성 (P-RS · 재진입 0)

> **상태**: P-RS-1+2+**당일축** (2026-07-15)  
> **원 포인터**: [plan.md](plan.md) §11-7 · `strategy_spec` promote 맵  
> **상위**: [PLAN.md](../PLAN.md) Phase P · red line = raise-only / 1R / anti-martingale / 재진입 금지

---

## 0. 한 줄 고정 (혼동 금지)

```
#20 승격  ≠  P-RS 재시나리오
틱·MFE·lean·bars_held     구조 재판정 → target/structure 상향만
(style DAY→SWING, EOD 면제)

P-RS 이중축
├─ 단타/당일 (style DAY|INTRADAY) → 당일 구조 축  (분봉·day·VWAP·ORB)
└─ 스윙 홀딩 (style SWING)       → 완료 일봉 패턴 축  (차트패턴 16종)
```

| | **#20 승격** | **P-RS 당일 구조** | **P-RS 일봉 패턴** |
|---|---|---|---|
| 누가 | 수익 단타 | 단타·당일 보유 | 스윙 보유 |
| 입력 | 틱 가격·MFE·lean·`bars_held` | `day_low/high`·`vwap`·`orb_*`·`live_swing_low` | 완료 일봉 `detect_*` |
| 출력 | style=SWING + strategy_id | target/structure **상향** | target/structure **상향** |
| 재진입 | 없음 | 없음 | 없음 |
| 일봉 필요 | **아니요** | 아니요 | **예** |
| 코드 | `should_promote_to_swing` | `intraday_reeval` | `pattern_reeval` |

---

## 1. 문제

| 사실 | 위치 |
|---|---|
| 차트패턴 16종 = 스캔 슬롯 때만 | adapters/chart_patterns |
| 진입 후 target/structure 동결 | Position |
| #20 승격 = 틱 게이트(일봉 무관) | dynamic_manage · min_bars=0 당일 허용 |
| 완료 일봉만 쓰면 단타 장중 구조 안 움직임 | owner 지적 2026-07-15 |

---

## 2. 축별 계약

### 2-1. 당일 구조 축 (`trade/manage/intraday_reeval.py`) — 단타/당일

입력(caller 주입 · decider fetch 0):

| 필드 | 출처 | 역할 |
|---|---|---|
| `day_low` / `day_high` | PriceSnapshot 틱 | 당일 레인지 지지/저항 |
| `vwap` | snapshot | 가격 위일 때만 지지 후보 |
| `orb_low` / `orb_high` | 진입 동결 또는 라이브 | ORB 구조 |
| `live_swing_low` | `compute_intraday_swing_low`(분봉) | 진입 TF 스윙 저 |

규칙:

- support = entry 미만 후보 중 **최고**(타이트 floor)
- target = entry·price 위 후보 중 **최고**
- failed = price < day_low|orb_low|swing_low (v1 강제청산 아님)
- 출력 형태 = `PatternReevalSnapshot` (decide 계약 공유)

### 2-2. 일봉 패턴 축 (`trade/manage/pattern_reeval.py`) — 스윙 홀딩

- 완료 일봉만(오늘 partial 제외)
- measured-move = 어댑터 `_measured_move_target` 동일 공식
- **단타 경로에서는 선택되지 않음** (`select_rescenario_snapshot`)

### 2-3. 라우팅 (`select_rescenario_snapshot`)

| style_at_entry | 스냅샷 |
|---|---|
| DAY / INTRADAY | `reeval_intraday_structure(...)` only |
| SWING | `daily_pattern` only (None → inert) |
| 미상 | 일봉 있으면 일봉, 없으면 당일 |

### 2-4. `decide_rescenario` (공통)

우선순위: RAISE_TARGET > RAISE_STRUCTURE > PATTERN_FAILED > HOLD  
사유: `intraday_*_raise` | `pattern_*_raise` (축 구분 로그)

---

## 3. 비목표

- 신규 BUY / stop 인하 / 1R 확대  
- #20 과 P-RS 혼용 게이트  
- 전 유니버스 틱 패턴 버스  
- 단타에 완료 일봉 차트패턴 강제

---

## 4. 슬라이스 상태

| ID | 내용 | 상태 |
|---|---|---|
| P-RS-1 | pure pattern + decide + RESCENARIO action | ✅ |
| P-RS-2 | 일봉 piggyback + shadow/live apply | ✅ |
| **P-RS-day** | 당일 구조 축 + 스타일 라우팅 + 문서 분리 | ✅ |
| **P-RS-day-b** | ORB Position/intent 영속 · `get_intraday_swing_low` TTL 주입 | ✅ |
| **P-RS-3** | 패턴→strategy 재매핑 · pre-entry 큐 재작성/ABORT | ✅ |

---

## 5. 검증

- `test_intraday_reeval.py` — 축 분리·단타 day_low 상향·스윙은 일봉만  
- `test_prs_orb_swing_persist.py` — ORB store 왕복·manage 주입·스윙 저 우선  
- `test_rescenario*.py` — 일봉 축 회귀  
- 승격 테스트 — P-RS 와 독립 (`promote_min_bars_held=0`)

---

## 6. 잔여 위험

| 위험 | 해소 | 귀속 |
|---|---|---|
| 분봉 fetch 비용 | TTL 90s 캐시 · 보유 종목만 · fail-soft | KisIndicatorFeed |
| 당일 target=day_high 과민 | 승자 MFE 게이트 유지 · shadow 관측 | shadow |
| PATTERN_FAILED 과민 | v1 청산 안 함 | #6 결합 후속 |
| crash rebuild 시 ORB | OpenBuyIntent.orb_* 영속 | position_store |

### P-RS-day-b 스탬프 경로

| 경로 | ORB 출처 |
|---|---|
| live decide | `candidate.key_levels.orb_low/high` → EntryDecision → Position |
| live ladder leg1 | 동일 key_levels |
| OpenBuyIntent | decision.orb_* (crash rebuild 보존) |
| shadow `_open` | provenance `orb_low/high` (후보 동결) |
| manage ctx | `position.orb_*` + `indicators.get_intraday_swing_low` |

## 7. P-RS-3 상세

### 7-1. 패턴 → strategy 재매핑 (보유 중)

| | |
|---|---|
| 모듈 | `trade/manage/strategy_remap.py` |
| 조건 | style=SWING ∧ MFE≥thr ∧ 태그 맵 히트 ∧ 현재 strategy 와 다름 |
| 출력 | `PositionAction.RESCENARIO` + `new_strategy_id` (target/structure 와 병행 가능) |
| 적용 | shadow/live 복합키 rekey (PROMOTE 동형 · 충돌 시 strategy 유지) |
| 단타 | 거부 (#20 승격 전담) |

### 7-2. pre-entry 시나리오 큐 재작성

| | |
|---|---|
| pure | `trade/entry/preentry_rescenario.py` |
| store | `rewrite_preentry` · `abort_preentry` · `rewrite_preentry_pass` |
| 규칙 | stop/target **상향만** · entry1 불변(추격 금지) · fired_legs 있으면 거부 |
| ABORT | bearish_risk · price&lt;stop → terminal + 쿨다운 |
| observe | `ScenarioReloader.advance` 후 당일 구조 스냅샷으로 1-pass |
| 일봉 패턴 pre-entry | 스캔 re-enqueue 가 주 경로(틱 패스는 day/vwap) |
