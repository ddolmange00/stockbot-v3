"""The Python oracle's rows for the N-PORT parity fixture (`2026q3_sample_nport.zip`, cut from the
real SEC 2026q3 data set by `cut_sample.py`), frozen as `expected.json` for the Rust port's golden.

Runs the Python provider unchanged (`stockbot_io.providers.us.sec_nport.SecNportSource.collect`)
on the sample, with a stub download (the fixture zip, a fixed receipt and Last-Modified) and the
fixture's resolver (`resolver.json`: fund class ticker → fund id, holding ticker → instrument id)
in place of the symbol master; the pending rows are made as `ingest_open_data.resolve_pending`
makes them. Run from the repository root with the dev venv, at a commit that still has the Python
provider:

    PYTHONPATH=python C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -B \\
        rust/stock-filings/tests/fixtures/sec_nport/gen_expected.py

`expected.json`: the run's revisions, notes and dropped pendings, then `relations` and `features`
as tables — `same` (the value every row holds), `columns` (the rest) and `rows` (one a line;
relations by `source_edge_id`, features by instrument, feature, ts). A relation's `attrs_json` is
pinned by its digest (`attrs_sha256`, checked here to hash `attrs_json`); `attrs_samples` keeps
the text of one row of each attrs shape.

The committed `expected.json` is this run's output with its placeholder instrument ids rewritten
to canonical ones by `canonical_ids.py` (2026-10-18): the provider this ran is gone, and it copies
a resolver id through unread, so the rewrite is the run on the rewritten `resolver.json`.
"""

import hashlib
import json
import shutil
import tempfile
from pathlib import Path

from stockbot_io.providers.public_http import Fetched
from stockbot_io.providers.us.sec_nport import SecNportSource, series_ticker_map

HERE = Path(__file__).resolve().parent
ZIP = HERE / "2026q3_sample_nport.zip"
#: The receipt of the 2026-10-11 05:00 KST run (its job id) and the data set's Last-Modified
#: (`Wed, 07 Oct 2026 16:13:21 GMT`).
RECEIVED_NS = 1_791_662_449_169_156_400
LAST_MODIFIED_NS = 1_791_389_601_000_000_000


class StubHttp:
    calls = 1

    def download(self, url: str, dest: Path, **_: object) -> Fetched:
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ZIP, dest)
        data = dest.read_bytes()
        return Fetched(
            url_label=url,
            status=200,
            received_ns=RECEIVED_NS,
            sha256=hashlib.sha256(data).hexdigest(),
            size=len(data),
            last_modified_ns=LAST_MODIFIED_NS,
            headers={},
            path=dest,
        )


def _json(value: object) -> str:
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))


def _table(rows: list[dict]) -> str:
    keys = sorted(rows[0])
    assert all(sorted(r) == keys for r in rows)
    same = {k: rows[0][k] for k in keys if all(r[k] == rows[0][k] for r in rows)}
    columns = [k for k in keys if k not in same]
    body = ",\n  ".join(_json([r[k] for k in columns]) for r in rows)
    return f'{{"same": {_json(same)}, "columns": {_json(columns)}, "rows": [\n  {body}\n ]}}'


def main() -> None:
    resolver = json.loads((HERE / "resolver.json").read_text(encoding="utf-8"))
    mf = json.loads((HERE / "company_tickers_mf.json").read_text(encoding="utf-8"))
    funds, holdings = resolver["funds"], resolver["holdings"]
    with tempfile.TemporaryDirectory() as cache:
        source = SecNportSource(
            StubHttp(),
            period="2026q3",
            cache_dir=Path(cache),
            series_tickers=series_ticker_map(mf),
            fund_resolver=lambda tickers: {t: funds[t] for t in tickers if t in funds},
            now_ns=lambda: RECEIVED_NS,
        )
        out = source.collect()
    rows: dict[str, list[dict]] = {}
    dropped = 0
    for pending in out.pending:
        ids = tuple(holdings.get(key[0]) if key is not None else None for key in pending.keys)
        if any(req and value is None for req, value in zip(pending.required, ids, strict=True)):
            dropped += 1
            continue
        rows.setdefault(pending.dataset, []).extend(pending.make(ids))
    relations = sorted(rows.get("relations", []), key=lambda r: r["source_edge_id"])
    features = sorted(
        rows.get("features", []), key=lambda r: (r["instrument_id"], r["feature_id"], r["ts_ns"])
    )
    samples: dict[str, str] = {}
    shapes: set[tuple] = set()
    for row in relations:
        attrs = row.pop("attrs_json")
        assert hashlib.sha256(attrs.encode()).hexdigest() == row["attrs_sha256"]
        # The attrs text of the first row of each shape (its key set, its dst node kind, a
        # negative or leading-point percentage): what a port diffs first when a digest differs.
        parsed = json.loads(attrs)
        percentage = parsed.get("percentage", "")
        shape = (
            tuple(sorted(parsed)),
            row["dst_node"].split(":")[0],
            percentage[:1] if percentage[:1] in ("-", ".") else "",
        )
        if shape not in shapes:
            shapes.add(shape)
            samples[row["source_edge_id"]] = attrs
    for row in relations + features:
        row.pop("_rev", None)
    lines = [
        "{",
        f' "revisions": {_json(out.revisions)},',
        f' "notes": {_json(out.skipped)},',
        f' "dropped": {dropped},',
        f' "attrs_samples": {_json(samples)},',
        f' "relations": {_table(relations)},',
        f' "features": {_table(features)}',
        "}",
    ]
    (HERE / "expected.json").write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"relations {len(relations)} · features {len(features)} · dropped {dropped}")


if __name__ == "__main__":
    main()
