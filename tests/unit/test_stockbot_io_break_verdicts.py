"""팩트체크 판정·기업행위의 lake 반입 (대표님 2026-10-10 결정 — US 큰 하루 변동은 규칙으로 자르지 않고 확인 뒤 기록).

* ``commit_break_verdicts`` — 판정 CSV → ``break_verdicts.v1``: 기본 dry-run(아무것도 쓰지 않음), ``--apply`` 로 격리 lake 에
  커밋, 같은 판정 재실행은 멱등, 바뀐 판정은 다음 revision(``supersedes``), 확인 시각 = 공개 시각(PIT), 티커는 세션 날짜에 먼저
  판정하고 안 되면 확인 시각에(``id_resolved_at``), 두 시각이 다른 id 면 거부·보고, 판정 못 한 티커는 행 없음.
* ``commit_fact_check_actions`` — 팩트체크 기업행위 CSV → ``corporate_actions.v1``: 원천 행 정정은 같은 ``action_id`` 의 다음
  revision, 이미 원장에 있는 행은 다시 쓰지 않음, 재실행 멱등.
* ``merge_actions`` — 최신 revision 이 팩트체크 정정이면 원천 재정규화가 되돌리지 않는다.

전부 오프라인: symbol master 는 ``stockcore.symbol_resolve`` 를 바꿔 끼우고(다른 수집기 시험과 같은 방식), lake 는 ``tmp_path``
의 격리 lake 다(실제 ``data/`` 에 쓰지 않는다). ``break_verdicts`` 를 모르는 옛 ``stockcore`` 휠이면 그 시험만 사유와 함께 건너뛴다
(휠은 배포 게이트에서 다시 만든다).
"""

from __future__ import annotations

import json
import sys
from datetime import UTC, datetime
from pathlib import Path

import pytest

_PYTHON_ROOT = Path(__file__).resolve().parents[2] / "python"
if str(_PYTHON_ROOT) not in sys.path:
    sys.path.insert(0, str(_PYTHON_ROOT))

try:
    import stockcore
except ImportError as exc:  # pragma: no cover
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.jobs import commit_break_verdicts as verdict_job  # noqa: E402
from stockbot_io.jobs import commit_fact_check_actions as action_job  # noqa: E402
from stockbot_io.normalize.corporate_actions import (  # noqa: E402
    corporate_action_row,
    merge_actions,
)


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: US master 가 아는 첫 순간(bootstrap) — 그 전 날짜의 판정은 UNKNOWN.
US_MASTER_FROM = ns(datetime(2026, 10, 2, 10, 55, tzinfo=UTC))
RUN = ns(datetime(2026, 10, 10, 12, 0, tzinfo=UTC))
IDS = {"ABVX": "US-000000101", "AGIO": "US-000000102", "MFP": "US-000000103", "DD": "US-000001553"}
#: 확인 시각에만 다른 증권을 가리키는 재사용 티커.
REUSED = {"OBX": ("US-000000201", "US-000000202")}


def _supports_break_verdicts() -> bool:
    try:
        stockcore.canonical_partition("break_verdicts", "2026-06-02", market="US")
    except (ValueError, RuntimeError):
        return False
    # The dry run validates through the commit's rule (2026-10-11): a wheel without
    # `lake_validate_rows` predates it.
    return hasattr(stockcore, "lake_validate_rows")


needs_wheel = pytest.mark.skipif(
    not _supports_break_verdicts(),
    reason="설치된 stockcore 휠이 break_verdicts·lake_validate_rows 를 모른다 — 배포 게이트의 새 휠에서 돈다",
)


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        assert root and provider == "kis" and market == "US"
        out = []
        for s in symbols:
            if s in REUSED:
                before, after = REUSED[s]
                out.append(
                    {
                        "symbol": s,
                        "status": "RESOLVED",
                        "instrument_id": before if at_ns < US_MASTER_FROM else after,
                    }
                )
            elif s in IDS and at_ns >= US_MASTER_FROM:
                out.append({"symbol": s, "status": "RESOLVED", "instrument_id": IDS[s]})
            elif s == "MFP":
                # The master has MFP from its listing (an older history than the bootstrap).
                out.append({"symbol": s, "status": "RESOLVED", "instrument_id": IDS[s]})
            else:
                out.append({"symbol": s, "status": "UNKNOWN", "instrument_id": None})
        return out

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)


def lake(tmp_path: Path) -> Path:
    root = tmp_path / "lake" / "canonical"
    root.mkdir(parents=True, exist_ok=True)
    return root


HEADER = "instrument_id,session_date,r,ledger,verdict,ledger_check,action_ratio,effective_date,evidence_url,evidence_kind,evidence_summary,confidence,checked_at_utc,notes,batch\n"


def verdict_csv(tmp_path: Path, rows: list[str], name: str = "verdicts.csv") -> Path:
    path = tmp_path / name
    path.write_text(HEADER + "".join(r + "\n" for r in rows), encoding="utf-8")
    return path


ABVX = "ABVX,2026-06-02,0.559,,REAL_MOVE,N/A,,,https://www.axios.com/abvx,news,Abivax fell 44% on malignancy cases.,HIGH,2026-10-10T08:32Z,,A"
MFP = 'MFP,2026-06-29,0.3167,,DATA_ERROR,,,2026-06-26,https://www.middleby.com/midera,press_release,"Placeholder bar, never traded.",HIGH,2026-10-10T08:35Z,,B'
OBX = "OBX,2026-08-04,1.79,,OTHER_ACTION,,,,https://www.sec.gov/obx,SEC_filing,Reverse merger listing.,MEDIUM,2026-10-10T08:35Z,,B"
NOPE = "ZZZZ,2026-05-01,0.4,,REAL_MOVE,N/A,,,https://example.com/z,news,Nothing.,HIGH,2026-10-10T08:35Z,,A"


@needs_wheel
def test_verdicts_dry_run_writes_nothing_and_apply_commits_point_in_time(tmp_path, capsys) -> None:
    root = lake(tmp_path)
    path = verdict_csv(tmp_path, [ABVX, MFP, OBX, NOPE])
    argv = ["--market", "US", "--csv", str(path), "--lake-root", str(root), "--no-gc"]

    assert verdict_job.main(argv, now_ns=lambda: RUN) == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["dry_run"] is True
    assert plan["rows_read"] == 4
    assert plan["resolved_at"] == {"CHECK": 1, "SESSION": 1, "LANE": 0}
    assert [u.split(":")[0] for u in plan["unresolved"]] == ["OBX 2026-08-04", "ZZZZ 2026-05-01"]
    assert "TICKER_REUSED" in plan["unresolved"][0]
    assert not (root / "break_verdicts").exists(), "dry-run wrote nothing"

    assert verdict_job.main([*argv, "--apply"], now_ns=lambda: RUN) == 0
    capsys.readouterr()
    rows = stockcore.lake_read_rows(str(root), "break_verdicts", "market=US/period=2026")["rows"]
    by_ticker = {r["ticker"]: r for r in rows}
    assert set(by_ticker) == {"ABVX", "MFP"}
    abvx = by_ticker["ABVX"]
    assert abvx["instrument_id"] == "US-000000101"
    assert abvx["id_resolved_at"] == "CHECK"  # the master begins after the session
    assert abvx["verdict_id"] == "US:US-000000101:2026-06-02:r0"
    checked = ns(datetime(2026, 10, 10, 8, 32, tzinfo=UTC))
    assert abvx["checked_at_ns"] == abvx["available_at_ns"] == checked
    assert abvx["ingested_at_ns"] == RUN
    assert abvx["checker"] == "fact-check batch A"
    assert abvx["source_id"] == "fact_check"
    assert by_ticker["MFP"]["id_resolved_at"] == "SESSION"
    assert by_ticker["MFP"]["verdict"] == "DATA_ERROR"

    # Re-run: the same verdicts are not written again.
    assert verdict_job.main([*argv, "--apply"], now_ns=lambda: RUN + 10**9) == 0
    again = json.loads(capsys.readouterr().out)
    assert again["unchanged"] == 2 and again["added"] == {}
    assert (
        stockcore.lake_current_generation(str(root), "break_verdicts", "market=US/period=2026") == 1
    )

    # A re-check that reads the evidence differently is the next revision.
    changed = verdict_csv(tmp_path, [ABVX.replace("REAL_MOVE", "DATA_ERROR")], name="recheck.csv")
    argv2 = [
        "--market",
        "US",
        "--csv",
        str(changed),
        "--lake-root",
        str(root),
        "--no-gc",
        "--apply",
    ]
    assert verdict_job.main(argv2, now_ns=lambda: RUN + 2 * 10**9) == 0
    capsys.readouterr()
    rows = stockcore.lake_read_rows(str(root), "break_verdicts", "market=US/period=2026")["rows"]
    revised = [r for r in rows if r["ticker"] == "ABVX" and r["revision"] == 1]
    assert len(revised) == 1
    assert revised[0]["supersedes"] == "US:US-000000101:2026-06-02:r0"
    assert revised[0]["verdict"] == "DATA_ERROR"


IDENTITY_HEADER = (
    "ticker,session_date,verdict,evidence_url,evidence_kind,evidence_summary,confidence,checked_at_utc,"
    "notes,batch,expected_instrument_id\n"
)


@needs_wheel
def test_an_identity_change_in_the_lane_survey_shape_is_planned_and_passes_the_rule(
    tmp_path, capsys
) -> None:
    """`IDENTITY_CHANGE` (5a lane identity survey, lead 2026-10-11) in `identity_verdicts.csv`'s shape:
    the job ignores the cross-check column ``expected_instrument_id``, and the dry run's Rust validation
    (the wheel's ``BREAK_VERDICT_KINDS``) accepts the kind."""
    root = lake(tmp_path)
    path = tmp_path / "identity_verdicts.csv"
    path.write_text(
        IDENTITY_HEADER
        + "ABVX,2026-06-02,IDENTITY_CHANGE,https://www.sec.gov/abvx,SEC_filing,"
        + "A new security took the lane at this session.,HIGH,2026-10-11T08:00Z,,5a,US-000000101\n",
        encoding="utf-8",
    )
    argv = ["--market", "US", "--csv", str(path), "--lake-root", str(root), "--no-gc"]
    assert verdict_job.main(argv, now_ns=lambda: RUN) == 0
    plan = json.loads(capsys.readouterr().out)
    assert plan["unresolved"] == [] and plan["by_verdict"] == {"IDENTITY_CHANGE": 1}
    [added] = plan["added"].values()
    assert added == ["US:US-000000101:2026-06-02:r0 ABVX IDENTITY_CHANGE (CHECK)"]
    assert not (root / "break_verdicts").exists(), "dry-run wrote nothing"


def test_a_csv_without_its_columns_or_with_a_wrong_code_is_refused(tmp_path, capsys) -> None:
    root = lake(tmp_path)
    bad = tmp_path / "bad.csv"
    bad.write_text("ticker,session_date\nABVX,2026-06-02\n", encoding="utf-8")
    assert verdict_job.main(["--market", "US", "--csv", str(bad), "--lake-root", str(root)]) == 2
    wrong = verdict_csv(tmp_path, [ABVX.replace("REAL_MOVE", "PROBABLY_REAL")], name="wrong.csv")
    assert verdict_job.main(["--market", "US", "--csv", str(wrong), "--lake-root", str(root)]) == 2
    assert not (root / "break_verdicts").exists()


# ── fact-check corporate actions ────────────────────────────────────────────

MASSIVE_ID = "massive_ca:split:Pdd:e0"


def seed_massive_split(root: Path) -> None:
    row = corporate_action_row(
        action_id=MASSIVE_ID,
        instrument_id="US-000001553",
        action_kind="SPLIT",
        source_id="massive_ca",
        source_revision="massive_ca:split:Pdd:CORPORATE_ACTION:0",
        ingested_at_ns=ns(datetime(2026, 10, 3, tzinfo=UTC)),
        available_at_ns=ns(datetime(2026, 10, 3, tzinfo=UTC)),
        ex_date="2025-11-03",
        ratio=(239, 100),
        quality="DEGRADED",
    )
    stockcore.lake_commit_rows(
        str(root),
        "corporate_actions",
        "market=US/period=2025",
        [row],
        writer_id="test",
        source_revisions=["seed"],
        expected_prev=0,
    )


ACTIONS_HEADER = "ticker,action_kind,ex_date,record_date,pay_date,ratio_num,ratio_den,cash_amount,currency,quality,evidence_ref,evidence_url,checked_at_utc,corrects_action_id,note\n"


def test_fact_check_actions_correct_a_source_row_by_revision_and_rerun_is_idempotent(
    tmp_path, capsys
) -> None:
    root = lake(tmp_path)
    seed_massive_split(root)
    path = tmp_path / "actions.csv"
    path.write_text(
        ACTIONS_HEADER
        + f"DD,SPINOFF,2025-11-03,2025-10-22,2025-11-01,3469,8319,,,DEGRADED,OCC #57534,https://example.com/occ,2026-10-10T08:35Z,{MASSIVE_ID},spin-off\n",
        encoding="utf-8",
    )
    argv = ["--market", "US", "--csv", str(path), "--lake-root", str(root), "--no-gc"]
    assert action_job.main(argv, now_ns=lambda: RUN) == 0
    plan = json.loads(capsys.readouterr().out)
    [added] = plan["added"]["market=US/period=2025"]
    assert added["action_kind"] == "SPINOFF" and added["revision"] == 1
    assert added["supersedes"] == f"{MASSIVE_ID}:SPLIT:r0"
    assert added["source_revision"].startswith("fact_check:OCC #57534|actions.csv@sha256:")
    assert (
        stockcore.lake_current_generation(str(root), "corporate_actions", "market=US/period=2025")
        == 1
    )

    assert action_job.main([*argv, "--apply"], now_ns=lambda: RUN) == 0
    capsys.readouterr()
    rows = stockcore.lake_read_rows(str(root), "corporate_actions", "market=US/period=2025")["rows"]
    assert {(r["source_id"], r["action_kind"], r["revision"]) for r in rows} == {
        ("massive_ca", "SPLIT", 0),
        ("fact_check", "SPINOFF", 1),
    }
    assert action_job.main([*argv, "--apply"], now_ns=lambda: RUN + 10**9) == 0
    rerun = capsys.readouterr().out
    assert '"added": {}' in rerun
    assert (
        stockcore.lake_current_generation(str(root), "corporate_actions", "market=US/period=2025")
        == 2
    )

    # A correction of a row the ledger does not hold is refused, never invented.
    orphan = tmp_path / "orphan.csv"
    orphan.write_text(
        ACTIONS_HEADER
        + "DD,SPINOFF,2025-11-03,,,1,2,,,DEGRADED,OCC,https://example.com/occ,2026-10-10T08:35Z,massive_ca:split:Pnope:e0,x\n",
        encoding="utf-8",
    )
    assert action_job.main(["--market", "US", "--csv", str(orphan), "--lake-root", str(root)]) == 2


def test_a_source_renormalization_never_reverts_a_fact_check_correction() -> None:
    massive = corporate_action_row(
        action_id=MASSIVE_ID,
        instrument_id="US-000001553",
        action_kind="SPLIT",
        source_id="massive_ca",
        source_revision="m:0",
        ingested_at_ns=1,
        available_at_ns=1,
        ex_date="2025-11-03",
        ratio=(239, 100),
    )
    fix = {
        **corporate_action_row(
            action_id=MASSIVE_ID,
            instrument_id="US-000001553",
            action_kind="SPINOFF",
            source_id="fact_check",
            source_revision="fact_check:OCC",
            ingested_at_ns=2,
            available_at_ns=2,
            ex_date="2025-11-03",
            ratio=(3469, 8319),
        ),
        "revision": 1,
        "supersedes": massive["action_row_id"],
        "action_row_id": f"{MASSIVE_ID}:SPINOFF:r1",
    }
    merged = merge_actions(
        {"market=US/period=2025": [massive, fix]},
        [massive],
        partition_of=lambda _row: "market=US/period=2025",
    )
    assert merged.added == {}
    assert merged.held_by_fact_check == [f"{MASSIVE_ID}:SPINOFF:r1"]


def test_a_ticker_neither_instant_knows_resolves_at_its_lane_last_bar(monkeypatch) -> None:
    """FLZH (lead 2026-10-11): the 2026-03 breaks are UGRO-era history yfinance stored under the
    later ticker. The master has FLZH only 06-16 .. 08-26, so neither the session (UGRO then) nor
    the check instant (FLZH delisted) resolves it; the D1 lane named FLZH ends inside the FLZH
    window, which is how the price view maps the lane — the verdict resolves there (``LANE``).
    LANE is asked only after both fail, and a ticker with no lane stays unresolved with the reason."""
    from stockbot_io.normalize import fact_check

    window = (
        ns(datetime(2026, 6, 16, 4, tzinfo=UTC)),
        ns(datetime(2026, 8, 26, 4, tzinfo=UTC)),
    )

    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        out = []
        for s in symbols:
            known = s == "FLZH" and window[0] <= at_ns < window[1]
            out.append(
                {
                    "symbol": s,
                    "status": "RESOLVED" if known else "UNKNOWN",
                    "instrument_id": "US-000014190" if known else None,
                }
            )
        return out

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    asked: list[set[str]] = []

    def lane_last(tickers: set[str]) -> dict[str, int]:
        asked.append(set(tickers))
        lanes = {"FLZH": ns(datetime(2026, 8, 21, 13, 30, tzinfo=UTC))}
        return {t: lanes[t] for t in tickers if t in lanes}

    checked = ns(datetime(2026, 10, 10, 8, 35, tzinfo=UTC))
    resolved, refused = fact_check.resolve_checked(
        "lake",
        "US",
        [("FLZH", "2026-03-23", checked), ("ZZZZ", "2026-05-01", checked)],
        lane_last=lane_last,
    )
    assert resolved == {("FLZH", "2026-03-23"): ("US-000014190", "LANE")}
    assert "이 이름의 D1 lane 없음" in refused[("ZZZZ", "2026-05-01")]
    assert asked == [{"FLZH", "ZZZZ"}], "only the tickers both instants failed"

    # Without a lane reader the old answer stands.
    resolved, refused = fact_check.resolve_checked("lake", "US", [("FLZH", "2026-03-23", checked)])
    assert resolved == {}
    assert ("FLZH", "2026-03-23") in refused


@needs_wheel
def test_a_lane_resolved_verdict_passes_the_commit_rule() -> None:
    """The dry run judges rows by the commit's own rule (2026-10-11: a LANE row the installed wheel
    refused was reported green): a LANE-resolved row passes `lake_validate_rows`, an unknown
    resolution instant is refused there, before any commit."""
    row = {
        "verdict_id": "US:US-000014190:2026-03-23:r0",
        "market": "US",
        "instrument_id": "US-000014190",
        "ticker": "FLZH",
        "id_resolved_at": "LANE",
        "session_date": "2026-03-23",
        "verdict": "REAL_MOVE",
        "evidence_url": "https://example.com/flzh",
        "evidence_kind": "news",
        "evidence_summary": "checked",
        "confidence": "HIGH",
        "checker": "fixture",
        "notes": None,
        "source_id": "fact_check",
        "source_revision": "fixture@sha256:0",
        "checked_at_ns": ns(datetime(2026, 10, 10, 8, 35, tzinfo=UTC)),
        "available_at_ns": ns(datetime(2026, 10, 10, 8, 35, tzinfo=UTC)),
        "ingested_at_ns": ns(datetime(2026, 10, 10, 9, 0, tzinfo=UTC)),
        "revision": 0,
        "supersedes": None,
    }
    partition = stockcore.canonical_partition("break_verdicts", "2026-03-23", market="US")
    assert stockcore.lake_validate_rows("break_verdicts", partition, [row]) == 1
    with pytest.raises(ValueError):
        stockcore.lake_validate_rows(
            "break_verdicts", partition, [{**row, "id_resolved_at": "TODAY"}]
        )
