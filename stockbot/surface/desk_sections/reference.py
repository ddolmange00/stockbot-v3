"""The Python projection of the desk sections — the parity reference of the Rust desk.

Until ``desk_sections.v2`` the desk job ran this projection every two minutes and stored its
output. The Rust desk (``stock-host`` ``legacy_import::desk_projection``) now projects the same
sections itself from the same inputs, so nothing schedules this module any more: it is kept as the
reference the Rust projection is checked against (``rust/stock-host/tests/fixtures/desk_projection/
gen_expected.py`` freezes its output on synthetic inputs), and retires with ``readers.py`` /
``live_axes.py`` (STR-25 S1).

Inputs are exactly what the Rust projection reads: the durable files under ``state_dir``, the
frozen sections and the observations of the desk section store, and the cutoff ``now``. The
projection rules are the legacy export's own functions (``readers``); the composition is the v1
desk job's (``build.build_desk_sections`` before v2), with the job's own facts read from the
``job_facts`` observation instead of the process settings.
"""
from __future__ import annotations

import copy
from collections.abc import Mapping
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.legacy_retirement import read_legacy_kill, read_legacy_pause
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.surface.desk_sections import live_axes, readers
from stockbot.surface.desk_sections.build import LEGACY_FROZEN_SECTIONS, NO_NETWORK, not_requested
from stockbot.surface.desk_sections.common import (
    _age_minutes,
    _pause_reason,
    _section_health,
    scan_freshness,
)

#: The default ``source`` the envelope stamps on a section without one of its own.
REFERENCE_PRODUCER = "stockbot.surface.desk_sections"

#: Sections the export envelope stamps (everything but the two metadata blocks).
ENVELOPED = frozenset((
    "system", "market_briefs", "briefing_session", "market_flows", "us_market",
    "kr_market_news", "watchlist_news", "macro_release_analysis", "public_figure_posts",
    "open_gap_forecast", "kr_index_live", "kr_night_live", "tokenized_markets",
    "external_position_consensus", "kr_earnings", "kr_macro_calendar",
    *LEGACY_FROZEN_SECTIONS,
))

#: Section order of ``section_health`` (the export's ``_SURFACE_SECTION_KEYS`` order).
HEALTH_ORDER: tuple[str, ...] = (
    "system", "positions", "auto", "watchlist", "candidates", "market_briefs",
    "briefing_session", "sector_rs", "sector_flow", "market_flow_analysis", "market_flows",
    "intake_funnel", "us_market", "kr_market_news", "watchlist_news", "macro_release_analysis",
    "public_figure_posts", "open_gap_forecast", "kr_index_live", "kr_night_live",
    "watchlist_disclosures", "external_context_features", "tokenized_markets",
    "external_position_consensus", "benchmark_race", "kr_earnings", "kr_macro_calendar",
    "interpretation",
)


def stamp_envelope(section: dict[str, Any], *, default_source: str) -> dict[str, Any]:
    """``_finalize_surface_snapshot``'s per-section stamp, minus the cutoff ``as_of`` fallback."""
    health, derived_error_code = _section_health(section)
    section["health"] = health
    section["source"] = section.get("source") or section.get("provider") or default_source
    own = None
    for key in (
        "as_of", "asof", "fetched_at_utc", "created_at_utc", "updated_at_utc",
        "data_cutoff", "pit_cutoff",
    ):
        value = section.get(key)
        if isinstance(value, str) and value.strip():
            own = value
            break
    if own is None:
        section.pop("as_of", None)
    else:
        section["as_of"] = own
    section.setdefault("blank_reason", None)
    section["error_code"] = section.get("error_code") or derived_error_code
    return section


def section_health_index(sections: Mapping[str, Any]) -> dict[str, str]:
    """``section_health`` over the published sections (enveloped object sections only)."""
    out: dict[str, str] = {}
    for name in HEALTH_ORDER:
        section = sections.get(name)
        if isinstance(section, dict):
            out[name] = str(section.get("health") or _section_health(section)[0])
    return out


def system_section(
    state_dir: Path, *, job_facts: Mapping[str, Any], now: datetime
) -> dict[str, Any]:
    """The control facts the desk reads: kill switch (fail-safe ACTIVE), pause and the job's
    mode, env and redacted order-gate verdict."""
    kill_path = (Path(state_dir) / "kill_switch.json").resolve()
    kill_active = read_legacy_kill(kill_path, now=now).active
    kill_reason: str | None = None
    if kill_active:
        try:
            raw = read_json_or_none(kill_path)
        except (OSError, ValueError):
            raw = None
        if isinstance(raw, dict):
            reason = raw.get("reason")
            kill_reason = str(reason) if reason is not None else None
    pause_path = Path(state_dir) / "entry_pause.json"
    return {
        "kill_switch_active": kill_active,
        "kill_switch_reason": kill_reason,
        "entry_paused": read_legacy_pause(pause_path).active,
        "entry_pause_reason": _pause_reason(pause_path),
        "order_capability": job_facts.get("order_capability"),
        "mode": job_facts.get("mode"),
        "env": job_facts.get("env"),
        "error": None,
    }


def producer_roots_section(
    published: Mapping[str, Any], *, job_facts: Mapping[str, Any]
) -> dict[str, Any]:
    """``_build_producer_roots`` over the job's own resolved roots (the collector's)."""
    state_total, observe_total = readers._layer_population(dict(published))
    anomaly = None
    if state_total == 0 and observe_total > 0:
        anomaly = (
            f"state 계층 전 섹션 0건인데 observe 계층은 {observe_total}건 — "
            "state 루트 오해석 의심(워치리스트·시나리오·분석잡 원장을 확인하라)"
        )
    return {
        "state_dir_resolved": job_facts.get("state_dir_resolved"),
        "observe_dir_resolved": job_facts.get("observe_dir_resolved"),
        "ledger_dir_resolved": job_facts.get("ledger_dir_resolved"),
        "cwd": job_facts.get("cwd"),
        "state_dir_exists": job_facts.get("state_dir_exists"),
        "state_population": state_total,
        "observe_population": observe_total,
        "entrypoint": job_facts.get("entrypoint"),
        "state_layer_anomaly": anomaly,
    }


def project_desk_sections(
    *,
    state_dir: Path,
    frozen: Mapping[str, Any],
    observations: Mapping[str, Any],
    now: datetime,
) -> dict[str, Any]:
    """Every projected section, as the v1 desk job stored it (envelope included)."""
    state_dir = Path(state_dir)
    obs = {name: copy.deepcopy(value) for name, value in observations.items()}
    job_facts = obs.get("job_facts") if isinstance(obs.get("job_facts"), dict) else {}

    def frozen_dict(name: str) -> dict[str, Any]:
        value = frozen.get(name)
        return value if isinstance(value, dict) else {}

    frozen_candidates = frozen_dict("candidates")
    candidates_view = {
        "market_context": readers._read_market_context(None, state_dir),
        "freshness": scan_freshness(_age_minutes(frozen_candidates.get("created_at_utc"), now)),
        "trading_date": frozen_candidates.get("trading_date"),
    }
    market_flows = readers.build_market_flows_section(candidates_view)
    briefing_session = readers.build_briefing_session_section(
        candidates=candidates_view,
        market_flows=market_flows,
        sector_flow=frozen_dict("sector_flow"),
        sector_rs=frozen_dict("sector_rs"),
        intake_funnel=frozen_dict("intake_funnel"),
    )

    futures = obs.get("us_futures") or not_requested(NO_NETWORK)
    realtime = obs.get("us_realtime") if isinstance(obs.get("us_realtime"), dict) else {}
    us_network = {
        "futures_live": futures,
        "index_live": realtime.get("index_live") or not_requested(NO_NETWORK),
        "sectors_live": realtime.get("sectors_live") or not_requested(NO_NETWORK),
    }
    kr_blank = {k: v for k, v in not_requested(NO_NETWORK).items() if k != "status"}
    kr_index = obs.get("kr_index_live") or {
        "status": "NOT_REQUESTED",
        "index": dict(kr_blank),
        "kosdaq": dict(kr_blank),
        "sectors": dict(kr_blank),
    }
    kr_night = obs.get("kr_night_live") or live_axes._kr_night_blank(
        NO_NETWORK, status="NOT_REQUESTED"
    )
    tokenized = obs.get("tokenized_markets") or live_axes._tokenized_markets_blank(
        NO_NETWORK, status="NOT_REQUESTED"
    )
    consensus = obs.get("external_position_consensus") or live_axes._stock_whale_blank(
        NO_NETWORK, status="NOT_REQUESTED"
    )

    sections: dict[str, Any] = {
        "system": system_section(state_dir, job_facts=job_facts, now=now),
        "market_briefs": readers.build_market_briefs_section(
            state_dir,
            session_date=(
                briefing_session.get("session_date") or market_trading_date("KR", now)
            ),
        ),
        "briefing_session": briefing_session,
        "market_flows": market_flows,
        "us_market": readers._merge_us_market_sections(
            readers._read_us_market(state_dir), us_network
        ),
        "kr_market_news": readers._read_kr_market_news(state_dir),
        "watchlist_news": readers._read_watchlist_news(state_dir),
        "macro_release_analysis": readers._read_macro_release_analysis(state_dir, now),
        "public_figure_posts": readers._read_public_figure_posts(state_dir, now),
        "open_gap_forecast": readers._read_versioned_section(
            state_dir,
            "open_gap_forecast.json",
            schema="open_gap_forecast.v1",
            blank_reason="검증된 시가 갭 모델 스냅샷 없음",
        ),
        "kr_index_live": kr_index,
        "kr_night_live": kr_night,
        "tokenized_markets": tokenized,
        "external_position_consensus": consensus,
        "kr_earnings": readers._read_kr_earnings(state_dir),
        "kr_macro_calendar": readers._read_kr_macro_calendar(state_dir, now),
    }
    for name, section in sections.items():
        if name in ENVELOPED and isinstance(section, dict):
            stamp_envelope(section, default_source=REFERENCE_PRODUCER)
    published = {**{name: frozen[name] for name in LEGACY_FROZEN_SECTIONS if name in frozen}, **sections}
    sections["producer_roots"] = producer_roots_section(published, job_facts=job_facts)
    published["producer_roots"] = sections["producer_roots"]
    sections["section_health"] = section_health_index(published)
    return sections


__all__ = [
    "ENVELOPED",
    "HEALTH_ORDER",
    "REFERENCE_PRODUCER",
    "project_desk_sections",
    "section_health_index",
    "stamp_envelope",
]
