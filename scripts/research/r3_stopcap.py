"""R3 stop-width cap, Stage A — docs/research/2026-10-12-stop-cap/PREREGISTRATION.md v1.0 (27d97cd9).

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/r3_stopcap.py [--from YYYYMMDD --to YYYYMMDD]
        [--out DIR] [--floor-gb 0.3]

Reads the S1 events (`data/research/s1-selection/events_KR.parquet`, read only) — the PAIR rows of the non-zone pairs
and their R0V controls — and measures whether READY rows beyond the 8 % planned-stop cap select worse than those inside
it, against the same-day, same-ATR%-decile random (S1's control):

* planned stop `stop_pct = (E - H) / E`, `H = X - 0.5·ATR`, `ATR = atrpct × E` (no tick rounding; prereg §2);
* edge of a row set = per decision day, D(rows) - D(their cells' R0V, weighted by the set's rows per cell), mean over
  days with a month-clustered t (S1 `paired_edge`); Δ = edge(out of cap) - edge(in cap), paired by day;
* Q1 per pair (BH-FDR over the judged pairs, p from the normal approximation of t — about 165 month clusters),
  Q2 stop bands × ATR% bands, Q3 ATR-multiple caps `(E - X)/ATR ≤ k - 0.5`, Q4 the out-of-cap share by pair and year;
  sensitivities: BATR, fired rows only (T2 T3 T5 T6), cushion 0.25 / 1.0 ATR (counts), the 8 % boundary ±0.3 %p left
  out.

`--from/--to` restrict the decision days (the sample test: one year keeps a pair's controls with it — the file is
sorted by instrument, so a row limit would not). The run starts only with `--start-gb` free; a watch thread samples
free memory every 0.5 s and stops the run (exit 9) once it has stayed under `--floor-gb` for over 10 s (PM 97); the
minimum it saw and the peak working set (measured in process) go into the report.
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import math
import os
import sys
import threading
import time
from ctypes import wintypes
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
EVENTS = REPO / "data" / "research" / "s1-selection" / "events_KR.parquet"
OUT = REPO / "data" / "research" / "r3-stopcap"
PREREG = "docs/research/2026-10-12-stop-cap/PREREGISTRATION.md v1.0 (27d97cd9)"

DEV_END, VAL_FROM = 20240930, 20241001
CAP = 0.08
CUSHION = 0.5
CUSHIONS = (0.25, 0.5, 1.0)
BOUNDARY = 0.003
STOP_BANDS = (
    (0.0, 0.08, "<=8%"),
    (0.08, 0.15, "8-15%"),
    (0.15, 0.25, "15-25%"),
    (0.25, math.inf, ">25%"),
)
ATR_BANDS = (
    (0.0, 0.03, "<3%"),
    (0.03, 0.05, "3-5%"),
    (0.05, 0.08, "5-8%"),
    (0.08, math.inf, ">8%"),
)
KS = (1.5, 2.0, 2.5, 3.0, 4.0)
# Rule .5 moved only these pairs' X (33, bdbd8765): Stage B.
ZONE = (
    "B2_FLIP_RETEST:T4",
    "C4_SUPPORT_ZONE:T4",
    "D2_CONFLUENCE_ZONE:T4",
    "D3_DOWNTREND_SUPPORT_LADDER:T4",
)
# Out of discovery since decision c (6987c3d8): in the tables, not in the judged family.
REFERENCE = ("A4_TIGHT_AFTER_MOVE:T2", "E2_FAILED_BREAKDOWN:T3")
FIRED_TIMINGS = ("T2", "T3", "T5", "T6")
MIN_JUDGED_ROWS, MIN_JUDGED_DAYS, MIN_CELL_ROWS = 100, 30, 30
Q_MAX = 0.10
COLUMNS = ["kind", "pair", "decided", "dec", "E", "X", "atrpct", "B10", "BATR", "fired"]
SCORE = {
    "UP": 1.0,
    "DOWN": -1.0,
    "NONE": 0.0,
    "ENDED": -1.0,
}  # S1 stress rule: an ended series counts as DOWN


# ----------------------------------------------------------------------------------------------- memory


class _MemStatus(ctypes.Structure):
    _fields_ = [
        ("dwLength", wintypes.DWORD),
        ("dwMemoryLoad", wintypes.DWORD),
        ("ullTotalPhys", ctypes.c_ulonglong),
        ("ullAvailPhys", ctypes.c_ulonglong),
        ("ullTotalPageFile", ctypes.c_ulonglong),
        ("ullAvailPageFile", ctypes.c_ulonglong),
        ("ullTotalVirtual", ctypes.c_ulonglong),
        ("ullAvailVirtual", ctypes.c_ulonglong),
        ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
    ]


class _ProcMem(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


def free_gb() -> float:
    s = _MemStatus()
    s.dwLength = ctypes.sizeof(_MemStatus)
    ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(s))
    return s.ullAvailPhys / 2**30


def peak_gb() -> float:
    """This process's peak working set (K32GetProcessMemoryInfo; the psapi export is absent on this host)."""
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    k32.GetCurrentProcess.restype = wintypes.HANDLE
    k32.K32GetProcessMemoryInfo.argtypes = [
        wintypes.HANDLE,
        ctypes.POINTER(_ProcMem),
        wintypes.DWORD,
    ]
    k32.K32GetProcessMemoryInfo.restype = wintypes.BOOL
    m = _ProcMem()
    m.cb = ctypes.sizeof(_ProcMem)
    if not k32.K32GetProcessMemoryInfo(k32.GetCurrentProcess(), ctypes.byref(m), m.cb):
        return math.nan
    return m.PeakWorkingSetSize / 2**30


def guard(floor: float, where: str, wait_min: float = 0.0) -> None:
    """Start check: free memory at `floor`, waited for up to `wait_min` minutes (checked every 5 s)."""
    deadline = time.monotonic() + 60 * wait_min
    free = free_gb()
    if free < floor and wait_min > 0:
        log(f"waiting for {floor} GB free (now {free:.2f} GB, up to {wait_min:.0f} min)")
    while free < floor and time.monotonic() < deadline:
        time.sleep(5)
        free = free_gb()
    if free < floor:
        log(f"STOP {where}: free memory {free:.2f} GB below {floor} GB (PM 97)")
        sys.exit(9)


class Watch:
    """Samples free memory every 0.5 s on a daemon thread: keeps the minimum, and stops the process (exit 9) once free
    memory has stayed under `floor` for more than `grace` seconds (PM 97: below 0.3 GB for over 10 s)."""

    def __init__(self, floor: float, grace: float = 10.0) -> None:
        self.floor, self.grace = floor, grace
        self.min_free = free_gb()
        self.min_at = time.strftime("%H:%M:%S")
        self._below_since: float | None = None
        threading.Thread(target=self._run, daemon=True).start()

    def _run(self) -> None:
        while True:
            free = free_gb()
            if free < self.min_free:
                self.min_free, self.min_at = free, time.strftime("%H:%M:%S")
            if free < self.floor:
                self._below_since = self._below_since or time.monotonic()
                if time.monotonic() - self._below_since > self.grace:
                    log(
                        f"STOP: free memory under {self.floor} GB for over {self.grace:.0f} s (now {free:.2f} GB)"
                    )
                    os._exit(9)
            else:
                self._below_since = None
            time.sleep(0.5)


def log(msg: str) -> None:
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


# ----------------------------------------------------------------------------------------------- data


def load(day_from: int | None, day_to: int | None, floor: float) -> pd.DataFrame:
    """PAIR and R0V rows of the non-zone pairs, the prereg's columns only, read batch by batch."""
    # The system allocator, one thread, no pre-buffering: the reader's own buffers set this script's peak (measured:
    # streaming the file alone 0.32 GB with the defaults, 0.26 GB so).
    pa.set_memory_pool(pa.system_memory_pool())
    f = pq.ParquetFile(EVENTS, read_dictionary=["kind", "pair", "B10", "BATR"], pre_buffer=False)
    keep_kind = pa.array(["PAIR", "R0V"])
    zone = pa.array(list(ZONE))
    parts = []
    for batch in f.iter_batches(columns=COLUMNS, batch_size=50_000, use_threads=False):
        t = pa.Table.from_batches([batch])
        mask = pc.and_(
            pc.is_in(t["kind"], value_set=keep_kind), pc.invert(pc.is_in(t["pair"], value_set=zone))
        )
        if day_from is not None:
            mask = pc.and_(mask, pc.greater_equal(t["decided"], day_from))
        if day_to is not None:
            mask = pc.and_(mask, pc.less_equal(t["decided"], day_to))
        t = t.filter(mask)
        if t.num_rows:
            parts.append(t)
    table = (
        pa.concat_tables(parts)
        if parts
        else pa.Table.from_batches([], schema=f.schema_arrow.empty_table().select(COLUMNS).schema)
    )
    df = table.to_pandas(strings_to_categorical=True)
    del table, parts
    pa.default_memory_pool().release_unused()
    for col in ("B10", "BATR"):
        df[col] = df[col].astype(object).map(SCORE).astype("float64")
    df["decided"] = df["decided"].astype("int64")
    df["dec"] = df["dec"].astype(
        "float64"
    )  # stored on the R0V rows only; a PAIR row's cell is assign_cells'
    return df


def assign_cells(pair_rows: pd.DataFrame, ctrl_rows: pd.DataFrame) -> tuple[pd.Series, int]:
    """Each PAIR row's ATR% decile cell, recovered exactly from S1's draw: per (pair, day) S1 drew as many R0V rows
    from a decile as the pair had rows in it (`draw_r0v`), and the decile rises with ATR%. So the day's PAIR rows in
    ATR% order (no ATR% = decile 0, first) take the day's R0V decile labels in ascending order. A day whose counts
    differ (a cell S1 could not draw) is left out — returned as the number of rows dropped."""
    p = pair_rows[["decided", "atrpct"]].assign(key=pair_rows["atrpct"].fillna(-np.inf))
    p = p.sort_values(["decided", "key"], kind="stable")
    p["rank"] = p.groupby("decided").cumcount()
    c = (
        ctrl_rows[["decided", "dec"]]
        .dropna(subset=["dec"])
        .sort_values(["decided", "dec"], kind="stable")
    )
    c = c.assign(rank=c.groupby("decided").cumcount())
    sizes = pd.concat(
        [p.groupby("decided").size(), c.groupby("decided").size()], axis=1, keys=["p", "c"]
    ).fillna(0)
    good = sizes.index[sizes["p"] == sizes["c"]]
    keyed = c.set_index(["decided", "rank"])["dec"]
    ok = p["decided"].isin(good)
    dec = pd.Series(np.nan, index=pair_rows.index)
    idx = pd.MultiIndex.from_frame(p.loc[ok, ["decided", "rank"]])
    dec.loc[p.index[ok]] = keyed.reindex(idx).to_numpy()
    return dec, int((~ok).sum())


def with_stops(pair_rows: pd.DataFrame) -> pd.DataFrame:
    atr = pair_rows["atrpct"] * pair_rows["E"]
    out = pair_rows.assign(atr=atr, gap_atr=(pair_rows["E"] - pair_rows["X"]) / atr)
    for c in CUSHIONS:
        out[f"stop_{c}"] = (pair_rows["E"] - (pair_rows["X"] - c * atr)) / pair_rows["E"]
    out["stop"] = out[f"stop_{CUSHION}"]
    return out


def band_of(values: pd.Series, bands: tuple) -> pd.Series:
    out = pd.Series(pd.NA, index=values.index, dtype="object")
    for lo, hi, name in bands:
        out[(values > lo) & (values <= hi) if lo > 0 else (values <= hi)] = name
    return out


# ----------------------------------------------------------------------------------------------- statistics


def cluster_t(r: np.ndarray, groups: np.ndarray) -> tuple[float, float, int]:
    """Mean and its month-clustered t — scripts/research/l2_report.py `cluster_t`, as S1 uses it."""
    n = len(r)
    if n < 2:
        return (float(r.mean()) if n else math.nan, math.nan, 0)
    mean = r.mean()
    dev = pd.Series(r - mean).groupby(groups).sum().to_numpy()
    g = len(dev)
    if g < 2:
        return (float(mean), math.nan, g)
    se = math.sqrt((dev**2).sum() * g / (g - 1)) / n
    return (float(mean), float(mean / se) if se > 0 else math.nan, g)


def p_two_sided(t: float) -> float:
    return math.erfc(abs(t) / math.sqrt(2)) if math.isfinite(t) else math.nan


def bh(pvals: dict[str, float]) -> dict[str, float]:
    items = sorted((p, k) for k, p in pvals.items() if math.isfinite(p))
    m = len(items)
    q, prev = {}, 1.0
    for rank in range(m, 0, -1):
        p, k = items[rank - 1]
        prev = min(prev, p * m / rank)
        q[k] = prev
    return q


def control_means(ctrl: pd.DataFrame, col: str) -> pd.Series:
    return ctrl.dropna(subset=[col]).groupby(["decided", "dec"])[col].mean()


def day_diffs(rows: pd.DataFrame, cmean: pd.Series, col: str) -> pd.DataFrame:
    """Per decision day: D(rows) - D(control), the control = each row's (day, decile) cell mean, so the cells are
    weighted by the rows of the set in them. Rows whose cell has no control are left out of both sides."""
    r = rows[["decided", "dec", col]].dropna(subset=[col])
    if r.empty or cmean.empty:
        return pd.DataFrame(columns=["d", "n"])
    c = cmean.reindex(pd.MultiIndex.from_frame(r[["decided", "dec"]])).to_numpy()
    r = r.assign(c=c).dropna(subset=["c"])
    if r.empty:
        return pd.DataFrame(columns=["d", "n"])
    g = r.groupby("decided")
    return pd.DataFrame({"d": g[col].mean() - g["c"].mean(), "n": g.size()})


def edge_of(dd: pd.DataFrame) -> dict:
    if len(dd) < 2:
        return {"days": len(dd), "rows": int(dd["n"].sum()) if len(dd) else 0}
    days = dd.index.to_numpy()
    mean, t, g = cluster_t(dd["d"].to_numpy(dtype=float), (days // 100).astype(str))
    years = pd.Series(dd["d"].to_numpy(dtype=float), index=days // 10000).groupby(level=0).mean()
    return {
        "edge": mean,
        "t": t,
        "months": g,
        "days": len(dd),
        "rows": int(dd["n"].sum()),
        "year_pos": float((years > 0).mean()) if len(years) else math.nan,
    }


def delta_of(out_dd: pd.DataFrame, in_dd: pd.DataFrame) -> dict:
    j = pd.concat([out_dd["d"], in_dd["d"]], axis=1, keys=["o", "i"]).dropna()
    res: dict = {"paired_days": len(j)}
    if len(j) >= 2:
        days = j.index.to_numpy()
        mean, t, g = cluster_t((j["o"] - j["i"]).to_numpy(dtype=float), (days // 100).astype(str))
        res.update({"delta": mean, "t": t, "months": g, "p": p_two_sided(t)})
    eo, ei = edge_of(out_dd), edge_of(in_dd)
    if "edge" in eo and "edge" in ei:
        res["unpaired_delta"] = eo["edge"] - ei["edge"]
    return res


def pooled(dds: list[pd.DataFrame]) -> dict:
    """Row-weighted mean over pairs per day, then the day series' edge."""
    parts = [d for d in dds if len(d)]
    if not parts:
        return {"days": 0}
    allp = pd.concat(parts)
    num = (allp["d"] * allp["n"]).groupby(level=0).sum()
    den = allp["n"].groupby(level=0).sum()
    return edge_of(pd.DataFrame({"d": num / den, "n": den}))


# ----------------------------------------------------------------------------------------------- the measurement


def measure(df: pd.DataFrame, floor: float) -> dict:
    pairs = sorted(str(p) for p in df.loc[df["kind"] == "PAIR", "pair"].unique())
    report: dict = {"q1": {}, "q2_pair_bands": {}, "q2_pooled": {}, "q3": {}, "q4": {}, "sens": {}}
    q2_cells: dict[tuple[str, str], list] = {}
    q3_pair: dict = {}
    q3_parts: dict[str, dict[str, list]] = {
        str(k): {"kept": [], "revived": [], "dropped": []} for k in KS
    }
    for name in pairs:
        p_all = with_stops(df[(df["kind"] == "PAIR") & (df["pair"] == name)])
        ctrl_all = df[(df["kind"] == "R0V") & (df["pair"] == name)]
        cells, unmatched = assign_cells(p_all, ctrl_all)
        p_all = p_all.assign(dec=cells)
        timing = name.rsplit(":", 1)[-1]
        # Q4: out-of-cap share by year (all rows, outcome or not).
        year = p_all["decided"] // 10000
        report["q4"][name] = {
            str(int(y)): {
                "rows": len(g),
                "out_share": float((g["stop"] > CAP).mean()),
                **{
                    f"out_share_c{c}": float((g[f"stop_{c}"] > CAP).mean())
                    for c in CUSHIONS
                    if c != CUSHION
                },
            }
            for y, g in p_all.groupby(year)
        }
        entry: dict = {
            "reference_only": name in REFERENCE,
            "rows": len(p_all),
            "cell_unmatched_rows": unmatched,
        }
        for span, sel in (
            ("dev", p_all["decided"] <= DEV_END),
            ("val", p_all["decided"] >= VAL_FROM),
        ):
            p = p_all[sel]
            ctrl = ctrl_all[
                (ctrl_all["decided"] <= DEV_END)
                if span == "dev"
                else (ctrl_all["decided"] >= VAL_FROM)
            ]
            for col in ("B10", "BATR"):
                cm = control_means(ctrl, col)
                dd_in = day_diffs(p[p["stop"] <= CAP], cm, col)
                dd_out = day_diffs(p[p["stop"] > CAP], cm, col)
                block = {
                    "in": edge_of(dd_in),
                    "out": edge_of(dd_out),
                    "delta": delta_of(dd_out, dd_in),
                }
                if span == "dev" and col == "B10":
                    far = (p["stop"] - CAP).abs() > BOUNDARY
                    block["boundary_out"] = delta_of(
                        day_diffs(p[far & (p["stop"] > CAP)], cm, col),
                        day_diffs(p[far & (p["stop"] <= CAP)], cm, col),
                    )
                    if timing in FIRED_TIMINGS:
                        fired = p["fired"].eq(True)
                        block["fired_only"] = delta_of(
                            day_diffs(p[fired & (p["stop"] > CAP)], cm, col),
                            day_diffs(p[fired & (p["stop"] <= CAP)], cm, col),
                        )
                    # Q2: stop bands per pair, and the pooled stop × ATR% cells.
                    sb, ab = band_of(p["stop"], STOP_BANDS), band_of(p["atrpct"], ATR_BANDS)
                    report["q2_pair_bands"][name] = {}
                    for _, _, b in STOP_BANDS:
                        sub = p[sb == b]
                        e = (
                            edge_of(day_diffs(sub, cm, col))
                            if len(sub) >= MIN_CELL_ROWS
                            else {"rows": len(sub)}
                        )
                        report["q2_pair_bands"][name][b] = e
                        for _, _, a in ATR_BANDS:
                            cell = sub[ab[sub.index] == a]
                            if len(cell) and name not in REFERENCE:
                                q2_cells.setdefault((b, a), []).append(day_diffs(cell, cm, col))
                    # Q3: ATR-multiple caps.
                    if name not in REFERENCE:
                        s8 = p["stop"] <= CAP
                        n_years = max(1, int((p["decided"] // 10000).nunique()))
                        for k in KS:
                            sk = p["gap_atr"] <= (k - CUSHION)
                            for part, m in (
                                ("kept", sk),
                                ("revived", sk & ~s8),
                                ("dropped", s8 & ~sk),
                            ):
                                dd = day_diffs(p[m], cm, col)
                                q3_parts[str(k)][part].append(dd.assign(pair=name))
                                # prereg §3 Q3: per pair, rows per DEV year and their edge
                                q3_pair.setdefault(str(k), {}).setdefault(part, {})[name] = {
                                    **edge_of(dd),
                                    "rows_all": int(m.sum()),
                                    "rows_per_year": round(float(m.sum()) / n_years, 1),
                                }
                entry[f"{span}_{col}"] = block
        report["q1"][name] = entry
    # BH over the judged pairs (DEV B10 Δ, both sides with enough rows and days).
    judged = {}
    for name, e in report["q1"].items():
        b = e.get("dev_B10", {})
        ok = (
            not e["reference_only"]
            and b.get("in", {}).get("rows", 0) >= MIN_JUDGED_ROWS
            and b.get("out", {}).get("rows", 0) >= MIN_JUDGED_ROWS
            and b.get("in", {}).get("days", 0) >= MIN_JUDGED_DAYS
            and b.get("out", {}).get("days", 0) >= MIN_JUDGED_DAYS
        )
        e["judged"] = ok
        if ok and math.isfinite(b["delta"].get("p", math.nan)):
            judged[name] = b["delta"]["p"]
    qs = bh(judged)
    for name, e in report["q1"].items():
        b = e.get("dev_B10", {})
        q = qs.get(name)
        e["q"] = q
        verdict = "NOT_JUDGED"
        if e["judged"]:
            d, vd = (
                b["delta"].get("delta", math.nan),
                e.get("val_B10", {}).get("delta", {}).get("delta", math.nan),
            )
            val_days = e.get("val_B10", {}).get("delta", {}).get("paired_days", 0)
            same = (not math.isfinite(vd)) or val_days < 30 or (np.sign(vd) == np.sign(d))
            if q is not None and q <= Q_MAX and same and math.isfinite(d):
                verdict = "OUT_SELECTS_WORSE" if d < 0 else "OUT_SELECTS_BETTER"
            else:
                verdict = "NOT_DISTINGUISHED"
        e["verdict"] = verdict
    report["q3_pair"] = q3_pair
    report["q2_pooled"] = {f"{b}|{a}": pooled(v) for (b, a), v in sorted(q2_cells.items())}
    for k, parts in q3_parts.items():
        report["q3"][k] = {}
        for part, dds in parts.items():
            rows = sum(int(d["n"].sum()) for d in dds if len(d))
            report["q3"][k][part] = {
                "pooled": pooled([d.drop(columns="pair") for d in dds]),
                "rows": rows,
                "by_pair_rows": {str(d["pair"].iloc[0]): int(d["n"].sum()) for d in dds if len(d)},
            }
    return report


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def main() -> None:
    ap = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    ap.add_argument("--from", dest="day_from", type=int, default=None)
    ap.add_argument("--to", dest="day_to", type=int, default=None)
    ap.add_argument("--out", type=Path, default=OUT / "report")
    ap.add_argument("--floor-gb", type=float, default=0.3)
    ap.add_argument("--start-gb", type=float, default=0.3, help="free memory needed to start")
    ap.add_argument("--wait-min", type=float, default=0.0, help="wait this long for --start-gb")
    a = ap.parse_args()
    t0 = time.time()
    guard(a.start_gb, "start", a.wait_min)
    watch = Watch(a.floor_gb)
    log(
        f"free {free_gb():.2f} GB; reading {EVENTS.name} (decided {a.day_from or '-'}..{a.day_to or '-'})"
    )
    df = load(a.day_from, a.day_to, a.floor_gb)
    log(
        f"rows {len(df):,} (PAIR {int((df['kind'] == 'PAIR').sum()):,}, R0V {int((df['kind'] == 'R0V').sum()):,}); "
        f"peak {peak_gb():.2f} GB, free {free_gb():.2f} GB"
    )
    report = measure(df, a.floor_gb)
    report["meta"] = {
        "prereg": PREREG,
        "events": str(EVENTS.relative_to(REPO)),
        "events_sha256": sha256(EVENTS),
        "script_sha256": sha256(Path(__file__)),
        "decided_from": a.day_from,
        "decided_to": a.day_to,
        "rows": len(df),
        "peak_working_set_gb": round(peak_gb(), 3),
        "min_free_gb": round(watch.min_free, 3),
        "min_free_at": watch.min_at,
        "seconds": round(time.time() - t0, 1),
        "definition": "stop_pct = (E - (X - 0.5*ATR))/E, ATR = atrpct*E, no tick rounding; cap 0.08",
        "p_values": "normal approximation of the month-clustered t (two-sided)",
    }
    a.out.mkdir(parents=True, exist_ok=True)
    (a.out / "r3_stage_a.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=1, default=float) + "\n", encoding="utf-8"
    )
    log(
        f"wrote {a.out / 'r3_stage_a.json'}; peak {report['meta']['peak_working_set_gb']} GB, "
        f"{report['meta']['seconds']} s"
    )
    for name, e in sorted(report["q1"].items()):
        b = e.get("dev_B10", {})
        d = b.get("delta", {})
        print(
            f"  {name:<32} in {b.get('in', {}).get('rows', 0):>6} out {b.get('out', {}).get('rows', 0):>6} "
            f"delta {d.get('delta', float('nan')):+.3f} t {d.get('t', float('nan')):+.1f} {e['verdict']}"
        )


if __name__ == "__main__":
    main()
