"""TXSE 확인 호출(`scripts/ops/probe_kis_txse.py`) — 오프라인(KIS = MockTransport, 기록해 둔 가짜 응답).

고정하는 계약:

* 종목 × 코드마다 현재가(``HHDFS00000300``)·기간별시세(``HHDFS76240000``) 두 번만, 그 밖의 호출 없음
* 출력 = 종목·코드·TR·HTTP·``rt_cd``·``msg_cd``·정한 칸만 — 키·토큰·자격 값이 한 글자도 없다
* 거절(``rt_cd`` ≠ 0)은 멈추지 않고 그 조합의 사실로 남는다
* 자격 파일은 지정 경로에서 이름만 읽고, 계좌 변수가 있으면 부르지 않는다 · 러너 창 안은 부르지 않는다
"""

from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, datetime
from pathlib import Path

import httpx

_REPO = Path(__file__).resolve().parents[2]
_SPEC = importlib.util.spec_from_file_location(
    "probe_kis_txse_under_test", _REPO / "scripts" / "ops" / "probe_kis_txse.py"
)
assert _SPEC is not None and _SPEC.loader is not None
probe = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = probe
_SPEC.loader.exec_module(probe)

FAKE_KEY = "dummy-key-for-test-7f3a"
FAKE_SECRET = "dummy-secret-for-test-91c2"
FAKE_TOKEN = "dummy-token-for-test-55e1"
QUOTE_ENV = {
    "KIS_QUOTE_APP_KEY": FAKE_KEY,
    "KIS_QUOTE_APP_SECRET": FAKE_SECRET,
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
}
#: 2026-10-08 03:00 UTC = 12:00 KST(KR 정규장 안) · 2026-10-10 03:00 UTC = 토요일(어느 창도 아님).
IN_KR_SESSION = int(datetime(2026, 10, 8, 3, 0, tzinfo=UTC).timestamp()) * 10**9
WEEKEND = int(datetime(2026, 10, 10, 3, 0, tzinfo=UTC).timestamp()) * 10**9


def recorded(request: httpx.Request) -> httpx.Response:
    """가짜 응답: ET 는 NYS 로만 답하고, 그 밖의 조합은 빈 현재가·빈 이력, SUN@NAS 는 거절."""
    path = request.url.path
    if path == "/oauth2/tokenP":
        return httpx.Response(200, json={"access_token": FAKE_TOKEN, "expires_in": 86_400})
    symbol, code = request.url.params["SYMB"], request.url.params["EXCD"]
    if symbol == "SUN" and code == "NAS":
        return httpx.Response(
            200, json={"rt_cd": "1", "msg_cd": "APBK1680", "msg1": "조회할 자료가 없습니다"}
        )
    if path == probe.PRICE[0]:
        if (symbol, code) == ("ET", "NYS"):
            output = {
                "rsym": "DNYSET",
                "zdiv": "4",
                "base": "17.2100",
                "last": "17.3400",
                "tvol": "8123456",
                "ordy": "매수가능",
            }
        else:
            output = {"rsym": "", "zdiv": "0", "base": "", "last": "", "tvol": "", "ordy": ""}
        return httpx.Response(
            200, json={"rt_cd": "0", "msg_cd": "MCA00000", "msg1": "정상처리", "output": output}
        )
    if path == probe.DAILY[0]:
        rows = (
            [
                {"xymd": "20261007", "clos": "17.3400", "tvol": "8123456", "open": "17.20"},
                {"xymd": "20261006", "clos": "17.2100", "tvol": "7011223", "open": "17.00"},
            ]
            if (symbol, code) == ("ET", "NYS")
            else []
        )
        return httpx.Response(
            200,
            json={
                "rt_cd": "0",
                "msg_cd": "MCA00000",
                "output1": {"rsym": "", "zdiv": "4", "nrec": str(len(rows))},
                "output2": rows,
            },
        )
    return httpx.Response(404, json={})


def run(argv, *, environ=None, now=WEEKEND):
    seen: list[httpx.Request] = []

    def spy(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return recorded(request)

    lines: list[str] = []
    code = probe.main(
        argv,
        client=httpx.Client(transport=httpx.MockTransport(spy)),
        environ=QUOTE_ENV if environ is None else environ,
        now_ns=lambda: now,
        sleep=lambda _s: None,
        out=lines.append,
    )
    return code, lines, seen


def test_every_symbol_and_code_is_asked_twice_and_only_the_named_fields_print(
    tmp_path: Path,
) -> None:
    out = tmp_path / "probe" / "txse.json"
    code, lines, seen = run(["--out", str(out)])
    assert code == probe.EXIT_OK
    calls = [r for r in seen if r.url.path != "/oauth2/tokenP"]
    assert len(calls) == len(probe.DEFAULT_SYMBOLS) * len(probe.DEFAULT_CODES) * 2
    assert {(r.url.path, r.headers["tr_id"]) for r in calls} == {probe.PRICE, probe.DAILY}
    assert all(r.method == "GET" for r in calls)
    assert {(r.url.params["SYMB"], r.url.params["EXCD"]) for r in calls} == {
        (s, c) for s in probe.DEFAULT_SYMBOLS for c in probe.DEFAULT_CODES
    }
    daily = [r for r in calls if r.url.path == probe.DAILY[0]]
    assert {(r.url.params["GUBN"], r.url.params["MODP"]) for r in daily} == {("0", "0")}

    text = "\n".join(lines) + out.read_text(encoding="utf-8")
    for secret in (FAKE_KEY, FAKE_SECRET, FAKE_TOKEN, "Bearer"):
        assert secret not in text
    assert (
        "ET    NYS  HHDFS00000300 HTTP 200 rt_cd=0 msg_cd=MCA00000 rsym='DNYSET' last='17.3400' tvol='8123456' base='17.2100'"
        in lines
    )
    assert (
        "ET    NYS  HHDFS76240000 HTTP 200 rt_cd=0 msg_cd=MCA00000 rows=2 xymd='20261007' clos='17.3400' tvol='8123456'"
        in lines
    )
    # Fields outside the list never print (ordy, zdiv, open).
    assert "ordy" not in text and "zdiv" not in text and "'17.20'" not in text
    # A refusal is that combination's fact, and the run goes on.
    refused = [line for line in lines if line.startswith("SUN   NAS ")]
    assert len(refused) == 2 and all(
        "msg_cd=APBK1680" in line and "rt_cd=1" in line for line in refused
    )
    assert "[summary] ET: 현재가 응답 코드 ['NYS'] · 최근 일자 ['NYS:20261007']" in lines
    assert "[summary] DDS: 현재가 응답 코드 없음 · 최근 일자 없음" in lines
    doc = json.loads(out.read_text(encoding="utf-8"))
    assert doc["schema"] == "probe_kis_txse.v1" and len(doc["rows"]) == 60


def test_credentials_come_from_the_named_file_only_and_an_account_variable_stops_it(
    tmp_path: Path,
) -> None:
    env_file = tmp_path / "quote.env"
    env_file.write_text(
        "\n".join(f"{k}={v}" for k, v in QUOTE_ENV.items())
        + "\nKIS_APP_KEY=dummy-trading-name-not-read\n",
        encoding="utf-8",
    )
    code, lines, seen = run(
        ["--env-file", str(env_file), "--symbols", "ET", "--codes", "NYS"], environ={}
    )
    assert code == probe.EXIT_OK and len([r for r in seen if r.url.path != "/oauth2/tokenP"]) == 2
    assert all("dummy-trading-name-not-read" not in line for line in lines)

    with_account = {**QUOTE_ENV, "KIS_QUOTE_ACCOUNT_NO": "dummy-account"}
    code, lines, seen = run(["--symbols", "ET", "--codes", "NYS"], environ=with_account)
    assert code == probe.EXIT_PROVIDER and seen == []
    assert "dummy-account" not in "\n".join(lines)


def test_inside_a_runner_window_it_does_not_call_without_the_flag() -> None:
    code, _, seen = run(["--symbols", "ET", "--codes", "NYS"], now=IN_KR_SESSION)
    assert code == probe.EXIT_USAGE and seen == []
    code, _, seen = run(
        ["--symbols", "ET", "--codes", "NYS", "--allow-market-hours"], now=IN_KR_SESSION
    )
    assert code == probe.EXIT_OK and len(seen) >= 2
