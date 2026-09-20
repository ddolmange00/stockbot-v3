# 04 POSITION MANAGEMENT — Discussion Baseline

현행 목표: scenario/playbook에 귀속된 포지션을 시장·공시 입력에 적응시키며 stop 상향, ladder, TP, 보유기간/재평가를 관리한다. 현행 계획에는 starter+ladder, 실적일 강제 재평가, next/hard review, SWING 보유 상한 등이 포함된다.

## 책임
진입 후 `HOLD / ADD / REDUCE / EXIT` 의사결정. 주문을 실제 체결하는 것은 EXECUTION.

## 상태 초안
`OPEN_STARTER → BUILDING → FULL → PROTECTING → REDUCING → EXIT_PENDING → CLOSED`
예외: `EVENT_REVIEW / INVALIDATED / STALE_PROTECTED`.

## 입력
originating scenario/revision, price structure, stop source, MFE/MAE, market/sector regime, earnings/event state, option/corporate evidence(검증 시), portfolio exposure.

## 행동
stop raise, add eligibility/quantity request, partial TP, trailing, time stop, regime/event exit, full invalidation exit.

## 원칙
- 최초 thesis/scenario와 현재 상태의 차이를 기록.
- 손절/익절/추매 규칙은 playbook과 PM policy를 분리해 ablation 가능하게.
- 보유 중 LLM 해석은 context일 뿐 단독 주문 authority 금지.

## 토론 필요
support/resistance SSOT, add ladder, TP ladder, trailing, regime exit, event handling.


## MASTER EXTRACT — Position Event / Thesis / Tranche
Open Position은 originating strategy/scenario의 가격·구조·event dependency를 계속 관찰한다. 공시/뉴스/실적 등 material event는 Event Intelligence가 triage/해석하고 Position/Scenario 재평가를 깨운다.
LLM 해석은 단독 청산 authority가 아니다.

장기/Accumulation position에서 negative event는 가격하락만으로 자동 SELL하지 않고 thesis impact를 `TEMPORARY_WEAKNESS / THESIS_WEAKENING / THESIS_BREAK / CATASTROPHIC`으로 분리해 PM에 전달한다.

`Tranche Deferral`: 악재/불확실성으로 예정 tranche를 skip/defer할 수 있다. 더 낮은 가격에 도달했다는 이유만으로 deferred 물량을 자동 합산하지 않고 thesis/structure를 재확인한 뒤 capital plan을 다시 계산한다.

Position Manager는 HOLD/ADD/REDUCE/EXIT intent를 만들되 Risk layer가 단순 시장 흔들림만으로 originating strategy를 뒤집지 않는다. 구조적 invalidation/material thesis change/system decision-unsafe state는 별도 취급한다.
