//! Offline release acceptance host. No service composition or broker access.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use stock_runtime::release::verification::{
    RegistryDocument, decode, evidence_digest, registry_template, verify,
};
use stock_runtime::release::{
    AcceptanceStatus, PlatformAcceptanceWire, ReleaseBundle, ReleaseBundleDraft,
};

const USAGE: &str = "verify_platform_100 --release ID --bundle MANIFEST --registry REGISTRY --evidence-root ROOT --output-dir NEW_DIR [--verify-report REPORT]\nverify_platform_100 --bundle MANIFEST --init-registry\nExit 0: PASS; 1: published FAIL; 2: invalid input/I/O (nothing published).";
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn required<'a>(args: &'a BTreeMap<String, String>, key: &str) -> Result<&'a str> {
    args.get(key)
        .map(String::as_str)
        .ok_or_else(|| format!("missing {key}\n{USAGE}").into())
}

fn load_objects(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let directory = root.join("sha256");
    if !directory.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let root = root.canonicalize()?;
    let directory = directory.canonicalize()?;
    if !directory.starts_with(&root) {
        return Err("evidence directory escapes root".into());
    }
    let mut objects = BTreeMap::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if evidence_digest(&format!("sha256/{name}")).is_none() {
            return Err(format!("invalid evidence object filename: {name}").into());
        }
        if !entry.file_type()?.is_file() || !entry.path().canonicalize()?.starts_with(&root) {
            return Err("evidence object must be a regular file inside root".into());
        }
        objects.insert(name, fs::read(entry.path())?);
    }
    Ok(objects)
}

// Both reports and the exact input receipt become visible through one rename.
// Destinations are immutable: an earlier PASS is never overwritten or reused.
fn publish(destination: &Path, files: &[(&str, Vec<u8>)]) -> Result<()> {
    publish_with_rename(destination, files, rename_new)
}

// std::fs::rename can replace an empty destination directory. Enforce no-replace
// in the OS operation itself; an existence check cannot close that race.
fn rename_new(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

        let mut source: Vec<u16> = source.as_os_str().encode_wide().collect();
        let mut destination: Vec<u16> = destination.as_os_str().encode_wide().collect();
        if source.contains(&0) || destination.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "NUL in output path",
            ));
        }
        source.push(0);
        destination.push(0);
        // SAFETY: both paths are NUL-terminated and live for the call. Flags 0
        // prohibit replacement and cross-volume copy/delete fallback.
        if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 0) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        renameat_with(CWD, source, CWD, destination, RenameFlags::NOREPLACE).map_err(Into::into)
    }
    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_vendor = "apple"
    )))]
    {
        let _ = (source, destination);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "atomic no-replace directory publication is unsupported on this platform",
        ))
    }
}

fn publish_with_rename(
    destination: &Path,
    files: &[(&str, Vec<u8>)],
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> Result<()> {
    if destination.try_exists()? {
        return Err("output directory already exists; choose a new run directory".into());
    }
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = destination
        .file_name()
        .ok_or("output directory needs a name")?
        .to_string_lossy();
    let staging = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    fs::create_dir(&staging)?;
    let result = (|| -> Result<()> {
        for (name, bytes) in files {
            let mut file = File::create_new(staging.join(name))?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        if destination.try_exists()? {
            return Err("output directory appeared during verification".into());
        }
        rename(&staging, destination)?;
        Ok(())
    })();
    if result.is_err() {
        // Only this invocation's successfully-created staging directory.
        fs::remove_dir_all(&staging)?;
    }
    result
}

fn run() -> Result<u8> {
    let mut args = BTreeMap::new();
    let mut init = false;
    let mut input = std::env::args().skip(1);
    while let Some(key) = input.next() {
        if key == "--help" {
            println!("{USAGE}");
            return Ok(0);
        }
        if key == "--init-registry" && !init {
            init = true;
            continue;
        }
        if ![
            "--release",
            "--bundle",
            "--registry",
            "--evidence-root",
            "--output-dir",
            "--verify-report",
        ]
        .contains(&key.as_str())
        {
            return Err(format!("unknown argument {key}\n{USAGE}").into());
        }
        let value = input.next().ok_or("missing argument value")?;
        if args.insert(key, value).is_some() {
            return Err("duplicate argument".into());
        }
    }
    let bundle_bytes = fs::read(required(&args, "--bundle")?)?;
    let release = ReleaseBundle::try_from(decode::<ReleaseBundleDraft>(&bundle_bytes)?)?;
    if init {
        if args.len() != 1 {
            return Err("--init-registry accepts only --bundle".into());
        }
        serde_json::to_writer_pretty(io::stdout().lock(), &registry_template(&release)?)?;
        println!();
        return Ok(0);
    }
    if required(&args, "--release")? != release.release_bundle_id().as_str() {
        return Err("requested release id differs from manifest".into());
    }
    let destination = PathBuf::from(required(&args, "--output-dir")?);
    if destination.try_exists()? {
        return Err("output directory already exists; choose a new run directory".into());
    }
    let registry_bytes = fs::read(required(&args, "--registry")?)?;
    let document: RegistryDocument = decode(&registry_bytes)?;
    let objects = load_objects(Path::new(required(&args, "--evidence-root")?))?;
    let verification = verify(release, document, &objects)?;
    if let Some(path) = args.get("--verify-report") {
        decode::<PlatformAcceptanceWire>(&fs::read(path)?)?
            .verify_report(&verification.release, &verification.registry)?;
    }
    let acceptance = &verification.acceptance;
    let mut report = serde_json::to_vec_pretty(acceptance)?;
    report.push(b'\n');
    // Validate even our own serialized document before any output publication.
    decode::<PlatformAcceptanceWire>(&report)?
        .verify_report(&verification.release, &verification.registry)?;
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_nanos()
        .to_string();
    let mut human = format!(
        "PLATFORM-100 {}\nrelease={}\nidentity={}\nverified_at_ns={}\nregistry_sha256={}\n",
        acceptance.status(),
        acceptance.release_bundle_id(),
        verification.release.identity().as_str(),
        timestamp,
        digest(&registry_bytes)
    );
    for check in acceptance.checks() {
        let row = verification
            .registry
            .get(check.check_id())
            .ok_or("missing resolved row")?;
        human.push_str(&format!(
            "{} {} source=external_attestation owner={:?} verified_at_ns={} evidence={:?}\n",
            check.status(),
            check.check_id(),
            row.owner().as_str(),
            row.last_verified_at_ns(),
            check.evidence()
        ));
    }
    for reason in &verification.diagnostics {
        human.push_str(&format!("BLOCKER {reason}\n"));
    }
    let receipt = serde_json::json!({
        "schema": "platform_verification_inputs.v1",
        "release_bundle_identity": verification.release.identity(),
        "bundle_sha256": digest(&bundle_bytes),
        "registry_sha256": digest(&registry_bytes),
        "platform_acceptance_sha256": digest(&report),
        "human_report_sha256": digest(human.as_bytes()),
        "verified_at_ns": timestamp,
        "objects": objects.iter().map(|(address, bytes)| (address.clone(), digest(bytes))).collect::<BTreeMap<_, _>>(),
    });
    publish(
        &destination,
        &[
            ("platform_acceptance.v1.json", report),
            ("platform_acceptance.txt", human.into_bytes()),
            (
                "platform_verification_inputs.v1.json",
                serde_json::to_vec_pretty(&receipt)?,
            ),
        ],
    )?;
    println!(
        "PLATFORM-100 {} release={} report={}",
        acceptance.status(),
        acceptance.release_bundle_id(),
        destination.join("platform_acceptance.v1.json").display()
    );
    Ok(if acceptance.status() == AcceptanceStatus::Pass {
        0
    } else {
        1
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("verify_platform_100: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_rename_never_publishes_staged_reports() {
        let root = std::env::temp_dir().join(format!("p100-rename-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let destination = root.join("result");
        let files = [
            ("platform_acceptance.v1.json", b"PASS".to_vec()),
            ("platform_acceptance.txt", b"PASS".to_vec()),
            ("platform_verification_inputs.v1.json", b"receipt".to_vec()),
        ];
        let result = publish_with_rename(&destination, &files, |staging, destination| {
            assert!(!destination.exists());
            assert_eq!(fs::read_dir(staging)?.count(), files.len());
            for (name, bytes) in &files {
                assert_eq!(&fs::read(staging.join(name))?, bytes);
            }
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "rename denied",
            ))
        });
        assert!(result.is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn destination_created_at_rename_is_never_replaced() {
        let root = std::env::temp_dir().join(format!("p100-race-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let destination = root.join("result");
        for occupied in [false, true] {
            let result = publish_with_rename(
                &destination,
                &[("platform_acceptance.v1.json", b"new PASS".to_vec())],
                |staging, destination| {
                    fs::create_dir(destination)?;
                    if occupied {
                        fs::write(destination.join("original"), b"unchanged")?;
                    }
                    rename_new(staging, destination)
                },
            );
            assert!(result.is_err());
            assert!(destination.is_dir());
            assert!(!destination.join("platform_acceptance.v1.json").exists());
            assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
            if occupied {
                assert_eq!(
                    fs::read(destination.join("original")).unwrap(),
                    b"unchanged"
                );
                fs::remove_file(destination.join("original")).unwrap();
            } else {
                assert_eq!(fs::read_dir(&destination).unwrap().count(), 0);
            }
            fs::remove_dir(&destination).unwrap();
        }
        fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn failed_second_write_never_publishes_first_pass_file() {
        let root = std::env::temp_dir().join(format!("p100-atomic-{}", std::process::id()));
        fs::create_dir(&root).expect("isolated test directory");
        let destination = root.join("result");
        let result = publish(
            &destination,
            &[
                (
                    "platform_acceptance.v1.json",
                    b"{\"status\":\"PASS\"}".to_vec(),
                ),
                (
                    "missing/report.txt",
                    b"forces an error after the first file".to_vec(),
                ),
            ],
        );
        assert!(result.is_err());
        assert!(!destination.exists());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(root.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir(&root).unwrap();
    }
}
