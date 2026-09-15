#!/usr/bin/env python3
"""STOCK DESK 분석 워커 — 사용자가 앱에서 요청한 종목 분석을 라이브로 처리하는 상주 프로세스.

대시보드(keyless)가 `analysis_jobs/` 에 PENDING 마커를 쓰면, 이 워커가 자격증명(KIS_QUOTE_* 시세
조회 + DART)으로 `scripts/analyze_stock.py --next-pending` 을 돌려 CompanyAnalysis·ChartSeries 를
영속하고 surface 스냅샷을 refresh 한다 → desk 가 폴링해 실시간 렌더. job 에 각인된 market(KR|US)에
따라 analyze_stock 이 producer 를 고른다(SU-1 — US 는 같은 계정없는 키로 KIS 해외 시세 TR).

SU-1(2026-08-05): 미장 검색 유니버스 마스터(`data/state/us_universe_master.json`)도 이 워커가 하루
1회 만든다 — NASDAQ 공개 심볼 디렉터리라 keyless 이고, 데스크 검색이 US 티커를 찾으려면 분석보다
**먼저** 있어야 한다.

KP-3b(2026-08-04): 포트폴리오 **편입/제거/재목표(RETARGET)** job 도 이 워커가 드레인한다 — 데스크는
`portfolio_admission_jobs/` 에 요청 마커만 쓰고, 목표 원장(`data/ledger/<mode>/portfolio_targets.json`
+ `portfolio_events.jsonl`)에 실제로 쓰는 프로세스는 **이 워커 하나뿐**이다(단일 writer =
read-modify-write TOCTOU 구조적 제거). keyless·무네트워크(원장 파일 read/write 만).

2026-08-05: **증권사 리포트 인박스**도 이 워커가 드레인한다 — owner 가 개인 자격으로 받은 리포트
PDF 를 `data/inbox/reports/` 에 넣거나(데스크 업로드도 같은 자리) 하면, 텍스트 추출(poppler
`pdftotext`)·종목 매칭(마스터 캐시)·메타/요약(로컬 Ollama)을 거쳐 `data/observe/broker_reports/`
에 기록으로 남긴다. KIS 컨센서스가 빈 분석은 analyze_stock 자식이 Naver Search로 공식 발행처의
직접 PDF를 발견·검증해 같은 intake에 넘긴다(검색 결과 페이지 크롤링 0). 원본은 삭제하지 않고
`processed/` 로 이동하며 PDF 값은 KIS 컨센서스와 합산하지 않는다.

DK-3(2026-08-16): **DART 공시 원문 다이제스트**도 이 워커의 데몬 슬롯이 만든다 — 분석이 이미
받아둔 원문 캐시(`data/observe/dart_analysis_cache/doc_html_*.json`)를 로컬 Ollama 가 읽어
요약·키워드를 같은 디렉터리(`llm_digest_*.json`)에 남긴다. DART·KIS 호출 0(캐시만 읽음) ·
사이클당 3건 · 산출은 표시/프롬프트용 서술이며 risk_level·차단 사유 같은 판정 축에 관여하지 않는다.

DK-1(2026-08-17): **데스크 EVALUATE_SCENARIOS 요청**도 이 워커의 데몬 슬롯이 드레인한다 — 데스크
(`POST /api/stock/evaluate_scenarios`)가 `scenario_evaluation_jobs/` 에 PENDING 마커를 쓰면, 저장
분석과 영속 후보 파일만 읽어 같은 matcher 를 돌리고 결과(또는 근거 부족 `REJECTED`)를 그 job 에
영속한다. 네트워크·주문 호출 0이며 시나리오 큐(진입 권위)에는 쓰지 않는다 — 결과는 표면
`scenario_evaluation_jobs` 섹션으로만 나간다.

DK-8(2026-08-23): **외부 컨텍스트 LLM 판단**도 이 워커의 데몬 슬롯이 만든다 — 표면 export 가 남긴
결정 피처 번들(`data/state/external_context_bundles.json`)의 심볼별 증거를 로컬 Ollama 가 읽어
증거 결속 판단(델타·논지·반대논지·무효화 조건)을 같은 문서에 additive 로 남긴다. 외부 API 콜 0
(번들 파일만 읽음) · 사이클당 3심볼 · 인용 가능한 근거는 **그 심볼 번들의 evidence_ids** 뿐이고,
산출은 표시·측정용이다(정책 authority=SHADOW_DECISION — 진입 경로 비소비).

S12-a/S12-a2(2026-09-05): **EOD 측정 배치 7종**도 이 워커의 단일 데몬 슬롯(``desk-eod-batches``)이
돌린다 — 전부 macOS launchd plist 에만 걸려 있어서 Windows 운영에서는 **한 번도 돌지 않았고**,
"측정 후 가중" 사다리의 측정 계단과 그것을 읽는 데스크 패널이 통째로 비어 있었다. 슬롯 시각(KST)은
plist 를 승계하고 env 로만 조정한다:

  · 03:00 ``run_eod_cohort``      → ledger 파티션 ``cohort_report_<date>.json``(``/api/cohort``)
  · 16:00 ``run_eod_verdict``     → ``verdict_reports/``(``/api/shadow``·``/api/tag_edge``)
  · 16:10 ``run_eod_review``      → ``learning/eod_review/``(로컬 LLM 회고 · verdict 완료 후에만)
  · 16:20 ``run_daily_digest``    → 당일 청산 요약(로그 · env 지정 시 텔레그램)
  · 16:40 ``run_eod_improvement`` → ``learning/improvement/``(``/api/improvement``)
  · 16:50 ``run_data_completeness --market KR`` → ``learning/data_completeness/``(``/api/data_completeness``)
  · 22:00 ``run_data_completeness --market US`` → ``us/learning/data_completeness/``(같은 라우트)

앞의 넷은 래퍼 ``main()`` 을 in-process 로 부르고(배치 계약 1벌), improvement 만 자식 프로세스다
(그 래퍼의 실행 상한이 프로세스 전역 수단이라 워커 메인 스레드를 끊는다). 입력은 이미 영속된
reject 원장·후보 파일·trade_events·로컬 봉 아카이브뿐이라 네트워크는 아카이브 as-of 이후 구간의
KIS quote-only 폴백 하나이고, 주문·계좌 무접촉이다.

W9(2026-09-05): **러너 워치독**도 이 워커의 데몬 슬롯(``desk-runner-watchdog``)이 돌린다 — 9/4
러너가 개장 4시간 전 외부 종료된 뒤 되살리는 스케줄러가 없어 그날 진입이 0이었다(판정기
``trade/infra/runtime/runtime_watchdog.py`` 는 이미 있었고, 구 스케줄이 macOS LaunchAgent 라
Windows 에서 안 돌았다). 5분 주기로 **가동 요구 창**(KR 평일 06:00~16:30 KST · US 개장일
16:30~익일 06:00 KST) 안에서만 heartbeat stale ∧ 프로세스 부재를 확인해 공식 런처
(``scripts/restart_bot.py start``, 데스크 런처 ``delegate_runner_start`` 위임 1곳)에 기동을 맡긴다.
kill 활성·운영자 자동매매 OFF(진입 스위치 잠금/부재)·창 밖이면 기동하지 않고, 30분 안 시도 3회면
breaker 가 열려 경보만 낸다. 관측은 ``data/observe/runner_watchdog.jsonl`` + 스탬프.

🔴 안전: 이 워커는 **read-only 연구 기능**이다 — analyze_stock 은 계정없는 quote 클라이언트
(KisQuoteOnlyConfig, 주문/잔고 구조적 불가) + DART 공시만 쓴다. 주문 경로 무접촉이며, 러너에
대해서는 **기동 위임만** 있고 종료 능력이 없다(kill·진입 스위치는 fail-safe 리더로 읽기만 —
운영자 상태 파일을 쓰지 않는다. 기계 검증 = tests/unit/test_process_boundary.py::
test_analysis_worker_watchdog_starts_the_runner_only_via_the_official_launcher).
포트폴리오 목표 기록도 "무엇을 얼마 비중으로 들고 갈지"의 계획일 뿐 주문이 아니다(집행 = KP-3d).
"자동매매와 무관한 기능"이라 앱 실행 시 함께 기동한다(대표님 2026-08-01 지시).

폴링: PENDING 이 있으면 즉시 드레인(연속 처리), 없으면 짧게 대기. 한 종목 실패는 그 job 만 FAILED
로 마킹되고 워커는 계속 돈다(fail-soft).

실행: python3 scripts/ops/stock_analysis_worker.py   (env-file 은 analyze_stock 기본값 사용)
"""
from __future__ import annotations

import asyncio
import hashlib
import importlib.util
import io
import json
import logging
import logging.handlers
import os
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
from datetime import time as dtime
from pathlib import Path
from typing import IO, Any, NamedTuple, TypeVar
from urllib.parse import urlparse
from zoneinfo import ZoneInfo

import httpx

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

# 아래 둘 다 keyless(주문·KIS 무관) 드레인이라 runner off 여도 desk 조작이 반영된다.
#   · 포트폴리오 편입/제거 = 목표 원장 단일 writer(위 KP-3b 절)
#   · 워치리스트 추가/삭제 = surface 요청 마커 적용
from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore  # noqa: E402
from stockbot.analysis.broker_report_intake import (  # noqa: E402
    drain_report_inbox,  # owner 가 넣은 증권사 리포트 PDF → 종목별 기록(로컬 파일만 · 네트워크 0)
    enrich_one_report_summary,
    load_symbol_names,
    pending_upload_count,
)
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore  # noqa: E402
from stockbot.analysis.evaluate_scenarios_jobs import (  # noqa: E402
    # 데스크가 남긴 EVALUATE_SCENARIOS 요청 판정(저장 분석·후보 파일만 읽음 · 네트워크 0 · 주문 0)
    ScenarioEvaluationJobError,
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    run_scenario_evaluation_job,
)
from stockbot.analysis.external_context_features import (  # noqa: E402
    # DK-8: durable 결정 피처 번들 → 증거 결속 LLM 판단(로컬 Ollama · 주문/외부 API 콜 0)
    load_external_context_bundles,
    produce_symbol_judgment,
    select_judgment_targets,
    settle_external_context_signals,
    store_symbol_judgments,
)
from stockbot.analysis.external_context_features import (  # noqa: E402
    load_policy as load_external_context_policy,
)
from stockbot.analysis.filing_digest import (  # noqa: E402
    # DK-3: 캐시된 DART 공시 원문 → 로컬 LLM 요약·키워드(공시 API 콜 0 · 판정 권한 0)
    TRANSPORT_REJECT_PREFIX,
    document_fingerprint,
    filing_digest_status,
    produce_filing_digest,
)
from stockbot.analysis.public_figure_digest import (  # noqa: E402
    TRANSPORT_REJECT_PREFIX as FIGURE_TRANSPORT_REJECT_PREFIX,
)
from stockbot.analysis.public_figure_digest import (  # noqa: E402
    # owner 2026-08-26: 레이더 원문 실독 — 원문 fetch(피드 host 만) + 로컬 LLM 추출(주문 0)
    digest_cache_dir,
    fetch_post_document,
    produce_public_figure_digest,
    public_figure_digest_status,
)
from stockbot.analysis.public_figure_digest import (  # noqa: E402
    document_fingerprint as figure_document_fingerprint,
)
from stockbot.analysis.public_figure_feed import (  # noqa: E402
    interpret_public_figure_post,
)
from stockbot.analysis.public_figure_store import (  # noqa: E402
    PUBLIC_FIGURE_STORE_FILENAME,
    PublicFigureStore,
)
from stockbot.analysis.quote_poll import (  # noqa: E402
    ACTIVE_INTERVAL_SEC,  # QL 2단 폴 — 데스크 조회용 현재가·전일대비(자동매매 무관·주문 0)
    BASE_INTERVAL_SEC,
    OFF_HOURS_ACTIVE_INTERVAL_SEC,
    expected_us_display_session,
    load_active_watches,
    next_due,
    poll_once,
    us_no_current_session_trade_reason,
)
from stockbot.analysis.refresh_desk_market_data import (  # noqa: E402
    refresh_desk_market_data,
)
from stockbot.analysis.watchlist_disclosure_feed import (  # noqa: E402
    POLL_INTERVAL_SECONDS as WATCHLIST_DISCLOSURE_POLL_SECONDS,
)
from stockbot.analysis.watchlist_disclosure_feed import (  # noqa: E402
    refresh_watchlist_disclosures,
)
from stockbot.app.runtime.idle_policy import xkrx_calendar_or_none  # noqa: E402
from stockbot.learning.exit_attribution.cohort_report import (  # noqa: E402
    # S12-a2 cohort 슬롯 선행조건 — 원장 파티션 열거는 래퍼와 같은 SSOT 만 쓴다
    trade_event_partition_paths,
)
from stockbot.market_data.bars.kis_live_chart_stream import (  # noqa: E402
    KisLiveChartStream,
    resolve_live_targets,
)
from stockbot.markets.kr.calendar.market_session import KR_SESSION_COMPLETE  # noqa: E402
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client  # noqa: E402
from stockbot.markets.kr.sources.kis_sector_master import (  # noqa: E402
    load_master_cache,  # KN-2 섹터 축 해소(업종명 — 추측 0·keyless 디스크 캐시)
    load_sector_names_cache,
)
from stockbot.markets.kr.sources.kr_earnings_calendar import (  # noqa: E402
    symbols_from_latest_candidates,
)
from stockbot.markets.kr.sources.krx_short_balance_inbox import (  # noqa: E402
    STATE_UNSUPPORTED,
    build_short_balance_provider,
    drain_short_balance_inbox,
)
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar  # noqa: E402
from stockbot.markets.us.calendar.us_session import (  # noqa: E402
    ET,
    US_REGULAR_CLOSE,
    US_REGULAR_OPEN,
    UsSessionPhase,
)
from stockbot.markets.us.sources.kis_us_quote_feed import (  # noqa: E402
    UsDisplayQuote,
    UsQuoteUnavailable,
    build_us_quote_client,
    fetch_us_day_trade,
    fetch_us_minute_history,
    fetch_us_quote,
    fetch_us_session_trade,
)
from stockbot.markets.us.sources.nasdaq_universe import (  # noqa: E402
    refresh_us_universe_master,
)
from stockbot.markets.us.sources.sec_edgar_client import SecEdgarClient  # noqa: E402
from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient  # noqa: E402
from stockbot.markets.us.us_market_clock import (  # noqa: E402
    latest_completed_session as latest_completed_us_session,
)
from stockbot.markets.us.us_market_clock import (  # noqa: E402
    us_phase,
)
from stockbot.portfolio.portfolio_admission_jobs import (  # noqa: E402
    PortfolioAdmissionJobStatus,
    drain_portfolio_admission_jobs,
)
from stockbot.portfolio.us_portfolio import (  # noqa: E402
    UsPortfolioJobStatus,
    drain_us_portfolio_jobs,
    load_us_portfolio,
)
from stockbot.scenario.watchlist import (  # noqa: E402
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    WatchlistPolicy,
    evaluate_removal,
    is_persistent_watchlist_record,
    prune,
    remove_registration,
)
from stockbot.shared.contracts.candidate_schema import (  # noqa: E402
    CandidateSchemaError,
    parse_candidate_file,
)
from stockbot.shared.contracts.company_analysis import FilingFinding  # noqa: E402
from stockbot.shared.contracts.core_book import load_core_book  # noqa: E402
from stockbot.shared.contracts.portfolio_ledger import load_target_set  # noqa: E402
from stockbot.shared.contracts.shadow_comparison import (  # noqa: E402
    ShadowComparisonArm,
)
from stockbot.shared.paths import (  # noqa: E402
    DATA_COMPLETENESS_DIRNAME,
    DATA_LEDGER_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    eod_review_dir,
    external_broker_snapshot_path,
    improvement_dir,
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    portfolio_admission_jobs_dir,
    resolve_desk_ledger_dir,
    resolve_desk_state_dir,
    resolve_inbox_dir,
    resolve_knowledge_dir,
    resolve_learning_dir,
    resolve_observe_dir,
    resolve_state_dir,
    sector_flow_snapshot_path,
    shadow_book_path,
    shadow_comparison_book_dir,
    us_cik_map_cache_path,
    us_universe_master_cache_path,
    verdict_reports_dir,
    watchlist_disclosures_path,
    watchlist_path,
)
from stockbot.shared.us_paths import (  # noqa: E402
    US_DATA_LEARNING_DIR,
    US_DATA_LEDGER_DIR,
    US_DATA_OBSERVE_DIR,
    US_DATA_STATE_DIR,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json  # noqa: E402
from stockbot.shared.utils.env_loader import Settings, load_env  # noqa: E402
from stockbot.shared.utils.process_probe import (  # noqa: E402
    configure_utf8_stdio,
    repo_python,
    run_without_console,
)
from stockbot.shared.utils.time_utils import (  # noqa: E402
    is_expired,
    is_kr_manage_session,
    market_trading_date,
    utc_now,
)
from stockbot.strategies.us_candidate_writer import (  # noqa: E402
    read_observed_trading_date,
)
from stockbot.surface.owner_requests import (  # noqa: E402
    SEVERITY_ACTION,
    SEVERITY_INFO,
    OwnerRequest,
    record_owner_requests,
)
from stockbot.surface.surface_export import (  # noqa: E402
    SurfaceWriterActiveError,
    export_surface_snapshot,
)
from stockbot.surface.surface_intake import consume_watchlist_requests  # noqa: E402

# ── 워커 로그 소유(회전) ────────────────────────────────────────────────────────
# 이 프로세스의 stdout/stderr 는 곧 운영 로그다(사이클마다 analyze_stock 자식의 전체 출력을
# 되찍는다 — 5040행). 런처가 그 스트림을 파일에 그냥 붙이던 동안 회전이 **아무 데도** 없어서
# ``data/observe/stock_analysis_worker.log`` 가 3.99GB 까지 자랐다(2026-09-06 실측). 회전은
# 파일 핸들을 닫았다 여는 쪽만 할 수 있고(Windows 는 열린 핸들을 가진 파일을 rename 하지
# 못한다) 그 핸들의 주인은 이 프로세스다 — 그래서 로그 소유를 여기로 가져온다.
_WORKER_LOG_NAME = "stock_analysis_worker.log"
_WORKER_LOG_MAX_BYTES = 50 * 1024 * 1024   # 회전 1개 = 50MB
_WORKER_LOG_BACKUP_COUNT = 5               # 총 상한 ≈ 300MB(현행 + .1~.5)
_IDLE_SLEEP_S = 1.5      # PENDING 없을 때 폴링 간격
_ERROR_BACKOFF_S = 10.0  # analyze_stock 하드 실패 시 크래시 루프 방지
_ANALYZE = "scripts/analyze_stock.py"
# 라이브 분석(quote+DART)에 필요한 자격증명 파일. **없어도 워커는 뜬다** — 분석 드레인만 건너뛰고
# keyless 드레인(편입/제거·워치리스트)은 계속 돈다(CR-3: creds 부재가 편입 경로를 죽이면 안 된다).
_ANALYZE_ENV = _REPO / "env" / "trade.env"   # analyze_stock 의 --env-file 기본값과 같은 파일
# 목표 원장 단일 writer 잠금(프로세스 수명 동안 보유). job 디렉토리 안에 두어 **원장 파티션이
# 아니라 요청 큐**를 지키는 락임을 경로가 말한다.
_WRITER_LOCK_NAME = ".worker.lock"
# 원장 파티션(데스크 화면이 읽는 것과 같은 모드 — shadow 운용의 반사실 파티션).
_LEDGER_MODE = "counterfactual"

_creds_warned = False
# QL 폴 상태(프로세스 수명) — 마지막 실행 monotonic 시각과 재사용 quote 클라이언트.
_quote_client: object | None = None
_quote_client_failed = False
_us_quote_client: object | None = None
_us_quote_client_failed = False
_us_session_ladder_cache: dict[
    tuple[str, str, str], tuple[dict[str, float], float | None]
] = {}
_last_base_poll: float | None = None
_last_active_poll: float | None = None
# 미장 유니버스 마스터를 마지막으로 갱신한 ET 거래일(YYYYMMDD) — 하루 1회 갱신 게이트.
_us_universe_date: str | None = None
_live_chart_thread: threading.Thread | None = None
_surface_enrichment_thread: threading.Thread | None = None
_surface_refresh_lock = threading.Lock()
# Ollama 는 한 GPU 모델 서버다. 해석·공시·인물·외부판단 데몬과 메인 스레드의 리포트 처리가
# 동시에 14B/embedding 모델을 올리면 응답 지연·모델 재적재가 서로 증폭된다. 이 워커의 모든 로컬
# LLM 진입점을 한 슬롯으로 묶되, 시세 폴을 소유한 메인 스레드는 슬롯이 바쁘면 리포트를 다음 틱으로
# 미뤄 화면 신선도를 보존한다.
_local_llm_lock = threading.Lock()
_interpretation_thread: threading.Thread | None = None
_sector_flow_thread: threading.Thread | None = None
_us_bulk_refresh_thread: threading.Thread | None = None
_kr_scan_thread: threading.Thread | None = None
_us_scan_thread: threading.Thread | None = None
_filing_digest_thread: threading.Thread | None = None
_public_figure_digest_thread: threading.Thread | None = None
_external_judgment_thread: threading.Thread | None = None
_watchlist_disclosure_thread: threading.Thread | None = None
_evaluate_scenarios_thread: threading.Thread | None = None
_us_universe_retry_after_monotonic = 0.0
_US_UNIVERSE_ERROR_BACKOFF_S = 300.0
_US_DISPLAY_CALENDAR = UsTradingCalendar()
# KR 확정 휴장 캘린더는 **지연 구성**한다(_kr_holiday_calendar_or_none) — import 시점에 만들면
# 워커 기동이 XKRX 세션 계산만큼 늦어진다. ``_built`` 플래그로 "아직 안 만듦"과 "만들었는데
# 미가용(None)"을 구분해, 미가용 환경에서 매 주기 재시도하지 않는다.
_kr_holiday_calendar: object | None = None
_kr_holiday_calendar_built = False
_SURFACE_ENRICHMENT_SEC = 60.0
_STARTUP_BRIEFING_SOURCES = (
    "official_macro", "macro_predictions", "us_market_brief", "kr_earnings",
    "kr_market_context",
)
_INTERPRETATION_CHECK_SEC = 60.0
_SECTOR_FLOW_CHECK_SEC = 300.0
_US_BULK_REFRESH_CHECK_SEC = 3600.0
_KR_SCAN_CHECK_SEC = 300.0
_US_SCAN_CHECK_SEC = 300.0
# US PREMARKET 스캔의 스케줄 권위는 trade 러너의 21:00 KST 슬롯(stockbot/app/runner.py _SCAN_SLOTS
# 의 ``us_premarket``, 창 21:00~21:45)이다. 이 값은 그 창의 **만료 시각과 같은 HHMM(KST)** 이고,
# 워커는 그 뒤에만 러너-OFF 폴백으로 같은 one-shot 을 띄운다(두 프로세스가 같은 벌크를 겹쳐 돌지
# 않게 하는 유일한 경계 — 겹치면 ``.us_scan.lock`` 경합으로 한쪽이 무산출 exit 0 을 낸다).
_US_PREMARKET_FALLBACK_KST_HHMM = 2145
_FILING_DIGEST_CHECK_SEC = 60.0
# 사이클당 요약 건수 상한(로컬 14b 1건 = 수십 초). 남은 공시는 다음 주기가 이어서 처리한다.
_FILING_DIGEST_PER_CYCLE = 3
_PUBLIC_FIGURE_DIGEST_CHECK_SEC = 300.0
# 연준 원문(영문 장문) 1건 = 로컬 14b 수십 초~수 분 — 사이클당 1건으로 다른 슬롯 기아를 막는다.
_PUBLIC_FIGURE_DIGEST_PER_CYCLE = 1
# 원문 실독 대상 창 — 피드 수집 창(7일)보다 넉넉히 두되 오래된 문서로 LLM 예산을 쓰지 않는다.
_PUBLIC_FIGURE_DIGEST_MAX_AGE_DAYS = 30
_EXTERNAL_JUDGMENT_CHECK_SEC = 300.0
# 사이클당 판단 건수 상한 — filing_digest 와 같은 예산 관례(로컬 14b 1건 = 수십 초).
_EXTERNAL_JUDGMENT_PER_CYCLE = 3
_WATCHLIST_DISCLOSURE_CHECK_SEC = float(WATCHLIST_DISCLOSURE_POLL_SECONDS)
_EVALUATE_SCENARIOS_CHECK_SEC = 300.0
# 사이클당 판정 건수 상한. 1건은 파일 read + 순수 matcher 라 빠르지만, 후보 근거 해소가 관측
# 루트의 candidate 파일을 전수 훑으므로 큐가 밀려도 한 사이클이 길어지지 않게 묶어 둔다.
_EVALUATE_SCENARIOS_PER_CYCLE = 5
_RETENTION_CHECK_SEC = 3600.0  # 하루 1회 게이트는 날짜 스탬프가 소유 — 이 주기는 재시도 간격일 뿐
# S12-a/S12-a2 EOD 배치 슬롯 데몬. 하루 1회 게이트는 배치별 날짜 스탬프가 소유하고 이 주기는
# "슬롯 시각이 지났나"를 보는 간격일 뿐이다(15분 = 슬롯의 최대 지연).
_EOD_BATCH_CHECK_SEC = 900.0
# 슬롯 시각(KST) prior 는 전부 macOS launchd 잡(``scripts/launchd/*.plist``)에서 승계했다 — 그
# 잡들은 운영이 Windows 로 옮겨온 뒤 한 번도 돌지 않았고(S12-a2 원인), 여기가 현행 실행 경로다.
# env ``<배치>_SLOT_KST`` 로 조정하되 마감 후 측정 배치는 마감 전 값을 거부한다(_parse_eod_slot).
_EOD_VERDICT_SLOT_PRIOR = (16, 0)       # com.stockbot.v3.discord.verdict.plist(평일 16:00)
_EOD_REVIEW_SLOT_PRIOR = (16, 10)       # plist 없음 — scripts/run_eod_review.py 권장 배치(verdict 뒤)
_DAILY_DIGEST_SLOT_PRIOR = (16, 20)     # com.stockbot.v3.digest.plist(평일 16:20)
_EOD_IMPROVEMENT_SLOT_PRIOR = (16, 40)  # com.stockbot.v3.trader.improvement.plist(평일 16:40)
# DAT-0 완결성 리포트. KR 은 장마감 배치 뒤(16:50), US 는 21:00~21:45 US 프리마켓 스캔 산출을
# 읽어야 하므로 그 뒤(22:00). 두 시장은 데이터 루트가 달라 **배치도 둘**이다.
_DATA_COMPLETENESS_KR_SLOT_PRIOR = (16, 50)
_DATA_COMPLETENESS_US_SLOT_PRIOR = (22, 0)
_EOD_COHORT_SLOT_PRIOR = (3, 0)         # com.stockbot.v3.trader.cohort.plist(평일 03:00 오프타임)
_EOD_SLOT_WARNED: set[str] = set()
_EOD_BATCH_WAIT_LOGGED: set[str] = set()

_T = TypeVar("_T")


def _run_local_llm(
    operation: str,
    producer: Callable[..., _T],
    /,
    *args: Any,
    **kwargs: Any,
) -> _T:
    """느린 데몬용 단일 Ollama 슬롯. 예외가 나도 ``with``가 슬롯을 반드시 반환한다."""
    started = time.monotonic()
    with _local_llm_lock:
        waited = time.monotonic() - started
        if waited >= 1.0:
            print(f"local Ollama slot acquired {operation} after {waited:.1f}s")
        return producer(*args, **kwargs)


def _try_run_local_llm(
    operation: str,
    producer: Callable[..., _T],
    /,
    *args: Any,
    **kwargs: Any,
) -> tuple[bool, _T | None]:
    """메인 폴링 루프용 비차단 슬롯. 바쁘면 작업을 다음 틱으로 미룬다."""
    if not _local_llm_lock.acquire(blocking=False):
        return False, None
    try:
        return True, producer(*args, **kwargs)
    finally:
        _local_llm_lock.release()
# 이미 출력한 리포트 인박스 실패(파일|사유) — 같은 실패를 매 틱 반복 출력하지 않기 위함.
_report_failures: set[str] = set()


class _QuotePollSymbols(NamedTuple):
    """시장 정체성을 잃지 않은 기본 시세 폴 대상 묶음."""

    kr_holdings: tuple[str, ...] = ()
    kr_targets: tuple[str, ...] = ()
    kr_watchlist: tuple[str, ...] = ()
    us_holdings: tuple[str, ...] = ()
    us_targets: tuple[str, ...] = ()
    us_watchlist: tuple[str, ...] = ()


def _python() -> str:
    return repo_python(_REPO, fallback=sys.executable)


def _settings() -> Settings:
    """데스크와 **같은** env 해석(.env 있으면 로드, 없으면 기본값). 대시보드 main() 과 동일 규약."""
    env_path = _REPO / ".env"
    if env_path.exists():
        return load_env(env_path)
    return Settings({}, source="<defaults>")


def _surface_settings() -> Settings:
    """시장판 producer 설정. 분석용 명시 env를 재사용하되 파일이 없으면 keyless 축만 동작한다."""
    if _ANALYZE_ENV.exists():
        return load_env(_ANALYZE_ENV)
    return _settings()


def worker_dirs() -> tuple[Path, Path, Path]:
    """(state, observe, ledger) — **데스크가 쓰는 것과 같은 env 키**로 해소(CR-9).

    데스크(``dashboard.app.main``)는 ``DASHBOARD_STATE_DIR``/``DASHBOARD_LOG_DIR`` 을 읽고 워커가
    기본 상수만 보면, 오버라이드 환경에서 데스크가 쓴 job 을 워커가 못 찾고(요청 영구 PENDING)
    워커가 쓴 목표를 데스크가 못 읽는다. 해석기를 ``trade.shared.paths`` 한 자리에 두고 양쪽이
    그것만 부른다(계약 테스트가 두 경로의 동일성을 잠근다).

    observe 만 ``DATA_OBSERVE_DIR`` 인 이유: 편입 근거로 읽는 CompanyAnalysis 의 **writer** 가
    ``scripts/analyze_stock.py``(``resolve_observe_dir``)라 그 키를 따라가야 같은 파일을 본다.
    """
    settings = _settings()
    return (
        resolve_desk_state_dir(settings),
        resolve_observe_dir(settings),
        resolve_desk_ledger_dir(settings),
    )


def worker_us_dirs() -> tuple[Path, Path, Path]:
    """(US state, shared analysis observe, US ledger) with the Desk's exact overrides."""
    settings = _settings()
    kr_state, observe, kr_ledger = worker_dirs()
    state = Path(
        settings.get("US_DASHBOARD_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR
    )
    ledger = Path(
        settings.get("US_DASHBOARD_LEDGER_DIR", US_DATA_LEDGER_DIR) or US_DATA_LEDGER_DIR
    )
    if kr_state != Path(DATA_STATE_DIR) and state == Path(US_DATA_STATE_DIR):
        state = kr_state.parent / "us" / "state"
    if kr_ledger != Path(DATA_LEDGER_DIR) and ledger == Path(US_DATA_LEDGER_DIR):
        ledger = kr_ledger.parent / "us" / "ledger"
    return state, observe, ledger


def acquire_single_writer_lock() -> IO[str] | None:
    """목표 원장 단일 writer 배타 락. 획득하면 파일 핸들(프로세스 수명 유지) · 실패면 None.

    "워커는 하나뿐"이라는 전제를 **문서가 아니라 커널이** 강제한다(CR-2). 두 번째 워커가 뜨면
    (런처의 cmdline 중복 감지가 실패해 False 를 돌려주는 경로 포함) 여기서 즉시 걸려
    기동을 포기하므로, read-modify-write 사이클이 겹쳐 편입이 조용히 사라지는 창이 없다.
    락은 프로세스가 죽으면 OS 가 자동 해제하므로 stale lock 청소가 필요 없다
    (POSIX fcntl · Windows msvcrt — ``trade.shared.utils.file_lock``).
    """
    from stockbot.shared.utils.file_lock import try_lock_exclusive

    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    path = portfolio_admission_jobs_dir(state_dir) / _WRITER_LOCK_NAME
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(path, "a+", encoding="utf-8")  # noqa: SIM115
    if not try_lock_exclusive(handle, nonblocking=True):
        handle.close()
        return None
    handle.seek(0)
    handle.truncate()
    handle.write(f"pid={os.getpid()} started={time.strftime('%Y-%m-%dT%H:%M:%S')}\n")
    handle.flush()
    return handle


def _drain_watchlist() -> int:
    """KR/US 관심종목 요청을 시장별 격리 원장에 적용. 실패는 삼켜 워커를 유지한다."""
    try:
        kr_state, _observe_dir, _ledger_dir = worker_dirs()
        us_state, _us_observe_dir, _us_ledger_dir = worker_us_dirs()
        kr_count = consume_watchlist_requests(kr_state)
        us_count = consume_watchlist_requests(us_state, market="US")
        return kr_count + us_count
    except Exception as exc:  # 스토어 손상 등 — 다음 tick 재시도
        print(f"watchlist drain error: {exc!r}", file=sys.stderr)
        return 0


def _drain_portfolio_admissions() -> int:
    """KP-3b 편입/제거 요청을 목표 원장에 적용(단일 writer). 처리 건수 반환.

    실패한 job 은 사유와 함께 FAILED 로 영속되고 데스크가 그 사유를 렌더하므로 여기서는 요약만
    찍는다. 드레인 자체가 터져도(원장 손상 등) 워커는 계속 돈다 — 다음 tick 이 재시도한다.
    surface 스냅샷 재투영은 필요 없다: 데스크의 목표·드리프트 카드는 `/api/portfolio` 가 원장을
    직독한다(표면 export 경유 아님).
    """
    state_dir, observe_dir, ledger_dir = worker_dirs()
    us_state_dir, us_observe_dir, us_ledger_dir = worker_us_dirs()
    try:
        kr_processed = drain_portfolio_admission_jobs(
            state_dir, observe_dir, ledger_dir=ledger_dir,
        )
    except Exception as exc:  # 원장 손상·권한 등 — 다음 tick 재시도
        print(f"portfolio admission drain error: {exc!r}", file=sys.stderr)
        kr_processed = ()
    try:
        us_processed = drain_us_portfolio_jobs(
            us_state_dir, us_observe_dir, us_ledger_dir,
        )
    except Exception as exc:
        print(f"US portfolio admission drain error: {exc!r}", file=sys.stderr)
        us_processed = ()
    for job in kr_processed:
        if job.status is PortfolioAdmissionJobStatus.SUCCEEDED:
            print(
                f"portfolio {job.kind.value} {job.symbol} applied "
                f"(rev {job.applied_revision} · weight {job.applied_weight_frac})"
            )
        else:
            print(
                f"portfolio {job.kind.value} {job.symbol} {job.status.value}: {job.detail}",
                file=sys.stderr,
            )
    for job in us_processed:
        if job.status is UsPortfolioJobStatus.SUCCEEDED:
            print(
                f"US portfolio {job.kind.value} {job.symbol} applied "
                f"(rev {job.applied_revision} · weight {job.target_weight_frac})"
            )
        else:
            print(
                f"US portfolio {job.kind.value} {job.symbol} {job.status.value}: {job.detail}",
                file=sys.stderr,
            )
    return len(kr_processed) + len(us_processed)


def _us_shadow_quote_symbols(path: Path) -> tuple[list[str], list[str]]:
    """US shadow 원장 1개에서 (오픈 보유, 대기 목표) 심볼을 읽는다.

    책을 인스턴스화하지 않는 read-only projection이다. 원장 손상은 호출자가 축별로 보고하고 다른
    저장소 판독을 계속한다.
    """
    raw = read_json_or_none(path)
    if raw is None:
        return [], []
    # DK-18 S12-b: 실물은 us_shadow_book.v2(커밋 995d42c4) — v1 핀은 US 섀도우 시세 폴을 통째로 죽였다.
    # 허용 집합은 external_context_features 와 같은 SSOT 를 쓴다(§3-K 전 인스턴스).
    from stockbot.analysis.external_context_features import US_SHADOW_BOOK_SCHEMAS

    if not isinstance(raw, dict) or raw.get("schema_version") not in US_SHADOW_BOOK_SCHEMAS:
        raise ValueError(f"unsupported US shadow book shape: {path}")
    positions = raw.get("positions")
    pending = raw.get("pending")
    if not isinstance(positions, dict) or not isinstance(pending, list):
        raise ValueError(f"invalid US shadow book collections: {path}")
    holdings = [
        str(row["symbol"])
        for row in positions.values()
        if isinstance(row, dict) and isinstance(row.get("symbol"), str) and row["symbol"]
    ]
    targets = [
        str(row["symbol"])
        for row in pending
        if isinstance(row, dict) and isinstance(row.get("symbol"), str) and row["symbol"]
    ]
    return holdings, targets


def _poll_symbols(state_dir, ledger_dir) -> _QuotePollSymbols:
    """시장별 (보유, 목표, 관심) — 전부 디스크 판독, 실패한 축만 빈 목록(fail-soft).

    보유는 core 원장(KP-3d)과 shadow book 둘 다 본다: owner 가 화면에서 보는 "내 종목"은 그 둘의
    합집합이고, 한쪽이 비어도 다른 쪽 시세는 나와야 한다. US는 별도 portfolio/watchlist/state
    파티션과 LLM_SELECTED + 두 독립 비교 book을 읽어 KR 시세 경로로 잘못 보내지 않는다.
    """
    kr_holdings: list[str] = []
    kr_targets: list[str] = []
    kr_watch: list[str] = []
    us_holdings: list[str] = []
    us_targets: list[str] = []
    us_watch: list[str] = []
    try:
        book = load_core_book(mode=_LEDGER_MODE, ledger_dir=ledger_dir)
        if book.book is not None:
            kr_holdings.extend(position.symbol for position in book.book.positions)
    except Exception as exc:
        print(f"quote poll: core book 판독 실패 {exc!r}", file=sys.stderr)
    try:
        # shadow_book_path 는 **이미 해소된 mode 파티션**을 받는다(계층 루트를 다시 풀지 않는 규약).
        raw = read_json_or_none(shadow_book_path(Path(ledger_dir) / _LEDGER_MODE))
        positions = (raw or {}).get("positions") if isinstance(raw, dict) else None
        # ⚠️ 이 맵의 **키는 종목코드가 아니라 포지션 id**(``439960|S10_wyckoff_spring``)다.
        # 2026-08-05 실측: 키를 그대로 폴에 넘겨 KIS 가 `rt_cd=2 OPSQ2002` 로 거절했다.
        # 종목은 항상 ``positions[*].position.symbol`` 에서만 읽는다.
        if isinstance(positions, dict):
            rows = positions.values()
        elif isinstance(positions, list):
            rows = positions
        else:
            rows = []
        for row in rows:
            inner = row.get("position") if isinstance(row, dict) else None
            symbol = (inner or {}).get("symbol") if isinstance(inner, dict) else None
            if symbol:
                kr_holdings.append(str(symbol))
    except Exception as exc:
        print(f"quote poll: shadow book 판독 실패 {exc!r}", file=sys.stderr)
    try:
        target_set = load_target_set(mode=_LEDGER_MODE, ledger_dir=ledger_dir)
        if target_set.target_set is not None:
            kr_targets.extend(row.symbol for row in target_set.target_set.targets)
    except Exception as exc:
        print(f"quote poll: 목표 원장 판독 실패 {exc!r}", file=sys.stderr)
    try:
        store = WatchlistCurationStore(watchlist_path(state_dir))
        records = store.load()
        kr_watch.extend(store.active_symbols(records))
    except Exception as exc:
        print(f"quote poll: KR 워치리스트 판독 실패 {exc!r}", file=sys.stderr)
    try:
        toss = read_json_or_none(external_broker_snapshot_path(state_dir))
        for row in (toss or {}).get("positions") or []:
            if not isinstance(row, dict) or not isinstance(row.get("symbol"), str):
                continue
            symbol = row["symbol"].strip()
            if not symbol:
                continue
            market = str(row.get("market") or "").strip().upper()
            if market == "US":
                us_holdings.append(symbol)
            else:
                kr_holdings.append(symbol)
    except Exception as exc:
        print(f"quote poll: toss snapshot 판독 실패 {exc!r}", file=sys.stderr)

    us_state_dir, _us_observe_dir, us_ledger_dir = worker_us_dirs()
    try:
        portfolio = load_us_portfolio(us_ledger_dir)
        us_targets.extend(
            str(row["symbol"])
            for row in portfolio["targets"]
            if isinstance(row, dict) and isinstance(row.get("symbol"), str) and row["symbol"]
        )
    except Exception as exc:
        print(f"quote poll: US 목표 원장 판독 실패 {exc!r}", file=sys.stderr)
    try:
        store = WatchlistCurationStore(watchlist_path(us_state_dir))
        records = store.load()
        us_watch.extend(store.active_symbols(records))
    except Exception as exc:
        print(f"quote poll: US 워치리스트 판독 실패 {exc!r}", file=sys.stderr)

    us_books = [("LLM_SELECTED", Path(us_state_dir) / "us_shadow_book.json")]
    us_books.extend(
        (
            arm.value,
            shadow_comparison_book_dir(us_state_dir, arm.value) / "us_shadow_book.json",
        )
        for arm in ShadowComparisonArm
    )
    for label, path in us_books:
        try:
            open_symbols, pending_symbols = _us_shadow_quote_symbols(path)
            us_holdings.extend(open_symbols)
            us_targets.extend(pending_symbols)
        except Exception as exc:
            print(f"quote poll: US {label} book 판독 실패 {exc!r}", file=sys.stderr)

    return _QuotePollSymbols(
        kr_holdings=tuple(kr_holdings),
        kr_targets=tuple(kr_targets),
        kr_watchlist=tuple(kr_watch),
        us_holdings=tuple(us_holdings),
        us_targets=tuple(us_targets),
        us_watchlist=tuple(us_watch),
    )


_universe_cache: frozenset[str] | None = None


def _symbol_universe(state_dir) -> frozenset[str]:
    """KR 종목코드 집합(마스터 캐시 · 프로세스 1회 적재). 실패면 빈 집합 = 실존 검사 비활성."""
    global _universe_cache
    if _universe_cache is None:
        try:
            _universe_cache = frozenset(load_symbol_names(state_dir))
        except Exception:
            _universe_cache = frozenset()
    return _universe_cache


def _quote_client_or_none():
    """계정없는 시세 클라이언트(1회 생성·재사용). creds 없거나 실패면 None(폴만 건너뛴다)."""
    global _quote_client, _quote_client_failed
    if _quote_client is not None or _quote_client_failed:
        return _quote_client
    if not _ANALYZE_ENV.exists():
        _quote_client_failed = True
        return None
    try:
        _quote_client = build_quote_client(load_env(_ANALYZE_ENV))
    except Exception as exc:  # 키 부재·설정 오류 — 폴만 비활성(워커는 계속 돈다)
        _quote_client_failed = True
        print(f"quote poll disabled — 시세 클라이언트 생성 실패: {exc!r}", file=sys.stderr)
        return None
    return _quote_client


def _us_quote_client_or_none():
    """Account-less overseas quotations client.  Never exposes order/account methods."""
    global _us_quote_client, _us_quote_client_failed
    if _us_quote_client is not None or _us_quote_client_failed:
        return _us_quote_client
    if not _ANALYZE_ENV.exists():
        _us_quote_client_failed = True
        return None
    try:
        _us_quote_client = build_us_quote_client(load_env(_ANALYZE_ENV))
    except Exception as exc:
        _us_quote_client_failed = True
        print(f"US quote poll disabled — 시세 클라이언트 생성 실패: {exc!r}", file=sys.stderr)
        return None
    return _us_quote_client


def _expected_us_display_session(
    now: datetime, calendar: UsTradingCalendar = _US_DISPLAY_CALENDAR,
) -> str:
    """Compatibility wrapper around the shared Desk/analysis session decision."""
    return expected_us_display_session(now, calendar)


def _us_session_ladder(client, trade):
    """Resolve the active session price and its latest completed regular close.

    The high-frequency path remains one latest-trade call.  Minute history is fetched only
    on the first visible request for that symbol/date/session and then retained in process
    memory and the durable quote row.  The session is part of the cache key: a PRE snapshot
    cannot supply AFTER's denominator because today's regular close did not exist yet.
    Missing axes stay absent; no price is inferred.
    """
    moment = utc_now()
    et_date = moment.astimezone(ZoneInfo("America/New_York")).strftime("%Y%m%d")
    active_session = str(trade.session).upper()
    cache_key = (trade.symbol, et_date, active_session)
    cached = _us_session_ladder_cache.get(cache_key)
    if cached is not None:
        return cached
    prices: dict[str, float] = {}
    regular_close: float | None = None
    try:
        bars = fetch_us_minute_history(
            client, trade.symbol, nmin=1, target_bars=1_200, excd=trade.excd,
            include_prev_day=True, max_pages=10,
        )
        regular_by_date: dict[str, float] = {}
        for bar in bars:
            try:
                bar_date = datetime.strptime(bar.date, "%Y%m%d").date()
            except ValueError:
                continue
            regular_end = "130000" if _US_DISPLAY_CALENDAR.is_early_close_day(bar_date) else "160000"
            if "093000" <= bar.time < regular_end:
                regular_by_date[bar.date] = bar.close
        completed = latest_completed_us_session(moment, _US_DISPLAY_CALENDAR)
        completed_key = completed.strftime("%Y%m%d") if completed is not None else None
        eligible_regular_dates = (
            [date for date in regular_by_date if date <= completed_key]
            if completed_key is not None else []
        )
        if eligible_regular_dates:
            completed_dates = sorted(eligible_regular_dates)
            regular_close = regular_by_date[completed_dates[-1]]
            prices["REGULAR"] = regular_close
            if len(completed_dates) >= 2:
                prices["PREVIOUS_REGULAR"] = regular_by_date[completed_dates[-2]]
    except Exception as exc:
        print(f"US session ladder normal history failed {trade.symbol}: {exc!r}", file=sys.stderr)
    # Do not use today's daily ``clos`` here: live probe showed it moving with after-hours
    # prints.  If minute history cannot establish a pre-16:00 regular print, the close remains
    # absent rather than fabricating an after-hours price as the regular-session denominator.
    _us_session_ladder_cache[cache_key] = (prices, regular_close)
    return prices, regular_close


def _us_quote_fetcher_or_none():
    client = _us_quote_client_or_none()
    if client is None:
        return None

    def fetch(symbol: str):
        observed_at = utc_now()
        expected = _expected_us_display_session(observed_at, _US_DISPLAY_CALENDAR)
        trade = (
            fetch_us_day_trade(client, symbol)
            if expected == "DAY" else fetch_us_session_trade(client, symbol)
        )
        prior_session_trade = (
            trade is not None and expected != "CLOSED" and trade.session != expected
        )
        if trade is None or prior_session_trade:
            # The latest row can still belong to the preceding session when the new one has
            # not printed yet. Keep it out of the active-session label, but retain an official
            # close reference when available and attach a machine-readable failure receipt.
            try:
                official = fetch_us_quote(
                    client, symbol,
                    excd=(getattr(trade, "excd", None) if trade is not None else None),
                )
            except Exception:
                official = None
            if official is None:
                state_dir, _observe_dir, _ledger_dir = worker_dirs()
                try:
                    universe = read_json_or_none(us_universe_master_cache_path(state_dir)) or {}
                except Exception:
                    universe = {}
                rows = universe.get("symbols") if isinstance(universe, dict) else []
                exchange = next((
                    str(row.get("exchange") or "").upper()
                    for row in rows if isinstance(row, dict)
                    and str(row.get("symbol") or "").upper() == symbol.upper()
                ), "") if isinstance(rows, list) else ""
                if exchange and exchange not in {"NASDAQ", "NYSE", "AMEX"}:
                    return UsQuoteUnavailable(
                        symbol=symbol.upper(), expected_session=expected,
                        failure_code="UNSUPPORTED_VENUE",
                        failure_reason=(
                            f"{exchange} 종목은 현재 KIS NAS/NYS/AMS 시세 범위 밖입니다. "
                            "가격을 다른 거래소 값으로 대체하지 않았습니다."
                        ),
                    )
                return None
            observed = getattr(trade, "session", None)
            return UsDisplayQuote(
                symbol=official.symbol, excd=official.excd, last=official.last,
                diff=official.diff, rate=official.rate, session="CLOSED_REFERENCE",
                session_prices={"CLOSE": official.last}, regular_close=official.last,
                status="REFERENCE", expected_session=expected,
                failure_code="NO_TRADE_THIS_SESSION",
                failure_reason=us_no_current_session_trade_reason(expected, observed),
                source="kis_overseas_quote_close_reference",
            )
        prices, regular_close = _us_session_ladder(client, trade)
        if expected == "CLOSED":
            if regular_close is None:
                return None
            previous_close = prices.get("PREVIOUS_REGULAR")
            if previous_close is None:
                official = fetch_us_quote(client, symbol, excd=trade.excd)
                if (
                    official is not None and official.base > 0
                    and abs(official.last / regular_close - 1.0) <= 0.005
                ):
                    previous_close = official.base
                    prices["PREVIOUS_REGULAR"] = previous_close
            change = (
                regular_close - previous_close if previous_close is not None else None
            )
            change_pct = (
                change / previous_close * 100.0
                if change is not None and previous_close > 0
                else None
            )
            return UsDisplayQuote(
                symbol=trade.symbol, excd=trade.excd, last=regular_close,
                diff=change, rate=change_pct, session="CLOSED",
                session_prices=dict(prices), regular_close=regular_close,
                status="CLOSE", expected_session=expected,
                source="kis_us_minute_regular_close",
            )
        updated = dict(prices)
        updated[trade.session] = trade.last
        return UsDisplayQuote(
            symbol=trade.symbol, excd=trade.excd, last=trade.last,
            diff=trade.diff, rate=trade.rate, session=trade.session,
            session_prices=updated, regular_close=regular_close,
            status="LIVE", expected_session=expected,
            source=("kis_overseas_day_minute" if expected == "DAY"
                    else "kis_overseas_session_trade"),
        )

    return fetch


def _live_chart_targets(state_dir):
    """활성 분석 화면 → WS 구독 대상. 미국 거래소는 NASDAQ 공식 유니버스 캐시에서만 해소."""
    active = load_active_watches(state_dir)
    try:
        raw = read_json_or_none(us_universe_master_cache_path(state_dir)) or {}
    except Exception:
        raw = {}
    rows = raw.get("symbols") if isinstance(raw, dict) else []
    us_exchanges = {
        str(row.get("symbol") or "").upper(): str(row.get("exchange") or "")
        for row in rows if isinstance(row, dict) and row.get("symbol")
    } if isinstance(rows, list) else {}
    targets, _skipped = resolve_live_targets(active, us_exchanges)
    return targets


def _start_live_chart_stream() -> threading.Thread | None:
    """KIS 실시간 차트를 daemon thread로 기동. 분석·리포트 루프를 절대 막지 않는다."""
    global _live_chart_thread
    if _live_chart_thread is not None and _live_chart_thread.is_alive():
        return _live_chart_thread
    client = _quote_client_or_none() or _us_quote_client_or_none()
    if client is None:
        return None
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    config = client.config
    stream = KisLiveChartStream(
        app_key=config.app_key, app_secret=config.app_secret, env=config.env,
        state_dir=state_dir, target_provider=lambda: _live_chart_targets(state_dir),
    )
    thread = threading.Thread(
        target=lambda: asyncio.run(stream.run_forever()), name="kis-live-chart", daemon=True,
    )
    thread.start()
    _live_chart_thread = thread
    return thread


def _drain_quote_poll() -> None:
    """QL 2단 시세 폴 — 주기가 도래한 것만 돈다(매 틱 값싼 시계 검사).

    ①활성 조회(데스크가 보고 있는 종목) = 지원 세션 중 7초 ②기본 폴(보유·목표·관심) = 15초·
    KRX+NXT 표시 세션(08:00~08:50·09:00~20:00)에서 동작, 그 밖은 0. 주문/manage 게이트와는 독립이다.
    """
    global _last_base_poll, _last_active_poll
    client = _quote_client_or_none()
    us_fetch = _us_quote_fetcher_or_none()
    if client is None and us_fetch is None:
        return
    state_dir, _observe_dir, ledger_dir = worker_dirs()
    now = time.monotonic()
    active = load_active_watches(state_dir)
    active_interval = (
        ACTIVE_INTERVAL_SEC if is_kr_manage_session() else OFF_HOURS_ACTIVE_INTERVAL_SEC
    )
    base_due = next_due(_last_base_poll, BASE_INTERVAL_SEC, monotonic=now)
    active_due = bool(active) and next_due(_last_active_poll, active_interval, monotonic=now)
    if not base_due and not active_due:
        return
    symbols = _QuotePollSymbols()
    if base_due:
        symbols = _poll_symbols(state_dir, ledger_dir)
    try:
        result = poll_once(
            state_dir=state_dir, kr_client=client,
            us_fetch_fn=us_fetch,
            holdings=symbols.kr_holdings,
            targets=symbols.kr_targets,
            watchlist=symbols.kr_watchlist,
            us_holdings=symbols.us_holdings,
            us_targets=symbols.us_targets,
            us_watchlist=symbols.us_watchlist,
            include_base=base_due,
        )
    except Exception as exc:  # 폴 실패가 워커를 죽이지 않는다
        print(f"quote poll error: {exc!r}", file=sys.stderr)
        return
    if base_due:
        _last_base_poll = now
    if active_due:
        _last_active_poll = now
    if result.fetched:
        print(
            f"quote poll: {result.fetched}/{result.attempted} 갱신"
            f"(활성 {result.active} · KR시세 {'지원 세션' if result.kr_session else '장외'})"
        )
    for reason in result.skipped_reasons:
        print(f"quote poll note: {reason}")


def _sector_axis(state_dir) -> tuple[dict[str, str], tuple[str, ...]]:
    """(종목→업종명, 업종명 전체). KIS 마스터·업종명 캐시 직독(keyless·네트워크 0).

    지식의 섹터 축은 **캐시에 실제로 있는 이름**으로만 만든다 — 없으면 빈 맵이고, 그러면 그 리포트는
    SECTOR_VIEW 가 되지 않는다(이름을 지어내 지식에 박으면 그 오류가 프롬프트까지 간다).
    """
    try:
        names, _f1, _a1 = load_sector_names_cache(kis_sector_names_cache_path(state_dir))
        markets, _f2, _a2 = load_master_cache(kis_sector_master_cache_path(state_dir))
    except Exception as exc:  # 캐시 부재·손상 — 섹터 축만 비활성(리포트 처리는 계속)
        print(f"sector axis unavailable: {exc!r}", file=sys.stderr)
        return {}, ()
    by_symbol = {
        code: names[row.sector_mid]
        for rows in markets.values()
        for code, row in rows.items()
        if row.sector_mid and names.get(row.sector_mid)
    }
    return by_symbol, tuple(sorted(set(names.values())))


def _drain_short_balance() -> int:
    """공매도 순보유잔고 인박스(``data/inbox/krx_mdc/short_balance/``) 드레인 — keyless·네트워크 0·로컬
    파일만(W11-C · 실측 파일당 ~25ms). 임포트된 파일 수를 돌려준다.

    소스가 KRX MDC 로그인 세션이라 봇이 직접 받지 못하고, owner/lead 가 CSV 를 인박스에 떨어뜨리면
    여기서 공표일 원장(``krx_short_balance_ledger_dir``)으로 옮긴다. LLM 을 부르지 않으므로 리포트
    드레인과 달리 틱당 상한을 두지 않는다. 실패는 파일 사유로 남고 워커는 계속 돈다.
    """
    settings = _settings()
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    inbox_dir = resolve_inbox_dir(settings)
    try:
        outcomes = drain_short_balance_inbox(state_dir=state_dir, inbox_dir=inbox_dir)
    except Exception as exc:  # 데몬 무중단 계약 — 사유만 남긴다
        print(f"short balance drain error: {exc!r}", file=sys.stderr)
        return 0
    imported = 0
    for outcome in outcomes:
        if outcome.status == "IMPORTED":
            imported += 1
            print(f"short balance imported {outcome.filename} → {outcome.rows_written}행")
        elif outcome.status != "DUPLICATE":
            print(f"short balance {outcome.status} {outcome.filename}: {outcome.reason}", file=sys.stderr)
    return imported


# ── owner 요청 채널(봇이 못 하고 사람만 할 수 있는 일) ─────────────────────────────
# 생산자는 **이미 영속된 판정만 읽는다**(네트워크 0 · 재계산 0). 각 축은 자기 try 로 감싸고,
# 예외가 난 축은 evaluated 집합에서 빠져 열린 요청이 조용히 해소되지 않는다(미판정 ≠ 해소).
#: 매 틱 부르되 실제 판정은 이 간격으로만 다시 한다. 요청은 하루 단위로 바뀌는 사실이라 1.5초
#: 틱마다 원장 디렉토리·스탬프를 훑을 이유가 없고, 그렇다고 하루 1회로 묶으면 CSV 를 넣은 owner 가
#: "사라졌나"를 몇 시간 뒤에나 확인하게 된다.
_OWNER_REQUEST_MIN_INTERVAL_S = 60.0
_owner_request_last_run: float = 0.0
# 텔레그램 전송 콜러블. **``main()`` 이 부팅 때 1회 조립**하고 슬롯은 소비만 한다 —
# None 이면 알림 채널 없이 원장·데스크 카드로만 전달된다(요청이 사라지지는 않는다).
_owner_request_notifier: Callable[[str], object] | None = None

_OWNER_REQUEST_MDC_SHORT_BALANCE = "KRX_MDC_SHORT_BALANCE_RECOLLECT"
_OWNER_REQUEST_AAII_TERMS = "AAII_SENTIMENT_TERMS"
_OWNER_REQUEST_SPDR_TERMS = "SPDR_SECTOR_HOLDINGS_TERMS"
#: 게이트 env 키는 문서·요청 문구와 코드가 같은 이름을 말해야 한다(어긋나면 owner 가 없는 키를 켠다).
_AAII_ENABLED_KEY = "AAII_SENTIMENT_ENABLED"
_SPDR_ENABLED_KEY = "SPDR_SECTOR_HOLDINGS_ENABLED"
#: 게이트가 사는 파일(값은 읽지 않는다 — 절차 문구에 자리만 알려 준다).
_TRADER_ENV_LABEL = "env/trade.env"


def _owner_request_short_balance(now: datetime) -> OwnerRequest | None:
    """공매도 순보유잔고(KRX MDC) 재수집 요청. 원장이 LIVE 면 ``None``(= 해소).

    소스가 로그인 세션 화면이라 봇이 직접 받지 못한다 — 판정은 provider 의 신선도 계약
    (``KrxShortBalanceProvider.freshness``, LIVE ≤ 3 거래일) 하나만 쓰고 여기서 임계를 다시 세지
    않는다. 원장 파일은 열지 않는다(디렉토리 목록만).
    """
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    trading_date = now.astimezone(ZoneInfo("Asia/Seoul")).date().strftime("%Y%m%d")
    fresh = build_short_balance_provider(state_dir).freshness(trading_date)
    if fresh.is_live:
        return None
    missing = fresh.state == STATE_UNSUPPORTED
    return OwnerRequest(
        kind=_OWNER_REQUEST_MDC_SHORT_BALANCE,
        title="공매도 순보유잔고 CSV 재수집(KRX MDC 로그인 세션)",
        reason=(
            "공매도 순보유잔고 원장이 비어 있습니다 — 이 축은 수집 전까지 무신호입니다."
            if missing else
            f"마지막 공표일 {fresh.last_published_for}"
            + (f"({fresh.session_gap} 거래일 전)" if fresh.session_gap is not None else "")
            + " — 신선도 계약(3 거래일)을 넘겨 판단 소비가 멈췄습니다."
        ),
        how_to=(
            "크롬에서 KRX 정보데이터시스템 로그인 세션을 연 채 [33001] 개별종목 공매도 순보유잔고 "
            "화면을 연다(공표는 T+2 지연이 정상이다).",
            "KOSPI·KOSDAQ 을 각각 CSV 로 내려받는다(무세션 조회는 HTTP 400 LOGOUT 이라 로그인이 필수다).",
            "받은 파일을 data/inbox/krx_mdc/short_balance/<KOSPI|KOSDAQ>_<공표일 YYYYMMDD>.csv "
            "이름으로 둔다(날짜 = 파일 안의 조회일자).",
            "다음 워커 틱이 자동으로 임포트한다 — 별도 명령은 없고, 이 요청이 사라지는 것이 완료 신호다.",
            "여러 날짜를 한 번에 되받을 때는 lead 가 같은 MDC 페이지에서 window.__ingest([날짜…]) 로 "
            "루프백 수신기에 밀어 넣는다(2026-09-06 482파일 실적).",
        ),
        severity=SEVERITY_ACTION,
        source="stockbot.markets.kr.sources.krx_short_balance_inbox",
        evidence={
            "state": fresh.state,
            "last_published_for": fresh.last_published_for,
            "session_gap": fresh.session_gap,
            "checked_for_trading_date": trading_date,
            "freshness_reason": fresh.reason,
        },
    )


def _owner_request_aaii_terms(now: datetime) -> OwnerRequest | None:
    """AAII 심리 설문 약관 확인·봇 벽 요청. 수집이 실제로 성공하고 있으면 ``None``.

    판정 소스 = ①수집 게이트(env) ②워커 슬롯이 남긴 마지막 회차 스탬프. 발행처 약관 원문을 우리가
    확인하지 못한 사실(``LICENSE_STATUS``)은 코드 상수라 그것만으로는 "지금 owner 가 할 일"이
    되지 않는다 — 게이트가 닫혀 있거나, 켜고도 마지막 회차가 실패했을 때만 요청이다.
    """
    from stockbot.markets.us.sources.aaii_sentiment import LICENSE_STATUS

    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    enabled = settings.get_bool(_AAII_ENABLED_KEY, False)
    stamp = read_json_or_none(observe_dir / "aaii_sentiment_refresh.json") or {}
    status = str(stamp.get("status") or "") or None
    if enabled and status in (None, "OK"):
        # 아직 한 회차도 안 돌았거나(스탬프 없음) 마지막 회차가 정상 — 사람이 할 일이 없다.
        return None
    reason = (
        f"발행처 약관을 확인하지 못해(fail-closed · {LICENSE_STATUS}) 수집이 꺼져 있습니다 — "
        "개인투자자 심리 설문 축이 비어 있습니다."
        if not enabled else
        f"수집이 켜져 있는데 마지막 회차가 {status} 입니다 — "
        f"{stamp.get('blank_reason') or '봇 벽(Imperva 403)으로 보이는 실패'}."
    )
    return OwnerRequest(
        kind=_OWNER_REQUEST_AAII_TERMS,
        title="AAII 심리 설문 — 이용약관 확인(봇 벽)",
        reason=reason,
        how_to=(
            "사람 브라우저로 www.aaii.com 이용약관을 연다(봇 조회는 Imperva 인터스티셜 403 이라 "
            "우리 코드가 원문을 읽지 못한다).",
            f"개인 열람·비재배포가 허용되면 {_TRADER_ENV_LABEL} 의 {_AAII_ENABLED_KEY} 를 true 로 두고, "
            "아니면 false 로 두어 이 축을 비운 채 둔다.",
            "켜 두었는데도 계속 실패하면 그것이 곧 봇 벽이다 — 이 축에는 수동 임포터가 없으므로"
            "(현재 사실) 끄고 비워 두는 것이 정직한 상태다.",
        ),
        severity=SEVERITY_ACTION,
        source="stockbot.markets.us.sources.aaii_sentiment",
        evidence={
            "enabled": enabled,
            "license_status": LICENSE_STATUS,
            "last_status": status,
            "last_refresh_date": stamp.get("refresh_date"),
            "last_blank_reason": stamp.get("blank_reason"),
        },
    )


def _owner_request_spdr_terms(now: datetime) -> OwnerRequest | None:
    """SPDR 섹터 ETF 보유종목 — 발행처 약관 미확인 안내. 수집 게이트가 열려 있으면 ``None``.

    INFO 인 이유: 이 축은 섹터 소속 SSOT 가 아니라 관측·불일치 계량 전용(가중 0)이라 비어 있어도
    매매 판단이 바뀌지 않는다 — 헤더 배지를 켜서 owner 를 부를 일이 아니다.
    """
    from stockbot.markets.us.sources.spdr_sector_holdings import LICENSE_STATUS

    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    if settings.get_bool(_SPDR_ENABLED_KEY, False):
        return None
    stamp = read_json_or_none(observe_dir / "us_sector_etf_holdings_refresh.json") or {}
    return OwnerRequest(
        kind=_OWNER_REQUEST_SPDR_TERMS,
        title="SPDR 섹터 ETF 보유종목 — 발행처 약관 확인",
        reason=(
            f"발행처 이용약관 원문을 확인하지 못해(fail-closed · {LICENSE_STATUS}) 관측이 꺼져 "
            "있습니다 — 섹터 소속 2차 대조가 비어 있습니다(매매 판단에는 쓰지 않는 축입니다)."
        ),
        how_to=(
            "사람 브라우저로 ssga.com 의 이용약관을 확인한다(법무 문서 경로가 robots 금지라 "
            "자동 조회 대상이 아니다).",
            f"개인 열람·비재배포가 허용되면 {_TRADER_ENV_LABEL} 의 {_SPDR_ENABLED_KEY} 를 true 로 둔다.",
            "켜지 않아도 매매 판단은 그대로다 — 이 축은 관측·불일치 계량 전용(가중 0)이고 섹터 소속 "
            "정본은 계속 NASDAQ 스크리너다.",
        ),
        severity=SEVERITY_INFO,
        source="stockbot.markets.us.sources.spdr_sector_holdings",
        evidence={
            "enabled": False,
            "license_status": LICENSE_STATUS,
            "last_status": stamp.get("status"),
            "last_refresh_date": stamp.get("refresh_date"),
        },
    )


#: (kind, 생산자) — 새 축은 여기 한 줄만 추가하면 원장·API·화면까지 그대로 흐른다.
_OWNER_REQUEST_PRODUCERS = (
    (_OWNER_REQUEST_MDC_SHORT_BALANCE, _owner_request_short_balance),
    (_OWNER_REQUEST_AAII_TERMS, _owner_request_aaii_terms),
    (_OWNER_REQUEST_SPDR_TERMS, _owner_request_spdr_terms),
)


def build_owner_request_notifier(env_file: str | None = None) -> Callable[[str], object] | None:
    """새 ACTION/URGENT owner 요청 → 텔레그램 1회 전송 콜러블. 자격증명이 없으면 ``None``.

    W12-A 는 원장에 ``notify`` seam 만 뚫어 두고 전송 구현을 붙이지 않았다 — 그래서 "사람만 할 수
    있는 일"이 생겨도 owner 가 데스크를 열어 봐야만 알았다(휴대폰으로 오는 길이 없었다).

    자격증명 경로는 **다이제스트 슬롯이 쓰는 그 파일 하나**(``DAILY_DIGEST_ENV_FILE``,
    :func:`_daily_digest_env_file`)다 — 워커에 텔레그램 자격증명 출처를 두 벌 두면 한쪽만 켜진
    상태가 생겨 owner 가 "무엇이 켜져 있나"를 파일 두 개로 추론해야 한다. 값은 읽기만 하고 어떤
    env 파일도 쓰지 않는다.

    **조립은 ``main()`` 만 한다**(``_owner_request_notifier`` 전역). 슬롯이 스스로 자격증명을
    만들면 이 함수를 부르는 모든 호출(테스트 포함)이 실제 전송 능력을 갖게 된다 — 부팅하지 않은
    프로세스는 알림 능력이 없어야 한다.

    부재·placeholder·판독 실패는 **정직한 미가동**이다: 사유만 남기고 ``None`` 을 돌려주며 요청
    자체는 원장·데스크 카드로 계속 전달된다(알림 부재가 요청을 숨기지 않는다). 사유 문장에는
    토큰도 경로도 싣지 않는다.
    """
    env_file = _daily_digest_env_file() if env_file is None else env_file
    if not env_file:
        print(
            "owner request notify: 텔레그램 채널 미설정 — 요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None
    try:
        # import 는 여기서 — 자격증명이 없는 환경에서 표면 모듈을 끌어오지 않는다(다이제스트 관례).
        from stockbot.surface.telegram.notifier import TelegramNotifier

        notifier = TelegramNotifier.from_settings(load_env(env_file), timeout=4.0)
    except Exception as exc:  # env 판독 실패·표면 import 실패 — 워커는 계속 돈다
        print(
            f"owner request notify unavailable ({type(exc).__name__}) — "
            "요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None
    if not notifier.enabled:
        print(
            "owner request notify: 텔레그램 자격증명 부재/placeholder — "
            "요청은 원장·데스크 카드로만 전달합니다",
            file=sys.stderr,
        )
        return None

    def _send(text: str) -> None:
        if not notifier.send(text):
            # 실패를 **예외로** 올린다 — record_owner_requests 는 예외일 때만 notified 각인을
            # 건너뛰므로(다음 회차 재시도), 조용히 False 를 삼키면 "보냈다"고 거짓 각인된다.
            raise RuntimeError("telegram send failed")

    return _send


def _refresh_owner_requests(now: datetime | None = None, *, force: bool = False) -> bool:
    """owner 요청 원장 정산 — 틱당 1회 호출, 실제 판정은 최소 간격마다(네트워크 0 · 주문 0).

    정산했으면 True. 축 하나가 실패해도 나머지는 정산되고, 실패한 축의 열린 요청은 그대로 둔다
    (판정 실패를 "해결됨"으로 바꾸지 않는다).
    """
    global _owner_request_last_run
    if (
        not force
        and _owner_request_last_run
        and (time.monotonic() - _owner_request_last_run) < _OWNER_REQUEST_MIN_INTERVAL_S
    ):
        return False
    _owner_request_last_run = time.monotonic()
    moment = now or utc_now()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    active: list[OwnerRequest] = []
    evaluated: list[str] = []
    for kind, produce in _OWNER_REQUEST_PRODUCERS:
        try:
            request = produce(moment)
        except Exception as exc:  # 축 하나의 실패가 채널 전체를 막지 않는다
            print(f"owner request producer {kind} failed: {exc!r}", file=sys.stderr)
            continue
        evaluated.append(kind)
        if request is not None:
            active.append(request)
    try:
        summary = record_owner_requests(
            active, evaluated_kinds=evaluated, observe_dir=observe_dir,
            now=moment.isoformat(),
            # W12-A 잔여: 신규 ACTION/URGENT 1건 = 텔레그램 1회(재발화 재전송 0 — 각인은 원장이 소유).
            notify=_owner_request_notifier,
        )
    except Exception as exc:  # 원장 쓰기 실패도 워커를 죽이지 않는다
        print(f"owner request ledger write failed: {exc!r}", file=sys.stderr)
        return False
    for request_id in summary["opened"] + summary["reopened"]:
        print(f"owner request open: {request_id}")
    for request_id in summary["resolved"]:
        print(f"owner request resolved: {request_id}")
    for request_id in summary["notified"]:
        print(f"owner request notified: {request_id}")
    return True


def _drain_broker_reports() -> int:
    """증권사 리포트 인박스(``data/inbox/reports/``) 드레인 — keyless·네트워크 0. 처리 건수 반환.

    owner 가 직접 받은 리포트 PDF 를 봇이 읽는 유일한 경로다(크롤링 0). 데스크 업로드도 같은
    인박스에 파일만 떨어뜨리므로 실제 파싱·요약·영속은 여기 한 곳에서만 일어난다(단일 처리자).
    한 파일의 실패는 그 파일 사유로 남고 워커는 계속 돈다. 요약(로컬 LLM)이 꺼져 있거나 실패해도
    발췌·메타는 저장된다.

    같은 오류를 매 틱 반복 출력하지 않도록 실패는 (파일, 사유) 단위로 한 번만 찍는다 — 이동조차
    못 한 파일은 인박스에 남아 다음 틱에 다시 시도된다.

    **틱당 1건**만 처리한다: 요약 1건이 로컬 14b 로 실측 80초라, 여러 장을 한 틱에 몰아 처리하면
    그 시간 동안 편입/워치/분석 드레인이 멈춰 데스크 버튼이 먹통처럼 보인다(리포트는 급하지 않고
    편입은 급하다). 남은 파일은 다음 틱이 이어서 처리한다.
    """
    settings = _settings()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    inbox_dir = resolve_inbox_dir(settings)
    # 빈 인박스에서 종목 마스터(수천 행)를 매 틱 파싱하지 않는다 — 먼저 값싼 디렉토리 확인.
    if pending_upload_count(inbox_dir) == 0:
        try:
            ran, enriched = _try_run_local_llm(
                "broker_report_backfill",
                enrich_one_report_summary,
                observe_dir=observe_dir,
                inbox_dir=inbox_dir,
            )
        except Exception as exc:
            print(f"broker report summary backfill error: {exc!r}", file=sys.stderr)
            return 0
        if not ran:
            return 0
        if enriched is None:
            return 0
        if enriched.status == "REGISTERED":
            print(f"broker report summary enriched {enriched.source_file}")
        else:
            print(
                f"broker report summary backfill FAILED {enriched.source_file}: {enriched.detail}",
                file=sys.stderr,
            )
        return 1
    sector_by_symbol, sector_names = _sector_axis(state_dir)
    try:
        ran, outcomes = _try_run_local_llm(
            "broker_report_intake",
            drain_report_inbox,
            inbox_dir,
            observe_dir=observe_dir,
            master_names=load_symbol_names(state_dir),
            # KN-2: 리포트 요약을 지식으로 자동 축적(재추출 0). 섹터 축은 마스터 캐시로만 해소한다.
            knowledge_root=resolve_knowledge_dir(settings),
            sector_by_symbol=sector_by_symbol,
            sector_names=sector_names,
            limit=1,
        )
    except Exception as exc:  # 인박스 접근 실패 등 — 다음 tick 재시도
        print(f"broker report drain error: {exc!r}", file=sys.stderr)
        return 0
    if not ran or outcomes is None:
        return 0
    for outcome in outcomes:
        if outcome.status == "REGISTERED":
            report = outcome.report
            where = (report.storage_symbol if report is not None else "?")
            print(f"broker report registered {outcome.source_file} → {where}")
        elif outcome.status == "DUPLICATE":
            print(f"broker report skipped(중복) {outcome.source_file}")
        else:
            key = f"{outcome.source_file}|{outcome.detail}"
            if key not in _report_failures:
                _report_failures.add(key)
                print(
                    f"broker report FAILED {outcome.source_file}: {outcome.detail}",
                    file=sys.stderr,
                )
    return len(outcomes)


def _agenda_partition_dir(settings: Settings) -> Path | None:
    """회고 의제 원장이 사는 모드 파티션(``<ledger>/counterfactual``). shadow 아니면 None.

    러너 ``stockbot.app.runner._agenda_log_dir`` 와 같은 값이어야 두 프로세스가 같은 원장에
    적는다(파티션이 갈리면 주간 회고가 의제를 절반만 본다). ledger 루트는 데스크·워커 공용
    해석기(:func:`worker_dirs`)를 쓴다.
    """
    getter = getattr(settings, "get", None)  # 테스트 스텁·부분 settings 객체 허용(기본 = shadow)
    mode = (getter("TRADE_MODE", "shadow") if callable(getter) else "shadow") or "shadow"
    if str(mode).strip().lower() != "shadow":
        return None
    from stockbot.app.runtime.run_mode import RunMode

    _state, _observe, ledger_dir = worker_dirs()
    return Path(ledger_dir) / RunMode.COUNTERFACTUAL.value


def _refresh_snapshot(*, startup: bool = False) -> bool:
    """봇 OFF 데스크의 시장판까지 보강해 재투영한다. 런타임 writer가 살아 있으면 양보한다."""
    # Interpretation, watchlist and background loops can all request a projection.  Serializing the
    # whole refresh avoids two in-process producers interleaving cache refreshes and Windows atomic
    # replacements.  A duplicate request yields; the active cycle publishes the same durable inputs.
    if not _surface_refresh_lock.acquire(blocking=False):
        return False
    try:
        settings = _surface_settings()
        refresh_desk_market_data(
            settings,
            state_dir=resolve_state_dir(settings),
            earnings_symbols=_desk_earnings_symbols(settings),
            only_sources=_STARTUP_BRIEFING_SOURCES if startup else None,
            force_sources=_STARTUP_BRIEFING_SOURCES if startup else (),
            # STR-10: holding_events 는 하루 1 lease(desk_source_health cadence 24h)다 — 워커가
            # 러너보다 먼저 그 lease 를 가져가고 파티션을 안 넘기면 그날 실적 당일 재평가 의제가
            # 영영 기록되지 않는다. 러너 ``_agenda_log_dir`` 와 **같은 좌표**를 넘긴다.
            ledger_partition_dir=_agenda_partition_dir(settings),
        )
        export_surface_snapshot(
            settings,
            allow_network_enrichment=True,
            # Research Desk owns factual briefing persistence even while the trading runner is OFF.
            # The store deduplicates by snapshot identity; active runner writers are still yielded to.
            archive_market_brief=True,
            require_inactive_writer=True,
        )
    except SurfaceWriterActiveError:
        return False
    except Exception as exc:
        print(f"desk surface enrichment failed: {exc!r}", file=sys.stderr)
        return False
    finally:
        _surface_refresh_lock.release()
    return True


def _desk_earnings_symbols(settings: Settings) -> list[str]:
    """Desk-only earnings refresh population from the same observe root as surface export."""
    return symbols_from_latest_candidates(
        candidates_dir(resolve_observe_dir(settings))
    )


def _surface_enrichment_loop() -> None:
    """자동매매 러너와 독립적으로 시장판을 갱신한다. 실패는 다음 주기에 다시 시도한다."""
    # App/worker start must not wait for every slow news/research source before its first current
    # briefing.  Force the four decision-bearing, bounded sources once, publish, then run the normal
    # cadence-governed full cycle immediately.
    _refresh_snapshot(startup=True)
    while True:
        _refresh_snapshot()
        time.sleep(_SURFACE_ENRICHMENT_SEC)


def _start_surface_enrichment() -> threading.Thread:
    global _surface_enrichment_thread
    if _surface_enrichment_thread is not None and _surface_enrichment_thread.is_alive():
        return _surface_enrichment_thread
    thread = threading.Thread(
        target=_surface_enrichment_loop,
        name="desk-surface-enrichment",
        daemon=True,
    )
    thread.start()
    _surface_enrichment_thread = thread
    return thread


def _refresh_interpretation_once() -> bool:
    """Generate the display-only local Advisor brief independently of the trading runner."""
    settings = _surface_settings()
    if not settings.get_bool("INTERPRETATION_BRIEF_ENABLED", True):
        return False
    from stockbot.analysis.interpretation_brief import (
        _DEFAULT_MODEL,
        refresh_interpretation_brief,
    )

    result = _run_local_llm(
        "interpretation_brief",
        refresh_interpretation_brief,
        resolve_state_dir(settings),
        resolve_observe_dir(settings),
        model=settings.get("INTERPRETATION_MODEL", _DEFAULT_MODEL) or _DEFAULT_MODEL,
        knowledge_root=resolve_knowledge_dir(settings),
    )
    if result is None:
        return False
    # Project the newly persisted interpretation.  If a runtime writer became active meanwhile,
    # _refresh_snapshot yields and the next normal runtime export will pick up the same file.
    _refresh_snapshot()
    return True


def _interpretation_loop() -> None:
    while True:
        try:
            _refresh_interpretation_once()
        except Exception as exc:
            print(f"desk interpretation refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_INTERPRETATION_CHECK_SEC)


def _start_interpretation_refresh() -> threading.Thread:
    global _interpretation_thread
    if _interpretation_thread is not None and _interpretation_thread.is_alive():
        return _interpretation_thread
    thread = threading.Thread(
        target=_interpretation_loop,
        name="desk-interpretation",
        daemon=True,
    )
    thread.start()
    _interpretation_thread = thread
    return thread


def _latest_completed_sector_flow_date(now=None) -> str | None:
    """지수 캐시 거래일 집합에서 최신 완료 KR 세션(YYYY-MM-DD)을 고른다."""
    from stockbot.markets.kr.calendar.market_session import latest_completed_session
    from stockbot.markets.kr.market_context.krx_index_history import load_cache
    from stockbot.shared.paths import index_history_cache_path

    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    dates = set()
    for board in ("KOSPI", "KOSDAQ"):
        for raw, ohlc in load_cache(index_history_cache_path(board, state_dir)).items():
            if ohlc is None:
                # Cache keys also contain confirmed weekends/holidays.  Treating those markers as
                # completed sessions makes the EOD producer request (and endlessly retry) a date
                # on which every security correctly has zero flow rows.
                continue
            try:
                dates.add(datetime.strptime(raw, "%Y%m%d").date())
            except (TypeError, ValueError):
                continue
    completed = latest_completed_session(now or utc_now(), dates)
    return completed.isoformat() if completed is not None else None


def _refresh_sector_flow_once() -> bool:
    """최신 완료세션 업종 수급이 없을 때 read-only EOD producer를 한 번 실행한다."""
    if not _ANALYZE_ENV.exists():
        return False
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    data_date = _latest_completed_sector_flow_date()
    if data_date is None:
        return False
    current = read_json_or_none(sector_flow_snapshot_path(observe_dir, market="KR"))
    if isinstance(current, dict) and current.get("data_date") == data_date:
        return False
    proc = run_without_console(
        [
            _python(), "scripts/run_eod_sector_flow.py",
            "--kis-env-file", str(_ANALYZE_ENV), "--date", data_date,
        ],
        cwd=str(_REPO), capture_output=True, text=True,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    return proc.returncode == 0


def _sector_flow_loop() -> None:
    """전 유니버스 EOD 수급은 느리므로 시세·surface와 분리된 단일 데몬에서만 실행한다."""
    while True:
        try:
            _refresh_sector_flow_once()
        except Exception as exc:
            print(f"sector flow refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_SECTOR_FLOW_CHECK_SEC)


def _start_sector_flow_refresh() -> threading.Thread:
    global _sector_flow_thread
    if _sector_flow_thread is not None and _sector_flow_thread.is_alive():
        return _sector_flow_thread
    thread = threading.Thread(
        target=_sector_flow_loop,
        name="desk-sector-flow",
        daemon=True,
    )
    thread.start()
    _sector_flow_thread = thread
    return thread


def _active_disclosure_watchlist_rows() -> list[dict[str, object]]:
    """Load the two market-partitioned watchlists without mutating either store."""
    kr_state, _observe_dir, _ledger_dir = worker_dirs()
    us_state, _us_observe_dir, _us_ledger_dir = worker_us_dirs()
    try:
        kr_names = load_symbol_names(kr_state)
    except Exception:
        kr_names = {}
    rows: list[dict[str, object]] = []
    for market, state_dir, names in (
        ("KR", kr_state, kr_names),
        ("US", us_state, {}),
    ):
        try:
            records = WatchlistCurationStore(watchlist_path(state_dir)).load()
        except Exception as exc:
            print(f"{market} 공시 감시 관심종목 판독 실패: {exc!r}", file=sys.stderr)
            continue
        for record in records.values():
            if not record.active:
                continue
            rows.append({
                "symbol": record.symbol,
                "name": names.get(record.symbol, record.symbol),
                "market": market,
                "active": True,
            })
    return rows


def _sec_watchlist_fetcher(now: datetime):
    """Build one-cycle SEC clients so issuer payload caching has a bounded lifetime."""
    us_state, _observe_dir, _ledger_dir = worker_us_dirs()
    edgar = SecEdgarClient(
        cik_map_path=us_cik_map_cache_path(us_state), now=now.astimezone(UTC),
    )
    submissions = SecSubmissionsClient()

    def fetch(symbol: str, pit_cutoff: str) -> list[dict[str, object]]:
        cik = edgar.cik_for(symbol)
        if cik is None:
            raise LookupError(f"SEC CIK mapping missing for {symbol}")
        filings = submissions.fetch_filings(cik, pit_cutoff=pit_cutoff, limit=30)
        return [{
            "accession_number": item.accession_number,
            "filed_date": item.filed_date,
            "accepted_at": item.accepted_at,
            "report_date": item.report_date,
            "form": item.form,
            "primary_document": item.primary_document,
            "items": list(item.items),
            "archive_url": item.archive_url,
        } for item in filings]

    return fetch


def _refresh_watchlist_disclosures_once(now: datetime | None = None) -> bool:
    """Refresh fast watchlist receipts; OpenDART/SEC are read-only and order-incapable."""
    stamp = now or datetime.now(UTC)
    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    watch_rows = _active_disclosure_watchlist_rows()
    dart_key = (settings.get("DART_API_KEY") or "").strip()
    sec_fetch = _sec_watchlist_fetcher(stamp) if any(
        row.get("market") == "US" for row in watch_rows
    ) else None
    with httpx.Client(timeout=30.0) as http:
        def get_json(url: str, params: dict[str, str]) -> dict[str, object]:
            response = http.get(url, params=params)
            response.raise_for_status()
            payload = response.json()
            if not isinstance(payload, dict):
                raise RuntimeError("OpenDART response is not an object")
            return payload

        def get_bytes(url: str, params: dict[str, str]) -> bytes:
            response = http.get(url, params=params)
            response.raise_for_status()
            return response.content

        record = refresh_watchlist_disclosures(
            watchlist_rows=watch_rows,
            output_path=watchlist_disclosures_path(observe_dir),
            document_cache_dir=observe_dir / "dart_analysis_cache",
            dart_api_key=dart_key or None,
            dart_get_json=get_json if dart_key else None,
            dart_get_bytes=get_bytes if dart_key else None,
            sec_fetch_filings=sec_fetch,
            now=stamp,
        )
    _refresh_snapshot()
    print(
        "watchlist disclosures "
        f"status={record.get('status')} rows={len(record.get('rows') or [])} "
        f"new={record.get('new_in_this_poll')} docs={record.get('document_fetches')}"
    )
    return record.get("status") in {"LIVE", "EMPTY", "PARTIAL"}


def _watchlist_disclosure_loop() -> None:
    while True:
        try:
            _refresh_watchlist_disclosures_once()
        except Exception as exc:
            print(f"watchlist disclosure refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_WATCHLIST_DISCLOSURE_CHECK_SEC)


def _start_watchlist_disclosures() -> threading.Thread:
    global _watchlist_disclosure_thread
    if _watchlist_disclosure_thread is not None and _watchlist_disclosure_thread.is_alive():
        return _watchlist_disclosure_thread
    thread = threading.Thread(
        target=_watchlist_disclosure_loop,
        name="desk-watchlist-disclosures",
        daemon=True,
    )
    thread.start()
    _watchlist_disclosure_thread = thread
    return thread


def _cached_document_html(path: Path) -> str | None:
    """캐시된 DART 원문 HTML. 파일 부재·손상은 None(다음 주기 재시도) — 워커를 죽이지 않는다."""
    try:
        cached = read_json_or_none(path)
    except (OSError, ValueError):
        return None
    if not isinstance(cached, dict):
        return None
    html = cached.get("html")
    return html if isinstance(html, str) and html.strip() else None


def _refresh_filing_digest_once(limit: int = _FILING_DIGEST_PER_CYCLE) -> bool:
    """DK-3: 이미 캐시된 DART 공시 원문을 로컬 LLM 이 읽어 요약·키워드를 만든다.

    **DART·KIS 무접촉** — 원문은 분석이 이미 받아둔 ``doc_html_*.json`` 만 읽는다(공시 API 콜 0).
    사이클당 최대 ``limit`` 건만 처리한다: 14b 요약 1건이 수십 초라, 몰아 처리하면 그동안 다른
    데스크 슬롯이 굶는다. 로컬 LLM 이 응답하지 않으면 그 사이클을 즉시 접고(캐시 오염 0) 다음
    주기에 다시 시도한다.
    """
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    cache_dir = observe_dir / "dart_analysis_cache"
    if not cache_dir.exists():
        return False
    catalog = CompanyAnalysisStore(observe_dir).load_all()
    produced = 0
    seen: set[str] = set()
    # Fast watchlist feed first: these are the operator's newest receipts.  The collector already
    # fetched and fingerprinted only bounded important documents; this loop remains DART-call free.
    feed = read_json_or_none(watchlist_disclosures_path(observe_dir))
    feed_rows = feed.get("rows") if isinstance(feed, dict) else []
    for row in feed_rows if isinstance(feed_rows, list) else []:
        if produced >= max(0, limit):
            return produced > 0
        if not isinstance(row, dict) or row.get("source") != "OpenDART":
            continue
        receipt = str(row.get("receipt_no") or "")
        expected_fingerprint = str(row.get("source_doc_fingerprint") or "")
        if row.get("document_status") != "PARSED" or receipt in seen or not expected_fingerprint:
            continue
        seen.add(receipt)
        html = _cached_document_html(cache_dir / f"doc_html_{receipt}.json")
        if html is None or document_fingerprint(html) != expected_fingerprint:
            continue
        if filing_digest_status(
            cache_dir, receipt, source_doc_fingerprint=expected_fingerprint,
        ) is not None:
            continue
        findings: list[FilingFinding] = []
        for raw_finding in row.get("findings") or []:
            try:
                findings.append(FilingFinding.from_dict(raw_finding))
            except Exception:
                continue
        record = _run_local_llm(
            "filing_digest",
            produce_filing_digest,
            receipt_no=receipt,
            document_html=html,
            title=str(row.get("title") or "OpenDART 공시"),
            findings=tuple(findings),
            document_cache_dir=cache_dir,
        )
        produced += 1
        reason = str(record.get("reject_reason") or "")
        if reason.startswith(TRANSPORT_REJECT_PREFIX):
            print(
                f"filing digest 보류(로컬 LLM 미응답) {receipt}: {reason}",
                file=sys.stderr,
            )
            return False
        if record.get("status") == "PRODUCED":
            print(f"filing digest produced {row.get('symbol')} {receipt}")
        else:
            print(f"filing digest rejected {receipt}: {reason}", file=sys.stderr)
    for analysis in catalog.analyses:
        # KR 전용: 원문 캐시(document.xml)와 14자리 접수번호는 DART 계약이다. 미장 SEC 공시는
        # 원문 캐시 자체가 다른 경로라 여기서 다루지 않는다(US 는 별도 슬라이스 소관).
        if analysis.identity.market != "KR":
            continue
        for fact in analysis.disclosures:
            if produced >= max(0, limit):
                return produced > 0
            if fact.document_status != "PARSED" or fact.receipt_no in seen:
                continue
            seen.add(fact.receipt_no)
            html = _cached_document_html(cache_dir / f"doc_html_{fact.receipt_no}.json")
            if html is None:
                continue
            fingerprint = document_fingerprint(html)
            # 분석이 pin 한 원문과 캐시 파일 내용이 같은지 확인한다(다른 원문 위에서 만든 요약을
            # 그 공시에 붙이지 않는다). 구조화 사실이 합쳐진 receipt 는 source_revision 이
            # ``…:<지문>+dart:structured:…`` 라 꼬리 비교로는 못 맞춘다 — 정확한 조각을 찾는다.
            if f"dart:disclosure:{fact.receipt_no}:{fingerprint}" not in fact.source_revision:
                continue
            if filing_digest_status(
                cache_dir, fact.receipt_no, source_doc_fingerprint=fingerprint,
            ) is not None:
                continue
            record = _run_local_llm(
                "filing_digest",
                produce_filing_digest,
                receipt_no=fact.receipt_no,
                document_html=html,
                title=fact.title,
                findings=fact.findings,
                document_cache_dir=cache_dir,
            )
            produced += 1
            reason = str(record.get("reject_reason") or "")
            if reason.startswith(TRANSPORT_REJECT_PREFIX):
                print(
                    f"filing digest 보류(로컬 LLM 미응답) {fact.receipt_no}: {reason}",
                    file=sys.stderr,
                )
                return False
            if record.get("status") == "PRODUCED":
                print(
                    f"filing digest produced {analysis.identity.symbol} {fact.receipt_no}"
                )
            else:
                print(
                    f"filing digest rejected {fact.receipt_no}: {reason}", file=sys.stderr,
                )
    return produced > 0


def _filing_digest_loop() -> None:
    """공시 요약은 느린 로컬 LLM 작업이라 시세·분석 드레인과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _refresh_filing_digest_once()
        except Exception as exc:
            print(f"filing digest refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_FILING_DIGEST_CHECK_SEC)


def _start_filing_digest() -> threading.Thread:
    global _filing_digest_thread
    if _filing_digest_thread is not None and _filing_digest_thread.is_alive():
        return _filing_digest_thread
    thread = threading.Thread(
        target=_filing_digest_loop,
        name="desk-filing-digest",
        daemon=True,
    )
    thread.start()
    _filing_digest_thread = thread
    return thread


def _public_figure_allowed_hosts() -> frozenset[str]:
    """검증 레지스트리의 피드 host 만 원문 fetch 허용 — 레지스트리 밖 host 로 나가지 않는다."""
    try:
        registry = json.loads(
            (_REPO / "config" / "public_figure_sources.json").read_text(encoding="utf-8")
        )
        hosts = {
            urlparse(str(source.get("url") or "")).hostname
            for source in registry.get("sources") or []
        }
        return frozenset(host for host in hosts if host)
    except Exception as exc:
        print(f"public figure digest: 레지스트리 판독 실패 {exc!r}", file=sys.stderr)
        return frozenset()


def _refresh_public_figure_digest_once(limit: int = _PUBLIC_FIGURE_DIGEST_PER_CYCLE) -> bool:
    """owner 2026-08-26: 레이더 post 원문을 AI 가 실제로 읽어 핵심을 추출한다.

    원문 fetch 는 검증 피드와 같은 host 만, LLM 은 localhost Ollama 만 부른다(주문 0 · 판정 0).
    사이클당 ``limit`` 건: 영문 장문 1건이 수 분이라 몰아 처리하면 다른 슬롯이 굶는다. 로컬
    LLM 이 응답하지 않으면 그 사이클을 즉시 접고(캐시 오염 0) 다음 주기에 다시 시도한다.
    """
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    allowed_hosts = _public_figure_allowed_hosts()
    if not allowed_hosts:
        return False
    try:
        posts = PublicFigureStore(
            Path(state_dir) / PUBLIC_FIGURE_STORE_FILENAME
        ).latest(limit=50)
    except Exception as exc:
        print(f"public figure digest: 저장소 판독 실패 {exc!r}", file=sys.stderr)
        return False
    cache_dir = digest_cache_dir(state_dir)
    horizon = utc_now() - timedelta(days=_PUBLIC_FIGURE_DIGEST_MAX_AGE_DAYS)
    produced = 0
    for post in posts:
        if produced >= max(0, limit):
            break
        # "…Z" vs "+00:00" 문자열 비교 금지 — 파싱 후 비교(표기 드리프트 오판 차단).
        try:
            published = datetime.fromisoformat(
                str(post.get("published_at_utc") or "").replace("Z", "+00:00")
            )
        except ValueError:
            continue
        if published.tzinfo is None:
            published = published.replace(tzinfo=UTC)
        if published < horizon:
            continue
        interpretation = interpret_public_figure_post(post)
        if str(interpretation.get("relevance") or "").upper() == "LOW":
            continue
        try:
            doc = fetch_post_document(
                post, cache_dir=cache_dir, allowed_hosts=allowed_hosts,
            )
        except ValueError:  # 비정형 post_id 등 오염 행 — 그 행만 건너뛴다(사이클 보존)
            continue
        if doc is None:  # transient — 다음 주기 재시도
            continue
        text = doc.get("text")
        if doc.get("status") != "FETCHED" or not isinstance(text, str) or not text.strip():
            continue  # 결정적 REJECTED — 캐시가 사유를 보존한다
        fingerprint = figure_document_fingerprint(text)
        post_id = str(post.get("post_id") or "")
        if public_figure_digest_status(
            cache_dir, post_id, source_doc_fingerprint=fingerprint,
        ) is not None:
            continue
        record = _run_local_llm(
            "public_figure_digest",
            produce_public_figure_digest,
            post_id=post_id,
            title=str(post.get("raw_title") or "공식 원문"),
            document_text=text,
            cache_dir=cache_dir,
        )
        produced += 1
        reason = str(record.get("reject_reason") or "")
        if reason.startswith(FIGURE_TRANSPORT_REJECT_PREFIX):
            print(
                f"public figure digest 보류(로컬 LLM 미응답) {post_id[:12]}: {reason}",
                file=sys.stderr,
            )
            return False
        if record.get("status") == "PRODUCED":
            print(f"public figure digest produced {post.get('person_id')} {post_id[:12]}")
        else:
            print(
                f"public figure digest rejected {post_id[:12]}: {reason}", file=sys.stderr,
            )
    return produced > 0


def _public_figure_digest_loop() -> None:
    """원문 실독은 느린 로컬 LLM 작업이라 시세·분석 드레인과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _refresh_public_figure_digest_once()
        except Exception as exc:
            print(f"public figure digest refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_PUBLIC_FIGURE_DIGEST_CHECK_SEC)


def _start_public_figure_digest() -> threading.Thread:
    global _public_figure_digest_thread
    if _public_figure_digest_thread is not None and _public_figure_digest_thread.is_alive():
        return _public_figure_digest_thread
    thread = threading.Thread(
        target=_public_figure_digest_loop,
        name="desk-public-figure-digest",
        daemon=True,
    )
    thread.start()
    _public_figure_digest_thread = thread
    return thread


def _external_judgment_watchlist() -> tuple[str, ...]:
    """관심종목(활성) — 판단 우선순위용. 판독 실패는 우선순위만 잃고 슬롯은 계속 돈다."""
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    try:
        store = WatchlistCurationStore(watchlist_path(state_dir))
        return tuple(store.active_symbols(store.load()))
    except Exception as exc:
        print(f"external context judgment: 관심종목 판독 실패 {exc!r}", file=sys.stderr)
        return ()


def _refresh_external_judgment_once(limit: int = _EXTERNAL_JUDGMENT_PER_CYCLE) -> bool:
    """DK-8: durable 결정 피처 번들 → 증거 결속 LLM 판단(로컬 Ollama). 반영 건수>0 이면 True.

    **외부 API 콜 0 · 주문 0** — 입력은 표면 export 가 이미 남긴
    ``data/state/external_context_bundles.json`` 뿐이고, 유일한 네트워크는 localhost Ollama 다.
    산출은 그 문서의 심볼별 ``judgment`` 로만 들어가며 진입 경로는 이 값을 읽지 않는다
    (정책 authority = SHADOW_DECISION).

    사이클당 ``limit`` 건: 로컬 14b 1건이 수십 초라 몰아 처리하면 다른 데스크 슬롯이 굶는다
    (filing_digest 와 같은 예산 관례). 로컬 LLM 이 응답하지 않으면 **그 사이클을 즉시 접고**
    지금까지 만든 판단만 남긴다 — 전송 실패를 기권으로 위장해 영속하지 않는다.
    """
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    doc = load_external_context_bundles(state_dir)
    if doc is None:
        return False
    try:
        policy = load_external_context_policy()
    except (OSError, ValueError) as exc:
        print(f"external context judgment: 정책 판독 실패 {exc!r}", file=sys.stderr)
        return False
    if str(doc.get("policy_version") or "") != str(policy.get("version") or ""):
        # 번들이 다른 정책 버전으로 만들어졌다 = 델타 한계·그룹 가중이 다르다. 그 위에 판단을
        # 얹으면 화면의 점수와 근거가 어긋나므로, 다음 export 가 현재 정책으로 다시 만들 때까지 쉰다.
        print(
            "external context judgment skipped — 번들 정책 "
            f"{doc.get('policy_version')!r} ≠ 현재 정책 {policy.get('version')!r}",
            file=sys.stderr,
        )
        return False
    targets = select_judgment_targets(
        doc, watchlist=_external_judgment_watchlist(), limit=limit,
    )
    if not targets:
        return False
    now = utc_now()
    records: dict[str, dict[str, object]] = {}
    for symbol in targets:
        outcome = _run_local_llm(
            "external_context_judgment",
            produce_symbol_judgment,
            doc["symbols"][symbol], symbol=symbol, policy=policy, now=now,
        )
        if outcome.status == "TRANSPORT_FAILED":
            print(
                f"external context judgment 보류(로컬 LLM 미응답) {symbol}: {outcome.detail}",
                file=sys.stderr,
            )
            break
        if outcome.record is None:
            print(
                f"external context judgment skipped {symbol}: {outcome.detail}", file=sys.stderr,
            )
            continue
        records[symbol] = outcome.record
        if outcome.status == "JUDGED":
            print(
                f"external context judgment produced {symbol} "
                f"delta={outcome.record['applied_score_delta']} "
                f"score={outcome.record['score_with_llm']}"
            )
        else:
            print(
                f"external context judgment abstained {symbol}: {outcome.detail}",
                file=sys.stderr,
            )
    stored = store_symbol_judgments(state_dir, records)
    if records and not stored:
        # 그 사이 export 가 번들을 새로 만들어 증거 지문이 달라졌다 = 옛 증거의 판단이라 붙이지
        # 않는다(버려진 사실을 침묵시키지 않는다 — 다음 주기가 새 번들로 다시 판단한다).
        print(
            f"external context judgment 미반영 {sorted(records)} — 번들이 갱신됐습니다",
            file=sys.stderr,
        )
    return stored > 0


def _external_judgment_loop() -> None:
    """판단은 느린 로컬 LLM 작업이라 시세·분석 드레인과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _refresh_external_judgment_once()
        except Exception as exc:
            print(f"external context judgment failed: {exc!r}", file=sys.stderr)
        time.sleep(_EXTERNAL_JUDGMENT_CHECK_SEC)


def _start_external_judgment() -> threading.Thread:
    global _external_judgment_thread
    if _external_judgment_thread is not None and _external_judgment_thread.is_alive():
        return _external_judgment_thread
    thread = threading.Thread(
        target=_external_judgment_loop,
        name="desk-external-judgment",
        daemon=True,
    )
    thread.start()
    _external_judgment_thread = thread
    return thread


def _drain_scenario_evaluations_once(limit: int = _EVALUATE_SCENARIOS_PER_CYCLE) -> int:
    """DK-1: 데스크가 남긴 ``EVALUATE_SCENARIOS`` PENDING 요청을 판정한다. 처리 건수 반환.

    **무네트워크·무주문** — ``run_scenario_evaluation_job`` 은 저장 분석(CompanyAnalysis)과 영속
    후보 파일만 읽고 같은 matcher 를 돌린다(KIS·DART·Ollama 콜 0). CLI
    ``scripts/evaluate_scenarios.py --next-pending`` 과 **같은 계약**이며, 다른 점은 한 사이클에
    ``limit`` 건까지 이어서 처리하고 표면 재투영을 여기서 하지 않는다는 것뿐이다 — 스냅샷의
    ``scenario_evaluation_jobs`` 섹션은 60초 enrichment 주기(``_refresh_snapshot``)가 job 디렉터리를
    다시 읽어 그대로 실어 준다(중복 export 금지).

    ``state_dir`` 은 데스크가 요청을 **쓰는** 그 루트다(``worker_dirs`` = ``DASHBOARD_STATE_DIR``
    해석 — 한쪽만 오버라이드되면 요청이 영구 PENDING 이 된다). 한 job 의 실패는 그 job 만 건너뛰고
    나머지 큐와 워커는 계속 돈다(fail-soft). 근거 부족은 실패가 아니라 job 계약이 영속하는
    ``REJECTED`` 판정이다 — 좌표를 합성하지 않는다.
    """
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    pending = ScenarioEvaluationJobStore(state_dir).pending()
    processed = 0
    for job in pending[: max(0, limit)]:
        try:
            result = run_scenario_evaluation_job(
                state_dir,
                observe_dir,
                request_id=job.request_id,
                completed_at=utc_now().isoformat(),
            )
        except (OSError, ScenarioEvaluationJobError, TypeError, ValueError) as exc:
            print(
                f"scenario evaluation failed {job.request_id}: {exc!r}", file=sys.stderr,
            )
            continue
        processed += 1
        if result.status is ScenarioEvaluationJobStatus.SUCCEEDED:
            print(f"scenario evaluation SUCCEEDED {result.symbol} {result.request_id}")
        else:
            print(
                f"scenario evaluation {result.status.value} {result.symbol} "
                f"{result.request_id}: {result.detail or ''} "
                f"{'/'.join(result.missing_capabilities)}".strip(),
                file=sys.stderr,
            )
    return processed


def _scenario_evaluation_loop() -> None:
    """데스크 평가 요청 드레인은 시세·분석 드레인과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _drain_scenario_evaluations_once()
        except Exception as exc:
            print(f"scenario evaluation drain failed: {exc!r}", file=sys.stderr)
        time.sleep(_EVALUATE_SCENARIOS_CHECK_SEC)


def _start_scenario_evaluations() -> threading.Thread:
    global _evaluate_scenarios_thread
    if _evaluate_scenarios_thread is not None and _evaluate_scenarios_thread.is_alive():
        return _evaluate_scenarios_thread
    thread = threading.Thread(
        target=_scenario_evaluation_loop,
        name="desk-scenario-evaluations",
        daemon=True,
    )
    thread.start()
    _evaluate_scenarios_thread = thread
    return thread


def _refresh_us_research_bulk_once(now: datetime | None = None) -> bool:
    """Refresh SEC FTD/N-PORT at most once per UTC day without blocking analysis jobs.

    Each ingest script validates the official catalog host/path and reuses an existing archive and
    immutable generation.  A failed child leaves the day unmarked so the daemon retries later.
    """
    refresh_date = (now or utc_now()).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "us_research_bulk_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    commands = (
        [_python(), "scripts/ingest_sec_ftd.py", "--output-dir", str(observe_dir / "sec_ftd")],
        [_python(), "scripts/ingest_sec_nport.py", "--output-dir", str(observe_dir / "sec_nport")],
    )
    for command in commands:
        proc = run_without_console(
            command, cwd=str(_REPO), capture_output=True, text=True, timeout=3600,
        )
        if proc.stdout:
            print(proc.stdout, end="")
        if proc.stderr:
            print(proc.stderr, end="", file=sys.stderr)
        if proc.returncode != 0:
            return False
    write_json(stamp_path, {
        "schema_version": "us_research_bulk_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
    })
    return True


def _us_research_bulk_loop() -> None:
    """Keep slow public bulk refreshes isolated from quote and analysis job latency."""
    while True:
        try:
            _refresh_us_research_bulk_once()
        except Exception as exc:
            print(f"US research bulk refresh failed: {exc!r}", file=sys.stderr)
        time.sleep(_US_BULK_REFRESH_CHECK_SEC)


def _run_retention_once(now: datetime | None = None) -> bool:
    """retention 배치(``scripts/run_retention.py --apply``)를 KST 날짜당 1회 실행한다.

    owner 승인(2026-08-18)으로 ``--apply`` 상시 편입 — 스크립트 자체가 3중 안전을 갖는다:
    ①삭제 판정은 "확정 미참조 ∧ 임계 초과"만(모름=보존) ②.done 마커로 같은 날 재실행 no-op
    ③READ 외 네트워크·KIS·주문 무접촉. 실패한 날은 스탬프를 남기지 않아 다음 주기가 재시도한다
    (SEC bulk 슬롯과 같은 관례). 스탬프 날짜는 KST — retention 의 파티션 판정도 KST 거래일 기준.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "retention_apply_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    proc = run_without_console(
        [_python(), "scripts/run_retention.py", "--apply"],
        cwd=str(_REPO), capture_output=True, text=True, timeout=1800,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0:
        return False
    write_json(stamp_path, {
        "schema_version": "retention_apply_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
    })
    return True


def _retention_loop() -> None:
    """디스크 정리는 저지연 축(시세·분석)과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _run_retention_once()
        except Exception as exc:
            print(f"retention apply failed: {exc!r}", file=sys.stderr)
        time.sleep(_RETENTION_CHECK_SEC)


def _run_signal_scorecard_settle_once(now: datetime | None = None) -> bool:
    """발행된 외부 컨텍스트 신호를 KST 날짜당 1회 exact-session 종가로 **시장별** 정산한다.

    네트워크 0 — 종가는 이미 축적된 per-date 원장(KR ``market_ohlcv_history`` · US
    ``us_market_ohlcv_history``)이고 세션 축은 각 시장 로컬 캘린더(XKRX · NYSE)다. US 루트는
    데스크와 같은 오버라이드 해석(:func:`worker_us_dirs`)으로 넘겨, 워커·US 스캔이 같은 원장을
    보게 한다. 정산이 0 건이어도(지평 미도래·종가 결측) 그날의 시도는 스탬프로 남긴다:
    같은 날 반복 실행이 sqlite 를 계속 두드리는 것을 막고, 미정산 사유는 로그로 드러난다.
    스탬프를 남기지 않는 경우는 **예외로 끝난 실행뿐**이라 다음 주기가 재시도한다.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    us_state_dir, _us_observe_dir, _us_ledger_dir = worker_us_dirs()
    stamp_path = observe_dir / "signal_scorecard_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    report = settle_external_context_signals(
        state_dir=state_dir,
        learning_dir=resolve_learning_dir(_surface_settings()),
        now=now or utc_now(),
        us_state_dir=us_state_dir,
    )
    print(f"signal scorecard settle: {report}")
    us_report = (report.get("markets") or {}).get("US") or {}
    if us_report.get("status") not in {None, "OK"}:
        # 미정산 사유를 숨기지 않는다 — US 원장 부재(첫 스캔 전)와 지평 미도래는 다른 사실이다.
        print(
            f"signal scorecard: US 신호 {us_report.get('signals')}건 미정산 — "
            f"{us_report.get('status')}: {us_report.get('reason')}",
            file=sys.stderr,
        )
    write_json(stamp_path, {
        "schema_version": "signal_scorecard_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "report": report,
    })
    return True


def _run_candidate_grade_forward_once(now: datetime | None = None) -> bool:
    """후보 등급 A/B/C·역행 강도 태그의 forward 정산을 KST 날짜당 1회 수행한다(네트워크 0·주문 0).

    S7(b) 가 후보 파일에 **동결한 판정 계약**(rank-IC · +21거래일 · 익일시가)을 그대로 이행하는
    슬롯이다 — 정산기가 안 돌면 등급은 영원히 ``UNMEASURED_PRIOR`` 이고 가중은 0 에 묶인다.
    소스는 이미 축적된 후보 파일 + per-date 일봉 캐시뿐이라 콜·자격증명이 0 이고, 리포트는
    전량 재생 파생물이라 반복 실행이 멱등이다(같은 입력 → 같은 파일). 정산 결과가 0 건이어도
    (지평 미도래) 그날의 시도는 스탬프로 남긴다 — 예외로 끝난 실행만 다음 주기가 재시도한다.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "candidate_grade_forward_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.learning.measurement.candidate_grade_forward import settle_candidate_grade_forward

    # S11-g: US 후보 파일도 같은 동결 계약으로 정산(시장당 리포트 1개). 루트는 워커 US 규약과 동일.
    us_state_dir, us_observe_dir, us_learning_dir = _worker_us_roots()
    rebuild = settle_candidate_grade_forward(
        generated_at_utc=(now or utc_now()).isoformat(),
        state_dir=state_dir,
        observe_dir=observe_dir,
        learning_dir=resolve_learning_dir(_surface_settings()),
        us_state_dir=us_state_dir,
        us_observe_dir=us_observe_dir,
        us_learning_dir=us_learning_dir,
    )
    verdict = rebuild.report.verdict
    for other in rebuild.other_markets:
        other_verdict = other.report.verdict
        print(
            f"candidate grade forward[{other.report.market}]: 스캔 {len(other.report.evaluations)} · 판정 "
            f"{other.measured_horizons} · 미도래 {other.pending_horizons} · {other_verdict.status} → {other.path}"
        )
    for market, reason in rebuild.skipped_markets:
        print(f"candidate grade forward[{market}]: 건너뜀 — {reason}", file=sys.stderr)
    print(
        f"candidate grade forward: 스캔 {len(rebuild.report.evaluations)} · 판정 "
        f"{rebuild.measured_horizons} · 미도래 {rebuild.pending_horizons} · "
        f"{verdict.status}({len(verdict.observed_months)}/{verdict.required_observations}월) "
        f"→ {rebuild.path}"
    )
    write_json(stamp_path, {
        "schema_version": "candidate_grade_forward_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "measured_horizons": rebuild.measured_horizons,
        "pending_horizons": rebuild.pending_horizons,
        "verdict_status": verdict.status,
        "observed_observations": len(verdict.observed_months),
    })
    return True


def _run_market_direction_forward_once(now: datetime | None = None) -> bool:
    """국면 플랜 방향 판정(regime_plan)의 forward 정산을 KST 날짜당 1회 수행한다(네트워크 0·주문 0).

    입력은 전부 이미 축적된 봇 산출물이다 — 판정 원장(``regime_plan/judgment_log.jsonl``) ·
    지수 일봉 캐시 · 시장 내부지표 일 원장(``market_internals_history.json``). 이 슬롯이 안 돌면
    "봇이 오늘 시장 방향을 맞혔나"가 **영원히 미측정**이고, 그 답 없이는 국면 플랜의 가중을
    올릴 근거가 생기지 않는다. 지평 미도래·표본 미달이면 리포트가 ``INSUFFICIENT_SAMPLE`` 로
    나온다 — 그것도 정직한 산출이라 스탬프를 남기고, 예외로 끝난 실행만 다음 주기가 재시도한다.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "market_direction_forward_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.learning.measurement.market_direction_forward import (
        settle_market_direction_forward,
    )

    report = settle_market_direction_forward(
        generated_at_utc=(now or utc_now()).isoformat(),
        state_dir=state_dir,
        learning_dir=resolve_learning_dir(_surface_settings()),
    )
    statuses = {
        int(h.get("horizon_sessions", 0)): h.get("status") for h in report.horizons
    }
    print(
        f"market direction forward: 판정 {len(report.outcomes)}건 · 내부지표 "
        f"{report.internals_days}일 · 지평별 {statuses}"
        + (f" · {report.blank_reason}" if report.blank_reason else "")
    )
    write_json(stamp_path, {
        "schema_version": "market_direction_forward_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "outcomes": len(report.outcomes),
        "internals_days": report.internals_days,
        "horizon_status": {str(k): v for k, v in statuses.items()},
        "blank_reason": report.blank_reason,
    })
    return True


def _run_stock_direction_grade_once(now: datetime | None = None) -> bool:
    """W6-b 종목 상대방향 등급의 **월말 관측 등록 + 2팔 정산**을 KST 날짜당 1회 수행한다.

    입력은 이미 축적된 봇 산출물뿐이다 — per-date 일봉 캐시 + KIS 밸류 마스터(둘 다 판독만).
    이 슬롯이 안 돌면 월말 관측이 쌓이지 않아 등급 축은 영원히 미측정이고, 캐시 보존 창을 넘긴
    과거 월말은 되살릴 수 없다(등록 원장이 append-only 인 이유). 관측 24개월 미만이면 리포트가
    ``UNDETECTABLE_AT_THIS_N`` 으로 나온다 — 그것도 정직한 산출이라 스탬프를 남기고, 예외로
    끝난 실행만 다음 주기가 재시도한다. 네트워크 0 · 주문 0 · 가중 0.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "stock_direction_grade_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.learning.measurement.stock_direction_grade import settle_stock_direction_grade

    rebuild = settle_stock_direction_grade(
        generated_at_utc=(now or utc_now()).isoformat(),
        state_dir=state_dir,
        learning_dir=resolve_learning_dir(_surface_settings()),
    )
    verdict = rebuild.report.verdict
    arms = {arm.arm: arm.conclusion for arm in rebuild.report.arms}
    print(
        f"stock direction grade: 신규 관측 {len(rebuild.registered)} · 정산 "
        f"{rebuild.measured_observations} · 미도래 {rebuild.pending_observations} · "
        f"{verdict.status}({verdict.observed_observations}/{verdict.required_observations}관측) "
        f"· 팔 {arms} → {rebuild.report_path}"
    )
    for observation_date, reason in sorted(rebuild.skipped.items()):
        # 등록되지 않은 월말은 사유를 남긴다(조용한 결손 금지).
        print(f"stock direction grade: {observation_date} 미등록 — {reason}", file=sys.stderr)
    write_json(stamp_path, {
        "schema_version": "stock_direction_grade_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "registered": list(rebuild.registered),
        "measured_observations": rebuild.measured_observations,
        "pending_observations": rebuild.pending_observations,
        "verdict_status": verdict.status,
        "observed_observations": verdict.observed_observations,
        "arms": arms,
    })
    return True


def _run_us_stock_direction_grade_once(now: datetime | None = None) -> bool:
    """W6-g 미장 종목 상대방향 등급의 **월말 관측 등록 + 2팔 정산**을 ET 날짜당 1회 수행한다.

    KR 형제(:func:`_run_stock_direction_grade_once`)와 같은 계약·같은 커널을 돌고 시장 축만 다르다.
    입력은 이미 축적된 봇 산출물뿐이다 — US 전유니버스 일봉 원장(W6-f) + 유니버스 마스터 + NASDAQ
    screener 시총 스냅샷(전부 판독만, 네트워크 0 · 주문 0 · 가중 0). 첫 실행(소급 117관측)은 실측
    270.8초이고 이후는 수십 초라 3600초 루프 주기 안에서 형제 슬롯을 밀지 않는다(try 분리).

    날짜 게이트가 **ET** 인 이유: 관측 격자가 ET 월말 거래일이고 결정 시각이 16:00 ET 라 KST 날짜로
    게이트하면 월말 하루가 시장 캘린더와 어긋난 날에 등록된다. 유니버스 마스터는 KR state 루트에
    사는 검색용 마스터라 US 루트와 따로 넘긴다.
    """
    refresh_date = (
        (now or utc_now()).astimezone(ZoneInfo("America/New_York")).date().isoformat()
    )
    kr_state_dir, _observe_dir, _ledger_dir = worker_dirs()
    us_state_dir, us_observe_dir, us_learning_dir = _worker_us_roots()
    stamp_path = us_observe_dir / "us_stock_direction_grade_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.learning.us_stock_direction_grade import (
        settle_us_stock_direction_grade,
    )

    rebuild = settle_us_stock_direction_grade(
        generated_at_utc=(now or utc_now()).isoformat(),
        state_dir=us_state_dir,
        learning_dir=us_learning_dir,
        observe_dir=us_observe_dir,
        kr_state_dir=kr_state_dir,
    )
    verdict = rebuild.report.verdict
    arms = {arm.arm: arm.conclusion for arm in rebuild.report.arms}
    print(
        f"us stock direction grade: 신규 관측 {len(rebuild.registered)} · 정산 "
        f"{rebuild.measured_observations} · 미도래 {rebuild.pending_observations} · "
        f"{verdict.status}({verdict.observed_observations}/{verdict.required_observations}관측) "
        f"· 소급 {verdict.backfilled_observations} · 팔 {arms} → {rebuild.report_path}"
    )
    for observation_date, reason in sorted(rebuild.skipped.items()):
        # 등록되지 않은 월말은 사유를 남긴다(조용한 결손 금지).
        print(f"us stock direction grade: {observation_date} 미등록 — {reason}", file=sys.stderr)
    write_json(stamp_path, {
        "schema_version": "us_stock_direction_grade_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "registered": list(rebuild.registered),
        "measured_observations": rebuild.measured_observations,
        "pending_observations": rebuild.pending_observations,
        "verdict_status": verdict.status,
        "observed_observations": verdict.observed_observations,
        # 전건 소급 스냅샷 = 생존편향 — 스탬프가 그 수를 들고 있어야 사후에 표본을 물을 수 있다.
        "backfilled_observations": verdict.backfilled_observations,
        "arms": arms,
    })
    return True


def _run_event_window_cohort_once(now: datetime | None = None) -> bool:
    """이벤트 창 안/밖 진입의 net R 비교를 KST 날짜당 1회 정산한다(네트워크 0 · 주문 0).

    L4 는 진입마다 ``entry_meta["event_window"]``(would_block 목록)를 남기면서 "나중에 창 안/밖
    net R 을 비교할 수 있게 한다"고 계약했지만 그 비교기가 없었다 — 기록만 쌓이고 창 게이트를
    켤지 말지는 판정 불가였다. 이 슬롯이 그 소비자다. 입력은 이미 쌓인 ``trade_events`` 파티션
    하나뿐이라 재수집이 없고 반복 실행이 멱등이다. 표본이 하한 미만이면 리포트가
    ``UNDETECTABLE_AT_THIS_N`` 으로 나온다 — 그것도 정직한 산출이라 스탬프를 남기고, 예외로 끝난
    실행만 다음 주기가 재시도한다.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "event_window_cohort_settle.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.learning.measurement.event_window_cohort import settle_event_window_cohort

    report = settle_event_window_cohort(
        generated_at_utc=(now or utc_now()).isoformat(),
        log_dir=_eod_ledger_partition(),
        observe_dir=observe_dir,
    )
    arms = {arm.arm: arm.n_trades for arm in report.arms}
    print(
        f"event window cohort: 청산 {report.population['eligible_trades']} · 스탬프 "
        f"{report.population['stamped_trades']}(미스탬프 {report.population['unstamped_trades']}) "
        f"· 팔 {arms} · {report.verdict}"
    )
    write_json(stamp_path, {
        "schema_version": "event_window_cohort_settle.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "verdict": report.verdict,
        "arms": arms,
        "unstamped_trades": report.population["unstamped_trades"],
    })
    return True


def _signal_scorecard_settle_loop() -> None:
    """정산은 저지연 축(시세·분석)과 분리된 단일 데몬에서만 돈다(sqlite 쓰기 1일 1회).

    같은 데몬에 후보 등급 forward·시장 방향 forward·종목 등급·이벤트 창 코호트 정산도 얹되
    **슬롯마다 try 를 분리**한다 — 한쪽이 실패해도 다른 쪽의 그날 정산이 통째로 건너뛰어지면 안 된다.
    """
    while True:
        try:
            _run_signal_scorecard_settle_once()
        except Exception as exc:
            print(f"signal scorecard settle failed: {exc!r}", file=sys.stderr)
        try:
            _run_candidate_grade_forward_once()
        except Exception as exc:
            print(f"candidate grade forward settle failed: {exc!r}", file=sys.stderr)
        try:
            _run_market_direction_forward_once()
        except Exception as exc:
            print(f"market direction forward settle failed: {exc!r}", file=sys.stderr)
        try:
            _run_stock_direction_grade_once()
        except Exception as exc:
            print(f"stock direction grade settle failed: {exc!r}", file=sys.stderr)
        try:
            _run_us_stock_direction_grade_once()
        except Exception as exc:
            print(f"us stock direction grade settle failed: {exc!r}", file=sys.stderr)
        try:
            _run_event_window_cohort_once()
        except Exception as exc:
            print(f"event window cohort settle failed: {exc!r}", file=sys.stderr)
        time.sleep(_RETENTION_CHECK_SEC)


_signal_scorecard_thread: threading.Thread | None = None


def _start_signal_scorecard_settle() -> threading.Thread:
    global _signal_scorecard_thread
    if _signal_scorecard_thread is not None and _signal_scorecard_thread.is_alive():
        return _signal_scorecard_thread
    thread = threading.Thread(
        target=_signal_scorecard_settle_loop,
        name="desk-signal-scorecard-settle",
        daemon=True,
    )
    thread.start()
    _signal_scorecard_thread = thread
    return thread


# ── W3-T3: 봉 무결성 원장 + SUSPECT_CA 사후 대조 ────────────────────────────────────────────
#: 대조에 쓸 SUSPECT_CA 플래그를 몇 일치 파티션까지 거슬러 읽나(D+5 도래분 + 여유).
_BAR_INTEGRITY_LOOKBACK_DAYS = 30


def _chart_series_integrity(series):
    """저장된 ChartSeries 1개 → 커널 판정.

    데스크 배지(``dashboard.stock_chart_reader._series_integrity``)와 **같은 커널·같은 규칙**의
    원장측 쌍둥이다. 그쪽은 판독 시점의 원본 dict 를, 이쪽은 이미 계약 파싱된 typed 시리즈를
    받는다(워커는 dashboard 계층을 import 하지 않는다 — 표면 의존 금지). 두 dispatch 를 하나로
    합치려면 커널에 ``series_integrity(market, interval, labels, ...)`` 를 올려야 하고 그 파일은
    이 작업의 쓰기 경계 밖이라, 지금은 두 호출부가 같은 커널 함수를 부르는 형태로 둔다.
    """
    from stockbot.market_data.bar_integrity import (
        daily_series_integrity,
        expected_sessions_between,
        intraday_series_integrity,
    )
    from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
    from stockbot.shared.contracts.bar_integrity import (
        UNKNOWN_INTEGRITY,
        BarIntegrityError,
        price_basis_of,
    )

    labels = [bar.date for bar in series.bars]
    if not labels:
        return UNKNOWN_INTEGRITY
    market = str(series.market).upper()
    basis = price_basis_of(series.adjusted)
    try:
        if series.interval == "1d":
            expected = None
            if market == "KR":
                expected = expected_sessions_between(labels[0], labels[-1], kr_is_open_day)
            elif market == "US":
                expected = expected_sessions_between(
                    labels[0], labels[-1], UsTradingCalendar().is_open_day
                )
            return daily_series_integrity(labels, expected_sessions=expected, price_basis=basis)
        if market not in {"KR", "US"}:
            return UNKNOWN_INTEGRITY
        early = []
        if market == "US":
            calendar = UsTradingCalendar()
            early = [
                day for day in {label[:10] for label in labels}
                if calendar.is_early_close_day(datetime.strptime(day, "%Y-%m-%d").date())
            ]
        return intraday_series_integrity(
            labels,
            market=market,
            minutes=int(series.interval[:-1]),
            timezone=ZoneInfo(series.timezone),
            early_close_sessions=early,
            price_basis=basis,
        )
    except (BarIntegrityError, ValueError, KeyError):
        return UNKNOWN_INTEGRITY


def _cross_tf_rows(by_symbol: dict, at_utc: str) -> list[dict]:
    """같은 심볼의 분봉↔일봉 종가 대조 행 — **SUSPECT_CA 는 여기서만 나온다**.

    시계열 *하나* 안의 결번/stale 은 조정기준 변경을 볼 수 없다. 분할·무상증자는 두 시계열의
    기준선이 갈라질 때만 상수 편차로 드러나므로, 이 축이 없으면 뒤의 precision 대조는 표본 0 인
    채로 영원히 판정 불가다(= 생산자 없는 정산기).
    """
    from stockbot.market_data.bar_integrity import (
        cross_tf_basis_deviation,
        session_last_close,
    )

    rows: list[dict] = []
    for (market, symbol), intervals in sorted(by_symbol.items()):
        daily = intervals.get("1d")
        minute = next((intervals[i] for i in ("1m", "5m", "15m") if i in intervals), None)
        if daily is None or minute is None:
            continue
        calendar = UsTradingCalendar() if market == "US" else None
        early = (
            [
                day for day in {bar.date[:10] for bar in minute.bars}
                if calendar.is_early_close_day(datetime.strptime(day, "%Y-%m-%d").date())
            ]
            if calendar is not None else []
        )
        lower = session_last_close(
            ((bar.date, bar.close) for bar in minute.bars),
            market=market,
            early_close_sessions=early,
        )
        upper = {
            bar.date.replace("-", ""): bar.close
            for bar in daily.bars
            if len(bar.date) == len("YYYY-MM-DD")
        }
        basis = cross_tf_basis_deviation(lower, upper)
        rows.append({
            "at_utc": at_utc,
            "axis": "cross_tf",
            "market": market,
            "symbol": symbol,
            "interval": f"{minute.interval}/1d",
            "bar_set_id": minute.bar_set_id,
            "upper_bar_set_id": daily.bar_set_id,
            "verdict": basis.verdict.value,
            "codes": [basis.code] if basis.code else [],
            "overlap_sessions": basis.overlap_sessions,
            "dev_pct_median": basis.dev_pct_median,
            "dev_pct_spread_pp": basis.dev_pct_spread_pp,
        })
    return rows


def _run_bar_integrity_census_once(now: datetime | None = None) -> bool:
    """저장된 ChartSeries 전건을 커널로 재판정해 일자 파티션 원장에 append 한다(네트워크 0·주문 0).

    이 슬롯이 없으면 ``bar_integrity_verdicts.jsonl`` 의 **생산자가 0** 이라 D+5 precision 대조도,
    "우리 봉이 실제로 온전한가"라는 질문도 영원히 표본 0 이다(판정 함수·경로·계약만 있고 쓰는
    곳이 없던 상태). 산출은 관측 전용 — 진입·랭킹·주문 경로는 이 원장을 읽지 않는다.
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "bar_integrity_census.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from stockbot.shared.paths import bar_integrity_verdict_log_path
    from stockbot.shared.utils.log_partition import append_dated_jsonl

    at_utc = (now or utc_now()).isoformat()
    catalog = ChartSeriesStore(observe_dir).load_all()
    log_path = bar_integrity_verdict_log_path(observe_dir)
    verdicts: dict[str, int] = {}
    by_symbol: dict[tuple[str, str], dict] = {}
    written = 0
    for series in catalog.series:
        integrity = _chart_series_integrity(series)
        by_symbol.setdefault(
            (str(series.market).upper(), series.symbol), {}
        )[series.interval] = series
        row = {
            "at_utc": at_utc,
            "axis": "series",
            "market": series.market,
            "symbol": series.symbol,
            "interval": series.interval,
            "bar_set_id": series.bar_set_id,
            "source": series.source,
            "series_as_of": series.as_of,
            **integrity.to_dict(),
        }
        append_dated_jsonl(log_path, row)
        verdicts[integrity.verdict.value] = verdicts.get(integrity.verdict.value, 0) + 1
        written += 1
    for row in _cross_tf_rows(by_symbol, at_utc):
        key = "cross_tf:" + str(row["verdict"])
        append_dated_jsonl(log_path, row)
        verdicts[key] = verdicts.get(key, 0) + 1
        written += 1
    print(
        f"bar integrity census: 시리즈 {len(catalog.series)} · 행 {written} · {verdicts}"
        + (f" · 판독 실패 {len(catalog.errors)}" if catalog.errors else "")
    )
    write_json(stamp_path, {
        "schema_version": "bar_integrity_census.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "series": len(catalog.series),
        "rows": written,
        "verdicts": verdicts,
        "unreadable": len(catalog.errors),
    })
    return True


def _ca_disclosure_events(observe_dir: Path) -> tuple[list[tuple[str, str]], set[str]]:
    """durable 공시 피드 → (조정기준을 옮기는 사건, 그 피드가 **커버한 심볼 집합**). 네트워크 0.

    커버 집합을 함께 내는 이유: 피드에 아예 없는 심볼의 플래그를 '오탐'으로 세면 precision 이
    **못 잰 것 때문에** 떨어진다(원칙 D — unknown 을 negative 로 강등 금지). 호출부가 그 심볼을
    분모에서 빼고 ``uncovered_flags`` 로 따로 센다.
    """
    from stockbot.markets.kr.signals.dart_disclosure import classify_disclosure
    from stockbot.shared.contracts.bar_integrity import (
        CA_DISCLOSURE_CATEGORIES,
        CA_TITLE_TERMS_OUTSIDE_SEVERITY_TABLE,
    )

    feed = read_json_or_none(watchlist_disclosures_path(observe_dir))
    rows = feed.get("rows") if isinstance(feed, dict) else []
    events: list[tuple[str, str]] = []
    covered: set[str] = set()
    for row in rows if isinstance(rows, list) else []:
        if not isinstance(row, dict) or row.get("market") != "KR":
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        filed = str(row.get("filed_date") or "").strip()
        if not symbol or not filed:
            continue
        covered.add(symbol)
        title = str(row.get("title") or "")
        is_ca = classify_disclosure(title).category in CA_DISCLOSURE_CATEGORIES or any(
            term in title for term in CA_TITLE_TERMS_OUTSIDE_SEVERITY_TABLE
        )
        if is_ca:
            events.append((symbol, filed))
    return events, covered


def _run_suspect_ca_reconcile_once(now: datetime | None = None) -> bool:
    """D+5 도래한 SUSPECT_CA 플래그를 실제 CA 공시와 대조해 precision 을 낸다(네트워크 0·주문 0).

    사전 고정 기준(``SUSPECT_CA_PRECISION_FLOOR`` = 0.80)은 결과를 보기 전에 계약 모듈에 각인돼
    있다 — 미달이면 탐지기를 **관측축으로 강등**하고 진입 게이트 승격을 하지 않는다. 표본 0 이면
    precision 은 ``None`` 이고 판정은 ``INSUFFICIENT_SAMPLE`` 이다(0.0 이 아니다).
    """
    stamp_now = now or utc_now()
    refresh_date = (stamp_now.astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "suspect_ca_reconcile.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.market_data.bar_integrity import reconcile_suspect_ca
    from stockbot.shared.contracts.bar_integrity import SUSPECT_CA_RECONCILE_HORIZON_SESSIONS
    from stockbot.shared.paths import bar_integrity_verdict_log_path
    from stockbot.shared.utils.log_partition import dated_log_partition_paths

    log_path = bar_integrity_verdict_log_path(observe_dir)
    cutoff = (stamp_now - timedelta(days=_BAR_INTEGRITY_LOOKBACK_DAYS)).date()
    flags: list[tuple[str, str]] = []
    pending = 0
    for path in dated_log_partition_paths(log_path.parent, log_path.stem):
        for raw_line in path.read_text(encoding="utf-8").splitlines():
            line = raw_line.strip()
            if not line:
                continue
            try:
                row = json.loads(line)
            except json.JSONDecodeError:
                continue   # 손상 행 하나가 전체 대조를 죽이지 않는다
            if not isinstance(row, dict) or row.get("verdict") != "SUSPECT_CA":
                continue
            if str(row.get("market") or "").upper() != "KR":
                continue   # 대조 상대(DART 표제축)가 국장뿐 — 미장은 정직하게 미대조
            observed = str(row.get("at_utc") or "")[:10]
            try:
                observed_date = datetime.strptime(observed, "%Y-%m-%d").date()
            except ValueError:
                continue
            if observed_date < cutoff:
                continue
            # D+5 미도래분은 대조하지 않는다 — 권리락 공시는 며칠 뒤에 온다.
            if (stamp_now.date() - observed_date).days < SUSPECT_CA_RECONCILE_HORIZON_SESSIONS:
                pending += 1
                continue
            symbol = str(row.get("symbol") or "").strip().upper()
            if symbol:
                flags.append((symbol, observed))

    events, covered = _ca_disclosure_events(observe_dir)
    measurable = [flag for flag in flags if flag[0] in covered]
    uncovered = len(flags) - len(measurable)
    precision = reconcile_suspect_ca(measurable, events)
    status = (
        "INSUFFICIENT_SAMPLE" if precision.precision is None
        else ("MEETS_FLOOR" if precision.meets_floor else "OBSERVATION_ONLY_DOWNGRADE")
    )
    report = {
        "schema_version": "suspect_ca_reconcile.v1",
        "generated_at_utc": stamp_now.isoformat(),
        "market": "KR",
        **precision.to_dict(),
        "pending_horizon": pending,
        # 공시 피드가 못 덮은 심볼 — 오탐이 아니라 **미측정**이다(분모 밖).
        "uncovered_flags": uncovered,
        "ca_source": "watchlist_disclosures(OpenDART 표제축)",
        "ca_events": len(events),
        "ca_covered_symbols": len(covered),
        "status": status,
    }
    write_json(observe_dir / "suspect_ca_reconcile_report.json", report)
    print(
        f"suspect CA reconcile: 플래그 {precision.flagged}(미도래 {pending} · 미커버 "
        f"{uncovered}) · 확인 {precision.confirmed} · precision {precision.precision} "
        f"→ {status}"
    )
    write_json(stamp_path, {
        "schema_version": "suspect_ca_reconcile_stamp.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "flagged": precision.flagged,
        "status": status,
    })
    return True


def _bar_integrity_census_loop() -> None:
    """관측 전용 원장 데몬 — 정산 데몬과 분리한다(판독량이 크고 실패면이 다르다).

    슬롯마다 try 를 분리한다: 재판정이 실패해도 그날의 대조가 통째로 건너뛰어지면 안 된다.
    """
    while True:
        try:
            _run_bar_integrity_census_once()
        except Exception as exc:
            print(f"bar integrity census failed: {exc!r}", file=sys.stderr)
        try:
            _run_suspect_ca_reconcile_once()
        except Exception as exc:
            print(f"suspect CA reconcile failed: {exc!r}", file=sys.stderr)
        time.sleep(_RETENTION_CHECK_SEC)


_bar_integrity_thread: threading.Thread | None = None


def _start_bar_integrity_census() -> threading.Thread:
    global _bar_integrity_thread
    if _bar_integrity_thread is not None and _bar_integrity_thread.is_alive():
        return _bar_integrity_thread
    thread = threading.Thread(
        target=_bar_integrity_census_loop,
        name="desk-bar-integrity-census",
        daemon=True,
    )
    thread.start()
    _bar_integrity_thread = thread
    return thread


def _run_kr_ohlcv_backfill_once(now: datetime | None = None) -> bool:
    """KR 전시장 OHLCV 벌크 백필(krx_ohlcv_cache CLI)을 KST 날짜당 1회 성공까지 재시도한다.

    구 서술(2026-08 KRX MDC 로그인 장애·KRX_ID/PW)은 폐기됐다 — DK-18 S8 에서 **로그인 경로 자체를
    제거**했다. 현재 CLI 가 쓰는 것은 키 방식 ``KRX_OPENAPI_KEY``(1차)와 로컬 봉 아카이브(2차)뿐이고,
    키가 없어도 아카이브만으로 돈다(로그인 실패로 즉시 exit 1 하던 분기는 존재하지 않는다).
    백필은 결측 날짜만 fetch 하는 멱등이라 반복 실행이 안전하고, 성공(exit 0)한 날만 스탬프를 남긴다 —
    같은 날 재실행 no-op(retention 슬롯과 동일 관례). 워커 소유는 owner 2026-08-18 "세션 감시 없이".
    전부 read-only(시세 조회만).
    """
    refresh_date = ((now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "kr_ohlcv_backfill_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    if not _ANALYZE_ENV.exists():
        return False
    proc = run_without_console(
        [_python(), "-m", "stockbot.markets.kr.sources.krx_ohlcv_cache",
         "--env-file", str(_ANALYZE_ENV), "--log-json"],
        cwd=str(_REPO), capture_output=True, text=True, timeout=1800,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0:
        return False  # KRX 장애 지속 — 스탬프 없이 다음 주기 재시도
    write_json(stamp_path, {
        "schema_version": "kr_ohlcv_backfill_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
    })
    return True


def _kr_ohlcv_backfill_loop() -> None:
    """벌크 백필(수백 콜 가능)은 저지연 축과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _run_kr_ohlcv_backfill_once()
        except Exception as exc:
            print(f"KR ohlcv backfill failed: {exc!r}", file=sys.stderr)
        time.sleep(_RETENTION_CHECK_SEC)


_kr_ohlcv_backfill_thread: threading.Thread | None = None


def _start_kr_ohlcv_backfill() -> threading.Thread:
    global _kr_ohlcv_backfill_thread
    if _kr_ohlcv_backfill_thread is not None and _kr_ohlcv_backfill_thread.is_alive():
        return _kr_ohlcv_backfill_thread
    thread = threading.Thread(
        target=_kr_ohlcv_backfill_loop,
        name="desk-kr-ohlcv-backfill",
        daemon=True,
    )
    thread.start()
    _kr_ohlcv_backfill_thread = thread
    return thread


# ---------------------------------------------------------------------------
# S12-a/S12-a2 — EOD 배치 슬롯(공용 러너 1벌)
#
# 대상 배치는 전부 macOS launchd plist 에만 걸려 있어서 Windows 운영에서 **한 번도 돌지 않았다**.
# 각 배치의 게이트(평일·비휴장·슬롯 시각·선행 산출)·하루 1회 스탬프·실패 격리는 성격이 같으므로
# 여기 한 벌만 두고 배치는 :class:`_EodBatch` 설정으로만 다르다(스크립트별 복제 금지).
# ---------------------------------------------------------------------------
_eod_script_modules: dict[str, Any] = {}


def _eod_script_module(stem: str):
    """``scripts/<stem>.py`` 를 모듈로 적재해 그 ``main()`` 을 그대로 부른다(프로세스당 1회).

    subprocess 재실행이나 인자 재조립(파일명 규칙·룩백 파일 수·산출 경로)을 여기서 다시 쓰면 래퍼와
    워커가 **두 벌의 배치 계약**을 갖는다 — 한쪽만 고쳐지는 순간 측정이 조용히 갈라진다. ``scripts/``
    는 패키지가 아니라 경로 적재가 유일한 import 경로다(``tests/unit/test_eod_verdict_runner.py`` 와
    같은 관례). 적재 실패는 삼키지 않는다 — 호출부의 try 가 stderr 로 드러내고 스탬프를 남기지 않아
    다음 주기가 재시도한다.
    """
    module = _eod_script_modules.get(stem)
    if module is None:
        script = _REPO / "scripts" / f"{stem}.py"
        spec = importlib.util.spec_from_file_location(stem, script)
        if spec is None or spec.loader is None:
            raise ImportError(f"cannot load {script}")
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        _eod_script_modules[stem] = module
    return module


def _eod_verdict_module():
    """``scripts/run_eod_verdict.py`` 래퍼 모듈(테스트 대역 주입 지점)."""
    return _eod_script_module("run_eod_verdict")


def _eod_cohort_module():
    """``scripts/run_eod_cohort.py`` 래퍼 모듈(테스트 대역 주입 지점)."""
    return _eod_script_module("run_eod_cohort")


def _eod_review_module():
    """``scripts/run_eod_review.py`` 래퍼 모듈(테스트 대역 주입 지점)."""
    return _eod_script_module("run_eod_review")


def _daily_digest_module():
    """``scripts/run_daily_digest.py`` 래퍼 모듈(테스트 대역 주입 지점)."""
    return _eod_script_module("run_daily_digest")


def _data_completeness_module():
    """``scripts/run_data_completeness.py`` 래퍼 모듈(테스트 대역 주입 지점)."""
    return _eod_script_module("run_data_completeness")


def _data_completeness_argv(market: str) -> Callable[[str], list[str]]:
    """market 별 argv 빌더. ``--date`` 를 주지 않는 이유 = 이 배치는 특정 하루가 아니라
    **최근 N 거래일 창**을 재는 측정이다(래퍼 기본 창 = 5 거래일)."""
    return lambda _date_str: ["--market", market]


def _data_completeness_summary(market: str) -> Callable[[str], tuple[dict[str, object], str]]:
    def _summary(_date_str: str) -> tuple[dict[str, object], str]:
        root = (
            _REPO / US_DATA_LEARNING_DIR if market == "US"
            else Path(resolve_learning_dir(_settings()))
        )
        try:
            files = sorted((root / DATA_COMPLETENESS_DIRNAME).glob(f"{market}_*.json"))
        except OSError:
            files = []
        doc = read_json_or_none(files[-1]) if files else None
        out: dict[str, object] = {
            "market": market, "total_axes": None, "gaps": None, "actionable": None,
            "sessions_observed": None,
        }
        if isinstance(doc, dict):
            summary = doc.get("summary")
            if isinstance(summary, dict):
                out["total_axes"] = summary.get("total_axes")
                out["gaps"] = summary.get("gaps")
                out["actionable"] = summary.get("actionable")
            window = doc.get("window")
            if isinstance(window, dict):
                out["sessions_observed"] = window.get("sessions_observed")
        line = (
            f"{market} 축 {out['total_axes']} · 결손 {out['gaps']} · "
            f"손댈 수 있는 결손 {out['actionable']}"
        )
        return out, line

    return _summary


class _EodBatch(NamedTuple):
    """EOD 배치 1개의 슬롯 계약. 실행 방식은 ``module_fn``(in-process) xor ``script``(subprocess)."""

    key: str                                   # 스탬프 파일/스키마 이름(``<key>_refresh.json``)
    label: str                                 # 로그 접두(사람이 읽는 이름)
    slot_prior: tuple[int, int]                # (hour, minute) KST — launchd plist 승계
    slot_env: str                              # 슬롯 시각 오버라이드 env 키
    close_floor: bool                          # 마감(15:30 KST) 전 슬롯 값을 거부하는가
    argv_fn: Callable[[str], list[str]]         # date_str → 래퍼 argv
    module_fn: Callable[[], Any] | None = None  # in-process 실행(래퍼 main() 직접 호출)
    script: str | None = None                   # subprocess 실행(``scripts/<script>.py``)
    timeout_sec: float = 0.0                    # subprocess 상한(초) — 워커를 인질로 잡지 않는다
    local_llm: bool = False                     # 로컬 Ollama 단일 슬롯을 통과시킬 것인가
    prerequisite_fn: Callable[[str], str | None] | None = None   # 미충족 사유(None=충족)
    summary_fn: Callable[[str], tuple[dict[str, object], str]] | None = None


def _parse_eod_slot(raw: str, *, close_floor: bool) -> tuple[int, int]:
    """``HH:MM`` → (hour, minute). 형식 위반은 ``ValueError``.

    ``close_floor`` 배치(마감 후 forward 를 재는 것들)에서 floor 가 규율이다: KRX 정규장 마감
    (:data:`KR_SESSION_COMPLETE` 15:30) 전에 슬롯을 두면 그날 forward 가 아직 없어(아카이브 as-of
    미도래) **측정 0 건인 실행이 그날의 스탬프를 먹고**, 진짜 EOD 측정은 그날 영영 돌지 않는다.
    코어는 미완성 세션을 PENDING 으로 정직 제외하므로 오염은 없지만, 하루치 측정이 통째로
    사라지는 것은 같은 손실이다. cohort 는 누적 원장 집계(``--date`` 는 asof 스탬프)라 launchd 가
    일부러 오프타임 03:00 에 두었고, 그 배치만 floor 를 적용하지 않는다.
    """
    text = str(raw).strip()
    hh, sep, mm = text.partition(":")
    if not sep:
        raise ValueError(f"slot must be HH:MM, got {raw!r}")
    hour, minute = int(hh), int(mm)
    if not (0 <= hour < 24 and 0 <= minute < 60):
        raise ValueError(f"slot out of clock range: {raw!r}")
    if close_floor and (hour, minute) < (KR_SESSION_COMPLETE.hour, KR_SESSION_COMPLETE.minute):
        raise ValueError(
            f"slot {raw!r} is before the KRX close "
            f"{KR_SESSION_COMPLETE.hour:02d}:{KR_SESSION_COMPLETE.minute:02d} KST "
            "(that day's forward bar is not final yet)"
        )
    return hour, minute


def _eod_batch_slot(batch: _EodBatch, settings: Settings) -> tuple[int, int]:
    """env 슬롯 시각 해석. 잘못된 값은 **stderr 로 크게 알리고** prior 로 측정을 잇는다.

    (``US_SCAN_INTRADAY_SLOTS`` 와 같은 관례 — 오타 하나로 측정 슬롯이 침묵 정지하면 안 된다.
    경고는 (키,값)당 1회만 내되, 실제로 쓴 시각은 슬롯 요약 로그·스탬프에 그대로 남는다.)
    """
    raw = settings.get(batch.slot_env)
    if not raw:
        return batch.slot_prior
    try:
        return _parse_eod_slot(raw, close_floor=batch.close_floor)
    except ValueError as exc:
        token = f"{batch.slot_env}={raw}"
        if token not in _EOD_SLOT_WARNED:
            _EOD_SLOT_WARNED.add(token)
            print(
                f"{batch.slot_env} invalid ({exc}) — using prior "
                f"{batch.slot_prior[0]:02d}:{batch.slot_prior[1]:02d} KST",
                file=sys.stderr,
            )
        return batch.slot_prior


def _eod_batch_due(
    batch: _EodBatch, now: datetime | None = None, settings: Settings | None = None
) -> str | None:
    """지금 이 배치를 돌려야 하면 대상 거래일(KST ``YYYY-MM-DD``), 아니면 ``None``.

    게이트 = 평일 ∧ 확정 휴장 아님 ∧ 슬롯 시각 경과. 휴장 판정은 :func:`_kr_research_scan_slot` 과
    같은 관례로 ``is False``(확정 휴장)만 닫는다 — ``None``(XKRX 미가용 = 모름)이면 요일 폴백을
    유지하고, 그날 입력 파일이 없으면 래퍼가 no-op exit 0 으로 정직하게 끝낸다.
    """
    moment = now or utc_now()
    kst = moment.astimezone(ZoneInfo("Asia/Seoul"))
    if kst.weekday() >= 5:
        return None
    calendar = _kr_holiday_calendar_or_none()
    if calendar is not None:
        try:
            if calendar.is_open_day(kst.strftime("%Y%m%d")) is False:
                return None
        except Exception as exc:
            print(f"KR holiday calendar lookup failed: {exc!r}", file=sys.stderr)
    hour, minute = _eod_batch_slot(batch, settings if settings is not None else _settings())
    if (kst.hour, kst.minute) < (hour, minute):
        return None
    return kst.date().isoformat()


def _eod_batch_stamp(batch: _EodBatch) -> dict[str, object] | None:
    """이 배치의 마지막 실행 스탬프(부재/손상 → None)."""
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp = read_json_or_none(observe_dir / f"{batch.key}_refresh.json")
    return stamp if isinstance(stamp, dict) else None


def _eod_batch_ran_on(batch: _EodBatch, date_str: str) -> bool:
    """그 KST 날짜에 이 배치가 이미 (성공적으로) 돌았는가 — 선행 의존 판정의 SSOT."""
    stamp = _eod_batch_stamp(batch)
    return bool(stamp and stamp.get("refresh_date") == date_str)


def _log_eod_batch_wait(batch: _EodBatch, date_str: str, reason: str) -> None:
    """선행 조건 미충족은 **사유를 남기고 다음 주기**로 — 같은 (배치,날짜,사유)는 1회만 출력한다."""
    token = f"{batch.key}|{date_str}|{reason}"
    if token in _EOD_BATCH_WAIT_LOGGED:
        return
    _EOD_BATCH_WAIT_LOGGED.add(token)
    print(f"{batch.label} {date_str} 대기: {reason}")


def _tail_lines(text: str | None, limit: int = 20) -> str:
    """자식 로그 꼬리(요약용). JSON 라인 수천 줄을 워커 로그에 그대로 쏟지 않는다."""
    lines = [line for line in (text or "").splitlines() if line.strip()]
    return "\n".join(lines[-limit:])


def _as_text(raw: object) -> str:
    """``TimeoutExpired.stderr`` 은 bytes 일 수 있다(text=True 여도 플랫폼 차이)."""
    if isinstance(raw, bytes):
        return raw.decode("utf-8", "replace")
    return raw if isinstance(raw, str) else ""


def _run_eod_batch_subprocess(batch: _EodBatch, date_str: str) -> int:
    """자식 프로세스로 배치를 돌린다(in-process 가 불가능한 배치 전용).

    ``scripts/run_eod_improvement.py`` 는 실행 상한을 **프로세스 전역 수단**으로 건다 —
    POSIX 가 아니면 ``threading.Timer`` → ``_thread.interrupt_main()`` 이라 상한이 만료되면
    **워커의 메인 스레드**(시세 폴·job 드레인 소유)에 KeyboardInterrupt 가 꽂히고, 실행 동안
    ``socket.setdefaulttimeout`` 과 ``requests.sessions.Session.request`` 를 갈아끼워 다른 슬롯의
    HTTP(KIS·SEC·Ollama)까지 그 상한에 묶는다. 둘 다 스레드로 격리할 수 없으므로 이 배치만
    자식 프로세스로 돌린다(래퍼 CLI 계약은 그대로 — 배치 계약은 여전히 한 벌).
    """
    argv = [_python(), str(_REPO / "scripts" / f"{batch.script}.py"), *batch.argv_fn(date_str)]
    try:
        proc = run_without_console(
            argv, cwd=str(_REPO), capture_output=True, text=True, timeout=batch.timeout_sec,
        )
    except subprocess.TimeoutExpired as exc:
        print(
            f"{batch.label} {date_str} timeout after {batch.timeout_sec:.0f}s "
            f"— 스탬프 없이 다음 주기 재시도\n{_tail_lines(_as_text(exc.stderr))}",
            file=sys.stderr,
        )
        return 124
    if proc.returncode != 0:
        tail = _tail_lines(proc.stderr) or _tail_lines(proc.stdout)
        if tail:
            print(tail, file=sys.stderr)
    return int(proc.returncode)


def _run_eod_batch_once(batch: _EodBatch, now: datetime | None = None) -> bool:
    """한 배치를 그 KST 날짜에 1회 돌린다. 실제로 돌렸으면 True.

    실패(rc≠0·예외)한 날은 **스탬프를 남기지 않아** 다음 주기가 재개한다(retention·스코어카드
    슬롯과 같은 관례). 래퍼가 no-op(입력 파일 부재 → rc 0)이어도 "오늘 시도했다"는 스탬프는
    남기고 다음 날 다시 돈다. 선행 산출이 없어 아직 돌면 안 되는 경우만 사유를 남기고 대기한다.
    """
    date_str = _eod_batch_due(batch, now)
    if date_str is None:
        return False
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / f"{batch.key}_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == date_str:
        return False
    if batch.prerequisite_fn is not None:
        blocked = batch.prerequisite_fn(date_str)
        if blocked:
            _log_eod_batch_wait(batch, date_str, blocked)
            return False
    if batch.module_fn is not None:
        module = batch.module_fn()
        argv = batch.argv_fn(date_str)
        rc = (
            _run_local_llm(batch.key, module.main, argv)
            if batch.local_llm
            else module.main(argv)
        )
    else:
        rc = _run_eod_batch_subprocess(batch, date_str)
    if rc != 0:
        print(f"{batch.label} rc={rc} for {date_str} — 스탬프 없이 다음 주기 재시도", file=sys.stderr)
        return False
    summary: dict[str, object] = {}
    line = ""
    if batch.summary_fn is not None:
        summary, line = batch.summary_fn(date_str)
    print(f"{batch.label} {date_str}: {line}" if line else f"{batch.label} {date_str}: 완료")
    write_json(stamp_path, {
        "schema_version": f"{batch.key}_refresh.v1",
        "refresh_date": date_str,
        "completed_at": utc_now().isoformat(),
        **summary,
    })
    return True


# --- 배치별 인자·선행조건·요약 -------------------------------------------------

def _eod_verdict_argv(date_str: str) -> list[str]:
    """``--kis-env-file`` 은 launchd 잡과 같은 폴백 계약이다 — 아카이브 as-of 이후 구간에서만
    계정없는 quote 클라이언트(주문·잔고 구조적 불가)로 forward 를 잇는다. 트레이더 env 파일이
    없으면 아카이브 단독으로 돈다."""
    argv = ["--date", date_str]
    if _ANALYZE_ENV.exists():
        argv += ["--kis-env-file", str(_ANALYZE_ENV)]
    return argv


def _eod_verdict_summary(date_str: str) -> tuple[dict[str, object], str]:
    """방금 산출한 리포트에서 **측정 태그 수 · 유의 태그 수 · 표본일수**를 읽어 요약한다.

    재계산 0(리포트 필드 passthrough)이고, 파일 부재·손상·섹션 실패는 ``None``/사유로 남긴다 —
    없는 값을 0 으로 강등하면 "태그 0 개 측정"과 "리포트를 못 읽음"이 같은 얼굴이 된다(원칙 D).
    """
    out_dir = _REPO / verdict_reports_dir()
    market = _eod_verdict_module()._MARKET
    tag_report = read_json_or_none(out_dir / f"{market}_tag_verdict_{date_str}.json")
    edge_report = read_json_or_none(out_dir / f"{market}_edge_{date_str}.json")
    summary: dict[str, object] = {
        "sample_days": None,
        "known_candidates": None,
        "measured_tags": None,
        "fdr_family_tags": None,
        "significant_tags": None,
        "edge_error": None,
    }
    if isinstance(tag_report, dict):
        summary["sample_days"] = tag_report.get("candidate_dates")
        summary["known_candidates"] = tag_report.get("known")
    edges = edge_report.get("tag_edges") if isinstance(edge_report, dict) else None
    if isinstance(edges, dict):
        if edges.get("error"):
            summary["edge_error"] = edges["error"]
        else:
            summary["measured_tags"] = edges.get("n_tags")
            summary["fdr_family_tags"] = edges.get("n_tags_in_fdr_family")
            summary["significant_tags"] = edges.get("n_significant")
    tail = f" · edge 섹션 실패: {summary['edge_error']}" if summary["edge_error"] else ""
    line = (
        f"태그 {summary['measured_tags']} 측정 · FDR family {summary['fdr_family_tags']} · "
        f"유의 {summary['significant_tags']} · 표본 {summary['sample_days']}일"
        f"(known {summary['known_candidates']}건){tail}"
    )
    return summary, line


def _eod_ledger_partition() -> Path:
    """cohort/digest/review 가 읽는 원장 파티션 — **데스크가 읽는 것과 같은 해석**(worker_dirs)."""
    _state_dir, _observe_dir, ledger_dir = worker_dirs()
    return Path(ledger_dir) / _LEDGER_MODE


def _eod_cohort_argv(date_str: str) -> list[str]:
    """리포트가 ``/api/cohort`` 리더와 **같은 파티션**에 떨어지도록 데스크 해석 루트를 넘긴다
    (래퍼 기본값은 모듈 상수라 ``DASHBOARD_LOG_DIR`` 오버라이드 환경에서 갈라진다)."""
    state_dir, _observe_dir, ledger_dir = worker_dirs()
    return [
        "--mode", _LEDGER_MODE, "--date", date_str,
        "--state-root", str(state_dir), "--log-root", str(ledger_dir),
    ]


def _eod_cohort_prerequisite(date_str: str) -> str | None:
    """원장 자체가 없으면(러너 미가동) 리포트를 만들지 않고 사유만 남긴다.

    래퍼도 같은 부재를 no-op exit 0 으로 처리하지만, 그 경로로 스탬프를 찍으면 러너가 그날 늦게
    켜져 첫 체결이 쌓여도 다음 날까지 코호트 리포트가 안 생긴다. 판정은 래퍼와 **같은 SSOT**
    (:func:`trade_event_partition_paths`)로 한다 — 파일명 규칙을 여기서 재선언하지 않는다.
    """
    partition = _eod_ledger_partition()
    if trade_event_partition_paths(partition, include_comparison_arms=True):
        return None
    return f"trade_events 원장 부재({partition}) — 러너 미가동"


def _eod_cohort_summary(date_str: str) -> tuple[dict[str, object], str]:
    report = read_json_or_none(_eod_ledger_partition() / f"cohort_report_{date_str}.json")
    raw = report.get("summary") if isinstance(report, dict) else None
    summary: dict[str, object] = {
        "total_trades": None, "closed_trades": None,
        "eligible_trades": None, "cohort_count": None,
    }
    if isinstance(raw, dict):
        for key in tuple(summary):
            summary[key] = raw.get(key)
    line = (
        f"거래 {summary['total_trades']}(청산 {summary['closed_trades']} · "
        f"자격 {summary['eligible_trades']}) · 코호트 {summary['cohort_count']}"
    )
    return summary, line


def _eod_review_argv(date_str: str) -> list[str]:
    _state_dir, _observe_dir, ledger_dir = worker_dirs()
    return ["--date", date_str, "--mode", _LEDGER_MODE, "--log-root", str(ledger_dir)]


def _eod_review_prerequisite(date_str: str) -> str | None:
    """verdict 슬롯이 그날 돌기 전에는 회고를 만들지 않는다.

    회고의 거절 코호트 축은 verdict 산출물(``verdict_reports/KR_eod_<date>.json``)이라
    (``trade/learn/measurement/eod_review_brief.py`` 입력 절), 먼저 돌면 그 축이 빠진 브리핑이
    그날 스탬프를 먹는다. 판정은 **verdict 슬롯 스탬프**로 한다 — 리포트 파일 존재로 걸면 그날
    reject 파일이 없어 verdict 가 정당하게 no-op 한 날 회고가 영영 안 돈다.
    """
    if _eod_batch_ran_on(_EOD_VERDICT_BATCH, date_str):
        return None
    return "선행 EOD verdict 슬롯 미완료(거절 코호트 입력 미확정)"


def _eod_review_summary(date_str: str) -> tuple[dict[str, object], str]:
    doc = read_json_or_none(_REPO / eod_review_dir() / f"KR_eod_review_{date_str}.json")
    summary: dict[str, object] = {
        "trade_count": None, "owner_asks": None, "model": None, "caveats": None,
    }
    if isinstance(doc, dict):
        summary["trade_count"] = doc.get("trade_count")
        asks = doc.get("owner_asks")
        summary["owner_asks"] = len(asks) if isinstance(asks, list) else None
        summary["model"] = doc.get("model")
        caveats = doc.get("caveats")
        summary["caveats"] = str(caveats)[:200] if caveats else None
    line = (
        f"청산 {summary['trade_count']}건 · owner 질의 {summary['owner_asks']}개 · "
        f"모델 {summary['model']}"
    )
    return summary, line


def _daily_digest_env_file() -> str:
    """텔레그램 발송 env 경로.

    launchd 잡이 넘기던 트레이더 env(``env/`` 아래 trade env)를 기본값으로 쓴다 — owner 승인
    2026-09-05("텔레그램 재개 승인"). ``DAILY_DIGEST_ENV_FILE`` 를 **빈 문자열**로 두면 명시 OFF
    (stdout 만), 다른 경로를 주면 그 파일. 요약 본문은 켜짐 여부와 무관하게 워커 로그에 그대로
    나온다(숨김 없음).
    """
    raw = _settings().get("DAILY_DIGEST_ENV_FILE", None)
    if raw is None:
        default = _REPO / "env" / "trade.env"
        return str(default) if default.is_file() else ""
    return str(raw).strip()


def _daily_digest_argv(date_str: str) -> list[str]:
    state_dir, _observe_dir, ledger_dir = worker_dirs()
    argv = [
        "--mode", _LEDGER_MODE, "--date", date_str,
        "--state-root", str(state_dir), "--log-root", str(ledger_dir),
    ]
    env_file = _daily_digest_env_file()
    if env_file:
        argv += ["--env-file", env_file]
    return argv


def _daily_digest_summary(date_str: str) -> tuple[dict[str, object], str]:
    delivery = "telegram" if _daily_digest_env_file() else "stdout"
    return {"delivery": delivery}, f"전달 채널 {delivery}(요약 본문은 위 로그)"


def _eod_improvement_argv(date_str: str) -> list[str]:
    argv = ["--date", date_str]
    if _ANALYZE_ENV.exists():
        argv += ["--kis-env-file", str(_ANALYZE_ENV)]
    return argv


def _eod_improvement_prerequisite(date_str: str) -> str | None:
    """그날 PREMARKET 후보 파일이 없으면(스캔 미가동/휴장) 자식 프로세스를 띄우지 않는다.

    래퍼도 같은 부재를 no-op exit 0 으로 처리하지만, 그 경로로 스탬프를 찍으면 스캔이 늦게 돈 날
    improvement 가 그날 영영 안 돈다. 경로 판정은 래퍼와 같은 식(``candidates_dir()`` SSOT).
    """
    path = _REPO / candidates_dir() / f"KR_PREMARKET_{date_str}.json"
    if path.exists():
        return None
    return f"PREMARKET 후보 파일 부재({path.name}) — 스캔 미가동/휴장"


def _eod_improvement_summary(date_str: str) -> tuple[dict[str, object], str]:
    doc = read_json_or_none(_REPO / improvement_dir() / f"KR_improvement_{date_str}.json")
    summary: dict[str, object] = {
        "n_configs_tested": None, "n_cohorts": None,
        "n_promoted": None, "n_not_promoted": None, "insufficient_evidence": None,
    }
    if isinstance(doc, dict):
        summary["n_configs_tested"] = doc.get("n_configs_tested")
        summary["n_cohorts"] = doc.get("n_cohorts")
        promoted = doc.get("promoted")
        not_promoted = doc.get("not_promoted")
        summary["n_promoted"] = len(promoted) if isinstance(promoted, list) else None
        summary["n_not_promoted"] = len(not_promoted) if isinstance(not_promoted, list) else None
        summary["insufficient_evidence"] = doc.get("insufficient_evidence")
    line = (
        f"config {summary['n_configs_tested']} 측정 · 코호트 {summary['n_cohorts']} · "
        f"promotion {summary['n_promoted']}/거절 {summary['n_not_promoted']} · "
        f"증거부족 {summary['insufficient_evidence']}"
    )
    return summary, line


# --- 배치 목록(슬롯 시각 오름차순 = 선행 의존 순서) -----------------------------

_EOD_COHORT_BATCH = _EodBatch(
    key="eod_cohort",
    label="eod cohort",
    slot_prior=_EOD_COHORT_SLOT_PRIOR,
    slot_env="EOD_COHORT_SLOT_KST",
    close_floor=False,   # 누적 원장 집계 — launchd 가 일부러 오프타임(03:00)에 둔 배치
    argv_fn=lambda date_str: _eod_cohort_argv(date_str),
    module_fn=lambda: _eod_cohort_module(),
    prerequisite_fn=lambda date_str: _eod_cohort_prerequisite(date_str),
    summary_fn=lambda date_str: _eod_cohort_summary(date_str),
)
_EOD_VERDICT_BATCH = _EodBatch(
    key="eod_verdict",
    label="eod verdict",
    slot_prior=_EOD_VERDICT_SLOT_PRIOR,
    slot_env="EOD_VERDICT_SLOT_KST",
    close_floor=True,
    argv_fn=lambda date_str: _eod_verdict_argv(date_str),
    module_fn=lambda: _eod_verdict_module(),
    summary_fn=lambda date_str: _eod_verdict_summary(date_str),
)
_EOD_REVIEW_BATCH = _EodBatch(
    key="eod_review",
    label="eod review",
    slot_prior=_EOD_REVIEW_SLOT_PRIOR,
    slot_env="EOD_REVIEW_SLOT_KST",
    close_floor=True,
    argv_fn=lambda date_str: _eod_review_argv(date_str),
    module_fn=lambda: _eod_review_module(),
    local_llm=True,   # 로컬 14b 회고 — 해석·공시·인물 데몬과 같은 단일 Ollama 슬롯
    prerequisite_fn=lambda date_str: _eod_review_prerequisite(date_str),
    summary_fn=lambda date_str: _eod_review_summary(date_str),
)
_DAILY_DIGEST_BATCH = _EodBatch(
    key="daily_digest",
    label="daily digest",
    slot_prior=_DAILY_DIGEST_SLOT_PRIOR,
    slot_env="DAILY_DIGEST_SLOT_KST",
    close_floor=True,
    argv_fn=lambda date_str: _daily_digest_argv(date_str),
    module_fn=lambda: _daily_digest_module(),
    summary_fn=lambda date_str: _daily_digest_summary(date_str),
)
_EOD_IMPROVEMENT_BATCH = _EodBatch(
    key="eod_improvement",
    label="eod improvement",
    slot_prior=_EOD_IMPROVEMENT_SLOT_PRIOR,
    slot_env="EOD_IMPROVEMENT_SLOT_KST",
    close_floor=True,
    argv_fn=lambda date_str: _eod_improvement_argv(date_str),
    script="run_eod_improvement",       # in-process 금지 — :func:`_run_eod_batch_subprocess` 절
    timeout_sec=2100.0,                 # 래퍼 자체 상한 1800s + 종료 여유(백스톱)
    prerequisite_fn=lambda date_str: _eod_improvement_prerequisite(date_str),
    summary_fn=lambda date_str: _eod_improvement_summary(date_str),
)
_DATA_COMPLETENESS_KR_BATCH = _EodBatch(
    key="data_completeness_kr",
    label="data completeness KR",
    slot_prior=_DATA_COMPLETENESS_KR_SLOT_PRIOR,
    slot_env="DATA_COMPLETENESS_KR_SLOT_KST",
    close_floor=True,
    argv_fn=_data_completeness_argv("KR"),
    module_fn=lambda: _data_completeness_module(),
    summary_fn=_data_completeness_summary("KR"),
)
_DATA_COMPLETENESS_US_BATCH = _EodBatch(
    key="data_completeness_us",
    label="data completeness US",
    slot_prior=_DATA_COMPLETENESS_US_SLOT_PRIOR,
    slot_env="DATA_COMPLETENESS_US_SLOT_KST",
    close_floor=True,
    argv_fn=_data_completeness_argv("US"),
    module_fn=lambda: _data_completeness_module(),
    summary_fn=_data_completeness_summary("US"),
)
_EOD_BATCHES: tuple[_EodBatch, ...] = (
    _EOD_COHORT_BATCH,            # 03:00 — 누적 원장 코호트 스냅샷
    _EOD_VERDICT_BATCH,           # 16:00 — forward verdict + 태그 edge(FDR)
    _EOD_REVIEW_BATCH,            # 16:10 — 로컬 LLM 회고(verdict 뒤)
    _DAILY_DIGEST_BATCH,          # 16:20 — 당일 청산 요약
    _EOD_IMPROVEMENT_BATCH,       # 16:40 — improvement loop(자식 프로세스)
    _DATA_COMPLETENESS_KR_BATCH,  # 16:50 — DAT-0 요구 입력 채움률(KR)
    _DATA_COMPLETENESS_US_BATCH,  # 22:00 — 같은 리포트(US, 21:00 US 스캔 뒤)
)


def _run_eod_verdict_once(now: datetime | None = None) -> bool:
    """S12-a 진입점(이름 유지 — ``dashboard/app.py``·``dashboard/progress_reader.py`` 가 이 이름을
    생산자 근거로 각인한다). 본체는 공용 배치 러너 한 벌이다."""
    return _run_eod_batch_once(_EOD_VERDICT_BATCH, now=now)


#: 국장 세션 감사 슬롯 시각(KST). 15:40 = NXT after-market 개시선 = KRX 종가 확정(15:30) 이후라
#: 그 세션의 원장이 전부 닫혀 있다. 이보다 이르면 체결·전이 원장이 아직 자라는 중이다.
_LIVE_AUDIT_KR_AFTER_KST = dtime(15, 40)
#: 미장 세션 감사 슬롯 시각(ET). 16:10 = 정규장 종료(16:00) + 마지막 폴 여유. KST 로는 다음날
#: 05:10 부근이며, 조기 폐장일(13:00 ET)은 이 선보다 훨씬 전에 닫히므로 함께 커버된다.
_LIVE_AUDIT_US_AFTER_ET = dtime(16, 10)


def _live_audit_kr_target(now: datetime) -> str:
    """감사 대상 국장 세션 날짜(KST). 슬롯 시각 전이면 **전날**이 마지막 닫힌 세션이다."""
    kst = now.astimezone(ZoneInfo("Asia/Seoul"))
    day = kst.date()
    if kst.time() < _LIVE_AUDIT_KR_AFTER_KST:
        day -= timedelta(days=1)
    return day.isoformat()


def _live_audit_us_target(now: datetime) -> str:
    """감사 대상 미장 세션 날짜(ET). 슬롯 시각 전이면 **전날**이 마지막 닫힌 세션이다."""
    et = now.astimezone(ZoneInfo("America/New_York"))
    day = et.date()
    if et.time() < _LIVE_AUDIT_US_AFTER_ET:
        day -= timedelta(days=1)
    return day.isoformat()


def _run_live_session_audit_once(now: datetime | None = None) -> bool:
    """장이 닫힌 뒤 그 세션의 1차 원장을 읽어 **시장별 감사 파일 1개**를 남긴다(KR+US).

    이 슬롯이 없으면 DK-18/19 수리의 실가동 검증은 사람이 원장 파일을 하나씩 열어야만 가능하다
    — "세션 데이터 → 결함 판정"의 지연이 곧 수익 루프의 지연이다. 네트워크 0 · 주문 0 · 읽기만.

    **날짜당 1회 게이트 = 산출 파일 자체**다(별도 스탬프 파일을 두지 않는다). 파일은 세션당
    하나이고 닫힌 세션은 불변이라, 스탬프를 따로 두면 같은 사실의 두 번째 출처가 생긴다.
    예외로 끝난 실행은 파일을 남기지 않으므로 다음 주기가 그대로 재시도한다.

    **한계(정직)**: 대상은 *마지막으로 닫힌* 세션 하나뿐이다. 워커가 하루 넘게 죽어 있었으면 그
    사이 세션의 감사는 만들지 않는다 — 소급 생성은 그 시점의 대기 계획·큐 같은 **현재 상태
    파일**을 지금 값으로 읽어 사실이 아닌 판정을 만든다.
    """
    from stockbot.learning.measurement.live_session_audit import (
        audit_kr_session,
        audit_us_session,
    )
    from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.shared.paths import live_session_audit_path

    stamp_now = now or utc_now()
    generated_at_utc = stamp_now.isoformat()
    state_dir, observe_dir, ledger_dir = worker_dirs()
    us_state_dir, us_observe_dir, _us_learning_dir = _worker_us_roots()
    _us_book_state, _shared_observe, us_ledger_dir = worker_us_dirs()
    # 러너가 쓰는 모드 파티션. 섀도우 러너는 counterfactual 하나만 쓴다(주문 파티션 live 는
    # 실주문 승인 전까지 생성되지 않는다) — 원장 헬퍼들이 요구하는 "이미 해소된 파티션"이다.
    kr_partition = Path(ledger_dir) / _LEDGER_MODE
    us_partition = Path(us_ledger_dir) / _LEDGER_MODE

    wrote = False
    kr_date = _live_audit_kr_target(stamp_now)
    kr_path = live_session_audit_path(observe_dir, "KR", kr_date)
    if not kr_path.exists():
        report = audit_kr_session(
            session_date=kr_date,
            generated_at_utc=generated_at_utc,
            state_dir=Path(state_dir),
            observe_dir=Path(observe_dir),
            ledger_partition_dir=kr_partition,
            is_trading_day=kr_is_open_day(kr_date.replace("-", "")),
        )
        write_json(kr_path, report.to_dict())
        wrote = True
        print(
            f"live session audit[KR] {kr_date}: {report.session_status} "
            f"· {report.summary} → {kr_path}"
        )

    us_date = _live_audit_us_target(stamp_now)
    us_path = live_session_audit_path(observe_dir, "US", us_date)
    if not us_path.exists():
        calendar = UsTradingCalendar()
        us_day = date.fromisoformat(us_date)
        report = audit_us_session(
            session_date=us_date,
            generated_at_utc=generated_at_utc,
            us_state_dir=Path(us_state_dir),
            us_observe_dir=Path(us_observe_dir),
            us_ledger_partition_dir=us_partition,
            kr_ledger_partition_dir=kr_partition,
            kr_observe_dir=Path(observe_dir),
            runner_log_path=_REPO / "logs" / "trade_runner.log",
            is_trading_day=calendar.is_open_day(us_date.replace("-", "")),
            early_close=calendar.is_early_close_day(us_day),
        )
        write_json(us_path, report.to_dict())
        wrote = True
        print(
            f"live session audit[US] {us_date}: {report.session_status} "
            f"· {report.summary} → {us_path}"
        )
    return wrote


def _eod_batches_loop() -> None:
    """EOD 배치는 저지연 축(시세·분석)과 분리된 **단일** 데몬에서 슬롯 시각 순서로만 돈다.

    한 스레드인 이유가 규율이다: ①선행 의존(verdict → review)이 같은 패스 안에서 순서로 지켜지고
    ②아카이브 전수 판독·로컬 LLM·improvement 자식이 동시에 뜨지 않는다. 한 배치의 실패는 그
    자리에서 격리돼 나머지 배치와 데몬을 죽이지 않는다.
    """
    while True:
        for batch in _EOD_BATCHES:
            try:
                _run_eod_batch_once(batch)
            except Exception as exc:
                print(f"{batch.label} failed: {exc!r}", file=sys.stderr)
        # 세션 감사는 배치가 아니라 in-process 판독이라 위 프레임을 쓰지 않는다. try 를 분리해
        # 한 배치의 실패가 그날 감사를 통째로 건너뛰게 두지 않는다(형제 데몬과 같은 규율).
        try:
            _run_live_session_audit_once()
        except Exception as exc:
            print(f"live session audit failed: {exc!r}", file=sys.stderr)
        time.sleep(_EOD_BATCH_CHECK_SEC)


_eod_batches_thread: threading.Thread | None = None


def _start_eod_batches() -> threading.Thread:
    global _eod_batches_thread
    if _eod_batches_thread is not None and _eod_batches_thread.is_alive():
        return _eod_batches_thread
    thread = threading.Thread(
        target=_eod_batches_loop,
        name="desk-eod-batches",
        daemon=True,
    )
    thread.start()
    _eod_batches_thread = thread
    return thread


_retention_thread: threading.Thread | None = None


def _start_retention() -> threading.Thread:
    global _retention_thread
    if _retention_thread is not None and _retention_thread.is_alive():
        return _retention_thread
    thread = threading.Thread(
        target=_retention_loop,
        name="desk-retention-apply",
        daemon=True,
    )
    thread.start()
    _retention_thread = thread
    return thread


def _start_us_research_bulk_refresh() -> threading.Thread:
    global _us_bulk_refresh_thread
    if _us_bulk_refresh_thread is not None and _us_bulk_refresh_thread.is_alive():
        return _us_bulk_refresh_thread
    thread = threading.Thread(
        target=_us_research_bulk_loop,
        name="desk-us-research-bulk",
        daemon=True,
    )
    thread.start()
    _us_bulk_refresh_thread = thread
    return thread


def _kr_holiday_calendar_or_none():
    """KR 확정 휴장 판정용 XKRX 캘린더 — **프로세스당 1회만** 구성하고 재사용한다.

    첫 구성은 XKRX 세션 테이블 계산이라 수 초가 걸리고(실측 ~10s) 이후 조회는 메모리 lookup 이라,
    5분 주기 스캔 슬롯 판정이 매번 재구성하지 않도록 여기서 memoize 한다. 구성 실패(패키지 부재·
    데이터 손상)는 ``None`` = **모름**이며 소비자는 기존 요일 폴백을 유지한다(fail-soft — 원칙 A:
    모름을 휴장으로 날조하지 않는다).
    """
    global _kr_holiday_calendar, _kr_holiday_calendar_built
    if not _kr_holiday_calendar_built:
        _kr_holiday_calendar = xkrx_calendar_or_none()
        _kr_holiday_calendar_built = True
    return _kr_holiday_calendar


def _kr_research_scan_slot(now=None) -> tuple[str, str, str] | None:
    """Return the safe weekday research slot (mode, profile, trading date).

    휴장 게이트(2026-08-17 광복절 대체공휴일 실사고): 요일만 보던 이 슬롯이 **휴장 평일**에도
    INTRADAY 를 반환해 scan_runner 를 스폰했다. scan_runner 쪽 F13-f 강등
    (``trade.infra.scan_profile_resolver._holiday_downgraded_profile``)은 정상 동작해 INTRADAY_HOT →
    CLOSE_REVIEW 로 낮춰 ``KR_CLOSE_<날짜>.json`` 을 냈지만, 이 함수의 호출부
    (:func:`_refresh_kr_research_scan_once`)는 ``KR_INTRADAY_<날짜>.json`` 을 기대하므로
    (:func:`_valid_kr_candidate`) 산출을 영원히 못 찾고 **매 주기 재스폰**했다(실측 10:45·11:40).
    여기서 먼저 슬롯을 닫으면 "슬롯이 기대하는 mode ≠ 강등이 낸 mode" 불일치 자체가 생기지 않아
    그 재스폰 루프가 사라진다. ⚠️ 두 게이트의 **캘린더 소스는 다르다** — F13-f 는 스캔 프로세스의
    quote client 로 KIS ``CTCA0903R``(``KrTradingCalendar``, paper 키면 EGW02006 로 영구 모름)을
    보고, 이쪽은 XKRX 로컬 달력(네트워크 0)을 본다. "XKRX 는 모름인데 KIS 는 휴장 확정"인 조합
    (= XKRX 패키지 부재 환경)에서는 이 게이트가 슬롯을 열어 주지만, 그때의 강등 산출은
    :func:`_existing_kr_candidate` 가 유효로 수용하므로 재스폰 루프는 그 경로에서도 닫혀 있다.

    ``is False``(확정 휴장)만 차단한다 — ``None``(캘린더 미가용/모름)이면 기존 요일 폴백을 그대로
    쓴다. 미장 슬롯(:func:`_us_auto_scan_slot`)의 ``is not True`` 보다 **의도적으로 관대**하다:
    US 는 규칙 계산 캘린더라 항상 답이 있지만 KR 은 XKRX 패키지 가용성에 달려 있어, 엄격하게 잡으면
    패키지가 없는 환경에서 KR 자동 스캔 전체가 조용히 죽는다(F13-f·``is_kr_continuous_session`` 과
    같은 관례). 조회 예외도 모름과 동급으로 흡수한다 — XKRX 세션 범위는 구성 시점 기준 ±1년이라
    장수 프로세스가 그 경계를 넘으면 ``DateOutOfBounds`` 가 나는데, 전파시키면 스캔이 침묵 정지한다.
    """
    moment = now or utc_now()
    kst = moment.astimezone(ZoneInfo("Asia/Seoul"))
    if kst.weekday() >= 5:
        return None
    calendar = _kr_holiday_calendar_or_none()
    if calendar is not None:
        try:
            if calendar.is_open_day(kst.strftime("%Y%m%d")) is False:
                return None
        except Exception as exc:
            print(f"KR holiday calendar lookup failed: {exc!r}", file=sys.stderr)
    hhmm = kst.hour * 100 + kst.minute
    if 630 <= hhmm < 900:
        return ("PREMARKET", "premarket_daily", kst.date().isoformat())
    if 906 <= hhmm < 1520:
        return ("INTRADAY", "intraday_hot", kst.date().isoformat())
    if 1535 <= hhmm < 2000:
        return ("CLOSE", "close_review", kst.date().isoformat())
    return None


def _valid_kr_candidate(path: Path, *, mode: str, trading_date: str) -> bool:
    try:
        parsed = parse_candidate_file(read_json_or_none(path))
    except (OSError, ValueError, TypeError, CandidateSchemaError):
        return False
    return (
        parsed.market == "KR"
        and parsed.scan_mode == mode
        and parsed.trading_date == trading_date
        and not is_expired(parsed.expires_at, utc_now())
    )


# 슬롯이 기대하는 mode → 스캔 쪽 **휴장 강등**이 대신 낼 수 있는 mode.
# 근거(1차 출처 재확인): ``stockbot.app.scan.scan_profile_resolver._holiday_downgraded_profile`` 은
# ``INTRADAY_HOT`` 하나만 ``CLOSE_REVIEW`` 로 낮춘다(그 외 profile 은 그대로 반환). legacy scan_mode
# 접기(``stockbot.markets.kr.scan_profile``)에서 INTRADAY_HOT→"INTRADAY" · CLOSE_REVIEW→"CLOSE" 이므로
# 강등 산출 파일명은 ``KR_CLOSE_<거래일>.json`` 이다. 따라서 이 표는 INTRADAY 한 줄뿐이며
# **PREMARKET 슬롯은 CLOSE 를 수용하지 않는다**(강등 규칙이 없는 자리까지 넓히면 장전 슬롯이 전날
# 리뷰 산출로 만족돼 진짜 장전 스캔이 사라진다).
_KR_HOLIDAY_DOWNGRADED_SCAN_MODE = {"INTRADAY": "CLOSE"}


def _existing_kr_candidate(
    observe_dir, *, mode: str, trading_date: str,
) -> Path | None:
    """슬롯을 만족하는 **유효 산출 파일**(강등 산출 포함). 없으면 None.

    DK-7 잔여 봉합: 워커 슬롯 게이트는 XKRX 를 보고 스캔 쪽 F13-f 강등은 KIS ``CTCA0903R`` 을 봐서
    소스가 다르다. "XKRX 모름 ∧ KIS 휴장 확정"(= XKRX 패키지 부재 환경)에서는 슬롯이 INTRADAY 로
    열리는데 스캔은 정당하게 ``KR_CLOSE_*`` 를 낸다 — 옛 검사는 ``KR_INTRADAY_*`` 만 찾아 산출을
    영원히 못 보고 **매 주기 재스폰**했다. 강등은 오류가 아니라 정당한 산출이므로 그것으로도
    슬롯을 만족시킨다(스캔은 한 번만 돌고 루프가 사라진다).
    """
    for candidate_mode in (mode, _KR_HOLIDAY_DOWNGRADED_SCAN_MODE.get(mode)):
        if candidate_mode is None:
            continue
        path = candidates_dir(observe_dir) / f"KR_{candidate_mode}_{trading_date}.json"
        if _valid_kr_candidate(path, mode=candidate_mode, trading_date=trading_date):
            return path
    return None


def _refresh_kr_research_scan_once() -> bool:
    """Produce one read-only research scan when the order runner is absent."""
    slot = _kr_research_scan_slot()
    if slot is None or not _ANALYZE_ENV.exists():
        return False
    mode, profile, trading_date = slot
    settings = _surface_settings()
    from stockbot.app.scan.scan_runner import _runner_is_live

    if _runner_is_live(settings) is not None:
        return False
    observe_dir = resolve_observe_dir(settings)
    if _existing_kr_candidate(observe_dir, mode=mode, trading_date=trading_date) is not None:
        return False
    proc = run_without_console(
        [
            _python(), "-m", "stockbot.app.scan.scan_runner",
            "--env-file", str(_ANALYZE_ENV),
            "--market", "KR",
            "--scan-mode", mode,
            "--profile", profile,
            "--log-json",
        ],
        cwd=str(_REPO), capture_output=True, text=True,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0 or _existing_kr_candidate(
        observe_dir, mode=mode, trading_date=trading_date,
    ) is None:
        return False
    _refresh_snapshot()
    return True


def _kr_research_scan_loop() -> None:
    while True:
        try:
            _refresh_kr_research_scan_once()
        except Exception as exc:
            print(f"KR research scan failed: {exc!r}", file=sys.stderr)
        time.sleep(_KR_SCAN_CHECK_SEC)


def _start_kr_research_scan() -> threading.Thread:
    global _kr_scan_thread
    if _kr_scan_thread is not None and _kr_scan_thread.is_alive():
        return _kr_scan_thread
    thread = threading.Thread(
        target=_kr_research_scan_loop,
        name="desk-kr-research-scan",
        daemon=True,
    )
    thread.start()
    _kr_scan_thread = thread
    return thread


# U-D DAY 레인 관측 창 — REGULAR 국면 INTRADAY 스캔 슬롯(ET 벽시계 (hour, minute)).
# **UNMEASURED_PRIOR**: 10:00 은 옛 단일 슬롯(첫 30분 완결)을 그대로 승계했고 11:30/14:00 은 장중
# 재발화 관측점을 만들기 위한 사전값이지 측정 결과가 아니다. 재교정 근거는 슬롯마다 영속되는
# ``<US ledger>/observe/us_intraday_evidence-<date>.jsonl``(stockbot/strategies/us_intraday.py) 이며,
# 표본이 쌓이기 전에는 슬롯도 임계도 바꾸지 않는다.
_US_INTRADAY_SLOT_PRIOR: tuple[tuple[int, int], ...] = ((10, 0), (11, 30), (14, 0))
# 슬롯 하한 09:45 = 관측 커널의 최소 완료봉 15개(stockbot/strategies/us_intraday.py:24 · 09:30 시가봉
# 필수)를 만족할 수 있는 가장 이른 시각. 그 전 슬롯은 구조적으로 evidence 0 이라 허용하지 않는다.
_US_INTRADAY_SLOT_FLOOR = (US_REGULAR_OPEN.hour, US_REGULAR_OPEN.minute + 15)


def _parse_us_intraday_slots(raw: str | None) -> tuple[tuple[int, int], ...]:
    """``"10:00,11:30,14:00"`` → 정렬·중복제거된 ET 슬롯 튜플. 빈 값/None → prior.

    형식·범위 위반은 ``ValueError``(fail-loud) — 허용 범위는 [09:45, 16:00) ET 다(하한 = 완료봉
    15개 커널 최소, 상한 = 정규장 종료. 조기폐장일은 그 자리에서 국면이 AFTER 라 자동 배제된다).
    """
    if raw is None or str(raw).strip() == "":
        return _US_INTRADAY_SLOT_PRIOR
    slots: set[tuple[int, int]] = set()
    for token in str(raw).split(","):
        text = token.strip()
        if not text:
            continue
        parts = text.split(":")
        if len(parts) != 2 or not all(part.isdigit() for part in parts):
            raise ValueError(f"slot must be HH:MM, got {text!r}")
        hour, minute = int(parts[0]), int(parts[1])
        if not (0 <= hour <= 23 and 0 <= minute <= 59):
            raise ValueError(f"slot out of clock range: {text!r}")
        if not (
            _US_INTRADAY_SLOT_FLOOR
            <= (hour, minute)
            < (US_REGULAR_CLOSE.hour, US_REGULAR_CLOSE.minute)
        ):
            raise ValueError(
                f"slot {text!r} outside [09:45, 16:00) ET intraday observation window"
            )
        slots.add((hour, minute))
    if not slots:
        raise ValueError("US_SCAN_INTRADAY_SLOTS has no usable slot")
    return tuple(sorted(slots))


_US_INTRADAY_SLOT_WARNED: set[str] = set()


def _us_intraday_slots(settings: Settings) -> tuple[tuple[int, int], ...]:
    """env ``US_SCAN_INTRADAY_SLOTS`` 해석. 잘못된 값은 **stderr 로 크게 알리고** prior 로 관측을 잇는다.

    이 knob 하나의 오타로 PREMARKET/CLOSE 레인까지 함께 멈추는 것이 관측 공백보다 나쁘다 —
    조용한 폴백이 아니라 사유를 사람이 읽을 수 있게 찍고(값이 바뀔 때마다 다시 찍는다 — 5분 주기
    스팸만 억제), 실제로 사용한 슬롯은 evidence 행의 ``slot`` 에 그대로 남는다.
    """
    raw = settings.get("US_SCAN_INTRADAY_SLOTS")
    try:
        return _parse_us_intraday_slots(raw)
    except ValueError as exc:
        if str(raw) not in _US_INTRADAY_SLOT_WARNED:
            _US_INTRADAY_SLOT_WARNED.add(str(raw))
            print(
                f"US_SCAN_INTRADAY_SLOTS invalid ({exc}) — using prior "
                f"{_US_INTRADAY_SLOT_PRIOR}",
                file=sys.stderr,
            )
        return _US_INTRADAY_SLOT_PRIOR


def _latest_passed_us_intraday_slot(
    et_now: datetime, slots: tuple[tuple[int, int], ...],
) -> str | None:
    """이미 지난 슬롯 중 **가장 늦은 것**의 키(``"HHMM"``). 첫 슬롯 전이면 None.

    ``:`` 는 Windows 파일명에 못 들어가므로 마커 파일명에 그대로 쓸 수 있는 ``HHMM`` 으로 낸다.
    """
    passed = [slot for slot in slots if (et_now.hour, et_now.minute) >= slot]
    if not passed:
        return None
    hour, minute = max(passed)
    return f"{hour:02d}{minute:02d}"


def _us_auto_scan_slot(now=None, *, calendar=None, slots=None) -> tuple[str, str, str | None] | None:
    """현재 ET 국면에 필요한 자동 스캔 슬롯(mode, YYYY-MM-DD, slot_key).

    ``slot_key`` 는 INTRADAY 만 값을 갖는다(``"HHMM"`` — 그날 **이미 지난 가장 늦은 슬롯**).
    PREMARKET/CLOSE 는 국면 자체가 하루 1회라 ``None`` 이다.

    U-D: REGULAR 은 옛 "10:00 ET 이후 하루 1회"에서 **하루 N회**(prior 10:00/11:30/14:00 ET ·
    env ``US_SCAN_INTRADAY_SLOTS``)로 넓혔다. 갭 지속(S01)·모멘텀(S04)은 장중에 성립/소멸하는
    셋업인데 관측점이 개장 31분 스냅샷 1장뿐이라 재발화 경로가 구조적으로 0이었다.
    **슬롯 시각은 UNMEASURED_PRIOR** — 표본(``us_intraday_evidence-<date>.jsonl``)이 쌓이기 전에는
    최적 시각을 모른다(임계값과 마찬가지로 측정 전 재교정 금지).

    지난 슬롯을 소급해 몰아 돌리지 않고 **가장 늦은 것 하나만** 고른다: 분봉은 항상 "지금까지"라
    11:30 에 10:00 슬롯을 뒤늦게 돌려도 10:00 의 단면이 아니라 11:30 의 단면이 나온다(같은 관측을
    두 번 적는 것 = 표본 위조). 러너의 paginated minute fetch 가 09:30 opening bar 까지 회수하므로
    늦게 기동해도 시가를 추정하지 않는다.
    """
    moment = now or utc_now()
    cal = calendar or UsTradingCalendar()
    trading_date = market_trading_date("US", moment)
    yyyymmdd = trading_date.replace("-", "")
    phase = us_phase(moment, cal)
    if cal.is_open_day(yyyymmdd) is not True:
        return None
    if phase is UsSessionPhase.PRE:
        return ("PREMARKET", trading_date, None)
    if phase is UsSessionPhase.REGULAR:
        slot_key = _latest_passed_us_intraday_slot(
            moment.astimezone(ET), slots if slots is not None else _US_INTRADAY_SLOT_PRIOR,
        )
        if slot_key is not None:
            return ("INTRADAY", trading_date, slot_key)
    if phase is UsSessionPhase.AFTER:
        return ("CLOSE", trading_date, None)
    if phase is UsSessionPhase.CLOSED:
        latest = latest_completed_us_session(moment, cal)
        if latest is not None and latest.isoformat() == trading_date:
            return ("CLOSE", trading_date, None)  # 20:00 ET 이후 같은 거래일 catch-up
    return None


def _us_premarket_fallback_due(now: datetime | None = None) -> bool:
    """PRE 국면 US 스캔을 **워커가 띄워도 되는 시각**인가(러너-OFF 폴백 창).

    스케줄 권위 = 러너 슬롯(``stockbot/app/runner.py`` ``_SCAN_SLOTS`` 의 ``us_premarket``,
    21:00~21:45 KST). 워커는 그 창이 닫힌 뒤에도 대상 세션의 ``US_PREMARKET_<date>.json`` 이
    없을 때만(= 호출부의 산출 유효성 게이트) 같은 one-shot 을 띄운다.

    KR 의 ``_refresh_kr_research_scan_once`` 러너-OFF 폴백과 같은 취지이되 판정 축이 다르다:
    KR 은 러너 런타임 매니페스트(``_runner_is_live``)를 보고, US 는 **슬롯 창 만료 + 산출 부재**
    를 본다. 러너가 살아 있어도 슬롯이 3회 실패해 포기하면 그날 장전 관측이 통째로 사라지므로,
    US 에서는 프로세스 생사보다 산출 유무가 정직한 축이다.
    """
    kst = (now or utc_now()).astimezone(ZoneInfo("Asia/Seoul"))
    return kst.hour * 100 + kst.minute >= _US_PREMARKET_FALLBACK_KST_HHMM


def _write_us_curation_marker(path: Path, digest: str | None) -> None:
    """관심종목 정리 완료 마커 — 내용 = **그 정리가 소비한 산출의 바이트 다이제스트**.

    빈 내용은 구 마커(다이제스트 이전)이며 :func:`_us_curation_pending` 이 완료로 읽는다.
    """
    path.write_text(digest or "", encoding="utf-8")


def _us_curation_pending(path: Path, digest: str | None) -> bool:
    """이 산출에 대한 관심종목 정리가 아직 안 돌았는가.

    러너가 소유한 PREMARKET 슬롯의 산출도 워커가 소비해야 하는데(수명주기 정리는 워커 소관),
    마커 **존재**만 보면 같은 날 다시 쓰인 산출(러너 재시도·복구)이 정리 없이 지나간다.
    """
    if not path.is_file():
        return True
    if digest is None:
        return False  # 산출을 읽을 수 없으면 판정 불가 — 이미 있는 마커를 뒤집지 않는다
    try:
        recorded = path.read_text(encoding="utf-8").strip()
    except OSError:
        return True
    return bool(recorded) and recorded != digest


def _artifact_digest(path: Path) -> str | None:
    """산출 파일 바이트 다이제스트(부재/판독불가 → None). 슬롯이 새 단면을 얻었는지 판정용."""
    try:
        return hashlib.sha256(path.read_bytes()).hexdigest()
    except OSError:
        return None


def _valid_us_candidate(
    path: Path,
    *,
    mode: str,
    trading_date: str,
    now=None,
) -> bool:
    """이 슬롯(모드 × **관측일**)의 산출이 이미 디스크에 있고 아직 유효한가.

    대조 축은 payload ``trading_date`` 가 아니라 **관측일**이다: CLOSE 파일의 ``trading_date`` 는
    다음 세션(us_candidate_writer.``us_target_session_date``)이라 관측일과 다르고, 그것과 비교하면
    오늘 만든 CLOSE 산출이 매 사이클 "무효"로 읽혀 스캔이 무한 재실행된다.
    """
    try:
        raw = read_json_or_none(path)
        parsed = parse_candidate_file(raw)
    except (OSError, ValueError, TypeError, CandidateSchemaError):
        return False
    return (
        parsed.market == "US"
        and parsed.scan_mode == mode
        and read_observed_trading_date(raw) == trading_date
        and not is_expired(parsed.expires_at, now or utc_now())
    )


def _update_us_watchlist_from_scan(candidate_path: Path, state_root: Path) -> bool:
    """US 스캔 뒤 관심종목 수명주기만 정리한다(후보 전량 등록 금지).

    candidate 파일은 넓은 스캔 결과이지 큐레이션 결정이 아니다. 신규 자동 편입은 US shadow
    시나리오가 실제로 등록됐으나 좋은 진입가가 오지 않아 미체결 종료된 경로가 소유한다.
    여기서는 구 구현이 ``us_scan:*`` 사유로 전량 편입한 레코드를 정책 마이그레이션으로 제거하고,
    이미 선별된 자동 레코드의 stale/prune만 수행한다. 수동 등록은 그대로 보존한다.
    """
    try:
        raw_document = read_json_or_none(candidate_path)
        parsed = parse_candidate_file(raw_document)
        if parsed.market != "US":
            return False
        policy = WatchlistPolicy()
        # 수명주기 축은 **관측일**이다(마지막으로 본 날 대비 경과). CLOSE 파일의 ``trading_date``
        # 는 다음 세션이라 그것으로 재면 stale 일수와 제거 기록 날짜가 미래로 밀린다.
        trading_date = read_observed_trading_date(raw_document) or parsed.trading_date
        base_date = date.fromisoformat(trading_date)
        store = WatchlistCurationStore(watchlist_path(state_root))
        with CURATION_WRITE_LOCK:
            records = store.load()
            for symbol, record in list(records.items()):
                if not record.active or record.registration_source != "auto":
                    continue
                if record.registration_reason.startswith("us_scan:"):
                    if is_persistent_watchlist_record(record):
                        continue
                    records = remove_registration(
                        records,
                        symbol,
                        "policy_migration:scan_shortlist_not_curated",
                        on_date=trading_date,
                    )
                    continue
                stale_days = (base_date - date.fromisoformat(record.last_seen)).days
                reason = evaluate_removal(
                    record,
                    block_risk_fired=False,
                    calendar_stale_days=stale_days,
                    policy=policy,
                )
                if reason is not None:
                    records = remove_registration(
                        records, symbol, reason, on_date=trading_date,
                    )
            records = prune(records, policy.retention_days, on_date=trading_date)
            store.save(records)
        return True
    except Exception as exc:
        print(f"US watchlist curation failed: {exc!r}", file=sys.stderr)
        return False


def _refresh_us_scan_once() -> bool:
    """REGULAR/AFTER 스캔 + PRE 러너-OFF 폴백 + US 관심종목 정책 정리를 슬롯별 1회 수행한다.

    U-D 이후 INTRADAY 는 하루 N슬롯이라 **산출 파일 유효성만으로는 게이트가 될 수 없다**:
    ``US_INTRADAY_<date>.json`` 은 20:00 ET 까지 유효해서(us_candidate_writer.us_expires_at)
    10:00 산출 하나가 그날 남은 슬롯을 전부 막는다. 그래서 INTRADAY 만 **슬롯 마커**를 추가로
    보고, PRE/CLOSE 는 하루 1회 국면이라 옛 게이트(산출 유효성)를 그대로 둔다.

    PRE 는 스케줄 권위가 아니다(owner 2026-09-15 "스캔은 러너로 이관"): trade 러너의 21:00 KST
    슬롯이 주 경로이고 여기서는 그 창이 닫힌 뒤(:func:`_us_premarket_fallback_due`)에도 산출이
    없을 때만 같은 one-shot 을 띄운다. 러너가 만든 산출의 **관심종목 수명주기 정리는 그대로 이
    함수가 승계**한다 — 스캔을 누가 띄웠는지와 무관하게 새 산출이 보이면 정리를 돌린다.
    """
    settings = _surface_settings()
    slot = _us_auto_scan_slot(slots=_us_intraday_slots(settings))
    if slot is None:
        return False
    mode, trading_date, slot_key = slot
    observe_root = Path(
        settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
    )
    # 스캔 marker와 데스크 관심종목이 다른 US state root를 읽으면 자동 등록이 화면에 영원히
    # 나타나지 않는다. dashboard override를 우선하고 producer override를 호환한다.
    state_root = Path(
        settings.get("US_DASHBOARD_STATE_DIR")
        or settings.get("US_DATA_STATE_DIR")
        or worker_us_dirs()[0]
    )
    marker_dir = state_root / "scan_markers"
    marker_dir.mkdir(parents=True, exist_ok=True)
    # 레거시 하루-1회 브레드크럼(``us_scan.<mode>.<date>.done``)은 그대로 남긴다 — 슬롯 마커는
    # 그 옆에 ``us_scan.INTRADAY.<date>.<HHMM>.done`` 으로 **추가**되며, 옛 이름을 읽는 판독자는
    # "오늘 그 모드가 돌았다"를 계속 같은 파일로 본다(이름 변경 0).
    marker = marker_dir / f"us_scan.{mode}.{trading_date}.done"
    slot_marker = (
        marker_dir / f"us_scan.{mode}.{trading_date}.{slot_key}.done"
        if slot_key is not None
        else marker
    )
    curation_marker = marker_dir / f"us_watchlist_policy.v2.{mode}.{trading_date}.done"
    artifact = observe_root / "candidates" / f"US_{mode}_{trading_date}.json"
    artifact_valid = _valid_us_candidate(
        artifact, mode=mode, trading_date=trading_date, now=utc_now(),
    )
    slot_done = slot_key is None or slot_marker.is_file()
    if artifact_valid and slot_done:
        # 산출 소비자 승계: 스캔을 워커가 띄우지 않아도(러너 21:00 슬롯) 여기서 정리한다.
        # 마커 존재가 아니라 **산출 다이제스트**로 판정해 같은 날 다시 쓰인 산출도 소비한다.
        digest = _artifact_digest(artifact)
        if _us_curation_pending(curation_marker, digest) and _update_us_watchlist_from_scan(
            artifact, state_root,
        ):
            _write_us_curation_marker(curation_marker, digest)
        if not marker.is_file():
            marker.touch()
        return False
    if mode == "PREMARKET" and not _us_premarket_fallback_due():
        # 러너 슬롯(21:00~21:45 KST)이 소유한 시간대 — 워커는 겹쳐 돌지 않는다.
        return False
    # 슬롯이 실제로 새 단면을 얻었는지 판정하기 위한 사전 상태. ``.us_scan.lock`` 을 다른 스캔이
    # 잡고 있으면 자식은 아무것도 쓰지 않고 exit 0 을 내는데(``us_scan_runner.main`` 의 lock skip), 그때
    # "유효한 옛 파일 + returncode 0" 을 성공으로 읽으면 슬롯이 조용히 소진된다. mtime 이 아니라
    # 바이트 다이제스트로 보는 이유: 새 스캔은 run_id·created_at_utc 가 반드시 달라 내용이 바뀌고,
    # 반대로 lock skip 은 파일을 건드리지 않는다 — 시계 해상도에 의존하지 않는 판정이다.
    before_digest = _artifact_digest(artifact)
    command = [_python(), "-m", "stockbot.app.us_scan_runner"]
    if slot_key is not None:
        command += ["--slot", slot_key]  # evidence 원장 행에 각인될 슬롯 라벨
    proc = run_without_console(
        command, cwd=str(_REPO), capture_output=True, text=True,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0 or not _valid_us_candidate(
        artifact, mode=mode, trading_date=trading_date, now=utc_now(),
    ):
        return False
    if slot_key is not None:
        after_digest = _artifact_digest(artifact)
        if after_digest is None or after_digest == before_digest:
            print(
                f"us auto scan slot {mode}.{slot_key} produced no new artifact "
                f"(lock contention or unchanged write) — slot marker withheld",
                file=sys.stderr,
            )
            return False
    # 같은 날짜의 만료/손상 산출을 재생성한 경우 구 정책 marker를 버리고 새 파일을 반영한다.
    curation_marker.unlink(missing_ok=True)
    if _update_us_watchlist_from_scan(artifact, state_root):
        _write_us_curation_marker(curation_marker, _artifact_digest(artifact))
    marker.touch()
    if slot_key is not None:
        slot_marker.touch()
    return True


def _us_scan_loop() -> None:
    while True:
        try:
            _refresh_us_scan_once()
        except Exception as exc:
            print(f"us auto scan failed: {exc!r}", file=sys.stderr)
        time.sleep(_US_SCAN_CHECK_SEC)


def _start_us_auto_scan() -> threading.Thread:
    global _us_scan_thread
    if _us_scan_thread is not None and _us_scan_thread.is_alive():
        return _us_scan_thread
    thread = threading.Thread(target=_us_scan_loop, name="desk-us-scan", daemon=True)
    thread.start()
    _us_scan_thread = thread
    return thread


# ══════════════════════════════════════════════════════════════════════════════════════
# US-1 미장 횡단면 펀더멘털 스크린 — 재무 수집(desk-us-facts-bulk) → 스크린(desk-us-core-screen)
# ══════════════════════════════════════════════════════════════════════════════════════
#
# 두 슬롯을 **한 데몬에서 순서대로** 돌린다: 스크린은 그날 재무 수집이 끝난 뒤에만 의미가 있고,
# 두 데몬으로 나누면 "오늘 재무로 어제 스크린"이 나오는 창이 생긴다. 수집이 미완료(예산 중단)면
# 스탬프가 없어 스크린도 건너뛰고 다음 주기가 이어서 수집한다(재개 가능·부분 상태 없음).

_US_SCREEN_STAMP_SCHEMA = "us_sec_facts_refresh.v1"
_US_CORE_SCREEN_STAMP_SCHEMA = "us_core_screen_refresh.v1"
# SEC fair-use 10 req/s × 6,175 심볼 = 최소 ~10분. 응답이 회사당 수백 KB~수 MB 라 실제 벽시계는
# 그보다 길다 — CLI 자체 예산(--max-seconds)이 먼저 끊고 남은 심볼은 다음 주기가 이어간다.
_US_FACTS_TIMEOUT_SEC = 7200
_US_FACTS_MAX_SECONDS = 5400.0


def _worker_us_roots() -> tuple[Path, Path, Path]:
    """(US state, US observe, US learning) — 미장 producer 와 **같은** 계층 루트 해석.

    ``worker_us_dirs()`` 의 가운데 값은 KR observe(분석 산출 공용)라 미장 관측물의 자리가 아니다.
    미장 스캔(:func:`_refresh_us_scan_once`)이 쓰는 것과 같은 env 우선순위를 그대로 따른다 —
    한쪽만 오버라이드를 적용하면 수집한 재무를 스크린이 영영 못 찾는다.
    """
    settings = _surface_settings()
    state = Path(
        settings.get("US_DASHBOARD_STATE_DIR")
        or settings.get("US_DATA_STATE_DIR")
        or worker_us_dirs()[0]
    )
    observe = Path(
        settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
    )
    learning = Path(
        settings.get("US_DATA_LEARNING_DIR", US_DATA_LEARNING_DIR) or US_DATA_LEARNING_DIR
    )
    return state, observe, learning


def _run_us_sec_facts_bulk_once(now: datetime | None = None) -> bool:
    """SEC companyfacts 전량 스윕 → compact 재무 캐시를 KST 날짜당 1회 완주까지 재시도한다.

    CLI(``python -m us_trade.observe.providers.sec_facts_store``)는 심볼 단위로 즉시 영속하고
    같은 ``refresh_date`` 파일을 건너뛰므로 **중단돼도 다음 주기가 미수집 심볼부터 재개**한다.
    예산에 걸려 유니버스를 다 못 보면 CLI 가 exit 1 을 내고, 그때는 스탬프를 남기지 않는다 —
    미완료를 완료로 기록하지 않는 것이 이 슬롯의 유일한 안전 규약이다(retention 슬롯과 같은 관례).
    read-only(SEC 공개 XBRL · 무키 · 주문 0).
    """
    moment = now or utc_now()
    refresh_date = moment.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "us_sec_facts_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    us_state, us_observe, _us_learning = _worker_us_roots()
    proc = run_without_console(
        [
            _python(), "-m", "stockbot.markets.us.sources.sec_facts_store",
            "--observe-dir", str(us_observe),
            "--us-state-dir", str(us_state),
            "--refresh-date", refresh_date,
            "--max-seconds", str(_US_FACTS_MAX_SECONDS),
        ],
        cwd=str(_REPO), capture_output=True, text=True, timeout=_US_FACTS_TIMEOUT_SEC,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0:
        return False  # 예산 중단·유니버스 부재 — 스탬프 없이 다음 주기 재개
    write_json(stamp_path, {
        "schema_version": _US_SCREEN_STAMP_SCHEMA,
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
    })
    return True


def _run_us_core_screen_once(now: datetime | None = None) -> bool:
    """미장 횡단면 스크린 + forward 등록을 KST 날짜당 1회 수행한다(네트워크 0 · 주문 0).

    **선행 조건 = 같은 날 재무 수집 완주**. 스탬프가 없으면 실행하지 않는다 — 절반만 수집된
    재무로 세운 순위는 "누가 좋은가"가 아니라 "누가 먼저 수집됐나"를 재게 된다.
    """
    moment = now or utc_now()
    refresh_date = moment.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    state_dir, observe_dir, _ledger_dir = worker_dirs()
    facts_stamp = read_json_or_none(observe_dir / "us_sec_facts_refresh.json")
    if not (isinstance(facts_stamp, dict) and facts_stamp.get("refresh_date") == refresh_date):
        return False
    stamp_path = observe_dir / "us_core_screen_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    us_state, us_observe, us_learning = _worker_us_roots()
    proc = run_without_console(
        [
            _python(), "scripts/run_us_core_screen.py",
            "--state-dir", str(state_dir),
            "--us-state-dir", str(us_state),
            "--observe-dir", str(us_observe),
            "--learning-dir", str(us_learning),
            "--print-top", "0",
        ],
        cwd=str(_REPO), capture_output=True, text=True, timeout=1800,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    if proc.returncode != 0:
        return False
    write_json(stamp_path, {
        "schema_version": _US_CORE_SCREEN_STAMP_SCHEMA,
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
    })
    return True


# ══════════════════════════════════════════════════════════════════════════════════════
# W11-A 무료 공개 소스 수집 슬롯 — EDGAR FTS 8-K 색인 · SPDR 섹터 ETF 보유 · AAII 심리 설문
# ══════════════════════════════════════════════════════════════════════════════════════
# 셋 다 생산자·판독기는 이미 있는데 **부르는 곳이 0** 이었다(W4-P1). 슬롯 규약은 형제와 같다:
# KST 날짜당 1회 스탬프 · 자기 try · 실패는 사유를 남기고 다음 날 재시도 · 주문 0.
#
# 8-K 콜 예산(하드 상한 8콜/일): efts = 날짜 ≤2 × 페이지 ≤3 = 6(실측 하루 165문서 = 2페이지) +
# submissions 수리시각 정확화 = 상위 후보 ≤2 심볼. 나머지 후보 행은 보수 상한 basis 로 남고
# 화면이 그 사실(basis)을 함께 띄운다 — 신선도를 지어내지 않는다.
_US_8K_LOOKBACK_DAYS = 2
_US_8K_MAX_PAGES_PER_DATE = 3
_US_8K_ACCEPTANCE_SYMBOLS = 2
#: AAII 설문 발행 = 미 동부 목요일(금요일 갱신분 존재) → KST 목·금·토에만 시도한다.
_AAII_PUBLISH_WEEKDAYS = frozenset({3, 4, 5})


def _latest_us_candidate_symbols(us_observe: Path, limit: int) -> list[str]:
    """최신 US 후보 파일의 상위 심볼(rank 순). 부재·손상 = 빈 목록(호출자가 사유를 낸다).

    후보 파일을 읽는 이유: 수리시각 정확화(submissions 콜)를 **오늘 실제로 볼 종목**에만 쓰기
    위해서다. 하루 8-K 발행인 전원을 훑는 것은 SEC 의 "download only what you need" 와 어긋난다.
    """
    try:
        files = sorted(
            (p for p in (us_observe / "candidates").glob("US_*.json") if p.is_file()),
            key=lambda p: p.stat().st_mtime,
            reverse=True,
        )
    except OSError:
        return []
    if not files:
        return []
    doc = read_json_or_none(files[0])
    if not isinstance(doc, dict):
        return []
    rows = doc.get("candidates")
    symbols = [
        str(row.get("symbol") or "").strip().upper()
        for row in (rows if isinstance(rows, list) else [])
        if isinstance(row, dict) and str(row.get("symbol") or "").strip()
    ]
    return symbols[:limit]


def _run_us_8k_event_index_once(now: datetime | None = None) -> bool:
    """미장 8-K 사건유형 색인을 KST 날짜당 1회 갱신한다(공개 EDGAR · 무키 · 주문 0).

    이 슬롯이 없으면 US 후보의 ``provenance.sec_8k_event`` 축은 영원히 비고, 미장 EVENT 코호트는
    "가격·거래량 그림자"만 보고 이벤트라 부르던 상태로 남는다. 색인 자체는 관측 전용(가중 0)이며
    랭킹·진입·사이징에 들어가지 않는다.
    """
    moment = now or utc_now()
    refresh_date = moment.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "us_8k_event_index_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.markets.us.sources.sec_submissions import SecSubmissionsClient
    from stockbot.markets.us.sources.us_edgar_fts import (
        AcceptanceResolver,
        EdgarFtsConfig,
        refresh_us_8k_event_index,
    )

    settings = _surface_settings()
    us_state, us_observe, _us_learning = _worker_us_roots()
    symbols = _latest_us_candidate_symbols(us_observe, _US_8K_ACCEPTANCE_SYMBOLS)
    # CIK 맵은 **캐시 판독만** 한다 — 없으면 티커 부착이 안 되고 그 사실을 스탬프에 남긴다
    # (여기서 맵을 새로 받으면 이 슬롯의 콜 예산 밖 호출이 생긴다).
    cik_map = read_json_or_none(us_cik_map_cache_path(us_state))
    result = refresh_us_8k_event_index(
        us_state,
        now=moment,
        enabled=settings.get_bool("US_8K_EVENT_INDEX_ENABLED", True),
        lookback_days=_US_8K_LOOKBACK_DAYS,
        resolve_symbols=symbols,
        cik_map=cik_map if isinstance(cik_map, dict) else None,
        acceptance_resolver=(
            AcceptanceResolver(submissions_client=SecSubmissionsClient()) if symbols else None
        ),
        config=EdgarFtsConfig(max_pages_per_date=_US_8K_MAX_PAGES_PER_DATE),
    )
    reason = result.get("blank_reason") or ""
    print(
        f"us 8-K event index: {result.get('status')} · 제출 {result.get('filing_count')}건 · "
        f"신규일자 {result.get('fetched_dates') or []} · 수리시각 정확화 "
        f"{result.get('acceptance_resolved') or 0}건"
        + (f" · {reason}" if reason else "")
    )
    write_json(stamp_path, {
        "schema_version": "us_8k_event_index_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "status": result.get("status"),
        "filing_count": result.get("filing_count"),
        "fetched_dates": result.get("fetched_dates"),
        "error_dates": result.get("error_dates"),
        "truncated_dates": result.get("truncated_dates"),
        "acceptance_resolved": result.get("acceptance_resolved"),
        "acceptance_symbols": symbols,
        "cik_map_present": isinstance(cik_map, dict),
        "blank_reason": result.get("blank_reason"),
    })
    return True


def _no_new_screener_call(url: str) -> str:
    """스크리너 **신규 호출 금지** 훅 — 당일 캐시가 없으면 여기서 멈춘다(콜 예산 보호)."""
    from stockbot.markets.us.sources.us_sector_provider import UsSectorScreenerError

    raise UsSectorScreenerError(
        "SPDR 대조 슬롯은 스크리너를 새로 부르지 않는다(당일 캐시만 사용)"
    )


def _run_us_sector_etf_holdings_once(now: datetime | None = None) -> bool:
    """SPDR 섹터 ETF 일간 보유종목을 KST 날짜당 1회 관측한다(11펀드 · 관측 전용 · 주문 0).

    **섹터 소속 판정은 바꾸지 않는다** — 현행 SSOT 는 NASDAQ 스크리너이고, 이 슬롯의 산출은
    보유종목 원장과 **불일치 계량**(펀드별 최빈 라벨 대비 이탈 수)뿐이다. 어느 쪽을 정본으로
    삼을지는 owner 잣대 결정이라 여기서 소속을 갈아끼우지 않는다(가중 0).

    비교 대상 라벨은 **당일 스크리너 캐시가 있을 때만** 쓴다(신규 콜 0 규율) — 없으면 보유종목만
    남기고 계량은 사유와 함께 비운다.
    """
    moment = now or utc_now()
    refresh_date = moment.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "us_sector_etf_holdings_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.markets.us.sources.spdr_sector_holdings import (
        refresh_us_sector_etf_holdings,
    )
    from stockbot.markets.us.sources.us_sector_provider import (
        UsSectorParseError,
        UsSectorScreenerError,
        load_us_sectors,
    )

    settings = _surface_settings()
    us_state, us_observe, _us_learning = _worker_us_roots()
    sector_by_symbol: dict[str, str] | None = None
    sector_reason: str | None = None
    try:
        sector_map = load_us_sectors(
            cache_dir=us_observe / "universe",
            http_get=_no_new_screener_call,
            today_yyyymmdd=moment.astimezone(UTC).date().strftime("%Y%m%d"),
        )
        sector_by_symbol = {
            symbol: row.sector for symbol, row in sector_map.rows.items() if row.sector
        }
    except (UsSectorScreenerError, UsSectorParseError, OSError, ValueError) as exc:
        sector_reason = f"NASDAQ 스크리너 당일 캐시 없음 — 불일치 계량 생략({type(exc).__name__})"
    result = refresh_us_sector_etf_holdings(
        us_state,
        now=moment,
        enabled=settings.get_bool("SPDR_SECTOR_HOLDINGS_ENABLED", False),
        sector_by_symbol=sector_by_symbol,
    )
    reason = result.get("blank_reason") or sector_reason or ""
    print(
        f"us sector etf holdings: {result.get('status')} · 펀드 {result.get('fund_count')} · "
        f"보유 {result.get('holding_count') or 0} · 라벨 불일치 {result.get('disagree_total')}"
        + (f" · {reason}" if reason else "")
    )
    write_json(stamp_path, {
        "schema_version": "us_sector_etf_holdings_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "status": result.get("status"),
        "fund_count": result.get("fund_count"),
        "holding_count": result.get("holding_count"),
        "disagree_total": result.get("disagree_total"),
        "source_errors": result.get("source_errors"),
        "comparison_reason": sector_reason,
        "blank_reason": result.get("blank_reason"),
    })
    return True


def _run_aaii_sentiment_once(now: datetime | None = None) -> bool:
    """AAII 개인투자자 심리 설문을 **발행 요일(KST 목·금·토)** 에 하루 1회 관측한다(주문 0).

    설문은 주간이라 매일 부를 이유가 없고, provider 자체도 6시간 재조회 간격을 지킨다. 봇 벽
    (Imperva 403)에 막히면 직전 관측을 **사유와 함께** 유지한다 — as-of 를 현재로 갱신하지 않으므로
    사실 시트의 신선도 판정(8일)이 낡음을 그대로 드러낸다.
    """
    moment = now or utc_now()
    kst = moment.astimezone(ZoneInfo("Asia/Seoul"))
    if kst.weekday() not in _AAII_PUBLISH_WEEKDAYS:
        return False
    refresh_date = kst.date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "aaii_sentiment_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.markets.us.sources.aaii_sentiment import refresh_aaii_sentiment

    settings = _surface_settings()
    result = refresh_aaii_sentiment(
        observe_dir,
        now=moment,
        enabled=settings.get_bool("AAII_SENTIMENT_ENABLED", False),
    )
    reason = result.get("blank_reason") or result.get("reason") or ""
    print(
        f"aaii sentiment: {result.get('status')} · 주 {result.get('week_count')} · "
        f"as-of {result.get('as_of') or '—'}" + (f" · {reason}" if reason else "")
    )
    write_json(stamp_path, {
        "schema_version": "aaii_sentiment_refresh.v1",
        "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "status": result.get("status"),
        "week_count": result.get("week_count"),
        "as_of": result.get("as_of"),
        "kept_cache": result.get("kept_cache"),
        "blank_reason": result.get("blank_reason") or result.get("reason"),
    })
    return True


def _run_alpha_vantage_daily_once(now: datetime | None = None) -> bool:
    """Alpha Vantage 2축(시장 전체 뉴스 감성·SPY put/call)을 KST 날짜당 1회 관측한다(W11-B · 콜 2 · 주문 0).

    발행처 무료 상한 25/일은 provider 의 예산 원장이 하드캡으로 강제하고(reserve-then-call), 키는
    settings 주입뿐이다(로그·스탬프에 키 0). ``put_call_session_date`` 를 넘기는 것이 핵심 — 안 넘기면
    발행처 echo 가 문자열 "latest" 라 관측 as-of 가 영원히 미확정이다. 표시 전용(가중 0·재배포 금지).
    """
    moment = now or utc_now()
    refresh_date = moment.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    stamp_path = observe_dir / "alpha_vantage_refresh.json"
    stamp = read_json_or_none(stamp_path)
    if isinstance(stamp, dict) and stamp.get("refresh_date") == refresh_date:
        return False
    from stockbot.markets.us.sources.alpha_vantage import (
        ALPHA_VANTAGE_KEY_ENV,
        AlphaVantageConfig,
        refresh_alpha_vantage_daily,
    )

    us_state, _us_observe, _us_learning = _worker_us_roots()
    session = latest_completed_us_session(moment, _US_DISPLAY_CALENDAR)
    result = refresh_alpha_vantage_daily(us_state, now=moment, config=AlphaVantageConfig(
        api_key=_surface_settings().get(ALPHA_VANTAGE_KEY_ENV, "") or "",
        put_call_session_date=session.isoformat() if session else None,
    ))
    news, put_call, budget = result["news_sentiment"], result["put_call_ratio"], result["budget"]
    print(
        f"alpha vantage: news {news.get('status')}({news.get('article_count', 0)}건·"
        f"{news.get('symbol_count', 0)}종목) · put/call {put_call.get('status')} · "
        f"budget {budget['used']}/{budget['cap']}"
    )
    write_json(stamp_path, {
        "schema_version": "alpha_vantage_refresh.v1", "refresh_date": refresh_date,
        "completed_at": utc_now().isoformat(),
        "news_status": news.get("status"), "article_count": news.get("article_count"),
        "symbol_count": news.get("symbol_count"), "put_call_status": put_call.get("status"),
        "session_date": session.isoformat() if session else None,
        "budget_used": budget["used"], "budget_cap": budget["cap"],
        "blank_reason": news.get("blank_reason") or put_call.get("blank_reason"),
    })
    return True


def _us_core_screen_loop() -> None:
    """느린 공개 벌크(SEC 재무 6천 콜 · EDGAR FTS · SPDR · AAII)는 저지연 축(시세·분석)과 분리된
    단일 데몬에서만 돈다. **슬롯마다 try 를 분리**한다 — 한 소스의 실패가 나머지 수집을 그날
    통째로 건너뛰게 하면 안 된다(형제 정산 데몬과 같은 규약)."""
    while True:
        try:
            _run_us_sec_facts_bulk_once()
            _run_us_core_screen_once()
        except Exception as exc:
            print(f"US core screen slot failed: {exc!r}", file=sys.stderr)
        try:
            _run_us_8k_event_index_once()
        except Exception as exc:
            print(f"us 8-K event index slot failed: {exc!r}", file=sys.stderr)
        try:
            _run_us_sector_etf_holdings_once()
        except Exception as exc:
            print(f"us sector etf holdings slot failed: {exc!r}", file=sys.stderr)
        try:
            _run_aaii_sentiment_once()
        except Exception as exc:
            print(f"aaii sentiment slot failed: {exc!r}", file=sys.stderr)
        try:
            _run_alpha_vantage_daily_once()
        except Exception as exc:
            print(f"alpha vantage slot failed: {exc!r}", file=sys.stderr)
        time.sleep(_US_BULK_REFRESH_CHECK_SEC)


_us_core_screen_thread: threading.Thread | None = None


def _start_us_core_screen() -> threading.Thread:
    global _us_core_screen_thread
    if _us_core_screen_thread is not None and _us_core_screen_thread.is_alive():
        return _us_core_screen_thread
    thread = threading.Thread(
        target=_us_core_screen_loop,
        name="desk-us-facts-bulk",
        daemon=True,
    )
    thread.start()
    _us_core_screen_thread = thread
    return thread


# ══════════════════════════════════════════════════════════════════════════════════════
# DK-17 국면 포트폴리오 플랜 — 판정 소비(surface market_context) + 공격/안정 배합 플레이북
# ══════════════════════════════════════════════════════════════════════════════════════
# 입력이 전부 기영속 파일(surface 스냅샷·candidate·core_screen)이라 네트워크 0·경량이다.
# 플랜은 당일 파일 덮어쓰기, 판정 원장은 판정 변경 시에만 append(측정 사전 등록·ADVISORY_ONLY).
_REGIME_PLAN_CHECK_SEC = 600


def _run_regime_plan_once(now: datetime | None = None) -> bool:
    from stockbot.portfolio.regime_plan_runner import run_regime_plan

    plan = run_regime_plan(_surface_settings(), now=now)
    return plan.get("status") == "OK"


def _regime_plan_loop() -> None:
    while True:
        try:
            _run_regime_plan_once()
        except Exception as exc:
            print(f"regime plan slot failed: {exc!r}", file=sys.stderr)
        time.sleep(_REGIME_PLAN_CHECK_SEC)


_regime_plan_thread: threading.Thread | None = None


def _start_regime_plan() -> threading.Thread:
    global _regime_plan_thread
    if _regime_plan_thread is not None and _regime_plan_thread.is_alive():
        return _regime_plan_thread
    thread = threading.Thread(
        target=_regime_plan_loop,
        name="desk-regime-plan",
        daemon=True,
    )
    thread.start()
    _regime_plan_thread = thread
    return thread


# ══════════════════════════════════════════════════════════════════════════════════════
# W9 러너 워치독 — 가동 요구 창에서 **죽은** 러너를 공식 런처로 되살린다(기동 위임만·종료 능력 0)
# ══════════════════════════════════════════════════════════════════════════════════════
# 근본 사실(2026-09-04): 러너가 개장 4시간 전 외부 종료된 뒤 아무도 되살리지 않아 그날 진입이 0
# 이었다. 재기동 판정기 자체는 이미 있었다 — ``stockbot/app/runtime/runtime_watchdog.py``(manifest·
# heartbeat 대조 · proven-dead 만 재기동 · durable breaker). 없던 것은 **스케줄러**뿐이다(구 스케줄은
# macOS LaunchAgent ``scripts/launchd/com.stockbot.v3.heartbeat.plist`` 라 Windows 에서 영원히 안
# 돈다). 그래서 이 슬롯은 판정기를 새로 만들지 않고 **그 판정기를 워커 주기에 태운다**(OS 스케줄러
# 등록 금지 — 워커 슬롯이 이 저장소의 상주 스케줄러다).
#
# 이 슬롯이 그 위에 더하는 것은 셋뿐이다:
#   ① **가동 요구 창**: 러너가 24/7 떠 있어야 하는 것이 아니다. KR 평일 06:00~16:30 KST(장전
#      스캔~마감 정리)와 US 개장일 16:30~익일 06:00 KST(프리마켓~애프터) 안에서만 재기동을
#      요구한다. 둘 다 휴장이면 요구가 없다(꺼져 있는 것이 정상 — 경보도 내지 않는다).
#   ② **운영자 의도 존중**: 데스크 자동매매 OFF(``POST /api/control/bot`` → entry_pause active)는
#      "봇을 끈 것"이다. 그 상태를 5분 뒤 워치독이 되돌리면 owner 2026-08-03 지시("내가 on 누르면
#      그제서야 자동매매 시작")를 깨뜨린다. 그래서 **진입 스위치가 열려 있을 때만** 되살린다.
#      ⚠️ Windows 에서 런처 stop 은 TerminateProcess 라 러너가 clean-exit 각인을 남기지 못한다 —
#      즉 manifest ``desired_state`` 는 운영자 정지 뒤에도 running 으로 남는다. 운영자 의도의 1차
#      출처가 manifest 가 아니라 **진입 스위치 파일**인 이유다.
#   ③ **kill 존중**: 비상 정지가 걸려 있으면 기동하지 않는다(손상 = 활성 = 미기동, fail-safe).
# 진입 스위치·kill 파일은 **읽기만** 한다(운영자의 마지막 선택 보존 — 이 슬롯은 어떤 운영자 상태도
# 쓰지 않는다). 주문 개방 env(ENABLE_TRADING 계열)는 읽지도 쓰지도 않는다(경로 자체가 없다).
_RUNNER_WATCHDOG_CHECK_SEC = 300.0
# heartbeat stale 임계 = 주기 3배(UNMEASURED_PRIOR — 실측 표본 없음). 러너 심장은 진행 pulse 로
# 최소 30초마다 뛰므로(stockbot/infra/runtime/heartbeat.make_progress_pulse) 900초는 넉넉히 보수적이다.
# 이 값은 "죽었다"의 판정이 아니라 **재기동 전 대기**다(진짜 판정 = 프로세스 부재).
_RUNNER_WATCHDOG_STALE_PRIOR_SEC = 3 * _RUNNER_WATCHDOG_CHECK_SEC
_RUNNER_WATCHDOG_STALE_ENV = "RUNNER_WATCHDOG_STALE_SEC"
_RUNNER_WATCHDOG_ENABLED_ENV = "RUNNER_WATCHDOG_ENABLED"
# 무한 재기동 금지 = durable breaker(회계는 ``runtime_watchdog.json`` 이 소유). 30분 안 시도 3회면
# 정지하고 경보만 낸다 — 성공했다가 곧 다시 죽는 크래시 루프도 같은 회계에 들어간다.
_RUNNER_WATCHDOG_MAX_RESTARTS = 3
_RUNNER_WATCHDOG_RESTART_WINDOW_SEC = 6 * _RUNNER_WATCHDOG_CHECK_SEC
# 위임 후 "정말 떴나"를 확인하는 창(실측 근거: 프로세스 시작 → manifest 각인 약 4초).
_RUNNER_WATCHDOG_VERIFY_SEC = 90.0
_RUNNER_WATCHDOG_VERIFY_INTERVAL_SEC = 3.0
_RUNNER_WATCHDOG_STAMP = "runner_watchdog_refresh.json"
# 가동 요구 창(KST hhmm). KR 은 장전 스캔 슬롯(06:30)보다 30분 앞서 열어 부팅 여유를 둔다.
_KR_RUNNER_WINDOW_OPEN = 600
_KR_RUNNER_WINDOW_CLOSE = 1630
# US 창은 KR 창의 여집합(16:30~24:00 + 00:00~06:00) — 그 순간의 **ET 날짜**가 개장일일 때만 요구다.
# KST 16:30 → ET 당일 02:30~03:30, KST 익일 06:00 → 같은 ET 날짜 16:00~17:00 이라 창 전체가 하나의
# ET 거래일에 대응한다(썸머타임 이동은 ET 날짜 판정이 흡수한다).

_WATCHDOG_SKIP_DISABLED = "skip_disabled"
_WATCHDOG_SKIP_NO_WINDOW = "skip_no_window"
_WATCHDOG_SKIP_LIVENESS_UNKNOWN = "skip_liveness_unknown"
_WATCHDOG_HEALTHY = "healthy"
_WATCHDOG_HUNG = "alive_heartbeat_stale"
_WATCHDOG_SKIP_HEARTBEAT_FRESH = "skip_heartbeat_fresh"
_WATCHDOG_SKIP_KILL_ACTIVE = "skip_kill_active"
_WATCHDOG_SKIP_OPERATOR_OFF = "skip_operator_off"
_WATCHDOG_SKIP_NO_TRADE_ENV = "skip_no_trade_env"
_WATCHDOG_START = "start"
# 재기동 경로를 실제로 탄 사이클의 결과 라벨(SSOT = stockbot/app/runtime/runtime_watchdog.py 반환값).
# "stopped"(manifest 가 clean-exit 을 각인) 도 경보다 — **가동 요구 창 안에서** 재기동을 포기한
# 것이므로 조용히 넘기면 "왜 안 떴나"가 어디에도 안 남는다(Windows 런처 stop 은 강제 종료라 이
# 상태를 만들지 않는다 — 즉 이 값은 진짜 clean exit 일 때만 나온다).
_WATCHDOG_RESULT_ALERTS = frozenset(
    {"halted", "restart_failed", "component_halted", "manifest_unknown", "stale_alive", "stopped"}
)

_DESK_LAUNCHER_SCRIPT = _REPO / "scripts" / "ops" / "stock_desk.py"
_desk_launcher_module: Any | None = None
_runner_watchdog_last_action: str | None = None
_runner_watchdog_thread: threading.Thread | None = None


def _desk_launcher():
    """``scripts/ops/stock_desk.py`` 로드 — 러너 생사 판정·기동 위임의 기존 SSOT.

    ``scripts/ops`` 는 패키지가 아니라 파일 경로로 연다(``scripts/ops/repair_shadow_book_realized.py``
    가 같은 방식으로 이 모듈의 생사 판정을 재사용한다 — 복제 금지).
    """
    global _desk_launcher_module
    if _desk_launcher_module is None:
        spec = importlib.util.spec_from_file_location(
            "stockbot_desk_launcher_for_watchdog", _DESK_LAUNCHER_SCRIPT
        )
        if spec is None or spec.loader is None:
            raise RuntimeError(f"러너 기동 위임 모듈을 열 수 없다: {_DESK_LAUNCHER_SCRIPT}")
        module = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = module
        spec.loader.exec_module(module)
        _desk_launcher_module = module
    return _desk_launcher_module


def _runner_alive_now() -> bool | None:
    """러너 생사 — 공식 런처와 **같은 2단 신원**(PID 원장+cmdline, 원장 유실 시 module+env pgrep).

    ``None`` = 판정 불가(모름). 호출부는 모름을 "살아있다" 쪽으로 다룬다 — 이중 기동은 되돌릴 수
    없고 미기동은 다음 주기에 만회되므로, 모를 때는 띄우지 않는 쪽이 안전 방향이다.
    """
    try:
        desk = _desk_launcher()
        return bool(desk.runner_alive(desk._RUNNER_PIDFILE, desk._trade_env()))
    except (OSError, RuntimeError, ImportError, SyntaxError) as exc:
        print(f"runner watchdog: 러너 생사 판정 실패 {exc!r}", file=sys.stderr)
        return None


def _read_runner_heartbeat(state_root: Path, loop: str) -> dict | None:
    """러너 심장 판독(부재·손상 = None) — 판정기(run_watchdog_once)에 주입하는 reader."""
    from stockbot.app.runtime.heartbeat import read_heartbeat

    return read_heartbeat(state_root, loop)


def _runner_heartbeat_age_sec(state_root: Path, now: datetime) -> float | None:
    """러너 심장의 최신 나이(초). 기록이 없거나 시각을 못 읽으면 ``None``(= 신선 아님)."""
    from stockbot.app.runtime.heartbeat import HEARTBEAT_LOOPS, heartbeat_age_seconds

    ages: list[float] = []
    for loop in HEARTBEAT_LOOPS:
        beat = _read_runner_heartbeat(state_root, loop)
        if not isinstance(beat, dict):
            continue
        age = heartbeat_age_seconds(beat, now=now)
        if age is not None:
            ages.append(age)
    return min(ages) if ages else None


def _runner_required_window(now: datetime | None = None) -> str | None:
    """지금 러너가 떠 있어야 하는가 — ``"KR"`` · ``"US"`` · ``None``(요구 없음).

    KR 은 :func:`_kr_research_scan_slot` 과 같은 관례로 **확정 휴장(``is False``)만** 닫는다(XKRX
    미가용 = 모름이면 요일 폴백 유지 — 패키지 없는 환경에서 KR 요구가 통째로 사라지지 않게).
    US 는 규칙 계산 캘린더라 항상 답이 있으므로 ``is True`` 일 때만 요구한다(:func:`_us_auto_scan_slot`
    과 같은 엄격도).
    """
    moment = now or utc_now()
    kst = moment.astimezone(ZoneInfo("Asia/Seoul"))
    hhmm = kst.hour * 100 + kst.minute
    if _KR_RUNNER_WINDOW_OPEN <= hhmm < _KR_RUNNER_WINDOW_CLOSE:
        if kst.weekday() >= 5:
            return None
        calendar = _kr_holiday_calendar_or_none()
        if calendar is not None:
            try:
                if calendar.is_open_day(kst.strftime("%Y%m%d")) is False:
                    return None
            except Exception as exc:
                print(f"KR holiday calendar lookup failed: {exc!r}", file=sys.stderr)
        return "KR"
    et_date = moment.astimezone(ET).strftime("%Y%m%d")
    return "US" if _US_DISPLAY_CALENDAR.is_open_day(et_date) is True else None


def decide_runner_watchdog_action(
    *,
    enabled: bool,
    window: str | None,
    alive: bool | None,
    heartbeat_age_sec: float | None,
    stale_after_sec: float,
    kill_active: bool,
    entry_open: bool,
    trade_env_exists: bool,
) -> tuple[str, str]:
    """순수 판정(부작용 0 — 프로세스·파일 접근 없음). 반환 = (action, 사유). 순서에 의미가 있다.

    ①워치독 자체가 꺼져 있으면 아무것도 안 한다 ②가동 요구 창 밖이면 러너 부재가 정상이다(경보
    금지) ③살아 있으면 절대 띄우지 않는다(이중 기동 금지가 최우선) — 다만 살아 있는데 심장이
    멈췄으면(hung) **경보만** 낸다: 이 슬롯에는 종료 능력이 없어 스스로 교체할 수 없고, 조용히
    넘기면 "떠 있는데 아무것도 안 하는 봇"이 그대로 방치된다 ④프로세스가 없어도 심장이 신선하면
    막 죽었거나 기동 중이므로 한 주기 기다린다 ⑤kill·운영자 스위치·자격증명은 **미기동 사유**다.
    """
    if not enabled:
        return _WATCHDOG_SKIP_DISABLED, f"{_RUNNER_WATCHDOG_ENABLED_ENV}=false"
    if window is None:
        return _WATCHDOG_SKIP_NO_WINDOW, "가동 요구 창 밖(KR/US 둘 다 휴장이거나 장 시간 아님)"
    if alive is None:
        return _WATCHDOG_SKIP_LIVENESS_UNKNOWN, "러너 생사 판정 불가 — 모르면 띄우지 않는다"
    if alive:
        if heartbeat_age_sec is None:
            return _WATCHDOG_HUNG, "러너 프로세스는 있는데 heartbeat 기록이 없다"
        if heartbeat_age_sec > stale_after_sec:
            return _WATCHDOG_HUNG, (
                f"러너 프로세스는 살아 있는데 heartbeat 가 {heartbeat_age_sec:.0f}s 정지"
                f"(임계 {stale_after_sec:.0f}s) — 이 슬롯은 종료 능력이 없어 경보만 낸다"
            )
        return _WATCHDOG_HEALTHY, f"러너 정상(heartbeat {heartbeat_age_sec:.0f}s)"
    if heartbeat_age_sec is not None and heartbeat_age_sec <= stale_after_sec:
        return _WATCHDOG_SKIP_HEARTBEAT_FRESH, (
            f"프로세스는 안 보이지만 heartbeat 가 {heartbeat_age_sec:.0f}s 로 신선 — "
            "막 죽었거나 기동 중일 수 있어 한 주기 기다린다"
        )
    if kill_active:
        return _WATCHDOG_SKIP_KILL_ACTIVE, "비상 정지(kill switch) 활성 — 기동하지 않는다"
    if not entry_open:
        return _WATCHDOG_SKIP_OPERATOR_OFF, (
            "운영자 자동매매 OFF(진입 스위치 잠금 또는 스위치 파일 부재) — 운영자가 끈 봇을 "
            "되살리지 않는다"
        )
    if not trade_env_exists:
        return _WATCHDOG_SKIP_NO_TRADE_ENV, "트레이드 env(자격증명) 없음 — 기동 불가"
    return _WATCHDOG_START, f"{window} 가동 요구 창에서 러너 부재 — 공식 런처에 기동 위임"


def _delegate_runner_restart(state_root: Path, detail: dict[str, object]) -> bool:
    """공식 런처에 기동을 위임하고 **새 러너가 실제로 떴는지** 검증한다(성공 True).

    위임 지점은 데스크 런처의 :func:`stock_desk.delegate_runner_start` 하나다 — 이 파일은 러너
    모듈을 직접 spawn 하지 않는다(PID 원장·중복 spawn 거부·즉사 감지·로그 로테이션은 전부 공식
    런처 소유). 검증 축은 둘이다: ①러너 생사 ②``active_runtime.json`` 의 **새 boot_id**. 프로세스는
    살아 있는데 새 부팅 각인을 못 본 경우도 성공으로 보고하되(더 띄우면 이중 기동이다) 사유를
    원장에 남긴다.
    """
    from stockbot.app.runtime.runtime_manifest import read_runtime_manifest

    desk = _desk_launcher()
    before = read_runtime_manifest(state_root)
    before_boot = before.boot_id if before is not None else None
    desk.delegate_runner_start(desk._trade_env())
    detail["launcher_log"] = str(desk._RUNNER_ENSURE_LOG)
    deadline = time.monotonic() + _RUNNER_WATCHDOG_VERIFY_SEC
    alive: bool | None = None
    while time.monotonic() < deadline:
        time.sleep(_RUNNER_WATCHDOG_VERIFY_INTERVAL_SEC)
        alive = _runner_alive_now()
        if alive is not True:
            continue
        current = read_runtime_manifest(state_root)
        if current is not None and current.boot_id != before_boot:
            detail["verified"] = "new_boot_id"
            detail["boot_id"] = current.boot_id
            return True
    if alive is True:
        detail["verified"] = "alive_without_new_boot_id"
        return True
    detail["verified"] = "not_observed"
    return False


def _run_runner_watchdog_once(now: datetime | None = None) -> dict[str, object]:
    """워치독 1회 — 판정 → (필요 시)재기동 위임 → 스탬프 → 원장. 반환 = 그 사이클의 사건 payload."""
    from stockbot.app.runtime.runtime_watchdog import run_watchdog_once
    from stockbot.risk.kill_switch import read_active as read_kill_active
    from stockbot.risk.kill_switch import read_pause_active
    from stockbot.shared.paths import entry_pause_path, resolve_state_dir

    moment = now or utc_now()
    settings = _surface_settings()
    _state_dir, observe_dir, _ledger_dir = worker_dirs()
    state_root = resolve_state_dir(settings)  # 러너(manifest·heartbeat writer)와 같은 해석
    pause_file = entry_pause_path(state_root)
    kill_file = Path(state_root) / "kill_switch.json"
    stale_after = settings.get_float(
        _RUNNER_WATCHDOG_STALE_ENV, _RUNNER_WATCHDOG_STALE_PRIOR_SEC
    )
    alive = _runner_alive_now()
    heartbeat_age = _runner_heartbeat_age_sec(state_root, moment)
    try:
        desk = _desk_launcher()
        trade_env_exists = desk._trade_env().is_file()
    except (OSError, RuntimeError, ImportError, SyntaxError):
        trade_env_exists = False
    pause_present = pause_file.exists()
    event: dict[str, object] = {
        "schema_version": "runner_watchdog.v1",
        "at_utc": moment.isoformat(),
        "window": _runner_required_window(moment),
        "runner_alive": alive,
        "heartbeat_age_sec": heartbeat_age,
        "stale_after_sec": stale_after,
        "kill_active": read_kill_active(kill_file),      # 손상 = 활성(fail-safe)
        "entry_pause_present": pause_present,
        "entry_paused": read_pause_active(pause_file),   # 손상 = 잠김(fail-safe)
        "trade_env_present": trade_env_exists,
    }
    action, reason = decide_runner_watchdog_action(
        enabled=settings.get_bool(_RUNNER_WATCHDOG_ENABLED_ENV, True),
        window=event["window"],
        alive=alive,
        heartbeat_age_sec=heartbeat_age,
        stale_after_sec=stale_after,
        kill_active=bool(event["kill_active"]),
        entry_open=pause_present and not event["entry_paused"],
        trade_env_exists=trade_env_exists,
    )
    event["action"], event["reason"] = action, reason
    if action == _WATCHDOG_START:
        detail: dict[str, object] = {}
        desk = _desk_launcher()
        # 위임 전 마지막 관문 = 데스크 런처와 **같은 결정 규칙**(살아있음·자격증명·진입 잠금 계약이
        # 두 경로에서 갈라지지 않게 한 함수를 공유한다).
        gate = desk.decide_runner_action(
            runner_enabled=True,
            runner_alive=False,
            trade_env_exists=trade_env_exists,
            pause_default_locked=pause_present,
        )
        if gate.action != desk._RUNNER_START:
            event["action"], event["reason"] = f"skip_{gate.action}", gate.message
        else:
            result = run_watchdog_once(
                state_root,
                now=moment,
                identity_alive=lambda _manifest: _runner_alive_now() is not False,
                heartbeat_reader=lambda loop: _read_runner_heartbeat(state_root, loop),
                restart=lambda: _delegate_runner_restart(state_root, detail),
                stale_after_sec=stale_after,
                max_restarts=_RUNNER_WATCHDOG_MAX_RESTARTS,
                restart_window_sec=_RUNNER_WATCHDOG_RESTART_WINDOW_SEC,
            )
            event["action"], event["reason"] = result.status, result.detail
            event["attempts_in_window"] = result.attempts_in_window
            event.update(detail)
    _write_runner_watchdog_stamp(event, observe_dir=observe_dir)
    if _runner_watchdog_should_log(str(event["action"])):
        _runner_watchdog_event(event, observe_dir=observe_dir)
        stream = sys.stderr if _runner_watchdog_is_alert(str(event["action"])) else sys.stdout
        print(f"runner watchdog: {event['action']} — {event['reason']}", file=stream)
    return event


def _runner_watchdog_is_alert(action: str) -> bool:
    """운영자가 봐야 하는 사건인가(stderr 로 크게). 정상·요구 없음은 조용히 지나간다."""
    return action in _WATCHDOG_RESULT_ALERTS or action in {
        _WATCHDOG_HUNG, _WATCHDOG_SKIP_LIVENESS_UNKNOWN, _WATCHDOG_SKIP_KILL_ACTIVE,
        _WATCHDOG_SKIP_NO_TRADE_ENV,
    }


def _runner_watchdog_should_log(action: str) -> bool:
    """원장 append 정책 — 사건(재기동·경보)은 전건, 상태 유지(정상·요구 없음)는 **변화할 때만**.

    5분 주기라 전건 append 는 하루 288행의 잡음이 되고, 반대로 변화만 남기면 "언제부터 이 상태
    였나"를 잃는다. 그래서 사건성 action 은 항상 남기고 나머지는 전이 시각만 남긴다(마지막 점검
    시각은 별도 스탬프가 매 주기 보존한다).
    """
    global _runner_watchdog_last_action
    changed = action != _runner_watchdog_last_action
    _runner_watchdog_last_action = action
    if action in {
        _WATCHDOG_SKIP_DISABLED, _WATCHDOG_SKIP_NO_WINDOW, _WATCHDOG_HEALTHY,
        _WATCHDOG_SKIP_HEARTBEAT_FRESH, _WATCHDOG_SKIP_OPERATOR_OFF,
    }:
        return changed
    return True


def _runner_watchdog_event(payload: dict[str, object], *, observe_dir: Path) -> None:
    """관측 원장 append(fail-soft) — 원장 실패가 워치독을 죽이지 않는다."""
    from stockbot.shared.paths import runner_watchdog_log_path
    from stockbot.shared.utils.atomic_json import append_jsonl

    try:
        append_jsonl(runner_watchdog_log_path(observe_dir), payload)
    except (OSError, ValueError) as exc:
        print(f"runner watchdog ledger append failed: {exc!r}", file=sys.stderr)


def _write_runner_watchdog_stamp(event: dict[str, object], *, observe_dir: Path) -> None:
    """마지막 점검 스탬프(매 주기 덮어쓰기) — "워치독이 살아서 보고 있나"의 1차 출처.

    ``data/state/runtime_watchdog.json``(breaker 회계)과 별도 파일인 이유: 그쪽은 재기동 경로를
    실제로 탄 사이클에만 갱신되므로, 워치독 자체의 생존을 그 파일의 신선도로 판단하면 워치독의
    조용한 정지를 놓친다.
    """
    from stockbot.shared.utils.atomic_json import write_json

    try:
        write_json(observe_dir / _RUNNER_WATCHDOG_STAMP, {
            **event,  # 사건 payload 전체 + 아래 스탬프 고유 키(schema 는 스탬프 것이 이긴다)
            "schema_version": "runner_watchdog_refresh.v1",
            "checked_at_utc": event.get("at_utc"),
            "check_interval_sec": _RUNNER_WATCHDOG_CHECK_SEC,
            "max_restarts": _RUNNER_WATCHDOG_MAX_RESTARTS,
            "restart_window_sec": _RUNNER_WATCHDOG_RESTART_WINDOW_SEC,
        })
    except (OSError, ValueError) as exc:
        print(f"runner watchdog stamp write failed: {exc!r}", file=sys.stderr)


def _runner_watchdog_loop() -> None:
    while True:
        try:
            _run_runner_watchdog_once()
        except Exception as exc:  # 워치독 실패가 워커를 죽이지 않는다
            print(f"runner watchdog slot failed: {exc!r}", file=sys.stderr)
        time.sleep(_RUNNER_WATCHDOG_CHECK_SEC)


def _start_runner_watchdog() -> threading.Thread:
    global _runner_watchdog_thread
    if _runner_watchdog_thread is not None and _runner_watchdog_thread.is_alive():
        return _runner_watchdog_thread
    thread = threading.Thread(
        target=_runner_watchdog_loop,
        name="desk-runner-watchdog",
        daemon=True,
    )
    thread.start()
    _runner_watchdog_thread = thread
    return thread


def _refresh_us_universe() -> None:
    """미장 검색 유니버스 마스터 일 1회 갱신(SU-1) — keyless(NASDAQ 공개 파일 · KIS/DART 무관).

    데스크 검색이 US 티커를 찾으려면 마스터가 **먼저** 있어야 한다(검색 → 분석 순서라 분석이
    만들어 주기를 기다릴 수 없다 — 그러면 처음 사용자는 미장 종목을 영영 못 찾는다). 요청 경로가
    아니라 이 워커가 만드는 이유이기도 하다: 대시보드는 keyless·무네트워크 표면이라 검색 한 번에
    외부 다운로드를 걸 수 없다.

    같은 날 파일이 이미 있으면 다운로드 0(디스크 확인만). 실패는 삼키고 다음 날 재시도한다 —
    분석·편입 드레인과 무관한 축이라 워커를 죽이지 않는다.
    """
    global _us_universe_date, _us_universe_retry_after_monotonic
    today_et = market_trading_date("US", utc_now()).replace("-", "")
    if _us_universe_date == today_et:
        return
    if time.monotonic() < _us_universe_retry_after_monotonic:
        return
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    settings = _settings()
    cache_root = settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR
    try:
        document = refresh_us_universe_master(
            us_universe_master_cache_path(state_dir),
            cache_dir=Path(cache_root) / "universe",
            today_yyyymmdd=today_et,
        )
    except Exception as exc:
        print(f"us universe master refresh failed: {exc!r}", file=sys.stderr)
        _us_universe_retry_after_monotonic = time.monotonic() + _US_UNIVERSE_ERROR_BACKOFF_S
        return
    _us_universe_date = today_et
    _us_universe_retry_after_monotonic = 0.0
    print(f"us universe master ready — {len(document.get('symbols') or [])} symbols ({today_et})")


def _analysis_creds_present() -> bool:
    """라이브 분석 자격증명(env/trade.env) 유무. 없으면 **분석 드레인만** 건너뛴다(1회 고지).

    구 동작은 런처가 creds 없으면 워커 자체를 안 띄웠고, 그러면 편입/제거·워치리스트 같은 keyless
    요청이 영원히 PENDING 으로 남았다(사용자에겐 버튼 먹통) — CR-3.
    """
    global _creds_warned
    if _ANALYZE_ENV.exists():
        _creds_warned = False
        return True
    if not _creds_warned:
        _creds_warned = True
        print(
            f"analysis drain skipped — {_ANALYZE_ENV} 없음(라이브 종목분석 불가). "
            "편입/제거·워치리스트 드레인은 계속 동작합니다.",
            file=sys.stderr,
        )
    return False


def _run_next() -> tuple[int, bool]:
    """--next-pending 1회 실행. 반환 = (exit_code, did_process). EMPTY 면 did_process=False."""
    if not _analysis_creds_present():
        return 0, False
    # Starting a fresh interpreter imports the full KR/US analysis stack.  The old idle loop paid
    # that cost every 1.5 seconds merely for the child to discover an empty directory.  Check the
    # same durable job store in-process first; a request arriving just after this read is picked up
    # on the next bounded poll, while an idle Desk creates no child processes at all.
    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    if not AnalyzeSymbolJobStore(state_dir).pending():
        return 0, False
    proc = run_without_console(
        [_python(), _ANALYZE, "--next-pending"],
        cwd=str(_REPO), capture_output=True, text=True,
    )
    if proc.stdout:
        print(proc.stdout, end="")
    if proc.stderr:
        print(proc.stderr, end="", file=sys.stderr)
    did_process = proc.returncode == 0 and '"status": "EMPTY"' not in proc.stdout \
        and '"status":"EMPTY"' not in proc.stdout
    return proc.returncode, did_process


class _RotatingLogWriter(io.TextIOBase):
    """``print`` 한 줄 = 로그 레코드 1건. 회전 파일 핸들러로 흘려보내는 stdout/stderr 대역.

    포맷은 ``%(message)s`` 그대로다 — 기존 로그 내용과 **바이트 동형**이고 바뀐 것은 파일이
    무한히 자라지 않는다는 것뿐이다(운영자가 읽던 형식을 회전 도입이 바꾸지 않는다).
    """

    def __init__(self, logger: logging.Logger, level: int) -> None:
        self._logger = logger
        self._level = level
        self._buffer = ""

    def writable(self) -> bool:
        return True

    def isatty(self) -> bool:
        return False

    def write(self, text: str) -> int:
        if not isinstance(text, str):
            text = str(text)
        self._buffer += text
        while "\n" in self._buffer:
            line, self._buffer = self._buffer.split("\n", 1)
            self._logger.log(self._level, line)
        return len(text)

    def flush(self) -> None:
        if self._buffer:
            line, self._buffer = self._buffer, ""
            self._logger.log(self._level, line)


class _WorkerLogHandler(logging.handlers.RotatingFileHandler):
    """회전 실패를 **원래 stderr** 로만 알린다.

    기본 ``handleError`` 는 ``sys.stderr`` 로 쓰는데, 그 stderr 가 이 핸들러로 가는 대역이면
    실패가 자기 자신을 다시 부른다(무한 재귀). 실패 보고 경로는 프로세스 시작 시의 진짜 fd 로
    고정한다 — 로그가 못 돌아도 워커는 계속 산다.
    """

    def __init__(self, *args: Any, fallback: IO[str] | None = None, **kwargs: Any) -> None:
        super().__init__(*args, **kwargs)
        self._fallback = fallback

    def handleError(self, record: logging.LogRecord) -> None:   # logging API 이름(camelCase)
        if self._fallback is None:
            return
        try:
            self._fallback.write(f"worker log rotation failed: {sys.exc_info()[1]!r}\n")
            self._fallback.flush()
        except OSError:  # 보고 경로(원래 stderr)까지 막힌 경우 — 워커는 계속 산다
            pass


def install_rotating_worker_log(observe_dir: Path) -> Path | None:
    """이 프로세스의 stdout/stderr 를 회전 파일 로그로 소유한다. 실패해도 워커는 뜬다.

    런처(``scripts/ops/stock_desk.py``)는 더 이상 이 파일에 stdout 을 붙이지 않는다 — 두 핸들이
    같은 파일을 열고 있으면 Windows 가 회전(rename)을 거부하기 때문이다. 런처가 붙이는 것은
    기동 실패 흔적용 ``*.spawn.log`` 뿐이고(그쪽도 기동 때 크기 회전), 이 함수가 열리는 순간
    기존 대용량 파일은 첫 회전에서 ``.log.1`` 로 밀린다(삭제 아님).
    """
    path = Path(observe_dir) / _WORKER_LOG_NAME
    original_stdout, original_stderr = sys.stdout, sys.stderr
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        handler = _WorkerLogHandler(
            path,
            maxBytes=_WORKER_LOG_MAX_BYTES,
            backupCount=_WORKER_LOG_BACKUP_COUNT,
            encoding="utf-8",
            errors="backslashreplace",
            fallback=original_stderr,
        )
    except OSError as exc:
        print(f"worker log rotation unavailable ({exc!r}) — 런처 로그로 계속합니다", file=sys.stderr)
        return None
    handler.setFormatter(logging.Formatter("%(message)s"))
    logger = logging.getLogger("stock_analysis_worker.stdio")
    logger.setLevel(logging.INFO)
    logger.propagate = False          # root 의 StreamHandler(=이 대역) 로 되돌아가지 않게
    logger.handlers = [handler]
    sys.stdout = _RotatingLogWriter(logger, logging.INFO)
    sys.stderr = _RotatingLogWriter(logger, logging.ERROR)
    # stockbot.shared.utils.logging.configure_logging 은 **import 시점**에 root StreamHandler 를
    # 만들며 그때의 sys.stdout 을 붙든다. 그 핸들러를 새 대역으로 옮기지 않으면 라이브러리
    # 로그만 회전 밖(런처 spawn 로그)으로 계속 흘러 상한이 새 나간다.
    for existing in logging.root.handlers:
        if isinstance(existing, logging.StreamHandler) and getattr(
            existing, "stream", None
        ) in (original_stdout, original_stderr):
            existing.setStream(sys.stdout)
    return path


def main() -> int:
    configure_utf8_stdio()
    # 로그 소유를 먼저 세운다 — 이 아래의 모든 print/라이브러리 로그가 회전 파일로 간다.
    log_path = install_rotating_worker_log(worker_dirs()[1])
    if log_path is not None:
        print(
            f"=== analysis worker start {datetime.now(UTC).isoformat()} === "
            f"(log {log_path.name} · {_WORKER_LOG_MAX_BYTES // (1024 * 1024)}MB x "
            f"{_WORKER_LOG_BACKUP_COUNT} 회전)"
        )
    global _owner_request_notifier
    # owner 요청 알림 채널은 부팅 때 1회 조립한다(자격증명 판독 1회 · 슬롯은 소비만).
    _owner_request_notifier = build_owner_request_notifier()
    lock = acquire_single_writer_lock()
    if lock is None:
        print(
            "worker NOT started — 이미 다른 워커가 목표 원장 단일 writer 락을 쥐고 있습니다"
            f"({portfolio_admission_jobs_dir(worker_dirs()[0]) / _WRITER_LOCK_NAME}). "
            "두 워커가 같은 원장을 read-modify-write 하면 편입이 조용히 사라집니다.",
            file=sys.stderr,
        )
        return 1
    print(
        "stock analysis worker up — analysis_jobs(KR quote+DART · US overseas quote) + "
        "watchlist requests(keyless) + portfolio admissions(ledger single writer) + "
        "watchlist filings(OpenDART/SEC) + us universe master(keyless) + "
        "broker report intake(manual/Naver official PDF) · no order"
    )
    _start_live_chart_stream()  # read-only daemon; 실패/미설정이면 REST 폴과 나머지 워커는 계속
    _start_surface_enrichment()  # 봇 OFF에도 시장판 네트워크 보강; 런타임 writer 생존 시 자동 양보
    _start_interpretation_refresh()  # 봇 OFF에도 로컬 Ollama Advisor 브리핑 생성(주문 0)
    _start_sector_flow_refresh()  # 완료세션 1회·전 유니버스 EOD 수급(느린 호출은 별도 데몬)
    _start_us_research_bulk_refresh()  # SEC FTD/N-PORT 하루 1회·기존 immutable 세대 재사용
    _start_retention()  # 디스크 retention --apply KST 하루 1회(owner 승인 2026-08-18 · 3중 안전)
    _start_kr_ohlcv_backfill()  # KR 전시장 OHLCV 결측 백필 — KRX 복구 시 자동 완주(세션 감시 대체)
    _start_signal_scorecard_settle()  # DK-8 발행 신호 5세션 정산 + S9(d) 후보 등급 forward 정산(네트워크 0 · 주문 0)
    _start_bar_integrity_census()  # W3-T3 저장 봉 전건 재판정 원장 + D+5 SUSPECT_CA 대조(관측 전용)
    _start_eod_batches()  # S12-a/a2 EOD 배치 5종(cohort·verdict·review·digest·improvement) 단일 데몬
    _start_kr_research_scan()  # runner OFF일 때도 거래일 슬롯별 KR 연구 스캔(휴장일 skip · 주문 0)
    _start_us_auto_scan()  # 미장 INTRADAY/CLOSE 슬롯 + PRE 러너-OFF 폴백 전 유니버스 스캔(주문 0)
    _start_us_core_screen()  # US-1 SEC 재무 전량 스윕 → 미장 횡단면 스크린(하루 1회 · 주문 0)
    _start_regime_plan()  # DK-17 국면 배치 플랜(기영속 파일만 조립 · ADVISORY_ONLY · 주문 0)
    _start_runner_watchdog()  # W9 러너 워치독(가동 요구 창에서 죽은 러너만 공식 런처로 재기동 · 종료 능력 0)
    _start_watchlist_disclosures()  # 관심종목 OpenDART/SEC 최신 접수 5분 감시 + 중요 원문 캐시
    _start_filing_digest()  # 캐시된 DART 공시 원문 → 로컬 LLM 요약·키워드(DART 콜 0 · 주문 0)
    _start_public_figure_digest()  # 레이더 공식 원문 실독 → 로컬 LLM 핵심 추출(피드 host 만 · 주문 0)
    _start_external_judgment()  # DK-8 결정 피처 번들 → 증거 결속 LLM 판단(로컬 LLM · 주문 0)
    _start_scenario_evaluations()  # 데스크 EVALUATE_SCENARIOS 요청 판정(무네트워크 · 주문 0)
    while True:
        try:
            _refresh_us_universe()  # 미장 검색 마스터(하루 1회 · keyless · fail-soft)
            if _drain_watchlist() > 0:  # desk 관심종목 추가/삭제 반영 + 스냅샷 refresh
                _refresh_snapshot()
            _drain_portfolio_admissions()  # 목표 원장 = 이 프로세스만 쓴다(KP-3b)
            # 순서가 규율이다(2026-08-05 교차검수 S2): **빠르고 체감이 큰 것을 앞에**. 리포트
            # 드레인은 문서 1건에 로컬 LLM 3턴(실측 32~244초)이라 뒤에 두면 그동안 시세가 멈춰
            # 사용자가 보는 화면이 수 분간 얼어붙는다. 시세 폴은 실측 2.5초라 리포트를 굶기지 않는다.
            _drain_quote_poll()            # QL 데스크 시세 폴(시세 TR 전용 · 주문 0 · 빠름)
            _drain_short_balance()         # 공매도 잔고 CSV 인박스(keyless · 빠름 · W11-C)
            # 인박스 드레인 **뒤**에 둔다 — 방금 넣은 CSV 가 임포트된 뒤에 판정해야 요청이
            # 다음 판정 회차(<=60초)에 해소돼 owner 가 "내가 한 일이 반영됐다"를 곧바로 본다.
            _refresh_owner_requests()      # owner 요청 채널(사람만 할 수 있는 일 · 네트워크 0)
            _drain_broker_reports()        # owner 리포트 PDF 인박스(keyless · 틱당 1건 · 느림)
            rc, processed = _run_next()
        except KeyboardInterrupt:
            print("worker stopped")
            return 0
        except Exception as exc:  # 예기치 못한 실패도 워커를 죽이지 않는다
            print(f"worker error (backoff): {exc!r}", file=sys.stderr)
            time.sleep(_ERROR_BACKOFF_S)
            continue
        if rc != 0:
            time.sleep(_ERROR_BACKOFF_S)  # analyze_stock 하드 실패 → 백오프
        elif not processed:
            time.sleep(_IDLE_SLEEP_S)      # PENDING 없음 → 짧게 대기
        # processed 면 즉시 다음 job 드레인(대기 없음)


if __name__ == "__main__":
    raise SystemExit(main())
