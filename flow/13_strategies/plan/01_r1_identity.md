# R1 — 정체성 통일 구현 스펙 (strategy_id 저널 1급화 + live None거부 미러)

> R-트랙 SSOT = `docs/phases_detail.md` §R. 불변식 ④(정체성 키=strategy_id 단일) 집행.
> 작성 2026-07-03 (Fable 설계 → opus 구현). 전부 additive·기존 동작 기본 byte-identical.
> order-path 접촉(order_loop 제출 게이트 1블록) → 구현 후 v3-safety-reviewer 필수.

## 왜 (1줄)

성과를 귀속하는 키(setup_archetype=playbook)와 정책을 조회하는 키(strategy_id)가 달라
전략별 net-R 판정이 불가능하고, live는 strategy_id=None 진입을 허용해 좀비 패턴(7/03 shadow
만석 사고의 근본 구조)이 live에 잔존한다.

## 변경 4건 (전부 실측 file:line — 2026-07-03 대조 완료)

### 1. `engine/shared/contracts/trade_journal.py` — EntrySnapshot.strategy_id 1급 필드
- `EntrySnapshot`(line 197)에 `strategy_id: str | None = None` 필드 추가(`setup_archetype` 옆).
- `to_dict()`에 `"strategy_id": self.strategy_id` 추가.
- `from_dict()`에 `setup_archetype`(line 263)과 동일 패턴: `d.get("strategy_id") if isinstance(d.get("strategy_id"), str) else None` → **구 레코드(키 부재)=None, honest 하위호환**.

### 2. sink 양쪽 스탬프
- **live** `engine/orchestration/runtime/trade_journal_sink.py` `_build_entry_snapshot`(~line 323):
  이미 추출하는 `_strat = getattr(dec, "strategy_id", None)`을 `EntrySnapshot(strategy_id=_strat, ...)`
  1급 필드로 전달. 기존 `feature_snapshot["strategy_id"]` 기입은 **유지**(기존 소비자 무파괴 — 제거는 후속).
- **shadow** `engine/orchestration/runtime/shadow_lifecycle.py` ENTRY_SNAPSHOT 조립(~line 1217-1243,
  setup_archetype native 스탬프 지점): ShadowPosition/Position에 이미 있는 `strategy_id`를 동일하게
  1급 필드로 스탬프. (shadow는 `_open`에서 None 진입이 이미 거부되므로 항상 non-None이어야 정상 —
  방어적으로 있는 값 그대로 전달, 날조 금지.)

### 3. cohort strategy_id 축 (additive)
- `engine/shared/quant/trade_journal_cohort.py` `build_cohort_stats`(line 101): 그룹 키 추출을
  파라미터화 — `key_fn: Callable[[ClosedTrade], str | None] | None = None`(기본 None=현행
  `t.entry.setup_archetype`, 기존 콜사이트 byte-identical). key None인 trade는 현행과 동일하게
  honest-skip. `CohortStats.setup_archetype` 필드는 "generic cohort key"임을 docstring에 명시
  (직렬화 호환 위해 필드명 유지 — 개명은 후속).
- `engine/exit_attribution/cohort_report.py` `build_cohort_report`(line 85): 기존 archetype 섹션
  **불변** + 신규 `"strategy_cohorts"` 섹션 추가 = `build_cohort_stats(trades, key_fn=lambda t:
  t.entry.strategy_id)`. 구 레코드는 strategy_id=None → 자동 skip(빈 리스트 허용).

### 4. live order_loop — strategy_id=None 진입 거부 미러 (order-path·유일한 행동 변경)
- `engine/orchestration/runtime/order_loop.py` `_evaluate_and_submit_entry`: `decision`(line ~2130
  `rt.decider.decide(...)`) 이후, `_submit_entry_buy`(line ~2156) **직전**에 게이트 1블록:
  ```python
  if decision.is_entering and decision.strategy_id is None:
      # shadow `_open`(shadow_lifecycle.py:641-653 shadow_entry_reject_no_strategy)와 동형 미러:
      # strategy_id 없는 포지션은 eod_flatten·anticipatory·전략별 manage 어느 정책도 못 받아 좀비화.
      log.warning("entry_reject_no_strategy", extra={"symbol": symbol, "playbooks": [...]})
      return eval_row, EntrySubmissionRow(symbol=symbol, submitted=False,
          action=decision.action.value, reason="no_registered_strategy")
  ```
- would_trigger 계산(line 1986-1989)·EntryEvalRow 의미는 **무변경**(shadow도 거부를 book 진입
  시점에 하므로 측정 semantics 미러 유지). RiskEngine·kill_switch·decider 무접촉.
- 현재 writer/schema/registry 게이팅으로 미등록 playbook은 실전 도달 불가(2026-07-03 검수 S3) —
  이 게이트는 라이브 점화 전 defense-in-depth 요구사항의 집행이다.

## 테스트 (신규 — 기존 4744 회귀 0)

1. trade_journal: strategy_id round-trip(to_dict/from_dict) + 구 dict(키 부재)→None.
2. sink live: `_build_entry_snapshot` 1급 필드 스탬프 + feature_snapshot 키 병존.
3. shadow: ENTRY_SNAPSHOT에 strategy_id 1급 필드 존재.
4. cohort: key_fn 기본=현행 결과 동일(회귀) + strategy_cohorts 그룹핑·None skip.
5. order_loop: is_entering ∧ strategy_id=None → submitted=False·reason=no_registered_strategy /
   등록 playbook → 현행과 동일 제출(그 외 경로 diff 0).

## 경계 (금지)

- RiskEngine·kill_switch·EntryDecider·watcher·activation 수정 금지.
- order_loop 변경 = 위 게이트 1블록만. shadow_lifecycle 변경 = 스냅샷 필드 전달만.
- shared/candidates 스키마 무접촉. 완료 = pytest 전체 green + ruff clean.

## 후속(이번 스코프 아님)

- spec_hash(전략 파라미터 스냅샷 해시) 저널 스탬프 — prior 조정 세대 구분(원칙 F 제안, 대표님 결정 대기).
- feature_snapshot["strategy_id"] 중복 제거 + CohortStats 키 필드 개명.

## 검수 결과 (2026-07-03 v3-safety PROVISIONAL-PASS · self-reviewed, no cross-model)

- S0/S1/S2 = 0 · 불변식 7/7 TRUE. S3 4건: ①shadow arm-시점 게이트 비대칭 → R2 스펙 이월
  ②PULLBACK+None 테스트 갭 → **반영 완료**(test_pullback_limit_entry_rejected_when_no_strategy_id)
  ③key_fn×by_grade 동시 지정 미강제 → **반영 완료**(ValueError fail-loud+테스트)
  ④**[라이브 점화 체크리스트]** 구버전 run의 in-flight resting LIMIT이 재시작 후 체결되면
  strategy_id=None 포지션 생성 가능(게이트=신규 제출만) — 점화 전 sidecar/OSM 잔존 주문 strategy_id
  전수 확인 필요(pre-existing·봇 정지 중 표본 0).
