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
  type Obj,
} from './guard';

export const ATLAS_SCHEMA = {
  marketMap: 'ui.market_map.v1',
  relationshipGraph: 'ui.relationship_graph.v1',
  knowledge: 'ui.knowledge.v1',
  reportLibrary: 'ui.report_library.v1',
  sectorTree: 'ui.sector_tree.v1',
  fieldMembers: 'ui.field_members.v1',
  sectorGraph: 'ui.sector_graph.v1',
  rotation: 'ui.rs_rotation.v1',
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
  /**
   * 지난 완료 세션의 등락(bp) — 레이크 일봉의 마지막 두 완료 종가(서버 `day_change.rule`, FIX-1021 B6 (a)). 두 종가가 없으면 null.
   * 장 중 오늘 등락은 `ui.atlas_intraday.v1` stocks[].change_bp(같은 종목) — 이 값과 섞지 않는다.
   */
  close_change_bp: number | null;
  /** `close_change_bp` 의 마지막 종가 날짜(YYYY-MM-DD). */
  close_date: string | null;
}

/** 시장 지도 `day_change` — 종목 등락의 기준 · 단위 · 서버 규칙 문장 · 장중 값을 내는 모델. */
export interface DayChangeBasis {
  basis: string;
  unit: string;
  rule: string;
  live: string;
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
  counts: { nodes: number; sectors: number; sector_assigned: number; mcap_known: number; close_change_known: number };
  mcap_unit: string;
  day_change: DayChangeBasis;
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

const COLUMNS = ['code', 'name', 'board', 'sector', 'industry', 'fund', 'mcap', 'x', 'y', 'r', 'bot', 'close_change_bp', 'close_date'] as const;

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
      close_change_bp: r[11] === null ? null : int(r[11], `${q}[11]`),
      close_date: dateOrNull(r[12], `${q}[12]`),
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
      close_change_known: count(has(counts, 'close_change_known', `${p}.counts`), `${p}.counts.close_change_known`),
    },
    mcap_unit: str(has(o, 'mcap_unit', p), `${p}.mcap_unit`),
    day_change: (() => {
      const dp = `${p}.day_change`;
      const d = obj(has(o, 'day_change', p), dp);
      return {
        basis: str(has(d, 'basis', dp), `${dp}.basis`),
        unit: str(has(d, 'unit', dp), `${dp}.unit`),
        rule: str(has(d, 'rule', dp), `${dp}.rule`),
        live: str(has(d, 'live', dp), `${dp}.live`),
      };
    })(),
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

// ─────────────────────────────── §21.1 상대강도 · 계층 공통 ───────────────────────────────

/** 섹터·분야의 한 창(20·60세션) 상대강도 — 값은 서버 계산(%, 소수 셋째 자리), 없으면 null + 사유. */
export interface GroupRsRow {
  window: number;
  return_pct: number | null;
  /** 분야만(섹터 행은 null). */
  vs_sector_pct: number | null;
  vs_market_pct: number | null;
  members_used: number;
  blank_reason: string | null;
}

/** 종목 짧은 상대강도(선두·동료). */
export interface PeerRsRow {
  window: number;
  return_pct: number | null;
  vs_field_pct: number | null;
  blank_reason: string | null;
}

/** 분야 구성 표의 종목 상대강도(분야 안 자리 포함). */
export interface MemberRsRow extends PeerRsRow {
  vs_sector_pct: number | null;
  vs_market_pct: number | null;
  rank_in_field: { rank: number; of: number } | null;
}

export interface TreePeer {
  code: string;
  name: string;
  mcap: number | null;
  /** 종목 중심 응답에서만 — 그 종목이 중심인가. */
  is_center: boolean | null;
  rs: PeerRsRow[];
}

export interface SectorRef {
  id: string;
  name: string;
}

function parseGroupRsRow(v: unknown, p: string): GroupRsRow {
  const o = obj(v, p);
  return {
    window: count(has(o, 'window', p), `${p}.window`),
    return_pct: numOrNull(has(o, 'return_pct', p), `${p}.return_pct`),
    vs_sector_pct: numOrNull(opt(o, 'vs_sector_pct'), `${p}.vs_sector_pct`),
    vs_market_pct: numOrNull(has(o, 'vs_market_pct', p), `${p}.vs_market_pct`),
    members_used: count(has(o, 'members_used', p), `${p}.members_used`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parsePeerRsRow(v: unknown, p: string): PeerRsRow {
  const o = obj(v, p);
  return {
    window: count(has(o, 'window', p), `${p}.window`),
    return_pct: numOrNull(has(o, 'return_pct', p), `${p}.return_pct`),
    vs_field_pct: numOrNull(has(o, 'vs_field_pct', p), `${p}.vs_field_pct`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseRank(v: unknown, p: string): { rank: number; of: number } | null {
  if (v === null) return null;
  const o = obj(v, p);
  return { rank: count(has(o, 'rank', p), `${p}.rank`), of: count(has(o, 'of', p), `${p}.of`) };
}

function parseMemberRsRow(v: unknown, p: string): MemberRsRow {
  const o = obj(v, p);
  return {
    ...parsePeerRsRow(v, p),
    vs_sector_pct: numOrNull(has(o, 'vs_sector_pct', p), `${p}.vs_sector_pct`),
    vs_market_pct: numOrNull(has(o, 'vs_market_pct', p), `${p}.vs_market_pct`),
    rank_in_field: parseRank(has(o, 'rank_in_field', p), `${p}.rank_in_field`),
  };
}

function parseTreePeer(v: unknown, p: string): TreePeer {
  const o = obj(v, p);
  return {
    code: str(has(o, 'code', p), `${p}.code`),
    name: str(has(o, 'name', p), `${p}.name`),
    mcap: numOrNull(has(o, 'mcap', p), `${p}.mcap`),
    is_center: boolOrNull(opt(o, 'is_center'), `${p}.is_center`),
    rs: list(has(o, 'rs', p), `${p}.rs`, parsePeerRsRow),
  };
}

function parseSectorRef(v: unknown, p: string): SectorRef | null {
  if (v === null) return null;
  const o = obj(v, p);
  return { id: str(has(o, 'id', p), `${p}.id`), name: str(has(o, 'name', p), `${p}.name`) };
}

/** 관계선 종류(§21.1) — 종류마다 층·출처와 시장별 상태. 원천은 있는데 행이 없으면 `NOT_READY`(사유 = 원천 id), 생산자 자체가 없을 때만 `NO_PRODUCER`(채우지 않는다). */
export const EDGE_STATUSES = ['OK', 'EMPTY', 'NOT_READY', 'UNSUPPORTED', 'NO_PRODUCER'] as const;
export type EdgeStatus = (typeof EDGE_STATUSES)[number];

export interface EdgeKind {
  kind: string;
  level: 'SECTOR' | 'FIELD' | 'INSTRUMENT';
  label: string;
  source: string;
  basis: string;
  markets: { market: AtlasMarket; status: EdgeStatus; blank_reason: string | null }[];
}

function parseEdgeKind(v: unknown, p: string): EdgeKind {
  const o = obj(v, p);
  return {
    kind: str(has(o, 'kind', p), `${p}.kind`),
    level: oneOf(has(o, 'level', p), `${p}.level`, ['SECTOR', 'FIELD', 'INSTRUMENT'] as const),
    label: str(has(o, 'label', p), `${p}.label`),
    source: str(has(o, 'source', p), `${p}.source`),
    basis: str(has(o, 'basis', p), `${p}.basis`),
    markets: list(has(o, 'markets', p), `${p}.markets`, (m, q) => {
      const x = obj(m, q);
      return {
        market: oneOf(has(x, 'market', q), `${q}.market`, ATLAS_MARKETS),
        status: oneOf(has(x, 'status', q), `${q}.status`, EDGE_STATUSES),
        blank_reason: strOrNull(has(x, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
  };
}

// ─────────────────────────────── ui.sector_tree.v1 ───────────────────────────────

export interface TaxonomyInfo {
  schema: string;
  version: string | null;
  review: {
    state: 'PROPOSED' | 'REVIEWED';
    proposed_by: string | null;
    proposed_at: string | null;
    reviewed_by: string | null;
    reviewed_at: string | null;
    note: string | null;
  } | null;
  rule: string | null;
  path: string;
  status: 'OK' | 'MISSING' | 'UNREADABLE';
  blank_reason: string | null;
}

export interface SectorRsMapRow {
  sector: string;
  name: string | null;
  cap_weighted_return_pct: number | null;
  market_return_pct: number | null;
  rs_pct: number | null;
  rank: number;
  n_sectors: number;
  member_count: number;
  is_leading: boolean;
  is_lagging: boolean;
}

export interface TreeMarket {
  market: AtlasMarket;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  mcap_unit: string;
  counts: { instruments: number; in_fields: number; unassigned: number; unmapped_fields: number; with_bars: number };
  benchmark: { instrument_id: string | null; name: string | null; status: string; blank_reason: string | null };
  as_of: string | null;
  weight_basis: { source: string; as_of: string | null; note: string | null };
  windows: { window: number; base_date: string | null; market_return_pct: number | null; blank_reason: string | null }[];
  sector_rs_map: {
    capability: string;
    axis: string;
    horizon_sessions: number;
    as_of: string | null;
    base_date: string | null;
    members: number;
    rows: SectorRsMapRow[];
    runtime_binding: string;
    runtime_binding_reason: string | null;
    blank_reason: string | null;
  };
}

export interface TreeSector {
  id: string;
  name: string;
  us_sector: string;
  markets: { market: AtlasMarket; fields: number; count: number; mcap_sum: number | null; rs: GroupRsRow[] }[];
}

export interface TreeField {
  id: string;
  market: AtlasMarket;
  name: string;
  name_status: 'OK' | 'UNRESOLVED';
  /** 선언 섹터 id(없으면 null + 사유). */
  sector: string | null;
  sector_blank_reason: string | null;
  /** 분야 원천 — 국장 KIS 코드 · 미장 섹터 원천(러너 원천: 'NASDAQ' 스크리너, T4.12 전환 뒤 'SEC_SIC'). */
  source: { kind: 'KIS' | 'NASDAQ' | 'SEC_SIC'; codes: string[] | null; us_sector: string | null; industry: string | null };
  count: number;
  mcap_known: number;
  mcap_sum: number | null;
  with_bars: number;
  rs: GroupRsRow[];
  leaders: TreePeer[];
}

export interface FieldEdge {
  kind: string;
  a: string;
  b: string;
  basis: string;
  review_state: string | null;
}

/** 러너 섹터 단면의 순위 섹터 한 줄 — 러너 등급(§3-3)이 읽는 값 그대로(서버 숫자). */
export interface RunnerSectorRow {
  sector: string;
  rank: number;
  n_sectors: number;
  rs_pct: number;
  pctile: number | null;
  is_leading: boolean;
  is_lagging: boolean;
  member_count: number;
  cap_weighted_return_pct: number;
  market_return_pct: number;
}

/**
 * 러너 섹터 단면(runtime.sqlite 세대 17) — 한 시장, 러너가 게시한 그대로. 기준 세션·계산 시각이 그 값의 시점이고,
 * 없으면 NOT_READY 와 이유. 옛 응답(used·text 만)은 null — 러너 값으로 읽지 않는다.
 */
export interface RsRunner {
  used: boolean;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  text: string;
  market: string | null;
  section: 'BUILT' | 'NO_MAP' | null;
  /** 기준 세션을 정한 방법 — 벤치마크 최신 일봉 · 등급이 마지막으로 쥔 단면. */
  basis: 'BENCHMARK_SESSION' | 'GRADE_LAST_HELD' | null;
  why: string | null;
  as_of: string | null;
  computed_at: string | null;
  published_at: string | null;
  horizon_sessions: number | null;
  universe: number | null;
  with_bar: number | null;
  members: number | null;
  left_out: number | null;
  sectors: RunnerSectorRow[];
}

/** 종목의 러너 섹터 읽기 — 순위(등급이 읽는 그대로) 또는 순위 없음과 이유. */
export type RunnerReading =
  | { state: 'RATED'; rank: number; n_sectors: number; rs_pct: number; pctile: number | null; is_leading: boolean; is_lagging: boolean; member_count: number }
  | { state: 'UNRANKED'; why: string };

/** 종목 한 줄 — 러너가 본 섹터와 그 읽기, 단면의 기준 시점. 옛 응답은 null. */
export interface RsRunnerMember {
  used: boolean;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  text: string;
  sector: string | null;
  reading: RunnerReading | null;
  as_of: string | null;
  computed_at: string | null;
  published_at: string | null;
}

const RUNNER_STATUSES = ['READY', 'NOT_READY'] as const;

function parseRunnerSectorRow(v: unknown, p: string): RunnerSectorRow {
  const o = obj(v, p);
  return {
    sector: str(has(o, 'sector', p), `${p}.sector`),
    rank: num(has(o, 'rank', p), `${p}.rank`),
    n_sectors: num(has(o, 'n_sectors', p), `${p}.n_sectors`),
    rs_pct: num(has(o, 'rs_pct', p), `${p}.rs_pct`),
    pctile: numOrNull(has(o, 'pctile', p), `${p}.pctile`),
    is_leading: has(o, 'is_leading', p) === true,
    is_lagging: has(o, 'is_lagging', p) === true,
    member_count: num(has(o, 'member_count', p), `${p}.member_count`),
    cap_weighted_return_pct: num(has(o, 'cap_weighted_return_pct', p), `${p}.cap_weighted_return_pct`),
    market_return_pct: num(has(o, 'market_return_pct', p), `${p}.market_return_pct`),
  };
}

/** 문서의 선택 문자열(없으면 null — `opt` 는 없는 키를 null 로 준다). */
function optStr(o: Obj, key: string, p: string): string | null {
  return strOrNull(opt(o, key), `${p}.${key}`);
}

export function parseRsRunner(value: unknown, path: string): RsRunner | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  // 옛 응답(used·text 만) — 러너 값이 아니다.
  if (opt(o, 'status') === null) return null;
  const section = has(o, 'section', path);
  const basis = has(o, 'basis', path);
  return {
    used: has(o, 'used', path) === true,
    status: oneOf(has(o, 'status', path), `${path}.status`, RUNNER_STATUSES),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    text: str(has(o, 'text', path), `${path}.text`),
    market: strOrNull(has(o, 'market', path), `${path}.market`),
    section: section === null ? null : oneOf(section, `${path}.section`, ['BUILT', 'NO_MAP'] as const),
    basis: basis === null ? null : oneOf(basis, `${path}.basis`, ['BENCHMARK_SESSION', 'GRADE_LAST_HELD'] as const),
    why: strOrNull(has(o, 'why', path), `${path}.why`),
    as_of: strOrNull(has(o, 'as_of', path), `${path}.as_of`),
    computed_at: strOrNull(has(o, 'computed_at', path), `${path}.computed_at`),
    published_at: strOrNull(has(o, 'published_at', path), `${path}.published_at`),
    horizon_sessions: numOrNull(has(o, 'horizon_sessions', path), `${path}.horizon_sessions`),
    universe: numOrNull(has(o, 'universe', path), `${path}.universe`),
    with_bar: numOrNull(has(o, 'with_bar', path), `${path}.with_bar`),
    members: numOrNull(has(o, 'members', path), `${path}.members`),
    left_out: numOrNull(has(o, 'left_out', path), `${path}.left_out`),
    sectors: list(has(o, 'sectors', path), `${path}.sectors`, parseRunnerSectorRow),
  };
}

function parseRunnerReading(v: unknown, p: string): RunnerReading | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, p);
  const state = oneOf(has(o, 'state', p), `${p}.state`, ['RATED', 'UNRANKED'] as const);
  if (state === 'UNRANKED') return { state, why: str(has(o, 'why', p), `${p}.why`) };
  return {
    state,
    rank: num(has(o, 'rank', p), `${p}.rank`),
    n_sectors: num(has(o, 'n_sectors', p), `${p}.n_sectors`),
    rs_pct: num(has(o, 'rs_pct', p), `${p}.rs_pct`),
    pctile: numOrNull(has(o, 'pctile', p), `${p}.pctile`),
    is_leading: has(o, 'is_leading', p) === true,
    is_lagging: has(o, 'is_lagging', p) === true,
    member_count: num(has(o, 'member_count', p), `${p}.member_count`),
  };
}

export function parseRsRunnerMember(value: unknown, path: string): RsRunnerMember | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, path);
  // 옛 응답(used·text 만) — 러너 값이 아니다.
  if (opt(o, 'status') === null) return null;
  return {
    used: has(o, 'used', path) === true,
    status: oneOf(has(o, 'status', path), `${path}.status`, RUNNER_STATUSES),
    blank_reason: strOrNull(has(o, 'blank_reason', path), `${path}.blank_reason`),
    text: str(has(o, 'text', path), `${path}.text`),
    sector: strOrNull(has(o, 'sector', path), `${path}.sector`),
    reading: parseRunnerReading(has(o, 'reading', path), `${path}.reading`),
    as_of: strOrNull(has(o, 'as_of', path), `${path}.as_of`),
    computed_at: strOrNull(has(o, 'computed_at', path), `${path}.computed_at`),
    published_at: strOrNull(has(o, 'published_at', path), `${path}.published_at`),
  };
}

function parseRunnerByMarket(v: unknown, p: string): { KR: RsRunner | null; US: RsRunner | null } | null {
  if (v === null || v === undefined) return null;
  const o = obj(v, p);
  return { KR: parseRsRunner(opt(o, 'KR'), `${p}.KR`), US: parseRsRunner(opt(o, 'US'), `${p}.US`) };
}

export interface SectorTreeData {
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  taxonomy: TaxonomyInfo;
  windows: number[];
  leaders_rule: string;
  /** 데스크 상대강도가 무엇인지(서버 문장 — 러너는 읽지 않음). 옛 응답은 null. */
  rs_desk: string | null;
  /** 러너 섹터 단면 — 시장마다. 옛 응답은 null. */
  rs_runner_by_market: { KR: RsRunner | null; US: RsRunner | null } | null;
  markets: TreeMarket[];
  sectors: TreeSector[];
  sectors_blank_reason: string | null;
  fields: TreeField[];
  field_edges: FieldEdge[];
  field_edges_blank_reason: string | null;
  edge_kinds: EdgeKind[];
  defects: { source: string; key: string; reason: string }[];
  gaps: Gap[];
}

export type SectorTreeEnvelope = Envelope<typeof ATLAS_SCHEMA.sectorTree, SectorTreeData>;

function parseTaxonomy(v: unknown, p: string): TaxonomyInfo {
  const o = obj(v, p);
  const review = has(o, 'review', p);
  return {
    schema: str(has(o, 'schema', p), `${p}.schema`),
    version: strOrNull(has(o, 'version', p), `${p}.version`),
    review:
      review === null
        ? null
        : (() => {
            const r = obj(review, `${p}.review`);
            const q = `${p}.review`;
            return {
              state: oneOf(has(r, 'state', q), `${q}.state`, ['PROPOSED', 'REVIEWED'] as const),
              proposed_by: strOrNull(has(r, 'proposed_by', q), `${q}.proposed_by`),
              proposed_at: strOrNull(has(r, 'proposed_at', q), `${q}.proposed_at`),
              reviewed_by: strOrNull(has(r, 'reviewed_by', q), `${q}.reviewed_by`),
              reviewed_at: strOrNull(has(r, 'reviewed_at', q), `${q}.reviewed_at`),
              note: strOrNull(has(r, 'note', q), `${q}.note`),
            };
          })(),
    rule: strOrNull(has(o, 'rule', p), `${p}.rule`),
    path: str(has(o, 'path', p), `${p}.path`),
    status: oneOf(has(o, 'status', p), `${p}.status`, ['OK', 'MISSING', 'UNREADABLE'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseTreeMarket(v: unknown, p: string): TreeMarket {
  const o = obj(v, p);
  const c = obj(has(o, 'counts', p), `${p}.counts`);
  const b = obj(has(o, 'benchmark', p), `${p}.benchmark`);
  const w = obj(has(o, 'weight_basis', p), `${p}.weight_basis`);
  const m = obj(has(o, 'sector_rs_map', p), `${p}.sector_rs_map`);
  const mp = `${p}.sector_rs_map`;
  const cnt = (k: string) => count(has(c, k, `${p}.counts`), `${p}.counts.${k}`);
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    mcap_unit: str(has(o, 'mcap_unit', p), `${p}.mcap_unit`),
    counts: { instruments: cnt('instruments'), in_fields: cnt('in_fields'), unassigned: cnt('unassigned'), unmapped_fields: cnt('unmapped_fields'), with_bars: cnt('with_bars') },
    benchmark: {
      instrument_id: strOrNull(has(b, 'instrument_id', `${p}.benchmark`), `${p}.benchmark.instrument_id`),
      name: strOrNull(has(b, 'name', `${p}.benchmark`), `${p}.benchmark.name`),
      status: str(has(b, 'status', `${p}.benchmark`), `${p}.benchmark.status`),
      blank_reason: strOrNull(has(b, 'blank_reason', `${p}.benchmark`), `${p}.benchmark.blank_reason`),
    },
    as_of: dateOrNull(has(o, 'as_of', p), `${p}.as_of`),
    weight_basis: {
      source: str(has(w, 'source', `${p}.weight_basis`), `${p}.weight_basis.source`),
      as_of: dateOrNull(has(w, 'as_of', `${p}.weight_basis`), `${p}.weight_basis.as_of`),
      note: strOrNull(opt(w, 'note'), `${p}.weight_basis.note`),
    },
    windows: list(has(o, 'windows', p), `${p}.windows`, (x, q) => {
      const r = obj(x, q);
      return {
        window: count(has(r, 'window', q), `${q}.window`),
        base_date: dateOrNull(has(r, 'base_date', q), `${q}.base_date`),
        market_return_pct: numOrNull(has(r, 'market_return_pct', q), `${q}.market_return_pct`),
        blank_reason: strOrNull(has(r, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
    sector_rs_map: {
      capability: str(has(m, 'capability', mp), `${mp}.capability`),
      axis: str(has(m, 'axis', mp), `${mp}.axis`),
      horizon_sessions: count(has(m, 'horizon_sessions', mp), `${mp}.horizon_sessions`),
      as_of: dateOrNull(has(m, 'as_of', mp), `${mp}.as_of`),
      base_date: dateOrNull(has(m, 'base_date', mp), `${mp}.base_date`),
      members: count(has(m, 'members', mp), `${mp}.members`),
      rows: list(has(m, 'rows', mp), `${mp}.rows`, (x, q) => {
        const r = obj(x, q);
        return {
          sector: str(has(r, 'sector', q), `${q}.sector`),
          name: strOrNull(has(r, 'name', q), `${q}.name`),
          cap_weighted_return_pct: numOrNull(has(r, 'cap_weighted_return_pct', q), `${q}.cap_weighted_return_pct`),
          market_return_pct: numOrNull(has(r, 'market_return_pct', q), `${q}.market_return_pct`),
          rs_pct: numOrNull(has(r, 'rs_pct', q), `${q}.rs_pct`),
          rank: count(has(r, 'rank', q), `${q}.rank`),
          n_sectors: count(has(r, 'n_sectors', q), `${q}.n_sectors`),
          member_count: count(has(r, 'member_count', q), `${q}.member_count`),
          is_leading: has(r, 'is_leading', q) === true,
          is_lagging: has(r, 'is_lagging', q) === true,
        };
      }),
      runtime_binding: str(has(m, 'runtime_binding', mp), `${mp}.runtime_binding`),
      runtime_binding_reason: strOrNull(opt(m, 'runtime_binding_reason'), `${mp}.runtime_binding_reason`),
      blank_reason: strOrNull(has(m, 'blank_reason', mp), `${mp}.blank_reason`),
    },
  };
}

function parseSectorTreeData(raw: unknown, p: string): SectorTreeData {
  const o = obj(raw, p);
  return {
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    taxonomy: parseTaxonomy(has(o, 'taxonomy', p), `${p}.taxonomy`),
    windows: list(has(o, 'windows', p), `${p}.windows`, (v, q) => count(v, q)),
    leaders_rule: str(has(o, 'leaders_rule', p), `${p}.leaders_rule`),
    rs_desk: optStr(o, 'rs_desk', p),
    rs_runner_by_market: parseRunnerByMarket(opt(o, 'rs_runner_by_market'), `${p}.rs_runner_by_market`),
    markets: list(has(o, 'markets', p), `${p}.markets`, parseTreeMarket),
    sectors: list(has(o, 'sectors', p), `${p}.sectors`, (v, q): TreeSector => {
      const s = obj(v, q);
      return {
        id: str(has(s, 'id', q), `${q}.id`),
        name: str(has(s, 'name', q), `${q}.name`),
        us_sector: str(has(s, 'us_sector', q), `${q}.us_sector`),
        markets: list(has(s, 'markets', q), `${q}.markets`, (x, r) => {
          const m = obj(x, r);
          return {
            market: oneOf(has(m, 'market', r), `${r}.market`, ATLAS_MARKETS),
            fields: count(has(m, 'fields', r), `${r}.fields`),
            count: count(has(m, 'count', r), `${r}.count`),
            mcap_sum: numOrNull(has(m, 'mcap_sum', r), `${r}.mcap_sum`),
            rs: list(has(m, 'rs', r), `${r}.rs`, parseGroupRsRow),
          };
        }),
      };
    }),
    sectors_blank_reason: strOrNull(opt(o, 'sectors_blank_reason'), `${p}.sectors_blank_reason`),
    fields: list(has(o, 'fields', p), `${p}.fields`, (v, q): TreeField => {
      const f = obj(v, q);
      const s = obj(has(f, 'source', q), `${q}.source`);
      const sp = `${q}.source`;
      const codes = has(s, 'codes', sp);
      return {
        id: str(has(f, 'id', q), `${q}.id`),
        market: oneOf(has(f, 'market', q), `${q}.market`, ATLAS_MARKETS),
        name: str(has(f, 'name', q), `${q}.name`),
        name_status: oneOf(has(f, 'name_status', q), `${q}.name_status`, ['OK', 'UNRESOLVED'] as const),
        sector: strOrNull(has(f, 'sector', q), `${q}.sector`),
        sector_blank_reason: strOrNull(has(f, 'sector_blank_reason', q), `${q}.sector_blank_reason`),
        source: {
          kind: oneOf(has(s, 'kind', sp), `${sp}.kind`, ['KIS', 'NASDAQ', 'SEC_SIC'] as const),
          codes: codes === null ? null : list(codes, `${sp}.codes`, str),
          us_sector: strOrNull(has(s, 'us_sector', sp), `${sp}.us_sector`),
          industry: strOrNull(has(s, 'industry', sp), `${sp}.industry`),
        },
        count: count(has(f, 'count', q), `${q}.count`),
        mcap_known: count(has(f, 'mcap_known', q), `${q}.mcap_known`),
        mcap_sum: numOrNull(has(f, 'mcap_sum', q), `${q}.mcap_sum`),
        with_bars: count(has(f, 'with_bars', q), `${q}.with_bars`),
        rs: list(has(f, 'rs', q), `${q}.rs`, parseGroupRsRow),
        leaders: list(has(f, 'leaders', q), `${q}.leaders`, parseTreePeer),
      };
    }),
    field_edges: list(has(o, 'field_edges', p), `${p}.field_edges`, (v, q) => {
      const e = obj(v, q);
      return {
        kind: str(has(e, 'kind', q), `${q}.kind`),
        a: str(has(e, 'a', q), `${q}.a`),
        b: str(has(e, 'b', q), `${q}.b`),
        basis: str(has(e, 'basis', q), `${q}.basis`),
        review_state: strOrNull(has(e, 'review_state', q), `${q}.review_state`),
      };
    }),
    field_edges_blank_reason: strOrNull(has(o, 'field_edges_blank_reason', p), `${p}.field_edges_blank_reason`),
    edge_kinds: list(has(o, 'edge_kinds', p), `${p}.edge_kinds`, parseEdgeKind),
    defects: list(has(o, 'defects', p), `${p}.defects`, (v, q) => {
      const d = obj(v, q);
      return { source: str(has(d, 'source', q), `${q}.source`), key: str(has(d, 'key', q), `${q}.key`), reason: str(has(d, 'reason', q), `${q}.reason`) };
    }),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, parseGap),
  };
}

export function parseSectorTree(raw: unknown): SectorTreeEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.sectorTree, parseSectorTreeData);
}

// ─────────────────────────────── ui.field_members.v1 ───────────────────────────────

export interface FieldMember {
  code: string;
  name: string;
  board: string;
  mcap: number | null;
  leader: boolean;
  rs: MemberRsRow[];
  lake: { status: string; last_date: string | null };
  bot: { bound: boolean | null; candidates: number; held: number | null };
}

export interface FieldMembersData {
  market: AtlasMarket;
  field: { id: string; name: string; sector: SectorRef | null; count: number };
  mcap_unit: string;
  leaders_rule: string;
  rs_desk: string | null;
  rs_runner: RsRunner | null;
  offset: number;
  limit: number;
  total: number;
  next_offset: number | null;
  members: FieldMember[];
}

export type FieldMembersEnvelope = Envelope<typeof ATLAS_SCHEMA.fieldMembers, FieldMembersData>;

function parseFieldMembersData(raw: unknown, p: string): FieldMembersData {
  const o = obj(raw, p);
  const f = obj(has(o, 'field', p), `${p}.field`);
  const fp = `${p}.field`;
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    field: {
      id: str(has(f, 'id', fp), `${fp}.id`),
      name: str(has(f, 'name', fp), `${fp}.name`),
      sector: parseSectorRef(has(f, 'sector', fp), `${fp}.sector`),
      count: count(has(f, 'count', fp), `${fp}.count`),
    },
    mcap_unit: str(has(o, 'mcap_unit', p), `${p}.mcap_unit`),
    leaders_rule: str(has(o, 'leaders_rule', p), `${p}.leaders_rule`),
    rs_desk: optStr(o, 'rs_desk', p),
    rs_runner: parseRsRunner(opt(o, 'rs_runner'), `${p}.rs_runner`),
    offset: count(has(o, 'offset', p), `${p}.offset`),
    limit: count(has(o, 'limit', p), `${p}.limit`),
    total: count(has(o, 'total', p), `${p}.total`),
    next_offset: intOrNull(has(o, 'next_offset', p), `${p}.next_offset`),
    members: list(has(o, 'members', p), `${p}.members`, (v, q): FieldMember => {
      const m = obj(v, q);
      const lake = obj(has(m, 'lake', q), `${q}.lake`);
      const bot = obj(has(m, 'bot', q), `${q}.bot`);
      return {
        code: str(has(m, 'code', q), `${q}.code`),
        name: str(has(m, 'name', q), `${q}.name`),
        board: str(has(m, 'board', q), `${q}.board`),
        mcap: numOrNull(has(m, 'mcap', q), `${q}.mcap`),
        leader: has(m, 'leader', q) === true,
        rs: list(has(m, 'rs', q), `${q}.rs`, parseMemberRsRow),
        lake: { status: str(has(lake, 'status', `${q}.lake`), `${q}.lake.status`), last_date: dateOrNull(has(lake, 'last_date', `${q}.lake`), `${q}.lake.last_date`) },
        bot: {
          bound: boolOrNull(has(bot, 'bound', `${q}.bot`), `${q}.bot.bound`),
          candidates: count(has(bot, 'candidates', `${q}.bot`), `${q}.bot.candidates`),
          held: intOrNull(has(bot, 'held', `${q}.bot`), `${q}.bot.held`),
        },
      };
    }),
  };
}

export function parseFieldMembers(raw: unknown): FieldMembersEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.fieldMembers, parseFieldMembersData);
}

/** 분야 구성 한 쪽 요청(요청 한 번 — 주제가 아니다). */
export interface FieldRequest {
  market: AtlasMarket;
  id: string;
  offset: number;
  limit: number;
}

export const FIELD_PATH = '/api/v1/atlas/field';

export function fieldPath(req: FieldRequest): string {
  const q = new URLSearchParams({ market: req.market, id: req.id, offset: String(req.offset), limit: String(req.limit) });
  return `${FIELD_PATH}?${q.toString()}`;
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
  /** 이 종목이 속한 테마(테마 ETF 보유) — 옛 서버는 빈 목록. */
  themes: FocusTheme[];
  gaps: Gap[];
  // ── §21.1 계층·상대강도(2026-09-27) ──
  path: {
    sector: SectorRef | null;
    sector_blank_reason: string | null;
    field: { id: string; name: string; market: AtlasMarket } | null;
    field_blank_reason: string | null;
  };
  memberships: { kind: 'FIELD' | 'SECTOR_ETF' | 'US_INDUSTRY'; id: string; name: string | null; sector: string | null; source: string; as_of: string | null }[];
  /** 소속들이 가리키는 선언 섹터 id(둘 이상이면 여러 섹터에 걸친 종목). */
  sectors_spanned: string[];
  rs: InstrumentRs | null;
  field_peers: {
    field_id: string | null;
    total: number;
    leaders: TreePeer[];
    below: TreePeer[];
    below_truncated: boolean;
    blank_reason: string | null;
  };
  counterparts: Counterpart[];
  edge_kinds: EdgeKind[];
  // ── §21.2 카드(2026-09-28) — 서버 값 그대로 ──
  standing: StandingWindow[];
  weights: { field_bp: number | null; sector_bp: number | null; basis: string; blank_reason: string | null } | null;
  position52: Position52 | null;
  verdicts: { source: string; date: string | null; metrics: MetricVerdict[]; blank_reason: string | null } | null;
  issuers: IssuerLink[];
  /** 이 종목에 닿는 공급·고객 선(지도 문서 `edges` 와 같은 모양, a = 파는 쪽). 2026-11-01 부터 지도 문서는 공급·고객 선을 싣지 않는다. */
  supply_edges: GraphEdge[];
  logo: boolean;
}

/** 섹터(이 시장 부분) 안 자리 — 창 수익률 큰 순(서버 규칙 §21.2), 표식 = 선도·후행(표시용 순서 표식). */
export interface StandingWindow {
  window: number;
  rank: number | null;
  of: number | null;
  percentile: number | null;
  mark: 'LEAD' | 'LAG' | null;
  vs_sector_pct: number | null;
  blank_reason: string | null;
}

export interface Position52 {
  pct: number | null;
  high_252: number | null;
  low_252: number | null;
  close: number | null;
  close_date: string | null;
  source: string;
  date: string | null;
  blank_reason: string | null;
}

/** 1단 분석 판정(`analysis_evaluations.v1` 섹터 비교) 한 지표 — 생산자 값 그대로. */
export interface MetricVerdict {
  metric: string;
  unit: string | null;
  value: number | null;
  status: string;
  group: string | null;
  sample: number | null;
  percentile: number | null;
  position: string | null;
  verdict: string | null;
  blank_reason: string | null;
}

export interface IssuerLink {
  market: AtlasMarket;
  code: string;
  name: string | null;
  basis: string;
  evidence_url: string | null;
  review_state: string | null;
}

export interface InstrumentRsWindow {
  window: number;
  base_date: string | null;
  return_pct: number | null;
  field_return_pct: number | null;
  sector_return_pct: number | null;
  market_return_pct: number | null;
  vs_field_pct: number | null;
  vs_sector_pct: number | null;
  vs_market_pct: number | null;
  field_vs_sector_pct: number | null;
  sector_vs_market_pct: number | null;
  rank_in_field: { rank: number; of: number } | null;
  blank_reason: string | null;
}

export interface InstrumentRs {
  as_of: string | null;
  benchmark: { instrument_id: string | null; name: string | null };
  weight_basis: { source: string; as_of: string | null; note: string | null };
  windows: InstrumentRsWindow[];
  /** 서버 문장 — 이 상대강도는 데스크 관측(러너는 읽지 않음). 옛 응답은 null. */
  desk: string | null;
  /** 러너 섹터 단면의 이 종목 줄(세대 17). 옛 응답은 null. */
  runner: RsRunnerMember | null;
  blank_reason: string | null;
}

export interface Counterpart {
  field: { id: string; market: AtlasMarket; name: string; sector: SectorRef | null };
  basis: string;
  review_state: string | null;
  count: number;
  rs: GroupRsRow[];
  leaders: TreePeer[];
}

function parseInstrumentRs(v: unknown, p: string): InstrumentRs | null {
  if (v === null) return null;
  const o = obj(v, p);
  const b = obj(has(o, 'benchmark', p), `${p}.benchmark`);
  const w = obj(has(o, 'weight_basis', p), `${p}.weight_basis`);
  return {
    as_of: dateOrNull(has(o, 'as_of', p), `${p}.as_of`),
    benchmark: {
      instrument_id: strOrNull(has(b, 'instrument_id', `${p}.benchmark`), `${p}.benchmark.instrument_id`),
      name: strOrNull(has(b, 'name', `${p}.benchmark`), `${p}.benchmark.name`),
    },
    weight_basis: {
      source: str(has(w, 'source', `${p}.weight_basis`), `${p}.weight_basis.source`),
      as_of: dateOrNull(has(w, 'as_of', `${p}.weight_basis`), `${p}.weight_basis.as_of`),
      note: strOrNull(opt(w, 'note'), `${p}.weight_basis.note`),
    },
    windows: list(has(o, 'windows', p), `${p}.windows`, (x, q) => {
      const r = obj(x, q);
      const n = (k: string) => numOrNull(has(r, k, q), `${q}.${k}`);
      return {
        window: count(has(r, 'window', q), `${q}.window`),
        base_date: dateOrNull(has(r, 'base_date', q), `${q}.base_date`),
        return_pct: n('return_pct'),
        field_return_pct: n('field_return_pct'),
        sector_return_pct: n('sector_return_pct'),
        market_return_pct: n('market_return_pct'),
        vs_field_pct: n('vs_field_pct'),
        vs_sector_pct: n('vs_sector_pct'),
        vs_market_pct: n('vs_market_pct'),
        field_vs_sector_pct: n('field_vs_sector_pct'),
        sector_vs_market_pct: n('sector_vs_market_pct'),
        rank_in_field: parseRank(has(r, 'rank_in_field', q), `${q}.rank_in_field`),
        blank_reason: strOrNull(has(r, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
    desk: optStr(o, 'desk', p),
    runner: parseRsRunnerMember(opt(o, 'runner'), `${p}.runner`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseCounterpart(v: unknown, p: string): Counterpart {
  const o = obj(v, p);
  const f = obj(has(o, 'field', p), `${p}.field`);
  const fp = `${p}.field`;
  return {
    field: {
      id: str(has(f, 'id', fp), `${fp}.id`),
      market: oneOf(has(f, 'market', fp), `${fp}.market`, ATLAS_MARKETS),
      name: str(has(f, 'name', fp), `${fp}.name`),
      sector: parseSectorRef(has(f, 'sector', fp), `${fp}.sector`),
    },
    basis: str(has(o, 'basis', p), `${p}.basis`),
    review_state: strOrNull(has(o, 'review_state', p), `${p}.review_state`),
    count: count(has(o, 'count', p), `${p}.count`),
    rs: list(has(o, 'rs', p), `${p}.rs`, parseGroupRsRow),
    leaders: list(has(o, 'leaders', p), `${p}.leaders`, parseTreePeer),
  };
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
    themes: parseFocusThemes(opt(o, 'themes'), `${p}.themes`),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, parseGap),
    ...parseRelationExtras(o, p),
  };
}

function httpsOrNull(v: unknown, p: string): string | null {
  const url = strOrNull(v, p);
  if (url !== null && !url.startsWith('https://')) fail(p, 'https 주소', url);
  return url;
}

function sub<T>(v: unknown, p: string, parse: (o: ReturnType<typeof obj>, p: string) => T): T | null {
  return v === null || v === undefined ? null : parse(obj(v, p), p);
}

/** §21.2 카드 필드 — 예전 응답(필드 없음)은 빈 값으로 받는다(카드가 사유를 적는다). */
function parseCardExtras(o: ReturnType<typeof obj>, p: string): Pick<RelationshipGraphData, 'standing' | 'weights' | 'position52' | 'verdicts' | 'issuers' | 'supply_edges' | 'logo'> {
  return {
    standing: list(opt(o, 'standing') ?? [], `${p}.standing`, (v, q): StandingWindow => {
      const s = obj(v, q);
      const mark = has(s, 'mark', q);
      return {
        window: count(has(s, 'window', q), `${q}.window`),
        rank: intOrNull(has(s, 'rank', q), `${q}.rank`),
        of: intOrNull(has(s, 'of', q), `${q}.of`),
        percentile: numOrNull(has(s, 'percentile', q), `${q}.percentile`),
        mark: mark === null ? null : oneOf(mark, `${q}.mark`, ['LEAD', 'LAG'] as const),
        vs_sector_pct: numOrNull(has(s, 'vs_sector_pct', q), `${q}.vs_sector_pct`),
        blank_reason: strOrNull(has(s, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
    weights: sub(opt(o, 'weights'), `${p}.weights`, (x, q) => ({
      field_bp: intOrNull(has(x, 'field_bp', q), `${q}.field_bp`),
      sector_bp: intOrNull(has(x, 'sector_bp', q), `${q}.sector_bp`),
      basis: str(has(x, 'basis', q), `${q}.basis`),
      blank_reason: strOrNull(has(x, 'blank_reason', q), `${q}.blank_reason`),
    })),
    position52: sub(opt(o, 'position52'), `${p}.position52`, (x, q) => ({
      pct: numOrNull(has(x, 'pct', q), `${q}.pct`),
      high_252: numOrNull(has(x, 'high_252', q), `${q}.high_252`),
      low_252: numOrNull(has(x, 'low_252', q), `${q}.low_252`),
      close: numOrNull(has(x, 'close', q), `${q}.close`),
      close_date: dateOrNull(has(x, 'close_date', q), `${q}.close_date`),
      source: str(has(x, 'source', q), `${q}.source`),
      date: dateOrNull(has(x, 'date', q), `${q}.date`),
      blank_reason: strOrNull(has(x, 'blank_reason', q), `${q}.blank_reason`),
    })),
    verdicts: sub(opt(o, 'verdicts'), `${p}.verdicts`, (x, q) => ({
      source: str(has(x, 'source', q), `${q}.source`),
      date: dateOrNull(has(x, 'date', q), `${q}.date`),
      metrics: list(has(x, 'metrics', q), `${q}.metrics`, (v, r): MetricVerdict => {
        const m = obj(v, r);
        return {
          metric: str(has(m, 'metric', r), `${r}.metric`),
          unit: strOrNull(has(m, 'unit', r), `${r}.unit`),
          value: numOrNull(has(m, 'value', r), `${r}.value`),
          status: str(has(m, 'status', r), `${r}.status`),
          group: strOrNull(has(m, 'group', r), `${r}.group`),
          sample: intOrNull(has(m, 'sample', r), `${r}.sample`),
          percentile: numOrNull(has(m, 'percentile', r), `${r}.percentile`),
          position: strOrNull(has(m, 'position', r), `${r}.position`),
          verdict: strOrNull(has(m, 'verdict', r), `${r}.verdict`),
          blank_reason: strOrNull(has(m, 'blank_reason', r), `${r}.blank_reason`),
        };
      }),
      blank_reason: strOrNull(has(x, 'blank_reason', q), `${q}.blank_reason`),
    })),
    issuers: list(opt(o, 'issuers') ?? [], `${p}.issuers`, (v, q): IssuerLink => {
      const x = obj(v, q);
      return {
        market: oneOf(has(x, 'market', q), `${q}.market`, ATLAS_MARKETS),
        code: str(has(x, 'code', q), `${q}.code`),
        name: strOrNull(has(x, 'name', q), `${q}.name`),
        basis: str(has(x, 'basis', q), `${q}.basis`),
        evidence_url: httpsOrNull(has(x, 'evidence_url', q), `${q}.evidence_url`),
        review_state: strOrNull(has(x, 'review_state', q), `${q}.review_state`),
      };
    }),
    supply_edges: list(has(o, 'supply_edges', p), `${p}.supply_edges`, parseGraphEdge),
    logo: opt(o, 'logo') === true,
  };
}

function parseRelationExtras(o: ReturnType<typeof obj>, p: string): Pick<RelationshipGraphData, 'path' | 'memberships' | 'sectors_spanned' | 'rs' | 'field_peers' | 'counterparts' | 'edge_kinds' | 'standing' | 'weights' | 'position52' | 'verdicts' | 'issuers' | 'supply_edges' | 'logo'> {
  const path = obj(has(o, 'path', p), `${p}.path`);
  const pp = `${p}.path`;
  const field = has(path, 'field', pp);
  const peers = obj(has(o, 'field_peers', p), `${p}.field_peers`);
  const fp = `${p}.field_peers`;
  return {
    path: {
      sector: parseSectorRef(has(path, 'sector', pp), `${pp}.sector`),
      sector_blank_reason: strOrNull(has(path, 'sector_blank_reason', pp), `${pp}.sector_blank_reason`),
      field:
        field === null
          ? null
          : (() => {
              const f = obj(field, `${pp}.field`);
              return {
                id: str(has(f, 'id', `${pp}.field`), `${pp}.field.id`),
                name: str(has(f, 'name', `${pp}.field`), `${pp}.field.name`),
                market: oneOf(has(f, 'market', `${pp}.field`), `${pp}.field.market`, ATLAS_MARKETS),
              };
            })(),
      field_blank_reason: strOrNull(has(path, 'field_blank_reason', pp), `${pp}.field_blank_reason`),
    },
    memberships: list(has(o, 'memberships', p), `${p}.memberships`, (v, q) => {
      const m = obj(v, q);
      return {
        kind: oneOf(has(m, 'kind', q), `${q}.kind`, ['FIELD', 'SECTOR_ETF', 'US_INDUSTRY'] as const),
        id: str(has(m, 'id', q), `${q}.id`),
        name: strOrNull(has(m, 'name', q), `${q}.name`),
        sector: strOrNull(has(m, 'sector', q), `${q}.sector`),
        source: str(has(m, 'source', q), `${q}.source`),
        as_of: dateOrNull(has(m, 'as_of', q), `${q}.as_of`),
      };
    }),
    sectors_spanned: list(has(o, 'sectors_spanned', p), `${p}.sectors_spanned`, str),
    rs: parseInstrumentRs(has(o, 'rs', p), `${p}.rs`),
    field_peers: {
      field_id: strOrNull(has(peers, 'field_id', fp), `${fp}.field_id`),
      total: count(has(peers, 'total', fp), `${fp}.total`),
      leaders: list(has(peers, 'leaders', fp), `${fp}.leaders`, parseTreePeer),
      below: list(has(peers, 'below', fp), `${fp}.below`, parseTreePeer),
      below_truncated: has(peers, 'below_truncated', fp) === true,
      blank_reason: strOrNull(has(peers, 'blank_reason', fp), `${fp}.blank_reason`),
    },
    counterparts: list(has(o, 'counterparts', p), `${p}.counterparts`, parseCounterpart),
    edge_kinds: list(has(o, 'edge_kinds', p), `${p}.edge_kinds`, parseEdgeKind),
    ...parseCardExtras(o, p),
  };
}

export function parseRelationshipGraph(raw: unknown): RelationshipGraphEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.relationshipGraph, parseRelationsData);
}

// ─────────────────────────────── ui.sector_graph.v1 (§21.2) ───────────────────────────────

/** 창 한 쌍(20세션, 60세션) — 서버가 창마다 `<열>_<창>` 으로 싣는 값 중 20·60 을 창 값으로 골라 담는다. */
export type Pair<T> = [T, T];

/** 5세션 창(§21.3 E) — 서버가 창 5 를 싣지 않으면(이전 서버) null. */
export interface GraphRowW5 {
  ret: number | null;
  vs_field: number | null;
  vs_sector: number | null;
  pct: number | null;
  /** 1 선도 · −1 후행 · 0. */
  mark: number;
  /** 값이 없는 사유(`reasons` 번호). */
  why: number | null;
}

export interface GraphRow {
  code: string;
  name: string;
  /** `fields` 번호. */
  field: number;
  /** 시총(국장 억원 · 미장 백만 달러 — `mcap_unit`), 없으면 null. */
  mcap: number | null;
  /** 분야 중심 기준 그림 좌표(×`scale`). */
  x: number;
  y: number;
  r: number;
  w_field_bp: number | null;
  w_sector_bp: number | null;
  /** 분야 안 비중 bp(§21.3 I — 모든 단계 같은 이름). 이전 서버는 `w_field_bp`. */
  share_of_parent_bp: number | null;
  ret: Pair<number | null>;
  vs_field: Pair<number | null>;
  vs_sector: Pair<number | null>;
  /** 섹터 안 백분위(정수, 100 = 가장 큼). */
  pct: Pair<number | null>;
  /** 1 선도 · −1 후행 · 0(없으면 null = 둘 다 0). */
  marks: Pair<number> | null;
  w52: number | null;
  /** 섹터 ETF 로 걸친 다른 선언 섹터 id. */
  spans: string[] | null;
  logo: boolean;
  /** 창마다 값이 없는 사유(`reasons` 번호). */
  why: Pair<number | null> | null;
  /** 5세션 창 값. */
  w5: GraphRowW5 | null;
}

export interface GraphGroupRs {
  window: number;
  return_pct: number | null;
  vs_sector_pct: number | null;
  vs_market_pct: number | null;
  rank: number | null;
  of: number | null;
  members_used: number;
  ranked_members: number | null;
  blank_reason: string | null;
}

export interface GraphSector {
  id: string;
  name: string;
  cluster: number | null;
  fields: number;
  count: number;
  mcap_sum: number | null;
  /** 시장 안 비중 bp(§21.3 I) · 없는 사유 · 비중을 낸 분야 수/분야 수. 이전 서버는 null. */
  share_of_parent_bp: number | null;
  share_blank_reason: string | null;
  share_coverage: ShareCoverage | null;
  rs: GraphGroupRs[];
}

/** 부모 안 비중의 분모 범위 — 시총을 아는 구성원 / 구성원. */
export interface ShareCoverage {
  known: number;
  count: number;
}

export interface GraphCluster {
  sector: string | null;
  name: string;
  r: number;
  fields: number[];
}

export interface GraphField {
  id: string;
  name: string;
  sector: string | null;
  sector_blank_reason: string | null;
  cluster: number;
  x: number;
  y: number;
  r: number;
  count: number;
  mcap_sum: number | null;
  /** 섹터(이 시장 부분) 안 비중 bp(§21.3 I) · 없는 사유 · 시총을 아는 구성 종목/구성 종목. 이전 서버는 null. */
  share_of_parent_bp: number | null;
  share_blank_reason: string | null;
  share_coverage: ShareCoverage | null;
  leaders: number;
  rs: GraphGroupRs[];
}

/** 종목 ↔ 종목 선 종류 — 공급·고객은 레이크 relations(미장 Sampoq, 제3자 언어모델 추출)의 투영(§21.1, 2026-10-08). */
export const GRAPH_EDGE_KINDS = ['SAME_ISSUER', 'LINKED', 'SUPPLY_CHAIN', 'CUSTOMER'] as const;

/** 종목 간 선 한 줄 — 지도 문서 `edges` 와 관계 응답 `supply_edges` 가 같은 모양. */
function parseGraphEdge(v: unknown, q: string): GraphEdge {
  const e = obj(v, q);
  const end = (x: unknown, r: string) => {
    const o = obj(x, r);
    return {
      market: oneOf(has(o, 'market', r), `${r}.market`, ATLAS_MARKETS),
      code: str(has(o, 'code', r), `${r}.code`),
      name: strOrNull(has(o, 'name', r), `${r}.name`),
    };
  };
  return {
    kind: oneOf(has(e, 'kind', q), `${q}.kind`, GRAPH_EDGE_KINDS),
    a: end(has(e, 'a', q), `${q}.a`),
    b: end(has(e, 'b', q), `${q}.b`),
    basis: strOrNull(has(e, 'basis', q), `${q}.basis`),
    evidence_url: httpsOrNull(has(e, 'evidence_url', q), `${q}.evidence_url`),
    review_state: strOrNull(has(e, 'review_state', q), `${q}.review_state`),
    disclosed_by: opt(e, 'disclosed_by') == null ? null : oneOf(opt(e, 'disclosed_by'), `${q}.disclosed_by`, ['a', 'b'] as const),
    provenance: strOrNull(opt(e, 'provenance'), `${q}.provenance`),
    quality: strOrNull(opt(e, 'quality'), `${q}.quality`),
    source_id: strOrNull(opt(e, 'source_id'), `${q}.source_id`),
    period: strOrNull(opt(e, 'period'), `${q}.period`),
    filing_id: strOrNull(opt(e, 'filing_id'), `${q}.filing_id`),
    available_at: strOrNull(opt(e, 'available_at'), `${q}.available_at`),
    available_date: strOrNull(opt(e, 'available_date'), `${q}.available_date`),
    weight_pct: strOrNull(opt(e, 'weight_pct'), `${q}.weight_pct`),
  };
}
export type GraphEdgeKind = (typeof GRAPH_EDGE_KINDS)[number];

export interface GraphEdge {
  kind: GraphEdgeKind;
  /** 공급·고객이면 a = 파는 쪽, b = 사는 쪽. */
  a: { market: AtlasMarket; code: string; name: string | null };
  b: { market: AtlasMarket; code: string; name: string | null };
  basis: string | null;
  evidence_url: string | null;
  review_state: string | null;
  /** 공급·고객만 — 밝힌 쪽(a·b). 옛 응답·다른 종류는 null. */
  disclosed_by: 'a' | 'b' | null;
  /** 공급·고객만 — `THIRD_PARTY_EXTRACTION`(제3자 추출) · `FILING_DISCLOSURE`(공시 원문 표). 표시 전용. */
  provenance: string | null;
  /** 원천 행 품질(`DEGRADED` 등). */
  quality: string | null;
  source_id: string | null;
  /** 주장의 기간(Sampoq = 10-K 제출일, 사업보고서 = 회계연도). */
  period: string | null;
  filing_id: string | null;
  available_at: string | null;
  /** 공개 시각이 없는 원천(DART)의 접수일 `YYYY-MM-DD`. 옛 응답은 null. */
  available_date: string | null;
  /** 공시가 밝힌 매출·매입 비중(%) 문자열 — 계산하지 않은 값. 옛 응답·밝히지 않음은 null. */
  weight_pct: string | null;
}

export interface SectorGraphData {
  market: AtlasMarket;
  status: 'READY' | 'NOT_READY';
  blank_reason: string | null;
  as_of: string | null;
  benchmark: { instrument_id: string | null; name: string | null; blank_reason: string | null } | null;
  windows: { window: number; base_date: string | null; market_return_pct: number | null; blank_reason: string | null }[];
  mcap_unit: string;
  scale: number;
  rules: Record<string, string>;
  rs_desk: string | null;
  rs_runner: RsRunner | null;
  analysis: { source: string; date: string | null; status: string; instruments: number; blank_reason: string | null };
  logos: { status: string; count: number; blank_reason: string | null; fallback: string };
  taxonomy_review: string | null;
  counts: { instruments: number; in_fields: number; unassigned: number; fields: number; clusters: number };
  sectors: GraphSector[];
  /** 섹터 비중의 분모 범위(시장 안) — 이전 서버는 null(그때 섹터·분야 비중은 계약 공백). */
  share_coverage: ShareCoverage | null;
  clusters: GraphCluster[];
  fields: GraphField[];
  rows: GraphRow[];
  /** 행의 창 순서(`marks`·`why` 배열 순서) — 이전 서버는 [20, 60]. */
  row_windows: number[];
  reasons: string[];
  field_edges: { kind: string; kr: string; us: string; basis: string; review_state: string | null }[];
  edges: GraphEdge[];
  edge_kinds: EdgeKind[];
  /** 테마 ETF 보유로 만든 테마 소속(DESK-1018 §5.4) — 옛 서버는 빈 목록. */
  themes: GraphTheme[];
  /** 선언 테마 ETF 마다 읽은 결과 — 옛 서버는 null. */
  theme_receipts: ThemeReceipts | null;
  gaps: Gap[];
}

/** 한 테마의 이 시장 구성(서버 `themes[]`) — members 는 비중 큰 순. */
export interface GraphTheme {
  id: string;
  ko: string;
  as_of: string | null;
  as_of_blank_reason: string | null;
  funds_read: number;
  funds_declared: number;
  members: { code: string; weight_bp: number; etfs: number }[];
}

export interface ThemeReceipts {
  counts: Record<string, number>;
  not_read: { theme: string; fund: string; status: string; detail: string | null }[];
  blank_reason: string | null;
}

/** 관계 포커스의 테마(서버 `themes[]`) — 그 종목이 속한 테마, 비중 큰 순. */
export interface FocusTheme {
  id: string;
  ko: string;
  weight_bp: number;
  etfs: number;
  funds_read: number;
  as_of: string | null;
  peers: { code: string; name: string; weight_bp: number; etfs: number }[];
  members_total: number;
}

function parseGraphThemes(v: unknown, p: string): GraphTheme[] {
  if (v === undefined || v === null) return [];
  return list(v, p, (t, q): GraphTheme => {
    const o = obj(t, q);
    const cols = list(has(o, 'member_columns', q), `${q}.member_columns`, (c, cq) => str(c, cq));
    if (cols.join(',') !== 'code,weight_bp,etfs') fail(`${q}.member_columns`, 'code,weight_bp,etfs', cols);
    return {
      id: str(has(o, 'id', q), `${q}.id`),
      ko: str(has(o, 'ko', q), `${q}.ko`),
      as_of: strOrNull(has(o, 'as_of', q), `${q}.as_of`),
      as_of_blank_reason: strOrNull(opt(o, 'as_of_blank_reason'), `${q}.as_of_blank_reason`),
      funds_read: num(has(o, 'funds_read', q), `${q}.funds_read`),
      funds_declared: num(has(o, 'funds_declared', q), `${q}.funds_declared`),
      members: list(has(o, 'members', q), `${q}.members`, (m, mq) => {
        const a = arr(m, mq);
        return { code: str(a[0], `${mq}[0]`), weight_bp: num(a[1], `${mq}[1]`), etfs: num(a[2], `${mq}[2]`) };
      }),
    };
  });
}

function parseThemeReceipts(v: unknown, p: string): ThemeReceipts | null {
  if (v === undefined || v === null) return null;
  const o = obj(v, p);
  const counts = obj(has(o, 'counts', p), `${p}.counts`);
  return {
    counts: Object.fromEntries(Object.entries(counts).map(([k, c]) => [k, num(c, `${p}.counts.${k}`)])),
    not_read: list(has(o, 'not_read', p), `${p}.not_read`, (r, q) => {
      const x = obj(r, q);
      return { theme: str(has(x, 'theme', q), `${q}.theme`), fund: str(has(x, 'fund', q), `${q}.fund`), status: str(has(x, 'status', q), `${q}.status`), detail: strOrNull(has(x, 'detail', q), `${q}.detail`) };
    }),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseFocusThemes(v: unknown, p: string): FocusTheme[] {
  if (v === undefined || v === null) return [];
  return list(v, p, (t, q): FocusTheme => {
    const o = obj(t, q);
    return {
      id: str(has(o, 'id', q), `${q}.id`),
      ko: str(has(o, 'ko', q), `${q}.ko`),
      weight_bp: num(has(o, 'weight_bp', q), `${q}.weight_bp`),
      etfs: num(has(o, 'etfs', q), `${q}.etfs`),
      funds_read: num(has(o, 'funds_read', q), `${q}.funds_read`),
      as_of: strOrNull(has(o, 'as_of', q), `${q}.as_of`),
      peers: list(has(o, 'peers', q), `${q}.peers`, (x, xq) => {
        const e = obj(x, xq);
        return { code: str(has(e, 'code', xq), `${xq}.code`), name: str(has(e, 'name', xq), `${xq}.name`), weight_bp: num(has(e, 'weight_bp', xq), `${xq}.weight_bp`), etfs: num(has(e, 'etfs', xq), `${xq}.etfs`) };
      }),
      members_total: num(has(o, 'members_total', q), `${q}.members_total`),
    };
  });
}

export type SectorGraphEnvelope = Envelope<typeof ATLAS_SCHEMA.sectorGraph, SectorGraphData>;

/** 지금 서버의 행 열(§21.3 E — 창 5·20·60 · I — 분야 안 비중). 가드는 위치가 아니라 이름으로 찾는다. */
export const GRAPH_COLUMNS = [
  'code', 'name', 'field', 'mcap', 'x', 'y', 'r', 'w_field_bp', 'w_sector_bp', 'share_of_parent_bp',
  'ret_5', 'ret_20', 'ret_60', 'vs_field_5', 'vs_field_20', 'vs_field_60',
  'vs_sector_5', 'vs_sector_20', 'vs_sector_60', 'pct_5', 'pct_20', 'pct_60', 'marks', 'w52', 'spans', 'logo', 'why',
] as const;

/** 창이 걸리지 않은 열 — 어느 서버든 있어야 한다. */
const GRAPH_BASE_COLUMNS = ['code', 'name', 'field', 'mcap', 'x', 'y', 'r', 'w_field_bp', 'w_sector_bp', 'marks', 'w52', 'spans', 'logo', 'why'] as const;
/** 창마다 한 칸인 열의 머리. */
const GRAPH_WINDOW_HEADS = ['ret', 'vs_field', 'vs_sector', 'pct'] as const;

function parseGraphGroupRs(v: unknown, p: string): GraphGroupRs {
  const o = obj(v, p);
  return {
    window: count(has(o, 'window', p), `${p}.window`),
    return_pct: numOrNull(has(o, 'return_pct', p), `${p}.return_pct`),
    vs_sector_pct: numOrNull(opt(o, 'vs_sector_pct'), `${p}.vs_sector_pct`),
    vs_market_pct: numOrNull(has(o, 'vs_market_pct', p), `${p}.vs_market_pct`),
    rank: intOrNull(has(o, 'rank', p), `${p}.rank`),
    of: intOrNull(has(o, 'of', p), `${p}.of`),
    members_used: count(has(o, 'members_used', p), `${p}.members_used`),
    ranked_members: intOrNull(opt(o, 'ranked_members'), `${p}.ranked_members`),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
  };
}

function parseCoverage(v: unknown, p: string): ShareCoverage | null {
  if (v === null) return null;
  const c = obj(v, p);
  const known = count(has(c, 'known', p), `${p}.known`);
  const total = count(has(c, 'count', p), `${p}.count`);
  if (known > total) fail(`${p}.known`, `≤ ${total}`, known);
  return { known, count: total };
}

/** 부모 안 비중 세 칸(§21.3 I) — 없으면(이전 서버) null. */
function parseShare(o: Parameters<typeof opt>[0], p: string): { share_of_parent_bp: number | null; share_blank_reason: string | null; share_coverage: ShareCoverage | null } {
  const bp = intOrNull(opt(o, 'share_of_parent_bp'), `${p}.share_of_parent_bp`);
  if (bp !== null && (bp < 0 || bp > 10_000)) fail(`${p}.share_of_parent_bp`, '0..10000', bp);
  return {
    share_of_parent_bp: bp,
    share_blank_reason: strOrNull(opt(o, 'share_blank_reason'), `${p}.share_blank_reason`),
    share_coverage: parseCoverage(opt(o, 'share_coverage'), `${p}.share_coverage`),
  };
}

/** 창 순서 배열(`row_windows` 길이) → 칸마다 해석. */
function perWindow<T>(v: unknown, p: string, n: number, parse: (x: unknown, q: string) => T): T[] {
  const a = arr(v, p);
  if (a.length !== n) fail(p, `${n}칸`, `${a.length}칸`);
  return a.map((x, i) => parse(x, `${p}[${i}]`));
}

function parseSectorGraphData(raw: unknown, p: string): SectorGraphData {
  const o = obj(raw, p);
  const columns = list(has(o, 'columns', p), `${p}.columns`, str);
  const rw = opt(o, 'row_windows');
  const rowWindows = rw === null || rw === undefined ? [20, 60] : list(rw, `${p}.row_windows`, count);
  if (!rowWindows.includes(20) || !rowWindows.includes(60) || new Set(rowWindows).size !== rowWindows.length) fail(`${p}.row_windows`, '20·60 을 포함한 서로 다른 창', rowWindows.join(','));
  const col = (name: string): number => {
    const i = columns.indexOf(name);
    if (i < 0 || columns.lastIndexOf(name) !== i) fail(`${p}.columns`, `${name} 한 칸`, columns.join(','));
    return i;
  };
  const C = Object.fromEntries(GRAPH_BASE_COLUMNS.map((c) => [c, col(c)])) as Record<(typeof GRAPH_BASE_COLUMNS)[number], number>;
  const W = Object.fromEntries(GRAPH_WINDOW_HEADS.map((h) => [h, rowWindows.map((w) => col(`${h}_${w}`))])) as Record<(typeof GRAPH_WINDOW_HEADS)[number], number[]>;
  const at20 = rowWindows.indexOf(20);
  const at60 = rowWindows.indexOf(60);
  const at5 = rowWindows.indexOf(5);
  const shareCol = columns.indexOf('share_of_parent_bp');
  const fields = list(has(o, 'fields', p), `${p}.fields`, (v, q): GraphField => {
    const f = obj(v, q);
    return {
      id: str(has(f, 'id', q), `${q}.id`),
      name: str(has(f, 'name', q), `${q}.name`),
      sector: strOrNull(has(f, 'sector', q), `${q}.sector`),
      sector_blank_reason: strOrNull(has(f, 'sector_blank_reason', q), `${q}.sector_blank_reason`),
      cluster: count(has(f, 'cluster', q), `${q}.cluster`),
      x: int(has(f, 'x', q), `${q}.x`),
      y: int(has(f, 'y', q), `${q}.y`),
      r: int(has(f, 'r', q), `${q}.r`),
      count: count(has(f, 'count', q), `${q}.count`),
      mcap_sum: numOrNull(has(f, 'mcap_sum', q), `${q}.mcap_sum`),
      ...parseShare(f, q),
      leaders: count(has(f, 'leaders', q), `${q}.leaders`),
      rs: list(has(f, 'rs', q), `${q}.rs`, parseGraphGroupRs),
    };
  });
  const reasons = list(has(o, 'reasons', p), `${p}.reasons`, str);
  const reasonIndex = (x: unknown, q: string): number | null => {
    if (x === null) return null;
    const n = int(x, q);
    if (n < 0 || n >= reasons.length) fail(q, `0..${reasons.length - 1} 번호`, x);
    return n;
  };
  const rows = arr(has(o, 'rows', p), `${p}.rows`).map((row, i): GraphRow => {
    const q = `${p}.rows[${i}]`;
    const r = arr(row, q);
    if (r.length !== columns.length) fail(q, `${columns.length}칸`, `${r.length}칸`);
    const field = int(r[C.field], `${q}[${C.field}]`);
    if (field < 0 || field >= fields.length) fail(`${q}[${C.field}]`, '분야 번호', r[C.field]);
    const n = (k: number) => numOrNull(r[k], `${q}[${k}]`);
    const win = (h: (typeof GRAPH_WINDOW_HEADS)[number], at: number) => n(W[h][at]);
    const marks =
      r[C.marks] === null
        ? null
        : perWindow(r[C.marks], `${q}[${C.marks}]`, rowWindows.length, (x, s) => {
            const m = int(x, s);
            if (m !== 1 && m !== 0 && m !== -1) fail(s, '1 · 0 · −1', x);
            return m;
          });
    const why = r[C.why] === null ? null : perWindow(r[C.why], `${q}[${C.why}]`, rowWindows.length, reasonIndex);
    const marks2060: Pair<number> | null = marks && (marks[at20] !== 0 || marks[at60] !== 0) ? [marks[at20], marks[at60]] : null;
    const why2060: Pair<number | null> | null = why && (why[at20] !== null || why[at60] !== null) ? [why[at20], why[at60]] : null;
    return {
      code: str(r[C.code], `${q}[${C.code}]`),
      name: str(r[C.name], `${q}[${C.name}]`),
      field,
      mcap: n(C.mcap),
      x: int(r[C.x], `${q}[${C.x}]`),
      y: int(r[C.y], `${q}[${C.y}]`),
      r: int(r[C.r], `${q}[${C.r}]`),
      w_field_bp: n(C.w_field_bp),
      w_sector_bp: n(C.w_sector_bp),
      share_of_parent_bp: shareCol < 0 ? n(C.w_field_bp) : n(shareCol),
      ret: [win('ret', at20), win('ret', at60)],
      vs_field: [win('vs_field', at20), win('vs_field', at60)],
      vs_sector: [win('vs_sector', at20), win('vs_sector', at60)],
      pct: [win('pct', at20), win('pct', at60)],
      marks: marks2060,
      w52: n(C.w52),
      spans: r[C.spans] === null ? null : list(r[C.spans], `${q}[${C.spans}]`, str),
      logo: r[C.logo] === 1,
      why: why2060,
      w5:
        at5 < 0
          ? null
          : {
              ret: win('ret', at5),
              vs_field: win('vs_field', at5),
              vs_sector: win('vs_sector', at5),
              pct: win('pct', at5),
              mark: marks ? marks[at5] : 0,
              why: why ? why[at5] : null,
            },
    };
  });
  const bench = has(o, 'benchmark', p);
  const an = obj(has(o, 'analysis', p), `${p}.analysis`);
  const lg = obj(has(o, 'logos', p), `${p}.logos`);
  const ct = obj(has(o, 'counts', p), `${p}.counts`);
  const rules = obj(has(o, 'rules', p), `${p}.rules`);
  return {
    market: oneOf(has(o, 'market', p), `${p}.market`, ATLAS_MARKETS),
    status: oneOf(has(o, 'status', p), `${p}.status`, ['READY', 'NOT_READY'] as const),
    blank_reason: strOrNull(has(o, 'blank_reason', p), `${p}.blank_reason`),
    as_of: dateOrNull(has(o, 'as_of', p), `${p}.as_of`),
    benchmark:
      bench === null
        ? null
        : (() => {
            const b = obj(bench, `${p}.benchmark`);
            const q = `${p}.benchmark`;
            return {
              instrument_id: strOrNull(has(b, 'instrument_id', q), `${q}.instrument_id`),
              name: strOrNull(has(b, 'name', q), `${q}.name`),
              blank_reason: strOrNull(has(b, 'blank_reason', q), `${q}.blank_reason`),
            };
          })(),
    windows: list(has(o, 'windows', p), `${p}.windows`, (x, q) => {
      const w = obj(x, q);
      return {
        window: count(has(w, 'window', q), `${q}.window`),
        base_date: dateOrNull(has(w, 'base_date', q), `${q}.base_date`),
        market_return_pct: numOrNull(has(w, 'market_return_pct', q), `${q}.market_return_pct`),
        blank_reason: strOrNull(has(w, 'blank_reason', q), `${q}.blank_reason`),
      };
    }),
    mcap_unit: str(has(o, 'mcap_unit', p), `${p}.mcap_unit`),
    scale: num(has(o, 'scale', p), `${p}.scale`),
    rules: Object.fromEntries(Object.entries(rules).map(([k, v]) => [k, str(v, `${p}.rules.${k}`)])),
    rs_desk: optStr(o, 'rs_desk', p),
    rs_runner: parseRsRunner(opt(o, 'rs_runner'), `${p}.rs_runner`),
    analysis: {
      source: str(has(an, 'source', `${p}.analysis`), `${p}.analysis.source`),
      date: dateOrNull(has(an, 'date', `${p}.analysis`), `${p}.analysis.date`),
      status: str(has(an, 'status', `${p}.analysis`), `${p}.analysis.status`),
      instruments: count(has(an, 'instruments', `${p}.analysis`), `${p}.analysis.instruments`),
      blank_reason: strOrNull(has(an, 'blank_reason', `${p}.analysis`), `${p}.analysis.blank_reason`),
    },
    logos: {
      status: str(has(lg, 'status', `${p}.logos`), `${p}.logos.status`),
      count: count(has(lg, 'count', `${p}.logos`), `${p}.logos.count`),
      blank_reason: strOrNull(has(lg, 'blank_reason', `${p}.logos`), `${p}.logos.blank_reason`),
      fallback: str(has(lg, 'fallback', `${p}.logos`), `${p}.logos.fallback`),
    },
    taxonomy_review: strOrNull(has(o, 'taxonomy_review', p), `${p}.taxonomy_review`),
    counts: {
      instruments: count(has(ct, 'instruments', `${p}.counts`), `${p}.counts.instruments`),
      in_fields: count(has(ct, 'in_fields', `${p}.counts`), `${p}.counts.in_fields`),
      unassigned: count(has(ct, 'unassigned', `${p}.counts`), `${p}.counts.unassigned`),
      fields: count(has(ct, 'fields', `${p}.counts`), `${p}.counts.fields`),
      clusters: count(has(ct, 'clusters', `${p}.counts`), `${p}.counts.clusters`),
    },
    sectors: list(has(o, 'sectors', p), `${p}.sectors`, (v, q): GraphSector => {
      const s = obj(v, q);
      return {
        id: str(has(s, 'id', q), `${q}.id`),
        name: str(has(s, 'name', q), `${q}.name`),
        cluster: intOrNull(has(s, 'cluster', q), `${q}.cluster`),
        fields: count(has(s, 'fields', q), `${q}.fields`),
        count: count(has(s, 'count', q), `${q}.count`),
        mcap_sum: numOrNull(has(s, 'mcap_sum', q), `${q}.mcap_sum`),
        ...parseShare(s, q),
        rs: list(has(s, 'rs', q), `${q}.rs`, parseGraphGroupRs),
      };
    }),
    clusters: list(has(o, 'clusters', p), `${p}.clusters`, (v, q): GraphCluster => {
      const c = obj(v, q);
      return {
        sector: strOrNull(has(c, 'sector', q), `${q}.sector`),
        name: str(has(c, 'name', q), `${q}.name`),
        r: int(has(c, 'r', q), `${q}.r`),
        fields: list(has(c, 'fields', q), `${q}.fields`, (x, s) => {
          const f = int(x, s);
          if (f < 0 || f >= fields.length) fail(s, '분야 번호', x);
          return f;
        }),
      };
    }),
    share_coverage: parseCoverage(opt(o, 'share_coverage'), `${p}.share_coverage`),
    fields,
    rows,
    row_windows: rowWindows,
    reasons,
    field_edges: list(has(o, 'field_edges', p), `${p}.field_edges`, (v, q) => {
      const e = obj(v, q);
      return {
        kind: str(has(e, 'kind', q), `${q}.kind`),
        kr: str(has(e, 'kr', q), `${q}.kr`),
        us: str(has(e, 'us', q), `${q}.us`),
        basis: str(has(e, 'basis', q), `${q}.basis`),
        review_state: strOrNull(has(e, 'review_state', q), `${q}.review_state`),
      };
    }),
    // 지도 문서는 같은 발행사 · 연계 자산 선만 싣는다(관계망 전체 그림). 공급·고객 선은 관계 응답 `supply_edges`(2026-11-01).
    edges: list(has(o, 'edges', p), `${p}.edges`, parseGraphEdge),
    edge_kinds: list(has(o, 'edge_kinds', p), `${p}.edge_kinds`, parseEdgeKind),
    themes: parseGraphThemes(opt(o, 'themes'), `${p}.themes`),
    theme_receipts: parseThemeReceipts(opt(o, 'theme_receipts'), `${p}.theme_receipts`),
    gaps: list(has(o, 'gaps', p), `${p}.gaps`, parseGap),
  };
}

export function parseSectorGraph(raw: unknown): SectorGraphEnvelope {
  return parseEnvelope(raw, ATLAS_SCHEMA.sectorGraph, parseSectorGraphData);
}

/** 로고 주소(서버가 저장한 이미지 — `logo` 가 참인 종목만 요청한다). */
export function logoPath(market: AtlasMarket, code: string): string {
  return `/api/v1/atlas/logo?${new URLSearchParams({ market, code }).toString()}`;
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

