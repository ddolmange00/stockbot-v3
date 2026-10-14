//! Rate limits — one token bucket per Rate Limits Group — and the retry rule.
//!
//! # What the spec says
//!
//! Limits are per group ([`RateGroup`]) and come in headers, not in the
//! document (`#/components/responses/RateLimitExceeded`): `X-RateLimit-Limit`
//! = requests allowed per second (burst capacity), `X-RateLimit-Remaining` =
//! tokens left (0 on a 429), `X-RateLimit-Reset` = seconds until **one** token
//! refills, `Retry-After` = seconds to wait. The spec documents them on the 429
//! only; whether a 200 carries them is `[U]`, so the bucket works either way:
//!
//! * once a group's headers have been seen, it is a token bucket of capacity
//!   `Limit`, refilled at `Limit` per second (`[U]`: the refill rate is read
//!   from "초당 허용 요청 수"), re-seated to `Remaining` on every answer that
//!   carries it, and blocked until `Reset` when `Remaining` is 0 and until
//!   `Retry-After` after a 429;
//! * before that, calls of the group are spaced [`Spacing`] apart — `[U]`
//!   prior: the 1 s (`ACCOUNT`) / 200 ms (others) the read-only Python client
//!   documented (`stock-broker-view` `client.rs`).
//!
//! Every wait is capped at [`MAX_WAIT`].
//!
//! # Retry
//!
//! [`decide`] is the whole rule, pure so it is tested without a socket:
//!
//! * a **write** (an order, a modify, a cancel, a conditional write) is never
//!   retried, whatever happened — STAGE-BOUNDARIES §9-4 "주문 POST 재시도 0";
//!   an UNKNOWN is resolved by the same-key re-request or the reconcile of
//!   [`crate::reconcile`], decided by the caller;
//! * a token issuance is never retried here;
//! * a read retries a 429 (after the bucket's wait), a 5xx or a transport
//!   failure up to [`MAX_READ_RETRIES`] times, and refreshes the token once
//!   after a 401 `expired-token`/`token-revoked`/`invalid-token`.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crate::endpoint::RateGroup;

/// Cap on any single wait the headers ask for.
pub const MAX_WAIT: Duration = Duration::from_secs(30);
/// Wait after a 429 that names no `Retry-After` nor `X-RateLimit-Reset`.
pub const DEFAULT_429_WAIT: Duration = Duration::from_secs(1);
/// Retries a read may take after its first attempt.
pub const MAX_READ_RETRIES: u32 = 2;
/// Base backoff of a read retry after a 5xx or a transport failure; doubled
/// per attempt (1 s, 2 s).
pub const RETRY_BACKOFF_BASE: Duration = Duration::from_secs(1);

/// The four rate headers of one answer. Each is an integer of seconds or
/// requests; an unparseable value is absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RateHeaders {
    /// `X-RateLimit-Limit`.
    pub limit: Option<u64>,
    /// `X-RateLimit-Remaining`.
    pub remaining: Option<u64>,
    /// `X-RateLimit-Reset`.
    pub reset_s: Option<u64>,
    /// `Retry-After`.
    pub retry_after_s: Option<u64>,
}

impl RateHeaders {
    /// Reads the headers through `lookup` (a case-insensitive header getter).
    pub fn from_lookup<'a>(lookup: impl Fn(&str) -> Option<&'a str>) -> RateHeaders {
        let read = |name: &str| lookup(name).and_then(|v| v.trim().parse::<u64>().ok());
        RateHeaders {
            limit: read("x-ratelimit-limit"),
            remaining: read("x-ratelimit-remaining"),
            reset_s: read("x-ratelimit-reset"),
            retry_after_s: read("retry-after"),
        }
    }

    /// None of the four was present.
    pub const fn is_empty(&self) -> bool {
        self.limit.is_none()
            && self.remaining.is_none()
            && self.reset_s.is_none()
            && self.retry_after_s.is_none()
    }
}

/// Spacing of a group's calls before its headers have been seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spacing {
    /// Every group but `ACCOUNT`.
    pub default: Duration,
    /// `ACCOUNT` (`GET /api/v1/accounts`).
    pub account: Duration,
}

impl Spacing {
    /// The `[U]` prior (module doc): 200 ms, `ACCOUNT` 1 s.
    pub const PRIOR: Spacing = Spacing {
        default: Duration::from_millis(200),
        account: Duration::from_secs(1),
    };

    /// No spacing (scripted tests).
    pub const NONE: Spacing = Spacing {
        default: Duration::ZERO,
        account: Duration::ZERO,
    };

    /// The spacing of `group`.
    pub const fn of(self, group: RateGroup) -> Duration {
        match group {
            RateGroup::Account => self.account,
            _ => self.default,
        }
    }
}

/// One group's bucket (module doc).
#[derive(Clone, Debug, Default)]
struct Bucket {
    /// `X-RateLimit-Limit` last seen.
    capacity: Option<u64>,
    /// Tokens believed available at `as_of`.
    tokens: u64,
    /// When `tokens` was last known; `None` until `Remaining` was seen.
    as_of: Option<Instant>,
    /// No call before this (`Reset` at zero, `Retry-After`).
    blocked_until: Option<Instant>,
    /// The spacing pacer's next slot (before the headers are known).
    next_slot: Option<Instant>,
}

fn nanos(duration: Duration) -> u128 {
    duration.as_nanos()
}

fn duration_from_nanos(ns: u128) -> Duration {
    Duration::from_nanos(u64::try_from(ns).unwrap_or(u64::MAX))
}

impl Bucket {
    fn reserve(&mut self, now: Instant, spacing: Duration) -> Duration {
        let mut at = now;
        if let Some(until) = self.blocked_until
            && until > at
        {
            at = until;
        }
        match (self.capacity, self.as_of) {
            (Some(capacity), Some(as_of)) if capacity > 0 => {
                let interval = (1_000_000_000_u128 / u128::from(capacity)).max(1);
                let refills = nanos(at.saturating_duration_since(as_of)) / interval;
                let mut tokens = self.tokens.min(capacity);
                let mut as_of = as_of;
                if refills > 0 {
                    tokens = tokens
                        .saturating_add(u64::try_from(refills).unwrap_or(u64::MAX))
                        .min(capacity);
                    as_of = if tokens >= capacity {
                        at
                    } else {
                        as_of + duration_from_nanos(refills * interval)
                    };
                }
                if tokens == 0 {
                    // Wait for the next token and spend it on arrival.
                    let next = as_of + duration_from_nanos(interval);
                    if next > at {
                        at = next;
                    }
                    as_of = at;
                } else {
                    tokens -= 1;
                }
                self.tokens = tokens;
                self.as_of = Some(as_of);
            }
            _ => {
                if let Some(next) = self.next_slot
                    && next > at
                {
                    at = next;
                }
                self.next_slot = Some(at + spacing);
            }
        }
        at - now
    }

    fn observe(&mut self, now: Instant, headers: &RateHeaders, status: u16) {
        if let Some(limit) = headers.limit {
            self.capacity = Some(limit);
        }
        if let Some(remaining) = headers.remaining {
            self.tokens = remaining;
            self.as_of = Some(now);
        }
        let mut block: Option<Duration> = None;
        if headers.remaining == Some(0)
            && let Some(reset) = headers.reset_s
        {
            block = Some(Duration::from_secs(reset));
        }
        if status == 429 {
            let wait = headers
                .retry_after_s
                .or(headers.reset_s)
                .map_or(DEFAULT_429_WAIT, Duration::from_secs);
            block = Some(block.map_or(wait, |b| b.max(wait)));
            // The server says the bucket is empty, whatever we believed.
            self.tokens = 0;
            self.as_of = Some(now);
        }
        if let Some(wait) = block {
            let until = now + wait.min(MAX_WAIT);
            self.blocked_until = Some(self.blocked_until.map_or(until, |b| b.max(until)));
        }
    }
}

/// The buckets of every group (module doc).
#[derive(Clone, Debug)]
pub struct Pacer {
    spacing: Spacing,
    buckets: BTreeMap<RateGroup, Bucket>,
    last: BTreeMap<RateGroup, RateHeaders>,
}

impl Pacer {
    /// A pacer spacing unseen groups by `spacing`.
    pub fn new(spacing: Spacing) -> Pacer {
        Pacer {
            spacing,
            buckets: BTreeMap::new(),
            last: BTreeMap::new(),
        }
    }

    /// Reserves the next call of `group` at or after `now`; returns how long
    /// to wait before sending it.
    pub fn reserve(&mut self, group: RateGroup, now: Instant) -> Duration {
        let spacing = self.spacing.of(group);
        self.buckets
            .entry(group)
            .or_default()
            .reserve(now, spacing)
            .min(MAX_WAIT)
    }

    /// Feeds one answer of `group` (its status and rate headers).
    pub fn observe(&mut self, group: RateGroup, now: Instant, headers: &RateHeaders, status: u16) {
        self.buckets
            .entry(group)
            .or_default()
            .observe(now, headers, status);
        if !headers.is_empty() {
            self.last.insert(group, *headers);
        }
    }

    /// The last rate headers seen per group (for a health line).
    pub const fn last_headers(&self) -> &BTreeMap<RateGroup, RateHeaders> {
        &self.last
    }
}

/// Which kind of call is being decided about.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// A GET.
    Read,
    /// An order, modify, cancel or conditional write.
    Write,
    /// `POST /oauth2/token`.
    Credential,
}

/// What a call observed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Observed {
    /// A 2xx.
    Ok,
    /// A 429.
    RateLimited,
    /// A 401 `expired-token` / `token-revoked` / `invalid-token`.
    TokenRejected,
    /// A 5xx.
    ServerError,
    /// No answer.
    Transport,
    /// Any other refusal.
    Refused,
}

/// What to do next.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Done (success or final failure).
    Stop,
    /// Wait this long, then send the same call again. A 429's own wait is
    /// held by the group's bucket ([`Pacer::observe`]), so its retry adds none.
    RetryAfter(Duration),
    /// Forget the held token, take a fresh one, send again.
    RefreshTokenAndRetry,
}

/// The retry rule (module doc). `attempt` counts from 0 for the first send;
/// `token_refreshed` says whether this call already took a fresh token.
pub fn decide(kind: CallKind, observed: Observed, attempt: u32, token_refreshed: bool) -> Decision {
    match kind {
        CallKind::Write | CallKind::Credential => Decision::Stop,
        CallKind::Read => {
            if attempt >= MAX_READ_RETRIES {
                return Decision::Stop;
            }
            match observed {
                Observed::Ok | Observed::Refused => Decision::Stop,
                Observed::TokenRejected if token_refreshed => Decision::Stop,
                Observed::TokenRejected => Decision::RefreshTokenAndRetry,
                Observed::RateLimited => Decision::RetryAfter(Duration::ZERO),
                Observed::ServerError | Observed::Transport => {
                    Decision::RetryAfter(RETRY_BACKOFF_BASE * 2_u32.pow(attempt))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_OBSERVED: [Observed; 6] = [
        Observed::Ok,
        Observed::RateLimited,
        Observed::TokenRejected,
        Observed::ServerError,
        Observed::Transport,
        Observed::Refused,
    ];

    #[test]
    fn a_write_is_never_retried() {
        for observed in ALL_OBSERVED {
            for attempt in 0..3 {
                for refreshed in [false, true] {
                    assert_eq!(
                        decide(CallKind::Write, observed, attempt, refreshed),
                        Decision::Stop
                    );
                    assert_eq!(
                        decide(CallKind::Credential, observed, attempt, refreshed),
                        Decision::Stop
                    );
                }
            }
        }
    }

    #[test]
    fn a_read_retries_transient_failures_within_its_budget() {
        assert_eq!(
            decide(CallKind::Read, Observed::ServerError, 0, false),
            Decision::RetryAfter(Duration::from_secs(1))
        );
        assert_eq!(
            decide(CallKind::Read, Observed::Transport, 1, false),
            Decision::RetryAfter(Duration::from_secs(2))
        );
        assert_eq!(
            decide(CallKind::Read, Observed::Transport, 2, false),
            Decision::Stop
        );
        assert_eq!(
            decide(CallKind::Read, Observed::RateLimited, 0, false),
            Decision::RetryAfter(Duration::ZERO)
        );
        assert_eq!(
            decide(CallKind::Read, Observed::TokenRejected, 1, false),
            Decision::RefreshTokenAndRetry
        );
        assert_eq!(
            decide(CallKind::Read, Observed::TokenRejected, 1, true),
            Decision::Stop
        );
        assert_eq!(
            decide(CallKind::Read, Observed::Refused, 0, false),
            Decision::Stop
        );
    }

    #[test]
    fn rate_headers_parse_as_integers() {
        let headers = [
            ("x-ratelimit-limit", "10"),
            ("x-ratelimit-remaining", "0"),
            ("x-ratelimit-reset", "1"),
            ("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT"),
        ];
        let parsed = RateHeaders::from_lookup(|name| {
            headers.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
        });
        assert_eq!(
            parsed,
            RateHeaders {
                limit: Some(10),
                remaining: Some(0),
                reset_s: Some(1),
                retry_after_s: None,
            }
        );
        assert!(RateHeaders::default().is_empty());
    }

    #[test]
    fn unseen_groups_are_spaced_and_groups_are_independent() {
        let start = Instant::now();
        let mut pacer = Pacer::new(Spacing::PRIOR);
        assert_eq!(pacer.reserve(RateGroup::Order, start), Duration::ZERO);
        assert_eq!(
            pacer.reserve(RateGroup::Order, start),
            Duration::from_millis(200)
        );
        assert_eq!(pacer.reserve(RateGroup::Account, start), Duration::ZERO);
        assert_eq!(
            pacer.reserve(RateGroup::Account, start),
            Duration::from_secs(1)
        );
        assert_eq!(
            pacer.reserve(RateGroup::OrderHistory, start),
            Duration::ZERO
        );
    }

    #[test]
    fn a_seen_bucket_bursts_then_refills_at_its_limit() {
        let start = Instant::now();
        let mut pacer = Pacer::new(Spacing::PRIOR);
        let seen = RateHeaders {
            limit: Some(10),
            remaining: Some(3),
            reset_s: None,
            retry_after_s: None,
        };
        pacer.observe(RateGroup::Order, start, &seen, 200);
        // Three tokens: three calls at once, the fourth waits one refill (100 ms).
        for _ in 0..3 {
            assert_eq!(pacer.reserve(RateGroup::Order, start), Duration::ZERO);
        }
        assert_eq!(
            pacer.reserve(RateGroup::Order, start),
            Duration::from_millis(100)
        );
        assert_eq!(
            pacer.reserve(RateGroup::Order, start),
            Duration::from_millis(200)
        );
        // A second later the bucket is full again (capacity 10).
        let later = start + Duration::from_secs(2);
        for _ in 0..10 {
            assert_eq!(pacer.reserve(RateGroup::Order, later), Duration::ZERO);
        }
        assert_eq!(
            pacer.reserve(RateGroup::Order, later),
            Duration::from_millis(100)
        );
    }

    #[test]
    fn a_429_blocks_the_group_for_retry_after() {
        let start = Instant::now();
        let mut pacer = Pacer::new(Spacing::NONE);
        let limited = RateHeaders {
            limit: Some(10),
            remaining: Some(0),
            reset_s: Some(1),
            retry_after_s: Some(3),
        };
        pacer.observe(RateGroup::Order, start, &limited, 429);
        assert_eq!(
            pacer.reserve(RateGroup::Order, start),
            Duration::from_secs(3)
        );
        assert_eq!(
            pacer.reserve(RateGroup::OrderHistory, start),
            Duration::ZERO
        );
        assert_eq!(pacer.last_headers().get(&RateGroup::Order), Some(&limited));
        // A Retry-After beyond the cap waits the cap.
        let mut capped = Pacer::new(Spacing::NONE);
        let huge = RateHeaders {
            retry_after_s: Some(3_600),
            ..RateHeaders::default()
        };
        capped.observe(RateGroup::Auth, start, &huge, 429);
        assert_eq!(capped.reserve(RateGroup::Auth, start), MAX_WAIT);
    }
}
