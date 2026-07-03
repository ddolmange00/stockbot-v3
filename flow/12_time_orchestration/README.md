# flow/12 time_orchestration — 포인터 (2026-07-03 R0)

이 stage의 설계·진행은 이 폴더가 아니라 아래가 실SSOT다(2026-06-20 폴더 생성 후 문서 없이
코드 이관이 먼저 완결됨 — R0에서 포인터로 정리, `docs/phases_detail.md` §R 진단 7):

- **시간축 아키텍처(4-job: EOD_PRECOMPUTE/PRE_OPEN_DELTA/INTRADAY/CLOSE_REVIEW)** =
  [`docs/trading_system_skeleton.md`](../../docs/trading_system_skeleton.md) §1
- **코드(완결)** = `engine/orchestration/` (registry·scan_profile·runtime 12파일·orchestrator·boot —
  v3_trader/{runtime,loop} 소멸, `flow/MIGRATION.md` stage 12 종료 기록)
- **잔여(attended)** = KIS read-only stack 승격(discord 라이브피드 묶음) — `PHASES.md` 12행

신규 문서를 여기 만들려면 먼저 위 SSOT와의 중복 여부를 확인할 것(분산=누락).
