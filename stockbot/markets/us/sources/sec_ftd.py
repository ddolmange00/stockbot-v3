"""Immutable SQLite index for the SEC fails-to-deliver bulk files."""
from __future__ import annotations

import csv
import hashlib
import io
import json
import sqlite3
import zipfile
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

SEC_FTD_SCHEMA = "sec_ftd_index.v1"
SEC_FTD_PARSER_REVISION = "sec_ftd_parser.v1"
_SOURCE_PAGE = "https://www.sec.gov/data-research/sec-markets-data/fails-deliver-data"


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def _parse_date(value: object) -> str | None:
    text = str(value or "").strip()
    try:
        return datetime.strptime(text, "%Y%m%d").date().isoformat()
    except ValueError:
        return None


def _number(value: object) -> float | None:
    try:
        number = float(str(value or "").strip())
    except ValueError:
        return None
    return number if number >= 0 else None


def build_sec_ftd_index(
    source_paths: tuple[Path, ...], output_dir: Path, *,
    source_urls: tuple[str | None, ...] | None = None, downloaded_at: str | None = None,
) -> dict[str, Any]:
    """Stream official pipe-delimited ZIP members into a content-addressed SQLite generation."""
    if not source_paths:
        raise ValueError("at least one SEC FTD archive is required")
    paths = tuple(Path(path).resolve() for path in source_paths)
    if any(not path.is_file() for path in paths):
        raise FileNotFoundError("SEC FTD source archive is missing")
    urls = source_urls or (None,) * len(paths)
    if len(urls) != len(paths):
        raise ValueError("source_urls count must match source_paths")
    sources = tuple(sorted(
        ({"path": str(path), "sha256": _sha256(path), "size_bytes": path.stat().st_size,
          "url": url} for path, url in zip(paths, urls, strict=True)),
        key=lambda item: (item["sha256"], item["path"]),
    ))
    generation_sources = tuple(
        {"sha256": source["sha256"], "size_bytes": source["size_bytes"]}
        for source in sources
    )
    generation = "ftd_" + hashlib.sha256(json.dumps(
        {"parser": SEC_FTD_PARSER_REVISION, "sources": generation_sources}, sort_keys=True,
        separators=(",", ":"),
    ).encode()).hexdigest()[:24]
    output_dir = Path(output_dir).resolve()
    generation_dir = output_dir / "generations" / generation
    db_path = generation_dir / "index.sqlite"
    existing = read_json_or_none(generation_dir / "manifest.json")
    if (
        isinstance(existing, dict)
        and existing.get("schema_version") == SEC_FTD_SCHEMA
        and existing.get("parser_revision") == SEC_FTD_PARSER_REVISION
        and db_path.is_file()
        and existing.get("index_sha256") == _sha256(db_path)
    ):
        output_dir.mkdir(parents=True, exist_ok=True)
        write_json(output_dir / "current.json", existing)
        return existing
    generation_dir.mkdir(parents=True, exist_ok=True)
    temporary = generation_dir / "index.sqlite.tmp"
    if temporary.exists():
        temporary.unlink()
    connection = sqlite3.connect(temporary)
    row_count = 0
    try:
        connection.execute("PRAGMA journal_mode=OFF")
        connection.execute("PRAGMA synchronous=OFF")
        connection.execute("""
            CREATE TABLE ftd (
                settlement_date TEXT NOT NULL,
                cusip TEXT NOT NULL,
                symbol TEXT NOT NULL,
                quantity INTEGER NOT NULL,
                description TEXT NOT NULL,
                price REAL,
                source_name TEXT NOT NULL,
                PRIMARY KEY (settlement_date, cusip, symbol)
            )
        """)
        for source in sources:
            path = Path(str(source["path"]))
            with zipfile.ZipFile(path) as archive:
                for member in sorted(archive.namelist()):
                    if member.endswith("/"):
                        continue
                    with archive.open(member) as raw:
                        text = io.TextIOWrapper(raw, encoding="latin-1", errors="replace", newline="")
                        reader = csv.DictReader(text, delimiter="|")
                        batch: list[tuple[Any, ...]] = []
                        for row in reader:
                            settlement = _parse_date(row.get("SETTLEMENT DATE"))
                            symbol = str(row.get("SYMBOL") or "").strip().upper()
                            cusip = str(row.get("CUSIP") or "").strip().upper()
                            quantity = _number(row.get("QUANTITY (FAILS)"))
                            if settlement is None or not symbol or not cusip or quantity is None:
                                continue
                            price = _number(row.get("PRICE"))
                            batch.append((
                                settlement, cusip, symbol, int(quantity),
                                str(row.get("DESCRIPTION") or "").strip(), price, member,
                            ))
                            if len(batch) >= 10_000:
                                connection.executemany(
                                    "INSERT OR REPLACE INTO ftd VALUES (?,?,?,?,?,?,?)", batch,
                                )
                                row_count += len(batch)
                                batch.clear()
                        if batch:
                            connection.executemany(
                                "INSERT OR REPLACE INTO ftd VALUES (?,?,?,?,?,?,?)", batch,
                            )
                            row_count += len(batch)
        connection.execute("CREATE INDEX idx_ftd_symbol_date ON ftd(symbol, settlement_date DESC)")
        row_count = int(connection.execute("SELECT COUNT(*) FROM ftd").fetchone()[0])
        connection.commit()
    finally:
        connection.close()
    temporary.replace(db_path)
    observed = downloaded_at or datetime.now(UTC).isoformat()
    manifest = {
        "schema_version": SEC_FTD_SCHEMA, "parser_revision": SEC_FTD_PARSER_REVISION,
        "generation": generation, "downloaded_at": observed, "row_count": row_count,
        "sources": list(sources), "index_path": str(db_path), "index_sha256": _sha256(db_path),
    }
    write_json(generation_dir / "manifest.json", manifest)
    output_dir.mkdir(parents=True, exist_ok=True)
    write_json(output_dir / "current.json", manifest)
    return manifest


@dataclass(frozen=True)
class SecFtdCusip:
    """The CUSIP the SEC fails-to-deliver file printed beside a ticker (its latest row before the
    cutoff) — a symbol-specific CUSIP source that needs no 13D/G filing."""

    cusip: str
    settlement_date: str
    generation: str
    #: Other CUSIPs the same ticker carried inside the look-back (a reverse split or a holding-company
    #: reorganisation issues a new CUSIP; the latest row is the security trading under the ticker).
    earlier_cusips: tuple[str, ...] = ()


class SecFtdCacheClient:
    def __init__(self, root: Path) -> None:
        self.root = Path(root).resolve()

    def _open(self, pit_cutoff: str) -> tuple[dict[str, Any], datetime, sqlite3.Connection]:
        manifest = read_json_or_none(self.root / "current.json")
        if not isinstance(manifest, dict) or manifest.get("schema_version") != SEC_FTD_SCHEMA:
            raise FileNotFoundError("SEC FTD current generation is not ingested")
        cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
        observed = datetime.fromisoformat(str(manifest["downloaded_at"]).replace("Z", "+00:00"))
        if observed > cutoff:
            raise ValueError("SEC FTD generation was observed after the PIT cutoff")
        db_path = Path(str(manifest["index_path"]))
        if not db_path.is_file() or _sha256(db_path) != manifest.get("index_sha256"):
            raise ValueError("SEC FTD index digest mismatch")
        return manifest, cutoff, sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)

    def cusip_for(
        self, symbol: str, *, pit_cutoff: str, lookback_days: int = 365
    ) -> SecFtdCusip | None:
        """The ticker's CUSIP from its latest FTD row settled before the cutoff (within
        ``lookback_days``), or ``None`` when the ticker has no row there. Same PIT and digest gates
        as :meth:`fetch_component`."""
        manifest, cutoff, connection = self._open(pit_cutoff)
        until = cutoff.date().isoformat()
        since = (cutoff.date() - timedelta(days=lookback_days)).isoformat()
        try:
            rows = connection.execute(
                """SELECT cusip, MAX(settlement_date) AS last FROM ftd
                   WHERE symbol=? AND settlement_date < ? AND settlement_date >= ?
                   GROUP BY cusip ORDER BY last DESC, cusip""",
                (symbol.strip().upper(), until, since),
            ).fetchall()
        finally:
            connection.close()
        if not rows:
            return None
        return SecFtdCusip(
            cusip=str(rows[0][0]), settlement_date=str(rows[0][1]),
            generation=str(manifest["generation"]),
            earlier_cusips=tuple(str(row[0]) for row in rows[1:]),
        )

    def fetch_component(self, symbol: str, *, pit_cutoff: str, limit: int = 24) -> UsResearchComponent:
        manifest, cutoff, connection = self._open(pit_cutoff)
        try:
            rows = connection.execute(
                """SELECT settlement_date,cusip,quantity,description,price FROM ftd
                   WHERE symbol=? AND settlement_date < ? ORDER BY settlement_date DESC LIMIT ?""",
                (symbol.strip().upper(), cutoff.date().isoformat(), int(limit)),
            ).fetchall()
        finally:
            connection.close()
        records = tuple(UsResearchRecord(
            record_id=f"ftd:{symbol.upper()}:{settlement}:{cusip}", kind="FTD_BALANCE",
            title=f"{symbol.upper()} 미결제 인도 잔고", period=settlement,
            source_url=_SOURCE_PAGE,
            metrics=tuple(metric for metric in (
                UsResearchMetric("quantity", "미결제 수량", int(quantity), "shares"),
                UsResearchMetric("price", "전일 종가", float(price), "USD")
                if price is not None else None,
                UsResearchMetric("cusip", "CUSIP", cusip),
            ) if metric is not None),
            note=("SEC/NSCC 일별 누적 잔고이며 신규 실패량·공매도 원인·불법 공매 증거가 아닙니다."),
        ) for settlement, cusip, quantity, _description, price in rows)
        return UsResearchComponent(
            key="fails_to_deliver", label="인도 실패 잔고", source="SEC Fails-to-Deliver",
            cadence="semi-monthly publication / daily balances", health="LIVE",
            as_of=str(manifest["downloaded_at"]), revision=str(manifest["generation"]),
            records=records, blank_reason=(None if records else "해당 심볼의 최근 FTD 행이 없습니다."),
            coverage=1.0 if records else 0.0,
        )


__all__ = ["SEC_FTD_SCHEMA", "SecFtdCacheClient", "SecFtdCusip", "build_sec_ftd_index"]
