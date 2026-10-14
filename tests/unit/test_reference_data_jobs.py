"""참조 데이터 생산자(`scripts/ops/data_jobs/*`) — 계약 행동만(무네트워크 · tmp_path).

* 지평 점수·슬리브 저장본 = legacy `/api/stock/analysis` 가 요청 때 계산하던 값과 같다(같은 함수·같은 인자).
* 수급: 정산 전 날짜는 저장하지 않는다 · 가집계는 정규장 안에서만 · 미장은 "수급"을 만들지 않는다(FINRA 별도 축).
* 사전: ETF/ETP 가 들어가고, 실패한 시장은 직전 블록을 그 기준일로 유지하며, 못 찾은 종목은 이름을 짓지 않는다.
* 섹터 ETF: 이름이 확인되지 않은 코드는 싣지 않는다 · 주식 아닌 구성 행은 뺀다 · 전 펀드 실패면 직전 파일 유지.
* 시가 갭: 개장 뒤 캡처 거부 · lake 가 세션을 빠뜨린 곳에는 목표값을 만들지 않는다 · 모델은 null.
"""
from __future__ import annotations

import importlib.util
import io
import json
import sys
import zipfile
from datetime import UTC, date, datetime
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
_FIXTURE_ANALYSES = _REPO / "rust" / "stock-host" / "tests" / "fixtures" / "analysis" / "sources" / "company_analysis"


def _load(name: str):
    if str(_JOBS) not in sys.path:
        sys.path.insert(0, str(_JOBS))
    spec = importlib.util.spec_from_file_location(f"refdata_job_{name}", _JOBS / f"{name}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module  # dataclasses resolve annotations through sys.modules
    spec.loader.exec_module(module)
    return module


analysis_scores = _load("analysis_scores")
investor_flow = _load("investor_flow")
symbol_dictionary = _load("symbol_dictionary")
sector_etf_holdings = _load("sector_etf_holdings")
open_gap_series = _load("open_gap_series")
tag_edge = _load("tag_edge")
screen_inputs = _load("screen_inputs")


# ── 투자자 수급 ─────────────────────────────────────────────────────────────

def test_score_regeneration_preserves_both_receipts_and_the_original_analysis(tmp_path: Path) -> None:
    from stockbot.shared.analysis_lake import score_documents, score_history, store_score_documents
    from stockbot.shared.paths import analysis_lake_dir
    raw = (_FIXTURE_ANALYSES / "KR_005930.json").read_bytes()
    before = bytes(raw)
    old = analysis_scores.score_document(raw, datetime(2026, 9, 30, tzinfo=UTC), "old-formula")
    new = analysis_scores.score_document(raw, datetime(2026, 10, 1, tzinfo=UTC), "new-formula")
    lake = analysis_lake_dir(tmp_path / "observe")
    old_text, new_text = json.dumps(old, ensure_ascii=False), json.dumps(new, ensure_ascii=False)
    store_score_documents(lake, "KR", [old_text], writer="test-score-history")
    store_score_documents(lake, "KR", [new_text], writer="test-score-history")
    assert score_documents(lake, "KR")["005930"] == new_text
    assert score_history(lake, "KR", "005930") == [old_text, new_text]
    assert old["analysis"]["file_sha256"] == new["analysis"]["file_sha256"]
    assert raw == before
    assert not (tmp_path / "observe" / "company_analysis_scores").exists()


def test_financial_policy_refresh_keeps_score_formula_and_old_receipt(tmp_path, monkeypatch):
    from stockbot.shared.analysis_lake import score_documents, score_history, store_score_documents
    from stockbot.shared.paths import analysis_lake_dir
    from tests.unit._analysis_lake import store_raw_analysis

    raw = (_FIXTURE_ANALYSES / "KR_005930.json").read_bytes()
    store_raw_analysis(tmp_path / "observe", "KR", "005930", json.loads(raw))
    original = analysis_scores.stored_analyses(tmp_path, "KR")[0][1]
    moment = datetime(2026, 10, 1, tzinfo=UTC)
    old = analysis_scores.score_document(original, moment, analysis_scores.formula_revision())
    old.pop("financial_comparison")
    old.pop("financial_comparison_revision")
    lake = analysis_lake_dir(tmp_path / "observe")
    old_text = json.dumps(old, ensure_ascii=False)
    old_wire = json.loads(old_text)
    store_score_documents(lake, "KR", [old_text], writer="fixture-old-financial-policy")
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lambda _: None) == {"005930": "written"}
    new = json.loads(score_documents(lake, "KR")["005930"])
    assert new["formula_revision"] == old["formula_revision"]
    assert new["horizon_decision_scores"] == old["horizon_decision_scores"]
    assert new["investment_sleeves"] == old_wire["investment_sleeves"]
    assert old_text in score_history(lake, "KR", "005930")
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lambda _: None) == {"005930": "skipped"}
    monkeypatch.setattr(analysis_scores, "financial_comparison_revision", lambda: "b" * 64)
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lambda _: None) == {"005930": "written"}


def test_the_request_peer_cache_scores_as_a_full_read_and_rereads_only_what_was_written(tmp_path):
    """요청형 분석 감시 루프의 동료 캐시(``PeerCache``): 동료 요약과 그 순서가 전체를 새로 읽은 것과 같고, 그래서 판정
    (``metric_evaluations``)도 같다 — 정본 문서는 들지 않는다(메모리 인벤토리 #8). 세대가 그대로면 다시 읽지 않고,
    다른 쓰기(이 프로세스든 배치든)가 오면 바뀐 정본만 다시 읽어 같은 값이 된다."""
    from tests.unit._analysis_lake import store_raw_analysis

    base = json.loads((_FIXTURE_ANALYSES / "KR_005930.json").read_bytes())
    observe = tmp_path / "observe"

    def store(symbol: str, scale: float) -> None:
        doc = json.loads(json.dumps(base))
        doc["identity"] = {**doc["identity"], "symbol": symbol}
        doc.pop("analysis_id", None)
        for section in ("valuation", "derived_metrics"):
            block = doc.get(section)
            for key, value in list(block.items() if isinstance(block, dict) else []):
                if isinstance(value, (int, float)) and not isinstance(value, bool):
                    block[key] = value * scale
        store_raw_analysis(observe, "KR", symbol, doc)

    for i, symbol in enumerate(["000660", "005930", "035420", "051910"]):
        store(symbol, 1.0 + i / 10)

    def full() -> tuple[list, list]:
        items = analysis_scores.stored_analyses(tmp_path, "KR")
        return items, analysis_scores.market_peers(items)

    def same_as_full(cache) -> None:
        _, peers = cache.peers(tmp_path, "KR")
        items, want_peers = full()
        assert peers == want_peers
        for item in items:
            assert analysis_scores.evaluate_metrics(item.raw, peers) == analysis_scores.evaluate_metrics(
                item.raw, want_peers), item.name

    cache = analysis_scores.PeerCache()
    same_as_full(cache)
    same_as_full(cache)
    assert (cache.full_reads, cache.partial_reads) == (1, 0), "an unchanged lake is not read again"

    store("035420", 3.0)  # a changed analysis
    store("068270", 0.5)  # a new instrument
    same_as_full(cache)
    assert (cache.full_reads, cache.partial_reads) == (1, 1), "only what was written is read again"
    _, peers = cache.peers(tmp_path, "KR")
    assert [peer.symbol for peer in peers] == ["000660", "005930", "035420", "051910", "068270"]


def test_scores_read_the_documents_laid_over_stage_1_and_a_new_stage_1_rereads_all(tmp_path, monkeypatch):
    """채점 입력은 1단 위에 겹친 문서(``analysis_lake.merged_texts`` = ``stockcore.analysis_merged``)다: 점수 문서의
    ``file_sha256`` 은 저장된 심층 원문의 지문(데스크 ``_source_document_sha256``), ``document_sha256`` 은 채점한 겹친
    문서의 것. 1단 스냅숏 열쇠가 바뀌면 동료 캐시는 전체를 다시 읽고, 1단 행을 읽지 못한 종목은 사유와 함께 실패한다.
    (겹치기 자체는 Rust ``read::merge_deep`` 의 시험 — 여기서는 그 결과를 표지로 흉내 낸다.)"""
    import hashlib

    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir
    from tests.unit._analysis_lake import store_raw_analysis

    base = json.loads((_FIXTURE_ANALYSES / "KR_005930.json").read_bytes())
    store_raw_analysis(tmp_path / "observe", "KR", "005930", base)
    stage1 = {"key": "2026-10-13:1:1:1", "refuse": False}

    def merged_texts(lake, market, texts):
        rows = []
        for symbol, text in texts:
            if stage1["refuse"]:
                rows.append((symbol, None, "1단 분석 행을 읽지 못함 — test"))
                continue
            doc = json.loads(text)
            doc["missing_capabilities"] = [*doc.get("missing_capabilities", []), f"stage1:{stage1['key']}"]
            rows.append((symbol, json.dumps(doc, ensure_ascii=False), None))
        return stage1["key"], rows

    monkeypatch.setattr(analysis_lake, "merged_texts", merged_texts)
    monkeypatch.setattr(analysis_lake, "stage1_key", lambda lake, market: stage1["key"])
    stored_text = analysis_lake.deep_texts(analysis_lake_dir(tmp_path / "observe"), "KR")[0][1]

    [item] = analysis_scores.stored_analyses(tmp_path, "KR")
    assert item.source_sha256 == hashlib.sha256(stored_text.encode("utf-8")).hexdigest()
    assert "stage1:2026-10-13:1:1:1" in json.loads(item.raw)["missing_capabilities"]
    document = analysis_scores.score_document(
        item.raw, datetime(2026, 10, 14, tzinfo=UTC), "f", source_sha256=item.source_sha256)
    assert document["analysis"]["file_sha256"] == item.source_sha256
    assert document["analysis"]["document_sha256"] == hashlib.sha256(item.raw).hexdigest()

    cache = analysis_scores.PeerCache()
    cache.peers(tmp_path, "KR")
    cache.peers(tmp_path, "KR")
    assert (cache.full_reads, cache.partial_reads) == (1, 0)
    stage1["key"] = "2026-10-14:1:1:1"  # a new stage-1 run: every merged document changed
    used, [peer] = cache.peers(tmp_path, "KR")
    assert cache.full_reads == 2
    assert (used, peer.symbol) == ("2026-10-14:1:1:1", "005930")

    moment = datetime(2026, 10, 14, tzinfo=UTC)
    lines: list[str] = []
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lines.append) == {"005930": "written"}
    # The scored document is the one laid over the current stage 1, read for that instrument alone.
    [current] = analysis_scores.stored_analyses(tmp_path, "KR")
    assert "stage1:2026-10-14:1:1:1" in json.loads(current.raw)["missing_capabilities"]
    scored = json.loads(analysis_lake.score_documents(analysis_lake_dir(tmp_path / "observe"), "KR")["005930"])
    assert scored["analysis"]["document_sha256"] == hashlib.sha256(current.raw).hexdigest()
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lines.append) == {"005930": "skipped"}
    stage1["key"], stage1["refuse"] = "2026-10-15:1:1:1", True
    assert analysis_scores.score_symbols(tmp_path, "KR", ["005930"], now=moment, log=lines.append) == {"005930": "failed"}
    assert any("1단 위에 겹치지 못함 — 1단 분석 행을 읽지 못함" in line for line in lines)


def _day(date: str, foreign: int, inst: int) -> dict:
    return {
        "stck_bsop_date": date.replace("-", ""), "stck_clpr": "70000", "acml_vol": "1", "acml_tr_pbmn": "1",
        "frgn_ntby_qty": str(foreign), "frgn_ntby_tr_pbmn": "1", "orgn_ntby_qty": str(inst), "orgn_ntby_tr_pbmn": "1",
    }


class _Kis:
    def __init__(self) -> None:
        self.calls: list[str] = []

    def get(self, path: str, tr_id: str, params: dict) -> dict:
        self.calls.append(tr_id)
        days = [_day("2026-09-01", 10, 1), _day("2026-09-02", 20, 2), _day("2026-09-03", 30, 3)]
        if tr_id == "FHPTJ04040000":
            return {"rt_cd": "0", "output": days}
        if tr_id == "FHPTJ04160001":
            return {"rt_cd": "0", "output2": list(reversed(days))}
        if tr_id == "HHPTJ04160200":
            return {"rt_cd": "0", "output2": [{"bsop_hour_gb": "1", "frgn_fake_ntby_qty": "5", "orgn_fake_ntby_qty": "", "sum_fake_ntby_qty": "5"}]}
        raise AssertionError(tr_id)

    def query(self, *, tr_id: str, path: str, params: dict) -> dict:
        return self.get(path, tr_id, params)


def test_an_unsettled_session_never_reaches_the_flow_files(tmp_path: Path) -> None:
    # 2026-09-03 15:40 KST — the session closed but the 150-minute settle has not passed.
    now = datetime(2026, 9, 3, 6, 40, tzinfo=UTC)
    kis = _Kis()
    rc = investor_flow.main(["--market", "KR", "--data-root", str(tmp_path), "--symbols", "005930"], client=kis, now=now)
    assert rc == 0
    # 종목 일별은 정본 investor_flows 데이터셋이 맡는다(DAT-29 ③) — 이 단계는 종목 TR 을 부르지도, 쓰지도 않는다.
    assert "FHPTJ04160001" not in kis.calls
    assert not (tmp_path / "observe" / "investor_flow" / "KR" / "005930.json").exists()
    market = json.loads((tmp_path / "observe" / "investor_flow" / "KR_market.json").read_text(encoding="utf-8"))
    assert all(r["date"] <= "2026-09-02" for b in market["boards"] for r in b["rows"])
    assert market["qty_unit_verified"] is False  # 시장 TR 단위는 실측 전


def test_the_intraday_estimate_is_taken_only_inside_the_session(tmp_path: Path) -> None:
    kis = _Kis()
    evening = datetime(2026, 9, 3, 10, 0, tzinfo=UTC)  # 19:00 KST
    assert investor_flow.main(["--market", "KR", "--phase", "intraday", "--data-root", str(tmp_path), "--symbols", "005930"], client=kis, now=evening) == 0
    assert kis.calls == []
    assert not (tmp_path / "observe" / "investor_flow" / "KR" / "005930.json").exists()
    morning = datetime(2026, 9, 3, 2, 0, tzinfo=UTC)  # 11:00 KST
    assert investor_flow.main(["--market", "KR", "--phase", "intraday", "--data-root", str(tmp_path), "--symbols", "005930"], client=kis, now=morning) == 0
    doc = json.loads((tmp_path / "observe" / "investor_flow" / "KR" / "005930.json").read_text(encoding="utf-8"))
    assert doc["intraday_estimate"]["session_date"] == "2026-09-03"
    assert "확정치 아님" in doc["intraday_estimate"]["basis"]
    assert doc["intraday_estimate"]["rows"] == [{"slot": "1", "foreign_qty": 5.0, "institution_qty": None, "sum_qty": 5.0}]


def _flow_log(data_root: Path) -> str:
    return "\n".join(p.read_text(encoding="utf-8") for p in (data_root / "state" / "logs" / "investor_flow").glob("KR-*.log"))


def test_the_kr_flow_job_reads_the_same_default_key_file_as_the_other_data_jobs() -> None:
    # 2026-09-27~10-02: the scheduled task passed no --env-file and the default was empty, so every
    # run failed for want of KIS_QUOTE_*. The default is now the file the _common jobs read.
    default = Path(investor_flow.build_parser().parse_args(["--market", "KR"]).env_file)
    assert default == _REPO / "env" / "trade.env"


@pytest.mark.parametrize("env_text", [None, "DART_API_KEY=x\n"])
def test_a_missing_quote_credential_exits_one_with_its_reason(tmp_path: Path, monkeypatch, env_text) -> None:
    for name in ("KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"):
        monkeypatch.delenv(name, raising=False)
    env_file = tmp_path / "trade.env"
    if env_text is not None:
        env_file.write_text(env_text, encoding="utf-8")
    data_root = tmp_path / "data"
    now = datetime(2026, 9, 3, 10, 0, tzinfo=UTC)
    rc = investor_flow.main(["--market", "KR", "--data-root", str(data_root), "--env-file", str(env_file)], now=now)
    assert rc == 1
    log = _flow_log(data_root)
    assert ("시세 키 파일이 없다" if env_text is None else "KIS quote 키 변수 부재") in log
    assert log.rstrip().endswith("exit=1")  # the wrapper masks the process code; the log does not
    assert not (data_root / "observe" / "investor_flow").exists()


def test_the_us_axis_is_finra_short_volume_never_flows(tmp_path: Path) -> None:
    from stockbot.markets.us.sources.finra_short import parse_regsho_daily_all

    text = "Date|Symbol|ShortVolume|ShortExemptVolume|TotalVolume|Market\n20260902|NVDA|40|0|100|Q\n20260902|OTHER|1|0|10|Q\n"
    now = datetime(2026, 9, 3, 0, 0, tzinfo=UTC)
    rc = investor_flow.main(
        ["--market", "US", "--data-root", str(tmp_path)],
        finra_fetch=lambda _date: parse_regsho_daily_all(text), now=now,
        runner_universe=lambda: (None, ["NVDA"]),
    )
    assert rc == 0
    doc = json.loads((tmp_path / "us" / "observe" / "finra_short_volume" / "US_2026-09-02.json").read_text(encoding="utf-8"))
    assert doc["rows"] == {"NVDA": [40.0, 0.0, 100.0]}
    assert doc["totals"]["short_ratio"] == pytest.approx(0.4)
    assert "투자자 유형별 순매수가 아니다" in doc["basis"]
    with pytest.raises(ValueError):
        parse_regsho_daily_all(text + "20260903|NVDA|1|0|2|Q\n")


# ── 종목명 사전 ─────────────────────────────────────────────────────────────


def _mst(rows: list[tuple[str, str, str]], tail: int) -> bytes:
    lines = [code.ljust(9).encode() + b" " * 12 + name.encode("cp949") + group.encode() + b"0" * (tail - 2) for code, name, group in rows]
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr("x.mst", b"\n".join(lines) + b"\n")
    return buffer.getvalue()


def _dictionary_deps(now: datetime, *, us_fails: bool = False):
    from stockbot.markets.kr.sources.kis_sector_master import MASTER_URLS
    from stockbot.markets.us.sources.kis_us_symbol_master import KisUsSymbolName

    zips = {
        MASTER_URLS["KOSPI"]: _mst([("005930", "삼성전자", "ST"), ("069500", "KODEX 200", "EF")], 227),
        MASTER_URLS["KOSDAQ"]: _mst([("247540", "에코프로비엠", "ST")], 221),
    }
    names = {"TSLL": KisUsSymbolName("TSLL", "테슬라 2배", "DIREXION TSLA 2X", "NASDAQ", "3")}

    def us_names(types: frozenset[str]):
        if us_fails:
            raise OSError("download failed")
        return {s: i for s, i in names.items() if i.security_type in types}

    return symbol_dictionary.Deps(
        get_bytes=lambda url: zips[url], us_names=us_names, now=lambda: now,
        runner_universe=lambda: ("u@1", ["TSLL", "ZZZZ"]),
    )


def test_the_dictionary_names_etfs_and_never_invents_a_name(tmp_path: Path) -> None:
    now = datetime(2026, 9, 27, tzinfo=UTC)
    args = ["--data-root", str(tmp_path), "--no-legacy-caches"]
    assert symbol_dictionary.main(args, deps=_dictionary_deps(now)) == 0
    doc = json.loads((tmp_path / "state" / "symbol_dictionary.json").read_text(encoding="utf-8"))
    assert doc["markets"]["KR"]["rows"]["069500"] == ["KODEX 200", None, "KOSPI", "ETF"]
    assert doc["markets"]["US"]["rows"]["TSLL"][3] == "ETP"
    assert [(u["symbol"], u["source"]) for u in doc["coverage"]["unresolved"]] == [("ZZZZ", "runner_universe")]
    # A failed market keeps the previous block with its own as-of — never an empty "fresh" one.
    later = datetime(2026, 9, 28, tzinfo=UTC)
    assert symbol_dictionary.main(args, deps=_dictionary_deps(later, us_fails=True)) == 3
    doc = json.loads((tmp_path / "state" / "symbol_dictionary.json").read_text(encoding="utf-8"))
    assert doc["markets"]["US"]["status"] == "STALE_KEPT"
    assert doc["markets"]["US"]["as_of"] == "2026-09-26"
    assert "TSLL" in doc["markets"]["US"]["rows"]


def test_the_masters_step_writes_the_product_documents_beside_the_scan_universe(
    tmp_path: Path,
) -> None:
    """ETF·ETN·ETP 는 ``etp_universe.v1`` 두 문서로 — symbol master 입력. 스캔 유니버스 문서에는 없다."""
    nasdaq = (
        "Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot Size|ETF|NextShares\n"
        "AAPL|Apple Inc. - Common Stock|Q|N|N|100|N|N\n"
        "QQQ|Invesco QQQ Trust, Series 1|Q|N|N|100|Y|N\n"
        "File Creation Time: 0927202608:46|||||||\n"
    )
    other = (
        "ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot Size|Test Issue|NASDAQ Symbol\n"
        "SPY|SPDR S&P 500 ETF Trust|P|SPY|Y|100|N|SPY\n"
        "File Creation Time: 0927202608:46||||||\n"
    )
    deps = _dictionary_deps(datetime(2026, 9, 27, tzinfo=UTC))
    deps.nasdaq_get = lambda url: nasdaq if "nasdaqlisted" in url else other
    symbol_dictionary.main(["--data-root", str(tmp_path)], deps=deps)

    state = tmp_path / "state"
    kr = json.loads((state / "kr_etp_master.json").read_text(encoding="utf-8"))
    assert [(r["symbol"], r["instrument_class"]) for r in kr["symbols"]] == [("069500", "ETF")]
    us = json.loads((state / "us_etp_master.json").read_text(encoding="utf-8"))
    assert [(r["symbol"], r["exchange"]) for r in us["symbols"]] == [("QQQ", "NASDAQ"), ("SPY", "ARCA")]
    scan = json.loads((state / "us_universe_master.json").read_text(encoding="utf-8"))
    assert [r["symbol"] for r in scan["symbols"]] == ["AAPL"]


# ── 섹터 ETF 편입 ───────────────────────────────────────────────────────────


def test_an_unverified_fund_code_is_not_published(tmp_path: Path) -> None:
    (tmp_path / "state").mkdir(parents=True)
    (tmp_path / "state" / "symbol_dictionary.json").write_text(json.dumps({
        "schema": "symbol_dictionary.v1",
        "markets": {"KR": {"rows": {
            "005930": ["삼성전자", None, "KOSPI", "STOCK"],
            "139260": ["TIGER 200IT", None, "KOSPI", "ETF"],
            "139270": ["TIGER 200 금융", None, "KOSPI", "ETF"],
        }}},
    }, ensure_ascii=False), encoding="utf-8")
    config = tmp_path / "funds.json"
    config.write_text(json.dumps({"funds": [
        {"code": "139260", "name_contains": "200 IT"},
        {"code": "139270", "name_contains": "200 IT"},
        {"code": "999999", "name_contains": "200 IT"},
    ]}, ensure_ascii=False), encoding="utf-8")

    def get(path: str, tr_id: str, params: dict) -> dict:
        assert tr_id == "FHKST121600C0"
        return {"output1": {"etf_cnfg_issu_cnt": "2"}, "output2": [
            {"stck_shrn_iscd": "005930", "hts_kor_isnm": "삼성전자", "etf_cnfg_issu_rlim": "30.1"},
            {"stck_shrn_iscd": "", "hts_kor_isnm": "원화예금", "etf_cnfg_issu_rlim": "0.2"},
        ]}

    now = datetime(2026, 9, 26, 10, tzinfo=UTC)
    rc = sector_etf_holdings.main(["--market", "KR", "--data-root", str(tmp_path), "--config", str(config)], client_get=get, now=now)
    assert rc == 3
    doc = json.loads((tmp_path / "state" / "kr_sector_etf_holdings.json").read_text(encoding="utf-8"))
    assert [f["fund_ticker"] for f in doc["funds"]] == ["139260"]
    assert doc["funds"][0]["holdings"] == [{"symbol": "005930", "name": "삼성전자", "weight_pct": 30.1}]
    assert doc["funds"][0]["excluded_rows"] == 1
    assert {r["fund_ticker"]: r["status"] for r in doc["receipts"]} == {"139260": "OK", "139270": "NAME_MISMATCH", "999999": "NAME_UNVERIFIED"}
    assert doc["decision_weight"] == 0.0

    def broken(path: str, tr_id: str, params: dict) -> dict:
        raise OSError("down")

    before = (tmp_path / "state" / "kr_sector_etf_holdings.json").read_bytes()
    assert sector_etf_holdings.main(["--market", "KR", "--data-root", str(tmp_path), "--config", str(config)], client_get=broken, now=now) == 2
    assert (tmp_path / "state" / "kr_sector_etf_holdings.json").read_bytes() == before


# ── 시가 갭 시계열 ──────────────────────────────────────────────────────────


def test_capture_after_the_open_is_refused(tmp_path: Path) -> None:
    after_open = datetime(2026, 9, 17, 0, 5, tzinfo=UTC)  # 09:05 KST
    rc = open_gap_series.main(["--phase", "capture", "--data-root", str(tmp_path)], now=after_open, fetch=lambda s: [])
    assert rc == 1
    assert not (tmp_path / "learning" / "open_gap" / "KR_features.jsonl").exists()


def test_label_skips_a_session_the_lake_missed_and_leaves_the_model_null(tmp_path: Path) -> None:
    before_open = datetime(2026, 9, 16, 23, 40, tzinfo=UTC)  # 2026-09-17 08:40 KST
    quotes = [{"symbol": "KORU", "current": 10.0, "prev_close": 9.5, "change_pct": 5.26, "market_time_utc": "2026-09-24T20:00:00+00:00"}]
    assert open_gap_series.main(["--phase", "capture", "--data-root", str(tmp_path)], now=before_open, fetch=lambda s: quotes) == 0

    def ts(day: str) -> int:
        return int(datetime.fromisoformat(f"{day}T00:00:00+00:00").timestamp() * 1e9)  # 09:00 KST label

    bars = {  # 09-16 is missing: 09-17's previous session per XKRX is 09-16, so no target from 09-15
        "2026-09": [
            {"instrument_id": "KOSPI", "ts_ns": ts("2026-09-14"), "open": 3000_00, "close": 3010_00, "price_scale": 2, "revision": 1},
            {"instrument_id": "KOSPI", "ts_ns": ts("2026-09-15"), "open": 3020_00, "close": 3030_00, "price_scale": 2, "revision": 1},
            {"instrument_id": "KOSPI", "ts_ns": ts("2026-09-15"), "open": 3021_00, "close": 3031_00, "price_scale": 2, "revision": 2},
            {"instrument_id": "KOSPI", "ts_ns": ts("2026-09-17"), "open": 3050_00, "close": 3060_00, "price_scale": 2, "revision": 1},
            {"instrument_id": "005930", "ts_ns": ts("2026-09-17"), "open": 1, "close": 1, "price_scale": 0, "revision": 1},
        ],
    }

    def read_bars(root: str, market: str, tf: str, date_iso: str) -> dict:
        return {"rows": bars.get(date_iso[:7], [])}

    after = datetime(2026, 9, 17, 10, tzinfo=UTC)
    assert open_gap_series.main(["--phase", "label", "--data-root", str(tmp_path)], now=after, read_bars=read_bars) == 0
    doc = json.loads((tmp_path / "learning" / "open_gap" / "KR_series.json").read_text(encoding="utf-8"))
    assert doc["rows"][0]["session_date"] == "2026-09-17"
    assert doc["rows"][0]["target"] is None
    history = {r["session_date"]: r for r in doc["target_history"]}
    assert history["2026-09-15"]["open"] == 3021.0  # the higher revision wins
    assert history["2026-09-15"]["prev_close"] == 3010.0
    assert "2026-09-17" not in history
    assert doc["model"] is None and doc["status"] == "COLLECTING"
    assert doc["complete_sessions"] == 0


def test_tag_edge_without_its_rust_binary_measures_nothing(tmp_path: Path) -> None:
    missing = tmp_path / "bin" / "stock-analysis.exe"
    rc = tag_edge.main(["--market", "KR", "--data-root", str(tmp_path), "--compute-bin", str(missing)])
    assert rc == 2
    log = next((tmp_path / "state" / "logs" / "tag_edge").glob("KR-*.log")).read_text(encoding="utf-8")
    assert "계산기 없음" in log
    assert not (tmp_path / "learning").exists() and not (tmp_path / "lake").exists()


@pytest.mark.skipif(sys.platform != "win32", reason="the stand-in binary is a .cmd script")
@pytest.mark.parametrize(("market", "exit_code", "expected"), [("US", 0, 0), ("KR", 3, 4), ("KR", 2, 2)])
def test_tag_edge_only_launches_the_rust_measurement(
    tmp_path: Path, market: str, exit_code: int, expected: int
) -> None:
    # A stand-in for `stock-analysis.exe`: echoes the arguments it was given and exits with `exit_code`.
    fake = tmp_path / "bin" / "stock-analysis.cmd"
    fake.parent.mkdir(parents=True)
    fake.write_text(f"@echo off\r\necho ARGS %*\r\nexit /b {exit_code}\r\n", encoding="ascii")
    state_a, state_b = tmp_path / "state-a", tmp_path / "state-b"
    rc = tag_edge.main([
        "--market", market, "--data-root", str(tmp_path / "data"), "--compute-bin", str(fake),
        "--runtime-state", str(state_a), "--runtime-state", str(state_b),
    ])
    assert rc == expected
    log = next((tmp_path / "data" / "state" / "logs" / "tag_edge").glob(f"{market}-*.log")).read_text(
        encoding="utf-8"
    )
    args_line = next(line for line in log.splitlines() if "ARGS" in line)
    assert f"tag-edge --market {market} --data-root {tmp_path / 'data'}" in args_line
    assert f"--runtime-state {state_a} --runtime-state {state_b}" in args_line
    assert f"exit={exit_code}" in log


@pytest.mark.skipif(sys.platform != "win32", reason="the stand-in binary is a .cmd script")
@pytest.mark.parametrize(("market", "exit_code", "expected"), [("KR", 0, 0), ("US", 3, 4), ("KR", 2, 2)])
def test_screen_inputs_commits_through_the_rust_producer_only(
    tmp_path: Path, market: str, exit_code: int, expected: int
) -> None:
    fake = tmp_path / "bin" / "stock-analysis.cmd"
    fake.parent.mkdir(parents=True)
    fake.write_text(f"@echo off\r\necho ARGS %*\r\nexit /b {exit_code}\r\n", encoding="ascii")
    rc = screen_inputs.main([
        "--market", market, "--data-root", str(tmp_path / "data"), "--compute-bin", str(fake),
        "--families", "fund,flow",
    ])
    assert rc == expected
    log = next((tmp_path / "data" / "state" / "logs" / "screen_inputs").glob(f"{market}-*.log")).read_text(
        encoding="utf-8"
    )
    args_line = next(line for line in log.splitlines() if "ARGS" in line)
    assert f"screen-inputs --market {market} --data-root {tmp_path / 'data'} --mode commit --families fund,flow" in args_line
    assert f"exit={exit_code}" in log


def test_screen_inputs_without_its_rust_binary_writes_no_tag(tmp_path: Path) -> None:
    missing = tmp_path / "bin" / "stock-analysis.exe"
    rc = screen_inputs.main(["--market", "US", "--data-root", str(tmp_path), "--compute-bin", str(missing)])
    assert rc == 2
    log = next((tmp_path / "state" / "logs" / "screen_inputs").glob("US-*.log")).read_text(encoding="utf-8")
    assert "계산기 없음" in log
    assert not (tmp_path / "lake").exists()


reference_etfs = _load("reference_etfs")


def test_reference_etfs_tries_every_etf_and_returns_the_first_failure(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)  # the job enters --cwd; the test restores the process cwd
    calls: list[list[str]] = []

    def ingest(argv: list[str]) -> int:
        calls.append(argv)
        return 2 if argv[argv.index("--reference-etf") + 1] == "XLF" else 0

    # Two US sessions; the newest one closed an hour and a half ago.
    def sessions(market: str, start, end):
        return [(date(2026, 10, 1), 10**18), (date(2026, 10, 2), 2 * 10**18)]

    code = reference_etfs.main(
        ["--cwd", str(tmp_path), "--state-dir", str(tmp_path / "state"), "--env-file", str(tmp_path / "none.env")],
        ingest=ingest, sessions=sessions, now_ns=lambda: 2 * 10**18 + 90 * 60 * 10**9,
    )  # fmt: skip
    assert code == 2
    assert len(calls) == 12  # every ETF is tried after XLF fails
    first = calls[0]
    assert first[first.index("--to") + 1] == "2026-10-02"
    assert first[first.index("--history-sessions") + 1] == "5"
    assert "--env-file" not in first  # no credential file -> the ingest job reads the process environment


kr_sector_indexes = _load("kr_sector_indexes")


def test_kr_sector_indexes_tries_every_index_after_the_official_close(
    tmp_path: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.chdir(tmp_path)  # the job enters --cwd; the test restores the process cwd
    calls: list[list[str]] = []

    def ingest(argv: list[str]) -> int:
        calls.append(argv)
        return 2 if argv[argv.index("--reference-index") + 1] == "KRIDX0013" else 0

    # Two KR sessions; the newest closed two hours ago — before 18:30, not settled yet (180 min).
    def sessions(market: str, start, end):
        assert market == "KR"
        return [(date(2026, 10, 12), 10**18), (date(2026, 10, 13), 2 * 10**18)]

    code = kr_sector_indexes.main(
        ["--cwd", str(tmp_path), "--state-dir", str(tmp_path / "state"), "--env-file", str(tmp_path / "none.env")],
        ingest=ingest, sessions=sessions, now_ns=lambda: 2 * 10**18 + 120 * 60 * 10**9,
    )  # fmt: skip
    assert code == 2
    assert len(calls) == 46  # every index is tried after KRIDX0013 fails
    first = calls[0]
    assert first[first.index("--market") + 1] == "KR"
    assert first[first.index("--to") + 1] == "2026-10-12"
    assert first[first.index("--history-sessions") + 1] == "5"


def test_a_batch_skips_a_market_whose_inputs_did_not_change(tmp_path):
    """메모리 인벤토리 #7 1단계: 30분 배치는 입력 열쇠(``analysis_deep`` 세대 + 공식 판본)가 직전과 같으면 그 시장을
    읽지 않는다 — 같은 입력이면 같은 문서다. 정본이 바뀌면(세대가 바뀌면) 다시 전부 계산하고, ``--force`` 는
    열쇠를 보지 않는다."""
    import re

    from tests.unit._analysis_lake import store_raw_analysis

    base = json.loads((_FIXTURE_ANALYSES / "KR_005930.json").read_bytes())

    def store(scale: float) -> None:
        doc = json.loads(json.dumps(base))
        doc.pop("analysis_id", None)
        block = doc.get("valuation")
        for key, value in list(block.items() if isinstance(block, dict) else []):
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                block[key] = value * scale
        store_raw_analysis(tmp_path / "observe", "KR", "005930", doc)

    moment = datetime(2026, 10, 14, tzinfo=UTC)
    args = ["--markets", "KR", "--data-root", str(tmp_path)]
    log_dir = tmp_path / "state" / "logs" / "analysis_scores"

    def log_text() -> str:
        return "".join(p.read_text(encoding="utf-8") for p in sorted(log_dir.glob("*.log")))

    def last_done() -> tuple[int, int]:
        line = [line for line in log_text().splitlines() if "done 새로 씀" in line][-1]
        written, kept = re.search(r"새로 씀 (\d+) · 그대로 (\d+)", line).groups()
        return int(written), int(kept)

    store(1.0)
    assert analysis_scores.main(args, now=moment) == 0
    held = json.loads((tmp_path / "state" / "analysis_scores" / "KR.batch_key.json").read_text(encoding="utf-8"))
    assert held["failed"] == 0 and held["key"]["deep_generations"]
    assert last_done() == (1, 0)

    assert analysis_scores.main(args, now=moment) == 0
    assert "KR 입력 변화 없음 — 건너뜀" in log_text()
    assert last_done() == (0, 0), "the skipped market reads nothing"

    store(1.5)  # a changed analysis: the generation moves, the market is scored again
    assert analysis_scores.main(args, now=moment) == 0
    assert sum(last_done()) == 1
    assert log_text().count("KR 입력 변화 없음") == 1

    assert analysis_scores.main([*args, "--force"], now=moment) == 0
    assert log_text().count("KR 입력 변화 없음") == 1, "--force never skips"
    assert last_done() == (1, 0)


def test_a_batch_walks_a_bucket_at_a_time_and_scores_as_one_read(tmp_path, monkeypatch):
    """메모리 인벤토리 #8: 배치는 분석 lake 를 버킷 하나씩 두 번 걷는다(동료 요약 → 채점) — 시장 정본을 한꺼번에
    들지 않는다. 저장된 판정은 시장을 한 번에 읽은 동료로 계산한 것과 같다(같은 요약 · 같은 지문). 1단이 두 번의
    걷기 사이에 바뀌면 그 시장은 실패로 세고 입력 열쇠를 남기지 않는다(다음 배치가 다시 계산)."""
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir
    from tests.unit._analysis_lake import store_raw_analysis

    base = json.loads((_FIXTURE_ANALYSES / "KR_005930.json").read_bytes())
    observe = tmp_path / "observe"
    symbols = ["000660", "005930", "035420", "051910", "068270", "105560", "207940", "373220", "000270"]
    for i, symbol in enumerate(symbols):
        doc = json.loads(json.dumps(base))
        doc["identity"] = {**doc["identity"], "symbol": symbol}
        doc["evidence"] = {**doc["evidence"], "symbol": symbol}  # the contract ties them
        doc.pop("analysis_id", None)
        for section in ("valuation", "derived_metrics"):
            block = doc.get(section)
            for key, value in list(block.items() if isinstance(block, dict) else []):
                if isinstance(value, (int, float)) and not isinstance(value, bool):
                    block[key] = value * (1.0 + i / 10)
        store_raw_analysis(observe, "KR", symbol, doc)

    reads: list[object] = []
    deep_texts = analysis_lake.deep_texts

    def counted(lake, market, **kwargs):
        reads.append(kwargs.get("bucket"))
        return deep_texts(lake, market, **kwargs)

    monkeypatch.setattr(analysis_lake, "deep_texts", counted)
    moment = datetime(2026, 10, 14, tzinfo=UTC)
    args = ["--markets", "KR", "--data-root", str(tmp_path)]
    assert analysis_scores.main(args, now=moment) == 0
    buckets = analysis_lake.deep_buckets()
    assert reads == [*range(buckets), *range(buckets)], "two walks, one bucket at a time, never the whole market"

    items = analysis_scores.stored_analyses(tmp_path, "KR")
    peers = analysis_scores.market_peers(items)
    stored = analysis_lake.score_documents(analysis_lake_dir(observe), "KR")
    assert sorted(stored) == sorted(symbols)
    for item in items:
        symbol = item.name.removeprefix("KR_").removesuffix(".json")
        want = analysis_scores.evaluate_metrics(item.raw, peers)["digest"]
        assert json.loads(stored[symbol])["metric_evaluations"]["digest"] == want, symbol

    # Stage 1 commits a new snapshot between the two walks.
    key_path = tmp_path / "state" / "analysis_scores" / "KR.batch_key.json"
    key_path.unlink()
    merged = analysis_lake.merged_texts
    calls = {"n": 0}

    def moving(lake, market, texts):
        calls["n"] += 1
        used, rows = merged(lake, market, texts)
        return (used if calls["n"] <= buckets else f"{used}-moved"), rows

    monkeypatch.setattr(analysis_lake, "merged_texts", moving)
    assert analysis_scores.main([*args, "--force"], now=moment) == 3
    assert not key_path.exists(), "the market's key stays unwritten"
    logs = tmp_path / "state" / "logs" / "analysis_scores"
    assert "1단 스냅숏이 읽는 동안 바뀜" in "".join(p.read_text(encoding="utf-8") for p in logs.glob("*.log"))
