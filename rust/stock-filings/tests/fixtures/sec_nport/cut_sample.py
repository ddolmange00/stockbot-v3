"""Cut a small N-PORT parity fixture from a real quarter zip (read-only on the source).

Picks: ~30 resolvable series with 30..400 holdings, two series with an amended (NPORT-P/A) and an
original filing for one report date (the winner rule), and one series whose class tickers are not
resolved (its holdings still feed the aggregates). Writes the five tables the provider reads,
filtered, under their original member names; the series' slice of company_tickers_mf.json; and a
deterministic resolver map (fund class ticker -> fund id, holding ticker -> instrument id, about
three in four holding tickers resolved; ids of the canonical shape `US-#########`, as the symbol
master mints them — see `canonical_ids.py`).

    python -X utf8 cut_sample.py <2026q3_nport.zip> <company_tickers_mf.json> <out dir>

(2026-10-15: SEC's 2026q3 zip, 462,371,568 bytes, and company_tickers_mf.json of the same day.)
"""
import csv
import hashlib
import io
import json
import sys
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

src_zip, mf_json, out_dir = Path(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
out_dir.mkdir(parents=True, exist_ok=True)
csv.field_size_limit(10**9)


def member(z, name):
    return next(n for n in z.namelist() if n.lower().rsplit("/", 1)[-1] == name)


def rows(z, name):
    with z.open(member(z, name)) as raw:
        text = io.TextIOWrapper(raw, encoding="utf-8", errors="replace", newline="")
        reader = csv.reader(text, delimiter="\t", quoting=csv.QUOTE_NONE)
        header = next(reader)
        yield [h.strip().lower() for h in header]
        yield from reader


mf = json.loads(mf_json.read_text(encoding="utf-8"))
series_at, symbol_at = mf["fields"].index("seriesId"), mf["fields"].index("symbol")
mf_series = defaultdict(list)
for r in mf["data"]:
    if len(r) > max(series_at, symbol_at) and r[series_at] and r[symbol_at]:
        mf_series[str(r[series_at]).strip()].append(r)

z = zipfile.ZipFile(src_zip)
it = rows(z, "submission.tsv")
head = next(it)
acc_i, sub_i, rep_i = head.index("accession_number"), head.index("sub_type"), head.index("report_date")
subs = {r[acc_i]: (r[sub_i], r[rep_i]) for r in it if len(r) > rep_i}
it = rows(z, "fund_reported_info.tsv")
head = next(it)
acc_i, ser_i = head.index("accession_number"), head.index("series_id")
acc_series = {r[acc_i]: r[ser_i] for r in it if len(r) > ser_i}
it = rows(z, "fund_reported_holding.tsv")
head = next(it)
acc_i = head.index("accession_number")
counts = Counter(r[acc_i] for r in it if r)
print("submissions", len(subs), "holding rows", sum(counts.values()))

by_series_date = defaultdict(list)
for acc, series in acc_series.items():
    if acc in subs and series:
        by_series_date[(series, subs[acc][1])].append(acc)
amended = sorted(
    (series, accs) for (series, _), accs in by_series_date.items()
    if len(accs) > 1 and any(subs[a][0].upper().endswith("/A") for a in accs)
    and all(5 <= counts.get(a, 0) <= 400 for a in accs) and series in mf_series
)[:2]
singles = sorted(
    series for (series, _), accs in by_series_date.items()
    if len(accs) == 1 and 30 <= counts.get(accs[0], 0) <= 400 and series in mf_series
)
step = max(1, len(singles) // 30)
chosen_series = set(singles[::step][:30]) | {s for s, _ in amended}
unresolved_series = next(
    s for (s, _), accs in sorted(by_series_date.items())
    if len(accs) == 1 and 30 <= counts.get(accs[0], 0) <= 200 and s not in chosen_series
)
chosen_series.add(unresolved_series)
chosen_accs = {acc for acc, s in acc_series.items() if s in chosen_series}
print("series", len(chosen_series), "amended", [s for s, _ in amended], "unresolved", unresolved_series,
      "accessions", len(chosen_accs))

sample = out_dir / "2026q3_sample_nport.zip"
holding_ids = set()
with zipfile.ZipFile(sample, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as out:
    for name in ("submission.tsv", "registrant.tsv", "fund_reported_info.tsv", "fund_reported_holding.tsv"):
        buf = io.StringIO()
        w = csv.writer(buf, delimiter="\t", quoting=csv.QUOTE_NONE, lineterminator="\n", escapechar=None)
        with z.open(member(z, name)) as raw:
            text = io.TextIOWrapper(raw, encoding="utf-8", errors="replace", newline="")
            reader = csv.reader(text, delimiter="\t", quoting=csv.QUOTE_NONE)
            header = next(reader)
            w.writerow(header)
            a = [h.strip().lower() for h in header].index("accession_number")
            hid = [h.strip().lower() for h in header].index("holding_id") if name == "fund_reported_holding.tsv" else None
            for r in reader:
                if len(r) > a and r[a] in chosen_accs:
                    w.writerow(r)
                    if hid is not None:
                        holding_ids.add(r[hid])
        out.writestr(member(z, name), buf.getvalue())
    buf = io.StringIO()
    w = csv.writer(buf, delimiter="\t", quoting=csv.QUOTE_NONE, lineterminator="\n", escapechar=None)
    with z.open(member(z, "identifiers.tsv")) as raw:
        text = io.TextIOWrapper(raw, encoding="utf-8", errors="replace", newline="")
        reader = csv.reader(text, delimiter="\t", quoting=csv.QUOTE_NONE)
        header = next(reader)
        w.writerow(header)
        h = [x.strip().lower() for x in header].index("holding_id")
        tickers = set()
        t_i = [x.strip().lower() for x in header].index("identifier_ticker")
        for r in reader:
            if len(r) > h and r[h] in holding_ids:
                w.writerow(r)
                if len(r) > t_i and r[t_i].strip():
                    tickers.add(r[t_i].strip().upper())
    out.writestr(member(z, "identifiers.tsv"), buf.getvalue())

mf_slice = {"fields": mf["fields"], "data": [r for s in sorted(chosen_series) for r in mf_series.get(s, [])]}
(out_dir / "company_tickers_mf.json").write_text(json.dumps(mf_slice, ensure_ascii=False, indent=1), encoding="utf-8")

funds = {}
for s in sorted(chosen_series - {unresolved_series}):
    for r in mf_series[s]:
        t = str(r[symbol_at]).strip().upper()
        funds[t] = f"US-FUND-{t}"
held = {t: f"US-{t}" for t in sorted(tickers) if int(hashlib.sha256(t.encode()).hexdigest(), 16) % 4 != 0}
# The labels above name the choice; the ids written are of the canonical shape the lake requires
# (`^US-[0-9]{9}$`, what the symbol master mints), numbered in the labels' sorted order
# (`canonical_ids.canonical_map`: the rewrite the 2026-10-18 fixture went through).
ids = {old: f"US-{900_000_001 + i:09d}" for i, old in enumerate(sorted(set(funds.values()) | set(held.values())))}
funds = {t: ids[label] for t, label in funds.items()}
held = {t: ids[label] for t, label in held.items()}
(out_dir / "resolver.json").write_text(json.dumps({"funds": funds, "holdings": held}, indent=1), encoding="utf-8")
print("sample", sample.stat().st_size, "bytes; holdings", len(holding_ids), "tickers", len(tickers),
      "resolved", len(held), "fund tickers", len(funds))
