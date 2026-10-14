//! Public-source producers for the company report (`plan/impl/COMPANY-REPORT.md` §4).
//!
//! | module | source | dataset |
//! |---|---|---|
//! | [`treasury`] | U.S. Treasury Daily Treasury Par Yield Curve Rates (keyless CSV) | `features.v1` `MKT:US` `us_rate_ust_10y` |
//! | [`ir_notices`] ([`dart_ir`]) | OpenDART `document.xml` of the poll's `기업설명회(IR)개최` filings (`DART_API_KEY`) | `events.v1` `market=KR/source=dart_ir` `IR_SCHEDULED` |
//! | [`dart_statements`] | OpenDART `fnlttSinglAcntAll` and `tesstkAcqsDspsSttus` of the reports the cache lacks (`DART_API_KEY`) | analysis `provider_cache.v1` `source=dart` (`financial_*`, `treasury_*`, `asked_*`) — read by `stock-analysis statements` |
//! | [`finnhub_earnings`] | Finnhub `/stock/earnings` of the US instruments (each quarter's EPS against its estimate; `FINNHUB_API_KEY`), a week apart | analysis `provider_cache.v1` `source=finnhub` (`earnings_<ticker>_<day>`) — read by `stock-analysis consensus --market US` |
//! | [`kis_consensus`] | KIS `FHKST663300C0` 종목투자의견 of every KR instrument once a day, a year back (`KIS_QUOTE_2_*` when set, else `KIS_QUOTE_*`; the shared token cache) | analysis `provider_cache.v1` `source=kis` (`opinions_<code>` — the union of the opinions seen) — read by `stock-analysis consensus --market KR` |
//! | [`sec_facts`] | SEC XBRL `companyfacts` of the US filers with a new periodic report, never read or stale (the daily form index; `SEC_USER_AGENT`) | analysis `sec_facts.v1` (+ `provider_cache.v1` `source=sec` `asked_*`) — read by `stock-analysis statements --market US` |
//!
//! Every value keeps its receipt as `available_at` (point in time); a value a source restates is
//! not overwritten (`features.v1` keeps the first receipt). A producer reads the clock only in its
//! binary; the library functions take `now_ns`.

pub mod dart_ir;
pub mod dart_statements;
pub mod finnhub_earnings;
pub mod ir_notices;
pub mod kis_consensus;
pub mod sec_facts;
pub mod treasury;
