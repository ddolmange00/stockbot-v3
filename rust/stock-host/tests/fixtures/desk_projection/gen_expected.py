"""Regenerate ``expected.json`` — the Python projection of the desk sections for the inputs in
``sources/``, which the Rust projection (``stock_host::legacy_import::desk_projection``) must
reproduce (``tests/surface_desk_projection.rs``).

Run from the repository root with the project interpreter:

    .venv\\Scripts\\python.exe rust\\stock-host\\tests\\fixtures\\desk_projection\\gen_expected.py

Every expected section comes from calling the real Python projection — nothing is re-implemented
here: ``stockbot.surface.desk_sections.reference.project_desk_sections`` (the legacy export's own
readers composed as the v1 desk job ran them). The XKRX holiday table the Rust side reads as the
``kr_calendar`` observation is ``build.build_kr_calendar`` of the same ``exchange_calendars``
calendar the Python ``_kr_confirmed_non_trading_session`` asks.

Imports no retired module (``stockbot.shared.legacy_retirement``): the reference reads files and
two SQLite stores, no export, runner or portfolio graph. Writes only ``expected.json`` next to this
script; the throw-away state root (the sources copied, the two SQLite stores built from their JSON
rows exactly as the Rust test builds them) lives under the system temp directory and is removed.

Sources (``sources/``, built once from public official data samples and synthetic files):

* ``state/`` — the durable files under ``data/state`` (news/calendar caches, the market-context
  fallback, the kill switch and pause, the brief store, the public-figure digest caches);
* ``macro_release_snapshots.json`` — rows of ``macro_releases.sqlite3`` (``event_id,
  captured_at_utc, source_type, payload_json, raw_sha256``);
* ``public_figure_posts.json`` — rows of ``public_figure_posts.sqlite3``;
* ``store.json`` — the desk section store's frozen sections and observations. ``{state_dir}``-style
  placeholders in ``job_facts`` stay placeholders (the reference copies them verbatim; the Rust
  test substitutes its own root on both sides).
"""
from __future__ import annotations

import gc
import json
import shutil
import sqlite3
import sys
import tempfile
from contextlib import closing
from datetime import datetime
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[4]
sys.path.insert(0, str(REPO))

from stockbot.analysis.public_figure_store import PublicFigureStore  # noqa: E402
from stockbot.market_data.macro_release_store import MacroReleaseStore  # noqa: E402
from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none  # noqa: E402
from stockbot.surface.desk_sections.build import build_kr_calendar  # noqa: E402
from stockbot.surface.desk_sections.reference import project_desk_sections  # noqa: E402

SOURCES = HERE / "sources"
#: The legacy fixture's ``now_a`` (KR session open, Wednesday) and ten days later (Saturday).
NOW_A = "2026-09-23T03:02:00+00:00"
NOW_B = "2026-10-03T03:00:00+00:00"

MACRO_COLUMNS = ("event_id", "captured_at_utc", "source_type", "payload_json", "raw_sha256")
FIGURE_COLUMNS = (
    "post_id", "person_id", "published_at_utc", "collected_at_utc", "source_url", "raw_title",
    "raw_excerpt", "raw_sha256", "mapped_symbols_json", "interpretation_json", "payload_json",
)


def build_state(root: Path) -> Path:
    state = root / "data" / "state"
    shutil.copytree(SOURCES / "state", state)
    macro = state / "macro_releases.sqlite3"
    MacroReleaseStore(macro)  # the store's own DDL
    with closing(sqlite3.connect(macro)) as conn, conn:
        rows = json.loads((SOURCES / "macro_release_snapshots.json").read_text(encoding="utf-8"))
        conn.executemany(
            f"INSERT INTO macro_release_snapshots ({', '.join(MACRO_COLUMNS)}) VALUES (?, ?, ?, ?, ?)",
            [tuple(row) for row in rows],
        )
    figures = state / "public_figure_posts.sqlite3"
    PublicFigureStore(figures)
    with closing(sqlite3.connect(figures)) as conn, conn:
        posts = json.loads((SOURCES / "public_figure_posts.json").read_text(encoding="utf-8"))
        conn.executemany(
            f"INSERT INTO public_figure_posts ({', '.join(FIGURE_COLUMNS)}) "
            f"VALUES ({', '.join('?' for _ in FIGURE_COLUMNS)})",
            [tuple(post[column] for column in FIGURE_COLUMNS) for post in posts],
        )
    return state


def main() -> None:
    store = json.loads((SOURCES / "store.json").read_text(encoding="utf-8"))
    kr_calendar = build_kr_calendar(xkrx_calendar_or_none())
    observations = {**store["observations"], "kr_calendar": kr_calendar}
    cases: dict[str, object] = {}
    with tempfile.TemporaryDirectory(
        prefix="desk-projection-gen-", ignore_cleanup_errors=True
    ) as tmp:
        full = build_state(Path(tmp) / "full")
        empty = Path(tmp) / "empty" / "data" / "state"
        empty.mkdir(parents=True)
        for name, state, now, with_store in (
            ("full_a", full, NOW_A, True),
            ("full_b", full, NOW_B, True),
            ("empty", empty, NOW_A, False),
        ):
            sections = project_desk_sections(
                state_dir=state,
                frozen=store["frozen"] if with_store else {},
                observations=observations if with_store else {},
                now=datetime.fromisoformat(now),
            )
            cases[name] = {
                "now": now,
                "state": "full" if state == full else "empty",
                "with_store": with_store,
                "sections": sections,
            }
        gc.collect()  # the readers' SQLite handles close with their objects (Windows file locks)
    document = {"kr_calendar": kr_calendar, "cases": cases}
    text = json.dumps(document, ensure_ascii=False, indent=1, sort_keys=True, allow_nan=False)
    (HERE / "expected.json").write_text(text + "\n", encoding="utf-8")
    print(f"wrote {HERE / 'expected.json'} ({len(text)} chars)")


if __name__ == "__main__":
    main()
