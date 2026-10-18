# Free and keyed data sources: terms-of-use addendum (every host the repo calls automatically)

Addendum to `docs/research/2026-10-18-free-source-terms.md`. It uses the same use case, method and verdict rule.

**Use case checked:** a personal, single-user, internal research and trading desk. It downloads data automatically on a schedule, stores it in a local lake and never redistributes it.

**Code tree:** `C:\t\ff-t3` at `4ca7c1045`. Hosts were found with `git grep` across `python/stockbot_io`, `stockbot/`, `scripts/ops`, `rust/*` and `config/`, excluding tests and fixtures.

**Jobs:** read from `Get-ScheduledTask` on this PC on 2026-10-18. "task" means a registered STOCK scheduled task. "phase only" means the code defines the phase but no task for it is registered here. "desk-collect" means `scripts/ops/bin/desk-collect.cmd`, defined in `scripts/ops/deploy/deploy-20261006.ps1:431` to run every minute; **no task for it is registered on this PC**. "desk_sections" means the task `STOCK Data desk_sections`, which runs `stockbot/analysis/refresh_desk_market_data.py` every 15 minutes.

**Reading method:** every quote was read on 2026-10-18 (KST) with Moli (headless fetch, no login, no forms). robots.txt files were read with curl or Moli the same day. Saved copies of every quoted page are under `r-terms\dl\{kr,usgov,c1,c2}\`, with the file named in each section. No data endpoint was called and no credentials or env files were opened. Korean clauses are quoted in Korean with an English gloss in brackets.

This is a reading of the published terms, not legal advice. "Not found" means not found on the pages named.

**Verdict rule** (unchanged):
- **ALLOWED:** automated download plus local storage for personal internal use is permitted or not prohibited, or the work is public domain or a US government work.
- **FORBIDDEN:** the terms explicitly bar automated access, scraping or storage, or require a license for any data use.
- **UNCLEAR:** the terms are ambiguous.

Korean government and public-agency data are **not** treated as public domain. 17 U.S.C. §105 is a US rule, so each Korean verdict rests on the 이용약관 (terms of use) or the 공공누리 (KOGL) type shown. A Federal Reserve **Bank** (Cleveland, St. Louis) is not a federal agency, so its own terms decide.

## Verdict table

| # | Source | Verdict | Decisive clause (short) | Terms URL | Repo callers (file:line) | Job |
|---|---|---|---|---|---|---|
| Y | Yahoo Finance (query1.finance.yahoo.com) | **FORBIDDEN** | ToS §2 item 4 "Member conduct", sub-item 9: "access or collect data … using any automated means … for any purpose without our express, prior permission"; query1 robots.txt `Disallow: /` | https://legal.yahoo.com/us/en/yahoo/terms/otos/index.html | rust/stock-host/src/desk_collect/yahoo.rs:23; rust/stock-broker-view/src/fx.rs:17; stockbot/markets/kr/sources/night_market.py:201; stockbot/markets/us/sources/vix_term_structure.py:20; stockbot/markets/us/sources/macro_reaction_collector.py:50; stockbot/analysis/public_figure_digest.py:98 | task STOCK Broker view standalone (fx.rs); desk_sections; desk-collect |
| A1 | Naver Open API, news search (openapi.naver.com) | **FORBIDDEN** for lasting storage | 검색 API §2.3 bars "데이터 … 를 복사, 저장 또는 캐싱하는 행위" and "데이터를 AI에 입력하거나 …"; §2.4 allows only a server cache of "최대 21일"; 25,000 calls/day | https://developers.naver.com/products/terms/ | rust/stock-host/src/desk_collect/kr_market_news.rs:37; stockbot/markets/kr/sources/naver_news.py:30; stockbot/markets/kr/sources/naver_report_discovery.py:22 | desk-collect; desk_sections; task STOCK Data company_analysis KR |
| A2 | Naver news article pages (n.news.naver.com, news.naver.com) | **FORBIDDEN** | Naver 이용약관 bars automated collection without prior permission; robots.txt `Disallow: /` and "BOT ACCESS FOR THE PURPOSES OF AI TRAINING AND RETRIEVAL-AUGMENTED GENERATION (RAG) IS STRICTLY PROHIBITED." | https://policy.naver.com/policy/service.html | config/news_body_sources.json (semantic news body fetcher) | task STOCK Sem news (Disabled) |
| A3 | Naver stock logos (ssl.pstatic.net) | **UNCLEAR** | No clause covers the image CDN; robots.txt 403; the logos are issuers' marks | https://policy.naver.com/policy/service.html | scripts/ops/data_jobs/instrument_logos.py:90,99 | no task |
| A4 | KRX OPEN API (data-dbg.krx.co.kr) | **ALLOWED** (conditional) | 제6조② non-commercial only; 제11조② no third-party provision; 제10조③ label screens "한국거래소 통계정보"; 제8조④ ≤10,000 calls/key/day; 제11조③ no use after the key ends | https://openapi.krx.co.kr/contents/OPP/INFO/OPPINFO002.jsp | python/stockbot_io/providers/kr/krx_daily.py:55; python/stockbot_io/providers/krx_benchmark_daily.py:11; stockbot/markets/kr/sources/krx_openapi_client.py:23 | tasks STOCK Ingest D1 KR morning (market_context --phase krx), STOCK Data reference_etfs US; kr_sector_indexes |
| A5 | KRX index site (index.krx.co.kr) | **FORBIDDEN** | robots.txt `Disallow : /`; KRX 법적고지: no use "사전 동의없이 복제, 전송, 출판, 배포 …" | https://info.krx.co.kr/contents/KRX/06/06070200/KRX06070200.jsp | python/stockbot_io/providers/kr/krx_index_constituents.py:48 | importer `stockbot_io/contest_universe.py:32`, `stockbot_io/jobs/collect_contest_universe.py:45` (manual job, no task; its relations feed the paper runner's contest list, `rust/stock-host/src/execution/kis_venue.rs` `load_contest_universe`) — corrected 2026-10-18, the first pass missed these relative imports |
| A6 | KRX MDC (data.krx.co.kr) | FORBIDDEN, but **not called** | 제10조② bars "자동화 수단을 이용하여 정보를 무단 수집·복제·배포하는 행위" | https://data.krx.co.kr/contents/MDC/INFO/informationController/MDCINFO003.cmd | comment only, krx_index_constituents.py:10 | none |
| A7 | OpenDART (opendart.fss.or.kr) | **ALLOWED** | No automation or storage ban; 제16조④ defers to 저작권법·공공데이터법; the quota is "홈페이지에 게시" (figure not found) | https://opendart.fss.or.kr/intro/terms.do | python/stockbot_io/providers/kr/dart_client.py:26; python/stockbot_io/providers/kr/dart_fundamentals.py:43; rust/stock-filings/src/dart_business.rs:50,52; rust/stock-filings/src/dart_dilution.rs:35,37 | tasks STOCK Data kr_events dart_ds005, STOCK Data dart_annual_backfill, STOCK Data company_analysis KR; open_data kr_filings (phase only) |
| A8 | KIS Open API (openapi.koreainvestment.com, openapivts) | **ALLOWED** (conditional) | 제5조③: quote data "개인의 업무에 한하여 이용해야 하며, 제3자에게 제공해서는 아니 된다"; 제12조 flow control | https://apiportal.koreainvestment.com/intro (footer 이용약관; text at /api/terms/public?termsType=MARKET) | python/stockbot_io/providers/kis.py:45,48; rust/stock-broker-kis/src/host.rs:17 | tasks STOCK Rust runner, STOCK Collector standalone, STOCK Ingest D1/M1, market_context daily/kis_obs, symbol_features, kr_events kis_vi/kis_us_rights, investor_flow and others |
| A9 | KSD schedule via KIS (예탁원정보 endpoints) | **ALLOWED** (same as KIS) | Listed as KIS API endpoints under "[국내주식] 종목정보"; the KIS terms (제3조) govern | as A8 | python/stockbot_io/providers/kr/kis_ksd_schedule.py | task STOCK Data kr_events kis_ksd |
| A10 | KIS master files (new.real.download.dws.co.kr) | **ALLOWED** (inference) | The host has no terms and robots.txt is 404; tied to KIS 제5조③ (the portal link list did not render) | as A8 | stockbot/markets/kr/sources/kis_sector_master.py:136-137; stockbot/markets/us/sources/kis_us_symbol_master.py:19 | task STOCK Ref symbol_dictionary |
| A11 | Toss Open API (openapi.tossinvest.com, openapi-ws) | **ALLOWED** (conditional) | 제5조③: quote data "개인투자자 본인의 매매 목적에 한하여 … 제3자에게 제공하거나 배포 또는 상업적으로 활용해서는 아니 된다"; per-group TPS limits | https://corp.tossinvest.com/ko/terms/v2?id=752 | rust/stock-broker-toss/src/host.rs:11,15,20 | task STOCK Broker view standalone |
| A12 | KOFIA statistics via data.go.kr (dataset 15094809) | **ALLOWED** | Dataset page: "이용허락범위 제한 없음"; development account 10,000 calls/day | https://www.data.go.kr/data/15094809/openapi.do · https://www.data.go.kr/ugs/selectPortalPolicyView.do | python/stockbot_io/providers/kr/kofia_stats.py:34 | task STOCK Data open_data kr_kofia |
| A13 | KSD securities lending via data.go.kr (dataset 15157426) | **ALLOWED** (conditional) | KOGL Type 2: "출처표시, 상업적 이용금지 (제 2유형)"; development account 100 calls/day | https://www.data.go.kr/data/15157426/openapi.do | python/stockbot_io/providers/kr/ksd_lending.py:37 | task STOCK Data open_data kr_ksd_slb |
| A14 | Bank of Korea ECOS (ecos.bok.or.kr) | **ALLOWED** (cite ECOS) | 제5조① "통계정보를 상업적으로 이용할 수 있습니다"; 제7조② show that ECOS is the source | https://ecos.bok.or.kr/api/ (footer "경제통계 Open API 이용약관") | python/stockbot_io/providers/kr/ecos_rates.py:46 | task STOCK Data market_context KR ecos |
| A15 | 국가데이터처 release calendar (mods.go.kr 보도계획) | **UNCLEAR** | The 저작권정책 makes free use depend on the KOGL type; the page shows no type | https://mods.go.kr/menu.es?mid=a10706000000 | stockbot/markets/kr/sources/kr_macro_calendar.py:79 | desk_sections (default OFF, refresh_desk_market_data.py:1140) |
| A16 | FnSpace consensus API (www.fnspace.com) | **ALLOWED** (conditional) | 제14조3: data "연구목적으로만 사용할 수 있으며 … 제 3자에게 공개할 수 없습니다"; robots.txt `Disallow: /` | https://policy.fnguide.com/FnSpace/Terms | stockbot/markets/kr/sources/fnspace_consensus.py:15 | task STOCK Data company_analysis KR (only when FNSPACE_API_KEY is set) |
| A17 | 관세청 (Korea Customs Service) | n/a, **no caller** | No customs endpoint is called; `CUSTOMS_API_KEY` is only an alias for the data.go.kr key | — | scripts/ops/data_jobs/open_data.py (PHASES key names); python/stockbot_io/providers/kr/kofia_stats.py:17 | — |
| B1 | SEC EDGAR (www.sec.gov, data.sec.gov) | **ALLOWED** (conditional) | "public information and may be copied or further distributed … without the SEC's permission"; "no more than 10 requests per second"; declare a User-Agent; no "unclassified" bots | https://www.sec.gov/privacy · https://www.sec.gov/search-filings/edgar-search-assistance/accessing-edgar-data | python/stockbot_io/providers/us/sec_client.py:19-22; sec_events.py:25; sec_facts.py:27; sec_fsds.py:47; python/stockbot_io/jobs/archive_us_identity.py:45; ingest_open_data.py:75-76; rust/stock-filings/src/sec_facts.rs:37,39; sec_form4.rs:29,31; sec_13f.rs:48; sec_ftd.rs:33; sec_nport.rs:59-64 | tasks open_data us_fsds/us_nport/us_relations, Own US, ACC inputs US, us_identity archive, setup_facts US, company_analysis US; us_13f/us_ftd/us_official (phase only) |
| B2 | CFTC COT (publicreporting.cftc.gov, Socrata) | **ALLOWED** (conditional) | Federal work; the portal offers "an Application Programming Interface (API) to download data". Tyler's general ToS bar robots, but the portal does not link them. CFTC's own Web Policy could not be read | https://publicreporting.cftc.gov/stories/s/inwp-fmhz · https://dev.socrata.com/docs/app-tokens.html | python/stockbot_io/providers/us/cftc_cot.py:30 | task STOCK Data open_data us_cot |
| B3 | Federal Reserve Board (H.10 DDP, FOMC calendar, press RSS) | **ALLOWED** | "information on Board's website is in the public domain and may be copied and distributed without permission"; the DDP offers a "Direct download for automated systems" link. **The DDP is being retired** | https://www.federalreserve.gov/disclaimer.htm · https://www.federalreserve.gov/datadownload/help/default.htm | rust/stock-filings/src/public_macro.rs:88; python/stockbot_io/providers/us/fed_fomc_calendar.py:40; config/public_figure_sources.json via rust/stock-host/src/desk_collect/public_figures.rs | task STOCK Data fomc_schedule; open_data us_macro (phase only); desk-collect |
| B4 | EIA (www.eia.gov dnav pages) | **ALLOWED** | "You may use and/or distribute any of our data, files, databases …" | https://www.eia.gov/about/copyrights_reuse.php | rust/stock-filings/src/public_macro.rs:95 | open_data us_macro (phase only) |
| B5 | ClinicalTrials.gov API v2 | **ALLOWED** (provisional) | NLM: government works "may be freely used or reproduced without permission". robots.txt has `Disallow: /api/`, which covers the repo path. The CT.gov terms page did not render | https://www.nlm.nih.gov/web_policies.html · (unread) https://clinicaltrials.gov/about-site/terms-conditions | rust/stock-filings/src/official_records.rs:44; stockbot/markets/us/sources/official_sector_data.py:23 | task STOCK Data company_analysis US; open_data us_official (phase only) |
| B6 | openFDA (api.fda.gov) | **ALLOWED** (conditional) | "public domain … CC0 1.0"; with no key, "240 requests per minute … 1,000 requests per day, per IP address" | https://open.fda.gov/terms/ · https://open.fda.gov/apis/authentication/ | rust/stock-filings/src/official_records.rs:46; official_sector_data.py:24 | as B5 |
| B7 | USAspending (api.usaspending.gov) | **UNCLEAR** | The D&B limitation: "Systematic access (electronic harvesting) … including the use of "bots" or "spiders", is prohibited", and no bulk use of D&B Open Data. The repo stores "Recipient Name" | https://www.usaspending.gov/about · https://www.usaspending.gov/db_info | rust/stock-filings/src/official_records.rs:48 (field at :498); official_sector_data.py:25 | as B5 |
| B8 | BLS (www.bls.gov ICS, api.bls.gov v1) | **ALLOWED** (conditional) | "everything that we publish … is in the public domain"; unregistered v1 allows 25 queries/day and 50 requests per 10 s | https://www.bls.gov/opub/copyright-information.htm · https://www.bls.gov/developers/api_faqs.htm | stockbot/markets/us/sources/official_macro_releases.py:28-29 | desk_sections |
| B9 | BEA (apps.bea.gov release_dates.json) | **ALLOWED** | "the information posted on the BEA Web site is in the public domain"; robots.txt `Allow: /API/` | https://www.bea.gov/about/policies-and-information/linking | official_macro_releases.py:43 | desk_sections |
| B10 | Federal Reserve Bank of Cleveland (inflation nowcast) | **UNCLEAR** | Reproduction only for "noncommercial, personal, or educational purposes only (*i.e.*, not for private gain)" | https://www.clevelandfed.org/privacy | official_macro_releases.py:33-35 | desk_sections |
| B11 | U.S. Treasury (ledger §4) | **ALLOWED** (unchanged) | 17 U.S.C. §105; the feed accepts GET requests | https://home.treasury.gov/treasury-daily-interest-rate-xml-feed | rust/stock-filings/src/treasury.rs:60 | open_data us_treasury (phase only) |
| B12 | FRED, api.stlouisfed.org (ledger §3) | **FORBIDDEN** (unchanged); **new caller** | Prohibition (p) bars storing or archiving; API (l) bars using the API for storing | https://fred.stlouisfed.org/legal/ | rust/stock-host/src/desk_collect/us_market_brief.rs:66 | desk-collect |
| C1 | Tiingo (api.tiingo.com) | **FORBIDDEN** on Starter (free); ALLOWED only while a paid plan is active | §1.6(a): on Starter or Trial "you may not write, save, archive, back up, or otherwise retain Tiingo Data in any persistent or durable storage"; §1.6(b) requires deleting everything when a paid plan ends | https://www.tiingo.com/tos | python/stockbot_io/providers/us/tiingo_daily.py:44; python/stockbot_io/jobs/backfill_corporate_actions.py:81 (`tiingo_actions`) | no recurring task; one-off backfill; STOCK OneOff hist us tiingo retry (Disabled) |
| C2 | Finnhub (finnhub.io/api/v1) | **ALLOWED** (conditional) | "strictly for personal use"; no redistribution of data "or derived results"; "All data must be deleted should your subscription to that data ends"; free plan 60 calls/min, 30 calls/s overall | https://finnhub.io/terms-of-service | stockbot/markets/us/sources/finnhub_client.py:44; rust/stock-filings/src/finnhub_earnings.rs:28; rust/stock-filings/src/finnhub_pass.rs:47; rust/stock-host/src/desk_collect/us_market_brief.rs:62 | task STOCK Data company_analysis US (business_us fallback); desk_sections; desk-collect |
| C3 | Alpha Vantage (www.alphavantage.co/query) | **ALLOWED** (conditional) | ToS §2(a) licenses "personal, non-commercial use", which covers "investment analysis, research … private and individual in nature"; free tier 25 requests/day; §20 (FRED terms) covers only the economic and commodity functions, which the repo does not call | https://www.alphavantage.co/terms_of_service/ (PDF) | python/stockbot_io/providers/us/av_estimates.py:46; stockbot/markets/us/sources/alpha_vantage.py:127 | task STOCK Data open_data us_av_est |
| C4 | Massive (api.massive.com) | **UNCLEAR** | Market Data Terms §1 limits use to personal, non-business; §8 (delete on termination) implies storage is allowed while the account is open; §5(d) bars "non-display use" or an "investment strategy" derivative "unless you are licensed to do so" | https://massive.com/legal/market-data-terms-of-service · https://massive.com/legal/individuals-terms-of-service | python/stockbot_io/providers/us/massive_corporate_actions.py:53 | tasks STOCK Data kr_events massive_ca, STOCK Data corporate_actions commit US |
| C5 | CNN Fear & Greed (production.dataviz.cnn.io) | **UNCLEAR** | §3: "You may download copyrighted material for your personal use only", but "no copying … of downloaded material"; no anti-automation clause | https://www.cnn.com/terms | python/stockbot_io/providers/us/cnn_fear_greed.py:42 | task STOCK Data market_context US cnn |
| C6 | Nasdaq.com screener (api.nasdaq.com) | **FORBIDDEN** | "Not access or use … any process, whether automated or manual, to capture data or content from the Service"; Content may not be "store[d] for subsequent use"; robots.txt `Disallow: /` | https://www.nasdaq.com/legal | stockbot/markets/us/sources/us_sector_provider.py:57 | tasks STOCK Data us_market_daily, STOCK Ref short_volume US, STOCK Ref sector_etf KR, STOCK Analysis universe US |
| C7 | nasdaqtrader.com symbol directory | **FORBIDDEN** beyond one personal copy | No content "stored for subsequent use … except for one temporary copy in a single computer's memory and one unaltered permanent copy … for personal and non-commercial use only" | https://www.nasdaqtrader.com/Trader.aspx?id=CopyDisclaimMain | python/stockbot_io/jobs/archive_us_identity.py:43-44 (daily dated copies); stockbot/markets/us/sources/nasdaq_universe.py:52-53 (same-day cache) | tasks STOCK Data us_identity archive, STOCK Ref symbol_dictionary |
| C8 | FINRA (cdn.finra.org files, api.finra.org partitions) | **FORBIDDEN** as called; ALLOWED through the Query API with a Public credential | Website terms: no "database of data using the FINRA Website", no "scraping or harvesting tools (including robots)"; API terms §3.4 require FINRA-issued credentials; Equity Specific Terms §2.2 allow personal use | https://www.finra.org/terms-of-use · https://developer.finra.org/finra-api-terms-service · https://developer.finra.org/specific-terms-equity-data | rust/stock-filings/src/finra_regsho.rs:62; rust/stock-filings/src/finra_shint.rs:50,123; stockbot/markets/us/sources/finra_short.py:32,34,42 | tasks STOCK Data open_data us_shint, STOCK Ref short_volume US; us_regsho (phase only) |
| C9 | AAII sentiment (www.aaii.com) | **UNCLEAR** | The ToS have no automation or storage clause; the copy ban sits in the premium-newsletter paragraph; the Disclaimer page could not be read (Incapsula 403) | https://www.aaii.com/privacy/tos | stockbot/markets/us/sources/aaii_sentiment.py:73 | no importer or task found (owner request at owner_requests.rs:795) |
| C10 | State Street SPDR (ledger §2d) | **UNCLEAR** (unchanged) | see ledger §2d | https://www.ssga.com/us/en/footer/terms-and-conditions | stockbot/markets/us/sources/spdr_sector_holdings.py:88 | sector_etf_holdings.py:200; the registered task runs `--market KR` only |
| D1 | LuxAlgo market-trackers-data (GitHub raw files and commits API) | **ALLOWED** | Data under CC0 ("Use it for anything, commercial or not"); GitHub ToS D.8: "these Terms do not restrict lawful access to or use of the contents of public repositories by third parties" | https://github.com/LuxAlgo/market-trackers-data · https://docs.github.com/en/site-policy/github-terms/github-terms-of-service | python/stockbot_io/providers/us/market_trackers.py:62-64 | task STOCK Data open_data us_trackers |
| D2 | Sampoq supply-chain-10k (Hugging Face) | **ALLOWED** (attribution) | "CC BY 4.0 — use it commercially, redistribute it, build on it. The one condition is credit" | https://huggingface.co/datasets/SAMPOQ/supply-chain-10k | python/stockbot_io/providers/us/relations_sources.py:69-71 | task STOCK Data open_data us_relations |
| D3 | Hoberg-Phillips TNIC-3 (Dartmouth) | **ALLOWED** (no terms; citation requested) | No license or restriction published, only "Please cite the following two studies …" | https://hobergphillips.tuck.dartmouth.edu/industryclass.htm | relations_sources.py:56 | task STOCK Data open_data us_relations |
| D4 | Fresard-Hoberg-Phillips VTNIC (USC) | **ALLOWED** (no terms; citation requested) | Only "Please cite the following paper when using this data." | https://faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/ | relations_sources.py:62 | task STOCK Data open_data us_relations |
| D5 | ForexFactory calendar feed (nfs.faireconomy.media) | **FORBIDDEN** | "the copying, republication or redistribution of FEED, in part or in whole, is explicitly prohibited" | https://www.forexfactory.com/notices | stockbot/markets/us/sources/official_macro_releases.py:30,45 | desk_sections |
| D6 | Bybit v5 public market API | **FORBIDDEN** (strict rule; the API docs may imply permission, lead note in the section) | 6.3(k) bars any "robot, spider … or other manual or automatic device or process to download, retrieve … "scrape""; yet Bybit documents this keyless API (600 requests per 5 s per IP); the terms served were the UAE entity's | https://www.bybit.com/en/legal/terms-of-service/terms-of-service | rust/stock-host/src/desk_collect/tokenized.rs:51,53 | desk-collect |
| D7 | Binance futures premiumIndex (fapi.binance.com) | **UNCLEAR** | The licence covers "non-commercial personal or internal business use"; the APIs are "subject to separate API terms and our approval" (not found); the terms served were the ADGM entities' | https://www.binance.com/en/terms | rust/stock-host/src/desk_collect/night.rs:64; stockbot/markets/kr/sources/night_market.py:88; stockbot/markets/us/sources/macro_reaction_collector.py:51 | desk-collect; desk_sections |
| D8 | Hyperliquid info API and stats-data leaderboard | **UNCLEAR** (terms could not be read) | The terms page renders empty or AccessDenied; only the rate limit was read (1200 weight per minute per IP) | (unreadable) https://app.hyperliquid.xyz/terms | rust/stock-host/src/desk_collect/night.rs:66; rust/stock-host/src/desk_collect/whale.rs:57,60; stockbot/markets/kr/sources/night_market.py:89 | desk-collect; desk_sections |
| D9 | Polymarket on-chain via PublicNode Polygon RPC | **FORBIDDEN** (strict rule; lead note in the section) | PublicNode licenses RPC access but says "you will not engage in or use any data mining, robots, scraping, or similar data gathering"; polymarket.com/tos returns HTTP 451 in Korea | https://www.publicnode.com/terms | stockbot/markets/us/sources/polymarket_macro.py:34-35 | desk_sections |
| D10 | Parqet logo CDN (assets.parqet.com) | **UNCLEAR** | No terms for the CDN; the user AGB allows use "nur für eigene Zwecke" and bar storing the services "auf Datenträgern" | https://www.parqet.com/terms | scripts/ops/data_jobs/instrument_logos.py:104-105,111 | no task |

**Ledger sources with no caller in this tree.** Cboe, iShares, Global X, ARK, Invesco and VanEck have no caller in `C:\t\ff-t3`; `git grep` finds no hosts for them. **Mismatch:** the task `STOCK Data open_data us_cboe` is still *Ready* on this PC, but `scripts/ops/data_jobs/open_data.py` PHASES in this tree has no `us_cboe` (Cboe removal is in progress). If the installed release still carries the phase, it still calls Cboe, which the ledger marks FORBIDDEN.

**Excluded from the pass, with the reason:**
- Anthropic API: not a data source.
- api.telegram.org: notifications.
- reuters.com, x.com and public.api.bsky.app: test strings only. The active `config/public_figure_sources.json` lists only the Fed feed.
- mcp.bigdata.com and data.alpaca.markets: proof-of-concept scripts under `research/mcp_research_poc/`, not scheduled.
- time.* NTP hosts.
- github.com/koreainvestment links: doc comments.
- The ~40 news-publisher hosts in `config/news_body_sources.json`: all are marked `UNREVIEWED_TERMS`, and their task, STOCK Sem news, is Disabled. They were not read in this pass; only the Naver hosts are covered (A2).

---

## A. Korean sources

### K1. Naver Open API — Search (news) — FORBIDDEN for lasting storage

**Terms page:** https://developers.naver.com/products/terms/ ("NAVER API 서비스 이용약관", "**2026년 10월 7일 개정**"). Read 2026-10-18. Saved: `dl\kr\naver_terms.md`.

(a) Automated access. API calls from a program are the intended use. The general prohibition is on overload:
> 7.3 ⑫ "회사의 API서비스를 제공하는 시스템(서버 등)에 자동화 프로그램을 이용하여 접속하거나 접근권한을 넘어서는 접속을 시도하거나 주기적/지속적인 접속을 시도하여 과부하를 발생시키는 등의 방식으로 회사의 정보통신망 및 정보통신시스템에 접근하는 행위"
[Prohibited: accessing the API servers with automated programs beyond the granted access, or periodic/continuous access that causes overload.]

(b) Storage. **These clauses decide the verdict.** Search-API-specific terms (나. section, "2. 네이버 검색 API 서비스"):
> 2.3 "이용자는 검색 API 서비스 또는 이를 통해 받은 데이터를 검색 API 제공 취지나 목적에 맞지 않게 사용하여서는 안 됩니다. 대표적으로 아래와 같은 행위는 금지됩니다.
> - 데이터(그 가공 또는 파생물도 포함하며 이하 같음)를 복사, 저장 또는 캐싱하는 행위 (단, 2.4.에 해당하는 경우 제외)
> - 데이터를 제3자에게 제공, 판매하는 행위
> - 데이터를 AI에 입력하거나 학습, 개선, 평가 및 노출 등에 활용하는 행위"
[Prohibited: copying, storing or caching the data (including processed or derived data) except under 2.4; providing it to third parties; feeding it into AI for training, improvement, evaluation or display.]

> 2.4 "이용자는 애플리케이션 등의 서비스 연속성을 유지하기 위해 필요한 범위에 한하여 사용자의 기기 또는 서버에 검색결과를 임시 보관(캐싱)할 수 있습니다. 단, 아래의 목적과 기간을 초과할 수 없고, 기간 경과 시에는 지체 없이 삭제하여야 합니다.
> - 기기 보관: 서비스 장애에 대응하거나 개인화 서비스 제공 목적으로, 24시간 또는 새 질의 시까지 중 더 짧은 기간
> - 서버 보관: 이력 조회 목적으로 최대 21일. …"
[Temporary caching only: on the server, at most 21 days for history lookup; delete when the period ends.]

General clause 7.3 ③ also bars storage beyond what the terms allow: "API서비스를 이용하여 취득한 정보(… 네이버 서비스의 컨텐츠 내용 등 일체의 데이터를 포함한다)를 … 본 약관에서 허용한 범위를 넘어서서 무단으로 복제, 저장(캐시 행위 포함), 가공, 배포 등 이용하거나 제3자에게 제공하는 행위".

Display rule 2.2: "검색 API 서비스를 통해 제공받은 데이터를 독립적으로, 가공 없이 노출하여야 합니다 … 데이터 원본의 출처를 표시하고 원본으로 이동할 수 있는 링크를 제공하여야 합니다." [Show unaltered, with source and link.]

(c) Personal or internal use: no personal-use exception was found. 2.1: "검색 API 서비스는 애플리케이션 등에서 네이버 검색결과를 제공하기 위한 목적으로만 이용될 수 있습니다." [Only for showing Naver search results in an application.]

(d) Rate: the news API guide (https://developers.naver.com/docs/serviceapi/search/news/news.md, saved `naver_news_api_doc.md`): "검색 API의 하루 호출 한도는 25,000회입니다." Also 7.3 ⑤ bars using several client IDs "제공되는 API 허용량을 늘이거나, 데이터를 추출 저장하는 등의 목적으로".

Transition note, same page, 부칙 제2조: new applications for the developer-center Search API stopped "2026년 7월 30일 24:00"; existing users are served "2027년 6월 30일 24:00까지", after which the API moves to NAVER API HUB under separate terms.

Why FORBIDDEN: the terms explicitly bar storing search data beyond a 21-day server cache and bar feeding it into AI. A collector that writes news rows into a lasting lake, or passes them to an LLM digest, falls outside 2.4. A display-only cache that deletes within 21 days and never reaches an LLM would fit.

**robots.txt:** `https://openapi.naver.com/robots.txt` (200): `User-agent: *` / `Disallow: /`. (The API terms, not robots, govern a keyed API; noted for completeness.) `https://developers.naver.com/robots.txt` returns 404.

### K2. Naver news article pages and Naver logos

**Terms page:** Naver 이용약관, https://policy.naver.com/policy/service.html ("시행일자: 2026년 10월 1일"). Read 2026-10-18. Saved: `naver_service_terms.md`.

(a) Automated access:
> "네이버의 사전 허락 없이 자동화된 수단(예: 매크로 프로그램, 로봇(봇), 스파이더, 스크래퍼 등)을 이용하여 … 네이버 서비스에 게재된 회원의 아이디(ID), 게시물 등을 수집하거나, … 이용자(사람)의 실제 이용을 전제로 하는 네이버 서비스의 제공 취지에 부합하지 않는 방식으로 네이버 서비스를 이용하거나 … 일체의 행위 … 를 시도해서는 안 됩니다."
[Without Naver's prior permission, do not use automated means (macros, bots, spiders, scrapers) to collect IDs or posts on Naver services, or use the services in a way that departs from their premise of real human use.]

**robots.txt** `https://n.news.naver.com/robots.txt` (200): `User-agent: *` / `Disallow: /`; allows only FacebookExternalHit and Twitterbot; and states "# BOT ACCESS FOR THE PURPOSES OF AI TRAINING AND RETRIEVAL-AUGMENTED GENERATION (RAG) IS STRICTLY PROHIBITED." Saved `robots_n.news.naver.com.txt`.

Verdict for news bodies: **FORBIDDEN** (automated collection without permission is barred, and robots disallows everything). The caller is the semantic news body fetcher (task STOCK Sem news, Disabled).

Logos (`ssl.pstatic.net/imgstock/fn/real/logo/stock/…svg`): no clause specific to the image CDN was found; `https://ssl.pstatic.net/robots.txt` returns **403** "Access Denied". The general clause above is about posts and IDs, not static images. The logos are issuers' trademarks. **UNCLEAR.**

### K3. KRX OPEN API (data-dbg.krx.co.kr) — ALLOWED (conditional)

**Terms page:** https://openapi.krx.co.kr/contents/OPP/INFO/OPPINFO002.jsp (KRX OPEN API 이용약관, 국문; "이 약관은 2025년 12월 26일부터 시행한다."). Read 2026-10-18. Saved: `krx_openapi_terms.md`. The repo comment (stockbot/markets/kr/market_context/krx_index_history.py:78) cites 제8조④ of this page; the clause still reads as quoted below.

(a) Automated access: an API key service for building "응용프로그램과 서비스" (제2조②). Prohibited acts (제7조) are impersonation, malware, illegal-information linkage, "API 연결방식의 위ㆍ변조", key transfer, and unauthorised access. No ban on scheduled calls.

(b) Storage: no storage or database ban was found. After the contract ends, use must stop:
> 제11조③ "API 이용자는 이용기간 만료, 해지 등의 사유로 이용계약이 종료된 이후에는 한국거래소로부터 제공받은 정보를 이용할 수 없다."
[After the term ends or the key is cancelled, the user may not use information received from KRX.] Key term is one year, renewable (제5조③).

(c) Personal, non-commercial, no third party. **These clauses decide the verdict.**
> 제6조② "API 이용자는 API 서비스를 비상업적인 목적으로만 이용할 수 있으며, API 서비스를 이용한 결과에 대한 대가를 제3자에게 청구해서는 아니된다."
[Non-commercial use only; do not charge third parties for results.]
> 제11조② "API 이용자는 한국거래소로부터 제공받은 정보를 제3자에게 제공할 수 없다."
[Do not provide the information to third parties.]
> 제10조③ "API 이용자가 API 서비스를 이용한 결과를 사용하여 화면을 제작한 경우, 해당 화면에 “한국거래소 통계정보”를 사용한 결과임을 명시해야 한다."
[A screen built from the results must state it uses "한국거래소 통계정보".]
> 제6조③ "… 결과의 앞, 뒤, 중간 등에 다른 내용을 삽입하거나 왜곡할 수 없고 …"

(d) Rate:
> 제8조④ "하나의 키당 1일(매일 0시~24시) 10,000회 이하의 요청으로 제한하며, 이를 초과할 경우 서비스가 중지될 수 있다."
> 제8조⑤ "한국거래소에서 발급된 인증키는 12개월간 미사용시 사전 공지 없이 삭제될 수 있다."

Why ALLOWED: automated keyed download and local storage for personal non-commercial use are not prohibited. Conditions: non-commercial, no third-party provision, the "한국거래소 통계정보" label on desk screens, ≤10,000 requests per key per day, and stop using the data if the key lapses (제11조③). Whether personal trading counts as "비상업적" is not defined in the terms (inference: personal investment is not a commercial service to others).

**robots.txt:** `https://openapi.krx.co.kr/robots.txt` 404; `https://data-dbg.krx.co.kr/robots.txt` 403.

### K4. KRX index site (index.krx.co.kr) — FORBIDDEN

**Terms:** the index site's footer links only "법적고지", https://info.krx.co.kr/contents/KRX/06/06070200/KRX06070200.jsp. Read 2026-10-18. Saved: `krx_legal.md`, `krx_index_home.md`.

(a) No automation clause on the legal notice page.

(b), (c) Reproduction. **This clause decides the verdict.**
> "한국거래소가 제공하는 서비스에 관한 저작권 및 기타 지적재산권은 한국거래소에 속합니다. 이용자는 한국거래소가 제공하는 서비스를 무단으로 전재하거나 한국거래소의 사전 동의없이 복제, 전송, 출판, 배포, 방송 기타 방법에 의하여 이용하거나 제3자에게 무단으로 배포 할 수 없습니다."
[Copyright belongs to KRX; users may not reproduce, transmit, publish, distribute or broadcast the service, or otherwise use it, without KRX's prior consent.]

**robots.txt** `https://index.krx.co.kr/robots.txt` (200): `User-Agent : *` / `Disallow : /`. Saved `robots_index.krx.co.kr.txt`.

Why FORBIDDEN: reproduction needs prior consent, and robots disallows the whole host. The keyed KRX OPEN API (K3) is the sanctioned channel. `krx_index_constituents.py` is not dead code: importer `stockbot_io/contest_universe.py:32`, `stockbot_io/jobs/collect_contest_universe.py:45` (manual job, no task; its relations feed the paper runner's contest list, `rust/stock-host/src/execution/kis_venue.rs` `load_contest_universe`) — corrected 2026-10-18, the first pass missed these relative imports.

### K5. KRX Data Marketplace / MDC (data.krx.co.kr) — FORBIDDEN (note only; not called)

**Terms page:** https://data.krx.co.kr/contents/MDC/INFO/informationController/MDCINFO003.cmd ("홈페이지 이용약관"; "이 약관은 2026년 8월 29일부터 시행한다."). Read 2026-10-18. Saved: `krx_mdc_terms.md`.
> 제10조 "이용자는 다음 각 호의 행위를 하여서는 아니 됩니다. … ② 자동화 수단을 이용하여 정보를 무단 수집·복제·배포하는 행위"
[Prohibited: collecting, copying or distributing information by automated means without permission.]
> 제12조② "이용자는 당 사이트의 정보를 거래소의 사전 허락 없이 복사·복제·배포·전송·공중송신하여서는 아니 됩니다."

robots.txt `https://data.krx.co.kr/robots.txt`: 404. The repo only mentions MDC in a comment (MDCSTAT00601 redirects to login); no caller.

### K6. OpenDART (opendart.fss.or.kr) — ALLOWED

**Terms page:** https://opendart.fss.or.kr/intro/terms.do (Open DART 이용약관; "이 약관은 2020년 1월 21일부터 시행합니다."). Read 2026-10-18. Saved: `dart_terms.md`.

(a) Automated access: the keyed 오픈API is the service itself (제4조 5: "‘오픈API’라 함은 … 정보 소유자가 정보 이용자에게 정보를 제공하기 위하여 정의한 규약"). Only overload and abuse are restricted:
> 제10조⑥ "제4항에도 불구하고 회원이 서비스에 대한 과도한 네트워크 접속, 불법적인 해킹시도 등으로 서비스의 운영을 저해한 경우, 금융감독원에 의하여 서비스 이용이 제한될 수 있습니다."

(b) Storage: no storage or database clause was found. Copyright is deferred to the public-data law:
> 제16조① "금융감독원이 제공하는 오픈API 서비스 및 관련 프로그램의 저작권은 금융감독원에 있습니다." ④ "약관에 명시되지 않은 저작권과 관련된 사항은 저작권법 및 공공데이터법에 따릅니다."
> 제5조 "이 약관에 명시되지 않은 사항이 「공공데이터의 제공 및 이용 활성화에 관한 법률」(이하 ‘공공데이터법’), 「개인정보 보호법」 등 관계법령에 규정되어 있을 경우에는 그 규정에 따릅니다."

(c) Personal use: membership types are "개인용/기업용" (제7조①1). No commercial or personal-only restriction on the data. One key per member: 제19조⑤ "회원은 ID 및 인증키를 2개 이상 발급 받을 수 없습니다." Disclaimer 제23조①: filings are the filers' responsibility.

(d) Rate:
> 제10조④ "오픈API 서비스는 이용횟수에 허용량 제한이 있으며, 이를 홈페이지에 게시합니다."
The numeric quota was not found on the pages read (`/intro/main.do` returned the site's "URL을 찾을 수 없습니다" page). The repo's `dart_annual_backfill --daily-cap 9000` is the repo's own cap, not a quoted DART figure.

**robots.txt:** `https://opendart.fss.or.kr/robots.txt` returns 302 to an HTML page (via Moli: the "요청하신 인터넷주소(URL)을 찾을 수 없습니다" page). No robots file.

### K7. KIS Open API (Korea Investment & Securities) — ALLOWED (conditional)

**Terms page:** footer link "이용약관" on https://apiportal.koreainvestment.com/intro opens a dialog filled from `/api/terms/public?termsType=MARKET` ("오픈 API 서비스 이용 약관(고객)", "제정 2022. 8. 8.", "본 약관은 2022년 10월 1일부터 시행한다.", record version 28, lastModifiedDate 2024-04-11). Read 2026-10-18. Saved: `kis_terms_market.raw`, `kis_terms_market.txt`. (The dialog was empty when opened by clicking in Moli; the text was read from the same site endpoint the dialog uses. That endpoint serves the terms text only, not market data.) `https://apiportal.koreainvestment.com/terms` is not a terms page; it rendered the home page.

(a) Automated access: the service is defined as standardised API access for programs (제2조①1: "회사가 제공하는 내부의 서비스 및 데이터를 표준화된 API … 형태로 … 제공하는 서비스"). Scope covers quotes and orders: 제3조 "본 약관은 고객이 회사의 오픈 API 서비스를 이용하여 처리하는 조회(시세정보, 계좌정보, 잔고, 거래내역 등), 매매주문업무 등에 대하여 적용된다."

(b), (c) Use and third parties. **This clause decides the verdict.**
> 제5조③ "고객은 회사에서 제공하는 시세(국내주식, 해외주식, 국내선물/옵션 등)정보를 고객이 직접 개발한 프로그램 등 개인의 업무에 한하여 이용해야 하며, 제3자에게 제공해서는 아니 된다."
[Quote data may be used only for the customer's own work, such as programs the customer develops, and must not be provided to third parties.]
No storage ban was found.

(d) Rate:
> 제12조 "① 회사는 원활한 오픈 API 서비스 제공을 위해 유량 제어 정책에 의거하여 고객의 API 요청을 제한한다. ② 유량 제어 정책은 회사가 정하여 회사 홈페이지 또는 포털사이트에 게시한다."
> 제9조①4 / 제10조①6: use may be suspended or terminated for "회사의 서버에 일정수준 이상의 부하를 유발하는 등 …".
The numeric 유량 figures were not found: the portal's how-to and FAQ pages render without content in Moli.

**KSD schedule via KIS:** the KIS API catalogue (`/apiservice-category`, rendered text saved `kis_category.txt`) lists "예탁원정보(배당일정)", "예탁원정보(유상증자일정)", "예탁원정보(무상증자일정)", "예탁원정보(합병/분할일정)" and others under "[국내주식] 종목정보". These are KIS API endpoints, so the KIS terms govern them. **ALLOWED.**

**Master files (new.real.download.dws.co.kr):** this host has no terms page of its own, and `https://new.real.download.dws.co.kr/robots.txt` returns 404. The portal menu "종목정보파일" (`/apiservice-category`) is where KIS publishes these files for API users; the link list did not render in Moli, so the tie from that page to the exact URLs is **unverified** (the repo cites the KIS GitHub samples). Governing text by inference: KIS 제5조③. **ALLOWED (inference).**

**robots.txt:** `https://apiportal.koreainvestment.com/robots.txt` 302 → `/intro`. The REST hosts listen on ports 9443/29443, not 443, so there is no robots file to read.

### K8. Toss Securities Open API — ALLOWED (conditional)

**Terms page:** https://corp.tossinvest.com/ko/terms/v2?id=752 ("오픈 API 서비스 이용 약관", "제정 2026. 5. 18.", "본 약관은 2026년 5월 18일부터 시행한다."). Read 2026-10-18. Saved: `toss_openapi_terms.md` (and the PDF copy linked from Toss's notice, `toss_openapi_terms.pdf`, not separately parsed). Found through a DuckDuckGo results page (`search_toss.md`), because the developer site (developers.tossinvest.com, docs at openapi.tossinvest.com/openapi-docs/overview.md) carries no terms link.

(a) Automated access: the service is API access for quotes and orders (제3조 "조회(시세정보, 계좌정보조회, 잔고조회, 거래내역조회 등), 매매주문업무 등"). Suspension for load: 제8조①3 "비정상적인 데이터 조회에 의한 부하가 발생한 경우" → suspended one month; 제9조①4 "비정상적인 데이터 조회에 의한 부하가 3회 이상 발생하는 경우" → termination.

(b), (c) **This clause decides the verdict.**
> 제5조③ "고객은 회사에서 제공하는 시세(국내주식, 해외주식)정보를 개인투자자 본인의 매매 목적에 한하여 이용하여야 하며, 제3자에게 제공하거나 배포 또는 상업적으로 활용해서는 아니 된다. 고객은 이에 동의함으로써 오픈 API서비스를 이용한다."
[Quote data only for the individual investor's own trading purposes; no provision to third parties, distribution or commercial use.]
> 제5조④ "법인 고객은 오픈 API 서비스 대상에서 제외된다. …"
No storage clause was found.

(d) Rate:
> 제11조② "API 호출 횟수 제한 정책은 회사가 정하여 회사 홈페이지 또는 API홈페이지에 게시한다. 단, 사용자 급증 등 과도한 트래픽이 발생할 경우, … 별도 공지 또는 게시 없이 API 호출 횟수를 제한하거나 하향 조정할 수 있다."
The posted table (overview.md, "Rate Limits"): "모든 API 는 **클라이언트 × API 그룹** 단위로 초당 요청 수(TPS)가 제한됩니다." For example `MARKET_DATA` "초당 최대 15회", `MARKET_DATA_CHART` "초당 최대 20회", `ACCOUNT` "초당 최대 1회"; WebSocket "선언(요청) 빈도 | **5회/초**".

Why ALLOWED: an individual's own trading desk is within "본인의 매매 목적". Conditions: no third party, no commercial use.

**robots.txt:** `https://openapi.tossinvest.com/robots.txt` → 403 JSON `edge-blocked`; `https://developers.tossinvest.com/robots.txt` names search bots with `Disallow: /`, then `User-agent: *` / `Allow: /`.

### K9. 공공데이터포털 (data.go.kr) — portal terms + two datasets

**Portal policy and terms:** https://www.data.go.kr/ugs/selectPortalPolicyView.do ("공공데이터 정책" incl. "이용약관"; "본 약관은 2023년 6월 8일부터 시행됩니다." "\* 개정일: 2023년 6월 8일"). Read 2026-10-18. Saved: `datagokr_terms.md`.
- Use policy: "공공데이터포털을 통해 제공 중인 공공데이터는 별도의 신청절차 없이 이용 가능하며 …"
- Licence scope: "저작물이 포함된 공공데이터를 제공하는 경우에는 저작권법 등 관련 법령에 따른 공공누리 유형을 부착하도록 합니다." KOGL types as listed (table rows; the page shows each condition as a separate bullet): "[제1유형] 출처표시" with "출처표시" · "상업적, 비상업적 이용가능" · "변형 등 2차적 저작물 작성 가능"; "[제2유형] 출처표시+상업적 이용금지" with "출처표시" · "비상업적만 이용가능" · "변형 등 2차적 저작물 작성 가능".
- Member duties, 제12조④: no ID sharing, "해킹 또는 유사 프로그램을 실행하거나 정상적인 운영을 방해하는 행위", "기타 서비스의 안정적인 운영에 지장을 주거나 줄 우려가 있는 일체의 행위". No automation or storage ban.
- 제15조③ concerns the portal's own IP ("포털 서비스에 대한 지식재산"), not the datasets.

**K9a. KOFIA statistics — dataset 15094809 (금융위원회_금융투자협회종합통계정보) — ALLOWED.** Page https://www.data.go.kr/data/15094809/openapi.do, read 2026-10-18 (saved `datagokr_15094809.md`; 수정일 2026-09-23):
> "이용허락범위 — 이용허락범위 제한 없음"; "심의유형 — 개발단계 : 자동승인 / 운영단계 : 자동승인"; "신청 가능 트래픽 — 개발계정 : 10,000 / 운영계정 : 활용사례 등록시 신청하면 트래픽 증가 가능"
[Licence scope: no restriction. Dev account traffic 10,000 (per day per the error table: "API 서비스의 일일 호출 허용량을 초과했습니다").]

**K9b. KSD securities lending — dataset 15157426 (한국예탁결제원_증권대차서비스_GW) — ALLOWED (conditional).** Page https://www.data.go.kr/data/15157426/openapi.do, read 2026-10-18 (saved `datagokr_15157426.md`; 제공기관 한국예탁결제원; 수정일 2026-06-30):
> "이용허락범위 — [저작자표시-비영리] 공공저작물 : 출처표시, 상업적 이용금지 (제 2유형)"; "신청 가능 트래픽 — 개발계정 : 100 / 운영계정 : 활용사례 등록시 신청하면 트래픽 증가 가능"
[KOGL Type 2: attribution required, commercial use prohibited. Dev account traffic 100 per day.]
Conditions: show the source (한국예탁결제원 via 공공데이터포털), keep it non-commercial, and stay within 100 calls per day on a development account.

**robots.txt** `https://www.data.go.kr/robots.txt`: only a `User-agent: Googlebot` block (disallows `/tcs/dss/selectDataSetList.do`, `/tcs/vas/`, …). `https://apis.data.go.kr/robots.txt` answers 400 with the gateway XML "NO_OPENAPI_SERVICE_ERROR" (no robots file).

### K10. Bank of Korea ECOS Open API — ALLOWED

**Terms:** the footer link "경제통계 Open API 이용약관" on https://ecos.bok.or.kr/api/ opens the 이용약관 dialog (read by clicking it in Moli; "부 칙 <2020.11.05> (시행일) 이 약관은 2020년 11월 5일부터 시행합니다."; the page banner also says "한국은행 OPEN API 서비스 이용약관은 2014년 11월 7일부터 시행됩니다."). Read 2026-10-18. Saved: `ecos_terms_modal.txt`.

(a) Automated access: the service exists for free use of ECOS statistics (제2조1: "ECOS에 수록된 통계정보를 이용자들이 자유롭게 이용할 수 있도록 한국은행이 제공하는 서비스"). Suspension for load: 제6조①4 "이용자의 과다 호출 등으로 시스템에 문제가 발생하는 경우 등".

(b), (c) **These clauses decide the verdict.**
> 제5조① "이용자는 통계정보를 상업적으로 이용할 수 있습니다. 다만 상업적인 이용을 제한하는 통계정보를 상업적인 목적으로 이용하고자 하는 경우에는 해당 통계 작성기관의 승인을 받은 후에 이용하여야 하며, 승인 없이 상업적 용도로 무단 복제하거나 배포하는 행위는 저작권법에 의해 처벌될 수 있습니다."
[Commercial use is allowed, except series whose producing agency restricts it.]
> 제7조② "이용자는 통계정보를 이용하는 경우 ECOS에서 제공된 정보임을 표시하여야 합니다."
[Attribution to ECOS is required.]
Key term: 제4조③ "인증키를 발급한 날부터 2년 … 2년 단위로 연장할 수 있습니다."

(d) No numeric rate limit in the terms.

**robots.txt** `https://ecos.bok.or.kr/robots.txt` (200): `User-agent: *` / `Disallow:` (nothing disallowed).

### K11. 국가데이터처 (mods.go.kr) 보도계획 — UNCLEAR

**Copyright policy:** https://mods.go.kr/menu.es?mid=a10706000000 ("저작권정책"). Read 2026-10-18. Saved: `mods_copyright.md`.
> "저작권법 제24조의2(공공저작물의 자유이용)에 따라 국가데이터처에서 저작재산권의 전부를 보유하고 있거나 자유이용허락표시에 대한 권리자의 동의를 받은 저작물은 "공공저작물 자유이용허락표시기준(공공누리, KOGL)"을 부착하고 있으며, 별도의 이용허락 없이 자유이용이 가능합니다."
> "… 제1유형의 경우 출처표시만 하면 자유이용이 가능하나, 제2유형은 상업적 이용을, 제3유형은 변경 이용을, 제4유형은 상업적 이용과 변경 이용을 금지하고 있으니, 반드시 그 이용조건을 확인하신 후 해당 이용조건의 범위 안에서 이용하실 수 있습니다."
> "또한, 모든 출처표시 유형은 출처(발행연도, 국가데이터처 명칭과 홈페이지 URL, …)는 반드시 표시하여야 합니다."

**The 보도계획 page** (https://mods.go.kr/newsPln.es?mid=a10305000000, saved `mods_newspln.md`, `mods_newspln.html`) shows no KOGL type mark in its content. The only mark is the site footer image `ico_mark_b.svg` with alt text "공공누리 공공저작물 자유이용허락 표준 라이선스" and no type number. The annual `schedule_<YYYY>.xlsx` was not opened.

(a) No automation clause found. (d) No rate rule found.

Why UNCLEAR: the policy makes free use depend on the KOGL type shown for each work, and the type for this page is not shown. This matches the repo's own default-OFF gate. (Inference: a release calendar is mostly factual dates, but the terms give no answer.)

**robots.txt** `https://mods.go.kr/robots.txt` (200): `User-agent: *` / `Disallow: /ksows/wisenut/`; `User-agent: Googlebot` / `Disallow: /board.es?mid=b20306000000&bid=601`. `/newsPln.es` is not disallowed.

### K12. FnSpace (FnGuide) — ALLOWED (conditional)

**Terms page:** https://policy.fnguide.com/FnSpace/Terms (linked "이용약관" from www.fnspace.com; "FnSpace 서비스 이용약관은 2018년 11월 20일부터 시행됩니다."). Read 2026-10-18. Saved: `fnspace_terms.md`, `fnspace_home.md`.

(a) Automated access: a keyed API service (제1조, 제6조); usage only within the stated conditions:
> 제5조 "회사는 API서비스를 제공함에 있어서 API서비스의 범위, 이용 가능 시간, 이용 가능 횟수를 지정할 수 있으며, 이용자는 그와 같이 정해진 제공조건에 따라서만 API서비스를 이용할 수 있습니다."

(b), (c) **This clause decides the verdict.**
> 제14조3 "이용자는 API 서비스를 통하여 취득한 각종 자료를 연구목적으로만 사용할 수 있으며 이를 바탕으로 제작된 애플리케이션, 프로그램, 웹사이트 등을 영리 혹은 비영리 목적을 막론하고 제 3자에게 공개할 수 없습니다."
[Data may be used only for research; apps or sites built on it may not be disclosed to third parties, for profit or not.]
> 제17조2: no "수정, 대여, 대출, 판매, 배포, 제작, 양도, 재 라이선스, 담보권 설정 행위, 상업적 이용 행위" of the company's property without approval.
No storage clause was found.

(d) No numeric limit in the terms (제5조 says limits are set per service).

Why ALLOWED (conditional): a personal research desk that shows no one else fits "연구목적". Whether feeding consensus into trading decisions stays "research" is not defined in the terms.

**robots.txt** `https://www.fnspace.com/robots.txt` (200): `User-Agent: *` / `Disallow: /`. That covers the API path `/Api/Consensus1Api` too. It is aimed at crawlers, and the keyed API contract governs, but it is recorded here.

### K13. 관세청 (Korea Customs Service) — no caller

No customs endpoint is called in this tree. `CUSTOMS_API_KEY` appears only as an accepted alias for the data.go.kr service key (the portal key is per user). No terms were read.

---

## B. US government sources

### SEC EDGAR (www.sec.gov, data.sec.gov) — ALLOWED (conditional)

**Pages (read 2026-10-18):**
- https://www.sec.gov/privacy ("SEC Web Site Privacy and Security Policy", "Last Reviewed or Updated: Nov. 29, 2023"), saved as `dl\usgov\sec_privacy.md`.
- https://www.sec.gov/search-filings/edgar-search-assistance/accessing-edgar-data ("Accessing EDGAR Data"), saved as `sec_accessing.md`.
- https://www.sec.gov/about/developer-resources ("Developer Resources"), saved as `sec_dev.md`.

(a) Automated access. Allowed within the fair-access policy.
> "To ensure everyone has equitable access to SEC EDGAR content, please use efficient scripting. Download only what you need and please moderate requests to minimize server load."

> "The SEC does not allow "unclassified" bots or automated tools to crawl the site. Any request that has been identified as part of an unclassified bot or an automated tool outside of the acceptable policy will be managed to ensure fair access for all users." (privacy page, Internet Security Policy)

> "Please declare your **user agent** in request headers:" followed by the sample `User-Agent: Sample Company Name AdminContact@<sample company domain>.com`. (Accessing EDGAR Data)

The developer page also says: "Submissions by company and extracted XBRL data are available via RESTful APIs on data.sec.gov, offering JSON formatted data."

(b) Storage and reuse. **This clause decides the verdict.**
> "Information presented on sec.gov is considered public information and may be copied or further distributed by users of the web site without the SEC's permission. Please consider appropriate citation to the SEC as the source." (privacy page, "Website Dissemination")

The same section forbids use of the SEC seal and logos and names "SEC," the EDGAR logo, and the names EDGAR, EDGARLink, and EDGARLink Online as registered trademarks.

(c) Personal use: no separate clause. The material is public information.

(d) Rate and fair access:
> "Current guidelines limit users to a total of no more than 10 requests per second, regardless of the number of machines used to submit requests."

> "If a user or application submits more than 10 requests per second, further requests from the IP address(es) may be limited for a brief period. Once the rate of requests has dropped below the threshold for 10 minutes, the user may resume accessing content on SEC.gov."

Repo check (code, not a terms quote): `python/stockbot_io/providers/us/sec_client.py:23` sets `DEFAULT_MIN_INTERVAL_S = 0.12` (about 8.3 req/s), and `:67-68` refuses to run without a User-Agent. Rust stock-filings pacing was not checked in this pass.

**robots.txt** (`https://www.sec.gov/robots.txt`; curl got 403, read with Moli): `User-agent: *` with `Allow: /Archives/edgar/data`, `Disallow: /Archives/bin`, `/Archives/etc`, `/Archives/usr`, `/cgi-bin`, `/bin`, `/node` and others. `/files/` and `/Archives/edgar/daily-index/` are not disallowed. `https://data.sec.gov/robots.txt` returns 404 (S3 `NoSuchKey`), so there is no robots file there.

### CFTC Commitments of Traders (publicreporting.cftc.gov) — ALLOWED (conditional)

**Not read:** https://www.cftc.gov/WebPolicy/index.htm, https://www.cftc.gov/Disclaimer/index.htm and https://www.cftc.gov/WebsitePrivacyPolicy. Moli got stuck on a Cloudflare "Performing security verification" page on three tries (including a 20 s redirect wait and a 15 s delay). These are the only legal links in the portal footer, so CFTC's own site terms are **unverified**.

**Pages read (2026-10-18):**
- https://publicreporting.cftc.gov/ (portal home, `cftc_portal_home.md`). Footer: "Web Policy", "Privacy Policy", "FOIA", "© 2026 CFTC, Washington DC". It does not link to Tyler or Socrata terms.
- https://publicreporting.cftc.gov/stories/s/inwp-fmhz (portal FAQ, `cftc_portal_faq.md`).
- https://dev.socrata.com/docs/app-tokens.html (`socrata_apptokens.md`).
- https://www.tylertech.com/terms/data-insights-terms-of-service. It renders Tyler's general "Terms of Use", "Effective April 29, 2024" (`tyler_tos.md`).

(a) Automated access. The agency offers it:
> "The Public Reporting Environment allows users to download data for user-selected reporting dates and for selected groups of contract markets. Additionally, the Public Reporting Environment provides users the ability to use an Application Programming Interface (API) to download data." (portal FAQ)

The portal home also says: "Details on accessing the Application Program Interfaces (API) for each data set is available on the landing page for each of the datasets above."

**Caveat on the Tyler terms.** Tyler's general Terms of Use say they apply to "online services … developed, operated and made available to you by Tyler Technologies … except where terms specific to a particular Service may apply instead". Their Restrictions on Use bar:
> "Use any computer code, data mining software, "robot," "bot," "spider," "scraper" or other automatic device, or program, algorithm or methodology having similar processes or functionality, or any manual process, to monitor or copy any of the Web pages, data or content found or accessed through the Services;"

The same document also says: "You may not obtain or attempt to obtain any materials or information through any means not intentionally made available or provided for through the Services."

The CFTC portal does not link these terms, and the API is a means the operator intentionally makes available. That conflict is why this verdict is conditional rather than plain ALLOWED.

(b) Storage: the data are a CFTC (federal agency) work. 17 U.S.C. §105 applies (see ledger §4 for the quote). No storage restriction was found on the pages read.

(c) Personal use: no clause found.

(d) Rate (Socrata):
> "Without an application token, we can only track usage and perform throttling based on a few simple criteria, mainly source IP address. As such, requests that aren't using an application token come from a shared pool via IP address. IP addresses that make too many requests during a given period may be subject to throttling."

> "If you are throttled for any reason, you will receive a status code `429` response"

The Socrata foundry page for 6dca-aqww notes that SODA 3.0 has "requirements for identifying API calls". Repo check: `cftc_cot.py` sends no app token.

**robots.txt** (`https://publicreporting.cftc.gov/robots.txt`): `User-agent: *` / `Crawl-delay: 1`. It disallows `/browse?…` facets, `/api/odata/` and `/api/collocate*`. `/resource/` (the repo's path) is **not** disallowed.

### Federal Reserve Board (federalreserve.gov) — ALLOWED

**Pages (read 2026-10-18):**
- https://www.federalreserve.gov/disclaimer.htm ("Last Update: August 02, 2024", `frb_disclaimer.md`).
- https://www.federalreserve.gov/datadownload/ (`frb_ddp.md`).
- https://www.federalreserve.gov/datadownload/help/default.htm (`frb_ddp_help.md`).
- https://www.federalreserve.gov/data/data-download-fred-information.htm (`frb_ddp_fred.md`).
- https://www.federalreserve.gov/feeds/feeds.htm ("Last Update: September 16, 2025", `frb_feeds.md`).

(a) Automated access. It is offered for the DDP:
> "The "Direct download for automated systems" link on the page is the URL that can be used by computer programs to retrieve the contents of the data package without actually using a browsing window. It performs the same function as clicking the "Download file" button but is presented as a URL for those who wish to automate the retrieval of data." (DDP Help, "Automated Systems")

The RSS feeds page describes feeds for "readers, or aggregators" and sets no restriction.

(b) Storage and reuse. **This clause decides the verdict.**
> "Unless otherwise indicated, information on Board's website is in the public domain and may be copied and distributed without permission. Please cite to the Board as the source of the information. For any photo, graphic, or other material that is identified as being associated with a non-Board (such as materials with a copyright or trademark) permission to copy and distribute such photo, graphic, or material must be obtained from the non-Board source." (disclaimer, "Copyright/trademark")

The page also limits framing ("does not include authority to engage in any other activities such as the "framing" of the Board's website") and use of seals and logos.

(c) Personal use: no separate clause.

(d) Rate: none found.

**Operational warning (not a terms issue):**
> "As part of the Board's continued effort to streamline our data offerings, **the Board plans to remove the "Build Your Package" option from the Data Download Program the week of November 9, 2026.** Historical data will remain available for download as XML files on statistical release pages."

> "The Board plans additional changes to the DDP later this year and in 2027, including removal of the preformatted data packages and the **eventual retirement of the DDP.**" (data-download-fred-information.htm, entry dated July 16, 2026)

`public_macro.rs:88` uses `datadownload/Output.aspx?rel=H10&series={package}`. The suggested replacement is FRED, which is FORBIDDEN for storage under its own terms (ledger §3). The release-page XML files are the Board-hosted fallback.

**robots.txt:** `https://www.federalreserve.gov/robots.txt` returns the site's 404 page, so there is no robots file.

### EIA (www.eia.gov) — ALLOWED

**Pages (read 2026-10-18):**
- https://www.eia.gov/about/copyrights_reuse.php (`eia_copyright.md`).
- https://www.eia.gov/opendata/terms-of-service.php ("API Terms of Service Agreement", `eia_api_tos.md`). The repo reads `dnav` HTML pages, not the API, so these API terms do not bind it. They are noted for completeness.

(b) Storage and reuse. **This clause decides the verdict.**
> "U.S. government publications are in the public domain and are not subject to copyright protection. You may use and/or distribute any of our data, files, databases, reports, graphs, charts, and other information products that are on our website or that you receive through our email distribution service. However, if you use or reproduce any of our information products, you should use an acknowledgment, which includes the publication date, such as: "Source: U.S. Energy Information Administration (Oct 2008).""

Third-party caveat, on the same page: "You may see on our website documents, illustrations, photographs, or other information resources contributed or licensed by private individuals, companies, or organizations that may be protected by U.S. and foreign copyright laws." Whether the spot-price series carry a third-party source note was **not checked**, because that would mean reading a data page.

(a) Automated access: no clause on the site pages. The API terms allow you to "search, display, analyze, retrieve, view and otherwise "get" information from EIA data".

(c) Personal use: no limit.

(d) Rate: API "Right to Limit" only ("may be subject to certain limitations on access, calls, or use"). No number is given.

**robots.txt** (`https://www.eia.gov/robots.txt`): `User-agent: *` / `Allow: /`, with disallows on `/_*/`, `/archive/`, `/beta/`, `/cfapps/`, `/global/`, `/dailyrpt` and others. `/dnav/` is **not** disallowed.

### ClinicalTrials.gov (NLM) — ALLOWED (provisional)

**Not read:** https://clinicaltrials.gov/about-site/terms-conditions. Moli rendered only the site's glossary drawer, not the page body. Markdown dump, innerText eval with a 15 s wait, a no-JS HTML dump and a screenshot (0 bytes) all failed. `/data-api/api` and `/about-site/disclaimer` behaved the same way. CT.gov's own terms and API rate notes are therefore **unverified**.

**Page read instead:** https://www.nlm.nih.gov/web_policies.html ("NLM Web Policies", `nlm_policies.txt`). ClinicalTrials.gov is an NLM site.

(b) Reuse:
> "Attribution and Rights for Government Works: Works produced by the U.S. government are not subject to copyright protection in the United States. Any such works found on National Library of Medicine (NLM) Web sites may be freely used or reproduced without permission in the U.S. Please acknowledge NLM as the source of the information by including the phrase "Courtesy of the National Library of Medicine" or "Source: National Library of Medicine.""

> "User Responsibility: It is your responsibility to determine and satisfy copyright or other use restrictions when using materials that are not in the public domain."

Study records are submitted by sponsors. Whether every field is a "government work" was not settled on the pages read.

(a), (c) and (d): no CT.gov-specific clause was read.

**robots.txt** (`https://clinicaltrials.gov/robots.txt`): `User-agent: *` / `Disallow: /api/` / `Allow: /api/int/` / `Allow: /api/seo/` / `Disallow: /search?` / `Crawl-delay: 1`. The repo's path `/api/v2/studies` falls under `Disallow: /api/`. robots.txt addresses crawlers, and the API is a published programmatic interface. Still, this is why the verdict is provisional.

### openFDA (api.fda.gov) — ALLOWED (conditional)

**Pages (read 2026-10-18):**
- https://open.fda.gov/terms/ (`openfda_terms.md`).
- https://open.fda.gov/license/ ("Last modified: May 27, 2014", `openfda_license.md`).
- https://open.fda.gov/apis/authentication/ (`openfda_auth.md`).

(b) Reuse. **This clause decides the verdict.**
> "Unless otherwise noted, the content, data, documentation, code, and related materials on openFDA is public domain and made available with a Creative Commons CC0 1.0 Universal dedication. In short, FDA waives all rights to the work worldwide under copyright law, including all related and neighboring rights, to the extent allowed by law. You can copy, modify, distribute, and perform the work, even for commercial purposes, all without asking permission."

Exception: "Works where CC0 do not apply will be clearly marked by a warning in the relevant documentation". The GMDN® content (device nomenclature) needs a license for commercial extraction. The repo uses `drug/drugsfda`, not device data.

(a) Automated access: the service exists for machine access, "some of its public data in machine-readable format through openFDA".

(d) Rate:
> "**With no API key:** 240 requests per minute, per IP address. 1,000 requests per day, per IP address."
> "**With an API key:** 240 requests per minute, per key. 120,000 requests per day, per key."

The same page says "An API key is required to make calls to the openFDA API". The no-key tier is still listed. Repo check: no `api_key` was found in `official_records.rs` or `official_sector_data.py`, so the 1,000/day per-IP tier applies.

**robots.txt:** `https://api.fda.gov/robots.txt` returns 404. `https://open.fda.gov/robots.txt` returns 403 AccessDenied (curl and Moli).

### USAspending (api.usaspending.gov) — UNCLEAR

**Pages (read 2026-10-18):**
- https://www.usaspending.gov/about (`usasp_about.md`).
- https://www.usaspending.gov/db_info (`usasp_dbinfo.txt`).
- https://api.usaspending.gov/ (`usasp_api_home.md`).

(b) Licensing:
> "The data on this site is available to copy, adapt, redistribute, or otherwise use for non-commercial or for commercial purposes, subject to the Limitation on Permissible Use of Dun & Bradstreet, Inc. Data noted on the homepage." (about, "Licensing")

(a) Automated access. **This clause makes it UNCLEAR.** From "Limitation on Permissible Use of Dun & Bradstreet, Inc. Data":
> "D&B hereby grants you, the user, a license for a limited, non-exclusive use of D&B data within the limitations set forth herein. By using this website you agree that you shall not use D&B Open Data without giving written attribution to the source of such data (i.e., D&B) and shall not access, use or disseminate D&B Open Data in bulk, (i.e., in amounts sufficient for use as an original source or as a substitute for the product and/or service being licensed hereunder)."

> "Except for data elements identified above as D&B Open Data, under no circumstances are you authorized to use any other D&B data for commercial, resale or marketing purposes (e.g., identifying, quantifying, segmenting and/or analyzing customers and prospective customers). Systematic access (electronic harvesting) or extraction of content from the website, including the use of "bots" or "spiders", is prohibited."

"D&B Open Data" is defined as "Business Name, Street Address, City Name, …". The API home page offers the API for public access ("The USAspending API … allows the public to access comprehensive U.S. government spending data"). Two things are unclear: whether the bot ban covers all site content or only D&B data, and whether the API counts as "the website". The repo requests and stores `"Recipient Name"` (`official_records.rs:498`), which is a D&B Open Data business-name element.

(c) Personal use: no separate clause.

(d) Rate: none found on the pages read.

**robots.txt:** `https://www.usaspending.gov/robots.txt` has `User-agent: *` / `Disallow: /*.php*` / `Disallow: /*?*`. `https://api.usaspending.gov/robots.txt` returns 404.

### BLS (www.bls.gov, api.bls.gov) — ALLOWED (conditional)

**Pages (read 2026-10-18):**
- https://www.bls.gov/opub/copyright-information.htm (`bls_copyright.md`).
- https://www.bls.gov/developers/termsOfService.htm (`bls_api_tos.md`).
- https://www.bls.gov/developers/api_faqs.htm (`bls_api_faqs.md`).
- https://www.bls.gov/bls/api_features.htm (`bls_api_features.md`).

(b) Reuse. **This clause decides the verdict.**
> "The Bureau of Labor Statistics (BLS) is a Federal government agency and everything that we publish, both in hard copy and electronically, is in the public domain, except for previously copyrighted photographs and illustrations. You are free to use our public domain material without specific permission, although we do ask that you cite the Bureau of Labor Statistics as the source."

API terms: "Data accessed through BLS.gov do not, and should not, include controls over its end use." Also: "Users of the public API should cite the date that data were accessed or retrieved using the API. Users must clearly state that "BLS.gov cannot vouch for the data or analyses derived from these data after the data have been retrieved from BLS.gov.""

(a) Automated access: "The BLS **Public Data API** does not require registration and is open for public use."

(d) Rate (API FAQ table, Version 1.0 Unregistered):
> "Daily query limit | 500 | 25"
> "Series per query limit | 50 | 25"
> "Request rate limit | 50 requests per 10 seconds | 50 requests per 10 seconds"
> "Registered users may request up to 500 queries daily. Unregistered users may request up to 25 queries daily."

The repo uses v1 (`official_macro_releases.py:29`) with no registration key, so 25 queries per day applies.

**robots.txt:**
- `https://www.bls.gov/robots.txt` (curl 403, read with Moli): `User-agent:*` disallows `/scripts`, `/crs`, `/_private`, `/iisadmin`, `/srchadm`, `/advisory/members/`, `/idcf` and `/*print*`. `/schedule/news_release/bls.ics` is not disallowed for `*`.
- `https://api.bls.gov/robots.txt`: `User-agent: *` / `Disallow: /`. That is a crawler directive on the API host. BLS's own pages invite public API use.

### BEA (apps.bea.gov) — ALLOWED

**Pages (read 2026-10-18):**
- https://www.bea.gov/about/policies-and-information/linking (`bea_linking.md`).
- https://apps.bea.gov/API/_pdf/bea_api_tos.pdf ("BEA API Terms of Service Agreement", 2 pages, `bea_api_tos.pdf`).
- https://apps.bea.gov/API/signup/ (`bea_api_signup.md`).
- https://www.bea.gov/help/terms-of-service returned "The Page You Requested Was Not Found".

(b) Reuse. **This clause decides the verdict.**
> "Organizations are free to link to the BEA Web site (www.bea.gov), and unless stated otherwise, the information posted on the BEA Web site is in the public domain and may be used or reproduced without specific permission. A citation such as "Source: U.S. Bureau of Economic Analysis" would be appreciated."

(a) Automated access. API terms: "You may use the BEA API to develop a service or service to search, display, analyze, retrieve, view and otherwise "get" information from BEA data." The repo reads the static `/API/signup/release_dates.json` without a key, which is arguably not the keyed API.

API attribution, if applicable: "All services, which utilize or access the API, should display the following notice prominently within the application: "This product uses the Bureau of Economic Analysis (BEA) Data API but is not endorsed or certified by BEA.""

(d) Rate: API "Right to Limit" only. No number is given on the pages read.

**robots.txt** (`https://apps.bea.gov/robots.txt`): `User-agent: *` / `Disallow: /` with `Allow: /api/` and `Allow: /API/`. The repo's path is allowed.

### Federal Reserve Bank of Cleveland (clevelandfed.org) — UNCLEAR

**Page:** https://www.clevelandfed.org/privacy ("Privacy and Terms of Use", no date shown), read 2026-10-18 and saved as `clev_privacy.md`. The footer has only "Privacy Policy". `https://www.clevelandfed.org/terms-of-use` returns "Page not found".

Scope:
> "This Privacy Policy and Terms of Use (collectively, "Policy") apply to the Website owned and operated by the Bank (www.clevelandfed.org)."

> "By using this Website or the Content available on or through it, you acknowledge and agree to the terms and conditions set forth herein."

(c) Personal use. **This clause makes it UNCLEAR.**
> "As a user, you are authorized to reproduce Federal Reserve Bank of Cleveland publications, or portions thereof, appearing on the Bank's Website without limitation as to number so long as both of the following apply:
> - The information is used for noncommercial, personal, or educational purposes only (*i.e.*, not for private gain)
> - The information is appropriately credited to the Federal Reserve Bank of Cleveland and/or the respective publication"

(a) Automated access. There is no robot or scraping clause. One monitoring sentence:
> "The Bank monitors the use of its Website to identify any unauthorized attempts to upload or change information, to defeat or circumvent security measures, or to use its Website or its Content for anything other than their intended purposes."

(b) Storage: no clause beyond (c).

Why UNCLEAR: personal and noncommercial use is allowed, but the clause adds "not for private gain". A personal trading desk that uses the nowcast to inform trades could be read as private gain. Display-only use on the desk is closer to personal use.

**robots.txt** (`https://www.clevelandfed.org/robots.txt`): `User-agent: *` / `Disallow: /errors/*`. The nowcast JSON path `/-/media/files/webcharts/inflationnowcasting/` is not disallowed.

### Treasury and FRED (already in the ledger) — callers only
- Treasury (ALLOWED, ledger §4): `rust/stock-filings/src/treasury.rs:60` (daily-treasury-rates.csv). Job: open_data us_treasury, phase only, with no task registered on this PC.
- FRED (FORBIDDEN, ledger §3), new caller: `rust/stock-host/src/desk_collect/us_market_brief.rs:66`, `FRED_RELEASE_DATES_URL = "https://api.stlouisfed.org/fred/releases/dates"`. Job: desk-collect (deploy-20261006.ps1:431, every minute; no task registered on this PC). The FRED API terms in ledger §3 bar "(l) Use the FRED® API in connection with storing, caching, or archiving". Reading release *dates* is metadata, but the prohibition is not limited to observations.

## C. Commercial sources (group 1)

### Yahoo Finance — FORBIDDEN

**Terms page:** the finance.yahoo.com footer link "Terms" points to https://guce.yahoo.com/terms?locale=en-US. That URL resolves to **https://legal.yahoo.com/us/en/yahoo/terms/otos/index.html** ("Yahoo Terms of Service", "*Last updated: 4 August 2026*"). Read 2026-10-18. The page says "Yahoo Finance … is provided by Yahoo Finance LLC" (applicable entity, §14.2). Saved: `dl\c1\yahoo_terms_guce.md`, `dl\c1\yahoo_footer_links.txt`.

(a) Automated access. This clause decides the verdict. It is §2 "Using the Services", item 4 "Member conduct", sub-item 9, which is the "§4 item 9" the lead cited. The page's ordered-list numbering is "2. … 4. Member conduct … 9.".
> "You agree not to use the Services in any manner that violates these Terms or our Community Guidelines (or assist, facilitate, or support others in doing so), including to: … 9. access or collect data, or attempt to access or collect data, from our Services using any automated means, devices, programs, algorithms or methodologies, including but not limited to robots, spiders, scrapers, data mining tools, or data gathering or extraction tools, for any purpose without our express, prior permission."

> §2.5 "Use of Services": "You must not misuse or interfere with the Services or try to access them using a method other than the interface and the instructions that we provide. … Unless otherwise expressly stated, you may not access or reuse the Services, or any portion thereof, for any commercial purpose."

(b) Storage and database:
> §2.4 sub-item 10: "use any material or content from, including without limitation any data, (a) to create any database, archive, mobile application, data feed, widget or any other aggregated data source that competes with or constitutes a material substitute for the Services …"

(c) Personal use. No personal-use grant for data was found. On APIs:
> §2.9 "Software License": "we grant you a personal, royalty-free, non-transferable, non-assignable, revocable, and non-exclusive license to use the software and APIs we may provide to you as part of the Services. This license is for the sole purpose of enabling you to use and enjoy the benefit of the Services we provide, in the manner permitted by these Terms …"

No separate developer or API terms for the `query1` chart endpoint were found on this page. The API license above does not lift sub-item 9.

(d) Rate or fair access:
> §2.13 "Anti-Abuse Policy": "You may not in connection with the Services engage in commercial activity on non-commercial properties or apps or high volume activity without our prior written consent."

**robots.txt** (curl, 2026-10-18):
- `https://query1.finance.yahoo.com/robots.txt` = `User-agent: *` / `Disallow: /` (saved `dl\c1\yahoo_query1_robots.txt`). The chart path the repo calls is disallowed.
- `https://finance.yahoo.com/robots.txt` lists many named AI bots (including anthropic-ai and ClaudeBot) for separate rules (saved `dl\c1\yahoo_finance_robots.txt`).

### Tiingo — FORBIDDEN on the Starter (free) plan; ALLOWED only while a paid plan is active

**Terms page:** https://www.tiingo.com/tos (the homepage footer link "Terms of Service"; https://www.tiingo.com/about/terms returns "Not Found"). The page header reads "Effective Date: January 16th, 2022" and "Last Updated Date: October 6th, 2026". Read 2026-10-18. Saved: `dl\c1\tiingo_tos.md`, `dl\c1\tiingo_pricing.md` (https://www.tiingo.com/about/pricing).

(a) Automated access. The API is the sanctioned automated channel (§7.3). The website conduct list (§5.3) also bars bots on "Company Properties":
> "6. Make any automated use of Company Properties, or take any action that imposes or may impose (in Company's sole discretion) an unreasonable or disproportionately large load on the infrastructure for Company Properties;"
> "2. Systematically retrieve data or other content from our Company Properties to create or compile, directly or indirectly, in single or multiple downloads, a collection, compilation, database, directory or the like, whether by manual methods, through the use of bots, crawlers, spiders, or otherwise;"

(b) Storage, §1.6. **This clause decides the verdict.**
> "(a) Starter Plans and Trial Plans. If you use a Starter Plan or any free or paid trial plan (each, a "Trial Plan"), you may not write, save, archive, back up, or otherwise retain Tiingo Data in any persistent or durable storage. You may process Tiingo Data only transiently in volatile memory or in a temporary, non-persistent cache, and only to complete the calculation or operation for which the Tiingo Data was obtained. … This prohibition applies to all storage systems owned, leased, or controlled by you or operated on your behalf, including local devices, databases, object stores, file systems, logs, queues, archives, backups, and disaster-recovery systems. The same limits apply to Derived Products …"

> "(b) Paid Plans. While an eligible paid subscription plan other than a Starter Plan or Trial Plan (a "Paid Plan") remains active, you may persist Tiingo Data in storage solely to the extent permitted by that Paid Plan and these Terms. Upon the expiration, cancellation, or termination of the Paid Plan, or a downgrade to a Starter Plan or Trial Plan, you must promptly and permanently delete all Tiingo Data from every system owned, leased, or controlled by you …"

§1.6(c) also says that using Tiingo data "to validate, reconcile, or confirm another dataset" counts as a substitute for Tiingo Data, and that when deletion is required "you must delete both the Tiingo Data and the validated dataset".

(c) Personal or internal use:
> §7.3: "All data via the API is for internal consumption only. If you are an individual, you may sign up for an Individual plan … Redistribution is only available upon special request and permission, and comes with additional fees."

The pricing page says: "Internal use means you may only use the data for your own personal use and you may not display or share the data with another person or organization".

(d) Rate limits. Pricing page, Starter vs Power: "Max Requests Per Hour 50 / 10,000", "Max Requests Per Day 1000 / 100,000", "Unique Symbols per Month 500 / 110,327". §7.3 adds: "the API limits posted … are approximations and Company may reduce, add, or remove limits at any time".

**Which plan the desk is on was not checked** (env and key files were not opened). One inference from code, not a fact: backfill_corporate_actions.py:161 paces calls at "기본 75초 = 시간 50 한도 안", which is the Starter plan's 50-requests-per-hour limit. That points to Starter, and on Starter every stored `tiingo_actions` row in the lake is barred by §1.6(a).

**robots.txt:** not read. This is an API on api.tiingo.com, and the terms settle the verdict.

### Finnhub — ALLOWED (conditional)

**Terms page:** https://finnhub.io/terms-of-service ("Terms of Service - Finnhub Stock API"). No date is shown. Read 2026-10-18. Saved: `dl\c1\finnhub_tos.md`, `dl\c1\finnhub_pricing.md`. Note: finnhub.io/robots.txt has `Disallow: /terms-of-service`, and the page was read once as a terms check.

(a) Automated access: no clause bars automated access. The service is an API.

(b) Storage:
> "**All data must be deleted should your subscription to that data ends.**"

(c) Personal use and redistribution:
> "You hereby agree to not redistribute or share access to data or derived results from the data obtained from Finnhub with anyone or any 3rd party without written approval from Finnhub. All plan listed on Finnhub website is strictly for personal use unless explicitly stated otherwise. Personal plan can't be used by any business even internally without a written approval."

You do not qualify for personal plans if, among other things: "You are securities professional (registered with FINRA, SEC, CFTC or relevant regulatory bodies)" or "You are using this data for your business".

(d) Rate limits:
> "There is a 30 API calls/second limit on top of all plan's limit"

The pricing page lists the Free plan as "Personal Use. Terms apply" and "60 API calls/minute".

Condition for ALLOWED: personal (non-business) use only, no sharing of data or derived results, stay under 60 calls per minute on the free tier, and delete the data if the subscription ends.

**robots.txt** (`https://finnhub.io/robots.txt`): `User-agent: *` / `Disallow: /terms-of-service` / `Disallow: /faq` / `Allow: /`.

### Alpha Vantage — ALLOWED (conditional)

**Terms page:** https://www.alphavantage.co/terms_of_service/ is a 4-page PDF (156,583 B), saved raw as `dl\c1\av_tos.pdf` and read page by page. No date is shown. Read 2026-10-18. The support page is https://www.alphavantage.co/support/ (`dl\c1\av_support.md`).

(a) Automated access: none found. The platform is defined to include the "application programming interface", and §4 "Use Restrictions" bars only reverse engineering.

(b) Storage: none found.

(c) Personal use, §2(a). **This clause decides the verdict.**
> "Alpha Vantage grants the right to install, use, access, display and run the software on any computer or mobile device, where applicable, that you own or control, for personal, non-commercial use, unless you and Alpha Vantage have agreed otherwise in writing … Usage falls under "commercial use" if any of the following criteria apply to you: i. You intend to use the Alpha Vantage Platform for any purpose that goes beyond investment analysis, research, testing, monitoring, and any other activities that are private and individual in nature ii. You are using the Alpha Vantage Platform as or on behalf of a corporation, firm, partnership, trust or any other association and not as an individual. iii. You plan to use or provide information accessed through the Alpha Vantage Platform as part of any type of commercial activity that allows individuals or entities other than User to access information directly or indirectly …"

> §20: "Economic Indicators APIs and Commodities APIs use the FRED® API … By using our Economic Indicators APIs and/or Commodities APIs, you agree to be bound by the FRED® API Terms of Use". The repo calls only `EARNINGS_ESTIMATES` (av_estimates.py:47), so §20 does not reach it. Using the economic-indicator functions would pull in FRED's storage ban (ledger §3).

(d) Rate limits. Support page:
> "We are pleased to provide free stock API service covering the majority of our datasets for 25 API requests per day and unlimited API requests for verified open-source or educational projects."

**robots.txt:** `https://www.alphavantage.co/robots.txt` returns **404** (none).

### Massive — UNCLEAR

**Terms pages** (read 2026-10-18):
- https://massive.com/terms (index; saved `dl\c1\massive_terms.md`): "The Massive for Individuals Terms of Service apply to your personal, individual, and non-business use of any service or product labeled for "Individual Use"."
- https://massive.com/legal/individuals-terms-of-service ("Last Updated: July 18, 2025"; `dl\c1\massive_individuals_tos.md`).
- https://massive.com/legal/market-data-terms-of-service ("Last Updated: August 28, 2025"; `dl\c1\massive_market_data_tos.md`).
- Pricing page: `dl\c1\massive_pricing.md`.

(a) Automated access: no ban. The Individuals Terms cover "its application programming interfaces ("APIs")". §6.1(f) bars only interference and "overburdening".

(b) Storage:
> Market Data Terms §8: "if the Agreement or your account are terminated, restricted, or suspended for any reason, you agree to cease all use of the Market Data and delete all Market Data in your possession."

This implies possession is allowed while the account is open. Individuals Terms §6.1(d)(iii) bars "making unauthorized copies of any content made available on or through the Services".

(c) Personal use:
> Market Data Terms §1: "Massive hereby grants you a nonexclusive, nontransferable, non-sublicensable, revocable, limited license to use Market Data exclusively for your personal, non-business, and non-commercial purposes. For the avoidance of doubt, you may not use the Market Data for any business or commercial purpose, and you may not use the Market Data to build an application intended for use by end users other than you."

The source of the ambiguity, Market Data Terms §5:
> "Absent prior express written consent from Massive or to the extent permitted by an agreement with a Third Party Provider, you may not: … (d) Use Market Data for non-display use or to create derivative works (including, without limitation, any index, indicative value, net asset value, investment product, financial contract, … settlement value or investment strategy) based on the Market Data unless you are licensed to do so;"

(d) Rate limits. The pricing page lists "Stocks Basic": "5 API Calls / Minute", "2 Years Historical Data".

Why UNCLEAR: personal storage is implied and automation is not banned. But "non-display use" (machine consumption without display) and "investment strategy" derivatives need a license. The desk feeds Massive corporate actions into an automated lake and bot.

**robots.txt:**
- `https://massive.com/robots.txt` = sitemaps plus `User-agent: *` with no Disallow.
- `https://api.massive.com/robots.txt` = 404.

### CNN (Fear & Greed JSON) — UNCLEAR

**Terms page:** https://www.cnn.com/terms ("These Terms of Use were last updated on May 12, 2025."; footer link from https://www.cnn.com/markets/fear-and-greed). Read 2026-10-18. Saved `dl\c1\cnn_terms.md`. Scope:
> "the current and future online and mobile websites, platforms, services, applications, and networks owned or operated by Cable News Network, Inc. ("CNN"), including without limitation, CNN.com … and/or for which CNN currently or in the future provides services and/or technology (the "Site" or "Sites")."

The dataviz JSON serves the CNN Fear & Greed page, so it falls within "Sites" (inference).

(a) Automated access. No anti-scraping clause was found. The only automation clauses cover User Content: "You agree not to use any service, technology or automated system to artificially inflate the page views …" and "… to post more User Content than an individual could upload in a given period of time."

(b) and (c) Storage and personal use, §3 "Copyright Ownership". **This clause decides the verdict.**
> "You may not modify, publish, transmit, participate in the transfer or sale, create derivative works, or in any way exploit, any of the content, in whole or in part. You may download copyrighted material for your personal use only. Except as otherwise expressly permitted under copyright law, no copying, redistribution, retransmission, publication or commercial exploitation of downloaded material will be permitted without the express permission of CNN and the copyright owner."

> "You agree not to reproduce, duplicate, copy, sell, resell or exploit for any commercial purpose, any portion of the Site, use the Site, or access to the Site."

(d) Rate limits: none found.

Why UNCLEAR: a personal download is allowed and automation is not banned. But "no copying … of downloaded material" and "in any way exploit" leave a daily accumulating series in doubt, and the index is CNN's own derived work.

**robots.txt:**
- `https://www.cnn.com/robots.txt` 302-redirects to `https://edition.cnn.com/robots.txt`. Its `User-agent: *` block includes `Disallow: /api/` (saved `dl\c1\cnn_robots.txt`).
- `https://production.dataviz.cnn.io/robots.txt` = 404.

### Nasdaq.com screener (api.nasdaq.com) — FORBIDDEN

**Terms page:** https://www.nasdaq.com/legal ("Nasdaq Legal Information", "Last Updated: May 11, 2026"; footer link "Legal" on the screener page). Read 2026-10-18. Saved `dl\c1\nasdaq_legal.md`. Scope: "any Nasdaq page, part or component of the website or services, including https://www.nasdaq.com (collectively, the "Services")".

(a) Automated access. **This clause decides the verdict.**
> "To use our Services you must: … Not access or use the Service, or any process, whether automated or manual, to capture data or content from the Service or circumvent any mechanisms for preventing the unauthorized reproduction or distribution of the Service for any reason;"

(b) Storage:
> "You may not copy, reproduce, transmit, display, perform, distribute, rent, sublicense, alter, store for subsequent use, create any derivative works from, offer products or services based on, or otherwise use in whole or in part in any manner the Content without the prior written consent of Nasdaq."

> "You agree not to use, copy, or extract any part of the Content … for the purpose of training, coding or development of artificial intelligence systems, machine learning models, or any other form of data analysis software without Nasdaq's express written permission, including, but not limited to, scraping, data mining, and the use of any automated or manual process to capture or compile content for the purposes mentioned above."

(c) Personal use:
> "Nasdaq grants you a personal, limited, revocable, non-exclusive, non-assignable, non-sublicensable and non-transferable license to use the Services solely for your personal, non-commercial use. Except as expressly authorized by Nasdaq, you agree not to sell, copy, distribute, or create derivative works based on the Services, in whole or in part."

(d) Rate limits: none found.

**robots.txt** (`https://api.nasdaq.com/robots.txt`, curl):
> "# This robots.txt file disallows all web crawlers from indexing any pages / # in this API application to prevent search engine indexing of API endpoints" / `User-agent: *` / `Disallow: /`

### nasdaqtrader.com symbol directory — FORBIDDEN beyond one personal copy

**Terms page:** https://www.nasdaqtrader.com/Trader.aspx?id=CopyDisclaimMain ("Copyright, Trademarks and Disclaimers": "PLEASE READ THE TERMS CONTAINED BELOW, BY USING NASDAQTRADER.COM YOU AGREE TO THE FOLLOWING TERMS"). No date is shown. Read 2026-10-18. Saved `dl\c1\nasdaqtrader_copyright.md`. The definitions page https://www.nasdaqtrader.com/trader.aspx?id=symboldirdefs (`dl\c1\nasdaqtrader_symdirdefs.md`) says: "The symbol directory files are updated periodically through-out each day." It lists the FTP directory `ftp://ftp.nasdaqtrader.com/symboldirectory` and carries no separate license.

(a) Automated access: no clause found.

(b) and (c) Storage and personal use. **This clause decides the verdict.**
> "The works of authorship contained in this world wide website, including but not limited to all design, text and images (collectively, the "Content"), are owned, except as otherwise expressly stated, by The Nasdaq, Inc. or one of its affiliates, and may not be copied, reproduced, transmitted, displayed, performed, distributed, rented, sublicensed, altered, stored for subsequent use or otherwise used in whole or in part in any manner without the prior written consent of Nasdaq, except to the extent that such use constitutes "fair use" of the Content under the Copyright Act of 1976 (17 U.S.C. §107), as amended, and except for one temporary copy in a single computer's memory and one unaltered permanent copy to be used by the viewer for personal and non-commercial use only. … Except as portions of this website may specific allow by separate agreement, any other use of the Content contained in this site requires the prior written consent of Nasdaq and may require a fee."

(d) Rate limits: none found.

Application (inference):
- `archive_us_identity` keeps a dated copy every day. That is many permanent copies, which goes beyond "one unaltered permanent copy" → barred without consent.
- `nasdaq_universe.py` keeps a same-day cache, which can fit the one-copy exception only if old copies are not retained.
- Caveat: "Content" names "design, text and images". Whether a factual symbol list is protected Content is not settled by the page.

**robots.txt:** `https://www.nasdaqtrader.com/robots.txt` 302-redirects to a "File Not Found" page. There is no robots file.

### FINRA — FORBIDDEN as called; ALLOWED through the Query API with a Public credential

**Terms pages** (read 2026-10-18):
- https://www.finra.org/terms-of-use (`dl\c1\finra_terms_of_use.md`). No date is shown.
- https://developer.finra.org/finra-api-terms-service ("LAST UPDATED ON MARCH 19, 2026"; `dl\c1\finra_api_tos.md`).
- https://developer.finra.org/specific-terms-equity-data ("last updated on December 20, 2022"; `dl\c1\finra_specific_terms_equity.md`).
- https://developer.finra.org/docs (`dl\c1\finra_developer_docs.md`).

The cdn.finra.org files are linked from finra.org pages, for example https://www.finra.org/finra-data/browse-catalog/short-sale-volume-data/daily-short-sale-volume-files (`dl\c1\finra_regsho_files_page.md`) → `https://cdn.finra.org/equity/regsho/daily/CNMSshvol20261016.txt`. So they are "content" of the FINRA Website: "The use of the FINRA.ORG site, including all of its content ("FINRA Website") …".

(a) Automated access, website terms "Restrictions". **These clauses decide the verdict.**
> "In no case may you: … d. develop or create a database of data using the FINRA Website, except as expressly permitted by any other terms of use on the FINRA Website; e. use any process to monitor or copy the FINRA Website in bulk, or use any data mining, scraping or harvesting tools (including robots), or any similar data-gathering or extraction tools; f. use any device, software, or routine to bypass any software or hardware that limits the volume or frequency of requests for the FINRA Website;"

API terms §3.4:
> "Developer shall access the Licensed APIs and the Licensed Data solely using access credentials provided to Developer by FINRA ("Access Credentials")."

The repo calls `api.finra.org/partitions/...` with no credentials (finra_short.py:15 docstring: "no credentials") and downloads the cdn files directly.

(b) Storage. Website terms, Copyright (b): works of authorship "may not be copied, reproduced, … stored for subsequent use, or otherwise used in whole or in part in any manner without FINRA's prior written consent, except to the extent that such use constitutes "fair use" …".

Equity Specific Terms (the permitted route): "6. Data Retention. Not applicable." and "2.4 Derivative Data/Resultant Data. Developer is permitted to create derivative data and Resultant Data."

(c) Personal use:
- Website terms: "the content and material provided through the FINRA Website shall be used ONLY for your own non-commercial personal or professional use."
- Equity Specific Terms: "1.2 Permitted Developers. The Equity Data may only be accessed and used by Developers with valid Access Credentials for the Query API of the following types: Public, Firm or Organization." and "2.2 Internal Use. Developer and its Authorized Users may access and use the Equity Data only for Developer's non-commercial personal or professional use."
- The docs list "Consolidated Short Interest" and "Reg SHO Daily Short Sale Volume" under the `otcMarket` group, with "API Credential Types: Public, Firm, Organization". The docs say: "The Public Credential Type can be provisioned by Firm, Organization, and Individual Users who have access to the API Console."

(d) Rate limits:
> developer docs, "Request Throttling": "1. Synchronous requests: **1200 requests per minute per IP address**. 2. Asynchronous requests: **20 requests per minute per dataset per API account**"

> website terms (g): no "voluminous, excessive, or repetitive requests for data".

Practical reading (inference): the same short-interest and Reg SHO data are licensed for personal use, with derivatives allowed and no retention limit, when fetched through the Query API with a Public credential. The current CDN download plus uncredentialed API path falls under the website ban on databases and robots.

**robots.txt:**
- `https://cdn.finra.org/robots.txt` = 403 AccessDenied (none).
- `https://api.finra.org/robots.txt` = 404.
- `https://www.finra.org/robots.txt` = 200 (CSS, JS and image allow rules; saved `dl\c1\finra_robots_www.finra.org.txt`).

### AAII sentiment survey — UNCLEAR

**Terms page:** https://www.aaii.com/privacy/tos ("AAII Terms of Use & Conditions of Sale"; footer link "Terms of Service" on /sentimentsurvey). No date is shown. Read 2026-10-18 via Moli; the page loaded. Saved `dl\c1\aaii_tos.md`.

(a) Automated access: no clause found. Sections are 1 Agreement, 2 Account Registration, 3 Premium Services, 4 Trial Terms, 5 Cancellation, 6 Conduct, 7 Disclaimer.

(b) and (c) Storage and personal use. The only copy restriction is in §6 "Conduct" and concerns the paid newsletters:
> "Stock Superstars Report, AAII Dividend Investing, AAII Growth Investing, AAII Retirement Investing and VMQ Stocks are private email newsletter and web services. No part of the contents of the website or newsletter may be copied or forwarded to anyone else; the sole exception is a one-time forwarding to inform others of this service."

(d) Rate limits: none found.

**Could not read:**
- https://www.aaii.com/privacy/disclaimer. The first Moli fetch returned an empty page. The retry returned "Request unsuccessful. Incapsula incident ID: …".
- https://www.aaii.com/sentimentsurvey as markdown (81 B, blocked).

Why UNCLEAR: there is no ban on automated reading or storage, but the copy sentence ("the contents of the website") is broad, and the Disclaimer page, which may carry the copyright terms, is unread.

**robots.txt** (`https://www.aaii.com/robots.txt`): curl got the Incapsula 403; Moli read it (`dl\c1\aaii_robots_moli.txt`). `User-agent: *` disallows many paths (for example `/sentimentsurvey/articlethankyouhubspot`, `/downloads/`, `/files/*`). `/sentimentsurvey/sent_results` is **not** disallowed. `SemrushBot` has `Crawl-delay: 7`.

### State Street SPDR (ssga.com) — UNCLEAR (carried)

No new read; the verdict and quotes are in the existing ledger §2d. Callers: stockbot/markets/us/sources/spdr_sector_holdings.py:88 (host allowlist :91). It is imported by scripts/ops/data_jobs/sector_etf_holdings.py:200. The registered task STOCK Ref sector_etf KR runs `--market KR`. No US task for this path is registered on this PC.

## D. Commercial sources (group 2)

### LuxAlgo market-trackers-data (GitHub) — ALLOWED

**What the repo calls:** `raw.githubusercontent.com/LuxAlgo/market-trackers-data/main/…` daily delta files and `api.github.com/repos/LuxAlgo/market-trackers-data/commits` (python/stockbot_io/providers/us/market_trackers.py:62-64). Task STOCK Data open_data us_trackers.

**Data license:** repo page https://github.com/LuxAlgo/market-trackers-data (README "License" section, read 2026-10-18; saved `gh_repo.md`). The sidebar shows "CC0-1.0 license", and https://github.com/LuxAlgo/market-trackers-data/blob/main/LICENSE is the CC0 1.0 Universal text (`gh_license.md`).
> "The data in this repository is dedicated to the public domain under [CC0 1.0 Universal](/LuxAlgo/market-trackers-data/blob/main/LICENSE). The underlying records are US-government public records; the normalized form stays as unencumbered as its sources. Use it for anything, commercial or not, no attribution required, though a link back helps others find fresh data."

The README also invites machine use: "No API keys, no accounts, no paywall: one URL per file."

**Host terms:** GitHub Terms of Service, https://docs.github.com/en/site-policy/github-terms/github-terms-of-service ("Effective date: April 27, 2026"; `gh_tos.md`). GitHub Acceptable Use Policies, https://docs.github.com/en/site-policy/acceptable-use-policies/github-acceptable-use-policies (`gh_aup.md`).

(a) Automated access.
- ToS D.8 "Public Repositories and Lawful Access". **This clause decides the verdict, together with CC0.**
  > "By choosing to contribute Content to a public repository, you are choosing to and directing us to make such Content accessible to everyone on the internet. Unless specifically set forth herein, these Terms do not restrict lawful access to or use of the contents of public repositories by third parties, or by GitHub or its Affiliates."
- AUP §4 bars only excess: "using our servers for any form of excessive automated bulk activity, to place undue burden on our servers through automated means".
- AUP §7 defines scraping: "Scraping refers to extracting information from our Service via an automated process, such as a bot or webcrawler. Scraping does not refer to the collection of information through our API." The same section lists allowed uses of scraped information ("Researchers may use public, non-personal information … only if any publications resulting from that research are open access"; "Archivists may use public information from the Service for archival purposes"). It bars spam use: "You may not use information from the Service (whether scraped, collected through our API, or obtained otherwise) for spamming purposes". The raw-file and commits-API calls fetch a CC0 data file and a commit list, not personal information.

(b) Storage: no GitHub clause bars storing public repository contents. CC0 waives copyright and database rights (LICENSE §1–2).

(c) Personal/internal use: CC0 allows any use.

(d) Rate/fair access. ToS §H "API Terms":
> "Abuse or excessively frequent requests to GitHub via the API may result in the temporary or permanent suspension of your Account's access to the API. GitHub, in our sole discretion, will determine abuse or excessive usage of the API."

AUP §9: "If we determine your bandwidth usage to be significantly excessive in relation to other users of similar features, we reserve the right to suspend your Account, throttle your file hosting, or otherwise limit your activity".

**robots.txt:**
- `https://raw.githubusercontent.com/robots.txt` and `https://api.github.com/robots.txt` both return **404**.
- `https://github.com/robots.txt` starts with "# If you would like to crawl GitHub contact us via https://support.github.com?tags=dotcom-robots". Its `User-agent: *` group allows a few paths and disallows `/account-login`, `/copilot/` and others. The repo does not fetch github.com HTML.

### Sampoq supply-chain-10k (Hugging Face) — ALLOWED

**What the repo calls:** `huggingface.co/api/datasets/SAMPOQ/supply-chain-10k` (file list) and `huggingface.co/datasets/SAMPOQ/supply-chain-10k/resolve/main/{name}` (python/stockbot_io/providers/us/relations_sources.py:69-71). The attribution string is at :71. Task STOCK Data open_data us_relations.

**Dataset card:** https://huggingface.co/datasets/SAMPOQ/supply-chain-10k, read 2026-10-18 (`hf_sampoq.md`). The metadata field reads "License: cc-by-4.0". **The Licence section decides the verdict.**
> "CC BY 4.0 — use it commercially, redistribute it, build on it. The one condition is credit: **Sampoq — [https://www.sampoq.com](https://www.sampoq.com)**"

Mirror note on the same card: "The files here are a **mirror, refreshed weekly** … Hugging Face keeps every revision, so cite a specific commit if you need byte-for-byte reproducibility".

**Host terms:** Hugging Face Terms of Service, https://huggingface.co/terms-of-service ("Effective Date: September 15, 2022"; `hf_tos.md`). No clause on robots, scraping or automated download was found. Relevant clauses:
> "When Content **contains notice of a reasonable and customary license**, (such as an open source license) such Content is intended to remain **under the terms of such license** when further accessed, distributed, or used."
> "Any Content you download, access or use from us or another User, is **at your own risk** and subject to these Terms and/or the terms accompanying such Content."

(a) Automated access: not restricted on the pages read. (b) Storage: CC BY 4.0 allows it. (c) Personal/internal use: allowed, with attribution. (d) Rate: no rate rule was found on these pages.

**Sampoq site:** https://www.sampoq.com home page (`sampoq_home.md`) links no terms of use. Its robots.txt (`https://www.sampoq.com/robots.txt`) states: "Our data is free — the open supply-chain dataset is CC BY 4.0 — and attribution is the whole of its price." It sets `Content-Signal: search=yes, ai-input=yes, ai-train=no`. The repo does not fetch sampoq.com.

**robots.txt:** `https://huggingface.co/robots.txt` is `User-agent: *` / `Allow: /`.

Condition: keep the attribution "Sampoq — https://www.sampoq.com" (the repo already carries it at relations_sources.py:71).

### Hoberg-Phillips TNIC (Dartmouth) — ALLOWED (no terms; citation requested)

**What the repo calls:** `https://hobergphillips.tuck.dartmouth.edu/idata/tnic3_data.zip` (relations_sources.py:56). Task STOCK Data open_data us_relations. The file is updated about once a year.

**Pages read 2026-10-18:**
- https://hobergphillips.tuck.dartmouth.edu/ (`hp_home.md`)
- https://hobergphillips.tuck.dartmouth.edu/industryclass.htm (`hp_industry.md`), which carries the "Download **baseline** TNIC Database" link to `idata/tnic3_data.zip`
- https://hobergphillips.tuck.dartmouth.edu/tnic_basedata.html (`hp_tnic_basedata.md`)
- the readme https://hobergphillips.tuck.dartmouth.edu/idata/Readme_tnic3.txt (`hp_readme_tnic3.txt`)

(a), (b) and (c): no license, copyright notice, terms of use or restriction was found on these pages. The only condition stated is a citation request:
> "\*\* Please cite the following two studies that provided key innovations when referring to this data:" (industryclass.htm)

The readme says it lists "the papers that should be cited when providing academic references".

Caveat (identifiers, not terms): the readme states that the firms are merged "to the CRSP/COMPUSTAT universe using the central index key (CIK) [We thank the Wharton Research Data Service (WRDS) for providing us with an expanded historical mapping of SEC CIK to COMPUSTAT gvkey…]". The `gvkey` keys come from licensed Compustat. That matters for redistribution, not for local storage.

(d) Rate: none stated.

**robots.txt:** `https://hobergphillips.tuck.dartmouth.edu/robots.txt` returns **404** (no file).

Why ALLOWED: the rule counts "not prohibited". The site offers a free direct download and asks only for citation. Note that the site also reserves nothing explicitly; this differs from Global X, which says "All rights reserved".

### Fresard-Hoberg-Phillips VTNIC (USC) — ALLOWED (no terms; citation requested)

**What the repo calls:** `https://faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/idata/VertNetwork_10gran.zip` (relations_sources.py:62). Same task as above.

**Page read:** https://faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/, read 2026-10-18 (`fhp_home.md`). The Dartmouth home page links to it as "Vertical TNIC Data (VTNIC)".

(a), (b) and (c): no license or restriction was found. The only condition:
> "\* Please cite the following paper when using this data.  Details regarding the creation and use of this data are documented in the paper."

(d): none stated.

**robots.txt:** `https://faculty.marshall.usc.edu/robots.txt` returns **404** (an IIS "File or directory not found" page).

### ForexFactory / Fair Economy calendar feed — FORBIDDEN

**What the repo calls:** `https://nfs.faireconomy.media/ff_calendar_thisweek.json` (stockbot/markets/us/sources/official_macro_releases.py:30, host allow-list :45). Runs in desk_sections (refresh_desk_market_data), task STOCK Data desk_sections.

**Terms page:** https://www.forexfactory.com/notices, the footer target of "Forex Factory Terms of Service" (/notices#tos) and "©2026" (/notices#copyright). It says "These terms were last updated February 2023." Read 2026-10-18 (`ff_notices.md`). https://www.forexfactory.com/terms is a 404 page (`ff_terms.md`).

(b) Storage and database. **These clauses decide the verdict.**
> "The Fair Economy Economic Database ("FEED") includes all data displayed on FEI's Calendar product, including events listed, event names, impact ratings, descriptions, specs, links, historic data, and other assembled data. FEED is a unique, creative, easily-identifiable compilation requiring thousands of man-hours to compile. FEED is protected by US and international database copyright law, and the copying, republication or redistribution of FEED, in part or in whole, is explicitly prohibited."

> "Unless explicitly stated otherwise, all content hosted on forexfactory.com is a copyright of Fair Economy, Inc. ("FEI"), 2004-2026. All rights are reserved. The copying, republication, or redistribution of FEI's copyrighted content - including but not limited to, forum posts, calendar schedules and specs, news mix, news comments, trader lists, and account data - is explicitly prohibited without prior written consent."

(c) Use, from the Terms of Service:
> "Users may not use content from FEI's Services unless Users obtain permission from its owner or are otherwise permitted by law."

(a) Automated access: no clause naming robots or scraping was found. The user guide (https://www.forexfactory.com/userguide, `ff_userguide.md`) has no statement licensing the JSON or XML calendar export on nfs.faireconomy.media. No first-party permission for the feed was found.

(d) Rate: none found.

**robots.txt:**
- `https://nfs.faireconomy.media/robots.txt` is `User-agent: *` / `Disallow:` with an empty value, so nothing is disallowed. robots.txt does not override the terms.
- `https://www.forexfactory.com/robots.txt`: curl got a Cloudflare 403 challenge. Moli returned only `Sitemap: https://www.forexfactory.com/sitemap-index.xml`.

Why FORBIDDEN: storing the weekly calendar JSON is "copying … of FEED, in part", which is explicitly prohibited without written consent.

### Bybit (v5 public market API) — FORBIDDEN (strict rule; see the lead note)

**What the repo calls:** `https://api.bybit.com/v5/market/instruments-info` and `/v5/market/tickers` (rust/stock-host/src/desk_collect/tokenized.rs:51,53). Keyless. This runs in desk-collect (deploy-20261006.ps1:431, every minute), which has no task registered on this PC.

**Terms:** the footer "Terms of Service" link, https://www.bybit.com/en/legal/terms-of-service/terms-of-service. To this visitor it served "BVAPO Platform Terms and Conditions", "Last updated: 2026-10-16". It is rendered from the PDF https://www.bybit.com/common-static/compliance/legal/BYBIT/865a7c292f3e8f9ef497ea2b75e119bf.pdf (`bybit_terms.pdf`, `bybit_terms.txt`): "Bybit Virtual Asset Platform Operator – L.L.C. – S.P.C … General Terms & Conditions, Last Updated: 16 October 2026". **Caveat:** this is the UAE (Abu Dhabi) entity's agreement. Other Bybit entities' terms were not served and were not read.
- Opening line of the PDF: "BY VISITING, ACCESSING OR MAKING USE OF BYBIT'S WEBSITE OR SERVICES, YOU ARE CONSENTING AND AGREEING TO BE BOUND BY THESE TERMS."

(a) Automated access, clause 6.3. **This clause drives the verdict.**
> "6.3 You shall not use the Site or Platform in any way, provide any information or content, or engage in any conduct in using the Site or Platform, that: … (k) uses any robot, spider, site search/retrieval application, or other manual or automatic device or process to download, retrieve, index, "data mine", "scrape", "harvest" or in any way reproduce or circumvent the navigational structure or presentation of the Platform or its contents;"

Clause 4.1 lists the API separately: "We do not guarantee that all or any part of the Platform or the API will be available or accessible by the User at all times."

(b) Storage and redistribution:
> "7.1 … (b) any Material, where provided, was provided for the User only and is not to be further distributed without the written consent of Bybit."

Clause 7.4 adds: "Materials, including without limitation, market data, price quotations, news and research, may be prepared by information providers that are independent of us."

(c) Personal/internal use:
> "6.1 You shall use the Site or Platform solely in compliance with these Terms, solely for your own Account or your internal business purposes."

Eligibility, clause 3.4, lists the Excluded Jurisdictions: "the United States, the Chinese Mainland, Hong Kong, Singapore, Canada, France, the United Kingdom, Dubai, North Korea, Cuba, Iran, Uzbekistan, …". South Korea is not on that list.

(d) Rate. The API docs at https://bybit-exchange.github.io/docs/v5/rate-limit (`bybit_api_ratelimit.md`) say:
> "You are allowed to send **600 requests within a 5-second window per IP** by default. This limit applies to all traffic directed to `api.bybit.com` …"

The API intro page (`bybit_api_intro.md`) has no terms-of-use clause.

**robots.txt:** `https://api.bybit.com/robots.txt` returns **404** ("Not Found").

Merge decision (lead of this pass): **FORBIDDEN**. The rule is applied strictly, and the same strict reading was used for Yahoo, whose terms also carry an API licence clause, and for Nasdaq. API documentation is not terms. The fork's original reasoning is kept below as the counter-argument.

Fork note, originally UNCLEAR: read literally, 6.3(k) bars any automatic process that retrieves the Platform's contents. That would make this FORBIDDEN under the strict rule. But Bybit publishes and documents this keyless public market API with a per-IP allowance, and no separate API terms were found that either grant or bar it. The served terms also belong to an entity that may not be the one for a Korean visitor. Lead decision needed: treat 6.3(k) as FORBIDDEN, or the documented public API as an implied permission.

### Binance (USDⓈ-M futures premiumIndex) — UNCLEAR

**What the repo calls:** `https://fapi.binance.com/fapi/v1/premiumIndex`, keyless:
- rust/stock-host/src/desk_collect/night.rs:64 (desk-collect, not registered)
- stockbot/markets/kr/sources/night_market.py:88 (desk_sections)
- stockbot/markets/us/sources/macro_reaction_collector.py:51 (host constant; desk_sections)

**Terms:** https://www.binance.com/en/terms renders through a PDF viewer. Moli's network trace showed the document https://bin.bnbstatic.com/static/cms/cg08ou2ak0tn7mcplvfg/file/bf4879710c904b991848972ec4818ba2cf9e4ce314c09adae84fa2750d3477f7.pdf (`binance_terms.pdf`, `binance_terms.txt`): "TERMS OF USE, Effective Date: 21 July 2026". **Caveat:** the parties are the "ADGM Binance Entities" (Nest Exchange Limited, Nest Clearing and Custody Limited, Nest Trading Limited, Abu Dhabi). These are the terms served to this visitor. Whether Binance serves Korean residents at all was **not checked**.

(a) Automated access and API:
> "14.1.2 Your Binance Account can be accessed through: (a) the Binance Platform (website, desktop or mobile application); (b) Binance APIs, subject to separate API terms and our approval; or (c) such other access methods as we may prescribe from time to time."

The "separate API terms" and the "Prohibited Use Policy" that clause 31.1(a) refers to were not located and not read. Clause 31 "PROHIBITED USE" itself has no robot or scraping wording. It bars violating "ours or any third party's copyright, patent, trademark, trade secret, or other intellectual property rights".

(b) and (c) Licence, clause 27, "LICENCE OF BINANCE IP" (pdftotext keeps the PDF's two-column numbering):
> "We grant to you a non-exclusive licence for the duration of the Agreement, or until we suspend or terminate your access to the Binance Services, whichever is sooner, to use the Binance IP, excluding the Trade Marks, solely as necessary to allow you to receive the Binance Services for non-commercial personal or internal business use, in accordance with the Agreement."

Clause 33.11 covers third-party data: "ADGM Binance Entities may also make available third party indices and/or other market data provided by third parties to you through the Binance Platform, in each case for information purposes and as an accommodation to you."

(d) Rate. From https://developers.binance.com/docs/derivatives/usds-margined-futures/general-info (`binance_fut_general.md`):
> "When a 429 is received, it's your obligation as an API to back off and not spam the API."
> "**Repeatedly violating rate limits and/or failing to back off after receiving 429s will result in an automated IP ban (HTTP status 418).**"
> "IP bans are tracked and **scale in duration** for repeat offenders, **from 2 minutes to 3 days**."

**robots.txt:** `https://fapi.binance.com/robots.txt` lists Baiduspider, Bingbot, DuckDuckBot, Slurp, Yandex and Googlebot with `Disallow: /`. There is no `User-agent: *` group.

Why UNCLEAR: the licence allows "non-commercial personal or internal business use", which fits. But API access is "subject to separate API terms and our approval", and those terms were not found. The served terms are also for a single regional entity.

### Hyperliquid (info API, stats-data leaderboard) — UNCLEAR (terms not readable)

**What the repo calls:**
- `POST https://api.hyperliquid.xyz/info`: rust/stock-host/src/desk_collect/night.rs:66, rust/stock-host/src/desk_collect/whale.rs:60 (desk-collect, not registered); stockbot/markets/kr/sources/night_market.py:89 (desk_sections)
- `https://stats-data.hyperliquid.xyz/Mainnet/leaderboard`: whale.rs:57 (desk-collect)

**Terms: could not be read.**
- https://app.hyperliquid.xyz/terms rendered an empty body in Moli. The tries were `--wait networkidle` with a 6 s delay, and `--wait load` with a 15 s delay; `innerText` length was 0. The trace showed only the app shell (HTTP 200).
- https://hyperliquid.xyz/terms returned an S3 "AccessDenied" XML (`hl_terms2.md`).
- https://hyperfoundation.org/terms returned the landing page with no terms text (`hf_found_terms.md`).
- The docs index (`hl_llms.txt`) lists no terms page.

(a), (b) and (c): not determined.

(d) Rate. https://hyperliquid.gitbook.io/hyperliquid-docs/for-developers/api/rate-limits-and-user-limits (`hl_ratelimits2.md`):
> "The following rate limits apply per IP address: - REST requests share an aggregated weight limit of 1200 per minute."
> "All other documented `info` requests have weight 20."

**robots.txt:** `https://api.hyperliquid.xyz/robots.txt` returns **404**.

### Polymarket via PublicNode Polygon RPC — FORBIDDEN (strict rule; see the lead note)

**What the repo calls:** only the JSON-RPC endpoint `https://polygon.publicnode.com` (stockbot/markets/us/sources/polymarket_macro.py:34-35). It reads Polymarket contract events on Polygon. polymarket.com and polygonscan.com appear only as link strings (:36-37). Runs in desk_sections.

**PublicNode / Allnodes terms:** https://www.publicnode.com/terms ("Terms of service", operated by Allnodes Inc.; no revision date shown). Read 2026-10-18 (`pn_terms.md`).
- (c) Licence grant:
  > "[www.publicnode.com](https://www.publicnode.com) allows you to connect to blockchains through RPC (remote procedure call ). … Subject to these Terms, you are hereby granted a non-exclusive, limited, non-transferable, freely revocable license to access and use the Service."
- (a) Automated access. **This clause drives the verdict.**
  > "In connection with your use of the Service, you will not engage in or use any data mining, robots, scraping, or similar data gathering or extraction methods. If you are blocked by [www.publicnode.com](https://www.publicnode.com) from accessing the Service (including blocking your IP address), you agree not to implement any measures to circumvent such blocking"
- Prohibited-conduct list, same page:
  > "other than as specifically approved in writing, any copying, distributing or disclosing any part of the Service in any medium, including without limitation by any automated or non-automated "scraping";"
- (b) Storage: "you agree not to modify, copy, frame, scrape, rent, lease, loan, sell, re-use, display, distribute, transmit, publish, re-publish, distribute or create derivative works based on the Service or the Service Content commercially and non-commercially". The data returned is public Polygon chain state, not Allnodes content. Whether chain data counts as "Service Content" is not stated.
- (d) Rate: no rate rule was found on the terms page. The page footer says "Fastest, free-est, and privacy first RPC endpoints for 78 blockchains."

**Polymarket terms: could not be read.** https://polymarket.com/tos returned **HTTP 451** from Korea, "법적 사유로 이용 불가", with the explanation (`pm_tos.md`): "한국 정부의 법적 법령에 따라, Cloudflare는, 한국 내에 위치한 Cloudflare 서버를 통해 제공되는 Cloudflare의 패스스루(pass-through) 보안 및 CDN(콘텐츠 전송 네트워크) 서비스를 이용하여 본 웹사이트에 대한 접근 제한 조치를 취하였습니다." The repo does not call polymarket.com. The data it reads is on-chain.

**robots.txt:**
- `https://polygon.publicnode.com/robots.txt` returns 404 (a JSON-RPC "Resource not found").
- `https://www.publicnode.com/robots.txt` is `User-Agent: *`, `Allow: /`, with `Disallow:` for `/terms`, `/privacy`, `/api` and others. The terms page was read with Moli as a single legal-page fetch.

Merge decision (lead of this pass): **FORBIDDEN**. The operator's own terms bar "robots … or similar data gathering or extraction methods" unconditionally, and the rule is applied strictly as it was for Yahoo and Nasdaq. Counter-argument kept from the fork note: the licensed service *is* programmatic RPC access, yet the same terms bar "robots … or similar data gathering or extraction methods". The two cannot both be read literally for a polling RPC client. Separately, the Polymarket site is legally blocked in Korea, and its terms are unread.

### Parqet logo CDN — UNCLEAR

**What the repo calls:** `https://assets.parqet.com/logos/symbol/{code}?format=png&size=64` (scripts/ops/data_jobs/instrument_logos.py:104-105,111). This is the US logo fallback after Naver. No STOCK task runs instrument_logos.

**Terms:** https://www.parqet.com/terms ("Allgemeine Geschäftsbedingungen von Parqet für Privatanleger", Parqet Fintech GmbH, Hamburg; no date found). Read 2026-10-18 (`parqet_terms.md`). These are user-account terms for the portfolio service. No terms specific to the logo CDN were found.

§3 "Rechteübertragung":
> "1. Parqet ist Rechteinhaber an der bereitgestellten App und den Inhalten auf der Webseite."
> "2. Parqet räumt dem Nutzer ein nicht ausschließliches, nicht übertragbares und zeitlich auf die Vertragslaufzeit beschränktes Recht ein, die Dienste über die Webseite oder App bestimmungsgemäß und nur für eigene Zwecke zu nutzen."
> "3. Der Nutzer darf die App und Webseite nur insoweit vervielfältigen, wie dies für die bestimmungsgemäße Nutzung erforderlich ist. Soweit die Dienste im Browser genutzt werden, ist der Nutzer nicht berechtigt die Dienste auch nur vorübergehend auf seinem Endgerät zu installieren oder die Dienste anderweitig auf Datenträgern zu speichern."

(a) Automated access: no clause found. (d) Rate: none found.

**robots.txt:**
- `https://assets.parqet.com/robots.txt` returns 404.
- `https://parqet.com/robots.txt` reads "Default — search engines and anything not listed below." / `User-agent: *` / `Allow: /` / `Disallow: /_nuxt/` / `Disallow: /api/_content`, then blocks AI training crawlers.

Why UNCLEAR: no terms cover the logo CDN. The only first-party terms bind registered users, limit use to "eigene Zwecke", and bar storing the services on data carriers. The logos are third-party trademarks in any case.

---

## FORBIDDEN or UNCLEAR sources the repo calls

Callers are given as file:line in `C:\t\ff-t3` at `4ca7c1045`. Jobs are as defined at the top of this file.

### FORBIDDEN
1. **Yahoo Finance.** Callers:
   - rust/stock-host/src/desk_collect/yahoo.rs:23 (desk-collect)
   - rust/stock-broker-view/src/fx.rs:17 (task STOCK Broker view standalone, which is running)
   - stockbot/markets/kr/sources/night_market.py:201
   - stockbot/markets/us/sources/vix_term_structure.py:20
   - stockbot/markets/us/sources/macro_reaction_collector.py:50
   - stockbot/analysis/public_figure_digest.py:98

   The last four run in desk_sections.
2. **FRED (api.stlouisfed.org).** Caller: rust/stock-host/src/desk_collect/us_market_brief.rs:66 (desk-collect). This caller is new; it was not in the ledger.
3. **Naver Open API news search, for lasting storage or LLM input.** Callers:
   - rust/stock-host/src/desk_collect/kr_market_news.rs:37 (desk-collect)
   - stockbot/markets/kr/sources/naver_news.py:30 (desk_sections; company_analysis KR)
   - stockbot/markets/kr/sources/naver_report_discovery.py:22 (no task found)

   A display cache kept no longer than 21 days, and never fed to an LLM, would fit §2.4.
4. **Naver news article pages.** Caller: config/news_body_sources.json via the semantic news fetcher (task STOCK Sem news, Disabled).
5. **KRX index site (index.krx.co.kr).** Caller: python/stockbot_io/providers/kr/krx_index_constituents.py:48 (importer `stockbot_io/contest_universe.py:32`, `stockbot_io/jobs/collect_contest_universe.py:45` (manual job, no task; its relations feed the paper runner's contest list, `rust/stock-host/src/execution/kis_venue.rs` `load_contest_universe`) — corrected 2026-10-18, the first pass missed these relative imports).
6. **Tiingo, if the plan is Starter (free).** Callers:
   - python/stockbot_io/providers/us/tiingo_daily.py:44
   - python/stockbot_io/jobs/backfill_corporate_actions.py:81 (`tiingo_actions`, one-off backfill)
   - scripts/ops/backfill_us_history.py (task STOCK OneOff hist us tiingo retry, Disabled)

   The plan was not checked. The code's 75-second pacing matches the Starter limit of 50 requests per hour. On Starter, the stored `tiingo_actions` rows must not be retained.
7. **Nasdaq.com screener (api.nasdaq.com).** Caller: stockbot/markets/us/sources/us_sector_provider.py:57. It runs in four tasks: STOCK Data us_market_daily, STOCK Ref short_volume US, STOCK Ref sector_etf KR and STOCK Analysis universe US.
8. **nasdaqtrader.com symbol directory, beyond one personal copy.** Callers:
   - python/stockbot_io/jobs/archive_us_identity.py:43-44 (task STOCK Data us_identity archive). It keeps a dated copy every day, which is more than one copy.
   - stockbot/markets/us/sources/nasdaq_universe.py:52-53 (task STOCK Ref symbol_dictionary). This is a same-day cache, which can fit the exception.
9. **FINRA, as currently called (CDN files and the API without credentials).** Callers:
   - rust/stock-filings/src/finra_regsho.rs:62
   - rust/stock-filings/src/finra_shint.rs:50,123
   - stockbot/markets/us/sources/finra_short.py:32,34,42

   Tasks: STOCK Data open_data us_shint and STOCK Ref short_volume US. The licensed route is the FINRA Query API with a Public credential.
10. **ForexFactory feed (nfs.faireconomy.media).** Caller: stockbot/markets/us/sources/official_macro_releases.py:30 (desk_sections).
11. **Bybit v5 public API** (strict rule; the documented keyless API may imply permission, so the lead should decide). Caller: rust/stock-host/src/desk_collect/tokenized.rs:51,53 (desk-collect).
12. **PublicNode Polygon RPC, used for Polymarket** (strict rule, same caveat). Caller: stockbot/markets/us/sources/polymarket_macro.py:34-35 (desk_sections).
13. **Cboe (ledger §1), only if the installed release still has the `us_cboe` phase.** The task STOCK Data open_data us_cboe is Ready, but this tree has no caller.

### UNCLEAR
1. **Naver stock logos (ssl.pstatic.net).** Caller: scripts/ops/data_jobs/instrument_logos.py:90,99 (no task).
2. **mods.go.kr release calendar.** Caller: stockbot/markets/kr/sources/kr_macro_calendar.py:79 (desk_sections, default OFF).
3. **USAspending.** Callers: rust/stock-filings/src/official_records.rs:48 and stockbot/markets/us/sources/official_sector_data.py:25 (company_analysis US; us_official is phase only).
4. **Federal Reserve Bank of Cleveland nowcast.** Caller: stockbot/markets/us/sources/official_macro_releases.py:33-35 (desk_sections).
5. **Massive.** Caller: python/stockbot_io/providers/us/massive_corporate_actions.py:53 (tasks STOCK Data kr_events massive_ca and STOCK Data corporate_actions commit US).
6. **CNN Fear & Greed.** Caller: python/stockbot_io/providers/us/cnn_fear_greed.py:42 (task STOCK Data market_context US cnn).
7. **AAII.** Caller: stockbot/markets/us/sources/aaii_sentiment.py:73 (no importer or task found).
8. **State Street SPDR (ledger §2d).** Caller: stockbot/markets/us/sources/spdr_sector_holdings.py:88, through scripts/ops/data_jobs/sector_etf_holdings.py:200. The registered task runs `--market KR` only.
9. **Binance.** Callers: rust/stock-host/src/desk_collect/night.rs:64 (desk-collect), stockbot/markets/kr/sources/night_market.py:88 and stockbot/markets/us/sources/macro_reaction_collector.py:51 (both desk_sections).
10. **Hyperliquid.** Callers: rust/stock-host/src/desk_collect/night.rs:66 and rust/stock-host/src/desk_collect/whale.rs:57,60 (desk-collect), and stockbot/markets/kr/sources/night_market.py:89 (desk_sections).
11. **Parqet logos.** Caller: scripts/ops/data_jobs/instrument_logos.py:104-105,111 (no task).

### ALLOWED with conditions worth acting on (not FORBIDDEN)
- **KRX OPEN API.** Desk screens built from it must carry the label "한국거래소 통계정보" (제10조③). Stay at or under 10,000 calls per key per day. If the key lapses, the data may no longer be used (제11조③).
- **KSD lending (KOGL Type 2).** Show the source, keep use non-commercial, and stay within 100 calls per day on the development account.
- **ECOS.** Show that ECOS is the source.
- **SEC.** At most 10 requests per second across all processes, with a declared User-Agent.
- **openFDA.** The repo calls without a key, so the limit is 1,000 requests per day per IP.
- **BLS v1, unregistered.** 25 queries per day.
- **ClinicalTrials.gov.** robots.txt disallows `/api/`, which covers the repo's path, and the CT.gov terms page is unread, so this verdict is provisional.
- **Federal Reserve H.10 download (rust/stock-filings/src/public_macro.rs:88).** The Board removes "Build Your Package" the week of November 9, 2026 and plans to retire the whole Data Download Program. The Board's suggested replacement, FRED, is FORBIDDEN for storage. The Board-hosted alternative is the XML files on the statistical release pages.

## Pages that could not be read
- **CFTC www.cftc.gov** WebPolicy, Disclaimer and Privacy pages: a Cloudflare verification page every time in Moli.
- **ClinicalTrials.gov** terms and conditions, data-api and disclaimer pages: Moli rendered only the glossary drawer.
- **Hyperliquid** terms: app.hyperliquid.xyz/terms renders an empty body, hyperliquid.xyz/terms returns S3 AccessDenied, and hyperfoundation.org/terms shows only the landing page.
- **Polymarket** terms: polymarket.com/tos returns HTTP 451 (blocked in Korea).
- **Binance** separate API terms and Prohibited Use Policy: not found.
- **AAII** /privacy/disclaimer: empty on the first fetch, then blocked by Incapsula.
- **OpenDART** numeric daily quota: not found.
- **KIS** rate-limit figures and the master-file link list: the portal pages render empty.
- **Robots files:** ssl.pstatic.net, open.fda.gov, cdn.finra.org, data-dbg.krx.co.kr and openapi.tossinvest.com return 403.
- **Toss terms PDF:** saved but not parsed; the HTML terms page was read instead.
- **mods.go.kr** `schedule_<YYYY>.xlsx`: not opened.

## Follow-up 2026-10-18 (f1, lead request): Binance and Hyperliquid API terms

**Hyperliquid (D8, was UNCLEAR - terms unreadable).** The terms page is a single-page app; its text is in the bundle
`https://app.hyperliquid.xyz/assets/TermsOfUse-BA9TOAx9.js` (read 2026-10-18; "Last updated on June 15, 2026"; Hyperliquid Corp.).
They govern the website interface ("Interface", app.hyperliquid.xyz). The only automation clause bars abuse, not use:

> "3.1.8 Automated or High-Frequency Abuses. Activity that employs bots, scripts, or other automated methods to interact with the
> Interface in ways that exceed reasonable usage, bypass rate limits, cause denial-of-service conditions, or disrupt the normal
> functioning of Hyperliquid or related systems."

No clause on data ownership, storage or redistribution was found; Restricted Persons (1.6) = the United States, Ontario and
sanctioned jurisdictions (not Korea). The API (`api.hyperliquid.xyz/info`, keyless) is documented with a rate limit (1200 weight
per minute per IP). Reading: **ALLOWED within the documented rate limit** (the repo's night axis and whale consensus read a few
calls a minute). Caveat: the terms name the Interface, not the API; nothing narrower was found.

**Binance (D7, was UNCLEAR) - provisional ALLOWED, re-check needed.** Primary text = the Terms of Use PDF read in the first pass
(section "Binance (USDⓈ-M futures premiumIndex)" above; "Effective Date: 21 July 2026", ADGM Binance Entities): clause 27 licenses
Binance IP "solely as necessary to allow you to receive the Binance Services for non-commercial personal or internal business
use", and clause 14.1.2 makes the APIs "subject to separate API terms and our approval". Those separate API terms were still not
found (2026-10-18 follow-up: www.binance.com/en/terms rendered with moli networkidle shows only the page chrome; the developer
portal https://developers.binance.com/en/docs/introduction links only the general terms; "API Key Terms" govern keys). Secondary
copies (https://cryptomarkets.tools/tools/binance-api , https://github.com/Superalgos/Superalgos/issues/1019) quote an older
commercial-data-feed ban, consistent with clause 27. Reading (lead 2026-10-18): **provisional ALLOWED for personal,
non-commercial use, no redistribution** (Alpha Vantage's footing) - the repo reads `fapi.binance.com/fapi/v1/premiumIndex` for a
personal desk and republishes nothing. **원문 미확인(별도 API 약관) — 제27조 원문 기준 잠정 허용, 재확인 필요** (development list).

## Follow-up 2026-10-18 (f1): official schedule sources to replace ForexFactory

**U.S. Census Bureau economic indicator calendar - ALLOWED.** https://www.census.gov/economic-indicators/calendar-listview.html
(read 2026-10-18; 2026 and 2027 calendars, per indicator: release date, ET time, period covered, e.g. "Advance Monthly Sales for
Retail and Food Services January 15, 2027 8:30 AM December 2026"). A U.S. federal agency's work: 17 U.S.C. §105 (no copyright in
works of the U.S. Government). robots.txt (https://www.census.gov/robots.txt) disallows only /search-results.html, /cgi-bin/,
/libs/, /tmp/, /etc/ and one data-linkage path - the calendar path is open (Googlebot crawl-delay 15 s; one daily read).
No Census-specific terms page with a reuse restriction was found (the open-data page speaks only of restricted microdata).

**Bank of Korea (금융통화위원회 일정) - automated use needs BOK approval.** 저작권보호방침
(https://www.bok.or.kr/portal/main/contents.do?menuNo=200228, read 2026-10-18): the site's information is BOK's copyright;
"1. 한국은행이 「공공데이터법」 제19조에 따라 공표하여 홈페이지에 게시한 제공대상 공공데이터는 별도의 절차 없이 자유롭게 이용할 수
있습니다. 2. … 제공대상 공공데이터 목록에 포함되지 않은 경우에는 해당 정보를 직접 링크 또는 심층 링크 하는 방식으로 이용할 수
있습니다. 3. … 그 밖의 방법으로 이용하기 위해서는 … 사전에 협의하여 승인을 받아야 합니다." robots.txt allows only /portal/,
/history70/, /imer/, /imerEng/, /museum/, /eng/. The meeting schedule was not found on a public-data list (data.go.kr search
found none). Options: (a) the owner asks BOK (bokpr@bok.or.kr, 02-759-5393) for approval; (b) the meeting dates - a fixed annual
list of eight, published at the start of the year - entered by hand into a declared table (a date is a fact, not a copied work),
each row citing the BOK announcement; (c) ECOS open API (key, its own terms - not read). Recommendation: (b) now, (a) if a feed
is wanted.

**국가데이터처 (mods.go.kr) 보도계획 - unchanged UNCLEAR (A15).** KOGL type not shown on the page; the collector stays default
OFF until the owner confirms the type.
