# Free public data sources: terms-of-use fact check

Use case checked: a personal, single-user, internal research desk that downloads files automatically on a schedule, stores them in a local lake and never redistributes them.
Read on: 2026-10-18 (KST). Every quote below was read on that date with Moli (headless fetch, no login, no forms). robots.txt files were read with curl or Moli on the same date.
This is a reading of the published terms, not legal advice. It covers only the pages named below. "Not found" means not found on those pages.

Verdict rule (from the request, applied strictly): **ALLOWED** = automated download for personal internal use is permitted or not prohibited, or the work is public domain or government. **FORBIDDEN** = the terms explicitly bar automated access, scraping or storage, or require a license for any data use. **UNCLEAR** = the terms are ambiguous.

## Verdict table

| # | Source | Verdict | Decisive clause (short) | Terms URL |
|---|---|---|---|---|
| 1 | Cboe daily market statistics + VIX_History.csv | **FORBIDDEN** | "You may not otherwise copy, reproduce, alter, store either in hard copy or in an electronic retrieval system … without Cboe's prior written consent". Separately: "In order to use any Cboe … data … you must receive approval in advance" | https://www.cboe.com/en/terms/ · https://www.cboe.com/use-of-content |
| 2a | iShares (BlackRock) holdings CSV | **FORBIDDEN** | "Use any robot, spider, intelligent agent, other automatic device, or manual process to search, monitor or copy this Website or the reports, data … without BlackRock's permission" | https://www.blackrock.com/corporate/compliance/terms-and-conditions |
| 2b | Global X holdings | **UNCLEAR** | No US terms of use is published. Only "Copyright © 2026 Global X. All rights reserved." robots.txt has `Disallow: /api/` | (none found) |
| 2c | ARK Invest holdings CSV | **FORBIDDEN** | "you may not access, copy, … mirror, frame, 'deep link,' 'scrape,' data mine … without written permission from ARK" + "systematically, or by any automated means, extracting Content … to populate databases". The CSV host's robots.txt is `Disallow: /` | https://www.ark-funds.com/terms |
| 2d | State Street SPDR (ssga.com) daily holdings xlsx | **UNCLEAR** | No automation clause. Copies are allowed only for "print-outs for your own personal use, or making a reasonable number of copies of such pages for internal use within your organization", while equipment is to be used "for your business purposes only" | https://www.ssga.com/us/en/footer/terms-and-conditions |
| 2e | Invesco holdings | **FORBIDDEN** | "Use devices (including software) that are designed to provide repeated automated access to the Website …" + "use any data mining, robots, or similar data gathering and extraction tools on the Website" | https://www.invesco.com/us/en/resources/terms-of-use.html |
| 2f | VanEck holdings xlsx | **ALLOWED** | "You may, however, print or electronically store copies of the information for your own personal use." No automation clause; robots.txt sets `Crawl-delay: 25` | https://www.vaneck.com/us/en/legal/ |
| 3 | FRED fredgraph.csv (all series) | **FORBIDDEN** | Prohibition (p): "Store, cache, or archive any portion of the FRED® Services or FRED® Content … or incorporate any FRED® Content in any database …" without prior written consent. FAQ: "Don't do any data mining, scraping or extraction of FRED data." | https://fred.stlouisfed.org/legal/ |
| 4 | U.S. Treasury daily treasury rates CSV/XML | **ALLOWED** | 17 U.S.C. §105: "Copyright protection under this title is not available for any work of the United States Government". The Treasury feed page says: "Our data feed accepts GET requests, returns XML responses". robots.txt: `Allow: /` | https://home.treasury.gov/treasury-daily-interest-rate-xml-feed |

---

## 1. Cboe — FORBIDDEN

**Terms page:** https://www.cboe.com/en/terms/ ("Terms and Conditions for Use of Cboe Websites", "Last Updated: November 16, 2022"). Read 2026-10-18.

(a) Automated access. No clause on robots, scraping or automated means was found. The conduct list bars only "collect or harvest any data about other users" and "interfere with or disrupt the Website or servers".

(b) Personal use, §2:
> "You may view, print and download one copy of the Materials for your personal non-commercial use in connection with products and services offered by Cboe, provided that you maintain all copyright, trademark and other notices contained on the Materials."

(c) Storage and redistribution, §2. **This clause decides the verdict.**
> "You may not otherwise copy, reproduce, alter, store either in hard copy or in an electronic retrieval system, license, transmit, display, broadcast, create a derivative work (for example, a financial product, service or index) from, use to verify or correct other data or information, publish, rent, sublicense, distribute, or otherwise use in whole or in part in any other manner the Materials without Cboe's prior written consent except to the extent that such use constitutes "fair use" …"

"Materials" explicitly includes "databases, text … and other material on the Website".

**Use of Content page:** https://www.cboe.com/use-of-content. Read 2026-10-18.
> "In order to use any Cboe logo, data, photo/image or other content contained in Cboe websites (collectively "Cboe Content"), you must receive approval in advance from Cboe."
> "If Cboe approves your request, such approval will be contingent upon your execution of a license agreement. You are not approved to use Cboe Content until a license agreement has been signed by both you and Cboe."

**The data pages bind their data to these terms:**
- https://www.cboe.com/us/options/market_statistics/daily/ says: "Your use of Cboe Market Statistics Summary Data is subject to the Terms and Conditions of Cboe's Websites."
- https://www.cboe.com/tradable_products/vix/vix_historical_data/ links "VIX Index data for 1990 to present (Updated Daily)" to `https://cdn-api.cboe.com/api/global/us_indices/daily_prices/VIX_History.csv`. The CSV now lives on **cdn-api.cboe.com**, not cdn.cboe.com. The footer reads: "By continuing to use Cboe websites, you acknowledge that you have read and accept the Terms and Conditions for Use of Cboe Websites."
- No CSV-specific license was found. The CSV response carries no terms header (HTTP 200 `text/csv`, served through Cloudflare and CloudFront).

**The two first-party pages pull in different directions.** The Terms allow one personal download copy. The Use of Content page requires prior approval and a license for any use of the data. Either way, a daily downloader that writes to a lake is "store … in an electronic retrieval system", which needs prior written consent.

**robots.txt (read 2026-10-18):**
- `https://www.cboe.com/robots.txt` contains `Disallow: /book/` and `Disallow: /*market_statistics/volume_reports/`. The path `/us/options/market_statistics/daily/` is **not** disallowed.
- `https://cdn.cboe.com/robots.txt` and `https://cdn-api.cboe.com/robots.txt` both return **403 AccessDenied**. There is no robots file there, so nothing is either disallowed or permitted.

## 2a. iShares (BlackRock) — FORBIDDEN

**Terms page:** the iShares US footer link "Terms & Conditions" on https://www.ishares.com/us points to https://www.blackrock.com/corporate/compliance/terms-and-conditions. No revision date is shown on the page. Read 2026-10-18.
- Scope caveat: the page's own scope sentence names "the website located at www.blackrock.com". It binds ishares.com only through the footer reference.
- https://www.ishares.com/us/compliance/terms-and-conditions returns "Page unavailable". The UK page (ishares.com/uk/…) was not used.

(a) Automated access, Prohibited Uses. **This clause decides the verdict.**
> "Except as otherwise stated in these Terms or as expressly authorized by BlackRock in writing, you may not: … Use any robot, spider, intelligent agent, other automatic device, or manual process to search, monitor or copy this Website or the reports, data, information, content, software, products services, or other materials on, generated by or obtained from this Website, whether through links or otherwise (collectively, "Materials"), without BlackRock's permission, provided that generally available third-party web browsers may be used without such permission"

(b) Personal use:
> "Such content is solely for your personal, non-commercial use. … You may download material displayed on this Website for your personal use provided you also retain all copyright and other proprietary notices contained on the materials."

(c) Redistribution:
> "You may not distribute, modify, transmit, reuse, repost, or use the content of this Website for public or commercial purposes … without BlackRock's written permission."

**robots.txt** (`https://www.ishares.com/robots.txt`): the `User-agent: *` rules disallow `/*?truepdf*`, `/*?norepdf*`, `/*.dl$`, the sign-on paths, `/search/` and `/us/MYCATEGORYURL`. The tested holdings path `/us/products/239726/ishares-core-sp-500-etf/1467271812596.ajax?fileType=csv&fileName=IVV_holdings&dataType=fund` (HTTP 200 `text/csv`) is **not** disallowed. The terms forbid the access anyway.

## 2b. Global X — UNCLEAR

**Terms page:** none found for the US site (www.globalxetfs.com).
- `/terms`, `/terms-of-use`, `/legal`, `/disclosures` and `/terms-and-conditions` all return 404.
- The sitemap and the site footer list only "Privacy Policy" and "Accessibility Statement".
- The Privacy Center (https://privacy.globalxetfs.com/policies) has no clauses on use of the site.
- `globalxetfs.eu/terms-of-use` exists, but it belongs to the EU entity and is excluded here.
- The only first-party rights statement is the footer: "Copyright © 2026 Global X. All rights reserved."

(a), (b) and (c): no clause found. There is no explicit ban, but also no grant of permission.

**robots.txt** (`https://www.globalxetfs.com/robots.txt`): `User-Agent: *` / `Disallow: /api/`.
- Holdings data are server-rendered inside `/funds/<ticker>` (for example `/funds/sdiv`), and that path is not disallowed.
- A network trace of the page load showed no `/api/` request.
- The "Download Full CSV" button (`SDIV-holdings-Oct-16-2026.csv`) calls a Next.js server action. It was not clicked, so its endpoint is **unverified**.

Why UNCLEAR rather than ALLOWED: the site reserves all rights and publishes no license, and its robots.txt fences off `/api/`.

## 2c. ARK Invest — FORBIDDEN

**Terms page:** https://www.ark-funds.com/terms ("TERMS OF USE"). No revision date is shown on the page. Read 2026-10-18.

(a) Automated access. **These clauses decide the verdict.**
> "Unless and except as otherwise expressly permitted by these Terms of Use, you may not access, copy, reproduce, modify, create derivative works of, alter, publicly distribute, republish, upload, post, transmit, publicly perform or display, license, transfer, sell, mirror, frame, "deep link," "scrape," data mine, or otherwise use any information or material obtained from or through this Site, without written permission from ARK."

> "You represent and warrant to ARK that you will not use this Site for any purpose that is unlawful or prohibited by these Terms of Use, including but not limited to attempting or actually: … (c) systematically, or by any automated means, extracting Content or other information or data contained in the Site to populate databases or other sites"

(b) Personal use:
> "Limited portions of the Content available in the public areas of the Site may be accessed, printed and downloaded on an occasional basis for personal, scholarly, research or non-commercial purposes"

(c) Redistribution:
> "You agree not to sell, distribute, publish, broadcast, circulate or commercially exploit Content in any manner without the express written consent of ARK."

**robots.txt:**
- `https://assets.ark-funds.com/robots.txt` (the CSV host) allows only Twitterbot, LinkedInBot and facebookexternalhit, then sets `User-agent: *` / `Disallow: /`. The holdings CSV path `/fund-documents/funds-etf-csv/ARK_INNOVATION_ETF_ARKK_HOLDINGS.csv` is **disallowed**.
- www.ark-funds.com/robots.txt (read via Moli; curl got a Cloudflare 403) disallows `/wp-admin/`, `/wp-content/`, `/cdn-cgi/`, `/search-results/` and some filter paths.

## 2d. State Street SPDR (ssga.com) — UNCLEAR

**Terms page:** https://www.ssga.com/us/en/footer/terms-and-conditions. No revision date is shown on the page. Read 2026-10-18. Much of this document is written for the logged-in remote-access portal, and that is the source of the ambiguity.

(a) Automated access: no robots, scraping or automated-means clause was found.

(b) Personal and internal use:
> "You may not copy, reproduce, duplicate, modify, adopt or lend, sell, disseminate or otherwise transfer, in whole or in part, any of the information contained in this Site, except for the purpose of accessing the Site and producing print-outs for your own personal use, or making a reasonable number of copies of such pages for internal use within your organization in accordance with this Agreement."

> "All equipment, systems, services and software are to be used for your business purposes only in accordance with the terms of this Agreement and your agreement(s) with State Street …"

(c) Redistribution and licensing:
> "(iv) allow or cause any information transmitted from State Street Investment Management's databases, including data from third party sources, available through use of the Site or the remote access services, to be published, redistributed or retransmitted for other than use for or on behalf of yourself … In no event may you use the data and information on the Site in lieu of obtaining appropriate licenses from the applicable Supplier"

Why UNCLEAR: automation is not banned, and personal or internal copies are allowed. But the permission names only "print-outs" and "a reasonable number of copies". A daily accumulating archive may exceed that, and the Supplier-license sentence could reach index-provider data inside the holdings file.

**robots.txt** (`https://www.ssga.com/robots.txt`): the `Disallow` list includes `/library-content/assets/pdf/documents`, `/doc/Legal`, `/fd`, `/SD` and others. The tested file `/us/en/intermediary/library-content/products/fund-data/etfs/us/holdings-daily-us-en-spy.xlsx` 301-redirects to `/library-content/products/fund-data/etfs/us/holdings-daily-us-en-spy.xlsx` (HTTP 200 xlsx). That path is **not** disallowed.

## 2e. Invesco — FORBIDDEN

**Terms page:** https://www.invesco.com/us/en/resources/terms-of-use.html ("These Terms were last updated on May 6, 2018."). Read 2026-10-18. The terms say: "The term Website includes any other website or mobile application owned, operated, licensed, or controlled by Invesco."

(a) Automated access, §10 "Restrictions and Prohibited Uses". **These clauses decide the verdict.**
> "In addition, users and visitors of the Website may not: … 4. Use devices (including software) that are designed to provide repeated automated access to the Website other than those made generally available by Invesco."
> "8. Resell or provide commercial use of the Website or the content therein, or create any derivative use of the Website or the content therein; or use any data mining, robots, or similar data gathering and extraction tools on the Website."

(b) Personal use:
> "All information and materials contained on the Website are subject to copyright and/or trademark protection laws and are provided solely for your personal non-commercial or internal business use."
> "Invesco hereby grants you a limited, non-exclusive and revocable license to access and make personal use of the Website, but not to download (other than page caching and mobile applications to authorized platforms) or modify them, or any portion of them, except with the express prior written consent of Invesco."

(c) Redistribution:
> "1. Copy, reproduce, republish, upload, post, transmit, or distribute in any way material from the Website in any manner inconsistent with the purposes for which it is offered by Invesco …"

**robots.txt** (`https://www.invesco.com/robots.txt`):
- The `User-agent: *` rules include parameter blocks such as `Disallow: /*asOfDate=`, `/*startDate=`, `/*endDate=` and `/*.zip`, plus `/*collective-trust-funds/products/holdings` and `/*mutual-funds/quarterly-holdings`.
- The live holdings data come from a separate host. The trace of `https://www.invesco.com/qqq-etf/en/about.html` showed `https://dng-api.invesco.com/cache/v1/accounts/en_US/shareclasses/QQQ/holdings/fund?idType=ticker&interval=monthly&productType=ETF`.
- `https://dng-api.invesco.com/robots.txt` returns 404 ("no Route matched"), so it has no robots file.
- The legacy URL `/us/financial-products/etfs/holdings/main/holdings/0?…action=download&ticker=QQQ` redirects to the ETF listing page, so the current CSV download path is **unverified**.
- None of this changes the verdict, which the terms settle.

## 2f. VanEck — ALLOWED (conditional)

**Terms page:** the US footer link "Legal", https://www.vaneck.com/us/en/legal/ ("VANECK Disclaimers"). No revision date is shown on the page. Read 2026-10-18.
- This is a disclaimers page, not a full terms of use.
- https://www.vaneck.com/us/en/terms-and-conditions/ returns 404. `/row/terms-and-conditions/` exists but is for rest-of-world and was not used.

(a) Automated access: no clause found.

(b) and (c) Personal storage and redistribution. **This clause decides the verdict.**
> "All text and graphics/images contained on this site are subject to copyright and/or trademark protection. … No information contained on this site may be reproduced, transmitted, displayed, distributed, published or otherwise used for commercial purposes without the prior consent of VanEck. You may, however, print or electronically store copies of the information for your own personal use."

Third-party caveat, on the same page: "CUSIP Identifiers — Copyright © 2025, American Bankers Association. CUSIP Database provided by S&P Global Market Intelligence LLC. All rights reserved." CUSIPs inside the holdings file must not be redistributed.

**robots.txt** (`https://www.vaneck.com/robots.txt`):
- `User-agent: *` sets `Crawl-delay: 25`. Root-level disallows cover specific funds such as `/etf/equity/kwt/*` and `/market-vectors/equity-etfs/colx/holdings/`.
- The tested holdings download `/us/en/etf/equity/smh/holdings/download/xlsx/` (found on the SMH holdings page) is **not** matched.
- Condition for ALLOWED: honour the 25-second crawl delay, keep it personal, and keep the copyright notice.

## 3. FRED (fred.stlouisfed.org) — FORBIDDEN

**Terms page:** https://fred.stlouisfed.org/legal/ ("Legal Notices, Information and Disclaimers", which contains the FAQ, the summary and the full FRED® Services Terms of Use). No revision date is shown on the page. Read 2026-10-18. The terms apply to "FRED® … the FRED® API, … and all add-ins, widgets, software, web pages, content".

(a) Automated access and storage. **These clauses decide the verdict.**
> FAQ 2: "Don't do any data mining, scraping or extraction of FRED data."

> General License: "You are granted a limited, revocable, non-exclusive, nonassignable, non-transferable, nonsublicenseable license to access and use the FRED® Services and the FRED® Content through a generally available web browser, mobile device or application, and to download or print a copy of any portion of the FRED® Content to which you have properly gained access solely for your personal, non-commercial use … Any other use of the FRED® Content is strictly prohibited."

> Prohibitions: "You may not, without the Bank's prior written consent: … (p) Store, cache, or archive any portion of the FRED® Services or FRED® Content; provide any stored, cached, or archived portion of the FRED® Services or FRED® Content to any third party; or incorporate any FRED® Content in any database, compilation, archive, cache, or other medium."

> "Except as expressly provided in these Terms of Use, FRED® Content may not be … downloaded, scraped … nor may the FRED® Content be incorporated in any other database or compilation … without the Bank's prior written permission"

Prohibition (g) bars bots only "in any manner that is excessive, disruptive", so it does not decide this. Clause (p) and the database clause do.

**The API does not avoid this.** The API terms add "(l) Use the FRED® API in connection with storing, caching, or archiving any portion of … FRED® Content … or incorporating any FRED® Content in any database" and "(m) … wholesale downloading".

(b) Personal use: "You are free to access and use FRED® at no cost for your own personal use subject to certain limitations". For third-party series: "BEFORE USING DATA SERIES OWNED BY THIRD PARTIES FOR ANYTHING OTHER THAN YOUR OWN PERSONAL USE, YOU MUST CONTACT THE DATA OWNER TO OBTAIN PERMISSION. The Bank cannot give you such permission".

**Per-series notes** (series pages read 2026-10-18):

| Series | Owner per FRED | FRED note / tag | Status |
|---|---|---|---|
| CBBTCUSD | Coinbase | "Copyright, 2018, Coinbase. Reproduction of Coinbase data in any form is prohibited except with the prior written permission of Coinbase." Tag: "Copyrighted: Citation Required" | FORBIDDEN by the owner too |
| DCOILWTICO | U.S. EIA | Tag: "Public Domain: Citation Requested" | Data are public domain; the FRED channel's (p) still applies. The EIA origin terms were not checked |
| PCOPPUSDM | IMF | "Copyright © 2016, International Monetary Fund. Reprinted with permission. Complete terms of use … http://www.imf.org/external/terms.htm". Tag: "Copyrighted: Citation Required" | IMF terms page **not read**: imf.org returned 403/Akamai "Access Denied" to curl and Moli (plain and with layout). Unverified |
| DTWEXBGS | Federal Reserve Board (H.10) | Tag: "Public Domain: Citation Requested" | Data are public domain; the FRED channel's (p) still applies. The federalreserve.gov origin terms were not checked |

(Every series page also shows the template banner "Data in this graph are copyrighted. Please review the copyright information in the series notes", including the public-domain series. The tag is the operative label.)

**robots.txt** (`https://fred.stlouisfed.org/robots.txt`, read via Moli because curl failed): `User-agent: *` sets `Crawl-delay: 1` and disallows `/graph/graph-landing.php`, `/graph/image.php`, `/graph/fredgraph.png`, `/searchresults`, `/fred-glance-widget.php` and `/seriesBeta`. `/graph/fredgraph.csv` is **not** disallowed. robots.txt does not override the terms.

## 4. U.S. Treasury (home.treasury.gov) — ALLOWED

**Status:** a work of the U.S. Government.
- 17 U.S.C. §105 (https://www.law.cornell.edu/uscode/text/17/105, read 2026-10-18): "Copyright protection under this title is not available for any work of the United States Government".
- USA.gov (https://www.usa.gov/government-copyright, read 2026-10-18) adds that you "cannot use federal government trademarks or federal government agency logos without permission" and cannot imply endorsement.

**Programmatic access is intended.** https://home.treasury.gov/treasury-daily-interest-rate-xml-feed (read 2026-10-18):
> "The Treasury Daily Interest Rate Feed provides daily interest rate data in Extensible Markup Language (XML). Our data feed accepts GET requests, returns XML responses, and uses standard HTTP response codes."

The rates page itself offers "Download CSV" at `/resource-center/data-chart-center/interest-rates/daily-treasury-rates.csv/2026/all?type=daily_treasury_yield_curve&field_tdr_date_value=2026&page&_format=csv`.

**Site notices:**
- https://home.treasury.gov/subfooter/site-policies-and-notices (read 2026-10-18) is a list of required notices with no terms of use.
- https://home.treasury.gov/subfooter/privacy-policy restricts only alteration: "Unauthorized uploading or unauthorized attempts to upload or change information on Treasury.gov is strictly prohibited" and "Unauthorized attempts to alter the confidentiality, integrity, and availability of information on this website are strictly prohibited". It also says "Visiting Treasury.gov constitutes consent to such monitoring and auditing."
- No restriction on automated reading or on storage was found.

**robots.txt** (`https://home.treasury.gov/robots.txt`): `User-agent: *` / `Allow: /`. The CSV and XML paths are allowed.

---

## Practical notes for the desk (inference, not quotes)
- If the series are needed, the public-domain FRED series (EIA WTI, FRB H.10 broad dollar) are better taken from their government origin (EIA, federalreserve.gov) than from FRED. FRED's own terms bar storing anything from it. The origin sites' terms were not checked in this pass.
- Coinbase BTC via FRED and Cboe VIX/VVIX CSVs need the owner's written permission or license for stored, automated use.
- iShares, ARK and Invesco holdings are barred for automated collection under their own terms. SSGA and Global X are gray. VanEck permits personal electronic storage, subject to the 25-second crawl delay.

## Addendum 2026-10-18 (every host the repo calls)

The full pass over every external host the code tree calls automatically (50 sources, same method and verdict rule, saved pages kept with the research run) is `2026-10-18-source-terms-addendum.md`. New FORBIDDEN as called: Yahoo (ToS §2 item 4 sub-item 9), Naver news search API (storage and AI input) and article pages, Nasdaq.com screener, nasdaqtrader.com symbol files beyond one personal copy, FINRA CDN files (the Query API with a free Public credential is allowed), ForexFactory feed, Bybit and PublicNode (strict reading), Tiingo on the Starter plan, KRX index site; FRED has a new caller (desk_collect us_market_brief).
