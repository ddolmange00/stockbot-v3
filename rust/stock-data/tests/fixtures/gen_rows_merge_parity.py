"""Regenerate ``rows_merge_parity.json`` — the pre-commit merges of the non-bar collectors, which
``stock_data::rows_merge`` must reproduce:

* ``python/stockbot_io/normalize/events.py`` ``merge_events`` (first receipt · next revision on a new
  payload · ``regresses`` hold — the DART ``dart_major_reports.regresses`` policy and none);
* ``python/stockbot_io/jobs/ingest_market_context.py`` ``merge_rows`` (features first receipt · conflict
  lines with ``_value_text``), shared by ``_open_commit`` and ``ingest_symbol_features``;
* ``python/stockbot_io/jobs/ingest_events.py`` ``merge_rows`` (immutable SEC events);
* ``python/stockbot_io/jobs/ingest_fundamentals.py`` ``merge_rows`` (immutable DART source revisions,
  corrections append with ``dart_fundamentals.fact_id``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_rows_merge_parity.py

Every value comes from calling those Python functions on the rows below; error cases record the
exception class and message. Rows are recorded whole (the merges hand back the caller's own rows,
copied or with replaced columns, so the full row is the observable). Deterministic: re-running on an
unchanged tree rewrites the same bytes.
"""
from __future__ import annotations

import json
import math
import sys
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(ROOT / "python"), str(ROOT)]

from stockbot_io.jobs import ingest_events, ingest_fundamentals  # noqa: E402
from stockbot_io.jobs import ingest_market_context as imc  # noqa: E402
from stockbot_io.normalize.events import event_row, merge_events  # noqa: E402
from stockbot_io.providers.kr import dart_major_reports  # noqa: E402
from stockbot_io.providers.kr.dart_fundamentals import fact_id  # noqa: E402

OUT = Path(__file__).with_name("rows_merge_parity.json")


def jsonable(value: Any) -> Any:
    """Floats as ``{"f": repr}`` (NaN/inf survive JSON, and the exact text is the observable)."""
    if isinstance(value, float):
        return {"f": repr(value)}
    if isinstance(value, dict):
        return {k: jsonable(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [jsonable(v) for v in value]
    return value


def ev(src, sid, kind, payload, *, at=None, day=None, ingested=1_000):
    return event_row(
        source_id=src, source_event_id=sid, event_kind=kind, source_event_kind=f"{kind}-raw",
        instrument_id="KR-000001", payload=payload, ingested_at_ns=ingested,
        available_at_ns=at, available_date=day, occurred_at_ns=at,
    )


def events_cases() -> list[dict[str, Any]]:
    present = {"detail_status": "PRESENT", "n": 1}
    missing = {"detail_status": "MISSING", "n": 1}
    a0 = ev("dart_ds005", "R1", "RIGHTS", present, day="2026-09-02")
    b0 = ev("dart_ds005", "R2", "SPLIT", {"x": "가"}, at=1_790_000_000_000_000_000)
    c0 = ev("kis_ksd", "S1", "DIVIDEND", {"amt": 100}, day="2026-09-01")
    c1 = {**ev("kis_ksd", "S1", "DIVIDEND", {"amt": 120}, day="2026-09-03"), "revision": 1,
          "event_id": "kis_ksd:S1:DIVIDEND:1", "supersedes": "kis_ksd:S1:DIVIDEND:0"}
    dup = dict(c0)  # the same identity twice at revision 0 — the first read is the latest
    dup["payload_sha256"] = "f" * 64
    cases = []
    for name, existing, incoming, policy in (
        ("new_and_reobserved", [a0, c0], [ev("dart_ds005", "R1", "RIGHTS", present, day="2026-09-02", ingested=9),
                                          b0], "none"),
        ("revision_from_latest", [c0, c1], [ev("kis_ksd", "S1", "DIVIDEND", {"amt": 130}, day="2026-09-04")], "none"),
        ("revision_twice_in_one_batch", [c0], [ev("kis_ksd", "S1", "DIVIDEND", {"amt": 1}, day="2026-09-05"),
                                               ev("kis_ksd", "S1", "DIVIDEND", {"amt": 2}, day="2026-09-06"),
                                               ev("kis_ksd", "S1", "DIVIDEND", {"amt": 2}, day="2026-09-06")], "none"),
        ("dart_hold_on_regression", [a0], [ev("dart_ds005", "R1", "RIGHTS", missing, day="2026-09-03")], "dart"),
        ("dart_correction_when_both_present", [a0], [ev("dart_ds005", "R1", "RIGHTS", {**present, "n": 2},
                                                         day="2026-09-03")], "dart"),
        ("no_policy_takes_the_regression", [a0], [ev("dart_ds005", "R1", "RIGHTS", missing, day="2026-09-03")], "none"),
        ("duplicate_latest_first_wins", [c0, dup], [ev("kis_ksd", "S1", "DIVIDEND", {"amt": 100}, day="2026-09-01")], "none"),
        ("sort_mixed_availability", [b0, c0], [ev("dart_ds005", "Z9", "RIGHTS", {"k": 1}, at=5),
                                                ev("dart_ds005", "A0", "RIGHTS", {"k": 1}, day="2026-08-30")], "none"),
        ("empty", [], [], "none"),
    ):
        regresses = dart_major_reports.regresses if policy == "dart" else (lambda _o, _n: False)
        merged = merge_events(existing, incoming, regresses=regresses)
        cases.append({
            "name": name, "policy": policy, "existing": existing, "incoming": incoming,
            "snapshot": merged.snapshot, "added": [r["event_id"] for r in merged.added],
            "reobserved": merged.reobserved, "revised": merged.revised, "held": merged.held,
        })
    return cases


def feat(fid, ts, *, value=None, raw=None, scale=None, kind="RATIO", quality="HEALTHY", version="1.0.0",
         inst="MKT:KR", available=None):
    return {
        "instrument_id": inst, "ts_ns": ts, "feature_id": fid, "feature_version": version,
        "value_kind": kind, "value": value, "value_raw": raw, "value_scale": scale, "sample_n": 1,
        "confidence": None, "available_at_ns": available if available is not None else ts + 5, "quality": quality,
    }


def features_cases() -> list[dict[str, Any]]:
    floats = [0.1, 1e16, 1.5e-05, 123456789.123, -0.0, 3.0, 1.5e300, 2.5e-07, 1e22, 0.0001, 12345.678901234567,
              float("inf"), float("-inf"), float("nan")]
    cases = []
    existing = [feat("b", 2, value=1.0), feat("a", 9, raw=12345, scale=2, kind="PRICE"), feat("a", 1, value=0.5),
                feat("b", 2, value=7.0)]  # a duplicate key: the last one is "known"
    incoming = [feat("a", 1, value=0.5, available=99), feat("b", 2, value=7.0), feat("b", 2, value=1.0),
                feat("a", 9, raw=12346, scale=2, kind="PRICE"), feat("a", 9, raw=12345, scale=None, kind="PRICE"),
                feat("c", 3, quality="MISSING"), feat("c", 3, value=2.0), feat("a", 0, value=4.0),
                feat("a", 1, value=0.5, version="1.0.1"), feat("b", 1, value=1.0, inst="MKT:US")]
    for value in floats:
        incoming.append(feat("f", 100, value=value))
    merged, added, reobserved, conflicts = imc.merge_rows(existing, incoming)
    cases.append({"name": "first_receipt", "existing": existing, "incoming": incoming, "snapshot": merged,
                  "added": added, "reobserved": reobserved, "conflicts": conflicts})
    merged, added, reobserved, conflicts = imc.merge_rows([], [])
    cases.append({"name": "empty", "existing": [], "incoming": [], "snapshot": merged, "added": added,
                  "reobserved": reobserved, "conflicts": conflicts})
    nan_first = [feat("n", 1, value=float("nan"))]
    merged, added, reobserved, conflicts = imc.merge_rows(nan_first, [feat("n", 1, value=float("nan"))])
    cases.append({"name": "nan_is_not_equal", "existing": nan_first, "incoming": [feat("n", 1, value=float("nan"))],
                  "snapshot": merged, "added": added, "reobserved": reobserved, "conflicts": conflicts})
    return cases


def sec(sid, kind="FILING", *, at=1, ingested=1, payload="{}", extra=None):
    row = {
        "event_id": f"sec:{sid}:{kind}:0", "instrument_id": "US-1", "source_id": "sec", "source_event_id": sid,
        "event_kind": kind, "source_event_kind": "8-K", "occurred_at_ns": at, "available_at_ns": at,
        "available_date": None, "availability_policy": "EXACT", "ingested_at_ns": ingested, "revision": 0,
        "supersedes": None, "payload_json": payload, "payload_sha256": "0" * 64, "quality": "HEALTHY",
    }
    row.update(extra or {})
    return row


def sec_cases() -> list[dict[str, Any]]:
    cases = []
    for name, existing, incoming in (
        ("replay_keeps_first_receipt", [sec("B", at=5), sec("A", at=5)], [sec("A", at=5, ingested=99), sec("C", at=2)]),
        ("conflict_refused", [sec("A")], [sec("A", payload='{"x":1}')]),
        ("new_key_twice", [], [sec("A", at=3), sec("A", at=3, ingested=7)]),
        ("int_equals_float", [sec("A", extra={"revision": 0})], [sec("A", extra={"revision": 0.0})]),
    ):
        try:
            merged, added = ingest_events.merge_rows(list(existing), list(incoming))
            cases.append({"name": name, "existing": existing, "incoming": incoming, "snapshot": merged, "added": added})
        except Exception as exc:  # noqa: BLE001 — the class and text are the observable
            cases.append({"name": name, "existing": existing, "incoming": incoming,
                          "error": [type(exc).__name__, str(exc)]})
    return cases


def fund(metric, *, src_rev="r1", day="2026-03-10", revision=0, value=100, unit="KRW", filing="F1",
         inst="KR-000001", fiscal_end="2025-12-31", supersedes=None, ingested=1):
    row = {
        "instrument_id": inst, "source_id": "dart", "metric_id": metric, "fiscal_start": "2025-01-01",
        "fiscal_end": fiscal_end, "fiscal_kind": "FY", "unit": unit, "value_raw": value, "value_scale": 0,
        "currency": "KRW", "source_filing_id": filing, "source_metric_id": f"ifrs:{metric}",
        "source_revision": src_rev, "available_date": day, "available_at_ns": None, "ingested_at_ns": ingested,
        "revision": revision, "supersedes": supersedes, "quality": "HEALTHY",
    }
    row["fact_id"] = fact_id(row)
    return row


def fundamentals_cases() -> list[dict[str, Any]]:
    base = fund("revenue")
    cases = []
    for name, existing, incoming in (
        ("new_correction_and_replay", [base, fund("op_income")],
         [fund("revenue", ingested=9), fund("revenue", src_rev="r2", day="2026-04-01", value=110, filing="F2"),
          fund("net_income", unit="백만원"), fund("revenue", src_rev="r3", day="2026-05-01", value=111, filing="F3")]),
        ("conflicting_replay", [base], [fund("revenue", value=999)]),
        ("older_filing_refused", [base], [fund("revenue", src_rev="r0", day="2026-01-01", filing="F0")]),
        ("history_max_revision_first", [base, fund("revenue", src_rev="r2", revision=1, day="2026-04-01"),
                                        fund("revenue", src_rev="r9", revision=1, day="2026-04-02")],
         [fund("revenue", src_rev="r4", day="2026-06-01", filing="F4")]),
        ("empty", [], []),
    ):
        try:
            merged, added = ingest_fundamentals.merge_rows(list(existing), list(incoming))
            cases.append({"name": name, "existing": existing, "incoming": incoming, "snapshot": merged, "added": added})
        except Exception as exc:  # noqa: BLE001
            cases.append({"name": name, "existing": existing, "incoming": incoming,
                          "error": [type(exc).__name__, str(exc)]})
    return cases


def main() -> int:
    assert math.isnan(float("nan"))
    out = {
        "events": events_cases(),
        "features": features_cases(),
        "sec_events": sec_cases(),
        "fundamentals": fundamentals_cases(),
        "value_columns": list(imc.VALUE_COLUMNS),
    }
    OUT.write_text(json.dumps(jsonable(out), ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
