/**
 * §21.3 E·I — 그래프 행의 창은 `<열>_<창>` 이름과 `row_windows` 의 창 값으로 읽고(위치가 아님),
 * 부모 안 비중은 단계마다 `share_of_parent_bp`. 골든이 어느 서버 배치든(재생성 전·후) 같은 결과가 나오게
 * 먼저 이전 배치([20, 60] · 비중 없음)로 줄인 뒤, 그 위에 창 5 를 더한 배치·열 순서를 뒤섞은 배치를 만든다.
 */
import { describe, expect, it } from 'vitest';
import { parseSectorGraph } from './atlas';
import { atlasEnvelope } from '../fixtures/index';

type Doc = Record<string, unknown> & { columns: string[]; rows: unknown[][]; row_windows?: number[]; sectors: Record<string, unknown>[]; fields: Record<string, unknown>[] };
type Raw = { data: Doc };

const SHARE_KEYS = ['share_of_parent_bp', 'share_blank_reason', 'share_coverage'];

/** 이전 서버 배치 — 창 20·60 열만, `marks`·`why` 는 [20, 60], 비중 칸 없음. */
function narrow(raw: Raw): Raw {
  const d = raw.data;
  const windows = d.row_windows ?? [20, 60];
  const keep = d.columns.map((c, i) => [c, i] as const).filter(([c]) => !/_(5)$/.test(c) && c !== 'share_of_parent_bp');
  const pick = (v: unknown) => (Array.isArray(v) ? [v[windows.indexOf(20)], v[windows.indexOf(60)]] : v);
  const rows = d.rows.map((row) =>
    keep.map(([c, i]) => {
      if (c === 'marks') {
        const m = pick(row[i]) as number[] | null;
        return m && m.some((x) => x !== 0) ? m : null;
      }
      if (c === 'why') {
        const w = pick(row[i]) as (number | null)[] | null;
        return w && w.some((x) => x !== null) ? w : null;
      }
      return row[i];
    }),
  );
  const strip = (o: Record<string, unknown>) => Object.fromEntries(Object.entries(o).filter(([k]) => !SHARE_KEYS.includes(k)));
  const rest = Object.fromEntries(Object.entries(d).filter(([k]) => k !== 'row_windows' && k !== 'share_coverage'));
  return { ...raw, data: { ...(rest as Doc), columns: keep.map(([c]) => c), rows, sectors: d.sectors.map(strip), fields: d.fields.map(strip) } };
}

/** 이전 배치 → 창 5 를 더한 배치. 창 5 값은 표시가 나도록 별도 값. */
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

const golden = atlasEnvelope('atlasGraphKr') as unknown as Raw;
const old = narrow(structuredClone(golden));

describe('그래프 행 창 — 이름·창 값으로 읽기(§21.3 E)', () => {
  const before = parseSectorGraph(old).data;

  it('지금 골든도 계약대로 읽힌다(20·60 값은 줄인 배치와 같다)', () => {
    const now = parseSectorGraph(structuredClone(golden)).data;
    now.rows.forEach((r, i) => {
      const b = before.rows[i];
      expect([r.code, r.ret, r.vs_field, r.vs_sector, r.pct, r.marks, r.why]).toEqual([b.code, b.ret, b.vs_field, b.vs_sector, b.pct, b.marks, b.why]);
    });
  });

  for (const shuffle of [false, true]) {
    it(`창 5·20·60 배치${shuffle ? '(열 순서 뒤섞음)' : ''}에서도 20·60 값은 같고 5 는 w5 로`, () => {
      const after = parseSectorGraph(widen(structuredClone(old), shuffle)).data;
      expect(after.row_windows).toEqual([5, 20, 60]);
      expect(after.rows.length).toBe(before.rows.length);
      after.rows.forEach((r, i) => {
        const b = before.rows[i];
        expect([r.ret, r.vs_field, r.vs_sector, r.pct, r.marks, r.why]).toEqual([b.ret, b.vs_field, b.vs_sector, b.pct, b.marks, b.why]);
        expect(r.w5).toEqual({ ret: 1.5, vs_field: 1.5, vs_sector: 1.5, pct: 50, mark: -1, why: null });
      });
    });
  }

  it('줄이기는 새 배치(창 5·뒤섞인 열)에서도 이전 배치를 그대로 돌려준다', () => {
    expect(parseSectorGraph(narrow(widen(structuredClone(old), true))).data.rows).toEqual(before.rows);
  });

  it('이전 서버(row_windows 없음)는 [20, 60] 으로 읽고 w5 = null', () => {
    expect(before.row_windows).toEqual([20, 60]);
    expect(before.rows.every((r) => r.w5 === null)).toBe(true);
  });

  it('창 열이 빠지거나 20·60 이 없으면 계약 오류', () => {
    const missing = widen(structuredClone(old), false);
    const k = missing.data.columns.indexOf('ret_60');
    missing.data.columns.splice(k, 1);
    for (const row of missing.data.rows) row.splice(k, 1);
    expect(() => parseSectorGraph(missing)).toThrow(/ret_60/);
    const no60 = widen(structuredClone(old), false);
    no60.data.row_windows = [5, 20];
    expect(() => parseSectorGraph(no60)).toThrow(/row_windows/);
  });
});

describe('부모 안 비중(§21.3 I) — 단계마다 share_of_parent_bp', () => {
  it('이전 서버는 섹터·분야 비중 null, 종목은 w_field_bp', () => {
    const d = parseSectorGraph(structuredClone(old)).data;
    expect(d.share_coverage).toBeNull();
    expect(d.sectors.every((s) => s.share_of_parent_bp === null && s.share_coverage === null)).toBe(true);
    expect(d.rows.every((r) => r.share_of_parent_bp === r.w_field_bp)).toBe(true);
  });

  it('서버 값은 그대로 읽고, 0..10000 밖이나 known > count 는 계약 오류', () => {
    const ok = structuredClone(old);
    ok.data.share_coverage = { known: 1, count: 2 };
    ok.data.sectors[0] = { ...ok.data.sectors[0], share_of_parent_bp: 10_000, share_blank_reason: null, share_coverage: { known: 2, count: 3 } };
    ok.data.sectors[1] = { ...ok.data.sectors[1], share_of_parent_bp: null, share_blank_reason: '구성 분야 시총을 몰라 비중 없음(분모에서 뺌)', share_coverage: { known: 0, count: 1 } };
    const d = parseSectorGraph(ok).data;
    expect(d.share_coverage).toEqual({ known: 1, count: 2 });
    expect([d.sectors[0].share_of_parent_bp, d.sectors[1].share_blank_reason]).toEqual([10_000, '구성 분야 시총을 몰라 비중 없음(분모에서 뺌)']);
    const over = structuredClone(ok);
    over.data.sectors[0].share_of_parent_bp = 10_001;
    expect(() => parseSectorGraph(over)).toThrow(/share_of_parent_bp/);
    const cover = structuredClone(ok);
    cover.data.sectors[0].share_coverage = { known: 4, count: 3 };
    expect(() => parseSectorGraph(cover)).toThrow(/share_coverage/);
  });

  it('행에 share_of_parent_bp 열이 있으면 그 값을 쓴다', () => {
    const raw = structuredClone(old);
    const w = raw.data.columns.indexOf('w_field_bp');
    raw.data.columns.splice(w + 2, 0, 'share_of_parent_bp');
    raw.data.rows.forEach((row, i) => row.splice(w + 2, 0, i === 0 ? 1234 : row[w]));
    const d = parseSectorGraph(raw).data;
    expect(d.rows[0].share_of_parent_bp).toBe(1234);
    expect(d.rows.slice(1).every((r) => r.share_of_parent_bp === r.w_field_bp)).toBe(true);
  });
});
