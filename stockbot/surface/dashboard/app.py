"""대시보드 — 관측(read) + 운영자 조작(control) 표면. 주문 능력은 구조적으로 0.

조작 레이어 B(owner 승인 2026-07-19)로 "표시 전용" 정책이 "표시 + 운영자 컨트롤"로 확장됐다.
단, **주문 경계는 불변**: buy/sell/cancel 경로·KIS 키·order-path import 는 여전히 없다
(tests/unit/test_process_boundary.py 가 기계 강제). 조작은 파일 경계 + 공식 런처 위임으로만 나간다:
  - kill / entry-pause = 운영자 상태 파일 직접 write(kill_switch.json·entry_pause.json —
    러너가 매 틱 fail-safe 재읽기·order_loop 도크스트링의 "dashboard 가 flip" 설계 그대로).
  - manual_exit = control_requests/ 요청 마커(write_request) — 집행 권위·검증은 러너 소관.
  - 자동매매 ON/OFF(``POST /api/control/bot``, owner 2026-08-03 "앱에서 on 누르면 그제서야
    자동매매 시작") = 진입 스위치 + **러너 프로세스 수명**. 수명 조작은 공식 런처
    (``scripts/restart_bot.py start`` / ``stop trade_runner``) 위임 2곳뿐이고, 러너 모듈을 직접
    spawn 하거나 시그널을 보내지 않는다 — PID 원장·중복 spawn 거부·즉사 감지·graceful 종료는
    전부 그 런처가 소유한다. env 파일 값은 읽지 않는다(런처가 자기 기본값을 쓴다).
  - 로컬 원장 write(주문 무관): 수동 보유 평단(manual_positions.json) · 토스 수동 포지션 주석
    (external_position_annotations.json — 2026-08-01 curses Desk 은퇴로 `[M]` 입력이 여기로 이관) ·
    watchlist/analysis 요청 마커. 전부 파일 하나만 쓰고 브로커·KIS 를 부르지 않는다.
  - 포트폴리오 편입/재목표/제거(``POST /api/portfolio/jobs``, KP-3b) = portfolio_admission_jobs/
    **요청 마커만**. 목표 원장(portfolio_targets.json·portfolio_events.jsonl)은 여기서 쓰지 않는다 —
    원장 writer 는 워커(scripts/ops/stock_analysis_worker.py) 하나여서 read-modify-write 의
    revision 가드가 2-writer TOCTOU 로 뚫리지 않는다. 목표는 계획이지 주문이 아니다(집행 = KP-3d).
kill OFF(위험 증가 방향)는 서버가 reason 을 요구하고 UI 는 2단 확인을 강제한다. 매매 GET
라우트에는 여전히 POST 405(쓰기 라우트 부재로 강제·테스트 확인).

Data flow (S6-B1): SurfaceReader reads ONE surface snapshot (surface_snapshot.v1, produced by
trade.infra.surface_export) directly — the loop dashboard.json dependency and the candidate glob
were retired. When the bot is OFF the last exported snapshot still renders (통점 e); when nothing
has been exported the API serves an honest offline state (blank_reason), and a corrupt/wrong-schema
snapshot is surfaced as broken (error) rather than fabricated numbers. Measurement panels keep their
own sources (ShadowReader / ShadowPerfReader / ImprovementReader / ObservationReader).

Design note (deviation from the PHASES.md sketch, justified): the sketch lists six route
modules under dashboard/routes/. Because this is a pure consumer each handler is a single
reader call + JSONResponse, so splitting into six files would be over-abstraction (principle
D). All GET routes live here. CSS is inlined in the template, so there is no dashboard/static/
and no StaticFiles/aiofiles dependency.
"""
from __future__ import annotations

import hashlib
import hmac
import json
import math
import os
import re
import secrets
import time
from datetime import UTC, date, datetime
from decimal import Decimal, InvalidOperation
from pathlib import Path

from fastapi import FastAPI, Header, Request
from fastapi.middleware.cors import CORSMiddleware
from fastapi.responses import HTMLResponse, JSONResponse

from stockbot.analysis.analyze_symbol import (
    build_full_analysis_view,
    build_quick_analysis_view,
)
from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJobError,
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    submit_analyze_symbol,  # keyless PENDING 마커 write(자격증명 워커가 처리 — 대시보드는 KIS 무접촉)
)
from stockbot.analysis.broker_report_intake import (
    MAX_UPLOAD_BYTES,  # 업로드 상한 SSOT(화면 안내 문구도 같은 값을 쓴다)
    BrokerReportIntakeError,  # 크기·형식·파일명 위반 = 400(사유 원문 그대로)
    save_inbox_upload,  # 인박스에 PDF 만 저장 — 파싱·요약은 워커 소관(네트워크 0)
)
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_decision_packet import (
    build_company_decision_packet,
    persist_company_decision_packet,
)
from stockbot.analysis.company_research_advisor import (
    CompanyResearchAdviceUnavailable,
    generate_company_research_advice,
)
from stockbot.analysis.desk_methodology import (
    build_desk_methodology,  # 계층 상수 판독 — 무거운 import 는 이 함수 안에서 lazy
)
from stockbot.analysis.desk_trader_advisor import (
    TraderAdviceUnavailable,
    generate_trader_advice,
)
from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobError,  # 요청 계약 위반 = 400(사유 원문 그대로)
    ScenarioEvaluationJobStore,  # 같은 identity 재요청 판정(멱등) — 판독만
    submit_scenario_evaluation,  # PENDING 마커 write(matcher 실행은 워커 슬롯 소관 · 네트워크 0)
)
from stockbot.analysis.knowledge_base import (
    knowledge_summary,  # KN-2 지식 현황(read-only · 축적 시계열은 KN-3 이 소비)
)
from stockbot.analysis.position_advisor import (
    PositionAdviceUnavailable,  # 조언 생성 실패는 사유와 함께 502(빈 조언 위장 금지)
    generate_position_advice,  # 로컬 LLM 조언 producer(ADVISORY_ONLY·주문 무접촉)
    position_capital_receipt,
)
from stockbot.analysis.quote_poll import (
    quotes_snapshot,  # QL 시세 판독(워커 산출 직독 · 대시보드는 KIS 무접촉)
    stale_after_sec,  # QL 폴 종류별 freshness SSOT
    write_watch_marker,  # "보는 중" 마커 write(파일 하나 · 네트워크 0)
)
from stockbot.analysis.review_external_position import (
    review_manual_position,  # 대응 판정 코어(Toss lane 과 동일 결정표 — 사본 없음)
)
from stockbot.analysis.strategy_proposal_store import (
    StrategyProposalStoreError,  # 없는 제안·어휘 위반·사유 누락 = 400(사유 원문 그대로)
    apply_decision,  # owner 채택/기각 기록(제안 파일 status 만 — 카탈로그 무접촉)
    proposals_snapshot,  # 전략 제안 목록 투영(read-only)
)
from stockbot.analysis.thesis_draft import (
    ThesisDraftUnavailable,  # 초안 실패는 사유와 함께 502(빈 초안 위장 0)
    generate_thesis_draft,  # QP 편입 논지·무효화 초안(제안 · 자동 제출 경로 없음)
)
from stockbot.analysis.trade_plan_review import (
    SCHEMA_VERSION as PLAN_REVIEW_SCHEMA_VERSION,  # 실패 폴백도 같은 계약 이름으로 낸다
)
from stockbot.analysis.trade_plan_review import (
    build_plan_review,  # 체결×당시 계획 근거 exact 조인(판독 전용 — 쓰기·네트워크 0)
)
from stockbot.learning.measurement.data_completeness import (
    SCHEMA_VERSION as DATA_COMPLETENESS_SCHEMA,  # 실패 폴백도 같은 계약 이름으로 낸다
)
from stockbot.learning.measurement.data_completeness import (
    calendar_latest_completed_session,  # 리포트 자체의 stale 판정(표면 재계산 아님 — 달력 조회)
)
from stockbot.market_data.bars.live_chart_bars import project_live_series_freshness
from stockbot.portfolio.manual_positions import ManualPosition, ManualPositionStore
from stockbot.portfolio.portfolio_admission_jobs import (
    PortfolioAdmissionJobError,  # 요청 계약 위반 = 400(원장 계약 위반은 worker 가 FAILED 로 기록)
    submit_portfolio_admission,  # KP-3b 편입/재목표/제거 요청 마커 write(원장 무접촉 — worker 단일 writer)
)
from stockbot.portfolio.toss_account_ledger import (
    apply_live_quotes_to_lane,
    build_order_history_view,
    load_toss_orders,
    summarize_pnl_windows,
)
from stockbot.portfolio.us_portfolio import (
    UsExitThesis,
    UsPortfolioError,
    submit_us_portfolio_job,
    us_portfolio_state,
)
from stockbot.shared.contracts.chart_series import ChartSeriesContractError
from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError
from stockbot.shared.contracts.operator_control import kill_active_from_state
from stockbot.shared.contracts.portfolio_ledger import (
    ExitThesis,  # KP-5a 편입 계획 계약(목표가·도달 행동·무효화 조건·논지) — 검증은 계약이 소유
    PortfolioLedgerError,  # 계획 계약 위반 = 400(사유 원문 그대로)
)
from stockbot.shared.contracts.us_core_book import (
    load_us_core_status,  # 미장 CORE 레인 리밸런스 영수증(판독 전용 — never raises)
)
from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_MONITOR,
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
)
from stockbot.shared.paths import (
    DATA_INBOX_DIR,
    DATA_KNOWLEDGE_DIR,
    DATA_LEARNING_DIR,
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    candidates_dir,
    company_research_advice_path,
    control_requests_dir,
    data_completeness_dir,
    desk_surface_snapshot_path,
    display_extended_chart_path,
    entry_pause_path,
    eod_review_dir,
    equity_curve_path,
    external_broker_snapshot_path,
    holding_events_path,
    improvement_dir,
    index_history_cache_path,
    live_chart_bars_path,
    manual_positions_path,
    regime_plan_dir,
    resolve_inbox_dir,
    resolve_knowledge_dir,
    resolve_learning_dir,
    resolve_observe_dir,
    scenario_queue_path,
    toss_refresh_requests_dir,
    verdict_reports_dir,
    watchlist_requests_dir,
    weekly_review_dir,
)
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)
from stockbot.shared.utils.time_utils import parse_iso_or_none
from stockbot.surface.dashboard.account_reader import build_account_by_market
from stockbot.surface.dashboard.auto_desk_reader import AutoDeskReader
from stockbot.surface.dashboard.broker_report_reader import BrokerReportReader
from stockbot.surface.dashboard.candidate_grade_forward_reader import CandidateGradeForwardReader
from stockbot.surface.dashboard.cohort_reader import CohortReader
from stockbot.surface.dashboard.core_screen_reader import CoreScreenReader
from stockbot.surface.dashboard.direction_grade_reader import DirectionGradeReader
from stockbot.surface.dashboard.eod_review_reader import EodReviewReader
from stockbot.surface.dashboard.improvement_reader import ImprovementReader
from stockbot.surface.dashboard.market_map_reader import MarketMapReader
from stockbot.surface.dashboard.observation_reader import ObservationReader
from stockbot.surface.dashboard.ops_reader import OpsReader
from stockbot.surface.dashboard.plan_reader import PlanReader
from stockbot.surface.dashboard.portfolio_reader import PortfolioReader
from stockbot.surface.dashboard.position_narrative_reader import PositionNarrativeReader
from stockbot.surface.dashboard.progress_reader import ProgressReader
from stockbot.surface.dashboard.regime_plan_reader import RegimePlanReader
from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader
from stockbot.surface.dashboard.shadow_reader import ShadowReader
from stockbot.surface.dashboard.stock_chart_reader import StockChartReader
from stockbot.surface.dashboard.surface_reader import (
    SurfaceReader,
    watchlist_action_state_max_length,
    watchlist_action_state_options,
    watchlist_classification_max_length,
    watchlist_classification_options,
)
from stockbot.surface.dashboard.thesis_prefill import load_analysis_view, thesis_prefill
from stockbot.surface.dashboard.ticker_names import TickerNameResolver
from stockbot.surface.dashboard.universe_reader import UniverseReader
from stockbot.surface.dashboard.us_core_screen_reader import (
    DEFAULT_US_LEARNING_DIR,
    DEFAULT_US_OBSERVE_DIR,
    UsCoreScreenReader,
)
from stockbot.surface.dashboard.us_entry_deny_reader import UsEntryDenyReader
from stockbot.surface.dashboard.us_observe_reader import DEFAULT_US_CANDIDATES_DIR, UsObserveReader
from stockbot.surface.dashboard.us_shadow_perf_reader import (
    DEFAULT_US_LEDGER_DIR,
    DEFAULT_US_STATE_DIR,
    UsShadowPerfReader,
)
from stockbot.surface.operator_commands import (
    submit_external_position_annotation,  # MANUAL_EXTERNAL 주석 producer(keyless·브로커 무접촉)
)
from stockbot.surface.surface_export import (
    _SURFACE_SECTION_KEYS,  # 섹션 화이트리스트 SSOT(생산자 목록 — 여기서 재선언하면 드리프트)
    COMPANY_ANALYSIS_BODY_DELIVERY,
    attach_external_position_reviews,
    build_briefing_surface_projection,
    build_desk_surface_projection,
    build_external_positions_lane,
)
from stockbot.surface.surface_requests import (
    write_request,  # 파일 경계 프리미티브(경계 허용 — discord 동형)
)

DEFAULT_PORT = 9101  # env DASHBOARD_PORT overrides (V2 used 9000; avoid that clash)
# All persisted dirs resolve via stockbot.shared.paths (D5 SSOT — data/ 4계층); env overrides below.
# reject_tracker verdict runner writes forward-measurement reports here (gitignored).
DEFAULT_VERDICT_DIR = str(verdict_reports_dir())
# candidate files — kept ONLY as the ticker-name cache anchor now (the scan candidate glob was
# retired: candidates come from the surface snapshot's candidates section).
DEFAULT_CANDIDATES_DIR = str(candidates_dir())
# improvement_loop writes promotion records here (calibration evidence).
DEFAULT_IMPROVEMENT_DIR = str(improvement_dir())
# S12-a2: 워커 EOD 배치가 쓰는 장마감 회고 브리핑(로컬 LLM · 표시 전용).
DEFAULT_EOD_REVIEW_DIR = str(eod_review_dir())
# KP-4.2: 러너(_record_equity_once)가 쌓는 일별 시가평가 자본곡선 원장. 개별 env 키는 만들지 않는다
# (경로 SSOT = stockbot.shared.paths — 계층 루트 DATA_LEARNING_DIR 만 override 대상). 주입 인자는
# 테스트 격리용이다(리포 실파일을 읽지 않게).
DEFAULT_EQUITY_CURVE_PATH = str(equity_curve_path(mode="counterfactual"))
# S6-B1: the trade runner's ONE surface export (surface_snapshot.v1). The dashboard reads THIS file
# directly (no loop dashboard.json, no candidate glob) so panels render even when the bot is OFF.
DEFAULT_SURFACE_SNAPSHOT = "data/observe/surface_snapshot.json"
# 데스크 웹 UI 정본 — `/` 와 `/desk` 가 같은 셸을 서빙한다(구 index.html 은 대표님 승인
# 2026-08-16 으로 은퇴·컷오버 완료). /api/surface 단일 스냅샷을 읽어 렌더(무네트워크·조회 전용).
_DESK_TEMPLATE = Path(__file__).parent / "templates" / "desk.html"
_DEV_TEMPLATE = Path(__file__).parent / "templates" / "dev.html"
_PROGRESS_TEMPLATE = Path(__file__).parent / "templates" / "progress.html"
_ATLAS_TEMPLATE = Path(__file__).parent / "templates" / "atlas.html"
# 계획 페이지(대표님 2026-09-15) — 큰 계획→세부→완성 목표→현재 위치. 내용 SSOT 는 PLAN.md·
# aibrain/state/STATUS.md·CHANGELOG.md 세 파일이고 화면은 /api/plan(plan_reader) 만 읽는다.
_PLAN_TEMPLATE = Path(__file__).parent / "templates" / "stockbotplan.html"
# 데스크 v2(ARCHITECTURE §2-c) — Svelte+deck.gl 단일 HTML 번들. 소스 = dashboard/v2/, 빌드 산출물이
# 이 파일이다(`pnpm build`). 다른 템플릿과 같은 방식(정적 파일 서버 없이 HTMLResponse)으로 서빙한다.
_V2_TEMPLATE = Path(__file__).parent / "templates" / "v2_desk.html"
# V108 통합 후보 — 정본 /desk 를 건드리지 않고 실제 API 계약 위에서 새 UI를 병행 검증한다.
_V108_TEMPLATE = Path(__file__).parent / "templates" / "desk_v108_live.html"
# 수동 보유 판정이 쓰는 로컬 시세의 신선도 경계(초). 소스가 일봉/분석 스냅샷이라 장중 15분을 넘으면
# "지금 값"으로 볼 수 없다 — 임계를 넘겨도 값을 숨기지 않고 stale 사실과 나이를 함께 반환한다.
MANUAL_PRICE_STALE_AFTER_SECONDS = 900

# ── W13 §3: surface 섹션 분할(전량 전송 폐지) ────────────────────────────────────────
# 실측(2026-09-06): ``/api/desk/surface`` = 14,319,753 B 를 **15초마다** 전 화면이 폴링했다. 상위
# 5섹션(company_analysis 5.06MB · stock_ownership_radar 3.23MB · analysis_jobs 1.27MB ·
# candidates 1.12MB · external_context_features 1.01MB)이 전체의 78%인데, 자동매매 화면이 실제로
# 읽는 섹션 합은 0.43MB 다. 그래서 화면이 자기 섹션만 요청할 수 있게 한다.
#
# 화이트리스트 = 생산자 목록(``_SURFACE_SECTION_KEYS``) 하나이고 이 파일이 재선언하지 않는다.
#: 섹션 요청과 무관하게 **항상** 실리는 메타·상태 키. 상태바(renderStatus)·신선도 배지·연결 판정이
#: 매 폴링마다 읽으므로 여기서 빠지면 모든 화면이 "미확인"으로 떨어진다(합 ≈ 4.4KB).
_SURFACE_ALWAYS_KEYS = (
    "schema_version", "generated_at_utc", "source_as_of", "snapshot_id", "producer_revision",
    "data_status", "data_freshness", "section_health", "producer_roots", "system",
)
#: 화면별 필요 섹션(서버가 소유하는 계약 — 클라이언트가 자기 목록을 따로 적으면 서버가 섹션을
#: 옮길 때 화면이 조용히 빈칸이 된다). 근거 = desk.html 렌더 함수→카드 호출 그래프 **실주사**
#: (tests/unit/test_desk_auto_screen.py::test_every_screen_requests_the_sections_its_renderers
#: _actually_read 가 같은 주사를 돌려 드리프트를 red 로 잡는다). 키는 W13 §1 의 8화면 + 서브 화면
#: 별칭이고, 서브 화면이 없는 키는 소속 레일 칸 계약으로 되물림된다(desk.html ``viewSections``).
SCREEN_SECTIONS: dict[str, tuple[str, ...]] = {
    "brief": (
        "benchmark_race", "briefing_session", "candidates", "company_analysis", "customs_trade",
        "external_context_features", "external_position_consensus", "intake_funnel",
        "interpretation", "kr_earnings", "kr_index_live", "kr_macro_calendar", "kr_market_news",
        "kr_night_live", "linked_ideas", "macro_kr", "macro_release_analysis", "market_briefs",
        "market_flow_analysis", "market_flows", "market_sentiment", "open_gap_forecast",
        "public_figure_posts", "sector_flow", "sector_rs", "stock_ownership_radar",
        "tokenized_markets", "us_market", "watchlist", "watchlist_disclosures", "watchlist_news",
    ),
    # 자동매매 화면은 표면 스냅샷을 **읽지 않는다** — 8블록 전부를 ``/api/auto`` 조립기가 소유하고
    # (W13 C2) 상태바가 쓰는 메타 키는 ``_SURFACE_ALWAYS_KEYS`` 로 항상 실린다. 안 읽는 섹션을
    # 계약에 남기면 화면을 열 때마다 그만큼을 전송한다(실측 auto = 413KB → 메타 4.4KB).
    "auto": (),
    "scan": (
        "candidates", "intake_funnel", "watchlist", "watchlist_news", "watchlist_disclosures",
        "us_market",
    ),
    # 검색식·태그 서브 화면(scan 칸 소유) — 후보 파일의 검색식 어휘·태그 registry 만 읽는다.
    "screener": ("candidates",),
    "portfolio": (
        "positions", "performance", "scenarios", "auto", "watchlist", "company_analysis",
        "us_market",
    ),
    "search": (
        "company_analysis", "analysis_jobs", "scenario_evaluation_jobs", "chart_series",
        "candidates", "watchlist", "instrument_workspaces", "trading_scenario_views",
    ),
    "account": ("positions", "performance", "kr_night_live"),
    "system": ("source_health", "market_flows", "command_receipts"),
    # 지도·자료실 칸 = 지식 회로 + 학습 + 자료실. 학습 화면이 발행 신호 스코어카드를 소유한다
    # (브리핑에서 옮겨 온 자리 — 측정 축은 한 화면에 모은다).
    "brain": ("experiments", "explanations", "signal_scorecard"),
    # 서브 화면 별칭(레일 칸이 아니라 화면 이름으로 요청될 수 있는 자리).
    "watch": ("watchlist", "watchlist_news", "watchlist_disclosures", "scenarios", "auto"),
    "library": (),
}
#: 섹션 파라미터가 붙은 응답에만 실리는 투영 라벨(미지정 응답은 **byte 동일** 하위호환).
SURFACE_SECTION_PROJECTION = "DESK_SURFACE_SECTIONS_V1"

#: ``/api/ops`` 서버 캐시 TTL(초). 근거 = 실측 응답 0.88~2.14s(전수 프로세스 스캔) · 화면 폴링
#: 주기 30s. 프로세스 생사는 초 단위로 바뀌지 않으므로 5초 재사용은 정직성을 해치지 않고,
#: 조작 직후에는 캐시를 명시적으로 버린다(:func:`create_app` 안의 무효화 지점).
_OPS_TTL_SECONDS = 5.0


def _parse_surface_sections(raw: str) -> tuple[list[str], list[str]]:
    """``?sections=a,b`` → (요청 섹션, 미지 키). 빈 토큰은 버리고 중복은 1회만 남긴다."""
    requested: list[str] = []
    unknown: list[str] = []
    for token in raw.split(","):
        name = token.strip()
        if not name or name in requested or name in unknown:
            continue
        if name in _SURFACE_SECTION_KEYS:
            requested.append(name)
        else:
            unknown.append(name)
    return requested, unknown


def project_surface_sections(payload: dict, sections: list[str]) -> dict:
    """요청 섹션 + 항상 키만 남긴 투영.

    빠진 섹션을 **이름으로** 함께 낸다(``sections_omitted``) — 클라이언트가 "요청 안 한 섹션"과
    "생산자에 없는 섹션"을 구분하지 못하면 화면이 조용한 빈칸을 만든다(§3-O 조용한 폴백 금지).
    """
    kept = {key: payload[key] for key in _SURFACE_ALWAYS_KEYS if key in payload}
    for name in sections:
        if name in payload:
            kept[name] = payload[name]
    kept["projection"] = SURFACE_SECTION_PROJECTION
    kept["sections_requested"] = list(sections)
    kept["sections_included"] = [name for name in sections if name in payload]
    kept["sections_omitted"] = [
        name for name in _SURFACE_SECTION_KEYS
        if name in payload and name not in kept
    ]
    return kept

# ── 자동매매 토글이 쓰는 러너 수명 위임 상수(owner 2026-08-03) ─────────────────────
# 대시보드는 러너를 직접 spawn/kill 하지 않는다. 수명 소유자는 공식 런처 하나뿐이고, 여기서는
# 그 런처의 두 argv 만 부른다(기계 강제 = tests/unit/test_process_boundary.py::
# test_dashboard_controls_the_runner_only_through_the_official_launcher).
# Windows/macOS/Linux 공통 SSOT = scripts/restart_bot.py (구 .sh 는 macOS 호환 래퍼로 유지).
_BOT_LAUNCHER = "scripts/restart_bot.py"
_BOT_RUNNER_DAEMON = "trade_runner"  # 데몬 이름 — stop 은 이 하나만(discord 표면 무접촉)
# 정적 가드가 List 리터럴을 스캔한다 — sys.executable 자리 표시는 런타임에 교체한다.
_BOT_LAUNCHER_START = ["python", _BOT_LAUNCHER, "start"]
_BOT_LAUNCHER_STOP = ["python", _BOT_LAUNCHER, "stop", _BOT_RUNNER_DAEMON]
# 데스크 백엔드(대시보드+분석 워커) 재기동 런처 — ``stock_desk.py --restart``: staleness 무관
# 안전 신원 식별 후 교체(env/설정 변경 반영용). 러너 무접촉(수명 = 자동매매 ON/OFF 토글 소유).
_DESK_RESTART_LAUNCHER = ["python", "scripts/ops/stock_desk.py", "--restart"]
# 자동매매 토글 감사 원장 + 위임 프로세스의 출력(append-only·data/observe 계층 SSOT).
_BOT_CONTROL_LOG_NAME = "desk_bot_control.log"


def _resolved_bot_launcher_argv(template: list[str]) -> list[str]:
    """Replace the leading ``python`` token with the repo venv interpreter."""
    from stockbot.shared.utils.process_probe import repo_python

    root = Path(__file__).resolve().parents[3]
    py = repo_python(root)
    if not template:
        return template
    return [py, *template[1:]]


def _decimal_or_none(value: object) -> Decimal | None:
    """Return a finite positive price as Decimal, or None for anything not usable as a price.

    Snapshot prices arrive as JSON numbers; ``Decimal(str(...))`` keeps the shortest round-trip
    text instead of the binary-float tail. bool is rejected explicitly (``isinstance(True, int)``).
    """
    if isinstance(value, bool) or value is None:
        return None
    if not isinstance(value, (int, float, str)):
        return None
    try:
        parsed = Decimal(str(value).strip())
    except InvalidOperation:
        return None
    return parsed if parsed.is_finite() and parsed > 0 else None


def _chart_revision_bars(store: ChartSeriesStore, bar_set_id: object) -> list[dict] | None:
    """pin 된 revision 의 봉 목록(스냅샷 인덱스 행 → 정본 직독). 판독 실패/부재 = ``None``.

    표시 폴백 한 축이라 실패를 전파하지 않는다 — 여기서 raise 하면 가격 한 줄 때문에 보유 화면
    전체가 죽는다. 대신 값을 지어내지도 않는다(``None`` → 다음 순위 폴백이 사유와 함께 답한다).
    """
    if not isinstance(bar_set_id, str) or not bar_set_id:
        return None
    try:
        series = store.load_by_id(bar_set_id)
    except (ChartSeriesContractError, OSError, ValueError):
        return None
    if series is None:
        return None
    return [bar.to_dict() for bar in series.bars]


def resolve_local_price(
    snapshot: dict,
    symbol: str,
    *,
    market: str = "KR",
    quote_snapshot: dict | None = None,
    now: datetime | None = None,
    stale_after_seconds: int = MANUAL_PRICE_STALE_AFTER_SECONDS,
    chart_store: ChartSeriesStore | None = None,
) -> dict:
    """Last locally known price for *symbol* — snapshot files only (the dashboard has no KIS key).

    Order: a valid fresh ``quote_poll`` row (including US PRE/REGULAR/AFTER), or an explicit
    ``NXT_REFERENCE`` receipt that says no NXT trade; then the analysis ``market_snapshot`` and
    pinned ``ChartSeries`` last close.  Other stale quotes remain the final fallback instead of
    hiding the last known value.  Every source carries its own as-of receipt.

    S13-2(2026-09-05): ``chart_series`` 섹션은 이제 봉 본문 없는 **신원 인덱스**다. 봉이 실린 행
    (구 스냅샷·테스트 fixture)은 그대로 쓰고, 인덱스 행이면 ``chart_store`` 로 그 **정확히 같은
    revision**(``bar_set_id``)을 직독한다 — 값의 출처와 as-of 가 종전과 동일하다. store 가 없거나
    그 revision 이 사라졌으면 이 폴백만 건너뛴다(다음 순위 = 낡은 quote·honest blank).
    """
    now = now or datetime.now(UTC)
    normalized_market = market.strip().upper()
    normalized_symbol = symbol.strip().upper()
    quote_candidate: dict | None = None
    quotes = quote_snapshot.get("quotes") if isinstance(quote_snapshot, dict) else None
    row = (
        quotes.get(f"{normalized_market}_{normalized_symbol}")
        if isinstance(quotes, dict) else None
    )
    if isinstance(row, dict) and row.get("valid") is True:
        quote_price = _decimal_or_none(row.get("price"))
        if quote_price is not None:
            status = str(row.get("status") or "UNKNOWN").upper()
            # ``quotes_snapshot`` owns session-aware freshness.  A verified NXT_CLOSE is not a
            # live tick but is still the newest valid decision reference after 20:00; forcing every
            # non-LIVE status stale here made the older CompanyAnalysis close win instead.
            stale = bool(row.get("stale"))
            quote_candidate = {
                "value": str(quote_price),
                "as_of": row.get("asof_utc"),
                "source": f"quote_poll.{row.get('source') or 'unknown'}",
                "stale": stale,
                "age_seconds": row.get("age_sec"),
                "stale_after_seconds": stale_after_sec(row.get("poll_source")),
                "session": row.get("session"),
                "expected_session": row.get("expected_session"),
                "status": status,
                "currency": row.get("currency"),
                "regular_close": row.get("regular_close"),
                "session_change_pct": row.get("session_change_pct"),
                "session_prices": row.get("session_prices"),
                "session_observed_at": row.get("session_observed_at"),
                "blank_reason": (
                    None if not stale
                    else f"{status} 참고값 — 현재 세션 체결가로 간주하지 않습니다."
                ),
            }
            if not stale or str(row.get("session") or "").upper() == "NXT_REFERENCE":
                return quote_candidate
    for item in _snapshot_items(snapshot, "company_analysis"):
        if not _symbol_matches(item, symbol, market):
            continue
        for tab in ("quick", "full"):
            view = item.get(tab)
            market_snapshot = view.get("market_snapshot") if isinstance(view, dict) else None
            if not isinstance(market_snapshot, dict):
                continue
            price = _decimal_or_none(market_snapshot.get("price"))
            if price is not None:
                return _price_payload(
                    price, market_snapshot.get("price_as_of"),
                    f"company_analysis.{tab}.market_snapshot", now, stale_after_seconds,
                )
    for item in _snapshot_items(snapshot, "chart_series"):
        if not _symbol_matches(item, symbol, market):
            continue
        bars = item.get("bars")
        if not isinstance(bars, list) and chart_store is not None:
            bars = _chart_revision_bars(chart_store, item.get("bar_set_id"))
        last = bars[-1] if isinstance(bars, list) and bars and isinstance(bars[-1], dict) else None
        price = _decimal_or_none(last.get("close")) if last else None
        if price is not None:
            return _price_payload(
                price, item.get("as_of"), "chart_series.last_close", now, stale_after_seconds,
            )
    if quote_candidate is not None:
        return quote_candidate
    return {
        "value": None, "as_of": None, "source": None, "stale": True,
        "age_seconds": None, "stale_after_seconds": stale_after_seconds,
        "blank_reason": _price_blank_reason(snapshot, symbol),
    }


def _analysis_technicals(snapshot: dict, symbol: str, market: str = "KR") -> dict | None:
    """저장된 종목 분석의 technicals(ATR·RSI·이평·지지/저항·매물대) — 제안 엔진 입력.

    ``full`` 탭이 SSOT 이고 ``quick`` 은 technicals 를 갖지 않지만, 구/부분 스냅샷을 위해 둘 다
    본다.  구 저장 분석은 신규 필드가 ``None`` 이라 그만큼만 후보에서 빠진다(지어내지 않음)."""
    for item in _snapshot_items(snapshot, "company_analysis"):
        if not _symbol_matches(item, symbol, market):
            continue
        for tab in ("full", "quick"):
            view = item.get(tab)
            technicals = view.get("technicals") if isinstance(view, dict) else None
            if isinstance(technicals, dict):
                return technicals
    return None


def _analysis_full_view(
    snapshot: dict, store: CompanyAnalysisStore, symbol: str, market: str = "KR",
) -> dict | None:
    """저장된 종목 분석의 **full 탭 전체**(재무·수급·공매도·컨센서스·뉴스·파생지표).

    ``_analysis_technicals`` 가 제안 엔진용 한 섹션만 뽑는 것과 달리, LLM 조언의 사실 시트는
    리포트 전량을 그대로 입력으로 받는다.

    S13-3(2026-09-05): 표면 스냅샷의 ``company_analysis`` 항목이 **요약행**이 됐다(목록·가격·
    레벨·뉴스). 그 체제는 섹션이 스스로 :data:`COMPANY_ANALYSIS_BODY_DELIVERY` 로 선언하고, 그때만
    본문을 CompanyAnalysis 정본 store 에서 읽는다 — 투영 함수(:func:`build_full_analysis_view`)가
    producer 와 **같은 SSOT** 라 반환 형상은 종전과 동일하고 나이만 export 주기만큼 더 최신이다.
    전량 섹션이 오는 구 스냅샷은 종전 경로 그대로다(형상·나이 무변경).

    미보유 = ``None``(없는 섹션을 만들어 채우지 않는다) · 판독 실패는 호출부로 raise 한다."""
    section = snapshot.get("company_analysis") if isinstance(snapshot, dict) else None
    section = section if isinstance(section, dict) else {}
    if str(section.get("body_delivery") or "") != COMPANY_ANALYSIS_BODY_DELIVERY:
        for item in _snapshot_items(snapshot, "company_analysis"):
            if not _symbol_matches(item, symbol, market):
                continue
            view = item.get("full")
            if isinstance(view, dict):
                return view
        return None
    analysis = store.load(market, symbol)
    return build_full_analysis_view(analysis).to_dict() if analysis is not None else None


def _company_research_context(
    snapshot: dict,
    symbol: str,
    market: str,
    *,
    quote_snapshot: dict | None = None,
    price_receipt: dict | None = None,
    identity_override: dict | None = None,
    fallback_price_receipt: dict | None = None,
) -> dict:
    """One-company cross-section/market facts shared with the independent research advisor.

    CompanyAnalysis remains the immutable company SSOT.  This additive block carries only current
    surface context that legitimately changes without re-analysing the company; absent sections stay
    absent instead of being inferred from the ticker shape or another market.
    """
    company_context = None
    full_view = None
    for item in _snapshot_items(snapshot, "company_analysis"):
        if _symbol_matches(item, symbol, market):
            value = item.get("context")
            company_context = value if isinstance(value, dict) else None
            value = item.get("full")
            full_view = value if isinstance(value, dict) else None
            break
    identity = identity_override or (
        full_view.get("identity") if isinstance(full_view, dict) else None
    )
    identity = identity if isinstance(identity, dict) else {}
    normalized_market = market.upper()
    receipt = price_receipt or resolve_local_price(
        snapshot, symbol, market=normalized_market, quote_snapshot=quote_snapshot,
    )
    if receipt.get("value") is None and isinstance(fallback_price_receipt, dict):
        receipt = fallback_price_receipt
    subject_sector = str(identity.get("sector") or "").strip()
    forbidden_sector_labels: set[str] = set()
    subject_contract = {
        "symbol": str(identity.get("symbol") or symbol).strip().upper(),
        "name": identity.get("name"),
        "market": str(identity.get("market") or normalized_market).strip().upper(),
        "sector": identity.get("sector"),
        "industry": identity.get("industry"),
        "price_receipt": receipt,
        "authority": (
            "이 블록의 종목·회사명·시장·섹터와 price_receipt가 이번 판단의 권위다. "
            "시장 횡단면의 다른 업종·종목으로 바꾸어 해석하지 않는다."
        ),
    }
    candidate = None
    if market.upper() == "KR":
        for item in _snapshot_items(snapshot, "candidates"):
            if str(item.get("symbol") or "").upper() == symbol.upper():
                candidate = item
                break
    # Broad news/earnings feeds are not company evidence.  Live INHD verification showed a 14b
    # model writing its entire company brief about Ukraine/Iran and Cardinal Health because the
    # old ``us_market`` blob contained those unrelated headlines.  Keep only quantitative regime
    # coordinates here; company news/filings already come from the point-in-time CompanyAnalysis.
    if normalized_market == "US":
        us_market = snapshot.get("us_market")
        us_market = us_market if isinstance(us_market, dict) else {}
        regime_keys = (
            "quotes", "futures_live", "index_live", "kst_date",
            "fetched_at_utc", "blank_reason",
        )
        market_context = {
            "us_market_regime": {key: us_market.get(key) for key in regime_keys if key in us_market}
        }
    else:
        # Free-form interpretation/market_briefs and market-wide event inventories are deliberately
        # excluded for the same reason.  These rows express index/sector/macro coordinates only.
        market_context: dict[str, object] = {}
        for key in ("kr_index_live", "kr_night_live", "sector_rs", "sector_flow", "macro_kr"):
            raw = snapshot.get(key)
            if not isinstance(raw, dict):
                continue
            value = dict(raw)
            if key == "kr_index_live":
                # The broad sector leaderboard is not evidence about this company.  Keep index
                # coordinates only; exact-sector evidence lives in company_context.flow.
                broad = value.pop("sectors", None)
                broad_rows = broad.get("rows") if isinstance(broad, dict) else broad
                if isinstance(broad_rows, list):
                    for row in broad_rows:
                        if isinstance(row, dict):
                            label = str(
                                row.get("sector") or row.get("name")
                                or row.get("sector_name") or row.get("업종") or ""
                            ).strip()
                            if label and label != subject_sector:
                                forbidden_sector_labels.add(label)
            elif key == "kr_night_live":
                # Tokenized/GDR tables contain other issuers and caused subject substitution.
                value.pop("tokenized", None)
                value.pop("gdr", None)
            elif key in {"sector_rs", "sector_flow"}:
                rows = value.get("sectors")
                if isinstance(rows, list):
                    def is_subject_sector(row: object) -> bool:
                        if not isinstance(row, dict) or not subject_sector:
                            return False
                        names = (
                            row.get("sector"), row.get("name"), row.get("sector_name"),
                            row.get("업종"),
                        )
                        return any(str(name or "").strip() == subject_sector for name in names)
                    for row in rows:
                        if isinstance(row, dict):
                            label = str(
                                row.get("sector") or row.get("name")
                                or row.get("sector_name") or row.get("업종") or ""
                            ).strip()
                            if label and label != subject_sector:
                                forbidden_sector_labels.add(label)
                    value["sectors"] = [row for row in rows if is_subject_sector(row)]
            market_context[key] = value
    subject_contract["forbidden_sector_labels"] = sorted(forbidden_sector_labels)[:40]
    return {
        "subject_contract": subject_contract,
        "price_receipt": receipt,
        "company_context": company_context,
        "candidate_context": candidate,
        "market_context": market_context,
    }


def _candidate_key_levels(snapshot: dict, symbol: str, market: str = "KR") -> dict | None:
    """스캔 후보의 key_levels(지지/저항·매물대·VP·주봉·이평) — 제안 엔진 입력.

    후보 항목에는 market 필드가 없고 이 섹션은 KR 스캔 산출이므로, KR 보유에만 조인한다(미장
    티커에 국장 레벨이 붙는 경로를 구조적으로 차단)."""
    if market.upper() != "KR":
        return None
    for item in _snapshot_items(snapshot, "candidates"):
        if str(item.get("symbol") or "").upper() != symbol.upper():
            continue
        levels = item.get("key_levels")
        if isinstance(levels, dict):
            return levels
    return None


def _snapshot_items(snapshot: dict, section: str) -> list[dict]:
    payload = snapshot.get(section) if isinstance(snapshot, dict) else None
    items = payload.get("items") if isinstance(payload, dict) else None
    return [item for item in items if isinstance(item, dict)] if isinstance(items, list) else []


def _symbol_matches(item: dict, symbol: str, market: str) -> bool:
    if str(item.get("symbol") or "").upper() != symbol.upper():
        return False
    item_market = item.get("market")
    return not isinstance(item_market, str) or item_market.upper() == market.upper()


def _price_payload(
    price: Decimal, as_of: object, source: str, now: datetime, stale_after_seconds: int,
) -> dict:
    parsed = parse_iso_or_none(as_of)
    age = None if parsed is None else (now - parsed).total_seconds()
    return {
        "value": str(price),
        "as_of": as_of if isinstance(as_of, str) else None,
        "source": source,
        # 기준시각을 모르면 신선하다고 말할 근거가 없다 → stale(보수 방향).
        "stale": age is None or age > stale_after_seconds,
        "age_seconds": age,
        "stale_after_seconds": stale_after_seconds,
        "blank_reason": None if parsed is not None else "가격 기준시각 미상(as_of 없음/파싱 불가).",
    }


def _price_blank_reason(snapshot: dict, symbol: str) -> str:
    if not isinstance(snapshot, dict) or snapshot.get("data_status") != "live":
        return f"표면 스냅샷 미가용({snapshot.get('data_status') if isinstance(snapshot, dict) else 'unknown'}) — 로컬 시세 없음."
    return f"{symbol} 로컬 시세 없음 — 종목 분석([A])을 먼저 실행하면 가격·기준시각이 생긴다."


def derive_alerts(snapshot: dict) -> list[dict[str, str]]:
    """표면 스냅샷 **하나에서 실제로 읽히는 사실만**으로 만든 운영 알림(``[{code,severity,detail}]``).

    KP-4.4(2026-08-04): 구 버전은 ``system`` 섹션만 받아 ``KILL_SWITCH_ON`` 하나만 냈고, 나머지는
    "surface 에 소스가 없어 날조 금지"라고 적혀 있었다. 그 서술은 그 시점엔 맞았지만 지금은 낡았다 —
    스냅샷이 그 뒤로 ``section_health``(구획 손상)·``producer_roots.state_layer_anomaly``(원장 경로
    오해석)·``data_freshness``(신선도 4단, dashboard.surface_reader 판정)를 **실제로 싣는다**. 그래서
    입력을 스냅샷 전체로 넓히고, 각 알림은 그 실필드 하나에 1:1 대응시킨다.

    여전히 **만들지 않는 것**: 브로커 연결 상태·주문 지연 같은 소스 없는 알림(원칙 A). 알림이 0건이면
    그것은 "이 스냅샷에서 판정 가능한 위험이 없다"는 뜻이지 "시스템이 건강하다"는 보증이 아니다 —
    화면이 그 범위를 함께 말한다.
    """
    if not isinstance(snapshot, dict):
        return []
    alerts: list[dict[str, str]] = []
    system = snapshot.get("system")
    system = system if isinstance(system, dict) else {}
    if system.get("kill_switch_active"):
        alerts.append({
            "code": "KILL_SWITCH_ON",
            "severity": "critical",
            "detail": str(system.get("kill_switch_reason") or ""),
        })
    # 원장 경로 오해석 = 모든 state 구획이 "정상 0건"으로 보이는 거짓 정상(SC-0). 최상단 위험이다.
    roots = snapshot.get("producer_roots")
    anomaly = roots.get("state_layer_anomaly") if isinstance(roots, dict) else None
    if anomaly:
        alerts.append({
            "code": "STATE_LAYER_ANOMALY",
            "severity": "critical",
            "detail": str(anomaly),
        })
    freshness = snapshot.get("data_freshness")
    freshness = freshness if isinstance(freshness, dict) else {}
    level = str(freshness.get("level") or "")
    if level in {"STALE", "OFFLINE", "BROKEN"}:
        alerts.append({
            "code": f"DATA_{level}",
            "severity": "critical" if level == "BROKEN" else "warning",
            "detail": str(freshness.get("reason") or ""),
        })
    for name in freshness.get("broken_sections") or []:
        section = snapshot.get(name)
        section = section if isinstance(section, dict) else {}
        detail = section.get("error") or section.get("blank_reason")
        if not detail:
            # 부분 실패 구획은 사유를 ``errors[]`` 행에 싣는다(error 단일 필드는 비어 있다).
            # error_code 만 내면 화면이 "SECTION_PARTIAL_ERROR" 라는 암호를 보여줄 뿐이다.
            rows = [row for row in (section.get("errors") or []) if isinstance(row, dict)]
            if rows:
                head = rows[0]
                more = f" 외 {len(rows) - 1}건" if len(rows) > 1 else ""
                detail = (
                    f"{head.get('symbol') or head.get('code') or ''} "
                    f"{head.get('detail') or head.get('code') or ''}".strip() + more
                )
        alerts.append({
            "code": f"SECTION_BROKEN:{name}",
            "severity": "warning",
            "detail": str(detail or section.get("error_code") or "구획 상태 BROKEN(사유 미기재)"),
        })
    for item in freshness.get("fallbacks") or []:
        if not isinstance(item, dict):
            continue
        alerts.append({
            "code": f"FALLBACK_IN_USE:{item.get('section')}",
            "severity": "info",
            "detail": str(item.get("detail") or ""),
        })
    # 진입 잠금은 "정상 운영 상태"일 수도 있어(봇 OFF) info 로 낸다 — 놓치면 안 되는 사실이지만
    # 위험 신호로 부풀리지 않는다.
    if system.get("entry_paused"):
        alerts.append({
            "code": "ENTRY_PAUSED",
            "severity": "info",
            "detail": str(system.get("entry_pause_reason") or "신규 진입 잠금"),
        })
    return alerts


def _scenario_evaluation_request_id(identity: dict[str, str | None]) -> str:
    """같은 분석·후보 identity 재요청이 **같은 job 파일**로 접히도록 만드는 결정적 request_id.

    무작위 uuid 를 쓰면 버튼을 두 번 누를 때마다 PENDING job 이 하나씩 쌓이고, 워커가 같은 판정을
    반복해 화면에 중복 영수증이 남는다. identity 가 바뀌면(새 분석 revision·다른 후보) id 도 바뀌어
    **새 평가**가 되는 것이 이 파생의 핵심이다. 원문 값에는 콜론·슬래시가 섞이므로
    (``krx:005930:2026-07-29``) 경로 계약(``[A-Za-z0-9][A-Za-z0-9_-]{0,127}``)에 맞게 해시한다.
    """
    encoded = json.dumps(identity, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return f"evaluate-desk-{hashlib.sha256(encoded.encode('utf-8')).hexdigest()[:24]}"


#: 보유 이벤트 캘린더 신선도 상한(거래일). 1 = "어제 산출까지는 오늘도 유효"(일 1회 producer).
_HOLDING_EVENTS_MAX_AGE_TRADING_DAYS = 1
#: 거래일 캘린더가 없을 때의 대체 상한(달력일). 주말 2일 + 여유 1일.
_HOLDING_EVENTS_MAX_AGE_CALENDAR_DAYS = 3


def _holding_events_freshness(trading_date: object, *, now: datetime | None = None) -> dict:
    """보유 이벤트 캘린더 1건의 신선도 판정 — ``LIVE``/``STALE``/``UNKNOWN`` + 나이·기준.

    파일이 **있다는 사실**을 LIVE 로 읽으면 러너가 3일 꺼져 있어도 화면은 오늘의 이벤트인 양
    보인다(관리종목·실적일은 날짜가 곧 의미다). 나이는 거래일로 세고, 거래일 캘린더가 없으면
    달력일로 세되 **어떤 기준으로 셌는지**를 같이 싣는다(암묵 강등 금지).
    """
    from stockbot.markets.kr.calendar.kr_calendar import trading_days_between
    from stockbot.shared.utils.time_utils import market_trading_date

    today = market_trading_date("KR", now or datetime.now(UTC))
    if not isinstance(trading_date, str) or not re.fullmatch(r"\d{4}-\d{2}-\d{2}", trading_date):
        return {
            "status": "UNKNOWN", "trading_date": trading_date, "age": None, "basis": None,
            "blank_reason": "산출물에 trading_date 가 없어 신선도를 판정하지 못했습니다.",
        }
    if trading_date >= today:
        return {
            "status": "LIVE", "trading_date": trading_date, "age": 0,
            "basis": "trading_days", "blank_reason": None,
        }
    try:
        age = trading_days_between("KR", trading_date, today)
    except ValueError:
        age = None
    basis = "trading_days"
    limit = _HOLDING_EVENTS_MAX_AGE_TRADING_DAYS
    if age is None:      # 캘린더 미탑재·범위 밖 — 달력일로 세고 기준을 밝힌다
        basis = "calendar_days"
        limit = _HOLDING_EVENTS_MAX_AGE_CALENDAR_DAYS
        age = (date.fromisoformat(today) - date.fromisoformat(trading_date)).days
    stale = age > limit
    return {
        "status": "STALE" if stale else "LIVE",
        "trading_date": trading_date,
        "age": age,
        "basis": basis,
        "blank_reason": (
            f"{trading_date} 산출입니다(오늘 {today} 기준 {age}{'거래일' if basis == 'trading_days' else '일'} 전) "
            "— 러너 표면 갱신이 멈춰 있습니다."
            if stale else None
        ),
    }


def create_app(
    state_dir: str | Path,
    log_dir: str | Path,
    verdict_dir: str | Path = DEFAULT_VERDICT_DIR,
    candidates_dir: str | Path = DEFAULT_CANDIDATES_DIR,
    improvement_dir: str | Path = DEFAULT_IMPROVEMENT_DIR,
    eod_review_dir: str | Path = DEFAULT_EOD_REVIEW_DIR,
    surface_snapshot_path: str | Path = DEFAULT_SURFACE_SNAPSHOT,
    equity_curve_path: str | Path = DEFAULT_EQUITY_CURVE_PATH,
    us_candidates_dir: str | Path = DEFAULT_US_CANDIDATES_DIR,
    us_ledger_dir: str | Path = DEFAULT_US_LEDGER_DIR,
    us_state_dir: str | Path = DEFAULT_US_STATE_DIR,
    us_observe_dir: str | Path = DEFAULT_US_OBSERVE_DIR,
    us_learning_dir: str | Path = DEFAULT_US_LEARNING_DIR,
    observe_dir: str | Path = DATA_OBSERVE_DIR,
    learning_dir: str | Path = DATA_LEARNING_DIR,
    inbox_dir: str | Path = DATA_INBOX_DIR,
    knowledge_root: str | Path = DATA_KNOWLEDGE_DIR,
    ops_root: str | Path | None = None,
    position_advice_fn=None,
    trader_advice_fn=None,
    thesis_draft_fn=None,
    company_research_fn=None,
) -> FastAPI:
    # Test/alternate roots must never fall back to the repository's real US state partition.
    # Production passes the canonical ``data/state`` and therefore keeps ``data/us/state``;
    # an injected sibling root gets an equally isolated ``<parent>/us/state`` default.
    resolved_us_state_dir = Path(us_state_dir)
    if Path(state_dir) != Path(DATA_STATE_DIR) and str(us_state_dir) == str(DEFAULT_US_STATE_DIR):
        resolved_us_state_dir = Path(state_dir).parent / "us" / "state"
    resolved_us_ledger_dir = Path(us_ledger_dir)
    if Path(log_dir) != Path(DATA_LEDGER_DIR) and str(us_ledger_dir) == str(DEFAULT_US_LEDGER_DIR):
        resolved_us_ledger_dir = Path(log_dir).parent / "us" / "ledger"
    # 미장 후보 루트도 같은 격리를 받는다: 대체 root 로 띄운 앱(테스트·샌드박스)이 리포의 실제
    # US 후보 파일을 읽으면 매매복기 판정(PLANNED/UNPLANNED)이 주입 fixture 가 아니라 실산출에
    # 좌우된다 — 두 미장 파티션(state·ledger)과 같은 규칙으로 형제 경로에 가둔다.
    resolved_us_candidates_dir = Path(us_candidates_dir)
    if (
        Path(state_dir) != Path(DATA_STATE_DIR)
        and str(us_candidates_dir) == str(DEFAULT_US_CANDIDATES_DIR)
    ):
        resolved_us_candidates_dir = Path(state_dir).parent / "us" / "observe" / "candidates"
    # 미장 관측·측정 루트도 같은 격리를 받는다(스크린 스냅샷·forward 등록부의 자리).
    resolved_us_observe_dir = Path(us_observe_dir)
    if (
        Path(state_dir) != Path(DATA_STATE_DIR)
        and str(us_observe_dir) == str(DEFAULT_US_OBSERVE_DIR)
    ):
        resolved_us_observe_dir = Path(state_dir).parent / "us" / "observe"
    resolved_us_learning_dir = Path(us_learning_dir)
    if (
        Path(state_dir) != Path(DATA_STATE_DIR)
        and str(us_learning_dir) == str(DEFAULT_US_LEARNING_DIR)
    ):
        resolved_us_learning_dir = Path(state_dir).parent / "us" / "learning"
    # Shadow reader reads verdict-runner reports for the over-filter / tag-lift measurement.
    shadow = ShadowReader(log_dir, verdict_dir)
    # 전 종목 검색(스캔 후보 아님) — kis_sector_master.json 캐시 직독(keyless).
    universe = UniverseReader(state_dir)
    # 데스크 v2 시장 맵 — 같은 마스터 캐시(+밸류 마스터·US 유니버스)를 섹터→종목으로 투영(keyless).
    market_map = MarketMapReader(state_dir)
    # 코드→한글명 resolver(RD-8.9: 소스 = universe 와 **같은** KIS 종목 마스터 · 네트워크 0 · 시크릿 0).
    # stockbot/surface/shadow_perf/observation 이 공유한다 — 오픈 포지션·후보·시나리오·청산 피드가 6자리 코드
    # 대신 한글명으로 표시된다. 디스크 캐시는 마스터에 없는 코드(상폐 등)의 이름 영속층으로 유지.
    name_cache = Path(candidates_dir).parent / "dashboard_cache" / "ticker_names.json"
    name_resolver = TickerNameResolver(name_cache, master=universe)
    # S1 (dashboard_redesign): Gen2 실매매(반사실) 성과 — shadow가 counterfactual 파티션에 쓴 trade_events
    # → ClosedTrade 집계(P&L 시계열·KPI·오픈/청산·archetype). 옛 Gen1 paper_order_log(폐기) 대체. gross 전용(net=D2).
    shadow_perf = ShadowPerfReader(log_dir, mode="counterfactual", name_resolver=name_resolver)
    # W6-S5(측정 탭): EOD situation/regimexside/setup/grade cohort 리포트 직독 — run_eod_cohort.py 가
    # counterfactual 파티션에 쓴 cohort_report_<date>.json 최신본을 축별 net-R 표로 투영(재계산 0·offline-honest).
    cohort = CohortReader(log_dir, mode="counterfactual")
    # S6-B1(통점 e): 운영표면 단일 스냅샷 직독 — 시스템/포지션/성과/워치리스트/시나리오/후보를 트레이드 러너의
    # surface_snapshot.json 에서 읽는다(구 loop dashboard.json·candidate glob 대체). 봇 off 에도 마지막 스냅샷 렌더.
    surface = SurfaceReader(
        surface_snapshot_path,
        name_resolver=name_resolver,
        us_watchlist_path=resolved_us_state_dir / "watchlist.json",
    )
    desk_surface = SurfaceReader(
        desk_surface_snapshot_path(Path(surface_snapshot_path).parent),
        name_resolver=name_resolver,
        us_watchlist_path=resolved_us_state_dir / "watchlist.json",
    )
    # Phase 2 RD-4.4: 독립 pykrx 조회를 제거했다. 웹 차트는 선택 context 가 pin 한 exact
    # bar_set_id 가 일치할 때만 캔들을 반환한다.
    # S13-2(2026-09-05): 표면 스냅샷은 그 신원(인덱스)만 싣고 **봉 본문은 전부** 아래 정본 store 가
    # 소유한다(일봉·1/5/15분 구분 없이) — 스냅샷 형상이 판독 경로를 바꾸지 않는다.
    # 차트 판독기와 가격 폴백은 **같은 store 인스턴스**를 쓴다(두 화면이 서로 다른 revision 을
    # 읽는 분기를 구조적으로 없앤다).
    chart_store = ChartSeriesStore(observe_dir)
    stock_chart = StockChartReader(
        snapshot_fn=surface.state,
        chart_store=chart_store,
    )
    # KP-4.2/KP-3a 운용 계기판: KP-2a 자본곡선 원장(일별 시가평가) + KP-2b 목표 원장 + 표면 보유행
    # → NAV·성분분해·드리프트 4열·저널↔스냅샷 정합·집중도. 스냅샷은 주입(SurfaceReader 소유자 =
    # 이 파일 하나 — test_process_boundary 가 기계 강제). ``ledger_dir`` = 파티션 상위(= log_dir):
    # 목표 스냅샷·사건 저널·shadow_book 이 전부 ``<log_dir>/<mode>/`` 에 있다.
    # KP-3b: ``state_dir`` 은 편입/재목표/제거 요청 마커(portfolio_admission_jobs/) 판독용이다 — 원장이
    # 아니라 요청 큐라 계층이 다르다(reader 는 둘 다 읽기만 한다).
    # KP-5c: ``observe_dir`` 은 리뷰 카드의 **선별 맥락**(SC-2 스크린 순위·편입일 대비 변화) 판독용
    # 이며 CoreScreenReader 와 **같은 디렉토리**여야 한다 — 두 화면이 다른 스크린을 보면 같은 종목의
    # 순위가 카드마다 달라진다.
    portfolio = PortfolioReader(
        equity_curve_path, snapshot_fn=surface.state, mode="counterfactual",
        ledger_dir=log_dir, state_dir=state_dir, observe_dir=observe_dir,
    )
    # SC-2: core(장기 편입) 후보 횡단면 스크린 + forward 측정 직독. producer 는 러너가 아니라
    # one-shot 스크립트(scripts/run_core_screen.py)라 봇 off 에서도 최신 등재일이 그대로 렌더된다.
    core_screen = CoreScreenReader(observe_dir, learning_dir)
    # S9(d): 후보 등급 A/B/C·역행 강도 태그의 forward 정산 직독(producer = 분석 워커 정산 슬롯).
    # 등급은 랭킹·사이징에 들어가지 않는다 — 이 화면은 "그 등급이 실제로 맞았나"의 측정 표면이다.
    candidate_grade_forward = CandidateGradeForwardReader(learning_dir)
    # W6-b/W6-g: 종목 상대방향 등급 2팔 정산 직독(KR+US 한 reader — 계산 커널이 하나라 투영도 하나).
    # 표본 미달이면 진행도만 내고 수치를 올리지 않는다. 가중은 0 이라 어떤 판정 축도 이 값을 읽지 않는다.
    direction_grade = DirectionGradeReader(learning_dir, resolved_us_learning_dir)
    # DK-17: 국면 배치 플랜 직독(producer = 분석 워커 desk-regime-plan 슬롯 · ADVISORY_ONLY).
    regime_plan = RegimePlanReader(regime_plan_dir(learning_dir))
    # 증권사 리포트(2026-08-05): owner 가 직접 받은 PDF 를 워커가 파싱해 둔 기록을 직독한다.
    # ``observe_dir`` = 기록 루트(producer 와 같은 해석) · ``inbox_dir`` = owner 원본 드롭 자리
    # (업로드 write 와 '처리 대기' 판정에만 쓴다 — 원문 PDF 는 서빙하지 않는다).
    broker_reports = BrokerReportReader(observe_dir, inbox_dir)
    # DASH-4b: the accumulated daily observation history (왜 그날 못 샀나) under the same state_dir.
    observation = ObservationReader(state_dir, name_resolver=name_resolver)
    # 미장(US) 후보 직독(앱 워커 PRE/AFTER 자동 스캔 산출 — US 표면 export 는 U4+):
    # read-only·offline-honest.
    us_observe = UsObserveReader(resolved_us_candidates_dir)
    # US-1 미장 횡단면 펀더멘털 스크린 + forward 등록 직독. producer 는 워커 슬롯
    # (desk-us-facts-bulk → scripts/run_us_core_screen.py)이라 봇 off 에서도 최신 등재일이 렌더된다.
    us_core_screen = UsCoreScreenReader(resolved_us_observe_dir, resolved_us_learning_dir)
    # 미장(US) shadow 실매매 성과 — US counterfactual trade_events(net_usd) + us_shadow_book(오픈·running
    # realized). 국장 ShadowPerfReader 미러(통화=USD·net 반영). read-only·us_trade 미import·offline-honest.
    us_shadow_perf = UsShadowPerfReader(
        resolved_us_ledger_dir, resolved_us_state_dir, mode="counterfactual"
    )
    # W13 §2-2: 미장 "왜 못 샀나" — US entry_deny(touch 됐는데 막힌 건) + 밴드 ABORT/WAIT 전이 +
    # 대기 leg·보유 관리 좌표. 국장 ObservationReader 의 미장 자매이며 생산자는 전부 실재한다
    # (인벤토리 §2 "관찰 이력 US 미배선" 해소). read-only·us_trade 미import.
    us_entry_deny = UsEntryDenyReader(
        resolved_us_ledger_dir, resolved_us_state_dir, mode="counterfactual"
    )
    # DK-18 S7 D4: 보유 포지션 서술(왜 들어갔나·어떤 시나리오였나) — 조립기는 순수 함수
    # (stockbot.analysis.position_narrative)이고 이 글루는 **이미 만들어진 판독기**를 주입만 한다.
    # 표면·리뷰·미장을 각자 다시 열지 않는다(같은 화면에서 두 판독 경로가 갈리는 것을 막는다).
    # core 리뷰는 KR 보유가 있을 때만 호출된다(글루 안에서 지연 호출).
    position_narratives = PositionNarrativeReader(
        snapshot_fn=surface.state,
        review_fn=lambda: portfolio.state().get("review"),
        us_perf_fn=us_shadow_perf.state,
    )
    company_analyses = CompanyAnalysisStore(observe_dir)
    analysis_jobs = AnalyzeSymbolJobStore(state_dir)
    # P1-4: improvement_loop promotion records (calibration evidence — what cleared DSR/PBO
    # probation), read-only. Empty until the loop runs (data accrues first) -> honest offline.
    improvement = ImprovementReader(improvement_dir)
    # S12-a2: 장마감 회고(생산자 = 워커 EOD 배치). 미실행 = offline 정직.
    eod_review = EodReviewReader(eod_review_dir)
    # S11-g: US 후보 등급 forward 정산(시장당 리포트 1개, reader 는 market 중립).
    us_candidate_grade_forward = CandidateGradeForwardReader(resolved_us_learning_dir)
    improvement_decision_token = secrets.token_urlsafe(32)
    # 프로젝트 루트 = dashboard/ 상위(restart_bot.sh 의 .run/·logs/ 실물과 동일 기준). ops_root 는
    # 테스트 격리용 주입점이며, 루트를 소비하는 넷(dev·ops·progress·자동매매 토글 위임)이 같은
    # 값을 쓴다 — 판정 소스가 갈리면 화면과 조작이 서로 다른 프로세스를 가리킨다(SSOT).
    _repo_root = Path(ops_root) if ops_root else Path(__file__).resolve().parents[3]
    # 운영/개발 페이지(owner 2026-07-19): PID 생사 + 로그 테일(read-only·제어 0).
    from stockbot.surface.dashboard.dev_reader import DevStatusReader
    dev = DevStatusReader(_repo_root)
    # W9: 러너 워치독 원장·스탬프는 **워커가 observe 루트에 직접** 쓴다(러너 스냅샷과 독립) —
    # 러너가 죽어 있을 때도 읽혀야 하므로 ops reader 에 그 루트를 그대로 넘긴다.
    ops = OpsReader(_repo_root, state_dir=state_dir, observe_dir=observe_dir)
    # SH-8.2(2026-07-21): 계층별 실증 진행 페이지 — 코드/git/실제 산출 파일에서만 도출(read-only·
    # plan.md/PHASES.md 손기록 비참조).
    progress = ProgressReader(_repo_root)
    # 계획 페이지 판독기(대표님 2026-09-15): PLAN.md·STATUS.md·CHANGELOG.md 직독(60s TTL +
    # mtime 지문). 계획 내용을 코드·템플릿에 복제하지 않는 것이 이 판독기의 존재 이유다.
    plan = PlanReader(_repo_root, learning_dir=learning_dir)
    # W13 §3: ``/api/ops`` 5초 서버 캐시. 값 자체는 그대로 내보내고 **재계산만** 아낀다.
    _ops_cache: dict[str, object] = {"payload": None, "at": -1.0}

    def _ops_snapshot_cached() -> tuple[dict, float]:
        """(스냅샷, 캐시 나이 초). TTL 안이면 같은 객체를 재사용한다(프로세스 전수 스캔 회피)."""
        now = time.monotonic()
        cached = _ops_cache["payload"]
        at = float(_ops_cache["at"])  # type: ignore[arg-type]
        if isinstance(cached, dict) and (now - at) < _OPS_TTL_SECONDS:
            return cached, now - at
        fresh = ops.snapshot()
        _ops_cache["payload"] = fresh
        _ops_cache["at"] = now
        return fresh, 0.0

    def _invalidate_ops_cache() -> None:
        """조작 직후 호출 — 다음 GET 이 실제 프로세스 상태를 다시 본다(버튼↔배지 모순 차단)."""
        _ops_cache["payload"] = None
        _ops_cache["at"] = -1.0

    app = FastAPI(title="STOCKBOT V3 Dashboard", docs_url=None, redoc_url=None)
    # 버튼을 눌렀을 때만 실행되는 읽기 전용 데스크 조언기. 생성 결과는 표시 캐시만 쓰며
    # 시나리오 큐·RiskGate·Execution 경로에 쓰기/import가 없다.
    trader_advise = trader_advice_fn or generate_trader_advice
    company_research = company_research_fn or generate_company_research_advice

    def _analysis_dependency_guard(
        body: dict,
        *,
        symbol: str,
        market: str,
        current_analysis_id: str | None,
    ) -> JSONResponse | None:
        """Close the async analysis→LLM race with exact request/revision receipts."""
        request_id = str(body.get("analysis_request_id") or "").strip()
        expected_id = str(body.get("expected_analysis_id") or "").strip()
        if expected_id and expected_id != str(current_analysis_id or ""):
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_REVISION_MISMATCH",
                "error": "요청한 종목분석 revision과 현재 정본이 다릅니다. 최신 분석 완료를 기다립니다.",
                "expected_analysis_id": expected_id,
                "current_analysis_id": current_analysis_id,
                "retryable": True,
                "retry_after_ms": 1500,
            }, status_code=409)
        if not request_id:
            return None
        try:
            job = analysis_jobs.load(request_id)
        except (AnalyzeSymbolJobError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_JOB_UNREADABLE",
                "error": f"분석 job 영수증을 읽지 못했습니다: {exc}"[:300],
                "retryable": False,
            }, status_code=409)
        if job is None:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_JOB_NOT_FOUND",
                "error": "분석 job 영수증이 없습니다. 종목분석을 다시 실행하십시오.",
                "retryable": False,
            }, status_code=409)
        if job.symbol.upper() != symbol.upper() or job.market.upper() != market.upper():
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_JOB_SUBJECT_MISMATCH",
                "error": "분석 job의 종목/시장과 LLM 요청 대상이 다릅니다.",
                "retryable": False,
            }, status_code=409)
        if job.status in {AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING}:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_PENDING",
                "error": "최신 종목분석이 아직 완료되지 않았습니다. 완료 즉시 자동 재시도합니다.",
                "request_id": request_id,
                "job_status": job.status.value,
                "retryable": True,
                "retry_after_ms": 1500,
            }, status_code=425)
        if job.status is AnalyzeSymbolJobStatus.FAILED:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_FAILED",
                "error": f"종목분석 실패: {job.detail or '원인 미상'}"[:300],
                "request_id": request_id,
                "retryable": False,
            }, status_code=409)
        if job.analysis_id != current_analysis_id:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_PROPAGATING",
                "error": "분석 job은 끝났지만 새 revision이 아직 정본에 반영 중입니다.",
                "request_id": request_id,
                "job_analysis_id": job.analysis_id,
                "current_analysis_id": current_analysis_id,
                "retryable": True,
                "retry_after_ms": 1000,
            }, status_code=409)
        return None

    # localhost only -- the dashboard is an operator-local view, never exposed.
    app.add_middleware(
        CORSMiddleware,
        allow_origins=["http://localhost", "http://127.0.0.1"],
        allow_origin_regex=r"http://(localhost|127\.0\.0\.1)(:\d+)?",
        allow_methods=["GET"],
        allow_headers=["*"],
    )

    @app.get("/", response_class=HTMLResponse)
    def index() -> HTMLResponse:
        """`/` 도 데스크 셸을 서빙한다 — 구 index.html 은퇴(대표님 승인 2026-08-16) 컷오버."""
        return HTMLResponse(_DESK_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/desk", response_class=HTMLResponse)
    def desk() -> HTMLResponse:
        """STOCK DESK 웹 UI — **현행 정본 화면**이다. surface_snapshot 단일 스냅샷을 클라이언트가
        /api/surface 로 읽어 렌더하고, 서버는 정적 셸만 서빙한다(주문·네트워크·쓰기 능력 0).

        정본 근거 = 런처·네이티브 셸이 이 경로를 연다(scripts/ops/stock_desk.py 의 ready URL ·
        desktop/StockDeskShell.swift 의 DESK_URL). 구 화면 index.html 은 은퇴했고 `/` 는 같은
        데스크 셸로 컷오버됐다.
        """
        return HTMLResponse(_DESK_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/atlas", response_class=HTMLResponse)
    def atlas() -> HTMLResponse:
        """시스템 지도 — 브리핑·분석·포폴·섀도우·저장·LLM의 코드 경로 미러. 주문·쓰기 능력 0."""
        return HTMLResponse(_ATLAS_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/plan", response_class=HTMLResponse)
    def plan_page() -> HTMLResponse:
        """계획 페이지 — 큰 그림(BP)·슬라이스·열린 항목·현재 커서를 `/api/plan` 에서 읽어 렌더한다.

        셸만 서빙한다(계획 내용 복제 0 · 쓰기·주문 능력 0). 템플릿이 없으면 503 + 사유로 정직하게
        알린다(빈 화면으로 숨기지 않는다).
        """
        try:
            html = _PLAN_TEMPLATE.read_text(encoding="utf-8")
        except FileNotFoundError:
            return HTMLResponse(
                "계획 페이지 템플릿이 없습니다: "
                f"{_PLAN_TEMPLATE}\n데이터 API 는 /api/plan 에서 그대로 동작합니다.",
                status_code=503,
            )
        # 템플릿 안에 완성형 설계 본문(pipeline-data)이 들어 있어 파일이 바뀌면 화면도 바뀌어야
        # 한다. 캐시 헤더가 없으면 브라우저가 heuristic 으로 옛 본문을 계속 보여준다(실측).
        return HTMLResponse(html, headers={"Cache-Control": "no-store, must-revalidate"})

    @app.get("/api/plan")
    def plan_status() -> JSONResponse:
        """`plan.v1` — PLAN.md §0/§1/§2~§7 · STATUS 커서 · CHANGELOG 최근 절 · 지도 목차 직독."""
        return JSONResponse(plan.report())

    @app.get("/v2", response_class=HTMLResponse)
    def v2_page() -> HTMLResponse:
        """데스크 v2 — Command Center 시장 맵(섹터→종목, 시총 LOD, 사이드 패널). 셸만 서빙한다.

        번들이 없으면 503 + 빌드 명령으로 정직하게 알린다(빈 화면으로 숨기지 않는다).
        """
        try:
            html = _V2_TEMPLATE.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:  # 부재·권한·반쯤 깨진 산출물 전부 사유와 함께
            return HTMLResponse(
                f"데스크 v2 번들을 읽지 못했습니다: {_V2_TEMPLATE} ({exc.__class__.__name__}: {exc})\n"
                "빌드: cd stockbot/surface/dashboard/v2 && pnpm build\n"
                "데이터 API 는 /api/v2/map 에서 그대로 동작합니다.",
                status_code=503,
            )
        return HTMLResponse(html, headers={"Cache-Control": "no-store, must-revalidate"})

    @app.get("/v108", response_class=HTMLResponse)
    def v108_page() -> HTMLResponse:
        """V108 통합 후보 — 현재 /desk 정본의 기능을 그대로 두고 새 UI만 병행 검증한다.

        같은 FastAPI 인스턴스·같은 API 계약을 사용하므로 목업 서버나 별도 데이터 모델이 없다.
        정본 /desk 는 그대로 유지하고, 이 경로가 모바일/데스크톱/배선 회귀를 통과한 뒤에만 컷오버한다.
        """
        try:
            html = _V108_TEMPLATE.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            return HTMLResponse(
                f"V108 템플릿을 읽지 못했습니다: {_V108_TEMPLATE} "
                f"({exc.__class__.__name__}: {exc})",
                status_code=503,
            )
        return HTMLResponse(html, headers={"Cache-Control": "no-store, must-revalidate"})

    @app.get("/api/v2/map")
    def v2_market_map() -> JSONResponse:
        """`market_map.v1` — 전 상장 종목(KR 분류·시총 + US 멤버십)을 섹터→종목으로 투영. 판독 전용.

        마스터 캐시 mtime 이 바뀔 때만 재조립하므로 응답을 5분 캐시해도 화면이 낡지 않는다.
        """
        return JSONResponse(market_map.report(), headers={"Cache-Control": "max-age=300"})

    @app.get("/api/symbol/presentation")
    def symbol_presentation(symbols: str = "") -> JSONResponse:
        """UI 공통 종목 표시계약 — 이름/시장/섹터/아이콘 메타를 배치 반환한다."""
        requested: list[str] = []
        seen: set[str] = set()
        for token in str(symbols or "").split(","):
            code = token.strip().upper()
            if not code or code in seen:
                continue
            seen.add(code)
            requested.append(code)
            if len(requested) >= 100:
                break
        if not requested:
            return JSONResponse({
                "ok": True, "schema_version": "symbol_presentation.v1",
                "authority": "READ_ONLY_PRESENTATION", "items": [], "count": 0,
            })

        map_doc = market_map.report()
        map_nodes = map_doc.get("nodes") if isinstance(map_doc, dict) else []
        map_nodes = map_nodes if isinstance(map_nodes, list) else []
        node_by_symbol: dict[str, dict] = {}
        for row in map_nodes:
            if not isinstance(row, dict):
                continue
            code = str(row.get("symbol") or "").upper()
            if code and code not in node_by_symbol:
                node_by_symbol[code] = row

        surf = surface.state()
        surf = surf if isinstance(surf, dict) else {}
        analysis_sec = surf.get("company_analysis")
        analysis_items = (
            analysis_sec.get("items") if isinstance(analysis_sec, dict) else []
        )
        analysis_items = analysis_items if isinstance(analysis_items, list) else []
        identity_by_symbol: dict[str, dict] = {}
        for row in analysis_items:
            if not isinstance(row, dict):
                continue
            code = str(row.get("symbol") or "").upper()
            full = row.get("full") if isinstance(row.get("full"), dict) else {}
            identity = full.get("identity") if isinstance(full.get("identity"), dict) else None
            if code and isinstance(identity, dict):
                identity_by_symbol[code] = identity

        sector_by_id = {
            row.get("id"): row
            for row in (map_doc.get("sectors") or [])
            if isinstance(row, dict) and row.get("id")
        }

        items: list[dict] = []
        for code in requested:
            node = node_by_symbol.get(code) or {}
            identity = identity_by_symbol.get(code) or {}
            display_name = (
                str(node.get("name") or "").strip()
                or str(identity.get("name") or "").strip()
                or code
            )
            market = str(
                node.get("analysis_market")
                or identity.get("market")
                or node.get("market")
                or ""
            ).strip()
            raw_exchange = str(identity.get("corp_class") or node.get("market") or "").strip()
            # market_map의 KR board 내부코드(K/Y)는 사용자 표면에서 KOSDAQ/KOSPI로 표시한다.
            # 검증 표본: 119850(K)=KOSDAQ, 005930(Y)=KOSPI. US는 NASDAQ/NYSE/AMEX 문자열 유지.
            exchange = (
                "KOSDAQ" if market == "KR" and raw_exchange == "K"
                else "KOSPI" if market == "KR" and raw_exchange == "Y"
                else raw_exchange
            )
            sector = str(identity.get("sector") or "").strip()
            if not sector:
                sec = sector_by_id.get(node.get("sector_id"))
                if isinstance(sec, dict):
                    sector = str(sec.get("name") or "").strip()

            homepage = str(identity.get("homepage_url") or "").strip()
            logo_url = str(identity.get("logo_url") or "").strip()
            favicon_url = ""
            favicon_fallback_url = ""
            if homepage.startswith(("https://", "http://")):
                parts = homepage.split("/")
                if len(parts) >= 3 and parts[2]:
                    # 회사 공식 홈페이지 도메인을 기준으로 안정적인 favicon proxy를 우선 사용한다.
                    # proxy가 실패하면 동일 공식 도메인의 /favicon.ico로 한 번 더 시도한다.
                    # hidden Toss endpoint나 추측 로고 URL은 사용하지 않는다.
                    host = parts[2].split("@")[-1].split(":")[0]
                    favicon_url = (
                        "https://www.google.com/s2/favicons?domain="
                        + host
                        + "&sz=128"
                    )
                    favicon_fallback_url = "/".join(parts[:3]) + "/favicon.ico"

            # UI 전용 로고 fallback. 거래/분석 provider가 아니며 값 판단에는 사용하지 않는다.
            # 이미지가 404/실패하면 클라이언트가 즉시 monogram으로 폴백한다.
            external_logo_url = (
                f"https://img.loadlogo.com/ticker/{code}"
                if market == "US" and not logo_url and not favicon_url
                else ""
            )
            if external_logo_url:
                logo_url = external_logo_url

            icon_source = (
                "LOGO_URL" if identity.get("logo_url")
                else "OFFICIAL_HOMEPAGE_FAVICON" if favicon_url
                else "LOADLOGO_TICKER" if external_logo_url
                else "MONOGRAM"
            )
            items.append({
                "symbol": code,
                "display_name": display_name,
                "market": market,
                "exchange": exchange,
                "sector": sector or None,
                "industry": identity.get("industry"),
                "homepage_url": homepage or None,
                "logo_url": logo_url or None,
                "favicon_url": favicon_url or None,
                "favicon_fallback_url": favicon_fallback_url or None,
                "icon_source": icon_source,
                "monogram": (display_name[:1] or code[:2]).upper(),
                "name_source": (
                    "MARKET_MAP" if node.get("name")
                    else "COMPANY_ANALYSIS" if identity.get("name")
                    else "SYMBOL_FALLBACK"
                ),
            })

        return JSONResponse({
            "ok": True,
            "schema_version": "symbol_presentation.v1",
            "authority": "READ_ONLY_PRESENTATION",
            "items": items,
            "count": len(items),
        })

    @app.get("/api/stock/relations")
    def stock_relations(symbol: str = "", market: str = "KR") -> JSONResponse:
        """종목 관계지도 read model — 검증된 관계축만 투영하고 관계를 추론·합성하지 않는다.

        관계축:
        - sector: KR = market_map.v1 HEALTHY 섹터, US = US core screen의 실제 sector 라벨.
        - ownership: stock_ownership_radar의 **동일 reporter 관측**. 사업관계·지배관계로 확대해석 금지.
        - news: watchlist_news에서 **동일 원문 URL**이 둘 이상의 종목에 귀속된 경우만.
        - ETF: durable SPDR sector ETF holdings 원장의 실제 보유종목/weight. decision_weight=0 관측축.
        - linked_ideas: 생산자가 낸 행만 전달; 빈 원장은 EMPTY 그대로다.

        이 라우트는 read-only다. 관계선은 매매 신호도 인과 판정도 아니며 주문 능력은 0이다.
        """
        code = str(symbol or "").strip().upper()
        mkt = str(market or "KR").strip().upper()
        if not code:
            return JSONResponse(
                {"ok": False, "schema_version": "stock_relations.v1",
                 "error": "symbol required"},
                status_code=400,
            )
        if mkt not in {"KR", "US"}:
            return JSONResponse(
                {"ok": False, "schema_version": "stock_relations.v1",
                 "error": "market must be KR or US"},
                status_code=400,
            )

        # 1) sector membership / peers
        map_doc = market_map.report()
        map_nodes = map_doc.get("nodes") if isinstance(map_doc, dict) else []
        map_nodes = map_nodes if isinstance(map_nodes, list) else []
        center = next(
            (row for row in map_nodes
             if isinstance(row, dict)
             and str(row.get("symbol") or "").upper() == code
             and str(row.get("analysis_market") or row.get("market") or "").upper() == mkt),
            None,
        )
        if center is None:
            center = next(
                (row for row in map_nodes
                 if isinstance(row, dict)
                 and str(row.get("symbol") or "").upper() == code),
                None,
            )
        center_public = {
            "symbol": code,
            "name": (center or {}).get("name") or code,
            "market": mkt,
            "sector_quality": (center or {}).get("sector_quality") or "MISSING",
            "mcap_quality": (center or {}).get("mcap_quality") or "MISSING",
        }
        sector = {
            "status": "MISSING",
            "source": None,
            "label": None,
            "peers": [],
            "blank_reason": "검증된 섹터 멤버십을 찾지 못했습니다.",
        }
        if isinstance(center, dict) and center.get("sector_quality") == "HEALTHY":
            sector_id = center.get("sector_id")
            sector_row = next(
                (row for row in (map_doc.get("sectors") or [])
                 if isinstance(row, dict) and row.get("id") == sector_id),
                None,
            )
            peers = [
                row for row in map_nodes
                if isinstance(row, dict)
                and row.get("sector_id") == sector_id
                and row.get("sector_quality") == "HEALTHY"
                and str(row.get("symbol") or "").upper() != code
            ]
            peers.sort(key=lambda row: float(row.get("mcap_100m") or 0), reverse=True)
            sector = {
                "status": "LIVE",
                "source": "market_map.v1",
                "label": (sector_row or {}).get("name") or sector_id,
                "peers": [
                    {
                        "symbol": row.get("symbol"), "name": row.get("name"),
                        "market": row.get("analysis_market") or row.get("market"),
                        "mcap_100m": row.get("mcap_100m"),
                    }
                    for row in peers[:8]
                ],
                "blank_reason": None,
            }
        elif mkt == "US":
            screen = us_core_screen.state()
            rows = screen.get("rows") if isinstance(screen, dict) else []
            rows = rows if isinstance(rows, list) else []
            me = next(
                (row for row in rows
                 if isinstance(row, dict)
                 and str(row.get("symbol") or "").upper() == code),
                None,
            )
            sec_label = str((me or {}).get("sector") or "").strip()
            sector_identity_source = "US_CORE_SCREEN" if sec_label else None
            if not sec_label:
                from stockbot.shared.paths import company_analysis_path

                try:
                    raw_analysis = read_json_or_none(
                        company_analysis_path(observe_dir, "US", code)
                    )
                except (OSError, ValueError):
                    raw_analysis = None
                if isinstance(raw_analysis, dict):
                    analysis_view = (
                        raw_analysis.get("full")
                        or raw_analysis.get("quick")
                        or raw_analysis
                    )
                    identity = (
                        analysis_view.get("identity")
                        if isinstance(analysis_view, dict) else None
                    )
                    if isinstance(identity, dict):
                        sec_label = str(identity.get("sector") or "").strip()
                        if sec_label:
                            sector_identity_source = "COMPANY_ANALYSIS_IDENTITY"
            if sec_label:
                peers = [
                    row for row in rows
                    if isinstance(row, dict)
                    and str(row.get("sector") or "").strip() == sec_label
                    and str(row.get("symbol") or "").upper() != code
                ]
                peers.sort(
                    key=lambda row: float(row.get("market_cap_usd") or 0),
                    reverse=True,
                )
                sector = {
                    "status": "LIVE",
                    "source": (
                        "us_core_screen"
                        if sector_identity_source == "US_CORE_SCREEN"
                        else "company_analysis.identity + us_core_screen peers"
                    ),
                    "identity_source": sector_identity_source,
                    "label": sec_label,
                    "peers": [
                        {
                            "symbol": row.get("symbol"), "name": row.get("name"),
                            "market": "US",
                            "market_cap_usd": row.get("market_cap_usd"),
                            "composite_score": row.get("composite_score"),
                        }
                        for row in peers[:8]
                    ],
                    "blank_reason": None,
                }

        full_surface = surface.state()
        full_surface = full_surface if isinstance(full_surface, dict) else {}

        # 2) ownership/reporting relationships — exact shared reporter only.
        ownership_sec = full_surface.get("stock_ownership_radar")
        ownership_rows = (
            ownership_sec.get("rows")
            if isinstance(ownership_sec, dict) else []
        )
        ownership_rows = ownership_rows if isinstance(ownership_rows, list) else []
        own_center = next(
            (row for row in ownership_rows
             if isinstance(row, dict)
             and str(row.get("symbol") or "").upper() == code),
            None,
        )
        reporters: set[str] = set()
        if isinstance(own_center, dict):
            for event in own_center.get("underlying_events") or []:
                if not isinstance(event, dict):
                    continue
                reporter = str(event.get("reporter") or "").strip()
                if reporter:
                    reporters.add(reporter)
        owner_peers: list[dict] = []
        if reporters:
            for row in ownership_rows:
                if not isinstance(row, dict):
                    continue
                peer_symbol = str(row.get("symbol") or "").upper()
                if not peer_symbol or peer_symbol == code:
                    continue
                peer_reporters = {
                    str(event.get("reporter") or "").strip()
                    for event in (row.get("underlying_events") or [])
                    if isinstance(event, dict) and str(event.get("reporter") or "").strip()
                }
                shared = sorted(reporters & peer_reporters)
                if shared:
                    owner_peers.append({
                        "symbol": peer_symbol,
                        "name": row.get("name") or peer_symbol,
                        "market": row.get("market") or "KR",
                        "shared_reporters": shared[:4],
                        "shared_count": len(shared),
                    })
            owner_peers.sort(
                key=lambda row: (-int(row.get("shared_count") or 0),
                                 str(row.get("symbol") or "")),
            )
        ownership = {
            "status": "LIVE" if isinstance(own_center, dict) else "MISSING",
            "source": "stock_ownership_radar",
            "relation_rule": "EXACT_SHARED_REPORTER",
            "center_reporter_count": len(reporters),
            "peers": owner_peers[:8],
            "blank_reason": (
                None if owner_peers else
                "공통 공시 reporter로 연결되는 다른 종목이 없습니다."
            ),
        }

        # 3) news relationship — exact shared article URL only.
        news_sec = full_surface.get("watchlist_news")
        news_rows = news_sec.get("rows") if isinstance(news_sec, dict) else []
        news_rows = news_rows if isinstance(news_rows, list) else []
        news_source = "watchlist_news"
        relation_news_rows = news_rows
        news_center = next(
            (row for row in relation_news_rows
             if isinstance(row, dict)
             and str(row.get("symbol") or "").upper() == code),
            None,
        )
        center_urls: dict[str, dict] = {}
        if isinstance(news_center, dict):
            for item in news_center.get("items") or []:
                if not isinstance(item, dict):
                    continue
                url = str(item.get("url") or "").strip()
                if url:
                    center_urls[url] = item

        # US/미수집 watchlist lane은 회사분석 뉴스 원장이 더 완전할 수 있다.
        # 이 fallback도 제목 유사도 추론이 아니라 **동일 URL**만 관계로 인정한다.
        if not center_urls:
            analysis_sec = full_surface.get("company_analysis")
            analysis_items = (
                analysis_sec.get("items")
                if isinstance(analysis_sec, dict) else []
            )
            analysis_items = analysis_items if isinstance(analysis_items, list) else []
            normalized_analysis_rows: list[dict] = []
            for row in analysis_items:
                if not isinstance(row, dict):
                    continue
                full = row.get("full") if isinstance(row.get("full"), dict) else {}
                normalized_analysis_rows.append({
                    "symbol": row.get("symbol"),
                    "name": ((full.get("identity") or {}).get("name")
                             if isinstance(full.get("identity"), dict) else None)
                            or row.get("symbol"),
                    "market": row.get("market"),
                    "items": full.get("news") if isinstance(full.get("news"), list) else [],
                })
            analysis_center = next(
                (row for row in normalized_analysis_rows
                 if str(row.get("symbol") or "").upper() == code),
                None,
            )
            if isinstance(analysis_center, dict):
                for item in analysis_center.get("items") or []:
                    if not isinstance(item, dict):
                        continue
                    url = str(item.get("url") or "").strip()
                    if url:
                        center_urls[url] = item
            if center_urls:
                relation_news_rows = normalized_analysis_rows
                news_center = analysis_center
                news_source = "company_analysis.news"

        news_peers: list[dict] = []
        if center_urls:
            for row in relation_news_rows:
                if not isinstance(row, dict):
                    continue
                peer_symbol = str(row.get("symbol") or "").upper()
                if not peer_symbol or peer_symbol == code:
                    continue
                shared_articles = []
                for item in row.get("items") or []:
                    if not isinstance(item, dict):
                        continue
                    url = str(item.get("url") or "").strip()
                    if url and url in center_urls:
                        src = center_urls[url]
                        shared_articles.append({
                            "url": url,
                            "title": src.get("title") or item.get("title"),
                            "published_at": src.get("published_at") or item.get("published_at"),
                            "source": src.get("source") or item.get("source"),
                        })
                if shared_articles:
                    news_peers.append({
                        "symbol": peer_symbol,
                        "name": row.get("name") or peer_symbol,
                        "market": row.get("market") or mkt,
                        "shared_count": len(shared_articles),
                        "articles": shared_articles[:3],
                    })
            news_peers.sort(
                key=lambda row: (-int(row.get("shared_count") or 0),
                                 str(row.get("symbol") or "")),
            )
        news = {
            "status": "LIVE" if isinstance(news_center, dict) else "MISSING",
            "source": news_source,
            "relation_rule": "EXACT_SHARED_URL_ONLY",
            "peers": news_peers[:8],
            "blank_reason": (
                None if news_peers else
                "동일 원문 URL로 함께 귀속된 다른 종목이 없습니다."
            ),
        }

        # 4) US sector ETF memberships — durable raw holdings, observation only.
        etf = {
            "status": "NOT_APPLICABLE" if mkt != "US" else "MISSING",
            "source": "SPDR sector ETF holdings",
            "decision_weight": 0,
            "memberships": [],
            "blank_reason": (
                "국장 종목에는 US sector ETF 관계를 적용하지 않습니다."
                if mkt != "US" else
                "US sector ETF holdings 원장이 없습니다."
            ),
        }
        if mkt == "US":
            from stockbot.shared.paths import us_sector_etf_holdings_path

            raw_path = us_sector_etf_holdings_path(resolved_us_state_dir)
            raw = read_json_or_none(raw_path) if raw_path.exists() else None
            funds = raw.get("funds") if isinstance(raw, dict) else []
            funds = funds if isinstance(funds, list) else []
            memberships = []
            for fund in funds:
                if not isinstance(fund, dict):
                    continue
                holdings = fund.get("holdings")
                holdings = holdings if isinstance(holdings, list) else []
                mine = next(
                    (row for row in holdings
                     if isinstance(row, dict)
                     and str(row.get("symbol") or "").upper() == code),
                    None,
                )
                if mine is None:
                    continue
                peer_holdings = [
                    row for row in holdings
                    if isinstance(row, dict)
                    and str(row.get("symbol") or "").upper() != code
                ]
                peer_holdings.sort(
                    key=lambda row: float(row.get("weight_pct") or 0),
                    reverse=True,
                )
                memberships.append({
                    "fund_ticker": fund.get("fund_ticker"),
                    "fund_name": fund.get("fund_name"),
                    "as_of": fund.get("as_of"),
                    "center_weight_pct": mine.get("weight_pct"),
                    "peers": [
                        {
                            "symbol": row.get("symbol"),
                            "name": row.get("name") or row.get("symbol"),
                            "market": "US",
                            "weight_pct": row.get("weight_pct"),
                        }
                        for row in peer_holdings[:8]
                    ],
                })
            etf = {
                "status": "LIVE" if memberships else (
                    str((raw or {}).get("health", {}).get("status") or "EMPTY")
                    if isinstance(raw, dict) else "MISSING"
                ),
                "source": "SPDR sector ETF holdings",
                "decision_weight": 0,
                "memberships": memberships,
                "blank_reason": (
                    None if memberships else
                    "현재 11개 섹터 ETF 원장에 이 종목 보유관계가 없습니다."
                ),
            }

        linked_sec = full_surface.get("linked_ideas")
        linked_rows = linked_sec.get("rows") if isinstance(linked_sec, dict) else []
        linked_rows = linked_rows if isinstance(linked_rows, list) else []
        linked_for_symbol = [
            row for row in linked_rows
            if isinstance(row, dict)
            and code in {
                str(row.get("symbol") or "").upper(),
                str(row.get("source_symbol") or "").upper(),
                str(row.get("target_symbol") or "").upper(),
            }
        ]

        return JSONResponse({
            "ok": True,
            "schema_version": "stock_relations.v1",
            "authority": "READ_ONLY_RELATION_PROJECTION",
            "center": center_public,
            "sector": sector,
            "ownership": ownership,
            "news": news,
            "etf": etf,
            "linked_ideas": {
                "status": (
                    str(linked_sec.get("status") or "UNKNOWN")
                    if isinstance(linked_sec, dict) else "MISSING"
                ),
                "count": len(linked_for_symbol),
                "rows": linked_for_symbol[:8],
                "blank_reason": (
                    linked_sec.get("blank_reason")
                    if isinstance(linked_sec, dict) else
                    "linked_ideas 구획이 없습니다."
                ),
            },
            "caveats": [
                "같은 섹터/ETF/기사/보고자 관계는 인과관계나 매매신호가 아닙니다.",
                "뉴스 관계는 동일 원문 URL이 여러 종목에 귀속된 경우만 표시합니다.",
                "ETF 관계는 관측축이며 decision_weight=0입니다.",
            ],
        })

    @app.get("/api/desk/methodology")
    def desk_methodology() -> JSONResponse:
        """지도 해설이 읽는 방법론 라이브 계약 — 임계·가중·어휘를 **실코드에서** 조립한다.

        해설 화면이 숫자를 자기 HTML 에 적어 두면 코드가 바뀐 순간 거짓 해설이 되므로, 값의
        출처를 계층 모듈 하나로 유지하고 화면은 이 응답만 읽는다. 판독 전용(계산·쓰기·주문 0).
        한 계층 조립이 실패해도 그 서브트리만 ``error`` 로 비고 나머지는 그대로 나간다.
        """
        return JSONResponse(build_desk_methodology())

    @app.get("/dev", response_class=HTMLResponse)
    def dev_page() -> HTMLResponse:
        """운영/개발 페이지 — 데몬 PID 생사 + 실시간 로그 테일(표시 전용·프로세스 제어 없음)."""
        return HTMLResponse(_DEV_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/api/dev/status")
    def dev_status() -> JSONResponse:
        return JSONResponse(dev.status())

    @app.get("/api/dev/logs")
    def dev_logs(name: str = "trade_runner", lines: int = 200) -> JSONResponse:
        return JSONResponse(dev.log_tail(name, lines))

    @app.get("/api/ops")
    def ops_status() -> JSONResponse:
        """OS 프로세스·pidfile·heartbeat 교차검증 운영 진실(read-only·구획별 fail-soft).

        W13 §3: 이 응답은 **OS 프로세스 전수 스캔**이라 실측 0.88~2.14초인데 전 화면이 15초마다
        폴링했다(인벤토리 §6). 값이 초 단위로 바뀌는 축이 아니므로 서버가 :data:`_OPS_TTL_SECONDS`
        동안 재사용한다. 조작(POST /api/control/*) 직후에는 캐시를 버려 버튼과 배지가 어긋나지
        않게 한다 — 캐시가 "정지시켰는데 여전히 가동 중"을 몇 초 보여주면 안 된다.
        """
        payload, age = _ops_snapshot_cached()
        return JSONResponse(payload, headers={
            "Cache-Control": f"max-age={int(_OPS_TTL_SECONDS)}",
            "X-Ops-Cache-Age-Ms": str(int(age * 1000)),
        })

    @app.get("/progress", response_class=HTMLResponse)
    def progress_page() -> HTMLResponse:
        """계층별 실증 진행 페이지(SH-8.2) — 코드·git·산출파일 직독(plan.md 등 손기록 비참조)."""
        return HTMLResponse(_PROGRESS_TEMPLATE.read_text(encoding="utf-8"))

    @app.get("/api/progress")
    def progress_status() -> JSONResponse:
        """계층별 실증 + 결함 후보 + 계측 완결성(read-only·60s TTL 캐시)."""
        return JSONResponse(progress.report())

    def _surface_usdkrw(payload: dict) -> tuple[Decimal | None, str | None]:
        """Live USD/KRW already on the snapshot. Dashboard never fetches FX itself."""
        night = payload.get("kr_night_live")
        if isinstance(night, dict):
            raw = night.get("usdkrw")
            if not isinstance(raw, bool) and isinstance(raw, (int, float)) and raw > 0:
                return Decimal(str(raw)), "kr_night_live"
        macro = payload.get("macro_kr")
        indicators = macro.get("indicators") if isinstance(macro, dict) else None
        if isinstance(indicators, list):
            for row in indicators:
                if not isinstance(row, dict) or row.get("key") != "usdkrw":
                    continue
                try:
                    value = Decimal(str(row.get("value")))
                except (InvalidOperation, ArithmeticError, TypeError, ValueError):
                    continue
                if value.is_finite() and value > 0:
                    return value, "macro_kr.usdkrw"
        return None, None

    def _overlay_live_toss_lane(payload: dict) -> dict:
        """Desk keeps the surface lock, so Toss poller cannot rewrite it.

        Re-read the isolated broker file on every surface GET.  No Toss credentials.
        Missing file leaves the exported lane unchanged so tests and offline
        snapshots are not forced to NOT_WIRED.

        S13 ④: ``SurfaceReader.state()`` 가 같은 파일이면 **같은 섹션 객체**를 재사용하므로 여기서
        입력을 제자리 변형하면 그 레인이 다음 요청·다른 라우트(조언 사실시트 포함)로 새어 나간다.
        읽은 것은 그대로 두고 바꾸는 두 층(``positions``·``lanes``)만 복사해 새 문서를 만든다.
        """
        snapshot_path = external_broker_snapshot_path(state_dir)
        if not snapshot_path.is_file():
            return payload
        positions = payload.get("positions")
        if not isinstance(positions, dict):
            return payload
        positions = dict(positions)
        lanes = positions.get("lanes")
        lanes = dict(lanes) if isinstance(lanes, dict) else {}
        positions["lanes"] = lanes
        payload = {**payload, "positions": positions}
        lane = build_external_positions_lane(snapshot_path, now=datetime.now(UTC))
        apply_live_quotes_to_lane(lane, quotes_snapshot(state_dir))
        attach_external_position_reviews(
            lane, state_dir=state_dir, observe_dir=observe_dir,
        )
        lane["pnl_windows"] = summarize_pnl_windows(learning_dir)
        usdkrw, fx_source = _surface_usdkrw(payload)
        history = build_order_history_view(load_toss_orders(state_dir), usdkrw=usdkrw)
        history["fx_source"] = fx_source
        lane["usdkrw"] = history.get("usdkrw")
        lane["fx_source"] = fx_source
        lane["order_history"] = history
        lane["orders"] = (history.get("periods") or {}).get("all", {}).get("items") or []
        # 매매복기(설계 2.21.8): 같은 체결 목록을 당시 저장된 계획 근거(후보·시나리오·브리핑)와
        # exact identity 로 조인한다. additive — 기존 order_history/orders 키는 건드리지 않는다.
        # 판독 전용이라 실패해도 계좌 화면 자체는 살려야 한다(원장·시세 축이 복기와 독립).
        try:
            lane["plan_review"] = build_plan_review(
                lane["orders"],
                state_dir=state_dir,
                observe_dir=observe_dir,
                us_candidates_dir=resolved_us_candidates_dir,
            )
        except (OSError, ValueError, TypeError) as exc:
            lane["plan_review"] = {
                "schema_version": PLAN_REVIEW_SCHEMA_VERSION,
                "fill_count": 0, "counts": {}, "behavior_counts": {},
                "behavior_unsupported": {}, "rows": [],
                "evidence_errors": (), "briefing_present_count": 0,
                "blank_reason": f"계획 준수 복기를 만들지 못했습니다: {exc}"[:300],
            }
        # W13 §2-6: 국장·미장 혼재 표를 시장별로 나눈 **추가** 블록(기존 items/cash/totals 키는
        # 그대로 — 구 화면 무회귀). 합산은 환율이 있을 때만 내고 없으면 사유를 낸다.
        lane["by_market"] = build_account_by_market(lane)
        lanes["MANUAL_EXTERNAL"] = lane
        return payload

    @app.get("/api/surface")
    def surface_state() -> JSONResponse:
        """운영표면 단일 스냅샷 전체(시스템/성과/포지션/시나리오/워치리스트/후보). 봇 off=마지막 스냅샷."""
        payload = surface.state()
        if isinstance(payload, dict) and payload.get("schema_version") == "surface_snapshot.v1":
            return JSONResponse(_overlay_live_toss_lane(payload))
        return JSONResponse(payload)

    @app.get("/api/desk/surface/screens")
    def desk_surface_screens() -> JSONResponse:
        """화면별 섹션 계약(W13 §3) — 클라이언트가 ``?sections=`` 를 조립하는 SSOT.

        화면이 자기 섹션 목록을 HTML 에 적어 두면 서버가 섹션을 옮길 때 그 화면만 조용히 빈칸이
        된다. 목록은 여기 하나이고 화면은 이 응답을 읽어 요청을 만든다.
        """
        return JSONResponse({
            "schema_version": "desk_surface_screens.v1",
            "projection": SURFACE_SECTION_PROJECTION,
            "always_keys": list(_SURFACE_ALWAYS_KEYS),
            "known_sections": list(_SURFACE_SECTION_KEYS),
            "screens": {name: list(keys) for name, keys in SCREEN_SECTIONS.items()},
        })

    @app.get("/api/desk/surface")
    def desk_surface_state(sections: str | None = None) -> JSONResponse:
        """Desk boot projection.

        S13-1/2 이후 **정본 스냅샷 자체가** 봉·브리핑 이력 본문을 싣지 않아 사이드카는 정본과 같은
        형상이다(사이드카는 여전히 별도 파일이라 producer 교체 중에도 데스크가 완결 문서를 본다).
        본문은 전용 판독기가 소유한다: 봉 = ``/api/stock/chart``·``/latest`` · 이력 = MarketBriefStore.

        W13 §3: ``?sections=a,b`` 로 **화면별 부분 요청**을 지원한다(화이트리스트 =
        ``_SURFACE_SECTION_KEYS``). 미지 키는 400 이고(오타가 조용한 빈칸이 되지 않게),
        파라미터 미지정은 종전과 **byte 동일**한 전체 문서다(하위호환).
        """
        requested: list[str] | None = None
        if sections is not None:
            requested, unknown = _parse_surface_sections(sections)
            if unknown:
                return JSONResponse({
                    "ok": False,
                    "error_code": "UNKNOWN_SURFACE_SECTION",
                    "error": f"알 수 없는 surface 섹션: {', '.join(unknown)}",
                    "known_sections": list(_SURFACE_SECTION_KEYS),
                }, status_code=400)
        payload = desk_surface.state()
        sidecar_path = desk_surface_snapshot_path(Path(surface_snapshot_path).parent)
        try:
            sidecar_current = (
                sidecar_path.stat().st_mtime_ns
                > Path(surface_snapshot_path).stat().st_mtime_ns
            )
        except OSError:
            sidecar_current = False
        def _served(document: dict) -> JSONResponse:
            # 섹션 투영은 **마지막** 단계다 — 폴백 선택·토스 오버레이가 끝난 같은 문서에서 잘라야
            # 부분 요청과 전체 요청이 같은 사실을 본다.
            if requested is None or not isinstance(document, dict):
                return JSONResponse(document)
            return JSONResponse(project_surface_sections(document, requested))

        if (
            sidecar_current
            and isinstance(payload, dict)
            and payload.get("data_status") == "live"
        ):
            return _served(_overlay_live_toss_lane(payload))
        # Upgrade/crash-safe fallback while the producer has not written the matching sidecar yet.
        full = surface.state()
        if isinstance(full, dict) and full.get("schema_version") == "surface_snapshot.v1":
            return _served(build_desk_surface_projection(_overlay_live_toss_lane(full)))
        return _served(payload)

    @app.get("/api/desk/briefing")
    def desk_briefing_state() -> JSONResponse:
        """Briefing-only boot payload; non-brief views load the full Desk projection lazily."""
        payload = desk_surface.state()
        sidecar_path = desk_surface_snapshot_path(Path(surface_snapshot_path).parent)
        try:
            sidecar_current = (
                sidecar_path.stat().st_mtime_ns
                > Path(surface_snapshot_path).stat().st_mtime_ns
            )
        except OSError:
            sidecar_current = False
        if (
            sidecar_current
            and isinstance(payload, dict)
            and payload.get("data_status") == "live"
        ):
            return JSONResponse(
                build_briefing_surface_projection(payload)
            )
        full = surface.state()
        if isinstance(full, dict) and full.get("schema_version") == "surface_snapshot.v1":
            return JSONResponse(
                build_briefing_surface_projection(full)
            )
        return JSONResponse(payload)

    @app.post("/api/desk/trader-advice")
    def desk_trader_advice(body: dict) -> JSONResponse:
        """현재 surface 전체 → 카탈로그 일치 시나리오만 논평하는 ADVISORY_ONLY 산출."""
        try:
            advice, cached = trader_advise(
                surface.state(), state_dir=state_dir, force=body.get("force") is True,
            )
        except (OSError, ValueError) as exc:
            return JSONResponse({"ok": False, "error_code": "SURFACE_INVALID",
                                 "error": str(exc)[:400]}, status_code=500)
        except TraderAdviceUnavailable as exc:
            return JSONResponse({"ok": False, "error_code": "ADVISOR_UNAVAILABLE",
                                 "error": str(exc)[:400]}, status_code=502)
        return JSONResponse({
            "ok": True, "execution_authority": "ADVISORY_ONLY",
            "advice": advice, "cached": cached,
            "generated_at": advice.get("generated_at_utc"), "model": advice.get("model"),
            "elapsed_sec": advice.get("elapsed_sec"),
        })

    # W0(2026-07-18): 구 섹션별 라우트 6종(/api/status·watchlist·positions·scenarios·scan·sector_rs)
    # 제거 — 프론트 호출 전무(감사 실측: index.html API 맵에 부재·grep 0건)였고, 전부 /api/surface
    # 한 방의 부분집합이라 죽은 표면이었다(원칙 D dead 금지·표면적 축소).

    @app.get("/api/alerts")
    def alerts() -> JSONResponse:
        """운영 알림 — 표면 스냅샷에서 **판정 가능한** 위험만(kill·원장경로·신선도·구획손상·폴백)."""
        return JSONResponse(derive_alerts(surface.state()))

    @app.get("/api/owner_requests")
    def owner_requests_state() -> JSONResponse:
        """owner 요청 채널 — ``data/observe/owner_requests.json`` 직독(재계산 0 · 네트워크 0).

        생산자 = 분석 워커의 ``_refresh_owner_requests`` 슬롯(봇이 못 하고 사람만 할 수 있는 일:
        MDC 로그인 세션 CSV 재수집·발행처 약관 확인 등). 이 라우트는 그 원장을 투영만 하며
        요청을 만들거나 해소하지 않는다 — 해소는 생산자가 "더 이상 발화하지 않음"으로 판정한다.
        파일 부재(``MISSING``)와 손상(``UNREADABLE``)은 서로 다른 사유로 나간다(빈 카드 위장 금지)."""
        from stockbot.surface.owner_requests import load_owner_requests, project_owner_requests

        return JSONResponse(project_owner_requests(load_owner_requests(observe_dir)))

    @app.get("/api/event_window_cohort")
    def event_window_cohort_state() -> JSONResponse:
        """이벤트 창 코호트 — ``data/observe/event_window_cohort.json`` 직독(재계산 0 · 네트워크 0).

        생산자 = 분석 워커의 ``_run_event_window_cohort_once`` 슬롯(하루 1회). L4 가 진입마다
        남긴 창 스탬프(``entry_meta.event_window``)를 청산 원장과 맞춰 **창 안/밖 진입의 net R**
        을 비교한 결과다. 표본이 하한 미만이면 리포트 자체가 ``UNDETECTABLE_AT_THIS_N`` 이고 이
        라우트는 그것을 그대로 싣는다 — 부분 표본의 평균을 결론처럼 보이게 하지 않는다.
        파일 부재(``MISSING``)·손상(``UNREADABLE``)·구스키마(``UNSUPPORTED``)는 서로 다른 사유로
        나간다(빈 카드 위장 금지). 이 축의 가중은 0 이며 이 화면도 그것을 바꾸지 않는다."""
        from stockbot.learning.measurement.event_window_cohort import (
            load_event_window_cohort,
            project_event_window_cohort,
        )

        return JSONResponse(project_event_window_cohort(load_event_window_cohort(observe_dir)))

    @app.get("/api/live_session_audit")
    def live_session_audit_state(market: str = "KR", limit: int = 5) -> JSONResponse:
        """실가동 세션 감사 — 세션·시장별 감사 파일 직독(재계산 0 · 네트워크 0).

        생산자 = 분석 워커의 세션 감사 슬롯(국장 15:40 KST · 미장 16:10 ET 이후 각 1회). 이
        라우트는 판정을 다시 내리지 않고 **그 세션에 이미 내려진 판정**을 최신 순으로 싣는다 —
        판정이 두 곳에서 계산되면 화면과 원장이 다른 말을 한다. 파일 부재와 손상은 서로 다른
        사유로 나간다(빈 카드 위장 금지).
        """
        from stockbot.shared.paths import live_session_audit_dir

        normalized = str(market).upper()
        if normalized not in {"KR", "US"}:
            return JSONResponse(
                {"market": normalized, "sessions": [],
                 "blank_reason": "지원하지 않는 시장입니다."},
                status_code=400,
            )
        capped = max(1, min(int(limit) if str(limit).lstrip("-").isdigit() else 5, 30))
        root = live_session_audit_dir(observe_dir)
        try:
            files = sorted(root.glob(f"{normalized}_*.json"), reverse=True)[:capped]
        except OSError as exc:
            return JSONResponse({
                "market": normalized, "sessions": [],
                "blank_reason": f"감사 기록 폴더를 읽지 못했습니다 — {type(exc).__name__}.",
            })
        sessions: list[dict] = []
        unreadable: list[str] = []
        for path in files:
            try:
                payload = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, UnicodeDecodeError, ValueError):
                unreadable.append(path.name)
                continue
            if isinstance(payload, dict):
                sessions.append(payload)
            else:
                unreadable.append(path.name)
        blank_reason = None
        if not sessions:
            blank_reason = (
                "감사 기록이 손상돼 읽지 못했습니다 — " + ", ".join(unreadable)
                if unreadable else
                "아직 감사한 세션이 없습니다 — 장이 닫힌 뒤(국장 15:40·미장 다음날 새벽) 처음 생성됩니다."
            )
        elif unreadable:
            blank_reason = "일부 감사 기록이 손상됐습니다 — " + ", ".join(unreadable)
        return JSONResponse(
            {"market": normalized, "sessions": sessions, "blank_reason": blank_reason}
        )

    @app.get("/api/us/scan")
    def us_scan_state() -> JSONResponse:
        """미장 후보 패널 — 최신 US candidate.v1 직독(앱 워커 PRE/AFTER 자동 스캔)."""
        return JSONResponse(us_observe.state())

    @app.get("/api/market/vix_term")
    def vix_term_state() -> JSONResponse:
        """W4-P0a 변동성 기간구조 소축 — ``data/observe/vix_term_structure.json`` 직독.

        생산자 = 데스크 시장 데이터 refresh 의 ``vix_term_structure`` isolate(1h cadence).  이
        라우트는 그 durable 관측을 **재계산 0·네트워크 0** 으로 투영만 한다 — 러너 스냅샷을 거치지
        않으므로 봇-off 에서도 같은 파일을 같은 방식으로 읽는다.  투영 규칙(소축 키 순서·낡음
        판정 36h)의 SSOT 는 생산자 모듈의 ``project_for_facts`` 이고 여기서 재구현하지 않는다.
        파일 부재·낡음은 ``status``/``blank_reason`` 으로 그대로 나간다(빈 카드 위장 금지)."""
        from stockbot.markets.us.sources.vix_term_structure import (
            load_term_structure,
            project_for_facts,
        )

        payload = project_for_facts(load_term_structure(observe_dir))
        # 손상 파일의 리터럴 NaN 토큰은 read_json_or_none 을 통과하는데 JSONResponse(allow_nan=
        # False)가 그때 500 을 낸다 — 카드 하나의 결손이 라우트 전체를 죽이지 않게 걸러 낸다.
        return JSONResponse({
            key: (None if isinstance(value, float) and not math.isfinite(value) else value)
            for key, value in payload.items()
        })

    @app.get("/api/us/sector_etf_holdings")
    def us_sector_etf_holdings_state() -> JSONResponse:
        """W11-A 섹터 ETF 보유종목 관측 — ``data/us/state/us_sector_etf_holdings.json`` 직독.

        생산자 = 분석 워커의 ``_run_us_sector_etf_holdings_once`` 슬롯(SPDR 11펀드 · 하루 1회).
        이 라우트는 **관측치와 불일치 계량만** 투영한다(재계산 0 · 네트워크 0). 섹터 소속 판정의
        SSOT 는 여전히 NASDAQ 스크리너이며, 여기 값으로 소속을 바꾸지 않는다(``decision_weight``
        0 · ``role`` 이 그 사실을 싣는다). 보유종목 전량은 원장 파일이 계속 소유하고 화면에는
        펀드별 요약·불일치 목록만 낸다(스냅샷 비대화 방지). 파일 부재(슬롯 미가동·약관 OFF)와
        손상은 각각 다른 ``status``·사유로 나간다(빈 카드 위장 금지)."""
        from stockbot.shared.paths import us_sector_etf_holdings_path

        path = us_sector_etf_holdings_path(resolved_us_state_dir)
        if not path.exists():
            return JSONResponse({
                "status": "MISSING",
                "blank_reason": (
                    "섹터 ETF 보유종목 관측이 없습니다 — 수집 슬롯(us_sector_etf_holdings) "
                    "미가동이거나 발행처 약관 확인 전(기본 OFF)입니다."
                ),
                "funds": [], "disagreements": [], "as_of": None,
            })
        try:
            payload = read_json_or_none(path)
        except (OSError, ValueError):
            payload = None
        if not isinstance(payload, dict) or payload.get("schema") != "us_sector_etf_holdings.v1":
            return JSONResponse({
                "status": "BROKEN",
                "blank_reason": "섹터 ETF 보유종목 관측 파일을 계약으로 읽을 수 없습니다.",
                "funds": [], "disagreements": [], "as_of": None,
            })
        comparison = payload.get("comparison")
        comparison = comparison if isinstance(comparison, dict) else {}
        per_fund = comparison.get("per_fund")
        per_fund = per_fund if isinstance(per_fund, list) else []
        funds = [
            {
                "fund_ticker": fund.get("fund_ticker"),
                "fund_name": fund.get("fund_name"),
                "as_of": fund.get("as_of"),
                # 보유 **목록**은 원장이 소유한다 — 화면에는 건수만(스냅샷·응답 비대화 방지).
                "holding_count": fund.get("holding_count"),
            }
            for fund in (payload.get("funds") or [])
            if isinstance(fund, dict)
        ]
        return JSONResponse({
            "status": str((payload.get("health") or {}).get("status") or "OK"),
            "as_of": payload.get("generated_at_utc"),
            "utc_date": payload.get("utc_date"),
            "source": payload.get("source"),
            "attribution": payload.get("attribution"),
            "license": payload.get("license"),
            "role": payload.get("role"),
            "decision_weight": payload.get("decision_weight"),
            "funds": funds,
            # 불일치 계량 = 펀드별 최빈 NASDAQ 라벨 대비 이탈 수(손수 만든 대응표 없음).
            "disagreements": [
                {
                    "fund_ticker": row.get("fund_ticker"),
                    "modal_sector": row.get("modal_sector"),
                    "holdings": row.get("holdings"),
                    "labeled": row.get("labeled"),
                    "unlabeled": row.get("unlabeled"),
                    "disagree": row.get("disagree"),
                    "label_counts": row.get("label_counts"),
                }
                for row in per_fund
            ],
            "disagree_total": comparison.get("disagree_total"),
            "labeled_total": comparison.get("labeled_total"),
            "unlabeled_total": comparison.get("unlabeled_total"),
            "multi_fund_symbols": comparison.get("multi_fund_symbols"),
            "comparison_basis": comparison.get("basis"),
            "comparison_status": comparison.get("status"),
            "blank_reason": (
                comparison.get("blank_reason")
                if not per_fund else None
            ),
            "health": payload.get("health"),
        })

    @app.get("/api/us/screen")
    def us_screen_state() -> JSONResponse:
        """US-1 미장 횡단면 펀더멘털 스크린 — 최신 등재일 상위 N + 축별 분해 + forward 등록 상태.

        소스 = ``data/us/observe/core_screen/US_<date>.json`` (스크린) +
        ``data/us/learning/us_core_screen_forward.json`` (판정 계약·예측 등록). 둘 다 **읽기 전용**
        이고 재계산 0이다. 스냅샷 부재는 ``MISSING``·손상은 ``UNREADABLE`` 로 정직 반환한다
        (빈 표 위장 금지). 정산은 미구현이며 그 사유가 ``forward.settlement_blank_reason`` 에
        그대로 실린다 — "측정 0"을 "효과 없음"으로 읽지 않게 하기 위함이다.
        이 라우트는 편입 요청을 만들지 않는다(발굴 목록 · 주문·쓰기 능력 0)."""
        return JSONResponse(us_core_screen.state())

    @app.get("/api/us/shadow_perf")
    def us_shadow_perf_state() -> JSONResponse:
        """미장 shadow 실매매 성과 — US counterfactual trade_events(net_usd) + us_shadow_book 집계:
        오픈 포지션·청산 피드·KPI(net USD 합·승률·청산수). 통화=USD·net 반영. 러너 미가동 시
        available=False(offline-honest)."""
        return JSONResponse(us_shadow_perf.state())

    @app.get("/api/shadow")
    def shadow_state() -> JSONResponse:
        """주식봇 섀도우/성과: 페이퍼 원장 집계 + reject_tracker forward 측정(read-only)."""
        return JSONResponse(shadow.state())

    @app.get("/api/tag_edge")
    def tag_edge_state() -> JSONResponse:
        """S12-a 태그 forward edge — 일자 층화 CMH + BHY FDR q 로 **가중 자격**을 가르는 측정 표면.

        소스 = EOD verdict 슬롯(분석 워커 ``_run_eod_verdict_once`` → ``scripts/run_eod_verdict.py``)
        이 낸 ``data/learning/verdict_reports/<market>_edge_<date>.json`` 의 ``tag_edges`` 섹션.
        읽기 전용 passthrough(재계산 0) — 유의 판정·정렬은 생산자가 소유한다.

        ``significant`` 는 **스크리닝 플래그**이지 증명된 edge 가 아니다(리포트의 ``caveats`` 를 그대로
        싣는 이유). 슬롯 미산출은 ``offline``·손상은 ``unreadable``·섹션 실패는 ``blank_reason`` 으로
        정직 반환한다(빈 표 위장 금지). 이 라우트는 태그 가중을 바꾸지 않는다(주문·쓰기 능력 0)."""
        return JSONResponse(shadow.tag_edge())

    @app.get("/api/shadow_perf")
    def shadow_perf_state() -> JSONResponse:
        """주식봇 실매매(반사실) 성과 — Gen2 trade_events(counterfactual) 집계: P&L 시계열·KPI·오픈/청산·
        archetype별. gross 전용(비용 D2 미배선·net=None 정직). 봇 미가동 시 available=False(offline-honest)."""
        return JSONResponse(shadow_perf.state())

    @app.get("/api/portfolio")
    def portfolio_state() -> JSONResponse:
        """KP-4.2 운용 계기판 — 원화 NAV(시가평가)·자본곡선·성분분해(기초→실현→미실현→기말)·집중도.

        소스 = KP-2a 자본곡선 원장(``data/learning/equity_curve/<mode>.json``) + 표면 스냅샷의
        ``positions.rows``/``performance``. 재계산 0(원장 값 passthrough)이고, 원장 부재는
        ``MISSING``·손상은 ``BROKEN`` 으로 정직 반환한다(0 위장·빈 정상 위장 금지)."""
        body = portfolio.state()
        body["us_targets"] = us_portfolio_state(
            resolved_us_state_dir, resolved_us_ledger_dir
        )
        return JSONResponse(body)

    @app.get("/api/regime_plan")
    def regime_plan_state() -> JSONResponse:
        """DK-17 국면 포트폴리오 플랜 — 판정(국면)·목표 배치(공격/코어/현금)·전이 트리거·
        선행 포지셔닝 조언 직독. producer = 분석 워커 슬롯(기영속 파일 조립·재계산 0).
        ADVISORY_ONLY — 이 라우트는 편입 요청·주문을 만들지 않는다. 부재 MISSING·손상 UNREADABLE 정직."""
        return JSONResponse(regime_plan.state())

    @app.get("/api/position_narrative")
    def position_narrative_state(position_id: str | None = None) -> JSONResponse:
        """DK-18 S7 D4 보유 포지션 서술 — "왜 들어갔나 / 어떤 시나리오였나"를 원장 사실로만 푼다.

        조립기 = ``trade.application.position_narrative``(순수 함수·LLM 무접촉). 이 라우트는
        표면 스냅샷 보유행 + 그 행에 이미 붙은 ``_position_detail`` + **진입 당시 identity 가 맞는**
        후보 행 + core 리뷰 행을 먹여 6섹션(ENTRY_RATIONALE·ORIGINAL_SCENARIO·CURRENT_STATE·
        INVALIDATION·NEXT_ACTION·R_PROGRESS)을 그대로 돌려준다 — 재계산 0·문장 생성 0.

        ``position_id`` 를 주면 그 1건만 돌려주고, 없으면 국장 봇 장부 + 미장 본장부 + 미장
        비교군(arm 별 분리 표기)의 전 보유를 돌려준다. 부재는 ``MISSING``·미발견은 ``NOT_FOUND``·
        스냅샷 손상은 ``BROKEN`` 으로 사유와 함께 정직 반환한다(빈 정상 위장·접어 숨기기 금지).

        권한 = **ADVISORY_ONLY** — 이 라우트는 주문·편입·요청을 만들지 않고 파일을 쓰지 않는다."""
        return JSONResponse(position_narratives.state(position_id))

    @app.get("/api/core_screen")
    def core_screen_state() -> JSONResponse:
        """SC-2 장기 편입 후보 스크린 — 최신 등재일 상위 N + 축별 분해 + forward 판정 상태.

        소스 = ``data/observe/core_screen/<market>_<date>.json`` (스크린) +
        ``data/learning/core_screen_forward.json`` (측정). 둘 다 **읽기 전용**이고 재계산 0이다.
        스냅샷 부재는 ``MISSING``·손상은 ``UNREADABLE`` 로 정직 반환한다(빈 표 위장 금지).
        이 라우트는 편입 요청을 만들지 않는다 — 편입 경로는 분석 → ``/api/portfolio/jobs`` 하나뿐."""
        return JSONResponse(core_screen.state())

    @app.get("/api/candidate_grade_forward")
    def candidate_grade_forward_state() -> JSONResponse:
        """S9(d) 후보 등급 A/B/C·역행 강도 태그 forward 정산 — 등급별 표본·평균·rank-IC·상대수익.

        소스 = ``data/learning/candidate_grade_forward.json`` (생산자 = 분석 워커 정산 슬롯이
        S7(b) 가 후보 파일에 **동결한 판정 계약**대로 잰 결과). 읽기 전용·재계산 0이다.
        계약이 정한 월 독립관측(12)에 못 미치면 ``verdict.status=INSUFFICIENT_SAMPLE`` 과 진행도를
        그대로 낸다 — 부분 표본으로 방향을 말하지 않고, 등급 가중은 계속 0이다.
        부재·손상은 ``available=false`` + 사유로 정직 반환한다(빈 표 위장 금지)."""
        return JSONResponse(candidate_grade_forward.state())

    @app.get("/api/direction_grade")
    def direction_grade_state(market: str | None = None) -> JSONResponse:
        """W6-b/W6-g 종목 상대방향 등급의 2팔 정산(KR·US) — 판정과 그 판정의 근거만.

        소스 = ``data/learning/stock_direction_grade_forward.json`` ·
        ``data/us/learning/us_stock_direction_grade_forward.json`` (생산자 = 분석 워커의 등급
        정산 슬롯이 하루 1회 재생). 파일 직독·재계산 0·네트워크 0·GET 전용이다.

        표시 계약: 이 축은 **확률을 산출하지 않는다**(횡단면 상대 순위와 그 사후 정산뿐).
        ``UNDETECTABLE_AT_THIS_N`` 이면 진행도만 내고 부분 표본의 IC·수익 수치는 싣지 않으며,
        ``PASS``/``FAIL`` 일 때만 두 팔의 실측치·꼬리·규모별 IC·비용 모델이 실린다. 소급 표본
        건수(생존편향)와 가중 0 은 판정과 무관하게 항상 낸다. 부재·손상은 ``available=false`` +
        사유로 정직 반환한다(빈 표 위장 금지)."""
        wanted = (market or "").strip().upper()
        if wanted and wanted not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        return JSONResponse(direction_grade.state(wanted or None))

    @app.get("/api/stock/chart")
    def stock_chart_data(
        symbol: str,
        bar_set_id: str | None = None,
        interval: str | None = None,
        workspace_id: str | None = None,
        candidate_id: str | None = None,
        match_set_id: str | None = None,
        scenario_id: str | None = None,
        scenario_revision: str | None = None,
        position_id: str | None = None,
    ) -> JSONResponse:
        """Return only the exact ChartSeries pinned by the selected decision context.

        ``interval`` picks which pinned series of that symbol (기본 ``1d`` 일봉 · 장중
        ``1m``/``5m``/``15m``). bar_set_id 는 그대로 필수다 — interval 만으로는 어떤 revision 인지
        결정되지 않는다.
        """
        return JSONResponse(stock_chart.candles(
            symbol,
            bar_set_id=bar_set_id,
            interval=interval,
            workspace_id=workspace_id,
            candidate_id=candidate_id,
            match_set_id=match_set_id,
            scenario_id=scenario_id,
            scenario_revision=scenario_revision,
            position_id=position_id,
        ))

    @app.get("/api/stock/chart/latest")
    def latest_stock_chart_data(
        symbol: str,
        market: str,
        interval: str | None = None,
        decision_bar_set_id: str | None = None,
    ) -> JSONResponse:
        """Return the latest durable chart pointer for display only.

        Candidate/analysis/scenario identities remain pinned to their immutable revision.  This
        route exists only so the desk does not mistake an old decision revision for the newest
        collected candle series.
        """
        return JSONResponse(stock_chart.latest_candles(
            symbol,
            market=market,
            interval=interval,
            decision_bar_set_id=decision_bar_set_id,
        ))

    @app.get("/api/stock/chart/live")
    def stock_chart_live(symbol: str, market: str = "KR") -> JSONResponse:
        """분석 워커의 KR/US 실시간 1분봉을 exact market+symbol로 판독한다.

        KIS 호출·자격증명은 이 프로세스에 없다. 파일 부재와 손상을 서로 다른 typed absence로
        돌려 화면이 "거래 없음"이나 정상 빈 차트로 오독하지 않게 한다.
        """
        raw = read_json_state(live_chart_bars_path(state_dir))
        base = {"available": False, "series": None}
        if raw is JsonStateRead.UNREADABLE:
            return JSONResponse({**base, "error": "LIVE_STATE_UNREADABLE"})
        board = str(market).strip().upper()
        code = str(symbol).strip().upper()
        if board not in {"KR", "US"}:
            return JSONResponse({**base, "error": "SERIES_NOT_FOUND"})
        rows = raw.get("series") if isinstance(raw, dict) else None
        rows = rows if isinstance(rows, list) else []
        row = next((item for item in rows if isinstance(item, dict)
                    and item.get("market") == board and item.get("symbol") == code), None)
        live_row = (
            project_live_series_freshness(row, now=datetime.now(UTC))
            if isinstance(row, dict) else None
        )

        # On-demand analysis stores official NXT minute history in an observe-layer display file.
        # It is deliberately separate from KRX decision ChartSeries, so indicators/order evidence
        # cannot be polluted by an extended-session print.
        extended = read_json_state(display_extended_chart_path(observe_dir, board, code))
        extended_row = (
            extended
            if isinstance(extended, dict)
            and extended.get("schema_version") == "display_extended_chart.v1"
            and extended.get("market") == board and extended.get("symbol") == code
            else None
        )
        if live_row is None and extended_row is None:
            return JSONResponse({
                **base,
                "error": "LIVE_STATE_MISSING" if raw is JsonStateRead.MISSING else "SERIES_NOT_FOUND",
            })
        combined = dict(live_row or {
            "market": board, "symbol": code, "interval": "1m",
            "source": extended_row.get("source") if extended_row else "unknown",
            "as_of_utc": extended_row.get("as_of_utc") if extended_row else None,
            "freshness": "HISTORICAL", "age_sec": None,
        })
        by_time: dict[str, dict] = {}
        if extended_row is not None:
            for item in extended_row.get("bars") or []:
                if isinstance(item, dict) and isinstance(item.get("time"), str):
                    by_time[item["time"]] = item
        if live_row is not None:
            for item in live_row.get("bars") or []:
                if isinstance(item, dict) and isinstance(item.get("time"), str):
                    by_time[item["time"]] = item
        combined["bars"] = [by_time[key] for key in sorted(by_time)]
        combined["bar_count"] = len(combined["bars"])
        combined["history_source"] = extended_row.get("source") if extended_row else None
        return JSONResponse({"available": True, "series": combined, "error": None})

    @app.get("/api/observation_history")
    def observation_history(date: str | None = None) -> JSONResponse:
        """관찰 이력(DASH-4): 후보별 일별 미진입 사유 누적(read-only). date 미지정=오늘 KR 거래일."""
        return JSONResponse(observation.state(date))

    @app.get("/api/eod_review")
    def eod_review_state() -> JSONResponse:
        """S12-a2 장마감 회고: 당일 매매 복기·자가비판·owner 보완요청(read-only·표시 전용).
        생산자 미실행 = offline, 청산 0건 = live+사유. 어떤 판정 축도 이 값을 읽지 않는다."""
        return JSONResponse(eod_review.state())

    # ── S3-c 자본·회고·이벤트 3표면 (STR-1·STR-8·STR-9) ────────────────────────────────
    # reader 클래스를 만들지 않고 파일을 직독하는 이유: 세 라우트 전부 **producer 가 이미 완성한
    # JSON 1건**을 그대로 돌려주는 자리라 투영 로직이 0 이다(app 모듈 도입부 설계 노트와 동형).
    # 표면은 여전히 무주문·무키다 — 읽는 것은 전부 봇 산출물이다.

    @app.get("/api/capital")
    def capital_state() -> JSONResponse:
        """STR-1 실계좌 자본: 토스 NAV(예수금+보유평가, 원화 환산) vs 명목자본 괴리 + 입금 원장.

        producer = 토스 폴러(``scripts/ops/toss_position_poller.py`` — 유일한 토스 자격증명
        보유 프로세스). 명목자본은 자본곡선 원장의 ``equity_base_krw`` 직독이고, 이 라우트는
        **섀도우 사이징 분모를 바꾸지 않는다**(대표님 결정: 분모 = 명목자본 유지).
        스냅샷 부재 = OFFLINE·NAV 미산출 = 사유 그대로(0 위장 금지).
        """
        from stockbot.portfolio.equity_curve import load_equity_curve
        from stockbot.portfolio.toss_account_ledger import build_capital_view

        nominal: float | None = None
        try:
            curve = load_equity_curve(equity_curve_path, mode="counterfactual")
            if curve.rows:
                base = curve.rows[-1].equity_base_krw
                nominal = float(base) if base and base > 0 else None
        except Exception:      # 원장 부재·손상은 괴리만 비우고 나머지는 그대로 낸다
            nominal = None
        return JSONResponse(build_capital_view(
            learning_dir=learning_dir,
            nominal_equity_krw=nominal,
            nominal_source="equity_curve.equity_base_krw",
        ))

    @app.get("/api/weekly_review")
    def weekly_review_state(date: str | None = None) -> JSONResponse:
        """STR-8 주간 회고(일요일 산출) 직독 — 손실 3분류·준수율·가설 스코어보드·강제 의제.

        ``date`` = 주 끝 날짜(YYYY-MM-DD, 파일명). 미지정이면 최신 1건. 재계산 0 —
        판정은 전부 producer(``learning.measurement.weekly_review``)가 이미 끝냈다.
        """
        root = weekly_review_dir(learning_dir)
        try:
            files = sorted(root.glob("*.json"))
        except OSError:
            files = []
        # 경로 탈출 차단: ``date`` 는 파일명 조각이라 ``../`` 가 섞이면 이 라우트가 임의 JSON
        # 판독기가 된다(state/kill_switch 등). 형식 고정 + **실제 목록 대조** 2중으로 막는다.
        if date is not None and not re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
            return JSONResponse(
                {"status": "BAD_REQUEST", "error": "date must be YYYY-MM-DD"}, status_code=400
            )
        if not files:
            return JSONResponse({
                "schema_version": "weekly_review.v1",
                "status": "OFFLINE",
                "blank_reason": "주간 회고 산출이 아직 없습니다(일요일 슬롯 미실행).",
            })
        if date is not None and date not in {f.stem for f in files}:
            return JSONResponse({
                "schema_version": "weekly_review.v1",
                "status": "NOT_FOUND",
                "blank_reason": f"{date} 주간 회고 산출이 없습니다.",
                "available": [f.stem for f in files],
            }, status_code=404)
        target = (root / f"{date}.json") if date else files[-1]
        body = read_json_or_none(target)
        if not isinstance(body, dict):
            return JSONResponse({
                "schema_version": "weekly_review.v1",
                "status": "UNREADABLE",
                "blank_reason": f"{target.name} 을 읽지 못했습니다.",
            })
        return JSONResponse({**body, "status": "LIVE", "available": [f.stem for f in files]})

    @app.get("/api/data_completeness")
    def data_completeness_state(market: str = "KR", date: str | None = None) -> JSONResponse:
        """DAT-0 요구 입력 완결성 리포트 직독 — 축별 생산자·신선도·채움률과 **결손 사유**.

        producer = ``scripts/run_data_completeness.py`` (조립·판정 전부 그쪽이 소유). 이 라우트는
        판정을 재계산하지 않는다. 산출 부재 = OFFLINE(빈 배열로 "결손 없음"처럼 보이게 하지 않는다).

        **리포트 자체의 신선도**도 같이 낸다: 산출 나이(``report_age_sec``)와 관측 창
        (``window.sessions_observed``)을 싣고, 리포트가 관측한 최신 세션이 달력 최신 완료 세션보다
        오래됐으면 ``status="STALE"`` 이다 — 2주 전 리포트를 LIVE 로 보여주면 화면이 거짓말을 한다.
        """
        if market not in ("KR", "US"):
            return JSONResponse(
                {"status": "BAD_REQUEST", "error": "market must be KR or US"}, status_code=400
            )
        if date is not None and not re.fullmatch(r"\d{4}-\d{2}-\d{2}", date):
            return JSONResponse(
                {"status": "BAD_REQUEST", "error": "date must be YYYY-MM-DD"}, status_code=400
            )
        root = data_completeness_dir(learning_dir)
        try:
            files = sorted(root.glob(f"{market}_*.json"))
        except OSError:
            files = []
        available = [f.stem.split("_", 1)[1] for f in files]
        if not files:
            return JSONResponse({
                "schema_version": DATA_COMPLETENESS_SCHEMA,
                "status": "OFFLINE",
                "market": market,
                "blank_reason": "완결성 리포트 산출이 아직 없습니다(run_data_completeness 미실행).",
            })
        if date is not None and date not in available:
            return JSONResponse({
                "schema_version": DATA_COMPLETENESS_SCHEMA,
                "status": "NOT_FOUND",
                "market": market,
                "blank_reason": f"{market} {date} 완결성 리포트가 없습니다.",
                "available": available,
            }, status_code=404)
        target = (root / f"{market}_{date}.json") if date else files[-1]
        body = read_json_or_none(target)
        if not isinstance(body, dict):
            return JSONResponse({
                "schema_version": DATA_COMPLETENESS_SCHEMA,
                "status": "UNREADABLE",
                "market": market,
                "blank_reason": f"{target.name} 을 읽지 못했습니다.",
            })
        now = datetime.now(UTC)
        age_sec: float | None = None
        generated = body.get("generated_at_utc")
        if isinstance(generated, str):
            try:
                age_sec = round((now - datetime.fromisoformat(generated)).total_seconds(), 1)
            except ValueError:
                age_sec = None
        window = body.get("window") if isinstance(body.get("window"), dict) else {}
        observed = window.get("sessions_observed") if isinstance(window, dict) else None
        latest_observed = observed[-1] if isinstance(observed, list) and observed else None
        calendar_latest = calendar_latest_completed_session(market, now)
        stale = (
            latest_observed is not None
            and calendar_latest is not None
            and latest_observed < calendar_latest
        )
        return JSONResponse({
            **body,
            "status": "STALE" if stale else "LIVE",
            "report_age_sec": age_sec,
            "sessions_observed": observed,
            "calendar_latest_session": calendar_latest,
            "blank_reason": (
                f"리포트의 최신 관측 세션 {latest_observed} 이 달력 최신 완료 세션 "
                f"{calendar_latest} 보다 오래됐습니다(산출 지연)."
            ) if stale else None,
            "available": available,
        })

    @app.get("/api/holding_events")
    def holding_events_state() -> JSONResponse:
        """STR-9 보유 종목 이벤트 캘린더(관리종목·거래정지·실적일·ACCUMULATE 재평가) 직독.

        배당락 축은 소스가 배선돼 있지 않아 ``ABSENT`` + 사유로 나온다 — "이벤트 없음"이 아니다.
        """
        body = read_json_or_none(holding_events_path(state_dir))
        if not isinstance(body, dict):
            return JSONResponse({
                "schema_version": "holding_events.v1",
                "status": "OFFLINE",
                "blank_reason": "보유 이벤트 캘린더 산출이 아직 없습니다(러너 표면 갱신 전).",
            })
        freshness = _holding_events_freshness(body.get("trading_date"))
        return JSONResponse({
            **body,
            "status": freshness["status"],
            "blank_reason": freshness["blank_reason"] or body.get("blank_reason"),
            "freshness": freshness,
        })

    @app.get("/api/us/candidate_grade_forward")
    def us_candidate_grade_forward_state() -> JSONResponse:
        """S11-g US 후보 등급·역행 강도 태그 forward 정산(KR 과 같은 동결 계약, US 원장·09:30 ET 개장).
        소스 = ``data/us/learning/candidate_grade_forward.json``. 등급 실린 US 파일 축적 전엔 blank 사유."""
        return JSONResponse(us_candidate_grade_forward.state())

    @app.get("/api/improvement")
    def improvement_state() -> JSONResponse:
        """봇 발전(P1-4): improvement_loop promotion 기록 — 측정 통과한 가중 후보 증거(read-only)."""
        return JSONResponse({**improvement.state(), "decision_token": improvement_decision_token})

    @app.post("/api/improvement/decision")
    def improvement_decision(
        body: dict,
        x_stockbot_decision_token: str | None = Header(default=None),
    ) -> JSONResponse:
        """승인/수정/반려 감사 마커. 승인도 Shadow trial 동결일 뿐 전략을 자동 변경하지 않는다."""
        if not isinstance(x_stockbot_decision_token, str) or not hmac.compare_digest(
            x_stockbot_decision_token, improvement_decision_token
        ):
            return JSONResponse({"ok": False, "error": "invalid decision token"}, status_code=403)
        try:
            decision = improvement.decide(
                source_file=str(body.get("source_file") or ""),
                expected_source_sha256=str(body.get("source_sha256") or ""),
                config_name=str(body.get("config_name") or ""),
                action=str(body.get("action") or ""),
                reason=str(body.get("reason") or ""),
                edits=body.get("edits") if isinstance(body.get("edits"), dict) else {},
                decided_at=datetime.now(UTC).isoformat(),
            )
        except (OSError, ValueError) as exc:
            return JSONResponse({"ok": False, "error": str(exc)}, status_code=400)
        return JSONResponse({"ok": True, "decision": decision})

    @app.get("/api/cohort")
    def cohort_state() -> JSONResponse:
        """측정 탭(W6-S5): EOD cohort 리포트 — 축별(setup·grade·situation·regimexside) net-R·승률·표본.
        run_eod_cohort.py 최신 리포트 직독(재계산 0). 미실행=offline·구버전 스키마=broken(정직)."""
        return JSONResponse(cohort.state())

    # ── 조작 레이어 B(owner 2026-07-19) — 파일 경계 컨트롤(주문 능력 0·모듈 도크스트링 참조) ──
    _kill_file = (Path(state_dir) / "kill_switch.json").resolve()
    _pause_file = entry_pause_path(state_dir).resolve()
    _control_dir = control_requests_dir(state_dir)

    def _active_state(path: Path, raw: object) -> bool:
        """운영자 컨트롤(kill/진입정지) 표시 판정 — 판정식 SSOT = ``shared.contracts.operator_control``.

        코어 리더(``read_active``/``read_pause_active``)와 **같은 함수**를 쓴다(무키 표면은
        ``stockbot.risk`` 를 import 할 수 없어 계약을 shared 로 올렸다). 손상·비정형 = 파일이
        존재하면 활성(러너의 '동결' 방향과 동일), 부재 = 비활성, 그리고 kill 의 자동 해제
        스탬프(``auto_release_at``)가 지났으면 비활성 — 구 복제본은 그 스탬프를 몰라 이미 풀린
        kill 을 영구히 ACTIVE 로 표시했다(safety-audit S2-1)."""
        return kill_active_from_state(raw, file_exists=path.exists(), now=datetime.now(UTC))

    def _read_control_file(path: Path) -> object:
        """컨트롤 파일 fail-soft 읽기 — read_json_or_none 은 부재만 None(깨진 JSON 은 raise)이라
        손상까지 흡수(None). 손상 여부 판정은 _active_state(존재+비정형 = 보수 True)가 담당."""
        try:
            return read_json_or_none(path)
        except (OSError, ValueError):
            return None

    def _runner_alive() -> bool | None:
        """트레이드 러너 생사 — /dev 페이지와 **같은 판정**(PID 원장 + ps 신원 대조).

        판정 소스를 하나로 두는 이유: 자동매매 토글이 "이미 가동 중"을 판단하는 근거와 화면이
        "봇 가동"이라 표시하는 근거가 다르면 버튼과 배지가 서로 다른 사실을 말한다. 조회 실패·
        미상은 None 으로 남긴다(살아있다/죽었다를 지어내지 않는다)."""
        try:
            rows = dev.status().get("processes", [])
        except (OSError, ValueError, OverflowError):
            return None
        for row in rows:
            if isinstance(row, dict) and row.get("name") == _BOT_RUNNER_DAEMON:
                value = row.get("alive")
                return value if isinstance(value, bool) else None
        return None

    def _control_state() -> dict:
        """현재 컨트롤 상태(파일 직독 + 러너 생사·read-only). 손상 파일 = 러너 fail-safe 와 동방향
        보수 표시. ``runner_alive`` 는 봇 프로세스 생사(진입 스위치와 별개 축 — 화면이 둘을 나눠
        표시해야 "정지한 봇에 자동매매 ON" 같은 거짓 상태가 생기지 않는다)."""
        kill_raw = _read_control_file(_kill_file)
        pause_raw = _read_control_file(_pause_file)
        try:
            pending = sorted(p.name for p in _control_dir.glob("*.json"))
        except OSError:
            pending = []
        return {
            "kill": kill_raw if isinstance(kill_raw, dict) else None,
            "kill_active": _active_state(_kill_file, kill_raw),
            "entry_pause": pause_raw if isinstance(pause_raw, dict) else None,
            "entry_paused": _active_state(_pause_file, pause_raw),
            "runner_alive": _runner_alive(),
            "pending_control_requests": pending,
        }

    def _entry_pause_payload(active: bool, reason: str) -> dict:
        """entry_pause.json 페이로드 SSOT — 계약 = trade/risk/kill_switch.py read_pause_active.
        (진입 스위치를 쓰는 라우트가 둘이라 형식이 갈라지지 않게 한 곳에서 만든다.)"""
        return {"active": active, "reason": reason, "at": datetime.now(UTC).isoformat()}

    @app.get("/api/control")
    def control_state() -> JSONResponse:
        return JSONResponse(_control_state())

    # ── W13 §2-2 자동매매 화면 payload(KR/US 동일 블록 순서) ──────────────────────────
    # 조립기는 판독기들을 **주입만** 받는다: 스냅샷·컨트롤은 이 파일이 이미 소유하고, 관찰 이력·
    # 성과·포트폴리오·미장 거부는 기존 판독기 그대로다(같은 사실을 두 경로로 다시 만들지 않는다).
    auto_desk = AutoDeskReader(
        snapshot_fn=surface.state,
        control_fn=_control_state,
        ledger_dir=log_dir,
        us_ledger_dir=resolved_us_ledger_dir,
        mode="counterfactual",
        observation_fn=observation.state,
        us_why_not_fn=us_entry_deny.state,
        kr_perf_fn=shadow_perf.state,
        us_perf_fn=us_shadow_perf.state,
        portfolio_fn=portfolio.state,
        us_core_status_fn=lambda: load_us_core_status(
            mode="counterfactual", ledger_dir=resolved_us_ledger_dir
        ),
        # 워치독 판정은 ops 캐시를 그대로 탄다(전수 프로세스 스캔을 화면마다 다시 돌리지 않는다).
        watchdog_fn=lambda: _ops_snapshot_cached()[0].get("runner_watchdog"),
        name_resolver=name_resolver,
    )

    @app.get("/api/auto")
    def auto_desk_state(market: str = "KR", date: str | None = None) -> JSONResponse:
        """자동매매 화면 8블록(W13 §2-2) — 상태·타임라인·파이프라인·관찰·보유·왜못샀나·성과·CORE.

        ``market`` = KR|US(같은 블록 순서·다른 원장) · ``date`` 미지정 = 그 시장의 오늘 거래일.
        판독 전용이며 이 라우트는 시나리오 큐·주문 경로에 아무것도 쓰지 않는다.
        """
        try:
            return JSONResponse(auto_desk.state(market, date))
        except ValueError as exc:
            return JSONResponse({
                "ok": False, "error_code": "UNKNOWN_MARKET", "error": str(exc)[:200],
                "known_markets": ["KR", "US"],
            }, status_code=400)

    @app.post("/api/control/kill")
    def control_kill(body: dict) -> JSONResponse:
        """kill switch 직접 flip — 형식 = trade/risk/kill_switch.py activate/deactivate 와 패리티
        (test_dashboard_kill_payload_parity 기계 고정). ON = 즉시(위험 감소·사유 선택). OFF = 위험
        증가 방향이라 서버도 reason 필수(UI 2단 확인과 이중)."""
        active = body.get("active")
        reason = str(body.get("reason") or "").strip()
        if not isinstance(active, bool):
            return JSONResponse({"ok": False, "error": "active must be bool"}, status_code=400)
        if active:
            write_json(_kill_file, {
                "active": True,
                "reason": f"operator:dashboard{(' — ' + reason) if reason else ''}",
                "activated_at": datetime.now(UTC).isoformat(),
            })
        else:
            if not reason:
                return JSONResponse(
                    {"ok": False, "error": "kill 해제(위험 증가)는 reason 필수"}, status_code=400)
            # deactivate 형식 패리티({"active": false}) + 해제 감사 필드(리더는 active 만 읽음 — 무해).
            write_json(_kill_file, {
                "active": False,
                "deactivated_by": "operator:dashboard",
                "deactivate_reason": reason,
                "deactivated_at": datetime.now(UTC).isoformat(),
            })
        return JSONResponse({"ok": True, **_control_state()})

    @app.post("/api/control/pause")
    def control_pause(body: dict) -> JSONResponse:
        """운영자 진입 일시정지 — entry_pause.json 직접 write(계약 = read_pause_active). 신규 진입만
        동결(EXIT/관리 무접촉 — evaluate_gate 불변식). resume = active false.

        진입 스위치**만** 만지는 저수준 라우트다(프로세스 무접촉). 데스크 자동매매 토글은 프로세스
        수명까지 함께 소유하는 ``POST /api/control/bot`` 을 쓰고, 이 라우트는 구 화면(``/``)과
        스위치만 필요한 호출부의 계약으로 유지한다."""
        active = body.get("active")
        reason = str(body.get("reason") or "").strip()
        if not isinstance(active, bool):
            return JSONResponse({"ok": False, "error": "active must be bool"}, status_code=400)
        write_json(_pause_file, _entry_pause_payload(
            active, f"operator:dashboard{(' — ' + reason) if reason else ''}"))
        return JSONResponse({"ok": True, **_control_state()})

    _bot_control_log = _repo_root / DATA_OBSERVE_DIR / _BOT_CONTROL_LOG_NAME

    def _append_bot_control_log(text: str) -> str | None:
        """자동매매 토글 감사 원장(append-only). 실패하면 사유를 돌려 응답에 싣는다(조용한 실패 금지)."""
        try:
            _bot_control_log.parent.mkdir(parents=True, exist_ok=True)
            with open(_bot_control_log, "a", encoding="utf-8") as fh:
                fh.write(f"{datetime.now(UTC).isoformat()} {text}\n")
        except OSError as exc:
            return f"control log write failed: {exc!r}"
        return None

    def _delegate_to_launcher(argv: list[str]) -> str | None:
        """러너 수명 조작을 공식 런처에 위임(분리 세션·비대기). 성공 None · 실패 사유 문자열.

        비대기인 이유 = 기동은 부팅 가드·즉사 감지까지 수십 초라 HTTP 요청을 붙잡을 수 없다. 결과는
        같은 로그 파일(런처 stdout/stderr 를 여기로 붙인다)과 다음 폴링의 ``runner_alive`` 로 확인하며,
        응답 note 가 "아직 준비 중"임을 정직하게 고지한다.

        ``DISCORD_ENV`` 를 파일이 아닌 경로로 주면 런처가 discord 표면을 건너뛴다(문서화된 동작) —
        이 경로가 소유하는 것은 트레이드 러너 하나이고 외부 표면은 대표님이 따로 켠다. 그 외 env 는
        건드리지 않는다: 주문 개방·모드·계좌 키는 operator 소유(env/trade.env)이고 대시보드는 그
        파일을 읽지도 않는다(런처가 자기 기본 경로를 쓴다)."""
        from stockbot.shared.utils.process_probe import spawn_detached

        env = dict(os.environ)
        env["DISCORD_ENV"] = os.devnull
        resolved = _resolved_bot_launcher_argv(argv)
        try:
            _bot_control_log.parent.mkdir(parents=True, exist_ok=True)
            with open(_bot_control_log, "ab", buffering=0) as log:
                spawn_detached(
                    resolved, cwd=_repo_root, env=env, stdout=log, stderr=log,
                )
        except OSError as exc:
            return f"공식 런처 위임 실패: {exc!r}"
        finally:
            # 프로세스 수명이 바뀌는 유일한 지점이다 — 여기서 캐시를 버려야 다음 ``/api/ops`` 가
            # "기동/정지 위임 이전"의 5초짜리 옛 사실을 보여주지 않는다(버튼↔배지 모순 차단).
            _invalidate_ops_cache()
        return None

    @app.post("/api/control/bot")
    def control_bot(body: dict) -> JSONResponse:
        """자동매매 ON/OFF — 진입 스위치 **+ 러너 프로세스 수명**(owner 2026-08-03 지시:
        "앱 켜면 그냥 자동매매 배선 없이 ... 내가 자동매매 앱에서 on 누르면 그제서야 자동매매 시작").

        ON  = ①러너가 죽어 있으면 공식 런처에 기동 위임 ②(기동에 성공했을 때만) 신규 진입 개방.
        OFF = ①신규 진입 잠금(안전 방향 먼저) ②러너 정지 위임(``stop trade_runner`` — discord 무접촉).

        생사 미상(``runner_alive`` None)은 보수적으로 "위임한다"로 처리한다 — 런처가 중복 spawn 을
        거부하고 PID 부재 stop 을 no-op 로 흡수하므로, 모르면 부르는 쪽이 안전하다. 실패는 숨기지
        않고 ``ok:false`` + 사유로 낸다(HTTP 200 — UI 가 사유를 그대로 보여준다)."""
        on = body.get("on")
        reason = str(body.get("reason") or "").strip().replace("\n", " ")[:200]
        if not isinstance(on, bool):
            return JSONResponse({"ok": False, "error": "on must be bool"}, status_code=400)

        alive = _runner_alive()
        errors: list[str] = []
        pause_reason = (
            f"operator:dashboard — 자동매매 {'ON' if on else 'OFF'}"
            f"{(' · ' + reason) if reason else ''}"
        )

        def _write_pause(active: bool) -> str:
            try:
                write_json(_pause_file, _entry_pause_payload(active, pause_reason))
            except OSError as exc:
                errors.append(f"진입 스위치 write 실패: {exc!r}")
                return "pause_write_failed"
            return "paused" if active else "released"

        if on:
            if alive is True:
                runner_state = "already_running"
                note = "봇은 이미 가동 중 — 신규 진입만 열었습니다."
            else:
                spawn_error = _delegate_to_launcher(_BOT_LAUNCHER_START)
                if spawn_error:
                    errors.append(spawn_error)
                    runner_state, note = "start_failed", "봇 기동 위임에 실패했습니다."
                else:
                    runner_state = "start_delegated"
                    note = "봇 기동을 공식 런처에 위임했습니다 — 준비까지 수십 초 걸립니다."
            if runner_state == "start_failed":
                # 기동에 실패했는데 진입만 열어두면, 나중에 다른 경로로 러너가 뜨는 순간 "운영자가
                # 켠 적 없는 자동매매"가 시작된다. 켜지 못했으면 스위치도 건드리지 않는다(안전 방향).
                entry_state = "unchanged"
            else:
                entry_state = _write_pause(False)
        else:
            entry_state = _write_pause(True)  # 안전 방향 먼저 — 프로세스가 살아있는 동안에도 진입 차단
            if alive is False:
                runner_state = "already_stopped"
                note = "봇은 이미 정지 상태 — 신규 진입만 잠갔습니다."
            else:
                spawn_error = _delegate_to_launcher(_BOT_LAUNCHER_STOP)
                if spawn_error:
                    errors.append(spawn_error)
                    runner_state, note = "stop_failed", "봇 정지 위임에 실패했습니다."
                else:
                    runner_state = "stop_delegated"
                    note = "봇 정지를 공식 런처에 위임했습니다(graceful 종료까지 최대 10초)."

        state = _control_state()
        if entry_state in {"unchanged", "pause_write_failed"}:
            # 스위치를 못 바꿨을 때 방향을 단정하지 않는다 — 파일 부재 기본값은 '개방'이라
            # "잠금 유지"라고 쓰면 거짓이 된다. 실제 현재 상태를 그대로 읽어 붙인다.
            note += (" 신규 진입 스위치는 바뀌지 않았습니다 — 현재 "
                     + ("잠금" if state["entry_paused"] else "개방") + " 상태입니다.")
        log_error = _append_bot_control_log(
            f"action={'on' if on else 'off'} runner={runner_state} entry={entry_state} "
            f"alive_before={alive} entry_paused={state['entry_paused']} "
            f"reason={reason or '-'} errors={errors or '-'}"
        )
        if log_error:
            errors.append(log_error)
        return JSONResponse({
            "ok": not errors,
            "runner": runner_state,
            "entry": entry_state,
            "note": note,
            "error": " · ".join(errors) if errors else None,
            **state,
        })

    @app.post("/api/control/restart")
    def control_restart() -> JSONResponse:
        """데스크 백엔드(대시보드 서버 + 분석 워커) 재기동 — 공식 런처(``stock_desk.py --restart``) 위임.

        env·설정처럼 **소스 mtime 으로 잡히지 않는 변경**을 반영할 때 쓴다(코드 변경은 ``--ensure``
        staleness 감지가 이미 잡는다). 이 프로세스 자신이 교체 대상이라, 응답을 보낸 직후 런처가
        이 서버를 안전 신원 식별(저장소 소유·단일 PID·cmdline)로 내리고 현재 코드·env 로 다시
        띄운다 — 화면은 잠시 끊겼다가 자동 재접속한다. **러너(자동매매)는 건드리지 않는다**
        (수명 = ``/api/control/bot`` 토글 소유). 위임 결과는 자동매매 토글과 같은 감사 로그에 남는다."""
        spawn_error = _delegate_to_launcher(_DESK_RESTART_LAUNCHER)
        log_error = _append_bot_control_log(
            f"action=restart_backend delegated={spawn_error is None} error={spawn_error or '-'}"
        )
        errors = [e for e in (spawn_error, log_error) if e]
        if spawn_error:
            return JSONResponse({"ok": False, "error": " · ".join(errors),
                                 "note": "재기동 위임에 실패했습니다 — 서버는 그대로 살아 있습니다."})
        return JSONResponse({
            "ok": True, "error": " · ".join(errors) or None,
            "note": "재기동을 공식 런처에 위임했습니다 — 서버·분석 워커 교체까지 수 초, "
                    "화면이 자동으로 재접속합니다. 러너(자동매매)는 영향 없습니다.",
        })

    @app.post("/api/control/exit")
    def control_exit(body: dict) -> JSONResponse:
        """수동 청산 **요청** — control_requests/ 마커만 write(집행·검증 = 러너 소관·발주 경로 무접촉).
        러너 드레인 배선(B-4) 전에는 pending 으로만 쌓인다(응답 note 로 정직 고지)."""
        symbol = str(body.get("symbol") or "").strip()
        reason = str(body.get("reason") or "").strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if not reason:
            return JSONResponse(
                {"ok": False, "error": "수동 청산은 reason 필수(감사 원장)"}, status_code=400)
        marker = write_request(_control_dir, {
            "schema_version": "control_request.v1",
            "action": "manual_exit",
            "symbol": symbol,
            "reason": f"operator:dashboard — {reason}",
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "dashboard",
        })
        return JSONResponse({"ok": True, "marker": marker.name, **_control_state()})

    @app.get("/api/universe/search")
    def universe_search(q: str = "", limit: int = 30) -> JSONResponse:
        """전 상장 종목 검색(스캔 후보 아님) — 코드/종목명. read-only 마스터 캐시 직독."""
        return JSONResponse(universe.search(q, limit=limit))

    @app.get("/api/universe/names")
    def universe_names() -> JSONResponse:
        """전 종목 code→종목명 맵(브리핑·워치 코드를 이름으로 해소). keyless. 클라이언트가 1회 캐시."""
        return JSONResponse({"names": universe.names()})

    @app.post("/api/watchlist/remove")
    def watchlist_remove(body: dict) -> JSONResponse:
        """관심종목 수동 삭제 **요청** — watchlist_requests/ 마커만 write(keyless). 분석 워커가
        consume_watchlist_requests 로 적용(remove_registration → removed_at/removal_reason 감사 원장)
        + 스냅샷 refresh. 발주 경로 무접촉. request_id 미부여(untyped) = receipt 없이 즉시 적용."""
        symbol = str(body.get("symbol") or "").strip()
        reason = str(body.get("reason") or "desk 수동 삭제").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        request_root = state_dir if market == "KR" else resolved_us_state_dir
        marker = write_request(watchlist_requests_dir(request_root), {
            "schema_version": "watchlist_request.v1",
            "action": "remove",
            "symbol": symbol,
            "market": market,
            "reason": f"operator:desk — {reason}",
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "desk",
        })
        return JSONResponse({"ok": True, "marker": marker.name, "market": market})

    def _validated_classification(body: dict) -> tuple[str | None, str | None]:
        """요청 body 의 분류 코드 → (정규화 코드 또는 None, 오류 사유 또는 None).

        빈 값 = "분류 없음"(스토어에서 None). 계약 어휘 밖의 코드는 **거부**한다 — 화면이 임의
        문자열을 원장에 넣기 시작하면 분류별 집계·필터가 곧 무의미해진다(원장 어휘 이탈).
        """
        raw = body.get("classification")
        if raw is None:
            return None, None
        if not isinstance(raw, str):
            return None, "classification must be a string"
        code = raw.strip()
        if not code:
            return None, None
        allowed = {option["code"] for option in watchlist_classification_options()}
        if code not in allowed:
            return None, f"unknown classification {code!r} — allowed: {sorted(allowed)}"
        if len(code) > watchlist_classification_max_length():
            return None, "classification too long"
        return code, None

    def _validated_action_state(body: dict) -> tuple[str | None, str | None]:
        raw = body.get("action_state")
        if raw is None:
            return None, None
        if not isinstance(raw, str):
            return None, "action_state must be a string"
        code = raw.strip()
        if not code:
            return None, None
        allowed = {option["code"] for option in watchlist_action_state_options()}
        if code not in allowed:
            return None, f"unknown action_state {code!r} — allowed: {sorted(allowed)}"
        if len(code) > watchlist_action_state_max_length():
            return None, "action_state too long"
        return code, None

    @app.get("/api/watchlist/classifications")
    def watchlist_classifications() -> JSONResponse:
        """관심종목 분류 어휘(코드+라벨) — 화면이 자기 목록을 들지 않게 서버가 계약 어휘를 내린다.

        SSOT = ``trade.shared.contracts.watchlist.WATCHLIST_CLASSIFICATIONS``(라벨은 표시 계층).
        read-only·keyless."""
        return JSONResponse({
            "options": watchlist_classification_options(),
            "max_length": watchlist_classification_max_length(),
            "action_options": watchlist_action_state_options(),
            "action_max_length": watchlist_action_state_max_length(),
            # core 스크린에서 등록할 때 찍히는 기본 분류. 화면이 코드 리터럴을 들지 않게 서버가 준다.
            "core_screen_default": WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
            "core_screen_action_default": WATCHLIST_ACTION_MONITOR,
        })

    @app.post("/api/watchlist/classify")
    def watchlist_classify(body: dict) -> JSONResponse:
        """관심종목 분류 **변경 요청** — watchlist_requests/ 마커만 write(keyless).

        소비자 = ``trade.infra.surface_intake`` 의 ``SET_WATCHLIST_CLASSIFICATION`` 경로
        (``set_classification`` → 활성 멤버만·64자 계약). 빈 값은 분류 해제다. 발주 경로 무접촉."""
        symbol = str(body.get("symbol") or "").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        classification, error = _validated_classification(body)
        if error:
            return JSONResponse({"ok": False, "error": error}, status_code=400)
        request_root = state_dir if market == "KR" else resolved_us_state_dir
        marker = write_request(watchlist_requests_dir(request_root), {
            "schema_version": "watchlist_request.v1",
            "action": "SET_WATCHLIST_CLASSIFICATION",
            "symbol": symbol,
            "market": market,
            "classification": classification,
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "desk",
        })
        return JSONResponse({"ok": True, "marker": marker.name, "classification": classification,
                             "market": market})

    @app.post("/api/watchlist/action")
    def watchlist_action(body: dict) -> JSONResponse:
        """관심종목 현재 행동 **변경 요청**. 기업 가설 ``classification``은 건드리지 않는다."""
        symbol = str(body.get("symbol") or "").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        action_state, error = _validated_action_state(body)
        if error:
            return JSONResponse({"ok": False, "error": error}, status_code=400)
        request_root = state_dir if market == "KR" else resolved_us_state_dir
        marker = write_request(watchlist_requests_dir(request_root), {
            "schema_version": "watchlist_request.v1",
            "action": "SET_WATCHLIST_ACTION_STATE",
            "symbol": symbol,
            "market": market,
            "action_state": action_state,
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "desk",
        })
        return JSONResponse({
            "ok": True, "marker": marker.name, "action_state": action_state, "market": market,
        })

    @app.post("/api/watchlist/add")
    def watchlist_add(body: dict) -> JSONResponse:
        """관심종목 수동 등록 **요청** — watchlist_requests/ 마커만 write(keyless). 소비자
        trade.infra.surface_intake 의 ADD_WATCHLIST(action:"add") 경로가 적용한다. 삭제 라우트와 동형.

        선택 ``classification`` 은 **같은 마커**에 실린다(SC-5) — core 스크린에서 온 등록이
        "장기 편입 후보"로 스탬프되는 경로다. 이미 분류가 있는 레코드는 덮지 않는다(소비자 규율)."""
        symbol = str(body.get("symbol") or "").strip()
        reason = str(body.get("reason") or "desk 수동 등록").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        classification, error = _validated_classification(body)
        if error:
            return JSONResponse({"ok": False, "error": error}, status_code=400)
        action_state, error = _validated_action_state(body)
        if error:
            return JSONResponse({"ok": False, "error": error}, status_code=400)
        request_root = state_dir if market == "KR" else resolved_us_state_dir
        marker = write_request(watchlist_requests_dir(request_root), {
            "schema_version": "watchlist_request.v1",
            "action": "add",
            "symbol": symbol,
            "market": market,
            "reason": f"operator:desk — {reason}",
            "classification": classification,
            "action_state": action_state,
            "requested_at_utc": datetime.now(UTC).isoformat(),
            "source": "desk",
        })
        return JSONResponse({
            "ok": True,
            "marker": marker.name,
            "classification": classification,
            "action_state": action_state,
            "market": market,
        })

    @app.get("/api/indices")
    def indices() -> JSONResponse:
        """국내 지수(코스피·코스닥) 최신 종가 + 등락률 — KIS 지수 일봉 캐시 파일 직독(keyless·
        SSOT=index_history_cache_path). 실시간이 아니라 마지막 완료 거래일 종가이며 date 를 함께
        반환한다(정직 as-of). 파일 부재/손상은 null + blank_reason(0 위장 금지)."""
        out: dict[str, object] = {}
        for key, market in (("kospi", "KOSPI"), ("kosdaq", "KOSDAQ")):
            path = index_history_cache_path(market, state_dir)
            try:
                raw = read_json_or_none(path)
            except (OSError, ValueError) as exc:
                out[key] = {"close": None, "blank_reason": f"지수 캐시 손상: {exc}"[:160]}
                continue
            bars = raw.get("bars") if isinstance(raw, dict) else None
            if not isinstance(bars, dict) or not bars:
                out[key] = {"close": None, "blank_reason": "지수 캐시 없음(warmup_regime_index 미실행)"}
                continue
            # 주말·휴장일이 None 봉으로 저장돼 있다 — 유효 봉만 남겨 최신/직전 종가를 뽑는다.
            dates = [d for d in sorted(bars) if isinstance(bars[d], list) and len(bars[d]) >= 4]
            if not dates:
                out[key] = {"close": None, "blank_reason": "지수 캐시에 유효 봉 없음"}
                continue

            def _close(d: str, _bars: dict = bars) -> float | None:
                row = _bars.get(d)
                return float(row[3]) if isinstance(row, list) and len(row) >= 4 else None

            last, prev = _close(dates[-1]), (_close(dates[-2]) if len(dates) >= 2 else None)
            change_pct = ((last - prev) / prev * 100.0) if (last is not None and prev not in (None, 0)) else None
            d = dates[-1]
            out[key] = {
                "close": last,
                "prev_close": prev,
                "change_pct": change_pct,
                "date": f"{d[:4]}-{d[4:6]}-{d[6:]}" if len(d) == 8 else d,
                "source": "kis_index_daily_cache",
            }
        return JSONResponse(out)

    # ── 수동 보유 입력 → 대응 판정(RD 데스크) — 로컬 파일 경계·주문 능력 0 ──────────────
    # 저장은 data/state/manual_positions.json(symbol 키), 판정은 stockbot.analysis 의 공용 결정표.
    # 시세는 워커의 quote_poll(PRE/정규/AFTER 포함)과 표면 스냅샷만 읽는다. 대시보드가 KIS 를
    # 직접 호출하지 않는 무키 경계는 유지하고, 워커가 검증·영속한 최신 세션 시세를 우선한다.
    manual_positions = ManualPositionStore(manual_positions_path(state_dir))
    # LLM 조언 생성기(로컬 Ollama). 주입점을 둔 이유는 테스트가 모델 없이 라우트 계약을 고정하기
    # 위함이고, 기본값은 실제 producer 다 — 대시보드는 여전히 무키이며 주문 능력이 없다.
    advise = position_advice_fn or generate_position_advice

    def _manual_scenario_reference(symbol: str) -> dict:
        """시나리오 큐의 같은 종목 좌표. 제안 엔진의 **1순위 입력**(살아있는 좌표면 채택).

        ``adopted`` = 이번 판정이 이 좌표를 실제로 썼는가(제안 엔진 method=SCENARIO). 채택해도 저장된
        수동 보유 레코드는 바뀌지 않는다 — 조언 계산에만 쓰이고 원장은 운영자 입력 그대로다."""
        try:
            raw = read_json_or_none(scenario_queue_path(state_dir))
        except (OSError, ValueError) as exc:
            return {"rows": [], "adopted": False, "blank_reason": None,
                    "error": f"시나리오 큐 손상: {exc}"[:200]}
        if raw is None:
            return {"rows": [], "adopted": False, "error": None,
                    "blank_reason": "시나리오 큐 없음(스캔 미실행)."}
        records = raw.get("records") if isinstance(raw, dict) else None
        if not isinstance(records, list):
            return {"rows": [], "adopted": False, "blank_reason": None,
                    "error": "시나리오 큐 형식 불일치(records 배열 아님)."}
        rows = [
            {key: record.get(key) for key in (
                "scenario_id", "playbook", "state", "entry1", "entry2", "stop", "target",
                "trading_date", "expires_at",
            )}
            for record in records
            if isinstance(record, dict)
            and str(record.get("symbol") or "").upper() == symbol.upper()
        ]
        return {
            "rows": rows,
            "adopted": False,  # 판정 뒤 실제 채택 여부로 갱신(review 라우트)
            "error": None,
            "blank_reason": None if rows else f"{symbol} 시나리오 큐 좌표 없음.",
        }

    def _manual_review_bundle(symbol: str):
        """저장된 보유 1건의 판정 입력 일체를 **한 번만** 조립한다(review·advice 공용).

        판정과 조언이 서로 다른 시점의 스냅샷·가격·시나리오를 보면 화면의 두 패널이 다른 진실을
        말하게 된다 — 두 라우트가 같은 함수를 부르게 해 그 분기를 구조적으로 없앤다.
        반환 = ``(holding, review, price, scenario_reference, analysis_full, advice_context)`` ·
        미보유 = ``None``.
        """
        holding = manual_positions.get(symbol)
        if holding is None:
            return None
        snapshot = surface.state()
        price = resolve_local_price(
            snapshot,
            holding.symbol,
            market=holding.market,
            quote_snapshot=quotes_snapshot(state_dir),
            chart_store=chart_store,
        )
        scenario_reference = _manual_scenario_reference(holding.symbol)
        key_levels = _candidate_key_levels(snapshot, holding.symbol, holding.market)
        technicals = _analysis_technicals(snapshot, holding.symbol, holding.market)
        review = review_manual_position(
            holding,
            current_price=_decimal_or_none(price["value"]),
            price_as_of=price["as_of"],
            price_source=price["source"],
            price_stale=bool(price["stale"]),
            key_levels=key_levels,
            technicals=technicals,
            scenarios=scenario_reference["rows"],
        )
        # S13-3: 리포트 본문은 표면 스냅샷이 아니라 CompanyAnalysis 정본에서 읽는다. 판독 실패는
        # ``CompanyAnalysisContractError``/``OSError``/``ValueError`` 로 올라가고 두 라우트가
        # 이미 ``(OSError, ValueError)`` 로 잡아 사유 그대로 500 을 낸다
        # (``CompanyAnalysisContractError`` 는 ``ValueError`` 하위 — 조용한 None 강등 금지 §3-O②).
        analysis = _analysis_full_view(
            snapshot, company_analyses, holding.symbol, holding.market,
        )
        advice_context = _company_research_context(
            snapshot, holding.symbol, holding.market, price_receipt=price,
        )
        advice_context.update({
            "effective_key_levels": key_levels,
            "analysis_technicals": technicals,
            "price_receipt": price,
        })
        return holding, review, price, scenario_reference, analysis, advice_context

    def _manual_number(value: object, name: str) -> str | None:
        """JSON 숫자/문자열을 무손실 decimal 문자열로 정규화(검증은 저장소 계약이 단독 수행)."""
        if value is None:
            return None
        if isinstance(value, bool):
            raise ValueError(f"{name} must be a number")
        if isinstance(value, (int, float)):
            return str(value)
        if isinstance(value, str):
            return value.strip() or None
        raise ValueError(f"{name} must be a number")

    @app.post("/api/account/toss_refresh")
    def toss_refresh() -> JSONResponse:
        """Ask the isolated Toss poller to sync now. No secrets, no order path."""
        marker = write_request(
            toss_refresh_requests_dir(state_dir),
            {"kind": "TOSS_REFRESH", "requested_at": datetime.now(UTC).isoformat()},
        )
        return JSONResponse({
            "ok": True,
            "marker": marker.name,
            "execution_authority": "ADVISORY_ONLY",
        })

    @app.post("/api/position/manual")
    def manual_position_save(body: dict) -> JSONResponse:
        """평단·수량·자본 맥락 저장/갱신/삭제. 삭제 = ``delete: true`` 또는 **전 필드가 빈 값**.

        레코드는 통째로 교체한다(부분 갱신 없음). 그래서 평단·수량이 비었는데 stop/target/메모만
        온 요청은 삭제로 해석하지 않고 400 으로 거절한다 — 손절만 고치려던 입력이 보유 기록을
        지워버리는 파괴적 오해를 원천 차단(§3-O 숨김/데이터 유실 금지).

        기록은 사람이 입력한 값(체결 증거 아님)이며 주문 경로와 무관하다 — 파일 하나만 쓴다."""
        symbol = str(body.get("symbol") or "").strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        try:
            avg_entry = _manual_number(body.get("avg_entry"), "avg_entry")
            quantity = _manual_number(body.get("quantity"), "quantity")
            stop = _manual_number(body.get("stop"), "stop")
            target = _manual_number(body.get("target"), "target")
            capital_base = _manual_number(body.get("capital_base"), "capital_base")
            available_cash = _manual_number(body.get("available_cash"), "available_cash")
            note = str(body.get("note") or "").strip()
            if body.get("delete") is True or not any(
                (avg_entry, quantity, stop, target, capital_base, available_cash, note)
            ):
                removed = manual_positions.remove(symbol)
                return JSONResponse({"ok": True, "action": "DELETED", "symbol": symbol,
                                     "removed": removed, "holding": None})
            if avg_entry is None or quantity is None:
                return JSONResponse(
                    {"ok": False,
                     "error": "평단(avg_entry)과 수량(quantity)은 함께 보내야 한다(부분 갱신 미지원)."},
                    status_code=400)
            position = ManualPosition.from_dict({
                "symbol": symbol,
                "market": str(body.get("market") or "KR"),
                "avg_entry": avg_entry,
                "quantity": quantity,
                "stop": stop,
                "target": target,
                "note": note or None,
                "updated_at": datetime.now(UTC).isoformat(),
                "capital_base": capital_base,
                "available_cash": available_cash,
            })
            manual_positions.put(position)
        except (OSError, ValueError) as exc:
            raw_error = str(exc)
            translated = {
                "available_cash cannot exceed capital_base": (
                    "가용 현금은 현금을 포함한 현재 총 운용자산보다 클 수 없습니다. "
                    "두 값의 기준 통화를 확인하십시오."
                ),
                "capital_base and available_cash must be provided together": (
                    "현재 총 운용자산과 가용 현금은 함께 입력해야 합니다."
                ),
            }.get(raw_error)
            payload = {"ok": False, "error": (translated or raw_error)[:200]}
            if translated:
                payload["error_code"] = "CAPITAL_CONTEXT_INVALID"
            return JSONResponse(payload, status_code=400)
        return JSONResponse({"ok": True, "action": "SAVED", "symbol": position.symbol,
                             "holding": position.to_dict()})

    @app.get("/api/position/manual/review")
    def manual_position_review(symbol: str = "") -> JSONResponse:
        """저장된 평단 + 로컬 시세 → HOLD/REDUCE/EXIT/REVIEW 대응 판정(조언 전용).

        손절·목표는 운영자에게 묻지 않고 **시스템이 산출한다**: 같은 스냅샷의 스캔 후보 key_levels,
        종목 분석 technicals(지지·저항·매물대·ATR·이평), 시나리오 큐 좌표를 판정 코어에 넘기면
        ``plan``(제안 좌표 + 출처·근거)과 ``trend``(추세·과열 컨텍스트)가 함께 돌아온다.

        가격이 없거나 stale 이어도 빈 화면으로 숨기지 않는다: 값·기준시각·나이·소스를 그대로
        돌려주고, 판정 payload 에는 ``PRICE_STALE`` counter-evidence 가 붙는다."""
        symbol = symbol.strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        try:
            bundle = _manual_review_bundle(symbol)
        except (OSError, ValueError) as exc:
            return JSONResponse(
                {"ok": False, "error": f"수동 보유 원장 손상: {exc}"[:200]}, status_code=500)
        if bundle is None:
            return JSONResponse({"ok": False, "error": "NO_MANUAL_POSITION", "symbol": symbol},
                                status_code=404)
        holding, review, price, scenario_reference, _analysis, _context = bundle
        payload = review.to_dict()
        scenario_reference["adopted"] = payload["plan"]["method"] == "SCENARIO"
        return JSONResponse({
            "ok": True,
            "symbol": holding.symbol,
            "lane": "MANUAL_LOCAL",
            "holding": holding.to_dict(),
            "price": price,
            "review": payload,
            # 화면이 바로 집도록 최상위에도 노출(같은 객체 — 사본 아님).
            "plan": payload["plan"],
            "trend": payload["trend"],
            "scenario_reference": scenario_reference,
        })

    @app.post("/api/position/manual/advice")
    def manual_position_advice(body: dict) -> JSONResponse:
        """저장된 보유 1건 → 월가 포지션 데스크급 LLM 조언(자문 전용·주문 능력 0).

        같은 판정 입력(``/review`` 와 **한 경로**)을 사실 시트로 조립해 로컬 Ollama 에 넘기고,
        고정 JSON 스키마로 돌아온 조언을 자본제약 case ID·공시 근거·독트린 표기·수치 대조까지
        검증한 뒤 반환한다.
        입력 지문이 같으면 재호출 없이 캐시를 돌려준다(``force: true`` 로 강제 재생성).

        모델이 죽어 있거나 두 번 연속 스키마를 못 맞추면 **빈 조언을 만들어 정상인 척하지 않고**
        사유를 그대로 502 로 돌려준다(§3-O 조용한 폴백 금지).
        """
        symbol = str(body.get("symbol") or "").strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        try:
            bundle = _manual_review_bundle(symbol)
        except (OSError, ValueError) as exc:
            return JSONResponse(
                {"ok": False, "error": f"수동 보유 원장 손상: {exc}"[:200]}, status_code=500)
        if bundle is None:
            return JSONResponse({"ok": False, "error": "NO_MANUAL_POSITION", "symbol": symbol},
                                status_code=404)
        holding, review, _price, scenario_reference, analysis, advice_context = bundle
        if holding.capital_base is None or holding.available_cash is None:
            return JSONResponse({
                "ok": False,
                "symbol": holding.symbol,
                "error_code": "CAPITAL_CONTEXT_REQUIRED",
                "error": "총 운용시드와 추가투자 가능한 가용 현금을 먼저 입력해야 합니다.",
            }, status_code=409)
        if analysis is None:
            return JSONResponse({
                "ok": False,
                "symbol": holding.symbol,
                "error_code": "ANALYSIS_REQUIRED",
                "error": "최신 종목분석이 완료된 뒤 액션 조언을 요청하십시오.",
            }, status_code=409)
        current_analysis_id = str(analysis.get("analysis_id") or "")
        dependency_error = _analysis_dependency_guard(
            body,
            symbol=holding.symbol,
            market=holding.market,
            current_analysis_id=current_analysis_id or None,
        )
        if dependency_error is not None:
            return dependency_error
        if review.current_price is None:
            return JSONResponse({
                "ok": False,
                "symbol": holding.symbol,
                "error_code": "PRICE_REQUIRED",
                "error": "현재가가 없어 수량·현금·포지션 비중을 계산할 수 없습니다.",
            }, status_code=409)
        capital_receipt = position_capital_receipt(holding, review.current_price)
        if capital_receipt["consistent"] is False:
            currency = capital_receipt["currency"]
            return JSONResponse({
                "ok": False,
                "symbol": holding.symbol,
                "error_code": "CAPITAL_CONTEXT_INCONSISTENT",
                "error": (
                    f"총 운용자산({capital_receipt['capital_base']} {currency})이 현재 보유 평가액"
                    f"({capital_receipt['position_value']} {currency})과 가용 현금"
                    f"({capital_receipt['available_cash']} {currency})의 합보다 작습니다. "
                    f"최소 {capital_receipt['minimum_capital']} {currency} 이상으로 입력하십시오."
                ),
                "capital_receipt": capital_receipt,
            }, status_code=409)
        decision_packet = None
        try:
            durable_analysis = company_analyses.load(holding.market, holding.symbol)
            if durable_analysis is not None and durable_analysis.analysis_id == current_analysis_id:
                decision_packet = build_company_decision_packet(
                    durable_analysis, context=advice_context,
                )
                persist_company_decision_packet(decision_packet, state_dir=state_dir)
            elif position_advice_fn is None:
                return JSONResponse({
                    "ok": False,
                    "symbol": holding.symbol,
                    "error_code": "ANALYSIS_SOURCE_MISMATCH",
                    "error": "화면 분석과 CompanyAnalysis 정본이 일치하지 않습니다. 재분석 완료 후 자동 재시도하십시오.",
                    "current_analysis_id": current_analysis_id or None,
                    "durable_analysis_id": (
                        durable_analysis.analysis_id if durable_analysis is not None else None
                    ),
                }, status_code=409)
        except (CompanyAnalysisContractError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False,
                "symbol": holding.symbol,
                "error_code": "DECISION_PACKET_UNAVAILABLE",
                "error": f"공통 기업 판단 패킷 생성 실패: {exc}"[:400],
            }, status_code=500)
        try:
            advice, cached = advise(
                holding,
                review,
                analysis=analysis,
                scenarios=scenario_reference["rows"],
                context=advice_context,
                decision_packet=decision_packet,
                state_dir=state_dir,
                # KN-2: 이 종목·섹터의 축적 지식이 조언 프롬프트의 자료 블록으로 들어간다(0건이면
                # 블록 없음). 조언의 허용 어휘·권한은 그대로다 — 지식은 근거일 뿐 권한이 아니다.
                knowledge_root=knowledge_root,
                force=body.get("force") is True,
            )
        except PositionAdviceUnavailable as exc:
            return JSONResponse({
                "ok": False, "symbol": holding.symbol,
                "error_code": "ADVISOR_UNAVAILABLE", "error": str(exc)[:400],
            }, status_code=502)
        return JSONResponse({
            "ok": True,
            "symbol": holding.symbol,
            "lane": "MANUAL_LOCAL",
            "decision_packet_id": (
                decision_packet.get("packet_id")
                if isinstance(decision_packet, dict) else None
            ),
            "execution_authority": "ADVISORY_ONLY",
            "advice": advice,
            "cached": cached,
            "generated_at": advice.get("generated_at_utc"),
            "model": advice.get("model"),
            "elapsed_sec": advice.get("elapsed_sec"),
        })

    # ── 토스 수동 포지션(MANUAL_EXTERNAL) 운영자 주석 — 로컬 파일 경계·브로커 무접촉 ────────
    # 구 curses Desk 의 `[M]` 입력이 소유하던 경로를 웹 데스크로 이관(2026-08-01). 저장소·검증은
    # stockbot.surface.operator_commands 단일 producer 를 그대로 호출한다(사본 없음).
    def _external_position_row(position_id: str, symbol: str) -> dict | tuple[str, int]:
        """표면 스냅샷의 MANUAL_EXTERNAL lane 에서 관측된 행만 반환. 실패는 사유를 그대로 돌려준다.

        identity 를 클라이언트 입력이 아니라 브로커 관측 행에서 취해, 봇 보유(BOT_SHADOW)나 존재하지
        않는 position_id 에 주석이 붙는 경로를 구조적으로 없앤다."""
        lane = ((surface.state().get("positions") or {}).get("lanes") or {}).get(
            "MANUAL_EXTERNAL"
        )
        if not isinstance(lane, dict):
            return ("표면 스냅샷에 MANUAL_EXTERNAL lane 이 없습니다.", 404)
        items = lane.get("items")
        if not isinstance(items, list) or not items:
            reason = lane.get("error") or lane.get("blank_reason") or "토스 수동 포지션 0건."
            return (f"{lane.get('status') or 'UNKNOWN'} — {reason}"[:200], 404)
        for row in items:
            if not isinstance(row, dict):
                continue
            identity = row.get("position_id") or row.get("trade_id")
            if identity == position_id and str(row.get("symbol") or "") == symbol:
                return row
        return (f"{position_id}/{symbol} 은 현재 토스 스냅샷의 수동 포지션이 아닙니다.", 404)

    @app.post("/api/position/annotation")
    def position_annotation(body: dict) -> JSONResponse:
        """토스 수동 포지션 주석(thesis·전략·손절·목표·기간) 저장/삭제. ``delete: true`` = 제거.

        주석은 로컬 원장(external_position_annotations.json)에만 쓰며 브로커·주문 경로를 건드리지
        않는다. 저장 즉시 durable 하지만 화면의 PositionReview 는 다음 surface 재투영
        (러너 또는 scripts/refresh_stock_desk.py) 뒤에 갱신되므로 그 사실을 응답에 명시한다."""
        position_id = str(body.get("position_id") or "").strip()
        symbol = str(body.get("symbol") or "").strip()
        if not position_id or not symbol:
            return JSONResponse({"ok": False, "error": "position_id and symbol required"},
                                status_code=400)
        resolved = _external_position_row(position_id, symbol)
        if isinstance(resolved, tuple):
            return JSONResponse({"ok": False, "error": resolved[0], "position_id": position_id,
                                 "symbol": symbol}, status_code=resolved[1])
        try:
            event = submit_external_position_annotation(
                state_dir,
                row=resolved,
                thesis=body.get("thesis"),
                strategy_tag=body.get("strategy_tag"),
                stop=body.get("stop"),
                target=body.get("target"),
                horizon=body.get("horizon"),
                delete=body.get("delete") is True,
                actor="desk",
            )
        except (TypeError, ValueError) as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:200]}, status_code=400)
        except OSError as exc:
            return JSONResponse({"ok": False, "error": f"주석 원장 write 실패: {exc}"[:200]},
                                status_code=500)
        return JSONResponse({
            "ok": True,
            "action": event["action"],
            "request_id": event["request_id"],
            "position_id": position_id,
            "symbol": symbol,
            "annotation": event["annotation"],
            # 표면 반영은 재투영 producer 소관 — "저장됐지만 화면은 아직"을 숨기지 않는다.
            "snapshot_refresh": "PENDING_PRODUCER",
        })

    @app.get("/api/stock/relations_legacy")
    def stock_relations_legacy(symbol: str = "", market: str = "KR") -> JSONResponse:
        """LEGACY 진단용 종목 관계 그래프 — V108 정본은 /api/stock/relations 를 사용한다.

        KR sector = market_map.v1 HEALTHY membership.
        US sector = US core screen sector (exchange group을 섹터로 쓰지 않음).
        ownership = stock_ownership_radar에서 동일 reporter가 실제 등장한 종목.
        주문·쓰기·외부 네트워크 호출 0.
        """
        code = str(symbol or "").strip().upper()
        board = str(market or "KR").strip().upper()
        if not code:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if board not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)

        mp = market_map.report()
        nodes = mp.get("nodes") if isinstance(mp, dict) else []
        nodes = nodes if isinstance(nodes, list) else []
        center = next(
            (
                row for row in nodes
                if isinstance(row, dict)
                and str(row.get("symbol") or "").upper() == code
                and str(row.get("analysis_market") or "").upper() == board
            ),
            None,
        )
        if center is None:
            center = next(
                (row for row in nodes if isinstance(row, dict)
                 and str(row.get("symbol") or "").upper() == code),
                None,
            )

        sector = {
            "status": "MISSING",
            "label": None,
            "source": None,
            "peers": [],
            "blank_reason": "시장 지도에서 종목을 찾지 못했습니다.",
        }
        if isinstance(center, dict):
            quality = str(center.get("sector_quality") or "").upper()
            if quality == "HEALTHY":
                sid = center.get("sector_id")
                sectors = mp.get("sectors") if isinstance(mp, dict) else []
                sectors = sectors if isinstance(sectors, list) else []
                meta = next(
                    (row for row in sectors if isinstance(row, dict) and row.get("id") == sid),
                    None,
                )
                members = [
                    row for row in nodes
                    if isinstance(row, dict)
                    and row.get("sector_id") == sid
                    and str(row.get("symbol") or "").upper() != code
                    and str(row.get("sector_quality") or "").upper() == "HEALTHY"
                ]
                members.sort(
                    key=lambda row: (
                        -(float(row.get("mcap_100m"))
                          if row.get("mcap_100m") is not None else -1.0),
                        str(row.get("symbol") or ""),
                    )
                )
                sector = {
                    "status": "LIVE",
                    "label": (
                        meta.get("name") if isinstance(meta, dict) else None
                    ) or str(sid or ""),
                    "source": "market_map.v1",
                    "peers": [
                        {
                            "symbol": row.get("symbol"),
                            "name": row.get("name"),
                            "market": row.get("analysis_market") or row.get("market"),
                            "mcap_100m": row.get("mcap_100m"),
                        }
                        for row in members[:8]
                    ],
                    "blank_reason": None,
                }
            elif board == "US":
                # US screen은 수천 행짜리 일중/일별 횡단면이다. 관계 탭에서 종목을 옮길 때마다
                # 같은 파일을 다시 파싱하지 않고 60초 동안 symbol/sector 인덱스를 재사용한다.
                # 캐시는 데이터 의미를 바꾸지 않고 같은 reader 결과의 검색 비용만 줄인다.
                now_mono = time.monotonic()
                us_relation_cache = getattr(stock_relations, "_us_screen_relation_cache", None)
                if (
                    not isinstance(us_relation_cache, dict)
                    or now_mono - float(us_relation_cache.get("loaded_mono") or 0.0) > 60.0
                ):
                    us = us_core_screen.state()
                    rows = us.get("rows") if isinstance(us, dict) else []
                    rows = [row for row in rows if isinstance(row, dict)] if isinstance(rows, list) else []
                    by_symbol: dict[str, dict] = {}
                    by_sector: dict[str, list[dict]] = {}
                    for row in rows:
                        sym = str(row.get("symbol") or "").strip().upper()
                        if sym:
                            by_symbol.setdefault(sym, row)
                        sec = str(row.get("sector") or "").strip()
                        if sec:
                            by_sector.setdefault(sec, []).append(row)
                    for sector_rows in by_sector.values():
                        sector_rows.sort(
                            key=lambda row: (
                                -(float(row.get("market_cap_usd"))
                                  if row.get("market_cap_usd") is not None else -1.0),
                                str(row.get("symbol") or ""),
                            )
                        )
                    us_relation_cache = {
                        "loaded_mono": now_mono,
                        "by_symbol": by_symbol,
                        "by_sector": by_sector,
                    }
                    setattr(stock_relations, "_us_screen_relation_cache", us_relation_cache)
                by_symbol = us_relation_cache.get("by_symbol") or {}
                by_sector = us_relation_cache.get("by_sector") or {}
                current = by_symbol.get(code)
                label = str(current.get("sector") or "").strip() if isinstance(current, dict) else ""
                label_source = "us_core_screen"
                if not label:
                    # 추적종목이 screen 행에 없으면 저장 CompanyAnalysis의 sector 라벨만 사용한다.
                    # 같은 60초 screen cache 안에서는 그 fallback 라벨도 종목별로 재사용해 디스크 재판독을 막는다.
                    fallback_sectors = us_relation_cache.setdefault("analysis_sector_by_symbol", {})
                    cached_fallback = fallback_sectors.get(code)
                    if isinstance(cached_fallback, str):
                        label = cached_fallback
                    else:
                        try:
                            stored_analysis = company_analyses.load("US", code)
                        except (CompanyAnalysisContractError, OSError, ValueError):
                            stored_analysis = None
                        if stored_analysis is not None:
                            stored_full = build_full_analysis_view(stored_analysis).to_dict()
                            stored_identity = stored_full.get("identity")
                            if isinstance(stored_identity, dict):
                                label = str(stored_identity.get("sector") or "").strip()
                        fallback_sectors[code] = label
                    if label:
                        label_source = "company_analysis.identity+us_core_screen"
                if label:
                    peers = [
                        row for row in (by_sector.get(label) or [])
                        if str(row.get("symbol") or "").upper() != code
                    ]
                    sector = {
                        "status": "LIVE",
                        "label": label,
                        "source": label_source,
                        "peers": [
                            {
                                "symbol": row.get("symbol"),
                                "name": row.get("name"),
                                "market": "US",
                                "market_cap_usd": row.get("market_cap_usd"),
                                "composite_score": row.get("composite_score"),
                            }
                            for row in peers[:8]
                        ],
                        "blank_reason": None,
                    }
                else:
                    sector["blank_reason"] = (
                        "US market-map exchange group은 섹터가 아니며 "
                        "US screen에도 sector 라벨이 없습니다."
                    )
            else:
                sector["blank_reason"] = "검증된 HEALTHY 섹터 멤버십이 없습니다."

        # ownership radar는 큰 surface snapshot 안에 있으므로 매 종목 클릭마다 전체를 다시 순회하지
        # 않는다. snapshot mtime을 revision으로 삼아 reporter→symbol compact index를 한 번만 만든다.
        # 캐시는 판정이 아니라 동일 원장의 검색 인덱스이며 mtime이 바뀌면 전량 폐기한다.
        try:
            relation_revision = Path(surface_snapshot_path).stat().st_mtime_ns
        except OSError:
            relation_revision = None
        relation_cache = getattr(stock_relations, "_surface_relation_cache", None)
        if not isinstance(relation_cache, dict) or relation_cache.get("revision") != relation_revision:
            snapshot = surface.state()
            radar = snapshot.get("stock_ownership_radar") if isinstance(snapshot, dict) else None
            radar_rows = radar.get("rows") if isinstance(radar, dict) else []
            radar_rows = radar_rows if isinstance(radar_rows, list) else []
            owner_meta: dict[str, dict] = {}
            reporters_by_symbol: dict[str, set[str]] = {}
            reporter_members: dict[str, set[str]] = {}
            for row in radar_rows:
                if not isinstance(row, dict):
                    continue
                sym = str(row.get("symbol") or "").strip().upper()
                if not sym:
                    continue
                owner_meta[sym] = {
                    "symbol": row.get("symbol"),
                    "name": row.get("name"),
                    "market": row.get("market"),
                }
                rs = {
                    str(event.get("reporter") or "").strip()
                    for event in (row.get("underlying_events") or [])
                    if isinstance(event, dict) and str(event.get("reporter") or "").strip()
                }
                reporters_by_symbol[sym] = rs
                for reporter in rs:
                    reporter_members.setdefault(reporter, set()).add(sym)

            linked = snapshot.get("linked_ideas") if isinstance(snapshot, dict) else None
            linked_rows = linked.get("rows") if isinstance(linked, dict) else []
            linked_rows = linked_rows if isinstance(linked_rows, list) else []
            linked_counts: dict[str, int] = {}
            for row in linked_rows:
                if not isinstance(row, dict):
                    continue
                seen_symbols = {
                    str(row.get(key) or "").strip().upper()
                    for key in ("symbol", "source_symbol", "target_symbol")
                    if str(row.get(key) or "").strip()
                }
                for sym in seen_symbols:
                    linked_counts[sym] = linked_counts.get(sym, 0) + 1

            # 뉴스 관계는 의미 유사도 추정이 아니라 **완전히 동일한 기사 URL이 여러 종목 행에
            # 실제로 붙은 경우만** 만든다. 그래서 "제목이 비슷하니 관련주" 같은 합성 관계가 없다.
            news_section = snapshot.get("watchlist_news") if isinstance(snapshot, dict) else None
            news_rows = news_section.get("rows") if isinstance(news_section, dict) else []
            news_rows = news_rows if isinstance(news_rows, list) else []
            news_symbol_meta: dict[str, dict] = {}
            news_symbol_urls: dict[str, set[str]] = {}
            news_url_members: dict[str, set[str]] = {}
            news_url_meta: dict[str, dict] = {}
            for news_row in news_rows:
                if not isinstance(news_row, dict):
                    continue
                sym = str(news_row.get("symbol") or "").strip().upper()
                if not sym:
                    continue
                news_symbol_meta[sym] = {
                    "symbol": news_row.get("symbol"),
                    "name": news_row.get("name"),
                    "market": news_row.get("market"),
                }
                for item in news_row.get("items") or []:
                    if not isinstance(item, dict):
                        continue
                    url = str(item.get("url") or "").strip()
                    if not url:
                        continue
                    news_symbol_urls.setdefault(sym, set()).add(url)
                    news_url_members.setdefault(url, set()).add(sym)
                    news_url_meta.setdefault(url, {
                        "url": url,
                        "title": item.get("title"),
                        "source": item.get("source"),
                        "published_at": item.get("published_at"),
                    })
            relation_cache = {
                "revision": relation_revision,
                "owner_meta": owner_meta,
                "reporters_by_symbol": reporters_by_symbol,
                "reporter_members": reporter_members,
                "linked_counts": linked_counts,
                "linked_status": (
                    str(linked.get("status") or "MISSING") if isinstance(linked, dict) else "MISSING"
                ),
                "linked_blank_reason": (
                    linked.get("blank_reason") if isinstance(linked, dict) else "linked_ideas 없음"
                ),
                "news_symbol_meta": news_symbol_meta,
                "news_symbol_urls": news_symbol_urls,
                "news_url_members": news_url_members,
                "news_url_meta": news_url_meta,
                "news_status": (
                    str(news_section.get("status") or "MISSING")
                    if isinstance(news_section, dict) else "MISSING"
                ),
                "news_blank_reason": (
                    news_section.get("blank_reason")
                    if isinstance(news_section, dict) else "watchlist_news 없음"
                ),
            }
            setattr(stock_relations, "_surface_relation_cache", relation_cache)

        owner_meta = relation_cache.get("owner_meta") or {}
        reporters_by_symbol = relation_cache.get("reporters_by_symbol") or {}
        reporter_members = relation_cache.get("reporter_members") or {}
        reporters = reporters_by_symbol.get(code) or set()
        own_center = owner_meta.get(code)
        shared_by_symbol: dict[str, list[str]] = {}
        for reporter in reporters:
            for sym in reporter_members.get(reporter) or set():
                if sym == code:
                    continue
                shared_by_symbol.setdefault(sym, []).append(reporter)
        owner_peers: list[dict] = []
        for sym, shared in shared_by_symbol.items():
            meta = owner_meta.get(sym) or {}
            unique_shared = sorted(set(shared))
            owner_peers.append({
                "symbol": meta.get("symbol") or sym,
                "name": meta.get("name"),
                "market": meta.get("market"),
                "shared_reporters": unique_shared[:4],
                "shared_count": len(unique_shared),
            })
        owner_peers.sort(
            key=lambda row: (-int(row.get("shared_count") or 0), str(row.get("symbol") or ""))
        )
        owner_peers = owner_peers[:6]
        linked_count = int((relation_cache.get("linked_counts") or {}).get(code, 0))
        linked_status = str(relation_cache.get("linked_status") or "MISSING")
        linked_blank_reason = relation_cache.get("linked_blank_reason")

        news_symbol_meta = relation_cache.get("news_symbol_meta") or {}
        news_symbol_urls = relation_cache.get("news_symbol_urls") or {}
        news_url_members = relation_cache.get("news_url_members") or {}
        news_url_meta = relation_cache.get("news_url_meta") or {}
        news_links_by_peer: dict[str, list[str]] = {}
        for url in news_symbol_urls.get(code) or set():
            members = news_url_members.get(url) or set()
            if len(members) < 2:
                continue
            for sym in members:
                if sym != code:
                    news_links_by_peer.setdefault(sym, []).append(url)
        news_peers: list[dict] = []
        for sym, urls in news_links_by_peer.items():
            meta = news_symbol_meta.get(sym) or {}
            unique_urls = sorted(set(urls))
            news_peers.append({
                "symbol": meta.get("symbol") or sym,
                "name": meta.get("name"),
                "market": meta.get("market"),
                "shared_count": len(unique_urls),
                "articles": [
                    news_url_meta[url]
                    for url in unique_urls[:3]
                    if url in news_url_meta
                ],
            })
        news_peers.sort(
            key=lambda row: (-int(row.get("shared_count") or 0), str(row.get("symbol") or ""))
        )
        news_peers = news_peers[:6]
        news_row_present = code in news_symbol_meta
        news_status = "LIVE" if news_peers else ("EMPTY" if news_row_present else "MISSING")
        news_blank_reason = (
            None if news_peers
            else (
                "이 종목과 동일 기사 URL을 공유한 다른 종목이 없습니다."
                if news_row_present else relation_cache.get("news_blank_reason") or "watchlist_news 행 없음"
            )
        )

        # W11-A durable ETF 원장은 전체 holdings를 보존하지만 일반 API는 응답 비대화를 막기 위해
        # fund별 건수만 낸다. 관계 화면에서는 **선택 종목 하나**에 필요한 membership/co-holdings만
        # 작게 투영한다. 이 축은 관찰용(decision_weight=0)이며 섹터 소속 SSOT를 대체하지 않는다.
        etf_memberships: list[dict] = []
        etf_status = "NOT_APPLICABLE" if board != "US" else "MISSING"
        etf_blank_reason = None if board != "US" else "US sector ETF holdings 원장 없음"
        if board == "US":
            from stockbot.shared.paths import us_sector_etf_holdings_path

            etf_path = us_sector_etf_holdings_path(resolved_us_state_dir)
            try:
                etf_payload = read_json_or_none(etf_path)
            except (OSError, ValueError):
                etf_payload = None
            if isinstance(etf_payload, dict) and etf_payload.get("schema") == "us_sector_etf_holdings.v1":
                for fund in etf_payload.get("funds") or []:
                    if not isinstance(fund, dict):
                        continue
                    holdings = [row for row in (fund.get("holdings") or []) if isinstance(row, dict)]
                    own_holding = next(
                        (
                            row for row in holdings
                            if str(row.get("symbol") or "").strip().upper() == code
                        ),
                        None,
                    )
                    if own_holding is None:
                        continue
                    peers = [
                        row for row in holdings
                        if str(row.get("symbol") or "").strip().upper() != code
                    ]
                    peers.sort(
                        key=lambda row: (
                            -(float(row.get("weight_pct"))
                              if row.get("weight_pct") is not None else -1.0),
                            str(row.get("symbol") or ""),
                        )
                    )
                    etf_memberships.append({
                        "fund_ticker": fund.get("fund_ticker"),
                        "fund_name": fund.get("fund_name"),
                        "as_of": fund.get("as_of"),
                        "weight_pct": own_holding.get("weight_pct"),
                        "peers": [
                            {
                                "symbol": row.get("symbol"),
                                "name": row.get("name"),
                                "market": "US",
                                "weight_pct": row.get("weight_pct"),
                            }
                            for row in peers[:6]
                        ],
                    })
                etf_status = "LIVE" if etf_memberships else "EMPTY"
                etf_blank_reason = (
                    None if etf_memberships
                    else "수집된 11개 sector ETF holdings에 선택 종목이 없습니다."
                )
            elif etf_path.exists():
                etf_status = "BROKEN"
                etf_blank_reason = "US sector ETF holdings 원장을 계약으로 읽을 수 없습니다."

        return JSONResponse({
            "ok": True,
            "schema_version": "stock_relations.v1",
            "generated_at_utc": datetime.now(UTC).isoformat(),
            "symbol": code,
            "market": board,
            "center": None if center is None else {
                "symbol": center.get("symbol"),
                "name": center.get("name"),
                "market": center.get("analysis_market") or center.get("market"),
                "sector_quality": center.get("sector_quality"),
            },
            "sector": sector,
            "ownership": {
                "status": "LIVE" if own_center is not None else "MISSING",
                "source": "stock_ownership_radar",
                "center_reporter_count": len(reporters),
                "peers": owner_peers,
                "blank_reason": None if own_center is not None else "ownership radar row 없음",
            },
            "news": {
                "status": news_status,
                "source": "watchlist_news.exact_url",
                "relation_rule": "EXACT_SHARED_URL_ONLY",
                "peers": news_peers,
                "blank_reason": news_blank_reason,
            },
            "etf": {
                "status": etf_status,
                "source": "us_sector_etf_holdings.v1" if board == "US" else None,
                "decision_weight": 0,
                "memberships": etf_memberships,
                "blank_reason": etf_blank_reason,
            },
            "linked_ideas": {
                "status": linked_status,
                "count": linked_count,
                "blank_reason": linked_blank_reason,
            },
            "authority": "READ_ONLY_RELATION_PROJECTION",
        })

    @app.get("/api/stock/analysis")
    def stock_analysis_detail(symbol: str, market: str = "KR") -> JSONResponse:
        """한 종목의 **저장 분석 정본 전량**(quick + full 6탭 본문) — 판독 전용.

        S13-3(2026-09-05): 표면 스냅샷의 ``company_analysis`` 항목은 요약행(목록·가격·레벨·뉴스)
        이고, 리포트 본문은 여기서 읽는다. 소스는 ``data/observe/company_analysis/<MKT>_<SYM>.json``
        정본 하나이고 투영은 producer 와 같은 SSOT(:func:`build_quick_analysis_view` /
        :func:`build_full_analysis_view`)라 **화면이 보던 형상 그대로**다. 네트워크·자격증명·주문
        경로 무접촉이고 새 계산도 하지 않는다(``ANALYZE_SYMBOL`` 생산기는 POST 쪽).

        ``context``(SC-4 횡단면 맥락)는 여기 없다 — 그것은 정본이 아니라 **오늘의 파일들**에서
        export 시점에 조립되므로 표면 요약행이 계속 소유한다.

        부재/손상을 빈 객체로 위장하지 않는다(§3-O②): 미보유 = 404 ``ANALYSIS_NOT_FOUND`` ·
        판독/계약 실패 = 500 ``ANALYSIS_UNREADABLE``(사유 원문 동봉).
        """
        code = str(symbol or "").strip().upper()
        board = str(market or "KR").strip().upper()
        if not code:
            return JSONResponse({
                "ok": False, "error_code": "SYMBOL_REQUIRED", "error": "symbol required",
            }, status_code=400)
        if board not in {"KR", "US"}:
            return JSONResponse({
                "ok": False, "error_code": "MARKET_UNSUPPORTED",
                "error": "market must be KR or US", "symbol": code, "market": board,
            }, status_code=400)
        try:
            analysis = company_analyses.load(board, code)
        except (CompanyAnalysisContractError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False, "error_code": "ANALYSIS_UNREADABLE",
                "error": f"종목분석 정본 판독 실패: {exc}"[:400],
                "symbol": code, "market": board,
            }, status_code=500)
        if analysis is None:
            return JSONResponse({
                "ok": False, "error_code": "ANALYSIS_NOT_FOUND",
                "error": "저장된 종목분석 정본이 없습니다 — 먼저 분석을 실행하십시오.",
                "symbol": code, "market": board,
            }, status_code=404)
        return JSONResponse({
            "ok": True,
            "symbol": analysis.identity.symbol,
            "market": analysis.identity.market,
            "analysis_id": analysis.analysis_id,
            "revision": analysis.revision,
            "evidence_set_id": analysis.evidence.evidence_set_id,
            "quick": build_quick_analysis_view(analysis).to_dict(),
            "full": build_full_analysis_view(analysis).to_dict(),
            "source": "COMPANY_ANALYSIS_STORE",
            "execution_authority": "RESEARCH_ONLY",
        })

    @app.post("/api/stock/analyze")
    def stock_analyze(body: dict) -> JSONResponse:
        """종목 분석 **요청** — analysis_jobs/ PENDING 마커만 write(keyless). 자격증명 워커
        (scripts/analyze_stock.py --next-pending)가 라이브 KIS/DART fetch·계산해 CompanyAnalysis
        영속 + 스냅샷 refresh → desk 가 `company_analysis` 섹션을 폴링해 결과 도착 시 렌더
        (job 상태 섹션이 아니라 산출물 섹션을 본다 — desk.html pollAnalysis). 발주 경로 무접촉.

        ``market`` = ``KR``(기본) | ``US``(SU-1). 기본값이 KR 인 이유는 이 라우트의 기존 호출부
        (스캔 후보·관심종목·core 스크린 행)가 전부 국장이기 때문이다 — 미장은 검색 결과가 실어
        보내는 ``analysis_market`` 로만 US 가 된다(표면이 시장을 추측하지 않는다). 심볼 문법·시장
        어휘 검증은 job 계약 하나가 소유하고 실패 사유를 그대로 400 으로 돌려준다."""
        symbol = str(body.get("symbol") or "").strip()
        name = str(body.get("name") or "").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        try:
            job = submit_analyze_symbol(
                state_dir, symbol=symbol, fallback_name=name or symbol, actor="desk",
                market=market,
            )
        except Exception as exc:  # 계약 오류만 — 파일 write 실패는 정직 표기
            return JSONResponse({"ok": False, "error": str(exc)[:200]}, status_code=400)
        return JSONResponse({"ok": True, "request_id": job.request_id, "symbol": job.symbol,
                             "market": job.market, "status": job.status.value})

    @app.post("/api/stock/evaluate_scenarios")
    def stock_evaluate_scenarios(body: dict) -> JSONResponse:
        """저장 분석 정본 → durable ``EVALUATE_SCENARIOS`` **요청**(PENDING 마커 하나 · keyless).

        판정(matcher 실행)은 여기서 하지 않는다 — 워커 슬롯
        (``scripts/ops/stock_analysis_worker.py`` ``_drain_scenario_evaluations_once``)이 무네트워크로
        처리하고 결과를 같은 job 파일에 영속한다. 결과 판독은 표면 스냅샷
        ``scenario_evaluation_jobs`` 섹션(``/api/surface``)이다. 발주 경로·시나리오 큐 무접촉.

        **identity 는 서버가 저장 분석 정본에서 읽어 각인한다**(응답 ``identity_source`` =
        ``STORED_ANALYSIS``). 화면이 보낸 pin(``analysis_id``/``analysis_revision``/
        ``evidence_set_id``/``bar_revision``)이 있으면 **검증만** 하고(불일치 = 409), 없으면 저장
        분석 값을 쓴다 — 화면이 옛 revision 을 들고 있는 채로 새 분석 위에 평가가 얹히는 경합을
        막는다. 분석이 아직 없거나 봉 identity 가 없으면 **job 을 만들지 않고 400**: 근거 없는
        좌표 합성 금지가 이 job 계약의 존재 이유다(D-047).

        후보 근거(``candidate_id``+``scan_run_id``)는 **화면이 명시할 때만** 실린다. 서버가 종목으로
        후보를 조인하지 않는다(같은 종목의 다른 스캔 근거가 붙는 것을 구조적으로 차단 —
        ``_find_exact_candidate`` 도 같은 규율). 후보 근거가 없으면 job 은 만들어지되 워커가
        ``REJECTED``(``candidate_evidence``/``allowed_playbooks``/``key_levels``)를 영속한다.
        """
        # 심볼은 정본 파일명 어휘(대문자)로 맞춰 찾는다 — 소문자로 조회하면 대소문자 구분
        # 파일시스템에서 "분석 없음"이 되고, 그 문자열이 job 에 각인되면 워커가 저장 분석과
        # identity 불일치로 REJECTED 를 남긴다. 최종 각인 값은 아래에서 정본 identity 로 덮는다.
        symbol = str(body.get("symbol") or "").strip().upper()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({
                "ok": False, "error_code": "SYMBOL_REQUIRED", "error": "symbol required",
            }, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({
                "ok": False, "error_code": "MARKET_UNSUPPORTED",
                "error": "market must be KR or US",
            }, status_code=400)
        candidate_id = str(body.get("candidate_id") or "").strip() or None
        scan_run_id = str(body.get("scan_run_id") or "").strip() or None
        if (candidate_id is None) != (scan_run_id is None):
            return JSONResponse({
                "ok": False, "error_code": "CANDIDATE_IDENTITY_INCOMPLETE",
                "error": "candidate_id 와 scan_run_id 는 함께 보내야 합니다 — 한쪽만으로는 "
                         "어떤 스캔 근거인지 확정되지 않습니다.",
            }, status_code=400)
        if candidate_id is not None and market != "KR":
            # 후보 근거 해소는 KR 관측 루트(candidates_dir(observe_dir))만 훑는다. 미장 후보는
            # 별도 루트(data/us/observe/candidates)라 여기서 pin 하면 영원히 REJECTED 가 된다.
            return JSONResponse({
                "ok": False, "error_code": "CANDIDATE_MARKET_UNSUPPORTED",
                "error": "미장 후보 근거 pin 은 아직 배선되지 않았습니다(US 후보는 별도 관측 루트).",
            }, status_code=400)
        try:
            analysis = company_analyses.load(market, symbol)
        except (CompanyAnalysisContractError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False, "error_code": "ANALYSIS_UNREADABLE",
                "error": f"종목분석 정본 판독 실패: {exc}"[:400],
            }, status_code=500)
        if analysis is None:
            return JSONResponse({
                "ok": False, "error_code": "ANALYSIS_REQUIRED",
                "error": "저장된 종목분석이 없어 시나리오 평가 근거를 만들 수 없습니다. "
                         "종목분석을 먼저 실행하십시오.",
                "symbol": symbol, "market": market,
            }, status_code=400)
        if analysis.market_snapshot is None:
            return JSONResponse({
                "ok": False, "error_code": "BAR_REVISION_MISSING",
                "error": "저장된 분석에 봉 identity(market_snapshot.bar_revision)가 없어 "
                         "평가 요청을 만들 수 없습니다.",
                "symbol": symbol, "market": market,
                "analysis_id": analysis.analysis_id,
            }, status_code=400)
        identity = {
            "analysis_id": analysis.analysis_id,
            "analysis_revision": analysis.revision,
            "evidence_set_id": analysis.evidence.evidence_set_id,
            "bar_revision": analysis.market_snapshot.bar_revision,
        }
        mismatched = sorted(
            key for key, current in identity.items()
            if str(body.get(key) or "").strip() not in {"", current}
        )
        if mismatched:
            return JSONResponse({
                "ok": False, "error_code": "ANALYSIS_IDENTITY_MISMATCH",
                "error": "요청이 pin 한 분석 identity 가 현재 정본과 다릅니다. 최신 분석으로 "
                         "다시 요청하십시오.",
                "mismatched_fields": mismatched,
                "current": identity,
                "retryable": True,
            }, status_code=409)
        expected = {
            # 저장 분석이 각인한 **정본** 심볼·시장으로 job 을 만든다. 요청 문자열을 그대로 쓰면
            # 표기가 조금만 달라도 워커가 ``exact_analysis_identity`` 불일치로 REJECTED 를 남긴다.
            "symbol": analysis.identity.symbol, "market": analysis.identity.market,
            **identity,
            "candidate_id": candidate_id, "scan_run_id": scan_run_id,
        }
        request_id = _scenario_evaluation_request_id(expected)
        store = ScenarioEvaluationJobStore(state_dir)
        try:
            existing = store.load(request_id)
        except (ScenarioEvaluationJobError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False, "error_code": "EVALUATION_JOB_UNREADABLE",
                "error": f"기존 평가 요청 판독 실패: {exc}"[:300], "request_id": request_id,
            }, status_code=500)
        if existing is not None:
            actual = {
                "symbol": existing.symbol, "market": existing.market,
                "analysis_id": existing.analysis_id,
                "analysis_revision": existing.analysis_revision,
                "evidence_set_id": existing.evidence_set_id,
                "bar_revision": existing.bar_revision,
                "candidate_id": existing.candidate_id, "scan_run_id": existing.scan_run_id,
            }
            if actual != expected:
                # 해시 충돌 등으로 다른 요청 위에 덮어쓰는 경로를 구조적으로 막는다(영수증 위조 금지).
                return JSONResponse({
                    "ok": False, "error_code": "REQUEST_ID_COLLISION",
                    "error": "같은 request_id 에 다른 identity 의 평가 요청이 이미 있습니다.",
                    "request_id": request_id,
                }, status_code=409)
            job, reused = existing, True
        else:
            try:
                job = submit_scenario_evaluation(
                    state_dir,
                    symbol=expected["symbol"],
                    actor="desk",
                    market=expected["market"],
                    candidate_id=candidate_id,
                    scan_run_id=scan_run_id,
                    requested_at=datetime.now(UTC).isoformat(),
                    request_id=request_id,
                    **identity,
                )
            except (ScenarioEvaluationJobError, TypeError, ValueError) as exc:
                return JSONResponse({
                    "ok": False, "error_code": "EVALUATION_JOB_REJECTED",
                    "error": str(exc)[:300], "request_id": request_id,
                }, status_code=400)
            except OSError as exc:
                return JSONResponse({
                    "ok": False, "error_code": "EVALUATION_JOB_WRITE_FAILED",
                    "error": f"평가 요청 write 실패: {exc}"[:300], "request_id": request_id,
                }, status_code=500)
            reused = False
        return JSONResponse({
            "ok": True,
            "request_id": job.request_id,
            "status": job.status.value,
            "symbol": job.symbol,
            "market": job.market,
            **identity,
            "candidate_id": job.candidate_id,
            "scan_run_id": job.scan_run_id,
            # 화면이 "내가 보낸 값으로 평가됐다"고 오해하지 않도록 identity 출처를 각인한다.
            "identity_source": "STORED_ANALYSIS",
            # 같은 identity 재요청은 새 job 을 만들지 않고 기존 영수증을 그대로 돌려준다.
            "reused": reused,
            "detail": job.detail,
            "missing_capabilities": list(job.missing_capabilities),
            # 판정은 워커 슬롯 소관 — "저장됐지만 아직 판정 전"을 숨기지 않는다.
            "evaluation": "PENDING_WORKER" if job.status.value == "PENDING" else "COMPLETED",
        })

    @app.get("/api/stock/research/cached")
    def stock_research_cached(symbol: str = "", market: str = "KR") -> JSONResponse:
        """Return last-good research immediately, marking an analysis mismatch as stale."""
        normalized_symbol = str(symbol or "").strip().upper()
        normalized_market = str(market or "KR").strip().upper()
        if not normalized_symbol or normalized_market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "valid symbol and market required"}, status_code=400)
        try:
            analysis = company_analyses.load(normalized_market, normalized_symbol)
            cached = read_json_or_none(company_research_advice_path(
                state_dir, normalized_market, normalized_symbol,
            ))
        except (CompanyAnalysisContractError, OSError, ValueError) as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:400]}, status_code=500)
        if (
            analysis is None
            or not isinstance(cached, dict)
            or cached.get("execution_authority") != "RESEARCH_ONLY"
        ):
            return JSONResponse({
                "ok": False,
                "error_code": "CURRENT_RESEARCH_CACHE_MISS",
                "symbol": normalized_symbol,
                "market": normalized_market,
            }, status_code=404)
        stale = cached.get("source_analysis_id") != analysis.analysis_id
        public_advice = {key: value for key, value in cached.items() if key != "fact_sheet"}
        return JSONResponse({
            "ok": True,
            "symbol": normalized_symbol,
            "market": normalized_market,
            "cached": True,
            "stale": stale,
            "current_analysis_id": analysis.analysis_id,
            "execution_authority": "RESEARCH_ONLY",
            "advice": public_advice,
        })

    @app.post("/api/stock/research")
    def stock_research(body: dict) -> JSONResponse:
        """Exact CompanyAnalysis → independent hedge-fund-style research brief.

        This route requires neither a holding nor Shadow/runner state.  It reads the durable company
        revision produced by ``ANALYZE_SYMBOL``, adds current read-only surface context and relevant
        local knowledge, then calls the local LLM under a fixed research-only schema.  The result is
        cached by analysis/content fingerprint and is never consumed by an order path.
        """
        symbol = str(body.get("symbol") or "").strip().upper()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse(
                {"ok": False, "error": "market must be KR or US"}, status_code=400,
            )
        try:
            analysis = company_analyses.load(market, symbol)
        except (CompanyAnalysisContractError, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_UNREADABLE",
                "error": f"종목분석 정본 판독 실패: {exc}"[:400],
            }, status_code=500)
        if analysis is None:
            return JSONResponse({
                "ok": False,
                "error_code": "ANALYSIS_REQUIRED",
                "error": "먼저 종목분석을 완료해야 리서치 브리핑을 만들 수 있습니다.",
                "symbol": symbol,
                "market": market,
            }, status_code=409)
        dependency_error = _analysis_dependency_guard(
            body,
            symbol=symbol,
            market=market,
            current_analysis_id=analysis.analysis_id,
        )
        if dependency_error is not None:
            return dependency_error
        snapshot = surface.state()
        quote_state = quotes_snapshot(state_dir)
        analysis_price_receipt = (
            {
                "value": str(analysis.market_snapshot.price),
                "as_of": analysis.market_snapshot.price_as_of,
                "source": "company_analysis.market_snapshot",
                "stale": True,
                "status": "ANALYSIS_SNAPSHOT",
                "session": None,
                "blank_reason": "세션 시세 미확보 — 분석 시점 가격 참고값",
            }
            if analysis.market_snapshot is not None else None
        )
        research_context = _company_research_context(
            snapshot, symbol, market, quote_snapshot=quote_state,
            identity_override={
                "symbol": analysis.identity.symbol,
                "name": analysis.identity.name,
                "market": analysis.identity.market,
                "sector": analysis.identity.sector,
                "industry": analysis.identity.industry,
            },
            fallback_price_receipt=analysis_price_receipt,
        )
        try:
            decision_packet = build_company_decision_packet(
                analysis, context=research_context,
            )
            persist_company_decision_packet(decision_packet, state_dir=state_dir)
            advice, cached = company_research(
                analysis,
                context=research_context,
                decision_packet=decision_packet,
                state_dir=state_dir,
                knowledge_root=knowledge_root,
                force=body.get("force") is True,
            )
        except (CompanyResearchAdviceUnavailable, OSError, ValueError) as exc:
            return JSONResponse({
                "ok": False,
                "error_code": "RESEARCH_ADVISOR_UNAVAILABLE",
                "error": str(exc)[:500],
                "symbol": symbol,
                "market": market,
            }, status_code=502)
        # Full fact sheet remains in the durable audit cache; the browser only needs the briefing.
        public_advice = {key: value for key, value in advice.items() if key != "fact_sheet"}
        public_advice.setdefault(
            "horizon_decision_scores",
            decision_packet["company_facts"].get("horizon_decision_scores"),
        )
        public_advice.setdefault("decision_packet_id", decision_packet["packet_id"])
        return JSONResponse({
            "ok": True,
            "symbol": symbol,
            "market": market,
            "cached": cached,
            "execution_authority": "RESEARCH_ONLY",
            "decision_packet_id": decision_packet["packet_id"],
            "horizon_decision_scores": decision_packet["company_facts"].get(
                "horizon_decision_scores"
            ),
            "advice": public_advice,
        })

    @app.get("/api/reports")
    def broker_report_list(symbol: str = "") -> JSONResponse:
        """증권사 리포트 판독(read-only) — 종목 목록 + 미매칭 + 인박스 처리 대기 건수.

        한 번의 요청으로 카드 하나를 다 그린다(종목 섹션 · UNMATCHED 섹션 · '업로드했지만 아직
        처리 전' 건수). ``symbol`` 이 없으면 종목 섹션은 null 이고 미매칭·대기만 돌려준다.
        원문 PDF 는 서빙하지 않는다 — 파일명과 보관 경로만 알려주고 열람은 owner 로컬 파일로 한다.
        """
        return JSONResponse(broker_reports.snapshot(str(symbol or "").strip() or None))

    @app.get("/api/reports/library")
    def broker_report_library(limit: int = 30) -> JSONResponse:
        """자료실(KN-3) — 전 종목·전 종류 문서를 최근 처리순으로. read-only."""
        return JSONResponse({"ok": True, **broker_reports.library(limit)})

    @app.post("/api/reports/upload")
    async def broker_report_upload(request: Request, filename: str = "") -> JSONResponse:
        """리포트 PDF 업로드 — **인박스에 파일만 저장**하고 파싱·요약은 워커가 한다.

        본문은 raw PDF 바이트다(``fetch(url, {method:'POST', body: file})``). multipart 를 쓰지
        않는 이유는 그것이 ``python-multipart`` 설치를 요구하는데(2026-08-05 실측 미설치) 의존성
        추가는 대표님 승인 사항이기 때문이다 — 파일 하나를 받는 데 새 의존성을 들이지 않는다.

        검증(크기·PDF 매직바이트·파일명)은 :func:`save_inbox_upload` 한 곳이 소유한다. 저장 =
        네트워크 0 · 주문 경로 0 · 원문 재배포 0.
        """
        declared = request.headers.get("content-length")
        if declared is not None and declared.isdigit() and int(declared) > MAX_UPLOAD_BYTES:
            return JSONResponse(
                {"ok": False,
                 "error": f"파일이 상한({MAX_UPLOAD_BYTES // 1024 // 1024}MB)을 넘습니다."},
                status_code=413,
            )
        # 헤더는 신뢰하지 않는다(부재·위조 가능) — **스트림을 읽으면서 누적 상한을 건다**.
        # 전량을 메모리에 올린 뒤 재는 구 코드는 20MB 상한을 선언만 하고 지키지 못했다(교차검수 S2).
        chunks: list[bytes] = []
        received = 0
        async for chunk in request.stream():
            received += len(chunk)
            if received > MAX_UPLOAD_BYTES:
                return JSONResponse(
                    {"ok": False,
                     "error": (f"파일이 상한({MAX_UPLOAD_BYTES // 1024 // 1024}MB)을 넘어 "
                               "수신을 중단했습니다.")},
                    status_code=413,
                )
            chunks.append(chunk)
        data = b"".join(chunks)
        try:
            saved = save_inbox_upload(data, filename, inbox_dir=inbox_dir)
        except BrokerReportIntakeError as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:200]}, status_code=400)
        except OSError as exc:
            return JSONResponse({"ok": False, "error": f"인박스 저장 실패: {exc}"[:200]},
                                status_code=500)
        return JSONResponse({
            "ok": True,
            "saved_as": saved.name,
            "bytes": len(data),
            # 처리(텍스트 추출·종목 매칭·요약)는 워커 소관 — "저장됐지만 아직 안 읽혔다"를 숨기지 않는다.
            "parse": "PENDING_WORKER",
            "inbox_pending": broker_reports.inbox_pending(),
        })

    @app.get("/api/portfolio/thesis_prefill")
    def thesis_prefill_route(symbol: str = "") -> JSONResponse:
        """QP 목표가 후보 칩(read-only) — 컨센서스·증권사 리포트·기술적 저항·참조 배수.

        **제안일 뿐이다**: 칩을 누르면 입력란이 채워지고, 제출은 사람이 따로 누른다. 소스가 없으면
        그 칩을 만들지 않고 왜 없는지 말한다(가짜 후보 금지).
        """
        code = str(symbol or "").strip()
        if not code:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        return JSONResponse({
            "ok": True,
            **thesis_prefill(code, observe_dir=observe_dir, state_dir=state_dir),
        })

    @app.post("/api/portfolio/thesis_draft")
    def thesis_draft_route(body: dict) -> JSONResponse:
        """QP 논지·무효화 **초안** 생성(로컬 LLM · 버튼 트리거 · 동기).

        동기 호출인 이유: 같은 화면의 조언 경로(``/api/position/manual/advice``)가 이미 같은 형상
        (버튼 → 로딩 상태 → 결과)으로 검증돼 있어 새 job 종류를 만들 이유가 없다. 폼을 열 때는
        호출하지 않는다(열자마자 수십 초 대기가 걸리면 폼이 막힌다).

        산출은 텍스트 두 줄이고 **자동 제출은 없다** — 편입 요청은 여전히 사람이 누르는
        ``POST /api/portfolio/jobs`` 하나뿐이다.
        """
        symbol = str(body.get("symbol") or "").strip()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        prefill = thesis_prefill(symbol, observe_dir=observe_dir, state_dir=state_dir)
        analysis = load_analysis_view(observe_dir, symbol)
        draft_fn = thesis_draft_fn or generate_thesis_draft
        try:
            draft = draft_fn(
                symbol, analysis=analysis, chips=prefill.get("chips") or (),
                price=prefill.get("price"), knowledge_root=knowledge_root,
            )
        except ThesisDraftUnavailable as exc:
            return JSONResponse({"ok": False, "symbol": symbol, "error": str(exc)[:300]},
                                status_code=502)
        return JSONResponse({"ok": True, "symbol": symbol, **draft.to_dict()})

    @app.get("/api/quotes")
    def quotes() -> JSONResponse:
        """QL 시세 판독(read-only) — 워커가 폴한 현재가·전일 대비 + 행별 나이/STALE 판정.

        대시보드는 KIS 를 부르지 않는다(무키 표면 불변). 값이 없으면 사유가 함께 온다 —
        "시세 없음"을 빈칸으로 강등하지 않는다.
        """
        return JSONResponse({"ok": True, **quotes_snapshot(state_dir)})

    @app.post("/api/quote_watch")
    def quote_watch(body: dict) -> JSONResponse:
        """"보는 중" 마커 — 분석 화면을 여는 동안 그 종목만 고빈도 폴 대상이 된다(TTL 2분).

        화면을 닫으면 마커가 만료돼 자동으로 기본 폴로 돌아간다(비열람 종목 콜 낭비 0). 이 라우트는
        파일 하나만 쓰고 시세를 직접 받지 않는다 — 폴은 워커 소관이다.
        """
        symbol = str(body.get("symbol") or "").strip()
        market = str(body.get("market") or "KR").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        try:
            write_watch_marker(state_dir, symbol, market)
        except ValueError as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:200]}, status_code=400)
        except OSError as exc:
            return JSONResponse({"ok": False, "error": f"마커 write 실패: {exc}"[:200]},
                                status_code=500)
        return JSONResponse({
            "ok": True, "symbol": symbol, "market": market,
            # 갱신 주체는 워커다 — "요청은 됐지만 값은 아직"을 숨기지 않는다.
            "poll": "PENDING_WORKER",
        })

    @app.get("/api/knowledge")
    def knowledge_status() -> JSONResponse:
        """KN-2 지식 현황(read-only) — kind 별 건수·커버 종목/섹터·최근 등록.

        생산자는 분석 워커(리포트·전략 제안 처리 시 자동 축적)이고 이 라우트는 디스크를 읽기만
        한다. 지식은 advisor **프롬프트 자료**로 쓰이며 여기서 어떤 판단도 만들지 않는다.
        """
        return JSONResponse({"ok": True, **knowledge_summary(knowledge_root)})

    @app.get("/api/strategy_proposals")
    def strategy_proposal_list() -> JSONResponse:
        """KN-1 전략 제안 목록(read-only) — 신규/변형 · 이미 있음 · 결정 완료로 나눠 투영."""
        return JSONResponse({"ok": True, **proposals_snapshot(observe_dir)})

    @app.post("/api/strategy_proposals/decision")
    def strategy_proposal_decision(body: dict) -> JSONResponse:
        """owner 채택/기각 기록. **구현 착수가 아니다** — 제안 파일의 status 만 바꾼다.

        채택(ADOPT)은 "다음 세션에서 Claude 에게 구현을 지시할 대상"이라는 표시이고, 이 라우트는
        엔진·검색식·playbook 어디에도 쓰지 않는다(전략 어휘 신설 = 사람 검수를 거친 코드 변경뿐).
        기각(REJECT)은 사유가 필수다 — 왜 버렸는지가 남아야 같은 제안이 다시 올라왔을 때 판단이 선다.

        원장이 아니라 제안 기록이라 worker 단일 writer 규율 밖이다(근거 = 저장소 모듈 도크스트링:
        워커는 새 파일 생성만·데스크는 status 만 수정 → 겹치는 필드 0).
        """
        proposal_id = str(body.get("proposal_id") or "").strip()
        decision = str(body.get("decision") or body.get("action") or "").strip().upper()
        if not proposal_id:
            return JSONResponse({"ok": False, "error": "proposal_id required"}, status_code=400)
        try:
            updated = apply_decision(
                observe_dir, proposal_id, decision=decision,
                reason=body.get("reason"), actor="desk",
            )
        except StrategyProposalStoreError as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:300]}, status_code=400)
        except OSError as exc:
            return JSONResponse({"ok": False, "error": f"제안 기록 저장 실패: {exc}"[:200]},
                                status_code=500)
        return JSONResponse({
            "ok": True,
            "proposal_id": updated.proposal_id,
            "status": updated.status,
            "decided_at": updated.decided_at,
            "decision_reason": updated.decision_reason,
            # 채택 = 표시일 뿐이라는 사실을 응답에도 싣는다(화면 문구와 같은 소스).
            "implementation": "NOT_STARTED — 다음 세션에서 Claude 에게 구현을 지시하세요",
        })

    @app.post("/api/portfolio/jobs")
    def portfolio_admission_job(body: dict) -> JSONResponse:
        """KP-3b 포트폴리오 **편입/재목표/제거 요청** — portfolio_admission_jobs/ PENDING 마커만 write.

        대시보드는 목표 원장(``portfolio_targets.json``·``portfolio_events.jsonl``)에 **쓰지 않는다**:
        원장 writer 는 워커(``scripts/ops/stock_analysis_worker.py``) 하나뿐이고, 그래서 read-modify-
        write 의 revision 가드가 2-writer TOCTOU 로 뚫릴 여지가 구조적으로 없다. 여기 라우트는
        ``/api/stock/analyze`` 와 같은 형상이다(요청 마커 생성 → 워커가 처리 → 화면이 폴링).

        body: ``{kind: "ADMIT"|"RETARGET"|"REMOVE", symbol, analysis_revision?, reason_codes?,
        target_weight_frac?(RETARGET 필수), exit_thesis?(ADMIT 필수)}``. 검증은 job 계약이 하고
        실패는 사유 그대로 400 이다(조용한 기본값 대체 금지).

        ``exit_thesis`` = KP-5a 편입 계획 ``{target_price_krw, target_action, thesis_note,
        invalidation_note, review_horizon_days?}``. **ADMIT 은 이것 없이 통과하지 못한다** — 계획된
        익절만 허용되는 매도 규율(§운용 철학 재정의 2항)의 입력 지점이고, 이 라우트는 기본값을
        지어내지 않는다(계획은 사람이 적는 것이지 서버가 채우는 값이 아니다).

        비중 규율: **편입 비중·sleeve 는 서버 기본값(CORE·4%)이고 요청이 고르지 못한다**(동일가중
        1/25). 그것을 바꾸는 유일한 경로가 ``RETARGET`` 이고 owner 재량 조정용이다 — 그래서
        ``target_weight_frac`` 은 이 kind 에서만 읽는다(ADMIT 에 실어 보내도 무시가 아니라 애초에
        전달되지 않는다). 증액/감축 방향 선언은 job 계약 소관(``analysis_revision`` 유무)이고
        실제 방향과의 대조는 원장을 읽는 워커가 한다.
        """
        symbol = str(body.get("symbol") or "").strip()
        market = str(body.get("market") or "KR").strip().upper()
        kind = str(body.get("kind") or "").strip().upper()
        if not symbol:
            return JSONResponse({"ok": False, "error": "symbol required"}, status_code=400)
        if market not in {"KR", "US"}:
            return JSONResponse({"ok": False, "error": "market must be KR or US"}, status_code=400)
        if kind not in {"ADMIT", "RETARGET", "REMOVE"}:
            return JSONResponse(
                {"ok": False, "error": "kind must be ADMIT, RETARGET or REMOVE"},
                status_code=400,
            )
        raw_reasons = body.get("reason_codes")
        if raw_reasons is None:
            raw_reasons = body.get("reason")
        if isinstance(raw_reasons, str):
            reasons: tuple[str, ...] | None = (raw_reasons,) if raw_reasons.strip() else None
        elif isinstance(raw_reasons, list):
            reasons = tuple(str(item) for item in raw_reasons)
        elif raw_reasons is None:
            reasons = None
        else:
            return JSONResponse({"ok": False, "error": "reason_codes must be a string or array"},
                                status_code=400)
        revision = body.get("analysis_revision")
        weight: float | None = None
        if kind == "RETARGET":
            raw_weight = body.get("target_weight_frac")
            if isinstance(raw_weight, bool) or not isinstance(raw_weight, (int, float)):
                return JSONResponse(
                    {"ok": False,
                     "error": "RETARGET requires a numeric target_weight_frac (총자본 대비 비율)"},
                    status_code=400,
                )
            weight = float(raw_weight)
        raw_thesis = body.get("exit_thesis")
        if market == "US":
            us_thesis: UsExitThesis | None = None
            if raw_thesis is not None:
                if not isinstance(raw_thesis, dict):
                    return JSONResponse(
                        {"ok": False, "error": "exit_thesis must be an object"}, status_code=400,
                    )
                try:
                    us_thesis = UsExitThesis.from_dict(raw_thesis)
                except UsPortfolioError as exc:
                    return JSONResponse({"ok": False, "error": str(exc)[:300]}, status_code=400)
            try:
                job = submit_us_portfolio_job(
                    resolved_us_state_dir,
                    kind=kind,
                    symbol=symbol,
                    analysis_revision=None if revision is None else str(revision),
                    reason_codes=reasons or (),
                    target_weight_frac=weight,
                    exit_thesis=us_thesis,
                )
            except (UsPortfolioError, ValueError) as exc:
                return JSONResponse({"ok": False, "error": str(exc)[:300]}, status_code=400)
            except OSError as exc:
                return JSONResponse(
                    {"ok": False, "error": f"US 요청 마커 write 실패: {exc}"[:200]},
                    status_code=500,
                )
            return JSONResponse({
                "ok": True,
                "market": "US",
                "currency": "USD",
                "request_id": job.request_id,
                "kind": job.kind.value,
                "symbol": job.symbol,
                "status": job.status.value,
                "target_weight_frac": job.target_weight_frac,
                "reason_codes": list(job.reason_codes),
                "exit_thesis": None if job.exit_thesis is None else job.exit_thesis.to_dict(),
                "ledger_apply": "PENDING_WORKER",
                "execution_authority": "NONE",
            })
        thesis: ExitThesis | None = None
        if raw_thesis is not None:
            if not isinstance(raw_thesis, dict):
                return JSONResponse(
                    {"ok": False, "error": "exit_thesis must be an object"}, status_code=400,
                )
            try:
                # 계약이 유일한 검증자다 — 라우트가 값을 다듬거나 기본값을 채우면 화면이 보낸 계획과
                # 원장에 남는 계획이 달라진다.
                thesis = ExitThesis.from_dict(raw_thesis)
            except PortfolioLedgerError as exc:
                return JSONResponse({"ok": False, "error": str(exc)[:300]}, status_code=400)
        try:
            job = submit_portfolio_admission(
                state_dir,
                kind=kind,
                symbol=symbol,
                actor="desk",
                analysis_revision=None if revision is None else str(revision),
                reason_codes=reasons,
                # ADMIT/REMOVE 는 None 그대로 = 서버 기본값(4%)·제거(정의상 0). 요청이 편입 비중을
                # 고르는 경로는 열지 않는다(동일가중 규율 — 위 docstring).
                target_weight_frac=weight,
                exit_thesis=thesis,
            )
        except (PortfolioAdmissionJobError, ValueError) as exc:
            return JSONResponse({"ok": False, "error": str(exc)[:300]}, status_code=400)
        except OSError as exc:
            return JSONResponse({"ok": False, "error": f"요청 마커 write 실패: {exc}"[:200]},
                                status_code=500)
        return JSONResponse({
            "ok": True,
            "request_id": job.request_id,
            "kind": job.kind.value,
            "symbol": job.symbol,
            "status": job.status.value,
            "target_weight_frac": job.target_weight_frac,
            "reason_codes": list(job.reason_codes),
            # 접수된 계획을 그대로 되돌려준다 — 화면이 "무엇이 저장됐나"를 자기 입력이 아니라 응답으로
            # 확인한다(정규화·거부 없이 통과했는지가 여기서 보인다).
            "exit_thesis": None if job.exit_thesis is None else job.exit_thesis.to_dict(),
            # 원장 반영은 워커 소관 — "요청은 저장됐지만 목표는 아직"을 숨기지 않는다.
            "ledger_apply": "PENDING_WORKER",
        })

    return app


def main() -> None:  # pragma: no cover -- thin uvicorn launcher
    import uvicorn

    from stockbot.shared.utils.env_loader import Settings, load_env

    # The dashboard reads NO secrets (it only reads data/state + data/ledger files), so it
    # must boot with defaults even when .env is absent. load_env raises if the file is missing,
    # so only call it when .env actually exists; otherwise run on built-in defaults.
    env_path = Path(".env")
    settings = load_env(env_path) if env_path.exists() else Settings({}, source="<defaults>")
    state_dir = settings.get("DASHBOARD_STATE_DIR", DATA_STATE_DIR)
    log_dir = settings.get("DASHBOARD_LOG_DIR", DATA_LEDGER_DIR)
    verdict_dir = settings.get("DASHBOARD_VERDICT_DIR", DEFAULT_VERDICT_DIR) or DEFAULT_VERDICT_DIR
    candidates_dir = settings.get("DASHBOARD_CANDIDATES_DIR", DEFAULT_CANDIDATES_DIR) or DEFAULT_CANDIDATES_DIR
    improvement_dir = settings.get("DASHBOARD_IMPROVEMENT_DIR", DEFAULT_IMPROVEMENT_DIR) or DEFAULT_IMPROVEMENT_DIR
    eod_review_dir_setting = settings.get("DASHBOARD_EOD_REVIEW_DIR", DEFAULT_EOD_REVIEW_DIR) or DEFAULT_EOD_REVIEW_DIR
    surface_snapshot = (
        settings.get("DASHBOARD_SURFACE_SNAPSHOT", DEFAULT_SURFACE_SNAPSHOT) or DEFAULT_SURFACE_SNAPSHOT
    )
    # US producer와 같은 계층 루트가 권위다. 구 dashboard 전용 override는 명시된 경우만 우선하고,
    # 평상시에는 US_DATA_OBSERVE_DIR/candidates를 따라 producer-reader split을 막는다.
    us_observe_root = settings.get("US_DATA_OBSERVE_DIR", "data/us/observe") or "data/us/observe"
    us_candidates = (
        settings.get("US_DASHBOARD_CANDIDATES_DIR")
        or str(Path(us_observe_root) / "candidates")
    )
    # US-1 스크린(us observe)·forward 등록부(us learning)도 producer 와 같은 계층-루트 해석을 쓴다 —
    # 워커 슬롯과 화면이 다른 루트를 보면 "미장 스크린 없음"이 된다.
    us_learning = (
        settings.get("US_DATA_LEARNING_DIR", DEFAULT_US_LEARNING_DIR) or DEFAULT_US_LEARNING_DIR
    )
    us_ledger = settings.get("US_DASHBOARD_LEDGER_DIR", DEFAULT_US_LEDGER_DIR) or DEFAULT_US_LEDGER_DIR
    us_state = (
        settings.get("US_DASHBOARD_STATE_DIR")
        or settings.get("US_DATA_STATE_DIR")
        or DEFAULT_US_STATE_DIR
    )
    # 자본곡선 원장은 producer(stockbot.app.runner._resolve_equity_curve_paths)와 같은 env 해석으로
    # 푼다 — DATA_LEARNING_DIR 이 설정된 환경에서 화면만 기본 경로를 읽어 "원장 없음"이 되는 분기 차단.
    equity_curve = equity_curve_path(resolve_learning_dir(settings), mode="counterfactual")
    # SC-2 스크린(observe 계층)·forward 리포트(learning 계층)도 같은 계층-루트 해석을 쓴다 —
    # producer(scripts/run_core_screen.py)와 화면이 다른 루트를 보면 "스크린 없음"이 된다.
    observe_root = resolve_observe_dir(settings)
    learning_root = resolve_learning_dir(settings)
    # 증권사 리포트 인박스 — **워커와 같은 해석기**를 쓴다(데스크가 넣은 PDF 를 워커가 집어 가야
    # 기능이 성립한다. 한쪽만 오버라이드를 적용하면 업로드가 영영 처리되지 않는다).
    inbox_root = resolve_inbox_dir(settings)
    # 지식 베이스도 같은 해석기 — 워커가 쌓고 러너 해석·데스크 조언이 읽는다(경로가 갈리면
    # 쌓인 지식이 판단에 안 들어간다).
    knowledge_root = resolve_knowledge_dir(settings)
    port = settings.get_int("DASHBOARD_PORT", DEFAULT_PORT)
    # 키워드 호출 — 인자 하나가 새로 끼면 위치 인자가 조용히 밀려 다른 경로를 읽는다(§3-J).
    app = create_app(
        state_dir,
        log_dir,
        verdict_dir=verdict_dir,
        candidates_dir=candidates_dir,
        improvement_dir=improvement_dir,
        eod_review_dir=eod_review_dir_setting,
        surface_snapshot_path=surface_snapshot,
        equity_curve_path=equity_curve,
        us_candidates_dir=us_candidates,
        us_ledger_dir=us_ledger,
        us_state_dir=us_state,
        us_observe_dir=us_observe_root,
        us_learning_dir=us_learning,
        observe_dir=observe_root,
        learning_dir=learning_root,
        inbox_dir=inbox_root,
        knowledge_root=knowledge_root,
    )
    uvicorn.run(app, host="127.0.0.1", port=port)


if __name__ == "__main__":  # pragma: no cover
    main()
