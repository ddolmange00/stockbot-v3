#!/usr/bin/env python3
"""Download the latest official SEC N-PORT archive and stream it into SQLite."""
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
from stockbot.markets.us.sources.sec_nport import build_sec_nport_index  # noqa: E402

_CATALOG = "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets"
_ARCHIVE = re.compile(
    r"^/files/dera/data/form-n-port-data-sets/(?P<year>\d{4})q(?P<quarter>[1-4])_nport\.zip$",
    re.I,
)


class _Links(HTMLParser):
    def __init__(self) -> None:
        super().__init__()
        self.hrefs: list[str] = []

    def handle_starttag(self, tag: str, attrs: list[tuple[str, str | None]]) -> None:
        href = dict(attrs).get("href")
        if tag.lower() == "a" and href:
            self.hrefs.append(href)


def extract_official_archive_url(html: str) -> str:
    parser = _Links()
    parser.feed(html)
    rows: dict[str, tuple[int, int]] = {}
    for href in parser.hrefs:
        url = urljoin(_CATALOG, href)
        parsed = urlparse(url)
        match = _ARCHIVE.fullmatch(parsed.path)
        if parsed.scheme == "https" and parsed.hostname == "www.sec.gov" and match:
            rows[url] = (int(match.group("year")), int(match.group("quarter")))
    if not rows:
        raise RuntimeError("SEC N-PORT catalog exposed no valid archive link")
    return max(rows, key=lambda url: (rows[url], url))


def discover_official_archive_url() -> str:
    request = urllib.request.Request(
        _CATALOG, headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"}
    )
    with urllib.request.urlopen(request, timeout=60) as response:
        return extract_official_archive_url(response.read().decode("utf-8", "replace"))


def _is_official_archive_url(url: str) -> bool:
    parsed = urlparse(url)
    return (
        parsed.scheme == "https"
        and parsed.hostname == "www.sec.gov"
        and _ARCHIVE.fullmatch(parsed.path) is not None
    )


def _download(url: str, target: Path) -> str:
    request = urllib.request.Request(
        url, headers={"User-Agent": f"STOCKBOT research {SEC_CONTACT_EMAIL}"}
    )
    digest = hashlib.sha256()
    with urllib.request.urlopen(request, timeout=1800) as response, target.open("wb") as output:
        while chunk := response.read(4 * 1024 * 1024):
            output.write(chunk)
            digest.update(chunk)
    return digest.hexdigest()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", default="data/observe/sec_nport")
    parser.add_argument("--source-zip")
    parser.add_argument("--url")
    parser.add_argument(
        "--force-download",
        action="store_true",
        help="download the archive again even when the official filename already exists",
    )
    args = parser.parse_args()
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    if args.source_zip:
        source = Path(args.source_zip).resolve()
        if args.url is not None and not _is_official_archive_url(args.url):
            raise SystemExit("--url must be an official SEC N-PORT archive published by the catalog")
        print(json.dumps(build_sec_nport_index(source, output_dir, source_url=args.url),
                         ensure_ascii=False, sort_keys=True))
        return 0
    url = args.url or discover_official_archive_url()
    parsed = urlparse(url)
    if not _is_official_archive_url(url):
        raise SystemExit("--url must be an official SEC N-PORT archive published by the catalog")
    source = output_dir / Path(parsed.path).name
    if source.is_file() and not args.force_download:
        manifest = build_sec_nport_index(source, output_dir, source_url=url)
        print(json.dumps(manifest, ensure_ascii=False, sort_keys=True))
        return 0
    with tempfile.NamedTemporaryFile(dir=output_dir, suffix=".zip", delete=False) as handle:
        temporary = Path(handle.name)
    try:
        _download(url, temporary)
        temporary.replace(source)
        manifest = build_sec_nport_index(source, output_dir, source_url=url)
        print(json.dumps(manifest, ensure_ascii=False, sort_keys=True))
    finally:
        if temporary.exists():
            temporary.unlink()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
