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
- **W5-I1 [x]**: 결정적 실패 수복 완료(11117 passed·0 failed·2 skipped, `.venv/bin/pytest tests/ -q`). "KIS 404 플래키" 오진 정정(mock transport 결정적 404 = red herring·완전 오프라인) 확정. **실제 실패 = 12건**(Group4 2건은 커밋 5feca55[W3-2]가 이미 green — 14 가정은 그 이전 baseline). **근본원인 실측 정정(초기 그룹핑 일부 오진)**: (a) 진짜 arm_r/BE(4건)=m12·m9·order_loop_tick manage_dry_run·order_loop_exit hold_updates → 픽스처 임계 조정/기본값 갱신. (b) anticipatory(1건)=arm_r 아님, #6 reverse_signal(04e8983·M-U6)이 구조이탈 EXIT lean 으로 tick1 선점 → reverse_signal_enabled=False 로 fallback 격리. (c) resim archetypes(2건)=arm_r 아님, **4cc7731(#8 trail defer)이 resim 에 RESCENARIO 반영 추가** → structure_lo_raise 트레일이 하락 아키타입 선점 → rescenario_enabled=False 격리. (d) live_timestop(2건)=arm_r 아님, winner_conviction_modulated(bd0a596·P-DYN)가 EXIT lean 시 stall 5→4 동적축소 + rescenario 가 단일틱 time_stop 선점 → 두 feature off 로 static wiring 격리. (e) Group2(2)=_scenario_view marks arity(f20578d). (f) Group3(1)=leg2 forecast 게이트 → ReapParams(forecast_gated=False) 주입. **소스 결함 없음**(전부 의도된 dynamic feature 의 stale 테스트 간섭·byte-identity 무변경). Group4 leak/모순 assert = 5feca55 로 이미 해소(현행 격리·전체 양쪽 green). W1-C1 미커밋 소스 무관(clean HEAD·worktree 실측 재현).
- W5-I2 [ ]: scan_runner.py(1317줄) 역할 분리 — orchestrator/profile-resolver/CLI. 거동보존.
- W5-I2 [ ]: scan_runner.py(1317줄) 역할 분리 — orchestrator/profile-resolver/CLI. 거동보존.
