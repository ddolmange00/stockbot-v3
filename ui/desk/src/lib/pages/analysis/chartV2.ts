/**
 * 종목분석 v2 차트(2026-10-21 정보구조 v2 · 시안 V2StockChart)의 순수 함수 — 값은 만들지 않는다.
 * - relaxPills: 가격축 알약(이평 · E/X/H · 현재가)을 겹치지 않게 위아래로 민다(시안 `relax` 그대로 — 묶음을 원하는 자리 가운데에 둔다).
 * - placeCallouts: 차트 위 말풍선(패턴 · 셋업 이름 · 로트 체결)을 봉 · 이미 놓은 말풍선과 겹치지 않는 자리로(앵커에서 멀어지며 찾기).
 * - lotCallouts: 러너 보유 로트의 체결(`/runtime/position` fills) → 사실만의 이름(진입 · 추가 매수 · 분할 청산 · 최종 청산). 사유(눌림 · 14선)는
 *   서버가 싣지 않아 붙이지 않는다(백엔드 후속).
 * - 그림(사용자 작도): 종목마다 localStorage — 봉 시각 + 가격으로 둔다(봉 단위가 바뀌어도 같은 자리).
 */

/** 가격축 알약 하나 — y = 원하는 가운데(px), h = 높이(px). 결과 `top` = 그릴 위 끝. */
export interface Pill {
  y: number;
  h: number;
}

/** 알약을 겹치지 않게 — y 순으로 묶고, 묶음은 원하는 자리 가운데에, 위아래 끝을 넘지 않게. 순수 함수(입력 순서는 y 순으로 바뀐다). */
export function relaxPills<T extends Pill>(items: T[], top: number, bottom: number, gap = 2): (T & { top: number })[] {
  const sorted = [...items].sort((a, b) => a.y - b.y);
  type Group = { m: T[]; want: number; H: number };
  const groups: Group[] = sorted.map((it) => ({ m: [it], want: it.y, H: it.h + gap }));
  const pos = (g: Group) => Math.max(top, Math.min(bottom - g.H, g.want - g.H / 2));
  let again = true;
  while (again) {
    again = false;
    for (let i = 1; i < groups.length; i++) {
      if (pos(groups[i]) < pos(groups[i - 1]) + groups[i - 1].H) {
        const a = groups[i - 1];
        const b = groups[i];
        groups.splice(i - 1, 2, { m: [...a.m, ...b.m], want: (a.want - a.H / 2 + b.want + b.H / 2) / 2, H: a.H + b.H });
        again = true;
        break;
      }
    }
  }
  const out: (T & { top: number })[] = [];
  for (const g of groups) {
    let s = pos(g);
    for (const it of g.m) {
      out.push({ ...it, top: s });
      s += it.h + gap;
    }
  }
  return out;
}

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export function overlaps(a: Rect, b: Rect): boolean {
  return a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;
}

/** 놓을 말풍선 — 앵커(봉 x · 가격 y, px), 크기, 앵커 위(up)·아래(down), 순위(작을수록 먼저). */
export interface CalloutWant {
  key: string;
  ax: number;
  ay: number;
  /** 반대쪽으로 갈 때의 앵커(봉 반대 끝 — 위 → 저가, 아래 → 고가). 없으면 ay. */
  ay2?: number;
  w: number;
  h: number;
  side: 'up' | 'down';
  priority: number;
}

export interface CalloutPlaced extends Rect {
  key: string;
  side: 'up' | 'down';
  /** 말풍선 꼬리가 가리킬 앵커(px). */
  ax: number;
  ay: number;
}

/**
 * 말풍선 자리 — 순위 순으로, 앵커 쪽에서 시작해 한 칸씩 멀어지며(옆으로 조금 비켜 보기 포함) 봉 상자 · 이미 놓은 말풍선과 겹치지 않는 첫 자리.
 * 4칸 뒤부터는 반대쪽도 본다. 끝내 자리가 없으면 그 말풍선은 뺀다(겹쳐 그리지 않는다).
 */
export function placeCallouts(wants: readonly CalloutWant[], obstacles: readonly Rect[], bounds: { w: number; h: number }, placedFirst: readonly Rect[] = []): CalloutPlaced[] {
  const placed: Rect[] = [...placedFirst];
  const out: CalloutPlaced[] = [];
  const gap = 6;
  const hits = (r: Rect) => placed.some((p) => overlaps(r, p)) || obstacles.some((o) => overlaps(r, o));
  for (const it of [...wants].sort((a, b) => a.priority - b.priority)) {
    const xs = [0, -it.w * 0.25, it.w * 0.25, -it.w * 0.42, it.w * 0.42];
    let got: CalloutPlaced | null = null;
    for (let k = 0; k < 30 && !got; k++) {
      const other: 'up' | 'down' = it.side === 'up' ? 'down' : 'up';
      const sides: ('up' | 'down')[] = k < 4 ? [it.side] : [it.side, other];
      for (const side of sides) {
        const alt = side !== it.side;
        const ay = alt && it.ay2 !== undefined ? it.ay2 : it.ay;
        const step = alt ? k - 4 : k;
        const y = side === 'up' ? ay - gap - it.h - step * (it.h / 2 + 2) : ay + gap + step * (it.h / 2 + 2);
        if (y < 1 || y + it.h > bounds.h - 1) continue;
        for (const dx of xs) {
          const x = Math.max(2, Math.min(bounds.w - it.w - 2, it.ax - it.w / 2 + dx));
          const r = { x, y, w: it.w, h: it.h };
          if (!hits(r)) {
            got = { ...r, key: it.key, side, ax: it.ax, ay };
            break;
          }
        }
        if (got) break;
      }
    }
    if (!got) continue;
    placed.push({ x: got.x - 2, y: got.y - 2, w: got.w + 4, h: got.h + 4 });
    out.push(got);
  }
  return out;
}

/** 로트 체결 표식의 종류 — 사실만(첫 매수 = 진입, 뒤 매수 = 추가 매수, 남은 수량이 있는 매도 = 분할 청산, 수량이 0 이 된 매도 = 최종 청산). */
export type LotEventKind = 'entry' | 'add' | 'scale' | 'exit';

export const LOT_EVENT_LABEL: Readonly<Record<LotEventKind, string>> = { entry: '진입', add: '추가 매수', scale: '분할 청산', exit: '최종 청산' };

export interface LotFill {
  fill_id: string;
  side: string;
  qty: string;
  price: string;
  occurred_at: string | null;
}

export interface LotEvent {
  id: string;
  kind: LotEventKind;
  label: string;
  price: number;
  qty: number;
  at: string;
}

/** 체결 → 표식(시각 순). 시각 없는 체결은 빼고 그 수를 돌려준다(화면이 "시각 없는 체결 n건"을 말한다). 매매 방향 = 서버 `side`(BUY · SELL — 용어집 side), 그 밖의 값은 빼고 센다. */
export function lotCallouts(fills: readonly LotFill[]): { events: LotEvent[]; undated: number; unknownSide: number } {
  const dated = fills.filter((f) => f.occurred_at !== null).sort((a, b) => (a.occurred_at as string).localeCompare(b.occurred_at as string));
  const events: LotEvent[] = [];
  let held = 0;
  let bought = false;
  let unknownSide = 0;
  for (const f of dated) {
    if (f.side !== 'BUY' && f.side !== 'SELL') {
      unknownSide += 1;
      continue;
    }
    const q = Number(f.qty);
    const p = Number(f.price);
    if (!Number.isFinite(q) || !Number.isFinite(p)) continue;
    const buy = f.side === 'BUY';
    let kind: LotEventKind;
    if (buy) {
      kind = bought && held > 0 ? 'add' : 'entry';
      held += q;
      bought = true;
    } else {
      held -= q;
      kind = held > 1e-9 ? 'scale' : 'exit';
      if (held <= 1e-9) {
        held = 0;
        bought = false;
      }
    }
    events.push({ id: f.fill_id, kind, label: LOT_EVENT_LABEL[kind], price: p, qty: q, at: f.occurred_at as string });
  }
  return { events, undated: fills.length - dated.length, unknownSide };
}

// ── 사용자 그림 ──
export type DrawTool = 'cross' | 'trend' | 'hline' | 'rect' | 'fib' | 'text';

/** 그림의 한 점 — 봉 날짜(거래일 YYYY-MM-DD) · 분봉이면 그 봉 시각(유닉스 초) · 가격. */
export interface DrawPoint {
  d: string;
  ts: number | null;
  p: number;
}

export interface Drawing {
  id: string;
  kind: Exclude<DrawTool, 'cross'>;
  pts: DrawPoint[];
  text?: string;
}

/** 도구마다 점 수. */
export const TOOL_POINTS: Readonly<Record<Exclude<DrawTool, 'cross'>, number>> = { trend: 2, hline: 1, rect: 2, fib: 2, text: 1 };

/** 피보나치 되돌림 비율(작도 도구 — 사용자가 고른 두 점 사이를 나눌 뿐, 판단 아님). */
export const FIB_RATIOS = [0, 0.236, 0.382, 0.5, 0.618, 0.786, 1] as const;

const STORE_PREFIX = 'desk.drawings.v1:';

function validPoint(v: unknown): v is DrawPoint {
  if (!v || typeof v !== 'object') return false;
  const o = v as Record<string, unknown>;
  return typeof o.d === 'string' && (o.ts === null || typeof o.ts === 'number') && typeof o.p === 'number' && Number.isFinite(o.p);
}

/** 저장된 그림을 읽는다 — 형식이 틀린 항목은 버린다. 저장소를 못 쓰면 빈 목록. */
export function parseDrawings(raw: string | null): Drawing[] {
  if (!raw) return [];
  try {
    const v = JSON.parse(raw) as unknown;
    if (!Array.isArray(v)) return [];
    return v.filter((d): d is Drawing => {
      if (!d || typeof d !== 'object') return false;
      const o = d as Record<string, unknown>;
      const kind = o.kind as Drawing['kind'];
      return typeof o.id === 'string' && kind in TOOL_POINTS && Array.isArray(o.pts) && o.pts.length === TOOL_POINTS[kind] && o.pts.every(validPoint);
    });
  } catch {
    return [];
  }
}

export function loadDrawings(key: string): Drawing[] {
  try {
    return parseDrawings(globalThis.localStorage?.getItem(STORE_PREFIX + key) ?? null);
  } catch {
    return [];
  }
}

export function saveDrawings(key: string, list: readonly Drawing[]): boolean {
  try {
    if (list.length) globalThis.localStorage?.setItem(STORE_PREFIX + key, JSON.stringify(list));
    else globalThis.localStorage?.removeItem(STORE_PREFIX + key);
    return true;
  } catch {
    return false;
  }
}

/** 점 → 봉 번호(가장 가까운 봉, 소수 없음). 분봉 점은 시각으로, 아니면 날짜로 — 이 봉 단위에 없는 시각은 가장 가까운 봉. */
export function pointIndex(pt: DrawPoint, dates: readonly string[], times: readonly number[] | null): number | null {
  const n = dates.length;
  if (!n) return null;
  if (times && times.length === n && pt.ts !== null) {
    let lo = 0;
    let hi = n - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (times[mid] < pt.ts) lo = mid + 1;
      else hi = mid;
    }
    if (lo > 0 && Math.abs(times[lo - 1] - pt.ts) < Math.abs(times[lo] - pt.ts)) return lo - 1;
    return lo;
  }
  // 날짜 — 그 날짜 이상인 첫 봉(주 · 월봉이면 그 날이 든 봉의 다음 봉이 될 수 있어 바로 앞 봉과 견준다).
  let lo = 0;
  let hi = n - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (dates[mid] < pt.d) lo = mid + 1;
    else hi = mid;
  }
  if (dates[lo] > pt.d && lo > 0) return lo - 1;
  return lo;
}

/** 자석 — 봉의 시 · 고 · 저 · 종 가운데 가장 가까운 값. */
export function snapPrice(p: number, bar: { open: string; high: string; low: string; close: string } | undefined): number {
  if (!bar) return p;
  let best = p;
  let gap = Infinity;
  for (const v of [bar.open, bar.high, bar.low, bar.close]) {
    const x = Number(v);
    if (Number.isFinite(x) && Math.abs(x - p) < gap) {
      gap = Math.abs(x - p);
      best = x;
    }
  }
  return best;
}

/** 세션 끝까지 남은 시간 글자 — `HH:MM:SS`(1시간 미만 `MM:SS`). 음수 · 모름 = null. */
export function countdownText(ms: number | null): string | null {
  if (ms === null || !Number.isFinite(ms) || ms < 0) return null;
  const s = Math.floor(ms / 1000);
  const pad = (x: number) => String(x).padStart(2, '0');
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(s % 60)}` : `${pad(m)}:${pad(s % 60)}`;
}

/** 시장 현지 시각(HH:MM, IANA 시간대)의 오늘 그 시각까지 남은 ms — 지났으면 null. */
export function msUntilLocal(hhmm: string, timeZone: string, now: number): number | null {
  const m = /^(\d{2}):(\d{2})$/.exec(hhmm);
  if (!m) return null;
  try {
    const parts = new Intl.DateTimeFormat('en-US', { timeZone, hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false }).formatToParts(new Date(now));
    const get = (t: string) => Number(parts.find((p) => p.type === t)?.value ?? NaN);
    const cur = ((get('hour') % 24) * 60 + get('minute')) * 60 + get('second');
    const end = (Number(m[1]) * 60 + Number(m[2])) * 60;
    if (!Number.isFinite(cur)) return null;
    const left = end - cur;
    return left >= 0 ? left * 1000 : null;
  } catch {
    return null;
  }
}
