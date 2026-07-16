---
component: infra
updated: 2026-07-17
---

# infra — Plan

> 뼈대 문서(2026-07-17 신설) — 슬라이스별 구현계획은 검수 웨이브가 채운다. 이 폴더에 기존 plan_*.md 없음.

## 참고

- [goal.md](goal.md)
- [README.md](README.md)

## UPGRADE_CAMPAIGN W5 — infra 소유분 (lead 승인 2026-07-17 iter-11)
- **W5-I1 [~] 최우선**: 결정적 실패 14건 수복 — "KIS 404 플래키" 오진 정정(mock transport 결정적 404 = red herring·스위트는 완전 오프라인). Group1(9)=arm_r 0.75→0.35(bd0a596·M-U9 의도 변경)의 stale 기대 → 새 거동 의미로 갱신(맹목 숫자 bump 금지). Group2(2)=_scenario_view marks arity. Group3(1)=forecast_exit_block_leg2. Group4(2)=trendline zone-banding 전역 누수 → monkeypatch 격리 + test_trendline.py:298 모순 assert 수정. 완료 정의 = 전체 스위트 순서 무관 green.
- W5-I2 [ ]: scan_runner.py(1317줄) 역할 분리 — orchestrator/profile-resolver/CLI. 거동보존.
