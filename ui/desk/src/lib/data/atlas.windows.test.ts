/**
 * §21.3 E — 그래프 행의 창은 `<열>_<창>` 이름과 `row_windows` 의 창 값으로 읽는다(위치가 아님).
 * 같은 행을 창 5·20·60 배치로, 또 열 순서를 뒤섞어 실어도 20·60 값은 그대로이고 5 는 `w5` 로 온다.
 */
import { describe, expect, it } from 'vitest';
import { parseSectorGraph } from './atlas';
import { atlasEnvelope } from '../fixtures/index';

type Raw = { data: { columns: string[]; rows: unknown[][]; row_windows?: number[] } };

/** 이전 배치([20, 60]) 골든 → 창 5 를 더한 배치. 창 5 값은 표시가 나도록 별도 값. */
function widen(raw: Raw, shuffle: boolean): Raw {
  const old = raw.data.columns;
  const at = (row: unknown[], name: string) => row[old.indexOf(name)];
  const heads = ['ret', 'vs_field', 'vs_sector', 'pct'];
  const base = ['code', 'name', 'field', 'mcap', 'x', 'y', 'r', 'w_field_bp', 'w_sector_bp'];
  const tail = ['marks', 'w52', 'spans', 'logo', 'why'];
  let columns = [...base, ...heads.flatMap((h) => [5, 20, 60].map((w) => `${h}_${w}`)), ...tail];
  if (shuffle) columns = [...columns].reverse();
  const rows = raw.data.rows.map((row) =>
    columns.map((c) => {
      const m = /^(ret|vs_field|vs_sector|pct)_(5|20|60)$/.exec(c);
      if (m) return m[2] === '5' ? (m[1] === 'pct' ? 50 : 1.5) : at(row, c);
      if (c === 'marks') {
        const pair = at(row, 'marks') as number[] | null;
        return [-1, ...(pair ?? [0, 0])];
      }
      if (c === 'why') {
        const pair = at(row, 'why') as (number | null)[] | null;
        return pair === null ? null : [null, ...pair];
      }
      return at(row, c);
    }),
  );
  return { ...raw, data: { ...raw.data, columns, rows, row_windows: [5, 20, 60] } };
}

describe('그래프 행 창 — 이름·창 값으로 읽기(§21.3 E)', () => {
  const raw = atlasEnvelope('atlasGraphKr') as unknown as Raw;
  const before = parseSectorGraph(raw).data;

  for (const shuffle of [false, true]) {
    it(`창 5·20·60 배치${shuffle ? '(열 순서 뒤섞음)' : ''}에서도 20·60 값은 같고 5 는 w5 로`, () => {
      const after = parseSectorGraph(widen(structuredClone(raw), shuffle)).data;
      expect(after.row_windows).toEqual([5, 20, 60]);
      expect(after.rows.length).toBe(before.rows.length);
      after.rows.forEach((r, i) => {
        const b = before.rows[i];
        expect([r.ret, r.vs_field, r.vs_sector, r.pct, r.marks, r.why]).toEqual([b.ret, b.vs_field, b.vs_sector, b.pct, b.marks, b.why]);
        expect(r.w5).toEqual({ ret: 1.5, vs_field: 1.5, vs_sector: 1.5, pct: 50, mark: -1, why: null });
      });
    });
  }

  it('이전 서버(row_windows 없음)는 [20, 60] 으로 읽고 w5 = null', () => {
    expect(before.row_windows).toEqual([20, 60]);
    expect(before.rows.every((r) => r.w5 === null)).toBe(true);
  });

  it('창 열이 빠지거나 20·60 이 없으면 계약 오류', () => {
    const missing = widen(structuredClone(raw), false);
    const k = missing.data.columns.indexOf('ret_60');
    missing.data.columns.splice(k, 1);
    for (const row of missing.data.rows) row.splice(k, 1);
    expect(() => parseSectorGraph(missing)).toThrow(/ret_60/);
    const no60 = widen(structuredClone(raw), false);
    no60.data.row_windows = [5, 20];
    expect(() => parseSectorGraph(no60)).toThrow(/row_windows/);
  });
});
