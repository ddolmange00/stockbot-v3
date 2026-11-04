//! Adverse DART disclosures — `STRATEGY.md` §5-1 A11 공시 하드블록 (new
//! risk) and §7-1 ⑤ 악재공시 즉시 전량청산 (held lots). Pure: a disclosure
//! feed and the decision day in, a verdict out. No clock, no I/O.
//!
//! # Classification — the legacy title table, verbatim
//!
//! [`classify`] is `stockbot/markets/kr/signals/dart_disclosure.py`
//! `classify_disclosure` with its default `DartSeverityParams`: every one of
//! the fifteen `_SEVERITY_CATEGORIES` ([`CATEGORIES`]) is matched on the
//! trimmed title by substring, one keyword per category; the **primary** match
//! is the most negative severity (the first in table order on a tie). A
//! negative primary outside [`NON_REVERSIBLE`] whose title names a
//! [`REVERSAL_TERMS`] term is neutralised (`reversed`), and so is a positive
//! primary naming a [`POSITIVE_REVERSAL_TERMS`] term. `정정` is not a reversal
//! (a corrected filing does not undo the event). The table, the reversal
//! rules and the verdicts are fixed against the Python itself by
//! `tests/fixtures/disclosure_parity.json` (`gen_disclosure_parity.py`).
//!
//! # Entry — A11 HARD_GATE ([`entry_gate`])
//!
//! New risk on an instrument is refused while a filing whose primary severity
//! is at or below [`BLOCK_THRESHOLD`] (−70: 감사의견 거절·부적정·한정, 횡령·배임,
//! 상장폐지·관리종목, 부도·회생·파산, 거래정지 — the legacy `block_entry`) lies in
//! the window `[D − 90, D)` ([`BLOCK_WINDOW_DAYS`], the legacy `max_age_days`),
//! `D` the market-local decision date. The same five categories and window
//! are the §7-2 thesis block list (`accumulate::thesis`, which reads them
//! from here).
//!
//! **Availability (DAT-11).** A DART list row carries a receipt *date*, no
//! instant (`AvailabilityPolicy::NEXT_SESSION`): a filing dated `F` is used
//! only by a decision on a date after `F`. The legacy counts `F = D` too
//! (`_within_age`: `0 ≤ D − F`) — a look-ahead in replay, and the one
//! deliberate difference from it.
//!
//! **Unknown is not clear.** A feed that is missing, or that does not hold
//! every filing from the window's start through the last trading day before
//! `D` (`complete_from ≤ D − 90`, `complete_through ≥ previous_session`),
//! cannot show that no block filing exists: the gate is [`EntryGate::Unknown`]
//! and the caller refuses new risk (`STRATEGY.md` §5-1 "NA = 절대 PASS 아님").
//! A block filing the feed does hold blocks whatever its coverage.
//!
//! # Exit — §7-1 ⑤ ([`exit_trigger`])
//!
//! A held lot leaves at once, whole, on a filing whose primary category is one
//! of the [`EXIT_CATEGORIES`] of `STRATEGY.md` §7-1c ⑤ — the block five
//! (감사거절·횡령·상폐·부도·거래정지) and [`DELISTING_MERGER`] (the same exit for a
//! cash-out, counted apart; module doc, "Merger causes"), whatever their grade (the legacy
//! `require_block_grade = false`) — dated on or after the lot's entry date and
//! usable at the decision (dated before `D`). A filing before the entry date
//! was known when the lot was entered: a block one kept it out, a warn one was
//! accepted then and is not news now. "assessment 없음 = 절대 발동 안 함": a
//! missing feed never fires.
//!
//! # Freeze — §4-1 약화 · §7-1c warn ([`freeze_trigger`])
//!
//! A filing of the two [`FREEZE_CATEGORIES`] — 감자 `capital_reduction`, 유증
//! `rights_issue` — is a weakening, not an exit (`STRATEGY.md` §4-1 "약화(무효화
//! 아님) … warn 공시(감자·유증) … 신규 leg 동결은 warn 공시만", §7-1c "warn =
//! 감자·유증 → 불타기 동결"; contract 51f87cd4, 2026-10-06 — until then they
//! were two of seven exit categories): the lot is kept and its new legs are
//! frozen. It is read by the exit's rules — filed since the entry, usable at
//! the decision, polled filings included — and a missing feed never freezes:
//! new risk on input that cannot decide is the A11 gate's to hold.
//! [`freeze_filings_polled`] lists every filing that freezes the lot by the same rules (the
//! absorption add's warn-freeze exception holds only when they are all its own filing).
//!
//! # Reduce — FLOW-1018 §1-5 ([`reduce_trigger_polled`])
//!
//! A filing of the four [`REDUCE_CATEGORIES`] — 감자, 불성실공시, 유증 (an SEC 8-K 3.02 and an
//! offering form read as it), CB/BW — trims a third of the held lot (정민님 10-18: 존속 위협형만
//! 전량, 그 밖 악재는 1/3 축소), once per filing: the caller names the filings it has trimmed on
//! and the worst filing among the rest is the verdict. It is read by the exit's rules (since the
//! entry, usable at the decision, polled filings included, a missing feed never fires); the
//! freeze of 감자·유증 stays as it is beside it.
//!
//! The legacy exit list (`stockbot/position/news_invalidation.py`
//! `_DEFAULT_MALAISE_CATEGORIES`) also names `dilutive_bond` (CB/BW 발행) and
//! `unfaithful_disclosure` (불성실공시); the canon exits on neither, and this module
//! follows the canon — both are reduce categories (above). The legacy polls only the current day's filings every
//! 300 s; a date-only feed is usable from the next session, so the exit fires
//! at the first decision of the next session at the earliest — unless the
//! filing was also polled (below).
//!
//! # SEC Form 8-K — the same rules in the US (owner D5, 2026-10-14: "미장도 똑같은 깊이로")
//!
//! A US filing's title is its form and items (`8-K:1.03,9.01`, the SEC events' spelling).
//! [`classify`] reads the 8-K items of [`SEC_8K_ITEMS`] as the KR category of the same event —
//! the item titles are the SEC's Form 8-K (sec.gov/files/form8-k.pdf, SEC 873 (02-25), read
//! 2026-10-14) — so the A11 block, the ⑤ exit, the freeze and the catalyst read 8-Ks with the
//! one table (no 8-K item is a positive since 2026-10-29: 1.01 is recorded, below). Several
//! items: the most negative (as the KR primary). An 8-K with none of them is
//! neutral; an offering form is `rights_issue` ("SEC offering forms", below); another form
//! (10-K, 10-Q, 4) is read as a KR title would be (nothing matches).
//! Not mapped, no 8-K item states them: 횡령·배임 (a press release or Item 8.01 at most) and
//! 거래정지 (an exchange halt is no filing). Item 3.01 covers both a continued-listing
//! deficiency or delisting notice and a voluntary transfer of the listing (another exchange — no
//! bad news), so the item number alone cannot decide it: the poll reads the 3.01 filing's text
//! (`poll_adverse_disclosures`, "US 3.01 readings") and the event carries its reading, which the
//! runner appends to the title as ` [3.01:<READING>]` (lead 6e 2026-10-14):
//! [`LISTING_READING_DEFICIENCY`] (a continued-listing deficiency or delisting notice) and
//! [`LISTING_READING_DELISTING`] (another delisting decision) read as `delisting` — the block
//! and the ⑤ exit, as 관리종목지정·상장폐지 in KR; [`LISTING_READING_CASH_OUT`] (the shares
//! paid out in cash on a merger or a tender offer) reads as [`CORPORATE_ACTION_CASH_OUT`] when the
//! 8-K closes the merger — it names Item 2.01 and the poll read the cash a share is paid (O-30,
//! 2026-11-04) — and as [`DELISTING_MERGER`] otherwise, and
//! [`LISTING_READING_CONVERSION`] (the shares converted into others) as
//! [`CORPORATE_ACTION_UNFOLLOWED`] ("Merger causes", below);
//! [`LISTING_READING_TRANSFER`] (a voluntary transfer, no deficiency named) is recorded, nothing
//! more; no reading (the text was not read or decided nothing) stays [`LISTING_NOTICE_UNJUDGED`]
//! — it blocks new risk (severity [`BLOCK_THRESHOLD`]) with its cause named and never exits a
//! lot (a good holding is not sold at market on a transfer). A 3.03 (a reverse split among them)
//! only freezes, as 감자.
//!
//! Item 5.01 (a change in control of the registrant — the KR 최대주주변경's twin) is a **record
//! category** ([`CONTROL_CHANGE`], [`RECORD_CATEGORIES`]; FLOW-1018 §1-1 J6): no severity, so it
//! never blocks, warns, freezes or exits, and it is an 8-K's primary only when no scored item is
//! named. Item 1.01 (a material definitive agreement) is one too since 2026-10-29
//! ([`MATERIAL_AGREEMENT`], lead, measured: a US 1.01 is no positive catalyst) — no 8-K item is
//! positive, so the catalyst reads none; among record categories the first item named is the
//! primary (`8-K:1.01,5.01` reads [`MATERIAL_AGREEMENT`]). A counter of 8-K events (the junk
//! filter's J3 · J5 · J6) reads every item's category with [`categories_8k`], where the one
//! primary would hide a second item.
//!
//! # SEC offering forms — 공모 증자 (FLOW-1018 §1-5 G-5, §1-1 J3)
//!
//! A US company raises equity by registering securities and selling them under a prospectus; the
//! KR 유상증자's twin. [`SEC_OFFERING_FORMS`] (`[U]`) reads these forms as `rights_issue` (the same
//! severity, the warn two's freeze) with their [`SecOffering`] kind: a registration (S-1, S-3,
//! F-1, F-3 — the capacity to issue) or a prospectus of an offering being sold (424B1, 424B3,
//! 424B4, 424B5). Deliberately not read ([`SEC_OFFERING_NOT_COUNTED`]): 424B2 (the pricing
//! supplement of shelf notes — a large bank files thousands of structured notes a year, no equity),
//! 424B7 (a resale by selling holders — the company issues nothing; the dilution was the private
//! sale's 8-K 3.02), 424B8 (a late 424 of any kind), an automatic shelf (S-3ASR, F-3ASR — a
//! well-known seasoned issuer, no distress sign), the amendments and upsizes of a registration (one
//! offering, not another) and the other registrations (S-4 a business combination, S-8 employee
//! plans). The form is read from the SEC spelling (`424B5:` — the events' and `sec_filings`' form
//! before `:`); the KR table never matches a form name.
//!
//! # Merger causes (lead 08 2026-10-14)
//!
//! A delisting or a halt a merger, a share exchange / transfer or a tender offer caused is not
//! bad news, and the three outcomes differ for a holding:
//!
//! * [`DELISTING_MERGER`] — the shares are paid out in cash (a KR tender offer's delisting): the
//!   ⑤ exit and the block as a delisting (a stock about to be cash need not be held), counted
//!   apart from the adverse exits by measurement, the desk and the report;
//! * [`CORPORATE_ACTION_CASH_OUT`] — a US 8-K 3.01 whose text reads the shares paid out in cash,
//!   filed with Item 2.01 (the acquisition completed) and a cash figure a share read from the text
//!   (O-30, 2026-11-04: LXP's merger closed 11-02 at $61.20 a share in cash, its 8-K
//!   `2.01,3.01,3.03,5.01,…` read `DELISTING_CASH_OUT`, and the ⑤ exit sold a share that no longer
//!   traded — refused 145,088 times through the night): the filing is filed when the merger
//!   closes and the listing is withdrawn, so there is nothing left to sell and nothing bad to flee
//!   — the broker pays the consideration. It blocks new risk and freezes the holding's new legs,
//!   never exits or trims; the lot closes on the broker's holding and cash
//!   (`PositionEvent::BrokerRestated`, FIX-1025 A10) once the broker states the shares gone. A
//!   cash-out reading without both (a 3.01 alone — a Chapter 11 notice naming an asset sale "in
//!   cash" among them — or a figure not read) stays [`DELISTING_MERGER`]'s exit (O-30 safety
//!   audit: a holding moving to OTC must not be frozen without a stop);
//! * [`CORPORATE_ACTION_UNFOLLOWED`] — the shares are converted into other shares (a share
//!   exchange or transfer, a stock merger, a holding-company merger): the runner cannot follow
//!   the conversion, so new risk is blocked and the holding's new legs freeze, never an automatic
//!   exit — the desk shows the holding with this cause for the owner to decide;
//! * [`MERGER_HALT`] — trading halted while a merger is reviewed (a SPAC merger): new risk
//!   blocked, nothing else — a halted share cannot be sold, and it becomes the merged company's.
//!
//! KR reads them from a `delisting` or `trading_halt` title naming one of [`MERGER_TERMS`] (not
//! reversed): a halt is [`MERGER_HALT`]; a delisting on a tender offer (공개매수) is
//! [`DELISTING_MERGER`], on a merger or a share exchange / transfer — the KR merger pays in
//! shares — [`CORPORATE_ACTION_UNFOLLOWED`]. The US reads them from the 3.01 reading.
//!
//! # Polled filings — the same session ([`entry_gate_polled`], [`exit_trigger_polled`], [`freeze_trigger_polled`])
//!
//! `STRATEGY.md` §7-1 ⑤ "폴 300초" and §9 "DART 공시 화이트리스트(… HOT 보유
//! 300s)": the poller (`stockbot_io.jobs.poll_adverse_disclosures`, lake
//! `events` `source=dart_list_poll`) records the instant **this system** first
//! saw each of today's filings of the instruments it watches
//! ([`PolledFiling::available_at_ns`], `EXACT`). Such a filing is usable by a
//! decision at or after that instant — the same session — whatever its date:
//! the DAT-11 next-session rule is for a filing whose instant is unknown, and
//! this one's is known.
//!
//! * **A11.** A usable polled block filing in `[D − 90, …]` blocks like a held
//!   one. Polls watch a few instruments for one day: they never complete the
//!   window, so coverage is still the date feed's — a block they hold blocks,
//!   their silence proves nothing.
//! * **⑤.** A usable polled filing of the five exits a lot when it became
//!   known **after the lot was entered**: after the entry decision's instant
//!   when the caller knows it, else (as for the date feed) dated on or after
//!   the entry date — protection errs toward leaving. A filing the poll had
//!   already seen when the lot was entered was known then, so the date feed's
//!   copy of it (the same `rcept_no`) is not news either. A polled filing is an
//!   assessment of its own: it fires with the date feed missing.
//! * **Freeze.** A usable polled filing of the warn two freezes a lot by the
//!   same rules.
//!
//! # Choice among several filings
//!
//! The most negative severity, then the latest date, then the greatest filing
//! id — a total order, so the same feed always names the same filing.

use chrono::{Days, NaiveDate};

use crate::accumulate::thesis::Disclosure;
use crate::accumulate::{DecisionDay, Feed, Input};

/// `DartSeverityParams.block_threshold`: a primary severity at or below it
/// blocks new risk.
pub const BLOCK_THRESHOLD: i16 = -70;
/// `DartSeverityParams.warn_threshold`.
pub const WARN_THRESHOLD: i16 = -40;
/// The entry block's look-back in calendar days (`max_age_days`).
pub const BLOCK_WINDOW_DAYS: u64 = 90;

/// `_SEVERITY_CATEGORIES`: `(category, severity, keywords)`, the legacy's
/// order.
pub const CATEGORIES: [(&str, i16, &[&str]); 15] = [
    (
        "audit_rejection",
        -100,
        &[
            "감사의견 거절",
            "감사의견거절",
            "감사의견 부적정",
            "감사의견부적정",
            "감사의견한정",
            "감사의견 한정",
        ],
    ),
    (
        "embezzlement",
        -95,
        &["횡령", "배임", "횡령·배임", "횡령ㆍ배임"],
    ),
    (
        "delisting",
        -90,
        &[
            "상장폐지",
            "상장 폐지",
            "상폐",
            "관리종목지정",
            "관리종목 지정",
        ],
    ),
    (
        "bankruptcy",
        -90,
        &["부도", "회생절차", "회생개시", "파산", "기업회생"],
    ),
    ("trading_halt", -75, &["거래정지", "매매정지"]),
    ("capital_reduction", -50, &["감자결정", "주식병합"]),
    ("unfaithful_disclosure", -50, &["불성실공시"]),
    ("rights_issue", -40, &["유상증자결정", "유상증자"]),
    (
        "dilutive_bond",
        -40,
        &["전환사채권발행결정", "신주인수권부사채권발행결정"],
    ),
    (
        "ownership_change",
        -30,
        &["주식등의대량보유", "대량보유상황보고", "최대주주변경"],
    ),
    ("inquiry", -30, &["조회공시"]),
    ("litigation", -30, &["소송등의", "가처분"]),
    (
        "major_contract",
        20,
        &["단일판매ㆍ공급계약", "단일판매·공급계약", "공급계약체결"],
    ),
    (
        "treasury_acquire",
        30,
        &["자기주식취득결정", "자기주식취득", "자사주취득"],
    ),
    ("free_share", 10, &["무상증자"]),
];

/// A 3.01 whose filing text was not read (module doc, "SEC Form 8-K"): delisting notice or
/// voluntary transfer cannot be told apart — new risk blocked, never an exit.
pub const LISTING_NOTICE_UNJUDGED: &str = "listing_notice_unjudged";

/// A 3.01 reading of the filing's text (module doc, "SEC Form 8-K"): a continued-listing
/// deficiency or delisting notice, or a delisting decision — read as `delisting`.
pub const LISTING_READING_DELISTING: &str = "DELISTING";
/// A 3.01 reading of the filing's text: a voluntary transfer of the listing, no deficiency named —
/// recorded, no category.
pub const LISTING_READING_TRANSFER: &str = "TRANSFER";

/// A 3.01 reading of the filing's text: a continued-listing deficiency or delisting notice —
/// read as `delisting`.
pub const LISTING_READING_DEFICIENCY: &str = "DELISTING_DEFICIENCY";
/// A 3.01 reading of the filing's text: the listing withdrawn as the shares are paid out in cash
/// (a cash merger, a tender offer) — read as [`DELISTING_MERGER`].
pub const LISTING_READING_CASH_OUT: &str = "DELISTING_CASH_OUT";
/// A 3.01 reading of the filing's text: the listing withdrawn as the shares are converted into
/// others (a stock merger, a share exchange, a holding-company merger) — read as
/// [`CORPORATE_ACTION_UNFOLLOWED`].
pub const LISTING_READING_CONVERSION: &str = "DELISTING_CONVERSION";

/// A delisting on a cash-out (module doc, "Merger causes"): exits and blocks as a delisting,
/// counted apart from the adverse exits.
pub const DELISTING_MERGER: &str = "delisting_merger";
/// [`DELISTING_MERGER`]'s severity: past [`BLOCK_THRESHOLD`], less negative than a delisting.
pub const DELISTING_MERGER_SEVERITY: i16 = -80;
/// A US cash-out on a merger's close (module doc, "Merger causes", O-30): blocks new risk and
/// freezes the holding's new legs, never exits or trims — the broker pays the consideration and
/// the lot closes on its holding and cash.
pub const CORPORATE_ACTION_CASH_OUT: &str = "corporate_action_cash_out";
/// A conversion into other shares the runner cannot follow (module doc, "Merger causes"): blocks
/// new risk and freezes the holding's new legs, never exits; the desk shows the holding with it.
pub const CORPORATE_ACTION_UNFOLLOWED: &str = "corporate_action_unfollowed";
/// A halt while a merger is reviewed (module doc, "Merger causes"): blocks new risk only.
pub const MERGER_HALT: &str = "merger_halt";
/// The severity of [`CORPORATE_ACTION_UNFOLLOWED`] and [`MERGER_HALT`]: past
/// [`BLOCK_THRESHOLD`], no exit.
pub const MERGER_BLOCK_SEVERITY: i16 = -72;
/// The words that name a merger cause in a KR title.
pub const MERGER_TERMS: [&str; 4] = ["합병", "주식교환", "주식이전", "공개매수"];
/// The categories a merger cause relabels (module doc, "Merger causes").
pub const MERGER_RELABELED: [&str; 2] = ["delisting", "trading_halt"];

/// The category a merger cause gives a KR title of `category` (module doc, "Merger causes");
/// `None` when the title names none, or the category is not relabeled.
pub fn merger_cause(category: &str, title: &str) -> Option<(&'static str, i16)> {
    if !MERGER_RELABELED.contains(&category) || !MERGER_TERMS.iter().any(|t| title.contains(t)) {
        return None;
    }
    Some(match category {
        "trading_halt" => (MERGER_HALT, MERGER_BLOCK_SEVERITY),
        _ if title.contains("공개매수") => (DELISTING_MERGER, DELISTING_MERGER_SEVERITY),
        _ => (CORPORATE_ACTION_UNFOLLOWED, MERGER_BLOCK_SEVERITY),
    })
}

/// The title suffix that carries a 3.01 reading (` [3.01:<READING>]`, module doc).
pub fn listing_reading_suffix(reading: &str) -> String {
    format!(" [3.01:{reading}]")
}

/// SEC Form 8-K items read as KR categories (module doc, "SEC Form 8-K") `[U]`: `(item,
/// category, the matched keyword shown)`. Severities are the categories' ([`CATEGORIES`]);
/// [`LISTING_NOTICE_UNJUDGED`]'s is [`BLOCK_THRESHOLD`].
///
/// | item | SEC title | KR category |
/// |---|---|---|
/// | 4.02 | Non-Reliance on Previously Issued Financial Statements or a Related Audit Report or Completed Interim Review | `audit_rejection` (감사의견 거절·부적정) |
/// | 1.03 | Bankruptcy or Receivership | `bankruptcy` (부도·회생) |
/// | 3.01 | Notice of Delisting or Failure to Satisfy a Continued Listing Rule or Standard; Transfer of Listing | 본문 판별: [`LISTING_READING_DELISTING`] → `delisting`(신규 금지 + 청산), [`LISTING_READING_CASH_OUT`] → 같은 8-K 에 2.01 + 주당 현금 대가가 읽혔으면 [`CORPORATE_ACTION_CASH_OUT`](신규 금지 + 동결, 청산 없음 — O-30), 아니면 [`DELISTING_MERGER`](신규 금지 + 청산), [`LISTING_READING_TRANSFER`] → 기록만, 판별 없음 → [`LISTING_NOTICE_UNJUDGED`] (신규 금지만) |
/// | 3.03 | Material Modification to Rights of Security Holders | `capital_reduction` (감자·주식병합 — a reverse split is filed here) |
/// | 3.02 | Unregistered Sales of Equity Securities | `rights_issue` (유상증자 — dilution) |
/// | 1.01 | Entry into a Material Definitive Agreement | [`MATERIAL_AGREEMENT`] (중요 계약 체결 — 기록만, 심각도 없음: 호재 아님, 2026-10-29 측정) |
/// | 5.01 | Changes in Control of Registrant | [`CONTROL_CHANGE`] (최대주주변경 — 기록만, 심각도 없음) |
pub const SEC_8K_ITEMS: [(&str, &str, &str); 7] = [
    ("4.02", "audit_rejection", "8-K Item 4.02"),
    ("1.03", "bankruptcy", "8-K Item 1.03"),
    (
        "3.01",
        LISTING_NOTICE_UNJUDGED,
        "8-K Item 3.01 (UNJUDGEABLE: 상폐 통지·자발적 이전 미판별)",
    ),
    ("3.03", "capital_reduction", "8-K Item 3.03"),
    ("3.02", "rights_issue", "8-K Item 3.02"),
    ("1.01", MATERIAL_AGREEMENT, "8-K Item 1.01 (기록: 중요 계약 체결)"),
    ("5.01", CONTROL_CHANGE, "8-K Item 5.01 (기록: 지배권 변경)"),
];

/// A change in control of the registrant (8-K Item 5.01 — the KR 최대주주변경's twin; FLOW-1018
/// §1-1 J6): a record category (module doc, "SEC Form 8-K").
pub const CONTROL_CHANGE: &str = "control_change";

/// An entry into a material definitive agreement (8-K Item 1.01): a record category (module doc,
/// "SEC Form 8-K") — the filing stays a fact (listed, counted, shown), and no positive catalyst
/// (lead 2026-10-29, the US grade diagnosis): it was read as the KR 단일판매·공급계약 (+20) from
/// 2026-10-14 (owner D5), and a US name with a 1.01 filed in the last five sessions trailed the
/// setup pool by 1.2–1.7 % over the next five sessions (t −4.2 / −3.6; `gradecheck`
/// `RESULTS_US.md`: −1.28 % pool excess, n 2,735 over 140 days). A US 1.01 names any material
/// contract — a credit agreement, a lease, an amendment, a merger agreement — not a sale.
pub const MATERIAL_AGREEMENT: &str = "material_agreement";

/// The categories that carry no severity (module doc, "SEC Form 8-K"): recorded and counted,
/// never scored — an 8-K's primary only when no scored item is named (among them, the first item
/// named).
pub const RECORD_CATEGORIES: [&str; 2] = [CONTROL_CHANGE, MATERIAL_AGREEMENT];

/// The severity of a category: [`CATEGORIES`]'; [`LISTING_NOTICE_UNJUDGED`]'s is
/// [`BLOCK_THRESHOLD`]; a record category's (and an unknown one's) `0`.
fn severity_of(category: &str) -> i16 {
    if category == LISTING_NOTICE_UNJUDGED {
        return BLOCK_THRESHOLD;
    }
    CATEGORIES
        .iter()
        .find(|(name, _, _)| *name == category)
        .map_or(0, |(_, severity, _)| *severity)
}

/// The items and the 3.01 reading of an SEC 8-K form-items text, or `None` when `text` is no 8-K.
/// A [`LISTING_READING_CASH_OUT`] reading of a merger's **close** — the same 8-K names Item 2.01
/// (completion of the acquisition) and the poll read the cash a share is paid
/// (` [3.01:DELISTING_CASH_OUT@61.20]`, [`cash_out_suffix`]) — is [`CASH_OUT_CLOSED`]; any other
/// cash-out reading stays [`LISTING_READING_CASH_OUT`] (module doc, "Merger causes").
fn parse_8k(text: &str) -> Option<(&str, Option<&str>)> {
    let (head, tags) = split_8k_tags(text);
    let reading = tags
        .iter()
        .find(|(item, _)| *item == "3.01")
        .map(|(_, reading)| *reading);
    let (form, items) = head.split_once(':').unwrap_or((head, ""));
    let reading = reading.map(|reading| match reading.split_once('@') {
        Some((LISTING_READING_CASH_OUT, cash))
            if is_cash_figure(cash) && items.split(',').any(|item| item.trim() == "2.01") =>
        {
            CASH_OUT_CLOSED
        }
        Some((reading, _)) => reading,
        None => reading,
    });
    matches!(form.trim(), "8-K" | "8-K/A").then_some((items, reading))
}

/// An 8-K title's form-items head (`8-K:1.01,3.01,9.01`) and its item tags, last first — the
/// poll's readings of the filing's text as the runner appends them (` [3.01:DELISTING]`,
/// ` [1.01:MERGER_CASH@61.20]`, `runner_inputs::sec_title`).
fn split_8k_tags(text: &str) -> (&str, Vec<(&str, &str)>) {
    let mut head = text;
    let mut tags = Vec::new();
    while let Some(stripped) = head.strip_suffix(']') {
        let Some(open) = stripped.rfind(" [") else {
            break;
        };
        let Some((item, reading)) = stripped[open + 2..].split_once(':') else {
            break;
        };
        tags.push((item, reading));
        head = &stripped[..open];
    }
    (head, tags)
}

/// A 1.01 reading of the filing's text (O-30c, 2026-11-04): the registrant agreed to be acquired
/// for cash a share — `MERGER_CASH@<cash a share>` ([`merger_cash_suffix`]).
pub const MERGER_READING_CASH: &str = "MERGER_CASH";

/// A cash merger of the company agreed and not yet closed or terminated ([`cash_merger_pending`],
/// O-30c): a share pinned to its deal price has nowhere to go, so new risk is refused — never an
/// exit, a freeze or a trim of a lot already held (lead 2026-11-04: LXP bought 10-27, 99 days
/// after its 07-20 agreement at $61.20 a share in cash).
pub const CASH_MERGER_PENDING: &str = "cash_merger_pending";

/// The title suffix of a 1.01 cash-merger reading with the cash a share is paid and, when the
/// text names it, the date the agreement is dated as of (` [1.01:MERGER_CASH@61.20~2026-07-20]`).
pub fn merger_cash_suffix(cash_per_share: &str, agreement_date: Option<&str>) -> String {
    match agreement_date {
        Some(date) => format!(" [1.01:{MERGER_READING_CASH}@{cash_per_share}~{date}]"),
        None => format!(" [1.01:{MERGER_READING_CASH}@{cash_per_share}]"),
    }
}

/// A 1.02 reading (O-30c): the merger agreement itself terminated, with the date it was dated as
/// of when the text names it (` [1.02:MERGER_TERMINATED~2026-07-20]`).
pub const TERMINATION_READING_MERGER: &str = "MERGER_TERMINATED";
/// A 2.01 reading (O-30c): the company was acquired (` [2.01:ACQUIRED]`).
pub const ACQUISITION_READING_ACQUIRED: &str = "ACQUIRED";

/// The 8-K's item tags when `title` is an 8-K, else none.
fn tags_8k(title: &str) -> Vec<(&str, &str)> {
    let (head, tags) = split_8k_tags(title.trim());
    match head.split_once(':') {
        Some((form, _)) if matches!(form.trim(), "8-K" | "8-K/A") => tags,
        _ => Vec::new(),
    }
}

/// The cash a share and the agreement date of a 1.01 cash-merger reading, or `None` when the 8-K
/// title carries none (or none a cash figure, [`is_cash_figure`]).
fn merger_reading(title: &str) -> Option<(&str, Option<&str>)> {
    tags_8k(title).into_iter().find_map(|(item, reading)| {
        let (class, rest) = reading.split_once('@')?;
        let (cash, date) = match rest.split_once('~') {
            Some((cash, date)) => (cash, Some(date).filter(|date| is_date(date))),
            None => (rest, None),
        };
        (item == "1.01" && class == MERGER_READING_CASH && is_cash_figure(cash))
            .then_some((cash, date))
    })
}

/// Whether `date` is spelled `YYYY-MM-DD`.
fn is_date(date: &str) -> bool {
    NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

/// The cash a share of a 1.01 cash-merger reading (`61.20`), or `None` when the 8-K title carries
/// none (or none a cash figure, [`is_cash_figure`]).
pub fn merger_cash(title: &str) -> Option<&str> {
    merger_reading(title).map(|(cash, _)| cash)
}

/// The cash a share a cash-out 3.01 reading carries (` [3.01:DELISTING_CASH_OUT@61.20]` → `61.20`),
/// or `None` (O-30c — what the desk's disclosure line states beside the reading).
pub fn cash_out_cash(title: &str) -> Option<&str> {
    let (_, tags) = split_8k_tags(title.trim());
    tags.iter().find_map(|(item, reading)| {
        let (class, cash) = reading.split_once('@')?;
        (*item == "3.01" && class == LISTING_READING_CASH_OUT && is_cash_figure(cash))
            .then_some(cash)
    })
}

/// Whether an 8-K title ends the pending cash merger whose agreement is dated `agreement`
/// ([`cash_merger_pending`], O-30c lead 11-04 — narrowed): a cash-out 3.01, a 2.01 the poll read
/// as the company acquired, or a 1.02 the poll read as that same agreement terminated (its date
/// named and equal). An item it cannot judge — unread, another agreement, the company acquiring —
/// ends nothing: the mark stands.
fn ends_cash_merger(title: &str, agreement: Option<&str>) -> bool {
    tags_8k(title)
        .into_iter()
        .any(|(item, reading)| match item {
            "3.01" => reading.starts_with(LISTING_READING_CASH_OUT),
            "2.01" => reading == ACQUISITION_READING_ACQUIRED,
            "1.02" => reading
                .strip_prefix(TERMINATION_READING_MERGER)
                .and_then(|rest| rest.strip_prefix('~'))
                .is_some_and(|date| agreement == Some(date)),
            _ => false,
        })
}

/// The cash merger of the company the polled 8-Ks usable at `at_ns` leave pending (O-30c): the
/// latest 1.01 that reads one ([`merger_cash`]) with no later 8-K that ends it
/// ([`ends_cash_merger`] — a cash-out 3.01, the company acquired, that agreement terminated; what
/// it cannot judge keeps the mark) — whatever its age (the A11 window is 90 days; LXP's agreement was 99
/// days old at its entry). Its [`Hit`] blocks new risk ([`MERGER_BLOCK_SEVERITY`]) and nothing
/// else.
pub fn cash_merger_pending(polled: &[PolledFiling], at_ns: i64) -> Option<Hit> {
    let mut usable: Vec<&PolledFiling> = polled
        .iter()
        .filter(|filing| filing.available_at_ns <= at_ns)
        .collect();
    usable.sort_by(|a, b| (a.available_at_ns, &a.filing).cmp(&(b.available_at_ns, &b.filing)));
    let mut pending: Option<&PolledFiling> = None;
    for filing in usable {
        if let Some(held) = pending {
            let ends = match kr_cash_reading(&held.title) {
                // KR (O-30e): the same kind's completion, withdrawal or delisting.
                Some((kind, _, _)) => kr_ends_cash_merger(&filing.title, kind),
                None => {
                    let agreement = merger_reading(&held.title).and_then(|(_, date)| date);
                    ends_cash_merger(&filing.title, agreement)
                }
            };
            // A closing 8-K may restate the agreement (1.01 beside 2.01): the close wins.
            if ends {
                pending = None;
                continue;
            }
        }
        let us = merger_cash(&filing.title).is_some() && !ends_cash_merger(&filing.title, None);
        if us || kr_cash_reading(&filing.title).is_some() {
            pending = Some(filing);
        }
    }
    pending.map(|filing| Hit {
        date: filing.date,
        filing: filing.filing.clone(),
        title: filing.title.clone(),
        classification: Classification {
            category: CASH_MERGER_PENDING,
            severity: MERGER_BLOCK_SEVERITY,
            matched_keyword: match kr_cash_reading(&filing.title) {
                Some((KR_TENDER_TAG, _, _)) => "공개매수신고서 (본문: 현금 공개매수 — 진입 제외)",
                Some(_) => "주요사항보고서 (본문: 현금 대가 합병·주식교환 — 진입 제외)",
                None => "8-K Item 1.01 (본문: 현금 합병 계약 — 진입 제외)",
            },
            reversed: false,
        },
    })
}

/// The desk's sentence of a [`CASH_MERGER_PENDING`] hit (`현금 합병 진행 중 $61.20 (2026-07-20 공시) —
/// 진입 제외`; KR `현금 합병 진행 중 15,000원 …`, a tender offer `현금 공개매수 진행 중 15,000원 …`),
/// `None` for any other hit — what a refusal of new risk leads with (O-30c, O-30e).
pub fn cash_merger_sentence(hit: &Hit) -> Option<String> {
    if hit.classification.category != CASH_MERGER_PENDING {
        return None;
    }
    if let Some((kind, won, _)) = kr_cash_reading(&hit.title) {
        let what = if kind == KR_TENDER_TAG {
            "현금 공개매수"
        } else {
            "현금 합병"
        };
        return Some(format!(
            "{what} 진행 중 {}원 ({} 공시) — 진입 제외",
            grouped_won(won),
            hit.date
        ));
    }
    let cash = merger_cash(&hit.title)?;
    Some(format!(
        "현금 합병 진행 중 ${cash} ({} 공시) — 진입 제외",
        hit.date
    ))
}

/// KR (O-30e): a cash merger or share exchange decision the runner read as the filer's shares paid
/// out in cash (a 주요사항보고서 회사합병결정 · 주식교환이전결정, `composition::kr_cash_merger`) —
/// ` [MERGER:CASH@15000~2026-07-29]`, the won a share and the board's date.
pub const KR_MERGER_TAG: &str = "MERGER";
/// KR (O-30e): a tender offer for the filer's shares the poll read with its cash price a share
/// (공개매수신고서, `poll_adverse_disclosures` "KR tender offers") — ` [TENDER:CASH@15000]`.
pub const KR_TENDER_TAG: &str = "TENDER";
/// The reading of a KR cash mark (` [MERGER:CASH@…]`, ` [TENDER:CASH@…]`).
pub const KR_CASH_READING: &str = "CASH";

/// The title suffix of a KR cash mark of `kind` ([`KR_MERGER_TAG`] or [`KR_TENDER_TAG`]): the won
/// a share and, when known, the date (` [MERGER:CASH@15000~2026-07-29]`).
pub fn kr_cash_suffix(kind: &str, won: &str, date: Option<&str>) -> String {
    match date {
        Some(date) => format!(" [{kind}:{KR_CASH_READING}@{won}~{date}]"),
        None => format!(" [{kind}:{KR_CASH_READING}@{won}]"),
    }
}

/// A KR cash mark's kind, won a share and date, or `None` when `title` carries none (or none a
/// won figure — whole won above zero).
fn kr_cash_reading(title: &str) -> Option<(&'static str, &str, Option<&str>)> {
    let (_, tags) = split_8k_tags(title.trim());
    tags.into_iter().find_map(|(item, reading)| {
        let kind = match item {
            KR_MERGER_TAG => KR_MERGER_TAG,
            KR_TENDER_TAG => KR_TENDER_TAG,
            _ => return None,
        };
        let rest = reading.strip_prefix(KR_CASH_READING)?.strip_prefix('@')?;
        let (won, date) = match rest.split_once('~') {
            Some((won, date)) => (won, Some(date).filter(|date| is_date(date))),
            None => (rest, None),
        };
        let figure = !won.is_empty()
            && won.len() <= 9
            && won.bytes().all(|b| b.is_ascii_digit())
            && won.bytes().any(|b| b != b'0');
        figure.then_some((kind, won, date))
    })
}

/// `15000` → `15,000`.
fn grouped_won(won: &str) -> String {
    let digits: Vec<char> = won.chars().collect();
    let mut out = String::new();
    for (index, digit) in digits.iter().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*digit);
    }
    out
}

/// Whether a KR filing's title ends a pending KR cash mark of `kind` (O-30e): a tender offer's
/// result report or withdrawal; a merger's or share exchange's withdrawal, cancellation or
/// completion report; either's delisting. Anything else ends nothing — the mark stands.
fn kr_ends_cash_merger(title: &str, kind: &str) -> bool {
    let (head, _) = split_8k_tags(title.trim());
    let name: String = head.chars().filter(|c| !c.is_whitespace()).collect();
    let ends = |words: &[&str]| words.iter().any(|word| name.contains(word));
    match kind {
        KR_TENDER_TAG => {
            ends(&["공개매수결과보고서"])
                || (name.contains("공개매수") && ends(&["철회", "취소"]))
                || ends(&["상장폐지"])
        }
        _ => {
            ends(&["합병", "주식교환", "주식이전"])
                && ends(&["철회", "해제", "취소", "종료보고서", "상장폐지"])
        }
    }
}

/// The kernel's own reading of a [`LISTING_READING_CASH_OUT`] on a merger's close
/// ([`parse_8k`]): Item 2.01 named beside it and the cash a share is paid read (O-30 safety
/// audit, 2026-11-04). Never a title's spelling — a title states the cash-out and its figure.
const CASH_OUT_CLOSED: &str = "DELISTING_CASH_OUT_CLOSED";

/// Whether `cash` is a cash figure as the poll states it (`61.20`): digits, one point, two
/// decimals, above zero.
fn is_cash_figure(cash: &str) -> bool {
    let Some((whole, cents)) = cash.split_once('.') else {
        return false;
    };
    !whole.is_empty()
        && whole.len() <= 5
        && cents.len() == 2
        && whole
            .bytes()
            .chain(cents.bytes())
            .all(|b| b.is_ascii_digit())
        && whole.bytes().chain(cents.bytes()).any(|b| b != b'0')
}

/// The title suffix of a cash-out reading with the cash a share is paid (` [3.01:DELISTING_CASH_OUT@61.20]`,
/// [`parse_8k`]).
pub fn cash_out_suffix(cash_per_share: &str) -> String {
    listing_reading_suffix(&format!("{LISTING_READING_CASH_OUT}@{cash_per_share}"))
}

/// What one 8-K item reads as — `(category, severity, matched keyword)` — with the 3.01 reading of
/// the filing's text applied (module doc); `None` when the item maps to nothing.
fn item_category(item: &str, reading: Option<&str>) -> Option<(&'static str, i16, &'static str)> {
    match (item, reading) {
        // The 3.01 reading of the filing's text decides it (module doc).
        ("3.01", Some(LISTING_READING_TRANSFER)) => None,
        ("3.01", Some(LISTING_READING_DEFICIENCY)) => Some((
            "delisting",
            severity_of("delisting"),
            "8-K Item 3.01 (본문: 상장 기준 미달·상폐 통지)",
        )),
        ("3.01", Some(LISTING_READING_DELISTING)) => Some((
            "delisting",
            severity_of("delisting"),
            "8-K Item 3.01 (본문: 상장폐지)",
        )),
        // A cash-out on the merger's close (2.01 and the cash a share is paid): nothing left to
        // sell, the broker pays (O-30). Any other cash-out reading — a 3.01 alone, a figure not
        // read — exits as a delisting on a cash-out (O-30 safety audit: a Chapter 11 notice that
        // names an asset sale "in cash" must not freeze a holding that drops to OTC).
        ("3.01", Some(CASH_OUT_CLOSED)) => Some((
            CORPORATE_ACTION_CASH_OUT,
            MERGER_BLOCK_SEVERITY,
            "8-K Item 3.01 (본문: 현금 합병 — 상장폐지, 증권사 정산 대기)",
        )),
        ("3.01", Some(LISTING_READING_CASH_OUT)) => Some((
            DELISTING_MERGER,
            DELISTING_MERGER_SEVERITY,
            "8-K Item 3.01 (본문: 현금 합병·공개매수 상장폐지)",
        )),
        ("3.01", Some(LISTING_READING_CONVERSION)) => Some((
            CORPORATE_ACTION_UNFOLLOWED,
            MERGER_BLOCK_SEVERITY,
            "8-K Item 3.01 (본문: 다른 주식으로 전환되는 상장폐지)",
        )),
        _ => SEC_8K_ITEMS
            .iter()
            .find(|(number, _, _)| *number == item)
            .map(|(_, category, keyword)| (*category, severity_of(category), *keyword)),
    }
}

/// Every category the items of an SEC 8-K form-items text name, in item order, each once — the
/// 3.01 reading applied as [`classify_8k`] applies it, a record category included — or `None` when
/// `text` is no 8-K (module doc, "SEC Form 8-K"). What a counter of 8-K events reads: an 8-K of
/// 3.02 and 4.02 counts as dilution and as an audit event, where its primary is the audit alone.
pub fn categories_8k(text: &str) -> Option<Vec<&'static str>> {
    let (items, reading) = parse_8k(text)?;
    let mut out: Vec<&'static str> = Vec::new();
    for item in items.split(',').map(str::trim) {
        if let Some((category, _, _)) = item_category(item, reading)
            && !out.contains(&category)
        {
            out.push(category);
        }
    }
    Some(out)
}

/// The [`Classification`] of an SEC 8-K form-items text (`8-K:1.03,9.01`, `8-K/A:4.02`, with a
/// 3.01 reading `8-K:3.01,9.01 [3.01:DELISTING]`), or `None` when `text` is no 8-K (module doc,
/// "SEC Form 8-K"): the most negative scored item; a record category only when no scored item is
/// named.
pub fn classify_8k(text: &str) -> Option<Classification> {
    let (items, reading) = parse_8k(text)?;
    let primary = items
        .split(',')
        .map(str::trim)
        .filter_map(|item| item_category(item, reading))
        .min_by_key(|(category, severity, _)| (RECORD_CATEGORIES.contains(category), *severity));
    Some(match primary {
        Some((category, severity, matched_keyword)) => Classification {
            category,
            severity,
            matched_keyword,
            reversed: false,
        },
        None => Classification {
            category: NEUTRAL,
            severity: 0,
            matched_keyword: "",
            reversed: false,
        },
    })
}

/// What a US offering form is (module doc, "SEC offering forms").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SecOffering {
    /// A registration of securities to sell (S-1, S-3, F-1, F-3 — no automatic shelf): the
    /// capacity to issue.
    Registration,
    /// The prospectus of an offering being sold (424B1, 424B3, 424B4, 424B5).
    Prospectus,
}

impl SecOffering {
    /// Its code (`REGISTRATION` · `PROSPECTUS`).
    pub fn code(self) -> &'static str {
        match self {
            SecOffering::Registration => "REGISTRATION",
            SecOffering::Prospectus => "PROSPECTUS",
        }
    }
}

/// SEC forms read as `rights_issue` (유상증자 — module doc, "SEC offering forms") `[U]`: `(form,
/// kind, the matched keyword shown)`.
pub const SEC_OFFERING_FORMS: [(&str, SecOffering, &str); 8] = [
    (
        "S-1",
        SecOffering::Registration,
        "SEC S-1 (증권 등록 — 공모 증자)",
    ),
    (
        "S-3",
        SecOffering::Registration,
        "SEC S-3 (일괄 등록 — 공모 증자 여력)",
    ),
    (
        "F-1",
        SecOffering::Registration,
        "SEC F-1 (외국 발행인 증권 등록 — 공모 증자)",
    ),
    (
        "F-3",
        SecOffering::Registration,
        "SEC F-3 (외국 발행인 일괄 등록 — 공모 증자 여력)",
    ),
    (
        "424B1",
        SecOffering::Prospectus,
        "SEC 424B1 (공모 증자 투자설명서)",
    ),
    (
        "424B3",
        SecOffering::Prospectus,
        "SEC 424B3 (공모 증자 투자설명서)",
    ),
    (
        "424B4",
        SecOffering::Prospectus,
        "SEC 424B4 (공모 증자 확정 투자설명서)",
    ),
    (
        "424B5",
        SecOffering::Prospectus,
        "SEC 424B5 (일괄 등록 발행 투자설명서)",
    ),
];

/// Offering-family SEC forms deliberately not read as an offering (module doc, "SEC offering
/// forms").
pub const SEC_OFFERING_NOT_COUNTED: [&str; 16] = [
    "424B2", "424B7", "424B8", "S-3ASR", "F-3ASR", "S-1/A", "S-3/A", "F-1/A", "F-3/A", "S-1MEF",
    "S-3MEF", "F-1MEF", "F-3MEF", "POS AM", "S-4", "S-8",
];

/// The form of an SEC form text (`424B5:`, `S-3`) — the part before `:`, trimmed.
fn sec_form(text: &str) -> &str {
    text.split_once(':').map_or(text, |(form, _)| form).trim()
}

/// The offering kind of an SEC form text (`424B5:` — the SEC events' and `sec_filings`' spelling,
/// the items after `:` not read), or `None` when the form is no counted offering (module doc,
/// "SEC offering forms").
pub fn sec_offering(text: &str) -> Option<SecOffering> {
    let form = sec_form(text);
    SEC_OFFERING_FORMS
        .iter()
        .find(|(name, _, _)| *name == form)
        .map(|(_, kind, _)| *kind)
}

/// The [`Classification`] of an SEC offering form text (`rights_issue`), or `None` when `text` is
/// no counted offering form (module doc, "SEC offering forms").
pub fn classify_offering(text: &str) -> Option<Classification> {
    let form = sec_form(text);
    let &(_, _, matched_keyword) = SEC_OFFERING_FORMS
        .iter()
        .find(|(name, _, _)| *name == form)?;
    Some(Classification {
        category: "rights_issue",
        severity: severity_of("rights_issue"),
        matched_keyword,
        reversed: false,
    })
}

/// `_REVERSAL_TERMS`: neutralise a reversible negative title.
pub const REVERSAL_TERMS: [&str; 5] = ["해제", "해소", "철회", "취소", "거래재개"];
/// `_POSITIVE_REVERSAL_TERMS`: neutralise a positive title.
pub const POSITIVE_REVERSAL_TERMS: [&str; 5] = ["해지", "해제", "철회", "취소", "처분"];
/// `_NON_REVERSIBLE_CATEGORIES`: never neutralised by a reversal term.
pub const NON_REVERSIBLE: [&str; 4] =
    ["audit_rejection", "embezzlement", "delisting", "bankruptcy"];

/// `STRATEGY.md` §7-1c ⑤ 악재공시 즉시 전량청산: the block five (감사거절·횡령·
/// 상폐·부도·거래정지) and [`DELISTING_MERGER`] — a cash-out exits the same way, not as bad news
/// (module doc, "Merger causes"). 감자·유증 left the list on 2026-10-06 (51f87cd4) for
/// [`FREEZE_CATEGORIES`].
pub const EXIT_CATEGORIES: [&str; 6] = [
    "audit_rejection",
    "embezzlement",
    "delisting",
    "bankruptcy",
    "trading_halt",
    DELISTING_MERGER,
];

/// `STRATEGY.md` §4-1 약화 · §7-1c "warn = 감자·유증 → 불타기 동결": a filing of
/// these weakens the scenario and freezes the lot's new legs; it never exits
/// the lot (module doc, "Freeze").
pub const FREEZE_CATEGORIES: [&str; 2] = ["capital_reduction", "rights_issue"];

/// FLOW-1018 §1-5: a filing of these trims a third of a held lot, once per filing (module doc,
/// "Reduce") — the existential [`EXIT_CATEGORIES`] still sell the whole lot.
pub const REDUCE_CATEGORIES: [&str; 4] = [
    "capital_reduction",
    "unfaithful_disclosure",
    "rights_issue",
    "dilutive_bond",
];

/// `category` of a title no keyword matched.
pub const NEUTRAL: &str = "neutral";
/// `category` of a title a reversal term neutralised.
pub const REVERSED: &str = "reversed";

/// `DisclosureClassification` of one title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Classification {
    /// A [`CATEGORIES`] name, [`NEUTRAL`] or [`REVERSED`].
    pub category: &'static str,
    /// The primary severity; `0` when neutral or reversed.
    pub severity: i16,
    /// The primary's matched keyword; empty when neutral.
    pub matched_keyword: &'static str,
    /// A reversal term neutralised the primary.
    pub reversed: bool,
}

impl Classification {
    /// The legacy `block_entry`: the primary blocks new risk (A11).
    pub const fn blocks_entry(&self) -> bool {
        self.severity <= BLOCK_THRESHOLD
    }

    /// The legacy `warn`.
    pub const fn warns(&self) -> bool {
        self.severity <= WARN_THRESHOLD
    }

    /// One of the §7-1 ⑤ five.
    pub fn exits(&self) -> bool {
        EXIT_CATEGORIES.contains(&self.category)
    }

    /// One of the §7-1c warn two — or a conversion the runner cannot follow, or a cash-out on a
    /// merger's close (module doc, "Merger causes") — freezes new legs, never exits.
    pub fn freezes(&self) -> bool {
        FREEZE_CATEGORIES.contains(&self.category)
            || self.category == CORPORATE_ACTION_UNFOLLOWED
            || self.category == CORPORATE_ACTION_CASH_OUT
    }

    /// One of the FLOW-1018 §1-5 four: trims a third of a held lot, never exits it.
    pub fn reduces(&self) -> bool {
        REDUCE_CATEGORIES.contains(&self.category)
    }
}

/// `classify_disclosure(title)` (module doc): an SEC 8-K's items ([`classify_8k`]) or offering form
/// ([`classify_offering`]) first, else the KR title table.
pub fn classify(title: &str) -> Classification {
    let text = title.trim();
    if let Some(classification) = classify_8k(text) {
        return classification;
    }
    if let Some(classification) = classify_offering(text) {
        return classification;
    }
    let mut primary: Option<(&'static str, i16, &'static str)> = None;
    if !text.is_empty() {
        for (category, severity, keywords) in CATEGORIES {
            let Some(keyword) = keywords.iter().copied().find(|k| text.contains(k)) else {
                continue;
            };
            if primary.is_none_or(|(_, best, _)| severity < best) {
                primary = Some((category, severity, keyword));
            }
        }
    }
    let Some((category, severity, matched_keyword)) = primary else {
        return Classification {
            category: NEUTRAL,
            severity: 0,
            matched_keyword: "",
            reversed: false,
        };
    };
    let reversed = if severity < 0 {
        !NON_REVERSIBLE.contains(&category) && REVERSAL_TERMS.iter().any(|t| text.contains(t))
    } else {
        severity > 0 && POSITIVE_REVERSAL_TERMS.iter().any(|t| text.contains(t))
    };
    if reversed {
        return Classification {
            category: REVERSED,
            severity: 0,
            matched_keyword,
            reversed: true,
        };
    }
    // A delisting or a halt a merger caused (module doc, "Merger causes").
    if let Some((category, severity)) = merger_cause(category, text) {
        return Classification {
            category,
            severity,
            matched_keyword,
            reversed: false,
        };
    }
    Classification {
        category,
        severity,
        matched_keyword,
        reversed: false,
    }
}

/// One classified filing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The receipt date (`rcept_dt`).
    pub date: NaiveDate,
    /// The filing id (`rcept_no`).
    pub filing: String,
    pub title: String,
    pub classification: Classification,
}

impl Hit {
    /// `<category> <date> <filing> "<title>"` — the evidence a row or a
    /// decision states.
    pub fn describe(&self) -> String {
        format!(
            "{} (severity {}) {} {} \"{}\"",
            self.classification.category,
            self.classification.severity,
            self.date,
            self.filing,
            self.title
        )
    }
}

/// The A11 verdict for a new-risk decision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EntryGate {
    /// Every filing of the window is held and none blocks.
    Clear,
    /// A block filing is in the window.
    Blocked(Hit),
    /// The feed cannot show the window clear (why).
    Unknown(String),
}

/// The §7-1 ⑤ verdict for a held lot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExitTrigger {
    /// No adverse filing since the entry among those held.
    None,
    /// Leave on this filing.
    Exit(Hit),
    /// No feed: never fires (why).
    Unknown(String),
}

impl ExitTrigger {
    fn of(found: Result<Option<Hit>, String>) -> ExitTrigger {
        match found {
            Ok(Some(hit)) => ExitTrigger::Exit(hit),
            Ok(None) => ExitTrigger::None,
            Err(why) => ExitTrigger::Unknown(why),
        }
    }
}

/// The §4-1 약화 · §7-1c verdict for a held lot (module doc, "Freeze").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FreezeTrigger {
    /// No 감자·유증 filing since the entry among those held.
    None,
    /// Freeze the lot's new legs on this filing; the lot is kept.
    Freeze(Hit),
    /// No feed: never freezes (why).
    Unknown(String),
}

impl FreezeTrigger {
    fn of(found: Result<Option<Hit>, String>) -> FreezeTrigger {
        match found {
            Ok(Some(hit)) => FreezeTrigger::Freeze(hit),
            Ok(None) => FreezeTrigger::None,
            Err(why) => FreezeTrigger::Unknown(why),
        }
    }
}

/// The FLOW-1018 §1-5 verdict for a held lot (module doc, "Reduce").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReduceTrigger {
    /// No reduce filing since the entry the lot has not trimmed on.
    None,
    /// Trim a third of the lot on this filing.
    Reduce(Hit),
    /// No feed: never trims (why).
    Unknown(String),
}

impl ReduceTrigger {
    fn of(found: Result<Option<Hit>, String>) -> ReduceTrigger {
        match found {
            Ok(Some(hit)) => ReduceTrigger::Reduce(hit),
            Ok(None) => ReduceTrigger::None,
            Err(why) => ReduceTrigger::Unknown(why),
        }
    }
}

fn feed_of(input: &Input<Feed<Disclosure>>) -> Result<&Feed<Disclosure>, String> {
    match input {
        Input::Present(feed) => Ok(feed),
        Input::Missing(why) => Err(format!("공시 목록 없음: {why}")),
        Input::Unsupported(why) => Err(format!("공시 목록 원천 없음: {why}")),
    }
}

/// The worst filing among `hits` (module doc, "Choice").
fn worst(hits: impl Iterator<Item = Hit>) -> Option<Hit> {
    hits.min_by(rank)
}

/// The "Choice" order: the worse filing first.
fn rank(a: &Hit, b: &Hit) -> std::cmp::Ordering {
    a.classification
        .severity
        .cmp(&b.classification.severity)
        .then_with(|| b.date.cmp(&a.date))
        .then_with(|| b.filing.cmp(&a.filing))
}

/// The worse of two filings ([`rank`]).
fn worse(a: Hit, b: Hit) -> Hit {
    if rank(&b, &a).is_lt() { b } else { a }
}

fn hits<'a>(
    feed: &'a Feed<Disclosure>,
    from: NaiveDate,
    day: DecisionDay,
    keep: impl Fn(&Classification) -> bool + 'a,
) -> impl Iterator<Item = Hit> + 'a {
    feed.records
        .iter()
        .filter(move |d| d.date >= from && d.date < day.date)
        .filter_map(move |d| {
            let classification = classify(&d.title);
            keep(&classification).then(|| Hit {
                date: d.date,
                filing: d.filing.clone(),
                title: d.title.clone(),
                classification,
            })
        })
}

/// A11 on `day` (module doc, "Entry").
pub fn entry_gate(disclosures: &Input<Feed<Disclosure>>, day: DecisionDay) -> EntryGate {
    let feed = match feed_of(disclosures) {
        Ok(feed) => feed,
        Err(why) => return EntryGate::Unknown(why),
    };
    let Some(start) = day.date.checked_sub_days(Days::new(BLOCK_WINDOW_DAYS)) else {
        return EntryGate::Unknown(format!("{} 의 90일 창을 셀 수 없음", day.date));
    };
    if let Some(hit) = worst(hits(feed, start, day, Classification::blocks_entry)) {
        return EntryGate::Blocked(hit);
    }
    if feed.complete_from > start || feed.complete_through < day.previous_session {
        return EntryGate::Unknown(format!(
            "공시 목록이 {} ~ {} 만 빠짐없이 가짐 — {start} ~ {} 를 덮지 못함",
            feed.complete_from, feed.complete_through, day.previous_session
        ));
    }
    EntryGate::Clear
}

/// The worst filing of `keep` a lot entered on `entered` reads on `day` in
/// the date feed (module doc, "Exit"), leaving out the filings of `taken`; `Err` = the feed
/// cannot be read. A lot whose entry date is unknown reads the whole [`BLOCK_WINDOW_DAYS`] window.
fn lot_filing(
    disclosures: &Input<Feed<Disclosure>>,
    day: DecisionDay,
    entered: Option<NaiveDate>,
    keep: fn(&Classification) -> bool,
    taken: &[String],
) -> Result<Option<Hit>, String> {
    let feed = feed_of(disclosures)?;
    let from = entered
        .or_else(|| day.date.checked_sub_days(Days::new(BLOCK_WINDOW_DAYS)))
        .ok_or_else(|| format!("{} 의 창을 셀 수 없음", day.date))?;
    Ok(worst(
        hits(feed, from, day, keep).filter(|hit| !taken.contains(&hit.filing)),
    ))
}

/// §7-1 ⑤ on `day` for a lot entered on `entered` (module doc, "Exit"). A
/// lot whose entry date is unknown reads the whole [`BLOCK_WINDOW_DAYS`]
/// window — protection errs toward leaving.
pub fn exit_trigger(
    disclosures: &Input<Feed<Disclosure>>,
    day: DecisionDay,
    entered: Option<NaiveDate>,
) -> ExitTrigger {
    ExitTrigger::of(lot_filing(
        disclosures,
        day,
        entered,
        Classification::exits,
        &[],
    ))
}

/// §4-1 약화 · §7-1c on `day` for a lot entered on `entered` (module doc,
/// "Freeze"), by the rules of [`exit_trigger`].
pub fn freeze_trigger(
    disclosures: &Input<Feed<Disclosure>>,
    day: DecisionDay,
    entered: Option<NaiveDate>,
) -> FreezeTrigger {
    FreezeTrigger::of(lot_filing(
        disclosures,
        day,
        entered,
        Classification::freezes,
        &[],
    ))
}

/// One filing a poll saw at a known instant (module doc, "Polled filings").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolledFiling {
    /// The receipt date (`rcept_dt`).
    pub date: NaiveDate,
    /// The filing id (`rcept_no`).
    pub filing: String,
    pub title: String,
    /// The first poll that saw it: the earliest instant this system knew it.
    pub available_at_ns: i64,
}

impl PolledFiling {
    fn hit(&self) -> Hit {
        Hit {
            date: self.date,
            filing: self.filing.clone(),
            title: self.title.clone(),
            classification: classify(&self.title),
        }
    }
}

/// A11 on `day` at `at_ns` over the date feed and the polled filings (module
/// doc, "Polled filings"): a usable polled block filing blocks — and a pending cash merger of the
/// company, whatever its age ([`cash_merger_pending`], O-30c); otherwise the
/// date feed decides, as [`entry_gate`].
pub fn entry_gate_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    at_ns: i64,
) -> EntryGate {
    let start = day.date.checked_sub_days(Days::new(BLOCK_WINDOW_DAYS));
    let polled_block = worst(
        polled
            .iter()
            .filter(|p| p.available_at_ns <= at_ns && start.is_some_and(|start| p.date >= start))
            .map(PolledFiling::hit)
            .filter(|hit| hit.classification.blocks_entry()),
    );
    // O-30c: a cash merger agreed and not closed or terminated blocks whatever its age.
    let polled_block = match (polled_block, cash_merger_pending(polled, at_ns)) {
        (Some(block), Some(pending)) => Some(worse(block, pending)),
        (block, pending) => block.or(pending),
    };
    let dated = entry_gate(disclosures, day);
    let Some(polled_block) = polled_block else {
        return dated;
    };
    match dated {
        EntryGate::Blocked(held) => EntryGate::Blocked(worse(held, polled_block)),
        EntryGate::Clear | EntryGate::Unknown(_) => EntryGate::Blocked(polled_block),
    }
}

/// The worst filing of `keep` a lot entered on `entered` — at `entered_at_ns`
/// when the caller knows the entry decision's instant — reads on `day` at
/// `at_ns` over the date feed and the polled filings (module doc, "Polled
/// filings"), leaving out the filings of `taken`; `Err` = neither the date feed nor a usable poll
/// can decide.
fn lot_filing_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    entered: Option<NaiveDate>,
    (entered_at_ns, at_ns): (Option<i64>, i64),
    keep: fn(&Classification) -> bool,
    taken: &[String],
) -> Result<Option<Hit>, String> {
    let usable = polled.iter().filter(|p| p.available_at_ns <= at_ns);
    // Known when the lot was entered: not news, in either feed.
    let known_at_entry: Vec<&str> = match entered_at_ns {
        Some(entry) => usable
            .clone()
            .filter(|p| p.available_at_ns <= entry)
            .map(|p| p.filing.as_str())
            .collect(),
        None => Vec::new(),
    };
    let window_from = entered.or_else(|| day.date.checked_sub_days(Days::new(BLOCK_WINDOW_DAYS)));
    let polled_hit = worst(
        usable
            .filter(|p| match entered_at_ns {
                Some(entry) => p.available_at_ns > entry,
                None => window_from.is_some_and(|from| p.date >= from),
            })
            .map(PolledFiling::hit)
            .filter(|hit| keep(&hit.classification) && !taken.contains(&hit.filing)),
    );
    // The date feed, without the filings the poll had seen by the entry.
    let dated = match (disclosures, window_from) {
        (Input::Present(feed), Some(from)) if !known_at_entry.is_empty() => {
            Ok(worst(hits(feed, from, day, keep).filter(|hit| {
                !known_at_entry.contains(&hit.filing.as_str()) && !taken.contains(&hit.filing)
            })))
        }
        _ => lot_filing(disclosures, day, entered, keep, taken),
    };
    match (dated, polled_hit) {
        (Ok(Some(held)), Some(polled)) => Ok(Some(worse(held, polled))),
        (_, Some(polled)) => Ok(Some(polled)),
        (dated, None) => dated,
    }
}

/// §7-1 ⑤ on `day` at `at_ns` for a lot entered on `entered` — at
/// `entered_at_ns` when the caller knows the entry decision's instant — over
/// the date feed and the polled filings (module doc, "Polled filings").
pub fn exit_trigger_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    entered: Option<NaiveDate>,
    entered_at_ns: Option<i64>,
    at_ns: i64,
) -> ExitTrigger {
    ExitTrigger::of(lot_filing_polled(
        disclosures,
        polled,
        day,
        entered,
        (entered_at_ns, at_ns),
        Classification::exits,
        &[],
    ))
}

/// §4-1 약화 · §7-1c on `day` at `at_ns` (module doc, "Freeze"), by the rules
/// of [`exit_trigger_polled`].
pub fn freeze_trigger_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    entered: Option<NaiveDate>,
    entered_at_ns: Option<i64>,
    at_ns: i64,
) -> FreezeTrigger {
    FreezeTrigger::of(lot_filing_polled(
        disclosures,
        polled,
        day,
        entered,
        (entered_at_ns, at_ns),
        Classification::freezes,
        &[],
    ))
}

/// Every filing that freezes the lot on `day` at `at_ns` (module doc, "Freeze"), by the rules of
/// [`freeze_trigger_polled`], worst first — its first is that verdict's filing. Input that cannot
/// decide ends the list as it decides no freeze ([`FreezeTrigger::Unknown`]): the US date feed is
/// never present, so its list is its polled filings. FLOW-1018 §1-5 rule 4 (lead 10-18): the
/// absorption add of a filing is spared the warn freeze only when every filing here is that one.
pub fn freeze_filings_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    entered: Option<NaiveDate>,
    entered_at_ns: Option<i64>,
    at_ns: i64,
) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    let mut taken: Vec<String> = Vec::new();
    while let Ok(Some(hit)) = lot_filing_polled(
        disclosures,
        polled,
        day,
        entered,
        (entered_at_ns, at_ns),
        Classification::freezes,
        &taken,
    ) {
        taken.push(hit.filing.clone());
        hits.push(hit);
    }
    hits
}

/// FLOW-1018 §1-5 on `day` at `at_ns` (module doc, "Reduce"), by the rules of
/// [`exit_trigger_polled`]: the worst reduce filing since the entry that is not one of `taken`
/// (the filings the lot has trimmed on).
pub fn reduce_trigger_polled(
    disclosures: &Input<Feed<Disclosure>>,
    polled: &[PolledFiling],
    day: DecisionDay,
    (entered, entered_at_ns): (Option<NaiveDate>, Option<i64>),
    at_ns: i64,
    taken: &[String],
) -> ReduceTrigger {
    ReduceTrigger::of(lot_filing_polled(
        disclosures,
        polled,
        day,
        entered,
        (entered_at_ns, at_ns),
        Classification::reduces,
        taken,
    ))
}
