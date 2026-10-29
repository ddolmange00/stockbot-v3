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
//! (`runner_inputs::sec_title`) — 3.02 / 3.03 freeze, 1.01 and 5.01 recorded — no 8-K item is the catalyst's positive since 2026-10-29), the
//! runner hands the instrument's 8-K events (lake `events`, SB-54) as the polled filings — each
//! usable from its receipt, the same session — and the A11 window's "clear" needs the SEC fetch
//! receipts to cover it ([`us_feed`]): the union of what the knowable receipts read, as the
//! KR date feed's `complete_from ..= complete_through`. A window they do not cover is
//! [`DisclosureGate::Unknown`] — new risk refused `DATA_NOT_READY`, as KR without a snapshot.
//!
//! # Catalyst
//!
//! The PB-MOM catalyst and the no-news window are the feature layer's readings
//! (`stock_features::disclosure_readings`, FEAT-SCORE-READINGS stage 3) over the same input
//! the runner hands the layer (`disclosure_source`) and the DART day-list receipts.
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
use stock_strategy::disclosure::{self, EntryGate, Hit, PolledFiling};

use super::acc_inputs::AccInputBook;
use super::derive_acc::walk;
use super::runner_inputs::SecReceipt;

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
/// filing, and every other filing that freezes the lot too (worst first after it).
#[derive(Clone, Debug)]
struct LotVerdicts {
    freeze: Option<(String, Hit)>,
    others: Vec<String>,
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
    /// read and the 감자·유증 filing that freezes the lot's new legs, with every other filing that
    /// freezes it too (worst first — FLOW-1018 §1-5 rule 4: the absorption add's exception), or
    /// `None` — none since the entry, a market without the rule, or input that cannot decide
    /// (never freezes). `polled` = the poll's filings of the instrument usable at `at_ns` (module
    /// doc, "The 300 s poll").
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
    ) -> Option<(String, Hit, Vec<String>)> {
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
        .and_then(|verdicts| {
            verdicts
                .freeze
                .map(|(source, hit)| (source, hit, verdicts.others))
        })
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
        // Every freezing filing, worst first: the first is the freeze verdict's
        // (`disclosure::freeze_trigger_polled`), the rest bound the absorption add's exception.
        let mut found =
            disclosure::freeze_filings_polled(feed, polled, day, entered, None, at_ns).into_iter();
        let freeze = found.next().map(|hit| {
            let source = if applies(market) {
                source_of(&hit, polled, key.0.as_deref())
            } else {
                SEC_SOURCE.to_owned()
            };
            (source, hit)
        });
        let others = found.map(|hit| hit.filing).collect();
        let verdicts = LotVerdicts { freeze, others };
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
    use super::material_8k;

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
}
