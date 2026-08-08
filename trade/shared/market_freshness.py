"""Shared freshness thresholds for one observed market mark.

Every human and machine projection must classify the same mark identically.  Provider-specific
bar freshness remains owned by its evidence contract; this constant only covers the live mark
written to ``marks.json`` or pinned into an analysis job.
"""

MARK_STALE_AFTER_SECONDS = 300.0


__all__ = ["MARK_STALE_AFTER_SECONDS"]
