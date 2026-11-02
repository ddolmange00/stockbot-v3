"""Per-lot timeline of the stopped lots since 10-27 (from the scratch extract of runtime.sqlite).

entry (ENTRY note) → ladder leg orders (intent contains the lot id, LADDER_LEG) → stop raises
(STOP_RAISE notes) → exit (EXIT note). Answers: did the lot have legs, where were they against
the stops in force, were legs cancelled after a raise passed them, how fast did the stop hit.
"""
import collections
import datetime
import json
import sqlite3
import sys

sys.stdout.reconfigure(encoding="utf-8")
DB = sys.argv[1] if len(sys.argv) > 1 else "lots_1103.sqlite"
c = sqlite3.connect(DB)
since = int(datetime.datetime(2026, 10, 27).timestamp() * 1e9)
STOPS = ("PROTECTIVE_STOP", "EXIT_BY_AVG_STOP_LOSS", "FAILED_BREAKOUT")


def t(ns):
    return datetime.datetime.fromtimestamp(ns / 1e9).strftime("%m-%d %H:%M")


def px(o):
    raw, scale = o
    return raw / (10 ** scale) if raw is not None else None


notes = collections.defaultdict(list)
for lot, m, sym, strat, kind, at, rule, text, vj in c.execute(
        "select lot_id, market, symbol, strategy, kind, at_ns, rule, text, values_json from lot_note order by at_ns"):
    notes[lot].append(dict(m=m, sym=sym, strat=strat, kind=kind, at=at, rule=rule, text=text,
                           v=json.loads(vj) if vj else {}))
orders = c.execute("select intent_id, side, state, limit_price_raw, price_scale, qty_raw, qty_scale, "
                   "created_at_ns, updated_at_ns from open_orders").fetchall()

summary = collections.Counter()
rows = []
for lot, ns in notes.items():
    exits = [n for n in ns if n["kind"] == "EXIT" and n["rule"] in STOPS and n["at"] >= since]
    if not exits:
        continue
    ex = exits[-1]
    entry = next((n for n in ns if n["kind"] == "ENTRY"), None)
    raises = [n for n in ns if n["kind"] == "STOP_RAISE"]
    key = lot.split("#")[0]
    legs = [o for o in orders if key in o[0] and "LADDER_LEG" in o[0] and o[1] == "BUY"]
    leg_desc = []
    for ik, side, state, lp, sc, q, qs, cr, up in legs:
        p = lp / (10 ** sc) if lp is not None else None
        # the highest stop in force when this leg order ended
        stop_then = None
        for r in raises:
            if r["at"] <= up:
                stop_then = float(r["v"].get("level", "nan"))
        passed = stop_then is not None and p is not None and p <= stop_then
        leg_desc.append((p, state, t(cr), t(up), stop_then, passed))
    e_avg = float(entry["v"]["avg"]) if entry and "avg" in entry["v"] else None
    e_stop = float(entry["v"]["stop"]) if entry and "stop" in entry["v"] else None
    first_raise = raises[0] if raises else None
    hours = (ex["at"] - entry["at"]) / 3.6e12 if entry else None
    origin = "starter" if "starter" in json.dumps(ex["v"]) else "entry"
    strat = (ex["strat"] or "?").split("@")[0]
    n_fill = sum(1 for l in leg_desc if l[1] == "FILLED")
    n_passed = sum(1 for l in leg_desc if l[5] and l[1] != "FILLED")
    summary[(strat, origin, "legs" if legs else "no_legs")] += 1
    summary[("raised_before_exit", bool(raises))] += 1
    summary[("leg_ended_under_raised_stop", n_passed > 0)] += 1
    final_stop = float(raises[-1]["v"]["level"]) if raises else e_stop
    stop_vs_entry = (final_stop / e_avg - 1) * 100 if e_avg and final_stop else None
    if stop_vs_entry is not None:
        summary[("final_stop_at_or_above_entry", stop_vs_entry >= -0.05)] += 1
    rows.append((ex["m"], ex["sym"], strat, origin, t(entry["at"]) if entry else "?", t(ex["at"]),
                 round(hours, 1) if hours else None, e_avg, e_stop, final_stop,
                 None if stop_vs_entry is None else round(stop_vs_entry, 2), len(raises),
                 f"legs {len(legs)} fill {n_fill} passed {n_passed}", ex["rule"]))

for r in sorted(rows, key=lambda r: r[5]):
    print(" | ".join(str(x) for x in r))
print()
for k, v in sorted(summary.items(), key=lambda kv: str(kv[0])):
    print(v, k)
