//! `execd_inventory_handoff.v1` — the cold-boot inventory an elevated
//! `stockctl` takes and hands down to an execd its scheduled task starts (an
//! adopted execd: the live execd, and the isolated paper execd of owner
//! decision 7, [`super::adopt`]).
//!
//! An adopted execd runs as its own non-administrator account, and that
//! account cannot list `%SystemRoot%\System32\Tasks` (Authenticated Users hold
//! no list right there): its own cold-boot inventory
//! (`cutover::Deployment::cold_boot_inventory`) would be incomplete and
//! `safety::ColdBootInventory::verify` would refuse it. Granting it read would
//! not help — Task Scheduler re-applies its own DACL to every definition
//! (measured: 296 definitions, 63 refused after a read grant;
//! [`super::attestation`]) — and a seal per execd folder breaks on every
//! Windows servicing. What the attestation module forbids stays forbidden:
//! nothing here widens what a scan is willing to skip.
//!
//! The scan is taken instead by the principal that can take it. `stockctl` —
//! elevated, the runtime's principal — takes the runtime deployment's cold-boot
//! inventory with the very function every service runs ([`take`] →
//! `Deployment::cold_boot_inventory`: processes by image, the legacy runner's
//! record, the Startup folders, the Run keys, the scheduled-task store) and
//! writes it into the runtime's state directory, atomically ([`write`]):
//!
//! * before every `schtasks /Run` of an adopted execd's task — each start and
//!   each restart, never once for all — and the task is not run when it cannot
//!   be written ([`EXECD_INVENTORY_HANDOFF_NOT_WRITTEN`]);
//! * and again on the cadence a service resamples its own (`max_age / 4`,
//!   `local.rs`, [`Taken::renew_every`]): an execd judges its inventory on every
//!   host sample, not only at its cutover, and a handoff written once would age
//!   out of `observation_max_age_ns` a minute after the boot.
//!
//! It is written only when the scan stockctl gates its own boot on (its legacy
//! scan) and the inventory taken are both complete ([`write`] refuses an
//! incomplete one): an unobserved part of the machine is never handed down as
//! an observation.
//!
//! The adopted execd reads it in place of its own scan — never beside it,
//! never falling back to it ([`read`]) — and holds it to everything its own
//! would be held to: the same `ColdBootInventory::verify` with the same
//! `observation_max_age_ns`. A handed-down document must also be this schema,
//! taken on this host (`Attestation`'s host identity), and written by nobody
//! but `SYSTEM`, `Administrators`, `TrustedInstaller` and the pinned runtime
//! principal — it and its directory, judged by the live execd's input rule
//! (`live_config::live_inputs_unwritable`). Any of these failing refuses the
//! boot where the execd's own cold-boot refusal would, with its own code
//! ([`Refusal`]). A spawned execd never reads it.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use stock_runtime::lifecycle::ServiceKind;

use super::config::Config;
use crate::live_config::LiveInput;
use crate::safety::ColdBootInventory;

/// Schema identity of the handed-down document.
pub const SCHEMA: &str = "execd_inventory_handoff.v1";

/// File name under the runtime's state directory. Fixed by convention, as the
/// attestation's is: a location an operator could point elsewhere would be one
/// more thing to substitute.
pub const FILE_NAME: &str = "execd_inventory_handoff.v1.json";

/// No handed-down inventory lies in the runtime's state directory.
pub const EXECD_INVENTORY_HANDOFF_ABSENT: &str = "EXECD_INVENTORY_HANDOFF_ABSENT";
/// The handed-down inventory exists and could not be read.
pub const EXECD_INVENTORY_HANDOFF_UNREADABLE: &str = "EXECD_INVENTORY_HANDOFF_UNREADABLE";
/// The handed-down document is not `execd_inventory_handoff.v1`.
pub const EXECD_INVENTORY_HANDOFF_INVALID: &str = "EXECD_INVENTORY_HANDOFF_INVALID";
/// The handed-down inventory was taken on another host.
pub const EXECD_INVENTORY_HANDOFF_FOREIGN_HOST: &str = "EXECD_INVENTORY_HANDOFF_FOREIGN_HOST";
/// The handed-down inventory is incomplete: part of the machine went
/// unobserved.
pub const EXECD_INVENTORY_HANDOFF_INCOMPLETE: &str = "EXECD_INVENTORY_HANDOFF_INCOMPLETE";
/// The handed-down inventory is older than `observation_max_age_ns`, or dated
/// ahead of this process's clock.
pub const EXECD_INVENTORY_HANDOFF_STALE: &str = "EXECD_INVENTORY_HANDOFF_STALE";
/// A principal outside the allowlist may write the handed-down inventory or
/// its directory, or owns one, or that cannot be judged (no pinned runtime
/// principal, an unreadable security descriptor).
pub const EXECD_INVENTORY_HANDOFF_WRITABLE: &str = "EXECD_INVENTORY_HANDOFF_WRITABLE";
/// `stockctl`'s side: the inventory could not be taken or written (its own
/// legacy scan incomplete, the inventory taken incomplete, the deployment not
/// loadable, the write refused), so the adopted execd's task is not run.
pub const EXECD_INVENTORY_HANDOFF_NOT_WRITTEN: &str = "EXECD_INVENTORY_HANDOFF_NOT_WRITTEN";
/// `stockctl`'s side, serving (safety audit 4 LOW-6): an adopted execd that went down is
/// held down because its inventory could not be written
/// ([`EXECD_INVENTORY_HANDOFF_NOT_WRITTEN`]) — its task is not run and no restart budget is
/// spent, so a handoff that cannot be written never exhausts the live execd or fails the
/// platform through the Shadow / paper execd. The renewal retries the write on its own cadence
/// and the task runs once one is written. Its health row's reason until then.
pub const EXECD_INVENTORY_HANDOFF_PENDING: &str = "EXECD_INVENTORY_HANDOFF_PENDING";

/// Why an adopted execd refuses a handed-down inventory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// [`EXECD_INVENTORY_HANDOFF_ABSENT`].
    Absent,
    /// [`EXECD_INVENTORY_HANDOFF_UNREADABLE`].
    Unreadable,
    /// [`EXECD_INVENTORY_HANDOFF_INVALID`].
    Invalid,
    /// [`EXECD_INVENTORY_HANDOFF_FOREIGN_HOST`].
    ForeignHost,
    /// [`EXECD_INVENTORY_HANDOFF_INCOMPLETE`].
    Incomplete,
    /// [`EXECD_INVENTORY_HANDOFF_STALE`].
    Stale,
    /// [`EXECD_INVENTORY_HANDOFF_WRITABLE`].
    Writable,
}

impl Refusal {
    /// The code.
    pub const fn code(self) -> &'static str {
        match self {
            Refusal::Absent => EXECD_INVENTORY_HANDOFF_ABSENT,
            Refusal::Unreadable => EXECD_INVENTORY_HANDOFF_UNREADABLE,
            Refusal::Invalid => EXECD_INVENTORY_HANDOFF_INVALID,
            Refusal::ForeignHost => EXECD_INVENTORY_HANDOFF_FOREIGN_HOST,
            Refusal::Incomplete => EXECD_INVENTORY_HANDOFF_INCOMPLETE,
            Refusal::Stale => EXECD_INVENTORY_HANDOFF_STALE,
            Refusal::Writable => EXECD_INVENTORY_HANDOFF_WRITABLE,
        }
    }

    /// The host's refusal (`HostError::Contract`): the code and one fixed
    /// sentence, never a path or a principal — those are [`Refused::detail`].
    pub const fn message(self) -> &'static str {
        match self {
            Refusal::Absent => {
                "EXECD_INVENTORY_HANDOFF_ABSENT: no execd_inventory_handoff.v1.json in the \
                 runtime's state directory - stockctl hands down the cold-boot inventory before \
                 it runs this execd's task"
            }
            Refusal::Unreadable => {
                "EXECD_INVENTORY_HANDOFF_UNREADABLE: the handed-down cold-boot inventory could \
                 not be read"
            }
            Refusal::Invalid => {
                "EXECD_INVENTORY_HANDOFF_INVALID: the handed-down cold-boot inventory is not \
                 execd_inventory_handoff.v1"
            }
            Refusal::ForeignHost => {
                "EXECD_INVENTORY_HANDOFF_FOREIGN_HOST: the handed-down cold-boot inventory was \
                 taken on another host"
            }
            Refusal::Incomplete => {
                "EXECD_INVENTORY_HANDOFF_INCOMPLETE: the handed-down cold-boot inventory is \
                 incomplete; part of this machine went unobserved"
            }
            Refusal::Stale => {
                "EXECD_INVENTORY_HANDOFF_STALE: the handed-down cold-boot inventory is older than \
                 observation_max_age_ns, or dated ahead of this clock - stockctl renews it while \
                 it runs"
            }
            Refusal::Writable => {
                "EXECD_INVENTORY_HANDOFF_WRITABLE: a principal outside the allowlist may write the \
                 handed-down cold-boot inventory or its directory, or that cannot be judged"
            }
        }
    }
}

/// A refusal and what it met: the path, the principal, the age.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    /// Which refusal.
    pub refusal: Refusal,
    /// What it met, for the execd's log line.
    pub detail: String,
}

impl Refused {
    fn new(refusal: Refusal, detail: impl Into<String>) -> Refused {
        Refused {
            refusal,
            detail: detail.into(),
        }
    }
}

/// The handed-down document.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InventoryHandoff {
    /// Must be [`SCHEMA`].
    pub schema: String,
    /// Host the inventory was taken on (`local::host_fingerprint`, the
    /// attestation's host identity): a document copied from another machine
    /// says nothing about this one.
    pub host_fingerprint: String,
    /// The cold-boot inventory, as `Deployment::cold_boot_inventory` took it;
    /// its `observed_at_ns` is when, and is what `verify` ages.
    pub inventory: ColdBootInventory,
}

/// `<runtime-state>/execd_inventory_handoff.v1.json`.
pub fn path(runtime_state: &Path) -> PathBuf {
    runtime_state.join(FILE_NAME)
}

/// What [`take`] returns: the inventory and the deployment's
/// `observation_max_age_ns`, the window the execd will verify it in.
#[derive(Clone, Debug)]
pub struct Taken {
    /// The cold-boot inventory taken.
    pub inventory: ColdBootInventory,
    /// `host_deployment.json` `observation_max_age_ns`.
    pub max_age_ns: i64,
}

impl Taken {
    /// How often stockctl renews the handoff while it runs: the cadence a
    /// service resamples its own inventory (`local.rs`, `max_age / 4`), so an
    /// execd's sample never finds it older than half its window. Never below
    /// 100 ms: a renewal is a full scan of the machine.
    pub fn renew_every(&self) -> Duration {
        let quarter = u64::try_from(self.max_age_ns / 4).unwrap_or(0);
        Duration::from_nanos(quarter).max(Duration::from_millis(100))
    }
}

/// The scan the supervisor hands down: [`take`], or a test's stand-in.
pub type Take = fn(&Config, &Path, i64) -> Result<Taken, String>;

/// Takes the runtime deployment's cold-boot inventory at `now_ns` — the
/// manifest and authority root its `runtime_args` name, `state_dir` its state
/// directory — through the one function every service takes its own with
/// (`Deployment::cold_boot_inventory`), as this process: an elevated `stockctl`
/// reads the whole scheduled-task store.
///
/// # Errors
///
/// No `--deployment` among `runtime_args`, a manifest that does not load, or
/// an inventory that refused to be taken (an unreadable registry hive, a
/// process snapshot refused).
pub fn take(config: &Config, state_dir: &Path, now_ns: i64) -> Result<Taken, String> {
    let (manifest, authority_root) = runtime_deployment(&config.runtime_args, state_dir)?;
    let deployment = crate::cutover::Deployment::load(
        state_dir,
        &authority_root,
        &manifest,
        ServiceKind::Runtime,
    )
    .map_err(|error| format!("{}: {error}", manifest.display()))?;
    let inventory = deployment
        .cold_boot_inventory(now_ns)
        .map_err(|error| format!("the cold-boot inventory was not taken: {error}"))?;
    Ok(Taken {
        inventory,
        max_age_ns: deployment.max_age_ns(),
    })
}

/// The runtime's `--deployment` and `--authority-root` among `args` (the
/// authority root is the state directory when absent, as `local.rs` reads it).
///
/// The supervisor otherwise never reads a service flag (`config`'s module doc);
/// these two are read because the inventory handed down is the runtime
/// deployment's, and its manifest is named nowhere else. Every service flag
/// takes a value (`local.rs` `options`), so `args` is read in pairs.
fn runtime_deployment(args: &[String], state_dir: &Path) -> Result<(PathBuf, PathBuf), String> {
    let mut deployment = None;
    let mut authority_root = None;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let value = rest
            .next()
            .ok_or_else(|| format!("runtime_args: {flag} has no value"))?;
        let slot = match flag.as_str() {
            "--deployment" => &mut deployment,
            "--authority-root" => &mut authority_root,
            _ => continue,
        };
        if slot.replace(PathBuf::from(value)).is_some() {
            return Err(format!("runtime_args: {flag} is given twice"));
        }
    }
    let deployment = deployment.ok_or_else(|| {
        "runtime_args name no --deployment: the runtime's deployment manifest is what the \
         handed-down inventory is taken against"
            .to_owned()
    })?;
    Ok((
        deployment,
        authority_root.unwrap_or_else(|| state_dir.to_path_buf()),
    ))
}

/// Writes `inventory` into `runtime_state` so a reader sees the previous
/// document or this one (a staging file, synced, renamed over).
///
/// # Errors
///
/// An incomplete inventory — never handed down, whatever the caller — or the
/// OS error from creating, writing, syncing or renaming.
pub fn write(runtime_state: &Path, inventory: ColdBootInventory) -> io::Result<PathBuf> {
    use std::io::Write;
    if !inventory.complete {
        return Err(io::Error::other(
            "an incomplete cold-boot inventory is never handed down: part of this machine went \
             unobserved",
        ));
    }
    let document = InventoryHandoff {
        schema: SCHEMA.to_owned(),
        host_fingerprint: crate::local::host_fingerprint(),
        inventory,
    };
    let body = serde_json::to_vec_pretty(&document).map_err(io::Error::other)?;
    let final_path = path(runtime_state);
    let staging = runtime_state.join(format!(".{FILE_NAME}.tmp-{}", std::process::id()));
    let staged = std::fs::File::create(&staging).and_then(|mut file| {
        file.write_all(&body)?;
        file.sync_all()
    });
    if let Err(error) = staged.and_then(|()| std::fs::rename(&staging, &final_path)) {
        let _ = std::fs::remove_file(&staging);
        return Err(error);
    }
    Ok(final_path)
}

/// The handed-down inventory in `runtime_state`, read by an adopted execd in
/// place of its own scan: its directory and the file written by `SYSTEM`,
/// `Administrators`, `TrustedInstaller` and `runtime_sid` alone
/// (`live_config::live_inputs_unwritable`, the live execd's input rule), this
/// schema, taken on this host. Its age and completeness are
/// `ColdBootInventory::verify`'s to judge ([`classify`] names that refusal).
///
/// # Errors
///
/// The [`Refusal`] and what it met.
pub fn read(runtime_state: &Path, runtime_sid: Option<&str>) -> Result<ColdBootInventory, Refused> {
    read_judged(runtime_state, &|inputs: &[LiveInput]| match runtime_sid {
        Some(sid) => crate::live_config::live_inputs_unwritable(inputs, sid),
        None => Err(
            "host_deployment.json pins no runtime principal for this execd: who may write the \
             handed-down inventory cannot be judged"
                .to_owned(),
        ),
    })
}

/// [`read`] with the writers judged by `judge`.
pub(crate) fn read_judged(
    runtime_state: &Path,
    judge: &dyn Fn(&[LiveInput]) -> Result<(), String>,
) -> Result<ColdBootInventory, Refused> {
    let file = path(runtime_state);
    // The directory first: a writer there may replace the file between any
    // two reads of it.
    judge(&[LiveInput {
        path: runtime_state.to_path_buf(),
        directory: true,
        optional: false,
    }])
    .map_err(|why| Refused::new(Refusal::Writable, why))?;
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(Refused::new(
                Refusal::Absent,
                format!("{} does not exist", file.display()),
            ));
        }
        Err(error) => {
            return Err(Refused::new(
                Refusal::Unreadable,
                format!("{}: {error}", file.display()),
            ));
        }
    };
    judge(&[LiveInput {
        path: file.clone(),
        directory: false,
        optional: false,
    }])
    .map_err(|why| Refused::new(Refusal::Writable, why))?;
    let document: InventoryHandoff = serde_json::from_slice(&bytes)
        .map_err(|error| Refused::new(Refusal::Invalid, format!("{}: {error}", file.display())))?;
    if document.schema != SCHEMA {
        return Err(Refused::new(
            Refusal::Invalid,
            format!(
                "{} declares schema `{}`, not {SCHEMA}",
                file.display(),
                document.schema
            ),
        ));
    }
    let host = crate::local::host_fingerprint();
    if document.host_fingerprint != host {
        return Err(Refused::new(
            Refusal::ForeignHost,
            format!(
                "{} was taken on `{}`, not on `{host}`",
                file.display(),
                document.host_fingerprint
            ),
        ));
    }
    Ok(document.inventory)
}

/// Which of the handoff's own refusals `ColdBootInventory::verify(now_ns,
/// max_age_ns)` made of `inventory`, once it refused it: incomplete, or out of
/// its window. It decides nothing — `verify` does — and names verify's refusal
/// only; `None` when verify refused what was observed (a legacy daemon, an
/// autostart, two authorities), which stays verify's own refusal in its own
/// words, as it is for an execd's own scan.
pub fn classify(inventory: &ColdBootInventory, now_ns: i64, max_age_ns: i64) -> Option<Refusal> {
    if !inventory.complete {
        return Some(Refusal::Incomplete);
    }
    (inventory.observed_at_ns < 0
        || now_ns < inventory.observed_at_ns
        || now_ns - inventory.observed_at_ns > max_age_ns)
        .then_some(Refusal::Stale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::safety::{AuthorityProcess, AuthorityRole};

    /// A directory of one test, removed when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "handoff-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MAX_AGE_NS: i64 = 60_000_000_000;
    const AT_NS: i64 = 1_800_000_000_000_000_000;

    fn inventory(observed_at_ns: i64, complete: bool) -> ColdBootInventory {
        ColdBootInventory {
            observed_at_ns,
            complete,
            processes: vec![AuthorityProcess {
                pid: 4242,
                role: AuthorityRole::Runtime,
            }],
            old_autostart_enabled: Some(false),
        }
    }

    /// Every writer allowed: the document's own checks alone.
    fn anyone(_: &[LiveInput]) -> Result<(), String> {
        Ok(())
    }

    /// A raw document, for the shapes `write` never produces.
    fn raw(dir: &Path, document: &serde_json::Value) {
        std::fs::write(path(dir), serde_json::to_vec_pretty(document).unwrap()).unwrap();
    }

    fn document(inventory: &ColdBootInventory) -> serde_json::Value {
        serde_json::json!({
            "schema": SCHEMA,
            "host_fingerprint": crate::local::host_fingerprint(),
            "inventory": inventory,
        })
    }

    /// What stockctl writes is what the execd reads: this host, this schema,
    /// the inventory as taken; and nothing is left staged beside it.
    #[test]
    fn a_handoff_round_trips_through_the_runtimes_state_directory() {
        let dir = Scratch::new("round-trip");
        let written = write(&dir.0, inventory(AT_NS, true)).expect("a complete inventory");
        assert_eq!(written, path(&dir.0));
        let read = read_judged(&dir.0, &anyone).expect("read back");
        assert_eq!(read.observed_at_ns, AT_NS);
        assert!(read.complete);
        assert_eq!(read.old_autostart_enabled, Some(false));
        assert_eq!(read.processes.len(), 1);
        assert_eq!(read.processes[0].pid, 4242);
        assert_eq!(read.processes[0].role, AuthorityRole::Runtime);
        let on_disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&written).unwrap()).unwrap();
        assert_eq!(on_disk["schema"], SCHEMA);
        assert_eq!(
            on_disk["host_fingerprint"],
            crate::local::host_fingerprint()
        );
        let entries: Vec<_> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![std::ffi::OsString::from(FILE_NAME)]);
        // A later write replaces it.
        write(&dir.0, inventory(AT_NS + 1, true)).expect("renewed");
        let renewed = read_judged(&dir.0, &anyone).expect("read back");
        assert_eq!(renewed.observed_at_ns, AT_NS + 1);
    }

    /// An incomplete inventory is never written, and an earlier complete one
    /// is left as it was (it ages out by itself).
    #[test]
    fn an_incomplete_inventory_is_never_handed_down() {
        let dir = Scratch::new("incomplete");
        let refused = write(&dir.0, inventory(AT_NS, false)).expect_err("incomplete");
        assert!(
            refused.to_string().contains("never handed down"),
            "{refused}"
        );
        assert!(!path(&dir.0).exists());
        write(&dir.0, inventory(AT_NS, true)).unwrap();
        assert!(write(&dir.0, inventory(AT_NS + 5, false)).is_err());
        assert_eq!(
            read_judged(&dir.0, &anyone).unwrap().observed_at_ns,
            AT_NS,
            "the complete one stands"
        );
    }

    /// Absent, corrupt, another schema, an unknown field, another host: each
    /// refused with its own code, and a document is never read as absent.
    #[test]
    fn a_handoff_that_is_not_this_hosts_document_is_refused_with_its_code() {
        let dir = Scratch::new("refusals");
        let absent = read_judged(&dir.0, &anyone).expect_err("absent");
        assert_eq!(absent.refusal, Refusal::Absent);
        assert!(absent.detail.contains(FILE_NAME), "{absent:?}");

        std::fs::write(path(&dir.0), b"{ not json").unwrap();
        assert_eq!(
            read_judged(&dir.0, &anyone).unwrap_err().refusal,
            Refusal::Invalid
        );

        let mut other_schema = document(&inventory(AT_NS, true));
        other_schema["schema"] = serde_json::json!("execd_inventory_handoff.v2");
        raw(&dir.0, &other_schema);
        let refused = read_judged(&dir.0, &anyone).unwrap_err();
        assert_eq!(refused.refusal, Refusal::Invalid);
        assert!(refused.detail.contains("v2"), "{refused:?}");

        let mut widened = document(&inventory(AT_NS, true));
        widened["skip"] = serde_json::json!(["C:\\Windows\\System32\\Tasks\\Microsoft"]);
        raw(&dir.0, &widened);
        assert_eq!(
            read_judged(&dir.0, &anyone).unwrap_err().refusal,
            Refusal::Invalid,
            "nothing beside the inventory is read"
        );

        let mut foreign = document(&inventory(AT_NS, true));
        foreign["host_fingerprint"] = serde_json::json!("ELSEWHERE:windows-x86_64");
        raw(&dir.0, &foreign);
        let refused = read_judged(&dir.0, &anyone).unwrap_err();
        assert_eq!(refused.refusal, Refusal::ForeignHost);
        assert!(refused.detail.contains("ELSEWHERE"), "{refused:?}");

        raw(&dir.0, &document(&inventory(AT_NS, true)));
        assert!(read_judged(&dir.0, &anyone).is_ok());
    }

    /// The writers are judged before the content is believed: a writable
    /// directory refuses even an absent file, and a writable file refuses a
    /// valid document.
    #[test]
    fn a_writable_handoff_or_directory_is_refused() {
        let dir = Scratch::new("writable");
        let directory_refused = |inputs: &[LiveInput]| {
            if inputs.iter().any(|input| input.directory) {
                Err("S-1-1-0 may add files".to_owned())
            } else {
                Ok(())
            }
        };
        let refused = read_judged(&dir.0, &directory_refused).unwrap_err();
        assert_eq!(refused.refusal, Refusal::Writable, "before the absence");
        assert!(refused.detail.contains("S-1-1-0"), "{refused:?}");
        write(&dir.0, inventory(AT_NS, true)).unwrap();
        let file_refused = |inputs: &[LiveInput]| {
            if inputs
                .iter()
                .any(|input| !input.directory && !input.optional)
            {
                Err("S-1-5-11 may write the file".to_owned())
            } else {
                Ok(())
            }
        };
        assert_eq!(
            read_judged(&dir.0, &file_refused).unwrap_err().refusal,
            Refusal::Writable
        );
        // No pinned runtime principal: nothing can be judged, nothing is read.
        let unjudged = read(&dir.0, None).unwrap_err();
        assert_eq!(unjudged.refusal, Refusal::Writable);
        assert!(unjudged.detail.contains("pins no runtime principal"));
    }

    /// `classify` only names what `verify` refused, with the same constant:
    /// whenever it names a refusal verify refused too, and exactly at the
    /// window's edge verify passes and nothing is named.
    #[test]
    fn classify_names_only_what_verify_refuses() {
        let now = AT_NS;
        let cases = [
            (now, true, None),
            (now - MAX_AGE_NS, true, None),
            (now - MAX_AGE_NS - 1, true, Some(Refusal::Stale)),
            (now + 1, true, Some(Refusal::Stale)),
            (-1, true, Some(Refusal::Stale)),
            (now, false, Some(Refusal::Incomplete)),
            (now - MAX_AGE_NS - 1, false, Some(Refusal::Incomplete)),
        ];
        for (observed_at_ns, complete, named) in cases {
            let taken = inventory(observed_at_ns, complete);
            let verified = taken.verify(now, MAX_AGE_NS);
            assert_eq!(
                verified.is_err(),
                named.is_some(),
                "{observed_at_ns} {complete}: {verified:?}"
            );
            assert_eq!(classify(&taken, now, MAX_AGE_NS), named);
        }
        // Observed and wrong is verify's own refusal, never a handoff one.
        let mut autostart = inventory(now, true);
        autostart.old_autostart_enabled = Some(true);
        assert!(autostart.verify(now, MAX_AGE_NS).is_err());
        assert_eq!(classify(&autostart, now, MAX_AGE_NS), None);
        let mut daemon = inventory(now, true);
        daemon.processes.push(AuthorityProcess {
            pid: 7,
            role: AuthorityRole::LegacyTrading,
        });
        assert!(daemon.verify(now, MAX_AGE_NS).is_err());
        assert_eq!(classify(&daemon, now, MAX_AGE_NS), None);
    }

    /// Renewed on the cadence a service resamples (`max_age / 4`), never in a
    /// hot loop.
    #[test]
    fn the_handoff_is_renewed_at_a_quarter_of_its_window() {
        let taken = |max_age_ns| Taken {
            inventory: inventory(AT_NS, true),
            max_age_ns,
        };
        assert_eq!(taken(MAX_AGE_NS).renew_every(), Duration::from_secs(15));
        assert_eq!(taken(4).renew_every(), Duration::from_millis(100));
        assert_eq!(taken(-1).renew_every(), Duration::from_millis(100));
    }

    /// The runtime's manifest and authority root are read from its arguments in
    /// pairs, the authority root defaulting to the state directory.
    #[test]
    fn the_runtime_deployment_is_read_from_its_arguments() {
        let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let state = Path::new("C:/stock/state");
        assert_eq!(
            runtime_deployment(
                &args(&[
                    "--deployment",
                    "C:/stock/deploy/host_deployment.json",
                    "--authority-root",
                    "C:/stock/data/state",
                    "--pipe",
                    "ns",
                ]),
                state
            ),
            Ok((
                PathBuf::from("C:/stock/deploy/host_deployment.json"),
                PathBuf::from("C:/stock/data/state")
            ))
        );
        assert_eq!(
            runtime_deployment(&args(&["--pipe", "ns", "--deployment", "d.json"]), state),
            Ok((PathBuf::from("d.json"), state.to_path_buf()))
        );
        // A value that spells a flag is a value, read in pairs.
        assert_eq!(
            runtime_deployment(
                &args(&["--session", "--deployment", "--deployment", "x"]),
                state
            ),
            Ok((PathBuf::from("x"), state.to_path_buf()))
        );
        assert!(runtime_deployment(&args(&["--pipe", "ns"]), state).is_err());
        assert!(
            runtime_deployment(&args(&["--deployment", "a", "--deployment", "b"]), state).is_err()
        );
        assert!(runtime_deployment(&args(&["--deployment"]), state).is_err());
    }

    /// The real rule on a real directory (the live execd's input check): only
    /// the allowed principals may write — read for everybody is no write, and
    /// a write grant to anybody else on the file or the directory refuses.
    #[cfg(windows)]
    #[test]
    fn a_handoff_is_judged_by_the_live_execds_input_rule() {
        let own = stock_ipc::windows::process_user_sid(None).unwrap();
        let dir = Scratch::new("acl");
        let icacls = |path: &Path, args: &[&str]| {
            let status = std::process::Command::new("icacls")
                .arg(path)
                .args(args)
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(status.success(), "icacls {} {args:?}", path.display());
        };
        // The directory as step p leaves the runtime's: inheritance off, the
        // runtime's principal (this one) and nothing else that may write.
        icacls(&dir.0, &["/inheritance:r"]);
        icacls(&dir.0, &["/grant:r", &format!("*{own}:(OI)(CI)F")]);
        icacls(&dir.0, &["/setowner", &format!("*{own}")]);
        write(&dir.0, inventory(AT_NS, true)).unwrap();
        let file = path(&dir.0);
        icacls(&file, &["/setowner", &format!("*{own}")]);
        assert!(read(&dir.0, Some(own.as_str())).is_ok());
        icacls(&file, &["/grant", "*S-1-1-0:R"]);
        assert!(read(&dir.0, Some(own.as_str())).is_ok(), "read is no write");
        icacls(&file, &["/grant", "*S-1-1-0:M"]);
        let refused = read(&dir.0, Some(own.as_str())).unwrap_err();
        assert_eq!(refused.refusal, Refusal::Writable);
        assert!(refused.detail.contains("S-1-1-0"), "{refused:?}");
        icacls(&file, &["/remove:g", "*S-1-1-0"]);
        assert!(read(&dir.0, Some(own.as_str())).is_ok());
        icacls(&dir.0, &["/grant", "*S-1-5-11:(AD)"]);
        assert_eq!(
            read(&dir.0, Some(own.as_str())).unwrap_err().refusal,
            Refusal::Writable,
            "a writer of the directory may replace the file"
        );
        icacls(&dir.0, &["/remove:g", "*S-1-5-11"]);
        // Another runtime principal: this one may not write, and owns them.
        assert_eq!(
            read(&dir.0, Some("S-1-5-21-1-2-3-999999"))
                .unwrap_err()
                .refusal,
            Refusal::Writable
        );
    }
}
