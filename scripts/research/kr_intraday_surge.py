"""KR 장중 급등 진입 — 5분봉으로 "장중에 방향이 확인되는 순간에 들어가기"(STR-29 (a))를 잰다.

사전등록: docs/research/2026-10-11-kr-intraday-surge/PREREGISTRATION.md (13f6c0e0, 결과 계산 전 커밋).
이 스크립트는 그 문서를 구현할 뿐 바꾸지 않는다. 바꾼 것은 README "사전등록 이탈" 절에 적는다.

    PY=C:/stock/venv-dev/Scripts/python.exe     # 저장소 밖 인터프리터(저장소 안 python.exe 는 레거시 데몬 가드 대상)
    $PY scripts/research/kr_intraday_surge.py context                 # lake D1 → 유동성·일봉 맥락
    $PY scripts/research/kr_intraday_surge.py build [--part i --nparts n]   # 5m 아카이브 → 사건·거래·방향(덩어리 체크포인트)
    $PY scripts/research/kr_intraday_surge.py survivorship            # krx_daily → 생존편향 규모
    $PY scripts/research/kr_intraday_surge.py report                  # DEV·VALIDATION 표

* 아카이브 `C:/Users/ddolm/orca/data/bars/kr.sqlite3` 는 다른 프로젝트 소유 — `mode=ro` URI 로만 열고 종목별로 읽는다.
* 5m 봉 라벨 = 끝 시각(사전등록 §1-1): 라벨 L 의 봉 = [L−5분, L). 슬롯 = (라벨 분 − 09:05) / 5 → 0..75 = 09:05..15:20,
  77 = 15:30 종가 단일가(76 = 15:25 는 비정규 세션에만), 수능일은 89 = 16:30 까지. 체결 없는 5분은 봉이 없다(NaN).
* 가격은 원주가 정수. 한 거래의 가격 경로는 아카이브 하나로만 잇고, 기업행위(수정계수 변화)를 만나면 직전 종가로 평가해 끊는다.
* 산출물(git 밖) = data/research/kr-intraday-surge-2026-10-11/.
"""

from __future__ import annotations

import argparse
import math
import re
import sqlite3
import sys
import time
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from statistics import NormalDist

import numpy as np
import pandas as pd

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

ARCHIVE = Path(r"C:\Users\ddolm\orca\data\bars\kr.sqlite3")
OUT = REPO / "data" / "research" / "kr-intraday-surge-2026-10-11"
PARTS = OUT / "parts"

KST = timezone(timedelta(hours=9))
DEV_END = 20240930
LAST_FULL = 20260901  # 2026-09-02 은 11:15 까지뿐 — 사건일·보유 경로 모두 여기까지
K_RVOL = 3.0
BASE_N = 20
COMM = 0.00015  # stockbot/markets/kr/cost_model.py:55 (양측)
STRESS_EXTRA_TICKS = 2  # 1 + 2 = 측마다 3호가
MIN_TV = 1.0e9
MIN_BASE = 1000
R_FLOOR = 0.01
HOLD_MAX = 20
DIR_H = 5
N_SLOTS = 90  # 09:05..16:30
REG_LAST = 75  # 15:20
AUCTION = 77  # 15:30
NOON = 35  # 12:00
OR_LAST = 5  # 09:30
CHUNK = 100
NAN = float("nan")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def ymd(d: date) -> int:
    return d.year * 10000 + d.month * 100 + d.day


def ts_of(d: int) -> int:
    return int(datetime(d // 10000, d // 100 % 100, d % 100, tzinfo=KST).timestamp())


def period_of(d: int) -> str:
    return "DEV" if d <= DEV_END else "VAL"


# ---------------------------------------------------------------- costs and ticks (사전등록 §5)


def sell_tax(d: int) -> float:
    """증권거래세(농특세 포함), 매도일 기준. 2026 = cost_model.py:56; 그 전 = 법령 변경 보도(사전등록 §5)."""
    if d < 20230101:
        return 0.0023
    if d < 20240101:
        return 0.0020
    if d < 20250101:
        return 0.0018
    if d < 20260101:
        return 0.0015
    return 0.0020


_POST = ((2000, 1), (5000, 5), (20000, 10), (50000, 50), (200000, 100), (500000, 500), (math.inf, 1000))
_PRE_KOSPI = ((1000, 1), (5000, 5), (10000, 10), (50000, 50), (100000, 100), (500000, 500), (math.inf, 1000))
_PRE_KOSDAQ = ((1000, 1), (5000, 5), (10000, 10), (50000, 50), (math.inf, 100))


def tick(p: float, d: int, board: str) -> int:
    """호가단위: 2023-01-25 부터 kr_tick.py:30-38, 그 전 코스닥 price_limit.rs:75-81, 그 전 코스피 = 데이터 확인(§1-2)."""
    tab = _POST if d >= 20230125 else (_PRE_KOSPI if board == "KOSPI" else _PRE_KOSDAQ)
    for up, t in tab:
        if p < up:
            return t
    return tab[-1][1]


def tick_below(p: float, d: int, board: str) -> int:
    return tick(p - 0.5, d, board)


def upper_limit(base: float, d: int, board: str) -> float:
    x = base * 1.30
    t = tick(x, d, board)
    return math.floor(x / t + 1e-9) * t


def lower_limit(base: float, d: int, board: str) -> float:
    x = base * 0.70
    t = tick(x, d, board)
    return math.ceil(x / t - 1e-9) * t


def net_return(entry: float, exit_: float, exit_date: int) -> float:
    return (exit_ * (1.0 - COMM - sell_tax(exit_date)) - entry * (1.0 + COMM)) / (entry * (1.0 + COMM))


def net_pnl(entry: float, exit_: float, exit_date: int) -> float:
    return exit_ * (1.0 - COMM - sell_tax(exit_date)) - entry * (1.0 + COMM)


# ---------------------------------------------------------------- context (lake D1)


def cmd_context(_: argparse.Namespace) -> None:
    from scripts.research import acc_factor_search as afs

    afs.START["KR"] = "2021-01-01"  # 도우미 그대로, 이 연구 창만 읽는다
    ids = afs.common_filter("KR", afs.lake_instruments("KR"))
    log(f"lake KR common instruments {len(ids)}")
    p = afs.read_panel("KR", ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    c, tv, seg = p["close"], p["turnover"], p["seg"]
    tv20_prev = tv.rolling(20, min_periods=18).mean().shift(1)
    ret20_pre = (c.shift(1) / c.shift(21) - 1).where(seg.shift(1).eq(seg.shift(21)))
    up1 = (c / c.shift(1)).where(seg.eq(seg.shift(1)))
    ul = (up1 >= 1.29).astype(np.float32)
    ul_cnt_60 = ul.shift(1).rolling(60, min_periods=55).sum()
    sessions = c.index
    keep = np.asarray(sessions >= pd.Timestamp("2021-07-01"))
    n = int(keep.sum())
    long = pd.DataFrame(
        {
            "code": np.repeat(c.columns.values[None, :], n, axis=0).ravel(),
            "date": np.repeat(sessions[keep].strftime("%Y%m%d").astype(int).values, c.shape[1]),
            "tv20_prev": tv20_prev.to_numpy(np.float64)[keep].ravel(),
            "ret20_pre": ret20_pre.to_numpy(np.float32)[keep].ravel(),
            "ul_cnt_60": ul_cnt_60.to_numpy(np.float32)[keep].ravel(),
        }
    )
    long = long[np.isfinite(long["tv20_prev"])]
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / "context.parquet"
    long.to_parquet(path, index=False, compression="zstd")
    log(f"context rows {len(long):,} → {path}")


# ---------------------------------------------------------------- archive access


def open_archive() -> sqlite3.Connection:
    con = sqlite3.connect(f"file:{ARCHIVE.as_posix()}?mode=ro", uri=True, timeout=300)
    con.execute("PRAGMA query_only=1")
    return con


STD_SLOTS = set(range(0, REG_LAST + 1)) | {AUCTION}


def market_calendar(con: sqlite3.Connection) -> tuple[list[int], set[int]]:
    """시장 거래일(A005930 1d, 2021-05~) 과 정규 세션 집합(A005930 5m 라벨이 표준과 같은 날)."""
    cal = [
        ymd(datetime.fromtimestamp(t, KST).date())
        for (t,) in con.execute(
            "select ts from bars where symbol='A005930' and timeframe='1d' and ts>=? order by ts", (ts_of(20210501),)
        )
    ]
    per_day: dict[int, set[int]] = {}
    for (t,) in con.execute("select ts from bars where symbol='A005930' and timeframe='5m'"):
        dtk = datetime.fromtimestamp(t, KST)
        m = dtk.hour * 60 + dtk.minute
        per_day.setdefault(ymd(dtk.date()), set()).add((m - 545) // 5 if (m - 545) % 5 == 0 else -1)
    regular = {d for d, s in per_day.items() if s <= STD_SLOTS and 0 in s and AUCTION in s}
    cal = sorted(set(cal) | set(per_day))  # 1d 는 09-01 까지, 5m 은 09-02(부분 세션)까지
    return cal, regular


class Grid:
    """한 종목의 5m 격자(일 × 슬롯)와 일봉·수정계수."""

    def __init__(self, con: sqlite3.Connection, sym: str, board: str, cal_idx: dict[int, int], cal: list[int]):
        self.sym, self.board, self.cal = sym, board, cal
        r = con.execute(
            "select ts,open,high,low,close,volume from bars where symbol=? and timeframe='5m' order by ts", (sym,)
        ).fetchall()
        a = np.asarray(r, dtype=np.int64)
        kst = a[:, 0] + 9 * 3600
        dnum = kst // 86400
        mins = (kst % 86400) // 60
        ok = (mins >= 545) & (mins <= 990) & ((mins - 545) % 5 == 0)
        slot = (mins - 545) // 5
        udays, inv = np.unique(dnum, return_inverse=True)
        nd = len(udays)
        self.nd = nd
        shape = (nd, N_SLOTS)
        self.O = np.full(shape, np.nan)
        self.H = np.full(shape, np.nan)
        self.L = np.full(shape, np.nan)
        self.C = np.full(shape, np.nan)
        self.V = np.zeros(shape)
        self.O[inv[ok], slot[ok]] = a[ok, 1]
        self.H[inv[ok], slot[ok]] = a[ok, 2]
        self.L[inv[ok], slot[ok]] = a[ok, 3]
        self.C[inv[ok], slot[ok]] = a[ok, 4]
        self.V[inv[ok], slot[ok]] = a[ok, 5]
        self.odd = np.zeros(nd, bool)
        self.odd[np.unique(inv[~ok])] = True
        epoch = date(1970, 1, 1)
        self.date = np.array([ymd(epoch + timedelta(days=int(x))) for x in udays], dtype=np.int64)
        self.sess = np.array([cal_idx.get(int(d), -1) for d in self.date], dtype=np.int64)
        self.ex = ~np.isnan(self.O)
        has = self.ex.any(axis=1)
        self.first = np.argmax(self.ex, axis=1)
        self.last = N_SLOTS - 1 - np.argmax(self.ex[:, ::-1], axis=1)
        idx = np.arange(nd)
        self.dopen = np.where(has, self.O[idx, self.first], np.nan)
        self.dclose = np.where(has, self.C[idx, self.last], np.nan)
        with np.errstate(all="ignore"):
            self.dhigh = np.nanmax(self.H, axis=1)
            self.dlow = np.nanmin(self.L, axis=1)
        # 일봉(원주가) — 기준가·하한가용
        d1 = con.execute(
            "select ts,close,tradable from bars where symbol=? and timeframe='1d' and ts>=? order by ts",
            (sym, ts_of(20210501)),
        ).fetchall()
        self.d1_close = {ymd(datetime.fromtimestamp(t, KST).date()): (c, tr) for t, c, tr in d1}
        d1_dates = np.array(sorted(self.d1_close), dtype=np.int64)
        self.d1_dates = d1_dates
        # 수정계수 adj/raw — 기업행위 = 하루 사이 0.5% 넘는 변화
        fr = con.execute(
            "select ts,adj_close,raw_close from adjustment_factors where symbol=? and ts>=? order by ts",
            (sym, ts_of(20210401)),
        ).fetchall()
        self.f_dates = np.array([ymd(datetime.fromtimestamp(t, KST).date()) for t, _, _ in fr], dtype=np.int64)
        self.f_vals = np.array([a_ / r_ if r_ else np.nan for _, a_, r_ in fr], dtype=np.float64)
        # 하한가(그날 기준 = 직전 시장 세션 1d 종가, 없으면 마지막 1d 종가)
        self.LL = np.full(nd, np.nan)
        self.base = np.full(nd, np.nan)  # T−1 1d 종가(거래 가능일만)
        for k in range(nd):
            s = self.sess[k]
            if s <= 0:
                continue
            prev = cal[s - 1]
            pc = self.d1_close.get(prev)
            if pc is not None and pc[1] == 1 and pc[0] > 0:
                self.base[k] = pc[0]
            j = np.searchsorted(d1_dates, self.date[k]) - 1
            if j >= 0:
                c_ = self.d1_close[int(d1_dates[j])][0]
                if c_ > 0:
                    self.LL[k] = lower_limit(c_, int(self.date[k]), board)
        # 기업행위: k 날짜의 계수 ÷ 직전 거래일(같은 종목) 계수, 그리고 직전 시장 세션 계수
        self.ca_prev_day = np.zeros(nd, bool)
        for k in range(1, nd):
            self.ca_prev_day[k] = self._ca_between(int(self.date[k - 1]), int(self.date[k]))

    def factor(self, d: int) -> float:
        j = np.searchsorted(self.f_dates, d, side="right") - 1
        return float(self.f_vals[j]) if j >= 0 else NAN

    def _ca_between(self, d0: int, d1: int) -> bool:
        f0, f1 = self.factor(d0), self.factor(d1)
        if not (np.isfinite(f0) and np.isfinite(f1)) or f0 <= 0:
            return False
        return abs(f1 / f0 - 1.0) > 0.005

    def next_bar(self, k: int, s: int, last: int) -> int:
        """day k 에서 슬롯 s 뒤(초과) 첫 봉, last 이하. 없으면 −1."""
        if s + 1 > last:
            return -1
        nz = np.flatnonzero(self.ex[k, s + 1 : last + 1])
        return int(s + 1 + nz[0]) if nz.size else -1


# ---------------------------------------------------------------- execution primitives (사전등록 §5·§6)


def try_entry(g: Grid, k: int, s_sig: int, ul: float, hold_queue: bool) -> tuple[str, int, float, float]:
    """(상태, 진입 봉, 체결가, 원가격). 원가격 = 슬리피지 전 기준(봉 시가·상한가) — 서술용 무마찰 수익률에만 쓴다."""
    d = int(g.date[k])
    e = g.next_bar(k, s_sig, REG_LAST)
    if e < 0:
        return "no_bar", -1, NAN, NAN
    o = g.O[k, e]
    if o < ul:
        return "filled", e, min(o + tick(o, d, g.board), ul), o
    if g.L[k, e] < ul:
        return "filled_at_limit", e, ul, ul
    if not hold_queue:
        return "queue_fail", e, NAN, NAN
    later = np.flatnonzero(g.ex[k, e + 1 :] & (g.L[k, e + 1 :] < ul))
    if later.size:
        b = int(e + 1 + later[0])
        px = ul if b <= REG_LAST else min(ul, g.C[k, b])
        return "filled_queue_hold", b, px, px
    return "queue_fail", e, NAN, NAN


def sell_from(g: Grid, k: int, b: int) -> tuple[float, int, int, str, float]:
    """day k 슬롯 b(포함) 이후 첫 봉 시가에 매도(−1호가, 하한가 잠김이면 다음 봉). (체결가, k, 슬롯, 표시, 원가격)."""
    flag = ""
    while k < g.nd:
        if b < 0:
            if g.ca_prev_day[k] and k > 0:  # 다음 날로 넘어가는데 그 사이 기업행위 — 직전 종가로 평가(가격 기준 섞지 않음)
                px = g.C[k - 1, int(g.last[k - 1])]
                d0 = int(g.date[k - 1])
                return px - tick_below(px, d0, g.board), k - 1, int(g.last[k - 1]), "ca_mtm", px
            b = int(g.first[k])
        nz = np.flatnonzero(g.ex[k, b:])
        if nz.size == 0:
            k, b = k + 1, -1
            continue
        b = int(b + nz[0])
        d = int(g.date[k])
        ll = g.LL[k] if np.isfinite(g.LL[k]) else 0.0
        o, h = g.O[k, b], g.H[k, b]
        if o > ll:
            px = o - tick_below(o, d, g.board)
            return max(px, ll), k, b, flag, o
        if h > ll:
            return ll, k, b, "ll_fill", ll
        flag = "ll_locked"
        b += 1
        if b >= N_SLOTS:
            k, b = k + 1, -1
    return NAN, k, -1, "no_data", NAN


def stress_entry(px: float, d: int, board: str, ul: float) -> float:
    return min(px + STRESS_EXTRA_TICKS * tick(px, d, board), ul)


def stress_exit(px: float, d: int, board: str, ll: float) -> float:
    return max(px - STRESS_EXTRA_TICKS * tick_below(px, d, board), ll if np.isfinite(ll) else 0.0)


def exit_x0(g: Grid, k: int, e: int):
    """T 종가 단일가에 매도. 반환 = (체결가, k, 슬롯, 사유, 최고, 최저, 원가격)."""
    last = int(g.last[k])
    hi, lo = np.nanmax(g.H[k, e : last + 1]), np.nanmin(g.L[k, e : last + 1])
    d = int(g.date[k])
    px = g.C[k, last]
    ll = g.LL[k] if np.isfinite(g.LL[k]) else 0.0
    if px > ll or g.H[k, last] > ll:
        fill = max(px - tick_below(px, d, g.board), ll)
        return fill, k, last, "close", hi, lo, px
    fill, k2, b2, fl, raw = sell_from(g, k + 1, -1)
    return fill, k2, b2, "close_ll_locked", hi, lo, raw


def exit_x1(g: Grid, k: int, e: int):
    hi, lo = np.nanmax(g.H[k, e:]), np.nanmin(g.L[k, e:])
    if k + 1 >= g.nd:
        return NAN, -1, -1, "no_next", hi, lo, NAN
    if g.ca_prev_day[k + 1]:
        return NAN, k + 1, -1, "ca", hi, lo, NAN
    fill, k2, b2, fl, raw = sell_from(g, k + 1, -1)
    if np.isfinite(fill):
        hi, lo = max(hi, g.O[k + 1, int(g.first[k + 1])]), min(lo, fill)
    return fill, k2, b2, "next_open" + (f"_{fl}" if fl else ""), hi, lo, raw


def exit_x2(g: Grid, k: int, e: int, anchor: float):
    """앵커 손절(T 장중) → T+1 부터 직전 세션 저가로 올리기만 → T+20 종가 검열."""
    stop = anchor
    t_sess = int(g.sess[k])
    hi, lo = -math.inf, math.inf
    kk, start = k, e

    def mtm(kx: int, why: str):
        px = g.C[kx, int(g.last[kx])]
        d = int(g.date[kx])
        return px - tick_below(px, d, g.board), kx, int(g.last[kx]), why, hi, lo, px

    while True:
        if kk != k:
            if g.ca_prev_day[kk]:
                return mtm(kk - 1, "ca")
            if g.sess[kk] - t_sess > HOLD_MAX:
                return mtm(kk - 1, "censor20_halt")
            if g.date[kk] > LAST_FULL:
                return mtm(kk - 1, "data_end")
            stop = max(stop, g.dlow[kk - 1])
            start = int(g.first[kk])
            if g.O[kk, start] <= stop:
                fill, k2, b2, fl, raw = sell_from(g, kk, start)
                hi, lo = max(hi, g.O[kk, start]), min(lo, g.O[kk, start])
                return fill, k2, b2, "gap" + (f"_{fl}" if fl else ""), hi, lo, raw
        lows = g.L[kk, start:]
        hit = np.flatnonzero(lows <= stop)
        if hit.size:
            j = int(start + hit[0])
            hi = max(hi, np.nanmax(g.H[kk, start : j + 1]))
            lo = min(lo, np.nanmin(g.L[kk, start : j + 1]))
            nxt = g.next_bar(kk, j, N_SLOTS - 1)
            reason = "stop_T" if kk == k else "trail"
            if nxt >= 0:
                fill, k2, b2, fl, raw = sell_from(g, kk, nxt)
            elif kk + 1 < g.nd and g.date[kk + 1] <= 20260902:  # 마지막 부분 세션(09-02)의 시가까지는 매도 가능
                fill, k2, b2, fl, raw = sell_from(g, kk + 1, -1)
            else:
                return mtm(kk, reason + "_mtm")
            return fill, k2, b2, reason + (f"_{fl}" if fl else ""), hi, lo, raw
        hi = max(hi, np.nanmax(g.H[kk, start:]))
        lo = min(lo, np.nanmin(g.L[kk, start:]))
        if g.sess[kk] - t_sess >= HOLD_MAX:
            return mtm(kk, "censor20")
        if g.date[kk] >= LAST_FULL or kk + 1 >= g.nd:
            return mtm(kk, "data_end")
        kk += 1


# ---------------------------------------------------------------- per-symbol build


def vwap_series(g: Grid, k: int) -> np.ndarray:
    tp = (g.H[k] + g.L[k] + g.C[k]) / 3.0
    pv = np.where(g.ex[k], tp * g.V[k], 0.0)
    cv = np.cumsum(g.V[k])
    with np.errstate(all="ignore"):
        return np.where(cv > 0, np.cumsum(pv) / cv, np.nan)


def first_true(mask: np.ndarray, lo: int = 0, hi: int | None = None) -> int:
    hi = len(mask) - 1 if hi is None else hi
    if lo > hi:
        return -1
    nz = np.flatnonzero(mask[lo : hi + 1])
    return int(lo + nz[0]) if nz.size else -1


def process_symbol(con, sym, code, board, cal, cal_idx, regular, ctx, first_t):
    g = Grid(con, sym, board, cal_idx, cal)
    events, trades, direc = [], [], []
    pop = {"DEV": [0, 0, 0], "VAL": [0, 0, 0]}  # 유동 세션 · +5% 세션 · +10% 사건
    reg_mask = np.array([int(d) in regular for d in g.date]) & ~g.odd & (g.sess > 0)
    reg_idx = np.flatnonzero(reg_mask)
    # 같은 슬롯 직전 정규 세션 20개 평균 거래량(봉 없음 = 0, 15:30 제외)
    vreg = g.V[reg_idx, : REG_LAST + 1]
    cs = np.vstack([np.zeros((1, REG_LAST + 1)), np.cumsum(vreg, axis=0)])
    slot_base = np.full((g.nd, REG_LAST + 1), np.nan)
    for j, k in enumerate(reg_idx):
        if j >= BASE_N:
            slot_base[k] = (cs[j] - cs[j - BASE_N]) / BASE_N
    day_base = slot_base.sum(axis=1)
    last_exit: dict[tuple[str, str, str], tuple[int, int]] = {}
    for k in reg_idx:
        T = int(g.date[k])
        if T < first_t or T > LAST_FULL or not np.isfinite(slot_base[k, 0]):
            continue
        base = g.base[k]
        if not np.isfinite(base) or base < MIN_BASE:
            continue
        c = ctx.get(T)
        if c is None or not (c[0] >= MIN_TV):
            continue
        if g._ca_between(cal[int(g.sess[k]) - 1], T):
            continue
        ul = upper_limit(base, T, board)
        if g.dhigh[k] > ul:  # 기준가 ≠ 전일 종가(정리매매·재상장 등) — 제외
            continue
        per = period_of(T)
        pop[per][0] += 1  # 모집단 조건을 다 통과한 유동 종목-세션
        if g.dhigh[k] < base * 1.05:
            continue
        pop[per][1] += 1
        H, L, C, O, V, ex = g.H[k], g.L[k], g.C[k], g.O[k], g.V[k], g.ex[k]
        vw = vwap_series(g, k)
        hi10 = first_true(H >= base * 1.10)
        is_event = hi10 >= 0
        pop[per][2] += int(is_event)
        sigs: dict[str, tuple[int, float]] = {}
        # E2 — 시가 범위 돌파(+5% 일 모집단)
        if ex[: OR_LAST + 1].any():
            orh, orl = np.nanmax(H[: OR_LAST + 1]), np.nanmin(L[: OR_LAST + 1])
            m = (C > orh) & (C >= base * 1.05) & (C <= base * 1.20)
            s = first_true(m, OR_LAST + 1, REG_LAST - 1)
            if s >= 0:
                sigs["E2"] = (s, orl)
        c10 = first_true(C >= base * 1.10, 0, REG_LAST - 1)
        if is_event:
            # E1 — 점화: 종가 ≥ +10% ∧ 거래량 ≥ 3 × 같은 슬롯 20세션 평균(15:30 이후 슬롯은 대상 아님)
            sb = np.concatenate([slot_base[k], np.full(N_SLOTS - REG_LAST - 1, np.inf)])
            m = (C >= base * 1.10) & (V >= K_RVOL * sb)
            s = first_true(m, 0, REG_LAST - 1)
            if s >= 0:
                sigs["E1"] = (s, L[s])
            # E3 — +15% 뒤 VWAP 닿음 → 회복
            t15 = first_true(H >= base * 1.15)
            if t15 >= 0:
                j = first_true(ex & (L <= vw), t15 + 1, REG_LAST)
                if j >= 0:
                    mm = first_true(ex & (C > vw), j, REG_LAST)
                    if 0 <= mm <= REG_LAST - 1:
                        sigs["E3"] = (mm, float(np.nanmin(L[j : mm + 1])))
            ev = {
                "sym": sym, "board": board, "T": T, "period": per, "base": base, "ul": ul,
                "gap": g.dopen[k] / base - 1, "high_r": g.dhigh[k] / base - 1, "close_r": g.dclose[k] / base - 1,
                "closed_ul": bool(g.dclose[k] >= ul), "s_hi10": hi10, "s_hi15": first_true(H >= base * 1.15),
                "s_hi20": first_true(H >= base * 1.20), "s_ul": first_true(H >= ul), "s_c10": c10,
                "s_e1": sigs.get("E1", (-1, 0))[0], "s_e3": sigs.get("E3", (-1, 0))[0], "s_e2": sigs.get("E2", (-1, 0))[0],
                "tv20_prev": c[0],
            }  # fmt: skip
            events.append(ev)
        # 진입·청산
        for rule, (s, anchor) in sigs.items():
            arms = ("base", "queue_hold") if rule == "E1" else ("base",)
            for arm in arms:
                st, e, px, px_raw = try_entry(g, k, s, ul, hold_queue=(arm == "queue_hold"))
                for xr in ("X0", "X1", "X2"):
                    key = (rule, arm, xr)
                    row = {"rule": rule, "arm": arm, "exit": xr, "sym": sym, "board": board, "T": T, "period": per,
                           "s_sig": s, "s_entry": e, "status": st, "anchor": anchor, "entry": px}  # fmt: skip
                    le = last_exit.get(key)
                    if le is not None and (T, s) < le:
                        row["status"] = "skip_open"
                        trades.append(row)
                        continue
                    if not np.isfinite(px):
                        trades.append(row)
                        continue
                    if px <= anchor:
                        row["status"] = "invalid_anchor"
                        trades.append(row)
                        continue
                    if xr == "X0":
                        fill, k2, b2, why, hi, lo, x_raw = exit_x0(g, k, e)
                    elif xr == "X1":
                        fill, k2, b2, why, hi, lo, x_raw = exit_x1(g, k, e)
                    else:
                        fill, k2, b2, why, hi, lo, x_raw = exit_x2(g, k, e, anchor)
                    row["reason"] = why
                    if not np.isfinite(fill):
                        row["status"] = "exit_" + why
                        trades.append(row)
                        continue
                    xd = int(g.date[k2])
                    R = px - anchor
                    Rn = max(R, R_FLOOR * px)
                    ll2 = g.LL[k2]
                    fs = stress_exit(fill, xd, board, ll2)
                    es = stress_entry(px, T, board, ul)
                    row.update({
                        "exit_date": xd, "exit_slot": b2, "exit_px": fill, "held": int(g.sess[k2] - g.sess[k]),
                        "R_pct": R / px, "net": net_return(px, fill, xd), "netR": net_pnl(px, fill, xd) / Rn,
                        "net_stress": net_return(es, fs, xd), "mfeR": (max(hi, fill) - px) / Rn,
                        "maeR": (px - min(lo, fill)) / Rn, "entry_value": float(V[e] * O[e]),
                        "cum_value_sig": float(np.nansum(np.where(ex[: s + 1], C[: s + 1] * V[: s + 1], 0.0))),
                        "after_hi10": bool(0 <= hi10 < e), "sesslow_dist": float((px - np.nanmin(L[: s + 1])) / px),
                        "entry_raw": px_raw, "exit_raw": x_raw, "gross_raw": x_raw / px_raw - 1,
                    })  # fmt: skip
                    trades.append(row)
                    last_exit[key] = (xd, b2)
        # 방향 분석
        if is_event:
            common = {"sym": sym, "board": board, "T": T, "period": per, "ret20_pre": c[1], "ul_cnt_60": c[2],
                      "log_tv20": math.log(c[0]), "gap": g.dopen[k] / base - 1}  # fmt: skip
            if c10 >= 0:
                s = c10
                lo_s, hi_s = np.nanmin(L[: s + 1]), np.nanmax(H[: s + 1])
                f = dict(common, clock="A", s_dec=s, t_dec=5 * (s + 1),
                         vol_pace=float(V[: s + 1].sum() / day_base[k]) if day_base[k] > 0 else NAN,
                         rvol_bar=float(V[s] / max(slot_base[k, s], 1.0)), vwap_dist=float(C[s] / vw[s] - 1),
                         clv_so_far=float((C[s] - lo_s) / (hi_s - lo_s)) if hi_s > lo_s else NAN,
                         ul_touched=bool((H[: s + 1] >= ul).any()), gain_dec=float(C[s] / base - 1))  # fmt: skip
                direc.append(direction_outcome(g, k, s, ul, f))
            if 0 <= hi10 <= NOON:
                am = ex[: NOON + 1]
                lastam = int(np.flatnonzero(am)[-1])
                lo_a, hi_a = np.nanmin(L[: NOON + 1]), np.nanmax(H[: NOON + 1])
                touch = ex[: NOON + 1] & (H[: NOON + 1] >= ul)
                unlock = 0
                prev_b = -1
                for b in np.flatnonzero(am):
                    if prev_b >= 0 and touch[prev_b] and L[b] < ul:
                        unlock += 1
                    prev_b = int(b)
                f = dict(common, clock="B", s_dec=NOON, t_touch10=5 * (hi10 + 1),
                         clv_am=float((C[lastam] - lo_a) / (hi_a - lo_a)) if hi_a > lo_a else NAN,
                         ul_touch_am=int(touch.sum()), ul_unlock_am=unlock,
                         vwap_dist_noon=float(C[lastam] / vw[lastam] - 1), gain_noon=float(C[lastam] / base - 1))  # fmt: skip
                direc.append(direction_outcome(g, k, NOON, ul, f))
    return events, trades, direc, pop


def direction_outcome(g: Grid, k: int, s: int, ul: float, f: dict) -> dict:
    """진입(다음 봉 시가 + 1호가) → T+5 세션 종가(−1호가, 매도일 세율). T+5 에 정지면 그 전 마지막 종가."""
    st, e, px, _ = try_entry(g, k, s, ul, hold_queue=False)
    f.update(entry_status=st, s_entry=e, entry_px=px, r5=NAN, up=None, r5_close=NAN)
    if not np.isfinite(px):
        return f
    target = int(g.sess[k]) + DIR_H
    if target >= len(g.cal) or g.cal[target] > LAST_FULL:
        f["entry_status"] = "data_end"
        return f
    kk = k
    while kk + 1 < g.nd and g.sess[kk + 1] <= target:
        kk += 1
        if g.ca_prev_day[kk]:
            f["entry_status"] = "ca"
            return f
    d = int(g.date[kk])
    cl = g.dclose[kk]
    xp = cl - tick_below(cl, d, g.board)
    f["r5"] = net_return(px, xp, d)
    f["up"] = bool(f["r5"] > 0)
    f["r5_close"] = cl / g.dclose[k] - 1
    return f


def cmd_build(a: argparse.Namespace) -> None:
    ctx_df = pd.read_parquet(OUT / "context.parquet")
    ctx_codes = set(ctx_df["code"].unique())
    groups = {code: df for code, df in ctx_df.groupby("code", sort=False)}
    del ctx_df
    con = open_archive()
    cal, regular = market_calendar(con)
    cal_idx = {d: i for i, d in enumerate(cal)}
    reg_sorted = sorted(d for d in regular if d >= 20210722)
    first_t = reg_sorted[BASE_N]
    log(f"calendar {len(cal)} sessions {cal[0]}..{cal[-1]}, regular 5m sessions {len(reg_sorted)}, first T {first_t}")
    rows = con.execute(
        "select s.symbol,s.name,s.market from symbols s join coverage c on c.symbol=s.symbol and c.timeframe='5m' "
        "where s.instrument='ST' and s.name not like '%스팩%' order by s.symbol"
    ).fetchall()
    syms, not_in_lake = [], []
    for sym, name, mkt in rows:
        code = sym[1:]
        if not re.fullmatch(r"[0-9A-Z]{5}0", code):
            continue
        (syms if code in ctx_codes else not_in_lake).append((sym, code, mkt))
    log(f"archive ST common (no SPAC) {len(syms) + len(not_in_lake)}; with lake context {len(syms)}; without {len(not_in_lake)}")
    if a.symbols:
        want = set(a.symbols.split(","))
        syms = [x for x in syms if x[0] in want or x[1] in want]
    PARTS.mkdir(parents=True, exist_ok=True)
    chunks = [syms[i : i + CHUNK] for i in range(0, len(syms), CHUNK)]
    for ci, chunk in enumerate(chunks):
        if ci % a.nparts != a.part:
            continue
        tag = "test" if a.symbols else f"{ci:03d}"
        done = PARTS / f"{tag}_trades.parquet"
        if done.exists() and not a.symbols:
            continue
        t0 = time.time()
        ev_all, tr_all, di_all, pop_all = [], [], [], []
        for sym, code, mkt in chunk:
            gdf = groups[code]
            ctx = {int(d): (tv, r20, ulc) for d, tv, r20, ulc in
                   zip(gdf["date"].values, gdf["tv20_prev"].values, gdf["ret20_pre"].values, gdf["ul_cnt_60"].values)}  # fmt: skip
            try:
                ev, tr, di, pp = process_symbol(con, sym, code, mkt, cal, cal_idx, regular, ctx, first_t)
            except Exception as exc:  # 한 종목 실패가 전체를 멈추지 않게 — 기록하고 센다
                log(f"  FAIL {sym}: {exc!r}")
                raise
            ev_all += ev
            pop_all += [{"sym": sym, "period": k_, "liquid_days": v[0], "plus5_days": v[1], "events": v[2]}
                        for k_, v in pp.items()]
            tr_all += tr
            di_all += di
        for name, rows_ in (("events", ev_all), ("direction", di_all), ("pop", pop_all), ("trades", tr_all)):
            tmp = PARTS / f"{tag}_{name}.parquet.tmp"
            pd.DataFrame(rows_).to_parquet(tmp, index=False, compression="zstd")
            tmp.replace(PARTS / f"{tag}_{name}.parquet")
        log(f"chunk {ci + 1}/{len(chunks)} ({len(chunk)} syms) events {len(ev_all)} trades {len(tr_all)} "
            f"dir {len(di_all)} in {time.time() - t0:.0f}s")  # fmt: skip


# ---------------------------------------------------------------- statistics


def iso_week(d: np.ndarray) -> np.ndarray:
    out = np.empty(len(d), dtype=np.int64)
    cache: dict[int, int] = {}
    for i, x in enumerate(d):
        x = int(x)
        w = cache.get(x)
        if w is None:
            y, wk, _ = date(x // 10000, x // 100 % 100, x % 100).isocalendar()
            w = cache[x] = y * 100 + wk
        out[i] = w
    return out


def cluster_t_mean(y: np.ndarray, groups: np.ndarray) -> float:
    """평균 ≠ 0 의 군집 강건 t (CR1)."""
    n = len(y)
    if n < 3:
        return NAN
    u = y - y.mean()
    _, inv = np.unique(groups, return_inverse=True)
    g_sum = np.bincount(inv, weights=u)
    G = len(g_sum)
    if G < 2:
        return NAN
    var = (g_sum**2).sum() / n**2 * G / (G - 1)  # 절편만 있는 모형: (n−1)/(n−k) = 1
    return float(y.mean() / math.sqrt(var)) if var > 0 else NAN


def cluster_t_diff(y: np.ndarray, d: np.ndarray, groups: np.ndarray) -> tuple[float, float]:
    """y = a + b·d 의 b 와 군집 강건 t (CR1, 소표본 보정 G/(G−1)·(n−1)/(n−k))."""
    n = len(y)
    X = np.column_stack([np.ones(n), d.astype(float)])
    xtx = X.T @ X
    if n < 4 or abs(np.linalg.det(xtx)) < 1e-12:
        return NAN, NAN
    bread = np.linalg.inv(xtx)
    beta = bread @ X.T @ y
    u = y - X @ beta
    _, inv = np.unique(groups, return_inverse=True)
    G = inv.max() + 1
    s = np.zeros((G, 2))
    np.add.at(s, inv, X * u[:, None])
    meat = s.T @ s
    V = bread @ meat @ bread * G / (G - 1) * (n - 1) / (n - 2)
    se = math.sqrt(V[1, 1]) if V[1, 1] > 0 else NAN
    return float(beta[1]), float(beta[1] / se) if se == se and se > 0 else NAN


def per_trade_t(y: np.ndarray) -> float:
    if len(y) < 3 or y.std(ddof=1) == 0:
        return NAN
    return float(y.mean() / (y.std(ddof=1) / math.sqrt(len(y))))


FILLED = ("filled", "filled_at_limit", "filled_queue_hold")
PRIMARY = [(r, "base", x) for r in ("E1", "E2", "E3") for x in ("X0", "X1", "X2")]
N_PRIMARY = len(PRIMARY)


def variant_stats(df: pd.DataFrame, col: str = "net") -> dict:
    sig = df[df["status"] != "skip_open"]
    att = sig[~sig["status"].isin(["no_bar"])]
    fil = sig[sig[col].notna()] if col in sig else sig.iloc[0:0]
    y = fil[col].to_numpy(float) if len(fil) else np.array([])
    out = {
        "signals": len(sig), "skip_open": int((df["status"] == "skip_open").sum()),
        "queue_fail": int((att["status"] == "queue_fail").sum()),
        "queue_fail_rate": float((att["status"] == "queue_fail").mean()) if len(att) else NAN,
        "invalid_anchor": int((sig["status"] == "invalid_anchor").sum()),
        "exit_fail": int(sig["status"].astype(str).str.startswith("exit_").sum()),
        "n": len(y),
    }  # fmt: skip
    if len(y) == 0:
        return out
    T = fil["T"].to_numpy()
    out.update({
        "win": float((y > 0).mean()), "mean": float(y.mean()), "median": float(np.median(y)),
        "meanR": float(fil["netR"].mean()), "medianR": float(fil["netR"].median()),
        "t_trade": per_trade_t(y), "t_date": cluster_t_mean(y, T), "t_week": cluster_t_mean(y, iso_week(T)),
        "t_week_R": cluster_t_mean(fil["netR"].to_numpy(float), iso_week(T)),
        "mean_stress": float(fil["net_stress"].mean()),
        "gross_raw_mean": float(fil["gross_raw"].mean()) if "gross_raw" in fil else NAN,
        "gross_raw_median": float(fil["gross_raw"].median()) if "gross_raw" in fil else NAN,
        "t_week_stress": cluster_t_mean(fil["net_stress"].to_numpy(float), iso_week(T)),
        "mfeR_med": float(fil["mfeR"].median()), "mfeR_p90": float(fil["mfeR"].quantile(0.9)),
        "maeR_med": float(fil["maeR"].median()), "maeR_p90": float(fil["maeR"].quantile(0.9)),
        "p01": float(np.quantile(y, 0.01)), "p05": float(np.quantile(y, 0.05)), "p25": float(np.quantile(y, 0.25)),
        "p75": float(np.quantile(y, 0.75)), "p95": float(np.quantile(y, 0.95)), "p99": float(np.quantile(y, 0.99)),
        "mean_ex_top1": float(np.sort(y)[: max(1, int(len(y) * 0.99))].mean()),
        "R_pct_med": float(fil["R_pct"].median()), "R_le_8pct": float((fil["R_pct"] <= 0.08).mean()),
        "entry_value_med": float(fil["entry_value"].median()), "entry_value_p25": float(fil["entry_value"].quantile(0.25)),
        "held_med": float(fil["held"].median()),
        "sr": float(y.mean() / y.std(ddof=1)) if len(y) > 2 and y.std(ddof=1) > 0 else NAN,
        "skew": float(pd.Series(y).skew()), "kurt": float(pd.Series(y).kurt() + 3.0),
    })  # fmt: skip
    return out


def deflated_sharpe(stats: list[dict]) -> list[float]:
    """Bailey & López de Prado(2014) DSR: N 개 시행의 SR 분산으로 기대 최대 SR(SR0)을 잡고 왜도·첨도로 보정."""
    srs = np.array([s.get("sr", NAN) for s in stats], dtype=float)
    ok = np.isfinite(srs)
    N = int(ok.sum())
    if N < 2:
        return [NAN] * len(stats)
    var = srs[ok].var(ddof=1)
    nd = NormalDist()
    gamma = 0.5772156649
    sr0 = math.sqrt(var) * ((1 - gamma) * nd.inv_cdf(1 - 1 / N) + gamma * nd.inv_cdf(1 - 1 / (N * math.e)))
    out = []
    for s in stats:
        sr, n = s.get("sr", NAN), s.get("n", 0)
        if not (sr == sr) or n < 3:
            out.append(NAN)
            continue
        den = 1 - s["skew"] * sr + (s["kurt"] - 1) / 4 * sr**2
        out.append(nd.cdf((sr - sr0) * math.sqrt(n - 1) / math.sqrt(den)) if den > 0 else NAN)
    return out


def load_parts(name: str) -> pd.DataFrame:
    files = sorted(p for p in PARTS.glob(f"[0-9][0-9][0-9]_{name}.parquet"))
    return pd.concat([pd.read_parquet(f) for f in files], ignore_index=True)


def fmt_pct(x: float) -> str:
    return "—" if not (x == x) else f"{x * 100:+.2f}%"


def cmd_report(_: argparse.Namespace) -> None:
    tr = load_parts("trades")
    ev = load_parts("events")
    di = load_parts("direction")
    log(f"trades rows {len(tr):,} · events {len(ev):,} · direction rows {len(di):,}")
    pop = load_parts("pop")
    popsum = pop.groupby("period")[["liquid_days", "plus5_days", "events"]].sum()
    print("\n## population (유동 종목-세션 · +5% 세션 · +10% 사건)\n" + popsum.to_string())
    rep = OUT / "report"
    rep.mkdir(exist_ok=True)
    # ---- events descriptive
    evs = ev.groupby("period").agg(
        n=("T", "size"), closed_ul=("closed_ul", "mean"), touched_ul=("s_ul", lambda s: (s >= 0).mean()),
        hi15=("s_hi15", lambda s: (s >= 0).mean()), hi20=("s_hi20", lambda s: (s >= 0).mean()),
        e1=("s_e1", lambda s: (s >= 0).mean()), e3=("s_e3", lambda s: (s >= 0).mean()),
        close_r_med=("close_r", "median"), first10_slot_med=("s_hi10", "median"),
    )  # fmt: skip
    evs.to_csv(rep / "events_summary.csv")
    print("\n## events\n" + evs.to_string())
    # ---- trading variants
    rows = []
    configs = []
    for (rule, arm, xr), g in tr.groupby(["rule", "arm", "exit"]):
        for per, gp in g.groupby("period"):
            s = variant_stats(gp, "net")
            s.update(rule=rule, arm=arm, exit=xr, period=per, cost="1tick")
            rows.append(s)
            if arm == "base":
                s2 = variant_stats(gp.assign(net=gp["net_stress"]), "net")
                s2.update(rule=rule, arm="stress3tick", exit=xr, period=per, cost="3tick")
                rows.append(s2)
    res = pd.DataFrame(rows)
    for per in ("DEV", "VAL"):
        m = res["period"] == per
        res.loc[m, "dsr"] = deflated_sharpe(res[m].to_dict("records"))
    nd = NormalDist()
    res["p_one_sided"] = [1 - nd.cdf(t) if t == t else NAN for t in res["t_week"]]
    res["p_bonf9"] = (res["p_one_sided"] * N_PRIMARY).clip(upper=1.0)
    res.to_csv(rep / "variants.csv", index=False)
    # verdicts (사전등록 §11)
    verdicts = []
    for rule, arm, xr in PRIMARY:
        d = res[(res.rule == rule) & (res.arm == arm) & (res.exit == xr) & (res.period == "DEV")]
        v = res[(res.rule == rule) & (res.arm == arm) & (res.exit == xr) & (res.period == "VAL")]
        vs = res[(res.rule == rule) & (res.arm == "stress3tick") & (res.exit == xr) & (res.period == "VAL")]
        if d.empty or v.empty:
            verdicts.append((rule, xr, "no data"))
            continue
        d, v, vs = d.iloc[0], v.iloc[0], vs.iloc[0]
        a_ = d["n"] >= 200 and v["n"] >= 200
        b_ = d.get("mean", -1) > 0 and d.get("meanR", -1) > 0 and d.get("t_week", 0) >= 2.0
        c_ = v.get("mean", -1) > 0 and v.get("meanR", -1) > 0 and v.get("t_week", 0) >= 2.54
        dd = vs.get("mean", -1) > 0
        if xr == "X0":
            verdict = "reference"
        elif a_ and b_ and c_ and dd:
            verdict = "CANDIDATE"
        elif d.get("mean", -1) > 0 and v.get("mean", -1) > 0 and d.get("t_week", 0) >= 1 and v.get("t_week", 0) >= 1:
            verdict = "HOLD"
        else:
            verdict = "FAIL"
        verdicts.append((rule, xr, verdict))
    vd = pd.DataFrame(verdicts, columns=["rule", "exit", "verdict"])
    vd.to_csv(rep / "verdicts.csv", index=False)
    show = ["rule", "arm", "exit", "period", "signals", "n", "queue_fail_rate", "win", "gross_raw_mean", "mean", "median", "meanR",
            "t_trade", "t_date", "t_week", "mean_stress", "mfeR_med", "maeR_med", "R_pct_med", "R_le_8pct",
            "entry_value_med", "held_med", "dsr", "p_bonf9"]  # fmt: skip
    with pd.option_context("display.width", 250, "display.max_columns", 40, "display.float_format", "{:.4f}".format):
        print("\n## variants\n" + res[show].to_string(index=False))
        print("\n## verdicts\n" + vd.to_string(index=False))
    # ---- by year / board (primary)
    base = tr[(tr["arm"] == "base") & tr["net"].notna()].copy()
    base["year"] = base["T"] // 10000
    by = []
    for keys, g in base.groupby(["rule", "exit", "year"]):
        y = g["net"].to_numpy(float)
        by.append(dict(zip(["rule", "exit", "year"], keys), n=len(y), mean=y.mean(), median=np.median(y),
                       meanR=g["netR"].mean(), t_week=cluster_t_mean(y, iso_week(g["T"].to_numpy()))))  # fmt: skip
    pd.DataFrame(by).to_csv(rep / "by_year.csv", index=False)
    bb = []
    for keys, g in base.groupby(["rule", "exit", "period", "board"]):
        y = g["net"].to_numpy(float)
        bb.append(dict(zip(["rule", "exit", "period", "board"], keys), n=len(y), mean=y.mean(), median=np.median(y),
                       meanR=g["netR"].mean(), t_week=cluster_t_mean(y, iso_week(g["T"].to_numpy()))))  # fmt: skip
    pd.DataFrame(bb).to_csv(rep / "by_board.csv", index=False)
    x2 = base[base["exit"] == "X2"]
    x2.groupby(["rule", "period"])["reason"].value_counts(normalize=True).rename("share").to_csv(rep / "x2_reasons.csv")
    e2 = base[base["rule"] == "E2"]
    e2.groupby(["exit", "period", "after_hi10"])["net"].agg(["size", "mean", "median"]).to_csv(rep / "e2_after_hi10.csv")
    with pd.option_context("display.width", 250, "display.float_format", "{:.4f}".format):
        print("\n## by year\n" + pd.DataFrame(by).to_string(index=False))
        print("\n## by board\n" + pd.DataFrame(bb).to_string(index=False))
    direction_report(di, rep)


DIR_FEATURES = {
    "A": [("t_dec", "q"), ("gap", "q"), ("vol_pace", "q"), ("rvol_bar", "q"), ("vwap_dist", "q"), ("clv_so_far", "q"),
          ("ul_touched", "b"), ("gain_dec", "q"), ("ret20_pre", "q"), ("ul_cnt_60", "c"), ("board", "k"), ("log_tv20", "q")],
    "B": [("clv_am", "q"), ("ul_touch_am", "c"), ("ul_unlock_am", "c"), ("vwap_dist_noon", "q"), ("gain_noon", "q"),
          ("t_touch10", "q")],
}  # fmt: skip


def bucketize(x: pd.Series, kind: str, cuts: np.ndarray | None) -> pd.Series:
    if kind == "q":
        return pd.Series(np.searchsorted(cuts, x.to_numpy(float), side="right"), index=x.index).where(x.notna())
    if kind == "b":
        return x.astype(float)
    if kind == "c":
        return x.clip(upper=2).astype(float)
    return (x == "KOSDAQ").astype(float)  # board: 1 = KOSDAQ


def direction_report(di: pd.DataFrame, rep: Path) -> None:
    di = di[di["r5"].notna()].copy()
    di["up"] = di["up"].astype(float)
    di["up_close"] = (di["r5_close"] > 0).astype(float)
    di["week"] = iso_week(di["T"].to_numpy())
    tests, buckets = [], []
    for clock, feats in DIR_FEATURES.items():
        d = di[di["clock"] == clock]
        for per in ("DEV", "VAL"):
            p = d[d["period"] == per]
            buckets.append({"clock": clock, "feature": "_all", "period": per, "bucket": -1, "n": len(p),
                            "p_up": p["up"].mean(), "mean_r5": p["r5"].mean(), "median_r5": p["r5"].median()})  # fmt: skip
        dev = d[d["period"] == "DEV"]
        for feat, kind in feats:
            cuts = np.nanquantile(dev[feat].to_numpy(float), [0.2, 0.4, 0.6, 0.8]) if kind == "q" else None
            for per in ("DEV", "VAL"):
                p = d[d["period"] == per]
                bk = bucketize(p[feat], kind, cuts)
                for b, gb in p.groupby(bk):
                    buckets.append({"clock": clock, "feature": feat, "period": per, "bucket": b, "n": len(gb),
                                    "p_up": gb["up"].mean(), "mean_r5": gb["r5"].mean(), "median_r5": gb["r5"].median(),
                                    "p_up_close": gb["up_close"].mean()})  # fmt: skip
                top, bot = bk.max(), bk.min()
                sel = bk.isin([top, bot])
                dd = (bk[sel] == top).to_numpy()
                diff, z = cluster_t_diff(p.loc[sel, "up"].to_numpy(float), dd, p.loc[sel, "week"].to_numpy())
                diff2, z2 = cluster_t_diff(p.loc[sel, "up_close"].to_numpy(float), dd, p.loc[sel, "week"].to_numpy())
                tests.append({"clock": clock, "feature": feat, "period": per, "top": top, "bottom": bot,
                              "n_top": int(dd.sum()), "n_bottom": int((~dd).sum()), "delta_p_up": diff, "z_week": z,
                              "delta_p_up_close": diff2, "z_week_close": z2})  # fmt: skip
    tdf = pd.DataFrame(tests)
    dev = tdf[tdf["period"] == "DEV"].copy()
    dev["abs_z"] = dev["z_week"].abs()
    chosen = dev[dev["abs_z"] >= 3.0].sort_values("abs_z", ascending=False).head(3)
    tdf["dev_selected"] = tdf.set_index(["clock", "feature"]).index.isin(chosen.set_index(["clock", "feature"]).index)
    val_pass = []
    for _, r in chosen.iterrows():
        v = tdf[(tdf.clock == r.clock) & (tdf.feature == r.feature) & (tdf.period == "VAL")].iloc[0]
        ok = (np.sign(v["delta_p_up"]) == np.sign(r["delta_p_up"])) and abs(v["z_week"]) >= 2.13 and \
            np.sign(v["z_week"]) == np.sign(r["z_week"])
        val_pass.append((r.clock, r.feature, ok))
    tdf["val_pass"] = [next((ok for c, f, ok in val_pass if c == row.clock and f == row.feature), None)
                       for row in tdf.itertuples()]  # fmt: skip
    tdf.to_csv(rep / "direction_tests.csv", index=False)
    pd.DataFrame(buckets).to_csv(rep / "direction_buckets.csv", index=False)
    with pd.option_context("display.width", 250, "display.float_format", "{:.4f}".format):
        print("\n## direction tests\n" + tdf.to_string(index=False))
        b = pd.DataFrame(buckets)
        print("\n## direction baseline\n" + b[b.feature == "_all"].to_string(index=False))


# ---------------------------------------------------------------- survivorship (사전등록 §9)


def cmd_survivorship(_: argparse.Namespace) -> None:
    con = open_archive()
    present = {
        s[1:]
        for (s,) in con.execute(
            "select s.symbol from symbols s join coverage c on c.symbol=s.symbol and c.timeframe='5m' "
            "where s.instrument='ST'"
        )
    }
    syms = con.execute("select symbol,name,market,last_ts from krx_symbols").fetchall()
    t0 = ts_of(20210501)
    rows = []
    for code, name, mkt, last_ts in syms:
        if not re.fullmatch(r"[0-9A-Z]{5}0", code or "") or (name and "스팩" in name):
            continue
        r = con.execute(
            "select ts,open,high,low,close,value_krw from krx_daily where symbol=? and ts>=? order by ts", (code, t0)
        ).fetchall()
        if len(r) < 25:
            continue
        a = np.asarray([(x[0], x[1], x[2], x[3], x[4], np.nan if x[5] is None else x[5]) for x in r], dtype=float)
        d = np.array([ymd(datetime.fromtimestamp(int(t), KST).date()) for t in a[:, 0]])
        o, h, c, val = a[:, 1], a[:, 2], a[:, 4], a[:, 5]
        base = np.r_[np.nan, c[:-1]]
        with np.errstate(all="ignore"):
            art = (h / base > 1.31) | (c / base < 0.69) | (c / base > 1.31) | (c <= 0)
            val20 = pd.Series(val).rolling(20, min_periods=18).mean().shift(1).to_numpy()
            ev = (h / base >= 1.10) & ~art & (base >= MIN_BASE) & (val20 >= MIN_TV) & (d >= 20210820) & (d <= LAST_FULL)
        for i in np.flatnonzero(ev):
            o1 = o[i + 1] / c[i] - 1 if i + 1 < len(c) and not art[i + 1] else np.nan
            ok5 = i + 5 < len(c) and not art[i + 1 : i + 6].any()
            r5 = c[i + 5] / c[i] - 1 if ok5 else np.nan
            rows.append({"code": code, "name": name, "board": mkt, "T": int(d[i]), "period": period_of(int(d[i])),
                         "present_5m": code in present, "o1": o1, "r5_close": r5,
                         "delisted": bool(last_ts and last_ts < ts_of(20260825))})  # fmt: skip
    df = pd.DataFrame(rows)
    df.to_parquet(OUT / "survivorship.parquet", index=False, compression="zstd")
    summ = df.groupby(["period", "present_5m"]).agg(
        n=("T", "size"), o1_mean=("o1", "mean"), o1_median=("o1", "median"),
        r5_mean=("r5_close", "mean"), r5_median=("r5_close", "median"), delisted=("delisted", "mean"),
    )  # fmt: skip
    share = df.groupby("period")["present_5m"].apply(lambda s: 1 - s.mean()).rename("absent_share")
    (OUT / "report").mkdir(exist_ok=True)
    summ.to_csv(OUT / "report" / "survivorship.csv")
    print(summ.to_string())
    print(share.to_string())


# ---------------------------------------------------------------- main


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("context")
    b = sub.add_parser("build")
    b.add_argument("--part", type=int, default=0)
    b.add_argument("--nparts", type=int, default=1)
    b.add_argument("--symbols", default="")
    sub.add_parser("survivorship")
    sub.add_parser("report")
    a = ap.parse_args()
    {"context": cmd_context, "build": cmd_build, "report": cmd_report, "survivorship": cmd_survivorship}[a.cmd](a)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
