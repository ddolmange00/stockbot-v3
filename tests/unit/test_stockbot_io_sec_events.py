"""Offline SEC tests: mock HTTP/symbol resolution, real Rust lake round trips."""

from __future__ import annotations

import copy
import hashlib
import json
import sys
from pathlib import Path

import httpx
import pytest
import stockcore

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.ingest_events import main, merge_rows
from stockbot_io.providers.base import ProviderAdapter, ProviderError, RawRequest
from stockbot_io.providers.us.sec_events import SecEventsProvider, exact_ns

NOW = 1_800_000_000_000_000_000
AGENT = "Fictional test contact nobody@example.invalid"
COLUMNS = {
    "event_id",
    "instrument_id",
    "source_id",
    "source_event_id",
    "event_kind",
    "source_event_kind",
    "occurred_at_ns",
    "available_at_ns",
    "available_date",
    "availability_policy",
    "ingested_at_ns",
    "revision",
    "supersedes",
    "payload_json",
    "payload_sha256",
    "quality",
}


@pytest.fixture
def body():
    return json.loads(
        (Path(__file__).parent / "fixtures/stockbot_io/sec_submissions_sample.json").read_text(
            encoding="utf-8"
        )
    )


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    monkeypatch.setenv("SEC_USER_AGENT", AGENT)

    def resolve(root, market, symbols, *, provider, at_ns):
        assert root and market == "US" and provider == "sec_edgar"
        assert symbols == ["ZZFIC"] and at_ns < NOW
        return [{"symbol": "ZZFIC", "status": "RESOLVED", "instrument_id": "US-000000123"}]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)


def client_for(body, *, status=200):
    def respond(request):
        assert str(request.url) == "https://data.sec.gov/submissions/CIK0099999999.json"
        assert request.headers["User-Agent"] == AGENT
        return httpx.Response(status, json=body)

    return httpx.Client(transport=httpx.MockTransport(respond))


def adapter(client, **kwargs):
    return SecEventsProvider(
        client, cik="0099999999", symbol_master="fictional-ledger", now_ns=lambda: NOW, **kwargs
    )


def normalize(body, **kwargs):
    with client_for(body) as client:
        provider = adapter(client, **kwargs)
        raw = provider.fetch(RawRequest("US", "2026-04-03"))
        return raw, provider.normalize_report(raw)


def argv(tmp_path):
    return [
        "--provider",
        "sec",
        "--cik",
        "0099999999",
        "--lake-root",
        str(tmp_path / "lake"),
        "--symbol-master",
        str(tmp_path / "symbols"),
    ]


def without_original(body):
    result = copy.deepcopy(body)
    for values in result["filings"]["recent"].values():
        del values[2]
    return result


def test_schema_hash_timing_mapping_and_provenance(body):
    raw, report = normalize(body)
    assert len(report.rows) == 3
    assert report.unmapped_forms == {"FICTIONAL-UNMAPPED": 1}
    assert report.unmapped_count == 1
    assert report.source_revisions == [f"sec:submissions:99999999:{raw.payloads[0].sha256}"]
    expected_response = httpx.Response(200, json=body).content
    assert raw.payloads[0].sha256 == hashlib.sha256(expected_response).hexdigest()
    for row in report.rows:
        assert set(row) == COLUMNS and len(row) == 16
        for name in ("available_at_ns", "ingested_at_ns", "revision"):
            assert type(row[name]) is int
        for name in COLUMNS - {"available_at_ns", "ingested_at_ns", "revision"}:
            assert row[name] is None or type(row[name]) is str
        assert row["occurred_at_ns"] is None and row["available_date"] is None
        assert row["availability_policy"] == "EXACT" and row["ingested_at_ns"] == NOW
        assert row["instrument_id"] == "US-000000123" and row["source_id"] == "sec_edgar"
        source = json.loads(row["payload_json"])
        assert row["payload_json"] == json.dumps(source, sort_keys=True, separators=(",", ":"))
        assert row["payload_sha256"] == hashlib.sha256(row["payload_json"].encode()).hexdigest()
        assert len(row["payload_sha256"]) == 64 and row["revision"] == 0
    eight_k = report.rows[0]
    assert eight_k["event_kind"] == "FILING_8K"
    assert eight_k["source_event_kind"] == "8-K:2.02,9.01"
    assert eight_k["available_at_ns"] == 1_775_225_533_123_456_789
    with client_for(body) as client:
        assert isinstance(adapter(client), ProviderAdapter)


def test_amendment_link_only_with_same_batch_original(body):
    _, report = normalize(body)
    amendment = report.rows[1]
    assert amendment["source_event_id"] != report.rows[2]["source_event_id"]
    assert amendment["supersedes"] == report.rows[2]["source_event_id"]
    assert amendment["quality"] == "HEALTHY" and report.linked_amendments == 1
    _, report = normalize(without_original(body))
    assert report.rows[1]["supersedes"] is None
    assert report.rows[1]["quality"] == "DEGRADED" and report.degraded_rows == 1
    _, filtered = normalize(body, since="2026-04-02")
    assert filtered.excluded_since_rows == 2
    assert filtered.rows[1]["supersedes"] is None


def test_missing_user_agent_exit_two_no_request_or_write(body, tmp_path, monkeypatch, capsys):
    monkeypatch.delenv("SEC_USER_AGENT")
    with client_for(body) as client:
        assert main(argv(tmp_path), client=client, now_ns=lambda: NOW) == 2
    assert list(tmp_path.iterdir()) == []
    assert "User-Agent" in capsys.readouterr().err


@pytest.mark.parametrize("flags", [[], ["--dry-run"]])
def test_dry_run_writes_nothing_and_reports_skips(body, tmp_path, capsys, flags):
    with client_for(body) as client:
        assert main(argv(tmp_path) + flags, client=client, now_ns=lambda: NOW) == 0
    assert list(tmp_path.iterdir()) == []
    output = capsys.readouterr()
    assert '"unmapped_count": 1' in output.out and "FICTIONAL-UNMAPPED" in output.out
    assert AGENT not in output.out + output.err
    manifest = json.loads(output.out.splitlines()[-1])
    assert manifest["dry_run"] and not manifest["committed"]
    assert len(manifest["source_revisions"]) == 1


def test_real_lake_round_trip_and_idempotent_rerun(body, tmp_path):
    body = without_original(body)
    _, normalized = normalize(body)
    with client_for(body) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
        partition = stockcore.canonical_partition("events", "2026-04-03", market="US")
        first = stockcore.lake_read_rows(str(tmp_path / "lake"), "events", partition)
        assert first["generation"] == 1 and not first["quarantined"]
        assert sorted(first["rows"], key=lambda r: r["event_id"]) == sorted(
            normalized.rows, key=lambda r: r["event_id"]
        )
        assert first["source_revisions"] == normalized.source_revisions
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW + 1) == 0
        second = stockcore.lake_read_rows(str(tmp_path / "lake"), "events", partition)
        assert second == first
    manifests = list((tmp_path / "jobs").glob("*.json"))
    assert len(manifests) == 2
    assert all(json.loads(path.read_text())["committed"] for path in manifests)


def test_linked_amendment_contract_conflict_is_explicit(body, tmp_path, capsys):
    _, report = normalize(body)
    partition = stockcore.canonical_partition("events", "2026-04-03", market="US")
    with pytest.raises(ValueError, match="supersedes"):
        stockcore.lake_commit_rows(
            str(tmp_path / "probe"),
            "events",
            partition,
            report.rows,
            writer_id="test.sec",
            source_revisions=report.source_revisions,
            expected_prev=0,
        )
    assert not (tmp_path / "probe").exists()
    with client_for(body) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 3
    assert not (tmp_path / "lake").exists()
    assert "PARTIAL" in capsys.readouterr().err


def test_unresolved_is_skipped_reported_never_marketwide(body, monkeypatch):
    monkeypatch.setattr(
        stockcore, "symbol_resolve", lambda *a, **kw: [{"symbol": "ZZFIC", "status": "UNRESOLVED"}]
    )
    _, report = normalize(body)
    assert not report.rows and report.unresolved_rows == 3
    assert "ZZFIC:UNRESOLVED" in report.unresolved_symbols


@pytest.mark.parametrize("value", ["2026-04-03", "2026-04-03T14:12:13", "bad"])
def test_date_only_or_naive_acceptance_refused(body, value):
    body["filings"]["recent"]["acceptanceDateTime"][0] = value
    with pytest.raises(ValueError, match="timestamp"):
        normalize(body)


def test_unequal_arrays_refused(body):
    body["filings"]["recent"]["items"].pop()
    with pytest.raises(ValueError, match="unequal"):
        normalize(body)


def test_offset_timestamp_and_since_validation(body):
    assert exact_ns("2026-04-03T10:12:13.123456789-04:00") == exact_ns(
        "2026-04-03T14:12:13.123456789Z"
    )
    with pytest.raises(ValueError):
        normalize(body, since="2026-02-30")


def test_conflicting_replay_refused(body):
    _, report = normalize(without_original(body))
    revised = copy.deepcopy(report.rows)
    revised[0]["payload_sha256"] = "0" * 64
    with pytest.raises(RuntimeError, match="conflicting"):
        merge_rows(report.rows, revised)


def test_http_failure_is_sanitized(body):
    with (
        client_for(body, status=403) as client,
        pytest.raises(ProviderError, match="HTTP status 403"),
    ):
        adapter(client).fetch(RawRequest("US", "2026-04-03"))


def test_multiple_instruments_are_not_guessed(body, monkeypatch):
    body["tickers"] = ["ZZFIC", "ZZFICB"]
    monkeypatch.setattr(
        stockcore,
        "symbol_resolve",
        lambda *a, **kw: [
            {"symbol": "ZZFIC", "status": "RESOLVED", "instrument_id": "US-000000123"},
            {"symbol": "ZZFICB", "status": "RESOLVED", "instrument_id": "US-000000124"},
        ],
    )
    _, report = normalize(body)
    assert not report.rows and report.unresolved_rows == 3
    assert any("ambiguous" in issue for issue in report.unresolved_symbols)


def test_snapshot_append_and_year_partitions(body, tmp_path):
    body = without_original(body)
    with client_for(body) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
    recent = body["filings"]["recent"]
    for values in recent.values():
        values.append(values[0])
    recent["accessionNumber"][-1] = "0099999999-26-000005"
    recent["acceptanceDateTime"][-1] = "2026-04-04T12:00:00Z"
    recent["filingDate"][-1] = "2026-04-04"
    for values in recent.values():
        values.append(values[0])
    recent["accessionNumber"][-1] = "0099999999-25-000001"
    recent["acceptanceDateTime"][-1] = "2025-12-31T12:00:00Z"
    recent["filingDate"][-1] = "2025-12-31"
    with client_for(body) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW + 2) == 0
    for year, count, generation in [(2026, 3, 2), (2025, 1, 1)]:
        partition = stockcore.canonical_partition("events", f"{year}-12-31", market="US")
        result = stockcore.lake_read_rows(str(tmp_path / "lake"), "events", partition)
        assert len(result["rows"]) == count and result["generation"] == generation
        assert not result["quarantined"]


def test_custom_user_agent_environment(body, tmp_path, monkeypatch):
    monkeypatch.delenv("SEC_USER_AGENT")
    monkeypatch.setenv("FICTIONAL_SEC_AGENT", AGENT)
    with client_for(body) as client:
        assert (
            main(
                [*argv(tmp_path), "--user-agent-env", "FICTIONAL_SEC_AGENT"],
                client=client,
                now_ns=lambda: NOW,
            )
            == 0
        )
