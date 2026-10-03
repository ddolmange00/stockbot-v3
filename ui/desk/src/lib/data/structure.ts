/**
 * 시장구조 증거(DAT-25, Rust `stock_data::structure::market_structure` → 차트 겹침 `overlays.structure`) — 관측 전용.
 * BOS/CHoCH·유동성 스윕·추세선 돌파·동일 고점/저점·오더블록·FVG·존 근거 목록은 서버 값 그대로다(화면은 만들지 않는다).
 * 매매 판단·순위·손절 입력이 아니다(`role: OBSERVE_ONLY`). 서버가 계산을 못 했으면 `blank_reason` 만 오고 목록은 비어 있다.
 */
import { has, list, num, numOrNull, obj, oneOf, opt, str, strOrNull, type Obj } from './guard';
import { decimal } from './runtime';

const DIRECTIONS = ['BULL', 'BEAR'] as const;
export type StructureDirection = (typeof DIRECTIONS)[number];
const DEPTHS = ['INTERNAL', 'SWING'] as const;
export type StructureDepth = (typeof DEPTHS)[number];
const BREAK_TYPES = ['BOS', 'CHOCH'] as const;
export type BreakType = (typeof BREAK_TYPES)[number];

/** 확정된 피벗을 그 뒤 봉 종가가 넘은 돌파 — `at` 봉 마감에 알려진다. */
export interface StructureBreak {
  type: BreakType;
  depth: StructureDepth;
  direction: StructureDirection;
  level: string;
  pivot_at: string | null;
  pivot_confirmed_at: string | null;
  at: string | null;
}

/** 살아 있는 스윙 고점(BEAR)·저점(BULL)을 꼬리로 넘고 종가는 되돌아온 봉. */
export interface StructureSweep {
  direction: StructureDirection;
  level: string;
  pivot_at: string | null;
  pivot_confirmed_at: string | null;
  at: string | null;
  extreme: string;
  levels_swept: number;
}

/** 직전 봉까지로 맞춘 추세선의 그 봉 위치를 종가가 넘은 봉(다시 그리지 않는 선). */
export interface TrendlineBreak {
  direction: StructureDirection;
  level: string;
  at: string | null;
  slope: number | null;
  touches: number;
}

export interface EqualLevel {
  type: 'EQH' | 'EQL';
  lo: string;
  hi: string;
  first_at: string | null;
  second_at: string | null;
  confirmed_at: string | null;
  taken_at: string | null;
}

export interface OrderBlock {
  id: string;
  direction: StructureDirection;
  depth: StructureDepth;
  cause: BreakType;
  state: 'ACTIVE' | 'MITIGATED' | 'INVALIDATED';
  lo: string;
  hi: string;
  /** 오더블록 봉 — 보이는 구간 앞이면 null(`age_bars` 로 몇 봉 전인지). */
  created_at: string | null;
  confirmed_at: string | null;
  age_bars: number | null;
  mitigated_at: string | null;
}

export interface FairValueGap {
  id: string;
  direction: StructureDirection;
  /** CHART = 차트 봉, W1 = 완료된 주봉(일봉 차트). */
  frame: 'CHART' | 'W1';
  state: 'OPEN' | 'TOUCHED' | 'FILLED' | 'INVALIDATED';
  lo: string;
  hi: string;
  created_at: string | null;
  confirmed_at: string | null;
  age_bars: number | null;
  touched_at: string | null;
}

export interface ZoneEvidence {
  /** 같은 응답 `overlays.zones` 의 존 id. */
  zone_id: string;
  sources: string[];
}

export interface MarketStructure {
  rule_version: string | null;
  role: string | null;
  as_of: string | null;
  higher_tf: string | null;
  higher_tf_blank_reason: string | null;
  breaks: StructureBreak[];
  sweeps: StructureSweep[];
  trendline_breaks: TrendlineBreak[];
  equal_levels: EqualLevel[];
  order_blocks: OrderBlock[];
  fair_value_gaps: FairValueGap[];
  zone_evidence: ZoneEvidence[];
  zone_evidence_blank_reason: string | null;
  counts: Record<string, number> | null;
  blank_reason: string | null;
}

const listOf = <T>(o: Obj, key: string, path: string, parse: (x: Obj, p: string) => T): T[] =>
  list(opt(o, key) ?? [], `${path}.${key}`, (v, p) => parse(obj(v, p), p));

/** `structure` 블록 — 없으면(옛 서버) null. */
export function parseMarketStructure(value: unknown, path: string): MarketStructure | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const counts = opt(o, 'counts');
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    role: strOrNull(opt(o, 'role'), `${path}.role`),
    as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
    higher_tf: strOrNull(opt(o, 'higher_tf'), `${path}.higher_tf`),
    higher_tf_blank_reason: strOrNull(opt(o, 'higher_tf_blank_reason'), `${path}.higher_tf_blank_reason`),
    breaks: listOf(o, 'breaks', path, (x, p) => ({
      type: oneOf(has(x, 'type', p), `${p}.type`, BREAK_TYPES),
      depth: oneOf(has(x, 'depth', p), `${p}.depth`, DEPTHS),
      direction: oneOf(has(x, 'direction', p), `${p}.direction`, DIRECTIONS),
      level: decimal(has(x, 'level', p), `${p}.level`),
      pivot_at: strOrNull(opt(x, 'pivot_at'), `${p}.pivot_at`),
      pivot_confirmed_at: strOrNull(opt(x, 'pivot_confirmed_at'), `${p}.pivot_confirmed_at`),
      at: strOrNull(opt(x, 'at'), `${p}.at`),
    })),
    sweeps: listOf(o, 'sweeps', path, (x, p) => ({
      direction: oneOf(has(x, 'direction', p), `${p}.direction`, DIRECTIONS),
      level: decimal(has(x, 'level', p), `${p}.level`),
      pivot_at: strOrNull(opt(x, 'pivot_at'), `${p}.pivot_at`),
      pivot_confirmed_at: strOrNull(opt(x, 'pivot_confirmed_at'), `${p}.pivot_confirmed_at`),
      at: strOrNull(opt(x, 'at'), `${p}.at`),
      extreme: decimal(has(x, 'extreme', p), `${p}.extreme`),
      levels_swept: num(has(x, 'levels_swept', p), `${p}.levels_swept`),
    })),
    trendline_breaks: listOf(o, 'trendline_breaks', path, (x, p) => ({
      direction: oneOf(has(x, 'direction', p), `${p}.direction`, DIRECTIONS),
      level: decimal(has(x, 'level', p), `${p}.level`),
      at: strOrNull(opt(x, 'at'), `${p}.at`),
      slope: numOrNull(opt(x, 'slope'), `${p}.slope`),
      touches: num(has(x, 'touches', p), `${p}.touches`),
    })),
    equal_levels: listOf(o, 'equal_levels', path, (x, p) => ({
      type: oneOf(has(x, 'type', p), `${p}.type`, ['EQH', 'EQL'] as const),
      lo: decimal(has(x, 'lo', p), `${p}.lo`),
      hi: decimal(has(x, 'hi', p), `${p}.hi`),
      first_at: strOrNull(opt(x, 'first_at'), `${p}.first_at`),
      second_at: strOrNull(opt(x, 'second_at'), `${p}.second_at`),
      confirmed_at: strOrNull(opt(x, 'confirmed_at'), `${p}.confirmed_at`),
      taken_at: strOrNull(opt(x, 'taken_at'), `${p}.taken_at`),
    })),
    order_blocks: listOf(o, 'order_blocks', path, (x, p) => ({
      id: str(has(x, 'id', p), `${p}.id`),
      direction: oneOf(has(x, 'direction', p), `${p}.direction`, DIRECTIONS),
      depth: oneOf(has(x, 'depth', p), `${p}.depth`, DEPTHS),
      cause: oneOf(has(x, 'cause', p), `${p}.cause`, BREAK_TYPES),
      state: oneOf(has(x, 'state', p), `${p}.state`, ['ACTIVE', 'MITIGATED', 'INVALIDATED'] as const),
      lo: decimal(has(x, 'lo', p), `${p}.lo`),
      hi: decimal(has(x, 'hi', p), `${p}.hi`),
      created_at: strOrNull(opt(x, 'created_at'), `${p}.created_at`),
      confirmed_at: strOrNull(opt(x, 'confirmed_at'), `${p}.confirmed_at`),
      age_bars: numOrNull(opt(x, 'age_bars'), `${p}.age_bars`),
      mitigated_at: strOrNull(opt(x, 'mitigated_at'), `${p}.mitigated_at`),
    })),
    fair_value_gaps: listOf(o, 'fair_value_gaps', path, (x, p) => ({
      id: str(has(x, 'id', p), `${p}.id`),
      direction: oneOf(has(x, 'direction', p), `${p}.direction`, DIRECTIONS),
      frame: oneOf(has(x, 'frame', p), `${p}.frame`, ['CHART', 'W1'] as const),
      state: oneOf(has(x, 'state', p), `${p}.state`, ['OPEN', 'TOUCHED', 'FILLED', 'INVALIDATED'] as const),
      lo: decimal(has(x, 'lo', p), `${p}.lo`),
      hi: decimal(has(x, 'hi', p), `${p}.hi`),
      created_at: strOrNull(opt(x, 'created_at'), `${p}.created_at`),
      confirmed_at: strOrNull(opt(x, 'confirmed_at'), `${p}.confirmed_at`),
      age_bars: numOrNull(opt(x, 'age_bars'), `${p}.age_bars`),
      touched_at: strOrNull(opt(x, 'touched_at'), `${p}.touched_at`),
    })),
    zone_evidence: listOf(o, 'zone_evidence', path, (x, p) => ({
      zone_id: str(has(x, 'zone_id', p), `${p}.zone_id`),
      sources: list(has(x, 'sources', p), `${p}.sources`, (v, vp) => str(v, vp)),
    })),
    zone_evidence_blank_reason: strOrNull(opt(o, 'zone_evidence_blank_reason'), `${path}.zone_evidence_blank_reason`),
    counts:
      counts === null
        ? null
        : Object.fromEntries(Object.entries(obj(counts, `${path}.counts`)).map(([k, v]) => [k, num(v, `${path}.counts.${k}`)])),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}
