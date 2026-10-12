"""scripts/ops/data_jobs/probe_price_limits.py with a fake quote client (no network, no key)."""
from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

from stockbot.shared.utils.env_loader import Settings

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

_spec = importlib.util.spec_from_file_location("data_job_probe_price_limits", _JOBS / "probe_price_limits.py")
assert _spec is not None and _spec.loader is not None
job = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(job)


class _FakeClient:
    def __init__(self, answers: dict):
        self.answers = answers
        self.calls: list[dict] = []

    def query(self, *, tr_id, path, params):
        self.calls.append({"tr_id": tr_id, "path": path, **params})
        answer = self.answers[params["FID_INPUT_ISCD"]]
        if isinstance(answer, Exception):
            raise answer
        return answer


@pytest.fixture(autouse=True)
def _cwd_back(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    monkeypatch.chdir(tmp_path)


def _run(monkeypatch, tmp_path, client, *extra):
    monkeypatch.setattr(job, "producer_settings", lambda _env: (Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test"), None))
    import stockbot.markets.kr.sources.kis_quote_feed as feed
    monkeypatch.setattr(feed, "build_quote_client", lambda _s: client)
    return job.main(["--cwd", str(tmp_path), "--pause-s", "0", *extra])


def test_only_the_four_limit_fields_are_recorded(monkeypatch, tmp_path):
    full = {"rt_cd": "0", "msg_cd": "MCA00000", "output": {
        "stck_sdpr": "71500", "stck_mxpr": "92900", "stck_llam": "50100", "stck_prpr": "72000",
        "acml_vol": "123", "hts_avls": "999"}}
    client = _FakeClient({"005930": full})
    assert _run(monkeypatch, tmp_path, client, "--codes", "005930") == job.EXIT_OK
    assert client.calls == [{"tr_id": "FHKST01010100", "path": "/uapi/domestic-stock/v1/quotations/inquire-price",
                             "FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": "005930"}]
    [out] = (tmp_path / "data" / "state" / "logs" / "probe_price_limits").glob("*.jsonl")
    row = json.loads(out.read_text(encoding="utf-8").splitlines()[0])
    assert row["answer"] == {"stck_sdpr": "71500", "stck_mxpr": "92900", "stck_llam": "50100", "stck_prpr": "72000"}


def test_a_failed_or_refused_call_is_recorded_and_counted(monkeypatch, tmp_path):
    client = _FakeClient({"000660": RuntimeError("timeout"), "035720": {"rt_cd": "1", "msg_cd": "EGW00121", "output": {}}})
    assert _run(monkeypatch, tmp_path, client, "--codes", "000660,035720") == job.EXIT_PROVIDER
    [out] = (tmp_path / "data" / "state" / "logs" / "probe_price_limits").glob("*.jsonl")
    rows = [json.loads(line) for line in out.read_text(encoding="utf-8").splitlines()]
    assert rows[0]["error"].startswith("RuntimeError")
    assert rows[1]["rt_cd"] == "1"


def test_a_malformed_code_is_refused_before_any_call(monkeypatch, tmp_path):
    client = _FakeClient({})
    assert _run(monkeypatch, tmp_path, client, "--codes", "5930") == job.EXIT_USAGE
    assert client.calls == []
