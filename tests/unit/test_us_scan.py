"""us_scan + us_candidate_writer (U3) — stub end-to-end: universe→gates→scout→file.

The written file is re-validated with the REAL ``parse_candidate_file`` (the same
round-trip the writer runs before disk) — the e2e asserts the actual consumer contract,
not a mock's opinion of it.
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime

from trade.shared.contracts.candidate_schema import parse_candidate_file
from trade.shared.us_calendar import UsTradingCalendar

from us_trade.observe.providers.kis_us_screener import (
    US_PBMN_TR_ID,
    US_SEARCH_TR_ID,
)
from us_trade.observe.us_candidate_writer import us_expires_at
from us_trade.observe.us_scan import UsScanConfig, run_us_scan
from us_trade.observe.us_scout import UsScoutThresholds
from us_trade.observe.us_universe import UsUniverseParams

# Friday 2026-07-10 18:00 ET (22:00 UTC) — AFTER phase, latest completed session = same day.
_NOW = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)
_LATEST = date(2026, 7, 10)
_CAL = UsTradingCalendar()


def _pbmn_row(symb, tamt, excd="NAS", last="50.0", rate="1.0", tvol="2000000"):
    return {"rank": "1", "symb": symb, "last": last, "rate": rate, "tvol": tvol,
            "tamt": str(tamt), "excd": excd}


def _daily_rows(closes_by_date):
    """NEWEST-FIRST output2 rows (official order) from {yyyymmdd: close}."""
    rows = []
    for d, c in sorted(closes_by_date.items(), reverse=True):
        rows.append({
            "xymd": d, "open": f"{c * 0.99:.4f}", "high": f"{c * 1.01:.4f}",
            "low": f"{c * 0.98:.4f}", "clos": f"{c:.4f}", "tvol": "1500000",
            "tamt": "1", "sign": "2", "diff": "0", "rate": "0",
        })
    return rows


def _trading_dates(n: int, end: date = _LATEST) -> list[str]:
    days = _CAL.trading_days_between(date(2025, 1, 2), end)
    return [d.strftime("%Y%m%d") for d in days[-n:]]


class _StubClient:
    """Answers pbmn(universe primary axis) + 조건검색(empty supplement) + daily TRs.
    Daily pages honor the BYMD cursor (inclusive boundary, NEWEST-FIRST, 100 rows/page)
    — the probe-measured live behavior."""

    def __init__(self, pbmn_by_excd, closes_by_symbol):
        self.pbmn_by_excd = pbmn_by_excd
        self.closes_by_symbol = closes_by_symbol

    def query(self, *, tr_id, path, params):
        if tr_id == US_PBMN_TR_ID:
            rows = self.pbmn_by_excd.get(params["EXCD"], [])
            return {"rt_cd": "0",
                    "output1": {"crec": str(len(rows)), "trec": str(len(rows))},
                    "output2": rows}
        if tr_id == US_SEARCH_TR_ID:  # filter axis contributes nothing in these tests
            return {"rt_cd": "0", "output1": {"crec": "0", "trec": "0"}, "output2": []}
        # daily TR: serve <=100 rows at/below the BYMD cursor (blank = newest)
        closes = self.closes_by_symbol.get(params["SYMB"], {})
        cursor = params.get("BYMD") or "99999999"
        eligible = {d: c for d, c in closes.items() if d <= cursor}
        newest_first = sorted(eligible.items(), reverse=True)[:100]
        return {"rt_cd": "0", "output1": {"nrec": str(len(newest_first))},
                "output2": _daily_rows(dict(newest_first))}


def _config(top_n=25, deep=150):
    return UsScanConfig(
        universe=UsUniverseParams(
            min_price_usd=1.0, min_market_cap_usd=0.0, min_turnover_usd=0.0,
            target_size=500,
        ),
        thresholds=UsScoutThresholds(),
        deep_limit=deep,
        top_n=top_n,
        min_adv_usd=1.0,
        min_price_usd=1.0,
    )


def _uptrend(n=300, start=10.0, step=1.005):
    dates = _trading_dates(n)
    return {d: start * (step ** i) for i, d in enumerate(dates)}


def _flat(n=300, level=20.0):
    return dict.fromkeys(_trading_dates(n), level)


class TestRunUsScanE2E:
    def test_full_funnel_writes_valid_candidate_file(self, tmp_path):
        stub = _StubClient(
            pbmn_by_excd={
                "NAS": [_pbmn_row("MOMO", 900, rate="3.0")],
                "NYS": [_pbmn_row("FLAT", 800, excd="NYS", rate="0.0")],
                "AMS": [],
            },
            closes_by_symbol={"MOMO": _uptrend(), "FLAT": _flat()},
        )
        summary = run_us_scan(stub, _CAL, _config(), now=_NOW, output_dir=tmp_path)

        assert summary.trading_date == "2026-07-10"
        assert summary.scan_mode == "CLOSE"  # AFTER phase maps to CLOSE
        assert summary.universe_size == 2
        assert summary.quality_passed == 2 and summary.liquidity_passed == 2
        # MOMO: momentum+gap setup → typed. FLAT: no setup → dropped as untyped.
        assert summary.typed == 1 and summary.written == 1
        assert summary.drop_reasons["untyped_no_setup"] == 1

        dest = tmp_path / "US_CLOSE_2026-07-10.json"
        assert str(dest) == summary.output_path and dest.exists()
        cf = parse_candidate_file(json.loads(dest.read_text()))
        assert cf.market == "US" and cf.scan_mode == "CLOSE"
        assert cf.provenance is not None and cf.provenance.run_id == summary.run_id
        assert cf.scan_profile == "us_scan_v1"
        item = cf.candidates[0]
        assert item.symbol == "MOMO" and item.rank == 1
        assert "SWING_TREND" in item.candidate_types or "GAP_FOLLOW" in item.candidate_types
        assert item.allowed_playbooks == ()          # U4 seeds own the playbook claim
        assert item.market_cap_krw is None           # USD는 KRW 필드에 절대 미주입
        assert item.key_levels.prior_high is not None
        assert item.key_levels.resistance is not None  # 252-bar history present

    def test_stale_symbol_dropped_and_flagged(self, tmp_path):
        stale_closes = dict.fromkeys(_trading_dates(250, end=date(2026, 6, 1)), 15.0)
        stub = _StubClient(
            pbmn_by_excd={"NAS": [_pbmn_row("MOMO", 900, rate="3.0"),
                                  _pbmn_row("HALT", 100)], "NYS": [], "AMS": []},
            closes_by_symbol={"MOMO": _uptrend(), "HALT": stale_closes},
        )
        summary = run_us_scan(stub, _CAL, _config(), now=_NOW, output_dir=tmp_path)
        assert summary.drop_reasons["quality:stale_tail"] == 1
        cf = parse_candidate_file(
            json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text())
        )
        assert cf.data_quality.status == "WARN"
        assert cf.data_quality.stale_symbols == ("HALT",)

    def test_top_n_cut_is_counted_not_silent(self, tmp_path):
        # 3 momentum symbols, top_n=2 → 1 typed candidate falls off the cut
        closes = {f"S{i}": _uptrend(start=10.0 + i) for i in range(3)}
        stub = _StubClient(
            pbmn_by_excd={"NAS": [_pbmn_row(f"S{i}", 100 + i, rate="3.0")
                                  for i in range(3)], "NYS": [], "AMS": []},
            closes_by_symbol=closes,
        )
        summary = run_us_scan(stub, _CAL, _config(top_n=2), now=_NOW, output_dir=tmp_path)
        assert summary.typed == 3 and summary.written == 2
        assert summary.drop_reasons["top_n_cut"] == 1  # 검수 #3: 컷도 사유 카운트

    def test_unknown_venue_falls_back_to_exchange_scan(self, tmp_path):
        # 검수 #2 pin: pbmn 행에 excd 부재("?" 폴백) → 정크 EXCD를 핀하지 않고
        # NAS→NYS→AMS 재스캔으로 이력을 얻어 후보가 산출돼야 한다.
        row = _pbmn_row("MOMO", 900, rate="3.0")
        del row["excd"]
        calls = []

        class _SpyStub(_StubClient):
            def query(self, *, tr_id, path, params):
                calls.append(dict(params))
                return super().query(tr_id=tr_id, path=path, params=params)

        stub = _SpyStub(
            pbmn_by_excd={"NAS": [row], "NYS": [], "AMS": []},
            closes_by_symbol={"MOMO": _uptrend()},
        )
        summary = run_us_scan(stub, _CAL, _config(), now=_NOW, output_dir=tmp_path)
        assert summary.written == 1
        assert all(p.get("EXCD") != "?" for p in calls)  # 정크 EXCD 질의 0

    def test_empty_universe_writes_honest_empty_file(self, tmp_path):
        stub = _StubClient(pbmn_by_excd={"NAS": [], "NYS": [], "AMS": []},
                           closes_by_symbol={})
        summary = run_us_scan(stub, _CAL, _config(), now=_NOW, output_dir=tmp_path)
        assert summary.universe_size == 0 and summary.written == 0
        cf = parse_candidate_file(
            json.loads((tmp_path / "US_CLOSE_2026-07-10.json").read_text())
        )
        assert cf.candidates == () and cf.data_quality.status == "WARN"

    def test_deep_cap_surfaced(self, tmp_path):
        stub = _StubClient(
            pbmn_by_excd={"NAS": [_pbmn_row(f"S{i}", 1000 - i) for i in range(5)],
                          "NYS": [], "AMS": []},
            closes_by_symbol={f"S{i}": _uptrend() for i in range(5)},
        )
        summary = run_us_scan(stub, _CAL, _config(deep=3), now=_NOW, output_dir=tmp_path)
        assert summary.deep_scanned == 3 and summary.deep_skipped_by_cap == 2


class TestUsExpiresAt:
    def test_dst_summer_offset(self):
        # July: EDT (UTC-4) — 20:00 ET
        assert us_expires_at("2026-07-10").endswith("-04:00")
        assert "20:00:00" in us_expires_at("2026-07-10")

    def test_winter_offset(self):
        # January: EST (UTC-5)
        assert us_expires_at("2026-01-15").endswith("-05:00")
