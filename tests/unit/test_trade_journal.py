"""trade_journal (flow/10 slice 1) — closed-trade 스키마 + 이벤트 원장 컨테이너."""

import dataclasses

import pytest

from stockbot.shared.contracts.trade_journal import (
    ALPHA_EXCLUDED_EXIT_REASONS,
    ClosedOutcome,
    ClosedTrade,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    RMultipleBasis,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    TradeStatus,
    make_event_id,
)
from stockbot.shared.quant.trade_attribution import Excursions, PnlAttribution


def _entry() -> EntrySnapshot:
    return EntrySnapshot(
        trade_id="run1:005930:20260101T0900",
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts="2026-01-01T09:00:00+09:00",
        target_qty=100,
        entry_avg_fill_price_krw=70000.0,
        initial_stop_price_krw=68000.0,
        initial_risk_per_share_krw=2000.0,
        setup_archetype="VALUE_PULLBACK",
        entry_arrival_price_krw=69950.0,
        feature_snapshot={"market_regime": "broad_strength", "scout_score": 0.81, "rank": 3},
        policy_version="v1",
    )


def _outcome() -> ClosedOutcome:
    return ClosedOutcome(
        exit_reason=ExitReason.TRAILING_STOP_HIT,
        exit_tier=ExitTier.FINAL,
        closed_qty=100,
        exit_decision_ts="2026-01-03T13:20:00+09:00",
        exit_arrival_price_krw=74000.0,
        exit_avg_fill_price_krw=73950.0,
        final_stop_price_krw=73000.0,
        holding_seconds=187200,
        max_data_age_seconds=12,
        excursions=Excursions(mfe_pct=8.0, mae_pct=-1.5, mfe_r=2.8, mae_r=-0.5, mfe_bar=14, mae_bar=2),
        giveback_r=0.6,
        pnl=PnlAttribution(
            realized_gross_pnl_krw=395000.0,
            realized_net_pnl_krw=380000.0,
            realized_r_multiple=1.9,
            commission_krw=2160.0,
            securities_transaction_tax_krw=14790.0,
        ),
        risk_per_share=2000.0,
        planned_risk_per_share=1800.0,
        r_multiple_basis=RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP,
    )


def test_closed_trade_round_trip():
    ct = ClosedTrade(
        entry=_entry(),
        status=TradeStatus.CLOSED,
        outcome=_outcome(),
        fills=(
            TradeFill(side=TradeSide.LONG, qty=60, price_krw=70000.0, ts="t1", fill_id="f1"),
            TradeFill(side=TradeSide.LONG, qty=40, price_krw=70010.0, ts="t2"),
        ),
    )
    assert ClosedTrade.from_dict(ct.to_dict()) == ct


def test_entry_snapshot_policy_lineage_round_trip() -> None:
    entry = dataclasses.replace(
        _entry(),
        policy_version="policy-v1-0123456789abcdef",
        policy_config_hash="a" * 64,
        policy_code_fingerprint="code-dirty-abc",
        policy_trial_id="trial-tp1-125",
        policy_effective_at="2026-07-21T10:00:00+00:00",
    )

    restored = EntrySnapshot.from_dict(entry.to_dict())

    assert restored == entry
    assert restored.policy_trial_id == "trial-tp1-125"


def test_trade_fill_leg_meta_round_trip():
    """M1 #12t: 사다리/불타기 leg 메타(tranche_id·is_pyramid·pyramid_count)가 round-trip 보존된다."""
    ladder = TradeFill(side=TradeSide.LONG, qty=30, price_krw=69000.0, ts="t2", fill_id="tid",
                       tranche_id=2)
    pyr = TradeFill(side=TradeSide.LONG, qty=15, price_krw=72000.0, ts="t3", fill_id="tid",
                    is_pyramid=True, pyramid_count=1)
    assert TradeFill.from_dict(ladder.to_dict()) == ladder
    assert TradeFill.from_dict(pyr.to_dict()) == pyr
    assert ladder.to_dict()["tranche_id"] == 2
    assert pyr.to_dict()["is_pyramid"] is True and pyr.to_dict()["pyramid_count"] == 1


def test_trade_fill_omits_leg_keys_when_default():
    """일반 진입/청산 fill(leg 메타 default) 은 5-키 그대로 — payload byte-identical(非결합)."""
    plain = TradeFill(side=TradeSide.LONG, qty=40, price_krw=70010.0, ts="t2")
    assert set(plain.to_dict()) == {"side", "qty", "price_krw", "ts", "fill_id"}
    assert TradeFill.from_dict(plain.to_dict()) == plain


def test_trade_fill_backward_compat_adhoc_keys():
    """구 저널의 ad-hoc 키("leg"/"pyramid"/"pyramid_count")도 폴백 판독(과거 데이터 무손실)."""
    old_ladder = {"side": "long", "qty": 30, "price_krw": 69000.0, "ts": "t2", "fill_id": "tid",
                  "leg": 2, "early": True}
    old_pyr = {"side": "long", "qty": 15, "price_krw": 72000.0, "ts": "t3", "fill_id": "tid",
               "pyramid": True, "pyramid_count": 1, "new_stop": 68000.0}
    f1 = TradeFill.from_dict(old_ladder)
    assert f1.tranche_id == 2 and not f1.is_pyramid
    f2 = TradeFill.from_dict(old_pyr)
    assert f2.is_pyramid is True and f2.pyramid_count == 1 and f2.tranche_id is None


def test_open_trade_round_trip():
    ct = ClosedTrade(entry=_entry())  # status defaults OPEN, outcome None
    assert ct.status is TradeStatus.OPEN
    assert ct.outcome is None
    assert ClosedTrade.from_dict(ct.to_dict()) == ct


def test_nested_excursions_and_pnl_preserved():
    ct = ClosedTrade(entry=_entry(), status=TradeStatus.CLOSED, outcome=_outcome())
    back = ClosedTrade.from_dict(ct.to_dict())
    assert back.outcome is not None
    assert back.outcome.excursions == _outcome().excursions
    assert back.outcome.pnl == _outcome().pnl
    # 미산출 IS child는 None으로 정직 보존(날조 0)
    assert back.outcome.pnl.temporary_market_impact_krw is None
    assert back.outcome.risk_per_share == 2000.0
    assert back.outcome.planned_risk_per_share == 1800.0
    assert back.outcome.r_multiple_basis is RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP


def test_closed_outcome_old_record_keeps_unstamped_r_basis():
    d = _outcome().to_dict()
    d.pop("risk_per_share")
    d.pop("planned_risk_per_share")
    d.pop("r_multiple_basis")

    restored = ClosedOutcome.from_dict(d)

    assert restored.risk_per_share is None
    assert restored.planned_risk_per_share is None
    assert restored.r_multiple_basis is None
    assert restored.pnl.realized_r_multiple == pytest.approx(1.9)


def test_bad_exit_reason_falls_back_not_raises():
    d = _outcome().to_dict()
    d["exit_reason"] = "NONSENSE_NOT_AN_ENUM"
    oc = ClosedOutcome.from_dict(d)
    assert oc.exit_reason is ExitReason.UNKNOWN_RECONCILED_EXIT  # tolerant, 안 raise


def test_corrupt_nested_dicts_tolerant():
    d = _outcome().to_dict()
    d["excursions"] = "garbage"  # not a dict
    d["pnl"] = 12345  # not a dict
    oc = ClosedOutcome.from_dict(d)
    assert oc.excursions is None
    assert oc.pnl is None


# --- R6-B: Market enum US extension (additive; KR serialization unaffected) ---


@pytest.mark.parametrize("name", ["NASDAQ", "NYSE", "AMEX"])
def test_us_market_members_value_uppercase(name):
    assert Market(name).value == name  # value string = uppercase exchange code


@pytest.mark.parametrize("market", [Market.NASDAQ, Market.NYSE, Market.AMEX, Market.KOSPI])
def test_us_market_round_trips_through_entry_snapshot(market):
    entry = dataclasses.replace(_entry(), market=market)
    back = EntrySnapshot.from_dict(entry.to_dict())
    assert back.market is market


def test_unknown_market_string_still_falls_back_to_unknown():
    # A value outside every member still parses to UNKNOWN (fabrication guard preserved).
    d = _entry().to_dict()
    d["market"] = "SEHK_NOT_A_MEMBER"
    assert EntrySnapshot.from_dict(d).market is Market.UNKNOWN


def test_alpha_eligible_closed_clean():
    ct = ClosedTrade(entry=_entry(), status=TradeStatus.CLOSED, outcome=_outcome())
    assert ct.alpha_eligible is True


def test_alpha_excluded_reasons_not_eligible():
    for reason in ALPHA_EXCLUDED_EXIT_REASONS:
        oc = dataclasses.replace(_outcome(), exit_reason=reason)
        ct = ClosedTrade(entry=_entry(), status=TradeStatus.CLOSED, outcome=oc)
        assert ct.alpha_eligible is False


def test_open_trade_not_alpha_eligible():
    assert ClosedTrade(entry=_entry()).alpha_eligible is False


def test_alpha_excluded_set_membership():
    assert ExitReason.RISK_GOVERNOR_FLATTEN in ALPHA_EXCLUDED_EXIT_REASONS
    assert ExitReason.DATA_STALE_FORCED_EXIT in ALPHA_EXCLUDED_EXIT_REASONS
    assert ExitReason.MANUAL_OVERRIDE in ALPHA_EXCLUDED_EXIT_REASONS
    assert ExitReason.UNKNOWN_RECONCILED_EXIT in ALPHA_EXCLUDED_EXIT_REASONS
    # setup 신호인 청산은 alpha 측정 대상으로 유지
    assert ExitReason.TAKE_PROFIT not in ALPHA_EXCLUDED_EXIT_REASONS
    assert ExitReason.TRAILING_STOP_HIT not in ALPHA_EXCLUDED_EXIT_REASONS
    assert ExitReason.PROTECTIVE_STOP_HIT not in ALPHA_EXCLUDED_EXIT_REASONS


def test_make_event_id_idempotent_and_distinct():
    a = make_event_id("order_loop", "OID1", "F1", 100, 70000.0, "2026-01-01T09:00:00")
    b = make_event_id("order_loop", "OID1", "F1", 100, 70000.0, "2026-01-01T09:00:00")
    c = make_event_id("order_loop", "OID1", "F1", 100, 70001.0, "2026-01-01T09:00:00")
    assert a == b  # 같은 입력 = 같은 id (재수신 dedup)
    assert a != c  # 가격 1틱 차이 = 다른 id
    assert len(a) == 16


def test_trade_event_round_trip():
    ev = TradeEvent(
        event_id="abc123",
        event_type=TradeEventType.FILL,
        trade_id="run1:005930:t",
        ts="2026-01-01T09:00:01+09:00",
        payload={"qty": 60, "price": 70000.0},
        correction_of=None,
    )
    assert TradeEvent.from_dict(ev.to_dict()) == ev


def test_entry_snapshot_has_no_outcome_fields():
    # look-ahead 구조 분리 핀: EntrySnapshot 필드에 청산 후에만 아는 것이 섞이면 안 됨.
    names = {f.name for f in dataclasses.fields(EntrySnapshot)}
    forbidden = {"exit_reason", "realized_net_pnl_krw", "excursions", "mfe_pct", "exit_avg_fill_price_krw", "giveback_r"}
    assert names.isdisjoint(forbidden)


def _entry_kwargs(**over):
    base = {
        "trade_id": "t",
        "symbol": "005930",
        "market": Market.KOSPI,
        "side": TradeSide.LONG,
        "entry_decision_ts": "ts",
        "target_qty": 100,
        "entry_avg_fill_price_krw": 70000.0,
        "initial_stop_price_krw": 68000.0,
        "initial_risk_per_share_krw": 2000.0,
    }
    base.update(over)
    return base


def test_required_field_missing_raises():
    # required numeric/str 결손 → 0 날조 대신 fail-loud (원칙 A, Codex MAJOR-2)
    with pytest.raises(ValueError):
        TradeFill.from_dict({"qty": None, "price_krw": 70000.0, "ts": "t"})
    with pytest.raises(ValueError):
        TradeFill.from_dict({"qty": 60, "price_krw": None, "ts": "t"})
    bad = _outcome().to_dict()
    bad["closed_qty"] = None
    with pytest.raises(ValueError):
        ClosedOutcome.from_dict(bad)
    e = _entry().to_dict()
    e["trade_id"] = ""
    with pytest.raises(ValueError):
        EntrySnapshot.from_dict(e)


def test_nonfinite_optional_becomes_none_not_raise():
    # optional 비유한(nan/inf) → None (raise 아님, 0 날조 아님; Codex MAJOR-3)
    d = _outcome().to_dict()
    d["holding_seconds"] = float("nan")
    d["exit_arrival_price_krw"] = float("inf")
    oc = ClosedOutcome.from_dict(d)
    assert oc.holding_seconds is None
    assert oc.exit_arrival_price_krw is None


def test_feature_snapshot_rejects_lookahead_keys():
    # look-ahead 구조 가드: feature_snapshot에 청산 후 키 → fail-loud (Codex MAJOR-1)
    for bad_key in ("exit_reason", "realized_net_pnl_krw", "mfe_r", "mae_pct", "giveback_r", "pnl_x"):
        with pytest.raises(ValueError):
            EntrySnapshot(**_entry_kwargs(feature_snapshot={bad_key: 1.0}))
    # 정상 scan-time feature는 통과 (market_regime/scout_score/rank는 금지 prefix와 무충돌)
    EntrySnapshot(**_entry_kwargs(feature_snapshot={"market_regime": "broad_strength", "scout_score": 0.8, "rank": 3}))


def test_feature_snapshot_defensive_copy_blocks_post_construction_mutation():
    # 생성 후 caller dict mutation이 EntrySnapshot 직렬화에 새면 안 됨 (deep-review aliasing hole)
    d = {"scout_score": 0.8}
    es = EntrySnapshot(**_entry_kwargs(feature_snapshot=d))
    d["realized_net_pnl_krw"] = 99999.0  # caller가 생성 후 look-ahead 키 주입
    assert "realized_net_pnl_krw" not in es.to_dict()["feature_snapshot"]  # defensive copy로 차단


def test_unknown_event_type_raises():
    # event_type엔 honest-unknown 멤버 없음 → CORRECTION 발명 대신 raise (Codex MINOR-1)
    with pytest.raises(ValueError):
        TradeEvent.from_dict({"event_id": "e", "event_type": "FILLLED", "trade_id": "t", "ts": "ts"})


def test_make_event_id_canonical_no_nonhash_collision():
    # None != "None", 구분자 주입, int != str — 비해시 충돌 차단 (Codex MAJOR-4)
    assert make_event_id("s", None, None, 1, 2.0, "t") != make_event_id("s", "None", "None", 1, 2.0, "t")
    assert make_event_id("a|b", "c", "d", 1, 2, "t") != make_event_id("a", "b|c", "d", 1, 2, "t")
    assert make_event_id("s", "o", "f", 1, 1, "t") != make_event_id("s", "o", "f", 1, "1", "t")


def test_pnl_from_dict_normalizes_bad_numeric():
    # realized_r = bool/str/nan → None (오염·크래시 방지; Codex MAJOR, ④ cohort 검수에서 발견)
    d = _outcome().to_dict()
    d["pnl"]["realized_r_multiple"] = True
    assert ClosedOutcome.from_dict(d).pnl.realized_r_multiple is None
    d["pnl"]["realized_r_multiple"] = "1.0"
    assert ClosedOutcome.from_dict(d).pnl.realized_r_multiple is None
    d["pnl"]["realized_r_multiple"] = float("nan")
    assert ClosedOutcome.from_dict(d).pnl.realized_r_multiple is None
    d["pnl"]["realized_r_multiple"] = 1.9  # 정상 float 보존
    assert ClosedOutcome.from_dict(d).pnl.realized_r_multiple == pytest.approx(1.9)


def test_entry_snapshot_strategy_id_round_trip():
    # R1: strategy_id 1급 필드 직렬화 왕복 (to_dict/from_dict)
    es = EntrySnapshot(**_entry_kwargs(strategy_id="S04_swing_breakout"))
    d = es.to_dict()
    assert d["strategy_id"] == "S04_swing_breakout"
    assert EntrySnapshot.from_dict(d).strategy_id == "S04_swing_breakout"


def test_entry_snapshot_strategy_id_default_and_legacy_none():
    # R1 하위호환: 필드 미지정 → None; 구 레코드(키 부재) → None; 비문자열 → None(honest)
    assert EntrySnapshot(**_entry_kwargs()).strategy_id is None  # default
    legacy = _entry().to_dict()
    legacy.pop("strategy_id", None)  # 구 레코드에는 키 자체가 없음
    assert EntrySnapshot.from_dict(legacy).strategy_id is None
    bad = _entry().to_dict()
    bad["strategy_id"] = 123  # 비문자열 → None
    assert EntrySnapshot.from_dict(bad).strategy_id is None
