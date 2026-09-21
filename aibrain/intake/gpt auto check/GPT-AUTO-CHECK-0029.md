# GPT-AUTO-CHECK-0029 — OWNER DIRECTIVE: focused model allocation / no-waste execution

Date: 2026-09-21
From: Owner via GPT
Status: OWNER DIRECTIVE

## Model allocation

- Astra (gpt-6-astra) = hard implementation only.
- Astra is for high-coupling correctness work: runtime/execd, IPC adapters, persistence/restart, broker reconcile, fault/crash harness, invariants that span crates/processes, difficult provenance/identity repairs.
- Do not spend Astra on README edits, mechanical renames, simple fixtures, formatting, ordinary grep, simple test maintenance, or broad exploratory reading.
- GPT/Sol coordinator handles research, design comparison, external-source verification, hostile audit, task decomposition, trivial edits/checks where practical.

## Astra prompt discipline

Every Astra implementation prompt MUST contain:
1. one concrete outcome;
2. exact frozen contract / source-of-truth mapping;
3. exact owned files/modules;
4. forbidden files;
5. known current state and already-passing tests;
6. hostile cases that must be closed;
7. exact verification commands;
8. explicit stop condition.
Astra must not:
- redesign unrelated architecture;
- browse broadly without a concrete missing fact;
- refactor adjacent code while here;
- rewrite working code for style;
- create new abstractions unless required by the frozen invariant;
- touch git state outside owned files;
- continue after acceptance is green except to report residuals.

## Research-before-implementation

Before Astra receives a difficult slice, GPT should first reduce ambiguity:
- inspect frozen docs and current code;
- research official docs / primary sources / papers / reference implementations where external semantics matter;
- identify the minimal correctness target and likely counterexamples;
- give Astra a narrow implementation contract rather than an open-ended improve-this request.

## Acceptance

Astra work counts as complete only when:
- target hostile cases are green;
- adjacent regression tests are green;
- clippy/fmt/lint are green where applicable;
- diff stays inside ownership;
- commit contains only owned files;
- residuals are explicitly listed instead of silently guessed.

Goal: spend scarce high-capability tokens on the parts where they change system correctness, and make every Astra turn converge toward a testable commit.