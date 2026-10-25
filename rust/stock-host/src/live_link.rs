//! The live link's per-boot peer proof (F25 LIVE-5 a).
//!
//! Under 정민님's same-principal release (2026-10-25, `safety::LiveSamePrincipal`) the live
//! execd's pipe DACL names one user (`stock_ipc::windows::PipeIdentities::for_same_principal`),
//! so the ACL and the client's token user — the checks the isolated release rests on — admit
//! every process of that user: in a reconnect window any of them could connect as "the runtime".
//! The link now admits the runtime stockctl started, and nothing else:
//!
//! * **A per-boot key, handed through stdin.** stockctl draws 32 random bytes when it boots
//!   with a spawned live execd ([`Key::fresh`]) and writes them, as one [`LinkLine`], on the
//!   stdin of the runtime and of the live execd it spawns — the anonymous pipe only it and that
//!   child hold. Never a command-line argument, an environment variable or a file; no message,
//!   fault or health row quotes it ([`Key`]'s `Debug` prints nothing). The child's stdin reader
//!   takes the line before any control request ([`Slot::take_line`]).
//! * **The runtime's identity.** With the key, stockctl hands the live execd the pid and the
//!   process start instant of the runtime it spawned ([`Peer`]) — again after every respawn of
//!   either (`supervisor::Supervisor::hand_live_link`). The live execd reads the connected
//!   client's pid from the OS (`GetNamedPipeClientProcessId`) and its start instant, and serves
//!   only that process ([`judge_peer`]): a pid reused by another process has another start.
//! * **A mutual challenge.** Before any frame, the live execd sends a challenge; the runtime
//!   answers with an HMAC-SHA256 of it under the key and its own challenge; the live execd
//!   answers that ([`challenge`] → [`response`] → [`confirm`]). A client without the key is
//!   refused, and a server without it — a process of the user squatting on the pipe's name — is
//!   refused by the runtime.
//!
//! A refusal is one of the codes below, logged as a JSON event with the client's pid (never a
//! byte of the exchange); the connection is dropped and the host never sees it connected.
//!
//! What this does not cover, said plainly: the key lives in the memory of stockctl, the runtime
//! and the live execd. A process of the same user **at the same integrity level** can read it
//! (`ReadProcessMemory`, `DuplicateHandle` of the stdin pipe). The proof bites because stockctl
//! runs elevated (a non-elevated `stockctl start` is refused at the seal check) and its children
//! inherit the high integrity level, whose process objects a medium-level process cannot open —
//! the condition the Windows gate verifies, not a fact this module proves.

use std::fmt;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The live execd has no key or no runtime identity from stockctl yet: nothing is served (the
/// runtime: nothing is opened).
pub const LIVE_PIPE_KEY_ABSENT: &str = "LIVE_PIPE_KEY_ABSENT";
/// The client's pid or start instant could not be read, or stockctl named no runtime yet.
pub const LIVE_PIPE_PEER_UNKNOWN: &str = "LIVE_PIPE_PEER_UNKNOWN";
/// The client is not the runtime stockctl started (another pid).
pub const LIVE_PIPE_PEER_NOT_RUNTIME: &str = "LIVE_PIPE_PEER_NOT_RUNTIME";
/// The client has the runtime's pid but another start instant (a reused pid).
pub const LIVE_PIPE_PEER_STALE: &str = "LIVE_PIPE_PEER_STALE";
/// The client did not answer the challenge under the key.
pub const LIVE_PIPE_PEER_UNPROVEN: &str = "LIVE_PIPE_PEER_UNPROVEN";
/// The server (the runtime's view) did not prove the key.
pub const LIVE_PIPE_SERVER_UNPROVEN: &str = "LIVE_PIPE_SERVER_UNPROVEN";
/// A stdin link line that does not parse, or names another key than the one this process holds.
pub const LIVE_LINK_LINE_REFUSED: &str = "LIVE_LINK_LINE_REFUSED";

/// The challenge's first bytes: the protocol and its version.
pub const MAGIC: &[u8; 16] = b"STOCK-LIVE-LINK1";
/// The challenge: [`MAGIC`] and the server's nonce.
pub const CHALLENGE_LEN: usize = 48;
/// The response: the client's nonce and its MAC.
pub const RESPONSE_LEN: usize = 64;
/// The confirmation: the server's MAC.
pub const CONFIRM_LEN: usize = 32;

/// The per-boot key. Its `Debug` prints nothing of it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key([u8; 32]);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    /// A fresh key ([`random_32`]).
    pub fn fresh() -> Key {
        Key(random_32())
    }

    /// The key of 64 lowercase hex digits, or `None`.
    pub fn from_hex(text: &str) -> Option<Key> {
        if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let bytes = hex::decode(text).ok()?;
        <[u8; 32]>::try_from(bytes.as_slice()).ok().map(Key)
    }

    /// The key as 64 lowercase hex digits — for the stdin line only.
    fn to_hex(self) -> String {
        hex::encode(self.0)
    }
}

/// 32 unpredictable bytes from the standard library alone (the recipe of the desk's anti-CSRF
/// token, `surface_http::command::fresh_token`): SHA-256 over four SipHash outputs whose keys
/// `RandomState` draws from the OS random source, a process-wide counter, the pid and the
/// instant.
pub fn random_32() -> [u8; 32] {
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static DRAWN: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let count = DRAWN.fetch_add(1, Ordering::Relaxed);
    let mut digest = Sha256::new();
    for salt in 0u64..4 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u64(count);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        digest.update(hasher.finish().to_le_bytes());
    }
    digest.update(count.to_le_bytes());
    digest.update(nanos.to_le_bytes());
    digest.finalize().into()
}

/// HMAC-SHA256 (RFC 2104) of `message` under `key`.
fn hmac(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut inner_pad = [0x36_u8; 64];
    let mut outer_pad = [0x5c_u8; 64];
    for (index, byte) in key.iter().enumerate() {
        inner_pad[index] ^= byte;
        outer_pad[index] ^= byte;
    }
    let inner = Sha256::new()
        .chain_update(inner_pad)
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(outer_pad)
        .chain_update(inner)
        .finalize()
        .into()
}

/// The MAC of one direction: `tag` (`C` the client's, `S` the server's), then `a`, then `b`.
fn mac(key: &Key, tag: u8, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let mut message = [0_u8; 1 + 16 + 64];
    message[0] = tag;
    message[1..17].copy_from_slice(MAGIC);
    message[17..49].copy_from_slice(a);
    message[49..81].copy_from_slice(b);
    hmac(&key.0, &message)
}

/// Equal without an early exit.
fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The server's challenge for its nonce `server`.
pub fn challenge(server: &[u8; 32]) -> [u8; CHALLENGE_LEN] {
    let mut bytes = [0_u8; CHALLENGE_LEN];
    bytes[..16].copy_from_slice(MAGIC);
    bytes[16..].copy_from_slice(server);
    bytes
}

/// The server's nonce of a challenge, or `None` for anything else.
pub fn parse_challenge(bytes: &[u8; CHALLENGE_LEN]) -> Option<[u8; 32]> {
    if !same_bytes(&bytes[..16], MAGIC) {
        return None;
    }
    <[u8; 32]>::try_from(&bytes[16..]).ok()
}

/// The client's response to the server's nonce `server`, with its own nonce `client`.
pub fn response(key: &Key, server: &[u8; 32], client: &[u8; 32]) -> [u8; RESPONSE_LEN] {
    let mut bytes = [0_u8; RESPONSE_LEN];
    bytes[..32].copy_from_slice(client);
    bytes[32..].copy_from_slice(&mac(key, b'C', server, client));
    bytes
}

/// The client's nonce when `bytes` answers the server's nonce `server` under `key`.
pub fn verify_response(
    key: &Key,
    server: &[u8; 32],
    bytes: &[u8; RESPONSE_LEN],
) -> Option<[u8; 32]> {
    let client = <[u8; 32]>::try_from(&bytes[..32]).ok()?;
    same_bytes(&bytes[32..], &mac(key, b'C', server, &client)).then_some(client)
}

/// The server's confirmation of the client's nonce.
pub fn confirm(key: &Key, server: &[u8; 32], client: &[u8; 32]) -> [u8; CONFIRM_LEN] {
    mac(key, b'S', client, server)
}

/// Whether `bytes` is the server's confirmation under `key`.
pub fn verify_confirm(
    key: &Key,
    server: &[u8; 32],
    client: &[u8; 32],
    bytes: &[u8; CONFIRM_LEN],
) -> bool {
    same_bytes(bytes, &confirm(key, server, client))
}

/// The runtime process stockctl started: its pid and its start instant (Unix ns, the OS's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// The pid.
    pub pid: u32,
    /// Its start instant.
    pub start_time_ns: i64,
}

/// Whether the connected client — `observed_pid`, started at `observed_start` (`None`: not
/// read) — is `expected`, the runtime stockctl named; `Err` = the code it is refused under.
///
/// # Errors
///
/// [`LIVE_PIPE_PEER_UNKNOWN`] (nothing named, or the start not read),
/// [`LIVE_PIPE_PEER_NOT_RUNTIME`], [`LIVE_PIPE_PEER_STALE`].
pub fn judge_peer(
    expected: Option<Peer>,
    observed_pid: u32,
    observed_start: Option<i64>,
) -> Result<(), &'static str> {
    let Some(expected) = expected else {
        return Err(LIVE_PIPE_PEER_UNKNOWN);
    };
    if observed_pid != expected.pid {
        return Err(LIVE_PIPE_PEER_NOT_RUNTIME);
    }
    match observed_start {
        None => Err(LIVE_PIPE_PEER_UNKNOWN),
        Some(start) if start != expected.start_time_ns => Err(LIVE_PIPE_PEER_STALE),
        Some(_) => Ok(()),
    }
}

/// The stdin line stockctl hands a child: the key and, to the live execd, the runtime.
#[derive(Serialize, Deserialize)]
#[serde(
    tag = "request",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum LinkLine {
    LiveLink {
        key: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<Peer>,
    },
}

/// The request word of [`LinkLine`].
const LINK_REQUEST: &str = "LIVE_LINK";

/// The line (with its newline) that hands `key` — and `runtime` to the live execd.
pub fn line(key: &Key, runtime: Option<Peer>) -> String {
    let line = LinkLine::LiveLink {
        key: key.to_hex(),
        runtime,
    };
    // A two-field struct of strings and integers always serializes.
    let mut text = serde_json::to_string(&line).unwrap_or_default();
    text.push('\n');
    text
}

/// What a process holds of the link: the key (set once) and the runtime stockctl named last.
#[derive(Debug, Default)]
pub struct Slot {
    key: OnceLock<Key>,
    runtime: Mutex<Option<Peer>>,
}

/// This process's slot.
pub fn slot() -> &'static Slot {
    static SLOT: OnceLock<Slot> = OnceLock::new();
    SLOT.get_or_init(Slot::default)
}

impl Slot {
    /// The key, once stockctl handed it.
    pub fn key(&self) -> Option<Key> {
        self.key.get().copied()
    }

    /// The runtime stockctl named last.
    pub fn runtime(&self) -> Option<Peer> {
        self.runtime.lock().ok().and_then(|held| *held)
    }

    /// Takes `bytes` (one stdin line) when it is a link line: `Ok(true)` taken, `Ok(false)` not
    /// a link line (a control request — the caller parses it), `Err` a link line refused
    /// ([`LIVE_LINK_LINE_REFUSED`]: it does not parse, or names another key than the one held —
    /// the key is set once per process; the runtime may be named again). Never echoes the line.
    ///
    /// # Errors
    ///
    /// [`LIVE_LINK_LINE_REFUSED`].
    pub fn take_line(&self, bytes: &[u8]) -> Result<bool, &'static str> {
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
            return Ok(false);
        };
        if value.get("request").and_then(serde_json::Value::as_str) != Some(LINK_REQUEST) {
            return Ok(false);
        }
        let Ok(LinkLine::LiveLink { key, runtime }) = serde_json::from_value::<LinkLine>(value)
        else {
            return Err(LIVE_LINK_LINE_REFUSED);
        };
        let key = Key::from_hex(&key).ok_or(LIVE_LINK_LINE_REFUSED)?;
        if *self.key.get_or_init(|| key) != key {
            return Err(LIVE_LINK_LINE_REFUSED);
        }
        if let Some(runtime) = runtime
            && let Ok(mut held) = self.runtime.lock()
        {
            *held = Some(runtime);
        }
        Ok(true)
    }
}

/// What stockctl handed last: the runtime the runtime's own line was written to, and the live
/// execd (its pid) with the runtime it was told of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Handed {
    /// The runtime that holds the key.
    pub runtime: Option<Peer>,
    /// The live execd's pid and the runtime it was named.
    pub live: Option<(u32, Peer)>,
}

/// Which children are owed a line now: `(runtime, live execd)`. The runtime (up, `runtime`) is
/// owed the key once per process; the live execd (up, `live_pid`) is owed the key and the
/// runtime once per pair of its process and the runtime's — so a respawn of either is handed
/// again, and nothing is written twice.
pub fn due(runtime: Option<Peer>, live_pid: Option<u32>, handed: &Handed) -> (bool, bool) {
    let to_runtime = runtime.is_some() && handed.runtime != runtime;
    let to_live = match (runtime, live_pid) {
        (Some(runtime), Some(pid)) => handed.live != Some((pid, runtime)),
        _ => false,
    };
    (to_runtime, to_live)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNTIME: Peer = Peer {
        pid: 4242,
        start_time_ns: 1_790_000_000_000_000_000,
    };

    #[test]
    fn hmac_matches_rfc_4231_style_vectors_for_a_32_byte_key() {
        // Independent check: HMAC-SHA256(key = 0x0b * 32, "Hi There") — computed with Python's
        // hmac module (hmac.new(b'\x0b' * 32, b'Hi There', 'sha256').hexdigest()).
        let key = [0x0b_u8; 32];
        assert_eq!(
            hex::encode(hmac(&key, b"Hi There")),
            "198a607eb44bfbc69903a0f1cf2bbdc5ba0aa3f3d9ae3c1c7a3b1696a0b68cf7"
        );
    }

    #[test]
    fn the_exchange_proves_both_ends_under_one_key_only() {
        let key = Key::fresh();
        let (server, client) = (random_32(), random_32());
        assert_ne!(server, client, "two draws differ");
        let sent = challenge(&server);
        assert_eq!(parse_challenge(&sent), Some(server));
        let answer = response(&key, &server, &client);
        assert_eq!(verify_response(&key, &server, &answer), Some(client));
        let confirmed = confirm(&key, &server, &client);
        assert!(verify_confirm(&key, &server, &client, &confirmed));
        // Another key: neither end passes.
        let other = Key::fresh();
        assert_eq!(verify_response(&other, &server, &answer), None);
        assert!(!verify_confirm(&other, &server, &client, &confirmed));
        // Another challenge, or the client's MAC replayed as the server's: refused.
        assert_eq!(verify_response(&key, &random_32(), &answer), None);
        let mut replayed = [0_u8; CONFIRM_LEN];
        replayed.copy_from_slice(&answer[32..]);
        assert!(!verify_confirm(&key, &server, &client, &replayed));
        // A tampered byte, or a challenge without the magic.
        let mut tampered = answer;
        tampered[40] ^= 1;
        assert_eq!(verify_response(&key, &server, &tampered), None);
        let mut garbage = sent;
        garbage[0] ^= 1;
        assert_eq!(parse_challenge(&garbage), None);
    }

    #[test]
    fn only_the_runtime_stockctl_named_is_served() {
        let started = Some(RUNTIME.start_time_ns);
        assert_eq!(judge_peer(Some(RUNTIME), RUNTIME.pid, started), Ok(()));
        assert_eq!(
            judge_peer(None, RUNTIME.pid, started),
            Err(LIVE_PIPE_PEER_UNKNOWN)
        );
        assert_eq!(
            judge_peer(Some(RUNTIME), RUNTIME.pid + 1, started),
            Err(LIVE_PIPE_PEER_NOT_RUNTIME)
        );
        assert_eq!(
            judge_peer(Some(RUNTIME), RUNTIME.pid, Some(RUNTIME.start_time_ns + 1)),
            Err(LIVE_PIPE_PEER_STALE)
        );
        assert_eq!(
            judge_peer(Some(RUNTIME), RUNTIME.pid, None),
            Err(LIVE_PIPE_PEER_UNKNOWN)
        );
    }

    #[test]
    fn the_stdin_line_hands_the_key_once_and_the_runtime_again() {
        let slot = Slot::default();
        let key = Key::fresh();
        assert_eq!(slot.key(), None);
        // A control request is not a link line.
        assert_eq!(slot.take_line(br#"{"request":"HEALTH"}"#), Ok(false));
        assert_eq!(slot.take_line(b"not json"), Ok(false));
        // The runtime's line: the key alone.
        assert_eq!(slot.take_line(line(&key, None).as_bytes()), Ok(true));
        assert_eq!(slot.key(), Some(key));
        assert_eq!(slot.runtime(), None);
        // The live execd's line: the key and the runtime; a respawned runtime named again.
        assert_eq!(
            slot.take_line(line(&key, Some(RUNTIME)).as_bytes()),
            Ok(true)
        );
        assert_eq!(slot.runtime(), Some(RUNTIME));
        let respawned = Peer {
            pid: 7,
            start_time_ns: 9,
        };
        assert_eq!(
            slot.take_line(line(&key, Some(respawned)).as_bytes()),
            Ok(true)
        );
        assert_eq!(slot.runtime(), Some(respawned));
        // Another key is refused and changes nothing; so is a malformed link line.
        assert_eq!(
            slot.take_line(line(&Key::fresh(), Some(RUNTIME)).as_bytes()),
            Err(LIVE_LINK_LINE_REFUSED)
        );
        assert_eq!(slot.key(), Some(key));
        assert_eq!(slot.runtime(), Some(respawned));
        assert_eq!(
            slot.take_line(br#"{"request":"LIVE_LINK","key":"zz"}"#),
            Err(LIVE_LINK_LINE_REFUSED)
        );
        assert_eq!(
            slot.take_line(br#"{"request":"LIVE_LINK","key":"00","extra":1}"#),
            Err(LIVE_LINK_LINE_REFUSED)
        );
        // Nothing prints the key.
        assert_eq!(format!("{key:?}"), "Key(..)");
        assert!(!format!("{slot:?}").contains(&key.to_hex()));
    }

    #[test]
    fn each_child_is_handed_once_per_process_and_again_after_a_respawn() {
        let mut handed = Handed::default();
        // Nothing up: nothing owed. The runtime alone: its key.
        assert_eq!(due(None, None, &handed), (false, false));
        assert_eq!(due(Some(RUNTIME), None, &handed), (true, false));
        handed.runtime = Some(RUNTIME);
        assert_eq!(due(Some(RUNTIME), None, &handed), (false, false));
        // The live execd up: the key and the runtime.
        assert_eq!(due(Some(RUNTIME), Some(11), &handed), (false, true));
        handed.live = Some((11, RUNTIME));
        assert_eq!(due(Some(RUNTIME), Some(11), &handed), (false, false));
        // The live execd respawned: again; the runtime respawned: both again.
        assert_eq!(due(Some(RUNTIME), Some(12), &handed), (false, true));
        let respawned = Peer {
            pid: 99,
            start_time_ns: 1,
        };
        assert_eq!(due(Some(respawned), Some(11), &handed), (true, true));
        // The runtime down: the live execd keeps what it holds.
        assert_eq!(due(None, Some(11), &handed), (false, false));
    }
}
