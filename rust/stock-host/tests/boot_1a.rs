use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, OpenFlags};
use stock_domain::sqlite::{
    Durability, EXECUTION_DDL, EXECUTION_SCHEMA_VERSION, RUNTIME_DDL, RUNTIME_SCHEMA_VERSION,
    WriterId, durability_for, open_with_wal,
};
use stock_runtime::lifecycle::ServiceKind;

const RUNTIME_BIN: &str = env!("CARGO_BIN_EXE_stock-runtime");
const EXECD_BIN: &str = env!("CARGO_BIN_EXE_stock-execd");

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-boot-1a-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        // Only remove directories this test successfully created itself.
        std::fs::create_dir(&path).expect("create isolated test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(&self.0).expect("remove isolated test directory");
    }
}

fn assert_boot(service: ServiceKind) {
    let (binary, service_name, writer_name, filename, other_filename, version) = match service {
        ServiceKind::Runtime => (
            RUNTIME_BIN,
            "stock-runtime",
            "StockRuntime",
            "runtime.sqlite",
            "execution.sqlite",
            RUNTIME_SCHEMA_VERSION,
        ),
        ServiceKind::Execd => (
            EXECD_BIN,
            "stock-execd",
            "StockExecd",
            "execution.sqlite",
            "runtime.sqlite",
            EXECUTION_SCHEMA_VERSION,
        ),
        ServiceKind::Surface => panic!("Boot-1A only tests stock-runtime and stock-execd"),
    };
    let (durability, synchronous) = match durability_for(service.writer_id()) {
        Durability::Normal => ("Normal", 1),
        Durability::Full => ("Full", 2),
    };
    let expected = format!(
        "{{\"service\":\"{service_name}\",\"writer\":\"{writer_name}\",\"durability\":\"{durability}\",\"schema_version\":{version},\"synchronous\":{synchronous},\"lifecycle_state\":\"STARTING\"}}\n"
    );

    // Compare fresh boots separately from the same-directory restart test.
    for _ in 0..2 {
        let temp = TempDir::new();
        let state_dir = temp.0.join("state");
        let output = Command::new(binary)
            .arg(&state_dir)
            .current_dir(&temp.0)
            .output()
            .expect("run exact Cargo binary target");
        assert!(
            output.status.success(),
            "{}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);

        assert!(state_dir.join(filename).is_file());
        assert!(!state_dir.join(other_filename).exists());
        let connection =
            Connection::open_with_flags(state_dir.join(filename), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let journal_mode: String = connection
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal_mode, "wal");
        let schema_version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema_version, version);
        let table_count: u32 = connection
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(table_count > 0, "the service schema must be installed");
    }
}

#[test]
fn runtime_opens_only_runtime_db_and_remains_starting() {
    assert_boot(ServiceKind::Runtime);
}

#[test]
fn execd_opens_only_execution_db_and_remains_starting() {
    assert_boot(ServiceKind::Execd);
}

#[test]
fn clean_exit_allows_immediate_restart_in_the_same_state_directory() {
    for (binary, filename) in [
        (RUNTIME_BIN, "runtime.sqlite"),
        (EXECD_BIN, "execution.sqlite"),
    ] {
        let temp = TempDir::new();
        let state_dir = temp.0.join("state");
        for attempt in 1..=2 {
            let output = Command::new(binary)
                .arg(&state_dir)
                .current_dir(&temp.0)
                .output()
                .expect("run exact Cargo binary target");
            assert!(
                output.status.success(),
                "attempt {attempt} failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stderr.is_empty());
            let summary = String::from_utf8(output.stdout).unwrap();
            assert!(summary.contains("\"lifecycle_state\":\"STARTING\""));
            let connection = Connection::open_with_flags(
                state_dir.join(filename),
                OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .unwrap();
            let (pid, token): (i64, i64) = connection
                .query_row(
                    "SELECT pid, lease_token FROM writer_lease WHERE lease_id = 'singleton'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap();
            assert_eq!(pid, 0, "clean exit must leave no authoritative owner");
            assert_eq!(token, attempt, "restart must advance the fencing token");
        }
    }
}

#[test]
fn a_live_foreign_writer_blocks_boot_until_its_fenced_release() {
    for (binary, filename, writer, ddl, version) in [
        (
            RUNTIME_BIN,
            "runtime.sqlite",
            WriterId::StockRuntime,
            RUNTIME_DDL,
            RUNTIME_SCHEMA_VERSION,
        ),
        (
            EXECD_BIN,
            "execution.sqlite",
            WriterId::StockExecd,
            EXECUTION_DDL,
            EXECUTION_SCHEMA_VERSION,
        ),
    ] {
        let temp = TempDir::new();
        let mut owner = open_with_wal(
            &temp.0.join(filename),
            writer,
            ddl,
            version,
            durability_for(writer),
        )
        .unwrap();
        let output = Command::new(binary).arg(&temp.0).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "sqlite writer lease is held by another process\n"
        );
        owner
            .renew_lease()
            .expect("foreign boot must not release us");
        owner.write_transaction(|_| Ok(())).unwrap();
        owner.release_lease().unwrap();

        let output = Command::new(binary).arg(&temp.0).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        let (pid, token): (i64, i64) = owner
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT pid, lease_token FROM writer_lease WHERE lease_id = 'singleton'",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!(pid, 0);
        assert_eq!(u64::try_from(token).unwrap(), owner.token() + 1);
    }
}

#[test]
fn invalid_arguments_fail_before_creating_state() {
    let temp = TempDir::new();
    let state_dir = temp.0.join("state");
    for binary in [RUNTIME_BIN, EXECD_BIN] {
        for extra_args in [false, true] {
            let mut command = Command::new(binary);
            command.current_dir(&temp.0);
            if extra_args {
                command.arg(&state_dir).arg("unexpected");
            }
            let output = command.output().unwrap();
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
            assert_eq!(
                String::from_utf8(output.stderr).unwrap(),
                "usage: <service> <state-directory>\n"
            );
        }
    }
    assert!(!state_dir.exists());
    assert_eq!(std::fs::read_dir(&temp.0).unwrap().count(), 0);
}

#[test]
fn state_path_that_is_a_file_fails_without_success_summary() {
    let temp = TempDir::new();
    let state_path = temp.0.join("occupied");
    std::fs::write(&state_path, b"keep").unwrap();
    for binary in [RUNTIME_BIN, EXECD_BIN] {
        let output = Command::new(binary)
            .arg(&state_path)
            .current_dir(&temp.0)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
    assert_eq!(std::fs::read(&state_path).unwrap(), b"keep");
}
