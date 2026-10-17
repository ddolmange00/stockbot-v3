/**
 * `ui.atlas_intraday.v1` — 시장 지도의 장중 등락(섹터 → 분야 → 종목), Rust `surface_http/atlas/intraday.rs` 가 생산
 * (정민님 2026-10-12 15:0x, docs/research/2026-10-12-briefing-split-atlas-memo.md §3·§9·§10).
 *
 * 값은 전부 백엔드 것이다: 분야 등락(국장 = KIS 업종지수, 미장 = 스윕 표본의 시총 가중), 섹터 등락(국장 = 분야의 시총 가중,
 * 미장 = SPDR 섹터 ETF), 종목 등락(KIS 대비율 그대로), 덮은 비중, 상승·하락 수, 꼬리. 화면은 점수·순위·판정을 만들지 않고
 * 정렬·색·막대 길이로만 그린다(read-only 투영, 2026-09-21). 없는 값은 null + 사유 그대로.
 */
import { arr, fail, has, list, num, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope } from './guard';

export const ATLAS_INTRADAY_SCHEMA = 'ui.atlas_intraday.v1' as const;

export const INTRADAY_STATUSES = ['LIVE', 'STALE', 'CLOSED', 'NOT_READY'] as const;
export type IntradayStatus = (typeof INTRADAY_STATUSES)[number];

/** 부호 있는 정수 또는 null(bp 등락은 음수일 수 있다 — guard.intOrNull 은 0 이상만). */
function signedIntOrNull(value: unknown, path: string): number | null {
  if (value === null || value === undefined) return null;
  const n = num(value, path);
  if (!Number.isInteger(n)) fail(path, '정수 또는 null', value);
  return n;
}

function countOrNull(value: unknown, path: string): number | null {
  const n = signedIntOrNull(value, path);
  if (n !== null && n < 0) fail(path, '0 이상 정수 또는 null', value);
  return n;
}

export interface IntradayCycle {
  id: number;
  started_at: string | null;
  finished_at: string | null;
  asked: number;
  answered: number;
  failed: number;
  rate_limited: number;
  quiet: boolean;
  basis: string;
  note: string | null;
}

export interface IntradayMover {
  code: string;
  name: string;
  change_pct: number;
}

export interface IntradayCode {
  code: string;
  board: string;
  value: number | null;
  change_pct: number | null;
  adv: number | null;
  dec: number | null;
  missing: string[];
}

export interface IntradayField {
  id: string;
  name: string;
  sector: { id: string; name: string } | null;
  source: 'SECTOR_INDEX' | 'CONSTITUENTS';
  change_pct: number | null;
  coverage_bp: number;
  members: number;
  priced: number;
  adv: number | null;
  dec: number | null;
  limit_up: number | null;
  limit_down: number | null;
  codes: IntradayCode[];
  movers: { up: IntradayMover[]; down: IntradayMover[] };
  blank_reason: string | null;
}

export interface IntradayTail {
  /** `[minute_ms, change_pct]`, 오래된 것부터. */
  points: [number, number][];
}

export interface IntradaySector {
  id: string;
  name: string;
  change_pct: number | null;
  coverage_bp: number;
  source: { kind: 'FIELDS' | 'ETF'; fund: string | null };
  fields: number;
  fields_priced: number;
  adv: number | null;
  dec: number | null;
  limit_up: number | null;
  limit_down: number | null;
  tail: IntradayTail | null;
  blank_reason: string | null;
}

export interface IntradayStock {
  code: string;
  change_bp: number | null;
  price: number | null;
  received_at_ms: number;
  /** 오늘 거래대금(KIS 값 그대로 — 국장 원, 미장 null). */
  turnover: number | null;
}

export interface AtlasIntradayData {
  market: 'KR' | 'US';
  status: IntradayStatus;
  blank_reason: string | null;
  session_state: string | null;
  as_of: string | null;
  index_as_of: string | null;
  source: {
    stock: { tr: string; cadence_s: number; basis: string | null; last_cycle: IntradayCycle | null };
    index: { tr: string; cadence_s: number; last_cycle: IntradayCycle | null } | null;
    store_generation: number;
  };
  rule: { version: string; field: string; sector: string; caps: string };
  taxonomy_review: string | null;
  sectors: IntradaySector[];
  fields: IntradayField[];
  price_scale: number;
  /** 거래대금 단위(국장 KRW) — 미장은 null 과 그 까닭. */
  turnover_unit: 'KRW' | null;
  turnover_blank_reason: string | null;
  stocks: IntradayStock[];
  gaps: { field: string; reason: string }[];
}

export type AtlasIntradayEnvelope = Envelope<typeof ATLAS_INTRADAY_SCHEMA, AtlasIntradayData>;

function parseCycle(v: unknown, p: string): IntradayCycle | null {
  if (v === null) return null;
  const o = obj(v, p);
  return {
    id: num(has(o, 'id', p), `${p}.id`),
    started_at: timeOrNull(has(o, 'started_at', p), `${p}.started_at`),
    finished_at: timeOrNull(has(o, 'finished_at', p), `${p}.finished_at`),
    asked: num(has(o, 'asked', p), `${p}.asked`),
    answered: num(has(o, 'answered', p), `${p}.answered`),
    failed: num(has(o, 'failed', p), `${p}.failed`),
    rate_limited: num(has(o, 'rate_limited', p), `${p}.rate_limited`),
    quiet: has(o, 'quiet', p) === true,
    basis: str(has(o, 'basis', p), `${p}.basis`),
    note: strOrNull(has(o, 'note', p), `${p}.note`),
  };
}

function parseMover(v: unknown, p: string): IntradayMover {
  const o = obj(v, p);
  return {
    code: str(has(o, 'code', p), `${p}.code`),
    name: str(has(o, 'name', p), `${p}.name`),
    change_pct: num(has(o, 'change_pct', p), `${p}.change_pct`),
  };
}

function parseRef(v: unknown, p: string): { id: string; name: string } | null {
  if (v === null) return null;
  const o = obj(v, p);
  return { id: str(has(o, 'id', p), `${p}.id`), name: str(has(o, 'name', p), `${p}.name`) };
}

function parseField(v: unknown, p: string): IntradayField {
  const o = obj(v, p);
  const movers = obj(has(o, 'movers', p), `${p}.movers`);
  return {
    id: str(has(o, 'id', p), `${p}.id`),
    name: str(has(o, 'name', p), `${p}.name`),
    sector: parseRef(has(o, 'sector', p), `${p}.sector`),
    source: oneOf(has(o, 'source', p), `${p}.source`, ['SECTOR_INDEX', 'CONSTITUENTS'] as const),
    change_pct: numOrNull(has(o, 'change_pct', p), `${p}.change_pct`),
    coverage_bp: num(has(o, 'coverage_bp', p), `${p}.coverage_bp`),
    members: num(has(o, 'members', p), `${p}.members`),
    priced: num(has(o, 'priced', p), `${p}.priced`),
    adv: countOrNull(has(o, 'adv', p), `${p}.adv`),
    dec: countOrNull(has(o, 'dec', p), `${p}.dec`),
    limit_up: countOrNull(has(o, 'limit_up', p), `${p}.limit_up`),
    limit_down: countOrNull(has(o, 'limit_down', p), `${p}.limit_down`),
    codes: list(has(o, 'codes', p), `${p}.codes`, (c, q) => {
      const co = obj(c, q);
      return {
        code: str(has(co, 'code', q), `${q}.code`),
        board: str(has(co, 'board', q), `${q}.board`),
        value: numOrNull(has(co, 'value', q), `${q}.value`),
        change_pct: numOrNull(has(co, 'change_pct', q), `${q}.change_pct`),
        adv: countOrNull(has(co, 'adv', q), `${q}.adv`),
        dec: countOrNull(has(co, 'dec', q), `${q}.dec`),
        missing: list(has(co, 'missing', q), `${q}.missing`, (m, r) => str(m, r)),
      };
    }),
    movers: {
      up: list(has(movers, 'up', `${p}.movers`), `${p}.movers.up`, parseMover),
      down: list(has(movers, 'down', `${p}.movers`), `${p}.movers.down`, parseMover),
    },
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseTail(v: unknown, p: string): IntradayTail | null {
  if (v === null) return null;
  const o = obj(v, p);
  return {
    points: list(has(o, 'points', p), `${p}.points`, (pt, q) => {
      const a = arr(pt, q);
      if (a.length !== 2) fail(q, '[minute_ms, change_pct]', pt);
      return [num(a[0], `${q}[0]`), num(a[1], `${q}[1]`)] as [number, number];
    }),
  };
}

function parseSector(v: unknown, p: string): IntradaySector {
  const o = obj(v, p);
  const source = obj(has(o, 'source', p), `${p}.source`);
  return {
    id: str(has(o, 'id', p), `${p}.id`),
    name: str(has(o, 'name', p), `${p}.name`),
    change_pct: numOrNull(has(o, 'change_pct', p), `${p}.change_pct`),
    coverage_bp: num(has(o, 'coverage_bp', p), `${p}.coverage_bp`),
    source: {
      kind: oneOf(has(source, 'kind', `${p}.source`), `${p}.source.kind`, ['FIELDS', 'ETF'] as const),
      fund: strOrNull(opt(source, 'fund') ?? null, `${p}.source.fund`),
    },
    fields: num(has(o, 'fields', p), `${p}.fields`),
    fields_priced: num(has(o, 'fields_priced', p), `${p}.fields_priced`),
    adv: countOrNull(has(o, 'adv', p), `${p}.adv`),
    dec: countOrNull(has(o, 'dec', p), `${p}.dec`),
    limit_up: countOrNull(has(o, 'limit_up', p), `${p}.limit_up`),
    limit_down: countOrNull(has(o, 'limit_down', p), `${p}.limit_down`),
    tail: parseTail(has(o, 'tail', p), `${p}.tail`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseStock(v: unknown, p: string): IntradayStock {
  const a = arr(v, p);
  if (a.length !== 5) fail(p, '[code, change_bp, price, received_at_ms, turnover]', v);
  return {
    code: str(a[0], `${p}[0]`),
    change_bp: signedIntOrNull(a[1], `${p}[1]`),
    price: numOrNull(a[2], `${p}[2]`),
    received_at_ms: num(a[3], `${p}[3]`),
    turnover: numOrNull(a[4], `${p}[4]`),
  };
}

function parseData(raw: unknown, p: string): AtlasIntradayData {
  const o = obj(raw, p);
  const source = obj(has(o, 'source', p), `${p}.source`);
  const stock = obj(has(source, 'stock', `${p}.source`), `${p}.source.stock`);
  const indexRaw = has(source, 'index', `${p}.source`);
  const index = indexRaw === null ? null : obj(indexRaw, `${p}.source.index`);
  const rule = obj(has(o, 'rule', p), `${p}.rule`);
  const columns = list(has(o, 'stock_columns', p), `${p}.stock_columns`, (c, q) => str(c, q));
  if (columns.join(',') !== 'code,change_bp,price,received_at_ms,turnover') fail(`${p}.stock_columns`, 'code,change_bp,price,received_at_ms,turnover', columns);
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ['KR', 'US'] as const),
    status: oneOf(has(o, 'status', p), `${p}.status`, INTRADAY_STATUSES),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    session_state: strOrNull(has(o, 'session_state', p), `${p}.session_state`),
    as_of: timeOrNull(has(o, 'as_of', p), `${p}.as_of`),
    index_as_of: timeOrNull(has(o, 'index_as_of', p), `${p}.index_as_of`),
    source: {
      stock: {
        tr: str(has(stock, 'tr', `${p}.source.stock`), `${p}.source.stock.tr`),
        cadence_s: num(has(stock, 'cadence_s', `${p}.source.stock`), `${p}.source.stock.cadence_s`),
        basis: strOrNull(has(stock, 'basis', `${p}.source.stock`), `${p}.source.stock.basis`),
        last_cycle: parseCycle(has(stock, 'last_cycle', `${p}.source.stock`), `${p}.source.stock.last_cycle`),
      },
      index:
        index === null
          ? null
          : {
              tr: str(has(index, 'tr', `${p}.source.index`), `${p}.source.index.tr`),
              cadence_s: num(has(index, 'cadence_s', `${p}.source.index`), `${p}.source.index.cadence_s`),
              last_cycle: parseCycle(has(index, 'last_cycle', `${p}.source.index`), `${p}.source.index.last_cycle`),
            },
      store_generation: num(has(source, 'store_generation', `${p}.source`), `${p}.source.store_generation`),
    },
    rule: {
      version: str(has(rule, 'version', `${p}.rule`), `${p}.rule.version`),
      field: str(has(rule, 'field', `${p}.rule`), `${p}.rule.field`),
      sector: str(has(rule, 'sector', `${p}.rule`), `${p}.rule.sector`),
      caps: str(has(rule, 'caps', `${p}.rule`), `${p}.rule.caps`),
    },
    taxonomy_review: strOrNull(has(o, 'taxonomy_review', p), `${p}.taxonomy_review`),
    sectors: list(has(o, 'sectors', p), `${p}.sectors`, parseSector),
    fields: list(has(o, 'fields', p), `${p}.fields`, parseField),
    price_scale: num(has(o, 'price_scale', p), `${p}.price_scale`),
    turnover_unit: (() => {
      const u = has(o, 'turnover_unit', p);
      return u === null ? null : oneOf(u, `${p}.turnover_unit`, ['KRW'] as const);
    })(),
    turnover_blank_reason: strOrNull(has(o, 'turnover_blank_reason', p), `${p}.turnover_blank_reason`),
    stocks: list(has(o, 'stocks', p), `${p}.stocks`, parseStock),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, (g, q) => {
      const go = obj(g, q);
      return { field: str(has(go, 'field', q), `${q}.field`), reason: str(has(go, 'reason', q), `${q}.reason`) };
    }),
  };
}

export function parseAtlasIntraday(raw: unknown): AtlasIntradayEnvelope {
  return parseEnvelope(raw, ATLAS_INTRADAY_SCHEMA, parseData);
}
