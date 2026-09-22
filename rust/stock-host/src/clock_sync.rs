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
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use serde::Deserialize;

use crate::service::{HostError, Result};

/// One measurement per telemetry sample interval (`local.rs` `SAMPLE_INTERVAL_NS`,
/// IMP-90 §11). The boot takes its first measurement immediately.
pub const MEASUREMENT_INTERVAL_NS: i64 = 60_000_000_000;

/// Five consecutive missed measurements before a held one stops counting as
/// current. The tolerance exists so that ordinary packet loss does not block
/// trading, and it is bounded so that a time source that has genuinely gone
/// away does. `[U]` — derived from the sample interval, not measured.
pub const DEFAULT_MAX_AGE_NS: i64 = MEASUREMENT_INTERVAL_NS * 5;

/// `[U]` — **unmeasured**. IN-0014 P0-6 requires "허용 skew 예산" but names no
/// number, and this repository holds no prior for one. One second is the
/// declared starting budget: it is far wider than any correctly synchronised
/// Windows Time client drifts between polls and far narrower than the errors
/// that corrupt a PIT instant, a session gate or a staleness age. It is a
/// deployment field, so fixing it after measurement is a manifest edit.
pub const DEFAULT_SKEW_BUDGET_NS: i64 = 1_000_000_000;

const DEFAULT_TIMEOUT_NS: i64 = 2_000_000_000;
const DEFAULT_MAX_RTT_NS: i64 = 250_000_000;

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
    /// `host:port` of every server that may answer. All of them are asked and
    /// the lowest round trip wins, because the shortest path carries the
    /// smallest offset error.
    pub servers: Vec<String>,
    /// Send/receive deadline per server.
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
            servers: vec![
                "time.windows.com:123".to_string(),
                "time.nist.gov:123".to_string(),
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
    /// silently blocking every new position forever: an empty server list or a
    /// non-positive deadline can never produce a HEALTHY verdict, and an
    /// operator has to learn that from the boot, not from a month of refusals.
    pub fn verify(&self) -> Result<()> {
        if self.servers.is_empty()
            || self.servers.iter().any(String::is_empty)
            || self.timeout_ns <= 0
            || self.max_rtt_ns <= 0
            || self.skew_budget_ns < 0
            || self.max_age_ns <= 0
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

/// The SNTP client itself: policy in, one verdict or one reason code out.
pub struct ClockSyncProbe {
    policy: ClockSyncPolicy,
}

impl ClockSyncProbe {
    pub const fn new(policy: ClockSyncPolicy) -> Self {
        Self { policy }
    }

    /// Asks every declared server and keeps the answer that travelled the
    /// shortest path. `monotonic_ns` is the caller's monotonic reading at the
    /// start of the exchange; it dates the verdict and never comes from the
    /// wall clock being judged.
    ///
    /// When no server answers, the reason from the first one asked is returned:
    /// refusing to invent a number is the whole point of this module.
    pub fn measure(
        &self,
        monotonic_ns: i64,
    ) -> std::result::Result<ClockSyncVerdict, &'static str> {
        let mut first_failure = None;
        let mut best: Option<ClockSyncVerdict> = None;
        for server in &self.policy.servers {
            match self.ask(server, monotonic_ns) {
                Ok(verdict) => {
                    if best
                        .as_ref()
                        .is_none_or(|held| verdict.rtt_ns < held.rtt_ns)
                    {
                        best = Some(verdict);
                    }
                }
                Err(reason) => {
                    first_failure.get_or_insert(reason);
                }
            }
        }
        best.ok_or(first_failure.unwrap_or(NO_SERVER_DECLARED))
    }

    fn ask(
        &self,
        server: &str,
        monotonic_ns: i64,
    ) -> std::result::Result<ClockSyncVerdict, &'static str> {
        let address = server
            .to_socket_addrs()
            .map_err(|_| SERVER_UNRESOLVED)?
            .next()
            .ok_or(SERVER_UNRESOLVED)?;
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
    pub fn spawn(probe: ClockSyncProbe, origin: std::time::Instant) -> Self {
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
