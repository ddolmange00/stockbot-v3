/**
 * 차트 사실 아이콘(2026-10-25 정민님 "차트 이벤트는 종류별 아이콘 · 누르면 아이콘 옆 팝업", 시안 ChartPC) — 서버가 준 날짜 있는 사실만
 * 봉 자리로 옮긴다. 화면은 판정을 만들지 않는다: 셋업 상태 · 패턴 상태 · 구조 돌파 · 52주 고가 · 공시 · 러너 체결은 모두 서버 값.
 *   셋업      `overlays.setups.items`(대기 · 진입) — 깃발(채움)
 *   지난 셋업 같은 목록의 무효 · 만료 · 판정 못 함 — 깃발(빈), 기본 숨김 · 끝난 날짜와 까닭(서버 `state_at` · `state_cause`)
 *   패턴      `overlays.patterns.items` — 삼각형(이탈 봉, 이탈 전이면 형성 봉)
 *   구조      `overlays.structure.breaks`(BOS · CHoCH) — 위 · 아래 꺾쇠, `range_52w.high_date` — 별
 *   공시      부모가 준 공시 핀(`Mark` — 접수일) — 문서(칸 아래 줄)
 *   매매      러너 로트 체결(`LotEvent`) — 채운 삼각형(매수 위 · 매도 아래)
 * 같은 봉 · 같은 종류가 여럿이면 아이콘 하나에 묶고 팝업에 모두 적는다(아이콘이 기둥처럼 쌓이지 않게).
 */
import type { Bar, ChartOverlays } from '../../data/instrument';
import type { SetupItem } from '../../data/setups';
import { say } from '../../glossary';
import type { LotEvent } from './chartV2';
import { faded, itemKey, setupAge, stateLine } from './setups';
import { numberText, priceText } from './view';

export const EVENT_KINDS = ['setup', 'past', 'pattern', 'structure', 'news', 'trade'] as const;
export type EventKind = (typeof EVENT_KINDS)[number];
export type EventIcon = 'flag' | 'tri' | 'up' | 'down' | 'star' | 'doc' | 'buy' | 'sell';

/** 아이콘 모양(14×14 viewBox) — 시안 ChartPC 와 같은 선. */
export const EVENT_ICON_PATH: Readonly<Record<EventIcon, string>> = {
  flag: 'M3 13V1.5M3 2h8l-2 3 2 3H3',
  tri: 'M7 1.5L13 12H1Z',
  up: 'M1.5 9.5L7 3.5l5.5 6',
  down: 'M1.5 4.5L7 10.5l5.5-6',
  star: 'M7 1l1.8 3.9 4.2.5-3.1 2.9.8 4.2L7 10.4 3.3 12.5l.8-4.2L1 5.4l4.2-.5Z',
  doc: 'M3 1h5.5L11 3.5V13H3ZM8.5 1v2.5H11M5 7h4M5 9.5h4',
  buy: 'M7 2l5.5 9h-11Z',
  sell: 'M7 12L1.5 3h11Z',
};

/** 종류 이름 · 범례 아이콘 · 색 변수(선 · 범례 전용 색 — 글자 · 면에 쓰지 않는다). */
export const EVENT_KIND_DEF: Readonly<Record<EventKind, { label: string; icon: EventIcon; color: string }>> = {
  setup: { label: '셋업', icon: 'flag', color: 'var(--pt)' },
  past: { label: '지난 셋업', icon: 'flag', color: 'var(--ink3)' },
  pattern: { label: '패턴', icon: 'tri', color: 'var(--ma-20)' },
  structure: { label: '구조', icon: 'up', color: 'var(--ma-60)' },
  news: { label: '공시', icon: 'doc', color: 'var(--ma-5)' },
  trade: { label: '매매', icon: 'buy', color: 'var(--up)' },
};

export interface ChartEvent {
  key: string;
  kind: EventKind;
  icon: EventIcon;
  /** 채운 아이콘(살아 있는 셋업 · 52주 고가 · 체결) — 아니면 속이 빈 선. */
  filled: boolean;
  /** 봉 번호(보이는 봉 목록 기준). */
  index: number;
  /** 아이콘을 놓을 가격 — null 이면 가격 칸 아래 줄(공시). */
  price: number | null;
  /** 봉 이름표(팝업 머리). */
  date: string;
  title: string;
  /** 상태 한 줄(서버 상태의 말) — 없으면 null. */
  state: string | null;
  /** 상태가 끝난 사실(지난 셋업) — 흐린 글자. */
  ended: boolean;
  lines: string[];
  /** 아이콘 색을 상승 · 하락 색으로(매매 · 구조 방향) — 아니면 종류 색. */
  tone: 'up' | 'down' | null;
  /** 공시 핀 id(팝업의 "공시 보기" — 부모의 공시 창). */
  markId?: string;
  /** 셋업 키(팝업의 "이 셋업 보기" — 차트 선을 그 셋업으로). */
  setupKey?: string;
}

/** 공시 핀(CandleChart `Mark` 와 같은 모양 — 순환 import 를 피해 여기 적는다). */
export interface EventMark {
  id: string;
  date: string;
  label: string;
  hard?: boolean;
}

export interface EventInput {
  bars: readonly Bar[];
  overlays: ChartOverlays | null;
  marks: readonly EventMark[];
  lotEvents: readonly LotEvent[];
  /** 봉 시각(분봉 유닉스 초, 봉과 같은 길이) — 일봉이면 null. */
  times: readonly number[] | null;
  /** 시장 현지 시간대(체결 시각 → 거래일). */
  timezone: string;
}

function barIndex(bars: readonly Bar[]): Map<string, number> {
  return new Map(bars.map((b, i) => [b.time ? `${b.date} ${b.time}` : b.date, i]));
}

/** 봉 이름표 — 일봉 "MM-DD", 분봉 "MM.DD HH:MM". */
export function shortDate(bar: Bar | undefined): string {
  if (!bar) return '—';
  return bar.time ? `${bar.date.slice(5, 7)}.${bar.date.slice(8, 10)} ${bar.time}` : bar.date.slice(5);
}

const num = (v: string | number | null | undefined): number | null => {
  if (v === null || v === undefined) return null;
  const n = typeof v === 'number' ? v : Number(v);
  return Number.isFinite(n) ? n : null;
};

/** 셋업 · 패턴 선 값 = 레일 · 시트와 같은 numberText(1,000 이상은 정수 — 판정에서 나온 128,653.68 같은 소수를 늘어놓지 않는다). */
const px = (v: number | null) => numberText(v);

function setupEvent(it: SetupItem, i: number, bars: readonly Bar[]): ChartEvent {
  const past = faded(it);
  const lines: string[] = [];
  const levels = [
    it.entry !== null ? `진입 ${px(it.entry)}` : null,
    it.invalidation !== null ? `무효 ${px(it.invalidation)}` : null,
    it.hard_stop !== null ? `손절 ${px(it.hard_stop)}` : null,
  ].filter((x): x is string => x !== null);
  if (levels.length) lines.push(levels.join(' · '));
  // 진입 방식은 대기 중인 셋업에만(정민님 11-03 INTC — 끝난 셋업 밑에 '진입선 지정가 대기'가 남아 기다리는 셋업처럼 읽혔다).
  // 체결한 뒤 끝난 셋업은 체결 봉을 적는다(서버 `filled_at`).
  if (it.state === 'READY') lines.push(say('setupTiming', it.timing, it.timing));
  else if (it.filled_at && it.state !== 'TRIGGERED') lines.push(`진입선 체결 ${it.filled_at.slice(5, 10)}`);
  const age = setupAge(it);
  if (age) lines.push(age);
  const state = stateLine(it);
  const price = num(it.entry) ?? num(bars[i]?.low);
  return {
    key: `setup:${itemKey(it)}`,
    kind: past ? 'past' : 'setup',
    icon: 'flag',
    filled: !past,
    index: i,
    price,
    date: shortDate(bars[i]),
    title: say('setup', it.setup, it.setup),
    state,
    ended: past,
    lines,
    tone: null,
    setupKey: itemKey(it),
  };
}

/** 사실 → 아이콘 목록(봉 순서). 보이는 봉에 자리가 없는 사실은 뺀다(그 수는 `unplaced`). */
export function chartEvents(input: EventInput): { events: ChartEvent[]; unplaced: number } {
  const { bars, overlays: ov } = input;
  const out: ChartEvent[] = [];
  let unplaced = 0;
  if (!bars.length) return { events: out, unplaced };
  const index = barIndex(bars);
  const firstOfDate = new Map<string, number>();
  bars.forEach((b, i) => {
    if (!firstOfDate.has(b.date)) firstOfDate.set(b.date, i);
  });

  // 셋업(형성 봉, 없으면 판정 봉).
  for (const it of ov?.setups?.items ?? []) {
    const at = it.formed_at ?? it.judged_at;
    const i = at ? index.get(at) : undefined;
    if (i === undefined) {
      unplaced += 1;
      continue;
    }
    out.push(setupEvent(it, i, bars));
  }

  // 패턴(이탈 봉, 아직 이탈 전이면 형성 봉).
  for (const p of ov?.patterns?.items ?? []) {
    const at = p.break?.at ?? p.formed_at;
    const i = at ? index.get(at) : undefined;
    if (i === undefined) {
      unplaced += 1;
      continue;
    }
    const lines: string[] = [];
    if (p.formed_at) lines.push(`형성 ${p.formed_at.slice(5)}${p.start_clipped ? '(시작은 창 밖)' : ''}`);
    if (p.break) lines.push(`${p.break.direction === 'UP' ? '위로' : '아래로'} 이탈 · 종가 ${px(p.break.close)} · 선 ${px(p.break.line)}`);
    const lastUpper = p.upper.points.at(-1)?.level ?? null;
    const lastLower = p.lower.points.at(-1)?.level ?? null;
    if (lastUpper !== null && lastLower !== null) lines.push(`위 선 ${px(lastUpper)} · 아래 선 ${px(lastLower)}`);
    const price = p.break ? num(p.break.close) : num(lastUpper);
    out.push({
      key: `pattern:${p.code}:${at}`,
      kind: 'pattern',
      icon: 'tri',
      filled: false,
      index: i,
      price: price ?? num(bars[i].high),
      date: shortDate(bars[i]),
      title: say('chartPattern', p.code, p.code),
      state: say('chartPattern', p.state, p.state),
      ended: p.state === 'EXPIRED',
      lines,
      tone: null,
    });
  }

  // 구조 돌파(BOS · CHoCH — 서버 판정 그대로).
  for (const b of ov?.structure?.breaks ?? []) {
    const i = b.at ? index.get(b.at) : undefined;
    if (i === undefined) {
      unplaced += 1;
      continue;
    }
    const bull = b.direction === 'BULL';
    // OVERHAUL-1103 O-11: only the swing depth names a trend change. The internal depth (a short
    // fractal) breaks on any pullback's last higher low and needs the old high back to turn up —
    // a held support band printed "추세 전환 ↓" and a V-shaped recovery printed nothing.
    const swing = b.depth === 'SWING';
    const name = !swing ? '단기 구조 변화' : b.type === 'CHOCH' ? '추세 전환(CHoCH)' : '구조 돌파(BOS)';
    out.push({
      key: `bos:${b.type}:${b.at}:${b.level}`,
      kind: 'structure',
      icon: bull ? 'up' : 'down',
      filled: false,
      index: i,
      price: num(b.level),
      date: shortDate(bars[i]),
      title: `${name} ${bull ? '↑' : '↓'}`,
      state: `${b.depth === 'SWING' ? '스윙' : '내부'} · ${priceText(b.level)} ${bull ? '돌파' : '이탈'}`,
      ended: false,
      lines: b.pivot_at ? [`기준 고저 ${b.pivot_at.slice(5)}`] : [],
      tone: bull ? 'up' : 'down',
    });
  }

  // 52주 고가(252세션 창의 서버 값).
  const r = ov?.range_52w;
  if (r?.high && r.high_date) {
    const i = index.get(r.high_date) ?? firstOfDate.get(r.high_date);
    if (i === undefined) unplaced += 1;
    else {
      const lines: string[] = [];
      if (r.low) lines.push(`52주 저가 ${priceText(r.low)}${r.low_date ? ` (${r.low_date.slice(5)})` : ''}`);
      out.push({
        key: `r52:${r.high_date}`,
        kind: 'structure',
        icon: 'star',
        filled: true,
        index: i,
        price: num(r.high),
        date: shortDate(bars[i]),
        title: `52주 고가 ${priceText(r.high)}`,
        state: r.position_pct !== null ? `지금 52주 범위의 ${Math.round(r.position_pct)}% 자리` : null,
        ended: false,
        lines,
        tone: null,
      });
    }
  }

  // 공시(접수일 첫 봉 — 같은 날 여럿이면 하나에 묶음).
  const byDate = new Map<string, EventMark[]>();
  for (const m of input.marks) {
    const list = byDate.get(m.date);
    if (list) list.push(m);
    else byDate.set(m.date, [m]);
  }
  for (const [date, list] of byDate) {
    const i = firstOfDate.get(date);
    if (i === undefined) {
      unplaced += list.length;
      continue;
    }
    const hard = list.some((m) => m.hard);
    out.push({
      key: `news:${date}`,
      kind: 'news',
      icon: 'doc',
      filled: false,
      index: i,
      price: null,
      date: shortDate(bars[i]),
      title: list.length > 1 ? `공시 ${list.length}건` : list[0].label,
      state: hard ? '러너 공시 규칙이 걸리는 공시(신규 매수 차단 · 청산 · 불타기 동결)' : '공시 접수',
      ended: false,
      lines: list.length > 1 ? list.map((m) => m.label) : [],
      tone: null,
      markId: list[0].id,
    });
  }

  // 러너 로트 체결(체결 시각이 든 봉).
  if (input.lotEvents.length) {
    let dayOf: Intl.DateTimeFormat | null = null;
    try {
      dayOf = new Intl.DateTimeFormat('en-CA', { timeZone: input.timezone, year: 'numeric', month: '2-digit', day: '2-digit' });
    } catch {
      dayOf = null;
    }
    const times = input.times && input.times.length === bars.length ? input.times : null;
    for (const e of input.lotEvents) {
      const ms = Date.parse(e.at);
      let i = -1;
      if (Number.isFinite(ms) && times) {
        const ts = ms / 1000;
        for (let k = times.length - 1; k >= 0; k--) if (times[k] <= ts) { i = k; break; }
      } else if (Number.isFinite(ms) && dayOf) {
        const day = dayOf.format(new Date(ms));
        for (let k = bars.length - 1; k >= 0; k--) if (bars[k].date <= day) { i = k; break; }
      }
      if (i < 0) {
        unplaced += 1;
        continue;
      }
      const buy = e.kind === 'entry' || e.kind === 'add';
      out.push({
        key: `lot:${e.id}`,
        kind: 'trade',
        icon: buy ? 'buy' : 'sell',
        filled: true,
        index: i,
        price: e.price,
        date: shortDate(bars[i]),
        title: `${e.label} ${e.qty.toLocaleString('ko-KR')}주`,
        state: `체결 ${priceText(String(e.price))}`,
        ended: false,
        lines: [],
        tone: buy ? 'up' : 'down',
      });
    }
  }

  out.sort((a, b) => a.index - b.index);
  return { events: out, unplaced };
}

/** 이 종류의 아이콘 수(칩 옆 숫자). */
export function countByKind(events: readonly ChartEvent[]): Record<EventKind, number> {
  const n = Object.fromEntries(EVENT_KINDS.map((k) => [k, 0])) as Record<EventKind, number>;
  for (const e of events) n[e.kind] += 1;
  return n;
}

/**
 * 화면 자리에서 겹치는 아이콘을 비켜 놓는다 — 같은 자리(12px 안)에 앞 아이콘이 있으면 아래로 18px 씩. 순수 계산(시험 대상).
 * 입력 순서 = 그리는 순서.
 */
export function declutter<T extends { x: number; y: number }>(pts: readonly T[], minGap = 12, step = 18): (T & { dy: number })[] {
  const placed: (T & { dy: number })[] = [];
  for (const p of pts) {
    let dy = 0;
    for (let guard = 0; guard < 8; guard++) {
      const hit = placed.some((q) => Math.abs(q.x - p.x) < minGap && Math.abs(q.y + q.dy - (p.y + dy)) < minGap);
      if (!hit) break;
      dy += step;
    }
    placed.push({ ...p, dy });
  }
  return placed;
}
