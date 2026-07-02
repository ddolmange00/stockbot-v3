# S01 자료조사 ⓪ — ORB 기반 근거 (S00 research 03 §1 포인터·중복 기록 금지)

> 1차 근거 SSOT = `../../S00_common/research/03_strategy_geometry_priors.md` §1 (SSRN 4729284 원문 추출).
> 요지: 5분 레인지 Sharpe 2.81 ≫ 15분 1.43 · 진입=레인지 끝 stop-order 즉시 · 손절=0.10×14d ATR ·
> **목표가 없음·EOD 청산** · 첫 레인지 RVOL≥1 필터(<1 = -0.02R) · 도지 오프닝 스킵.
> 현행 V3 = 15분 레인지(intraday_signals.py)·vol_surge 2.0× — 5분이 유일한 1차 직접 반박 항목.

## S01 트랙 범위 (plan 입력)
1. **5분 레인지 변형 shadow 병행 측정** — KR 09:00 개장(동시호가 후) 첫 5분 노이즈가 미국과 다를 수
   있어 15분 유지 + 5분 비교(교체 아님·측정 후 판정).
2. **EOD 마감 규칙**(단타 전략 공통 관리축의 첫 실값) — ORB 규칙 자체가 EOD 청산. 타이밍(15:20 동시호가
   전 vs 참여)은 외부조사(01) 결과로.
3. **S01 StrategySpec 값**: 손절 기하 0.10×ATR 변형·목표가 없음(트레일 vs 논문 EOD-only) —
   전략별 manage 오버라이드로.

## 추가 조사 (진행 중)
- `01_kr_specifics.md` — KR 개장 미시구조·KR ORB 실증·EOD 타이밍·갭 상호작용·첫5분 RVOL 산출 (외부·opus)
- `02_impl_paths.md` — 분봉 API 경로·5분 병행 산출 지점·EOD flatten 삽입 지점·전략 플래그 운반 (내부·opus)
