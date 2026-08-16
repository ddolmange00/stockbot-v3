"""U4 미장 shadow — catalog/scenario/book/journal 분기 전수 (원칙 H·실주문 0·네트워크 0)."""
from __future__ import annotations

import json

import pytest
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.contracts.trade_journal import ExitReason, TradeEventType
from trade.shared.quant.us_cost_model import UsCostModel, realized_net_usd

from us_trade.entry.us_scenario import (
    UsScenario,
    UsScenarioGap,
    UsShadowSizing,
    build_us_scenario,
    build_us_scenarios,
)
from us_trade.manage.us_shadow_book import UsShadowBook, market_from_excd
from us_trade.manage.us_trade_journal import UsTradeJournalWriter
from us_trade.strategy.us_catalog import US_STRATEGY_SEEDS, match_seed

_NOW_ISO = "2026-07-13T14:00:00+00:00"
_DATE = "2026-07-13"


def _item(symbol="NVDA", types=("SWING_TREND",), capture=100.0, hi=102.0, lo=98.0):
    return CandidateItem(
        symbol=symbol,
        rank=1,
        context_score=80.0,
        intraday_potential_score=60.0,
        swing_context_score=85.0,
        candidate_types=tuple(types),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(),
        key_levels=KeyLevels(prior_high=hi, prior_low=lo),
        activation_required=(),
        risk_flags=(),
        engine_votes=(),
        capture_price=capture,
    )


def _sizing(equity=100_000.0):
    return UsShadowSizing(equity_usd=equity)


def _scenario(symbol="NVDA", types=("SWING_TREND",), **item_kw) -> UsScenario:
    seed = match_seed(list(types))
    if seed is None:  # observation-only 시드의 geometry/book 단위 테스트용 명시 우회
        seed = match_seed(list(types), shadow_eligible_only=False)
    assert seed is not None
    out = build_us_scenario(
        _item(symbol=symbol, types=types, **item_kw), seed=seed,
        sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
    )
    assert isinstance(out, UsScenario), out
    return out


# ── catalog ──────────────────────────────────────────────────────────────────


class TestCatalog:
    def test_all_seed_playbooks_in_shared_vocab(self):
        # __post_init__ 이 이미 강제 — 레지스트리가 임포트만으로 유효함을 재확인
        assert len(US_STRATEGY_SEEDS) == 3

    def test_match_priority_first_wins(self):
        # S01은 당일 gap provider 전까지 observation-only라 Shadow 기본 매칭은 S02다.
        seed = match_seed(["SWING_TREND", "GAP_FOLLOW"])
        assert seed is not None and seed.strategy_id == "US-S02_52W_HIGH_PULLBACK"
        observed = match_seed(
            ["SWING_TREND", "GAP_FOLLOW"], shadow_eligible_only=False
        )
        assert observed is not None and observed.strategy_id == "US-S01_GAP_CONTINUATION"
        assert observed.authority == "OBSERVATION_ONLY"

    def test_no_match_is_none(self):
        assert match_seed(["EVENT_DRIVEN"]) is None
        assert match_seed([]) is None


# ── scenario geometry ─────────────────────────────────────────────────────────


class TestScenario:
    def test_happy_path_ladder_and_stop(self):
        sc = _scenario()
        legs = sc.plan.legs
        assert len(legs) == 2
        assert legs[0].trigger_price > legs[1].trigger_price > sc.plan.plan_stop
        assert legs[0].qty >= legs[1].qty >= 1          # anti-martingale(shared 강제)
        assert sc.target > legs[0].trigger_price         # 비대칭 target
        # 1R 예산: 총 리스크 <= 예산(shared build_tranche_plan 불변식 재확인)
        risk = sum(leg.qty * (leg.trigger_price - sc.plan.plan_stop) for leg in legs)
        assert risk <= _sizing().risk_budget_usd + 1e-6

    @pytest.mark.parametrize(
        "kw,reason",
        [
            ({"capture": None}, "no_capture_price"),
            ({"hi": None}, "levels_absent"),
            ({"hi": 98.0, "lo": 102.0}, "levels_absent"),      # high<low 병리
            ({"capture": 5.0, "hi": 200.0, "lo": 100.0}, "geometry_invalid"),  # 레인지>>가격
        ],
    )
    def test_gap_reasons(self, kw, reason):
        seed = match_seed(["SWING_TREND"])
        out = build_us_scenario(
            _item(**kw), seed=seed, sizing=_sizing(),
            trading_date=_DATE, now_iso=_NOW_ISO,
        )
        assert isinstance(out, UsScenarioGap) and out.reason == reason

    def test_budget_unfundable(self):
        seed = match_seed(["SWING_TREND"])
        out = build_us_scenario(
            _item(capture=90_000.0, hi=91_000.0, lo=89_000.0),  # BRK급 — 극소 계좌
            seed=seed, sizing=_sizing(equity=1_000.0),
            trading_date=_DATE, now_iso=_NOW_ISO,
        )
        assert isinstance(out, UsScenarioGap) and out.reason == "budget_unfundable"

    def test_batch_respects_cap_and_records_gaps(self):
        items = [_item(symbol=f"S{i}") for i in range(3)] + [_item(symbol="X", types=("EVENT_DRIVEN",))]
        scenarios, gaps = build_us_scenarios(
            items, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO, max_scenarios=2,
        )
        assert len(scenarios) == 2
        # 정확 판정: S2 는 cut(시드 매칭됐으나 상한), X 는 무매칭(cap 소비 안 함)
        assert {g.symbol: g.reason for g in gaps} == {"S2": "max_scenarios_cut", "X": "no_seed_match"}


# ── shadow book 수명주기 ───────────────────────────────────────────────────────


def _book(tmp_path, events):
    return UsShadowBook(tmp_path / "book.json", emit=events.append)


class TestShadowBook:
    def test_register_dedupes_symbol(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        assert book.register_scenarios([sc]) == 1
        assert book.register_scenarios([sc]) == 0          # 같은 심볼 재등록 skip
        assert len(book.pending) == 2                       # leg1 + leg2

    def test_touch_fill_opens_position_and_emits(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0].trigger_price
        r = book.on_quote("NVDA", leg1 - 0.01, now_iso=_NOW_ISO, trading_date=_DATE, excd="NAS")
        assert r.fills and "leg1" in r.fills[0]
        pos = book.positions["NVDA"]
        assert pos.qty == sc.plan.legs[0].qty and pos.avg_price == leg1  # limit 가격 체결
        types = [e.event_type for e in events]
        assert TradeEventType.ENTRY_SNAPSHOT in types and TradeEventType.FILL in types
        assert events[0].payload["market"] == "NASDAQ"

    def test_no_fill_above_limit(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", sc.plan.legs[0].trigger_price + 1.0,
                          now_iso=_NOW_ISO, trading_date=_DATE)
        assert not r.fills and not book.positions

    def test_leg2_fill_averages_down_by_plan(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1, leg2 = sc.plan.legs
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        # leg2 까지 관통 — 단 stop 위에서
        px = leg2.trigger_price
        assert px > sc.plan.plan_stop
        book.on_quote("NVDA", px, now_iso=_NOW_ISO, trading_date=_DATE)
        pos = book.positions["NVDA"]
        assert pos.qty == leg1.qty + leg2.qty
        expected_avg = (leg1.trigger_price * leg1.qty + leg2.trigger_price * leg2.qty) / pos.qty
        assert abs(pos.avg_price - expected_avg) < 1e-9

    def test_plan_invalidation_reaps_before_fill(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", sc.plan.plan_stop - 0.01,
                          now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.reaped and not book.pending and not book.positions  # 관통 = 사다리 전체 무효

    def test_stop_hit_closes_net_and_reaps_sibling_pending(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0]
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        stop_px = book.positions["NVDA"].stop
        # 다음 tick 에서 스톱 관통 관측(leg2 보다 아래) — 청산 + 잔여 pending reap
        r = book.on_quote("NVDA", stop_px, now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.exits and "stop" in r.exits[0]
        assert not book.positions and not book.pending
        closed = [e for e in events if e.event_type == TradeEventType.TRADE_CLOSED]
        assert len(closed) == 1
        assert closed[0].payload["exit_reason"] == ExitReason.PROTECTIVE_STOP_HIT.value
        expected_fill = stop_px * (1.0 - UsCostModel().slippage_bps / 10_000.0)
        expect_net = realized_net_usd(
            leg1.trigger_price, expected_fill, leg1.qty, UsCostModel()
        )
        assert abs(closed[0].payload["net_usd"] - expect_net) < 1e-9
        assert abs(book.realized_net_usd_total - expect_net) < 1e-9
        assert closed[0].payload["pnl"]["realized_net_pnl_krw"] == pytest.approx(expect_net)
        exit_fill = [e for e in events if e.event_type == TradeEventType.FILL][-1]
        assert exit_fill.payload["fill_model_revision"] == "us_last_touch_counterfactual.v2"
        assert exit_fill.payload["execution_condition"] == "STOP_MARKET_EXIT"

    def test_target_hit_fills_at_target_take_profit(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        r = book.on_quote("NVDA", sc.target + 5.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert r.exits and "target" in r.exits[0]
        closed = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert closed.payload["exit_reason"] == ExitReason.TAKE_PROFIT.value
        assert closed.payload["exit_avg_fill_price_krw"] == sc.target  # 지정가 보수 기록

    def test_time_stop_via_injected_sessions(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario(types=("GAP_FOLLOW",), capture=110.0)  # 갭업(anchor=prior_high)·time_stop=2
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        mid = (book.positions["NVDA"].stop + sc.target) / 2
        r = book.on_quote("NVDA", mid, now_iso=_NOW_ISO, trading_date="2026-07-16",
                          sessions_held_fn=lambda d0, d1: 3)
        assert r.exits and "time_stop" in r.exits[0]

    def test_raise_stop_only_up(self, tmp_path):
        book = _book(tmp_path, [])
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        s0 = book.positions["NVDA"].stop
        assert not book.raise_stop("NVDA", s0 - 1.0)       # 하향 = 거부(불변식)
        assert book.positions["NVDA"].stop == s0
        assert book.raise_stop("NVDA", s0 + 1.0)
        assert book.positions["NVDA"].stop == s0 + 1.0

    def test_reap_expired_pending_and_persist_roundtrip(self, tmp_path):
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.persist()
        book2 = UsShadowBook(tmp_path / "book.json", emit=events.append)
        assert len(book2.pending) == 2                      # 재기동 복구
        assert book2.reap_expired_pending("2026-07-14") == ["NVDA"]  # D-day 만료
        assert not book2.pending

    def test_garbage_price_is_noop(self, tmp_path):
        book = _book(tmp_path, [])
        sc = _scenario()
        book.register_scenarios([sc])
        r = book.on_quote("NVDA", float("nan"), now_iso=_NOW_ISO, trading_date=_DATE)
        assert not r.fills and not r.exits and len(book.pending) == 2

    def test_corrupt_book_fails_loud(self, tmp_path):
        (tmp_path / "book.json").write_text("{corrupt", encoding="utf-8")
        with pytest.raises(RuntimeError):
            UsShadowBook(tmp_path / "book.json")


# ── journal + KR 리더 round-trip (계약 실증 — mock 아님) ─────────────────────────


class TestJournalRoundTrip:
    def test_events_parse_back_via_kr_closed_trade_builder(self, tmp_path):
        from trade.learn.measurement.shadow_trade_summary import load_shadow_closed_trades

        journal = UsTradeJournalWriter(tmp_path, session_date=_DATE)
        book = UsShadowBook(tmp_path / "book.json", emit=journal.emit)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO,
                      trading_date=_DATE, excd="NAS")
        book.on_quote("NVDA", sc.target + 1.0, now_iso=_NOW_ISO, trading_date=_DATE)
        assert journal.path.name == f"trade_events-{_DATE}.jsonl"
        lines = [json.loads(x) for x in journal.path.read_text(encoding="utf-8").splitlines()]
        assert len(lines) == 4  # ENTRY_SNAPSHOT + entry/exit FILL + TRADE_CLOSED
        # KR-side 리더가 그대로 소비(us_trade 아닌 KR 프로세스 소관 — 경계 무관): CLOSED 1건 복원
        trades = load_shadow_closed_trades(tmp_path)
        assert len(trades) == 1
        t = trades[0]
        assert t.status.value == "CLOSED"
        assert t.entry.market.value == "NASDAQ"
        assert t.entry.strategy_id == "US-S02_52W_HIGH_PULLBACK"
        assert t.outcome is not None and t.outcome.pnl is not None
        assert t.outcome.pnl.realized_net_pnl_krw is not None
        assert t.outcome.excursions is not None

    def test_emit_idempotent(self, tmp_path):
        from trade.shared.contracts.trade_journal import TradeEvent

        journal = UsTradeJournalWriter(tmp_path, session_date=_DATE)
        ev = TradeEvent(event_id="e1", event_type=TradeEventType.FILL, trade_id="t1",
                        ts=_NOW_ISO, payload={})
        assert journal.emit(ev) is True
        assert journal.emit(ev) is False
        assert len(journal.path.read_text(encoding="utf-8").splitlines()) == 1


def test_market_from_excd_mapping():
    assert market_from_excd("NAS").value == "NASDAQ"
    assert market_from_excd("nys").value == "NYSE"
    assert market_from_excd("AMS").value == "AMEX"
    assert market_from_excd(None).value == "UNKNOWN"


# ── 러너 run_tick e2e (stub client·실제 캘린더·오프라인) ─────────────────────────


class TestRunTick:
    def _candidate_doc(self, trading_date: str) -> dict:
        return {
            "schema_version": "candidate.v1", "trading_date": trading_date,
            "market": "US", "scan_mode": "CLOSE",
            "created_at_utc": "2026-07-10T18:30:00+00:00",
            "expires_at": "2026-07-10T20:00:00-04:00",
            "data_quality": {"status": "OK", "provider": "kis_us", "stale_symbols": []},
            "candidates": [{
                "rank": 1, "symbol": "NVDA", "context_score": 88.0,
                "intraday_potential_score": 60.0, "swing_context_score": 90.0,
                "candidate_types": ["SWING_TREND"],
                "engine_family_scores": {}, "allowed_playbooks": [],
                "key_levels": {"prior_high": 102.0, "prior_low": 98.0},
                "activation_required": [], "risk_flags": [], "engine_votes": [],
                "capture_price": 100.0,
                "candidate_evidence": {
                    "schema_version": "candidate_evidence.v1",
                    "candidate_id": "us-run-1:NVDA",
                    "scan_run_id": "us-run-1",
                    "symbol": "NVDA",
                    "market": "US",
                    "selection_rank": 1,
                    "display_rank": 1,
                    "origin": "US_EOD_SCAN",
                    "pit_cutoff": "2026-07-10T18:30:00+00:00",
                    "feature_revision": "us_eod_reliability_v2",
                    "bar_revision": "us-eod-bar-1",
                    "missing_capabilities": [
                        "premarket_bars", "opening_price", "time_adjusted_volume",
                    ],
                    "rejects": [],
                },
            }],
        }

    def test_run_tick_registers_and_fills_in_regular_session(self, tmp_path):
        from datetime import UTC, datetime

        from trade.shared.contracts.candidate_schema import parse_candidate_file
        from trade.shared.us_calendar import UsTradingCalendar
        from trade.shared.utils.atomic_json import write_json
        from trade.shared.utils.env_loader import Settings

        from us_trade.infra.us_shadow_approval import (
            UsAnalysisIdentity,
            UsShadowApprovalIdentity,
            publish_us_shadow_approval,
        )
        from us_trade.infra.us_shadow_runner import run_tick

        # 금요일 2026-07-10 15:00 ET(19:00 UTC) = REGULAR — US trading_date 2026-07-10
        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        doc = self._candidate_doc("2026-07-10")
        write_json(obs / "US_CLOSE_2026-07-10.json", doc)

        class _QuoteStub:
            def query(self, *, tr_id, path, params):
                # 현재가: 시나리오 leg1(=capture-0.25*range=99.0) 아래 → touch fill
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": "98.90", "sign": "2", "diff": "0", "rate": "0",
                    "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({"US_DATA_OBSERVE_DIR": str(tmp_path / "observe")}, source="<test>")
        events = []
        book = UsShadowBook(tmp_path / "book.json", emit=events.append)
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        candidate = parse_candidate_file(doc).candidates[0]
        seed = match_seed(candidate.candidate_types)
        assert seed is not None
        publish_us_shadow_approval(
            [UsShadowApprovalIdentity.from_facts(
                candidate,
                seed,
                analysis,
                UsShadowSizing(),
                trading_date="2026-07-10",
                valid_until=doc["expires_at"],
            )],
            state_dir=tmp_path,
            generated_at=now,
            source_plan_id="test-us-llm-plan",
            source_model="us-test-llm",
            source_prompt_revision="us-desk.v1",
            source_fact_fingerprint="us-facts-1",
        )
        summary = run_tick(
            _QuoteStub(), UsTradingCalendar(), book, settings, now=now,
            analysis_identity_loader=lambda _root, _symbol: analysis,
        )
        assert summary["registered"] == 1
        assert summary["fills"] and book.positions["NVDA"].qty >= 1
        entry = next(e for e in events if e.event_type == TradeEventType.ENTRY_SNAPSHOT)
        llm = entry.payload["feature_snapshot"]["llm_selection"]
        assert llm["model"] == "us-test-llm"
        assert llm["fact_fingerprint"] == "us-facts-1"
        assert (tmp_path / "book.json").exists()  # persist 됨

    def test_run_tick_without_exact_us_approval_is_observation_only(self, tmp_path):
        from datetime import UTC, datetime

        from trade.shared.us_calendar import UsTradingCalendar
        from trade.shared.utils.atomic_json import write_json
        from trade.shared.utils.env_loader import Settings

        from us_trade.infra.us_shadow_approval import UsAnalysisIdentity
        from us_trade.infra.us_shadow_runner import run_tick

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        write_json(obs / "US_CLOSE_2026-07-10.json", self._candidate_doc("2026-07-10"))
        analysis = UsAnalysisIdentity(
            symbol="NVDA", revision="us-analysis-1", bar_revision="us-analysis-bars-1",
            pit_cutoff="2026-07-10T18:40:00+00:00",
        )
        settings = Settings({"US_DATA_OBSERVE_DIR": str(tmp_path / "observe")}, source="<test>")
        book = UsShadowBook(tmp_path / "book.json")
        summary = run_tick(
            object(), UsTradingCalendar(), book, settings, now=now,
            analysis_identity_loader=lambda _root, _symbol: analysis,
        )
        assert summary["registered"] == 0
        assert summary["approval_gaps"] == {"approval_manifest_missing": 1}
        assert not book.pending and not book.positions

    def test_run_tick_no_registration_for_stale_candidate_date(self, tmp_path):
        from datetime import UTC, datetime

        from trade.shared.us_calendar import UsTradingCalendar
        from trade.shared.utils.atomic_json import write_json
        from trade.shared.utils.env_loader import Settings

        from us_trade.infra.us_shadow_runner import run_tick

        now = datetime(2026, 7, 10, 19, 0, tzinfo=UTC)
        obs = tmp_path / "observe" / "candidates"
        obs.mkdir(parents=True)
        write_json(obs / "US_CLOSE_2026-07-09.json", self._candidate_doc("2026-07-09"))

        class _NeverCalled:
            def query(self, **kw):
                raise AssertionError("활성 심볼 없음 — 폴링이 일어나면 안 됨")

        settings = Settings({"US_DATA_OBSERVE_DIR": str(tmp_path / "observe")}, source="<test>")
        book = UsShadowBook(tmp_path / "book.json")
        summary = run_tick(_NeverCalled(), UsTradingCalendar(), book, settings, now=now)
        assert summary["registered"] == 0 and not book.pending  # 어제 후보로 오늘 계획 금지

    def test_unfilled_scenario_promotes_to_setup_watch_on_next_session(self, tmp_path):
        from datetime import UTC, datetime

        from trade.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from trade.shared.paths import watchlist_path
        from trade.shared.us_calendar import UsTradingCalendar
        from trade.shared.utils.env_loader import Settings
        from trade.strategy.watchlist import WatchlistCurationStore

        from us_trade.infra.us_shadow_runner import run_tick

        state = tmp_path / "state"
        book = UsShadowBook(state / "book.json")
        book.register_scenarios([_scenario()])

        class _NeverCalled:
            def query(self, **_kwargs):
                raise AssertionError("expired pending must be reaped before quote polling")

        settings = Settings({"US_DATA_OBSERVE_DIR": str(tmp_path / "observe")}, source="<test>")
        summary = run_tick(
            _NeverCalled(),
            UsTradingCalendar(),
            book,
            settings,
            now=datetime(2026, 7, 14, 19, 0, tzinfo=UTC),
        )

        record = WatchlistCurationStore(watchlist_path(state)).load()["NVDA"]
        assert summary["watchlist"]["promoted"] == 1
        assert record.registration_source == "auto"
        assert record.registration_reason == "scenario_unfilled:US-S02_52W_HIGH_PULLBACK"
        assert record.classification is None
        assert record.action_state == WATCHLIST_ACTION_SETUP_WAIT

    def test_plan_invalidation_removes_only_auto_setup_watch(self, tmp_path):
        from datetime import UTC, datetime

        from trade.shared.contracts.watchlist import WATCHLIST_ACTION_SETUP_WAIT
        from trade.shared.paths import watchlist_path
        from trade.shared.us_calendar import UsTradingCalendar
        from trade.shared.utils.env_loader import Settings
        from trade.strategy.watchlist import (
            WatchlistCurationStore,
            add_registration,
        )

        from us_trade.infra.us_shadow_runner import run_tick

        state = tmp_path / "state"
        store = WatchlistCurationStore(watchlist_path(state))
        store.save(add_registration(
            {},
            "NVDA",
            "auto",
            "scenario_unfilled:US-S02_52W_HIGH_PULLBACK",
            on_date=_DATE,
            action_state=WATCHLIST_ACTION_SETUP_WAIT,
        ))
        book = UsShadowBook(state / "book.json")
        scenario = _scenario()
        book.register_scenarios([scenario])

        class _QuoteBelowStop:
            def query(self, *, tr_id, path, params):
                return {"rt_cd": "0", "output": {
                    "rsym": "DNASNVDA", "zdiv": "4", "base": "100", "pvol": "1",
                    "last": str(scenario.plan.plan_stop - 0.1), "sign": "5", "diff": "0",
                    "rate": "0", "tvol": "1", "tamt": "1", "ordy": "",
                }}

        settings = Settings({"US_DATA_OBSERVE_DIR": str(tmp_path / "observe")}, source="<test>")
        summary = run_tick(
            _QuoteBelowStop(),
            UsTradingCalendar(),
            book,
            settings,
            now=datetime(2026, 7, 13, 19, 0, tzinfo=UTC),
        )

        record = store.load()["NVDA"]
        assert summary["watchlist"]["removed"] == 1
        assert record.active is False
        assert record.removal_reason == "scenario_invalidated:plan_stop"

    def test_plan_invalidation_exposes_typed_symbol_independent_of_log_text(self, tmp_path):
        scenario = _scenario()
        book = UsShadowBook(tmp_path / "book.json")
        book.register_scenarios([scenario])

        report = book.on_quote(
            "NVDA",
            scenario.plan.plan_stop - 0.1,
            now_iso="2026-07-13T19:00:00+00:00",
            trading_date=_DATE,
            fills_enabled=True,
        )

        assert report.invalidated_symbols == {"NVDA"}
        assert report.reaped, "human-readable audit text must remain available"

    def test_plan_invalidation_does_not_remove_manual_core_thesis(self, tmp_path):
        from trade.shared.contracts.watchlist import (
            WATCHLIST_ACTION_MONITOR,
            WATCHLIST_ACTION_SETUP_WAIT,
            WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
        )
        from trade.shared.paths import watchlist_path
        from trade.strategy.watchlist import WatchlistCurationStore, add_registration

        from us_trade.infra.us_shadow_runner import _curate_scenario_watchlist

        state = tmp_path / "state"
        store = WatchlistCurationStore(watchlist_path(state))
        store.save(add_registration(
            {},
            "NVDA",
            "manual",
            "analysis:durable_core_thesis",
            on_date=_DATE,
            classification=WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
            action_state=WATCHLIST_ACTION_SETUP_WAIT,
        ))
        book = UsShadowBook(state / "book.json")

        result = _curate_scenario_watchlist(
            book,
            expired_unfilled=[],
            invalidated_symbols={"NVDA"},
            trading_date=_DATE,
        )

        record = store.load()["NVDA"]
        assert result["removed"] == 0
        assert record.active is True
        assert record.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION
        assert record.action_state == WATCHLIST_ACTION_MONITOR


# ── 검수 보완 pin (quant S2 · strategy F1/F4/F5) ────────────────────────────────


class TestReviewFixes:
    def test_off_session_blocks_fills_but_not_exits(self, tmp_path):
        # quant S2: fills_enabled=False = 진입 체결 차단 · 청산 평가는 계속
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        leg1 = sc.plan.legs[0]
        # 시간외 관측가가 limit 아래여도 체결 금지
        r = book.on_quote("NVDA", leg1.trigger_price - 0.5, now_iso=_NOW_ISO,
                          trading_date=_DATE, fills_enabled=False)
        assert not r.fills and not book.positions
        # 정규장 체결 후 → 시간외에도 stop 청산은 평가
        book.on_quote("NVDA", leg1.trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        r2 = book.on_quote("NVDA", book.positions["NVDA"].stop - 0.5, now_iso=_NOW_ISO,
                           trading_date=_DATE, fills_enabled=False)
        assert r2.exits and not book.positions

    def test_portfolio_governor_caps_registration(self, tmp_path):
        # strategy F1: gross/at-risk cap — 등록이 cap 에서 멈춘다(plan 간 합산 거버너)
        book = _book(tmp_path, [])
        scs = [_scenario(symbol=f"S{i}") for i in range(5)]
        one_risk = sum(
            leg.qty * (leg.trigger_price - scs[0].plan.plan_stop) for leg in scs[0].plan.legs
        )
        added = book.register_scenarios(scs, max_aggregate_risk_usd=one_risk * 2.5)
        assert added == 2  # 3번째부터 리스크 cap 초과 = skip
        book2 = UsShadowBook(tmp_path / "b2.json")
        one_notional = sum(leg.qty * leg.trigger_price for leg in scs[0].plan.legs)
        added2 = book2.register_scenarios(scs, max_gross_notional_usd=one_notional * 1.5)
        assert added2 == 1

    def test_stale_position_force_closed_with_tag(self, tmp_path):
        # strategy F4: N 세션 무시세 → 마지막 실측가 강제청산(생존편향 sink 차단)
        events = []
        book = _book(tmp_path, events)
        sc = _scenario()
        book.register_scenarios([sc])
        book.on_quote("NVDA", sc.plan.legs[0].trigger_price, now_iso=_NOW_ISO, trading_date=_DATE)
        closed = book.force_close_stale(
            current_trading_date="2026-07-20",
            sessions_since_fn=lambda d0, d1: 4,
            max_stale_sessions=3,
            now_iso=_NOW_ISO,
        )
        assert closed == ["NVDA"] and not book.positions
        ev = next(e for e in events if e.event_type == TradeEventType.TRADE_CLOSED)
        assert ev.payload["exit_reason"] == ExitReason.DATA_STALE_FORCED_EXIT.value

    def test_gap_seed_anchor_binds_thesis(self):
        # strategy F5: S01 stop anchor = prior_high — 얕은 갭은 시나리오 자체가 미성립
        seed = match_seed(["GAP_FOLLOW"], shadow_eligible_only=False)
        assert seed is not None
        assert seed.stop_anchor == "prior_high"
        shallow = build_us_scenario(
            _item(types=("GAP_FOLLOW",), capture=102.5, hi=102.0, lo=98.0),
            seed=seed, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
        )
        assert isinstance(shallow, UsScenarioGap) and shallow.reason == "geometry_invalid"
        real_gap = build_us_scenario(
            _item(types=("GAP_FOLLOW",), capture=110.0, hi=102.0, lo=98.0),
            seed=seed, sizing=_sizing(), trading_date=_DATE, now_iso=_NOW_ISO,
        )
        assert isinstance(real_gap, UsScenario)
        # 무효화 센서 = 전일 고가(갭 하단) 기준 — prior_low 가 아니라 그 위
        assert real_gap.plan.plan_stop > 98.0
