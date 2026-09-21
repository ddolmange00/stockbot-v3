use std::collections::BTreeMap;

use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_runtime::error::ReleaseError;
use stock_runtime::release::ReleaseBundle;
use stock_runtime::supply_chain::SupplyChainBinding;

pub struct Fixture {
    pub data: Value,
    pub objects: BTreeMap<String, Vec<u8>>,
    pub binding: SupplyChainBinding,
}

impl Fixture {
    pub fn new() -> Self {
        // tests.unit.test_supply_chain_interop.golden_document produces these
        // bytes from fixture locks, package metadata and native scanner output.
        let data: Value =
            serde_json::from_str(include_str!("../../../../tests/fixtures/supply_chain.json"))
                .unwrap();
        let objects = data["objects"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(sha, value)| (sha.clone(), value.as_str().unwrap().as_bytes().to_vec()))
            .collect();
        let binding = serde_json::from_value(data["binding"].clone()).unwrap();
        Self {
            data,
            objects,
            binding,
        }
    }

    pub fn document(&self, sha: &str) -> Value {
        serde_json::from_slice(&self.objects[sha]).unwrap()
    }

    pub fn artifact(&self) -> Value {
        self.document(&self.binding.sha256)
    }

    pub fn put_bytes(&mut self, bytes: Vec<u8>) -> String {
        let sha = hex::encode(Sha256::digest(&bytes));
        self.objects.insert(sha.clone(), bytes);
        sha
    }

    pub fn put(&mut self, value: Value) -> String {
        let mut bytes = serde_json::to_vec(&value).unwrap();
        bytes.push(b'\n');
        self.put_bytes(bytes)
    }

    pub fn set_artifact(&mut self, artifact: Value) {
        self.binding.sha256 = self.put(artifact);
    }

    pub fn verify(&self, bundle: &mut ReleaseBundle) -> Result<(), ReleaseError> {
        bundle.verify_supply_chain(&self.objects[&self.binding.sha256], |sha| {
            self.objects.get(sha).map(Vec::as_slice)
        })
    }
}
