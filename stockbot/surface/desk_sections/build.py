"""One desk-section run: recompute the live sections and publish the changed ones.

What the Rust desk reads from the legacy export (``legacy_import::surface``) splits in two:

* :data:`DESK_JOB_SECTIONS` — sections whose producer is alive. Recomputed every run from the
  durable stores the market-data axes write (``refresh_desk_market_data``) and, for the network
  axes, from the providers when the axis TTL is due (:data:`NETWORK_AXES`). The projections are
  the legacy export's own functions, moved to ``desk_sections.readers`` / ``live_axes``.
* :data:`LEGACY_FROZEN_SECTIONS` — sections whose producer was retired at the Rust cutover (the
  legacy scan, runner, scenario store and analysis worker; their inputs stopped between
  2026-09-23 and 09-27). Seeded once from the last legacy export (``seed.py``) and never
  recomputed here: recomputing a frozen input every two minutes only re-dated it. Their own
  ``as_of`` stays the seed's; the Rust desk ages them from that.

Nothing else of the 46-section legacy export is produced: no Rust read model reads it.

The section envelope (``health``/``source``/``as_of``/``error_code``) is the export's
``_finalize_surface_snapshot`` rule, except that a section without a time of its own carries no
``as_of`` — the reader takes the store's ``generated_at_utc`` (the run that last confirmed the
section unchanged), which is what the export's cutoff fallback meant.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.app.runtime.idle_policy import kr_session_open, us_session_open
from stockbot.shared.legacy_retirement import read_legacy_kill, read_legacy_pause
from stockbot.shared.paths import DATA_LEDGER_DIR, resolve_observe_dir, resolve_state_dir
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now
from stockbot.shared.utils.time_utils import parse_iso_or_none as _parse_iso
from stockbot.surface.desk_sections import live_axes, readers
from stockbot.surface.desk_sections.common import (
    SURFACE_SNAPSHOT_SCHEMA,
    _age_minutes,
    _pause_reason,
    _project_order_capability,
    _resolve_trade_mode,
    _section_health,
    scan_freshness,
)
from stockbot.surface.desk_sections.store import DeskSectionStore, PublishReceipt

log = get_logger(__name__)

DESK_JOB_PRODUCER = "stockbot.surface.desk_sections"

#: Recomputed every run (``origin = DESK_JOB``).
DESK_JOB_SECTIONS: tuple[str, ...] = (
    "system",
    "producer_roots",
    "market_briefs",
    "briefing_session",
    "market_flows",
    "us_market",
    "kr_market_news",
    "watchlist_news",
    "macro_release_analysis",
    "public_figure_posts",
    "open_gap_forecast",
    "kr_index_live",
    "kr_night_live",
    "tokenized_markets",
    "external_position_consensus",
    "kr_earnings",
    "kr_macro_calendar",
    "section_health",
)

#: Seeded once from the last legacy export (``origin = LEGACY_FROZEN``).
LEGACY_FROZEN_SECTIONS: tuple[str, ...] = (
    "positions",
    "auto",
    "watchlist",
    "candidates",
    "sector_rs",
    "sector_flow",
    "market_flow_analysis",
    "intake_funnel",
    "watchlist_disclosures",
    "external_context_features",
    "benchmark_race",
    "interpretation",
)

#: Sections the export envelope stamps (everything but the two metadata blocks).
_ENVELOPED = frozenset(DESK_JOB_SECTIONS + LEGACY_FROZEN_SECTIONS) - {
    "producer_roots", "section_health",
}

#: Section order of ``section_health`` (the export's ``_SURFACE_SECTION_KEYS`` order).
_HEALTH_ORDER: tuple[str, ...] = (
    "system", "positions", "auto", "watchlist", "candidates", "market_briefs",
    "briefing_session", "sector_rs", "sector_flow", "market_flow_analysis", "market_flows",
    "intake_funnel", "us_market", "kr_market_news", "watchlist_news", "macro_release_analysis",
    "public_figure_posts", "open_gap_forecast", "kr_index_live", "kr_night_live",
    "watchlist_disclosures", "external_context_features", "tokenized_markets",
    "external_position_consensus", "benchmark_race", "kr_earnings", "kr_macro_calendar",
    "interpretation",
)


@dataclass(frozen=True)
class AxisRule:
    """When a network axis is due: base TTL and which market's session shortens it."""

    base_ttl_sec: float
    market_open: Callable[[datetime], bool]


def _kr_open(now: datetime) -> bool:
    return kr_session_open(now)


def _us_open(now: datetime) -> bool:
    return us_session_open(now)


#: The live functions' own TTLs and session gates (``live_axes``), kept across one-shot runs
#: through ``axis_fetch`` — a run every two minutes calls a provider only when its axis is due:
#: during the market's session at the axis TTL, outside it every 30 minutes (the night axis is
#: the reverse: it works while the KR regular session is closed).
NETWORK_AXES: Mapping[str, AxisRule] = {
    "us_futures": AxisRule(live_axes._US_FUTURES_TTL_SEC, lambda now: _kr_open(now) or _us_open(now)),
    "us_realtime": AxisRule(live_axes._US_INDEX_TTL_SEC, _us_open),
    "kr_index_live": AxisRule(live_axes._KR_INDEX_TTL_SEC, _kr_open),
    "kr_night_live": AxisRule(live_axes._KR_NIGHT_TTL_SEC, lambda now: not _kr_open(now)),
    "tokenized_markets": AxisRule(live_axes._TOKENIZED_MARKETS_TTL_SEC, lambda _now: True),
    "external_position_consensus": AxisRule(live_axes._STOCK_WHALE_TTL_SEC, lambda _now: True),
}


def axis_due(rule: AxisRule, fetched_at: str | None, now: datetime) -> bool:
    """Whether a network axis should be fetched this run."""
    at = _parse_iso(fetched_at)
    if at is None:
        return True
    ttl = live_axes._live_ttl_sec(rule.base_ttl_sec, market_open=rule.market_open(now))
    return (now - at).total_seconds() >= ttl


def _not_requested(reason: str) -> dict[str, Any]:
    return {
        "status": "NOT_REQUESTED",
        "rows": [],
        "fetched_at_utc": None,
        "source": None,
        "blank_reason": reason,
    }


#: The legacy export's own reason for an axis this run did not fetch and never observed.
_NO_NETWORK = "one-shot durable surface refresh did not request network enrichment"


def build_system_section(
    state_dir: Path, *, mode: str, env: str, now: datetime, order_capability: dict[str, str]
) -> dict[str, Any]:
    """The control facts the desk projects from the export's ``system`` section.

    Same readers and rules as the legacy ``build_system_section`` for the seven fields the Rust
    desk reads (kill switch fail-safe ACTIVE, pause, mode, env, order capability). The legacy
    runner's heartbeats, runtime manifest and scan-slot supervision are not projected: their
    producer is retired and the Rust runtime owns those facts (plan/UI.md §16).
    """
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
        "order_capability": order_capability,
        "mode": mode,
        "env": env,
        "error": None,
    }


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
    for name in _HEALTH_ORDER:
        section = sections.get(name)
        if isinstance(section, dict):
            out[name] = str(section.get("health") or _section_health(section)[0])
    return out


@dataclass(frozen=True)
class DeskRun:
    sections: dict[str, Any]
    fetched_axes: dict[str, str]
    generated_at_utc: str


def build_desk_sections(
    settings: Any,
    *,
    store: DeskSectionStore,
    now: datetime | None = None,
    allow_network: bool = True,
) -> DeskRun:
    """Recompute :data:`DESK_JOB_SECTIONS` (no file is written here)."""
    now = now or utc_now()
    cutoff = now.astimezone(UTC).isoformat()
    state_dir = resolve_state_dir(settings)
    observe_dir = resolve_observe_dir(settings)
    mode = _resolve_trade_mode(settings)
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    stored = store.read_sections()
    fetched_before = store.axis_fetched_at()
    fetched: dict[str, str] = {}

    def due(axis: str) -> bool:
        return allow_network and axis_due(NETWORK_AXES[axis], fetched_before.get(axis), now)

    frozen_candidates = stored.get("candidates") if isinstance(stored.get("candidates"), dict) else {}

    def frozen(name: str) -> dict[str, Any]:
        value = stored.get(name)
        return value if isinstance(value, dict) else {}

    # The scan that fed the candidate block is retired: the board context is the market-context
    # axis' own recomputation (``market_context_fallback.json``) — what the export already
    # preferred whenever it was newer than the scan's.
    candidates_view = {
        "market_context": readers._read_market_context(None, state_dir),
        "freshness": scan_freshness(_age_minutes(frozen_candidates.get("created_at_utc"), now)),
        "trading_date": frozen_candidates.get("trading_date"),
    }
    market_flows = readers.build_market_flows_section(candidates_view)
    briefing_session = readers.build_briefing_session_section(
        candidates=candidates_view,
        market_flows=market_flows,
        sector_flow=frozen("sector_flow"),
        sector_rs=frozen("sector_rs"),
        intake_funnel=frozen("intake_funnel"),
    )

    # ── network axes: fetched when due, else the stored observation is kept ──
    prior_us = frozen("us_market")
    if due("us_futures"):
        futures = live_axes._us_futures_live()
        fetched["us_futures"] = cutoff
    else:
        futures = prior_us.get("futures_live") or _not_requested(_NO_NETWORK)
    if due("us_realtime"):
        realtime = live_axes._us_realtime_live(settings)
        fetched["us_realtime"] = cutoff
    else:
        realtime = {
            "index_live": prior_us.get("index_live") or _not_requested(_NO_NETWORK),
            "sectors_live": prior_us.get("sectors_live") or _not_requested(_NO_NETWORK),
        }
    us_network = {"futures_live": futures, **realtime}
    if due("kr_index_live"):
        kr_index = live_axes._kr_index_live(settings, prior=stored.get("kr_index_live"))
        fetched["kr_index_live"] = cutoff
    else:
        kr_blank = {k: v for k, v in _not_requested(_NO_NETWORK).items() if k != "status"}
        kr_index = frozen("kr_index_live") or {
            "status": "NOT_REQUESTED",
            "index": dict(kr_blank),
            "kosdaq": dict(kr_blank),
            "sectors": dict(kr_blank),
        }
    if due("kr_night_live"):
        pcts, observed_at = live_axes._us_futures_change_marks(futures)
        kr_night = live_axes._kr_night_live(
            settings, us_futures_pcts=pcts, us_futures_observed_at=observed_at
        )
        fetched["kr_night_live"] = cutoff
    else:
        kr_night = frozen("kr_night_live") or live_axes._kr_night_blank(
            _NO_NETWORK, status="NOT_REQUESTED"
        )
    if due("tokenized_markets"):
        tokenized = live_axes._tokenized_markets_live()
        fetched["tokenized_markets"] = cutoff
    else:
        tokenized = frozen("tokenized_markets") or live_axes._tokenized_markets_blank(
            _NO_NETWORK, status="NOT_REQUESTED"
        )
    if due("external_position_consensus"):
        watch = frozen("watchlist")
        registration, _registration_error = readers._ownership_registration_rows(
            watch.get("rows") or [], state_dir, kr_error=watch.get("error")
        )
        consensus = live_axes._stock_whale_live(registration)
        fetched["external_position_consensus"] = cutoff
    else:
        consensus = frozen("external_position_consensus") or live_axes._stock_whale_blank(
            _NO_NETWORK, status="NOT_REQUESTED"
        )

    sections: dict[str, Any] = {
        "system": build_system_section(
            state_dir,
            mode=mode,
            env=env,
            now=now,
            order_capability=_project_order_capability(settings, mode=mode, env=env),
        ),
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
        "public_figure_posts": readers._read_public_figure_posts(state_dir),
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
        "kr_macro_calendar": readers._read_kr_macro_calendar(state_dir),
    }
    for name, section in sections.items():
        if name in _ENVELOPED and isinstance(section, dict):
            stamp_envelope(section, default_source=DESK_JOB_PRODUCER)
    published = {**{name: stored[name] for name in LEGACY_FROZEN_SECTIONS if name in stored}, **sections}
    sections["producer_roots"] = readers._build_producer_roots(
        published,
        state_dir=state_dir,
        observe_dir=observe_dir,
        ledger_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
    )
    published["producer_roots"] = sections["producer_roots"]
    sections["section_health"] = section_health_index(published)
    return DeskRun(sections=sections, fetched_axes=fetched, generated_at_utc=cutoff)


def run_desk_sections(
    settings: Any,
    *,
    store: DeskSectionStore,
    now: datetime | None = None,
    allow_network: bool = True,
) -> PublishReceipt:
    """Build and publish one run; only rows whose content changed are rewritten."""
    run = build_desk_sections(settings, store=store, now=now, allow_network=allow_network)
    return store.publish(
        run.sections,
        generated_at_utc=run.generated_at_utc,
        surface_schema=SURFACE_SNAPSHOT_SCHEMA,
        fetched_axes=run.fetched_axes,
    )


__all__ = [
    "DESK_JOB_SECTIONS",
    "LEGACY_FROZEN_SECTIONS",
    "NETWORK_AXES",
    "axis_due",
    "build_desk_sections",
    "build_system_section",
    "run_desk_sections",
    "section_health_index",
    "stamp_envelope",
]
