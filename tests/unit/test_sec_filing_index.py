"""Exhibits are chosen by the type the EDGAR index page declares, not by link order."""
from __future__ import annotations

from stockbot.markets.us.sources.sec_filing_index import exhibit_urls, filing_index_url

FOLDER = "/Archives/edgar/data/2488/000000248826000045"
PRIMARY = f"https://www.sec.gov{FOLDER}/amd-20260223.htm"

# The shape of a real index page (AMD 0000002488-26-000045, 2026-09-28): the site navigation comes
# first, then the "Document Format Files" table, then the XBRL "Data Files" table.
INDEX = f"""
<html><body>
<a href="https://www.sec.gov">SEC</a>
<a href="/index.htm">Home</a>
<a href="/edgar/searchedgar/companysearch.html">Company search</a>
<a href="/cgi-bin/browse-edgar?action=getcurrent">Latest filings</a>
<table class="tableFile" summary="Document Format Files">
 <tr><th>Seq</th><th>Description</th><th>Document</th><th>Type</th><th>Size</th></tr>
 <tr><td scope="row">1</td><td scope="row">8-K</td>
  <td scope="row"><a href="/ix?doc={FOLDER}/amd-20260223.htm">amd-20260223.htm</a> iXBRL</td>
  <td scope="row">8-K</td><td scope="row">35252</td></tr>
 <tr class="evenRow"><td scope="row">2</td><td scope="row">EX-4.1</td>
  <td scope="row"><a href="{FOLDER}/a41warrant.htm">a41warrant.htm</a></td>
  <td scope="row">EX-4.1</td><td scope="row">107828</td></tr>
 <tr><td scope="row">3</td><td scope="row">EX-10.1</td>
  <td scope="row"><a href="{FOLDER}/a101rights.htm">a101rights.htm</a></td>
  <td scope="row">EX-10.1</td><td scope="row">79774</td></tr>
 <tr class="evenRow"><td scope="row">4</td><td scope="row">PRESS RELEASE</td>
  <td scope="row"><a href="{FOLDER}/pressrelease.htm">pressrelease.htm</a></td>
  <td scope="row">EX-99.1</td><td scope="row">22613</td></tr>
 <tr><td scope="row">5</td><td scope="row">SLIDES</td>
  <td scope="row"><a href="/ix?doc={FOLDER}/slides.htm">slides.htm</a></td>
  <td scope="row">EX-99.2</td><td scope="row">9000</td></tr>
 <tr><td scope="row">6</td><td scope="row">EX-99.3</td>
  <td scope="row"><a href="/Archives/edgar/data/9999/000000999926000001/other.htm">other.htm</a></td>
  <td scope="row">EX-99.3</td><td scope="row">10</td></tr>
 <tr><td scope="row">8</td><td scope="row"></td>
  <td scope="row"><a href="{FOLDER}/amd_g1.jpg">amd_g1.jpg</a></td>
  <td scope="row">GRAPHIC</td><td scope="row">1</td></tr>
 <tr><td scope="row">&nbsp;</td><td scope="row">Complete submission text file</td>
  <td scope="row"><a href="{FOLDER}/0000002488-26-000045.txt">0000002488-26-000045.txt</a></td>
  <td scope="row">&nbsp;</td><td scope="row">1</td></tr>
</table>
<table class="tableFile" summary="Data Files">
 <tr><td scope="row">5</td><td scope="row">XBRL SCHEMA</td>
  <td scope="row"><a href="{FOLDER}/amd-20260223.xsd">amd-20260223.xsd</a></td>
  <td scope="row">EX-101.SCH</td><td scope="row">1</td></tr>
</table>
</body></html>
"""


def test_only_declared_ex99_exhibits_of_the_filing_folder_in_table_order() -> None:
    assert exhibit_urls(INDEX, primary_url=PRIMARY, limit=2) == [
        f"https://www.sec.gov{FOLDER}/pressrelease.htm",
        f"https://www.sec.gov{FOLDER}/slides.htm",   # the iXBRL viewer link names this document
    ]
    # no site navigation, contracts, other folders, graphics, the submission .txt or XBRL
    assert exhibit_urls(INDEX, primary_url=PRIMARY, limit=10) == [
        f"https://www.sec.gov{FOLDER}/pressrelease.htm",
        f"https://www.sec.gov{FOLDER}/slides.htm",
    ]


def test_no_index_no_exhibit_and_the_index_url_sits_beside_the_primary() -> None:
    assert exhibit_urls(None, primary_url=PRIMARY, limit=2) == []
    assert exhibit_urls("<html></html>", primary_url=PRIMARY, limit=2) == []
    assert exhibit_urls(INDEX, primary_url=PRIMARY, limit=0) == []
    assert filing_index_url(PRIMARY, "0000002488-26-000045") == (
        f"https://www.sec.gov{FOLDER}/0000002488-26-000045-index.html"
    )
