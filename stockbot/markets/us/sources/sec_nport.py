"""Streaming immutable index for the SEC Form N-PORT quarterly bulk corpus."""
from __future__ import annotations

import csv
import hashlib
import io
import math
import sqlite3
import zipfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.file_digest_memo import remembered_sha256
from stockbot.shared.utils.keyed_once import KeyedOnce

SEC_NPORT_SCHEMA = "sec_nport_index.v1"
SEC_NPORT_PARSER_REVISION = "sec_nport_parser.v1.1"
_SOURCE_PAGE = "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets"


def _sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


# The index of a generation is written once and then only read (a new ingest writes a new
# generation directory). Its ~1.4 GB digest is checked on every lookup; the same (path, size,
# mtime) is the same bytes, so the digest is computed once per process — and remembered across
# processes for a day (``remembered_sha256``: the per-request data job no longer reads 1.4 GB per
# US analysis; damage that keeps size and mtime is still caught by the next day's re-hash).
_INDEX_DIGESTS: KeyedOnce[tuple[str, int, int], str] = KeyedOnce()


def _index_digest(path: Path) -> str:
    stat = path.stat()
    return _INDEX_DIGESTS.get(
        (str(path.resolve()), stat.st_size, stat.st_mtime_ns),
        lambda: remembered_sha256(path, compute=_sha256),
    )


def _number(value: object) -> float | None:
    try:
        result = float(str(value or "").replace(",", "").strip())
    except ValueError:
        return None
    return result if math.isfinite(result) else None


def _sec_date(value: object) -> str:
    text = str(value or "").strip()
    for fmt in ("%d-%b-%Y", "%Y-%m-%d"):
        try:
            return datetime.strptime(text, fmt).date().isoformat()
        except ValueError:
            pass
    return ""


def _member(archive: zipfile.ZipFile, stem: str) -> str:
    matches = [name for name in archive.namelist() if Path(name).stem.upper() == stem]
    if len(matches) != 1:
        raise ValueError(f"N-PORT archive requires exactly one {stem}.tsv member")
    return matches[0]


def _reader(archive: zipfile.ZipFile, member: str):
    raw = archive.open(member)
    text = io.TextIOWrapper(raw, encoding="utf-8-sig", errors="replace", newline="")
    return raw, text, csv.DictReader(text, delimiter="\t")


def _value(row: dict[str, str], *names: str) -> str:
    for name in names:
        value = str(row.get(name) or "").strip()
        if value:
            return value
    return ""


def build_sec_nport_index(
    source_path: Path, output_dir: Path, *, source_url: str | None = None,
    downloaded_at: str | None = None,
) -> dict[str, Any]:
    """Index the five relational tables needed for ticker-level public fund holdings."""
    source = Path(source_path).resolve()
    if not source.is_file():
        raise FileNotFoundError(source)
    source_sha = _sha256(source)
    generation = "nport_" + hashlib.sha256(
        f"{SEC_NPORT_PARSER_REVISION}|{source_sha}".encode()
    ).hexdigest()[:24]
    output_dir = Path(output_dir).resolve()
    generation_dir = output_dir / "generations" / generation
    generation_dir.mkdir(parents=True, exist_ok=True)
    db_path = generation_dir / "index.sqlite"
    existing = read_json_or_none(generation_dir / "manifest.json")
    if (
        isinstance(existing, dict)
        and existing.get("schema_version") == SEC_NPORT_SCHEMA
        and existing.get("parser_revision") == SEC_NPORT_PARSER_REVISION
        and db_path.is_file()
        and existing.get("index_sha256") == _sha256(db_path)
    ):
        write_json(output_dir / "current.json", existing)
        return existing
    temporary = generation_dir / "index.sqlite.tmp"
    if temporary.exists():
        temporary.unlink()
    connection = sqlite3.connect(temporary)
    counts: dict[str, int] = {}
    try:
        connection.execute("PRAGMA journal_mode=OFF")
        connection.execute("PRAGMA synchronous=OFF")
        connection.executescript("""
            CREATE TABLE submission (
                accession TEXT PRIMARY KEY, filing_date TEXT, sub_type TEXT,
                report_period TEXT, report_date TEXT
            );
            CREATE TABLE registrant (
                accession TEXT PRIMARY KEY, cik TEXT, registrant_name TEXT, lei TEXT
            );
            CREATE TABLE fund_info (
                accession TEXT PRIMARY KEY, series_id TEXT, series_name TEXT,
                total_assets REAL, net_assets REAL
            );
            CREATE TABLE identifiers (
                holding_id TEXT PRIMARY KEY, ticker TEXT, isin TEXT
            );
            CREATE TABLE holdings (
                holding_id TEXT PRIMARY KEY, accession TEXT, issuer_name TEXT,
                issuer_title TEXT, cusip TEXT, balance REAL, unit TEXT, currency TEXT,
                value_usd REAL, percentage REAL, asset_category TEXT, issuer_type TEXT
            );
        """)
        with zipfile.ZipFile(source) as archive:
            specs = (
                ("SUBMISSION", "submission", lambda row: (
                    _value(row, "ACCESSION_NUMBER"), _sec_date(row.get("FILING_DATE")),
                    _value(row, "SUB_TYPE", "SUBMISSION_TYPE"),
                    _sec_date(row.get("REPORT_ENDING_PERIOD")), _sec_date(row.get("REPORT_DATE")),
                )),
                ("REGISTRANT", "registrant", lambda row: (
                    _value(row, "ACCESSION_NUMBER"), _value(row, "CIK"),
                    _value(row, "REGISTRANT_NAME"), _value(row, "REGISTRANT_LEI", "LEI"),
                )),
                ("FUND_REPORTED_INFO", "fund_info", lambda row: (
                    _value(row, "ACCESSION_NUMBER"), _value(row, "SERIES_ID"),
                    _value(row, "SERIES_NAME"), _number(row.get("TOTAL_ASSETS")),
                    _number(row.get("NET_ASSETS")),
                )),
                ("IDENTIFIERS", "identifiers", lambda row: (
                    _value(row, "HOLDING_ID"), _value(row, "IDENTIFIER_TICKER").upper(),
                    _value(row, "IDENTIFIER_ISIN"),
                )),
                ("FUND_REPORTED_HOLDING", "holdings", lambda row: (
                    _value(row, "HOLDING_ID"), _value(row, "ACCESSION_NUMBER"),
                    _value(row, "ISSUER_NAME"), _value(row, "ISSUER_TITLE"),
                    _value(row, "ISSUER_CUSIP"), _number(row.get("BALANCE")),
                    _value(row, "UNIT"), _value(row, "CURRENCY_CODE"),
                    _number(row.get("CURRENCY_VALUE")), _number(row.get("PERCENTAGE")),
                    _value(row, "ASSET_CAT"), _value(row, "ISSUER_TYPE"),
                )),
            )
            for stem, table, transform in specs:
                member = _member(archive, stem)
                raw, text, reader = _reader(archive, member)
                batch: list[tuple[Any, ...]] = []
                inserted = 0
                try:
                    for row in reader:
                        values = transform(row)
                        if not values[0]:
                            continue
                        batch.append(values)
                        if len(batch) >= 20_000:
                            marks = ",".join("?" for _ in values)
                            connection.executemany(
                                f"INSERT OR REPLACE INTO {table} VALUES ({marks})", batch
                            )
                            inserted += len(batch)
                            batch.clear()
                    if batch:
                        marks = ",".join("?" for _ in batch[0])
                        connection.executemany(
                            f"INSERT OR REPLACE INTO {table} VALUES ({marks})", batch
                        )
                        inserted += len(batch)
                finally:
                    text.close()
                    raw.close()
                counts[table] = inserted
        connection.executescript("""
            CREATE INDEX idx_identifiers_ticker ON identifiers(ticker);
            CREATE INDEX idx_holdings_accession ON holdings(accession);
            CREATE INDEX idx_holdings_cusip ON holdings(cusip);
            CREATE INDEX idx_submission_report ON submission(report_date, filing_date);
            CREATE INDEX idx_fund_series ON fund_info(series_id);
        """)
        connection.commit()
    finally:
        connection.close()
    temporary.replace(db_path)
    observed = downloaded_at or datetime.now(UTC).isoformat()
    manifest = {
        "schema_version": SEC_NPORT_SCHEMA, "parser_revision": SEC_NPORT_PARSER_REVISION,
        "generation": generation, "downloaded_at": observed,
        "source": {"path": str(source), "url": source_url, "sha256": source_sha,
                   "size_bytes": source.stat().st_size},
        "table_counts": counts, "index_path": str(db_path), "index_sha256": _sha256(db_path),
    }
    write_json(generation_dir / "manifest.json", manifest)
    output_dir.mkdir(parents=True, exist_ok=True)
    write_json(output_dir / "current.json", manifest)
    return manifest


class SecNportCacheClient:
    def __init__(self, root: Path) -> None:
        self.root = Path(root).resolve()

    def warm(self) -> None:
        """Verify the current generation's index digest now (same check, earlier) so a lookup
        that must wait for its CUSIP does not then wait for the digest. Failures are left to
        the lookup, which reports them as before."""
        try:
            manifest = read_json_or_none(self.root / "current.json")
            if isinstance(manifest, dict) and manifest.get("schema_version") == SEC_NPORT_SCHEMA:
                db_path = Path(str(manifest["index_path"]))
                if db_path.is_file():
                    _index_digest(db_path)
        except Exception:  # the lookup repeats the check and raises its own error
            return

    def fetch_component(
        self, symbol: str, *, pit_cutoff: str, cusip: str | None = None, limit: int = 20,
    ) -> UsResearchComponent:
        manifest = read_json_or_none(self.root / "current.json")
        if not isinstance(manifest, dict) or manifest.get("schema_version") != SEC_NPORT_SCHEMA:
            raise FileNotFoundError("SEC N-PORT current generation is not ingested")
        cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
        observed = datetime.fromisoformat(str(manifest["downloaded_at"]).replace("Z", "+00:00"))
        if observed > cutoff:
            raise ValueError("SEC N-PORT generation was observed after the PIT cutoff")
        db_path = Path(str(manifest["index_path"]))
        if not db_path.is_file() or _index_digest(db_path) != manifest.get("index_sha256"):
            raise ValueError("SEC N-PORT index digest mismatch")
        connection = sqlite3.connect(f"file:{db_path.as_posix()}?mode=ro", uri=True)
        try:
            target_cusip = str(cusip or "").strip().upper()
            populations = connection.execute(
                """SELECT s.report_date, COUNT(DISTINCT f.series_id)
                   FROM submission s JOIN fund_info f ON f.accession=s.accession
                   WHERE s.filing_date < ? AND s.report_date<>''
                   GROUP BY s.report_date ORDER BY s.report_date DESC""",
                (cutoff.date().isoformat(),),
            ).fetchall()
            peak_population = max((int(row[1]) for row in populations), default=0)
            eligible_periods = [
                (str(period), int(population)) for period, population in populations
                if peak_population and int(population) >= max(1, peak_population * 0.10)
            ]
            latest, report_population = eligible_periods[0] if eligible_periods else (None, 0)
            condition = "h.cusip=?" if target_cusip else "i.ticker=?"
            identifier = target_cusip or symbol.strip().upper()
            rows = [] if latest is None else connection.execute(
                f"""WITH latest_filing AS (
                       SELECT f.series_id, MAX(s.filing_date || '|' || s.accession) AS filing_key
                       FROM submission s JOIN fund_info f ON f.accession=s.accession
                       WHERE s.report_date=? AND s.filing_date < ?
                       GROUP BY f.series_id
                   )
                   SELECT f.series_name,r.registrant_name,r.cik,h.balance,h.unit,h.value_usd,
                          h.percentage,h.cusip,s.report_date,s.filing_date,s.accession
                   FROM latest_filing lf
                   JOIN fund_info f ON f.series_id=lf.series_id
                   JOIN submission s ON s.accession=f.accession
                       AND lf.filing_key=(s.filing_date || '|' || s.accession)
                   JOIN holdings h ON h.accession=s.accession
                   LEFT JOIN identifiers i ON h.holding_id=i.holding_id
                   LEFT JOIN registrant r ON r.accession=s.accession
                   WHERE {condition}
                   ORDER BY COALESCE(h.value_usd,0) DESC LIMIT ?""",
                (latest, cutoff.date().isoformat(), identifier, int(limit)),
            ).fetchall()
        finally:
            connection.close()
        records = tuple(UsResearchRecord(
            record_id=f"nport:{accession}:{index}", kind="REGISTERED_FUND_HOLDING",
            title=fund_name or registrant_name or "등록펀드", period=report_date,
            source_url=(
                f"https://www.sec.gov/Archives/edgar/data/{int(cik)}/{accession.replace('-', '')}/"
                if accession and str(cik or "").isdigit() else _SOURCE_PAGE
            ),
            metrics=tuple(metric for metric in (
                UsResearchMetric("registrant", "운용사", registrant_name)
                if registrant_name else None,
                UsResearchMetric("balance", "보고 수량", float(balance), unit or "units")
                if balance is not None else None,
                UsResearchMetric("value_usd", "보고 가치", float(value_usd), "USD")
                if value_usd is not None else None,
                UsResearchMetric("portfolio_pct", "펀드 내 비중", float(percentage), "%")
                if percentage is not None else None,
                UsResearchMetric("cusip", "CUSIP", cusip) if cusip else None,
                UsResearchMetric(
                    "match_basis", "연결 기준",
                    "CUSIP_EXACT" if target_cusip and cusip == target_cusip else "TICKER_EXACT",
                ),
                UsResearchMetric("filed_date", "제출일", filing_date),
                UsResearchMetric("report_population", "완료월 공개 series", report_population),
                UsResearchMetric("peak_population", "generation 최대 series", peak_population),
            ) if metric is not None),
            note="SEC N-PORT 월말 공개 보유이며 기관 순매수·매도 유량이나 전체 기관 보유 원장이 아닙니다.",
        ) for index, (
            fund_name, registrant_name, cik, balance, unit, value_usd, percentage, cusip,
            report_date, filing_date, accession,
        ) in enumerate(rows))
        return UsResearchComponent(
            key="fund_holdings", label="등록펀드 공개 보유", source="SEC Form N-PORT",
            cadence="monthly holdings / quarterly bulk publication", health="LIVE",
            as_of=str(manifest["downloaded_at"]), revision=str(manifest["generation"]),
            records=records,
            blank_reason=(
                None if records else
                "완료 publication month에서 ticker/CUSIP exact 보유 행이 없습니다."
            ),
            coverage=(report_population / peak_population if peak_population else 0.0),
        )


__all__ = ["SEC_NPORT_SCHEMA", "SecNportCacheClient", "build_sec_nport_index"]
