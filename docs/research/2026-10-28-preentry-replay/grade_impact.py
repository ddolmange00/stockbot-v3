"""Today's A/B candidates by stock grade, old rule (coverage >= 0.5) vs new (known items only).

Read-only: runtime.sqlite (mode=ro) candidate_day; lake scrin_story (latest story run per
instrument) and setup_events (code -> instrument id). A Python port of
stock_strategy::playbook::story::{readings, GRADE table, weigh} and profile::grade_of — for counting
only; the runtime's numbers come from the Rust code.
"""
import json, os, sqlite3, sys
from collections import Counter, defaultdict
import pyarrow.parquet as pq
import pyarrow.compute as pc
import pandas as pd

LAKE = r"C:\Users\ddolm\orca\stockbot-v3\data\lake"
DB = r"C:\stock\state\runtime.sqlite"
GRADE = [  # (id, weight ppm, zero_at, one_at)
    ("earn_growth", 200_000, 0.0, 50.0),
    ("earn_surprise", 150_000, 0.0, 20.0),
    ("catalyst_filing", 150_000, 0.0, 30.0),
    ("theme_lead", 150_000, 0.5, 0.1),
    ("smart_money_ud_ratio", 100_000, 1.0, 1.5),
    ("smart_money_net_buy", 100_000, 0.0, 20.0),
    ("news_tone", 150_000, -2.0, 2.0),
]
NEWS_RULE = 2026101901


def lin(x, z, o):
    f = (x - z) / (o - z)
    return min(1.0, max(0.0, f))


def readings(market, col):
    """id -> ('f', f) known, or ('u', cause)."""
    out = {}
    turn, oi, rev = col("eg_turnaround"), col("eg_oi_yoy_pct"), col("eg_rev_yoy_pct")
    if turn == 1.0:
        out["earn_growth"] = ("f", 1.0)
    elif oi is not None:
        f = lin(oi, 0.0, 50.0)
        out["earn_growth"] = ("f", min(f, 0.5) if (rev is not None and rev < 0) else f)
    else:
        out["earn_growth"] = ("u", "EG_UNKNOWN")
    s = col("es_surprise_pct")
    out["earn_surprise"] = ("f", lin(s, 0, 20)) if s is not None else ("u", "ES_UNKNOWN")
    cnt = col("cf_count")
    if cnt == 0.0:
        out["catalyst_filing"] = ("f", 0.0)
    elif cnt is not None and col("cf_severity") is not None and col("cf_age") is not None:
        v = col("cf_severity") * max(5.0 - col("cf_age"), 0.0) / 5.0
        out["catalyst_filing"] = ("f", lin(v, 0, 30))
    else:
        out["catalyst_filing"] = ("u", "CF_UNKNOWN")
    rule = col("ns_tone_rule")
    g, b = col("ns_good_3d"), col("ns_bad_3d")
    if rule == NEWS_RULE and g is not None and b is not None:
        out["news_tone"] = ("f", lin(max(-2.0, min(2.0, g - b)), -2, 2))
    else:
        out["news_tone"] = ("u", "NS_UNKNOWN" if rule is None else "NS_RULE_OTHER" if rule != NEWS_RULE else "NS_COUNTS_UNKNOWN")
    th = col("tl_themes")
    if th == 0.0:
        out["theme_lead"] = ("f", 0.0)
    elif col("tl_top_pct") is not None:
        out["theme_lead"] = ("f", lin(col("tl_top_pct"), 0.5, 0.1))
    else:
        out["theme_lead"] = ("u", "TL_UNKNOWN")
    ud = col("sm_ud_ratio50")
    out["smart_money_ud_ratio"] = ("f", lin(ud, 1.0, 1.5)) if ud is not None else ("u", "SM_UD_UNKNOWN")
    net = col("sm_net20_adv_pct" if market == "KR" else "sm_13f_change_pct")
    out["smart_money_net_buy"] = ("f", lin(net, 0, 20)) if net is not None else ("u", "SM_NET_UNKNOWN")
    return out


def grade(score):
    return "S" if score >= 0.75 else "A" if score >= 0.55 else "B" if score >= 0.35 else "C"


def story_rows(market, ids):
    base = fr"{LAKE}\features\features\market={market}\scope=INSTRUMENT\set=scrin_story\period=2026-10"
    g = open(base + r"\CURRENT").read().strip()
    d = fr"{base}\gen-{g}"
    import pyarrow as pa
    frames = []
    for f in os.listdir(d):
        if f.endswith(".parquet"):
            t = pq.read_table(os.path.join(d, f), columns=["instrument_id", "ts_ns", "feature_id", "value", "value_raw", "value_scale"])
            t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(sorted(ids))))
            frames.append(t.to_pandas())
    df = pd.concat(frames)
    latest = df.groupby("instrument_id").ts_ns.max().rename("last")
    df = df.join(latest, on="instrument_id")
    df = df[df.ts_ns == df["last"]]
    vals = defaultdict(dict)
    for r in df.itertuples(index=False):
        v = r.value
        if pd.isna(v) and not pd.isna(r.value_raw):
            v = r.value_raw / (10 ** (r.value_scale or 0))
        vals[r.instrument_id][r.feature_id.replace("scrin_story__", "")] = None if pd.isna(v) else float(v)
    return vals, latest


def code_map(market):
    base = fr"{LAKE}\analysis\setup_events\market={market}"
    g = open(base + r"\CURRENT").read().strip()
    t = pq.read_table(fr"{base}\gen-{g}\part-0000.parquet", columns=["instrument_id", "source_code"]).to_pandas()
    return dict(zip(t.source_code, t.instrument_id))


con = sqlite3.connect(f"file:{DB}?mode=ro", uri=True)
rows = con.execute("select session, market, symbol, strategy, setup, grade from candidate_day where grade in ('A','B')").fetchall()
cd = pd.DataFrame(rows, columns=["session", "market", "symbol", "strategy", "setup", "grade"])
last_sessions = cd.groupby("market").session.max().to_dict()
for arg in sys.argv[1:]:  # MARKET=YYYY-MM-DD pins a session
    mk, day = arg.split("=")
    last_sessions[mk] = day
print("latest candidate_day sessions:", last_sessions)
for market in ["KR", "US"]:
    day = cd[(cd.market == market) & (cd.session == last_sessions[market])].drop_duplicates(["symbol"])
    cmap = code_map(market)
    ids = {cmap.get(s) for s in day.symbol if cmap.get(s)}
    vals, latest = story_rows(market, ids)
    old, new = Counter(), Counter()
    by_card = defaultdict(Counter)
    items_used = []
    missing_ct = Counter()
    for r in day.itertuples(index=False):
        iid = cmap.get(r.symbol)
        cols = vals.get(iid)
        if cols is None:
            why = "UNMAPPED(code not in setup_events)" if iid is None else "NO_STORY_ROW"
            old[why] += 1
            new[why] += 1
            by_card[r.grade]["UNGRADED"] += 1
            continue
        rd = readings(market, lambda c: cols.get(c))
        known = [(w, rd[i][1]) for i, w, _, _ in GRADE if rd[i][0] == "f"]
        wsum = sum(w for w, _ in known)
        cov = wsum / 1_000_000
        for i, w, _, _ in GRADE:
            if rd[i][0] == "u":
                missing_ct[i] += 1
        if not known:
            old["UNGRADED"] += 1
            new["UNGRADED"] += 1
            by_card[r.grade]["UNGRADED"] += 1
            continue
        score = sum(w * f for w, f in known) / wsum
        gnew = grade(score)
        new[gnew] += 1
        by_card[r.grade][gnew] += 1
        old["UNGRADED(coverage<0.5)" if cov < 0.5 else gnew] += 1
        items_used.append(len(known))
    print(f"\n{market} session {last_sessions[market]}: A/B candidates {len(day)} (card A {sum(day.grade=='A')}, B {sum(day.grade=='B')})")
    print("  old rule (coverage >= 0.5):", dict(old))
    print("  new rule (known items)    :", dict(new))
    print("  by card grade (new rule)  :", {k: dict(v) for k, v in by_card.items()})
    print("  S+A under the new rule    :", new["S"] + new["A"])
    print("  items used (of 7) median  :", pd.Series(items_used).median() if items_used else None, "distribution", dict(Counter(items_used)))
    print("  missing item counts       :", dict(missing_ct))
