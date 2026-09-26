/**
 * plan/UI.md §21 지도·자료실 조회 모델 — 타입과 런타임 가드(Rust `surface_http/atlas.rs` 가 생산).
 *
 * - `ui.market_map.v1`: 한 시장의 전 종목(열 순서 배열 `columns`/`rows`) · 묶음(업종·세부 업종·섹터 ETF) · 좌표 · 봇이 아는 것.
 * - `ui.relationship_graph.v1`: 한 종목 중심의 묶음·연계와 봇이 아는 것(요청 한 번).
 * - `ui.knowledge.v1` · `ui.report_library.v1`: 지식 항목 · 리포트 기록.
 * 가드는 계약에 적힌 필드만 통과시키고, 값이 없으면 null + 사유를 그대로 둔다. 연결 규칙(`link_kinds`)도 서버가 준 그대로다 —
 * 화면은 그 열이 같은 종목만 강조하고 관계 세기·점수를 만들지 않는다.
 */
import {
  arr,
  blankReasonOptional,
  boolOrNull,
  dateOrNull,
  fail,
  has,
  intOrNull,
  list,
  listCut,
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
  type ListCut,
} from './guard';

export const ATLAS_SCHEMA = {
  marketMap: 'ui.market_map.v1',
  relationshipGraph: 'ui.relationship_graph.v1',
  knowledge: 'ui.knowledge.v1',
  reportLibrary: 'ui.report_library.v1',
} as const;

export type AtlasMarket = 'KR' | 'US';
export const ATLAS_MARKETS = ['KR', 'US'] as const;

/** 연결 종류(서버 어휘) — 같은 열 값을 가진 종목끼리 잇는다(LINKED 는 `links` 목록). */
export const LINK_KINDS = ['SECTOR', 'INDUSTRY', 'SECTOR_ETF', 'LINKED'] as const;
export type LinkKindCode = (typeof LINK_KINDS)[number];
export const LINK_STATUSES = ['OK', 'EMPTY', 'NOT_READY', 'UNSUPPORTED'] as const;
export const NAME_STATUSES = ['OK', 'UNRESOLVED', 'UNASSIGNED'] as const;
export type NameStatus = (typeof NAME_STATUSES)[number];

export interface LinkKind {
  kind: LinkKindCode;
  /** 행의 어느 열이 같으면 이어지는가(`sector`·`industry`·`fund`) — LINKED 는 null. */
  column: 'sector' | 'industry' | 'fund' | null;
  label: string;
  status: (typeof LINK_STATUSES)[number];
  basis: string;
  blank_reason: string | null;
}

export interface MapGroup {
  id: string;
  code: string;
  name: string | null;
  name_status: NameStatus;
  /** false = 이 묶음을 같이 가진 것은 연결이 아니다(분류 없음). */
  connects: boolean;
  count: number;
  mcap_known: number;
  mcap_sum: number | null;
  as_of: string | null;
  /** 업종 원(sectors)만 좌표가 있다. */
  x: number | null;
  y: number | null;
  r: number | null;
}

export interface MapNode {
  code: string;
  name: string;
  board: string;
  sector: number;
  industry: number | null;
  fund: number | null;
  mcap: number | null;
  x: number;
  y: number;
  r: number;
  /** `bot_states` 의 번호(러너가 아는 것이 없으면 null). */
  bot: number | null;
}

export interface BotState {
  bound: boolean;
  candidates: number;
  candidate_states: string[];
  entry_states: string[];
  held: number;
}

export interface LinkEnd {
  market: AtlasMarket | null;
  code: string;
  blank_reason: string | null;
}

export interface MapLink {
  relation_id: string;
  relation_type: string | null;
  label: string | null;
  verified_at: string | null;
  evidence_url: string | null;
  a: LinkEnd;
  b: LinkEnd;
}

export interface SourceAsOf {
  source: string;
  as_of: string | null;
  fetched_at: string | null;
  blank_reason: string | null;
}

export interface Gap {
  field: string;
  reason: string;
}

export interface RuntimeSourceLite {
  status: string;
  blank_reason: string | null;
  as_of: string | null;
}

export interface MarketMapData {
  market: AtlasMarket;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  sources_as_of: SourceAsOf[];
  counts: { nodes: number; sectors: number; sector_assigned: number; mcap_known: number };
  mcap_unit: string;
  layout: { scale: number; bounds: [number, number, number, number] };
  sectors: MapGroup[];
  industries: MapGroup[];
  industries_blank_reason: string | null;
  funds: MapGroup[];
  funds_blank_reason: string | null;
  nodes: MapNode[];
  bot_states: BotState[];
  bot: {
    runtime_source: RuntimeSourceLite | null;
    bound_count: number;
    candidate_count: number;
    held_count: number;
    not_on_map: string[];
    lake: { status: string; blank_reason: string | null; partitions: number | null; instruments: number | null; nodes_with_bars: number };
  };
  link_kinds: LinkKind[];
  links: MapLink[];
  links_blank_reason: string | null;
  row_defects: { code: string; reason: string }[];
  gaps: Gap[];
}

export type MarketMapEnvelope = Envelope<typeof ATLAS_SCHEMA.marketMap, MarketMapData>;

const COLUMNS = ['code', 'name', 'board', 'sector', 'industry', 'fund', 'mcap', 'x', 'y', 'r', 'bot'] as const;

function int(value: unknown, path: string): number {
  const n = num(value, path);
  if (!Number.isInteger(n)) fail(path, '정수', value);
  return n;
}

function count(value: unknown, path: string): number {
  const n = intOrNull(value, path);
  if (n === null) fail(path, '0 이상 정수', value);
  return n;
}

function parseGap(v: unknown, p: string): Gap {
  const o = obj(v, p);
  return { field: str(has(o, 'field', p), `${p}.field`), reason: str(has(o, 'reason', p), `${p}.reason`) };
}

function parseLinkKind(v: unknown, p: string): LinkKind {
  const o = obj(v, p);
  const column = has(o, 'column', p);
  return {
    kind: oneOf(has(o, 'kind', p), `${p}.kind`, LINK_KINDS),
    column: column === null ? null : oneOf(column, `${p}.column`, ['sector', 'industry', 'fund'] as const),
    label: str(has(o, 'label', p), `${p}.label`),
    status: oneOf(has(o, 'status', p), `${p}.status`, LINK_STATUSES),
    basis: str(has(o, 'basis', p), `${p}.basis`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseGroup(v: unknown, p: string, placed: boolean): MapGroup {
  const o = obj(v, p);
  const coord = (k: string) => (placed ? int(has(o, k, p), `${p}.${k}`) : null);
  return {
    id: str(has(o, 'id', p), `${p}.id`),
    code: str(has(o, 'code', p), `${p}.code`),
    name: strOrNull(has(o, 'name', p), `${p}.name`),
    name_status: oneOf(has(o, 'name_status', p), `${p}.name_status`, NAME_STATUSES),
    connects: has(o, 'connects', p) === true,
    count: count(has(o, 'count', p), `${p}.count`),
    mcap_known: count(has(o, 'mcap_known', p), `${p}.mcap_known`),
    mcap_sum: numOrNull(has(o, 'mcap_sum', p), `${p}.mcap_sum`),
    as_of: dateOrNull(opt(o, 'as_of'), `${p}.as_of`),
    x: coord('x'),
    y: coord('y'),
    r: coord('r'),
  };
}

function parseEnd(v: unknown, p: string): LinkEnd {
  const o = obj(v, p);
  const market = has(o, 'market', p);
  return {
    market: market === null ? null : oneOf(market, `${p}.market`, ATLAS_MARKETS),
    code: str(has(o, 'code', p), `${p}.code`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseLink(v: unknown, p: string): MapLink {
  const o = obj(v, p);
  const url = strOrNull(has(o, 'evidence_url', p), `${p}.evidence_url`);
  if (url !== null && !url.startsWith('https://')) fail(`${p}.evidence_url`, 'https 주소', url);
  return {
    relation_id: str(has(o, 'relation_id', p), `${p}.relation_id`),
    relation_type: strOrNull(has(o, 'relation_type', p), `${p}.relation_type`),
    label: strOrNull(has(o, 'label', p), `${p}.label`),
    verified_at: strOrNull(has(o, 'verified_at', p), `${p}.verified_at`),
    evidence_url: url,
    a: parseEnd(has(o, 'a', p), `${p}.a`),
    b: parseEnd(has(o, 'b', p), `${p}.b`),
  };
}

function parseRuntimeSource(v: unknown, p: string): RuntimeSourceLite | null {
  if (v === null) return null;
  const o = obj(v, p);
  return {
    status: str(has(o, 'status', p), `${p}.status`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    as_of: timeOrNull(has(o, 'as_of', p), `${p}.as_of`),
  };
}

function parseMarketMapData(raw: unknown, p: string): MarketMapData {
  const o = obj(raw, p);
  const columns = arr(has(o, 'columns', p), `${p}.columns`);
  if (columns.length !== COLUMNS.length || columns.some((c, i) => c !== COLUMNS[i])) fail(`${p}.columns`, COLUMNS.join(','), columns.join(','));
  const sectors = list(has(o, 'sectors', p), `${p}.sectors`, (v, q) => parseGroup(v, q, true));
  const industries = list(has(o, 'industries', p), `${p}.industries`, (v, q) => parseGroup(v, q, false));
  const funds = list(has(o, 'funds', p), `${p}.funds`, (v, q) => parseGroup(v, q, false));
  const botStates = list(has(o, 'bot_states', p), `${p}.bot_states`, (v, q) => {
    const s = obj(v, q);
    return {
      bound: has(s, 'bound', q) === true,
      candidates: count(has(s, 'candidates', q), `${q}.candidates`),
      candidate_states: list(has(s, 'candidate_states', q), `${q}.candidate_states`, str),
      entry_states: list(has(s, 'entry_states', q), `${q}.entry_states`, str),
      held: count(has(s, 'held', q), `${q}.held`),
    };
  });
  const index = (v: unknown, q: string, size: number): number | null => {
    if (v === null) return null;
    const n = int(v, q);
    if (n < 0 || n >= size) fail(q, `0..${size - 1} 번호`, v);
    return n;
  };
  const nodes = arr(has(o, 'rows', p), `${p}.rows`).map((row, i): MapNode => {
    const q = `${p}.rows[${i}]`;
    const r = arr(row, q);
    if (r.length !== COLUMNS.length) fail(q, `${COLUMNS.length}칸`, `${r.length}칸`);
    const sector = index(r[3], `${q}[3]`, sectors.length);
    if (sector === null) fail(`${q}[3]`, '업종 번호', null);
    return {
      code: str(r[0], `${q}[0]`),
      name: str(r[1], `${q}[1]`),
      board: str(r[2], `${q}[2]`),
      sector,
      industry: index(r[4], `${q}[4]`, industries.length),
      fund: index(r[5], `${q}[5]`, funds.length),
      mcap: numOrNull(r[6], `${q}[6]`),
      x: int(r[7], `${q}[7]`),
      y: int(r[8], `${q}[8]`),
      r: int(r[9], `${q}[9]`),
      bot: index(r[10], `${q}[10]`, botStates.length),
    };
  });
  const layout = obj(has(o, 'layout', p), `${p}.layout`);
  const bounds = arr(has(layout, 'bounds', `${p}.layout`), `${p}.layout.bounds`).map((v, i) => int(v, `${p}.layout.bounds[${i}]`));
  if (bounds.length !== 4) fail(`${p}.layout.bounds`, '4칸', `${bounds.length}칸`);
  const counts = obj(has(o, 'counts', p), `${p}.counts`);
  const bot = obj(has(o, 'bot', p), `${p}.bot`);
  const lake = obj(has(bot, 'lake', `${p}.bot`), `${p}.bot.lake`);
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    sources_as_of: list(has(o, 'sources_as_of', p), `${p}.sources_as_of`, (v, q) => {
      const s = obj(v, q);
      return {
        source: str(has(s, 'source', q), `${q}.source`),
        as_of: dateOrNull(has(s, 'as_of', q), `${q}.as_of`),
        fetched_at: strOrNull(has(s, 'fetched_at', q), `${q}.fetched_at`),
        blank_reason: strOrNull(has(s, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
    counts: {
      nodes: count(has(counts, 'nodes', `${p}.counts`), `${p}.counts.nodes`),
      sectors: count(has(counts, 'sectors', `${p}.counts`), `${p}.counts.sectors`),
      sector_assigned: count(has(counts, 'sector_assigned', `${p}.counts`), `${p}.counts.sector_assigned`),
      mcap_known: count(has(counts, 'mcap_known', `${p}.counts`), `${p}.counts.mcap_known`),
    },
    mcap_unit: str(has(o, 'mcap_unit', p), `${p}.mcap_unit`),
    layout: { scale: num(has(layout, 'scale', `${p}.layout`), `${p}.layout.scale`), bounds: bounds as [number, number, number, number] },
    sectors,
    industries,
    industries_blank_reason: strOrNull(has(o, 'industries_blank_reason', p), `${p}.industries_blank_reason`),
    funds,
    funds_blank_reason: strOrNull(has(o, 'funds_blank_reason', p), `${p}.funds_blank_reason`),
    nodes,
    bot_states: botStates,
    bot: {
      runtime_source: parseRuntimeSource(has(bot, 'runtime_source', `${p}.bot`), `${p}.bot.runtime_source`),
      bound_count: count(has(bot, 'bound_count', `${p}.bot`), `${p}.bot.bound_count`),
      candidate_count: count(has(bot, 'candidate_count', `${p}.bot`), `${p}.bot.candidate_count`),
      held_count: count(has(bot, 'held_count', `${p}.bot`), `${p}.bot.held_count`),
      not_on_map: list(has(bot, 'not_on_map', `${p}.bot`), `${p}.bot.not_on_map`, str),
      lake: {
        status: str(has(lake, 'status', `${p}.bot.lake`), `${p}.bot.lake.status`),
        blank_reason: strOrNull(has(lake, 'blank_reason', `${p}.bot.lake`), `${p}.bot.lake.blank_reason`),
        partitions: intOrNull(has(lake, 'partitions', `${p}.bot.lake`), `${p}.bot.lake.partitions`),
        instruments: intOrNull(has(lake, 'instruments', `${p}.bot.lake`), `${p}.bot.lake.instruments`),
        nodes_with_bars: count(has(lake, 'nodes_with_bars', `${p}.bot.lake`), `${p}.bot.lake.nodes_with_bars`),
      },
    },
    link_kinds: list(has(o, 'link_kinds', p), `${p}.link_kinds`, parseLinkKind),
    links: list(has(o, 'links', p), `${p}.links`, parseLink),
    links_blank_reason: strOrNull(has(o, 'links_blank_reason', p), `${p}.links_blank_reason`),
    row_defects: list(has(o, 'row_defects', p), `${p}.row_defects`, (v, q) => {
      const d = obj(v, q);
      return { code: str(has(d, 'code', q), `${q}.code`), reason: str(has(d, 'reason', q), `${q}.reason`) };
    }),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, parseGap),
  };
}

export function parseMarketMap(raw: unknown): MarketMapEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.marketMap, parseMarketMapData);
}

// ─────────────────────────────── ui.relationship_graph.v1 ───────────────────────────────

export interface GroupRef {
  kind: string;
  id: string;
  code: string;
  name: string | null;
  name_status: NameStatus;
  connects: boolean;
}

export interface Peer {
  code: string;
  name: string;
  mcap: number | null;
}

export interface RelationGroup extends GroupRef {
  as_of: string | null;
  basis: string | null;
  peer_count: number;
  members: Peer[];
  members_truncated: boolean;
  blank_reason: string | null;
}

export interface RelationLink {
  relation_id: string;
  relation_type: string | null;
  label: string | null;
  verified_at: string | null;
  evidence_url: string | null;
  other: {
    market: AtlasMarket | null;
    code: string;
    name: string | null;
    sector: { id: string; name: string | null; name_status: NameStatus } | null;
    blank_reason: string | null;
  };
}

export interface RelationshipGraphData {
  market: AtlasMarket;
  code: string;
  depth: 1 | 2;
  center: {
    code: string;
    name: string;
    board: string;
    mcap: number | null;
    mcap_unit: string;
    sector: GroupRef;
    industry: GroupRef | null;
    industry_blank_reason: string | null;
    fund: GroupRef | null;
    fund_blank_reason: string | null;
  };
  bot: {
    lake: { status: string; first_date: string | null; last_date: string | null; sessions: number | null; blank_reason: string | null };
    runtime: {
      status: string;
      blank_reason: string | null;
      as_of: string | null;
      bound: boolean | null;
      candidates: { candidate_id: string; state: string; entry_state: string | null; strategy_id: string }[];
      held: number | null;
    };
  };
  groups: RelationGroup[];
  links: RelationLink[];
  links_blank_reason: string | null;
  link_kinds: LinkKind[];
  gaps: Gap[];
}

export type RelationshipGraphEnvelope = Envelope<typeof ATLAS_SCHEMA.relationshipGraph, RelationshipGraphData>;

function parseGroupRef(v: unknown, p: string): GroupRef {
  const o = obj(v, p);
  return {
    kind: str(has(o, 'kind', p), `${p}.kind`),
    id: str(has(o, 'id', p), `${p}.id`),
    code: str(has(o, 'code', p), `${p}.code`),
    name: strOrNull(has(o, 'name', p), `${p}.name`),
    name_status: oneOf(has(o, 'name_status', p), `${p}.name_status`, NAME_STATUSES),
    connects: has(o, 'connects', p) === true,
  };
}

function parsePeer(v: unknown, p: string): Peer {
  const o = obj(v, p);
  return { code: str(has(o, 'code', p), `${p}.code`), name: str(has(o, 'name', p), `${p}.name`), mcap: numOrNull(has(o, 'mcap', p), `${p}.mcap`) };
}

function parseRelationsData(raw: unknown, p: string): RelationshipGraphData {
  const o = obj(raw, p);
  const c = obj(has(o, 'center', p), `${p}.center`);
  const cp = `${p}.center`;
  const bot = obj(has(o, 'bot', p), `${p}.bot`);
  const lake = obj(has(bot, 'lake', `${p}.bot`), `${p}.bot.lake`);
  const rt = obj(has(bot, 'runtime', `${p}.bot`), `${p}.bot.runtime`);
  const rp = `${p}.bot.runtime`;
  const nullable = <T>(v: unknown, q: string, parse: (v: unknown, q: string) => T): T | null => (v === null ? null : parse(v, q));
  const depth = has(o, 'depth', p);
  if (depth !== 1 && depth !== 2) fail(`${p}.depth`, '1 또는 2', depth);
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    code: str(has(o, 'code', p), `${p}.code`),
    depth,
    center: {
      code: str(has(c, 'code', cp), `${cp}.code`),
      name: str(has(c, 'name', cp), `${cp}.name`),
      board: str(has(c, 'board', cp), `${cp}.board`),
      mcap: numOrNull(has(c, 'mcap', cp), `${cp}.mcap`),
      mcap_unit: str(has(c, 'mcap_unit', cp), `${cp}.mcap_unit`),
      sector: parseGroupRef(has(c, 'sector', cp), `${cp}.sector`),
      industry: nullable(has(c, 'industry', cp), `${cp}.industry`, parseGroupRef),
      industry_blank_reason: strOrNull(has(c, 'industry_blank_reason', cp), `${cp}.industry_blank_reason`),
      fund: nullable(has(c, 'fund', cp), `${cp}.fund`, parseGroupRef),
      fund_blank_reason: strOrNull(has(c, 'fund_blank_reason', cp), `${cp}.fund_blank_reason`),
    },
    bot: {
      lake: {
        status: str(has(lake, 'status', `${p}.bot.lake`), `${p}.bot.lake.status`),
        first_date: dateOrNull(has(lake, 'first_date', `${p}.bot.lake`), `${p}.bot.lake.first_date`),
        last_date: dateOrNull(has(lake, 'last_date', `${p}.bot.lake`), `${p}.bot.lake.last_date`),
        sessions: intOrNull(has(lake, 'sessions', `${p}.bot.lake`), `${p}.bot.lake.sessions`),
        blank_reason: strOrNull(has(lake, 'blank_reason', `${p}.bot.lake`), `${p}.bot.lake.blank_reason`),
      },
      runtime: {
        status: str(has(rt, 'status', rp), `${rp}.status`),
        blank_reason: strOrNull(has(rt, 'blank_reason', rp), `${rp}.blank_reason`),
        as_of: timeOrNull(has(rt, 'as_of', rp), `${rp}.as_of`),
        bound: boolOrNull(has(rt, 'bound', rp), `${rp}.bound`),
        candidates: list(has(rt, 'candidates', rp), `${rp}.candidates`, (v, q) => {
          const x = obj(v, q);
          return {
            candidate_id: str(has(x, 'candidate_id', q), `${q}.candidate_id`),
            state: str(has(x, 'state', q), `${q}.state`),
            entry_state: strOrNull(has(x, 'entry_state', q), `${q}.entry_state`),
            strategy_id: str(has(x, 'strategy_id', q), `${q}.strategy_id`),
          };
        }),
        held: intOrNull(has(rt, 'held', rp), `${rp}.held`),
      },
    },
    groups: list(has(o, 'groups', p), `${p}.groups`, (v, q): RelationGroup => {
      const g = obj(v, q);
      return {
        ...parseGroupRef(v, q),
        as_of: dateOrNull(has(g, 'as_of', q), `${q}.as_of`),
        basis: strOrNull(has(g, 'basis', q), `${q}.basis`),
        peer_count: count(has(g, 'peer_count', q), `${q}.peer_count`),
        members: list(has(g, 'members', q), `${q}.members`, parsePeer),
        members_truncated: has(g, 'members_truncated', q) === true,
        blank_reason: blankReasonOptional(g, q),
      };
    }),
    links: list(has(o, 'links', p), `${p}.links`, (v, q): RelationLink => {
      const l = obj(v, q);
      const other = obj(has(l, 'other', q), `${q}.other`);
      const op = `${q}.other`;
      const market = has(other, 'market', op);
      const sector = opt(other, 'sector');
      return {
        relation_id: str(has(l, 'relation_id', q), `${q}.relation_id`),
        relation_type: strOrNull(has(l, 'relation_type', q), `${q}.relation_type`),
        label: strOrNull(has(l, 'label', q), `${q}.label`),
        verified_at: strOrNull(has(l, 'verified_at', q), `${q}.verified_at`),
        evidence_url: strOrNull(has(l, 'evidence_url', q), `${q}.evidence_url`),
        other: {
          market: market === null ? null : oneOf(market, `${op}.market`, ATLAS_MARKETS),
          code: str(has(other, 'code', op), `${op}.code`),
          name: strOrNull(opt(other, 'name'), `${op}.name`),
          sector:
            sector === null
              ? null
              : (() => {
                  const s = obj(sector, `${op}.sector`);
                  return {
                    id: str(has(s, 'id', `${op}.sector`), `${op}.sector.id`),
                    name: strOrNull(has(s, 'name', `${op}.sector`), `${op}.sector.name`),
                    name_status: oneOf(has(s, 'name_status', `${op}.sector`), `${op}.sector.name_status`, NAME_STATUSES),
                  };
                })(),
          blank_reason: strOrNull(has(other, 'blank_reason', op), `${op}.blank_reason`),
        },
      };
    }),
    links_blank_reason: strOrNull(has(o, 'links_blank_reason', p), `${p}.links_blank_reason`),
    link_kinds: list(has(o, 'link_kinds', p), `${p}.link_kinds`, parseLinkKind),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, parseGap),
  };
}

export function parseRelationshipGraph(raw: unknown): RelationshipGraphEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.relationshipGraph, parseRelationsData);
}

/** 관계망 요청(요청 한 번 — 주제가 아니다). */
export interface RelationsRequest {
  market: AtlasMarket;
  code: string;
  depth: 1 | 2;
}

export const RELATIONS_PATH = '/api/v1/atlas/relations';

export function relationsPath(req: RelationsRequest): string {
  const q = new URLSearchParams({ market: req.market, code: req.code, depth: String(req.depth) });
  return `${RELATIONS_PATH}?${q.toString()}`;
}

// ─────────────────────────────── ui.knowledge.v1 ───────────────────────────────

export const KNOWLEDGE_KINDS = ['SYMBOL_THESIS', 'SECTOR_VIEW', 'STRATEGY_NOTE'] as const;

export interface KnowledgeItem {
  item_id: string;
  kind: (typeof KNOWLEDGE_KINDS)[number];
  title: string;
  content: string;
  source: string;
  source_file: string | null;
  registered_at: string | null;
  registered_at_blank_reason: string | null;
  symbol: string | null;
  name: string | null;
  market: AtlasMarket | null;
  sector: string | null;
  published_date: string | null;
  tags: string[];
  blank_reason: string | null;
}

export interface BrokenRecord {
  file: string | null;
  reason: string;
}

export interface KnowledgeData {
  status: 'OK' | 'EMPTY' | 'BROKEN';
  blank_reason: string | null;
  total: number;
  by_kind: Record<string, number>;
  symbol_count: number;
  sector_count: number;
  items: KnowledgeItem[];
  growth: { date: string; added: number; total: number }[];
  first_registered_at: string | null;
  broken: BrokenRecord[];
  learning: null;
  learning_blank_reason: string | null;
  cuts: ListCut[];
}

export type KnowledgeEnvelope = Envelope<typeof ATLAS_SCHEMA.knowledge, KnowledgeData>;

function parseBroken(v: unknown, p: string): BrokenRecord {
  const o = obj(v, p);
  return { file: strOrNull(has(o, 'file', p), `${p}.file`), reason: str(has(o, 'reason', p), `${p}.reason`) };
}

function parseKnowledgeData(raw: unknown, p: string): KnowledgeData {
  const o = obj(raw, p);
  const byKind = obj(has(o, 'by_kind', p), `${p}.by_kind`);
  const items = list(has(o, 'items', p), `${p}.items`, (v, q): KnowledgeItem => {
    const i = obj(v, q);
    const market = has(i, 'market', q);
    return {
      item_id: str(has(i, 'item_id', q), `${q}.item_id`),
      kind: oneOf(has(i, 'kind', q), `${q}.kind`, KNOWLEDGE_KINDS),
      title: str(has(i, 'title', q), `${q}.title`),
      content: str(has(i, 'content', q), `${q}.content`),
      source: str(has(i, 'source', q), `${q}.source`),
      source_file: strOrNull(has(i, 'source_file', q), `${q}.source_file`),
      registered_at: timeOrNull(has(i, 'registered_at', q), `${q}.registered_at`),
      registered_at_blank_reason: strOrNull(has(i, 'registered_at_blank_reason', q), `${q}.registered_at_blank_reason`),
      symbol: strOrNull(has(i, 'symbol', q), `${q}.symbol`),
      name: strOrNull(has(i, 'name', q), `${q}.name`),
      market: market === null ? null : oneOf(market, `${q}.market`, ATLAS_MARKETS),
      sector: strOrNull(has(i, 'sector', q), `${q}.sector`),
      published_date: dateOrNull(has(i, 'published_date', q), `${q}.published_date`),
      tags: list(has(i, 'tags', q), `${q}.tags`, str),
      blank_reason: strOrNull(has(i, 'blank_reason', q), `${q}.blank_reason`),
    };
  });
  const cuts: ListCut[] = [];
  listCut(o, 'items', p, items.length, cuts);
  return {
    status: oneOf(has(o, 'status', p), `${p}.status`, ['OK', 'EMPTY', 'BROKEN'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    total: count(has(o, 'total', p), `${p}.total`),
    by_kind: Object.fromEntries(KNOWLEDGE_KINDS.map((k) => [k, count(has(byKind, k, `${p}.by_kind`), `${p}.by_kind.${k}`)])),
    symbol_count: count(has(o, 'symbol_count', p), `${p}.symbol_count`),
    sector_count: count(has(o, 'sector_count', p), `${p}.sector_count`),
    items,
    growth: list(has(o, 'growth', p), `${p}.growth`, (v, q) => {
      const g = obj(v, q);
      return {
        date: str(has(g, 'date', q), `${q}.date`),
        added: count(has(g, 'added', q), `${q}.added`),
        total: count(has(g, 'total', q), `${q}.total`),
      };
    }),
    first_registered_at: timeOrNull(has(o, 'first_registered_at', p), `${p}.first_registered_at`),
    broken: list(has(o, 'broken', p), `${p}.broken`, parseBroken),
    learning: null,
    learning_blank_reason: strOrNull(has(o, 'learning_blank_reason', p), `${p}.learning_blank_reason`),
    cuts,
  };
}

export function parseKnowledge(raw: unknown): KnowledgeEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.knowledge, parseKnowledgeData);
}

// ─────────────────────────────── ui.report_library.v1 ───────────────────────────────

export const DOC_KINDS = ['COMPANY_REPORT', 'STRATEGY_MATERIAL', 'UNKNOWN'] as const;

export interface ReportSummary {
  thesis: string;
  target_basis: string | null;
  risks: string[];
  key_points: string[];
  keywords: string[];
  key_metrics: string[];
  model: string;
  generated_at: string | null;
}

export interface ReportRecord {
  file_sha256: string;
  source_file: string;
  registered_at: string | null;
  registered_at_blank_reason: string | null;
  doc_kind: (typeof DOC_KINDS)[number];
  doc_kind_reason: string | null;
  title: string | null;
  title_blank_reason: string | null;
  symbol: string | null;
  name: string | null;
  name_blank_reason: string | null;
  symbol_confidence: 'HIGH' | 'MEDIUM' | 'UNMATCHED';
  symbol_candidates: string[];
  symbol_blank_reason: string | null;
  broker: string | null;
  broker_blank_reason: string | null;
  published_date: string | null;
  published_date_blank_reason: string | null;
  target_price_krw: number | null;
  target_price_blank_reason: string | null;
  opinion: string | null;
  opinion_blank_reason: string | null;
  full_text_chars: number | null;
  text_blank_reason: string | null;
  extractor: string | null;
  summary: ReportSummary | null;
  summary_blank_reason: string | null;
  processed_relpath: string | null;
  source_url: string | null;
  discovery_source: string | null;
  strategy_proposal_ids: string[];
  strategy_blank_reason: string | null;
}

export interface ReportLibraryData {
  status: 'OK' | 'EMPTY' | 'BROKEN';
  blank_reason: string | null;
  count: number;
  counts: Record<string, number>;
  items: ReportRecord[];
  broken: BrokenRecord[];
  inbox: { pending: number | null; path: string; blank_reason: string | null };
  cuts: ListCut[];
}

export type ReportLibraryEnvelope = Envelope<typeof ATLAS_SCHEMA.reportLibrary, ReportLibraryData>;

function parseSummary(v: unknown, p: string): ReportSummary | null {
  if (v === null) return null;
  const s = obj(v, p);
  return {
    thesis: str(has(s, 'thesis', p), `${p}.thesis`),
    target_basis: strOrNull(has(s, 'target_basis', p), `${p}.target_basis`),
    risks: list(has(s, 'risks', p), `${p}.risks`, str),
    key_points: list(has(s, 'key_points', p), `${p}.key_points`, str),
    keywords: list(has(s, 'keywords', p), `${p}.keywords`, str),
    key_metrics: list(has(s, 'key_metrics', p), `${p}.key_metrics`, str),
    model: str(has(s, 'model', p), `${p}.model`),
    generated_at: timeOrNull(has(s, 'generated_at', p), `${p}.generated_at`),
  };
}

function parseRecord(v: unknown, q: string): ReportRecord {
  const r = obj(v, q);
  const t = (k: string) => strOrNull(has(r, k, q), `${q}.${k}`);
  const url = t('source_url');
  if (url !== null && !url.startsWith('https://')) fail(`${q}.source_url`, 'https 주소', url);
  return {
    file_sha256: str(has(r, 'file_sha256', q), `${q}.file_sha256`),
    source_file: str(has(r, 'source_file', q), `${q}.source_file`),
    registered_at: timeOrNull(has(r, 'registered_at', q), `${q}.registered_at`),
    registered_at_blank_reason: t('registered_at_blank_reason'),
    doc_kind: oneOf(has(r, 'doc_kind', q), `${q}.doc_kind`, DOC_KINDS),
    doc_kind_reason: t('doc_kind_reason'),
    title: t('title'),
    title_blank_reason: t('title_blank_reason'),
    symbol: t('symbol'),
    name: t('name'),
    name_blank_reason: t('name_blank_reason'),
    symbol_confidence: oneOf(has(r, 'symbol_confidence', q), `${q}.symbol_confidence`, ['HIGH', 'MEDIUM', 'UNMATCHED'] as const),
    symbol_candidates: list(has(r, 'symbol_candidates', q), `${q}.symbol_candidates`, str),
    symbol_blank_reason: t('symbol_blank_reason'),
    broker: t('broker'),
    broker_blank_reason: t('broker_blank_reason'),
    published_date: dateOrNull(has(r, 'published_date', q), `${q}.published_date`),
    published_date_blank_reason: t('published_date_blank_reason'),
    target_price_krw: numOrNull(has(r, 'target_price_krw', q), `${q}.target_price_krw`),
    target_price_blank_reason: t('target_price_blank_reason'),
    opinion: t('opinion'),
    opinion_blank_reason: t('opinion_blank_reason'),
    full_text_chars: intOrNull(has(r, 'full_text_chars', q), `${q}.full_text_chars`),
    text_blank_reason: t('text_blank_reason'),
    extractor: t('extractor'),
    summary: parseSummary(has(r, 'summary', q), `${q}.summary`),
    summary_blank_reason: t('summary_blank_reason'),
    processed_relpath: t('processed_relpath'),
    source_url: url,
    discovery_source: t('discovery_source'),
    strategy_proposal_ids: list(has(r, 'strategy_proposal_ids', q), `${q}.strategy_proposal_ids`, str),
    strategy_blank_reason: t('strategy_blank_reason'),
  };
}

function parseLibraryData(raw: unknown, p: string): ReportLibraryData {
  const o = obj(raw, p);
  const counts = obj(has(o, 'counts', p), `${p}.counts`);
  const inbox = obj(has(o, 'inbox', p), `${p}.inbox`);
  const items = list(has(o, 'items', p), `${p}.items`, parseRecord);
  const cuts: ListCut[] = [];
  listCut(o, 'items', p, items.length, cuts);
  return {
    status: oneOf(has(o, 'status', p), `${p}.status`, ['OK', 'EMPTY', 'BROKEN'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    count: count(has(o, 'count', p), `${p}.count`),
    counts: Object.fromEntries(DOC_KINDS.map((k) => [k, count(has(counts, k, `${p}.counts`), `${p}.counts.${k}`)])),
    items,
    broken: list(has(o, 'broken', p), `${p}.broken`, parseBroken),
    inbox: {
      pending: intOrNull(has(inbox, 'pending', `${p}.inbox`), `${p}.inbox.pending`),
      path: str(has(inbox, 'path', `${p}.inbox`), `${p}.inbox.path`),
      blank_reason: strOrNull(has(inbox, 'blank_reason', `${p}.inbox`), `${p}.inbox.blank_reason`),
    },
    cuts,
  };
}

export function parseReportLibrary(raw: unknown): ReportLibraryEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.reportLibrary, parseLibraryData);
}

