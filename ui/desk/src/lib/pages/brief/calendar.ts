/**
 * 캘린더 행 표시(순수 함수) — 받은 필드를 이름표·값 문구로 옮기기만 한다(단위 환산·판정 없음).
 */
import type { CalendarRow } from '../../data/briefing';
import { say, term, type Domain } from '../../glossary';
import { cellReason, reasonOf } from '../../data/reason';
import { jsonText } from './view';

const hmKst = new Intl.DateTimeFormat('ko-KR', { timeZone: 'Asia/Seoul', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });

/** RFC3339 → KST "HH:MM". */
export function kstHm(iso: string): string {
  const p = hmKst.formatToParts(new Date(iso));
  const pick = (t: Intl.DateTimeFormatPartTypes) => p.find((x) => x.type === t)?.value ?? '';
  return `${pick('hour')}:${pick('minute')}`;
}

/**
 * 일정 이름 — 제목 → 이름표 → 지표 코드의 사전 이름(macroIndicator — 설명 앞 이름만, 2026-10-25 화면에 DURABLE_GOODS 같은 코드가 보이던 것)
 * → 코드 → id(있는 첫 값).
 */
export function calendarTitle(row: CalendarRow): string {
  // 미국 인구조사국 행은 제목 칸에 지표 코드를 그대로 싣는다(title = code = "DURABLE_GOODS", 10-25 실측) — 그때는 사전 이름으로.
  const titleIsCode = row.title !== null && row.title === row.code;
  if (row.title && !titleIsCode) return row.title;
  if (row.label) return row.label;
  if (row.code) {
    const t = term('macroIndicator', row.code);
    if (t?.known) return t.text.split(' — ')[0];
    return row.code;
  }
  return row.id;
}

/**
 * 팝업 제목 — 해외 지표는 나라를 이름 앞에(2026-11-01 정민님: "국내총생산 · 미국"이 한국 지표처럼 읽혔다 → "미국 GDP(국내총생산)").
 * 목록 줄은 나라를 따로 적으므로 `calendarTitle` 그대로 쓴다.
 */
export function calendarTitleWithRegion(row: CalendarRow): string {
  const base = calendarTitle(row);
  if (row.kind !== 'MACRO' || row.market === 'KR') return base;
  const region = term('calendarRegion', row.market);
  return region?.known && !base.startsWith(region.text) ? `${region.text} ${base}` : base;
}

/** 값 + 단위(값·단위 모두 원문). 값이 없으면 null. */
export function withUnit(value: unknown, unit: unknown): string | null {
  if (value === null || value === undefined) return null;
  const u = unit === null || unit === undefined ? '' : ` ${jsonText(unit)}`;
  return `${jsonText(value)}${u}`;
}

/** 결정론 해석 키 → 이름표와 코드 사전(2026-09-27 대표님 "원 코드 말고 한국어로" — 코드 원문은 툴팁). */
export const CAL_INTERP: readonly (readonly [key: string, label: string, domain: Domain | null])[] = [
  ['what_changed', '무엇이 바뀌었나', 'whatChanged'],
  ['surprise', '예상과의 차', null],
  ['revision', '이전값 수정', null],
  ['confirmation', '시장 반응 판정', 'confirmation'],
  ['reaction_quality', '반응 관측', 'reaction'],
  ['policy_version', '해석 규칙', 'policyVersion'],
];

/** 해석 값 한 칸 — 코드면 사전 말(없으면 원문), 수는 그대로, 없으면 "—". */
export function interpValue(value: unknown, domain: Domain | null): string {
  if (value === null || value === undefined) return '—';
  if (typeof value === 'string' && domain) return say(domain, value, value);
  return jsonText(value, 80);
}

/**
 * 해석 한 칸 — 결정론 해석(무엇이 바뀌었나 · 예상과의 차 · 반응 판정)을 사전 말로 잇는다. 규칙 문장(`summary`·`counter_case`)은
 * 서버가 싣지 않는다(§15). 해석이 없거나 세 값이 모두 없으면 null.
 */
export function calendarInterp(row: CalendarRow): string | null {
  const i = row.interpretation;
  if (!i) return null;
  const has = (k: string) => Object.hasOwn(i, k) && i[k] !== null && i[k] !== undefined;
  const changed = has('what_changed') ? interpValue(i.what_changed, 'whatChanged') : null;
  const surprise = has('surprise') ? interpValue(i.surprise, null) : null;
  const confirmation = has('confirmation') ? interpValue(i.confirmation, 'confirmation') : null;
  const parts = [changed, surprise !== null ? `예상과의 차 ${surprise}` : null, confirmation].filter(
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

/** 발표 뒤 반응 표(P-06 — 2026-09-27 대표님 "JSON 말고 작은 표 + 대리 지표 설명은 각주"). */
export interface ReactionTable {
  /** 창(분) — 서버 `windows_min` 순. */
  windows: number[];
  rows: { axis: string; label: string; cells: (number | null)[]; gap: string | null }[];
  /** 축마다 생산자 근거 문장(대리 지표 설명) — 표 아래 각주. */
  notes: { axis: string; label: string; text: string }[];
  statusLabel?: string | null;
  verificationLimit?: string | null;
  capturedAt?: string | null;
}

const isObj = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

/** Prefer the producer's validated projection; raw timeline values never fill rejected cells. */
export function releaseReactionTable(reading: CalendarRow['release_reading']): ReactionTable | null {
  if (!reading || !isObj(reading.reaction_validation)) return null;
  const proof = reading.reaction_validation;
  const source = Array.isArray(reading.reactions) ? reading.reactions.filter(isObj) : [];
  const windows = [...new Set(source.flatMap((row) => Array.isArray(row.windows)
    ? row.windows.filter(isObj).map((point) => point.minutes).filter((v): v is number => typeof v === 'number' && Number.isInteger(v) && v > 0) : []))];
  const rows = source.filter((row) => typeof row.axis === 'string').map((row) => {
    const points = Array.isArray(row.windows) ? row.windows.filter(isObj) : [];
    const gaps = points.map((point) => point.reason_label).filter((v): v is string => typeof v === 'string' && v.length > 0);
    if (typeof row.gap === 'string') gaps.push(row.gap);
    return {
      axis: row.axis as string,
      label: typeof row.label === 'string' ? row.label : say('reactionAxis', row.axis as string, row.axis as string),
      cells: windows.map((minutes) => {
        const value = points.find((point) => point.minutes === minutes)?.change_pct;
        return typeof value === 'number' && Number.isFinite(value) ? value : null;
      }),
      gap: gaps.length ? [...new Set(gaps)].join(' · ') : null,
    };
  });
  const notes = source.filter((row) => typeof row.basis === 'string' && typeof row.axis === 'string')
    .map((row) => ({ axis: row.axis as string,
      label: typeof row.label === 'string' ? row.label : say('reactionAxis', row.axis as string, row.axis as string),
      text: typeof row.source_note === 'string' ? `${row.basis as string} · ${row.source_note}` : (row.basis as string) }));
  return { windows, rows, notes,
    statusLabel: typeof proof.status_label === 'string' ? proof.status_label : null,
    verificationLimit: typeof proof.verification_limit === 'string' ? proof.verification_limit : null,
    capturedAt: typeof proof.reaction_captured_at_utc === 'string' ? proof.reaction_captured_at_utc : null };
}

/**
 * `reaction{windows_min, timeline{축:{창:변화율%}}, basis{축:문장}, gaps{축:사유}}` → 표. 축 순서 = timeline 키 순서(서버 그대로),
 * timeline 에 없고 gaps 에만 있는 축도 행으로(값 "—" + 사유). 모양이 다르면 null(호출 쪽이 구조 렌더러로 원문을 보인다).
 */
export function reactionTable(reaction: CalendarRow['reaction']): ReactionTable | null {
  if (!reaction) return null;
  const windows = Array.isArray(reaction.windows_min) ? reaction.windows_min.filter((w): w is number => typeof w === 'number') : [];
  const timeline = isObj(reaction.timeline) ? reaction.timeline : null;
  const gaps = isObj(reaction.gaps) ? reaction.gaps : {};
  const basis = isObj(reaction.basis) ? reaction.basis : {};
  if (!windows.length || (timeline === null && reaction.timeline !== null && reaction.timeline !== undefined)) return null;
  const axes = [...Object.keys(timeline ?? {}), ...Object.keys(gaps).filter((a) => !timeline || !Object.hasOwn(timeline, a))];
  const label = (axis: string) => say('reactionAxis', axis, axis);
  const rows = axes.map((axis) => {
    const series = timeline && isObj(timeline[axis]) ? (timeline[axis] as Record<string, unknown>) : {};
    const cells = windows.map((w) => {
      const v = series[String(w)];
      return typeof v === 'number' && Number.isFinite(v) ? v : null;
    });
    const g = gaps[axis];
    return { axis, label: label(axis), cells, gap: g === null || g === undefined ? null : jsonText(g, 160) };
  });
  const notes = Object.entries(basis)
    .filter((e): e is [string, string] => typeof e[1] === 'string' && e[1].length > 0)
    .map(([axis, text]) => ({ axis, label: label(axis), text }));
  return { windows, rows, notes };
}

/** 반응 칸 글자 — 부호 있는 변화율(%, 소수 둘째 자리). 값이 없으면 "—". */
export function reactionCell(v: number | null): string {
  if (v === null) return '—';
  const sign = v > 0 ? '+' : v < 0 ? '−' : '';
  return `${sign}${Math.abs(v).toFixed(2)}%`;
}

/**
 * 매출 컨센서스 — 국장 원(조 · 억), 미장 달러($B · $M). 서버 값 그대로를 단위로만 접는다(반올림 표시, 값은 바꾸지 않음).
 */
export function revenueWords(v: number, market: string | null | undefined): string {
  const abs = Math.abs(v);
  if (market === 'KR') {
    if (abs >= 1e12) return `${(v / 1e12).toFixed(2)}조 원`;
    if (abs >= 1e8) return `${Math.round(v / 1e8).toLocaleString('ko-KR')}억 원`;
    return `${v.toLocaleString('ko-KR')}원`;
  }
  if (abs >= 1e9) return `$${(v / 1e9).toFixed(2)}B`;
  if (abs >= 1e6) return `$${(v / 1e6).toFixed(1)}M`;
  return `$${v.toLocaleString('en-US')}`;
}

/** 실적 행 원문(`earnings{…}`) → 이름표·값 줄(사전 말, 값 없는 칸은 "—"). 키 순서는 서버 그대로. `market` = 행의 시장(매출 단위). */
export function earningsEntries(
  e: Readonly<Record<string, unknown>>,
  market?: string | null,
): { key: string; label: string; value: string; why: string | null }[] {
  const code = (domain: Domain, v: unknown) => (typeof v === 'string' ? say(domain, v, v) : jsonText(v));
  // SB-52: 칸의 빈 사유(`<칸>_blank_reason`)는 따로 행이 아니라 그 칸의 "—" 옆에 붙는다(value.ts reasonOf).
  const keys = new Set(Object.keys(e));
  // 서버의 `hour_ko` 는 `hour` 의 한국어 — `hour` 가 있으면 같은 칸을 두 번 보이지 않는다.
  const shown = Object.entries(e).filter(([key]) => reasonOf(key, keys) === null && !(key === 'hour_ko' && keys.has('hour')));
  return shown.map(([key, v]) => {
    let value: string;
    const why = v === null || v === undefined ? cellReason(e, key) : null;
    if (v === null || v === undefined) value = '—';
    else if (key === 'basis') value = code('earningsBasis', v);
    else if (key === 'hour') value = code('earningsHour', v);
    else if (key === 'source') value = code('earningsSource', v);
    else if (key === 'revenue_estimate' && typeof v === 'number' && Number.isFinite(v)) value = revenueWords(v, market);
    else if (key === 'eps_yoy_status') value = code('eps', v);
    else if (key === 'eps_yoy_reason') value = code('epsReason', v);
    else if (typeof v === 'boolean') value = v ? '예' : '아니오';
    else value = jsonText(v, 120);
    return { key, label: say('earningsKey', key, key), value, why };
  });
}
