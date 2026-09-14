# dashboard — 웹 데스크 (관측 + 운영자 조작)

봇이 쓴 파일만 읽어 화면을 만들고, 운영자 조작을 **파일 경계**로 내보낸다. 주문 능력은 구조적으로 0이며 KIS 키도 네트워크 조회도 없다.

```
data/ 파일 (surface_snapshot · 원장 · 측정 산출물)
   → *_reader (재계산 0, 직독)
   → app.py (FastAPI, GET 55 + POST 23) → templates/*.html
조작: kill/pause 상태 파일 write · 요청 마커 write · 러너 수명은 공식 런처 위임
```

## 모듈

| 파일 | 역할 | 주요 진입점 | 소비자 |
|---|---|---|---|
| `app.py` | FastAPI 앱 — 전 라우트·운영자 조작·섹션 투영 | `create_app`, `project_surface_sections`, `main` | `python -m dashboard.app` (stock_desk가 기동) |
| `surface_reader.py` | `surface_snapshot.v1` 단일 스냅샷 직독 | `SurfaceReader` | app |
| `ops_reader.py` | OS 프로세스·pidfile·heartbeat·코드 신선도 교차검증 | `OpsReader` | app |
| `auto_desk_reader.py` | 자동매매 화면 payload(KR/US 동일 블록 순서) | `AutoDeskReader` | app |
| `portfolio_reader.py` | 포트폴리오 운용 계기판(원장 4개 직독) | `PortfolioReader` | app, desk_methodology |
| `account_reader.py` | 계좌 화면 KR/US/합산 시장 분리 투영 | `build_account_by_market` | app |
| `position_narrative_reader.py` | 보유 포지션 서술 판독 글루 | `PositionNarrativeReader` | app, portfolio_reader |
| `shadow_perf_reader.py` | KR shadow 실매매 성과 | `ShadowPerfReader` | app |
| `us_shadow_perf_reader.py` | US shadow 실매매 성과 | `UsShadowPerfReader` | app |
| `us_entry_deny_reader.py` | US "왜 못 샀나"(거부 원장·밴드 전이·대기 leg) | `UsEntryDenyReader` | app |
| `us_observe_reader.py` | US 후보(candidate.v1) 직독 | `UsObserveReader` | app |
| `observation_reader.py` | KR 일자별 관찰 누적("왜 진입 안 됐나") | `ObservationReader` | app |
| `shadow_reader.py` | reject forward 측정(over-filter·태그 verdict) | `ShadowReader` | app |
| `cohort_reader.py` | EOD 코호트 리포트 | `CohortReader` | app |
| `eod_review_reader.py` | 장마감 회고 브리핑 | `EodReviewReader` | app |
| `improvement_reader.py` | 개선 루프 promotion 기록 | `ImprovementReader` | app |
| `core_screen_reader.py` | core 스크린 1층·2층 + forward | `CoreScreenReader` | app |
| `us_core_screen_reader.py` | US 스크린 스냅샷 + forward 등록부 | `UsCoreScreenReader` | app |
| `candidate_grade_forward_reader.py` | 후보 등급/역행 태그 forward 정산 | `CandidateGradeForwardReader` | app |
| `direction_grade_reader.py` | KR/US 종목 방향 등급 2팔 정산 | `DirectionGradeReader` | app |
| `regime_plan_reader.py` | 국면 포트폴리오 플랜 | `RegimePlanReader` | app, portfolio_reader |
| `broker_report_reader.py` | 증권사 리포트(`broker_report.v1`) 투영 | `BrokerReportReader` | app |
| `stock_chart_reader.py` | durable ChartSeries → Lightweight Charts 캔들 | `StockChartReader` | app |
| `universe_reader.py` | 전 상장 유니버스 검색(디스크 캐시 직독) | `UniverseReader` | app |
| `ticker_names.py` | KR 종목코드 → 한글명(KIS 마스터 캐시) | `TickerNameResolver` | app |
| `thesis_prefill.py` | 편입 계획 목표가 후보 칩 조립 | `thesis_prefill` | app |
| `progress_reader.py` | 계층별 실증 진행 + 데이터 정직성 | `ProgressReader` | app, eod_review_brief |
| `dev_reader.py` | 러너 PID 생사 + 로그 테일(localhost 전용) | `DevStatusReader` | app |
| `templates/desk.html` | 데스크 본 화면(8화면·모바일 하단 탭바) | — | app |
| `templates/atlas.html` | 지식 회로 지도 화면 | — | app |
| `templates/progress.html` | 진행 상황 화면 | — | app |
| `templates/dev.html` | 개발/운영 상태 화면 | — | app |

## 계약·불변식

- **주문 경계 불변**: buy/sell/cancel 경로도, KIS 키도, order-path import 도 없다(`tests/unit/test_process_boundary.py` 정적 강제).
- **네트워크 0**: 대시보드는 시세를 직접 가져오지 않는다. 차트는 호출자가 durable ChartSeries를 줄 때만 나온다.
- **재계산 0**: 리더는 producer가 쓴 값을 읽기만 한다. 화면에서 성과를 다시 계산하지 않는다.
- **조작은 파일 경계로만**:
  - kill / entry-pause → 상태 파일 직접 write (러너가 매 틱 fail-safe 재읽기)
  - manual_exit·워치리스트·분석·포트폴리오 편입 → 요청 마커 write (집행 권위는 러너·워커)
  - 자동매매 ON/OFF(`POST /api/control/bot`) → 공식 런처 `scripts/restart_bot.py` 위임. 러너 모듈을 직접 spawn 하거나 시그널을 보내지 않는다.
- **kill OFF(위험 증가 방향)** 는 서버가 사유를 요구하고 UI가 2단 확인을 강제한다.
- **정직한 빈칸**: 스냅샷이 없으면 offline 상태(`blank_reason`)를, 손상되면 broken(error)을 내보낸다 — 숫자를 날조하지 않는다.
- **단일 writer**: 포트폴리오 목표 원장은 워커만 쓴다. 대시보드는 job 마커만 남겨 2-writer TOCTOU를 만들지 않는다.

## 상태 파일 (`trade/shared/paths.py`)

- 읽기: `desk_surface_snapshot_path` · `scenario_queue_path` · `shadow_book_path` · `equity_curve_path` · `core_screen_snapshot_path` · `core_rebalance_status_path` · `eod_review_dir` · `verdict_reports_dir` · `improvement_dir` · `regime_plan_dir` · `live_session_audit_dir` · `company_analysis_path` · `candidates_dir` · `broker_reports_dir` · `inbox_reports_dir` · `kis_sector_master_cache_path` · `us_universe_master_cache_path` 등
- 쓰기: `entry_pause_path` · `control_requests_dir` · `watchlist_requests_dir` · `toss_refresh_requests_dir` · `manual_positions_path` · `external_broker_snapshot_path` 계열 주석 · 공유 state 루트의 `kill_switch.json`

## 테스트

`tests/unit/` 중 `dashboard` 를 import 하는 파일 48개. 통합 = `tests/integration/test_stock_desk_workflow.py`. 경계 강제 = `tests/unit/test_process_boundary.py`.

## 알려진 한계

- `dev_reader`는 localhost 전용 판독기다(로그 테일 노출).
- 지수 캐시가 없으면 해당 칸은 값 대신 `blank_reason`("`warmup_regime_index` 미실행")으로 비운다.
- core 스크린이 없으면 화면은 "`scripts/run_core_screen.py` 로 생성합니다" 안내를 낸다 — 대시보드가 스스로 생성하지 않는다.
