"""Offline card recompute (OVERHAUL-1103 §2-1 card rows): how far would the entry gate move?

Reads candidate_day rows (a read-only extract or `C:/stock/state/runtime.sqlite?mode=ro`), checks
that P = Σ w·f / Σ w with unknown rows at f = 0.5 reproduces the stored `p_ppm` (score.rs V3/V4:
unknown = neutral, owner 2026-10-26), then recomputes the card grade with the rows that are
structurally unknown at decision time dropped from P (their weight leaves the denominator), and
prints the grade shift per market and playbook.

usage: python -I card_recompute.py <sqlite> [first_session]
"""
import collections
import json
import sqlite3
import sys

sys.stdout.reconfigure(encoding="utf-8")
DB = sys.argv[1]
FIRST = sys.argv[2] if len(sys.argv) > 2 else "2026-10-27"
NEUTRAL = 500_000
# Rows the audit found unknown 73–100 % at decision time (no base found, no M5 / intraday volume
# before the open): constant 0.5 under the neutral rule.
STRUCTURAL = {"base_contractions", "base_last_contraction_pct", "base_volume_dryup_ratio",
              "m5_reclaim_strength_atr", "entry_pivot_distance_pct", "rvol_tod"}


def grade(c):
    return "A" if c >= 0.75 else "B" if c >= 0.55 else "C" if c >= 0.35 else "D"


uri = DB if DB.startswith("file:") else f"file:{DB}?mode=ro"
con = sqlite3.connect(uri, uri=True)
rows = con.execute(
    "select market, setup, grade, score_ppm, s_ppm, p_ppm, w_ppm, indicators_json from candidate_day "
    "where session >= ? and last_grade is null and indicators_json is not null", (FIRST,)).fetchall()
repro = collections.Counter()
shift = collections.Counter()
by_setup = collections.defaultdict(collections.Counter)
for market, setup, g, score, s, p, w, ind in rows:
    items = [i for i in json.loads(ind) if i.get("card") == "P" and i.get("weight_ppm")]
    if not items or p is None or w is None:
        repro["no_p"] += 1
        continue

    def p_of(keep):
        num = den = 0
        for i in items:
            if not keep(i):
                continue
            if i.get("status") == "COUNTED_IN_STORY":
                continue
            f = i["f_ppm"] if i.get("status") == "KNOWN" and i.get("f_ppm") is not None else NEUTRAL
            num += i["weight_ppm"] * f
            den += i["weight_ppm"]
        return num / den / 1e6 if den else None

    p_now = p_of(lambda i: True)
    repro["match" if p_now is not None and abs(p_now * 1e6 - p) <= 2_000 else "differ"] += 1
    p_new = p_of(lambda i: i["id"] not in STRUCTURAL)
    if p_new is None:
        continue
    wf = w / 1e6
    c_now = score / 1e6
    s_part = (s / 1e6) if s is not None else None
    c_new = (wf * s_part + (1 - wf) * p_new) if s_part is not None else p_new
    shift[(market, grade(c_now), grade(c_new))] += 1
    by_setup[(market, setup)][(grade(c_now), grade(c_new))] += 1

print("reproduce stored p_ppm with unknown = 0.5:", dict(repro))
print("\ngrade now -> grade with structural-unknown rows dropped (market, now, new): count")
for k, v in sorted(shift.items()):
    print(" ", k, v)
moved = collections.Counter()
for (market, setup), c in by_setup.items():
    for (a, b), n in c.items():
        if a != b:
            moved[(market, setup, f"{a}->{b}")] += n
print("\nmoved by setup:")
for k, v in sorted(moved.items(), key=lambda kv: -kv[1])[:20]:
    print(" ", k, v)
