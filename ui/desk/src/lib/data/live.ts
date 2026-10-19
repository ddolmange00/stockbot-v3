/**
 * 실시간 보기(`/ws/v1` `live` 메시지) 계약 — 수집기가 KIS 에서 받아 캐시에 쓴 값을 데스크 서버가 그대로 옮긴 것.
 * 화면은 여기서 값을 만들지 않는다: 가격은 서버 10진 문자열, 등락은 서버가 전일 종가와 현재가로 계산한 값, 봉은 수집기 분봉.
 */
import { fail, numOrNull, obj, str, strOrNull } from './guard';

export const LIVE_BAR_COLUMNS = ['trade_date', 'local_time', 'open', 'high', 'low', 'close', 'volume', 'session', 'complete', 'ts'] as const;
export const SESSIONS = ['DAY', 'PRE', 'REGULAR', 'AFTER'] as const;
export type Session = (typeof SESSIONS)[number];

/** 세션 한국어 이름(화면 음영·범례). */
export const SESSION_LABEL: Readonly<Record<Session, string>> = { DAY: '주간거래', PRE: '프리마켓', REGULAR: '정규장', AFTER: '애프터마켓' };
/** 수집기 시세 장소 코드(`watch.venue` · `quote.venue`) → 화면 이름. */
export const VENUE_LABEL: Readonly<Record<string, string>> = { J: 'KRX', UN: '통합(KRX+NXT)', NX: 'NXT', NAS: '나스닥', NYS: 'NYSE', AMS: 'AMEX', BAQ: '주간거래', BAY: '주간거래', BAA: '주간거래' };
/** 수집 경로(`watch.tier`) → 화면 이름. */
export const TIER_LABEL: Readonly<Record<LiveWatch['tier'], string>> = { WS: '실시간 소켓', REST: 'REST 2초', NONE: '대기' };

export interface LiveWatch {
  state: 'STARTING' | 'LIVE' | 'FAILING' | 'IDLE';
  tier: 'WS' | 'REST' | 'NONE';
  session: Session | null;
  venue: string | null;
  detail: string | null;
  watched_since: string | null;
  first_price_ms: number | null;
  cached_dates: string[];
  updated_at: string | null;
}

export interface LiveQuote {
  session: Session | null;
  venue: string;
  source: 'KIS_REST' | 'KIS_WS';
  price: string | null;
  prev_close: string | null;
  change: string | null;
  change_pct: number | null;
  day_open: string | null;
  day_high: string | null;
  day_low: string | null;
  day_volume: number | null;
  bid: string | null;
  ask: string | null;
  bid_size: number | null;
  ask_size: number | null;
  /** 호가 사다리(최우선부터, 국장 최대 10단계) — 빈 배열 = 최우선만(미장·옛 서버). 빈 칸은 null(0 아님). */
  levels: BookLevel[];
  /** 거래소가 밝힌 총 매수·매도 잔량 — 없으면 null. */
  total_bid_size: number | null;
  total_ask_size: number | null;
  quoted_at: string | null;
  price_received_at: string | null;
  book_received_at: string | null;
}

export interface BookLevel {
  bid: string | null;
  bid_size: number | null;
  ask: string | null;
  ask_size: number | null;
}

function parseLevels(v: unknown, p: string): BookLevel[] {
  if (v === undefined || v === null) return [];
  if (!Array.isArray(v)) fail(p, '배열', v);
  return v.map((item, i) => {
    const lp = `${p}[${i}]`;
    const o = obj(item, lp);
    return {
      bid: decOrNull(o.bid, `${lp}.bid`),
      bid_size: numOrNull(o.bid_size, `${lp}.bid_size`),
      ask: decOrNull(o.ask, `${lp}.ask`),
      ask_size: numOrNull(o.ask_size, `${lp}.ask_size`),
    };
  });
}

/** 정규장 진행 중 일봉(공급자의 당일 시가·고가·저가·현재가 — 정규 장소일 때만). */
export interface LiveDayBar {
  trade_date: string;
  open: string;
  high: string;
  low: string;
  close: string;
  volume: number | null;
}

export interface LiveBar {
  ts: number;
  date: string;
  time: string;
  open: string;
  high: string;
  low: string;
  close: string;
  /** null = 수집기가 거래량을 주지 않음 — 0 으로 바꾸지 않는다(AGENTS §3). */
  volume: number | null;
  session: Session;
  complete: boolean;
}

export interface LiveMessage {
  market: 'KR' | 'US';
  symbol: string;
  timezone: string | null;
  /** 미장 상장 거래소(NAS·NYS·AMS) — 수집기가 찾은 것. */
  listing: string | null;
  watch: LiveWatch | null;
  watch_blank_reason: string | null;
  quote: LiveQuote | null;
  day_bar: LiveDayBar | null;
  bars: LiveBar[];
  /** 한 번에 바뀐 분봉이 많다(처음 받는 캐시) — 차트를 다시 받으라는 뜻. */
  reload: boolean;
}

export interface LiveError {
  code: string;
  message: string;
}

const DECIMAL = /^-?\d+(\.\d+)?$/;
function dec(v: unknown, p: string): string {
  const s = str(v, p);
  if (!DECIMAL.test(s)) fail(p, '10진 문자열', s);
  return s;
}
function decOrNull(v: unknown, p: string): string | null {
  return v === null || v === undefined ? null : dec(v, p);
}
function session(v: unknown, p: string): Session {
  const s = str(v, p);
  if (!(SESSIONS as readonly string[]).includes(s)) fail(p, SESSIONS.join('|'), s);
  return s as Session;
}
function sessionOrNull(v: unknown, p: string): Session | null {
  return v === null || v === undefined ? null : session(v, p);
}

function parseWatch(v: unknown, p: string): LiveWatch | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, p);
  const state = str(o.state, `${p}.state`);
  if (!['STARTING', 'LIVE', 'FAILING', 'IDLE'].includes(state)) fail(`${p}.state`, 'STARTING|LIVE|FAILING|IDLE', state);
  const tier = str(o.tier, `${p}.tier`);
  if (!['WS', 'REST', 'NONE'].includes(tier)) fail(`${p}.tier`, 'WS|REST|NONE', tier);
  const dates = Array.isArray(o.cached_dates) ? o.cached_dates.map((d, i) => str(d, `${p}.cached_dates[${i}]`)) : [];
  return {
    state: state as LiveWatch['state'],
    tier: tier as LiveWatch['tier'],
    session: sessionOrNull(o.session, `${p}.session`),
    venue: strOrNull(o.venue, `${p}.venue`),
    detail: strOrNull(o.detail, `${p}.detail`),
    watched_since: strOrNull(o.watched_since, `${p}.watched_since`),
    first_price_ms: numOrNull(o.first_price_ms, `${p}.first_price_ms`),
    cached_dates: dates,
    updated_at: strOrNull(o.updated_at, `${p}.updated_at`),
  };
}

function parseQuote(v: unknown, p: string): LiveQuote | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, p);
  const source = str(o.source, `${p}.source`);
  if (source !== 'KIS_REST' && source !== 'KIS_WS') fail(`${p}.source`, 'KIS_REST|KIS_WS', source);
  return {
    session: sessionOrNull(o.session, `${p}.session`),
    venue: str(o.venue, `${p}.venue`),
    source,
    price: decOrNull(o.price, `${p}.price`),
    prev_close: decOrNull(o.prev_close, `${p}.prev_close`),
    change: decOrNull(o.change, `${p}.change`),
    change_pct: numOrNull(o.change_pct, `${p}.change_pct`),
    day_open: decOrNull(o.day_open, `${p}.day_open`),
    day_high: decOrNull(o.day_high, `${p}.day_high`),
    day_low: decOrNull(o.day_low, `${p}.day_low`),
    day_volume: numOrNull(o.day_volume, `${p}.day_volume`),
    bid: decOrNull(o.bid, `${p}.bid`),
    ask: decOrNull(o.ask, `${p}.ask`),
    bid_size: numOrNull(o.bid_size, `${p}.bid_size`),
    ask_size: numOrNull(o.ask_size, `${p}.ask_size`),
    levels: parseLevels(o.levels, `${p}.levels`),
    total_bid_size: o.total_bid_size === undefined ? null : numOrNull(o.total_bid_size, `${p}.total_bid_size`),
    total_ask_size: o.total_ask_size === undefined ? null : numOrNull(o.total_ask_size, `${p}.total_ask_size`),
    quoted_at: strOrNull(o.quoted_at, `${p}.quoted_at`),
    price_received_at: strOrNull(o.price_received_at, `${p}.price_received_at`),
    book_received_at: strOrNull(o.book_received_at, `${p}.book_received_at`),
  };
}

function parseDayBar(v: unknown, p: string): LiveDayBar | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, p);
  return {
    trade_date: str(o.trade_date, `${p}.trade_date`),
    open: dec(o.open, `${p}.open`),
    high: dec(o.high, `${p}.high`),
    low: dec(o.low, `${p}.low`),
    close: dec(o.close, `${p}.close`),
    volume: numOrNull(o.volume, `${p}.volume`),
  };
}

function parseBars(columns: unknown, rows: unknown, p: string): LiveBar[] {
  if (!Array.isArray(columns) || columns.join() !== LIVE_BAR_COLUMNS.join()) fail(`${p}.columns`, LIVE_BAR_COLUMNS.join(','), columns);
  if (!Array.isArray(rows)) fail(`${p}.bars`, '배열', rows);
  return rows.map((r, i) => {
    const q = `${p}.bars[${i}]`;
    if (!Array.isArray(r) || r.length !== LIVE_BAR_COLUMNS.length) fail(q, `${LIVE_BAR_COLUMNS.length}칸 행`, r);
    const volume = numOrNull(r[6], `${q}[6]`);
    const ts = numOrNull(r[9], `${q}[9]`);
    if (typeof r[8] !== 'boolean') fail(`${q}[8]`, 'boolean', r[8]);
    return {
      date: str(r[0], `${q}[0]`),
      time: str(r[1], `${q}[1]`),
      open: dec(r[2], `${q}[2]`),
      high: dec(r[3], `${q}[3]`),
      low: dec(r[4], `${q}[4]`),
      close: dec(r[5], `${q}[5]`),
      volume,
      session: session(r[7], `${q}[7]`),
      complete: r[8] as boolean,
      ts: ts ?? fail(`${q}[9]`, '수', r[9]),
    };
  });
}

/** `{"type":"live",…}` 한 건. 계약과 다르면 ContractError. */
export function parseLiveMessage(raw: unknown): LiveMessage {
  const o = obj(raw, '$');
  if (o.type !== 'live') fail('$.type', '"live"', o.type);
  const market = str(o.market, '$.market');
  if (market !== 'KR' && market !== 'US') fail('$.market', 'KR|US', market);
  return {
    market,
    symbol: str(o.symbol, '$.symbol'),
    timezone: strOrNull(o.timezone, '$.timezone'),
    listing: strOrNull(o.listing, '$.listing'),
    watch: parseWatch(o.watch, '$.watch'),
    watch_blank_reason: strOrNull(o.watch_blank_reason, '$.watch_blank_reason'),
    quote: parseQuote(o.quote, '$.quote'),
    day_bar: parseDayBar(o.day_bar, '$.day_bar'),
    bars: parseBars(o.columns, o.bars, '$'),
    reload: o.reload === true,
  };
}

/** `{"type":"live_error",code,message}`. */
export function parseLiveError(raw: unknown): LiveError {
  const o = obj(raw, '$');
  return { code: str(o.code, '$.code'), message: str(o.message, '$.message') };
}

/** 받은 분봉을 시각(ts)으로 합친다 — 같은 분은 나중 값이 이긴다(진행 중 봉 → 완성 봉). 순수 함수. */
export function mergeLiveBars(held: readonly LiveBar[], incoming: readonly LiveBar[], keep = 3_000): LiveBar[] {
  if (incoming.length === 0) return held as LiveBar[];
  const byTs = new Map<number, LiveBar>();
  for (const b of held) byTs.set(b.ts, b);
  for (const b of incoming) byTs.set(b.ts, b);
  const out = [...byTs.values()].sort((a, b) => a.ts - b.ts);
  return out.length > keep ? out.slice(out.length - keep) : out;
}
