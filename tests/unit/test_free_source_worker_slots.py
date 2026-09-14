"""W11-A 무료 공개 소스 수집 슬롯 — EDGAR FTS 8-K 색인 · SPDR 섹터 ETF 보유 · AAII 심리 설문.

생산자·판독기(W4-P1)는 있었는데 **부르는 곳이 0** 이었다. 이 모듈이 잠그는 계약:

  ① 슬롯이 **실제 파일**을 만든다(스텁 refresh 가 아니라 provider 를 전송 경계에서만 대역으로
     바꿔 durable 산출까지 통과 — "읽는 키를 생산자가 실제로 쓰는가")
  ② 같은 KST 날짜 재실행 = no-op(스탬프 게이트) · 콜 0
  ③ 콜 예산 상한(8-K = efts ≤ 6 + submissions ≤ 2)
  ④ 실패·약관 OFF·비교 맵 부재는 **사유 문자열**로 남는다(조용한 0 금지)
  ⑤ AAII 는 발행 요일(KST 목·금·토)에만 시도한다
  ⑥ 쓰기는 주입된 루트 안에서만 일어난다(저장소 ``data/`` 무접촉)
  ⑦ 같은 데몬 루프가 세 슬롯을 **독립 try** 로 부른다
"""
from __future__ import annotations

import contextlib
import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.utils.env_loader import Settings

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
_FIX = Path(__file__).resolve().parents[1] / "fixtures"
# 2026-09-04 21:00 KST(= 금요일 · 08:00 ET 같은 날) — AAII 발행 요일(KST 목·금·토) 안이다.
_NOW = datetime(2026, 9, 4, 12, 0, tzinfo=UTC)
_REFRESH_DATE = "2026-09-04"


def _worker_module():
    spec = importlib.util.spec_from_file_location("free_source_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path, settings: dict[str, str] | None = None):
    observe = tmp_path / "observe"
    us_state = tmp_path / "us_state"
    us_observe = tmp_path / "us_observe"
    for path in (observe, us_state, us_observe):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger")
    )
    monkeypatch.setattr(
        worker, "_worker_us_roots", lambda: (us_state, us_observe, tmp_path / "us_learning")
    )
    monkeypatch.setattr(
        worker, "_surface_settings", lambda: Settings(dict(settings or {}), "test")
    )
    return observe, us_state, us_observe


# --------------------------------------------------------------------------- #
# ① EDGAR FTS 8-K 색인
# --------------------------------------------------------------------------- #
def _efts_page(rows: list[dict]) -> dict:
    return {
        "hits": {
            "total": {"value": len(rows), "relation": "eq"},
            "hits": [
                {"_source": {
                    "adsh": row["adsh"],
                    "ciks": [row["cik"]],
                    "file_date": row["file_date"],
                    "form": "8-K",
                    "root_forms": ["8-K"],
                    "display_names": [f"Acme Corp ({row['ticker']}) (CIK {row['cik']})"],
                    "items": row["items"],
                }}
                for row in rows
            ],
        }
    }


def _stub_efts(monkeypatch, rows_by_date: dict[str, list[dict]]) -> list[str]:
    """efts 전송 경계만 대역으로 — 파서·PIT·폴드·영속은 진짜 코드가 돈다."""
    from stockbot.markets.us.sources import us_edgar_fts as fts

    calls: list[str] = []

    def fetch(url: str):
        calls.append(url)
        token = url.split("startdt=")[1].split("&")[0]
        return _efts_page(rows_by_date.get(token, []))

    monkeypatch.setattr(fts, "_default_fetch_json", fetch)
    return calls


def test_8k_slot_writes_the_durable_index_and_stamps_once(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, us_state, _us_observe = _wire(worker, monkeypatch, tmp_path)
    calls = _stub_efts(monkeypatch, {"2026-09-03": [{
        "adsh": "0000000123-26-000001", "cik": 123,
        "file_date": "2026-09-03", "ticker": "ACME", "items": ["2.02"],
    }]})

    assert worker._run_us_8k_event_index_once(now=_NOW) is True

    index = json.loads((us_state / "us_8k_event_index.json").read_text(encoding="utf-8"))
    assert index["schema"] == "us_8k_event_index.v1"
    assert index["decision_weight"] == 0.0
    row = index["days"]["2026-09-03"]["rows"][0]
    assert row["event_types"] == ["2.02"]
    assert row["filed_at_basis"] == "FILE_DATE_DISSEMINATION_CLOSE_BOUND"

    stamp = json.loads((observe / "us_8k_event_index_refresh.json").read_text(encoding="utf-8"))
    assert stamp["refresh_date"] == _REFRESH_DATE
    assert stamp["status"] in {"OK", "PARTIAL"} and stamp["filing_count"] == 1
    assert stamp["acceptance_symbols"] == []      # 후보 파일이 없으면 정확화 대상도 없다
    assert stamp["cik_map_present"] is False      # 캐시 없음 = 사실 그대로 각인

    before = len(calls)
    assert worker._run_us_8k_event_index_once(now=_NOW) is False   # 같은 KST 날짜 = no-op
    assert len(calls) == before                                    # 콜 0


def test_8k_slot_holds_the_daily_call_budget(monkeypatch, tmp_path):
    """하드 상한 = efts 6콜(날짜 2 × 페이지 3) + submissions 2콜(상위 후보 2 심볼)."""
    worker = _worker_module()
    _observe, _us_state, us_observe = _wire(worker, monkeypatch, tmp_path)
    assert worker._US_8K_LOOKBACK_DAYS * worker._US_8K_MAX_PAGES_PER_DATE == 6
    assert worker._US_8K_ACCEPTANCE_SYMBOLS == 2

    calls = _stub_efts(monkeypatch, {})
    worker._run_us_8k_event_index_once(now=_NOW)

    # 실측 하루 165문서 = 2페이지지만 대역이 빈 페이지를 주므로 날짜당 1콜에서 끊긴다.
    assert len(calls) <= 6
    assert {url.split("startdt=")[1].split("&")[0] for url in calls} == {
        "2026-09-04", "2026-09-03",
    }
    # 후보 파일을 심으면 그 상위 2종목만 수리시각 정확화 대상이 된다(전원 훑기 금지).
    candidates = us_observe / "candidates"
    candidates.mkdir(parents=True, exist_ok=True)
    (candidates / "US_CLOSE_2026-09-03.json").write_text(
        json.dumps({"candidates": [
            {"symbol": "AAA"}, {"symbol": "BBB"}, {"symbol": "CCC"},
        ]}),
        encoding="utf-8",
    )
    assert worker._latest_us_candidate_symbols(
        us_observe, worker._US_8K_ACCEPTANCE_SYMBOLS
    ) == ["AAA", "BBB"]


def test_8k_slot_can_be_switched_off_and_says_so(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, us_state, _us_observe = _wire(
        worker, monkeypatch, tmp_path, {"US_8K_EVENT_INDEX_ENABLED": "false"}
    )
    calls = _stub_efts(monkeypatch, {})

    assert worker._run_us_8k_event_index_once(now=_NOW) is True
    assert calls == []
    assert not (us_state / "us_8k_event_index.json").exists()
    stamp = json.loads((observe / "us_8k_event_index_refresh.json").read_text(encoding="utf-8"))
    assert stamp["status"] == "DISABLED_BY_CONFIG" and stamp["blank_reason"]


# --------------------------------------------------------------------------- #
# ② SPDR 섹터 ETF 보유종목
# --------------------------------------------------------------------------- #
def _stub_spdr(monkeypatch) -> list[str]:
    from stockbot.markets.us.sources import spdr_sector_holdings as spdr

    calls: list[str] = []
    body = (_FIX / "spdr_holdings_xlk_2026_09_03.xlsx").read_bytes()

    def fetch(config, url: str) -> bytes:
        calls.append(url)
        return body

    monkeypatch.setattr(spdr, "_default_fetch_bytes", fetch)
    return calls


def test_spdr_slot_is_off_until_the_licence_flag_is_set(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, us_state, _us_observe = _wire(worker, monkeypatch, tmp_path)
    calls = _stub_spdr(monkeypatch)

    assert worker._run_us_sector_etf_holdings_once(now=_NOW) is True

    assert calls == []
    assert not (us_state / "us_sector_etf_holdings.json").exists()
    stamp = json.loads(
        (observe / "us_sector_etf_holdings_refresh.json").read_text(encoding="utf-8")
    )
    assert stamp["status"] == "DISABLED_BY_LICENSE" and "약관" in stamp["blank_reason"]


def test_spdr_slot_records_holdings_and_the_missing_comparison_reason(monkeypatch, tmp_path):
    """스크리너 당일 캐시가 없으면 **불일치 계량을 생략하고 사유를 남긴다**(신규 콜 0 규율)."""
    worker = _worker_module()
    observe, us_state, _us_observe = _wire(
        worker, monkeypatch, tmp_path, {"SPDR_SECTOR_HOLDINGS_ENABLED": "true"}
    )
    calls = _stub_spdr(monkeypatch)

    assert worker._run_us_sector_etf_holdings_once(now=_NOW) is True

    assert len(calls) == 11          # Select Sector SPDR 11 펀드 · 펀드당 1콜
    payload = json.loads((us_state / "us_sector_etf_holdings.json").read_text(encoding="utf-8"))
    assert payload["role"] == "OBSERVATION_ONLY_NOT_SECTOR_SSOT"
    assert payload["decision_weight"] == 0.0
    assert payload["comparison"]["status"] == "NOT_COMPUTED"
    stamp = json.loads(
        (observe / "us_sector_etf_holdings_refresh.json").read_text(encoding="utf-8")
    )
    assert stamp["fund_count"] == 11 and stamp["holding_count"] > 0
    assert "스크리너 당일 캐시 없음" in stamp["comparison_reason"]

    before = len(calls)
    assert worker._run_us_sector_etf_holdings_once(now=_NOW) is False
    assert len(calls) == before


def test_spdr_slot_quantifies_label_disagreement_when_the_cache_is_there(monkeypatch, tmp_path):
    """당일 스크리너 캐시가 있으면 같은 회차에 라벨 불일치를 계량한다(소속 판정은 불변)."""
    worker = _worker_module()
    observe, us_state, us_observe = _wire(
        worker, monkeypatch, tmp_path, {"SPDR_SECTOR_HOLDINGS_ENABLED": "true"}
    )
    _stub_spdr(monkeypatch)
    universe = us_observe / "universe"
    universe.mkdir(parents=True, exist_ok=True)
    (universe / "nasdaq_screener.json").write_text(
        json.dumps({
            "fetched_date": _NOW.astimezone(UTC).date().strftime("%Y%m%d"),
            "rows": [
                {"symbol": "NVDA", "sector": "Technology",
                 "industry": "Semiconductors", "marketCap": "1000.00"},
                {"symbol": "MSFT", "sector": "Technology",
                 "industry": "Software", "marketCap": "900.00"},
                {"symbol": "AAPL", "sector": "Consumer Discretionary",
                 "industry": "Computer Manufacturing", "marketCap": "800.00"},
            ],
        }),
        encoding="utf-8",
    )

    assert worker._run_us_sector_etf_holdings_once(now=_NOW) is True

    payload = json.loads((us_state / "us_sector_etf_holdings.json").read_text(encoding="utf-8"))
    comparison = payload["comparison"]
    assert comparison["labeled_total"] > 0
    assert comparison["disagree_total"] >= 1          # AAPL 라벨이 최빈에서 벗어난다
    assert "대응표를 쓰지 않는다" in comparison["basis"]
    stamp = json.loads(
        (observe / "us_sector_etf_holdings_refresh.json").read_text(encoding="utf-8")
    )
    assert stamp["comparison_reason"] is None and stamp["disagree_total"] >= 1


# --------------------------------------------------------------------------- #
# ③ AAII 심리 설문(주간)
# --------------------------------------------------------------------------- #
def _stub_aaii(monkeypatch) -> list[str]:
    from stockbot.markets.us.sources import aaii_sentiment as aaii

    calls: list[str] = []
    html = (_FIX / "aaii_sentiment_past_results_2026_09_05.html").read_text(
        encoding="utf-8", errors="replace"
    )

    def fetch(config, url: str) -> str:
        calls.append(url)
        return html

    monkeypatch.setattr(aaii, "_default_fetch_text", fetch)
    return calls


def test_aaii_slot_only_runs_on_publication_weekdays(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, _us_state, _us_observe = _wire(
        worker, monkeypatch, tmp_path, {"AAII_SENTIMENT_ENABLED": "true"}
    )
    calls = _stub_aaii(monkeypatch)

    monday = datetime(2026, 8, 31, 3, 0, tzinfo=UTC)   # KST 월요일 12:00
    assert worker._run_aaii_sentiment_once(now=monday) is False
    assert calls == [] and not (observe / "aaii_sentiment_refresh.json").exists()

    assert worker._run_aaii_sentiment_once(now=_NOW) is True   # KST 금요일 21:00
    assert len(calls) == 1


def test_aaii_slot_writes_the_weekly_observation_and_stamps_once(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, _us_state, _us_observe = _wire(
        worker, monkeypatch, tmp_path, {"AAII_SENTIMENT_ENABLED": "true"}
    )
    calls = _stub_aaii(monkeypatch)

    assert worker._run_aaii_sentiment_once(now=_NOW) is True

    payload = json.loads((observe / "aaii_sentiment.json").read_text(encoding="utf-8"))
    assert payload["schema"] == "aaii_sentiment.v1"
    assert payload["decision_weight"] == 0.0 and payload["weeks"]
    stamp = json.loads((observe / "aaii_sentiment_refresh.json").read_text(encoding="utf-8"))
    assert stamp["refresh_date"] == _REFRESH_DATE and stamp["status"] == "OK"
    assert stamp["week_count"] == len(payload["weeks"])

    before = len(calls)
    assert worker._run_aaii_sentiment_once(now=_NOW) is False
    assert len(calls) == before


def test_aaii_slot_keeps_the_last_observation_when_the_bot_wall_answers(monkeypatch, tmp_path):
    """Imperva 403 = 관측 소멸이 아니다 — 직전 관측을 사유와 함께 유지하고 as-of 를 밀지 않는다."""
    from stockbot.markets.us.sources import aaii_sentiment as aaii

    worker = _worker_module()
    observe, _us_state, _us_observe = _wire(
        worker, monkeypatch, tmp_path, {"AAII_SENTIMENT_ENABLED": "true"}
    )
    _stub_aaii(monkeypatch)
    worker._run_aaii_sentiment_once(now=_NOW)
    first_as_of = json.loads((observe / "aaii_sentiment.json").read_text(encoding="utf-8"))["as_of"]

    def blocked(config, url: str) -> str:
        raise RuntimeError("HTTP 403 (Imperva bot wall)")

    monkeypatch.setattr(aaii, "_default_fetch_text", blocked)
    next_week = datetime(2026, 9, 11, 12, 0, tzinfo=UTC)   # 다음 발행 요일
    assert worker._run_aaii_sentiment_once(now=next_week) is True

    payload = json.loads((observe / "aaii_sentiment.json").read_text(encoding="utf-8"))
    assert payload["as_of"] == first_as_of and payload["weeks"]
    assert "마지막 관측을 유지" in payload["error"]
    stamp = json.loads((observe / "aaii_sentiment_refresh.json").read_text(encoding="utf-8"))
    assert stamp["status"] == "PARTIAL" and stamp["kept_cache"] is True
    assert stamp["blank_reason"]


# --------------------------------------------------------------------------- #
# ⑦ 데몬 배선
# --------------------------------------------------------------------------- #
def test_the_bulk_daemon_calls_every_slot_with_an_isolated_try(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    seen: list[str] = []

    def boom(name: str):
        def _slot(*_a, **_k):
            seen.append(name)
            raise RuntimeError(f"{name} down")
        return _slot

    monkeypatch.setattr(worker, "_run_us_sec_facts_bulk_once", boom("facts"))
    monkeypatch.setattr(worker, "_run_us_core_screen_once", boom("screen"))
    monkeypatch.setattr(worker, "_run_us_8k_event_index_once", boom("8k"))
    monkeypatch.setattr(worker, "_run_us_sector_etf_holdings_once", boom("spdr"))
    monkeypatch.setattr(worker, "_run_aaii_sentiment_once", boom("aaii"))
    monkeypatch.setattr(worker, "time", type("_T", (), {"sleep": staticmethod(
        lambda _s: (_ for _ in ()).throw(KeyboardInterrupt())
    )})())

    with contextlib.suppress(KeyboardInterrupt):
        worker._us_core_screen_loop()

    # 앞선 슬롯이 터져도 뒤 슬롯이 그날 통째로 건너뛰어지지 않는다.
    assert seen == ["facts", "8k", "spdr", "aaii"]
    err = capsys.readouterr().err
    assert "us 8-K event index slot failed" in err
    assert "us sector etf holdings slot failed" in err
    assert "aaii sentiment slot failed" in err


def test_short_balance_drain_imports_inbox_csv_into_the_ledger_and_moves_it(monkeypatch, tmp_path):
    """W11-C 워커 슬롯: 인박스 CSV 1개 → 공표일 원장 1개 + processed 이동. 네트워크 0·틱당 상한 없음."""
    from stockbot.shared.paths import inbox_krx_short_balance_dir, krx_short_balance_ledger_dir

    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    state = tmp_path / "state"                                # _wire 의 worker_dirs 가 가리키는 state
    inbox_root = tmp_path / "inbox"
    monkeypatch.setattr(worker, "resolve_inbox_dir", lambda _settings: inbox_root)
    src = inbox_krx_short_balance_dir(inbox_root)
    src.mkdir(parents=True)
    header = "종목코드,종목명,수량_공매도순보유잔고수량,수량_상장주식수,금액_공매도순보유잔고금액,금액_시가총액,비중"
    row = '"005930","삼성전자","7521987","5919637922","1","2","0.13"'
    body = header + chr(10) + row + chr(10)
    (src / "KOSPI_20260902.csv").write_bytes(body.encode("cp949"))

    assert worker._drain_short_balance() == 1
    ledger = krx_short_balance_ledger_dir(state)
    assert sorted(p.name for p in ledger.glob("*.json")) == ["KR_short_balance_20260902.json"]
    assert not list(src.glob("*.csv"))                          # 원본은 processed 로 이동(삭제 0)
    assert len(list((src / "processed").glob("*.csv"))) == 1
    assert worker._drain_short_balance() == 0                   # 빈 인박스 = 0 · 원장 불변


def _us_grade_rebuild_stub():
    from types import SimpleNamespace

    verdict = SimpleNamespace(status="UNDETECTABLE_AT_THIS_N", observed_observations=1,
                              required_observations=24, backfilled_observations=1)
    arm = SimpleNamespace(arm="rank_ic", conclusion="UNDETECTABLE_AT_THIS_N")
    report = SimpleNamespace(verdict=verdict, arms=[arm])
    return SimpleNamespace(report=report, registered=("2026-08-31",), measured_observations=0,
                           pending_observations=1, skipped={}, report_path="x")


def test_us_direction_grade_slot_gates_on_et_date_and_writes_only_under_injected_roots(monkeypatch, tmp_path):
    """W6-g 워커 슬롯: 같은 ET 날짜 재실행 False · 스탬프는 주입 US observe 루트 아래 · 예외는 삼키지 않고
    스탬프도 남기지 않는다(다음 주기 재시도)."""
    import sys
    from datetime import UTC, datetime
    from types import ModuleType

    worker = _worker_module()
    _observe, _us_state, us_observe = _wire(worker, monkeypatch, tmp_path)
    fake = ModuleType("stockbot.learning.us_stock_direction_grade")
    calls: list[dict] = []

    def _settle(**kw):
        calls.append(kw)
        return _us_grade_rebuild_stub()

    fake.settle_us_stock_direction_grade = _settle
    monkeypatch.setitem(sys.modules, "stockbot.learning.us_stock_direction_grade", fake)
    now = datetime(2026, 9, 1, 2, 0, tzinfo=UTC)          # = 8/31 22:00 ET → ET 날짜 2026-08-31
    assert worker._run_us_stock_direction_grade_once(now=now) is True
    assert worker._run_us_stock_direction_grade_once(now=now) is False   # 같은 ET 날짜 = 스탬프 게이트
    stamp = us_observe / "us_stock_direction_grade_settle.json"
    assert stamp.exists() and calls and calls[0]["state_dir"] == _us_state
    assert stamp.read_text(encoding="utf-8").count("2026-08-31") >= 1
    stamp.unlink()

    def _boom(**kw):
        raise RuntimeError("ledger locked")

    fake.settle_us_stock_direction_grade = _boom
    try:
        worker._run_us_stock_direction_grade_once(now=datetime(2026, 9, 2, 2, 0, tzinfo=UTC))
    except RuntimeError:
        pass
    else:
        raise AssertionError("예외를 삼키면 안 된다")
    assert not stamp.exists()                                # 실패 회차는 스탬프 없음 = 재시도


def test_alpha_vantage_slot_gates_on_kst_date_and_records_a_stamp_under_injected_roots(monkeypatch, tmp_path):
    """W11-B 워커 슬롯: KST 날짜 1회 · provider 호출에 완료 세션 날짜와 settings 키를 주입 · 스탬프는 주입 observe 루트."""
    import sys
    from datetime import UTC, datetime
    from types import ModuleType

    worker = _worker_module()
    observe, us_state, _us_observe = _wire(worker, monkeypatch, tmp_path, settings={"ALPHA_VANTAGE_API_KEY": "SECRETKEY123XYZ"})
    fake = ModuleType("stockbot.markets.us.sources.alpha_vantage")
    fake.ALPHA_VANTAGE_KEY_ENV = "ALPHA_VANTAGE_API_KEY"
    calls: list[dict] = []

    class _Cfg:
        def __init__(self, **kw):
            self.kw = kw

    def _refresh(state_dir, *, now, config):
        calls.append({"state_dir": state_dir, "cfg": config.kw})
        return {"news_sentiment": {"status": "OK", "article_count": 3, "symbol_count": 5},
                "put_call_ratio": {"status": "OK"}, "budget": {"used": 2, "cap": 5}}

    fake.AlphaVantageConfig = _Cfg
    fake.refresh_alpha_vantage_daily = _refresh
    monkeypatch.setitem(sys.modules, "stockbot.markets.us.sources.alpha_vantage", fake)
    now = datetime(2026, 9, 5, 12, 0, tzinfo=UTC)          # 토요일 → 완료 세션 = 9/4(금)
    assert worker._run_alpha_vantage_daily_once(now=now) is True
    assert worker._run_alpha_vantage_daily_once(now=now) is False
    assert calls[0]["state_dir"] == us_state
    assert calls[0]["cfg"]["api_key"] == "SECRETKEY123XYZ" and calls[0]["cfg"]["put_call_session_date"] == "2026-09-04"
    stamp = observe / "alpha_vantage_refresh.json"
    assert stamp.exists() and '"budget_used": 2' in stamp.read_text(encoding="utf-8")
    assert "SECRETKEY123XYZ" not in stamp.read_text(encoding="utf-8")   # 키 값 비노출
