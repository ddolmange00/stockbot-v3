/**
 * 브리핑 · 오늘 — 장전 · 장중 · 장마감 단계(정보구조 v2, 2026-10-21 정민님 "시간에 따라 자동 전환, 수동 선택도 가능").
 * 단계는 **고른 시장의** 백엔드 세션(ui.market_session.v1 — 러너가 부팅한 거래소 달력: 상태 · 그날 종류 · 구간표 · 다음 전환)만으로
 * 정한다. 화면 시계·시간표로 세션을 추정하지 않는다(휴장·특별 장시간은 달력이 이미 반영한 값).
 *   PRE_OPEN · OPEN_AUCTION → 장전 · REGULAR · CLOSE_AUCTION · HALTED → 장중 · AFTER_HOURS → 장마감
 *   CLOSED + 거래일 + 다음 전환이 그날 첫 구간(아직 열리기 전) → 장전, 그 밖의 CLOSED(마감 뒤) → 장마감
 *   주말 · 휴장 · 개별 휴장 → 장마감(지난 세션 결과 · 다음 세션 준비) + 달력 사유
 *   세션 미상(NOT_READY · 행 없음) → 자동 단계 없음(사유 그대로) — 화면은 마지막 선택(없으면 장전)을 보인다.
 */
import { sessionRow, type MarketSessionData, type MarketSessionRow, type SessionState } from '../../data/marketSession';
import type { BriefMarket } from '../../router.svelte';

export type BriefPhase = 'pre' | 'live' | 'close';
export const BRIEF_PHASES: readonly BriefPhase[] = ['pre', 'live', 'close'];
export const PHASE_LABEL: Record<BriefPhase, string> = { pre: '장전', live: '장중', close: '장마감' };

export interface PhasePick {
  /** 세션이 정한 단계(모르면 null). */
  auto: BriefPhase | null;
  /** 자동 단계 옆 한 줄 — "지금 장전 (08:00–09:00)" · "휴장 — 사유" · 판정 불가 사유. */
  note: string;
}

const STATE_PHASE: Partial<Record<SessionState, BriefPhase>> = {
  PRE_OPEN: 'pre',
  OPEN_AUCTION: 'pre',
  REGULAR: 'live',
  CLOSE_AUCTION: 'live',
  HALTED: 'live',
  AFTER_HOURS: 'close',
};

/** 시장 현지 HH:MM(달력 시간대 그대로 — 구간 경계 표기용). */
function localHm(iso: string, timeZone: string): string {
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return iso;
  try {
    return new Intl.DateTimeFormat('en-GB', { timeZone, hour: '2-digit', minute: '2-digit', hour12: false }).format(t);
  } catch {
    return iso;
  }
}

/** 지금 단계에 해당하는 구간(들)의 처음 – 끝(장중 = 정규장 · 동시호가, 장전 = 장전 · 시가 동시호가). */
function spanOf(row: MarketSessionRow, phase: BriefPhase): string | null {
  const ps = row.phases.filter((p) => (STATE_PHASE[p.state] ?? null) === phase);
  if (ps.length === 0) return null;
  return `${localHm(ps[0].from, row.time_zone)}–${localHm(ps[ps.length - 1].until, row.time_zone)}`;
}

/**
 * 다음 전환의 상태 말 — 계약 어휘 전부(O-29 11-04: 미장 장후에 "다음 CLOSED 20:00" 처럼 코드가 보였다 — CLOSED · 종가 동시호가 ·
 * 거래 정지가 표에 없었다). 빠진 상태가 있으면 타입 검사가 막는다.
 */
const NEXT_LABEL: Record<SessionState, string> = {
  PRE_OPEN: '장전',
  OPEN_AUCTION: '시가 동시호가',
  REGULAR: '정규장',
  CLOSE_AUCTION: '종가 동시호가',
  AFTER_HOURS: '장후',
  CLOSED: '장 닫힘',
  HALTED: '거래 정지',
};

function nextText(row: MarketSessionRow): string {
  if (!row.next) return '';
  return ` · 다음 ${NEXT_LABEL[row.next.state]} ${localHm(row.next.at, row.time_zone)}`;
}

const DAY_LABEL: Record<string, string> = { WEEKEND: '주말', HOLIDAY: '휴장일', AD_HOC_CLOSURE: '임시 휴장' };

export function marketPhase(ms: MarketSessionData | null, market: BriefMarket, blankReason: string | null = null): PhasePick {
  const name = market === 'KR' ? '국장' : '미장';
  if (ms === null) return { auto: null, note: `${name} 세션 판정 불가 — ${blankReason ?? '세션 값을 아직 받지 않음'}` };
  const row = sessionRow(ms, market);
  if (row === null) return { auto: null, note: `${name} 세션 판정 불가 — ${ms.blank_reason ?? '세션 행 없음'}` };
  if (row.status !== 'READY' || row.state === null) {
    return { auto: null, note: `${name} 세션 판정 불가 — ${row.blank_reason ?? ms.blank_reason ?? '달력 값 없음'}` };
  }
  if (row.day !== null && row.day !== 'TRADING_DAY') {
    const why = row.day_reason ? ` — ${row.day_reason}` : '';
    return { auto: 'close', note: `${name} ${DAY_LABEL[row.day] ?? row.day}${why} · 지난 세션 결과${nextText(row)}` };
  }
  const direct = STATE_PHASE[row.state];
  if (direct) {
    const span = spanOf(row, direct);
    return { auto: direct, note: `${name} 지금 ${PHASE_LABEL[direct]}${span ? ` (${span})` : ''}${direct === 'close' ? nextText(row) : ''}` };
  }
  // CLOSED(거래일): 다음 전환이 그날 첫 구간이면 아직 열리기 전.
  const first = row.phases[0] ?? null;
  const beforeOpen = first !== null && row.next !== null && Date.parse(row.next.at) <= Date.parse(first.from);
  if (beforeOpen) return { auto: 'pre', note: `${name} 개장 전${nextText(row)}` };
  return { auto: 'close', note: `${name} 지금 장마감${nextText(row)}` };
}

/** 수동 선택 — 탭(브라우저 세션)에만, 시장마다. 자동 단계가 바뀌면(장전 → 장중) 수동 선택을 지운다. */
const KEY = 'ddolx.brief.phase';

interface Kept {
  phase: BriefPhase;
  /** 고를 때의 자동 단계 — 세션이 넘어가면 수동 선택을 버린다. */
  auto: BriefPhase | null;
}

export function readManual(market: BriefMarket, auto: BriefPhase | null): BriefPhase | null {
  try {
    const raw = sessionStorage.getItem(`${KEY}.${market}`);
    if (!raw) return null;
    const k = JSON.parse(raw) as Kept;
    if (!BRIEF_PHASES.includes(k.phase) || k.auto !== auto) return null;
    return k.phase;
  } catch {
    return null;
  }
}

export function writeManual(market: BriefMarket, phase: BriefPhase | null, auto: BriefPhase | null): void {
  try {
    if (phase === null || phase === auto) sessionStorage.removeItem(`${KEY}.${market}`);
    else sessionStorage.setItem(`${KEY}.${market}`, JSON.stringify({ phase, auto } satisfies Kept));
  } catch {
    /* 화면 설정만 — 저장 못 해도 이번 화면은 그대로 */
  }
}

/**
 * 브리핑 머리 탭의 시장별 단계(2026-10-25 정민님 "국장 장 끝나면 국장 탭은 장마감, 미장 탭은 장전"). 국장 = 그 시장 세션 그대로
 * (`marketPhase`). 미장 = 제 세션이 장전 · 장중이면 그대로, 아니면 국장 기준으로 — 국장이 장전 · 장중이면 지난 미장 세션의 결과(장마감),
 * 국장이 끝났으면(주말 · 휴장 포함) 다음 미장 세션 준비(장전). 세션 미상이면 자동 단계 없음(사유 그대로).
 */
export function briefPhases(ms: MarketSessionData | null, blankReason: string | null = null): Record<BriefMarket, PhasePick> {
  const kr = marketPhase(ms, 'KR', blankReason);
  const us = marketPhase(ms, 'US', blankReason);
  if (us.auto === null || us.auto === 'pre' || us.auto === 'live' || kr.auto === null) return { KR: kr, US: us };
  const row = ms ? sessionRow(ms, 'US') : null;
  if (kr.auto === 'close') return { KR: kr, US: { auto: 'pre', note: `국장 장마감 뒤 — 다음 미장 세션 준비${row ? nextText(row) : ''}` } };
  return { KR: kr, US: { auto: 'close', note: `국장 ${PHASE_LABEL[kr.auto]} — 지난 미장 세션 결과${row ? nextText(row) : ''}` } };
}

/** 시장 현지 날짜(YYYY-MM-DD) — 다음 전환 시각의 그 시장 날짜. */
function localDate(iso: string, timeZone: string): string | null {
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return null;
  try {
    return new Intl.DateTimeFormat('en-CA', { timeZone, year: 'numeric', month: '2-digit', day: '2-digit' }).format(t);
  } catch {
    return null;
  }
}

/**
 * 탭 이름의 날짜(MM-DD) — 장전 = 다음 세션 날짜(다음 전환 시각의 현지 날짜), 장중 = 오늘 세션 날짜, 장마감 = 그날이 거래일이면 그 세션
 * 날짜, 아니면(주말 · 휴장) `lastClose`(지수 띠의 그 시장 대표 지수 확정 거래일 — 서버 값). 모르면 null(날짜 없이 이름만).
 */
export function phaseDate(ms: MarketSessionData | null, market: BriefMarket, phase: BriefPhase | null, lastClose: string | null): string | null {
  const row = ms ? sessionRow(ms, market) : null;
  const md = (d: string | null) => (d && /^\d{4}-\d{2}-\d{2}$/.test(d) ? d.slice(5) : null);
  if (phase === 'pre') return row?.next ? md(localDate(row.next.at, row.time_zone)) : null;
  if (phase === 'live') return md(row?.session_date ?? null);
  if (phase === 'close') {
    if (row && row.day === 'TRADING_DAY' && row.state === 'AFTER_HOURS') return md(row.session_date);
    if (row && row.day === 'TRADING_DAY' && row.phases.length > 0 && row.next && Date.parse(row.next.at) > Date.parse(row.phases[row.phases.length - 1].until)) return md(row.session_date);
    return md(lastClose);
  }
  return null;
}
