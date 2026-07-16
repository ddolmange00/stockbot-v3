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
- **W5-I2 [x]**: scan_runner.py(1318줄) 역할 3분리 — `scan_orchestration.py`(라이브/측정 스캔 실행·provider 조립·펀넬·영속·net-timeout·env 헬퍼·sector_rs export) + `scan_profile_resolver.py`(시각/legacy 모드→ScanProfile 순수 매핑) + `scan_runner.py`(얇은 CLI/진입점 `main`·`_parse_args`·`_runner_is_live` + re-export facade). **거동보존 증명**: 이동 18 def/const 전부 AST byte-identical(git HEAD 대비 missing/mismatch 0). 공개 API 완전 호환 = scan_runner 가 `__all__` 로 re-export → 기존 `from trade.infra.scan_runner import …`(runner·krx_ohlcv_cache·tests) 무변경. `python -m trade.infra.scan_runner` CLI 진입점 불변(scripts/restart_bot.sh:203/206/209). TraderEnvGuard·KIS 키 경로 무접촉(security.md). **테스트 갱신**: build_* monkeypatch+execute_live/measurement 호출 5개 테스트를 `import trade.infra.scan_orchestration as sr` 로 타깃 이동(callee 가 그 모듈 글로벌 참조 — CLI/`main`·직접호출 테스트는 re-export 로 무변경). test_process_boundary `_ORDER_PATH_PREFIXES` 에 `trade.infra.scan_orchestration` 추가(KIS-scan 능력 이전으로 열린 §3-J 잠재결합 홀 봉합; scan_profile_resolver 는 순수 매핑이라 제외). 검증: `-k "scan_runner or scan_orchestr or scan"` 283 passed · 전체 11223 passed/2 skipped/0 failed · ruff(make lint scope) clean. verdict=self-reviewed, no cross-model.
