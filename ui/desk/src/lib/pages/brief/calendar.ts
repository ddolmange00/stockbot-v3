/**
 * 캘린더 행 표시(순수 함수) — 받은 필드를 이름표·값 문구로 옮기기만 한다(단위 환산·판정 없음).
 */
import type { CalendarRow } from '../../data/briefing';
import { jsonText } from './view';

const hmKst = new Intl.DateTimeFormat('ko-KR', { timeZone: 'Asia/Seoul', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

/** RFC3339 → KST "HH:MM". */
export function kstHm(iso: string): string {
  const p = hmKst.formatToParts(new Date(iso));
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  return `${pick('hour')}:${pick('minute')}`;
}

/** 일정 이름 — 제목 → 이름표 → 코드 → id(있는 첫 값). */
export function calendarTitle(row: CalendarRow): string {
  return row.title ?? row.label ?? row.code ?? row.id;
}

/** 값 + 단위(값·단위 모두 원문). 값이 없으면 null. */
export function withUnit(value: unknown, unit: unknown): string | null {
  if (value === null || value === undefined) return null;
  const u = unit === null || unit === undefined ? '' : ` ${jsonText(unit)}`;
  return `${jsonText(value)}${u}`;
}

/**
 * 해석 한 칸 — 결정론 해석의 코드·수치(무엇이 바뀌었나 · 서프라이즈 · 확인)만 원문으로 잇는다. 규칙 문장(`summary`·`counter_case`)은
 * 서버가 싣지 않는다(§15). 해석이 없거나 세 값이 모두 없으면 null.
 */
export function calendarInterp(row: CalendarRow): string | null {
  const i = row.interpretation;
  if (!i) return null;
  const val = (k: string) => (Object.hasOwn(i, k) && i[k] !== null && i[k] !== undefined ? jsonText(i[k], 80) : null);
  const changed = val('what_changed');
  const surprise = val('surprise');
  const confirmation = val('confirmation');
  const parts = [changed, surprise !== null ? `서프라이즈 ${surprise}` : null, confirmation !== null ? `확인 ${confirmation}` : null].filter(
    (x): x is string => x !== null,
  );
  return parts.length ? parts.join(' · ') : null;
}

/** "예상 → 발표" 한 칸 — 발표값이 있으면 "예상 x → 발표 y", 없으면 예상(설문)만, 둘 다 없으면 "—". nowcast 는 따로(모델 예측). */
export function calendarValue(row: CalendarRow): string {
  const expected = row.expected ? withUnit(row.expected.survey_consensus, row.unit) : null;
  const actual = withUnit(row.actual, row.unit);
  if (actual !== null) return expected !== null ? `${expected} → ${actual}` : `발표 ${actual}`;
  if (expected !== null) return `예상 ${expected}`;
  return '—';
}
