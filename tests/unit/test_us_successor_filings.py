"""DAT-30 ⓓ successor-issuer evidence (scripts/research/us_successor_filings.py) against a mocked SEC."""

import csv
import json

import httpx
from scripts.research.us_successor_filings import main

HEADER = "ticker,old_id,new_id,old_ciks,new_ciks,old_end,new_start,verdict\n"


def submissions(forms: list[tuple[str, str, str]]) -> dict:
    return {
        "filings": {
            "recent": {
                "form": [f for f, _, _ in forms],
                "filingDate": [d for _, d, _ in forms],
                "accessionNumber": [a for _, _, a in forms],
            }
        }
    }


SEC = {
    "0002115436": submissions(
        [
            ("10-Q", "2026-08-10", "a3"),
            ("8-K12B", "2026-07-15", "a2"),
            ("8-K12B", "2024-01-02", "a1"),
        ]
    ),
    "0000034088": submissions([("10-K", "2026-02-20", "b1")]),
    "0000000002": submissions([("10-K", "2026-02-20", "c1")]),
}


def handler(request: httpx.Request) -> httpx.Response:
    assert "@" in request.headers["User-Agent"]
    cik = request.url.path.rsplit("CIK", 1)[1].removesuffix(".json")
    doc = SEC.get(cik)
    return (
        httpx.Response(404)
        if doc is None
        else httpx.Response(200, content=json.dumps(doc).encode())
    )


def test_a_successor_filing_near_the_hand_over_is_the_evidence(tmp_path):
    links = tmp_path / "links.csv"
    links.write_text(
        HEADER
        + "XOM,US-000012184,US-000006066,0000034088,0002115436,2026-07-02,2026-08-01,CANDIDATE_LINK\n"
        + "GOLD,US-000016950,US-000000592,0000000001,0000000002,2019-01-02,2019-02-01,CANDIDATE_LINK\n"
        + "OKE,US-000012077,US-000004088,0001039684,0001039684,2026-09-02,2026-10-01,LINK\n",
        encoding="utf-8",
    )
    ua = tmp_path / "ua.txt"
    ua.write_text("SEC_USER_AGENT=research someone@example.com\n", encoding="utf-8")
    out = tmp_path / "sec"
    client = httpx.Client(transport=httpx.MockTransport(handler))
    assert main(["--links", str(links), "--env-file", str(ua), "--out", str(out)], http=client) == 0
    rows = {
        r["ticker"]: r
        for r in csv.DictReader((tmp_path / "us_successor_filings.csv").open(encoding="utf-8"))
    }
    assert set(rows) == {"XOM", "GOLD"}, "only candidate rows"
    assert rows["XOM"]["successor_forms"] == "8-K12B" and rows["XOM"]["accessions"] == "a2", (
        "the 2024 one is out of range"
    )
    assert rows["GOLD"]["successor_forms"] == ""
    # Cached: a second run makes no request.
    dead = httpx.Client(
        transport=httpx.MockTransport(lambda r: (_ for _ in ()).throw(AssertionError("fetched")))
    )
    assert main(["--links", str(links), "--env-file", str(ua), "--out", str(out)], http=dead) == 0


def test_no_contact_user_agent_is_refused(tmp_path):
    links = tmp_path / "links.csv"
    links.write_text(HEADER, encoding="utf-8")
    ua = tmp_path / "ua.txt"
    ua.write_text("SEC_USER_AGENT=anonymous\n", encoding="utf-8")
    assert (
        main(
            ["--links", str(links), "--env-file", str(ua), "--out", str(tmp_path / "o")], environ={}
        )
        == 1
    )
    assert main(["--links", str(links), "--out", str(tmp_path / "o")], environ={}) == 1


def test_the_contact_ua_may_come_from_the_environment(tmp_path):
    links = tmp_path / "links.csv"
    links.write_text(
        HEADER
        + "XOM,US-000012184,US-000006066,0000034088,0002115436,2026-07-02,2026-08-01,CANDIDATE_LINK\n",
        encoding="utf-8",
    )
    client = httpx.Client(transport=httpx.MockTransport(handler))
    env = {"SEC_USER_AGENT": "research someone@example.com"}
    assert (
        main(["--links", str(links), "--out", str(tmp_path / "sec")], http=client, environ=env) == 0
    )
