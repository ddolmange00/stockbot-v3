"""Capital-priority table for the C3 ladder profile (STR-31 v1.15, 정민님 2026-10-12): the rows of
S03S_SWING_PULLBACK_BUY@1.0.0 move to 1.1.0 — the package that adds the ladder profile (SWING_PM_V5) — with their ranks,
values and measurements unchanged; `pm` becomes 1.1.0's fingerprint PM axis and `pm_axes` gains its canonical text.
`cap_variant` stays C8 for every row (STR-31 v1.15-b §5: the table has no market key; the pm axis tells the profile
package apart).

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/priority_profile.py [--table <in>] --out <table.json>

The new axis is computed here exactly as stock-strategy `fingerprint.rs` `pm_params_digest` does (sha256 over
"pm_policy_params.v1\\n" + "<len>:<canonical text>") from 1.0.0's V4 canonical text, the V5 name and the profile's ten
keys, and checked against every existing axis of the table (each must reproduce). golden_ladder_profile.rs pins the
same canonical text; golden_setup_packages.rs compares the compiled axis with the table's rows.
"""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TABLE = REPO / "strategies" / "capital" / "setup_priority.v1.json"
OLD = "S03S_SWING_PULLBACK_BUY@1.0.0"
NEW = "S03S_SWING_PULLBACK_BUY@1.1.0"
NEW_SECTION = "5.0.0"
PROFILE = (
    ";ladder_profile_pairs=C3_SMA50_FIRST_TOUCH:T4;ladder_profile_markets=KR;"
    "ladder_profile_amount_weights=1,2,2;ladder_profile_loss_pct=40000;"
    "ladder_profile_stop_width_cap_pct=300000;ladder_profile_notional_cap_pct=300000;"
    "ladder_profile_min_leg_gap_atr=500000;ladder_profile_leg_ttl_sessions=20;"
    "ladder_profile_entry_hold=ON;ladder_profile_hold_zone_atr=1000000"
)


def digest(canonical: str) -> str:
    buf = "pm_policy_params.v1\n" + f"{len(canonical.encode())}:{canonical}"
    return hashlib.sha256(buf.encode()).hexdigest()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--table", type=Path, default=TABLE)
    ap.add_argument("--out", type=Path, required=True)
    a = ap.parse_args()
    table = json.loads(a.table.read_text(encoding="utf-8"))
    axes = {axis["pm"]: axis["canonical_text"] for axis in table["pm_axes"]}
    for pm, text in axes.items():
        assert pm.split("#", 1)[1] == digest(text), f"an axis does not reproduce: {pm}"
    old_rows = [r for r in table["rows"] if r["package"] == OLD]
    assert old_rows, f"no {OLD} row"
    old_pm = {r["pm"] for r in old_rows}
    assert len(old_pm) == 1, old_pm
    old_text = axes[old_pm.pop()]
    assert old_text.startswith("SWING_PM_V4;"), old_text[:40]
    new_text = old_text.replace("SWING_PM_V4;", "SWING_PM_V5;", 1) + PROFILE
    new_pm = f"{NEW_SECTION}+SWING_PM_V5@1.0.0#{digest(new_text)}"
    for row in old_rows:
        assert row["cap_variant"] == "C8", row
        row["package"] = NEW
        row["pm"] = new_pm
    if new_pm not in axes:
        table["pm_axes"].append({"pm": new_pm, "canonical_text": new_text})
    table["contract"] = "plan/impl/STR-31-setups.md v1.15 §5 (C3 ladder profile, 정민님 2026-10-12)"
    note = (
        "C3 ladder profile (정민님 2026-10-12, STR-31 v1.15): the S03S rows moved to S03S_SWING_PULLBACK_BUY@1.1.0 "
        "(SWING_PM_V5 = V4 + the C3 ladder profile) with ranks, values and measurements unchanged; cap_variant stays "
        "C8 — the table has no market key and C3 keeps 8 % in the US; the pm axis tells the profile package apart."
    )
    if note not in table["notes"]:
        table["notes"].append(note)
    a.out.write_text(json.dumps(table, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"{a.out}: {len(old_rows)} rows {OLD} -> {NEW}, pm {new_pm}")


if __name__ == "__main__":
    main()
