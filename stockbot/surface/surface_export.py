"""Surface snapshot export producer (S6-A / D4).

The trade runner writes ONE durable JSON snapshot (``data/observe/surface_snapshot.json``)
that the operator surfaces (dashboard / discord / telegram) read DIRECTLY. The surface is a
pure CONSUMER of this file — it never imports the trade core and never touches the live loop's
in-tick state, so it renders even when the bot is OFF (통점 e: "봇 off 에도 표시"). This mirrors
the crypto ``crypto_dashboard_state`` pattern: the core periodically exports ONE snapshot; the web
app reads only that file (no DB, no cross-process coordination).

Sources are DURABLE stores read defensively (never raise):
  - watchlist        : ``WatchlistCurationStore`` (매일 감시할 종목 큐레이션 SSOT)
  - scenarios        : ``ScenarioQueueStore`` (진입 前 시나리오 — 2단 라벨·좌표·gap_reason·상태)
  - positions/perf   : ``RuntimeStateStore`` (관리 중 포지션 + daily realized P&L + peak equity)
  - candidates       : 최신 candidate export 파일(candidate.v1) 요약
  - system           : order/observe heartbeat liveness + kill-switch 상태

honest-blank vs broken-blank (D4 필드 규율)
-------------------------------------------
각 섹션은 두 종류의 "빈 값"을 **구분**한다(원칙 D — 빈칸이 '정상 대기'인지 '고장'인지 오도 금지):
  - honest-blank  : 소스는 정상 읽혔으나 아직 데이터가 없다 → ``blank_reason`` 에 사유 문자열,
                    ``error`` 는 None.
  - broken-blank  : 소스 읽기가 실패했다(손상/IO) → ``error`` 에 사유 문자열(사문 유실 방지).
소비자는 ``error`` 가 있으면 "고장 의심", ``blank_reason`` 만 있으면 "정상 0건"으로 렌더한다.

비밀값 0 (redaction)
--------------------
스냅샷은 **화이트리스트 필드만** 투영한다 — raw dict(env·candidate_view 등)를 통째로 직렬화하지
않는다. 계좌번호·앱키·토큰은 어떤 durable 소스에도 실리지 않고(candidate.v1·runtime_state 계약),
투영 필드에도 포함되지 않으므로 구조적으로 누출 불가(redaction 테스트가 강제).

read-only — 주문/리스크/정책 변경 0. export 전용.
"""
from __future__ import annotations

import hashlib
import json
import math
import mmap
import os
import re
import time as _time
from collections.abc import Iterator
from contextlib import contextmanager
from dataclasses import asdict, fields
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any, cast

from stockbot.analysis.analysis_context import (
    ANALYSIS_CONTEXT_SCHEMA,
    AnalysisContextSources,
    build_analysis_context,
    build_us_peer_context,
    load_analysis_context_sources,
)
from stockbot.analysis.analyze_symbol import build_full_analysis_view, build_quick_analysis_view
from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore
from stockbot.analysis.build_auto_detail import (
    build_auto_detail,
    build_auto_section,
    build_evaluation_event_sections,
)
from stockbot.analysis.build_instrument_workspace import build_instrument_workspace_section
from stockbot.analysis.build_trade_timeline import build_trade_timeline
from stockbot.analysis.build_trading_scenario_view import (
    build_trading_scenario_views_section,
)
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.desk_source_health_store import is_data_bearing_status
from stockbot.analysis.evaluate_scenarios_jobs import ScenarioEvaluationJobStore
from stockbot.analysis.explain_snapshot import ExplanationStore
from stockbot.analysis.external_context_features import (
    FEATURES_SCHEMA as EXTERNAL_CONTEXT_FEATURES_SCHEMA,
)
from stockbot.analysis.external_context_features import (
    build_signal_scorecard_section,
    refresh_external_context_features,
    us_context_roots,
)
from stockbot.analysis.filing_digest import filing_digest_status, load_filing_digest
from stockbot.analysis.market_brief_store import MarketBriefStore
from stockbot.analysis.nominate_candidate import ScenarioEvaluationStore
from stockbot.analysis.quote_poll import quote_marks_snapshot
from stockbot.analysis.review_external_position import review_external_position
from stockbot.analysis.stock_ownership_radar import build_stock_ownership_radar
from stockbot.app.runtime.heartbeat import heartbeat_age_seconds, read_heartbeat
from stockbot.app.runtime.run_mode import RunMode, resolve_partition
from stockbot.app.runtime.runtime_manifest import read_runtime_manifest
from stockbot.learning.exit_attribution import build_closed_trades, read_trade_events_span
from stockbot.learning.run_experiment import ExperimentStore
from stockbot.markets.us.sources.aaii_sentiment import AAII_SENTIMENT_SCHEMA, FACTS_STALE_AFTER_DAYS
from stockbot.portfolio.external_position_annotations import ExternalPositionAnnotationStore
from stockbot.portfolio.toss_account_ledger import (
    advisory_action_band,
    classify_entry_style,
    load_entry_reviews,
)
from stockbot.position.models import Position, PositionState
from stockbot.position.position_store import RuntimeStateStore, StateStoreError
from stockbot.scenario.preentry_rescenario import PreEntryAction, decide_preentry_rescenario
from stockbot.scenario.scenario_intake import SCENARIO_INTAKE_SUMMARY_SCHEMA
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioStoreError
from stockbot.scenario.scenario_template import TEMPLATE_BY_ID
from stockbot.scenario.trade_plan import resolve_target_policy
from stockbot.scenario.watchlist import (
    REALTIME_SEED_TAG,
    WATCHLIST_SEED_TAG,
    WatchlistCurationStore,
    WatchlistStoreError,
)
from stockbot.shared.contracts.candidate_schema import (
    GRADE_BASES,
    GRADES,
    SLEEVES,
    KeyLevels,
)
from stockbot.shared.contracts.dashboard_state import PositionView
from stockbot.shared.contracts.external_broker_snapshot import (
    ExternalBrokerContractError,
    ExternalBrokerSnapshot,
    ExternalPosition,
)
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceContractError,
    parse_candidate_evidence,
    parse_scan_run_evidence,
)
from stockbot.shared.contracts.market_brief import BriefKind
from stockbot.shared.contracts.scenario_match import (
    ScenarioMatchContractError,
    parse_scenario_match_set,
)
from stockbot.shared.legacy_retirement import (
    AuthorityProbeError,
    read_legacy_kill,
    read_legacy_pause,
    rust_selected,
)
from stockbot.shared.market_freshness import MARK_STALE_AFTER_SECONDS
from stockbot.shared.paths import (
    DATA_LEDGER_DIR,
    aaii_sentiment_path,
    alpha_vantage_state_path,
    analysis_lake_dir,
    candidates_dir,
    desk_surface_snapshot_path,
    external_broker_snapshot_path,
    external_position_annotations_path,
    intake_summary_path,
    marks_path,
    resolve_learning_dir,
    resolve_observe_dir,
    resolve_state_dir,
    scan_markers_dir,
    scenario_queue_path,
    sector_flow_snapshot_path,
    sector_rs_snapshot_path,
    surface_snapshot_path,
    watch_marks_path,
    watchlist_disclosures_path,
    watchlist_path,
)
from stockbot.shared.quant.risk_metrics import unrealized_r_multiple
from stockbot.shared.utils.atomic_json import (
    JsonStateRead,
    read_json_or_none,
    read_json_state,
    write_json,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.provenance import current_git_sha
from stockbot.shared.utils.time_utils import (
    is_expired,
    market_trading_date,
    utc_now,
)
from stockbot.shared.utils.time_utils import (
    parse_iso_or_none as _parse_iso,
)
from stockbot.strategies.matrix import leadership_evidence
from stockbot.strategies.ranking.screeners import (
    SCREENER_DEATH_INFIX,
    SCREENER_DEATH_TAGS,
    SCREENER_TAGS,
)
from stockbot.strategies.strategy_spec import (
    resolve_strategy,
    resolve_strategy_id,
    select_primary_playbook,
)
from stockbot.surface.desk_sections import live_axes as _desk_live_axes
from stockbot.surface.desk_sections.common import (  # noqa: F401 — moved
    _SCAN_FRESH_MAX_MIN,
    _SCAN_RECENT_MAX_MIN,
    SURFACE_PRODUCER,
    SURFACE_SNAPSHOT_SCHEMA,
    _age_minutes,
    _finite,
    _pause_reason,
    _project_order_capability,
    _resolve_trade_mode,
    _section_as_of,
    _section_health,
    scan_freshness,
)
from stockbot.surface.desk_sections.live_axes import (  # noqa: F401 — moved
    _KR_INDEX_SECTOR_ROWS,
    _KR_INDEX_TTL_SEC,
    _KR_NIGHT_TTL_SEC,
    _OFF_SESSION_TTL_SEC,
    _STOCK_WHALE_TTL_SEC,
    _TOKENIZED_MARKETS_TTL_SEC,
    _US_FUTURES_SYMBOLS,
    _US_FUTURES_TTL_SEC,
    _US_INDEX_TTL_SEC,
    _US_SECTOR_TTL_SEC,
    _YAHOO_DAILY_TIMEOUT_SEC,
    _all_change_fields_zero,
    _completed_daily_index_block,
    _fear_greed_section,
    _fetch_us_futures_once,
    _fetch_yahoo_daily_charts_once,
    _fetch_yahoo_quotes_once,
    _kr_index_blank,
    _kr_index_cache,
    _kr_index_live,
    _kr_index_provider,
    _kr_index_quotes,
    _kr_night_blank,
    _kr_night_cache,
    _kr_night_live,
    _kr_night_provider,
    _kr_night_section,
    _live_ttl_sec,
    _meaningful_prior_block,
    _night_futures_row,
    _night_quote_row,
    _repair_off_session_zero_reset,
    _same_index_level,
    _stock_whale_blank,
    _stock_whale_cache,
    _stock_whale_live,
    _stock_whale_provider,
    _tokenized_markets_blank,
    _tokenized_markets_cache,
    _tokenized_markets_live,
    _tokenized_markets_provider,
    _us_futures_cache,
    _us_futures_change_marks,
    _us_futures_live,
    _us_quotes_section,
    _us_realtime_blank,
    _us_realtime_cache,
    _us_realtime_live,
    _us_realtime_provider,
    _yahoo_chart_payload,
)
from stockbot.surface.desk_sections.readers import (  # noqa: F401 — moved
    _BREADTH_INTERNALS_COUNT_KEYS,
    _BREADTH_INTERNALS_FLOAT_KEYS,
    _MACRO_FOREIGN_UPCOMING_LIMIT,
    MARKET_BRIEF_HISTORY_DELIVERY,
    _absolute_or_none,
    _build_producer_roots,
    _figure_digest_projection,
    _figure_reaction_projection,
    _kr_confirmed_non_trading_session,
    _kr_holiday_calendar,
    _kr_holiday_calendar_built,
    _kr_holiday_calendar_or_none,
    _layer_population,
    _load_market_context_cache_fallback,
    _market_context_is_empty,
    _merge_us_market_sections,
    _ownership_registration_rows,
    _parse_utc_instant,
    _project_prediction_markets,
    _read_kr_earnings,
    _read_kr_macro_calendar,
    _read_kr_market_news,
    _read_macro_release_analysis,
    _read_market_context,
    _read_public_figure_posts,
    _read_us_market,
    _read_versioned_section,
    _read_watchlist_news,
    _section_population,
    build_briefing_session_section,
    build_market_briefs_section,
    build_market_flows_section,
)
from stockbot.surface.surface_command_receipts import (
    CommandReceiptStatus,
    SurfaceCommandReceiptStore,
)

log = get_logger(__name__)

EXTERNAL_BROKER_STALE_AFTER_SECONDS = 300.0

# ── S13 스냅샷 본문 예산(2026-09-05) ───────────────────────────────────────────────────────
# 표면 스냅샷은 "지금 화면이 읽어야 하는 사실"의 read-model 이지 durable 원장의 사본이 아니다.
# 실측(2026-09-05 read-only 계측)에서 세 섹션이 파일의 92.9% 를 차지했고(chart_series 71.9MB ·
# company_analysis 45.4MB · market_briefs 38.9MB) 나머지 53섹션 합은 12.0MB 였다. 세 섹션의
# 원본 store 는 전부 별도로 실재하고 전용 판독 경로가 있으므로, 스냅샷은 **신원(index)** 만 싣고
# 본문은 store 가 소유한다. 아래 세 문자열이 그 계약을 소비자에게 말한다(빈 값으로 침묵 금지).
CHART_SERIES_BARS_DELIVERY = "STOCK_CHART_API"         # /api/stock/chart · /api/stock/chart/latest
COMPANY_ANALYSIS_BODY_DELIVERY = "STOCK_ANALYSIS_API"  # /api/stock/analysis?symbol=&market=

#: 스냅샷 파일 크기 예산(바이트). 초과는 export 를 막지 않고 **경고 로그**로만 드러낸다 —
#: 스냅샷을 잃는 것이 큰 파일보다 나쁘다. 값의 근거(2026-09-05 S13-3 직전 실측): 파일 59.69MB 중
#: ``company_analysis`` 46.06MB(77.2%)였고 그 안에서 ``full`` 이 41.66MB(90.5%)였다. 요약행은
#: ``full`` 을 소비자가 실제로 읽는 4축(identity·market_snapshot·technicals·news)으로 줄이므로
#: 섹션은 7MB 대, 파일은 20MB 대가 된다. 여유를 얹어 30MB 로 둔다. **UNMEASURED_PRIOR** — 이
#: 숫자는 실가동 분포로 검증된 임계가 아니라 위 1회 실측에서 고른 prior 다.
SURFACE_SNAPSHOT_BYTE_BUDGET = 30 * 1024 * 1024

_SURFACE_SECTION_KEYS = (
    "system", "performance", "positions", "scenarios", "auto", "watchlist",
    "candidates", "analysis_jobs", "scenario_evaluation_jobs", "company_analysis",
    "instrument_workspaces",
    "trading_scenario_views", "experiments", "explanations", "chart_series",
    "command_receipts", "market_briefs", "briefing_session", "sector_rs", "sector_flow",
    "market_flow_analysis",
    "market_flows", "intake_funnel",
    "us_market", "kr_market_news", "watchlist_news",
    "macro_release_analysis", "public_figure_posts", "source_health",
    "open_gap_forecast", "linked_ideas", "kr_index_live", "kr_night_live",
    "watchlist_disclosures", "external_context_features", "signal_scorecard",
    "tokenized_markets", "external_position_consensus", "stock_ownership_radar",
    "benchmark_race", "macro_kr", "customs_trade",
    "kr_earnings",
    "kr_macro_calendar",
    "market_sentiment",
    "interpretation",
)



def _finalize_surface_snapshot(snapshot: dict[str, Any]) -> dict[str, Any]:
    """Add an additive v1 metadata envelope without rewriting section payloads."""
    # Re-finalization is required after embedding a newly archived MarketBrief.  Never hash the
    # previous identity into the next identity; all other derived fields are deterministically
    # overwritten below.
    snapshot.pop("snapshot_id", None)
    cutoff = str(snapshot["generated_at_utc"])
    health_index: dict[str, str] = {}
    for name in _SURFACE_SECTION_KEYS:
        section = snapshot.get(name)
        if not isinstance(section, dict):
            continue
        health, derived_error_code = _section_health(section)
        source = section.get("source") or section.get("provider") or SURFACE_PRODUCER
        section["health"] = health
        section["source"] = source
        section["as_of"] = _section_as_of(section, cutoff)
        section.setdefault("blank_reason", None)
        section["error_code"] = section.get("error_code") or derived_error_code
        health_index[name] = health

    snapshot["producer_revision"] = f"git:{current_git_sha() or 'unavailable'}"
    snapshot["source_as_of"] = cutoff
    snapshot["section_health"] = health_index
    canonical = json.dumps(
        snapshot, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
    ).encode("utf-8")
    snapshot["snapshot_id"] = "surface_" + hashlib.sha256(canonical).hexdigest()[:24]
    return snapshot

# 반사실(shadow) book 영속 파일명. SSOT = stockbot.app.runtime.shadow_lifecycle._BOOK_FILENAME
# (사설 상수라 import 하지 않고 로컬 사본 유지 — drift 는 test_surface_export.py 의 가드가 강제).
SHADOW_BOOK_FILENAME = "shadow_book.json"

# heartbeat liveness 임계(초): 이보다 오래된 heartbeat = loop 사망 추정. 러너 export 주기(기본 10s ·
# 세션 인지 절전 중 60s = runner._IDLE_SURFACE_EXPORT_SEC)보다 길게 — 잠깐의 tick 지연을 사망으로
# 오판하지 않게(관측 전용·trade-inert). 절전 중에도 관측 루프가 30s 슬라이스마다 heartbeat 를 찍으므로
# (observe_loop._IDLE_HEARTBEAT_SLICE_SEC) 이 임계는 절전과 무관하게 유지된다.
_HEARTBEAT_ALIVE_MAX_AGE_SEC = 90.0
# 후보 요약에 실을 상위 종목 수(표면 상단 미리보기 — 전체 랭킹은 candidate 파일 직독 소관).
_CANDIDATE_TOP_N = 20

# key_levels 투영 화이트리스트 = KeyLevels 계약(stockbot.shared.contracts.candidate_schema)의 필드 그 자체.
# 필드명을 여기 손으로 복제하지 않는다 — 계약에 레벨이 추가되면(멀티TF·VP·매물대 선례처럼) 표면 투영이
# 자동으로 따라가고, 계약에 없는 키(구파일 잔재·오염)는 통과하지 못한다(화이트리스트 불변). 계약 순서를
# 고정 순서로 써서 파일의 키 순서와 무관하게 결정적 투영을 낸다.
_KEY_LEVEL_FIELDS: tuple[str, ...] = tuple(f.name for f in fields(KeyLevels))

# 스캐너 신선도 임계(분) — 스캐너(v3_discord)는 이 스냅샷에 heartbeat 를 싣지 않으므로 candidate 파일의
# created_at age 로 "가동/정지"를 단언하지 않고 색 힌트만 낸다(관측 가능한 사실만). scan_reader 에서 승계.
# ⚠️ 이 라벨의 의미 = **스캔 파이프라인 건강**(슬롯 스케줄상 최대 갭 11:30→익일 08:30 ≈ 21h 라
# 26h 내 = 파이프라인 정상)이지 "데이터가 신선하다"가 아니다 — 8h 전 스캔도 fresh 로 표기된다
# (감사 2026-07-17 지적). 데이터 신선도는 age_minutes/created_at 이 권위이며 대시보드는 그걸
# 1급으로 표기한다(W0 — freshness 색만으로 "방금" 오독 금지).

# TP1 이 이미 실행된 것으로 볼 수 있는 durable 포지션 상태(RUNNER 는 TP2 후). display-only 파생.
_TP1_DONE_STATES = frozenset({PositionState.TP1_LOCKED, PositionState.RUNNER})

# 라이브가 마크(marks.json) 신선도 임계(분): 이보다 오래된 관측가 = "stale"(라이브 위장 방지·정직 표시).
# observe 루프는 활성 후보를 매 패스(수십초~1분) 재관측하므로, 마크가 이 임계를 넘으면 루프 정지/해당
# 심볼 폴링 이탈로 본다(관측 전용·색 힌트만 — 진입 게이트와 무관).
_MARK_STALE_MAX_MIN = MARK_STALE_AFTER_SECONDS / 60.0

# 계획 stop(시나리오 rec.stop) vs 실행 stop(active_sl=resolve_stop_source_level+트레일) 괴리율(%) 강조 임계.
# 롱 raise-only 불변식 하에 트레일이 오르면 실행 stop >= 계획 stop 이라 양의 괴리는 정상(정보), 음의 괴리
# (실행 stop < 계획 stop)는 표시↔실행 발산 이상 신호(F2② 재발 감시). 이보다 큰 |괴리|를 시각 강조(색 힌트만).
_PLAN_STOP_DIVERGENCE_WARN_PCT = 1.0


def _situation_target(spec: Any, template_id: Any) -> tuple[str | None, str | None]:
    """StrategySpec + scenario_template_id → (situation, effective target_policy). 정적 레지스트리
    파생(cohort_report._situation_of 와 동일 조회 SSOT — resolve_strategy_id/resolve_strategy 레지스트리·
    신규 저장 0). spec None(미등록 전략) → (None, None) honest-skip; template 미상 → target_policy None.
    """
    if spec is None:
        return None, None
    situation = spec.situation
    tmpl = TEMPLATE_BY_ID.get(template_id) if isinstance(template_id, str) and template_id else None
    target_policy = resolve_target_policy(tmpl, situation) if tmpl is not None else None
    return situation, target_policy



def _resolve_run_mode(settings: Any, trade_mode: str) -> RunMode:
    """durable state 파티션을 고르는 RunMode. 러너/루프의 매핑을 미러한다(shadow=observe→COUNTERFACTUAL,
    live=order→ KIS_ENV=prod 면 LIVE, 아니면 PAPER). state 를 READ 만 하므로 파티션 sentinel 은 만지지
    않는다(순수 경로 산술 :func:`resolve_partition`)."""
    if trade_mode == "live":
        env = (settings.get("KIS_ENV", "") or "").strip().lower()
        return RunMode.LIVE if env == "prod" else RunMode.PAPER
    return RunMode.COUNTERFACTUAL


# ── 공통 sanitizer / 스캐너 신선도 헬퍼(scan_reader 에서 승계 — candidate glob 리더 은퇴) ────────



def _position_view_dict(p: Position) -> dict[str, Any]:
    """durable Position → PositionView.to_dict()(DashboardState 정합·+situation/target_policy). 라이브
    MTM(current_price/r_now/mfe_r/mae_r)은 durable runtime_state 에 없으므로 None honest-blank(날조 0). situation 은
    strategy_id 재파생(레지스트리 SSOT)·template 부재라 target_policy None. tp1_done 은 상태에서 파생."""
    situation, target_policy = _situation_target(
        resolve_strategy_id(p.strategy_id) if p.strategy_id else None, None
    )
    view = PositionView(
        trade_id=p.run_id,
        symbol=p.symbol,
        entry_price=p.entry_price,
        current_price=None,      # durable state carries no live mark (honest blank)
        r_now=None,
        mfe_r=None,
        mae_r=None,
        active_sl=p.current_stop,
        tp1_done=p.state in _TP1_DONE_STATES,
        position_state=p.state.value,
        next_action="",          # no in-tick proposed action in durable state (honest blank)
        strategy_id=p.strategy_id,
        playbook=None,           # Position carries no playbook label (honest blank)
    ).to_dict()
    view["situation"] = situation
    view["target_policy"] = target_policy
    view["originating_scenario_id"] = p.originating_scenario_id
    view["originating_scenario_revision"] = p.originating_scenario_revision
    view["bar_revision"] = p.bar_revision
    view["actual_avg_entry"] = p.entry_price
    view["journal_trade_id"] = p.journal_trade_id
    view["qty_initial"] = p.qty_initial
    view["qty_open"] = p.qty_open
    view["qty_added_total"] = p.qty_added_total
    view["per_share_risk"] = p.per_share_risk
    view["initial_stop"] = p.initial_stop
    view["total_1r_frozen"] = (
        p.total_1r_frozen
        if p.total_1r_frozen is not None
        else p.qty_initial * p.per_share_risk
    )
    view["ownership"] = "BOT_SHADOW"
    view["execution_authority"] = "SHADOW_ONLY"
    view["pending_effects"] = []
    return view


def build_positions_section(positions: list[Position]) -> dict[str, Any]:
    """관리 중 포지션 섹션(DashboardState PositionView 정합). 빈 목록 = honest-blank(보유 0건)."""
    rows = [_position_view_dict(p) for p in positions]
    return {
        "rows": rows,
        "lanes": build_position_lanes(rows),
        "book_source": "runtime_state",  # live(order_loop) durable book — shadow 는 shadow_book 소스
        "blank_reason": None if rows else "관리 중 포지션 0건(정상 — 진입 전/청산 완료).",
        "error": None,
    }


# lane 사본에서 제외하는 rows-전용 필드(RD-8.10 중복 직렬화 제거). rows 가 유일한 게시 지점이다.
_LANE_OMITTED_ROW_FIELDS = ("_trade_timeline",)


def _lane_item(row: dict[str, Any], **overrides: Any) -> dict[str, Any]:
    """소유권 라벨을 덧씌운 lane 사본 — rows 전용 중복 필드는 뺀다(데이터 유실 아님·중복 제거)."""
    item = {
        key: value for key, value in row.items() if key not in _LANE_OMITTED_ROW_FIELDS
    }
    item.update(overrides)
    return item


def build_position_lanes(
    bot_rows: list[dict[str, Any]],
    *,
    manual_external: list[dict[str, Any]] | None = None,
    manual_status: str = "NOT_WIRED",
) -> dict[str, Any]:
    """Return disjoint engine-owned and manual/external position lanes.

    lanes 는 ``rows`` 의 소유권 투영 **사본**이다. 사본이므로 무거운 필드는 한 곳(rows)에만 싣는다 —
    ``_trade_timeline`` 이 양쪽에 직렬화돼 positions 섹션이 정확히 2배가 됐다(RD-8.10 실측 9.24 MB).
    """
    bot = [
        _lane_item(row, ownership="BOT_SHADOW", execution_authority="SHADOW_ONLY")
        for row in bot_rows
    ]
    manual = [_lane_item(row, ownership="MANUAL_EXTERNAL") for row in (manual_external or [])]
    return {
        "BOT_SHADOW": {
            "status": "SUPPORTED", "items": bot,
            "blank_reason": None if bot else "봇 소유 포지션 0건.",
        },
        "MANUAL_EXTERNAL": {
            "status": manual_status, "items": manual,
            "blank_reason": (
                "토스 수동포지션 API는 아직 연결되지 않았습니다."
                if manual_status == "NOT_WIRED" else (None if manual else "수동 포지션 0건.")
            ),
        },
    }


def build_external_positions_lane(
    snapshot_path: str | Path,
    *,
    now: datetime,
    stale_after_seconds: float = EXTERNAL_BROKER_STALE_AFTER_SECONDS,
) -> dict[str, Any]:
    """Project the isolated broker file without granting bot ownership.

    Five minutes is the workstation freshness SLA, not a broker claim.  Once exceeded, rows remain
    visible for diagnosis but the lane is explicitly STALE and management advice must gate closed.
    """
    try:
        raw = read_json_or_none(snapshot_path)
    except (OSError, ValueError, TypeError, RecursionError) as exc:
        return {
            "status": "BROKEN", "items": [], "source_snapshot_id": None,
            "observed_at": None, "age_seconds": None,
            "error": f"external broker snapshot unreadable: {type(exc).__name__}",
            "blank_reason": None,
        }
    if raw is None:
        return {
            "status": "NOT_WIRED", "items": [], "source_snapshot_id": None,
            "observed_at": None, "age_seconds": None, "error": None,
            "blank_reason": "토스 수동포지션 snapshot이 아직 발행되지 않았습니다.",
        }
    try:
        snapshot = ExternalBrokerSnapshot.from_dict(raw)
        observed = datetime.fromisoformat(snapshot.observed_at.replace("Z", "+00:00"))
        age = max(0.0, (now.astimezone(UTC) - observed.astimezone(UTC)).total_seconds())
        if stale_after_seconds <= 0:
            raise ValueError("stale_after_seconds must be positive")
    except (ExternalBrokerContractError, TypeError, ValueError, OverflowError) as exc:
        return {
            "status": "BROKEN", "items": [], "source_snapshot_id": None,
            "observed_at": None, "age_seconds": None,
            "error": f"external broker snapshot invalid: {type(exc).__name__}",
            "blank_reason": None,
        }
    status = "STALE" if age > stale_after_seconds else "LIVE"
    items = []
    for position in snapshot.positions:
        row = position.to_dict()
        row.update({
            "trade_id": position.position_id,
            "sync_status": status,
            "source_snapshot_id": snapshot.snapshot_id,
            "price_asof": snapshot.observed_at,
            "_position_detail": {
                "position_id": position.position_id,
                "symbol": position.symbol,
                "ownership": "MANUAL_EXTERNAL",
                "execution_authority": "ADVISORY_ONLY",
                "sync_status": status,
                "source_snapshot_id": snapshot.snapshot_id,
                "price_asof": snapshot.observed_at,
                "originating_scenario_status": "UNATTRIBUTED",
                "originating_scenario": None,
                "planned_entry_band": None,
                "actual_avg_entry": str(position.actual_avg_entry),
                "current_price": str(position.current_price),
                "current_stop": None,
                "current_stop_source": "UNATTRIBUTED",
                "target_policy": None,
                "r_now": None,
                "cost_status": "OBSERVED",
                "costs": position.to_dict()["cost"],
                "thesis_status": "UNATTRIBUTED",
                "management_alternatives_status": (
                    "BLOCKED_STALE" if status == "STALE" else "UNATTRIBUTED"
                ),
            },
        })
        items.append(row)
    return {
        "status": status,
        "items": items,
        "source_snapshot_id": snapshot.snapshot_id,
        "observed_at": snapshot.observed_at,
        "age_seconds": age,
        "error": None,
        "blank_reason": None if items else "토스 수동 포지션 0건.",
        "cash": None if snapshot.cash is None else snapshot.cash.to_dict(),
        "totals": None if snapshot.totals is None else snapshot.totals.to_dict(),
    }


def attach_external_position_reviews(
    lane: dict[str, Any],
    *,
    state_dir: str | Path,
    observe_dir: str | Path,
) -> None:
    """Join local annotations and exact stored analysis evidence into advisory reviews."""
    rows = lane.get("items")
    if not isinstance(rows, list) or not rows:
        return
    try:
        annotation_store = ExternalPositionAnnotationStore(
            external_position_annotations_path(state_dir)
        )
        annotations = {item.position_id: item for item in annotation_store.all()}
        annotation_error = None
        lane["annotation_status"] = "READY"
    except (OSError, TypeError, ValueError, RecursionError) as exc:
        annotations = {}
        annotation_error = f"annotation store unreadable: {type(exc).__name__}"
        lane["annotation_status"] = "BROKEN"
        lane["annotation_error"] = annotation_error
    analysis_store = CompanyAnalysisStore(observe_dir)
    entry_reviews = load_entry_reviews(state_dir)
    for row in rows:
        if not isinstance(row, dict):
            continue
        detail = row.get("_position_detail")
        if not isinstance(detail, dict):
            detail = {}
            row["_position_detail"] = detail
        if annotation_error is not None:
            review = {
                "position_id": row.get("position_id") or row.get("trade_id"),
                "symbol": row.get("symbol"),
                "decision": "REVIEW",
                "execution_authority": "ADVISORY_ONLY",
                "annotation_status": "BROKEN",
                "stale_gate": "BLOCKED",
                "evidence_set_id": None,
                "reason_codes": ["ANNOTATION_STORE_BROKEN"],
                "counter_evidence": [],
                "stop": None,
                "target": None,
                "r_multiple": None,
                "error": annotation_error,
            }
            row["_position_review"] = review
            row["_external_annotation"] = None
            detail.update({
                "thesis_status": "BROKEN",
                "operator_thesis": None,
                "operator_strategy_tag": None,
                "operator_stop": None,
                "operator_target": None,
                "operator_horizon": None,
                "position_review": review,
                "management_alternatives_status": "BLOCKED",
            })
            continue
        try:
            position = ExternalPosition.from_dict(row)
            annotation = annotations.get(position.position_id)
            analysis = analysis_store.load(position.market, position.symbol)
            if analysis is None:
                review = {
                    "position_id": position.position_id,
                    "symbol": position.symbol,
                    "decision": "REVIEW",
                    "execution_authority": "ADVISORY_ONLY",
                    "annotation_status": (
                        "ATTRIBUTED" if annotation is not None else "UNATTRIBUTED"
                    ),
                    "stale_gate": "BLOCKED",
                    "evidence_set_id": None,
                    "reason_codes": ["INSTRUMENT_EVIDENCE_MISSING"],
                    "counter_evidence": [],
                    "stop": None if annotation is None or annotation.stop is None else str(annotation.stop),
                    "target": (
                        None if annotation is None or annotation.target is None
                        else str(annotation.target)
                    ),
                    "r_multiple": None,
                }
            else:
                review = review_external_position(
                    position,
                    annotation=annotation,
                    evidence=analysis.evidence,
                    snapshot_status=str(lane.get("status") or "BROKEN"),
                ).to_dict()
            row["_position_review"] = review
            row["_external_annotation"] = (
                annotation.to_dict() if annotation is not None else None
            )
            entry = dict(entry_reviews.get(position.position_id) or {})
            if entry:
                entry["entry_style"] = classify_entry_style(
                    first_seen_at=str(entry.get("first_seen_at") or "") or None,
                    analysis_pit=None if analysis is None else analysis.pit_cutoff,
                    has_thesis=annotation is not None and bool(annotation.thesis),
                )
            row["_toss_entry"] = entry or None
            row["_toss_actions"] = advisory_action_band(
                position.profit_loss.rate,
                scale_in_count=int((entry or {}).get("scale_in_count") or 0),
            )
            if analysis is not None:
                identity = analysis.identity
                row["sector"] = identity.sector
                row["industry"] = identity.industry
                row["company_name"] = identity.name
            detail.update({
                "thesis_status": review["annotation_status"],
                "operator_thesis": annotation.thesis if annotation is not None else None,
                "operator_strategy_tag": (
                    annotation.strategy_tag if annotation is not None else None
                ),
                "operator_stop": review["stop"],
                "operator_target": review["target"],
                "operator_horizon": annotation.horizon if annotation is not None else None,
                "position_review": review,
                "management_alternatives_status": (
                    "BLOCKED" if review["stale_gate"] == "BLOCKED" else "ADVISORY_ONLY"
                ),
            })
        except (OSError, TypeError, ValueError, KeyError) as exc:
            row["_position_review"] = {
                "decision": "REVIEW",
                "execution_authority": "ADVISORY_ONLY",
                "stale_gate": "BLOCKED",
                "reason_codes": ["POSITION_REVIEW_BROKEN"],
                "error": type(exc).__name__,
            }


def build_performance_section(
    daily_realized_pnl_krw: float,
    realized_pnl_date: str,
    peak_equity_krw: float,
    open_position_count: int,
) -> dict[str, Any]:
    """durable realized P&L / peak equity / 보유 수 요약. 라이브 MTM/equity 는 durable state 에 없어
    제외(honest — 표면은 realized 만 신뢰). ``realized_pnl_date`` 빈 문자열 = 아직 미기록(cold)."""
    return {
        "daily_realized_pnl_krw": daily_realized_pnl_krw,
        "realized_pnl_date": realized_pnl_date or None,
        "peak_equity_krw": peak_equity_krw if peak_equity_krw > 0.0 else None,
        "open_position_count": open_position_count,
        # 소스·손익기준 명시(원칙 J — book_source 로 gross/net 을 구분해 라벨 오도 차단): live 경로의
        # runtime_state 는 gross realized(비용 미차감). shadow 경로(build_shadow_performance_section)는 net.
        "book_source": "runtime_state",
        "pnl_basis": "gross",
        "blank_reason": (
            None if realized_pnl_date else "당일 realized P&L 미기록(cold — 첫 청산 전)."
        ),
        "error": None,
    }


# ── 반사실(shadow) book 소스 — observe loop 이 counterfactual 파티션에 쓴 shadow_book.json 직독 ─────
# lead 판정: shadow 모드의 관리 중 포지션/성과는 RuntimeStateStore(runtime_state.json — order_loop 소유)가
# 아니라 ShadowBook(shadow_book.json — observe loop 소유)에 산다. 여기서 그 영속 파일을 방어적으로 투영한다
# (계약 = shadow_lifecycle._persist 의 payload). ShadowBook 클래스를 import 하지 않는다(무거운 관리 그래프를
# 끌어오지 않고 화이트리스트 필드만 읽는다 — build_candidates_section 과 동형의 opaque-dict 투영).


def _sleeve_of(style_at_entry: Any) -> tuple[str, str]:
    """진입 시점 style → ``(sleeve, sleeve_source)``. 어휘 SSOT = ``candidate_schema.SLEEVES``.

    슬리브는 **진입 시점** 라벨(``stockbot/strategies/strategy_spec.py`` ``resolve_horizon`` =
    등록 셋업이면 ``SWING``)이 소유한다. ``Position.strategy_id`` 는 보유 중 리맵 후
    값이라 슬리브 대용으로 쓰지 않는다(스윙 승격된 단타를 처음부터 스윙이었던 것으로 위조한다).

    - 부재(``None``) → ``("UNKNOWN", "MISSING")``. ``DAY`` 로 접지 않는다 — 모르는 것을 단타로
      강등하면 관리 사다리·EOD 청산 해석이 통째로 틀어진다(원칙 D).
    - 값이 있으나 ``SLEEVES`` 밖 → sleeve 만 ``UNKNOWN``, 소스는 필드 실명을 유지한다(값이 있었는데
      ``MISSING`` 이라 적으면 부재로 위장하는 것이다).
    - ``CORE`` 는 ``SLEEVES`` 원소이므로 포트폴리오 장부 행이 같은 view 를 타면 그대로 ``"CORE"`` 다.
    """
    if style_at_entry is None:
        return "UNKNOWN", "MISSING"
    text = str(style_at_entry).strip().upper()
    return (text if text in SLEEVES else "UNKNOWN"), "style_at_entry"


def _shadow_position_view(rec: Any) -> dict[str, Any] | None:
    """shadow_book.json 의 한 position 레코드 → PositionView dict(+situation/target_policy). 파손=None(skip).

    last_seen_price 는 ShadowBook 이 매 priced 틱 갱신하는 **실관측가** 이므로 current_price 로 노출한다
    (runtime_state 경로와 달리 반사실 book 은 마크가 있어 honest — 날조 아님). R 지표는 book 의 존재 필드로
    산출한다: r_now = unrealized_r_multiple(last_seen, entry, per_share_risk)(SSOT = shadow_perf_reader 와 동일
    공식), mfe_r = max(0, R(high_water)), mae_r = min(0, R(low_water)). W6-S1b: low_water_price 가 shadow_book
    직렬화에 배선(shadow_lifecycle._serialize_position) → MAE 실소싱(구 레코드 부재 = honest-None 폴백)."""
    if not isinstance(rec, dict):
        return None
    pos = rec.get("position")
    if not isinstance(pos, dict):
        return None
    symbol = str(pos.get("symbol") or "")
    if not symbol:
        return None
    try:
        state = PositionState(str(pos.get("state")))
    except ValueError:
        return None
    entry = _finite(pos.get("entry_price"))
    if entry is None:
        return None
    per_share_risk = _finite(pos.get("per_share_risk"))
    last_seen = _finite(rec.get("last_seen_price"))
    mfe_raw = unrealized_r_multiple(_finite(pos.get("high_water_price")), entry, per_share_risk)
    # W6-S1b: low_water_price 직렬화 배선 → MAE 실소싱(mfe 동형·min(0,·) floor·부재 시 None honest-blank).
    mae_raw = unrealized_r_multiple(_finite(pos.get("low_water_price")), entry, per_share_risk)
    sid = str(pos.get("strategy_id")) if pos.get("strategy_id") is not None else None
    situation, target_policy = _situation_target(
        resolve_strategy_id(sid) if sid else None, None  # 포지션엔 template_id 부재 → target_policy None
    )
    view = PositionView(
        trade_id=str(rec.get("trade_id") or pos.get("run_id") or ""),
        symbol=symbol,
        entry_price=entry,
        current_price=last_seen,  # 반사실 book 의 마지막 관측가(honest)
        r_now=unrealized_r_multiple(last_seen, entry, per_share_risk),
        mfe_r=max(0.0, mfe_raw) if mfe_raw is not None else None,
        mae_r=min(0.0, mae_raw) if mae_raw is not None else None,  # W6-S1b: 실소싱(부재=None honest-blank)
        active_sl=_finite(pos.get("current_stop")),
        tp1_done=state in _TP1_DONE_STATES,
        position_state=state.value,
        next_action="",
        strategy_id=sid,
        playbook=None,
    ).to_dict()
    view["situation"] = situation
    view["target_policy"] = target_policy
    view["originating_scenario_id"] = pos.get("originating_scenario_id")
    view["originating_scenario_revision"] = pos.get("originating_scenario_revision")
    view["bar_revision"] = pos.get("bar_revision")
    view["actual_avg_entry"] = entry
    view["journal_trade_id"] = str(rec.get("trade_id") or "") or None
    view["qty_initial"] = pos.get("qty_initial")
    view["qty_open"] = pos.get("qty_open")
    view["qty_added_total"] = pos.get("qty_added_total", 0)
    view["per_share_risk"] = per_share_risk
    view["initial_stop"] = pos.get("initial_stop")
    qty_initial = pos.get("qty_initial")
    frozen = _finite(pos.get("total_1r_frozen"))
    view["total_1r_frozen"] = (
        frozen
        if frozen is not None
        else (
            float(qty_initial) * per_share_risk
            if isinstance(qty_initial, int) and per_share_risk is not None else None
        )
    )
    view["ownership"] = "BOT_SHADOW"
    view["execution_authority"] = "SHADOW_ONLY"
    # W13-S1 후속(2026-09-06): 관리 축 2종 — 원장(shadow_lifecycle._serialize_position)에는 진입 시점부터
    # 있었고 이 화이트리스트에서만 끊겨 자동매매 화면이 "ATR·구조 저점을 모른다"고 정직 표기하던 것.
    # 값을 재계산하지 않는다(부재 = None honest-blank).
    view["atr_at_entry"] = _finite(pos.get("atr_at_entry"))
    view["structure_lo"] = _finite(pos.get("structure_lo"))
    # DK-18 S7 A3: 슬리브(단타/스윙) 축. 원장에는 진입 시점부터 있었고(``shadow_lifecycle``
    # ``_serialize_position`` 의 ``style_at_entry``) 이 화이트리스트에서만 끊겨 표면 소비자
    # (``position_narrative._sleeve``)가 전건 ``UNKNOWN`` 을 봤다. 값은 원장 그대로 싣고 파생
    # 라벨은 ``_sleeve_of`` 단일 지점에서만 만든다(재계산·강등 0).
    view["style_at_entry"] = pos.get("style_at_entry")
    view["sleeve"], view["sleeve_source"] = _sleeve_of(pos.get("style_at_entry"))
    pending_effects: list[dict[str, Any]] = []
    if isinstance(rec.get("pending_exit"), dict):
        pending_effects.append({"kind": "PENDING_EXIT", "payload": rec["pending_exit"]})
    if isinstance(rec.get("news_exit_pending"), list):
        pending_effects.append({
            "kind": "NEWS_EXIT_PENDING", "categories": list(rec["news_exit_pending"]),
        })
    view["pending_effects"] = pending_effects
    # 슬라이스 D(§5-D): 마지막 manage 판정이 **실소비한** forecast attribution 화이트리스트 투영
    # (shadow_lifecycle 이 ManageResult.forecast_trace 를 스탬프 — 표면 재계산 0·없는 사실 생성 금지).
    # dict 아님/부재 = None(honest 미표시 — 구 book·conviction off).
    _tr = rec.get("last_forecast")
    view["forecast_trace"] = _tr if isinstance(_tr, dict) else None
    return view


def build_shadow_positions_section(book: dict[str, Any]) -> dict[str, Any]:
    """반사실 book 의 진행 중 포지션 섹션(미체결 resting limit/사다리는 제외 — 아직 '보유' 아님)."""
    raw = book.get("positions")
    rows: list[dict[str, Any]] = []
    if isinstance(raw, dict):
        for rec in raw.values():
            view = _shadow_position_view(rec)
            if view is not None:
                rows.append(view)
    return {
        "rows": rows,
        "lanes": build_position_lanes(rows),
        "book_source": "shadow_book",
        "blank_reason": None if rows else "반사실(shadow) 보유 0건(정상 — 진입 전/청산 완료).",
        "error": None,
    }


def _empty_capital_halt() -> dict[str, Any]:
    return {"count": 0, "by_kind": {}, "most_recent": None}


def _equity_block(book: dict[str, Any]) -> dict[str, Any]:
    """book 파일의 ``equity`` 하위 블록(게이트 회계 영속 자리) — 부재/손상이면 빈 dict.

    ``ShadowBook._persist`` 는 회계 계열(realized·peak·anchor·capital_halt_episodes·
    journal_emit_*)을 **전부 이 하위 블록에** 쓴다. 최상위에서 찾으면 영원히 빈 값을 읽는다
    (2026-07-20 실사고: 요약기가 최상위를 읽어 would-halt 패널이 항상 count 0 이었고, 테스트
    픽스처가 프로덕션 중첩을 재현하지 않아 통과했다 — 배치를 읽는 코드는 배치를 아는 테스트로만
    잠긴다).
    """
    eq = book.get("equity")
    return eq if isinstance(eq, dict) else {}


def capital_halt_summary(book: dict[str, Any]) -> dict[str, Any]:
    """would-have-halted 마커(``capital_halt_episodes``) 요약 — shadow 표본수집기가 "live 였다면 여기서
    그날 매매를 멈췄다"를 기록한 것(자본보존 한도 breach: daily_loss·cumulative_dd).

    **차단이 아니다**: record 모드에서 shadow 는 계속 매매하고 이 마커만 남긴다(SH-4.2b 표본 수집기 —
    raw 계열은 표본 최대, 이 마커로 live-halt 파리티 재구성). operator 가 보는 미러 신호이지 결정이
    아니다([[feedback-dashboard-mirror-only-20260719]]). 부재/손상 = honest-empty(count 0·날조 0)."""
    raw = _equity_block(book).get("capital_halt_episodes")
    eps = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    by_kind: dict[str, int] = {}
    latest: dict[str, Any] | None = None
    latest_at = ""
    for e in eps:
        kind = e.get("kind")
        if isinstance(kind, str) and kind:
            by_kind[kind] = by_kind.get(kind, 0) + 1
        at = e.get("at")
        if isinstance(at, str) and at > latest_at:  # ISO8601 은 사전순 = 시간순
            latest_at = at
            latest = {
                "kind": kind if isinstance(kind, str) and kind else None,
                "at": at,
                "value_pct": _finite(e.get("value_pct")),
                "limit_pct": _finite(e.get("limit_pct")),
            }
    return {"count": len(eps), "by_kind": by_kind, "most_recent": latest}


def _empty_journal_health(*, tracking_status: str = "UNKNOWN") -> dict[str, Any]:
    return {
        "tracking_status": tracking_status,
        "emit_failure_total": None,
        "sample_count": 0,
        "most_recent": None,
        "restore_corruption_total": 0,
    }


def journal_health_summary(book: dict[str, Any]) -> dict[str, Any]:
    """원장(trade event) 기록 실패 요약 — SH-7.3 안정성 "누락 event" 축의 미러.

    emit 실패 = 그 이벤트가 원장에 **영원히 없다** → 측정 기반이 손상된다. 0 이 아닌 값은 "net-R·
    승격 판정의 기반을 그대로 믿으면 안 된다"는 신호다.

    **정밀도 주의(적대검수 T6)**: 이 수치는 "손실 거래 수"가 아니라 **방향성 경보**(0/비0)다. 결과가
    이벤트 타입마다 다르기 때문이다 — ENTRY_SNAPSHOT 실패만 ``build_closed_trades`` 페어링에서 그
    trade 가 실제로 빠지고(`closed_trade_builder.py` ENTRY 부재 skip), TRADE_CLOSED 실패는 OPEN
    고착, FILL 실패는 체결 회계 열화다. 소비자가 lost-trade count 로 읽으면 오독.

    ``emit_failure_total`` 은 단조 총계(표본 리스트의 200개 캡과 무관 — 캡이 누락률 분자를
    과소계상하면 안 된다). ``sample_count`` 는 진단 표본 수라 총계보다 작을 수 있다.
    부재/손상 = honest-empty(0·날조 0).
    """
    eq = _equity_block(book)
    raw = eq.get("journal_emit_failures")
    samples = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    total = eq.get("journal_emit_failure_total")
    has_samples = "journal_emit_failures" in eq
    has_total = "journal_emit_failure_total" in eq
    samples_valid = isinstance(raw, list) and all(isinstance(e, dict) for e in raw)
    total_valid = isinstance(total, int) and not isinstance(total, bool) and total >= 0
    stored_status = eq.get("measurement_tracking_status")
    if stored_status in ("UNKNOWN", "BROKEN"):
        tracking_status = stored_status
    elif not has_samples and not has_total:
        tracking_status = "UNKNOWN"
    else:
        tracking_status = (
            "TRACKED"
            if has_samples and has_total and samples_valid and total_valid
            and cast(int, total) >= len(samples)
            else "BROKEN"
        )
    if not total_valid:
        total = len(samples) if (has_samples or has_total) else None
    latest: dict[str, Any] | None = None
    latest_at = ""
    for e in samples:
        at = e.get("at")
        if isinstance(at, str) and at > latest_at:  # ISO8601 사전순 = 시간순
            latest_at = at
            et = e.get("event_type")
            tid = e.get("trade_id")
            latest = {
                "event_type": et if isinstance(et, str) and et else None,
                "trade_id": tid if isinstance(tid, str) and tid else None,
                "at": at,
            }
    return {
        "tracking_status": tracking_status,
        "emit_failure_total": max(total, len(samples)) if isinstance(total, int) else None,
        "sample_count": len(samples),
        "most_recent": latest,
        "restore_corruption_total": (
            eq["restore_corruption_total"]
            if isinstance(eq.get("restore_corruption_total"), int)
            and not isinstance(eq.get("restore_corruption_total"), bool)
            and eq["restore_corruption_total"] >= 0
            else 0
        ),
    }


def book_persist_health_summary(book: dict[str, Any]) -> dict[str, Any]:
    """shadow book atomic 저장 실패 요약. 3회 연속 실패부터 신규 노출 degraded."""
    eq = _equity_block(book)
    raw = eq.get("book_persist_failures")
    samples = [e for e in raw if isinstance(e, dict)] if isinstance(raw, list) else []
    total = eq.get("book_persist_failure_total")
    if not isinstance(total, int) or isinstance(total, bool) or total < 0:
        total = len(samples)
    consecutive = eq.get("book_persist_consecutive_failures")
    if not isinstance(consecutive, int) or isinstance(consecutive, bool) or consecutive < 0:
        consecutive = 0
    latest = samples[-1] if samples else None
    return {
        "failure_total": max(total, len(samples)),
        "consecutive_failures": consecutive,
        "degraded": consecutive >= 3,
        "most_recent": (
            {
                "error": latest.get("error") if isinstance(latest.get("error"), str) else None,
                "at": latest.get("at") if isinstance(latest.get("at"), str) else None,
            }
            if latest is not None else None
        ),
    }


def build_shadow_performance_section(book: dict[str, Any], open_position_count: int) -> dict[str, Any]:
    """반사실 book 의 equity 블록(net realized P&L·peak equity) 성과 섹션.

    ShadowBook 은 KR 비용모델을 적용하므로 realized 는 **net**(runtime_state 의 gross 와 대비 — pnl_basis 로
    구분). ``realized_today_date`` 부재 = cold(첫 청산 전). ``capital_halt`` = would-halt 마커 요약(미러)."""
    eq = _eq_raw if isinstance(_eq_raw := book.get("equity"), dict) else {}
    realized_today = _finite(eq.get("realized_net_today_krw"))
    date_raw = eq.get("realized_today_date")
    realized_date = date_raw if isinstance(date_raw, str) and date_raw else None
    peak = _finite(eq.get("peak_equity_krw"))
    return {
        "daily_realized_pnl_krw": realized_today,
        "realized_pnl_date": realized_date,
        "peak_equity_krw": peak if (peak is not None and peak > 0.0) else None,
        "open_position_count": open_position_count,
        "book_source": "shadow_book",
        "pnl_basis": "net",  # 비용 차감 후(gross 아님 — runtime_state 경로와 구분)
        "capital_halt": capital_halt_summary(book),  # would-halt 마커(SH-4.2b·미러·차단 아님)
        "journal_health": journal_health_summary(book),  # 원장 기록 실패(SH-7.3 누락 event 축)
        "book_persist_health": book_persist_health_summary(book),
        "blank_reason": (
            None if realized_date else "당일 반사실 realized P&L 미기록(cold — 첫 청산 전)."
        ),
        "error": None,
    }


# W7-3: 시나리오 2-lane 축 도메인(대시보드 표시 분리). 심볼 출처(rec.origin)를 lane 으로 정규화한다.
# 방어 규칙(원칙 A·forward-compatible): origin 필드 부재(구 레코드)·미지 값 = "scan" lane 으로 접힌다 —
# 새 origin 도메인 값이 추가돼도 표면이 깨지지 않고 안전한 기본(스캔) lane 으로 fallback 한다.
_SCENARIO_LANES = ("scan", "watchlist")


def _scenario_lane(rec: Any) -> str:
    """rec.origin → 2-lane 축("watchlist" | "scan"). 부재/미지 값 = scan(하위·상위 호환)."""
    return "watchlist" if getattr(rec, "origin", "scan") == "watchlist" else "scan"


def _scenario_view(rec: Any, marks: dict[str, dict[str, Any]]) -> dict[str, Any]:
    """ScenarioRecord → 표면 투영(2단 라벨·좌표·gap_reason·template·상태·situation·lane). candidate_view 본체 제외.

    ``marks`` = observe 루프가 영속한 심볼→마크 레코드({price,asof,age,stale}) 맵. current_price 는 이 맵에서만
    온다(표면 무키·직접 조회 금지) — 부재(스캔 탈락·봇 off)면 None(정직한 blank). 마크 시각(asof/age/stale)을
    동반해 오래된 관측가를 '라이브'로 위장하지 않는다. situation/target_policy 는 playbook 재파생(레지스트리 SSOT).
    ``origin``(심볼 출처 raw) + ``lane``(정규화 축)을 각 행에 실어 소비자가 스캔/워치리스트 lane 으로 분리한다.
    ``leadership_evidence``(S9-e) = 후보 ``engine_votes`` 의 등록 태그를 매트릭스 문장으로 옮긴 표시 축이다
    (문장 소유자 = ``trade.strategy.matrix`` · 가중 0 · 좌표·순위 무접촉).
    """
    cv = getattr(rec, "candidate_view", None)
    candidate_evidence = getattr(cv, "candidate_evidence", None) if cv is not None else None
    template_id = getattr(cv, "scenario_template_id", None) if cv is not None else None
    mark = marks.get(rec.symbol)
    match_set = getattr(cv, "scenario_match_set", None) if cv is not None else None
    hypothesis = None
    if match_set is not None:
        hypothesis = next(
            (
                outcome
                for outcome in match_set.outcomes
                if outcome.scenario_id == rec.scenario_id
                and outcome.playbook == rec.playbook
                and outcome.revision == getattr(rec, "scenario_revision", None)
            ),
            None,
        )
    current_price = _mark_price(mark)
    capture_price = getattr(cv, "capture_price", None) if cv is not None else None
    atr_at_scan = getattr(cv, "atr_at_scan", None) if cv is not None else None

    def _distance_pct(base: float | None) -> float | None:
        if base is None or not math.isfinite(base) or base <= 0:
            return None
        return round((float(rec.entry1) - base) / base * 100.0, 3)

    entry_distance_atr = None
    if (
        current_price is not None
        and atr_at_scan is not None
        and math.isfinite(atr_at_scan)
        and atr_at_scan > 0
    ):
        entry_distance_atr = round((float(rec.entry1) - current_price) / atr_at_scan, 3)
    situation, target_policy = _situation_target(
        resolve_strategy(rec.playbook) if rec.playbook else None, template_id
    )
    scan_profile = getattr(rec, "scan_profile", None)
    normalized_scan_profile = str(scan_profile or "").strip().upper()
    execution_eligible = normalized_scan_profile != "CLOSE_REVIEW"
    return {
        # W7-3 2-lane 축(스캔 후보 vs 워치리스트 매매). origin = raw 출처(도메인 밖 값 정직 노출),
        # lane = 정규화(미지/부재 = scan). 기존 watching/entered 리스트는 보존(state 축과 직교).
        "origin": getattr(rec, "origin", "scan"),
        "lane": _scenario_lane(rec),
        "current_price": current_price,
        "current_price_asof": mark.get("asof") if isinstance(mark, dict) else None,
        "current_price_age_min": mark.get("age_minutes") if isinstance(mark, dict) else None,
        "current_price_stale": mark.get("stale") if isinstance(mark, dict) else None,
        "situation": situation,
        "target_policy": target_policy,
        "execution_eligible": execution_eligible,
        "execution_ineligible_reason": (
            None
            if execution_eligible
            else "장 마감 후 산출된 분석 전용 계획이며 다음 정규장 전에 재검증이 필요합니다."
        ),
        "scenario_id": rec.scenario_id,
        "scenario_revision": getattr(rec, "scenario_revision", None),
        "match_set_id": getattr(rec, "match_set_id", None),
        "candidate_id": (
            getattr(candidate_evidence, "candidate_id", None)
            if candidate_evidence is not None else None
        ),
        "bar_revision": (
            getattr(candidate_evidence, "bar_revision", None)
            if candidate_evidence is not None else None
        ),
        "symbol": rec.symbol,
        "candidate_rank": getattr(cv, "rank", None) if cv is not None else None,
        "candidate_context_score": getattr(cv, "context_score", None) if cv is not None else None,
        "swing_context_score": getattr(cv, "swing_context_score", None) if cv is not None else None,
        "capture_price": capture_price,
        "atr_at_scan": atr_at_scan,
        "entry_distance_pct": _distance_pct(current_price),
        "capture_entry_distance_pct": _distance_pct(capture_price),
        "entry_distance_atr": entry_distance_atr,
        "scenario_basis": (
            getattr(hypothesis, "basis", None)
            if hypothesis is not None else getattr(cv, "scenario_basis", None)
        ),
        "thesis_text": getattr(cv, "thesis_text", None) if cv is not None else None,
        # DK-18 S9-e: 리더십 근거(S9-b ``LEADERSHIP_EVIDENCE``) — 후보의 ``engine_votes`` 중 등록된
        # 횡단면 태그만 사람이 읽는 문장으로 옮긴다. **매트릭스 SSOT 가 문장을 소유**하고 여기서는
        # 재작성·재판정을 하지 않는다(리터럴 복제 = 이원화). 긍정 근거는 이 시나리오의 2차 라벨
        # (``entry_strategy``)을 뒷받침할 때만 나오고 부정 근거(caution)는 라벨과 무관하게 항상 나온다
        # — 회피 사유를 진입 자세에 따라 감추면 그것이 곧 숨김이다(§3-O⑤). 반환은 문자열 리스트뿐이라
        # 소비자가 이 값으로 수량·순위를 만들 수 없다(가중 0 을 계약으로 강제).
        "leadership_evidence": list(
            leadership_evidence(
                getattr(cv, "engine_votes", ()) or (),
                entry_strategy=rec.entry_strategy,
            )
        ),
        "activation_required": list(getattr(cv, "activation_required", ()) or ()),
        "confirmation_predicates": (
            [ref.predicate_id for ref in hypothesis.confirmation]
            if hypothesis is not None else []
        ),
        "invalidation_predicates": (
            [ref.predicate_id for ref in hypothesis.invalidation]
            if hypothesis is not None else list(getattr(rec, "invalidation", ()) or ())
        ),
        "freshness_predicates": (
            [ref.predicate_id for ref in hypothesis.freshness]
            if hypothesis is not None else []
        ),
        "created_at": getattr(rec, "created_at", "") or None,  # 신규/전일 잔존 구분(대시보드 큐 출처 표시)
        "playbook": rec.playbook,
        "archetype": rec.archetype.value,
        "state": rec.state.value,
        "style": rec.style,
        "trading_date": getattr(rec, "trading_date", None),
        "scan_profile": scan_profile,
        "coord_source": getattr(rec, "coord_source", None),
        # 2단 라벨(D3): 1차=어떤 스캔 전략이 뽑았나, 2차=어떤 진입 대기.
        "scan_strategy": rec.scan_strategy,
        "entry_strategy": rec.entry_strategy,
        # ST6: ScenarioTemplate id (T01~T12) — 전투 양식 provenance.
        "scenario_template_id": template_id,
        # 시나리오 좌표(롱-온리: stop < entry2 <= entry1 < target).
        "entry1": rec.entry1,
        "entry2": rec.entry2,
        "stop": rec.stop,
        "target": rec.target,
        "zone_lo": rec.zone_lo,
        "zone_hi": rec.zone_hi,
        # EB-1 EntryBand 표시(구 레코드 best 부재 → worst 로 점 구간 표시).
        "entry1_best": (
            rec.entry1_best if getattr(rec, "entry1_best", None) is not None else rec.entry1
        ),
        "entry1_worst": rec.entry1,
        "entry2_best": (
            None
            if rec.entry2 is None
            else (
                rec.entry2_best
                if getattr(rec, "entry2_best", None) is not None
                else rec.entry2
            )
        ),
        "entry2_worst": rec.entry2,
        "plan_qty_leg1": rec.plan_qty_leg1,
        "plan_qty_leg2": rec.plan_qty_leg2,
        "plan_risk_krw": rec.plan_risk_krw,
        "scenario_gap_reason": rec.scenario_gap_reason,
        "expires_at": rec.expires_at,
    }


def _watchlist_lane_blank(watchlist_count: int | None) -> str:
    """워치 lane 0건 사유. 워치리스트 등록 수를 알면 "등록 0" vs "셋업 미성숙" 을 구분해 과단정을
    피한다(등록 0 = 셋업이 없는 게 아니라 감시 종목 자체가 없음). 등록 수 미지(None) = 중립 문구로
    하향(날조 금지)."""
    if watchlist_count is None:
        return "워치리스트 시나리오 0건(정상)."
    if watchlist_count <= 0:
        return "워치리스트 등록 0건(정상)."
    return "워치 종목 셋업 미성숙(정상 — 시나리오 미형성)."


def build_scenarios_section(
    watching: list[Any],
    entered: list[Any],
    marks: dict[str, dict[str, Any]] | None = None,
    *,
    watchlist_count: int | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """진입 前(WATCH/APPROACH/TRIGGERED) + 진입 後(ENTERED_*) 시나리오 섹션.

    ``marks`` = 심볼→마크 레코드 맵(observe 루프 영속). 각 행에 current_price(+asof/age/stale) 주입. None → 빈 맵.
    ``watchlist_count`` = 워치리스트 등록 종목 수(가용 시). 워치 lane 0건 사유의 과단정을 피하는 데만 쓴다
    (None = 미지 → 중립 문구). 스키마·랭킹·진입 무영향.
    """
    marks = marks or {}
    w: list[dict[str, Any]] = []
    inactive: list[dict[str, Any]] = []
    for rec in watching:
        row = _scenario_view(rec, marks)
        if now is not None and is_expired(rec.expires_at, now):
            row["lifecycle_status"] = "EXPIRED"
            row["lifecycle_reason"] = "ttl_expired"
            inactive.append(row)
            continue
        mark = marks.get(rec.symbol)
        price = _mark_price(mark)
        if price is None or (isinstance(mark, dict) and mark.get("stale") is True):
            row["lifecycle_status"] = "FRESHNESS_UNKNOWN"
            row["lifecycle_reason"] = "current_mark_missing_or_stale"
        else:
            decision = decide_preentry_rescenario(
                entry1=rec.entry1,
                stop=rec.stop,
                target=rec.target,
                last_price=price,
                snapshot=None,
                enabled=True,
                # DK-18 S3: 표시층도 큐와 같은 국면 가드(돌파 pre-touch 의 스톱 하회는 정상 대기) —
                # 이것이 없으면 돌파 시나리오를 REBUILD_REQUIRED 로 오표기한다.
                archetype=rec.archetype.value,
                current_state=rec.state.value,
                first_touch_at=rec.first_touch_at,
            )
            if decision.action is PreEntryAction.ABORT:
                row["lifecycle_status"] = "REBUILD_REQUIRED"
                row["lifecycle_reason"] = decision.reason
                inactive.append(row)
                continue
            row["lifecycle_status"] = "ACTIVE"
            row["lifecycle_reason"] = decision.reason
        w.append(row)
    e = [_scenario_view(r, marks) for r in entered]
    # W7-3: lane 별(스캔/워치리스트) honest-blank 사유. lane 은 watching+entered 를 통틀어 집계
    # (state 축과 직교) — 한 lane 이 두 리스트 어디에도 없으면 그 lane 은 0건(정상 대기). 기존
    # 통합 blank_reason(전체 0건)은 하위호환으로 보존한다.
    lane_counts = dict.fromkeys(_SCENARIO_LANES, 0)
    for row in (*w, *e):
        lane_counts[row["lane"]] = lane_counts.get(row["lane"], 0) + 1
    return {
        "watching": w,
        "entered": e,
        "inactive": inactive,
        "inactive_count": len(inactive),
        "lane_blank_reasons": {
            "scan": None if lane_counts["scan"] else "스캔 후보 시나리오 0건(정상).",
            "watchlist": (
                None if lane_counts["watchlist"]
                else _watchlist_lane_blank(watchlist_count)
            ),
        },
        "blank_reason": (
            None
            if (w or e)
            else (
                f"활성 시나리오 0건(재산출 대기 · 구 시나리오 {len(inactive)}건 제외)."
                if inactive
                else "시나리오 큐 0건(정상 — 스캔 후보 미적재/전부 만료)."
            )
        ),
        "error": None,
    }


def _plan_stop_by_identity(
    scenarios_section: dict[str, Any],
) -> dict[tuple[str, str], float]:
    """Index plan stops by exact scenario ID and immutable revision."""
    out: dict[tuple[str, str], float] = {}
    for key in ("entered", "watching"):
        for row in scenarios_section.get(key) or []:
            if not isinstance(row, dict):
                continue
            sid = row.get("scenario_id")
            revision = row.get("scenario_revision")
            identity = (sid, revision)
            if not all(isinstance(value, str) and value for value in identity) or identity in out:
                continue
            # the all(isinstance(value, str) ...) check above already proved both members are str.
            str_identity = cast("tuple[str, str]", identity)
            stop = _finite(row.get("stop"))
            if stop is not None:
                out[str_identity] = stop
    return out


def annotate_position_plan_stops(
    positions_section: dict[str, Any], scenarios_section: dict[str, Any]
) -> None:
    """포지션 행에 정확한 원 시나리오의 계획 stop과 실행 stop 괴리를 각인한다.

    symbol 기준 조인은 같은 종목의 형제 시나리오 stop을 섞으므로 금지한다. immutable
    ``originating_scenario_id/revision`` 둘 모두가 일치할 때만 조인한다. 미조인/무효 →
    ``plan_stop``=None honest-blank. 괴리율 = (active_sl - plan_stop)/plan_stop·100(양=트레일 상향 정상,
    음=실행 stop 이 계획보다 느슨 = 이상). ``plan_stop_divergent`` = |괴리| > 임계(시각 강조 색 힌트)."""
    rows = positions_section.get("rows")
    if not isinstance(rows, list):
        return
    plan_stops = _plan_stop_by_identity(scenarios_section)
    for row in rows:
        if not isinstance(row, dict):
            continue
        # dict.get() on a malformed/missing key-tuple structurally returns None at runtime
        # regardless of element type — the cast only satisfies the static key-type check.
        plan_stop = plan_stops.get(cast(
            "tuple[str, str]",
            (row.get("originating_scenario_id"), row.get("originating_scenario_revision")),
        ))
        active_sl = _finite(row.get("active_sl"))
        div_pct: float | None = None
        if plan_stop is not None and plan_stop > 0 and active_sl is not None:
            div_pct = (active_sl - plan_stop) / plan_stop * 100.0
        row["plan_stop"] = plan_stop
        row["plan_stop_divergence_pct"] = div_pct
        row["plan_stop_divergent"] = (
            div_pct is not None and abs(div_pct) > _PLAN_STOP_DIVERGENCE_WARN_PCT
        )


def _project_trade_timeline(timeline: dict[str, Any]) -> dict[str, Any]:
    """Project the trade movie WITHOUT its raw event array (RD-8.10 snapshot size surgery).

    실측(2026-08-02, `data/observe/surface_snapshot.json`): 보유 **1건**의 ``events`` 배열이 848건
    3.49 MB 였고 rows/lanes 양쪽에 실려 positions 섹션이 9,235,055 B(스냅샷 전체 15,232,778 B)였다.
    이 투영 + lane 중복 제거 후 positions 6,441 B · 스냅샷 5,554,380 B(-63.5%).
    그 배열을 읽는 표면 소비자는 **0**이다(2026-08-02 전수 grep: desk.html · dashboard/*_reader.py ·
    surface/discord 어디에도 ``_trade_timeline`` 참조 없음. desk 는 ``_position_detail`` 만 읽는다).

    원본은 durable trade-event 원장(``read_trade_events_span``)에 그대로 있으므로 **투영만** 줄인다.
    무결성 요약(status·missing_event_types·integrity_warnings·event_total·malformed 총계)은 남긴다 —
    그것이 "원장이 온전한가"를 표면에서 판정하는 유일한 신호이고, 지우면 결손이 조용해진다.
    나중에 사람이 읽는 trade movie 화면이 필요해지면 스냅샷 전량이 아니라 상세 라우트로 조회한다.
    """
    projected = {key: value for key, value in timeline.items() if key != "events"}
    projected["events_projection"] = "OMITTED_NO_SURFACE_CONSUMER"
    return projected


def attach_position_details(
    positions_section: dict[str, Any],
    *,
    evaluation_requests: list[Any] | tuple[Any, ...],
    trade_events: list[Any] | tuple[Any, ...],
    malformed_event_total: int,
) -> None:
    """Attach exact-origin position details and durable trade movies in-place."""
    rows = positions_section.get("rows")
    if not isinstance(rows, list):
        return
    request_by_identity = {
        (request.scenario_id, request.scenario_revision): request
        for request in evaluation_requests
    }
    closed_trades = build_closed_trades(trade_events)
    for row in rows:
        if not isinstance(row, dict):
            continue
        identity = (
            row.get("originating_scenario_id"), row.get("originating_scenario_revision"),
        )
        request = request_by_identity.get(identity)
        scenario = None
        scenario_events: list[dict[str, Any]] = []
        if request is not None:
            scenario = {
                "scenario_id": request.scenario_id,
                "scenario_revision": request.scenario_revision,
                "playbook": request.playbook,
                "entry_band": list(request.entry_band),
                "legs": [leg.to_dict() for leg in request.legs],
                "planned_stop": request.stop,
                "planned_target": request.target,
                "valid_until": request.valid_until,
                "invalidation_predicates": list(request.invalidation_predicates),
            }
            scenario_events = [{
                "event_id": f"{request.request_id}:{index}",
                "event_type": f"SCENARIO_{event.to_state.value}",
                "at": event.at,
                "scenario_id": request.scenario_id,
                "scenario_revision": request.scenario_revision,
                "reason": event.reason,
                "evidence_revision": event.evidence_revision,
            } for index, event in enumerate(request.timeline)]

        active_stop = _finite(row.get("active_sl"))
        initial_stop = _finite(row.get("initial_stop"))
        qty_open = row.get("qty_open")
        qty_initial = row.get("qty_initial")
        qty_added_total = row.get("qty_added_total", 0)
        total_1r = _finite(row.get("total_1r_frozen"))
        per_share_risk = _finite(row.get("per_share_risk"))
        expected_1r = (
            float(qty_initial) * per_share_risk
            if isinstance(qty_initial, int) and per_share_risk is not None else None
        )
        detail = {
            "position_id": row.get("trade_id"),
            "symbol": row.get("symbol"),
            "ownership": row.get("ownership") or "BOT_SHADOW",
            "execution_authority": row.get("execution_authority") or "SHADOW_ONLY",
            "originating_scenario_status": "PINNED" if scenario is not None else "MISSING",
            "originating_scenario": scenario,
            "planned_entry_band": list(request.entry_band) if request is not None else None,
            "actual_avg_entry": (
                row.get("actual_avg_entry")
                if row.get("actual_avg_entry") is not None else row.get("entry_price")
            ),
            "current_price": row.get("current_price"),
            "current_stop": active_stop,
            "current_stop_source": "DURABLE_POSITION_CURRENT_STOP",
            "stop_rule_source": "UNSUPPORTED",
            "target_policy": row.get("target_policy"),
            "r_now": row.get("r_now"),
            "mfe_r": row.get("mfe_r"),
            "mae_r": row.get("mae_r"),
            "total_1r_frozen": total_1r,
            "cost_status": "UNSUPPORTED",
            "costs": None,
            "thesis_status": "PINNED" if scenario is not None else "MISSING",
            "pending_effects": row.get("pending_effects") or [],
            "invariants": {
                "stop_monotonic": (
                    active_stop >= initial_stop
                    if active_stop is not None and initial_stop is not None else None
                ),
                "quantity_valid": (
                    0 <= cast(int, qty_open) <= cast(int, qty_initial) + cast(int, qty_added_total)
                    if all(isinstance(value, int) for value in (
                        qty_open, qty_initial, qty_added_total,
                    )) else None
                ),
                "ownership": row.get("ownership") or "BOT_SHADOW",
                "one_r_parity": (
                    math.isclose(total_1r, expected_1r)
                    if total_1r is not None and expected_1r is not None else None
                ),
            },
            "management_alternatives_status": "UNSUPPORTED",
        }
        row["_position_detail"] = detail
        journal_trade_id = row.get("journal_trade_id")
        timeline = build_trade_timeline(
            (
                journal_trade_id
                if isinstance(journal_trade_id, str) and journal_trade_id
                else f"missing-journal-trade-id:{row.get('trade_id') or 'unknown'}"
            ),
            trade_events,
            closed_trades=closed_trades,
            scenario_events=scenario_events,
            originating_scenario_id=(identity[0] if isinstance(identity[0], str) else None),
            originating_scenario_revision=(identity[1] if isinstance(identity[1], str) else None),
        )
        timeline["malformed_source_event_total"] = malformed_event_total
        row["_trade_timeline"] = _project_trade_timeline(timeline)

    lanes = positions_section.get("lanes")
    manual_items: list[dict[str, Any]] = []
    manual_status = "NOT_WIRED"
    if isinstance(lanes, dict) and isinstance(lanes.get("MANUAL_EXTERNAL"), dict):
        manual = lanes["MANUAL_EXTERNAL"]
        manual_status = str(manual.get("status") or "NOT_WIRED")
        if isinstance(manual.get("items"), list):
            manual_items = manual["items"]
    positions_section["lanes"] = build_position_lanes(
        rows, manual_external=manual_items, manual_status=manual_status
    )



def _change_pct(current: float | None, observed: float | None) -> float | None:
    """등락율(%) = (현재-관측)/관측·100. 둘 중 하나라도 부재/비유한/관측≤0 → None(정직한 blank)."""
    if (
        current is None or observed is None
        or not math.isfinite(current) or not math.isfinite(observed)
        or observed <= 0
    ):
        return None
    return (current - observed) / observed * 100.0


def _watchlist_transition_events(records: dict[str, Any]) -> list[dict[str, Any]]:
    """Project only lifecycle facts already persisted on watchlist records.

    Watchlist storage is a current-record map rather than an event ledger.  Each record still
    owns exact registration and optional removal dates/reasons, so expose both without inventing
    an intraday timestamp or copying derived price fields.  Stable input order and per-record
    REGISTERED→REMOVED order make snapshot identity deterministic.
    """
    events: list[dict[str, Any]] = []
    for rec in records.values():
        symbol = getattr(rec, "symbol", None)
        registered_at = getattr(rec, "registered_at", None)
        if not isinstance(symbol, str) or not isinstance(registered_at, str):
            continue
        provenance = getattr(rec, "registration_provenance", None)
        common = {
            "symbol": symbol,
            "registration_source": getattr(rec, "registration_source", None),
            "scan_strategy": getattr(rec, "scan_strategy", None),
            "registration_provenance": (
                provenance.to_dict() if provenance is not None else None
            ),
        }
        events.append({
            "event_id": f"watchlist:{symbol}:REGISTERED:{registered_at}",
            "event_type": "REGISTERED",
            **common,
            "to_state": "ACTIVE",
            "effective_date": registered_at,
            "reason": getattr(rec, "registration_reason", None),
        })
        removed_at = getattr(rec, "removed_at", None)
        if not getattr(rec, "active", False) and isinstance(removed_at, str):
            events.append({
                "event_id": f"watchlist:{symbol}:REMOVED:{removed_at}",
                "event_type": "REMOVED",
                **common,
                "to_state": "INACTIVE",
                "effective_date": removed_at,
                "reason": getattr(rec, "removal_reason", None),
            })
    return events


def build_watchlist_section(
    records: dict[str, Any],
    marks: dict[str, dict[str, Any]] | None = None,
    eod_marks: dict[str, dict[str, Any]] | None = None,
) -> dict[str, Any]:
    """워치리스트 큐레이션 섹션. active 레코드만 표면(제거된 것은 소비자 관심 밖). 등록순 안정.

    각 행에 시세 맥락 주입: ``observed_price``(등록시점 캡처가·레코드 영속) · ``current_price``(marks 라이브가·
    부재=blank) · ``change_pct``((현재-관측)/관측) · 마크 시각(``current_price_asof``/``_age_min``/``_stale``·오래된
    관측가 위장 방지). 소급 불가 레코드(구 스키마 capture_price 부재)는 정직한 blank.

    ``eod_marks`` = 스캔 큐레이션 훅이 universe bulk 에서 조인·영속한 워치 EOD 종가 맵
    (watch_marks_path — {symbol: {close, trading_date}}). 라이브 마크 부재 시 폴백:
    ``price_basis`` = "live" | "eod_close" | None 로 출처를 정직 표기(완료세션 종가를 라이브로
    위장하지 않음 — asof 는 그 거래일 문자열).
    """
    marks = marks or {}
    eod = eod_marks or {}
    rows = []
    for rec in records.values():
        if not getattr(rec, "active", False):
            continue
        row = rec.to_dict()
        observed = getattr(rec, "capture_price", None)
        mark = marks.get(rec.symbol)
        current = _mark_price(mark)
        if current is not None:
            row["price_basis"] = "live"
            row["current_price_asof"] = mark.get("asof") if isinstance(mark, dict) else None
            row["current_price_age_min"] = mark.get("age_minutes") if isinstance(mark, dict) else None
            row["current_price_stale"] = mark.get("stale") if isinstance(mark, dict) else None
        else:
            em = eod.get(rec.symbol)
            close = em.get("close") if isinstance(em, dict) else None
            if isinstance(close, (int, float)) and math.isfinite(close) and close > 0:
                current = float(close)
                row["price_basis"] = "eod_close"
                row["current_price_asof"] = em.get("trading_date") if isinstance(em, dict) else None
            else:
                row["price_basis"] = None
                row["current_price_asof"] = None
            row["current_price_age_min"] = None
            row["current_price_stale"] = None
        row["observed_price"] = observed
        row["current_price"] = current
        row["change_pct"] = _change_pct(current, observed)
        rows.append(row)
    return {
        "rows": rows,
        "transition_events": _watchlist_transition_events(records),
        "blank_reason": (
            None if rows else "워치리스트 등록 0건(정상 — 자동/수동 등록 전)."
        ),
        "error": None,
    }


def _broken_candidates_section(
    error: str, *, latest_file: str | None = None, state_dir: Path | None = None
) -> dict[str, Any]:
    """candidate 소스 손상 시의 candidates 섹션(status 필드는 None·error 로 사문 유실 방지).

    후보 파일 자체는 손상됐어도 시장 레짐(market_context)은 후보 파일과 독립 산출 가능(SH-8.9
    지수 캐시 폴백) — ``_read_market_context(None, state_dir)`` 로 동일 폴백 경로를 태운다.
    """
    return {
        "latest_file": latest_file,
        "created_at_utc": None,
        "count": 0,
        "top": [],
        "items": [],
        "strategy_vocab": list(SCREENER_TAGS),
        "grade_vocab": sorted(GRADES),
        "grade_note": GRADE_TRADE_INERT_NOTE,
        "screener_receipts": _blank_screener_receipts(
            "후보 파일이 손상돼 검색식 영수증을 셀 수 없습니다."
        ),
        "trading_date": None,
        "scan_mode": None,
        "expires_at": None,
        "age_minutes": None,
        "freshness": "unknown",
        "top_score": None,
        "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
        "provenance": {"git_sha": None, "generator": None, "run_id": None},
        "scan_run_evidence": None,
        "scan_evidence_status": "BROKEN",
        "scan_evidence_error": error[:300],
        "market_context": _read_market_context(None, state_dir),
        "news_digest": [],
        "blank_reason": None,
        "error": error[:300],
    }


def build_candidates_section(
    doc: dict[str, Any] | None,
    source_file: str | None,
    *,
    now: datetime,
    state_dir: Path | None = None,
) -> dict[str, Any]:
    """최신 candidate export(candidate.v1) 요약 + 스캐너 status/provenance 섹션. 화이트리스트 필드만
    투영(비밀값 구조적 배제). 스캐너(v3_discord)는 heartbeat 를 안 실으므로 created_at age 로 freshness 색
    힌트만 낸다(가동/정지 단언 금지 — scan_reader 승계).

    ``state_dir`` = SH-8.9 시장 레짐 캐시 폴백 조회 루트(``_read_market_context`` 로 전달). 미지정
    (state_dir=None) 시 폴백 미조회 — 기존 byte-identical 거동(테스트 하위호환).
    """
    if doc is None:
        return {
            "latest_file": None,
            "created_at_utc": None,
            "count": 0,
            "top": [],
            "items": [],
            "strategy_vocab": list(SCREENER_TAGS),
            "grade_vocab": sorted(GRADES),
            "grade_note": GRADE_TRADE_INERT_NOTE,
            "screener_receipts": _blank_screener_receipts(
                "최신 스캔 후보 파일이 없어 검색식 영수증을 셀 수 없습니다."
            ),
            "trading_date": None,
            "scan_mode": None,
            "expires_at": None,
            "age_minutes": None,
            "freshness": "unknown",
            "top_score": None,
            "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
            "provenance": {"git_sha": None, "generator": None, "run_id": None},
            "scan_run_evidence": None,
            "scan_evidence_status": "UNSUPPORTED",
            "scan_evidence_error": None,
            "market_context": _read_market_context(None, state_dir),
            "news_digest": [],
            "blank_reason": "최신 스캔 후보 파일 없음(정상 — 스캔 전/장전).",
            "error": None,
        }
    raw = doc.get("candidates")
    cands = raw if isinstance(raw, list) else []
    top: list[dict[str, Any]] = []
    items: list[dict[str, Any]] = []
    scores: list[float] = []
    scan_evidence, scan_evidence_status, scan_evidence_error = _project_scan_evidence(
        doc.get("scan_run_evidence")
    )
    for c in cands:
        if not isinstance(c, dict):
            continue
        cs = _finite(c.get("context_score"))
        if cs is not None:
            scores.append(cs)
        # 전략 카드 뷰(전 후보·화이트리스트 투영): 2단 라벨 + 타입 + 섹터 RS 태그.
        # scan_strategy 는 S3 SL1a(2026-07-11) 이후 파일만 실림 — 구파일 None = "미라벨" 카드로
        # 정직 표시(대시보드 소관). sector_rs_flag 는 engine_votes 문자열 태그에서 추출만(재계산 0).
        votes = c.get("engine_votes")
        vote_strs = {v for v in votes if isinstance(v, str)} if isinstance(votes, list) else set()
        candidate_evidence, evidence_status, evidence_error = _project_candidate_evidence(
            c.get("candidate_evidence")
        )
        scenario_match_set, scenario_match_status, scenario_match_error = _project_scenario_match_set(
            c.get("scenario_match_set")
        )
        if scenario_match_set is not None and candidate_evidence is not None and (
            scenario_match_set["candidate_id"] != candidate_evidence["candidate_id"]
            or scenario_match_set["scan_run_id"] != candidate_evidence["scan_run_id"]
        ):
            scenario_match_set = None
            scenario_match_status = "BROKEN"
            scenario_match_error = "scenario match identity does not match candidate evidence"
        if candidate_evidence is not None:
            origin = candidate_evidence["origin"]
            candidate_origin = {
                "UNIVERSE_SCAN": "universe",
                "WATCHLIST_SEED": "watchlist_seed",
                "REALTIME_SEED": "realtime_seed",
            }.get(origin, origin.lower())
        elif WATCHLIST_SEED_TAG in vote_strs:
            candidate_origin = "watchlist_seed"
        elif REALTIME_SEED_TAG in vote_strs:
            candidate_origin = "realtime_seed"
        else:
            candidate_origin = "universe"
        # candidate.v1.rank 는 전체 universe 랭킹 뒤에 seed 를 붙인 선정 계보 순위다. writer 가
        # universe top_n 만 남기면 파일 행은 60 다음인데 selection rank 는 70일 수 있다. 표면에서는
        # 조밀한 표시 순위와 원본 선정 순위를 별도 필드로 내보내 의미를 섞지 않는다.
        display_rank = (
            candidate_evidence["display_rank"]
            if candidate_evidence is not None else len(items) + 1
        )
        selection_rank = (
            candidate_evidence["selection_rank"]
            if candidate_evidence is not None else c.get("rank")
        )
        identity_view = {
            "candidate_id": candidate_evidence["candidate_id"] if candidate_evidence else None,
            "scan_run_id": candidate_evidence["scan_run_id"] if candidate_evidence else None,
            "feature_revision": candidate_evidence["feature_revision"] if candidate_evidence else None,
            "bar_revision": candidate_evidence["bar_revision"] if candidate_evidence else None,
            "missing_capabilities": (
                candidate_evidence["missing_capabilities"] if candidate_evidence else []
            ),
            "evidence_status": evidence_status,
            "evidence_error": evidence_error,
            "scenario_match_set": scenario_match_set,
            "scenario_match_status": scenario_match_status,
            "scenario_match_error": scenario_match_error,
            # capture_price is the scan-time observation, never a live/current quote.
            "scan_price": _finite(c.get("capture_price")),
            "scan_price_as_of": candidate_evidence["pit_cutoff"] if candidate_evidence else None,
        }
        if candidate_evidence is not None and candidate_evidence.get("supply_snapshot") is not None:
            identity_view["supply_snapshot"] = candidate_evidence["supply_snapshot"]
        sector_flag = (
            "LEADING" if "SECTOR_LEADING" in vote_strs
            else "LAGGING" if "SECTOR_LAGGING" in vote_strs
            else None
        )
        strategies = c.get("scan_strategies")
        types = c.get("candidate_types")
        tmpl_id = c.get("scenario_template_id")
        if tmpl_id is not None and not isinstance(tmpl_id, str):
            tmpl_id = None
        # situation/target_policy = primary playbook 재파생(select_primary_playbook → resolve_strategy →
        # 레지스트리 SSOT·신규 저장 0·producer 의 primary 선택과 동일 함수). allowed_playbooks 부재/미등록=None.
        raw_pbs = c.get("allowed_playbooks")
        allowed_pbs = [p for p in raw_pbs if isinstance(p, str)] if isinstance(raw_pbs, list) else []
        primary_pb = select_primary_playbook(allowed_pbs, style=c.get("style"))
        situation, target_policy = _situation_target(
            resolve_strategy(primary_pb) if primary_pb else None, tmpl_id
        )
        if len(top) < _CANDIDATE_TOP_N:
            # D3: top 표에 2단 라벨·template·섹터 직투영(대시보드 items 조인 불필요).
            top.append(
                {
                    "rank": selection_rank,
                    "display_rank": display_rank,
                    "selection_rank": selection_rank,
                    "candidate_origin": candidate_origin,
                    "symbol": str(c.get("symbol") or ""),
                    "context_score": c.get("context_score"),
                    "scan_strategy": c.get("scan_strategy"),
                    "entry_strategy": c.get("entry_strategy"),
                    "style": c.get("style"),
                    "board": c.get("board") if isinstance(c.get("board"), str) else None,
                    "sector_rs_flag": sector_flag,
                    "scenario_template_id": tmpl_id,
                    "situation": situation,
                    "target_policy": target_policy,
                    "approach_facts": _approach_facts_view(c),
                    # 지지·저항·매물대·VP 좌표(KeyLevels 계약 그대로) — desk 차트/드릴다운이 소비.
                    "key_levels": _key_levels_view(c),
                    **identity_view,
                }
            )
        items.append(
            {
                "rank": selection_rank,
                "display_rank": display_rank,
                "selection_rank": selection_rank,
                "candidate_origin": candidate_origin,
                "symbol": str(c.get("symbol") or ""),
                "context_score": c.get("context_score"),
                # DK-18 S6-②: 후보 계약(candidate_schema)의 지평 2축 점수 — 생산·영속은 완비였고
                # (후보 파일 173/173) 이 화이트리스트에서만 끊겨 국장 표가 종합 점수 하나만 보여
                # 줬다(미장 표는 같은 두 축을 이미 컬럼으로 소비 = us_observe_reader._ITEM_FIELDS_NUMERIC).
                # 필드명은 계약 그대로, 결손·비유한값은 0 으로 강등하지 않고 None 으로 남긴다.
                "intraday_potential_score": _finite(c.get("intraday_potential_score")),
                "swing_context_score": _finite(c.get("swing_context_score")),
                "scan_strategy": c.get("scan_strategy"),
                "scan_strategies": [s for s in strategies if isinstance(s, str)]
                if isinstance(strategies, list) else [],
                "entry_strategy": c.get("entry_strategy"),
                "candidate_types": [t for t in types if isinstance(t, str)]
                if isinstance(types, list) else [],
                "style": c.get("style"),
                # W0(대시보드): 후보 파일에 있던 board(KOSPI/KOSDAQ)가 여기서 드롭되고 있었다 —
                # 코스닥 bear_elevated 레짐에 후보를 귀속시키는 표시 축(오늘의 판 보드 분리).
                "board": c.get("board") if isinstance(c.get("board"), str) else None,
                "sector_rs_flag": sector_flag,
                "scenario_template_id": tmpl_id,
                "situation": situation,
                "target_policy": target_policy,
                "approach_facts": _approach_facts_view(c),
                # DK-18 S9-c: 후보 결정론 등급(A/B/C · 4축 커버리지). 생산·영속은 S7(b)부터 완비였고
                # (2026-09-04 후보 219/219 에 candidate_grade) 이 화이트리스트에서만 끊겨 데스크가
                # 등급을 못 봤다. 값은 계약 그대로 옮기고, 부재/어휘밖은 사유 문자열로 남긴다.
                "candidate_grade": _candidate_grade_view(c),
                # 지지·저항·매물대·VP 좌표(KeyLevels 계약 그대로) — desk 차트/드릴다운이 소비.
                # 구 화이트리스트가 통째로 드롭하던 축(생산·영속은 완비였고 표면에서만 끊겼다).
                "key_levels": _key_levels_view(c),
                # DK-18 S7 A3: 매매 논리(thesis) 축 — 왜 감시하고/어디서 무효이고/어느 슬리브가
                # 다루는가. 생산·영속은 완비였고(2026-09-03 후보 173 중 thesis_text 173 ·
                # invalidation/expected_path/do_not_chase_above 163 · ladder 79 · eligible_sleeves
                # 173) 이 화이트리스트에서만 끊겨 데스크가 후보를 점수로만 봤다. 필드명은 계약 그대로.
                **_thesis_view(c),
                **identity_view,
            }
        )
    dq = _dq_raw if isinstance(_dq_raw := doc.get("data_quality"), dict) else {}
    prov = _prov_raw if isinstance(_prov_raw := doc.get("provenance"), dict) else {}
    stale = dq.get("stale_symbols")
    age = _age_minutes(doc.get("created_at_utc"), now)
    return {
        "latest_file": source_file,
        "created_at_utc": doc.get("created_at_utc"),
        "count": len(cands),
        "top": top,
        "items": items,
        # 전략 카드의 전체 어휘(검색식 15종 — 발화 0 전략도 빈 카드로 관측: 배치2 발화율 목표).
        # SSOT = stockbot.strategies.ranking.screeners.SCREENER_TAGS(레지스트리 파생·하드코딩 0).
        "strategy_vocab": list(SCREENER_TAGS),
        # DK-18 S9-c: 등급 어휘(계약 GRADES 파생 — 0건 등급도 칩 자리를 지킨다)와 계약 사실 문구.
        "grade_vocab": sorted(GRADES),
        "grade_note": GRADE_TRADE_INERT_NOTE,
        # 검색식 15종의 매칭 수 + "어디서 죽었나" 상위 사유(부정 영수증 집계 — 재평가 0).
        "screener_receipts": _screener_receipts_view(cands),
        "trading_date": doc.get("trading_date"),
        "scan_mode": doc.get("scan_mode"),
        "expires_at": doc.get("expires_at"),
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "top_score": round(max(scores), 2) if scores else None,
        "data_quality": {
            "status": dq.get("status"),
            "provider": dq.get("provider"),
            "stale_symbol_count": len(stale) if isinstance(stale, list) else 0,
        },
        "provenance": {
            "git_sha": prov.get("git_sha"),
            "generator": prov.get("generator"),
            "run_id": prov.get("run_id"),
        },
        "scan_run_evidence": scan_evidence,
        "scan_evidence_status": scan_evidence_status,
        "scan_evidence_error": scan_evidence_error,
        # W0(대시보드): 스캔 시점 시장 판 — 구 화이트리스트가 드롭하던 market_regime/market_context
        # 를 명시 투영(_read_market_context). 후보 파일이 원천이라 candidates 섹션 하위가 정직.
        "market_context": _read_market_context(doc, state_dir),
        # W2: 봇이 이 스캔에서 실참조한 뉴스(provenance.news_digest) — 표면은 재해석 없이 투영만.
        "news_digest": _read_news_digest(doc),
        "blank_reason": None if cands else "최신 스캔 결과 후보 0건.",
        "error": None,
    }


def _project_scan_evidence(raw: object) -> tuple[dict[str, Any] | None, str, str | None]:
    """Validate and whitelist a scan evidence block without poisoning candidate rows."""
    if raw is None:
        return None, "UNSUPPORTED", None
    try:
        evidence = parse_scan_run_evidence(raw)
    except EvidenceContractError as exc:
        return None, "BROKEN", str(exc)[:300]
    return evidence.to_dict(), "VALID", None


def _project_candidate_evidence(
    raw: object,
) -> tuple[dict[str, Any] | None, str, str | None]:
    """Validate one candidate identity independently; malformed siblings remain visible."""
    if raw is None:
        return None, "UNSUPPORTED", None
    try:
        evidence = parse_candidate_evidence(raw)
    except EvidenceContractError as exc:
        return None, "BROKEN", str(exc)[:300]
    return evidence.to_dict(), "VALID", None


def _project_scenario_match_set(
    raw: object,
) -> tuple[dict[str, Any] | None, str, str | None]:
    """Validate the full machine contract; never reconstruct scenarios in the surface."""
    if raw is None:
        return None, "UNSUPPORTED", None
    try:
        match_set = parse_scenario_match_set(raw)
    except ScenarioMatchContractError as exc:
        return None, "BROKEN", str(exc)[:300]
    return match_set.to_dict(), "VALID", None


def _read_news_digest(doc: dict[str, Any]) -> list[dict[str, Any]]:
    """W2: provenance.news_digest 화이트리스트 투영 — 봇이 실참조한 기사만(표면 생성 0).

    행 단위 방어(손상 행 drop·부분 성공 허용)·제목 200자 클램프·tags 는 str 만. 부재/비-list →
    [](honest blank — 뉴스 provider 미배선/무참조 스캔·구파일).
    """
    prov = _prov_raw if isinstance(_prov_raw := doc.get("provenance"), dict) else {}
    raw = prov.get("news_digest")
    if not isinstance(raw, list):
        return []
    out: list[dict[str, Any]] = []
    for row in raw:
        if not isinstance(row, dict):
            continue
        # 구파일 방어: producer 정리 이전 스캔 파일의 하이라이트 마크업/엔티티도 표시 전 제거.
        import html as _html
        import re as _re
        title = _html.unescape(_re.sub(r"</?b>", "", str(row.get("title") or ""))).strip()
        symbol = str(row.get("symbol") or "").strip()
        if not title or not symbol:
            continue
        tags = row.get("tags")
        out.append(
            {
                "symbol": symbol,
                "rank": row.get("rank") if isinstance(row.get("rank"), int) else None,
                "title": title[:200],
                "published_at": row.get("published_at")
                if isinstance(row.get("published_at"), str) else None,
                "tags": [t for t in tags if isinstance(t, str)][:6]
                if isinstance(tags, list) else [],
                # 클릭 이동(owner) — http(s) 만 통과(표시층 주입 방어). 구파일(키 부재) = None.
                "url": _url_raw
                if isinstance(_url_raw := row.get("url"), str)
                and _url_raw.startswith(("http://", "https://")) else None,
            }
        )
    return out


def _count_map(raw: Any) -> dict[str, int]:
    """{str: int} 카운트 맵 sanitize(비-정수/비문자 키 드롭·JSON 오염 차단). 부재/비-dict → {}."""
    if not isinstance(raw, dict):
        return {}
    out: dict[str, int] = {}
    for k, v in raw.items():
        if isinstance(v, bool) or not isinstance(v, int):
            continue
        out[str(k)] = v
    return out


def build_intake_funnel_section(doc: dict[str, Any] | None, *, now: datetime) -> dict[str, Any]:
    """scenario_intake_summary.v1 durable 요약 → 표면 전환 퍼널 섹션(화이트리스트 투영·재계산 0·W6-S4).

    후보 수(candidates) → 시나리오 적재 수(converted) → skip 사유 분포(skipped_by_reason) → entry2 소스
    분포(entry2_by_source). ``generated_at_utc`` age 로 신선도 색 힌트(candidates freshness 승계 — 스캔
    주기 밖 '정지' 단언 금지). doc None = honest-blank(스캔 전·정상). 카운트 맵은 _count_map 으로 sanitize.
    """
    if doc is None:
        return {
            "candidates": None,
            "scenario_attempts": None,
            "converted": None,
            "skipped_total": None,
            "intake_rate": None,
            "skipped_by_reason": {},
            "entry2_by_source": {},
            "intake_by_playbook": {},
            "trading_date": None,
            "scan_profile": None,
            "asof": None,
            "age_minutes": None,
            "freshness": "unknown",
            "blank_reason": "전환 요약 없음(정상 — 스캔/큐 적재 전).",
            "error": None,
        }
    asof = doc.get("generated_at_utc")
    age = _age_minutes(asof, now)
    intake_rate = _finite(doc.get("intake_rate"))
    by_pb_raw = doc.get("intake_by_playbook")
    by_pb: dict[str, dict[str, int]] = {}
    if isinstance(by_pb_raw, dict):
        for pb, counts in by_pb_raw.items():
            by_pb[str(pb)] = _count_map(counts)
    return {
        "candidates": doc.get("candidates") if isinstance(doc.get("candidates"), int) else None,
        "scenario_attempts": (
            doc.get("scenario_attempts")
            if isinstance(doc.get("scenario_attempts"), int)
            and not isinstance(doc.get("scenario_attempts"), bool)
            else None
        ),
        "converted": doc.get("converted") if isinstance(doc.get("converted"), int) else None,
        "skipped_total": (
            doc.get("skipped_total") if isinstance(doc.get("skipped_total"), int) else None
        ),
        "intake_rate": intake_rate,
        "skipped_by_reason": _count_map(doc.get("skipped_by_reason")),
        "entry2_by_source": _count_map(doc.get("entry2_by_source")),
        "intake_by_playbook": by_pb,
        "trading_date": doc.get("trading_date"),
        "scan_profile": doc.get("scan_profile"),
        "asof": asof if isinstance(asof, str) and asof else None,
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "blank_reason": None,
        "error": None,
    }


def build_system_section(
    state_root: str | Path,
    *,
    mode: str,
    env: str,
    now: datetime,
    order_capability: dict[str, str] | None = None,
) -> dict[str, Any]:
    """order/observe heartbeat liveness + kill-switch 상태 섹션. heartbeat read 는 total(never raise);
    kill read 는 fail-SAFE ACTIVE(손상 → active=True). loop liveness = heartbeat age < 임계.

    **mode 별 기대 루프**: shadow 는 observe 루프만 돈다(order_loop 은 live 전용 — `runner.py` 상호배타
    분기). 그래서 shadow 에서 order heartbeat 가 stale/부재인 것은 **정상**이지 장애가 아니다(직전엔
    구식 order stamp 를 상시 "dead" 로 띄워 정상 상태를 결함처럼 보였다 — 거울 왜곡). `expected` 로
    이 프로세스가 그 루프를 돌려야 하는지 표기하고, `loop_running` 은 **기대 루프만** 판정한다.
    """
    expected_loops = {"observe"} if mode == "shadow" else {"order", "observe"}
    loops: dict[str, Any] = {}
    expected_alive: list[bool] = []
    for loop in ("order", "observe"):
        hb = read_heartbeat(state_root, loop)
        age = heartbeat_age_seconds(hb, now=now) if hb is not None else None
        alive = age is not None and age <= _HEARTBEAT_ALIVE_MAX_AGE_SEC
        expected = loop in expected_loops
        if expected:
            expected_alive.append(alive)
        loops[loop] = {
            "present": hb is not None,
            "expected": expected,  # 이 mode 가 이 루프를 돌려야 하는가(shadow=observe만)
            "age_sec": age,
            "alive": alive,
            "status": hb.get("status") if isinstance(hb, dict) else None,
            "tick": hb.get("tick") if isinstance(hb, dict) else None,
            "pid": hb.get("pid") if isinstance(hb, dict) else None,
        }
    kill_path = (Path(state_root) / "kill_switch.json").resolve()
    # Display-only legacy reading (fail-SAFE ACTIVE on a damaged switch); after cutover the
    # dashboard keeps showing the legacy control and never mistakes it for a Rust fact.
    kill_active = read_legacy_kill(kill_path, now=now).active
    kill_reason: str | None = None
    if kill_active:
        # Best-effort reason lookup — a corrupt kill file still trips ACTIVE above, so the reason read
        # must never raise out of the snapshot build (a damaged switch is surfaced as active w/o reason).
        try:
            raw = read_json_or_none(kill_path)
        except (OSError, ValueError):
            raw = None
        if isinstance(raw, dict):
            r = raw.get("reason")
            kill_reason = str(r) if r is not None else None
    manifest = read_runtime_manifest(state_root)
    watchdog_raw = read_json_state(Path(state_root) / "runtime_watchdog.json")
    watchdog = None
    if isinstance(watchdog_raw, dict):
        watchdog_updated = watchdog_raw.get("updated_at_utc")
        watchdog_age_min = _age_minutes(watchdog_updated, now)
        watchdog_status = (
            "FRESH" if watchdog_age_min is not None and watchdog_age_min <= 3.0
            else "STALE" if watchdog_age_min is not None
            else "NOT_OBSERVED"
        )
        watchdog = {
            **watchdog_raw,
            "status": watchdog_status,
            "age_seconds": (
                watchdog_age_min * 60.0 if watchdog_age_min is not None else None
            ),
        }
    control_error: str | None = None
    pending_controls: list[dict[str, Any]] = []
    control_receipts: list[dict[str, Any]] = []
    # The legacy runtime-control ledger lives in a RETIRED module (``legacy_retirement``): after
    # the Rust cutover its import is refused, and the former module-level import took this whole
    # export down — and every producer importing it (the desk data jobs, analyze_stock, the Toss
    # snapshot consumer). Read it only while the legacy authority is still selected; after
    # cutover the Rust runtime owns control, so say so instead of reporting "0 pending".
    try:
        legacy_retired: bool | None = rust_selected()
    except AuthorityProbeError:
        legacy_retired = None
    if legacy_retired is None:
        control_error = "runtime control ledger not read: authority state cannot be verified"
    elif legacy_retired:
        control_error = "runtime control ledger retired: the Rust runtime owns control (S8-H)"
    else:
        try:
            from stockbot.app.runtime.control_requests import RuntimeControlStore

            control_store = RuntimeControlStore(state_root)
            pending_controls = [request.to_dict() for request in control_store.pending()]
            control_receipts = [
                receipt.to_dict() for receipt in control_store.all_receipts()[-20:]
            ]
        except (OSError, TypeError, ValueError, KeyError) as exc:
            control_error = f"runtime control ledger unreadable: {type(exc).__name__}"
    all_expected_alive = bool(expected_alive) and all(expected_alive)
    heartbeat_identity_matches = bool(
        manifest is not None
        and all(
            not row["expected"] or (
                row["alive"] and row["pid"] == manifest.pid
            )
            for row in loops.values()
        )
    )
    observed_state = (
        "RUNNING" if heartbeat_identity_matches else "NOT_OBSERVED"
    )
    scan_statuses: list[dict[str, Any]] = []
    for status_path in sorted(scan_markers_dir(state_root).glob("scan.*.status.json")):
        raw_status = read_json_state(status_path)
        if isinstance(raw_status, dict) and raw_status.get("schema") == "scan_slot_status.v1":
            scan_statuses.append(raw_status)
    scan_statuses.sort(key=lambda row: str(row.get("updated_at_utc") or ""))
    last_scan_slot = scan_statuses[-1] if scan_statuses else None
    completed_times = [
        str(row.get("updated_at_utc")) for row in scan_statuses
        if row.get("status") == "completed" and isinstance(row.get("updated_at_utc"), str)
    ]
    return {
        "loop_running": all_expected_alive,
        "loops": loops,
        "kill_switch_active": kill_active,
        "kill_switch_reason": kill_reason,
        # B-2(2026-07-19): 운영자 진입 pause 상태(kill 형제 파일·fail-safe 리더 — 손상=paused 표시).
        "entry_paused": read_legacy_pause(Path(state_root) / "entry_pause.json").active,
        "entry_pause_reason": _pause_reason(Path(state_root) / "entry_pause.json"),
        "order_capability": order_capability or {
            "status": "UNKNOWN", "reason": "NOT_PROJECTED",
        },
        "mode": mode,
        "env": env,
        "runtime": {
            "status": "OBSERVED" if manifest is not None else "UNKNOWN",
            "pid": manifest.pid if manifest is not None else None,
            "boot_id": manifest.boot_id if manifest is not None else None,
            "desired_state": manifest.desired_state if manifest is not None else None,
            "observed_state": observed_state,
            "generation": manifest.generation if manifest is not None else None,
            "identity": asdict(manifest.identity) if manifest is not None else None,
            "watchdog": watchdog,
            "pending_control_requests": pending_controls,
            "control_receipts": control_receipts,
            "control_error": control_error,
        },
        "scan_supervision": {
            "status": "OBSERVED" if last_scan_slot is not None else "NOT_OBSERVED",
            "last_slot": last_scan_slot,
            "last_healthy_at_utc": max(completed_times) if completed_times else None,
            "alert_receipt": (
                "REQUESTED" if last_scan_slot is not None
                and last_scan_slot.get("alert_requested") is True else "NOT_OBSERVED"
            ),
        },
        "error": None,
    }


# ── 방어적 소스 리더(broken → error 섹션·never raise) ─────────────────────────────


def _read_positions_and_performance(state_dir: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    try:
        state = RuntimeStateStore(state_dir).load()
    except StateStoreError as exc:
        broken: dict[str, Any] = {
            "rows": [],
            "book_source": "runtime_state",
            "blank_reason": None,
            "error": f"runtime_state 손상: {exc}"[:300],
        }
        broken_perf = {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": "runtime_state",
            "pnl_basis": "gross",
            "blank_reason": None,
            "error": f"runtime_state 손상: {exc}"[:300],
        }
        return broken, broken_perf
    positions = list(state.positions.values())
    perf = build_performance_section(
        state.daily_realized_pnl_krw,
        state.realized_pnl_date,
        state.peak_equity_krw,
        open_position_count=len(positions),
    )
    return build_positions_section(positions), perf


def _read_shadow_book(book_path: Path) -> tuple[dict[str, Any], dict[str, Any]]:
    """shadow 모드 positions/performance 를 counterfactual 파티션의 shadow_book.json 에서 읽는다.
    부재 → honest-blank(반사실 진입 전) · 손상 → broken(error). never raise."""
    raw = read_json_state(book_path)
    if raw is JsonStateRead.UNREADABLE or (
        raw is not JsonStateRead.MISSING and not isinstance(raw, dict)
    ):
        raw_type = "unreadable" if raw is JsonStateRead.UNREADABLE else type(raw).__name__
        err = f"shadow_book 손상: JSON object 아님({raw_type})"[:300]
        broken_pos: dict[str, Any] = {
            "rows": [], "book_source": "shadow_book", "blank_reason": None, "error": err,
        }
        broken_perf = {
            "daily_realized_pnl_krw": None,
            "realized_pnl_date": None,
            "peak_equity_krw": None,
            "open_position_count": None,
            "book_source": "shadow_book",
            "pnl_basis": "net",
            "capital_halt": _empty_capital_halt(),  # 손상 시에도 스키마 일관(honest-empty)
            "journal_health": _empty_journal_health(tracking_status="BROKEN"),
            "book_persist_health": book_persist_health_summary({}),
            "blank_reason": None,
            "error": err,
        }
        return broken_pos, broken_perf
    book = raw if isinstance(raw, dict) else {}
    positions_section = build_shadow_positions_section(book)
    perf = build_shadow_performance_section(book, open_position_count=len(positions_section["rows"]))
    return positions_section, perf


def _read_marks(state_dir: Path, now: datetime) -> dict[str, dict[str, Any]]:
    """observe 루프 영속 marks.json → {symbol: {price, asof, age_minutes, stale}}. 부재/손상 → {}(현재가
    blank·fail-soft). ``asof`` = 그 심볼 마크가 쓰인 시각(marks entry ``at`` — observe 패스 시각), ``age_minutes``
    = now 대비 경과, ``stale`` = age > _MARK_STALE_MAX_MIN(오래된 마크를 '라이브'로 위장하지 않게 정직 표시)."""
    try:
        raw = read_json_or_none(marks_path(state_dir))
    except (ValueError, OSError):
        return {}
    if not isinstance(raw, dict):
        return {}
    marks = raw.get("marks")
    if not isinstance(marks, dict):
        return {}
    out: dict[str, dict[str, Any]] = {}
    for sym, entry in marks.items():
        if not isinstance(entry, dict):
            continue
        price = entry.get("price")
        if not (isinstance(price, (int, float)) and math.isfinite(price) and price > 0):
            continue
        at = entry.get("at")
        asof = at if isinstance(at, str) and at else None
        age = _age_minutes(asof, now)
        out[str(sym)] = {
            "price": float(price),
            "asof": asof,
            "age_minutes": age,
            "stale": age is not None and age > _MARK_STALE_MAX_MIN,
            "source": "runtime_marks",
        }
    return out


def _read_current_marks(state_dir: Path, now: datetime) -> dict[str, dict[str, Any]]:
    """runtime marks와 데스크 quote poll을 관측시각 기준으로 병합한다.

    더 최신인 유효 KR quote만 runtime 값을 보강한다. 시각이 같거나 양쪽 모두 미상이면 runtime
    writer가 우선이다. 병합은 메모리 투영에서만 일어나며 두 durable 파일의 소유권은 그대로다.
    """
    merged = _read_marks(state_dir, now)
    for symbol, quote in quote_marks_snapshot(state_dir, now=now).items():
        runtime = merged.get(symbol)
        if runtime is None:
            merged[symbol] = quote
            continue
        quote_at = _parse_iso(quote.get("asof"))
        runtime_at = _parse_iso(runtime.get("asof"))
        if quote_at is not None and (runtime_at is None or quote_at > runtime_at):
            merged[symbol] = quote
    return merged


def _mark_price(mark: dict[str, Any] | None) -> float | None:
    """마크 레코드 → 라이브가(부재/None=blank). marks 소비부의 단일 접근점(구 float 맵과 대체)."""
    return mark.get("price") if isinstance(mark, dict) else None


def _approach_facts_view(c: dict[str, Any]) -> dict[str, Any]:
    """후보의 접근 성격 raw facts(ApproachFacts) 화이트리스트 투영 — rvol·분봉 체결강도·최근접 구조레벨
    거리(ATR). 소스 = candidate.v1 의 ``approach_facts`` dict(ApproachFacts.to_dict 는 non-None 키만
    실으므로 빠진 키 = 정상 대기). 각 값은 _finite 로 sanitize → 부재/무효는 None honest-blank(날조 0).
    trade-inert(사실 스탬프이지 랭킹/사이징/진입 가중 무영향 — 원칙 G)."""
    raw = c.get("approach_facts")
    af = raw if isinstance(raw, dict) else {}
    return {
        "rvol": _finite(af.get("rvol")),
        "buy_strength_pct": _finite(af.get("buy_strength_pct")),
        "nearest_level_dist_atr": _finite(af.get("nearest_level_dist_atr")),
    }


def _key_levels_view(c: dict[str, Any]) -> dict[str, Any]:
    """후보의 key_levels(지지·저항·매물대·VP·멀티TF) 계약 투영 — KeyLevels **계약 dict 그대로**.

    소스 = candidate.v1 의 ``key_levels``(= :meth:`KeyLevels.to_dict` 산출: non-None 키만 실린다).
    필드를 선별 복제하지 않고 :data:`_KEY_LEVEL_FIELDS`(계약 파생 화이트리스트) 전체를 훑어 **파일에
    실제 있는 키만** 같은 이름·같은 수치로 옮긴다. 따라서 투영 결과는 producer 의 to_dict 와 동형이고
    ``KeyLevels(**view)`` 로 되돌릴 수 있다(드리프트 0).

    정직성(원칙 D): 부재 키는 **만들지 않는다** — None 을 0 으로 강등하지도, 없는 레벨을 0/빈값으로
    채우지도 않는다(계약상 "키 부재 == None == 미산출"). 비유한(NaN/inf)·비수치·bool 값은 레벨이 아니므로
    드롭한다(JSON 오염 방지 — ``_finite`` 와 같은 규율). int(예: ``support_zone_count``)는 float 로
    승격하지 않고 원본 타입 그대로 둔다(계약 타입 보존).

    key_levels 부재/비-dict(구파일·손상) → ``{}``. 계약 자체가 "전 필드 None → ``{}``" 이므로 빈 dict 는
    producer 어휘 그대로의 "레벨 미산출"이다(소비자는 항상 dict 를 받아 타입 분기 불필요).
    trade-inert(표시·좌표 참조용 사실 스탬프 — 랭킹/진입/사이징 무영향).
    """
    raw = c.get("key_levels")
    kl = raw if isinstance(raw, dict) else {}
    out: dict[str, Any] = {}
    for name in _KEY_LEVEL_FIELDS:
        v = kl.get(name)
        if v is None or isinstance(v, bool) or not isinstance(v, (int, float)):
            continue
        if not math.isfinite(v):
            continue
        out[name] = v
    return out


# ── 후보 등급·검색식 부정 영수증 투영(DK-18 S9-c) ─────────────────────────────────
# 생산자(S7(b))는 후보 파일에 ①4축 confluence 등급 ``candidate_grade`` ②미매칭 검색식의 첫 사망
# 게이트 태그(``SCREENER_<NAME>_DIED_AT_<GATE>`` — engine_votes 안)를 이미 싣는데, 표면 화이트리스트가
# 둘 다 드롭해 데스크에서는 "이 후보가 몇 축을 맞췄나"도 "검색식이 어디서 죽었나"도 볼 수 없었다.
# 여기서는 **투영·카운트만** 한다 — 등급 재산출·검색식 재평가 0(랭킹·사이징·진입 무접촉).
GRADE_STATUS_PRESENT = "PRESENT"
GRADE_STATUS_ABSENT = "ABSENT"
GRADE_STATUS_BROKEN = "BROKEN"
#: 구 스키마 후보(등급 산출 이전 파일)의 사유 문자열. 빈 칸을 조용히 두지 않는다(§3-O⑤).
GRADE_ABSENT_REASON = "등급 없음(구 스키마 — 후보 파일에 candidate_grade 필드 부재)"
#: 등급 옆에 항상 따라붙는 계약 사실. 측정 전 등급을 신호로 오인하지 않게 표면에 못 박는다.
GRADE_TRADE_INERT_NOTE = (
    "등급은 랭킹·사이징·진입에 들어가지 않습니다 — UNMEASURED_PRIOR · 가중 0."
)


def _candidate_grade_view(c: dict[str, Any]) -> dict[str, Any]:
    """후보 1건의 ``candidate_grade`` 화이트리스트 투영(A/B/C + 커버리지 + 판정 기준).

    소스 = candidate.v1 의 ``candidate_grade``(:meth:`CandidateGrade.to_dict`). 부재(구 스키마)는
    ``status=ABSENT`` + 사유 문자열이고, 어휘 밖 등급·기준은 ``BROKEN`` 으로 남긴다 — 어느 경우에도
    C 로 강등하거나 조용히 빈 값으로 만들지 않는다(원칙 D: 못 잰 것 ≠ 나쁜 것).

    ``axes_missing`` 은 "못 잰 축"이라 표면에서도 hit 와 **별 축**으로 간다(합치면 커버리지가 사라진다).
    """
    raw = c.get("candidate_grade")
    view: dict[str, Any] = {
        "grade": None,
        "status": GRADE_STATUS_ABSENT,
        "axes_hit": [],
        "axes_missing": [],
        "basis": None,
        "blank_reason": GRADE_ABSENT_REASON,
    }
    if raw is None:
        return view
    if not isinstance(raw, dict):
        view["status"] = GRADE_STATUS_BROKEN
        view["blank_reason"] = "등급 블록이 객체가 아닙니다(계약 위반) — 표시하지 않습니다."
        return view
    grade = raw.get("grade")
    basis = raw.get("basis")
    if not isinstance(grade, str) or grade not in GRADES:
        view["status"] = GRADE_STATUS_BROKEN
        view["blank_reason"] = (
            f"등급 값이 계약 어휘 밖입니다({grade!r} ∉ {sorted(GRADES)}) — 표시하지 않습니다."
        )
        return view
    if not isinstance(basis, str) or basis not in GRADE_BASES:
        view["status"] = GRADE_STATUS_BROKEN
        view["blank_reason"] = (
            f"등급 판정 기준이 계약 어휘 밖입니다({basis!r} ∉ {sorted(GRADE_BASES)}) — 표시하지 않습니다."
        )
        return view
    return {
        "grade": grade,
        "status": GRADE_STATUS_PRESENT,
        "axes_hit": _str_list(raw.get("axes_hit")),
        "axes_missing": _str_list(raw.get("axes_missing")),
        "basis": basis,
        "blank_reason": None,
    }


def _str_list(raw: object) -> list[str]:
    """리스트 안의 문자열만(비문자열·비리스트 = 없음). 값 날조 0."""
    if not isinstance(raw, list):
        return []
    return [v for v in raw if isinstance(v, str) and v]


#: 부정 영수증 태그 → (검색식, 사망 게이트). **유한 고정 vocabulary**(screeners.SCREENER_DEATH_TAGS)에서
#: 파생하므로 문자열 재조립·추측 파싱이 없다. 어휘 밖 태그는 드롭하지 않고 따로 센다.
_SCREENER_DEATH_BY_TAG: dict[str, tuple[str, str]] = {
    tag: (tag.split(SCREENER_DEATH_INFIX, 1)[0], tag.split(SCREENER_DEATH_INFIX, 1)[1])
    for tag in SCREENER_DEATH_TAGS
}
_SCREENER_TAG_SET = frozenset(SCREENER_TAGS)
#: 검색식별로 표면에 싣는 사망 게이트 수(전문이 아니라 "왜 죽었나" 상위 사유).
_SCREENER_RECEIPT_TOP_GATES = 3

RECEIPTS_STATUS_PRESENT = "PRESENT"
RECEIPTS_STATUS_ABSENT = "ABSENT"
RECEIPTS_STATUS_UNSUPPORTED = "UNSUPPORTED"
RECEIPTS_ABSENT_REASON = (
    "부정 영수증 없음(구 스키마 — 스캔이 SCREENER_*_DIED_AT_* 태그를 남기기 전 파일). "
    "매칭 건수만 셉니다."
)
RECEIPTS_UNSUPPORTED_REASON = (
    "후보 행에 engine_votes 가 없어 검색식 매칭·사망 사유를 셀 수 없습니다."
)


def _screener_receipts_view(cands: list[Any]) -> dict[str, Any]:
    """검색식 15종 × (매칭 수 · 첫 사망 게이트 상위 사유) 집계 — **태그 카운트만**(재평가 0).

    소스 = 각 후보의 ``engine_votes``(생산자가 이미 붙인 문자열 태그). 매칭 태그는 ``SCREENER_*``,
    부정 영수증은 ``SCREENER_*_DIED_AT_*`` 이고 검색식당 첫 사망 게이트 1개가 상한이다
    (``compute_screener_cohorts(death_receipts=True)``). 행은 **어휘 순서 전량**이라 0발화 검색식도
    자리를 지킨다(빈 자리를 숨기면 "그런 검색식은 없다"가 된다).
    """
    hits: dict[str, int] = {}
    deaths: dict[str, dict[str, int]] = {}
    unknown: dict[str, int] = {}
    scanned = 0
    death_tag_count = 0
    for c in cands:
        if not isinstance(c, dict):
            continue
        votes = c.get("engine_votes")
        if not isinstance(votes, list):
            continue
        scanned += 1
        for v in votes:
            if not isinstance(v, str):
                continue
            if SCREENER_DEATH_INFIX in v:
                pair = _SCREENER_DEATH_BY_TAG.get(v)
                if pair is None:
                    unknown[v] = unknown.get(v, 0) + 1
                    continue
                screener, gate = pair
                gates = deaths.setdefault(screener, {})
                gates[gate] = gates.get(gate, 0) + 1
                death_tag_count += 1
            elif v in _SCREENER_TAG_SET:
                hits[v] = hits.get(v, 0) + 1
    rows: list[dict[str, Any]] = []
    for tag in SCREENER_TAGS:
        gates = deaths.get(tag, {})
        ordered = sorted(gates.items(), key=lambda kv: (-kv[1], kv[0]))
        rows.append({
            "screener": tag,
            "hit_count": hits.get(tag, 0),
            "died_count": sum(gates.values()),
            "top_death_gate": ordered[0][0] if ordered else None,
            "top_death_count": ordered[0][1] if ordered else 0,
            "death_gates": [
                {"gate": gate, "count": count}
                for gate, count in ordered[:_SCREENER_RECEIPT_TOP_GATES]
            ],
        })
    if scanned == 0:
        status, blank = RECEIPTS_STATUS_UNSUPPORTED, RECEIPTS_UNSUPPORTED_REASON
    elif death_tag_count == 0:
        status, blank = RECEIPTS_STATUS_ABSENT, RECEIPTS_ABSENT_REASON
    else:
        status, blank = RECEIPTS_STATUS_PRESENT, None
    return {
        "status": status,
        "rows": rows,
        "scanned_count": scanned,
        "death_tag_count": death_tag_count,
        # 어휘 밖 영수증 태그(생산자 어휘가 앞서 나간 경우). 버리면 화면이 "그런 사망은 없었다"고 말한다.
        "unknown_tags": [
            {"tag": tag, "count": count}
            for tag, count in sorted(unknown.items(), key=lambda kv: (-kv[1], kv[0]))
        ],
        "blank_reason": blank,
    }


def _blank_screener_receipts(reason: str) -> dict[str, Any]:
    """후보 문서 자체가 없거나 손상일 때의 영수증 블록(형상 동일 — 키 실종 위장 0)."""
    return {
        "status": RECEIPTS_STATUS_UNSUPPORTED,
        "rows": [],
        "scanned_count": 0,
        "death_tag_count": 0,
        "unknown_tags": [],
        "blank_reason": reason,
    }


def _thesis_view(c: dict[str, Any]) -> dict[str, Any]:
    """후보의 **매매 논리(thesis) 축** 투영 — ``candidate_schema`` 계약 필드명·값 그대로(평면).

    소스 = candidate.v1 한 건. ``CandidateItem.to_dict`` 가 non-None/비어있지 않은 키만 실으므로
    **키 부재 = 미산출**이고, 여기서는 그것을 ``None``(스칼라)·``[]``(집합)으로만 낸다 — 0 이나
    "없음" 문자열로 강등하지 않는다(원칙 D). 구 후보 파일(필드 전무)도 같은 키 집합을 받는다
    (소비자 타입 분기 불필요·round-trip 호환).

    축의 의미:

    - ``thesis_text``/``thesis_state``/``thesis_days_tracked`` — 왜 감시하는가·성숙도·추적 일수(W1/W2).
      ``thesis_text`` 는 시나리오 view(:func:`_scenario_view`)가 이미 쓰는 것과 **같은 필드명**이다.
    - ``expected_path``/``invalidation``/``do_not_chase_above`` — 기대 시나리오·무효 조건·추격 상한가.
    - ``ladder_leg1``/``ladder_leg2``/``ladder_leg_source`` — 계획된 2-leg 사다리 좌표(leg1 > leg2).
    - ``eligible_sleeves`` — 이 후보를 다룰 수 있는 sleeve 집합(``SLEEVES``). ``style`` 과 **별 축**이다:
      ``style`` 은 단일 primary 셋업 분류이고 이쪽은 집합이다. STR-3(단타 폐기) 이후 스캐너 생산자
      (``thesis_classifier._derive_eligible_sleeves``)는 ``["SWING"]`` 단일 산출이며, ``DAY`` 를 담은
      값은 구 후보파일 판독에서만 나온다(``SLEEVES`` 어휘는 그 판독을 위해 남아 있다).

    trade-inert — 표시·측정용 사실 투영이며 랭킹/사이징/진입 가중에 쓰이지 않는다(원칙 G).
    """
    text = c.get("thesis_text")
    state = c.get("thesis_state")
    days = c.get("thesis_days_tracked")
    path = c.get("expected_path")
    inv = c.get("invalidation")
    sleeves = c.get("eligible_sleeves")
    leg_source = c.get("ladder_leg_source")
    return {
        "thesis_text": text if isinstance(text, str) else None,
        "thesis_state": state if isinstance(state, str) else None,
        # 계약 타입은 int(>=0) — float 로 승격하지 않는다(bool 은 int 하위형이라 명시 제외).
        "thesis_days_tracked": (
            days if isinstance(days, int) and not isinstance(days, bool) else None
        ),
        "expected_path": path if isinstance(path, str) else None,
        "invalidation": [v for v in inv if isinstance(v, str)] if isinstance(inv, list) else [],
        "do_not_chase_above": _finite(c.get("do_not_chase_above")),
        "ladder_leg1": _finite(c.get("ladder_leg1")),
        "ladder_leg2": _finite(c.get("ladder_leg2")),
        "ladder_leg_source": leg_source if isinstance(leg_source, str) else None,
        "eligible_sleeves": (
            [v for v in sleeves if isinstance(v, str)] if isinstance(sleeves, list) else []
        ),
    }


def _read_scenarios(
    state_dir: Path,
    marks: dict[str, dict[str, Any]],
    *,
    watchlist_count: int | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    try:
        store = ScenarioQueueStore(scenario_queue_path(state_dir))
        watching = store.records_watching()
        entered = store.records_pending_reconcile()
    except ScenarioStoreError as exc:
        return {
            "watching": [],
            "entered": [],
            "inactive": [],
            "inactive_count": 0,
            "blank_reason": None,
            "error": f"시나리오 큐 손상: {exc}"[:300],
        }
    return build_scenarios_section(
        watching, entered, marks, watchlist_count=watchlist_count, now=now
    )


def _read_watchlist(
    state_dir: Path, marks: dict[str, dict[str, Any]], observe_dir: Path | None = None
) -> dict[str, Any]:
    try:
        records = WatchlistCurationStore(watchlist_path(state_dir)).load()
    except WatchlistStoreError as exc:
        return {
            "rows": [], "transition_events": [], "blank_reason": None,
            "error": f"워치리스트 손상: {exc}"[:300],
        }
    # 워치 EOD 종가 마크(스캔 큐레이션 훅 산출) — 라이브 마크 부재 시 current_price 폴백.
    # observe_dir = resolve_observe_dir 해석(O-1 SSOT — writer 와 SAME dir). 부재/손상 = 빈 맵(fail-soft).
    eod_raw = read_json_or_none(watch_marks_path(observe_dir))
    eod_marks = eod_raw.get("marks") if isinstance(eod_raw, dict) else None
    return build_watchlist_section(
        records, marks, eod_marks=eod_marks if isinstance(eod_marks, dict) else None
    )


def _read_latest_candidate(
    candidates_dir: Path,
    market: str,
    now: datetime,
    *,
    state_dir: Path | None = None,
    marks: dict[str, dict[str, Any]] | None = None,
) -> dict[str, Any]:
    # "latest" = 가장 최근 스캔(mtime 내림차순). ⚠️ 파일명(``KR_<MODE>_<DATE>``) 정렬 금지: MODE 가
    # DATE 앞이라 알파벳 정렬이 항상 PREMARKET(P) > INTRADAY(I) 를 골라, 같은 날 더 늦게 완료된
    # intraday 스캔을 두고도 stale premarket 을 "마지막 스캔"으로 표시했다(날짜를 넘어서도 오선택).
    try:
        candidates = [
            (p.stat().st_mtime, p)
            for p in candidates_dir.glob(f"{market}_*.json")
            if p.is_file() and not p.name.startswith("sample_")
        ]
    except OSError as exc:
        return _broken_candidates_section(f"후보 디렉토리 접근 실패: {exc}", state_dir=state_dir)
    if not candidates:
        return build_candidates_section(None, None, now=now, state_dir=state_dir)
    ordered = sorted(candidates, key=lambda mp: mp[0], reverse=True)
    latest = ordered[0][1]
    try:
        doc = read_json_or_none(latest)
    except (OSError, ValueError) as exc:
        return _broken_candidates_section(
            f"후보 파일 손상: {exc}", latest_file=latest.name, state_dir=state_dir
        )
    if not isinstance(doc, dict):
        return _broken_candidates_section(
            "후보 파일이 JSON 객체가 아님.", latest_file=latest.name, state_dir=state_dir
        )

    # W0 오늘의 판 폴백(2026-07-20 실사고): market_context(breadth·board 레짐)는 **설계상 daily
    # 프로파일(PREMARKET/CLOSE)에서만** 산출된다("INTRADAY 매회 무의미"). 그런데 최신 파일만 읽으면
    # 장중 내내 최신 = INTRADAY 라 아침에 멀쩡히 계산한 오늘의 판이 빈칸이 됐다(owner 실화면).
    # 같은 trading_date 의 이전 파일(mtime 내림차순)에서 market_context 를 가진 것을 찾아 provenance
    # 만 이식한다 — 봇이 오늘 실제 산출한 값의 재사용이지 날조가 아니며, 출처(source scan_mode)를
    # 함께 스탬프해 정직 표시한다. 다른 날짜 파일로는 절대 넘어가지 않는다(전일 레짐 위장 금지).
    def _prov_mc(d: dict) -> dict | None:
        prov = _prov_raw if isinstance(_prov_raw := d.get("provenance"), dict) else {}
        mc = prov.get("market_context")
        return mc if isinstance(mc, dict) and mc else None

    if _prov_mc(doc) is None:
        today = doc.get("trading_date")
        for _mt, path in ordered[1:]:
            try:
                alt = read_json_or_none(path)
            except (OSError, ValueError):
                continue
            if not isinstance(alt, dict) or alt.get("trading_date") != today:
                continue
            alt_mc = _prov_mc(alt)
            if alt_mc is None:
                continue
            prov = dict(doc.get("provenance") or {})
            prov["market_context"] = dict(alt_mc)
            prov["market_context_source"] = {
                "file": path.name,
                "scan_mode": alt.get("scan_mode"),
                "created_at_utc": alt.get("created_at_utc"),
            }
            if prov.get("market_regime") is None and alt.get("provenance", {}).get("market_regime"):
                prov["market_regime"] = alt["provenance"]["market_regime"]
            doc = {**doc, "provenance": prov}
            break
    section = build_candidates_section(doc, latest.name, now=now, state_dir=state_dir)
    current_marks = marks or {}
    for key in ("items", "top"):
        for row in section.get(key) or []:
            if not isinstance(row, dict):
                continue
            mark = current_marks.get(str(row.get("symbol") or ""))
            row["current_price"] = _mark_price(mark)
            row["current_price_asof"] = mark.get("asof") if isinstance(mark, dict) else None
            row["current_price_age_min"] = (
                mark.get("age_minutes") if isinstance(mark, dict) else None
            )
            row["current_price_stale"] = mark.get("stale") if isinstance(mark, dict) else None
    return section


def _read_sector_rs(
    observe_root: str | Path | None, now: datetime, *, market: str = "KR"
) -> dict[str, Any]:
    """섹터 RS 스냅샷(sector_rs.v1 — 스캐너 producer 가 영속) 섹션. 화이트리스트 투영·재계산 0.

    honest-blank: 파일 없음 = 스캔 전(정상). broken: 손상/형식 오류. asof age 로 신선도 힌트만
    (candidates freshness 승계 — 스캔 주기 밖 단언 금지).
    """
    path = sector_rs_snapshot_path(observe_root, market=market)
    try:
        doc = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        return {"sectors": [], "market": None, "ref_date": None, "asof": None,
                "age_minutes": None, "freshness": "unknown",
                "blank_reason": None, "error": f"sector_rs 스냅샷 손상: {exc}"[:300]}
    if doc is None:
        return {"sectors": [], "market": None, "ref_date": None, "asof": None,
                "age_minutes": None, "freshness": "unknown",
                "blank_reason": "sector_rs 스냅샷 없음(정상 — 스캔 전).", "error": None}
    raw = doc.get("sectors")
    sectors: list[dict[str, Any]] = []
    for s in raw if isinstance(raw, list) else []:
        if not isinstance(s, dict):
            continue
        sectors.append(
            {
                "sector": str(s.get("sector") or ""),
                "rs_pct": _finite(s.get("rs_pct")),
                "cap_weighted_return_pct": _finite(s.get("cap_weighted_return_pct")),
                "market_return_pct": _finite(s.get("market_return_pct")),
                "rank": s.get("rank"),
                "member_count": s.get("member_count"),
                "is_leading": bool(s.get("is_leading")),
                "is_lagging": bool(s.get("is_lagging")),
            }
        )
    age = _age_minutes(doc.get("asof"), now)
    return {
        "sectors": sectors,
        "market": doc.get("market"),
        "ref_date": doc.get("ref_date"),
        "asof": doc.get("asof"),
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "blank_reason": None if sectors else "sector_rs 스냅샷 비어 있음(분류 데이터 부재).",
        "error": None,
    }


def _read_sector_flow(
    observe_root: str | Path | None, now: datetime, *, market: str = "KR"
) -> dict[str, Any]:
    """섹터 자금흐름 스냅샷(sector_flow.v1 — EOD 배치가 영속) 섹션. 화이트리스트 투영·재계산 0.

    값은 native 단위(source_unit=KIS_TR_PBMN 백만원)를 그대로 투영한다(환산 없음). honest-blank:
    파일 없음 = EOD 배치 전(정상). broken: 손상. covered/총 종목으로 커버리지를 정직 표기.
    """
    from stockbot.markets.kr.market_context.sector_flow import SectorFlowSnapshot

    path = sector_flow_snapshot_path(observe_root, market=market)
    empty: dict[str, Any] = {
        "sectors": [], "market": None, "data_date": None, "asof": None,
        "source_unit": None, "universe_count": None, "covered_count": None,
        "age_minutes": None, "freshness": "unknown",
    }
    try:
        doc = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        return {**empty, "status": "BROKEN", "blank_reason": None,
                "error": f"sector_flow 스냅샷 손상: {exc}"[:300]}
    if doc is None:
        return {**empty, "status": "PENDING",
                "blank_reason": "sector_flow 스냅샷 없음 — 완료세션 EOD 배치 대기 중.",
                "error": None}
    try:
        parsed = SectorFlowSnapshot.from_dict(doc)
    except (ValueError, TypeError, AttributeError) as exc:
        return {**empty, "status": "BROKEN", "blank_reason": None,
                "error": f"sector_flow 스냅샷 계약 위반: {exc}"[:300]}
    raw = doc.get("sectors")
    sectors: list[dict[str, Any]] = []
    for s in raw if isinstance(raw, list) else []:
        if not isinstance(s, dict):
            continue
        sectors.append(
            {
                "sector": str(s.get("sector") or ""),
                "sector_code": str(s.get("sector_code") or ""),
                "foreign_net": _finite(s.get("foreign_net")),
                "institution_net": _finite(s.get("institution_net")),
                "total_net": _finite(s.get("total_net")),
                "symbol_count": s.get("symbol_count"),
                "covered_count": s.get("covered_count"),
                "coverage": _finite(s.get("coverage")),
            }
        )
    age = _age_minutes(parsed.asof, now)
    status = (
        "EMPTY" if parsed.covered_count == 0
        else "PARTIAL" if parsed.covered_count < parsed.universe_count
        else "VALID"
    )
    return {
        "status": status,
        "sectors": sectors,
        "market": parsed.market,
        "data_date": parsed.data_date,
        "asof": parsed.asof,
        "source_unit": parsed.source_unit,
        "universe_count": parsed.universe_count,
        "covered_count": parsed.covered_count,
        "age_minutes": age,
        "freshness": scan_freshness(age),
        "blank_reason": None if sectors else "sector_flow 스냅샷 비어 있음(분류/flow 부재).",
        "error": None,
    }


def _read_intake_summary(observe_dir: str | Path | None, now: datetime) -> dict[str, Any]:
    """전환 요약(scenario_intake_summary.v1 — scenario_intake 가 영속) 섹션. 화이트리스트 투영·재계산 0.

    honest-blank: 파일 없음 = 스캔/큐 적재 전(정상). broken: 손상/형식 오류(사문 유실 방지). 구스키마
    (schema_version 불일치)도 broken 처리 — 형상 드리프트를 라이브 위장하지 않게(sector_rs 리더 동형).
    """
    path = intake_summary_path(observe_dir)
    try:
        doc = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        base = build_intake_funnel_section(None, now=now)
        base["blank_reason"] = None
        base["error"] = f"전환 요약 손상: {exc}"[:300]
        return base
    if doc is None:
        return build_intake_funnel_section(None, now=now)
    if not isinstance(doc, dict) or doc.get("schema_version") != SCENARIO_INTAKE_SUMMARY_SCHEMA:
        base = build_intake_funnel_section(None, now=now)
        base["blank_reason"] = None
        base["error"] = "전환 요약 스키마 불일치(구/미지원 버전)."
        return base
    return build_intake_funnel_section(doc, now=now)


# ── W13 시장 심리 소축(market_sentiment.v1) ────────────────────────────────────────
# 생산자는 둘이고 소비자는 이 섹션 하나다(그 전까지 두 관측은 surface·desk 어디에도 없었다):
#   · AAII 개인투자자 심리 설문(주간) = stockbot/markets/us/sources/aaii_sentiment.py
#     → data/observe/aaii_sentiment.json (분석 워커 ``_run_aaii_sentiment_once`` · KST 목~토 1회)
#   · SPY put/call 비율(세션)        = stockbot/markets/us/sources/alpha_vantage.py
#     → data/us/state/alpha_vantage_put_call_ratio.json (워커 ``_run_alpha_vantage_daily_once``)
# 이 섹션은 **영속 관측 파일 판독만** 한다 — 네트워크 0·자격증명 0·주문 0. 값이 없으면 지어내지
# 않고 "무엇이 없고 누가 언제 만드는가"를 blank_reason 으로 낸다(빈칸을 조용히 0 으로 강등 금지).
# 두 축 모두 **가중 0**(생산자의 decision_weight=0.0) 표시 전용이며 진입·사이징에 쓰지 않는다.
MARKET_SENTIMENT_SCHEMA = "market_sentiment.v1"

#: AAII 신선도 임계(일 · ``week_ending`` 기준) = 생산자 사실 시트와 **같은 상수** 한 개
#: (``aaii_sentiment.FACTS_STALE_AFTER_DAYS``). 같은 설문의 나이를 LLM 사실 시트와 사람 화면이 다른
#: 숫자로 말하면 한쪽은 STALE·한쪽은 LIVE 인 날이 생긴다(판정 이원화) — 임계는 생산자가 소유한다.
AAII_STALE_AFTER_DAYS = FACTS_STALE_AFTER_DAYS

#: put/call 신선도 임계(완료 US 세션 수). 발행 주기가 세션이라 2세션 초과 = 최소 하루 결번이다.
PUT_CALL_STALE_AFTER_SESSIONS = 2

#: 세션 나이를 세는 캘린더 창(일). 이보다 오래된 관측은 세지 않고 곧장 STALE 이다(그 나이는
#: 세션 수가 아니라 날짜로 읽는 것이 정직하다).
_PUT_CALL_SESSION_LOOKBACK_DAYS = 30

#: put/call 관측 스키마 문자열의 **로컬 사본**. SSOT =
#: ``stockbot.markets.us.sources.alpha_vantage.ALPHA_VANTAGE_PUT_CALL_SCHEMA`` 이지만 KR 러너의
#: 표면 export 가 미장 코어를 import 하면 프로세스 경계가 흐려지므로 값만 복제한다 — 두 상수가
#: 갈리는 드리프트는 ``tests/unit/test_surface_market_sentiment.py`` 가 직접 대조해 red 로 잡는다.
_PUT_CALL_SCHEMA = "alpha_vantage_put_call_ratio.v1"

_AAII_MISSING_REASON = (
    # 사용자 화면에 그대로 실리는 문장 — 함수명·env 플래그 같은 운영 식별자는 넣지 않는다(§4 규약).
    "AAII 관측 파일 없음 — 분석 워커가 주 1회(KST 목~토) 만든다. 발행처 약관을 확인하기 전에는 "
    "수집이 꺼져 있고, 약관 확인은 시스템 화면의 요청사항에 올라간다."
)
_PUT_CALL_MISSING_REASON = (
    "SPY put/call 관측 파일 없음 — 분석 워커의 일간 슬롯(_run_alpha_vantage_daily_once)이 만든다. "
    "ALPHA_VANTAGE_API_KEY 미배선이거나 첫 수집 전이다."
)


def _sentiment_status(*blocks: dict[str, Any]) -> str:
    """하위 블록 상태의 **보수적** 결합. 하나라도 모르면 전체가 안다고 말하지 않는다."""
    states = [str(block.get("status") or "MISSING") for block in blocks]
    if all(state == "MISSING" for state in states):
        return "MISSING"
    if any(state == "MISSING" for state in states):
        return "DEGRADED"
    if any(state == "STALE" for state in states):
        return "STALE"
    return "LIVE"


def _iso_date_age_days(value: Any, *, now: datetime) -> int | None:
    """``YYYY-MM-DD`` → 오늘(UTC) 기준 경과 일수. 날짜가 아니면 None(모름을 0 으로 접지 않는다)."""
    try:
        observed = date.fromisoformat(str(value or "").strip())
    except ValueError:
        return None
    return (now.astimezone(UTC).date() - observed).days


def _aaii_sentiment_block(raw: Any, *, now: datetime) -> dict[str, Any]:
    """AAII 관측 payload → 계약 소블록(값 없으면 수치는 None 이고 사유가 남는다).

    ``regime`` 은 생산자가 라벨을 만들지 않으므로(``derive_sentiment`` 는 값·창 길이·표본 수만
    낸다 — 역발상 임계가 이 저장소에서 측정된 적이 없다: UNMEASURED_PRIOR) **항상 None** 이다.
    여기서 임계를 지어내 라벨을 만들지 않는다.
    """
    block: dict[str, Any] = {
        "week_ending": None,
        "bullish": None,
        "neutral": None,
        "bearish": None,
        "bull_bear_spread": None,
        "regime": None,
        "status": "MISSING",
        "blank_reason": _AAII_MISSING_REASON,
        "source": AAII_SENTIMENT_SCHEMA,
    }
    if raw is JsonStateRead.MISSING or raw is None:
        return block
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        block["blank_reason"] = (
            "AAII 관측 파일을 읽지 못했다(손상 또는 접근 거부) — 빈 관측으로 강등하지 않는다."
        )
        return block
    schema = str(raw.get("schema") or "")
    if schema != AAII_SENTIMENT_SCHEMA:
        block["blank_reason"] = (
            f"AAII 관측 스키마 불일치({schema or '없음'} != {AAII_SENTIMENT_SCHEMA}) — "
            "구/미지원 버전이라 읽지 않는다."
        )
        return block
    latest = raw.get("latest")
    if not isinstance(latest, dict):
        block["blank_reason"] = str(
            raw.get("blank_reason")
            or "AAII 관측에 최신 주간 행이 없다(수집은 됐으나 표에서 유효 행을 얻지 못했다)."
        )
        return block
    week_ending = str(raw.get("as_of") or latest.get("reported_date") or "").strip() or None
    block.update({
        "week_ending": week_ending,
        "bullish": _finite(latest.get("bullish_pct")),
        "neutral": _finite(latest.get("neutral_pct")),
        "bearish": _finite(latest.get("bearish_pct")),
        "bull_bear_spread": _finite(latest.get("bull_bear_spread")),
        "status": "LIVE",
        "blank_reason": None,
    })
    age_days = _iso_date_age_days(week_ending, now=now)
    if age_days is None:
        block["status"] = "STALE"
        block["blank_reason"] = (
            f"설문 보고일이 날짜가 아니다({week_ending!r}) — 신선도를 판정할 수 없어 "
            "LIVE 로 읽지 않는다."
        )
    elif age_days > AAII_STALE_AFTER_DAYS:
        block["status"] = "STALE"
        block["blank_reason"] = (
            f"최신 설문이 {age_days}일 전이다(기준 {int(AAII_STALE_AFTER_DAYS)}일) — "
            "현재 심리로 읽지 말 것."
        )
    return block


def _completed_us_sessions_since(observed: date, *, now: datetime) -> int | None:
    """``observed`` 이후 **완료된** US 정규 세션 수. 창(30일) 밖이면 None(세지 않고 날짜로 읽는다).

    캘린더·세션 커널은 저장소 SSOT 를 그대로 쓴다(``trade.shared.us_calendar`` 규칙 캘린더 +
    ``trade.shared.us_session`` 순수 커널) — 여기서 휴장·조기폐장을 다시 정의하지 않는다.
    """
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from stockbot.markets.us.calendar.us_session import ET, latest_completed_us_session

    today = now.astimezone(ET).date()
    start = today - timedelta(days=_PUT_CALL_SESSION_LOOKBACK_DAYS)
    if observed < start:
        return None
    calendar = UsTradingCalendar()
    days = calendar.trading_days_between(start, today)
    early = frozenset(day for day in days if calendar.is_early_close_day(day))
    latest = latest_completed_us_session(now, days, early_close_days=early)
    if latest is None:
        return None
    return sum(1 for day in days if observed < day <= latest)


def _put_call_block(raw: Any, *, now: datetime, symbol: str = "SPY") -> dict[str, Any]:
    """SPY put/call 관측 payload → 계약 소블록. 세션 미확정은 LIVE 로 읽지 않는다."""
    wanted = symbol.strip().upper()
    block: dict[str, Any] = {
        "session_date": None,
        "symbol": wanted,
        "ratio_full_chain": None,
        "by_expiration": [],
        "status": "MISSING",
        "blank_reason": _PUT_CALL_MISSING_REASON,
        "source": _PUT_CALL_SCHEMA,
    }
    if raw is JsonStateRead.MISSING or raw is None:
        return block
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        block["blank_reason"] = (
            "put/call 관측 파일을 읽지 못했다(손상 또는 접근 거부) — 빈 관측으로 강등하지 않는다."
        )
        return block
    schema = str(raw.get("schema") or "")
    if schema != _PUT_CALL_SCHEMA:
        block["blank_reason"] = (
            f"put/call 관측 스키마 불일치({schema or '없음'} != {_PUT_CALL_SCHEMA}) — "
            "구/미지원 버전이라 읽지 않는다."
        )
        return block
    symbols = raw.get("symbols")
    row = symbols.get(wanted) if isinstance(symbols, dict) else None
    if not isinstance(row, dict):
        block["blank_reason"] = (
            f"{wanted} 는 이번 회차 수집 대상이 아니었거나 수집에 실패했다"
            f"(관측 시각 {raw.get('generated_at_utc') or '미상'})."
        )
        return block
    rows: list[dict[str, Any]] = []
    for entry in row.get("by_expiration") or []:
        if not isinstance(entry, dict):
            continue
        expiration = str(entry.get("date") or "").strip()
        ratio = _finite(entry.get("value"))
        if expiration and ratio is not None:
            rows.append({"expiration": expiration, "ratio": ratio})
    session_date = str(row.get("session_date") or "").strip() or None
    block.update({
        "session_date": session_date,
        "ratio_full_chain": _finite(row.get("put_call_ratio_full_chain")),
        "by_expiration": rows,
        "status": "LIVE",
        "blank_reason": None,
    })
    if session_date is None:
        # 발행처가 날짜 대신 "latest" 를 echo 한 회차(생산자 session_date_reason). as-of 를 모르면
        # 신선도를 말할 수 없다 — 모르는 것을 LIVE 로 접지 않는다.
        block["status"] = "STALE"
        block["blank_reason"] = str(
            row.get("session_date_reason")
            or "발행처가 세션 날짜를 확정하지 않았다 — 신선도를 판정할 수 없다."
        )
        return block
    try:
        observed = date.fromisoformat(session_date)
    except ValueError:
        block["status"] = "STALE"
        block["blank_reason"] = (
            f"세션 날짜가 날짜 형식이 아니다({session_date!r}) — 신선도를 판정할 수 없다."
        )
        return block
    behind = _completed_us_sessions_since(observed, now=now)
    if behind is None:
        block["status"] = "STALE"
        block["blank_reason"] = (
            f"관측 세션 {session_date} 이 최근 {_PUT_CALL_SESSION_LOOKBACK_DAYS}일 창 밖이다 — "
            "일간 슬롯이 멈춰 있다."
        )
    elif behind > PUT_CALL_STALE_AFTER_SESSIONS:
        block["status"] = "STALE"
        block["blank_reason"] = (
            f"관측 세션 {session_date} 이후 완료 세션이 {behind}개다"
            f"(기준 {PUT_CALL_STALE_AFTER_SESSIONS}개) — 현재 세션 심리로 읽지 말 것."
        )
    return block


def build_market_sentiment_section(
    aaii_raw: Any, put_call_raw: Any, *, now: datetime
) -> dict[str, Any]:
    """두 관측 payload → ``market_sentiment.v1`` 섹션(순수 — IO 는 호출자가 한다)."""
    aaii = _aaii_sentiment_block(aaii_raw, now=now)
    put_call = _put_call_block(put_call_raw, now=now)
    observed = [
        moment
        for moment in (
            _parse_iso(aaii_raw.get("fetched_at_utc")) if isinstance(aaii_raw, dict) else None,
            _parse_iso(put_call_raw.get("generated_at_utc"))
            if isinstance(put_call_raw, dict)
            else None,
        )
        if moment is not None
    ]
    reasons = [
        str(block["blank_reason"]) for block in (aaii, put_call) if block.get("blank_reason")
    ]
    return {
        "schema_version": MARKET_SENTIMENT_SCHEMA,
        # 섹션 as-of = **관측 자체가 갱신된 시각** 중 최신(export 시각이 아니다). 둘 다 없으면
        # None 이고, 그때는 봉투(_section_as_of)가 스냅샷 컷오프를 채운다.
        "as_of": (
            max(observed).astimezone(UTC).isoformat().replace("+00:00", "Z")
            if observed
            else None
        ),
        "status": _sentiment_status(aaii, put_call),
        "blank_reason": " · ".join(reasons) or None,
        "aaii": aaii,
        "put_call": put_call,
    }


def _read_market_sentiment(
    observe_dir: str | Path, us_state_dir: Path | None, *, now: datetime
) -> dict[str, Any]:
    """AAII(국장 observe) + SPY put/call(미장 state) durable 판독 → 심리 섹션.

    미장 루트는 ``us_context_roots`` 파생(``<data>/us/state``)이고 경로는 전부
    ``trade.shared.paths`` 헬퍼로만 만든다(하드코딩 금지). 판독은 fail-safe 판독기라 부재와 손상을
    구분해 각각 다른 사유로 낸다 — 손상을 "관측 없음"으로 접으면 화면이 거짓 정상을 본다.
    """
    aaii_raw = read_json_state(aaii_sentiment_path(observe_dir))
    put_call_raw: Any = JsonStateRead.MISSING
    if us_state_dir is not None:
        put_call_raw = read_json_state(alpha_vantage_state_path(us_state_dir, "put_call_ratio"))
    return build_market_sentiment_section(aaii_raw, put_call_raw, now=now)


# ── 오케스트레이터(durable 소스 → 스냅샷 1개 atomic export) ──────────────────────────


# ── 벤치마크 레이스 보드 (owner 2026-08-02 · 포트폴리오 운용 봇 전환 1단계) ────────────────────
# 요구: *"우리 봇 vs 워런 버핏(버크셔) vs 캐시 우드(ARK) vs 지수 — 수익률 레이스"*.
# 소스 = Yahoo 일봉 4심볼(BRK-B·ARKK·^GSPC·^IXIC) + **로컬 지수 캐시**(코스피/코스닥 · 네트워크 0)
# + 청산 원장(봇 실현 자본곡선). 조립·정규화는 `stockbot/analysis/benchmark_race.py` 소관이고
# 여기는 TTL·주입·투영만 한다.
#
# ⚠️ TTL 6시간 = **일봉 축의 갱신 주기**다(하루 몇 번이면 충분). 다른 실시간 축이 쓰는 세션 절전
# 게이트(`_live_ttl_sec`)는 여기에 **걸지 않는다**: ①그 게이트는 TTL 을 늘리기만 하므로(off-session
# 1800s < 21600s) 6시간 축에는 애초에 무효고 ②이 보드는 미국 일봉이 마감되는 **한국 새벽**에
# 갱신돼야 한다 — 국장 세션을 조건으로 걸면 밤사이 확정된 종가를 다음 개장까지 못 받는다.
# ⚠️ 봇 축의 분모(명목자본)는 shadow 사이징 SSOT 에서만 온다(아래 `_shadow_equity_base_or_none`) —
# 여기서 상수로 지어내지 않는다. 확보 실패 = 봇 축만 honest blank(벤치마크 축은 그대로 산다).
_BENCHMARK_RACE_TTL_SEC = 21600.0     # 6h
_benchmark_race_cache: dict[str, Any] = {"at_mono": None, "section": None}
_benchmark_race_provider: Any = None


def _shadow_equity_base_or_none(settings: Any) -> float | None:
    """shadow 명목자본(= 봇 자본곡선의 분모). SSOT = ``shadow_lifecycle`` 의 사이징 컨텍스트.

    지연 import 다 — 이 모듈은 대시보드도 import 하는데 shadow 런타임 그래프를 항상 끌고 올
    이유가 없고, 이 값은 네트워크 보강 경로에서만 쓰인다. 실패 = None(호출자가 사유 표기).
    """
    try:
        from stockbot.app.runtime.shadow_lifecycle import load_shadow_sizing_context

        equity = _finite(load_shadow_sizing_context(settings).account_equity)
    except Exception as exc:
        log.debug("benchmark_equity_base_failed", extra={"error": repr(exc)[:120]})
        return None
    return equity if equity is not None and equity > 0.0 else None


def _race_curve_row(curve: Any) -> dict[str, Any]:
    """``RaceCurve`` → 스냅샷 행. 값이 없어도 **행과 사유는 남는다**(빈칸을 숨기지 않는다)."""
    return {
        "key": curve.key,
        "name": curve.name,
        "kind": curve.kind,
        "basis": curve.basis,
        "source": curve.source,
        "points": [{"date": p.date, "value": p.value} for p in curve.points],
        # n_points = 실린 점 수 · n_observations = 원 관측 수(주 단위 다운샘플을 숨기지 않는다).
        "n_points": curve.n_points,
        "n_observations": curve.n_observations,
        "first_date": curve.first_date,
        "last_date": curve.last_date,
        # anchored=False = 공통 출발선 밖(자기 시작일 기준 100) — 같은 레이스인 척하지 않는다.
        "anchored": curve.anchored,
        "ret_1m": curve.ret_1m,
        "ret_3m": curve.ret_3m,
        "ret_1y": curve.ret_1y,
        "ann_pct": curve.ann_pct,
        "coverage_days": curve.coverage_days,
        # 봇 축 전용 진단(벤치마크 축은 None) — 표본이 얼마나 얇은지 화면이 그대로 안다.
        "n_closed_trades": curve.n_closed_trades,
        "net_available": curve.net_available,
        "equity_base_krw": curve.equity_base_krw,
        "fetched_at_utc": curve.fetched_at_utc,
        "blank_reason": curve.blank_reason,
    }


def _benchmark_race_section(snapshot: Any) -> dict[str, Any]:
    """``BenchmarkRaceSnapshot`` → ``benchmark_race`` 섹션."""
    from stockbot.analysis.benchmark_race import BENCHMARK_RACE_SCHEMA

    series = [_race_curve_row(curve) for curve in snapshot.curves]
    has_any = any(row["points"] for row in series)
    return {
        "schema": BENCHMARK_RACE_SCHEMA,
        "status": "OBSERVED" if has_any else "EMPTY",
        "series": series,
        "anchor_date": snapshot.anchor_date,
        "window_days": snapshot.window_days,
        "source": "yahoo+local_index_cache+trade_events",
        "fetched_at_utc": snapshot.as_of,
        "as_of": snapshot.as_of,
        "blank_reason": snapshot.blank_reason,
    }


def _benchmark_race_blank(reason: str, *, status: str = "EMPTY") -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    return {
        "schema": "benchmark_race.v1",
        "status": status,
        "series": [],
        "anchor_date": None,
        "window_days": None,
        "source": "yahoo+local_index_cache+trade_events",
        "fetched_at_utc": None,
        "as_of": None,
        "blank_reason": reason,
    }


def _benchmark_race_live(
    settings: Any,
    provider: Any = None,
    *,
    ledger_dir: Path | str | None = None,
    state_dir: Path | str | None = None,
    mode_label: str | None = None,
) -> dict[str, Any]:
    """벤치마크 레이스 섹션(봇·버핏·캐시우드·지수 수익률 곡선). TTL 캐시·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 모듈 싱글턴을 1회 조립한다 — 매 export
    마다 새로 만들면 provider 가 들고 있는 **마지막 포착 일봉도 함께 버려진다**(Yahoo 한 번 실패에
    보드가 통째로 빈다).
    """
    global _benchmark_race_provider

    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _benchmark_race_cache["at_mono"]
    if use_cache and at is not None and (now_mono - at) < _BENCHMARK_RACE_TTL_SEC:
        cached: dict[str, Any] | None = _benchmark_race_cache["section"]
        if cached is not None:
            return cached

    if provider is None:
        if _benchmark_race_provider is None:
            try:
                from stockbot.analysis.benchmark_race import BenchmarkRaceProvider

                _benchmark_race_provider = BenchmarkRaceProvider(
                    yahoo_daily_fetch=_fetch_yahoo_daily_charts_once,
                    state_dir=state_dir,
                    ledger_dir=ledger_dir,
                    equity_base_krw=_shadow_equity_base_or_none(settings),
                    mode_label=mode_label,
                    # KP-2: 자본곡선 원장 루트 = env 해석 SSOT — writer(runner)와 reader 가
                    # DATA_LEARNING_DIR 오버라이드 시에도 같은 경로를 본다(승격 조용한 불발 방지).
                    learning_dir=resolve_learning_dir(settings),
                )
            except Exception as exc:
                log.debug("benchmark_race_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _benchmark_race_blank(f"레이스 보드 provider 조립 실패({type(exc).__name__}).")
        provider = _benchmark_race_provider

    try:
        section = _benchmark_race_section(provider.snapshot())
    except Exception as exc:  # provider 는 축별 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
        log.debug("benchmark_race_failed", extra={"error": repr(exc)[:120]})
        return _benchmark_race_blank(f"레이스 보드 조립 실패({type(exc).__name__}).")

    if use_cache:
        _benchmark_race_cache.update(at_mono=now_mono, section=section)
    return section


# ── KR 매크로 축 (ECOS · 한국은행 OpenAPI) ────────────────────────────────────────────────
# 소스 = ECOS StatisticSearch 9지표(기준금리·국고 3/10년·원달러·M2·CPI·근원CPI·제조업 BSI·선행지수
# 순환변동치). 지표 코드는 lead 실호출 검증(2026-08-02)을 통과한 것만 싣는다. 조립·파싱·파생은
# `stockbot/markets/kr/sources/ecos_macro.py` 소관이고 여기는 TTL·키 주입·투영만 한다.
#
# ⚠️ TTL 6시간 = 이 축의 최고 해상도가 **일별**이기 때문이다(월별이 5축). 세션 절전 게이트
# (`_live_ttl_sec`)는 걸지 않는다 — 그 게이트는 TTL 을 늘리기만 하므로(off-session 1800s < 21600s)
# 6시간 축엔 애초에 무효다(benchmark_race 와 동일한 이유).
# ⚠️ **키는 이 함수가 settings 에서 꺼내 provider 의 fetch 클로저로만 넘긴다** — 섹션·로그·예외
# 어디에도 키가 실리지 않는다(`build_ecos_fetch` 가 예외 메시지를 클래스명+상태로 깎는다).
# ⚠️ 키가 없을 때의 NOT_CONFIGURED 섹션은 **TTL 캐시에 넣지 않는다**: env 에 키가 영속된 뒤
# 6시간 동안 "미설정"이 굳어버리면 대표님이 키를 넣고도 빈 화면을 보게 된다(네트워크 0이라 재판정
# 비용도 없다).
_MACRO_KR_TTL_SEC = 21600.0     # 6h
_macro_kr_cache: dict[str, Any] = {"at_mono": None, "section": None}
_macro_kr_provider: Any = None


def _macro_indicator_row(indicator: Any) -> dict[str, Any]:
    """``MacroIndicator`` → 스냅샷 행. 값이 없어도 **행과 사유는 남는다**."""
    return {
        "key": indicator.key,
        "name": indicator.name,
        "value": indicator.value,
        "prev": indicator.prev,
        "change": indicator.change,
        "change_pct": indicator.change_pct,
        # unit/item_name = **한국은행이 붙인 이름 그대로**(우리 상수가 아니다 — 신원 provenance).
        "unit": indicator.unit,
        "item_name": indicator.item_name,
        "freq": indicator.freq,
        "asof": indicator.asof,
        "prev_asof": indicator.prev_asof,
        "series": [{"t": p.t, "v": p.v} for p in indicator.series],
        # n_observations = 다운샘플 전 원 관측 수(해상도 축소를 숨기지 않는다).
        "n_observations": indicator.n_observations,
        "source": indicator.source,
        "blank_reason": indicator.blank_reason,
    }


def _macro_derived_row(derived: Any) -> dict[str, Any]:
    """``MacroDerived`` → 스냅샷 행(장단기 스프레드·CPI 전년동월비)."""
    return {
        "key": derived.key,
        "name": derived.name,
        "value": derived.value,
        "prev": derived.prev,
        "change": derived.change,
        "unit": derived.unit,
        "asof": derived.asof,
        "prev_asof": derived.prev_asof,
        "series": [{"t": p.t, "v": p.v} for p in derived.series],
        "n_observations": derived.n_observations,
        "blank_reason": derived.blank_reason,
    }


def _macro_kr_section(snapshot: Any) -> dict[str, Any]:
    """``EcosMacroSnapshot`` → ``macro_kr`` 섹션."""
    from stockbot.markets.kr.sources.ecos_macro import ECOS_MACRO_SCHEMA, ECOS_SOURCE

    return {
        "schema": ECOS_MACRO_SCHEMA,
        "status": snapshot.status,
        "indicators": [_macro_indicator_row(item) for item in snapshot.indicators],
        "derived": {
            key: _macro_derived_row(value) for key, value in snapshot.derived.items()
        },
        "source": ECOS_SOURCE,
        "fetched_at_utc": snapshot.as_of,
        "as_of": snapshot.as_of,
        "blank_reason": snapshot.blank_reason,
    }


def _macro_kr_blank(reason: str, *, status: str = "EMPTY") -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    return {
        "schema": "macro_kr.v1",
        "status": status,
        "indicators": [],
        "derived": {},
        "source": "ecos",
        "fetched_at_utc": None,
        "as_of": None,
        "blank_reason": reason,
    }


def _macro_kr_live(settings: Any, provider: Any = None) -> dict[str, Any]:
    """KR 매크로 섹션(ECOS 9지표 + 파생). TTL 캐시·fail-soft·키 미설정 정직 표기.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 모듈 싱글턴을 1회 조립한다 — 매 export
    마다 새로 만들면 6시간 축이 매번 9콜을 다시 쏜다(ECOS 는 3분 300콜에서 30분 차단).
    """
    global _macro_kr_provider

    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _macro_kr_cache["at_mono"]
    if use_cache and at is not None and (now_mono - at) < _MACRO_KR_TTL_SEC:
        cached: dict[str, Any] | None = _macro_kr_cache["section"]
        if cached is not None:
            return cached

    if provider is None:
        from stockbot.markets.kr.sources.ecos_macro import (
            NOT_CONFIGURED_REASON,
            STATUS_NOT_CONFIGURED,
        )

        api_key = (settings.get("BOK_API_KEY", "") or "").strip()
        if not api_key:
            # 캐시하지 않는다(위 주석) — 키가 영속되는 순간 다음 export 가 바로 살아난다.
            return _macro_kr_blank(NOT_CONFIGURED_REASON, status=STATUS_NOT_CONFIGURED)
        if _macro_kr_provider is None:
            try:
                from stockbot.markets.kr.sources.ecos_macro import (
                    EcosMacroProvider,
                    build_ecos_fetch,
                )

                _macro_kr_provider = EcosMacroProvider(fetch=build_ecos_fetch(api_key))
            except Exception as exc:
                log.debug("macro_kr_provider_build_failed", extra={"error": type(exc).__name__})
                return _macro_kr_blank(f"매크로 provider 조립 실패({type(exc).__name__}).")
        provider = _macro_kr_provider

    try:
        section = _macro_kr_section(provider.snapshot())
    except Exception as exc:  # provider 는 축별 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
        # ⚠️ 예외 **메시지를 싣지 않는다**: 이 경로의 예외에 요청 URL(=키)이 섞일 수 있다.
        log.debug("macro_kr_failed", extra={"error": type(exc).__name__})
        return _macro_kr_blank(f"매크로 축 조립 실패({type(exc).__name__}).")

    if use_cache:
        _macro_kr_cache.update(at_mono=now_mono, section=section)
    return section


# ── 관세청 순별(10일 단위) 수출입 실적 ────────────────────────────────────────────────
# 소스 = 관세청 OpenAPI 4종(수출/수입 × 품목/국가). 반도체 수출 순별 전년동기비가 헤드라인이고,
# 수입 반도체장비는 설비투자 프록시다. 조립·파싱·전년비·구간 의미 판정은
# `stockbot/markets/kr/sources/customs_trade.py` 소관이고 여기는 TTL·키 주입·투영만 한다.
#
# ⚠️ TTL 12시간 = 이 축의 최고 해상도가 **순별(월 3회)** 이기 때문이다. 공표는 11일·21일·익월 1일이라
# 12시간 주기면 공표 당일 안에 반드시 잡힌다(그보다 잦은 갱신은 같은 값을 다시 받아올 뿐이다).
# ⚠️ **키는 이 함수가 settings 에서 꺼내 provider 의 fetch 클로저로만 넘긴다** — 섹션·로그·예외
# 어디에도 키가 실리지 않는다(`build_customs_fetch` 가 예외 메시지를 클래스명+상태로 깎는다).
# ⚠️ 키가 없을 때의 NOT_CONFIGURED 섹션은 **TTL 캐시에 넣지 않는다**: env 에 키가 영속된 뒤 12시간
# 동안 "미설정"이 굳어버리면 대표님이 키를 넣고도 빈 화면을 보게 된다(macro_kr 과 같은 계약).
_CUSTOMS_TRADE_TTL_SEC = 43200.0     # 12h
_customs_trade_cache: dict[str, Any] = {"at_mono": None, "section": None}
_customs_trade_provider: Any = None


def _customs_slot_row(row: Any) -> dict[str, Any]:
    """``SlotRow`` → 스냅샷 행(품목/국가 1칸). 값이 없어도 **행과 사유는 남는다**."""
    return {
        "code": row.code,
        # label 이 None = 조사에서 확인 못 한 슬롯이다(지어내지 않는다). label_status 가 그 정체를 말한다.
        "label": row.label,
        "label_status": row.label_status,
        # field = 응답에서 **관측된** 실제 태그명(itemUsdAmt01 …). 첫 라이브에서 스펙 대조에 쓴다.
        "field": row.field,
        "value": row.value,
        "prior_value": row.prior_value,
        "yoy_pct": row.yoy_pct,
        "is_total": row.is_total,
        # rank = 라벨이 확인된 비-총계 슬롯만 매긴다(총계를 국가·품목과 섞어 1위로 만들지 않는다).
        "rank": row.rank,
        "blank_reason": row.blank_reason,
    }


def _customs_dataset_row(observation: Any) -> dict[str, Any]:
    """``DatasetObservation`` → 스냅샷 데이터셋 1블록(축별 실패 격리 단위)."""
    from stockbot.markets.kr.sources.customs_trade import period_note

    return {
        "key": observation.key,
        "name": observation.name,
        "flow": observation.flow,
        "dimension": observation.dimension,
        "status": observation.status,
        "period_year": observation.period_year,
        "period_month": observation.period_month,
        # period_slot = priodDt **원문 토큰**(실측 확정: 누적 범위 문자열 "01~10"/"01~20"/"01~<말일>").
        # 번역하지 않고 원문을 관통한다 — 전년비 슬롯 매칭 키이기도 하다.
        "period_slot": observation.period_slot,
        "period_label": observation.period_label,
        "prior_period_label": observation.prior_period_label,
        "period_semantics": observation.period_semantics,
        "period_semantics_reason": observation.period_semantics_reason,
        "period_note": period_note(observation.period_semantics),
        "rows": [_customs_slot_row(row) for row in observation.rows],
        "field_prefix": observation.field_prefix,
        "n_records": observation.n_records,
        "n_prior_records": observation.n_prior_records,
        # totalCount > n_records 면 응답 잘림 의심 — 숨기지 않고 그대로 노출한다.
        "total_count": observation.total_count,
        "slots_by_month": dict(observation.slots_by_month),
        "blank_reason": observation.blank_reason,
    }


def _customs_highlight_row(item: Any) -> dict[str, Any]:
    """``TradeHighlight`` → 1면 지표 1행(반도체 수출 등)."""
    return {
        "key": item.key,
        "name": item.name,
        "dataset_key": item.dataset_key,
        "slot": item.slot,
        "label": item.label,
        "label_status": item.label_status,
        "value": item.value,
        "prior_value": item.prior_value,
        "yoy_pct": item.yoy_pct,
        "unit": item.unit,
        "period_label": item.period_label,
        "prior_period_label": item.prior_period_label,
        "period_semantics": item.period_semantics,
        "blank_reason": item.blank_reason,
    }


def _customs_trade_section(snapshot: Any) -> dict[str, Any]:
    """``CustomsTradeSnapshot`` → ``customs_trade`` 섹션."""
    from stockbot.markets.kr.sources.customs_trade import (
        CUSTOMS_SOURCE,
        CUSTOMS_TRADE_SCHEMA,
        period_note,
    )

    return {
        "schema": CUSTOMS_TRADE_SCHEMA,
        "status": snapshot.status,
        "unit": snapshot.unit,
        # 구간 의미(누적/이산)는 **데이터로 판정**하고 근거 문자열을 같이 싣는다 — 화면이 "이 숫자가
        # 어느 기간인지"를 우리 가정이 아니라 관측 근거로 읽는다.
        "period_semantics": snapshot.period_semantics,
        "period_semantics_reason": snapshot.period_semantics_reason,
        "period_note": period_note(snapshot.period_semantics),
        "headline": (
            _customs_highlight_row(snapshot.headline) if snapshot.headline is not None else None
        ),
        "highlights": [_customs_highlight_row(item) for item in snapshot.highlights],
        "datasets": [_customs_dataset_row(item) for item in snapshot.datasets],
        "source": CUSTOMS_SOURCE,
        "fetched_at_utc": snapshot.as_of,
        "as_of": snapshot.as_of,
        "blank_reason": snapshot.blank_reason,
    }


def _customs_trade_blank(reason: str, *, status: str = "EMPTY") -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    return {
        "schema": "customs_trade.v1",
        "status": status,
        "unit": "천달러",
        "period_semantics": "UNDETERMINED",
        "period_semantics_reason": None,
        "period_note": None,
        "headline": None,
        "highlights": [],
        "datasets": [],
        "source": "customs_kcs",
        "fetched_at_utc": None,
        "as_of": None,
        "blank_reason": reason,
    }


def _customs_trade_live(settings: Any, provider: Any = None) -> dict[str, Any]:
    """관세청 순별 수출입 섹션. TTL 캐시·fail-soft·키 미설정 정직 표기.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 모듈 싱글턴을 1회 조립한다 — 매 export
    마다 새로 만들면 12시간 축이 매번 8콜(데이터셋 4 × 당해/전년 2)을 다시 쏜다.
    """
    global _customs_trade_provider

    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _customs_trade_cache["at_mono"]
    if use_cache and at is not None and (now_mono - at) < _CUSTOMS_TRADE_TTL_SEC:
        cached: dict[str, Any] | None = _customs_trade_cache["section"]
        if cached is not None:
            return cached

    if provider is None:
        from stockbot.markets.kr.sources.customs_trade import (
            NOT_CONFIGURED_REASON,
            STATUS_NOT_CONFIGURED,
        )

        api_key = (settings.get("CUSTOMS_API_KEY", "") or "").strip()
        if not api_key:
            # 캐시하지 않는다(위 주석) — 키가 영속되는 순간 다음 export 가 바로 살아난다.
            return _customs_trade_blank(NOT_CONFIGURED_REASON, status=STATUS_NOT_CONFIGURED)
        if _customs_trade_provider is None:
            try:
                from stockbot.markets.kr.sources.customs_trade import (
                    CustomsTradeProvider,
                    build_customs_fetch,
                )

                _customs_trade_provider = CustomsTradeProvider(
                    fetch=build_customs_fetch(api_key)
                )
            except Exception as exc:
                log.debug(
                    "customs_trade_provider_build_failed", extra={"error": type(exc).__name__}
                )
                return _customs_trade_blank(f"수출입 provider 조립 실패({type(exc).__name__}).")
        provider = _customs_trade_provider

    try:
        section = _customs_trade_section(provider.snapshot())
    except Exception as exc:  # provider 는 축별 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
        # ⚠️ 예외 **메시지를 싣지 않는다**: 이 경로의 예외에 요청 URL(=키)이 섞일 수 있다.
        log.debug("customs_trade_failed", extra={"error": type(exc).__name__})
        return _customs_trade_blank(f"수출입 축 조립 실패({type(exc).__name__}).")

    if use_cache:
        _customs_trade_cache.update(at_mono=now_mono, section=section)
    return section


def _read_source_health(state_dir: Path) -> dict[str, Any]:
    raw = read_json_or_none(state_dir / "desk_source_health.json")
    if not isinstance(raw, dict) or raw.get("schema") != "desk_source_health.v1":
        return {
            "schema": "desk_source_health.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "error": None,
            "blank_reason": "source health snapshot 없음",
        }
    sources = raw.get("sources")
    rows = (
        [dict(row) for row in sources.values() if isinstance(row, dict)]
        if isinstance(sources, dict)
        else []
    )
    # 행 분류는 **여기서** 한다: "이 결과가 실데이터였나"의 어휘는 store 계약이 소유하고
    # (:func:`is_data_bearing_status`), 화면이 상태 문자열을 다시 파싱하면 같은 판정이 두 벌이 된다.
    problem_rows: list[str] = []
    ok_count = 0
    blank_count = 0
    for row in rows:
        stalled = bool(row.get("stalled"))
        failed = bool(row.get("error_code") or row.get("error"))
        bearing = is_data_bearing_status(row.get("status"))
        row["data_bearing"] = bearing
        if stalled or failed:
            problem_rows.append(str(row.get("source") or "UNKNOWN"))
        elif bearing:
            ok_count += 1
        else:
            blank_count += 1
    # 한 소스가 멈췄거나(lease 만료 RUNNING) 실패했는데 섹션이 OBSERVED 로 나가면 section_health 가
    # LIVE 로 떨어져 화면 전역이 "전 구획 정상 관측"이라고 말한다(§3-O② 조용한 폴백). 그 경우
    # PARTIAL 로 승격해 사유를 함께 싣는다 — error 로 올리지는 않는다(섹션 판독 자체는 성공했다).
    partial_reason = (
        f"소스 {len(problem_rows)}개가 실패·정지 상태입니다: {', '.join(sorted(problem_rows))}"
        if problem_rows else None
    )
    return {
        "schema": "desk_source_health.v1",
        "status": ("PARTIAL" if problem_rows else "OBSERVED") if rows else "EMPTY",
        "as_of": raw.get("updated_at_utc"),
        "rows": rows,
        "error": None,
        "blank_reason": None if rows else "source health 행 없음",
        # additive 집계(화면이 평시에 압축 표기할 수 있게 — 재계산 0)
        "source_count": len(rows),
        "ok_count": ok_count,
        "blank_count": blank_count,
        "problem_count": len(problem_rows),
        "problem_sources": sorted(problem_rows),
        "partial_reason": partial_reason,
    }


def _read_watchlist_disclosures(observe_dir: Path) -> dict[str, Any]:
    """Project the fast watchlist receipt feed and attach only identity-matched LLM digests."""
    def _count(value: object) -> int:
        return value if isinstance(value, int) and not isinstance(value, bool) and value >= 0 else 0

    raw = read_json_or_none(watchlist_disclosures_path(observe_dir))
    if not isinstance(raw, dict) or raw.get("schema_version") != "watchlist_disclosures.v1":
        return {
            "schema": "watchlist_disclosures.v1",
            "status": "UNAVAILABLE",
            "as_of": None,
            "rows": [],
            "recent_24h_count": 0,
            "new_in_this_poll": 0,
            "watchlist_coverage": {},
            "source_status": {},
            "error": None,
            "blank_reason": "관심종목 공시 감시 스냅샷 없음",
        }
    cache_dir = observe_dir / "dart_analysis_cache"
    rows: list[dict[str, Any]] = []
    for source in raw.get("rows") or []:
        if not isinstance(source, dict):
            continue
        row = {
            key: source.get(key)
            for key in (
                "event_id", "source", "market", "symbol", "name", "company_name",
                "receipt_no", "title", "filed_date", "accepted_at", "filer_name",
                "form_type", "form_label", "category", "category_label", "risk_level",
                "importance", "summary_line", "why_it_matters", "filing_items",
                "source_url", "first_seen_at_utc", "document_status",
                "source_doc_fingerprint", "findings",
                # 행 단위 보존 격리 결과(feed 가 판독 불가 행에 각인) — 화이트리스트에 없으면
                # 표면에서 걸러져 "왜 이 행에 날짜가 없나"가 화면에서 사라진다.
                "retention_status", "data_issue",
            )
        }
        fingerprint = source.get("source_doc_fingerprint")
        receipt_no = str(source.get("receipt_no") or "")
        digest = None
        digest_state = None
        if (
            source.get("source") == "OpenDART"
            and isinstance(fingerprint, str)
            and fingerprint
            and len(receipt_no) == 14
            and receipt_no.isdigit()
        ):
            digest_state = filing_digest_status(
                cache_dir, receipt_no, source_doc_fingerprint=fingerprint,
            )
            digest = load_filing_digest(
                cache_dir, receipt_no, source_doc_fingerprint=fingerprint,
            )
        row["llm_status"] = digest_state or (
            "PENDING" if source.get("document_status") == "PARSED" else "NOT_READY"
        )
        row["llm_digest"] = digest.to_dict() if digest is not None else None
        rows.append(row)
    source_status = raw.get("source_status")
    coverage = raw.get("watchlist_coverage")
    return {
        "schema": "watchlist_disclosures.v1",
        "status": str(raw.get("status") or "UNAVAILABLE"),
        "as_of": raw.get("fetched_at_utc") if isinstance(raw.get("fetched_at_utc"), str) else None,
        "poll_interval_seconds": raw.get("poll_interval_seconds"),
        "recent_24h_count": _count(raw.get("recent_24h_count")),
        "new_in_this_poll": _count(raw.get("new_in_this_poll")),
        "document_fetches": _count(raw.get("document_fetches")),
        "watchlist_coverage": dict(coverage) if isinstance(coverage, dict) else {},
        "source_status": dict(source_status) if isinstance(source_status, dict) else {},
        "rows": rows[:100],
        "error": raw.get("error") if isinstance(raw.get("error"), str) else None,
        "blank_reason": (
            raw.get("blank_reason") if isinstance(raw.get("blank_reason"), str) else None
        ),
    }


def _build_external_context_features(
    sections: dict[str, Any],
    *,
    settings: Any,
    state_dir: Path,
    now: datetime,
) -> dict[str, Any]:
    """외부 컨텍스트 결정 피처 섹션(DK-8). 실패는 섹션 error 로만 말하고 export 를 죽이지 않는다.

    다른 섹션 격리 관례와 같다 — 이 축이 깨져도 나머지 스냅샷은 그대로 나가고, 화면은 사유를 읽는다.
    """
    try:
        return refresh_external_context_features(
            sections,
            state_dir=state_dir,
            learning_dir=resolve_learning_dir(settings),
            now=now,
        )
    except Exception as exc:  # 계약 파손도 스냅샷 전체를 죽이지 않는다(사유는 남긴다)
        log.warning("external_context_features_failed", extra={"error": repr(exc)[:200]})
        return {
            "schema": EXTERNAL_CONTEXT_FEATURES_SCHEMA,
            "status": "BROKEN",
            "as_of": now.astimezone(UTC).isoformat(),
            "policy_version": None,
            "authority": None,
            "rows": [],
            "blank_reason": None,
            "error": f"외부 컨텍스트 피처 조립 실패: {type(exc).__name__}"[:300],
            "durable_status": "NOT_ATTEMPTED",
        }


def _ownership_events_from_analysis(
    analysis_section: dict[str, Any],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    dart: list[dict[str, Any]] = []
    sec: list[dict[str, Any]] = []
    for item in analysis_section.get("items") or []:
        if not isinstance(item, dict):
            continue
        symbol = str(item.get("symbol") or "").upper()
        market = str(item.get("market") or "").upper()
        full = item.get("full")
        governance = full.get("governance") if isinstance(full, dict) else None
        if not isinstance(governance, dict):
            continue
        destination = sec if market == "US" else dart
        event_types = (
            ("insider_trades", "SEC_FORM4" if market == "US" else "DART_INSIDER"),
            ("major_holders", "SEC_13DG" if market == "US" else "DART_5PCT"),
            ("treasury_events", "DART_TREASURY"),
        )
        for key, event_type in event_types:
            if market == "US" and key == "treasury_events":
                continue
            for source in (governance.get(key) or [])[:12]:
                if isinstance(source, dict):
                    destination.append({
                        "symbol": symbol,
                        "market": market,
                        "event_type": event_type,
                        **source,
                    })
    return dart, sec


def _read_interpretation(state_dir: Path) -> dict[str, Any]:
    """해석 브리핑(interpretation_brief.json — 로컬 LLM Advisor 산출) 화이트리스트 투영.

    거울 원칙: 해석의 입력 = 이 스냅샷 자신(봇 산출 사실만)·producer 가 스키마 검증+환각 뉴스 차단.
    표시층은 model/generated_at 을 함께 노출("AI 해석" 정직 라벨). 부재 = honest blank(LLM 미가동 등).
    """
    raw = read_json_or_none(state_dir / "interpretation_brief.json")
    blank: dict[str, Any] = {"market_thesis": None, "us_impact_on_kr": None, "news_notes": [],
             "kr_news_notes": [], "caveats": None, "model": None, "generated_at_utc": None,
             "ownership_summary": None, "flow_summary": None,
             "external_products_summary": None,
             "kst_date": None,
             "blank_reason": "해석 브리핑 없음 — 연구 데이터 생성/Advisor 갱신 전(표시 전용)"}
    if not isinstance(raw, dict):
        return blank

    def _s(k: str) -> str | None:
        v = raw.get(k)
        return v if isinstance(v, str) and v.strip() else None

    def _note_list(key: str, fields: tuple) -> list:
        out = []
        for n in raw.get(key) or []:
            if not isinstance(n, dict):
                continue
            row = {f: (n.get(f) if isinstance(n.get(f), str) else None) for f in fields}
            if any(row.values()):
                out.append(row)
        return out

    thesis = _s("market_thesis")
    us_imp = _s("us_impact_on_kr")
    return {
        "market_thesis": thesis,
        "us_impact_on_kr": us_imp,
        "news_notes": _note_list("news_notes", ("headline", "why_matters", "kr_impact")),
        "kr_news_notes": _note_list("kr_news_notes", ("title", "implication")),
        "caveats": _s("caveats"),
        "ownership_summary": _s("ownership_summary"),
        "flow_summary": _s("flow_summary"),
        "external_products_summary": _s("external_products_summary"),
        "model": _s("model"),
        "generated_at_utc": _s("generated_at_utc"),
        "kst_date": _s("kst_date"),
        "blank_reason": None if (thesis or us_imp) else "해석 생성 실패 지속(구 캐시도 무효)",
    }


def _carryable_axis(axis: Any) -> bool:
    """직전 스냅샷 축이 '관측된 사실'인지 — NOT_REQUESTED blank 는 승계 대상이 아니다."""
    return isinstance(axis, dict) and axis.get("status") != "NOT_REQUESTED"


#: 직전 스냅샷에서 승계 대상 축이 사는 **최상위 키**(부분 판독 대상). ``us_market`` 은 그 안의
#: 세 하위 축만 쓰지만 최상위 단위로만 잘라낼 수 있어 통째로 읽는다(실측 <0.5MB).
_CARRY_AXIS_SECTION_KEYS = (
    "us_market", "kr_index_live", "kr_night_live", "tokenized_markets",
    "external_position_consensus", "benchmark_race", "macro_kr", "customs_trade",
)


def _read_snapshot_sections(path: Path, keys: tuple[str, ...]) -> dict[str, Any] | None:
    """스냅샷에서 **요청한 최상위 키만** 부분 판독. 형식이 조금이라도 다르면 ``None``(폴백 신호).

    왜 필요한가: 승계 축 8개(합 <1MB)를 얻으려고 스냅샷 전량을 파싱하면 실측 3.3s·heap 270MB 가
    export 마다 든다(S13 read-only 계측). 여기서는 파일을 mmap 으로 훑어 **최상위 키의 바이트
    구간**만 잘라 그 조각만 :func:`json.loads` 한다.

    성립 근거: 스냅샷은 :func:`trade.shared.utils.atomic_json.write_json` 이 ``indent=2`` 로
    쓴다. JSON 문자열 안의 개행은 항상 역슬래시+n 두 글자로 이스케이프되므로 **리터럴 개행 바이트
    다음에 공백 2칸 + 따옴표**가 오는 자리는 최상위 키뿐이다(중첩 키는 4칸 이상). 이 전제가
    깨지면(다른 indent·손상·비-객체) 마커를 못 찾거나 조각 파싱이 실패하고, 그때는 ``None`` 을
    돌려 호출부가 **기존 전량 판독으로 폴백**한다 — 최악이라도 오늘의 비용이지 오답이 아니다.
    """
    try:
        with path.open("rb") as handle:
            size = os.fstat(handle.fileno()).st_size
            if size < 4:
                return None
            with mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as view:
                if view[:1] != b"{":
                    return None
                spans: list[tuple[str, int, int]] = []  # (key, value_start, key_marker_start)
                marker = b'\n  "'
                pos = view.find(marker)
                while pos != -1:
                    key_start = pos + len(marker)
                    key_end = view.find(b'"', key_start)
                    if key_end == -1:
                        return None
                    raw_key = view[key_start:key_end]
                    if b"\\" in raw_key:
                        return None  # 이스케이프가 든 키 = 이 스캐너의 전제 밖
                    if view[key_end + 1 : key_end + 3] != b": ":
                        return None
                    spans.append((raw_key.decode("utf-8"), key_end + 3, pos))
                    pos = view.find(marker, key_end)
                if not spans:
                    return None
                document_end = view.rfind(b"}")
                if document_end == -1:
                    return None
                wanted = set(keys)
                out: dict[str, Any] = {}
                for index, (key, value_start, _) in enumerate(spans):
                    if key not in wanted:
                        continue
                    value_end = spans[index + 1][2] if index + 1 < len(spans) else document_end
                    chunk = view[value_start:value_end].rstrip()
                    if chunk.endswith(b","):
                        chunk = chunk[:-1]
                    out[key] = json.loads(chunk)
                return out
    except (OSError, ValueError, UnicodeDecodeError):
        return None


def _prior_network_axes(settings: Any) -> dict[str, Any]:
    """직전 surface 스냅샷에서 network-enrichment 소유 축을 읽는다(DK-1 승계용).

    비-enrich writer 가 워커/러너의 최신 관측을 blank 로 되돌리지 않도록, 관측된 축만
    원본 그대로 돌려준다. read-only·fail-soft: 파일 부재/손상/스키마 상이 → {} —
    호출부는 기존과 동일한 honest NOT_REQUESTED blank 로 진행한다.

    S13(2026-09-05): 8개 축을 위해 스냅샷 전량을 파싱하던 자리다(실측 3.3s·heap 270MB/export).
    :func:`_read_snapshot_sections` 로 해당 최상위 키의 바이트 구간만 판독하고, 그 부분 판독이
    성립하지 않으면 종전과 동일한 전량 판독으로 폴백한다(판정 결과는 두 경로에서 같다).
    """
    snapshot_path = surface_snapshot_path(resolve_observe_dir(settings))
    raw: Any = _read_snapshot_sections(snapshot_path, _CARRY_AXIS_SECTION_KEYS)
    if raw is None:
        raw = read_json_state(snapshot_path)
    if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        return {}
    out: dict[str, Any] = {}
    us_market = raw.get("us_market")
    if isinstance(us_market, dict):
        for key in ("futures_live", "index_live", "sectors_live"):
            axis = us_market.get(key)
            if _carryable_axis(axis):
                out[f"us:{key}"] = axis
    for key in ("kr_index_live", "kr_night_live", "tokenized_markets", "external_position_consensus", "benchmark_race", "macro_kr", "customs_trade"):
        axis = raw.get(key)
        if _carryable_axis(axis):
            out[key] = axis
    return out


# The moved KR index axis repairs a pre-open reset from the last captured block; when the caller
# passes none, this export's own snapshot is that record.
_desk_live_axes.prior_kr_index_reader = (
    lambda settings: _prior_network_axes(settings).get("kr_index_live")
)


def build_surface_snapshot(
    settings: Any,
    *,
    now: datetime | None = None,
    allow_network_enrichment: bool = True,
) -> dict[str, Any]:
    """durable 소스를 읽어 표면 스냅샷 dict 를 조립(파일 쓰기 없음·단위테스트 진입점).

    각 섹션은 독립적으로 방어된다 — 한 소스가 손상돼도(error 섹션) 나머지는 정상 export 된다.
    """
    now = now or utc_now()
    trade_mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    order_capability = _project_order_capability(settings, mode=trade_mode, env=env)
    # 계층 루트 해석 = stockbot.shared.paths 의 SSOT 리졸버 단일 지점(빈문자 → 기본 복원). 여기서
    # settings 를 리터럴로 다시 읽으면 리졸버가 고친 split-brain 이 이 모듈에서만 되살아난다.
    state_dir = resolve_state_dir(settings)
    state_root = state_dir
    log_root = settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
    marks = _read_current_marks(
        state_dir, now,
    )  # runtime marks + 더 최신인 유효 KR quote poll(시나리오/워치/후보 current_price 조인)
    candidates_path = candidates_dir(resolve_observe_dir(settings))  # O-1: 빈문자 split-brain 봉합(SSOT 해석)
    # 미장 관측(put/call)은 KR state 루트 **옆**의 US 루트에 산다 — 파생 규약 SSOT 는
    # us_context_roots 하나이며 여기서 경로를 다시 조립하지 않는다(루트 부재 = 정직 skip).
    _us_roots = us_context_roots(state_dir)
    us_sentiment_state_dir = _us_roots.state_dir if _us_roots is not None else None
    market = settings.get("SCAN_MARKET", "KR") or "KR"

    run_mode = _resolve_run_mode(settings, trade_mode)
    runtime_partition = resolve_partition(
        run_mode, state_root=state_root, log_root=log_root
    )
    # 소스 분기(원칙 J): shadow 모드의 관리 중 포지션/성과는 observe loop 의 ShadowBook(counterfactual 파티션
    # log_dir/shadow_book.json)에 산다 — runtime_state(order_loop 소유·live 경로)가 아니다. live 모드만
    # RuntimeStateStore 를 읽는다. 두 소스 모두 섹션에 book_source 를 실어 소비자가 gross/net·출처를 구분한다.
    if run_mode is RunMode.COUNTERFACTUAL:
        book_path = runtime_partition.log_dir / SHADOW_BOOK_FILENAME
        positions_section, performance_section = _read_shadow_book(book_path)
    else:
        positions_section, performance_section = _read_positions_and_performance(
            runtime_partition.state_dir
        )
    watchlist_section = _read_watchlist(state_dir, marks, observe_dir=resolve_observe_dir(settings))
    # 워치 lane 0건 사유의 과단정 회피용 등록 수(가용 시). 워치리스트 손상 시엔 등록 수 미지 → None
    # (rows=[] 를 "등록 0" 으로 오단정하지 않는다).
    watchlist_count = (
        None if watchlist_section.get("error") else len(watchlist_section.get("rows") or [])
    )
    scenarios_section = _read_scenarios(
        state_dir, marks, watchlist_count=watchlist_count, now=now
    )
    # R2: 포지션 행에 소속 시나리오 계획 stop + 실행 stop 괴리율 각인(표시↔실행 발산 감시·in-place·신규 저장 0).
    annotate_position_plan_stops(positions_section, scenarios_section)
    position_rows = positions_section.get("rows")
    positions_for_auto = position_rows if isinstance(position_rows, list) else []
    try:
        evaluation_catalog = ScenarioEvaluationStore(state_dir).load_all()
        auto_section = build_auto_section(
            evaluation_catalog.requests,
            marks=marks,
            positions=positions_for_auto,
            errors=evaluation_catalog.errors,
        )
    except OSError as exc:
        evaluation_catalog = None
        auto_section = build_auto_section(
            (), marks=marks, positions=positions_for_auto,
            errors=(("<catalog>", str(exc)[:300]),),
        )
    evaluation_requests = evaluation_catalog.requests if evaluation_catalog is not None else ()
    try:
        trade_events, malformed_trade_event_total = read_trade_events_span(
            runtime_partition.log_dir
        )
        trade_event_error = None
    except (OSError, ValueError) as exc:
        trade_events = []
        malformed_trade_event_total = 0
        trade_event_error = f"trade_events 손상: {type(exc).__name__}: {exc}"[:300]
    attach_position_details(
        positions_section,
        evaluation_requests=evaluation_requests,
        trade_events=trade_events,
        malformed_event_total=malformed_trade_event_total,
    )
    positions_section["trade_event_error"] = trade_event_error
    external_positions_lane = build_external_positions_lane(
        external_broker_snapshot_path(state_dir), now=now
    )
    attach_external_position_reviews(
        external_positions_lane,
        state_dir=state_dir,
        observe_dir=resolve_observe_dir(settings),
    )
    lanes = positions_section.get("lanes")
    if not isinstance(lanes, dict):
        lanes = build_position_lanes(positions_for_auto)
        positions_section["lanes"] = lanes
    lanes["MANUAL_EXTERNAL"] = external_positions_lane
    external_position_rows = external_positions_lane.get("items")
    if not isinstance(external_position_rows, list):
        external_position_rows = []
    auto_section["details"] = {
        request.request_id: build_auto_detail(
            request.request_id,
            evaluation_requests,
            positions=positions_for_auto,
            marks=marks,
        )
        for request in evaluation_requests
    }
    evaluation_events = build_evaluation_event_sections(evaluation_requests)
    candidates_section = _read_latest_candidate(
        candidates_path, market, now, state_dir=state_dir, marks=marks
    )
    market_flows_section = build_market_flows_section(candidates_section)
    # 섹터 RS 는 분석 맥락(SC-4)과 최상위 ``sector_rs`` 섹션이 **같은 판독 1건**을 나눠 쓴다 —
    # 같은 파일을 두 번 읽으면 한 스냅샷 안에서 나이가 다른 두 사실이 생긴다.
    sector_rs_section = _read_sector_rs(resolve_observe_dir(settings), now, market=market)
    company_analysis_section = build_company_analysis_section(
        resolve_observe_dir(settings),
        state_dir=state_dir,
        market=market,
        sector_rs=sector_rs_section,
        candidates_section=candidates_section,
        us_screener_cache_path=(
            Path(settings.get("US_DATA_OBSERVE_DIR", "data/us/observe"))
            / "universe"
            / "nasdaq_screener.json"
        ),
    )
    ownership_registration_rows, ownership_registration_error = _ownership_registration_rows(
        watchlist_section.get("rows") or [],
        state_dir,
        kr_error=watchlist_section.get("error"),
    )
    try:
        experiment_store = ExperimentStore(state_dir)
        experiment_receipts = experiment_store.all_receipts()
        receipt_by_id = {row.experiment_id: row for row in experiment_receipts}
        experiment_items = []
        for request in experiment_store.all_requests():
            receipt = receipt_by_id.get(request.experiment_id)
            progress = experiment_store.progress_record(request.experiment_id) or {}
            experiment_items.append({
                "experiment_id": request.experiment_id,
                "kind": request.kind.value,
                "requested_at_utc": request.requested_at_utc,
                "pit_cutoff": request.pit_cutoff,
                "status": receipt.status.value if receipt is not None else progress.get("phase", "PENDING"),
                "completed_at_utc": receipt.completed_at_utc if receipt is not None else None,
                "detail": receipt.detail if receipt is not None else "worker receipt pending",
                "coverage": receipt.coverage if receipt is not None else {},
                "result": receipt.result if receipt is not None else {},
                "decision_contract": receipt.decision_contract if receipt is not None else {},
                "progress": progress,
            })
        experiments_section = {
            "status": "OBSERVED", "items": experiment_items[-20:], "error": None,
        }
    except (OSError, TypeError, ValueError, KeyError) as exc:
        experiments_section = {
            "status": "BROKEN", "items": [],
            "error": f"experiment ledger unreadable: {type(exc).__name__}",
        }
    try:
        explanations_section = {
            "status": "OBSERVED",
            "items": [
                receipt.to_dict()
                for receipt in ExplanationStore(state_dir).all_receipts()[-20:]
            ],
            "error": None,
        }
    except (OSError, TypeError, ValueError, KeyError) as exc:
        explanations_section = {
            "status": "BROKEN", "items": [],
            "error": f"explanation ledger unreadable: {type(exc).__name__}",
        }
    referenced_bar_ids = _referenced_chart_ids(
        candidates=candidates_section,
        scenarios=scenarios_section,
        positions=positions_section,
        auto=auto_section,
        company_analysis=company_analysis_section,
    )
    chart_series_section = build_chart_series_section(
        resolve_observe_dir(settings), bar_set_ids=referenced_bar_ids
    )
    trading_scenario_views = build_trading_scenario_views_section(
        evaluation_requests,
        analysis_items=company_analysis_section.get("items") or [],
        now=now,
    )
    _trading_scenario_items = trading_scenario_views.get("items")
    scenario_view_ids = {
        str(item.get("request_id")): item.get("view_id")
        for item in (
            _trading_scenario_items if isinstance(_trading_scenario_items, list) else []
        )
        if isinstance(item, dict) and item.get("request_id") and item.get("view_id")
    }
    candidate_rows = candidates_section.get("items") or candidates_section.get("top") or []
    workspace_chart_series, workspace_chart_errors = _workspace_candidate_input_charts(
        resolve_observe_dir(settings), company_analysis_section.get("items") or [],
    )
    instrument_workspaces = build_instrument_workspace_section(
        analysis_items=company_analysis_section.get("items") or [],
        chart_items=chart_series_section.get("items") or [],
        candidate_rows=candidate_rows if isinstance(candidate_rows, list) else [],
        watchlist_rows=watchlist_section.get("rows") or [],
        scenario_rows=[{
            **request.to_dict(),
            "trading_scenario_view_id": scenario_view_ids.get(request.request_id),
        } for request in evaluation_requests],
        position_rows=[*positions_for_auto, *external_position_rows],
        chart_series=workspace_chart_series,
    )
    if workspace_chart_errors:
        instrument_workspaces["errors"].extend(workspace_chart_errors)
        instrument_workspaces["status"] = "PARTIAL" if instrument_workspaces["items"] else "BROKEN"
    if allow_network_enrichment:
        us_network = {
            "futures_live": _us_futures_live(),
            **_us_realtime_live(settings),
        }
        kr_network = _kr_index_live(settings)
        # 미 선물 등락은 **이미 조회된 값을 그대로 넘긴다**(공포탐욕 재료 때문에 Yahoo 를 두 번
        # 부르지 않는다 — 같은 사실의 두 관측은 나이가 갈려 화면에서 서로 어긋난다).
        # 관측 시각도 함께 넘긴다 — 시각 없는 재료는 공포탐욕 신선도 게이트가 제외한다.
        us_futures_pcts, us_futures_observed_at = _us_futures_change_marks(
            us_network["futures_live"]
        )
        kr_night_network = _kr_night_live(
            settings,
            us_futures_pcts=us_futures_pcts,
            us_futures_observed_at=us_futures_observed_at,
        )
        tokenized_markets_network = _tokenized_markets_live()
        stock_whale_network = _stock_whale_live(ownership_registration_rows)
        # 벤치마크 레이스(일봉 4심볼 · 6시간 TTL). 봇 축은 이 러너가 쓰는 **같은 파티션**의 청산
        # 원장을 읽는다 — 모드를 라벨로 실어 소비자가 어느 원장의 곡선인지 안다.
        benchmark_race_network = _benchmark_race_live(
            settings,
            ledger_dir=runtime_partition.log_dir,
            state_dir=state_dir,
            mode_label=run_mode.value,
        )
        # KR 매크로(ECOS 9지표 · 6시간 TTL). 키가 없으면 네트워크 0으로 NOT_CONFIGURED 만 낸다.
        macro_kr_network = _macro_kr_live(settings)
        # 관세청 순별 수출입(4데이터셋 · 12시간 TTL). 키가 없으면 네트워크 0으로 NOT_CONFIGURED 만 낸다.
        customs_trade_network = _customs_trade_live(settings)
    else:
        # DK-1(2026-08-16): 비-enrich writer(분석 job/one-shot 스크립트 export)가 워커·러너가
        # 방금 enrich 한 시장판 축을 blank 로 되돌리던 결함 수리 — 직전 스냅샷의 관측을 원본
        # fetched_at_utc 그대로 승계한다(이 프로세스의 네트워크 0 계약은 불변). 직전 값이
        # 없거나 그 축이 관측이 아니면 기존과 동일한 honest NOT_REQUESTED blank 를 낸다
        # (승계 실패를 숨기지 않는다 — 신선도 판정은 소비자가 fetched_at_utc 로 한다).
        carried = _prior_network_axes(settings)
        not_requested: dict[str, Any] = {
            "status": "NOT_REQUESTED",
            "rows": [],
            "fetched_at_utc": None,
            "source": None,
            "blank_reason": "one-shot durable surface refresh did not request network enrichment",
        }
        us_network = {
            "futures_live": carried.get("us:futures_live") or dict(not_requested),
            "index_live": carried.get("us:index_live") or dict(not_requested),
            "sectors_live": carried.get("us:sectors_live") or dict(not_requested),
        }
        kr_blank: dict[str, Any] = {
            "rows": [],
            "fetched_at_utc": None,
            "source": None,
            "blank_reason": "one-shot durable surface refresh did not request network enrichment",
        }
        kr_network = carried.get("kr_index_live") or {
            "status": "NOT_REQUESTED",
            "index": dict(kr_blank),
            "kosdaq": dict(kr_blank),
            "sectors": dict(kr_blank),
        }
        # A durable-only writer must not perpetuate KIS' 08:00 pre-open reset merely because it
        # carries the network axis verbatim.  This repair reads only the already-carried block and
        # the local completed-index cache; it performs no provider call and preserves the one-shot
        # network=0 contract.
        if carried.get("kr_index_live"):
            kr_network = _repair_off_session_zero_reset(
                kr_network, settings=settings, prior=kr_network,
            )
        kr_night_network = carried.get("kr_night_live") or _kr_night_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )
        tokenized_markets_network = carried.get("tokenized_markets") or _tokenized_markets_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )
        stock_whale_network = carried.get("external_position_consensus") or _stock_whale_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )
        benchmark_race_network = carried.get("benchmark_race") or _benchmark_race_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )
        macro_kr_network = carried.get("macro_kr") or _macro_kr_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )
        customs_trade_network = carried.get("customs_trade") or _customs_trade_blank(
            "one-shot durable surface refresh did not request network enrichment",
            status="NOT_REQUESTED",
        )

    dart_ownership, sec_ownership = _ownership_events_from_analysis(company_analysis_section)
    stock_ownership_section = build_stock_ownership_radar(
        ownership_registration_rows,
        dart=dart_ownership,
        sec=sec_ownership,
        derivative=stock_whale_network,
        registration_error=ownership_registration_error,
    )
    macro_release_analysis_section = _read_macro_release_analysis(state_dir, now)
    public_figure_section = _read_public_figure_posts(state_dir)
    watchlist_disclosures_section = _read_watchlist_disclosures(resolve_observe_dir(settings))
    source_health_section = _read_source_health(state_dir)
    open_gap_forecast_section = _read_versioned_section(
        state_dir,
        "open_gap_forecast.json",
        schema="open_gap_forecast.v1",
        blank_reason="검증된 시가 갭 모델 스냅샷 없음",
    )
    linked_ideas_section = _read_versioned_section(
        state_dir,
        "linked_ideas.json",
        schema="linked_ideas.v1",
        blank_reason="연계 아이디어 스냅샷 없음",
    )
    sector_flow_section = _read_sector_flow(resolve_observe_dir(settings), now, market=market)
    from stockbot.analysis.market_flow_analysis import build_market_flow_analysis

    market_flow_analysis_section = build_market_flow_analysis(
        sector_rs_section, sector_flow_section,
    )
    intake_funnel_section = _read_intake_summary(resolve_observe_dir(settings), now)
    # DK-8: 이미 수집된 로컬 산출물(수급·지분 공시·파생 프록시·공식 발표)을 정책 그룹별 PIT 증거로
    # 묶어 심볼별 결정 피처 번들을 만들고, 그 번들을 durable 로 남기며 shadow 신호를 발행한다.
    # 네트워크 콜 0(위 섹션들의 재판독만) · 진입 경로 비소비(authority=SHADOW_DECISION).
    external_context_section = _build_external_context_features(
        {
            "watchlist": watchlist_section,
            "candidates": candidates_section,
            "positions": positions_section,
            "company_analysis": company_analysis_section,
            "stock_ownership_radar": stock_ownership_section,
            "macro_release_analysis": macro_release_analysis_section,
        },
        settings=settings,
        state_dir=state_dir,
        now=now,
    )
    signal_scorecard_section = build_signal_scorecard_section(
        learning_dir=resolve_learning_dir(settings),
        policy_version=external_context_section.get("policy_version"),
    )
    briefing_session_section = build_briefing_session_section(
        candidates=candidates_section,
        market_flows=market_flows_section,
        sector_flow=sector_flow_section,
        sector_rs=sector_rs_section,
        intake_funnel=intake_funnel_section,
    )

    snapshot = {
        "schema_version": SURFACE_SNAPSHOT_SCHEMA,
        "generated_at_utc": now.astimezone(UTC).isoformat(),
        "system": build_system_section(
            state_root,
            mode=trade_mode,
            env=env,
            now=now,
            order_capability=order_capability,
        ),
        "performance": performance_section,
        "positions": positions_section,
        "scenarios": scenarios_section,
        "auto": auto_section,
        **evaluation_events,
        "watchlist": watchlist_section,
        "watchlist_transition_events": watchlist_section.get("transition_events", []),
        "candidates": candidates_section,
        "market_flows": market_flows_section,
        "analysis_jobs": build_analysis_jobs_section(state_dir),
        "scenario_evaluation_jobs": build_scenario_evaluation_jobs_section(state_dir),
        # 요약행만 싣는다(S13-3) — 리포트 본문은 ``/api/stock/analysis`` 가 정본에서 직독한다.
        # 이 자리보다 **앞**에서 도는 in-export 소비자(_referenced_chart_ids · trading_scenario_views ·
        # instrument_workspaces · _ownership_events_from_analysis · external_context_features)는
        # 전량 섹션(``company_analysis_section``)을 그대로 받으므로 판정이 바뀌지 않는다.
        "company_analysis": slim_company_analysis_section(company_analysis_section),
        "instrument_workspaces": instrument_workspaces,
        "trading_scenario_views": trading_scenario_views,
        "experiments": experiments_section,
        "explanations": explanations_section,
        "chart_series": chart_series_section,
        "command_receipts": build_surface_command_receipts_section(state_dir, now=now),
        "market_briefs": build_market_briefs_section(
            state_dir,
            session_date=(
                briefing_session_section.get("session_date") or market_trading_date("KR", now)
            ),
        ),
        # 정보면 전체의 제목 기준일. 각 하위 데이터의 실제 관측일은 덮지 않고 source_dates 로 분리한다.
        "briefing_session": briefing_session_section,
        "sector_rs": sector_rs_section,
        # EOD 배치 산출 — 섹터별 투자자 순매수(sector_flow.v1). 러너 export 시점에 파일 직독·재계산 0.
        "sector_flow": sector_flow_section,
        # 같은 업종의 KOSPI/KOSDAQ 행을 합산한 뒤 가격 RS와 결합한 결정론적 해석.
        # 단위·기준일은 원천 그대로이며 주문/진입 권한은 없다.
        "market_flow_analysis": market_flow_analysis_section,
        # W6-S4: 후보→시나리오 전환 퍼널(scenario_intake 가 매 스캔 durable 로 영속한 요약 직독·재계산 0).
        "intake_funnel": intake_funnel_section,
        # 미국장 섹션 3원 — **나이가 다른 사실을 키 이름으로 구분**한다(한 묶음에 섞지 않는다):
        #   · quotes/news/sectors = 전일 확정(us_market_brief 일 캐시 직독·추가 fetch 0)
        #   · futures_live        = 실시간 지수선물(Yahoo ES/NQ — KIS 해외선물은 계정 측 실시간시세
        #                           미개통으로 데이터 자체가 안 온다. scripts/probe_kis_realtime_global.py
        #                           판정 참조. 억지 전환 시 화면이 빈칸이 되므로 Yahoo 유지)
        #   · index_live/sectors_live = 실시간 미국 지수·우량 섹터(KIS · SH-8.14-A)
        # 셋 다 해석 브리핑 입력으로 **봇이 실제로 읽는다**(표시 전용 아님).
        "us_market": _merge_us_market_sections(_read_us_market(state_dir), us_network),
        # 관심종목 기사(아래 watchlist_news)와 별개인 국장 시장 전체 맥락(증시·지수·환율·금리·
        # 연준·유가·관세·반도체·2차전지 — 토픽 SSOT 는 producer 의 _KR_MARKET_NEWS_TOPICS). 수집시각과 원문
        # 링크를 보존하고 해석 입력에도 동일 행을 제공한다.
        "kr_market_news": _read_kr_market_news(state_dir),
        # 위 시장 피드와 같은 수집기가 채우되 축이 다르다 — 관심종목 심볼별 최신 기사(라운드로빈
        # 갱신). 화면이 관심종목 행 옆에 붙이고, 수집 실패는 행 status/error 로 그대로 남는다.
        "watchlist_news": _read_watchlist_news(state_dir),
        # 공식 발표 PIT와 결정론 해석. 브라우저는 외부 발표 사이트를 호출하지 않는다.
        "macro_release_analysis": macro_release_analysis_section,
        # 검증된 도메인 소유/상호링크 원문만 노출하며 해석은 원문 필드와 분리한다.
        "public_figure_posts": public_figure_section,
        # 시장 전체 접수목록을 5분마다 교차한 관심종목 공시. 결정론 표제 해석과 LLM 원문 요약은
        # 별도 필드이며 둘 다 브리핑/연구 전용이다.
        "watchlist_disclosures": watchlist_disclosures_section,
        # coordinator가 영속한 source별 최근 시도/성공/오류. credential은 저장 전에 제거한다.
        "source_health": source_health_section,
        # 60개 완료 세션 검증 전에는 OBSERVE_ONLY blank로 유지한다.
        "open_gap_forecast": open_gap_forecast_section,
        # 1차 근거와 검증일이 있는 registry 행만 생산되는 연계 관계.
        "linked_ideas": linked_ideas_section,
        # DK-8 외부 컨텍스트 결정 피처(shadow 관측 전용). 그룹 점수·커버리지·품질은 정책 계약이
        # 소유하고, 방향을 읽을 1차 필드가 없는 그룹은 사유와 함께 UNAVAILABLE 로 남는다.
        "external_context_features": external_context_section,
        # 위 피처가 발행한 신호의 exact-session 정산 요약(gross · 정산은 워커 데일리 슬롯 소관).
        "signal_scorecard": signal_scorecard_section,
        # KR 실시간 지수·업종(owner 2026-07-22 · SH-8.12 그룹 C 배선): KIS 3콜(60s TTL).
        # 마감 후엔 마지막 포착값 + 그때의 관측시각(나이 노출). 해석 브리핑이 실제로 소비한다.
        "kr_index_live": kr_network,
        # KR 야간 시장 축(owner 2026-08-02): 토큰화 perp·GDR·KRX 야간선물·야간 공포탐욕.
        # ⚠️ TTL 위상이 위 축들과 **반대**다 — 국장이 닫혀 있을 때 갱신한다(`_kr_night_live` 주석).
        "kr_night_live": kr_night_network,
        # 실제 backed 현물 토큰과 cash-settled 주식 perp를 source_type으로 분리한 전시장 상품판.
        "tokenized_markets": tokenized_markets_network,
        # 등록된 주식 심볼만 대상으로 한 Hyperliquid HIP-3 대형 계정 포지션 합의.
        # 원주 주주 거래가 아닌 주식 연동 perp 프록시이며 개인 계좌 positions와 분리한다.
        "external_position_consensus": stock_whale_network,
        # 원주 공시(DART/SEC)와 파생 프록시를 권리 의미가 섞이지 않게 분리한 등록 종목 레이더.
        "stock_ownership_radar": stock_ownership_section,
        # 벤치마크 레이스(owner 2026-08-02): 우리 봇 vs 버핏(BRK-B)·캐시우드(ARKK)·지수 수익률 곡선.
        # 봇 축은 **실현 손익 누적** 자본곡선이고(미실현 미반영) 그 정체를 series[].basis 가 말한다.
        "benchmark_race": benchmark_race_network,
        # KR 매크로(ECOS · 한국은행): 기준금리·국고 3/10년·원달러·M2·CPI/근원CPI·제조업 BSI·선행지수
        # + 파생(장단기 스프레드 · CPI 전년동월비는 총지수에서 자체 계산). 지표별 실패 격리.
        "macro_kr": macro_kr_network,
        # 관세청 순별 수출입(owner 2026-08-02): 반도체 수출 순별 전년동기비(헤드라인)·10품목·국가별
        # 상위·수입 반도체장비(설비투자 프록시). 전년비는 **같은 (월, priodDt) 슬롯끼리만** 비교하므로
        # priodDt 의미(누적/이산) 미확정과 무관하게 성립한다 — 구간 합산은 판정 전까지 하지 않는다.
        "customs_trade": customs_trade_network,
        # KR-EC(owner 2026-07-19): 국장 실적 캘린더(추정 — DART 패턴 역산 L3 + 법정기한 L4).
        "kr_earnings": _read_kr_earnings(state_dir),
        # W4-P0b: KR 경제지표 발표 캘린더(국가데이터처 보도계획 — 기본 OFF·출처표시).
        "kr_macro_calendar": _read_kr_macro_calendar(state_dir),
        # W13: 시장 심리 소축(AAII 주간 설문 · SPY put/call). 두 관측 파일 판독만 하고
        # (네트워크 0·키 0) 값이 없으면 무엇이 없는지·누가 만드는지를 사유로 낸다. 가중 0 표시 전용.
        "market_sentiment": _read_market_sentiment(
            resolve_observe_dir(settings), us_sentiment_state_dir, now=now
        ),
        # 해석 브리핑(로컬 LLM Advisor — 입력 = 이 스냅샷 자신·표시 전용·집행 게이트 아님).
        "interpretation": _read_interpretation(state_dir),
    }
    # 실해석 계층 루트 + producer 신원 각인(SC-0 재발 가드). 섹션이 아니라 **투영 메타데이터**라
    # _SURFACE_SECTION_KEYS 에 넣지 않는다(health 봉투 대상 아님).
    snapshot["producer_roots"] = _build_producer_roots(
        snapshot,
        state_dir=state_dir,
        observe_dir=resolve_observe_dir(settings),
        ledger_root=log_root,
    )
    return _finalize_surface_snapshot(snapshot)


def build_desk_surface_projection(snapshot: dict[str, Any]) -> dict[str, Any]:
    """Desk sidecar projection over the canonical snapshot.

    S13(2026-09-05) 이후 **정본 스냅샷 자체가** dense body 를 싣지 않는다 — ``chart_series`` =
    경량 인덱스 · ``market_briefs`` = ``available_dates`` · ``company_analysis`` = 요약행
    (S13-3). 그래서 여기서 덜어낼 것이 남아 있지 않고, 사이드카는 정본과 같은 사실을 같은
    형상으로 받는다.

    이 자리를 지우지 않는 이유: 사이드카 쓰기 경로와 ``/api/desk/surface`` 폴백이 부르는 **단일
    seam** 이라 형상이 갈릴 때 고칠 지점이 하나여야 한다. 얕은 복사만 하고 입력을 변형하지
    않는다 — 호출부가 같은 dict 를 계속 쓴다.
    """
    return dict(snapshot)


_BRIEFING_SURFACE_KEYS = frozenset({
    "schema_version", "generated_at_utc", "source_as_of", "data_status",
    "data_freshness", "system", "benchmark_race", "briefing_session", "candidates",
    "company_analysis", "customs_trade", "external_context_features", "intake_funnel",
    "interpretation", "kr_earnings", "kr_index_live", "kr_macro_calendar", "kr_market_news",
    "kr_night_live",
    "linked_ideas", "macro_kr", "macro_release_analysis", "market_briefs",
    "market_flow_analysis", "market_flows", "market_sentiment", "open_gap_forecast",
    "public_figure_posts",
    "sector_flow", "sector_rs", "signal_scorecard", "stock_ownership_radar",
    "tokenized_markets", "us_market", "watchlist", "watchlist_disclosures",
    "watchlist_news",
})

_BRIEF_CANDIDATE_FIELDS = frozenset({
    "symbol", "name", "context_score", "scan_strategy", "sector_rs_flag",
    "scenario_match_set", "scenario_match_status", "current_price",
})
_BRIEF_WATCHLIST_FIELDS = frozenset({
    "symbol", "name", "market", "active", "action_state", "registered_at",
    "observed_price", "current_price", "current_price_asof", "current_price_age_min",
    "current_price_stale", "price_basis",
})
_BRIEF_EXTERNAL_CONTEXT_FIELDS = frozenset({
    "symbol", "aggregate_score", "coverage", "quality_status", "judgment_status",
    "judged_delta", "judged_applied_score", "clamped", "judgment_reason",
})


def _brief_row(row: object, fields: frozenset[str]) -> dict[str, Any] | None:
    if not isinstance(row, dict):
        return None
    return {key: row[key] for key in fields if key in row}


def build_briefing_surface_projection(snapshot: dict[str, Any]) -> dict[str, Any]:
    """Small, loss-audited projection used only by the Desk briefing view.

    The full Desk surface remains the authority for analysis/portfolio/system views.  This
    projection keeps every top-level section read by ``renderBrief`` while replacing the three
    largest row bodies with the exact fields that briefing cards consume.  Counts and health
    envelopes stay intact so slimming can never masquerade as source-level absence.
    """
    projected = {
        key: snapshot[key]
        for key in _BRIEFING_SURFACE_KEYS
        if key in snapshot
    }
    projected["projection"] = "DESK_BRIEFING_V1"

    candidates = snapshot.get("candidates")
    if isinstance(candidates, dict):
        section = dict(candidates)
        source_rows = candidates.get("top")
        if not isinstance(source_rows, list):
            source_rows = _source_rows_raw if isinstance(_source_rows_raw := candidates.get("items"), list) else []
        rows = [
            slim for row in source_rows[:20]
            if (slim := _brief_row(row, _BRIEF_CANDIDATE_FIELDS)) is not None
        ]
        section["top"] = rows
        section["items"] = rows
        section["omitted_item_count"] = max(0, len(candidates.get("items") or []) - len(rows))
        projected["candidates"] = section

    analyses = snapshot.get("company_analysis")
    if isinstance(analyses, dict):
        section = dict(analyses)
        items: list[dict[str, Any]] = []
        for item in analyses.get("items") or []:
            if not isinstance(item, dict):
                continue
            full = _full_raw if isinstance(_full_raw := item.get("full"), dict) else {}
            news = _news_raw if isinstance(_news_raw := full.get("news"), list) else []
            if not news:
                continue
            identity = _identity_raw if isinstance(_identity_raw := full.get("identity"), dict) else {}
            items.append({
                "symbol": item.get("symbol"),
                "market": item.get("market"),
                "full": {"identity": {"market": identity.get("market")}, "news": news},
            })
        section["items"] = items
        section["omitted_analysis_count"] = max(0, len(analyses.get("items") or []) - len(items))
        section["delivery"] = "BRIEFING_NEWS_ONLY"
        projected["company_analysis"] = section

    watchlist = snapshot.get("watchlist")
    if isinstance(watchlist, dict):
        section = dict(watchlist)
        section["rows"] = [
            slim for row in watchlist.get("rows") or []
            if (slim := _brief_row(row, _BRIEF_WATCHLIST_FIELDS)) is not None
        ]
        section.pop("transition_events", None)
        projected["watchlist"] = section

    context = snapshot.get("external_context_features")
    if isinstance(context, dict):
        section = dict(context)
        section["rows"] = [
            slim for row in context.get("rows") or []
            if (slim := _brief_row(row, _BRIEF_EXTERNAL_CONTEXT_FIELDS)) is not None
        ]
        projected["external_context_features"] = section

    watch_news = snapshot.get("watchlist_news")
    if isinstance(watch_news, dict):
        section = dict(watch_news)
        news_rows: list[dict[str, Any]] = []
        for row in watch_news.get("rows") or []:
            if not isinstance(row, dict):
                continue
            news_rows.append({**row, "items": list(row.get("items") or [])[:1]})
        section["rows"] = news_rows
        projected["watchlist_news"] = section

    return projected


def _referenced_chart_ids(
    *,
    candidates: dict[str, Any],
    scenarios: dict[str, Any],
    positions: dict[str, Any],
    company_analysis: dict[str, Any],
    auto: dict[str, Any] | None = None,
) -> tuple[str, ...]:
    """Collect only explicit content-addressed chart pins used by current surfaces."""
    refs: list[str] = []

    def add(value: object) -> None:
        if (
            isinstance(value, str)
            and re.fullmatch(r"bars_[A-Fa-f0-9]{24}", value) is not None
            and value not in refs
        ):
            refs.append(value)

    for key in ("items", "top"):
        for row in candidates.get(key) or []:
            if isinstance(row, dict):
                add(row.get("bar_revision"))
    for key in ("watching", "entered"):
        for row in scenarios.get(key) or []:
            if isinstance(row, dict):
                add(row.get("bar_revision"))
    for row in positions.get("rows") or []:
        if isinstance(row, dict):
            add(row.get("bar_revision"))
    if isinstance(auto, dict):
        lanes = auto.get("lanes")
        if isinstance(lanes, dict):
            for lane in lanes.values():
                if not isinstance(lane, dict):
                    continue
                for row in lane.get("items") or []:
                    if isinstance(row, dict):
                        add(row.get("bar_revision"))
    for item in company_analysis.get("items") or []:
        if not isinstance(item, dict):
            continue
        full = item.get("full")
        snapshot = full.get("market_snapshot") if isinstance(full, dict) else None
        if isinstance(snapshot, dict):
            add(snapshot.get("bar_revision"))
            basis = snapshot.get("daily_basis")
            if isinstance(basis, dict):
                add(basis.get("source_bar_revision"))
            # 표면 최초 렌더용 15분봉 legacy pin 하나만 함께 투영한다. 1·5분봉의 exact immutable
            # revision 은 회사분석 pin-map을 거쳐 ChartSeriesStore에서 API가 읽는다. 세 dense
            # 시계열을 매 snapshot에 중복 내장하면 surface 파일이 불필요하게 비대해진다.
            add(snapshot.get("intraday_bar_revision"))
    return tuple(refs)


#: 이미 판독한 revision 의 **인덱스 행** 메모(키 = (파일경로, 크기, mtime_ns)).
#: ``by_id/bars_<24hex>.json`` 은 내용 주소 지정(:func:`stockbot.analysis.build_chart_series._assemble`
#: 가 봉 전량+메타의 sha256 로 id 를 만든다) + append-only 라 한 번 읽은 내용은 변하지 않는다.
#: 그래도 값이 아니라 **stat 신원**을 키로 쓴다 — 손으로 만든 fixture 나 다른 observe 루트가 같은
#: id 를 다른 내용으로 쓰더라도 캐시가 그것을 가리지 못하게(테스트 간 오염 0). stat 이 실패하면
#: 히트가 성립하지 않으므로 "파일은 사라졌는데 인덱스는 살아 있다"는 거짓 정상도 만들지 않는다.
_CHART_INDEX_CACHE: dict[tuple[str, str], dict[str, Any]] = {}
_CHART_INDEX_CACHE_MAX = 8192


def _chart_index_row(series: Any) -> dict[str, Any]:
    """ChartSeries → 스냅샷 인덱스 행(봉 본문 없음).

    필드 선정 근거(실소비자):
      - ``bar_set_id``          : ``/api/stock/chart`` exact 판독 · workspace ``chart_ref`` 대조 ·
                                  ``run_retention`` 의 pin 참조 수집(값-모양 regex)
      - ``symbol``/``market``   : ``build_instrument_workspace`` exact 대조 · 데스크 ``findChartId``
      - ``interval``/``as_of``  : 데스크가 같은 심볼의 여러 축·판본 중 최신 일봉을 고르는 축
      - ``bar_count``           : 봉 수(본문 없이도 "얼마나 있는지"를 말한다 — 0 을 빈칸으로 위장 금지)
    """
    return {
        "bar_set_id": series.bar_set_id,
        "symbol": series.symbol,
        "market": series.market,
        "interval": series.interval,
        "as_of": series.as_of,
        "bar_count": len(series.bars),
    }


def _chart_index_identity(observe_dir: str | Path, bar_set_id: str) -> tuple[str, str] | None:
    """revision 의 신원 = (분석 lake 루트, bar_set_id). lake 의 bar set 은 한 번 쓰이면 바뀌지 않으므로
    (추가 전용) id 가 내용의 신원이고, lake 루트가 테스트·다른 observe 루트를 가른다. 규약밖 id = None."""
    if not isinstance(bar_set_id, str) or re.fullmatch(r"bars_[A-Fa-f0-9]{24}", bar_set_id) is None:
        return None
    return (str(analysis_lake_dir(observe_dir)), bar_set_id)


def _workspace_candidate_input_charts(
    observe_dir: str | Path, analysis_items: list[dict[str, Any]],
) -> tuple[tuple[Any, ...], list[dict[str, str]]]:
    """Batch-read exact archive bodies only for v2 candidate-input proofs.

    Do not retain whole bar sets in a process cache or copy operating data.
    The owning store groups reads by lake bucket, and the workspace checks
    membership before it emits a reference. Existing light index remains light.
    """
    refs: list[str] = []
    owners: dict[str, str] = {}
    for item in analysis_items:
        if not isinstance(item, dict):
            continue
        for view_name in ("quick", "full"):
            view = item.get(view_name)
            snapshot = view.get("market_snapshot") if isinstance(view, dict) else None
            if not isinstance(snapshot, dict):
                continue
            source = snapshot.get("candidate_source")
            basis = snapshot.get("daily_basis")
            if (not isinstance(source, dict) or source.get("schema_version") != "candidate_analysis_source.v2"
                    or not isinstance(basis, dict) or basis.get("status") not in {"READY", "PARTIAL"}):
                continue
            for pin in (basis.get("source_bar_revision"), basis.get("completed_bar_revision")):
                if isinstance(pin, str) and pin:
                    refs.append(pin)
                    owners[pin] = str(item.get("symbol") or "UNKNOWN")
            break
    if not refs:
        return (), []
    try:
        catalog = ChartSeriesStore(observe_dir).load_ids(tuple(dict.fromkeys(refs)))
    except (OSError, RuntimeError, ValueError) as exc:
        return (), [{"symbol": "UNKNOWN", "code": "CANDIDATE_INPUT_ARCHIVE_UNREADABLE",
                     "detail": f"archive batch read failed: {type(exc).__name__}"}]
    errors = [{"symbol": owners.get(pin, "UNKNOWN"), "code": "CANDIDATE_INPUT_ARCHIVE_UNREADABLE",
               "detail": detail[:300]} for pin, detail in catalog.errors if detail != "missing revision"]
    return catalog.series, errors


def build_chart_series_section(
    observe_dir: str | Path,
    *,
    bar_set_ids: tuple[str, ...] | None = None,
) -> dict[str, Any]:
    """Project a light identity index of the latest charts or of pinned immutable revisions.

    S13-2(2026-09-05): 여기 실렸던 봉 전량(실측 71.9MB = 파일의 42.7%)을 걷어내고 **신원 인덱스**
    만 남긴다. 봉 본문의 실소비 경로는 이미 전용 판독기다 — ``/api/stock/chart``(exact) ·
    ``/api/stock/chart/latest``(:class:`dashboard.stock_chart_reader.StockChartReader` →
    ``ChartSeriesStore``). 인덱스가 유지하는 4필드로 데스크 ``findChartId`` 가 심볼만으로 최신
    일봉 revision 을 찾아 그 API 를 부른다(사이드카에서 ``items`` 가 통째로 비워지던 탓에 그 함수는
    지금까지 항상 null 을 냈다 — 인덱스가 그 경로를 되살린다).

    ``count``/``status``/``errors`` 계약은 그대로다. ``count`` 는 observe 계층 관측 지문
    (:func:`_layer_population` — SC-0 재발 가드)이 읽으므로 행 수 의미가 바뀌지 않게 유지한다.
    """
    try:
        store = ChartSeriesStore(observe_dir)
        if bar_set_ids is None:
            # The latest pointers carry the index fields: no set is opened for the index.
            items = store.latest_index()
            errors = []
        else:
            items, errors = _pinned_chart_index(store, observe_dir, bar_set_ids)
    except (OSError, RuntimeError) as exc:  # RuntimeError: the analysis lake cannot be read
        return {
            "status": "BROKEN", "count": 0, "items": [],
            "errors": [{"file": "<catalog>", "error": str(exc)[:300]}],
            "blank_reason": None,
        }
    if items and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif items:
        status = "VALID"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        # 봉 본문이 어디 사는지를 소비자에게 말한다(빈 배열로 침묵하지 않는다 — 인덱스 행은 있고
        # bars 키가 없는 것이 "차트 없음"으로 읽히면 안 된다).
        "bars_delivery": CHART_SERIES_BARS_DELIVERY,
        "errors": errors,
        "blank_reason": "저장된 차트 정본 없음." if status == "EMPTY" else None,
    }


def _pinned_chart_index(
    store: ChartSeriesStore,
    observe_dir: str | Path,
    bar_set_ids: tuple[str, ...],
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """pin 된 revision 들의 인덱스 행 + 오류. 이미 판독한 파일은 memo 히트로 재파싱 0.

    오류 계약은 :meth:`ChartSeriesStore.load_ids` 그대로다(부재 = ``missing revision`` ·
    계약위반/규약밖 id = 그 사유). memo 는 **성공 행만** 담는다 — 실패는 매번 다시 확인한다.
    """
    rows: dict[str, dict[str, Any]] = {}
    identities: dict[str, tuple[str, str]] = {}
    pending: list[str] = []
    for bar_set_id in dict.fromkeys(bar_set_ids):
        identity = _chart_index_identity(observe_dir, bar_set_id)
        cached = _CHART_INDEX_CACHE.get(identity) if identity is not None else None
        if cached is not None:
            rows[bar_set_id] = cached
            continue
        if identity is not None:
            identities[bar_set_id] = identity
        pending.append(bar_set_id)
    errors: list[dict[str, Any]] = []
    if pending:
        catalog = store.load_ids(tuple(pending))
        for series in catalog.series:
            row = _chart_index_row(series)
            rows[series.bar_set_id] = row
            identity = identities.get(series.bar_set_id)
            if identity is not None:
                if len(_CHART_INDEX_CACHE) >= _CHART_INDEX_CACHE_MAX:
                    _CHART_INDEX_CACHE.clear()  # 무한 성장 방지(다음 export 가 다시 채운다)
                _CHART_INDEX_CACHE[identity] = row
        errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    ordered = [rows[bar_set_id] for bar_set_id in dict.fromkeys(bar_set_ids) if bar_set_id in rows]
    return ordered, errors


def build_surface_command_receipts_section(
    state_dir: str | Path,
    *,
    now: datetime,
    pending_timeout_seconds: float = 120.0,
) -> dict[str, Any]:
    """Project durable receipts; overdue PENDING is UNKNOWN only in the display projection."""
    try:
        catalog = SurfaceCommandReceiptStore(state_dir).load_all()
    except OSError as exc:
        return {
            "status": "BROKEN", "count": 0, "items": [],
            "errors": [{"file": "<catalog>", "error": str(exc)[:300]}],
            "blank_reason": None,
        }
    items = []
    for receipt in catalog.receipts:
        created = datetime.fromisoformat(receipt.created_at.replace("Z", "+00:00"))
        age = max(0.0, (now.astimezone(created.tzinfo) - created).total_seconds())
        display_status = receipt.status.value
        if (
            receipt.status is CommandReceiptStatus.PENDING
            and age > pending_timeout_seconds
        ):
            display_status = CommandReceiptStatus.UNKNOWN.value
        row = receipt.to_dict()
        row["durable_status"] = receipt.status.value
        row["display_status"] = display_status
        row["age_seconds"] = age
        items.append(row)
    errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    if items and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif items:
        status = "VALID"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "blank_reason": "표면 명령 receipt 없음." if status == "EMPTY" else None,
    }


def build_analysis_jobs_section(state_dir: str | Path) -> dict[str, Any]:
    """Project durable ANALYZE_SYMBOL requests and terminal worker receipts."""
    catalog = AnalyzeSymbolJobStore(state_dir).load_all()
    items = [
        job.to_dict()
        for job in sorted(
            catalog.jobs,
            key=lambda item: (item.requested_at, item.request_id),
            reverse=True,
        )
    ]
    errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    if items and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif items:
        status = "OBSERVED"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "blank_reason": "종목분석 요청 없음." if status == "EMPTY" else None,
    }


def build_scenario_evaluation_jobs_section(state_dir: str | Path) -> dict[str, Any]:
    """Project explicit EVALUATE_SCENARIOS requests and their durable outcomes."""
    catalog = ScenarioEvaluationJobStore(state_dir).load_all()
    items = [
        job.to_dict()
        for job in sorted(
            catalog.jobs,
            key=lambda item: (item.requested_at, item.request_id),
            reverse=True,
        )
    ]
    errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    if items and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif items:
        status = "OBSERVED"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "blank_reason": "시나리오 평가 요청 없음." if status == "EMPTY" else None,
    }


def build_company_analysis_section(
    observe_dir: str | Path,
    *,
    state_dir: str | Path | None = None,
    market: str = "KR",
    sector_rs: dict[str, Any] | None = None,
    candidates_section: dict[str, Any] | None = None,
    us_screener_cache_path: str | Path | None = None,
) -> dict[str, Any]:
    """Project durable analyses; one broken symbol never erases healthy siblings.

    SC-4: 각 항목에 **횡단면 맥락**(``context`` — 동종 시총 순위·스크린 z 분해·섹터 RS/테마)을
    붙인다. 그 맥락은 분석 revision 이 아니라 **오늘의 파일들**에서 나오므로(밸류/업종 마스터·
    core 스크린·섹터 RS·당일 후보) 분석을 다시 만들지 않아도 최신으로 렌더된다. 소스 로딩은
    전 종목 1회이고, 맥락 조립 실패는 그 축의 사유로만 남아 분석 섹션 자체를 죽이지 않는다.
    """
    try:
        catalog = CompanyAnalysisStore(observe_dir).load_all()
    except (OSError, RuntimeError) as exc:  # RuntimeError: the analysis lake cannot be read
        return {
            "status": "BROKEN",
            "count": 0,
            "items": [],
            "errors": [{"file": "<catalog>", "error": str(exc)[:300]}],
            "blank_reason": None,
        }
    context_sources: AnalysisContextSources | None = None
    context_error: str | None = None
    screen_index: dict[str, Any] = {}
    deep_index: dict[str, Any] = {}
    if catalog.analyses:
        try:
            context_sources = load_analysis_context_sources(
                observe_dir,
                state_dir,
                market=market,
                sector_rs=sector_rs,
                candidates_section=candidates_section,
            )
            screen_index = context_sources.screen_index()
            deep_index = context_sources.deep_index()
        except (OSError, ValueError, TypeError, KeyError) as exc:
            context_error = f"횡단면 맥락 소스 판독 실패: {type(exc).__name__}: {exc}"[:300]
    items = []
    for analysis in catalog.analyses:
        quick = build_quick_analysis_view(analysis)
        full = build_full_analysis_view(analysis)
        # 횡단면 맥락 소스(밸류·업종 마스터·core 스크린·섹터 RS)는 **이 섹션의 시장** 것이다.
        # 다른 시장 분석(SU-1 미장)에 그 소스를 적용하면 "KR 마스터에 없음" 같은 엉뚱한 사유가
        # 붙는다 — 시장이 다르면 맥락을 만들지 않고 그 사실을 사유로 적는다.
        foreign_market = analysis.identity.market != market
        if context_sources is not None and not foreign_market:
            context = build_analysis_context(
                analysis.identity.symbol,
                sources=context_sources,
                screen_index=screen_index,
                deep_index=deep_index,
            )
        elif analysis.identity.market == "US" and us_screener_cache_path is not None:
            context = {
                "schema_version": ANALYSIS_CONTEXT_SCHEMA,
                "symbol": analysis.identity.symbol,
                "peers": build_us_peer_context(
                    analysis.identity.symbol, us_screener_cache_path
                ),
                "screen": {
                    "available": False,
                    "blank_reason": (
                        "미장 core screen 횡단면 산출물이 없어 스크린 순위·z축은 표시하지 않습니다."
                    ),
                },
                "flow": {
                    "available": False,
                    "blank_reason": (
                        "미장 섹터 RS·당일 후보 횡단면 산출물이 없어 흐름 맥락은 표시하지 않습니다."
                    ),
                },
            }
        else:
            reason = (
                f"{analysis.identity.market} 종목이라 {market} 횡단면 맥락(동종 시총 순위·"
                "스크린 z·섹터 RS)을 적용하지 않습니다."
                if foreign_market
                else (context_error or "")
            )
            context = {
                "schema_version": ANALYSIS_CONTEXT_SCHEMA,
                "symbol": analysis.identity.symbol,
                "peers": {"available": False, "rows": [], "blank_reason": reason},
                "screen": {"available": False, "blank_reason": reason},
                "flow": {"available": False, "blank_reason": reason},
            }
        items.append({
            "symbol": analysis.identity.symbol,
            "market": analysis.identity.market,
            "analysis_id": analysis.analysis_id,
            "revision": analysis.revision,
            "evidence_set_id": analysis.evidence.evidence_set_id,
            "quick": quick.to_dict(),
            "full": full.to_dict(),
            "context": context,
        })
    errors = [{"file": name, "error": detail} for name, detail in catalog.errors]
    if items and errors:
        status = "PARTIAL"
    elif errors:
        status = "BROKEN"
    elif items:
        status = "VALID"
    else:
        status = "EMPTY"
    return {
        "status": status,
        "count": len(items),
        "items": items,
        "errors": errors,
        "blank_reason": "저장된 종목분석 없음." if status == "EMPTY" else None,
    }


#: 요약행이 보존하는 ``full`` 하위 키. 선정 근거 = **실소비자 전수**(2026-09-05 grep):
#:   · ``identity``        : 브리핑 투영 ``full.identity.market``(:func:`build_briefing_surface_projection`) ·
#:                           데스크 거래소 배지/종목명(desk.html ``openAnalysis``·TradingView 게이트) ·
#:                           ``_company_research_context`` 의 identity 폴백(stockbot/surface/dashboard/app.py)
#:   · ``market_snapshot`` : ``resolve_local_price``(stockbot/surface/dashboard/app.py) · 데스크 차트 revision pin
#:                           (``bar_revision``/``intraday_bar_revision(s)``) · 헤더 가격 표시
#:   · ``technicals``      : ``_analysis_technicals``(수동 보유 판정 입력) · 데스크 ``assembleLevels``·매물대 서술
#:   · ``news``            : ``interpretation_brief`` 의 종목 뉴스 노트·구조 지문(수정 불가 소비자) ·
#:                           데스크 뉴스 집계 · 브리핑 투영 ``BRIEFING_NEWS_ONLY``
#: 나머지 ``full`` 축(공시·재무 시계열·지분·수급 심화·us_research·horizon 등 실측 38.8MB)은
#: 리포트 탭을 **열 때** :data:`COMPANY_ANALYSIS_BODY_DELIVERY` 로 판독한다.
_COMPANY_ANALYSIS_SUMMARY_FULL_KEYS = (
    "analysis_id", "revision", "evidence_set_id", "pit_cutoff",
    "identity", "market_snapshot", "technicals", "news",
)


def slim_company_analysis_section(section: dict[str, Any]) -> dict[str, Any]:
    """전량 섹션 → **요약행** 섹션(본문은 store 소유). 입력을 변형하지 않는다.

    S13-3(2026-09-05): 이 섹션이 파일의 77.2%(46.06MB)였고 그 90.5%가 항목별 ``full`` 전량이었다.
    실소비자를 전수로 확인한 결과 스냅샷을 읽어 **목록·집계·가격·레벨**을 만드는 경로는
    :data:`_COMPANY_ANALYSIS_SUMMARY_FULL_KEYS` 네 축만 쓰고, 나머지 축은 한 번에 한 종목만 보는
    리포트 탭 소비다 — 그 본문은 분석 lake(``CompanyAnalysisStore``)의 정본에서
    직접 읽는다(실측 최대 종목 9.4ms).

    ``quick``(실측 1.95MB)과 ``context``(2.37MB)는 그대로 남긴다. ``quick`` 은 설계상 목록 투영이고,
    ``context``(SC-4 횡단면 맥락)는 store 가 아니라 **export 시점의 오늘 파일들**에서 조립되므로
    판독 API 로 옮기면 재조립 비용과 나이 불일치가 생긴다(``portfolio_reader._deep_evidence_index``
    가 읽는 ``context.screen.deep`` 도 여기 있다).

    ``status``/``count``/``errors``/``blank_reason`` 계약은 불변이다 — ``count`` 는 observe 계층
    관측 지문(:func:`_layer_population` · SC-0 재발 가드)이 읽는다. ``body_delivery`` 는 "왜 본문이
    없는지"를 소비자에게 말한다(빈 축을 사실 부재로 오독시키지 않는다 — §3-O⑤).
    """
    if not isinstance(section, dict):
        return section
    items: list[dict[str, Any]] = []
    for item in section.get("items") or []:
        if not isinstance(item, dict):
            continue
        full = item.get("full")
        row = {
            key: item.get(key)
            for key in ("symbol", "market", "analysis_id", "revision", "evidence_set_id")
        }
        row["quick"] = item.get("quick")
        row["full"] = (
            {
                key: full[key]
                for key in _COMPANY_ANALYSIS_SUMMARY_FULL_KEYS
                if key in full
            }
            if isinstance(full, dict) else full
        )
        row["context"] = item.get("context")
        items.append(row)
    return {**section, "items": items, "body_delivery": COMPANY_ANALYSIS_BODY_DELIVERY}


class SurfaceWriterActiveError(RuntimeError):
    """A current writer owns or is live for the canonical Surface snapshot."""


def surface_snapshot_lock_path(destination: str | Path) -> Path:
    target = Path(destination)
    return target.with_name(f".{target.name}.lock")


@contextmanager
def _surface_snapshot_write_lock(destination: Path, *, blocking: bool) -> Iterator[None]:
    from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

    lock_path = surface_snapshot_lock_path(destination)
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    with lock_path.open("a+", encoding="utf-8") as lock_file:
        if not try_lock_exclusive(lock_file, nonblocking=not blocking):
            raise SurfaceWriterActiveError("surface snapshot writer lock is held")
        try:
            yield
        finally:
            unlock(lock_file)


def _surface_writer_is_live(settings: Any, *, now: datetime) -> bool:
    trade_mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    state_root = resolve_state_dir(settings)
    return build_system_section(
        state_root,
        mode=trade_mode,
        env=env,
        now=now,
    ).get("loop_running") is True


# 브리핑 발행 게이트가 쓰는 KR 확정 휴장 캘린더 — **프로세스당 1회만** 구성하고 재사용한다(첫
# 구성은 XKRX 세션 테이블 계산이라 수 초, 이후는 메모리 lookup). ``_built`` 플래그가 "아직 안 만듦"과
# "만들었는데 미가용(None)"을 구분해, 패키지가 없는 환경에서 매 export 마다 재시도하지 않는다.
def _export_surface_snapshot_unlocked(
    settings: Any,
    *,
    now: datetime | None = None,
    dest: str | Path | None = None,
    allow_network_enrichment: bool = True,
    archive_market_brief: bool = True,
) -> Path:
    """표면 스냅샷을 조립해 ``data/observe/surface_snapshot.json`` 에 atomic-write. 쓴 경로 반환.

    ``dest`` 미지정 시 env(``DATA_OBSERVE_DIR``) 오버라이드된 observe dir 아래 기본 경로.
    """
    snapshot = build_surface_snapshot(
        settings,
        now=now,
        allow_network_enrichment=allow_network_enrichment,
    )
    # ``build_surface_snapshot`` normally returns a finalized document.  Keeping this idempotent
    # call here also protects alternate/test producers and provides the pre-brief source identity.
    _finalize_surface_snapshot(snapshot)
    if dest is not None:
        out = Path(dest)
    else:
        # O-1: env 해석 = resolve_observe_dir 단일 지점(빈문자 split-brain 방지·reader 들과 SAME 해석).
        out = surface_snapshot_path(resolve_observe_dir(settings))
    # Structured brief archive is a deterministic derivative of the exact research-data cut and
    # must not depend on the optional Ollama interpretation daemon being enabled.  Archive before
    # the atomic surface write, then refresh the embedded catalog so one-shot consumers see it
    # immediately.  The brief source digest excludes this derivative catalog to avoid recursion.
    snapshot_candidates = snapshot.get("candidates")
    scan_mode = snapshot_candidates.get("scan_mode") if isinstance(snapshot_candidates, dict) else None
    brief_kind = {
        "PREMARKET": BriefKind.PREMARKET,
        "INTRADAY": BriefKind.INTRADAY,
        "CLOSE": BriefKind.POSTMARKET,
    }.get(cast(str, scan_mode))
    cutoff = _parse_iso(snapshot.get("generated_at_utc"))
    # DK-1(2026-08-16): 브리핑 kind 는 "마지막 스캔 산출의 mode"라서, 스캔의 거래일이 현재
    # 세션 날짜와 다르면(주말/휴일·월요일 새벽의 금요일 CLOSE 파일) 그 내용으로 오늘 자
    # 브리핑을 짓는 오발행이 된다 — 거래일 불일치 시 발행을 건너뛴다(실사고: 일요일에
    # 금요일 CLOSE 후보로 session_date=2026-08-16 POSTMARKET 발행). trading_date 필드가
    # 없는 구 스냅샷은 게이트하지 않는다(불일치의 양성 증거가 있을 때만 차단).
    candidates_trading_date = (
        snapshot_candidates.get("trading_date") if isinstance(snapshot_candidates, dict) else None
    )
    snapshot_briefing_session = snapshot.get("briefing_session")
    briefing_session_date = (
        snapshot_briefing_session.get("session_date")
        if isinstance(snapshot_briefing_session, dict)
        and isinstance(snapshot_briefing_session.get("session_date"), str)
        else None
    )
    archive_session_date = (
        briefing_session_date
        or (market_trading_date("KR", cutoff) if cutoff is not None else None)
    )
    stale_scan_content = (
        isinstance(candidates_trading_date, str)
        and archive_session_date is not None
        and candidates_trading_date != archive_session_date
    )
    if stale_scan_content and archive_market_brief and brief_kind is not None:
        log.info(
            "market_brief_skipped_stale_scan_content",
            extra={
                "kind": brief_kind.value,
                "candidates_trading_date": candidates_trading_date,
                "session_date": archive_session_date,
            },
        )
    # 2026-08-17(광복절 대체공휴일) 실사고 2중 방어: 위 stale 게이트는 "후보의 거래일 ≠ 세션 날짜"만
    # 본다. **휴장 평일**에는 스캔이 실제로 그날 날짜로 돌아 산출을 내므로(워커 슬롯이 요일만 봤다 —
    # scripts/ops/stock_analysis_worker._kr_research_scan_slot) 두 날짜가 같아 stale 게이트를 통과하고,
    # 순수 달력 날짜인 ``market_trading_date`` 가 휴장일을 세션으로 오인해 브리핑이 발행됐다(실물:
    # PREMARKET 1 + POSTMARKET 3건). 슬롯 게이트가 원천이고 이것은 발행 직전 마지막 방어다 — 스캔
    # 산출이 어디서 왔든 확정 휴장일에는 그 날짜의 세션 브리핑을 짓지 않는다.
    session_date = archive_session_date
    non_trading_session = (
        archive_market_brief
        and brief_kind is not None
        and session_date is not None
        and not stale_scan_content  # skip 사유는 하나만 남긴다(위 stale 로그가 이미 설명)
        and _kr_confirmed_non_trading_session(session_date)
    )
    if non_trading_session:
        # non_trading_session True ⟹ its own and-chain already proved brief_kind is not None.
        assert brief_kind is not None
        log.info(
            "market_brief_skipped_non_trading_session",
            extra={"kind": brief_kind.value, "session_date": session_date},
        )
    if (
        archive_market_brief
        and brief_kind is not None
        and cutoff is not None
        and not stale_scan_content
        and not non_trading_session
    ):
        state_root = resolve_state_dir(settings)
        # cutoff is not None (this if's own condition) ⟹ archive_session_date falls back to
        # market_trading_date(...), which always returns a str — session_date is never None here.
        assert session_date is not None
        try:
            MarketBriefStore(state_root).append(
                snapshot,
                brief_kind,
                session_date=session_date,
            )
            snapshot["market_briefs"] = build_market_briefs_section(
                state_root, session_date=session_date
            )
            _finalize_surface_snapshot(snapshot)
        except (OSError, ValueError, TypeError) as exc:
            log.warning(
                "market_brief_archive_failed",
                extra={"kind": brief_kind.value, "error": repr(exc)[:300]},
            )
    write_json(out, snapshot)
    _warn_if_over_byte_budget(out)
    # Same snapshot identity, same shape.  Bars live behind /api/stock/chart and brief history
    # lives in MarketBriefStore; the canonical snapshot already carries only their identities.
    write_json(desk_surface_snapshot_path(out.parent), build_desk_surface_projection(snapshot))
    return out


def _warn_if_over_byte_budget(path: Path) -> None:
    """스냅샷이 :data:`SURFACE_SNAPSHOT_BYTE_BUDGET` 를 넘으면 경고만 남긴다(export 는 계속).

    막지 않는 이유: 스냅샷을 잃으면 봇-off 화면 전체가 죽는다 — 큰 파일보다 나쁘다. 대신 초과
    사실이 로그에 남아야 다음 세션이 "언제부터 다시 부풀었나"를 표본 없이 추측하지 않는다.
    stat 1회라 export 비용에 실질 0(직렬화·재판독 없음).
    """
    try:
        size = path.stat().st_size
    except OSError:
        return  # 방금 쓴 파일을 못 읽는 것은 이 경고의 문제가 아니다(호출부가 이미 fail-loud)
    if size > SURFACE_SNAPSHOT_BYTE_BUDGET:
        log.warning(
            "surface_snapshot_over_byte_budget",
            extra={
                "path": str(path),
                "bytes": size,
                "budget_bytes": SURFACE_SNAPSHOT_BYTE_BUDGET,
                "budget_basis": "UNMEASURED_PRIOR",
            },
        )


def export_surface_snapshot(
    settings: Any,
    *,
    now: datetime | None = None,
    dest: str | Path | None = None,
    allow_network_enrichment: bool = True,
    archive_market_brief: bool = True,
    require_inactive_writer: bool = False,
) -> Path:
    """Build and atomically replace one Surface snapshot under a cross-process writer lock."""
    current = now or utc_now()
    output = (
        Path(dest)
        if dest is not None
        else surface_snapshot_path(resolve_observe_dir(settings))
    )
    with _surface_snapshot_write_lock(output, blocking=not require_inactive_writer):
        if require_inactive_writer and _surface_writer_is_live(settings, now=current):
            raise SurfaceWriterActiveError("current runtime heartbeat owns Surface projection")
        return _export_surface_snapshot_unlocked(
            settings,
            now=current,
            dest=output,
            allow_network_enrichment=allow_network_enrichment,
            archive_market_brief=archive_market_brief,
        )


__all__ = [
    "CHART_SERIES_BARS_DELIVERY",
    "COMPANY_ANALYSIS_BODY_DELIVERY",
    "MARKET_BRIEF_HISTORY_DELIVERY",
    "SHADOW_BOOK_FILENAME",
    "SURFACE_SNAPSHOT_BYTE_BUDGET",
    "SURFACE_SNAPSHOT_SCHEMA",
    "SurfaceWriterActiveError",
    "annotate_position_plan_stops",
    "attach_external_position_reviews",
    "attach_position_details",
    "build_analysis_jobs_section",
    "build_candidates_section",
    "build_chart_series_section",
    "build_company_analysis_section",
    "build_desk_surface_projection",
    "build_external_positions_lane",
    "build_intake_funnel_section",
    "build_market_briefs_section",
    "build_market_flows_section",
    "build_performance_section",
    "build_position_lanes",
    "build_positions_section",
    "build_scenario_evaluation_jobs_section",
    "build_scenarios_section",
    "build_shadow_performance_section",
    "build_shadow_positions_section",
    "build_surface_command_receipts_section",
    "build_surface_snapshot",
    "build_system_section",
    "build_watchlist_section",
    "export_surface_snapshot",
    "scan_freshness",
    "slim_company_analysis_section",
    "surface_snapshot_lock_path",
]
