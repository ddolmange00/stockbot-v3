#!/usr/bin/env python3
"""Build an immutable full-CUSIP index from the official SEC Form 13F bulk corpus.

The full ZIP is read once and cached with an HTTP/SHA manifest. Output is a quarterly holdings
snapshot, not a transaction-flow estimate. This script has no account or order capability.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tempfile
import urllib.request
from datetime import UTC, datetime
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urljoin, urlparse

_ROOT = Path(__file__).resolve().parents[1]
if str(_ROOT) not in sys.path:
    sys.path.insert(0, str(_ROOT))

from stockbot.markets.us.sources.sec_13f import (  # noqa: E402
    Sec13FCacheClient,
    build_sec13f_index,
)
from stockbot.markets.us.sources.sec_edgar_client import SEC_CONTACT_EMAIL  # noqa: E402
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402

_CATALOG_URL = "https://www.sec.gov/data-research/sec-markets-data/form-13f-data-sets"
_ARCHIVE_RE = re.compile(
    r"/(?:files/)?structureddata/data/form-13f-data-sets/"
    r"(?P<start>\d{2}[a-z]{3}\d{4})-(?P<end>\d{2}[a-z]{3}\d{4})_form13f\.zip$",
    re.IGNORECASE,
)


class _LinkParser(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.hrefs: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        if tag.lower() != "a":
            return
        href = dict(attrs).get("href")
        if href:
            self.hrefs.append(href)


def extract_official_archive_urls(html: str, *, limit: int = 2) -> tuple[str, ...]:
    """Select only archive links that are actually published on the SEC catalog."""
    parser = _LinkParser()
    parser.feed(html)
    dated: dict[str, datetime] = {}
    for href in parser.hrefs:
        url = urljoin(_CATALOG_URL, href)
        parsed = urlparse(url)
        if parsed.scheme != "https" or parsed.hostname != "www.sec.gov":
            continue
        match = _ARCHIVE_RE.search(parsed.path)
        if match is None:
            continue
        try:
            end = datetime.strptime(match.group("end"), "%d%b%Y")
        except ValueError:
            continue
        dated[url] = end
    urls = tuple(sorted(dated, key=lambda url: (dated[url], url), reverse=True)[:limit])
    if len(urls) < limit:
        raise RuntimeError(
            f"SEC 13F catalog exposed only {len(urls)} valid archive links; need {limit}"
        )
    return urls


def discover_official_archive_urls(*, limit: int = 2) -> tuple[str, ...]:
    request = urllib.request.Request(
        _CATALOG_URL,
        headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"},
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        html = response.read().decode("utf-8", errors="replace")
    return extract_official_archive_urls(html, limit=limit)


def _download(url: str, target: Path) -> dict[str, str | int | None]:
    request = urllib.request.Request(
        url, headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"}
    )
    digest = hashlib.sha256()
    size = 0
    with urllib.request.urlopen(request, timeout=300) as response, target.open("wb") as output:
        while chunk := response.read(1024 * 1024):
            output.write(chunk)
            digest.update(chunk)
            size += len(chunk)
        return {
            "url": url, "size_bytes": size, "sha256": digest.hexdigest(),
            "last_modified": response.headers.get("Last-Modified"),
            "etag": response.headers.get("ETag"),
        }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cusip", default=None, help="선택: 인덱스 구축 뒤 호환 JSON도 materialize")
    parser.add_argument(
        "--url", action="append", default=None,
        help="공식 ZIP URL. 반복 가능. 생략하면 SEC 공식 목록에서 최신 2개를 선택",
    )
    parser.add_argument(
        "--source-zip", action="append", default=None,
        help="이미 받은 공식 ZIP. 반복 가능(재다운로드 0)",
    )
    parser.add_argument("--output-dir", default="data/observe/sec_13f")
    args = parser.parse_args()
    cusip = args.cusip.strip().upper() if args.cusip else None
    if cusip is not None and (len(cusip) != 9 or not cusip.isalnum()):
        raise SystemExit("--cusip must be exactly 9 alphanumeric characters")
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    if args.source_zip:
        source_paths = tuple(Path(value).resolve() for value in args.source_zip)
        urls: tuple[str | None, ...]
        if args.url is None:
            urls = (None,) * len(source_paths)
        elif len(args.url) == len(source_paths):
            urls = tuple(args.url)
        else:
            raise SystemExit("--url and --source-zip counts must match")
        index = build_sec13f_index(source_paths, output_dir, source_url=urls)
        if cusip is not None:
            snapshot = Sec13FCacheClient(output_dir).fetch(cusip)
            if snapshot is None:
                raise SystemExit(f"CUSIP {cusip} not found in full index")
            write_json(output_dir / f"{cusip}.json", snapshot.to_dict())
        print(json.dumps(index, ensure_ascii=False, sort_keys=True))
        return 0
    urls = tuple(args.url) if args.url else discover_official_archive_urls(limit=2)
    temp_paths: list[Path] = []
    try:
        downloads: list[dict[str, str | int | None]] = []
        source_paths: list[Path] = []
        for url in urls:
            with tempfile.NamedTemporaryFile(
                prefix="sec13f-", suffix=".zip", dir=output_dir, delete=False
            ) as temporary:
                temp_path = Path(temporary.name)
            temp_paths.append(temp_path)
            download = _download(url, temp_path)
            source_path = output_dir / Path(urlparse(url).path).name
            temp_path.replace(source_path)
            source_paths.append(source_path)
            downloads.append(download)
        now = datetime.now(UTC).isoformat()
        index = build_sec13f_index(
            source_paths, output_dir, source_url=urls,
            source_sha256=tuple(str(item["sha256"]) for item in downloads),
        )
        snapshot = Sec13FCacheClient(output_dir).fetch(cusip) if cusip is not None else None
        if cusip is not None:
            if snapshot is None:
                raise SystemExit(f"CUSIP {cusip} not found in full index")
            write_json(output_dir / f"{cusip}.json", snapshot.to_dict())
        write_json(output_dir / "_manifest.json", {
            "schema_version": "sec13f_cache.v1", "downloaded_at": now,
            "catalog_url": _CATALOG_URL,
            "sources": [
                {"source_path": str(path), **download}
                for path, download in zip(source_paths, downloads, strict=True)
            ],
        })
        result = dict(index)
        if snapshot is not None:
            result["materialized_cusip"] = cusip
            result["materialized_report_period"] = snapshot.report_period
        print(json.dumps(result, ensure_ascii=False, sort_keys=True))
    finally:
        for temp_path in temp_paths:
            if temp_path.exists():
                temp_path.unlink()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
