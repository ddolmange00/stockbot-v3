"""Seed the retired-producer sections once from the last legacy ``surface_snapshot.json``.

The legacy scan, runner, scenario store and analysis worker stopped at the Rust cutover; the
sections they fed (:data:`build.LEGACY_FROZEN_SECTIONS`) no longer change except for being
re-dated. They are copied once, as the export carried them (envelope included), into the desk
section store with ``origin = LEGACY_FROZEN`` and without touching the store's heartbeat.

The export is read without parsing it whole: ``write_json`` writes it with ``indent=2``, so a
top-level key starts exactly at a newline + two spaces + a quote (a newline inside a JSON string
is always the two characters backslash-n). Only the slices of the wanted keys are parsed. Any
other layout is refused (no guessing).

Size: ``auto`` keeps its lane blocks with each item reduced to its identity (the desk counts the
items; the 14 MB ``details`` and the item bodies are read by no one).
"""
from __future__ import annotations

import json
import mmap
from collections.abc import Iterable
from pathlib import Path
from typing import Any

from stockbot.surface.desk_sections.build import LEGACY_FROZEN_SECTIONS
from stockbot.surface.desk_sections.common import SURFACE_SNAPSHOT_SCHEMA
from stockbot.surface.desk_sections.store import (
    ORIGIN_LEGACY_FROZEN,
    DeskSectionStore,
    PublishReceipt,
)

_AUTO_ITEM_IDENTITY = ("request_id", "symbol", "market", "lane", "status")


class SeedError(RuntimeError):
    pass


def read_top_level(path: Path, keys: Iterable[str]) -> dict[str, Any]:
    """The listed top-level values of an ``indent=2`` JSON object, parsed slice by slice."""
    wanted = set(keys)
    with path.open("rb") as handle, mmap.mmap(handle.fileno(), 0, access=mmap.ACCESS_READ) as view:
        if view[:1] != b"{":
            raise SeedError(f"{path.name} is not a JSON object")
        marker = b'\n  "'
        spans: list[tuple[str, int, int]] = []
        pos = view.find(marker)
        while pos != -1:
            key_start = pos + len(marker)
            key_end = view.find(b'"', key_start)
            if key_end == -1 or b"\\" in view[key_start:key_end]:
                raise SeedError(f"{path.name}: unexpected top-level key layout")
            if view[key_end + 1:key_end + 3] != b": ":
                raise SeedError(f"{path.name}: not an indent=2 export")
            spans.append((view[key_start:key_end].decode("utf-8"), key_end + 3, pos))
            pos = view.find(marker, key_end)
        end = view.rfind(b"}")
        out: dict[str, Any] = {}
        for index, (key, start, _) in enumerate(spans):
            if key not in wanted:
                continue
            stop = spans[index + 1][2] if index + 1 < len(spans) else end
            chunk = view[start:stop].rstrip()
            if chunk.endswith(b","):
                chunk = chunk[:-1]
            out[key] = json.loads(chunk)
        return out


def _slim_auto(section: dict[str, Any]) -> dict[str, Any]:
    slim = {key: value for key, value in section.items() if key != "details"}
    lanes = section.get("lanes")
    if isinstance(lanes, dict):
        slim["lanes"] = {
            lane: (
                {
                    **{k: v for k, v in block.items() if k != "items"},
                    "items": [
                        {k: item[k] for k in _AUTO_ITEM_IDENTITY if k in item}
                        if isinstance(item, dict) else item
                        for item in block["items"]
                    ],
                }
                if isinstance(block, dict) and isinstance(block.get("items"), list)
                else block
            )
            for lane, block in lanes.items()
        }
    return slim


def seed_from_snapshot(snapshot_path: Path, store: DeskSectionStore) -> PublishReceipt:
    if not snapshot_path.is_file():
        raise SeedError(f"legacy export not found: {snapshot_path}")
    head = read_top_level(snapshot_path, ("schema_version", "generated_at_utc"))
    if head.get("schema_version") != SURFACE_SNAPSHOT_SCHEMA:
        raise SeedError(f"legacy export schema {head.get('schema_version')!r} is not {SURFACE_SNAPSHOT_SCHEMA}")
    generated = head.get("generated_at_utc")
    if not isinstance(generated, str):
        raise SeedError("legacy export has no generated_at_utc")
    sections = read_top_level(snapshot_path, LEGACY_FROZEN_SECTIONS)
    missing = sorted(set(LEGACY_FROZEN_SECTIONS) - sections.keys())
    if missing:
        raise SeedError(f"legacy export lacks sections {missing}")
    if isinstance(sections.get("auto"), dict):
        sections["auto"] = _slim_auto(sections["auto"])
    return store.publish(
        sections=sections,
        generated_at_utc=generated,
        surface_schema=SURFACE_SNAPSHOT_SCHEMA,
        origin=ORIGIN_LEGACY_FROZEN,
        heartbeat=False,
    )


__all__ = ["SeedError", "read_top_level", "seed_from_snapshot"]
