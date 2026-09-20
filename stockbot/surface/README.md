# stockbot/surface — 운영 표면 (무키)

봇이 만든 스냅샷을 **표시**하고 운영자 조작을 **요청 마커/영수증 파일**로 코어에 넘긴다.
코어→표면 = 스냅샷 하나, 표면→코어 = 요청 파일 하나. 그 사이에 함수 호출도 주문 능력도 없다.

## 1. 경계 프리미티브 (패키지 루트)

| 파일 | 진입점 | 소비자 |
|---|---|---|
| `surface_export.py` | 스냅샷 producer — `build_positions_section()`·`build_performance_section()`·`build_shadow_performance_section()`·`build_scenarios_section()`·`scan_freshness()`·`journal_health_summary()` | `app.runner`·scripts·dashboard |
| `surface_requests.py` | `write_request()`·`consume_requests()` — 표면→코어 마커 프리미티브 | surface·app·scripts |
| `surface_intake.py` | `consume_watchlist_requests()`·`consume_scenario_evaluation_requests()` | `app.runner` |
| `surface_command_receipts.py` | `SurfaceCommandReceiptStore`·`SurfaceCommandReceipt`·`CommandAction` | surface |
| `operator_commands.py` | `submit_watchlist_command()`·`submit_external_position_annotation()` | dashboard·discord |
| `owner_requests.py` | `record_owner_requests()`·`load_owner_requests()`·`project_owner_requests()` — 사람만 할 수 있는 일의 원장 | surface·scripts |
| `notify.py` | `make_alert_sink()` — 채널중립 알림 코어 | `app.runtime` |
| `delivery_receipt.py` | `record_delivery_receipt()`·`make_delivery_receipt_sink()` | app·scripts |

## 2. `dashboard/` — 웹 표면(:9101)

- 앱: `app.py`(`create_app()`·`project_surface_sections()`·`derive_alerts()`·`main()`) — 기동 `scripts/ops/stock_desk.py`.
- 스냅샷·운영: `surface_reader.py`·`ops_reader.py`·`dev_reader.py`·`progress_reader.py`·`account_reader.py`·`auto_desk_reader.py`.
- S3-c 판독 3라우트(reader 클래스 없음 — producer 산출 JSON 직독): `/api/capital`(STR-1 실계좌 NAV vs 명목자본 괴리 + 입금 원장) · `/api/weekly_review`(STR-8 주간 회고, `?date=<주 끝날짜>` — `YYYY-MM-DD` 형식 + 산출 목록 대조 통과분만, 위반 400/미존재 404) · `/api/holding_events`(STR-9 보유 이벤트 캘린더 — 배당락 축은 `ABSENT` · 산출 `trading_date` 가 1 거래일보다 오래면 `STALE` + `freshness`). 셋 다 GET 전용이고 화면 배선은 아직 없다(JSON 노출까지).
- 계획 페이지: `plan_reader.py`(`plan.v1`) — `/plan` 셸 + `/api/plan` 이 `PLAN.md` §0/§1/§2~§7(체크박스 아래 들여쓴 불릿 = `substeps`) · `aibrain/state/STATUS.md` 커서 · `CHANGELOG.md` 최근 절 · `templates/atlas.html` h2 · `stockbot/**/*.py` 전수 인벤토리(`code_inventory` — 경로 규칙으로 정답지 11단 또는 `common` 에 귀속, 파일 내용은 읽지 않고 크기만)를 직독한다(계획 내용 복제 0 · 60s TTL + mtime 지문 · 파일 부재·파싱 0건은 `errors`).
- 계획 화면 `templates/stockbotplan.html` 은 4개 화면(정답지 · 계획 · 진행 상황 · 완료·코드)으로 나뉜다.
  **정답지**만 이 파일 안에 본문을 갖는다 — `<script type="application/json" id="pipeline-data">` 가 파이프라인 11단 ×
  세부 70단의 한국어 매매 논리·예시·전수 표·흐름도·근거 등급·구현 상태를 싣는다(수치 정본 = `STRATEGY.md`).
  파이프라인 도해 칸 → 단계 팝업(흐름도) → 흐름도 칸 → 세부 논리 2단 드릴다운이고, `#stage-<id>` 해시로 직접 열린다.
  코드 경로는 본문이 아니라 접힌 참조로만 둔다(대표님 2026-09-16: 화면 본문은 트레이더가 읽는 문장).
- 데스크 v2(`ARCHITECTURE.md` §2-c, 1단계 = Command Center 정적 맵): 소스 `dashboard/v2/`(Svelte 5 + TypeScript +
  deck.gl + Motion, pnpm) → `pnpm build` 가 **단일 HTML 번들** `templates/v2_desk.html` 을 쓴다(정적 파일 서버 없이
  다른 템플릿과 같은 `HTMLResponse` 서빙). `/v2` = 셸(번들 부재 503 + 빌드 명령) · `/api/v2/map` = `market_map_reader.py`
  (`market_map.v1`) — `kis_sector_master`+`kis_sector_names`+`kis_value_master`(KR 섹터·시총) + `us_universe_master`
  (US 거래소 멤버십만)를 섹터→종목 2레벨로 투영, 마스터 mtime 변경 시만 재조립, 5분 캐시. 없는 축은 `null` +
  `*_quality: MISSING`(US 섹터·시총은 DAT-18 T2 전까지 MISSING). 실시간·Parquet·예측 밴드는 2단계 이후(PLAN S6).
- 포트폴리오·성과: `portfolio_reader.py`·`shadow_perf_reader.py`·`shadow_reader.py`·`position_narrative_reader.py`·`regime_plan_reader.py`.
- 측정·판정: `cohort_reader.py`·`improvement_reader.py`·`observation_reader.py`·`eod_review_reader.py`·`direction_grade_reader.py`·`candidate_grade_forward_reader.py`·`core_screen_reader.py`.
- 리서치·표시 보조: `broker_report_reader.py`·`stock_chart_reader.py`·`universe_reader.py`·`ticker_names.py`·`thesis_prefill.py`.
- US: `us_observe_reader.py`·`us_core_screen_reader.py`·`us_entry_deny_reader.py`·`us_shadow_perf_reader.py`.

## 3. `discord/` — 봇 표면(무키)

`main.py`(진입점) · `bot/commands/scan.py`(`/scan`) · `bot/commands/ops.py`(`/watchlist` `/journal` `/health` `/pnl` `/brief` `/watch_add`) · `brief_writer.py` · `contracts/candidate_brief.py`(candidate_brief.v1) · `formatters/{brief_formatter,discord_scan_formatter,ops_formatter}.py`. LLM advisor 패키지는 STR-18 에서 삭제됐다 — LLM 역할은 공시·뉴스 위험 수치화 하나이고 후보 표면은 결정론 서술만 낸다.

## 4. `telegram/`

`notifier.py` — `TelegramNotifier`·`BackgroundNotifier`·`DeliveryOutcome`·`format_queue_intake()`. 별도 프로세스가 아니라 코어가 주입받는 알림 sink 다.

## 5. 계약·불변식

- **무키**: 표면 프로세스는 `KIS_` 접두 env 를 **하나도** 가질 수 없고 `ENABLE_TRADING=true` 도 거부된다 — 부팅이 `SurfaceEnvGuard.check` 에서 fail-loud 로 죽는다.
- **무주문 능력**: `stockbot.execution`·`stockbot.risk`·`stockbot.app.runtime`·`stockbot.app.runner`·`stockbot.app.scan.{scan_runner,scan_orchestration}` 을 import 할 수 없다(`tests/unit/test_process_boundary.py` 정적 AST 강제).
- **kill·pause 는 판독만**(`read_active`·`read_pause_active` 두 함수뿐). **토스 무접촉** — 클라이언트·자격증명 능력 0.
- **러너 수명은 공식 런처 위임**: 대시보드·데스크 런처는 러너를 직접 spawn/kill 하지 않고 `scripts/restart_bot.py` 로만 제어한다(같은 경계 테스트가 argv 리터럴로 검사).
- **단방향 파일 경계**: 코어→표면 = `surface_export` 스냅샷, 표면→코어 = `surface_requests` 마커+typed 영수증. 표면 리더는 **재계산 0·네트워크 0** 직독이다.
- **offline-honest**: 봇이 꺼졌거나 산출물이 없으면 `available=False`+사유를 남긴다(빈칸·0 강등 금지).
- **candidate 파일은 매수 신호가 아니다**: `action`/`buy`/`entry_signal` 류 필드가 없다.

## 6. 상태 파일 (`stockbot/shared/paths.py`)

읽기 = `surface_snapshot_path()`·`desk_surface_snapshot_path()`·`candidates_dir()`·`scenario_queue_path()`·`watchlist_path()`·`watchlist_news_path()`·`watchlist_disclosures_path()`·`marks_path()`·`watch_marks_path()`·`equity_curve_path()`·`regime_plan_dir()`·`verdict_reports_dir()`·`improvement_dir()`·`eod_review_dir()`·`live_session_audit_dir()`·`runner_watchdog_log_path()`·`external_broker_snapshot_path()`.
쓰기(요청·영수증) = `watchlist_requests_dir()`·`scan_requests_dir()`·`control_requests_dir()`·`toss_refresh_requests_dir()`·`surface_command_receipts_dir()`/`surface_command_receipt_path()`·`owner_requests_path()`·`external_position_annotations_path()`.

## 7. 테스트

`tests/unit/` — 경계·가드 `test_process_boundary.py`·`test_env_loader.py` · 스냅샷·요청 `test_surface_export.py`·`test_surface_reader.py`·`test_surface_intake.py`·`test_surface_requests.py`·`test_surface_two_lane.py`·`test_operator_commands.py`·`test_owner_requests.py`·`test_delivery_receipt.py` · 대시보드 `test_dashboard_routes.py`·`test_dashboard_surface_sections.py`·`test_ops_reader.py`·`test_desk_*.py` · discord `test_ops_commands.py`·`test_discord_scan_formatter.py`·`test_brief_writer.py` · telegram `test_telegram_alerts.py` · 통합 `tests/integration/test_stock_desk_workflow.py`.

## 8. 알려진 한계 (코드 주석에서 확인된 것만)

- `dashboard/ops_reader.py:521,839,929~955` — 프로세스 구획·`ps` argv 조회가 막히면 모듈 동일성·기동시각이 **미확인**으로 남고 사유가 함께 표시된다.
- `dashboard/app.py:1638` — 코호트 성과는 gross 전용이다(비용 미배선 → `net=None`). 봇 미가동 시 `available=False`.

관련 문서: `../../ARCHITECTURE.md` · `../../PLAN.md`.
