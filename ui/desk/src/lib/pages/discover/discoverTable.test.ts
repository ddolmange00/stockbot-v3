/**
 * 종목 발굴 표 부품(FIX-1021 B5) — 그룹 거르기는 서버 행을 빼기만, 근거 줄은 충족 조건의 서버 부분 그대로, 팩터 칸은 생산자 원값.
 */
import { describe, expect, it } from 'vitest';
import type { DiscoverRow, FactorCell, GemCell } from '../../data/discover';
import { axisPairs, conditionSummary, dateWord, evidenceLines, evidenceValue, factorLine, flagText, rowsOf, sourceWord, topShare } from './discoverTable';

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
    expect(line.at(-1)).toMatch(/\((10\.20|2026\.10\.20)\)$/);
    expect(axisPairs(factor).map((a) => a.axis)).toEqual(['book_to_price', 'earnings_yield']);
    expect(flagText('consolidated_scale_suspect')).toBe('연결이익·시총 규모 의심');
    expect(flagText('other_flag')).toBe('other_flag');
  });

  it('근거 글: 원천 설명 뒤 id 는 DART · SEC 말로, 큰 금액은 억 · 달러, 1,000 이상 수는 쉼표, 날짜는 그대로', () => {
    expect(sourceWord('정기보고서 재무제표(최근 4분기 · 기말) · 2026-06-30 기말 · 제출 2026-08-13 · dart_openapi:fnlttSinglAcntAll:CFS')).toBe('DART 연결 재무');
    expect(sourceWord('정기보고서 재무제표(최근 4분기 · 기말) · 2026-06-30 기말 · sec_edgar:companyfacts:us-gaap')).toBe('SEC 재무');
    expect(sourceWord('투자자별 순매수(수량·금액) · 20거래일 평균 거래대금')).toBe('투자자별 순매수');
    expect(sourceWord('core_screen_rows.median_turnover_krw')).toBe('회사순위 표');
    expect(evidenceValue('영업이익 72578086620', '영업이익(최근 4분기) > 0', 'KR')).toBe('영업이익 726억 원');
    expect(evidenceValue('SMA50 30737.00 · SMA150 31155.33', 'SMA50 > SMA150', 'KR')).toBe('SMA50 30,737 · SMA150 31,155');
    expect(evidenceValue('2026-04-26 이후 리포트 1건', '최근 6개월 리포트 0건', 'KR')).toBe('2026-04-26 이후 리포트 1건');
    expect(evidenceValue('중앙 거래대금 2027557225 KRW ≥ 중앙값 246895175 KRW', '거래대금', 'KR')).not.toMatch(/KRW|\d{7}/);
    expect(evidenceValue('종가 48.13 · 52주 고가 52.24', '52주 고가', 'US')).toBe('종가 48.13 · 52주 고가 52.24');
  });

  it('조건 요약은 판정별로 묶고 날짜 · 백분위는 읽는 말로', () => {
    const r = row('A', [], {
      quality: cell('MET'),
      neglect: cell('NOT_MET'),
      catalyst: cell('MET'),
      chart: cell('UNKNOWN'),
    });
    expect(conditionSummary(r)).toEqual([
      { word: '충족', labels: ['실적·재무', '촉매'] },
      { word: '미충족', labels: ['소외'] },
      { word: '판정 불가', labels: ['차트'] },
    ]);
    expect(dateWord('2026-10-23', 2026)).toBe('10.23');
    expect(dateWord('20251023', 2026)).toBe('2025.10.23');
    expect(topShare(80.29)).toBe('상위 20%');
    expect(topShare(null)).toBeNull();
  });
});
