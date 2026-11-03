/**
 * AI 시장 판독 구획(ReadZone)이 무엇을 보일지 — 순수 함수(정민님 2026-11-03 17:1x "이건 왜이러지? 오늘 11/3인데").
 * 장이 끝나면 서버 기본 세션이 다음 세션으로 넘어가는데(11-04), 그 세션의 판독은 다음 장전 실행에서야 생긴다 — 그 사이 구획이
 * 미래 날짜 + "없음"(KR 2026-11-04 시장 판독 없음)을 머리로 세웠고, 그 자리의 게이지(규칙 판정)가 AI 판정처럼 보였다.
 * 고르는 순서:
 *   1 이 세션의 판독이 있으면 그것(머리 = 세션 · 판독 시각). 서버 기본 세션이 장 마감 뒤에도 그날이면 그날 판독이 여기서 바로 고른다.
 *   2 없으면 서버가 알려 준 지난 세션(`previous_session` — AI 선정 파일이 있는 가장 최근 세션)의 판독을 그 날짜와 함께
 *     (머리 = "11.03 장전 판독 · 다음 판독 11.04 08:33").
 *   3 둘 다 없으면 까닭 한 줄 + 규칙 판정 게이지 — 머리는 '규칙 판정'(AI 판독이 아님을 밝힌다).
 * 판독 문장 · 국면은 서버 저장본 그대로 — 여기서는 어느 저장본을 보일지와 날짜 · 실행 시각 말만 고른다(AGENTS §3).
 */
import type { AiMarket, AiMarketRead, AiSelectionData } from '../../data/aiSelection';
import { kstHm, tradeDay } from '../../format';
import type { ZoneLine } from './view';

/**
 * 정기 실행 시각 — `config/ai_selection.v1.json` `schedule` 의 말 그대로(국장 "월–금 08:33 KST", 미장 "08:06 ET 화–토 … 월요일 세션은
 * 토요일 실행"). 서버 답에는 실행 시각이 없다(`deadline_at` 은 마감 — 국장 08:44 · 미장 08:20 ET — 이지 실행이 아님). 설정이 바뀌면 같이 바꾼다.
 */
export const AI_RUN_AT: Record<AiMarket, string> = { KR: '08:33', US: '08:06 ET' };

/** 세션의 정기 판독 시각 말 — 국장 = 그 세션 날 08:33, 미장 = 그 세션 장전 08:06 ET(월요일 세션은 토요일에 돌아 날짜를 붙이지 않는다). */
export function nextRunText(market: AiMarket, session: string): string {
  return market === 'KR' ? `${tradeDay(session)} ${AI_RUN_AT.KR}` : `${tradeDay(session)} 세션 · ${AI_RUN_AT.US}`;
}

/** 지난 세션 판독 조회 한 벌(TodayBoard 가 `previous_session` 으로 한 번 묻는다). `data`·`error` 둘 다 null = 받는 중. */
export interface PrevRead {
  session: string;
  data: AiSelectionData | null;
  error: string | null;
}

export type ReadView =
  /** 판독을 보인다 — `own` = 이 세션 것, 아니면 지난 세션 것(머리에 그 날짜). */
  | { kind: 'read'; read: AiMarketRead; session: string | null; own: boolean; meta: ZoneLine }
  /** 아직 받는 중 — 게이지를 먼저 띄웠다 바꾸지 않는다. */
  | { kind: 'wait'; text: string; meta: ZoneLine }
  /** AI 판독이 하나도 없음 — 까닭 한 줄 + 규칙 판정 게이지. */
  | { kind: 'rule'; why: string; meta: ZoneLine };

/** 이 세션 판독이 없는 까닭 — 실행 전(다음 판독 시각) · 도는 중 · 끝났는데 없음(서버 사유). */
function pending(cur: AiSelectionData, nowMs: number): { state: 'before' | 'running' | 'missed'; head: string; line: string; why: string } {
  const s = cur.session;
  const serverWhy = cur.market_read_blank_reason ?? cur.session_blank_reason ?? cur.blank_reason ?? '시장 판독 없음';
  if (s === null) return { state: 'missed', head: '세션 없음', line: serverWhy, why: serverWhy };
  const day = tradeDay(s);
  if (cur.running !== null || cur.status === 'RUNNING') {
    return { state: 'running', head: `${day} 판독 도는 중`, line: `${day} 세션 판독 도는 중`, why: `${day} 세션 AI 선정이 도는 중` };
  }
  const deadline = cur.deadline_at === null ? null : Date.parse(cur.deadline_at);
  if (cur.status === 'NONE' && (deadline === null || !Number.isFinite(deadline) || nowMs < deadline)) {
    const run = nextRunText(cur.market, s);
    const dl = cur.deadline_at ? ` · 마감 ${kstHm(cur.deadline_at, nowMs)}` : '';
    return { state: 'before', head: `다음 판독 ${run}`, line: `${day} 세션 판독은 ${run} 실행 뒤`, why: `${day} 세션 AI 선정 실행 전 — 정기 실행 ${run}${dl}` };
  }
  return { state: 'missed', head: `${day} 판독 없음`, line: serverWhy, why: serverWhy };
}

export function readView(cur: AiSelectionData | null, curError: string | null, prev: PrevRead | null, nowMs: number): ReadView {
  if (cur === null) {
    if (curError !== null) {
      const why = `AI 선정 조회 실패 — ${curError}`;
      return { kind: 'rule', why, meta: { tone: 'muted', text: '규칙 판정 — AI 판독 없음', tip: why } };
    }
    return { kind: 'wait', text: '받는 중', meta: { tone: 'muted', text: '', tip: '' } };
  }
  const own = cur.market_read;
  if (own !== null) {
    const at = own.decided_at ? `${kstHm(own.decided_at, nowMs)} 판독` : '판독 시각 없음';
    const session = cur.session ? `${tradeDay(cur.session)} 세션` : null;
    return { kind: 'read', read: own, session: cur.session, own: true, meta: { tone: 'ok', text: [session, at].filter(Boolean).join(' · '), tip: 'AI 최종 선정의 장전 시장 판독 — 선정 저장소의 저장본' } };
  }
  const p = pending(cur, nowMs);
  const asked = prev !== null && cur.previous_session !== null && prev.session === cur.previous_session ? prev : null;
  const old = asked !== null && asked.data !== null && asked.data.session === asked.session ? asked.data.market_read : null;
  if (asked !== null && old !== null) {
    const day = tradeDay(asked.session);
    const at = old.decided_at ? `${kstHm(old.decided_at, nowMs)} 판독` : '판독 시각 없음';
    return {
      kind: 'read',
      read: old,
      session: asked.session,
      own: false,
      meta: { tone: p.state === 'missed' ? 'warn' : 'ok', text: `${day} 장전 판독 · ${p.head}`, tip: `${day} 세션 ${at} — 가장 최근 AI 시장 판독(선정 저장소의 저장본) · ${p.why}` },
    };
  }
  if (cur.previous_session !== null && (asked === null || (asked.data === null && asked.error === null))) {
    return { kind: 'wait', text: `지난 판독(${tradeDay(cur.previous_session)}) 받는 중`, meta: { tone: 'muted', text: p.head, tip: p.why } };
  }
  // 지난 판독도 없음 — 왜 없는지 한 줄(이 세션 까닭 · 지난 세션 까닭), 머리는 규칙 판정.
  const before =
    cur.previous_session === null
      ? '그 전 세션 AI 선정 기록 없음'
      : asked?.error
        ? `지난 판독(${tradeDay(cur.previous_session)}) 조회 실패 — ${asked.error}`
        : `${tradeDay(cur.previous_session)} 판독도 없음${asked?.data?.market_read_blank_reason ? ` — ${asked.data.market_read_blank_reason}` : ''}`;
  // 끝났는데 없음 = 서버 사유가 이미 "… 시장 판독 없음 — …" 이라 앞말을 겹치지 않는다.
  const why = p.state === 'missed' ? `${p.line} · ${before}` : `AI 판독 없음 — ${p.line} · ${before}`;
  return { kind: 'rule', why, meta: { tone: 'muted', text: '규칙 판정 — AI 판독 없음', tip: why } };
}
