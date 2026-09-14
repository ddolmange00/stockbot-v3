"""Advisory-only external position annotation and review contracts."""
from __future__ import annotations

import json
from decimal import Decimal

import pytest

from stockbot.analysis.review_external_position import (
    PositionReviewDecision,
    review_external_position,
)
from stockbot.portfolio.external_position_annotations import (
    ExternalPositionAnnotation,
    ExternalPositionAnnotationStore,
)
from stockbot.shared.contracts.external_broker_snapshot import ExternalPosition
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    InstrumentEvidence,
    SourceEvidence,
)
from stockbot.shared.paths import external_position_annotations_path
from stockbot.surface.operator_commands import submit_external_position_annotation
from tests.unit.test_toss_position_sync import _holding


def _position(price: str = "72000") -> ExternalPosition:
    holding = _holding("005930")
    return ExternalPosition(
        position_id="external_pos_0123456789abcdef01234567",
        symbol=holding.symbol,
        name=holding.name,
        market=holding.market_country,
        currency=holding.currency,
        quantity=holding.quantity,
        current_price=Decimal(price),
        actual_avg_entry=holding.average_purchase_price,
        market_value=holding.market_value,
        profit_loss=holding.profit_loss,
        daily_profit_loss=holding.daily_profit_loss,
        cost=holding.cost,
    )


def _evidence(health: EvidenceHealth = EvidenceHealth.LIVE) -> InstrumentEvidence:
    return InstrumentEvidence(
        evidence_set_id="evidence-1",
        symbol="005930",
        market="KR",
        pit_cutoff="2026-07-30T09:20:00+09:00",
        sections=(SourceEvidence(
            source="company-analysis",
            section="research",
            revision="analysis.rev1",
            as_of="2026-07-30T09:19:00+09:00",
            health=health,
            blank_reason="stale evidence" if health is EvidenceHealth.STALE else None,
        ),),
    )


def _annotation(**changes) -> ExternalPositionAnnotation:
    values = {
        "position_id": "external_pos_0123456789abcdef01234567",
        "symbol": "005930",
        "thesis": "실적 개선 추세가 유지되는 동안 보유",
        "strategy_tag": "MANUAL_SWING",
        "stop": Decimal("60000"),
        "target": Decimal("80000"),
        "horizon": "2W",
        "updated_at": "2026-07-30T09:20:30+09:00",
    }
    values.update(changes)
    return ExternalPositionAnnotation(**values)


def test_annotation_store_round_trips_decimal_strings_and_never_contains_execution_fields(tmp_path):
    store = ExternalPositionAnnotationStore(tmp_path / "annotations.json")
    store.put(_annotation())
    loaded = store.get("external_pos_0123456789abcdef01234567")

    assert loaded == _annotation()
    raw = (tmp_path / "annotations.json").read_text(encoding="utf-8")
    assert '"stop": "60000"' in raw
    assert '"target": "80000"' in raw
    assert "order" not in raw.lower()
    assert "account" not in raw.lower()


def test_annotation_store_rejects_corrupt_duplicate_history_request_id(tmp_path) -> None:
    path = tmp_path / "annotations.json"
    store = ExternalPositionAnnotationStore(path)
    store.put(_annotation(), request_id="annotation-request-1")
    raw = json.loads(path.read_text(encoding="utf-8"))
    duplicate = dict(raw["history"][0])
    duplicate["action"] = "REMOVE"
    duplicate["annotation"] = None
    raw["history"].append(duplicate)
    path.write_text(json.dumps(raw), encoding="utf-8")

    with pytest.raises(ValueError, match="duplicate annotation request_id"):
        store.all()


def test_annotation_store_rejects_remove_without_timezone(tmp_path) -> None:
    store = ExternalPositionAnnotationStore(tmp_path / "annotations.json")

    with pytest.raises(ValueError, match="updated_at must include timezone"):
        store.remove(
            "external_pos_0123456789abcdef01234567",
            symbol="005930",
            updated_at="2026-07-30T09:20:30",
            request_id="annotation-request-1",
        )


def test_missing_annotation_returns_unattributed_review_without_invented_levels():
    review = review_external_position(
        _position(), annotation=None, evidence=_evidence(), snapshot_status="LIVE"
    )

    assert review.decision is PositionReviewDecision.REVIEW
    assert review.annotation_status == "UNATTRIBUTED"
    assert review.stop is None and review.target is None and review.r_multiple is None
    assert review.execution_authority == "ADVISORY_ONLY"
    assert "ANNOTATION_MISSING" in review.reason_codes


def test_stale_snapshot_or_evidence_blocks_directional_advice():
    snapshot_stale = review_external_position(
        _position(), annotation=_annotation(), evidence=_evidence(), snapshot_status="STALE"
    )
    evidence_stale = review_external_position(
        _position(), annotation=_annotation(), evidence=_evidence(EvidenceHealth.STALE),
        snapshot_status="LIVE",
    )

    assert snapshot_stale.decision is PositionReviewDecision.REVIEW
    assert snapshot_stale.stale_gate == "BLOCKED"
    assert "POSITION_SNAPSHOT_STALE" in snapshot_stale.reason_codes
    assert evidence_stale.decision is PositionReviewDecision.REVIEW
    assert evidence_stale.stale_gate == "BLOCKED"
    assert "INSTRUMENT_EVIDENCE_NOT_LIVE" in evidence_stale.reason_codes


def test_review_uses_only_operator_levels_for_hold_reduce_exit() -> None:
    hold = review_external_position(
        _position("72000"), annotation=_annotation(), evidence=_evidence(), snapshot_status="LIVE"
    )
    reduce = review_external_position(
        _position("81000"), annotation=_annotation(), evidence=_evidence(), snapshot_status="LIVE"
    )
    exit_review = review_external_position(
        _position("59000"), annotation=_annotation(), evidence=_evidence(), snapshot_status="LIVE"
    )

    assert hold.decision is PositionReviewDecision.HOLD
    assert reduce.decision is PositionReviewDecision.REDUCE
    assert exit_review.decision is PositionReviewDecision.EXIT
    assert hold.evidence_set_id == "evidence-1"
    assert hold.r_multiple == Decimal("1.399952000959980800383992320")
    for review in (hold, reduce, exit_review):
        payload = review.to_dict()
        assert payload["execution_authority"] == "ADVISORY_ONLY"
        assert not ({"quantity", "side", "order_type", "submit"} & payload.keys())


def test_symbol_or_position_identity_mismatch_fails_closed() -> None:
    try:
        review_external_position(
            _position(), annotation=_annotation(symbol="000660"),
            evidence=_evidence(), snapshot_status="LIVE",
        )
    except ValueError as exc:
        assert "symbol" in str(exc)
    else:
        raise AssertionError("annotation mismatch must fail")


def test_operator_annotation_command_upserts_and_removes_only_manual_external(tmp_path) -> None:
    row = {
        "position_id": "external_pos_0123456789abcdef01234567",
        "symbol": "005930",
        "ownership": "MANUAL_EXTERNAL",
        "_position_lane": "MANUAL_EXTERNAL",
    }
    event = submit_external_position_annotation(
        tmp_path,
        row=row,
        thesis="실적 개선 유지",
        strategy_tag="MANUAL_SWING",
        stop="60000",
        target=80000,
        horizon="2W",
        actor="desk",
        request_id="annotation-request-1",
        updated_at="2026-07-30T09:20:30+09:00",
    )
    store = ExternalPositionAnnotationStore(external_position_annotations_path(tmp_path))
    annotation = store.get(row["position_id"])

    assert event["action"] == "UPSERT"
    assert annotation is not None
    assert annotation.thesis == "실적 개선 유지"
    assert annotation.stop == Decimal("60000")
    assert annotation.target == Decimal("80000")
    assert submit_external_position_annotation(
        tmp_path,
        row=row,
        delete=True,
        actor="desk",
        request_id="annotation-request-2",
        updated_at="2026-07-30T09:21:30+09:00",
    )["action"] == "REMOVE"
    assert store.get(row["position_id"]) is None

    bot_row = dict(row, ownership="BOT_SHADOW", _position_lane="BOT_SHADOW")
    with pytest.raises(ValueError, match="MANUAL_EXTERNAL"):
        submit_external_position_annotation(
            tmp_path, row=bot_row, thesis="thesis", actor="desk"
        )


def test_operator_annotation_rejects_missing_thesis_and_unusable_levels(tmp_path) -> None:
    """빈 thesis·0/음수·비수치 손절은 저장 전에 거절한다(값 위장 금지 — 삭제는 delete=true 로만)."""
    row = {
        "position_id": "external_pos_0123456789abcdef01234567",
        "symbol": "005930",
        "ownership": "MANUAL_EXTERNAL",
        "_position_lane": "MANUAL_EXTERNAL",
    }
    with pytest.raises(ValueError, match="thesis is required"):
        submit_external_position_annotation(tmp_path, row=row, thesis="   ", actor="desk")
    with pytest.raises(ValueError, match="stop"):
        submit_external_position_annotation(
            tmp_path, row=row, thesis="보유", stop="0", actor="desk"
        )
    with pytest.raises(ValueError, match="target"):
        submit_external_position_annotation(
            tmp_path, row=row, thesis="보유", target="비싸면", actor="desk"
        )
    with pytest.raises(ValueError, match="1000 characters"):
        submit_external_position_annotation(
            tmp_path, row=row, thesis="가" * 1001, actor="desk"
        )
    assert not external_position_annotations_path(tmp_path).exists()
