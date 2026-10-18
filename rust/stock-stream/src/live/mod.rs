//! The desk's live view: the instrument a person opens is fetched, cached
//! briefly and followed while it is watched — every session, labelled.
//!
//! ```text
//!  desk /ws/v1 {"type":"watch"} ─▶ stock-surface serve ─▶ <state-dir>/ui_demand.v1.json (lease)
//!                                                                │
//!     stock-stream (supervised) ◀────────────────────────────────┘
//!       ├ HotSet: ON_DEMAND_UI claim — a socket slot only when no trading claim wants it (IN-0065)
//!       └ live::watch: KIS REST (own pacer) ─▶ <state-dir>/live_view.v2.sqlite (short-lived cache)
//!                                                                │ seq poll
//!     stock-surface serve ◀──────────────────────────────────────┘ ─▶ /ws/v1 {"type":"live"} ─▶ chart
//! ```
//!
//! | module | what it decides |
//! |---|---|
//! | [`session`] | which session a minute is (`DAY`/`PRE`/`REGULAR`/`AFTER`) and which venue feeds it |
//! | [`demand`] | `ui_demand.v1`: what the desk asks for, as a lease |
//! | [`interest`] | `desk_interest_copy.v1`: the owner's interest list as the desk copies it for the investor poll (no lease) |
//! | [`fetch`] | the KIS calls and what their answers state |
//! | [`store`] | `live_view.v2`: the cache the desk reads |
//! | [`watch`] | when each call is made |
//! | [`sweep`] | the market map's sweep: `sweep_demand.v1` in, `live_sweep.v1` out (a display tier, REST, never the runner's) |
//!
//! # A view, not a record
//!
//! Nothing here is the lake and nothing here reaches the runner: the extended
//! sessions' minutes and the forming minute exist only in the cache, which
//! forgets an instrument hours after nobody watches it. The runner's facts —
//! the socket's regular-session `S1` bars and the REST tape's `M1` bars of its
//! own HOT demand — are untouched by a desk demand: the tape never polls a
//! desk-only instrument, and a desk claim on the socket is the allocator's
//! lowest rank.

pub mod demand;
pub mod fetch;
pub mod interest;
pub mod session;
pub mod store;
pub mod sweep;
pub mod watch;

pub use demand::{
    UI_DEMAND_EXPOSED_MAX, UI_DEMAND_FILE, UI_DEMAND_SEARCH_MAX, UI_DEMAND_V2_FILE,
    UI_DEMAND_V2_SCHEMA, UiDemandDocument, UiDemandDocumentV2, UiDemandEntry, UiDemandEntryV2,
    UiDemandKind, UiWatch, read_watches,
};
pub use session::DisplaySession;
pub use store::{LIVE_STORE_FILE, LiveReader, LiveStore};
pub use watch::{LiveCalendars, LiveConfig, LiveInput, LiveView, LiveWatch};
