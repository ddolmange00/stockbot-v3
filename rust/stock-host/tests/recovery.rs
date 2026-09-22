use rusqlite::Connection;
use sha2::{Digest, Sha256};
use std::fs;
use stock_domain::error::DomainError;
use stock_host::recovery::{OfflineDrill, ReplayEvidence};
use stock_host::service::Result;
use stock_runtime::release::ReleaseBundleIdentity;

struct Fixture(OfflineDrill);
impl Fixture {
    fn new() -> Self {
        Self(OfflineDrill::create().unwrap())
    }
    fn source(&self) -> Connection {
        let db = Connection::open(self.0.root().join("source.sqlite")).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            PRAGMA user_version=1;
            CREATE TABLE events(seq INTEGER PRIMARY KEY, delta INTEGER NOT NULL) STRICT;
            INSERT INTO events VALUES (1, 100), (2, -30), (3, 20);",
        )
        .unwrap();
        db
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(
            self.0.root().parent().unwrap(),
            std::env::temp_dir().canonicalize().unwrap()
        );
        fs::remove_dir_all(self.0.root()).unwrap();
    }
}
fn release() -> ReleaseBundleIdentity {
    ReleaseBundleIdentity::new("a".repeat(64)).unwrap()
}
fn replay(db: &Connection) -> Result<ReplayEvidence> {
    let mut query = db
        .prepare("SELECT seq, delta FROM events ORDER BY seq")
        .map_err(DomainError::from)?;
    let rows = query
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))
        .map_err(DomainError::from)?
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(DomainError::from)?;
    let mut balance = 0_i64;
    let mut tape = Vec::new();
    for (seq, delta) in &rows {
        balance += delta;
        tape.push((*seq, balance));
    }
    Ok(ReplayEvidence {
        replay_hash: hex::encode(Sha256::digest(serde_json::to_vec(&rows)?)),
        decision_hash: hex::encode(Sha256::digest(serde_json::to_vec(&tape)?)),
        transitions: rows.len() as u64,
    })
}

#[test]
fn online_backup_includes_committed_wal_and_restores_replay_without_source_mutation() {
    let fixture = Fixture::new();
    let source = fixture.source();
    let source_path = fixture.0.root().join("source.sqlite");
    let before = fs::read(&source_path).unwrap();
    let receipt = fixture
        .0
        .backup(&source_path, &release(), 1, replay)
        .unwrap();
    assert_eq!(receipt.replay.transitions, 3);
    assert_eq!(receipt.replay, replay(&source).unwrap());
    let restored = fixture.0.restore(&receipt, &release(), replay).unwrap();
    assert_eq!(restored.restored_sha256, receipt.sha256);
    assert_eq!(restored.replay, receipt.replay);
    assert!(!restored.production_restore_observed);
    assert_eq!(fs::read(&source_path).unwrap(), before);
    assert!(fixture.0.restore(&receipt, &release(), replay).is_err()); // no overwrite
}

#[test]
fn corruption_schema_foreign_release_and_replay_divergence_are_refused() {
    for fault in 0..4 {
        let fixture = Fixture::new();
        let _source = fixture.source();
        let receipt = fixture
            .0
            .backup(
                &fixture.0.root().join("source.sqlite"),
                &release(),
                1,
                replay,
            )
            .unwrap();
        match fault {
            0 => {
                fs::write(fixture.0.root().join("online-backup.sqlite"), b"corrupt").unwrap();
                assert!(fixture.0.restore(&receipt, &release(), replay).is_err());
            }
            1 => assert!(
                fixture
                    .0
                    .restore(
                        &receipt,
                        &ReleaseBundleIdentity::new("b".repeat(64)).unwrap(),
                        replay
                    )
                    .is_err()
            ),
            2 => assert!(
                fixture
                    .0
                    .restore(&receipt, &release(), |db| {
                        let mut changed = replay(db)?;
                        changed.decision_hash = "b".repeat(64);
                        Ok(changed)
                    })
                    .is_err()
            ),
            _ => assert!(
                fixture
                    .0
                    .restore(&receipt, &release(), |db| {
                        // Even the replay callback has no DB writer capability.
                        assert!(db.execute("DELETE FROM events", []).is_err());
                        let mut changed = replay(db)?;
                        changed.transitions = 0;
                        Ok(changed)
                    })
                    .is_err()
            ),
        }
    }
    let fixture = Fixture::new();
    let _source = fixture.source();
    assert!(
        fixture
            .0
            .backup(
                &fixture.0.root().join("source.sqlite"),
                &release(),
                999,
                replay
            )
            .is_err()
    );
    assert!(!fixture.0.root().join("online-backup.sqlite").exists());
}

#[test]
fn offline_adapter_refuses_foreign_root_and_existing_backup() {
    let fixture = Fixture::new();
    let _source = fixture.source();
    let other = Fixture::new();
    let _other_source = other.source();
    assert!(
        fixture
            .0
            .backup(&other.0.root().join("source.sqlite"), &release(), 1, replay)
            .is_err()
    );
    let receipt = fixture
        .0
        .backup(
            &fixture.0.root().join("source.sqlite"),
            &release(),
            1,
            replay,
        )
        .unwrap();
    assert!(
        fixture
            .0
            .backup(
                &fixture.0.root().join("source.sqlite"),
                &release(),
                1,
                replay
            )
            .is_err()
    );
    assert!(fixture.0.restore(&receipt, &release(), replay).is_ok());
}
