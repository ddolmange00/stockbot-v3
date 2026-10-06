"""KIS 종목별 투자자매매동향(일별, FHPTJ04160001) 전 종목 과거 백필 — STR-29 트랙 B(기관 매집) 사건 연구 입력.

깊이 실측(`kr_flow_depth_probe.py`, 2026-10-06): 2006-09 까지 30행/쪽, 상장폐지 종목도 폐지 전 값이 있다(폐지 뒤 날짜는 0 행).
종목마다 lake 일봉의 마지막 날을 첫 기준일로, 받은 행 중 가장 오래된 날을 다음 기준일로 넘기며 lake 첫 봉 이전까지 받는다.
응답 101개 필드를 숫자로 그대로 보존한다(기관 세부·매수/매도 수량·금액·OHLC). 값 해석·필터는 연구 단계가 한다.

    python -m scripts.research.kr_flow_backfill --shard 0 --shards 2 --env-file env\\trade.env
    (예약 작업으로만 실행 — 세션은 env 파일을 읽지 않는다. 시세 전용 키 KIS_QUOTE_* 만)

* 종목 = MEA-17 라벨 원장(`labels_KR.parquet`)의 보통주 전부, 범위 = 그 종목의 lake 첫·마지막 봉.
* 출력 = data/research/kr-flow-history/shard<i>-part<NNNN>.parquet(종목 25개 단위), 이어하기 = 이미 쓴 part 의 종목은 건너뛴다.
  실패 종목은 shard<i>-failed.json 에 사유와 함께 남기고 다음 실행이 다시 시도한다.
* 일시정지 = `kr-flow-history/PAUSE` 파일. 종목 사이에서 보면 버퍼를 쓰고 끝낸다. 다른 KIS 시세 작업(M1 분봉 수집 등)과 앱키 합산
  한도(초당 20건)를 나눠 쓰므로 그 창에서는 `kr_flow_backfill_gate.ps1` 가 멈췄다가 다시 띄운다.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from pathlib import Path

import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
if str(REPO / "python") not in sys.path:
    sys.path.insert(0, str(REPO / "python"))

FLOW_PATH = "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily"
FLOW_TR = "FHPTJ04160001"
QUOTE_NAMES = ("KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL")
LABELS = REPO / "data" / "research" / "mover-labels-2026-10-06" / "labels_KR.parquet"
OUT = REPO / "data" / "research" / "kr-flow-history"
PART_SYMBOLS = 25
MAX_PAGES = 220
TEXT_FIELDS = ("bold_yn", "prdy_vrss_sign")


def log(msg: str) -> None:
    print(f"{time.strftime('%m-%d %H:%M:%S')} {msg}", flush=True)


def symbol_ranges() -> pd.DataFrame:
    lab = pd.read_parquet(LABELS, columns=["instrument", "T"])
    g = lab.groupby("instrument")["T"].agg(first="min", last="max").reset_index()
    return g.sort_values("instrument").reset_index(drop=True)


def to_frame(symbol: str, rows: list[dict]) -> pd.DataFrame:
    raw = pd.DataFrame(rows)
    cols: dict[str, pd.Series] = {"instrument": pd.Series([symbol] * len(raw), dtype=object)}
    for c in raw.columns:
        if c == "stck_bsop_date":
            cols[c] = raw[c].astype(str).str.strip().astype("int32")
        elif c in TEXT_FIELDS:
            cols[c] = raw[c].astype(str)
        else:
            cols[c] = pd.to_numeric(raw[c].astype(str).str.strip().replace("", None), errors="coerce").astype("float64")
    return pd.DataFrame(cols)


def fetch_symbol(client, symbol: str, first: int, last: int) -> tuple[pd.DataFrame | None, str | None, int]:
    """(행, 실패 사유, 콜 수). 행 = lake 범위 [first, last] 안의 날짜만, 날짜 오름차순·중복 없음."""
    from stockbot_io.providers.base import ProviderError

    by_date: dict[str, dict] = {}
    date, prev_oldest, calls = str(last), None, 0
    for _ in range(MAX_PAGES):
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol, "FID_INPUT_DATE_1": date,
                  "FID_ORG_ADJ_PRC": "", "FID_ETC_CLS_CODE": ""}
        try:
            calls += 1
            body = client.get(FLOW_PATH, FLOW_TR, params)
        except ProviderError as exc:
            return None, f"{date}: {str(exc)[:200]}", calls
        rows = [r for r in (body.get("output2") or []) if isinstance(r, dict) and str(r.get("stck_bsop_date") or "").strip()]
        if not rows:
            break
        for r in rows:
            by_date[str(r["stck_bsop_date"]).strip()] = r
        oldest = min(str(r["stck_bsop_date"]).strip() for r in rows)
        if int(oldest) <= first or (prev_oldest is not None and oldest >= prev_oldest):
            break
        prev_oldest, date = oldest, oldest
    else:
        return None, f"쪽 상한 {MAX_PAGES} 도달(마지막 기준일 {date})", calls
    keep = [r for d, r in sorted(by_date.items()) if first <= int(d) <= last]
    return (to_frame(symbol, keep) if keep else None), None, calls


def done_symbols(shard: int, tag: str) -> set[str]:
    """이 샤드의 모든 작업자(정방향 ""·역방향 "r")가 쓴 part·빈 종목 + 다른 작업자가 받기 시작한 종목(claims)."""
    done: set[str] = set()
    for f in OUT.glob(f"shard{shard}*-part*.parquet"):
        done.update(pq.read_table(f, columns=["instrument"]).column("instrument").unique().to_pylist())
    for marker in OUT.glob(f"shard{shard}*-empty.json"):
        done.update(json.loads(marker.read_text(encoding="utf-8")))
    for claims in OUT.glob(f"shard{shard}*-claims.txt"):
        if claims.name != f"shard{shard}{tag}-claims.txt":
            done.update(claims.read_text(encoding="utf-8").split())
    return done


def write_atomic(path: Path, text: str) -> None:
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(text, encoding="utf-8")
    os.replace(tmp, path)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--shard", type=int, default=0)
    ap.add_argument("--shards", type=int, default=1)
    ap.add_argument("--limit", type=int, default=0, help="이번 실행에서 처리할 종목 수 상한(0 = 전부)")
    ap.add_argument("--reverse", action="store_true", help="같은 샤드를 뒤에서부터 받는 두 번째 작업자(파일 이름 shard<i>r-)")
    ap.add_argument("--min-interval", type=float, default=0.35,
                    help="호출 간 최소 간격(초). 앱키 합산 한도 초당 20건을 작업자 4개·수집기와 나눠 쓴다(10-06 0.07 초 → EGW00201)")
    ap.add_argument("--env-file", default=None)
    ap.add_argument("--data-root", default=str(REPO / "data"))
    a = ap.parse_args()

    import httpx
    from stockbot_io.jobs._state_job import read_env_file
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS, KisQuoteClient, QuoteCredentials

    env = dict(os.environ)
    if a.env_file:
        loaded = read_env_file(Path(a.env_file), [*QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
        env.update(loaded)
        log(f"env-file 에서 가져온 이름: {sorted(loaded)}")
    client = KisQuoteClient(QuoteCredentials.from_env(env), httpx.Client(), token_cache_dir=Path(a.data_root) / "state",
                            min_interval_s=a.min_interval)
    OUT.mkdir(parents=True, exist_ok=True)
    ranges = symbol_ranges()
    mine = ranges[ranges.index % a.shards == a.shard]
    tag = "r" if a.reverse else ""
    done = done_symbols(a.shard, tag)
    todo = mine[~mine["instrument"].isin(done)]
    if a.reverse:
        todo = todo.iloc[::-1]
    if a.limit:
        todo = todo.head(a.limit)
    log(f"shard {a.shard}/{a.shards}: 담당 {len(mine)} · 완료 {len(done)} · 이번 {len(todo)}")
    failed_path = OUT / f"shard{a.shard}{tag}-failed.json"
    empty_path = OUT / f"shard{a.shard}{tag}-empty.json"
    claims_path = OUT / f"shard{a.shard}{tag}-claims.txt"
    failed: dict[str, str] = {}
    empty: list[str] = json.loads(empty_path.read_text(encoding="utf-8")) if empty_path.exists() else []
    part_no = len(list(OUT.glob(f"shard{a.shard}{tag}-part*.parquet")))
    buf: list[pd.DataFrame] = []
    t0, total_calls = time.time(), 0

    def flush() -> None:
        nonlocal part_no, buf
        if not buf:
            return
        frame = pd.concat(buf, ignore_index=True)
        path = OUT / f"shard{a.shard}{tag}-part{part_no:04d}.parquet"
        tmp = path.with_suffix(".parquet.tmp")
        pq.write_table(pa.Table.from_pandas(frame, preserve_index=False), tmp, compression="zstd")
        os.replace(tmp, path)
        part_no += 1
        buf = []

    pause = OUT / "PAUSE"
    for i, r in enumerate(todo.itertuples(), 1):
        if pause.exists():
            log(f"  {pause} 있음 — 지금까지를 쓰고 멈춘다(다음 실행이 이어서 받는다)")
            break
        if r.instrument in done_symbols(a.shard, tag):
            continue  # 다른 방향 작업자가 이미 받았거나 받는 중
        with claims_path.open("a", encoding="utf-8") as fh:
            fh.write(r.instrument + "\n")
        frame, err, calls = fetch_symbol(client, r.instrument, int(r.first), int(r.last))
        total_calls += calls
        if err:
            failed[r.instrument] = err
        elif frame is None:
            empty.append(r.instrument)
            write_atomic(empty_path, json.dumps(empty))
        else:
            buf.append(frame)
        if len(buf) >= PART_SYMBOLS:
            flush()
        if i % 25 == 0 or i == len(todo):
            el = time.time() - t0
            log(f"  {i}/{len(todo)} · 콜 {total_calls} ({total_calls / el:.1f}/s) · 실패 {len(failed)} · 경과 {el / 60:.0f}분")
    flush()
    write_atomic(failed_path, json.dumps(failed, ensure_ascii=False, indent=1))
    log(f"끝 · 콜 {total_calls} · 실패 {len(failed)} · 빈 종목 {len(empty)} exit=0")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
