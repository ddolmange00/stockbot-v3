"""R1·R2 모집단 — 국장 보통주만(사전등록 `docs/research/2026-10-12-r1-r2-surge-watchlist/PREREGISTRATION.md` §0).

KIS 종목 마스터 전 그룹(`data/state/symbol_dictionary.json` KR `rows`, kind)에서 `STOCK` 만 남기고, 거기 없는 종목(과거·상폐·새 상장)은 심볼 마스터
(`lake/canonical/symbol_master`, kis) `INSTRUMENT_CLASS` 가 `STOCK` 이면 남긴다. 6자리 끝 0 필터는 그 위에 건다.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

import pandas as pd
import pyarrow.dataset as ds

REPO = Path(__file__).resolve().parents[2]
DICT = REPO / "data/state/symbol_dictionary.json"
MASTER = REPO / "data/lake/canonical/symbol_master/market=KR"
COMMON = re.compile(r"[0-9A-Z]{5}0")
# 클래스 없는 종목(KIS 마스터·심볼 마스터 모두 분류 없음)의 결정 — 리드 97 10-12, lake instrument_reference·analysis_universe 이름 확인:
# 9xxxxx = 해외주식·DR 취급(950110 SBI핀테크솔루션즈 확인, 나머지 추정), 140910 에이리츠 · 204210 스타에스엠리츠 = 리츠.
NO_CLASS_REIT = frozenset({"140910", "204210"})
# 이름 원천이 없어 남기는 13개 — '13개 제외' 민감도 대상(초기 ETF·ETN 코드대와 겹침, 추정).
NO_CLASS_UNNAMED = frozenset({"090970", "090980", "091000", "092630", "099210", "099340", "099350", "119250", "138440",
                              "153360", "155900", "159650", "172580"})


def _master_classes() -> pd.DataFrame:
    """심볼 마스터의 (6자리 코드, 클래스) — 종목 id 마다 가장 최근 유효 행."""
    frames = []
    for part in sorted(MASTER.glob("period=*")):
        cur = part / "CURRENT"
        if cur.exists():
            frames.append(ds.dataset(part / f"gen-{cur.read_text().strip()}", format="parquet").to_table().to_pandas())
    m = pd.concat(frames, ignore_index=True)
    m = m[m["provider_id"] == "kis"]
    tick = (m[(m["namespace"] == "KRX") & (m["record_kind"] == "LISTING")]
            .sort_values("valid_from_ns").groupby("instrument_id").tail(1).set_index("instrument_id")["alias"])
    cls = (m[m["namespace"] == "INSTRUMENT_CLASS"].sort_values("valid_from_ns").groupby("instrument_id").tail(1)
           .set_index("instrument_id")["alias"])
    out = pd.DataFrame({"ticker": tick}).join(cls.rename("cls"))
    return out.dropna(subset=["ticker"]).drop_duplicates("ticker", keep="last").set_index("ticker")


def classify(tickers: list[str]) -> pd.DataFrame:
    """종목마다 (keep, why). why = KIS_STOCK · KIS_<kind>(제외) · MASTER_STOCK(사전 밖, 심볼 마스터 STOCK) · MASTER_<cls>(제외) · NO_CLASS
    (둘 다 없음 — 남기되 따로 셈) · NOT_COMMON6(6자리 끝 0 아님, 제외)."""
    d = json.loads(DICT.read_text(encoding="utf-8"))["markets"]["KR"]["rows"]
    mc = _master_classes()
    rows = []
    for t in sorted(set(tickers)):
        name = (d.get(t) or [None])[0]
        if not COMMON.fullmatch(t):
            rows.append((t, name, False, "NOT_COMMON6"))
        elif t in d:
            kind = d[t][3]
            rows.append((t, name, kind == "STOCK", "KIS_STOCK" if kind == "STOCK" else f"KIS_{kind}"))
        elif t in mc.index and isinstance(mc.at[t, "cls"], str):
            c = mc.at[t, "cls"]
            rows.append((t, name, c == "STOCK", "MASTER_STOCK" if c == "STOCK" else f"MASTER_{c}"))
        elif t.startswith("9"):
            rows.append((t, name, False, "NO_CLASS_FOREIGN"))
        elif t in NO_CLASS_REIT:
            rows.append((t, name, False, "NO_CLASS_REIT"))
        else:
            rows.append((t, name, True, "NO_CLASS"))
    out = pd.DataFrame(rows, columns=["ticker", "name", "keep", "why"]).set_index("ticker")
    out["spac"] = out["name"].fillna("").str.contains("스팩")
    out["unnamed13"] = out.index.isin(NO_CLASS_UNNAMED)
    return out


def report(cls: pd.DataFrame) -> dict:
    """결과 전에 리드에게 보낼 모집단 보고(건수·제외 종목·클래스 없음 종목·스팩 수)."""
    return {
        "tickers": int(len(cls)),
        "kept": int(cls["keep"].sum()),
        "by_why": cls["why"].value_counts().to_dict(),
        "excluded": cls[~cls["keep"]].reset_index()[["ticker", "name", "why"]].to_dict("records"),
        "no_class": cls[cls["why"] == "NO_CLASS"].index.tolist(),
        "spac_kept": int((cls["keep"] & cls["spac"]).sum()),
        "unnamed13_kept": int((cls["keep"] & cls["unnamed13"]).sum()),
    }
