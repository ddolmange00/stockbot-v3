# 구현계획 — signals/factors

> Stage 3. 2모듈 byte-identical 이동(engine/signals 패키지 정착).

## 방식
1. `engine/signals/__init__.py` + `engine/signals/factors/__init__.py` 신설 + `git mv` rs_rating·factor_momentum → engine/signals/factors/.
2. import 재배선: `v3_discord.scanner.{rs_rating,factor_momentum}` → `engine.signals.factors.{…}`(10/10 소비처).
3. 로직 변경 0(룩백/percentile 임계 동결·원칙 G).

## 검증
- pytest 4327 회귀 0 + ruff clean + import smoke. Codex 적대(이동 순수성 + lookahead/div0 배치).

## 완료 (Stage 3 · 커밋 예정)
- **이동**: rs_rating·factor_momentum `git mv` → engine/signals/factors/(R100 SHA-identical) + engine/signals·factors `__init__`.
  import 재배선 10/10 소비처(providers krx_rs/factor·signal_enrichment/momentum·테스트). 로직 변경 0.
- **검증**: import smoke OK · pytest 4327 회귀 0 · ruff clean.
- **Codex 적대검수**(gpt-5.5 xhigh): **clean** — A)이동 순수 R100 SHA-identical·소비처 재배선 완전 B)lookahead/수치
  **clean**(완료봉 계약·forming bar 배제·residual β=[t-window,t) prior만·skip window 제외·div0/NaN/inf 가드·percentile
  self-inclusive=누수 아님·zero-dispersion 빈결과 차단). 룩백/임계 동결(원칙 G).
- **engine/signals 패키지 정착**(02 첫 유닛).
