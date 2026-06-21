# 구현계획 — risk/risk (← trader/risk) ★order-path 최고위험

> Stage 07 risk 첫 유닛. RiskEngine·kill_switch·trading_arm 패키지 byte-identical 이동. 검수 강도 최상.
> 자료조사: 코드분석 + 기존 substrate research(Allocator 등) 참조.

## 구조 결정: engine/risk **flat**(risk/risk 회피)
07 내 sizing(risk_sizer)·capital(capital_accounting·portfolio_allocator)는 models.py 없음 → engine/risk flat 충돌-free
(06 activation은 activation/watch 둘 다 models.py라 sub-package였으나 07은 risk만 models.py). market_context 선례 동형.

## 대상 (5 모듈 flat)
`v3_trader/risk/`{kill_switch(130)·models(135)·risk_engine(442)·risk_score_tracker(62)·trading_arm(108)} + __init__(empty).
외부 의존: engine.shared.*(atomic_json[read_json_state fail-safe]·logging·이미 engine) + **risk_score_tracker→v3_trader.adaptive
(과도기 backward ref·순환 0)**. intra: risk_engine→risk.models. 임계 동결(원칙 G).

## 직접 소비처 (order-path 최고)
- **order_loop.py:135-139**(kill_switch.read_active·models·RiskEngine·RiskParams·RiskScoreTracker·trading_arm)·entry_decider·
  orchestrator + tests 다수. `v3_trader.risk.<module>` 형태.

## 방식
1. engine/risk/__init__.py 신설(mkdir -p+__init__·빈).
2. `git mv v3_trader/risk/{kill_switch,models,risk_engine,risk_score_tracker,trading_arm}.py engine/risk/`(flat) + `git rm v3_trader/risk/__init__.py`(empty).
3. 재배선 `v3_trader.risk` → `engine.risk`(dot[package+submodule]+슬래시). adaptive 과도기 유지.
4. **로직 변경 0**. kill_switch read fail-SAFE·합성스톱/reconcile/veto/EXIT 무접촉·env 방화벽 보존.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh) + /codex-redteam 둘 다**(order_loop import 변경·RiskEngine
hard-block·kill_switch fail-safe·sizer 계약·동작 불변) + 순환 0.

## 완료 (Stage 07 첫 유닛 · 커밋 예정)
- 신설: engine/risk/__init__.py(빈). 이동: risk 5모듈 flat `git mv` → engine/risk/(4 byte-identical·risk_engine만 intra-import 1줄)·
  trader/risk/__init__ git rm(empty). 재배선 order-path 소비처(order_loop:135-139·entry_decider·orchestrator). adaptive 과도기 유지.
- ⚠️ drift audit 적출: .claude/commands/codex-safety.md kill_switch 예시경로 v3_trader/risk→engine/risk 갱신(test 강제·migration-end 아님).
- 검증: import smoke OK(order_loop intact) · pytest 4331 회귀 0 · ruff clean(8 import-order).
- **Codex /codex-safety + /codex-redteam(xhigh) clean** — order-path import-only·risk byte-identical·hard-block 체인 순서 보존
  (risk_engine:168 kill/data/equity/…/spread/liquidity/rr/buffer)·kill_switch fail-safe(missing=false·unreadable=true)·
  trading_arm fail-closed MAX_ARM_MINUTES=720·순환 0·kill_switch 파일경로 무손상·None은 order-path 미도달(항상 RiskContext 생성).
## 다음
07/sizing(risk_sizer).
