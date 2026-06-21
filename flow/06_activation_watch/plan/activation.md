# 구현계획 — activation/activation (← trader/activation)

> Stage 06 activation 2번째. **활성화 게이트 엔진** 패키지 통째 byte-identical 이동. ⚠️order-path 핵심→/codex-safety.
> 자료조사: 코드분석.

## 대상 (패키지 통째)
`v3_trader/activation/`{__init__(52)·activation_engine(150)·conditions(333)·defaults(38)·models(87)·rvol_band(174)}:
ActivationEngine·ActivationParams·ActivationContext·ActivationResult·RvolBandClassifier·build_default_conditions 등.
외부 의존: engine.shared.*(logging·candidate_schema·이미 engine) + **rvol_band→v3_trader.adaptive**(DynamicThresholdTracker·
ThresholdDirection·과도기 backward ref·순환 0 검증). 순환 0. 임계 동결(원칙 G).

## 타깃 = engine/activation/activation/ (sub-package)
models.py 충돌(activation·watch·candidate_loader 모두 models.py)→sub-package 유지. 물리 폴더명 미러(trader/activation→
engine/activation/activation). flat 불가.

## 직접 소비처 (order-path 핵심)
- **order_loop.py:94-95**(ActivationParams·ActivationContext)·**observe_loop.py:66-70**(ActivationEngine·conditions·defaults·models·
  rvol_band)·**entry_decider.py:45**·**orchestrator.py:50-51** + tests 다수. 전부 `v3_trader.activation.<module>` 형태.

## 방식
1. `git mv v3_trader/activation engine/activation/activation`(패키지 dir 통째·engine/activation 기존).
2. 재배선 `v3_trader.activation` → `engine.activation.activation`(dot+슬래시·intra-package + 외부 전부). rvol_band의
   v3_trader.adaptive는 재배선 안 함(과도기 유지).
3. 로직 변경 0.

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(order_loop/observe_loop/entry_decider/orchestrator import 변경·
ActivationEngine/conditions 계약·게이트 동작 불변) + 순환 0.

## 완료 (Stage 06 · 커밋 예정)
- 이동: trader/activation 패키지 6파일 `git mv` → engine/activation/activation(통째·전부 R100·로직 변경 0). 재배선 소비처 다수.
- 검증: import smoke OK(order-path intact) · pytest 4331 회귀 0 · ruff clean(13 import-order).
- **Codex /codex-safety(xhigh) clean** — order_loop/observe_loop/entry_decider/orchestrator diff=import 경로만·activation 6 R100·
  순환 0(rvol_band→v3_trader.adaptive 과도기·adaptive→engine.activation 역참조 0)·게이트 계약 보존(unwired condition NA→pending·
  RVOL 경계 >=high/>=low 불변·빈 activation_required 활성화 계약 유지).
## 다음
06/watch(trader/watch·order-path).
