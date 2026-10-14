//! Adverse disclosures for the Shadow runner: the `STRATEGY.md` §5-1 A11
//! entry gate the planner holds new risk to ([`entry_gate`] →
//! `plan.rs` gate 3), the §7-1 ⑤ protective exit's input ([`disclosure_source`] →
//! `ManageRuntime::on_disclosure`, the feature layer's `adverse_disclosure`, exit x1) and the
//! §4-1 약화 · §7-1c freeze of a lot's new legs on a 감자·유증 filing
//! ([`ExitMemo::freeze_trigger`] → the runner's add block and
//! `InstrumentGates::warn_freeze`; the lot is kept). The rules are the
//! kernel's (`stock_strategy::disclosure`); this module only finds their
//! input and the decision day.
//!
//! # Input
//!
//! The `disclosures` input of the `acc_inputs.v1` snapshot admissible at the
//! decision instant (`acc_inputs.rs`, `AccInputBook::admissible`) — the DART
//! list (`pblntf_ty` B 주요사항보고 and I 거래소공시) the producer writes for every
//! listed KR filer, the same feed the §7-2 thesis reads. Rows are dated
//! without an instant, so a filing is used from the session after its date
//! (DAT-11); a snapshot is admitted only `ADMISSION_DELAY_NS` after it was
//! produced, which a replay of the same instants reproduces exactly.
//!
//! # The 300 s poll — the same session
//!
//! `STRATEGY.md` §7-1 ⑤ "폴 300초" and §9 "DART 공시 화이트리스트(… HOT 보유
//! 300s)": the poll (`stockbot_io.jobs.poll_adverse_disclosures`, lake
//! `events` `source=dart_list_poll`, read by `runner_inputs.rs`) records the
//! instant this system first saw each of today's filings — every listed
//! company's since 2026-10-14 (lead 6e). Such a filing is usable from its admission instant — the same
//! session — whatever its date (`stock_strategy::disclosure`
//! `entry_gate_polled` / `exit_trigger_polled`): a block filing the poll holds
//! blocks new risk, and an exit filing fires the exit, also when no snapshot
//! is admissible. The poll reads one day, so it never completes the A11
//! window: its silence proves nothing there, and the date feed's coverage
//! still decides "clear". The entry instant of a lot is not kept, so
//! a polled filing counts for its exit when it is dated on or after the
//! entry's date — protection errs toward leaving. A hit the poll holds names
//! its source `dart_list_poll`.
//!
//! # Markets
//!
//! KR reads the DART list and poll. The US reads the SEC 8-Ks the same way (owner D5,
//! 2026-10-14: "미장도 똑같은 깊이로"): the kernel's [`disclosure::classify`] reads an 8-K's
//! items as the KR category of the same event (`stock_strategy::disclosure::SEC_8K_ITEMS` —
//! 4.02 / 1.03 block and exit, 3.01 by the poll's reading of its text — a delisting notice
//! blocks and exits, a voluntary transfer is recorded, unread it blocks new risk only
//! (`runner_inputs::sec_title`) — 3.02 / 3.03 freeze, 1.01 the catalyst's positive), the
//! runner hands the instrument's 8-K events (lake `events`, SB-54) as the polled filings — each
//! usable from its receipt, the same session — and the A11 window's "clear" needs the SEC fetch
//! receipts to cover it ([`us_feed`]): the union of what the knowable receipts read, as the
//! KR date feed's `complete_from ..= complete_through`. A window they do not cover is
//! [`DisclosureGate::Unknown`] — new risk refused `DATA_NOT_READY`, as KR without a snapshot.
//!
//! # Catalyst coverage
//!
//! [`catalyst`] reads the decision day's filings: a positive one is today's catalyst. "None
//! today" is a reading only where a receipt states the day's list read whole
//! ([`DayReceipts`], [`day_covered`]; lead 6e 2026-10-14): KR a `dart_list_receipts.v1`
//! receipt of the decision day (the poll read every page of types I and B — where the
//! catalyst's positives are filed — and kept every listed filing, through the read's start),
//! US a SEC fetch receipt of the instrument fetched on the decision day (New York). Covered,
//! no filing is a known none through [`CatalystReading::Read`]'s `covered_through`;
//! otherwise it is unread and says so ([`DAY_UNREAD_CAUSE`]) — never a zero.
//!
//! # Unknown
//!
//! KR with no snapshot admissible, no snapshot directory, an instrument the
//! snapshot does not list, a feed short of the window or a decision date the
//! calendar cannot place is [`DisclosureGate::Unknown`]: the planner refuses
//! new risk `DATA_NOT_READY` (`STRATEGY.md` §5-1 "NA = 절대 PASS 아님"). An
//! exit never fires on unknown input ("assessment 없음 = 절대 발동 안 함"), and
//! a freeze neither — an add on unknown input is held by the A11 gate itself.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{DecisionDay, Feed, Input};
use stock_strategy::disclosure::{self, EntryGate, FreezeTrigger, Hit, PolledFiling};

use super::acc_inputs::AccInputBook;
use super::derive_acc::walk;
use super::runner_inputs::{ListReceipt, SecReceipt};

/// Whether the A11 and §7-1 ⑤ rules apply to `market` (module doc).
pub const fn applies(market: MarketId) -> bool {
    matches!(market, MarketId::Kr)
}

/// What the planner reads for one instrument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisclosureGate {
    /// No disclosure rule for the market (module doc, "Markets").
    NotApplicable,
    /// Every filing of the window is held and none blocks.
    Clear {
        /// The snapshot read (`AccSnapshot::id`).
        source: String,
    },
    /// A block filing is in the window.
    Blocked {
        /// The snapshot read.
        source: String,
        /// The filing.
        hit: Hit,
    },
    /// The input cannot decide (why).
    Unknown {
        /// Why, with the snapshot when one was read.
        reason: String,
    },
}

/// The decision day of `at_ns` on `calendar`: the market-local date and the
/// trading day before it.
fn decision_day(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    at_ns: i64,
) -> Option<DecisionDay> {
    let date = local_datetime(at_ns, market_tz(market)).date_naive();
    let previous_session = walk(calendar, date, false)?;
    Some(DecisionDay {
        date,
        previous_session,
    })
}

/// The source named for a hit: the poll when it holds the filing, else the
/// snapshot read.
fn source_of(hit: &Hit, polled: &[PolledFiling], snapshot: Option<&str>) -> String {
    if polled.iter().any(|filing| filing.filing == hit.filing) {
        POLL_SOURCE.to_owned()
    } else {
        snapshot.unwrap_or(POLL_SOURCE).to_owned()
    }
}

/// The source a polled hit names (module doc, "The 300 s poll").
pub const POLL_SOURCE: &str = "dart_list_poll";

/// Why no snapshot is read at `at_ns`.
fn no_snapshot(book: Option<&AccInputBook>, market: MarketId, at_ns: i64) -> String {
    if book.and_then(AccInputBook::dir).is_none() {
        "no acc_inputs.v1 directory is named — the disclosure list is not read".to_owned()
    } else {
        format!(
            "no {} acc_inputs.v1 snapshot is admissible at {at_ns}",
            market.code()
        )
    }
}

/// The source a US hit or a clear reading names: the SEC events and their fetch receipts.
pub const SEC_SOURCE: &str = "sec_8k_events";

/// The US date feed of the A11 window (module doc, "Markets"): the instrument's 8-Ks usable at
/// `at_ns` as records, complete over the union of what its knowable fetch receipts read — a
/// receipt reads from its `since` (its truncated list's oldest acceptance, when that is later)
/// through the US day before its fetch — merged where they touch, the run that reaches latest.
/// No receipt = missing (why).
pub fn us_feed(
    sec: &[PolledFiling],
    receipts: &[SecReceipt],
    at_ns: i64,
) -> Input<Feed<Disclosure>> {
    let tz = market_tz(MarketId::Us);
    let local = |at: i64| local_datetime(at, tz).date_naive();
    let mut spans: Vec<(NaiveDate, NaiveDate)> = receipts
        .iter()
        .filter(|receipt| receipt.knowable_ns <= at_ns)
        .filter_map(|receipt| {
            let mut from = receipt.since;
            if receipt.truncated
                && let Some(oldest) = receipt.recent_from_ns
            {
                from = from.max(local(oldest).succ_opt()?);
            }
            let through = local(receipt.fetched_at_ns).pred_opt()?;
            (from <= through).then_some((from, through))
        })
        .collect();
    if spans.is_empty() {
        return Input::Missing(format!(
            "no SEC fetch receipt of the filer is knowable at {at_ns} (SB-54) — the 8-K list's \
             coverage is unstated"
        ));
    }
    spans.sort();
    let mut runs: Vec<(NaiveDate, NaiveDate)> = Vec::new();
    for (from, through) in spans {
        match runs.last_mut() {
            Some(run) if from <= run.1.succ_opt().unwrap_or(run.1) => run.1 = run.1.max(through),
            _ => runs.push((from, through)),
        }
    }
    let Some((complete_from, complete_through)) =
        runs.into_iter().max_by_key(|(_, through)| *through)
    else {
        return Input::Missing("no SEC fetch receipt span".to_owned());
    };
    Input::Present(Feed {
        complete_from,
        complete_through,
        records: sec
            .iter()
            .filter(|filing| filing.available_at_ns <= at_ns)
            .map(|filing| Disclosure {
                date: filing.date,
                title: filing.title.clone(),
                filing: filing.filing.clone(),
            })
            .collect(),
        quality: Quality::Healthy,
    })
}

/// A11 for new risk on `instrument` at `at_ns` (module doc): the admissible
/// snapshot's date feed and the poll's filings of the instrument usable then;
/// in the US the SEC 8-Ks (`polled`) over the window `receipts` cover ([`us_feed`]).
pub fn entry_gate(
    book: Option<&AccInputBook>,
    polled: &[PolledFiling],
    receipts: &[SecReceipt],
    calendar: &dyn MarketCalendar,
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> DisclosureGate {
    let Some(day) = decision_day(calendar, market, at_ns) else {
        return DisclosureGate::Unknown {
            reason: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    if !applies(market) {
        let feed = us_feed(polled, receipts, at_ns);
        return match disclosure::entry_gate_polled(&feed, polled, day, at_ns) {
            EntryGate::Clear => DisclosureGate::Clear {
                source: SEC_SOURCE.to_owned(),
            },
            EntryGate::Blocked(hit) => DisclosureGate::Blocked {
                source: SEC_SOURCE.to_owned(),
                hit,
            },
            EntryGate::Unknown(why) => DisclosureGate::Unknown {
                reason: format!("{SEC_SOURCE}: {why}"),
            },
        };
    }
    let snapshot = book.and_then(|book| book.admissible(market, at_ns));
    let missing: Input<Feed<Disclosure>>;
    let feed = match snapshot {
        Some(snapshot) => &snapshot.inputs(instrument).disclosures,
        None => {
            missing = Input::Missing(no_snapshot(book, market, at_ns));
            &missing
        }
    };
    let source = snapshot.map(|snapshot| snapshot.id.as_str());
    match disclosure::entry_gate_polled(feed, polled, day, at_ns) {
        EntryGate::Clear => DisclosureGate::Clear {
            source: source.unwrap_or(POLL_SOURCE).to_owned(),
        },
        EntryGate::Blocked(hit) => DisclosureGate::Blocked {
            source: source_of(&hit, polled, source),
            hit,
        },
        EntryGate::Unknown(why) => DisclosureGate::Unknown {
            reason: match source {
                Some(source) => format!("{source}: {why}"),
                None => why,
            },
        },
    }
}

/// The feature layer's disclosure input of `instrument` at `at_ns` (`stock_features::DisclosureSource`:
/// the A11 gate's, the §7-1 ⑤ exit's and the §7-1c freeze's): KR the `acc_inputs.v1` snapshot
/// admissible then — its list of the instrument — or why none is, the US the filer's SEC fetch
/// receipts (the layer reads the 8-K list's coverage from them); and the polled filings usable
/// then (`polled`: KR `dart_list_poll`, the US 8-Ks).
pub(crate) fn disclosure_source(
    book: Option<&AccInputBook>,
    polled: Vec<PolledFiling>,
    receipts: &[super::runner_inputs::SecReceipt],
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> stock_features::DisclosureSource {
    use stock_features::{DisclosureFeed, DisclosureSource, SecReceipt};
    let feed = if applies(market) {
        match book.and_then(|book| book.admissible(market, at_ns)) {
            Some(snapshot) => DisclosureFeed::Snapshot {
                id: snapshot.id.clone(),
                feed: snapshot.inputs(instrument).disclosures.clone(),
            },
            None => DisclosureFeed::NoSnapshot(no_snapshot(book, market, at_ns)),
        }
    } else {
        DisclosureFeed::SecReceipts(
            receipts
                .iter()
                .map(|receipt| SecReceipt {
                    since: receipt.since,
                    truncated: receipt.truncated,
                    recent_from_ns: receipt.recent_from_ns,
                    fetched_at_ns: receipt.fetched_at_ns,
                    knowable_ns: receipt.knowable_ns,
                })
                .collect(),
        )
    };
    DisclosureSource { feed, polled }
}

/// What one lot's verdicts were read on: the admissible snapshot (none
/// read), the decision date and the polled filings usable then.
type ExitKey = (Option<String>, NaiveDate, usize);

/// One lot's verdict on what its [`ExitKey`] names: the §7-1c freeze, the source read and the
/// filing.
#[derive(Clone, Debug)]
struct LotVerdicts {
    freeze: Option<(String, Hit)>,
}

/// The §7-1c verdicts of the open lots, each kept with what it was read on ([`ExitKey`]). A
/// verdict is a function of the snapshot, the date, the polled filings, the instrument and the
/// lot's entry date, so the runner's every tick reads it again only when one of them moves — a
/// cache of derived values, never state a restart needs.
#[derive(Clone, Debug, Default)]
pub struct ExitMemo {
    lots: BTreeMap<String, (ExitKey, LotVerdicts)>,
}

impl ExitMemo {
    /// §4-1 약화 · §7-1c for lot `position_id` of `instrument`, entered on `entered`: the source
    /// read and the 감자·유증 filing that freezes the lot's new legs, or `None` — none since the
    /// entry, a market without the rule, or input that cannot decide (never freezes). `polled` =
    /// the poll's filings of the instrument usable at `at_ns` (module doc, "The 300 s poll").
    #[allow(clippy::too_many_arguments)]
    pub fn freeze_trigger(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        polled: &[PolledFiling],
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<(String, Hit)> {
        self.verdicts(
            position_id,
            book,
            polled,
            calendar,
            market,
            instrument,
            entered,
            at_ns,
        )
        .and_then(|verdicts| verdicts.freeze)
    }

    /// One lot's verdict, read again only when its [`ExitKey`] moved.
    #[allow(clippy::too_many_arguments)]
    fn verdicts(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        polled: &[PolledFiling],
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<LotVerdicts> {
        let day = decision_day(calendar, market, at_ns)?;
        // The US has no DART snapshot: its 8-Ks come as `polled` (module doc, "Markets").
        let snapshot = if applies(market) {
            book.and_then(|book| book.admissible(market, at_ns))
        } else {
            None
        };
        let key: ExitKey = (
            snapshot.map(|snapshot| snapshot.id.clone()),
            day.date,
            polled.len(),
        );
        if let Some((held, verdicts)) = self.lots.get(position_id)
            && *held == key
        {
            return Some(verdicts.clone());
        }
        let missing: Input<Feed<Disclosure>>;
        let feed = match snapshot {
            Some(snapshot) => &snapshot.inputs(instrument).disclosures,
            None if !applies(market) => {
                missing = Input::Missing(
                    "the US 8-Ks are read as filings usable from their receipt".to_owned(),
                );
                &missing
            }
            None => {
                missing = Input::Missing(no_snapshot(book, market, at_ns));
                &missing
            }
        };
        let freeze =
            match disclosure::freeze_trigger_polled(feed, polled, day, entered, None, at_ns) {
                FreezeTrigger::Freeze(hit) if !applies(market) => {
                    Some((SEC_SOURCE.to_owned(), hit))
                }
                FreezeTrigger::Freeze(hit) => {
                    Some((source_of(&hit, polled, key.0.as_deref()), hit))
                }
                FreezeTrigger::None | FreezeTrigger::Unknown(_) => None,
            };
        let verdicts = LotVerdicts { freeze };
        self.lots
            .insert(position_id.to_owned(), (key, verdicts.clone()));
        Some(verdicts)
    }

    /// Forgets every lot not in `open`.
    pub fn retain(&mut self, open: &BTreeSet<String>) {
        self.lots
            .retain(|position_id, _| open.contains(position_id));
    }
}

// ── catalyst (STR-32 §0-2 PB-MOM "촉매 = 당일 공시") ────────────────────────

/// What the instrument filed around the decision day, for the PB-MOM score's
/// catalyst indicator (STR-32 §0-2; lead 46 2026-10-13): every filing
/// classified by the one title table (`stock_strategy::disclosure::classify`
/// — the A11 gate reads the same), with why a part could not be read (owner
/// 2026-10-13 04:1x: the cause, never a blank "unknown").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalystReading {
    /// The filings read.
    Read {
        /// Filings dated the decision day the 300 s poll holds, usable at the
        /// instant (module doc, "The 300 s poll").
        today: Vec<Hit>,
        /// The instant through which a receipt states the decision day's list read whole
        /// (module doc, "Catalyst coverage"); `None` = no receipt: no filing is not none.
        covered_through: Option<i64>,
        /// Filings dated the previous session in the admissible snapshot's
        /// DART list (every listed KR filer), when the list reaches it.
        previous_session: Vec<Hit>,
        /// The snapshot read, when one was.
        source: Option<String>,
        /// Why a part says less than it seems: no receipt states today's list
        /// read whole, so no filing today is not proof of none; no snapshot, or
        /// a list short of the previous session.
        causes: Vec<String>,
    },
    /// The calendar cannot place the decision day (why).
    Unknown {
        /// Why.
        reason: String,
    },
}

/// What `no_news_window` reads (weight priors §4-3; lead 46 decision (b), 2026-10-13).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NewsWindow {
    /// The span cannot be read: a cause code and what it means.
    Unknown {
        /// `US_8K_COVERAGE_UNSTATED` · `CALENDAR_UNKNOWN` · `NO_DISCLOSURE_SNAPSHOT` ·
        /// `DISCLOSURE_LIST_SHORT` · `DISCLOSURE_LIST_MISSING` · `DISCLOSURE_SOURCE_UNSUPPORTED`.
        code: &'static str,
        /// Why, in words.
        detail: String,
    },
    /// The span read: the material filings in it (and any the poll holds today).
    Read {
        /// The pullback's first day (moved to `through` when it is later).
        from: NaiveDate,
        /// The previous closed session — the list's span ends there; today is the poll's.
        through: NaiveDate,
        /// Material filings found: a `disclosure::classify` category matched, its sign not
        /// judged.
        material: usize,
    },
}

/// The 8-K items that make a filing material for `no_news_window` (SB-54) [U]: the
/// agreements, the completed transactions and results, the triggering events, the listing
/// and security changes, the auditor and non-reliance items, control and officers, the
/// articles, Regulation FD and other events. Not material: 5.04 (blackout notice), 5.05
/// (code of ethics), 5.06 (shell status), 5.07 (the vote), 5.08 (nominations), 6.xx
/// (asset-backed), 9.01 (exhibits). An 8-K naming no item, or an item this list does not
/// know, counts as material: a "no news" claim errs toward news.
pub const MATERIAL_8K_ITEMS: [&str; 21] = [
    "1.01", "1.02", "1.03", "1.04", "1.05", "2.01", "2.02", "2.03", "2.04", "2.05", "2.06", "3.01",
    "3.02", "3.03", "4.01", "4.02", "5.01", "5.02", "5.03", "7.01", "8.01",
];

/// The 8-K items no filing makes material ([`MATERIAL_8K_ITEMS`]).
const ROUTINE_8K_ITEMS: [&str; 6] = ["5.04", "5.05", "5.06", "5.07", "5.08", "9.01"];

/// Whether an SEC filing's form-and-items text (`8-K:2.02,9.01`, `8-K/A:5.02`) is a material
/// 8-K ([`MATERIAL_8K_ITEMS`]); its sign is not judged.
pub fn material_8k(form_items: &str) -> bool {
    let (form, items) = form_items.split_once(':').unwrap_or((form_items, ""));
    if !matches!(form.trim(), "8-K" | "8-K/A") {
        return false;
    }
    let items: Vec<&str> = items
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .collect();
    items.is_empty()
        || items.iter().any(|item| {
            MATERIAL_8K_ITEMS.contains(item)
                || (!ROUTINE_8K_ITEMS.contains(item) && !item.starts_with("6."))
        })
}

/// The [`NewsWindow`] of `instrument` from `from` at `at_ns`: the admissible DART list's material
/// filings dated `from ..= the previous closed session`, plus the poll's material filings of the
/// decision day. A material filing the poll holds today is read even when the list is short.
/// In the US the filings are the SEC 8-Ks (`sec`, SB-54): a material one dated in the window
/// or today is 0; none is `US_8K_COVERAGE_UNSTATED` until the receipts state how far each
/// filer's list was fetched (`sec_fetch_receipts`, af).
#[allow(clippy::too_many_arguments)]
pub fn news_window(
    book: Option<&AccInputBook>,
    polled: &[PolledFiling],
    sec: &[PolledFiling],
    receipts: &[super::runner_inputs::SecReceipt],
    calendar: &dyn MarketCalendar,
    market: MarketId,
    instrument: &str,
    from: NaiveDate,
    at_ns: i64,
) -> NewsWindow {
    let Some(day) = decision_day(calendar, market, at_ns) else {
        return NewsWindow::Unknown {
            code: "CALENDAR_UNKNOWN",
            detail: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    if !applies(market) {
        return us_news_window(sec, receipts, &day, from, at_ns);
    }
    let through = day.previous_session;
    let from = from.min(through);
    let material = |title: &str| !disclosure::classify(title).matched_keyword.is_empty();
    let today = polled
        .iter()
        .filter(|filing| {
            filing.date == day.date && filing.available_at_ns <= at_ns && material(&filing.title)
        })
        .count();
    let read = |listed: usize| NewsWindow::Read {
        from,
        through,
        material: listed + today,
    };
    let snapshot = book.and_then(|book| book.admissible(market, at_ns));
    let unknown = |code: &'static str, detail: String| {
        if today > 0 {
            read(0)
        } else {
            NewsWindow::Unknown { code, detail }
        }
    };
    let Some(snapshot) = snapshot else {
        return unknown("NO_DISCLOSURE_SNAPSHOT", no_snapshot(book, market, at_ns));
    };
    match &snapshot.inputs(instrument).disclosures {
        Input::Present(feed) => {
            if feed.complete_from > from || feed.complete_through < through {
                return unknown(
                    "DISCLOSURE_LIST_SHORT",
                    format!(
                        "the list covers {}..={}, the window {from}..={through}",
                        feed.complete_from, feed.complete_through
                    ),
                );
            }
            read(
                feed.records
                    .iter()
                    .filter(|record: &&Disclosure| {
                        record.date >= from && record.date <= through && material(&record.title)
                    })
                    .count(),
            )
        }
        Input::Missing(why) => unknown("DISCLOSURE_LIST_MISSING", why.to_string()),
        Input::Unsupported(why) => unknown("DISCLOSURE_SOURCE_UNSUPPORTED", why.to_string()),
    }
}

/// The US [`NewsWindow`] (SB-54) over the SEC 8-Ks of the instrument and its filer's fetch
/// receipts: a material 8-K in the window or today is 0; none is 1 only when a receipt
/// committed by the decision was fetched on a US day after the window's last session, asked from
/// the window's first day or earlier (`since_date`: older acceptances never reach the events), and
/// its list holds the whole window — `filings.recent` not truncated (every filing is in it), or
/// its oldest acceptance on a US day before the window's first (a same-day older one may sit in
/// an unread page) — else `US_8K_COVERAGE_UNSTATED`.
fn us_news_window(
    sec: &[PolledFiling],
    receipts: &[super::runner_inputs::SecReceipt],
    day: &DecisionDay,
    from: NaiveDate,
    at_ns: i64,
) -> NewsWindow {
    let through = day.previous_session;
    let from = from.min(through);
    let material = sec
        .iter()
        .filter(|filing| filing.available_at_ns <= at_ns && material_8k(&filing.title))
        .filter(|filing| (filing.date >= from && filing.date <= through) || filing.date == day.date)
        .count();
    if material > 0 {
        return NewsWindow::Read {
            from,
            through,
            material,
        };
    }
    let tz = market_tz(MarketId::Us);
    let local = |at: i64| local_datetime(at, tz).date_naive();
    let covered = receipts.iter().any(|receipt| {
        receipt.knowable_ns <= at_ns
            && local(receipt.fetched_at_ns) > through
            && receipt.since <= from
            && (!receipt.truncated
                || receipt
                    .recent_from_ns
                    .is_some_and(|oldest| local(oldest) < from))
    });
    if covered {
        return NewsWindow::Read {
            from,
            through,
            material: 0,
        };
    }
    let last_fetched = receipts
        .iter()
        .filter(|receipt| receipt.knowable_ns <= at_ns)
        .map(|receipt| receipt.fetched_at_ns)
        .max();
    NewsWindow::Unknown {
        code: "US_8K_COVERAGE_UNSTATED",
        detail: format!(
            "no material 8-K in {from}..={through}, and no receipt states the filer's SEC list was \
             read over it (latest receipt fetched at {})",
            last_fetched.map_or_else(|| "none".to_owned(), |at| at.to_string())
        ),
    }
}

/// Stated whenever no filing of the day is held for the instrument and no receipt states the
/// day's list read whole (module doc, "Catalyst coverage").
pub const DAY_UNREAD_CAUSE: &str =
    "당일 공시 목록을 끝까지 읽었다는 영수증이 없음 — 0건이 무공시를 뜻하지 않음";

/// What states a decision day's filing list read whole (module doc, "Catalyst coverage").
#[derive(Clone, Copy, Debug, Default)]
pub struct DayReceipts<'a> {
    /// KR: the DART day-list receipts (market-wide).
    pub kr_lists: &'a [ListReceipt],
    /// US: the instrument's SEC fetch receipts.
    pub sec: &'a [SecReceipt],
}

/// The instant through which `market`'s filing list of `day` is read whole at `at_ns` — the
/// latest knowable receipt of that day (module doc, "Catalyst coverage"); `None` = none.
pub fn day_covered(
    receipts: DayReceipts<'_>,
    market: MarketId,
    day: NaiveDate,
    at_ns: i64,
) -> Option<i64> {
    match market {
        MarketId::Kr => receipts
            .kr_lists
            .iter()
            .filter(|receipt| receipt.list_date == day && receipt.knowable_ns <= at_ns)
            .map(|receipt| receipt.fetched_at_ns)
            .max(),
        MarketId::Us => {
            let tz = market_tz(MarketId::Us);
            receipts
                .sec
                .iter()
                .filter(|receipt| {
                    receipt.knowable_ns <= at_ns
                        && local_datetime(receipt.fetched_at_ns, tz).date_naive() == day
                })
                .map(|receipt| receipt.fetched_at_ns)
                .max()
        }
    }
}

/// The [`CatalystReading`] of `instrument` at `at_ns`: the poll's filings
/// dated the decision day — with the instant `receipts` state that day's list
/// read whole through — and the admissible snapshot's filings dated the
/// previous session.
pub fn catalyst(
    book: Option<&AccInputBook>,
    polled: &[PolledFiling],
    receipts: DayReceipts<'_>,
    calendar: &dyn MarketCalendar,
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> CatalystReading {
    let Some(day) = decision_day(calendar, market, at_ns) else {
        return CatalystReading::Unknown {
            reason: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    let covered_through = day_covered(receipts, market, day.date, at_ns);
    let hit = |date: NaiveDate, filing: &str, title: &str| Hit {
        date,
        filing: filing.to_owned(),
        title: title.to_owned(),
        classification: disclosure::classify(title),
    };
    let today: Vec<Hit> = polled
        .iter()
        .filter(|filing| filing.date == day.date && filing.available_at_ns <= at_ns)
        .map(|filing| hit(filing.date, &filing.filing, &filing.title))
        .collect();
    let mut causes = Vec::new();
    if !applies(market) {
        // The US: the 8-Ks (`polled`) dated the decision day; the previous session's are in the
        // same list (module doc, "Markets").
        if today.is_empty() && covered_through.is_none() {
            causes.push(DAY_UNREAD_CAUSE.to_owned());
        }
        let previous_session = polled
            .iter()
            .filter(|filing| filing.date == day.previous_session && filing.available_at_ns <= at_ns)
            .map(|filing| hit(filing.date, &filing.filing, &filing.title))
            .collect();
        return CatalystReading::Read {
            today,
            covered_through,
            previous_session,
            source: Some(SEC_SOURCE.to_owned()),
            causes,
        };
    }
    if today.is_empty() && covered_through.is_none() {
        causes.push(DAY_UNREAD_CAUSE.to_owned());
    }
    let snapshot = book.and_then(|book| book.admissible(market, at_ns));
    let mut previous_session = Vec::new();
    let inputs = snapshot.map(|snapshot| snapshot.inputs(instrument));
    match inputs.as_ref().map(|inputs| &inputs.disclosures) {
        None => causes.push(format!(
            "전 세션 공시 미확인: {}",
            no_snapshot(book, market, at_ns)
        )),
        Some(Input::Present(feed)) => {
            if feed.complete_through < day.previous_session
                || feed.complete_from > day.previous_session
            {
                causes.push(format!(
                    "전 세션 {} 공시 미확인: 목록 범위 {}~{}",
                    day.previous_session, feed.complete_from, feed.complete_through
                ));
            } else {
                previous_session = feed
                    .records
                    .iter()
                    .filter(|record: &&Disclosure| record.date == day.previous_session)
                    .map(|record| hit(record.date, &record.filing, &record.title))
                    .collect();
            }
        }
        Some(Input::Missing(why)) => causes.push(format!("전 세션 공시 미확인: {why}")),
        Some(Input::Unsupported(why)) => causes.push(format!("전 세션 공시 원천 없음: {why}")),
    }
    CatalystReading::Read {
        today,
        covered_through,
        previous_session,
        source: snapshot.map(|snapshot| snapshot.id.clone()),
        causes,
    }
}

/// Earnings titles an anchored VWAP anchors at besides the material ones (`[U]` keywords: the
/// provisional results and the 30 % / 15 % revenue-or-profit change filings).
pub const EARNINGS_KEYWORDS: [&str; 3] = ["잠정)실적", "잠정실적", "손익구조"];

/// Whether `title` is an anchored-VWAP disclosure anchor: a material filing (the classifier
/// matched a keyword) or an earnings one ([`EARNINGS_KEYWORDS`]).
pub fn anchors_vwap(title: &str) -> bool {
    !disclosure::classify(title).matched_keyword.is_empty()
        || EARNINGS_KEYWORDS
            .iter()
            .any(|keyword| title.contains(keyword))
}

/// The instants `instrument`'s anchor disclosures were knowable by, as of `at_ns` — the
/// derivation's `disclosure` anchor (`Derivation::set_event_anchors`). KR ([`anchors_vwap`]): a
/// polled filing at the first poll that saw it; a filing of the admissible snapshot's list, which
/// carries a date but no time, at the end of that date (so from the next session — a filing
/// without a time is not placed inside its day). US: each material 8-K of `sec` ([`material_8k`],
/// item 2.02 results included) at its knowable instant (SB-54).
pub fn event_anchor_instants(
    book: Option<&AccInputBook>,
    polled: &[PolledFiling],
    sec: &[PolledFiling],
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> Option<Vec<i64>> {
    if market == MarketId::Us {
        let mut out: Vec<i64> = sec
            .iter()
            .filter(|filing| filing.available_at_ns <= at_ns && material_8k(&filing.title))
            .map(|filing| filing.available_at_ns)
            .collect();
        out.sort_unstable();
        out.dedup();
        return Some(out);
    }
    if !applies(market) {
        return None;
    }
    let tz = market_tz(market);
    let end_of = |date: NaiveDate| -> Option<i64> {
        use chrono::TimeZone;
        tz.from_local_datetime(&date.and_hms_nano_opt(23, 59, 59, 999_999_999)?)
            .single()?
            .timestamp_nanos_opt()
    };
    let mut out: Vec<i64> = polled
        .iter()
        .filter(|filing| filing.available_at_ns <= at_ns && anchors_vwap(&filing.title))
        .map(|filing| filing.available_at_ns)
        .collect();
    if let Some(snapshot) = book.and_then(|book| book.admissible(market, at_ns))
        && let Input::Present(feed) = &snapshot.inputs(instrument).disclosures
    {
        out.extend(
            feed.records
                .iter()
                .filter(|record: &&Disclosure| anchors_vwap(&record.title))
                .filter_map(|record| end_of(record.date))
                .filter(|at| *at <= at_ns),
        );
    }
    out.sort_unstable();
    out.dedup();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{DecisionDay, NaiveDate, NewsWindow, material_8k, us_news_window};

    /// SB-54: an 8-K is material by its items, its sign not judged; exhibits, votes and the
    /// like are not; a bare 8-K or an unknown item errs toward news; other forms are not 8-Ks.
    #[test]
    fn an_8k_is_material_by_its_items() {
        assert!(material_8k("8-K:2.02,9.01"));
        assert!(material_8k("8-K/A:5.02"));
        assert!(material_8k("8-K"));
        assert!(material_8k("8-K:7.99"));
        assert!(!material_8k("8-K:9.01"));
        assert!(!material_8k("8-K:5.07,9.01"));
        assert!(!material_8k("8-K:6.01"));
        assert!(!material_8k("10-Q"));
        assert!(!material_8k("4"));
    }

    /// SB-54: no material 8-K reads 1 only under a receipt committed by the decision, fetched
    /// after the window's last session, whose list reaches before the window's first day.
    #[test]
    fn a_us_window_without_8ks_is_read_only_under_a_covering_receipt() {
        use crate::composition::runner_inputs::SecReceipt;
        let date = |d: u32| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        // 2026-10-13 09:00 New York (EDT) = 13:00 UTC.
        let ny = |d: u32, h: i64| {
            date(d)
                .and_hms_opt(0, 0, 0)
                .unwrap()
                .and_utc()
                .timestamp_nanos_opt()
                .unwrap()
                + (h + 4) * 3_600_000_000_000
        };
        let day = DecisionDay {
            date: date(13),
            previous_session: date(12),
        };
        let at = ny(13, 9);
        let receipt =
            |fetched: i64, oldest: Option<i64>, truncated: bool, knowable: i64| SecReceipt {
                receipt_id: format!("r{fetched}"),
                fetched_at_ns: fetched,
                recent_from_ns: oldest,
                truncated,
                since: date(1) - chrono::Days::new(30),
                knowable_ns: knowable,
            };
        let read = |receipts: &[SecReceipt]| us_news_window(&[], receipts, &day, date(1), at);
        let covered = |window: NewsWindow| matches!(window, NewsWindow::Read { material: 0, .. });
        // fetched this morning, the truncated list reaching September
        assert!(covered(read(&[receipt(
            ny(13, 6),
            Some(ny(20, 0) - 30 * 86_400_000_000_000),
            true,
            ny(13, 6)
        )])));
        // an untruncated list holds every filing
        assert!(covered(read(&[receipt(
            ny(13, 6),
            Some(ny(5, 10)),
            false,
            ny(13, 6)
        )])));
        // truncated, its oldest on the window's first day: unstated
        assert!(!covered(read(&[receipt(
            ny(13, 6),
            Some(ny(1, 10)),
            true,
            ny(13, 6)
        )])));
        // fetched on the window's last session: unstated
        assert!(!covered(read(&[receipt(
            ny(12, 15),
            None,
            false,
            ny(12, 15)
        )])));
        // committed after the decision: unstated
        assert!(!covered(read(&[receipt(
            ny(13, 6),
            None,
            false,
            ny(13, 10)
        )])));
        assert!(!covered(read(&[])));
        // asked from after the window's first day: its older 8-Ks never reached the events
        let late = SecReceipt {
            since: date(2),
            ..receipt(ny(13, 6), None, false, ny(13, 6))
        };
        assert!(!covered(read(&[late])));
    }
}
