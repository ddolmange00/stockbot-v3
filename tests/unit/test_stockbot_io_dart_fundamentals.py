"""Offline DART contract tests. Only symbol resolution is mocked; lake is real."""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.ingest_fundamentals import main
from stockbot_io.manifest import PIN_REGISTRY_SCHEMA
from stockbot_io.providers.base import ProviderAdapter, RawRequest
from stockbot_io.providers.kr.dart_fundamentals import DartFundamentalsProvider

NOW = 1_800_000_000_000_000_000
COLUMNS = {
    "fact_id",
    "instrument_id",
    "fiscal_start",
    "fiscal_end",
    "fiscal_kind",
    "metric_id",
    "source_metric_id",
    "value_raw",
    "value_scale",
    "unit",
    "currency",
    "source_id",
    "source_revision",
    "occurred_at_ns",
    "available_at_ns",
    "available_date",
    "availability_policy",
    "ingested_at_ns",
    "quality",
    "revision",
    "supersedes",
    "source_filing_id",
    "source_form",
    "source_fy",
    "source_fp",
}


@pytest.fixture
def body():
    path = Path(__file__).parent / "fixtures/stockbot_io/dart_fnltt_sample.json"
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns):
        assert root and market == "KR" and provider == "kis"
        assert at_ns >= NOW
        assert symbols == ["999999"]
        return [{"symbol": "999999", "status": "RESOLVED", "instrument_id": "KR-000000123"}]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    monkeypatch.setenv("TEST_DART_KEY", "fictional-secret-key")


def client_for(body):
    def respond(request):
        assert request.url.path == "/api/fnlttSinglAcnt.json"
        assert request.url.params["crtfc_key"] == "fictional-secret-key"
        return httpx.Response(200, json=body)

    return httpx.Client(transport=httpx.MockTransport(respond))


def provider(client, *, code="11011"):
    return DartFundamentalsProvider(
        "fictional-secret-key",
        client,
        corp_code="00999999",
        bsns_year="2025",
        reprt_code=code,
        symbol_master="fictional-symbol-master",
        now_ns=lambda: NOW,
    )


def argv(tmp_path):
    return [
        "--provider",
        "dart",
        "--corp-code",
        "00999999",
        "--bsns-year",
        "2025",
        "--reprt-code",
        "11011",
        "--lake-root",
        str(tmp_path / "lake"),
        "--symbol-master",
        str(tmp_path / "symbols"),
        "--api-key-env",
        "TEST_DART_KEY",
    ]


def test_normalize_schema_types_pit_mapping_and_reporting(body):
    with client_for(body) as client:
        adapter = provider(client)
        assert isinstance(adapter, ProviderAdapter)
        raw = adapter.fetch(RawRequest("KR", "2025-12-31"))
        assert "crtfc_key" not in raw.payloads[0].params
        report = adapter.normalize_report(raw)
        assert report.unmapped_count == 1
        assert report.unmapped_accounts == {"가상미매핑계정": 1}
        assert len(report.rows) == 6
        assert report.degraded_rows == 0
        for row in report.rows:
            assert set(row) == COLUMNS and len(row) == 25
            for key in ("value_raw", "value_scale", "ingested_at_ns", "revision", "source_fy"):
                assert type(row[key]) is int
            for key in COLUMNS - {
                "value_raw",
                "value_scale",
                "ingested_at_ns",
                "revision",
                "source_fy",
            }:
                assert row[key] is None or type(row[key]) is str
            assert row["available_at_ns"] is None
            assert row["occurred_at_ns"] is None
            assert row["available_date"] == "2026-03-31"
            assert row["availability_policy"] == "NEXT_SESSION"
            assert row["value_scale"] == 0
            assert row["instrument_id"] == "KR-000000123"
            assert row["source_revision"].endswith(raw.payloads[0].sha256)
        assert report.rows[0]["value_raw"] == 123_456_789
        assert report.rows[1]["value_raw"] == -1234
        assert report.rows[3]["fiscal_start"] is None


@pytest.mark.parametrize("key", ["account_id", "rcept_dt", "thstrm_amount"])
def test_missing_required_source_field_refused(body, key):
    del body["list"][0][key]
    with client_for(body) as client:
        adapter = provider(client)
        with pytest.raises(ValueError, match=key):
            adapter.normalize(adapter.fetch(RawRequest("KR", "2025-12-31")))


@pytest.mark.parametrize(
    ("rcept_dt", "accepted"),
    [("20270116", True), ("20270117", False)],
)
def test_receipt_date_is_compared_on_the_korean_calendar(body, rcept_dt, accepted):
    """GPT B-0026/B-0028 (L19). 2027-01-16 00:30 KST 수신 = UTC 로는 01-15 이다. 접수일은 한국
    날짜이므로 그날 접수분은 수신 뒤 공개가 아니다 — UTC 날로 재면 오늘 공시가 거부된다.
    다음 날 접수일은 여전히 거부된다."""
    fetched = NOW + 7 * 3_600 * 10**9 + 30 * 60 * 10**9  # 2027-01-15T15:30Z = 01-16 00:30 KST
    body["list"] = [dict(body["list"][0], rcept_dt=rcept_dt)]
    with client_for(body) as client:
        adapter = DartFundamentalsProvider(
            "fictional-secret-key",
            client,
            corp_code="00999999",
            bsns_year="2025",
            reprt_code="11011",
            symbol_master="fictional-symbol-master",
            now_ns=lambda: fetched,
        )
        raw = adapter.fetch(RawRequest("KR", "2025-12-31"))
        if accepted:
            (row,) = adapter.normalize(raw)
            assert row["available_date"] == "2027-01-16"
        else:
            with pytest.raises(ValueError, match="after ingestion"):
                adapter.normalize(raw)


def test_missing_currency_is_degraded_and_ofs_is_reported(body):
    del body["list"][0]["currency"]
    body["list"][1]["fs_div"] = "OFS"
    with client_for(body) as client:
        adapter = provider(client)
        report = adapter.normalize_report(adapter.fetch(RawRequest("KR", "2025-12-31")))
        assert report.degraded_rows == 1
        assert report.excluded_ofs_rows == 1


@pytest.mark.parametrize(
    ("code", "kind", "start", "end"),
    [
        ("11012", "H", "01-01", "06-30"),
        ("11013", "Q", "01-01", "03-31"),
        ("11014", "Q", "07-01", "09-30"),
    ],
)
def test_report_periods(body, code, kind, start, end):
    body["list"] = [body["list"][0]]
    body["list"][0].update(
        reprt_code=code, thstrm_dt=f"2025.{start.replace('-', '.')} ~ 2025.{end.replace('-', '.')}"
    )
    with client_for(body) as client:
        adapter = provider(client, code=code)
        row = adapter.normalize(adapter.fetch(RawRequest("KR", f"2025-{end}")))[0]
        assert (row["fiscal_kind"], row["fiscal_start"], row["fiscal_end"]) == (
            kind,
            f"2025-{start}",
            f"2025-{end}",
        )


def test_missing_api_key_and_symbol_master_exit_2(tmp_path, monkeypatch):
    monkeypatch.delenv("TEST_DART_KEY")
    assert main(argv(tmp_path), now_ns=lambda: NOW) == 2
    args = argv(tmp_path)
    at = args.index("--symbol-master")
    del args[at : at + 2]
    assert main(args, now_ns=lambda: NOW + 1) == 2
    assert not (tmp_path / "lake").exists()


def test_dry_run_no_lake(body, tmp_path, capsys):
    with client_for(body) as client:
        assert main([*argv(tmp_path), "--dry-run"], client=client, now_ns=lambda: NOW) == 0
    assert not (tmp_path / "lake").exists()
    manifest = json.loads(next((tmp_path / "jobs").glob("*.json")).read_text())
    assert manifest["dry_run"] and not manifest["committed"]
    assert manifest["rows"] == 6 and manifest["id_scheme"] == "canonical"
    assert '"unmapped_count": 1' in capsys.readouterr().out


def test_real_lake_round_trip_idempotence_correction_and_replay(body, tmp_path):
    root = str(tmp_path / "lake")
    partition = stockcore.canonical_partition("fundamentals", "2025-12-31", market="KR")
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 0
        outcome = stockcore.lake_read_rows(root, "fundamentals", partition)
        assert outcome["generation"] == 1 and len(outcome["rows"]) == 6
        adapter = provider(client)
        expected = adapter.normalize(adapter.fetch(RawRequest("KR", "2025-12-31")))
        assert sorted(outcome["rows"], key=lambda r: r["fact_id"]) == sorted(
            expected, key=lambda r: r["fact_id"]
        )
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 1) == 0
        assert stockcore.lake_read_rows(root, "fundamentals", partition) == outcome
    changed = json.loads(json.dumps(body))
    changed["list"][0]["thstrm_amount"] = "123,456,790"
    with client_for(changed) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 2) == 0
    revised = stockcore.lake_read_rows(root, "fundamentals", partition)
    assert revised["generation"] == 2 and len(revised["rows"]) == 12
    old_ids = {row["fact_id"] for row in outcome["rows"]}
    assert all(row["supersedes"] in old_ids for row in revised["rows"] if row["revision"] == 1)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 3) == 0
    assert stockcore.lake_read_rows(root, "fundamentals", partition) == revised


def test_transport_failure_never_echoes_secret(tmp_path, capsys):
    def fail(request):
        raise httpx.ConnectError(str(request.url), request=request)

    with httpx.Client(transport=httpx.MockTransport(fail)) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 2
    captured = capsys.readouterr()
    manifest = next((tmp_path / "jobs").glob("*.json")).read_text()
    assert "fictional-secret-key" not in captured.out + captured.err + manifest


def test_lake_failure_exit_3(body, tmp_path, monkeypatch):
    def fail(*args, **kwargs):
        raise RuntimeError("synthetic CAS failure")

    # The job's read-merge-commit is one Rust call (stockcore.merge_snapshot_commit, memory inventory #3).
    monkeypatch.setattr(stockcore, "merge_snapshot_commit", fail, raising=False)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 3


# ── 커밋 뒤 gc ────────────────────────────────────────────────────────────
#
# `NOW`(2027-01-15) 는 이 테스트를 돌리는 실제 시계보다 한참 미래다. lake 의
# `committed_at_ns` 는 `SystemTime::now`(실시계)로 찍히므로, gc 호출에 `now_ns=lambda: NOW`
# 계열을 주면 grace(기본 24h)가 항상 이미 지난 것으로 판정된다 — 별도 FutureClock 없이도
# gc collect 조건이 성립한다.

PARTITION = "2025-12-31"


def partition_of(tmp_path: Path) -> str:
    return stockcore.canonical_partition("fundamentals", PARTITION, market="KR")


def gen_dirs(tmp_path: Path, partition: str) -> list[str]:
    """파티션에 남은 세대 디렉터리 이름(`gen-<n>`), 세대 순."""
    partition_dir = tmp_path / "lake" / "fundamentals" / partition
    return sorted(
        (p.name for p in partition_dir.iterdir() if p.is_dir() and p.name.startswith("gen-")),
        key=lambda name: int(name.removeprefix("gen-")),
    )


def bumped(body, amount: str):
    changed = json.loads(json.dumps(body))
    changed["list"][0]["thstrm_amount"] = amount
    return changed


def pin_registry(tmp_path: Path, *entries: dict[str, Any]) -> Path:
    """`lake_pins.v1` 레지스트리 파일을 쓰고 경로를 돌려준다."""
    path = tmp_path / "pins.json"
    path.write_text(
        json.dumps({"schema_version": PIN_REGISTRY_SCHEMA, "entries": list(entries)}),
        encoding="utf-8",
    )
    return path


def pin_entry(*generations: int, partition: str, dataset: str = "fundamentals") -> dict[str, Any]:
    return {"dataset": dataset, "partition": partition, "pinned_generations": list(generations)}


def trusted_pin_args(tmp_path: Path, partition: str, generation: int = 1) -> list[str]:
    fixture = (
        Path(__file__).resolve().parents[2]
        / "rust/stock-runtime/tests/fixtures/lake_pin_evidence.json"
    )
    evidence = json.loads(fixture.read_text(encoding="utf-8"))
    ref = json.loads(evidence["trials"][0]["data_generations"][0])
    ref.update(dataset="fundamentals", partition=partition, generation=generation)
    evidence["trials"][0]["data_generations"] = [json.dumps(ref, separators=(",", ":"))]
    encoded = json.dumps(evidence)
    path = tmp_path / "authority.json"
    path.write_text(encoded, encoding="utf-8")
    lake_root = tmp_path / "lake"
    lake_root.mkdir(exist_ok=True)
    _, binding = stockcore.lake_pins(str(lake_root), encoded)
    return ["--pin-evidence", str(path), "--pin-binding-sha256", binding]


def latest_manifest(tmp_path: Path) -> dict[str, Any]:
    return json.loads(sorted((tmp_path / "jobs").glob("*.json"))[-1].read_text())


def test_gc_without_pin_registry_keeps_every_generation(body, tmp_path):
    """`--pin-registry` 없이 두 번 커밋하면 두 세대 모두 gc 없이 보존된다."""
    partition = partition_of(tmp_path)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 0
    with client_for(bumped(body, "123,456,790")) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 1) == 0
    manifests = [
        json.loads(path.read_text()) for path in sorted((tmp_path / "jobs").glob("*.json"))
    ]
    assert len(manifests) == 2
    assert all(m["gc"] == {"skipped": "no_pin_registry"} for m in manifests)
    assert gen_dirs(tmp_path, partition) == ["gen-1", "gen-2"]


def test_gc_uses_trusted_evidence_to_collect_unreferenced_generation(body, tmp_path):
    """레지스트리가 생기고 grace 가 지나면 pin 안 된 이전 세대가 수거된다."""
    partition = partition_of(tmp_path)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 0
    with client_for(bumped(body, "123,456,790")) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 1) == 0
    authority = trusted_pin_args(tmp_path, partition, 2)
    with client_for(bumped(body, "123,456,791")) as client:
        assert (
            main(
                [*argv(tmp_path), *authority],
                client=client,
                now_ns=lambda: NOW + 2,
            )
            == 0
        )
    gc = latest_manifest(tmp_path)["gc"]
    assert gc["collected"] == [1]
    assert gc["current"] == 3
    assert gc["pinned"] == [2]
    assert gc["retained_pinned"] == [2]
    assert gen_dirs(tmp_path, partition) == ["gen-2", "gen-3"]


def test_gc_preserves_a_pinned_generation_while_collecting_the_rest(body, tmp_path):
    """레지스트리가 세대 1을 pin 하면 세대 2만 수거되고 1은 살아남는다."""
    partition = partition_of(tmp_path)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 0
    with client_for(bumped(body, "123,456,790")) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW + 1) == 0
    authority = trusted_pin_args(tmp_path, partition, 1)
    with client_for(bumped(body, "123,456,791")) as client:
        assert (
            main(
                [*argv(tmp_path), *authority],
                client=client,
                now_ns=lambda: NOW + 2,
            )
            == 0
        )
    gc = latest_manifest(tmp_path)["gc"]
    assert gc["collected"] == [2]
    assert gc["pinned"] == [1]
    assert gc["retained_pinned"] == [1]
    assert gen_dirs(tmp_path, partition) == ["gen-1", "gen-3"]


def test_no_gc_flag_skips_gc_even_with_a_pin_registry(body, tmp_path):
    """`--no-gc` 는 유효한 레지스트리가 있어도 gc 자체를 부르지 않는다."""
    partition = partition_of(tmp_path)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 0
    registry = pin_registry(tmp_path, pin_entry(partition=partition))
    with client_for(bumped(body, "123,456,790")) as client:
        assert (
            main(
                [*argv(tmp_path), "--pin-registry", str(registry), "--no-gc"],
                client=client,
                now_ns=lambda: NOW + 1,
            )
            == 0
        )
    assert latest_manifest(tmp_path)["gc"] is None
    assert gen_dirs(tmp_path, partition) == ["gen-1", "gen-2"]


def test_dry_run_never_calls_gc_even_with_a_pin_registry(body, tmp_path):
    """dry-run 은 커밋 이전에 끝나므로 레지스트리가 있어도 gc 필드는 `None` 이다."""
    registry = pin_registry(tmp_path, pin_entry(partition=partition_of(tmp_path)))
    with client_for(body) as client:
        assert (
            main(
                [*argv(tmp_path), "--dry-run", "--pin-registry", str(registry)],
                client=client,
                now_ns=lambda: NOW,
            )
            == 0
        )
    assert not (tmp_path / "lake").exists()
    manifest = json.loads(next((tmp_path / "jobs").glob("*.json")).read_text())
    assert manifest["dry_run"] is True
    assert manifest["gc"] is None


def test_registry_parse_failure_skips_gc_without_failing_the_commit(body, tmp_path, capsys):
    """레지스트리를 못 믿으면 gc 만 건너뛰고 이미 durable 한 커밋은 그대로 유지된다."""
    authority = trusted_pin_args(tmp_path, partition_of(tmp_path))
    bad = tmp_path / "bad_pins.json"
    bad.write_text("{not valid json", encoding="utf-8")
    with client_for(body) as client:
        assert (
            main(
                [*argv(tmp_path), "--pin-registry", str(bad), *authority],
                client=client,
                now_ns=lambda: NOW,
            )
            == 0
        )
    gc = latest_manifest(tmp_path)["gc"]
    assert gc["skipped"] == "registry_invalid"
    assert gc["error"]
    assert "registry_invalid" in capsys.readouterr().err
    assert (
        stockcore.lake_current_generation(
            str(tmp_path / "lake"), "fundamentals", partition_of(tmp_path)
        )
        == 1
    )
