"""과거 1분봉 채움(`scripts/ops/backfill_minute_bars.py` · `providers/kis_minute.py`) — 오프라인.

고정하는 계약:

* KR: 요청일 행만 쓴다(KIS 가 앞 거래일 행으로 채운 쪽은 그날의 끝) · 분 거래대금 = 그날 누적 차분 ·
  거래량 0 분은 봉이 아니다 · 날 파티션 `tf=M1/date=<D>` 에 coverage 표지 · 재실행은 호출 0
* US: 정규장(09:30~16:00 ET)만 봉 · 개장 전까지 닿지 못한 가장 이른 날은 쓰지 않는다(반쪽 하루 금지) ·
  거래량이 통합 체결이 아니라 DEGRADED
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import httpx

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO / "scripts" / "ops"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

import stockcore  # noqa: E402
from stockbot_io.normalize.bars import bar_coverage_of  # noqa: E402

_SPEC = importlib.util.spec_from_file_location(
    "backfill_minute_under_test", _REPO / "scripts" / "ops" / "backfill_minute_bars.py"
)
assert _SPEC is not None and _SPEC.loader is not None
job = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = job
_SPEC.loader.exec_module(job)

QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": "fictional-app-key",
    "KIS_QUOTE_APP_SECRET": "fictional-app-secret",
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
KR_DAYS = [date(2026, 9, 22), date(2026, 9, 23)]
US_DAYS = [date(2026, 9, 23), date(2026, 9, 24), date(2026, 9, 25)]


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def calendar_of(days: list[date], close_hour_utc: int):
    def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
        return [
            (d, int(datetime(d.year, d.month, d.day, close_hour_utc, tzinfo=UTC).timestamp()) * 10**9)
            for d in days
            if start <= d <= end
        ]

    return calendar


def kr_minutes(day: date) -> list[dict[str, str]]:
    """09:00~15:19 연속(10:00 분은 거래 0) + 15:30 종가 단일가, 오름차순. 가격 1000 + 분 % 7."""
    labels = []
    t = datetime(2026, 1, 1, 9, 0)
    while t.hour < 15 or (t.hour == 15 and t.minute < 20):
        labels.append(t.strftime("%H%M%S"))
        t += timedelta(minutes=1)
    labels.append("153000")
    rows, acml = [], 0
    for i, label in enumerate(labels):
        price = 1000 + i % 7
        volume = 0 if label == "100000" else 10 + i % 3
        acml += price * volume
        rows.append({
            "stck_bsop_date": day.strftime("%Y%m%d"),
            "stck_cntg_hour": label,
            "stck_oprc": str(price),
            "stck_hgpr": str(price + 1),
            "stck_lwpr": str(price - 1),
            "stck_prpr": str(price),
            "cntg_vol": str(volume),
            "acml_tr_pbmn": str(acml),
        })
    return rows


def kr_handler(seen: list[httpx.Request]):
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        seen.append(request)
        ymd = request.url.params["FID_INPUT_DATE_1"]
        anchor = request.url.params["FID_INPUT_HOUR_1"]
        day = datetime.strptime(ymd, "%Y%m%d").date()
        older = [d for d in KR_DAYS if d < day]
        newest_first = [r for r in reversed(kr_minutes(day)) if r["stck_cntg_hour"] <= anchor]
        filler = list(reversed(kr_minutes(older[-1]))) if older else []
        page = (newest_first + filler)[:120]  # 요청일 행이 모자라면 앞 거래일 행으로 채운다(KIS 실측)
        return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": page})

    return handler


def run(tmp_path: Path, market: str, handler, now: int, days: list[date], close_hour: int, extra=()):
    client = httpx.Client(transport=httpx.MockTransport(handler))
    argv = [
        "--market", market, "--lake-root", str(tmp_path / "lake"), "--state-dir", str(tmp_path / "state"),
        "--sessions", str(len(days)), "--pause-seconds", "0", "--no-gc", *extra,
    ]
    return job.main(
        argv, client=client, now_ns=Clock(now), environ=QUOTE_ENV,
        sessions=calendar_of(days, close_hour), sleep=lambda _s: None,
    )


def test_kr_day_is_the_requested_date_only_with_minute_turnover_and_a_rerun_calls_nothing(tmp_path: Path) -> None:
    now = int(datetime(2026, 9, 23, 12, 0, tzinfo=UTC).timestamp()) * 10**9
    seen: list[httpx.Request] = []
    assert run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, 7, ["--symbols", "005930"]) == 0
    assert len(seen) == 8  # 하루 381행 = 4콜 × 2일
    for day in KR_DAYS:
        out = stockcore.lake_read_bars(str(tmp_path / "lake"), "KR", "M1", day.isoformat())
        rows = sorted(out["rows"], key=lambda r: r["ts_ns"])
        assert len(rows) == 380  # 381 분 - 거래 0 인 10:00
        first = rows[0]
        assert datetime.fromtimestamp(first["ts_ns"] / 1e9, UTC).strftime("%H:%M") == "00:00"  # 09:00 KST
        assert first["turnover"] == first["close"] * first["volume"] and first["quality"] == "HEALTHY"
        assert all(r["quality"] == "HEALTHY" for r in rows)
        assert sum(r["turnover"] for r in rows) == int(kr_minutes(day)[-1]["acml_tr_pbmn"])
        cover = bar_coverage_of(out["source_revisions"]).coverage[("M1", day.isoformat())]
        assert cover == [("kis_domestic_minute_history", cover[0][1])] and cover[0][1].startswith("LISTED:1:")
    seen.clear()
    assert run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, 7, ["--symbols", "005930"]) == 0
    assert seen == []


def us_row(stamp: datetime) -> dict[str, str]:
    return {
        "xymd": stamp.strftime("%Y%m%d"), "xhms": stamp.strftime("%H%M%S"),
        "open": "100.0000", "high": "100.5000", "low": "99.5000", "last": "100.2500",
        "evol": "1000", "eamt": "100200.0000",
    }


def us_handler(seen: list[httpx.Request], first_stamp: datetime):
    """연장 시간 포함 04:00~19:59 ET, `first_stamp` 이후만(그보다 이전은 깊이 밖)."""
    stamps = []
    for day in US_DAYS:
        t = datetime(day.year, day.month, day.day, 4, 0)
        while t.hour < 20:
            if t >= first_stamp:
                stamps.append(t)
            t += timedelta(minutes=1)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        seen.append(request)
        keyb = request.url.params["KEYB"]
        top = datetime.strptime(keyb, "%Y%m%d%H%M%S") if keyb else stamps[-1]
        page = [s for s in stamps if s <= top][-120:]
        return httpx.Response(200, json={"rt_cd": "0", "output2": [us_row(s) for s in reversed(page)]})

    return handler


def test_us_keeps_regular_session_bars_and_skips_a_day_it_could_not_reach_whole(tmp_path: Path) -> None:
    roster = tmp_path / "state" / "us_universe_master.json"
    roster.parent.mkdir(parents=True)
    roster.write_text(
        '{"schema_version":"us_universe_master.v1","symbols":[{"symbol":"AAPL","exchange":"NASDAQ"}]}',
        encoding="utf-8",
    )
    now = int(datetime(2026, 9, 26, 2, 0, tzinfo=UTC).timestamp()) * 10**9
    seen: list[httpx.Request] = []
    # 깊이가 09-23 11:00 ET 에서 끝난다 — 09-23 정규장은 반쪽.
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    code = run(tmp_path, "US", handler, now, US_DAYS, 21, ["--symbols", "AAPL"])
    assert code == 4  # 반쪽 하루가 남았다
    assert not (tmp_path / "lake" / "bars" / "market=US" / "tf=M1" / "date=2026-09-23").exists()
    for day in US_DAYS[1:]:
        rows = stockcore.lake_read_bars(str(tmp_path / "lake"), "US", "M1", day.isoformat())["rows"]
        assert len(rows) == 390  # 09:30~15:59
        # 가격은 맞지만 분 거래량이 통합 체결이 아니다(실측 48~57%) — 전부 DEGRADED.
        assert all(r["price_scale"] == 4 and r["quality"] == "DEGRADED" for r in rows)
