"""SEC Form 13F bulk-corpus parser and immutable full-CUSIP SQLite index."""
from __future__ import annotations

import csv
import hashlib
import io
import math
import os
import re
import shutil
import sqlite3
import zipfile
from dataclasses import dataclass
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any

from trade.shared.contracts.company_analysis import (
    InstitutionalManagerHolding,
    InstitutionalOwnershipSnapshot,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json

SEC13F_INDEX_SCHEMA = "sec13f_index_manifest.v1"
SEC13F_PARSER_REVISION = "sec13f_full_index.v1"
_CUSIP_RE = re.compile(r"^[A-Z0-9]{9}$")


def _rows(text: str) -> tuple[dict[str, str], ...]:
    return tuple(csv.DictReader(io.StringIO(text), delimiter="\t"))


def _sec_date(value: str) -> date | None:
    for fmt in ("%d-%b-%Y", "%Y-%m-%d"):
        try:
            return datetime.strptime(str(value or "").strip(), fmt).date()
        except ValueError:
            pass
    return None


def _number(value: object) -> float | None:
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def build_institutional_ownership(
    *, submission_text: str, coverpage_text: str, infotable_text: str,
    cusip: str, pit_cutoff: str, source_revision: str,
) -> InstitutionalOwnershipSnapshot:
    cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
    target = str(cusip).strip().upper()
    covers = {row.get("ACCESSION_NUMBER", ""): row for row in _rows(coverpage_text)}
    submissions = []
    for row in _rows(submission_text):
        filed = _sec_date(row.get("FILING_DATE", ""))
        period = _sec_date(row.get("PERIODOFREPORT", ""))
        form = row.get("SUBMISSIONTYPE", "").strip().upper()
        if filed is None or period is None or filed > cutoff.date() or form not in {"13F-HR", "13F-HR/A"}:
            continue
        submissions.append((period, filed, row))
    if not submissions:
        raise ValueError("13F corpus has no PIT-eligible holdings submissions")
    report_period = max(period for period, _filed, _row in submissions)
    eligible = [item for item in submissions if item[0] == report_period]

    holdings: dict[str, tuple[float, float]] = {}
    for row in _rows(infotable_text):
        if row.get("CUSIP", "").strip().upper() != target:
            continue
        if row.get("SSHPRNAMTTYPE", "").strip().upper() != "SH" or row.get("PUTCALL", "").strip():
            continue
        accession = row.get("ACCESSION_NUMBER", "")
        shares = _number(row.get("SSHPRNAMT"))
        value = _number(row.get("VALUE"))
        if accession and shares is not None and value is not None:
            prior = holdings.get(accession, (0.0, 0.0))
            holdings[accession] = (prior[0] + shares, prior[1] + value)

    states: dict[int, tuple[str, float, float]] = {}
    for _period, _filed, row in sorted(eligible, key=lambda item: (item[1], item[2].get("ACCESSION_NUMBER", ""))):
        accession = row.get("ACCESSION_NUMBER", "")
        try:
            manager_cik = int(row.get("CIK", ""))
        except ValueError:
            continue
        cover = covers.get(accession, {})
        name = cover.get("FILINGMANAGER_NAME", "").strip() or f"CIK {manager_cik}"
        shares, value = holdings.get(accession, (0.0, 0.0))
        amendment = cover.get("AMENDMENTTYPE", "").strip().upper()
        if row.get("SUBMISSIONTYPE", "").strip().upper() == "13F-HR/A" and amendment == "NEW HOLDINGS":
            old = states.get(manager_cik, (name, 0.0, 0.0))
            states[manager_cik] = (name, old[1] + shares, old[2] + value)
        else:  # initial and RESTATEMENT both establish the complete state
            states[manager_cik] = (name, shares, value)
    managers = tuple(sorted((
        InstitutionalManagerHolding(
            manager_cik=cik, manager_name=name,
            reported_shares=shares, reported_value_usd=value,
        ) for cik, (name, shares, value) in states.items() if shares > 0
    ), key=lambda row: row.reported_shares, reverse=True))
    published = max(filed for _period, filed, _row in eligible)
    return InstitutionalOwnershipSnapshot(
        report_period=report_period.isoformat(),
        published_through=datetime.combine(published, datetime.min.time(), tzinfo=UTC).isoformat(),
        cusip=target, source_revision=source_revision, manager_count=len(managers),
        reported_shares=sum(row.reported_shares for row in managers),
        reported_value_usd=sum((row.reported_value_usd or 0.0) for row in managers),
        top_managers=managers[:20],
        quality_note=(
            "SEC Form 13F as-filed quarterly holdings; amendments replayed. "
            "Reported value can contain filer unit errors and is not a trade-flow measure."
        ),
    )


def _canonical_cusip(value: object) -> str:
    cusip = str(value or "").strip().upper()
    if not _CUSIP_RE.fullmatch(cusip):
        raise ValueError(f"CUSIP must be exactly 9 alphanumeric characters, got {value!r}")
    return cusip


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def _member_bytes(archive: zipfile.ZipFile, name: str) -> tuple[bytes, str]:
    payload = archive.read(name)
    return payload, hashlib.sha256(payload).hexdigest()


def _dict_tsv(rows: list[dict[str, object]], fields: tuple[str, ...]) -> str:
    output = io.StringIO()
    writer = csv.DictWriter(output, fieldnames=fields, delimiter="\t", lineterminator="\n")
    writer.writeheader()
    writer.writerows(rows)
    return output.getvalue()


def _build_index_database(source_zip: Path, database: Path) -> dict[str, Any]:
    """ZIP을 한 번 스트리밍해 전 CUSIP holdings index를 만든다."""
    member_hashes: dict[str, str] = {}
    rejected = {
        "invalid_cusip": 0, "non_share": 0, "put_call": 0,
        "unknown_accession": 0, "invalid_amount": 0,
    }
    with zipfile.ZipFile(source_zip) as archive:
        submission_bytes, member_hashes["SUBMISSION.tsv"] = _member_bytes(
            archive, "SUBMISSION.tsv"
        )
        cover_bytes, member_hashes["COVERPAGE.tsv"] = _member_bytes(
            archive, "COVERPAGE.tsv"
        )
        submissions = tuple(csv.DictReader(
            io.StringIO(submission_bytes.decode("utf-8-sig")), delimiter="\t",
        ))
        covers = {
            row.get("ACCESSION_NUMBER", ""): row
            for row in csv.DictReader(
                io.StringIO(cover_bytes.decode("utf-8-sig")), delimiter="\t",
            )
        }
        eligible: dict[str, dict[str, str]] = {}
        for row in submissions:
            form = str(row.get("SUBMISSIONTYPE") or "").strip().upper()
            filing = _sec_date(str(row.get("FILING_DATE") or ""))
            period = _sec_date(str(row.get("PERIODOFREPORT") or ""))
            accession = str(row.get("ACCESSION_NUMBER") or "").strip()
            if form not in {"13F-HR", "13F-HR/A"} or filing is None or period is None or not accession:
                continue
            eligible[accession] = row

        connection = sqlite3.connect(database)
        try:
            connection.executescript("""
                PRAGMA journal_mode=OFF;
                PRAGMA synchronous=OFF;
                PRAGMA temp_store=MEMORY;
                CREATE TABLE submissions (
                    accession TEXT PRIMARY KEY,
                    filing_date TEXT NOT NULL,
                    report_period TEXT NOT NULL,
                    form_type TEXT NOT NULL,
                    manager_cik INTEGER NOT NULL,
                    manager_name TEXT NOT NULL,
                    amendment_type TEXT NOT NULL
                );
                CREATE TABLE holdings (
                    accession TEXT NOT NULL,
                    cusip TEXT NOT NULL,
                    issuer_name TEXT NOT NULL,
                    title_class TEXT NOT NULL,
                    shares REAL NOT NULL,
                    value_usd REAL NOT NULL,
                    PRIMARY KEY (accession, cusip),
                    FOREIGN KEY (accession) REFERENCES submissions(accession)
                );
            """)
            submission_rows = []
            for accession, row in eligible.items():
                cover = covers.get(accession, {})
                try:
                    cik = int(str(row.get("CIK") or ""))
                except ValueError:
                    continue
                filing = _sec_date(str(row.get("FILING_DATE") or ""))
                period = _sec_date(str(row.get("PERIODOFREPORT") or ""))
                if filing is None or period is None:
                    continue
                submission_rows.append((
                    accession, filing.isoformat(), period.isoformat(),
                    str(row.get("SUBMISSIONTYPE") or "").strip().upper(), cik,
                    str(cover.get("FILINGMANAGER_NAME") or "").strip() or f"CIK {cik}",
                    str(cover.get("AMENDMENTTYPE") or "").strip().upper(),
                ))
            connection.executemany(
                "INSERT INTO submissions VALUES (?, ?, ?, ?, ?, ?, ?)", submission_rows,
            )

            digest = hashlib.sha256()
            with archive.open("INFOTABLE.tsv") as raw_source:
                def decoded_lines():
                    first = True
                    for raw_line in raw_source:
                        digest.update(raw_line)
                        encoding = "utf-8-sig" if first else "utf-8"
                        first = False
                        yield raw_line.decode(encoding)

                reader = csv.DictReader(decoded_lines(), delimiter="\t")
                if reader.fieldnames is None:
                    raise RuntimeError("SEC 13F INFOTABLE header missing")
                sql = (
                    "INSERT INTO holdings(accession,cusip,issuer_name,title_class,shares,value_usd) "
                    "VALUES (?, ?, ?, ?, ?, ?) "
                    "ON CONFLICT(accession,cusip) DO UPDATE SET "
                    "shares=holdings.shares+excluded.shares, "
                    "value_usd=holdings.value_usd+excluded.value_usd"
                )
                batch: list[tuple[object, ...]] = []
                for row in reader:
                    accession = str(row.get("ACCESSION_NUMBER") or "").strip()
                    if accession not in eligible:
                        rejected["unknown_accession"] += 1
                        continue
                    try:
                        cusip = _canonical_cusip(row.get("CUSIP"))
                    except ValueError:
                        rejected["invalid_cusip"] += 1
                        continue
                    if str(row.get("SSHPRNAMTTYPE") or "").strip().upper() != "SH":
                        rejected["non_share"] += 1
                        continue
                    if str(row.get("PUTCALL") or "").strip():
                        rejected["put_call"] += 1
                        continue
                    shares = _number(row.get("SSHPRNAMT"))
                    value = _number(row.get("VALUE"))
                    if (
                        shares is None or value is None
                        or not math.isfinite(shares) or not math.isfinite(value)
                        or shares < 0 or value < 0
                    ):
                        rejected["invalid_amount"] += 1
                        continue
                    batch.append((
                        accession, cusip, str(row.get("NAMEOFISSUER") or "").strip(),
                        str(row.get("TITLEOFCLASS") or "").strip(), shares, value,
                    ))
                    if len(batch) >= 10_000:
                        connection.executemany(sql, batch)
                        batch.clear()
                if batch:
                    connection.executemany(sql, batch)
            member_hashes["INFOTABLE.tsv"] = digest.hexdigest()
            connection.executescript("""
                CREATE INDEX holdings_cusip_idx ON holdings(cusip);
                CREATE INDEX submissions_filing_idx ON submissions(filing_date, report_period);
                ANALYZE;
            """)
            connection.commit()
            holding_count = int(connection.execute("SELECT COUNT(*) FROM holdings").fetchone()[0])
            cusip_count = int(connection.execute(
                "SELECT COUNT(DISTINCT cusip) FROM holdings"
            ).fetchone()[0])
            latest_period = connection.execute(
                "SELECT MAX(report_period) FROM submissions"
            ).fetchone()[0]
            submission_count = int(connection.execute(
                "SELECT COUNT(*) FROM submissions"
            ).fetchone()[0])
        finally:
            connection.close()
    return {
        "member_sha256": member_hashes,
        "reject_counts": rejected,
        "holding_row_count": holding_count,
        "cusip_count": cusip_count,
        "submission_count": submission_count,
        "latest_report_period": latest_period,
    }


def build_sec13f_index(
    source_zip: str | Path,
    cache_dir: str | Path,
    *,
    source_url: str | None = None,
    source_sha256: str | None = None,
    now: datetime | None = None,
) -> dict[str, Any]:
    """공식 bulk ZIP 전체를 immutable generation으로 만들고 current manifest를 원자 교체한다."""
    source = Path(source_zip).resolve()
    root = Path(cache_dir)
    root.mkdir(parents=True, exist_ok=True)
    source_digest = source_sha256 or _sha256_file(source)
    generation = f"{SEC13F_PARSER_REVISION}-{source_digest[:24]}"
    generations = root / "generations"
    final_dir = generations / generation
    generation_manifest_path = final_dir / "generation_manifest.json"
    existing = read_json_or_none(generation_manifest_path)
    if not isinstance(existing, dict) or existing.get("schema_version") != SEC13F_INDEX_SCHEMA:
        generations.mkdir(parents=True, exist_ok=True)
        temp_dir = generations / f".{generation}.{os.getpid()}.tmp"
        if temp_dir.exists():
            shutil.rmtree(temp_dir)
        temp_dir.mkdir(parents=True)
        try:
            database = temp_dir / "sec13f.sqlite3"
            counts = _build_index_database(source, database)
            generated_at = (now or datetime.now(UTC)).astimezone(UTC).isoformat()
            manifest = {
                "schema_version": SEC13F_INDEX_SCHEMA,
                "parser_revision": SEC13F_PARSER_REVISION,
                "source_path": str(source),
                "source_url": source_url,
                "source_sha256": source_digest,
                "source_size_bytes": source.stat().st_size,
                "database_sha256": _sha256_file(database),
                "database_file": "sec13f.sqlite3",
                "generation": generation,
                "generated_at_utc": generated_at,
                "source_revision": f"sec13f_{source_digest[:24]}",
                **counts,
            }
            write_json(temp_dir / "generation_manifest.json", manifest)
            try:
                os.replace(temp_dir, final_dir)
            except FileExistsError:
                shutil.rmtree(temp_dir)
            existing = read_json_or_none(generation_manifest_path)
        finally:
            if temp_dir.exists():
                shutil.rmtree(temp_dir)
    if not isinstance(existing, dict):
        raise RuntimeError("SEC 13F generation manifest missing after build")
    current = {
        **existing,
        "database_path": str(Path("generations") / generation / "sec13f.sqlite3"),
    }
    write_json(root / "_index_manifest.json", current)
    return current


def _snapshot_from_index(
    database: Path,
    manifest: dict[str, Any],
    *,
    cusip: str,
    pit_cutoff: str,
) -> InstitutionalOwnershipSnapshot | None:
    cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
    connection = sqlite3.connect(f"file:{database}?mode=ro&immutable=1", uri=True)
    connection.row_factory = sqlite3.Row
    try:
        submission_rows = [dict(row) for row in connection.execute(
            "SELECT accession, filing_date, report_period, form_type, manager_cik, "
            "manager_name, amendment_type FROM submissions WHERE filing_date <= ? "
            "ORDER BY filing_date, accession",
            (cutoff.date().isoformat(),),
        )]
        if not submission_rows:
            return None
        accessions = [row["accession"] for row in submission_rows]
        placeholders = ",".join("?" for _ in accessions)
        holding_rows = [dict(row) for row in connection.execute(
            f"SELECT accession, cusip, issuer_name, title_class, shares, value_usd "
            f"FROM holdings WHERE cusip = ? AND accession IN ({placeholders})",
            (cusip, *accessions),
        )]
    finally:
        connection.close()
    if not holding_rows:
        return None
    submission_text = _dict_tsv([
        {
            "ACCESSION_NUMBER": row["accession"], "FILING_DATE": row["filing_date"],
            "SUBMISSIONTYPE": row["form_type"], "CIK": row["manager_cik"],
            "PERIODOFREPORT": row["report_period"],
        }
        for row in submission_rows
    ], ("ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK", "PERIODOFREPORT"))
    cover_text = _dict_tsv([
        {
            "ACCESSION_NUMBER": row["accession"], "FILINGMANAGER_NAME": row["manager_name"],
            "AMENDMENTTYPE": row["amendment_type"],
        }
        for row in submission_rows
    ], ("ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE"))
    infotable_text = _dict_tsv([
        {
            "ACCESSION_NUMBER": row["accession"], "CUSIP": row["cusip"],
            "NAMEOFISSUER": row["issuer_name"], "TITLEOFCLASS": row["title_class"],
            "SSHPRNAMT": row["shares"], "SSHPRNAMTTYPE": "SH", "PUTCALL": "",
            "VALUE": row["value_usd"],
        }
        for row in holding_rows
    ], (
        "ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS", "SSHPRNAMT",
        "SSHPRNAMTTYPE", "PUTCALL", "VALUE",
    ))
    try:
        return build_institutional_ownership(
            submission_text=submission_text,
            coverpage_text=cover_text,
            infotable_text=infotable_text,
            cusip=cusip,
            pit_cutoff=cutoff.isoformat(),
            source_revision=str(manifest.get("source_revision") or "sec13f_index_unknown"),
        )
    except ValueError:
        return None


@dataclass(frozen=True)
class Sec13FCacheClient:
    cache_dir: Path

    def fetch(
        self, cusip: str, *, pit_cutoff: str | None = None,
    ) -> InstitutionalOwnershipSnapshot | None:
        target = _canonical_cusip(cusip)
        manifest = read_json_or_none(self.cache_dir / "_index_manifest.json")
        if isinstance(manifest, dict) and manifest.get("schema_version") == SEC13F_INDEX_SCHEMA:
            relative = manifest.get("database_path")
            if not isinstance(relative, str) or not relative:
                raise ValueError("SEC 13F index manifest database_path missing")
            cutoff = pit_cutoff or datetime.now(UTC).isoformat()
            return _snapshot_from_index(
                self.cache_dir / relative, manifest, cusip=target, pit_cutoff=cutoff,
            )
        raw = read_json_or_none(self.cache_dir / f"{target}.json")
        if raw is None:
            return None
        snapshot = InstitutionalOwnershipSnapshot.from_dict(raw)
        if pit_cutoff is not None:
            cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
            published = datetime.fromisoformat(
                snapshot.published_through.replace("Z", "+00:00")
            ).astimezone(UTC)
            if published > cutoff:
                return None
        return snapshot


__all__ = [
    "SEC13F_INDEX_SCHEMA", "SEC13F_PARSER_REVISION", "Sec13FCacheClient",
    "build_institutional_ownership", "build_sec13f_index",
]
