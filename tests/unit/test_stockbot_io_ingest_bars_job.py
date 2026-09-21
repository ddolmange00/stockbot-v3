"""S8 E-4c — one-shot 수집 job (`python/stockbot_io/jobs/ingest_bars.py`).

전부 오프라인이다: HTTP 는 `httpx.MockTransport`, lake 는 `tmp_path`, 시계는 주입한다.
실 KRX 호출은 이 파일 어디에도 없다.

이 파일이 고정하는 계약:

* 성공 = 파티션 generation 1 + `ingest_job.v1` manifest + 종료코드 0
* `--dry-run` = fetch·normalize 만, lake 디렉터리 자체가 생기지 않는다
* API 키 env 부재 = 종료코드 2, 키 값은 어디에도 남지 않는다
* 재실행 = generation 불변(첫 관측 `pit_available_at_ns` 유지)
* provider 오류 = 2 · lake 거부 = 3
"""

from __future__ import annotations

import json
import sys
from pathlib import Path
from typing import Any

import httpx
import pytest

_PYTHON_ROOT = Path(__file__).resolve().parents[2] / "python"
if str(_PYTHON_ROOT) not in sys.path:
    sys.path.insert(0, str(_PYTHON_ROOT))

import stockcore  # noqa: E402
from stockbot_io.jobs.ingest_bars import EXIT_LAKE, EXIT_OK, EXIT_PROVIDER, main  # noqa: E402
from stockbot_io.manifest import SCHEMA  # noqa: E402

DATE = "2026-09-19"
BAS_DD = "20260919"
API_KEY_ENV = "KRX_OPENAPI_KEY_TEST"
API_KEY = "not-a-real-key"
PARTITION = f"market=KR/tf=D1/date={DATE}"
EXPECTED_TS_NS = 20_715 * 86_400 * 1_000_000_000

KOSPI_PATH = "/svc/apis/sto/stk_bydd_trd"
KOSDAQ_PATH = "/svc/apis/sto/ksq_bydd_trd"


def krx_row(symbol: str, **overrides: str) -> dict[str, str]:
    row = {
        "BAS_DD": BAS_DD,
        "ISU_CD": symbol,
        "ISU_NM": f"가상{symbol}",
        "MKT_NM": "KOSPI",
        "TDD_OPNPRC": "71,000",
        "TDD_HGPRC": "72,000",
        "TDD_LWPRC": "70,500",
        "TDD_CLSPRC": "71,500",
        "ACC_TRDVOL": "12,345",
        "ACC_TRDVAL": "880,000,000",
    }
    row.update(overrides)
    return row


DEFAULT_BOARDS: dict[str, list[dict[str, str]]] = {
    KOSPI_PATH: [krx_row("005930"), krx_row("000660")],
    KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
}


class Clock:
    """단조 증가 주입 시계. 실행마다 다른 값을 주어 멱등이 시계에 기대지 않음을 보인다."""

    def __init__(self, start: int = EXPECTED_TS_NS + 9 * 3_600 * 10**9) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


def client_for(
    boards: dict[str, list[dict[str, str]]] | None = None,
    *,
    status: int = 200,
    body: Any = None,
    seen: list[httpx.Request] | None = None,
) -> httpx.Client:
    """MockTransport 클라이언트. 네트워크로 나가지 않는다."""
    payloads = DEFAULT_BOARDS if boards is None else boards

    def handler(request: httpx.Request) -> httpx.Response:
        if seen is not None:
            seen.append(request)
        if body is not None or status != 200:
            return httpx.Response(status, json=body if body is not None else {})
        return httpx.Response(200, json={"OutBlock_1": payloads.get(request.url.path, [])})

    return httpx.Client(transport=httpx.MockTransport(handler))


def argv(lake_root: Path, *extra: str) -> list[str]:
    return [
        "--provider",
        "krx",
        "--market",
        "KR",
        "--date",
        DATE,
        "--lake-root",
        str(lake_root),
        "--api-key-env",
        API_KEY_ENV,
        *extra,
    ]


def manifests(lake_root: Path) -> list[dict[str, Any]]:
    """`<lake-root>/../jobs/*.json` 을 job_id 순으로."""
    jobs = lake_root.parent / "jobs"
    return [
        json.loads(path.read_text(encoding="utf-8")) for path in sorted(jobs.glob("*.json"))
    ]


@pytest.fixture
def lake_root(tmp_path: Path) -> Path:
    return tmp_path / "canonical"


@pytest.fixture(autouse=True)
def _api_key(monkeypatch) -> None:
    monkeypatch.setenv(API_KEY_ENV, API_KEY)


# ── 성공 ────────────────────────────────────────────────────────────────────


def test_offline_run_commits_generation_one_and_writes_a_manifest(lake_root) -> None:
    clock = Clock()
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert outcome["generation"] == 1
    assert {row["instrument_id"] for row in outcome["rows"]} == {"005930", "000660", "035720"}
    assert all(row["ts_ns"] == EXPECTED_TS_NS for row in outcome["rows"])
    assert outcome["quarantined"] == []

    (manifest,) = manifests(lake_root)
    assert manifest["schema"] == SCHEMA
    assert manifest["provider"] == "krx"
    assert manifest["version"] == "1.0.0"
    assert manifest["market"] == "KR"
    assert manifest["timeframe"] == "D1"
    assert manifest["date"] == DATE
    assert manifest["partition"] == PARTITION
    assert manifest["rows"] == 3
    assert manifest["generation"] == 1
    assert manifest["committed"] is True
    assert manifest["dry_run"] is False
    assert manifest["exit_code"] == EXIT_OK
    assert manifest["error"] is None
    assert manifest["finished_at_ns"] > manifest["started_at_ns"]
    assert len(manifest["source_revisions"]) == 2
    assert all(
        rev.startswith(f"krx_openapi:{DATE}:sto/") for rev in manifest["source_revisions"]
    )
    assert manifest["source_revisions"] == sorted(manifest["source_revisions"])


def test_api_key_is_sent_as_a_header_and_never_written_down(lake_root) -> None:
    seen: list[httpx.Request] = []
    with client_for(seen=seen) as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_OK

    assert [request.headers["AUTH_KEY"] for request in seen] == [API_KEY, API_KEY]
    assert all(f"basDd={BAS_DD}" in str(request.url) for request in seen)
    assert all(API_KEY not in str(request.url) for request in seen)
    body = (lake_root.parent / "jobs").glob("*.json")
    assert all(API_KEY not in path.read_text(encoding="utf-8") for path in body)


def test_symbols_filter_limits_the_commit(lake_root) -> None:
    with client_for() as client:
        assert main(argv(lake_root, "--symbols", "035720"), client=client, now_ns=Clock()) == 0
    rows = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)["rows"]
    assert [row["instrument_id"] for row in rows] == ["035720"]


# ── dry-run ─────────────────────────────────────────────────────────────────


def test_dry_run_touches_no_lake(lake_root) -> None:
    with client_for() as client:
        assert main(argv(lake_root, "--dry-run"), client=client, now_ns=Clock()) == EXIT_OK

    assert not lake_root.exists()
    (manifest,) = manifests(lake_root)
    assert manifest["dry_run"] is True
    assert manifest["committed"] is False
    assert manifest["generation"] is None
    assert manifest["rows"] == 3
    assert manifest["exit_code"] == EXIT_OK


# ── 키·provider 실패 ────────────────────────────────────────────────────────


def test_missing_api_key_env_exits_two(lake_root, monkeypatch) -> None:
    monkeypatch.delenv(API_KEY_ENV, raising=False)
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_PROVIDER

    assert not lake_root.exists()
    (manifest,) = manifests(lake_root)
    assert manifest["exit_code"] == EXIT_PROVIDER
    assert API_KEY_ENV in manifest["error"]
    assert manifest["committed"] is False


def test_malformed_date_exits_two_without_a_traceback(lake_root) -> None:
    bad = [a if a != DATE else "2026-9-19" for a in argv(lake_root)]
    with client_for() as client:
        assert main(bad, client=client, now_ns=Clock()) == EXIT_PROVIDER
    assert not lake_root.exists()
    assert not (lake_root.parent / "jobs").exists()


def test_wrong_market_for_provider_exits_two(lake_root) -> None:
    bad = [a if a != "KR" else "US" for a in argv(lake_root)]
    with client_for() as client:
        assert main(bad, client=client, now_ns=Clock()) == EXIT_PROVIDER


def test_http_error_exits_two(lake_root) -> None:
    with client_for(status=401, body={"respCode": "401", "respMsg": "Unauthorized"}) as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_PROVIDER
    (manifest,) = manifests(lake_root)
    assert "401" in manifest["error"]


def test_error_body_without_rows_is_not_an_empty_universe(lake_root) -> None:
    body = {"respCode": "500", "respMsg": "Internal Error"}
    with client_for(body=body) as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_PROVIDER
    (manifest,) = manifests(lake_root)
    assert "OutBlock_1" in manifest["error"]
    assert manifest["rows"] == 0


def test_zero_rows_fail_unless_declared(lake_root) -> None:
    empty: dict[str, list[dict[str, str]]] = {KOSPI_PATH: [], KOSDAQ_PATH: []}
    clock = Clock()
    with client_for(empty) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_PROVIDER
    with client_for(empty) as client:
        assert main(argv(lake_root, "--allow-empty"), client=client, now_ns=clock) == EXIT_OK

    declared, undeclared = sorted(manifests(lake_root), key=lambda m: m["exit_code"])
    assert declared["exit_code"] == EXIT_OK
    assert declared["rows"] == 0
    assert declared["committed"] is False
    assert undeclared["exit_code"] == EXIT_PROVIDER
    assert "--allow-empty" in undeclared["error"]
    assert not lake_root.exists()


def test_corrupt_row_exits_two_without_committing(lake_root) -> None:
    corrupt = {KOSPI_PATH: [krx_row("005930", TDD_CLSPRC="")], KOSDAQ_PATH: []}
    with client_for(corrupt) as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_PROVIDER
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) is None


# ── 재실행·멱등 ─────────────────────────────────────────────────────────────


def test_rerun_keeps_the_same_generation(lake_root) -> None:
    clock = Clock()
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    first = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)

    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    second = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    assert second["generation"] == first["generation"] == 1
    # 첫 관측 시각이 유지된다 — 재수집이 available_at 을 미래로 밀지 않는다.
    assert second["rows"] == first["rows"]

    latest = manifests(lake_root)[-1]
    assert latest["generation"] == 1
    assert latest["carried_pit_rows"] == 3


def test_changed_content_for_the_same_date_is_refused_as_a_lake_error(lake_root) -> None:
    clock = Clock()
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK

    corrected = {
        KOSPI_PATH: [krx_row("005930", TDD_CLSPRC="71,600"), krx_row("000660")],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
    }
    with client_for(corrected) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_LAKE

    # 정정은 조용한 덮어쓰기가 아니라 거부다(revision 으로 올려야 한다).
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    rows = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)["rows"]
    assert {row["close"] for row in rows} == {71_500}
    assert manifests(lake_root)[-1]["exit_code"] == EXIT_LAKE
