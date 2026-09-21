"""Shared producer/consumer fixture, generated from temporary repository inputs."""

from pathlib import Path
from unittest.mock import patch

import scripts.supply_chain_evidence as sc

from tests.unit import test_supply_chain as fixtures


def golden_document(root: Path) -> dict:
    inputs = fixtures.make_inputs(root)
    producer = fixtures.write(root, "fixture-producer.py", 'print("fixture producer")\n')
    source = {**fixtures.SOURCE, "dirty": False}
    with patch.object(sc, "__file__", str(producer)), patch.object(fixtures, "SOURCE", source):
        binding = inputs.produce()
    return {"binding": binding, "source": source,
            "locks": {key: sc.digest((root / path).read_bytes()) for key, path in sc.LOCKS.items()},
            "objects": {p.name: p.read_bytes().decode("utf-8")
                        for p in sorted(inputs.store.directory.iterdir())}}


def test_cross_language_fixture_matches_producer(tmp_path):
    path = Path(__file__).parents[1] / "fixtures/supply_chain.json"
    assert sc.canonical(golden_document(tmp_path)) == path.read_bytes()
