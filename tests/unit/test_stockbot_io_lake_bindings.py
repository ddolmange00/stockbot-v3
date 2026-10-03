"""S8 E-4c — `stockcore` lake 바인딩 (`rust/stock-py/src/lake_io.rs`).

대조 대상 = bars 전용 `lake_commit_bars` · `lake_read_bars`, canonical source 일반 함수
`lake_commit_rows` · `lake_read_rows` · `canonical_partition`(S8 E-5c), 시장 범위 feature
`lake_commit_features` · `lake_read_features` · `market_features_partition`(DAT-22), 그리고
`lake_current_generation` · `lake_recover` · `lake_gc`. 커밋 원자성·crash 매트릭스는 `rust/stock-lake` 의
골든이, 행 규칙 전수는 `rust/stock-domain/tests/golden_canonical.rs` · `rust/stock-lake/tests/
golden_features.rs` 가 증명하므로 여기서는
**Python 경계**만 본다 — 행 dict 가 열 계약을 정확히 지키는지, 위반이 조용한 기본값 대신
위치를 담은 `ValueError` 로 올라오는지, CAS 와 멱등 재시도가 Python 에서 그대로 보이는지.

`stockcore` 미설치는 skip 이 아니라 실패다(미설치를 통과로 위장하면 아무것도 대조하지 않으면서
PASS 를 보고한다). 빌드 = `cd rust/stock-py && maturin develop --release`.
"""

from __future__ import annotations

import hashlib
import json
import time
from decimal import Decimal
from fractions import Fraction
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


# ── gc ──────────────────────────────────────────────────────────────────────


def generation_dirs(root: Path) -> list[str]:
    """파티션에 남아 있는 세대 디렉터리 이름(`gen-<n>`), 세대 순."""
    partition_dir = root / "bars" / PARTITION
    return sorted(
        (path.name for path in partition_dir.iterdir() if path.is_dir() and path.name.startswith("gen-")),
        key=lambda name: int(name.removeprefix("gen-")),
    )


def pin_authority(root: Path, *generations: int) -> dict[str, str]:
    fixture = (
        Path(__file__).resolve().parents[2]
        / "rust/stock-runtime/tests/fixtures/lake_pin_evidence.json"
    )
    evidence = json.loads(fixture.read_text(encoding="utf-8"))
    evidence["trials"][0]["data_generations"] = [
        json.dumps(
            {
                "schema_version": "lake_generation.v1",
                "dataset": "bars",
                "partition": PARTITION,
                "generation": generation,
            },
            separators=(",", ":"),
        )
        for generation in generations
    ]
    encoded = json.dumps(evidence)
    _, binding = stockcore.lake_pins(str(root), encoded)
    return {"evidence_json": encoded, "binding_sha256": binding}


def test_gc_collects_superseded_generations_but_not_current_or_pinned(tmp_path) -> None:
    """월 파티션은 커밋마다 그 달 전체를 다시 쓴다 — gc 가 없으면 세대가 그대로 쌓인다
    (실측 16.9×, `docs/research/2026-09-21-lake-partition-bench/` §결론 4)."""
    # 세대 3개. 행이 늘어야 바이트가 달라져 다음 세대가 발행된다.
    rows = [bar("005930")]
    commit(tmp_path, rows, expected_prev=0)
    rows = [*rows, bar("000660", base=180_000)]
    commit(tmp_path, rows, expected_prev=1)
    rows = [*rows, bar("035720", turnover=None)]
    commit(tmp_path, rows, expected_prev=2)
    assert generation_dirs(tmp_path) == ["gen-1", "gen-2", "gen-3"]
    assert stockcore.lake_current_generation(str(tmp_path), "bars", PARTITION) == 3

    # grace 0 = "즉시 삭제"는 유예가 아니다. reader 가 CURRENT 를 읽고 파일을 열기까지의 창
    # (60s)이 바닥이고 호출자가 낮출 수 없다.
    with pytest.raises(ValueError, match="grace_ns"):
        stockcore.lake_gc(
            str(tmp_path),
            "bars",
            PARTITION,
            grace_ns=0,
            quarantine_grace_ns=0,
            now_ns=0,
            **pin_authority(tmp_path, 1),
        )
    assert generation_dirs(tmp_path) == ["gen-1", "gen-2", "gen-3"]

    # `committed_at_ns` 는 lake 가 실시계로 찍으므로, 유예를 넘기려면 now 를 미래로 준다.
    future = time.time_ns() + 2 * 86_400 * 10**9
    pinned_run = stockcore.lake_gc(
        str(tmp_path),
        "bars",
        PARTITION,
        grace_ns=61 * 10**9,
        quarantine_grace_ns=61 * 10**9,
        now_ns=future,
        **pin_authority(tmp_path, 1),
    )
    # pin 은 grace 와 무관하다 — 재생이 아직 그 세대를 가리키고 있다는 진술이다.
    assert pinned_run["current"] == 3
    assert pinned_run["collected"] == [2]
    assert pinned_run["retained_pinned"] == [1]
    assert pinned_run["retained_in_grace"] == []
    assert pinned_run["skipped_uncommitted"] == []
    assert pinned_run["skipped_corrupt"] == []
    assert pinned_run["collected_quarantine"] == []
    assert generation_dirs(tmp_path) == ["gen-1", "gen-3"]

    # 같은 권위를 재사용해도 재생이 붙잡은 세대는 남는다.
    second = stockcore.lake_gc(
        str(tmp_path),
        "bars",
        PARTITION,
        grace_ns=61 * 10**9,
        quarantine_grace_ns=61 * 10**9,
        now_ns=future,
        **pin_authority(tmp_path, 1),
    )
    assert second["collected"] == []
    assert second["retained_pinned"] == [1]
    assert generation_dirs(tmp_path) == ["gen-1", "gen-3"]

    # 수거된 세대의 manifest 는 지워지지 않고 tombstone 으로 남는다 — 데이터 삭제 전에
    # 이름을 바꾸므로 중간에 죽어도 reader 가 없는 파일을 가리키는 manifest 를 따라가지 않는다.
    manifests = sorted(p.name for p in (tmp_path / "bars" / PARTITION / "_manifests").iterdir())
    assert manifests == [
        "gen-0000000001.json",
        "gen-0000000002.json.tombstone",
        "gen-0000000003.json",
    ]
    # CURRENT 는 그대로 읽힌다.
    outcome = stockcore.lake_read_bars(str(tmp_path), MARKET, TF, DATE)
    assert outcome["generation"] == 3
    assert len(outcome["rows"]) == 3


def test_gc_keeps_everything_inside_the_grace_window(tmp_path, rows) -> None:
    """유예 안이면 CURRENT 보다 오래됐어도 남는다 — 이유가 `retained_in_grace` 로 드러난다."""
    commit(tmp_path, [rows[0]], expected_prev=0)
    commit(tmp_path, rows[:2], expected_prev=1)

    report = stockcore.lake_gc(
        str(tmp_path),
        "bars",
        PARTITION,
        grace_ns=86_400 * 10**9,
        quarantine_grace_ns=86_400 * 10**9,
        now_ns=time.time_ns(),
        **pin_authority(tmp_path, 2),
    )
    assert report["current"] == 2
    assert report["collected"] == []
    assert report["retained_in_grace"] == [1]
    assert generation_dirs(tmp_path) == ["gen-1", "gen-2"]


def test_gc_refuses_to_run_while_a_writer_holds_the_partition(tmp_path, rows) -> None:
    """살아 있는 `_lock` 은 기다리지 않고 `RuntimeError` 다 — 쓰고 있는 writer 의 디렉터리를
    청소가 치우면 crash 가 데이터 손실이 된다."""
    commit(tmp_path, rows)
    lock = tmp_path / "bars" / PARTITION / "_lock"
    lock.write_text(
        json.dumps({"writer_id": "other", "pid": 1, "acquired_at_ns": time.time_ns()}),
        encoding="utf-8",
    )
    with pytest.raises(RuntimeError):
        stockcore.lake_gc(
            str(tmp_path),
            "bars",
            PARTITION,
            grace_ns=61 * 10**9,
            quarantine_grace_ns=61 * 10**9,
            now_ns=time.time_ns(),
            **pin_authority(tmp_path, 1),
        )
    lock.unlink()
    assert generation_dirs(tmp_path) == ["gen-1"]


def test_gc_requires_current_authority_instead_of_raw_pins(tmp_path, rows) -> None:
    """Missing authority and raw empty pins both fail before GC."""
    commit(tmp_path, rows)
    with pytest.raises(TypeError, match="evidence_json"):
        stockcore.lake_gc(
            str(tmp_path),
            "bars",
            PARTITION,
            grace_ns=61 * 10**9,
            quarantine_grace_ns=61 * 10**9,
            now_ns=time.time_ns(),
        )
    with pytest.raises(TypeError, match="pinned"):
        stockcore.lake_gc(
            str(tmp_path),
            "bars",
            PARTITION,
            grace_ns=61 * 10**9,
            quarantine_grace_ns=61 * 10**9,
            now_ns=time.time_ns(),
            pinned=[],
        )
    assert generation_dirs(tmp_path) == ["gen-1"]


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


# ── canonical source 데이터셋 (S8 E-5c) ──────────────────────────────────────
#
# `lake_commit_rows` · `lake_read_rows` 는 dataset 일반 함수다. 여기서 보는 것은 세 가지뿐이다:
# ① 행 dict ↔ Arrow 표기(날짜 = ISO 문자열, 다이제스트 = hex, 없는 값 = None)가 왕복에서
# 그대로인가 ② `stock_domain::canonical` 의 행 규칙 위반이 위치를 담은 `ValueError` 인가
# ③ 거부된 커밋이 generation 을 만들지 않는가. 규칙 자체의 전수 대조는 Rust 골든
# (`rust/stock-domain/tests/golden_canonical.rs`)이 한다.

FUNDAMENTALS_PARTITION = "market=KR/period=2025"
#: DAT-24c 원천 계열 배치 — events 는 market/source/period.
EVENTS_PARTITION = "market=US/source=sec_edgar/period=2026"
CA_PARTITION = "market=US/period=2026"


def fundamentals_row(**overrides: Any) -> dict[str, Any]:
    row: dict[str, Any] = {
        "fact_id": "fact:fictional-dart-2025-fy-revenue:r0",
        "instrument_id": "KR-000000123",
        "fiscal_start": "2025-01-01",
        "fiscal_end": "2025-12-31",
        "fiscal_kind": "FY",
        "metric_id": "FS.REVENUE",
        "source_metric_id": "ifrs-full_Revenue",
        "value_raw": 123_456_789_000,
        "value_scale": 0,
        "unit": "KRW",
        "currency": "KRW",
        "source_id": "DART_XBRL:fictional-v1",
        "source_revision": "sha256:1111",
        # DART 는 접수 '날짜'만 준다 — 00:00 으로 stamp 하지 않고 다음 세션부터 쓴다.
        "occurred_at_ns": None,
        "available_at_ns": None,
        "available_date": "2026-03-31",
        "availability_policy": "NEXT_SESSION",
        "ingested_at_ns": 1_774_949_400_000_000_000,
        "quality": "HEALTHY",
        "revision": 0,
        "supersedes": None,
        "source_filing_id": "20999999999999",
        "source_form": "ANNUAL_REPORT",
        "source_fy": 2025,
        "source_fp": "FY",
    }
    row.update(overrides)
    return row


def event_row(**overrides: Any) -> dict[str, Any]:
    payload = '{"form":"8-K","item":"2.02","summary":"fictional earnings release"}'
    row: dict[str, Any] = {
        "event_id": "event:fictional-sec-0000123456-26-000001:r0",
        "instrument_id": "US-000000456",
        "source_id": "sec_edgar",
        "source_event_id": "0000123456-26-000001",
        "event_kind": "MATERIAL_EVENT",
        "source_event_kind": "8-K:2.02",
        "occurred_at_ns": 1_784_743_200_000_000_000,
        "available_at_ns": 1_784_744_100_000_000_000,
        "available_date": "2026-07-22",
        "availability_policy": "EXACT",
        "ingested_at_ns": 1_784_744_115_000_000_000,
        "revision": 0,
        "supersedes": None,
        "payload_json": payload,
        "payload_sha256": hashlib.sha256(payload.encode()).hexdigest(),
        "quality": "HEALTHY",
    }
    row.update(overrides)
    if "payload_json" in overrides and "payload_sha256" not in overrides:
        row["payload_sha256"] = hashlib.sha256(row["payload_json"].encode()).hexdigest()
    return row


def action_row(**overrides: Any) -> dict[str, Any]:
    row: dict[str, Any] = {
        "action_row_id": "ca-row:fictional-split:r0:raw",
        "action_id": "ca:fictional-split-2026",
        "record_kind": "RAW_EVENT",
        "instrument_id": "US-000000789",
        "action_kind": "SPLIT",
        "ex_date": "2026-08-17",
        "record_date": "2026-08-14",
        "pay_date": None,
        "ratio_num": 2,
        "ratio_den": 1,
        "cash_amount_raw": None,
        "cash_amount_scale": None,
        "currency": None,
        "announced_at_ns": 1_785_868_200_000_000_000,
        "effective_at_ns": 1_786_955_400_000_000_000,
        "available_at_ns": 1_785_868_200_000_000_000,
        "available_date": "2026-08-04",
        "availability_policy": "EXACT",
        "ingested_at_ns": 1_785_868_210_000_000_000,
        "factor_price_num": None,
        "factor_price_den": None,
        "factor_qty_num": None,
        "factor_qty_den": None,
        "factor_policy_version": None,
        "derived_from_action_id": None,
        "source_id": "US_CA_SOURCE:fictional-v1",
        "source_revision": "sha256:2222",
        "revision": 0,
        "supersedes": None,
        "quality": "HEALTHY",
    }
    row.update(overrides)
    return row


def commit_rows(root: Any, dataset: str, partition: str, rows: list[dict[str, Any]]) -> dict:
    return stockcore.lake_commit_rows(
        str(root),
        dataset,
        partition,
        rows,
        writer_id=WRITER,
        source_revisions=REVISIONS,
        expected_prev=0,
    )


def test_canonical_partitions_come_from_rust() -> None:
    assert (
        stockcore.canonical_partition("fundamentals", "2025-12-31", market="KR")
        == FUNDAMENTALS_PARTITION
    )
    assert (
        stockcore.canonical_partition(
            "events", "2026-07-22", market="US", source_id="sec_edgar", event_kind="MATERIAL_EVENT"
        )
        == EVENTS_PARTITION
    )
    # 한 덤프의 여러 피드(luxalgo_mt)는 종류마다 계열이 갈린다.
    assert (
        stockcore.canonical_partition(
            "events", "2026-07-22", market="US", source_id="luxalgo_mt", event_kind="INSTITUTIONAL_HOLDING"
        )
        == "market=US/source=luxalgo_mt_institutional_holding/period=2026"
    )
    # 원천 없이 부르면 옛 배치(market/period)로 쓰려던 호출자다 — 거부.
    with pytest.raises(ValueError, match="source_id"):
        stockcore.canonical_partition("events", "2026-07-22", market="US")
    with pytest.raises(ValueError, match="events 파티션 전용"):
        stockcore.canonical_partition("fundamentals", "2025-12-31", market="KR", source_id="x")
    with pytest.raises(ValueError, match="source_id"):
        stockcore.canonical_partition(
            "events", "2026-07-22", market="US", source_id="SEC_EDGAR:v1", event_kind="X"
        )
    assert (
        stockcore.canonical_partition("corporate_actions", "2026-08-17", market="US")
        == CA_PARTITION
    )
    # 시장 전체 공지는 어느 시장도 아니다 — KR/US 어느 쪽 스캔에도 묻히면 안 된다.
    assert (
        stockcore.canonical_partition("events", "2026-07-22", source_id="exchange_notice", event_kind="MARKET_NOTICE")
        == "market=GLOBAL/source=exchange_notice/period=2026"
    )
    with pytest.raises(ValueError, match="market"):
        stockcore.canonical_partition("fundamentals", "2025-12-31")
    with pytest.raises(ValueError, match="canonical source dataset"):
        stockcore.canonical_partition("bars", "2025-12-31", market="KR")


def test_fundamentals_round_trip_and_row_rules(tmp_path) -> None:
    rows = [
        fundamentals_row(),
        # 정정 공시 = 덮어쓰기가 아니라 revision+1 + supersedes.
        fundamentals_row(
            fact_id="fact:fictional-dart-2025-fy-revenue:r1",
            value_raw=123_400_000_000,
            revision=1,
            supersedes="fact:fictional-dart-2025-fy-revenue:r0",
        ),
    ]
    summary = commit_rows(tmp_path, "fundamentals", FUNDAMENTALS_PARTITION, rows)
    assert summary["generation"] == 1
    assert summary["rows"] == 2

    outcome = stockcore.lake_read_rows(str(tmp_path), "fundamentals", FUNDAMENTALS_PARTITION)
    assert outcome["generation"] == 1
    assert outcome["quarantined"] == []
    assert outcome["source_revisions"] == REVISIONS
    # 날짜는 ISO 문자열로, 없는 값은 None 으로 그대로 돌아온다(0·"" 강등 없음).
    assert outcome["rows"] == rows

    # 날짜만 있는 공시를 00:00 으로 stamp 하는 것은 없는 사실을 만드는 것이다.
    midnight = 20_543 * 86_400 * 10**9  # 2026-03-31 00:00:00 UTC
    bad = [fundamentals_row(available_at_ns=midnight, availability_policy="EXACT")]
    with pytest.raises(ValueError, match=r"rows\[0\].available_at_ns"):
        commit_rows(tmp_path / "reject", "fundamentals", FUNDAMENTALS_PARTITION, bad)
    assert (
        stockcore.lake_current_generation(
            str(tmp_path / "reject"), "fundamentals", FUNDAMENTALS_PARTITION
        )
        is None
    )

    # 해소되지 않은 provider 티커는 영구 id 가 아니다.
    with pytest.raises(ValueError, match=r"rows\[0\].instrument_id"):
        commit_rows(
            tmp_path / "ticker",
            "fundamentals",
            FUNDAMENTALS_PARTITION,
            [fundamentals_row(instrument_id="005930")],
        )
    # 키 누락은 NULL 로 채우지 않는다.
    missing = fundamentals_row()
    del missing["currency"]
    with pytest.raises(ValueError, match=r"rows\[0\].*currency"):
        commit_rows(tmp_path / "missing", "fundamentals", FUNDAMENTALS_PARTITION, [missing])


def test_events_round_trip_and_payload_digest(tmp_path) -> None:
    rows = [
        event_row(),
        event_row(
            event_id="event:fictional-sec-0000123456-26-000002:r0",
            source_event_id="0000123456-26-000002",
            source_event_kind="8-K:5.02",
            payload_json='{"form":"8-K","item":"5.02","summary":"fictional officer change"}',
        ),
    ]
    summary = commit_rows(tmp_path, "events", EVENTS_PARTITION, rows)
    assert summary["generation"] == 1

    outcome = stockcore.lake_read_rows(str(tmp_path), "events", EVENTS_PARTITION)
    # 다이제스트는 64 자 hex 로 왕복한다.
    assert outcome["rows"] == rows

    # 시장 전체 공지는 종목이 없고, 그래서 market=GLOBAL 이다 — KR/US 스캔이 열지 않는
    # 파티션이고, 종목 시장 파티션에 넣으면 거부된다.
    notice = [
        event_row(
            event_id="event:fictional-market-notice:r0",
            instrument_id=None,
            source_id="exchange_notice",
            source_event_id="fictional-notice-1",
            event_kind="MARKET_NOTICE",
            source_event_kind=None,
            payload_json='{"notice":"fictional market holiday"}',
        )
    ]
    global_partition = stockcore.canonical_partition(
        "events", "2026-07-22", source_id="exchange_notice", event_kind="MARKET_NOTICE"
    )
    assert global_partition == "market=GLOBAL/source=exchange_notice/period=2026"
    commit_rows(tmp_path / "global", "events", global_partition, notice)
    assert (
        stockcore.lake_read_rows(str(tmp_path / "global"), "events", global_partition)["rows"]
        == notice
    )
    with pytest.raises(ValueError, match=r"rows\[0\]"):
        commit_rows(
            tmp_path / "misplaced", "events", "market=US/source=exchange_notice/period=2026", notice
        )

    # payload 를 고치고 옛 다이제스트를 남기면 증거가 증거가 아니게 된다.
    forged = [
        event_row(
            payload_json='{"form":"8-K","item":"2.02","summary":"edited"}',
            payload_sha256=rows[0]["payload_sha256"],
        )
    ]
    with pytest.raises(ValueError, match=r"rows\[0\].payload_sha256"):
        commit_rows(tmp_path / "forged", "events", EVENTS_PARTITION, forged)

    # IN-0053: 같은 dedup 키 + 다른 payload = CONFLICT, 마지막 쓰기 승리 없음.
    conflict = [
        event_row(),
        event_row(
            event_id="event:fictional-sec-0000123456-26-000001:r0:dup",
            payload_json='{"form":"8-K","item":"2.02","summary":"different"}',
        ),
    ]
    with pytest.raises(ValueError, match=r"rows\[1\].payload_sha256"):
        commit_rows(tmp_path / "conflict", "events", EVENTS_PARTITION, conflict)
    assert (
        stockcore.lake_current_generation(str(tmp_path / "conflict"), "events", EVENTS_PARTITION)
        is None
    )


def test_corporate_actions_round_trip_and_layer_rules(tmp_path) -> None:
    factor = action_row(
        action_row_id="ca-row:fictional-split:r0:factor",
        record_kind="ADJUSTMENT_FACTOR",
        factor_price_num=1,
        factor_price_den=2,
        factor_qty_num=2,
        factor_qty_den=1,
        factor_policy_version="split-rational-v1",
        derived_from_action_id="ca:fictional-split-2026",
        source_id="CANONICAL_CA_DERIVER:fictional-v1",
        source_revision="input:ca-row:fictional-split:r0:raw",
        ingested_at_ns=1_785_868_220_000_000_000,
    )
    rows = [action_row(), factor]
    summary = commit_rows(tmp_path, "corporate_actions", CA_PARTITION, rows)
    assert summary["generation"] == 1

    outcome = stockcore.lake_read_rows(str(tmp_path), "corporate_actions", CA_PARTITION)
    # 두 층이 한 파티션에 있다 — factor 는 자기가 나온 조건에서 한 디렉터리도 떨어지지 않는다.
    assert outcome["rows"] == rows

    # 부모 없는 factor 는 파생이 아니다.
    orphan = dict(factor)
    orphan["derived_from_action_id"] = None
    with pytest.raises(ValueError, match=r"rows\[0\].derived_from_action_id"):
        commit_rows(tmp_path / "orphan", "corporate_actions", CA_PARTITION, [orphan])

    # 현금 배당의 조정 계수는 정책·기준가가 정본에 고정되기 전까지 만들지 않는다.
    dividend_factor = dict(factor)
    dividend_factor["action_kind"] = "DIVIDEND"
    with pytest.raises(ValueError, match=r"rows\[0\].record_kind"):
        commit_rows(tmp_path / "dividend", "corporate_actions", CA_PARTITION, [dividend_factor])

    # 비율 분모 0 은 계수가 아니다.
    with pytest.raises(ValueError, match=r"rows\[0\].ratio_den"):
        commit_rows(
            tmp_path / "ratio",
            "corporate_actions",
            CA_PARTITION,
            [action_row(ratio_den=0)],
        )
    assert (
        stockcore.lake_current_generation(
            str(tmp_path / "ratio"), "corporate_actions", CA_PARTITION
        )
        is None
    )


def test_rows_must_belong_to_the_partition_they_are_committed_to(tmp_path) -> None:
    """파티션 경로는 안에 든 행에 대한 진술이다 (codex S2).

    market 은 `instrument_id` 네임스페이스(종목 없는 공지는 GLOBAL), period 는 그 데이터셋의
    시간축 연도(fundamentals = fiscal_end · events = 가용 시각 · corporate_actions =
    ex/effective)다. 어긋난 커밋은 아무 리더도 열지 않는 디렉터리에 행을 묻는다.
    """
    for dataset, partition, rows in [
        ("fundamentals", "market=US/period=2025", [fundamentals_row()]),
        ("fundamentals", "market=KR/period=2026", [fundamentals_row()]),
        ("events", "market=KR/source=sec_edgar/period=2026", [event_row()]),
        ("events", "market=US/source=massive_ca/period=2026", [event_row()]),
        ("events", "market=US/period=2026", [event_row()]),  # 옛 배치
        ("corporate_actions", "market=US/period=2025", [action_row()]),
    ]:
        with pytest.raises(ValueError, match=r"rows\[0\]"):
            commit_rows(tmp_path / dataset / partition.replace("/", "_"), dataset, partition, rows)


def test_event_payload_must_be_canonical_compact_json(tmp_path) -> None:
    """다이제스트는 '고쳐지지 않았다'만 증명한다 — 바이트가 무엇인지는 말하지 않는다.

    같은 내용을 공백·키 순서만 다르게 쓴 payload 는 다른 해시가 되고, 그러면 같은 사건이
    두 사건이 되어 IN-0053 dedup 이 영원히 걸리지 않는다.
    """
    for payload in (
        "8-K item 2.02",
        '["8-K","2.02"]',
        '{\n  "form": "8-K"\n}',
        '{"item":"2.02","form":"8-K"}',
    ):
        with pytest.raises(ValueError, match=r"rows\[0\].payload_json"):
            commit_rows(
                tmp_path / str(abs(hash(payload))),
                "events",
                EVENTS_PARTITION,
                [event_row(payload_json=payload)],
            )


def test_restatement_lineage_is_checked_within_the_commit(tmp_path) -> None:
    """정정은 같은 논리 사실의 직전 revision 을 가리켜야 한다 (codex S2)."""
    first = fundamentals_row()
    skipped = fundamentals_row(
        fact_id="fact:fictional-dart-2025-fy-revenue:r2",
        revision=2,
        supersedes=first["fact_id"],
    )
    with pytest.raises(ValueError, match=r"rows\[1\].supersedes"):
        commit_rows(tmp_path / "skipped", "fundamentals", FUNDAMENTALS_PARTITION, [first, skipped])

    # 같은 논리 사실 + 같은 revision 을 두 행이 주장할 수 없다.
    clash = fundamentals_row(fact_id="fact:other-filing:r0", value_raw=999)
    with pytest.raises(ValueError, match=r"rows\[1\].revision"):
        commit_rows(tmp_path / "clash", "fundamentals", FUNDAMENTALS_PARTITION, [first, clash])


def test_identical_rows_collapse_so_a_retry_is_not_a_conflict(tmp_path) -> None:
    """ack 유실 재전송 = 같은 사실의 재진술. 전 열이 같으면 한 행으로 접힌다 (codex S2)."""
    row = action_row()
    summary = commit_rows(tmp_path, "corporate_actions", CA_PARTITION, [row, dict(row)])
    assert summary["rows"] == 1
    assert stockcore.lake_read_rows(str(tmp_path), "corporate_actions", CA_PARTITION)["rows"] == [
        row
    ]


def test_date_only_availability_must_precede_ingest(tmp_path) -> None:
    """날짜만 있는 가용성도 순서가 있다 — 비교 단위는 두 쪽이 공유하는 UTC 날짜다."""
    before_ingest = 20_542 * 86_400 * 10**9  # 2026-03-30, available_date 하루 전
    with pytest.raises(ValueError, match=r"rows\[0\].available_date"):
        commit_rows(
            tmp_path / "ingest",
            "fundamentals",
            FUNDAMENTALS_PARTITION,
            [fundamentals_row(ingested_at_ns=before_ingest)],
        )
    with pytest.raises(ValueError, match=r"rows\[0\].occurred_at_ns"):
        commit_rows(
            tmp_path / "occurred",
            "fundamentals",
            FUNDAMENTALS_PARTITION,
            [fundamentals_row(occurred_at_ns=20_544 * 86_400 * 10**9)],
        )


def test_a_currency_shaped_unit_requires_its_currency(tmp_path) -> None:
    """metric registry 가 없는 동안 화폐성 판정은 unit 이 한다 (codex S2)."""
    with pytest.raises(ValueError, match=r"rows\[0\].currency"):
        commit_rows(
            tmp_path / "implied",
            "fundamentals",
            FUNDAMENTALS_PARTITION,
            [fundamentals_row(currency=None)],
        )
    # 화폐 형태가 아닌 단위는 currency 없이 그대로 사실이다.
    commit_rows(
        tmp_path / "shares",
        "fundamentals",
        FUNDAMENTALS_PARTITION,
        [
            fundamentals_row(
                fact_id="fact:fictional-dart-2025-fy-shares:r0",
                metric_id="FS.SHARES_OUTSTANDING",
                source_metric_id="ifrs-full_NumberOfSharesOutstanding",
                unit="SHARES",
                currency=None,
            )
        ],
    )


# ── features (plan/DAT.md DAT-22) ────────────────────────────────────────────
#
# 시장 범위 feature(`MKT:KR`·`MKT:US`)는 수집 job 이 쓰고 러너가 `MKT:<시장>` 키로 읽는다. 여기서
# 보는 것: ① 파티션은 Rust 가 준다(ts_ns 의 UTC 달) ② float·int·None 표기가 왕복에서 그대로
# ③ 행 규칙 위반이 **호출자가 보낸 위치**를 담은 `ValueError` ④ 한 커밋 = 파티션 전체 스냅샷이고
# 커밋된 행을 빠뜨리거나 바꾼 커밋은 거부(추가만 허용), 완전 동일 재전송 = 같은 generation
# ⑤ 수 표기는 정확히 float/int 만. 규칙 전수 대조는 Rust 골든(`rust/stock-lake/tests/golden_features.rs`).

#: 2026-09-24 01:30:00 UTC = 10:30 KST.
FEATURE_TS = 1_790_213_400_000_000_000
FEATURE_PARTITION = "market=KR/scope=MARKET/period=2026-09"


def feature_row(**overrides: Any) -> dict[str, Any]:
    row: dict[str, Any] = {
        "instrument_id": "MKT:KR",
        "ts_ns": FEATURE_TS,
        "feature_id": "kr_mkt_vkospi",
        "feature_version": "1.0.0",
        "value_kind": "STAT",
        "value": 18.52,
        "value_raw": None,
        "value_scale": None,
        "sample_n": 1,
        "confidence": None,
        "available_at_ns": FEATURE_TS + 2_000_000_000,
        "quality": "HEALTHY",
    }
    row.update(overrides)
    return row


def commit_features(
    root: Any, rows: list[dict[str, Any]], *, partition: str = FEATURE_PARTITION, prev: int = 0
) -> dict:
    return stockcore.lake_commit_features(
        str(root),
        partition,
        rows,
        writer_id=WRITER,
        source_revisions=["kis:FHPUP02120000:0503:deadbeef"],
        expected_prev=prev,
    )


def test_market_feature_layout_matches_the_contract(tmp_path) -> None:
    """`lake.layout` 의 시장 범위 feature 레이아웃 ↔ runtime 출력 — 계약과 파티션 함수가 어긋나지 않게."""
    abi = json.loads(_ABI_PATH.read_text(encoding="utf-8"))
    spec = next(item for item in abi["items"] if item["id"] == "lake.layout")["partition"]
    assert spec["market_features"].startswith("lake/features/features/")
    for example in spec["market_features_examples"]:
        relative = stockcore.market_features_partition(example["market"], example["ts_ns"])
        assert "lake/features/features/" + relative == example["partition"]
    # 계약의 시장 범위 id 가 커밋 규칙이 받는 id 그대로다(닫힌 집합).
    for market, instrument_id in spec["market_scope_ids"].items():
        partition = stockcore.market_features_partition(market, FEATURE_TS)
        summary = commit_features(
            tmp_path / market, [feature_row(instrument_id=instrument_id)], partition=partition
        )
        assert summary["generation"] == 1


@pytest.mark.skipif(
    not hasattr(stockcore, "instrument_features_partition"),
    reason="installed stockcore predates the instrument-scope binding (rebuild with maturin develop)",
)
def test_instrument_feature_layout_matches_the_contract(tmp_path) -> None:
    """`lake.layout` 의 종목 범위 feature 레이아웃(DAT-24) ↔ runtime — 행만으로 파티션이 정해진다."""
    abi = json.loads(_ABI_PATH.read_text(encoding="utf-8"))
    spec = next(item for item in abi["items"] if item["id"] == "lake.layout")["partition"]
    for example in spec["instrument_features_examples"]:
        relative = stockcore.instrument_features_partition(
            example["market"], example["set"], example["ts_ns"]
        )
        assert "lake/features/features/" + relative == example["partition"]
    separator = spec["feature_set_separator"]
    partition = stockcore.instrument_features_partition("KR", "kr_est", FEATURE_TS)
    row = feature_row(instrument_id="KR-000000123", feature_id=f"kr_est{separator}o2_r01_data1")
    assert commit_features(tmp_path / "ok", [row], partition=partition)["generation"] == 1
    with pytest.raises(ValueError, match="feature_id"):
        commit_features(tmp_path / "bare", [feature_row(instrument_id="KR-000000123")],
                        partition=partition)  # fmt: skip
    with pytest.raises(ValueError):
        stockcore.instrument_features_partition("KR", "Bad Set", FEATURE_TS)


def test_market_feature_partitions_come_from_rust() -> None:
    assert stockcore.market_features_partition("KR", FEATURE_TS) == FEATURE_PARTITION
    # 2026-09-30 23:30 UTC = 10월 1일 08:30 KST — UTC 로는 아직 9월이다.
    assert (
        stockcore.market_features_partition("US", 1_790_811_000_000_000_000)
        == "market=US/scope=MARKET/period=2026-09"
    )
    with pytest.raises(ValueError):
        stockcore.market_features_partition("JP", FEATURE_TS)
    with pytest.raises(ValueError, match="ts_ns"):
        stockcore.market_features_partition("KR", 0)
    # bool 은 int 의 하위형이라 조용히 1970-01 이 된다 — 거부한다.
    with pytest.raises(ValueError, match="ts_ns"):
        stockcore.market_features_partition("KR", True)


def test_features_round_trip_and_retry(tmp_path) -> None:
    rows = [
        feature_row(),
        feature_row(
            feature_id="kr_flow_program_net",
            value_kind="MONEY",
            value=None,
            value_raw=-123_456_789_000,
            value_scale=0,
        ),
        # 값이 없는 순간은 0 이 아니라 MISSING 행이다.
        feature_row(feature_id="kr_mkt_pcr", value=None, sample_n=None, quality="MISSING"),
    ]
    summary = commit_features(tmp_path, rows)
    assert summary["generation"] == 1
    assert summary["rows"] == 3

    outcome = stockcore.lake_read_features(str(tmp_path), FEATURE_PARTITION)
    assert outcome["generation"] == 1
    assert outcome["quarantined"] == []
    assert outcome["rows"] == rows

    # ack 유실 재전송(같은 행·같은 CAS) = 멱등, 새 generation 없음.
    assert commit_features(tmp_path, rows)["generation"] == 1
    # 한 커밋 안에 같은 키의 다른 값 = 한 순간에 두 값 — 위치(rows[1])를 담아 거부한다.
    with pytest.raises(ValueError, match=r"rows\[1\]\.key"):
        commit_features(tmp_path / "dup", [feature_row(), feature_row(value=19.0)])


def test_a_commit_is_the_whole_month_and_features_are_append_only(tmp_path) -> None:
    """generation 은 파티션 스냅샷이다 — 병합을 잊은 커밋은 이력을 지우므로 바인딩이 거부한다."""
    vkospi = feature_row()
    pcr = feature_row(feature_id="kr_mkt_pcr", value=0.9)
    assert commit_features(tmp_path, [vkospi])["generation"] == 1
    with pytest.raises(ValueError, match="append-only"):
        commit_features(tmp_path, [pcr], prev=1)  # 커밋된 VKOSPI 행이 빠짐
    with pytest.raises(ValueError, match="append-only"):
        commit_features(tmp_path, [feature_row(value=19.0), pcr], prev=1)  # 첫 수신을 덮어씀
    assert commit_features(tmp_path, [vkospi, pcr], prev=1)["generation"] == 2
    rows = stockcore.lake_read_features(str(tmp_path), FEATURE_PARTITION)["rows"]
    assert [row["feature_id"] for row in rows] == ["kr_mkt_vkospi", "kr_mkt_pcr"]


def test_a_refusal_names_the_position_the_caller_sent(tmp_path) -> None:
    """완전 동일 행은 접히지만, 거부 위치는 접기 전(호출자가 보낸) 순서다."""
    rows = [feature_row(), feature_row(), feature_row(feature_id="kr_mkt_pcr", quality="STALE")]
    with pytest.raises(ValueError, match=r"rows\[2\]\.quality"):
        commit_features(tmp_path, rows)


@pytest.mark.parametrize(
    ("overrides", "column"),
    [
        ({"quality": "STALE"}, "quality"),
        ({"value": None}, "quality"),
        ({"value": float("nan")}, "value"),
        ({"value_raw": 1, "value_scale": 0}, "value_raw"),
        ({"sample_n": 0}, "sample_n"),
        ({"available_at_ns": FEATURE_TS - 1}, "available_at_ns"),
        ({"ts_ns": 1_790_213_400, "available_at_ns": 1_790_213_400}, "ts_ns"),
        ({"feature_id": "KR.MKT.VKOSPI"}, "feature_id"),
        ({"feature_version": "01.0.0"}, "feature_version"),
        ({"instrument_id": "005930"}, "instrument_id"),
        ({"instrument_id": "MKT:US"}, "instrument_id"),
    ],
)
def test_feature_row_rules_are_positioned_value_errors(tmp_path, overrides, column) -> None:
    with pytest.raises(ValueError, match=rf"rows\[0\]\.{column}"):
        commit_features(tmp_path, [feature_row(**overrides)])


@pytest.mark.parametrize(
    ("value", "fragment"),
    [
        (True, "float/int"),
        (Decimal("18.52"), "float/int"),
        (Fraction(1, 3), "float/int"),
        (2**53 + 1, r"2\^53"),
    ],
)
def test_feature_values_are_exact_python_floats_or_small_ints(tmp_path, value, fragment) -> None:
    with pytest.raises(ValueError, match=fragment):
        commit_features(tmp_path, [feature_row(value=value)])


def test_feature_rows_state_every_column(tmp_path) -> None:
    row = feature_row()
    del row["confidence"]
    with pytest.raises(ValueError, match="confidence"):
        commit_features(tmp_path, [row])
