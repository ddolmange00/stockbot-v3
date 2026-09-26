/**
 * plan/UI.md §16 러너 원천 조회 모델 v1(`source.kind = "RUNTIME"`) — 타입과 런타임 가드.
 *
 * 규칙(§14·§15 가드와 같다)
 * - §16 에 적힌 필드만 통과시키고 모르는 필드는 버린다. 값을 모르면 백엔드가 `null` + 같은 객체(또는 형제 키 `*_blank_reason`)의
 *   사유를 보낸다 — 가드는 null 을 0·빈 목록으로 바꾸지 않는다(NOT_READY 의 구획은 null 이다).
 * - 금액·가격·수량은 서버가 원 정수·scale 을 10진 문자열로 보낸다(`"20000000"`, `"15000.25"`) — 가드는 형식만 보고 숫자로
 *   바꾸지 않는다(부동소수 반올림 없음). 표시는 format.ts `decimalText`.
 * - 러너 문서 원문(관리 메모 `sidecar` · 경보 증거 · 사다리)은 형식 미정 — JSON 그대로, 화면은 구조 렌더러로만.
 * - 생산자 행을 그대로 넘기는 목록은 행마다 검사해 결함 행만 뺀다(`lenientList` — 행 하나가 모델 전체를 깨지 않게).
 */
import {
  blankReasonRequired,
  boolOrNull,
  date,
  dateOrNull,
  fail,
  has,
  intOrNull,
  jsonObjectOrNull,
  lenientList,
  list,
  listCut,
  looseId,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  time,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type ListCut,
  type Obj,
  type RowDefect,
} from './guard';

export const RUNTIME_SCHEMA = {
  auto: 'ui.runtime_auto.v1',
  account: 'ui.runtime_account.v1',
  health: 'ui.runtime_health.v1',
  lane: 'ui.runtime_lane.v1',
  candidate: 'ui.runtime_candidate.v1',
  position: 'ui.runtime_position.v1',
  noTrade: 'ui.runtime_no_trade.v1',
} as const;

export const MARKETS = ['KR', 'US'] as const;
export type RuntimeMarket = (typeof MARKETS)[number];

/** 커널 어휘(§16 — 서버가 이 순서로 싣는다. 화면은 순서를 바꾸지 않는다). */
export const CANDIDATE_STATES = ['DISCOVERED', 'OBSERVING', 'SCENARIO_READY', 'CLOSED'] as const;
export const ENTRY_STATES = ['WATCH', 'ARMED', 'TRIGGERED', 'ORDER_PENDING', 'ACTIVE'] as const;
export const TERMINAL_REASONS = ['HORIZON_EXPIRED', 'STRUCTURE_LOST', 'EVIDENCE_STALE', 'THESIS_INVALIDATED', 'GRADE_DEMOTED', 'SUPERSEDED'] as const;
export const NO_TRADE_REASONS = [
  'DATA_NOT_READY',
  'FAMILY_MISMATCH',
  'ENTRY_NOT_TRIGGERED',
  'SAFETY_DENY',
  'CAPITAL_DENY',
  'LIQUIDITY_DENY',
  'EXPIRED',
  'COMPETING_OPPORTUNITY',
  'THESIS_INVALIDATED',
] as const;
export const SOURCE_STATUSES = ['READY', 'NOT_READY', 'NOT_CONFIGURED'] as const;
const FILE_STATUSES = ['OK', 'MISSING', 'UNREADABLE', 'STALE'] as const;

export type CandidateState = (typeof CANDIDATE_STATES)[number];
export type EntryStateCode = (typeof ENTRY_STATES)[number];
export type TerminalReason = (typeof TERMINAL_REASONS)[number];
export type NoTradeReason = (typeof NO_TRADE_REASONS)[number];

// ─────────────────────────────── 공통 부품 ───────────────────────────────

const DECIMAL = /^-?\d+(?:\.\d+)?$/;

/** 서버 10진 문자열(금액·가격·수량). 숫자로 바꾸지 않는다. */
export function decimal(value: unknown, path: string): string {
  const s = str(value, path);
  if (!DECIMAL.test(s)) fail(path, '10진 문자열', value);
  return s;
}

export function decimalOrNull(value: unknown, path: string): string | null {
  if (value === null) return null;
  return decimal(value, path);
}

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

export interface RuntimeDb {
  status: (typeof FILE_STATUSES)[number];
  generation: number | null;
  expected_generation: number;
  blank_reason: string | null;
}

export interface RuntimeDeployment {
  state_dir: string;
  markets: string[];
  runtime: RuntimeDb;
  execution: RuntimeDb;
}

/** 공통 머리 — 원천 종류 · as-of · 읽은 세대(§16). */
export interface RuntimeSource {
  kind: 'RUNTIME';
  status: (typeof SOURCE_STATUSES)[number];
  blank_reason: string | null;
  as_of: string | null;
  as_of_basis: string;
  as_of_blank_reason: string | null;
  deployments: RuntimeDeployment[];
}

function parseDb(value: unknown, path: string): RuntimeDb {
  const o = obj(value, path);
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, FILE_STATUSES),
    generation: intOrNull(has(o, 'generation', path), `${path}.generation`),
    expected_generation: num(has(o, 'expected_generation', path), `${path}.expected_generation`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export function parseRuntimeSource(value: unknown, path: string): RuntimeSource {
  const o = obj(value, path);
  const kind = has(o, 'kind', path);
  if (kind !== 'RUNTIME') fail(`${path}.kind`, '"RUNTIME"', kind);
  return {
    kind: 'RUNTIME',
    status: oneOf(has(o, 'status', path), `${path}.status`, SOURCE_STATUSES),
    blank_reason: blankReasonRequired(o, path),
    as_of: timeOrNull(has(o, 'as_of', path), `${path}.as_of`),
    as_of_basis: str(has(o, 'as_of_basis', path), `${path}.as_of_basis`),
    as_of_blank_reason: strOrNull(has(o, 'as_of_blank_reason', path), `${path}.as_of_blank_reason`),
    deployments: list(has(o, 'deployments', path), `${path}.deployments`, (d, p) => {
      const dO = obj(d, p);
      return {
        state_dir: str(has(dO, 'state_dir', p), `${p}.state_dir`),
        markets: strList(has(dO, 'markets', p), `${p}.markets`),
        runtime: parseDb(has(dO, 'runtime', p), `${p}.runtime`),
        execution: parseDb(has(dO, 'execution', p), `${p}.execution`),
      };
    }),
  };
}

/** 계약 공백(서버가 선언 — 화면이 만들지 않는다). */
export interface Gap {
  field: string;
  reason: string;
}

function parseGaps(value: unknown, path: string): Gap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
  });
}

/** 서버가 소유 타입으로 읽지 못해 뺀 행(러너 DB 행 결함). */
export interface ServerDefect {
  table: string;
  key: string;
  reason: string;
}

function parseServerDefects(value: unknown, path: string): ServerDefect[] {
  return list(value, path, (d, p) => {
    const o = obj(d, p);
    return {
      table: str(has(o, 'table', p), `${p}.table`),
      key: str(has(o, 'key', p), `${p}.key`),
      reason: str(has(o, 'reason', p), `${p}.reason`),
    };
  });
}

// ─────────────────────────────── 행 ───────────────────────────────

export interface RuntimeAccount {
  account_id: string;
  currency: string;
  scale: number;
  opening: string;
  cash: string;
  reserved: string;
  deployed: string;
  open_fee_basis: string;
  accrued_fee: string;
  realized_pnl: string;
  revision: number;
}

function parseAccount(value: unknown, path: string): RuntimeAccount | null {
  return nullableObj(value, path, (o, p) => ({
    account_id: str(has(o, 'account_id', p), `${p}.account_id`),
    currency: str(has(o, 'currency', p), `${p}.currency`),
    scale: num(has(o, 'scale', p), `${p}.scale`),
    opening: decimal(has(o, 'opening', p), `${p}.opening`),
    cash: decimal(has(o, 'cash', p), `${p}.cash`),
    reserved: decimal(has(o, 'reserved', p), `${p}.reserved`),
    deployed: decimal(has(o, 'deployed', p), `${p}.deployed`),
    open_fee_basis: decimal(has(o, 'open_fee_basis', p), `${p}.open_fee_basis`),
    accrued_fee: decimal(has(o, 'accrued_fee', p), `${p}.accrued_fee`),
    realized_pnl: decimal(has(o, 'realized_pnl', p), `${p}.realized_pnl`),
    revision: num(has(o, 'revision', p), `${p}.revision`),
  }));
}

export interface RuntimeControl {
  kill: { engaged: boolean | null; reason: string | null; actor: string | null; engaged_at: string | null };
  paused: boolean | null;
  reconcile_requested: boolean | null;
  revision: number | null;
  updated_at: string | null;
  blank_reason: string | null;
}

function parseControl(value: unknown, path: string): RuntimeControl | null {
  return nullableObj(value, path, (o, p) => {
    const k = obj(has(o, 'kill', p), `${p}.kill`);
    const kp = `${p}.kill`;
    return {
      kill: {
        engaged: boolOrNull(has(k, 'engaged', kp), `${kp}.engaged`),
        reason: strOrNull(has(k, 'reason', kp), `${kp}.reason`),
        actor: strOrNull(has(k, 'actor', kp), `${kp}.actor`),
        engaged_at: timeOrNull(has(k, 'engaged_at', kp), `${kp}.engaged_at`),
      },
      paused: boolOrNull(has(o, 'paused', p), `${p}.paused`),
      reconcile_requested: boolOrNull(has(o, 'reconcile_requested', p), `${p}.reconcile_requested`),
      revision: intOrNull(has(o, 'revision', p), `${p}.revision`),
      updated_at: timeOrNull(has(o, 'updated_at', p), `${p}.updated_at`),
      blank_reason: blankReasonRequired(o, p),
    };
  });
}

export interface Scenario {
  scenario_id: string;
  revision: number;
  entry: string;
  stop: string | null;
  target: string | null;
  wait_label: string;
  expiry_at: string | null;
  market_sentence: string;
  entry_opportunities: string[];
  invalidation: { kind: string; spec: string }[];
  policy_version: string;
}

export interface CandidateRow {
  candidate_id: string;
  instrument_id: string;
  market: string | null;
  symbol: string | null;
  name: string | null;
  strategy_id: string;
  strategy_version: string;
  structural_scope: string;
  horizon: string;
  discovery_axis: string;
  state: CandidateState;
  entry_state: EntryStateCode | null;
  revision: number;
  created_at: string | null;
  observing_at: string | null;
  ready_at: string | null;
  last_step_at: string | null;
  decision: { at: string | null; read: string } | null;
  last_why_not: string | null;
  order: { intent_id: string; at: string | null } | null;
  family: { family: string; at: string | null } | null;
  scenario: Scenario | null;
  terminal_reason: TerminalReason | null;
  ended_at: string | null;
  blank_reason: string | null;
}

export function parseCandidateRow(value: unknown, path: string): CandidateRow {
  const o = obj(value, path);
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    strategy_id: str(has(o, 'strategy_id', path), `${path}.strategy_id`),
    strategy_version: str(has(o, 'strategy_version', path), `${path}.strategy_version`),
    structural_scope: str(has(o, 'structural_scope', path), `${path}.structural_scope`),
    horizon: str(has(o, 'horizon', path), `${path}.horizon`),
    discovery_axis: str(has(o, 'discovery_axis', path), `${path}.discovery_axis`),
    state: oneOf(has(o, 'state', path), `${path}.state`, CANDIDATE_STATES),
    entry_state: oneOfOrNull(has(o, 'entry_state', path), `${path}.entry_state`, ENTRY_STATES),
    revision: num(has(o, 'revision', path), `${path}.revision`),
    created_at: timeOrNull(has(o, 'created_at', path), `${path}.created_at`),
    observing_at: timeOrNull(has(o, 'observing_at', path), `${path}.observing_at`),
    ready_at: timeOrNull(has(o, 'ready_at', path), `${path}.ready_at`),
    last_step_at: timeOrNull(has(o, 'last_step_at', path), `${path}.last_step_at`),
    decision: nullableObj(has(o, 'decision', path), `${path}.decision`, (d, p) => ({
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
      read: str(has(d, 'read', p), `${p}.read`),
    })),
    last_why_not: strOrNull(has(o, 'last_why_not', path), `${path}.last_why_not`),
    order: nullableObj(has(o, 'order', path), `${path}.order`, (d, p) => ({
      intent_id: str(has(d, 'intent_id', p), `${p}.intent_id`),
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
    })),
    family: nullableObj(has(o, 'family', path), `${path}.family`, (d, p) => ({
      family: str(has(d, 'family', p), `${p}.family`),
      at: timeOrNull(has(d, 'at', p), `${p}.at`),
    })),
    scenario: nullableObj(has(o, 'scenario', path), `${path}.scenario`, (s, p) => ({
      scenario_id: str(has(s, 'scenario_id', p), `${p}.scenario_id`),
      revision: num(has(s, 'revision', p), `${p}.revision`),
      entry: decimal(has(s, 'entry', p), `${p}.entry`),
      stop: decimalOrNull(has(s, 'stop', p), `${p}.stop`),
      target: decimalOrNull(has(s, 'target', p), `${p}.target`),
      wait_label: str(has(s, 'wait_label', p), `${p}.wait_label`),
      expiry_at: timeOrNull(has(s, 'expiry_at', p), `${p}.expiry_at`),
      market_sentence: str(has(s, 'market_sentence', p), `${p}.market_sentence`),
      entry_opportunities: strList(has(s, 'entry_opportunities', p), `${p}.entry_opportunities`),
      invalidation: list(has(s, 'invalidation', p), `${p}.invalidation`, (i, ip) => {
        const io = obj(i, ip);
        return { kind: str(has(io, 'kind', ip), `${ip}.kind`), spec: str(has(io, 'spec', ip), `${ip}.spec`) };
      }),
      policy_version: str(has(s, 'policy_version', p), `${p}.policy_version`),
    })),
    terminal_reason: oneOfOrNull(has(o, 'terminal_reason', path), `${path}.terminal_reason`, TERMINAL_REASONS),
    ended_at: timeOrNull(has(o, 'ended_at', path), `${path}.ended_at`),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface PositionRow {
  position_id: string;
  account_id: string;
  lot_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  strategy: string;
  package_version: string;
  scenario_id: string;
  scenario_revision: number;
  entry_decision_id: string;
  qty: string;
  avg_price: string;
  cost_basis: string;
  stop: string | null;
  initial_stop: string | null;
  initial_risk_1r: string;
  per_share_risk: string | null;
  mark: string | null;
  phase: string;
  sleeve: string;
  kill: string;
  protection_due_at: string | null;
  exit_orders: number;
  applied_cursor: number;
  row_version: number;
  updated_at: string | null;
  sidecar: JsonObject | null;
  blank_reason: string | null;
  /** P-03 만(요청 때 읽은 원문). */
  ladder: unknown;
  exit_order_list: unknown;
  fill_ledger: unknown;
}

export function parsePositionRow(value: unknown, path: string): PositionRow {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    account_id: str(has(o, 'account_id', path), `${path}.account_id`),
    lot_id: str(has(o, 'lot_id', path), `${path}.lot_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    package_version: str(has(o, 'package_version', path), `${path}.package_version`),
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    scenario_revision: num(has(o, 'scenario_revision', path), `${path}.scenario_revision`),
    entry_decision_id: str(has(o, 'entry_decision_id', path), `${path}.entry_decision_id`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    avg_price: decimal(has(o, 'avg_price', path), `${path}.avg_price`),
    cost_basis: decimal(has(o, 'cost_basis', path), `${path}.cost_basis`),
    stop: decimalOrNull(has(o, 'stop', path), `${path}.stop`),
    initial_stop: decimalOrNull(has(o, 'initial_stop', path), `${path}.initial_stop`),
    initial_risk_1r: decimal(has(o, 'initial_risk_1r', path), `${path}.initial_risk_1r`),
    per_share_risk: decimalOrNull(has(o, 'per_share_risk', path), `${path}.per_share_risk`),
    mark: decimalOrNull(has(o, 'mark', path), `${path}.mark`),
    phase: str(has(o, 'phase', path), `${path}.phase`),
    sleeve: str(has(o, 'sleeve', path), `${path}.sleeve`),
    kill: str(has(o, 'kill', path), `${path}.kill`),
    protection_due_at: timeOrNull(has(o, 'protection_due_at', path), `${path}.protection_due_at`),
    exit_orders: num(has(o, 'exit_orders', path), `${path}.exit_orders`),
    applied_cursor: num(has(o, 'applied_cursor', path), `${path}.applied_cursor`),
    row_version: num(has(o, 'row_version', path), `${path}.row_version`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    sidecar: jsonObjectOrNull(has(o, 'sidecar', path), `${path}.sidecar`),
    blank_reason: blankReasonRequired(o, path),
    ladder: opt(o, 'ladder'),
    exit_order_list: opt(o, 'exit_order_list'),
    fill_ledger: opt(o, 'fill_ledger'),
  };
}

export interface NoTradeRow {
  candidate_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  decided_at: string | null;
  counterfactual: string;
  reasons: string[];
  data_quality: string;
  missing_condition: string | null;
  evidence_refs: string[] | null;
  outcome: { r_multiple_bp: number | null; observed_at: string | null; labeled_at: string | null } | null;
  blank_reason: string | null;
}

export function parseNoTradeRow(value: unknown, path: string): NoTradeRow {
  const o = obj(value, path);
  const evidence = has(o, 'evidence_refs', path);
  return {
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    decided_at: timeOrNull(has(o, 'decided_at', path), `${path}.decided_at`),
    counterfactual: str(has(o, 'counterfactual', path), `${path}.counterfactual`),
    reasons: strList(has(o, 'reasons', path), `${path}.reasons`),
    data_quality: str(has(o, 'data_quality', path), `${path}.data_quality`),
    missing_condition: strOrNull(has(o, 'missing_condition', path), `${path}.missing_condition`),
    evidence_refs: evidence === null ? null : strList(evidence, `${path}.evidence_refs`),
    outcome: nullableObj(has(o, 'outcome', path), `${path}.outcome`, (x, p) => ({
      r_multiple_bp: numOrNull(has(x, 'r_multiple_bp', p), `${p}.r_multiple_bp`),
      observed_at: timeOrNull(has(x, 'observed_at', p), `${p}.observed_at`),
      labeled_at: timeOrNull(has(x, 'labeled_at', p), `${p}.labeled_at`),
    })),
    blank_reason: blankReasonRequired(o, path),
  };
}

export interface FillRow {
  fill_id: string;
  order_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  side: string;
  qty: string;
  price: string;
  fee: string;
  attribution: string;
  occurred_at: string | null;
  blank_reason: string | null;
}

export function parseFillRow(value: unknown, path: string): FillRow {
  const o = obj(value, path);
  return {
    fill_id: str(has(o, 'fill_id', path), `${path}.fill_id`),
    order_id: str(has(o, 'order_id', path), `${path}.order_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    side: str(has(o, 'side', path), `${path}.side`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    price: decimal(has(o, 'price', path), `${path}.price`),
    fee: decimal(has(o, 'fee', path), `${path}.fee`),
    attribution: str(has(o, 'attribution', path), `${path}.attribution`),
    occurred_at: timeOrNull(has(o, 'occurred_at', path), `${path}.occurred_at`),
    blank_reason: blankReasonRequired(o, path),
  };
}

/** Z7 한 줄 — 시각이 있는 러너 사실 셋(후보 상태 진입 · 미진입 · 체결). */
export type TimelineRow =
  | { kind: 'CANDIDATE'; at: string; candidate_id: string; instrument_id: string; symbol: string | null; name: string | null; state: CandidateState; terminal_reason: TerminalReason | null; blank_reason: string | null }
  | ({ kind: 'NO_TRADE'; at: string } & NoTradeRow)
  | ({ kind: 'FILL'; at: string } & FillRow);

export const TIMELINE_KINDS = ['CANDIDATE', 'NO_TRADE', 'FILL'] as const;

function parseTimelineRow(value: unknown, path: string): TimelineRow {
  const o = obj(value, path);
  const kind = oneOf(has(o, 'kind', path), `${path}.kind`, TIMELINE_KINDS);
  const at = time(has(o, 'at', path), `${path}.at`);
  if (kind === 'NO_TRADE') return { kind, at, ...parseNoTradeRow(o, path) };
  if (kind === 'FILL') return { kind, at, ...parseFillRow(o, path) };
  return {
    kind,
    at,
    candidate_id: str(has(o, 'candidate_id', path), `${path}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    state: oneOf(has(o, 'state', path), `${path}.state`, CANDIDATE_STATES),
    terminal_reason: oneOfOrNull(has(o, 'terminal_reason', path), `${path}.terminal_reason`, TERMINAL_REASONS),
    blank_reason: blankReasonRequired(o, path),
  };
}

// ─────────────────────────────── ui.runtime_auto.v1 ───────────────────────────────

export interface Lanes {
  open: { state: CandidateState; entry_state: EntryStateCode | null; count: number }[];
  closed: { terminal_reason: TerminalReason; count: number }[];
  open_total: number;
  closed_total: number;
}

export interface NoTradeBlock {
  dates: { date: string; total: number }[];
  date: string | null;
  counts: { reason: NoTradeReason; count: number }[];
  total: number;
  recent: NoTradeRow[];
  blank_reason: string | null;
}

export interface TapeRun {
  run_id: string;
  replay_mode: string;
  opened_at: string | null;
  sealed_at: string | null;
  link_count: number;
  last_seq: number | null;
  last_kind: string | null;
}

export interface RuntimeAutoData {
  market: RuntimeMarket;
  runtime_source: RuntimeSource;
  account: RuntimeAccount | null;
  account_blank_reason: string | null;
  control: RuntimeControl | null;
  lanes: Lanes | null;
  waiting: CandidateRow[] | null;
  observing: CandidateRow[] | null;
  no_trade: NoTradeBlock | null;
  candidates_blank_reason: string | null;
  unattributed: { count: number; instruments: string[] };
  positions: PositionRow[] | null;
  closed_positions: number | null;
  positions_blank_reason: string | null;
  today: { date: string; fills: { buy: number; sell: number } | null; fills_blank_reason: string | null; no_trade_total: number | null } | null;
  timeline: TimelineRow[];
  tape: { issued_seq: number | null; runs: TapeRun[] } | null;
  gaps: Gap[];
  row_defects: ServerDefect[];
  /** 가드가 뺀 형식 결함 행 · 서버가 1MB 상한으로 자른 목록. */
  defects: RowDefect[];
  cuts: ListCut[];
}

export type RuntimeAutoEnvelope = Envelope<typeof RUNTIME_SCHEMA.auto, RuntimeAutoData>;

function parseLanes(value: unknown, path: string): Lanes | null {
  return nullableObj(value, path, (o, p) => ({
    open: list(has(o, 'open', p), `${p}.open`, (l, lp) => {
      const lo = obj(l, lp);
      return {
        state: oneOf(has(lo, 'state', lp), `${lp}.state`, CANDIDATE_STATES),
        entry_state: oneOfOrNull(has(lo, 'entry_state', lp), `${lp}.entry_state`, ENTRY_STATES),
        count: num(has(lo, 'count', lp), `${lp}.count`),
      };
    }),
    closed: list(has(o, 'closed', p), `${p}.closed`, (l, lp) => {
      const lo = obj(l, lp);
      return {
        terminal_reason: oneOf(has(lo, 'terminal_reason', lp), `${lp}.terminal_reason`, TERMINAL_REASONS),
        count: num(has(lo, 'count', lp), `${lp}.count`),
      };
    }),
    open_total: num(has(o, 'open_total', p), `${p}.open_total`),
    closed_total: num(has(o, 'closed_total', p), `${p}.closed_total`),
  }));
}

/** 목록이 null(원천을 못 읽음)이면 null 로 둔다 — 빈 목록으로 바꾸지 않는다. */
function rowsOrNull<T>(parent: Obj, key: string, path: string, parse: (v: unknown, p: string) => T, defects: RowDefect[], cuts: ListCut[], id: string): T[] | null {
  const value = has(parent, key, path);
  if (value === null) return null;
  const rows = lenientList(value, `${path}.${key}`, parse, defects, looseId(id));
  listCut(parent, key, path, rows.length, cuts);
  return rows;
}

function parseAutoData(value: unknown, path: string): RuntimeAutoData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const cuts: ListCut[] = [];
  const noTrade = nullableObj(has(o, 'no_trade', path), `${path}.no_trade`, (n, p) => ({
    dates: list(has(n, 'dates', p), `${p}.dates`, (d, dp) => {
      const dO = obj(d, dp);
      return { date: date(has(dO, 'date', dp), `${dp}.date`), total: num(has(dO, 'total', dp), `${dp}.total`) };
    }),
    date: dateOrNull(has(n, 'date', p), `${p}.date`),
    counts: list(has(n, 'counts', p), `${p}.counts`, (c, cp) => {
      const co = obj(c, cp);
      return { reason: oneOf(has(co, 'reason', cp), `${cp}.reason`, NO_TRADE_REASONS), count: num(has(co, 'count', cp), `${cp}.count`) };
    }),
    total: num(has(n, 'total', p), `${p}.total`),
    recent: lenientList(has(n, 'recent', p), `${p}.recent`, parseNoTradeRow, defects, looseId('candidate_id')),
    blank_reason: blankReasonRequired(n, p),
  }));
  const unattributed = obj(has(o, 'unattributed', path), `${path}.unattributed`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    account: parseAccount(has(o, 'account', path), `${path}.account`),
    account_blank_reason: strOrNull(has(o, 'account_blank_reason', path), `${path}.account_blank_reason`),
    control: parseControl(has(o, 'control', path), `${path}.control`),
    lanes: parseLanes(has(o, 'lanes', path), `${path}.lanes`),
    waiting: rowsOrNull(o, 'waiting', path, parseCandidateRow, defects, cuts, 'candidate_id'),
    observing: rowsOrNull(o, 'observing', path, parseCandidateRow, defects, cuts, 'candidate_id'),
    no_trade: noTrade,
    candidates_blank_reason: strOrNull(has(o, 'candidates_blank_reason', path), `${path}.candidates_blank_reason`),
    unattributed: {
      count: num(has(unattributed, 'count', `${path}.unattributed`), `${path}.unattributed.count`),
      instruments: strList(has(unattributed, 'instruments', `${path}.unattributed`), `${path}.unattributed.instruments`),
    },
    positions: rowsOrNull(o, 'positions', path, parsePositionRow, defects, cuts, 'position_id'),
    closed_positions: numOrNull(has(o, 'closed_positions', path), `${path}.closed_positions`),
    positions_blank_reason: strOrNull(has(o, 'positions_blank_reason', path), `${path}.positions_blank_reason`),
    today: nullableObj(has(o, 'today', path), `${path}.today`, (t, p) => ({
      date: date(has(t, 'date', p), `${p}.date`),
      fills: nullableObj(has(t, 'fills', p), `${p}.fills`, (f, fp) => ({
        buy: num(has(f, 'buy', fp), `${fp}.buy`),
        sell: num(has(f, 'sell', fp), `${fp}.sell`),
      })),
      fills_blank_reason: strOrNull(has(t, 'fills_blank_reason', p), `${p}.fills_blank_reason`),
      no_trade_total: numOrNull(has(t, 'no_trade_total', p), `${p}.no_trade_total`),
    })),
    timeline: lenientList(has(o, 'timeline', path), `${path}.timeline`, parseTimelineRow, defects, looseId('candidate_id')),
    tape: nullableObj(has(o, 'tape', path), `${path}.tape`, (t, p) => ({
      issued_seq: numOrNull(has(t, 'issued_seq', p), `${p}.issued_seq`),
      runs: list(has(t, 'runs', p), `${p}.runs`, (r, rp) => {
        const ro = obj(r, rp);
        return {
          run_id: str(has(ro, 'run_id', rp), `${rp}.run_id`),
          replay_mode: str(has(ro, 'replay_mode', rp), `${rp}.replay_mode`),
          opened_at: timeOrNull(has(ro, 'opened_at', rp), `${rp}.opened_at`),
          sealed_at: timeOrNull(has(ro, 'sealed_at', rp), `${rp}.sealed_at`),
          link_count: num(has(ro, 'link_count', rp), `${rp}.link_count`),
          last_seq: numOrNull(has(ro, 'last_seq', rp), `${rp}.last_seq`),
          last_kind: strOrNull(has(ro, 'last_kind', rp), `${rp}.last_kind`),
        };
      }),
    })),
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
    defects,
    cuts,
  };
}

export function parseRuntimeAuto(raw: unknown): RuntimeAutoEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.auto, parseAutoData);
}

// ─────────────────────────────── ui.runtime_account.v1 ───────────────────────────────

export interface LotRow {
  position_id: string;
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  qty: string;
  avg_price: string;
  strategy: string;
  package_version: string;
  scenario_id: string;
  scenario_revision: number;
  opened_at: string | null;
  updated_at: string | null;
  state_revision: number;
  blank_reason: string | null;
}

/** 러너 쪽 행 원문(예약·대기 매수·러너가 믿는 주문·execd 주문) — 표에 싣는 열만 형식을 확인하고 나머지는 원문. */
export type BookRow = Readonly<Record<string, unknown>>;

export interface RuntimeAccountData {
  market: RuntimeMarket;
  runtime_source: RuntimeSource;
  account: RuntimeAccount | null;
  account_blank_reason: string | null;
  control: RuntimeControl | null;
  lots: LotRow[] | null;
  reservations: BookRow[] | null;
  pending_buys: BookRow[] | null;
  open_orders: BookRow[] | null;
  book_blank_reason: string | null;
  orders: BookRow[] | null;
  fills: FillRow[] | null;
  execution_blank_reason: string | null;
  gaps: Gap[];
  row_defects: ServerDefect[];
  defects: RowDefect[];
}

export type RuntimeAccountEnvelope = Envelope<typeof RUNTIME_SCHEMA.account, RuntimeAccountData>;

function parseLotRow(value: unknown, path: string): LotRow {
  const o = obj(value, path);
  return {
    position_id: str(has(o, 'position_id', path), `${path}.position_id`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    qty: decimal(has(o, 'qty', path), `${path}.qty`),
    avg_price: decimal(has(o, 'avg_price', path), `${path}.avg_price`),
    strategy: str(has(o, 'strategy', path), `${path}.strategy`),
    package_version: str(has(o, 'package_version', path), `${path}.package_version`),
    scenario_id: str(has(o, 'scenario_id', path), `${path}.scenario_id`),
    scenario_revision: num(has(o, 'scenario_revision', path), `${path}.scenario_revision`),
    opened_at: timeOrNull(has(o, 'opened_at', path), `${path}.opened_at`),
    updated_at: timeOrNull(has(o, 'updated_at', path), `${path}.updated_at`),
    state_revision: num(has(o, 'state_revision', path), `${path}.state_revision`),
    blank_reason: blankReasonRequired(o, path),
  };
}

/** 러너 행 원문 — 객체인지와 시각 열(`*_at_ns` 는 원문 정수)만 본다. */
function parseBookRow(value: unknown, path: string): BookRow {
  return obj(value, path);
}

function parseAccountData(value: unknown, path: string): RuntimeAccountData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const book = (key: string, id: string) => {
    const v = has(o, key, path);
    return v === null ? null : lenientList(v, `${path}.${key}`, parseBookRow, defects, looseId(id));
  };
  const lots = has(o, 'lots', path);
  const fills = has(o, 'fills', path);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    account: parseAccount(has(o, 'account', path), `${path}.account`),
    account_blank_reason: strOrNull(has(o, 'account_blank_reason', path), `${path}.account_blank_reason`),
    control: parseControl(has(o, 'control', path), `${path}.control`),
    lots: lots === null ? null : lenientList(lots, `${path}.lots`, parseLotRow, defects, looseId('position_id')),
    reservations: book('reservations', 'reservation_id'),
    pending_buys: book('pending_buys', 'pending_id'),
    open_orders: book('open_orders', 'intent_id'),
    book_blank_reason: strOrNull(has(o, 'book_blank_reason', path), `${path}.book_blank_reason`),
    orders: book('orders', 'order_id'),
    fills: fills === null ? null : lenientList(fills, `${path}.fills`, parseFillRow, defects, looseId('fill_id')),
    execution_blank_reason: strOrNull(has(o, 'execution_blank_reason', path), `${path}.execution_blank_reason`),
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
    defects,
  };
}

export function parseRuntimeAccount(raw: unknown): RuntimeAccountEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.account, parseAccountData);
}

// ─────────────────────────────── ui.runtime_health.v1 ───────────────────────────────

export interface SupervisorRow {
  state_dir: string;
  status: (typeof FILE_STATUSES)[number];
  phase: string | null;
  pid: number | null;
  started_at: string | null;
  observed_at: string | null;
  health_stale_after_ms: number | null;
  legacy_daemon_detected: boolean | null;
  legacy_autostart_detected: boolean | null;
  legacy_scan_incomplete: boolean | null;
  services: string[] | null;
  fault: string | null;
  blank_reason: string | null;
}

export interface ServiceClock {
  status: string | null;
  healthy: boolean | null;
  offset_ns: number | null;
  skew_budget_ns: number | null;
  sync_fault: string | null;
}

export interface ServiceRow {
  state_dir: string;
  service: string | null;
  file: string;
  status: (typeof FILE_STATUSES)[number];
  supervisor: {
    pid: number | null;
    running: boolean | null;
    restarts: number | null;
    started_at: string | null;
    last_snapshot_at: string | null;
    observed_at: string | null;
    health_stale: boolean | null;
    exit_code: number | null;
    fault: string | null;
  } | null;
  lifecycle_state: string | null;
  fenced: boolean | null;
  fault: string | null;
  execution_connected: boolean | null;
  broker_truth_healthy: boolean | null;
  broker_write_capable: boolean | null;
  new_risk_blocked: boolean | null;
  dirty_restart: boolean | null;
  host_safety_verified: boolean | null;
  release_identity: string | null;
  missing: { condition: string; reason: string | null; evidence: string | null }[] | null;
  unacked_frames: number | null;
  clock: ServiceClock | null;
  blank_reason: string | null;
}

export interface RuntimeHealthData {
  runtime_source: RuntimeSource;
  supervisors: SupervisorRow[];
  services: ServiceRow[];
  leases: { state_dir: string; db: string; writer: string; pid: string | number; acquired_at: string | null; heartbeat_at: string | null }[];
  generations: { state_dir: string; db: string; generation: number | null; expected_generation: number; status: string; blank_reason: string | null }[];
  alerts: { state_dir: string; alert_id: string; severity: string; state: string; incident_id: string | null; first_seen: string | null; last_seen: string | null; count: number; evidence: unknown }[];
  packages: { active_revision: number | null; members: { state_dir: string; strategy_id: string; package_id: string; version: string | null; runtime_state: string }[]; blank_reason: string | null };
  gaps: Gap[];
  defects: RowDefect[];
}

export type RuntimeHealthEnvelope = Envelope<typeof RUNTIME_SCHEMA.health, RuntimeHealthData>;

function parseHealthData(value: unknown, path: string): RuntimeHealthData {
  const o = obj(value, path);
  const defects: RowDefect[] = [];
  const packages = obj(has(o, 'packages', path), `${path}.packages`);
  return {
    runtime_source: parseRuntimeSource(has(o, 'runtime_source', path), `${path}.runtime_source`),
    supervisors: lenientList(has(o, 'supervisors', path), `${path}.supervisors`, (v, p) => {
      const s = obj(v, p);
      const services = has(s, 'services', p);
      return {
        state_dir: str(has(s, 'state_dir', p), `${p}.state_dir`),
        status: oneOf(has(s, 'status', p), `${p}.status`, FILE_STATUSES),
        phase: strOrNull(has(s, 'phase', p), `${p}.phase`),
        pid: intOrNull(has(s, 'pid', p), `${p}.pid`),
        started_at: timeOrNull(has(s, 'started_at', p), `${p}.started_at`),
        observed_at: timeOrNull(has(s, 'observed_at', p), `${p}.observed_at`),
        health_stale_after_ms: numOrNull(has(s, 'health_stale_after_ms', p), `${p}.health_stale_after_ms`),
        legacy_daemon_detected: boolOrNull(has(s, 'legacy_daemon_detected', p), `${p}.legacy_daemon_detected`),
        legacy_autostart_detected: boolOrNull(has(s, 'legacy_autostart_detected', p), `${p}.legacy_autostart_detected`),
        legacy_scan_incomplete: boolOrNull(has(s, 'legacy_scan_incomplete', p), `${p}.legacy_scan_incomplete`),
        services: services === null ? null : strList(services, `${p}.services`),
        fault: strOrNull(has(s, 'fault', p), `${p}.fault`),
        blank_reason: blankReasonRequired(s, p),
      };
    }, defects, looseId('state_dir')),
    services: lenientList(has(o, 'services', path), `${path}.services`, (v, p) => {
      const s = obj(v, p);
      const missing = has(s, 'missing', p);
      return {
        state_dir: str(has(s, 'state_dir', p), `${p}.state_dir`),
        service: strOrNull(has(s, 'service', p), `${p}.service`),
        file: str(has(s, 'file', p), `${p}.file`),
        status: oneOf(has(s, 'status', p), `${p}.status`, FILE_STATUSES),
        supervisor: nullableObj(has(s, 'supervisor', p), `${p}.supervisor`, (m, mp) => ({
          pid: intOrNull(has(m, 'pid', mp), `${mp}.pid`),
          running: boolOrNull(has(m, 'running', mp), `${mp}.running`),
          restarts: intOrNull(has(m, 'restarts', mp), `${mp}.restarts`),
          started_at: timeOrNull(has(m, 'started_at', mp), `${mp}.started_at`),
          last_snapshot_at: timeOrNull(has(m, 'last_snapshot_at', mp), `${mp}.last_snapshot_at`),
          observed_at: timeOrNull(has(m, 'observed_at', mp), `${mp}.observed_at`),
          health_stale: boolOrNull(has(m, 'health_stale', mp), `${mp}.health_stale`),
          exit_code: numOrNull(has(m, 'exit_code', mp), `${mp}.exit_code`),
          fault: strOrNull(has(m, 'fault', mp), `${mp}.fault`),
        })),
        lifecycle_state: strOrNull(has(s, 'lifecycle_state', p), `${p}.lifecycle_state`),
        fenced: boolOrNull(has(s, 'fenced', p), `${p}.fenced`),
        fault: strOrNull(has(s, 'fault', p), `${p}.fault`),
        execution_connected: boolOrNull(has(s, 'execution_connected', p), `${p}.execution_connected`),
        broker_truth_healthy: boolOrNull(has(s, 'broker_truth_healthy', p), `${p}.broker_truth_healthy`),
        broker_write_capable: boolOrNull(has(s, 'broker_write_capable', p), `${p}.broker_write_capable`),
        new_risk_blocked: boolOrNull(has(s, 'new_risk_blocked', p), `${p}.new_risk_blocked`),
        dirty_restart: boolOrNull(has(s, 'dirty_restart', p), `${p}.dirty_restart`),
        host_safety_verified: boolOrNull(has(s, 'host_safety_verified', p), `${p}.host_safety_verified`),
        release_identity: strOrNull(has(s, 'release_identity', p), `${p}.release_identity`),
        missing:
          missing === null
            ? null
            : list(missing, `${p}.missing`, (m, mp) => {
                const mo = obj(m, mp);
                return {
                  condition: str(has(mo, 'condition', mp), `${mp}.condition`),
                  reason: strOrNull(opt(mo, 'reason'), `${mp}.reason`),
                  evidence: strOrNull(opt(mo, 'evidence'), `${mp}.evidence`),
                };
              }),
        unacked_frames: numOrNull(has(s, 'unacked_frames', p), `${p}.unacked_frames`),
        clock: nullableObj(has(s, 'clock', p), `${p}.clock`, (c, cp) => ({
          status: strOrNull(has(c, 'status', cp), `${cp}.status`),
          healthy: boolOrNull(has(c, 'healthy', cp), `${cp}.healthy`),
          offset_ns: numOrNull(has(c, 'offset_ns', cp), `${cp}.offset_ns`),
          skew_budget_ns: numOrNull(has(c, 'skew_budget_ns', cp), `${cp}.skew_budget_ns`),
          sync_fault: strOrNull(has(c, 'sync_fault', cp), `${cp}.sync_fault`),
        })),
        blank_reason: blankReasonRequired(s, p),
      };
    }, defects, looseId('file')),
    leases: list(has(o, 'leases', path), `${path}.leases`, (v, p) => {
      const l = obj(v, p);
      const pid = has(l, 'pid', p);
      return {
        state_dir: str(has(l, 'state_dir', p), `${p}.state_dir`),
        db: str(has(l, 'db', p), `${p}.db`),
        writer: str(has(l, 'writer', p), `${p}.writer`),
        pid: typeof pid === 'number' ? pid : str(pid, `${p}.pid`),
        acquired_at: timeOrNull(has(l, 'acquired_at', p), `${p}.acquired_at`),
        heartbeat_at: timeOrNull(has(l, 'heartbeat_at', p), `${p}.heartbeat_at`),
      };
    }),
    generations: list(has(o, 'generations', path), `${path}.generations`, (v, p) => {
      const g = obj(v, p);
      return {
        state_dir: str(has(g, 'state_dir', p), `${p}.state_dir`),
        db: str(has(g, 'db', p), `${p}.db`),
        generation: intOrNull(has(g, 'generation', p), `${p}.generation`),
        expected_generation: num(has(g, 'expected_generation', p), `${p}.expected_generation`),
        status: str(has(g, 'status', p), `${p}.status`),
        blank_reason: blankReasonRequired(g, p),
      };
    }),
    alerts: lenientList(has(o, 'alerts', path), `${path}.alerts`, (v, p) => {
      const a = obj(v, p);
      return {
        state_dir: str(has(a, 'state_dir', p), `${p}.state_dir`),
        alert_id: str(has(a, 'alert_id', p), `${p}.alert_id`),
        severity: str(has(a, 'severity', p), `${p}.severity`),
        state: str(has(a, 'state', p), `${p}.state`),
        incident_id: strOrNull(has(a, 'incident_id', p), `${p}.incident_id`),
        first_seen: timeOrNull(has(a, 'first_seen', p), `${p}.first_seen`),
        last_seen: timeOrNull(has(a, 'last_seen', p), `${p}.last_seen`),
        count: num(has(a, 'count', p), `${p}.count`),
        evidence: has(a, 'evidence', p),
      };
    }, defects, looseId('alert_id')),
    packages: {
      active_revision: intOrNull(has(packages, 'active_revision', `${path}.packages`), `${path}.packages.active_revision`),
      members: list(has(packages, 'members', `${path}.packages`), `${path}.packages.members`, (v, p) => {
        const m = obj(v, p);
        return {
          state_dir: str(has(m, 'state_dir', p), `${p}.state_dir`),
          strategy_id: str(has(m, 'strategy_id', p), `${p}.strategy_id`),
          package_id: str(has(m, 'package_id', p), `${p}.package_id`),
          version: strOrNull(has(m, 'version', p), `${p}.version`),
          runtime_state: str(has(m, 'runtime_state', p), `${p}.runtime_state`),
        };
      }),
      blank_reason: blankReasonRequired(packages, `${path}.packages`),
    },
    gaps: parseGaps(has(o, 'gaps', path), `${path}.gaps`),
    defects,
  };
}

export function parseRuntimeHealth(raw: unknown): RuntimeHealthEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.health, parseHealthData);
}

// ─────────────────────────────── 요청 때 읽는 네 모델(P-02·03·04·05) ───────────────────────────────

export interface RuntimeLaneData {
  market: RuntimeMarket;
  lane: string;
  offset: number;
  limit: number;
  total_count: number;
  rows: CandidateRow[];
  row_defects: ServerDefect[];
  blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimeLaneEnvelope = Envelope<typeof RUNTIME_SCHEMA.lane, RuntimeLaneData>;

export function parseRuntimeLane(raw: unknown): RuntimeLaneEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.lane, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      lane: str(has(o, 'lane', path), `${path}.lane`),
      offset: num(has(o, 'offset', path), `${path}.offset`),
      limit: num(has(o, 'limit', path), `${path}.limit`),
      total_count: num(has(o, 'total_count', path), `${path}.total_count`),
      rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseCandidateRow, defects, looseId('candidate_id')),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      blank_reason: blankReasonRequired(o, path),
      defects,
    };
  });
}

export interface RuntimeCandidateData {
  market: string | null;
  candidate: CandidateRow;
  no_trades: NoTradeRow[];
  tape_links: { run_id: string; link_id: string; parent_link_id: string | null; kind: string; engine_delivery_seq: number }[];
  positions: { position_id: string; account_id: string }[];
  row_defects: ServerDefect[];
  defects: RowDefect[];
}
export type RuntimeCandidateEnvelope = Envelope<typeof RUNTIME_SCHEMA.candidate, RuntimeCandidateData>;

export function parseRuntimeCandidate(raw: unknown): RuntimeCandidateEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.candidate, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    return {
      market: strOrNull(has(o, 'market', path), `${path}.market`),
      candidate: parseCandidateRow(has(o, 'candidate', path), `${path}.candidate`),
      no_trades: lenientList(has(o, 'no_trades', path), `${path}.no_trades`, parseNoTradeRow, defects, looseId('candidate_id')),
      tape_links: list(has(o, 'tape_links', path), `${path}.tape_links`, (v, p) => {
        const l = obj(v, p);
        return {
          run_id: str(has(l, 'run_id', p), `${p}.run_id`),
          link_id: str(has(l, 'link_id', p), `${p}.link_id`),
          parent_link_id: strOrNull(has(l, 'parent_link_id', p), `${p}.parent_link_id`),
          kind: str(has(l, 'kind', p), `${p}.kind`),
          engine_delivery_seq: num(has(l, 'engine_delivery_seq', p), `${p}.engine_delivery_seq`),
        };
      }),
      positions: list(has(o, 'positions', path), `${path}.positions`, (v, p) => {
        const l = obj(v, p);
        return { position_id: str(has(l, 'position_id', p), `${p}.position_id`), account_id: str(has(l, 'account_id', p), `${p}.account_id`) };
      }),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      defects,
    };
  });
}

export interface RuntimePositionData {
  market: string | null;
  position: PositionRow;
  lot_events: { causal_seq: number; fill_id: string; price: string; allocator: unknown }[];
  fills: FillRow[] | null;
  fills_blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimePositionEnvelope = Envelope<typeof RUNTIME_SCHEMA.position, RuntimePositionData>;

export function parseRuntimePosition(raw: unknown): RuntimePositionEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.position, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const fills = has(o, 'fills', path);
    return {
      market: strOrNull(has(o, 'market', path), `${path}.market`),
      position: parsePositionRow(has(o, 'position', path), `${path}.position`),
      lot_events: list(has(o, 'lot_events', path), `${path}.lot_events`, (v, p) => {
        const e = obj(v, p);
        return {
          causal_seq: num(has(e, 'causal_seq', p), `${p}.causal_seq`),
          fill_id: str(has(e, 'fill_id', p), `${p}.fill_id`),
          price: decimal(has(e, 'price', p), `${p}.price`),
          allocator: has(e, 'allocator', p),
        };
      }),
      fills: fills === null ? null : lenientList(fills, `${path}.fills`, parseFillRow, defects, looseId('fill_id')),
      fills_blank_reason: strOrNull(has(o, 'fills_blank_reason', path), `${path}.fills_blank_reason`),
      defects,
    };
  });
}

export interface RuntimeNoTradeData {
  market: RuntimeMarket;
  reason: NoTradeReason | null;
  date: string | null;
  offset: number;
  limit: number;
  total_count: number;
  rows: NoTradeRow[];
  row_defects: ServerDefect[];
  blank_reason: string | null;
  defects: RowDefect[];
}
export type RuntimeNoTradeEnvelope = Envelope<typeof RUNTIME_SCHEMA.noTrade, RuntimeNoTradeData>;

export function parseRuntimeNoTrade(raw: unknown): RuntimeNoTradeEnvelope {
  return parseEnvelope(raw, RUNTIME_SCHEMA.noTrade, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      reason: oneOfOrNull(has(o, 'reason', path), `${path}.reason`, NO_TRADE_REASONS),
      date: dateOrNull(has(o, 'date', path), `${path}.date`),
      offset: num(has(o, 'offset', path), `${path}.offset`),
      limit: num(has(o, 'limit', path), `${path}.limit`),
      total_count: num(has(o, 'total_count', path), `${path}.total_count`),
      rows: lenientList(has(o, 'rows', path), `${path}.rows`, parseNoTradeRow, defects, looseId('candidate_id')),
      row_defects: parseServerDefects(has(o, 'row_defects', path), `${path}.row_defects`),
      blank_reason: blankReasonRequired(o, path),
      defects,
    };
  });
}

/** 요청 때 읽는 네 모델의 주소(쿼리 순서 고정). */
export type RuntimeRequest =
  | { kind: 'lane'; market: RuntimeMarket; lane: string; offset: number; limit: number }
  | { kind: 'candidate'; id: string }
  | { kind: 'position'; id: string }
  | { kind: 'noTrade'; market: RuntimeMarket; reason: NoTradeReason | null; date: string | null; offset: number; limit: number };

export function runtimePath(req: RuntimeRequest): string {
  switch (req.kind) {
    case 'lane':
      return `/api/v1/runtime/lane?${new URLSearchParams({ market: req.market, lane: req.lane, offset: String(req.offset), limit: String(req.limit) })}`;
    case 'candidate':
      return `/api/v1/runtime/candidate?${new URLSearchParams({ id: req.id })}`;
    case 'position':
      return `/api/v1/runtime/position?${new URLSearchParams({ id: req.id })}`;
    case 'noTrade': {
      const q = new URLSearchParams({ market: req.market });
      if (req.reason) q.set('reason', req.reason);
      if (req.date) q.set('date', req.date);
      q.set('offset', String(req.offset));
      q.set('limit', String(req.limit));
      return `/api/v1/runtime/no-trade?${q}`;
    }
  }
}

export type RuntimeDetailEnvelope = RuntimeLaneEnvelope | RuntimeCandidateEnvelope | RuntimePositionEnvelope | RuntimeNoTradeEnvelope;

export function parseRuntimeDetail(kind: RuntimeRequest['kind'], raw: unknown): RuntimeDetailEnvelope {
  switch (kind) {
    case 'lane':
      return parseRuntimeLane(raw);
    case 'candidate':
      return parseRuntimeCandidate(raw);
    case 'position':
      return parseRuntimePosition(raw);
    case 'noTrade':
      return parseRuntimeNoTrade(raw);
  }
}

/** 한 페이지 크기(§16 기본 50 · 상한 200). */
export const RUNTIME_PAGE = 50;

/** P-04 레인 이름(`lanes` 의 역 한 곳) → 요청 `lane` 값. */
export function laneKey(state: CandidateState, detail: string | null): string {
  return detail ? `${state}:${detail}` : state;
}
