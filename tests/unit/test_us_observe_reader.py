from __future__ import annotations

from datetime import UTC, datetime

from trade.shared.contracts.candidate_schema import CandidateGrade, DataQuality
from trade.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    RejectEvidence,
    ScanRunEvidence,
    SourceEvidence,
)

from dashboard.us_observe_reader import UsObserveReader
from us_trade.observe.us_candidate_writer import UsCandidateInput, write_us_candidate_file
from us_trade.observe.us_scout import UsScoutResult

_OK = DataQuality(status="OK", provider="yfinance", stale_symbols=())


def test_reader_rejects_wrong_schema_instead_of_projecting_it_live(tmp_path) -> None:
    path = tmp_path / "US_CLOSE_2026-08-05.json"
    path.write_text('{"schema_version":"wrong","candidates":[]}', encoding="utf-8")
    state = UsObserveReader(tmp_path).state(
        now=datetime(2026, 8, 5, 23, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["error"] and "계약" in state["error"]


def test_reader_does_not_expose_expired_candidate_as_available(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    state = UsObserveReader(tmp_path).state(
        # CLOSE 후보는 다음 거래일(2026-08-06) 20:00 ET까지 유효하다. 그 경계를 지난 21:00 ET.
        now=datetime(2026, 8, 7, 1, 0, tzinfo=UTC),
    )
    assert state["available"] is False
    assert state["expired"] is True
    assert "만료" in state["blank_reason"]


def _stamped_evidence(run_id: str) -> ScanRunEvidence:
    stamp = "2026-08-05T20:30:00+00:00"
    return ScanRunEvidence(
        scan_run_id=run_id,
        market="US",
        scan_profile="us_scan_v1",
        pit_cutoff=stamp,
        started_at=stamp,
        completed_at=stamp,
        generator_revision="git:test",
        universe_count=6164,
        filtered_count=2570,
        scout_count=1175,
        candidate_count=0,
        providers=(SourceEvidence(
            source="yfinance", revision="bars:yfinance:2026-08-05", as_of=stamp,
            health=EvidenceHealth.STALE, coverage=0.96,
            blank_reason="partial bar coverage: stale=196 missing_bars=4 failed_batches=0",
        ),),
        rejects=(RejectEvidence(stage="DATA_QUALITY", reason_code="STALE", count=196),),
    )


def test_reader_passes_scan_funnel_evidence_through_untouched(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=_OK, run_id="us-run-1",
        scan_run_evidence=_stamped_evidence("us-run-1"),
    )
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))

    assert state["scan_evidence_status"] == "VALID"
    assert state["scan_evidence_error"] is None
    evidence = state["scan_run_evidence"]
    # 국장 스트립이 읽는 키와 동일 계약 — 재계산·재이름 없이 그대로 통과한다.
    assert evidence["universe_count"] == 6164
    assert evidence["filtered_count"] == 2570
    assert evidence["scout_count"] == 1175
    assert evidence["candidate_count"] == 0
    assert evidence["scan_run_id"] == state["provenance"]["run_id"] == "us-run-1"
    assert evidence["providers"][0]["health"] == "STALE"
    assert evidence["providers"][0]["coverage"] == 0.96
    assert evidence["rejects"][0] == {
        "stage": "DATA_QUALITY", "reason_code": "STALE", "count": 196,
    }


def test_old_file_without_evidence_stays_readable_as_unsupported(tmp_path) -> None:
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE",
        data_quality=_OK,
    )
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))

    assert state["scan_run_evidence"] is None
    assert state["scan_evidence_status"] == "UNSUPPORTED"   # 없음을 0 으로 위장하지 않는다
    assert state["error"] is None


def test_offline_state_declares_evidence_unsupported(tmp_path) -> None:
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))
    assert state["available"] is False
    assert state["scan_run_evidence"] is None
    assert state["scan_evidence_status"] == "UNSUPPORTED"


# --------------------------------------------------------------------------- #
# S11-g: engine_votes 혼합 축(dict provenance + 문자열 태그) · 후보 등급 통과
# --------------------------------------------------------------------------- #
def _scored(symbol: str, votes: tuple) -> UsScoutResult:
    return UsScoutResult(
        symbol=symbol,
        context_score=70.0,
        intraday_score=50.0,
        swing_score=60.0,
        event_score=40.0,
        candidate_types=("SWING_TREND",),
        family_pctiles={"trend": 70.0},
        votes=votes,
    )


def test_reader_projects_string_tags_instead_of_dropping_them(tmp_path) -> None:
    """구 투영은 dict 만 통과시켜 태그를 조용히 버렸다 — 그러면 화면에서 사실이 사라진다."""
    write_us_candidate_file(
        [UsCandidateInput(
            result=_scored("AAPL", (
                {"engine": "US_MOMENTUM_12_1", "family": "trend", "pctile": 93.4},
                "COUNTER_TREND_LEADER",
                {"engine": "US_RESIDUAL_MOMENTUM", "family": "residual_momentum",
                 "pctile": 88.0, "tags": ["COUNTER_TREND_LEADER"]},
                "COUNTER_TREND_LEADER",   # 중복은 한 번만 투영한다
            )),
            capture_price=100.0, capture_volume=1000, bar_revision="rev",
            candidate_grade=CandidateGrade(
                grade="B",
                axes_hit=("CANDIDATE_TYPES", "LEADERSHIP"),
                axes_missing=("SCREENER_HIT", "SUPPORT_CONFLUENCE"),
            ),
        )],
        output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE", data_quality=_OK,
    )
    item = UsObserveReader(tmp_path).state(
        now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC)
    )["items"][0]

    assert item["tags"] == ["COUNTER_TREND_LEADER"]
    assert [v["engine"] for v in item["votes"]] == [
        "US_MOMENTUM_12_1", "US_RESIDUAL_MOMENTUM",
    ]
    assert item["candidate_grade"]["grade"] == "B"
    assert item["candidate_grade"]["axes_missing"] == ["SCREENER_HIT", "SUPPORT_CONFLUENCE"]


def test_reader_leaves_a_gradeless_old_row_as_none_not_c(tmp_path) -> None:
    write_us_candidate_file(
        [UsCandidateInput(
            result=_scored("MSFT", ()), capture_price=10.0, capture_volume=10,
            bar_revision="rev",
        )],
        output_dir=tmp_path, trading_date="2026-08-05", scan_mode="CLOSE", data_quality=_OK,
    )
    item = UsObserveReader(tmp_path).state(
        now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC)
    )["items"][0]
    assert item["candidate_grade"] is None
    assert item["tags"] == []


def test_reader_keys_identity_on_the_observation_day_not_the_target_session(tmp_path) -> None:
    """W1-fix: CLOSE 파일은 이름=관측일 · payload trading_date=대상 세션이라 둘을 그대로 비교하면
    identity 불일치로 미장 카드 전체가 offline 된다. 관측일 축으로 대조하고 둘 다 투영한다."""
    write_us_candidate_file(
        [], output_dir=tmp_path, trading_date="2026-09-04", scan_mode="CLOSE",
        data_quality=DataQuality(status="OK", provider="test", stale_symbols=()),
    )
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 9, 8, 12, 0, tzinfo=UTC))
    assert state["error"] is None
    assert state["available"] is True
    assert state["latest_file"] == "US_CLOSE_2026-09-04.json"
    assert state["trading_date"] == "2026-09-08"          # 이 후보를 쓸 세션
    assert state["observed_trading_date"] == "2026-09-04"  # 실제 스캔일


def test_reader_still_accepts_pre_fix_files_without_the_observed_key(tmp_path) -> None:
    """구 산출(관측일 == trading_date · 키 부재)도 identity 를 통과해야 한다."""
    from trade.shared.contracts.candidate_schema import (
        SCHEMA_VERSION,
        CandidateFile,
        Provenance,
    )
    from trade.shared.utils.atomic_json import write_json

    write_json(tmp_path / "US_CLOSE_2026-08-05.json", CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-08-05",
        market="US",
        scan_mode="CLOSE",
        created_at_utc="2026-08-05T20:30:00+00:00",
        expires_at="2026-08-06T20:00:00-04:00",
        data_quality=_OK,
        candidates=(),
        provenance=Provenance(run_id="old-run", generator="us_trade.observe.us_scan"),
    ).to_dict())
    state = UsObserveReader(tmp_path).state(now=datetime(2026, 8, 6, 12, 0, tzinfo=UTC))
    assert state["error"] is None
    assert state["trading_date"] == "2026-08-05"
    assert state["observed_trading_date"] == "2026-08-05"
