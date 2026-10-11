/**
 * 계좌 성장곡선 표시 규칙 — 값 없는 날은 null(0 선 금지) + 사유, 출처·공백은 날 수로 묶는다.
 */
import { describe, expect, it } from 'vitest';
import type { CurvePoint } from '../../data/stage6';
import { basisSummary, capitalV1Summary, chartPoints, convertedDays, gapSummary, marketDays, splitCapitalV1 } from './view';

const days = marketDays([
  { date: '2026-09-22', value: '2000000', basis: 'MARKET_SAMPLE', change: null, blank_reason: null },
  { date: '2026-09-23', value: null, basis: 'NOT_RECORDED', change: null, blank_reason: '기록 전 표본' },
  { date: '2026-09-24', value: '1400000', basis: 'CASH_ONLY', change: '-600000', blank_reason: null },
  { date: '2026-09-25', value: null, basis: 'NOT_RECORDED', change: null, blank_reason: '기록 전 표본' },
]);
const word = (code: string) => ({ MARKET_SAMPLE: '표본', CASH_ONLY: '예수금' })[code] ?? code;

describe('성장곡선 점', () => {
  it('값 없는 날은 y null(선이 끊김) + 사유, 직전 대비는 서버 값', () => {
    const pts = chartPoints(days, word);
    expect(pts.map((p) => p.y)).toEqual([2000000, null, 1400000, null]);
    expect(pts[1].note).toBe('기록 전 표본');
    expect(pts[2]).toMatchObject({ delta: -600000, note: '예수금' });
  });

  it('공백·출처는 날 수로 묶는다', () => {
    expect(gapSummary(days)).toEqual({ count: 2, reasons: ['2일 — 기록 전 표본'] });
    expect(basisSummary(days, word)).toEqual(['표본 1일', '예수금 1일']);
  });
});

describe('원화 환산 곡선 — 자본 표본 판본(서버 schema_version 으로만)', () => {
  const point = (date: string, nav: string, schema: string | null, change: string | null, restated: string | null = null): CurvePoint => ({
    date,
    nav_krw: nav,
    schema_version: schema,
    restated_from: restated,
    status: 'OK',
    fx_status: 'OK',
    change,
    blank_reason: null,
  });
  const conv = convertedDays([
    point('2026-09-26', '3000000', 'capital_snapshot.v1', null),
    point('2026-09-27', '3010000', 'capital_snapshot.v1', '10000'),
    point('2026-09-28', '4200000', 'capital_snapshot.v2', '1190000', 'capital_snapshot.v1'),
    point('2026-09-29', '4250000', 'capital_snapshot.v2', '50000'),
  ]);
  const cword = (code: string) => ({ CAPITAL_SAMPLE: '자본 표본' })[code] ?? code;

  it('v1 날은 "미장 보유 미포함(v1)", v1 뒤 첫 날은 재계산 출처 · 전일 대비 판본 변경, 그 뒤는 그대로', () => {
    expect(chartPoints(conv, cword).map((p) => p.note)).toEqual([
      '자본 표본 · 미장 보유 미포함(v1)',
      '자본 표본 · 미장 보유 미포함(v1)',
      '자본 표본 · v1 표본을 다시 계산한 값 — 미장 보유 환산 포함(v2) · 전일 대비에 판본 변경이 섞임(직전 값은 미장 보유 미포함(v1))',
      '자본 표본',
    ]);
  });

  it('두 선 — v1 날만 · 나머지(값은 그대로), 요약 = 날 수 · 기간 · 재계산된 날', () => {
    const split = splitCapitalV1(conv, chartPoints(conv, cword))!;
    expect(split.v1.map((p) => [p.x, p.y])).toEqual([
      ['2026-09-26', 3000000],
      ['2026-09-27', 3010000],
    ]);
    expect(split.rest.map((p) => p.x)).toEqual(['2026-09-28', '2026-09-29']);
    expect(capitalV1Summary(conv)).toEqual({ count: 2, first: '2026-09-26', last: '2026-09-27', restated: 1 });
  });

  it('판본을 밝히지 않은 옛 서버(null)는 v1 로 보지 않는다 — 한 선, 표지 없음', () => {
    const old = convertedDays([point('2026-09-26', '3000000', null, null), point('2026-09-27', '3010000', null, '10000')]);
    expect(splitCapitalV1(old, chartPoints(old, cword))).toBeNull();
    expect(capitalV1Summary(old)).toBeNull();
    expect(chartPoints(old, cword).map((p) => p.note)).toEqual(['자본 표본', '자본 표본']);
  });
});
