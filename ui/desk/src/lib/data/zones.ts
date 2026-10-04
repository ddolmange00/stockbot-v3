/**
 * 지지·저항 존 목록(STR-24, Rust `stock_data::structure::zones` → `chart::zones_value`) — 차트 겹침 `overlays.zones` 와
 * 시나리오·전망 `levels.zones` 가 같은 모양이다. 존·순위·상태·강도는 서버 값 그대로(화면은 만들지 않는다).
 * 서버가 계산을 못 했으면 `rule_version` + `blank_reason` 만 오고 목록은 비어 있다(사유가 함께 온다 — 0 으로 바꾸지 않는다).
 */
import { has, list, num, numOrNull, obj, oneOf, oneOfOrNull, opt, str, strOrNull, type Obj } from './guard';
import { decimal, decimalOrNull } from './runtime';

export const ZONE_STATES = ['ACTIVE', 'BROKEN', 'FLIPPED'] as const;
export type ZoneState = (typeof ZONE_STATES)[number];
export const ZONE_ROLES = ['SUPPORT', 'RESISTANCE'] as const;
export type ZoneRole = (typeof ZONE_ROLES)[number];

export interface ZonePivot {
  at: string | null;
  kind: 'LOW' | 'HIGH';
  price: string;
  confirmed_at: string | null;
}

/** 존 하나 — 상자 `[lo, hi]`, 생성(피벗 봉)·확정(확정 봉) 시각, 접촉·반응·상태, 근거(출처·갈래), 표시용 강도. */
export interface SrZone {
  id: string;
  rank: number;
  origin: 'SWING_LOW' | 'SWING_HIGH';
  /** 지금 맡은 역할 — 이탈(BROKEN) 중이면 null. */
  role: ZoneRole | null;
  state: ZoneState;
  lo: string;
  hi: string;
  /** 생성 봉 이름표 — 보이는 구간 앞에서 생겼으면 null(`age_bars` 로 몇 봉 전인지). */
  created_at: string | null;
  confirmed_at: string | null;
  confirm_lag_bars: number;
  age_bars: number | null;
  state_since: string | null;
  broken_at: string | null;
  flips: number;
  touches: number;
  last_reaction: { at: string | null; direction: 'UP' | 'DOWN' } | null;
  sources: string[];
  families: number;
  /** 근거 갈래 수 + 접촉 횟수(상한 있음) — 표시 진하기용, 매매 점수가 아니다. */
  strength: number;
  pivots: ZonePivot[];
}

export interface ZoneList {
  rule_version: string | null;
  /** `OBSERVE_ONLY` — 관측(러너 미사용). 옛 응답은 null. */
  role: string | null;
  /** 러너에게 이 존이 무엇인지(서버 문장, "러너 미사용 관측 — …"). 옛 응답은 null. */
  runner: string | null;
  per_side: number | null;
  as_of: string | null;
  as_of_close: string | null;
  atr: number | null;
  /** 가까운 순(위쪽 끝이 높은 것부터) — "진입 존 아래 다음 지지존" 순서. */
  supports: SrZone[];
  /** 가까운 순(아래쪽 끝이 낮은 것부터). */
  resistances: SrZone[];
  /** 최근 이탈 순. */
  broken: SrZone[];
  counts: { zones: number; supports: number; resistances: number; broken: number } | null;
  level_sources: string | null;
  blank_reason: string | null;
}

export function parseZone(value: unknown, path: string): SrZone {
  const o = obj(value, path);
  const reaction = opt(o, 'last_reaction');
  return {
    id: str(has(o, 'id', path), `${path}.id`),
    rank: num(has(o, 'rank', path), `${path}.rank`),
    origin: oneOf(has(o, 'origin', path), `${path}.origin`, ['SWING_LOW', 'SWING_HIGH'] as const),
    role: oneOfOrNull(has(o, 'role', path), `${path}.role`, ZONE_ROLES),
    state: oneOf(has(o, 'state', path), `${path}.state`, ZONE_STATES),
    lo: decimal(has(o, 'lo', path), `${path}.lo`),
    hi: decimal(has(o, 'hi', path), `${path}.hi`),
    created_at: strOrNull(has(o, 'created_at', path), `${path}.created_at`),
    confirmed_at: strOrNull(has(o, 'confirmed_at', path), `${path}.confirmed_at`),
    confirm_lag_bars: num(has(o, 'confirm_lag_bars', path), `${path}.confirm_lag_bars`),
    age_bars: numOrNull(opt(o, 'age_bars'), `${path}.age_bars`),
    state_since: strOrNull(opt(o, 'state_since'), `${path}.state_since`),
    broken_at: strOrNull(opt(o, 'broken_at'), `${path}.broken_at`),
    flips: num(has(o, 'flips', path), `${path}.flips`),
    touches: num(has(o, 'touches', path), `${path}.touches`),
    last_reaction:
      reaction === null
        ? null
        : ((r: Obj, p: string) => ({
            at: strOrNull(opt(r, 'at'), `${p}.at`),
            direction: oneOf(has(r, 'direction', p), `${p}.direction`, ['UP', 'DOWN'] as const),
          }))(obj(reaction, `${path}.last_reaction`), `${path}.last_reaction`),
    sources: list(has(o, 'sources', path), `${path}.sources`, (v, p) => str(v, p)),
    families: num(has(o, 'families', path), `${path}.families`),
    strength: num(has(o, 'strength', path), `${path}.strength`),
    pivots: list(opt(o, 'pivots') ?? [], `${path}.pivots`, (v, p) => {
      const x = obj(v, p);
      return {
        at: strOrNull(opt(x, 'at'), `${p}.at`),
        kind: oneOf(has(x, 'kind', p), `${p}.kind`, ['LOW', 'HIGH'] as const),
        price: decimal(has(x, 'price', p), `${p}.price`),
        confirmed_at: strOrNull(opt(x, 'confirmed_at'), `${p}.confirmed_at`),
      };
    }),
  };
}

/** `zones` 블록 — 없으면(옛 서버) null. */
export function parseZoneList(value: unknown, path: string): ZoneList | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const zones = (key: string) => list(opt(o, key) ?? [], `${path}.${key}`, parseZone);
  const counts = opt(o, 'counts');
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    role: strOrNull(opt(o, 'role'), `${path}.role`),
    runner: strOrNull(opt(o, 'runner'), `${path}.runner`),
    per_side: numOrNull(opt(o, 'per_side'), `${path}.per_side`),
    as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
    as_of_close: decimalOrNull(opt(o, 'as_of_close'), `${path}.as_of_close`),
    atr: numOrNull(opt(o, 'atr'), `${path}.atr`),
    supports: zones('supports'),
    resistances: zones('resistances'),
    broken: zones('broken'),
    counts:
      counts === null
        ? null
        : ((c: Obj, p: string) => ({
            zones: num(has(c, 'zones', p), `${p}.zones`),
            supports: num(has(c, 'supports', p), `${p}.supports`),
            resistances: num(has(c, 'resistances', p), `${p}.resistances`),
            broken: num(has(c, 'broken', p), `${p}.broken`),
          }))(obj(counts, `${path}.counts`), `${path}.counts`),
    level_sources: strOrNull(opt(o, 'level_sources'), `${path}.level_sources`),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}
