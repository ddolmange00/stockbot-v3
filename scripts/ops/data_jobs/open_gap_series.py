#!/usr/bin/env python3
"""국장 시가 갭 **데이터 시계열**(목표값 이력) 생산자 — 이 작업은 모델을 만들지 않는다.

모델과 예보는 형제 작업 ``open_gap_forecast.py``(2026-10-25): 개장 전 캡처를 기다리지 않고 lake 의 과거 미장
정규장 일봉(08:00 KST 전에 확정되는 값만)으로 walk-forward 검증한 뒤 ``open_gap_forecast.v1`` 을 쓴다. 이 파일의
일봉 revision 읽기(:func:`daily_revisions`)를 함께 쓴다. 아래 "검증된 모델은 없다"는 그 전(10-18) 기록이다.

    python scripts/ops/data_jobs/open_gap_series.py --phase label     # 국장 장마감·일봉 적재 뒤(19:00 KST)

배경: 시가 갭 예측 계약(`stockbot/analysis/open_gap_forecast.py` · `open_gap_forecast.v1`)은 입력
``KORU · NQ · SPX · USD_KRW · SMSN · HYNX`` 의 개장 전 수익률로 다음 코스피 시가 갭을 내고, 학습 표본
``n_train < 60`` 이면 ``INSUFFICIENT_SAMPLE`` 이다. 저장소에 **검증된 모델은 없다**(데스크 사유
"60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다" — Rust `desk_collect::market_data::open_gap_forecast`).
그 표본을 만들 원장도 없었다(개장 전 입력을 그 시각에 남긴 기록이 없으면 과거로 소급할 수 없다 —
사후 값으로 채우면 미래 정보가 섞인다).

이 작업이 하는 일:

* ``capture`` — **접음(2026-10-18, f1 판단 · 리드 위임)**: 입력 원값이 모두 Yahoo v8 chart 였고 Yahoo 약관
  (Terms of Service §4 ⑨)이 자동 수집을 금지한다. 다섯 입력 중 둘(NQ 선물 · 삼성 GDR)은 허용 무료 원천이 없고, 시가
  갭 모델은 승인된 것이 없으며(데스크는 정직한 공백) 원장을 읽는 소비자도 없다 — 입력을 허용 원천(KIS 해외지수·
  해외가 · 환율 분봉)으로 바꾸면 특성 정의가 달라져 표본은 어차피 처음부터 다시 쌓인다. 그래서 모델 명세를 세울 때
  입력과 함께 다시 설계한다. 이미 쌓인 ``KR_features.jsonl``(그 전 캡처)은 지우지 않고 ``label`` 이 계속 읽는다.
* ``label`` — 캡처된 세션마다 목표값(그 세션 코스피 시가 ÷ 직전 세션 종가 - 1, %)을 lake 의 완료 일봉
  (`KOSPI` 기준지수 D1 — `ingest_daily` 가 적재, 가장 높은 revision)에서 붙이고, 같은 원장에서 최근 250 세션의
  목표값 이력(`target_history`)을 함께 낸다. → ``<data-root>/learning/open_gap/KR_series.json``
  (`open_gap_series.v1`): ``complete_sessions`` · ``required_sessions: 60`` · ``status``
  (``COLLECTING`` · ``READY_FOR_VALIDATION``) · ``model: null`` + ``model_blank_reason``.

60 세션이 모여도 이 작업은 모델을 적합하지 않는다 — 특성 정의(어느 시각·어느 기준가의 수익률인가)와
검증 규칙(walk-forward·홀드아웃)은 모델 명세의 몫이다(원값은 모두 남겨 어떤 정의든 재계산할 수 있다).

미장: 같은 계약이 미장 시가 갭에는 정의돼 있지 않다(입력·목표가 코스피 전용). 미장 시계열은 만들지 않는다.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Callable, Mapping
from datetime import UTC, datetime
from itertools import pairwise
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "open_gap_series"
SCHEMA = "open_gap_series.v1"
REQUIRED_SESSIONS = 60
HISTORY_SESSIONS = 250
BENCHMARK_ID = "KOSPI"
#: The inputs the folded capture stored (contract name → (source symbol | None, what it was)) — a record of
#: what the ledger's rows hold, not a fetch list: no capture runs any more (module doc).
STORED_CAPTURE_INPUTS: dict[str, tuple[str | None, str]] = {
    "KORU": ("KORU", "Direxion Daily MSCI South Korea Bull 3X(미장 ETF) — Yahoo chart meta"),
    "NQ": ("NQ=F", "나스닥100 E-mini 선물 연결물 — Yahoo chart meta"),
    "SPX": ("^GSPC", "S&P 500 지수 — Yahoo chart meta"),
    "USD_KRW": ("KRW=X", "USD/KRW — Yahoo chart meta"),
    "SMSN": ("SMSN.IL", "삼성전자 GDR(런던) — Yahoo chart meta"),
    "HYNX": (None, "SK하이닉스 해외 대용 — 원천 심볼 없음(캡처하지 않음)"),
}
#: Why no capture runs (the label says it beside the stored inputs).
CAPTURE_FOLDED = "캡처 접음(2026-10-18) — 입력이 모두 Yahoo 였고 약관이 자동 수집을 금지, 입력은 모델 명세 때 다시 설계"


def daily_revisions(
    lake_root: Path, market: str, instrument_id: str, months: list[str], read_bars: Callable[..., Mapping[str, Any]],
) -> dict[int, list[Mapping[str, Any]]]:
    """{ts_ns: 그 일봉의 revision 행들} — 한 종목. ``read_bars(root, market, "D1", "<달>-01", instrument_id)``;
    달 파티션이 없으면(읽기 실패) 그 달은 빈다. 다른 종목 행은 버린다(전체 파티션을 주는 reader 도 받는다)."""
    out: dict[int, list[Mapping[str, Any]]] = {}
    for month in months:
        try:
            outcome = read_bars(str(lake_root), market, "D1", f"{month}-01", instrument_id)
        except Exception:
            continue
        for row in outcome.get("rows") or []:
            if row.get("instrument_id") != instrument_id:
                continue
            out.setdefault(int(row["ts_ns"]), []).append(row)
    return out


def kospi_daily(lake_root: Path, months: list[str], read_bars: Callable[..., Mapping[str, Any]]) -> dict[str, tuple[float, float]]:
    """{KST 날짜: (시가, 종가)} — 가장 높은 revision. 달 파티션이 없으면 그 달은 빈다."""
    revisions = daily_revisions(
        lake_root, "KR", BENCHMARK_ID, months, lambda root, market, tf, day, _instrument: read_bars(root, market, tf, day),
    )
    tz = ZoneInfo("Asia/Seoul")
    out: dict[str, tuple[float, float]] = {}
    for ts in sorted(revisions):
        row = max(revisions[ts], key=lambda item: int(item.get("revision") or 0))
        scale = 10 ** int(row["price_scale"])
        out[datetime.fromtimestamp(ts / 1e9, tz).date().isoformat()] = (int(row["open"]) / scale, int(row["close"]) / scale)
    return out


def _months_back(end: datetime, count: int) -> list[str]:
    year, month = end.year, end.month
    out = []
    for _ in range(count):
        out.append(f"{year:04d}-{month:02d}")
        month -= 1
        if month == 0:
            year, month = year - 1, 12
    return sorted(out)


def label(
    data_root: Path, lake_root: Path, now: datetime, read_bars: Callable[..., Mapping[str, Any]],
    log: Callable[[str], None],
) -> int:
    ledger = data_root / "learning" / "open_gap" / "KR_features.jsonl"
    captures: list[dict[str, Any]] = []
    if ledger.exists():
        for line in ledger.read_text(encoding="utf-8").splitlines():
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if isinstance(item, dict) and item.get("session_date"):
                captures.append(item)
    daily = kospi_daily(lake_root, _months_back(now.astimezone(ZoneInfo("Asia/Seoul")), 14), read_bars)
    dates = sorted(daily)
    import exchange_calendars as xc

    calendar = xc.get_calendar("XKRX")
    gaps: dict[str, dict[str, Any]] = {}
    for previous, current in pairwise(dates):
        # 두 날 사이에 lake 가 빠뜨린 세션이 있으면 "직전 종가"가 아니다 — 목표값을 만들지 않는다.
        try:
            expected = calendar.previous_session(current).date().isoformat()
        except Exception:
            continue
        if expected != previous:
            continue
        prev_close = daily[previous][1]
        open_ = daily[current][0]
        if prev_close > 0:
            gaps[current] = {
                "session_date": current,
                "open": open_,
                "prev_session": previous,
                "prev_close": prev_close,
                "open_gap_pct": (open_ / prev_close - 1.0) * 100.0,
            }
    rows = []
    for item in captures:
        target = gaps.get(item["session_date"])
        rows.append({
            **item,
            "target": target,
            "target_blank_reason": None if target else "lake 에 그 세션 또는 직전 세션 KOSPI 완료 일봉 없음(적재 전)",
        })
    complete = sum(1 for r in rows if r["target"] is not None and r.get("inputs"))
    history = [gaps[d] for d in sorted(gaps)][-HISTORY_SESSIONS:]
    document = {
        "schema": SCHEMA,
        "market": "KR",
        "generated_at_utc": rd.utc_iso(now),
        "target_definition": "그 세션 KOSPI 시가 ÷ 직전 세션 KOSPI 종가 - 1(%) — lake 완료 일봉(기준지수 KOSPI, 가장 높은 revision)",
        "inputs_contract": {
            name: {"source_symbol": symbol, "source": desc} for name, (symbol, desc) in STORED_CAPTURE_INPUTS.items()
        },
        "capture_status": "FOLDED",
        "capture_blank_reason": CAPTURE_FOLDED,
        "required_sessions": REQUIRED_SESSIONS,
        "complete_sessions": complete,
        "status": "READY_FOR_VALIDATION" if complete >= REQUIRED_SESSIONS else "COLLECTING",
        "rows": rows,
        "target_history": history,
        "target_history_blank_reason": None if history else "lake 에 KOSPI 완료 일봉 없음",
        "model": None,
        "model_blank_reason": (
            "이 원장은 목표값 이력만 — 모델·예보는 open_gap_forecast 작업(lake 과거 미장 일봉으로 walk-forward 검증, "
            f"learning/open_gap/KR_validation.json · state/open_gap_forecast.json). 개장 전 캡처 완료 세션 {complete}(캡처 접음)"
        ),
    }
    out = data_root / "learning" / "open_gap" / "KR_series.json"
    rd.write_json(out, document)
    log(f"label 캡처 {len(rows)} · 완료 {complete}/{REQUIRED_SESSIONS} · 목표 이력 {len(history)}")
    return rd.EXIT_OK


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="국장 시가 갭 시계열(모델 없음)")
    parser.add_argument("--phase", required=True, choices=("label",))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--lake-root", default=None, help="기본 = <data-root>/lake/canonical")
    return parser


def main(
    argv: list[str] | None = None,
    *,
    now: datetime | None = None,
    read_bars: Callable[..., Mapping[str, Any]] | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, "KR", moment)
    if read_bars is None:
        import stockcore

        read_bars = stockcore.lake_read_bars
    lake_root = Path(args.lake_root) if args.lake_root else data_root / "lake" / "canonical"
    return label(data_root, lake_root, moment, read_bars, log)


if __name__ == "__main__":
    raise SystemExit(main())
