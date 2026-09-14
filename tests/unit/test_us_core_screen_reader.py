"""US-1 미장 스크린 forward 등록·정산부 + 대시보드 판독기/라우트 — 정직 상태 계약.

세 축을 잠근다.
  ① **등록부** — 판정 계약이 결과 확인 전에 파일에 각인되고, 같은 등재일 재실행은 그 항목만 교체.
  ② **정산기** — 미도래/원장 결손은 PENDING, 도래 지평만 NEXT_OPEN_TO_CLOSE 로 측정한다.
  ③ **판독기** — 부재/손상/정상 3상태와 같은 축 월 관측 진행률을 구분한다.
  ④ **드리프트** — 대시보드가 미러한 스키마 문자열·경로가 producer 와 갈리지 않는다.
"""
from __future__ import annotations

import json
from datetime import date, timedelta

import pytest
from fastapi.testclient import TestClient

from stockbot.learning import us_core_screen_forward as fwd
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.shared.contracts import core_screen as cs
from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import us_core_screen_forward_path
from stockbot.shared.us_paths import US_DATA_LEARNING_DIR, US_DATA_OBSERVE_DIR
from stockbot.strategies.us_core_screen import UsScreenInput, build_us_core_screen
from stockbot.surface.dashboard import us_core_screen_reader as reader_mod
from stockbot.surface.dashboard.app import create_app
from stockbot.surface.dashboard.us_core_screen_reader import UsCoreScreenReader

_TRADING_DATE = "2026-08-21"
_GENERATED = "2026-08-23T00:00:00+00:00"


def _snapshot(trading_date: str = _TRADING_DATE):
    rows = [
        UsScreenInput(
            symbol=f"S{i:03d}", name=f"S{i} Inc", exchange="NASDAQ", sector="Technology",
            market_cap_usd=1e10, earnings_yield=0.02 + i * 0.001,
            book_to_price=0.3 + i * 0.001, gross_profit_to_assets=0.2 + i * 0.001,
            operating_cash_flow_to_assets=0.1 + i * 0.001, momentum_12_1=0.2 + i * 0.001,
            median_dollar_volume_usd=25e6,
            close=100.0, close_date=trading_date.replace("-", ""),
            fiscal_period_end="20260630", ttm_available=True,
            total_equity_asof="20260630", shares_asof="20260630",
        )
        for i in range(60)
    ]
    return build_us_core_screen(
        rows,
        trading_date=trading_date,
        generated_at_utc=_GENERATED,
        price_asof=trading_date.replace("-", ""),
        momentum_window=("20250820", "20260723"),
        value_asof="20260823",
        sector_asof="20260821",
    )


def _sessions(*, count: int = 70) -> list[str]:
    calendar = UsTradingCalendar()
    current = date.fromisoformat(_TRADING_DATE)
    sessions: list[str] = []
    while len(sessions) < count:
        if calendar.is_trading_day(current):
            sessions.append(current.strftime("%Y%m%d"))
        current += timedelta(days=1)
    return sessions


def _price_lookup(
    sessions: list[str], *, missing_next_symbol: str = "", jump_symbol: str = ""
):
    def lookup(symbols, *, start, end):
        selected = [value for value in sessions if start <= value <= end]
        rows = {}
        for symbol in symbols:
            strength = int(symbol[1:]) * 0.00001
            bars = []
            for index, session in enumerate(selected):
                if symbol == missing_next_symbol and session == sessions[1]:
                    continue
                close = 100.0 * (1.0 + strength * index)
                if symbol == jump_symbol and index >= 3:
                    close *= 2.0
                bars.append(
                    DailyBar(
                        date=session,
                        open=close,
                        high=close,
                        low=close,
                        close=close,
                        volume=1_000_000.0,
                    )
                )
            rows[symbol] = tuple(bars)
        return rows

    return lookup


# ── ① 등록부 ────────────────────────────────────────────────────────────────────────

def test_registration_freezes_the_judgment_contract(tmp_path):
    snapshot = _snapshot()
    path = fwd.register_us_core_screen_forward(
        snapshot, learning_dir=tmp_path, snapshot_file="snap.json",
        generated_at_utc=_GENERATED,
    )
    body = json.loads(path.read_text(encoding="utf-8"))
    assert body["schema"] == fwd.US_CORE_SCREEN_FORWARD_SCHEMA
    contract = body["contract"]
    assert contract["primary_horizon_days"] == 21
    assert contract["primary_basis"] == "NEXT_OPEN_TO_CLOSE"
    assert contract["primary_estimator"] == "rank_ic_spearman"
    assert contract["required_monthly_observations"] == 12
    # 정산기는 가동 상태지만 지평 미도래라 아직 측정값은 없다.
    assert body["settlement"]["implemented"] is True
    assert body["measured_cell_count"] == 0
    assert body["pending_cell_count"] == 3


def test_registration_records_pending_horizons_and_top_symbols(tmp_path):
    snapshot = _snapshot()
    path = fwd.register_us_core_screen_forward(
        snapshot, learning_dir=tmp_path, snapshot_file="snap.json",
        generated_at_utc=_GENERATED,
    )
    entry = json.loads(path.read_text(encoding="utf-8"))["registrations"][0]
    assert entry["screen_date"] == _TRADING_DATE
    assert [h["horizon_days"] for h in entry["horizons"]] == list(fwd.DEFAULT_HORIZONS)
    assert {h["status"] for h in entry["horizons"]} == {fwd.STATUS_PENDING}
    assert entry["top_symbols"] == [r.symbol for r in snapshot.top()]
    assert entry["score_layer"] == fwd.SCORE_LAYER
    # 전 단면 점수 사본은 등록부에 두지 않는다(스냅샷이 소유 — 이중 진실 금지).
    assert len(entry["top_symbols"]) == snapshot.top_n < snapshot.ranked_count


def test_reregistering_the_same_date_replaces_only_that_entry(tmp_path):
    fwd.register_us_core_screen_forward(
        _snapshot("2026-08-20"), learning_dir=tmp_path, snapshot_file="a.json",
        generated_at_utc=_GENERATED,
    )
    fwd.register_us_core_screen_forward(
        _snapshot("2026-08-21"), learning_dir=tmp_path, snapshot_file="b.json",
        generated_at_utc=_GENERATED,
    )
    path = fwd.register_us_core_screen_forward(
        _snapshot("2026-08-21"), learning_dir=tmp_path, snapshot_file="c.json",
        generated_at_utc=_GENERATED,
    )
    body = json.loads(path.read_text(encoding="utf-8"))
    assert body["screen_count"] == 2
    dates = [item["screen_date"] for item in body["registrations"]]
    assert dates == ["2026-08-20", "2026-08-21"]
    assert body["registrations"][1]["snapshot_file"] == "c.json"


def test_contract_is_frozen_on_first_write_and_cannot_be_swapped_silently(tmp_path):
    """A5 — 결과를 본 뒤 지표를 갈아끼우는 경로를 막는다(사후 선택 편의 차단)."""
    snapshot = _snapshot()
    path = fwd.register_us_core_screen_forward(
        snapshot, learning_dir=tmp_path, snapshot_file="a.json",
        generated_at_utc="2026-08-23T00:00:00+00:00",
    )
    body = json.loads(path.read_text(encoding="utf-8"))
    # frozen_at 은 리터럴이 아니라 **처음 기록한 날**이다.
    assert body["contract"]["frozen_at"] == "2026-08-23"
    assert body["contract"]["contract_revision"] == 1
    digest = body["contract"]["contract_hash"]
    assert digest.startswith("us-fwd-contract-")

    # 나중 등록은 같은 계약이면 최초 동결일을 **이어받는다**(오늘 날짜로 갈아끼우지 않는다).
    path = fwd.register_us_core_screen_forward(
        _snapshot("2026-08-24"), learning_dir=tmp_path, snapshot_file="b.json",
        generated_at_utc="2026-09-30T00:00:00+00:00",
    )
    body = json.loads(path.read_text(encoding="utf-8"))
    assert body["contract"]["frozen_at"] == "2026-08-23"

    # 계약이 바뀌면 기본 경로는 fail-loud 다.
    doc = json.loads(path.read_text(encoding="utf-8"))
    doc["contract"]["primary_horizon_days"] = 5
    doc["contract"]["contract_hash"] = "us-fwd-contract-other"
    path.write_text(json.dumps(doc), encoding="utf-8")
    with pytest.raises(fwd.UsForwardContractChanged, match="판정 계약"):
        fwd.register_us_core_screen_forward(
            _snapshot("2026-08-25"), learning_dir=tmp_path, snapshot_file="c.json",
            generated_at_utc="2026-09-30T00:00:00+00:00",
        )


def test_an_explicit_contract_change_bumps_the_revision_and_keeps_the_old_one(tmp_path):
    fwd.register_us_core_screen_forward(
        _snapshot("2026-08-20"), learning_dir=tmp_path, snapshot_file="a.json",
        generated_at_utc="2026-08-23T00:00:00+00:00",
    )
    path = us_core_screen_forward_path(tmp_path)
    doc = json.loads(path.read_text(encoding="utf-8"))
    first_hash = doc["registrations"][0]["contract_hash"]
    doc["contract"]["primary_estimator"] = "pearson_ic"      # 다른 계약으로 위조
    doc["contract"]["contract_hash"] = "us-fwd-contract-legacy"
    path.write_text(json.dumps(doc), encoding="utf-8")

    path = fwd.register_us_core_screen_forward(
        _snapshot("2026-08-21"), learning_dir=tmp_path, snapshot_file="b.json",
        generated_at_utc="2026-09-30T00:00:00+00:00", allow_contract_change=True,
    )
    body = json.loads(path.read_text(encoding="utf-8"))
    assert body["contract"]["contract_revision"] == 2
    assert body["contract"]["frozen_at"] == "2026-09-30"
    assert body["contract_history"][0]["primary_estimator"] == "pearson_ic"
    # 구 revision 등록은 사라지지 않고 자기 계약 해시를 그대로 갖는다.
    old, new = body["registrations"]
    assert old["screen_date"] == "2026-08-20"
    assert old["contract_hash"] == first_hash          # 그 예측이 선 계약은 그대로 남는다
    assert old["contract_revision"] == 1
    assert new["contract_revision"] == 2


def test_registration_carries_the_cohort_composition(tmp_path):
    """A6 — 축 구성이 다른 단면을 한 표본으로 섞지 못하게 등록 시점 사실을 동봉한다."""
    path = fwd.register_us_core_screen_forward(
        _snapshot(), learning_dir=tmp_path, snapshot_file="a.json",
        generated_at_utc=_GENERATED,
    )
    entry = json.loads(path.read_text(encoding="utf-8"))["registrations"][0]
    assert entry["contract_hash"].startswith("us-fwd-contract-")
    assert entry["families_present_counts"] == {"value": 60, "quality": 60, "momentum": 60}
    assert entry["momentum_coverage_pct"] == pytest.approx(100.0)
    contract = json.loads(path.read_text(encoding="utf-8"))["contract"]
    assert "관측 카운터를 분리" in contract["cohort_note"]


def test_corrupt_report_reads_as_absent(tmp_path):
    path = us_core_screen_forward_path(tmp_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    assert fwd.read_us_forward_report(path) is None


# ── ② 정산기 ────────────────────────────────────────────────────────────────────────

def test_settlement_measures_due_horizons_and_preserves_them_on_rerun(tmp_path):
    observe, learning = tmp_path / "observe", tmp_path / "learning"
    snapshot = _snapshot()
    snap_path = save_core_screen_snapshot(snapshot, observe_dir=observe)
    fwd.register_us_core_screen_forward(
        snapshot,
        learning_dir=learning,
        snapshot_file=snap_path,
        generated_at_utc=_GENERATED,
    )
    sessions = _sessions()
    result = fwd.settle_us_core_screen_forward(
        learning_dir=learning,
        observe_dir=observe,
        calendar=sessions,
        available_dates=sessions,
        price_lookup=_price_lookup(sessions),
        generated_at_utc="2026-12-01T00:00:00+00:00",
    )
    assert result.measured_cell_count == 3 and result.pending_cell_count == 0
    report = json.loads(result.path.read_text(encoding="utf-8"))
    horizons = report["registrations"][0]["horizons"]
    assert {item["status"] for item in horizons} == {fwd.STATUS_MEASURED}
    primary = next(item for item in horizons if item["horizon_days"] == 21)
    section = primary["cross_sections"][0]
    assert primary["next_open_date"] == sessions[1]
    assert section["rank_ic"] == pytest.approx(1.0)
    assert section["spread_median"] > 0
    assert primary["top_vs_control"]["median_spread"] > 0
    cohort = report["settlement"]["cohorts"][0]
    assert cohort["monthly_observation_count"] == 1
    assert cohort["judgment_status"] == fwd.STATUS_PENDING

    def should_not_run(*_args, **_kwargs):
        raise AssertionError("MEASURED horizons must not be fetched again")

    rerun = fwd.settle_us_core_screen_forward(
        learning_dir=learning,
        observe_dir=observe,
        calendar=sessions,
        available_dates=sessions,
        price_lookup=should_not_run,
        generated_at_utc="2026-12-02T00:00:00+00:00",
    )
    assert rerun.measured_cell_count == 3 and rerun.pending_cell_count == 0


def test_settlement_keeps_a_horizon_pending_when_a_ledger_session_is_missing(tmp_path):
    observe, learning = tmp_path / "observe", tmp_path / "learning"
    snapshot = _snapshot()
    snap_path = save_core_screen_snapshot(snapshot, observe_dir=observe)
    fwd.register_us_core_screen_forward(
        snapshot,
        learning_dir=learning,
        snapshot_file=snap_path,
        generated_at_utc=_GENERATED,
    )
    sessions = _sessions()
    available = [value for value in sessions if value != sessions[10]]
    result = fwd.settle_us_core_screen_forward(
        learning_dir=learning,
        observe_dir=observe,
        calendar=sessions,
        available_dates=available,
        price_lookup=_price_lookup(sessions),
        generated_at_utc="2026-12-01T00:00:00+00:00",
    )
    assert result.measured_cell_count == 1 and result.pending_cell_count == 2
    horizons = json.loads(result.path.read_text(encoding="utf-8"))["registrations"][0][
        "horizons"
    ]
    assert horizons[0]["status"] == fwd.STATUS_MEASURED
    assert all("원장 세션 1개 부족" in item["pending_reason"] for item in horizons[1:])


def test_settlement_exposes_symbol_drops_without_fabricating_returns(tmp_path):
    observe, learning = tmp_path / "observe", tmp_path / "learning"
    snapshot = _snapshot()
    snap_path = save_core_screen_snapshot(snapshot, observe_dir=observe)
    fwd.register_us_core_screen_forward(
        snapshot,
        learning_dir=learning,
        snapshot_file=snap_path,
        generated_at_utc=_GENERATED,
    )
    sessions = _sessions()
    result = fwd.settle_us_core_screen_forward(
        learning_dir=learning,
        observe_dir=observe,
        calendar=sessions,
        available_dates=sessions,
        price_lookup=_price_lookup(
            sessions, missing_next_symbol="S000", jump_symbol="S059"
        ),
        generated_at_utc="2026-12-01T00:00:00+00:00",
    )
    primary = next(
        item
        for item in json.loads(result.path.read_text(encoding="utf-8"))["registrations"][0][
            "horizons"
        ]
        if item["horizon_days"] == 21
    )
    section = primary["cross_sections"][0]
    assert section["n"] == 58
    assert section["dropped"] == {
        fwd.DROP_CORPORATE_ACTION: 1,
        fwd.DROP_NO_NEXT_OPEN: 1,
    }


# ── ③ 판독기 ────────────────────────────────────────────────────────────────────────

def test_reader_reports_missing_snapshot_without_faking_an_empty_table(tmp_path):
    state = UsCoreScreenReader(tmp_path / "observe", tmp_path / "learning").state()
    assert state["available"] is False
    assert state["status"] == cs.CORE_SCREEN_MISSING
    assert state["rows"] == [] and state["blank_reason"]
    assert state["forward"]["available"] is False


def test_reader_reports_unreadable_snapshot_distinctly(tmp_path):
    observe = tmp_path / "observe"
    (observe / "core_screen").mkdir(parents=True)
    (observe / "core_screen" / f"US_{_TRADING_DATE}.json").write_text(
        "{broken", encoding="utf-8"
    )
    state = UsCoreScreenReader(observe, tmp_path / "learning").state()
    assert state["available"] is False
    assert state["status"] == cs.CORE_SCREEN_UNREADABLE
    assert state["blank_reason"]


def test_reader_projects_rows_axes_and_forward_registration(tmp_path):
    observe, learning = tmp_path / "observe", tmp_path / "learning"
    snapshot = _snapshot()
    snap_path = save_core_screen_snapshot(snapshot, observe_dir=observe)
    fwd.register_us_core_screen_forward(
        snapshot, learning_dir=learning, snapshot_file=snap_path,
        generated_at_utc=_GENERATED,
    )
    state = UsCoreScreenReader(observe, learning, display_rows=5).state()
    assert state["available"] is True and state["market"] == cs.MARKET_US
    assert state["trading_date"] == _TRADING_DATE
    assert state["ranked_count"] == 60 and len(state["rows"]) == 5
    row = state["rows"][0]
    assert row["rank"] == 1 and row["exchange"] == "NASDAQ"
    assert set(row["axis_values"]) == set(cs.US_ALL_AXES)
    assert set(row["family_scores"]) == set(cs.US_ALL_FAMILIES)
    assert row["market_cap_usd"] == 1e10
    assert row["median_dollar_volume_usd"] == 25e6
    assert row["total_equity_asof"] == "20260630"
    assert row["shares_asof"] == "20260630"
    assert state["design_weight_covered"] == 0.9
    assert state["effective_axis_exposure"][cs.EXPOSURE_QUALITY_NON_PRICE] > 0.38
    assert set(state["realized_axis_exposure"]) == set(cs.ALL_EXPOSURES)
    assert state["family_row_counts"] == {"value": 60, "quality": 60, "momentum": 60}
    forward = state["forward"]
    assert forward["available"] is True
    assert forward["settlement_implemented"] is True
    assert forward["measured_cell_count"] == 0
    assert forward["pending_cell_count"] == 3
    assert forward["monthly_observation_count"] == 0
    assert forward["registration"]["screen_date"] == _TRADING_DATE
    assert forward["primary_horizon_days"] == 21


def test_reader_is_read_only_and_creates_no_files(tmp_path):
    observe, learning = tmp_path / "observe", tmp_path / "learning"
    before = sorted(p.name for p in tmp_path.iterdir())
    UsCoreScreenReader(observe, learning).state()
    assert sorted(p.name for p in tmp_path.iterdir()) == before


# ── ④ 드리프트 잠금 + 라우트 ─────────────────────────────────────────────────────────

def test_dashboard_mirrors_match_the_producer_constants():
    assert reader_mod.US_FORWARD_SCHEMA == fwd.US_CORE_SCREEN_FORWARD_SCHEMA
    assert reader_mod.PRIMARY_HORIZON_DAYS == fwd.PRIMARY_HORIZON_DAYS
    assert reader_mod.REQUIRED_MONTHLY_OBSERVATIONS == fwd.REQUIRED_MONTHLY_OBSERVATIONS
    assert reader_mod.DEFAULT_US_OBSERVE_DIR == US_DATA_OBSERVE_DIR
    assert reader_mod.DEFAULT_US_LEARNING_DIR == US_DATA_LEARNING_DIR


def test_api_us_screen_serves_the_snapshot(tmp_path):
    state_dir = tmp_path / "state"
    state_dir.mkdir()
    observe = tmp_path / "us" / "observe"
    learning = tmp_path / "us" / "learning"
    snapshot = _snapshot()
    snap_path = save_core_screen_snapshot(snapshot, observe_dir=observe)
    fwd.register_us_core_screen_forward(
        snapshot, learning_dir=learning, snapshot_file=snap_path,
        generated_at_utc=_GENERATED,
    )
    app = create_app(
        state_dir, tmp_path / "ledger",
        us_observe_dir=observe, us_learning_dir=learning,
        observe_dir=tmp_path / "observe", learning_dir=tmp_path / "learning",
    )
    with TestClient(app) as client:
        response = client.get("/api/us/screen")
    assert response.status_code == 200
    body = response.json()
    assert body["available"] is True
    assert body["market"] == "US"
    assert body["rows"][0]["symbol"] == snapshot.rows[0].symbol
    assert body["forward"]["settlement_implemented"] is True


def test_api_us_screen_is_honest_when_nothing_has_been_produced(tmp_path):
    state_dir = tmp_path / "state"
    state_dir.mkdir()
    app = create_app(
        state_dir, tmp_path / "ledger",
        us_observe_dir=tmp_path / "us" / "observe",
        us_learning_dir=tmp_path / "us" / "learning",
        observe_dir=tmp_path / "observe", learning_dir=tmp_path / "learning",
    )
    with TestClient(app) as client:
        response = client.get("/api/us/screen")
    body = response.json()
    assert response.status_code == 200
    assert body["available"] is False and body["rows"] == []
    assert body["blank_reason"]
