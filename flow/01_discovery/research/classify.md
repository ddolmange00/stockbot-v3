# 자료조사 — discovery/classify (← scanner/pipeline/candidate_type_classifier)

> Stage 2. ScoutResult → ClassifiedCandidate 다중라벨 분류기 1모듈을 engine/discovery/classify로 이동.

## 1. 대상

`candidate_type_classifier.py`(113줄): `classify(scout, params)` → 후보 유형 다중라벨
(EVENT_DRIVEN·GAP_FOLLOW·INTRADAY_{MOMENTUM,ORB,VWAP}·SWING_{BREAKOUT,PULLBACK}). `ClassifierParams`
dataclass(7 임계·`__post_init__` finite>0 검증·`from_settings` env `SCAN_CLASSIFY_*` 오버라이드, defaults=legacy).
의존: engine.shared.utils.env_loader(Settings) · v3_discord.scanner.models(BarData/ClassifiedCandidate/ScoutResult, 과도기).

## 2. 알고리즘 검토 (꼼꼼·스킵 금지)

- 다중라벨·dedup(`dict.fromkeys`)·빈 라벨 fallback(INTRADAY_MOMENTUM). 임계 전부 `__post_init__` 검증 + env-configurable.
  → **임계 튜닝 = env**(하드코딩 변경 아님)·defaults는 측정-게이트 동결(원칙 G).
- `_estimate_gap_pct`: prior_mid<=0 가드 ✅. `_near_level_check`: 나눗셈 없음 ✅.
- ⚠️ **결함 발견 (원칙 D div-by-zero)**: `_near_vwap(close, vwap, tol)` = `abs(close-vwap)/vwap` — **vwap>0 가드 없음**.
  classify는 `bar.vwap is not None`만 확인하고 `> 0`은 미확인. 그리고 `data_quality_gate._is_corrupt`의 numeric
  검사에 **vwap 미포함**(open/high/low/close/volume/cap/atr/avg_vol/rvol만) → **vwap=0 봉이 품질 게이트 통과 후
  classify 도달 → ZeroDivisionError**(provider가 vwap=0 반환 시 스캔 크래시).

## 3. 보완 판정

- **보완 1건 채택(robustness, 튜닝 아님)**: classify의 vwap 분기에 `bar.vwap > 0` 가드 추가
  (cheap_scout_runner `level<=0 skip` 선례와 동형). 효과: vwap<=0이면 INTRADAY_VWAP skip(크래시→안전 skip).
  유효 데이터(vwap>0)는 **동작 불변**. 회귀 테스트(vwap=0 no-crash + INTRADAY_VWAP 미부여) 추가.
- **측정-후 항목(기록)**: 7 임계 defaults(rvol_momentum 2.0·orb 1.5·gap 1%·event 5x·level_prox 50·vwap_tol 0.5%·
  near_level_atr 0.5)는 forward edge로 재보정(현재 env로만 조정·defaults 동결).

## 4. 이동 충격

- 실제 import 소비처 3: scan_runner·scan_orchestrator·test_candidate_type_classifier
  (`v3_discord.scanner.pipeline.candidate_type_classifier` → `engine.discovery.classify.candidate_type_classifier`).
- `pipeline/__init__.py`는 **docstring 언급만**(실 import 아님) → docstring에서 제거(이동 반영).
- 과도기: classify → v3_discord.scanner.models(미이동) 유지 → models→shared 이동 시 해소.
