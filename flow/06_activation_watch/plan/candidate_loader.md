# 구현계획 — activation/candidate_loader (← trader/candidate_loader)

> Stage 06 activation 첫 유닛. watchlist 입력 경계(candidate 파일 → LoadReport) 패키지 통째 byte-identical 이동.
> engine/activation 패키지 신설. 자료조사: 코드분석. ⚠️order-path 인접(observe_loop 소비)→/codex-safety.

## 대상 (패키지 통째)
`v3_trader/candidate_loader/`{__init__.py(18)·loader.py(164)·models.py(81)}: load_report·LoadReport·RejectReason 등.
내부 import: engine.shared.*(candidate_schema·atomic_json·logging·time_utils·이미 engine) + intra-package
(loader→models·__init__→loader/models). 과도기 ref 0·자기완결. **models.py 충돌**(activation/watch도 models.py)
→ **sub-package 유지**(flat 불가): engine/activation/candidate_loader/.

## 직접 소비처 (6)
- **observe_loop.py:1065-1066**(lazy local import·load_report·RejectReason)=observe-path → /codex-safety.
- v3_trader/main.py:33(LoadReport·load_report)·interface/telegram/alerts.py:31(models.LoadReport)·tests 2(test_candidate_loader·test_telegram_alerts).

## 방식
1. engine/activation/__init__.py 신설(mkdir -p+__init__ 선생성).
2. `git mv v3_trader/candidate_loader engine/activation/candidate_loader`(패키지 dir 통째).
3. 재배선 `v3_trader.candidate_loader` → `engine.activation.candidate_loader`(dot+슬래시·intra-package + 외부 6 전부).
4. 로직 변경 0. ⚠️CandidateReloader 이관·candidate_state reducer=byte-identity 초과→**별도 슬라이스 보류**(이번=단순 relocation).

## 검증
pytest 4331 회귀 0 + ruff + import smoke + **/codex-safety(xhigh)**(observe_loop import 변경·load_report 계약·corrupt-raise) + 순환 0.

## 완료 (Stage 06 첫 유닛 · 커밋 예정)
- 신설: engine/activation/__init__.py(빈 패키지). 이동: candidate_loader 패키지 통째 `git mv` → engine/activation/candidate_loader
  (models.py R100·loader/__init__=intra-package import 재배선만). 재배선 소비처 6 전부.
- 검증: import smoke OK(observe_loop/main intact) · pytest 4331 회귀 0 · ruff clean(5 import-order).
- **Codex /codex-safety(xhigh) clean** — observe_loop lazy import 2줄(load_report·RejectReason 경로만)·load_report 동작
  동일(partial success non-raise·zero+corrupt raise)·models R100·순환 0·계약 보존(빈 dir empty·corrupt/만료 reject·reloader fail-safe).
- ⚠️CandidateReloader 이관·candidate_state reducer=byte-identity 초과→별도 슬라이스 보류.
## 다음
06/activation(activation_engine 등·order-path).
