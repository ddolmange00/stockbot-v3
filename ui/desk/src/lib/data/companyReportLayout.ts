/**
 * 기업 리포트 배치 계약 `report_layout.v1`(plan/impl/COMPANY-REPORT.md §1-1, 리드 08 2026-10-14) — 데스크가 표를 그리는 기준.
 *
 * - 정본은 stock-analysis `report::layout`(`TABLES`)이고, 이 폴더의 `report_layout.v1.json` 은 그 골든
 *   (`rust/stock-analysis/tests/fixtures/report/report_layout.v1.json`)을 그대로 옮긴 것이다. 리포트 응답의 표에는 그리기 종류와
 *   칸 종류가 없어(표 id·행·열·칸만) 여기서 찾는다. 판이 바뀌면(`LAYOUT_REVISION`) 골든을 다시 옮긴다 — 시험이 판 이름과 예시 문서의
 *   표가 모두 배치에 있는지를 본다.
 * - 칸 종류 = 열의 것 → 행의 것 → 표의 것(`layout::cell_kind`). 데스크는 이 종류로 정렬(숫자 오른쪽·글 왼쪽)만 정하고, 값의 글자는
 *   근거의 `display`(묶음 빌더가 단위까지 적은 문자열) 그대로 쓴다 — 조회 모델에 원값이 없다.
 * - 배치에 없는 표(새 판의 표를 데스크가 아직 모름)는 모양으로 그리기 종류를 고르고 `known: false` 로 알린다(숨기지 않는다).
 */
import raw from './report_layout.v1.json';
import { arr, fail, has, intOrNull, obj, oneOf, str, strOrNull } from './guard';

export const LAYOUT_SCHEMA = 'report_layout.v1' as const;
/** 데스크가 옮겨 둔 배치의 판(`layout::LAYOUT_REVISION`). */
export const LAYOUT_REVISION = 'report-layout.2026-10-15.1' as const;

export const RENDERS = ['PERIOD_GRID', 'SCENARIO', 'STATS', 'MATRIX', 'LIST'] as const;
export type Render = (typeof RENDERS)[number];

/** `disclosure_category` = 공시 커널 범주 코드(글 근거) — 데스크 공용 사전 `disclosureCategory` 말로 그린다(그 말의 표는 하나). */
export const CELL_KINDS = ['money', 'per_share', 'pct', 'pp', 'bp', 'multiple', 'shares', 'count', 'days', 'text', 'date', 'disclosure_category'] as const;
export type CellKind = (typeof CELL_KINDS)[number];

const MARKETS = ['BOTH', 'KR', 'US'] as const;
export type LayoutMarkets = (typeof MARKETS)[number];

const COLUMN_SHAPES = ['ANNUAL', 'QUARTERS', 'SCENARIOS', 'FIXED', 'GRID'] as const;
const ROW_SHAPES = ['FIXED', 'KEYED', 'GRID'] as const;

/** 배치의 행·열 하나 — `kind: null` = 다른 축이 정한다. */
export interface LayoutField {
  id: string;
  label: string;
  kind: CellKind | null;
  markets: LayoutMarkets;
}

export interface LayoutTable {
  id: string;
  section: string;
  title: string;
  render: Render;
  markets: LayoutMarkets;
  inputs: string[];
  /** 어느 축도 칸 종류를 말하지 않을 때(민감도 격자). */
  kind: CellKind | null;
  columns: { shape: (typeof COLUMN_SHAPES)[number]; fields: LayoutField[]; actual: number | null; estimate: number | null };
  rows: { shape: (typeof ROW_SHAPES)[number]; fields: LayoutField[]; key: string | null; max: number | null };
}

export interface Layout {
  revision: string;
  sections: { id: string; title: string; tables: LayoutTable[] }[];
  /** 표 id → 표(보고서 순서). */
  tables: ReadonlyMap<string, LayoutTable>;
}

function cellKind(value: unknown, path: string): CellKind | null {
  return value === null ? null : oneOf(value, path, CELL_KINDS);
}

function fields(value: unknown, path: string): LayoutField[] {
  return arr(value, path).map((f, i) => {
    const p = `${path}[${i}]`;
    const o = obj(f, p);
    return {
      id: str(has(o, 'id', p), `${p}.id`),
      label: str(has(o, 'label', p), `${p}.label`),
      kind: cellKind(has(o, 'kind', p), `${p}.kind`),
      markets: oneOf(has(o, 'markets', p), `${p}.markets`, MARKETS),
    };
  });
}

function table(value: unknown, path: string): LayoutTable {
  const o = obj(value, path);
  const co = obj(has(o, 'columns', path), `${path}.columns`);
  const ro = obj(has(o, 'rows', path), `${path}.rows`);
  const cshape = oneOf(has(co, 'kind', `${path}.columns`), `${path}.columns.kind`, COLUMN_SHAPES);
  const rshape = oneOf(has(ro, 'kind', `${path}.rows`), `${path}.rows.kind`, ROW_SHAPES);
  const n = (o2: Record<string, unknown>, k: string, p: string) => (Object.hasOwn(o2, k) ? intOrNull(o2[k], `${p}.${k}`) : null);
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    section: str(has(o, 'section', path), `${path}.section`),
    title: str(has(o, 'title', path), `${path}.title`),
    render: oneOf(has(o, 'render', path), `${path}.render`, RENDERS),
    markets: oneOf(has(o, 'markets', path), `${path}.markets`, MARKETS),
    inputs: arr(has(o, 'inputs', path), `${path}.inputs`).map((x, i) => str(x, `${path}.inputs[${i}]`)),
    kind: cellKind(has(o, 'kind', path), `${path}.kind`),
    columns: {
      shape: cshape,
      fields: cshape === 'FIXED' ? fields(has(co, 'columns', `${path}.columns`), `${path}.columns.columns`) : [],
      actual: n(co, 'actual', `${path}.columns`),
      estimate: n(co, 'estimate', `${path}.columns`),
    },
    rows: {
      shape: rshape,
      fields: rshape === 'FIXED' ? fields(has(ro, 'rows', `${path}.rows`), `${path}.rows.rows`) : [],
      key: Object.hasOwn(ro, 'key') ? strOrNull(ro.key, `${path}.rows.key`) : null,
      max: n(ro, 'max', `${path}.rows`),
    },
  };
}

/** 배치 문서 가드(계약 불일치는 `ContractError`). */
export function parseLayout(value: unknown): Layout {
  const o = obj(value, '$');
  if (has(o, 'schema', '$') !== LAYOUT_SCHEMA) fail('$.schema', `"${LAYOUT_SCHEMA}"`, o.schema);
  const sections = arr(has(o, 'sections', '$'), '$.sections').map((s, i) => {
    const p = `$.sections[${i}]`;
    const so = obj(s, p);
    return {
      id: str(has(so, 'id', p), `${p}.id`),
      title: str(has(so, 'title', p), `${p}.title`),
      tables: arr(has(so, 'tables', p), `${p}.tables`).map((t, j) => table(t, `${p}.tables[${j}]`)),
    };
  });
  const tables = new Map<string, LayoutTable>();
  for (const s of sections) for (const t of s.tables) tables.set(t.id, t);
  return { revision: str(has(o, 'layout_revision', '$'), '$.layout_revision'), sections, tables };
}

let cached: { layout: Layout | null; error: string | null } | null = null;

/** 옮겨 둔 배치(처음 부를 때 한 번 읽는다). 읽지 못하면 `layout: null` + 사유 — 표는 모양으로 그린다. */
export function reportLayout(): { layout: Layout | null; error: string | null } {
  if (cached === null) {
    try {
      cached = { layout: parseLayout(raw as unknown), error: null };
    } catch (e) {
      cached = { layout: null, error: e instanceof Error ? e.message : String(e) };
    }
  }
  return cached;
}

/** 표 id 의 배치(없으면 null — 다른 판의 표). */
export function layoutTable(id: string): LayoutTable | null {
  return reportLayout().layout?.tables.get(id) ?? null;
}

/** 기간 열 id 읽기: 실적(`2025A` · `2025Q2`) / 추정(`2026E` · `2026Q1E`), 문법 밖이면 null(`layout::period_column`). */
export function periodColumn(id: string): { estimate: boolean } | null {
  const m = /^(\d{4})(A|E|Q[1-4]E?)$/.exec(id);
  if (!m) return null;
  return { estimate: m[2].endsWith('E') };
}

/** 그리기 종류 — 배치의 것, 배치에 없으면 모양으로(격자 id → MATRIX · 시나리오 열 → SCENARIO · 기간 열 → PERIOD_GRID · 값 열 하나 → STATS · 그 밖 LIST). */
export function renderOf(
  id: string,
  columns: readonly { id: string }[],
  rows: readonly { id: string }[],
): { render: Render; known: boolean } {
  const spec = layoutTable(id);
  if (spec) return { render: spec.render, known: true };
  const cols = columns.map((c) => c.id);
  let render: Render = 'LIST';
  if (cols.includes('c0') && rows.some((r) => r.id === 'r0')) render = 'MATRIX';
  else if (cols.join(',') === 'bear,base,bull') render = 'SCENARIO';
  else if (cols.length > 0 && cols.every((c) => periodColumn(c) !== null)) render = 'PERIOD_GRID';
  else if (cols.length === 1 && cols[0] === 'value') render = 'STATS';
  return { render, known: false };
}

/** 칸 종류 = 열의 것 → 행의 것 → 표의 것(`layout::cell_kind`). 배치에 없는 표·행·열은 null. */
export function cellKindOf(tableId: string, rowId: string, columnId: string): CellKind | null {
  const spec = layoutTable(tableId);
  if (!spec) return null;
  const byColumn = spec.columns.fields.find((f) => f.id === columnId)?.kind ?? null;
  const byRow = spec.rows.fields.find((f) => f.id === rowId)?.kind ?? null;
  return byColumn ?? byRow ?? spec.kind;
}

/** 숫자 칸인가(오른쪽 정렬 · 고정폭 숫자). 종류를 모르면 근거 단위로 본다. */
export function numericKind(kind: CellKind | null, unit: string | null): boolean {
  if (kind !== null) return kind !== 'text' && kind !== 'date' && kind !== 'disclosure_category';
  return unit !== null && unit !== 'text' && unit !== 'date';
}

/** 근거 단위가 칸 종류에 맞나(`layout::unit_fits`) — 맞지 않으면 화면이 "단위 불일치"를 단다(값은 그대로 보인다). */
export function unitFits(kind: CellKind, unit: string, market: 'KR' | 'US'): boolean {
  const currency = market === 'US' ? 'USD' : 'KRW';
  switch (kind) {
    case 'money':
    case 'per_share':
      return unit === currency;
    case 'disclosure_category':
      return unit === 'text';
    default:
      return unit === kind;
  }
}
