/**
 * `ui.lists.v1` — DESK-1018 §3.7 C9: 관심(정민님 손, C10 원장) · 워치(봇 — 시나리오는 살아 있고 오늘 진입가 근처 아님) · 후보(봇 —
 * 오늘 장중 관찰) 세 목록을 한 번에. 생산자 = `stock-surface` `GET /api/v1/lists?market=KR|US`(요청 때 판독 — 러너
 * `runtime.sqlite` 등록부 `runner_candidate_lists.v1` · 이동 기록 `runner_candidate_list_event.v1` · 관심 원장).
 *
 * 규칙
 * - 목록 사이 이동은 화면이 판정하지 않는다 — 서버 이동(`moves`)의 사유 문장 그대로. 점수 · 등급 · 거리는 서버 값 그대로(화면이 만들지 않음).
 * - 값이 없으면 null + 그 칸의 서버 사유 문장. 같은 종목을 두 패키지가 보면 행이 둘(화면이 종목으로 묶는다).
 */
import { has, list, listCut, listFocus, num, numOrNull, obj, oneOf, oneOfOrNull, opt, parseEnvelope, str, strOrNull, type Envelope, type ListCut, type ListFocus, type Obj } from './guard';
import { requestJson, type RequestOptions, type Result } from './http';

export const LISTS_SCHEMA = 'ui.lists.v1';
/** 오늘 이동 한 쪽(`GET /api/v1/lists/moves`) — `ui.lists.v1` 은 이동을 싣지 않고 수와 `snapshot` 만 싣는다(2026-10-27, 200건에서 자르던 것). */
export const LISTS_MOVES_SCHEMA = 'ui.lists_moves.v1';

const MARKETS = ['KR', 'US'] as const;
export const LIST_KINDS = ['WATCH', 'CANDIDATE'] as const;
/** 관심 종목을 잡은 봇 쪽(서버 `on[]`). */
export const BOT_ON = ['WATCH', 'CANDIDATE', 'HELD'] as const;
/** 종목 등급(서버 `candidate_day.stock_grade` — 러너 진입 관문이 매긴 그 값, runtime 세대 32 · DESK-1101 P1-1). */
export const STOCK_GRADES = ['S', 'A', 'B', 'C', 'UNGRADED'] as const;
const LEDGER_STATUSES = ['OK', 'MISSING', 'UNREADABLE'] as const;

export interface LatestAlert {
  /** 알림 종류(용어집 `alertKind`). */
  kind: string;
  /** 알림 단계 코드(용어집 `alertTier`). */
  tier: string | null;
  at: string;
  /** 정민님이 끈 알림(C11 끄기 원장). */
  muted: boolean;
}

export interface Flag {
  code: string;
  text: string;
}

/** 현재가와 오늘 %(서버 — 직전 완료 종가 대비), 그 시각과 원천(서버 문장). */
export interface Quote {
  price: string;
  change_pct: number | null;
  /** 오늘 % 가 없는 까닭(서버 문장, G2-T3 L6) — 값이 있으면 null. */
  change_pct_blank_reason: string | null;
  as_of: string | null;
  /** 원천의 서버 문장(`KIS 종목 시세 스윕` · `러너 기준가`). */
  source: string;
}

/** 가장 새 공시 · 뉴스 한 줄. */
export interface NewsLine {
  at: string;
  title: string;
  kind: string;
}

/** 다음 일정(실적 · 배당락 · 예정 공시 — 캘린더의 것). */
export interface NextEvent {
  date: string;
  kind: string;
  title: string | null;
}

/** 세 목록 공통 칸(서버 값 — 없으면 null + `why[칸]`). */
interface Common {
  quote: Quote | null;
  latest_news: NewsLine | null;
  next_event: NextEvent | null;
  latest_alert: LatestAlert | null;
  /** 종목 표지 — 서버가 null + 사유로 보내면 null 그대로(`why.flags`, 표지 없는 정상 종목으로 바꾸지 않음 — G2-T3 M3). */
  flags: Flag[] | null;
}

export interface ListRow extends Common {
  candidate_id: string;
  instrument_id: string;
  /**
   * 시장 기호 — 배포 설정 종목 지도에 없으면 서버가 null + `why.symbol`(`runtime/lists.rs` `list_row`). 엄격히 문자열만 받던 때는
   * 그런 행 하나가 시장 전체 목록 응답을 '읽지 못함'으로 만들어 등급 · 상태가 다 비었다(10-20 미장).
   */
  symbol: string | null;
  name: string | null;
  strategy_id: string;
  list: (typeof LIST_KINDS)[number];
  entry_state: string;
  score_basis: string;
  first_filter: string;
  playbook: string | null;
  grade: string | null;
  /**
   * 종목 등급 — 러너 진입 관문이 매긴 그 값(서버 일일 후보 행 `stock_grade`). 세대 32 이전 행 · 카드 행 없음 · 이 칸을 싣지 않는
   * 이전 서버면 null(`why.stock_grade`).
   */
  stock_grade: (typeof STOCK_GRADES)[number] | null;
  c_ppm: number | null;
  p_ppm: number | null;
  s_ppm: number | null;
  coverage_s_ppm: number | null;
  story_context: string | null;
  arm_distance_atr_ppm: number | null;
  entry: string | null;
  /** 무효선 X(구조 바닥). */
  structure_floor: string | null;
  /** 하드 손절 H. */
  stop: string | null;
  entry_distance_bp: number | null;
  stop_distance_bp: number | null;
  expires_at: string | null;
  since: string | null;
  /** 그 러너 후보의 마지막 상태 걸음 시각(FIX-1021 B4 — 서버 `candidate_lists.rs` ListRow.last_step_at). 싣지 않는 이전 서버면 null. */
  last_step_at: string | null;
  /** 칸 → 서버 사유 문장(값이 없는 칸만, `<칸>_blank_reason`). */
  why: Readonly<Record<string, string>>;
}

export interface InterestRow extends Common {
  symbol: string;
  name: string | null;
  rank: number;
  note: string | null;
  added_at: string | null;
  /** 이 종목이 봇의 어느 목록에 있는가 — 서버가 null + 사유로 보내면 null 그대로(`why.on`, '봇 목록 밖'으로 바꾸지 않음). */
  on: (typeof BOT_ON)[number][] | null;
  why: Readonly<Record<string, string>>;
}

export interface ListMove {
  at: string;
  candidate_id: string;
  instrument_id: string;
  /** 시장 기호 — 종목 지도에서 빠진 옛 종목이면 서버가 null + 사유(목록 행과 같은 규칙). */
  symbol: string | null;
  name: string | null;
  from_list: string;
  to_list: string;
  /** 서버 이동 사유 문장. */
  reason: string;
}

export interface ListsData {
  market: (typeof MARKETS)[number];
  as_of: string | null;
  /** `items` = null 이면 그 까닭(`items_blank_reason`) — "없음"이 아니다. */
  interest: { ledger: { status: (typeof LEDGER_STATUSES)[number]; blank_reason: string | null }; items: InterestRow[] | null; items_blank_reason: string | null };
  watch: ListBlock;
  candidate: ListBlock;
  /** null = 이동 기록을 읽지 못함 · 쪽을 다 받지 못함(`moves_blank_reason`). `fetchLists` 가 쪽을 다 받아 이어 붙인 전부. */
  moves: ListMove[] | null;
  moves_blank_reason: string | null;
  /** 이동이 쪽으로 따로 올 때 그 수와 계산(`snapshot`) — 옛 서버(이동이 답 안)면 null. */
  moves_paged: { total: number; snapshot: string } | null;
  gaps: { field: string; reason: string }[];
  row_defects: { table: string; key: string; reason: string }[];
  why: Readonly<Record<string, string>>;
}

/** 봇 목록 하나 — `items` = null 이면 러너 등록부를 읽지 못함(옛 판 · 원천 없음)이고 `blank_reason` 이 그 까닭. */
export interface ListBlock {
  count: number | null;
  items: ListRow[] | null;
  blank_reason: string | null;
  /** 진입선 근접으로 거른 후보 목록 — 나머지는 사유별 개수(서버 `focus`, 감시 목록·옛 서버는 없음). */
  focus?: ListFocus;
  /** 응답 1MB 상한으로 잘렸으면 그 표시(`items_truncated` · `items_total_count`) — 화면은 "전체 n 중 m"을 보인다. */
  cut?: ListCut;
}

export type ListsEnvelope = Envelope<typeof LISTS_SCHEMA, ListsData>;

/** 객체의 `<칸>_blank_reason` 문장 모음(응답 입구에서 이미 문장). */
function reasons(o: Obj): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(o)) {
    if (k.endsWith('_blank_reason') && typeof v === 'string' && v !== '') out[k.slice(0, -'_blank_reason'.length)] = v;
  }
  return out;
}

function alert(value: unknown, p: string): LatestAlert | null {
  if (value === null || value === undefined) return null;
  const o = obj(value, p);
  return {
    kind: str(has(o, 'kind', p), `${p}.kind`),
    tier: strOrNull(opt(o, 'tier_code'), `${p}.tier_code`),
    at: str(has(o, 'at', p), `${p}.at`),
    muted: opt(o, 'muted') === true,
  };
}

function flags(value: unknown, p: string): Flag[] | null {
  if (value === null || value === undefined) return null;
  return list(value, p, (x, xp) => {
    const o = obj(x, xp);
    return { code: str(has(o, 'code', xp), `${xp}.code`), text: str(has(o, 'text', xp), `${xp}.text`) };
  });
}

/** 시세 칸 하나(`quote` — 목록 행 · 셋업 표 행 공통, 서버 `runtime/lists.rs` quotes). 없으면 null. */
export function parseQuote(q: unknown, qp: string): Quote | null {
  if (q === null || q === undefined) return null;
  const x = obj(q, qp);
  const src = has(x, 'source', qp);
  const source = typeof src === 'string' ? src : str(has(obj(src, `${qp}.source`), 'text', `${qp}.source`), `${qp}.source.text`);
  const pctWhy = opt(x, 'change_pct_blank_reason');
  const pctReason = pctWhy === null ? null : typeof pctWhy === 'string' ? pctWhy : strOrNull(opt(obj(pctWhy, `${qp}.change_pct_blank_reason`), 'text'), `${qp}.change_pct_blank_reason.text`);
  return { price: str(has(x, 'price', qp), `${qp}.price`), change_pct: numOrNull(opt(x, 'change_pct'), `${qp}.change_pct`), change_pct_blank_reason: pctReason, as_of: strOrNull(opt(x, 'as_of'), `${qp}.as_of`), source };
}

/** 세 목록 공통 칸. */
function common(o: Obj, p: string): Common {
  const n = opt(o, 'latest_news');
  const e = opt(o, 'next_event');
  return {
    quote: parseQuote(opt(o, 'quote'), `${p}.quote`),
    latest_news:
      n === null
        ? null
        : (() => {
            const x = obj(n, `${p}.latest_news`);
            const np = `${p}.latest_news`;
            return { at: str(has(x, 'at', np), `${np}.at`), title: str(has(x, 'title', np), `${np}.title`), kind: str(has(x, 'kind', np), `${np}.kind`) };
          })(),
    next_event:
      e === null
        ? null
        : (() => {
            const x = obj(e, `${p}.next_event`);
            const ep = `${p}.next_event`;
            return { date: str(has(x, 'date', ep), `${ep}.date`), kind: str(has(x, 'kind', ep), `${ep}.kind`), title: strOrNull(opt(x, 'title'), `${ep}.title`) };
          })(),
    latest_alert: alert(opt(o, 'latest_alert'), `${p}.latest_alert`),
    flags: flags(opt(o, 'flags'), `${p}.flags`),
  };
}

function row(value: unknown, p: string): ListRow {
  const o = obj(value, p);
  const sn = (k: string) => strOrNull(opt(o, k), `${p}.${k}`);
  const nn = (k: string) => numOrNull(opt(o, k), `${p}.${k}`);
  return {
    candidate_id: str(has(o, 'candidate_id', p), `${p}.candidate_id`),
    instrument_id: str(has(o, 'instrument_id', p), `${p}.instrument_id`),
    symbol: sn('symbol'),
    name: sn('name'),
    strategy_id: str(has(o, 'strategy_id', p), `${p}.strategy_id`),
    list: oneOf(has(o, 'list', p), `${p}.list`, LIST_KINDS),
    entry_state: str(has(o, 'entry_state', p), `${p}.entry_state`),
    score_basis: str(has(o, 'score_basis', p), `${p}.score_basis`),
    first_filter: str(has(o, 'first_filter', p), `${p}.first_filter`),
    playbook: sn('playbook'),
    grade: sn('grade'),
    stock_grade: oneOfOrNull(opt(o, 'stock_grade'), `${p}.stock_grade`, STOCK_GRADES),
    c_ppm: nn('c_ppm'),
    p_ppm: nn('p_ppm'),
    s_ppm: nn('s_ppm'),
    coverage_s_ppm: nn('coverage_s_ppm'),
    story_context: sn('story_context'),
    arm_distance_atr_ppm: nn('arm_distance_atr_ppm'),
    entry: sn('entry'),
    structure_floor: sn('structure_floor'),
    stop: sn('stop'),
    entry_distance_bp: nn('entry_distance_bp'),
    stop_distance_bp: nn('stop_distance_bp'),
    expires_at: sn('expires_at'),
    since: sn('since'),
    last_step_at: sn('last_step_at'),
    ...common(o, p),
    why: reasons(o),
  };
}

function interestRow(value: unknown, p: string): InterestRow {
  const o = obj(value, p);
  return {
    symbol: str(has(o, 'symbol', p), `${p}.symbol`),
    name: strOrNull(opt(o, 'name'), `${p}.name`),
    rank: num(has(o, 'rank', p), `${p}.rank`),
    note: strOrNull(opt(o, 'note'), `${p}.note`),
    added_at: strOrNull(opt(o, 'added_at'), `${p}.added_at`),
    on: opt(o, 'on') === null ? null : list(opt(o, 'on'), `${p}.on`, (x, xp) => oneOf(x, xp, BOT_ON)),
    ...common(o, p),
    why: reasons(o),
  };
}

function block(o: Obj, key: 'watch' | 'candidate', path: string): ListBlock {
  const b = obj(has(o, key, path), `${path}.${key}`);
  const bp = `${path}.${key}`;
  const items = has(b, 'items', bp);
  const rows = items === null ? null : list(items, `${bp}.items`, row);
  const cuts: ListCut[] = [];
  listCut(b, 'items', bp, rows?.length ?? 0, cuts);
  return {
    count: numOrNull(opt(b, 'count'), `${bp}.count`),
    items: rows,
    blank_reason: strOrNull(opt(b, 'blank_reason'), `${bp}.blank_reason`) ?? strOrNull(opt(b, 'items_blank_reason'), `${bp}.items_blank_reason`),
    focus: listFocus(opt(b, 'focus'), `${bp}.focus`) ?? undefined,
    cut: cuts[0],
  };
}

function move(m: unknown, mp: string): ListMove {
  const x = obj(m, mp);
  const r = has(x, 'reason', mp);
  // 사유는 `{code, text, args}` — 문장만 쓴다(코드는 화면에 쓰지 않음).
  const reason = typeof r === 'string' ? r : str(has(obj(r, `${mp}.reason`), 'text', `${mp}.reason`), `${mp}.reason.text`);
  return {
    at: str(has(x, 'at', mp), `${mp}.at`),
    candidate_id: str(has(x, 'candidate_id', mp), `${mp}.candidate_id`),
    instrument_id: str(has(x, 'instrument_id', mp), `${mp}.instrument_id`),
    symbol: strOrNull(opt(x, 'symbol'), `${mp}.symbol`),
    name: strOrNull(opt(x, 'name'), `${mp}.name`),
    from_list: str(has(x, 'from_list', mp), `${mp}.from_list`),
    to_list: str(has(x, 'to_list', mp), `${mp}.to_list`),
    reason,
  };
}

export function parseLists(raw: unknown): ListsEnvelope {
  return parseEnvelope(raw, LISTS_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const interest = obj(has(o, 'interest', path), `${path}.interest`);
    const ip = `${path}.interest`;
    const ledger = obj(has(interest, 'ledger', ip), `${ip}.ledger`);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      as_of: strOrNull(opt(o, 'as_of'), `${path}.as_of`),
      interest: {
        ledger: {
          status: oneOf(has(ledger, 'status', `${ip}.ledger`), `${ip}.ledger.status`, LEDGER_STATUSES),
          blank_reason: strOrNull(opt(ledger, 'blank_reason'), `${ip}.ledger.blank_reason`),
        },
        items: has(interest, 'items', ip) === null ? null : list(has(interest, 'items', ip), `${ip}.items`, interestRow),
        items_blank_reason: strOrNull(opt(interest, 'items_blank_reason'), `${ip}.items_blank_reason`),
      },
      watch: block(o, 'watch', path),
      candidate: block(o, 'candidate', path),
      moves: has(o, 'moves', path) === null ? null : list(has(o, 'moves', path), `${path}.moves`, move),
      moves_blank_reason: strOrNull(opt(o, 'moves_blank_reason'), `${path}.moves_blank_reason`),
      moves_paged: (() => {
        const v = opt(o, 'moves_paged');
        if (v === null || v === undefined) return null;
        const mp = obj(v, `${path}.moves_paged`);
        return { total: num(has(mp, 'total', `${path}.moves_paged`), `${path}.moves_paged.total`), snapshot: str(has(mp, 'snapshot', `${path}.moves_paged`), `${path}.moves_paged.snapshot`) };
      })(),
      gaps: opt(o, 'gaps') === null ? [] : list(opt(o, 'gaps'), `${path}.gaps`, (g, gp) => {
        const x = obj(g, gp);
        return { field: str(has(x, 'field', gp), `${gp}.field`), reason: str(has(x, 'reason', gp), `${gp}.reason`) };
      }),
      row_defects: opt(o, 'row_defects') === null ? [] : list(opt(o, 'row_defects'), `${path}.row_defects`, (d, dp) => {
        const x = obj(d, dp);
        return { table: str(has(x, 'table', dp), `${dp}.table`), key: str(has(x, 'key', dp), `${dp}.key`), reason: str(has(x, 'reason', dp), `${dp}.reason`) };
      }),
      why: reasons(o),
    };
  });
}

/** `ui.lists_moves.v1` 한 쪽 — 오늘 이동(서버 순서, 최근 먼저)과 쪽 정보. */
export interface ListsMovesData {
  market: (typeof MARKETS)[number];
  moves: ListMove[];
  page: { offset: number; count: number; total: number; next_offset: number | null; snapshot: string | null };
  /** 서버가 아직 이 시장 목록을 계산한 적 없으면 그 까닭(`page.snapshot_blank_reason`). */
  snapshot_blank_reason: string | null;
}
export type ListsMovesEnvelope = Envelope<typeof LISTS_MOVES_SCHEMA, ListsMovesData>;

export function parseListsMoves(raw: unknown): ListsMovesEnvelope {
  return parseEnvelope(raw, LISTS_MOVES_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const pp = `${path}.page`;
    const po = obj(has(o, 'page', path), pp);
    return {
      market: oneOf(has(o, 'market', path), `${path}.market`, MARKETS),
      moves: list(has(o, 'moves', path), `${path}.moves`, move),
      page: {
        offset: num(has(po, 'offset', pp), `${pp}.offset`),
        count: num(has(po, 'count', pp), `${pp}.count`),
        total: num(has(po, 'total', pp), `${pp}.total`),
        next_offset: numOrNull(opt(po, 'next_offset'), `${pp}.next_offset`),
        snapshot: strOrNull(opt(po, 'snapshot'), `${pp}.snapshot`),
      },
      snapshot_blank_reason: strOrNull(opt(po, 'snapshot_blank_reason'), `${pp}.snapshot_blank_reason`),
    };
  });
}

/** 쪽을 받다가 계산이 바뀌면(`snapshot`) 처음부터 다시 — 이만큼까지. */
const MOVES_RESTARTS = 3;

/**
 * 한 시장의 오늘 이동 전부 — 첫 쪽부터 `next_offset` 이 없을 때까지 같은 `snapshot` 으로 받아 이어 붙인다. 중간에 서버 계산이 바뀌면
 * (쪽의 `snapshot` 이 첫 쪽과 다름) 처음부터 다시 받는다. 받지 못하면 그 까닭 문장.
 */
export async function fetchListMoves(market: (typeof MARKETS)[number], opts: RequestOptions = {}): Promise<{ moves: ListMove[] } | { error: string }> {
  for (let attempt = 0; attempt <= MOVES_RESTARTS; attempt++) {
    const moves: ListMove[] = [];
    let snapshot: string | null = null;
    let offset: number | null = 0;
    let moved = false;
    while (offset !== null) {
      const q: URLSearchParams = new URLSearchParams({ market, offset: String(offset) });
      if (snapshot) q.set('snapshot', snapshot);
      const got: Result<ListsMovesEnvelope> = await requestJson(`/api/v1/lists/moves?${q}`, { method: 'GET' }, parseListsMoves, opts);
      if (!got.ok) return { error: `오늘 이동을 받지 못함 — ${got.error.message}` };
      const page: ListsMovesData['page'] = got.value.data.page;
      if (page.snapshot === null) return { error: got.value.data.snapshot_blank_reason ?? '오늘 이동을 받지 못함 — 서버가 이동을 계산한 적 없음' };
      if (snapshot === null) snapshot = page.snapshot;
      else if (page.snapshot !== snapshot) {
        moved = true;
        break;
      }
      moves.push(...got.value.data.moves);
      offset = page.next_offset;
    }
    if (!moved) return { moves };
  }
  return { error: '오늘 이동을 받는 동안 서버 계산이 계속 바뀜 — 다음 읽기에 다시' };
}

/** 한 시장의 세 목록(요청 때 읽음) — 이동이 쪽으로 따로 오면(`moves_paged`) 쪽을 다 받아 `moves` 에 이어 붙인다. */
export async function fetchLists(market: (typeof MARKETS)[number], opts: RequestOptions = {}): Promise<Result<ListsEnvelope>> {
  const got = await requestJson(`/api/v1/lists?${new URLSearchParams({ market })}`, { method: 'GET' }, parseLists, opts);
  if (!got.ok || got.value.data.moves_paged === null || got.value.data.moves === null) return got;
  const paged = await fetchListMoves(market, opts);
  const data: ListsData =
    'moves' in paged ? { ...got.value.data, moves: paged.moves, moves_blank_reason: null } : { ...got.value.data, moves: null, moves_blank_reason: paged.error };
  return { ...got, value: { ...got.value, data } };
}

/** 같은 종목의 행들(두 패키지가 같은 종목을 보면 둘) — 서버 순서를 지키며 종목으로 묶는다. */
export function bySymbol(rows: readonly ListRow[]): { symbol: string; name: string | null; rows: ListRow[] }[] {
  const out: { symbol: string; name: string | null; rows: ListRow[] }[] = [];
  const at = new Map<string, number>();
  for (const r of rows) {
    // 기호가 없는 행(종목 지도 밖)은 서버 종목 id 로 묶는다 — 다른 종목과 섞지 않는다.
    const key = r.symbol ?? r.instrument_id;
    const i = at.get(key);
    if (i === undefined) {
      at.set(key, out.length);
      out.push({ symbol: key, name: r.name, rows: [r] });
    } else out[i].rows.push(r);
  }
  return out;
}

/**
 * 오늘 이 목록에서 빠진 종목 — 두 목록 모두에서 나간 이동(`to_list = NONE`, 탈락)만, 같은 후보는 가장 새 이동으로 판단(서버가 새 것 먼저).
 * 승급(워치 → 후보) · 강등(후보 → 워치)은 빠짐이 아니다 — 다른 목록에 그대로 있다. 회색 줄로 오늘 하루 남길 것.
 */
export function droppedToday(moves: readonly ListMove[], from: (typeof LIST_KINDS)[number], current: readonly ListRow[]): ListMove[] {
  const still = new Set(current.map((r) => r.candidate_id));
  const seen = new Set<string>();
  const out: ListMove[] = [];
  for (const m of moves) {
    if (seen.has(m.candidate_id)) continue;
    seen.add(m.candidate_id);
    if (m.from_list === from && m.to_list === 'NONE' && !still.has(m.candidate_id)) out.push(m);
  }
  return out;
}
