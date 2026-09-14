"""Dashboard chart reader consumes the same exported ChartSeries identity."""
from __future__ import annotations

from dataclasses import replace

from stockbot.analysis.build_chart_series import build_chart_series, build_intraday_chart_series
from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.surface.dashboard.stock_chart_reader import StockChartReader
from tests.unit.test_chart_series import _bars, _intraday_bars, _intraday_series, _series


def _minute_series(interval: str):
    return build_intraday_chart_series(
        symbol="005930", market="KR", interval=interval, adjusted=False,
        timezone="Asia/Seoul", session="KRX_INTRADAY",
        source="kis_daily_minute_history", as_of="2026-07-31T06:40:00+00:00",
        gap_count=None, bars=_intraday_bars(),
    )


def test_reads_canonical_chart_from_surface_snapshot_by_exact_bar_set_id():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [series]}
    })

    out = reader.candles("005930", bar_set_id=series["bar_set_id"])

    assert out["available"] is True
    assert out["bar_set_id"] == series["bar_set_id"]
    assert out["source"] == "kis_daily_history"
    assert out["visual_reference_only"] is False
    assert out["candles"][-1]["time"] == "2026-07-29"


def test_index_only_snapshot_row_still_serves_the_exact_pinned_bars(tmp_path):
    """S13-2: 스냅샷 ``chart_series`` 가 봉 없는 신원 인덱스여도 exact 판독은 그대로 산다.

    인덱스로 신원을 확인하고 봉은 정본 store 에서 읽는다 — 판단 revision 과 표시 봉의 identity 가
    갈리지 않는다. store 가 없으면 "차트 없음"이 아니라 **판독 경로 없음**이라고 말한다
    (사유를 다른 사유로 바꿔 말하면 화면이 원인을 못 찾는다).
    """
    series = _series()
    ChartSeriesStore(tmp_path).save(series)
    index_row = {
        "bar_set_id": series.bar_set_id, "symbol": series.symbol, "market": series.market,
        "interval": series.interval, "as_of": series.as_of, "bar_count": len(series.bars),
    }
    snapshot = {"chart_series": {"status": "VALID", "count": 1, "items": [index_row]}}

    out = StockChartReader(
        snapshot_fn=lambda: snapshot, chart_store=ChartSeriesStore(tmp_path)
    ).candles("005930", bar_set_id=series.bar_set_id)

    assert out["available"] is True
    assert out["bar_set_id"] == series.bar_set_id
    assert out["candles"][-1]["time"] == "2026-07-29"
    assert out["error"] is None

    blind = StockChartReader(snapshot_fn=lambda: snapshot).candles(
        "005930", bar_set_id=series.bar_set_id
    )
    assert blind["available"] is False
    assert blind["error"] == "CHART_STORE_UNAVAILABLE"


def test_latest_chart_uses_atomic_store_pointer_without_changing_decision_revision(tmp_path):
    pinned = _series()
    latest = build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=False,
        timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
        as_of="2026-07-30T06:30:00+00:00", gap_count=0,
        bars=(*_bars(), replace(_bars()[-1], date="20260730", open=71800,
                               high=72500, low=71500, close=72300)),
    )
    store = ChartSeriesStore(tmp_path)
    store.save(pinned)
    store.save(latest)
    reader = StockChartReader(snapshot_fn=lambda: {}, chart_store=store)

    out = reader.latest_candles(
        "005930", market="KR", decision_bar_set_id=pinned.bar_set_id,
    )

    assert out["available"] is True
    assert out["identity_status"] == "DISPLAY_LATEST"
    assert out["visual_reference_only"] is True
    assert out["decision_bar_set_id"] == pinned.bar_set_id
    assert out["bar_set_id"] == latest.bar_set_id
    assert out["is_newer_than_decision"] is True
    assert out["candles"][-1]["time"] == "2026-07-30"


def test_latest_chart_fails_honestly_for_unsupported_market(tmp_path):
    out = StockChartReader(
        snapshot_fn=lambda: {}, chart_store=ChartSeriesStore(tmp_path),
    ).latest_candles("005930", market="JP")

    assert out["available"] is False
    assert out["error"] == "MARKET_UNSUPPORTED"


def test_intraday_chart_exposes_timezone_aware_epoch_for_live_bar_merge():
    series = _intraday_series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [series]}
    })
    out = reader.candles("005930", bar_set_id=series["bar_set_id"], interval="15m")
    assert out["timezone"] == "Asia/Seoul"
    assert isinstance(out["candles"][0]["timestamp"], int)


def test_refuses_missing_or_mismatched_bar_set_id_without_fallback_fetch():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [series]}
    })

    missing = reader.candles("005930")
    mismatch = reader.candles("005930", bar_set_id="bars_other")

    assert missing["available"] is False
    assert missing["error"] == "BAR_SET_ID_REQUIRED"
    assert mismatch["available"] is False
    assert mismatch["error"] == "BAR_IDENTITY_MISMATCH"


def test_snapshot_failure_is_honest_and_never_raises():
    def broken():
        raise OSError("snapshot unavailable")

    out = StockChartReader(snapshot_fn=broken).candles("005930", bar_set_id="bars_1")

    assert out["available"] is False
    assert out["error"] == "SNAPSHOT_UNREADABLE"


def _exact_overlay_snapshot(series: dict) -> dict:
    bar_set_id = series["bar_set_id"]
    return {
        "chart_series": {"status": "VALID", "items": [series]},
        "instrument_workspaces": {"items": [{
            "workspace_id": "workspace-1",
            "symbol": "005930",
            "chart_ref": {"bar_set_id": bar_set_id},
            "candidate_ref": {
                "candidate_id": "scan-1:005930",
                "scan_run_id": "scan-1",
                "bar_revision": bar_set_id,
                "match_set_id": "match-set-1",
            },
            "scenario_refs": [{
                "request_id": "evaluation-1",
                "scenario_id": "scenario-1",
                "scenario_revision": "scenario.rev1",
            }],
            "position_refs": [{
                "position_id": "trade-1",
                "link_status": "PINNED",
                "originating_scenario_id": "scenario-1",
                "originating_scenario_revision": "scenario.rev1",
                "bar_revision": bar_set_id,
            }],
        }]},
        "candidates": {"items": [{
            "symbol": "005930",
            "candidate_id": "scan-1:005930",
            "scan_run_id": "scan-1",
            "bar_revision": bar_set_id,
            "scenario_match_set": {
                "match_set_id": "match-set-1",
                "candidate_id": "scan-1:005930",
                "outcomes": [{
                    "scenario_id": "research-1",
                    "revision": "research.rev1",
                    "status": "SUPPORTED",
                    "entry": 69500.0,
                    "stop": 68000.0,
                    "target": 73000.0,
                }, {
                    "scenario_id": "research-2",
                    "revision": "research.rev1",
                    "status": "SUPPORTED",
                    "entry": 68500.0,
                    "stop": 67000.0,
                    "target": 72000.0,
                }],
            },
        }]},
        "auto": {"lanes": {"ENTERED": {"items": [{
            "request_id": "evaluation-1",
            "symbol": "005930",
            "scenario_id": "scenario-1",
            "scenario_revision": "scenario.rev1",
            "bar_revision": bar_set_id,
            "state": "ENTERED",
            "entry1": 70000.0,
            "stop": 68000.0,
            "target": 75000.0,
        }]}}},
        "positions": {"rows": [{
            "trade_id": "trade-1",
            "symbol": "005930",
            "bar_revision": bar_set_id,
            "originating_scenario_id": "scenario-1",
            "originating_scenario_revision": "scenario.rev1",
            "actual_avg_entry": 70100.0,
            "current_stop": 69000.0,
        }]},
    }


def test_exact_workspace_context_returns_only_pinned_scenario_and_position_overlays():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: _exact_overlay_snapshot(series))

    out = reader.candles(
        "005930",
        bar_set_id=series["bar_set_id"],
        workspace_id="workspace-1",
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
        position_id="trade-1",
    )

    assert out["available"] is True
    assert out["identity_status"] == "EXACT"
    assert out["context"] == {
        "workspace_id": "workspace-1",
        "scenario_id": "scenario-1",
        "scenario_revision": "scenario.rev1",
        "position_id": "trade-1",
    }
    assert out["overlays"]["scenario"]["target"] == 75000.0
    assert out["overlays"]["position"]["actual_avg_entry"] == 70100.0


def test_position_overlay_rejects_sibling_scenario_even_on_same_symbol_and_bar():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: _exact_overlay_snapshot(series))

    out = reader.candles(
        "005930",
        bar_set_id=series["bar_set_id"],
        workspace_id="workspace-1",
        scenario_id="scenario-sibling",
        scenario_revision="scenario.rev2",
        position_id="trade-1",
    )

    assert out["available"] is False
    assert out["error"] == "POSITION_SCENARIO_IDENTITY_MISMATCH"


def test_overlay_identity_requires_workspace_instead_of_symbol_fallback():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: _exact_overlay_snapshot(series))

    out = reader.candles(
        "005930",
        bar_set_id=series["bar_set_id"],
        scenario_id="scenario-1",
        scenario_revision="scenario.rev1",
    )

    assert out["available"] is False
    assert out["error"] == "WORKSPACE_ID_REQUIRED"


def test_candidate_match_set_returns_same_exact_research_scenario_cohort():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: _exact_overlay_snapshot(series))

    out = reader.candles(
        "005930",
        bar_set_id=series["bar_set_id"],
        workspace_id="workspace-1",
        candidate_id="scan-1:005930",
        match_set_id="match-set-1",
    )

    assert out["identity_status"] == "EXACT"
    assert out["context"]["candidate_id"] == "scan-1:005930"
    assert out["context"]["match_set_id"] == "match-set-1"
    assert [item["scenario_id"] for item in out["overlays"]["scenarios"]] == [
        "research-1", "research-2",
    ]


def test_candidate_match_set_mismatch_never_falls_back_to_same_symbol():
    series = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: _exact_overlay_snapshot(series))

    out = reader.candles(
        "005930",
        bar_set_id=series["bar_set_id"],
        workspace_id="workspace-1",
        candidate_id="scan-1:005930",
        match_set_id="match-set-other",
    )

    assert out["available"] is False
    assert out["error"] == "CANDIDATE_MATCH_IDENTITY_MISMATCH"


def test_interval_selects_the_intraday_series_of_the_same_symbol():
    daily = _series().to_dict()
    intraday = _intraday_series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [daily, intraday]}
    })

    out = reader.candles("005930", bar_set_id=intraday["bar_set_id"], interval="15m")

    assert out["available"] is True
    assert out["interval"] == "15m"
    assert out["bar_set_id"] == intraday["bar_set_id"]
    assert out["candles"][0]["time"] == "2026-07-31 09:00"
    assert out["source"] == "kis_daily_minute_history"


def test_one_and_five_minute_exact_revisions_load_from_the_durable_store(tmp_path):
    store = ChartSeriesStore(tmp_path)
    one = _minute_series("1m")
    five = _minute_series("5m")
    store.save(one)
    store.save(five)
    reader = StockChartReader(
        snapshot_fn=lambda: {"chart_series": {"status": "VALID", "items": []}},
        chart_store=store,
    )

    out_one = reader.candles("005930", bar_set_id=one.bar_set_id, interval="1m")
    out_five = reader.candles("005930", bar_set_id=five.bar_set_id, interval="5m")

    assert out_one["available"] is True and out_one["interval"] == "1m"
    assert out_five["available"] is True and out_five["interval"] == "5m"
    assert isinstance(out_one["candles"][0]["timestamp"], int)


def test_durable_store_never_falls_back_across_intraday_intervals(tmp_path):
    store = ChartSeriesStore(tmp_path)
    one = _minute_series("1m")
    store.save(one)
    reader = StockChartReader(
        snapshot_fn=lambda: {"chart_series": {"status": "VALID", "items": []}},
        chart_store=store,
    )

    crossed = reader.candles("005930", bar_set_id=one.bar_set_id, interval="5m")

    assert crossed["available"] is False
    assert crossed["error"] == "BAR_IDENTITY_MISMATCH"


def test_default_interval_stays_daily_and_never_falls_back_across_intervals():
    daily = _series().to_dict()
    intraday = _intraday_series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [daily, intraday]}
    })

    default = reader.candles("005930", bar_set_id=daily["bar_set_id"])
    crossed = reader.candles("005930", bar_set_id=daily["bar_set_id"], interval="15m")

    assert default["available"] is True and default["interval"] == "1d"
    # 일봉 revision 을 15분으로 물으면 조용히 일봉을 주지 않는다 — 명시 불일치.
    assert crossed["available"] is False
    assert crossed["error"] == "BAR_IDENTITY_MISMATCH"


def test_unsupported_interval_is_rejected_instead_of_looking_empty():
    daily = _series().to_dict()
    reader = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [daily]}
    })

    out = reader.candles("005930", bar_set_id=daily["bar_set_id"], interval="4h")

    assert out["available"] is False
    assert out["error"] == "INTERVAL_UNSUPPORTED"


# ── W3-T3: 데스크 배지의 사실 원천(판독 시점 재계산) ─────────────────────────────────────────
def test_daily_chart_projects_a_bar_integrity_verdict_even_for_legacy_null_gap_count():
    """영속된 ``gap_count`` 가 null(2026-09-05 이전 1,036 파일 전건)이어도 판정은 선다.

    봉 라벨이 파일 안에 있으므로 같은 커널로 다시 세면 된다 — 화면이 "결번 미상"에 영원히
    묶여 있던 근본을 판독층에서 닫는다(생산자 각인은 별도로 살아 있다).
    """
    series = _series().to_dict()
    series["gap_count"] = None  # 구 생산자 각인 = 미상(영속된 1,036 파일 전건)
    out = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [series]}
    }).candles("005930", bar_set_id=series["bar_set_id"])

    integrity = out["bar_integrity"]
    # 2026-07-28(화)·07-29(수) 연속 거래일 = 결번 0.
    assert integrity["verdict"] == "COMPLETE"
    assert integrity["gap_count"] == 0 and integrity["expected_bars"] == 2
    assert integrity["price_basis"] == "raw"  # fixture 는 adjusted=False
    assert out["gap_count"] is None  # 저장본 각인(null)은 그대로 보존 — 재계산이 덮어쓰지 않는다


def test_intraday_chart_integrity_counts_the_session_grid():
    series = _minute_series("15m").to_dict()
    out = StockChartReader(snapshot_fn=lambda: {
        "chart_series": {"status": "VALID", "items": [series]}
    }).candles("005930", bar_set_id=series["bar_set_id"], interval="15m")

    integrity = out["bar_integrity"]
    # fixture 는 한 세션의 일부 구간만 담는다 → 격자 대비 결번이 사실로 보인다.
    assert integrity["verdict"] in {"COMPLETE", "GAPPED"}
    assert integrity["expected_bars"] is not None
    assert integrity["observed_bars"] == len(out["candles"])
    assert integrity["price_basis"] == "raw"
