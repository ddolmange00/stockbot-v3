"""S8 E-4c — one-shot 수집 job (`python/stockbot_io/jobs/ingest_bars.py`).

전부 오프라인이다: HTTP 는 `httpx.MockTransport`, lake 는 `tmp_path`, 시계는 주입한다.
실 KRX 호출은 이 파일 어디에도 없다.

이 파일이 고정하는 계약:

* 성공 = 파티션 generation 1 + `ingest_job.v1` manifest + 종료코드 0
* `--dry-run` = fetch·normalize 만, lake 디렉터리 자체가 생기지 않는다
* API 키 env 부재 = 종료코드 2, 키 값은 어디에도 남지 않는다
* 재실행 = generation 불변(첫 관측 `pit_available_at_ns` 유지)
* 같은 달 다음 거래일 = 같은 파티션의 다음 generation, 앞선 날 행 불변(누적 스냅샷)
* provider 오류 = 2 · lake 거부·커밋된 봉과 충돌 = 3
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
#: `D1` 파티션은 거래일이 아니라 한 달이다 — 2026-09-19 는 `period=2026-09` 에 들어간다.
PARTITION = "market=KR/tf=D1/period=2026-09"
EXPECTED_TS_NS = 20_715 * 86_400 * 1_000_000_000
#: 같은 달의 앞선 거래일 — 같은 파티션에 누적된다.
DATE_18 = "2026-09-18"
BAS_DD_18 = "20260918"
TS_NS_18 = 20_714 * 86_400 * 1_000_000_000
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
    latest = manifests(lake_root)[-1]
    assert latest["exit_code"] == EXIT_LAKE
    # 누적 커밋은 새 바이트라 lake 의 재시도 검증에 걸리지 않는다 — 거부 지점은 병합이고,
    # 메시지가 어떤 열이 어떻게 달라졌는지 말한다.
    assert "커밋된 세대와 충돌" in latest["error"]
    assert "close" in latest["error"]
    assert "71600" in latest["error"] or "71_600" in latest["error"]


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
    # 두 날 × 두 보드 + 표기 항목 하나(합집합이므로 한 번만 남는다).
    assert len(both["source_revisions"]) == 5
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
    clock = Clock()
    with client_for() as client:
        assert main(argv(lake_root), client=client, now_ns=clock) == EXIT_OK
    with client_for(boards_for(BAS_DD_10)) as client:
        assert main(argv(lake_root, date=DATE_10), client=client, now_ns=clock) == EXIT_OK

    october = "market=KR/tf=D1/period=2026-10"
    assert stockcore.lake_current_generation(str(lake_root), "bars", PARTITION) == 1
    assert stockcore.lake_current_generation(str(lake_root), "bars", october) == 1
    assert len(stockcore.lake_read_bars(str(lake_root), "KR", "D1", DATE_10)["rows"]) == 3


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
    assert id_scheme_of(["krx_openapi:2026-09-19:sto/stk_bydd_trd:abc"]) is None
    assert id_scheme_of(["id-scheme:raw", "krx_openapi:x"]) == "raw"
    assert id_scheme_of(["id-scheme:canonical"]) == "canonical"
    assert id_scheme_of(["id-scheme:canonical", "id-scheme:raw"]) == "canonical + raw"
