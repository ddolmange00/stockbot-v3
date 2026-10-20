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

function nextText(row: MarketSessionRow): string {
  if (!row.next) return '';
  const label: Partial<Record<SessionState, string>> = { PRE_OPEN: '장전', OPEN_AUCTION: '시가 동시호가', REGULAR: '정규장', AFTER_HOURS: '장후' };
  return ` · 다음 ${label[row.next.state] ?? row.next.state} ${localHm(row.next.at, row.time_zone)}`;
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
