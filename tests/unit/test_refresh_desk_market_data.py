import importlib
import json
from datetime import UTC, datetime, timedelta
from types import SimpleNamespace

import pytest

from stockbot.shared.utils.env_loader import Settings


def _subject():
    try:
        return importlib.import_module("stockbot.analysis.refresh_desk_market_data")
    except ModuleNotFoundError:
        pytest.fail("공통 데스크 시장 데이터 refresh 모듈이 아직 없다")


def _stub_new_axes(monkeypatch, subject) -> None:
    monkeypatch.setattr(
        subject,
        "refresh_macro_predictions",
        lambda *_a, **_k: {"status": "DISABLED", "row_count": 0},
    )
    monkeypatch.setattr(
        subject, "refresh_macro_reactions", lambda *_a, **_k: {"status": "OK", "row_count": 0}
    )
    monkeypatch.setattr(subject, "refresh_kr_market_news", lambda *_a, **_k: None)
    monkeypatch.setattr(
        subject, "refresh_vix_term_structure",
        lambda *_a, **_k: {"status": "OK", "row_count": 8},
    )
    monkeypatch.setattr(subject, "refresh_watchlist_news", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_public_figures", lambda *_a, **_k: None)
    monkeypatch.setattr(
        subject, "refresh_public_figure_reactions", lambda *_a, **_k: None
    )
    monkeypatch.setattr(subject, "refresh_open_gap_forecast", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_linked_ideas", lambda *_a, **_k: None)
    # STR-9 보유 이벤트 캘린더 — 실제 축은 KIS 상태 provider 조립을 시도하므로 여기서도 대체한다.
    monkeypatch.setattr(
        subject, "refresh_holding_events", lambda *_a, **_k: {"status": "OK", "row_count": 0}
    )


def _stub_every_axis(monkeypatch, subject) -> None:
    """네트워크 축 전부를 무해한 성공으로 대체한다(축별 정직성 자체를 보는 테스트용)."""
    _stub_new_axes(monkeypatch, subject)
    monkeypatch.setattr(
        subject, "refresh_official_macro", lambda *_a, **_k: {"status": "OK", "rows": []}
    )
    monkeypatch.setattr(subject, "refresh_us_market_brief", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_kr_earnings_calendar", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_stock_ownership", lambda *_a, **_k: None)


def test_refresh_market_data_calls_all_shared_inputs_with_one_cutoff(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 6, 0, 10, tzinfo=UTC)
    settings = Settings(
        {"FINNHUB_API_KEY": "fin", "FRED_API_KEY": "fred", "DART_API_KEY": "dart"},
        "test",
    )
    calls: list[tuple] = []
    _stub_new_axes(monkeypatch, subject)

    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_args, **_kwargs: {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(
        subject,
        "refresh_stock_ownership",
        lambda *_args, **_kwargs: None,
    )

    monkeypatch.setattr(
        subject, "refresh_us_market_brief",
        lambda key, state_dir, **kwargs: calls.append(
            ("us", key, state_dir, kwargs["fred_api_key"], kwargs["now"])
        ),
    )
    monkeypatch.setattr(
        subject, "refresh_kr_earnings_calendar",
        lambda key, symbols, state_dir, **kwargs: calls.append(
            ("kr", key, tuple(symbols), state_dir, kwargs["now"])
        ),
    )
    context_calls: list[datetime] = []

    receipt = subject.refresh_desk_market_data(
        settings,
        state_dir=tmp_path,
        earnings_symbols=["005930", "000660", "005930"],
        now=now,
        market_context_refresh=lambda cutoff: context_calls.append(cutoff),
    )

    assert calls == [
        ("us", "fin", tmp_path, "fred", now),
        ("kr", "dart", ("005930", "000660"), tmp_path, now),
    ]
    assert context_calls == [now]
    assert receipt.attempted == (
        "official_macro", "vix_term_structure", "macro_predictions", "macro_reactions",
        "us_market_brief",
        "kr_market_news", "watchlist_news",
        "kr_earnings", "holding_events", "kr_macro_calendar", "kr_market_context",
        "stock_ownership",
        "public_figures", "public_figure_reactions", "open_gap_forecast", "linked_ideas",
    )


def test_the_runners_holdings_are_read_once_and_head_both_kr_targets(monkeypatch, tmp_path) -> None:
    """STR-9: the held KR symbols (Rust runner, read-only) are the holding_events targets and the
    head of the earnings batch; read once per call, never from the legacy ledger."""
    from stockbot.analysis.holding_events import HeldTargets

    subject = _subject()
    now = datetime(2026, 10, 5, 0, 10, tzinfo=UTC)
    _stub_every_axis(monkeypatch, subject)
    deployments = ((tmp_path / "rt", (tmp_path / "shadow_config.json",)),)
    reads: list[tuple] = []
    held = HeldTargets("OK", ("035720",))

    def read(given):
        reads.append(tuple(given))
        return held

    seen: dict[str, object] = {}
    monkeypatch.setattr(subject, "read_held_kr_symbols", read)
    monkeypatch.setattr(
        subject, "refresh_kr_earnings_calendar",
        lambda key, symbols, state_dir, **kwargs: seen.setdefault("earnings", tuple(symbols)),
    )
    monkeypatch.setattr(
        subject, "refresh_holding_events",
        lambda settings, root, **kwargs: seen.setdefault("targets", kwargs["targets"])
        and {"status": "OK", "row_count": 1},
    )
    receipt = subject.refresh_desk_market_data(
        Settings({"DART_API_KEY": "dart"}, "test"),
        state_dir=tmp_path,
        earnings_symbols=["005930", "035720"],
        now=now,
        market_context_refresh=lambda _cutoff: None,
        runtime_deployments=deployments,
    )
    assert "holding_events" not in receipt.failures
    assert reads == [deployments]
    assert seen["earnings"] == ("035720", "005930")
    assert seen["targets"] is held


def test_startup_selection_forces_only_requested_sources_inside_normal_cadence(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 26, tzinfo=UTC)
    calls: list[str] = []
    _stub_every_axis(monkeypatch, subject)
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: calls.append("official_macro") or {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(
        subject,
        "refresh_us_market_brief",
        lambda *_a, **_k: calls.append("us_market_brief"),
    )
    kwargs = {
        "state_dir": tmp_path,
        "earnings_symbols": [],
        "market_context_refresh": lambda _now: None,
        "only_sources": ("official_macro", "us_market_brief"),
        "force_sources": ("official_macro", "us_market_brief"),
    }

    first = subject.refresh_desk_market_data(
        Settings({}, "test"), now=now, **kwargs
    )
    second = subject.refresh_desk_market_data(
        Settings({}, "test"), now=now + timedelta(seconds=1), **kwargs
    )

    assert first.attempted == second.attempted == ("official_macro", "us_market_brief")
    assert calls == ["official_macro", "us_market_brief"] * 2


def test_refresh_market_data_isolates_one_axis_failure(monkeypatch, tmp_path) -> None:
    subject = _subject()
    _stub_new_axes(monkeypatch, subject)
    settings = Settings({}, "test")
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_args, **_kwargs: {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(subject, "refresh_stock_ownership", lambda *_args, **_kwargs: None)
    monkeypatch.setattr(
        subject, "refresh_us_market_brief",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(RuntimeError("US failed")),
    )
    called: list[str] = []
    monkeypatch.setattr(
        subject, "refresh_kr_earnings_calendar",
        lambda *_args, **_kwargs: called.append("kr"),
    )

    receipt = subject.refresh_desk_market_data(
        settings, state_dir=tmp_path, earnings_symbols=[],
    )

    assert called == ["kr"]
    assert receipt.failures == {"us_market_brief": "RuntimeError: US failed"}


def test_new_public_axes_are_isolated_and_health_snapshot_is_redacted(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    _stub_new_axes(monkeypatch, subject)
    settings = Settings({"BEA_API_KEY": "do-not-export"}, "test")
    monkeypatch.setattr(subject, "refresh_us_market_brief", lambda *_a, **_k: None)
    monkeypatch.setattr(subject, "refresh_kr_earnings_calendar", lambda *_a, **_k: None)
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: (_ for _ in ()).throw(RuntimeError("bearer top-secret")),
    )
    called: list[str] = []
    monkeypatch.setattr(subject, "refresh_stock_ownership", lambda *_a, **_k: called.append("ownership"))

    receipt = subject.refresh_desk_market_data(
        settings,
        state_dir=tmp_path,
        earnings_symbols=["005930"],
        now=datetime(2026, 8, 21, tzinfo=UTC),
        market_context_refresh=lambda _cutoff: None,
    )

    assert called == ["ownership"]
    assert receipt.attempted == (
        "official_macro", "vix_term_structure", "macro_predictions", "macro_reactions",
        "us_market_brief",
        "kr_market_news", "watchlist_news",
        "kr_earnings", "holding_events", "kr_macro_calendar", "kr_market_context",
        "stock_ownership",
        "public_figures", "public_figure_reactions", "open_gap_forecast", "linked_ideas",
    )
    health = json.loads((tmp_path / "desk_source_health.json").read_text(encoding="utf-8"))
    encoded = json.dumps(health)
    assert "top-secret" not in encoded
    assert "do-not-export" not in encoded
    assert health["sources"]["official_macro"]["status"] == "ERROR"
    assert health["sources"]["official_macro"]["last_success_at"] is None


def test_macro_predictions_are_fail_closed_before_registry_or_fetch(monkeypatch, tmp_path) -> None:
    subject = _subject()
    calls: list[str] = []
    monkeypatch.setattr(
        subject,
        "collect_polymarket_macro_probabilities",
        lambda *_a, **_k: calls.append("fetch") or pytest.fail("must not fetch"),
    )

    disabled = subject.refresh_macro_predictions(
        Settings({}, "test"), tmp_path, now=datetime(2026, 8, 27, tzinfo=UTC)
    )
    unlicensed = subject.refresh_macro_predictions(
        Settings({"POLYMARKET_MACRO_ENABLED": "true"}, "test"),
        tmp_path,
        now=datetime(2026, 8, 27, tzinfo=UTC),
    )

    assert disabled == {"status": "DISABLED_BY_CONFIG", "row_count": 0}
    assert unlicensed == {
        "status": "DISABLED_LICENSE_NOT_ACKNOWLEDGED",
        "row_count": 0,
    }
    assert calls == []


def test_macro_predictions_fold_only_exact_upcoming_registry_mappings(
    monkeypatch, tmp_path,
) -> None:
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    subject = _subject()
    now = datetime(2026, 8, 27, tzinfo=UTC)
    event_id = "US:BLS:CPI:2026-09-11"
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    store.capture([{
        "event_id": event_id,
        "kind": "CPI",
        "scheduled_at_utc": "2026-09-11T12:30:00Z",
        "actual": None,
    }], [{
        "event_id": event_id,
        "captured_at_utc": "2026-08-27T00:00:00Z",
        "source_type": "FACT",
        "raw_sha256": "a" * 64,
    }])
    registry_dir = tmp_path / "config"
    registry_dir.mkdir()
    mapping = {
        "mapping_id": "CPI-SEP-YES",
        "macro_event_id": event_id,
        "condition_id": "0x" + "a" * 64,
        "exchange": "NEG_RISK_CTF",
        "outcome_token_id": "123",
        "market_slug": "will-cpi-be-above-3-in-september-2026",
        "expected_question": "Will CPI be above 3% in September 2026?",
        "outcome_label": "Yes",
        "market_closes_at_utc": "2026-09-11T12:30:00Z",
    }
    unmatched = {
        **mapping,
        "mapping_id": "OLD",
        "macro_event_id": "US:BLS:CPI:2025-01-01",
        "condition_id": "0x" + "b" * 64,
        "outcome_token_id": "124",
        "market_slug": "will-cpi-be-above-3-in-january-2025",
        "expected_question": "Will CPI be above 3% in January 2025?",
        "market_closes_at_utc": "2025-01-01T12:30:00Z",
    }
    (registry_dir / "polymarket_macro_markets.json").write_text(
        json.dumps({"schema": "polymarket_macro_markets.v2", "markets": [mapping, unmatched]}),
        encoding="utf-8",
    )
    monkeypatch.setattr(subject, "_PROJECT_ROOT", tmp_path)
    handed: list[tuple] = []

    def fake_collect(mappings, *, now, config, checkpoint):
        handed.append((mappings, now, config.license_acknowledged, checkpoint))
        market = {
            "provider": "POLYMARKET",
            "provider_route": "POLYGON_ONCHAIN",
            "mapping_id": "CPI-SEP-YES",
            "market_id": None,
            "condition_id": mapping["condition_id"],
            "outcome_token_id": "123",
            "market_slug": mapping["market_slug"],
            "question": mapping["expected_question"],
            "outcome_label": "Yes",
            "probability": 0.63,
            "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
            "observed_at_utc": "2026-08-27T00:00:00Z",
            "provider_updated_at_utc": None,
            "market_closes_at_utc": "2026-09-11T12:30:00Z",
            "volume_usd": None,
            "liquidity_usd": None,
            "source_url": f"https://polymarket.com/event/{mapping['market_slug']}",
            "evidence_url": "https://polygonscan.com/tx/0x" + "c" * 64 + "#eventlog",
            "mapping_basis": "EXACT_ONCHAIN_TOKEN_REGISTRY",
            "identity_verification": "FINALIZED_TRANSACTION_CONDITION_AND_TOKEN_ID",
            "decision_use": "CONTEXT_ONLY",
        }
        return SimpleNamespace(
            rows=({
                "event_id": event_id,
                "prediction_markets": [market],
                "prediction_market_captured_at_utc": "2026-08-27T00:00:00Z",
            },),
            receipts=({
                "event_id": event_id,
                "captured_at_utc": "2026-08-27T00:00:00Z",
                "source_type": "PREDICTION_MARKET",
                "raw_sha256": "b" * 64,
            },),
            errors=(),
            checkpoint={
                "schema": "polymarket_onchain_cursor.v1",
                "chain_id": 137,
                "registry_sha256": "c" * 64,
                "last_scanned_finalized_block": 92750000,
                "latest_by_mapping": {},
            },
            finalized_block=92750000,
            scanned_through_block=92750000,
            has_more=False,
        )

    monkeypatch.setattr(subject, "collect_polymarket_macro_probabilities", fake_collect)
    result = subject.refresh_macro_predictions(
        Settings({
            "POLYMARKET_MACRO_ENABLED": "true",
            "POLYMARKET_DATA_LICENSE_ACK": subject.POLYMARKET_LICENSE_ACK,
        }, "test"),
        tmp_path,
        now=now,
    )

    assert result == {
        "status": "OK",
        "row_count": 1,
        "event_count": 1,
        "configured_count": 2,
        "unmatched_mapping_count": 1,
        "mapping_error_count": 0,
        "finalized_block": 92750000,
        "scanned_through_block": 92750000,
        "has_more": False,
        "probability_basis": "LAST_CONFIRMED_ONCHAIN_FILL",
    }
    assert handed[0][0] == (mapping,)
    assert handed[0][1] == now and handed[0][2] is True and handed[0][3] is None
    cursor = json.loads((tmp_path / "polymarket_onchain_cursor.json").read_text())
    assert cursor["last_scanned_finalized_block"] == 92750000
    folded = store.latest(now.isoformat(), "2026-09-12T00:00:00+00:00")[0]
    assert folded["prediction_markets"][0]["probability"] == 0.63


def test_macro_reactions_axis_folds_observations_into_the_pit_store(
    monkeypatch, tmp_path,
) -> None:
    """수집기→저장소 관통 + 선택 규율: 최신 발표 우선 · 이미 캡처된 이벤트 재선택 금지."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    subject = _subject()
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    captured = "2026-08-14T00:00:00Z"
    store.capture(
        [
            {"event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI",
             "scheduled_at_utc": "2026-08-12T12:30:00Z",
             "released_at_utc": "2026-08-12T12:30:00Z", "actual": 0.1},
            {"event_id": "US:BLS:PPI:2026-08-13", "kind": "PPI",
             "scheduled_at_utc": "2026-08-13T12:30:00Z",
             "released_at_utc": "2026-08-13T12:30:00Z", "actual": -0.0},
        ],
        [
            {"event_id": "US:BLS:CPI:2026-08-12", "captured_at_utc": captured,
             "source_type": "FACT", "raw_sha256": "a" * 64},
            {"event_id": "US:BLS:PPI:2026-08-13", "captured_at_utc": captured,
             "source_type": "FACT", "raw_sha256": "b" * 64},
        ],
    )
    seen: list[list[str]] = []

    def fake_collect(pending, now, config):
        seen.append([event["event_id"] for event in pending])
        return (
            [{"event_id": pending[0]["event_id"], "reactions": {"NQ": 0.5},
              "reaction_quality": "T30M_OBSERVED",
              "reaction_captured_at_utc": "2026-08-14T01:00:00Z"}],
            [{"event_id": pending[0]["event_id"],
              "captured_at_utc": "2026-08-14T01:00:00Z",
              "source_type": "DERIVED", "raw_sha256": "c" * 64}],
        )

    monkeypatch.setattr(subject, "collect_macro_reactions", fake_collect)
    now = datetime(2026, 8, 14, 2, 0, tzinfo=UTC)

    first = subject.refresh_macro_reactions(Settings({}, "test"), tmp_path, now=now)
    second = subject.refresh_macro_reactions(Settings({}, "test"), tmp_path, now=now)

    # 최신 발표(PPI 08-13)가 먼저 온다(head-of-line 완화) — 그 이벤트가 캡처된다.
    assert seen[0][0] == "US:BLS:PPI:2026-08-13"
    assert first["status"] == "OK" and first["row_count"] == 1
    folded = {row["event_id"]: row for row in store.latest(None, None)}
    assert folded["US:BLS:PPI:2026-08-13"]["reactions"] == {"NQ": 0.5}
    assert folded["US:BLS:PPI:2026-08-13"]["reaction_quality"] == "T30M_OBSERVED"
    # 두 번째 사이클은 캡처된 이벤트를 다시 선택하지 않는다.
    assert seen[1] == ["US:BLS:CPI:2026-08-12"]
    assert second["row_count"] == 1


def test_macro_reactions_transient_failures_terminate_with_a_reason_after_the_cap(
    monkeypatch, tmp_path,
) -> None:
    """감사 A10 — 영원 재시도 금지·조용한 포기 금지: 24시간 상한 초과는 사유를 단 종결."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    subject = _subject()
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    store.capture(
        [{"event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI",
          "scheduled_at_utc": "2026-08-12T12:30:00Z",
          "released_at_utc": "2026-08-12T12:30:00Z", "actual": 0.1}],
        [{"event_id": "US:BLS:CPI:2026-08-12", "captured_at_utc": "2026-08-14T00:00:00Z",
          "source_type": "FACT", "raw_sha256": "a" * 64}],
    )
    (tmp_path / "macro_reaction_attempts.json").write_text(
        json.dumps({"US:BLS:CPI:2026-08-12": subject._MACRO_REACTION_MAX_TRANSIENT_ATTEMPTS - 1}),
        encoding="utf-8",
    )
    monkeypatch.setattr(
        subject, "collect_macro_reactions",
        lambda pending, now, config: ([], [{
            "captured_at_utc": "2026-08-14T02:00:00Z", "source": "MACRO_REACTION",
            "status": "ERROR", "event_id_skipped": "US:BLS:CPI:2026-08-12",
            "error_type": "ALL_AXES_EMPTY_PAYLOAD",
        }]),
    )

    result = subject.refresh_macro_reactions(
        Settings({}, "test"), tmp_path, now=datetime(2026, 8, 14, 2, 0, tzinfo=UTC)
    )

    assert result["terminal_count"] == 1
    folded = {row["event_id"]: row for row in store.latest(None, None)}
    row = folded["US:BLS:CPI:2026-08-12"]
    assert row["reaction_quality"] == "UNAVAILABLE_SOURCE"
    assert "약 24시간" in row["reaction_gaps"]["ALL"]
    ledger = json.loads((tmp_path / "macro_reaction_attempts.json").read_text(encoding="utf-8"))
    assert ledger == {}
    # 종결된 이벤트는 다음 사이클에서 재선택되지 않는다.
    second = subject.refresh_macro_reactions(
        Settings({}, "test"), tmp_path, now=datetime(2026, 8, 14, 3, 0, tzinfo=UTC)
    )
    assert second["row_count"] == 0 and second.get("terminal_count", 0) == 0


def test_two_coordinators_do_not_duplicate_source_refreshes(monkeypatch, tmp_path) -> None:
    subject = _subject()
    now = datetime(2026, 8, 21, tzinfo=UTC)
    calls: list[str] = []
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: calls.append("official") or {"status": "OK", "rows": []},
    )
    monkeypatch.setattr(
        subject,
        "refresh_us_market_brief",
        lambda *_a, **_k: calls.append("us"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_kr_market_news",
        lambda *_a, **_k: calls.append("news"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_watchlist_news",
        lambda *_a, **_k: calls.append("watch_news"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_kr_earnings_calendar",
        lambda *_a, **_k: calls.append("earnings"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_stock_ownership",
        lambda *_a, **_k: calls.append("ownership"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_public_figures",
        lambda *_a, **_k: calls.append("people"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_open_gap_forecast",
        lambda *_a, **_k: calls.append("forecast"),
    )
    monkeypatch.setattr(
        subject,
        "refresh_linked_ideas",
        lambda *_a, **_k: calls.append("links"),
    )

    kwargs = {
        "state_dir": tmp_path,
        "earnings_symbols": [],
        "now": now,
        "market_context_refresh": lambda _cutoff: calls.append("context"),
    }
    settings = Settings({"DATA_OBSERVE_DIR": str(tmp_path / "observe")}, "test")
    first = subject.refresh_desk_market_data(settings, **kwargs)
    second = subject.refresh_desk_market_data(settings, **kwargs)

    assert first.attempted == (
        "official_macro", "vix_term_structure", "macro_predictions", "macro_reactions",
        "us_market_brief",
        "kr_market_news", "watchlist_news",
        "kr_earnings", "holding_events", "kr_macro_calendar", "kr_market_context",
        "stock_ownership",
        "public_figures", "public_figure_reactions", "open_gap_forecast", "linked_ideas",
    )
    assert second.attempted == ()
    assert calls == [
        "official", "us", "news", "watch_news", "earnings", "context", "ownership", "people",
        "forecast", "links",
    ]


def test_failed_macro_collection_is_handed_down_as_none_not_empty_calendar(
    monkeypatch, tmp_path,
) -> None:
    """수집 실패는 '확인된 빈 일정'이 아니다 — 브리핑 캐시를 비우지 않도록 None 을 넘긴다."""
    subject = _subject()
    _stub_every_axis(monkeypatch, subject)
    monkeypatch.setattr(
        subject,
        "refresh_official_macro",
        lambda *_a, **_k: (_ for _ in ()).throw(RuntimeError("bls down")),
    )
    handed: list = []
    monkeypatch.setattr(
        subject,
        "refresh_us_market_brief",
        lambda *_a, **kwargs: handed.append(kwargs["official_macro_rows"]),
    )

    subject.refresh_desk_market_data(
        Settings({}, "test"),
        state_dir=tmp_path,
        earnings_symbols=[],
        now=datetime(2026, 8, 21, tzinfo=UTC),
        market_context_refresh=lambda _cutoff: None,
    )

    assert handed == [None]


def test_macro_rows_for_brief_separates_unknown_from_verified_empty(tmp_path) -> None:
    subject = _subject()
    stored = [{"event_id": "US:BLS:CPI:2026-08-12", "kind": "CPI"}]

    # 소스가 답했지만 전량 드롭(PARTIAL) → 저장소 승계, 저장소도 비면 미제공(None).
    assert subject._brief_macro_rows({"status": "PARTIAL", "rows": []}, tmp_path) is None
    # 정상 회차의 빈 일정은 확인된 사실이므로 [] 그대로 내려간다.
    assert subject._brief_macro_rows({"status": "OK", "rows": []}, tmp_path) == []
    assert subject._brief_macro_rows({"status": "OK", "rows": stored}, tmp_path) == stored
    assert subject._brief_macro_rows(None, tmp_path) is None


def _macro_config(monkeypatch, subject, settings: Settings, state_dir):
    """``refresh_official_macro`` 가 provider 에 실제로 넘긴 ``MacroSourceConfig`` 를 잡아낸다.

    ``state_dir`` 은 반드시 tmp_path 다 — PIT 원장(sqlite)이 저장소 루트에 생기면 안 된다.
    """
    seen: list = []

    def _collect(now, config):
        seen.append(config)
        return [], []

    monkeypatch.setattr(subject, "collect_macro_releases", _collect)
    subject.refresh_official_macro(
        settings, state_dir, now=datetime(2026, 9, 6, tzinfo=UTC)
    )
    assert len(seen) == 1
    return seen[0]


def test_official_macro_turns_on_bea_release_times_and_multi_currency(
    monkeypatch, tmp_path,
) -> None:
    """W11-A: BEA 발표 시각 ON(owner 승인 · 보수화) + 보조 캘린더 다통화 보존.

    BEA 행은 ``quality=OFFICIAL_SCHEDULE`` 이라 ``read_us_event_soon`` 이 GDP/PCE 날을 이벤트일로
    판정한다 = US 신규 진입 보류·KR 피라미딩 ADD 거부(보수 방향의 **거래 동작 변경**).
    """
    subject = _subject()
    monkeypatch.setattr(subject.MacroReleaseStore, "capture", lambda self, rows, receipts: None)

    config = _macro_config(monkeypatch, subject, Settings({}, "test"), tmp_path)
    assert config.include_bea_schedule is True
    assert {"EUR", "JPY", "CNY", "KRW"} <= set(config.supplemental_countries)
    assert {"US", "USD"} <= set(config.supplemental_countries)

    # 비상 스위치: env 로 되돌릴 수 있다(플래그가 실제로 읽히는지 = 뮤테이션 확인).
    off = _macro_config(
        monkeypatch, subject,
        Settings({"PUBLIC_MACRO_BEA_SCHEDULE_ENABLED": "false"}, "test"),
        tmp_path,
    )
    assert off.include_bea_schedule is False


def test_brief_rows_drop_foreign_calendar_before_the_us_event_gate(tmp_path) -> None:
    """원장은 다통화를 보존하지만 미장 브리핑 캘린더는 US 축만 받는다(같은 커밋의 짝 가드).

    필터가 없으면 유로존·일본 행이 국가 표기 없이 미장 캘린더 카드에 섞인다.
    """
    subject = _subject()
    rows = [
        {"event_id": "US:BLS:CPI:2026-09-10", "kind": "CPI", "country": "US"},
        {"event_id": "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-09-11",
         "kind": "PPI", "country": "USD"},
        {"event_id": "EUR:FAIRECONOMY_WEEKLY_EXPORT:GERMAN_PRELIM_CPI_M_M:2026-09-11",
         "kind": "GERMAN_PRELIM_CPI_M_M", "country": "EUR"},
        {"event_id": "JPY:FAIRECONOMY_WEEKLY_EXPORT:BOJ:2026-09-12",
         "kind": "BOJ_POLICY_RATE", "country": "JPY"},
        # country 키가 없는 구 행(US 축 생산자)은 계속 US 로 본다 — 게이트가 조용히 꺼지지 않는다.
        {"event_id": "US:POLYMARKET:CPI:2026-09-10", "kind": "CPI"},
    ]

    kept = subject._brief_macro_rows({"status": "OK", "rows": rows}, tmp_path)

    assert [row["event_id"] for row in kept] == [
        "US:BLS:CPI:2026-09-10",
        "USD:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-09-11",
        "US:POLYMARKET:CPI:2026-09-10",
    ]
    # 원본 dict 그대로 내려간다(투영 계약 무변경 — country 키를 새로 붙이지 않는다).
    assert kept[2] is rows[4]


def test_redacted_error_masks_every_credential_query_parameter() -> None:
    """httpx 예외 메시지는 요청 URL 을 그대로 싣는다 — 쿼리 파라미터 이름 전부를 덮어야 한다."""
    subject = _subject()
    messages = {
        "crtfc_key": "https://opendart.fss.or.kr/api/list.json?crtfc_key=REALKEY123&bgn_de=20260801",
        "serviceKey": "https://apis.data.go.kr/x?serviceKey=REALKEY123",
        "service_key": "GET https://apis.data.go.kr/x?service_key=REALKEY123",
        "client_id": "naver auth failed client_id=REALKEY123",
        "client_secret": "naver auth failed client_secret=REALKEY123",
        "appkey": "kis reject appkey=REALKEY123",
        "appsecret": "kis reject appsecret=REALKEY123",
        "app_secret": "kis reject app_secret=REALKEY123",
        "api_key": "fred api_key=REALKEY123",
        "token": "bearer token=REALKEY123",
    }
    for name, message in messages.items():
        redacted = subject._redacted_error(RuntimeError(message))
        assert "REALKEY123" not in redacted, f"{name} 파라미터가 마스킹되지 않았다: {redacted}"
        assert "[REDACTED]" in redacted


def test_dart_key_never_reaches_the_durable_health_file(monkeypatch, tmp_path) -> None:
    subject = _subject()
    _stub_every_axis(monkeypatch, subject)
    monkeypatch.setattr(
        subject,
        "refresh_kr_earnings_calendar",
        lambda *_a, **_k: (_ for _ in ()).throw(
            RuntimeError(
                "Client error '401 Unauthorized' for url "
                "'https://opendart.fss.or.kr/api/list.json?crtfc_key=REALKEY123&bgn_de=20260801'"
            )
        ),
    )

    receipt = subject.refresh_desk_market_data(
        Settings({"DART_API_KEY": "REALKEY123"}, "test"),
        state_dir=tmp_path,
        earnings_symbols=["005930"],
        now=datetime(2026, 8, 21, tzinfo=UTC),
        market_context_refresh=lambda _cutoff: None,
    )

    assert "REALKEY123" not in receipt.failures["kr_earnings"]
    encoded = (tmp_path / "desk_source_health.json").read_text(encoding="utf-8")
    assert "REALKEY123" not in encoded
    assert "[REDACTED]" in encoded


def test_missing_cadence_registration_raises_instead_of_faking_a_source_failure(
    monkeypatch, tmp_path,
) -> None:
    """cadence 등록 누락은 provider 실패가 아니다 — 조용히 ERROR 로 기록되면 안 된다."""
    subject = _subject()
    _stub_every_axis(monkeypatch, subject)
    monkeypatch.delitem(subject._SOURCE_CADENCE_SECONDS, "us_market_brief")

    with pytest.raises(KeyError):
        subject.refresh_desk_market_data(
            Settings({}, "test"),
            state_dir=tmp_path,
            earnings_symbols=[],
            now=datetime(2026, 8, 21, tzinfo=UTC),
            market_context_refresh=lambda _cutoff: None,
        )

    from stockbot.analysis.desk_source_health_store import DeskSourceHealthStore

    store = DeskSourceHealthStore(tmp_path / "desk_source_health.sqlite3")
    sources = store.snapshot(now=datetime(2026, 8, 21, tzinfo=UTC))["sources"]
    assert "us_market_brief" not in sources


def test_blank_axis_result_does_not_look_freshly_updated(monkeypatch, tmp_path) -> None:
    subject = _subject()
    _stub_every_axis(monkeypatch, subject)
    first = datetime(2026, 8, 21, tzinfo=UTC)
    later = first + timedelta(seconds=300)
    outcomes = iter([
        {"status": "OK", "row_count": 3},
        {"status": "UNAVAILABLE_NO_CREDENTIALS", "row_count": 0},
    ])
    monkeypatch.setattr(subject, "refresh_linked_ideas", lambda *_a, **_k: next(outcomes))

    kwargs = {
        "state_dir": tmp_path,
        "earnings_symbols": [],
        "market_context_refresh": lambda _cutoff: None,
    }
    subject.refresh_desk_market_data(Settings({}, "test"), now=first, **kwargs)
    subject.refresh_desk_market_data(Settings({}, "test"), now=later, **kwargs)

    row = json.loads(
        (tmp_path / "desk_source_health.json").read_text(encoding="utf-8")
    )["sources"]["linked_ideas"]
    assert row["status"] == "UNAVAILABLE_NO_CREDENTIALS"
    assert row["last_success_at"] == first.isoformat()
    assert row["age_s"] == 300.0  # 마지막 실데이터 이후
    assert row["attempt_age_s"] == 0.0  # 시도는 방금
    assert row["row_count"] == 0


def test_result_of_a_lost_lease_is_not_written_over_the_new_owner(
    monkeypatch, tmp_path, caplog,
) -> None:
    """lease 를 뺏긴 프로세스의 succeed 는 기각되고, 유실 사실이 로그로 남아야 한다."""
    subject = _subject()
    _stub_every_axis(monkeypatch, subject)
    from stockbot.analysis.desk_source_health_store import DeskSourceHealthStore

    now = datetime(2026, 8, 21, tzinfo=UTC)
    store = DeskSourceHealthStore(tmp_path / "desk_source_health.sqlite3")

    def _steal(*_args, **_kwargs):
        # 이 축이 도는 동안 lease(300s)가 만료돼 다른 프로세스가 재claim 한 상황을 재현한다.
        assert store.claim(
            "linked_ideas", now=now + timedelta(seconds=400), lease_seconds=300
        ) is not None
        return {"status": "OK", "row_count": 42}

    monkeypatch.setattr(subject, "refresh_linked_ideas", _steal)
    with caplog.at_level("WARNING"):
        subject.refresh_desk_market_data(
            Settings({}, "test"),
            state_dir=tmp_path,
            earnings_symbols=[],
            now=now,
            market_context_refresh=lambda _cutoff: None,
        )

    row = json.loads(
        (tmp_path / "desk_source_health.json").read_text(encoding="utf-8")
    )["sources"]["linked_ideas"]
    assert row["status"] == "RUNNING"
    assert row["row_count"] is None
    assert any("lease token lost" in message for message in caplog.messages)


def test_kr_market_news_collects_broad_topics_dedupes_and_preserves_kst_timestamp(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)

    def _fetch(query, **_kwargs):
        return [SimpleNamespace(
            title=f"<b>{query}</b> 시장 영향 점검",
            url="https://news.example.com/shared" if query != "코스피" else "https://news.example.com/kospi",
            pub_date=datetime(2026, 8, 23, 9, 15, tzinfo=UTC),
        )]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    result = subject.refresh_kr_market_news(
        Settings({"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret"}, "test"),
        tmp_path,
        now=now,
    )

    payload = json.loads((tmp_path / "kr_market_news.json").read_text(encoding="utf-8"))
    assert result == {"status": "OK", "row_count": 2, "last_success_at": now.isoformat()}
    assert payload["schema"] == "kr_market_news.v1"
    assert payload["generated_at_utc"] == now.isoformat()
    assert payload["rows"][0]["published_at"].endswith("+00:00")
    assert "<b>" not in payload["rows"][0]["title"]


def test_kr_market_news_covers_the_axes_that_move_the_board(monkeypatch, tmp_path) -> None:
    """토픽 축이 지수·환율·금리·반도체에서 시장 전반·연준·유가·무역·2차전지까지 넓어졌다."""
    subject = _subject()
    topics = {topic for topic, _query, _aliases in subject._KR_MARKET_NEWS_TOPICS}

    assert {"MARKET", "FED", "OIL", "TRADE", "BATTERY"} <= topics
    # 질의어는 항상 자기 토픽의 별칭에 포함된다(별칭 표에서 질의어가 빠지면 그 토픽이 전멸한다).
    for _topic, query, aliases in subject._KR_MARKET_NEWS_TOPICS:
        assert query in aliases
    # 행 예산은 구 5토픽×30 과 같은 자리에 머문다(콜 예산 주석의 근거를 코드로 잠근다).
    assert len(subject._KR_MARKET_NEWS_TOPICS) * subject._KR_MARKET_NEWS_DISPLAY <= 150

    queried: list[tuple[str, int]] = []

    def _fetch(query, **kwargs):
        queried.append((query, kwargs["display"]))
        return []

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    subject.refresh_kr_market_news(
        Settings({"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret"}, "test"),
        tmp_path,
        now=datetime(2026, 8, 23, 0, 20, tzinfo=UTC),
    )

    assert len(queried) == len(subject._KR_MARKET_NEWS_TOPICS)
    assert {display for _query, display in queried} == {subject._KR_MARKET_NEWS_DISPLAY}


def test_kr_market_news_keeps_standard_synonyms_and_still_drops_off_topic_titles(
    monkeypatch, tmp_path,
) -> None:
    """별칭 표기(KOSPI·원달러)는 살리고, 토픽과 무관한 제목은 계속 버린다."""
    subject = _subject()
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    by_query = {
        "코스피": ["KOSPI 2,600 회복 … 외국인 순매수", "프로야구 관중 신기록"],
        "환율": ["원·달러 환율 1,390원 마감", "환경부 신규 규제 발표"],
    }

    def _fetch(query, **_kwargs):
        return [
            SimpleNamespace(
                title=title,
                url=f"https://news.example.com/{abs(hash(title))}",
                pub_date=datetime(2026, 8, 23, 9, 15, tzinfo=UTC),
            )
            for title in by_query.get(query, [])
        ]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    subject.refresh_kr_market_news(
        Settings({"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret"}, "test"),
        tmp_path,
        now=now,
    )

    payload = json.loads((tmp_path / "kr_market_news.json").read_text(encoding="utf-8"))
    titles = {row["title"] for row in payload["rows"]}
    assert titles == {"KOSPI 2,600 회복 … 외국인 순매수", "원·달러 환율 1,390원 마감"}
    assert {row["topic"] for row in payload["rows"]} == {"KOSPI", "FX"}


def test_completed_index_refresh_builds_market_flow_with_the_same_quote_client(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    settings = Settings({"KRX_OPENAPI_KEY": "krx"}, "test")
    now = datetime(2026, 8, 6, 0, 10, tzinfo=UTC)
    client = object()
    provider = object()
    source_calls: list[tuple[str, str]] = []
    provider_calls: list[dict] = []
    refresh_calls: list[tuple] = []
    subject._context_dates.clear()
    subject._context_sources.clear()

    monkeypatch.setattr(subject, "_latest_completed_anchor", lambda *_args: "20260805")
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: client)

    def _source(_settings, *, market, **_kwargs):
        return lambda requested: source_calls.append((market, requested))

    monkeypatch.setattr(subject, "build_krx_regime_bar_source", _source)

    def _provider(**kwargs):
        provider_calls.append(kwargs)
        return provider

    monkeypatch.setattr(subject, "build_board_context_provider", _provider)
    monkeypatch.setattr(
        subject,
        "refresh_market_context_cache_fallback",
        lambda state_dir, **kwargs: refresh_calls.append((state_dir, kwargs)),
    )

    subject._refresh_completed_index_context(settings, tmp_path, now)

    assert source_calls == [("KOSPI", "20260806"), ("KOSDAQ", "20260806")]
    assert provider_calls == [{
        "latest_completed_date": "20260805",
        "market": "KR",
        "client": client,
        "state_dir": tmp_path,
    }]
    assert refresh_calls == [(tmp_path, {"now": now, "board_context_provider": provider})]


def test_completed_bar_cursor_advances_once_the_daily_bar_is_final_and_on_weekend() -> None:
    """The cursor moves past today only at KR_INDEX_DAILY_FINAL (18:30), not at the 15:30 auction end:
    a bar taken at 15:30 was the pre-auction close (KOSPI 10-08 6666.92 vs the official 6625.93)."""
    subject = _subject()
    from zoneinfo import ZoneInfo

    kst = ZoneInfo("Asia/Seoul")
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 21, 15, 30, tzinfo=kst)
    ) == "20260821"
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 21, 18, 29, tzinfo=kst)
    ) == "20260821"
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 21, 18, 30, tzinfo=kst)
    ) == "20260822"
    assert subject._completed_bar_cursor(
        datetime(2026, 8, 22, 23, 0, tzinfo=kst)
    ) == "20260822"


def test_completed_index_refresh_gate_uses_request_cursor_not_stale_anchor(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    from zoneinfo import ZoneInfo

    settings = Settings({}, "test")
    subject._context_dates.clear()
    subject._context_sources.clear()
    calls: list[str] = []
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: None)
    monkeypatch.setattr(
        subject,
        "build_krx_regime_bar_source",
        lambda *_a, **_k: (lambda cursor: calls.append(cursor)),
    )
    monkeypatch.setattr(subject, "_latest_completed_anchor", lambda *_a: "20260820")
    monkeypatch.setattr(subject, "build_board_context_provider", lambda **_k: object())
    monkeypatch.setattr(subject, "refresh_market_context_cache_fallback", lambda *_a, **_k: None)
    now = datetime(2026, 8, 21, 18, 31, tzinfo=ZoneInfo("Asia/Seoul"))

    subject._refresh_completed_index_context(settings, tmp_path, now)
    subject._refresh_completed_index_context(settings, tmp_path, now)

    assert calls == ["20260822", "20260822"]


def test_completed_index_refresh_gate_survives_the_one_shot_process(monkeypatch, tmp_path) -> None:
    """The desk job is one-shot: a later run (an empty in-memory gate) reads the cursor the last
    completed refresh committed in the state dir and fetches nothing; a new cursor refreshes."""
    subject = _subject()
    from zoneinfo import ZoneInfo

    settings = Settings({}, "test")
    calls: list[str] = []
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: None)
    monkeypatch.setattr(
        subject,
        "build_krx_regime_bar_source",
        lambda *_a, **_k: (lambda cursor: calls.append(cursor)),
    )
    monkeypatch.setattr(subject, "_latest_completed_anchor", lambda *_a: "20260820")
    monkeypatch.setattr(subject, "build_board_context_provider", lambda **_k: object())
    monkeypatch.setattr(subject, "refresh_market_context_cache_fallback", lambda *_a, **_k: None)
    kst = ZoneInfo("Asia/Seoul")
    for moment in (datetime(2026, 8, 21, 18, 31, tzinfo=kst), datetime(2026, 8, 21, 18, 40, tzinfo=kst)):
        # Each run a fresh process: nothing in memory.
        subject._context_dates.clear()
        subject._context_sources.clear()
        subject._refresh_completed_index_context(settings, tmp_path, moment)
    assert calls == ["20260822", "20260822"]
    assert subject._read_context_gate(tmp_path) == "20260822"
    # Saturday 08-22 is still that cursor; Monday 08-24 moves it: refreshed once more.
    for moment in (datetime(2026, 8, 22, 20, 0, tzinfo=kst), datetime(2026, 8, 24, 9, 0, tzinfo=kst)):
        subject._context_dates.clear()
        subject._context_sources.clear()
        subject._refresh_completed_index_context(settings, tmp_path, moment)
    assert calls == ["20260822", "20260822", "20260824", "20260824"]


def test_a_failed_completed_index_refresh_commits_no_gate(monkeypatch, tmp_path) -> None:
    subject = _subject()
    from zoneinfo import ZoneInfo

    subject._context_dates.clear()
    subject._context_sources.clear()
    monkeypatch.setattr(subject, "build_shared_quote_client_or_none", lambda _s: None)

    def _failing(*_a, **_k):
        def source(_cursor):
            raise RuntimeError("source down")

        return source

    monkeypatch.setattr(subject, "build_krx_regime_bar_source", _failing)
    try:
        subject._refresh_completed_index_context(
            Settings({}, "test"), tmp_path, datetime(2026, 8, 21, 18, 31, tzinfo=ZoneInfo("Asia/Seoul"))
        )
    except RuntimeError:
        pass
    assert subject._read_context_gate(tmp_path) is None


def test_public_figure_revision_receipt_is_reported_not_discarded(monkeypatch, tmp_path) -> None:
    """발행처가 이미 저장된 원문을 수정해 재도착한 사실이 결과에서 사라지지 않는다."""
    subject = _subject()
    monkeypatch.setattr(
        subject, "fetch_public_figure_posts",
        lambda *_a, **_k: SimpleNamespace(posts=[{"post_id": "p1"}], errors=[]),
    )

    class _Store:
        def __init__(self, _path):
            pass

        def capture(self, _posts):
            return [{"post_id": "p1", "reason": "SOURCE_CONTENT_REVISED"}]

    monkeypatch.setattr(subject, "PublicFigureStore", _Store)
    warnings: list[str] = []
    monkeypatch.setattr(subject.log, "warning", lambda msg, *a: warnings.append(msg % a))

    result = subject.refresh_public_figures(
        Settings({}, "test"), tmp_path, now=datetime(2026, 8, 6, 0, 10, tzinfo=UTC),
    )

    assert result["revised_count"] == 1 and result["revised_post_ids"] == ["p1"]
    assert warnings and "revised" in warnings[0]


# ── 관심종목별 뉴스(watchlist_news.v1) ────────────────────────────────────────────
_NAVER_SETTINGS = Settings({"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret"}, "test")


def _seed_watchlist(state_dir, symbols) -> None:
    from stockbot.shared.paths import watchlist_path
    from stockbot.shared.watchlist import WatchlistCurationStore, WatchlistRecord

    WatchlistCurationStore(watchlist_path(state_dir)).save({
        symbol: WatchlistRecord(
            symbol=symbol,
            registered_at="2026-08-20",
            registration_source="manual",
            registration_reason="test",
            last_seen="2026-08-20",
        )
        for symbol in symbols
    })


def _news(title: str, url: str):
    return SimpleNamespace(
        title=title, url=url, pub_date=datetime(2026, 8, 23, 9, 15, tzinfo=UTC)
    )


def _read_watchlist_news(tmp_path) -> dict:
    return json.loads((tmp_path / "watchlist_news.json").read_text(encoding="utf-8"))


def test_watchlist_news_fetches_by_name_and_records_provenance(monkeypatch, tmp_path) -> None:
    subject = _subject()
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    _seed_watchlist(tmp_path, ["005930"])
    seen: list[tuple[str, int]] = []

    def _fetch(query, **kwargs):
        seen.append((query, kwargs["display"]))
        return [_news("<b>삼성전자</b> 실적 발표", "https://news.example.com/a")]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    result = subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=now, name_fn=lambda _s: "삼성전자",
    )

    payload = _read_watchlist_news(tmp_path)
    assert seen == [("삼성전자", subject._WATCHLIST_NEWS_DISPLAY)]
    assert result == {"status": "OK", "row_count": 1, "last_success_at": now.isoformat()}
    assert payload["schema"] == "watchlist_news.v1"
    row = payload["rows"][0]
    assert row["symbol"] == "005930" and row["name"] == "삼성전자" and row["market"] == "KR"
    assert row["status"] == "OK" and row["fetched_at_utc"] == now.isoformat()
    assert row["items"] == [{
        "title": "삼성전자 실적 발표",
        "url": "https://news.example.com/a",
        "published_at": "2026-08-23T09:15:00+00:00",
        "source": "Naver News Search",
    }]


def test_watchlist_news_rotates_oldest_first_within_the_call_budget(
    monkeypatch, tmp_path,
) -> None:
    """사이클당 심볼 예산을 넘지 않고, 다음 사이클은 아직 못 본 심볼부터 본다."""
    subject = _subject()
    budget = subject._WATCHLIST_NEWS_SYMBOLS_PER_CYCLE
    symbols = [f"{100000 + index:06d}" for index in range(budget + 3)]
    _seed_watchlist(tmp_path, symbols)
    calls: list[str] = []

    def _fetch(query, **_kwargs):
        calls.append(query)
        return [_news(f"{query} 뉴스", f"https://news.example.com/{query}")]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    first = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=first, name_fn=lambda symbol: f"N{symbol}",
    )
    assert len(calls) == budget
    assert set(calls) == {f"N{symbol}" for symbol in symbols[:budget]}

    calls.clear()
    second = first + timedelta(minutes=15)
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=second, name_fn=lambda symbol: f"N{symbol}",
    )

    assert len(calls) == budget
    # 아직 한 번도 조회 못 한 3종목이 우선 선발되고, 방금 본 3종목은 이번 사이클에서 빠진다
    # (라운드로빈 — 같은 상위 심볼만 계속 보면 뒤쪽 관심종목은 영원히 빈칸이다).
    assert {f"N{symbol}" for symbol in symbols[budget:]} <= set(calls)
    assert not {f"N{symbol}" for symbol in symbols[budget - 3 : budget]} & set(calls)
    payload = _read_watchlist_news(tmp_path)
    assert len(payload["rows"]) == len(symbols)
    assert {row["status"] for row in payload["rows"]} == {"OK"}


def test_watchlist_news_isolates_one_symbol_failure_and_keeps_prior_items(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    _seed_watchlist(tmp_path, ["005930", "000660"])
    monkeypatch.setattr(
        subject,
        "fetch_naver_news",
        lambda query, **_k: [_news(f"{query} 첫 수집", f"https://news.example.com/{query}")],
    )
    first = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=first, name_fn=lambda symbol: f"N{symbol}",
    )

    def _fetch(query, **_kwargs):
        if query == "N000660":
            raise RuntimeError("naver api_key top-secret down")
        return [_news(f"{query} 두번째 수집", f"https://news.example.com/{query}-2")]

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    second = first + timedelta(minutes=15)
    result = subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=second, name_fn=lambda symbol: f"N{symbol}",
    )

    payload = _read_watchlist_news(tmp_path)
    rows = {row["symbol"]: row for row in payload["rows"]}
    assert result["status"] == "PARTIAL" and payload["failed_symbols"] == ["000660"]
    # 실패 심볼: 직전 기사를 유지하되 성공 시각은 갱신하지 않는다(거짓 신선도 금지).
    assert rows["000660"]["items"][0]["title"] == "N000660 첫 수집"
    assert rows["000660"]["fetched_at_utc"] == first.isoformat()
    assert rows["000660"]["status"] == "ERROR"
    assert "top-secret" not in json.dumps(payload)
    # 성공 심볼은 같은 사이클에서 정상 갱신된다(한 심볼 실패가 다른 심볼을 지우지 않는다).
    assert rows["005930"]["items"][0]["title"] == "N005930 두번째 수집"
    assert rows["005930"]["fetched_at_utc"] == second.isoformat()


def test_watchlist_news_retries_failed_symbol_without_starving_the_rotation(
    monkeypatch, tmp_path,
) -> None:
    """영구 실패 심볼이 슬롯을 독점하지 않는다 — 회전 기준은 마지막 '시도'다."""
    subject = _subject()
    budget = subject._WATCHLIST_NEWS_SYMBOLS_PER_CYCLE
    symbols = [f"{100000 + index:06d}" for index in range(budget + 1)]
    _seed_watchlist(tmp_path, symbols)
    calls: list[str] = []

    def _fetch(query, **_kwargs):
        calls.append(query)
        raise RuntimeError("always down")

    monkeypatch.setattr(subject, "fetch_naver_news", _fetch)
    first = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=first, name_fn=lambda symbol: f"N{symbol}",
    )
    calls.clear()
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS,
        tmp_path,
        now=first + timedelta(minutes=15),
        name_fn=lambda symbol: f"N{symbol}",
    )

    assert f"N{symbols[-1]}" in calls


def test_watchlist_news_marks_us_symbols_without_finnhub_key_as_no_credentials(
    monkeypatch, tmp_path,
) -> None:
    """US 축 원천은 실재한다 — 못 가져온 이유는 '미지원'이 아니라 '키 부재'다."""
    subject = _subject()
    _seed_watchlist(tmp_path, ["005930", "AAPL"])
    calls: list[str] = []
    monkeypatch.setattr(
        subject,
        "fetch_naver_news",
        lambda query, **_k: calls.append(query) or [_news("기사", "https://n.example.com/1")],
    )

    def _no_client(*_a, **_k):
        raise AssertionError("FINNHUB_API_KEY 없이 Finnhub 클라이언트를 만들면 안 된다")

    monkeypatch.setattr(subject, "FinnhubClient", _no_client)

    subject.refresh_watchlist_news(
        _NAVER_SETTINGS,
        tmp_path,
        now=datetime(2026, 8, 23, 0, 20, tzinfo=UTC),
        name_fn=lambda symbol: f"N{symbol}",
    )

    rows = {row["symbol"]: row for row in _read_watchlist_news(tmp_path)["rows"]}
    assert calls == ["N005930"]
    assert rows["AAPL"]["status"] == "UNAVAILABLE_NO_CREDENTIALS"
    assert rows["AAPL"]["items"] == [] and rows["AAPL"]["market"] == "US"
    assert "FINNHUB_API_KEY" in rows["AAPL"]["error"]
    assert "NOT_SUPPORTED_US_V1" not in json.dumps(_read_watchlist_news(tmp_path))


# ── US 축(Finnhub company-news) ───────────────────────────────────────────────────
_BOTH_SETTINGS = Settings(
    {"NAVER_CLIENT_ID": "id", "NAVER_CLIENT_SECRET": "secret", "FINNHUB_API_KEY": "fin-key"},
    "test",
)


def _us_news(headline: str, url: str, ts_epoch: int, source: str = "Reuters"):
    return SimpleNamespace(
        headline=headline, url=url, ts_epoch=ts_epoch, source=source, summary=""
    )


def _install_fake_finnhub(monkeypatch, subject, handler):
    """subject.FinnhubClient 를 주입 fake 로 대체하고 (생성·조회) 호출 원장을 돌려준다."""
    calls: list[tuple] = []

    class _FakeFinnhub:
        def __init__(self, api_key, **_kwargs):
            calls.append(("client", api_key))

        def fetch_company_news(self, symbol, *, from_date, to_date, limit=20):
            calls.append((symbol, from_date, to_date, limit))
            return handler(symbol)

    monkeypatch.setattr(subject, "FinnhubClient", _FakeFinnhub)
    return calls


def test_watchlist_news_collects_us_symbols_from_finnhub_company_news(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    _seed_watchlist(tmp_path, ["AAPL"])
    monkeypatch.setattr(
        subject, "fetch_naver_news", lambda *_a, **_k: pytest.fail("US 심볼에 네이버를 쓰면 안 된다"),
    )
    calls = _install_fake_finnhub(monkeypatch, subject, lambda _symbol: [
        _us_news("older headline", "https://us.example.com/old", 1787356800),
        _us_news("newest headline", "https://us.example.com/new", 1787443200, source=""),
        _us_news("", "https://us.example.com/blank", 1787443300),
        _us_news("future headline", "https://us.example.com/future", 1900000000),
    ])

    result = subject.refresh_watchlist_news(_BOTH_SETTINGS, tmp_path, now=now)

    assert calls[0] == ("client", "fin-key")
    # 조회 창 = 분석 경로와 같은 30일, 종목당 1콜.
    assert calls[1] == ("AAPL", "2026-07-24", "2026-08-23", subject._WATCHLIST_NEWS_US_FETCH_LIMIT)
    assert len(calls) == 2
    assert result["status"] == "OK"
    row = _read_watchlist_news(tmp_path)["rows"][0]
    assert row["symbol"] == "AAPL" and row["market"] == "US" and row["status"] == "OK"
    assert row["fetched_at_utc"] == now.isoformat()
    # 제목 없는 행·관측 시점 이후 행은 버리고, 발행 시각 내림차순으로 정렬한다.
    assert row["items"] == [
        {
            "title": "newest headline",
            "url": "https://us.example.com/new",
            "published_at": "2026-08-23T00:00:00+00:00",
            "source": "Finnhub",
        },
        {
            "title": "older headline",
            "url": "https://us.example.com/old",
            "published_at": "2026-08-22T00:00:00+00:00",
            "source": "Reuters",
        },
    ]
    assert _read_watchlist_news(tmp_path)["source"] == (
        "Naver News Search API + Finnhub company-news"
    )


def test_watchlist_news_shares_one_call_budget_across_kr_and_us(
    monkeypatch, tmp_path,
) -> None:
    """축이 늘어도 콜 예산은 그대로다 — KR/US 합산이 사이클 예산을 넘지 않는다."""
    subject = _subject()
    budget = subject._WATCHLIST_NEWS_SYMBOLS_PER_CYCLE
    kr_symbols = [f"{100000 + index:06d}" for index in range(budget - 4)]
    us_symbols = [f"US{index}" for index in range(6)]
    _seed_watchlist(tmp_path, kr_symbols + us_symbols)
    kr_calls: list[str] = []
    monkeypatch.setattr(
        subject,
        "fetch_naver_news",
        lambda query, **_k: kr_calls.append(query) or [_news(f"{query} 기사", "https://n/1")],
    )
    us_calls = _install_fake_finnhub(monkeypatch, subject, lambda symbol: [
        _us_news(f"{symbol} headline", f"https://us.example.com/{symbol}", 1787443200),
    ])

    first = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    subject.refresh_watchlist_news(
        _BOTH_SETTINGS, tmp_path, now=first, name_fn=lambda symbol: f"N{symbol}",
    )

    us_fetches = [call for call in us_calls if call[0] != "client"]
    assert len(kr_calls) + len(us_fetches) == budget
    assert len(kr_calls) == len(kr_symbols) and len(us_fetches) == 4

    kr_calls.clear()
    us_calls.clear()
    subject.refresh_watchlist_news(
        _BOTH_SETTINGS,
        tmp_path,
        now=first + timedelta(minutes=15),
        name_fn=lambda symbol: f"N{symbol}",
    )

    second_us = {call[0] for call in us_calls if call[0] != "client"}
    assert len(kr_calls) + len(second_us) == budget
    # 아직 한 번도 조회하지 못한 US 심볼이 다음 사이클에서 먼저 선발된다(라운드로빈).
    assert {"US4", "US5"} <= second_us
    payload = _read_watchlist_news(tmp_path)
    assert len(payload["rows"]) == len(kr_symbols) + len(us_symbols)
    assert {row["market"] for row in payload["rows"]} == {"KR", "US"}


def test_watchlist_news_us_empty_response_is_not_reported_as_healthy(
    monkeypatch, tmp_path,
) -> None:
    """Finnhub 클라이언트는 fail-soft 라 0건이 '뉴스 없음'인지 '실패'인지 구분되지 않는다."""
    subject = _subject()
    _seed_watchlist(tmp_path, ["AAPL"])
    first = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    _install_fake_finnhub(monkeypatch, subject, lambda _symbol: [
        _us_news("seeded headline", "https://us.example.com/seed", 1787443200),
    ])
    subject.refresh_watchlist_news(_BOTH_SETTINGS, tmp_path, now=first)

    _install_fake_finnhub(monkeypatch, subject, lambda _symbol: [])
    result = subject.refresh_watchlist_news(
        _BOTH_SETTINGS, tmp_path, now=first + timedelta(minutes=15),
    )

    payload = _read_watchlist_news(tmp_path)
    row = payload["rows"][0]
    assert result["status"] == "PARTIAL" and payload["failed_symbols"] == ["AAPL"]
    assert row["status"] == "EMPTY" and row["error"]
    # 확인되지 않은 수집이 직전 사실(기사·성공 시각)을 지우지 않는다.
    assert row["items"][0]["title"] == "seeded headline"
    assert row["fetched_at_utc"] == first.isoformat()
    assert row["last_attempt_at_utc"] == (first + timedelta(minutes=15)).isoformat()


def test_watchlist_news_us_failure_is_isolated_and_redacted(monkeypatch, tmp_path) -> None:
    subject = _subject()
    _seed_watchlist(tmp_path, ["005930", "AAPL"])
    monkeypatch.setattr(
        subject,
        "fetch_naver_news",
        lambda query, **_k: [_news(f"{query} 기사", f"https://news.example.com/{query}")],
    )

    def _boom(_symbol):
        raise RuntimeError("finnhub api_key=top-secret refused")

    _install_fake_finnhub(monkeypatch, subject, _boom)
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    result = subject.refresh_watchlist_news(
        _BOTH_SETTINGS, tmp_path, now=now, name_fn=lambda symbol: f"N{symbol}",
    )

    payload = _read_watchlist_news(tmp_path)
    rows = {row["symbol"]: row for row in payload["rows"]}
    assert result["status"] == "PARTIAL" and payload["failed_symbols"] == ["AAPL"]
    assert rows["AAPL"]["status"] == "ERROR" and rows["AAPL"]["fetched_at_utc"] is None
    assert "top-secret" not in json.dumps(payload)
    # 한 축의 실패가 다른 축을 지우지 않는다.
    assert rows["005930"]["status"] == "OK"
    assert rows["005930"]["items"][0]["title"] == "N005930 기사"


def test_watchlist_news_drops_removed_symbols_and_needs_credentials(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    _seed_watchlist(tmp_path, ["005930", "000660"])
    monkeypatch.setattr(
        subject,
        "fetch_naver_news",
        lambda query, **_k: [_news(f"{query} 기사", f"https://news.example.com/{query}")],
    )
    now = datetime(2026, 8, 23, 0, 20, tzinfo=UTC)
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS, tmp_path, now=now, name_fn=lambda symbol: f"N{symbol}",
    )

    _seed_watchlist(tmp_path, ["005930"])
    subject.refresh_watchlist_news(
        _NAVER_SETTINGS,
        tmp_path,
        now=now + timedelta(minutes=15),
        name_fn=lambda symbol: f"N{symbol}",
    )
    payload = _read_watchlist_news(tmp_path)
    assert [row["symbol"] for row in payload["rows"]] == ["005930"]

    # 자격증명이 없으면 직전 캐시를 지우지 않고 사유만 낸다.
    result = subject.refresh_watchlist_news(
        Settings({}, "test"), tmp_path, now=now, name_fn=lambda symbol: f"N{symbol}",
    )
    assert result == {"status": "UNAVAILABLE_NO_CREDENTIALS", "row_count": 1}
    assert _read_watchlist_news(tmp_path)["rows"][0]["symbol"] == "005930"


def test_watchlist_news_without_resolved_name_is_honest_and_spends_no_call(
    monkeypatch, tmp_path,
) -> None:
    subject = _subject()
    _seed_watchlist(tmp_path, ["005930"])
    calls: list[str] = []
    monkeypatch.setattr(
        subject, "fetch_naver_news", lambda query, **_k: calls.append(query) or [],
    )

    result = subject.refresh_watchlist_news(
        _NAVER_SETTINGS,
        tmp_path,
        now=datetime(2026, 8, 23, 0, 20, tzinfo=UTC),
        name_fn=lambda _symbol: "",
    )

    row = _read_watchlist_news(tmp_path)["rows"][0]
    assert calls == []
    assert result["status"] == "PARTIAL"
    assert row["status"] == "NAME_UNRESOLVED" and row["error"]


def test_macro_rows_feed_only_us_rows_to_the_us_brief(tmp_path) -> None:
    """W4-P0b 선행조건: 공용 원장의 KR 발표 일정이 US 진입 보수화 게이트(econ_calendar)로 새지 않는다.
    country 없는 구 행(Polymarket fold)은 US 로 본다."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    subject = _subject()
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    receipt = {"captured_at_utc": "2026-09-01T00:00:00Z", "source_type": "FACT", "raw_sha256": "a" * 64}
    store.capture(
        [
            {"event_id": "US:BLS:CPI:2026-09-11", "kind": "CPI", "country": "US",
             "scheduled_at_utc": "2026-09-11T12:30:00Z", "actual": None},
            {"event_id": "KR:MODS:CPI:2026-09-02", "kind": "CPI", "country": "KR",
             "scheduled_at_utc": "2026-09-01T23:00:00Z", "actual": None},
            {"event_id": "US:LEGACY:NFP:2026-09-04", "kind": "EMPLOYMENT",
             "scheduled_at_utc": "2026-09-04T12:30:00Z", "actual": None},
        ],
        [{"event_id": eid, **receipt} for eid in (
            "US:BLS:CPI:2026-09-11", "KR:MODS:CPI:2026-09-02", "US:LEGACY:NFP:2026-09-04"
        )],
    )
    ids = sorted(str(row["event_id"]) for row in subject._macro_rows(tmp_path))
    assert ids == ["US:BLS:CPI:2026-09-11", "US:LEGACY:NFP:2026-09-04"]
