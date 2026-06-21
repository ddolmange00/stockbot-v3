# 구현계획 — discovery/classify (← scanner/pipeline/candidate_type_classifier)

> Stage 2. 이동(byte-identical) + 보완 1건(vwap div-by-zero 가드·robustness).

## 방식
1. `engine/discovery/classify/__init__.py` 신설 + `git mv scanner/pipeline/candidate_type_classifier.py engine/discovery/classify/`.
2. import 재배선 3 소비처: `v3_discord.scanner.pipeline.candidate_type_classifier` → `engine.discovery.classify.candidate_type_classifier`.
3. `pipeline/__init__.py` docstring에서 candidate_type_classifier 제거.
4. **보완**: classify의 INTRADAY_VWAP 분기에 `bar.vwap > 0` 가드(div-by-zero). 회귀 테스트 추가(vwap=0 no-crash).
5. 임계 defaults 동결(원칙 G).

## 검증
- pytest: 기존 4323 회귀 0 + 신규 1(vwap 가드) = 4324·exit 0. ruff clean. import smoke.
- Codex 적대검수: 이동 순수성 + 가드 정확성(유효 데이터 동작 불변).

## 완료 (Stage 2 · 커밋 예정)
- **이동**: `git mv` candidate_type_classifier.py → engine/discovery/classify/(R97 history 보존)+`__init__.py`. import 재배선
  3 소비처(scan_runner·scan_orchestrator·test). pipeline/__init__.py docstring 정리.
- **보완(robustness·튜닝 아님)**: classify INTRADAY_VWAP 분기 `bar.vwap > 0` 가드 추가 → vwap=0/음수 봉의 `_near_vwap`
  div-by-zero 차단(crash→skip). 유효 데이터(vwap>0) 동작 불변. 회귀 테스트 `test_zero_vwap_no_crash`.
- **검증**: import smoke OK · **pytest 4324**(기존 4323 회귀 0 + 신규 1) · ruff clean.
- **Codex 적대검수**(gpt-5.5 xhigh): **clean** — rename 97%·로직 변경=가드 1줄뿐·7 임계 defaults 보존·가드 정확
  (valid path 불변·div-by-zero 차단·음수 skip 정당)·다른 div-by-zero 없음·재배선 완료·신규테스트 유효.
- **측정-후**: 7 임계 defaults는 env(SCAN_CLASSIFY_*)로만 조정·forward edge 후 재보정(동결).
