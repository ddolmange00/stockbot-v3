"""W3-T3 워커 슬롯 배선 — 봉 무결성 원장 생산자 + D+5 SUSPECT_CA 대조.

커널(``trade.shared.quant.bar_integrity``)·계약·경로는 이미 있었지만 **원장에 쓰는 곳이 0** 이라
verdict 표본은 dry-run CSV 뿐이었고, 그 위에 얹힌 precision 대조는 구조적으로 표본 0 이었다.
여기서 잠그는 계약(§3-O 소비자 배선):

  ① 저장된 ChartSeries 전건이 **일자 파티션 원장의 행**이 된다(네트워크 0).
  ② SUSPECT_CA 는 교차 TF 축에서만 나온다 — 그 축이 없으면 대조는 영원히 판정 불가다.
  ③ 대조가 **읽는 키**(``verdict``/``symbol``/``at_utc``/``market``)를 census 가 실제로 쓴다
     (end-to-end 로 확인 — 스텁 원장이 아니라 census 산출물을 그대로 먹인다).
  ④ 공시 피드가 못 덮은 심볼은 **오탐이 아니라 미측정**이다(precision 분모 밖).
  ⑤ D+5 미도래분은 대조하지 않는다.
  ⑥ 모든 쓰기는 주입된 observe 루트 안에서만 일어난다(실 스냅샷 오염 금지 — SC-0 전례).
"""
from __future__ import annotations

import contextlib
import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries
from stockbot.shared.utils.env_loader import Settings

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
_NOW = datetime(2026, 9, 4, 8, 0, tzinfo=UTC)          # 17:00 KST 금요일
_LATER = datetime(2026, 9, 11, 8, 0, tzinfo=UTC)       # D+7 — 대조 도래
_SESSIONS = ("2026-08-31", "2026-09-01", "2026-09-02", "2026-09-03", "2026-09-04")


def _worker_module():
    spec = importlib.util.spec_from_file_location("bar_integrity_slots_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path):
    state = tmp_path / "state"
    observe = tmp_path / "observe"
    ledger = tmp_path / "ledger"
    for path in (state, observe, ledger):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))
    monkeypatch.setattr(worker, "_settings", lambda: Settings({}, source="<test>"))
    monkeypatch.setattr(worker, "_ANALYZE_ENV", tmp_path / "absent" / "trader.env")
    monkeypatch.setattr(worker, "_REPO", tmp_path)
    return state, observe, ledger


def _bar_set_id(symbol: str, interval: str) -> str:
    """계약이 요구하는 ``bars_<24 hex>`` 신원(결정론 — 같은 입력이면 같은 id)."""
    import hashlib

    return "bars_" + hashlib.sha256(f"{symbol}:{interval}".encode()).hexdigest()[:24]


def _daily(symbol: str, closes: dict[str, float], *, adjusted: bool = True) -> ChartSeries:
    return ChartSeries(
        bar_set_id=_bar_set_id(symbol, "1d"),
        symbol=symbol,
        market="KR",
        interval="1d",
        adjusted=adjusted,
        timezone="Asia/Seoul",
        session="2026-09-04",
        source="test",
        as_of=_NOW.isoformat(),
        gap_count=None,
        bars=tuple(
            ChartBar(date=day, open=c, high=c, low=c, close=c, volume=1000.0)
            for day, c in sorted(closes.items())
        ),
    )


def _minute(symbol: str, closes: dict[str, float], *, adjusted: bool = False) -> ChartSeries:
    """세션당 종가 1봉(15:20) — ``session_last_close`` 가 그 값을 그 세션 종가로 읽는다."""
    return ChartSeries(
        bar_set_id=_bar_set_id(symbol, "1m"),
        symbol=symbol,
        market="KR",
        interval="1m",
        adjusted=adjusted,
        timezone="Asia/Seoul",
        session="2026-09-04",
        source="test",
        as_of=_NOW.isoformat(),
        gap_count=None,
        bars=tuple(
            ChartBar(
                date=f"{day} 15:20", open=c, high=c, low=c, close=c, volume=100.0,
            )
            for day, c in sorted(closes.items())
        ),
    )


def _store(worker, observe):
    from stockbot.analysis.chart_series_store import ChartSeriesStore

    return ChartSeriesStore(observe)


def _partition_rows(observe: Path) -> list[dict]:
    from stockbot.shared.paths import bar_integrity_verdict_log_path
    from stockbot.shared.utils.log_partition import dated_log_partition_paths

    base = bar_integrity_verdict_log_path(observe)
    rows: list[dict] = []
    for path in dated_log_partition_paths(base.parent, base.stem):
        for line in path.read_text(encoding="utf-8").splitlines():
            if line.strip():
                rows.append(json.loads(line))
    return rows


def _write_feed(observe: Path, rows: list[dict]) -> None:
    from stockbot.shared.paths import watchlist_disclosures_path

    watchlist_disclosures_path(observe).write_text(
        json.dumps({"schema_version": "watchlist_disclosures.v1", "rows": rows}),
        encoding="utf-8",
    )


# ── ① 원장 생산자 ────────────────────────────────────────────────────────────────────────

def test_census_writes_one_row_per_stored_series(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    store = _store(worker, observe)
    store.save(_daily("005930", dict.fromkeys(_SESSIONS, 70000.0)))
    store.save(_daily("000660", dict.fromkeys(_SESSIONS, 180000.0)))

    assert worker._run_bar_integrity_census_once(now=_NOW) is True
    rows = _partition_rows(observe)
    assert {row["symbol"] for row in rows} == {"005930", "000660"}
    for row in rows:
        assert row["axis"] == "series"
        assert row["verdict"]                      # 라벨 없는 행은 없다
        # COMPLETE 는 코드 0개일 때만 — 계약 불변식이 원장 행에서도 성립한다.
        assert (row["verdict"] == "COMPLETE") == (not row["codes"])
        assert row["price_basis"] == "adjusted"

    stamp = json.loads((observe / "bar_integrity_census.json").read_text("utf-8"))
    assert stamp["series"] == 2 and stamp["rows"] == 2
    assert sum(stamp["verdicts"].values()) == 2
    assert "bar integrity census" in capsys.readouterr().out


def test_census_is_idempotent_within_the_same_kst_day(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _store(worker, observe).save(_daily("005930", dict.fromkeys(_SESSIONS, 70000.0)))

    assert worker._run_bar_integrity_census_once(now=_NOW) is True
    assert worker._run_bar_integrity_census_once(now=_NOW) is False   # 같은 날 재실행 = no-op
    assert len(_partition_rows(observe)) == 1                          # 행 중복 0


def test_census_writes_nothing_outside_the_injected_observe_root(monkeypatch, tmp_path):
    """SC-0 전례 — 워커 슬롯은 주입된 루트 밖을 절대 건드리지 않는다."""
    from stockbot.shared.paths import DATA_OBSERVE_DIR, bar_integrity_verdict_log_path

    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _store(worker, observe).save(_daily("005930", dict.fromkeys(_SESSIONS, 70000.0)))
    real_before = sorted(Path(DATA_OBSERVE_DIR).glob("bar_integrity_verdicts*.jsonl"))

    worker._run_bar_integrity_census_once(now=_NOW)

    assert bar_integrity_verdict_log_path(observe).parent == observe
    assert sorted(Path(DATA_OBSERVE_DIR).glob("bar_integrity_verdicts*.jsonl")) == real_before
    assert (observe / "bar_integrity_census.json").exists()


# ── ② 교차 TF = SUSPECT_CA 의 유일한 발원지 ──────────────────────────────────────────────

def test_constant_basis_deviation_between_1m_and_1d_is_suspect_ca(monkeypatch, tmp_path):
    """분할·무상증자는 두 시계열의 기준선이 갈라질 때만 드러난다(상수 편차)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    store = _store(worker, observe)
    raw = dict.fromkeys(_SESSIONS, 11000.0)
    adjusted = {day: value * 0.91 for day, value in raw.items()}    # 상수 -9%
    store.save(_minute("052710", raw, adjusted=False))
    store.save(_daily("052710", adjusted, adjusted=True))

    worker._run_bar_integrity_census_once(now=_NOW)
    cross = [row for row in _partition_rows(observe) if row["axis"] == "cross_tf"]
    assert len(cross) == 1
    assert cross[0]["verdict"] == "SUSPECT_CA"
    assert cross[0]["codes"] == ["CROSS_TF_CONSTANT_BASIS_DEVIATION"]
    assert cross[0]["overlap_sessions"] == len(_SESSIONS)
    assert cross[0]["dev_pct_median"] < -8.0


def test_varying_deviation_is_misaligned_not_suspect_ca(monkeypatch, tmp_path):
    """흩어지는 편차는 조정기준이 아니다 — 두 원인을 한 이름으로 묶으면 precision 이 오염된다."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    store = _store(worker, observe)
    raw = dict.fromkeys(_SESSIONS, 11000.0)
    drifting = {
        day: 11000.0 * (0.90 + 0.02 * index) for index, day in enumerate(sorted(_SESSIONS))
    }
    store.save(_minute("052710", raw))
    store.save(_daily("052710", drifting))

    worker._run_bar_integrity_census_once(now=_NOW)
    cross = [row for row in _partition_rows(observe) if row["axis"] == "cross_tf"]
    assert [row["verdict"] for row in cross] == ["MISALIGNED"]


# ── ③~⑤ D+5 대조 ────────────────────────────────────────────────────────────────────────

def _seed_suspect_ca(worker, observe, symbol: str = "052710") -> None:
    store = _store(worker, observe)
    raw = dict.fromkeys(_SESSIONS, 11000.0)
    store.save(_minute(symbol, raw, adjusted=False))
    store.save(_daily(symbol, {d: v * 0.91 for d, v in raw.items()}, adjusted=True))
    worker._run_bar_integrity_census_once(now=_NOW)


def test_reconcile_consumes_the_census_rows_end_to_end(monkeypatch, tmp_path, capsys):
    """§3-O 계약 — 대조가 읽는 키를 census 가 실제로 생산한다(스텁 원장 아님)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    _write_feed(observe, [{
        "market": "KR", "symbol": "052710", "filed_date": "2026-09-03",
        "title": "무상증자결정",
    }])

    assert worker._run_suspect_ca_reconcile_once(now=_LATER) is True
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["flagged"] == 1 and report["confirmed"] == 1
    assert report["precision"] == 1.0
    assert report["precision_floor"] == 0.80 and report["meets_floor"] is True
    assert report["status"] == "MEETS_FLOOR"
    assert report["uncovered_flags"] == 0 and report["pending_horizon"] == 0
    assert "suspect CA reconcile" in capsys.readouterr().out
    # 같은 KST 날짜 재실행은 no-op(스탬프 멱등).
    assert worker._run_suspect_ca_reconcile_once(now=_LATER) is False


def test_a_symbol_the_disclosure_feed_never_covered_is_not_a_false_positive(
    monkeypatch, tmp_path
):
    """원칙 D — 못 잰 것을 오탐으로 세면 precision 이 데이터 결손 때문에 떨어진다."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    _write_feed(observe, [{
        "market": "KR", "symbol": "005930", "filed_date": "2026-09-03", "title": "무상증자결정",
    }])

    worker._run_suspect_ca_reconcile_once(now=_LATER)
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["flagged"] == 0                    # 분모 밖
    assert report["uncovered_flags"] == 1
    assert report["precision"] is None               # 0.0 이 아니다
    assert report["status"] == "INSUFFICIENT_SAMPLE"


def test_a_covered_symbol_without_a_ca_filing_is_a_measured_false_positive(
    monkeypatch, tmp_path
):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    _write_feed(observe, [{
        "market": "KR", "symbol": "052710", "filed_date": "2026-09-03",
        "title": "단일판매ㆍ공급계약체결",     # 조정기준을 옮기지 않는 공시
    }])

    worker._run_suspect_ca_reconcile_once(now=_LATER)
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["flagged"] == 1 and report["confirmed"] == 0
    assert report["precision"] == 0.0
    assert report["meets_floor"] is False
    assert report["status"] == "OBSERVATION_ONLY_DOWNGRADE"   # 기준 미달 = 관측축 강등


def test_flags_before_the_d5_horizon_are_pending_not_judged(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    _write_feed(observe, [])

    worker._run_suspect_ca_reconcile_once(now=_NOW)   # 관측 당일
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["pending_horizon"] == 1
    assert report["flagged"] == 0
    assert report["status"] == "INSUFFICIENT_SAMPLE"


def test_liberal_title_terms_outside_the_severity_table_still_match(monkeypatch, tmp_path):
    """액면분할은 severity 표에 없지만 조정기준은 확실히 옮긴다(계약 각인 그대로)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    _write_feed(observe, [{
        "market": "KR", "symbol": "052710", "filed_date": "2026-09-02", "title": "주식분할결정",
    }])

    worker._run_suspect_ca_reconcile_once(now=_LATER)
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["confirmed"] == 1 and report["precision"] == 1.0


def test_corrupt_ledger_line_does_not_kill_the_reconcile(monkeypatch, tmp_path):
    from stockbot.shared.paths import bar_integrity_verdict_log_path

    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_suspect_ca(worker, observe)
    base = bar_integrity_verdict_log_path(observe)
    partition = next(base.parent.glob(f"{base.stem}-*.jsonl"))
    with partition.open("a", encoding="utf-8") as handle:
        handle.write("{not json\n")
    _write_feed(observe, [{
        "market": "KR", "symbol": "052710", "filed_date": "2026-09-03", "title": "무상증자결정",
    }])

    assert worker._run_suspect_ca_reconcile_once(now=_LATER) is True
    report = json.loads((observe / "suspect_ca_reconcile_report.json").read_text("utf-8"))
    assert report["flagged"] == 1 and report["confirmed"] == 1


# ── 데몬 계약 ───────────────────────────────────────────────────────────────────────────

def test_each_slot_failure_is_isolated_and_never_stops_the_daemon(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    calls: list[str] = []

    def _boom(*_a, **_k):
        calls.append("census")
        raise RuntimeError("census exploded")

    def _reconcile(*_a, **_k):
        calls.append("reconcile")
        raise KeyboardInterrupt                       # 루프 종료용

    monkeypatch.setattr(worker, "_run_bar_integrity_census_once", _boom)
    monkeypatch.setattr(worker, "_run_suspect_ca_reconcile_once", _reconcile)
    with contextlib.suppress(KeyboardInterrupt):
        worker._bar_integrity_census_loop()
    # census 예외가 같은 사이클의 대조를 건너뛰게 하지 않는다.
    assert calls == ["census", "reconcile"]
    assert "bar integrity census failed" in capsys.readouterr().err


def test_daemon_thread_is_started_once_and_named(monkeypatch, tmp_path):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(worker, "_bar_integrity_census_loop", lambda: None)
    first = worker._start_bar_integrity_census()
    assert first.name == "desk-bar-integrity-census" and first.daemon is True
    first.join(timeout=5)
    second = worker._start_bar_integrity_census()
    assert second is not first or not first.is_alive()


def test_the_worker_boot_starts_the_census_daemon():
    """배선 락 — 슬롯이 있어도 부팅이 안 부르면 생산자는 여전히 0 이다."""
    import ast

    tree = ast.parse(_WORKER.read_text(encoding="utf-8"))
    called = {
        node.func.id
        for node in ast.walk(tree)
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
    }
    assert "_start_bar_integrity_census" in called
