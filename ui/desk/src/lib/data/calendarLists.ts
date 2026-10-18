/**
 * 이벤트 캘린더 목록 거르개(DESK-1018 §3.6 · C9 목록 소속 조인) — `GET /api/v1/calendar?lists=HELD[,INTEREST…]`.
 *
 * 목록 소속은 서버가 정한다(`surface_http/calendar_lists.rs`): 달력을 만들 때 행마다 `lists`(그 종목이 든 목록)를 싣고, 이 요청은
 * 고른 목록 중 준비된(`READY`) 목록에 든 종목 행과 시장 전체 행(지표 발표 — 종목 없음)만 남긴 같은 `ui.calendar.v1` 를 돌려준다.
 * 화면은 거르지 않는다 — 받은 행을 그대로 그리고, 서버가 말한 목록 상태(`lists.available` · `lists.filter.unavailable`)를 문장으로 옮긴다.
 * 후보 · 워치는 러너 등록부(`runner_candidate_lists.v1`, T1.3b)에서 서버가 읽는다 — 읽지 못하면 `NOT_READY` 와 그 까닭. `CONTRACT_GAP` 은 옛 서버 답.
 */
import { parseCalendar, type CalendarEnvelope } from './briefing';
import { arr, fail, has, intOrNull, list, obj, oneOf, opt, str, strOrNull, type Obj } from './guard';
import { requestJson, type Result } from './http';
import { normalizeReasons } from './reason';

export const CALENDAR_PATH = '/api/v1/calendar';
export const CALENDAR_LISTS = ['HELD', 'CANDIDATE', 'WATCH', 'INTEREST'] as const;
export type CalendarList = (typeof CALENDAR_LISTS)[number];
export const LIST_STATUSES = ['READY', 'NOT_READY', 'CONTRACT_GAP'] as const;
export type ListStatus = (typeof LIST_STATUSES)[number];

/** 거르개 한 칸(`lists.available[]`) — 서버 상태 · 수 · 원천. 값이 없으면 사유(서버 문장). */
export interface ListState {
  list: CalendarList;
  status: ListStatus;
  count: number | null;
  count_blank_reason: string | null;
  by_market: { KR: number; US: number } | null;
  source: string;
}

/** 이 응답에 적용된 거르개(`lists.filter`) — 전체 달력이면 null. */
export interface ListFilter {
  asked: CalendarList[];
  applied: CalendarList[];
  unavailable: { list: CalendarList; status: ListStatus; blank_reason: string | null }[];
  kept: number;
  market_wide: number;
  left_out: number;
}

export interface ListsBlock {
  rule: string;
  available: ListState[];
  gaps: { field: string; code: string; reason: string; owed_by: string }[];
  filter: ListFilter | null;
}

export interface ListedCalendar {
  env: CalendarEnvelope;
  /** 서버가 목록 소속을 아직 싣지 않은 달력(이전 서버)이면 null. */
  lists: ListsBlock | null;
}

/** `?lists=` 주소(서버 순서 고정). */
export function calendarListsPath(lists: readonly CalendarList[]): string {
  return `${CALENDAR_PATH}?${new URLSearchParams({ lists: lists.join(',') })}`;
}

function parseState(value: unknown, p: string): ListState {
  const o = obj(value, p);
  const by = has(o, 'by_market', p);
  return {
    list: oneOf(has(o, 'list', p), `${p}.list`, CALENDAR_LISTS),
    status: oneOf(has(o, 'status', p), `${p}.status`, LIST_STATUSES),
    count: intOrNull(has(o, 'count', p), `${p}.count`),
    count_blank_reason: strOrNull(opt(o, 'count_blank_reason'), `${p}.count_blank_reason`),
    by_market:
      by === null
        ? null
        : (() => {
            const b = obj(by, `${p}.by_market`);
            const kr = intOrNull(has(b, 'KR', `${p}.by_market`), `${p}.by_market.KR`);
            const us = intOrNull(has(b, 'US', `${p}.by_market`), `${p}.by_market.US`);
            if (kr === null || us === null) fail(`${p}.by_market`, '시장별 정수', by);
            return { KR: kr, US: us };
          })(),
    source: str(has(o, 'source', p), `${p}.source`),
  };
}

function parseFilter(value: unknown, p: string): ListFilter {
  const o = obj(value, p);
  const codes = (k: string) => list(has(o, k, p), `${p}.${k}`, (v, vp) => oneOf(v, vp, CALENDAR_LISTS));
  const int = (k: string) => {
    const v = intOrNull(has(o, k, p), `${p}.${k}`);
    if (v === null) fail(`${p}.${k}`, '정수', v);
    return v;
  };
  return {
    asked: codes('asked'),
    applied: codes('applied'),
    unavailable: list(has(o, 'unavailable', p), `${p}.unavailable`, (v, vp) => {
      const u = obj(v, vp);
      return {
        list: oneOf(has(u, 'list', vp), `${vp}.list`, CALENDAR_LISTS),
        status: oneOf(has(u, 'status', vp), `${vp}.status`, LIST_STATUSES),
        blank_reason: strOrNull(has(u, 'blank_reason', vp), `${vp}.blank_reason`),
      };
    }),
    kept: int('kept'),
    market_wide: int('market_wide'),
    left_out: int('left_out'),
  };
}

/** `data.lists`(사유 객체는 문장으로 바꾼 사본에서) — 없으면 null(목록 소속 전 서버). */
export function parseListsBlock(raw: unknown): ListsBlock | null {
  const root = obj(normalizeReasons(raw), '$');
  const data = obj(has(root, 'data', '$'), '$.data');
  const value = opt(data, 'lists');
  if (value === null) return null;
  const p = '$.data.lists';
  const o: Obj = obj(value, p);
  const filter = has(o, 'filter', p);
  return {
    rule: str(has(o, 'rule', p), `${p}.rule`),
    available: list(has(o, 'available', p), `${p}.available`, parseState),
    gaps: arr(has(o, 'gaps', p), `${p}.gaps`).map((g, i) => {
      const gp = `${p}.gaps[${i}]`;
      const x = obj(g, gp);
      return { field: str(has(x, 'field', gp), `${gp}.field`), code: str(has(x, 'code', gp), `${gp}.code`), reason: str(has(x, 'reason', gp), `${gp}.reason`), owed_by: str(has(x, 'owed_by', gp), `${gp}.owed_by`) };
    }),
    filter: filter === null ? null : parseFilter(filter, `${p}.filter`),
  };
}

export function parseListedCalendar(raw: unknown): ListedCalendar {
  return { env: parseCalendar(raw), lists: parseListsBlock(raw) };
}

/** 고른 목록의 달력 한 번(서버가 거른 행). */
export function fetchListedCalendar(lists: readonly CalendarList[]): Promise<Result<ListedCalendar>> {
  return requestJson(calendarListsPath(lists), { method: 'GET' }, parseListedCalendar);
}
