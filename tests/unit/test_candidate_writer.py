"""Tests for v3_discord/scanner/candidate_writer.py."""
import json
import typing

from stockbot.app.scan.candidate_writer import write_candidate_file
from stockbot.shared.contracts.candidate_schema import DataQuality, parse_candidate_file
from stockbot.shared.contracts.instrument_evidence import (
    CandidateEvidence,
    EvidenceHealth,
    ScanRunEvidence,
    SourceEvidence,
)
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    RankedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)


def _make_bar(symbol: str, market_cap: float = 500_000_000_000_000) -> BarData:
    return BarData(
        symbol=symbol,
        trading_date="2026-05-29",
        open=75000.0,
        high=76000.0,
        low=74000.0,
        close=75500.0,
        volume=2_000_000,
        market_cap_krw=market_cap,
        avg_volume_20=1_000_000.0,
        atr_14=1000.0,
        rvol=2.0,
        prior_high=76500.0,
        prior_low=73000.0,
        vwap=75300.0,
    )


def _make_ranked(symbol: str, rank: int, context_score: float = 65.0) -> RankedCandidate:
    bar = _make_bar(symbol)
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=60.0, rvol_score=20.0, level_proximity_score=40.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM", "INTRADAY_ORB"])
    votes = [SpecialistVote(
        engine_name="stub",
        family_scores={"volume": 60.0, "liquidity": 50.0},
        votes=["STUB_PHASE1"],
        key_levels={"support": 74500.0},
        activation_conditions=["rvol_confirm", "spread_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )]
    scored = ScoredCandidate(classified=classified, specialist_votes=votes)
    return RankedCandidate(
        scored=scored,
        rank=rank,
        context_score=context_score,
        intraday_potential_score=context_score + 2.0,
        swing_context_score=context_score - 5.0,
        engine_family_scores={"liquidity": 50.0, "volume": 60.0, "trend": 0.0, "level": 0.0,
                               "event": 0.0, "regime": 0.0, "risk": 70.0, "playbook": 0.0},
        engine_votes=["STUB_PHASE1"],
        key_levels={"support": 74500.0},
        activation_conditions=["rvol_confirm", "spread_ok"],
        risk_flags=[],
        allowed_playbooks=[],
    )


_DQ_OK = DataQuality(status="OK", provider="test", stale_symbols=())


def _write_path(*args, **kwargs):
    """write_candidate_file는 이제 CandidateWriteResult(path, written_count)를 반환(§5b-C).
    경로만 쓰는 기존 테스트용 얇은 어댑터."""
    return write_candidate_file(*args, **kwargs).path


class TestWriteCandidateFile:
    def test_preserves_scan_and_candidate_evidence_identity(self, tmp_path):
        scan_evidence = ScanRunEvidence(
            scan_run_id="scan-evidence-1",
            market="KR",
            scan_profile="premarket_daily",
            pit_cutoff="2026-05-29T00:00:00+00:00",
            started_at="2026-05-29T00:00:01+00:00",
            completed_at="2026-05-29T00:00:02+00:00",
            generator_revision="git:test",
            universe_count=1,
            filtered_count=1,
            scout_count=1,
            candidate_count=1,
            providers=(SourceEvidence(
                source="test",
                revision="fixture:v1",
                as_of="2026-05-29T00:00:00+00:00",
                health=EvidenceHealth.LIVE,
                coverage=1.0,
            ),),
        )
        candidate_evidence = CandidateEvidence(
            candidate_id="scan-evidence-1:005930",
            scan_run_id="scan-evidence-1",
            symbol="005930",
            market="KR",
            selection_rank=1,
            display_rank=1,
            origin="UNIVERSE_SCAN",
            pit_cutoff=scan_evidence.pit_cutoff,
            feature_revision="features:test",
            bar_revision="test:005930:2026-05-29",
        )

        ranked = _make_ranked("005930", 1)
        ranked.allowed_playbooks = ["SWING_BREAKOUT", "SWING_PULLBACK_BUY"]
        ranked.key_levels = {
            "support": 74500.0,
            "support_zone_lo": 74000.0,
            "support_zone_hi": 75000.0,
            "support_zone_count": 2,
            "resistance": 76000.0,
            "prior_high": 78000.0,
            "prior_low": 70000.0,
        }
        result = write_candidate_file(
            [ranked],
            "2026-05-29",
            "KR",
            "PREMARKET",
            _DQ_OK,
            tmp_path,
            run_id=scan_evidence.scan_run_id,
            scan_profile=scan_evidence.scan_profile,
            scan_run_evidence=scan_evidence,
            candidate_evidence_by_symbol={"005930": candidate_evidence},
        )

        parsed = parse_candidate_file(json.loads(result.path.read_text(encoding="utf-8")))
        assert parsed.scan_run_evidence == scan_evidence
        assert parsed.candidates[0].candidate_evidence == candidate_evidence
        match_set = parsed.candidates[0].scenario_match_set
        assert match_set is not None
        assert match_set.candidate_id == candidate_evidence.candidate_id
        assert match_set.evaluated_playbooks == ("SWING_BREAKOUT", "SWING_PULLBACK_BUY")
        assert len(match_set.outcomes) == 2

    def test_creates_file(self, tmp_path):
        ranked = [_make_ranked("005930", 1)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path
        )
        assert path.exists()
        assert path.name == "KR_INTRADAY_2026-05-29.json"

    def test_valid_schema(self, tmp_path):
        ranked = [_make_ranked("005930", 1), _make_ranked("000660", 2, 55.0)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        candidate_file = parse_candidate_file(raw)  # must not raise
        assert candidate_file.schema_version == "candidate.v1"
        assert len(candidate_file.candidates) == 2

    def test_top_n_limit(self, tmp_path):
        ranked = [_make_ranked(f"SYM{i}", i + 1) for i in range(15)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path, top_n=5
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert len(raw["candidates"]) == 5

    def test_rank_preserved(self, tmp_path):
        ranked = [_make_ranked("005930", 1, 80.0), _make_ranked("000660", 2, 60.0)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert raw["candidates"][0]["symbol"] == "005930"
        assert raw["candidates"][0]["rank"] == 1
        assert raw["candidates"][1]["rank"] == 2

    def test_creates_output_dir(self, tmp_path):
        nested = tmp_path / "a" / "b" / "c"
        ranked = [_make_ranked("005930", 1)]
        write_candidate_file(ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, nested)
        assert nested.exists()

    def test_data_quality_embedded(self, tmp_path):
        dq = DataQuality(status="WARN", provider="pykrx", stale_symbols=("TEST",))
        ranked = [_make_ranked("005930", 1)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", dq, tmp_path
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert raw["data_quality"]["status"] == "WARN"
        assert "TEST" in raw["data_quality"]["stale_symbols"]

    def test_no_forbidden_fields(self, tmp_path):
        ranked = [_make_ranked("005930", 1)]
        path = _write_path(
            ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        forbidden = {"action", "buy", "sell", "order_side", "trade_eligible"}
        for field in forbidden:
            assert field not in raw
        for c in raw["candidates"]:
            for field in forbidden:
                assert field not in c

    def test_atomic_write_no_tmp_leftover(self, tmp_path):
        ranked = [_make_ranked("005930", 1)]
        write_candidate_file(ranked, "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path)
        tmp_files = list(tmp_path.glob("*.tmp"))
        assert tmp_files == []

    def test_empty_ranked_writes_empty_candidates(self, tmp_path):
        path = _write_path(
            [], "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert raw["candidates"] == []


class TestProvenanceStamp:
    def test_explicit_run_id_round_trips(self, tmp_path):
        path = _write_path(
            [_make_ranked("005930", 1)], "2026-05-29", "KR", "INTRADAY",
            _DQ_OK, tmp_path, run_id="trace999",
        )
        cf = parse_candidate_file(json.loads(path.read_text(encoding="utf-8")))
        assert cf.provenance is not None
        assert cf.provenance.run_id == "trace999"
        assert cf.provenance.generator == "stockbot.app.scan.scan_runner"

    def test_auto_run_id_when_omitted(self, tmp_path):
        path = _write_path(
            [_make_ranked("005930", 1)], "2026-05-29", "KR", "INTRADAY",
            _DQ_OK, tmp_path,
        )
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert "provenance" in raw
        # auto-generated short run_id (uuid4 hex[:12])
        assert len(raw["provenance"]["run_id"]) == 12

    def test_provenance_is_not_a_trade_signal(self, tmp_path):
        # provenance is observability only — must never smuggle directional fields
        path = _write_path(
            [_make_ranked("005930", 1)], "2026-05-29", "KR", "INTRADAY",
            _DQ_OK, tmp_path, run_id="t1",
        )
        prov = json.loads(path.read_text(encoding="utf-8"))["provenance"]
        forbidden = {"action", "buy", "sell", "order_side", "trade_eligible"}
        assert forbidden.isdisjoint(prov.keys())

    def test_scan_profile_stamped_when_given(self, tmp_path):
        # SCAN-2: scan_profile is stamped into the file (canonical identity) while the
        # FILENAME still keys on scan_mode (profile-keyed filename deferred to slice B).
        path = _write_path(
            [_make_ranked("005930", 1)], "2026-05-29", "KR", "CLOSE",
            _DQ_OK, tmp_path, scan_profile="nxt_after",
        )
        assert path.name == "KR_CLOSE_2026-05-29.json"  # filename unchanged (scan_mode)
        cf = parse_candidate_file(json.loads(path.read_text(encoding="utf-8")))
        assert cf.scan_profile == "nxt_after"  # but profile identity is in the file

    def test_scan_profile_omitted_when_none(self, tmp_path):
        # On-demand /scan (no profile) writes no scan_profile key — backward compatible.
        path = _write_path(
            [_make_ranked("005930", 1)], "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path,
        )
        assert "scan_profile" not in json.loads(path.read_text(encoding="utf-8"))


class TestWhitelistQuarantine:
    """Codex #3: 비화이트리스트 값 후보는 quarantine(skip)+다음으로 채움. self-validate hard-fail."""

    def test_invalid_playbook_quarantines_candidate(self, tmp_path):
        good = _make_ranked("GOOD", 1)
        bad = _make_ranked("BAD", 2)
        bad.allowed_playbooks = ["NOT_A_REAL_PLAYBOOK"]  # 화이트리스트 위반
        write_candidate_file([good, bad], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        data = json.loads((tmp_path / "KR_PREMARKET_2026-06-02.json").read_text(encoding="utf-8"))
        symbols = {c["symbol"] for c in data["candidates"]}
        assert "GOOD" in symbols
        assert "BAD" not in symbols  # 조용한 drop 아닌 quarantine

    def test_invalid_risk_flag_quarantines_candidate(self, tmp_path):
        good = _make_ranked("GOOD", 1)
        bad = _make_ranked("BAD", 2)
        bad.risk_flags = ["made_up_flag"]  # risk control 침묵 약화 방지 → 후보 제외
        write_candidate_file([good, bad], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        data = json.loads((tmp_path / "KR_PREMARKET_2026-06-02.json").read_text(encoding="utf-8"))
        assert {c["symbol"] for c in data["candidates"]} == {"GOOD"}

    def test_quarantine_fills_top_n_from_next_ranked(self, tmp_path):
        r1 = _make_ranked("R1", 1)
        r2 = _make_ranked("R2", 2)
        r2.activation_conditions = ["bogus_condition"]  # quarantine
        r3 = _make_ranked("R3", 3)
        write_candidate_file([r1, r2, r3], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2)
        data = json.loads((tmp_path / "KR_PREMARKET_2026-06-02.json").read_text(encoding="utf-8"))
        # top_n=2: R2 quarantine → R1,R3로 채움
        assert {c["symbol"] for c in data["candidates"]} == {"R1", "R3"}

    def test_valid_whitelist_values_preserved(self, tmp_path):
        r = _make_ranked("V", 1)
        r.allowed_playbooks = ["SWING_BREAKOUT"]
        r.activation_conditions = ["level_respect", "rvol_confirm"]
        r.risk_flags = ["low_liquidity"]
        write_candidate_file([r], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        data = json.loads((tmp_path / "KR_PREMARKET_2026-06-02.json").read_text(encoding="utf-8"))
        c = data["candidates"][0]
        assert c["allowed_playbooks"] == ["SWING_BREAKOUT"]
        assert set(c["activation_required"]) == {"level_respect", "rvol_confirm"}
        assert c["risk_flags"] == ["low_liquidity"]


class TestS5EntryStrategyAlignment:
    """S5(G5): SCREENER primary 는 언더레이 playbook 기하로 entry_strategy 재유도 → 라벨/기하 정합."""

    def _entry_strategy(self, tmp_path, r) -> str | None:
        write_candidate_file([r], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        data = json.loads((tmp_path / "KR_PREMARKET_2026-06-02.json").read_text(encoding="utf-8"))
        return data["candidates"][0].get("entry_strategy")

    def test_screener_primary_realigned_to_underlay_playbook(self, tmp_path):
        from stockbot.strategies.labels import derive_entry_strategy_v0
        from stockbot.strategies.ranking.screeners import SCREENER_SEPA_STAGE2
        r = _make_ranked("005930", 1)
        r.scan_strategy = SCREENER_SEPA_STAGE2       # seed = BREAKOUT_WAIT
        r.entry_strategy = "BREAKOUT_WAIT"           # ranker 가 SCREENER seed 로 채운 값
        r.allowed_playbooks = ["SWING_PULLBACK_BUY"]  # 언더레이 = PULLBACK → SUPPORT_WAIT
        expected = derive_entry_strategy_v0(("SWING_PULLBACK_BUY",))
        assert expected == "SUPPORT_WAIT"             # 분열 확인(seed BREAKOUT_WAIT ≠ 기하)
        assert self._entry_strategy(tmp_path, r) == expected  # 재유도되어 기하 정합

    def test_non_screener_primary_unchanged(self, tmp_path):
        # scan_strategy 가 playbook(비 SCREENER) 이면 재유도 안 함 — ranker 라벨 그대로(고의 오값 보존).
        r = _make_ranked("005930", 1)
        r.scan_strategy = "SWING_PULLBACK_BUY"
        r.entry_strategy = "BREAKOUT_WAIT"           # 고의 divergent 값
        r.allowed_playbooks = ["SWING_PULLBACK_BUY"]
        assert self._entry_strategy(tmp_path, r) == "BREAKOUT_WAIT"  # 무변경

    def test_screener_primary_no_grant_falls_back(self, tmp_path):
        from stockbot.strategies.ranking.screeners import SCREENER_SEPA_STAGE2
        r = _make_ranked("005930", 1)
        r.scan_strategy = SCREENER_SEPA_STAGE2
        r.entry_strategy = "BREAKOUT_WAIT"
        r.allowed_playbooks = []                      # 진입권한 없음 → 재유도 불가 → seed 유지
        assert self._entry_strategy(tmp_path, r) == "BREAKOUT_WAIT"


class TestPlaybookLevels:
    """audit 2026-06-10 M1: thesis-짝 레벨이 파일까지 흐르고, bar 백필은 안 받는다."""

    def test_paired_levels_flow_to_file(self, tmp_path):
        import json

        ranked = _make_ranked("005930", 1)
        ranked.allowed_playbooks = ["SWING_PULLBACK_BUY"]
        ranked.playbook_levels = {"SWING_PULLBACK_BUY": {"support": 74800.0}}
        path = _write_path(ranked := [ranked], "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))
        pl = raw["candidates"][0]["playbook_levels"]["SWING_PULLBACK_BUY"]
        assert pl == {"support": 74800.0}
        # 짝 레벨엔 bar 백필 없음(prior_high/vwap 미주입 = thesis 순수성), flat엔 백필 존재
        assert "prior_high" not in pl and "vwap" not in pl
        assert raw["candidates"][0]["key_levels"]["prior_high"] == 76500.0

    def test_paired_levels_for_unlisted_playbook_dropped(self, tmp_path):
        import json

        ranked = _make_ranked("005930", 1)
        ranked.allowed_playbooks = ["SWING_PULLBACK_BUY"]
        # allowed에 없는 playbook의 짝 레벨은 파일에 싣지 않는다(스키마 계약: subset-of-allowed)
        ranked.playbook_levels = {
            "SWING_PULLBACK_BUY": {"support": 74800.0},
            "SWING_BREAKOUT": {"resistance": 76000.0},
        }
        path = _write_path([ranked], "2026-05-29", "KR", "INTRADAY", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert list(raw["candidates"][0]["playbook_levels"]) == ["SWING_PULLBACK_BUY"]


# ---------------------------------------------------------------------------
# market_cap_krw stamping (audit 2026-06-10 M4)
# ---------------------------------------------------------------------------

class TestMarketCapStamping:
    def test_bar_market_cap_stamped_on_item(self, tmp_path):
        ranked = _make_ranked("005930", 1)  # _make_bar default cap = 500조
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        cf = parse_candidate_file(json.loads(path.read_text(encoding="utf-8")))
        assert cf.candidates[0].market_cap_krw == 500_000_000_000_000

    def test_invalid_bar_cap_omitted_as_none(self, tmp_path):
        # 비-KRX 소스(분봉/테스트 bar)의 0 시총은 날조 금지 → None(파일에서 omit)
        ranked = _make_ranked("005930", 1)
        ranked.scored.classified.scout.bar.market_cap_krw = 0.0
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert "market_cap_krw" not in raw["candidates"][0]
        assert parse_candidate_file(raw).candidates[0].market_cap_krw is None

    def test_bar_capture_price_volume_stamped_on_item(self, tmp_path):
        # DASH-2b: 스캔 순간 bar의 close/volume이 후보에 포착 사실값으로 스탬프된다.
        ranked = _make_ranked("005930", 1)  # _make_bar default close=75500, volume=2_000_000
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        item = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0]
        assert item.capture_price == 75500.0
        assert item.capture_volume == 2_000_000

    def test_bar_board_stamped_on_item(self, tmp_path):
        # 안 B: bar.board(페치 서브마켓 사실값)가 CandidateItem.board 로 전파된다.
        ranked = _make_ranked("035720", 1)
        ranked.scored.classified.scout.bar.board = "KOSDAQ"
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        item = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0]
        assert item.board == "KOSDAQ"

    def test_board_absent_omitted_byte_identical(self, tmp_path):
        # board 미상(테스트 bar 기본 = None)은 파일에서 omit(구파일 byte-동일).
        ranked = _make_ranked("005930", 1)  # _make_bar default board=None
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert "board" not in raw["candidates"][0]
        assert parse_candidate_file(raw).candidates[0].board is None

    def test_invalid_board_value_omitted_as_none(self, tmp_path):
        # 화이트리스트 밖 board(비-KR/손상 bar)는 None 으로 정직 강등 — 후보 전체 quarantine 방지.
        ranked = _make_ranked("005930", 1)
        ranked.scored.classified.scout.bar.board = "NASDAQ"
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))
        assert "board" not in raw["candidates"][0]
        assert parse_candidate_file(raw).candidates[0].board is None


# ---------------------------------------------------------------------------
# S3 / A-2-6 confluence zone 전파 — ranker가 flat key_levels에 stamp한 zone이 파일까지 살아남는가.
# (지지/저항 zone 모두. writer가 KeyLevels 필드를 누락하면 측정축이 파일에서 사라지는 회귀 핀.)
# ---------------------------------------------------------------------------

class TestConfluenceZonePropagation:
    def _ranked_with_zones(self, symbol: str) -> RankedCandidate:
        import dataclasses
        base = _make_ranked(symbol, 1)
        return dataclasses.replace(base, key_levels={
            "support": 74500.0,
            "support_zone_lo": 74000.0, "support_zone_hi": 74600.0, "support_zone_count": 2,
            "resistance_zone_lo": 76200.0, "resistance_zone_hi": 76900.0, "resistance_zone_count": 3,
            # 매물대(overhead_supply_engine stamp) — 전파 누락 시 측정축 소실(Codex MF-4 회귀 핀)
            "supply_zone_lo": 77000.0, "supply_zone_hi": 77800.0, "supply_zone_strength": 0.22,
            # 상한가(limit_up_engine stamp) — 전파 회귀 핀
            "limit_up_price": 78000.0,
        })

    def test_both_zones_survive_to_file(self, tmp_path):
        ranked = self._ranked_with_zones("005930")
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        kl = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0].key_levels
        assert (kl.support_zone_lo, kl.support_zone_hi, kl.support_zone_count) == (74000.0, 74600.0, 2)
        assert (kl.resistance_zone_lo, kl.resistance_zone_hi, kl.resistance_zone_count) == (
            76200.0, 76900.0, 3)
        # 매물대도 파일까지 살아남는다(전파 회귀 핀)
        assert (kl.supply_zone_lo, kl.supply_zone_hi, kl.supply_zone_strength) == (77000.0, 77800.0, 0.22)
        # 상한가도 파일까지 살아남는다(전파 회귀 핀)
        assert kl.limit_up_price == 78000.0

    def test_no_zone_keys_when_absent(self, tmp_path):
        # zone 미stamp 후보(기본 _make_ranked) → 파일 key_levels에 zone 키 미출현(byte-동일).
        ranked = _make_ranked("005930", 1)
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        kl = json.loads(path.read_text(encoding="utf-8"))["candidates"][0]["key_levels"]
        assert "support_zone_lo" not in kl
        assert "resistance_zone_lo" not in kl
        assert "supply_zone_lo" not in kl
        assert "limit_up_price" not in kl


class TestMultiTfLevelPropagation:
    """멀티TF 네임스페이스 레벨(L-1~L-3, 검수 F1) 전파 회귀 핀 — supply_zone 선례 동형.

    weekly/ma/fibonacci_levels_engine 이 stamp 한 네임스페이스 키가 파일까지 살아남고(누락 시 L-6
    병합기 원료가 파일에서 소실), 미방출 시 파일에 키가 아예 안 나타난다(구파일 byte-동일). plain
    support/resistance 는 이 필드들에 의해 절대 변하지 않는다(trade-inert — 어댑터 계약은
    test_multitf_level_adapters 가 핀).
    """

    _MTF: typing.ClassVar[dict[str, float]] = {
        "weekly_support": 71000.0, "weekly_resistance": 79000.0,
        "ma_support": 74800.0, "ma_resistance": 76100.0,
        "fib_support": 74200.0, "fib_resistance": 77500.0,
    }

    def test_namespaced_levels_survive_to_file(self, tmp_path):
        import dataclasses
        base = _make_ranked("005930", 1)
        ranked = dataclasses.replace(base, key_levels={"support": 74500.0, **self._MTF})
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        kl = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0].key_levels
        assert (kl.weekly_support, kl.weekly_resistance) == (71000.0, 79000.0)
        assert (kl.ma_support, kl.ma_resistance) == (74800.0, 76100.0)
        assert (kl.fib_support, kl.fib_resistance) == (74200.0, 77500.0)
        # plain support 는 네임스페이스 레벨과 무관하게 원값 그대로(trade-inert 핀)
        assert kl.support == 74500.0

    def test_no_namespaced_keys_when_absent(self, tmp_path):
        ranked = _make_ranked("005930", 1)
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        kl = json.loads(path.read_text(encoding="utf-8"))["candidates"][0]["key_levels"]
        for key in self._MTF:
            assert key not in kl


class TestWriteResultCount:
    """§5b-C: write_candidate_file이 CandidateWriteResult(path, written_count)를 반환해
    orchestrator가 ScanReport.candidate_count='파일 기록 수'를 진실되게 채운다. quarantine∧thin-ranked
    시 written_count < min(len(ranked), top_n)(pre-write 추정)."""

    def test_written_count_equals_file_count(self, tmp_path):
        ranked = [_make_ranked(f"S{i}", i + 1) for i in range(3)]
        result = write_candidate_file(
            ranked, "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        assert result.written_count == 2
        data = json.loads(result.path.read_text(encoding="utf-8"))
        assert len(data["candidates"]) == result.written_count

    def test_written_count_lt_estimate_on_quarantine_thin_ranked(self, tmp_path):
        # §5b-C 재현: quarantine 후 backfill할 ranked가 없음 → written_count(1) < min(len=2, top_n=2).
        r1 = _make_ranked("R1", 1)
        r2 = _make_ranked("R2", 2)
        r2.activation_conditions = ["bogus_condition"]  # quarantine, R3 없음=backfill 불가
        result = write_candidate_file(
            [r1, r2], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        assert result.written_count == 1
        assert result.written_count < min(2, 2)  # pre-write accepted 추정보다 적음
        data = json.loads(result.path.read_text(encoding="utf-8"))
        assert len(data["candidates"]) == result.written_count  # 계약: count==파일 후보 수
        assert {c["symbol"] for c in data["candidates"]} == {"R1"}

    def test_written_symbols_matches_file_and_backfill(self, tmp_path):
        # §5b-C2 (F 등록부 항목 '5'): written_symbols = 파일 기록 심볼(기록 순서). quarantine drop 후
        # backfill 된 심볼도 실제 written set에 정확히 반영(위치 top_n:와 어긋날 수 있음).
        r1 = _make_ranked("R1", 1)
        r2 = _make_ranked("R2", 2)
        r3 = _make_ranked("R3", 3)
        r2.activation_conditions = ["bogus_condition"]  # 위치 2 quarantine → R3가 backfill
        result = write_candidate_file(
            [r1, r2, r3], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        assert result.written_symbols == ("R1", "R3")   # 위치 [:2]=(R1,R2) 아님
        data = json.loads(result.path.read_text(encoding="utf-8"))
        assert tuple(c["symbol"] for c in data["candidates"]) == result.written_symbols


def _make_seed_ranked(symbol: str, rank: int) -> RankedCandidate:
    """WATCHLIST_SEED 태그를 engine_votes 에 실은 seed-origin ranked 후보(S2-1).

    orchestrator 의 _watchlist_seed_vote 가 실제로 실어 candidate_ranker 가 engine_votes 로 흘리는
    provenance 태그를 직접 재현한다(리터럴 아님·정의 모듈 import)."""
    import dataclasses

    from stockbot.scenario.watchlist import WATCHLIST_SEED_TAG

    base = _make_ranked(symbol, rank)
    return dataclasses.replace(base, engine_votes=[*base.engine_votes, WATCHLIST_SEED_TAG])


class TestWatchlistSeedRidesOutsideTopN:
    """S2-1: WATCHLIST_SEED 태그 후보는 top_n 카운트 밖 가산 슬롯 — top_n 포화 시에도 절단되지 않고
    candidate 파일에 항상 실린다(무음 절단 → 큐레이션 last_seen 미터치 → stale 오제거 연쇄 방지).
    universe 선택은 seed 유무와 무관하게 byte-identical(universe 가 ranked_for_write 앞에 위치)."""

    def test_seed_survives_saturated_top_n(self, tmp_path):
        # 재현 케이스: top_n=2, universe 2 + seed 1. orchestrator 순서(universe 먼저, seed 뒤).
        universe = [_make_ranked("U0", 1), _make_ranked("U1", 2)]
        seed = [_make_seed_ranked("SEED0", 3)]
        result = write_candidate_file(
            [*universe, *seed], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        data = json.loads(result.path.read_text(encoding="utf-8"))
        syms = {c["symbol"] for c in data["candidates"]}
        assert syms == {"U0", "U1", "SEED0"}          # seed 포함 3건(top_n=2 밖 가산)
        assert result.written_count == 3

    def test_universe_selection_unchanged_by_trailing_seed(self, tmp_path):
        # universe 초과분은 여전히 절단되나 seed 는 살아남는다: universe 3(top_n=2 → U0,U1) + seed 1.
        universe = [_make_ranked("U0", 1), _make_ranked("U1", 2), _make_ranked("U2", 3)]
        seed = [_make_seed_ranked("SEED0", 4)]
        result = write_candidate_file(
            [*universe, *seed], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        data = json.loads(result.path.read_text(encoding="utf-8"))
        syms = {c["symbol"] for c in data["candidates"]}
        assert syms == {"U0", "U1", "SEED0"}          # U2 절단(universe top_n=2), seed 잔존

    def test_no_seed_byte_identical_top_n(self, tmp_path):
        # seed 없으면 종전 절단과 완전 동일(top_n=2 → 앞 2건).
        ranked = [_make_ranked(f"U{i}", i + 1) for i in range(5)]
        result = write_candidate_file(
            ranked, "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path, top_n=2
        )
        assert result.written_symbols == ("U0", "U1")
        assert result.written_count == 2


class TestStructuralScenarioAndLadder:
    """S0D S1/S2/S3: generic 구조 시나리오 탈종속 + 후보 사다리 적재(scanner-side·trade-inert).

    _make_ranked 기본 후보 = allowed_playbooks=[] (playbook 없음·archetype None) → generic 지지-눌림
    시나리오와 사다리 좌표가 이 경로에서 산출된다. 진입은 여전히 트레이더 몫(격리 유지)."""

    def _ranked_with_supports(self, symbol: str) -> RankedCandidate:
        import dataclasses
        # 기본 bar close 75500·atr 1000. 아래에 멀티TF 지지 다수(generic·사다리 원료), 위에 저항(target).
        base = _make_ranked(symbol, 1)
        return dataclasses.replace(base, key_levels={
            "support": 74500.0,
            "support_zone_lo": 74000.0, "support_zone_hi": 74600.0, "support_zone_count": 2,
            "weekly_support": 72000.0, "ma_support": 73500.0,
            "vp_poc": 73000.0, "vp_vah": 73800.0, "vp_val": 72500.0,  # vp_* all-or-nothing 계약
            "resistance_zone_lo": 76200.0, "resistance_zone_hi": 76900.0, "resistance_zone_count": 3,
            "prior_high": 77500.0, "limit_up_price": 98000.0,
        })

    def test_generic_scenario_filled_for_playbookless_candidate(self, tmp_path):
        ranked = self._ranked_with_supports("005930")
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        item = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0]
        assert item.allowed_playbooks == ()            # playbook 없음(진입 격리 대상)
        assert item.scenario_basis == "structure_generic"
        assert item.scenario_entry is not None and item.scenario_entry <= 75500.0
        assert item.scenario_stop is not None and item.scenario_stop < item.scenario_entry

    def test_ladder_legs_equal_trader_place_dynamic_ladder(self, tmp_path):
        """후보 leg1/leg2 == 트레이더 place_dynamic_ladder(동일 입력·impulse=None) — 이원화 0 증명."""
        from stockbot.scenario.trade_plan import place_dynamic_ladder
        from stockbot.structure.level_map import build_structures_below

        ranked = self._ranked_with_supports("005930")
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        item = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0]
        assert item.ladder_leg1 is not None and item.ladder_leg2 is not None
        assert item.ladder_leg1 > item.ladder_leg2  # strict 내림차순(place_dynamic_ladder 불변식)
        # 동일 입력으로 트레이더 순수함수 직접 호출 → 동일 좌표(anchor = scenario_entry).
        anchor = item.scenario_entry
        placement = place_dynamic_ladder(
            anchor=anchor,
            structures_below=build_structures_below(item.key_levels, anchor=anchor),
            atr=1000.0, impulse=None,
        )
        assert placement is not None
        assert item.ladder_leg1 == placement.leg1
        assert item.ladder_leg2 == placement.leg2
        assert item.ladder_leg_source == placement.leg2_source
        # impulse=None → invalidation 없음(사다리 좌표만·honest).
        assert placement.invalidation_price is None

    def test_generic_scenario_uses_bar_backfilled_levels(self, tmp_path):
        """기본 _make_ranked: key_levels={support:74500} + bar prior_high 76500 백필. price(close) 75500.
        price 아래 지지(74500) → generic 진입 앵커 산출·prior_high 76500(백필) 저항 → target·rr 성립.
        generic 경로가 백필된 레벨까지 정확히 소비함을 실증(멀티TF 병합 SSOT)."""
        ranked = _make_ranked("005930", 1)  # key_levels={"support": 74500.0}
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        item = parse_candidate_file(json.loads(path.read_text(encoding="utf-8"))).candidates[0]
        assert item.scenario_basis == "structure_generic"
        assert item.scenario_entry is not None and item.scenario_entry <= 75500.0
        assert item.scenario_target is not None and item.scenario_target > item.scenario_entry

    def test_ladder_keys_omitted_when_no_structure_below_anchor(self, tmp_path):
        """anchor(=generic 진입 앵커) 아래 구조 레벨 전무 + impulse None → place_dynamic_ladder None →
        ladder_* 키 미출현(구파일 byte-동일·honest). vwap 백필/prior_low 를 제거해 anchor 아래 존이 0이
        되도록 구성.

        W3-2 주의(§3-J 이중 좌표계·W3-5 스코프): ATR 이 있으면 존폭 하한이 단일 지지(75000)를 밴드화해
        anchor(=존 hi)가 지지 위로 올라가고, 그 지지가 anchor 아래 raw 구조로 재등장해 ladder leg 가
        생긴다(존=widened / structures_below=raw 좌표 불일치). 이 omission 경로를 정직하게 격리하려면
        widening 이 발동하지 않는 **ATR 부재**(atr_14=None — atr 없는 종목의 실제 프로덕션 케이스)로 둔다:
        anchor 가 지지 점(75000)에 일치 → structures_below(75000)=[](strict <) → 무-ladder honest 보존."""
        import dataclasses
        base = _make_ranked("005930", 1)
        # 단일 지지(75000)만 price(75500) 아래에 두고, bar 백필 레벨(prior_low/vwap/prior_high)은 전부
        # price 위로 밀어 below 존이 안 되게 한다. atr_14=None → W3-2 존폭 하한 미발동(honest 점 존) →
        # anchor = 75000(유일 below 존·점) → structures_below(75000) = [] → place_dynamic_ladder(impulse
        # None·below 0) None → ladder_* 키 미출현.
        bar = dataclasses.replace(base.scored.classified.scout.bar,
                                  prior_low=75600.0, vwap=75700.0, prior_high=76500.0,
                                  atr_14=None)
        scout = dataclasses.replace(base.scored.classified.scout, bar=bar)
        classified = dataclasses.replace(base.scored.classified, scout=scout)
        scored = dataclasses.replace(base.scored, classified=classified)
        ranked = dataclasses.replace(base, scored=scored, key_levels={"support": 75000.0})
        path = _write_path([ranked], "2026-06-02", "KR", "PREMARKET", _DQ_OK, tmp_path)
        raw = json.loads(path.read_text(encoding="utf-8"))["candidates"][0]
        assert "ladder_leg1" not in raw
        assert "ladder_leg2" not in raw and "ladder_leg_source" not in raw


# ---------------------------------------------------------------------------
# ApproachFacts 조립 (W3-4): 각 재료 유/무 분기표 + omit-when-empty byte-parity
# ---------------------------------------------------------------------------
from stockbot.app.scan.candidate_writer import (  # noqa: E402
    _build_approach_facts,
    _to_candidate_item,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels  # noqa: E402


def _ranked_for_af(
    *, rvol=2.0, atr=1000.0, close=75500.0, buy_strength=None
) -> RankedCandidate:
    r = _make_ranked("005930", 1)
    r.scored.classified.scout.bar.rvol = rvol
    r.scored.classified.scout.bar.atr_14 = atr
    r.scored.classified.scout.bar.close = close
    if buy_strength is not None:
        r.scored.specialist_votes.append(
            SpecialistVote(
                engine_name="intraday_measurement",
                family_scores={},
                votes=[],
                key_levels={},
                activation_conditions=[],
                risk_flags=[],
                allowed_playbooks=[],
                raw_factors={"buy_strength_pct": buy_strength},
            )
        )
    return r


class TestApproachFactsAssembly:
    """_build_approach_facts 순수 분기표 — 각 재료 유/무 → honest-None."""

    def test_all_materials_present(self):
        r = _ranked_for_af(buy_strength=63.4)
        kl = KeyLevels(support=74500.0, resistance=77000.0)
        af = _build_approach_facts(r, kl)
        assert af.rvol == 2.0
        assert af.buy_strength_pct == 63.4
        # nearest = min(|75500-74500|, |75500-77000|)/1000 = min(1.0, 1.5) = 1.0
        assert af.nearest_level_dist_atr == 1.0

    def test_rvol_invalid_is_none(self):
        af = _build_approach_facts(_ranked_for_af(rvol=float("nan")), KeyLevels())
        assert af.rvol is None

    def test_rvol_zero_kept(self):
        af = _build_approach_facts(_ranked_for_af(rvol=0.0), KeyLevels())
        assert af.rvol == 0.0

    def test_buy_strength_absent_is_none(self):
        af = _build_approach_facts(_ranked_for_af(buy_strength=None), KeyLevels())
        assert af.buy_strength_pct is None

    def test_buy_strength_out_of_range_ignored(self):
        # raw_factors 오염값(>100)은 채택 안 함(honest-None).
        af = _build_approach_facts(_ranked_for_af(buy_strength=150.0), KeyLevels())
        assert af.buy_strength_pct is None

    def test_no_levels_nearest_none(self):
        af = _build_approach_facts(_ranked_for_af(), KeyLevels())
        assert af.nearest_level_dist_atr is None

    def test_atr_invalid_nearest_none(self):
        r = _ranked_for_af(atr=0.0)
        af = _build_approach_facts(r, KeyLevels(support=74500.0))
        assert af.nearest_level_dist_atr is None

    def test_only_resistance_present(self):
        r = _ranked_for_af(close=76000.0)
        af = _build_approach_facts(r, KeyLevels(resistance=77000.0))
        assert af.nearest_level_dist_atr == 1.0  # |76000-77000|/1000

    def test_written_candidate_carries_rvol_fact(self):
        # 통합: 실제 후보 조립 경로에 approach_facts 가 실린다(bar.rvol 항상 가용).
        item, _split = _to_candidate_item(_ranked_for_af())
        assert item is not None
        assert item.approach_facts.rvol == 2.0
        assert "approach_facts" in item.to_dict()

    def test_all_materials_absent_omits_block(self):
        # 재료 전무(rvol NaN·레벨 없음·체결강도 없음) → 블록 생략 = fact 외 byte-parity.
        r = _ranked_for_af(rvol=float("nan"))
        # ranker key_levels 에서 support 제거(플레인 레벨 부재).
        r.key_levels = {}
        item, _split = _to_candidate_item(r)
        assert item is not None
        assert item.approach_facts.to_dict() == {}
        assert "approach_facts" not in item.to_dict()


class TestCandidateGradeStamp:
    """후보 등급(DK-18 S7(b))이 랭커 → writer → 파일 → 파서까지 관통하는지(생산자만 만들고 끝 금지)."""

    def test_grade_reaches_the_written_file_and_parses_back(self, tmp_path):
        from stockbot.shared.contracts.candidate_schema import CandidateGrade

        r = _make_ranked("005930", 1)
        r.candidate_grade = CandidateGrade(
            grade="B", axes_hit=("SCREENER_HIT", "CANDIDATE_TYPES"),
            axes_missing=("LEADERSHIP",),
        )
        path = _write_path([r], "2026-05-29", "KR", "PREMARKET", _DQ_OK, tmp_path)
        payload = json.loads(path.read_text(encoding="utf-8"))
        block = payload["candidates"][0]["candidate_grade"]
        assert block["grade"] == "B"
        assert block["axes_missing"] == ["LEADERSHIP"]
        assert block["measurement_contract"]["horizon_days"] == 21
        parsed = parse_candidate_file(payload).candidates[0].candidate_grade
        assert parsed is not None and parsed.grade == "B"

    def test_absent_grade_keeps_the_file_byte_identical(self, tmp_path):
        r = _make_ranked("005930", 1)
        assert r.candidate_grade is None
        path = _write_path([r], "2026-05-29", "KR", "PREMARKET", _DQ_OK, tmp_path)
        payload = json.loads(path.read_text(encoding="utf-8"))
        assert "candidate_grade" not in payload["candidates"][0]

    def test_grade_does_not_leak_into_trade_fields(self, tmp_path):
        """등급을 바꿔도 후보 계약의 나머지 전부가 동일해야 한다(진입 계약 무접촉)."""
        from stockbot.shared.contracts.candidate_schema import CandidateGrade

        def _payload(grade: str | None) -> dict:
            r = _make_ranked("005930", 1)
            if grade is not None:
                r.candidate_grade = CandidateGrade(grade=grade)
            out = tmp_path / grade if grade else tmp_path / "none"
            out.mkdir()
            path = _write_path([r], "2026-05-29", "KR", "PREMARKET", _DQ_OK, out)
            return json.loads(path.read_text(encoding="utf-8"))["candidates"][0]

        a = _payload("A")
        c = _payload("C")
        assert a["candidate_grade"]["grade"] != c["candidate_grade"]["grade"]
        assert {k: v for k, v in a.items() if k != "candidate_grade"} == (
            {k: v for k, v in c.items() if k != "candidate_grade"}
        )
