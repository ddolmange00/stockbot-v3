"""Offline SEC tests: mock HTTP/symbol resolution, real Rust lake round trips."""

from __future__ import annotations

import copy
import hashlib
import json
import sys
from pathlib import Path
from typing import Any

import httpx
import pytest
import stockcore

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.ingest_events import main, merge_rows
from stockbot_io.manifest import PIN_REGISTRY_SCHEMA
from stockbot_io.providers.base import ProviderAdapter, ProviderError, RawRequest
from stockbot_io.providers.us.sec_events import SecEventsProvider, exact_ns

NOW = 1_800_000_000_000_000_000
AGENT = "Fictional test contact nobody@example.invalid"
#: SEC 사건의 원천 계열(DAT-24c `market/source/period`) — 단일 피드 원천이라 계열 = source_id, 종류는 경로에 안 든다.
SEC = {"source_id": "sec_edgar", "event_kind": "MATERIAL_EVENT"}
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
    # No SEC_CIK window in the fictional ledger (the bootstrap-only US master): the ticker path.
    monkeypatch.setattr(
        stockcore,
        "symbol_issuer_instruments",
        lambda root, market, scheme, codes, *, provider, at_ns: [{"code": c, "instruments": []} for c in codes],
        raising=False,
    )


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
    # An amendment is its own filing (revision 0, no lineage): the original goes in its payload.
    assert amendment["supersedes"] is None and amendment["revision"] == 0
    assert json.loads(amendment["payload_json"])["amends"] == report.rows[2]["source_event_id"]
    assert amendment["quality"] == "HEALTHY" and report.linked_amendments == 1
    _, report = normalize(without_original(body))
    assert report.rows[1]["supersedes"] is None
    assert "amends" not in json.loads(report.rows[1]["payload_json"])
    assert report.rows[1]["quality"] == "DEGRADED" and report.degraded_rows == 1
    _, filtered = normalize(body, since="2026-04-02")
    assert filtered.excluded_since_rows == 2
    assert "amends" not in json.loads(filtered.rows[1]["payload_json"])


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
        partition = stockcore.canonical_partition("events", "2026-04-03", market="US", **SEC)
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


def test_a_batch_with_a_linked_amendment_commits(body, tmp_path):
    """2026-10-20: the amendment's original accession sat in ``supersedes`` with revision 0 and the
    canonical contract refused the whole batch (every US disclosure poll exit 3 from 22:35, no fetch
    receipt, every US entry held DISCLOSURE_UNKNOWN). The link is the payload's ``amends`` now."""
    _, report = normalize(body)
    assert report.linked_amendments == 1
    partition = stockcore.canonical_partition("events", "2026-04-03", market="US", **SEC)
    stockcore.lake_commit_rows(
        str(tmp_path / "probe"),
        "events",
        partition,
        report.rows,
        writer_id="test.sec",
        source_revisions=report.source_revisions,
        expected_prev=0,
    )
    assert (tmp_path / "probe").exists()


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
        partition = stockcore.canonical_partition("events", f"{year}-12-31", market="US", **SEC)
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


# ── 커밋 뒤 gc ────────────────────────────────────────────────────────────
#
# `NOW`(2027-01-15) 는 이 테스트를 돌리는 실제 시계보다 한참 미래다. lake 의
# `committed_at_ns` 는 `SystemTime::now`(실시계)로 찍히므로, gc 호출에 `now_ns=lambda: NOW`
# 계열을 주면 grace(기본 24h)가 항상 이미 지난 것으로 판정된다 — 별도 FutureClock 없이도
# gc collect 조건이 성립한다. 파티션은 `without_original(body)` 의 두 필링이 전부 2026년이라
# `events`/`market=US/source=sec_edgar/period=2026` 하나로 모인다.


def partition_of() -> str:
    return stockcore.canonical_partition("events", "2026-04-03", market="US", **SEC)


def with_filings(body, *new_entries: tuple[str, str, str]):
    """`without_original(body)` + `(accession, filingDate, acceptanceDateTime)` 씩 덧붙인다.

    매 호출은 원본부터 다시 쌓으므로(제출 피드는 누적 전량 재수집이다) 세 번째 커밋은
    첫·둘째 커밋의 필링을 전부 포함한 채 새 필링 하나만 더 갖는다 — `merge_rows` 가 이미 아는
    행은 건너뛰고 새 행만 세대를 늘린다.
    """
    result = without_original(body)
    recent = result["filings"]["recent"]
    for accession, filing_date, acceptance in new_entries:
        for values in recent.values():
            values.append(values[0])
        recent["accessionNumber"][-1] = accession
        recent["filingDate"][-1] = filing_date
        recent["acceptanceDateTime"][-1] = acceptance
    return result


def gen_dirs(tmp_path: Path, partition: str) -> list[str]:
    """파티션에 남은 세대 디렉터리 이름(`gen-<n>`), 세대 순."""
    partition_dir = tmp_path / "lake" / "events" / partition
    return sorted(
        (p.name for p in partition_dir.iterdir() if p.is_dir() and p.name.startswith("gen-")),
        key=lambda name: int(name.removeprefix("gen-")),
    )


def pin_registry(tmp_path: Path, *entries: dict[str, Any]) -> Path:
    """`lake_pins.v1` 레지스트리 파일을 쓰고 경로를 돌려준다."""
    path = tmp_path / "pins.json"
    path.write_text(
        json.dumps({"schema_version": PIN_REGISTRY_SCHEMA, "entries": list(entries)}),
        encoding="utf-8",
    )
    return path


def pin_entry(*generations: int, partition: str, dataset: str = "events") -> dict[str, Any]:
    return {"dataset": dataset, "partition": partition, "pinned_generations": list(generations)}


def trusted_pin_args(tmp_path: Path, partition: str, generation: int = 1) -> list[str]:
    fixture = (
        Path(__file__).resolve().parents[2]
        / "rust/stock-runtime/tests/fixtures/lake_pin_evidence.json"
    )
    evidence = json.loads(fixture.read_text(encoding="utf-8"))
    ref = json.loads(evidence["trials"][0]["data_generations"][0])
    ref.update(dataset="events", partition=partition, generation=generation)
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


SECOND_FILING = ("0099999999-26-000005", "2026-04-04", "2026-04-04T12:00:00Z")
THIRD_FILING = ("0099999999-26-000006", "2026-04-05", "2026-04-05T12:00:00Z")


def test_gc_without_pin_registry_keeps_every_generation(body, tmp_path):
    """`--pin-registry` 없이 두 번 커밋하면 두 세대 모두 gc 없이 보존된다."""
    partition = partition_of()
    with client_for(with_filings(body)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
    with client_for(with_filings(body, SECOND_FILING)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW + 1) == 0
    manifests = [
        json.loads(path.read_text()) for path in sorted((tmp_path / "jobs").glob("*.json"))
    ]
    assert len(manifests) == 2
    assert all(m["gc"] == {"skipped": "no_pin_registry"} for m in manifests)
    assert gen_dirs(tmp_path, partition) == ["gen-1", "gen-2"]


def test_gc_uses_trusted_evidence_to_collect_unreferenced_generation(body, tmp_path):
    """레지스트리가 생기고 grace 가 지나면 pin 안 된 이전 세대가 수거된다."""
    partition = partition_of()
    with client_for(with_filings(body)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
    with client_for(with_filings(body, SECOND_FILING)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW + 1) == 0
    authority = trusted_pin_args(tmp_path, partition, 2)
    with client_for(with_filings(body, SECOND_FILING, THIRD_FILING)) as client:
        assert (
            main(
                [*argv(tmp_path), "--commit", *authority],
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
    partition = partition_of()
    with client_for(with_filings(body)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
    with client_for(with_filings(body, SECOND_FILING)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW + 1) == 0
    authority = trusted_pin_args(tmp_path, partition, 1)
    with client_for(with_filings(body, SECOND_FILING, THIRD_FILING)) as client:
        assert (
            main(
                [*argv(tmp_path), "--commit", *authority],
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
    """`--no-gc` 는 유효한 레지스트리와 새 행이 있어도 gc 자체를 부르지 않는다."""
    partition = partition_of()
    with client_for(with_filings(body)) as client:
        assert main([*argv(tmp_path), "--commit"], client=client, now_ns=lambda: NOW) == 0
    registry = pin_registry(tmp_path, pin_entry(partition=partition))
    with client_for(with_filings(body, SECOND_FILING)) as client:
        assert (
            main(
                [*argv(tmp_path), "--commit", "--no-gc", "--pin-registry", str(registry)],
                client=client,
                now_ns=lambda: NOW + 1,
            )
            == 0
        )
    assert latest_manifest(tmp_path)["gc"] is None
    assert gen_dirs(tmp_path, partition) == ["gen-1", "gen-2"]


def test_dry_run_never_calls_gc_even_with_a_pin_registry(body, tmp_path, capsys):
    """dry-run 은 커밋 이전에 끝나므로 레지스트리가 있어도 gc 필드는 `None` 이다."""
    registry = pin_registry(tmp_path, pin_entry(partition=partition_of()))
    with client_for(with_filings(body)) as client:
        assert (
            main(
                [*argv(tmp_path), "--pin-registry", str(registry)],
                client=client,
                now_ns=lambda: NOW,
            )
            == 0
        )
    assert not (tmp_path / "lake").exists()
    assert not (tmp_path / "jobs").exists()
    manifest = json.loads(capsys.readouterr().out.splitlines()[-1])
    assert manifest["dry_run"] is True
    assert manifest["committed"] is False
    assert manifest["gc"] is None


def test_registry_parse_failure_skips_gc_without_failing_the_commit(body, tmp_path, capsys):
    """레지스트리를 못 믿으면 gc 만 건너뛰고 이미 durable 한 커밋은 그대로 유지된다."""
    authority = trusted_pin_args(tmp_path, partition_of())
    bad = tmp_path / "bad_pins.json"
    bad.write_text("{not valid json", encoding="utf-8")
    with client_for(with_filings(body)) as client:
        assert (
            main(
                [*argv(tmp_path), "--commit", "--pin-registry", str(bad), *authority],
                client=client,
                now_ns=lambda: NOW,
            )
            == 0
        )
    gc = latest_manifest(tmp_path)["gc"]
    assert gc["skipped"] == "registry_invalid"
    assert gc["error"]
    assert "registry_invalid" in capsys.readouterr().err
    assert stockcore.lake_current_generation(str(tmp_path / "lake"), "events", partition_of()) == 1


def _cik_windows(monkeypatch, instruments, seen):
    def lookup(root, market, scheme, codes, *, provider, at_ns):
        assert (market, scheme, provider, codes) == ("US", "SEC_CIK", "sec", ["0099999999"])
        seen.append(at_ns)
        return [{"code": codes[0], "instruments": list(instruments)}]

    monkeypatch.setattr(stockcore, "symbol_issuer_instruments", lookup, raising=False)


def test_a_filing_resolves_by_the_filers_cik_at_acceptance_not_by_todays_ticker(body, monkeypatch):
    """DAT-30: the CIK window at acceptance names the security; today's ticker (maybe reused) is not asked."""
    seen: list[int] = []
    _cik_windows(monkeypatch, ["US-000000777"], seen)
    monkeypatch.setattr(stockcore, "symbol_resolve", lambda *a, **k: pytest.fail("tickers must not be asked"))
    _raw, report = normalize(body)
    assert report.rows and {row["instrument_id"] for row in report.rows} == {"US-000000777"}
    assert report.resolved_by_cik == len({row["available_at_ns"] for row in report.rows})
    assert report.resolved_by_tickers == 0
    assert seen and all(at < NOW for at in seen)


def test_several_classes_of_one_cik_are_told_apart_by_the_ticker_only_inside_the_cik(body, monkeypatch):
    _cik_windows(monkeypatch, ["US-000000123", "US-000000124"], [])
    _raw, report = normalize(body)  # the fixture's ZZFIC resolves to US-000000123, inside the CIK set
    assert {row["instrument_id"] for row in report.rows} == {"US-000000123"}
    assert report.resolved_by_cik > 0 and report.resolved_by_tickers == 0
    _cik_windows(monkeypatch, ["US-000000500", "US-000000501"], [])
    _raw, outside = normalize(body)  # the ticker names a security outside the CIK's set: refused
    assert not outside.rows and outside.unresolved_rows > 0


def test_without_a_cik_window_the_ticker_path_is_counted(body):
    _raw, report = normalize(body)
    assert report.rows and report.resolved_by_cik == 0 and report.resolved_by_tickers > 0
