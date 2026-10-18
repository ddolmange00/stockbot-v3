/**
 * `ui.macro_panel.v1` — DESK-1018 §3.5 C5 매크로 패널: 금리(국고·회사채 · 미 국채 2·10년 · 2–10 차 · 13만기 곡선) · 환율·달러(USD/KRW ·
 * 연준 H.10 달러지수 · EUR·JPY·CNY·KRW) · 변동성(VIX · VKOSPI · K200 풋·콜 비율) · 원유(WTI · Brent, EIA) · 섹터 ETF(QQQ + SPDR 11) ·
 * 국장 업종 지수(KRIDX). 생산자 = `stock-surface` `GET /api/v1/macro-panel`(물질화 모델, `/ws/v1` 주제 `macro_panel` —
 * `surface_http/macro_panel.rs`).
 *
 * 규칙
 * - 값 · 변화 · 변화율 · 미니 선 · 낡음 판정은 모두 서버 값이다. 화면은 단위 변환과 그리기만 한다(새 점수 · 등급 없음).
 * - 값이 없으면 null + `<칸>_blank_reason`(응답 입구에서 문장으로). null 을 0 으로 바꾸지 않는다.
 * - 허용된 원천이 없는 항목(Cboe VIX 기간구조 · 구리 · BTC · 금 · CNN · SOX …)은 칸이 아니라 `omitted` 목록으로 온다 — 빈 칸으로 그리지 않는다.
 */
import {
  arr,
  boolOrNull,
  dateOrNull,
  has,
  intOrNull,
  list,
  num,
  numOrNull,
  obj,
  oneOf,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  timeOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const MACRO_PANEL_SCHEMA = 'ui.macro_panel.v1';

export const MACRO_SECTIONS = ['RATES', 'FX', 'VOLATILITY', 'COMMODITIES', 'SECTOR_ETF', 'KR_SECTOR'] as const;
export type MacroSectionId = (typeof MACRO_SECTIONS)[number];
const KINDS = ['FEATURE', 'SPREAD', 'D1_LANE'] as const;
const MARKETS = ['KR', 'US'] as const;
const CADENCES = ['DAILY', 'WEEKLY_RELEASE', 'MONTHLY'] as const;
const SWEEP_STATUSES = ['LIVE', 'STALE', 'CLOSED', 'NOT_READY'] as const;

/** 지도 장중 스윕의 오늘 등락(스윕 대상 lane 만 — 아니면 change_pct = null + 사유). */
export interface MacroToday {
  change_pct: number | null;
  change_pct_blank_reason: string | null;
  received_at: string | null;
  status: (typeof SWEEP_STATUSES)[number] | null;
  status_reason: string | null;
  swept_as: string | null;
}

export interface MacroCell {
  id: string;
  kind: (typeof KINDS)[number];
  /** lane 칸만(선언 이름). */
  name: string | null;
  market: (typeof MARKETS)[number];
  source: string;
  cadence: (typeof CADENCES)[number];
  unit: string;
  value: number | null;
  value_blank_reason: string | null;
  /** 값이 말하는 날(시장 현지 날짜). */
  date: string | null;
  available_at: string | null;
  previous: number | null;
  previous_date: string | null;
  change: number | null;
  change_blank_reason: string | null;
  change_pct: number | null;
  change_pct_blank_reason: string | null;
  /** 마지막 20점 `[날짜, 값]`, 오래된 것 먼저. */
  points: [string, number][];
  stale: boolean | null;
  stale_blank_reason: string | null;
  stale_rule: string | null;
  stale_after_minutes: number | null;
  /** 2–10 차만: 계산에 쓴 두 칸. */
  inputs: string[];
  /** lane 칸만: 낡음 판정의 기준 lane. */
  benchmark: { id: string; date: string } | null;
  today: MacroToday | null;
}

export interface MacroSection {
  id: MacroSectionId;
  cells: MacroCell[];
  blank_reason: string | null;
}

export interface CurveTenor {
  id: string;
  months: number;
  value: number | null;
  value_blank_reason: string | null;
  date: string | null;
  previous: number | null;
  change: number | null;
  stale: boolean | null;
}

export interface MacroOmitted {
  code: string;
  items: string[];
  reason: string;
}

export interface MacroPanelData {
  sections: MacroSection[];
  curve: { source: string; cadence: string; unit: string; tenors: CurveTenor[] };
  /** 요약 한 줄이 읽는 칸 id(서버 순서). */
  summary: string[];
  omitted: MacroOmitted[];
  rules: Record<string, string>;
}

export type MacroPanelEnvelope = Envelope<typeof MACRO_PANEL_SCHEMA, MacroPanelData>;

const why = (o: Obj, key: string, path: string): string | null => strOrNull(opt(o, `${key}_blank_reason`) ?? null, `${path}.${key}_blank_reason`);

function points(value: unknown, path: string): [string, number][] {
  return arr(value, path).map((item, i) => {
    const p = `${path}[${i}]`;
    const pair = arr(item, p);
    return [str(pair[0], `${p}[0]`), num(pair[1], `${p}[1]`)];
  });
}

function today(value: unknown, path: string): MacroToday | null {
  if (value === undefined || value === null) return null;
  const o = obj(value, path);
  const status = opt(o, 'status');
  return {
    change_pct: numOrNull(has(o, 'change_pct', path), `${path}.change_pct`),
    change_pct_blank_reason: why(o, 'change_pct', path),
    received_at: timeOrNull(opt(o, 'received_at') ?? null, `${path}.received_at`),
    status: status === undefined || status === null ? null : oneOf(status, `${path}.status`, SWEEP_STATUSES),
    status_reason: strOrNull(opt(o, 'status_reason') ?? null, `${path}.status_reason`),
    swept_as: strOrNull(opt(o, 'swept_as') ?? null, `${path}.swept_as`),
  };
}

function cell(value: unknown, path: string): MacroCell {
  const o = obj(value, path);
  const bench = opt(o, 'benchmark');
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    kind: oneOf(has(o, 'kind', path), `${path}.kind`, KINDS),
    name: strOrNull(opt(o, 'name') ?? null, `${path}.name`),
    market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
    source: str(has(o, 'source', path), `${path}.source`),
    cadence: oneOf(has(o, 'cadence', path), `${path}.cadence`, CADENCES),
    unit: str(has(o, 'unit', path), `${path}.unit`),
    value: numOrNull(has(o, 'value', path), `${path}.value`),
    value_blank_reason: why(o, 'value', path),
    date: dateOrNull(has(o, 'date', path), `${path}.date`),
    available_at: timeOrNull(opt(o, 'available_at') ?? null, `${path}.available_at`),
    previous: numOrNull(has(o, 'previous', path), `${path}.previous`),
    previous_date: dateOrNull(has(o, 'previous_date', path), `${path}.previous_date`),
    change: numOrNull(has(o, 'change', path), `${path}.change`),
    change_blank_reason: why(o, 'change', path),
    change_pct: numOrNull(has(o, 'change_pct', path), `${path}.change_pct`),
    change_pct_blank_reason: why(o, 'change_pct', path),
    points: points(has(o, 'points', path), `${path}.points`),
    stale: boolOrNull(has(o, 'stale', path), `${path}.stale`),
    stale_blank_reason: why(o, 'stale', path),
    stale_rule: strOrNull(opt(o, 'stale_rule') ?? null, `${path}.stale_rule`),
    stale_after_minutes: intOrNull(opt(o, 'stale_after_minutes') ?? null, `${path}.stale_after_minutes`),
    inputs: list(opt(o, 'inputs') ?? [], `${path}.inputs`, (v, p) => str(v, p)),
    benchmark:
      bench === undefined || bench === null
        ? null
        : (() => {
            const b = obj(bench, `${path}.benchmark`);
            return { id: str(has(b, 'id', `${path}.benchmark`), `${path}.benchmark.id`), date: str(has(b, 'date', `${path}.benchmark`), `${path}.benchmark.date`) };
          })(),
    today: today(opt(o, 'today'), `${path}.today`),
  };
}

export function parseMacroPanel(raw: unknown): MacroPanelEnvelope {
  return parseEnvelope(raw, MACRO_PANEL_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const curve = obj(has(o, 'curve', path), `${path}.curve`);
    const cp = `${path}.curve`;
    const rules = obj(has(o, 'rules', path), `${path}.rules`);
    return {
      sections: list(has(o, 'sections', path), `${path}.sections`, (v, p) => {
        const s = obj(v, p);
        return {
          id: oneOf(has(s, 'id', p), `${p}.id`, MACRO_SECTIONS),
          cells: list(has(s, 'cells', p), `${p}.cells`, cell),
          blank_reason: strOrNull(opt(s, 'blank_reason') ?? null, `${p}.blank_reason`),
        };
      }),
      curve: {
        source: str(has(curve, 'source', cp), `${cp}.source`),
        cadence: str(has(curve, 'cadence', cp), `${cp}.cadence`),
        unit: str(has(curve, 'unit', cp), `${cp}.unit`),
        tenors: list(has(curve, 'tenors', cp), `${cp}.tenors`, (v, p) => {
          const t = obj(v, p);
          return {
            id: str(has(t, 'id', p), `${p}.id`),
            months: num(has(t, 'months', p), `${p}.months`),
            value: numOrNull(has(t, 'value', p), `${p}.value`),
            value_blank_reason: why(t, 'value', p),
            date: dateOrNull(has(t, 'date', p), `${p}.date`),
            previous: numOrNull(has(t, 'previous', p), `${p}.previous`),
            change: numOrNull(has(t, 'change', p), `${p}.change`),
            stale: boolOrNull(has(t, 'stale', p), `${p}.stale`),
          };
        }),
      },
      summary: list(has(o, 'summary', path), `${path}.summary`, (v, p) => str(v, p)),
      omitted: list(has(o, 'omitted', path), `${path}.omitted`, (v, p) => {
        const m = obj(v, p);
        return {
          code: str(has(m, 'code', p), `${p}.code`),
          items: list(has(m, 'items', p), `${p}.items`, (x, q) => str(x, q)),
          reason: str(has(m, 'reason', p), `${p}.reason`),
        };
      }),
      rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${path}.rules.${k}`)])),
    };
  });
}

// ─────────────────────────────── 그리기 보조(판정 없음) ───────────────────────────────

/** id → 칸(요약 한 줄이 서버가 고른 id 로 찾는다). */
export function cellsById(data: MacroPanelData): Map<string, MacroCell> {
  const out = new Map<string, MacroCell>();
  for (const s of data.sections) for (const c of s.cells) out.set(c.id, c);
  return out;
}

/** 미니 선의 SVG 경로(배치 기하만 — 값은 서버 점 그대로). 점이 둘 미만이면 null. */
export function sparkPath(pts: readonly [string, number][], width: number, height: number): string | null {
  if (pts.length < 2) return null;
  const values = pts.map(([, v]) => v);
  const lo = Math.min(...values);
  const hi = Math.max(...values);
  const span = hi - lo || 1;
  const step = width / (pts.length - 1);
  return values.map((v, i) => `${i === 0 ? 'M' : 'L'}${(i * step).toFixed(1)},${(height - ((v - lo) / span) * height).toFixed(1)}`).join(' ');
}
