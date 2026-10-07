"""DAT-13 기업행위 이력 — events → `corporate_actions.v1` 커밋 job · 과거 백필(DART·예탁원·Massive) · 예산 원장.

전부 오프라인: HTTP 는 `httpx.MockTransport`, symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다(다른 수집기 시험과
같은 방식), lake 는 `tmp_path` 의 격리 lake(설치된 `stockcore` 의 실제 커밋·검증 경로). 모의 응답의 칸 이름은 공식 문서
(OpenDART DS005 개발가이드 · KIS ``chk_ksdinfo_*`` COLUMN_MAPPING · Massive ``/stocks/v1/*`` 문서)의 것이고, 값은 지어낸 것이다.
"""

from __future__ import annotations

import json
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io import events_layout
from stockbot_io.backfill_ledger import BackfillLedger, LedgerBudget, LedgerError
from stockbot_io.jobs import backfill_corporate_actions as backfill
from stockbot_io.jobs import commit_corporate_actions as commit_job
from stockbot_io.normalize.corporate_actions import (
    merge_actions,
    partition_date,
    raw_actions_from_events,
    split_filing_crosscheck,
)
from stockbot_io.normalize.events import event_row
from stockbot_io.providers.base import CallBudget, ProviderError, RawRequest
from stockbot_io.providers.kr import dart_major_reports as dart
from stockbot_io.providers.kr.dart_client import DartClient
from stockbot_io.providers.us import massive_corporate_actions as massive

KST = timezone(timedelta(hours=9))
DART_KEY = "dart-secret-key-000"
MASSIVE_KEY = "massive-secret-key-000"
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
KR_IDS = {"005930": "KR-000000001", "035720": "KR-000000002", "000660": "KR-000000003"}
US_IDS = {"AAPL": "US-000000015", "FICT": "US-000000789"}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-10-03(토) 20:00 KST — 두 시장 모두 장 밖.
RUN = ns(datetime(2026, 10, 3, 20, 0, tzinfo=KST))
#: US master 가 아는 첫 순간(bootstrap) — 그 전 날짜의 판정은 UNKNOWN.
US_MASTER_FROM = ns(datetime(2026, 10, 2, 19, 55, tzinfo=KST))


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    seen: list[tuple[str, str, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        assert root and provider == "kis"
        seen.extend((market, s, at_ns) for s in symbols)
        ids = KR_IDS if market == "KR" else US_IDS
        out = []
        for s in symbols:
            known = s in ids and (market == "KR" or at_ns >= US_MASTER_FROM)
            out.append(
                {"symbol": s, "status": "RESOLVED", "instrument_id": ids[s]}
                if known
                else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            )
        return out

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return seen


def lake(tmp_path: Path) -> Path:
    root = tmp_path / "lake" / "canonical"
    root.mkdir(parents=True, exist_ok=True)
    return root


# ── 이벤트 행 만들기(커밋된 events.v1 모양) ─────────────────────────────────


def dart_event(rcept: str, kind: str, detail: list | None, *, instrument: str = "KR-000000001", source_kind: str | None = None, status: str = "PRESENT") -> dict:
    return event_row(
        source_id="dart_ds005",
        source_event_id=rcept,
        event_kind="MAJOR_REPORT",
        source_event_kind=source_kind or f"DS005:{kind}",
        instrument_id=instrument,
        payload={
            "correction": False,
            "detail": detail,
            "detail_status": status,
            "report": {"rcept_no": rcept, "rcept_dt": rcept[:8]},
            "type": kind,
            "type_ko": kind,
        },
        ingested_at_ns=RUN,
        available_date=f"{rcept[:4]}-{rcept[4:6]}-{rcept[6:8]}",
        quality="HEALTHY" if status == "PRESENT" else "DEGRADED",
    )


def ksd_event(tail: str, row: dict, *, instrument: str = "KR-000000001", at: int = RUN) -> dict:
    return event_row(
        source_id="kis_ksd",
        source_event_id=f"TR:{tail}:{json.dumps(row, sort_keys=True)[:24]}",
        event_kind="CORPORATE_SCHEDULE",
        source_event_kind=f"TR:{tail}",
        instrument_id=instrument,
        payload={"type": tail, "type_ko": tail, "row": row},
        ingested_at_ns=at,
        available_at_ns=at,
    )


def massive_event(kind: str, row: dict, *, instrument: str = "US-000000015", quality: str = "HEALTHY") -> dict:
    available = {"available_date": row["declaration_date"]} if row.get("declaration_date") else {"available_at_ns": RUN}
    return event_row(
        source_id="massive_ca",
        source_event_id=f"{kind}:{row['id']}",
        event_kind="CORPORATE_ACTION",
        source_event_kind=f"MASSIVE:{kind}",
        instrument_id=instrument,
        payload={"type": kind, "ticker": row["ticker"], "row": row},
        ingested_at_ns=RUN,
        quality=quality,
        **available,
    )


BONUS = [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "500,000", "nstk_asstd": "2024년 03월 15일"}]


# ── 정규화 ───────────────────────────────────────────────────────────────────


def test_ksd_rows_use_the_documented_field_names() -> None:
    split = ksd_event("rev-split", {"sht_cd": "005930", "inter_bf_face_amt": "5000", "inter_af_face_amt": "100", "list_dt": "2024/05/20", "record_date": "20240515"})
    # 자본감소의 상장일 칸은 ``list_dt`` 다(``list_date`` 는 무상·유상 일정의 칸) — chk_ksdinfo_cap_dcrs. 값은 ``YYYY/MM/DD``.
    reduction = ksd_event("cap-dcrs", {"sht_cd": "005930", "record_date": "20240306", "list_dt": "2024/03/25", "reduce_cap_rate": "0.10", "comp_way": "곱하기"})
    wrong_name = ksd_event("cap-dcrs", {"sht_cd": "005930", "list_date": "2024/03/25", "reduce_cap_rate": "0.10"})
    out = raw_actions_from_events([split, reduction, wrong_name])
    got = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"], r["record_date"]) for r in out.rows]
    assert got == [
        ("SPLIT", 50, 1, "2024-05-20", "2024-05-15"),
        ("CAPITAL_REDUCTION", None, None, "2024-03-25", "2024-03-06"),
    ]
    # 쓰는 칸의 뜻이 실측으로 확정됐다(DAT-13c) — 원천 이벤트의 품질을 잇는다.
    assert {r["quality"] for r in out.rows} == {"HEALTHY"}
    assert out.skipped["kis_ksd:cap-dcrs: 날짜 칸 없음"] == 1


def test_dart_kinds_not_built_say_why_and_split_filings_make_no_row() -> None:
    pific = dart_event("20240102000001", "pifricDecsn", [{}])
    merger = dart_event("20240102000002", "cmpMgDecsn", [{}])
    filing = dart_event("20240102000003", None, None, source_kind="DART_I:주식분할결정", status="NOT_AVAILABLE")
    out = raw_actions_from_events([pific, merger, filing])
    assert out.rows == []
    reasons = " | ".join(out.skipped)
    # 유무상증자는 두 부분을 각자 읽는다 — 칸이 비면 부분마다 사유(행을 지어내지 않는다).
    assert "pifricDecsn.piic: 모르는 증자방식" in reasons and "pifricDecsn.fric: 보통주 증자전·신주 수 없음" in reasons
    assert "가격 기준을 바꾸는 기업행위 아님" not in reasons
    assert "합병" in reasons
    assert "예탁원 액면교체와 교차 확인만" in reasons


def test_massive_events_map_splits_stock_dividends_and_dividends() -> None:
    events = [
        massive_event("split", {"id": "E1", "ticker": "AAPL", "execution_date": "2025-06-02", "split_from": 1, "split_to": 4, "adjustment_type": "forward_split"}),
        massive_event("split", {"id": "E2", "ticker": "AAPL", "execution_date": "2025-07-01", "split_from": 10, "split_to": 1, "adjustment_type": "reverse_split"}),
        massive_event("split", {"id": "E3", "ticker": "AAPL", "execution_date": "2025-08-01", "split_from": 100, "split_to": 105, "adjustment_type": "stock_dividend"}, quality="DEGRADED"),
        massive_event("split", {"id": "E4", "ticker": "AAPL", "execution_date": "2025-08-02", "split_from": 105, "split_to": 100, "adjustment_type": "stock_dividend"}),
        massive_event("dividend", {"id": "D1", "ticker": "AAPL", "ex_dividend_date": "2025-08-11", "record_date": "2025-08-11", "pay_date": "2025-08-14", "declaration_date": "2025-07-31", "cash_amount": 0.26, "currency": "USD"}),
    ]
    out = raw_actions_from_events(events)
    got = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"], r["cash_amount_raw"], r["quality"]) for r in out.rows]
    assert got == [
        ("SPLIT", 4, 1, "2025-06-02", None, "HEALTHY"),
        ("REVERSE_SPLIT", 1, 10, "2025-07-01", None, "HEALTHY"),
        ("BONUS_ISSUE", 21, 20, "2025-08-01", None, "DEGRADED"),
        ("DIVIDEND", None, None, "2025-08-11", 26, "HEALTHY"),
    ]
    assert out.rows[0]["action_id"] == "massive_ca:split:E1:e0"
    assert out.rows[3]["available_date"] == "2025-07-31" and out.rows[0]["availability_policy"] == "EXACT"
    assert any("stock_dividend 인데" in reason for reason in out.skipped)


def _row(action_id: str, ex: str, ratio: tuple[int, int] = (2, 1)) -> dict:
    out = raw_actions_from_events([ksd_event("rev-split", {"inter_bf_face_amt": str(ratio[0] * 100), "inter_af_face_amt": str(ratio[1] * 100), "list_dt": ex.replace("-", "")})]).rows[0]
    return {**out, "action_id": action_id, "action_row_id": f"{action_id}:{out['action_kind']}:r0"}


def test_merge_actions_appends_revisions_in_their_own_contract_partition() -> None:
    a, b = _row("kis_ksd:A:e0", "2024-05-20"), _row("kis_ksd:B:e0", "2025-01-10")
    first = merge_actions({}, [a, b], partition_of=lambda r: f"p{r['ex_date'][:4]}")
    assert sorted(first.added) == ["p2024", "p2025"] and first.unchanged == 0
    # 같은 내용 = 그대로. 정규화기가 같은 이벤트를 다르게 읽으면 다음 revision — 효력일 해가 바뀌면 **그 해의** 파티션에
    # (계약 `validate_partition` 은 행 자신의 효력일 해를 요구하고, lake 는 대상 행을 모든 파티션 이력에서 증명한다).
    a2 = _row("kis_ksd:A:e0", "2025-02-03")
    second = merge_actions(first.snapshots, [a2, b], partition_of=lambda r: f"p{r['ex_date'][:4]}")
    assert second.unchanged == 1 and list(second.added) == ["p2025"]
    (revised,) = second.added["p2025"]
    assert revised["revision"] == 1 and revised["supersedes"] == a["action_row_id"]
    assert revised["action_row_id"].endswith(":r1") and len(second.snapshots["p2025"]) == 2
    # 이번 정규화가 만들지 않은 사실은 지우지 않고 센다.
    third = merge_actions({**first.snapshots, **second.snapshots}, [b], partition_of=lambda r: "x")
    assert third.added == {} and third.not_reproduced == 1
    with pytest.raises(ValueError, match="두 번"):
        merge_actions({}, [a, a], partition_of=lambda r: "p")


def test_split_filings_cross_check_against_ksd_par_value_rows() -> None:
    filing = dart_event("20240402000001", None, None, source_kind="DART_I:주식분할결정", status="NOT_AVAILABLE")
    lone = dart_event("20240402000002", None, None, instrument="KR-000000002", source_kind="DART_I:주식병합결정", status="NOT_AVAILABLE")
    ksd_rows = raw_actions_from_events([
        ksd_event("rev-split", {"inter_bf_face_amt": "500", "inter_af_face_amt": "100", "list_dt": "20240520"}),
        ksd_event("rev-split", {"inter_bf_face_amt": "100", "inter_af_face_amt": "500", "list_dt": "20240601"}, instrument="KR-000000003"),
    ]).rows  # fmt: skip
    check = split_filing_crosscheck([filing, lone], ksd_rows)
    assert check.matched == ["KR-000000001 20240402000001"]
    assert check.dart_only == ["KR-000000002 20240402000002 접수 2024-04-02"]
    assert check.ksd_only == ["KR-000000003 효력 2024-06-01"]


# ── commit job (events → corporate_actions, 격리 lake) ──────────────────────


def commit_events(root: Path, rows: list[dict], market: str) -> None:
    # 원천 계열 배치(DAT-24c) — 파티션 규칙은 job 과 같은 `events_layout` 하나.
    groups = events_layout.group_by_partition(rows)
    assert all(p.startswith(f"market={market}/") for p in groups)
    for partition, part in groups.items():
        current = stockcore.lake_current_generation(str(root), "events", partition)
        existing = stockcore.lake_read_rows(str(root), "events", partition)["rows"] if current else []
        stockcore.lake_commit_rows(
            str(root), "events", partition, existing + part,
            writer_id="test", source_revisions=["fixture"], expected_prev=current or 0,
        )  # fmt: skip


def read_actions(root: Path, partition: str) -> dict[str, Any]:
    return stockcore.lake_read_rows(str(root), "corporate_actions", partition)


def manifests(tmp_path: Path) -> list[dict]:
    return [json.loads(p.read_text(encoding="utf-8")) for p in sorted((tmp_path / "lake" / "jobs").glob("corporate-actions-*.json"))]


def test_commit_job_commits_incrementally_and_keeps_corrections(tmp_path, capsys) -> None:
    root = lake(tmp_path)
    bonus = dart_event("20240228000001", "fricDecsn", BONUS)
    reduction = dart_event(
        "20240305000002", "crDecsn",
        [{"bfcr_tisstk_ostk": "10,000,000", "atcr_tisstk_ostk": "1,000,000", "cr_mth": "무상감자", "cr_std": "2024년 04월 01일", "crsc_nstklstprd": "2024년 04월 22일"}],
        instrument="KR-000000002",
    )  # fmt: skip
    split = ksd_event("rev-split", {"sht_cd": "000660", "inter_bf_face_amt": "5000", "inter_af_face_amt": "500", "list_dt": "20250512"}, instrument="KR-000000003")
    filing = dart_event("20250402000009", None, None, instrument="KR-000000003", source_kind="DART_I:주식분할결정", status="NOT_AVAILABLE")
    meeting = ksd_event("sharehld-meet", {"sht_cd": "005930"})
    commit_events(root, [bonus, reduction, split, filing, meeting], "KR")

    argv = ["--market", "KR", "--lake-root", str(root), "--commit", "--no-gc"]
    assert commit_job.main(argv, now_ns=lambda: RUN) == 0
    y2024 = read_actions(root, "market=KR/period=2024")
    y2025 = read_actions(root, "market=KR/period=2025")
    assert y2024["generation"] == 1 and y2025["generation"] == 1
    kinds = sorted((r["action_kind"], r["instrument_id"]) for r in y2024["rows"] + y2025["rows"])
    assert kinds == [("BONUS_ISSUE", "KR-000000001"), ("CAPITAL_REDUCTION", "KR-000000002"), ("SPLIT", "KR-000000003")]
    assert any(r.startswith("normalizer:") for r in y2024["source_revisions"])
    assert any(r.startswith("events:market=KR/source=dart_ds005/period=2024:gen") for r in y2024["source_revisions"])
    notes = [line for m in manifests(tmp_path) for line in m["skipped"]]
    assert any("교차" in n and "둘 다 1" in n for n in notes)

    # 같은 입력으로 다시 = 새 generation 없음(멱등).
    assert commit_job.main(argv, now_ns=lambda: RUN + 10**9) == 0
    assert read_actions(root, "market=KR/period=2024")["generation"] == 1

    # 원천 정정(events 의 다음 revision)은 새 원장 행 — 원 행은 그대로 남는다.
    corrected = dart_event(
        "20240228000001", "fricDecsn",
        [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "1,000,000", "nstk_asstd": "2024년 03월 15일"}],
    )  # fmt: skip
    corrected = {**corrected, "revision": 1, "supersedes": bonus["event_id"], "event_id": bonus["event_id"][:-1] + "1"}
    commit_events(root, [corrected], "KR")
    assert commit_job.main(argv, now_ns=lambda: RUN + 2 * 10**9) == 0
    after = read_actions(root, "market=KR/period=2024")
    assert after["generation"] == 2
    bonus_rows = sorted((r["action_id"], r["ratio_num"], r["ratio_den"]) for r in after["rows"] if r["action_kind"] == "BONUS_ISSUE")
    assert bonus_rows == [
        ("dart_ds005:20240228000001:e0", 3, 2),
        ("dart_ds005:20240228000001:e1", 2, 1),
    ]
    assert "Traceback" not in capsys.readouterr().err


def test_rows_without_an_ex_date_go_where_the_contract_puts_them(tmp_path, capsys) -> None:
    """2026-10-03 실실행 `--market KR` exit 3: job 은 효력일 다음에 **기준일**의 해로 파티션을 골랐고, 계약(Rust
    ``validate_partition``)은 효력일이 없으면 알게 된 날의 해다 — 기준일 2023 · 오늘 받은 예탁원 행, 기준일 2024 · 2023 년
    접수 DART 행이 서로 다른 해로 갈렸다. US 는 모든 원장 행에 효력일(Massive 실행일·배당락일, KIS 배당락·상폐일)이 있어 두 규칙이
    같은 해를 냈다."""
    root = lake(tmp_path)
    ksd_bonus = ksd_event("bonus-issue", {"sht_cd": "005930", "record_date": "20230915", "fix_rate": "1"})  # 권리락일 없음
    dart_bonus = dart_event(
        "20231220000001", "fricDecsn",
        [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "500,000", "nstk_asstd": "2024년 01월 10일"}],
        instrument="KR-000000002",
    )  # fmt: skip
    commit_events(root, [ksd_bonus, dart_bonus], "KR")
    argv = ["--market", "KR", "--lake-root", str(root), "--commit", "--no-gc"]
    assert commit_job.main(argv, now_ns=lambda: RUN) == 0, capsys.readouterr().err
    # 예탁원: 효력일 없음 → 받은 순간(2026). DART: 효력일 없음 → 접수일(2023) — 기준일(2023·2024)이 아니다.
    y2026 = read_actions(root, "market=KR/period=2026")["rows"]
    y2023 = read_actions(root, "market=KR/period=2023")["rows"]
    assert [(r["source_id"], r["record_date"]) for r in y2026] == [("kis_ksd", "2023-09-15")]
    assert [(r["source_id"], r["record_date"]) for r in y2023] == [("dart_ds005", "2024-01-10")]
    assert partition_date({"ex_date": None, "effective_at_ns": None, "available_date": None, "available_at_ns": RUN}) == "2026-10-03"
    assert partition_date({"ex_date": "2025-01-02", "available_at_ns": RUN}) == "2025-01-02"


def test_a_revision_that_learns_its_ex_date_commits_in_that_year(tmp_path, capsys, monkeypatch) -> None:
    """DAT-13c 재현: 예탁원 상장일 ``YYYY/MM/DD`` 를 못 읽던 판이 효력일 없는 행을 받은 해(2026)에 커밋했고, 읽게 된 판의 다음
    revision 은 효력일의 해(2024) 파티션에 가야 한다 — 직전 행 파티션(2026)에 넣으면 Rust 계약이 커밋을 거부했다(exit 3)."""
    from stockbot_io.normalize import corporate_actions as ca

    root = lake(tmp_path)
    split = ksd_event("rev-split", {"sht_cd": "005930", "inter_bf_face_amt": "500", "inter_af_face_amt": "100", "list_dt": "2024/03/18", "record_date": "20240229"})
    commit_events(root, [split], "KR")
    argv = ["--market", "KR", "--lake-root", str(root), "--commit", "--no-gc"]
    real = ca.parse_day
    monkeypatch.setattr(ca, "parse_day", lambda value: None if "/" in str(value or "") else real(value))
    assert commit_job.main(argv, now_ns=lambda: RUN) == 0, capsys.readouterr().err
    (old,) = read_actions(root, "market=KR/period=2026")["rows"]
    assert old["ex_date"] is None and old["revision"] == 0
    monkeypatch.setattr(ca, "parse_day", real)
    assert commit_job.main(argv, now_ns=lambda: RUN + 10**9) == 0, capsys.readouterr().err
    (new,) = read_actions(root, "market=KR/period=2024")["rows"]
    assert (new["ex_date"], new["revision"], new["supersedes"]) == ("2024-03-18", 1, old["action_row_id"])
    assert read_actions(root, "market=KR/period=2026")["rows"] == [old], "커밋된 행은 그대로"
    assert commit_job.main(argv, now_ns=lambda: RUN + 2 * 10**9) == 0
    assert read_actions(root, "market=KR/period=2024")["generation"] == 1, "재실행 = 새 generation 없음"


def test_commit_job_dry_run_writes_nothing_and_us_reads_massive(tmp_path, capsys) -> None:
    root = lake(tmp_path)
    commit_events(root, [
        massive_event("split", {"id": "E1", "ticker": "AAPL", "execution_date": "2025-06-02", "split_from": 1, "split_to": 4, "adjustment_type": "forward_split"}),
        massive_event("dividend", {"id": "D1", "ticker": "AAPL", "ex_dividend_date": "2025-08-11", "declaration_date": "2025-07-31", "cash_amount": 0.26, "currency": "USD"}),
    ], "US")  # fmt: skip
    assert commit_job.main(["--market", "US", "--lake-root", str(root)], now_ns=lambda: RUN) == 0
    printed = [json.loads(line) for line in capsys.readouterr().out.splitlines() if line.startswith("{")]
    assert printed and all(m["dry_run"] and m["generation"] is None for m in printed)
    assert stockcore.lake_current_generation(str(root), "corporate_actions", "market=US/period=2025") is None
    assert commit_job.main(["--market", "US", "--lake-root", str(root), "--commit", "--no-gc"], now_ns=lambda: RUN) == 0
    rows = read_actions(root, "market=US/period=2025")["rows"]
    assert sorted(r["action_kind"] for r in rows) == ["DIVIDEND", "SPLIT"]


def test_commit_job_with_no_events_is_a_quiet_success(tmp_path) -> None:
    root = lake(tmp_path)
    assert commit_job.main(["--market", "KR", "--lake-root", str(root), "--commit"], now_ns=lambda: RUN) == 0
    assert not (root / "corporate_actions").exists()
    assert commit_job.main(["--market", "KR", "--lake-root", str(tmp_path / "elsewhere")]) == commit_job.EXIT_LAKE


# ── DART 범위 좁히기 · 거래소공시 분할 공시 ─────────────────────────────────


def listing(rcept: str, name: str, code: str, corp: str) -> dict[str, str]:
    return {
        "corp_code": corp, "corp_name": "가상", "corp_cls": "Y", "stock_code": code,
        "report_nm": name, "rcept_no": rcept, "flr_nm": "가상", "rcept_dt": rcept[:8], "rm": "",
    }  # fmt: skip


class Dart:
    """모의 OpenDART: ``list.json`` B(주요사항) · I(거래소공시), 세부 = corp_code 로. 창(bgn_de)마다 다른 목록."""

    def __init__(self, b_rows: dict[str, list], i_rows: dict[str, list], details: dict[str, list]) -> None:
        self.b_rows, self.i_rows, self.details = b_rows, i_rows, details
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        params = dict(request.url.params)
        assert params.pop("crtfc_key") == DART_KEY
        endpoint = request.url.path.rsplit("/", 1)[-1].removesuffix(".json")
        self.calls.append((endpoint, params))
        if endpoint == "list":
            table = self.b_rows if params["pblntf_ty"] == "B" else self.i_rows
            rows = table.get(params["bgn_de"], [])
            return httpx.Response(200, json={"status": "000", "total_page": 1, "list": rows})
        rows = [r for r in self.details.get(endpoint, []) if r["corp_code"] == params["corp_code"]]
        if not rows:
            return httpx.Response(200, json={"status": "013", "message": "없음"})
        return httpx.Response(200, json={"status": "000", "list": rows})


B_WINDOW = {
    "20240101": [
        listing("20240228000001", "주요사항보고서(무상증자결정)", "005930", "00126380"),
        listing("20240228000002", "주요사항보고서(전환사채권발행결정)", "005930", "00126380"),
        listing("20240228000003", "주요사항보고서(자기전환사채만기전취득결정)", "035720", "00258801"),
    ]
}
I_WINDOW = {
    "20240101": [
        listing("20240302000001", "주식분할결정", "000660", "00164779"),
        listing("20240305000001", "[기재정정]주식분할결정", "000660", "00164779"),
        listing("20240306000001", "주식분할결정(자율공시)", "035720", "00258801"),
    ]
}
DETAILS = {
    "fricDecsn": [{"rcept_no": "20240228000001", "corp_code": "00126380", **BONUS[0]}],
    "cvbdIsDecsn": [{"rcept_no": "20240228000002", "corp_code": "00126380", "bd_fta": "10"}],
}


def test_dart_endpoint_scope_and_split_filings() -> None:
    handler = Dart(B_WINDOW, I_WINDOW, DETAILS)
    client = DartClient(DART_KEY, httpx.Client(transport=httpx.MockTransport(handler)), sleep=lambda _s: None, now_ns=lambda: RUN)
    source = dart.DartMajorReportsProvider(
        client, symbol_master="m", days=90, now_ns=lambda: RUN,
        endpoints=dart.CORPORATE_ACTION_ENDPOINTS, split_filings=True,
    )  # fmt: skip
    report = source.normalize_report(source.fetch(RawRequest("KR", "2024-03-30")))
    assert [c[0] for c in handler.calls] == ["list", "list", "fricDecsn"], "범위 밖 종류의 세부는 부르지 않는다"
    kinds = sorted((r["source_event_kind"], r["source_event_id"], r["quality"]) for r in report.rows)
    assert kinds == [
        ("DART_I:주식분할결정", "20240302000001", "DEGRADED"),
        ("DART_I:주식분할결정", "20240305000001", "DEGRADED"),
        ("DS005:fricDecsn", "20240228000001", "HEALTHY"),
    ]
    filing = json.loads(next(r for r in report.rows if r["source_event_id"] == "20240305000001")["payload_json"])
    assert filing["detail_status"] == "NOT_AVAILABLE" and filing["correction"] is True
    assert report.out_of_scope_reports == {"자기전환사채만기전취득결정": 1, "전환사채권발행결정": 1}
    assert report.split_name_variants == {"주식분할결정(자율공시)": 1}
    assert any("표와 다른 보고서명" in line for line in report.skipped)
    with pytest.raises(ProviderError, match="모르는 DS005 종류"):
        dart.DartMajorReportsProvider(client, symbol_master="m", endpoints=["nope"])


def test_dart_client_budget_gates_every_call() -> None:
    handler = Dart(B_WINDOW, {}, DETAILS)
    client = DartClient(
        DART_KEY, httpx.Client(transport=httpx.MockTransport(handler)), sleep=lambda _s: None,
        budget=CallBudget(1),
    )  # fmt: skip
    client.get("list.json", {"bgn_de": "20240101", "pblntf_ty": "B"})
    with pytest.raises(ProviderError, match="호출 예산 1회 소진"):
        client.get("list.json", {"bgn_de": "20240101", "pblntf_ty": "B"})
    assert len(handler.calls) == 1


# ── Massive 클라이언트 · provider ────────────────────────────────────────────


class Clock:
    def __init__(self) -> None:
        self.t = 1000.0
        self.slept: list[float] = []

    def monotonic(self) -> float:
        return self.t

    def sleep(self, seconds: float) -> None:
        self.slept.append(seconds)
        self.t += seconds


class Massive:
    """모의 Massive: 쪽마다 ``next_url``(같은 호스트), 인증은 Bearer 헤더만."""

    def __init__(self, pages: dict[str, list[list[dict]]], *, throttle_first: bool = False, foreign_next: bool = False) -> None:
        self.pages, self.throttle_first, self.foreign_next = pages, throttle_first, foreign_next
        self.calls: list[httpx.URL] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        assert request.headers["authorization"] == f"Bearer {MASSIVE_KEY}"
        assert MASSIVE_KEY not in str(request.url)
        self.calls.append(request.url)
        if self.throttle_first and len(self.calls) == 1:
            return httpx.Response(429, json={"status": "ERROR"})
        kind = "split" if "splits" in request.url.path else "dividend"
        page = int(request.url.params.get("cursor", "0"))
        rows = self.pages[kind][page]
        body: dict[str, Any] = {"status": "OK", "request_id": "r", "results": rows}
        if page + 1 < len(self.pages[kind]):
            host = "https://evil.example.com" if self.foreign_next else massive.BASE_URL
            body["next_url"] = f"{host}{request.url.path}?cursor={page + 1}"
        return httpx.Response(200, json=body)


SPLITS = [
    [{"id": "E1", "ticker": "AAPL", "execution_date": "2025-06-02", "split_from": 1, "split_to": 4, "adjustment_type": "forward_split", "historical_adjustment_factor": 0.25}],
    [{"id": "E2", "ticker": "ZZZQ", "execution_date": "2025-06-03", "split_from": 1, "split_to": 2, "adjustment_type": "forward_split"},
     {"id": "E3", "ticker": "FICT", "execution_date": "2026-10-05", "split_from": 10, "split_to": 1, "adjustment_type": "reverse_split"}],
]  # fmt: skip
DIVIDENDS = [
    [{"id": "D1", "ticker": "AAPL", "ex_dividend_date": "2025-08-11", "declaration_date": "2025-07-31", "cash_amount": 0.26, "currency": "USD", "split_adjusted_cash_amount": 0.26},
     {"id": "D2", "ticker": "AAPL", "ex_dividend_date": "2026-11-11", "declaration_date": "2026-12-01", "cash_amount": 0.27, "currency": "USD"},
     {"id": "D3", "ticker": "", "ex_dividend_date": "2025-08-11", "cash_amount": 1, "currency": "USD"}],
]  # fmt: skip


def massive_client(handler: Massive, clock: Clock, *, budget: CallBudget | None = None) -> massive.MassiveClient:
    return massive.MassiveClient(
        MASSIVE_KEY, httpx.Client(transport=httpx.MockTransport(handler)),
        budget=budget, now_ns=lambda: RUN, sleep=clock.sleep, monotonic=clock.monotonic,
    )  # fmt: skip


def test_massive_client_pages_with_date_filters_and_paces_five_per_minute() -> None:
    clock = Clock()
    handler = Massive({"split": SPLITS * 3})
    client = massive_client(handler, clock)
    rows, revisions, _received = client.list_all("split", date(2024, 10, 3), date(2026, 10, 3))
    assert len(rows) == 9 and len(revisions) == 6
    first = handler.calls[0]
    assert first.path == "/stocks/v1/splits"
    assert dict(first.params) == {
        "execution_date.gte": "2024-10-03", "execution_date.lte": "2026-10-03",
        "limit": "5000", "sort": "execution_date.asc",
    }  # fmt: skip
    # 여섯 번째 호출 전에 첫 호출이 60초 창을 벗어날 때까지 잤다.
    assert len(clock.slept) == 1 and clock.slept[0] > 59


def test_massive_client_refuses_foreign_next_url_and_retries_429_once() -> None:
    clock = Clock()
    with pytest.raises(ProviderError, match=r"api\.massive\.com 이 아니다"):
        massive_client(Massive({"split": SPLITS}, foreign_next=True), clock).list_all("split", date(2025, 1, 1), date(2025, 12, 31))
    throttled = Massive({"split": SPLITS[:1]}, throttle_first=True)
    rows, _rev, _r = massive_client(throttled, clock).list_all("split", date(2025, 1, 1), date(2025, 12, 31))
    assert len(rows) == 1 and len(throttled.calls) == 2 and massive.THROTTLE_WAIT_S in clock.slept
    with pytest.raises(ProviderError, match="예산 1회 소진"):
        massive_client(Massive({"split": SPLITS}), Clock(), budget=CallBudget(1)).list_all("split", date(2025, 1, 1), date(2025, 12, 31))


def test_massive_provider_resolves_at_the_event_date_then_at_receipt(resolver) -> None:
    clock = Clock()
    handler = Massive({"split": SPLITS, "dividend": DIVIDENDS})
    source = massive.MassiveCorporateActionsProvider(
        massive_client(handler, clock), symbol_master="m", start=date(2024, 10, 3), end=date(2026, 12, 31)
    )
    report = source.normalize_report(source.fetch(RawRequest("US", "2026-10-03")))
    by_id = {r["source_event_id"]: r for r in report.rows}
    assert sorted(by_id) == ["dividend:D1", "dividend:D2", "split:E1", "split:E3"]
    e1 = json.loads(by_id["split:E1"]["payload_json"])
    # 2025-06-02 의 티커는 master 가 모른다(US 이력 = bootstrap 부터) → 받은 순간 판정 + DEGRADED.
    assert e1["resolved_at"] == "RECEIPT" and by_id["split:E1"]["quality"] == "DEGRADED"
    assert "historical_adjustment_factor" not in e1["row"], "누적 파생값은 사건이 아니다"
    # 미래 효력일(bootstrap 뒤)은 그날로 판정 — RECEIPT 표지 없음.
    assert "resolved_at" not in json.loads(by_id["split:E3"]["payload_json"])
    assert by_id["split:E3"]["instrument_id"] == "US-000000789"
    assert by_id["split:E1"]["availability_policy"] == "EXACT"
    assert by_id["dividend:D1"]["available_date"] == "2025-07-31"
    # 선언일이 받은 날보다 뒤 = 원천 오류: 받은 순간 + DEGRADED.
    d2 = by_id["dividend:D2"]
    assert d2["availability_policy"] == "EXACT" and d2["quality"] == "DEGRADED"
    assert report.unresolved_symbols == ["ZZZQ:UNKNOWN"]
    assert any("티커·효력일" in line for line in report.skipped)
    assert any((m, s) == ("US", "AAPL") and at < US_MASTER_FROM for m, s, at in resolver)


# ── 백필 job · 원장 ──────────────────────────────────────────────────────────


def test_ledger_reserves_before_the_call_and_rolls_over_by_utc_day(tmp_path) -> None:
    now = [RUN]
    ledger = BackfillLedger(tmp_path / "l.json", source="dart_ds005", daily_cap=2, now_ns=lambda: now[0])
    budget = LedgerBudget(ledger, run_limit=10)
    assert budget.take() and budget.take() and not budget.take() and budget.daily_exhausted
    again = BackfillLedger(tmp_path / "l.json", source="dart_ds005", daily_cap=2, now_ns=lambda: now[0])
    assert again.used_today() == 2, "예약은 파일에 먼저 남는다"
    now[0] += 86_400 * 10**9
    assert LedgerBudget(again, run_limit=10).take()
    with pytest.raises(LedgerError, match="다른 원천"):
        BackfillLedger(tmp_path / "l.json", source="kis_ksd", daily_cap=2)


def run_backfill(tmp_path: Path, handler, *extra: str, now: int = RUN, environ=None, clock: Clock | None = None) -> int:
    clock = clock or Clock()
    return backfill.main(
        ["--lake-root", str(lake(tmp_path)), "--symbol-master", "m", *extra],
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=environ if environ is not None else {"DART_API_KEY": DART_KEY, "POLYGON_API_KEY": MASSIVE_KEY, **KIS_ENV},
        now_ns=lambda: now,
        sleep=clock.sleep,
        monotonic=clock.monotonic,
    )


def ledger_doc(tmp_path: Path, source: str) -> dict:
    return json.loads((tmp_path / f"{source}.json").read_text(encoding="utf-8"))


def test_dart_backfill_walks_windows_resumes_and_stops_at_the_daily_cap(tmp_path, capsys) -> None:
    b_rows = {**B_WINDOW, "20240331": [listing("20240410000001", "주요사항보고서(감자결정)", "035720", "00258801")]}
    details = {**DETAILS, "crDecsn": [{"rcept_no": "20240410000001", "corp_code": "00258801", "bfcr_tisstk_ostk": "100", "atcr_tisstk_ostk": "10", "cr_mth": "무상", "crsc_nstklstprd": "2024년 05월 02일"}]}
    common = ("--source", "dart_ds005", "--from", "2024-01-01", "--to", "2024-06-28", "--ledger", str(tmp_path / "dart_ds005.json"), "--commit", "--no-gc")
    # 일 상한 4: 창 1(B 목록 · I 목록 · 무상증자 세부 = 3회) 끝, 창 2 는 B 목록 1회 뒤 상한 → 커밋 없이 멈춤(exit 0).
    handler = Dart(b_rows, I_WINDOW, details)
    assert run_backfill(tmp_path, handler, *common, "--daily-cap", "4") == 0
    doc = ledger_doc(tmp_path, "dart_ds005")
    assert doc["units"]["ds005:2024-01-01~2024-03-30"]["status"] == "DONE"
    assert doc["units"]["ds005:2024-03-31~2024-06-28"]["status"] == "FAILED"
    assert doc["calls_by_utc_day"] == {"2026-10-03": 4}
    out = capsys.readouterr().out
    assert "일 호출 상한에 닿아 멈춤" in out and DART_KEY not in out
    events = stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", "market=KR/source=dart_ds005/period=2024")
    assert sorted(r["source_event_kind"] for r in events["rows"]) == ["DART_I:주식분할결정", "DART_I:주식분할결정", "DS005:fricDecsn"]
    # 다음 날: DONE 창은 다시 부르지 않고 남은 창만.
    handler2 = Dart(b_rows, I_WINDOW, details)
    assert run_backfill(tmp_path, handler2, *common, "--daily-cap", "4", now=RUN + 86_400 * 10**9) == 0
    assert {p["bgn_de"] for e, p in handler2.calls if e == "list"} == {"20240331"}
    assert ledger_doc(tmp_path, "dart_ds005")["units"]["ds005:2024-03-31~2024-06-28"]["status"] == "DONE"
    events = stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", "market=KR/source=dart_ds005/period=2024")
    assert "DS005:crDecsn" in {r["source_event_kind"] for r in events["rows"]}
    # 모두 DONE = 호출 0.
    handler3 = Dart(b_rows, I_WINDOW, details)
    assert run_backfill(tmp_path, handler3, *common, now=RUN + 2 * 86_400 * 10**9) == 0
    assert handler3.calls == []


def test_dart_backfill_does_not_commit_a_window_with_a_failed_detail(tmp_path, capsys) -> None:
    class Broken(Dart):
        def __call__(self, request):
            if "fricDecsn" in request.url.path:
                return httpx.Response(500)
            return super().__call__(request)

    common = ("--source", "dart_ds005", "--from", "2024-01-01", "--to", "2024-03-30", "--ledger", str(tmp_path / "dart_ds005.json"), "--commit", "--no-gc", "--no-split-filings")
    assert run_backfill(tmp_path, Broken(B_WINDOW, {}, DETAILS), *common) == backfill.EXIT_PROVIDER
    assert ledger_doc(tmp_path, "dart_ds005")["units"]["ds005:2024-01-01~2024-03-30"]["status"] == "FAILED"
    assert stockcore.lake_current_generation(str(tmp_path / "lake" / "canonical"), "events", "market=KR/source=dart_ds005/period=2024") is None
    # --accept-partial: 세부 결손 사건(MISSING, DEGRADED)으로 남기고 DONE.
    assert run_backfill(tmp_path, Broken(B_WINDOW, {}, DETAILS), *common, "--accept-partial") == 0
    assert ledger_doc(tmp_path, "dart_ds005")["units"]["ds005:2024-01-01~2024-03-30"]["status"] == "DONE"


class Kis:
    """모의 KIS 예탁원: 액면교체 한 행, 나머지 빈 목록."""

    def __init__(self) -> None:
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tail = request.url.path.rsplit("/", 1)[-1]
        self.calls.append((tail, dict(request.url.params)))
        rows = []
        if tail == "rev-split" and request.url.params["F_DT"] == "20240402":
            rows = [{"sht_cd": "000660", "record_date": "20240515", "inter_bf_face_amt": "5000", "inter_af_face_amt": "500", "list_dt": "20240520", "td_stop_dt": "-"}]
        return httpx.Response(200, json={"rt_cd": "0", "output1": rows})


def test_ksd_backfill_asks_only_the_price_basis_schedules_per_window(tmp_path) -> None:
    handler = Kis()
    common = ("--source", "kis_ksd", "--from", "2024-01-01", "--to", "2024-06-30", "--ledger", str(tmp_path / "kis_ksd.json"), "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc")
    assert run_backfill(tmp_path, handler, *common) == 0
    assert {tail for tail, _p in handler.calls} == set(backfill.KSD_KINDS)
    windows = sorted({(p["F_DT"], p["T_DT"]) for _t, p in handler.calls})
    assert windows == [("20240101", "20240401"), ("20240402", "20240630")]
    events = stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", "market=KR/source=kis_ksd/period=2026")
    (row,) = events["rows"]
    assert row["instrument_id"] == "KR-000000003" and row["availability_policy"] == "EXACT"
    assert row["available_at_ns"] == RUN, "과거 일정도 알 수 있게 된 순간은 지금 받은 순간"
    session = ns(datetime(2026, 10, 2, 10, 0, tzinfo=KST))
    busy = Kis()
    assert run_backfill(tmp_path / "busy", busy, *common, now=session) == backfill.EXIT_PROVIDER
    assert busy.calls == []


class LoopingKis:
    """2026-10-03 실측 재현: 한 쪽(``PAGE`` 행)을 넘는 창이면 ``tr_cont=M`` 이고, 다음 쪽 요청(``tr_cont: N``)에도 **같은 1쪽**을
    되돌린다(쪽 루프 — 실 lake 계보의 2~50쪽 sha256 이 1쪽과 같았다). ``F_DT``~``T_DT`` = 기준일(``record_date``) 범위."""

    PAGE = 3

    def __init__(self, record_dates: list[str]) -> None:
        self.rows = [
            {"sht_cd": "000660", "record_date": d, "inter_bf_face_amt": "5000", "inter_af_face_amt": "500", "list_dt": "", "td_stop_dt": n}
            for n, d in enumerate(record_dates)
        ]  # fmt: skip
        self.calls: list[tuple[str, str, str, str]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tail = request.url.path.rsplit("/", 1)[-1]
        p = request.url.params
        self.calls.append((tail, p["F_DT"], p["T_DT"], request.headers.get("tr_cont", "")))
        rows = [r for r in self.rows if p["F_DT"] <= r["record_date"] <= p["T_DT"]] if tail == "rev-split" else []
        more = len(rows) > self.PAGE
        return httpx.Response(200, headers={"tr_cont": "M" if more else "D"}, json={"rt_cd": "0", "output1": rows[: self.PAGE]})


def test_ksd_backfill_splits_a_window_whose_continuation_loops(tmp_path, capsys) -> None:
    dates = ["20240105", "20240110", "20240115", "20240120", "20240301", "20240302", "20240303", "20240304", "20240320"]
    handler = LoopingKis(dates)
    common = ("--source", "kis_ksd", "--from", "2024-01-01", "--to", "2024-03-31", "--ledger", str(tmp_path / "kis_ksd.json"), "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc")  # fmt: skip
    assert run_backfill(tmp_path, handler, *common) == 0
    doc = ledger_doc(tmp_path, "kis_ksd")
    assert {u["status"] for u in doc["units"].values()} == {"DONE"}  # 50쪽 FAILED 가 아니다
    rev = [c for c in handler.calls if c[0] == "rev-split"]
    # 쪽 루프는 두 번째 쪽에서 바로 잡는다(같은 1쪽을 50번 부르지 않는다).
    assert max(sum(1 for c in rev if c[1:3] == w) for w in {c[1:3] for c in rev}) <= 2
    events = stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", "market=KR/source=kis_ksd/period=2026")
    got = sorted(json.loads(r["payload_json"])["row"]["record_date"] for r in events["rows"])
    assert got == sorted(dates)  # 창을 나눠 모든 기준일을 받았다
    found = [json.loads(p.read_text(encoding="utf-8")) for p in (tmp_path / "lake" / "jobs").glob("ca-backfill-*.json")]
    assert any("연속조회 루프" in line and "창을 둘로 나눠" in line for m in found for line in m["skipped"])


def test_ksd_one_day_that_still_overflows_is_a_failed_unit(tmp_path) -> None:
    handler = LoopingKis(["20240105"] * 2 + ["20240106"] * 2 + ["20240107"] * 5)  # 07일 하루가 한 쪽(3)을 넘는다
    handler.rows = [{**r, "sht_cd": "000660", "td_stop_dt": str(i)} for i, r in enumerate(handler.rows)]
    common = ("--source", "kis_ksd", "--from", "2024-01-01", "--to", "2024-01-31", "--ledger", str(tmp_path / "kis_ksd.json"), "--token-cache-dir", str(tmp_path / "state"), "--commit", "--no-gc")  # fmt: skip
    assert run_backfill(tmp_path, handler, *common) == backfill.EXIT_PROVIDER
    (unit,) = ledger_doc(tmp_path, "kis_ksd")["units"].values()
    assert unit["status"] == "FAILED"
    assert any("하루 창 20240107~20240107" in note for note in unit["notes"])


def test_massive_backfill_is_bounded_by_the_basic_history_and_commits_us_events(tmp_path, capsys) -> None:
    common = ("--source", "massive_ca", "--ledger", str(tmp_path / "massive_ca.json"), "--commit", "--no-gc")
    assert run_backfill(tmp_path, Massive({}), *common, "--from", "2022-01-01") == backfill.EXIT_USAGE
    assert "2년" in capsys.readouterr().err
    handler = Massive({"split": SPLITS, "dividend": DIVIDENDS})
    assert run_backfill(tmp_path, handler, *common, "--to", "2025-12-31", "--window-days", "400") == 0
    doc = ledger_doc(tmp_path, "massive_ca")
    assert sorted(doc["units"]) == ["dividend:2024-10-03~2025-11-06", "dividend:2025-11-07~2025-12-31", "split:2024-10-03~2025-12-31"]
    assert {u["status"] for u in doc["units"].values()} == {"DONE"}
    root = tmp_path / "lake" / "canonical"
    rows = [r for p in ("market=US/source=massive_ca/period=2025", "market=US/source=massive_ca/period=2026") if stockcore.lake_current_generation(str(root), "events", p) for r in stockcore.lake_read_rows(str(root), "events", p)["rows"]]
    assert {r["source_id"] for r in rows} == {"massive_ca"} and len(rows) >= 2
    # events → 원장: US commit job 이 Massive 분할을 SPLIT 행으로.
    assert commit_job.main(["--market", "US", "--lake-root", str(root), "--commit", "--no-gc"], now_ns=lambda: RUN) == 0
    ca = stockcore.lake_read_rows(str(root), "corporate_actions", "market=US/period=2025")["rows"]
    assert ("SPLIT", 4, 1) in {(r["action_kind"], r["ratio_num"], r["ratio_den"]) for r in ca}


def test_backfill_usage_errors(tmp_path, capsys) -> None:
    base = ("--ledger", str(tmp_path / "x.json"))
    assert run_backfill(tmp_path, Dart({}, {}, {}), "--source", "dart_ds005", *base) == backfill.EXIT_USAGE
    assert run_backfill(tmp_path, Dart({}, {}, {}), "--source", "dart_ds005", "--from", "2024-01-01", "--api-key-env", "OTHER", *base) == backfill.EXIT_USAGE
    assert run_backfill(tmp_path, Kis(), "--source", "kis_ksd", "--from", "2024-01-01", *base) == backfill.EXIT_USAGE
    assert backfill.plan_units("dart_ds005", date(2024, 1, 1), date(2024, 1, 5), 2) == [
        ("ds005:2024-01-01~2024-01-02", "ds005", date(2024, 1, 1), date(2024, 1, 2)),
        ("ds005:2024-01-03~2024-01-04", "ds005", date(2024, 1, 3), date(2024, 1, 4)),
        ("ds005:2024-01-05~2024-01-05", "ds005", date(2024, 1, 5), date(2024, 1, 5)),
    ]


def test_massive_row_whose_event_date_ticker_was_another_security_resolves_at_receipt(monkeypatch) -> None:
    """DAT-30: Massive stamps past rows with today's ticker (measured: BNY's 2024 dividends under BNY, the BK
    era). Once the ledger names an earlier holder at the event date, the receipt resolution wins."""

    def resolve(root, market, symbols, *, provider, at_ns, **_kw):
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": "US-000000999" if at_ns < US_MASTER_FROM else US_IDS[s]}
            if s in US_IDS
            else {"symbol": s, "status": "UNKNOWN", "instrument_id": None}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    source = massive.MassiveCorporateActionsProvider(
        massive_client(Massive({"split": SPLITS, "dividend": DIVIDENDS}), Clock()),
        symbol_master="m", start=date(2024, 10, 3), end=date(2026, 12, 31),
    )
    report = source.normalize_report(source.fetch(RawRequest("US", "2026-10-03")))
    by_id = {r["source_event_id"]: r for r in report.rows}
    e1 = by_id["split:E1"]
    assert e1["instrument_id"] != "US-000000999", "not the earlier holder"
    assert e1["quality"] == "DEGRADED" and json.loads(e1["payload_json"])["resolved_at"] == "RECEIPT"
    assert report.receipt_over_event >= 1
