//! The feature layer's score inputs as this host's books answer them (FEAT-SCORE-READINGS,
//! feature-layer design §11 ①, de 2026-10-15): each book's answer in the layer's shape, which
//! [`Sources`] carries with its own as-of. The runner fills one `Sources` per account and tick
//! (`Runner::score_market_sources` — the market's part, `Runner::score_sources` — an
//! instrument's); the layer reads it (`stock_features::score_supply`). What the readings make of
//! these answers is the layer's.

use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_features::{
    BookDepth, BookFlow, FactSnapshot, IndexLane, ListReceipt, RankLine, RankState, RankUnknown,
    RankView, SectorIndexBook, SectorIndexRow, SectorIndexState, SectorPick, SessionFlow, Sources,
};
use stock_strategy::registry::capability::CapabilityId;
use stock_stream::ranks::RankList;

use super::TruthView;
use super::ranks::{RankBook, RankBookState};
use super::regime_basis::{LaneRead, SectorIndexPick};
use super::runner::QuoteSource;

/// The view's facts of `capabilities` as the layer reads them ([`FactSnapshot`]), set on
/// `sources`: each with the quality the view judged its capability at — none judged reads
/// `MISSING` (the tag's `healthy_fact`).
pub(super) fn set_view_facts(sources: &mut Sources, view: &TruthView, capabilities: &[&str]) {
    for capability in capabilities {
        let id = CapabilityId((*capability).to_owned());
        let Some(fact) = view.facts.get(&id) else {
            continue;
        };
        sources.set_fact(
            view.market,
            &view.instrument,
            capability,
            FactSnapshot {
                capability_quality: view
                    .capabilities
                    .get(&id)
                    .map_or(Quality::Missing, |state| state.quality),
                occurred_ns: fact.occurred_at_ns,
                available_ns: fact.available_at_ns,
                values: fact.values.clone(),
                codes: fact.codes.clone(),
                flags: fact.flags.clone(),
            },
        );
    }
}

/// A market's ranking lists as the score reads them ([`RankView`]): the book's state, its newest
/// snapshot's receipt and each member's lines — a change-rate list's (KR `FLUCT`, US `US_UP`)
/// marked, the one `intraday_rank` reads.
pub(super) fn rank_view(book: &RankBook) -> RankView {
    use super::ranks::RankUnknown as Unknown;
    RankView {
        state: match book.state {
            RankBookState::NotApplicable => RankState::NotApplicable,
            RankBookState::Ready => RankState::Ready,
            RankBookState::Unknown(why) => RankState::Unknown(match why {
                Unknown::NoSource => RankUnknown::NoSource,
                Unknown::NoObservation => RankUnknown::NoObservation,
                Unknown::Stale => RankUnknown::Stale,
                Unknown::LakeUnreadable => RankUnknown::LakeUnreadable,
            }),
        },
        snapshot_ns: book.snapshot_ns,
        listings: book
            .members
            .iter()
            .map(|(instrument, lines)| {
                (
                    instrument.clone(),
                    lines
                        .iter()
                        .map(|line| RankLine {
                            change_list: matches!(line.list, RankList::Fluct | RankList::UsUp),
                            rank: line.rank,
                            change_rate: line.change_rate.clone(),
                        })
                        .collect(),
                )
            })
            .collect(),
    }
}

/// `instrument`'s newest book and its session's flow at `now_ns` as `quotes` answers them
/// ([`BookFlow`]): a reader's error is its words (the reading's code is the layer's), no row by
/// then `None`.
pub(super) fn book_flow(
    quotes: &mut dyn QuoteSource,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> BookFlow {
    BookFlow {
        book: quotes
            .book_depth(market, instrument, now_ns)
            .map(|book| book.as_ref().map(book_depth))
            .map_err(|error| error.to_string()),
        flow: quotes
            .session_flow(market, instrument, now_ns)
            .map(|flow| flow.as_ref().map(session_flow))
            .map_err(|error| error.to_string()),
    }
}

/// The host's book depth in the layer's shape (field for field).
fn book_depth(depth: &super::quotes::BookDepth) -> BookDepth {
    BookDepth {
        bid_sum5: depth.bid_sum5,
        ask_sum5: depth.ask_sum5,
        bid_sum10: depth.bid_sum10,
        ask_sum10: depth.ask_sum10,
        imbalance5: depth.imbalance5,
        imbalance10: depth.imbalance10,
        spread_ticks: depth.spread_ticks,
        bids: depth.bids,
        asks: depth.asks,
        as_of_ns: depth.as_of_ns,
        event_at_ns: depth.event_at_ns,
        cause: depth.cause,
    }
}

/// The host's session flow in the layer's shape (field for field).
fn session_flow(flow: &super::quotes::SessionFlow) -> SessionFlow {
    SessionFlow {
        cttr_last: flow.cttr_last,
        cttr_m1_mean: flow.cttr_m1_mean,
        buy_vol_m1: flow.buy_vol_m1,
        sell_vol_m1: flow.sell_vol_m1,
        buy_ratio_session: flow.buy_ratio_session,
        as_of_ns: flow.as_of_ns,
        side_source: flow.side_source,
    }
}

/// A sector-context lane as the basis book holds it ([`IndexLane`]).
pub(super) fn index_lane(lane: &LaneRead) -> IndexLane {
    IndexLane {
        bars: lane.bars.clone(),
        refused: lane.refused.clone(),
    }
}

/// Today's sector index rows as the record rows read them ([`SectorIndexBook`]).
pub(super) fn sector_index_book(book: &super::sector_index::SectorIndexBook) -> SectorIndexBook {
    use super::sector_index::SectorIndexState as State;
    SectorIndexBook {
        state: match book.state {
            State::Read => SectorIndexState::Read,
            State::NoSource => SectorIndexState::NoSource,
            State::Unreadable => SectorIndexState::Unreadable,
        },
        rows: book
            .rows
            .iter()
            .map(|(id, row)| {
                (
                    id.clone(),
                    SectorIndexRow {
                        ts_ns: row.ts_ns,
                        board: row.board.clone(),
                        day_change_pct: row.day_change_pct.clone(),
                        advancers: row.advancers.clone(),
                        decliners: row.decliners.clone(),
                        unchanged: row.unchanged.clone(),
                        limit_up: row.limit_up.clone(),
                    },
                )
            })
            .collect(),
    }
}

/// How the basis table picks an instrument's sector index ([`SectorPick`]).
pub(super) fn sector_pick(pick: SectorIndexPick) -> SectorPick {
    match pick {
        SectorIndexPick::Index(index) => SectorPick::Index(index),
        SectorIndexPick::NotDeclared => SectorPick::NotDeclared,
        SectorIndexPick::NotApproved => SectorPick::NotApproved,
        SectorIndexPick::Unnamed(key) => SectorPick::Unnamed(key),
    }
}

/// The KR DART day-list receipts ([`ListReceipt`]).
pub(super) fn list_receipts(receipts: Vec<super::runner_inputs::ListReceipt>) -> Vec<ListReceipt> {
    receipts
        .into_iter()
        .map(|receipt| ListReceipt {
            receipt_id: receipt.receipt_id,
            list_date: receipt.list_date,
            fetched_at_ns: receipt.fetched_at_ns,
            knowable_ns: receipt.knowable_ns,
        })
        .collect()
}
