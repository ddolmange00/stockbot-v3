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
from datetime import UTC, date, datetime, timedelta, timezone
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
#: 세부 매칭 시험의 가상 종목(100001~100006).
IDS.update({f"10000{n}": f"KR-00000010{n}" for n in range(1, 7)})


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


def read_events(tmp_path: Path, source: str = "dart_ds005") -> dict[str, Any]:
    partition = f"market=KR/source={source}/period=2026"  # DAT-24c 원천 계열 배치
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
    # 미판정 종목은 DART 법인구분·회사명과 함께 남는다(상폐·스팩 판정은 사람이).
    assert any('"999999": "Y 가상"' in line for m in manifests for line in m["skipped"])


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


# ── DS005 보고서명 정규화 표 · 세부 매칭(2026-10-03 30일 실행의 manifest·lake 에서 본 모양) ───────────────

#: OpenDART 개발가이드 DS005 목록의 API명(띄어쓰기 그대로, 2026-10-03 확인) → endpoint.
GUIDE_36 = {
    "자산양수도(기타), 풋백옵션": "astInhtrfEtcPtbkOpt", "부도발생": "dfOcr", "영업정지": "bsnSp",
    "회생절차 개시신청": "ctrcvsBgrq", "해산사유 발생": "dsRsOcr", "유상증자 결정": "piicDecsn",
    "무상증자 결정": "fricDecsn", "유무상증자 결정": "pifricDecsn", "감자 결정": "crDecsn",
    "채권은행 등의 관리절차 개시": "bnkMngtPcbg", "소송 등의 제기": "lwstLg",
    "해외 증권시장 주권등 상장 결정": "ovLstDecsn", "해외 증권시장 주권등 상장폐지 결정": "ovDlstDecsn",
    "해외 증권시장 주권등 상장": "ovLst", "해외 증권시장 주권등 상장폐지": "ovDlst",
    "전환사채권 발행결정": "cvbdIsDecsn", "신주인수권부사채권 발행결정": "bdwtIsDecsn",
    "교환사채권 발행결정": "exbdIsDecsn", "채권은행 등의 관리절차 중단": "bnkMngtPcsp",
    "상각형 조건부자본증권 발행결정": "wdCocobdIsDecsn", "자기주식 취득 결정": "tsstkAqDecsn",
    "자기주식 처분 결정": "tsstkDpDecsn", "자기주식취득 신탁계약 체결 결정": "tsstkAqTrctrCnsDecsn",
    "자기주식취득 신탁계약 해지 결정": "tsstkAqTrctrCcDecsn", "영업양수 결정": "bsnInhDecsn",
    "영업양도 결정": "bsnTrfDecsn", "유형자산 양수 결정": "tgastInhDecsn", "유형자산 양도 결정": "tgastTrfDecsn",
    "타법인 주식 및 출자증권 양수결정": "otcprStkInvscrInhDecsn",
    "타법인 주식 및 출자증권 양도결정": "otcprStkInvscrTrfDecsn",
    "주권 관련 사채권 양수 결정": "stkrtbdInhDecsn", "주권 관련 사채권 양도 결정": "stkrtbdTrfDecsn",
    "회사합병 결정": "cmpMgDecsn", "회사분할 결정": "cmpDvDecsn", "회사분할합병 결정": "cmpDvmgDecsn",
    "주식교환·이전 결정": "stkExtrDecsn",
}  # fmt: skip

#: 2026-10-03 실행 manifest 의 "DS005 로 맞지 않은 보고서명" 23종 전부(키 = 목록에서 표지를 뗀 이름) → 기대 분류.
#: endpoint = DS005 종류(감싸기 없는 맨 이름이라 못 맞췄던 것), "NONE" = 세부 API 없는 종류(NOT_AVAILABLE).
MANIFEST_UNMAPPED_2026_10_03 = {
    "감자결정": "crDecsn",
    "비유동자산처분결정": "NONE",
    "비유동자산취득결정": "NONE",
    "영업양도결정": "bsnTrfDecsn",
    "영업양수결정": "bsnInhDecsn",
    "유상증자결정": "piicDecsn",
    "주식교환ㆍ이전결정": "stkExtrDecsn",
    "주요사항보고서(자기신주인수권부사채만기전취득결정)": "NONE",
    "주요사항보고서(자기신주인수권부사채매도결정)": "NONE",
    "주요사항보고서(자기전환사채만기전취득결정)": "NONE",
    "주요사항보고서(자기전환사채매도결정)": "NONE",
    "주요사항보고서(자본으로인정되는채무증권발행결정)": "NONE",
    "주요사항보고서(전환사채매수선택권행사자지정)": "NONE",
    "주요사항보고서(제3자의전환사채매수선택권행사)": "NONE",
    "주요사항보고서(풋백옵션등계약체결결정)": "NONE",
    "증여결정": "NONE",
    "채무인수결정": "NONE",
    "타법인주식및출자증권취득결정": "NONE",
    "타인을위한담보제공결정": "NONE",
    "타인을위한채무보증결정": "NONE",
    "해산사유발생": "dsRsOcr",
    "회사분할결정": "cmpDvDecsn",
    "회사합병결정": "cmpMgDecsn",
}


def test_guide_36_names_map_with_or_without_the_wrapper_and_spacing() -> None:
    assert len(GUIDE_36) == 36 and set(GUIDE_36.values()) == set(dart.endpoints())
    for name, endpoint in GUIDE_36.items():
        for text in (
            f"주요사항보고서({name})", f"  [기재정정] 주요사항보고서 ({name}) ", name,
            f"[첨부정정]{name.replace(' ', '')}", f"주요사항보고서\uff08{name}\uff09",
        ):  # fmt: skip
            found = dart.classify_report(text)
            assert found is not None and found.endpoint == endpoint, text
            assert found.source_event_kind == f"DS005:{endpoint}"
    # 가운뎃점 변형(· U+00B7 · ㆍ U+318D · ‧ U+2027 · ・ U+30FB)과 띄어쓰기는 같은 종류.
    for dot in "·ㆍ‧・":
        assert dart.report_type(f"주요사항보고서(주식교환{dot}이전 결정)")[0] == "stkExtrDecsn"
    # 정확히 맞추기 — 부분 문자열·비슷한 뜻은 같은 종류가 아니다.
    assert dart.classify_report("유무상증자결정").endpoint == "pifricDecsn"
    assert dart.classify_report("타법인주식및출자증권취득결정").endpoint is None  # 취득 ≠ 양수
    assert dart.classify_report("합병등종료보고서(합병)") is None
    assert dart.classify_report("주요사항보고서(유상증자결정의 건)") is None


def test_every_unmapped_name_of_the_2026_10_03_run_is_classified() -> None:
    for name, expected in MANIFEST_UNMAPPED_2026_10_03.items():
        found = dart.classify_report(name)
        assert found is not None, name
        if expected == "NONE":
            assert found.endpoint is None and dart.report_type(name) is None, name
            assert found.source_event_kind == f"DART_B:{found.key}"
        else:
            assert found.endpoint == expected and found.wrapped is False, name
    # 표지: 여럿일 수 있고 첨부를 따로 안다. 정정 여부(payload correction)는 표지가 있으면 참.
    corrected = dart.classify_report("[기재정정][발행조건확정]주요사항보고서(유상증자결정)")
    assert corrected.correction and not corrected.attachment
    for tag in ("[첨부정정]", "[첨부추가]"):
        found = dart.classify_report(f"{tag}주요사항보고서(회사합병결정)")
        assert found.correction and found.attachment and found.endpoint == "cmpMgDecsn"
    assert dart.report_body(" [기재정정] 주요사항보고서(감자결정) ") == (
        "주요사항보고서(감자결정)",
        ["기재정정"],
    )


class Ds005ByFirstFiling(Dart):
    """세부 = 최초접수일(``_first``)로 거르고 결정의 최신 본문판 접수번호만 준다(개발가이드 bgn_de/end_de = 최초접수일)."""

    def __call__(self, request: httpx.Request) -> httpx.Response:
        endpoint = request.url.path.rsplit("/", 1)[-1].removesuffix(".json")
        if endpoint == "list":
            return super().__call__(request)
        params = dict(request.url.params)
        assert params.pop("crtfc_key") == DART_KEY
        self.calls.append((endpoint, params))
        rows = [
            {k: v for k, v in r.items() if k != "_first"}
            for r in self.details.get(endpoint, [])
            if r["corp_code"] == params["corp_code"]
            and params["bgn_de"] <= r["_first"] <= params["end_de"]
        ]
        if not rows:
            return httpx.Response(
                200, json={"status": "013", "message": "조회된 데이타가 없습니다."}
            )
        return httpx.Response(200, json={"status": "000", "list": rows})


def filed(rcept: str, name: str, corp: str, code: str, rm: str = "", cls: str = "K") -> dict:
    return {**listing(rcept, name, code, corp, cls), "rm": rm}


CHAINS = [
    # A: 창 안 원 보고서(이후 정정 있음 = rm 정) + 마지막 기재정정 — 세부는 마지막 판 하나.
    filed("20260904000072", "주요사항보고서(유상증자결정)", "0000000A", "100001", rm="정"),
    filed("20260929000138", "[기재정정]주요사항보고서(유상증자결정)", "0000000A", "100001"),
    # B: 원 보고서가 창(09-03~) 밖(08-01) — 정정판만 목록에 있다.
    filed("20260921000184", "[기재정정]주요사항보고서(유상증자결정)", "0000000B", "100002"),
    # C: 첨부정정은 본문판(원 보고서)에 세부가 남는다.
    filed("20260904000355", "주요사항보고서(회사합병결정)", "0000000C", "100003", rm="정"),
    filed("20260909000530", "[첨부정정]주요사항보고서(회사합병결정)", "0000000C", "100003"),
    # D: 첨부정정만 — 이을 본문판이 목록에 없어 세부를 부르지 않는다.
    filed("20260908000361", "[첨부정정]주요사항보고서(회사합병결정)", "0000000D", "100004"),
    # E: DS005 세부 API 없는 종류.
    filed("20260910000001", "주요사항보고서(자기전환사채만기전취득결정)", "0000000E", "100005"),
    # F: 감싸기 없는 이름, 세부 없음.
    filed("20260911000002", "유상증자결정", "0000000F", "100006"),
    # G: 마스터에 없는 종목(법인구분 E).
    filed("20260912000003", "주요사항보고서(감자결정)", "0000000G", "900100", cls="E"),
]
CHAIN_DETAILS = {
    "piicDecsn": [
        {"rcept_no": "20260929000138", "corp_code": "0000000A", "_first": "20260904", "nstk_ostk_cnt": "10"},
        {"rcept_no": "20260921000184", "corp_code": "0000000B", "_first": "20260801", "nstk_ostk_cnt": "20"},
    ],
    "cmpMgDecsn": [
        {"rcept_no": "20260904000355", "corp_code": "0000000C", "_first": "20260904", "mg_rt": "1:0.5"},
    ],
}  # fmt: skip


def test_detail_matching_follows_first_filing_date_and_latest_body_version() -> None:
    handler = Ds005ByFirstFiling(listing_rows=CHAINS, details=CHAIN_DETAILS)
    _source, report = dart_report(handler, days=30)
    status = {
        r["source_event_id"]: json.loads(r["payload_json"])["detail_status"] for r in report.rows
    }
    assert status == {
        "20260904000072": "SUPERSEDED", "20260929000138": "PRESENT",
        "20260921000184": "PRESENT",
        "20260904000355": "PRESENT", "20260909000530": "ATTACHMENT_ONLY",
        "20260908000361": "ATTACHMENT_ONLY",
        "20260910000001": "NOT_AVAILABLE",
        "20260911000002": "MISSING",
    }  # fmt: skip
    by_id = {r["source_event_id"]: r for r in report.rows}
    # 나중 판의 세부를 앞 판에 붙이지 않는다(미래 정보) · 세부 없거나 정정판이면 DEGRADED.
    assert json.loads(by_id["20260904000072"]["payload_json"])["detail"] is None
    assert [r["source_event_id"] for r in report.rows if r["quality"] == "HEALTHY"] == [
        "20260904000355"
    ]
    none = by_id["20260910000001"]
    assert none["source_event_kind"] == "DART_B:자기전환사채만기전취득결정"
    assert json.loads(none["payload_json"])["type"] is None
    assert report.detail_statuses == {
        "ATTACHMENT_ONLY": 2, "MISSING": 1, "NOT_AVAILABLE": 1, "PRESENT": 3, "SUPERSEDED": 1
    }  # fmt: skip
    assert report.missing_detail == 1 and report.unmapped_reports == {}
    assert report.no_detail_reports == {"자기전환사채만기전취득결정": 1}
    assert report.unresolved_symbols == ["900100:UNKNOWN"]
    assert report.unresolved_listing == {"900100": "E 가상"}
    # 세부 호출: (회사, 종류)마다 한 번, end_de = 요청일, 정정판이 있으면 시작을 앞당긴다 · 첨부정정만(D)·세부 API
    # 없는 종류(E)는 부르지 않는다.
    details = [(e, p) for e, p in handler.calls if e != "list"]
    lookback = (datetime(2026, 9, 3) - timedelta(days=dart.CORRECTION_LOOKBACK_DAYS)).strftime(
        "%Y%m%d"
    )
    assert len(details) == 5
    assert {(e, p["corp_code"]): (p["bgn_de"], p["end_de"]) for e, p in details} == {
        ("piicDecsn", "0000000A"): (lookback, "20261002"),
        ("piicDecsn", "0000000B"): (lookback, "20261002"),
        ("cmpMgDecsn", "0000000C"): ("20260903", "20261002"),
        ("piicDecsn", "0000000F"): ("20260903", "20261002"),
        ("crDecsn", "0000000G"): ("20260903", "20261002"),
    }  # fmt: skip


def test_a_detail_less_answer_never_overwrites_a_present_detail() -> None:
    def row(status: str) -> dict[str, Any]:
        return {"payload_json": json.dumps({"detail_status": status})}

    for status in ("MISSING", "SUPERSEDED", "ATTACHMENT_ONLY"):
        assert dart.regresses(row("PRESENT"), row(status))
        assert not dart.regresses(row(status), row("PRESENT"))
    assert not dart.regresses(row("MISSING"), row("SUPERSEDED"))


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


#: 예탁원 유상증자 응답 행 — 2026-10-04 실 lake `events/market=KR/source=kis_ksd` 의 payload 그대로의 칸(값만 시험용).
def ksd_paidin_row(code: str, record: str, right: str) -> dict[str, str]:
    return {
        "disc_rate": "0.00", "fix_price": "4210", "fix_rate": "60.41", "isin_name": "가상",
        "issue_stk_qty": "6000000", "list_date": "", "record_date": record, "right_dt": right,
        "sht_cd": code, "stk_kind": "01", "sub_term": "2012/12/14 ~ 2012/12/15",
        "sub_term_ft": "20121214", "tot_issue_stk_qty": "9988331",
    }  # fmt: skip


def test_ksd_rows_resolve_their_code_on_their_own_date(monkeypatch) -> None:
    """2026-10-04 실측: 수신 시각으로만 판정하면 과거 창에서 그 사이 상장폐지된 회사의 행이 전부 빠졌다(백필 4,709쌍 실패 중
    898쌍이 그 기간에는 판정된다). 행의 기준일(KST 하루 끝)에 판정하고, 상장 전 사건이면 수신 시각에 다시 판정한다."""
    delisted_at = ns(datetime(2014, 6, 30, tzinfo=KST))
    listed_at = ns(datetime(2020, 3, 2, tzinfo=KST))
    asked: list[tuple[str, int]] = []

    def resolve(root, market, symbols, *, provider, at_ns):
        asked.extend((symbol, at_ns) for symbol in symbols)
        out = []
        for s in symbols:
            if s == "900001" and at_ns < delisted_at:  # 2014-06 상장폐지
                out.append({"symbol": s, "status": "RESOLVED", "instrument_id": "KR-000004301"})
            elif s == "900002" and at_ns >= listed_at:  # 2020-03 상장, 상장 전 액면분할
                out.append({"symbol": s, "status": "RESOLVED", "instrument_id": "KR-000004302"})
            else:
                out.append({"symbol": s, "status": "UNKNOWN"})
        return out

    monkeypatch.setattr(stockcore, "symbol_resolve", resolve)
    rows = [
        ksd_paidin_row("900001", "20121130", "20121129"),
        ksd_paidin_row("900002", "20191115", "20191114"),
        ksd_paidin_row("900003", "20121130", "20121129"),
    ]
    body = {"rt_cd": "0", "output1": rows}
    raw = ksd.RawBatch(
        provider_id=ksd.PROVIDER_ID,
        version=ksd.PROVIDER_VERSION,
        request=RawRequest("KR", "2026-10-04"),
        payloads=(
            ksd.RawPayload(
                endpoint="HHKDB669100C0:paidin-capin:20121001~20121231:1",
                params={},
                body=body,
                sha256=ksd.payload_sha256(body),
                fetched_at_ns=RUN,
            ),
        ),
    )
    source = ksd.KsdScheduleProvider(ksd_client(Kis()), symbol_master="m", now_ns=lambda: RUN)
    report = source.normalize_report(raw)
    assert [row["instrument_id"] for row in report.rows] == ["KR-000004301", "KR-000004302"]
    record_end = ns(datetime(2012, 12, 1, tzinfo=KST)) - 1
    assert ("900001", record_end) in asked  # 기준일의 하루 끝에 판정
    assert ("900002", RUN) in asked  # 상장 전 사건은 수신 시각에 다시
    assert report.unresolved_symbols == ["900003:UNKNOWN"]
    # PIT 는 그대로 — 공개 시각 = 수신 순간.
    assert {row["available_at_ns"] for row in report.rows} == {RUN}
    # 미래 기준일(수신보다 늦은 날)은 수신 시각을 넘지 않는다.
    assert ksd.event_resolve_ns({"record_date": "20271231"}, RUN) == RUN
    assert ksd.event_resolve_ns({"list_dt": "2012/12/07"}, RUN) == (
        ns(datetime(2012, 12, 8, tzinfo=KST)) - 1
    )
    assert ksd.event_resolve_ns({"record_date": ""}, RUN) is None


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
    rows = read_events(tmp_path, "kis_ksd")["rows"]
    assert len(rows) == 2 and {r["availability_policy"] for r in rows} == {"EXACT"}
    day = datetime.fromtimestamp(RUN / 1e9, UTC).date()
    assert day.year == 2026
    # 다음 날 같은 행 = 재관측(첫 수신 시각 유지).
    assert run_ksd_job(tmp_path, Kis(), RUN + 86_400 * 10**9, "--only", "dividend", "--commit") == 0
    again = read_events(tmp_path, "kis_ksd")
    assert again["generation"] == 1 and {r["available_at_ns"] for r in again["rows"]} == {RUN}
    session = ns(datetime(2026, 10, 2, 10, 0, tzinfo=KST))
    busy = Kis()
    assert run_ksd_job(tmp_path / "busy", busy, session, "--commit") == job.EXIT_PROVIDER
    assert busy.calls == [] and "러너와 같은 시세 키" in capsys.readouterr().err
    assert KIS_ENV["KIS_QUOTE_APP_SECRET"] not in capsys.readouterr().out


class KisBusyDay(Kis):
    """배당 하루 창이 한 쪽을 넘는다(연속조회가 첫 쪽을 그대로 돌려준다 — 2026-10-03 실측): 배당구분 GB1=0 · ``loop`` 에 든
    GB1 은 같은 쪽을 되풀이하고, 나머지 GB1 은 한 쪽으로 끝난다."""

    def __init__(self, loop: tuple[str, ...]) -> None:
        super().__init__()
        self.loop = loop

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path.rsplit("/", 1)[-1] != "dividend":
            return super().__call__(request)
        self.calls.append(
            ("HHKDB669102C0", request.headers.get("tr_cont", ""), dict(request.url.params))
        )
        gb1 = request.url.params["GB1"]
        rows = [ksd_row("005930", "20260930", "361"), ksd_row("035720", "20260930", "0")]
        more = gb1 == "0" or gb1 in self.loop
        return httpx.Response(
            200, headers={"tr_cont": "M" if more else "D"}, json={"rt_cd": "0", "output1": rows}
        )


def test_ksd_dividends_go_first_split_a_busy_day_by_gb1_and_mark_what_stays_truncated() -> None:
    """2026-10-07 실행: 07-31·08-31·09-30 배당이 한 쪽(100행)에서 잘렸고 관측 전용 주주총회 일정이 호출 400 을 다 썼다. 배당은
    먼저 · 따로 둔 상한으로, 넘치는 하루는 배당구분으로 한 번 더 나누고, 그래도 넘치면 그 날을 잘림으로 남긴다(리드 승인)."""
    handler = KisBusyDay(loop=("2",))
    source = ksd.KsdScheduleProvider(
        ksd_client(handler), symbol_master="m", back_days=0, ahead_days=0, now_ns=lambda: RUN
    )
    report = source.normalize_report(source.fetch(RawRequest("KR", "2026-09-30")))
    assert handler.calls[0][0] == "HHKDB669102C0", "배당 먼저"
    asked = {p["GB1"] for tr, _c, p in handler.calls if tr == "HHKDB669102C0"}
    assert asked == {"0", "1", "2"}
    assert report.skipped[0] == (
        'truncated_windows: [{"kind": "dividend", "day": "2026-09-30", "rows_seen": 2}]'
    )
    assert "ksd-truncated:dividend:2026-09-30" in report.source_revisions
    assert any("GB1 나눔 1=완결 · 2=잘림" in line for line in report.skipped)
    assert source.dividend_budget.limit == ksd.DIVIDEND_MAX_CALLS
    # 두 배당구분이 다 한 쪽에 들면 그 날은 완결 — 잘림 표지 없음.
    whole = KisBusyDay(loop=())
    done = ksd.KsdScheduleProvider(
        ksd_client(whole), symbol_master="m", back_days=0, ahead_days=0, now_ns=lambda: RUN
    )
    clean = done.normalize_report(done.fetch(RawRequest("KR", "2026-09-30")))
    assert not any(r.startswith("ksd-truncated:") for r in clean.source_revisions)
    assert not any(line.startswith("truncated_windows") for line in clean.skipped)


class KisDenseMeetings(Kis):
    """주주총회 일정: 이틀 이상 창은 한 쪽을 넘고(연속조회가 첫 쪽을 되돌린다), 하루 창은 한 쪽에 든다. ``days`` = 끝까지
    받은(한 쪽으로 끝난) 하루 창."""

    def __init__(self) -> None:
        super().__init__()
        self.days: list[str] = []

    def __call__(self, request: httpx.Request) -> httpx.Response:
        if request.url.path.rsplit("/", 1)[-1] != "sharehld-meet":
            return super().__call__(request)
        params = dict(request.url.params)
        self.calls.append(("HHKDB669111C0", request.headers.get("tr_cont", ""), params))
        single = params["F_DT"] == params["T_DT"]
        if single:
            self.days.append(params["F_DT"])
        rows = [ksd_row("005930", params["F_DT"], "0")]
        return httpx.Response(
            200,
            headers={"tr_cont": "D" if single else "M"},
            json={"rt_cd": "0", "output1": rows},
        )


def test_ksd_meetings_spend_their_own_budget_mark_what_they_missed_and_resume_there() -> None:
    """2026-10-08 실행: 주주총회 일정이 일반 400 을 다 썼고 같은 순서로 걸어 10-21 이후를 매일 못 받았다 — 받지 못한 창은
    사유 문구뿐이라 완결로 읽혔다. 따로 둔 상한 · 받지 못한 창의 계보 표지 · 끊긴 자리부터 이어 받는 커서(리드 승인)."""
    request = RawRequest("KR", "2026-10-02")  # 창 10-02 ~ 10-05
    resume: dict = {}
    answered: set[str] = set()
    for run, (marked, cursor) in enumerate(
        [
            (
                {"2026-10-03~2026-10-03", "2026-10-04~2026-10-05"},
                {"sharehld-meet": date(2026, 10, 3)},
            ),
            (
                {"2026-10-04~2026-10-04", "2026-10-05~2026-10-05", "2026-10-02~2026-10-02"},
                {"sharehld-meet": date(2026, 10, 4)},
            ),
        ]
    ):
        handler = KisDenseMeetings()
        source = ksd.KsdScheduleProvider(
            ksd_client(handler),
            symbol_master="m",
            back_days=0,
            ahead_days=3,
            budget=ksd.CallBudget(5),
            now_ns=lambda: RUN,
            only=("bonus-issue", "sharehld-meet"),
            resume=resume,
        )
        report = source.normalize_report(source.fetch(request))
        # 주주총회는 따로 둔 상한을 쓰고 다른 종류는 일반 상한을 쓴다.
        assert source.own_budgets["sharehld-meet"].used == 5
        assert source.budget.used == 1
        markers = {
            r.removeprefix("ksd-unfetched:sharehld-meet:")
            for r in report.source_revisions
            if r.startswith("ksd-unfetched:")
        }
        assert markers == marked, run
        assert report.skipped[0].startswith("unfetched_windows: ")
        if run:
            assert "sharehld-meet: 커서 2026-10-03 부터 이어 받고 창 앞쪽은 뒤에" in report.skipped
            first = next(p for tr, _c, p in handler.calls if tr == "HHKDB669111C0")
            assert (first["F_DT"], first["T_DT"]) == ("20261003", "20261005")
        answered.update(handler.days)
        resume = source.next_resume()
        assert resume == cursor
    # 같은 순서였다면 둘째 실행도 10-02 만 받는다 — 커서로 10-03 을 받았고, 셋째 실행이 10-04 부터 남은 날을 받는다.
    assert answered == {"20261002", "20261003"}
    last = ksd.KsdScheduleProvider(
        ksd_client(KisDenseMeetings()),
        symbol_master="m",
        back_days=0,
        ahead_days=3,
        budget=ksd.CallBudget(5),
        now_ns=lambda: RUN,
        only=("sharehld-meet",),
        resume=resume,
    )
    last.fetch(request)
    assert last.next_resume() == {"sharehld-meet": date(2026, 10, 2)}  # 앞쪽 10-02~10-03 이 남았다
    # 창 밖 커서는 버리고 처음부터 — 사유를 남긴다.
    stale = ksd.KsdScheduleProvider(
        ksd_client(KisDenseMeetings()),
        symbol_master="m",
        back_days=0,
        ahead_days=0,
        now_ns=lambda: RUN,
        only=("sharehld-meet",),
        resume={"sharehld-meet": date(2026, 9, 1), "dividend": date(2026, 10, 2)},
    )
    stale_report = stale.normalize_report(stale.fetch(RawRequest("KR", "2026-10-02")))
    assert any("커서 2026-09-01 가 창 2026-10-02~2026-10-02 밖" in s for s in stale_report.skipped)
    # 다 받은 종류는 커서에서 빠지고, 묻지 않은 종류의 커서는 그대로 남는다.
    assert stale.next_resume() == {"dividend": date(2026, 10, 2)}
    assert not any(r.startswith("ksd-unfetched:") for r in stale_report.source_revisions)


def test_ksd_job_writes_the_cursor_only_after_a_commit(tmp_path, capsys) -> None:
    cursor = tmp_path / "state" / "kis_ksd" / "cursor.json"
    meetings = ("--only", "sharehld-meet", "--back-days", "0", "--ahead-days", "3")
    common = (*meetings, "--max-calls", "5", "--cursor", str(cursor), "--no-gc")
    # dry-run 은 커서를 쓰지 않는다.
    assert run_ksd_job(tmp_path, KisDenseMeetings(), RUN, *common, "--dry-run") == 0
    assert not cursor.exists()
    assert run_ksd_job(tmp_path, KisDenseMeetings(), RUN, *common, "--commit") == 0
    out = capsys.readouterr().out
    manifest = json.loads(Path(out.rsplit("manifest=", 1)[1].strip()).read_text(encoding="utf-8"))
    assert "ksd-unfetched:sharehld-meet:2026-10-04~2026-10-05" in manifest["source_revisions"]
    assert any(s.startswith("kis_ksd 호출 일반 0/5회 · ") for s in manifest["skipped"])
    assert json.loads(cursor.read_text(encoding="utf-8")) == {
        "schema": ksd.CURSOR_SCHEMA,
        "written_for": "2026-10-02",
        "resume_from": {"sharehld-meet": "2026-10-03"},
    }
    second = KisDenseMeetings()
    assert run_ksd_job(tmp_path, second, RUN, *common, "--commit") == 0
    assert second.calls[0][2]["F_DT"] == "20261003"  # 끊긴 자리부터
    assert json.loads(cursor.read_text(encoding="utf-8"))["resume_from"] == {
        "sharehld-meet": "2026-10-04"
    }
    # 읽히지 않는 커서는 조용히 처음부터 걷지 않고 멈춘다(호출 없음).
    cursor.write_text("{}", encoding="utf-8")
    broken = KisDenseMeetings()
    assert run_ksd_job(tmp_path, broken, RUN, *common, "--commit") == job.EXIT_PROVIDER
    assert broken.calls == [] and "kis_ksd_cursor.v1" in capsys.readouterr().err
    # 다른 원천은 커서를 받지 않는다.
    assert run_dart_job(tmp_path, Dart(), "--cursor", str(cursor)) == job.EXIT_PROVIDER
