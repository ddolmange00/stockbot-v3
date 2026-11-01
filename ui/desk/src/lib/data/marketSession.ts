/**
 * ui.market_session.v1 (plan/UI.md §14 T4 세션 칩) — 국장·미장 세션을 러너가 부팅한 거래소 달력으로 서버가 요청 때 계산한 값.
 * 시장마다: 지금 상태(`state` — 달력 SessionState 코드) · 그날 종류(거래일·주말·휴장·개별 휴장)와 사유 · 그날 구간표 ·
 * 달력이 지정한 특별 장시간(바뀐 경계와 문장) · 다음 전환(상태·시각). 화면은 시계·시간표로 세션을 추정하지 않는다 —
 * 달력을 못 읽으면 `NOT_READY` + 사유 그대로(닫힘으로 바꾸지 않는다).
 */
import { SCHEMA } from './contracts';
import { arr, blankReasonRequired, dateOrNull, fail, has, nullableObj, obj, oneOf, oneOfOrNull, parseEnvelope, str, strOrNull, time, timeOrNull, type Envelope, type Obj } from './guard';

export const MARKET_SESSION_MARKETS = ['KR', 'US'] as const;
export type MarketSessionMarket = (typeof MARKET_SESSION_MARKETS)[number];
export const MARKET_SESSION_STATUSES = ['READY', 'NOT_READY'] as const;
export type MarketSessionStatus = (typeof MARKET_SESSION_STATUSES)[number];
/** 달력 SessionState 코드(`HALTED` 는 거래소 사건이라 달력이 내지 않지만 계약 어휘에는 있다). */
export const SESSION_STATES = ['PRE_OPEN', 'OPEN_AUCTION', 'REGULAR', 'CLOSE_AUCTION', 'AFTER_HOURS', 'CLOSED', 'HALTED'] as const;
export type SessionState = (typeof SESSION_STATES)[number];
/** 그날 종류 — HOLIDAY 는 달력이 개장일로 두지 않은 평일(휴일 이름은 달력에 없다), AD_HOC_CLOSURE 는 커널 개별 휴장 목록. */
export const SESSION_DAYS = ['TRADING_DAY', 'WEEKEND', 'HOLIDAY', 'AD_HOC_CLOSURE'] as const;
export type SessionDay = (typeof SESSION_DAYS)[number];

export interface SessionPhase {
  state: SessionState;
  from: string;
  until: string;
}

export interface SessionChange {
  boundary: string;
  /** 표준 장 시각(시장 현지 HH:MM). */
  standard: string;
  /** 달력이 그날 지정한 시각(시장 현지 HH:MM). */
  stated: string;
}

export interface SpecialHours {
  note: string;
  changes: SessionChange[];
}

export interface SessionNext {
  state: SessionState;
  at: string;
}

export interface MarketSessionRow {
  market: MarketSessionMarket;
  status: MarketSessionStatus;
  state: SessionState | null;
  /** 시장 현지 날짜. */
  session_date: string | null;
  day: SessionDay | null;
  day_reason: string | null;
  time_zone: string;
  phases: SessionPhase[];
  /** 정규장 종료(그날 일봉 확정) 시각. */
  session_complete: string | null;
  special: SpecialHours | null;
  next: SessionNext | null;
  calendar_revision: string | null;
  blank_reason: string | null;
}

export interface MarketSessionData {
  markets: MarketSessionRow[];
  blank_reason: string | null;
}

export type MarketSessionEnvelope = Envelope<typeof SCHEMA.marketSession, MarketSessionData>;

const HHMM = /^([01]\d|2[0-3]):[0-5]\d$/;

function hhmm(value: unknown, path: string): string {
  const s = str(value, path);
  if (!HHMM.test(s)) fail(path, 'HH:MM', value);
  return s;
}

function parseRow(o: Obj, p: string): MarketSessionRow {
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, MARKET_SESSION_MARKETS),
    status: oneOf(has(o, 'status', p), `${p}.status`, MARKET_SESSION_STATUSES),
    state: oneOfOrNull(has(o, 'state', p), `${p}.state`, SESSION_STATES),
    session_date: dateOrNull(has(o, 'session_date', p), `${p}.session_date`),
    day: oneOfOrNull(has(o, 'day', p), `${p}.day`, SESSION_DAYS),
    day_reason: strOrNull(has(o, 'day_reason', p), `${p}.day_reason`),
    time_zone: str(has(o, 'time_zone', p), `${p}.time_zone`),
    phases: arr(has(o, 'phases', p), `${p}.phases`).map((item, i) => {
      const ip = `${p}.phases[${i}]`;
      const io = obj(item, ip);
      return {
        state: oneOf(has(io, 'state', ip), `${ip}.state`, SESSION_STATES),
        from: time(has(io, 'from', ip), `${ip}.from`),
        until: time(has(io, 'until', ip), `${ip}.until`),
      };
    }),
    session_complete: timeOrNull(has(o, 'session_complete', p), `${p}.session_complete`),
    special: nullableObj(has(o, 'special', p), `${p}.special`, (so, sp) => ({
      note: str(has(so, 'note', sp), `${sp}.note`),
      changes: arr(has(so, 'changes', sp), `${sp}.changes`).map((item, i) => {
        const cp = `${sp}.changes[${i}]`;
        const co = obj(item, cp);
        return {
          boundary: str(has(co, 'boundary', cp), `${cp}.boundary`),
          standard: hhmm(has(co, 'standard', cp), `${cp}.standard`),
          stated: hhmm(has(co, 'stated', cp), `${cp}.stated`),
        };
      }),
    })),
    next: nullableObj(has(o, 'next', p), `${p}.next`, (no, np) => ({
      state: oneOf(has(no, 'state', np), `${np}.state`, SESSION_STATES),
      at: time(has(no, 'at', np), `${np}.at`),
    })),
    calendar_revision: strOrNull(has(o, 'calendar_revision', p), `${p}.calendar_revision`),
    blank_reason: blankReasonRequired(o, p),
  };
}

function parseMarketSessionData(value: unknown, path: string): MarketSessionData {
  const o = obj(value, path);
  return {
    markets: arr(has(o, 'markets', path), `${path}.markets`).map((item, i) => parseRow(obj(item, `${path}.markets[${i}]`), `${path}.markets[${i}]`)),
    blank_reason: blankReasonRequired(o, path),
  };
}

export function parseMarketSession(raw: unknown): MarketSessionEnvelope {
  return parseEnvelope(raw, SCHEMA.marketSession, parseMarketSessionData);
}

/** 시장 한 줄(없으면 null). */
export function sessionRow(data: MarketSessionData, market: MarketSessionMarket): MarketSessionRow | null {
  return data.markets.find((m) => m.market === market) ?? null;
}

/** 국장 주간 세션 중(시가 동시호가 · 정규장 · 종가 동시호가 — 서버 달력 상태)인가. 이때 K200 야간선물은 지난밤 값이라 화면에서
 *  뺀다(정민님 11-01 "국장 장중에는 야간 세션 선물지수 보여줄 필요 없다"). 세션을 모르면 false(보여 둔다). */
export function krDaySession(data: MarketSessionData | null): boolean {
  const kr = data ? sessionRow(data, 'KR') : null;
  return kr?.state === 'OPEN_AUCTION' || kr?.state === 'REGULAR' || kr?.state === 'CLOSE_AUCTION';
}

/** 국장 주간 세션 중에 화면에서 빼는 지수 항목(야간선물). */
export const NIGHT_ONLY_KEYS: readonly string[] = ['KR_NIGHT_FUTURES'];
