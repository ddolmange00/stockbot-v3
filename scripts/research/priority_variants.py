"""Capital-priority tables for decision c (정민님 2026-10-12: A4 and E2 out, rank by selection grade) — re-rank and / or
narrow the committed
E1' table (strategies/capital/setup_priority.v1.json, 6324c73f) by the S1 selection audit (02,
docs/research/2026-10-12-selection-audit/RESULTS.md). Values are not re-measured: `value_ppm` stays the E1' shrunk value.

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/priority_variants.py --rank s1|e1p
        [--exclude A4_TIGHT_AFTER_MOVE:T2,E2_FAILED_BREAKDOWN:T3] [--table <the E1' table>] --out <table.json>

    decided table (contract v1.14): --rank s1 --exclude A4_TIGHT_AFTER_MOVE:T2,E2_FAILED_BREAKDOWN:T3

* `--rank e1p` = the contract §5 producer rule as committed: value descending, ties by prereg_rank.
* `--rank s1`  = S1-A grade first: SELECTS by the S1 edge (D(pair) - D(R0v), B10, DEV) descending → UNDECIDED by value
  descending (ties prereg_rank) → ADVERSE by value descending, A6 (whose ADVERSE weakens to t -2.0 on fired rows) last.
* `--exclude` drops the pairs (c-exclude: their discovery rules' V2 leave them out) and moves the rows of the packages that
  lose a pair to the new package version (S04 1.5.0 → 1.5.1, S10 1.0.0 → 1.0.1).
* The output is checked against `composition/setup_priority.rs` `SetupPriorityTable::parse`'s rules (unique pair and rank
  per package, ranks and caps ≥ 1, PREREGISTERED rows unmeasured, MEASURED rows measured).
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TABLE = REPO / "strategies" / "capital" / "setup_priority.v1.json"
S1 = Path(r"C:\Users\ddolm\orca\stockbot-v3\data\research\s1-selection\report\s1a_pairs.json")
SHORT = {
    "T1_OPEN_RANGE": "T1",
    "T2_LINE_CROSS": "T2",
    "T3_CLOSE_CONFIRM": "T3",
    "T4_LIMIT_AT_LINE": "T4",
    "T5_SIGNAL_BAR": "T5",
    "T6_AT_CLOSE": "T6",
}
NEW_VERSION = {
    "S04_SWING_BREAKOUT@1.5.0": "S04_SWING_BREAKOUT@1.5.1",
    "S10_WYCKOFF_SPRING@1.0.0": "S10_WYCKOFF_SPRING@1.0.1",
}
DEMOTED_LAST = "A6_DONCHIAN_20:T2"
TIER = {"SELECTS": 0, "UNDECIDED": 1, "ADVERSE": 2}


def pair(row: dict) -> str:
    return f"{row['setup']}:{SHORT[row['timing']]}"


def check(table: dict) -> None:
    """SetupPriorityTable::parse's row rules (composition/setup_priority.rs)."""
    seen_pair, seen_rank = set(), set()
    assert table["rows"], "no row"
    for i, r in enumerate(table["rows"]):
        key = (r["package"], r["setup"], r["timing"])
        assert key not in seen_pair, f"rows[{i}]: the same pair twice in {r['package']}"
        seen_pair.add(key)
        assert (r["package"], r["rank"]) not in seen_rank, (
            f"rows[{i}]: rank {r['rank']} twice in {r['package']}"
        )
        seen_rank.add((r["package"], r["rank"]))
        assert r["rank"] >= 1 and r["prereg_rank"] >= 1 and r["max_concurrent"] >= 1, (
            f"rows[{i}]: below 1"
        )
        if r["source"] == "PREREGISTERED":
            assert r["measurement"] is None and r["status"] != "MEASURED", (
                f"rows[{i}]: PREREGISTERED measured"
            )
        elif r["status"] == "MEASURED":
            assert r["measurement"] is not None, f"rows[{i}]: MEASURED without a measurement"
    assert len({r["rank"] for r in table["rows"]}) == len(table["rows"]), (
        "ranks are not unique across the table"
    )


def main() -> None:
    ap = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    ap.add_argument("--rank", choices=("e1p", "s1"), required=True)
    ap.add_argument("--exclude", default="", help="comma-separated SETUP:Tn pairs")
    ap.add_argument(
        "--table", type=Path, default=TABLE, help="the E1' table read (default: this tree's)"
    )
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args()
    table = json.loads(a.table.read_text(encoding="utf-8"))
    excluded = {p for p in a.exclude.split(",") if p}
    s1 = {r["pair"]: r for r in json.loads(S1.read_text(encoding="utf-8"))}
    missing = sorted(pair(r) for r in table["rows"] if pair(r) not in s1)
    assert not missing, f"pairs without an S1 verdict: {missing}"
    unknown = sorted(excluded - {pair(r) for r in table["rows"]})
    assert not unknown, f"--exclude names pairs the table does not have: {unknown}"

    rows = [r for r in table["rows"] if pair(r) not in excluded]
    moved = sorted({r["package"] for r in table["rows"] if pair(r) in excluded})
    for r in rows:
        if r["package"] in moved:
            r["package"] = NEW_VERSION[r["package"]]

    def e1p_key(r: dict) -> tuple:
        return (-r["value_ppm"], r["prereg_rank"])

    def s1_key(r: dict) -> tuple:
        verdict = s1[pair(r)]["verdict"]
        edge = s1[pair(r)]["dev_B10_edge_r0v"]["edge"]
        last = pair(r) == DEMOTED_LAST
        within = (-edge,) if verdict == "SELECTS" else e1p_key(r)
        return (TIER[verdict], last, *within)

    rows.sort(key=s1_key if a.rank == "s1" else e1p_key)
    for rank, r in enumerate(rows, start=1):
        r["rank"] = rank
    table["rows"] = rows
    notes = [n for n in table["notes"] if not n.startswith(("DECISION_C", "S1 order"))]
    if a.rank == "s1" or excluded:
        # A variant is a v1.14 table: the notes say what its rows are (two of the E1' table's still described the
        # PREREGISTERED table), and the S04 breakout package is the one its rows name.
        s04 = next(
            r["package"] for r in rows if r["package"].startswith("S04_SWING_BREAKOUT@")
        ).split("@")[1]
        refreshed = []
        for note in notes:
            if note.startswith("PREREGISTERED rows are the contract §5 prior order"):
                note = (
                    "PREREGISTERED rows are the contract §5 prior order, not evidence: measurement = null; value_ppm = "
                    "their (cap_variant, pm) group's μ — 0 for a group with no MEASURED row."
                )
            elif note.startswith("rank = the global prereg order"):
                if a.rank == "s1":
                    continue
                note = "rank = value descending, ties by prereg_rank (contract §5 producer rule)."
            elif note.startswith("status LADDER_UNMEASURABLE_V1 = every S04 1.5.0 T2 pair"):
                note = note.replace("S04 1.5.0", f"S04 {s04}")
            refreshed.append(note)
        notes = refreshed
        table["contract"] = "plan/impl/STR-31-setups.md v1.14 §5 (decision c, 정민님 2026-10-12)"
    if a.rank == "s1":
        notes.append(
            "S1 order (decision c, 정민님 2026-10-12): rank = S1-A grade first — SELECTS by the S1 edge (C3, then B2 "
            "provisional), UNDECIDED by value descending (ties prereg_rank), ADVERSE after, A6 last (its ADVERSE "
            "weakens on fired rows: demoted, not removed). value_ppm stays the E1' shrunk net R and no longer "
            "orders the table (docs/research/2026-10-12-selection-audit/RESULTS.md)."
        )
    if excluded:
        notes.append(
            f"DECISION_C exclude (정민님 2026-10-12): pairs {sorted(excluded)} leave discovery (their rules' V2); "
            f"the rows of the packages that lost a pair moved to {[NEW_VERSION[m] for m in moved]} with their "
            "measurements as they were — the new versions differ only in the discovery rule (same cap_variant, "
            "pm and position body), so each measurement block still names the old version's candidate file."
        )
    if a.rank == "s1" and excluded and "D1_BOX_BOTTOM:T4" not in excluded:
        notes.append(
            "D1_BOX_BOTTOM:T4 stays in discovery, ranked ADVERSE before A6 (정민님 2026-10-12: confirm with the "
            "Shadow forward — its VAL is against DEV in both S1 (+0.040) and E1' (+0.030 R))."
        )
    table["notes"] = notes
    check(table)
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(
        json.dumps(table, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    print(f"{a.out.name}: {len(rows)} rows, rank {a.rank}, excluded {sorted(excluded) or '-'}")
    for r in rows[:6]:
        print(
            f"  {r['rank']:>2} {pair(r):<32} {s1[pair(r)]['verdict']:<9} value {r['value_ppm'] / 1e6:+.3f} {r['package']}"
        )
    print("  ...")
    for r in rows[-3:]:
        print(
            f"  {r['rank']:>2} {pair(r):<32} {s1[pair(r)]['verdict']:<9} value {r['value_ppm'] / 1e6:+.3f} {r['package']}"
        )


if __name__ == "__main__":
    main()
