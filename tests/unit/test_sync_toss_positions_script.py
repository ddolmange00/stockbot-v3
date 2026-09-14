"""Offline tests for the isolated Toss manual-position producer process."""
from __future__ import annotations

import json
import os
from datetime import UTC, datetime
from pathlib import Path

import httpx
import pytest
import scripts.sync_toss_positions as sync_script
from scripts.sync_toss_positions import (
    TossSyncProcessConfig,
    load_process_config,
    main,
    run_sync_once,
)

from stockbot.integrations.toss.read_only_client import TossApiError, TossAuthError
from stockbot.shared.utils.atomic_json import read_json, write_json
from stockbot.surface.surface_export import build_external_positions_lane
from tests.unit.test_toss_read_only_client import _fixture

requires_posix_secret_files = pytest.mark.skipif(
    os.name != "posix",
    reason="Toss credential isolation requires POSIX 0600/ownership semantics",
)


def _secure(path: Path, content: str) -> Path:
    path.write_text(content, encoding="utf-8")
    path.chmod(0o600)
    return path


def _config(tmp_path: Path) -> TossSyncProcessConfig:
    return TossSyncProcessConfig(
        client_id="client-id-secret",
        client_secret="client-secret-value",
        account_seq=7,
        local_salt=b"0123456789abcdef0123456789abcdef",
        snapshot_path=tmp_path / "state" / "external_broker_snapshot.json",
        event_receipts_dir=tmp_path / "ledger" / "events",
        attempt_receipts_dir=tmp_path / "ledger" / "attempts",
    )


def test_windows_secret_files_load_without_unix_mode_bits(tmp_path) -> None:
    if os.name == "posix":
        pytest.skip("Windows-only secret-file fallback")
    env_file = tmp_path / "toss.env"
    salt_file = tmp_path / "salt"
    env_file.write_text(
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
        encoding="utf-8",
    )
    salt_file.write_bytes(b"0123456789abcdef0123456789abcdef")
    config = load_process_config(
        env_file=env_file, salt_file=salt_file, account_seq=7,
        state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
    )
    assert config.account_seq == 7
    assert "client-secret-value" not in repr(config)


@requires_posix_secret_files
def test_config_requires_dedicated_0600_env_and_rejects_legacy_or_order_keys(tmp_path) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")

    config = load_process_config(
        env_file=env_file,
        salt_file=salt_file,
        account_seq=7,
        state_dir=tmp_path / "state",
        ledger_dir=tmp_path / "ledger",
    )
    assert config.client_id == "client-id-secret"
    assert config.client_secret == "client-secret-value"
    assert "client-id-secret" not in repr(config)
    assert "client-secret-value" not in repr(config)

    env_file.chmod(0o644)
    with pytest.raises(PermissionError, match="0600"):
        load_process_config(
            env_file=env_file, salt_file=salt_file, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )

    _secure(env_file, "TOSS_API_KEY=legacy\nTOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n")
    with pytest.raises(ValueError, match="unexpected env keys"):
        load_process_config(
            env_file=env_file, salt_file=salt_file, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )

    _secure(env_file, "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\nENABLE_TRADING=true\n")
    with pytest.raises(ValueError, match="unexpected env keys"):
        load_process_config(
            env_file=env_file, salt_file=salt_file, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )


@requires_posix_secret_files
def test_config_rejects_symlinked_secret_files_even_when_target_is_0600(tmp_path) -> None:
    real_env = _secure(
        tmp_path / "real-toss.env",
        "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n",
    )
    real_salt = _secure(tmp_path / "real-salt", "0123456789abcdef")
    env_link = tmp_path / "toss.env"
    salt_link = tmp_path / "salt"
    env_link.symlink_to(real_env)
    salt_link.symlink_to(real_salt)

    with pytest.raises(ValueError, match="symbolic link"):
        load_process_config(
            env_file=env_link, salt_file=real_salt, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )
    with pytest.raises(ValueError, match="symbolic link"):
        load_process_config(
            env_file=real_env, salt_file=salt_link, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )


@requires_posix_secret_files
def test_config_rejects_nonregular_or_foreign_owned_secret_files(
    tmp_path, monkeypatch,
) -> None:
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef")
    with pytest.raises(ValueError, match="regular file"):
        load_process_config(
            env_file=tmp_path, salt_file=salt_file, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )

    env_file = _secure(
        tmp_path / "toss.env", "TOSS_CLIENT_ID=id\nTOSS_CLIENT_SECRET=secret\n",
    )
    monkeypatch.setattr(sync_script.os, "getuid", lambda: env_file.stat().st_uid + 1)
    with pytest.raises(PermissionError, match="current user"):
        load_process_config(
            env_file=env_file, salt_file=salt_file, account_seq=7,
            state_dir=tmp_path / "state", ledger_dir=tmp_path / "ledger",
        )

def test_run_sync_once_calls_only_token_accounts_holdings_and_writes_redacted_attempt(tmp_path) -> None:
    calls: list[tuple[str, str]] = []
    examples = _fixture()["examples"]

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append((request.method, request.url.path))
        if request.url.path == "/oauth2/token":
            return httpx.Response(200, json={
                "access_token": "issued-access-token", "token_type": "Bearer",
                "expires_in": 86400,
            })
        if request.url.path == "/api/v1/accounts":
            return httpx.Response(200, json={
                "result": [{"accountNo": "12345678901", "accountSeq": 7,
                            "accountType": "BROKERAGE"}],
            })
        if request.url.path == "/api/v1/holdings":
            return httpx.Response(200, json=examples["holdings_success"])
        if request.url.path == "/api/v1/buying-power":
            return httpx.Response(200, json={
                "result": {"currency": "KRW", "cashBuyingPower": "1500000"},
            })
        if request.url.path == "/api/v1/orders":
            return httpx.Response(200, json={
                "result": {"orders": [], "nextCursor": None, "hasNext": False},
            })
        raise AssertionError(request.url.path)

    config = _config(tmp_path)
    http = httpx.Client(transport=httpx.MockTransport(handler))
    with http:
        result = run_sync_once(
            config,
            http=http,
            observed_at="2026-07-30T09:20:58+09:00",
            attempt_id="attempt-success",
        )

    assert calls[0:3] == [
        ("POST", "/oauth2/token"),
        ("GET", "/api/v1/accounts"),
        ("GET", "/api/v1/holdings"),
    ]
    assert ("GET", "/api/v1/buying-power") in calls
    assert result["status"] == "SUCCEEDED"
    assert result["order_endpoint_calls"] == 0
    stored = read_json(config.snapshot_path)
    attempt = read_json(config.attempt_receipts_dir / "attempt-success.json")
    combined = json.dumps({"snapshot": stored, "attempt": attempt})
    for secret in ("12345678901", "client-id-secret", "client-secret-value", "issued-access-token"):
        assert f'"{secret}"' not in combined
    assert "accountNo" not in combined and "account_no" not in combined
    assert attempt["status"] == "SUCCEEDED"
    assert attempt["request_paths"][:3] == ["/oauth2/token", "/api/v1/accounts", "/api/v1/holdings"]
    assert "/api/v1/buying-power" in attempt["request_paths"]


def test_failed_sync_preserves_last_snapshot_and_writes_redacted_failure_receipt(tmp_path) -> None:
    config = _config(tmp_path)
    write_json(config.snapshot_path, {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "last-good", "broker": "TOSS",
        "account_id": "toss_acct_old", "observed_at": "2026-07-30T00:00:00+00:00",
        "status": "LIVE", "positions": [],
    })
    before = config.snapshot_path.read_bytes()

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/token":
            return httpx.Response(200, json={
                "access_token": "issued-access-token", "token_type": "Bearer",
                "expires_in": 86400,
            })
        return httpx.Response(
            403,
            headers={"X-RateLimit-Limit": "1", "X-RateLimit-Remaining": "0",
                     "X-RateLimit-Reset": "1"},
            json={"error": {"requestId": "req-403", "code": "edge-blocked",
                            "message": "client-secret-value"}},
        )

    http = httpx.Client(transport=httpx.MockTransport(handler))
    with http, pytest.raises(TossApiError):
        run_sync_once(
            config, http=http, observed_at="2026-07-30T09:21:58+09:00",
            attempt_id="attempt-failed",
        )

    assert config.snapshot_path.read_bytes() == before
    attempt = read_json(config.attempt_receipts_dir / "attempt-failed.json")
    assert attempt["status"] == "FAILED"
    assert attempt["failure_kind"] == "TossApiError"
    assert attempt["http_status"] == 403
    assert attempt["error_code"] == "edge-blocked"
    assert attempt["last_snapshot_id"] == "last-good"
    assert attempt["rate_limits"]["/api/v1/accounts"]["X-RateLimit-Limit"] == "1"
    assert "client-secret-value" not in json.dumps(attempt)
    lane = build_external_positions_lane(
        config.snapshot_path,
        now=datetime(2026, 7, 30, 0, 10, tzinfo=UTC),
        stale_after_seconds=300,
    )
    assert lane["status"] == "STALE"


def test_forbidden_observation_dominates_api_failure_and_is_recorded_as_isolation(
    tmp_path, monkeypatch,
) -> None:
    class ForbiddenTokenProvider:
        def __init__(self, *, request_observer, **_kwargs) -> None:
            self._observer = request_observer

        def __call__(self, _force_refresh: bool = False) -> str:
            self._observer("POST", "/api/v1/orders")
            raise TossAuthError(http_status=403, error="blocked")

    monkeypatch.setattr(
        sync_script, "TossClientCredentialsTokenProvider", ForbiddenTokenProvider,
    )
    config = _config(tmp_path)
    with (
        httpx.Client(
            transport=httpx.MockTransport(lambda _request: httpx.Response(500))
        ) as http,
        pytest.raises(sync_script.TossIsolationViolation),
    ):
        run_sync_once(
            config, http=http, observed_at="2026-07-30T09:22:58+09:00",
            attempt_id="attempt-isolation-dominates",
        )

    attempt = read_json(
        config.attempt_receipts_dir / "attempt-isolation-dominates.json"
    )
    assert attempt["failure_kind"] == "TossIsolationViolation"
    assert attempt["order_endpoint_calls"] == 1
    assert attempt["request_paths"] == ["/api/v1/orders"]


def test_forbidden_observation_blocks_commit_and_preserves_prior_snapshot(
    tmp_path, monkeypatch,
) -> None:
    examples = _fixture()["examples"]

    class ForbiddenWorkingTokenProvider:
        def __init__(self, *, request_observer, **_kwargs) -> None:
            self._observer = request_observer
            self._observed = False

        def __call__(self, _force_refresh: bool = False) -> str:
            if not self._observed:
                self._observer("POST", "/api/v1/orders")
                self._observed = True
            return "issued-access-token"

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/api/v1/accounts":
            return httpx.Response(200, json={
                "result": [{"accountNo": "12345678901", "accountSeq": 7,
                            "accountType": "BROKERAGE"}],
            })
        if request.url.path == "/api/v1/holdings":
            return httpx.Response(200, json=examples["holdings_success"])
        if request.url.path == "/api/v1/buying-power":
            return httpx.Response(200, json={
                "result": {"currency": "KRW", "cashBuyingPower": "1"},
            })
        raise AssertionError(request.url.path)

    monkeypatch.setattr(
        sync_script, "TossClientCredentialsTokenProvider", ForbiddenWorkingTokenProvider,
    )
    config = _config(tmp_path)
    write_json(config.snapshot_path, {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "last-good", "broker": "TOSS",
        "account_id": "toss_acct_old", "observed_at": "2026-07-30T00:00:00+00:00",
        "status": "LIVE", "positions": [],
    })
    before = config.snapshot_path.read_bytes()
    with (
        httpx.Client(transport=httpx.MockTransport(handler)) as http,
        pytest.raises(sync_script.TossIsolationViolation),
    ):
        run_sync_once(
            config, http=http, observed_at="2026-07-30T09:23:58+09:00",
            attempt_id="attempt-precommit-isolation",
        )

    assert config.snapshot_path.read_bytes() == before
    assert list(config.event_receipts_dir.glob("*.json")) == []
    attempt = read_json(config.attempt_receipts_dir / "attempt-precommit-isolation.json")
    assert attempt["failure_kind"] == "TossIsolationViolation"
    assert attempt["last_snapshot_id"] == "last-good"
    assert attempt["order_endpoint_calls"] == 1


def test_attempt_receipt_write_failure_does_not_replace_isolation_exception(
    tmp_path, monkeypatch,
) -> None:
    class ForbiddenTokenProvider:
        def __init__(self, *, request_observer, **_kwargs) -> None:
            self._observer = request_observer

        def __call__(self, _force_refresh: bool = False) -> str:
            self._observer("DELETE", "/api/v1/orders/1")
            raise TossAuthError(http_status=403, error="blocked")

    monkeypatch.setattr(
        sync_script, "TossClientCredentialsTokenProvider", ForbiddenTokenProvider,
    )
    real_write = sync_script.write_json
    writes = 0

    def fail_terminal_attempt(path, payload) -> None:
        nonlocal writes
        writes += 1
        if writes == 2:
            raise OSError("disk full")
        real_write(path, payload)

    monkeypatch.setattr(sync_script, "write_json", fail_terminal_attempt)
    config = _config(tmp_path)
    with (
        httpx.Client(
            transport=httpx.MockTransport(lambda _request: httpx.Response(500))
        ) as http,
        pytest.raises(sync_script.TossIsolationViolation) as raised,
    ):
        run_sync_once(
            config, http=http, observed_at="2026-07-30T09:24:58+09:00",
            attempt_id="attempt-receipt-write-failed",
        )
    assert isinstance(raised.value.__cause__, OSError)
    started = read_json(
        config.attempt_receipts_dir / "attempt-receipt-write-failed.json"
    )
    assert started["status"] == "STARTED"
    assert started["request_paths"] == []


def test_success_receipt_finalize_failure_leaves_reconcilable_committing_receipt(
    tmp_path, monkeypatch,
) -> None:
    examples = _fixture()["examples"]

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/token":
            return httpx.Response(200, json={
                "access_token": "issued-access-token", "token_type": "Bearer",
                "expires_in": 86400,
            })
        if request.url.path == "/api/v1/accounts":
            return httpx.Response(200, json={
                "result": [{"accountNo": "12345678901", "accountSeq": 7,
                            "accountType": "BROKERAGE"}],
            })
        if request.url.path == "/api/v1/holdings":
            return httpx.Response(200, json=examples["holdings_success"])
        if request.url.path == "/api/v1/buying-power":
            return httpx.Response(200, json={
                "result": {"currency": "KRW", "cashBuyingPower": "1"},
            })
        if request.url.path == "/api/v1/orders":
            return httpx.Response(200, json={
                "result": {"orders": [], "nextCursor": None, "hasNext": False},
            })
        raise AssertionError(request.url.path)

    real_write = sync_script.write_json
    writes = 0

    def fail_success_finalize(path, payload) -> None:
        nonlocal writes
        writes += 1
        if writes == 3:
            raise OSError("disk full after commit")
        real_write(path, payload)

    monkeypatch.setattr(sync_script, "write_json", fail_success_finalize)
    config = _config(tmp_path)
    with (
        httpx.Client(transport=httpx.MockTransport(handler)) as http,
        pytest.raises(sync_script.TossAttemptFinalizeError) as raised,
    ):
        run_sync_once(
            config, http=http, observed_at="2026-07-30T09:25:58+09:00",
            attempt_id="attempt-commit-finalize-failed",
        )

    snapshot = read_json(config.snapshot_path)
    committing = read_json(
        config.attempt_receipts_dir / "attempt-commit-finalize-failed.json"
    )
    assert isinstance(raised.value.__cause__, OSError)
    assert committing["status"] == "COMMITTING"
    assert committing["snapshot_id"] == snapshot["snapshot_id"]
    assert committing["event_receipt_id"]
    assert len(list(config.event_receipts_dir.glob("*.json"))) == 1


@requires_posix_secret_files
def test_contract_check_main_performs_no_network_and_prints_no_secret(tmp_path, capsys) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")

    result = main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(tmp_path / "state"),
        "--ledger-dir", str(tmp_path / "ledger"), "--contract-check",
    ])
    output = capsys.readouterr().out

    assert result == 0
    assert "CONTRACT_READY" in output
    assert "client-id-secret" not in output
    assert "client-secret-value" not in output


@requires_posix_secret_files
def test_contract_check_rejects_unwritable_output_shape_before_network(
    tmp_path, capsys, monkeypatch,
) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")
    state_path = tmp_path / "state-is-a-file"
    state_path.write_text("not a directory", encoding="utf-8")

    class ForbiddenNetworkClient:
        def __init__(self, *_args, **_kwargs) -> None:
            raise AssertionError("contract check must not construct an HTTP client")

    monkeypatch.setattr(sync_script.httpx, "Client", ForbiddenNetworkClient)
    result = main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(state_path),
        "--ledger-dir", str(tmp_path / "ledger"), "--contract-check",
    ])
    output = json.loads(capsys.readouterr().out)

    assert result == 1
    assert output["status"] == "FAILED"
    assert output["failure_kind"] in {"FileExistsError", "NotADirectoryError", "ValueError"}
    assert "client-id-secret" not in json.dumps(output)
    assert "client-secret-value" not in json.dumps(output)


@requires_posix_secret_files
def test_contract_check_rejects_symlinked_output_directory(tmp_path, capsys) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")
    real_state = tmp_path / "real-state"
    real_state.mkdir()
    state_link = tmp_path / "state-link"
    state_link.symlink_to(real_state, target_is_directory=True)

    result = main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(state_link),
        "--ledger-dir", str(tmp_path / "ledger"), "--contract-check",
    ])
    output = json.loads(capsys.readouterr().out)

    assert result == 1
    assert output["status"] == "FAILED"
    assert output["failure_kind"] == "ValueError"


@requires_posix_secret_files
def test_main_returns_redacted_json_for_malformed_dedicated_env(tmp_path, capsys) -> None:
    env_file = _secure(tmp_path / "toss.env", "BROKEN-LINE-WITHOUT-EQUALS\n")
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")

    result = main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(tmp_path / "state"),
        "--ledger-dir", str(tmp_path / "ledger"), "--contract-check",
    ])
    output = json.loads(capsys.readouterr().out)

    assert result == 1
    assert output == {
        "status": "FAILED", "failure_kind": "EnvLoadError",
        "http_status": None, "error_code": None,
    }


@requires_posix_secret_files
def test_main_parses_arguments_once(tmp_path, capsys, monkeypatch) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")
    real_parser = sync_script._parser
    calls = 0

    def tracked_parser():
        nonlocal calls
        calls += 1
        return real_parser()

    monkeypatch.setattr(sync_script, "_parser", tracked_parser)
    result = sync_script.main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(tmp_path / "state"),
        "--ledger-dir", str(tmp_path / "ledger"), "--contract-check",
    ])
    capsys.readouterr()

    assert result == 0
    assert calls == 1


@requires_posix_secret_files
def test_main_returns_redacted_json_for_isolation_violation(tmp_path, capsys, monkeypatch) -> None:
    env_file = _secure(
        tmp_path / "toss.env",
        "TOSS_CLIENT_ID=client-id-secret\nTOSS_CLIENT_SECRET=client-secret-value\n",
    )
    salt_file = _secure(tmp_path / "salt", "0123456789abcdef0123456789abcdef")

    def reject_isolation(*_args, **_kwargs):
        raise sync_script.TossIsolationViolation("must never reach stdout")

    monkeypatch.setattr(sync_script, "run_sync_once", reject_isolation)
    result = sync_script.main([
        "--env-file", str(env_file), "--salt-file", str(salt_file),
        "--account-seq", "7", "--state-dir", str(tmp_path / "state"),
        "--ledger-dir", str(tmp_path / "ledger"),
    ])
    output = capsys.readouterr().out

    assert result == 1
    assert '"failure_kind": "TossIsolationViolation"' in output
    assert "must never reach stdout" not in output
    assert "client-secret-value" not in output
