//! Owner approval tokens (DAT-30 ④, owner 2026-10-08): a one-shot token is good
//! on its day and the day after only; a standing token is scoped, dated, capped
//! and exactly five lines.

mod common;

use chrono::NaiveDate;
use common::TempRoot;
use stock_migrate::retention::{check_fresh, read_approval, read_standing_approval};

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

const SCOPE: &str = "symbols-us-daily";
const GOOD: &str = "APPROVED-BY-OWNER-STANDING 2026-10-08\nscope=symbols-us-daily\nexpires=2027-01-08\nmax_events=50\nmax_closes=20\n";

#[test]
fn a_one_shot_token_is_good_on_its_day_and_the_next_only() {
    let root = TempRoot::new("token-fresh");
    let token = read_approval(&root.write("a.txt", "APPROVED-BY-OWNER 2026-10-08\n")).unwrap();
    assert!(check_fresh(&token, d("2026-10-08")).is_ok());
    assert!(check_fresh(&token, d("2026-10-09")).is_ok());
    let err = check_fresh(&token, d("2026-10-10")).unwrap_err();
    assert!(err.to_string().contains("valid only on its day"), "{err}");
    assert!(
        check_fresh(&token, d("2026-10-07")).is_err(),
        "a token from the future is refused too"
    );
}

#[test]
fn a_standing_token_reads_its_scope_dates_and_caps() {
    let root = TempRoot::new("token-standing");
    let path = root.write("s.txt", GOOD);
    let s = read_standing_approval(&path, SCOPE, d("2026-12-01")).unwrap();
    assert_eq!(
        (s.date, s.expires, s.max_events, s.max_closes),
        (d("2026-10-08"), d("2027-01-08"), 50, 20)
    );
    assert!(
        s.line
            .starts_with("APPROVED-BY-OWNER-STANDING 2026-10-08 | scope=symbols-us-daily")
    );
    // Last valid day, then expired; never before its date.
    assert!(read_standing_approval(&path, SCOPE, d("2027-01-08")).is_ok());
    assert!(read_standing_approval(&path, SCOPE, d("2027-01-09")).is_err());
    assert!(read_standing_approval(&path, SCOPE, d("2026-10-07")).is_err());
    // Another job's scope.
    assert!(read_standing_approval(&path, "symbols-us-link", d("2026-12-01")).is_err());
    // A standing token is not a one-shot token.
    assert!(read_approval(&path).is_err());
}

#[test]
fn a_standing_token_refuses_anything_but_the_five_lines() {
    let root = TempRoot::new("token-standing-bad");
    let today = d("2026-10-10");
    for (name, text) in [
        ("long.txt", GOOD.replace("2027-01-08", "2027-01-09")), // 93 days
        ("extra.txt", format!("{GOOD}max_lists=3\n")),
        (
            "order.txt",
            GOOD.replace(
                "max_events=50\nmax_closes=20",
                "max_closes=20\nmax_events=50",
            ),
        ),
        (
            "count.txt",
            GOOD.replace("max_events=50", "max_events=fifty"),
        ),
        (
            "head.txt",
            GOOD.replace("APPROVED-BY-OWNER-STANDING ", "APPROVED-BY-OWNER "),
        ),
        ("missing.txt", GOOD.replace("max_closes=20\n", "")),
    ] {
        let path = root.write(name, &text);
        assert!(
            read_standing_approval(&path, SCOPE, today).is_err(),
            "{name} must be refused"
        );
    }
    assert!(read_standing_approval(&root.join("nope.txt"), SCOPE, today).is_err());
}
