//! The external, authoritative wall-clock producer (`plan/OPS.md` OPS-17,
//! `IN-0014` P0-6).
//!
//! OPS-17 asks for a *Windows Time/NTP offset measured against an allowed skew
//! budget*. The host's own wall-versus-monotonic comparison
//! ([`crate::service::ClockHealth::offset_ns`]) cannot answer that question: it
//! is anchored on the same OS clock it is judging, so a machine that boots
//! stably ten minutes wrong and then advances both clocks together measures an
//! offset of exactly zero, forever. Only a second, independent time source can
//! tell this process what time it actually is.
//!
//! So this module is an RFC 4330 SNTP client and nothing else. It sends one
//! 48-byte client packet per server over UDP, reads the reply and computes the
//! two quantities RFC 4330 §5 defines from all four timestamps:
//!
//! ```text
//! offset = ((t2 - t1) + (t3 - t4)) / 2
//! delay  = (t4 - t1) - (t3 - t2)
//! ```
//!
//! `t1`/`t4` are this host's wall readings around the exchange — they are the
//! readings under judgement — and `t2`/`t3` are the server's. A reply that does
//! not echo the exact originate timestamp we sent is not an answer to our
//! question and is refused, as are a kiss-o'-death (stratum 0), an
//! unsynchronised server (LI = 3), a reserved stratum, a non-server mode, a
//! short packet and a round trip wider than the declared budget — a slow path
//! makes the offset estimate worse than the budget it would be judged against.
//!
//! **A failure is never a number.** Every refusal above and every network
//! failure returns a reason code; it does not return an offset of zero and it
//! does not fall back to the local clock. What the consumer does with the
//! absence is [`crate::service::ClockHealth`]'s decision, and it is fail-closed:
//! unknown, stale and skewed all block new risk while leaving protective,
//! reduce, exit, reconcile, drain and kill callable.
use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use serde::Deserialize;

use crate::service::{HostError, Result};

/// One measurement per telemetry sample interval (`local.rs` `SAMPLE_INTERVAL_NS`,
/// IMP-90 §11). The boot takes its first measurement immediately.
pub const MEASUREMENT_INTERVAL_NS: i64 = 60_000_000_000;

/// Fifteen consecutive missed measurements (15 minutes) before a held one stops
/// counting as current. The tolerance exists so that ordinary packet loss does
/// not block trading, and it is bounded so that a time source that has
/// genuinely gone away does. `[U]` prior, derived rather than measured: a
/// crystal oscillator within 100 ppm drifts at most 90 ms in 15 minutes — an
/// order below [`DEFAULT_SKEW_BUDGET_NS`] — and 15 minutes is also where
/// `IMP-40` §17 stops new entries on stale market data, so the two staleness
/// clocks agree.
pub const DEFAULT_MAX_AGE_NS: i64 = MEASUREMENT_INTERVAL_NS * 15;

/// `[U]` — **unmeasured**. IN-0014 P0-6 requires "허용 skew 예산" but names no
/// number, and this repository holds no prior for one. One second is the
/// declared starting budget: it is far wider than any correctly synchronised
/// Windows Time client drifts between polls and far narrower than the errors
/// that corrupt a PIT instant, a session gate or a staleness age. It is a
/// deployment field, so fixing it after measurement is a manifest edit.
pub const DEFAULT_SKEW_BUDGET_NS: i64 = 1_000_000_000;

const DEFAULT_TIMEOUT_NS: i64 = 2_000_000_000;
/// An SNTP offset is uncertain by at most half the round trip (RFC 5905 §8), so
/// 200 ms bounds the error at 100 ms — the one-way delay Microsoft's support
/// boundary assumes for a 1 s accuracy target. `[U]` prior, not measured.
const DEFAULT_MAX_RTT_NS: i64 = 200_000_000;

/// RFC 4330 §4: the SNTP message is 48 octets; an authenticated reply appends a
/// key identifier and message digest, which this client does not verify and
/// therefore reads past.
const PACKET_BYTES: usize = 48;
const MAX_REPLY_BYTES: usize = 68;
const ORIGINATE_OFFSET: usize = 24;
const RECEIVE_OFFSET: usize = 32;
const TRANSMIT_OFFSET: usize = 40;
/// LI = 0 (no warning), VN = 4, Mode = 3 (client).
const CLIENT_FIRST_BYTE: u8 = 0b00_100_011;
const MODE_SERVER: u8 = 4;
const LEAP_UNSYNCHRONIZED: u8 = 3;
/// RFC 4330 §4: 16-255 are reserved; a server never answers with one.
const MAX_STRATUM: u8 = 15;
/// Seconds between the NTP epoch (1900-01-01) and the Unix epoch (1970-01-01).
const NTP_UNIX_DELTA_SECS: u64 = 2_208_988_800;
const NANOS_PER_SEC: i64 = 1_000_000_000;
const NANOS_PER_SEC_U64: u64 = 1_000_000_000;

/// Why no external measurement exists. These are the codes that reach the
/// health document, so each one names a distinct operator action.
pub const NO_SERVER_DECLARED: &str = "CLOCK_SYNC_NO_SERVER_DECLARED";
pub const SERVER_UNRESOLVED: &str = "CLOCK_SYNC_SERVER_UNRESOLVED";
pub const RESOLVE_TIMEOUT: &str = "CLOCK_SYNC_RESOLVE_TIMEOUT";
pub const SOCKET_UNAVAILABLE: &str = "CLOCK_SYNC_SOCKET_UNAVAILABLE";
pub const SEND_FAILED: &str = "CLOCK_SYNC_SEND_FAILED";
pub const NO_REPLY: &str = "CLOCK_SYNC_NO_REPLY";
pub const SHORT_REPLY: &str = "CLOCK_SYNC_SHORT_REPLY";
pub const NOT_A_SERVER_REPLY: &str = "CLOCK_SYNC_NOT_A_SERVER_REPLY";
pub const VERSION_UNSUPPORTED: &str = "CLOCK_SYNC_VERSION_UNSUPPORTED";
pub const UNSYNCHRONIZED: &str = "CLOCK_SYNC_UNSYNCHRONIZED";
pub const KISS_OF_DEATH: &str = "CLOCK_SYNC_KISS_OF_DEATH";
pub const STRATUM_RESERVED: &str = "CLOCK_SYNC_STRATUM_RESERVED";
pub const BOGUS_ORIGIN: &str = "CLOCK_SYNC_BOGUS_ORIGIN";
pub const NO_TRANSMIT_TIMESTAMP: &str = "CLOCK_SYNC_NO_TRANSMIT_TIMESTAMP";
pub const NEGATIVE_ROUND_TRIP: &str = "CLOCK_SYNC_NEGATIVE_ROUND_TRIP";
pub const ROUND_TRIP_TOO_LONG: &str = "CLOCK_SYNC_ROUND_TRIP_TOO_LONG";
pub const LOCAL_CLOCK_UNUSABLE: &str = "CLOCK_SYNC_LOCAL_CLOCK_UNUSABLE";
pub const SERVER_TIME_UNUSABLE: &str = "CLOCK_SYNC_SERVER_TIME_UNUSABLE";

/// Where the authoritative time comes from and what counts as agreement with
/// it. A deployment field (`DeploymentManifest::clock_sync`), because the answer
/// is site-local: a machine on a domain asks its domain controller, a standalone
/// desk asks a public pool, and an isolated host declares its own appliance.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct ClockSyncPolicy {
    /// `host:port` of every server that may answer. All of them are asked; with
    /// three or more answers the median offset wins, with fewer the shortest
    /// round trip (`select`).
    pub servers: Vec<String>,
    /// Name-lookup, send and receive deadline per server.
    pub timeout_ns: i64,
    /// Widest round trip whose offset estimate is still accepted.
    pub max_rtt_ns: i64,
    /// Widest absolute offset still called HEALTHY (`[U]`, see
    /// [`DEFAULT_SKEW_BUDGET_NS`]).
    pub skew_budget_ns: i64,
    /// Oldest accepted measurement still called current.
    pub max_age_ns: i64,
}

impl Default for ClockSyncPolicy {
    fn default() -> Self {
        Self {
            // Four independent operators that publish free public NTP for any
            // use (RFC 8633 §3.2 asks for at least four sources, §3.6 for ones
            // the operator permits): losing one or two still leaves an answer.
            // Some public services smear leap seconds; a smear departs from UTC
            // by at most 0.5 s, inside the 1 s budget below.
            servers: vec![
                "time.windows.com:123".to_string(),
                "time.nist.gov:123".to_string(),
                "time.cloudflare.com:123".to_string(),
                "time.google.com:123".to_string(),
            ],
            timeout_ns: DEFAULT_TIMEOUT_NS,
            max_rtt_ns: DEFAULT_MAX_RTT_NS,
            skew_budget_ns: DEFAULT_SKEW_BUDGET_NS,
            max_age_ns: DEFAULT_MAX_AGE_NS,
        }
    }
}

impl ClockSyncPolicy {
    /// A declared-but-unusable policy refuses the deployment instead of
    /// silently blocking every new position forever, and an operator has to
    /// learn that from the boot, not from a month of refusals. Each refusal is
    /// a policy that can never produce a HEALTHY verdict:
    ///
    /// * an empty server list, or a non-positive deadline or round trip;
    /// * a skew budget of zero or less — every SNTP offset is uncertain by half
    ///   its round trip (RFC 5905 §8), so no real measurement is ever exactly
    ///   zero;
    /// * a maximum age shorter than [`MEASUREMENT_INTERVAL_NS`] — a measurement
    ///   would go stale before the next one is due, so the clock would be STALE
    ///   between every pair of measurements.
    pub fn verify(&self) -> Result<()> {
        if self.servers.is_empty()
            || self.servers.iter().any(String::is_empty)
            || self.timeout_ns <= 0
            || self.max_rtt_ns <= 0
            || self.skew_budget_ns <= 0
            || self.max_age_ns < MEASUREMENT_INTERVAL_NS
        {
            return Err(HostError::Contract(
                "deployment clock_sync fields out of contract",
            ));
        }
        Ok(())
    }
}

/// One accepted external measurement, in this host's own frames.
///
/// `measured_mono_ns` is the monotonic instant the exchange started at, in the
/// caller's monotonic frame, and it is what ages the measurement. Monotonic,
/// because the age of a clock measurement may not itself be computed on the
/// clock under judgement.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ClockSyncVerdict {
    /// The server that answered, exactly as the policy declared it.
    pub source: String,
    /// Authoritative time minus this host's wall clock. Positive = this host is
    /// behind, negative = ahead.
    pub offset_ns: i64,
    /// RFC 4330 round-trip delay of the exchange that produced `offset_ns`.
    pub rtt_ns: i64,
    pub measured_mono_ns: i64,
    /// This host's own wall reading at `t4`, kept so that an offset can be read
    /// beside the instant it corrects.
    pub measured_unix_ns: i64,
}

/// RFC 4330 §5 offset and delay, before they are judged against any budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SntpMeasurement {
    pub offset_ns: i64,
    pub rtt_ns: i64,
}

/// One client packet and the `t1` inside it.
///
/// The originate timestamp is kept beside the bytes because the reply is only
/// an answer to *this* request if it echoes that exact value back, and because
/// `t1` is one of the four timestamps the offset is computed from.
pub struct SntpRequest {
    packet: [u8; PACKET_BYTES],
    origin: u64,
    t1_unix_ns: i64,
}

impl SntpRequest {
    /// `t1_unix_ns` is this host's wall reading immediately before the send.
    pub fn new(t1_unix_ns: i64) -> std::result::Result<Self, &'static str> {
        let origin = to_ntp(t1_unix_ns)?;
        let mut packet = [0_u8; PACKET_BYTES];
        packet[0] = CLIENT_FIRST_BYTE;
        packet[TRANSMIT_OFFSET..].copy_from_slice(&origin.to_be_bytes());
        Ok(Self {
            packet,
            origin,
            t1_unix_ns,
        })
    }

    pub fn packet(&self) -> &[u8] {
        &self.packet
    }
}

/// Judges one reply against the request that produced it and returns RFC 4330's
/// offset and delay. No I/O, no clock read: the two local instants are inputs.
pub fn interpret(
    reply: &[u8],
    request: &SntpRequest,
    t4_unix_ns: i64,
    max_rtt_ns: i64,
) -> std::result::Result<SntpMeasurement, &'static str> {
    let head: &[u8; PACKET_BYTES] = reply
        .get(..PACKET_BYTES)
        .and_then(|head| head.try_into().ok())
        .ok_or(SHORT_REPLY)?;
    let leap = head[0] >> 6;
    let version = (head[0] >> 3) & 0b111;
    let mode = head[0] & 0b111;
    if mode != MODE_SERVER {
        return Err(NOT_A_SERVER_REPLY);
    }
    if !(3..=4).contains(&version) {
        return Err(VERSION_UNSUPPORTED);
    }
    // RFC 4330 §5: LI = 3 is the server saying its own clock is not
    // synchronised. Its timestamps are not authority for anything.
    if leap == LEAP_UNSYNCHRONIZED {
        return Err(UNSYNCHRONIZED);
    }
    let stratum = head[1];
    if stratum == 0 {
        // Kiss-o'-death: the reference identifier carries a refusal code (DENY,
        // RSTR, RATE). The client must stop asking this server, never parse the
        // timestamps.
        return Err(KISS_OF_DEATH);
    }
    if stratum > MAX_STRATUM {
        return Err(STRATUM_RESERVED);
    }
    // The bogus-packet check: an answer that does not carry back the exact
    // originate timestamp we sent belongs to some other exchange (a replay, a
    // late duplicate, an off-path forgery) and cannot date this one.
    if timestamp_at(head, ORIGINATE_OFFSET) != request.origin {
        return Err(BOGUS_ORIGIN);
    }
    let transmit = timestamp_at(head, TRANSMIT_OFFSET);
    if transmit == 0 {
        return Err(NO_TRANSMIT_TIMESTAMP);
    }
    let t1 = i128::from(request.t1_unix_ns);
    let t2 = i128::from(from_ntp(timestamp_at(head, RECEIVE_OFFSET))?);
    let t3 = i128::from(from_ntp(transmit)?);
    let t4 = i128::from(t4_unix_ns);
    let rtt = (t4 - t1) - (t3 - t2);
    if rtt < 0 {
        return Err(NEGATIVE_ROUND_TRIP);
    }
    if rtt > i128::from(max_rtt_ns) {
        return Err(ROUND_TRIP_TOO_LONG);
    }
    let offset = ((t2 - t1) + (t3 - t4)) / 2;
    Ok(SntpMeasurement {
        offset_ns: i64::try_from(offset).map_err(|_| SERVER_TIME_UNUSABLE)?,
        rtt_ns: i64::try_from(rtt).map_err(|_| SERVER_TIME_UNUSABLE)?,
    })
}

/// Looks a `host:port` up. A plain function so a golden can stand in a
/// resolver that hangs.
type Resolver = fn(&str) -> std::io::Result<Vec<SocketAddr>>;

fn system_resolver(server: &str) -> std::io::Result<Vec<SocketAddr>> {
    server.to_socket_addrs().map(Iterator::collect)
}

/// A name lookup still running, and the channel its answer arrives on.
type PendingLookup = mpsc::Receiver<std::io::Result<Vec<SocketAddr>>>;

/// The SNTP client itself: policy in, one verdict or one reason code out.
///
/// It keeps two pieces of state between measurements, both bounded by the
/// declared server list: the servers that answered with a kiss-o'-death and
/// are not asked again until the policy window has passed, and the name
/// lookups that outlived their deadline and are still running.
pub struct ClockSyncProbe {
    policy: ClockSyncPolicy,
    /// Server → the monotonic instant it may be asked again.
    silenced: BTreeMap<String, i64>,
    /// Server → its lookup still running past its deadline. At most one each.
    lookups: BTreeMap<String, PendingLookup>,
    resolver: Resolver,
}

impl ClockSyncProbe {
    pub fn new(policy: ClockSyncPolicy) -> Self {
        Self::with_resolver(policy, system_resolver)
    }

    fn with_resolver(policy: ClockSyncPolicy, resolver: Resolver) -> Self {
        Self {
            policy,
            silenced: BTreeMap::new(),
            lookups: BTreeMap::new(),
            resolver,
        }
    }

    /// Asks every declared server and keeps one answer (`select`: the median
    /// offset of three or more, else the shortest round trip).
    /// `monotonic_ns` is the caller's monotonic reading at the start of the
    /// exchange; it dates the verdict and the kiss-o'-death silences, and
    /// never comes from the wall clock being judged.
    ///
    /// A server that answered with a kiss-o'-death is not asked again for
    /// `max_age_ns` (RFC 5905 §7.4: a client told DENY, RSTR or RATE must stop
    /// or slow down); until then it counts as refusing for that reason.
    ///
    /// When no server answers, the reason from the first one asked is returned:
    /// refusing to invent a number is the whole point of this module.
    pub fn measure(
        &mut self,
        monotonic_ns: i64,
    ) -> std::result::Result<ClockSyncVerdict, &'static str> {
        let mut first_failure = None;
        let mut answers = Vec::new();
        for server in self.policy.servers.clone() {
            if self
                .silenced
                .get(&server)
                .is_some_and(|until| monotonic_ns < *until)
            {
                first_failure.get_or_insert(KISS_OF_DEATH);
                continue;
            }
            match self.ask(&server, monotonic_ns) {
                Ok(verdict) => {
                    self.silenced.remove(&server);
                    answers.push(verdict);
                }
                Err(reason) => {
                    if reason == KISS_OF_DEATH {
                        let until = monotonic_ns.saturating_add(self.policy.max_age_ns);
                        self.silenced.insert(server, until);
                    }
                    first_failure.get_or_insert(reason);
                }
            }
        }
        select(answers).ok_or(first_failure.unwrap_or(NO_SERVER_DECLARED))
    }

    /// The server's first address, looked up off this thread under the policy
    /// deadline.
    ///
    /// A lookup that outlives its deadline keeps running and keeps its slot:
    /// the next measurement waits on that same lookup again instead of starting
    /// a second one, so a resolver that hangs costs one deadline per
    /// measurement and holds at most one thread per server.
    fn resolve(&mut self, server: &str) -> std::result::Result<SocketAddr, &'static str> {
        let pending = match self.lookups.remove(server) {
            Some(pending) => pending,
            None => {
                let (send, receive) = mpsc::sync_channel(1);
                let resolver = self.resolver;
                let name = server.to_string();
                std::thread::Builder::new()
                    .name("clock-sync-resolve".to_string())
                    .spawn(move || {
                        // The probe may have been dropped while the lookup ran;
                        // an answer nobody waits for is let go with its thread.
                        let _ = send.send(resolver(&name));
                    })
                    .map_err(|_| SERVER_UNRESOLVED)?;
                receive
            }
        };
        let deadline = Duration::from_nanos(self.policy.timeout_ns.unsigned_abs());
        match pending.recv_timeout(deadline) {
            Ok(Ok(addresses)) => addresses.into_iter().next().ok_or(SERVER_UNRESOLVED),
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => Err(SERVER_UNRESOLVED),
            Err(RecvTimeoutError::Timeout) => {
                self.lookups.insert(server.to_string(), pending);
                Err(RESOLVE_TIMEOUT)
            }
        }
    }

    fn ask(
        &mut self,
        server: &str,
        monotonic_ns: i64,
    ) -> std::result::Result<ClockSyncVerdict, &'static str> {
        let address = self.resolve(server)?;
        let any = if address.is_ipv4() {
            SocketAddr::from(([0, 0, 0, 0], 0))
        } else {
            SocketAddr::from(([0_u16; 8], 0))
        };
        let socket = UdpSocket::bind(any).map_err(|_| SOCKET_UNAVAILABLE)?;
        let deadline = Duration::from_nanos(self.policy.timeout_ns.unsigned_abs());
        socket
            .set_read_timeout(Some(deadline))
            .and_then(|()| socket.set_write_timeout(Some(deadline)))
            // A connected UDP socket drops datagrams from any other peer, which
            // is the cheapest half of off-path forgery defence; the originate
            // echo is the other half.
            .and_then(|()| socket.connect(address))
            .map_err(|_| SOCKET_UNAVAILABLE)?;
        let t1 = unix_now()?;
        let request = SntpRequest::new(t1)?;
        socket.send(request.packet()).map_err(|_| SEND_FAILED)?;
        let mut reply = [0_u8; MAX_REPLY_BYTES];
        let read = socket.recv(&mut reply).map_err(|_| NO_REPLY)?;
        let t4 = unix_now()?;
        let measured = interpret(&reply[..read], &request, t4, self.policy.max_rtt_ns)?;
        Ok(ClockSyncVerdict {
            source: server.to_string(),
            offset_ns: measured.offset_ns,
            rtt_ns: measured.rtt_ns,
            measured_mono_ns: monotonic_ns,
            measured_unix_ns: t4,
        })
    }
}

/// The one answer a measurement reports.
///
/// With three or more answers the median offset wins — for an even count, the
/// middle answer with the shorter round trip. A falseticker, a server whose
/// clock is wrong however short its path, sits at one end of the order and
/// cannot move the middle: this is the simplest form of RFC 5905's selection
/// (intersection) idea, trusting what the majority agrees on. With one or two
/// answers there is no majority, and the shortest round trip wins, because
/// the shortest path carries the smallest offset error (RFC 5905 §8: at most
/// half the round trip). Ties keep the declaration order.
fn select(mut answers: Vec<ClockSyncVerdict>) -> Option<ClockSyncVerdict> {
    if answers.len() < 3 {
        return answers.into_iter().min_by_key(|answer| answer.rtt_ns);
    }
    answers.sort_by_key(|answer| answer.offset_ns);
    let middle = answers.len() / 2;
    let chosen = if answers.len().is_multiple_of(2)
        && answers[middle - 1].rtt_ns <= answers[middle].rtt_ns
    {
        middle - 1
    } else {
        middle
    };
    Some(answers.swap_remove(chosen))
}

/// The measurement loop, off the service tick.
///
/// A blocking socket read belongs on its own thread: an unreachable time server
/// would otherwise add its whole timeout to a tick, and the tick is what renews
/// the lease and is what OPS-15 measures. The channel holds one slot, so a
/// stalled consumer can only lose intermediate measurements, never grow.
pub struct ClockSyncWorker {
    samples: std::sync::mpsc::Receiver<std::result::Result<ClockSyncVerdict, &'static str>>,
}

impl ClockSyncWorker {
    /// Measures once immediately, then every `MEASUREMENT_INTERVAL_NS`.
    /// `origin` is the instant the caller's monotonic frame counts from.
    pub fn spawn(mut probe: ClockSyncProbe, origin: std::time::Instant) -> Self {
        let (send, samples) = std::sync::mpsc::sync_channel(1);
        let interval = Duration::from_nanos(MEASUREMENT_INTERVAL_NS.unsigned_abs());
        std::thread::spawn(move || {
            loop {
                let monotonic_ns = i64::try_from(origin.elapsed().as_nanos()).unwrap_or(i64::MAX);
                if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) =
                    send.try_send(probe.measure(monotonic_ns))
                {
                    return;
                }
                std::thread::sleep(interval);
            }
        });
        Self { samples }
    }

    /// The newest measurement, or `None` when none arrived since the last call.
    /// Intermediate measurements are discarded on purpose: only the freshest
    /// one can date the clock.
    pub fn latest(&self) -> Option<std::result::Result<ClockSyncVerdict, &'static str>> {
        let mut newest = None;
        while let Ok(sample) = self.samples.try_recv() {
            newest = Some(sample);
        }
        newest
    }
}

fn unix_now() -> std::result::Result<i64, &'static str> {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| LOCAL_CLOCK_UNUSABLE)?
            .as_nanos(),
    )
    .map_err(|_| LOCAL_CLOCK_UNUSABLE)
}

fn timestamp_at(packet: &[u8; PACKET_BYTES], offset: usize) -> u64 {
    let mut raw = [0_u8; 8];
    raw.copy_from_slice(&packet[offset..offset + 8]);
    u64::from_be_bytes(raw)
}

/// Unix nanoseconds to an NTP 64-bit timestamp (32-bit seconds since 1900,
/// 32-bit binary fraction).
fn to_ntp(unix_ns: i64) -> std::result::Result<u64, &'static str> {
    if unix_ns < 0 {
        return Err(LOCAL_CLOCK_UNUSABLE);
    }
    let seconds = u64::try_from(unix_ns / NANOS_PER_SEC).map_err(|_| LOCAL_CLOCK_UNUSABLE)?
        + NTP_UNIX_DELTA_SECS;
    if seconds > u64::from(u32::MAX) {
        // NTP era 1 begins in 2036; this client does not implement era
        // disambiguation and says so rather than wrapping silently.
        return Err(LOCAL_CLOCK_UNUSABLE);
    }
    let nanos = u64::try_from(unix_ns % NANOS_PER_SEC).map_err(|_| LOCAL_CLOCK_UNUSABLE)?;
    Ok((seconds << 32) | ((nanos << 32) / NANOS_PER_SEC_U64))
}

/// The inverse. An era-1 timestamp (seconds before the Unix epoch) is refused
/// rather than reinterpreted.
fn from_ntp(raw: u64) -> std::result::Result<i64, &'static str> {
    let seconds = (raw >> 32)
        .checked_sub(NTP_UNIX_DELTA_SECS)
        .ok_or(SERVER_TIME_UNUSABLE)?;
    let nanos = ((raw & u64::from(u32::MAX)) * NANOS_PER_SEC_U64) >> 32;
    let total = seconds
        .checked_mul(NANOS_PER_SEC_U64)
        .and_then(|s| s.checked_add(nanos))
        .ok_or(SERVER_TIME_UNUSABLE)?;
    i64::try_from(total).map_err(|_| SERVER_TIME_UNUSABLE)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;

    use super::*;

    const MS: i64 = 1_000_000;

    fn answer(source: &str, offset_ns: i64, rtt_ns: i64) -> ClockSyncVerdict {
        ClockSyncVerdict {
            source: source.to_string(),
            offset_ns,
            rtt_ns,
            measured_mono_ns: 0,
            measured_unix_ns: 0,
        }
    }

    /// Three servers, one ten minutes wrong on the shortest path: the median
    /// ignores it on either side. Under the shortest-round-trip rule it would
    /// have won both times.
    #[test]
    fn three_answers_take_the_median_offset_and_a_falseticker_is_ignored() {
        for liar in [600_000 * MS, -600_000 * MS] {
            let picked = select(vec![
                answer("a", 4 * MS, 40 * MS),
                answer("liar", liar, MS),
                answer("b", 6 * MS, 30 * MS),
            ])
            .expect("three answers");
            assert_ne!(picked.source, "liar", "{liar}");
            assert!(picked.offset_ns.abs() < 10 * MS, "{picked:?}");
        }
        // The middle of the offset order, whatever the declaration order.
        let picked = select(vec![
            answer("high", 9 * MS, MS),
            answer("low", MS, MS),
            answer("mid", 5 * MS, 90 * MS),
        ])
        .expect("three answers");
        assert_eq!(picked.source, "mid");
    }

    /// Four answers have two middles; the one with the shorter path wins, and a
    /// tie keeps the lower offset.
    #[test]
    fn four_answers_take_the_middle_pair_member_with_the_shorter_path() {
        let answers = |left_rtt, right_rtt| {
            vec![
                answer("liar", 600_000 * MS, MS),
                answer("a", 2 * MS, 50 * MS),
                answer("left", 4 * MS, left_rtt),
                answer("right", 6 * MS, right_rtt),
            ]
        };
        // Sorted by offset: a, left, right, liar — the middles are left and right.
        assert_eq!(select(answers(30 * MS, 20 * MS)).unwrap().source, "right");
        assert_eq!(select(answers(20 * MS, 30 * MS)).unwrap().source, "left");
        assert_eq!(select(answers(20 * MS, 20 * MS)).unwrap().source, "left");
    }

    /// Below three there is no majority to trust, and the shortest path wins.
    #[test]
    fn fewer_than_three_answers_take_the_shortest_path() {
        let two = select(vec![
            answer("far", MS, 80 * MS),
            answer("near", 7 * MS, 10 * MS),
        ]);
        assert_eq!(two.unwrap().source, "near");
        let tie = select(vec![
            answer("first", MS, 10 * MS),
            answer("second", 2 * MS, 10 * MS),
        ]);
        assert_eq!(
            tie.unwrap().source,
            "first",
            "a tie keeps declaration order"
        );
        assert_eq!(
            select(vec![answer("only", 3 * MS, 99 * MS)])
                .unwrap()
                .source,
            "only"
        );
        assert_eq!(select(Vec::new()), None);
    }

    /// `verify` refuses the two policies that can never be HEALTHY, each at its
    /// boundary.
    #[test]
    fn verify_refuses_a_budget_nothing_meets_and_an_age_shorter_than_one_measurement() {
        let policy = |skew_budget_ns, max_age_ns| ClockSyncPolicy {
            skew_budget_ns,
            max_age_ns,
            ..ClockSyncPolicy::default()
        };
        assert!(ClockSyncPolicy::default().verify().is_ok());
        assert!(policy(1, MEASUREMENT_INTERVAL_NS).verify().is_ok());
        assert!(
            policy(0, MEASUREMENT_INTERVAL_NS).verify().is_err(),
            "skew 0"
        );
        assert!(
            policy(-1, MEASUREMENT_INTERVAL_NS).verify().is_err(),
            "skew < 0"
        );
        assert!(
            policy(1, MEASUREMENT_INTERVAL_NS - 1).verify().is_err(),
            "an age one nanosecond shorter than a measurement interval"
        );
    }

    /// A loopback server that answers every request with a kiss-o'-death and
    /// counts the requests.
    fn kiss_of_death_server() -> (String, Arc<AtomicUsize>) {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("a loopback socket");
        socket
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("a read timeout");
        let address = socket.local_addr().expect("an address").to_string();
        let asked = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&asked);
        std::thread::spawn(move || {
            let mut request = [0_u8; MAX_REPLY_BYTES];
            while let Ok((_, peer)) = socket.recv_from(&mut request) {
                counter.fetch_add(1, Ordering::SeqCst);
                let mut reply = [0_u8; PACKET_BYTES];
                reply[0] = 0b00_100_100; // LI 0, VN 4, mode 4 (server)
                reply[1] = 0; // stratum 0: kiss-o'-death
                reply[12..16].copy_from_slice(b"RATE");
                if socket.send_to(&reply, peer).is_err() {
                    return;
                }
            }
        });
        (address, asked)
    }

    /// A kiss-o'-death silences that server for the policy window, and only
    /// that long.
    #[test]
    fn a_kiss_of_death_silences_the_server_for_the_policy_window() {
        let (address, asked) = kiss_of_death_server();
        let window = MEASUREMENT_INTERVAL_NS;
        let mut probe = ClockSyncProbe::new(ClockSyncPolicy {
            servers: vec![address],
            max_age_ns: window,
            ..ClockSyncPolicy::default()
        });
        assert_eq!(probe.measure(0), Err(KISS_OF_DEATH));
        assert_eq!(asked.load(Ordering::SeqCst), 1);

        // Inside the window the server is not asked, and still says why.
        assert_eq!(probe.measure(window - 1), Err(KISS_OF_DEATH));
        assert_eq!(
            asked.load(Ordering::SeqCst),
            1,
            "a silenced server was asked"
        );

        // At the end of the window it is asked again.
        assert_eq!(probe.measure(window), Err(KISS_OF_DEATH));
        assert_eq!(asked.load(Ordering::SeqCst), 2);
    }

    static SLOW_LOOKUPS: AtomicUsize = AtomicUsize::new(0);

    /// A resolver that answers after 1.5 s, and counts how often it was asked.
    fn slow_resolver(_: &str) -> std::io::Result<Vec<SocketAddr>> {
        SLOW_LOOKUPS.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(1_500));
        Ok(vec![SocketAddr::from(([127, 0, 0, 1], 123))])
    }

    /// A lookup that hangs costs one deadline, not the measurement, and holds
    /// one thread however often the probe asks; once it finishes, its answer is
    /// used.
    #[test]
    fn a_hanging_lookup_costs_one_deadline_and_holds_one_thread() {
        let server = "slow.invalid:123";
        let mut probe = ClockSyncProbe::with_resolver(
            ClockSyncPolicy {
                servers: vec![server.to_string()],
                timeout_ns: 20 * MS,
                ..ClockSyncPolicy::default()
            },
            slow_resolver,
        );
        let started = Instant::now();
        assert_eq!(probe.resolve(server), Err(RESOLVE_TIMEOUT));
        assert!(
            started.elapsed() < Duration::from_millis(1_000),
            "the probe waited for the lookup: {:?}",
            started.elapsed()
        );
        assert_eq!(probe.resolve(server), Err(RESOLVE_TIMEOUT));
        assert_eq!(
            SLOW_LOOKUPS.load(Ordering::SeqCst),
            1,
            "a second lookup started while the first was running"
        );
        // The same lookup finishes and is used; no second one ever starts.
        let deadline = Instant::now() + Duration::from_secs(20);
        let resolved = loop {
            match probe.resolve(server) {
                Err(RESOLVE_TIMEOUT) if Instant::now() < deadline => continue,
                other => break other,
            }
        };
        assert_eq!(resolved, Ok(SocketAddr::from(([127, 0, 0, 1], 123))));
        assert_eq!(SLOW_LOOKUPS.load(Ordering::SeqCst), 1);
    }
}
