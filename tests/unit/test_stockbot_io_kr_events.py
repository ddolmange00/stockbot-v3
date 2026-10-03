"""DAT-24 — KR 이벤트 수집기: OpenDART DS005 주요사항보고서 · KIS 예탁원 일정 → lake `events.v1`.

전부 오프라인(`httpx.MockTransport`, symbol master 는 `stockcore.symbol_resolve` 를 바꿔 끼운다 — SEC 수집기 시험과
같은 방식). DS005 세부 칸·예탁원 행 칸의 이름은 실호출 전이라 모의 응답의 칸은 지어낸 것이다: 이 수집기는 그 칸을
해석하지 않고 원문 그대로 payload 에 싣는다. 보는 것: ① 보고서명 → DS005 종류 정확 대응(부분 문자열 함정) ② 날짜만
주는 원천 = NEXT_SESSION(자정 위장 금지) · 세부 결손은 DEGRADED 사건으로 남김 · 비상장·모르는 종류·판정 실패는 행 없음
③ 재수집 = 재관측, payload 가 바뀌면 다음 revision(supersedes), 세부가 다시 빠지면 유지 ④ 예탁원 연속조회(tr_cont)·
행 식별 = 원문 해시·종목코드 없는 행 ⑤ job — symbol master 없이 커밋 거부, 러너 창 거부, 키가 출력에 없음.
"""

from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import pytest

try:
    import stockcore
except ImportError as exc:  # pragma: no cover
    pytest.fail(f"stockcore 가 설치되어 있지 않다 ({exc})", pytrace=False)

from stockbot_io.jobs import ingest_kr_events as job
from stockbot_io.normalize.events import event_row, merge_events
from stockbot_io.providers.base import ProviderError, RawRequest
from stockbot_io.providers.kis import KisQuoteClient, QuoteCredentials
from stockbot_io.providers.kr import dart_major_reports as dart
from stockbot_io.providers.kr import kis_ksd_schedule as ksd
from stockbot_io.providers.kr.dart_client import DartClient

KST = timezone(timedelta(hours=9))
DART_KEY = "dart-secret-key-000"
KIS_ENV = {
    "KIS_QUOTE_APP_KEY": "PSfakeappkey000000000000000000000000",
    "KIS_QUOTE_APP_SECRET": "fakesecret" * 18,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
IDS = {"005930": "KR-000000001", "035720": "KR-000000002", "000660": "KR-000000003"}


def ns(moment: datetime) -> int:
    return int(moment.timestamp()) * 1_000_000_000


#: 2026-10-02(금) 19:30 KST — 장 마감 뒤, US 장 전.
RUN = ns(datetime(2026, 10, 2, 19, 30, tzinfo=KST))


@pytest.fixture(autouse=True)
def resolver(monkeypatch):
    seen: list[tuple[str, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns):
        assert root and market == "KR" and provider == "kis"
        seen.extend((symbol, at_ns) for symbol in symbols)
        return [
            {"symbol": s, "status": "RESOLVED", "instrument_id": IDS[s]}
            if s in IDS
            else {"symbol": s, "status": "UNKNOWN"}
            for s in symbols
        ]

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    return seen


# ── DS005 ─────────────────────────────────────────────────────────────────────


def test_report_names_map_exactly_to_the_36_types() -> None:
    assert len(dart.REPORT_TYPES) == 36 and len(dart.TYPE_BY_KEY) == 36
    assert dart.report_type("주요사항보고서(유상증자결정)") == ("piicDecsn", "유상증자결정", False)
    assert dart.report_type("주요사항보고서(무상증자결정)")[0] == "fricDecsn"
    # "유무상증자결정" 안에 "무상증자결정" 이 들어 있다 — 부분 문자열로 맞추면 틀린 종류가 된다.
    assert dart.report_type("주요사항보고서(유무상증자결정)")[0] == "pifricDecsn"
    assert dart.report_type("주요사항보고서(해외증권시장주권등상장)")[0] == "ovLst"
    assert dart.report_type("주요사항보고서(해외증권시장주권등상장폐지결정)")[0] == "ovDlstDecsn"
    assert (
        dart.report_type("주요사항보고서(자산양수도(기타), 풋백옵션)")[0] == "astInhtrfEtcPtbkOpt"
    )
    assert dart.report_type("주요사항보고서(주식교환·이전결정)")[0] == "stkExtrDecsn"
    assert dart.report_type("[기재정정]주요사항보고서(전환사채권발행결정)") == (
        "cvbdIsDecsn",
        "전환사채권발행결정",
        True,
    )
    assert dart.report_type("합병등종료보고서(합병)") is None
    assert dart.report_type("주요사항보고서(모르는종류)") is None


def listing(rcept: str, name: str, code: str, corp: str, cls: str = "Y") -> dict[str, str]:
    return {
        "corp_code": corp, "corp_name": "가상", "corp_cls": cls, "stock_code": code,
        "report_nm": name, "rcept_no": rcept, "flr_nm": "가상", "rcept_dt": rcept[:8], "rm": "",
    }  # fmt: skip


LISTING = [
    listing("20261002000101", "주요사항보고서(유상증자결정)", "005930", "00126380"),
    listing(
        "20261001000202", "[기재정정]주요사항보고서(전환사채권발행결정)", "035720", "00258801", "K"
    ),
    listing("20261002000303", "주요사항보고서(유상증자결정)", "", "01234567", "E"),
    listing("20261002000404", "합병등종료보고서(합병)", "000660", "00164779"),
    listing("20261002000505", "주요사항보고서(자기주식취득결정)", "999999", "07777777"),
]
PIIC_DETAIL = {
    "rcept_no": "20261002000101", "corp_code": "00126380", "corp_name": "가상", "corp_cls": "Y",
    "nstk_ostk_cnt": "1,000,000", "fv_ps": "100", "fdpp_op": "5,000,000,000", "ic_mthn": "제3자배정증자",
}  # fmt: skip


class Dart:
    """모의 OpenDART — 목록(주요사항보고) · 세부 API. 없는 세부 = status 013."""

    def __init__(self, listing_rows=None, details=None) -> None:
        self.listing_rows = LISTING if listing_rows is None else listing_rows
        self.details = {"piicDecsn": [PIIC_DETAIL]} if details is None else details
        self.calls: list[tuple[str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        params = dict(request.url.params)
        assert params.pop("crtfc_key") == DART_KEY
        endpoint = request.url.path.rsplit("/", 1)[-1].removesuffix(".json")
        self.calls.append((endpoint, params))
        if endpoint == "list":
            assert params["pblntf_ty"] == "B"
            return httpx.Response(
                200, json={"status": "000", "total_page": 1, "list": self.listing_rows}
            )
        rows = [r for r in self.details.get(endpoint, []) if r["corp_code"] == params["corp_code"]]
        if not rows:
            return httpx.Response(
                200, json={"status": "013", "message": "조회된 데이타가 없습니다."}
            )
        return httpx.Response(200, json={"status": "000", "list": rows})


def dart_report(handler: Dart, *, master: str | None = "master", days: int = 3):
    client = DartClient(
        DART_KEY, httpx.Client(transport=httpx.MockTransport(handler)), sleep=lambda _s: None,
        now_ns=lambda: RUN,
    )  # fmt: skip
    source = dart.DartMajorReportsProvider(
        client, symbol_master=master, days=days, now_ns=lambda: RUN
    )
    return source, source.normalize_report(source.fetch(RawRequest("KR", "2026-10-02")))


def test_ds005_events_keep_the_filing_even_without_detail_and_never_stamp_midnight(resolver):
    handler = Dart()
    _source, report = dart_report(handler)
    by_id = {row["source_event_id"]: row for row in report.rows}
    assert sorted(by_id) == ["20261001000202", "20261002000101"]
    piic = by_id["20261002000101"]
    assert piic["instrument_id"] == "KR-000000001" and piic["quality"] == "HEALTHY"
    assert (piic["event_kind"], piic["source_event_kind"]) == ("MAJOR_REPORT", "DS005:piicDecsn")
    assert piic["available_at_ns"] is None and piic["available_date"] == "2026-10-02"
    assert piic["availability_policy"] == "NEXT_SESSION" and piic["occurred_at_ns"] is None
    payload = json.loads(piic["payload_json"])
    assert payload["detail"] == [PIIC_DETAIL] and payload["detail_status"] == "PRESENT"
    assert payload["report"]["report_nm"] == "주요사항보고서(유상증자결정)"
    # 세부가 없는 정정 공시: 사건은 남고 DEGRADED · MISSING(0 이나 빈 세부로 메우지 않는다).
    cb = by_id["20261001000202"]
    assert cb["quality"] == "DEGRADED"
    assert json.loads(cb["payload_json"])["detail_status"] == "MISSING"
    assert json.loads(cb["payload_json"])["correction"] is True
    # 비상장 · 모르는 종류 · 판정 실패는 행이 아니라 사유.
    assert report.unlisted == 1
    assert report.unmapped_reports == {"합병등종료보고서(합병)": 1}
    assert report.unresolved_symbols == ["999999:UNKNOWN"]
    # 세부는 (회사, 종류)마다 한 번 — 비상장 회사도 세부는 묻지만(목록만으로는 상장 여부를 늦게 안다) 모르는 종류는 묻지 않는다.
    asked = sorted((e, p["corp_code"]) for e, p in handler.calls if e != "list")
    assert asked == [
        ("cvbdIsDecsn", "00258801"), ("piicDecsn", "00126380"), ("piicDecsn", "01234567"),
        ("tsstkAqDecsn", "07777777"),
    ]  # fmt: skip
    # 판정 시각 = 접수일 끝과 수신 중 이른 쪽(오늘 접수분은 수신 시각).
    assert ("005930", RUN) in resolver
    assert all(DART_KEY not in revision for revision in report.source_revisions)


def test_merge_appends_a_revision_and_holds_a_regression() -> None:
    def row(detail: list | None) -> dict[str, Any]:
        return event_row(
            source_id="dart_ds005", source_event_id="20261002000101", event_kind="MAJOR_REPORT",
            source_event_kind="DS005:piicDecsn", instrument_id="KR-000000001",
            payload={"detail": detail, "detail_status": "PRESENT" if detail else "MISSING"},
            ingested_at_ns=RUN, available_date="2026-10-02",
        )  # fmt: skip

    first = merge_events([], [row(None)])
    assert [r["event_id"] for r in first.added] == ["dart_ds005:20261002000101:MAJOR_REPORT:0"]
    same = merge_events(first.snapshot, [row(None)])
    assert same.added == [] and same.reobserved == 1
    filled = merge_events(first.snapshot, [row([{"x": "1"}])])
    [revised] = filled.added
    assert revised["revision"] == 1
    assert revised["supersedes"] == "dart_ds005:20261002000101:MAJOR_REPORT:0"
    assert revised["event_id"].endswith(":1") and len(filled.snapshot) == 2
    regressed = merge_events(filled.snapshot, [row(None)], regresses=dart.regresses)
    assert regressed.added == [] and regressed.held


def run_dart_job(tmp_path: Path, handler: Dart, *extra: str, now: int = RUN) -> int:
    argv = ["--provider", "dart_ds005", "--lake-root", str(tmp_path / "lake" / "canonical"), *extra]
    return job.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ={"DART_API_KEY": DART_KEY},
        now_ns=lambda: now,
        sleep=lambda _s: None,
    )


def read_events(tmp_path: Path, partition: str = "market=KR/period=2026") -> dict[str, Any]:
    return stockcore.lake_read_rows(str(tmp_path / "lake" / "canonical"), "events", partition)


def test_dart_job_commits_reobserves_and_revises(tmp_path, capsys) -> None:
    master = ("--symbol-master", str(tmp_path / "master"))
    assert run_dart_job(tmp_path, Dart(), *master, "--commit", "--no-gc") == job.EXIT_OK
    first = read_events(tmp_path)
    assert first["generation"] == 1 and len(first["rows"]) == 2
    # 같은 응답 = 재관측(새 generation 없음).
    assert run_dart_job(tmp_path, Dart(), *master, "--commit", "--no-gc") == job.EXIT_OK
    assert read_events(tmp_path)["generation"] == 1
    # 다음 실행에 정정 공시의 세부가 오면 다음 revision 이 덧붙는다(원 행은 그대로).
    filled = Dart(details={
        "piicDecsn": [PIIC_DETAIL],
        "cvbdIsDecsn": [{"rcept_no": "20261001000202", "corp_code": "00258801", "bd_fta": "10"}],
    })  # fmt: skip
    assert run_dart_job(tmp_path, filled, *master, "--commit", "--no-gc") == job.EXIT_OK
    after = read_events(tmp_path)
    assert after["generation"] == 2 and len(after["rows"]) == 3
    cb = sorted(
        (r["revision"], r["quality"])
        for r in after["rows"]
        if r["source_event_id"] == "20261001000202"
    )
    assert cb == [(0, "DEGRADED"), (1, "DEGRADED")]  # 정정 공시라 세부가 와도 DEGRADED
    # 세부가 다시 빠진 응답은 정정이 아니다 — 유지.
    assert run_dart_job(tmp_path, Dart(), *master, "--commit", "--no-gc") == job.EXIT_OK
    assert read_events(tmp_path)["generation"] == 2
    out = capsys.readouterr()
    assert DART_KEY not in out.out + out.err
    manifests = [
        json.loads(p.read_text(encoding="utf-8"))
        for p in (tmp_path / "lake" / "jobs").glob("*.json")
    ]
    assert all(DART_KEY not in json.dumps(m) for m in manifests)
    assert any("DS005 로 맞지 않은 보고서명" in line for m in manifests for line in m["skipped"])


def test_dart_job_needs_a_symbol_master_and_a_dart_key_name(tmp_path, capsys) -> None:
    assert run_dart_job(tmp_path, Dart(), "--commit") == job.EXIT_PROVIDER
    assert "symbol-master" in capsys.readouterr().err
    # dry-run 은 돌지만 판정할 수 없는 사건만 있으면 성공이 아니다(manifest 에 건수).
    assert run_dart_job(tmp_path, Dart()) == job.EXIT_PROVIDER
    manifest = json.loads(capsys.readouterr().out.strip().splitlines()[-1])
    assert "005930:NO_SYMBOL_MASTER" in manifest["unresolved_symbols"]
    assert not (tmp_path / "lake").exists()
    wrong = run_dart_job(tmp_path, Dart(), "--api-key-env", "KIS_QUOTE_APP_SECRET")
    assert wrong == job.EXIT_PROVIDER
    assert run_dart_job(tmp_path, Dart(listing_rows=[]), "--symbol-master", "m") == job.EXIT_OK


# ── 예탁원 일정 ───────────────────────────────────────────────────────────────


def ksd_row(code: str, record: str, amount: str) -> dict[str, str]:
    return {"record_date": record, "sht_cd": code, "isin_name": "가상", "per_sto_divi_amt": amount}


class Kis:
    """모의 KIS 예탁원정보 — 배당은 두 쪽(첫 쪽 응답 헤더 tr_cont=M), 나머지는 빈 목록, ``fail`` 종류는 거부."""

    def __init__(self, fail: tuple[str, ...] = ()) -> None:
        self.fail = fail
        self.calls: list[tuple[str, str, dict[str, str]]] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86_400})
        tr_id = request.headers["tr_id"]
        cont = request.headers.get("tr_cont", "")
        self.calls.append((tr_id, cont, dict(request.url.params)))
        tail = request.url.path.rsplit("/", 1)[-1]
        if tail in self.fail:
            return httpx.Response(200, json={"rt_cd": "1", "msg_cd": "EGW00999"})
        if tail == "dividend":
            if cont != "N":
                rows = [ksd_row("005930", "20261231", "361"), {"sht_cd": "", "record_date": "1"}]
                return httpx.Response(
                    200, headers={"tr_cont": "M"}, json={"rt_cd": "0", "output1": rows}
                )
            rows = [ksd_row("035720", "20261231", "61"), ksd_row("123456", "20261231", "5")]
            return httpx.Response(
                200, headers={"tr_cont": "D"}, json={"rt_cd": "0", "output1": rows}
            )
        return httpx.Response(200, json={"rt_cd": "0", "output1": []})


def ksd_client(handler: Kis) -> KisQuoteClient:
    return KisQuoteClient(
        QuoteCredentials.from_env(KIS_ENV),
        httpx.Client(transport=httpx.MockTransport(handler)),
        token_cache_dir=None,
        sleep=lambda _s: None,
    )


def test_ksd_schedules_follow_continuation_and_hash_identity() -> None:
    handler = Kis(fail=("purreq",))
    source = ksd.KsdScheduleProvider(ksd_client(handler), symbol_master="m", now_ns=lambda: RUN)
    report = source.normalize_report(source.fetch(RawRequest("KR", "2026-10-02")))
    dividend_calls = [(cont, p) for tr, cont, p in handler.calls if tr == "HHKDB669102C0"]
    assert [cont for cont, _p in dividend_calls] == ["", "N"]
    assert dividend_calls[0][1] == {
        "CTS": "", "F_DT": "20260925", "T_DT": "20261231", "SHT_CD": "", "GB1": "0", "HIGH_GB": "",
    }  # fmt: skip
    assert {row["instrument_id"] for row in report.rows} == {"KR-000000001", "KR-000000002"}
    row = report.rows[0]
    assert row["event_kind"] == "CORPORATE_SCHEDULE"
    assert row["source_event_kind"] == "HHKDB669102C0:dividend"
    assert (
        row["source_event_id"]
        == f"HHKDB669102C0:{ksd.row_digest(ksd_row('005930', '20261231', '361'))}"
    )
    assert (row["available_at_ns"], row["availability_policy"]) == (RUN, "EXACT")
    assert json.loads(row["payload_json"])["row"]["per_sto_divi_amt"] == "361"
    assert report.unresolved_symbols == ["123456:UNKNOWN"]
    assert any("종목코드 칸" in line for line in report.skipped)
    assert any("purreq: 호출 실패" in line for line in report.skipped)
    assert len({tr for tr, _c, _p in handler.calls}) == 12  # 12종 모두 물었다
    every = Kis(fail=tuple(tail for _tr, tail, _n, _e in ksd.SCHEDULES))
    with pytest.raises(ProviderError, match="모든 종류 실패"):
        ksd.KsdScheduleProvider(ksd_client(every), symbol_master="m").fetch(
            RawRequest("KR", "2026-10-02")
        )


def run_ksd_job(tmp_path: Path, handler: Kis, now: int, *extra: str) -> int:
    argv = [
        "--provider", "kis_ksd", "--lake-root", str(tmp_path / "lake" / "canonical"),
        "--token-cache-dir", str(tmp_path / "state"), "--symbol-master", "m", *extra,
    ]  # fmt: skip
    return job.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(handler)),
        environ=KIS_ENV,
        now_ns=lambda: now,
        sleep=lambda _s: None,
    )


def test_ksd_job_commits_exact_rows_and_refuses_runner_hours(tmp_path, capsys) -> None:
    handler = Kis()
    assert run_ksd_job(tmp_path, handler, RUN, "--only", "dividend", "--commit", "--no-gc") == 0
    rows = read_events(tmp_path)["rows"]
    assert len(rows) == 2 and {r["availability_policy"] for r in rows} == {"EXACT"}
    day = datetime.fromtimestamp(RUN / 1e9, UTC).date()
    assert day.year == 2026
    # 다음 날 같은 행 = 재관측(첫 수신 시각 유지).
    assert run_ksd_job(tmp_path, Kis(), RUN + 86_400 * 10**9, "--only", "dividend", "--commit") == 0
    again = read_events(tmp_path)
    assert again["generation"] == 1 and {r["available_at_ns"] for r in again["rows"]} == {RUN}
    session = ns(datetime(2026, 10, 2, 10, 0, tzinfo=KST))
    busy = Kis()
    assert run_ksd_job(tmp_path / "busy", busy, session, "--commit") == job.EXIT_PROVIDER
    assert busy.calls == [] and "러너와 같은 시세 키" in capsys.readouterr().err
    assert KIS_ENV["KIS_QUOTE_APP_SECRET"] not in capsys.readouterr().out
