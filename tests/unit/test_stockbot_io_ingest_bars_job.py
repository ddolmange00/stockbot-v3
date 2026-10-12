"""S8 E-4c — one-shot 수집 job (`python/stockbot_io/jobs/ingest_bars.py`).

전부 오프라인이다: HTTP 는 `httpx.MockTransport`, lake 는 `tmp_path`, 시계는 주입한다.
실 KRX 호출은 이 파일 어디에도 없다.

이 파일이 고정하는 계약:

* 성공 = 파티션 generation 1 + `ingest_job.v1` manifest + 종료코드 0
* `--dry-run` = fetch·normalize 만, lake 디렉터리 자체가 생기지 않는다
* API 키 env 부재 = 종료코드 2, 키 값은 어디에도 남지 않는다
* 재실행 = generation 불변(첫 관측 `pit_available_at_ns` 유지)
* 같은 달 다음 거래일 = 같은 파티션의 다음 generation, 앞선 날 행 불변(누적 스냅샷)
* 커밋 뒤 gc = 밀려난 세대 수거. `--pin-registry` 없이는 돌지 않고(pin 불명 = 보존),
  `--no-gc` 로 끄며, dry-run 도 돌지 않는다
* provider 오류 = 2 · lake 거부·커밋된 봉과 충돌 = 3
"""

from __future__ import annotations

import json
import sys
import time
from pathlib import Path
from typing import Any

import httpx
import pytest

_PYTHON_ROOT = Path(__file__).resolve().parents[2] / "python"
if str(_PYTHON_ROOT) not in sys.path:
    sys.path.insert(0, str(_PYTHON_ROOT))

import stockcore  # noqa: E402
from stockbot_io.jobs.ingest_bars import (  # noqa: E402
    EXIT_LAKE,
    EXIT_OK,
    EXIT_PARTIAL,
    EXIT_PROVIDER,
    main,
)
from stockbot_io.manifest import PIN_REGISTRY_SCHEMA, SCHEMA  # noqa: E402

DATE = "2026-09-21"
BAS_DD = "20260921"
API_KEY_ENV = "KRX_OPENAPI_KEY_TEST"
API_KEY = "not-a-real-key"
#: `D1` 파티션은 거래일이 아니라 한 달이다 — 2026-09-21 는 `period=2026-09` 에 들어간다.
PARTITION = "market=KR/tf=D1/period=2026-09"
EXPECTED_TS_NS = 20_717 * 86_400 * 1_000_000_000
#: 같은 달의 앞선 거래일 — 같은 파티션에 누적된다.
DATE_18 = "2026-09-18"
BAS_DD_18 = "20260918"
TS_NS_18 = 20_714 * 86_400 * 1_000_000_000
#: 같은 달의 셋째 거래일. 세 번 커밋해야 gc 가 지울 세대(1·2)가 둘 생긴다.
DATE_17 = "2026-09-17"
BAS_DD_17 = "20260917"
#: 다음 달 — 다른 파티션이다.
DATE_10 = "2026-10-01"
BAS_DD_10 = "20261001"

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


def boards_for(bas_dd: str) -> dict[str, list[dict[str, str]]]:
    """같은 종목 구성의 다른 거래일 응답. provider 가 `BAS_DD` 와 `--date` 일치를 강제한다."""
    return {
        KOSPI_PATH: [krx_row("005930", BAS_DD=bas_dd), krx_row("000660", BAS_DD=bas_dd)],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ", BAS_DD=bas_dd)],
    }


class Clock:
    """단조 증가 주입 시계. 실행마다 다른 값을 주어 멱등이 시계에 기대지 않음을 보인다."""

    def __init__(self, start: int = EXPECTED_TS_NS + 9 * 3_600 * 10**9) -> None:
        self.now = start

    def __call__(self) -> int:
        self.now += 1_000_000
        return self.now


class FutureClock:
    """실시계 + offset.

    lake 의 `committed_at_ns` 는 `SystemTime::now` 라 주입할 수 없다. gc 의 유예 창(기본 24h)을
    넘긴 상태를 만들려면 job 이 gc 에 주는 `now_ns` 가 그 실시계보다 뒤여야 하므로, 이 테스트만
    고정 시각(`Clock`) 대신 실시계 + 2일을 쓴다.
    """

    def __init__(self, offset_ns: int = 2 * 86_400 * 10**9) -> None:
        self.offset = offset_ns

    def __call__(self) -> int:
        return time.time_ns() + self.offset


def generation_dirs(lake_root: Path) -> list[str]:
    """파티션에 남아 있는 세대 디렉터리 이름(`gen-<n>`), 세대 순."""
    partition_dir = lake_root / "bars" / PARTITION
    return sorted(
        (
            path.name
            for path in partition_dir.iterdir()
            if path.is_dir() and path.name.startswith("gen-")
        ),
        key=lambda name: int(name.removeprefix("gen-")),
    )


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


def argv(lake_root: Path, *extra: str, date: str = DATE) -> list[str]:
    return [
        "--provider",
        "krx",
        "--market",
        "KR",
        "--date",
        date,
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
    # 두 보드의 계보 + 표기 항목 하나. 표기가 없으면 나중 reader 가 raw 세대인지
    # canonical 세대인지 추측해야 한다(GPT-PROPOSAL-0003 §1).
    assert len(manifest["source_revisions"]) == 3
    assert manifest["id_scheme"] == "raw"
    assert manifest["unresolved_symbols"] == []
    assert "id-scheme:raw" in manifest["source_revisions"]
    assert all(
        rev.startswith(f"krx_openapi:{DATE}:sto/")
        for rev in manifest["source_revisions"]
        if not rev.startswith("id-scheme:")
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


def test_one_malformed_row_is_that_instruments_missing_and_the_rest_commit(lake_root) -> None:
    """Review E4-3 (lead 46 2026-10-13): one damaged row refused the whole day, so every KR D1 bar of that
    session went missing the next morning. Now that instrument alone is stated MISSING in the generation's
    lineage (a hole downstream, not a cut), the rest commit, and the run ends partial (4) naming it."""
    from stockbot_io.normalize.bars import bar_coverage_of

    boards = {
        KOSPI_PATH: [krx_row("005930", TDD_CLSPRC="7O,000"), krx_row("000660")],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
    }
    with client_for(boards) as client:
        assert main(argv(lake_root, "--max-missing", "5"), client=client, now_ns=Clock()) == EXIT_PARTIAL

    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert {row["instrument_id"] for row in outcome["rows"]} == {"000660", "035720"}
    coverage = bar_coverage_of(outcome["source_revisions"])
    assert coverage.statuses == {("D1", DATE, "005930"): "MISSING"}
    manifest = manifests(lake_root)[-1]
    assert manifest["exit_code"] == EXIT_PARTIAL and manifest["committed"] is True
    assert [line.split(":")[0] for line in manifest["missing_symbols"]] == ["005930"]
    assert manifest["missing_symbols"][0].startswith("005930: 손상된 행")
    assert "손상 1" in manifest["error"]


def test_an_empty_board_states_no_coverage(lake_root) -> None:
    """Review E4-1 (lead 46 2026-10-13): a day whose KOSDAQ board came back empty still got the whole-board
    coverage marker (ALL), so every KOSDAQ instrument read MISSING for good and the day was never fetched
    again. Now the rows of the board that answered commit, no coverage marker is written (the day stays
    uncovered, so a later run takes it again), and the run ends partial (4) naming the empty board."""
    from stockbot_io.normalize.bars import bar_coverage_of

    boards = {KOSPI_PATH: [krx_row("005930"), krx_row("000660")], KOSDAQ_PATH: []}
    with client_for(boards) as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_PARTIAL

    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert {row["instrument_id"] for row in outcome["rows"]} == {"005930", "000660"}
    assert bar_coverage_of(outcome["source_revisions"]).coverage == {}
    manifest = manifests(lake_root)[-1]
    assert manifest["committed"] is True
    assert "빈 보드" in manifest["error"] and "ksq_bydd_trd" in manifest["error"]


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


def test_a_corrected_bar_is_appended_as_the_next_revision(lake_root) -> None:
    """GPT B-0018 P0-1. 같은 원천이 커밋된 봉을 다른 값으로 다시 주면 거부가 아니라 정정이다 —
    r0 은 한 글자도 바뀌지 않고, r1 이 이번 수신 시각으로 덧붙는다. 과거 결정이 읽은 행은 남는다."""
    clock = Clock()
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    before = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)

    corrected = {
        KOSPI_PATH: [krx_row("005930", TDD_CLSPRC="71,600"), krx_row("000660")],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
    }
    with client_for(corrected) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 2
    after = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    by_key = {(r["instrument_id"], r["ts_ns"], r["revision"]): r for r in after["rows"]}
    assert len(after["rows"]) == 4
    for row in before["rows"]:
        assert by_key[(row["instrument_id"], row["ts_ns"], row["revision"])] == row
    r1 = by_key[("005930", EXPECTED_TS_NS, 1)]
    r0 = by_key[("005930", EXPECTED_TS_NS, 0)]
    assert (r0["close"], r1["close"]) == (71_500, 71_600)
    assert r1["pit_available_at_ns"] > r0["pit_available_at_ns"]
    assert r1["source_id"] == r0["source_id"] == "krx_openapi"
    # 정정 응답의 계보가 세대에 들어간다(원래 응답 계보도 남는다).
    assert set(before["source_revisions"]) < set(after["source_revisions"])

    latest = max(manifests(lake_root), key=lambda m: m["started_at_ns"])
    assert latest["committed"] is True
    (revised,) = latest["revised_bars"]
    assert revised.startswith(f"005930 {EXPECTED_TS_NS}: r0 → r1") and "71600" in revised

    # 같은 정정을 다시 받으면 새 revision 이 아니라 재관측이다.
    with client_for(corrected) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 2


def _commit_foreign_row(lake_root: Path, **overrides: Any) -> None:
    """다른 원천(`legacy_chart`)이 이미 커밋한 같은 날 005930 봉 — 이관분과 같은 자리."""
    row = {
        "instrument_id": "005930",
        "market": "KR",
        "ts_ns": EXPECTED_TS_NS,
        "open": 71_000,
        "high": 72_000,
        "low": 70_500,
        "close": 71_500,
        "price_scale": 0,
        "volume": 12_345,
        "turnover": 880_000_000,
        "pit_available_at_ns": EXPECTED_TS_NS + 7 * 3_600 * 10**9,
        "quality": "HEALTHY",
        "source_id": "legacy_chart",
        "revision": 0,
    }
    row.update(overrides)
    stockcore.lake_commit_bars(
        str(lake_root),
        "KR",
        "D1",
        DATE,
        [row],
        writer_id="test.foreign",
        source_revisions=["legacy:bars_x", "id-scheme:raw"],
        expected_prev=0,
    )


def test_another_sources_different_value_is_refused_not_revised(lake_root) -> None:
    """IMP-50 §15: 두 원천이 다르면 이긴 쪽을 고르지 않는다. 정정은 같은 원천만이다."""
    _commit_foreign_row(lake_root, close=71_400)
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_LAKE

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    latest = manifests(lake_root)[-1]
    assert "커밋된 세대와 충돌" in latest["error"]
    assert "legacy_chart" in latest["error"] and "close" in latest["error"]


def test_another_sources_equal_value_is_the_same_fact(lake_root) -> None:
    """값이 같으면 원천이 달라도 재관측이다 — 커밋된 행을 그대로 두고 나머지 종목만 들어간다."""
    _commit_foreign_row(lake_root)
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_OK

    rows = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)["rows"]
    assert len(rows) == 3
    (samsung,) = [r for r in rows if r["instrument_id"] == "005930"]
    assert samsung["source_id"] == "legacy_chart"
    assert samsung["revision"] == 0


# ── 체결 없음 ↔ 결손 (GPT B-0018 P0-2) ─────────────────────────────────────


def test_no_trade_is_stated_by_the_generation_itself(lake_root) -> None:
    """체결 없는 종목은 행이 될 수 없다(가격 열 non-nullable). 그 사실은 job manifest 가 아니라
    같은 커밋의 세대 계보에 표지로 남아, lake reader 가 job 기록 없이 NO_TRADE 와 결손을 구분한다."""
    from stockbot_io.normalize.bars import bar_coverage_of

    halted = krx_row(
        "000660",
        TDD_OPNPRC="0",
        TDD_HGPRC="0",
        TDD_LWPRC="0",
        TDD_CLSPRC="0",
        ACC_TRDVOL="0",
        ACC_TRDVAL="0",
    )
    boards = {
        KOSPI_PATH: [krx_row("005930"), halted],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
    }
    clock = Clock()
    with client_for(boards) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK

    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert {row["instrument_id"] for row in outcome["rows"]} == {"005930", "035720"}
    coverage = bar_coverage_of(outcome["source_revisions"])
    assert coverage.coverage == {("D1", DATE): [("krx_openapi", "ALL")]}
    assert coverage.statuses == {("D1", DATE, "000660"): "NO_TRADE"}
    # 표지가 없는 종목(보드에 없던 것)은 체결 없음이 아니다 — reader 는 결손으로 읽는다.
    assert ("D1", DATE, "999999") not in coverage.statuses

    # 재실행은 같은 세대(표지도 같은 바이트다).
    with client_for(boards) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1

    # 체결이 있었던 봉을 원천이 나중에 체결 없음이라고 하면 저장된 행을 두고 건너뛰고 센다(리드 결정
    # 2026-10-07, e12b5442): 표지를 쓰지 않고, 파티션의 다른 봉은 막지 않으며, 부분(4)으로 드러낸다.
    stored = {row["instrument_id"]: row for row in outcome["rows"]}["005930"]
    flipped = {
        KOSPI_PATH: [
            krx_row(
                "005930",
                TDD_OPNPRC="0",
                TDD_HGPRC="0",
                TDD_LWPRC="0",
                TDD_CLSPRC="0",
                ACC_TRDVOL="0",
            ),
            halted,
        ],
        KOSDAQ_PATH: [krx_row("035720", MKT_NM="KOSDAQ")],
    }
    with client_for(flipped) as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_PARTIAL
    # 새 행·새 표지가 없으니 커밋도 없다 — 세대 그대로, 저장된 체결 행 그대로, 005930 에 표지 없음.
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    after = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert {row["instrument_id"]: row for row in after["rows"]}["005930"] == stored
    assert bar_coverage_of(after["source_revisions"]).statuses == {("D1", DATE, "000660"): "NO_TRADE"}
    last = max(manifests(lake_root), key=lambda m: m["job_id"])
    assert any("체결 없음 충돌 1종목" in line and "005930" in line for line in last["skipped"]), last["skipped"]


def test_a_session_that_has_not_closed_is_refused(lake_root) -> None:
    """마감 전 수신은 확정 봉이 아니다(KIS 는 장중 부분 봉을 준다, reader 는 PIT 위반으로 거부)."""
    before_close = Clock(start=EXPECTED_TS_NS + 6 * 3_600 * 10**9)  # 15:00 KST
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=before_close) == EXIT_PROVIDER
    (manifest,) = manifests(lake_root)
    assert "끝나지 않았다" in manifest["error"]
    assert not lake_root.exists()


# ── 기간 파티션 누적 (S8 E-5a) ──────────────────────────────────────────────


def test_a_second_trading_day_of_the_month_accumulates_into_the_next_generation(
    lake_root,
) -> None:
    """`D1` 파티션 = 한 달. 둘째 날 수집이 첫째 날 행을 지우면 안 된다."""
    clock = Clock()
    with client_for(boards_for(BAS_DD_18)) as client:
        assert main(argv(lake_root, date=DATE_18), client=client, now_ns=clock) == EXIT_OK
    day_one = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE_18)
    assert day_one["generation"] == 1
    assert len(day_one["rows"]) == 3

    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK

    # 같은 파티션, 다음 세대, 두 날의 행이 모두 있다.
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 2
    both = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert both["generation"] == 2
    assert len(both["rows"]) == 6
    assert sorted({row["ts_ns"] for row in both["rows"]}) == [TS_NS_18, EXPECTED_TS_NS]
    # 첫째 날 행은 글자 하나 바뀌지 않았다 — PIT 포함.
    by_key = {(row["instrument_id"], row["ts_ns"]): row for row in both["rows"]}
    for row in day_one["rows"]:
        assert by_key[(row["instrument_id"], row["ts_ns"])] == row
    # 계보는 합집합이다: 세대 안의 행이 두 실행에서 왔으므로 출처도 둘 다 남는다.
    assert set(day_one["source_revisions"]) < set(both["source_revisions"])
    # 두 날 × 두 보드 + 날마다 coverage 표지 하나 + 표기 항목 하나(합집합이므로 한 번만 남는다).
    assert len(both["source_revisions"]) == 7
    assert [rev for rev in both["source_revisions"] if rev.startswith("id-scheme:")] == [
        "id-scheme:raw"
    ]

    manifest = manifests(lake_root)[-1]
    assert manifest["partition"] == PARTITION
    assert manifest["generation"] == 2
    assert manifest["rows"] == 3, "manifest rows = 이번 실행이 수집한 행"
    assert manifest["carried_pit_rows"] == 0

    # 누적 뒤에 첫째 날을 다시 돌려도 세대는 움직이지 않는다(계보 합집합이 있어야 성립한다).
    # manifest 는 job_id 정렬이라 `[-1]` 이 마지막 실행이 아니다 — 새로 생긴 것을 고른다.
    before = {m["job_id"] for m in manifests(lake_root)}
    with client_for(boards_for(BAS_DD_18)) as client:
        assert main(argv(lake_root, date=DATE_18), client=client, now_ns=clock) == EXIT_OK
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 2
    (rerun,) = [m for m in manifests(lake_root) if m["job_id"] not in before]
    assert rerun["generation"] == 2, "새 행이 없으면 세대는 늘지 않는다"
    assert rerun["carried_pit_rows"] == 3
    assert len(stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)["rows"]) == 6


def test_a_new_month_starts_a_new_partition(lake_root) -> None:
    # 10-01 마감(15:30 KST) 뒤의 시계 — 마감 전 거래일은 받지 않는다.
    clock = Clock(start=EXPECTED_TS_NS + 13 * 86_400 * 10**9)
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    with client_for(boards_for(BAS_DD_10)) as client:
        assert main(argv(lake_root, date=DATE_10), client=client, now_ns=clock) == EXIT_OK

    october = "market=KR/tf=D1/period=2026-10"
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    assert stockcore.lake_current_generation(str(lake_root), "bars", october) == 1
    assert len(stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE_10)["rows"]) == 3


# ── 커밋 뒤 gc (S8 E 잔여) ──────────────────────────────────────────────────


def pin_registry(
    tmp_path: Path, *entries: dict[str, Any], schema: str = PIN_REGISTRY_SCHEMA
) -> Path:
    """`lake_pins.v1` 레지스트리 파일을 쓰고 경로를 돌려준다."""
    path = tmp_path / "pins.json"
    path.write_text(
        json.dumps({"schema_version": schema, "entries": list(entries)}), encoding="utf-8"
    )
    return path


def pin_entry(
    *generations: int, dataset: str = "bars", partition: str = PARTITION
) -> dict[str, Any]:
    return {
        "dataset": dataset,
        "partition": partition,
        "pinned_generations": list(generations),
    }


def ingest_three_days(lake_root: Path, *extra: str, clock: Any) -> None:
    """같은 달 세 거래일을 순서대로 수집한다 — 파티션 하나에 세대 셋."""
    for date, bas_dd in ((DATE_17, BAS_DD_17), (DATE_18, BAS_DD_18), (DATE, BAS_DD)):
        with client_for(boards_for(bas_dd)) as client:
            assert main(argv(lake_root, *extra, date=date), client=client, now_ns=clock) == EXIT_OK


def trusted_pin_args(
    lake_root: Path, tmp_path: Path, generation: int = 1, partition: str = PARTITION
) -> list[str]:
    fixture = (
        Path(__file__).resolve().parents[2]
        / "rust/stock-runtime/tests/fixtures/lake_pin_evidence.json"
    )
    evidence = json.loads(fixture.read_text(encoding="utf-8"))
    ref = json.loads(evidence["trials"][0]["data_generations"][0])
    ref["generation"], ref["partition"] = generation, partition
    evidence["trials"][0]["data_generations"] = [json.dumps(ref, separators=(",", ":"))]
    path = tmp_path / "authority.json"
    encoded = json.dumps(evidence)
    path.write_text(encoded, encoding="utf-8")
    lake_root.mkdir(parents=True, exist_ok=True)
    _, binding = stockcore.lake_pins(str(lake_root), encoded)
    return ["--pin-evidence", str(path), "--pin-binding-sha256", binding]


def test_manual_empty_pins_cannot_authorize_gc(lake_root, tmp_path) -> None:
    registry = pin_registry(tmp_path, pin_entry())
    ingest_three_days(lake_root, "--pin-registry", str(registry), clock=FutureClock())
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 3
    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    outcome = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert outcome["generation"] == 3
    assert len(outcome["rows"]) == 9
    assert all(m["gc"] == {"skipped": "no_pin_authority"} for m in manifests(lake_root))


def test_no_gc_keeps_every_superseded_generation(lake_root, tmp_path) -> None:
    registry = pin_registry(tmp_path, pin_entry())
    ingest_three_days(lake_root, "--no-gc", "--pin-registry", str(registry), clock=FutureClock())

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 3
    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    assert all(m["gc"] is None for m in manifests(lake_root))


def test_gc_grace_hours_keeps_generations_inside_the_window(lake_root, tmp_path) -> None:
    """기본 24h 보다 넓은 창을 주면 밀려난 세대가 남고, 남은 이유가 드러난다."""
    authority = trusted_pin_args(lake_root, tmp_path)
    ingest_three_days(lake_root, "--gc-grace-hours", "72", *authority, clock=FutureClock())

    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    last = {m["date"]: m for m in manifests(lake_root)}[DATE]["gc"]
    assert last["collected"] == []
    assert last["retained_in_grace"] == [2]
    assert last["retained_pinned"] == [1]


# ── pin 레지스트리 게이트 (GPT-AUTO-CHECK-0027 P0-1) ────────────────────────


def test_a_pinned_generation_survives_while_the_rest_is_collected(lake_root, tmp_path) -> None:
    """hostile 통합: gen2 를 pin 한 레지스트리 + gen3 = CURRENT + grace 만료.
    gen1 만 사라지고 재생이 이름한 gen2 는 남는다."""
    authority = trusted_pin_args(lake_root, tmp_path, 2)
    ingest_three_days(lake_root, *authority, clock=FutureClock())

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 3
    assert generation_dirs(lake_root) == ["gen-2", "gen-3"]
    last = {m["date"]: m for m in manifests(lake_root)}[DATE]["gc"]
    assert last["pinned"] == [2]
    assert last["retained_pinned"] == [2]
    assert last["collected"] == []
    # gen1 은 gen2 가 CURRENT 였던 둘째 날 수집에서 수거됐다.
    assert {m["date"]: m for m in manifests(lake_root)}[DATE_18]["gc"]["collected"] == [1]


def test_without_a_pin_registry_nothing_is_collected(lake_root, capsys) -> None:
    """레지스트리가 없으면 pin 상태를 모른다 — 모르면 지우지 않는다."""
    ingest_three_days(lake_root, clock=FutureClock())

    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    assert all(m["gc"] == {"skipped": "no_pin_registry"} for m in manifests(lake_root))
    assert all(m["exit_code"] == EXIT_OK for m in manifests(lake_root))
    assert "no_pin_registry" in capsys.readouterr().err


def test_trial_evidence_is_forwarded_to_gc_without_a_pin_file(lake_root, tmp_path) -> None:
    authority = trusted_pin_args(lake_root, tmp_path)
    ingest_three_days(lake_root, *authority, clock=FutureClock())
    assert generation_dirs(lake_root) == ["gen-1", "gen-3"]
    gc = {m["date"]: m for m in manifests(lake_root)}[DATE]["gc"]
    assert gc["pinned"] == [1]
    assert gc["retained_pinned"] == [1]
    assert gc["collected"] == [2]
    assert len(gc["pin_binding_sha256"]) == 64


def test_a_registry_without_this_partition_collects_nothing(lake_root, tmp_path, capsys) -> None:
    """항목이 없는 것은 "pin 이 없다"가 아니라 **모른다**이다 — 보존."""
    authority = trusted_pin_args(lake_root, tmp_path, partition="market=KR/tf=D1/period=2026-10")
    ingest_three_days(lake_root, *authority, clock=FutureClock())

    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    assert all(m["gc"] == {"skipped": "no_pin_entry"} for m in manifests(lake_root))
    assert "no_pin_entry" in capsys.readouterr().err


@pytest.mark.parametrize(
    "body",
    [
        pytest.param("{ not json", id="parse_error"),
        pytest.param(
            json.dumps({"schema_version": "lake_pins.v2", "entries": []}), id="schema_mismatch"
        ),
        pytest.param(
            json.dumps(
                {
                    "schema_version": PIN_REGISTRY_SCHEMA,
                    "entries": [pin_entry(1), pin_entry(2)],
                }
            ),
            id="duplicate_entry",
        ),
        pytest.param(
            json.dumps(
                {
                    "schema_version": PIN_REGISTRY_SCHEMA,
                    # `pinned_generation` 오타. 느슨하게 읽으면 "pin 없음"이 되고 재생 중인
                    # 세대가 지워진다.
                    "entries": [
                        {"dataset": "bars", "partition": PARTITION, "pinned_generation": [2]}
                    ],
                }
            ),
            id="unknown_key",
        ),
        pytest.param(
            json.dumps(
                {
                    "schema_version": PIN_REGISTRY_SCHEMA,
                    "entries": [
                        {
                            "dataset": "bars",
                            "partition": PARTITION,
                            "pinned_generations": ["2"],
                        }
                    ],
                }
            ),
            id="generation_not_an_integer",
        ),
    ],
)
def test_an_untrustworthy_registry_skips_gc_without_failing_the_ingest(
    lake_root, tmp_path, capsys, body: str
) -> None:
    path = tmp_path / "pins.json"
    path.write_text(body, encoding="utf-8")
    authority = trusted_pin_args(lake_root, tmp_path)
    ingest_three_days(lake_root, "--pin-registry", str(path), *authority, clock=FutureClock())

    assert generation_dirs(lake_root) == ["gen-1", "gen-2", "gen-3"]
    for manifest in manifests(lake_root):
        assert manifest["exit_code"] == EXIT_OK
        assert manifest["committed"] is True
        assert manifest["gc"]["skipped"] == "registry_invalid"
        assert manifest["gc"]["error"]
    assert "registry_invalid" in capsys.readouterr().err


def test_dry_run_runs_no_gc(lake_root) -> None:
    with client_for() as client:
        assert main(argv(lake_root, "--dry-run"), client=client, now_ns=Clock()) == EXIT_OK

    assert not lake_root.exists()
    (manifest,) = manifests(lake_root)
    assert manifest["gc"] is None


def test_gc_failure_does_not_undo_a_durable_commit(
    lake_root, tmp_path, monkeypatch, capsys
) -> None:
    """청소 실패로 종료코드를 바꾸면 스케줄러가 멀쩡히 들어간 하루치를 다시 넣으려 한다.
    그래도 조용히 삼키지 않는다 — manifest 와 stderr 양쪽에 남는다."""

    def boom(*args: Any, **kwargs: Any) -> dict[str, Any]:
        raise RuntimeError("partition is locked by writer 'other'")

    monkeypatch.setattr(stockcore, "lake_gc", boom)
    authority = trusted_pin_args(lake_root, tmp_path)
    with client_for() as client:
        code = main(
            argv(lake_root, *authority),
            client=client,
            now_ns=FutureClock(),
        )
    assert code == EXIT_OK

    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    (manifest,) = manifests(lake_root)
    assert manifest["exit_code"] == EXIT_OK
    assert manifest["committed"] is True
    assert manifest["error"] is None
    assert manifest["gc"] == {"error": "RuntimeError: partition is locked by writer 'other'"}
    assert "lake gc 실패" in capsys.readouterr().err


# ── S8 E-5b: symbol master 어댑터 ────────────────────────────────────────────


def test_symbol_resolve_refuses_a_root_with_no_committed_ledger(tmp_path: Path) -> None:
    """원장이 없으면 빈 판정이 아니라 오류다 — 없는 원장 위의 UNKNOWN 은 거짓말이다."""
    with pytest.raises(RuntimeError) as err:
        stockcore.symbol_resolve(
            str(tmp_path), "KR", ["005930"], provider="kis", at_ns=EXPECTED_TS_NS
        )
    assert "symbol master" in str(err.value)


def test_symbol_master_option_records_the_scheme_and_commits_nothing_without_a_ledger(
    lake_root, tmp_path: Path
) -> None:
    """`--symbol-master` 가 가리킨 곳에 원장이 없으면 lake 거부(3)이고 bars 는 그대로다."""
    empty_ledger = tmp_path / "ledger"
    empty_ledger.mkdir()
    with client_for() as client:
        code = main(
            argv(lake_root, "--symbol-master", str(empty_ledger)),
            client=client,
            now_ns=Clock(),
        )
    assert code == EXIT_LAKE

    (manifest,) = manifests(lake_root)
    assert manifest["id_scheme"] == "canonical"
    assert manifest["committed"] is False
    assert manifest["generation"] is None
    assert "symbol master" in (manifest["error"] or "")
    assert "id-scheme:canonical" in manifest["source_revisions"]
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) is None


def test_resolve_rows_rewrites_ids_at_each_bars_own_instant(monkeypatch) -> None:
    """판정은 봉마다 그 봉의 `ts_ns` 로 한다 — 오늘 시각으로 물으면 이름이 바뀐 종목의
    과거 봉이 오늘의 주인에게 붙는다. 통과하지 못한 심볼은 조용히 사라지지 않고 사유가 남는다."""
    from stockbot_io.jobs import ingest_bars

    calls: list[tuple[int, tuple[str, ...]]] = []

    def fake_resolve(root, market, symbols, *, provider, at_ns, venue=None):
        calls.append((at_ns, tuple(symbols)))
        assert provider == "kis"
        assert market == "KR"
        out = []
        for symbol in symbols:
            if symbol == "005930":
                # 리네임 전후로 같은 종목이 같은 id 를 유지한다.
                out.append(
                    {
                        "symbol": symbol,
                        "status": "RESOLVED",
                        "instrument_id": "KR-000000001",
                        "candidates": [],
                        "reason": "",
                    }
                )
            elif symbol == "000660":
                out.append(
                    {
                        "symbol": symbol,
                        "status": "AMBIGUOUS",
                        "instrument_id": None,
                        "candidates": ["KR-000000002", "KR-000000003"],
                        "reason": "claimed by 2 instruments",
                    }
                )
            else:
                out.append(
                    {
                        "symbol": symbol,
                        "status": "UNKNOWN",
                        "instrument_id": None,
                        "candidates": [],
                        "reason": "has no mapping valid at",
                    }
                )
        return out

    monkeypatch.setattr(ingest_bars.stockcore, "symbol_resolve", fake_resolve)

    rows = [
        {"instrument_id": "005930", "ts_ns": TS_NS_18, "close": 1},
        {"instrument_id": "000660", "ts_ns": TS_NS_18, "close": 2},
        {"instrument_id": "005930", "ts_ns": EXPECTED_TS_NS, "close": 3},
        {"instrument_id": "035720", "ts_ns": EXPECTED_TS_NS, "close": 4},
    ]
    resolved = ingest_bars.resolve_rows(Path("ledger"), "KR", "kis", rows)

    assert [(row["instrument_id"], row["ts_ns"]) for row in resolved.rows] == [
        ("KR-000000001", TS_NS_18),
        ("KR-000000001", EXPECTED_TS_NS),
    ]
    # 남은 행은 값이 그대로다 — id 만 바뀐다.
    assert [row["close"] for row in resolved.rows] == [1, 3]
    # 판정 실패는 심볼 순으로, 사유와 함께.
    assert resolved.unresolved == [
        "000660: claimed by 2 instruments",
        "035720: has no mapping valid at",
    ]
    # 봉 시각마다 한 번, 그 시각에 있는 심볼만 묻는다.
    assert calls == [
        (TS_NS_18, ("000660", "005930")),
        (EXPECTED_TS_NS, ("005930", "035720")),
    ]


def test_a_canonical_run_refuses_to_merge_into_a_raw_generation(lake_root, monkeypatch) -> None:
    """codex(astra) S1-b. 누적 커밋은 기존 세대와 이번 행을 한 세대에 담는다. 표기가 다르면
    그 세대가 provider 심볼과 영구 id 를 동시에 갖게 되고, 둘은 생긴 게 같고 뜻이 다르다.
    exit 3 이고 커밋은 0 이다."""
    from stockbot_io.jobs import ingest_bars

    # 먼저 raw 로 한 세대.
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=Clock()) == EXIT_OK
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    before = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert "id-scheme:raw" in before["source_revisions"]

    # 같은 달 다음 거래일을 canonical 로. symbol master 는 모든 심볼을 풀어 준다.
    def fake_resolve(root, market, symbols, *, provider, at_ns, venue=None):
        return [
            {
                "symbol": symbol,
                "status": "RESOLVED",
                "instrument_id": f"KR-00000{1000 + index}",
                "candidates": [],
                "reason": "",
            }
            for index, symbol in enumerate(symbols)
        ]

    monkeypatch.setattr(ingest_bars.stockcore, "symbol_resolve", fake_resolve)
    with client_for(boards_for(BAS_DD_18)) as client:
        code = main(
            argv(lake_root, "--symbol-master", str(lake_root), date=DATE_18),
            client=client,
            now_ns=Clock(),
        )
    assert code == EXIT_LAKE

    # manifest 는 job_id 순이고 09-18 이 09-19 보다 앞이라, 위치가 아니라 날짜로 고른다.
    manifest = next(m for m in manifests(lake_root) if m["date"] == DATE_18)
    assert manifest["id_scheme"] == "canonical"
    assert manifest["committed"] is False
    assert manifest["generation"] is None
    assert "두 표기를 섞을 수 없다" in (manifest["error"] or "")

    # 기존 세대는 글자 하나 바뀌지 않았다.
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    after = stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE)
    assert after["rows"] == before["rows"]
    assert after["source_revisions"] == before["source_revisions"]


def test_id_scheme_of_reads_the_lineage_and_reports_a_mixture(lake_root) -> None:
    """표기 항목이 없는 세대는 canonical 경로 이전 것이므로 raw 이고(호출자가 그렇게 읽는다),
    둘 이상이면 이미 섞인 세대라 조용히 하나를 고르지 않는다."""
    from stockbot_io.jobs.ingest_bars import id_scheme_of

    assert id_scheme_of([]) is None
    assert id_scheme_of(["krx_openapi:2026-09-21:sto/stk_bydd_trd:abc"]) is None
    assert id_scheme_of(["id-scheme:raw", "krx_openapi:x"]) == "raw"
    assert id_scheme_of(["id-scheme:canonical"]) == "canonical"
    assert id_scheme_of(["id-scheme:canonical", "id-scheme:raw"]) == "canonical + raw"
