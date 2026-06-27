---
description: 자체 deep-review 하니스(다관점 적대 자가검수·외부 전송 0·codex 대체 주력)를 호출한다. 인자=검수 대상(파일/모듈/diff)
---

너는 자체 **deep-review 하니스**(`.claude/workflows/deep-review.js`)를 호출해 다관점 적대 자가검수를 받는다.
외부 전송 0(Claude 서브에이전트)·codex/쿼터/인터넷 무관·항상 작동 = **codex 막힘의 주력 대체**.
구조: Attack(8 렌즈 + BLIND, loop-until-dry) → Refute(독립 skeptic, order-path는 3 다수결) → Completeness 비평.

## 대상
$ARGUMENTS
(비어 있으면 현재 작업 중인 변경. `git diff --name-only HEAD` + untracked 로 변경 파일을 먼저 확정해 **절대경로**로 만든다.)

## 1. focus 자동 판정 (대상 파일 경로 기준)
- **order-path**: `engine/risk/`·`engine/orchestration/runtime/`(order_loop·observe_loop·trade_journal_sink)·`engine/entry/`·`engine/position/`·`engine/activation/`·kill_switch·risk_sizer 등 실거래 주문/리스크/킬스위치 경로
  → 멀티보트 refute(3 skeptic 다수결)·고위험 렌즈 effort 상향·3라운드 loop-until-dry 자동 적용(검수 강도 최상)
- **scanner-side**: `engine/discovery/`·`engine/signals/`·`engine/ranking/`·`engine/measurement/`·reject_tracker·신호/측정/스코어링
- **general**: 그 외
혼재 시 가장 위험한 쪽 선택(order-path > scanner-side > general).

## 2. 호출
```
Workflow({
  scriptPath: "/Users/ljm/STOCKBOT_V3/.claude/workflows/deep-review.js",
  args: {
    files: [<대상 절대경로들>],
    context: "<무엇을 하는 코드 + 지켜야 할 계약/불변식. ⚠️ 저자의 결론·'안전하다/by design' 식 자기평가는 절대 넣지 말 것 — 적대 프레이밍·anchoring 차단(internal_review.md §7-5)>",
    design_refs: [<관련 flow/NN/plan·SSOT 절대경로, 있으면>],
    focus: "<order-path|scanner-side|general>"
  }
})
```
Workflow 는 백그라운드로 돌고 완료 알림이 온다. `/workflows` 로 진행 관찰 가능.

## 3. 결과 처리 (맹신 금지 — 원칙 A/E)
- 반환된 `confirmed` 각 항목을 **실코드 grep/Read 로 직접 대조**해 진짜만 채택(라벨·severity 신뢰 금지). 채택·기각 각 1줄 근거.
- `completeness` 의 미검토 차원·미검증 주장·잔여위험을 보고에 포함.
- **모델-독립 한계 정직 표기**: deep-review = 맥락-독립이나 모델-독립 아님(같은 Claude 계열). order-path 고위험 confirmed 는 codex Bash(`codex exec --sandbox read-only`) 교차를 가능하면 가산(살아있을 때·모델독립·internal_review.md §3). 막혀 있으면 verdict 에 "no model-independent cross" 명시.

## 4. 보고
confirmed(severity 순)·refuted 수·completeness 잔여위험·채택/기각 근거 1줄씩. order-path 면 "검수 강도 최상(멀티보트·loop-until-dry)" 표기.
