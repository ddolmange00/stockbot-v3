#!/usr/bin/env python3
"""국장 시가 갭 모델이 필요로 하는 **데이터 시계열** 생산자 — 모델은 만들지 않는다.

    python scripts/ops/data_jobs/open_gap_series.py --phase capture   # 국장 개장 전(08:40 KST)
    python scripts/ops/data_jobs/open_gap_series.py --phase label     # 국장 장마감·일봉 적재 뒤(19:00 KST)

배경: 시가 갭 예측 계약(`stockbot/analysis/open_gap_forecast.py` · `open_gap_forecast.v1`)은 입력
``KORU · NQ · SPX · USD_KRW · SMSN · HYNX`` 의 개장 전 수익률로 다음 코스피 시가 갭을 내고, 학습 표본
``n_train < 60`` 이면 ``INSUFFICIENT_SAMPLE`` 이다. 저장소에 **검증된 모델은 없다**(데스크 사유
"60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다" — `refresh_desk_market_data.refresh_open_gap_forecast`).
그 표본을 만들 원장도 없었다(개장 전 입력을 그 시각에 남긴 기록이 없으면 과거로 소급할 수 없다 —
사후 값으로 채우면 미래 정보가 섞인다).

이 작업이 하는 일:

* ``capture`` — 국장 거래일 **개장 전에만**(개장 시각 이후면 거부) 입력 원값을 그 시각에 남긴다:
  Yahoo v8 chart meta(`night_market.fetch_yahoo_quotes` — 저장소의 Yahoo 조회 한 곳) 의 현재가·전일종가·
  등락%·거래소 최종 체결시각(`market_time_utc`) + 잡은 시각. 입력 이름 → 원천 심볼:
  KORU→``KORU`` · NQ→``NQ=F`` · SPX→``^GSPC`` · USD_KRW→``KRW=X`` · SMSN→``SMSN.IL``(`night_market` GDR 표).
  HYNX 는 저장소에 검증된 원천 심볼이 없어 ``excluded: 원천 미정``(짓지 않는다).
  → ``<data-root>/learning/open_gap/KR_features.jsonl`` 에 한 줄(같은 세션은 한 번만 — 두 번째는 건너뜀).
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
#: 계약 입력 이름 → (원천 심볼 | None, 원천 설명).
INPUTS: dict[str, tuple[str | None, str]] = {
    "KORU": ("KORU", "Direxion Daily MSCI South Korea Bull 3X(미장 ETF) — Yahoo chart meta"),
    "NQ": ("NQ=F", "나스닥100 E-mini 선물 연결물 — Yahoo chart meta"),
    "SPX": ("^GSPC", "S&P 500 지수 — Yahoo chart meta"),
    "USD_KRW": ("KRW=X", "USD/KRW — Yahoo chart meta(night_market.USDKRW_YAHOO_SYMBOL)"),
    "SMSN": ("SMSN.IL", "삼성전자 GDR(런던) — night_market GDR 표"),
    "HYNX": (None, "SK하이닉스 해외 대용 — 저장소에 검증된 원천 심볼 없음"),
}


def capture(
    data_root: Path, now: datetime, fetch: Callable[[tuple[tuple[str, str], ...]], list[Mapping[str, Any]]],
    log: Callable[[str], None],
) -> int:
    import exchange_calendars as xc

    calendar = xc.get_calendar("XKRX")
    today = now.astimezone(ZoneInfo("Asia/Seoul")).date().isoformat()
    if not calendar.is_session(today):
        log(f"{today} 은 국장 거래일이 아니다 — 캡처 안 함")
        return rd.EXIT_OK
    session_open = calendar.session_open(today).to_pydatetime()
    if now >= session_open:
        log(f"개장({session_open.isoformat()}) 이후 — 캡처 거부(개장 뒤 값은 개장 전 입력이 아니다)")
        return rd.EXIT_USAGE
    ledger = data_root / "learning" / "open_gap" / "KR_features.jsonl"
    if ledger.exists():
        for line in ledger.read_text(encoding="utf-8").splitlines():
            try:
                if json.loads(line).get("session_date") == today:
                    log(f"{today} 은 이미 캡처됨 — 건너뜀")
                    return rd.EXIT_OK
            except ValueError:
                continue
    wanted = tuple((symbol, name) for name, (symbol, _desc) in INPUTS.items() if symbol)
    try:
        rows = {str(r.get("symbol")): r for r in fetch(wanted)}
    except Exception as exc:
        log(f"원천 조회 실패 {type(exc).__name__}: {str(exc)[:160]}")
        return rd.EXIT_SOURCE
    inputs: dict[str, Any] = {}
    excluded: dict[str, str] = {}
    for name, (symbol, desc) in INPUTS.items():
        if symbol is None:
            excluded[name] = f"원천 미정 — {desc}"
            continue
        row = rows.get(symbol)
        if row is None:
            excluded[name] = f"조회 결과 없음({symbol})"
            continue
        inputs[name] = {
            "source_symbol": symbol,
            "current": row.get("current"),
            "prev_close": row.get("prev_close"),
            "change_pct": row.get("change_pct"),
            "market_time_utc": row.get("market_time_utc"),
        }
    entry = {
        "session_date": today,
        "captured_at_utc": rd.utc_iso(now),
        "session_open_utc": rd.utc_iso(session_open),
        "source": "Yahoo v8 chart meta(stockbot.markets.kr.sources.night_market.fetch_yahoo_quotes)",
        "inputs": inputs,
        "excluded": excluded,
    }
    ledger.parent.mkdir(parents=True, exist_ok=True)
    with open(ledger, "a", encoding="utf-8") as handle:
        handle.write(json.dumps(entry, ensure_ascii=False, allow_nan=False) + "\n")
    log(f"캡처 {today} 입력 {sorted(inputs)} 제외 {sorted(excluded)}")
    return rd.EXIT_OK if inputs else rd.EXIT_SOURCE


def kospi_daily(lake_root: Path, months: list[str], read_bars: Callable[..., Mapping[str, Any]]) -> dict[str, tuple[float, float]]:
    """{KST 날짜: (시가, 종가)} — 가장 높은 revision. 달 파티션이 없으면 그 달은 빈다."""
    best: dict[int, tuple[int, float, float]] = {}
    for month in months:
        try:
            outcome = read_bars(str(lake_root), "KR", "D1", f"{month}-01")
        except Exception:
            continue
        for row in outcome.get("rows") or []:
            if row.get("instrument_id") != BENCHMARK_ID:
                continue
            scale = 10 ** int(row["price_scale"])
            ts = int(row["ts_ns"])
            revision = int(row.get("revision") or 0)
            if ts not in best or revision > best[ts][0]:
                best[ts] = (revision, int(row["open"]) / scale, int(row["close"]) / scale)
    tz = ZoneInfo("Asia/Seoul")
    return {
        datetime.fromtimestamp(ts / 1e9, tz).date().isoformat(): (open_, close)
        for ts, (_rev, open_, close) in sorted(best.items())
    }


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
        "inputs_contract": {name: {"source_symbol": symbol, "source": desc} for name, (symbol, desc) in INPUTS.items()},
        "required_sessions": REQUIRED_SESSIONS,
        "complete_sessions": complete,
        "status": "READY_FOR_VALIDATION" if complete >= REQUIRED_SESSIONS else "COLLECTING",
        "rows": rows,
        "target_history": history,
        "target_history_blank_reason": None if history else "lake 에 KOSPI 완료 일봉 없음",
        "model": None,
        "model_blank_reason": (
            f"검증된 시가 갭 모델 없음 — 개장 전 입력이 캡처된 완료 세션 {complete}/{REQUIRED_SESSIONS}. "
            "표본이 차도 이 작업은 적합하지 않는다(특성 정의·walk-forward 검증은 모델 명세의 몫)"
        ),
    }
    out = data_root / "learning" / "open_gap" / "KR_series.json"
    rd.write_json(out, document)
    log(f"label 캡처 {len(rows)} · 완료 {complete}/{REQUIRED_SESSIONS} · 목표 이력 {len(history)}")
    return rd.EXIT_OK


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="국장 시가 갭 시계열(모델 없음)")
    parser.add_argument("--phase", required=True, choices=("capture", "label"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--lake-root", default=None, help="기본 = <data-root>/lake/canonical")
    return parser


def main(
    argv: list[str] | None = None,
    *,
    now: datetime | None = None,
    fetch: Callable[..., list[Mapping[str, Any]]] | None = None,
    read_bars: Callable[..., Mapping[str, Any]] | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, "KR", moment)
    if args.phase == "capture":
        if fetch is None:
            from stockbot.markets.kr.sources.night_market import fetch_yahoo_quotes

            fetch = fetch_yahoo_quotes
        return capture(data_root, moment, fetch, log)
    if read_bars is None:
        import stockcore

        read_bars = stockcore.lake_read_bars
    lake_root = Path(args.lake_root) if args.lake_root else data_root / "lake" / "canonical"
    return label(data_root, lake_root, moment, read_bars, log)


if __name__ == "__main__":
    raise SystemExit(main())
