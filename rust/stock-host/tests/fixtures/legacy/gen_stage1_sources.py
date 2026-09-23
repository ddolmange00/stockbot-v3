"""Regenerate the plan/UI.md §15 (stage 1) part of ``sources/`` — the synthetic
inputs of the briefing read models.

Run from the repository root with the project interpreter:

    .venv/bin/python rust/stock-host/tests/fixtures/legacy/gen_stage1_sources.py

Writes only under ``sources/`` next to this script (and a temporary directory
it removes); reads no repository data. Deterministic: the clock is fixed and
nothing is fetched.

* ``surface_snapshot.json`` — the stage-0 sections are kept as they are; the
  stage-1 sections are (re)built and the whole document is finalized by the
  producer's own ``_finalize_surface_snapshot`` (section ``health``,
  ``source``, ``as_of``, ``error_code``, ``section_health``), then
  ``producer_revision``/``snapshot_id`` are pinned. Sections built by calling
  the producer on synthetic inputs: ``us_market`` (``_read_us_market`` +
  ``_merge_us_market_sections``), ``sector_rs``, ``market_flows``,
  ``market_flow_analysis``, ``intake_funnel``, ``briefing_session``,
  ``open_gap_forecast``, ``interpretation``, ``kr_earnings``,
  ``kr_market_news``, ``watchlist_disclosures``, ``stock_ownership_radar``,
  ``market_briefs``. Sections whose producer needs a network, SQLite or the
  full scan pipeline are written by hand in the producer's shape:
  ``candidates``, ``auto``, ``positions``, ``sector_flow``,
  ``tokenized_markets``, ``external_position_consensus``,
  ``external_context_features``, ``kr_macro_calendar``,
  ``macro_release_analysis``, ``public_figure_posts`` (and one disclosure's
  ``llm_digest``, which the producer attaches from a digest cache). In those,
  the market-flow source contract comes from ``build_market_context``, a post's
  digest from ``public_figure_digest._validate`` and its reaction reading from
  ``interpret_post_reactions`` — the producer's own shapes.
* ``us_shadow_book.json``, ``us_candidates/`` (validated by
  ``parse_candidate_file``), ``kr_trade_events/``, ``us_trade_events/`` and
  ``market_briefs/`` (valid briefs built with the ``MarketBrief`` contract,
  plus two defective files: a head defect and a body-only defect).
"""
from __future__ import annotations

import json
import shutil
import sys
import tempfile
from datetime import UTC, datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path.insert(0, str(REPO))

from stockbot.analysis.market_flow_analysis import build_market_flow_analysis  # noqa: E402
from stockbot.analysis.public_figure_digest import (  # noqa: E402
    PUBLIC_FIGURE_DIGEST_PROMPT_REVISION,
    interpret_post_reactions,
)
from stockbot.analysis.public_figure_digest import _validate as validate_figure_digest  # noqa: E402
from stockbot.analysis.stock_ownership_radar import build_stock_ownership_radar  # noqa: E402
from stockbot.markets.kr.market_context.market_context_builder import (  # noqa: E402
    build_market_context,
)
from stockbot.scenario.scenario_intake import SCENARIO_INTAKE_SUMMARY_SCHEMA  # noqa: E402
from stockbot.shared.contracts.candidate_schema import parse_candidate_file  # noqa: E402
from stockbot.shared.contracts.market_brief import (  # noqa: E402
    BriefFact,
    BriefKind,
    BriefSection,
    BriefSectionHealth,
    MarketBrief,
)
from stockbot.shared.paths import (  # noqa: E402
    market_briefs_dir,
    sector_rs_snapshot_path,
    watchlist_disclosures_path,
)
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay  # noqa: E402
from stockbot.surface.surface_export import (  # noqa: E402
    _finalize_surface_snapshot,
    _merge_us_market_sections,
    _read_interpretation,
    _read_kr_earnings,
    _read_kr_market_news,
    _read_sector_rs,
    _read_us_market,
    _read_versioned_section,
    _read_watchlist_disclosures,
    build_briefing_session_section,
    build_intake_funnel_section,
    build_market_briefs_section,
    build_market_flows_section,
)

SOURCES = HERE / "sources"
#: The export's own clock (``generated_at_utc`` of the stage-0 fixture).
NOW = datetime(2026, 9, 23, 3, 0, 0, 250000, tzinfo=UTC)
SESSION_TODAY = "2026-09-23"


def dump(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


# ---------------------------------------------------------------- candidates

def investor_flow_contract() -> str:
    """``market_context.data_sources.investor_flow`` exactly as ``build_market_context`` writes it
    when board flows exist (KIS ``FHPTJ04040000`` — its ``foreign_cum{5,20}_krw`` are share counts,
    ``kis_market_investor_flow.py``)."""
    context = build_market_context(
        None, "2026-09-22", "2026-09-23T01:39:00+00:00",
        kospi_flow_days=[InvestorFlowDay(date="20260922", foreign_net=-7214.0, inst_net=1200.0)],
    ).to_dict()
    return context["data_sources"]["investor_flow"]


def candidate_row(display_rank: int, rank: int, symbol: str, score: float, **extra: object) -> dict:
    row = {
        "rank": rank, "display_rank": display_rank, "selection_rank": rank,
        "candidate_origin": "universe", "symbol": symbol, "context_score": score,
        "intraday_potential_score": round(score * 0.6, 2), "swing_context_score": round(score * 0.9, 2),
        "scan_strategy": "PULLBACK_TREND", "scan_strategies": ["PULLBACK_TREND"],
        "entry_strategy": "SWING_PULLBACK", "candidate_types": ["SWING_TREND"],
        "style": "SWING", "board": "KOSPI", "sector_rs_flag": None,
        "scenario_template_id": None, "situation": None, "target_policy": None,
        "approach_facts": {}, "candidate_grade": {
            "grade": "B", "axes_hit": ["LEADERSHIP", "SCREENER_HIT"], "axes_missing": ["SUPPORT_CONFLUENCE"],
            "basis": "UNMEASURED_PRIOR",
            "measurement_contract": {"metric": "rank_ic_spearman", "horizon_days": 21},
        },
        "key_levels": {"support": score * 100, "resistance": score * 120},
        "candidate_id": f"cand-{symbol}", "scan_run_id": "kr-run-1",
        "scenario_match_status": "VALID", "scan_price": 70000.0,
        "scan_price_as_of": "2026-09-23T01:38:00+00:00",
        "current_price": 70500.0, "current_price_asof": "2026-09-23T02:59:40+00:00",
        "current_price_age_min": 0.3, "current_price_stale": False,
    }
    row.update(extra)
    return row


def candidates_section() -> dict:
    items = [
        candidate_row(3, 7, "000100", 71.5, board="KOSPI"),
        candidate_row(1, 1, "005930", 88.2, sector_rs_flag="LEADING"),
        candidate_row(2, 4, "000660", 80.1, scenario_match_status="UNSUPPORTED"),
        candidate_row(5, 9, "035720", 66.0, board="KOSDAQ", candidate_grade="등급 블록 없음(구 파일)"),
        candidate_row(4, 8, "123456", 69.9, current_price=None, current_price_asof=None,
                      current_price_stale=None),
        candidate_row(6, 12, "293490", 61.3, board="KOSDAQ", sector_rs_flag="LAGGING"),
        candidate_row(7, 15, "005935", 58.0),
    ]
    return {
        "latest_file": "KR_INTRADAY_2026-09-23.json",
        "created_at_utc": "2026-09-23T01:40:00+00:00",
        "count": len(items),
        "top": items[:1],
        "items": items,
        "trading_date": SESSION_TODAY,
        "scan_mode": "INTRADAY",
        "expires_at": "2026-09-23T07:00:00+00:00",
        "age_minutes": 80.0,
        "freshness": "fresh",
        "top_score": 88.2,
        "data_quality": {"status": "OK", "provider": "kis", "stale_symbol_count": 0},
        "provenance": {"git_sha": "synthetic", "generator": "scan_orchestrator", "run_id": "kr-run-1"},
        "scan_run_evidence": {
            "schema_version": "scan_run_evidence.v1", "scan_run_id": "kr-run-1", "market": "KR",
            "scan_profile": "kr_intraday_v1", "pit_cutoff": "2026-09-23T01:39:00+00:00",
            "started_at": "2026-09-23T01:38:00+00:00", "completed_at": "2026-09-23T01:39:50+00:00",
            "generator_revision": "git:synthetic", "universe_count": 2470, "filtered_count": 812,
            "scout_count": 240, "candidate_count": 7, "providers": [], "rejects": [],
        },
        "scan_evidence_status": "VALID",
        "scan_evidence_error": None,
        "market_context": {
            "asof_session": "2026-09-22",
            "computed_at_utc": "2026-09-23T01:39:00+00:00",
            "data_sources": {"investor_flow": investor_flow_contract()},
            # ``flow_source`` = the board provider's provenance (``krx_board_context``: "kis");
            # the ``*_krw`` cumulative flows are net-bought share counts (the producer's own note).
            "kospi": {
                "kr_flow_state": "FOREIGN_BUY", "flow_asof_session": "2026-09-22",
                "flow_source": "kis",
                "flow": {"foreign_net_z20": 1.25, "inst_net_z20": -0.4,
                         "foreign_cum5_krw": 61529.0, "foreign_cum20_krw": 153239.0},
            },
            "kosdaq": {
                "kr_flow_state": "MIXED", "flow_asof_session": "2026-09-22",
                "flow_source": "kis",
                "flow": {"foreign_net_z20": -0.3, "inst_net_z20": 0.2,
                         "foreign_cum5_krw": -26437.0, "foreign_cum20_krw": 113523.0},
            },
        },
        "news_digest": [],
        "blank_reason": None,
        "error": None,
    }


def figure_digest_projection() -> dict:
    """A PRODUCED ``original_digest`` in the export's shape (``_figure_digest_projection``): the LLM
    output normalized by the producer's own ``_validate`` — ``key_points`` = ``{topic, point}``."""
    digest, reason = validate_figure_digest({
        "summary": "반도체 관세 언급(원문 실독).",
        "key_points": [{"topic": "물가", "point": "관세 25%"}, {"topic": "기타", "point": "시행일 미정"}],
        "stance": "판단 불가",
        "stance_evidence": "관세 발언 — 통화정책 톤을 판정할 원문 근거가 없음",
    })
    assert digest is not None, reason
    return {
        "status": "PRODUCED", **digest, "model": "gemma3:12b",
        "prompt_revision": PUBLIC_FIGURE_DIGEST_PROMPT_REVISION,
        "created_at_utc": "2026-09-23T01:30:00+00:00", "source_truncated": False,
        "source_read_url": "https://truthsocial.com/p/1", "authority": "CONTEXT_ONLY",
    }


def figure_reaction_reading() -> dict | None:
    """A MONETARY_POLICY post's reading by the producer's ``interpret_post_reactions`` over an
    observed record (``_collect_intraday`` shape): +5/+30 min % changes per axis, one axis without
    its +30 bar."""
    return interpret_post_reactions("MONETARY_POLICY", {
        "intraday": {
            "status": "PARTIAL", "captured_at_utc": "2026-09-23T01:10:00+00:00",
            "axes": {
                "US2Y": {"points": {"5": -0.0102, "30": -0.0305}},
                "DXY": {"points": {"5": -0.012, "30": -0.041}},
                "NQ": {"points": {"5": 0.08, "30": 0.21}},
            },
            "gaps": {"USDKRW": "확인 창(+30분)을 커버하는 봉 없음"},
            "windows_min": [5, 30],
        },
        "kr_next_session": {
            "status": "PENDING_SESSION", "rows": [], "reason": None,
            "basis": "발표 후 첫 완결 KRX 정규장 종가 vs 직전 정규장 종가",
        },
    })


def auto_section() -> dict:
    lane = lambda items, status="SUPPORTED", missing=None: {  # noqa: E731
        "status": status, "items": items, "missing_capability": missing,
    }
    watching = [{"request_id": f"w{n}", "symbol": sym, "state": "WATCHING"} for n, sym in enumerate(["005930", "000660"])]
    return {
        "status": "LIVE",
        "count": 5,
        "lanes": {
            "REQUESTED": lane([]),
            "WATCHING": lane(watching),
            "READY": lane([{"request_id": "r1", "symbol": "000100", "state": "READY"}]),
            "ENTERED": lane([{"request_id": "e1", "symbol": "035720", "state": "ENTERED"}]),
            "EXPIRED": lane([{"request_id": "x1", "symbol": "293490", "state": "EXPIRED"}]),
            "INVALIDATED": lane([], "UNSUPPORTED", "INVALIDATION_FEED"),
        },
        "details": {"w0": {"large": list(range(20))}},
        "blank_reason": None,
        "error": None,
    }


# ---------------------------------------------------------------- briefs

def brief(kind: BriefKind, sequence: int, cutoff: str, *, events: int, previous: str | None,
          supersedes: str | None) -> MarketBrief:
    ids = ("surface:synthetic", "candidate:kr-run-1")
    date_tag = SESSION_TODAY if kind is not BriefKind.POSTMARKET else "2026-09-22"
    sections = (
        BriefSection(
            name="breadth", health=BriefSectionHealth.VALID,
            facts=(BriefFact("market_context", {"asof_session": "2026-09-22", "advance_ratio": 0.54},
                             "surface:synthetic"),),
        ),
        BriefSection(
            name="scenario_changes", health=BriefSectionHealth.VALID,
            facts=(BriefFact(
                "scenario_transition_events",
                [{"n": n, "symbol": "005930" if n % 2 else "000660", "event": "ARMED"} for n in range(events)],
                "candidate:kr-run-1",
            ),),
        ),
        BriefSection(
            name="flows", health=BriefSectionHealth.UNSUPPORTED,
            missing_capabilities=("KR_INVESTOR_FLOW_INTRADAY",),
        ),
    )
    return MarketBrief(
        briefing_id=f"brief_{date_tag.replace('-', '')}_{kind.value.lower()}_{sequence}",
        kind=kind, market="KR", session_date=date_tag, sequence=sequence, data_cutoff=cutoff,
        source_snapshot_ids=ids, sections=sections, previous_brief_id=previous,
        supersedes_brief_id=supersedes,
    )


def write_briefs(root: Path, *, with_defects: bool) -> None:
    post = brief(BriefKind.POSTMARKET, 1, "2026-09-22T07:40:00+00:00", events=12, previous=None, supersedes=None)
    pre = brief(BriefKind.PREMARKET, 1, "2026-09-22T23:20:00+00:00", events=3, previous=post.briefing_id, supersedes=None)
    intra1 = brief(BriefKind.INTRADAY, 1, "2026-09-23T01:30:00+00:00", events=20, previous=pre.briefing_id, supersedes=None)
    intra2 = brief(BriefKind.INTRADAY, 2, "2026-09-23T02:30:00+00:00", events=120,
                   previous=intra1.briefing_id, supersedes=intra1.briefing_id)
    for item in (post, pre, intra1, intra2):
        dump(root / item.session_date / item.kind.value / f"{item.sequence:04d}_{item.briefing_id}.json",
             item.to_dict())
    if not with_defects:
        return
    naive = intra2.to_dict()
    naive.update(briefing_id="brief_naive", sequence=3, data_cutoff="2026-09-23T02:45:00")
    dump(root / SESSION_TODAY / "INTRADAY" / "0003_brief_naive.json", naive)
    body_only = pre.to_dict()
    body_only.update(briefing_id="brief_undeclared", sequence=2)
    body_only["sections"][0]["facts"][0]["source_snapshot_id"] = "surface:other"
    dump(root / SESSION_TODAY / "PREMARKET" / "0002_brief_undeclared.json", body_only)


# ---------------------------------------------------------------- export

def stage1_sections(work: Path, base: dict) -> dict:
    state, observe = work / "state", work / "observe"
    state.mkdir(), observe.mkdir()

    # us_market: the daily brief through the producer, merged with the stage-0 live blocks.
    dump(state / "us_market_brief.json", {
        "schema_version": "us_market_brief.v2",
        "quotes": [
            {"symbol": "SPY", "label": "S&P500(SPY)", "current": 500.1, "prev_close": 499.0,
             "change_pct": 0.22, "ts_epoch": 1790089193.0},
            {"symbol": "DIA", "label": "DOW(DIA)", "current": 420.0, "prev_close": 421.0, "change_pct": -0.24},
        ],
        "news": [
            {"headline": "Fed holds rates, signals patience", "source": "Reuters", "ts_epoch": 1790150400,
             "url": "https://example.com/fed-holds", "summary": "The Federal Reserve left rates unchanged."},
            {"headline": "Chipmakers rally on AI demand", "source": "Bloomberg", "ts_epoch": 1790146800,
             "url": "http://example.com/chips", "summary": ""},
        ],
        "sectors": [
            {"symbol": "XLK", "label": "기술", "change_pct": 0.8},
            {"symbol": "XLE", "label": "에너지", "change_pct": -1.1},
        ],
        "earnings": [
            {"date": "2026-09-24", "symbol": "AAPL", "hour": "amc", "quarter": 4, "year": 2026,
             "eps_estimate": 1.62, "revenue_estimate": 94000000000.0, "eps_prior_year_actual": 1.46,
             "eps_prior_year_period": "2025Q4", "eps_yoy_status": "OK", "eps_yoy_delta": 0.16,
             "eps_yoy_pct": 10.96, "eps_yoy_reason": None},
            {"date": "2026-09-23", "symbol": "NOPE", "hour": "bmo"},
        ],
        "econ_calendar": [
            {"event_id": "US:BLS:CPI:2026-09-11", "date": "2026-09-11", "name": "CPI", "actual": 0.3,
             "survey_consensus": 0.2, "previous": 0.2, "previous_initial": 0.2, "previous_revised": 0.3,
             "unit": "%", "importance": None, "scheduled_at_utc": "2026-09-11T12:30:00+00:00",
             "released_at_utc": "2026-09-11T12:30:02+00:00", "quality": "OFFICIAL", "source_status": "OK",
             "source_url": "https://www.bls.gov/cpi/"},
            {"event_id": "US:FED:FOMC:2026-09-23", "date": "2026-09-23", "name": "FOMC", "unit": "%",
             "scheduled_at_utc": "2026-09-23T18:00:00+00:00", "quality": "OFFICIAL",
             "source_url": "https://www.federalreserve.gov/"},
            {"date": "2026-09-25", "name": "PCE"},
        ],
        "kst_date": SESSION_TODAY,
        "fetched_at_utc": "2026-09-22T15:00:56+00:00",
    })
    live = {key: base["us_market"][key] for key in ("futures_live", "index_live")}
    live["sectors_live"] = {
        "rows": [
            {"symbol": "XLK", "label": "기술", "current": 230.5, "prev_close": 228.9, "change": 1.6,
             "change_pct": 0.7, "market": "US"},
            {"symbol": "XLE", "label": "에너지", "current": 88.1, "prev_close": 89.0, "change": -0.9,
             "change_pct": -1.01, "market": "US"},
        ],
        "fetched_at_utc": "2026-09-23T02:59:00+00:00", "source": "kis", "blank_reason": None,
    }
    us_market = _merge_us_market_sections(_read_us_market(state), live)

    dump(sector_rs_snapshot_path(observe, market="KR"), {
        "schema_version": "sector_rs.v1", "market": "KR", "ref_date": "2026-09-22",
        "asof": "2026-09-22T07:10:00+00:00",
        "sectors": [
            {"sector": "반도체", "rs_pct": 92.0, "cap_weighted_return_pct": 2.1, "market_return_pct": 0.4,
             "rank": 1, "member_count": 38, "is_leading": True, "is_lagging": False},
            {"sector": "2차전지", "rs_pct": 12.0, "cap_weighted_return_pct": -1.8, "market_return_pct": 0.4,
             "rank": 25, "member_count": 21, "is_leading": False, "is_lagging": True},
        ],
    })
    sector_rs = _read_sector_rs(observe, NOW, market="KR")
    sector_flow = {
        "status": "VALID",
        "sectors": [
            {"sector": "반도체", "sector_code": "0013", "foreign_net": 152300.0, "institution_net": -21000.0,
             "total_net": 131300.0, "symbol_count": 38, "covered_count": 38, "coverage": 1.0},
            {"sector": "2차전지", "sector_code": "0021", "foreign_net": -8000.0, "institution_net": 1200.0,
             "total_net": -6800.0, "symbol_count": 21, "covered_count": 21, "coverage": 1.0},
        ],
        "market": "KR", "data_date": "2026-09-19", "asof": "2026-09-19T08:00:00+00:00",
        "source_unit": "KIS_TR_PBMN", "universe_count": 2470, "covered_count": 2470,
        "age_minutes": 5580.3, "freshness": "stale", "blank_reason": None, "error": None,
    }
    candidates = candidates_section()
    market_flows = build_market_flows_section(candidates)
    intake = build_intake_funnel_section({
        "schema_version": SCENARIO_INTAKE_SUMMARY_SCHEMA, "generated_at_utc": "2026-09-23T01:41:00+00:00",
        "candidates": 7, "scenario_attempts": 7, "converted": 3, "skipped_total": 4, "intake_rate": 0.4286,
        "skipped_by_reason": {"NO_TEMPLATE": 3, "EXPIRED": 1}, "entry2_by_source": {},
        "intake_by_playbook": {}, "trading_date": SESSION_TODAY, "scan_profile": "kr_intraday_v1",
    }, now=NOW)
    briefing_session = build_briefing_session_section(
        candidates=candidates, market_flows=market_flows, sector_flow=sector_flow,
        sector_rs=sector_rs, intake_funnel=intake,
    )
    dump(state / "open_gap_forecast.json", {
        "schema": "open_gap_forecast.v1", "status": "UNAVAILABLE_NO_APPROVED_MODEL",
        "as_of": "2026-09-22T23:00:00+00:00",
        "blank_reason": "60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다.",
        "inputs_used": {"us_futures": {"return_pct": 0.2, "age_s": 120, "quality": "LIVE", "weight": 0.5}},
        "excluded_inputs": {"kr_night_futures": "야간선물 세션 종료"},
    })
    open_gap = _read_versioned_section(
        state, "open_gap_forecast.json", schema="open_gap_forecast.v1",
        blank_reason="검증된 시가 갭 모델 스냅샷 없음",
    )
    dump(state / "interpretation_brief.json", {
        "market_thesis": "반도체 주도 속 외국인 순매수 지속.",
        "us_impact_on_kr": "미 기술주 강세가 국내 반도체에 우호적.",
        "news_notes": [{"headline": "Fed holds rates, signals patience", "why_matters": "금리 동결로 위험자산 부담 완화",
                        "kr_impact": "원화 강세 요인"}],
        "kr_news_notes": [{"title": "코스피, 외국인 매수에 2650선 회복", "implication": "외국인 수급 개선 신호"}],
        "caveats": "야간선물 세션 종료로 개장 전 신호 제한.",
        "ownership_summary": "삼성전자 임원 매수 1건.",
        "flow_summary": "외국인 5일 누적 순매수.",
        "external_products_summary": "토큰화 삼성전자 perp 가 현물 대비 소폭 프리미엄.",
        "model": "gemma3:12b",
        "generated_at_utc": "2026-09-22T23:30:00+00:00",
        "kst_date": SESSION_TODAY,
    })
    interpretation = _read_interpretation(state)
    dump(state / "kr_earnings_calendar.json", {
        "rows": [
            {"symbol": "005930", "date": "2026-10-08", "basis": "statutory"},
            {"symbol": "000660", "date": "2026-10-23", "basis": "pattern", "estimated": True, "n_samples": 8,
             "deadline": "2026-11-14"},
            {"symbol": "035720", "date": "2026-11-06"},
        ],
        "kst_date": SESSION_TODAY,
        "source": "DART+pattern",
    })
    kr_earnings = _read_kr_earnings(state)
    dump(state / "kr_market_news.json", {
        "schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": "2026-09-23T02:50:00+00:00",
        "source": "Naver News Search API", "failed_topics": [],
        "rows": [
            {"market": "KR", "topic": "코스피", "title": "코스피, 외국인 매수에 2650선 회복",
             "url": "https://news.example.com/a1", "published_at": "2026-09-23T11:20:00+09:00",
             "source": "Naver News Search"},
            {"market": "KR", "topic": "환율", "title": "원달러 환율 1350원대 등락",
             "url": "https://news.example.com/a2", "published_at": "2026-09-22T16:05:00+09:00",
             "source": "Naver News Search"},
        ],
    })
    kr_market_news = _read_kr_market_news(state)
    dump(watchlist_disclosures_path(observe), {
        "schema_version": "watchlist_disclosures.v1", "status": "OBSERVED",
        "fetched_at_utc": "2026-09-23T02:55:00+00:00", "poll_interval_seconds": 300,
        "recent_24h_count": 4, "new_in_this_poll": 1, "document_fetches": 2,
        "watchlist_coverage": {"KR": 3, "US": 1}, "source_status": {"OpenDART": "OK", "SEC": "OK"},
        "rows": [
            {"event_id": "DART:20260923000111", "source": "OpenDART", "market": "KR", "symbol": "005930",
             "name": "삼성전자", "receipt_no": "20260923000111", "title": "주요사항보고서(자기주식취득결정)",
             "filed_date": "2026-09-23", "accepted_at": None, "form_label": "주요사항보고서",
             "category": "BUYBACK", "category_label": "자사주", "risk_level": "LOW", "importance": "HIGH",
             "summary_line": "자사주 취득 결정 — 템플릿 문장", "why_it_matters": "주주환원 — 템플릿 문장",
             "source_url": "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260923000111",
             "first_seen_at_utc": "2026-09-23T01:05:00+00:00", "document_status": "PARSED",
             "source_doc_fingerprint": "fp111",
             "findings": [{"finding_id": "f1", "category": "AMOUNT", "importance": "HIGH",
                           "text": "취득 예정 금액 3조원", "evidence_basis": "DOCUMENT",
                           "source_locator": "표 2"}]},
            {"event_id": "DART:20260923000222", "source": "OpenDART", "market": "KR", "symbol": "000660",
             "name": "SK하이닉스", "receipt_no": "20260923000222", "title": "유상증자결정",
             "filed_date": "2026-09-23", "accepted_at": None, "form_label": "주요사항보고서",
             "category": "DILUTION", "category_label": "증자", "risk_level": "HIGH", "importance": "CRITICAL",
             "summary_line": "유상증자 — 템플릿", "why_it_matters": "희석 — 템플릿",
             "source_url": "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260923000222",
             "first_seen_at_utc": "2026-09-23T02:10:00+00:00", "document_status": "NOT_FETCHED",
             "findings": []},
            {"event_id": "SEC:AAPL:0000320193-26-000100", "source": "SEC", "market": "US", "symbol": "AAPL",
             "name": None, "company_name": "Apple Inc.", "title": "8-K Current report",
             "filed_date": "2026-09-23", "accepted_at": "2026-09-22T20:05:00+00:00", "form_type": "8-K",
             "form_label": "수시공시", "category": "OTHER", "category_label": "기타", "risk_level": "MEDIUM",
             "importance": "MEDIUM", "source_url": "https://www.sec.gov/ix?doc=/x.htm",
             "first_seen_at_utc": "2026-09-22T20:10:00+00:00", "document_status": "PARSED", "findings": []},
            {"event_id": "DART:20260922000333", "source": "OpenDART", "market": "KR", "symbol": "035720",
             "name": "카카오", "receipt_no": "20260922000333", "title": "기업설명회(IR)개최",
             "filed_date": "2026-09-22", "form_label": "공정공시", "category": "IR", "category_label": "IR",
             "risk_level": "LOW", "importance": "INFO", "source_url": "http://dart.example/insecure",
             "first_seen_at_utc": "2026-09-22T06:00:00+00:00", "document_status": "PARSED", "findings": []},
            {"event_id": "DART:20260922000444", "source": "OpenDART", "market": "KR", "symbol": "000100",
             "name": "유한양행", "receipt_no": "20260922000444", "title": "단일판매ㆍ공급계약체결",
             "filed_date": "2026-09-22", "form_label": "주요사항보고서", "category": "CONTRACT",
             "category_label": "수주", "risk_level": "LOW", "importance": "HIGH",
             "source_url": "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260922000444",
             "first_seen_at_utc": "2026-09-22T07:00:00+00:00", "document_status": "PARSED", "findings": []},
        ],
    })
    disclosures = _read_watchlist_disclosures(observe)
    # The producer attaches a digest only from its cache (`load_filing_digest`); written here by hand.
    disclosures["rows"][0]["llm_status"] = "PRODUCED"
    disclosures["rows"][0]["llm_digest"] = {
        "summary": "삼성전자가 3조원 규모 자사주 취득을 결정했다(원문 실독).",
        "keywords": ["자사주", "3조원"], "model": "gemma3:12b", "prompt_revision": "filing_digest.v1",
        "source_doc_fingerprint": "fp111", "created_at": "2026-09-23T01:20:00+00:00",
        "cited_finding_ids": ["f1"],
    }
    ownership = build_stock_ownership_radar(
        [{"symbol": "005930", "name": "삼성전자", "market": "KR"},
         {"symbol": "000660", "name": "SK하이닉스", "market": "KR"},
         {"symbol": "AAPL", "name": "Apple", "market": "US"}],
        dart=[
            {"symbol": "005930", "event_type": "DART_INSIDER", "filing_date": "20260923",
             "receipt_no": "20260923900001", "reporter": "홍길동", "officer_role": "전무",
             "delta_shares": 1000, "shares_after": 21000, "trade_date": "2026-09-21"},
            {"symbol": "000660", "event_type": "DART_5PCT", "filing_date": "2026-09-22",
             "receipt_no": "20260922900002", "reporter": "국민연금공단", "reported_ratio": 7.12,
             "delta_ratio_pp": 0.31},
        ],
        sec=[
            {"symbol": "AAPL", "event_type": "SEC_FORM4", "filed_date": "2026-09-22", "reporter": "Tim Cook",
             "transaction_code": "S", "shares_change": -50000, "transaction_date": "2026-09-19"},
        ],
        derivative={"status": "OBSERVED", "source_type": "HL_HIP3_PERP", "as_of": "2026-09-23T02:58:00+00:00",
                    "rows": [{"symbol": "AAPL", "net_side": "LONG", "wallet_count": 4}]},
    )
    store_state = work / "brief_state"
    write_briefs(market_briefs_dir(store_state), with_defects=False)
    market_briefs = build_market_briefs_section(store_state, session_date=SESSION_TODAY)

    return {
        "us_market": us_market,
        "candidates": candidates,
        "auto": auto_section(),
        "positions": {
            "rows": [{"trade_id": "t1", "symbol": "005930"}, {"trade_id": "t2", "symbol": "000660"}, "junk"],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        },
        "sector_rs": sector_rs,
        "sector_flow": sector_flow,
        "market_flows": market_flows,
        "market_flow_analysis": build_market_flow_analysis(sector_rs, sector_flow),
        "intake_funnel": intake,
        "briefing_session": briefing_session,
        "open_gap_forecast": open_gap,
        "interpretation": interpretation,
        "kr_earnings": kr_earnings,
        "kr_market_news": kr_market_news,
        "watchlist_disclosures": disclosures,
        "stock_ownership_radar": ownership,
        "market_briefs": market_briefs,
        "kr_macro_calendar": {
            "status": "OK",
            "rows": [
                {"event_id": "KR:BOK:RATE:2026-10-15", "kind": "BOK_RATE", "label": "기준금리",
                 "title": "한국은행 기준금리 결정", "scheduled_at_utc": "2026-10-15T01:00:00Z",
                 "scheduled_at_kst": "2026-10-15T10:00:00+09:00", "data_period": "2026-10",
                 "source_url": "https://www.bok.or.kr/", "quality": "OFFICIAL"},
                {"event_id": "KR:KOSTAT:CPI:2026-10-02", "kind": "CPI", "label": "소비자물가",
                 "title": "9월 소비자물가동향", "scheduled_at_utc": "2026-10-01T23:00:00Z",
                 "scheduled_at_kst": "2026-10-02T08:00:00+09:00", "data_period": "2026-09",
                 "source_url": "https://kostat.go.kr/", "quality": "OFFICIAL"},
            ],
            "attribution": "출처: 통계청 국가통계포털(KOSIS) 발표일정",
            "blank_reason": None,
        },
        "macro_release_analysis": {
            "schema": "macro_release_analysis.v1", "status": "OBSERVED",
            "as_of": "2026-09-11T12:31:00+00:00",
            "rows": [{
                "schema": "macro_release_analysis.v1", "event_id": "US:BLS:CPI:2026-09-11", "kind": "cpi",
                "what_changed": "ACTUAL_ABOVE_CONSENSUS", "surprise": 0.1, "revision": 0.1,
                "components": {}, "transmission": {"us2y": 0.08}, "confirmation": "CONFIRMED",
                "summary": "CPI 가 예상치를 0.1%p 웃돌았다.",
                "counter_case": "미 2년물·달러와 위험자산 반응이 현재 해석에 반대로 정렬되면 확인되지 않은 해석입니다.",
                "invalidates_at": None, "reaction_quality": "OBSERVED", "policy_version": "macro_interp.v2",
                "received_at_utc": "2026-09-11T12:30:05+00:00", "scheduled_at_utc": "2026-09-11T12:30:00+00:00",
                "released_at_utc": "2026-09-11T12:30:02+00:00", "actual": 0.3, "unit": "%",
                "reaction_timeline": {"us2y": {"5": 0.05, "30": 0.08}}, "reaction_basis": {"us2y": "futures"},
                "reaction_gaps": [], "reaction_windows_min": [5, 30],
                "reaction_captured_at_utc": "2026-09-11T13:01:00+00:00", "survey_consensus": 0.2,
                "consensus_source": "investing", "consensus_captured_at_utc": "2026-09-10T00:00:00+00:00",
            }],
            "upcoming": [{
                "event_id": "US:FED:FOMC:2026-09-23", "kind": "fomc", "scheduled_at_utc": "2026-09-23T18:00:00+00:00",
                "survey_consensus": 4.25, "survey_consensus_raw": "4.25%", "consensus_source": "cme_fedwatch",
                "consensus_captured_at_utc": "2026-09-22T12:00:00+00:00", "model_nowcast": 4.23,
                "model_nowcast_as_of": "2026-09-22T12:00:00+00:00", "model_nowcast_source": "fedwatch_implied",
                "prediction_markets": [], "prediction_market_captured_at_utc": None, "quality": "OFFICIAL",
                "source_url": "https://www.federalreserve.gov/",
            }],
            "foreign_upcoming": [{
                "event_id": "EUR:ECB:RATE:2026-09-24", "country": "EUR", "kind": "ecb-rate",
                "title_raw": "ECB Interest Rate Decision", "scheduled_at_utc": "2026-09-24T12:15:00+00:00",
                "importance_raw": "high", "previous_raw": "2.15%", "schedule_source": "investing",
            }],
            "foreign_countries": {"EUR": 1},
            "foreign_note": "비-US 일정은 제목 원문·중요도만 보존합니다(추적 kind·예상 숫자 없음).",
            "reaction_history": {"cpi": {"n": 1, "axes": {"us2y": {"median_pct": 0.08, "min_pct": 0.08,
                                                                    "max_pct": 0.08, "n": 1}}}},
            "reaction_history_basis": "관측된 발표의 +30분 확인창 % 변화 — 예측이 아니라 표본 분포",
            "observed_count": 1, "unobserved_count": 0, "error": None, "blank_reason": None,
        },
        "public_figure_posts": {
            "schema": "public_figure_posts.v1", "status": "OBSERVED",
            "as_of": "2026-09-23T02:40:00+00:00",
            "rows": [
                {"post_id": "p-high", "person_id": "potus", "display_name": "Donald Trump",
                 "platform": "Truth Social", "verification": "OFFICIAL",
                 "published_at_utc": "2026-09-23T01:15:00+00:00", "collected_at_utc": "2026-09-23T01:20:00+00:00",
                 "source_url": "https://truthsocial.com/p/1", "title": "Tariffs on chips", "excerpt": "We will...",
                 "mapped_symbols": ["005930", "AAPL", "ZZZZ"],
                 "interpretation": {"relevance": "HIGH", "category": "TRADE_POLICY", "takeaway": "정책 템플릿"},
                 "original_digest": figure_digest_projection(),
                 # TRADE_POLICY declares no confirmation axes (``watch_axis_plan``): no reading.
                 "reaction_reading": None},
                {"post_id": "p-medium", "person_id": "fed", "display_name": "Jerome Powell",
                 "platform": "Federal Reserve", "verification": "OFFICIAL",
                 "published_at_utc": "2026-09-23T00:30:00+00:00", "collected_at_utc": "2026-09-23T00:40:00+00:00",
                 "source_url": "https://www.federalreserve.gov/x", "title": "Speech on inflation", "excerpt": "Inflation...",
                 "mapped_symbols": [],
                 "interpretation": {"relevance": "MEDIUM", "category": "MONETARY_POLICY"},
                 "original_digest": {"status": "PENDING",
                                     "reason": "원문 AI 해석 대기 — 분석 워커의 로컬 LLM 슬롯이 아직 생산하지 않았습니다"},
                 "reaction_reading": figure_reaction_reading()},
                {"post_id": "p-low", "person_id": "sec", "display_name": "SEC", "platform": "sec.gov",
                 "verification": "OFFICIAL", "published_at_utc": "2026-09-23T00:10:00+00:00",
                 "collected_at_utc": "2026-09-23T00:12:00+00:00", "source_url": "https://www.sec.gov/n",
                 "title": "Office closure notice", "excerpt": "", "mapped_symbols": [],
                 "interpretation": {"relevance": "LOW", "category": "ADMIN"},
                 "original_digest": None, "reaction_reading": None},
            ],
            "error": None, "blank_reason": None,
        },
        "tokenized_markets": {
            "schema": "tokenized_markets.v1", "status": "OBSERVED", "as_of": "2026-09-23T02:58:30+00:00",
            "source": "Bybit public market API",
            "rows": [
                {"source_type": "BYBIT_TRADFI_PERP", "symbol": "SAMSUNGUSDT", "display_name": "Samsung perp",
                 "product_kind": "EQUITY_PERPETUAL", "shareholder_rights": False, "underlying_market": "KR",
                 "last_price": 52.1, "mark_price": 52.0, "underlying_equivalent_price": 70600.0,
                 "change_24h_pct": 0.8, "quote_coin": "USDT", "status": "OBSERVED",
                 "fetched_at_utc": "2026-09-23T02:58:30+00:00", "disclaimer": "주주권 없음"},
                {"source_type": "BYBIT_TRADFI_PERP", "symbol": "AAPLUSDT", "display_name": "Apple perp",
                 "product_kind": "EQUITY_PERPETUAL", "underlying_market": "US", "last_price": 231.0,
                 "status": "OBSERVED", "fetched_at_utc": "2026-09-23T02:58:30+00:00"},
                {"source_type": "BYBIT_XSTOCK_SPOT", "symbol": "AAPLXUSDT", "display_name": "Apple xStock",
                 "product_kind": "BACKED_EQUITY_TOKEN_SPOT", "underlying_market": "US", "last_price": 230.8,
                 "status": "OBSERVED", "fetched_at_utc": "2026-09-23T02:58:30+00:00", "disclaimer": "담보 토큰"},
            ],
            "counts": {"BYBIT_XSTOCK_SPOT": 1, "BYBIT_TRADFI_PERP": 2},
            "errors": [], "blank_reason": None,
        },
        "external_position_consensus": {
            "schema": "external_position_consensus.v1", "status": "OBSERVED",
            "as_of": "2026-09-23T02:57:00+00:00",
            "source": "Hyperliquid public leaderboard + xyz clearinghouseState", "source_type": "HL_HIP3_PERP",
            "rows": [{"symbol": "AAPL", "status": "OBSERVED", "wallet_count": 4, "net_side": "LONG",
                      "top_positions": [{"wallet": "0xabc", "size": 10}], "recent_trades": [{"side": "BUY"}],
                      "disclaimer": "주식 연동 perp 포지션 프록시", "blank_reason": None}],
            "registered_symbols": ["AAPL", "005930"], "unmapped_symbols": ["005930"],
            "attempted_wallets": 20, "successful_wallets": 18, "errors": [], "blank_reason": None,
            "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
        },
        "external_context_features": {
            "schema": "external_context_features.v1", "status": "OBSERVED", "as_of": "2026-09-23T02:59:00+00:00",
            "policy_version": "ctx.v3", "authority": "SHADOW_DECISION", "durable_status": "WRITTEN",
            "rows": [
                {"symbol": sym, "market": market, "aggregate_score": score, "coverage": 0.8,
                 "quality_status": quality, "judgment_status": judgment, "judged_delta": delta,
                 "judgment_reason": None, "groups": {"flow": {"score": score}}}
                for sym, market, score, quality, judgment, delta in [
                    ("005930", "KR", 71.0, "USABLE", "APPLIED", 2.0),
                    ("000660", "KR", 38.0, "USABLE", "ABSTAINED", None),
                    ("035720", "KR", 52.0, "INSUFFICIENT_COVERAGE", "PENDING", None),
                    ("AAPL", "US", 64.0, "USABLE", "APPLIED", -1.0),
                    ("MSFT", "US", 49.0, "INSUFFICIENT_COVERAGE", "PENDING", None),
                    ("293490", "KR", 21.5, "USABLE", "APPLIED", 1.0),
                    ("000100", "KR", 80.5, "USABLE", "PENDING", None),
                    ("999999", "KR", 55.0, "INSUFFICIENT_COVERAGE", "PENDING", None),
                    ("005935", "KR", None, "NO_DATA", "PENDING", None),
                ]
            ],
            "blank_reason": None, "error": None,
        },
    }


def us_files(root: Path) -> None:
    dump(root / "us_shadow_book.json", {
        "schema_version": "us_shadow_book.v2",
        "pending": [
            {"symbol": "AAPL", "band_state": "ARMED"}, {"symbol": "MSFT", "band_state": "ARMED"},
            {"symbol": "NVDA", "band_state": "WAITING_BAND"}, {"symbol": "AMZN", "band_state": None}, "junk",
        ],
        "positions": {"TSLA": {"symbol": "TSLA", "qty": 3}, "BRK.B": {"symbol": "BRK.B", "qty": 1},
                      "X": {"symbol": ""}, "Y": "junk"},
    })
    doc = {
        "schema_version": "candidate.v1", "trading_date": SESSION_TODAY, "observed_trading_date": "2026-09-22",
        "market": "US", "scan_mode": "CLOSE", "scan_profile": "us_scan_v1",
        "created_at_utc": "2026-09-22T20:13:16+00:00", "expires_at": "2026-09-23T20:00:00-04:00",
        "data_quality": {"status": "WARN", "provider": "yfinance", "stale_symbols": ["ZZZ"]},
        "provenance": {"run_id": "us-run-1", "generator": "stockbot.strategies.us_scan", "git_sha": "synthetic"},
        "scan_run_evidence": {
            "schema_version": "scan_run_evidence.v1", "scan_run_id": "us-run-1", "market": "US",
            "scan_profile": "us_scan_v1", "pit_cutoff": "2026-09-22T20:01:25+00:00",
            "started_at": "2026-09-22T20:01:25+00:00", "completed_at": "2026-09-22T20:02:00+00:00",
            "generator_revision": "git:synthetic", "universe_count": 6177, "filtered_count": 2505,
            "scout_count": 800, "candidate_count": 6, "providers": [], "rejects": [],
        },
        "candidates": [
            {"rank": n + 1, "symbol": sym, "context_score": score, "intraday_potential_score": 40.0,
             "swing_context_score": 80.0, "candidate_types": ["SWING_TREND"],
             **({"candidate_grade": {"grade": "B", "axes_hit": ["LEADERSHIP"], "axes_missing": [],
                                     "basis": "UNMEASURED_PRIOR"}} if n < 2 else {})}
            for n, (sym, score) in enumerate([("AAPL", 91.0), ("NVDA", 88.5), ("MSFT", 84.0),
                                              ("AMZN", 80.2), ("BRK.B", 77.7), ("WBD", 70.1)])
        ],
    }
    parse_candidate_file(doc)  # the fixture must pass the Python contract
    dump(root / "us_candidates" / "US_CLOSE_2026-09-22.json", doc)

    def jsonl(path: Path, lines: list[str]) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("".join(line + "\n" for line in lines), encoding="utf-8")

    event = lambda kind, trade: json.dumps({"event_type": kind, "trade_id": trade, "symbol": "005930",  # noqa: E731
                                            "at_utc": "2026-09-23T01:00:00+00:00", "payload": {"qty": 1}})
    jsonl(root / "kr_trade_events" / "trade_events-2026-09-23.jsonl", [
        event("FILL", "t1"), event("PARTIAL_FILL", "t2"), event("MANAGE_DECISION", "t1"), "",
        event("FILL", "t3"), "{broken", event("TRADE_CLOSED", "t1"), "[1, 2]",
    ])
    jsonl(root / "kr_trade_events" / "trade_events-2026-09-22.jsonl", [event("FILL", "t0")])
    jsonl(root / "us_trade_events" / "trade_events-2026-09-22.jsonl", [event("FILL", "u1")])


def main() -> None:
    target = SOURCES / "surface_snapshot.json"
    snapshot = json.loads(target.read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory() as tmp:
        snapshot.update(stage1_sections(Path(tmp), snapshot))
    _finalize_surface_snapshot(snapshot)
    snapshot["producer_revision"] = "git:synthetic"
    snapshot["snapshot_id"] = "surface_synthetic"
    dump(target, snapshot)
    briefs = SOURCES / "market_briefs"
    if briefs.exists():
        shutil.rmtree(briefs)
    write_briefs(briefs, with_defects=True)
    for name in ("us_candidates", "kr_trade_events", "us_trade_events"):
        if (SOURCES / name).exists():
            shutil.rmtree(SOURCES / name)
    us_files(SOURCES)
    print(f"wrote {target} and the stage-1 sources")


if __name__ == "__main__":
    main()
