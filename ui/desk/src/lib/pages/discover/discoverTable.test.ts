/**
 * 종목 발굴 표 부품(FIX-1021 B5) — 그룹 거르기는 서버 행을 빼기만, 근거 줄은 충족 조건의 서버 부분 그대로, 팩터 칸은 생산자 원값.
 */
import { describe, expect, it } from 'vitest';
import type { DiscoverRow, FactorCell, GemCell } from '../../data/discover';
import { axisPairs, evidenceLines, factorLine, flagText, rowsOf } from './discoverTable';

const cell = (verdict: string, parts: [string, string][] = []): GemCell => ({
  verdict,
  parts: parts.map(([part, value]) => ({ id: part, part, verdict, value, inputs: ['financials'], source: '정기보고서', as_of: '2026-06-30' })),
});

function row(code: string, groups: string[], conditions: DiscoverRow['conditions'] = null, factor: FactorCell | null = null): DiscoverRow {
  return { code, name: code, sector: null, groups, catalyst_kinds: [], grade: null, met: null, unknown: null, conditions, factor, reasons: {} };
}

const factor: FactorCell = {
  position: 3,
  composite_score: 91.234,
  trading_date: '2026-10-20',
  flags: ['consolidated_scale_suspect'],
  close: 70100,
  close_date: '20261020',
  fiscal_period_end: '2026-06-30',
  market_cap_100m: 12_345,
  median_turnover_krw: 3.4e9,
  family_scores: null,
  axis_values: { book_to_price: 0.81, earnings_yield: 0.12 },
  axis_percentiles: { book_to_price: 90.4, earnings_yield: 99.8, book_to_price_blank_reason: 'x' },
};

describe('종목 발굴 표', () => {
  it('그룹 거르기는 서버 순서 그대로 빼기만 한다', () => {
    const rows = [row('A', ['QUALITY']), row('B', ['FACTOR_TOP']), row('C', ['QUALITY', 'CATALYST'])];
    expect(rowsOf(rows, 'all').map((r) => r.code)).toEqual(['A', 'B', 'C']);
    expect(rowsOf(rows, 'QUALITY').map((r) => r.code)).toEqual(['A', 'C']);
    expect(rowsOf(rows, 'HIDDEN_GEM')).toEqual([]);
  });

  it('근거 줄 = 충족한 조건의 부분만(①, ③, ②, ④ 순) — 미충족 조건은 근거가 아니다', () => {
    const r = row('A', ['QUALITY', 'CATALYST'], {
      quality: cell('MET', [['영업이익(최근 4분기) > 0', '영업이익 1200']]),
      neglect: cell('NOT_MET', [['최근 6개월 리포트 0건', '리포트 1건']]),
      catalyst: cell('MET', [['자사주 직접취득', '2026-08-20 공시']]),
      chart: cell('UNKNOWN', [['차트', '계산 중']]),
    });
    expect(evidenceLines(r).map((e) => [e.condition, e.value])).toEqual([
      ['quality', '영업이익 1200'],
      ['catalyst', '2026-08-20 공시'],
    ]);
    expect(evidenceLines(r)[0]).toMatchObject({ source: '정기보고서', as_of: '2026-06-30' });
    expect(evidenceLines(row('B', ['FACTOR_TOP']))).toEqual([]);
  });

  it('팩터 칸은 생산자 원값(순위 · 점수 · 시총 · 거래대금 · 종가) · 축 짝에서 사유 키는 뺀다', () => {
    const line = factorLine(factor, 'KR');
    expect(line[0]).toBe('순위 3');
    expect(line.some((t) => t.startsWith('시총 '))).toBe(true);
    expect(line.some((t) => t.startsWith('거래대금 '))).toBe(true);
    expect(line.at(-1)).toContain('(20261020)');
    expect(axisPairs(factor).map((a) => a.axis)).toEqual(['book_to_price', 'earnings_yield']);
    expect(flagText('consolidated_scale_suspect')).toBe('연결이익·시총 규모 의심');
    expect(flagText('other_flag')).toBe('other_flag');
  });
});
