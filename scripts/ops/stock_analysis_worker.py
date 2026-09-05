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

S12-a/S12-a2(2026-09-05): **EOD 측정 배치 5종**도 이 워커의 단일 데몬 슬롯(``desk-eod-batches``)이
돌린다 — 전부 macOS launchd plist 에만 걸려 있어서 Windows 운영에서는 **한 번도 돌지 않았고**,
"측정 후 가중" 사다리의 측정 계단과 그것을 읽는 데스크 패널이 통째로 비어 있었다. 슬롯 시각(KST)은
plist 를 승계하고 env 로만 조정한다:

  · 03:00 ``run_eod_cohort``      → ledger 파티션 ``cohort_report_<date>.json``(``/api/cohort``)
  · 16:00 ``run_eod_verdict``     → ``verdict_reports/``(``/api/shadow``·``/api/tag_edge``)
  · 16:10 ``run_eod_review``      → ``learning/eod_review/``(로컬 LLM 회고 · verdict 완료 후에만)
  · 16:20 ``run_daily_digest``    → 당일 청산 요약(로그 · env 지정 시 텔레그램)
  · 16:40 ``run_eod_improvement`` → ``learning/improvement/``(``/api/improvement``)

앞의 넷은 래퍼 ``main()`` 을 in-process 로 부르고(배치 계약 1벌), improvement 만 자식 프로세스다
(그 래퍼의 실행 상한이 프로세스 전역 수단이라 워커 메인 스레드를 끊는다). 입력은 이미 영속된
reject 원장·후보 파일·trade_events·로컬 봉 아카이브뿐이라 네트워크는 아카이브 as-of 이후 구간의
KIS quote-only 폴백 하나이고, 주문·계좌 무접촉이다.

🔴 안전: 이 워커는 **read-only 연구 기능**이다 — analyze_stock 은 계정없는 quote 클라이언트
(KisQuoteOnlyConfig, 주문/잔고 구조적 불가) + DART 공시만 쓴다. 주문·봇·러너·kill 경로 무접촉.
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
import json
import os
import subprocess
import sys
import threading
import time
from collections.abc import Callable
from datetime import UTC, date, datetime, timedelta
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
from trade.application.analyze_symbol_jobs import AnalyzeSymbolJobStore  # noqa: E402
from trade.application.broker_report_intake import (  # noqa: E402
    drain_report_inbox,  # owner 가 넣은 증권사 리포트 PDF → 종목별 기록(로컬 파일만 · 네트워크 0)
    enrich_one_report_summary,
    load_symbol_names,
    pending_upload_count,
)
from trade.application.company_analysis_store import CompanyAnalysisStore  # noqa: E402
from trade.application.evaluate_scenarios_jobs import (  # noqa: E402
    # 데스크가 남긴 EVALUATE_SCENARIOS 요청 판정(저장 분석·후보 파일만 읽음 · 네트워크 0 · 주문 0)
    ScenarioEvaluationJobError,
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
    run_scenario_evaluation_job,
)
from trade.application.external_context_features import (  # noqa: E402
    # DK-8: durable 결정 피처 번들 → 증거 결속 LLM 판단(로컬 Ollama · 주문/외부 API 콜 0)
    load_external_context_bundles,
    produce_symbol_judgment,
    select_judgment_targets,
    settle_external_context_signals,
    store_symbol_judgments,
)
from trade.application.external_context_features import (  # noqa: E402
    load_policy as load_external_context_policy,
)
from trade.application.filing_digest import (  # noqa: E402
    # DK-3: 캐시된 DART 공시 원문 → 로컬 LLM 요약·키워드(공시 API 콜 0 · 판정 권한 0)
    TRANSPORT_REJECT_PREFIX,
    document_fingerprint,
    filing_digest_status,
    produce_filing_digest,
)
from trade.application.kis_live_chart_stream import (  # noqa: E402
    KisLiveChartStream,
    resolve_live_targets,
)
from trade.application.portfolio_admission_jobs import (  # noqa: E402
    PortfolioAdmissionJobStatus,
    drain_portfolio_admission_jobs,
)
from trade.application.public_figure_digest import (  # noqa: E402
    TRANSPORT_REJECT_PREFIX as FIGURE_TRANSPORT_REJECT_PREFIX,
)
from trade.application.public_figure_digest import (  # noqa: E402
    # owner 2026-08-26: 레이더 원문 실독 — 원문 fetch(피드 host 만) + 로컬 LLM 추출(주문 0)
    digest_cache_dir,
    fetch_post_document,
    produce_public_figure_digest,
    public_figure_digest_status,
)
from trade.application.public_figure_digest import (  # noqa: E402
    document_fingerprint as figure_document_fingerprint,
)
from trade.application.quote_poll import (  # noqa: E402
    ACTIVE_INTERVAL_SEC,  # QL 2단 폴 — 데스크 조회용 현재가·전일대비(자동매매 무관·주문 0)
    BASE_INTERVAL_SEC,
    OFF_HOURS_ACTIVE_INTERVAL_SEC,
    expected_us_display_session,
    load_active_watches,
    next_due,
    poll_once,
    us_no_current_session_trade_reason,
)
from trade.application.refresh_desk_market_data import (  # noqa: E402
    refresh_desk_market_data,
)
from trade.application.watchlist_disclosure_feed import (  # noqa: E402
    POLL_INTERVAL_SECONDS as WATCHLIST_DISCLOSURE_POLL_SECONDS,
)
from trade.application.watchlist_disclosure_feed import (  # noqa: E402
    refresh_watchlist_disclosures,
)
from trade.infra.public_figure_store import (  # noqa: E402
    PUBLIC_FIGURE_STORE_FILENAME,
    PublicFigureStore,
)
from trade.infra.runtime.idle_policy import xkrx_calendar_or_none  # noqa: E402
from trade.infra.surface_export import (  # noqa: E402
    SurfaceWriterActiveError,
    export_surface_snapshot,
)
from trade.infra.surface_intake import consume_watchlist_requests  # noqa: E402
from trade.learn.exit_attribution.cohort_report import (  # noqa: E402
    # S12-a2 cohort 슬롯 선행조건 — 원장 파티션 열거는 래퍼와 같은 SSOT 만 쓴다
    trade_event_partition_paths,
)
from trade.observe.providers.kis_quote_feed import build_quote_client  # noqa: E402
from trade.observe.providers.kis_sector_master import (  # noqa: E402
    load_master_cache,  # KN-2 섹터 축 해소(업종명 — 추측 0·keyless 디스크 캐시)
    load_sector_names_cache,
)
from trade.observe.providers.kr_earnings_calendar import (  # noqa: E402
    symbols_from_latest_candidates,
)
from trade.observe.providers.public_figure_feed import (  # noqa: E402
    interpret_public_figure_post,
)
from trade.shared.contracts.candidate_schema import (  # noqa: E402
    CandidateSchemaError,
    parse_candidate_file,
)
from trade.shared.contracts.company_analysis import FilingFinding  # noqa: E402
from trade.shared.contracts.core_book import load_core_book  # noqa: E402
from trade.shared.contracts.portfolio_ledger import load_target_set  # noqa: E402
from trade.shared.contracts.shadow_comparison import (  # noqa: E402
    ShadowComparisonArm,
)
from trade.shared.market_session import KR_SESSION_COMPLETE  # noqa: E402
from trade.shared.paths import (  # noqa: E402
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
from trade.shared.us_calendar import UsTradingCalendar  # noqa: E402
from trade.shared.us_session import (  # noqa: E402
    ET,
    US_REGULAR_CLOSE,
    US_REGULAR_OPEN,
    UsSessionPhase,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json  # noqa: E402
from trade.shared.utils.env_loader import Settings, load_env  # noqa: E402
from trade.shared.utils.process_probe import (  # noqa: E402
    configure_utf8_stdio,
    repo_python,
    run_without_console,
)
from trade.shared.utils.time_utils import (  # noqa: E402
    is_expired,
    is_kr_manage_session,
    market_trading_date,
    utc_now,
)
from trade.strategy.watchlist import (  # noqa: E402
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    WatchlistPolicy,
    evaluate_removal,
    is_persistent_watchlist_record,
    prune,
    remove_registration,
)

from us_trade.observe.providers.kis_us_quote_feed import (  # noqa: E402
    UsDisplayQuote,
    UsQuoteUnavailable,
    build_us_quote_client,
    fetch_us_day_trade,
    fetch_us_minute_history,
    fetch_us_quote,
    fetch_us_session_trade,
)
from us_trade.observe.providers.nasdaq_universe import (  # noqa: E402
    refresh_us_universe_master,
)
from us_trade.observe.providers.sec_edgar_client import SecEdgarClient  # noqa: E402
from us_trade.observe.providers.sec_submissions import SecSubmissionsClient  # noqa: E402
from us_trade.observe.us_market_clock import (  # noqa: E402
    latest_completed_session as latest_completed_us_session,
)
from us_trade.observe.us_market_clock import (  # noqa: E402
    us_phase,
)
from us_trade.paths import (  # noqa: E402
    US_DATA_LEARNING_DIR,
    US_DATA_LEDGER_DIR,
    US_DATA_OBSERVE_DIR,
    US_DATA_STATE_DIR,
)
from us_trade.strategy.us_portfolio import (  # noqa: E402
    UsPortfolioJobStatus,
    drain_us_portfolio_jobs,
    load_us_portfolio,
)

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
    from trade.shared.utils.file_lock import try_lock_exclusive

    state_dir, _observe_dir, _ledger_dir = worker_dirs()
    path = portfolio_admission_jobs_dir(state_dir) / _WRITER_LOCK_NAME
    path.parent.mkdir(parents=True, exist_ok=True)
    handle = open(path, "a+", encoding="utf-8")  # noqa: SIM115 — 락 수명 = 프로세스 수명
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
    from trade.application.external_context_features import US_SHADOW_BOOK_SCHEMAS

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
    from trade.observe.market_context.interpretation_brief import (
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
    from trade.observe.market_context.krx_index_history import load_cache
    from trade.shared.market_session import latest_completed_session
    from trade.shared.paths import index_history_cache_path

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
    from trade.learn.measurement.candidate_grade_forward import settle_candidate_grade_forward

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


def _signal_scorecard_settle_loop() -> None:
    """정산은 저지연 축(시세·분석)과 분리된 단일 데몬에서만 돈다(sqlite 쓰기 1일 1회).

    같은 데몬에 후보 등급 forward 정산도 얹되 **try 를 분리**한다 — 한쪽이 실패해도 다른 쪽의
    그날 정산이 통째로 건너뛰어지면 안 된다.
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
        [_python(), "-m", "trade.observe.providers.krx_ohlcv_cache",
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
_EOD_BATCHES: tuple[_EodBatch, ...] = (
    _EOD_COHORT_BATCH,       # 03:00 — 누적 원장 코호트 스냅샷
    _EOD_VERDICT_BATCH,      # 16:00 — forward verdict + 태그 edge(FDR)
    _EOD_REVIEW_BATCH,       # 16:10 — 로컬 LLM 회고(verdict 뒤)
    _DAILY_DIGEST_BATCH,     # 16:20 — 당일 청산 요약
    _EOD_IMPROVEMENT_BATCH,  # 16:40 — improvement loop(자식 프로세스)
)


def _run_eod_verdict_once(now: datetime | None = None) -> bool:
    """S12-a 진입점(이름 유지 — ``dashboard/app.py``·``dashboard/progress_reader.py`` 가 이 이름을
    생산자 근거로 각인한다). 본체는 공용 배치 러너 한 벌이다."""
    return _run_eod_batch_once(_EOD_VERDICT_BATCH, now=now)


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
# 근거(1차 출처 재확인): ``trade.infra.scan_profile_resolver._holiday_downgraded_profile`` 은
# ``INTRADAY_HOT`` 하나만 ``CLOSE_REVIEW`` 로 낮춘다(그 외 profile 은 그대로 반환). legacy scan_mode
# 접기(``trade.observe.scan_profile``)에서 INTRADAY_HOT→"INTRADAY" · CLOSE_REVIEW→"CLOSE" 이므로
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
    from trade.infra.scan_runner import _runner_is_live

    if _runner_is_live(settings) is not None:
        return False
    observe_dir = resolve_observe_dir(settings)
    if _existing_kr_candidate(observe_dir, mode=mode, trading_date=trading_date) is not None:
        return False
    proc = run_without_console(
        [
            _python(), "-m", "trade.infra.scan_runner",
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
# ``<US ledger>/observe/us_intraday_evidence-<date>.jsonl``(us_trade/observe/us_intraday.py) 이며,
# 표본이 쌓이기 전에는 슬롯도 임계도 바꾸지 않는다.
_US_INTRADAY_SLOT_PRIOR: tuple[tuple[int, int], ...] = ((10, 0), (11, 30), (14, 0))
# 슬롯 하한 09:45 = 관측 커널의 최소 완료봉 15개(us_trade/observe/us_intraday.py:24 · 09:30 시가봉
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
    try:
        raw = read_json_or_none(path)
        parsed = parse_candidate_file(raw)
    except (OSError, ValueError, TypeError, CandidateSchemaError):
        return False
    return (
        parsed.market == "US"
        and parsed.scan_mode == mode
        and parsed.trading_date == trading_date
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
        parsed = parse_candidate_file(read_json_or_none(candidate_path))
        if parsed.market != "US":
            return False
        policy = WatchlistPolicy()
        trading_date = parsed.trading_date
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
    """PRE/REGULAR/AFTER 스캔 + US 관심종목 정책 정리를 슬롯별 1회 수행한다.

    U-D 이후 INTRADAY 는 하루 N슬롯이라 **산출 파일 유효성만으로는 게이트가 될 수 없다**:
    ``US_INTRADAY_<date>.json`` 은 20:00 ET 까지 유효해서(us_candidate_writer.us_expires_at)
    10:00 산출 하나가 그날 남은 슬롯을 전부 막는다. 그래서 INTRADAY 만 **슬롯 마커**를 추가로
    보고, PRE/CLOSE 는 하루 1회 국면이라 옛 게이트(산출 유효성)를 그대로 둔다.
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
        if not curation_marker.is_file() and _update_us_watchlist_from_scan(
            artifact, state_root,
        ):
            curation_marker.touch()
        if not marker.is_file():
            marker.touch()
        return False
    # 슬롯이 실제로 새 단면을 얻었는지 판정하기 위한 사전 상태. ``.us_scan.lock`` 을 다른 스캔이
    # 잡고 있으면 러너는 아무것도 쓰지 않고 exit 0 을 내는데(us_scan_runner:119-122), 그때
    # "유효한 옛 파일 + returncode 0" 을 성공으로 읽으면 슬롯이 조용히 소진된다. mtime 이 아니라
    # 바이트 다이제스트로 보는 이유: 새 스캔은 run_id·created_at_utc 가 반드시 달라 내용이 바뀌고,
    # 반대로 lock skip 은 파일을 건드리지 않는다 — 시계 해상도에 의존하지 않는 판정이다.
    before_digest = _artifact_digest(artifact)
    command = [_python(), "-m", "us_trade.infra.us_scan_runner"]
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
        curation_marker.touch()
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
            _python(), "-m", "us_trade.observe.providers.sec_facts_store",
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


def _us_core_screen_loop() -> None:
    """느린 공개 벌크(SEC 6천 콜)는 저지연 축(시세·분석)과 분리된 단일 데몬에서만 돈다."""
    while True:
        try:
            _run_us_sec_facts_bulk_once()
            _run_us_core_screen_once()
        except Exception as exc:
            print(f"US core screen slot failed: {exc!r}", file=sys.stderr)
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
    from trade.application.regime_plan_runner import run_regime_plan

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


def main() -> int:
    configure_utf8_stdio()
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
    _start_eod_batches()  # S12-a/a2 EOD 배치 5종(cohort·verdict·review·digest·improvement) 단일 데몬
    _start_kr_research_scan()  # runner OFF일 때도 거래일 슬롯별 KR 연구 스캔(휴장일 skip · 주문 0)
    _start_us_auto_scan()  # 미장 PRE/AFTER 슬롯별 전 유니버스 스캔(주문 경로 없음)
    _start_us_core_screen()  # US-1 SEC 재무 전량 스윕 → 미장 횡단면 스크린(하루 1회 · 주문 0)
    _start_regime_plan()  # DK-17 국면 배치 플랜(기영속 파일만 조립 · ADVISORY_ONLY · 주문 0)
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
