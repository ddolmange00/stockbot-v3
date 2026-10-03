"""Rebuildable local hybrid index for the canonical JSON knowledge base.

SQLite FTS5 supplies exact lexical/BM25 retrieval.  When the filtered candidate set is larger than
the prompt budget, the already-installed local Qwen embedding model supplies a second ranking and
Reciprocal Rank Fusion combines both ranks.  JSON files remain the source of truth; this database
may always be rebuilt and is never read by execution/risk code.
"""
from __future__ import annotations

import hashlib
import math
import re
import sqlite3
from array import array
from collections.abc import Sequence
from pathlib import Path
from typing import Protocol

import httpx

from stockbot.shared.contracts.knowledge_item import KnowledgeItem
from stockbot.shared.local_llm import DEFAULT_LOCAL_EMBEDDING_MODEL, OLLAMA_EMBED_URL
from stockbot.shared.paths import knowledge_index_path

INDEX_SCHEMA_VERSION = "knowledge_hybrid_index.v1"
DEFAULT_RRF_K = 60
DEFAULT_CANDIDATE_POOL = 50
_EMBED_TIMEOUT_SEC = 120.0
_QUERY_TASK = (
    "Retrieve evidence relevant to evaluating a stock's business, financial quality, valuation, "
    "filing risks, catalysts, market context, and trading horizon."
)
_WORD = re.compile(r"[0-9A-Za-z가-힣][0-9A-Za-z가-힣._-]*")


class EmbeddingProvider(Protocol):
    model: str

    def embed_documents(self, texts: Sequence[str]) -> list[list[float]]: ...

    def embed_query(self, text: str) -> list[float]: ...


class OllamaEmbeddingProvider:
    """Local-only Qwen embeddings; each call unloads to avoid competing with the 14B GPU model."""

    def __init__(self, model: str = DEFAULT_LOCAL_EMBEDDING_MODEL) -> None:
        self.model = model

    def _embed(self, texts: Sequence[str]) -> list[list[float]]:
        response = httpx.post(
            OLLAMA_EMBED_URL,
            json={
                "model": self.model,
                "input": list(texts),
                "truncate": False,
                # The 12 GB GPU cannot keep this model beside the 14B adviser without offload.
                "keep_alive": 0,
            },
            timeout=_EMBED_TIMEOUT_SEC,
        )
        response.raise_for_status()
        body = response.json()
        embeddings = body.get("embeddings")
        if not isinstance(embeddings, list) or len(embeddings) != len(texts):
            raise ValueError("Ollama embedding response count mismatch")
        result: list[list[float]] = []
        for row in embeddings:
            if not isinstance(row, list) or not row:
                raise ValueError("Ollama returned an empty embedding")
            result.append([float(value) for value in row])
        return result

    def embed_documents(self, texts: Sequence[str]) -> list[list[float]]:
        return self._embed(texts)

    def embed_query(self, text: str) -> list[float]:
        instructed = f"Instruct: {_QUERY_TASK}\nQuery: {text.strip()}"
        return self._embed([instructed])[0]


def _document_text(item: KnowledgeItem) -> str:
    metadata = " ".join(
        value for value in (
            item.kind, item.symbol or "", item.sector or "", " ".join(item.tags),
        ) if value
    )
    return f"{metadata}\n{item.title}\n{item.content}"


def _content_hash(item: KnowledgeItem) -> str:
    return hashlib.sha256(_document_text(item).encode("utf-8")).hexdigest()


def _connect(path: Path) -> sqlite3.Connection:
    path.parent.mkdir(parents=True, exist_ok=True)
    connection = sqlite3.connect(path, timeout=10.0)
    connection.row_factory = sqlite3.Row
    connection.execute("PRAGMA foreign_keys=ON")
    connection.execute("PRAGMA journal_mode=WAL")
    connection.execute("PRAGMA synchronous=NORMAL")
    connection.executescript(
        """
        CREATE TABLE IF NOT EXISTS index_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS knowledge_items (
            rowid INTEGER PRIMARY KEY,
            item_id TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL,
            title TEXT NOT NULL,
            content TEXT NOT NULL,
            tags TEXT NOT NULL,
            symbol TEXT,
            sector TEXT,
            published_date TEXT,
            registered_at TEXT NOT NULL,
            content_hash TEXT NOT NULL
        );
        CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_fts USING fts5(
            title, content, tags,
            content='knowledge_items', content_rowid='rowid',
            tokenize='unicode61', prefix='2 3'
        );
        CREATE TRIGGER IF NOT EXISTS knowledge_items_ai AFTER INSERT ON knowledge_items BEGIN
            INSERT INTO knowledge_fts(rowid, title, content, tags)
            VALUES (new.rowid, new.title, new.content, new.tags);
        END;
        CREATE TRIGGER IF NOT EXISTS knowledge_items_ad AFTER DELETE ON knowledge_items BEGIN
            INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
            VALUES ('delete', old.rowid, old.title, old.content, old.tags);
        END;
        CREATE TRIGGER IF NOT EXISTS knowledge_items_au AFTER UPDATE ON knowledge_items BEGIN
            INSERT INTO knowledge_fts(knowledge_fts, rowid, title, content, tags)
            VALUES ('delete', old.rowid, old.title, old.content, old.tags);
            INSERT INTO knowledge_fts(rowid, title, content, tags)
            VALUES (new.rowid, new.title, new.content, new.tags);
        END;
        CREATE TABLE IF NOT EXISTS knowledge_embeddings (
            item_id TEXT NOT NULL REFERENCES knowledge_items(item_id) ON DELETE CASCADE,
            model TEXT NOT NULL,
            dimensions INTEGER NOT NULL,
            vector BLOB NOT NULL,
            content_hash TEXT NOT NULL,
            PRIMARY KEY (item_id, model)
        );
        """
    )
    connection.execute(
        "INSERT OR REPLACE INTO index_meta(key, value) VALUES ('schema_version', ?)",
        (INDEX_SCHEMA_VERSION,),
    )
    # Initialization must not leave a writer transaction through provider IO.
    connection.commit()
    return connection


def _row_values(item: KnowledgeItem) -> tuple[object, ...]:
    return (
        item.kind, item.title, item.content, " ".join(item.tags), item.symbol, item.sector,
        item.published_date, item.registered_at, _content_hash(item), item.item_id,
    )


def sync_knowledge_index(
    items: Sequence[KnowledgeItem], *, knowledge_root: str | Path | None = None,
) -> Path:
    """Transactionally synchronize the derived index with canonical parsed items."""
    path = Path(knowledge_index_path(knowledge_root))
    connection = _connect(path)
    try:
        incoming = {item.item_id: item for item in items}
        existing = {
            str(row["item_id"]): str(row["content_hash"])
            for row in connection.execute("SELECT item_id, content_hash FROM knowledge_items")
        }
        with connection:
            stale = set(existing).difference(incoming)
            connection.executemany(
                "DELETE FROM knowledge_items WHERE item_id = ?",
                ((item_id,) for item_id in stale),
            )
            for item_id, item in incoming.items():
                digest = _content_hash(item)
                if item_id not in existing:
                    connection.execute(
                        """INSERT INTO knowledge_items(
                            kind,title,content,tags,symbol,sector,published_date,registered_at,
                            content_hash,item_id
                        ) VALUES (?,?,?,?,?,?,?,?,?,?)""",
                        _row_values(item),
                    )
                elif existing[item_id] != digest:
                    connection.execute(
                        """UPDATE knowledge_items SET
                            kind=?,title=?,content=?,tags=?,symbol=?,sector=?,published_date=?,
                            registered_at=?,content_hash=? WHERE item_id=?""",
                        _row_values(item),
                    )
            corpus_hash = hashlib.sha256(
                "|".join(
                    f"{item_id}:{_content_hash(incoming[item_id])}"
                    for item_id in sorted(incoming)
                ).encode()
            ).hexdigest()
            connection.execute(
                "INSERT OR REPLACE INTO index_meta(key, value) VALUES ('corpus_hash', ?)",
                (corpus_hash,),
            )
            connection.execute(
                "INSERT OR REPLACE INTO index_meta(key, value) VALUES ('item_count', ?)",
                (str(len(incoming)),),
            )
    finally:
        connection.close()
    return path


def _fts_query(text: str) -> str | None:
    terms = list(dict.fromkeys(match.group(0) for match in _WORD.finditer(text)))[:20]
    if not terms:
        return None
    return " OR ".join(f'"{term.replace(chr(34), chr(34) * 2)}"' for term in terms)


def _lexical_ranking(
    connection: sqlite3.Connection, query: str, items: Sequence[KnowledgeItem], *, limit: int,
) -> list[str]:
    expression = _fts_query(query)
    if expression is None:
        return []
    # BM25 statistics and LIMIT must see the already filtered captured group.
    # The shared FTS cache can contain other/future/replaced items; it is not
    # this query's source. TEMP rows are connection-local, never another corpus.
    connection.execute("DROP TABLE IF EXISTS temp.knowledge_candidate_fts")
    connection.execute("""CREATE VIRTUAL TABLE temp.knowledge_candidate_fts USING fts5(
        item_id UNINDEXED, title, content, tags, tokenize='unicode61', prefix='2 3')""")
    connection.executemany("INSERT INTO knowledge_candidate_fts(item_id,title,content,tags) VALUES (?,?,?,?)",
        ((item.item_id, item.title, item.content, " ".join(item.tags)) for item in items))
    connection.commit()
    return [str(row["item_id"]) for row in connection.execute(
        """SELECT item_id, bm25(knowledge_candidate_fts, 0.0, 4.0, 1.0, 2.0) AS score
           FROM knowledge_candidate_fts WHERE knowledge_candidate_fts MATCH ?
           ORDER BY score ASC, item_id ASC LIMIT ?""", (expression, limit))]


def _normalized_blob(values: Sequence[float]) -> tuple[int, bytes]:
    vector = [float(value) for value in values]
    norm = math.sqrt(math.fsum(value * value for value in vector))
    if not vector or not math.isfinite(norm) or norm <= 0:
        raise ValueError("embedding vector must be finite and non-zero")
    packed = array("f", (value / norm for value in vector))
    return len(packed), packed.tobytes()


def _blob_values(blob: bytes, dimensions: int) -> array:
    if not isinstance(blob, bytes):
        raise ValueError("stored embedding vector is not a byte blob")
    values = array("f")
    values.frombytes(blob)
    if len(values) != dimensions or any(not math.isfinite(value) for value in values):
        raise ValueError("stored embedding dimensions do not match its blob")
    return values


def _ensure_embeddings(
    connection: sqlite3.Connection,
    items: Sequence[KnowledgeItem],
    provider: EmbeddingProvider,
) -> dict[str, tuple[int, bytes]]:
    expected = {item.item_id: _content_hash(item) for item in items}
    captured = {str(row["item_id"]): (int(row["dimensions"]), row["vector"])
        for row in connection.execute("SELECT item_id, content_hash, dimensions, vector FROM knowledge_embeddings WHERE model = ?", (provider.model,))
        if expected.get(str(row["item_id"])) == str(row["content_hash"])}
    missing = [item for item in items if item.item_id not in captured]
    if not missing:
        return captured
    vectors = provider.embed_documents([_document_text(item) for item in missing])
    if len(vectors) != len(missing):
        raise ValueError("embedding provider returned the wrong document count")
    prepared = [(item, *_normalized_blob(vector)) for item, vector in zip(missing, vectors, strict=True)]
    with connection:
        for item, dimensions, blob in prepared:
            connection.execute(
                """INSERT OR REPLACE INTO knowledge_embeddings(
                    item_id,model,dimensions,vector,content_hash
                ) VALUES (?,?,?,?,?)""",
                (item.item_id, provider.model, dimensions, blob, _content_hash(item)),
            )
            captured[item.item_id] = (dimensions, blob)
    return captured


def _dense_ranking(
    connection: sqlite3.Connection,
    items: Sequence[KnowledgeItem],
    query: str,
    provider: EmbeddingProvider,
    *,
    limit: int,
) -> list[str]:
    captured = _ensure_embeddings(connection, items, provider)
    query_dimensions, query_blob = _normalized_blob(provider.embed_query(query))
    query_values = _blob_values(query_blob, query_dimensions)
    scored: list[tuple[float, str]] = []
    for item in items:
        dimensions, blob = captured[item.item_id]
        if dimensions != query_dimensions:
            raise ValueError("captured document/query embedding dimensions differ")
        values = _blob_values(blob, dimensions)
        score = math.fsum(left * right for left, right in zip(query_values, values, strict=True))
        scored.append((score, item.item_id))
    scored.sort(key=lambda row: (-row[0], row[1]))
    return [item_id for _score, item_id in scored[:limit]]


def _rrf(rankings: Sequence[Sequence[str]], original: Sequence[str], *, limit: int) -> list[str]:
    scores: dict[str, float] = {}
    for ranking in rankings:
        for rank, item_id in enumerate(ranking, start=1):
            scores[item_id] = scores.get(item_id, 0.0) + 1.0 / (DEFAULT_RRF_K + rank)
    original_rank = {item_id: rank for rank, item_id in enumerate(original)}
    ranked = sorted(scores, key=lambda item_id: (-scores[item_id], original_rank[item_id]))
    ranked.extend(item_id for item_id in original if item_id not in scores)
    return ranked[:limit]


def hybrid_rank_knowledge(
    items: Sequence[KnowledgeItem],
    query: str,
    *,
    knowledge_root: str | Path | None = None,
    corpus_items: Sequence[KnowledgeItem] | None = None,
    limit: int = DEFAULT_CANDIDATE_POOL,
    embedding_provider: EmbeddingProvider | None = None,
) -> tuple[list[str], dict[str, object]]:
    """Rank already-authorized candidates; metadata filtering must happen before this call."""
    if not items or limit <= 0:
        return [], {"mode": "EMPTY", "lexical_count": 0, "dense_count": 0}
    path = sync_knowledge_index(corpus_items or items, knowledge_root=knowledge_root)
    connection = _connect(path)
    lexical: list[str] = []
    dense: list[str] = []
    error: str | None = None
    try:
        lexical = _lexical_ranking(
            connection, query, items, limit=limit,
        )
        if embedding_provider is not None:
            try:
                dense = _dense_ranking(
                    connection, items, query, embedding_provider, limit=limit,
                )
            except (httpx.HTTPError, OSError, ValueError, sqlite3.Error) as exc:
                error = f"{type(exc).__name__}: {exc}"[:300]
        rankings = [ranking for ranking in (lexical, dense) if ranking]
        ranked = _rrf(
            rankings, [item.item_id for item in items], limit=min(limit, len(items)),
        )
        mode = "HYBRID_RRF" if lexical and dense else "DENSE" if dense else "FTS5_BM25"
        if not rankings:
            mode = "RECENCY_FALLBACK"
        with connection:
            for key, value in (
                ("last_search_mode", mode),
                ("last_embedding_model", embedding_provider.model if embedding_provider else "none"),
                ("last_embedding_error", error or "none"),
            ):
                connection.execute(
                    "INSERT OR REPLACE INTO index_meta(key, value) VALUES (?, ?)",
                    (key, value),
                )
        return ranked, {
            "mode": mode,
            "lexical_count": len(lexical),
            "dense_count": len(dense),
            "embedding_model": embedding_provider.model if embedding_provider else None,
            "embedding_error": error,
            "candidate_item_ids": [item.item_id for item in items],
            "lexical_item_ids": lexical,
            "dense_item_ids": dense,
            "ranked_item_ids": ranked,
            "rrf_k": DEFAULT_RRF_K,
            "lexical_scope": "FILTERED_CAPTURED_GROUP_BM25_STATS_AND_LIMIT",
            "dense_scope": "CAPTURED_DOCUMENT_HASH_MATCHED_VECTORS_NO_CACHE_REREAD",
        }
    finally:
        connection.close()


def knowledge_index_status(
    knowledge_root: str | Path | None = None,
) -> dict[str, object]:
    path = knowledge_index_path(knowledge_root)
    if not path.is_file():
        return {"status": "NOT_BUILT", "path": str(path)}
    try:
        connection = sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=2.0)
        try:
            meta = dict(connection.execute("SELECT key, value FROM index_meta"))
            items = int(connection.execute("SELECT count(*) FROM knowledge_items").fetchone()[0])
            embeddings = int(
                connection.execute("SELECT count(*) FROM knowledge_embeddings").fetchone()[0]
            )
        finally:
            connection.close()
    except (OSError, ValueError, sqlite3.Error) as exc:
        return {"status": "BROKEN", "path": str(path), "error": str(exc)[:300]}
    return {
        "status": "OK",
        "path": str(path),
        "schema_version": meta.get("schema_version"),
        "items": items,
        "embeddings": embeddings,
        "last_search_mode": meta.get("last_search_mode"),
        "embedding_model": meta.get("last_embedding_model"),
        "embedding_error": (
            None if meta.get("last_embedding_error") in (None, "none")
            else meta.get("last_embedding_error")
        ),
    }


__all__ = [
    "DEFAULT_CANDIDATE_POOL",
    "INDEX_SCHEMA_VERSION",
    "EmbeddingProvider",
    "OllamaEmbeddingProvider",
    "hybrid_rank_knowledge",
    "knowledge_index_status",
    "sync_knowledge_index",
]
