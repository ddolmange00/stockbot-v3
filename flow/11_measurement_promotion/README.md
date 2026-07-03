# flow/11 measurement_promotion — 포인터 (2026-07-03 R0)

이 stage의 설계·진행은 이 폴더가 아니라 아래가 실SSOT다(2026-06-20 폴더 생성 후 문서가
다른 곳에서 진행됨 — R0에서 포인터로 정리, `docs/phases_detail.md` §R 진단 7):

- **환류 파이프라인(D0~D7·cohort·retention)** = [`flow/DATA_LIFECYCLE.md`](../DATA_LIFECYCLE.md)
- **trade_events→cohort net-R 설계** = [`flow/10_exit_attribution/plan/`](../10_exit_attribution/plan/) (`04_cohort_runner.md` 등)
- **코드** = `engine/measurement/` (reject_tracker·cohort — MIGRATION.md §1.5 매핑)
- **전략별 성과 귀속 축(strategy_id 1급화)** = R-트랙 R1 (`docs/phases_detail.md` §R)

신규 문서를 여기 만들려면 먼저 위 SSOT와의 중복 여부를 확인할 것(분산=누락).
