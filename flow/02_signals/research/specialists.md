# 자료조사 — signals/specialists (← scanner/specialists/ + 루트 신호 6) [02 최대 유닛]

> Stage 3 마지막 02 유닛. 차트패턴/아키타입 디텍터 + per-stock 지표 신호를 engine/signals/specialists로 이동.

## 1. 대상 (45 파일)
- `scanner/specialists/` 폴더: **33 .py + adapters/ 6**(차트패턴 16종·VCP·oversold·pullback·momentum·gapdown/up·
  squeeze·volume_surge/dryup·tail_reversion·trend_state·reversal_confirmation·overhead_supply·limit_up·_swings·_util +
  adapters[chart_patterns·breakout_volume·reversion·cohort·_helpers]).
- **루트 신호 6** → engine/signals/specialists/로 합류(per-stock 지표): anchored_vwap(283)·connors_rsi(239)·htf_support(169)·
  weekly_bars(247)·level_confluence(118)·intraday_signals(360). (trend_state·reversal_confirmation·overhead_supply·limit_up은
  이미 specialists/ 안 — 폴더와 동반.)

## 2. 분석 (relocation·동결)
- 전부 **scanner-side 순수 디텍터/지표**(SpecialistVote 산출, high-recall, family={} measure-then-weight). 임계·패턴 파라미터=동결(원칙 G).
- 내부 cross-ref: `specialists._swings`(causal zigzag SSOT)·`specialists._util` 폴더 내부 → 함께 이동. adapters/reversion이 루트
  anchored_vwap·connors_rsi·weekly_bars import → 둘 다 specialists로 합치면 engine→engine clean.
- ⚠️ lookahead 민감(차트패턴=detect_swings 인과성·완료봉). 기존 Codex 검수서 4종 circular 누수 적발·수정 이력([[project-chart-patterns-library-20260614]]). 이동은 byte-identical→신규 누수 0. Codex 배치 재검.

## 3. 이동 충격 (최대)
- specialists 패키지 참조 **41**·루트 6신호 참조 합집합 **14**(중복 제외 ~50). 패키지-import 1건(test_specialist_adapters: `from specialists import adapters`).
- 재배선: `v3_discord.scanner.specialists` → `engine.signals.specialists`(패키지+전 서브+adapters+_swings/_util) ·
  `v3_discord.scanner.{anchored_vwap,connors_rsi,htf_support,weekly_bars,level_confluence,intraday_signals}` → `engine.signals.specialists.{…}`.
- ✅ flow_signals의 intraday_signals 과도기 ref 해소(engine→engine).

## 4. 검수
- Codex 적대 배치: 이동 순수성(R100 다수)·내부 cross-ref·패키지-import 잔여 0 + lookahead(swing 인과·완료봉)/div0 배치.
