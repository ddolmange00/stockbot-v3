#!/usr/bin/env python3
"""Download official SEC FTD archives and build an immutable local SQLite index."""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import tempfile
import urllib.request
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urljoin, urlparse

_ROOT = Path(__file__).resolve().parents[1]
if str(_ROOT) not in sys.path:
    sys.path.insert(0, str(_ROOT))

from stockbot.markets.us.sources.sec_edgar_client import SEC_CONTACT_EMAIL  # noqa: E402
from stockbot.markets.us.sources.sec_ftd import build_sec_ftd_index  # noqa: E402

_CATALOG = "https://www.sec.gov/data-research/sec-markets-data/fails-deliver-data"
_ARCHIVE = re.compile(r"^/files/data/fails-deliver-data/cnsfails(?P<period>\d{6}[ab])\.zip$", re.I)


class _Links(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.hrefs: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        href = dict(attrs).get("href")
        if tag.lower() == "a" and href:
            self.hrefs.append(href)


def extract_official_archive_urls(html: str, *, limit: int = 24) -> tuple[str, ...]:
    parser = _Links()
    parser.feed(html)
    rows: dict[str, str] = {}
    for href in parser.hrefs:
        url = urljoin(_CATALOG, href)
        parsed = urlparse(url)
        match = _ARCHIVE.fullmatch(parsed.path)
        if parsed.scheme == "https" and parsed.hostname == "www.sec.gov" and match:
            rows[url] = match.group("period").lower()
    selected = tuple(sorted(rows, key=lambda url: (rows[url], url), reverse=True)[:limit])
    if not selected:
        raise RuntimeError("SEC FTD catalog exposed no valid archive links")
    return selected


def _is_official_archive_url(url: str) -> bool:
    parsed = urlparse(url)
    return (
        parsed.scheme == "https"
        and parsed.hostname == "www.sec.gov"
        and _ARCHIVE.fullmatch(parsed.path) is not None
    )


def discover_official_archive_urls(*, limit: int = 24) -> tuple[str, ...]:
    request = urllib.request.Request(
        _CATALOG, headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"}
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        return extract_official_archive_urls(
            response.read().decode("utf-8", "replace"), limit=limit
        )


def _download(url: str, target: Path) -> str:
    request = urllib.request.Request(
        url, headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"}
    )
    digest = hashlib.sha256()
    with urllib.request.urlopen(request, timeout=300) as response, target.open("wb") as output:
        while chunk := response.read(1024 * 1024):
            output.write(chunk)
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", default="data/observe/sec_ftd")
    parser.add_argument("--limit", type=int, default=24)
    parser.add_argument("--source-zip", action="append")
    parser.add_argument("--url", action="append")
    parser.add_argument(
        "--force-download",
        action="store_true",
        help="download an archive again even when the official filename already exists",
    )
    args = parser.parse_args()
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    if args.source_zip:
        paths = tuple(Path(item).resolve() for item in args.source_zip)
        urls = tuple(args.url) if args.url else (None,) * len(paths)
        if any(url is not None and not _is_official_archive_url(url) for url in urls):
            raise SystemExit("--url must be an official SEC FTD archive published by the catalog")
        print(json.dumps(build_sec_ftd_index(paths, output_dir, source_urls=urls),
                         ensure_ascii=False, sort_keys=True))
        return 0
    urls = tuple(args.url) if args.url else discover_official_archive_urls(limit=args.limit)
    if any(not _is_official_archive_url(url) for url in urls):
        raise SystemExit("--url must be an official SEC FTD archive published by the catalog")
    paths: list[Path] = []
    temporary: list[Path] = []
    try:
        for url in urls:
            final = output_dir / Path(urlparse(url).path).name
            if final.is_file() and not args.force_download:
                paths.append(final)
                continue
            with tempfile.NamedTemporaryFile(dir=output_dir, suffix=".zip", delete=False) as handle:
                temp = Path(handle.name)
            temporary.append(temp)
            _download(url, temp)
            temp.replace(final)
            paths.append(final)
        manifest = build_sec_ftd_index(tuple(paths), output_dir, source_urls=urls)
        print(json.dumps(manifest, ensure_ascii=False, sort_keys=True))
    finally:
        for path in temporary:
            if path.exists():
                path.unlink()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
