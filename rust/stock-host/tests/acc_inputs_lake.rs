//! The lake copy of an `acc_inputs.v1` snapshot (`stock_analysis::acc_inputs`) parses, through the
//! runner's own reader (`composition::acc_inputs::AccSnapshot::parse`), into exactly the inputs the
//! JSON file gives — for the Python producer's KR and US fixtures (`tests/fixtures/acc_inputs/`).
//! This is what makes the reader switch (directory listing + file read → `snapshot_names` +
//! `snapshot_bytes`) a change of storage only.
use std::path::{Path, PathBuf};

use stock_domain::market::MarketId;
use stock_host::composition::acc_inputs::AccSnapshot;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-host-acc-lake-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fixture(market: &str) -> (String, Vec<u8>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/acc_inputs")
        .join(market);
    let entry = std::fs::read_dir(&dir)
        .expect("fixture dir")
        .map(|e| e.expect("entry"))
        .find(|e| {
            e.file_name()
                .to_string_lossy()
                .ends_with(".acc_inputs.v1.json")
        })
        .expect("a fixture snapshot");
    (
        entry.file_name().to_string_lossy().into_owned(),
        std::fs::read(entry.path()).expect("fixture bytes"),
    )
}

#[test]
fn the_lake_copy_parses_into_the_same_inputs_as_the_file() {
    let lake = Temp::new();
    for (market, id) in [("KR", MarketId::Kr), ("US", MarketId::Us)] {
        let (name, bytes) = fixture(market);
        let report = stock_analysis::acc_inputs::put(&lake.0, &bytes).expect("put");
        assert!(report.added);
        assert_eq!(
            stock_analysis::acc_inputs::snapshot_names(&lake.0, market).expect("names"),
            vec![name.clone()],
            "listed under the producer's file name"
        );
        let from_lake = AccSnapshot::parse(
            &stock_analysis::acc_inputs::snapshot_bytes(&lake.0, market, &name).expect("bytes"),
        )
        .expect("the runner's reader takes the lake copy");
        let from_file = AccSnapshot::parse(&bytes).expect("fixture parses");
        assert_eq!(from_lake.market, id);
        assert_eq!(
            (
                from_lake.as_of_date,
                from_lake.as_of_ns,
                from_lake.produced_at_ns
            ),
            (
                from_file.as_of_date,
                from_file.as_of_ns,
                from_file.produced_at_ns
            )
        );
        assert_eq!(from_lake.sources, from_file.sources);
        assert_eq!(from_lake.len(), from_file.len());
        assert!(!from_file.is_empty());
        assert_eq!(
            from_lake.instruments().collect::<Vec<_>>(),
            from_file.instruments().collect::<Vec<_>>()
        );
        for instrument in from_file.instruments() {
            assert_eq!(
                from_lake.inputs(instrument),
                from_file.inputs(instrument),
                "{market} {instrument}"
            );
            assert_eq!(
                from_lake.statements(instrument),
                from_file.statements(instrument)
            );
        }
        assert_eq!(from_lake.defaults(), from_file.defaults());
        // The id names the same snapshot; only its digest is of the canonical bytes.
        let prefix = |s: &AccSnapshot| s.id.rsplit_once('/').map(|(p, _)| p.to_owned());
        assert_eq!(prefix(&from_lake), prefix(&from_file));
    }
}
