#!/usr/bin/env python3
"""Build an immutable full-CUSIP index from the official SEC Form 13F bulk corpus.

The full ZIP is read once and cached with an HTTP/SHA manifest. Output is a quarterly holdings
snapshot, not a transaction-flow estimate. This script has no account or order capability.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import sys
import tempfile
import urllib.request
from datetime import UTC, datetime
from pathlib import Path
from urllib.parse import urlparse

_ROOT = Path(__file__).resolve().parents[1]
if str(_ROOT) not in sys.path:
    sys.path.insert(0, str(_ROOT))

from trade.shared.utils.atomic_json import write_json  # noqa: E402

from us_trade.observe.providers.sec_13f import (  # noqa: E402
    Sec13FCacheClient,
    build_sec13f_index,
)
from us_trade.observe.providers.sec_edgar_client import SEC_CONTACT_EMAIL  # noqa: E402

_DEFAULT_URL = (
    "https://www.sec.gov/files/structureddata/data/form-13f-data-sets/"
    "01mar2026-31may2026_form13f.zip"
)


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
    parser.add_argument("--url", default=_DEFAULT_URL)
    parser.add_argument("--source-zip", default=None, help="이미 받은 공식 ZIP 사용(재다운로드 0)")
    parser.add_argument("--output-dir", default="data/observe/sec_13f")
    args = parser.parse_args()
    cusip = args.cusip.strip().upper() if args.cusip else None
    if cusip is not None and (len(cusip) != 9 or not cusip.isalnum()):
        raise SystemExit("--cusip must be exactly 9 alphanumeric characters")
    output_dir = Path(args.output_dir).resolve()
    output_dir.mkdir(parents=True, exist_ok=True)
    if args.source_zip:
        source_path = Path(args.source_zip).resolve()
        index = build_sec13f_index(source_path, output_dir, source_url=args.url)
        if cusip is not None:
            snapshot = Sec13FCacheClient(output_dir).fetch(cusip)
            if snapshot is None:
                raise SystemExit(f"CUSIP {cusip} not found in full index")
            write_json(output_dir / f"{cusip}.json", snapshot.to_dict())
        print(json.dumps(index, ensure_ascii=False, sort_keys=True))
        return 0
    with tempfile.NamedTemporaryFile(
        prefix="sec13f-", suffix=".zip", dir=output_dir, delete=False
    ) as temporary:
        temp_path = Path(temporary.name)
    try:
        manifest = _download(args.url, temp_path)
        now = datetime.now(UTC).isoformat()
        source_path = output_dir / Path(urlparse(args.url).path).name
        temp_path.replace(source_path)
        index = build_sec13f_index(
            source_path, output_dir, source_url=args.url,
            source_sha256=str(manifest["sha256"]),
        )
        snapshot = Sec13FCacheClient(output_dir).fetch(cusip) if cusip is not None else None
        if cusip is not None:
            if snapshot is None:
                raise SystemExit(f"CUSIP {cusip} not found in full index")
            write_json(output_dir / f"{cusip}.json", snapshot.to_dict())
        write_json(output_dir / "_manifest.json", {
            "schema_version": "sec13f_cache.v1", "downloaded_at": now,
            "source_path": str(source_path), **manifest,
        })
        result = dict(index)
        if snapshot is not None:
            result["materialized_cusip"] = cusip
            result["materialized_report_period"] = snapshot.report_period
        print(json.dumps(result, ensure_ascii=False, sort_keys=True))
    finally:
        if temp_path.exists():
            temp_path.unlink()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
