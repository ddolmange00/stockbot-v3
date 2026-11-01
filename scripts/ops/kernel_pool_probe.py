"""Kernel pool leak probe (read-only, no admin, nothing installed) — DESK-1101-RUN P3-6.

Why: the kernel nonpaged pool grows while this PC runs (S10) and only a reboot clears it.
`Get-Counter` says how big the pool is, not who fills it. This probe reads, without admin:

- pool tags      NtQuerySystemInformation(SystemPoolTagInformation=22): per tag allocs, frees, bytes
- object types   NtQueryObject(NULL, ObjectTypesInformation=3): live objects vs handles per type
                 (a `File` or `Token` count far above its handle count = kernel-held, leaked objects)
- kernel totals  GetPerformanceInfo (the same numbers as \\Memory\\Pool Nonpaged Bytes)
- stock-* processes  handles, threads, read / other I/O operation counts (psutil)
- process creations  the `Proc` tag's alloc count = processes created, exact; the spawn mode also
                 names parents of the ones that live long enough to be seen (names only, no
                 command lines — they may carry secrets)

Usage (dev venv only, AGENTS.md §5):
  C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\ops\\kernel_pool_probe.py snap
  ...  sample <seconds> <interval_s> <out.jsonl>     one snapshot per interval
  ...  report <out.jsonl>                            rates + per-interval regression on spawns
  ...  spawns <seconds>                              who creates processes

Measured 2026-11-01 (boot 10-30 05:42): `File` objects 1.72 M live vs 11 k handles, ~2.2 leaked
per process created; process creations ~20/s, mostly agent shells (claude/bash/git/conhost).
"""

from __future__ import annotations

import collections
import ctypes
import ctypes.wintypes as wt
import json
import sys
import time

import psutil

M32 = 0xFFFFFFFF
STATUS_INFO_LENGTH_MISMATCH = 0xC0000004
STATUS_BUFFER_TOO_SMALL = 0xC0000023

ntdll = ctypes.WinDLL("ntdll")
psapi = ctypes.WinDLL("psapi")
ntdll.NtQuerySystemInformation.argtypes = [ctypes.c_ulong, ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong)]
ntdll.NtQuerySystemInformation.restype = ctypes.c_long
ntdll.NtQueryObject.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_void_p, ctypes.c_ulong, ctypes.POINTER(ctypes.c_ulong)]
ntdll.NtQueryObject.restype = ctypes.c_long

# Tags worth naming in a report (owner from the driver that carries the tag string, or the
# kernel's own): File = file objects, Proc = process objects, FMfn = filter manager name info,
# IoNm / D2d = kernel name buffers returned to a caller that must free them, Ntfc = NTFS,
# SQSF = storqosflt.sys, Toke / SeTl = tokens, RTLF = Realtek LWF rtf64x64.sys.
WATCH_TAGS = ["Proc", "File", "FMfn", "IoNm", "D2d ", "Ntfc", "SQSF", "Toke", "SeTl", "RTLF", "MmCa", "CcSc"]
WATCH_TYPES = ["File", "Token", "Process", "Thread", "Section", "Event", "EtwRegistration"]


def _query(call, size):
    while True:
        buf = ctypes.create_string_buffer(size)
        ret = ctypes.c_ulong(0)
        status = call(buf, size, ctypes.byref(ret)) & M32
        if status in (STATUS_INFO_LENGTH_MISMATCH, STATUS_BUFFER_TOO_SMALL):
            size = max(size * 2, ret.value + 4096)
            continue
        if status != 0:
            raise OSError(f"NTSTATUS 0x{status:08X}")
        return buf


def pool_tags() -> dict[str, list[int]]:
    """tag -> [paged_allocs, paged_frees, paged_bytes, np_allocs, np_frees, np_bytes] (x64 layout)."""
    raw = _query(lambda b, n, r: ntdll.NtQuerySystemInformation(22, b, n, r), 1 << 20).raw
    count = int.from_bytes(raw[0:4], "little")
    out = {}
    for i in range(count):
        o = 8 + i * 40
        u32 = lambda a: int.from_bytes(raw[o + a:o + a + 4], "little")  # noqa: E731
        u64 = lambda a: int.from_bytes(raw[o + a:o + a + 8], "little")  # noqa: E731
        out[raw[o:o + 4].decode("latin-1")] = [u32(4), u32(8), u64(16), u32(24), u32(28), u64(32)]
    return out


def object_types() -> dict[str, list[int]]:
    """type name -> [objects, handles]."""
    buf = _query(lambda b, n, r: ntdll.NtQueryObject(None, 3, b, n, r), 1 << 16)
    base = ctypes.addressof(buf)
    n = ctypes.c_ulong.from_address(base).value
    p = base + 8
    out = {}
    for _ in range(n):
        length = ctypes.c_ushort.from_address(p).value
        maxlen = ctypes.c_ushort.from_address(p + 2).value
        sptr = ctypes.c_void_p.from_address(p + 8).value
        name = ctypes.wstring_at(sptr, length // 2) if sptr else "?"
        out[name] = [ctypes.c_ulong.from_address(p + 16).value, ctypes.c_ulong.from_address(p + 20).value]
        p = (p + 104 + maxlen + 7) & ~7
    return out


class _PerfInfo(ctypes.Structure):
    _fields_ = [("cb", wt.DWORD), ("CommitTotal", ctypes.c_size_t), ("CommitLimit", ctypes.c_size_t),
                ("CommitPeak", ctypes.c_size_t), ("PhysicalTotal", ctypes.c_size_t),
                ("PhysicalAvailable", ctypes.c_size_t), ("SystemCache", ctypes.c_size_t),
                ("KernelTotal", ctypes.c_size_t), ("KernelPaged", ctypes.c_size_t),
                ("KernelNonpaged", ctypes.c_size_t), ("PageSize", ctypes.c_size_t),
                ("HandleCount", wt.DWORD), ("ProcessCount", wt.DWORD), ("ThreadCount", wt.DWORD)]


def kernel() -> dict[str, float]:
    info = _PerfInfo()
    info.cb = ctypes.sizeof(info)
    if not psapi.GetPerformanceInfo(ctypes.byref(info), info.cb):
        raise OSError("GetPerformanceInfo failed")
    page = info.PageSize
    return {"np_mb": info.KernelNonpaged * page / 2**20, "pp_mb": info.KernelPaged * page / 2**20,
            "commit_gb": info.CommitTotal * page / 2**30, "avail_gb": info.PhysicalAvailable * page / 2**30,
            "handles": info.HandleCount, "procs": info.ProcessCount, "threads": info.ThreadCount}


def stock_processes() -> list[dict]:
    out = []
    for p in psutil.process_iter(["pid", "name"]):
        if not (p.info["name"] or "").lower().startswith("stock"):
            continue
        try:
            with p.oneshot():
                io = p.io_counters()
                out.append({"pid": p.pid, "name": p.info["name"], "handles": p.num_handles(),
                            "threads": p.num_threads(), "rops": io.read_count, "wops": io.write_count,
                            "oops": io.other_count, "rbytes": io.read_bytes})
        except (psutil.NoSuchProcess, psutil.AccessDenied) as error:
            out.append({"pid": p.pid, "name": p.info["name"], "err": type(error).__name__})
    return out


def snapshot() -> dict:
    return {"t": time.time(), "perf": kernel(), "tags": pool_tags(), "types": object_types(),
            "stock": stock_processes()}


def live(tags: dict, tag: str) -> int:
    v = tags.get(tag, [0] * 6)
    return ((v[3] - v[4]) & M32) + ((v[0] - v[1]) & M32)


def cmd_snap() -> None:
    s = snapshot()
    up_h = (s["t"] - psutil.boot_time()) / 3600
    procs = s["tags"]["Proc"][3]
    print(json.dumps({k: round(v, 2) for k, v in s["perf"].items()}), f"uptime_h={up_h:.1f}")
    print(f"processes created since boot (Proc allocs, wraps at 2^32): {procs}")
    for tag, v in sorted(s["tags"].items(), key=lambda kv: -(kv[1][2] + kv[1][5]))[:20]:
        print(f"  {tag!r:8} np {v[5] / 2**20:8.1f} MB  paged {v[2] / 2**20:8.1f} MB  live {live(s['tags'], tag):>9}"
              f"  per process created {live(s['tags'], tag) / max(procs, 1):6.2f}")
    for name in WATCH_TYPES:
        if name in s["types"]:
            objs, handles = s["types"][name]
            print(f"  type {name:16} objects {objs:>9} handles {handles:>9}")
    for p in s["stock"]:
        print(" ", p)


def cmd_sample(seconds: float, interval: float, out: str) -> None:
    end = time.time() + seconds
    with open(out, "a", encoding="utf-8") as f:
        while True:
            s = snapshot()
            f.write(json.dumps(s) + "\n")
            f.flush()
            if time.time() + interval > end:
                return
            time.sleep(max(0.0, interval - (time.time() - s["t"])))


def _ols(x, y):
    n = len(x)
    mx, my = sum(x) / n, sum(y) / n
    sxx = sum((a - mx) ** 2 for a in x)
    sxy = sum((a - mx) * (b - my) for a, b in zip(x, y))
    syy = sum((b - my) ** 2 for b in y)
    if not sxx or not syy:
        return float("nan"), float("nan")
    return sxy / sxx, sxy * sxy / (sxx * syy)


def cmd_report(path: str) -> None:
    rows = [json.loads(line) for line in open(path, encoding="utf-8")]
    iv = []
    for a, b in zip(rows, rows[1:]):
        sa = {p["pid"]: p for p in a["stock"] if "err" not in p}
        sb = {p["pid"]: p for p in b["stock"] if "err" not in p}
        common = sa.keys() & sb.keys()
        d = {"dt": b["t"] - a["t"], "proc": (b["tags"]["Proc"][3] - a["tags"]["Proc"][3]) & M32,
             "opens": (b["tags"]["File"][3] - a["tags"]["File"][3]) & M32,
             "np_mb": b["perf"]["np_mb"] - a["perf"]["np_mb"], "pp_mb": b["perf"]["pp_mb"] - a["perf"]["pp_mb"],
             "stock_other": sum(sb[k]["oops"] - sa[k]["oops"] for k in common)}
        for tag in WATCH_TAGS:
            d[tag] = live(b["tags"], tag) - live(a["tags"], tag)
        iv.append(d)
    span = sum(d["dt"] for d in iv)
    if not iv or span <= 0:
        print("need two snapshots")
        return
    per_h = lambda key: sum(d[key] for d in iv) / span * 3600  # noqa: E731
    print(f"{len(iv)} intervals over {span / 60:.1f} min")
    print(f"nonpaged {per_h('np_mb'):+.1f} MB/h  paged {per_h('pp_mb'):+.1f} MB/h  "
          f"processes created {per_h('proc') / 3600:.1f}/s  file opens {per_h('opens') / 3600:.0f}/s  "
          f"stock other-ops {per_h('stock_other') / 3600:.0f}/s")
    print("live objects per hour, and slope per process created / per stock other-op (R^2):")
    for tag in WATCH_TAGS:
        ys = [d[tag] for d in iv]
        s1, r1 = _ols([d["proc"] for d in iv], ys)
        s2, r2 = _ols([d["stock_other"] for d in iv], ys)
        print(f"  {tag!r:8} {per_h(tag):+10.0f}/h   per spawn {s1:7.3f} (R2 {r1:4.2f})   per stock op {s2:9.6f} (R2 {r2:4.2f})")
    # Raw `File` swings with the file cache (control areas `MmCa`, shared cache maps `CcSc`:
    # 2026-11-01 slope 1.05, R^2 0.98), so its leak shows only with the cache held fixed.
    import numpy as np

    y = np.array([d["File"] for d in iv], float)
    x = np.column_stack([np.ones(len(iv))] + [[d[k] for d in iv] for k in ("MmCa", "CcSc", "proc", "stock_other")])
    beta, *_ = np.linalg.lstsq(x, y, rcond=None)
    fit = 1 - ((y - x @ beta) ** 2).sum() / max(((y - y.mean()) ** 2).sum(), 1e-9)
    print(f"  File ~ MmCa {beta[1]:.2f} + CcSc {beta[2]:.2f} + per spawn {beta[3]:.2f} + per stock op {beta[4]:.5f}"
          f"  (R2 {fit:.2f})")
    first = {(p["name"], p["pid"]): p["handles"] for p in rows[0]["stock"] if "err" not in p}
    last = {(p["name"], p["pid"]): p["handles"] for p in rows[-1]["stock"] if "err" not in p}
    for key in sorted(first.keys() & last.keys()):
        print(f"  handles {key[0]:22} {key[1]:>6}: {first[key]} -> {last[key]}")


def cmd_spawns(seconds: float) -> None:
    t0 = time.time()
    proc0 = pool_tags()["Proc"][3]
    known = {p.pid: (p.info["name"], p.info["ppid"]) for p in psutil.process_iter(["name", "ppid"])}
    seen = set(known)
    pairs = collections.Counter()
    caught = 0
    while time.time() - t0 < seconds:
        new = [pid for pid in psutil.pids() if pid not in seen]
        for pid in new:
            seen.add(pid)
            try:
                proc = psutil.Process(pid)
                name, ppid = proc.name(), proc.ppid()
            except (psutil.NoSuchProcess, psutil.AccessDenied):
                continue
            parent = known.get(ppid, ("?", None))[0]
            known[pid] = (name, ppid)
            pairs[(parent, name)] += 1
            caught += 1
        time.sleep(0.015)
    created = (pool_tags()["Proc"][3] - proc0) & M32
    dt = time.time() - t0
    print(f"{dt:.0f} s: {created} processes created ({created / dt:.1f}/s), {caught} seen long enough to name")
    for (parent, name), n in pairs.most_common(20):
        print(f"  {n:5}  {parent} -> {name}")


if __name__ == "__main__":
    mode = sys.argv[1] if len(sys.argv) > 1 else "snap"
    if mode == "snap":
        cmd_snap()
    elif mode == "sample":
        cmd_sample(float(sys.argv[2]), float(sys.argv[3]), sys.argv[4])
    elif mode == "report":
        cmd_report(sys.argv[2])
    elif mode == "spawns":
        cmd_spawns(float(sys.argv[2]))
    else:
        sys.exit(__doc__)
