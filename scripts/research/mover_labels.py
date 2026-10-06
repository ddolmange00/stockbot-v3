"""MEA-17 급등주 라벨 원장 — 결정 세션마다 그 뒤에 무엇이 일어났는지(상한가·+30/50%·+100%·+200%)를 적는다.

라벨 정의는 `plan/MEA.md` MEA-17 이 측정 전에 고정했다(2026-10-06). 이 스크립트는 그 정의를 구현할 뿐 바꾸지 않는다.

    .venv/Scripts/python.exe scripts/research/mover_labels.py build --market KR
    .venv/Scripts/python.exe scripts/research/mover_labels.py rates --market KR

* 가격 = lake D1 의 기업행위 조정 뷰(`stockcore.bars_view_panel`, 단절 `cuts` 는 세그먼트로 — 창이 단절을 건너면 라벨 없음).
  패널 읽기·보통주 필터는 `acc_factor_search.py` 의 것을 그대로 쓴다.
* 결정 세션 T = 그 종가까지 안다(KR 07:00·US 21:00 스캔은 직전 완료봉까지 읽는다). 라벨은 T+1 부터.
* KR 상한가: 가격제한폭 = 2015-06-15 부터 30%, 그 전 15%. 조정 뷰에는 원래 호가단위가 없어서 "상한가 마감" =
  종가 ÷ 전일 종가 ≥ (1 + 제한폭) − 0.01 로 판정한다(호가단위 내림은 0.5%p 를 넘지 않는다 — 실제 상한가 마감은 전부
  잡히고, 제한폭 1%p 아래에서 끝난 날이 섞일 수 있다. 근접 마감 포함을 결과에 적는다).
* 창이 데이터 끝을 넘거나(아직 모름) 단절을 건너면 그 라벨은 비어 있다(0 이 아니다).

산출물 = data/research/mover-labels-2026-10-06/labels_<market>.parquet (git 밖).
"""

from __future__ import annotations

import argparse
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

OUT = REPO / "data" / "research" / "mover-labels-2026-10-06"
KR_LIMIT_30_FROM = pd.Timestamp("2015-06-15")
LIMIT_TOL = 0.01
#: (라벨, 창 세션 수, 기준) — 기준 "ul" = 상한가 마감, "close" = T+1 종가 배율, 그 밖 = 창 고가 최대 배율.
LABELS = {
    "KR": [("UL_D0", 1, "ul_close"), ("UL_TOUCH_D0", 1, "ul_touch"), ("UL_W1", 5, "ul_close"),
           ("UP30_W1", 5, 1.30), ("UP50_W1", 5, 1.50), ("UP100_M1", 20, 2.00), ("UP200_Q1", 60, 3.00)],
    "US": [("UP20_D0", 1, "close20"), ("UP30_W1", 5, 1.30), ("UP50_W1", 5, 1.50),
           ("UP100_M1", 20, 2.00), ("UP200_Q1", 60, 3.00)],
}  # fmt: skip


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def fwd_max(df: pd.DataFrame, n: int) -> pd.DataFrame:
    """T+1..T+n 의 최댓값(T 행에 둔다)."""
    return df[::-1].rolling(n, min_periods=n).max()[::-1].shift(-1)


def fwd_any(df: pd.DataFrame, n: int) -> pd.DataFrame:
    return fwd_max(df.astype(np.float32), n)


def build(market: str) -> Path:
    end = pd.Timestamp.today().strftime("%Y-%m-%d")
    ids = afs.common_filter(market, afs.lake_instruments(market))
    log(f"{market}: {len(ids)} instruments")
    p = afs.read_panel(market, ids, end)
    c, h, seg, tv = p["close"], p["high"], p["seg"], p["turnover"]
    sessions = c.index
    out: dict[str, pd.DataFrame] = {}
    up1 = c / c.shift(1)  # 그날 종가 ÷ 전일 종가(그날 행)
    hi1 = h / c.shift(1)
    if market == "KR":
        lim = pd.Series(np.where(sessions >= KR_LIMIT_30_FROM, 1.30, 1.15), index=sessions)
        ul_close = up1.ge(lim - LIMIT_TOL, axis=0).where(up1.notna())
        ul_touch = hi1.ge(lim - LIMIT_TOL, axis=0).where(hi1.notna())
    for name, n, rule in LABELS[market]:
        # 창 T..T+n 이 한 세그먼트이고 끝까지 데이터가 있어야 한다.
        ok = seg.eq(seg.shift(-n)) & c.notna()
        if rule == "ul_close":
            v = fwd_any(ul_close, n) if n > 1 else ul_close.shift(-1).astype(np.float32)
        elif rule == "ul_touch":
            v = ul_touch.shift(-1).astype(np.float32)
        elif rule == "close20":
            v = (up1.shift(-1) >= 1.20).astype(np.float32).where(up1.shift(-1).notna())
        else:
            v = (fwd_max(h, n) / c >= rule).astype(np.float32).where(fwd_max(h, n).notna())
        out[name] = v.where(ok)
    turnover20 = tv.rolling(20, min_periods=18).mean()
    long = pd.DataFrame({
        "instrument": np.repeat(c.columns.values[None, :], len(sessions), axis=0).ravel(),
        "T": np.repeat(sessions.strftime("%Y%m%d").astype(int).values, c.shape[1]),
        "close": c.to_numpy(np.float32).ravel(),
        "turnover20": turnover20.to_numpy(np.float64).ravel(),
        **{k: v.to_numpy(np.float32).ravel() for k, v in out.items()},
    })  # fmt: skip
    long = long[np.isfinite(long["close"])]
    for k in out:
        long[k] = long[k].map({1.0: True, 0.0: False}).astype("boolean")
    OUT.mkdir(parents=True, exist_ok=True)
    path = OUT / f"labels_{market}.parquet"
    long.to_parquet(path, index=False, compression="zstd")
    log(f"{market}: {len(long):,} instrument-sessions → {path}")
    return path


def rates(market: str) -> None:
    df = pd.read_parquet(OUT / f"labels_{market}.parquet")
    floor = afs.MIN_TURNOVER[market]
    liquid = df[(df["turnover20"] >= floor) & (df["close"] >= afs.MIN_PRICE[market])]
    names = [n for n, _, _ in LABELS[market]]
    liquid = liquid.assign(year=liquid["T"] // 10000)
    tab = liquid.groupby("year")[names].agg(lambda s: f"{int(s.sum())}/{s.notna().sum()}")
    print(f"{market} 유동성 하한 {floor:,.0f}·최저가 {afs.MIN_PRICE[market]} — 연도별 사건 수/판정 가능 종목-세션 수")
    print(tab.to_string())
    print("전체 기저율:", {n: round(float(liquid[n].mean()), 5) for n in names})


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("build", "rates"))
    ap.add_argument("--market", choices=("KR", "US"), required=True)
    a = ap.parse_args()
    build(a.market) if a.step == "build" else rates(a.market)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
