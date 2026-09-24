//! Offline-capable process composition. No broker client or submit capability.
pub mod clock_sync;
pub mod composition;
pub mod cutover;
pub mod execution;
pub mod human;
pub mod human_ipc;
pub mod legacy_import;
pub mod local;
pub mod observability;
pub mod packages;
pub mod recovery;
pub mod research;
pub mod safety;
pub mod service;
pub mod shadow_config;
pub mod supervisor;
pub mod surface_http;
