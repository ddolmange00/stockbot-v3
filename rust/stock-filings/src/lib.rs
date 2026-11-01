//! Public-source producers for the company report (`plan/impl/COMPANY-REPORT.md` §4).
//!
//! | module | source | dataset |
//! |---|---|---|
//! | [`treasury`] | U.S. Treasury Daily Treasury Par Yield Curve Rates (keyless CSV), 13 tenors 1 Mo–30 Yr | `features.v1` `MKT:US` `us_rate_ust_<tenor>` (`us_rate_ust_10y` = the report's risk-free rate) |
//! | [`public_macro`] | Fed H.10 (dollar indices, EUR/JPY/CNY/KRW) and EIA spot (WTI, Brent) — public domain, keyless | `features.v1` `MKT:US` `us_macro_*` — read by the desk's macro panel |
//! | [`ir_notices`] ([`dart_ir`]) | OpenDART `document.xml` of the poll's `기업설명회(IR)개최` filings (`DART_API_KEY`) | `events.v1` `market=KR/source=dart_ir` `IR_SCHEDULED` |
//! | [`dart_dilution`] | OpenDART DS005 bond decisions (from 2015, daily) and the exchange filings (price adjustments, claims) of the live series of the KR instruments in scope ([`scope`]; `DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`governance_<corp>_<endpoint>_20150101_latest`, `dilutiondoc_<rcept_no>`) — read by `stock-analysis dilution` |
//! | [`dart_business`] | OpenDART `list.json` (사업보고서, market-wide, per quarter) and `document.xml` of every KR company's latest 사업보고서 — II. 사업의 내용 2–4, the tagged 영업부문 tables, the cover, the 위험관리 section — and `corpCode.xml` weekly (`DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`bizdoc_<rcept_no>`, `riskdoc_<rcept_no>`, `bizlist_<YYYYQn>_<cls>`, `corpcode_latest`) — read by `stock-analysis relations`, `segments` and `risk-factors --market KR` |
//! | [`dart_risk`] | OpenDART `list.json` and `document.xml` of the KR instruments in scope ([`scope`]): the latest 증권신고서(지분·채무증권) of a year (its 투자위험요소), else the latest 사업보고서 (its 위험관리 및 파생거래), the section alone (`DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`riskdoc_<rcept_no>`) — read by `stock-analysis risk-factors --market KR` |
//! | [`dart_no_document`] | DART's `013`/`014` "no document" answer to the `document.xml` of a listed filing — counted apart from the failures of `dart_business`, `dart_risk` and `dart_dilution`, not a non-zero exit | analysis `provider_cache.v1` `source=dart` (`nodoc_<rcept_no>`, a week) — read by those fetchers alone |
//! | [`dart_documents`] | OpenDART `document.xml` of the disclosures section's riskiest filings of 90 days (`stock_analysis::company_kr::disclosures::document_receipts` over `dart_filings.v1`) and `accnutAdtorNmNdAdtOpinion` of the latest annual report, of the KR instruments in scope ([`scope`]; `DART_API_KEY`) | analysis `filing_documents.v1` KR (`dart_document_metrics.v2.primary_receipt_first`), `provider_cache.v1` `source=dart` (`structured_accnutAdtorNmNdAdtOpinion_<digest>`) — read by `stock-analysis company-kr` |
//! | [`dart_ownership`] | OpenDART `elestock`, `majorstock` (each company's whole history, daily) and `hyslrSttus` (the periodic reports of the last two years) of the KR instruments in scope ([`scope`]; `DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`elestock_*`, `majorstock_*`, `largest_*`, `asked_largest_*`) — read by `stock-analysis ownership --market KR` |
//! | [`dart_statements`] | OpenDART `fnlttSinglAcntAll` and `tesstkAcqsDspsSttus` of the reports the cache lacks (`DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`financial_*`, `treasury_*`, `asked_*`) — read by `stock-analysis statements` |
//! | [`finra_shint`] | FINRA Equity Short Interest: the public settlement-date list and each date's `shrt<YYYYMMDD>.csv` (keyless), the dates of the last 45 days | `features.v1` `market=US/scope=INSTRUMENT/set=us_shint` (the retired Python collector's contract) — read by `stock-analysis screen-inputs` and the company report |
//! | [`official_records`] | ClinicalTrials.gov studies and openFDA Drugs@FDA applications of the US company-analysis coverage whose sponsor is the company (the Python's name match; the health gate; keyless, `SEC_USER_AGENT` as the User-Agent), a week apart; USAspending not asked (terms B7 unclear, lead T4.1 2026-10-18 — its stored partition stays) | analysis `us_official_records.v1` `market=US/source=<ctgov\|openfda\|usaspending>` — read by the company analysis |
//! | [`finra_regsho`] | FINRA Reg SHO daily short-sale volume: the consolidated NMS file `CNMSshvol<YYYYMMDD>.txt` of each weekday of the last 14 New York days (keyless) | `features.v1` `market=US/scope=INSTRUMENT/set=us_regsho` — read by the company report's `short_flow` |
//! | [`finnhub_pass`] | Finnhub `/company-news` (daily, the last 30 days; the ticker resolved through the US symbol master at the read), `/calendar/earnings` (daily within 14 days of the next event, else weekly), `/stock/recommendation` (7 days) and `/stock/profile2` (30 days) of the US company-analysis coverage — the stored US analyses and the interest symbols (`FINNHUB_API_KEY`; a never-read ticker spread over the period by its hash; the shared 48-a-minute pace; a deadline) | analysis `company_news.v1` `market=US/month=<YYYY-MM>` (items and reads) and `provider_cache.v1` `source=finnhub` (`calendar_<ticker>_<day>`, `recommendation_<ticker>_<day>`, `profile_<ticker>_<day>`) — read by `stock-analysis consensus --market US` and the company analysis |
//! | [`finnhub_earnings`] | Finnhub `/stock/earnings` of the US instruments (each quarter's EPS against its estimate; `FINNHUB_API_KEY`), a week apart | analysis `provider_cache.v1` `source=finnhub` (`earnings_<ticker>_<day>`) — read by `stock-analysis consensus --market US` |
//! | [`kis_consensus`] | KIS `FHKST663300C0` 종목투자의견 of every KR instrument once a day, a year back (`KIS_QUOTE_2_*` when set, else `KIS_QUOTE_*`; the shared token cache) | analysis `provider_cache.v1` `source=kis` (`opinions_<code>` — the union of the opinions seen) — read by `stock-analysis consensus --market KR` |
//! | [`sec_form4`] | SEC Form 4 / 4/A of the US instruments in scope ([`scope`]) of the last two years (the submissions, then each filing's XML; `SEC_USER_AGENT`) | analysis `provider_cache.v1` `source=sec` (`form4_<cik>_<accession>`) — read by `stock-analysis ownership --market US` |
//! | [`sec_tenk`] | SEC submissions and the latest 10-K's (or 10-K/A's) primary document of the US instruments in scope ([`scope`]), its Item 1A alone (`SEC_USER_AGENT`) | analysis `provider_cache.v1` `source=sec` (`tenk_<cik>_<accession>`) — read by `stock-analysis risk-factors --market US` |
//! | [`sec_nport`] | SEC Form N-PORT data sets, one per calendar quarter of filings (`SEC_USER_AGENT`; the published list and the received-quarter ledger) | `relations.v1` `source=sec_nport/period=<filing quarter>` (fund/ETF → holding `STAKE` edges) |
//! | [`sec_facts`] | SEC XBRL `companyfacts` of the US filers with a new periodic report, never read or stale (the daily form index; `SEC_USER_AGENT`) | analysis `sec_facts.v1` (+ `provider_cache.v1` `source=sec` `asked_*`) — read by `stock-analysis statements --market US` |
//! | [`sec_documents`] | SEC's archive: the files of the latest filings of the US instruments in scope ([`scope`]) — the 12 latest disclosures' primary documents with an 8-K's or 6-K's index page and ≤ 2 `EX-99` exhibits, 18 offering and proposed-sale notices, 4 periodic reports, 40 Schedule 13D/G — from the lake's `sec_filings.v1` list, once each (`SEC_USER_AGENT`; the shared SEC pace) | analysis `sec_documents.v1` `market=US/bucket=<NNNN>/year=<YYYY>` and `sec_schedule13.v1` `market=US/bucket=<NN>` (+ `provider_cache.v1` `source=sec` `secdoc_<cik>`) — read by the company analysis (`stock_analysis::sec_documents::filings_as_of`, `stock_analysis::sec_schedule13::holders_as_of`) |
//! | [`sec_filings`] | SEC submissions of every US filer (each instrument's CIK): the recent filings and, until the window (24 months) is held, the older pages; the filers with a new filing in the daily form index, never read, shallow or a week old (`SEC_USER_AGENT`; the shared SEC pace) | analysis `sec_filings.v1` and `sec_filers.v1` `market=US/bucket=<NN>` — read by the junk filter (`stock-analysis screen-inputs`) and the company analysis |
//! | [`sec_13f`] | SEC Form 13F data sets, one per filing window (`SEC_USER_AGENT`; the published list) | analysis `sec_13f_filings.v1` `market=US/window=<start>_<end>` and `sec_13f_holdings.v1` `…/bucket=<NN>` — read by `stock_analysis::sec_13f::ownership` (the US company analysis, `company_us::ownership`) |
//! | [`sec_ftd`] | SEC fails-to-deliver files, one per half month (`SEC_USER_AGENT`; the published list) | analysis `sec_ftd_balances.v1` `market=US/half=<YYYYMM><a\|b>` — read by `stock_analysis::sec_ftd::symbol_balances` (`company_us::ownership` · `research`) |
//!
//! Every value keeps its receipt as `available_at` (point in time); a value a source restates is
//! not overwritten (`features.v1` keeps the first receipt). A producer reads the clock only in its
//! binary; the library functions take `now_ns`.

#![recursion_limit = "256"]

pub mod dart_business;
pub mod dart_company;
pub mod dart_dilution;
pub mod dart_documents;
pub mod dart_filings;
pub mod dart_ir;
pub mod dart_no_document;
pub mod dart_ownership;
pub mod dart_risk;
pub mod dart_statements;
pub mod finnhub_earnings;
pub mod finnhub_pass;
pub mod finra_regsho;
pub mod finra_shint;
pub mod ir_notices;
pub mod kis_consensus;
pub mod kis_etf_holdings;
pub mod nport_contributions;
pub mod nport_quarters;
pub mod nport_run;
pub mod official_records;
pub mod public_macro;
pub mod scope;
pub mod sec_13f;
pub mod sec_documents;
pub mod sec_facts;
pub mod sec_filings;
pub mod sec_form4;
pub mod sec_ftd;
pub mod sec_nport;
pub mod sec_quarters;
pub mod sec_tenk;
pub mod transport;
pub mod treasury;
