# R3 — TradePlan 단일화 구현 스펙 (build_trade_plan 순수함수 + D3 사다리 이 계약 위)

> R-트랙 SSOT = `docs/phases_detail.md` §R. 불변식 ⑤(같은 기하 계산은 한 곳)의 완결 +
> D3(사다리·앞당김)의 상위 계약. 작성 2026-07-03 (Fable 설계). 전제 = R2 커밋 완료.
> **D3 자체의 상세 명세·분기표·확인포인트 = `flow/13_strategies/01_IMPL_SPEC.md` 단계 3이 SSOT** —
> 이 문서는 그 plan 생성부를 L1 순수함수로 귀속시키는 계약만 추가한다(중복 서술 금지).

## 왜 (1줄)

진입 기하(진입 앵커·구조 스톱·목표)가 스캐너(derive_scenario)와 트레이더(watcher+sizer)에서
이중 계산되고, D3 사다리가 착수되면 세 번째 계산 지점이 생긴다 — 계산을 L1 한 곳으로 모은다.

## 슬라이스 (각각 pytest green)

### R3-S1 — `engine/strategy/trade_plan.py` 신설 (pure·trade-inert)
- `TradePlan`(frozen dataclass): `entry_anchor: float | None`·`plan_stop: float | None`·
  `target: float | None`·`rr: float | None`·`basis: str | None`·`legs: TranchePlan | None`
  (v1 단일 진입 = legs None — 사다리는 S2에서 채움). **과추상화 금지** — 동적 수정(선제손절·앞당김)
  은 기존 순수 decider가 담당하고 TradePlan은 동결 계획만 운반.
- `build_trade_plan(spec: StrategySpec | None, key_levels, *, daily_atr, last_price, ...) ->
  TradePlan`: 현 `thesis_classifier.derive_scenario`(engine/ranking/thesis_classifier.py:267-303)·
  `_scenario_target`(:248-264)·`resolve_scenario_trigger`의 **기하 수학을 이 모듈로 이동**하고
  스톱은 `resolve_stop_source_level`(D0) 우선 + 현행 `_K_STOP_ATR` 폴백 — 값·순서 verbatim
  (행동 byte-identical 게이트).
- `derive_scenario`/`classify_thesis`는 **thin adapter로 축소**(build_trade_plan 호출 → 기존 반환
  형태 유지). 스캐너 산출 scenario_* 값이 전후 동일함을 EQUAL 테스트로 핀(대표 케이스: 9 playbook
  × 레벨 유/무 — 기존 thesis_classifier 테스트 무수정 green이 1차 증명).
- 의존 방향: engine/strategy → engine/entry(tranche_plan)·engine/shared 허용. **engine/ranking·
  engine/activation import 금지**(역방향 — 그쪽이 strategy를 import).

### R3-S2 — D3 사다리 + 2차 앞당김 (shadow 전용)
- **명세 = 01_IMPL_SPEC 단계 3 verbatim 집행**(변경 명세 1~3·분기표·확인포인트 전부). 단 하나의
  수정: plan 생성부(zone_hi/zone_lo legs·plan_stop=zone_lo−buffer×ATR·60/40)는 observe에서 직접
  조립하지 말고 `build_trade_plan(..., ladder=zone)` 경유로 — TranchePlan 조립·검증은 기존
  `build_tranche_plan`(engine/entry/tranche_plan.py) 위임(불변식 기계 강제 재사용).
- property 테스트 3종(IMPL_SPEC 지정): 1R 고정(모든 체결 조합 Σqty×(entry−plan_stop) ≤ 계획 리스크)·
  가격 내림차순·수량 비증가.

### R3-S3 — 검수 (강도 최상)
- v3-safety-reviewer(fable) + deep-review order-path 렌즈(IMPL_SPEC §검수 표: D3 = 진입·회계 최상).
  shadow 전용이나 회계(Position rebuild·가중평균 entry·raise-only stop)가 measurement 신뢰의 근간.

## 경계

- live order_loop 무접촉(D3 v1 = shadow 전용·주문 0). RiskEngine·kill_switch 무접촉.
- 스캐너 scenario_* 계약 필드·값 불변(계산 위치만 이동). candidate_schema 무접촉.
- ShadowBook plans 상태는 D7 영속 왕복 필수(IMPL_SPEC 분기표 "재시작" 행).
