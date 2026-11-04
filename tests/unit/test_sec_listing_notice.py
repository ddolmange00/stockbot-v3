"""8-K Item 3.01 readings (lead 6e 2026-10-14) — `providers/us/sec_listing_notice.py` on stored filings and the
poll's annotation (`poll_adverse_disclosures.read_listing_notices`).

The fixtures under `fixtures/sec_301/` are EDGAR primary 8-K documents read 2026-10-14 (the page as served,
rendered HTML), each a 3.01 found through EDGAR full-text search:

* `deficiency_jupiter` — https://www.sec.gov/Archives/edgar/data/1679628/000164117225000627/form8-k.htm (Nasdaq
  minimum bid price notice)
* `deficiency_applied_dna` — …/744452/000110465924079875/tm2419472d1_8k.htm (bid price notice)
* `tier_igm` — …/1496323/000095017025084924/igms-20250606.htm (MVLS deficiency; transfer to a lower tier to buy
  time — a deficiency, not a voluntary move)
* `transfer_walmart` — …/104169/000010416925000177/wmt-20251119.htm (NYSE → Nasdaq)
* `transfer_lumen` — …/18926/000094787126000891/ss6865668_8k.htm (NYSE → Nasdaq)
* `merger_faro` — …/917491/000119312525161621/d97014d8k.htm (cash merger closed, Form 25)
* `merger_tourmaline` — …/1827506/000110465925102971/tm2529486d1_8k.htm (cash merger; the 3.01 refers to Item 2.01)
* `holdco_blackrock` — …/1364742/000119312524229654/d856279d8k.htm (Old BlackRock withdrawn from the NYSE by Form 25
  in the holding-company merger: its shares converted one for one into New BlackRock's — a conversion)

The delistings the kernel tells apart (lead 08 2026-10-14): a deficiency notice and another delisting read as
`delisting` (block and exit); a merger paying cash as `corporate_action_cash_out` (block and freeze, never an exit — the
listing is withdrawn on the close and the broker pays, O-30 2026-11-04; until then `delisting_merger`'s exit); a
merger converting the shares into others as `corporate_action_unfollowed` (block and freeze, never an automatic exit).
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import pytest
from stockbot_io.jobs import poll_adverse_disclosures as job
from stockbot_io.providers.base import ProviderError
from stockbot_io.providers.us import sec_listing_notice as notice

FIXTURES = Path(__file__).parent / "fixtures" / "sec_301"


def doc(name: str) -> bytes:
    return (FIXTURES / f"{name}.htm").read_bytes()


@pytest.mark.parametrize(
    ("name", "expected"),
    [
        ("deficiency_jupiter", notice.DELISTING_DEFICIENCY),
        ("deficiency_applied_dna", notice.DELISTING_DEFICIENCY),
        ("tier_igm", notice.DELISTING_DEFICIENCY),
        ("transfer_walmart", notice.TRANSFER),
        ("transfer_lumen", notice.TRANSFER),
        ("merger_faro", notice.DELISTING_CASH_OUT),
        ("merger_tourmaline", notice.DELISTING_CASH_OUT),
        ("holdco_blackrock", notice.DELISTING_CONVERSION),
    ],
)
def test_a_stored_3_01_filing_reads_as_its_event(name: str, expected: str) -> None:
    cls, phrases = notice.classify_listing_notice(doc(name))
    assert cls == expected, (name, phrases)
    assert phrases, "the decisive phrases are stated"


def test_the_item_heading_and_a_reference_decide_nothing() -> None:
    # The Form 8-K heading names both a failure to satisfy and a transfer: its words are no reading.
    heading = b"<p>Item 3.01 Notice of Delisting or Failure to Satisfy a Continued Listing Rule or Standard; " \
              b"Transfer of Listing.</p><p>Item 9.01 Financial Statements and Exhibits.</p>"
    assert notice.classify_listing_notice(heading) == (notice.UNJUDGEABLE, [])
    # A successor issuer taking the listing over: the shares keep trading — recorded only.
    successor = (b"<p>Item 3.01 Notice of Delisting.</p><p>" + b"x " * 200
                 + b"New Holdco is the successor issuer to the Company pursuant to Rule 12g-3(a); its common "
                   b"stock trades on the NYSE under the same symbol. The NYSE will file a Form 25.</p>")
    assert notice.classify_listing_notice(successor)[0] == notice.TRANSFER


def test_a_reading_is_deterministic_and_a_failed_read_says_why() -> None:
    raw = doc("transfer_walmart")
    first = notice.reading(raw, "wmt-20251119.htm")
    assert first == notice.reading(raw, "wmt-20251119.htm")
    assert first["class"] == notice.TRANSFER
    assert first["document_sha256"] == hashlib.sha256(raw).hexdigest()
    failed = notice.reading(None, "x.htm", why="SEC HTTP 503")
    assert failed == {"class": notice.UNJUDGEABLE, "document": "x.htm", "why": "SEC HTTP 503"}


def row(accession: str, kind: str, document: str) -> dict:
    payload = json.dumps({"accessionNumber": accession, "primaryDocument": document}, sort_keys=True,
                         separators=(",", ":"))
    return {"source_event_id": accession, "source_event_kind": kind, "payload_json": payload,
            "payload_sha256": hashlib.sha256(payload.encode()).hexdigest()}


def test_the_poll_reads_each_3_01_once_and_never_downgrades_a_kept_reading(tmp_path: Path) -> None:
    rows = [row("0001-26-000001", "8-K:3.01,9.01", "notice.htm"), row("0001-26-000002", "8-K:2.02", "x.htm")]
    calls: list[tuple[int, str, str]] = []

    def fetch(cik: int, accession: str, name: str) -> bytes:
        calls.append((cik, accession, name))
        return doc("deficiency_jupiter")

    readings: dict = {}
    ledger = job.CallLedger(tmp_path / "ledger.json", 100)
    notes = job.read_listing_notices(rows, cik=1679628, fetch=fetch, ledger=ledger, readings=readings)
    assert notes == ["0001-26-000001: 3.01 DELISTING_DEFICIENCY"]
    assert calls == [(1679628, "0001-26-000001", "notice.htm")]
    payload = json.loads(rows[0]["payload_json"])
    assert payload["item_301"]["class"] == notice.DELISTING_DEFICIENCY
    assert payload["item_301"]["document"] == "notice.htm"
    assert rows[0]["payload_sha256"] == hashlib.sha256(rows[0]["payload_json"].encode()).hexdigest()
    assert "item_301" not in json.loads(rows[1]["payload_json"]), "another item is untouched"
    assert readings["0001-26-000001"]["class"] == notice.DELISTING_DEFICIENCY

    # The next poll: a failing read would downgrade it — the kept reading is reused, nothing fetched.
    again = [row("0001-26-000001", "8-K:3.01,9.01", "notice.htm")]

    def broken(cik: int, accession: str, name: str) -> bytes:
        raise ProviderError("SEC HTTP 503")

    job.read_listing_notices(again, cik=1679628, fetch=broken, ledger=ledger, readings=readings)
    assert again[0]["payload_json"] == rows[0]["payload_json"], "the same payload: a re-observation"

    # A first read that fails: unjudged with why, not kept — the next poll reads again.
    other = [row("0001-26-000003", "8-K/A:3.01", "late.htm")]
    job.read_listing_notices(other, cik=1, fetch=broken, ledger=ledger, readings=readings)
    item = json.loads(other[0]["payload_json"])["item_301"]
    assert item == {"class": notice.UNJUDGEABLE, "document": "late.htm", "why": "SEC HTTP 503"}
    assert "0001-26-000003" not in readings


def test_a_kept_reading_of_an_older_reader_is_read_again_within_the_budget(tmp_path: Path) -> None:
    # INSTALL-20261104b root cause A: a reading kept by accession was reused forever, so a fixed reader never
    # reached a filing read before it (LXP's 11-03 3.01 kept no figure). Readings carry their reader's version;
    # an older one is read again, a few a run, and a failed read keeps it.
    old = {k: v for k, v in notice.reading(doc("merger_faro"), "close.htm").items()
           if k not in ("cash_per_share", "reader")}
    readings: dict = {"0001-26-000009": dict(old), "0001-26-000010": dict(old)}
    ledger = job.CallLedger(tmp_path / "ledger.json", 100)
    calls: list[str] = []

    def fetch(cik: int, accession: str, name: str) -> bytes:
        calls.append(accession)
        return doc("merger_faro")

    rows = [row("0001-26-000009", "8-K:2.01,3.01,9.01", "close.htm"), row("0001-26-000010", "8-K:3.01", "close.htm")]
    budget = job.RereadBudget(1)
    job.read_listing_notices(rows, cik=1, fetch=fetch, ledger=ledger, readings=readings, reread=budget)
    assert calls == ["0001-26-000009"], "one a run"
    assert readings["0001-26-000009"]["cash_per_share"] == "44.00"
    assert readings["0001-26-000009"]["reader"] == notice.READER_VERSION
    item = json.loads(rows[0]["payload_json"])["item_301"]
    assert item["cash_per_share"] == "44.00" and "reader" not in item, "the payload carries no bookkeeping"
    assert readings["0001-26-000010"] == old, "the next run's"

    # The next run reads the other; a current reading is never read again.
    rows = [row("0001-26-000009", "8-K:2.01,3.01,9.01", "close.htm"), row("0001-26-000010", "8-K:3.01", "close.htm")]
    job.read_listing_notices(rows, cik=1, fetch=fetch, ledger=ledger, readings=readings, reread=job.RereadBudget(5))
    assert calls == ["0001-26-000009", "0001-26-000010"]

    # A failed re-read keeps the kept reading, and so does a run without a budget.
    def broken(cik: int, accession: str, name: str) -> bytes:
        raise ProviderError("SEC HTTP 503")

    kept = {"0001-26-000011": dict(old)}
    rows = [row("0001-26-000011", "8-K:3.01", "close.htm")]
    job.read_listing_notices(rows, cik=1, fetch=broken, ledger=ledger, readings=kept, reread=job.RereadBudget(0))
    assert kept["0001-26-000011"] == old
    assert json.loads(rows[0]["payload_json"])["item_301"] == old
    job.read_listing_notices(rows, cik=1, fetch=fetch, ledger=ledger, readings=kept)
    assert kept["0001-26-000011"] == old


def doc_of(*sentences: str) -> bytes:
    return ("<p>" + " ".join(sentences) + "</p>").encode()


AGREEMENT = "On July 20, 2026, the Company entered into an Agreement and Plan of Merger (the “Merger Agreement”)."


@pytest.mark.parametrize(
    ("label", "sentence", "expected"),
    [
        # LXP 2026-07-20 (a REIT's shares of beneficial interest).
        ("trust", "At the effective time, each common share of beneficial interest, par value $0.0001 per share, of the "
         "Company (the “ Company Common Shares ”) will be converted into the right to receive $61.20 in cash, without "
         "interest.", "61.20"),
        ("partnership", "Each common unit representing a limited partner interest in the Partnership will be converted "
         "into the right to receive $25.50 per common unit in cash.", "25.50"),
        ("ordinary", "Each ordinary share of the Company will be cancelled and converted into the right to receive an "
         "amount in cash equal to $12.75, without interest.", "12.75"),
        ("class a", "Each share of Class A common stock, par value $0.01 per share, of the Company will be converted "
         "into the right to receive $30.00 per share in cash.", "30.00"),
        ("tender", "Parent will commence a tender offer to acquire all of the outstanding shares of common stock of the "
         "Company at a price of $20.00 per share, net to the seller in cash.", "20.00"),
        # The registrant buys another company: the target's shares, not the company's.
        ("acquirer", "Each share of common stock of Target Inc. (“Target Common Stock”) will be converted into the right "
         "to receive $40.00 in cash.", None),
        # A stock deal: shares received, the par value no consideration.
        ("stock", "Each share of common stock of the Company will be converted into one share of common stock, $0.01 par "
         "value, of Parent.", None),
    ],
)
def test_a_cash_merger_is_read_from_the_sentence_stating_the_companys_common_equity(
    label: str, sentence: str, expected: str | None
) -> None:
    # INSTALL-20261104b root cause B: a phrase list of "the company's shares" missed a trust's (LXP); the sentence
    # stating what the company's common equity receives decides, whatever the equity is called.
    reading = notice.merger_agreement_reading(doc_of(AGREEMENT, sentence), "d.htm")
    if expected is None:
        assert reading["class"] == notice.NO_CASH_MERGER, (label, reading)
    else:
        assert (reading["class"], reading.get("cash_per_share")) == (notice.MERGER_CASH, expected), (label, reading)


def test_a_reading_quoting_the_filing_writes_the_lakes_canonical_payload(tmp_path: Path) -> None:
    # INSTALL-20261104b (11-04 20:00): a 1.01 reading's evidence quotes the filing's “ ” — the payload written
    # ASCII-escaped is not serde_json's serialization of itself, and the lake refused the whole commit.
    import stockcore

    raw = doc_of(AGREEMENT, "Each common share of beneficial interest of the Company (the “Company Common Shares”) "
                 "will be converted into the right to receive $61.20 in cash, without interest.")
    rows = [row("0001-26-000030", "8-K:1.01,9.01", "m.htm")]
    job.read_merger_agreements(rows, cik=1, fetch=lambda *_: raw, ledger=job.CallLedger(tmp_path / "l.json", 9),
                               readings={})
    encoded = rows[0]["payload_json"]
    assert "“" in json.loads(encoded)["item_101"]["evidence"][-1]
    assert encoded == stockcore.canonical_json(encoded)
    assert rows[0]["payload_sha256"] == hashlib.sha256(encoded.encode("utf-8")).hexdigest()


def test_the_common_shares_figure_is_read_beside_preferred_units_options_and_totals() -> None:
    # INSTALL-20261104b root cause C: a figure searched over the whole document met the preferred units' $50.00
    # beside the common $61.20 (LXP's 11-02 8-K) and stated none, or a total for the figure a share.
    raw = doc_of(
        "Each common share of beneficial interest of the Company was automatically cancelled and converted into the "
        "right to receive $61.20 in cash, without interest.",
        "Each Series C preferred unit was cancelled and converted into the right to receive $50.00 per unit plus "
        "accrued and unpaid dividends.",
        "Each Company stock option was converted into the right to receive $12.00 in cash.",
        "Parent paid aggregate consideration of approximately $3.4 billion.",
        "The termination fee payable by the Company will be an amount in cash equal to $54,122,768.",
    )
    assert notice.cash_per_share(raw) == "61.20"


def test_a_cash_out_states_the_cash_a_share_is_paid_and_never_a_par_value() -> None:
    # O-30 (2026-11-04, LXP: $61.20 a share in cash on the close): the consideration's own figure.
    assert notice.cash_per_share(doc("merger_faro")) == "44.00"
    assert notice.cash_per_share(doc("merger_tourmaline")) == "48.00"
    assert notice.reading(doc("merger_faro"), "d.htm")["cash_per_share"] == "44.00"
    # Par values and a conversion name no cash a share is paid.
    assert notice.cash_per_share(doc("transfer_walmart")) is None
    assert "cash_per_share" not in notice.reading(doc("holdco_blackrock"), "d.htm")
    two = b"<p>the right to receive $10.00 per share; or at a price of $11.00 per share in cash</p>"
    assert notice.cash_per_share(two) is None, "two figures state nothing"


def test_a_1_01_merger_agreement_reads_the_cash_a_share_of_the_company() -> None:
    # O-30c (2026-11-04, LXP's 07-20 agreement at $61.20 a share in cash): the company agreed to be acquired.
    faro = notice.merger_agreement_reading(doc("merger_faro"), "d.htm")
    assert (faro["class"], faro["cash_per_share"]) == (notice.MERGER_CASH, "44.00")
    tourmaline = notice.merger_agreement_reading(doc("merger_tourmaline"), "d.htm")
    assert (tourmaline["class"], tourmaline["cash_per_share"]) == (notice.MERGER_CASH, "48.00")
    # A conversion, a transfer, a credit agreement: no cash merger of the company.
    for name in ("holdco_blackrock", "transfer_walmart", "deficiency_jupiter"):
        assert notice.merger_agreement_reading(doc(name), "d.htm")["class"] == notice.NO_CASH_MERGER, name
    credit = b"<p>Item 1.01 Entry into a Material Definitive Agreement. The Company entered into a credit agreement.</p>"
    assert notice.merger_agreement_reading(credit, "c.htm")["class"] == notice.NO_CASH_MERGER
    assert notice.merger_agreement_reading(None, "x.htm", why="SEC HTTP 503") == {
        "class": notice.UNJUDGEABLE,
        "document": "x.htm",
        "why": "SEC HTTP 503",
    }


def test_the_poll_reads_each_1_01_once_beside_the_3_01_readings(tmp_path: Path) -> None:
    rows = [row("0001-26-000011", "8-K:1.01,9.01", "merger.htm"), row("0001-26-000012", "8-K:3.01", "n.htm")]
    calls: list[str] = []

    def fetch(cik: int, accession: str, name: str) -> bytes:
        calls.append(accession)
        return doc("merger_faro")

    readings: dict = {}
    ledger = job.CallLedger(tmp_path / "ledger.json", 100)
    notes = job.read_merger_agreements(rows, cik=1, fetch=fetch, ledger=ledger, readings=readings)
    assert notes == ["0001-26-000011: 1.01 MERGER_CASH"]
    assert calls == ["0001-26-000011"], "a 3.01 alone is not read here"
    payload = json.loads(rows[0]["payload_json"])
    assert payload["item_101"]["cash_per_share"] == "44.00"
    assert rows[0]["payload_sha256"] == hashlib.sha256(rows[0]["payload_json"].encode()).hexdigest()
    assert readings[job.MERGER_READING_PREFIX + "0001-26-000011"]["class"] == notice.MERGER_CASH
    # Kept: the next poll reuses it, nothing fetched.
    again = [row("0001-26-000011", "8-K:1.01,9.01", "merger.htm")]
    job.read_merger_agreements(again, cik=1, fetch=lambda *_: b"", ledger=ledger, readings=readings)
    assert again[0]["payload_json"] == rows[0]["payload_json"]


def test_a_2_01_reads_the_company_acquired_and_a_1_02_the_merger_agreement_ended() -> None:
    # O-30c (lead 11-04): only these end a pending cash merger — the company's own acquisition of another
    # business, or a credit facility ended "in connection with" the merger, end nothing.
    assert notice.acquisition_reading(doc("merger_faro"), "d.htm")["class"] == notice.ACQUIRED
    assert notice.acquisition_reading(doc("merger_tourmaline"), "d.htm")["class"] == notice.ACQUIRED
    own = b"<p>Item 2.01. The Company completed its acquisition of Target Inc., which became a wholly owned subsidiary of the Company.</p>"
    assert notice.acquisition_reading(own, "o.htm")["class"] == notice.NOT_ACQUIRED
    ended = (b"<p>Item 1.02 Termination of a Material Definitive Agreement. On November 1, 2026, the Company and Parent "
             b"terminated the Agreement and Plan of Merger, dated as of July 20, 2026, by and among the Company and Parent.</p>")
    reading = notice.termination_reading(ended, "t.htm")
    assert (reading["class"], reading["agreement_date"]) == (notice.MERGER_TERMINATED, "2026-07-20")
    credit = (b"<p>Item 1.02. In connection with the merger agreement, the Company terminated its credit agreement "
              b"dated as of March 1, 2024.</p>")
    assert notice.termination_reading(credit, "c.htm")["class"] == notice.OTHER_TERMINATION
    assert notice.termination_reading(doc("merger_faro"), "d.htm")["class"] == notice.OTHER_TERMINATION
    assert notice.merger_agreement_reading(doc("merger_faro"), "d.htm")["agreement_date"] == "2025-05-05"


def test_the_poll_reads_one_document_for_a_rows_1_01_1_02_2_01(tmp_path: Path) -> None:
    rows = [row("0001-26-000021", "8-K:1.01,2.01,3.01,9.01", "close.htm")]
    calls: list[str] = []

    def fetch(cik: int, accession: str, name: str) -> bytes:
        calls.append(accession)
        return doc("merger_faro")

    readings: dict = {}
    ledger = job.CallLedger(tmp_path / "ledger.json", 100)
    notes = job.read_merger_agreements(rows, cik=1, fetch=fetch, ledger=ledger, readings=readings)
    assert calls == ["0001-26-000021"], "one read for all of the row's items"
    assert notes == ["0001-26-000021: 1.01 MERGER_CASH", "0001-26-000021: 2.01 ACQUIRED"]
    payload = json.loads(rows[0]["payload_json"])
    assert payload["item_201"]["class"] == notice.ACQUIRED and payload["item_101"]["cash_per_share"] == "44.00"
    assert sorted(readings) == ["1.01:0001-26-000021", "2.01:0001-26-000021"]


CHAPTER_11 = (
    b"<p>Item 3.01. On November 2, 2026, following the Company's voluntary petitions under Chapter 11, "
    b"the New York Stock Exchange notified the Company that it will delist the common stock and file a "
    b"Form 25 with the Commission. The Bankruptcy Court approved the acquisition of substantially all "
    b"of the Company's assets by the buyer at a price of $25,000,000 in cash, without interest.</p>"
    b"<p>Item 9.01 Financial Statements and Exhibits.</p>"
)


def test_a_chapter_11_notice_naming_an_asset_sale_in_cash_reads_as_a_cash_out_the_kernel_still_exits() -> None:
    # O-30 safety audit (2026-11-04): the reading is wide — a delisting, a merger word and "in cash"
    # anywhere — so it alone never spares a holding the exit. The kernel freezes instead of exiting
    # only on a merger's close: Item 2.01 in the same 8-K and a cash figure a share read here
    # (`stock_strategy::disclosure` `parse_8k`; `runner_inputs` `an_8k_3_01_title_carries_…`).
    assert notice.classify_listing_notice(CHAPTER_11)[0] == notice.DELISTING_CASH_OUT
    assert notice.cash_per_share(CHAPTER_11) is None, "a lump sum is no cash a share is paid"
    assert "cash_per_share" not in notice.reading(CHAPTER_11, "d.htm")
    per_share = CHAPTER_11.replace(b"at a price of $25,000,000 in cash", b"the right to receive $0.75 per share in cash")
    assert notice.reading(per_share, "d.htm")["cash_per_share"] == "0.75"  # no 2.01: the kernel exits


def test_a_delisting_without_a_merger_or_a_deficiency_is_a_plain_delisting() -> None:
    going_dark = (b"<p>Item 3.01 Notice of Delisting.</p><p>" + b"x " * 200
                  + b"The Board approved the voluntary withdrawal of the common stock; the Company will file a "
                    b"Form 25 to delist the shares from Nasdaq and a Form 15 to deregister them.</p>")
    assert notice.classify_listing_notice(going_dark)[0] == notice.DELISTING


def test_a_merger_without_a_stated_cash_consideration_is_a_conversion() -> None:
    """Unclear consideration never auto-exits a holding: it is read as a conversion (block, freeze, owner)."""
    unclear = (b"<p>Item 3.01 Notice of Delisting.</p><p>" + b"x " * 200
               + b"In connection with the Merger, the Company requested that Nasdaq file a Form 25 to delist the "
                 b"shares.</p>")
    assert notice.classify_listing_notice(unclear)[0] == notice.DELISTING_CONVERSION


def test_cash_per_share_wording_is_a_cash_out_and_a_share_count_a_conversion() -> None:
    def merger(words: bytes) -> bytes:
        return (b"<p>Item 3.01 Notice of Delisting.</p><p>" + b"x " * 200
                + b"In connection with the Merger, Nasdaq will file a Form 25 to delist the shares.</p>"
                + b"<p>Item 2.01 Completion.</p><p>" + words + b"</p>")
    cash = merger(b"Each share was converted into the right to receive $44.00 per share of Company common stock "
                  b"in cash, without interest.")
    assert notice.classify_listing_notice(cash)[0] == notice.DELISTING_CASH_OUT
    stock = merger(b"Each share was converted into the right to receive 0.5 validly issued shares of Parent "
                   b"common stock.")
    assert notice.classify_listing_notice(stock)[0] == notice.DELISTING_CONVERSION
