# 구현계획 — ranking/thesis_tracker (← scanner/thesis_tracker)

> Stage 04 thesis. thesis 추적/스코어 히스토리 갱신기 byte-identical 이동. 자료조사: 코드분석.

## 대상
`thesis_tracker.py`(298줄): ThesisTrackerConfig·build_thesis_text·update_thesis_tracking(+_dedup_preserve_order·
_upsert_score_history·_decide_state_seen_today). 내부 import 둘 다 engine.*: engine.ranking.thesis_store(이미 이동)·
engine.shared.contracts.candidate_schema. 과도기 ref 0·순환 0. 임계 동결(원칙 G).

## 직접 소비처 (2)
- scan_orchestrator:76(이미 engine·update_thesis_tracking) · test_thesis_tracker:15. order-path 소비 없음.

## 방식
1. `git mv v3_discord/scanner/thesis_tracker.py engine/ranking/thesis_tracker.py`.
2. 재배선 `v3_discord.scanner.thesis_tracker` → `engine.ranking.thesis_tracker`(dot+패키지+슬래시).
3. 로직 변경 0.

## 검증
pytest 4329 회귀 0 + ruff + import smoke + Codex(이동 순수성·순환 0·_upsert_score_history/_decide_state lookahead·dedup·None).

## 완료 (Stage 04 thesis · 커밋 예정)
- 이동: thesis_tracker.py `git mv` scanner → engine/ranking(R100 blob SHA 동일·298줄). 로직 변경 0. 재배선 소비처 2.
- 검증: import smoke OK · pytest 4329 회귀 0 · ruff clean(2 import-order). Codex 적대검수 **clean** — R100·잔여 0·순환 0·
  lookahead 없음(_upsert chronology sort·_decide_state 순서·thesis 갱신 랭킹/파일 역류 없음)·None/계약 가드.
## 다음
thesis_classifier(scanner/pipeline).
