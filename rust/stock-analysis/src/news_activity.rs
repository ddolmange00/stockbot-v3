//! `news_activity` of `company_analysis.v1` — a company's news by content, not by count (정민님
//! 2026-10-18 저녁 ②): its headlines read by [`crate::news_tone`] (호재 · 악재 · 중립), counted by
//! day over the story's two news windows, KR and US by one function (the contract:
//! `stockbot/shared/contracts/company_analysis.py` `NewsActivity`).
//!
//! * The days: the caller's counted days — items and their headlines by tone, from the held
//!   items of the covered days (`crate::screen_inputs::news_days`; KR: the
//!   [`crate::screen_sources::NAVER_ITEM_DAYS`] whole days held, nothing stored). The windows are
//!   the story's news windows:
//!   the [`NEWS_RECENT_DAYS`] completed days before the newest read (`recent_*`) and the
//!   [`NEWS_BASE_DAYS`] before them (`base_*`), each read on its own
//!   ([`crate::story_inputs::news_windows`]) — the tone the story's `ns_good_*` · `ns_bad_*` ·
//!   `ns_neutral_*` rows give at that cutoff.
//! * `tone` = the recent window's verdict ([`crate::news_tone::ToneCounts::tone`]); no verdict on
//!   the count's surge alone (the ratio is not stated).
//! * A count that cannot be read is `None`, and `blank_reason` names the first cause (the recent
//!   window's items, then its tone, then the base's) — a story cause name.
//! * `items` = the kept items newest first (at most [`MAX_ITEMS`]): their key, tone and the
//!   dictionary terms that decided it — no article text.

use std::collections::BTreeMap;

use crate::news_tone::{RULE, ToneCounts, Verdict};
use crate::py_compat::{PyDict, PyValue};
use crate::story_inputs::{
    self as story, Cause, NEWS_BASE_DAYS, NEWS_RECENT_DAYS, news_window_start,
};
use crate::time::date_label;

/// Items listed in `items` (one KR read lists at most 100).
pub const MAX_ITEMS: usize = 100;

/// The UTC months (`YYYY-MM`) the `company_news.v1` rows of the windows at the market day `as_of`
/// can sit in (a read's receipt month, an item's publication month — a few days' slack each side).
pub fn months(as_of: i32) -> Vec<String> {
    let from = news_window_start(as_of) - story::NEWS_MAX_GAP_DAYS - 2;
    let out: std::collections::BTreeSet<String> = (from..=as_of + 1)
        .filter_map(crate::time::date_of)
        .map(|d| d.format("%Y-%m").to_string())
        .collect();
    out.into_iter().collect()
}

/// One kept item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Its key (`company_news.v1` `item_key`).
    pub id: String,
    /// Its publication instant (UTC ns), for the order.
    pub published_ns: i64,
    /// Its headline's reading.
    pub verdict: Verdict,
}

/// The payload and what the section's evidence states of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    /// `NewsActivity.to_dict()`.
    pub payload: PyValue,
    /// Its `source_revision` (the evidence pins it).
    pub revision: String,
    /// The first cause of a missing count.
    pub blank: Option<&'static str>,
    /// Counted days of the window ÷ its days.
    pub coverage: f64,
}

/// The activity at `as_of` / `pit_cutoff` (module doc): `counts` = counted day → items, `tones` =
/// counted day → its headlines by tone (`None` = counted without it), `newest` the newest complete
/// read day, `items` the kept items, `prefix` the revision's.
#[allow(clippy::too_many_arguments)]
pub fn build(
    pit_cutoff: &str,
    counts: &BTreeMap<i32, i64>,
    tones: &BTreeMap<i32, Option<ToneCounts>>,
    newest: Option<i32>,
    as_of: i32,
    mut items: Vec<Item>,
    sources: &[&str],
    prefix: &str,
) -> Activity {
    let known: BTreeMap<i32, Option<i64>> = counts.iter().map(|(d, n)| (*d, Some(*n))).collect();
    let (recent_items, base_items, read) =
        story::news_windows(&known, newest, as_of, Cause::InputMissing, 0, |a, b| a + b);
    let tone = story::news_tone(tones, newest, as_of);
    let span = NEWS_RECENT_DAYS + NEWS_BASE_DAYS;
    let (start, end) = match read.or(newest) {
        Some(n) => (n - span, n - 1),
        None => (news_window_start(as_of), as_of - 1),
    };
    let daily: Vec<PyValue> = counts
        .range(start..=end)
        .map(|(day, n)| {
            let known = tones.get(day).copied().flatten();
            let part =
                |f: fn(&ToneCounts) -> i64| known.map_or(PyValue::Null, |c| PyValue::Int(f(&c)));
            let mut d = PyDict::new();
            d.set("date", date_label(*day));
            d.set("items", *n);
            d.set("good", part(|c| c.good));
            d.set("bad", part(|c| c.bad));
            d.set("neutral", part(|c| c.neutral));
            PyValue::Dict(d)
        })
        .collect();
    let counted = daily.len();
    items.sort_by(|a, b| (b.published_ns, &b.id).cmp(&(a.published_ns, &a.id)));
    let mut listed: Vec<PyValue> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for item in items {
        if listed.len() == MAX_ITEMS {
            break;
        }
        if seen.contains(&item.id) {
            continue;
        }
        let mut d = PyDict::new();
        d.set("id", item.id.as_str());
        d.set("tone", item.verdict.tone.code());
        let terms: Vec<String> = item
            .verdict
            .terms()
            .iter()
            .map(|t| (*t).to_string())
            .collect();
        d.set("terms", PyValue::str_list(&terms));
        listed.push(PyValue::Dict(d));
        seen.push(item.id);
    }
    let int = |r: &story::Reading<i64>| r.as_ref().ok().map_or(PyValue::Null, |n| PyValue::Int(*n));
    let part = |r: &story::Reading<ToneCounts>, f: fn(&ToneCounts) -> i64| {
        r.as_ref()
            .ok()
            .map_or(PyValue::Null, |c| PyValue::Int(f(c)))
    };
    let causes: [Option<Cause>; 4] = [
        recent_items.err(),
        tone.recent.err(),
        base_items.err(),
        tone.base.err(),
    ];
    let blank = causes.iter().copied().flatten().next().map(Cause::name);
    let mut d = PyDict::new();
    d.set("as_of", pit_cutoff);
    d.set("source_revision", PyValue::Null);
    d.set("tone_rule", RULE);
    d.set("window_start", date_label(start));
    d.set("window_end", date_label(end));
    d.set("daily_counts", PyValue::List(daily));
    d.set("recent_days", i64::from(NEWS_RECENT_DAYS));
    d.set("base_days", i64::from(NEWS_BASE_DAYS));
    d.set("recent_items", int(&recent_items));
    d.set("recent_good", part(&tone.recent, |c| c.good));
    d.set("recent_bad", part(&tone.recent, |c| c.bad));
    d.set("recent_neutral", part(&tone.recent, |c| c.neutral));
    d.set("base_items", int(&base_items));
    d.set("base_good", part(&tone.base, |c| c.good));
    d.set("base_bad", part(&tone.base, |c| c.bad));
    d.set("base_neutral", part(&tone.base, |c| c.neutral));
    d.set(
        "tone",
        tone.recent
            .as_ref()
            .ok()
            .map_or(PyValue::Null, |c| PyValue::from(c.tone().code())),
    );
    d.set("blank_reason", blank.map_or(PyValue::Null, PyValue::from));
    d.set("items", PyValue::List(listed));
    let sources: Vec<String> = sources.iter().map(|s| (*s).to_string()).collect();
    d.set("sources", PyValue::str_list(&sources));
    // The revision is of the content; the payload then carries it (the evidence pins it).
    let revision = crate::company_us::revision(
        prefix,
        &crate::company_us::compact_sorted(&PyValue::Dict(d.clone())),
    );
    d.set("source_revision", revision.as_str());
    Activity {
        payload: PyValue::Dict(d),
        revision,
        blank,
        coverage: (counted as f64 / f64::from(span)).min(1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::news_tone::{Lang, classify};

    /// 18 counted days with their tones, the recent three mostly bad: the verdict is BAD, the
    /// window and the counts are the story's, the items newest first with their terms.
    #[test]
    fn the_activity_is_the_story_windows_by_tone() {
        let as_of = 20_000;
        let mut counts = BTreeMap::new();
        let mut tones = BTreeMap::new();
        for day in (as_of - 70)..as_of {
            counts.insert(day, 1);
            tones.insert(
                day,
                Some(ToneCounts {
                    good: 0,
                    bad: 0,
                    neutral: 1,
                }),
            );
        }
        for day in [as_of - 1, as_of - 2] {
            tones.insert(
                day,
                Some(ToneCounts {
                    good: 0,
                    bad: 1,
                    neutral: 0,
                }),
            );
        }
        let items = vec![
            Item {
                id: "naver_old".into(),
                published_ns: 1,
                verdict: classify(Lang::Ko, "○○ 수주"),
            },
            Item {
                id: "naver_new".into(),
                published_ns: 2,
                verdict: classify(Lang::Ko, "○○ 급락"),
            },
        ];
        let a = build(
            "2026-10-15T00:00:00+00:00",
            &counts,
            &tones,
            Some(as_of),
            as_of,
            items,
            &["company_news"],
            "kr_news_activity_",
        );
        let d = a.payload.as_dict().expect("dict");
        assert_eq!(d.get("tone"), Some(&PyValue::Str("BAD".into())));
        assert_eq!(d.get("recent_items"), Some(&PyValue::Int(3)));
        assert_eq!(d.get("recent_bad"), Some(&PyValue::Int(2)));
        assert_eq!(d.get("recent_neutral"), Some(&PyValue::Int(1)));
        assert_eq!(d.get("base_items"), Some(&PyValue::Int(15)));
        assert_eq!(d.get("base_neutral"), Some(&PyValue::Int(15)));
        assert_eq!(d.get("base_days"), Some(&PyValue::Int(15)));
        assert_eq!(
            d.get("window_start"),
            Some(&PyValue::Str(date_label(as_of - 18)))
        );
        assert_eq!(d.get("blank_reason"), Some(&PyValue::Null));
        assert!(d.get("burst").is_none() && d.get("burst_ratio").is_none());
        let listed = d.get("items").and_then(PyValue::as_list).expect("items");
        let first = listed[0].as_dict().expect("item");
        assert_eq!(first.get("id"), Some(&PyValue::Str("naver_new".into())));
        assert_eq!(first.get("tone"), Some(&PyValue::Str("BAD".into())));
        assert_eq!(
            d.get("source_revision"),
            Some(&PyValue::Str(a.revision.clone()))
        );
        assert!(a.revision.starts_with("kr_news_activity_"));
        assert!((a.coverage - 1.0).abs() < 1e-12);
    }

    /// A day counted without its tone (the generic rule; no producer gives one now): the counts
    /// stand, the tone is None with its cause.
    #[test]
    fn a_count_without_its_tone_states_why() {
        let as_of = 20_000;
        let counts: BTreeMap<i32, i64> = ((as_of - 70)..as_of).map(|d| (d, 2)).collect();
        let tones: BTreeMap<i32, Option<ToneCounts>> =
            ((as_of - 70)..as_of).map(|d| (d, None)).collect();
        let a = build(
            "2026-10-15T00:00:00+00:00",
            &counts,
            &tones,
            Some(as_of),
            as_of,
            Vec::new(),
            &["company_news"],
            "kr_news_activity_",
        );
        let d = a.payload.as_dict().expect("dict");
        assert_eq!(d.get("recent_items"), Some(&PyValue::Int(6)));
        assert_eq!(d.get("recent_good"), Some(&PyValue::Null));
        assert_eq!(d.get("tone"), Some(&PyValue::Null));
        assert_eq!(a.blank, Some("NEWS_TONE_HISTORY_SHORT"));
        let day = d
            .get("daily_counts")
            .and_then(PyValue::as_list)
            .and_then(|l| l.first())
            .and_then(PyValue::as_dict)
            .expect("a day");
        assert_eq!(day.get("good"), Some(&PyValue::Null));
        assert_eq!(day.get("items"), Some(&PyValue::Int(2)));
    }
}
