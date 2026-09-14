"""eod_review_brief(SH-8.3 장마감 로컬 LLM 매매 회고) — 조립·스키마 검증·환각 차단·fingerprint 캐시.

E2E 조립은 ShadowBook(실 청산 경로)이 쓴 ``trade_events-<date>.jsonl`` 을 그대로 읽는다(mock 0 —
test_shadow_trade_summary.py 동형 패턴). 실제 원장 정합은 별도로 07-21 파일을 그대로 fixture 화한
``test_real_ledger_2026_07_21_assembles_one_closed_trade`` 로 고정한다(라이브 파일 직독 아님 — retention
압축/회전에 흔들리지 않는 회귀 고정).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.measurement.eod_review_brief import refresh_eod_review_brief
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-07-21T01:00:00+00:00"
_NOW = datetime(2026, 7, 21, 1, 0, 0, tzinfo=UTC)
_RUN = "counterfactual-20260721010000-ab12"
_DATE = "2026-07-21"


def _cand(symbol="005930", *, stop=70000.0, playbook="INTRADAY_ORB") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=stop,
    )


def _snap(symbol="005930", *, price=72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _partition_with_one_loss(tmp_path, *, symbol="005930"):
    """1건 stop-out 손절(실 청산 경로) → <tmp>/counterfactual/trade_events-2026-07-21.jsonl."""
    ledger = tmp_path / "ledger"
    log_dir = ledger / "counterfactual"
    log_dir.mkdir(parents=True)
    book = ShadowBook(log_dir, run_id=_RUN, session_date=_DATE)
    book.consider_entry(_cand(symbol=symbol), _snap(symbol, price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage(symbol, _snap(symbol, price=69000.0), now=_NOW)  # 69000<stop 70000 → stop_hit
    return ledger


def _verdict_dir(tmp_path, payload) -> tuple:
    learning = tmp_path / "learning"
    vdir = learning / "verdict_reports"
    vdir.mkdir(parents=True)
    if payload is not None:
        (vdir / f"KR_eod_{_DATE}.json").write_text(json.dumps(payload), encoding="utf-8")
    return vdir


_VERDICT = {
    "label": "KR_eod_test",
    "total_rejects": 100, "missed_rejects": 12, "good_rejects": 30,
    "per_gate": [{"gate": "universe_filter", "is_hard": True, "blocked_count": 80,
                  "missed_count": 10, "recoverable_missed_per_100_admitted": 5.0}],
}


def test_generates_review_and_caches_fingerprint(tmp_path):
    ledger = _partition_with_one_loss(tmp_path)
    vdir = _verdict_dir(tmp_path, _VERDICT)
    out_dir = tmp_path / "eod_review"
    calls: list[str] = []

    def gen(model, facts):
        calls.append(model)
        assert facts["당일_청산_요약"]["청산_건수"] == 1
        assert facts["당일_청산_거래"][0]["symbol"] == "005930"
        assert facts["거절_코호트"]["결측률"] == 0.12
        return {
            "today_review": "오늘 1건 손절(005930) — 계획된 stop 이탈로 정상 청산.",
            "self_critique": "진입 사이징이 컨빅션 대비 다소 컸다.",
            "owner_asks": [{"area": "전략", "what": "손절폭이 넓다", "evidence": "005930 net_r 손실",
                            "severity": 0.4}],
            "caveats": "표본 1건 — 잠정 판단.",
        }

    b = refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                  date_str=_DATE, generate_fn=gen)
    assert b is not None
    assert b["trade_count"] == 1
    assert "005930" in b["today_review"]
    assert b["owner_asks"][0]["area"] == "전략" and b["owner_asks"][0]["severity"] == 0.4
    assert (out_dir / f"KR_eod_review_{_DATE}.json").exists()

    # 같은 입력 재실행 = LLM 재호출 0(fingerprint 캐시)
    b2 = refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                   date_str=_DATE, generate_fn=gen)
    assert b2 == b
    assert len(calls) == 1


def test_ollama_call_uses_json_schema_not_syntax_only_json(tmp_path, monkeypatch):
    from stockbot.learning.measurement import eod_review_brief

    ledger = _partition_with_one_loss(tmp_path)
    vdir = _verdict_dir(tmp_path, _VERDICT)
    seen: dict = {}

    class Response:
        def raise_for_status(self):
            return None

        def json(self):
            return {"message": {"content": json.dumps({
                "today_review": "오늘 1건 손절(005930).",
                "self_critique": "사이징이 컸다.",
                "owner_asks": [{"area": "전략", "what": "손절폭", "evidence": "net_r 손실",
                                "severity": 0.4}],
                "caveats": "표본 1건.",
            }, ensure_ascii=False)}}

    def fake_post(url, json=None, timeout=None):
        seen.update(json)
        return Response()

    monkeypatch.setattr(eod_review_brief.httpx, "post", fake_post)
    brief = refresh_eod_review_brief(
        tmp_path / "eod_review", ledger / "counterfactual", vdir,
        date_str=_DATE, generate_fn=eod_review_brief._default_generate,
    )

    schema = seen["format"]
    assert schema["type"] == "object"
    assert set(schema["required"]) == {
        "today_review", "self_critique", "owner_asks", "caveats",
    }
    ask = schema["properties"]["owner_asks"]
    assert ask["maxItems"] == 6
    assert ask["items"]["properties"]["area"]["enum"] == ["데이터", "운영", "전략", "코드"]
    assert ask["items"]["properties"]["severity"] == {
        "type": "number", "minimum": 0.0, "maximum": 1.0,
    }
    assert brief is not None and brief["owner_asks"][0]["area"] == "전략"


def test_zero_closed_trades_is_honest_blank_no_llm_call(tmp_path):
    ledger = tmp_path / "ledger"
    (ledger / "counterfactual").mkdir(parents=True)
    vdir = _verdict_dir(tmp_path, _VERDICT)
    out_dir = tmp_path / "eod_review"
    calls: list[str] = []

    def gen(model, facts):
        calls.append(model)
        return {"today_review": "이건 절대 호출되면 안 된다"}

    b = refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                  date_str=_DATE, generate_fn=gen)
    assert b is not None
    assert b["trade_count"] == 0
    assert b["today_review"] == "" and b["self_critique"] == ""
    assert "0건" in b["caveats"]
    assert calls == []  # 표본 부족 = LLM 미호출(과일반화 방지)


def test_hallucinated_symbol_drops_whole_brief(tmp_path):
    ledger = _partition_with_one_loss(tmp_path, symbol="005930")
    vdir = _verdict_dir(tmp_path, None)
    out_dir = tmp_path / "eod_review"

    def gen(model, facts):
        return {
            "today_review": "오늘 000660 이 크게 올랐다(입력에 없는 종목 발명).",
            "self_critique": "괜찮았다.",
            "owner_asks": [],
            "caveats": "c",
        }

    b = refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                  date_str=_DATE, generate_fn=gen)
    assert b is None  # 환각 종목코드 → 전체 폐기(구 리포트도 없어 None)
    assert not (out_dir / f"KR_eod_review_{_DATE}.json").exists()


def test_owner_ask_invalid_area_and_severity_dropped_item_only(tmp_path):
    ledger = _partition_with_one_loss(tmp_path)
    vdir = _verdict_dir(tmp_path, None)
    out_dir = tmp_path / "eod_review"

    def gen(model, facts):
        return {
            "today_review": "복기.",
            "self_critique": "회고.",
            "owner_asks": [
                {"area": "코드", "what": "버그 A", "evidence": "e1", "severity": 0.9},
                {"area": "존재하지않는영역", "what": "무효", "evidence": "e2", "severity": 0.5},
                {"area": "데이터", "what": "결측", "evidence": "e3", "severity": 7.0},  # 범위 밖
            ],
            "caveats": "c",
        }

    b = refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                  date_str=_DATE, generate_fn=gen)
    assert b is not None
    assert len(b["owner_asks"]) == 1
    assert b["owner_asks"][0]["area"] == "코드"


def test_generator_exception_fail_soft_no_raise(tmp_path):
    ledger = _partition_with_one_loss(tmp_path)
    vdir = _verdict_dir(tmp_path, None)
    out_dir = tmp_path / "eod_review"

    def boom(model, facts):
        raise RuntimeError("ollama down")

    assert refresh_eod_review_brief(out_dir, ledger / "counterfactual", vdir,
                                     date_str=_DATE, generate_fn=boom) is None
    assert not (out_dir / f"KR_eod_review_{_DATE}.json").exists()


def test_illegal_output_keeps_prior_cached_report(tmp_path):
    ledger = _partition_with_one_loss(tmp_path)
    vdir = _verdict_dir(tmp_path, None)
    out_dir = tmp_path / "eod_review"

    ok = refresh_eod_review_brief(
        out_dir, ledger / "counterfactual", vdir, date_str=_DATE,
        generate_fn=lambda m, f: {"today_review": "정상 리뷰.", "self_critique": "s.",
                                   "owner_asks": [], "caveats": "c"},
    )
    assert ok is not None and ok["today_review"] == "정상 리뷰."

    # verdict 파일을 바꿔 fingerprint 를 변경(같은 입력 캐시 히트 회피) 후 스키마 밖 출력 주입.
    (vdir / f"KR_eod_{_DATE}.json").write_text(json.dumps(_VERDICT), encoding="utf-8")
    kept = refresh_eod_review_brief(
        out_dir, ledger / "counterfactual", vdir, date_str=_DATE,
        generate_fn=lambda m, f: "그냥 문자열(스키마 밖)",
    )
    assert kept is not None and kept["today_review"] == "정상 리뷰."


def test_real_ledger_2026_07_21_assembles_one_closed_trade(tmp_path):
    """실제 07-21 원장(BREAKEVEN_STOP_HIT 1건)의 고정 스냅샷 — 라이브 파일 직독 아님(retention-안전)."""
    from stockbot.learning.measurement.eod_review_brief import _closed_trades_for_date

    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    real = (
        "/Users/ljm/STOCKBOT_V3/data/ledger/counterfactual/trade_events-2026-07-21.jsonl"
    )
    import shutil
    from pathlib import Path

    src = Path(real)
    if not src.exists():
        import pytest
        pytest.skip("실 원장 파일 부재(다른 환경) — 이 테스트는 로컬 검증용 고정 스냅샷")
    shutil.copy(src, log_dir / "trade_events-2026-07-21.jsonl")

    closed, malformed = _closed_trades_for_date(log_dir, "2026-07-21")
    assert malformed == 0
    assert len(closed) == 1
    t = closed[0]
    assert t.entry.symbol == "413630"
    assert t.outcome.exit_reason.value == "BREAKEVEN_STOP_HIT"
    assert round(t.outcome.pnl.realized_net_pnl_krw, 2) == -7879.30
