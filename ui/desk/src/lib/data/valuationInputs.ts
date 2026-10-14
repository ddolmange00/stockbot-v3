/** Display the backend's exact source receipt. No ratios, scores or recommendations here. */
export type ValuationInput = Record<string, unknown> & { kind: string; field?: string; value: number | null; inputs?: ValuationInput[] };
export type ValuationMetric = { method: string; value: number | null; state: 'OBSERVED' | 'NOT_READY'; reason: string | null; inputs: ValuationInput[] };
export type ValuationInputs = { instrument_id: string; market: 'KR' | 'US'; sha256: string; quote: Record<string, unknown>; metrics: Record<'per' | 'pbr' | 'bps' | 'eps', ValuationMetric> };
const obj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);
const number = (v: unknown): v is number | null => v === null || typeof v === 'number' && Number.isFinite(v);
const text = (v: unknown): v is string => typeof v === 'string' && v.length > 0;
const methods = new Set(['NO_USABLE_INPUT', 'ANNUAL_EPS', 'MARKET_CAP_OVER_ANNUAL_NET_INCOME', 'MARKET_CAP_OVER_BALANCE_EQUITY', 'BALANCE_EQUITY_OVER_LISTED_SHARES', 'INVERSE_REFERENCE_EARNINGS_YIELD', 'INVERSE_REFERENCE_BOOK_TO_PRICE', 'PRICE_OVER_ANNUAL_EPS', 'MARKET_CAP_OVER_COMPACT_TTM_NET_INCOME', 'BOOK_EQUITY_OVER_REFERENCE_SHARES', 'PRICE_OVER_BOOK_PER_SHARE', 'MARKET_CAP_OVER_BOOK_EQUITY', 'TTM_EPS', 'PRICE_OVER_TTM_EPS', 'CONTROLLING_EQUITY_OVER_SHARES']);
/** G4 (8f 63dba594c): figures read from the full statements — kind → the one field it carries. */
const STATEMENT_FIELD: Readonly<Record<string, string>> = { STATEMENTS_TTM_EPS: 'eps', STATEMENTS_EQUITY_CONTROLLING: 'equity_controlling', STATEMENTS_TREASURY_SHARES: 'treasury_shares_common' };
const day = (v: unknown): v is string => typeof v === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(v);

export function parseValuationInputs(valuation: unknown): ValuationInputs | null {
  if (!obj(valuation) || valuation.input_receipt == null) return null;
  const fail: () => never = () => { throw new Error('밸류에이션 입력 근거 형식 또는 판본 불일치'); };
  const wrapper = valuation.input_receipt;
  if (!obj(wrapper) || !text(wrapper.source_utf8) || !text(wrapper.sha256) || !/^[0-9a-f]{64}$/.test(wrapper.sha256)) fail();
  let raw: unknown;
  try { raw = JSON.parse(wrapper.source_utf8 as string); } catch { fail(); }
  // Both projections came from the backend's checksum-verified original bytes. Compare the
  // structure, avoiding JSON key-order differences. SHA is displayed, not verified by UI.
  const equal = (a: unknown, b: unknown): boolean => {
    if (a === b) return true;
    if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((v, i) => equal(v, b[i]));
    if (obj(a) && obj(b)) return Object.keys(a).length === Object.keys(b).length && Object.keys(a).every((k) => Object.hasOwn(b, k) && equal(a[k], b[k]));
    return false;
  };
  if (!obj(raw) || !equal(raw, wrapper.receipt) || raw.schema !== 'valuation_input_receipt.v1' || raw.rule_version !== 'valuation-inputs.v1.native_periods'
    || !text(raw.instrument_id) || !['KR', 'US'].includes(String(raw.market)) || !obj(raw.quote) || !obj(raw.metrics)
    || raw.quote.price !== valuation.price || raw.quote.bar_revision !== valuation.price_revision
    || valuation.fundamentals_revision !== `valuation_inputs:${wrapper.sha256}`) fail();
  const input = (node: unknown, depth = 0): ValuationInput => {
    if (depth > 2 || !obj(node) || !text(node.kind) || !number(node.value)) fail();
    if (node.kind === 'DERIVED_MARKET_CAP') {
      if (node.method !== 'CLOSE_TIMES_LISTED_SHARES' || !Array.isArray(node.inputs)) fail();
      return { ...node, kind: node.kind, value: node.value, inputs: node.inputs.map((v) => input(v, depth + 1)) };
    }
    if (Object.hasOwn(STATEMENT_FIELD, node.kind)) {
      if (node.field !== STATEMENT_FIELD[node.kind] || node.value === null) fail();
      if (node.kind === 'STATEMENTS_TTM_EPS' ? !text(node.label) || !day(node.through) : !day(node.as_of) || !text(node.source)) fail();
      return node as ValuationInput;
    }
    if (!['REFERENCE_COLUMN', 'FINANCIAL_COLUMN'].includes(node.kind) || !text(node.field) || !text(node.source_revision)
      || node.instrument_id !== raw.instrument_id || node.market !== raw.market) fail();
    if (node.kind === 'REFERENCE_COLUMN') {
      if (node.field_as_of != null && (!text(node.field_as_of) || !/^\d{4}-\d{2}-\d{2}$/.test(node.field_as_of))) fail();
      if (node.field_as_of_state === 'SOURCE_REPORTED_REFERENCE_V2' && node.field_as_of == null) fail();
      if (node.shares_basis != null && !['COMMON_LISTED', 'SEC_DILUTED_WAVG', 'SEC_COMMON_OUTSTANDING'].includes(String(node.shares_basis))) fail();
      if (node.shares_basis_state === 'SOURCE_REPORTED_REFERENCE_V2' && node.shares_basis == null) fail();
    }
    if (node.kind === 'FINANCIAL_COLUMN' && (!text(node.period) || !text(node.currency) || typeof node.unit !== 'number' || !Number.isInteger(node.unit) || node.unit <= 0)) fail();
    return node as ValuationInput;
  };
  const metrics = {} as ValuationInputs['metrics'];
  for (const name of ['per', 'pbr', 'bps', 'eps'] as const) {
    const row = raw.metrics[name];
    if (!obj(row) || !number(row.value) || row.value !== valuation[name] || row.state !== (row.value === null ? 'NOT_READY' : 'OBSERVED')
      || !text(row.method) || !methods.has(row.method) || !Array.isArray(row.inputs) || row.reason !== null && typeof row.reason !== 'string') fail();
    metrics[name] = { method: row.method, value: row.value, state: row.state as ValuationMetric['state'], reason: row.reason as string | null,
      inputs: row.inputs.filter((v) => v !== null).map((v) => input(v)) };
  }
  if (metrics.bps.value !== null) {
    // The per-share count read.rs binds to the receipt: the listed shares, less the treasury count retained beside them (G4, KR).
    const [, shares, treasury] = metrics.bps.inputs;
    const less = treasury?.kind === 'STATEMENTS_TREASURY_SHARES';
    const count = less && shares?.value != null && treasury.value != null ? shares.value - treasury.value : shares?.value;
    if (!shares || shares.field !== 'listed_shares' || count !== valuation.shares_outstanding
      || (less ? 'COMMON_LISTED_LESS_TREASURY' : shares.shares_basis ?? shares.source_id) !== valuation.shares_basis) fail();
  } else if (valuation.shares_outstanding != null || valuation.shares_basis != null) fail();
  return { instrument_id: raw.instrument_id, market: raw.market as 'KR' | 'US', sha256: wrapper.sha256, quote: raw.quote, metrics };
}
