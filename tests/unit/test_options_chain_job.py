"""K200 option chain daily (``options_chain.v1``, DESK-1018 §5.6) — the pure parts, no wheel and no network.

`stockbot_io.providers.kr.krx_option_chain`: the KRX option board → one row per monthly regular-session series (night
rows passed, weeklies counted, blanks and zeros reasoned, an unconfirmed field absent = FIELD_ABSENT + DEGRADED), the
row ids the Rust contract makes, the KST call ledger (KRX terms Art. 8④), the backfill cursor and the key-refusal
marker (Art. 11③). `scripts/ops/data_jobs/options_chain.py` over injected I/O: the budget stop resumes, a refusal
stops every later run, an unpublished newest session is exit 4, a dry run does not move the cursor.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import sys
from datetime import date, datetime, timedelta, timezone
from decimal import Decimal
from pathlib import Path

import pytest

_REPO = Path(__file__).resolve().parents[2]
for extra in (_REPO / "python", _REPO, _REPO / "scripts" / "ops" / "data_jobs"):
    if str(extra) not in sys.path:
        sys.path.insert(0, str(extra))

from stockbot_io.providers.base import RawPayload, payload_sha256  # noqa: E402
from stockbot_io.providers.kr import krx_option_chain as chain  # noqa: E402
from stockbot_io.providers.kr.krx_daily import KrxAnswerRefused  # noqa: E402

KST = timezone(timedelta(hours=9))
DAY = "2026-10-16"
#: 2026-10-17 08:20 KST.
MORNING = int(datetime(2026, 10, 17, 8, 20, tzinfo=KST).timestamp()) * 1_000_000_000


def opt_row(prod, side, name, *, close="12.35", iv="21.50", vol="1,520", oi="8,800", code="201WB747", day="20261016",
            prices=True):  # fmt: skip
    row = {"BAS_DD": day, "PROD_NM": prod, "RGHT_TP_NM": side, "ISU_NM": name, "ISU_CD": code,
           "IMP_VOLT": iv, "ACC_TRDVOL": vol, "ACC_OPNINT_QTY": oi}  # fmt: skip
    if prices:
        row.update(
            {"TDD_CLSPRC": close, "TDD_OPNPRC": close, "TDD_HGPRC": close, "TDD_LWPRC": close}
        )
    return row


def options_body(day: str = "20261016") -> dict:
    """KIS-free KRX shape: the field names of `krx_market_context.py`'s live call and the spec's price names."""
    monthly = "코스피200 옵션"
    return {
        "OutBlock_1": [
            opt_row(monthly, "CALL", "코스피200 C 202611   747.5 (정규)", day=day),
            opt_row(
                monthly,
                "PUT",
                "코스피200 P 202611   747.5 (정규)",
                close="-",
                iv="0",
                vol="0",
                day=day,
            ),
            opt_row(monthly, "CALL", "코스피200 C 202611   747.5 (야간)", vol="40", day=day),
            opt_row(monthly, "CALL", "코스피200 C 202612   760.0 (정규)", oi="", day=day),
            opt_row(
                "코스피200 위클리(목) 옵션", "CALL", "코스피위클리 C 2610W4 745.0 (정규)", day=day
            ),
            opt_row("미니코스피200 옵션", "PUT", "미니코스피200 P 202611 745.0 (정규)", day=day),
        ]
    }


def index_body(day: str = "20261016", name: str = "코스피 200") -> dict:
    return {"OutBlock_1": [
        {"BAS_DD": day, "IDX_NM": "코스피", "CLSPRC_IDX": "5,431.20"},
        {"BAS_DD": day, "IDX_NM": name, "CLSPRC_IDX": "745.21"},
    ]}  # fmt: skip


def payload(endpoint: str, body: dict, at: int = MORNING) -> RawPayload:
    return RawPayload(endpoint=f"{endpoint}:{DAY.replace('-', '')}", params={}, body=body,
                      sha256=payload_sha256(body), fetched_at_ns=at)  # fmt: skip


# ── parsing and rows ───────────────────────────────────────────────────────────


def test_monthly_regular_series_only_with_every_blank_reasoned():
    day = chain.parse_options(options_body(), DAY)
    assert [(s.expiry_month, s.right, s.strike_milli) for s in day.series] == [
        ("202611", "CALL", 747_500), ("202611", "PUT", 747_500), ("202612", "CALL", 760_000)
    ]  # fmt: skip
    assert day.night_rows == 1
    assert any("월물 밖 상품" in line and "위클리" in line for line in day.skipped)
    put = day.series[1]
    assert put.cells["close_raw"].reason == "SOURCE_BLANK"
    assert put.cells["iv_raw"].reason == "SOURCE_ZERO"  # a 0 IV is no value
    assert put.cells["volume"].value == 0  # a 0 volume is a value
    assert day.series[2].cells["open_interest"].reason == "SOURCE_BLANK"
    assert day.series[0].cells["open_interest"].value == 8_800  # thousands comma dropped
    assert day.census["TDD_CLSPRC"] == 3


def test_a_strike_from_1000_comes_with_a_thousands_comma():
    """2026-10-13: the K200 crossed 1,000 and KRX named the strikes ``1,000.0`` — the name rule refused them
    and the daily job stopped on that session every run since."""
    monthly = "코스피200 옵션"
    body = {"OutBlock_1": [
        opt_row(monthly, "CALL", "코스피200 C 202611 1,000.0 (정규)"),
        opt_row(monthly, "PUT", "코스피200 P 202611 1,347.5 (정규)"),
        opt_row(monthly, "CALL", "코스피200 C 202611 1,000.0 (야간)"),
        opt_row(monthly, "CALL", "코스피200 C 202611   997.5 (정규)"),
    ]}  # fmt: skip
    day = chain.parse_options(body, DAY)
    assert [(s.right, s.strike_milli) for s in day.series] == [
        ("CALL", 1_000_000), ("PUT", 1_347_500), ("CALL", 997_500)
    ]  # fmt: skip
    assert day.night_rows == 1
    assert chain.series_id("202611", "PUT", 1_347_500) == "K200-202611-P-1347.5"
    with pytest.raises(chain.ChainError):
        chain.parse_options({"OutBlock_1": [opt_row(monthly, "CALL", "코스피200 C 202611 1,00.0 (정규)")]}, DAY)


def test_rows_carry_the_rust_ids_one_scale_and_sorted_reasons():
    day = chain.parse_options(options_body(), DAY)
    underlying, names = chain.parse_k200_close(index_body(), DAY)
    assert underlying.value == Decimal("745.21") and "코스피 200" in names
    late = MORNING + 5_000_000_000
    rows = chain.chain_rows(day, underlying, [payload("drv/opt_bydd_trd", options_body()),
                                              payload("idx/kospi_dd_trd", index_body(), late)],
                            ingested_at_ns=late + 1)  # fmt: skip
    call = rows[0]
    assert call["instrument_id"] == "K200-202611-C-747.5"
    assert call["row_id"] == "krx_open_api:K200-202611-C-747.5:2026-10-16:D:r0"
    assert call["decimal_scale"] == 2
    assert (call["close_raw"], call["iv_raw"], call["underlying_raw"]) == (1_235, 2_150, 74_521)
    assert call["available_at_ns"] == late  # the later of the two answers
    reasons = call["null_reasons"].split(";")
    assert reasons == sorted(reasons)
    assert {r.split("=")[0] for r in reasons} == set(chain.NOT_IN_SOURCE)
    assert all(call[column] is None for column in chain.NOT_IN_SOURCE)
    assert call["quality"] == "HEALTHY"
    assert call["_rev"].count("krx_openapi:2026-10-16:") == 2
    put = rows[1]
    assert put["close_raw"] is None and "close_raw=SOURCE_BLANK" in put["null_reasons"]
    assert "iv_raw=SOURCE_ZERO" in put["null_reasons"]
    # every NULL value column has exactly one reason, nothing with a value has one
    for row in rows:
        stated = dict(pair.split("=") for pair in row["null_reasons"].split(";"))
        for column in chain.VALUE_COLUMNS:
            assert (row[column] is None) == (column in stated), (row["instrument_id"], column)


def test_unconfirmed_price_fields_absent_and_no_k200_row_are_degraded_not_invented():
    body = options_body()
    for row in body["OutBlock_1"]:
        for name in ("TDD_CLSPRC", "TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC"):
            row.pop(name)
    day = chain.parse_options(body, DAY)
    underlying, _ = chain.parse_k200_close(index_body(name="KOSPI 200"), DAY)
    assert underlying.reason == "UNDERLYING_ABSENT"
    rows = chain.chain_rows(
        day, underlying, [payload("drv/opt_bydd_trd", body)], ingested_at_ns=MORNING
    )
    assert rows[0]["close_raw"] is None
    assert "close_raw=FIELD_ABSENT" in rows[0]["null_reasons"]
    assert "underlying_raw=UNDERLYING_ABSENT" in rows[0]["null_reasons"]
    assert rows[0]["quality"] == "DEGRADED"
    lines = chain.census_lines(day, ["코스피", "KOSPI 200"])
    assert any("TDD_CLSPRC (unconfirmed)" in line and "0/3" in line for line in lines)
    assert any("없음(기초자산 칸 UNDERLYING_ABSENT)" in line for line in lines)


@pytest.mark.parametrize(
    ("mutate", "message"),
    [
        (lambda rows: rows[0].update(RGHT_TP_NM="PUT"), "맞지 않는다"),
        (lambda rows: rows.append(dict(rows[0])), "두 번"),
        (lambda rows: rows[0].update(ISU_NM="코스피200 C 202611"), "모양"),
        (lambda rows: rows[0].update(BAS_DD="20261015"), "요청일"),
        (lambda rows: rows[3].update(ISU_NM="코스피200 C 202612 760.0"), "섞임"),
    ],
)
def test_an_answer_that_breaks_the_rules_refuses_the_day(mutate, message):
    body = options_body()
    mutate(body["OutBlock_1"])
    with pytest.raises(chain.ChainError, match=message):
        chain.parse_options(body, DAY)


def test_an_empty_answer_is_a_day_without_rows_and_no_monthly_product_is_an_error():
    assert chain.parse_options({"OutBlock_1": []}, DAY).empty
    weekly_only = {
        "OutBlock_1": [
            opt_row("코스피200 위클리(목) 옵션", "CALL", "코스피위클리 C 2610W4 745.0 (정규)")
        ]
    }
    with pytest.raises(chain.ChainError, match="월물"):
        chain.parse_options(weekly_only, DAY)


def test_old_days_without_session_tails_read_as_regular():
    body = {
        "OutBlock_1": [
            opt_row("코스피200 옵션", "CALL", "코스피200 C 201002 230.0", day="20100104")
        ]
    }
    day = chain.parse_options(body, "2010-01-04")
    assert [(s.expiry_month, s.strike_milli) for s in day.series] == [("201002", 230_000)]


def test_strike_text_matches_the_rust_series_id():
    # stock_domain::canonical::option_strike_text unit test values
    assert chain.strike_text(745_000) == "745"
    assert chain.strike_text(747_500) == "747.5"
    assert chain.strike_text(1_250) == "1.25"
    assert chain.series_id("202611", "PUT", 747_500) == "K200-202611-P-747.5"


# ── ledger · cursor · marker ───────────────────────────────────────────────────


def test_the_ledger_counts_calls_per_kst_day_before_they_are_sent(tmp_path):
    clock = [int(datetime(2026, 10, 19, 23, 50, tzinfo=KST).timestamp()) * 1_000_000_000]
    path = tmp_path / "krx_calls.json"
    ledger = chain.KrxCallLedger(path, budget=2, now_ns=lambda: clock[0])
    ledger.reserve("drv/opt_bydd_trd")
    ledger.reserve("idx/kospi_dd_trd")
    with pytest.raises(chain.BudgetSpent):
        ledger.reserve("drv/opt_bydd_trd")
    saved = json.loads(path.read_text(encoding="utf-8"))
    assert saved["calls_by_kst_day"] == {"2026-10-19": 2}
    # 00:10 KST is a new KRX day (UTC is still the 19th's afternoon at 15:10)
    clock[0] += 20 * 60 * 1_000_000_000
    again = chain.KrxCallLedger(path, budget=2, now_ns=lambda: clock[0])
    assert again.used_today() == 0 and again.remaining() == 2
    with pytest.raises(ValueError, match="제8조"):
        chain.KrxCallLedger(path, budget=10_001)


def test_the_cursor_walks_newest_first_and_round_trips(tmp_path):
    days = [date(2026, 10, 14), date(2026, 10, 15), date(2026, 10, 16)]
    cursor = chain.BackfillCursor(first_session="2026-10-15", next_session="2026-10-16")
    assert cursor.pending(days) == [date(2026, 10, 16), date(2026, 10, 15)]
    cursor.save(tmp_path / "c.json", MORNING)
    loaded = chain.BackfillCursor.load(tmp_path / "c.json")
    assert (loaded.first_session, loaded.next_session) == ("2026-10-15", "2026-10-16")
    assert chain.BackfillCursor(first_session="2026-10-15", next_session=None).pending(days) == []


# ── the job over injected I/O ──────────────────────────────────────────────────


def _job():
    spec = importlib.util.spec_from_file_location(
        "data_job_options_chain", _REPO / "scripts" / "ops" / "data_jobs" / "options_chain.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


SESSIONS = [date(2026, 10, 13), date(2026, 10, 14), date(2026, 10, 15), date(2026, 10, 16)]


def _calendar(_market, start, end):
    return [(d, 0) for d in SESSIONS if start <= d <= end]


class Fake:
    def __init__(self, *, refuse=False, empty=()):
        self.calls: list[tuple[str, str]] = []
        self.commits: list[tuple[str, int]] = []
        self.refuse = refuse
        self.empty = set(empty)

    def fetch(self, endpoint, params):
        self.calls.append((endpoint, params["basDd"]))
        if self.refuse:
            raise KrxAnswerRefused(
                f"{endpoint}: OutBlock_1 부재 (인증키 오류)", http_status=200, detail="인증키 오류"
            )
        day = params["basDd"]
        body = (
            ({"OutBlock_1": []} if day in self.empty else options_body(day))
            if endpoint == chain.OPTIONS_ENDPOINT
            else index_body(day)
        )
        return RawPayload(endpoint=f"{endpoint}:{day}", params=params, body=body, sha256=payload_sha256(body),
                          fetched_at_ns=MORNING)  # fmt: skip

    def commit(self, partition, rows):
        self.commits.append((partition, len(rows)))
        return {"added": len(rows), "generation": len(self.commits), "notes": []}


def _args(tmp_path, **over):
    base = {
        "mode": "backfill",
        "state_dir": str(tmp_path / "state"),
        "catch_up": 5,
        "start": "2026-10-13",
        "end": "2026-10-16",
        "commit_days": 1,
        "pause_seconds": 0.0,
        "daily_budget": chain.DAILY_CALL_BUDGET,
        "dry_run": False,
    }
    base.update(over)
    return argparse.Namespace(**base)


def _run(job, args, fake, log_lines):
    return job.run(args, log_lines.append, fetch=fake.fetch, commit=fake.commit, held=lambda _iso: {},
                   partition_of=lambda iso: f"period={iso[:7]}", calendar=_calendar,
                   now_ns=lambda: MORNING + 86_400_000_000_000 * 3, sleep=lambda _s: None)  # fmt: skip


def test_the_budget_stop_saves_the_cursor_and_the_next_day_resumes(tmp_path):
    job = _job()
    fake, lines = Fake(), []
    code = _run(job, _args(tmp_path, daily_budget=5), fake, lines)
    assert code == job.EXIT_BUDGET
    assert [c[1] for c in fake.calls] == [
        "20261016",
        "20261016",
        "20261015",
        "20261015",
    ]  # newest first, whole days
    cursor = json.loads(
        (tmp_path / "state" / "options_chain" / "krx_backfill.json").read_text(encoding="utf-8")
    )
    assert cursor["next_session"] == "2026-10-14" and cursor["sessions_done"] == 2
    assert any("budget spent" in line for line in lines)
    # the next KST day: the ledger is fresh, the cursor resumes at 10-14 (--from/--to no longer read)
    later = Fake()
    code = job.run(_args(tmp_path, start="2026-10-16", end="2026-10-16"), [].append, fetch=later.fetch,
                   commit=later.commit, held=lambda _iso: {}, partition_of=lambda iso: f"period={iso[:7]}",
                   calendar=_calendar, now_ns=lambda: MORNING + 86_400_000_000_000 * 4, sleep=lambda _s: None)  # fmt: skip
    assert code == job.EXIT_OK
    assert [c[1] for c in later.calls][::2] == ["20261014", "20261013"]


def test_a_refusal_writes_the_marker_and_no_later_run_calls(tmp_path):
    job = _job()
    fake, lines = Fake(refuse=True), []
    assert _run(job, _args(tmp_path), fake, lines) == job.EXIT_KEY_REFUSED
    assert len(fake.calls) == 1  # never retried
    marker = tmp_path / "state" / "options_chain" / "krx_key_refused.json"
    assert json.loads(marker.read_text(encoding="utf-8"))["detail"] == "인증키 오류"
    again = Fake()
    assert _run(job, _args(tmp_path), again, []) == job.EXIT_KEY_REFUSED
    assert again.calls == []


def test_daily_skips_today_and_an_unpublished_newest_session_is_exit_4(tmp_path):
    job = _job()
    fake, lines = Fake(empty={"20261016"}), []
    # now = 2026-10-17 morning: the daily targets are the sessions before the 17th
    code = job.run(_args(tmp_path, mode="daily", catch_up=2), lines.append, fetch=fake.fetch, commit=fake.commit,
                   held=lambda _iso: {}, partition_of=lambda iso: f"period={iso[:7]}", calendar=_calendar,
                   now_ns=lambda: MORNING, sleep=lambda _s: None)  # fmt: skip
    assert code == job.EXIT_NOT_PUBLISHED
    # 10-15 = both calls, 10-16 = the option board only (empty → no index call)
    assert fake.calls == [("drv/opt_bydd_trd", "20261015"), ("idx/kospi_dd_trd", "20261015"),
                          ("drv/opt_bydd_trd", "20261016")]  # fmt: skip
    assert fake.commits == [("period=2026-10", 3)]


def test_a_dry_run_counts_its_calls_but_does_not_move_the_cursor(tmp_path):
    job = _job()
    fake, lines = Fake(), []
    assert _run(job, _args(tmp_path, dry_run=True), fake, lines) == job.EXIT_OK
    assert not (tmp_path / "state" / "options_chain" / "krx_backfill.json").exists()
    ledger = json.loads(
        (tmp_path / "state" / "options_chain" / "krx_calls.json").read_text(encoding="utf-8")
    )
    assert sum(ledger["calls_by_kst_day"].values()) == len(fake.calls) == 8
    assert any(
        "TDD_CLSPRC (unconfirmed)" in line for line in lines
    )  # the field census is logged once


def test_a_backfill_whose_sessions_are_all_held_finishes_without_a_call(tmp_path):
    job = _job()
    fake = Fake()
    code = job.run(
        _args(tmp_path),
        [].append,
        fetch=fake.fetch,
        commit=fake.commit,
        held=lambda _iso: {d.isoformat(): False for d in SESSIONS},
        partition_of=lambda iso: f"period={iso[:7]}",
        calendar=_calendar,
        now_ns=lambda: MORNING,
        sleep=lambda _s: None,
    )
    assert code == job.EXIT_OK and fake.calls == []
    cursor = json.loads(
        (tmp_path / "state" / "options_chain" / "krx_backfill.json").read_text(encoding="utf-8")
    )
    assert cursor["next_session"] is None


def test_a_blank_or_zero_k200_close_is_degraded_and_a_recent_degraded_session_is_asked_again():
    # G2-T4 1: '' / '-' / 0 for the K200 close leave underlying_raw NULL — DEGRADED, as an absent row.
    for close in ("", "-", "0"):
        body = {"OutBlock_1": [{"BAS_DD": "20261016", "IDX_NM": "코스피 200", "CLSPRC_IDX": close}]}
        underlying, _ = chain.parse_k200_close(body, DAY)
        assert underlying.value is None
        day = chain.parse_options(options_body(), DAY)
        rows = chain.chain_rows(day, underlying, [payload("drv/opt_bydd_trd", options_body())],
                                ingested_at_ns=MORNING + 1)  # fmt: skip
        assert {row["quality"] for row in rows} == {"DEGRADED"}, close
    job = _job()
    sessions = {d.isoformat() for d, _ in _calendar(chain.MARKET, date(2026, 10, 1), date(2026, 10, 18))}
    # Held healthy = not asked; held DEGRADED = asked again; not held = asked.
    newest = max(sessions)
    stored = {iso: False for iso in sessions}
    stored[newest] = True
    targets = job.daily_targets(_calendar, MORNING + 86_400_000_000_000 * 3, 5, lambda _iso: stored)
    assert [d.isoformat() for d in targets] == [newest]
