/**
 * AI 시장 판독 구획 고르기(readView.ts) — 정민님 2026-11-03 17:1x "이건 왜이러지? 오늘 11/3인데": 장 마감 뒤 서버 기본 세션이 11-04 로
 * 넘어가면 머리가 "KR 2026-11-04 시장 판독 없음"이었다. 가장 최근 판독을 그 날짜 · 다음 판독 시각과 함께, 없으면 규칙 판정임을 밝힌다.
 */
import { describe, expect, it } from 'vitest';
import type { AiSelectionData } from '../../data/aiSelection';
import { parseRuntimeDetail } from '../../data/runtime';
import { fixtureRuntime } from '../../fixtures/index';
import { nextRunText, readView, type PrevRead } from './readView';

/** 견본 = 국장 11-03 세션, 장전 판독 있음. */
const day1103 = (): AiSelectionData => parseRuntimeDetail('aiSelection', structuredClone(fixtureRuntime('a', { kind: 'aiSelection', market: 'KR' }))).data as AiSelectionData;

/** 지금 깔린 서버의 장 마감 뒤 답 — 기본 세션 11-04, 실행 전, 판독 없음, 지난 세션 = 11-03(마감 11-04 08:44 KST). */
function after1103Close(over: Partial<AiSelectionData> = {}): AiSelectionData {
  return {
    ...day1103(),
    session: '2026-11-04',
    previous_session: '2026-11-03',
    status: 'NONE',
    run: null,
    running: null,
    stalled: null,
    deadline_at: '2026-11-03T23:44:00.000Z',
    market_read: null,
    market_read_blank_reason: 'KR 2026-11-04 시장 판독 없음 — 이 세션 AI 선정 전이거나 판독이 실패함',
    ...over,
  };
}

const at1715 = Date.parse('2026-11-03T08:15:00Z'); // 11-03 17:15 KST
const prevOk = (): PrevRead => ({ session: '2026-11-03', data: day1103(), error: null });

describe('readView — AI 시장 판독 구획', () => {
  it('이 세션 판독이 있으면 그것 — 머리 = 그 세션 · 판독 시각', () => {
    const v = readView(day1103(), null, null, at1715);
    expect(v.kind).toBe('read');
    if (v.kind !== 'read') return;
    expect(v.own).toBe(true);
    expect(v.session).toBe('2026-11-03');
    expect(v.meta.text.startsWith('11.03 세션 · ')).toBe(true);
    expect(v.meta.tone).toBe('ok');
  });

  it('장 마감 뒤 다음 세션(11-04)에 판독이 없으면 11-03 판독을 그 날짜 · 다음 판독 시각과 함께 — 미래 날짜 "없음"을 머리로 세우지 않는다', () => {
    const v = readView(after1103Close(), null, prevOk(), at1715);
    expect(v.kind).toBe('read');
    if (v.kind !== 'read') return;
    expect(v.own).toBe(false);
    expect(v.session).toBe('2026-11-03');
    expect(v.read).toEqual(day1103().market_read);
    expect(v.meta.text).toBe('11.03 장전 판독 · 다음 판독 11.04 08:33');
    expect(v.meta.text).not.toContain('없음');
    expect(v.meta.tip).toContain('마감');
  });

  it('지난 판독을 받는 중이면 게이지를 먼저 띄우지 않는다 · 다른 세션 답(옛 요청)은 쓰지 않는다', () => {
    expect(readView(after1103Close(), null, { session: '2026-11-03', data: null, error: null }, at1715)).toMatchObject({ kind: 'wait', meta: { text: '다음 판독 11.04 08:33' } });
    expect(readView(after1103Close(), null, { session: '2026-10-31', data: day1103(), error: null }, at1715).kind).toBe('wait');
  });

  it('AI 판독이 하나도 없으면 머리 = 규칙 판정, 까닭 한 줄(이 세션 실행 전 · 그 전 기록 없음)', () => {
    const v = readView(after1103Close({ previous_session: null }), null, null, at1715);
    expect(v.kind).toBe('rule');
    if (v.kind !== 'rule') return;
    expect(v.meta.text).toBe('규칙 판정 — AI 판독 없음');
    expect(v.why).toBe('AI 판독 없음 — 11.04 세션 판독은 11.04 08:33 실행 뒤 · 그 전 세션 AI 선정 기록 없음');
    expect(v.why).not.toContain('2026-11-04 시장 판독 없음');
  });

  it('지난 세션에도 판독이 없거나 조회가 실패하면 그 까닭을 같은 한 줄에', () => {
    const noRead: PrevRead = { session: '2026-11-03', data: { ...day1103(), market_read: null, market_read_blank_reason: 'KR 2026-11-03 시장 판독 없음 — 판독 실패' }, error: null };
    const a = readView(after1103Close(), null, noRead, at1715);
    expect(a).toMatchObject({ kind: 'rule', meta: { text: '규칙 판정 — AI 판독 없음' } });
    if (a.kind === 'rule') expect(a.why).toContain('11.03 판독도 없음 — KR 2026-11-03 시장 판독 없음 — 판독 실패');
    const b = readView(after1103Close(), null, { session: '2026-11-03', data: null, error: '연결 끊김' }, at1715);
    if (b.kind === 'rule') expect(b.why).toContain('지난 판독(11.03) 조회 실패 — 연결 끊김');
    expect(b.kind).toBe('rule');
  });

  it('도는 중 · 끝났는데 없음 — 지난 판독을 보이되 머리가 그 상태를 말한다(없음은 지난 마감 뒤에만, 경고 색)', () => {
    const running = readView(after1103Close({ status: 'RUNNING', running: { status: 'RUNNING', started_at: '2026-11-03T23:33:00.000Z', finished_at: null, eligible: null, reviewed: null, reused: null, missing: null } as never }), null, prevOk(), Date.parse('2026-11-03T23:35:00Z'));
    expect(running).toMatchObject({ kind: 'read', own: false, meta: { tone: 'ok', text: '11.03 장전 판독 · 11.04 판독 도는 중' } });
    const missed = readView(after1103Close({ status: 'COMPLETE' }), null, prevOk(), Date.parse('2026-11-04T00:00:00Z'));
    expect(missed).toMatchObject({ kind: 'read', own: false, meta: { tone: 'warn', text: '11.03 장전 판독 · 11.04 판독 없음' } });
    // 실행 기록 없이 마감이 지났으면 실행 전이라 하지 않는다.
    const late = readView(after1103Close(), null, prevOk(), Date.parse('2026-11-04T00:00:00Z'));
    expect(late).toMatchObject({ meta: { tone: 'warn', text: '11.03 장전 판독 · 11.04 판독 없음' } });
  });

  it('조회 실패 · 받기 전', () => {
    expect(readView(null, '502', null, at1715)).toMatchObject({ kind: 'rule', why: 'AI 선정 조회 실패 — 502', meta: { text: '규칙 판정 — AI 판독 없음' } });
    expect(readView(null, null, null, at1715)).toMatchObject({ kind: 'wait', text: '받는 중' });
  });

  it('정기 실행 시각 = config/ai_selection.v1.json schedule — 국장 그 세션 08:33, 미장 08:06 ET(월요일 세션은 토요일 실행이라 날짜 대신 세션)', () => {
    expect(nextRunText('KR', '2026-11-04')).toBe('11.04 08:33');
    expect(nextRunText('US', '2026-11-09')).toBe('11.09 세션 · 08:06 ET');
  });
});
