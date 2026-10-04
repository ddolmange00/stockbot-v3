//! Operator rehearsal, not a golden: the release's own state-database migration
//! timed over a *copy* of a pre-deploy backup, one generation step at a time.
//!
//! `scripts/ops/deploy/migrate_rehearsal.py` copies the backup's `runtime.sqlite`
//! and `execution.sqlite` into a `migrate-rehearsal-<stamp>` directory, runs this
//! test over it (`STOCK_MIGRATE_REHEARSAL_DIR`) and deletes the copy.
//!
//! Each file is migrated by [`sqlite::migrate_file`], the function the host's
//! `host_migrate` stage runs (`stock-host` `DurableExecution::migrate`): the same
//! connection set-up, the same single transaction, the same closing
//! `pragma_foreign_key_check`. Its repair hook, which the migration calls after
//! each generation step inside that transaction, records the step's time — the
//! first step's time includes the open and `BEGIN`. The host's own repair acts
//! only on the runtime file's 6 -> 7 step (the fee-basis restatement); a runtime
//! file found at 7 or later never crosses it, and this test refuses one found
//! earlier. After the commit the foreign-key check and `quick_check` (the read
//! the open's `host_integrity` stage makes) are timed again, alone, over the
//! migrated copy.
//!
//! Ignored: without `STOCK_MIGRATE_REHEARSAL_DIR` it says so and returns, and it
//! refuses a directory not named `migrate-rehearsal-*` — it migrates the files it
//! is given in place.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use stock_domain::error::DomainError;
use stock_domain::sqlite::migrate::{self, Migration};
use stock_domain::sqlite::{self, LeasePolicy, WriterId};

/// The step at which the host restates the runtime accounts inside the migration
/// (`stock-host` `service/durable.rs` `FEE_BASIS_SPLIT_GENERATION`). This
/// rehearsal does not carry that repair, so it refuses a runtime file found
/// before it.
const RUNTIME_REPAIR_STEP: i64 = 7;

/// The directory name the driver gives the copy; anything else is refused.
const COPY_PREFIX: &str = "migrate-rehearsal-";

fn seconds(took: Duration) -> String {
    format!("{:.3} s", took.as_secs_f64())
}

fn generation(path: &Path) -> i64 {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// What one generation step runs: the retention indexes by name, any other
/// statement by its first line.
fn label(plan: &[Migration], from: i64, to: i64) -> String {
    let Some(migration) = plan.iter().find(|m| m.from == from && m.to == to) else {
        return "(not in the plan)".to_owned();
    };
    migration
        .steps
        .iter()
        .map(|step| {
            if *step == sqlite::IPC_RETENTION_DDL {
                "ipc_outbox retention index".to_owned()
            } else if *step == sqlite::RECEIPT_RETENTION_DDL {
                "idempotency_keys retention index".to_owned()
            } else {
                step.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty() && !line.starts_with("--"))
                    .unwrap_or("")
                    .chars()
                    .take(72)
                    .collect()
            }
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

fn rehearse(
    dir: &Path,
    file: &str,
    writer: WriterId,
    target: i64,
    plan: &[Migration],
    repair_floor: Option<i64>,
) {
    let path = dir.join(file);
    assert!(path.is_file(), "{} is missing", path.display());
    let found = generation(&path);
    println!("REHEARSAL {file}: generation {found} -> {target}");
    if found == target {
        println!("REHEARSAL {file}: already at {target}, nothing to time");
        return;
    }
    if let Some(floor) = repair_floor {
        assert!(
            found >= floor,
            "{file} is at generation {found}: its migration crosses the host's repair at \
             {floor}, which this rehearsal does not carry"
        );
    }

    let started = Instant::now();
    let mut last = started;
    let mut steps: Vec<(i64, i64, Duration)> = Vec::new();
    let mut repair =
        |_tx: &rusqlite::Transaction<'_>, from: i64, to: i64| -> Result<(), DomainError> {
            let now = Instant::now();
            steps.push((from, to, now - last));
            last = now;
            Ok(())
        };
    sqlite::migrate_file(
        &path,
        writer,
        target,
        sqlite::durability_for(writer),
        LeasePolicy::DEFAULT,
        &mut repair,
    )
    .unwrap_or_else(|error| panic!("{file}: migration {found} -> {target} failed: {error}"));
    let total = started.elapsed();

    let stepped: Duration = steps.iter().map(|step| step.2).sum();
    for (from, to, took) in &steps {
        println!(
            "REHEARSAL {file}: step {from} -> {to} {} - {}",
            seconds(*took),
            label(plan, *from, *to)
        );
    }
    println!(
        "REHEARSAL {file}: migrate_file {} in all, {} after the last step (the foreign-key \
         check, user_version, COMMIT, the close)",
        seconds(total),
        seconds(total.saturating_sub(stepped))
    );
    assert_eq!(
        generation(&path),
        target,
        "{file} is not at {target} after the migration"
    );

    let conn = Connection::open(&path).unwrap_or_else(|error| panic!("{file}: {error}"));
    let check = Instant::now();
    let violations: i64 = conn
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap_or_else(|error| panic!("{file}: foreign-key check: {error}"));
    println!(
        "REHEARSAL {file}: foreign-key check alone {} ({violations} violations)",
        seconds(check.elapsed())
    );
    let check = Instant::now();
    let mut statement = conn
        .prepare("PRAGMA quick_check")
        .unwrap_or_else(|error| panic!("{file}: quick_check: {error}"));
    let verdict = statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .unwrap_or_else(|error| panic!("{file}: quick_check: {error}"));
    println!(
        "REHEARSAL {file}: quick_check {} ({})",
        seconds(check.elapsed()),
        verdict.join("; ")
    );
}

#[test]
#[ignore = "operator rehearsal over a copied state directory (STOCK_MIGRATE_REHEARSAL_DIR)"]
fn time_the_release_migration_over_a_copied_state_directory() {
    let Some(dir) = std::env::var_os("STOCK_MIGRATE_REHEARSAL_DIR").map(PathBuf::from) else {
        println!("REHEARSAL skipped: STOCK_MIGRATE_REHEARSAL_DIR is not set");
        return;
    };
    let copy = dir
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(COPY_PREFIX));
    assert!(
        copy,
        "{} is not a {COPY_PREFIX}* copy: this test migrates the files in place",
        dir.display()
    );
    println!("REHEARSAL SQLite {}", rusqlite::version());
    rehearse(
        &dir,
        "runtime.sqlite",
        WriterId::StockRuntime,
        sqlite::RUNTIME_SCHEMA_VERSION,
        migrate::RUNTIME_MIGRATIONS,
        Some(RUNTIME_REPAIR_STEP),
    );
    rehearse(
        &dir,
        "execution.sqlite",
        WriterId::StockExecd,
        sqlite::EXECUTION_SCHEMA_VERSION,
        migrate::EXECUTION_MIGRATIONS,
        None,
    );
}
