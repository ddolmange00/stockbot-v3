"""Legacy position management layer (models, manager, stop/take-profit rules).

Import submodules directly (``stockbot.position.models`` …). The package root re-exports nothing
since 2026-10-03 (STR-25 S3): an eager ``PositionManager`` import here made every reader of the
pure ``models`` enums (exit attribution, retention) load the whole manage graph.
"""
