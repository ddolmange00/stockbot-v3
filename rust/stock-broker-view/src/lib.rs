//! `stock-broker-view` — the real Toss account, read only, in one Rust process.
//!
//! It replaces the Python pair that polled the account
//! (`scripts/ops/toss_position_poller.py`, credentialed) and post-processed it
//! (`scripts/ops/toss_snapshot_consumer.py`, keyless), and the JSON files they
//! wrote, with one supervised service and one SQLite store
//! ([`store::DB_REL`]) the desk reads.
//!
//! | module | port of |
//! |---|---|
//! | [`pydec`], [`py`] | Python `Decimal` and the Python spellings the rows carry |
//! | [`snapshot`] | `external_broker_snapshot.py`, `sync_positions.py` |
//! | [`ledger`] | `toss_account_ledger.py` (the consumer's follow-up) |
//! | [`store`] | the files → one SQLite store (WAL) |
//! | [`migrate`] | the files' history → the store, counted and hashed |
//! | [`recompute`] | — (`capital_snapshot.v1` samples restated as v2 from their kept snapshots) |
//! | [`client`], [`fx`], [`env`], [`service`] (feature `net`) | `read_only_client.py`, the USD/KRW read, `load_process_config`, the poller loop |
//!
//! Authority: **read only.** The client can build four `GET`s and the OAuth
//! token `POST`; order creation, modification and cancellation do not exist
//! in this crate (AGENTS §2). The env file it reads must hold exactly the two
//! Toss keys (AGENTS §4). The desk depends on this crate without the `net`
//! feature: it gets the store reader and nothing that can reach a network.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod ledger;
pub mod migrate;
pub mod py;
pub mod pydec;
pub mod recompute;
pub mod snapshot;
pub mod store;

#[cfg(feature = "net")]
pub mod client;
#[cfg(feature = "net")]
pub mod env;
#[cfg(feature = "net")]
pub mod fx;
#[cfg(feature = "net")]
pub mod service;
