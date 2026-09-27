/**
 * 오늘 보드 E 일정 달력 + 날짜 팝업(2026-09-27 대표님 "오늘 일정은 핵심 이벤트로 합치고, 그 자리에 작은 달력 — 핵심 일정이 있는
 * 날짜 아래 색 점(종류마다 색: 실적발표 · 지표발표 …), 날짜를 누르면 그 날 목록 + [자세히 보기] → 캘린더·매크로").
 * 행은 ui.calendar.v1 그대로(국장·미장 같은 깊이 — 국장 실적은 `kr_earnings` 행, §15). 점의 종류 = 행 `kind`(서버 값) —
 * 화면이 중요도를 매기지 않는다. 시장 선택은 행 `market` 으로만 거른다.
 */
import type { CalendarRow } from '../../data/briefing';
import type { BriefMarket } from '../../router.svelte';
import { calendarTitle } from './calendar';
import { byMarket } from './view';

/** 점 종류 — 서버 `kind` 어휘(§15 MACRO · EARNINGS). 모르는 종류는 OTHER(숨기지 않는다). */
export type DotKind = 'MACRO' | 'EARNINGS' | 'OTHER';

export const DOT_ORDER: readonly DotKind[] = ['MACRO', 'EARNINGS', 'OTHER'];

/** 점 이름(범례·팝업) — 종류를 화면 말로. */
export const DOT_LABEL: Readonly<Record<DotKind, string>> = {
  MACRO: '지표발표',
  EARNINGS: '실적발표',
  OTHER: '기타 일정',
};

export function dotKind(kind: string | null): DotKind {
  return kind === 'MACRO' || kind === 'EARNINGS' ? kind : 'OTHER';
}

export interface DayDots {
  /** 그 날 있는 종류(DOT_ORDER 순, 중복 없음). */
  kinds: DotKind[];
  /** 종류별 건수. */
  counts: Partial<Record<DotKind, number>>;
  total: number;
}

/** 보이는 달(`month` = "YYYY-MM")의 날짜 → 점. 일정이 없는 날은 키가 없다. */
export function monthDots(rows: readonly CalendarRow[], month: string, market: BriefMarket): Map<string, DayDots> {
  const out = new Map<string, DayDots>();
  for (const r of byMarket(rows, market)) {
    if (r.date === null || !r.date.startsWith(`${month}-`)) continue;
    const k = dotKind(r.kind);
    const e = out.get(r.date) ?? { kinds: [], counts: {}, total: 0 };
    e.counts[k] = (e.counts[k] ?? 0) + 1;
    e.total += 1;
    out.set(r.date, e);
  }
  for (const e of out.values()) e.kinds = DOT_ORDER.filter((k) => (e.counts[k] ?? 0) > 0);
  return out;
}

/** 그 날의 행(서버 순서 = 시각순, 시각 없는 행 먼저). */
export function dayItems(rows: readonly CalendarRow[], date: string, market: BriefMarket): CalendarRow[] {
  return byMarket(rows, market).filter((r) => r.date === date);
}

/** 팝업 한 줄 — "〈이름〉 실적발표" · "〈지표〉 지표발표". 이름은 행 제목(서버가 종목 사전 이름을 채운다). */
export function dayItemLine(row: CalendarRow): string {
  return `${calendarTitle(row)} ${DOT_LABEL[dotKind(row.kind)]}`;
}

/** 날짜 칸 접근 이름 — "9월 24일 · 지표발표 2 · 실적발표 1". */
export function dayDotsLabel(date: string, dots: DayDots | undefined): string {
  const head = `${Number(date.slice(5, 7))}월 ${Number(date.slice(8, 10))}일`;
  if (!dots) return `${head} · 일정 없음`;
  return `${head} · ${dots.kinds.map((k) => `${DOT_LABEL[k]} ${dots.counts[k]}`).join(' · ')}`;
}

/** 두 달 사이 달 수("YYYY-MM" → "YYYY-MM"). */
export function monthDiff(from: string, to: string): number {
  const [fy, fm] = from.split('-').map(Number);
  const [ty, tm] = to.split('-').map(Number);
  return (ty - fy) * 12 + (tm - fm);
}
