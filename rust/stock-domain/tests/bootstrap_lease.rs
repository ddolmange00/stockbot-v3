use std::sync::atomic::{AtomicU64, Ordering};
use stock_domain::sqlite::{self, Durability, LeasePolicy, WriterId};

#[test]
fn failed_bootstrap_rolls_back_schema_and_never_claims_writer_lease() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "stock-bootstrap-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&path).unwrap();
    let file = path.join("test.sqlite");
    let result = sqlite::open_with_wal_at(
        &file,
        WriterId::StockRuntime,
        "CREATE TABLE partial(value TEXT); INVALID SQL;",
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        1,
        LeasePolicy::DEFAULT,
    );
    assert!(result.is_err());
    let conn = rusqlite::Connection::open(&file).unwrap();
    let tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='table'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tables, 0);
    assert_eq!(version, 0);
    drop(conn);
    let mut writer = sqlite::open_with_wal_at(
        &file,
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        2,
        LeasePolicy::DEFAULT,
    )
    .unwrap();
    assert_eq!(writer.token(), 1);
    // A foreign live owner must also roll back the caller's prepared DDL.
    writer
        .write_transaction(|tx| {
            tx.execute(
                "UPDATE writer_lease SET pid=?1",
                [i64::from(std::process::id()) + 1],
            )?;
            Ok(())
        })
        .unwrap();
    let refused = sqlite::open_with_wal_at(
        &file,
        WriterId::StockRuntime,
        "CREATE TABLE forbidden_bootstrap(value TEXT);",
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
        3,
        LeasePolicy::DEFAULT,
    );
    assert!(matches!(
        refused,
        Err(stock_domain::error::DomainError::LeaseHeld)
    ));
    let conn = rusqlite::Connection::open(&file).unwrap();
    let forbidden: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='forbidden_bootstrap'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(forbidden, 0);
    conn.execute(
        "UPDATE writer_lease SET pid=?1",
        [i64::from(std::process::id())],
    )
    .unwrap();
    drop(conn);
    writer.release_lease().unwrap();
    drop(writer);
    assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
    std::fs::remove_dir_all(path).unwrap();
}
