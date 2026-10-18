"""One-time rewrite (2026-10-18, tri3 B) of the fixture's placeholder instrument ids into ids of the
canonical shape `^US-[0-9]{9}$` — the shape the lake's relations and nport_contributions contracts
require of `src_instrument_id`, `dst_instrument_id`, `fund_instrument_id` and `instrument_id`.

The first cut (`cut_sample.py` before this change) minted `US-FUND-<class ticker>` for a fund and
`US-<ticker>` for a holding. In production both come from the symbol master (`nport_run::resolve`,
an `InstrumentId`), so the placeholders were never a shape a real run writes, and the lake refuses
them. The Python oracle (`gen_expected.py`) treats a resolver id as an opaque string — it copies it
into `src_instrument_id` / `dst_instrument_id` / the features' `instrument_id` and sorts the features
by it — and the provider it ran is gone (fdcb632dc), so `expected.json` is rewritten here through
the same map instead of re-run:

* every distinct placeholder of `resolver.json` (funds and holdings, 809), in sorted order, becomes
  `US-9000000NN…` counted from `US-900000001` — the map is monotone, so every order by instrument
  id (the features' sort, the read models' ties) is the order the oracle wrote;
* `resolver.json` and `expected.json` are rewritten token for token (a JSON string equal to a
  placeholder), nothing else in either file moves; `cut_sample.py` now mints the same ids.

    python -X utf8 -I canonical_ids.py   (from this directory; refuses an already rewritten fixture)
"""
import json
import re
from pathlib import Path

HERE = Path(__file__).resolve().parent
CANONICAL = re.compile(r"^US-[0-9]{9}$")


def canonical_map(placeholders):
    """Placeholder -> canonical id, monotone in the placeholders' sorted order."""
    return {old: f"US-{900_000_001 + i:09d}" for i, old in enumerate(sorted(set(placeholders)))}


def rewrite(path: Path, mapping: dict) -> int:
    raw = path.read_bytes()
    count = 0

    def swap(match: re.Match) -> bytes:
        nonlocal count
        old = match.group(1).decode("utf-8")
        if old not in mapping:
            return match.group(0)
        count += 1
        return b'"' + mapping[old].encode("utf-8") + b'"'

    path.write_bytes(re.sub(rb'"(US-[^"\\]*)"', swap, raw))
    return count


def main() -> None:
    resolver = json.loads((HERE / "resolver.json").read_text(encoding="utf-8"))
    placeholders = list(resolver["funds"].values()) + list(resolver["holdings"].values())
    if all(CANONICAL.match(p) for p in placeholders):
        raise SystemExit("already canonical")
    mapping = canonical_map(placeholders)
    assert len(mapping) == len(placeholders), "a placeholder named twice"
    expected_before = json.loads((HERE / "expected.json").read_text(encoding="utf-8"))
    n_resolver = rewrite(HERE / "resolver.json", mapping)
    n_expected = rewrite(HERE / "expected.json", mapping)
    expected = json.loads((HERE / "expected.json").read_text(encoding="utf-8"))
    # Nothing but the id columns moved, and the features are still in the oracle's order.
    for table in ("relations", "features"):
        cols = expected[table]["columns"]
        ids = {c for c in cols if c.endswith("instrument_id")}
        for before, after in zip(expected_before[table]["rows"], expected[table]["rows"], strict=True):
            for c, b, a in zip(cols, before, after, strict=True):
                assert (mapping.get(b, b) if c in ids else b) == a, (table, c, b, a)
    feats = expected["features"]
    idx = [feats["columns"].index(c) for c in ("instrument_id", "feature_id", "ts_ns")]
    keys = [tuple(r[i] for i in idx) for r in feats["rows"]]
    assert keys == sorted(keys), "features out of the oracle's order"
    for k in ("revisions", "notes", "dropped", "attrs_samples"):
        assert expected[k] == expected_before[k], k
    print(f"ids {len(mapping)} · resolver tokens {n_resolver} · expected tokens {n_expected}")


if __name__ == "__main__":
    main()
