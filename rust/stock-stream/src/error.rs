//! One error type for the whole crate.
//!
//! # Why the network errors are re-categorised rather than wrapped
//!
//! `reqwest::Error` and `tungstenite::Error` render request URLs, response
//! bodies and handshake headers in their `Display`. The approval exchange posts
//! the app key and app secret and receives an approval key, so letting either
//! error's own text reach a log or a `?` chain is how a credential ends up in a
//! log file. Every transport failure therefore collapses into a **category**
//! ([`StreamError::ApprovalTransport`], [`StreamError::WebSocket`]) whose payload
//! is a fixed string this crate wrote, never provider text.
//!
//! The kernel errors (`ProviderError`, `FeedError`, `LakeError`, `DomainError`)
//! are carried transparently: they describe our own data, contain no
//! credentials, and their codes are the contract the callers already read.

use stock_domain::error::DomainError;
use stock_feed::error::FeedError;
use stock_lake::error::LakeError;
use stock_provider::error::ProviderError;

/// Everything that can go wrong in the KIS stream runtime.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum StreamError {
    /// Saved stream state disagrees with the active configuration or proof.
    #[error("invalid pipeline checkpoint: {reason}")]
    Checkpoint {
        /// Contract that prevented restoration; no frame or credentials.
        reason: String,
    },
    /// A configuration value is outside its contract.
    #[error("config: {field} {reason}")]
    Config {
        /// Field that was refused.
        field: &'static str,
        /// Why it was refused.
        reason: String,
    },

    /// The env file could not be read or parsed. The offending *value* is never
    /// echoed — only the key and the line number.
    #[error("env file {path}: line {line}: {reason}")]
    EnvFile {
        /// Path of the file.
        path: String,
        /// 1-based line number.
        line: usize,
        /// What was wrong with the line.
        reason: String,
    },

    /// A required env key is absent or blank.
    #[error("env file {path}: {key} is required and must not be blank")]
    EnvMissing {
        /// Path of the file.
        path: String,
        /// Key that was missing.
        key: String,
    },

    /// The boot guard refused the process. Order capability, not a typo.
    #[error("boot refused: {reason}")]
    BootRefused {
        /// Named reason, safe to log.
        reason: String,
    },

    /// The approval exchange failed below the HTTP status layer.
    #[error("KIS approval request failed while {stage} (provider text withheld)")]
    ApprovalTransport {
        /// Stage of the exchange, e.g. `sending`, `reading the body`.
        stage: &'static str,
    },

    /// The approval endpoint answered with a non-success status.
    #[error("KIS approval returned HTTP {status} (body withheld)")]
    ApprovalStatus {
        /// HTTP status code.
        status: u16,
    },

    /// The approval response carried no usable `approval_key`.
    #[error("KIS approval response carried no usable approval_key")]
    ApprovalMissingKey,

    /// The websocket transport failed. `category` is one of this crate's own
    /// strings ([`crate::session::ws_category`]).
    #[error("websocket: {category}")]
    WebSocket {
        /// Transport failure category.
        category: String,
    },

    /// A HOT demand cannot be turned into a KIS subscription identity.
    #[error("unsupported subscription target: {reason}")]
    UnsupportedTarget {
        /// Why the identity was refused.
        reason: String,
    },

    /// The consumer of the session event channel is gone. Nothing is dropped on
    /// the floor: the session stops instead.
    #[error("session event channel closed before the session finished")]
    EventChannelClosed,

    /// A bar could not be turned into a canonical row.
    #[error("bar row: {reason}")]
    BarRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A book could not be turned into a `quotes.v2` row, or a committed row
    /// breaks that contract.
    #[error("quote row: {reason}")]
    QuoteRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A polled VI answer could not be turned into a `vi_state` row, or a
    /// committed row breaks that contract (`crate::vi`).
    #[error("vi row: {reason}")]
    ViRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A polled expected-price answer could not be turned into an `open_auction` row, or a
    /// committed row breaks that contract (`crate::open_auction`).
    #[error("open auction row: {reason}")]
    OpenAuctionRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A polled ranking answer could not be turned into `rank_snap.v1` rows,
    /// or a committed row breaks that contract (`crate::ranks`).
    #[error("rank row: {reason}")]
    RankRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A polled industry index answer could not be turned into a
    /// `sector_index_snap.v1` row, or a committed row breaks that contract
    /// (`crate::sector_index`, SB-64).
    #[error("sector index row: {reason}")]
    SectorIndexRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A large print could not be turned into a `trade_prints_large.v1` row, or a
    /// committed row breaks that contract (`crate::large_prints`, DESK-1018 §5.2).
    #[error("large print row: {reason}")]
    LargePrintRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A polled intraday investor answer could not be turned into
    /// `investor_intraday.v1` rows, or a committed row breaks that contract
    /// (`crate::investor_intraday`, DESK-1018 §5.1).
    #[error("investor intraday row: {reason}")]
    InvestorIntradayRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A daily credit balance answer could not be turned into a
    /// `credit_balance.v1` row, or a committed row breaks that contract
    /// (`crate::credit_balance`, SB-64).
    #[error("credit balance row: {reason}")]
    CreditBalanceRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A `stream_coverage.v1` row breaks its contract, or a committed one
    /// could not be read back (`crate::coverage`, SB-47).
    #[error("coverage row: {reason}")]
    CoverageRow {
        /// Why the row was refused.
        reason: String,
    },

    /// A `bars_rest_coverage.v1` row breaks its contract, or a committed one
    /// could not be read back (`crate::rest_coverage`).
    #[error("REST coverage row: {reason}")]
    RestCoverageRow {
        /// Why the row was refused.
        reason: String,
    },

    /// The partition already holds rows under a different instrument-id
    /// spelling.
    ///
    /// A lake generation is a snapshot, so the writer merges the committed rows
    /// with the session's own. If the committed generation is `raw` and this
    /// pipeline resolves `canonical`, that merge would publish one generation
    /// holding both spellings — and nothing downstream could tell which row is
    /// which, because the two look the same and mean different securities. The
    /// cutover is one explicit data-generation migration, not something a
    /// restart with a different config does by accident (GPT-PROPOSAL-0003 §1).
    #[error(
        "partition {partition} generation {generation} holds {committed} instrument ids and \
         this pipeline writes {current}; a generation may not mix the two"
    )]
    IdSchemeMismatch {
        /// Partition below the dataset.
        partition: String,
        /// Generation that was read back.
        generation: u64,
        /// Scheme the committed generation declares.
        committed: String,
        /// Scheme this pipeline writes.
        current: String,
    },

    /// Arrow rejected the record batch.
    #[error("arrow: {reason}")]
    Arrow {
        /// Arrow's own message (no credentials pass through here).
        reason: String,
    },

    /// Provider kernel error (frame parse, quote normalization, aggregation).
    #[error(transparent)]
    Provider(#[from] ProviderError),

    /// Feed kernel error (allocation, dedup, sequence).
    #[error(transparent)]
    Feed(#[from] FeedError),

    /// Lake error (commit, manifest, layout).
    #[error(transparent)]
    Lake(#[from] LakeError),

    /// Domain contract error.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// A KIS REST quotation call failed (`crate::rest`): the TR, the HTTP
    /// status and the `msg_cd` only — never a body, a URL or a token.
    #[error("kis rest: {reason}")]
    Rest {
        /// What failed, safe to log.
        reason: String,
    },

    /// Filesystem failure outside the lake's own paths.
    #[error("io {path}: {kind}")]
    Io {
        /// Path involved.
        path: String,
        /// `std::io::ErrorKind` rendering.
        kind: String,
    },
}

impl From<arrow::error::ArrowError> for StreamError {
    fn from(err: arrow::error::ArrowError) -> StreamError {
        StreamError::Arrow {
            reason: err.to_string(),
        }
    }
}

impl StreamError {
    /// A short, stable code for logs and counters.
    pub fn code(&self) -> &'static str {
        match self {
            StreamError::Checkpoint { .. } => "CHECKPOINT",
            StreamError::Config { .. } => "CONFIG",
            StreamError::EnvFile { .. } => "ENV_FILE",
            StreamError::EnvMissing { .. } => "ENV_MISSING",
            StreamError::BootRefused { .. } => "BOOT_REFUSED",
            StreamError::ApprovalTransport { .. } => "APPROVAL_TRANSPORT",
            StreamError::ApprovalStatus { .. } => "APPROVAL_STATUS",
            StreamError::ApprovalMissingKey => "APPROVAL_MISSING_KEY",
            StreamError::WebSocket { .. } => "WEBSOCKET",
            StreamError::UnsupportedTarget { .. } => "UNSUPPORTED_TARGET",
            StreamError::EventChannelClosed => "EVENT_CHANNEL_CLOSED",
            StreamError::BarRow { .. } => "BAR_ROW",
            StreamError::QuoteRow { .. } => "QUOTE_ROW",
            StreamError::ViRow { .. } => "VI_ROW",
            StreamError::OpenAuctionRow { .. } => "OPEN_AUCTION_ROW",
            StreamError::RankRow { .. } => "RANK_ROW",
            StreamError::SectorIndexRow { .. } => "SECTOR_INDEX_ROW",
            StreamError::InvestorIntradayRow { .. } => "INVESTOR_INTRADAY_ROW",
            StreamError::LargePrintRow { .. } => "LARGE_PRINT_ROW",
            StreamError::CreditBalanceRow { .. } => "CREDIT_BALANCE_ROW",
            StreamError::CoverageRow { .. } => "COVERAGE_ROW",
            StreamError::RestCoverageRow { .. } => "REST_COVERAGE_ROW",
            StreamError::IdSchemeMismatch { .. } => "ID_SCHEME_MISMATCH",
            StreamError::Arrow { .. } => "ARROW",
            StreamError::Provider(_) => "PROVIDER",
            StreamError::Feed(_) => "FEED",
            StreamError::Lake(_) => "LAKE",
            StreamError::Domain(_) => "DOMAIN",
            StreamError::Rest { .. } => "REST",
            StreamError::Io { .. } => "IO",
        }
    }
}
