"""S1 — 검색식 선정층 감사 + 지지선 붕괴 코호트 (사전등록 `docs/research/2026-10-12-selection-audit/PREREGISTRATION.md` v1.1).

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\s1_selection.py build  [--limit N]
    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\s1_selection.py report

* build — E1′ 후보(c2 산출, 읽기 전용)의 카탈로그 33쌍 행·c2 R0 행에 더해 변동성 짝 대조 R0v 를 뽑고, 행마다 첫 도달 결과(B10·B5·B20·
  BATR·MFE5, T+1 시가 기준 + T 종가 민감도)와 T 종가까지의 특징 F01~F23 을, 지정가·반전 쌍 행마다 붕괴 코호트 결과(K20·K15·K30)를
  계산해 `data/research/s1-selection/events_KR.parquet` 에 쓴다. 가격 = E1′ 과 같은 조정 뷰(`stockcore.bars_view_panel`), 200종목 묶음.
* report — 사전등록 §2·§3·§4·§9 의 표와 판정을 `report/` 에 쓴다.

실 `data/` 의 원본·원장은 쓰지 않는다(산출 폴더만). 결과를 보고 상수를 바꾸지 않는다 — 상수는 사전등록 그대로다.
"""
from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

_spec = importlib.util.spec_from_file_location("e2_report", HERE / "e2_report.py")
e2 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(e2)
l2 = e2.l2

CANDIDATES = REPO / "data" / "research" / "l2-e1p" / "candidates_KR.parquet"
CANDIDATES_SHA_PREFIX = "350b2a850afcbd44"
SUMMARY = CANDIDATES.with_suffix(".summary.json")
OUT = REPO / "data" / "research" / "s1-selection"
PANEL_BATCH = 200
DEV_END = 20240930
VAL_FROM = 20241001
SEED = 20261012

# §2 장벽: (이름, 위 배수, H) — 로그 대칭(아래 = P0 / 위 배수). BATR 은 ATR 배수, MFE5 는 위만.
LOG_BARRIERS = (("B10", 1.10, 20), ("B5", 1.05, 5), ("B20", 1.20, 60))
BATR_K, BATR_H = 2.0, 20
MFE_UP, MFE_H = 1.05, 20
# §3 붕괴: (이름, 붕괴 배수, 유지 배수, H)
COLLAPSE = (("K20", 0.80, 1.10, 40), ("K15", 0.85, 1.10, 20), ("K30", 0.70, 1.15, 60))
TOUCH_WINDOW = 5
X_STOP_UP, X_STOP_DN, X_STOP_H = 1.05, 0.90, 10
ZONE_PAIRS = ("B1_PIVOT_RETEST:T4", "B2_FLIP_RETEST:T4", "C4_SUPPORT_ZONE:T4", "D1_BOX_BOTTOM:T4",
              "D2_CONFLUENCE_ZONE:T4", "D3_DOWNTREND_SUPPORT_LADDER:T4")
MA_PAIRS = ("C2_EMA10_PULLBACK:T4", "C2_EMA21_PULLBACK:T4", "C3_SMA50_FIRST_TOUCH:T4", "C6_SURGE_PULLBACK:T4",
            "F2_POST_GAP_PULLBACK:T4")
REVERSAL_PAIRS = ("E1_SPRING:T3", "E2_FAILED_BREAKDOWN:T3", "E3_CRR_RECLAIM:T3", "E3_CRR_RECLAIM:T6",
                  "E4_RSI2_OVERSOLD:T6")
COHORT = {**{p: "Z" for p in ZONE_PAIRS}, **{p: "M" for p in MA_PAIRS}, **{p: "R" for p in REVERSAL_PAIRS}}
MIN_PRICE, MIN_TURNOVER = 1000.0, 1.0e9

# 결과 코드
UP, DOWN, NONE, ENDED, CUT, OPEN, NOBAR = "UP", "DOWN", "NONE", "ENDED", "CUT", "OPEN", "NOBAR"
COLLAPSED, HELD = "COLLAPSE", "HOLD"


def peak_ws_gb() -> float:
    """이 프로세스의 최대 working set(GB) — 리드 97 요청(10-12)."""
    import psutil
    mi = psutil.Process().memory_info()
    return round(getattr(mi, "peak_wset", mi.rss) / 2**30, 3)


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {peak_ws_gb():.2f} GB] {msg}", flush=True)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


# ---------------------------------------------------------------- 가격 패널

class Lane:
    """한 종목의 조정 일봉(전부 세션 순서) + T 시점 특징 열."""

    __slots__ = ("days", "o", "h", "l", "c", "v", "tv", "seg", "feat")

    def __init__(self, b: dict):
        self.days = np.asarray([int(d) for d in b["days"]], dtype=np.int32)
        self.o = np.asarray(b["open"], dtype=np.float64)
        self.h = np.asarray(b["high"], dtype=np.float64)
        self.l = np.asarray(b["low"], dtype=np.float64)
        self.c = np.asarray(b["close"], dtype=np.float64)
        self.v = np.asarray([0.0 if x is None else x for x in b["volume"]], dtype=np.float64)
        tv = np.asarray([np.nan if x is None else x for x in b["turnover"]], dtype=np.float64)
        self.tv = np.where(np.isnan(tv), self.c * self.v, tv)  # 거래대금 결측 = 종가 x 거래량(afs.read_panel 과 같음)
        cut_days = {int(d) for d in (b.get("cuts") or [])}
        self.seg = np.cumsum([1 if d in cut_days else 0 for d in self.days]).astype(np.int32)
        self.feat: dict[str, np.ndarray] = {}


def bars_since_cut(seg: np.ndarray) -> np.ndarray:
    """그 봉이 세그먼트 안에서 몇 번째인지(0부터) — 창 길이 검사용."""
    out = np.zeros(len(seg), dtype=np.int32)
    for i in range(1, len(seg)):
        out[i] = out[i - 1] + 1 if seg[i] == seg[i - 1] else 0
    return out


def lag(x: np.ndarray, k: int) -> np.ndarray:
    """k 봉 전 값(앞 k 칸 = NaN). 길이가 k 이하인 lane 도 같은 길이로."""
    out = np.full(len(x), np.nan)
    if len(x) > k:
        out[k:] = x[:-k]
    return out


def rolling(x: np.ndarray, w: int, fn: str) -> np.ndarray:
    s = pd.Series(x)
    r = s.rolling(w, min_periods=w)
    return getattr(r, fn)().to_numpy()


def lane_features(ln: Lane) -> None:
    """F01~F16·F22 와 대조 짝용 ATR%·수익률 — 전부 그 봉 종가까지(세그먼트 안에 창이 다 있을 때만)."""
    c, h, lo, v, tv = ln.c, ln.h, ln.l, ln.v, ln.tv
    age = bars_since_cut(ln.seg)

    def need(x: np.ndarray, w: int) -> np.ndarray:
        return np.where(age >= w - 1, x, np.nan)

    prev = np.r_[np.nan, c[:-1]]
    prev = np.where(age >= 1, prev, np.nan)
    tr = np.nanmax(np.vstack([h - lo, np.abs(h - prev), np.abs(lo - prev)]), axis=0)
    atr = np.full(len(c), np.nan)
    if len(c) >= 15:  # Wilder ATR14
        a = np.nanmean(tr[1:15])
        atr[14] = a
        for i in range(15, len(c)):
            a = (a * 13 + tr[i]) / 14
            atr[i] = a
    atr = need(atr, 15)
    sma50, sma150, sma200 = (need(rolling(c, w, "mean"), w) for w in (50, 150, 200))
    sma200_22 = lag(sma200, 22)
    sma150_20 = lag(sma150, 20)
    hi252 = need(rolling(c, 252, "max"), 252)
    hi756 = need(rolling(c, 756, "max"), 756)
    ret = {k: need(c / lag(c, k) - 1, k + 1) for k in (20, 126, 252)}
    t20 = need(rolling(tv, 20, "mean"), 20)
    t120 = need(rolling(tv, 120, "mean"), 120)
    down = np.where(c < prev, v, 0.0)
    dshare = need(rolling(down, 20, "sum") / np.where(rolling(v, 20, "sum") > 0, rolling(v, 20, "sum"), np.nan), 21)
    lr = np.log(c / prev)
    rv60 = need(rolling(lr, 60, "std") * math.sqrt(252), 61)
    # F16 신고가 이후 경과: 252봉 창 안 최고 종가 위치에서 지금까지
    since = np.full(len(c), np.nan)
    if len(c) >= 252:
        idx = pd.Series(c).rolling(252, min_periods=252).apply(lambda w: 251 - int(np.argmax(w)), raw=True).to_numpy()
        since = need(idx, 252)
    # F07 낮아지는 고점 수: 좌우 2봉 프랙탈 스윙 고점(확정 = 그 뒤 2봉 닫힘), 최근 120봉 안, 끝에서부터 연속 하락 개수
    piv = [i for i in range(2, len(c) - 2)
           if h[i] > h[i - 1] and h[i] > h[i - 2] and h[i] >= h[i + 1] and h[i] >= h[i + 2]]
    lower = np.full(len(c), np.nan)
    j0 = 0
    for t in range(len(c)):
        if age[t] < 120:
            continue
        conf = [p for p in piv[j0:] if p <= t - 2 and p >= t - 120]
        while j0 < len(piv) and piv[j0] < t - 120:
            j0 += 1
        n = 0
        for a_, b_ in zip(conf[::-1][:-1], conf[::-1][1:], strict=False):
            if h[a_] < h[b_]:
                n += 1
            else:
                break
        lower[t] = n
    ln.feat = {
        "atr": atr, "atrpct": atr / c,
        "F01": c / sma200 - 1, "F02": sma200 / sma200_22 - 1, "F03": sma50 / sma200 - 1,
        "F04": np.where(np.isnan(sma150) | np.isnan(sma150_20), np.nan, ((c < sma150) & (sma150 < sma150_20)).astype(float)),
        "F05": c / hi252 - 1, "F06": c / hi756 - 1, "F07": lower,
        "ret126": ret[126], "ret252": ret[252], "F10": ret[20],
        "F11": t20 / t120, "F12": dshare, "F13": rv60, "F14": atr / c, "F16": since,
        "turn20": t20, "F22": np.log(t20),
    }


def iter_lanes(ids: list[str]):
    """200종목 묶음으로 읽어 특징을 붙인 Lane 을 하나씩 낸다(전 종목을 한꺼번에 들고 있지 않는다 — 메모리)."""
    known = KNOWN_AT_NS
    end = str(pd.Timestamp.today().date())
    for at in range(0, len(ids), PANEL_BATCH):
        part = ids[at: at + PANEL_BATCH]
        panel = afs.stockcore.bars_view_panel(str(afs.LAKE), "KR", afs.START["KR"], end, known_at_ns=known, symbols=part)
        bars = panel["bars"]
        del panel
        for sym in part:
            b = bars.pop(sym, None)
            if not b or not b["days"]:
                continue
            ln = Lane(b)
            lane_features(ln)
            yield sym, ln
        log(f"  lanes {min(at + PANEL_BATCH, len(ids))}/{len(ids)}")


KNOWN_AT_NS = time.time_ns()  # 두 번 읽기가 같은 as-of 를 보게 한 번만 정한다


# ---------------------------------------------------------------- 횡단면(모집단·RS·ATR 분위)

XS_KEYS = ("c", "turn20", "atrpct", "ret126", "ret252")


XS_CHUNK = 300  # 결정일 묶음 — 순위·분위를 묶음마다 계산해 float64 임시 행렬을 전체 크기로 만들지 않는다(메모리)


def cross_section(series: dict[str, dict[str, pd.Series]]) -> dict[str, pd.DataFrame]:
    """(결정일 x 종목) 행렬: 모집단 여부, ATR% (모집단 안 분위 1~10, 모든 종목 값), 분위 경계, RS126·RS252 백분위(모집단 안)."""
    def frame(key: str, like: pd.DataFrame | None = None) -> pd.DataFrame:
        f = pd.DataFrame(series[key]).sort_index()
        series[key] = {}
        if like is not None:
            f = f.reindex(index=like.index, columns=like.columns)
        return f.astype(np.float32)

    close = frame("c")
    turn = frame("turn20", close)
    pop = (close >= MIN_PRICE) & (turn >= MIN_TURNOVER)
    del close, turn
    n, m = pop.shape
    pop_np = pop.to_numpy()

    def ranked(values: pd.DataFrame) -> np.ndarray:
        out = np.full((n, m), np.nan, dtype=np.float32)
        v = values.to_numpy()
        for i in range(0, n, XS_CHUNK):
            sub = pd.DataFrame(np.where(pop_np[i:i + XS_CHUNK], v[i:i + XS_CHUNK], np.nan))
            out[i:i + XS_CHUNK] = sub.rank(axis=1, pct=True).to_numpy(dtype=np.float32)
        return out

    atrp = frame("atrpct", pop)
    rk = ranked(atrp)
    decile = pd.DataFrame(np.clip(np.ceil(rk * 10), 1, 10), index=pop.index, columns=pop.columns)
    del rk
    q = np.full((n, 9), np.nan)
    v = atrp.to_numpy()
    for i in range(0, n, XS_CHUNK):
        blk = np.where(pop_np[i:i + XS_CHUNK], v[i:i + XS_CHUNK], np.nan).astype(np.float64)
        ok = np.isfinite(blk).any(axis=1)
        if ok.any():
            q[i:i + XS_CHUNK][ok] = np.nanquantile(blk[ok], np.linspace(0.1, 0.9, 9), axis=1).T
    edges = pd.DataFrame(q, index=pop.index)
    rs126 = pd.DataFrame(ranked(frame("ret126", pop)), index=pop.index, columns=pop.columns)
    rs252 = pd.DataFrame(ranked(frame("ret252", pop)), index=pop.index, columns=pop.columns)
    return {"pop": pop, "decile": decile, "edges": edges, "atrp": atrp, "rs126": rs126, "rs252": rs252}


# ---------------------------------------------------------------- 대조 R0v

def draw_r0v(pairs: pd.DataFrame, xs: dict[str, pd.DataFrame]) -> pd.DataFrame:
    """쌍 후보의 (결정일, ATR% 분위) 칸마다 같은 수를 그날 그 분위 모집단에서 비복원 추출(모자라면 복원 — R0V_SHORT).

    후보의 분위 = 그날 모집단 ATR% 10분위 경계에 후보 자신의 ATR% 를 넣은 칸(후보가 모집단 밖이어도). ATR 결측 = 분위 0(그날 모집단 전체)."""
    pop, decile, edges, atrp = xs["pop"], xs["decile"], xs["edges"], xs["atrp"]
    rows = []
    cols = np.asarray(pop.columns)
    col_ix = {c: i for i, c in enumerate(cols)}
    pop_np, dec_np, atr_np = pop.to_numpy(), decile.to_numpy(), atrp.to_numpy()
    day_row = {int(d): i for i, d in enumerate(pop.index)}
    edge_np = edges.to_numpy()
    cache: dict[tuple[int, int], np.ndarray] = {}

    def _members(i: int, dec: int) -> np.ndarray:
        key = (i, dec)
        if key not in cache:
            m = pop_np[i]
            if dec > 0:
                m = m & (dec_np[i] == dec)
            cache[key] = cols[m]
        return cache[key]

    for pair, g in pairs.groupby("source", sort=True, observed=True):
        pair = str(pair)
        rng = np.random.Generator(np.random.PCG64([SEED, sum(ord(ch) for ch in pair)]))
        ri = np.asarray([day_row.get(int(d), -1) for d in g["decided"]])
        ci = np.asarray([col_ix.get(str(x), -1) for x in g["instrument"]])
        a = np.where((ri >= 0) & (ci >= 0), atr_np[np.maximum(ri, 0), np.maximum(ci, 0)], np.nan)
        dec = np.zeros(len(g), dtype=np.int64)
        for k in np.flatnonzero(np.isfinite(a) & (ri >= 0)):
            e = edge_np[ri[k]]
            if np.isfinite(e).all():
                dec[k] = int(np.searchsorted(e, a[k], side="right")) + 1
        g = g.assign(dec=dec, _ri=ri)
        for (day, d_), cell in g.groupby(["decided", "dec"], sort=True):
            i = int(cell["_ri"].iloc[0])
            if i < 0:
                continue
            members = _members(i, int(d_))
            if len(members) == 0:
                continue
            short = len(members) < len(cell)
            pick = rng.choice(members, size=len(cell), replace=short)
            rows.extend((f"R0V_{pair}", inst, int(day), bool(short), int(d_)) for inst in pick)
    return pd.DataFrame(rows, columns=["source", "instrument", "decided", "r0v_short", "dec"])


# ---------------------------------------------------------------- 결과 (종목 단위 벡터)

def _end_or_cut(ln: Lane, idx_first_bad: np.ndarray, last_day: int) -> np.ndarray:
    """창이 끊긴 첫 칸이 데이터 끝이면 ENDED(lane 이 시장보다 먼저 끝남)/OPEN(최근 행), 아니면 CUT."""
    n = len(ln.days)
    end_state = ENDED if ln.days[-1] < last_day else OPEN
    return np.where(idx_first_bad >= n, end_state, CUT)


def _window(ln: Lane, ts: np.ndarray, start_off: int, H: int):
    n = len(ln.days)
    idx = ts[:, None] + start_off + np.arange(H)[None, :]
    valid = idx < n
    idxc = np.minimum(idx, n - 1)
    ok = valid & (ln.seg[idxc] == ln.seg[ts][:, None])
    return idx, idxc, ok


def first_passage_vec(ln: Lane, ts: np.ndarray, up: np.ndarray, dn: np.ndarray, H: int, gap_first: bool,
                      last_day: int) -> tuple[np.ndarray, np.ndarray, np.ndarray, np.ndarray]:
    """봉 T+1..T+H 에서 위/아래 먼저(시가 관통 = 시가 도달, 같은 봉 양쪽 = DOWN).

    반환 = (결과, 걸린 봉 수(-1 = 미도달), BOTH_BAR, GAP_THROUGH). `gap_first` = 첫 봉 시가 관통도 셈(T 종가 기준)."""
    idx, idxc, ok = _window(ln, ts, 1, H)
    o, hi, lo = ln.o[idxc], ln.h[idxc], ln.l[idxc]
    gu, gd = o >= up[:, None], o <= dn[:, None]
    if not gap_first:
        gu[:, 0] = False
        gd[:, 0] = False
    hu, hd = hi >= up[:, None], lo <= dn[:, None]
    ev = (hu | hd | gu | gd) & ok
    anyhit = ev.any(axis=1)
    k = ev.argmax(axis=1)
    r = np.arange(len(ts))
    g_u, g_d, h_u, h_d = gu[r, k], gd[r, k], hu[r, k], hd[r, k]
    both = anyhit & ~g_u & ~g_d & h_u & h_d
    gap = anyhit & (g_u | g_d)
    res = np.where(g_u, UP, np.where(g_d, DOWN, np.where(h_d, DOWN, UP))).astype(object)
    full = ok.all(axis=1)
    first_bad = np.where(full, -1, idx[r, (~ok).argmax(axis=1)])
    res = np.where(anyhit, res, np.where(full, NONE, _end_or_cut(ln, first_bad, last_day)))
    return res, np.where(anyhit, k + 1, -1), both, gap


def outcomes_vec(ln: Lane, ts: np.ndarray, last_day: int) -> dict[str, np.ndarray]:
    """§2 결과 묶음(T+1 시가 기준 + T 종가 민감도)."""
    n = len(ln.days)
    out: dict[str, np.ndarray] = {}
    has_next = ts + 1 < n
    p0 = np.where(has_next, ln.o[np.minimum(ts + 1, n - 1)], np.nan)
    ct = ln.c[ts]
    for name, u, H in LOG_BARRIERS:
        r, k, both, gap = first_passage_vec(ln, ts, p0 * u, p0 / u, H, False, last_day)
        out[name], out[f"{name}_bars"], out[f"{name}_both"], out[f"{name}_gap"] = r, k, both, gap
        rc, _, bc, gc = first_passage_vec(ln, ts, ct * u, ct / u, H, True, last_day)
        out[f"{name}_tclose"], out[f"{name}_tclose_both"], out[f"{name}_tclose_gap"] = rc, bc, gc
    a = ln.feat["atr"][ts]
    r, _, both, gap = first_passage_vec(ln, ts, p0 + BATR_K * a, p0 - BATR_K * a, BATR_H, False, last_day)
    out["BATR"] = np.where(np.isfinite(a) & (a > 0), r, NOBAR)
    out["BATR_both"], out["BATR_gap"] = both, gap
    r, _, _, _ = first_passage_vec(ln, ts, p0 * MFE_UP, np.full(len(ts), -np.inf), MFE_H, False, last_day)
    out["MFE5"] = r
    end_state = ENDED if ln.days[-1] < last_day else OPEN
    for key in [*[nm for nm, _, _ in LOG_BARRIERS], "BATR", "MFE5"]:
        out[key] = np.where(has_next, out[key], end_state)
    return out


def touch_vec(ln: Lane, ts: np.ndarray, e: np.ndarray) -> np.ndarray:
    """T+1~T+5 저가 ≤ E 첫 봉의 위치(없으면 -1)."""
    idx, idxc, ok = _window(ln, ts, 1, TOUCH_WINDOW)
    hit = ok & (ln.l[idxc] <= e[:, None])
    k = hit.argmax(axis=1)
    return np.where(hit.any(axis=1), idx[np.arange(len(ts)), k], -1)


def collapse_vec(ln: Lane, taus: np.ndarray, base: np.ndarray, last_day: int) -> dict[str, np.ndarray]:
    """τ 부터 H 봉: 저가 ≤ base*dn(붕괴) vs 종가 ≥ base*up(유지). 같은 봉 둘 다 = 붕괴, lane 종료 = 붕괴, 최근 끝 = OPEN."""
    out = {}
    for name, dn_k, up_k, H in COLLAPSE:
        idx, idxc, ok = _window(ln, taus, 0, H)
        hd = ok & (ln.l[idxc] <= (base * dn_k)[:, None])
        hu = ok & (ln.c[idxc] >= (base * up_k)[:, None])
        ev = hd | hu
        anyhit = ev.any(axis=1)
        r = np.arange(len(taus))
        k = ev.argmax(axis=1)
        res = np.where(hd[r, k], COLLAPSED, HELD).astype(object)
        full = ok.all(axis=1)
        first_bad = np.where(full, -1, idx[r, (~ok).argmax(axis=1)])
        tail = _end_or_cut(ln, first_bad, last_day)
        tail = np.where(tail == ENDED, COLLAPSED, tail)
        out[name] = np.where(anyhit, res, np.where(full, NONE, tail))
    return out


def x_stop(ln: Lane, tau: int, x: float) -> tuple[bool, bool | None]:
    """b: τ 부터 K20 창 안 저가 ≤ X 첫 봉, 그 뒤 10봉에서 종가 ≥ X*1.05 가 저가 ≤ X*0.90 보다 먼저인가."""
    n = len(ln.days)
    for j in range(COLLAPSE[0][3]):
        i = tau + j
        if i >= n or ln.seg[i] != ln.seg[tau]:
            return False, None
        if ln.l[i] <= x:
            for k in range(X_STOP_H):
                m = i + k
                if m >= n or ln.seg[m] != ln.seg[tau]:
                    return True, None
                if ln.l[m] <= x * X_STOP_DN:
                    return True, False
                if ln.c[m] >= x * X_STOP_UP:
                    return True, True
            return True, None
    return False, None


# ---------------------------------------------------------------- 재무 (F18~F21)

def fundamentals(fill_sources: bool = False) -> dict[str, tuple[np.ndarray, pd.DataFrame]]:
    """`fill_sources`(F1 v1.4): 같은 공시(종목·기간·공개일·범위)의 원천 행이 둘이면(opendart_full_financial · multi_account) 한 행에
    없는 값을 다른 행에서 읽는다 — Rust `select_annual` 의 `find_map`. S1 기록은 기본값(첫 행만)으로 만들어졌다."""
    root = afs.ANALYSIS / "fundamental_periods" / "market=KR"
    t = pq.read_table(root / f"gen-{(root / 'CURRENT').read_text().strip()}").to_pandas()
    t = t[(t["period_type"] == "ANNUAL") & (t["currency"] == "KRW")].copy()
    t["scope_rank"] = (t["statement_scope"] != "CONSOLIDATED").astype(int)
    if fill_sources:
        t = t.groupby(["instrument_id", "period", "available_date", "statement_scope"], sort=False,
                      as_index=False).first()
    t = t.sort_values(["instrument_id", "available_date", "scope_rank"])
    t = t.drop_duplicates(["instrument_id", "period", "available_date"], keep="first")
    t["avail"] = pd.to_datetime(t["available_date"]).dt.strftime("%Y%m%d").astype(int)
    t["F18"] = np.where(t["operating_profit"].isna(), np.nan, (t["operating_profit"] > 0).astype(float))
    t["F19"] = np.where(t["operating_cash_flow"].isna(), np.nan, (t["operating_cash_flow"] > 0).astype(float))
    t["F20"] = t["revenue_yoy_pct"] / 100.0
    out = {}
    for inst, g in t.groupby("instrument_id", sort=False):
        g = g.sort_values("avail")
        out[inst] = (g["avail"].to_numpy(),
                     g[["F18", "F19", "F20", "eps", "fiscal_year", "scope_rank"]].reset_index(drop=True))
    return out


# ---------------------------------------------------------------- build

RESULT_COLS = ("B10", "B10_tclose", "B5", "B5_tclose", "B20", "B20_tclose", "BATR", "MFE5", "K20", "K15", "K30")
BOOL_COLS = ("fired", "r0v_short", "touched", "x_reached", "x_held",
             *[f"{b_}{suf}" for b_ in ("B10", "B5", "B20") for suf in ("_both", "_gap", "_tclose_both", "_tclose_gap")],
             "BATR_both", "BATR_gap")
INT_COLS = ("decided", "dec", "tau", "B10_bars", "B5_bars", "B20_bars")
FLOAT_COLS = ("E", "X", "atrpct", *[f"F{i:02d}" for i in range(1, 24) if i != 17])
STR_COLS = ("kind", "pair", "instrument", "cohort", "F17", *RESULT_COLS)
SCHEMA = pa.schema([*[(c, pa.string()) for c in STR_COLS], *[(c, pa.bool_()) for c in BOOL_COLS],
                    *[(c, pa.int64()) for c in INT_COLS], *[(c, pa.float32()) for c in FLOAT_COLS]])


def _table(base: pd.DataFrame) -> pa.Table:
    """한 종목의 결과를 고정 스키마로(없는 열 = 결측)."""
    arrays = []
    for f in SCHEMA:
        col = base[f.name] if f.name in base else pd.Series([None] * len(base))
        if pa.types.is_string(f.type):
            vals = [None if (v is None or (isinstance(v, float) and math.isnan(v)) or v is pd.NA) else str(v) for v in col]
        elif pa.types.is_boolean(f.type):
            vals = [None if (v is None or v is pd.NA or (isinstance(v, float) and math.isnan(v))) else bool(v) for v in col]
        elif pa.types.is_integer(f.type):
            vals = [None if (v is None or v is pd.NA or (isinstance(v, float) and math.isnan(v))) else int(v) for v in col]
        else:
            vals = pd.to_numeric(col, errors="coerce").to_numpy(dtype=np.float32)
        arrays.append(pa.array(vals, type=f.type))
    return pa.Table.from_arrays(arrays, schema=SCHEMA)


def instrument_rows(inst: str, g: pd.DataFrame, ln: Lane | None, ctx: dict) -> pd.DataFrame:
    """한 종목의 모든 행(쌍·R0·R0v)의 결과와 특징."""
    g = g.reset_index(drop=True)
    days = g["decided"].to_numpy(dtype=np.int64)
    base = pd.DataFrame({"kind": g["kind"], "pair": g["pair"], "instrument": inst, "decided": days,
                         "E": g["entry_line"].to_numpy(dtype=float), "X": g["x_given"].to_numpy(dtype=float),
                         "fired": g["fired"],
                         "r0v_short": g["r0v_short"], "dec": g["dec"]})
    if ln is None:
        base["B10"] = NOBAR
        return base
    last_day = ctx["last_day"]
    pos = np.searchsorted(ln.days, days)
    okb = (pos < len(ln.days)) & (ln.days[np.minimum(pos, len(ln.days) - 1)] == days)
    base.loc[~okb, "B10"] = NOBAR
    sel = np.flatnonzero(okb)
    if not len(sel):
        return base
    ts = pos[sel]
    for k_, v_ in outcomes_vec(ln, ts, last_day).items():
        base.loc[sel, k_] = v_
    for k_ in ("F01", "F02", "F03", "F04", "F05", "F06", "F07", "F10", "F11", "F12", "F13", "F14", "F16", "F22",
               "atrpct"):
        base.loc[sel, k_] = ln.feat[k_][ts]
    ci = ctx["rs_col"].get(inst)
    if ci is not None:
        ri = np.asarray([ctx["rs_row"].get(int(d), -1) for d in days[sel]])
        good = ri >= 0
        f8, f9 = np.full(len(sel), np.nan), np.full(len(sel), np.nan)
        f8[good], f9[good] = ctx["rs126"][ri[good], ci], ctx["rs252"][ri[good], ci]
        base.loc[sel, "F08"], base.loc[sel, "F09"] = f8, f9
    base.loc[sel, "F17"] = [ctx["reg"].get(int(d)) for d in days[sel]]
    fa = ctx["fund"].get(inst)
    if fa is not None:
        k = np.searchsorted(fa[0], days[sel], side="right") - 1
        have = k >= 0
        if have.any():
            rr = fa[1].iloc[k[have]].reset_index(drop=True)
            s2 = sel[have]
            base.loc[s2, "F18"] = rr["F18"].to_numpy()
            base.loc[s2, "F19"] = rr["F19"].to_numpy()
            base.loc[s2, "F20"] = rr["F20"].to_numpy()
            cl = ln.c[ts[have]]
            eps = pd.to_numeric(rr["eps"], errors="coerce").to_numpy(dtype=float)
            base.loc[s2, "F21"] = np.where(cl > 0, eps / cl, np.nan)
    # §3 코호트
    coh = g.loc[sel, "pair"].map(COHORT).where(g.loc[sel, "kind"] == "PAIR")
    base.loc[sel, "cohort"] = coh.to_numpy()
    cmask = coh.notna().to_numpy()
    if not cmask.any():
        return base
    cs, ct_ = sel[cmask], ts[cmask]
    e = g.loc[cs, "entry_line"].to_numpy(dtype=float)
    x = g.loc[cs, "x_given"].to_numpy(dtype=float)
    is_r = coh.to_numpy()[cmask] == "R"
    base.loc[cs, "F15"] = ln.c[ct_] / e - 1
    base.loc[cs, "F23"] = 1 - x / e
    nxt = np.where(ct_ + 1 < len(ln.days), ct_ + 1, -1)
    tau = np.where(is_r, nxt, touch_vec(ln, ct_, np.nan_to_num(e, nan=-1.0)))
    bse = np.where(is_r, ln.o[np.minimum(ct_ + 1, len(ln.days) - 1)], e)
    touched = tau >= 0
    base.loc[cs, "touched"] = touched
    if touched.any():
        tt = tau[touched]
        base.loc[cs[touched], "tau"] = ln.days[tt]
        for k_, v_ in collapse_vec(ln, tt, bse[touched], last_day).items():
            base.loc[cs[touched], k_] = v_
        xr, xh = [], []
        for t_, x_, r_ in zip(tt, x[touched], is_r[touched], strict=True):
            if r_ or not np.isfinite(x_) or x_ <= 0:
                xr.append(None)
                xh.append(None)
            else:
                a_, b_ = x_stop(ln, int(t_), float(x_))
                xr.append(a_)
                xh.append(b_)
        base.loc[cs[touched], "x_reached"] = pd.Series(xr, index=cs[touched], dtype=object)
        base.loc[cs[touched], "x_held"] = pd.Series(xh, index=cs[touched], dtype=object)
    return base


def build(limit: int | None) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    digest = sha256(CANDIDATES)
    if not digest.startswith(CANDIDATES_SHA_PREFIX):
        raise SystemExit(f"후보 sha 불일치: {digest[:16]} != {CANDIDATES_SHA_PREFIX}")
    catalog = list(json.loads(SUMMARY.read_text(encoding="utf-8"))["catalog"])
    if len(catalog) != 33:
        raise SystemExit(f"카탈로그 쌍 {len(catalog)} != 33")
    # candidate_id 는 읽지 않는다(130만 고유 문자열 = to_pandas 최대 1.2 GB 실측) — 행 키 = (쌍, 종목, 결정일), E·X 는 열로 남긴다
    tab = pq.read_table(CANDIDATES, columns=["instrument", "decided", "source", "entry_line", "x_given", "fired"],
                        read_dictionary=["instrument", "source"],
                        filters=[("source", "in", [*catalog, *[f"R0_{p}" for p in catalog]])])
    cand = tab.to_pandas()
    del tab
    for c_ in ("source", "instrument"):
        cand[c_] = cand[c_].astype(str).astype("category")
    is_r0 = cand["source"].astype(str).str.startswith("R0_").to_numpy()
    pairs = cand[~is_r0].reset_index(drop=True)
    r0 = cand[is_r0].reset_index(drop=True)
    del cand
    counts = pairs["source"].astype(str).value_counts()
    r0c = r0["source"].astype(str).str.removeprefix("R0_").value_counts()
    if not counts.sort_index().equals(r0c.reindex(counts.index).sort_index()):
        raise SystemExit("R0 행 수가 쌍 행 수와 다름")
    log(f"pairs {len(pairs):,} · R0 {len(r0):,}")

    ids = afs.common_filter("KR", afs.lake_instruments("KR"))
    need = set(pairs["instrument"].astype(str)) | set(r0["instrument"].astype(str))
    missing = need - set(ids)
    if missing:
        log(f"후보 종목 중 보통주 필터 밖 {len(missing)} — 함께 읽는다")
    ids = sorted(set(ids) | need)
    if limit:
        keep = set(sorted(need)[:limit])
        ids = sorted(keep)
        pairs = pairs[pairs["instrument"].astype(str).isin(keep)]
        r0 = r0[r0["instrument"].astype(str).isin(keep)]

    # 1차 읽기: 횡단면만 모으고 lane 은 버린다
    series: dict[str, dict[str, pd.Series]] = {k: {} for k in XS_KEYS}
    last_day = 0
    for sym, ln in iter_lanes(ids):
        last_day = max(last_day, int(ln.days[-1]))
        idx = pd.Index(ln.days)
        series["c"][sym] = pd.Series(ln.c.astype(np.float32), index=idx)
        for k in XS_KEYS[1:]:
            series[k][sym] = pd.Series(ln.feat[k].astype(np.float32), index=idx)
    log(f"pass 1 done · 시장 마지막 날 {last_day}")
    xs = cross_section(series)
    del series
    log("cross-section done")
    r0v = draw_r0v(pairs, xs)
    log(f"R0v {len(r0v):,} (short {int(r0v['r0v_short'].sum()):,})")
    ctx = {"last_day": last_day, "rs_row": {int(d): i for i, d in enumerate(xs["rs126"].index)},
           "rs_col": {c: i for i, c in enumerate(xs["rs126"].columns)},
           "rs126": xs["rs126"].to_numpy(), "rs252": xs["rs252"].to_numpy()}
    del xs
    regimes = e2.kospi_regimes()
    ctx["reg"] = {int(k): v for k, v in regimes.items()}
    ctx["fund"] = fundamentals()
    log(f"regimes {regimes.notna().sum()} · fundamentals {len(ctx['fund'])}")

    def _part(df: pd.DataFrame, kind: str, prefix: str) -> pd.DataFrame:
        out = pd.DataFrame({
            "kind": kind, "pair": df["source"].astype(str).str.removeprefix(prefix),
            "instrument": df["instrument"].astype(str), "decided": df["decided"].to_numpy(dtype=np.int64),
            "fired": df["fired"] if "fired" in df else None,
            "entry_line": df["entry_line"] if "entry_line" in df else np.nan,
            "x_given": df["x_given"] if "x_given" in df else np.nan,
            "r0v_short": df["r0v_short"] if "r0v_short" in df else None,
            "dec": df["dec"] if "dec" in df else None})
        if kind != "PAIR":
            out["entry_line"], out["x_given"], out["fired"] = np.nan, np.nan, None
        return out

    allrows = pd.concat([_part(pairs, "PAIR", ""), _part(r0, "R0", "R0_"), _part(r0v, "R0V", "R0V_")],
                        ignore_index=True, sort=False)
    del pairs, r0, r0v
    for c_ in ("kind", "pair", "instrument"):
        allrows[c_] = allrows[c_].astype("category")
    allrows = allrows.sort_values("instrument", kind="stable").reset_index(drop=True)
    inst_codes = allrows["instrument"].astype(str).to_numpy()
    starts = np.flatnonzero(np.r_[True, inst_codes[1:] != inst_codes[:-1]])
    bounds = {inst_codes[a_]: (a_, b_) for a_, b_ in zip(starts, np.r_[starts[1:], len(inst_codes)], strict=True)}
    del inst_codes
    n_rows = len(allrows)
    log(f"rows {n_rows:,} · instruments {len(bounds):,}")

    def _group(sym: str) -> pd.DataFrame:
        a_, b_ = bounds[sym]
        g = allrows.iloc[a_:b_].copy()
        for c_ in ("kind", "pair"):
            g[c_] = g[c_].astype(str)
        return g

    # 2차 읽기: 종목마다 결과를 계산해 바로 파일에 쓴다
    target = OUT / ("events_KR.parquet" if not limit else f"events_KR.limit{limit}.parquet")
    tmp = target.with_suffix(".partial")
    written = 0
    with pq.ParquetWriter(tmp, SCHEMA) as w:
        seen = set()
        for sym, ln in iter_lanes(sorted(bounds)):
            seen.add(sym)
            t = _table(instrument_rows(sym, _group(sym), ln, ctx))
            w.write_table(t)
            written += t.num_rows
        for sym in sorted(set(bounds) - seen):
            t = _table(instrument_rows(sym, _group(sym), None, ctx))
            w.write_table(t)
            written += t.num_rows
    if written != n_rows:
        raise SystemExit(f"쓴 행 {written} != 입력 행 {n_rows}")
    tmp.replace(target)
    run = {"candidates": str(CANDIDATES.relative_to(REPO)), "candidates_sha256": digest, "rows": written,
           "limit": limit, "last_market_day": last_day, "known_at_ns": KNOWN_AT_NS, "seed": SEED,
           "prereg": "v1.1 e80aabc3", "head": _git_head(),
           "script_sha256": sha256(Path(__file__)), "script_commit": _git_last_commit(),
           "peak_working_set_gb": peak_ws_gb(), "finished": time.strftime("%Y-%m-%dT%H:%M:%S")}
    (OUT / ("run.json" if not limit else f"run.limit{limit}.json")).write_text(json.dumps(run, indent=1), encoding="utf-8")
    log(f"wrote {target} ({written:,} rows)")


def _git_last_commit() -> str:
    """이 스크립트를 마지막으로 바꾼 커밋 — 결과의 출처(작업 트리가 그 커밋과 다르면 '+dirty')."""
    import subprocess
    try:
        rel = str(Path(__file__).resolve().relative_to(REPO))
        sha = subprocess.run(["git", "-C", str(REPO), "log", "-1", "--format=%H", "--", rel], capture_output=True,
                             text=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain", "--", rel], capture_output=True,
                               text=True, check=True).stdout.strip()
        return sha + ("+dirty" if dirty else "")
    except Exception:  # noqa: BLE001
        return "unknown"


def _git_head() -> str:
    import subprocess
    try:
        return subprocess.run(["git", "-C", str(REPO), "rev-parse", "HEAD"], capture_output=True, text=True,
                              check=True).stdout.strip()
    except Exception:  # noqa: BLE001
        return "unknown"


# ---------------------------------------------------------------- report

def _month(day: pd.Series) -> np.ndarray:
    return (day // 100).astype(str).to_numpy()


def _score(res: pd.Series, stress: bool) -> pd.Series:
    """D 의 행 값: UP +1 · DOWN −1 · NONE 0 · ENDED = 스트레스면 −1(아니면 제외) · 나머지 제외(NaN)."""
    m = {UP: 1.0, DOWN: -1.0, NONE: 0.0}
    if stress:
        m[ENDED] = -1.0
    return res.map(m)


def paired_edge(pair_rows: pd.DataFrame, ctrl_rows: pd.DataFrame, col: str, stress: bool) -> dict:
    """결정일 짝: 날마다 (쌍 평균 D − 대조 평균 D), 결정월 클러스터 t."""
    a = pair_rows.assign(s=_score(pair_rows[col], stress)).dropna(subset=["s"]).groupby("decided")["s"].mean()
    b = ctrl_rows.assign(s=_score(ctrl_rows[col], stress)).dropna(subset=["s"]).groupby("decided")["s"].mean()
    j = pd.concat([a, b], axis=1, keys=["p", "c"]).dropna()
    if len(j) < 2:
        return {"days": len(j)}
    d = (j["p"] - j["c"]).to_numpy()
    days = pd.Series(j.index.to_numpy())
    mean, t, g = l2.cluster_t(d, _month(days))
    years = pd.Series(d, index=days // 10000).groupby(level=0).mean()
    return {"edge": float(mean), "t": float(t), "months": int(g), "days": len(j),
            "year_pos": float((years > 0).mean()) if len(years) else math.nan}


def rates(rows: pd.DataFrame, col: str, stress: bool) -> dict:
    r = rows[col]
    if stress:
        r = r.replace({ENDED: DOWN})
    r = r[r.isin([UP, DOWN, NONE])]
    n = len(r)
    if not n:
        return {"n": 0}
    pu, pd_ = float((r == UP).mean()), float((r == DOWN).mean())
    return {"n": n, "P_UP": pu, "P_DOWN": pd_, "P_NONE": 1 - pu - pd_, "D": pu - pd_, "A": pu + pd_}


def report(limit: int | None = None) -> None:
    ev = pq.read_table(OUT / ("events_KR.parquet" if not limit else f"events_KR.limit{limit}.parquet")).to_pandas(
        strings_to_categorical=True, types_mapper={pa.bool_(): pd.BooleanDtype()}.get)
    for c_ in RESULT_COLS:
        ev[c_] = ev[c_].astype(object)
    rep = OUT / ("report" if not limit else f"report_limit{limit}")
    rep.mkdir(exist_ok=True)
    dev = ev[ev["decided"] <= DEV_END]
    val = ev[ev["decided"] >= VAL_FROM]
    out_pairs = []
    for pair in sorted(ev.loc[ev["kind"] == "PAIR", "pair"].unique()):
        row = {"pair": pair}
        for name, sub in (("dev", dev), ("val", val)):
            p = sub[(sub["kind"] == "PAIR") & (sub["pair"] == pair)]
            cv = sub[(sub["kind"] == "R0V") & (sub["pair"] == pair)]
            c0 = sub[(sub["kind"] == "R0") & (sub["pair"] == pair)]
            for col in ("B10", "BATR", "B5", "B20", "B10_tclose"):
                if col not in p:
                    continue
                row[f"{name}_{col}_pair"] = rates(p, col, True)
                row[f"{name}_{col}_r0v"] = rates(cv, col, True)
                row[f"{name}_{col}_edge_r0v"] = paired_edge(p, cv, col, True)
                row[f"{name}_{col}_edge_r0"] = paired_edge(p, c0, col, True)
            row[f"{name}_B10_edge_r0v_noend"] = paired_edge(p, cv, "B10", False)
            row[f"{name}_MFE5_pair"] = float((p["MFE5"] == UP).mean()) if len(p) else math.nan
            row[f"{name}_MFE5_r0v"] = float((cv["MFE5"] == UP).mean()) if len(cv) else math.nan
            row[f"{name}_counts"] = p["B10"].value_counts().to_dict()
            row[f"{name}_both_bar"] = int(p.get("B10_both", pd.Series(dtype=bool)).fillna(False).astype(bool).sum())
            row[f"{name}_gap_through"] = int(p.get("B10_gap", pd.Series(dtype=bool)).fillna(False).astype(bool).sum())
            row[f"{name}_r0v_short"] = int(cv["r0v_short"].fillna(False).astype(bool).sum()) if len(cv) else 0
        e = row.get("dev_B10_edge_r0v", {})
        n_dev = row.get("dev_B10_pair", {}).get("n", 0)
        v = row.get("val_B10_edge_r0v", {})
        ok1 = e.get("edge", 0) > 0 and e.get("t", 0) >= 3.2
        ok2 = n_dev >= 100
        ok3 = e.get("year_pos", 0) >= 0.6
        ok4 = np.sign(v.get("edge", 0)) == np.sign(e.get("edge", 0)) and v.get("edge") is not None
        if ok1 and ok2 and ok3 and ok4:
            verdict = "SELECTS"
        elif ok1 and ok2:
            verdict = "DEV_ONLY"
        elif e.get("edge", 0) <= 0 and e.get("t", 0) <= -3.2:
            verdict = "ADVERSE"
        else:
            verdict = "UNDECIDED"
        b = row.get("dev_BATR_edge_r0v", {})
        row["verdict"] = verdict
        row["lowvol_flag"] = verdict == "UNDECIDED" and b.get("edge", 0) > 0 and b.get("t", 0) >= 3.2
        out_pairs.append(row)
    (rep / "s1a_pairs.json").write_text(json.dumps(out_pairs, indent=1, default=_json), encoding="utf-8")
    regime_rows = []
    for (pair, reg), p in dev[dev["kind"] == "PAIR"].groupby(["pair", "F17"], observed=True):
        cv = dev[(dev["kind"] == "R0V") & (dev["pair"] == pair)]
        regime_rows.append({"pair": pair, "regime": reg, **paired_edge(p, cv[cv["F17"] == reg], "B10", True)})
    (rep / "s1a_regime.json").write_text(json.dumps(regime_rows, indent=1, default=_json), encoding="utf-8")
    s1b = cohort_report(ev)
    (rep / "s1b_cohort.json").write_text(json.dumps(s1b, indent=1, default=_json), encoding="utf-8")
    log(f"report → {rep}")


FEATURES = ("F01", "F02", "F03", "F04", "F05", "F06", "F07", "F08", "F09", "F10", "F11", "F12", "F13", "F14", "F15",
            "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23")
BOOLEAN = ("F04", "F18", "F19")


def cohort_report(ev: pd.DataFrame) -> dict:
    """§3: 코호트 Z 의 쌍 안 비교(주), M·R 보고, 섞은 표, 로지스틱 VAL AUC, b 의 F23 구간 표."""
    out: dict = {}
    for cohort in ("Z", "M", "R"):
        c = ev[((ev["kind"] == "PAIR") & (ev["cohort"] == cohort)).fillna(False) & ev["touched"].fillna(False).astype(bool)]
        c = c[c["K20"].isin([COLLAPSED, HELD])].copy()
        c["y"] = (c["K20"] == COLLAPSED).astype(float)
        dev = c[c["decided"] <= DEV_END]
        val = c[c["decided"] >= VAL_FROM]
        res = {"n_dev": len(dev), "n_val": len(val), "rate_dev": float(dev["y"].mean()) if len(dev) else math.nan,
               "outcomes_all": ev[(ev["cohort"] == cohort).fillna(False)]["K20"].value_counts().to_dict(), "features": {}}
        for f in FEATURES:
            if f not in c:
                continue
            res["features"][f] = within_pair(dev, val, f)
        if cohort == "Z":
            res["logit"] = logit_auc(dev, val)
            res["b_far_support"] = far_support(c)
        out[cohort] = res
    return out


def _groups(s: pd.Series, f: str, edges: np.ndarray | None) -> pd.Series:
    if f == "F17":
        return s.astype("string")
    if f in BOOLEAN:
        return s.map({0.0: "0", 1.0: "1"})
    return pd.Series(np.where(s.isna(), None, np.searchsorted(edges, s.to_numpy(), side="right") + 1), index=s.index)


MIN_CELL = 10


def pair_contrast(df: pd.DataFrame, worst: str, best: str) -> dict | None:
    """쌍마다 (최악 칸 붕괴율 − 최선 칸 붕괴율)을 쌍 n 가중 평균. SE = 행 영향함수의 결정월 클러스터 합(샌드위치)."""
    diffs, weights, infl, months = [], [], [], []
    for _, p in df.groupby("pair", observed=True):
        w, b = p[p["g"] == worst], p[p["g"] == best]
        if len(w) < MIN_CELL or len(b) < MIN_CELL:
            continue
        diffs.append(w["y"].mean() - b["y"].mean())
        weights.append(len(p))
        infl.append((w["y"].to_numpy() - w["y"].mean()) / len(w))
        infl.append(-(b["y"].to_numpy() - b["y"].mean()) / len(b))
        months.append(_month(w["decided"]))
        months.append(_month(b["decided"]))
    if not diffs:
        return None
    wts = np.asarray(weights, dtype=float) / sum(weights)
    est = float(np.dot(wts, diffs))
    scaled = np.concatenate([x * wts[i // 2] for i, x in enumerate(infl)])
    groups = np.concatenate(months)
    sums = pd.Series(scaled).groupby(groups).sum().to_numpy()
    G = len(sums)
    se = math.sqrt((sums ** 2).sum() * G / (G - 1)) if G > 1 else math.nan
    return {"diff": est, "t": est / se if se and se > 0 else math.nan, "pairs": len(diffs), "months": G}


def within_pair(dev: pd.DataFrame, val: pd.DataFrame, f: str) -> dict:
    """§3 주 검정: 칸(DEV 5분위 경계·불리언·국면) 중 DEV 붕괴율 최악·최선 칸을 정하고, 쌍 안 차이를 쌍 n 가중으로 합친다."""
    edges = None
    if f not in BOOLEAN and f != "F17":
        x = dev[f].dropna()
        if len(x) < 50:
            return {"n": len(x)}
        edges = np.quantile(x, [0.2, 0.4, 0.6, 0.8])
    dv_ = dev.assign(g=_groups(dev[f], f, edges)).dropna(subset=["g"])
    vv_ = val.assign(g=_groups(val[f], f, edges)).dropna(subset=["g"])
    rates_ = dv_.groupby("g")["y"].agg(["mean", "size"])
    rates_ = rates_[rates_["size"] >= MIN_CELL]
    if len(rates_) < 2:
        return {"n": len(dv_)}
    worst, best = rates_["mean"].idxmax(), rates_["mean"].idxmin()
    dv = pair_contrast(dv_, worst, best)
    if dv is None:
        return {"n": len(dv_)}
    vv = pair_contrast(vv_, worst, best)
    years = []
    for _, yp in dv_.assign(year=dv_["decided"] // 10000).groupby("year"):
        c = pair_contrast(yp, worst, best)
        if c is not None:
            years.append(np.sign(c["diff"]) == np.sign(dv["diff"]))
    yshare = float(np.mean(years)) if years else math.nan
    sep = abs(dv["t"]) >= 3.0 and vv is not None and np.sign(vv["diff"]) == np.sign(dv["diff"]) and yshare >= 0.6
    return {"worst": str(worst), "best": str(best), "cell_rates_dev": rates_["mean"].to_dict(),
            "dev": dv, "val": vv, "years_same_sign": yshare,
            "edges": None if edges is None else edges.tolist(), "verdict": "SEPARATES" if sep else "NO"}


def logit_auc(dev: pd.DataFrame, val: pd.DataFrame) -> dict:
    """표준화 연속 특징 + 쌍 더미, IRLS(L2 1e-3) — DEV 적합, VAL AUC. 결측은 DEV 중앙값으로 채우고 결측 표시 열을 둔다."""
    num = [f for f in FEATURES if f not in ("F17",) and f in dev]
    med = dev[num].median()
    sd = dev[num].std().replace(0, 1)

    def design(df: pd.DataFrame) -> np.ndarray:
        x = (df[num].fillna(med) - med) / sd
        miss = df[num].isna().astype(float).add_suffix("_na")
        reg = pd.get_dummies(df["F17"].astype("string"), prefix="reg", dtype=float)
        pairs = pd.get_dummies(df["pair"], prefix="pair", dtype=float)
        m = pd.concat([x, miss, reg, pairs], axis=1)
        return m

    xd = design(dev)
    xv = design(val).reindex(columns=xd.columns, fill_value=0.0)
    X, y = np.c_[np.ones(len(xd)), xd.to_numpy()], dev["y"].to_numpy()
    w = np.zeros(X.shape[1])
    for _ in range(25):
        p = 1 / (1 + np.exp(-X @ w))
        g = X.T @ (y - p) - 1e-3 * w
        hess = (X * (p * (1 - p))[:, None]).T @ X + 1e-3 * np.eye(X.shape[1])
        step = np.linalg.solve(hess, g)
        w += step
        if np.abs(step).max() < 1e-6:
            break
    pv = 1 / (1 + np.exp(-(np.c_[np.ones(len(xv)), xv.to_numpy()] @ w)))
    return {"auc_val": _auc(val["y"].to_numpy(), pv), "auc_dev": _auc(y, 1 / (1 + np.exp(-X @ w))),
            "n_dev": len(dev), "n_val": len(val),
            "coef": {k: float(v) for k, v in zip(["const", *xd.columns], w, strict=True) if not k.startswith("pair_")}}


def _auc(y: np.ndarray, s: np.ndarray) -> float:
    if len(y) == 0 or y.min() == y.max():
        return math.nan
    r = pd.Series(s).rank().to_numpy()
    n1 = y.sum()
    return float((r[y == 1].sum() - n1 * (n1 + 1) / 2) / (n1 * (len(y) - n1)))


def far_support(c: pd.DataFrame) -> dict:
    """b: F23 구간별 붕괴율과 'X 에서 멈춤' 비율(코호트 Z, 전 구간·DEV)."""
    bins = [-np.inf, 0.08, 0.15, 0.30, np.inf]
    labels = ["<=8%", "8-15%", "15-30%", ">30%"]
    out = {}
    for name, df in (("dev", c[c["decided"] <= DEV_END]), ("all", c)):
        g = df.assign(band=pd.cut(df["F23"], bins, labels=labels))
        rows = {}
        for band, p in g.groupby("band", observed=True):
            xr = p[p["x_reached"].fillna(False).astype(bool)]
            held = xr["x_held"].dropna()
            rows[str(band)] = {"n": len(p), "collapse": float(p["y"].mean()), "x_reached": len(xr),
                               "x_held_rate": float(held.astype(bool).mean()) if len(held) else math.nan,
                               "by_pair": p.groupby("pair", observed=True)["y"].agg(["size", "mean"]).to_dict()}
        out[name] = rows
    return out


def _json(o):
    if isinstance(o, (np.integer,)):
        return int(o)
    if isinstance(o, (np.floating,)):
        return None if not np.isfinite(o) else float(o)
    if isinstance(o, (np.bool_,)):
        return bool(o)
    return str(o)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["build", "report"])
    ap.add_argument("--limit", type=int, default=None, help="종목 수 제한(표본 점검용)")
    a = ap.parse_args()
    if a.cmd == "build":
        build(a.limit)
    else:
        report(a.limit)


if __name__ == "__main__":
    main()
