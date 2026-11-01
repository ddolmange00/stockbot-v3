//! What the desk's [`Store`] keeps, for the once-a-minute `OPEN_CENSUS` line's `held`
//! (DESK-1101-RUN P3-3: the desk's private bytes broken down by holder).
//!
//! Each entry is read from counts the holders keep or from their short maps (tens of entries) —
//! no row of a model or a cache is walked. Observation only: the store is held weakly, and a
//! store that is gone (a stopped server, a test) leaves the line.

use std::sync::{Arc, Mutex, PoisonError, Weak};

use serde_json::{Value, json};

use super::Store;
use crate::surface_http::envelope::Published;

/// The stores this process serves from ([`share`]).
static SHARED: Mutex<Vec<Weak<Store>>> = Mutex::new(Vec::new());

/// Lists `store` in the census (once per store; dropped stores leave it).
pub fn share(store: &Arc<Store>) {
    let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    shared.retain(|held| held.strong_count() > 0);
    if !shared
        .iter()
        .any(|held| std::ptr::eq(held.as_ptr(), Arc::as_ptr(store)))
    {
        shared.push(Arc::downgrade(store));
    }
}

/// What every listed store keeps (an empty array when none is listed).
pub fn held() -> Value {
    let stores: Vec<Arc<Store>> = SHARED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    Value::Array(stores.iter().map(|store| store.census()).collect())
}

/// `{entries, bytes}` of published snapshots.
fn published<'a>(list: impl Iterator<Item = &'a Arc<Published>>) -> Value {
    let (mut entries, mut bytes) = (0_usize, 0_usize);
    for published in list {
        entries += 1;
        bytes += published.held_bytes();
    }
    json!({ "entries": entries, "bytes": bytes })
}

impl Store {
    /// The published models, the kept report bodies, runner answers and rotation bodies (body
    /// plus the compressed variants made), and the instrument reads beside the month index.
    fn census(&self) -> Value {
        let models: Vec<Arc<Published>> = self
            .models
            .iter()
            .map(|slot| {
                Arc::clone(
                    &slot
                        .published
                        .read()
                        .unwrap_or_else(PoisonError::into_inner),
                )
            })
            .collect();
        let reports: Vec<Arc<Published>> = self
            .bodies
            .lock()
            .iter()
            .map(|(_, published)| Arc::clone(published))
            .collect();
        let (keys, kept, answer_bytes) = self
            .runtime_answers
            .census(|answer| answer.as_ref().map_or(0, Published::held_bytes));
        let (rotations, rotation_bytes) = self.rotations.census();
        json!({
            "root": self.repo_root().display().to_string(),
            "models": published(models.iter()),
            "report_bodies": published(reports.iter()),
            "runtime_answers": { "keys": keys, "entries": kept, "bytes": answer_bytes },
            "rotations": { "entries": rotations, "bytes": rotation_bytes },
            "instrument": self.instrument.census(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::surface_http::materializer::Model;
    use crate::surface_http::runtime::RuntimeConfig;

    fn mine(root: &str) -> Vec<Value> {
        let Value::Array(stores) = held() else {
            panic!("an array");
        };
        stores
            .into_iter()
            .filter(|store| store["root"] == root)
            .collect()
    }

    /// A listed store says what it keeps — every model slot's snapshot (the placeholders before
    /// the first tick have bodies too), nothing kept yet elsewhere — listed once however often it
    /// is shared, and a dropped store leaves the line.
    #[test]
    fn the_store_census_counts_its_published_snapshots_and_leaves_with_the_store() {
        let root = std::env::temp_dir().join(format!("store-census-{}", std::process::id()));
        let store = Arc::new(Store::new(
            Duration::from_secs(1),
            RuntimeConfig::default(),
            &root,
        ));
        share(&store);
        share(&store);
        let named = store.repo_root().display().to_string();
        let held = mine(&named);
        assert_eq!(held.len(), 1, "listed once");
        let expected: usize = Model::ALL
            .iter()
            .map(|model| store.model(*model).held_bytes())
            .sum();
        assert_eq!(held[0]["models"]["entries"], Model::ALL.len());
        assert_eq!(held[0]["models"]["bytes"], expected);
        assert!(expected > 0);
        assert_eq!(held[0]["report_bodies"]["entries"], 0);
        assert_eq!(held[0]["runtime_answers"]["entries"], 0);
        assert_eq!(held[0]["rotations"]["entries"], 0);
        assert_eq!(held[0]["instrument"]["intraday"]["partitions"], 0);
        assert_eq!(held[0]["instrument"]["flow"]["flow"]["rows"], 0);
        assert_eq!(held[0]["instrument"]["deltas"]["entries"], 0);
        drop(store);
        assert!(mine(&named).is_empty(), "a dropped store leaves the line");
    }
}
