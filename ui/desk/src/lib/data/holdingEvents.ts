/**
 * `ui.runtime_holding_events.v1` — Rust Shadow 러너가 지금 보유한 종목에 걸린 일정(STR-9) 타입과 런타임 가드.
 * 생산자 = `stock-surface` `GET /api/v1/runtime/holding-events?market=KR|US`(요청 때 판독 — `surface_http/runtime/holding_events.rs`,
 * 결합 규칙 `legacy_import/desk_projection/holdings.rs`).
 *
 * 규칙(§16 가드와 같다)
 * - 보유는 러너가 서비스 중일 때만 읽힌다. 아니면 `holdings`·`symbols` 가 null + `holdings_status`(RUNTIME_NOT_SERVING ·
 *   RUNTIME_UNREADABLE · NO_ACCOUNT · NOT_CONFIGURED) + 사유 — 가드는 null 을 빈 목록("보유 없음")으로 바꾸지 않는다.
 * - 축 다섯(배당락 · 관리종목 · 거래정지 · 실적일 · 재평가 기한)은 서버가 정한 상태와 사유 그대로. 행을 모르면 `rows: null`.
 * - 실적 행의 `basis`(pattern = 과거 공시 패턴 추정 · statutory = 법정 기한)·`estimated` 라벨은 원문 그대로 옮긴다.
 * - 생산자 행(실적·상태)은 행마다 검사해 결함 행만 뺀다(`lenientList`).
 */
import {
  blankReasonRequired,
  boolOrNull,
  fail,
  has,
  intOrNull,
  lenientList,
  list,
  looseId,
  nullableObj,
  num,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type JsonObject,
  type Obj,
  type RowDefect,
} from './guard';

export const HOLDING_EVENTS_SCHEMA = 'ui.runtime_holding_events.v1';

const MARKETS = ['KR', 'US'] as const;
/** 러너 보유 판독 결과(`holdings_source.status` · `holdings_status`). SERVING 만 보유를 읽은 상태다. */
export const HOLDINGS_STATUSES = ['SERVING', 'RUNTIME_NOT_SERVING', 'RUNTIME_UNREADABLE', 'NO_ACCOUNT', 'NOT_CONFIGURED'] as const;
export type HoldingsStatus = (typeof HOLDINGS_STATUSES)[number];
/** 축 키 — 서버가 싣는 순서. */
export const HOLDING_EVENT_AXES = ['ex_dividend', 'management_designation', 'trading_halt', 'earnings', 'accumulate_review'] as const;
export type HoldingEventAxisKey = (typeof HOLDING_EVENT_AXES)[number];
/** 축 상태 어휘(holdings.rs). LIVE · EMPTY 밖은 전부 "모름/일부/낡음"이다. */
export const AXIS_STATUSES = ['LIVE', 'EMPTY', 'PARTIAL', 'STALE', 'DEGRADED', 'UNAVAILABLE', 'MISSING', 'BROKEN', 'ABSENT', 'UNSUPPORTED', 'NOT_READY'] as const;
export type AxisStatus = (typeof AXIS_STATUSES)[number];

export interface HoldingRow {
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  lot_count: number;
  position_ids: string[];
  opened_at: string | null;
  strategies: string[];
  blank_reason: string | null;
}

/** 실적 캘린더 행(보유 종목만, 캘린더 라벨 보존). */
export interface EarningsRow {
  symbol: string;
  date: string | null;
  basis: string | null;
  estimated: boolean | null;
  n_samples: number | null;
  deadline: string | null;
}

/** 관리종목·거래정지 행 — KIS 상태 사유 원문. */
export interface StatusRow {
  symbol: string;
  reason: string;
}

export interface Freshness {
  basis: string;
  date: string | null;
  age_days: number | null;
  max_age_days: number;
}

interface AxisBase {
  status: AxisStatus;
  blank_reason: string | null;
  /** BROKEN 일 때 손상 원문. */
  error: string | null;
  kst_date: string | null;
  freshness: Freshness | null;
}

export interface EarningsAxis extends AxisBase {
  rows: EarningsRow[] | null;
  /** 캘린더가 다루지 않은 보유 종목 — "실적 없음"이 아니라 "조회 안 됨". */
  uncovered_symbols: string[];
  /** 그 종목별 원인(사유 레지스트리 `{owner, code, args}` — 결산월 원천 없음 · 접수된 정기보고서 없음). */
  uncovered_causes: Readonly<Record<string, UncoveredCause>>;
}

/** 사유 레지스트리 한 건(서버가 낸 그대로). */
export interface UncoveredCause {
  owner: string;
  code: string;
  args: Readonly<Record<string, unknown>>;
}

export interface StatusAxis extends AxisBase {
  rows: StatusRow[] | null;
  symbol_count: number | null;
  failed: number | null;
  /** 수집 대상에 없던 보유 종목 — "지정 아님"이 아니다. */
  unobserved_symbols: string[];
}

/** 재평가 기한 — 생산자 행 모양이 계약에 없어 원문 객체로 둔다(현재 서버는 늘 ABSENT + 빈 목록). */
export interface OpaqueAxis extends AxisBase {
  rows: JsonObject[] | null;
}

/** 배당락 근거(서버 `ex_date_basis`). */
export const EX_DATE_BASES = ['STATED', 'RECORD_DATE_SETTLEMENT'] as const;
/** 배당 원천끼리 맞는지(서버 `agreement`). */
export const DIVIDEND_AGREEMENTS = ['SINGLE_SOURCE', 'AGREED', 'CONFLICTED'] as const;

/** 보유 종목의 현금배당 한 건(DAT-13 `stock_data::adjust::dividends` — 기업행위 원장, 지금 알 수 있는 것만). */
export interface ExDividendRow {
  symbol: string;
  instrument_id: string;
  /** 배당락일 — null = 정하지 못함(`blank_reason`). */
  ex_date: string | null;
  ex_date_basis: (typeof EX_DATE_BASES)[number] | null;
  record_date: string | null;
  /** 1주당 배당금(10진 문자열, 서버 값 그대로) — null = 아직 안 밝혀짐 또는 원천 충돌. */
  cash_per_share: string | null;
  currency: string | null;
  agreement: (typeof DIVIDEND_AGREEMENTS)[number];
  conflict_fields: string[];
  sources: string[];
  blank_reason: string | null;
}

export interface ExDividendAxis extends AxisBase {
  rows: ExDividendRow[] | null;
  /** 오늘이 배당락일인 보유 종목. */
  ex_today: string[];
  /** 원장에 배당 행이 하나도 없는 보유 종목 — "배당 없음"이 아니라 "원장에 없음". */
  symbols_without_ledger_rows: string[];
  /** 서버가 보여 주는 날짜 창(달력일). */
  window: { from: string; to: string } | null;
}

export interface HoldingEventAxes {
  ex_dividend: ExDividendAxis;
  management_designation: StatusAxis;
  trading_halt: StatusAxis;
  earnings: EarningsAxis;
  accumulate_review: OpaqueAxis;
}

export interface HoldingsSource {
  kind: string;
  table: string;
  status: HoldingsStatus;
  blank_reason: string | null;
  account_id: string | null;
  heartbeat: { phase: string | null; execution_mode: string | null; sent_at: string | null; age_sec: number | null } | null;
}

export interface ServerDefect {
  table: string;
  key: string;
  reason: string;
}

export interface HoldingEventsData {
  market: (typeof MARKETS)[number];
  holdings_source: HoldingsSource;
  /** 그 시장 현지 거래일(서버가 정함). 서버가 날짜를 못 정하면 null. */
  trading_date: string | null;
  /** null = 보유를 모름(러너 미가동 등) — 빈 목록(보유 0)과 다르다. */
  holdings: HoldingRow[] | null;
  holdings_status: HoldingsStatus;
  holdings_blank_reason: string | null;
  symbols: string[] | null;
  unattributed: string[] | null;
  axes: HoldingEventAxes;
  /** 오늘이 실적 발표일(패턴 추정)인 보유 종목 — 캘린더를 못 읽었거나 미장이면 null. */
  earnings_today: string[] | null;
  row_defects: ServerDefect[];
  defects: RowDefect[];
}

export type HoldingEventsEnvelope = Envelope<typeof HOLDING_EVENTS_SCHEMA, HoldingEventsData>;

const DATE_RE = /^\d{4}-\d{2}-\d{2}$/;

function strList(value: unknown, path: string): string[] {
  return list(value, path, (v, p) => str(v, p));
}

function strListOrNull(value: unknown, path: string): string[] | null {
  return value === null ? null : strList(value, path);
}

function parseHolding(value: unknown, path: string): HoldingRow {
  const o = obj(value, path);
  return {
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    symbol: strOrNull(has(o, 'symbol', path), `${path}.symbol`),
    name: strOrNull(has(o, 'name', path), `${path}.name`),
    lot_count: num(has(o, 'lot_count', path), `${path}.lot_count`),
    position_ids: strList(has(o, 'position_ids', path), `${path}.position_ids`),
    opened_at: timeOrNull(has(o, 'opened_at', path), `${path}.opened_at`),
    strategies: strList(has(o, 'strategies', path), `${path}.strategies`),
    blank_reason: blankReasonRequired(o, path),
  };
}

function parseEarningsRow(value: unknown, path: string): EarningsRow {
  const o = obj(value, path);
  // 날짜 형식이 아니면 행 결함(그 행만 빠지고 사유가 남는다 — 날짜를 지어내지 않는다).
  const date = strOrNull(has(o, 'date', path), `${path}.date`);
  if (date !== null && !DATE_RE.test(date)) fail(`${path}.date`, 'YYYY-MM-DD 또는 null', date);
  return {
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    date,
    basis: strOrNull(has(o, 'basis', path), `${path}.basis`),
    estimated: boolOrNull(has(o, 'estimated', path), `${path}.estimated`),
    n_samples: numOrNull(has(o, 'n_samples', path), `${path}.n_samples`),
    deadline: strOrNull(has(o, 'deadline', path), `${path}.deadline`),
  };
}

function dateOrNull(o: Obj, key: string, path: string): string | null {
  const value = strOrNull(has(o, key, path), `${path}.${key}`);
  if (value !== null && !DATE_RE.test(value)) fail(`${path}.${key}`, 'YYYY-MM-DD 또는 null', value);
  return value;
}

function parseExDividendRow(value: unknown, path: string): ExDividendRow {
  const o = obj(value, path);
  const basis = has(o, 'ex_date_basis', path);
  return {
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    instrument_id: str(has(o, 'instrument_id', path), `${path}.instrument_id`),
    ex_date: dateOrNull(o, 'ex_date', path),
    ex_date_basis: basis === null ? null : oneOf(basis, `${path}.ex_date_basis`, EX_DATE_BASES),
    record_date: dateOrNull(o, 'record_date', path),
    cash_per_share: strOrNull(has(o, 'cash_per_share', path), `${path}.cash_per_share`),
    currency: strOrNull(has(o, 'currency', path), `${path}.currency`),
    agreement: oneOf(has(o, 'agreement', path), `${path}.agreement`, DIVIDEND_AGREEMENTS),
    conflict_fields: strList(has(o, 'conflict_fields', path), `${path}.conflict_fields`),
    sources: strList(has(o, 'sources', path), `${path}.sources`),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
  };
}

function parseStatusRow(value: unknown, path: string): StatusRow {
  const o = obj(value, path);
  return {
    symbol: str(has(o, 'symbol', path), `${path}.symbol`),
    reason: str(has(o, 'reason', path), `${path}.reason`),
  };
}

function parseFreshness(value: unknown, path: string): Freshness | null {
  if (value === undefined) return null;
  return nullableObj(value, path, (o, p) => ({
    basis: str(has(o, 'basis', p), `${p}.basis`),
    date: strOrNull(has(o, 'date', p), `${p}.date`),
    age_days: intOrNull(has(o, 'age_days', p), `${p}.age_days`),
    max_age_days: num(has(o, 'max_age_days', p), `${p}.max_age_days`),
  }));
}

function axisBase(o: Obj, path: string): AxisBase {
  const error = opt(o, 'error');
  const kst = opt(o, 'kst_date');
  return {
    status: oneOf(has(o, 'status', path), `${path}.status`, AXIS_STATUSES),
    blank_reason: blankReasonRequired(o, path),
    error: error === undefined ? null : strOrNull(error, `${path}.error`),
    kst_date: kst === undefined ? null : strOrNull(kst, `${path}.kst_date`),
    freshness: parseFreshness(opt(o, 'freshness'), `${path}.freshness`),
  };
}

function optCauses(o: Obj, key: string, path: string): Record<string, UncoveredCause> {
  const v = opt(o, key);
  if (v === undefined || v === null) return {};
  const m = obj(v, `${path}.${key}`);
  const out: Record<string, UncoveredCause> = {};
  for (const [symbol, raw] of Object.entries(m)) {
    const p = `${path}.${key}.${symbol}`;
    const c = obj(raw, p);
    const args = opt(c, 'args');
    out[symbol] = {
      owner: str(has(c, 'owner', p), `${p}.owner`),
      code: str(has(c, 'code', p), `${p}.code`),
      args: args === undefined || args === null ? {} : obj(args, `${p}.args`),
    };
  }
  return out;
}

function optStrList(o: Obj, key: string, path: string): string[] {
  const v = opt(o, key);
  return v === undefined || v === null ? [] : strList(v, `${path}.${key}`);
}

function rowsOrNull<T>(o: Obj, path: string, parse: (v: unknown, p: string) => T, sink: RowDefect[]): T[] | null {
  const rows = has(o, 'rows', path);
  return rows === null ? null : lenientList(rows, `${path}.rows`, parse, sink, looseId('symbol'));
}

function parseAxes(value: unknown, path: string, sink: RowDefect[]): HoldingEventAxes {
  const o = obj(value, path);
  const opaque = (key: 'accumulate_review'): OpaqueAxis => {
    const p = `${path}.${key}`;
    const a = obj(has(o, key, path), p);
    return { ...axisBase(a, p), rows: rowsOrNull(a, p, (v, rp) => obj(v, rp) as JsonObject, sink) };
  };
  const status = (key: 'management_designation' | 'trading_halt'): StatusAxis => {
    const p = `${path}.${key}`;
    const a = obj(has(o, key, path), p);
    const count = opt(a, 'symbol_count');
    const failed = opt(a, 'failed');
    return {
      ...axisBase(a, p),
      rows: rowsOrNull(a, p, parseStatusRow, sink),
      symbol_count: count === undefined ? null : intOrNull(count, `${p}.symbol_count`),
      failed: failed === undefined ? null : intOrNull(failed, `${p}.failed`),
      unobserved_symbols: optStrList(a, 'unobserved_symbols', p),
    };
  };
  const ep = `${path}.earnings`;
  const e = obj(has(o, 'earnings', path), ep);
  const xp = `${path}.ex_dividend`;
  const x = obj(has(o, 'ex_dividend', path), xp);
  const win = opt(x, 'window');
  return {
    // 러너 미가동이면 서버가 NOT_READY 축(목록 칸 없음)을 싣는다 — 빈 목록으로 둔다(행은 rows: null 이 말한다).
    ex_dividend: {
      ...axisBase(x, xp),
      rows: rowsOrNull(x, xp, parseExDividendRow, sink),
      ex_today: optStrList(x, 'ex_today', xp),
      symbols_without_ledger_rows: optStrList(x, 'symbols_without_ledger_rows', xp),
      window:
        win === undefined || win === null
          ? null
          : (() => {
              const w = obj(win, `${xp}.window`);
              return { from: str(has(w, 'from', `${xp}.window`), `${xp}.window.from`), to: str(has(w, 'to', `${xp}.window`), `${xp}.window.to`) };
            })(),
    },
    management_designation: status('management_designation'),
    trading_halt: status('trading_halt'),
    earnings: {
      ...axisBase(e, ep),
      rows: rowsOrNull(e, ep, parseEarningsRow, sink),
      uncovered_symbols: optStrList(e, 'uncovered_symbols', ep),
      uncovered_causes: optCauses(e, 'uncovered_causes', ep),
    },
    accumulate_review: opaque('accumulate_review'),
  };
}

export function parseHoldingEvents(raw: unknown): HoldingEventsEnvelope {
  return parseEnvelope(raw, HOLDING_EVENTS_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const defects: RowDefect[] = [];
    const sp = `${path}.holdings_source`;
    const s = obj(has(o, 'holdings_source', path), sp);
    const holdings = has(o, 'holdings', path);
    const day = strOrNull(has(o, 'trading_date', path), `${path}.trading_date`);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      holdings_source: {
        kind: str(has(s, 'kind', sp), `${sp}.kind`),
        table: str(has(s, 'table', sp), `${sp}.table`),
        status: oneOf(has(s, 'status', sp), `${sp}.status`, HOLDINGS_STATUSES),
        blank_reason: blankReasonRequired(s, sp),
        account_id: strOrNull(has(s, 'account_id', sp), `${sp}.account_id`),
        heartbeat: nullableObj(has(s, 'heartbeat', sp), `${sp}.heartbeat`, (h, hp) => ({
          phase: strOrNull(has(h, 'phase', hp), `${hp}.phase`),
          execution_mode: strOrNull(has(h, 'execution_mode', hp), `${hp}.execution_mode`),
          sent_at: timeOrNull(has(h, 'sent_at', hp), `${hp}.sent_at`),
          age_sec: intOrNull(has(h, 'age_sec', hp), `${hp}.age_sec`),
        })),
      },
      // 서버가 현지 날짜를 못 정하면 빈 문자열을 싣는다 — 날짜 모름(null)으로 옮긴다.
      trading_date: day === null || day === '' ? null : DATE_RE.test(day) ? day : fail(`${path}.trading_date`, 'YYYY-MM-DD', day),
      holdings: holdings === null ? null : lenientList(holdings, `${path}.holdings`, parseHolding, defects, looseId('instrument_id')),
      holdings_status: oneOf(has(o, 'holdings_status', path), `${path}.holdings_status`, HOLDINGS_STATUSES),
      holdings_blank_reason: strOrNull(has(o, 'holdings_blank_reason', path), `${path}.holdings_blank_reason`),
      symbols: strListOrNull(has(o, 'symbols', path), `${path}.symbols`),
      unattributed: strListOrNull(has(o, 'unattributed', path), `${path}.unattributed`),
      axes: parseAxes(has(o, 'axes', path), `${path}.axes`, defects),
      earnings_today: strListOrNull(has(o, 'earnings_today', path), `${path}.earnings_today`),
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (d, p) => {
        const dO = obj(d, p);
        return {
          table: str(has(dO, 'table', p), `${p}.table`),
          key: str(has(dO, 'key', p), `${p}.key`),
          reason: str(has(dO, 'reason', p), `${p}.reason`),
        };
      }),
      defects,
    };
  });
}
