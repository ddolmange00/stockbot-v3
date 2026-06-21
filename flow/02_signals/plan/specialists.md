# 구현계획 — signals/specialists [02 최대 유닛]

> Stage 3. specialists 폴더(39) + 루트 신호 6 byte-identical 이동.

## 방식
1. `git mv v3_discord/scanner/specialists engine/signals/specialists`(폴더 통째·33+adapters·_swings/_util·내부 cross-ref 보존).
2. `git mv` 루트 6 → engine/signals/specialists/: anchored_vwap·connors_rsi·htf_support·weekly_bars·level_confluence·intraday_signals.
3. import 재배선: `v3_discord.scanner.specialists` → `engine.signals.specialists` + `v3_discord.scanner.{6신호}` → `engine.signals.specialists.{…}`
   + 패키지-import(`from v3_discord.scanner.specialists import adapters` → `from engine.signals.specialists import adapters`).
4. 로직 변경 0(패턴 파라미터·임계 동결). 잔여 0(dot+패키지) + pytest collection.

## 검증
pytest 4327 회귀 0 + ruff + import smoke + Codex 적대 배치(이동 순수성·cross-ref·lookahead/div0).

## 완료 (Stage 3 · 커밋 예정)
- 이동: scanner/specialists 폴더(39) + 루트 6 `git mv` → engine/signals/specialists(45파일 R100). import 재배선
  (specialists 패키지패턴=package-import 자동·루트6 dot+package·하드코딩 슬래시경로 3건[test_signal_unit_registry:101 기능적+주석 2]). 로직 변경 0.
- 검증: import smoke OK · pytest 4327 회귀 0(signal_unit_registry drift-guard 포함) · ruff clean · manifest OK.
- **Codex 적대검수**(gpt-5.5 xhigh): A)이동 순수 **clean**(45 R100·cross-ref·drift-guard 경로 정합) B)내부 순환 **0**
  C)**MAJOR lookahead 재현**(이동 무관·이 unit 모듈): 6 디텍터(head_shoulders_top·triple_bottom·symmetrical_triangle·
  price_channel·descending_triangle·vcp)가 **최신봉을 pivot 확정 ∧ breakout 판정에 동시 사용**=circular leak. → §5b I.
- **검증(맹신)**: Codex point-bar repro + precedent grep 확인(double_top·rectangle은 `base[:-1]` 사용, 6 디텍터는 0).

## 보완 I — lookahead circular leak 수정 완료 (2026-06-22)
6 디텍터 구조 확정을 strictly-past(`base[:-1]`/`bars[:-1]`)로 정렬·최신봉은 breakout 트리거로만. **Codex 2라운드 검증**:
- R1: pivot/swing 6개 base[:-1] 정확·repro 무효화(hs/tri/sym/channel None·desc/vcp False) — 단 **잔여 leak 2건 적발**.
- 잔여 수정: ①price_channel containment 루프 `range(n)`→structure bars(최신봉이 inside_ratio gate 뒤집던 것) ②vcp
  `base_vols` `for b in base`→`structure_bars`(최신봉 volume이 no_volume_dryup 뒤집던 것). R2 검증.
- 회귀테스트: head_shoulders·triple_bottom `test_no_lookahead_last_bar_cannot_confirm_pivot`(short final leg·double_top 동형, 2 신규·pytest 4329).
- ⏳ **잔여 follow-up**: sym_triangle·price_channel·descending_triangle·vcp drift-guard 테스트(_build에 final-leg param 없어 custom
  short-final-leg 구성 필요 — fix는 6개 전부 적용·Codex 검증됨, 이 4개는 테스트 커버리지만 후속). MIGRATION §5b I.

## ⇒ 02 signals stage 완료 (8 하위폴더 ✅: factors·flow_signals·fundamentals·event·enrich·route·indicator_feed·specialists)
- breadth만 03서 engine/signals/enrich→engine/market_context 재이관. 다음=**lookahead 보완(I)** → 03 market_context.
