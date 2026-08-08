export const meta = {
  name: 'deep-review',
  description: 'STOCKBOT V3 domain-adapted copy of the portable multi-lens adversarial review harness (aibrain main/agents/deep-review.js). Generic failure-mode lenses + KR trading DOMAIN lenses (money-loss / kill-switch / look-ahead / trade-inert / measurement-integrity). Diverse attack personas → refute each finding → completeness critic.',
  phases: [
    { title: 'Attack', detail: 'diverse failure-mode personas each try to BREAK the code with a concrete repro' },
    { title: 'Refute', detail: 'an independent skeptic tries to refute each finding (kills false positives)' },
    { title: 'Completeness', detail: 'a critic names what was NOT examined / unverified / unread' },
  ],
}

// ── args ───────────────────────────────────────────────────────────────────
//   files:         string[]  absolute paths under review (REQUIRED)
//   context:       string    one-paragraph: what the change does + the contract/invariants it must uphold
//   design_refs:   string[]  absolute paths (+ optional §refs) of design/architecture SSOTs to read
//   focus:         "general" | "order-path" | "scanner-side" | "critical-path" | "data-flow" | "audit" | "custom"
//                            (selects the lens set; default "general")
//   domain_lenses: object    { key: "lens prompt text" } — EXTRA project/task DOMAIN lenses (merged on top of the
//                            built-in KR trading lenses below). Rarely needed — the KR lenses are already baked in.
//   lens_set:      string[]  explicit lens keys to run (built-in + KR + domain); overrides focus. Use with focus:"custom".
//   high_risk:     boolean   force multi-vote refute + 2 attack rounds (auto-true for focus:"critical-path"/"order-path")
// The author's OWN self-assessment is deliberately NOT passed — reviewers read code cold and adversarial.
let A = args
if (typeof A === 'string') { try { A = JSON.parse(A) } catch { A = {} } }
A = A || {}
const files = A.files || []
const context = A.context || '(no context provided)'
const designRefs = A.design_refs || []
const focus = A.focus || 'general'
const domainLenses = A.domain_lenses || {}
const highRisk = A.high_risk === true || focus === 'critical-path' || focus === 'order-path'

if (!files.length) {
  log('deep-review: no files passed in args.files — nothing to review')
  return { error: 'args.files is empty', confirmed: [], gaps: 'n/a' }
}

const FILES_BLOCK = files.map((f) => `  - ${f}`).join('\n')
const DESIGN_BLOCK = designRefs.length
  ? `Design / architecture SSOTs to read and hold the code to:\n${designRefs.map((d) => `  - ${d}`).join('\n')}`
  : 'No design SSOT supplied — infer the intended contract from docstrings/comments and challenge it.'

const SEVS = ['CRITICAL', 'MAJOR', 'MINOR', 'NIT']
const FINDINGS_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: {
    lens: { type: 'string' },
    could_not_break: { type: 'string', description: 'What you genuinely tried and could NOT break, and why (forces real engagement, not theater).' },
    findings: {
      type: 'array',
      items: {
        type: 'object', additionalProperties: false,
        properties: {
          id: { type: 'string', description: 'short stable slug, e.g. "naked-window-on-partial-fill"' },
          severity: { type: 'string', enum: SEVS },
          title: { type: 'string' },
          file_line: { type: 'string' },
          claim: { type: 'string' },
          concrete_repro: { type: 'string', description: 'EXACT trigger: input/state/call-sequence or a failing-test sketch. If you cannot give one, say "UNPROVEN" and cap severity at MINOR.' },
          why_it_matters: { type: 'string' },
        },
        required: ['id', 'severity', 'title', 'file_line', 'claim', 'concrete_repro', 'why_it_matters'],
      },
    },
  },
  required: ['lens', 'findings', 'could_not_break'],
}
const VERDICT_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: {
    id: { type: 'string' },
    is_real: { type: 'boolean' },
    repro_valid: { type: 'boolean', description: 'Did you independently confirm the concrete_repro actually triggers the claimed defect?' },
    adjusted_severity: { type: 'string', enum: [...SEVS, 'NOT_A_BUG'] },
    reason: { type: 'string', description: 'Why real or why refuted — cite file:line you checked.' },
  },
  required: ['id', 'is_real', 'repro_valid', 'adjusted_severity', 'reason'],
}
const COMPLETENESS_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: {
    unexamined_dimensions: { type: 'array', items: { type: 'string' } },
    unverified_claims: { type: 'array', items: { type: 'string' } },
    unread_or_under_read: { type: 'array', items: { type: 'string' } },
    highest_residual_risk: { type: 'string' },
  },
  required: ['unexamined_dimensions', 'unverified_claims', 'unread_or_under_read', 'highest_residual_risk'],
}

// ── lens library — GENERIC failure-mode models (domain-agnostic, from portable harness). ──
const BUILTIN_LENSES = {
  correctness: `CORRECTNESS RED TEAM. Hunt logic errors that make the code produce WRONG output: off-by-one, inverted
condition, wrong branch on an edge, unhandled input/empty/null/boundary value, wrong default, type coercion surprise.
For EACH: the exact input/state that produces the wrong result.`,
  concurrency: `CONCURRENCY / RESTART / PARTIAL-FILL skeptic. Hunt TOCTOU, restart-mid-operation, partial fills,
duplicate submits, out-of-order acks, reconcile races, lost-update on a shared file/state. Give the exact interleaving.`,
  resource_state: `RESOURCE / STATE-INTEGRITY auditor. State persistence & idempotency: non-idempotent re-run, silent
data loss, off-by-one in windows/retention, a cap that quietly drops data a consumer needs, leaked fd/conn/memory,
state written before validation. Give the exact sequence.`,
  data_integrity: `DATA-INTEGRITY / LEAK auditor. Does any value consult data it shouldn't (future/stale/out-of-window),
use the wrong time anchor, mix incompatible sources, double-count, or let a "label" silently become a signal? Prove the
data path that corrupts the result.`,
  error_handling: `ERROR-HANDLING auditor. Swallowed exceptions (except: pass), silent None/empty fallback that hides a
failure, an error that propagates to the wrong layer, a retry that duplicates a side effect, a partial failure left in an
inconsistent state. Give the failing sequence. FALSE-NORMAL sub-lens: does a \`x || {}\`-style fallback turn a real failure
into a "normal" empty result, so a broken pipeline renders as healthy-but-empty? Does any surface HIDE a defect (collapsed
panel, "no data" label, hardcoded placeholder) instead of surfacing WHY it is empty? Hiding is not handling.`,
  contract_lie: `CONTRACT-LIE auditor. For every docstring, comment, type hint, and NAME: does the code actually DO what
it CLAIMS? Find the lie — a function named/doc'd as X that does Y in an edge case, an "idempotent"/"atomic"/"fail-soft"
claim that breaks, a test whose name promises more than it asserts (false comfort).`,
  coverage_critic: `COVERAGE CRITIC. What is NOT tested? Which tests pass for the wrong reason or give false comfort
(assert too little, a fixture that can't exercise the risky path, a missing no-op guard)? Name the missing test.`,
  boundary: `BOUNDARY / ARCHITECTURE auditor. Process/module boundaries, import direction (one-way?), blast radius of a
failure, new coupling introduced, config/env footguns and whether misconfig fails SAFE or fails into harm (fail-closed?).`,
  inert_claim: `INERT-CLAIM auditor. If the code claims "observe-only / no effect / read-only / behind a flag", PROVE or
BREAK it: any write-back edge into the active path? mutates shared state (aliasing)? a flag that doesn't actually gate?`,
  differential: `DIFFERENTIAL reviewer (Trail of Bits). Review the DIFF in the context of what changed vs the prior state /
git history — a value/guard/order that was correct before and this change breaks, a removed check, a
vulnerability-introducing edit. Hold the change to the call-chain/dependencies it touches (원칙4 파일 하나만 보고 수정 금지),
not the file in isolation.`,
  variant_analysis: `VARIANT-ANALYSIS hunter (Trail of Bits). When you find ONE defect, search the WHOLE changeset/codebase
for the SAME bug CLASS — the same mistake repeated elsewhere (원칙11 숨은 버그 전수검사). Report each sibling occurrence
with its own repro, not only the first instance.`,
  consumer_wiring: `CONSUMER-WIRING auditor (PRINCIPLES §3-O). A producer is only done when every consumer reads it.
When this change ADDS or REPLACES a source of truth (new API/endpoint/table/field/config/store), enumerate EVERY existing
reader of the old source and prove each was rewired: grep the old key/path/symbol across the whole tree and report any
surface still reading the dead/stale source (headers, dashboards, KPIs, queues, exports, tests, docs). Also flag the
reverse: a consumer reading a key NO producer writes (dead read → permanently empty). Give file:line for each unrewired
reader; "the new path works" is not evidence that the old readers are gone.`,
  fp_check: `FALSE-POSITIVE GATE (Trail of Bits). Before reporting ANY finding, prove its concrete_repro actually triggers
the claimed defect. If the trigger cannot occur (guarded, unreachable, wrong assumption) DROP it — report only findings you
independently confirmed. No speculative/unproven findings (hardens the UNPROVEN→drop discipline).`,
}

// ── KR TRADING DOMAIN lenses (STOCKBOT V3 — order-path / scanner-side failure modes). ──
// These stay baked into the project copy (§7-0: keep a project copy only when domain lenses are needed).
const DOMAIN_LENSES = {
  money_loss: `MONEY-LOSS RED TEAM (live order path). Enumerate concrete market×bot scenarios in which THIS code
loses REAL money or fails to protect capital: a stop that widens/never arms, a naked position window, sizing on the
wrong price, a fill that builds no position, a duplicate/oversized order, a kill-switch that doesn't fire. For EACH:
the exact precondition + event sequence (e.g. "partial fill of resting LIMIT, then ack arrives after reconcile tick N").`,
  killswitch_risk: `STOP/RISK/KILL-SWITCH auditor. Can a stop be widened or skipped? Is there a window where a position
is held with no protective stop? Is the synthetic stop armed on the SAME tick as the build? Is sizing computed off the
intended price (limit_price vs snapshot)? Can a daily-loss / drawdown breaker be bypassed by restart?`,
  lookahead: `LOOK-AHEAD / MEASUREMENT-LEAK auditor (scanner-side). Does any transition/score/verdict consult FUTURE
data (same-day EOD high scoring an intraday obs, a future bar, a forward-day field)? Is the time anchor the SCAN's
created_at, not wall-clock-at-measure? Could trimming/dedup drop a measurement anchor?`,
  principle_g: `원칙 G TRADE-INERT auditor. Prove or break: this code has ZERO effect on ranking/emission/entry until
forward edge is proven. Is there ANY write-back edge from the measurement/observation layer into ranking? Does it mutate
inputs (aliasing, shared mutable state)? Is a "label" silently used as a signal?`,
  measurement_integrity: `MEASUREMENT-INTEGRITY auditor. Silent data loss, non-idempotency under re-run/overlapping
scans, cohort-anchor loss, off-by-one in windows/retention, a cap that quietly drops the data a downstream consumer needs.`,
}
const LENSES = { ...BUILTIN_LENSES, ...DOMAIN_LENSES, ...domainLenses }

const LENS_SETS = {
  general: ['correctness', 'contract_lie', 'concurrency', 'coverage_critic', 'boundary'],
  // KR order path — money-loss red team + kill-switch + concurrency + wiring/error hiding (high-risk auto).
  'order-path': ['money_loss', 'concurrency', 'killswitch_risk', 'contract_lie', 'coverage_critic', 'boundary', 'error_handling', 'consumer_wiring'],
  // KR scanner / measurement — look-ahead + trade-inert + measurement integrity + data-flow/wiring.
  'scanner-side': ['lookahead', 'principle_g', 'measurement_integrity', 'contract_lie', 'coverage_critic', 'boundary', 'data_integrity', 'consumer_wiring'],
  'critical-path': ['correctness', 'concurrency', 'error_handling', 'contract_lie', 'coverage_critic', 'boundary', 'differential', 'variant_analysis', 'consumer_wiring', 'fp_check'],
  audit: ['differential', 'variant_analysis', 'fp_check', 'correctness', 'contract_lie', 'boundary', 'consumer_wiring', 'inert_claim'],
  'data-flow': ['correctness', 'data_integrity', 'resource_state', 'contract_lie', 'consumer_wiring', 'coverage_critic'],
}
// focus:"custom" → args.lens_set. Otherwise the focus set, then append any EXTRA domain lens keys not already included.
let selected = (focus === 'custom' && A.lens_set) ? A.lens_set : (LENS_SETS[focus] || LENS_SETS.general)
if (focus !== 'custom') selected = [...selected, ...Object.keys(domainLenses).filter((k) => !selected.includes(k))]
selected = selected.filter((k) => LENSES[k]) // drop unknown keys

// High-risk / subtle-defect lenses get raised reasoning effort (only when the run is high-risk).
const HIGH_EFFORT = new Set(['correctness', 'concurrency', 'data_integrity', 'consumer_wiring',
  'money_loss', 'killswitch_risk', 'lookahead', ...Object.keys(domainLenses)])
const lensEffort = (key) => (highRisk && HIGH_EFFORT.has(key) ? 'high' : undefined)

// ── sub-agent model: EXPLICIT, never inherited (PRINCIPLES §7-0) ─────────────
// Omitting `model` makes every agent() inherit the SESSION model. In a top-tier (fable) session that silently ran
// ~10 lens agents + N refuters + the critic on fable = token blowup with no review-quality gain (실측 사고).
// Policy: the top-tier model is the COMMANDER (lead — framing, scope decomposition, integration, FINAL sign-off).
// Sub-agents run on opus (review floor; sonnet is banned for judgment work). fable is rejected here by construction.
const _reqModel = A.sub_model || 'opus'
const SUB_MODEL = _reqModel === 'fable' ? 'opus' : _reqModel
if (_reqModel === 'fable') log('deep-review: sub_model=fable is not allowed (lead-only tier) — forced to opus')

const COMMON = `You are an ADVERSARIAL reviewer. Your job is to BREAK the code, not praise it. Read every file in full
and reason from the ACTUAL code; cite file:line for every claim. Assume the author already rationalized away the bugs —
you are NOT given the author's self-assessment on purpose, so do not trust any "this is safe" comment at face value.

Files under review:
${FILES_BLOCK}

What the change is meant to do + the contract it must uphold:
${context}

${DESIGN_BLOCK}

RULES (non-negotiable):
  - Every finding MUST carry a CONCRETE repro: the exact input/state/call-sequence that triggers it, or a failing-test
    sketch. If you cannot produce one, label it "UNPROVEN" and cap its severity at MINOR. No vibes-level findings.
  - Severity reflects real impact; default to DOWNGRADING when unsure. Do not inflate a nit to MAJOR.
  - You MUST also report, in could_not_break, what you genuinely tried to break and could not, and why. Required.
  - Ground every claim in a line you actually read. Return STRICT structured output.`

// BLIND lens: one reviewer gets the raw code with NO intent briefing — no context, no design refs, no "out-of-scope"
// notes. Intent notes anchor a reviewer AWAY from the very paths they describe ("by design"), and that is exactly where
// hardening gaps hide. The blind reviewer reads cold and hunts the single worst real defect.
const BLIND_COMMON = `You are an ADVERSARIAL reviewer reading code COLD. You are given NO intent, NO design notes, NO
"out of scope" list — DELIBERATELY, because such notes anchor reviewers away from the paths that hide bugs. Read every
file in full, infer what it does from the code alone, and hunt the single worst real defect: an unhandled input/edge/
state, a wrong-output path, a silent data-loss, a look-ahead leak, a broken invariant, an unsafe failure mode. Cite file:line.

Files under review:
${FILES_BLOCK}

RULES (non-negotiable):
  - Every finding MUST carry a CONCRETE repro (exact input/state/sequence or a failing-test sketch); no repro → label
    "UNPROVEN" + cap severity at MINOR. Severity reflects real impact; default to DOWNGRADING.
  - Report in could_not_break what you tried and could not break. Ground every claim in a line you read. STRICT output.`

// ── Phase 1: Attack — loop-until-dry (repeat rounds until no NEW defect surfaces; catches tail defects) ──
phase('Attack')
const MAX_ROUNDS = highRisk ? 2 : 1
const allFindings = []
const couldNotBreak = []
const seenKeys = new Set()
let dry = 0
for (let round = 1; round <= MAX_ROUNDS && dry < 1; round++) {
  const seenBrief = allFindings.length
    ? `\n\nALREADY-FOUND (do NOT repeat these; hunt NEW/different defects):\n${allFindings.map((f) => `  - ${f.title} (${f.file_line})`).join('\n')}`
    : ''
  const thunks = selected.map((key) => () =>
    agent(`${COMMON}${seenBrief}\n\nYOUR LENS:\n${LENSES[key]}`,
      { label: `attack:${key}:r${round}`, phase: 'Attack', schema: FINDINGS_SCHEMA, model: SUB_MODEL, effort: lensEffort(key) })
  )
  thunks.push(() =>
    agent(`${BLIND_COMMON}${seenBrief}\n\nYOUR LENS: BLIND HARDENING HUNTER — no intent, find the worst real defect.`,
      { label: `attack:blind:r${round}`, phase: 'Attack', schema: FINDINGS_SCHEMA, model: SUB_MODEL })
  )
  const reports = (await parallel(thunks)).filter(Boolean)
  let fresh = 0
  for (const r of reports) {
    couldNotBreak.push({ lens: r.lens, note: r.could_not_break })
    for (const f of r.findings || []) {
      const k = `${(f.file_line || '').trim()}|${(f.title || '').trim().toLowerCase()}`
      if (seenKeys.has(k)) continue
      seenKeys.add(k)
      allFindings.push({ ...f, lens: r.lens })
      fresh++
    }
  }
  log(`Attack round ${round}/${MAX_ROUNDS}: +${fresh} new (total ${allFindings.length})`)
  if (fresh === 0) dry++
}

// ── Phase 2: Refute — high-risk findings get N independent skeptics (majority vote); kills false positives ──
phase('Refute')
const votesFor = (f) => (highRisk && (f.severity === 'CRITICAL' || f.severity === 'MAJOR')) ? 3 : 1
const refutePrompt = (f) =>
  `You are a SKEPTIC trying to REFUTE a reported defect. Read the actual code (cite file:line) and the repro, then
independently test whether it holds. Default to REFUTED if the repro is vague, the trigger cannot actually occur (guarded
upstream, unreachable in real operation), or the severity is inflated. Be honest if it IS real.

Files: ${files.join(', ')}

Reported finding [${f.id}] (lens: ${f.lens}, claimed ${f.severity}):
  title: ${f.title}
  where: ${f.file_line}
  claim: ${f.claim}
  concrete_repro: ${f.concrete_repro}
  why: ${f.why_it_matters}`

async function adjudicate(f) {
  const ballots = (await parallel(
    Array.from({ length: votesFor(f) }, (_, i) => () =>
      agent(refutePrompt(f), { label: `refute:${f.id}:v${i + 1}`, phase: 'Refute', schema: VERDICT_SCHEMA, model: SUB_MODEL }))
  )).filter(Boolean)
  if (!ballots.length) return null
  const real = ballots.filter((v) => v.is_real && v.adjusted_severity !== 'NOT_A_BUG')
  const isReal = real.length > ballots.length / 2
  const severity = isReal
    ? real.map((v) => v.adjusted_severity).sort((a, b) => SEVS.indexOf(a) - SEVS.indexOf(b))[0]
    : 'NOT_A_BUG'
  const reason = `[${real.length}/${ballots.length} reviewers confirm] ` + (ballots[0].reason || '')
  return { finding: f, verdict: { id: f.id, is_real: isReal, repro_valid: real.some((v) => v.repro_valid), adjusted_severity: severity, reason } }
}

const toRefute = allFindings.filter((f) => f.severity !== 'NIT') // NIT skipped (token economy)
log(`Refute: ${toRefute.length} of ${allFindings.length} findings (NIT ${allFindings.length - toRefute.length} skipped)`)
const verdicts = toRefute.length
  ? (await parallel(toRefute.map((f) => () => adjudicate(f)))).filter(Boolean)
  : []

const confirmed = verdicts
  .filter((v) => v.verdict && v.verdict.is_real && v.verdict.adjusted_severity !== 'NOT_A_BUG')
  .map((v) => ({ ...v.finding, severity: v.verdict.adjusted_severity, repro_valid: v.verdict.repro_valid, refuter_reason: v.verdict.reason }))
const refuted = verdicts
  .filter((v) => v.verdict && (!v.verdict.is_real || v.verdict.adjusted_severity === 'NOT_A_BUG'))
  .map((v) => ({ id: v.finding.id, title: v.finding.title, why_refuted: v.verdict.reason }))
log(`Refute: ${confirmed.length} confirmed, ${refuted.length} refuted of ${allFindings.length}`)

// ── Phase 3: Completeness critic (single, needs all confirmed) ──────────────
phase('Completeness')
const confirmedBrief = confirmed.length
  ? confirmed.map((f) => `  - [${f.severity}] ${f.title} (${f.file_line})`).join('\n')
  : '  (none confirmed)'
const completeness = await agent(
  `${COMMON}\n\nYOUR LENS: COMPLETENESS CRITIC. The attack phase ran these lenses: ${selected.join(', ')}. It confirmed:
${confirmedBrief}

Name what the review did NOT cover: dimensions not examined, claims asserted but not verified, files/functions read
shallowly or not at all, and the single highest residual risk that a future failure would most likely come from.`,
  { label: 'completeness', phase: 'Completeness', schema: COMPLETENESS_SCHEMA, model: SUB_MODEL }
)

const order = { CRITICAL: 0, MAJOR: 1, MINOR: 2, NIT: 3 }
confirmed.sort((a, b) => (order[a.severity] ?? 9) - (order[b.severity] ?? 9))

return {
  focus, lenses_run: selected, confirmed, refuted, could_not_break: couldNotBreak, completeness,
  note: 'Every confirmed finding MUST be ground-truthed by the main agent against real code before action (no blind trust). '
    + 'Independence level achieved = context-independent (subagent lenses), NOT model-independent (all lenses are Claude). '
    + 'State this honestly in the verdict — do not imply cross-model coverage that did not happen. '
    + 'For highest-risk items ONLY, add a real cross-model REFUTE via a Bash-capable lens: run one skeptic through a local '
    + 'model (e.g. `ollama run <indep-model>`) with a strict timeout + fail-open — if it returns, count it as an '
    + 'independent-model vote (read its reasoning, not its label; low-capability = diversity, not authority); if it times out '
    + 'or is unavailable, record cross_model:"attempted-unavailable" rather than silently claiming none. Not forced, cost-free '
    + '(local), high-risk only (.claude/rules/internal_review.md · aibrain AGENTS.md §4 독립성 2축).',
}
