/**
 * 셋업(STR-31 §6 데스크 계약 — `plan/impl/STR-31-setups.md`) 타입과 런타임 가드.
 * - 차트 겹침 `overlays.setups`(일봉만, `surface_http/analysis/chart/setups.rs`) · 미니 차트 `mini.overlays.setups`(같은 item).
 * - 셋업 검색 화면 `ui.setup_screen.v1`(`GET /api/v1/setups?market=&setup=&timing=&archetype=&bucket=`, 표시 전용).
 * 값은 서버 그대로다 — 상태(READY/TRIGGERED/INVALIDATED/EXPIRED)·버킷·진입/무효/하드 손절·순위는 서버가 정하고, 화면은
 * 다시 계산하지 않는다. 선·상자·피벗은 봉 이름표(일봉 "YYYY-MM-DD")와 값(가격 통계, 수)이다(패턴 겹침과 같은 약속).
 * 계약이 정하지 않은(U) 모양 — facets 칸 모양, `timing` 의 짧은/긴 표기 — 은 너그럽게 읽는다.
 */
import {
  boolOrNull,
  has,
  list,
  numOrNull,
  obj,
  oneOf,
  oneOfOrNull,
  opt,
  parseEnvelope,
  str,
  strOrNull,
  type Envelope,
  type Obj,
} from './guard';

export const SETUP_STATES = ['READY', 'TRIGGERED', 'INVALIDATED', 'EXPIRED'] as const;
export type SetupState = (typeof SETUP_STATES)[number];
export const SETUP_BUCKETS = ['READY', 'WATCH'] as const;
/**
 * 러너 적격 표지 — 러너 관문만(계약 v1.12, 서버 우선순위 순 — 화면은 첫째를 크게): 러너 유니버스 밖 > 판정 창 단절 > 적격.
 * 판정을 못 한 관문은 표지가 없고 `eligibility_blank_reason` 이 사유 — 화면이 적격으로 채우지 않는다.
 * 레이크 하한은 러너 관문이 아니라 블록의 `lake_listing`(LISTED · BELOW_LIQUIDITY_FLOOR — 셋업 검색 표에 없는 이유).
 */
export const SETUP_ELIGIBILITY = ['OUTSIDE_RUNNER_UNIVERSE', 'PRICE_BREAK_OR_GAP_IN_WINDOW', 'ELIGIBLE'] as const;
export const LAKE_LISTING = ['LISTED', 'BELOW_LIQUIDITY_FLOOR'] as const;
export type SetupBucket = (typeof SETUP_BUCKETS)[number];
export const SETUP_ARCHETYPES = ['BREAKOUT', 'RETEST', 'PULLBACK', 'SUPPORT', 'REVERSAL', 'EVENT'] as const;
export const LINE_ROLES = ['UPPER', 'LOWER', 'ENTRY', 'INVALIDATION', 'HARD_STOP', 'MA'] as const;
export type SetupLineRole = (typeof LINE_ROLES)[number];
export const BOX_ROLES = ['BASE', 'BOX', 'FLAG', 'ZONE', 'RANGE', 'GAP'] as const;
export type SetupBoxRole = (typeof BOX_ROLES)[number];
/**
 * 피벗 이름표 코드(scan-setups `.3` `PivotLabel::ALL` 그대로) — 용어집 `setupPivot` 이 모두 옮기는지 시험이 본다.
 * 읽을 때는 거르지 않는다(새 이름표가 와도 차트가 멈추지 않고 코드 그대로 보인다).
 */
export const SETUP_PIVOT_LABELS = [
  'HIGH_52W', 'PIVOT', 'BASE_LOW', 'BASE_HIGH', 'HANDLE_LOW', 'CUP_LOW', 'NECKLINE', 'SUPPORT', 'PRIOR_LOW', 'POLE_LOW', 'FLAG_HIGH', 'FLAG_LOW',
  'CHANNEL_HIGH', 'CHANNEL_LOW', 'SWING_HIGH', 'SWING_LOW', 'BREAKOUT', 'SIGNAL', 'SURGE_DAY', 'SPRING_LOW', 'BREAKDOWN', 'RECLAIM_REF', 'GAP_DAY', 'RECENT_LOW',
] as const;

/** 선 끝 한 점 — 봉 이름표와 그 자리 값. */
export interface SetupPoint {
  at: string | null;
  level: number | null;
}

export interface SetupLine {
  role: SetupLineRole;
  from: SetupPoint;
  to: SetupPoint;
  /** 끝 봉 너머로 이어 그리는가(서버). */
  extend: boolean;
}

export interface SetupBox {
  role: SetupBoxRole;
  from_at: string | null;
  to_at: string | null;
  lo: number | null;
  hi: number | null;
}

export interface SetupPivot {
  at: string | null;
  price: number | null;
  label: string | null;
}

/** 러너가 이 셋업으로 연 후보(서버가 러너 시나리오와 맞춰 본 것) — 없으면 null. 가격 = 러너 시나리오의 10진 문자열. */
export interface SetupRunner {
  candidate_id: string;
  strategy: string | null;
  candidate_state: string | null;
  entry_state: string | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  expiry_at: string | null;
  /** 차트의 E/X 가 러너 시나리오의 것과 같은가(서버 판정). */
  chart_matches_runner: boolean | null;
}

export interface SetupItem {
  setup: string;
  timing: string;
  fact_id: string | null;
  archetype: string | null;
  playbook: string | null;
  package: string | null;
  scope: string | null;
  state: SetupState;
  state_at: string | null;
  bucket: SetupBucket | null;
  fired: boolean | null;
  shaped: boolean | null;
  formed_at: string | null;
  bars_since_formed: number | null;
  start_clipped: boolean;
  /** 그린 판정의 봉(서버 — 가장 최근에 성립한 봉). */
  judged_at: string | null;
  /** 러너 적격 표지(우선순위 순) — 옛 서버면 null. */
  eligibility: string[] | null;
  eligibility_blank_reason: string | null;
  entry: number | null;
  invalidation: number | null;
  hard_stop: number | null;
  atr: number | null;
  entry_dist_atr: number | null;
  lines: SetupLine[];
  boxes: SetupBox[];
  pivots: SetupPivot[];
  runner: SetupRunner | null;
}

/** `overlays.setups` — 일봉 겹침 블록. 옛 서버(키 없음)면 null, 계산 못 했으면 `items = null` + 사유. */
export interface SetupOverlay {
  rule_version: string | null;
  overlay_rule: string | null;
  lookback: number | null;
  items: SetupItem[] | null;
  blank_reason: string | null;
  /** 레이크 셋업 스캔이 이 종목을 싣는가(마지막 세션의 하한 — 러너 관문 아님). 옛 서버·판정 불가면 null. */
  lake_listing: string | null;
  lake_listing_blank_reason: string | null;
}

function point(value: unknown, path: string): SetupPoint {
  const x = obj(value, path);
  return { at: strOrNull(opt(x, 'at'), `${path}.at`), level: numOrNull(opt(x, 'level'), `${path}.level`) };
}

function runner(value: unknown, path: string): SetupRunner | null {
  if (value === null || value === undefined) return null;
  const r = obj(value, path);
  return {
    candidate_id: str(has(r, 'candidate_id', path), `${path}.candidate_id`),
    strategy: strOrNull(opt(r, 'strategy'), `${path}.strategy`),
    candidate_state: strOrNull(opt(r, 'candidate_state'), `${path}.candidate_state`),
    entry_state: strOrNull(opt(r, 'entry_state'), `${path}.entry_state`),
    entry: strOrNull(opt(r, 'entry'), `${path}.entry`),
    invalidation: strOrNull(opt(r, 'invalidation'), `${path}.invalidation`),
    hard_stop: strOrNull(opt(r, 'hard_stop'), `${path}.hard_stop`),
    expiry_at: strOrNull(opt(r, 'expiry_at'), `${path}.expiry_at`),
    chart_matches_runner: boolOrNull(opt(r, 'chart_matches_runner'), `${path}.chart_matches_runner`),
  };
}

/** 코드 목록(문자열) — 없으면 null(옛 서버). 모르는 코드도 읽는다(화면은 용어집에 없으면 원문). */
const codes = (value: unknown, path: string): string[] | null =>
  value === null || value === undefined ? null : list(value, path, (v, p) => str(v, p));

const many = <T>(o: Obj, key: string, path: string, each: (v: unknown, p: string) => T): T[] => {
  const v = opt(o, key);
  return v === null || v === undefined ? [] : list(v, `${path}.${key}`, each);
};

export function parseSetupItem(value: unknown, path: string): SetupItem {
  const x = obj(value, path);
  const n = (k: string) => numOrNull(opt(x, k), `${path}.${k}`);
  const s = (k: string) => strOrNull(opt(x, k), `${path}.${k}`);
  return {
    setup: str(has(x, 'setup', path), `${path}.setup`),
    timing: str(has(x, 'timing', path), `${path}.timing`),
    fact_id: s('fact_id'),
    archetype: s('archetype'),
    playbook: s('playbook'),
    package: s('package'),
    scope: s('scope'),
    state: oneOf(has(x, 'state', path), `${path}.state`, SETUP_STATES),
    state_at: s('state_at'),
    bucket: oneOfOrNull(opt(x, 'bucket'), `${path}.bucket`, SETUP_BUCKETS),
    fired: boolOrNull(opt(x, 'fired'), `${path}.fired`),
    shaped: boolOrNull(opt(x, 'shaped'), `${path}.shaped`),
    formed_at: s('formed_at'),
    bars_since_formed: n('bars_since_formed'),
    start_clipped: boolOrNull(opt(x, 'start_clipped'), `${path}.start_clipped`) ?? false,
    judged_at: s('judged_at'),
    eligibility: codes(opt(x, 'eligibility'), `${path}.eligibility`),
    eligibility_blank_reason: s('eligibility_blank_reason'),
    entry: n('entry'),
    invalidation: n('invalidation'),
    hard_stop: n('hard_stop'),
    atr: n('atr'),
    entry_dist_atr: n('entry_dist_atr'),
    lines: many(x, 'lines', path, (v, p) => {
      const l = obj(v, p);
      return {
        role: oneOf(has(l, 'role', p), `${p}.role`, LINE_ROLES),
        from: point(has(l, 'from', p), `${p}.from`),
        to: point(has(l, 'to', p), `${p}.to`),
        extend: boolOrNull(opt(l, 'extend'), `${p}.extend`) ?? false,
      };
    }),
    boxes: many(x, 'boxes', path, (v, p) => {
      const b = obj(v, p);
      return {
        role: oneOf(has(b, 'role', p), `${p}.role`, BOX_ROLES),
        from_at: strOrNull(opt(b, 'from_at'), `${p}.from_at`),
        to_at: strOrNull(opt(b, 'to_at'), `${p}.to_at`),
        lo: numOrNull(opt(b, 'lo'), `${p}.lo`),
        hi: numOrNull(opt(b, 'hi'), `${p}.hi`),
      };
    }),
    pivots: many(x, 'pivots', path, (v, p) => {
      const q = obj(v, p);
      return { at: strOrNull(opt(q, 'at'), `${p}.at`), price: numOrNull(opt(q, 'price'), `${p}.price`), label: strOrNull(opt(q, 'label'), `${p}.label`) };
    }),
    runner: runner(opt(x, 'runner'), `${path}.runner`),
  };
}

/** `overlays.setups`(또는 미니의 같은 블록) — 옛 서버(키 없음)면 null. */
export function parseSetupOverlay(value: unknown, path: string): SetupOverlay | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  const items = opt(o, 'items');
  return {
    rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
    overlay_rule: strOrNull(opt(o, 'overlay_rule'), `${path}.overlay_rule`),
    lake_listing: strOrNull(opt(o, 'lake_listing'), `${path}.lake_listing`),
    lake_listing_blank_reason: strOrNull(opt(o, 'lake_listing_blank_reason'), `${path}.lake_listing_blank_reason`),
    lookback: numOrNull(opt(o, 'lookback'), `${path}.lookback`),
    items: items === null || items === undefined ? null : list(items, `${path}.items`, parseSetupItem),
    blank_reason: strOrNull(opt(o, 'blank_reason'), `${path}.blank_reason`),
  };
}

// ─────────────────────────────── ui.setup_screen.v1 ───────────────────────────────

export const SETUP_SCREEN_SCHEMA = 'ui.setup_screen.v1';

/** 셋업 검색 한 줄 — 가격 = lake 10진 문자열(scale 4). */
export interface SetupScreenRow {
  instrument_id: string;
  symbol: string | null;
  name: string | null;
  setup: string;
  timing: string;
  fact_id: string | null;
  archetype: string | null;
  playbook: string | null;
  package: string | null;
  bucket: SetupBucket | null;
  proximity_ok: boolean | null;
  proximity_score: number | null;
  entry: string | null;
  invalidation: string | null;
  hard_stop: string | null;
  atr: string | null;
  entry_dist_atr: number | null;
  /** 배포에 고정된 우선순위 표의 순위 — 표에 없으면 null(사유 = gaps). */
  capital_rank: number | null;
  runner: { candidate_id: string; entry_state: string | null } | null;
  /** 러너 적격 표지 — 레이크가 실은 행이라 남는 관문은 러너 유니버스(서버). 옛 서버면 null. */
  eligibility: string[] | null;
  eligibility_blank_reason: string | null;
}

/** 거름 칸 하나의 선택지 — 값과 행 수(서버). */
export interface SetupFacet {
  value: string;
  count: number | null;
}

export interface SetupScreenData {
  market: 'KR' | 'US';
  as_of: string | null;
  source: { set: string | null; run_ts: string | null };
  rule_version: string | null;
  /** 거름 칸 건수(서버 — 거름과 무관한 그 시장 실행 전체). `runner` = `HELD`(러너 후보 있음) · `NONE`. 화면은 세지 않는다. */
  facets: { setup: SetupFacet[]; timing: SetupFacet[]; archetype: SetupFacet[]; bucket: SetupFacet[]; runner: SetupFacet[] };
  rows: SetupScreenRow[];
  gaps: { field: string; reason: string }[];
}

export type SetupScreenEnvelope = Envelope<typeof SETUP_SCREEN_SCHEMA, SetupScreenData>;

/** facets 칸 — `[{value, count}]` 또는 `{값: 수}` 또는 값 목록(계약 U, 너그럽게). */
function facet(value: unknown, path: string): SetupFacet[] {
  if (value === null || value === undefined) return [];
  if (Array.isArray(value)) {
    return list(value, path, (v, p) => {
      if (typeof v === 'string') return { value: v, count: null };
      const f = obj(v, p);
      const key = opt(f, 'value') ?? opt(f, 'code');
      return { value: str(key, `${p}.value`), count: numOrNull(opt(f, 'count'), `${p}.count`) };
    });
  }
  const o = obj(value, path);
  return Object.keys(o).map((k) => ({ value: k, count: numOrNull(o[k], `${path}.${k}`) }));
}

export function parseSetupScreen(raw: unknown): SetupScreenEnvelope {
  return parseEnvelope(raw, SETUP_SCREEN_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const src = opt(o, 'source');
    const so = src === null || src === undefined ? null : obj(src, `${path}.source`);
    const fv = opt(o, 'facets');
    const fo = fv === null || fv === undefined ? null : obj(fv, `${path}.facets`);
    const fp = `${path}.facets`;
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, ['KR', 'US'] as const),
      as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
      source: { set: so ? strOrNull(opt(so, 'set'), `${path}.source.set`) : null, run_ts: so ? strOrNull(opt(so, 'run_ts'), `${path}.source.run_ts`) : null },
      rule_version: strOrNull(opt(o, 'rule_version'), `${path}.rule_version`),
      facets: {
        setup: fo ? facet(opt(fo, 'setup'), `${fp}.setup`) : [],
        timing: fo ? facet(opt(fo, 'timing'), `${fp}.timing`) : [],
        archetype: fo ? facet(opt(fo, 'archetype'), `${fp}.archetype`) : [],
        bucket: fo ? facet(opt(fo, 'bucket'), `${fp}.bucket`) : [],
        runner: fo ? facet(opt(fo, 'runner'), `${fp}.runner`) : [],
      },
      rows: list(has(o, 'rows', path), `${path}.rows`, (v, p) => {
        const r = obj(v, p);
        const s = (k: string) => strOrNull(opt(r, k), `${p}.${k}`);
        const run = opt(r, 'runner');
        return {
          instrument_id: str(has(r, 'instrument_id', p), `${p}.instrument_id`),
          symbol: s('symbol'),
          name: s('name'),
          setup: str(has(r, 'setup', p), `${p}.setup`),
          timing: str(has(r, 'timing', p), `${p}.timing`),
          fact_id: s('fact_id'),
          archetype: s('archetype'),
          playbook: s('playbook'),
          package: s('package'),
          bucket: oneOfOrNull(opt(r, 'bucket'), `${p}.bucket`, SETUP_BUCKETS),
          proximity_ok: boolOrNull(opt(r, 'proximity_ok'), `${p}.proximity_ok`),
          proximity_score: numOrNull(opt(r, 'proximity_score'), `${p}.proximity_score`),
          entry: s('entry'),
          invalidation: s('invalidation'),
          hard_stop: s('hard_stop'),
          atr: s('atr'),
          entry_dist_atr: numOrNull(opt(r, 'entry_dist_atr'), `${p}.entry_dist_atr`),
          capital_rank: numOrNull(opt(r, 'capital_rank'), `${p}.capital_rank`),
          eligibility: codes(opt(r, 'eligibility'), `${p}.eligibility`),
          eligibility_blank_reason: s('eligibility_blank_reason'),
          runner:
            run === null || run === undefined
              ? null
              : (() => {
                  const ro = obj(run, `${p}.runner`);
                  return { candidate_id: str(has(ro, 'candidate_id', `${p}.runner`), `${p}.runner.candidate_id`), entry_state: strOrNull(opt(ro, 'entry_state'), `${p}.runner.entry_state`) };
                })(),
        };
      }),
      gaps: (() => {
        const g = opt(o, 'gaps');
        return g === null || g === undefined
          ? []
          : list(g, `${path}.gaps`, (v, p) => {
              const go = obj(v, p);
              return { field: str(has(go, 'field', p), `${p}.field`), reason: str(has(go, 'reason', p), `${p}.reason`) };
            });
      })(),
    };
  });
}

/** `setupKey` 의 역 — 서버 쌍 코드 `A2_BOX_BREAKOUT_T2` → 셋업 코드와 짧은 타이밍. 그 모양이 아니면 null. */
export function pairOfKey(key: string): { setup: string; timing: string } | null {
  const m = /^(.+)_(T[1-6])$/.exec(key);
  return m ? { setup: m[1], timing: m[2] } : null;
}

/** 셋업 코드의 짧은 타이밍(`T2`) — 긴 표기(`T2_LINE_CROSS`)도 받는다. */
export function timingShort(timing: string): string {
  const m = /^T[1-6]/.exec(timing);
  return m ? m[0] : timing;
}

/** 차트·검색 공통 셋업 키(`A2_BOX_BREAKOUT_T2`) — 용어집 `tag` 사전의 `SETUP_<키>` 이름과 맞춘다. */
export function setupKey(setup: string, timing: string): string {
  return `${setup}_${timingShort(timing)}`;
}

