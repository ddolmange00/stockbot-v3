//! Call pacing and the retry rule.
//!
//! # Pace
//!
//! [`PAPER_MIN_INTERVAL`] = 1.0 s between any two REST calls of this client.
//! Basis: KIS portal notice `d0d1a83f` (as of 2026-04-20: paper accounts limited
//! to **one call per second**, previously two) — **relayed by lead, not fetched
//! by this crate** (the portal is a JavaScript shell). The official example
//! intends 0.5 s for paper (`examples_llm/kis_auth.py:151`), but it assigns a
//! local variable in `changeTREnv` without `global`, so the module default
//! 0.1 s (`:57`) is what `smart_sleep()` (`:258-262`) actually sleeps — the
//! example's figure is not evidence of a working pace. The probe reports any
//! `EGW00201` it meets.
//!
//! # Retry
//!
//! [`decide`] is the whole rule, pure so it is tested without a socket:
//!
//! * an **order POST** is never retried, whatever happened;
//! * a token issuance is never retried here (the one-per-minute limit makes a
//!   quick retry a guaranteed `EGW00133`);
//! * a query retries a rate refusal (`EGW00201`/429), a 5xx or a transport
//!   failure up to [`MAX_QUERY_RETRIES`] times with backoff, and re-reads the
//!   token once on an expired-token code.

use std::time::{Duration, Instant};

/// Minimum spacing between two REST calls (module doc).
pub const PAPER_MIN_INTERVAL: Duration = Duration::from_secs(1);
/// Retries a query may take after its first attempt.
pub const MAX_QUERY_RETRIES: u32 = 2;
/// Base backoff of a query retry; doubled per attempt.
pub const RETRY_BACKOFF_BASE: Duration = Duration::from_millis(1_000);

/// Spaces calls at least `interval` apart.
#[derive(Debug)]
pub struct Pacer {
    interval: Duration,
    next_at: Option<Instant>,
}

impl Pacer {
    /// A pacer with the given spacing.
    pub const fn new(interval: Duration) -> Pacer {
        Pacer {
            interval,
            next_at: None,
        }
    }

    /// Reserves the next slot at or after `now`; returns how long to wait
    /// before sending. The slot after it is `interval` later.
    pub fn reserve(&mut self, now: Instant) -> Duration {
        let at = match self.next_at {
            Some(next) if next > now => next,
            _ => now,
        };
        self.next_at = Some(at + self.interval);
        at - now
    }
}

/// Which kind of call is being decided about.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum CallKind {
    /// A read-only GET.
    Query,
    /// An order or revise/cancel POST.
    OrderPost,
    /// `/oauth2/tokenP` or `/oauth2/Approval`.
    Credential,
}

/// What a call observed.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Observed {
    /// `rt_cd == "0"` on 200.
    Ok,
    /// `EGW00201` or HTTP 429.
    RateLimited,
    /// `EGW00121`/`EGW00123`.
    TokenExpired,
    /// HTTP 5xx without a more specific code.
    ServerError,
    /// The request could not be completed.
    Transport,
    /// Any other refusal.
    Refused,
}

/// What to do next.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Done (success or final failure).
    Stop,
    /// Wait, then send the same call again.
    RetryAfter(Duration),
    /// Drop the held token, get a fresh one, send again.
    RefreshTokenAndRetry,
}

/// The retry rule (module doc). `attempt` counts from 0 for the first send.
pub fn decide(kind: CallKind, observed: Observed, attempt: u32) -> Decision {
    match kind {
        CallKind::OrderPost | CallKind::Credential => Decision::Stop,
        CallKind::Query => {
            if attempt >= MAX_QUERY_RETRIES {
                return Decision::Stop;
            }
            match observed {
                Observed::Ok | Observed::Refused => Decision::Stop,
                Observed::TokenExpired if attempt == 0 => Decision::RefreshTokenAndRetry,
                Observed::TokenExpired => Decision::Stop,
                Observed::RateLimited | Observed::ServerError | Observed::Transport => {
                    Decision::RetryAfter(RETRY_BACKOFF_BASE * 2_u32.pow(attempt))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_order_post_is_never_retried() {
        for observed in [
            Observed::Ok,
            Observed::RateLimited,
            Observed::TokenExpired,
            Observed::ServerError,
            Observed::Transport,
            Observed::Refused,
        ] {
            for attempt in 0..3 {
                assert_eq!(
                    decide(CallKind::OrderPost, observed, attempt),
                    Decision::Stop
                );
                assert_eq!(
                    decide(CallKind::Credential, observed, attempt),
                    Decision::Stop
                );
            }
        }
    }

    #[test]
    fn a_query_retries_transient_failures_within_its_budget() {
        assert_eq!(
            decide(CallKind::Query, Observed::RateLimited, 0),
            Decision::RetryAfter(Duration::from_secs(1))
        );
        assert_eq!(
            decide(CallKind::Query, Observed::ServerError, 1),
            Decision::RetryAfter(Duration::from_secs(2))
        );
        assert_eq!(
            decide(CallKind::Query, Observed::Transport, 2),
            Decision::Stop
        );
        assert_eq!(
            decide(CallKind::Query, Observed::TokenExpired, 0),
            Decision::RefreshTokenAndRetry
        );
        assert_eq!(
            decide(CallKind::Query, Observed::TokenExpired, 1),
            Decision::Stop
        );
        assert_eq!(
            decide(CallKind::Query, Observed::Refused, 0),
            Decision::Stop
        );
        assert_eq!(decide(CallKind::Query, Observed::Ok, 0), Decision::Stop);
    }

    #[test]
    fn the_pacer_spaces_calls_by_the_interval() {
        let start = Instant::now();
        let mut pacer = Pacer::new(PAPER_MIN_INTERVAL);
        assert_eq!(pacer.reserve(start), Duration::ZERO);
        assert_eq!(pacer.reserve(start), Duration::from_secs(1));
        assert_eq!(pacer.reserve(start), Duration::from_secs(2));
        // Long after, no wait; and the slot after that is a full interval on.
        let later = start + Duration::from_secs(10);
        assert_eq!(pacer.reserve(later), Duration::ZERO);
        assert_eq!(
            pacer.reserve(later + Duration::from_millis(400)),
            Duration::from_millis(600)
        );
    }
}
