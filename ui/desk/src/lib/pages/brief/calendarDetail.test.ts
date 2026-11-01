/**
 * 캘린더 상세 네 칸 · 지난 발표 막대(DESK-1101 §5-3 시안 B) — 서버 `versus` · `history` 를 화면 말로만 옮기는지 본다
 * (이전 대비는 서버 값, 기준 이름을 붙임, 예상이 없으면 서버 사유, 막대는 0 선 기준 · 이번 발표 강조).
 */
import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import type { CalendarHistory, CalendarReadingData, CalendarRow } from '../../data/briefing';
import CalendarDetail from './CalendarDetail.svelte';
import { detailFacts, historyBars } from './calendarDetail';

const NOW = Date.parse('2026-11-01T03:00:00Z');

function row(patch: Partial<CalendarRow> = {}): CalendarRow {
  return {
    id: 'US:BLS:NFP:2026-10-02',
    market: 'US',
    kind: 'MACRO',
    code: 'NFP',
    title: 'NFP',
    label: null,
    at: '2026-10-02T12:30:00Z',
    date: '2026-10-02',
    importance: 'HIGH',
    expected: { survey_consensus: 89, consensus_source: 'FAIRECONOMY_WEEKLY_EXPORT', consensus_captured_at: null, model_nowcast: null, model_nowcast_source: null, model_nowcast_as_of: null },
    expectation_source: { status: 'SURVEY', survey_source_label: 'FairEconomy 주간 공개 일정 — 발표 전 수집' },
    actual: 29,
    unit: '천명',
    released_at: '2026-10-02T12:30:00Z',
    previous: null,
    interpretation: { what_changed: 'BELOW_CONSENSUS' },
    reaction: null,
    earnings: null,
    source: null,
    has_release_reading: true,
    blank_reason: null,
    ...patch,
  };
}

const history: CalendarHistory = {
  market: 'US',
  code: 'NFP',
  unit: '천명',
  unit_blank_reason: null,
  rows: [
    { id: 'US:BLS:NFP:2026-08-07', date: '2026-08-07', at: null, released_at: null, actual: -10, previous: null },
    { id: 'US:BLS:NFP:2026-09-04', date: '2026-09-04', at: null, released_at: null, actual: 133, previous: -23 },
    { id: 'US:BLS:NFP:2026-10-02', date: '2026-10-02', at: null, released_at: null, actual: 29, previous: null },
  ],
  rows_blank_reason: null,
};

function read(patch: Partial<CalendarReadingData> = {}): CalendarReadingData {
  return {
    id: 'US:BLS:NFP:2026-10-02',
    release_reading: null,
    release_reading_blank_reason: null,
    versus: {
      actual: 29,
      actual_blank_reason: null,
      previous: 133,
      previous_blank_reason: null,
      previous_basis: 'PRIOR_RELEASE',
      prior_release: { id: 'US:BLS:NFP:2026-09-04', date: '2026-09-04', actual: 133 },
      prior_release_blank_reason: null,
      change: -104,
      change_blank_reason: null,
    },
    history,
    ...patch,
  };
}

const by = (facts: ReturnType<typeof detailFacts>, key: string) => facts.find((f) => f.key === key)!;

describe('캘린더 상세 네 칸', () => {
  it('실제(예상 대비 결과 말) · 이전(직전 발표 실제치 — 기준 이름) · 예상(설문 · 출처) · 이전 대비(서버 계산, 하락 파랑)', () => {
    const f = detailFacts(row(), read(), NOW);
    expect(f.map((x) => x.key)).toEqual(['actual', 'previous', 'expected', 'change']);
    expect(by(f, 'actual')).toMatchObject({ value: '29 천명' });
    expect(by(f, 'actual').sub).toMatch(/^예상 하회 · /);
    expect(by(f, 'previous')).toMatchObject({ value: '133 천명', sub: '직전 발표 실제치 · 09.04 (금)' });
    expect(by(f, 'expected')).toMatchObject({ value: '89 천명', sub: 'FairEconomy 주간 공개 일정 — 발표 전 수집' });
    expect(by(f, 'change')).toMatchObject({ value: '−104 천명', tone: 'down', sub: '직전 발표 대비' });
  });

  it('원천 이전값이 있으면 그 값과 그 기준, 예상이 없으면 서버 사유(0 이 아니다)', () => {
    const f = detailFacts(
      row({ expected: null, expectation_source: { status: 'NO_SOURCE', reason: '국장 지표의 설문 예상치를 공개하는 원천 없음(유료 설문만 존재) — 공식 일정만' } }),
      read({ versus: { ...read().versus!, previous: -23, previous_basis: 'SOURCE_PREVIOUS', change: 52 } }),
      NOW,
    );
    expect(by(f, 'previous')).toMatchObject({ value: '−23 천명', sub: '이번 발표 자료의 이전값' });
    expect(by(f, 'expected')).toMatchObject({ value: null, why: '국장 지표의 설문 예상치를 공개하는 원천 없음(유료 설문만 존재) — 공식 일정만' });
    expect(by(f, 'change')).toMatchObject({ value: '+52 천명', tone: 'up' });
  });

  it('발표 전 = 실제 · 이전 대비 없음(서버 사유), 이전 서버(versus 없음)면 그렇다고', () => {
    const later = row({ id: 'US:BLS:NFP:2026-11-06', at: '2026-11-06T13:30:00Z', date: '2026-11-06', actual: null, released_at: null, interpretation: null });
    const f = detailFacts(later, read({ versus: { ...read().versus!, actual: null, change: null, change_blank_reason: '발표 전 — 이전 대비는 발표 뒤' } }), NOW);
    expect(by(f, 'actual')).toMatchObject({ value: null, why: '발표 전' });
    expect(by(f, 'change')).toMatchObject({ value: null, why: '발표 전 — 이전 대비는 발표 뒤' });
    expect(by(detailFacts(later, null, NOW), 'change').why).toBe('이 서버 판이 이전 대비를 싣지 않음');
  });
});

describe('CalendarDetail 렌더(읽기 경로 받기 전)', () => {
  const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');
  it('이름(나라) · 네 칸 · 결정론 해석 — 이전 대비는 서버 값이 올 때까지 표지(화면이 빼지 않는다)', () => {
    const body = text(render(CalendarDetail, { props: { row: row(), uid: 't' } }).body);
    expect(body).toContain('미국');
    expect(body).toContain('실제 29 천명');
    expect(body).toContain('예상 89 천명');
    expect(body).toContain('예상 하회');
    expect(body).not.toContain('−104');
  });

  it('실적 행 = 네 칸 없이 발표 전 한 줄', () => {
    const earn = row({ id: 'US:EARN:AAPL:2026-11-20', kind: 'EARNINGS', code: 'AAPL', title: 'AAPL', at: '2099-01-01T21:00:00Z', actual: null, interpretation: null, expected: null });
    const body = text(render(CalendarDetail, { props: { row: earn, uid: 't' } }).body);
    expect(body).toContain('발표 전');
    expect(body).not.toContain('이전 대비');
  });
});

describe('지난 발표 막대', () => {
  it('0 선 위 · 아래 칸 비율 = 최댓값 · 최솟값, 막대 높이 = 그 칸 안 비율, 이번 발표 강조 · 이름표', () => {
    const b = historyBars(history, 'US:BLS:NFP:2026-10-02')!;
    expect([b.shown, b.total]).toEqual([3, 3]);
    expect(b.pos).toBeCloseTo(133 / 143);
    expect(b.neg).toBeCloseTo(10 / 143);
    expect(b.cols.map((c) => [c.upH, c.downH])).toEqual([
      [null, 1],
      [1, null],
      [29 / 133, null],
    ]);
    expect(b.cols.map((c) => c.current)).toEqual([false, false, true]);
    expect(b.cols[2].label).toBe('26.10');
  });

  it('최근 max 회만(보인 수 · 전체 수), 발표가 없으면 null', () => {
    const many: CalendarHistory = { ...history, rows: Array.from({ length: 40 }, (_, i) => ({ id: `r${i}`, date: `2025-01-${String((i % 28) + 1).padStart(2, '0')}`, at: null, released_at: null, actual: i + 1, previous: null })) };
    const b = historyBars(many, 'r39', 36)!;
    expect([b.shown, b.total]).toEqual([36, 40]);
    expect(b.cols[0].id).toBe('r4');
    expect(b.neg).toBe(0);
    expect(b.cols.filter((c) => c.label !== null).length).toBeLessThanOrEqual(10);
    expect(historyBars({ ...history, rows: [] }, 'x')).toBeNull();
    expect(historyBars(null, 'x')).toBeNull();
  });
});
