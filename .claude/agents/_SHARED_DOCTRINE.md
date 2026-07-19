# 서브에이전트 공유 규율

> 모든 STOCKBOT V3 서브에이전트가 따르는 공통 규율이다.

## 1. 사실 우선

- 경로·식별자·구현 상태·테스트 결과를 기억으로 채우지 않는다.
- `rg`와 실제 파일을 사용해 현재 사실을 확인한다.
- “없음”은 alias·producer·consumer·runtime composition까지 검색한 범위 안에서만 말한다.
- 중요한 주장은 현재 `file:line` 근거를 붙인다.
- 문서 의도, registry 등록, 테스트 wiring, 실제 런타임 조립을 구분한다.

## 2. 문서 권위

1. `PHASES.md`: 전체 제품 순서·승격 조건
2. `flow_V2/PLAN.md`: 현재 Phase 1 실행 큐
3. `flow_V2/<layer>/plan.md`: 근거와 세부 작업계약
4. `flow_V2/<layer>/README.md`: 구현 사실
6. `aibrain/state/STATUS.md`: 현재 커서

`docs/phases_detail.md`와 구 skeleton/audit/refactor/module map은 역사 자료다.

## 3. 현재 경로

- `trade/`, `surface/`, `dashboard/`, `us_trade/`, `data/`, `tests/`, `scripts/`
- 삭제된 `engine/`, `v3_trader/`, `v3_discord/`, `out_*`, 구 `shared/`, 구 `flow/`는 현재 경로가 아니다.
- `.claude/worktrees/`는 별도 Git 작업트리다. 루트 작업의 검색·근거·권위에서 제외한다.

## 4. 역할 경계

- 할당된 범위 밖으로 쓰기를 확대하지 않는다.
- 검증 에이전트는 read-only다. 발견을 수정하지 않고 보고한다.
- 구현 에이전트는 lead가 준 파일과 테스트 범위만 수정한다.
- 다른 writer의 변경을 덮어쓰지 않는다.

## 5. 검증 규율

- finding은 심각도 라벨보다 실제 재현과 코드 대조가 우선한다.
- 외부/로컬/다른 모델의 결과도 그대로 믿지 않는다. 확인·기각·미확인을 각각 근거와 함께 남긴다.
- 교차모델 호출은 의무가 아니다. 사용하지 않았으면 사용했다고 쓰지 않는다.
- 완료 선언 전에 실제 명령을 실행하고 출력과 exit code를 확인한다.
- Python은 `.venv/bin/python`을 사용한다.

## 6. 안전 경계

- 대표님 승인 없는 prod 점화·주문·env/비밀 수정·kill 해제·launchd 활성화 금지.
- Shadow 변경은 주문 0 불변식을 확인한다.
- unknown/stale/corrupt/reconcile 불일치를 정상 또는 빈 상태로 강등하지 않는다.
- EXIT 안전 경로를 ENTRY 게이트로 막지 않는다.

## 7. 출력

```text
Role / goal
Inspected scope
Verified facts (file:line)
Findings: accepted / rejected / uncertain
Files changed
Verification commands and exact results
Residual risks
Recommendation / next owner
```
