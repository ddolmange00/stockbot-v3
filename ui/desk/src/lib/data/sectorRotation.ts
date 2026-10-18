/**
 * 로테이션 히트맵 `ui.sector_rotation.v1`(DESK-1018 §3.6 · C9′) — `GET /api/v1/atlas/sector-rotation?market=KR|US[&days=20]`.
 *
 * 서버가 모든 값을 낸다(`surface_http/atlas/sector_rotation.rs`): 행 = 선언 섹터(펼치면 분야 — 지도와 같은 분류), 열 = 최근 세션,
 * 칸 = 그 세션 묶음 수익률 − 기준 종목 수익률(%p), 5세션 묶음 칸, 5·20세션 누적과 그 순위 · 순위 변화, 정렬 순서까지.
 * 화면은 배열을 고르고 색 세기(표시 변환)만 정한다 — 나누거나 순위를 매기지 않는다. 빈 칸은 행 `blank_cells` 의 서버 사유.
 */
import { ATLAS_MARKETS, type AtlasMarket } from './atlas';
import { arr, date, dateOrNull, fail, has, intOrNull, list, numOrNull, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope, type Obj } from './guard';
import { requestJson, type Result } from './http';
import { signedIntOrNull } from './valuation';

export const SECTOR_ROTATION_SCHEMA = 'ui.sector_rotation.v1';
export const SECTOR_ROTATION_PATH = '/api/v1/atlas/sector-rotation';
export const ROTATION_ROW_KINDS = ['SECTOR', 'FIELD'] as const;

export interface RotationBlock {
  from: string;
  to: string;
  excess_pp: number | null;
  excess_pp_blank_reason: string | null;
}

export interface RotationRow {
  kind: (typeof ROTATION_ROW_KINDS)[number];
  id: string;
  name: string;
  members: number;
  /** 축 세션마다 기준 대비 %p — null 이면 `blank_cells` 에 사유. */
  cells: (number | null)[];
  /** 그 세션 묶음 자체 수익률 %. */
  ret: (number | null)[];
  blank_cells: { index: number; date: string; blank_reason: string | null }[];
  blocks: RotationBlock[];
  cum_5_pp: number | null;
  cum_20_pp: number | null;
  rank_5: number | null;
  rank_20: number | null;
  rank_5_before: number | null;
  rank_20_before: number | null;
  rank_change_5: number | null;
  rank_change_20: number | null;
  /** `<칸>_blank_reason`(서버 문장) — 값이 없는 칸만. */
  reasons: Readonly<Record<string, string>>;
  /** 섹터 행만 — 서버 순위 순서. */
  fields: RotationRow[];
}

export interface SectorRotationData {
  market: AtlasMarket;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  as_of: string | null;
  computed_at: string | null;
  benchmark: { instrument_id: string | null; name: string | null };
  weight_basis: { rule: string; use: string; scan_input: boolean; source: string | null; note: string | null };
  params: { days: number; block: number; rank_windows: number[]; min_members: number; sessions_read: number };
  rule: string;
  axis: string[];
  market_ret: (number | null)[];
  rows: RotationRow[];
  unplaced: { fields: number; members: number; reasons: string[] };
}

export type SectorRotationEnvelope = Envelope<typeof SECTOR_ROTATION_SCHEMA, SectorRotationData>;

export function sectorRotationPath(market: AtlasMarket, days?: number): string {
  const q = new URLSearchParams({ market });
  if (days !== undefined) q.set('days', String(days));
  return `${SECTOR_ROTATION_PATH}?${q.toString()}`;
}

const numbers = (v: unknown, p: string) => list(v, p, (x, xp) => numOrNull(x, xp));
const int = (o: Obj, k: string, p: string): number => {
  const v = intOrNull(has(o, k, p), `${p}.${k}`);
  if (v === null) fail(`${p}.${k}`, '0 이상 정수', v);
  return v;
};

const REASON_KEYS = ['cum_5_pp', 'cum_20_pp', 'rank_5', 'rank_20', 'rank_5_before', 'rank_20_before', 'rank_change_5', 'rank_change_20'] as const;

function parseRow(value: unknown, p: string): RotationRow {
  const o = obj(value, p);
  const reasons: Record<string, string> = {};
  for (const k of REASON_KEYS) {
    const r = strOrNull(opt(o, `${k}_blank_reason`), `${p}.${k}_blank_reason`);
    if (r !== null) reasons[k] = r;
  }
  const fields = opt(o, 'fields');
  return {
    kind: oneOf(has(o, 'kind', p), `${p}.kind`, ROTATION_ROW_KINDS),
    id: str(has(o, 'id', p), `${p}.id`),
    name: str(has(o, 'name', p), `${p}.name`),
    members: int(o, 'members', p),
    cells: numbers(has(o, 'cells', p), `${p}.cells`),
    ret: numbers(has(o, 'ret', p), `${p}.ret`),
    blank_cells: list(has(o, 'blank_cells', p), `${p}.blank_cells`, (x, xp) => {
      const c = obj(x, xp);
      return { index: int(c, 'index', xp), date: date(has(c, 'date', xp), `${xp}.date`), blank_reason: strOrNull(has(c, 'blank_reason', xp), `${xp}.blank_reason`) };
    }),
    blocks: list(has(o, 'blocks', p), `${p}.blocks`, (x, xp) => {
      const b = obj(x, xp);
      return {
        from: date(has(b, 'from', xp), `${xp}.from`),
        to: date(has(b, 'to', xp), `${xp}.to`),
        excess_pp: numOrNull(has(b, 'excess_pp', xp), `${xp}.excess_pp`),
        excess_pp_blank_reason: strOrNull(opt(b, 'excess_pp_blank_reason'), `${xp}.excess_pp_blank_reason`),
      };
    }),
    cum_5_pp: numOrNull(has(o, 'cum_5_pp', p), `${p}.cum_5_pp`),
    cum_20_pp: numOrNull(has(o, 'cum_20_pp', p), `${p}.cum_20_pp`),
    rank_5: intOrNull(has(o, 'rank_5', p), `${p}.rank_5`),
    rank_20: intOrNull(has(o, 'rank_20', p), `${p}.rank_20`),
    rank_5_before: intOrNull(has(o, 'rank_5_before', p), `${p}.rank_5_before`),
    rank_20_before: intOrNull(has(o, 'rank_20_before', p), `${p}.rank_20_before`),
    rank_change_5: signedIntOrNull(has(o, 'rank_change_5', p), `${p}.rank_change_5`),
    rank_change_20: signedIntOrNull(has(o, 'rank_change_20', p), `${p}.rank_change_20`),
    reasons,
    fields: fields === null ? [] : list(fields, `${p}.fields`, parseRow),
  };
}

function parseData(value: unknown, p: string): SectorRotationData {
  const o = obj(value, p);
  const b = obj(has(o, 'benchmark', p), `${p}.benchmark`);
  const w = obj(has(o, 'weight_basis', p), `${p}.weight_basis`);
  const pr = obj(has(o, 'params', p), `${p}.params`);
  const u = obj(has(o, 'unplaced', p), `${p}.unplaced`);
  const scan = has(w, 'scan_input', `${p}.weight_basis`);
  if (typeof scan !== 'boolean') fail(`${p}.weight_basis.scan_input`, '불리언', scan);
  const data: SectorRotationData = {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    as_of: dateOrNull(has(o, 'as_of', p), `${p}.as_of`),
    computed_at: timeOrNull(has(o, 'computed_at', p), `${p}.computed_at`),
    benchmark: { instrument_id: strOrNull(has(b, 'instrument_id', p), `${p}.benchmark.instrument_id`), name: strOrNull(has(b, 'name', p), `${p}.benchmark.name`) },
    weight_basis: {
      rule: str(has(w, 'rule', p), `${p}.weight_basis.rule`),
      use: str(has(w, 'use', p), `${p}.weight_basis.use`),
      scan_input: scan,
      source: strOrNull(has(w, 'source', p), `${p}.weight_basis.source`),
      note: strOrNull(opt(w, 'note'), `${p}.weight_basis.note`),
    },
    params: {
      days: int(pr, 'days', `${p}.params`),
      block: int(pr, 'block', `${p}.params`),
      rank_windows: list(has(pr, 'rank_windows', p), `${p}.params.rank_windows`, (x, xp) => {
        const v = intOrNull(x, xp);
        if (v === null) fail(xp, '정수', x);
        return v;
      }),
      min_members: int(pr, 'min_members', `${p}.params`),
      sessions_read: int(pr, 'sessions_read', `${p}.params`),
    },
    rule: str(has(o, 'rule', p), `${p}.rule`),
    axis: list(has(o, 'axis', p), `${p}.axis`, (x, xp) => date(x, xp)),
    market_ret: numbers(has(o, 'market_ret', p), `${p}.market_ret`),
    rows: list(has(o, 'rows', p), `${p}.rows`, parseRow),
    unplaced: {
      fields: int(u, 'fields', `${p}.unplaced`),
      members: int(u, 'members', `${p}.unplaced`),
      reasons: arr(has(u, 'reasons', p), `${p}.unplaced.reasons`).map((x, i) => str(x, `${p}.unplaced.reasons[${i}]`)),
    },
  };
  // 칸 수는 축과 같아야 한다(서버 계약) — 어긋나면 그리지 않는다.
  for (const r of [...data.rows, ...data.rows.flatMap((x) => x.fields)]) {
    if (r.cells.length !== data.axis.length || r.ret.length !== data.axis.length) fail(`${p}.rows[${r.id}].cells`, `축 길이 ${data.axis.length}`, r.cells.length);
  }
  if (data.market_ret.length !== data.axis.length) fail(`${p}.market_ret`, `축 길이 ${data.axis.length}`, data.market_ret.length);
  return data;
}

export function parseSectorRotation(raw: unknown): SectorRotationEnvelope {
  return parseEnvelope(raw, SECTOR_ROTATION_SCHEMA, parseData);
}

export function fetchSectorRotation(market: AtlasMarket, days?: number): Promise<Result<SectorRotationEnvelope>> {
  return requestJson(sectorRotationPath(market, days), { method: 'GET' }, parseSectorRotation);
}

/** 빈 칸 `index` 의 서버 사유. */
export function cellReason(row: RotationRow, index: number): string | null {
  return row.blank_cells.find((c) => c.index === index)?.blank_reason ?? null;
}
