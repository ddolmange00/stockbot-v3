# R2 — 선언 완결·분산 테이블 흡수 구현 스펙 (playbook 테이블 3개 → StrategySpec 파생)

> R-트랙 SSOT = `docs/phases_detail.md` §R. 불변식 ⑤(같은 기하 계산은 한 곳) 집행.
> 작성 2026-07-03 (Fable 설계). 전제 = R1 커밋 완료. **값 이식은 전부 기존 테이블 verbatim —
> 행동 byte-identical이 게이트**(파생==기존 EQUAL 테스트 선행 후 치환).

## 실측 사실 (2026-07-03 직접 대조 — 설계 근거)

1. `watcher._PLAYBOOK_SPEC`(engine/activation/watch/watcher.py:38-48): playbook → (Archetype enum,
   트리거 소스 체인). 9 playbook.
2. `thesis_classifier._SCENARIO_GEOMETRY`(engine/ranking/thesis_classifier.py:37-47): playbook →
   (archetype 소문자 라벨, 진입 소스 체인). **투영 규칙 성립(9/9 검증)**: scenario 체인 =
   watcher 체인에서 `snapshot.*` 항목 제거 (스캐너에 라이브 시세 부재 — 유일 차이 =
   INTRADAY_VWAP_RECLAIM: watcher ("snapshot.vwap","key_levels.vwap") → scenario ("key_levels.vwap")).
3. `ActivationPolicy`(engine/ranking/activation_policy.py:36-68): `universal`(전 후보)·
   `by_candidate_type`(후보 분류 축 — 전략 아님)·`by_playbook`(전략 축, 9 playbook). **흡수 대상 =
   by_playbook만.** universal/by_candidate_type은 잔류(전략-불문 스캐너 정책).
4. 미러 사유("프로세스 경계 import 금지", thesis_classifier.py:30-36 주석)는 engine/ 통합 이전
   유물 — 현재 watcher(engine/activation)·thesis(engine/ranking) 모두 engine/strategy import 합법
   (PLAYBOOK_ORDER가 engine/shared/contracts에서 양쪽 import되는 동일 패턴).
5. 순환 import 주의: `Archetype` enum은 watcher 소유 — strategy_spec이 watcher를 import하면 안 됨
   (watcher가 파생 시 strategy_spec을 import할 것이므로). **StrategySpec.archetype(str)이 이미
   존재하므로 enum 변환은 watcher 쪽 파생 시점에**(`Archetype[spec.archetype]` 또는 value 매핑 —
   기존 드리프트 가드가 어휘 일치를 이미 강제).

## 변경 (3 슬라이스 — 각각 pytest green 유지)

### 슬라이스 1 — StrategySpec 필드 신설 + 파생 함수 (치환 없음)
- `engine/strategy/strategy_spec.py`: StrategySpec에 `trigger_chain: tuple[str, ...] = ()`·
  `activation_required: tuple[str, ...] = ()` 추가. 레지스트리 8전략에 기존 테이블 값 **verbatim
  이식**(S03d/S03s는 동일 체인 ("support",) — 실측 일치). 파생 함수 3개(순수):
  - `derive_watcher_spec() -> dict[str, tuple[str, tuple[str, ...]]]` — playbook → (archetype str, trigger_chain)
  - `derive_scenario_geometry() -> dict[str, tuple[str, tuple[str, ...]]]` — 위에서 `snapshot.*` 제거 + 소문자 라벨
  - `derive_activation_by_playbook() -> dict[str, tuple[str, ...]]`
- **EQUAL 테스트 3종 신설(이 슬라이스의 전부)**: 파생 결과 == 기존 리터럴 테이블(원소·순서까지).
  하나라도 불일치 → STOP·보고(강행 금지).

### 슬라이스 2 — 소비자 치환 (EQUAL green 후에만)
- watcher: `_PLAYBOOK_SPEC` 리터럴 → 모듈 로드 시 `derive_watcher_spec()`에서 구축(Archetype enum
  변환 포함). activation_policy: `by_playbook` default_factory → `derive_activation_by_playbook()`.
  thesis_classifier: `_SCENARIO_GEOMETRY` → `derive_scenario_geometry()`.
- 기존 드리프트 가드 테스트는 삭제하지 말고 **파생 일관성 테스트로 전환**(이제 항등이 구조적으로
  보장됨을 문서화하는 anchor — 파생 로직 회귀 감지용).

### 슬라이스 3 — 리터럴 제거·주석 정리
- 리터럴 테이블 3개 삭제, thesis_classifier의 유물 미러 주석을 파생 참조 주석으로 교체.
  "신규 전략 추가 = strategy_spec 레지스트리 1곳 + firewall pin 동커밋"을 13/00_OVERVIEW에 반영.

## 테스트·게이트

- 슬라이스 1 EQUAL 3종 → 슬라이스 2 후 전체 pytest(기존 watcher/activation/thesis/드리프트 테스트
  전부 무수정 green이 byte-identical의 증명) → 슬라이스 3 후 재확인 + ruff.
- order-path 간접 접촉(watcher는 order_loop 소비) → v3-safety 검수 1회(치환 완료 후).

## 경계

- 테이블 **값** 변경 절대 금지(구조 이동만). watcher 트리거 판정 로직·activation_engine 평가
  로직 무접촉. candidate_schema PLAYBOOK_ORDER 무접촉. universal/by_candidate_type 무접촉.

## 이월 항목 (R1 검수 S3-1)

- shadow `consider_arm_limit`(shadow_lifecycle.py:499-560)에 strategy 게이트 부재 — None-strategy
  후보가 pending ARM으로 committed 슬롯을 점유한 뒤 체결 시점(`_open`)에야 거부됨. live는 R1부터
  제출 시점 거부라 PULLBACK 경로의 거부 *시점*이 비대칭. R2에서 arm-시점 게이트 미러 추가 검토
  (도달 불가 후보 한정이라 S3·행동 변경은 shadow 전용).
