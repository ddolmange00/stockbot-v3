"""E1 후보 파일 — scan-setups 결과와 전조 규칙에서 `l2_candidates.v1` 을 만든다(하네스 `stock-research l2-daily` 입력).

사전등록: docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md (v2, PM 10-11 방향 변경 반영). 이 스크립트는 그 문서를
구현할 뿐 바꾸지 않는다. 수익은 계산하지 않는다(체결·관리·비용은 하네스, Rust).

    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_candidates.py scan  --market KR   # 설치본 scan-setups, 구간별(읽기 전용)
    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_candidates.py build --market KR   # 후보 파일 + 요약

* 모집단 = scan-setups members(판정한 lane) 중 보통주(6자 코드 끝 0)·실거래 종가 ≥ 1,000원·20세션 평균 거래대금 ≥ 10억원.
* 카탈로그 = scan-setups 의 (셋업, 타이밍) 쌍 중 러너가 후보로 만드는 행(STR-31 §1 candidate-shaped: READY ∧ 근접 ∧
  관측 전용 아님 — C5 포함)만, 그 행의 E·X 그대로(변형 없음). 진입은 STR-31 §4 커널의 일봉 근사: T1·T2·T5 → LINE_CROSS
  (DAY LIMIT ⌊E(1+chase)⌋, chase = §2 패키지 값) · T3 → T3_NEXT_SESSION · T4 → LIMIT_AT_LINE · T6 → T6_ONE_SHOT, 대기 5세션.
* 앵커 연구 = BASE(러너 두 검출기 T 발화) · C6(급등일 저가 포함) · P1/P2(전조 all1/all2, 오늘 뷰에서 mover_features 정의로
  재계산) × 트리거 3 × 앵커 2~3.
* 같은 집합·같은 종목은 마지막으로 남긴 후보로부터 20세션 안 재신호를 버린다(mover_management_sim 과 같은 규칙).
* 무작위 대조 R0 = 같은 결정일에 집합 후보 수만큼 모집단에서 무작위(seed 20261011): 앵커 연구 집합은 같은 트리거·앵커(A1·A2),
  카탈로그 쌍은 N1·A2(다음 시가·2세션 저가 — 셋업 구조가 없는 종목의 공통 앵커).

산출물 = data/research/l2-e1/ (git 밖) — `--out` 으로 다른 폴더(E1′ = data/research/l2-e1p, 사전등록 v2.3 §10-6).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

OUT = REPO / "data" / "research" / "l2-e1"
SCAN_EXE = Path(r"C:\stock\bin\stock-analysis.exe")
PREREG = "docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md"
SEED = 20261011
COOLDOWN = 20
WINDOW = 5  # 미체결 시나리오 TTL 5거래일(STRATEGY §4, STR-31 §2 expiry) — 카탈로그 대기
READY_ATR = 0.5  # setups::READY_ATR — STR-31 §1 candidate-shaped 근접
CATALOG_CHASE = 0.05  # 규칙 .2·.3 의 setups::CHASE_CAP — within_reach 의 돌파형 상한(근접 판정용, 주문 상한 아님)
RULE_PACKAGE_CHASE = 4  # 규칙 .4 부터 근접 상한 = 쌍의 패키지 추격 상한, T3 에도(rule-4-definitions.md §2-4)
# 앵커 연구 A3 = 급등일 저가(사전등록 §3 (b)). 규칙 .3 까지는 C6 무효화선이 곧 급등일 저가였고, .4 부터 C6 의 X 는 지지존
# 하단·직전 스윙 저점 중 깊은 쪽이라 스캔 출력의 `surge_low` 열(검출기의 급등일 저가)을 읽는다 — 없으면 멈춘다(사전등록 §10-8).
RULE_SURGE_COLUMN = 4
MIN_TURNOVER = {"KR": 1.0e9}
MIN_PRICE = {"KR": 1000.0}
FIRST_DECISION = {"KR": 20110103}
CHUNK = 500
SESSIONS_BACK = 4_000
NOTE = ""  # --note (build 요약의 scan_note)
ENGINE_COMMIT = ""  # --engine-commit: 설치본이 아닌 빌드로 스캔할 때 그 소스 커밋(본선 sha)
# 전조 규칙(사전등록 §3, mover_management_sim.entry_sets() 의 all1·all2 그대로)
PRECURSORS = {
    "P1": (("dd_h60", "<=", -0.3387), ("ma60r", ">=", 0.1306)),
    "P2": (("dd_h20", "<=", -0.2372), ("ma20r", ">=", 0.06328)),
}
TRIGGERS = (("N1", "NEXT_OPEN", 1), ("PH", "PRIOR_HIGH_STOP", 3), ("RV", "REVERSAL_CLOSE", 3))
ANCHORS = (("A1", "LAST_N_LOW", 1), ("A2", "LAST_N_LOW", 2))
# STR-31 §4 일봉 근사: T1·T2·T5 = DAY LIMIT ⌊E(1+chase)⌋ · T3 = 확인 종가 다음 세션 · T4 = E 지정가 · T6 = 첫 세션 한 번
TIMING_TRIGGER = {
    "T1_OPEN_RANGE": "LINE_CROSS",
    "T2_LINE_CROSS": "LINE_CROSS",
    "T5_SIGNAL_BAR": "LINE_CROSS",
    "T3_CLOSE_CONFIRM": "T3_NEXT_SESSION",
    "T4_LIMIT_AT_LINE": "LIMIT_AT_LINE",
    "T6_AT_CLOSE": "T6_ONE_SHOT",
}
# STR-31 §2: 쌍 → 배포 패키지와 그 추격 상한(bp, T4 제외). 결정 c(정민님 2026-10-12, 계약 v1.14 - c): S04 1.5.1 · S10 1.0.1
# = 1.5.0 · 1.0.0 에서 A4(T2) · E2(T3)를 뺀 판 — 두 쌍은 어느 배포 패키지도 발굴하지 않으므로 후보를 만들지 않는다.
PACKAGES = {
    "S04_SWING_BREAKOUT@1.5.1": (300, [
        ("A1_52W_HIGH", "T2"), ("A2_BOX_BREAKOUT", "T2"), ("A3_CUP_HANDLE", "T2"), ("A3_VCP", "T2"),
        ("A3_DOUBLE_BOTTOM", "T2"), ("A3_FLAT_BASE", "T2"),
        ("A5_HIGH_TIGHT_FLAG", "T2"), ("A6_DONCHIAN_20", "T2"), ("A7_DONCHIAN_55", "T2"),
        ("A9_CONVERGING_LINES", "T2"), ("A5_HIGH_TIGHT_FLAG", "T3"), ("A8_STAGE2_WEEKLY", "T3")]),
    "S04_SWING_RETEST@1.0.0": (None, [("B1_PIVOT_RETEST", "T4"), ("B2_FLIP_RETEST", "T4")]),
    "S03S_SWING_PULLBACK_BUY@1.0.0": (100, [
        ("C2_EMA10_PULLBACK", "T4"), ("C2_EMA21_PULLBACK", "T4"), ("C3_SMA50_FIRST_TOUCH", "T4"),
        ("C4_SUPPORT_ZONE", "T4"), ("D1_BOX_BOTTOM", "T4"), ("D2_CONFLUENCE_ZONE", "T4"),
        ("C5_H2_PULLBACK", "T5")]),
    "S06_SWING_TREND_FOLLOW@1.0.0": (100, [("C6_SURGE_PULLBACK", "T4"), ("C1_HOLY_GRAIL", "T5")]),
    "S09_VALUE_PULLBACK_BUY@1.0.0": (100, [
        ("E3_CRR_RECLAIM", "T3"), ("E3_CRR_RECLAIM", "T6"), ("E4_RSI2_OVERSOLD", "T6"),
        ("D3_DOWNTREND_SUPPORT_LADDER", "T4")]),
    "S10_WYCKOFF_SPRING@1.0.1": (150, [("E1_SPRING", "T3")]),
    "S07_EVENT_GAP_FILL@1.1.0": (150, [("F3_GAPDOWN_RECLAIM", "T6")]),
    "S08_EVENT_CONTINUATION@1.1.0": (300, [("F1_EPISODIC_PIVOT", "T1"), ("F2_POST_GAP_PULLBACK", "T4")]),
}
# 대체된 판(결정 c) — 측정이 이 키로 표 행을 쓰면 배포된 새 판이 그 행을 읽지 못한다(priority_row_missing, 2026-10-12
# E1' 표가 깨뜨린 것과 같은 모양). 어느 키든 여기 있으면 멈춘다.
SUPERSEDED = {"S04_SWING_BREAKOUT@1.5.0": "S04_SWING_BREAKOUT@1.5.1", "S10_WYCKOFF_SPRING@1.0.0": "S10_WYCKOFF_SPRING@1.0.1",
              # lead 46 C3 review 3 (a): PB-EVT under the playbook PM
              "S07_EVENT_GAP_FILL@1.0.0": "S07_EVENT_GAP_FILL@1.1.0",
              "S08_EVENT_CONTINUATION@1.0.0": "S08_EVENT_CONTINUATION@1.1.0"}
if SUPERSEDED.keys() & PACKAGES.keys():
    raise SystemExit(f"PACKAGES 가 대체된 판을 쓴다: {sorted(SUPERSEDED.keys() & PACKAGES.keys())} — 배포 판 {SUPERSEDED}")
PAIR_PACKAGE = {pair: (pkg, chase) for pkg, (chase, pairs) in PACKAGES.items() for pair in pairs}
# STR-31 §5: 하네스 v1(단일 트랜치)로 자기 기대값이 안 나오는 쌍 — S04 1.5.1 T2 전부(스타터) · C4 · D2 · D3(사다리)
LADDER_DEPENDENT = {pair for pair in PACKAGES["S04_SWING_BREAKOUT@1.5.1"][1] if pair[1] == "T2"} | {
    ("C4_SUPPORT_ZONE", "T4"), ("D2_CONFLUENCE_ZONE", "T4"), ("D3_DOWNTREND_SUPPORT_LADDER", "T4")}


def within_reach(timing: str, entry: np.ndarray, x: np.ndarray, close: np.ndarray, atr: np.ndarray,
                 chase: np.ndarray | float = CATALOG_CHASE, t3_cap: bool = False) -> np.ndarray:
    """`setups::within_reach` 그대로 — STR-31 §1 candidate-shaped = READY ∧ 이것 ∧ 관측 전용 아님(C5 포함).
    `chase` = 근접 상한(규칙 .3 까지 +5 %, .4 부터 쌍의 패키지 추격 상한), `t3_cap` = .4 의 T3 상한."""
    if timing in ("T1_OPEN_RANGE", "T2_LINE_CROSS", "T5_SIGNAL_BAR"):
        return ((entry - close) <= READY_ATR * atr) & (close <= entry * (1.0 + chase))
    if timing == "T4_LIMIT_AT_LINE":
        return (close >= entry - 0.25 * atr) & ((close - entry) <= READY_ATR * atr)
    if timing == "T3_CLOSE_CONFIRM":
        reach = ((entry - close) <= READY_ATR * atr) & (close >= x)
        return reach & (close <= entry * (1.0 + chase)) if t3_cap else reach
    return np.ones(len(entry), dtype=bool)


def setup_rule_number(engine: dict) -> int:
    """스캔 바이너리에 박힌 셋업 규칙 중 가장 새 판의 끝 번호(scan-setups.<날짜>.<n>)."""
    return max((int(r.rsplit(".", 1)[1]) for r in engine.get("setup_rule", [])), default=0)
EPOCH = pd.Timestamp("1970-01-01")
SCHEMA = pa.schema([
    ("candidate_id", pa.string()), ("instrument", pa.string()), ("decided", pa.int32()), ("source", pa.string()),
    ("variant", pa.string()), ("trigger", pa.string()), ("window", pa.int32()), ("entry_line", pa.float64()),
    ("x_rule", pa.string()), ("x_from", pa.int32()), ("x_to", pa.int32()), ("x_given", pa.float64()),
    ("x_sessions", pa.int32()), ("chase_bp", pa.int32()), ("fired", pa.bool_()),
])


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def ymd_of_d32(d32: pd.Series) -> pd.Series:
    return (EPOCH + pd.to_timedelta(d32.astype("int64"), unit="D")).dt.strftime("%Y%m%d").astype("int32")


# ---------------------------------------------------------------- scan

def scan_engine() -> dict:
    """스캔에 쓴 바이너리의 신원 — 경로·sha256·바이너리에 박힌 규칙 문자열(가격 뷰 판본·셋업 규칙)과, 빌드로 스캔했으면 그 소스
    커밋(--engine-commit)."""
    blob = SCAN_EXE.read_bytes()

    def rules(pattern: bytes) -> list[str]:
        return sorted({m.decode() for m in re.findall(pattern, blob)})

    return {"path": str(SCAN_EXE), "sha256": hashlib.sha256(blob).hexdigest(),
            "price_policy": rules(rb"price-policy\.\d{4}-\d{2}-\d{2}\.\d+"),
            "setup_rule": rules(rb"scan-setups\.\d{4}-\d{2}-\d{2}\.\d+"),
            **({"source_commit": ENGINE_COMMIT} if ENGINE_COMMIT else {})}


def scan(market: str) -> None:
    """설치본 scan-setups 를 오프셋 구간마다 한 번씩(전경, 짧은 단위). 뒤 단절로 고르지 않게 `--horizon 0`."""
    out = OUT / "scan"
    out.mkdir(parents=True, exist_ok=True)
    lake_root = REPO / "data"
    (out / "scan_engine.json").write_text(json.dumps(scan_engine(), indent=1), encoding="utf-8")
    for k, lo in enumerate(range(0, SESSIONS_BACK, CHUNK)):
        target = out / f"scan_{market}_{k:02d}.parquet"
        if target.exists():
            log(f"  skip {target.name} (있음)")
            continue
        hi = min(lo + CHUNK, SESSIONS_BACK)
        # 읽는 달 = 이 구간의 가장 오래된 결정일 + 판정 창 310봉(+여유)까지 — 20.5세션/월로 넉넉히.
        months = min(240, (hi + 330) // 20 + 2)
        cmd = [str(SCAN_EXE), "scan-setups", "--market", market, "--data-root", str(lake_root),
               "--out", str(target), "--offsets", ",".join(str(o) for o in range(lo, hi)), "--horizon", "0",
               "--months", str(months), "--min-turnover", str(int(MIN_TURNOVER[market])),
               "--floors", str(int(MIN_TURNOVER[market])), "--threads", "2"]
        t = time.time()
        log(f"scan {market} chunk {k} offsets {lo}..{hi - 1}")
        done = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False)
        (out / f"scan_{market}_{k:02d}.log").write_text(done.stdout + done.stderr, encoding="utf-8")
        if done.returncode != 0:
            raise SystemExit(f"scan-setups chunk {k} exit {done.returncode}: {done.stderr[-2000:]}")
        log(f"  done {time.time() - t:.0f}s")


# ---------------------------------------------------------------- build
#
# 메모리 ≤ 2 GB(PM 97 10-11): 스캔 청크마다 Arrow 로 필요한 행만 남기고(모집단 · 카탈로그 READY∧근접 · C6), 전조 특성은
# 종목 묶음마다, 후보는 집합마다 Parquet 에 바로 쓴다. 결과는 한 번에 모두 읽던 판과 같다(행 순서까지): 같은 키 중복이 없음을
# 청크마다 확인하고(있으면 멈춤), 특성은 전 종목 세션 축 위에서 열 묶음으로 계산한다(열마다 독립).

SCAN_COLUMNS = ["as_of", "instrument", "setup", "timing", "fired", "entry", "invalidation", "close", "atr", "bucket"]
SETUP_KEY = ["as_of", "instrument", "setup", "timing"]
FEATURE_BATCH = 400


def first_day(market: str) -> int:
    """FIRST_DECISION 을 Date32(1970-01-01 부터 일 수)로."""
    return (pd.Timestamp(str(FIRST_DECISION[market])) - EPOCH).days


def load_scan(market: str, rule: int) -> tuple[pd.DataFrame, pd.DataFrame, pd.DataFrame, list[str]]:
    # (규칙 .4 부터 C6 행의 급등일 저가는 `surge_low` 열 — 위 RULE_SURGE_COLUMN)
    """청크마다: 모집단 lane(보통주·실거래 종가·거래대금·첫 결정일) → 그 lane 의 스캔 행 중 카탈로그 쌍의 READY ∧ 근접 행과
    C6 행(앵커 연구, 버킷 무관). 반환 = (카탈로그 후보 모양 행, C6 행, 모집단, 입력 파일)."""
    shaped, c6s, pops, files = [], [], [], []
    catalog_keys = pa.array(sorted(f"{s}:{t}" for s, t in PAIR_PACKAGE))
    for path in sorted((OUT / "scan").glob(f"scan_{market}_*.parquet")):
        if path.name.endswith(".members.parquet"):
            continue
        mpath = path.with_suffix(".members.parquet")
        files += [str(path.relative_to(REPO)), str(mpath.relative_to(REPO))]
        m = pq.read_table(mpath, columns=["as_of", "instrument", "turnover20", "close_raw", "baseline"])
        keep = pc.and_(pc.and_(pc.match_substring_regex(m["instrument"], r"^[0-9A-Z]{5}0$"),
                               pc.greater_equal(m["close_raw"], MIN_PRICE[market])),
                       pc.and_(pc.greater_equal(m["turnover20"], MIN_TURNOVER[market]),
                               pc.greater_equal(m["as_of"], first_day(market))))
        p = m.filter(keep).select(["as_of", "instrument", "baseline"]).to_pandas()
        p = p.drop_duplicates(["as_of", "instrument"])
        names = pq.read_schema(path).names
        surge_column = "surge_low" if rule >= RULE_SURGE_COLUMN else "invalidation"
        if surge_column not in names:
            raise SystemExit(f"{path.name}: 규칙 .{rule} 스캔에 `surge_low` 열이 없다 — 앵커 연구 A3(급등일 저가)를 C6 의 새 X 로 "
                             "바꿔 쓰지 않으려고 멈춘다(사전등록 §10-8)")
        t = pq.read_table(path, columns=list(dict.fromkeys([*SCAN_COLUMNS, surge_column])))
        counts = t.group_by(SETUP_KEY).aggregate([([], "count_all")])
        if counts.num_rows != t.num_rows:
            raise SystemExit(f"{path.name}: 같은 (as_of, instrument, setup, timing) 행이 둘 이상 — 청크 필터가 순서 의존이 된다")
        del counts
        key = pc.binary_join_element_wise(t["setup"], pc.utf8_slice_codeunits(t["timing"], 0, 2), ":")
        cat = pc.and_(pc.is_in(key, value_set=catalog_keys), pc.equal(t["bucket"], "READY"))
        c6 = pc.equal(t["setup"], "C6_SURGE_PULLBACK")
        r = t.filter(pc.or_(cat, c6)).to_pandas()
        del t, key, cat, c6
        r = r.merge(p[["as_of", "instrument"]], on=["as_of", "instrument"], how="inner", sort=False)
        r["decided"] = ymd_of_d32(r["as_of"])
        c6s.append(r.loc[r["setup"] == "C6_SURGE_PULLBACK", ["decided", "instrument", surge_column]]
                   .rename(columns={surge_column: "surge_low"}))
        r = r[r["bucket"] == "READY"]
        ok = np.zeros(len(r), dtype=bool)
        package_chase = rule >= RULE_PACKAGE_CHASE
        for timing, idx in r.groupby("timing", sort=False).indices.items():
            g = r.iloc[idx]
            if package_chase:
                bp = [PAIR_PACKAGE.get((s, str(timing)[:2]), (None, None))[1] for s in g["setup"]]
                chase = np.array([CATALOG_CHASE if b is None else b / 1e4 for b in bp])
            else:
                chase = CATALOG_CHASE
            ok[idx] = within_reach(str(timing), g["entry"].to_numpy(), g["invalidation"].to_numpy(),
                                   g["close"].to_numpy(), g["atr"].to_numpy(), chase, t3_cap=package_chase)
        r = r[ok]
        r = r[[s in PAIR_PACKAGE_SHORT for s in zip(r["setup"], r["timing"].str[:2], strict=True)]]
        shaped.append(r[["decided", "instrument", "setup", "timing", "entry", "invalidation", "fired", "as_of"]])
        p["decided"] = ymd_of_d32(p["as_of"])
        pops.append(p[["decided", "instrument", "baseline"]])
        log(f"  {path.name}: 모집단 {len(p):,} · 카탈로그 후보 모양 {len(r):,}")
    if not pops:
        raise SystemExit("scan 결과 없음 — 먼저 scan")
    pop = pd.concat(pops, ignore_index=True)
    pop["instrument"] = pop["instrument"].astype("category")
    shaped_rows = pd.concat(shaped, ignore_index=True)
    c6_rows = pd.concat(c6s, ignore_index=True)
    return shaped_rows, c6_rows, pop, files


PAIR_PACKAGE_SHORT = set(PAIR_PACKAGE)


PANEL_BATCH = 200


def precursor_panel(market: str, ids: list[str]) -> tuple[pd.DatetimeIndex, dict[str, tuple]]:
    """`afs.read_panel` 의 종가·고가·세그먼트만 — 같은 호출(같은 as-of·같은 끝날)·같은 축 규칙(전 종목 세션의 정렬된 합집합,
    세그먼트 = 단절일 누적합, 빈 날은 앞 세그먼트를 잇는다). 받은 필드는 바로 숫자 배열로 두고 묶음을 200 종목으로 줄여
    (2,890 종목 한 번에 6필드 = 2 GB 넘음, 10-11 실측) 메모리를 묶는다. 반환 = (세션 축, 종목 → (세션, 종가, 고가, 세그))."""
    known = time.time_ns()
    end = str(pd.Timestamp.today().date())
    store: dict[str, tuple] = {}
    union: pd.DatetimeIndex | None = None
    for at in range(0, len(ids), PANEL_BATCH):
        part = ids[at: at + PANEL_BATCH]
        panel = afs.stockcore.bars_view_panel(str(afs.LAKE), market, afs.START[market], end, known_at_ns=known,
                                              symbols=part)
        for sym, b in panel["bars"].items():
            idx = pd.to_datetime(b["days"], format="%Y%m%d")
            cut_days = set(b.get("cuts") or [])
            seg = np.cumsum([1 if d in cut_days else 0 for d in b["days"]]).astype(np.int16)
            store[sym] = (idx, np.asarray(b["close"], dtype=np.float32), np.asarray(b["high"], dtype=np.float32), seg)
            union = idx if union is None else union.union(idx)
        del panel
        log(f"  panel {market} {min(at + PANEL_BATCH, len(ids))}/{len(ids)}")
    return (union.sort_values() if union is not None else pd.DatetimeIndex([])), store


def precursor_hits(market: str, pop: pd.DataFrame) -> dict[str, pd.DataFrame]:
    """오늘 뷰에서 dd_h20/60·ma20r/60r (mover_features 정의 그대로) → 규칙 적중(모집단 안). 패널은 전 종목 세션 축 그대로,
    특성은 열 묶음마다(열마다 독립이라 한 번에 계산한 값과 같다)."""
    ids = sorted(pop["instrument"].astype(str).unique())
    sessions, store = precursor_panel(market, ids)
    keyed = pd.MultiIndex.from_arrays([pop["decided"].to_numpy(), pop["instrument"].astype(str).to_numpy()])
    found: dict[str, list[pd.DataFrame]] = {name: [] for name in PRECURSORS}

    def panel_of(cols: list[str], field: int) -> pd.DataFrame:
        return pd.DataFrame({sym: pd.Series(store[sym][field], index=store[sym][0]) for sym in cols if sym in store},
                            index=None).reindex(index=sessions, columns=cols)

    for at in range(0, len(ids), FEATURE_BATCH):
        cols = ids[at: at + FEATURE_BATCH]
        c, h, seg = panel_of(cols, 1), panel_of(cols, 2), panel_of(cols, 3).ffill()

        def ok(n: int, seg: pd.DataFrame = seg) -> pd.DataFrame:
            return seg.eq(seg.shift(n))

        def mean(x: pd.DataFrame, n: int) -> pd.DataFrame:
            return x.rolling(n, min_periods=int(n * 0.9)).mean().where(ok(n - 1))

        feat = {
            "dd_h20": (c / h.rolling(20, min_periods=18).max() - 1).where(ok(19)),
            "dd_h60": (c / h.rolling(60, min_periods=54).max() - 1).where(ok(59)),
            "ma20r": c / mean(c, 20) - 1,
            "ma60r": c / mean(c, 60) - 1,
        }
        for name, conds in PRECURSORS.items():
            hit = None
            for col, op, thr in conds:
                x = feat[col]
                cond = (x <= thr) if op == "<=" else (x >= thr)
                hit = cond if hit is None else (hit & cond)
            stacked = hit.stack()
            df = stacked[stacked].reset_index()
            df.columns = ["session", "instrument", "hit"]
            df["decided"] = df["session"].dt.strftime("%Y%m%d").astype("int32")
            df = df[pd.MultiIndex.from_frame(df[["decided", "instrument"]]).isin(keyed)]
            found[name].append(df[["decided", "instrument"]])
        del feat
    out = {}
    for name, parts in found.items():
        df = pd.concat(parts, ignore_index=True).sort_values(["decided", "instrument"], kind="stable")
        out[name] = df.reset_index(drop=True)
        log(f"  {name}: {len(out[name]):,} 종목-세션 적중(모집단 안)")
    return out


def cooldown(df: pd.DataFrame, index_of: dict[int, int]) -> pd.DataFrame:
    """마지막으로 남긴 후보로부터 COOLDOWN 세션 안 재신호를 버린다(종목별, 결정일 순)."""
    t_all = df["decided"].map(index_of)
    df = df[t_all.notna()].copy()
    df["t"] = t_all[t_all.notna()].astype(np.int64)
    df = df.sort_values(["instrument", "t"]).reset_index(drop=True)
    t = df["t"].to_numpy()
    inst = df["instrument"].to_numpy()
    keep = np.zeros(len(df), dtype=bool)
    last_inst, last_t = None, -(10**9)
    for i in range(len(df)):
        if inst[i] != last_inst:
            last_inst, last_t = inst[i], -(10**9)
        if t[i] - last_t < COOLDOWN:
            continue
        last_t = t[i]
        keep[i] = True
    return df[keep].drop(columns="t").sort_values(["decided", "instrument"]).reset_index(drop=True)


def frame(rows: dict[str, object], n: int) -> pa.Table:
    """SCHEMA 의 열 순서·타입으로(빠진 열은 null)."""
    arrays = []
    for field in SCHEMA:
        value = rows.get(field.name)
        if value is None:
            arrays.append(pa.nulls(n, type=field.type))
        else:
            arrays.append(pa.array(value, type=field.type))
    return pa.Table.from_arrays(arrays, schema=SCHEMA)


def expand(inst: np.ndarray, decided: np.ndarray, surge: np.ndarray | None, combos: list[tuple],
           source: str) -> pa.Table:
    """(종목, 결정일) × (트리거, 앵커) — 한 종목-결정일 안에서 트리거 → 앵커 순(옛 dict 루프와 같은 행 순서).
    앵커 A3 는 급등일 저가가 있는 행만."""
    k = len(combos)
    inst_r = np.repeat(inst.astype(object), k)
    dec_r = np.repeat(decided.astype(np.int64), k)
    pick = np.tile(np.arange(k), len(inst))
    tcode = np.array([c[0] for c in combos], dtype=object)[pick]
    trigger = np.array([c[1] for c in combos], dtype=object)[pick]
    window = np.array([c[2] for c in combos], dtype=np.int64)[pick]
    acode = np.array([c[3] for c in combos], dtype=object)[pick]
    rule = np.array([c[4] for c in combos], dtype=object)[pick]
    nsess = np.array([np.nan if c[5] is None else c[5] for c in combos], dtype=float)[pick]
    surge_r = np.repeat(surge, k) if surge is not None else np.full(len(inst_r), np.nan)
    keep = (acode != "A3") | np.isfinite(surge_r)
    inst_r, dec_r, tcode, trigger, window, acode, rule, nsess, surge_r = (
        a[keep] for a in (inst_r, dec_r, tcode, trigger, window, acode, rule, nsess, surge_r))
    a3 = acode == "A3"
    variant = tcode + acode
    ids = [f"{source}|{v}|{i}|{d}" for v, i, d in zip(variant, inst_r, dec_r, strict=True)]
    n = len(ids)
    return frame({
        "candidate_id": ids, "instrument": inst_r.tolist(), "decided": dec_r.tolist(), "source": [source] * n,
        "variant": variant.tolist(), "trigger": trigger.tolist(), "window": window.tolist(),
        "x_rule": np.where(a3, "GIVEN", rule).tolist(),
        "x_given": [float(s) if g else None for s, g in zip(surge_r, a3, strict=True)],
        "x_sessions": [None if (g or not np.isfinite(s)) else int(s) for s, g in zip(nsess, a3, strict=True)],
    }, n)


def combos_of(triggers: tuple, anchors: tuple) -> list[tuple]:
    return [(tc, trig, win, ac, rule, n) for tc, trig, win in triggers for ac, rule, n in anchors]


def anchor_table(df: pd.DataFrame, anchors: tuple, source: str) -> pa.Table:
    surge = df["surge_low"].to_numpy(dtype=float) if "surge_low" in df else None
    return expand(df["instrument"].astype(str).to_numpy(), df["decided"].to_numpy(), surge,
                  combos_of(TRIGGERS, anchors), source)


def control_table(kept: pd.DataFrame, pool: dict[int, np.ndarray], name: str, anchors: tuple,
                  triggers: tuple) -> tuple[pa.Table, int]:
    rng = np.random.Generator(np.random.PCG64([SEED, sum(map(ord, name))]))
    draws: list[tuple[int, str]] = []
    for d, k in kept.groupby("decided").size().sort_index().items():
        cand = pool.get(int(d))
        if cand is None or len(cand) == 0:
            continue
        pick = rng.choice(cand, size=min(int(k), len(cand)), replace=False)
        draws += [(int(d), str(i)) for i in sorted(pick)]
    inst = np.array([i for _, i in draws], dtype=object)
    decided = np.array([d for d, _ in draws], dtype=np.int64)
    return expand(inst, decided, None, combos_of(triggers, anchors), f"R0_{name}"), len(draws)


def build(market: str) -> None:
    engine_file = OUT / "scan" / "scan_engine.json"
    engine = (json.loads(engine_file.read_text(encoding="utf-8")) if engine_file.exists()
              else {**scan_engine(), "recorded": "at build (no scan_engine.json from the scan)"})
    rule = setup_rule_number(engine)
    log(f"스캔 셋업 규칙 {engine.get('setup_rule')} → 근접 상한 "
        f"{'쌍의 패키지 추격 상한(T3 포함)' if rule >= RULE_PACKAGE_CHASE else f'+{CATALOG_CHASE:.0%}'}")
    shaped, c6, pop, files = load_scan(market, rule)
    sessions = sorted(pop["decided"].unique())
    index_of = {int(d): i for i, d in enumerate(sessions)}
    log(f"모집단 {len(pop):,} 종목-세션 · 결정일 {sessions[0]}~{sessions[-1]} ({len(sessions):,})")
    pool = {int(d): g["instrument"].astype(str).to_numpy() for d, g in pop.groupby("decided", observed=True)}
    summary: dict = {"catalog": {}, "anchor_study": {}, "controls": {}}
    target = OUT / f"candidates_{market}.parquet"
    tmp = target.with_suffix(".parquet.partial")
    written = 0
    with pq.ParquetWriter(tmp, SCHEMA, compression="zstd") as writer:

        def put(table: pa.Table) -> None:
            nonlocal written
            if table.num_rows:
                writer.write_table(table)
                written += table.num_rows

        # 카탈로그: (셋업, 타이밍) 쌍마다 러너가 후보로 만드는 행(candidate-shaped)만, 그 행의 E·X 그대로
        shaped["setup"] = shaped["setup"].astype("category")
        shaped["timing"] = shaped["timing"].astype("category")
        for (setup, timing), g in shaped.groupby(["setup", "timing"], observed=True):
            timing = str(timing)
            if timing not in TIMING_TRIGGER:
                continue
            key = (str(setup), timing[:2])
            package, chase = PAIR_PACKAGE[key]
            if package in SUPERSEDED:
                raise SystemExit(f"{key}: 대체된 판 {package} 로 후보를 쓰지 않는다 — {SUPERSEDED[package]}")
            trigger = TIMING_TRIGGER[timing]
            pair = f"{setup}:{timing[:2]}"
            kept = cooldown(g[["decided", "instrument", "entry", "invalidation", "fired"]].assign(
                instrument=g["instrument"].astype(str)), index_of)
            n = len(kept)
            ids = [f"{pair}|OWN|{i}|{int(d)}" for i, d in zip(kept["instrument"], kept["decided"], strict=True)]
            put(frame({
                "candidate_id": ids, "instrument": kept["instrument"].tolist(),
                "decided": kept["decided"].astype("int64").tolist(), "source": [pair] * n, "variant": ["OWN"] * n,
                "trigger": [trigger] * n, "window": [1 if trigger == "T6_ONE_SHOT" else WINDOW] * n,
                "entry_line": kept["entry"].astype(float).tolist(), "x_rule": ["GIVEN"] * n,
                "x_given": kept["invalidation"].astype(float).tolist(), "chase_bp": [chase] * n,
                "fired": kept["fired"].astype(bool).tolist(),
            }, n))
            ctl, n_ctl = control_table(kept, pool, pair, (ANCHORS[1],), (TRIGGERS[0],))
            put(ctl)
            summary["catalog"][pair] = {"shaped": len(g), "kept": int(n), "trigger": trigger,
                                        "package": package, "chase_bp": chase,
                                        "ladder_dependent": key in LADDER_DEPENDENT}
            summary["controls"][f"R0_{pair}"] = n_ctl
            log(f"  {pair}: {len(g):,} → {n:,} (대조 {n_ctl:,})")
        del shaped

        # 앵커 연구: BASE · C6 · P1 · P2
        study: dict[str, pd.DataFrame] = {
            "BASE": pop.loc[pop["baseline"], ["decided", "instrument"]].assign(
                instrument=lambda x: x["instrument"].astype(str)),
            "C6": c6.drop_duplicates(["decided", "instrument"]),
        }
        study.update(precursor_hits(market, pop))
        for name, df in study.items():
            kept = cooldown(df, index_of)
            anchors = ANCHORS + ((("A3", "GIVEN", None),) if name == "C6" else ())
            put(anchor_table(kept, anchors, name))
            ctl, n_ctl = control_table(kept, pool, name, ANCHORS, TRIGGERS)
            put(ctl)
            summary["anchor_study"][name] = {"raw": len(df), "kept": len(kept),
                                             "variants": len(TRIGGERS) * len(anchors)}
            summary["controls"][f"R0_{name}"] = n_ctl
            log(f"  {name}: {len(df):,} → {len(kept):,} (대조 {n_ctl:,})")
    tmp.replace(target)
    head = subprocess.run(["git", "-C", str(REPO), "rev-parse", "HEAD"], capture_output=True, text=True,
                          check=False).stdout.strip()
    summary.update({
        "schema": "l2_candidates.v1", "market": market, "rows": written, "seed": SEED,
        "cooldown": COOLDOWN, "catalog_window": WINDOW, "contract": "plan/impl/STR-31-setups.md (8110d896)",
        "population": {"min_turnover20": MIN_TURNOVER[market], "min_close_raw": MIN_PRICE[market],
                       "common": "[0-9A-Z]{5}0", "first_decision": FIRST_DECISION[market],
                       "member_sessions": len(sessions), "first": int(sessions[0]), "last": int(sessions[-1])},
        "inputs": {f: sha256(REPO / f) for f in files},
        "preregistration": PREREG, "repo_head": head,
        "scan_engine": engine, "scan_note": NOTE,
        "output": str(target.relative_to(REPO)), "output_sha256": sha256(target),
    })
    (OUT / f"candidates_{market}.summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1),
                                                         encoding="utf-8")
    log(f"후보 {written:,}행 → {target} sha256 {summary['output_sha256'][:16]}")


def main() -> None:
    global NOTE, OUT, SCAN_EXE, ENGINE_COMMIT
    ap = argparse.ArgumentParser()
    ap.add_argument("command", choices=("scan", "build"))
    ap.add_argument("--market", default="KR", choices=("KR",))
    ap.add_argument("--note", default="", help="후보 요약에 남길 스캔 판본 등 사실(build)")
    ap.add_argument("--out", type=Path, default=OUT, help="산출 폴더(기본 data/research/l2-e1)")
    ap.add_argument("--scan-exe", type=Path, default=SCAN_EXE, help="scan-setups 바이너리(기본 설치본)")
    ap.add_argument("--engine-commit", default="", help="--scan-exe 를 빌드한 소스 커밋(scan_engine.json 에 기록)")
    a = ap.parse_args()
    NOTE = a.note
    OUT = a.out
    SCAN_EXE = a.scan_exe
    ENGINE_COMMIT = a.engine_commit
    OUT.mkdir(parents=True, exist_ok=True)
    {"scan": scan, "build": build}[a.command](a.market)


if __name__ == "__main__":
    main()
