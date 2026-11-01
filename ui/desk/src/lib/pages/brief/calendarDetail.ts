/**
 * 캘린더 상세(DESK-1101 §5-3, 시안 B "목록 옆 상세") — 실제 · 이전 · 예상 · 이전 대비 네 칸과 지난 발표 막대의 배치. 값은 서버 그대로
 * (달력 행 · `ui.calendar_reading.v1` 의 `versus` · `history`) — 이전 대비는 서버가 뺀 값이고, 화면은 단위 표기 · 막대 높이만 정한다.
 */
import type { CalendarHistory, CalendarReadingData, CalendarRelease, CalendarRow } from '../../data/briefing';
import { say } from '../../glossary';
import { kstStamp } from '../../format';
import { withUnit } from './calendar';
import { dayLabel, jsonText } from './view';

export interface DetailFact {
  key: 'actual' | 'previous' | 'expected' | 'change';
  label: string;
  /** 값(단위 포함 화면 말) — 없으면 null, 까닭은 `why`. */
  value: string | null;
  why: string | null;
  /** 아래 작은 한 줄(기준 · 출처 · 시각). */
  sub: string | null;
  tone: 'up' | 'down' | null;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);
const text = (v: unknown): string | null => (typeof v === 'string' && v.trim() !== '' ? v : null);
const unitText = (unit: unknown) => (unit === null || unit === undefined ? '' : ` ${jsonText(unit)}`);
const signed = (v: number, unit: unknown) => `${v > 0 ? '+' : v < 0 ? '−' : ''}${jsonText(Math.abs(v))}${unitText(unit)}`;
/** 값 + 단위 — 수는 음수 기호를 이전 대비 칸과 같은 '−' 로(원문 문자열 값은 그대로). 없으면 null. */
const shown = (v: unknown, unit: unknown): string | null =>
  typeof v === 'number' ? `${v < 0 ? '−' : ''}${jsonText(Math.abs(v))}${unitText(unit)}` : withUnit(v, unit);

/** 네 칸 — 실제(+ 예상과의 결과 말) · 이전(기준 이름) · 예상(설문 · 출처, 없으면 서버 사유) · 이전 대비(서버 계산). */
export function detailFacts(row: CalendarRow, read: CalendarReadingData | null, nowMs: number): DetailFact[] {
  const unit = row.unit ?? read?.history?.unit ?? null;
  const v = read?.versus ?? null;
  const released = row.released_at ?? null;
  const due = row.at ? Date.parse(row.at) : null;
  const before = withUnit(row.actual, unit) === null && due !== null && due > nowMs;
  const changed = isObj(row.interpretation) && typeof row.interpretation.what_changed === 'string' ? say('whatChanged', row.interpretation.what_changed, '') : '';

  const actual: DetailFact = {
    key: 'actual',
    label: '실제',
    value: shown(row.actual, unit),
    why: before ? '발표 전' : (v?.actual_blank_reason ?? '발표값 아직 없음'),
    sub: [changed || null, released ? `${kstStamp(released, nowMs)} 발표` : null].filter((x): x is string => !!x).join(' · ') || null,
    tone: null,
  };

  // 이전 = 서버 versus(원천 이전값, 없으면 직전 발표 실제치) — 이전 서버(versus 없음)면 행의 원천 이전값만.
  const own = row.previous ? shown(row.previous.value, unit) : null;
  const revised = row.previous ? shown(row.previous.revised, unit) : null;
  const initial = row.previous ? shown(row.previous.initial, unit) : null;
  const priorDay = v?.prior_release?.date ? dayLabel(v.prior_release.date) : null;
  const previous: DetailFact = {
    key: 'previous',
    label: '이전',
    value: v ? (v.previous === null ? null : shown(v.previous, unit)) : own,
    why: v?.previous_blank_reason ?? '이전 값 없음',
    sub:
      v?.previous_basis === 'PRIOR_RELEASE'
        ? `직전 발표 실제치${priorDay ? ` · ${priorDay}` : ''}`
        : [v?.previous_basis === 'SOURCE_PREVIOUS' || (!v && own) ? '이번 발표 자료의 이전값' : null, initial ? `최초 ${initial}` : null, revised ? `수정 ${revised}` : null]
            .filter((x): x is string => !!x)
            .join(' · ') || null,
    tone: null,
  };

  const survey = row.expected ? shown(row.expected.survey_consensus, unit) : null;
  const src = row.expectation_source ?? null;
  const sourceLabel = text(src?.survey_source_label) ?? (typeof row.expected?.consensus_source === 'string' ? say('quality', row.expected.consensus_source, row.expected.consensus_source) : null);
  const expected: DetailFact = {
    key: 'expected',
    label: '예상',
    value: survey,
    why: text(src?.reason) ?? row.expected?.survey_consensus_blank_reason ?? '설문 예상치 원천 없음',
    sub: survey ? sourceLabel : null,
    tone: null,
  };

  const change: DetailFact = {
    key: 'change',
    label: '이전 대비',
    value: v?.change != null ? signed(v.change, unit) : null,
    why: v ? (v.change_blank_reason ?? '이전 대비 없음') : '이 서버 판이 이전 대비를 싣지 않음',
    sub: v?.change != null ? (v.previous_basis === 'PRIOR_RELEASE' ? '직전 발표 대비' : '이번 발표 자료의 이전값 대비') : null,
    tone: v?.change == null || v.change === 0 ? null : v.change > 0 ? 'up' : 'down',
  };

  return [actual, previous, expected, change];
}

export interface HistoryCol {
  id: string;
  date: string | null;
  value: number;
  /** 0 선 위(양수) · 아래(음수) 칸 안의 높이 0–1 — 그쪽이 아니면 null. */
  upH: number | null;
  downH: number | null;
  /** 이번 행의 발표. */
  current: boolean;
  /** 가로 축 이름표(일부 열만 — 이번 발표는 늘). */
  label: string | null;
}

export interface HistoryBars {
  cols: HistoryCol[];
  /** 0 선 위 · 아래 칸의 비율(합 1) — 모두 양수면 아래 0. */
  pos: number;
  neg: number;
  /** 보인 회수 · 서버가 실은 전체 회수(보인 것이 최근 쪽). */
  shown: number;
  total: number;
}

/** 지난 발표 막대 — 최근 `max` 회(서버 순서 = 날짜순), 0 선 기준 위 · 아래, 이번 발표 강조. 발표가 없으면 null. */
export function historyBars(history: CalendarHistory | null, currentId: string, max = 36): HistoryBars | null {
  const rows: readonly CalendarRelease[] = history?.rows ?? [];
  if (rows.length === 0) return null;
  const shownRows = rows.slice(-max);
  const values = shownRows.map((r) => r.actual);
  const hi = Math.max(0, ...values);
  const lo = Math.min(0, ...values);
  const span = hi - lo || 1;
  const n = shownRows.length;
  const every = Math.max(1, Math.ceil(n / 8));
  const at = shownRows.findIndex((r) => r.id === currentId);
  const cols = shownRows.map((r, i): HistoryCol => {
    const near = at >= 0 && i !== at && Math.abs(i - at) * 2 < every;
    const label = r.date && (i === at || (i % every === 0 && !near)) ? `${r.date.slice(2, 4)}.${r.date.slice(5, 7)}` : null;
    return {
      id: r.id,
      date: r.date,
      value: r.actual,
      upH: r.actual > 0 && hi > 0 ? r.actual / hi : null,
      downH: r.actual < 0 && lo < 0 ? r.actual / lo : null,
      current: i === at,
      label,
    };
  });
  return { cols, pos: hi / span, neg: lo < 0 ? -lo / span : 0, shown: n, total: rows.length };
}
