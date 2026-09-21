"""S8 E-4c — `stockcore` lake 바인딩 (`rust/stock-py/src/lake_io.rs`).

대조 대상은 네 함수뿐이다: `lake_commit_bars` · `lake_read_bars` · `lake_current_generation` ·
`lake_recover`. 커밋 원자성·crash 매트릭스는 `rust/stock-lake` 의 골든이 증명하므로 여기서는
**Python 경계**만 본다 — 행 dict 가 14 열 계약을 정확히 지키는지, 위반이 조용한 기본값 대신
위치를 담은 `ValueError` 로 올라오는지, CAS 와 멱등 재시도가 Python 에서 그대로 보이는지.

`stockcore` 미설치는 skip 이 아니라 실패다(미설치를 통과로 위장하면 아무것도 대조하지 않으면서
PASS 를 보고한다). 빌드 = `cd rust/stock-py && maturin develop --release`.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover - 미설치는 통과가 아니라 결함이다
    pytest.fail(
        "stockcore 가 설치되어 있지 않다 — `cd rust/stock-py && "
        "VIRTUAL_ENV=<repo>/.venv maturin develop --release` 를 먼저 실행한다. "
        f"({exc})",
        pytrace=False,
    )

#: 계약 정본. `lake.layout` 항목의 기간 표를 runtime 과 대조한다.
_ABI_PATH = Path(__file__).resolve().parents[2] / "strategies" / "schema" / "semantic_abi.v1.json"

MARKET = "KR"
TF = "D1"
DATE = "2026-09-19"
#: `D1` 파티션은 거래일이 아니라 **한 달**이다(`stock_domain::lake::bars_period`).
PARTITION = f"market={MARKET}/tf={TF}/period=2026-09"
WRITER = "test.lake_bindings"
REVISIONS = ["krx_openapi:2026-09-19:sto/stk_bydd_trd:deadbeef"]
#: 2026-09-19 09:00 KST = 20,715일 × 86,400초 × 1e9 (KST 09:00 = 같은 날 00:00 UTC).
TS_NS = 20_715 * 86_400 * 1_000_000_000


def bar(symbol: str, *, base: int = 71_000, turnover: int | None = 880_000) -> dict[str, Any]:
    """계약을 지키는 bars 행 하나(기하 = low ≤ min(open, close) ≤ max(open, close) ≤ high)."""
    return {
        "instrument_id": symbol,
        "market": MARKET,
        "ts_ns": TS_NS,
        "open": base,
        "high": base + 1_000,
        "low": base - 500,
        "close": base + 500,
        "price_scale": 0,
        "volume": 12_345,
        "turnover": turnover,
        "pit_available_at_ns": TS_NS + 8 * 3_600 * 10**9,
        "quality": "HEALTHY",
        "source_id": "krx_openapi",
        "revision": 0,
    }


@pytest.fixture
def rows() -> list[dict[str, Any]]:
    return [bar("005930"), bar("000660", base=180_000), bar("035720", turnover=None)]


def commit(root: Any, rows: list[dict[str, Any]], *, expected_prev: int = 0) -> dict[str, Any]:
    return stockcore.lake_commit_bars(
        str(root),
        MARKET,
        TF,
        DATE,
        rows,
        writer_id=WRITER,
        source_revisions=REVISIONS,
        expected_prev=expected_prev,
    )


# ── 왕복 ────────────────────────────────────────────────────────────────────


def test_commit_read_round_trip_is_identical(tmp_path, rows) -> None:
    summary = commit(tmp_path, rows)
    assert summary["generation"] == 1
    assert summary["partition"] == PARTITION
    assert summary["rows"] == 3
    assert summary["source_revisions"] == REVISIONS
    assert [entry["rows"] for entry in summary["files"]] == [3]
    assert len(summary["files"][0]["sha256"]) == 64

    outcome = stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE)
    assert outcome["generation"] == 1
    assert outcome["quarantined"] == []
    # 기간 파티션은 여러 실행이 한 세대에 누적되므로 다음 커밋이 계보를 이어받아야 한다.
    assert outcome["source_revisions"] == REVISIONS
    # 열 집합·값·None 이 그대로 돌아온다. turnover 없음은 0 이 아니라 None 이다.
    by_symbol = {row["instrument_id"]: row for row in outcome["rows"]}
    assert set(by_symbol) == {"005930", "000660", "035720"}
    for source in rows:
        assert by_symbol[source["instrument_id"]] == source
    assert by_symbol["035720"]["turnover"] is None


def test_read_without_commit_is_an_error_not_an_empty_partition(tmp_path) -> None:
    with pytest.raises(RuntimeError, match="has no committed generation"):
        stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE)


def test_verify_argument_is_checked(tmp_path, rows) -> None:
    commit(tmp_path, rows)
    assert stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE, verify="none")["rows"]
    with pytest.raises(ValueError, match="verify"):
        stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE, verify="crc32")


# ── 행 계약 ─────────────────────────────────────────────────────────────────


def test_missing_key_is_a_positioned_value_error(tmp_path, rows) -> None:
    del rows[1]["close"]
    with pytest.raises(ValueError, match=r"rows\[1\].*close"):
        commit(tmp_path, rows)


def test_wrong_type_is_a_positioned_value_error(tmp_path, rows) -> None:
    rows[2]["volume"] = "12345"
    with pytest.raises(ValueError, match=r"rows\[2\].*volume"):
        commit(tmp_path, rows)


def test_bool_is_not_accepted_as_an_integer(tmp_path, rows) -> None:
    # bool 은 CPython 에서 int 의 하위형이라 검사하지 않으면 True 가 1 로 커밋된다.
    rows[0]["revision"] = True
    with pytest.raises(ValueError, match=r"rows\[0\].*bool"):
        commit(tmp_path, rows)


def test_unknown_key_is_refused(tmp_path, rows) -> None:
    rows[0]["adjusted_close"] = 71_500
    with pytest.raises(ValueError, match=r"rows\[0\].*adjusted_close"):
        commit(tmp_path, rows)


def test_unknown_quality_code_is_refused(tmp_path, rows) -> None:
    rows[1]["quality"] = "OK"
    with pytest.raises(ValueError, match=r"rows\[1\].*quality"):
        commit(tmp_path, rows)


def test_row_market_must_match_the_partition(tmp_path, rows) -> None:
    rows[2]["market"] = "US"
    with pytest.raises(ValueError, match=r"rows\[2\].*market"):
        commit(tmp_path, rows)


def test_impossible_bar_geometry_is_refused(tmp_path, rows) -> None:
    rows[0]["low"] = rows[0]["high"] + 1
    with pytest.raises(ValueError, match=r"rows\[0\]"):
        commit(tmp_path, rows)


def test_empty_rows_do_not_create_a_generation(tmp_path) -> None:
    with pytest.raises(ValueError, match="rows"):
        commit(tmp_path, [])
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) is None


def test_refused_rows_leave_nothing_committed(tmp_path, rows) -> None:
    rows[1]["quality"] = "OK"
    with pytest.raises(ValueError):
        commit(tmp_path, rows)
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) is None


# ── CAS·멱등 ────────────────────────────────────────────────────────────────


def test_expected_prev_mismatch_is_a_cas_failure(tmp_path, rows) -> None:
    commit(tmp_path, rows)
    with pytest.raises(RuntimeError, match="generation"):
        commit(tmp_path, rows, expected_prev=5)
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) == 1


def test_same_rows_and_provenance_return_the_same_generation(tmp_path, rows) -> None:
    first = commit(tmp_path, rows)
    again = commit(tmp_path, rows, expected_prev=0)
    assert again["generation"] == first["generation"] == 1
    assert again["manifest_sha256"] == first["manifest_sha256"]
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) == 1


def test_same_bytes_with_different_provenance_is_refused(tmp_path, rows) -> None:
    commit(tmp_path, rows)
    with pytest.raises(RuntimeError, match="provenance"):
        stockcore.lake_commit_bars(
            str(tmp_path),
            MARKET,
            TF,
            DATE,
            rows,
            writer_id=WRITER,
            source_revisions=["krx_openapi:2026-09-19:sto/stk_bydd_trd:0000"],
            expected_prev=0,
        )


# ── generation·복구 ─────────────────────────────────────────────────────────


def test_current_generation_and_recover(tmp_path, rows) -> None:
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) is None
    commit(tmp_path, rows)
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) == 1

    report = stockcore.lake_recover(str(tmp_path), "bars", PARTITION, 60 * 10**9)
    assert report["current"] == 1
    assert report["is_clean"] is True
    assert report["removed_temp_dirs"] == []
    assert report["broken_lock"] is None
    # 복구 뒤에도 커밋된 generation 은 그대로 읽힌다.
    assert stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE)["generation"] == 1


def test_recover_removes_writer_leftovers_but_not_the_committed_generation(tmp_path, rows) -> None:
    commit(tmp_path, rows)
    stray = tmp_path / "bars" / PARTITION / "_tmp" / "ghost-1-2-3"
    stray.mkdir(parents=True)
    (stray / "part-0000.parquet").write_bytes(b"truncated")

    report = stockcore.lake_recover(str(tmp_path), "bars", PARTITION, 60 * 10**9)
    assert report["removed_temp_dirs"] == ["ghost-1-2-3"]
    assert report["is_clean"] is False
    assert report["current"] == 1
    assert not stray.exists()
    assert len(stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE)["rows"]) == 3


def test_bucketed_commit_requires_one_partition_per_call(tmp_path) -> None:
    # 버킷 = fnv1a64(instrument_id) % buckets. 한 커밋은 파티션 하나이므로 서로 다른 버킷의
    # 종목이 섞이면 위치를 담은 거부다(호출자가 버킷 번호를 계산할 필요는 없다).
    mixed = [bar("005930"), bar("000660"), bar("035720")]
    for row in mixed:
        row["ts_ns"] = TS_NS
    with pytest.raises(ValueError, match=r"rows\[[12]\].*bucket"):
        stockcore.lake_commit_bars(
            str(tmp_path),
            MARKET,
            "M5",
            DATE,
            mixed,
            writer_id=WRITER,
            source_revisions=REVISIONS,
            expected_prev=0,
            buckets=16,
        )


def test_bucketed_commit_round_trip(tmp_path) -> None:
    single = [bar("005930")]
    summary = stockcore.lake_commit_bars(
        str(tmp_path),
        MARKET,
        "M5",
        DATE,
        single,
        writer_id=WRITER,
        source_revisions=REVISIONS,
        expected_prev=0,
        buckets=16,
    )
    assert summary["partition"].startswith(f"market={MARKET}/tf=M5/date={DATE}/bucket=")
    outcome = stockcore.lake_read_bars(
        str(tmp_path), MARKET, "M5", DATE, buckets=16, bucket_of="005930"
    )
    assert outcome["rows"] == single
    with pytest.raises(ValueError, match="bucket_of"):
        stockcore.lake_read_bars(str(tmp_path), MARKET, "M5", DATE, buckets=16)


# ── 기간 파티션 (S8 E-5a) ───────────────────────────────────────────────────


def test_partition_period_matches_the_semantic_abi_table() -> None:
    """`lake.layout` 의 tf 별 기간 표 ↔ runtime 출력 (8 tf 전수).

    `test_stockcore_conformance.py::test_lake_partition_matches_schema` 는 단일 예시만 본다.
    기간 grain 은 tf 마다 다르므로 전수 대조가 아니면 한 tf 가 조용히 어긋날 수 있다.
    """
    abi = json.loads(_ABI_PATH.read_text(encoding="utf-8"))
    spec = next(item for item in abi["items"] if item["id"] == "lake.layout")["partition"]

    table = spec["period_by_timeframe"]
    assert set(table) == set(stockcore.enum_values("timeframe.enum")), (
        "기간 표는 Timeframe 전수를 덮어야 한다 — 빠진 tf 는 기본값으로 떨어진다"
    )
    for tf, declared in table.items():
        period = stockcore.bars_period(tf, "2026-09-19")
        assert period["grain"] == declared["grain"], tf
        # 스키마는 모양(`period=YYYY-MM`)을, runtime 은 값(`period=2026-09`)을 말한다.
        assert period["segment"].split("=")[0] == declared["segment"].split("=")[0], tf
        assert len(period["segment"]) == len(declared["segment"]), tf
        assert stockcore.bars_partition("KR", tf, "2026-09-19").endswith(period["segment"]), tf

    for example in spec["examples"]:
        got = stockcore.bars_partition(example["market"], example["tf"], example["date_iso"])
        assert got == example["bars"], example
        prefix = example["bars_bucketed_prefix"]
        if prefix is None:
            with pytest.raises(ValueError, match="buckets"):
                stockcore.bars_partition_bucketed(
                    example["market"], example["tf"], example["date_iso"], "005930", 16
                )
        else:
            bucketed = stockcore.bars_partition_bucketed(
                example["market"], example["tf"], example["date_iso"], "005930", 16
            )
            assert bucketed.startswith(prefix), example


def test_every_day_of_a_month_commits_to_the_same_d1_partition(tmp_path) -> None:
    # 같은 달의 다른 거래일을 주면 파티션은 같고, 세대는 스냅샷이므로 두 번째 커밋은 첫 행을
    # 함께 실어야 한다(그 책임은 호출자 = ingest job 에 있다 — 여기서는 좌표만 확인한다).
    first = [bar("005930")]
    summary = stockcore.lake_commit_bars(
        str(tmp_path), MARKET, TF, "2026-09-01", first,
        writer_id=WRITER, source_revisions=REVISIONS, expected_prev=0,
    )
    assert summary["partition"] == PARTITION
    for day in ("2026-09-15", "2026-09-30"):
        assert stockcore.lake_read_bars(str(tmp_path), MARKET, TF, day)["rows"] == first
    # 다음 달은 다른 파티션이라 아직 아무것도 커밋되지 않았다.
    with pytest.raises(RuntimeError, match="has no committed generation"):
        stockcore.lake_read_bars(str(tmp_path), MARKET, TF, "2026-10-01")
