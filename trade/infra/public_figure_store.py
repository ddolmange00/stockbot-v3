"""Append-only storage for verified public-figure source posts."""

from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterable, Mapping
from pathlib import Path
from typing import Any


class PublicFigureStore:
    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with self._connect() as connection:
            connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS public_figure_posts (
                  post_id TEXT PRIMARY KEY,
                  person_id TEXT NOT NULL,
                  published_at_utc TEXT NOT NULL,
                  collected_at_utc TEXT NOT NULL,
                  source_url TEXT NOT NULL,
                  raw_title TEXT,
                  raw_excerpt TEXT,
                  raw_sha256 TEXT NOT NULL,
                  mapped_symbols_json TEXT NOT NULL,
                  interpretation_json TEXT,
                  payload_json TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS public_figure_published
                ON public_figure_posts(published_at_utc DESC);
                """
            )

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.path, timeout=10.0)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    def capture(self, posts: Iterable[Mapping[str, Any]]) -> None:
        with self._connect() as connection:
            for source in posts:
                row = dict(source)
                post_id = str(row.get("post_id") or "").strip()
                if not post_id:
                    raise ValueError("post_id is required")
                payload = json.dumps(
                    row, ensure_ascii=False, sort_keys=True, separators=(",", ":")
                )
                existing = connection.execute(
                    "SELECT payload_json FROM public_figure_posts WHERE post_id=?", (post_id,)
                ).fetchone()
                if existing is not None:
                    existing_payload = json.loads(existing["payload_json"])
                    # ``collected_at_utc`` is a retry observation, not part of the immutable post
                    # identity.  Comparing the full payload made every scheduled re-fetch of an
                    # unchanged RSS item conflict solely because it was seen again one minute later.
                    existing_payload.pop("collected_at_utc", None)
                    comparable = dict(row)
                    comparable.pop("collected_at_utc", None)
                    if existing_payload != comparable:
                        raise ValueError(f"immutable post conflict for {post_id}")
                    continue
                connection.execute(
                    """
                    INSERT INTO public_figure_posts (
                      post_id, person_id, published_at_utc, collected_at_utc, source_url,
                      raw_title, raw_excerpt, raw_sha256, mapped_symbols_json,
                      interpretation_json, payload_json
                    ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
                    """,
                    (
                        post_id,
                        row["person_id"],
                        row["published_at_utc"],
                        row["collected_at_utc"],
                        row["source_url"],
                        row.get("raw_title"),
                        row.get("raw_excerpt"),
                        row["raw_sha256"],
                        json.dumps(row.get("mapped_symbols") or []),
                        json.dumps(row["interpretation"], ensure_ascii=False)
                        if row.get("interpretation") is not None
                        else None,
                        payload,
                    ),
                )

    def latest(self, *, limit: int = 100) -> list[dict[str, Any]]:
        with self._connect() as connection:
            rows = connection.execute(
                "SELECT payload_json FROM public_figure_posts ORDER BY published_at_utc DESC LIMIT ?",
                (max(1, min(limit, 500)),),
            ).fetchall()
        return [json.loads(row["payload_json"]) for row in rows]


__all__ = ["PublicFigureStore"]
