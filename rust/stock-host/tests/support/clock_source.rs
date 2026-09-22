//! A loopback SNTP server for the clock-health goldens.
//!
//! A test may never reach a real time server: the answer would depend on this
//! machine's network and on the internet, and the goldens would stop being
//! goldens. So the external time source is a UDP socket on `127.0.0.1` that
//! this process owns, and it claims whatever offset the test asks it to.
//!
//! The packet encoding here is written independently of
//! `stock_host::clock_sync` on purpose: a server that reused the client's own
//! conversion functions could agree with them while both are wrong.
// Each test binary that includes this module uses part of it.
#![allow(dead_code)]

use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// What the responder's clock reads relative to this machine's own wall clock,
/// so a golden asks for exactly the skew it wants the host to measure.
#[derive(Clone, Copy, Debug)]
pub struct Answer {
    pub offset_ns: i64,
}

impl Answer {
    /// A server that agrees with this machine.
    pub const SYNCHRONIZED: Self = Self::skewed_by(0);

    pub const fn skewed_by(offset_ns: i64) -> Self {
        Self { offset_ns }
    }
}

/// A running loopback time server. Dropping it stops the thread.
pub struct TimeSource {
    address: String,
    stop: Arc<AtomicBool>,
}

impl TimeSource {
    pub fn start(answer: Answer) -> Self {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).expect("loopback UDP");
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .expect("read deadline");
        let address = socket.local_addr().expect("bound address").to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut request = [0_u8; 64];
            while !stopped.load(Ordering::Relaxed) {
                let Ok((read, peer)) = socket.recv_from(&mut request) else {
                    continue;
                };
                if read < 48 {
                    continue;
                }
                let _ = socket.send_to(&build(&request[..48], answer), peer);
            }
        });
        Self { address, stop }
    }

    /// `host:port` as a deployment manifest would declare it.
    pub fn address(&self) -> &str {
        &self.address
    }
}

impl Drop for TimeSource {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A stratum-2 server reply: LI = 0, VN = 4, Mode = 4, the client's originate
/// timestamp echoed and the receive/transmit pair taken at answer time.
fn build(request: &[u8], answer: Answer) -> [u8; 48] {
    let now = ntp_now(answer.offset_ns);
    let mut reply = [0_u8; 48];
    reply[0] = 0b00_100_100;
    reply[1] = 2;
    reply[24..32].copy_from_slice(&request[40..48]);
    reply[32..40].copy_from_slice(&now.to_be_bytes());
    reply[40..48].copy_from_slice(&now.to_be_bytes());
    reply
}

/// This machine's wall clock plus `offset_ns`, as an NTP 64-bit timestamp.
fn ntp_now(offset_ns: i64) -> u64 {
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the Unix epoch");
    let total =
        i128::try_from(unix.as_nanos()).expect("representable instant") + i128::from(offset_ns);
    ntp(i64::try_from(total).expect("representable instant"))
}

/// A unix instant as an NTP 64-bit timestamp: 32 bits of seconds since 1900 and
/// a 32-bit binary fraction.
pub fn ntp(unix_ns: i64) -> u64 {
    let seconds = u64::try_from(unix_ns / 1_000_000_000).expect("in the NTP era") + 2_208_988_800;
    let nanos = u64::try_from(unix_ns % 1_000_000_000).expect("sub-second remainder");
    (seconds << 32) | ((nanos << 32) / 1_000_000_000)
}
