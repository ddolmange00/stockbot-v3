"""W3 — thesis layer wired into scan_orchestrator.run_scan (scanner-side, trade-inert, fail-soft).

Proves:
  1. run_scan(thesis_store=...) populates the durable store DERIVED from the written candidate file;
  2. 원칙 G — the written candidate file's candidates (ranking/emission) are byte-identical whether the
     thesis store is absent (None) or populated (the store can never feed back into ranking);
  3. fail-soft — a thesis store that raises never aborts candidate production;
  4. cross-day carryover across two scans (the durable multi-day point of the watchlist).
All store + candidate writes go to tmp_path — never shared/.
"""
from __future__ import annotations

from pathlib import Path

from stockbot.app.scan.scan_orchestrator import _update_thesis_tracking, run_scan
from stockbot.scenario.thesis_store import ThesisState, WatchlistStore
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.utils.atomic_json import read_json, write_json

TDATE = "2026-06-01"
TDATE2 = "2026-06-02"


def _strip_run_identity(candidate: dict) -> dict:
    """Remove run-scoped provenance while preserving all ranking and scenario semantics."""
    out = dict(candidate)
    evidence = dict(out.get("candidate_evidence") or {})
    for key in ("candidate_id", "scan_run_id", "pit_cutoff"):
        evidence.pop(key, None)
    out["candidate_evidence"] = evidence
    match_set = dict(out.get("scenario_match_set") or {})
    for key in ("candidate_id", "scan_run_id", "match_set_id"):
        match_set.pop(key, None)
    out["scenario_match_set"] = match_set
    return out


def _bar(symbol: str, tdate: str = TDATE, **over) -> BarData:
    d = {
        "symbol": symbol, "trading_date": tdate, "open": 9900.0, "high": 10100.0, "low": 9800.0,
        "close": 10000.0, "volume": 1_000_000, "market_cap_krw": 200_000_000_000,
        "avg_volume_20": 125_000.0, "atr_14": 200.0, "rvol": 8.0, "prior_high": 10050.0,
        "prior_low": 9700.0, "vwap": 9990.0,
    }
    d.update(over)
    return BarData(**d)


class FakeProvider:
    name = "fake"
    capabilities = frozenset({"daily_bars", "daily_history"})

    def __init__(self, bars: dict[str, BarData]) -> None:
        self._bars = bars

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        return self._bars


def test_run_scan_populates_thesis_store(tmp_path: Path):
    store = WatchlistStore(tmp_path / "thesis")
    out = tmp_path / "cand"
    provider = FakeProvider({"005930": _bar("005930"), "000660": _bar("000660")})
    rep = run_scan(provider, "KR", "CLOSE", TDATE, out, thesis_store=store)
    assert rep.candidate_count == 2

    recs = store.load()
    assert set(recs) == {"005930", "000660"}
    rec = recs["005930"]
    assert rec.state is ThesisState.WATCHING        # day 1
    assert rec.first_seen == TDATE
    assert rec.seen_trading_dates == (TDATE,)
    assert rec.days_tracked == 1
    assert len(rec.score_history) == 1
    assert rec.score_history[0].scan_mode == "CLOSE"
    # the score point's observed_at_utc IS the candidate file's created_at_utc (look-ahead anchor)
    assert read_json(rep.path)["created_at_utc"] == rec.score_history[0].observed_at_utc


def test_cross_day_carryover_via_two_scans(tmp_path: Path):
    store = WatchlistStore(tmp_path / "thesis")
    out = tmp_path / "cand"
    run_scan(FakeProvider({"005930": _bar("005930", TDATE)}), "KR", "CLOSE", TDATE, out,
             thesis_store=store)
    run_scan(FakeProvider({"005930": _bar("005930", TDATE2)}), "KR", "CLOSE", TDATE2, out,
             thesis_store=store)
    rec = store.load()["005930"]
    assert rec.days_tracked == 2
    assert rec.seen_trading_dates == (TDATE, TDATE2)
    assert rec.last_seen == TDATE2
    assert rec.first_seen == TDATE


def test_principle_g_candidate_file_identical_with_or_without_thesis(tmp_path: Path):
    # The thesis store must NOT influence ranking/emission. The candidate file is written BEFORE the
    # thesis layer runs and the layer only reads it, so the emitted candidates must be identical.
    provider = FakeProvider({"005930": _bar("005930"), "000660": _bar("000660")})

    rep_none = run_scan(provider, "KR", "CLOSE", TDATE, tmp_path / "none")  # thesis_store omitted
    candidates_none = read_json(rep_none.path)["candidates"]

    store = WatchlistStore(tmp_path / "thesis")
    # pre-populate the store with an unrelated thesis to maximize the chance feedback would show
    run_scan(FakeProvider({"999999": _bar("999999")}), "KR", "CLOSE", TDATE, tmp_path / "warm",
             thesis_store=store)
    rep_pop = run_scan(provider, "KR", "CLOSE", TDATE, tmp_path / "pop", thesis_store=store)
    candidates_pop = read_json(rep_pop.path)["candidates"]

    assert [_strip_run_identity(c) for c in candidates_none] == [
        _strip_run_identity(c) for c in candidates_pop
    ]
    assert "005930" in store.load()                 # and the store was actually populated (wired)


class _BoomStore(WatchlistStore):
    """A store whose load() raises — to prove thesis failure never aborts candidate production."""

    def load(self):  # type: ignore[override]
        raise RuntimeError("boom")


def test_thesis_failure_is_fail_soft(tmp_path: Path):
    out = tmp_path / "cand"
    provider = FakeProvider({"005930": _bar("005930")})
    # must NOT raise — the candidate file is the SSOT and is written before the thesis layer runs
    rep = run_scan(provider, "KR", "CLOSE", TDATE, out, thesis_store=_BoomStore(tmp_path / "boom"))
    assert rep.path.exists()
    assert rep.candidate_count == 1
    assert read_json(rep.path)["candidates"][0]["symbol"] == "005930"


def test_no_thesis_store_is_a_noop(tmp_path: Path):
    # backward-compat: existing callers pass no thesis_store → no thesis file written, scan unaffected
    out = tmp_path / "cand"
    rep = run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, out)
    assert rep.candidate_count == 1
    assert not (tmp_path / "thesis_by_symbol.json").exists()


def test_failed_update_preserves_prior_store(tmp_path: Path):
    # crash-window self-heal: a failed thesis update (load raises before save) must leave the prior
    # durable store on disk untouched — the next good scan re-derives from there.
    thesis_dir = tmp_path / "thesis"
    out = tmp_path / "cand"
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, out,
             thesis_store=WatchlistStore(thesis_dir))
    assert "005930" in WatchlistStore(thesis_dir).load()        # scan 1 populated the store

    run_scan(FakeProvider({"000660": _bar("000660", TDATE2)}), "KR", "CLOSE", TDATE2, out,
             thesis_store=_BoomStore(thesis_dir))               # scan 2 update raises (load boom)
    assert "005930" in WatchlistStore(thesis_dir).load()        # prior store intact (save never ran)


def test_prior_thesis_is_inert_meta_only(tmp_path: Path):
    # 슬라이스 1b-2 (대표님 2026-06-14): prior thesis(state/days/text)는 트레이더 전달을 위해 후보에
    # stamp되되, 랭킹/순서/점수/votes/levels 같은 emission에는 영향이 없어야 한다(trade-inert, 원칙 G
    # 핵심 유지). store有/無가 thesis 메타 필드 외에는 byte-동일.
    store = WatchlistStore(tmp_path / "thesis")
    run_scan(FakeProvider({"005930": _bar("005930", TDATE)}), "KR", "CLOSE", TDATE, tmp_path / "d1",
             thesis_store=store)
    assert "005930" in store.load()                             # 005930 now carries a prior thesis

    prov2 = FakeProvider({"005930": _bar("005930", TDATE2), "000660": _bar("000660", TDATE2)})
    rep_store = run_scan(prov2, "KR", "CLOSE", TDATE2, tmp_path / "d2s", thesis_store=store)
    rep_none = run_scan(prov2, "KR", "CLOSE", TDATE2, tmp_path / "d2n")  # identical inputs, no store
    cs = read_json(rep_store.path)["candidates"]
    cn = read_json(rep_none.path)["candidates"]
    _THESIS_META = {"thesis_state", "thesis_text", "thesis_days_tracked"}

    def _strip(c):
        return _strip_run_identity({k: v for k, v in c.items() if k not in _THESIS_META})

    # 랭킹 입력(symbol/rank/scores/votes/levels/activation/thesis_type 등)은 thesis 유무로 동일
    assert [_strip(c) for c in cs] == [_strip(c) for c in cn]
    # 그리고 005930엔 prior thesis 메타가 실제로 실린다(전달 확인)
    c930 = next(c for c in cs if c["symbol"] == "005930")
    assert c930.get("thesis_state") in ("WATCHING", "READY", "RETIRED")


def test_thesis_state_is_meta_not_a_ranking_vote(tmp_path: Path):
    # 대표님 2026-06-14: thesis_state는 trade-inert 메타로 후보에 전달되되, engine_votes(측정/랭킹 축)나
    # 파일 루트 thesis/watchlist 블록으로 새지 않는다(원칙 G — votes에 thesis 라벨 오염 금지).
    store = WatchlistStore(tmp_path / "thesis")
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path / "d1",
             thesis_store=store)
    rep = run_scan(FakeProvider({"005930": _bar("005930", TDATE2)}), "KR", "CLOSE", TDATE2,
                   tmp_path / "d2", thesis_store=store)
    data = read_json(rep.path)
    assert "thesis" not in data and "watchlist" not in data    # 파일 루트 thesis 블록 없음(유지)
    for c in data["candidates"]:
        votes = c.get("engine_votes", [])
        assert "READY" not in votes and "WATCHING" not in votes and "RETIRED" not in votes
    # thesis_state는 메타 필드로는 전달됨(트레이더가 "왜/얼마나 감시 중"을 알게)
    c930 = next(c for c in data["candidates"] if c["symbol"] == "005930")
    assert c930.get("thesis_state") in ("WATCHING", "READY", "RETIRED")


# --------------------------- W3 end-to-end through the real candidate-file round-trip ---------------------------


def _make_candidate_file(path: Path, *, symbol: str, votes: list[str], trading_date: str,
                         created_at_utc: str, scan_mode: str = "CLOSE") -> Path:
    item = CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=70000.0), activation_required=("level_respect",),
        risk_flags=(), engine_votes=tuple(votes),
    )
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date=trading_date, market="KR", scan_mode=scan_mode,
        created_at_utc=created_at_utc, expires_at=created_at_utc,
        data_quality=DataQuality(status="OK", provider="test"), candidates=(item,),
    )
    write_json(path, cf.to_dict())
    return path


def test_w3_drives_ready_end_to_end(tmp_path: Path):
    # a maturation tag must survive write→re-read→parse_candidate_file→update_thesis_tracking and reach
    # READY (guards a future engine_votes serialization regression silently killing all READY promotions).
    store = WatchlistStore(tmp_path / "thesis")
    path = tmp_path / "cand.json"
    for d in ("2026-06-03", "2026-06-04", "2026-06-05"):
        _make_candidate_file(path, symbol="005930", votes=["PULLBACK_52W_DETECTED"],
                             trading_date=d, created_at_utc=f"{d}T23:30:00+00:00")
        _update_thesis_tracking(store, path, run_id="t")
    rec = store.load()["005930"]
    assert rec.state is ThesisState.READY
    assert rec.days_tracked == 3


def test_w3_drives_retired_on_block_risk_end_to_end(tmp_path: Path):
    store = WatchlistStore(tmp_path / "thesis")
    path = _make_candidate_file(tmp_path / "cand.json", symbol="005930", votes=["DISCLOSURE_BLOCK_RISK"],
                                trading_date="2026-06-03", created_at_utc="2026-06-03T23:30:00+00:00")
    _update_thesis_tracking(store, path, run_id="t")
    assert store.load()["005930"].state is ThesisState.RETIRED


class _SaveBoomStore(WatchlistStore):
    """A store whose save() raises — the most dangerous fail-soft branch (a save fault mid-write)."""

    def save(self, records):  # type: ignore[override]
        raise RuntimeError("save boom")


def test_save_failure_is_fail_soft(tmp_path: Path):
    rep = run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "CLOSE", TDATE, tmp_path / "cand",
                   thesis_store=_SaveBoomStore(tmp_path / "boom"))
    assert rep.path.exists() and rep.candidate_count == 1   # save raised, production survived


def test_parse_error_is_fail_soft(tmp_path: Path):
    # a corrupt/half-written candidate file must be swallowed by the W3 helper, never re-raise
    store = WatchlistStore(tmp_path / "thesis")
    bad = tmp_path / "bad.json"
    write_json(bad, {"schema_version": SCHEMA_VERSION})   # valid JSON, fails parse_candidate_file
    _update_thesis_tracking(store, bad, run_id="t")        # must NOT raise
    assert store.load() == {}                              # nothing written


def test_same_day_overlapping_scans_idempotent_through_file_cycle(tmp_path: Path):
    # MAJOR-5 through the real load→merge→save file cycle (launchd runs PREMARKET + 4x INTRADAY/day)
    store = WatchlistStore(tmp_path / "thesis")
    out = tmp_path / "cand"
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "PREMARKET", TDATE, out, thesis_store=store)
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "INTRADAY", TDATE, out, thesis_store=store)
    run_scan(FakeProvider({"005930": _bar("005930")}), "KR", "INTRADAY", TDATE, out, thesis_store=store)
    rec = store.load()["005930"]
    assert rec.days_tracked == 1                            # set-derived: same day counted once
    assert rec.seen_trading_dates == (TDATE,)
