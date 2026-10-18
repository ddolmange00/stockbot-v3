//! Where a live venue's preflight reads an account's ON (check 5,
//! `stock_execution::preflight` `MODE_APPROVAL`; `plan/impl/STAGE-BOUNDARIES.md`
//! §9-2).
//!
//! ON is a durable, per-account approval event: an operator's `LIVE_ENABLE{account}`
//! that the runtime accepted, appended to `human.sqlite`'s
//! `live_account_approvals` (`stock-domain/migrations/human_live.sql`, generation 4)
//! by that file's single writer in the transaction that records the command's
//! `APPLIED` receipt; OFF is a later `LIVE_DISABLE{account}` row, or no row at all.
//! It survives every restart until an OFF row follows it. Execd reads the rows
//! through, read only, the way it reads the kill switch (`kill_source.rs`) — never
//! a copy that could lag them — and turns them into the
//! [`stock_execution::ApprovalEvidence`] check 5 judges ([`LiveApprovalRead::evidence`]):
//!
//! | piece | stated from |
//! |---|---|
//! | `enable_trading` | the account is a declared `[[live]]` account of an execd built with the live order sender (the venue's own `declared`) |
//! | `confirm_live` | this ledger reads ON for the account, on the account's venue, for the `[[live]]` declaration this execd runs (`declaration_sha256`; another reads OFF, `LIVE_APPROVAL_DECLARATION_CHANGED`), under the credential that ON was first used with ([`CredentialBoundApproval`]; another reads OFF, `LIVE_CREDENTIAL_CHANGED`, re-audit 6c; one with no binding left, given before this execd opened the credential, reads OFF, `LIVE_CREDENTIAL_BINDING_LOST`, safety audit 3 LOW-2) |
//! | `approved_by` | the ON row's actor |
//! | account scope | the account the read was for — evidence never covers another |
//!
//! # An approval that does not read is not ON
//!
//! A read that cannot be made — the file does not open, a lock outlasts the busy
//! wait, the file's generation has no ledger, a row contradicts its command or its
//! venue — is [`LiveApprovalRead::Unreadable`], with why. Fail-closed for new
//! risk: `confirm_live` is false, so check 5 refuses every order that adds risk.
//! It never holds a protective sell of a lot the account already holds: check 5
//! lets an order that adds no risk pass on a declared account whose book holds a
//! live-filled lot of the pair (`ApprovalEvidence::with_live_holding`, read by
//! execd from its own `orders`, never from this ledger) — `AGENTS.md` §2.
//!
//! No broker account number, Toss `accountSeq` or credential is read or written
//! here: the ledger names the internal account label of the `[[live]]` entry.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use stock_execution::{ApprovalEvidence, BrokerVenue};

/// The fault code an approval ledger that does not read is stated under.
pub const LIVE_APPROVAL_UNREADABLE: &str = "LIVE_APPROVAL_UNREADABLE";

/// The file the ledger lives in, under the state directory.
pub const HUMAN_DB: &str = "human.sqlite";

/// The `human.sqlite` generation that holds the ledger.
pub const LEDGER_GENERATION: i64 = 4;

/// What a read of an account's ON found (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LiveApprovalRead {
    /// The account's latest row is an accepted `LIVE_ENABLE`: ON.
    On {
        /// The `LIVE_ENABLE` command.
        command_id: String,
        /// Who issued it.
        actor: String,
        /// When ON took effect.
        approved_at_ns: i64,
    },
    /// The account's latest row is an accepted `LIVE_DISABLE`, or it has none:
    /// OFF — or an accepted `LIVE_ENABLE` given for another declaration than
    /// the one this execd runs (`code` [`crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED`],
    /// `command_id` that ON's).
    Off {
        /// The `LIVE_DISABLE` command, when there was one (the stale ON's when
        /// `code` says so).
        command_id: Option<String>,
        /// When OFF took effect, when a command turned it off.
        revoked_at_ns: Option<i64>,
        /// Why an ON row reads OFF; `None` for an OFF row or none.
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<&'static str>,
    },
    /// The read could not be made, with why: not ON (module doc).
    Unreadable {
        /// Why.
        reason: String,
    },
}

impl LiveApprovalRead {
    /// `ON`, `OFF` or `UNREADABLE` — what a status line states.
    pub const fn code(&self) -> &'static str {
        match self {
            LiveApprovalRead::On { .. } => "ON",
            LiveApprovalRead::Off { .. } => "OFF",
            LiveApprovalRead::Unreadable { .. } => "UNREADABLE",
        }
    }

    /// Why the read is not ON when a code says so: an ON row given for
    /// another declaration (`Off.code`,
    /// `LIVE_APPROVAL_DECLARATION_CHANGED`), or [`LIVE_APPROVAL_UNREADABLE`];
    /// `None` when ON, and for a plain OFF (a `LIVE_DISABLE`, or no row).
    pub const fn reason_code(&self) -> Option<&'static str> {
        match self {
            LiveApprovalRead::On { .. } => None,
            LiveApprovalRead::Off { code, .. } => *code,
            LiveApprovalRead::Unreadable { .. } => Some(LIVE_APPROVAL_UNREADABLE),
        }
    }

    /// Whether the account is ON.
    pub const fn is_on(&self) -> bool {
        matches!(self, LiveApprovalRead::On { .. })
    }

    /// The check-5 evidence for `account_id` (module doc table): `declared` is
    /// the venue's `enable_trading` — the account is a declared live account of
    /// an execd that holds the live order sender. Only ON states
    /// `confirm_live`; OFF and an unreadable ledger state the declaration alone,
    /// on which an order adding no risk of a held live lot may still pass.
    pub fn evidence(&self, account_id: &str, declared: bool) -> ApprovalEvidence {
        match self {
            LiveApprovalRead::On { actor, .. } => {
                ApprovalEvidence::new(declared, true, Some(actor.as_str())).for_account(account_id)
            }
            LiveApprovalRead::Off { .. } | LiveApprovalRead::Unreadable { .. } => {
                ApprovalEvidence::new(declared, false, None).for_account(account_id)
            }
        }
    }
}

/// An account's ON as a live venue's preflight reads it.
pub trait LiveApprovalSource: Send + Sync {
    /// `account_id`'s ON on `venue` now.
    fn approval(&self, account_id: &str, venue: BrokerVenue) -> LiveApprovalRead;

    /// Why the last read could not be made, while the source does not read
    /// (the venue's `LIVE_APPROVAL_UNREADABLE` fault); `None` once a read
    /// answered again.
    fn unreadable(&self) -> Option<String> {
        None
    }
}

/// No source: every account OFF — a venue no deployment wired (a test harness).
/// Execd's live composition reads the ledger ([`HumanApprovalReader`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoLiveApproval;

impl LiveApprovalSource for NoLiveApproval {
    fn approval(&self, _account_id: &str, _venue: BrokerVenue) -> LiveApprovalRead {
        LiveApprovalRead::Off {
            command_id: None,
            revoked_at_ns: None,
            code: None,
        }
    }
}

/// `human.sqlite`'s `live_account_approvals`, read only (module doc). A file
/// that does not exist holds no approval: OFF. The connection is opened at the
/// first read and again after a read that could not be made sense of — a file
/// migrated under the reader is not read through an old handle. An ON is ON
/// only for the declaration it was given for
/// ([`HumanApprovalReader::with_declarations`]).
#[derive(Debug)]
pub struct HumanApprovalReader {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
    /// Why the last read failed; cleared by a read that answers.
    failed: Mutex<Option<String>>,
    /// Each live account's declaration digest as this execd runs it.
    declarations: std::collections::BTreeMap<String, String>,
}

/// One ledger row with its command's projection: `event, command_id, actor,
/// approved_at_ns, revoked_at_ns, venue, command state, command kind,
/// declaration_sha256`.
type ApprovalRow = (
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl HumanApprovalReader {
    /// A reader of the ledger at `path`; nothing is opened yet.
    pub fn new(path: impl Into<PathBuf>) -> HumanApprovalReader {
        HumanApprovalReader {
            path: path.into(),
            conn: Mutex::new(None),
            failed: Mutex::new(None),
            declarations: std::collections::BTreeMap::new(),
        }
    }

    /// The reader with each live account's declaration digest
    /// (`LiveVenueDecl::declaration_sha256`) as this execd runs it: an ON row
    /// is ON only when it names its account's — another, or an account with
    /// none here, reads OFF ([`crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED`]).
    #[must_use]
    pub fn with_declarations(
        mut self,
        declarations: impl IntoIterator<Item = (String, String)>,
    ) -> HumanApprovalReader {
        self.declarations = declarations.into_iter().collect();
        self
    }

    /// A reader of `state_dir`'s `human.sqlite`.
    pub fn in_state_dir(state_dir: &Path) -> HumanApprovalReader {
        HumanApprovalReader::new(state_dir.join(HUMAN_DB))
    }

    fn open(path: &Path) -> Result<Connection, String> {
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|error| format!("{} does not open: {error}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .map_err(|error| error.to_string())?;
        conn.pragma_update(None, "query_only", true)
            .map_err(|error| error.to_string())?;
        let generation: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| error.to_string())?;
        if generation < LEDGER_GENERATION {
            return Err(format!(
                "{} is generation {generation}: it has no live approval ledger (generation \
                 {LEDGER_GENERATION})",
                path.display()
            ));
        }
        Ok(conn)
    }

    fn read(&self, account_id: &str, venue: BrokerVenue) -> LiveApprovalRead {
        let unreadable = |reason: String| LiveApprovalRead::Unreadable { reason };
        if !self.path.is_file() {
            // No ledger: nobody ever turned anything on.
            return LiveApprovalRead::Off {
                command_id: None,
                revoked_at_ns: None,
                code: None,
            };
        }
        let Ok(mut held) = self.conn.lock() else {
            return unreadable("the reader's lock is poisoned".to_owned());
        };
        if held.is_none() {
            match HumanApprovalReader::open(&self.path) {
                Ok(conn) => *held = Some(conn),
                Err(why) => return unreadable(why),
            }
        }
        let Some(conn) = held.as_ref() else {
            return unreadable(format!("{} does not open", self.path.display()));
        };
        let row: Result<Option<ApprovalRow>, rusqlite::Error> = conn
            .query_row(
                "SELECT a.event, a.command_id, a.actor, a.approved_at_ns, a.revoked_at_ns, \
                        a.venue, c.state, c.kind, a.declaration_sha256 \
                   FROM live_account_approvals a \
                   LEFT JOIN human_commands c ON c.command_id = a.command_id \
                  WHERE a.account_id = ?1 \
                  ORDER BY a.sequence DESC LIMIT 1",
                [account_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .optional();
        let row = match row {
            Ok(row) => row,
            Err(error) => {
                *held = None;
                return unreadable(format!(
                    "the live approval of {account_id} in {} could not be read: {error}",
                    self.path.display()
                ));
            }
        };
        let Some((event, command_id, actor, approved, revoked, on_venue, state, kind, declared)) =
            row
        else {
            return LiveApprovalRead::Off {
                command_id: None,
                revoked_at_ns: None,
                code: None,
            };
        };
        // The row must be the effect of an accepted command of its own kind,
        // on the account's own venue: anything else is not evidence of ON.
        if on_venue != venue.code()
            || state.as_deref() != Some("APPLIED")
            || kind.as_deref() != Some(event.as_str())
        {
            return unreadable(format!(
                "the latest live approval row of {account_id} contradicts its command or venue \
                 (event {event}, venue {on_venue}, command {command_id} state {} kind {})",
                state.as_deref().unwrap_or("<none>"),
                kind.as_deref().unwrap_or("<none>")
            ));
        }
        match (event.as_str(), approved, revoked) {
            // ON for the declaration it was given for only (safety audit MED).
            ("LIVE_ENABLE", Some(at), None)
                if at > 0
                    && !actor.trim().is_empty()
                    && (declared.is_none()
                        || declared.as_deref()
                            != self.declarations.get(account_id).map(String::as_str)) =>
            {
                LiveApprovalRead::Off {
                    command_id: Some(command_id),
                    revoked_at_ns: None,
                    code: Some(crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED),
                }
            }
            ("LIVE_ENABLE", Some(at), None) if at > 0 && !actor.trim().is_empty() => {
                LiveApprovalRead::On {
                    command_id,
                    actor,
                    approved_at_ns: at,
                }
            }
            ("LIVE_DISABLE", None, Some(at)) if at > 0 => LiveApprovalRead::Off {
                command_id: Some(command_id),
                revoked_at_ns: Some(at),
                code: None,
            },
            _ => unreadable(format!(
                "the latest live approval row of {account_id} ({event}, command {command_id}) \
                 states no instant of its own kind"
            )),
        }
    }

    fn noted(&self, read: LiveApprovalRead) -> LiveApprovalRead {
        if let Ok(mut failed) = self.failed.lock() {
            *failed = match &read {
                LiveApprovalRead::Unreadable { reason } => Some(reason.clone()),
                LiveApprovalRead::On { .. } | LiveApprovalRead::Off { .. } => None,
            };
        }
        read
    }
}

impl LiveApprovalSource for HumanApprovalReader {
    fn approval(&self, account_id: &str, venue: BrokerVenue) -> LiveApprovalRead {
        self.noted(self.read(account_id, venue))
    }

    fn unreadable(&self) -> Option<String> {
        self.failed.lock().ok().and_then(|failed| failed.clone())
    }
}

/// The file under the live execd's own state directory that binds each
/// account's ON to the credential it was first used under (re-audit 6c,
/// [`CredentialBoundApproval`]).
pub const CREDENTIAL_BINDINGS_FILE: &str = "live_credential_bindings.json";
/// [`CREDENTIAL_BINDINGS_FILE`]'s schema.
pub const CREDENTIAL_BINDINGS_SCHEMA: &str = "live_credential_bindings.v1";

/// One binding: the ON of `command_id` for `account_id` was first used under
/// the credential whose client-id fingerprint is `client_fingerprint` (the
/// non-secret `fp16` its token cache file is named by).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialBinding {
    /// The account.
    pub account_id: String,
    /// The `LIVE_ENABLE` command the ON rests on.
    pub command_id: String,
    /// The credential's client-id fingerprint.
    pub client_fingerprint: String,
    /// When the binding was recorded, Unix ns.
    pub bound_at_ns: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BindingsDocument {
    schema: String,
    bindings: Vec<CredentialBinding>,
}

/// (account, command) → (fingerprint, when bound).
type Bindings = std::collections::BTreeMap<(String, String), (String, i64)>;

/// The bindings at `path`: none when the file does not exist.
fn read_bindings(path: &Path) -> Result<Bindings, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Bindings::new()),
        Err(error) => return Err(format!("{} does not read: {error}", path.display())),
    };
    let document: BindingsDocument = serde_json::from_slice(&bytes)
        .map_err(|error| format!("{} does not parse: {error}", path.display()))?;
    if document.schema != CREDENTIAL_BINDINGS_SCHEMA {
        return Err(format!(
            "{} is not {CREDENTIAL_BINDINGS_SCHEMA}",
            path.display()
        ));
    }
    let mut bindings = Bindings::new();
    for binding in document.bindings {
        let key = (binding.account_id, binding.command_id);
        let value = (binding.client_fingerprint, binding.bound_at_ns);
        if bindings
            .insert(key, value.clone())
            .is_some_and(|held| held.0 != value.0)
        {
            return Err(format!(
                "{} binds one ON to two credentials",
                path.display()
            ));
        }
    }
    Ok(bindings)
}

/// Writes `bindings` to `path` whole: a staging file synced, then renamed over.
fn write_bindings(path: &Path, bindings: &Bindings) -> std::io::Result<()> {
    use std::io::Write;
    let document = BindingsDocument {
        schema: CREDENTIAL_BINDINGS_SCHEMA.to_string(),
        bindings: bindings
            .iter()
            .map(
                |((account_id, command_id), (fingerprint, at))| CredentialBinding {
                    account_id: account_id.clone(),
                    command_id: command_id.clone(),
                    client_fingerprint: fingerprint.clone(),
                    bound_at_ns: *at,
                },
            )
            .collect(),
    };
    let bytes = serde_json::to_vec_pretty(&document).map_err(std::io::Error::other)?;
    let staging = path.with_extension(format!("json.tmp-{}", std::process::id()));
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    let mut last = None;
    for attempt in 0..3_u64 {
        match std::fs::rename(&staging, path) {
            Ok(()) => return Ok(()),
            Err(error) => {
                last = Some(error);
                std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
            }
        }
    }
    let _ = std::fs::remove_file(&staging);
    Err(last.unwrap_or_else(|| std::io::Error::other("rename failed")))
}

/// An account's ON bound to the credential it was first used under
/// (re-audit 6c): the `[[live]]` declaration digest names the env file's path,
/// never its content, so a credential swapped into the same file kept the ON.
/// The first time the venue reads an ON under a `LIVE_ENABLE` command, this
/// source records (account, command → the credential's client-id fingerprint)
/// in the live execd's own state directory ([`CREDENTIAL_BINDINGS_FILE`]);
/// a later read of that ON under another credential reads OFF with
/// [`crate::live_config::LIVE_CREDENTIAL_CHANGED`] until the owner turns the
/// account OFF and ON again (a new command, bound afresh). Nothing secret is
/// recorded, and the runtime's digest still never needs the Toss env file.
/// A binding that cannot be read or recorded reads `UNREADABLE`: not ON.
///
/// # A binding that is gone is not a new ON (safety audit 3 LOW-2)
///
/// The bindings file is no live input (the runtime's principal may write
/// the directory), so its absence — or an ON missing from it — cannot mean
/// "never used": a credential swapped in after the file was lost would
/// otherwise be bound silently. The rule: an ON with no binding is bound only
/// when it was given (`approved_at_ns`) at or after the instant this source
/// was opened — the live execd's open of the account's credential
/// ([`CredentialBoundApproval::new`]). A credential changes only across a
/// restart (the broker I/O reads the env file once, at its start), so an ON
/// given after this process opened its credential cannot have been used
/// under another one; an ON given before it may have been, and with no
/// binding left to say under which, it reads OFF with
/// [`crate::live_config::LIVE_CREDENTIAL_BINDING_LOST`] — whether the file is
/// gone, restored from before the ON, or holds no entry for it — until the
/// owner turns the account OFF and ON again (a new command, given while this
/// execd runs, bound afresh). The bindings themselves are the record of the
/// ONs this execd has seen (every one is bound at its first read), so no
/// separate list is kept: it would be lost with the file it lives in, which
/// is the very case the instant rule covers. The one cost: an ON given in
/// the moments the live execd was down (the runtime refuses an ON while its
/// status file is stale) reads LOST once and needs one OFF and ON.
pub struct CredentialBoundApproval {
    inner: std::sync::Arc<dyn LiveApprovalSource>,
    path: PathBuf,
    fingerprint: String,
    /// When this source was opened, Unix ns (LOW-2, above).
    opened_at_ns: i64,
    /// The bindings as last read or written; `Err` while the file does not read.
    bound: Mutex<Result<Bindings, String>>,
}

impl std::fmt::Debug for CredentialBoundApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialBoundApproval")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl CredentialBoundApproval {
    /// `inner`'s ON bound to the credential of client-id fingerprint
    /// `fingerprint`, its bindings in `state_dir` (the live execd's own),
    /// opened now — right after the live execd opened the credential (the
    /// `live_config` opener): an ON given before now that has no binding
    /// reads [`crate::live_config::LIVE_CREDENTIAL_BINDING_LOST`] (LOW-2).
    pub fn new(
        inner: std::sync::Arc<dyn LiveApprovalSource>,
        state_dir: &Path,
        fingerprint: impl Into<String>,
    ) -> CredentialBoundApproval {
        let path = state_dir.join(CREDENTIAL_BINDINGS_FILE);
        let bound = read_bindings(&path);
        CredentialBoundApproval {
            inner,
            path,
            fingerprint: fingerprint.into(),
            opened_at_ns: wall_ns(),
            bound: Mutex::new(bound),
        }
    }

    /// The source as opened at `opened_at_ns` (Unix ns) instead of now.
    #[must_use]
    pub fn opened_at(mut self, opened_at_ns: i64) -> CredentialBoundApproval {
        self.opened_at_ns = opened_at_ns;
        self
    }

    /// What an ON of `command_id` reads under this credential, given
    /// `bindings` (the read `on` itself when bound to it).
    fn judged(
        &self,
        on: LiveApprovalRead,
        bindings: &Bindings,
        key: &(String, String),
    ) -> LiveApprovalRead {
        match bindings.get(key) {
            Some((fingerprint, _)) if *fingerprint == self.fingerprint => on,
            Some(_) => LiveApprovalRead::Off {
                command_id: Some(key.1.clone()),
                revoked_at_ns: None,
                code: Some(crate::live_config::LIVE_CREDENTIAL_CHANGED),
            },
            None => on,
        }
    }
}

impl LiveApprovalSource for CredentialBoundApproval {
    fn approval(&self, account_id: &str, venue: BrokerVenue) -> LiveApprovalRead {
        let read = self.inner.approval(account_id, venue);
        let LiveApprovalRead::On {
            command_id,
            approved_at_ns,
            ..
        } = &read
        else {
            return read;
        };
        let approved_at_ns = *approved_at_ns;
        let key = (account_id.to_string(), command_id.clone());
        let Ok(mut held) = self.bound.lock() else {
            return LiveApprovalRead::Unreadable {
                reason: "the credential binding's lock is poisoned".to_string(),
            };
        };
        if let Ok(bindings) = held.as_ref()
            && bindings.contains_key(&key)
        {
            return self.judged(read, bindings, &key);
        }
        // Not bound yet as far as this process knows: the file first (another
        // account's venue, or a binding that did not read before), then bound
        // here — before the ON is ever used under this credential.
        let mut bindings = match read_bindings(&self.path) {
            Ok(bindings) => bindings,
            Err(why) => {
                *held = Err(why.clone());
                return LiveApprovalRead::Unreadable {
                    reason: format!("the credential binding of the ON does not read: {why}"),
                };
            }
        };
        if bindings.contains_key(&key) {
            let judged = self.judged(read, &bindings, &key);
            *held = Ok(bindings);
            return judged;
        }
        // LOW-2: no binding of an ON given before this source opened is a
        // binding gone, never a new ON: not bound, OFF until the owner turns
        // the account OFF and ON again.
        if approved_at_ns < self.opened_at_ns {
            *held = Ok(bindings);
            return LiveApprovalRead::Off {
                command_id: Some(key.1),
                revoked_at_ns: None,
                code: Some(crate::live_config::LIVE_CREDENTIAL_BINDING_LOST),
            };
        }
        bindings.insert(key, (self.fingerprint.clone(), wall_ns()));
        match write_bindings(&self.path, &bindings) {
            Ok(()) => {
                *held = Ok(bindings);
                read
            }
            Err(error) => LiveApprovalRead::Unreadable {
                reason: format!(
                    "the ON of {account_id} could not be bound to its credential in {}: {error} - \
                     not ON until it is",
                    self.path.display()
                ),
            },
        }
    }

    fn unreadable(&self) -> Option<String> {
        self.inner.unreadable()
    }
}

/// The wall clock, Unix ns (`0` before 1970 or past `i64`).
fn wall_ns() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_nanos()).ok())
        .unwrap_or(0)
}

/// Why an account cannot be turned ON now — the exact codes a `LIVE_ENABLE`
/// is refused with (`STAGE-BOUNDARIES.md` §9-2 "ON 거부 사유를 정확히"). The live
/// venue states the ones that hold in its status ([`crate::execution::toss_venue`]),
/// so the runtime's evaluation of `LIVE_ENABLE` and the desk's ON panel read one
/// list instead of judging it twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LiveOnBlocker {
    /// The account is no `[[live]]` entry of the operator file.
    VenueUndeclared,
    /// Execd was built without the live order sender (`toss-live-order`).
    OrderFeatureAbsent,
    /// The account's credential file does not read (or its account does not
    /// resolve at the broker).
    CredentialsUnreadable,
    /// The account's broker truth (cash, holdings) is not matched yet.
    BrokerTruthUnmatched,
    /// An order of the account is still unresolved (`UNKNOWN_RECOVERY`, an open
    /// send attempt): reconciliation first.
    ReconcileOpen,
    /// The live execd does not meet the credential-ownership contract
    /// (`safety::CredentialOwnership`: the isolated service identity).
    CredentialOwnershipUnmet,
}

impl LiveOnBlocker {
    /// Every blocker, in the order a status lists them.
    pub const ALL: [LiveOnBlocker; 6] = [
        LiveOnBlocker::VenueUndeclared,
        LiveOnBlocker::OrderFeatureAbsent,
        LiveOnBlocker::CredentialsUnreadable,
        LiveOnBlocker::BrokerTruthUnmatched,
        LiveOnBlocker::ReconcileOpen,
        LiveOnBlocker::CredentialOwnershipUnmet,
    ];

    /// The contract spelling.
    pub const fn code(self) -> &'static str {
        match self {
            LiveOnBlocker::VenueUndeclared => "LIVE_VENUE_UNDECLARED",
            LiveOnBlocker::OrderFeatureAbsent => "LIVE_ORDER_FEATURE_ABSENT",
            LiveOnBlocker::CredentialsUnreadable => "LIVE_CREDENTIALS_UNREADABLE",
            LiveOnBlocker::BrokerTruthUnmatched => "LIVE_BROKER_TRUTH_UNMATCHED",
            LiveOnBlocker::ReconcileOpen => "LIVE_RECONCILE_OPEN",
            LiveOnBlocker::CredentialOwnershipUnmet => "LIVE_CREDENTIAL_OWNERSHIP_UNMET",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    const ACCOUNT: &str = "KR-LIVE-1";

    /// A scratch state directory, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "stock-host-live-approval-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&path).expect("scratch");
            Scratch(path)
        }

        fn ledger(&self, generation: i64) -> Connection {
            let conn = Connection::open(self.0.join(HUMAN_DB)).expect("create");
            let ddl = if generation >= LEDGER_GENERATION {
                stock_domain::sqlite::HUMAN_DDL
            } else {
                // Generation 3: the ledger's file before it existed.
                concat!(
                    include_str!("../../../stock-domain/migrations/human.sql"),
                    include_str!("../../../stock-domain/migrations/human_control.sql"),
                )
            };
            conn.execute_batch(ddl).expect("ddl");
            conn.execute_batch(&format!("PRAGMA user_version = {generation}"))
                .expect("version");
            conn
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn command(conn: &Connection, id: &str, kind: &str, state: &str) {
        conn.execute(
            "INSERT INTO human_commands (command_id, kind, issued_by, payload_json, state, \
             issued_at_ns) VALUES (?1, ?2, 'owner', '{}', ?3, 1)",
            [id, kind, state],
        )
        .expect("command");
    }

    /// The declaration digest the fixture ON rows are given for.
    const DECLARED: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    fn row(conn: &Connection, account: &str, command: &str, event: &str, at: i64) {
        row_for(conn, account, command, event, at, DECLARED);
    }

    fn row_for(
        conn: &Connection,
        account: &str,
        command: &str,
        event: &str,
        at: i64,
        declared: &str,
    ) {
        let (on, off, digest) = if event == "LIVE_ENABLE" {
            (Some(at), None, Some(declared))
        } else {
            (None, Some(at), None)
        };
        conn.execute(
            "INSERT INTO live_account_approvals (account_id, venue, event, command_id, actor, \
             approved_at_ns, revoked_at_ns, recorded_at_ns, declaration_sha256) \
             VALUES (?1, 'TOSS', ?2, ?3, 'owner', ?4, ?5, ?6, ?7)",
            rusqlite::params![account, event, command, on, off, at, digest],
        )
        .expect("approval row");
    }

    /// The reader of `scratch`, the fixture account declared as [`DECLARED`].
    fn reader(scratch: &Scratch) -> HumanApprovalReader {
        HumanApprovalReader::in_state_dir(&scratch.0)
            .with_declarations([(ACCOUNT.to_owned(), DECLARED.to_owned())])
    }

    #[test]
    fn no_ledger_file_is_off() {
        let scratch = Scratch::new("absent");
        let reader = HumanApprovalReader::in_state_dir(&scratch.0);
        let read = reader.approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(read.code(), "OFF");
        let evidence = read.evidence(ACCOUNT, true);
        assert!(evidence.enable_trading() && !evidence.confirm_live());
        assert!(evidence.covers(ACCOUNT));
        assert!(!evidence.is_complete());
        assert_eq!(reader.unreadable(), None);
    }

    /// A file of a generation without the ledger is not read as OFF silently:
    /// it is unreadable, with why — and still never ON.
    #[test]
    fn a_ledger_older_than_generation_four_is_unreadable_never_on() {
        let scratch = Scratch::new("gen3");
        drop(scratch.ledger(3));
        let reader = HumanApprovalReader::in_state_dir(&scratch.0);
        let read = reader.approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(read.code(), "UNREADABLE", "{read:?}");
        assert!(!read.evidence(ACCOUNT, true).confirm_live());
        assert!(
            reader
                .unreadable()
                .is_some_and(|why| why.contains("generation 3"))
        );
    }

    #[test]
    fn on_then_off_is_off_and_on_covers_only_its_account() {
        let scratch = Scratch::new("on-off");
        let conn = scratch.ledger(4);
        command(&conn, "CMD-ON", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100);
        let reader = reader(&scratch);

        let read = reader.approval(ACCOUNT, BrokerVenue::Toss);
        assert!(read.is_on(), "{read:?}");
        let evidence = read.evidence(ACCOUNT, true);
        assert!(evidence.is_complete() && evidence.covers(ACCOUNT));
        assert_eq!(evidence.approved_by(), Some("owner"));
        assert!(!evidence.covers("KR-LIVE-2"));
        // Another account has no row: OFF.
        assert_eq!(
            reader.approval("US-LIVE-1", BrokerVenue::Toss).code(),
            "OFF"
        );
        // ON without the deployment's half is no approval either.
        assert!(!read.evidence(ACCOUNT, false).is_complete());

        command(&conn, "CMD-OFF", "LIVE_DISABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-OFF", "LIVE_DISABLE", 200);
        let read = reader.approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(
            read,
            LiveApprovalRead::Off {
                command_id: Some("CMD-OFF".to_owned()),
                revoked_at_ns: Some(200),
                code: None,
            }
        );
        assert!(!read.evidence(ACCOUNT, true).confirm_live());
    }

    /// Safety audit MED: an ON is ON only for the declaration it was given
    /// for. Once the account's `[[live]]` declaration changes (env file, caps,
    /// any key) — or this execd declares the account no longer — the ON row
    /// reads OFF with its own code until a new `LIVE_ENABLE` names it.
    #[test]
    fn an_on_for_another_declaration_reads_off() {
        let scratch = Scratch::new("declaration");
        let conn = scratch.ledger(4);
        command(&conn, "CMD-ON", "LIVE_ENABLE", "APPLIED");
        let other = "f".repeat(64);
        row_for(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100, &other);
        let read = reader(&scratch).approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(
            read,
            LiveApprovalRead::Off {
                command_id: Some("CMD-ON".to_owned()),
                revoked_at_ns: None,
                code: Some(crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED),
            }
        );
        assert!(!read.evidence(ACCOUNT, true).confirm_live());
        assert_eq!(
            read.reason_code(),
            Some(crate::live_config::LIVE_APPROVAL_DECLARATION_CHANGED)
        );
        // A reader that declares no digest for the account: never ON.
        let undeclared = HumanApprovalReader::in_state_dir(&scratch.0);
        assert!(!undeclared.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        // A new ON for this declaration: ON.
        command(&conn, "CMD-ON-2", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON-2", "LIVE_ENABLE", 200);
        assert!(
            reader(&scratch)
                .approval(ACCOUNT, BrokerVenue::Toss)
                .is_on()
        );
    }

    /// A row whose command was not accepted is not evidence of ON.
    #[test]
    fn a_row_of_an_unapplied_command_is_unreadable() {
        let scratch = Scratch::new("unapplied");
        let conn = scratch.ledger(4);
        command(&conn, "CMD-ON", "LIVE_ENABLE", "DISPATCHED");
        row(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100);
        let reader = reader(&scratch);
        let read = reader.approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(read.code(), "UNREADABLE", "{read:?}");
        assert!(!read.evidence(ACCOUNT, true).confirm_live());
    }

    /// ON on one venue is not ON on another.
    #[test]
    fn an_approval_on_another_venue_is_unreadable() {
        let scratch = Scratch::new("venue");
        let conn = scratch.ledger(4);
        command(&conn, "CMD-ON", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100);
        let reader = reader(&scratch);
        assert_eq!(
            reader.approval(ACCOUNT, BrokerVenue::KisPaper).code(),
            "UNREADABLE"
        );
    }

    /// Re-audit 6c: an ON is bound to the credential it was first used under
    /// (its client-id fingerprint, recorded in the live execd's own state
    /// directory). Read again under that credential — a restart included — it
    /// stays ON; under another it reads OFF with its own code until a new
    /// `LIVE_ENABLE` (a new command, bound afresh). OFF binds nothing.
    #[test]
    fn an_on_first_used_under_another_credential_reads_off() {
        let scratch = Scratch::new("credential");
        let state = Scratch::new("credential-state");
        let conn = scratch.ledger(4);
        let ledger: std::sync::Arc<dyn LiveApprovalSource> = std::sync::Arc::new(reader(&scratch));
        // OFF: nothing bound. (Opened at 50: the ONs below are given after.)
        let first = CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, "aaaa")
            .opened_at(50);
        assert_eq!(first.approval(ACCOUNT, BrokerVenue::Toss).code(), "OFF");
        assert!(!state.0.join(CREDENTIAL_BINDINGS_FILE).exists());
        // The first ON read binds it to this credential.
        command(&conn, "CMD-ON", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100);
        assert!(first.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        assert!(state.0.join(CREDENTIAL_BINDINGS_FILE).exists());
        // A restart under the same credential: ON.
        let again = CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, "aaaa");
        assert!(again.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        // A restart under a swapped credential (opened at 150): OFF, its own
        // code.
        let swapped =
            CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, "bbbb")
                .opened_at(150);
        let read = swapped.approval(ACCOUNT, BrokerVenue::Toss);
        assert_eq!(
            read,
            LiveApprovalRead::Off {
                command_id: Some("CMD-ON".to_owned()),
                revoked_at_ns: None,
                code: Some(crate::live_config::LIVE_CREDENTIAL_CHANGED),
            }
        );
        assert!(!read.evidence(ACCOUNT, true).confirm_live());
        // OFF then ON again: a new command, bound to the credential in use.
        command(&conn, "CMD-OFF", "LIVE_DISABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-OFF", "LIVE_DISABLE", 200);
        command(&conn, "CMD-ON-2", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON-2", "LIVE_ENABLE", 300);
        assert!(swapped.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        // A bindings file that does not parse is not ON.
        std::fs::write(state.0.join(CREDENTIAL_BINDINGS_FILE), b"not json")
            .expect("bindings written");
        let broken = CredentialBoundApproval::new(ledger, &state.0, "bbbb");
        assert_eq!(
            broken.approval(ACCOUNT, BrokerVenue::Toss).code(),
            "UNREADABLE"
        );
    }

    /// Safety audit 3 LOW-2: a binding that is gone is never a new ON. An ON
    /// given before this execd opened its credential, with no binding — the
    /// file deleted, or one that holds no entry for it — reads OFF with its
    /// own code and binds nothing, whatever the credential; the owner's OFF
    /// and ON again, given while this execd runs, binds afresh.
    #[test]
    fn an_on_whose_binding_is_gone_reads_off_until_given_again() {
        let scratch = Scratch::new("binding-lost");
        let state = Scratch::new("binding-lost-state");
        let conn = scratch.ledger(4);
        let ledger: std::sync::Arc<dyn LiveApprovalSource> = std::sync::Arc::new(reader(&scratch));
        let bindings = state.0.join(CREDENTIAL_BINDINGS_FILE);
        // Given while the first execd ran: bound.
        command(&conn, "CMD-ON", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON", "LIVE_ENABLE", 100);
        let first = CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, "aaaa")
            .opened_at(50);
        assert!(first.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        assert!(bindings.exists());
        let lost = LiveApprovalRead::Off {
            command_id: Some("CMD-ON".to_owned()),
            revoked_at_ns: None,
            code: Some(crate::live_config::LIVE_CREDENTIAL_BINDING_LOST),
        };
        // The file is gone; a restart (opened at 200, after the ON) under any
        // credential — the same one included — reads LOST and binds nothing.
        std::fs::remove_file(&bindings).expect("bindings removed");
        for fingerprint in ["aaaa", "bbbb"] {
            let restarted =
                CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, fingerprint)
                    .opened_at(200);
            let read = restarted.approval(ACCOUNT, BrokerVenue::Toss);
            assert_eq!(read, lost, "{fingerprint}");
            assert!(!read.evidence(ACCOUNT, true).confirm_live());
            assert!(!bindings.exists(), "{fingerprint}: nothing bound");
        }
        // A file that holds no entry for the ON (another account's only): LOST.
        let mut other = Bindings::new();
        other.insert(
            ("KR-LIVE-2".to_owned(), "CMD-OTHER".to_owned()),
            ("bbbb".to_owned(), 1),
        );
        write_bindings(&bindings, &other).expect("bindings written");
        let restarted =
            CredentialBoundApproval::new(std::sync::Arc::clone(&ledger), &state.0, "bbbb")
                .opened_at(200);
        assert_eq!(restarted.approval(ACCOUNT, BrokerVenue::Toss), lost);
        // The owner turns it OFF and ON again while this execd runs: bound afresh.
        command(&conn, "CMD-OFF", "LIVE_DISABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-OFF", "LIVE_DISABLE", 300);
        assert_eq!(restarted.approval(ACCOUNT, BrokerVenue::Toss).code(), "OFF");
        command(&conn, "CMD-ON-2", "LIVE_ENABLE", "APPLIED");
        row(&conn, ACCOUNT, "CMD-ON-2", "LIVE_ENABLE", 400);
        assert!(restarted.approval(ACCOUNT, BrokerVenue::Toss).is_on());
        let again = CredentialBoundApproval::new(ledger, &state.0, "bbbb");
        assert!(
            again.approval(ACCOUNT, BrokerVenue::Toss).is_on(),
            "the new ON is bound in the file"
        );
    }

    #[test]
    fn the_on_blockers_have_their_contract_codes() {
        assert_eq!(
            LiveOnBlocker::ALL.map(LiveOnBlocker::code),
            [
                "LIVE_VENUE_UNDECLARED",
                "LIVE_ORDER_FEATURE_ABSENT",
                "LIVE_CREDENTIALS_UNREADABLE",
                "LIVE_BROKER_TRUTH_UNMATCHED",
                "LIVE_RECONCILE_OPEN",
                "LIVE_CREDENTIAL_OWNERSHIP_UNMET",
            ]
        );
    }
}
