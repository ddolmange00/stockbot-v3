"""manage-resim replay 드라이버 테스트 — 신규 로직(stop 추출·조립 skip·집계·ablation)만 타깃.

look-ahead 게이트·forward OHLC 추출(load_candidate_entries/build_signal_paths)은 자체 테스트가 있어
여기선 재검하지 않는다. 이 드라이버가 새로 더한 것만 검증: scenario_stop → initial_stop 매핑,
honest-skip 규칙, R-예산 qty 사이징, 코호트 집계, 레버 ablation.
"""
from __future__ import annotations

import json

import pytest

from stockbot.learning.backtest import SignalPath
from stockbot.learning.measurement.manage_resim import ResimBar
from stockbot.learning.measurement.manage_resim_replay import (
    CampaignInput,
    assemble_campaign_inputs,
    attribution_sweep,
    extract_stop_map,
    lever_variants,
    run_manage_replay,
)
from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import CandidateEntry
from stockbot.position.models import ManageParams


def _entry(symbol, date="20260707", rank=1, tags=()):
    return CandidateEntry(symbol=symbol, entry_date=date, rank=rank, tags=tuple(tags))


def _path(entry_price, highs, lows, closes, opens=None):
    return SignalPath(
        entry_price=entry_price, highs=highs, lows=lows, closes=closes,
        opens=opens if opens is not None else closes, label="t",
    )


# ── extract_stop_map ──────────────────────────────────────────────────────────
def test_extract_stop_map_keys_by_symbol_and_date(tmp_path):
    f = tmp_path / "KR_PREMARKET_2026-07-07.json"
    f.write_text(json.dumps({
        "trading_date": "2026-07-07",
        "candidates": [
            {"symbol": "013120", "scenario_stop": 2305.0},
            {"symbol": "101730", "scenario_stop": 2760.0},
            {"symbol": "999999", "scenario_stop": None},      # gap_reason → omit
            {"symbol": "888888", "scenario_stop": -5.0},      # 비양수 → omit
            {"symbol": "777777"},                             # 필드 부재 → omit
        ],
    }), encoding="utf-8")
    m = extract_stop_map(str(f))
    assert m == {("013120", "20260707"): 2305.0, ("101730", "20260707"): 2760.0}


def test_extract_stop_map_bad_trading_date(tmp_path):
    f = tmp_path / "bad.json"
    f.write_text(json.dumps({"trading_date": "", "candidates": [{"symbol": "1", "scenario_stop": 10.0}]}))
    assert extract_stop_map(str(f)) == {}


# ── F2(owner 검수): scenario_stop 직독 → 실행 경로 stop 재현(atr_at_scan 있을 때) ──
def test_extract_stop_map_reproduces_execution_stop_with_atr(tmp_path):
    """atr_at_scan+playbook+key_levels 있으면 표시 scenario_stop(넓음) 대신 실행 stop(structure-buffer)."""
    f = tmp_path / "KR_PREMARKET_2026-07-07.json"
    f.write_text(json.dumps({
        "trading_date": "2026-07-07",
        "candidates": [{
            "symbol": "005930", "scenario_stop": 8000.0,   # 표시(daily-scale·넓음)
            "scenario_entry": 10000.0, "atr_at_scan": 200.0,
            "allowed_playbooks": ["SWING_PULLBACK_BUY"], "style": "SWING",
            "key_levels": {"support_zone_lo": 9500.0},
        }],
    }), encoding="utf-8")
    m = extract_stop_map(str(f))
    # SWING_PULLBACK_BUY stop_source=support_zone_lo(9500) - 0.4*200 = 9420 (min-floor 9800 미발동).
    assert m[("005930", "20260707")] == 9420.0   # 실행 stop, 8000 아님


def test_extract_stop_map_ignores_intraday_swing_low_for_swing_setups(tmp_path):
    """STR-3(2026-09-15): 단타xdaily-scale 후보에 ``intraday_swing_low`` 를 우선하던 S-U2 override 는
    그 셋업과 함께 삭제됐다 — 스윙 셋업은 선언된 ``stop_source`` 만 읽는다(실행경로 정합)."""
    f = tmp_path / "KR_PREMARKET_2026-07-07.json"
    f.write_text(json.dumps({
        "trading_date": "2026-07-07",
        "candidates": [{
            "symbol": "005930", "scenario_stop": 8000.0,
            "scenario_entry": 10000.0, "atr_at_scan": 200.0,
            "allowed_playbooks": ["SWING_PULLBACK_BUY"], "style": "SWING",
            "key_levels": {"support_zone_lo": 8000.0, "intraday_swing_low": 9700.0},
        }],
    }), encoding="utf-8")
    m = extract_stop_map(str(f))
    # support_zone_lo(8000) - 0.4*200 = 7920 → intraday_swing_low(9700) 는 소비되지 않는다.
    assert m[("005930", "20260707")] == 7920.0


def test_extract_stop_map_falls_back_without_atr(tmp_path):
    """atr_at_scan 부재(구파일) → scenario_stop 폴백(하위호환)."""
    f = tmp_path / "KR_PREMARKET_2026-07-07.json"
    f.write_text(json.dumps({
        "trading_date": "2026-07-07",
        "candidates": [{"symbol": "005930", "scenario_stop": 8000.0,
                        "allowed_playbooks": ["SWING_PULLBACK_BUY"]}],
    }), encoding="utf-8")
    assert extract_stop_map(str(f)) == {("005930", "20260707"): 8000.0}


def test_extract_stop_map_missing_file(tmp_path):
    assert extract_stop_map(str(tmp_path / "nope.json")) == {}


# ── assemble_campaign_inputs (honest-skip + qty) ─────────────────────────────
def test_assemble_skips_and_qty_sizing():
    entries = [_entry("A"), _entry("B"), _entry("C"), _entry("D")]
    paths = {
        # opens[0] == entry_price (build_signal_paths 규약: entry_price = 진입-일 시가)
        ("A", "20260707"): _path(100.0, [110], [95], [108], opens=[100.0]),
        ("B", "20260707"): _path(100.0, [101], [80], [82], opens=[100.0]),
        ("D", "20260707"): _path(50.0, [51], [40], [45], opens=[50.0]),   # open 50 <= stop 60 → gap_below_stop
        # C: no path
    }
    stop_map = {
        ("A", "20260707"): 90.0,   # psr=10 → qty = 1_000_000/10 = 100000
        ("B", "20260707"): 90.0,   # psr=10
        ("D", "20260707"): 60.0,   # open 50 <= 60 → skip
        # C: no stop (also no path — no_path wins, checked first)
    }
    skips: dict[str, int] = {}
    inputs = assemble_campaign_inputs(entries, paths, stop_map, risk_budget_krw=1_000_000.0,
                                     skip_reasons=skips)
    got = {ci.symbol for ci in inputs}
    assert got == {"A", "B"}
    assert skips == {"no_path": 1, "gap_below_stop": 1}
    a = next(ci for ci in inputs if ci.symbol == "A")
    assert a.entry_price == 100.0 and a.initial_stop == 90.0
    assert a.qty == 100_000  # floor(1_000_000 / 10)
    assert a.bars[0] == ResimBar(open=100.0, high=110.0, low=95.0, close=108.0)


def test_assemble_no_stop_when_path_present():
    entries = [_entry("A")]
    paths = {("A", "20260707"): _path(100.0, [110], [95], [108])}
    skips: dict[str, int] = {}
    inputs = assemble_campaign_inputs(entries, paths, {}, skip_reasons=skips)
    assert inputs == []
    assert skips == {"no_stop": 1}


# ── run_manage_replay 집계 ────────────────────────────────────────────────────
def _stop_hit_input(symbol="S"):
    # entry 100 / stop 90 / bar low 88 관통 → stop_hit, gross_r=-1.0
    return CampaignInput(
        symbol=symbol, entry_date="20260707", entry_price=100.0, initial_stop=90.0, qty=100,
        bars=(ResimBar(95.0, 96.0, 88.0, 91.0),),
    )


def _runner_input(symbol="R"):
    # 강한 상승 추세 → open_marked 혹은 TP/trail. 여러 bar 로 pyramid 유발.
    bars = tuple(ResimBar(o, o + 8, o - 1, o + 6) for o in (100.0, 106.0, 112.0, 118.0, 124.0))
    return CampaignInput(
        symbol=symbol, entry_date="20260707", entry_price=100.0, initial_stop=90.0, qty=100, bars=bars,
    )


def test_run_manage_replay_aggregation():
    inputs = [_stop_hit_input("S1"), _stop_hit_input("S2"), _runner_input("R1")]
    s = run_manage_replay(inputs)
    assert s.n_campaigns == 3
    assert s.status == "OK"
    assert 0.0 <= s.win_rate <= 1.0
    # 두 stop_hit 은 net<0(loss), runner 는 net>0 기대 → win_rate = 1/3
    assert s.win_rate == pytest.approx(1 / 3)
    assert s.exit_reason_counts.get("stop_hit", 0) == 2
    assert s.mean_net_r == pytest.approx(sum(r.net_r for _, r in s.results) / 3)
    assert len(s.results) == 3


def test_run_manage_replay_empty_is_no_evidence_not_zero():
    """SB-4 MAJOR: 코호트 0건은 '무효 엣지 0R'(0.0)이 아니라 '측정 불가'(None + NO_EVIDENCE)다 —
    0.0 이면 COMPLETED 영수증·대시보드에 실수 지표로 위장돼 실린다(forward 미경과에서 100% 재현)."""
    s = run_manage_replay([], skip_reasons={"no_path": 5})
    assert s.n_campaigns == 0
    assert s.n_skipped == 5
    assert s.status == "NO_EVIDENCE"
    assert s.mean_net_r is None and s.median_net_r is None
    assert s.mean_gross_r is None and s.win_rate is None and s.mean_bars_held is None
    d = s.to_dict()
    assert d["status"] == "NO_EVIDENCE" and d["mean_net_r"] is None and d["win_rate"] is None


def test_run_manage_replay_carries_skip_reasons():
    s = run_manage_replay([_stop_hit_input()], skip_reasons={"no_stop": 2})
    assert s.n_skipped == 2
    assert s.skip_reasons == {"no_stop": 2}


# ── 레버 ablation ─────────────────────────────────────────────────────────────
def test_lever_variants_toggle_shape():
    v = lever_variants(ManageParams())
    assert set(v) == {"baseline", "pyramid_off", "tp_ladder_off", "giveback_off", "trail_chandelier_off"}
    assert v["pyramid_off"].pyramid_max_adds == 0
    assert v["trail_chandelier_off"].chandelier_mult is None
    assert v["giveback_off"].giveback_arm_r == 999.0
    # 도달불가 임계로 무력화 — __post_init__ 불변식 위반 없이 생성돼야 함
    assert v["tp_ladder_off"].tp1_r == 999.0 and v["tp_ladder_off"].tp2_r == 1000.0


def test_pyramid_off_removes_adds():
    inputs = [_runner_input("R1")]
    sweep = attribution_sweep(inputs)
    assert set(sweep) == {"baseline", "pyramid_off", "tp_ladder_off", "giveback_off", "trail_chandelier_off"}
    # pyramid_off 는 add 가 0 이어야 함(baseline 은 추세라 add 발생 가능)
    assert sweep["pyramid_off"].total_pyramid_adds == 0
    assert sweep["baseline"].total_pyramid_adds >= sweep["pyramid_off"].total_pyramid_adds


# ── CLI 봉 소스 배선 (DK-18 S8-d) ─────────────────────────────────────────────
#
# S8-c 가 `build_signal_paths` 의 "인자 없으면 pykrx(MDC 로그인)" 암묵 기본값을 삭제하고
# fail-loud 로 바꿨다. 이 드라이버는 `fetch_fn=None` 으로만 부르고 있어 CLI 가 ValueError 로
# 죽는 상태였다 → 아래 두 테스트가 `--bars-archive` 배선을 잠근다.

_PREMARKET_CANDIDATE = {
    "schema_version": "candidate.v1",
    "trading_date": "2026-07-21",
    "market": "KR",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-07-20T23:30:00+00:00",  # = 2026-07-21 08:30 KST(장전)
    "candidates": [{"symbol": "005930", "rank": 1, "engine_votes": ["ORB"]}],
}


def test_cli_requires_an_explicit_bar_archive():
    """봉 소스 없이 도는 측정기를 만들지 않는다(fail-closed)."""
    from stockbot.learning.measurement import manage_resim_replay as mod

    with pytest.raises(SystemExit):
        mod.main(["--dates", "2026-07-21"])


def test_cli_feeds_the_archive_history_seam_into_build_signal_paths(tmp_path, monkeypatch):
    """`--bars-archive` → ArchiveBarSource.history_fn → build_signal_paths 까지 실제로 흐른다."""
    from stockbot.learning.measurement import manage_resim_replay as mod
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
    from tests.unit.test_reject_verdict_runner import _FakeMarketQuery

    (tmp_path / "KR_PREMARKET_2026-07-21.json").write_text(
        json.dumps(_PREMARKET_CANDIDATE), encoding="utf-8"
    )
    monkeypatch.setattr(mod, "candidates_dir", lambda: tmp_path)

    query = _FakeMarketQuery({})
    seen: list[str] = []
    history_calls: list[str] = []

    def factory(db_path=None, **kwargs):
        seen.append(str(db_path))
        src = ArchiveBarSource(query=query)
        original = src.history_fn

        def spy(start: str, end: str, ticker: str):
            history_calls.append(ticker)
            return original(start, end, ticker)

        src.history_fn = spy  # 인스턴스 속성이 바운드 메서드를 가린다
        return src

    monkeypatch.setattr(
        "stockbot.learning.measurement.archive_bar_source.ArchiveBarSource", factory
    )

    rc = mod.main(["--bars-archive", "/opaque/kr.sqlite3", "--dates", "2026-07-21"])

    assert rc == 0
    assert seen == ["/opaque/kr.sqlite3"]
    # 아카이브에 봉이 0건이라 코호트는 NO_EVIDENCE 지만, seam 은 실제로 호출됐다.
    assert history_calls == ["005930"]
    assert query.closed is True
