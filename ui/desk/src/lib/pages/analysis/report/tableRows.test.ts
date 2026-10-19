/**
 * 리포트 표 행 나누기(정민님 10-19) — 값 없는 행은 원인 코드별 한 줄, 값 있는 행은 그대로, 격자는 전부 빌 때만 묶음, 넓은 표 판정.
 */
import { describe, expect, it } from 'vitest';
import type { ReportTableRow } from '../../../data/companyReport';
import { splitRows, wideTable } from './tableRows';

const v = (id: string) => ({ evidence_id: id, blank: null }) as const;
const b = (code: string, detail: string) => ({ evidence_id: null, blank: { code, detail } }) as const;
const row = (id: string, cells: ReportTableRow['cells']): ReportTableRow => ({ id, label: id.toUpperCase(), cells });

describe('splitRows', () => {
  it('값 있는 행은 남기고(일부 빈칸 포함), 값 없는 행은 첫 빈칸 원인 코드별 한 묶음', () => {
    const rows = [
      row('cash', [v('A'), v('B')]),
      row('recv', [b('STATEMENTS_NOT_FETCHED', '계정 없음'), b('STATEMENTS_NOT_FETCHED', '계정 없음')]),
      row('cover', [v('C'), b('FIELD_NOT_FILED', '2026A 없음')]),
      row('inv', [b('STATEMENTS_NOT_FETCHED', '계정 없음'), b('STATEMENTS_NOT_FETCHED', '계정 없음')]),
      row('target', [b('CONSENSUS_MISSING', '목표가 없음'), b('CONSENSUS_HISTORY_NOT_PRODUCED', '이력 없음')]),
    ];
    const s = splitRows({ rows, blank: null }, 'PERIOD_GRID');
    expect(s.rows.map((r) => r.id)).toEqual(['cash', 'cover']);
    expect(s.empty.map((g) => [g.cause.code, g.labels])).toEqual([
      ['STATEMENTS_NOT_FETCHED', ['RECV', 'INV']],
      ['CONSENSUS_MISSING', ['TARGET']],
    ]);
    expect(s.empty[0].details).toEqual(['RECV — 계정 없음', 'INV — 계정 없음']);
  });

  it('격자(MATRIX)는 값이 하나라도 있으면 행을 빼지 않고, 전부 비면 한 줄', () => {
    const some = [row('r0', [v('A'), b('NO_RF', '무위험금리 없음')]), row('r1', [b('NO_RF', '무위험금리 없음'), b('NO_RF', '무위험금리 없음')])];
    expect(splitRows({ rows: some, blank: null }, 'MATRIX')).toEqual({ rows: some, empty: [] });
    const none = [row('r0', [b('NO_RF', '무위험금리 없음')]), row('r1', [b('NO_RF', '무위험금리 없음')])];
    const s = splitRows({ rows: none, blank: null }, 'MATRIX');
    expect(s.rows).toEqual([]);
    expect(s.empty).toHaveLength(1);
    expect(s.empty[0].labels).toEqual(['R0', 'R1']);
  });
});

describe('wideTable', () => {
  const cols = (n: number) => Array.from({ length: n }, (_, i) => ({ id: `c${i}`, label: `c${i}` }));
  it('열 8개 이상 표 · 열 6개 이상 목록 · 원문 인용 목록은 처음부터 한 줄 전체, 그 밖은 두 칸 배치(그린 뒤 넘치면 넓힘)', () => {
    expect(wideTable({ id: 'balance_sheet', columns: cols(5) }, 'PERIOD_GRID')).toBe(false);
    expect(wideTable({ id: 'multiples', columns: cols(7) }, 'STATS')).toBe(false);
    expect(wideTable({ id: 'earnings_quality', columns: cols(9) }, 'PERIOD_GRID')).toBe(true);
    expect(wideTable({ id: 'peers', columns: cols(7) }, 'LIST')).toBe(true);
    expect(wideTable({ id: 'convertibles', columns: cols(5) }, 'LIST')).toBe(false);
    expect(wideTable({ id: 'relations', columns: cols(3) }, 'LIST')).toBe(true);
    expect(wideTable({ id: 'dcf_sensitivity', columns: cols(5) }, 'MATRIX')).toBe(false);
  });
});
