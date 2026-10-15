"""The zips of `tests/sec_13f_lake.rs` (8f, 2026-10-15), written once with the standard library:

* `01mar2026-31may2026_form13f.zip` — the former Python fixture (`sec_13f_*.tsv`, moved here from
  `tests/fixtures/`): a restatement (B), an addition (E), a late filer (F), a put line and another CUSIP.
* `qoq/01dec2025-28feb2026_form13f.zip`, `qoq/01mar2026-31may2026_form13f.zip` — the former Python
  `_qoq_corpus` split by filing window: the December quarter's reports (filed 2026-02-15) and the March
  quarter's (filed 2026-05-15); prior {1: 100, 2: 50, 3: 0, 4: 40}, current {1: 150, 2: 0, 3: 20, 5: 30}.
* `../sec_ftd/cnsfails202607a.zip` — one pipe-delimited member of three AAPL lines (one under an earlier
  CUSIP) and a trailer.

Run from this directory: `python gen_fixtures.py` (the zips are committed; the timestamps are fixed).
"""
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
STAMP = (2026, 10, 15, 0, 0, 0)


def write(path: Path, members: dict[str, bytes]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, data in members.items():
            info = zipfile.ZipInfo(name, date_time=STAMP)
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)


def tsv(header: list[str], rows: list[list[object]]) -> bytes:
    lines = ["\t".join(header)] + ["\t".join(str(v) for v in row) for row in rows]
    return ("\n".join(lines) + "\n").encode()


write(HERE / "01mar2026-31may2026_form13f.zip", {
    "SUBMISSION.tsv": (HERE / "sec_13f_submission.tsv").read_bytes(),
    "COVERPAGE.tsv": (HERE / "sec_13f_coverpage.tsv").read_bytes(),
    "INFOTABLE.tsv": (HERE / "sec_13f_infotable.tsv").read_bytes(),
})

for window, period, filed, positions in (
    ("01dec2025-28feb2026", "2025-12-31", "2026-02-15", {1: 100, 2: 50, 3: 0, 4: 40}),
    ("01mar2026-31may2026", "2026-03-31", "2026-05-15", {1: 150, 2: 0, 3: 20, 5: 30}),
):
    subs, covers, infos = [], [], []
    for cik, shares in positions.items():
        accession = f"{cik:010d}-{period.replace('-', '')}"
        subs.append([accession, filed, "13F-HR", cik, period])
        covers.append([accession, f"Manager {cik}", ""])
        if shares:
            infos.append([accession, "037833100", "APPLE INC", "COM", shares, "SH", "", shares * 200])
    write(HERE / "qoq" / f"{window}_form13f.zip", {
        "SUBMISSION.tsv": tsv(["ACCESSION_NUMBER", "FILING_DATE", "SUBMISSIONTYPE", "CIK", "PERIODOFREPORT"], subs),
        "COVERPAGE.tsv": tsv(["ACCESSION_NUMBER", "FILINGMANAGER_NAME", "AMENDMENTTYPE"], covers),
        "INFOTABLE.tsv": tsv(
            ["ACCESSION_NUMBER", "CUSIP", "NAMEOFISSUER", "TITLEOFCLASS", "SSHPRNAMT", "SSHPRNAMTTYPE", "PUTCALL", "VALUE"],
            infos,
        ),
    })

write(HERE.parent / "sec_ftd" / "cnsfails202607a.zip", {
    "cnsfails202607a.txt": (
        "SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE\n"
        "20260601|037999999|AAPL|10|APPLE INC OLD CLASS|190.00\n"
        "20260701|037833100|AAPL|1200|APPLE INC|210.50\n"
        "20260702|037833100|AAPL|900|APPLE INC|211.00\n"
        "20260702|594918104|MSFT|5|MICROSOFT CORP|400.00\n"
        "Trailer record count 4\n"
    ).encode("latin-1"),
})
print("ok")
