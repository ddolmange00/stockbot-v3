"""Offline DART contract tests. Only symbol resolution is mocked; lake is real."""

from __future__ import annotations

import json
import sys
from pathlib import Path

import httpx
import pytest
import stockcore

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.ingest_fundamentals import main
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

    monkeypatch.setattr(stockcore, "lake_commit_rows", fail)
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 3
