"""Append-only storage for verified public-figure source posts."""

from __future__ import annotations

import hashlib
import json
import sqlite3
from collections.abc import Iterable, Mapping
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

# 저장 파일명 SSOT — writer(데스크 리프레시)·reader(surface export·분석 워커)가 같은 파일을 본다.
PUBLIC_FIGURE_STORE_FILENAME = "public_figure_posts.sqlite3"


def _sort_key_utc(value: object) -> str:
    """Normalise a published timestamp for the ordering column.

    ``ORDER BY published_at_utc DESC`` is a *string* sort, so a publisher emitting
    ``+09:00`` offsets next to ``Z`` ones would be ordered by digits instead of by real
    time.  Only the indexed column is normalised; ``payload_json`` keeps the publisher's
    original string as immutable evidence.  Unparseable values are stored verbatim rather
    than dropped or zeroed.
    """
    text = str(value or "").strip()
    if not text:
        return text
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return text
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _canonical(row: Mapping[str, Any]) -> str:
    return json.dumps(dict(row), ensure_ascii=False, sort_keys=True, separators=(",", ":"))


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
                CREATE TABLE IF NOT EXISTS public_figure_post_revisions (
                  post_id TEXT NOT NULL,
                  revision_sha256 TEXT NOT NULL,
                  observed_at_utc TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  PRIMARY KEY (post_id, revision_sha256)
                );
                """
            )

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.path, timeout=10.0)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    def capture(self, posts: Iterable[Mapping[str, Any]]) -> list[dict[str, str]]:
        """Insert new posts and return a receipt for every post that was not inserted.

        ``post_id`` is a person+guid hash while the conflict check compares the body, so a
        publisher fixing a typo in an already captured title re-arrives with the same id and
        a different payload.  Raising there aborted the whole SQLite transaction, which
        rolled back every *new* post of the same poll; the next poll re-fetched the same
        edited item and failed again, so the feed was permanently blocked.  The revision is
        now isolated per row: the captured original is never rewritten, the changed
        observation is appended to ``public_figure_post_revisions`` and reported back.
        """
        receipts: list[dict[str, str]] = []
        with self._connect() as connection:
            for source in posts:
                row = dict(source)
                post_id = str(row.get("post_id") or "").strip()
                if not post_id:
                    raise ValueError("post_id is required")
                payload = _canonical(row)
                existing = connection.execute(
                    "SELECT payload_json FROM public_figure_posts WHERE post_id=?", (post_id,)
                ).fetchone()
                if existing is not None:
                    existing_payload = json.loads(existing["payload_json"])
                    # ``collected_at_utc`` is a retry observation, not part of the immutable post
                    # identity.  Comparing the full payload made every scheduled re-fetch of an
                    # unchanged RSS item conflict solely because it was seen again one minute later.
                    existing_payload.pop("collected_at_utc", None)
                    comparable = {
                        key: value for key, value in row.items() if key != "collected_at_utc"
                    }
                    if existing_payload != comparable:
                        receipts.append(
                            self._record_revision(connection, post_id, row, comparable, payload)
                        )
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
                        _sort_key_utc(row["published_at_utc"]),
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
        return receipts

    @staticmethod
    def _record_revision(
        connection: sqlite3.Connection,
        post_id: str,
        row: Mapping[str, Any],
        comparable: Mapping[str, Any],
        payload: str,
    ) -> dict[str, str]:
        """Append an edited re-observation without touching the captured original."""
        revision_sha256 = hashlib.sha256(_canonical(comparable).encode()).hexdigest()
        observed_at = str(row.get("collected_at_utc") or "")
        connection.execute(
            """
            INSERT OR IGNORE INTO public_figure_post_revisions (
              post_id, revision_sha256, observed_at_utc, payload_json
            ) VALUES (?, ?, ?, ?)
            """,
            (post_id, revision_sha256, observed_at, payload),
        )
        return {
            "post_id": post_id,
            "reason": "SOURCE_CONTENT_REVISED",
            "revision_sha256": revision_sha256,
            "observed_at_utc": observed_at,
        }

    def latest(self, *, limit: int = 100) -> list[dict[str, Any]]:
        with self._connect() as connection:
            rows = connection.execute(
                "SELECT payload_json FROM public_figure_posts ORDER BY published_at_utc DESC LIMIT ?",
                (max(1, min(limit, 500)),),
            ).fetchall()
        return [json.loads(row["payload_json"]) for row in rows]

    def revisions(self, post_id: str) -> list[dict[str, Any]]:
        """Edited re-observations of an already captured post, oldest observation first."""
        with self._connect() as connection:
            rows = connection.execute(
                """
                SELECT payload_json FROM public_figure_post_revisions
                WHERE post_id=? ORDER BY observed_at_utc, revision_sha256
                """,
                (post_id,),
            ).fetchall()
        return [json.loads(row["payload_json"]) for row in rows]


__all__ = ["PUBLIC_FIGURE_STORE_FILENAME", "PublicFigureStore"]
