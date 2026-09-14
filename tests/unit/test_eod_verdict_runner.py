"""EOD verdict launchd 래퍼 ↔ 코어 CLI 계약 테스트 (DK-18 S8-d).

S8-c 가 코어(`verdict_runner`·`tag_verdict`)에서 KRX MDC 로그인용 `--env-file` 을 삭제하고
`--bars-archive` 를 required 로 바꿨는데 이 래퍼는 여전히 `--env-file` 을 넘기고 있었다 →
launchd 슬롯이 argparse `SystemExit(2)` 로 죽는다. 코어 main 을 mock 하는 테스트는 그 결함을
못 잡으므로, 아래 두 번째 테스트는 **코어 main 을 실제로 호출**한다(아카이브만 fake
``MarketQuery`` 주입 — 무네트워크·무DB).
"""
from __future__ import annotations

import importlib.util
from datetime import datetime, time, timedelta
from pathlib import Path

from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
from stockbot.learning.measurement.reject_tracker import tag_verdict as tag_verdict_module
from stockbot.learning.measurement.reject_tracker import verdict_runner as verdict_runner_module
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.utils.atomic_json import append_jsonl, read_json_or_none
from stockbot.strategies.ranking.candidate_ranker import SELECTION_POLICY
from tests.unit.test_reject_verdict_runner import _FakeMarketQuery, _record

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_eod_verdict.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_eod_verdict", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_passes_kis_env_to_verdict_core(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    reject_dir = tmp_path / mod.reject_records_dir()
    reject_dir.mkdir(parents=True)
    (reject_dir / "KR_2026-07-21.jsonl").write_text("{}\n", encoding="utf-8")
    captured: list[str] = []
    monkeypatch.setattr(mod, "verdict_main", lambda argv: captured.extend(argv) or 0)

    rc = mod.main([
        "--date", "2026-07-21",
        "--bars-archive", "/opaque/kr.sqlite3",
        "--kis-env-file", "/opaque/trade.env",
    ])

    assert rc == 0
    assert captured[captured.index("--kis-env-file") + 1] == "/opaque/trade.env"
    assert captured[captured.index("--bars-archive") + 1] == "/opaque/kr.sqlite3"


def test_bars_archive_default_is_the_shared_path_ssot(tmp_path, monkeypatch):
    """launchd plist 는 `--bars-archive` 를 주지 않는다 → 기본값이 경로 SSOT 여야 한다.

    (리터럴 재선언 금지 — `archive_daily_source.DEFAULT_ARCHIVE_DB` 한 곳만 참조한다.)
    """
    from stockbot.markets.kr.sources.archive_daily_source import DEFAULT_ARCHIVE_DB

    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    reject_dir = tmp_path / mod.reject_records_dir()
    reject_dir.mkdir(parents=True)
    (reject_dir / "KR_2026-07-21.jsonl").write_text("{}\n", encoding="utf-8")
    captured: list[str] = []
    monkeypatch.setattr(mod, "verdict_main", lambda argv: captured.extend(argv) or 0)

    assert mod.main(["--date", "2026-07-21"]) == 0
    assert captured[captured.index("--bars-archive") + 1] == str(DEFAULT_ARCHIVE_DB)
    assert "--env-file" not in captured  # MDC 로그인 인자는 코어에서 삭제됐다


def _archive_factory(seen: list[str], query: _FakeMarketQuery):
    """`ArchiveBarSource(path)` 호출을 가로채 fake query 로 만든 실제 소스를 돌려준다."""

    def factory(db_path=None, **kwargs):
        seen.append(str(db_path))
        return ArchiveBarSource(query=query)

    return factory


def test_wrapper_argv_is_accepted_by_the_real_core_parsers(tmp_path, monkeypatch, capsys):
    """mock 없이 코어 `verdict_main`·`tag_verdict_main` 을 실제로 태운다(argparse 실통과).

    `--env-file` 회귀가 있으면 argparse 가 `SystemExit(2)` 를 던져 이 테스트가 즉시 깨진다.
    """
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)

    # 코호트 날짜는 벽시계에서 파생한다(고정 날짜는 아카이브 as-of 400일 창을 언젠가 벗어난다).
    trade_day = (datetime.now(KST) - timedelta(days=1)).date()
    date_str = trade_day.strftime("%Y-%m-%d")
    yyyymmdd = trade_day.strftime("%Y%m%d")
    reject_time = datetime.combine(trade_day, time(8, 30), tzinfo=KST).isoformat()

    reject_dir = tmp_path / mod.reject_records_dir()
    reject_dir.mkdir(parents=True)
    reject_file = reject_dir / f"KR_{date_str}.jsonl"
    append_jsonl(
        reject_file,
        _record(
            symbol="005930", ref=1000.0, policy=SELECTION_POLICY, reject_time=reject_time
        ).to_dict(),
    )
    cand_dir = tmp_path / mod.candidates_dir()
    cand_dir.mkdir(parents=True)
    (cand_dir / f"KR_PREMARKET_{date_str}.json").write_text("{}", encoding="utf-8")

    query = _FakeMarketQuery({yyyymmdd: {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}}})
    seen: list[str] = []
    factory = _archive_factory(seen, query)
    monkeypatch.setattr(verdict_runner_module, "ArchiveBarSource", factory)
    monkeypatch.setattr(tag_verdict_module, "ArchiveBarSource", factory)

    rc = mod.main(["--date", date_str, "--bars-archive", "/opaque/kr.sqlite3"])

    assert rc == 0
    # verdict + tag 두 코어가 모두 래퍼가 넘긴 아카이브 경로로 소스를 열었다.
    assert seen == ["/opaque/kr.sqlite3", "/opaque/kr.sqlite3"]
    report = read_json_or_none(
        tmp_path / mod.verdict_reports_dir() / f"KR_eod_{date_str}.json"
    )
    assert report is not None
    assert report["bars_provenance"]["archive_as_of"] == yyyymmdd
    assert report["total_rejects"] == 1
    # tag 층은 후보 태그 0건이라 fail-soft note 만 남기고 verdict rc 를 오염시키지 않는다.
    assert "tag/edge layer rc=" in capsys.readouterr().out
