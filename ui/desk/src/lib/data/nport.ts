/**
 * 펀드 · ETF 보유(N-PORT) 읽기 모델 가드(plan/UI.md §26 — 8f `stock_analysis::nport_models` 24df1b15d, 계획
 * docs/research/2026-10-15-nport-analysis-models.md). 화면은 계산하지 않는다: 합 · 비율 · 상태 · 집중도 · 흐름은 전부 서버 값이고, 여기는
 * 모양만 확인해 옮긴다.
 * - `Exact {raw, scale, n}` = raw ÷ 10^scale(정규화된 정확한 수), raw 가 null 이면 숫자가 하나도 없었음(n = 숫자였던 보유 행 수).
 *   raw 는 2^53 을 넘을 수 있다(N-PORT 가 소수 9–12 자리로 적은 값 하나 — 8f 10-15). 화면은 자리만 옮겨 네 자리 안팎으로 보이므로 수 ·
 *   숫자 문자열 둘 다 읽고 그 이상의 정밀도를 쓰지 않는다(계산 없음 — 합 · 비율은 서버 값).
 * - `Measured` = `{value}` 또는 `{missing, detail}` — 0–1 비율과 `*_pct`(이미 퍼센트)를 섞지 않는다(§26.0).
 * - null 칸은 옆의 `<칸>_blank_reason` 이 까닭을 말한다(SB-52 `{code, text}` — 응답 입구 `normalizeReasons` 에서 이미 문장). 사유는
 *   칸이 null 일 때만 있고, null 인데 사유가 없거나 값이 있는데 사유가 있으면 계약 위반(짐작하지 않고 멈춘다). 보유 비중
 *   `weight_pct` 는 정확한 수의 raw 가 null 일 때 `weight_pct_blank_reason`(빠진 보유 · 숫자 아님). 그 밖의 정확한 수의 raw null 은
 *   n(숫자였던 행 수)이 까닭이다.
 * - 국장은 같은 스키마 이름에 `market: "KR"` 로 온다(원천 = KIS ETF 구성종목, 들어오기 전에는 화면이 요청하지 않는다).
 */
import { fail, has, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, type Envelope, type Obj } from './guard';

export const NPORT_SCHEMA = {
  holders: 'ui.nport_stock_holders.v1',
  fund: 'ui.nport_fund.v1',
  overlap: 'ui.nport_fund_overlap.v1',
  sector: 'ui.nport_sector_flow.v1',
} as const;

const MARKETS = ['KR', 'US'] as const;
export const FUND_STATUSES = ['NEW', 'ADDED', 'CUT', 'UNCHANGED', 'EXITED', 'FIRST_SEEN'] as const;
export type FundStatus = (typeof FUND_STATUSES)[number];

/** 정확한 수(합) — 값 = raw ÷ 10^scale. 숫자가 없었으면 raw = null. */
export interface Exact {
  raw: number | null;
  scale: number;
  n: number;
}

/** 합이 아닌 사실 하나. */
export interface Scaled {
  raw: number;
  scale: number;
}

export interface Missing {
  missing: string;
  detail: string;
}

/** 값 또는 없는 까닭. */
export type Measured<T> = { value: T; missing: null; detail: null } | { value: null; missing: string; detail: string };

export interface CoverageGap {
  data_set: string;
  affects_report_dates_through: string;
}

export interface ChangeCounts {
  new: number;
  added: number;
  cut: number;
  unchanged: number;
  exited: number;
  first_seen: number;
}

// ─────────────────────────────── 공통 부품 ───────────────────────────────

function int(value: unknown, path: string): number {
  const n = num(value, path);
  if (!Number.isInteger(n)) fail(path, '정수', value);
  return n;
}

/** 정확한 수의 정수부(raw) — JSON 수 또는 정수 문자열(2^53 을 넘는 값). 표시용 double 로만 옮긴다. */
function rawInt(value: unknown, path: string): number {
  if (typeof value === 'string') {
    if (!/^-?\d+$/.test(value)) fail(path, '정수 문자열', value);
    return Number(value);
  }
  return int(value, path);
}

export function parseExact(value: unknown, path: string): Exact {
  const o = obj(value, path);
  const raw = has(o, 'raw', path);
  return {
    raw: raw === null ? null : rawInt(raw, `${path}.raw`),
    scale: int(has(o, 'scale', path), `${path}.scale`),
    n: int(has(o, 'n', path), `${path}.n`),
  };
}

function parseScaled(value: unknown, path: string): Scaled {
  const o = obj(value, path);
  return { raw: rawInt(has(o, 'raw', path), `${path}.raw`), scale: int(has(o, 'scale', path), `${path}.scale`) };
}

/** `{value}` · `{missing, detail}` — 둘 다 아니거나 둘 다면 계약 위반. */
function parseMeasured<T>(value: unknown, path: string, parseValue: (v: unknown, p: string) => T): Measured<T> {
  const o = obj(value, path);
  const hasValue = Object.hasOwn(o, 'value');
  const hasMissing = Object.hasOwn(o, 'missing');
  if (hasValue === hasMissing) fail(path, '{value} 또는 {missing, detail}', value);
  if (hasValue) return { value: parseValue(o.value, `${path}.value`), missing: null, detail: null };
  return { value: null, missing: str(o.missing, `${path}.missing`), detail: str(has(o, 'detail', path), `${path}.detail`) };
}

const ratio = (v: unknown, p: string) => num(v, p);

function parseGaps(value: unknown, path: string): CoverageGap[] {
  return list(value, path, (g, p) => {
    const o = obj(g, p);
    return { data_set: str(has(o, 'data_set', p), `${p}.data_set`), affects_report_dates_through: str(has(o, 'affects_report_dates_through', p), `${p}.affects_report_dates_through`) };
  });
}

function parseChanges(value: unknown, path: string): ChangeCounts {
  const o = obj(value, path);
  const n = (k: keyof ChangeCounts) => int(has(o, k, path), `${path}.${k}`);
  return { new: n('new'), added: n('added'), cut: n('cut'), unchanged: n('unchanged'), exited: n('exited'), first_seen: n('first_seen') };
}

/**
 * 칸 `key` 의 빈 사유(`<key>_blank_reason`, 이미 문장) — 칸이 null(`isNull`)이면 비지 않은 문장이어야 하고, 값이 있으면 없거나 null 이어야
 * 한다. 어긋나면 계약 위반.
 */
function blankReason(o: Obj, key: string, isNull: boolean, path: string): string | null {
  const field = `${key}_blank_reason`;
  const why = opt(o, field);
  if (isNull) {
    if (typeof why !== 'string' || why.trim() === '') fail(`${path}.${field}`, `${key} 가 비어 있는 까닭(사유)`, why);
    return why;
  }
  if (why !== null) fail(`${path}.${field}`, `${key} 에 값이 있으면 사유 없음`, why);
  return null;
}

/** null 일 수 있는 문자열 칸과 그 빈 사유. */
function strWhy(o: Obj, key: string, path: string): { value: string | null; why: string | null } {
  const value = strOrNull(has(o, key, path), `${path}.${key}`);
  return { value, why: blankReason(o, key, value === null, path) };
}

function parseMissing(value: unknown, path: string): Missing | null {
  if (value === null) return null;
  const o = obj(value, path);
  return { missing: str(has(o, 'missing', path), `${path}.missing`), detail: str(has(o, 'detail', path), `${path}.detail`) };
}

/** 모델 자신의 `schema` 칸이 봉투와 같은가(서버가 모델 구조체를 그대로 data 로 싣는다). */
function sameSchema(o: Obj, path: string, schema: string): void {
  const own = opt(o, 'schema');
  if (own !== undefined && own !== schema) fail(`${path}.schema`, `"${schema}"`, own);
}

// ─────────────────────────────── ui.nport_stock_holders.v1 ───────────────────────────────

export interface NportPosition {
  report_date: string;
  filing_date: string | null;
  /** filing_date 가 null 인 까닭(문장). */
  filing_date_blank_reason: string | null;
  available_at_ns: number;
  accession: string;
  shares: Exact;
  value_usd: Exact;
  holdings_n: number;
}

export interface FundPosition {
  holder_key: string;
  holder_name: string | null;
  holder_name_blank_reason: string | null;
  fund_instrument_id: string | null;
  /** 시리즈가 펀드 종목에 연결되지 않은 까닭(뮤추얼펀드 대부분). */
  fund_instrument_id_blank_reason: string | null;
  /** 링크용 표시 심볼(심볼 마스터, 미판정이면 null). */
  ticker: string | null;
  ticker_blank_reason: string | null;
  status: FundStatus;
  current: NportPosition | null;
  /** 빠짐(EXITED) — 최신 보고에 없음. */
  current_blank_reason: string | null;
  previous: NportPosition | null;
  /** 새로(NEW, 직전 보고에 없던 보유) · 처음 보임(FIRST_SEEN, 직전 보고 없음) — 서로 다른 문장. */
  previous_blank_reason: string | null;
  /** 직전 보고가 있을 때만. */
  shares_change: Exact | null;
  shares_change_blank_reason: string | null;
  /** 0–1. */
  pct_of_outstanding: Measured<number>;
  /** 0–1(가치 ÷ 순자산). */
  weight_in_fund: Measured<number>;
}

export interface SharesOutstanding {
  value: Scaled;
  /** SEC_COMMON_OUTSTANDING · SEC_DILUTED_WAVG · COMMON_LISTED · UNDECLARED. */
  basis: string;
  as_of: string;
  /** SHARES_AS_OF(그 수의 기준일) · OBSERVED_ON(관측일). */
  as_of_kind: string;
  available_at_ns: number;
}

export interface StockHoldersData {
  market: (typeof MARKETS)[number];
  instrument_id: string;
  as_of_ns: number;
  lag: string;
  coverage_gaps: CoverageGap[];
  shares_outstanding: SharesOutstanding | Missing;
  summary: {
    holders: number;
    shares: Exact;
    value_usd: Exact;
    pct_of_outstanding: Measured<number>;
    top10_share: Measured<number>;
    hhi: Measured<number>;
    report_dates: { from: string; to: string } | null;
    report_dates_blank_reason: string | null;
    latest_available_at_ns: number;
    changes: ChangeCounts;
    net_shares_change: Exact;
  };
  funds_total: number;
  funds: FundPosition[];
  by_report_month: { report_month: string; holders: number; shares: Exact; value_usd: Exact }[];
}

function parsePosition(value: unknown, path: string): NportPosition | null {
  if (value === null) return null;
  const o = obj(value, path);
  const filed = strWhy(o, 'filing_date', path);
  return {
    report_date: str(has(o, 'report_date', path), `${path}.report_date`),
    filing_date: filed.value,
    filing_date_blank_reason: filed.why,
    available_at_ns: num(has(o, 'available_at_ns', path), `${path}.available_at_ns`),
    accession: str(has(o, 'accession', path), `${path}.accession`),
    shares: parseExact(has(o, 'shares', path), `${path}.shares`),
    value_usd: parseExact(has(o, 'value_usd', path), `${path}.value_usd`),
    holdings_n: int(has(o, 'holdings_n', path), `${path}.holdings_n`),
  };
}

function parseSharesOutstanding(value: unknown, path: string): SharesOutstanding | Missing {
  const o = obj(value, path);
  if (Object.hasOwn(o, 'missing')) return parseMissing(o, path) as Missing;
  return {
    value: parseScaled(has(o, 'value', path), `${path}.value`),
    basis: str(has(o, 'basis', path), `${path}.basis`),
    as_of: str(has(o, 'as_of', path), `${path}.as_of`),
    as_of_kind: str(has(o, 'as_of_kind', path), `${path}.as_of_kind`),
    available_at_ns: num(has(o, 'available_at_ns', path), `${path}.available_at_ns`),
  };
}

function parseStockHoldersData(value: unknown, path: string): StockHoldersData {
  const o = obj(value, path);
  sameSchema(o, path, NPORT_SCHEMA.holders);
  const s = obj(has(o, 'summary', path), `${path}.summary`);
  const sp = `${path}.summary`;
  const dates = has(s, 'report_dates', sp);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    as_of_ns: num(has(o, 'as_of_ns', path), `${path}.as_of_ns`),
    lag: str(has(o, 'lag', path), `${path}.lag`),
    coverage_gaps: parseGaps(has(o, 'coverage_gaps', path), `${path}.coverage_gaps`),
    shares_outstanding: parseSharesOutstanding(has(o, 'shares_outstanding', path), `${path}.shares_outstanding`),
    summary: {
      holders: int(has(s, 'holders', sp), `${sp}.holders`),
      shares: parseExact(has(s, 'shares', sp), `${sp}.shares`),
      value_usd: parseExact(has(s, 'value_usd', sp), `${sp}.value_usd`),
      pct_of_outstanding: parseMeasured(has(s, 'pct_of_outstanding', sp), `${sp}.pct_of_outstanding`, ratio),
      top10_share: parseMeasured(has(s, 'top10_share', sp), `${sp}.top10_share`, ratio),
      hhi: parseMeasured(has(s, 'hhi', sp), `${sp}.hhi`, int),
      report_dates:
        dates === null
          ? null
          : (() => {
              const d = obj(dates, `${sp}.report_dates`);
              return { from: str(has(d, 'from', `${sp}.report_dates`), `${sp}.report_dates.from`), to: str(has(d, 'to', `${sp}.report_dates`), `${sp}.report_dates.to`) };
            })(),
      report_dates_blank_reason: blankReason(s, 'report_dates', dates === null, sp),
      latest_available_at_ns: num(has(s, 'latest_available_at_ns', sp), `${sp}.latest_available_at_ns`),
      changes: parseChanges(has(s, 'changes', sp), `${sp}.changes`),
      net_shares_change: parseExact(has(s, 'net_shares_change', sp), `${sp}.net_shares_change`),
    },
    funds_total: int(has(o, 'funds_total', path), `${path}.funds_total`),
    funds: list(has(o, 'funds', path), `${path}.funds`, (f, p) => {
      const fo = obj(f, p);
      const change = has(fo, 'shares_change', p);
      const name = strWhy(fo, 'holder_name', p);
      const fund = strWhy(fo, 'fund_instrument_id', p);
      const ticker = strWhy(fo, 'ticker', p);
      const current = parsePosition(has(fo, 'current', p), `${p}.current`);
      const previous = parsePosition(has(fo, 'previous', p), `${p}.previous`);
      return {
        holder_key: str(has(fo, 'holder_key', p), `${p}.holder_key`),
        holder_name: name.value,
        holder_name_blank_reason: name.why,
        fund_instrument_id: fund.value,
        fund_instrument_id_blank_reason: fund.why,
        ticker: ticker.value,
        ticker_blank_reason: ticker.why,
        status: oneOf(has(fo, 'status', p), `${p}.status`, FUND_STATUSES),
        current,
        current_blank_reason: blankReason(fo, 'current', current === null, p),
        previous,
        previous_blank_reason: blankReason(fo, 'previous', previous === null, p),
        shares_change: change === null ? null : parseExact(change, `${p}.shares_change`),
        shares_change_blank_reason: blankReason(fo, 'shares_change', change === null, p),
        pct_of_outstanding: parseMeasured(has(fo, 'pct_of_outstanding', p), `${p}.pct_of_outstanding`, ratio),
        weight_in_fund: parseMeasured(has(fo, 'weight_in_fund', p), `${p}.weight_in_fund`, ratio),
      };
    }),
    by_report_month: list(has(o, 'by_report_month', path), `${path}.by_report_month`, (m, p) => {
      const mo = obj(m, p);
      return {
        report_month: str(has(mo, 'report_month', p), `${p}.report_month`),
        holders: int(has(mo, 'holders', p), `${p}.holders`),
        shares: parseExact(has(mo, 'shares', p), `${p}.shares`),
        value_usd: parseExact(has(mo, 'value_usd', p), `${p}.value_usd`),
      };
    }),
  };
}

export type StockHoldersEnvelope = Envelope<typeof NPORT_SCHEMA.holders, StockHoldersData>;

export function parseStockHolders(raw: unknown): StockHoldersEnvelope {
  return parseEnvelope(raw, NPORT_SCHEMA.holders, parseStockHoldersData);
}

// ─────────────────────────────── ui.nport_fund.v1 · ui.nport_fund_overlap.v1 ───────────────────────────────

export interface ReportRef {
  report_date: string;
  filing_date: string | null;
  filing_date_blank_reason: string | null;
  available_at_ns: number;
  accession: string;
  net_assets_usd: Measured<Scaled>;
}

export interface FundHolding {
  key: string;
  instrument_id: string | null;
  /** 종목 id 가 없는 까닭 — 주식 아닌 자산(채권 · 대출 …, 해당 없음) 또는 발행사 식별자 미해석(서로 다른 문장). */
  instrument_id_blank_reason: string | null;
  ticker: string | null;
  ticker_blank_reason: string | null;
  issuer_name: string | null;
  issuer_name_blank_reason: string | null;
  /** 순자산 대비 %(이미 퍼센트). 빠진 행은 raw = null. */
  weight_pct: Exact;
  /** weight_pct.raw 가 null 인 까닭(빠진 보유 · 숫자 아님). */
  weight_pct_blank_reason: string | null;
  weight_pct_previous: Exact | null;
  /** 새로(직전 보고에 없던 보유) · 처음 보임(이 펀드의 직전 보고 없음). */
  weight_pct_previous_blank_reason: string | null;
  value_usd: Exact;
  /** 잔고(unit 단위 — NS = 주식 수). */
  shares: Exact;
  unit: string | null;
  unit_blank_reason: string | null;
  asset_cat: string | null;
  asset_cat_blank_reason: string | null;
  status: FundStatus;
}

export interface FundViewData {
  market: (typeof MARKETS)[number];
  fund_instrument_id: string;
  ticker: string | null;
  ticker_blank_reason: string | null;
  holder_key: string | null;
  holder_key_blank_reason: string | null;
  holder_name: string | null;
  holder_name_blank_reason: string | null;
  as_of_ns: number;
  lag: string;
  report: ReportRef | null;
  report_blank_reason: string | null;
  previous_report: ReportRef | null;
  previous_report_blank_reason: string | null;
  holdings_n: number;
  top: FundHolding[];
  top_weight_sum_pct: Exact;
  changes: ChangeCounts;
  movers: FundHolding[];
  missing: Missing | null;
}

function parseReportRef(value: unknown, path: string): ReportRef | null {
  if (value === null) return null;
  const o = obj(value, path);
  const filed = strWhy(o, 'filing_date', path);
  return {
    report_date: str(has(o, 'report_date', path), `${path}.report_date`),
    filing_date: filed.value,
    filing_date_blank_reason: filed.why,
    available_at_ns: num(has(o, 'available_at_ns', path), `${path}.available_at_ns`),
    accession: str(has(o, 'accession', path), `${path}.accession`),
    net_assets_usd: parseMeasured(has(o, 'net_assets_usd', path), `${path}.net_assets_usd`, parseScaled),
  };
}

function parseHolding(value: unknown, path: string): FundHolding {
  const o = obj(value, path);
  const prev = has(o, 'weight_pct_previous', path);
  const id = strWhy(o, 'instrument_id', path);
  const ticker = strWhy(o, 'ticker', path);
  const issuer = strWhy(o, 'issuer_name', path);
  const unit = strWhy(o, 'unit', path);
  const cat = strWhy(o, 'asset_cat', path);
  const weight = parseExact(has(o, 'weight_pct', path), `${path}.weight_pct`);
  return {
    key: str(has(o, 'key', path), `${path}.key`),
    instrument_id: id.value,
    instrument_id_blank_reason: id.why,
    ticker: ticker.value,
    ticker_blank_reason: ticker.why,
    issuer_name: issuer.value,
    issuer_name_blank_reason: issuer.why,
    weight_pct: weight,
    weight_pct_blank_reason: blankReason(o, 'weight_pct', weight.raw === null, path),
    weight_pct_previous: prev === null ? null : parseExact(prev, `${path}.weight_pct_previous`),
    weight_pct_previous_blank_reason: blankReason(o, 'weight_pct_previous', prev === null, path),
    value_usd: parseExact(has(o, 'value_usd', path), `${path}.value_usd`),
    shares: parseExact(has(o, 'shares', path), `${path}.shares`),
    unit: unit.value,
    unit_blank_reason: unit.why,
    asset_cat: cat.value,
    asset_cat_blank_reason: cat.why,
    status: oneOf(has(o, 'status', path), `${path}.status`, FUND_STATUSES),
  };
}

function parseFundViewData(value: unknown, path: string): FundViewData {
  const o = obj(value, path);
  sameSchema(o, path, NPORT_SCHEMA.fund);
  const ticker = strWhy(o, 'ticker', path);
  const key = strWhy(o, 'holder_key', path);
  const name = strWhy(o, 'holder_name', path);
  const report = parseReportRef(has(o, 'report', path), `${path}.report`);
  const previous = parseReportRef(has(o, 'previous_report', path), `${path}.previous_report`);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    fund_instrument_id: str(has(o, 'fund_instrument_id', path), `${path}.fund_instrument_id`),
    ticker: ticker.value,
    ticker_blank_reason: ticker.why,
    holder_key: key.value,
    holder_key_blank_reason: key.why,
    holder_name: name.value,
    holder_name_blank_reason: name.why,
    as_of_ns: num(has(o, 'as_of_ns', path), `${path}.as_of_ns`),
    lag: str(has(o, 'lag', path), `${path}.lag`),
    report,
    report_blank_reason: blankReason(o, 'report', report === null, path),
    previous_report: previous,
    previous_report_blank_reason: blankReason(o, 'previous_report', previous === null, path),
    holdings_n: int(has(o, 'holdings_n', path), `${path}.holdings_n`),
    top: list(has(o, 'top', path), `${path}.top`, parseHolding),
    top_weight_sum_pct: parseExact(has(o, 'top_weight_sum_pct', path), `${path}.top_weight_sum_pct`),
    changes: parseChanges(has(o, 'changes', path), `${path}.changes`),
    movers: list(has(o, 'movers', path), `${path}.movers`, parseHolding),
    missing: parseMissing(has(o, 'missing', path), `${path}.missing`),
  };
}

export type FundViewEnvelope = Envelope<typeof NPORT_SCHEMA.fund, FundViewData>;

export function parseFundView(raw: unknown): FundViewEnvelope {
  return parseEnvelope(raw, NPORT_SCHEMA.fund, parseFundViewData);
}

export interface OverlapSide {
  fund_instrument_id: string;
  ticker: string | null;
  ticker_blank_reason: string | null;
  holder_name: string | null;
  holder_name_blank_reason: string | null;
  report: ReportRef | null;
  report_blank_reason: string | null;
  long_holdings_n: number;
}

export interface OverlapRow {
  key: string;
  instrument_id: string | null;
  instrument_id_blank_reason: string | null;
  ticker: string | null;
  ticker_blank_reason: string | null;
  issuer_name: string | null;
  issuer_name_blank_reason: string | null;
  weight_a: Exact;
  weight_b: Exact;
}

export interface OverlapData {
  market: (typeof MARKETS)[number];
  as_of_ns: number;
  a: OverlapSide;
  b: OverlapSide;
  /** Σ min(비중 A, 비중 B) — 퍼센트(정확). 공통 보유가 없으면 `NO_COMMON_HOLDINGS`(겹치는 보유 0건). */
  weighted_overlap_pct: Measured<Exact>;
  /** 공통 보유 수 ÷ min(보유 수 A, B) — 0–1. */
  count_overlap: Measured<number>;
  common_n: number;
  common: OverlapRow[];
}

function parseSide(value: unknown, path: string): OverlapSide {
  const o = obj(value, path);
  const ticker = strWhy(o, 'ticker', path);
  const name = strWhy(o, 'holder_name', path);
  const report = parseReportRef(has(o, 'report', path), `${path}.report`);
  return {
    fund_instrument_id: str(has(o, 'fund_instrument_id', path), `${path}.fund_instrument_id`),
    ticker: ticker.value,
    ticker_blank_reason: ticker.why,
    holder_name: name.value,
    holder_name_blank_reason: name.why,
    report,
    report_blank_reason: blankReason(o, 'report', report === null, path),
    long_holdings_n: int(has(o, 'long_holdings_n', path), `${path}.long_holdings_n`),
  };
}

function parseOverlapData(value: unknown, path: string): OverlapData {
  const o = obj(value, path);
  sameSchema(o, path, NPORT_SCHEMA.overlap);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    as_of_ns: num(has(o, 'as_of_ns', path), `${path}.as_of_ns`),
    a: parseSide(has(o, 'a', path), `${path}.a`),
    b: parseSide(has(o, 'b', path), `${path}.b`),
    weighted_overlap_pct: parseMeasured(has(o, 'weighted_overlap_pct', path), `${path}.weighted_overlap_pct`, parseExact),
    count_overlap: parseMeasured(has(o, 'count_overlap', path), `${path}.count_overlap`, ratio),
    common_n: int(has(o, 'common_n', path), `${path}.common_n`),
    common: list(has(o, 'common', path), `${path}.common`, (c, p): OverlapRow => {
      const co = obj(c, p);
      const id = strWhy(co, 'instrument_id', p);
      const ticker = strWhy(co, 'ticker', p);
      const issuer = strWhy(co, 'issuer_name', p);
      return {
        key: str(has(co, 'key', p), `${p}.key`),
        instrument_id: id.value,
        instrument_id_blank_reason: id.why,
        ticker: ticker.value,
        ticker_blank_reason: ticker.why,
        issuer_name: issuer.value,
        issuer_name_blank_reason: issuer.why,
        weight_a: parseExact(has(co, 'weight_a', p), `${p}.weight_a`),
        weight_b: parseExact(has(co, 'weight_b', p), `${p}.weight_b`),
      };
    }),
  };
}

export type OverlapEnvelope = Envelope<typeof NPORT_SCHEMA.overlap, OverlapData>;

export function parseOverlap(raw: unknown): OverlapEnvelope {
  return parseEnvelope(raw, NPORT_SCHEMA.overlap, parseOverlapData);
}

// ─────────────────────────────── ui.nport_sector_flow.v1 ───────────────────────────────
// 8f stock_analysis::nport_sector(6fbf07a96 · 계획 §3 049e9b37f) — N-PORT 실행 뒤 한 번 계산해 분석 레이크에 둔 섹터 × 보고분기 표.
// 계열마다 `quarters[]` 와 같은 순서 · 같은 수의 점(그 분기에 없는 섹터는 value_usd raw null · holders 0) — 어긋나면 계약 위반.
// 섹터 순서 = 가장 늦은 분기의 가치 큰 순(서버). 계산이 없으면 `missing`(NO_SECTOR_COMPUTATION) 과 빈 목록.

export interface SectorPoint {
  quarter: string;
  /** 그 분기 섹터 가치 합 — 그 분기에 섹터가 없으면 raw null. */
  value_usd: Exact;
  /** 섹터가 정해진 전체 가치 대비 0–1. */
  share: Measured<number>;
  /** 직전 분기 대비 비중 차(0–1 단위). */
  share_change: Measured<number>;
  holders: number;
  instruments: number;
  value_change: Measured<Exact>;
  /** 가격 효과 뺀 순매수(달러). */
  flow_usd: Measured<number>;
  /** 흐름 ÷ 패널의 직전 분기 섹터 가치(0–1 단위). */
  flow_pct: Measured<number>;
  /** 두 분기 중 한쪽에서라도 이 섹터를 든 패널 펀드 수. */
  panel_funds: number;
  /** 값을 매기지 못한 패널 위치(펀드 × 종목) 수. */
  unpriced: number;
  /** ticker 가 null 이면 ticker_blank_reason(심볼 마스터에 미국 티커 없음). */
  drivers: { instrument_id: string; ticker: string | null; ticker_blank_reason: string | null; flow_usd: number; shares_change: number }[];
}

export interface QuarterInfo {
  quarter: string;
  /** 그 분기에 산 보고가 있는 펀드 수. */
  funds: number;
  /** 그중 직전 분기에도 보고한 펀드(패널) 수 — 첫 분기는 0. */
  panel_funds: number;
  /** 보고 창이 아직 공개 자료로 다 덮이지 않음(펀드가 더 늘어난다). */
  in_progress: boolean;
}

export interface SectorFlowData {
  market: (typeof MARKETS)[number];
  as_of_ns: number;
  /** 읽은 계산(그 지식 순간의 UTC 날 · 공개 순간 · 읽은 기여 파티션 — 출처 문장) — 계산이 없으면 null. */
  computed: { computed_on: string; available_at_ns: number; source_revision: string } | null;
  computed_blank_reason: string | null;
  lag: string;
  coverage_gaps: CoverageGap[];
  /** 섹터 분류표(손으로 올리는 판, PIT 아님) — 계산이 없으면 null. */
  taxonomy: { file: string; version: string } | null;
  taxonomy_blank_reason: string | null;
  price_basis: string;
  price_basis_text: string;
  quarters: QuarterInfo[];
  sectors: { sector: string; name: string; points: SectorPoint[] }[];
  unmapped: { quarter: string; value_usd: Exact; instruments: number }[];
  /** 보일 것이 없는 까닭(NO_SECTOR_COMPUTATION). */
  missing: Missing | null;
}

function parseSectorFlowData(value: unknown, path: string): SectorFlowData {
  const o = obj(value, path);
  sameSchema(o, path, NPORT_SCHEMA.sector);
  const computed = has(o, 'computed', path);
  const taxonomy = has(o, 'taxonomy', path);
  const quarters = list(has(o, 'quarters', path), `${path}.quarters`, (q, p) => {
    const qo = obj(q, p);
    const progress = has(qo, 'in_progress', p);
    if (typeof progress !== 'boolean') fail(`${p}.in_progress`, '불리언', progress);
    return {
      quarter: str(has(qo, 'quarter', p), `${p}.quarter`),
      funds: int(has(qo, 'funds', p), `${p}.funds`),
      panel_funds: int(has(qo, 'panel_funds', p), `${p}.panel_funds`),
      in_progress: progress,
    };
  });
  const order = quarters.map((q) => q.quarter);
  return {
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    as_of_ns: num(has(o, 'as_of_ns', path), `${path}.as_of_ns`),
    computed:
      computed === null
        ? null
        : (() => {
            const c = obj(computed, `${path}.computed`);
            const cp = `${path}.computed`;
            return { computed_on: str(has(c, 'computed_on', cp), `${cp}.computed_on`), available_at_ns: num(has(c, 'available_at_ns', cp), `${cp}.available_at_ns`), source_revision: str(has(c, 'source_revision', cp), `${cp}.source_revision`) };
          })(),
    computed_blank_reason: blankReason(o, 'computed', computed === null, path),
    lag: str(has(o, 'lag', path), `${path}.lag`),
    coverage_gaps: parseGaps(has(o, 'coverage_gaps', path), `${path}.coverage_gaps`),
    taxonomy:
      taxonomy === null
        ? null
        : (() => {
            const t = obj(taxonomy, `${path}.taxonomy`);
            return { file: str(has(t, 'file', `${path}.taxonomy`), `${path}.taxonomy.file`), version: str(has(t, 'version', `${path}.taxonomy`), `${path}.taxonomy.version`) };
          })(),
    taxonomy_blank_reason: blankReason(o, 'taxonomy', taxonomy === null, path),
    price_basis: str(has(o, 'price_basis', path), `${path}.price_basis`),
    price_basis_text: str(has(o, 'price_basis_text', path), `${path}.price_basis_text`),
    quarters,
    sectors: list(has(o, 'sectors', path), `${path}.sectors`, (s, p) => {
      const so = obj(s, p);
      const points = list(has(so, 'points', p), `${p}.points`, (pt, pp) => {
        const po = obj(pt, pp);
        return {
          quarter: str(has(po, 'quarter', pp), `${pp}.quarter`),
          value_usd: parseExact(has(po, 'value_usd', pp), `${pp}.value_usd`),
          share: parseMeasured(has(po, 'share', pp), `${pp}.share`, ratio),
          share_change: parseMeasured(has(po, 'share_change', pp), `${pp}.share_change`, ratio),
          holders: int(has(po, 'holders', pp), `${pp}.holders`),
          instruments: int(has(po, 'instruments', pp), `${pp}.instruments`),
          value_change: parseMeasured(has(po, 'value_change', pp), `${pp}.value_change`, parseExact),
          flow_usd: parseMeasured(has(po, 'flow_usd', pp), `${pp}.flow_usd`, ratio),
          flow_pct: parseMeasured(has(po, 'flow_pct', pp), `${pp}.flow_pct`, ratio),
          panel_funds: int(has(po, 'panel_funds', pp), `${pp}.panel_funds`),
          unpriced: int(has(po, 'unpriced', pp), `${pp}.unpriced`),
          drivers: list(has(po, 'drivers', pp), `${pp}.drivers`, (d, dp) => {
            const dobj = obj(d, dp);
            const ticker = strWhy(dobj, 'ticker', dp);
            return {
              instrument_id: str(has(dobj, 'instrument_id', dp), `${dp}.instrument_id`),
              ticker: ticker.value,
              ticker_blank_reason: ticker.why,
              flow_usd: num(has(dobj, 'flow_usd', dp), `${dp}.flow_usd`),
              shares_change: num(has(dobj, 'shares_change', dp), `${dp}.shares_change`),
            };
          }),
        };
      });
      // 8f: 계열마다 분기마다 점 하나, quarters 와 같은 순서 — 화면이 맞춰 끼우지 않는다.
      const got = points.map((x) => x.quarter);
      if (got.length !== order.length || got.some((q, i) => q !== order[i])) fail(`${p}.points`, `분기 ${order.join(',')} 순서의 점`, got.join(','));
      return { sector: str(has(so, 'sector', p), `${p}.sector`), name: str(has(so, 'name', p), `${p}.name`), points };
    }),
    unmapped: list(has(o, 'unmapped', path), `${path}.unmapped`, (u, p) => {
      const uo = obj(u, p);
      return { quarter: str(has(uo, 'quarter', p), `${p}.quarter`), value_usd: parseExact(has(uo, 'value_usd', p), `${p}.value_usd`), instruments: int(has(uo, 'instruments', p), `${p}.instruments`) };
    }),
    missing: parseMissing(has(o, 'missing', path), `${path}.missing`),
  };
}

export type NportSectorFlowEnvelope = Envelope<typeof NPORT_SCHEMA.sector, SectorFlowData>;

export function parseNportSectorFlow(raw: unknown): NportSectorFlowEnvelope {
  return parseEnvelope(raw, NPORT_SCHEMA.sector, parseSectorFlowData);
}

/** `ui.nport_sector_flow.v1` 주소(8f — 시장 하나, 계산해 둔 표를 읽는다). */
export function sectorFlowPath(market: 'KR' | 'US'): string {
  return `/api/v1/atlas/fund-positioning?market=${market}`;
}

// ─────────────────────────────── 값 읽기(표시만) ───────────────────────────────

/** 정확한 수의 값(자리만 옮김) — 숫자가 없었으면 null. */
export function exactValue(e: Exact | null | undefined): number | null {
  return e && e.raw !== null ? e.raw / 10 ** e.scale : null;
}

export function scaledValue(s: Scaled): number {
  return s.raw / 10 ** s.scale;
}

/** 없는 값의 까닭이 있는 쪽. */
export function isMissing(v: SharesOutstanding | Missing): v is Missing {
  return Object.hasOwn(v, 'missing');
}
