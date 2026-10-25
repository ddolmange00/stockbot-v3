//! Offline-capable process composition. No broker client or submit capability.
pub mod clock_sync;
pub mod composition;
pub mod cutover;
pub mod deploy;
pub mod desk_collect;
pub mod execution;
pub mod human;
pub mod human_ipc;
pub mod legacy_import;
pub mod live_config;
pub mod live_on;
pub mod local;
pub mod lots;
pub mod observability;
pub mod packages;
// `stockctl paper adopt`: a paper account's broker trades entered while the platform is stopped.
pub mod paper_adopt;
pub mod readiness_probe;
pub mod recovery;
pub mod report;
pub mod research_l2;
pub mod safety;
pub mod service;
pub mod shadow_config;
pub mod supervisor;
pub mod surface_http;
pub mod us_universe;
