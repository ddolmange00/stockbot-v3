"""Phase 5 live-loop wiring.

This package holds the glue that turns the Phase 3 pure deciders (Watcher, ActivationEngine,
EntryDecider, RiskEngine, RiskSizer, PaperBroker, PositionManager) into a runnable, observable
loop. Slice 5A-1 ships the two pure helpers that encode the documented "silent R-math corruption"
hazards (PHASES.md W1/W2/W3): the signals assembler and the fill->Position factory. Slice 5A-2
adds the TradingLoop orchestrator (the only mutable trading state + the go-flat contract) and the
DashboardState producer (the Phase 4<->5 read-only seam).
"""
