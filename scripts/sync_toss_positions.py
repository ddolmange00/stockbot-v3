#!/usr/bin/env python3
"""Isolated one-shot Toss holdings producer.

This process owns the only Toss credentials in STOCKBOT.  It writes a redacted
snapshot and receipts, then exits.  It never imports runner, risk, execution,
surface, Discord, or dashboard code.
"""
from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import stat
import sys
import tempfile
import uuid
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path

import httpx

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.integrations.toss.read_only_client import (  # noqa: E402
    TossApiError,
    TossAuthError,
    TossClientCredentialsTokenProvider,
    TossReadOnlyClient,
)
from stockbot.integrations.toss.sync_positions import TossPositionSync  # noqa: E402
from stockbot.portfolio.toss_account_ledger import (  # noqa: E402
    pull_toss_order_history,
    upsert_toss_orders,
)
from stockbot.shared.paths import (  # noqa: E402
    external_broker_snapshot_path,
    external_broker_sync_attempt_receipts_dir,
    external_broker_sync_event_receipts_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json  # noqa: E402
from stockbot.shared.utils.env_loader import EnvLoadError, parse_env_text  # noqa: E402

_ALLOWED_ENV_KEYS = frozenset({"TOSS_CLIENT_ID", "TOSS_CLIENT_SECRET"})
_SAFE_ATTEMPT_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,127}")
_AUTHORIZED_PATHS = frozenset({
    "/oauth2/token", "/api/v1/accounts", "/api/v1/holdings", "/api/v1/buying-power",
    "/api/v1/orders",
})


class TossIsolationViolation(RuntimeError):
    """The isolated producer observed an HTTP capability outside its fixed contract."""


class TossAttemptFinalizeError(RuntimeError):
    """The data commit succeeded but its terminal attempt receipt could not be finalized."""


@dataclass(frozen=True)
class TossSyncProcessConfig:
    client_id: str = field(repr=False)
    client_secret: str = field(repr=False)
    account_seq: int
    local_salt: bytes = field(repr=False)
    snapshot_path: Path
    event_receipts_dir: Path
    attempt_receipts_dir: Path

    def __post_init__(self) -> None:
        if not self.client_id or not self.client_secret:
            raise ValueError("Toss client credentials must be non-empty")
        if isinstance(self.account_seq, bool) or not isinstance(self.account_seq, int) or self.account_seq <= 0:
            raise ValueError("account_seq must be a positive integer")
        if len(self.local_salt) < 16:
            raise ValueError("local salt must contain at least 16 bytes")


def _read_private_file(
    path: str | Path,
    label: str,
    *,
    max_bytes: int = 65536,
) -> bytes:
    target = Path(path)
    try:
        before = target.lstat()
    except OSError:
        raise
    if stat.S_ISLNK(before.st_mode):
        raise ValueError(f"{label} must not be a symbolic link")
    if not stat.S_ISREG(before.st_mode):
        raise ValueError(f"{label} must be a regular file")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    descriptor = os.open(target, flags)
    try:
        metadata = os.fstat(descriptor)
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError(f"{label} must be a regular file")
        if (metadata.st_dev, metadata.st_ino) != (before.st_dev, before.st_ino):
            raise ValueError(f"{label} changed during secure open")
        if os.name == "posix":
            mode = stat.S_IMODE(metadata.st_mode)
            if mode != 0o600:
                raise PermissionError(f"{label} must have mode 0600")
            if metadata.st_uid != os.getuid():
                raise PermissionError(f"{label} must be owned by the current user")
        with os.fdopen(descriptor, "rb", closefd=True) as file_obj:
            descriptor = -1
            payload = file_obj.read(max_bytes + 1)
    finally:
        if descriptor >= 0:
            os.close(descriptor)
    if len(payload) > max_bytes:
        raise ValueError(f"{label} exceeds {max_bytes} bytes")
    return payload


def _probe_writable_directory(path: Path, label: str) -> None:
    if path.is_symlink():
        raise ValueError(f"{label} must not be a symbolic link")
    if path.exists() and not path.is_dir():
        raise NotADirectoryError(f"{label} must be a directory")
    path.mkdir(parents=True, exist_ok=True)
    if path.is_symlink() or not path.is_dir():
        raise ValueError(f"{label} changed during preflight")
    with tempfile.NamedTemporaryFile(prefix=".toss-write-probe-", dir=path):
        pass


def _prepare_write_targets(config: TossSyncProcessConfig) -> None:
    snapshot = config.snapshot_path
    if snapshot.is_symlink():
        raise ValueError("Toss snapshot path must not be a symbolic link")
    if snapshot.exists() and not snapshot.is_file():
        raise ValueError("Toss snapshot path must be a regular file")
    _probe_writable_directory(snapshot.parent, "Toss snapshot directory")
    _probe_writable_directory(config.event_receipts_dir, "Toss event receipt directory")
    _probe_writable_directory(config.attempt_receipts_dir, "Toss attempt receipt directory")


def load_process_config(
    *,
    env_file: str | Path,
    salt_file: str | Path,
    account_seq: int,
    state_dir: str | Path,
    ledger_dir: str | Path,
) -> TossSyncProcessConfig:
    """Load exactly two secrets from a dedicated file; never use trade.env."""
    env_path = Path(env_file)
    salt_path = Path(salt_file)
    env_bytes = _read_private_file(env_path, "Toss env file")
    salt = _read_private_file(salt_path, "Toss salt file", max_bytes=4096).strip()
    try:
        env_text = env_bytes.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise EnvLoadError(f"Toss env file is not UTF-8: {env_path}") from exc
    settings = parse_env_text(env_text, source=str(env_path))
    unexpected = sorted(set(settings.keys()) - _ALLOWED_ENV_KEYS)
    missing = sorted(_ALLOWED_ENV_KEYS - set(settings.keys()))
    if unexpected:
        raise ValueError(f"unexpected env keys in dedicated Toss env: {unexpected}")
    if missing:
        raise ValueError(f"missing required env keys in dedicated Toss env: {missing}")
    return TossSyncProcessConfig(
        client_id=settings.require("TOSS_CLIENT_ID").strip(),
        client_secret=settings.require("TOSS_CLIENT_SECRET").strip(),
        account_seq=account_seq,
        local_salt=salt,
        snapshot_path=external_broker_snapshot_path(state_dir),
        event_receipts_dir=external_broker_sync_event_receipts_dir(ledger_dir),
        attempt_receipts_dir=external_broker_sync_attempt_receipts_dir(ledger_dir),
    )


def _attempt_path(config: TossSyncProcessConfig, attempt_id: str) -> Path:
    if _SAFE_ATTEMPT_ID.fullmatch(attempt_id) is None:
        raise ValueError("unsafe attempt_id")
    return config.attempt_receipts_dir / f"{attempt_id}.json"


def _unauthorized_call_count(requests: list[tuple[str, str]]) -> int:
    return sum(
        path not in _AUTHORIZED_PATHS
        or (path != "/oauth2/token" and method != "GET")
        or (path == "/oauth2/token" and method != "POST")
        for method, path in requests
    )


def run_sync_once(
    config: TossSyncProcessConfig,
    *,
    http: httpx.Client,
    observed_at: str | None = None,
    attempt_id: str | None = None,
) -> dict[str, object]:
    """Perform one isolated sync and always persist a redacted attempt receipt."""
    started = observed_at or datetime.now(UTC).isoformat()
    identity = attempt_id or f"toss-sync-{uuid.uuid4().hex}"
    attempt_path = _attempt_path(config, identity)
    _prepare_write_targets(config)
    requests: list[tuple[str, str]] = []
    rate_limits: dict[str, dict[str, str]] = {}
    write_json(attempt_path, {
        "schema_version": "external_broker_sync_attempt.v1",
        "attempt_id": identity,
        "started_at": started,
        "completed_at": None,
        "status": "STARTED",
        "snapshot_id": None,
        "event_receipt_id": None,
        "position_count": None,
        "request_methods": [],
        "request_paths": [],
        "order_endpoint_calls": 0,
        "rate_limits": {},
        "failure_kind": None,
        "http_status": None,
        "error_code": None,
        "last_snapshot_id": None,
    })

    def observe_request(method: str, path: str) -> None:
        requests.append((method, path))

    def observe_rate(path: str, headers: dict[str, str]) -> None:
        rate_limits[path] = dict(headers)

    def require_authorized_requests() -> None:
        if _unauthorized_call_count(requests):
            raise TossIsolationViolation(
                "isolated Toss process observed an unauthorized HTTP call"
            )

    def write_committing_attempt(snapshot, event_receipt) -> None:
        write_json(attempt_path, {
            "schema_version": "external_broker_sync_attempt.v1",
            "attempt_id": identity,
            "started_at": started,
            "completed_at": None,
            "status": "COMMITTING",
            "snapshot_id": snapshot.snapshot_id,
            "event_receipt_id": event_receipt.sync_id,
            "position_count": len(snapshot.positions),
            "request_methods": [method for method, _path in requests],
            "request_paths": [path for _method, path in requests],
            "order_endpoint_calls": 0,
            "rate_limits": rate_limits,
            "failure_kind": None,
            "http_status": None,
            "error_code": None,
            "last_snapshot_id": event_receipt.previous_snapshot_id,
        })

    tokens = TossClientCredentialsTokenProvider(
        http=http,
        client_id=config.client_id,
        client_secret=config.client_secret,
        request_observer=observe_request,
    )
    client = TossReadOnlyClient(
        http=http,
        token_provider=tokens,
        request_observer=observe_request,
        rate_limit_observer=observe_rate,
    )
    try:
        result = TossPositionSync(
            client=client,
            account_seq=config.account_seq,
            local_salt=config.local_salt,
            snapshot_path=config.snapshot_path,
            receipts_dir=config.event_receipts_dir,
            precommit_guard=require_authorized_requests,
            precommit_hook=write_committing_attempt,
        ).run(observed_at=started)
        with contextlib.suppress(TossApiError, TossAuthError, OSError, ValueError, TypeError):
            upsert_toss_orders(
                Path(config.snapshot_path).parent,
                pull_toss_order_history(client, config.account_seq),
            )
        unauthorized_calls = _unauthorized_call_count(requests)
        if unauthorized_calls:
            raise TossIsolationViolation(
                "isolated Toss process observed an unauthorized HTTP call"
            )
        receipt = {
            "schema_version": "external_broker_sync_attempt.v1",
            "attempt_id": identity,
            "started_at": started,
            "completed_at": datetime.now(UTC).isoformat(),
            "status": "SUCCEEDED",
            "snapshot_id": result.snapshot.snapshot_id,
            "event_receipt_id": result.receipt.sync_id,
            "position_count": len(result.snapshot.positions),
            "request_methods": [method for method, _path in requests],
            "request_paths": [path for _method, path in requests],
            "order_endpoint_calls": unauthorized_calls,
            "rate_limits": rate_limits,
            "failure_kind": None,
            "http_status": None,
            "error_code": None,
            "last_snapshot_id": result.snapshot.snapshot_id,
        }
        try:
            write_json(attempt_path, receipt)
        except Exception as exc:
            raise TossAttemptFinalizeError(
                "Toss data committed but attempt receipt finalization failed"
            ) from exc
        return receipt
    except TossAttemptFinalizeError:
        raise
    except Exception as exc:
        unauthorized_calls = _unauthorized_call_count(requests)
        failure: Exception = exc
        if unauthorized_calls and not isinstance(exc, TossIsolationViolation):
            failure = TossIsolationViolation(
                "isolated Toss process observed an unauthorized HTTP call"
            )
        try:
            last_snapshot = read_json_or_none(config.snapshot_path)
        except (OSError, TypeError, ValueError, RecursionError):
            last_snapshot = None
        receipt = {
            "schema_version": "external_broker_sync_attempt.v1",
            "attempt_id": identity,
            "started_at": started,
            "completed_at": datetime.now(UTC).isoformat(),
            "status": "FAILED",
            "snapshot_id": None,
            "event_receipt_id": None,
            "position_count": None,
            "request_methods": [method for method, _path in requests],
            "request_paths": [path for _method, path in requests],
            "order_endpoint_calls": unauthorized_calls,
            "rate_limits": rate_limits,
            "failure_kind": type(failure).__name__,
            "http_status": getattr(failure, "http_status", None),
            "error_code": (
                getattr(failure, "code", None) or getattr(failure, "error", None)
            ),
            "last_snapshot_id": (
                last_snapshot.get("snapshot_id") if isinstance(last_snapshot, dict) else None
            ),
        }
        try:
            write_json(attempt_path, receipt)
        except Exception as receipt_error:
            raise failure from receipt_error
        if failure is exc:
            raise
        raise failure from exc


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="One-shot redacted Toss holdings sync")
    parser.add_argument("--env-file", required=True)
    parser.add_argument("--salt-file", required=True)
    parser.add_argument("--account-seq", required=True, type=int)
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--ledger-dir", default="data/ledger")
    parser.add_argument("--timeout", type=float, default=10.0)
    parser.add_argument("--contract-check", action="store_true")
    return parser


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    try:
        config = load_process_config(
            env_file=args.env_file,
            salt_file=args.salt_file,
            account_seq=args.account_seq,
            state_dir=args.state_dir,
            ledger_dir=args.ledger_dir,
        )
        if args.contract_check:
            _prepare_write_targets(config)
            print(json.dumps({
                "status": "CONTRACT_READY",
                "account_seq_configured": True,
                "snapshot_path": str(config.snapshot_path),
                "write_targets": "READY",
                "network_calls": 0,
                "order_endpoint_calls": 0,
            }))
            return 0
        with httpx.Client(timeout=args.timeout) as http:
            receipt = run_sync_once(config, http=http)
        print(json.dumps(receipt, ensure_ascii=False))
        return 0
    except (
        OSError,
        ValueError,
        EnvLoadError,
        TossApiError,
        TossAuthError,
        TossIsolationViolation,
        TossAttemptFinalizeError,
        httpx.HTTPError,
    ) as exc:
        print(json.dumps({
            "status": "FAILED", "failure_kind": type(exc).__name__,
            "http_status": getattr(exc, "http_status", None),
            "error_code": getattr(exc, "code", None) or getattr(exc, "error", None),
        }))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
