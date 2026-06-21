# 구현계획 — entry/* (← trader/entry) ★order-path 최고위험

> Stage 08 entry 첫 유닛. 진입 결정(EntryDecider)·limit_reaper·tranche_plan 패키지 byte-identical 이동. 검수 강도 최상.
> 자료조사: 코드분석 + 기존 substrate research 참조.

## 대상 (패키지 통째)
`v3_trader/entry/`{__init__(10)·entry_decider(248)·limit_reaper(159)·tranche_plan(435)}: EntryDecider·DeciderParams·
TriggerIntent·SizingResult 등. entry_decider 외부 의존=**전부 engine.\***(activation.activation.models·risk.models·
risk_sizer·shared.contracts.entry_decision_schema·utils)=**과도기 ref 0**(activation/risk 이미 이동). entry는 models.py 없음→flat.

## 순환·과도기 해소
- **engine.activation.watch{models,watch_queue,watcher}가 v3_trader.entry.entry_decider(TriggerIntent) 소비** → 이동 시
  engine→engine **해소**(watch 과도기 ref 1 제거). 순환 0 검증(activation.activation.models·risk가 entry/watch 역참조 0).

## 직접 소비처 (order-path 최고)
- **order_loop.py:109**(DeciderParams·EntryDecider·TriggerIntent)·observe_loop:75(TriggerIntent)·orchestrator·observe_scheduler·
  watch 3파일·tests 다수. 16 import 사이트.

## 방식
1. `git mv v3_trader/entry engine/entry`(패키지 dir 통째·engine/entry 신설=git mv가 생성).
2. 재배선 `v3_trader.entry` → `engine.entry`(dot+슬래시·소비처 16 + watch 3 + intra).
3. **로직 변경 0**. veto/EXIT/합성스톱 무접촉.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh) + /codex-redteam 둘 다**(order_loop import 변경·EntryDecider
계약·trigger/sizing 동작·watch ref 해소·순환 0·동작 불변) + drift audit.

## 완료 (Stage 08 첫 유닛 · 커밋 예정)
- 이동: entry 패키지 4파일 `git mv` → engine/entry(entry_decider R100·나머지 import-string만·로직 byte-identical). 재배선 16+watch 3.
- **watch 과도기 ref engine→engine 해소**(watch{models,watch_queue,watcher}→engine.entry.entry_decider).
- 검증: import smoke OK(order_loop/watch intact) · pytest 4331 회귀 0 · ruff clean(11) · drift audit 통과.
- **Codex /codex-safety + /codex-redteam(xhigh)**: migration 자체 **clean**(diff import-only·잔여 0·순환 0·로직 byte-identical).
  B-1 MAJOR=이동 무관 pre-existing→**§5b-L**(맹신 금지 ①사실=entry_decider:185 else→IMMEDIATE·trigger None/"bogus" fail-OPEN
  ②현 Watcher enum 반환→production 미도달·byte-identity 우선 기각·order-path fail-open이라 MAJOR 등록·권고 fail-closed).
## 다음
08/execution(kis_order_client 등 11파일·파일별 루프).
