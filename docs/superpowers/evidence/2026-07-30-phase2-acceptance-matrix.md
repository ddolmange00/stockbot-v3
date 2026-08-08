# Phase 2 Research Desk 완료 증거 매트릭스

기준일: 2026-07-30  
판정 범위: 무주문·봇 OFF 상태의 KR Research & Decision Workstation  
비범위: Toss OAuth 실계좌 조회(Phase 3), Shadow consumer·runner 운영 채택(Phase 4)

소스 상태: branch `session/shadow-kis-dashboard-hardening-20260722`의 **현재 uncommitted worktree**.
따라서 이 판정은 현재 작업트리 구현·테스트에 대한 것이며 기본 브랜치나 원격 저장소 반영을 주장하지 않는다.

이 파일은 `PHASES.md`의 상태를 복제하는 계획 문서가 아니라, 각 완료 게이트가 어떤 현재 코드·테스트·
렌더 증거로 입증되는지 연결하는 파생 evidence view다.

| Phase 2 완료 게이트 | 생산·소비 증거 | 검증 증거 | 판정 |
|---|---|---|---|
| 후보 빠른 요약과 `[D]` 전체 6-tab 분석 | `CompanyAnalysis` → `QuickAnalysisView/FullAnalysisView` → Desk | `test_stock_desk.py::test_desk_exposes_typed_quick_analysis_with_same_full_revision`, `test_stock_desk_tui.py::test_d_opens_full_company_analysis_from_same_revision_and_escape_returns_to_list`, `::test_company_analysis_number_keys_switch_local_tabs_not_global_pages` | 충족 |
| 기업·재무·공시·뉴스·가격·수급·차트의 source/as-of/revision/health | `trade/shared/contracts/company_analysis.py`, exact `InstrumentEvidence/ChartSeries` projection | `test_produce_company_analysis.py`의 source pin·partial/BROKEN 격리, `test_produce_kr_company_analysis.py`의 DART/KIS/news/PIT·STALE·section isolation, `test_company_analysis.py` identity 계약 | 충족 |
| 별도 시나리오와 durable 워치리스트 등록·제거·메모 | `ScenarioMatchSet/ScenarioEvaluationStore`, command request/receipt와 membership effect | `test_stock_desk.py::test_desk_projects_all_candidate_scenarios_without_recalculating_prices`, `test_stock_desk_commands.py`의 pending/idempotent/conflict/dropped receipt, `test_watchlist.py` store round-trip·registration identity | 충족 |
| `PREMARKET/INTRADAY/POSTMARKET` 독립 브리핑과 장중 이력 | `MarketBrief` archive/catalog와 BRIEFING local tabs | `test_market_brief.py`, `test_stock_desk_tui.py::test_briefing_local_tabs_and_date_navigation_keep_evidence_identity`, integration AUTO-OFF workflow | 충족 |
| ownership 분리 비실행 Position Review | Surface `BOT_SHADOW`/`MANUAL_EXTERNAL` lanes와 Position detail | `test_stock_desk_workflow.py::test_same_symbol_bot_and_manual_positions_remain_separate_end_to_end`, `test_capture_stock_desk.py::test_dual_position_acceptance_fixture_captures_both_rows_and_details`, `2026-07-30-position-review-acceptance/` | 충족 |
| AUTO OFF 후보→분석→복수 시나리오→워치리스트 왕복과 재시작 멱등 | durable candidate/analysis/evaluation/watchlist/brief stores → one-shot surface → Desk | `test_stock_desk_workflow.py::test_auto_off_research_desk_durable_workflow_is_immediately_readable`가 최초 projection 뒤 fresh store 인스턴스·두 번째 exporter·새 Desk reader로 candidate/analysis/request/watchlist/workspace identity와 cardinality 불변을 재검증 | 충족 |
| 최소·일반·와이드 및 stale·partial·broken·offline 시각 계약 | bounded TUI renderer와 공통 health components | `test_stock_desk_tui.py::test_frame_always_fits_current_terminal_dimensions`, `::test_responsive_matrix_handles_100_candidates_korean_and_no_color`, `test_stock_desk.py` 상태 fixtures, current-state/position acceptance captures | 충족 |

## 실행 검증

Phase 2 게이트에 직접 연결된 다음 묶음은 2026-07-30에 **148 tests, exit 0**으로 통과했다.

```text
tests/integration/test_stock_desk_workflow.py
tests/unit/test_company_analysis.py
tests/unit/test_produce_company_analysis.py
tests/unit/test_produce_kr_company_analysis.py
tests/unit/test_stock_desk.py
tests/unit/test_stock_desk_tui.py
tests/unit/test_stock_desk_commands.py
tests/unit/test_market_brief.py
tests/unit/test_capture_stock_desk.py
tests/unit/test_run_experiment.py
tests/unit/test_explain_snapshot.py
```

위 148-test 묶음은 Phase 2 핵심 projection과 provider producer 회귀다. 같은 worktree의 전체 pytest도
exit 0(2 skipped), 전체 Ruff, aibrain state validation과
`git diff --check`를 통과했다. Grok의 Position Review 수정 후 재검수는
`PASS`, CRITICAL/HIGH/MEDIUM 0건이다.

## 완료로 주장하지 않는 항목

- 실제 Toss OAuth accounts/holdings probe, 등록 IP·stale 전환·스케줄 운영 채택
- Shadow 자동매매 consumer의 RiskGate/Execution 관통과 runner 재기동
- launchd 설치본 수렴, live manifest/watchdog 관측과 일상 자동운영 준비
- 실주문, live-dry-run, Micro-live 또는 성과 승격

따라서 이 매트릭스가 입증하는 범위는 **Phase 2 오프라인 Workstation 구현 게이트 충족**까지이며,
Phase 3·4 진입이나 운영 활성화를 자동 승인하지 않는다.
