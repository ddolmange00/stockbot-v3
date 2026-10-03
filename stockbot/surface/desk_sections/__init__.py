"""Desk sections: the read-model sections the Rust desk (stock-surface) reads, produced per
axis into one small SQLite store (``data/observe/desk_sections.sqlite``) instead of the legacy
143 MB ``surface_snapshot.json``. See ``store.py`` (writer) and ``build.py`` (what is produced).
"""
