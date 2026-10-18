/**
 * `ui.interest_list.v1` — C10 정민님 관심 목록(관심종목). 생산자 = `stock-surface`
 * `GET|POST /api/v1/interest`(`surface_http/interest_list.rs` — 데스크가 가진 기록 하나, 쓰는 쪽은 데스크 서버뿐).
 *
 * 규칙
 * - 매매 효과 없음: 관심은 수집 대상 · 목록 1층(화면 · 알림 ④)일 뿐이다. 후보를 만들지 않고 러너는 읽지 않으며 주문 능력이 없다.
 * - 쓰기 확인은 운영 명령 문과 같다: 같은 출처 · JSON · `X-Desk-Token`(이 모델 GET 이 준다) · 운영자 사용자의 브라우저. 저절로 다시 보내지 않는다.
 * - 순서(`rank`)는 서버가 시장마다 1..n 으로 준다. 화면은 순서를 바꿀 때 그 시장 목록 전체를 새 순서로 보낸다(`INTEREST_REORDER`).
 * - 기록을 못 읽으면 목록이 비고 서버가 그 사유를 싣는다(`ledger.status = UNREADABLE`) — 화면은 "없음"으로 그리지 않는다.
 */
import { fail, has, list, num, obj, oneOf, opt, parseEnvelope, str, strOrNull, timeOrNull, type Envelope } from './guard';
import { requestJson, type Result } from './http';

export const INTEREST_LIST_SCHEMA = 'ui.interest_list.v1';
export const INTEREST_LIST_PATH = '/api/v1/interest';

export const INTEREST_MARKETS = ['KR', 'US'] as const;
export type InterestMarket = (typeof INTEREST_MARKETS)[number];
const LEDGER_STATUSES = ['OK', 'MISSING', 'UNREADABLE'] as const;
const ANSWERS = ['ADDED', 'REMOVED', 'REORDERED', 'NOTED'] as const;

export interface InterestItem {
  market: InterestMarket;
  symbol: string;
  name: string | null;
  name_blank_reason: string | null;
  /** 시장 안 순서 1..n(정민님이 정한 순서). */
  rank: number;
  note: string | null;
  actor: string;
  added_at: string | null;
  added_at_blank_reason: string | null;
  changed_at: string | null;
  /** 이 종목의 기록 줄 중 읽지 못한 줄 수(건너뜀 — 목록은 읽은 줄로 정함). */
  row_defects: number;
}

export interface InterestListData {
  csrf_token: string;
  ledger: { status: (typeof LEDGER_STATUSES)[number]; blank_reason: string | null };
  items: InterestItem[];
  counts: Record<InterestMarket, number>;
  row_defects: { table: string; key: string; reason: string }[];
  answer: (typeof ANSWERS)[number] | null;
  limits: { active_max: number; retain_days: number; row_cap: number; note_max_chars: number; rate_max: number; rate_window_ms: number };
  /**
   * 수집기 사본의 마지막 쓰기(G2-T3 M4) — 씀 · 그대로 둠(기록을 못 읽음 / 기록 파일 없음) · 실패, 서버 문장 그대로. 이 서버가 아직 쓰지
   * 않았으면 null + 사유, 그 전 서버(칸 없음)도 null.
   */
  collector_copy: { status: string; at: string | null; text: string; reason: string | null } | null;
  collector_copy_blank_reason: string | null;
}

export type InterestListEnvelope = Envelope<typeof INTEREST_LIST_SCHEMA, InterestListData>;

export function parseInterestList(raw: unknown): InterestListEnvelope {
  return parseEnvelope(raw, INTEREST_LIST_SCHEMA, (value, path) => {
    const o = obj(value, path);
    const lo = obj(has(o, 'ledger', path), `${path}.ledger`);
    const li = obj(has(o, 'limits', path), `${path}.limits`);
    const co = obj(has(o, 'counts', path), `${path}.counts`);
    const answer = has(o, 'answer', path);
    const items = list(has(o, 'items', path), `${path}.items`, (v, p) => {
      const m = obj(v, p);
      const rank = num(has(m, 'rank', p), `${p}.rank`);
      if (!Number.isInteger(rank) || rank < 1) fail(`${p}.rank`, '1 이상 정수', rank);
      return {
        market: oneOf(has(m, 'market', p), `${p}.market`, INTEREST_MARKETS),
        symbol: str(has(m, 'symbol', p), `${p}.symbol`),
        name: strOrNull(has(m, 'name', p), `${p}.name`),
        name_blank_reason: strOrNull(m.name_blank_reason ?? null, `${p}.name_blank_reason`),
        rank,
        note: strOrNull(has(m, 'note', p), `${p}.note`),
        actor: str(has(m, 'actor', p), `${p}.actor`),
        added_at: timeOrNull(has(m, 'added_at', p), `${p}.added_at`),
        added_at_blank_reason: strOrNull(m.added_at_blank_reason ?? null, `${p}.added_at_blank_reason`),
        changed_at: timeOrNull(has(m, 'changed_at', p), `${p}.changed_at`),
        row_defects: num(has(m, 'row_defects', p), `${p}.row_defects`),
      };
    });
    return {
      csrf_token: str(has(o, 'csrf_token', path), `${path}.csrf_token`),
      ledger: {
        status: oneOf(has(lo, 'status', `${path}.ledger`), `${path}.ledger.status`, LEDGER_STATUSES),
        blank_reason: strOrNull(has(lo, 'blank_reason', `${path}.ledger`), `${path}.ledger.blank_reason`),
      },
      items,
      counts: {
        KR: num(has(co, 'KR', `${path}.counts`), `${path}.counts.KR`),
        US: num(has(co, 'US', `${path}.counts`), `${path}.counts.US`),
      },
      row_defects: list(has(o, 'row_defects', path), `${path}.row_defects`, (v, p) => {
        const r = obj(v, p);
        return { table: str(has(r, 'table', p), `${p}.table`), key: str(has(r, 'key', p), `${p}.key`), reason: str(has(r, 'reason', p), `${p}.reason`) };
      }),
      answer: answer === null ? null : oneOf(answer, `${path}.answer`, ANSWERS),
      collector_copy: (() => {
        const c = opt(o, 'collector_copy');
        if (c === null) return null;
        const co = obj(c, `${path}.collector_copy`);
        const cp = `${path}.collector_copy`;
        return {
          status: str(has(co, 'status', cp), `${cp}.status`),
          at: strOrNull(opt(co, 'at'), `${cp}.at`),
          text: str(has(co, 'text', cp), `${cp}.text`),
          reason: strOrNull(opt(co, 'reason'), `${cp}.reason`),
        };
      })(),
      collector_copy_blank_reason: strOrNull(opt(o, 'collector_copy_blank_reason'), `${path}.collector_copy_blank_reason`),
      limits: {
        active_max: num(has(li, 'active_max', `${path}.limits`), `${path}.limits.active_max`),
        retain_days: num(has(li, 'retain_days', `${path}.limits`), `${path}.limits.retain_days`),
        row_cap: num(has(li, 'row_cap', `${path}.limits`), `${path}.limits.row_cap`),
        note_max_chars: num(has(li, 'note_max_chars', `${path}.limits`), `${path}.limits.note_max_chars`),
        rate_max: num(has(li, 'rate_max', `${path}.limits`), `${path}.limits.rate_max`),
        rate_window_ms: num(has(li, 'rate_window_ms', `${path}.limits`), `${path}.limits.rate_window_ms`),
      },
    };
  });
}

/** 쓰기 한 번 — 서버 `command` 그대로. */
export type InterestAsk =
  | { command: 'INTEREST_ADD'; market: InterestMarket; symbol: string; note?: string }
  | { command: 'INTEREST_REMOVE'; market: InterestMarket; symbol: string }
  | { command: 'INTEREST_REORDER'; market: InterestMarket; symbols: string[] }
  | { command: 'INTEREST_NOTE'; market: InterestMarket; symbol: string; note?: string };

/** 관심 목록(두 시장 한 문서). */
export function fetchInterestList(): Promise<Result<InterestListEnvelope>> {
  return requestJson(INTEREST_LIST_PATH, { method: 'GET' }, parseInterestList);
}

/** 넣기 · 빼기 · 순서 · 메모 한 번 — 거절은 서버 코드(`INTEREST_*`, 용어집 `interestRefusal`)와 문장 그대로. */
export function postInterest(token: string, ask: InterestAsk): Promise<Result<InterestListEnvelope>> {
  return requestJson(INTEREST_LIST_PATH, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-Desk-Token': token },
    body: JSON.stringify(ask),
  }, parseInterestList);
}

/** 그 시장 목록(서버 순서 그대로). */
export function marketItems(data: InterestListData | null, market: InterestMarket): InterestItem[] {
  return data ? data.items.filter((i) => i.market === market) : [];
}

/** 이 종목이 목록에 있는가 — 기록을 못 읽었으면 null(모름). */
export function listed(data: InterestListData | null, market: string, symbol: string): boolean | null {
  if (!data || data.ledger.status === 'UNREADABLE') return null;
  return data.items.some((i) => i.market === market && i.symbol === symbol);
}

/** `symbol` 을 `delta` 칸 옮긴 그 시장 전체 순서(끝을 넘으면 null — 보낼 것 없음). */
export function movedOrder(items: readonly InterestItem[], symbol: string, delta: number): string[] | null {
  const order = items.map((i) => i.symbol);
  const from = order.indexOf(symbol);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= order.length || delta === 0) return null;
  order.splice(from, 1);
  order.splice(to, 0, symbol);
  return order;
}
