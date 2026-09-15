# stockbot/scenario — 시나리오(진입 계약서) 계층

후보(candidate)를 **"어디서 사고, 어디서 자르고, 어디서 팔고, 무엇이 깨지면 버리는가"** 의 좌표로 바꾸고,
그 좌표를 crash-only 큐에 적재해 진입 권위를 소유한다.

```
Candidate(스캔 산출) ─▶ thesis_classifier(논리 메타) ─▶ trade_plan(진입·손절·목표·R:R)
   ─▶ scenario_template(12가족 전투 양식) ─▶ scenario_intake ─▶ ScenarioQueue(원장)
   ─▶ entry/ 활성화·감시 ─▶ invalidation/rescue 로 갱신 또는 폐기
```

- 입력: `CandidateItem`(`stockbot/shared/contracts/candidate_schema.py`), 레벨 좌표(`stockbot/structure`), 플레이북 매트릭스(`stockbot/strategies/matrix.py`)
- 출력: `ScenarioRecord` 큐, 워치리스트 thesis 원장, intake 요약
- 소비자: `stockbot.app`(러너 루프), `stockbot.entry`, `stockbot.portfolio`, `stockbot.execution`, `stockbot.surface`, `stockbot.learning`, `stockbot.analysis`

## 모듈

| 파일 | 진입 함수/클래스 | 하는 일 | 소비자(실측) |
|---|---|---|---|
| `scenario_queue.py` | `ScenarioRecord` · `ScenarioState` · `is_legal_transition` · `ScenarioTransition` | 진입 전 상태의 crash-only 영속 원장. 불법 전이·zone 미도달 발주를 `ScenarioStateError` 로 차단 | `app`, `entry`, `portfolio`, `surface`, `learning`, `analysis` |
| `trade_plan.py` | `build_trade_plan` · `resolve_scenario_trigger` · `resolve_target_policy` · `resolve_structure_stop_floor` · `resolve_leg_split` | 진입 앵커·구조 스톱·목표·R:R·사다리 분할의 **단일 계산 지점** | `app`, `surface`, `learning`, `scripts` |
| `scenario_template.py` | `resolve_scenario_template` · `ScenarioTemplate` · `is_stale_breakout` · `chase_cap_pct_for` | 스캔/플레이북 → 12가족 전투 양식 매핑, 추격 상한·묵은 돌파 판정 | `app`, `entry`, `surface` |
| `thesis_classifier.py` | `classify_thesis` · `derive_scenario` · `derive_playbook_invalidation` | 후보의 패턴·플레이북·votes 에서 매매 논리 메타를 결정론적으로 도출 | `app`, `learning` |
| `scenario_intake.py` | `scenarios_from_candidates` · `candidate_to_scenario` · `reintake_latest_candidate_file` · `rescue_scenarioless_candidates` | 후보 파일 → 큐 적재(재기동 시 재인테이크 포함) | `app`, `surface`, `learning` |
| `scenario_matcher.py` | `build_scenario_match_set` · `project_candidate_for_playbook` | 후보 × 플레이북 전수 매치 집합 생성 | `app`, `analysis` |
| `invalidation.py` | `evaluate_invalidation` · `evaluate_candidate_invalidation` · `InvalidationStatus` | thesis 가 깨졌는지 tri-state 판정(유효/무효/판정불가) | `app` |
| `scenario_rescue.py` | `rescue_scenarioless_candidate` | 스캔 때 좌표를 못 낸 후보의 장중 stop 재산출 | tests |
| `preentry_rescenario.py` | `decide_preentry_rescenario` · `PreEntryAction` | 포지션 없는 레코드의 좌표 재작성 / 패턴 붕괴 ABORT | `surface` |
| `thesis_store.py` | `WatchlistStore` · `ThesisRecord` · `ThesisState` | 멀티데이 워치리스트 thesis 의 durable 원장(스캐너 side) | `app`, `surface`, `learning` |
| `thesis_tracker.py` | `update_thesis_tracking` · `build_thesis_text` | "어제의 논지"를 오늘 상태로 전이시키는 순수 상태기계 | `app` |
| `watchlist.py` | `evaluate_auto_registration` · `evaluate_removal` · `WatchlistPolicy` | 감시 대상 큐레이션 SSOT(자동 등재·해제 판정) | `app`, `surface`, `learning`, `analysis`, `scripts` |
| `us_scenario.py` | `build_us_scenario` · `UsScenario` · `UsShadowSizing` · `plan_cost_r` | 미장 후보 → 사다리 진입 계획(limit-only·구조 손절·1R) | `app`, `execution`, `analysis` |

## 계약·불변식

- **진입 권위는 시나리오 큐 하나**다. 후보 파일은 "오늘 감시할 계약서"이지 매수 신호가 아니다.
- 상태기계: `WATCH → APPROACH / RETEST_ARMED / IN_BAND → TRIGGERED → SUBMITTED_LEG1|2 → ENTERED_LEG1|2 → MANAGED`, 이탈은 `ABORTED`(무효화)·`EXPIRED`(TTL). terminal 3종은 재전이 불가.
- **TTL 축 = 거래일(STR-16)**: 큐 TTL 은 달력시간이 아니라 거래일 캘린더(`stockbot.markets.kr.calendar.kr_calendar`)로 센다 —
  `_TTL_TRADING_DAYS_BY_STYLE = {"SWING": 5}`(`STRATEGY.md` §4 "큐 TTL = 5 거래일" · STR-3 으로 DAY 1
  거래일 행 삭제), 만료 시각은
  "N 거래일 뒤 **같은 시각**". env `SCENARIO_TTL_TRADING_DAYS`. 캘린더 미상이면 같은 일수의 달력일로
  내려가고(항상 거래일 TTL 이하 = 보수) `scenario_ttl_calendar_unavailable` 을 1회 warn 한다.
  구성자가 `ttl_hours_by_style`/`default_ttl_hours` 를 **명시 주입**하면 그 시간 축을 존중한다(침묵 무시 금지).
- **진입 거래일(STR-16)**: `ScenarioRecord.entry_trading_date`(`YYYY-MM-DD` KST)는 `record_fire(leg1)` = 발주
  커밋 시점에 1회 각인되고 leg2/3 가 덮어쓰지 않는다. `handoff_to_manage` 가 `ScenarioTransition.entry_trading_date`
  로 운반하며, 관리층은 `kr_calendar.trading_days_between("KR", entry_trading_date, 오늘)` 로 보유 거래일 수를 센다.
- **좌표 규칙 테이블(STR-6)**: `trade_plan.playbook_coordinate_rules()` = playbook → (stop_source·stop_structure·
  버퍼·ATR 하한·깊이 상한·target_policy·무효화 어휘·템플릿) 1행 투영. 새 권위가 아니라 기존 SSOT 투영이며,
  `_validate_swing_coordinate_completeness()` 가 import-time 에 **스윙 7행** 전수 완전성(구조 스톱 선언 + 진입
  앵커와 분리 + 목표 어휘 + 구조 이탈 무효화 토큰)을 강제한다.
- **계획 스톱 floor(STR-6)**: `trade_plan.resolve_plan_stop_floor` = 눌림 C4 존 하단과 셋업 선언 구조 중
  **깊은 쪽**(진입 앵커는 존이 소유·손절 축만 깊은 쪽, 깊이 상한 `BREAKOUT_BASE_MAX_ATR` x ATR).
  provenance = `pullback_zone_lo` / `declared_deeper_than_zone` / `declared_too_deep`.
- **사건 기반 판정(STR-6)**: `invalidation.ScenarioVerdict` = YES / WATCH / DISCARD.
  `decide_scenario_verdict(report, reached_zone, expired, grade)` 가 라이브 축을 합성하고(DISCARD 3사유 =
  논지 무효화 > TTL > 등급 C), `ScenarioRecord.verdict` 는 **상태 축 투영**(ABORTED/EXPIRED=DISCARD ·
  TRIGGERED 이상=YES · 그 외 pre-position=WATCH)을 낸다. SKIPPED(평가 불가)는 절대 DISCARD 가 아니다.
- **zone 도달 전 발주 금지**(R4) — 위반 시 `ScenarioStateError`.
- `SUBMITTED_LEG*` 는 "제출 커밋·체결 미확정" 상태로 **중복 제출을 구조로 차단**한다.
- stop 은 **상향만** 가능하다(`preentry_rescenario` 는 stop 상향·좌표 재작성만 허용, 손실 회피용 확대 금지).
- 스토어 전체 손상은 `ScenarioStoreError` 로 fail-loud 하고, 개별 레코드 손상은 격리한다(빈 상태로 강등하지 않는다).
- 이 패키지는 주문을 내지 않는다. 발주는 `stockbot/execution` 단일 지점.

## 상태 파일 (`stockbot/shared/paths.py`)

| 자리 | 리졸버 | 계층 |
|---|---|---|
| 시나리오 큐 | `scenario_queue_path()` | `data/state` |
| 후보 파일 읽기 | `candidates_dir()` | `data/observe` |
| 인테이크 요약 | `intake_summary_path()` | `data/observe` |
| thesis 원장 | `watchlist_thesis_dir()` / 측정 코호트 `measurement_watchlist_thesis_dir()` (러너가 `WatchlistStore` 에 주입) | `data/learning` |

## 테스트

`tests/unit/` — `test_scenario_queue.py`, `test_scenario_intake.py`, `test_scenario_matcher.py`, `test_scenario_template.py`, `test_scenario_rescue.py`, `test_trade_plan.py`, `test_thesis_classifier.py`, `test_thesis_store.py`, `test_thesis_tracker.py`, `test_invalidation.py`, `test_rescenario.py`, `test_watchlist.py`, `test_us_scenario.py`

## 알려진 한계

- `RETEST_ARMED` 는 flag-gated · shadow-only 로 표기돼 있다(live 미생산). 현재 런타임 플래그 값은 `미확인`.
- `scenario_rescue.rescue_scenarioless_candidate` 의 직접 소비자는 테스트에서만 확인됐다(러너 경로는 `scenario_intake.rescue_scenarioless_candidates` 를 경유).

## 관련 문서

`../../ARCHITECTURE.md` · `../../STRATEGY.md` · `../../PLAN.md`
