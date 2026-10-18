"""과거 1분봉 채움(`scripts/ops/backfill_minute_bars.py` · `providers/kis_minute.py`) — 오프라인.

고정하는 계약:

* KR: 요청일 행만 쓴다(KIS 가 앞 거래일 행으로 채운 쪽은 그날의 끝) · 분 거래대금 = 그날 누적 차분(장후까지 한
  사슬) · 거래량 0 분은 봉이 아니다 · 정규장 = 09:00~15:30(종가 단일가 포함)이 `bars/…/tf=M1/date=<D>` 에,
  애프터마켓(15:30 뒤~20:00)은 따로 `bars_ext/…/tf=M1/date=<D>` 에 · 장후 체결이 없던 종목은 `NO_TRADE`(알려진
  0) · 정규장 행은 장후를 받기 전과 같다 · 재실행은 호출 0 · 장후만 없는 날은 다시 받아 장후만 쓴다
* US: 정규장 = 09:30~16:00:00(종가 크로스 행 포함, 조기 마감 13:00:00) · 장전(04:00~)·장후(~20:00)는 `bars_ext` ·
  개장 전까지 닿지 못한 가장 이른 날은 쓰지 않는다(반쪽 하루 금지) · 품질 = 거래대금 검사 하나(HEALTHY) ·
  `--revise` 는 2026-10-05 전의 행(전부 DEGRADED, 16:00 없음)을 lake 규칙대로 정정 revision + 새 16:00 행으로 낸다
* reader(`stockcore.bars_minute_volume`): 정규장·연장·하루 전체 세 기준이 서로 맞고, 모르는 쪽은 None
"""

from __future__ import annotations

import importlib.util
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import httpx
import pytest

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
KST = ZoneInfo("Asia/Seoul")
ET = ZoneInfo("America/New_York")
KR_DAYS = [date(2026, 9, 22), date(2026, 9, 23)]
US_DAYS = [date(2026, 9, 23), date(2026, 9, 24), date(2026, 9, 25)]
#: 장후 체결이 없는 KR 종목.
QUIET = "000660"


class Clock:
    def __init__(self, start: int) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def ns(stamp: datetime) -> int:
    return int(stamp.timestamp()) * 10**9


def calendar_of(
    days: list[date],
    tz: ZoneInfo,
    close: tuple[int, int],
    early: dict[date, tuple[int, int]] | None = None,
):
    """거래일 → 그날 정규장 마감(현지 `close`, 조기 마감 날은 `early`)."""

    def calendar(market: str, start: date, end: date) -> list[tuple[date, int]]:
        out = []
        for d in days:
            if start <= d <= end:
                h, m = (early or {}).get(d, close)
                out.append((d, ns(datetime(d.year, d.month, d.day, h, m, tzinfo=tz))))
        return out

    return calendar


def label_range(start: str, end: str) -> list[str]:
    """`start` 이상 `end` 미만 분 라벨."""
    out, t = [], datetime.strptime(start, "%H%M%S")
    stop = datetime.strptime(end, "%H%M%S")
    while t < stop:
        out.append(t.strftime("%H%M%S"))
        t += timedelta(minutes=1)
    return out


def kr_minutes(day: date, symbol: str) -> list[dict[str, str]]:
    """09:00~15:19 연속(10:00 분은 거래 0) + 15:30 종가 단일가 + (QUIET 말고) 애프터마켓 16:00~19:59, 오름차순.

    가격 1000 + i % 7 · 누적 거래대금은 하루 전체(장후 포함)로 이어진다."""
    labels = [*label_range("090000", "152000"), "153000"]
    if symbol != QUIET:
        labels += label_range("160000", "200000")
    rows, acml = [], 0
    for i, label in enumerate(labels):
        price = 1000 + i % 7
        volume = 0 if label == "100000" else 10 + i % 3
        acml += price * volume
        rows.append(
            {
                "stck_bsop_date": day.strftime("%Y%m%d"),
                "stck_cntg_hour": label,
                "stck_oprc": str(price),
                "stck_hgpr": str(price + 1),
                "stck_lwpr": str(price - 1),
                "stck_prpr": str(price),
                "cntg_vol": str(volume),
                "acml_tr_pbmn": str(acml),
            }
        )
    return rows


def kr_handler(seen: list[httpx.Request]):
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        seen.append(request)
        ymd = request.url.params["FID_INPUT_DATE_1"]
        anchor = request.url.params["FID_INPUT_HOUR_1"]
        symbol = request.url.params["FID_INPUT_ISCD"]
        day = datetime.strptime(ymd, "%Y%m%d").date()
        older = [d for d in KR_DAYS if d < day]
        newest_first = [
            r for r in reversed(kr_minutes(day, symbol)) if r["stck_cntg_hour"] <= anchor
        ]
        filler = list(reversed(kr_minutes(older[-1], symbol))) if older else []
        page = (newest_first + filler)[
            :120
        ]  # 요청일 행이 모자라면 앞 거래일 행으로 채운다(KIS 실측)
        return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": page})

    return handler


def run(tmp_path: Path, market: str, handler, now: int, days: list[date], calendar, extra=()):
    client = httpx.Client(transport=httpx.MockTransport(handler))
    argv = [
        "--market",
        market,
        "--lake-root",
        str(tmp_path / "lake"),
        "--state-dir",
        str(tmp_path / "state"),
        "--sessions",
        str(len(days)),
        "--pause-seconds",
        "0",
        "--no-gc",
        *extra,
    ]
    return job.main(
        argv,
        client=client,
        now_ns=Clock(now),
        environ=QUOTE_ENV,
        sessions=calendar,
        sleep=lambda _s: None,
    )


def read(tmp_path: Path, market: str, day: date, *, extended: bool = False) -> dict:
    return stockcore.lake_read_bars(
        str(tmp_path / "lake"), market, "M1", day.isoformat(), extended=extended
    )


def local_hm(ts_ns: int, tz: ZoneInfo) -> str:
    return datetime.fromtimestamp(ts_ns / 1e9, tz).strftime("%H:%M")


KR_CALENDAR = calendar_of(KR_DAYS, KST, (15, 30))


def test_kr_regular_day_and_after_market_go_to_separate_datasets_and_a_rerun_calls_nothing(
    tmp_path: Path,
) -> None:
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))  # 21:00 KST — 장후가 끝났다
    seen: list[httpx.Request] = []
    code = run(
        tmp_path,
        "KR",
        kr_handler(seen),
        now,
        KR_DAYS,
        KR_CALENDAR,
        ["--symbols", f"005930,{QUIET}"],
    )
    assert code == 0
    assert all(r.url.params["FID_INPUT_HOUR_1"] != "153000" for r in seen[:1])  # 첫 앵커 = 20:00
    assert seen[0].url.params["FID_INPUT_HOUR_1"] == "200000"
    for day in KR_DAYS:
        regular = read(tmp_path, "KR", day)
        rows = sorted(
            (r for r in regular["rows"] if r["instrument_id"] == "005930"), key=lambda r: r["ts_ns"]
        )
        assert len(rows) == 380  # 381 분 - 거래 0 인 10:00 — 장후를 받기 전과 같다
        assert (
            local_hm(rows[0]["ts_ns"], KST) == "09:00"
            and local_hm(rows[-1]["ts_ns"], KST) == "15:30"
        )
        assert all(r["quality"] == "HEALTHY" for r in rows)
        minutes = kr_minutes(day, "005930")
        close_acml = int(
            next(m for m in minutes if m["stck_cntg_hour"] == "153000")["acml_tr_pbmn"]
        )
        assert sum(r["turnover"] for r in rows) == close_acml
        cover = bar_coverage_of(regular["source_revisions"]).coverage[("M1", day.isoformat())]
        assert cover[0][1].startswith("LISTED:2:")

        ext = read(tmp_path, "KR", day, extended=True)
        after = sorted(ext["rows"], key=lambda r: r["ts_ns"])
        assert {r["instrument_id"] for r in after} == {"005930"}
        assert len(after) == 240 and local_hm(after[0]["ts_ns"], KST) == "16:00"
        assert local_hm(after[-1]["ts_ns"], KST) == "19:59"
        # 누적 사슬이 장후까지 이어진다: 장후 거래대금 합 = 하루 누적 - 15:30 누적.
        assert all(r["quality"] == "HEALTHY" for r in after)
        assert sum(r["turnover"] for r in after) == int(minutes[-1]["acml_tr_pbmn"]) - close_acml
        status = bar_coverage_of(ext["source_revisions"]).statuses
        assert status == {("M1", day.isoformat(), QUIET): "NO_TRADE"}

        volume = stockcore.bars_minute_volume(str(tmp_path / "lake"), "KR", day.isoformat())
        samsung, quiet = volume["005930"], volume[QUIET]
        assert samsung["regular"] == sum(r["volume"] for r in rows)
        assert (samsung["pre"], samsung["after"]) == (0, sum(r["volume"] for r in after))
        assert samsung["full_day"] == samsung["regular"] + samsung["extended"]
        assert quiet["extended"] == 0 and quiet["full_day"] == quiet["regular"]
        assert (
            samsung["basis"] == "KRX_ONLY"
        )  # J 구분 = KRX 체결만, 넥스트레이드 제외(2026-10-05 리드)
    seen.clear()
    assert (
        run(
            tmp_path,
            "KR",
            kr_handler(seen),
            now,
            KR_DAYS,
            KR_CALENDAR,
            ["--symbols", f"005930,{QUIET}"],
        )
        == 0
    )
    assert seen == []


def test_kr_a_day_without_its_after_market_is_fetched_again_for_it_only(tmp_path: Path) -> None:
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    args = ["--symbols", "005930"]
    assert (
        run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, [*args, "--no-extended"])
        == 0
    )
    before = {day: read(tmp_path, "KR", day)["generation"] for day in KR_DAYS}
    assert not (tmp_path / "lake" / "bars_ext").exists()
    seen.clear()
    assert run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, args) == 0
    assert seen  # 장후가 없는 날을 다시 받았다
    for day in KR_DAYS:
        assert read(tmp_path, "KR", day)["generation"] == before[day]  # 정규장은 다시 쓰지 않았다
        assert len(read(tmp_path, "KR", day, extended=True)["rows"]) == 240


def test_kr_after_market_is_not_written_before_it_ends(tmp_path: Path) -> None:
    # 2026-09-23 17:00 KST: 09-23 장후가 아직이다 — 정규장만 쓰고, 다음 실행의 몫은 실패가 아니다.
    now = ns(datetime(2026, 9, 23, 8, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    assert (
        run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, ["--symbols", "005930"])
        == 0
    )
    assert len(read(tmp_path, "KR", date(2026, 9, 23))["rows"]) == 380
    ext = stockcore.bars_instruments(
        str(tmp_path / "lake"), "KR", "M1", "2026-09-23", extended=True, with_no_trade=True
    )
    assert ext == set()
    volume = stockcore.bars_minute_volume(str(tmp_path / "lake"), "KR", "2026-09-23")["005930"]
    assert (
        volume["regular"] is not None and volume["extended"] is None and volume["full_day"] is None
    )


def us_row(stamp: datetime, volume: int = 1000) -> dict[str, str]:
    return {
        "xymd": stamp.strftime("%Y%m%d"),
        "xhms": stamp.strftime("%H%M%S"),
        "open": "100.0000",
        "high": "100.5000",
        "low": "99.5000",
        "last": "100.2500",
        "evol": str(volume),
        "eamt": f"{volume * 100.2:.4f}",
    }


def us_stamps(first_stamp: datetime) -> list[datetime]:
    stamps = []
    for day in US_DAYS:
        t = datetime(day.year, day.month, day.day, 4, 0)
        while t.hour < 20:
            if t >= first_stamp:
                stamps.append(t)
            t += timedelta(minutes=1)
    return stamps


def us_handler(seen: list[httpx.Request], first_stamp: datetime):
    """연장 시간 포함 04:00~19:59 ET, `first_stamp` 이후만(그보다 이전은 깊이 밖). 16:00:00 행 = 종가 크로스."""
    stamps = us_stamps(first_stamp)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        seen.append(request)
        keyb = request.url.params["KEYB"]
        top = datetime.strptime(keyb, "%Y%m%d%H%M%S") if keyb else stamps[-1]
        page = [s for s in stamps if s <= top][-120:]
        rows = [
            us_row(s, 80_000 if (s.hour, s.minute) == (16, 0) else 1000) for s in reversed(page)
        ]
        return httpx.Response(200, json={"rt_cd": "0", "output2": rows})

    return handler


def us_roster(tmp_path: Path) -> None:
    roster = tmp_path / "state" / "us_universe_master.json"
    roster.parent.mkdir(parents=True, exist_ok=True)
    roster.write_text(
        '{"schema_version":"us_universe_master.v1","symbols":[{"symbol":"AAPL","exchange":"NASDAQ"}]}',
        encoding="utf-8",
    )


#: 2026-09-26 02:00 UTC = 09-25 22:00 EDT — 09-25 장후까지 끝났다.
US_NOW = ns(datetime(2026, 9, 26, 2, 0, tzinfo=UTC))


def test_us_regular_session_holds_the_closing_cross_and_extended_hours_are_apart(
    tmp_path: Path,
) -> None:
    us_roster(tmp_path)
    seen: list[httpx.Request] = []
    # 깊이가 09-23 11:00 ET 에서 끝난다 — 09-23 정규장은 반쪽.
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    code = run(
        tmp_path,
        "US",
        handler,
        US_NOW,
        US_DAYS,
        calendar_of(US_DAYS, ET, (16, 0)),
        ["--symbols", "AAPL"],
    )
    assert code == 4  # 반쪽 하루가 남았다
    assert not (tmp_path / "lake" / "bars" / "market=US" / "tf=M1" / "date=2026-09-23").exists()
    assert not (tmp_path / "lake" / "bars_ext" / "market=US" / "tf=M1" / "date=2026-09-23").exists()
    for day in US_DAYS[1:]:
        rows = sorted(read(tmp_path, "US", day)["rows"], key=lambda r: r["ts_ns"])
        assert len(rows) == 391  # 09:30~15:59 + 16:00:00 종가 크로스
        assert local_hm(rows[-1]["ts_ns"], ET) == "16:00" and rows[-1]["volume"] == 80_000
        # 가격·거래대금 검사 하나 — 거래량 기준(거래소 체결만)은 품질이 아니다.
        assert all(r["price_scale"] == 4 and r["quality"] == "HEALTHY" for r in rows)
        ext = sorted(read(tmp_path, "US", day, extended=True)["rows"], key=lambda r: r["ts_ns"])
        pre = [r for r in ext if local_hm(r["ts_ns"], ET) < "09:30"]
        after = [r for r in ext if local_hm(r["ts_ns"], ET) > "16:00"]
        assert (len(pre), len(after), len(ext)) == (330, 239, 569)  # 04:00~09:29 · 16:01~19:59
        volume = stockcore.bars_minute_volume(str(tmp_path / "lake"), "US", day.isoformat())["AAPL"]
        assert volume["regular"] == 390 * 1000 + 80_000
        assert (volume["pre"], volume["after"]) == (330_000, 239_000)
        assert volume["full_day"] == volume["regular"] + volume["extended"] == 1_039_000
        assert volume["basis"] == "EXCHANGE_PRINTS_ONLY"
    assert stockcore.volume_basis("US", "kis_overseas_minute") == "EXCHANGE_PRINTS_ONLY"
    assert stockcore.volume_basis("US", "kis_overseas_dailyprice") == "CONSOLIDATED"


def test_us_early_close_ends_the_regular_session_at_13_00(tmp_path: Path) -> None:
    us_roster(tmp_path)
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 0, 0))
    calendar = calendar_of(US_DAYS, ET, (16, 0), early={date(2026, 9, 24): (13, 0)})
    assert (
        run(tmp_path, "US", handler, US_NOW, US_DAYS, calendar, ["--symbols", "AAPL"]) == 4
    )  # 09-23 장전은 깊이 밖
    rows = sorted(read(tmp_path, "US", date(2026, 9, 24))["rows"], key=lambda r: r["ts_ns"])
    assert len(rows) == 211 and local_hm(rows[-1]["ts_ns"], ET) == "13:00"  # 09:30~13:00
    ext = read(tmp_path, "US", date(2026, 9, 24), extended=True)["rows"]
    assert (
        min(local_hm(r["ts_ns"], ET) for r in ext if local_hm(r["ts_ns"], ET) > "12:00") == "13:01"
    )
    assert len(ext) == 330 + (20 - 13) * 60 - 1  # 장전 + 13:01~19:59 — 16:00 행도 장후다


def test_us_revise_publishes_the_corrected_sessions_as_new_revisions(tmp_path: Path) -> None:
    us_roster(tmp_path)
    day = date(2026, 9, 24)
    lake = str(tmp_path / "lake")
    # 2026-10-05 전의 행: 09:30~15:59 만, 전부 DEGRADED(같은 값), 그날 밤에 받았다.
    old_pit = ns(datetime(2026, 9, 24, 20, 30, tzinfo=ET))
    old = []
    for stamp in us_stamps(datetime(2026, 9, 24, 9, 30)):
        if stamp.date() != day or not (9, 30) <= (stamp.hour, stamp.minute) < (16, 0):
            continue
        old.append(
            {
                "instrument_id": "AAPL",
                "market": "US",
                "ts_ns": ns(stamp.replace(tzinfo=ET)),
                "open": 1_000_000,
                "high": 1_005_000,
                "low": 995_000,
                "close": 1_002_500,
                "price_scale": 4,
                "volume": 1000,
                "turnover": 1_002_000_000,
                "pit_available_at_ns": old_pit,
                "quality": "DEGRADED",
                "source_id": "kis_overseas_minute",
                "revision": 0,
            }
        )
    stockcore.lake_commit_bars(
        lake,
        "US",
        "M1",
        day.isoformat(),
        old,
        writer_id="old-rule",
        source_revisions=["old"],
        expected_prev=0,
    )
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 0, 0))
    calendar = calendar_of([day], ET, (16, 0))
    # 다시 받지 않으면 정규장은 그대로다(장전·장후만 새로 쓴다).
    assert run(tmp_path, "US", handler, US_NOW, [day], calendar, ["--symbols", "AAPL"]) == 0
    assert len(read(tmp_path, "US", day)["rows"]) == 390
    assert len(read(tmp_path, "US", day, extended=True)["rows"]) == 569
    # --revise: 품질 정정은 revision 1 로 덧붙고(기존 행은 그대로), 16:00 행은 새 봉이다.
    assert (
        run(tmp_path, "US", handler, US_NOW, [day], calendar, ["--symbols", "AAPL", "--revise"])
        == 0
    )
    rows = read(tmp_path, "US", day)["rows"]
    by_rev: dict[int, list[dict]] = {}
    for row in rows:
        by_rev.setdefault(row["revision"], []).append(row)
    assert len(by_rev[0]) == 391 and len(by_rev[1]) == 390
    assert all(r["quality"] == "DEGRADED" for r in by_rev[0] if r["pit_available_at_ns"] == old_pit)
    assert all(r["quality"] == "HEALTHY" for r in by_rev[1])

    # A Python reader takes either at the quality its values earn — the old label and the new read alike.
    def effective(row: dict) -> str:
        return stockcore.effective_bar_quality(
            "US",
            row["source_id"],
            row["quality"],
            row["low"],
            row["high"],
            row["volume"],
            row["turnover"],
        )

    assert {effective(r) for r in rows} == {"HEALTHY"}
    # 거래대금이 없는 분은 가격 품질로 HEALTHY(리드 46 2026-10-13: 가격과 거래대금을 따로), 봉과 모순되는
    # 거래대금은 DEGRADED.
    assert (
        stockcore.effective_bar_quality("US", "kis-rest", "HEALTHY", 995_000, 1_005_000, 1000, None)
        == "HEALTHY"
    )
    assert (
        stockcore.effective_bar_quality(
            "US", "kis-rest", "HEALTHY", 995_000, 1_005_000, 1000, 2_000_000_000
        )
        == "DEGRADED"
    )
    assert stockcore.effective_bar_quality(
        "US", "kis-ws", "DEGRADED", 995_000, 1_005_000, 1000, 1_002_000_000
    ) == ("DEGRADED")
    cross = [r for r in by_rev[0] if local_hm(r["ts_ns"], ET) == "16:00"]
    assert len(cross) == 1 and cross[0]["volume"] == 80_000 and cross[0]["quality"] == "HEALTHY"
    # 정정 뒤의 reader: 분마다 최신 revision 하나 — 정규장 거래량에 종가 크로스가 들어 있다.
    volume = stockcore.bars_minute_volume(lake, "US", day.isoformat())["AAPL"]
    assert volume["regular"] == 390 * 1000 + 80_000 and volume["regular_minutes"] == 391
    # 같은 값으로 한 번 더: 새 행 없음.
    assert (
        run(tmp_path, "US", handler, US_NOW, [day], calendar, ["--symbols", "AAPL", "--revise"])
        == 0
    )
    assert len(read(tmp_path, "US", day)["rows"]) == 781


def _universe(path: Path, market: str, symbols: list[str]) -> Path:
    import json

    members = [{"instrument_id": s, "symbol": s} for s in symbols]
    doc = {"schema": "stockbot_universe.v1", "market": market, "members": members}
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path


def test_the_runners_universe_file_joins_the_symbols_and_another_market_is_refused(
    tmp_path: Path,
) -> None:
    us = _universe(tmp_path / "us.json", "US", ["AAPL", "msft", ""])
    assert job.universe_symbols(us, "US") == ["AAPL", "MSFT"]
    with pytest.raises(ValueError, match="is not KR"):
        job.universe_symbols(us, "KR")
    bad = tmp_path / "bad.json"
    bad.write_text('{"schema": "other"}', encoding="utf-8")
    with pytest.raises(ValueError, match=r"stockbot_universe\.v1"):
        job.universe_symbols(bad, "US")


def test_the_benchmark_and_reference_etfs_have_their_venues_and_a_class_share_its_kis_symbol(
    tmp_path: Path,
) -> None:
    # SPY · QQQ · XLK are in no common-stock roster: the committed benchmark and reference ETF lists name
    # their venues. BRK.B goes out as KIS writes it, BRK/B, and its rows keep the master id.
    roster = tmp_path / "state" / "us_universe_master.json"
    roster.parent.mkdir(parents=True, exist_ok=True)
    roster.write_text(
        '{"schema_version":"us_universe_master.v1","symbols":[{"symbol":"BRK.B","exchange":"NYSE"}]}',
        encoding="utf-8",
    )
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    run(
        tmp_path,
        "US",
        handler,
        US_NOW,
        US_DAYS,
        calendar_of(US_DAYS, ET, (16, 0)),
        ["--symbols", "SPY,QQQ,XLK,BRK.B"],
    )
    assert {(r.url.params["SYMB"], r.url.params["EXCD"]) for r in seen} == {
        ("SPY", "AMS"),
        ("QQQ", "NAS"),
        ("XLK", "AMS"),
        ("BRK/B", "NYS"),
    }
    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob("US-*.log")
    assert '"unsupported": []' in log.read_text(encoding="utf-8")
    held = {row["instrument_id"] for row in read(tmp_path, "US", US_DAYS[-1])["rows"]}
    assert held == {"SPY", "QQQ", "XLK", "BRK.B"}


def test_a_holding_spelled_unlike_the_master_is_reported_with_its_source_and_the_rest_runs(
    tmp_path: Path,
) -> None:
    # The Toss store spells a class share its own way (unobserved; "BRK/B" stands in): that one
    # symbol is not called and is reported with the source that named it — the run goes on.
    import json
    import sqlite3

    us_roster(tmp_path)
    store = tmp_path / "state" / "toss_account.sqlite"
    db = sqlite3.connect(store)
    db.executescript(
        """
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
        CREATE TABLE snapshot_latest (id INTEGER PRIMARY KEY CHECK (id = 1), sync_id TEXT,
          snapshot_id TEXT NOT NULL, observed_at TEXT NOT NULL, doc TEXT NOT NULL,
          written_at_us INTEGER NOT NULL) STRICT;
        CREATE TABLE orders (order_id TEXT PRIMARY KEY, sort_stamp TEXT NOT NULL, doc TEXT NOT NULL,
          written_at_us INTEGER NOT NULL) STRICT;
        """
    )
    db.execute("INSERT INTO meta (key, value) VALUES ('schema', 'toss_account.v1')")
    positions = [
        {"symbol": s, "market": "US", "quantity": 1, "name": "x"} for s in ("AAPL", "BRK/B")
    ]
    doc = {"observed_at": "2026-10-04T10:00:00Z", "positions": positions}
    db.execute(
        "INSERT INTO snapshot_latest VALUES (1, 's1', 'snap-1', '2026-10-04T10:00:00Z', ?, 1)",
        (json.dumps(doc),),
    )
    db.commit()
    db.close()
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    code = run(
        tmp_path,
        "US",
        handler,
        US_NOW,
        US_DAYS,
        calendar_of(US_DAYS, ET, (16, 0)),
        ["--holdings", str(store)],
    )
    assert code == 4
    assert {r.url.params["SYMB"] for r in seen} == {"AAPL"}
    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob("US-*.log")
    text = log.read_text(encoding="utf-8")
    assert '"unsupported_sources": {"BRK/B": ["holdings:toss_account.sqlite"]}' in text, text[-600:]


def test_a_versions_folder_joins_the_members_of_the_version_valid_today(tmp_path: Path) -> None:
    import json

    folder = tmp_path / "us_universe"
    folder.mkdir()
    for valid_from, symbols in (("2026-01-02", ["AAPL"]), ("2099-01-02", ["AAPL", "MSFT"])):
        doc = {
            "schema": "stockbot_universe.v1",
            "universe_id": "US_LIQUIDITY_FLOOR",
            "market": "US",
            "valid_from": valid_from,
            "members": [{"instrument_id": s, "symbol": s} for s in symbols],
        }
        (folder / f"US_LIQUIDITY_FLOOR@{valid_from}.json").write_text(
            json.dumps(doc), encoding="utf-8"
        )
    assert job.universe_symbols(folder, "US") == ["AAPL"]


def test_a_universe_file_selects_the_minutes_the_runner_seeds_from(tmp_path: Path) -> None:
    us_roster(tmp_path)
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    universe = _universe(tmp_path / "us_universe.json", "US", ["AAPL"])
    run(
        tmp_path,
        "US",
        handler,
        US_NOW,
        US_DAYS,
        calendar_of(US_DAYS, ET, (16, 0)),
        ["--universe-file", str(universe)],
    )
    assert {r.url.params["SYMB"] for r in seen} == {"AAPL"}
    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob("US-*.log")
    assert '"universe:us_universe.json": 1' in log.read_text(encoding="utf-8")


def test_the_runners_hot_demand_selects_its_intraday_set_with_its_as_of(tmp_path: Path) -> None:
    """리드 6e 2026-10-14: 러너 hot_demand.v1 (공용 판독 stockbot_io.hot_demand) — 그 시장의 보유·주문·대기 진입·
    시나리오 준비 후보만. 관찰 후보·다른 시장은 아니다. 낡은 문서도 따르고 그 사실과 produced_at 을 로그에 남긴다."""
    import json

    us_roster(tmp_path)
    seen: list[httpx.Request] = []
    handler = us_handler(seen, datetime(2026, 9, 23, 11, 0))
    produced = US_NOW - 3_600 * 1_000_000_000
    demand = tmp_path / "hot_demand.v1.json"
    demand.write_text(json.dumps({
        "schema": "hot_demand.v1", "produced_at_ns": produced, "producer": "stock-runtime:1", "unplaced": [],
        "entries": [
            {"market": "US", "instrument_id": "AAPL", "reason": "OPEN_POSITION", "requested_at_ns": 1},
            {"market": "US", "instrument_id": "MSFT", "reason": "ENTRY_NEAR_CANDIDATE", "priority": 2,
             "requested_at_ns": 1},
            {"market": "KR", "instrument_id": "005930", "reason": "OPEN_POSITION", "requested_at_ns": 1},
        ],
    }), encoding="utf-8")
    run(tmp_path, "US", handler, US_NOW, US_DAYS, calendar_of(US_DAYS, ET, (16, 0)), ["--hot-demand", str(demand)])
    assert {r.url.params["SYMB"] for r in seen} == {"AAPL"}
    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob("US-*.log")
    text = log.read_text(encoding="utf-8")
    assert '"hot_demand": 1' in text
    assert "produced_at 2026-09-26T01:00:00+00:00" in text and "stale hot demand" in text


# ── 구조적으로 분봉이 없는 날(리드 2026-10-07) ─────────────────────────────────────────────

HALTED, GAP, LISTED = "000020", "000030", "000040"


#: 시험 분봉(`kr_minutes`)의 하루: 시가 1000 · 고가 1007 · 저가 999 · 15:30 종가 단일가 1002 — 일봉 보드가 같은
#: 원주가 하루를 말해야 원주가 대조(SB-43)를 지난다.
BOARD_PRICES = {"open": 1000, "high": 1007, "low": 999, "close": 1002}


def seed_daily_board(tmp_path: Path, scale: int = 1) -> None:
    """KR_DAYS 의 일봉 보드(종목 100 + 시험 종목): HALTED 는 09-23 거래량 0 봉 · LISTED 는 09-23 상장.

    `scale` ≠ 1 = 보드가 분봉과 다른 가격 기준(분봉 = 일봉 × `scale`, 수정주가로 받은 분봉의 모양)."""
    from decimal import Decimal

    from stockbot_io.normalize.bars import bars_row, session_open_ns

    def bar(symbol: str, day: date, volume: int) -> dict:
        return bars_row(
            instrument_id=symbol, market="KR", ts_ns=session_open_ns("KR", day.isoformat()),
            prices={k: Decimal(v) / scale for k, v in BOARD_PRICES.items()}, volume=volume,
            turnover=volume * 1000 if volume else None, pit_available_at_ns=ns(datetime(2026, 9, 23, 0, 0, tzinfo=UTC)),
            quality="HEALTHY" if volume else "DEGRADED", source_id="krx_openapi",
        )  # fmt: skip

    rows = [bar(f"9{i:04d}0", day, 10) for i in range(100) for day in KR_DAYS]
    rows += [bar(s, day, 10) for s in ("005930", GAP) for day in KR_DAYS]
    rows += [bar(HALTED, KR_DAYS[0], 10), bar(HALTED, KR_DAYS[1], 0), bar(LISTED, KR_DAYS[1], 10)]
    rows.sort(key=lambda r: (r["instrument_id"], r["ts_ns"]))
    stockcore.lake_commit_bars(
        str(tmp_path / "lake"), "KR", "D1", "2026-09-01", rows, writer_id="test.board",
        source_revisions=["id-scheme:raw", "board:fixture"], expected_prev=0,
    )  # fmt: skip


def gap_handler(seen: list[httpx.Request], *, gap: bool):
    inner = kr_handler(seen)

    def handler(request: httpx.Request) -> httpx.Response:
        params = request.url.params
        if (
            gap
            and params.get("FID_INPUT_ISCD") == GAP
            and params.get("FID_INPUT_DATE_1") == "20260923"
        ):
            seen.append(request)
            return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": []})
        return inner(request)

    return handler


def done_summary(tmp_path: Path) -> dict:
    import json

    log = (tmp_path / "state" / "logs" / "backfill_minute" / "KR-2026-09-23.log").read_text(
        encoding="utf-8"
    )
    line = [x for x in log.splitlines() if "done exit=" in x][-1]
    return json.loads(line[line.index("{") :])


@pytest.mark.parametrize("gap", [True, False])
def test_a_halted_or_unlisted_day_is_structural_and_only_a_traded_day_without_minutes_is_incomplete(
    tmp_path: Path, gap: bool
) -> None:
    seed_daily_board(tmp_path)
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    symbols = f"005930,{HALTED},{GAP},{LISTED}"
    code = run(
        tmp_path,
        "KR",
        gap_handler(seen, gap=gap),
        now,
        KR_DAYS,
        KR_CALENDAR,
        ["--symbols", symbols],
    )
    asked = {(r.url.params["FID_INPUT_ISCD"], r.url.params["FID_INPUT_DATE_1"]) for r in seen}
    # 일봉 보드가 말하는 날은 부르지 않는다: 거래정지(거래량 0 봉)와 상장 전.
    assert (HALTED, "20260923") not in asked and (LISTED, "20260922") not in asked
    assert (HALTED, "20260922") in asked and (GAP, "20260923") in asked
    summary = done_summary(tmp_path)
    assert summary["structural_no_trade"] == 1 and summary["structural_no_trade_first"] == [
        f"{HALTED}:2026-09-23"
    ]
    assert summary["structural_prelisting"] == 1 and summary["structural_prelisting_first"] == [
        f"{LISTED}:2026-09-22"
    ]
    # 거래한 날(일봉 거래량 > 0)인데 분봉이 없으면 진짜 결손 — 종료코드 4 는 이것뿐이다.
    assert summary["incomplete"] == (1 if gap else 0)
    assert code == (job.EXIT_PARTIAL if gap else 0)


def test_a_session_whose_daily_board_is_not_in_yet_is_called_and_its_empty_day_deferred(tmp_path: Path) -> None:
    """국장 일봉은 다음 날 아침에 들어온다 — 저녁 실행의 그날은 판정하지 않고 부른다(구조적 0). 원천이 그날 행을 하나도
    주지 않은 종목·날은 결손(4)이 아니라 판정 보류다: 장부에 ``deferred`` 로 남아 다음 거래일 09:35 재확인이 보드로
    판정한다(T4.6 — 2026-10-07~16 저녁의 4 는 모두 이것이었다)."""
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    code = run(
        tmp_path,
        "KR",
        gap_handler(seen, gap=True),
        now,
        KR_DAYS,
        KR_CALENDAR,
        ["--symbols", f"{HALTED},{GAP}"],
    )
    summary = done_summary(tmp_path)
    assert summary["structural_no_trade"] == 0 and summary["structural_prelisting"] == 0
    assert (HALTED, "20260923") in {
        (r.url.params["FID_INPUT_ISCD"], r.url.params["FID_INPUT_DATE_1"]) for r in seen
    }
    assert summary["incomplete"] == 0 and summary["pending_judgement"] == 1
    assert summary["pending_judgement_first"] == [f"{GAP}:2026-09-23:SOURCE_EMPTY"]
    assert code == job.EXIT_OK
    entry = job.IncompleteLedger(tmp_path / "state" / "backfill_minute" / "incomplete.KR.json").entries
    assert entry[f"{GAP}:2026-09-23"]["cause"] == job.CAUSE_PENDING and entry[f"{GAP}:2026-09-23"]["deferred"]


# ── SB-43 / SB-43b ────────────────────────────────────────────────────────────────────────────────


def test_a_closing_auction_labelled_after_the_close_is_moved_to_the_close_on_krx_only() -> None:
    from stockbot_io.providers import kis_minute

    def collected(*labels: str) -> dict:
        return {label: ({"stck_cntg_hour": label}, None) for label in labels}

    late = collected("151900", "153200", "160000")
    assert kis_minute.closing_auction_relabel(late, "153000", "J") == "153200"
    assert sorted(late) == ["151900", "153000", "160000"]
    assert late["153000"][0]["stck_cntg_hour"] == "153200"  # the row itself is untouched
    # a 15:30 row already there, a row past the window, NXT / the consolidated board: nothing moves
    on_time = collected("153000", "153200")
    assert (
        kis_minute.closing_auction_relabel(on_time, "153000", "J") is None and "153200" in on_time
    )
    assert kis_minute.closing_auction_relabel(collected("154000"), "153000", "J") is None
    for board in ("NX", "UN"):
        nxt = collected("151900", "153200")
        assert kis_minute.closing_auction_relabel(nxt, "153000", board) is None
        assert "153200" in nxt and "153000" not in nxt
    # only the first row inside the window is the auction
    two = collected("153100", "153500")
    assert kis_minute.closing_auction_relabel(two, "153000", "J") == "153100"
    assert sorted(two) == ["153000", "153500"]


def auction_late_handler(seen: list[httpx.Request]):
    """`kr_handler`, but 005930's closing auction comes labelled 15:32 (KIS, SB-43b) and every request is J."""
    inner = kr_handler(seen)

    def handler(request: httpx.Request) -> httpx.Response:
        response = inner(request)
        if request.url.path == "/oauth2/tokenP":
            return response
        assert request.url.params["FID_COND_MRKT_DIV_CODE"] == "J"  # KRX only — never NXT/UN
        body = response.json()
        if request.url.params["FID_INPUT_ISCD"] == "005930":
            for row in body["output2"]:
                if row["stck_cntg_hour"] == "153000":
                    row["stck_cntg_hour"] = "153200"
        return httpx.Response(200, json=body)

    return handler


def test_a_closing_auction_labelled_15_32_lands_in_the_regular_session_even_before_the_after_market_ends(
    tmp_path: Path,
) -> None:
    # 2026-09-23 16:30 KST: the after-market is not over, so extended rows are not kept — before the fix
    # the 15:32 auction row (classified AFTER) was dropped and the regular session ended at 15:19.
    now = ns(datetime(2026, 9, 23, 7, 30, tzinfo=UTC))
    seen: list[httpx.Request] = []
    code = run(
        tmp_path,
        "KR",
        auction_late_handler(seen),
        now,
        KR_DAYS,
        KR_CALENDAR,
        ["--symbols", "005930"],
    )
    assert code == 0
    day = date(2026, 9, 23)
    got = read(tmp_path, "KR", day)
    rows = sorted(
        (r for r in got["rows"] if r["instrument_id"] == "005930"), key=lambda r: r["ts_ns"]
    )
    assert len(rows) == 380 and local_hm(rows[-1]["ts_ns"], KST) == "15:30"
    auction = next(m for m in kr_minutes(day, "005930") if m["stck_cntg_hour"] == "153000")
    assert rows[-1]["volume"] == int(auction["cntg_vol"]) and rows[-1]["close"] == int(
        auction["stck_prpr"]
    )
    assert f"auction-relabel:M1:{day.isoformat()}:005930:153200" in got["source_revisions"]


def test_a_day_off_the_raw_daily_close_is_not_written(tmp_path: Path) -> None:
    # the board says the day closed at a tenth of what the minutes say: minutes on another price basis
    seed_daily_board(tmp_path, scale=10)
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    code = run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, ["--symbols", "005930"])
    summary = done_summary(tmp_path)
    assert code == job.EXIT_PARTIAL
    assert summary["basis_mismatch"] == len(KR_DAYS)
    assert all(m.startswith("005930:") for m in summary["basis_mismatch_first"])
    for day in KR_DAYS:
        regular = tmp_path / "lake" / "bars" / "market=KR" / "tf=M1" / f"date={day.isoformat()}"
        assert not regular.exists() or "005930" not in {
            r["instrument_id"] for r in read(tmp_path, "KR", day)["rows"]
        }


def test_a_day_on_the_raw_daily_close_is_written(tmp_path: Path) -> None:
    seed_daily_board(tmp_path)
    now = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    seen: list[httpx.Request] = []
    code = run(tmp_path, "KR", kr_handler(seen), now, KR_DAYS, KR_CALENDAR, ["--symbols", "005930"])
    assert code == 0 and done_summary(tmp_path)["basis_mismatch"] == 0
    for day in KR_DAYS:
        assert (
            len([r for r in read(tmp_path, "KR", day)["rows"] if r["instrument_id"] == "005930"])
            == 380
        )


# ── 결손 원인 코드(리드 46 2026-10-13) ──────────────────────────────────────────


def _cal(market: str, start: date, end: date) -> list[tuple[date, int]]:
    """월~금 거래일 달력(마감 15:30)."""
    out, day = [], start
    while day <= end:
        if day.weekday() < 5:
            out.append((day, int(datetime(day.year, day.month, day.day, 15, 30, tzinfo=KST).timestamp() * 1e9)))
        day += timedelta(days=1)
    return out


def _at(day: str, hh: int, mm: int) -> int:
    d = date.fromisoformat(day)
    return int(datetime(d.year, d.month, d.day, hh, mm, tzinfo=KST).timestamp() * 1e9)


def test_the_recheck_instant_is_the_next_session_0935() -> None:
    assert job.recheck_ns("KR", date(2026, 10, 13), _cal) == _at("2026-10-14", 9, 35)
    assert job.recheck_ns("KR", date(2026, 10, 16), _cal) == _at("2026-10-19", 9, 35)  # Friday -> Monday


def test_the_ledger_tells_a_late_fill_from_a_permanent_gap(tmp_path: Path) -> None:
    path = tmp_path / "backfill_minute" / "incomplete.KR.json"
    day = date(2026, 10, 13)
    due = job.recheck_ns("KR", day, _cal)
    ledger = job.IncompleteLedger(path)
    assert ledger.observe("469900", day, False, "SOURCE_EMPTY", _at("2026-10-13", 20, 30), due) == job.CAUSE_PENDING
    assert ledger.observe("290560", day, False, "PAGE_LIMIT", _at("2026-10-13", 20, 30), due) == job.CAUSE_PENDING
    assert ledger.observe("005930", day, True, None, _at("2026-10-13", 20, 30), due) is None  # never short: no entry
    ledger.save(_at("2026-10-13", 20, 35))

    again = job.IncompleteLedger(path)
    assert again.pending() == {"469900": {day}, "290560": {day}}
    # The 09:35 recheck: one is whole now (the source filled late), the other still short (a permanent gap).
    assert again.observe("469900", day, True, None, _at("2026-10-14", 9, 36), due) == job.CAUSE_LATE_FILL
    assert again.observe("290560", day, False, "PAGE_LIMIT", _at("2026-10-14", 9, 36), due) == job.CAUSE_PERMANENT
    again.save(_at("2026-10-14", 9, 37))
    entries = job.IncompleteLedger(path).entries
    assert entries["469900:2026-10-13"]["cause"] == job.CAUSE_LATE_FILL
    assert entries["290560:2026-10-13"]["reason"] == "PAGE_LIMIT" and len(entries["290560:2026-10-13"]["runs"]) == 2
    assert job.IncompleteLedger(path).pending() == {}


def test_a_short_day_seen_only_after_the_recheck_instant_is_permanent_at_once(tmp_path: Path) -> None:
    ledger = job.IncompleteLedger(tmp_path / "l.json")
    day = date(2026, 9, 1)
    assert ledger.observe("012205", day, False, "SOURCE_EMPTY", _at("2026-10-13", 20, 30),
                          job.recheck_ns("KR", day, _cal)) == job.CAUSE_PERMANENT  # fmt: skip


# ── 판정 보류 · 보드 밖 · 닫힌 종목(T4.6, 2026-10-18) ─────────────────────────────────────────────

OFF = "000050"


def test_a_deferred_day_is_judged_once_and_an_unjudged_one_is_closed_missed(tmp_path: Path) -> None:
    path = tmp_path / "backfill_minute" / "incomplete.KR.json"
    day = date(2026, 10, 13)
    due = job.recheck_ns("KR", day, _cal)
    evening = _at("2026-10-13", 20, 30)
    ledger = job.IncompleteLedger(path)
    for symbol in ("290560", "469900", "012205"):
        assert ledger.observe(symbol, day, False, "SOURCE_EMPTY", evening, due) == job.CAUSE_PENDING
    ledger.defer("290560", day)
    ledger.defer("469900", day)  # 012205: counted as incomplete that evening (exit 4), not deferred
    ledger.save(evening)

    again = job.IncompleteLedger(path)
    # The 09:35 recheck judges 290560 by the board; nobody judges 469900.
    assert again.judge("290560", day, "STRUCTURAL_NO_TRADE", _at("2026-10-14", 9, 36), "D1 board")
    assert not again.judge("290560", day, "STRUCTURAL_NO_TRADE", _at("2026-10-14", 9, 37), "D1 board")  # judged once
    assert not again.judge("005930", day, "STRUCTURAL_NO_TRADE", _at("2026-10-14", 9, 37), "D1 board")  # no entry
    due_of = lambda d: job.recheck_ns("KR", d, _cal)  # noqa: E731
    assert again.close_missed(_at("2026-10-14", 9, 30), due_of) == []  # before its recheck instant
    assert again.close_missed(_at("2026-10-14", 20, 30), due_of) == ["469900:2026-10-13"]
    assert again.close_missed(_at("2026-10-15", 20, 30), due_of) == []  # surfaced once, not every day
    entries = again.entries
    assert entries["290560:2026-10-13"]["cause"] == "STRUCTURAL_NO_TRADE"
    assert entries["469900:2026-10-13"]["cause"] == job.CAUSE_MISSED
    # The one already counted as a gap stays for a recheck to judge — never re-counted by close_missed.
    assert entries["012205:2026-10-13"]["cause"] == job.CAUSE_PENDING


def test_a_halted_row_and_a_name_off_the_board_are_told_apart() -> None:
    day = date(2026, 10, 13)
    panel = {
        "bars": {
            **{f"9{i:04d}0": {"days": ["20261012", "20261013"], "volume": [10, 10]} for i in range(100)},
            HALTED: {"days": ["20261012", "20261013"], "volume": [10, 0]},
            OFF: {"days": ["20261012"], "volume": [10]},
            GAP: {"days": ["20261012"], "volume": [10]},
        }
    }
    presence = job.DailyPresence(panel)
    presence.unstated = {(OFF, day)}  # GAP: no row but a NO_TRADE statement, so not in `missing`
    assert presence.structural(HALTED, day) == "structural_no_trade"
    assert presence.structural(OFF, day) == "structural_off_board"
    assert presence.structural(GAP, day) == "structural_no_trade"
    assert presence.structural("900000", day) is None  # traded
    assert presence.structural(OFF, date(2026, 10, 14)) is None  # no board that day


def fake_listing(calls: list[dict], states: dict[str, dict]):
    """`stockcore.symbol_listing_states` 대역 — 종목 → 판정(없으면 OPEN). 실제 판정 규칙은 Rust 시험
    (`rust/stock-symbol/tests/golden_state.rs`)이 지킨다; 여기서는 job 이 판정을 어떻게 쓰는지만 본다."""

    def listing(root, market, queries, *, provider, known_at_ns):
        calls.append(
            {"root": root, "market": market, "queries": list(queries), "provider": provider, "known_at_ns": known_at_ns}
        )
        base = {"instrument_id": None, "venue": None, "valid_from_ns": None, "valid_to_ns": None, "evidence": None,
                "successors": [], "candidates": []}  # fmt: skip

        def said(symbol: str, at: int) -> dict:
            verdict = states.get(symbol, {"state": "OPEN", "reason": f"kis/{symbol} is listed"})
            return verdict(at) if callable(verdict) else verdict  # a verdict may depend on the instant

        return [{"symbol": s, "at_ns": at, **base, **said(s, at)} for s, at in queries]

    return listing


def summary_of(tmp_path: Path, market: str) -> dict:
    import json

    [log] = (tmp_path / "state" / "logs" / "backfill_minute").glob(f"{market}-*.log")
    line = [x for x in log.read_text(encoding="utf-8").splitlines() if "done exit=" in x][-1]
    return json.loads(line[line.index("{") :])


def empty_handler(seen: list[httpx.Request], symbols: set[str]):
    """`symbols` 는 원천이 그날 행을 하나도 주지 않는다(거래정지의 꼴), 나머지는 `kr_handler`."""
    inner = kr_handler(seen)

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.params.get("FID_INPUT_ISCD") in symbols:
            seen.append(request)
            return httpx.Response(200, json={"rt_cd": "0", "output1": {}, "output2": []})
        return inner(request)

    return handler


QRVO_CLOSED = {
    "state": "CLOSED",
    "instrument_id": "US-000004581",
    "venue": "NAS",
    "valid_to_ns": ns(datetime(2026, 9, 24, 0, 0, tzinfo=ET)),
    "evidence": {"kind": "DELISTED", "event_id": "e1", "revision": 1, "source_id": "sec-8k",
                 "source_revision": "sec-8k:0000950103-26-015180", "occurred_at_ns": 1, "available_at_ns": 2,
                 "ingested_at_ns": 3},
    "reason": "kis/QRVO on NAS closed by DELISTED sec-8k:0000950103-26-015180",
}  # fmt: skip
PSKY_CONTINUED = {
    "state": "CONTINUED",
    "instrument_id": "US-000004507",
    "venue": "NAS",
    "evidence": {"kind": "RENAMED", "source_id": "sec-8k", "source_revision": "sec-8k:0001104659-26-113913",
                 "available_at_ns": 2},
    "successors": [["SKYD", "NYS", 5]],
    "reason": "kis/PSKY ended (RENAMED); the instrument trades as SKYD@NYS",
}  # fmt: skip


@pytest.mark.parametrize("unexplained", [True, False])
def test_a_closed_us_name_without_a_kis_exchange_is_closed_with_its_evidence_not_unsupported(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch, unexplained: bool
) -> None:
    us_roster(tmp_path)  # AAPL only: the edition's closed names have no KIS exchange
    calls: list[dict] = []
    states = {"QRVO": QRVO_CLOSED, "PSKY": PSKY_CONTINUED,
              "ZZZZ": {"state": "UNKNOWN", "reason": "kis/ZZZZ has no listing window begun at or before it"}}  # fmt: skip
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing(calls, states), raising=False)
    seen: list[httpx.Request] = []
    day = US_DAYS[-1]
    calendar = calendar_of([day], ET, (16, 0))
    symbols = "QRVO,PSKY" + (",ZZZZ" if unexplained else "")
    code = run(tmp_path, "US", us_handler(seen, datetime(2026, 9, 25, 4, 0)), US_NOW, [day], calendar,
               ["--symbols", symbols])  # fmt: skip
    assert seen == []  # nothing to call: closed names have no minutes, ZZZZ has no exchange
    summary = summary_of(tmp_path, "US")
    assert summary["closed"] == 2 and sorted(summary["closed_first"]) == ["PSKY:2026-09-25", "QRVO:2026-09-25"]
    qrvo = summary["closed_evidence"]["QRVO"]
    assert (qrvo["state"], qrvo["kind"], qrvo["source_revision"], qrvo["available_at_ns"]) == (
        "CLOSED", "DELISTED", "sec-8k:0000950103-26-015180", 2,
    )  # fmt: skip
    assert summary["closed_evidence"]["PSKY"]["successors"] == ["SKYD@NYS"]
    assert summary["listing_states"] == "READ"
    # Asked as known at the run's start, at the session's close minus 1 ns, of the KIS listings.
    close = calendar("US", day, day)[0][1]
    assert calls[0]["known_at_ns"] == US_NOW + 1_000_000 and calls[0]["provider"] == "kis"
    assert ("QRVO", close - 1) in calls[0]["queries"]
    if unexplained:
        # Absent from the roster and unknown to the master: a real anomaly, said with the master's words.
        # (A name the master lists on a venue with a KIS code is fetched there — the next test.)
        assert summary["unsupported"] == ["ZZZZ"]
        assert summary["unsupported_states"] == {"ZZZZ": "kis/ZZZZ has no listing window begun at or before it"}
        assert code == job.EXIT_PARTIAL
    else:
        assert summary["unsupported"] == [] and code == job.EXIT_OK


def test_an_unreadable_master_closes_nothing(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    us_roster(tmp_path)

    def unreadable(*_args, **_kwargs):
        raise RuntimeError("symbol master 가 커밋돼 있지 않다")

    monkeypatch.setattr(stockcore, "symbol_listing_states", unreadable, raising=False)
    day = US_DAYS[-1]
    code = run(tmp_path, "US", us_handler([], datetime(2026, 9, 25, 4, 0)), US_NOW, [day],
               calendar_of([day], ET, (16, 0)), ["--symbols", "QRVO"])  # fmt: skip
    summary = summary_of(tmp_path, "US")
    assert summary["closed"] == 0 and summary["unsupported"] == ["QRVO"]
    assert summary["listing_states"].startswith("UNREAD: RuntimeError")
    assert summary["unsupported_states"]["QRVO"].startswith("원장 판정 없음(UNREAD")
    assert code == job.EXIT_PARTIAL


def test_the_recheck_judges_a_deferred_halt_by_the_board_and_a_traded_gap_stays_a_gap(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing([], {}), raising=False)
    day = KR_DAYS[1]
    calendar = calendar_of([day], KST, (15, 30))
    seen: list[httpx.Request] = []
    # The evening: no board yet, the source gives neither name a row - both deferred, exit 0.
    evening = ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC))
    code = run(tmp_path, "KR", empty_handler(seen, {HALTED, GAP}), evening, [day], calendar,
               ["--symbols", f"{HALTED},{GAP}"])  # fmt: skip
    summary = done_summary(tmp_path)
    assert code == job.EXIT_OK and summary["incomplete"] == 0 and summary["pending_judgement"] == 2
    # The next morning the board is in: HALTED has a volume-0 bar, GAP traded.
    seed_daily_board(tmp_path)
    seen.clear()
    morning = ns(datetime(2026, 9, 24, 0, 40, tzinfo=UTC))  # 09:40 KST, after the 09:35 recheck instant
    code = run(tmp_path, "KR", empty_handler(seen, {HALTED, GAP}), morning, [day], calendar,
               ["--recheck-incomplete"])  # fmt: skip
    asked = {r.url.params["FID_INPUT_ISCD"] for r in seen}
    assert asked == {GAP}  # the halt is judged by the board, not called
    entries = job.IncompleteLedger(tmp_path / "state" / "backfill_minute" / "incomplete.KR.json").entries
    assert entries[f"{HALTED}:2026-09-23"]["cause"] == "STRUCTURAL_NO_TRADE"
    assert entries[f"{GAP}:2026-09-23"]["cause"] == job.CAUSE_PERMANENT
    log = (tmp_path / "state" / "logs" / "backfill_minute" / "KR-2026-09-24.log").read_text(encoding="utf-8")
    line = [x for x in log.splitlines() if "done exit=" in x][-1]
    import json

    morning_summary = json.loads(line[line.index("{") :])
    assert morning_summary["structural_no_trade"] == 1 and morning_summary["incomplete"] == 1
    assert code == job.EXIT_PARTIAL  # a traded day still without its minutes is a real gap


def test_a_name_the_board_does_not_carry_is_off_board_and_not_called(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing([], {}), raising=False)
    seed_daily_board(tmp_path)
    day = KR_DAYS[1]
    seen: list[httpx.Request] = []
    code = run(tmp_path, "KR", empty_handler(seen, set()), ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC)), [day],
               calendar_of([day], KST, (15, 30)), ["--symbols", f"{HALTED},{OFF}"])  # fmt: skip
    summary = done_summary(tmp_path)
    assert seen == []
    assert summary["structural_no_trade_first"] == [f"{HALTED}:2026-09-23"]
    assert summary["structural_off_board_first"] == [f"{OFF}:2026-09-23"]
    assert code == job.EXIT_OK


def test_a_kr_name_the_master_closed_is_not_called_and_its_deferred_day_is_judged_closed(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    day = KR_DAYS[1]
    calendar = calendar_of([day], KST, (15, 30))
    seen: list[httpx.Request] = []
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing([], {}), raising=False)
    run(tmp_path, "KR", empty_handler(seen, {OFF}), ns(datetime(2026, 9, 23, 12, 0, tzinfo=UTC)), [day], calendar,
        ["--symbols", OFF])  # fmt: skip
    closed = {"state": "CLOSED", "evidence": {"kind": "DELISTED", "source_revision": "board:2026-10-02"},
              "reason": f"kis/{OFF} on KRX closed"}  # fmt: skip
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing([], {OFF: closed}), raising=False)
    seen.clear()
    code = run(tmp_path, "KR", empty_handler(seen, {OFF}), ns(datetime(2026, 9, 24, 0, 40, tzinfo=UTC)), [day],
               calendar, ["--recheck-incomplete"])  # fmt: skip
    assert seen == [] and code == job.EXIT_OK
    entries = job.IncompleteLedger(tmp_path / "state" / "backfill_minute" / "incomplete.KR.json").entries
    assert entries[f"{OFF}:2026-09-23"]["cause"] == job.CAUSE_CLOSED
    assert entries[f"{OFF}:2026-09-23"]["judged_by"] == "CLOSED DELISTED board:2026-10-02"


def us_empty_handler(seen: list[httpx.Request]):
    """KIS 해외 분봉이 아무 행도 주지 않는다 — 부른 (SYMB, EXCD) 만 본다(커밋할 행이 없다)."""

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86_400})
        seen.append(request)
        return httpx.Response(200, json={"rt_cd": "0", "output2": []})

    return handler


def test_a_name_the_roster_has_no_exchange_for_is_fetched_on_the_masters_venue(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    """명부에 KIS 거래소가 없어도 원장이 상장소를 알면 그 상장소로 부른다(명부와 같은 표: TXSE = AMS, BATS 는 실측 확인
    종목만). 쓸 수 있는 상장소가 없을 때만 ``unsupported`` 이고 원장의 말을 남긴다."""
    us_roster(tmp_path)  # AAPL only
    days = US_DAYS[1:]
    calendar = calendar_of(days, ET, (16, 0))
    last_close = calendar("US", days[-1], days[-1])[0][1]
    states = {
        "TCBI": {"state": "OPEN", "venue": "TXSE", "instrument_id": "US-000005356", "reason": "kis/TCBI is listed on TXSE"},
        "CBOE": {"state": "OPEN", "venue": "BATS", "instrument_id": "US-000000999", "reason": "kis/CBOE is listed on BATS"},
        "ARCX": {"state": "OPEN", "venue": "ARCA", "instrument_id": "US-000000998", "reason": "kis/ARCX is listed on ARCA"},
        # NYSE on the first session, NASDAQ on the second: two KIS codes in one window.
        "MOVD": lambda at: {"state": "OPEN", "venue": "NYS" if at < last_close - 1 else "NAS",
                            "instrument_id": "US-000000997", "reason": "kis/MOVD is listed"},
        "GONE": {"state": "ENDED_UNSTATED", "reason": "kis/GONE has no window: no closing event says it closed"},
    }  # fmt: skip
    monkeypatch.setattr(stockcore, "symbol_listing_states", fake_listing([], states), raising=False)
    seen: list[httpx.Request] = []
    code = run(tmp_path, "US", us_empty_handler(seen), US_NOW, days, calendar,
               ["--symbols", "TCBI,CBOE,ARCX,MOVD,GONE"])  # fmt: skip
    assert {(r.url.params["SYMB"], r.url.params["EXCD"]) for r in seen} == {("TCBI", "AMS"), ("CBOE", "AMS")}
    summary = summary_of(tmp_path, "US")
    assert summary["master_venues"] == {
        "TCBI": {"venue": "TXSE", "excd": "AMS", "instrument_id": "US-000005356"},
        "CBOE": {"venue": "BATS", "excd": "AMS", "instrument_id": "US-000000999"},
    }
    assert summary["unsupported"] == ["ARCX", "MOVD", "GONE"]
    states_said = summary["unsupported_states"]
    assert "ARCA" in states_said["ARCX"] and "추측 금지" in states_said["ARCX"]
    assert "갈린다" in states_said["MOVD"]
    assert states_said["GONE"] == "kis/GONE has no window: no closing event says it closed"
    assert code == job.EXIT_PARTIAL  # the three without a usable venue are real anomalies


def test_the_master_venue_takes_the_rosters_kis_table() -> None:
    from stockbot_io.universe import kis_excd_of_listing, kis_excd_of_master_venue

    assert [kis_excd_of_master_venue(v, "X") for v in ("NAS", "NYS", "AMS", "TXSE", "ARCA", "BATS", "KRX", None)] == [
        "NAS", "NYS", "AMS", "AMS", None, None, None, None,
    ]  # fmt: skip
    assert kis_excd_of_master_venue("BATS", "CBOE") == "AMS"  # verified one by one (kis_symbols.VERIFIED_VENUES)
    assert kis_excd_of_listing(" nyse ", "X") == "NYS" and kis_excd_of_listing("BATS", "X") is None
