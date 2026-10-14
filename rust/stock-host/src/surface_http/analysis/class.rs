//! `instrument_class` of the 종목분석 head — the kind of security the symbol master states the
//! instrument is (`stock_symbol::InstrumentClass`: `STOCK`, `ETF`, `ETN`, `ETP`, `REIT`, …), so
//! the page draws a fund's composition section and folds the company-only sections
//! (`plan/UI.md` §26) from a backend fact rather than from the name.
//!
//! The master's own rule holds here: one stated class is the answer; none is **unstated**
//! (never "probably a stock"), two at one instant a contradiction — each `null` with its reason,
//! as are an unresolved symbol and a master that cannot be read. The class is the one the KIS
//! naming (`kis`, the provider every reader of the master resolves under) states at the request
//! instant.

use std::path::Path;

use serde_json::{Value, json};
use stock_domain::lake::LAKE_CANONICAL;
use stock_domain::market::MarketId;
use stock_symbol::{Resolution, ResolveQuery, Resolver};

use super::Instrument;
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;

/// The symbol-master naming the class records are stated under.
const PROVIDER: &str = "kis";
/// The model's own name in `source.files`.
const SOURCE: &str = "symbol_master_class";

/// `(instrument_class, instrument_class_blank_reason)` of `inst` at `now_ns` and the source
/// entry of the master read: the class code with a `null` reason, or `null` with the reason.
pub fn read(root: &Path, inst: &Instrument, now_ns: i64) -> (Value, Value, SourceFile) {
    let path = format!(
        "data/{LAKE_CANONICAL}/{}/market={}",
        stock_symbol::arrow_io::DATASET,
        inst.market
    );
    let file = |status: SourceStatus, why: Option<String>| SourceFile {
        name: SOURCE,
        path: path.clone(),
        mtime: None,
        status,
        blank_reason: why,
    };
    let market = match MarketId::from_code(inst.market) {
        Ok(market) => market,
        Err(error) => {
            let why = format!("시장 {} — 심볼 마스터 시장이 아님", inst.market);
            return (
                Value::Null,
                blank::error(why.clone(), SOURCE, &error.to_string(), None),
                file(SourceStatus::Unreadable, Some(why)),
            );
        }
    };
    let canonical = root.join("data").join(LAKE_CANONICAL);
    let unreadable = |error: String| {
        let why = "심볼 마스터를 읽지 못해 종목 종류를 알 수 없음".to_string();
        (
            Value::Null,
            blank::error(why.clone(), SOURCE, &error, None),
            file(SourceStatus::Unreadable, Some(format!("{why} — {error}"))),
        )
    };
    match stock_symbol::arrow_io::committed_periods(&canonical, market) {
        Ok(periods) if periods.is_empty() => {
            let why = format!(
                "심볼 마스터({}) 미커밋 — 종목 종류를 알 수 없음",
                inst.market
            );
            return (
                Value::Null,
                blank::not_ready(why.clone(), None, None, ""),
                file(SourceStatus::Missing, Some(why)),
            );
        }
        Ok(_) => {}
        Err(error) => return unreadable(error.to_string()),
    }
    let master = match stock_symbol::arrow_io::load_committed_cached(&canonical, market) {
        Ok(master) => master,
        Err(error) => return unreadable(error.to_string()),
    };
    let (class, why) = match master.resolve(&ResolveQuery::any_venue(
        PROVIDER,
        &inst.symbol,
        now_ns,
    )) {
        Resolution::Resolved { instrument, .. } => {
            match master
                .instrument_classes(PROVIDER, &instrument, now_ns)
                .as_slice()
            {
                [class] => (json!(class.code()), Value::Null),
                [] => (
                    Value::Null,
                    blank::unjudgeable(
                        "심볼 마스터가 이 종목의 종류를 적지 않음 — 주식으로 추정하지 않음",
                        "symbol_master INSTRUMENT_CLASS",
                        "UNSTATED",
                    ),
                ),
                many => (
                    Value::Null,
                    blank::unjudgeable(
                        format!(
                            "심볼 마스터가 이 종목에 종류를 둘 이상 적음({}) — 어느 쪽도 고르지 않음",
                            many.iter()
                                .map(|c| c.code())
                                .collect::<Vec<_>>()
                                .join(" · ")
                        ),
                        "symbol_master INSTRUMENT_CLASS",
                        "CONTRADICTION",
                    ),
                ),
            }
        }
        Resolution::Ambiguous(ids) => (
            Value::Null,
            blank::unjudgeable(
                format!(
                    "심볼 마스터에서 {} 가 지금 종목 {}개를 가리킴 — 종목 종류를 고르지 않음",
                    inst.symbol,
                    ids.len()
                ),
                "symbol_master listing",
                "AMBIGUOUS",
            ),
        ),
        Resolution::Unknown => (
            Value::Null,
            blank::unjudgeable(
                format!(
                    "심볼 마스터가 {} 를 지금 시각에 해석하지 못함 — 종목 종류를 알 수 없음",
                    inst.symbol
                ),
                "symbol_master listing",
                "UNRESOLVED",
            ),
        ),
    };
    (class, why, file(SourceStatus::Ok, None))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use stock_domain::lake::LAKE_CANONICAL;
    use stock_domain::market::MarketId;
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{
        Alias, CanonicalId, EventKind, InstrumentClass, ListingEvent, NewListingEvent,
        SymbolMaster, Venue,
    };

    use super::read;
    use crate::legacy_import::SourceStatus;
    use crate::surface_http::analysis::instrument;

    /// The request instant; every record is valid from just before it.
    const AT: i64 = 1_760_000_000_000_000_000;

    fn event(id: &str, kind: EventKind, instrument: &CanonicalId, alias: Alias) -> ListingEvent {
        ListingEvent::new(NewListingEvent {
            event_id: id.into(),
            revision: 0,
            kind,
            instrument: instrument.clone(),
            provider_id: "kis".into(),
            alias,
            valid_from_ns: AT - 1,
            valid_to_ns: None,
            source_id: "class-fixture".into(),
            source_revision: "class-1".into(),
            occurred_at_ns: AT - 1,
            available_at_ns: AT - 1,
            ingested_at_ns: AT - 1,
            supersedes: None,
        })
        .expect("event")
    }

    /// A KR master: 069500 listed and stated an ETF, 005930 listed with no class record.
    fn commit_master(root: &Path) {
        let lake = root.join("data").join(LAKE_CANONICAL);
        let mut master = SymbolMaster::new();
        let fund = master
            .mint(MarketId::Kr, "class-fixture", "class-1")
            .expect("mint");
        let share = master
            .mint(MarketId::Kr, "class-fixture", "class-1")
            .expect("mint");
        let venue = |code: &str| Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: code.into(),
        };
        let events = [
            event("krx-069500", EventKind::Listed, &fund, venue("069500")),
            event(
                "class-069500",
                EventKind::Classified,
                &fund,
                Alias::Class {
                    class: InstrumentClass::Etf,
                },
            ),
            event("krx-005930", EventKind::Listed, &share, venue("005930")),
        ];
        arrow_io::commit(&CommitLedger {
            root: &lake,
            market: MarketId::Kr,
            period: "2025",
            events: &events,
            writer_id: "class-fixture",
            source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
            expected_prev: 0,
        })
        .expect("the symbol master");
    }

    /// The master's own rule: one stated class is the answer; no master, no class record and an
    /// unknown symbol are each `null` with the reason — never "probably a stock".
    #[test]
    fn the_head_states_the_masters_class_or_why_there_is_none() {
        let root = std::env::temp_dir().join(format!("host-class-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let at = |code: &str| read(&root, &instrument(Some("KR"), Some(code)).unwrap(), AT);

        let (class, why, file) = at("069500");
        assert!(class.is_null());
        assert_eq!(why["code"], "NOT_READY", "{why}");
        assert_eq!(file.status, SourceStatus::Missing);

        commit_master(&root);
        let (class, why, file) = at("069500");
        assert_eq!(class, "ETF");
        assert!(why.is_null(), "{why}");
        assert_eq!(file.status, SourceStatus::Ok);
        let (class, why, _) = at("005930");
        assert!(class.is_null());
        assert_eq!(why["quality"], "UNSTATED", "{why}");
        let (class, why, _) = at("000020");
        assert!(class.is_null());
        assert_eq!(why["quality"], "UNRESOLVED", "{why}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
