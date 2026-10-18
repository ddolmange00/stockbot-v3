"""Capital-priority table re-key (FLOW-1018 §0-5 · §1-9, the V6 package round; lead 10-18 "setup_priority 재키 경로
먼저"): every row's `pm` and `cap_variant` are computed from its package's own `strategy.toml`, exactly as the
compiler states them, so a new package version gets its rows from the file it ships in — never typed by hand.

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/priority_rekey.py check
    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/priority_rekey.py carry \
        --map S03S_SWING_PULLBACK_BUY@1.2.1=S03S_SWING_PULLBACK_BUY@1.3.0 ... \
        [--add <rows.json>] [--note <text>] --out strategies/capital/setup_priority.v1.json
    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/priority_rekey.py rekey [--note <text>] \
        --out strategies/capital/setup_priority.v1.json    (after a PM_RULE bump: every row's suffix)

`check` proves the reading before anything is written: (1) every `pm_axes` digest reproduces from its canonical text
(stock-strategy `fingerprint.rs` `pm_params_digest`: sha256 over "pm_policy_params.v1\\n" + "<len>:<canonical text>");
(2) for every row, the canonical text built here from the row's package toml is the table's axis text, and the pm key
(`<section>+<policy>@1.0.0#<digest>` plus `+<PM_RULE>` for a playbook-managed package — `fingerprint.rs`
`pm_policy_version`) and `cap_variant` (`C<stop_width_cap_pct>`) are the row's. The table's existing axes are the oracle
for this serializer (key order, ppm spelling, the markets' fixed KR-then-US order, array joins).

`carry` copies each OLD version's rows to its NEW version — rank, prereg rank, value, status, measurement as they
were (precedent 51d4eca97: a new version of the same pairs keeps the table's order until it is measured) — with the
pm and cap of NEW's toml, and `--add` appends rows for pairs no version had (a new package: PREREGISTERED, no
measurement, pm and cap from its toml). Every row is checked as in `check` before the table is written. The Mac's
stock-strategy `golden_setup_packages` (`every_playbook_version_pm_is_the_priority_table_s`) compares the compiled axis
with these rows — the arbiter.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import tomllib
from decimal import Decimal
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TABLE = REPO / "strategies" / "capital" / "setup_priority.v1.json"
PACKAGES = REPO / "strategies" / "packages"
PM_RS = REPO / "rust" / "stock-strategy" / "src" / "playbook" / "pm.rs"
PLAYBOOK_RS = REPO / "rust" / "stock-strategy" / "src" / "playbook" / "mod.rs"
FACTORY_V2 = "SETUP_SCENARIO_FACTORY_V2"
POLICY_VERSION = "1.0.0"  # registry::policy::BUILTIN_VERSION — the resolved pin of every builtin policy

# policy_params.rs key lists, in reading order (SWING_LADDER_KEYS; the profile's pairs_text).
V4_KEYS = [
    "stop_rule",
    "reverse_signal_min_mfe_r",
    "reverse_signal_min_axes",
    "pyramid_max_adds",
    "pyramid_size_ratio",
    "focus_band_atr",
    "anticipatory_observation_tf",
    "anticipatory_confirm_bars",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "invalidation_confirm_tf",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "stop_width_cap_pct",
    "ladder_pivot_bars",
    "ladder_cushion_atr",
    "ladder_intraday_tf",
    "ladder_breakeven_fallback_mfe_r",
    "ladder_breakeven_cost_bps",
    "pyramid_overheat_atr",
]
V5_PROFILE_KEYS = [
    "ladder_profile_pairs",
    "ladder_profile_markets",
    "ladder_profile_amount_weights",
    "ladder_profile_loss_pct",
    "ladder_profile_stop_width_cap_pct",
    "ladder_profile_notional_cap_pct",
    "ladder_profile_min_leg_gap_atr",
    "ladder_profile_leg_ttl_sessions",
    "ladder_profile_entry_hold",
    "ladder_profile_hold_zone_atr",
]
# SWING_PM_V6 (FLOW-1018 §1-9, the V6 round): the profile is its shape only — the planned loss is the setup type
# table's (T-III), the T4 entry hold is the package's `[entry] t4_hold`.
V6_PROFILE_KEYS = [
    key
    for key in V5_PROFILE_KEYS
    if key not in ("ladder_profile_loss_pct", "ladder_profile_entry_hold", "ladder_profile_hold_zone_atr")
]
GRAMMARS = {
    "SWING_PM_V4": V4_KEYS,
    "SWING_PM_V5": V4_KEYS + V5_PROFILE_KEYS,
    "SWING_PM_V6": V4_KEYS + V6_PROFILE_KEYS,
}
# How each key is spelled in the canonical text (policy_params.rs `pairs`): a millionth count of one, a percent as
# a millionth count of one (8 % = 80 000), an integer as itself, a code as itself, a list joined by commas.
PPM = {
    "reverse_signal_min_mfe_r",
    "pyramid_size_ratio",
    "focus_band_atr",
    "anticipatory_rvol_min",
    "hard_stop_cushion_atr",
    "ladder_cushion_atr",
    "ladder_breakeven_fallback_mfe_r",
    "pyramid_overheat_atr",
    "ladder_profile_min_leg_gap_atr",
    "ladder_profile_hold_zone_atr",
}
PERCENT = {
    "stop_width_cap_pct",
    "ladder_profile_loss_pct",
    "ladder_profile_stop_width_cap_pct",
    "ladder_profile_notional_cap_pct",
}
INTEGER = {
    "reverse_signal_min_axes",
    "pyramid_max_adds",
    "anticipatory_confirm_bars",
    "invalidation_confirm_bars",
    "invalidation_confirm_buffer_bps",
    "ladder_pivot_bars",
    "ladder_breakeven_cost_bps",
    "ladder_profile_leg_ttl_sessions",
}
CODE = {
    "stop_rule",
    "anticipatory_observation_tf",
    "invalidation_confirm_tf",
    "ladder_intraday_tf",
    "ladder_profile_entry_hold",
}


def digest(canonical: str) -> str:
    buf = "pm_policy_params.v1\n" + f"{len(canonical.encode())}:{canonical}"
    return hashlib.sha256(buf.encode()).hexdigest()


def millionths(value: object, scale: int, key: str) -> str:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise SystemExit(f"{key}: {value!r} is not a number")
    exact = Decimal(repr(value)) * scale
    if exact != exact.to_integral_value():
        raise SystemExit(f"{key}: {value!r} is finer than the grammar reads")
    return str(int(exact))


def spelled(key: str, value: object) -> str:
    if key in PPM:
        return millionths(value, 1_000_000, key)
    if key in PERCENT:
        return millionths(value, 10_000, key)
    if key in INTEGER:
        if isinstance(value, bool) or not isinstance(value, int):
            raise SystemExit(f"{key}: {value!r} is not an integer")
        return str(value)
    if key in CODE:
        if not isinstance(value, str):
            raise SystemExit(f"{key}: {value!r} is not a code")
        return value
    if key == "ladder_profile_pairs":
        return ",".join(value)
    if key == "ladder_profile_markets":
        markets = set(value)
        if len(markets) != len(value) or not markets <= {"KR", "US"}:
            raise SystemExit(f"{key}: {value!r}")
        return ",".join(market for market in ("KR", "US") if market in markets)
    if key == "ladder_profile_amount_weights":
        return ",".join(str(int(weight)) for weight in value)
    raise SystemExit(f"{key}: no spelling known")


def pm_rule() -> str:
    found = re.search(r'pub const PM_RULE: &str = "([^"]+)";', PM_RS.read_text(encoding="utf-8"))
    if not found:
        raise SystemExit(f"no PM_RULE in {PM_RS}")
    return found.group(1)


def evt_playbook_packages() -> set[tuple[str, str]]:
    text = PLAYBOOK_RS.read_text(encoding="utf-8")
    block = re.search(r"pub const EVT_PLAYBOOK_PM_PACKAGES: \[\(&str, &str\); \d+\] = \[(.*?)\];", text, re.S)
    if not block:
        raise SystemExit(f"no EVT_PLAYBOOK_PM_PACKAGES in {PLAYBOOK_RS}")
    return set(re.findall(r'\("([A-Z0-9_]+)",\s*"([0-9.]+)"\)', block.group(1)))


def package_doc(package: str) -> dict:
    strategy, version = package.split("@", 1)
    path = PACKAGES / strategy / version / "strategy.toml"
    if not path.exists():
        raise SystemExit(f"{package}: no {path.relative_to(REPO)}")
    with path.open("rb") as handle:
        return tomllib.load(handle)


def axis_of(package: str, rule: str, evt: set[tuple[str, str]]) -> tuple[str, str, str]:
    """(pm, canonical text, cap_variant) of `package` as the compiler states them."""
    doc = package_doc(package)
    strategy, version = package.split("@", 1)
    if (doc["identity"]["strategy_id"], doc["identity"]["version"]) != (strategy, version):
        raise SystemExit(f"{package}: its toml names {doc['identity']}")
    body = doc["position_policy"]
    reference = body["policy_ref"]
    keys = GRAMMARS.get(reference)
    if keys is None:
        raise SystemExit(f"{package}: position policy {reference} has no grammar here")
    unknown = set(body) - set(keys) - {"version", "policy_ref"}
    if unknown:
        raise SystemExit(f"{package}: keys {sorted(unknown)} are not {reference}'s")
    missing = [key for key in keys if key not in body]
    if missing:
        raise SystemExit(f"{package}: keys {missing} not stated (restate every key)")
    text = reference + "".join(f";{key}={spelled(key, body[key])}" for key in keys)
    pm = f"{body['version']}+{reference}@{POLICY_VERSION}#{digest(text)}"
    if FACTORY_V2 in doc["scenario"].get("policy_refs", []) or (strategy, version) in evt:
        pm += f"+{rule}"
    cap = Decimal(repr(body["stop_width_cap_pct"]))
    if cap != cap.to_integral_value():
        raise SystemExit(f"{package}: stop_width_cap_pct {cap} is no whole percent")
    return pm, text, f"C{int(cap)}"


def check_table(table: dict) -> None:
    rule = pm_rule()
    evt = evt_playbook_packages()
    axes = {axis["pm"]: axis["canonical_text"] for axis in table["pm_axes"]}
    for pm, text in axes.items():
        if pm.split("#", 1)[1].split("+", 1)[0] != digest(text):
            raise SystemExit(f"an axis does not reproduce: {pm}")
    seen: dict[str, tuple[str, str, str]] = {}
    for index, row in enumerate(table["rows"]):
        package = row["package"]
        if package not in seen:
            seen[package] = axis_of(package, rule, evt)
        pm, text, cap = seen[package]
        if row["pm"] != pm:
            raise SystemExit(f"rows[{index}] {package} {row['setup']}: pm {row['pm']} != compiled {pm}")
        if row["cap_variant"] != cap:
            raise SystemExit(f"rows[{index}] {package} {row['setup']}: cap {row['cap_variant']} != {cap}")
        if axes.get(pm) != text:
            raise SystemExit(f"rows[{index}] {package}: the table's axis text is not the toml's\n{axes.get(pm)}\n{text}")
    pairs = [(row["package"], row["setup"], row["timing"]) for row in table["rows"]]
    if len(set(pairs)) != len(pairs):
        raise SystemExit("a pair is ranked twice in one package")
    ranks = [(row["package"], row["rank"]) for row in table["rows"]]
    if len(set(ranks)) != len(ranks):
        raise SystemExit("a rank is taken twice in one package")
    print(f"{len(table['rows'])} rows, {len(seen)} package versions, {len(axes)} axes: every pm, cap and axis reproduces")


def write(table: dict, out: Path) -> None:
    out.write_text(json.dumps(table, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")


def carry(table: dict, maps: list[str], add: Path | None, note: str | None) -> None:
    rule = pm_rule()
    evt = evt_playbook_packages()
    axes = {axis["pm"] for axis in table["pm_axes"]}

    def axis(package: str) -> tuple[str, str]:
        pm, text, cap = axis_of(package, rule, evt)
        if pm not in axes:
            table["pm_axes"].append({"pm": pm, "canonical_text": text})
            axes.add(pm)
        return pm, cap

    rows = table["rows"]
    for spec in maps:
        old, new = spec.split("=", 1)
        if not any(row["package"] == old for row in rows):
            raise SystemExit(f"--map {spec}: no {old} row")
        rows[:] = [row for row in rows if row["package"] != new]
        pm, cap = axis(new)
        for row in [row for row in rows if row["package"] == old]:
            rows.append({**row, "package": new, "pm": pm, "cap_variant": cap})
    if add is not None:
        for item in json.loads(add.read_text(encoding="utf-8")):
            pm, cap = axis(item["package"])
            rows[:] = [
                row
                for row in rows
                if (row["package"], row["setup"], row["timing"]) != (item["package"], item["setup"], item["timing"])
            ]
            rows.append(
                {
                    "setup": item["setup"],
                    "timing": item["timing"],
                    "package": item["package"],
                    "cap_variant": cap,
                    "pm": pm,
                    "source": "PREREGISTERED",
                    "status": item["status"],
                    "prereg_rank": item["prereg_rank"],
                    "rank": item["rank"],
                    "value_ppm": item["value_ppm"],
                    "max_concurrent": item["max_concurrent"],
                    "ladder_dependent": item["ladder_dependent"],
                    "measurement": None,
                }
            )
    if note and note not in table["notes"]:
        table["notes"].append(note)


def rekey(table: dict, note: str | None) -> None:
    """Every row's pm recomputed from its toml under the PM rule in force (a rule bump moves every
    playbook-managed row's suffix, nothing else): the parameter digest must stay the row's — only
    the `+<PM_RULE>` suffix may move; `pm_axes` follows the rows (renamed, an axis no row names is
    dropped)."""
    rule = pm_rule()
    evt = evt_playbook_packages()
    computed: dict[str, tuple[str, str, str]] = {}
    renamed: dict[str, str] = {}
    for index, row in enumerate(table["rows"]):
        package = row["package"]
        if package not in computed:
            computed[package] = axis_of(package, rule, evt)
        pm, _, cap = computed[package]
        if row["cap_variant"] != cap:
            raise SystemExit(f"rows[{index}] {package}: cap {row['cap_variant']} != {cap}")
        if row["pm"] != pm:
            head = lambda key: key.split("+playbook-pm.", 1)[0]  # noqa: E731
            if head(row["pm"]) != head(pm):
                raise SystemExit(f"rows[{index}] {package}: the parameter digest moved ({row['pm']} -> {pm})")
            renamed[row["pm"]] = pm
            row["pm"] = pm
    used = {row["pm"] for row in table["rows"]}
    axes: list[dict] = []
    seen: set[str] = set()
    for entry in table["pm_axes"]:
        pm = renamed.get(entry["pm"], entry["pm"])
        if pm in used and pm not in seen:
            axes.append({"pm": pm, "canonical_text": entry["canonical_text"]})
            seen.add(pm)
    for pm, text, _ in computed.values():
        if pm not in seen:
            axes.append({"pm": pm, "canonical_text": text})
            seen.add(pm)
    table["pm_axes"] = axes
    if note and note not in table["notes"]:
        table["notes"].append(note)
    print(f"{len(renamed)} pm keys renamed")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("command", choices=["check", "carry", "rekey"])
    ap.add_argument("--table", type=Path, default=TABLE)
    ap.add_argument("--map", action="append", default=[], help="OLD_ID@VERSION=NEW_ID@VERSION")
    ap.add_argument("--add", type=Path, help="a JSON list of new pair rows (package, setup, timing, status, ranks, ...)")
    ap.add_argument("--note", help="a line for the table's notes")
    ap.add_argument("--out", type=Path)
    a = ap.parse_args()
    table = json.loads(a.table.read_text(encoding="utf-8"))
    if a.command == "rekey":
        if not a.out:
            raise SystemExit("rekey needs --out")
        rekey(table, a.note)
        check_table(table)
        write(table, a.out)
        print(f"{a.out}: written")
        return
    check_table(table)
    if a.command == "check":
        if a.out:
            write(table, a.out)
        return
    if not a.out:
        raise SystemExit("carry needs --out")
    carry(table, a.map, a.add, a.note)
    check_table(table)
    write(table, a.out)
    print(f"{a.out}: written")


if __name__ == "__main__":
    main()
