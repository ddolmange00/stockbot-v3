---
name: brainstorming
description: Structured ideation BEFORE non-trivial design/feature/refactor/architecture work — explore context, propose 2-3 approaches with a recommendation, converge on a spec. Use when starting something whose shape isn't obvious and a wrong guess wastes work. V3-native (respects /loop autonomy + flow/plan SSOT). For scanner/signal/quant logic specifics, defer to v3-quant-design.
---

# Brainstorming → Design (V3-native)

Turn a rough idea into a validated design before touching code. Adapted from superpowers/brainstorming, stripped of gates that collide with this repo's SSOT.

## V3 SSOT bindings (non-negotiable)
- **No foreign approval gate.** The upstream skill HARD-blocks coding until a human approves. That breaks **`/loop` 완전 자율권한** ([[feedback-autonomous-loop-20260621]]). Here: in **attended** mode present the design and get 대표님 approval before implementing; in **autonomous `/loop`** mode the design step still runs (write it down, self-review), but you proceed without waiting — autonomy is authorized.
- **Specs live in `flow/NN_*/plan/`** — the project's design SSOT. NEVER create `docs/superpowers/specs/` or any scattered plan file (`workflow.md`: "별도 계획 파일 생성 금지 — 분산=누락").
- **Chain into the existing stack**, not foreign skills: ideation → `thinking-models` (lenses) → `v3-quant-design` (if scanner/signal/quant) → implement → Codex `/codex-*` + `deep-review` (internal_review.md). Do NOT invoke a "writing-plans" skill — use flow/plan.
- **원칙 F** every session ≥1 idea; **원칙 G** measure-then-weight (no new factor weight without forward edge); **원칙 A** no invented identifiers.

## When to use / skip
- **Use**: a new flow stage, a refactor whose boundaries aren't obvious, an architecture/migration decision, a new data source or tooling change.
- **Skip** (just act): trivial edits, byte-identity relocations, mechanical fixes, anything already specced in `flow/NN/plan`.
- **Defer**: scanner engine / signal / scoring / family-weight / activation-gate design → invoke **v3-quant-design** first (it carries the anti-overfit + KR data-map constraints); use this skill only for the surrounding process.

## Process
1. **Explore context** — read the relevant `flow/NN_*/`, `aibrain/state/STATUS.md` cursor, recent commits, and the actual code (원칙 A: real code, not memory). Decompose if the request spans multiple independent subsystems.
2. **Clarify** — in attended mode ask one question at a time (multiple-choice preferred), focused on purpose / constraints / success criteria / safety surface. In autonomous mode, state the assumptions you're locking and why.
3. **Propose 2-3 approaches** — with trade-offs and **your recommendation first** (원칙 F format: "저는 A 추천, 이유는~", never "A와 B가 있습니다"). Apply `thinking-models` lenses here (reversibility, opportunity-cost, second-order; for order-path add pre-mortem + red-team).
4. **Present design** — scaled to complexity. Cover: boundaries (one clear purpose per unit), data flow, error handling (fail-loud vs fail-soft per 원칙 C), test/measurement plan, **safety surface** (does it touch order-path / risk / kill_switch? → highest review bar). Get approval (attended) or self-review (autonomous).
5. **Write the spec to `flow/NN_*/plan/<topic>.md`** — no TBD/placeholder; internal consistency; explicit on any ambiguity. Commit per session-end discipline.
6. **Spec self-review** — placeholder scan · contradictions · scope (single implementable unit?) · ambiguity (pick one, make explicit). Fix inline.
7. **Transition** — implement on a branch; then mandatory review per `internal_review.md` (Codex + deep-review; order-path = `/codex-safety`+`/codex-redteam` 최상).

## Principles
- **YAGNI ruthlessly** — strip features that don't serve the stated goal.
- **Boundaries first** — if a unit can't answer "what does it do / how is it used / what does it depend on", rework it. Large file = doing too much.
- **Existing codebase** — follow existing patterns; include only targeted improvements that serve the goal, no unrelated refactor.
- **Trade-inert by default** — substrate before order-path; new logic measured before weighted (원칙 G).

> Source: superpowers/brainstorming (obra), V3-adapted — foreign approval-gate + docs/superpowers spec-path removed, bound to flow/plan + /loop autonomy + thinking-models/v3-quant-design/Codex stack.
