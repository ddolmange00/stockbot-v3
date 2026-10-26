/**
 * 브리핑 화면 계산(순수 함수) — 값을 만들지 않는다. 받은 행을 거르고(시장·날짜), 받은 시각으로 경과·남은 시간을 적고,
 * 구획 상태(§15 state)를 칸 머리 한 줄로 옮길 뿐이다. 순서는 서버 순서 그대로.
 */
import { errorText, NO_REASON, reasonText } from '../../blank';
import { say, term } from '../../glossary';
import type { CalendarRow, EventRow, FlowBoard, Row, SectionState } from '../../data/briefing';
import type { Scalar } from '../../data/guard';
import { cellEntries, cellReason } from '../../data/reason';
import { ago, kstStamp } from '../../format';
import type { BriefMarket } from '../../router.svelte';

export type Tone = 'ok' | 'warn' | 'crit' | 'muted';

/** 칸 머리 한 줄 — 상태 칩(tone) + 문장, 툴팁은 원문 전부. */
export interface ZoneLine {
  tone: Tone;
  text: string;
  tip: string;
}

const HEALTH_TONE: Record<string, Tone> = {
  LIVE: 'ok',
  PARTIAL: 'warn',
  STALE: 'warn',
  PENDING: 'muted',
  EMPTY: 'muted',
  UNSUPPORTED: 'muted',
  BROKEN: 'crit',
};

/**
 * 기준 시각 문구 — "09:58:00 (2분 전)". `EXPORT_CUTOFF` 면 관측 시각이 아니라 생성 시각이라 "생성 …"으로 구분한다. 나이는 as_of 로
 * 화면이 계산. 영문 `as-of` · `export` 는 화면 글자가 아니다(2026-10-26 정민님 폰 점검).
 */
export function asOfText(asOf: string | null, basis: string | null, nowMs: number): string | null {
  if (asOf === null) return null;
  const when = `${kstStamp(asOf, nowMs)} (${ago(asOf, nowMs)})`;
  return basis === 'EXPORT_CUTOFF' ? `생성 ${when}` : when;
}

/** 구획 상태의 as-of 문구 — 시각이 있으면 시각(나이 포함), 날짜뿐이면 "기준일 YYYY-MM-DD"(나이 없음). */
function stateWhen(state: SectionState, nowMs: number): string | null {
  return asOfText(state.as_of, state.as_of_basis, nowMs) ?? (state.as_of_date ? `기준일 ${state.as_of_date}` : null);
}

/**
 * §15 구획 상태 → 칸 머리 한 줄. 상태는 화면 말(glossary)로, 원 코드(health·status·error_code)는 툴팁에, 사유는 그대로 싣는다.
 * `reasonInText = false` = 칸 몸통이 이미 사유 원문을 보이는 칸(B 갭 예보) — 머리 줄은 상태 · as-of 만(사유는 툴팁에 남는다).
 */
export function stateLine(state: SectionState, nowMs: number, reasonInText = true): ZoneLine {
  const tone: Tone = state.health === null ? 'muted' : (HEALTH_TONE[state.health] ?? 'muted');
  const code = state.health ?? state.status;
  // 상태 코드가 없으면 머리 = 서버 사유(없으면 오류 코드, 그것도 없으면 NO_REASON) — 아래에서 사유를 두 번 싣지 않는다.
  const head = code ? say('status', code, code) : reasonText(state.blank_reason ?? (state.error_code ? errorText(null, state.error_code) : null));
  const when = stateWhen(state, nowMs);
  const parts = [head];
  if (when) parts.push(when);
  if (reasonInText && state.blank_reason && tone !== 'ok' && code) parts.push(state.blank_reason);
  const tip = [
    `health ${state.health ?? 'null'}`,
    `status ${state.status ?? 'null'}`,
    state.error_code ? `error_code ${state.error_code}` : null,
    when,
    state.blank_reason,
  ]
    .filter((x): x is string => x !== null)
    .join(' · ');
  return { tone, text: parts.join(' · '), tip };
}

const TONE_RANK: Record<Tone, number> = { crit: 3, warn: 2, ok: 1, muted: 0 };

/**
 * 여러 원천 구획(외부 구획 · 이벤트 원천 · 캘린더 원천) → 칸 머리 한 줄. 화면 글자 = 칸이 주는 말(`extra`)만 — 원천이 하나라도
 * 실시간이 아니면 앞에 "<원천> 지연"(2026-10-26 정민님: "원천 6/9 실시간" 같은 개수는 읽을 수 없는 소음). 원천 개수 · 원천마다 상태 원문 ·
 * 기준 시각 · 사유는 툴팁. 색 = 가장 나쁜 원천(위험 > 주의 > 정상 > 흐림).
 */
export function sourcesLine(sources: readonly (readonly [string, SectionState])[], nowMs: number, extra: string | null = null): ZoneLine {
  // 원천 이름 = 말(구획 이름 사전 — kr_ownership_events → 국장 지분 공시). 사전에 없는 이름은 그대로(이미 말인 이름 · 시험의 a · b).
  const lines = sources.map(([name, s]) => ({ name: sourceWord(name), line: stateLine(s, nowMs), live: s.health === 'LIVE' }));
  const tone = lines.reduce<Tone>((worst, l) => (TONE_RANK[l.line.tone] > TONE_RANK[worst] ? l.line.tone : worst), 'muted');
  const live = lines.filter((l) => l.live).length;
  // 낱말은 색(서버 상태)에서만 — 비어 있음 · 미지원 · 대기 원천은 지연이 아니다. 폰은 툴팁이 없어 탈 난 원천 이름을 앞에 둔다
  // (2026-10-26 정민님 폰 점검: "일부 오류" 만으로는 무엇이 탈 났는지 모른다).
  const bad = lines.filter((l) => l.line.tone === tone).map((l) => l.name);
  const word = tone === 'crit' ? `${bad.join(' · ')} 오류` : tone === 'warn' ? `${bad.join(' · ')} 지연` : null;
  const text = [word, extra].filter((x): x is string => !!x).join(' · ');
  const count = `원천 ${live}/${lines.length} 실시간`;
  return { tone, text, tip: [count, ...lines.map((l) => `${l.name}: ${l.line.text}`)].join(' · ') };
}

/**
 * 원천 구획 이름 → 화면 말(`exportSection` 사전). `say()` 는 쓰지 않는다 — 사전에 없는 코드 모양 이름을 "설명이 아직 없는 값"으로
 * 바꾸므로(원천 이름은 무엇이 탈 났는지 말하는 자리).
 */
function sourceWord(name: string): string {
  const t = term('exportSection', name);
  return t?.known ? t.text : name;
}

/** 구획 상태가 없는 모델(캘린더·이벤트) — 봉투 생성 시각. */
export function generatedLine(generatedAt: string, nowMs: number, extra: string | null = null): ZoneLine {
  const text = `생성 ${kstStamp(generatedAt, nowMs)} (${ago(generatedAt, nowMs)})${extra ? ` · ${extra}` : ''}`;
  return { tone: 'ok', text, tip: text };
}

/** 생산자가 시장을 말하지 않은 행(`market: null`, `markets` 없음). */
function marketUnknown(r: { market: string | null; markets?: readonly string[] }): boolean {
  return r.market === null && (r.markets ?? []).length === 0;
}

/** 국장·미장 밖 시장의 행(예: 달력의 `EUR` — ECB 금리 결정). */
function otherMarket(r: { market: string | null }): boolean {
  return r.market !== null && r.market !== 'KR' && r.market !== 'US';
}

/**
 * [국장·미장] 거르기 — 행의 `market`, 또는 생산자가 선언한 `markets`(§24 인물 = 발신처 등록부 — 두 시장이면 두 탭 모두)로만.
 * 화면이 시장을 추측하지 않는다. 통합 탭이 없어진 뒤(2026-10-12) 숨길 곳이 없는 두 종류는 두 탭 모두에 싣는다:
 * 시장을 말하지 않은 행(그 수를 [`unknownMarketNote`] 로 밝힌다)과 국장·미장 밖 시장의 행(행의 시장 표기 그대로 — 해외 지표).
 */
export function byMarket<T extends { market: string | null; markets?: readonly string[] }>(rows: readonly T[], market: BriefMarket): T[] {
  return rows.filter((r) => r.market === market || (r.markets ?? []).includes(market) || marketUnknown(r) || otherMarket(r));
}

/** 이 탭에 실린 "시장 미상" 행 수(§15 화면 규칙(검수 반영) — 소리 없이 섞지 않는다). */
export function unknownMarketCount<T extends { market: string | null; markets?: readonly string[] }>(rows: readonly T[]): number {
  return rows.filter(marketUnknown).length;
}

/** "시장 값 없는 행 〈n〉건 — 두 탭 모두에 실림"(n = 0 이면 null). */
export function unknownMarketNote(n: number): string | null {
  return n > 0 ? `시장 값 없는 행 ${n}건 — 두 탭 모두에 실림` : null;
}

/**
 * 레인 한 줄(G 칸) — 개수를 아는 레인은 "레인 n", 모르는 레인(null)은 0 이 아니라 "레인 —(생산자 status · 빠진 능력)".
 * `unknown` = 개수를 모르는 레인 수.
 */
export function laneSummary(
  counts: readonly (readonly [string, number | null])[] | null,
  status: readonly (readonly [string, { status: string | null; missing_capability: string | null }])[] | null,
): { text: string; unknown: number } {
  if (counts === null) return { text: '레인 개수 없음', unknown: 0 };
  const declared = new Map(status ?? []);
  let unknown = 0;
  const rank = (lane: string) => {
    const i = LANE_ORDER.indexOf(lane);
    return i === -1 ? LANE_ORDER.length : i;
  };
  const parts = [...counts]
    .sort((a, b) => rank(a[0]) - rank(b[0]))
    .map(([lane, n]) => {
      const name = say('lane', lane, lane);
      if (n !== null) return `${name} ${intFmt.format(n)}`;
      unknown += 1;
      const s = declared.get(lane);
      const why = [s?.status ? say('status', s.status) : null, s?.missing_capability ?? null].filter(Boolean).join(' · ');
      return `${name} —${why ? `(${why})` : `(${NO_REASON})`}`;
    });
  return { text: parts.length ? parts.join(' · ') : '레인 0개', unknown };
}

/** 레인 순서 = 시나리오가 지나가는 차례(요청 → 관찰 → 진입 준비 → 진입), 그 뒤 종결 레인. 표에 없는 레인은 맨 뒤. */
const LANE_ORDER: readonly string[] = ['REQUESTED', 'WATCHING', 'WATCH', 'READY', 'ENTERED', 'EXPIRED', 'INVALIDATED', 'REJECTED'];

/** as_of 근거 이름표 — 서버 어휘(§15)를 화면 말로(glossary 'basis'). 모르는 값은 원문 그대로. */
export function basisLabel(basis: string | null): string | null {
  return basis === null ? null : say('basis', basis, basis);
}

/** "YYYY-MM-DD" + n일(달력 계산 — 거래일 판정 아님). */
export function addDays(day: string, n: number): string {
  const ms = Date.parse(`${day}T00:00:00Z`) + n * 86_400_000;
  return new Date(ms).toISOString().slice(0, 10);
}

/**
 * 캘린더 달력(2026-09-24 대표님 "일정은 날짜 카드가 아니라 달력으로") — `month` = "YYYY-MM". 그 달의 날짜 전부(날짜 순).
 */
export function monthDates(month: string): string[] {
  const [y, m] = month.split('-').map(Number);
  const count = new Date(Date.UTC(y, m, 0)).getUTCDate();
  return Array.from({ length: count }, (_, i) => `${month}-${String(i + 1).padStart(2, '0')}`);
}

/** 달력 격자(일요일 시작, 7열) — 1일 앞과 말일 뒤의 빈 칸은 null. 줄 수는 그 달에 맞춘다(4~6줄). */
export function monthGrid(month: string): (string | null)[] {
  const dates = monthDates(month);
  const lead = new Date(`${dates[0]}T00:00:00Z`).getUTCDay();
  const cells: (string | null)[] = [...Array.from({ length: lead }, () => null), ...dates];
  while (cells.length % 7 !== 0) cells.push(null);
  return cells;
}

/** "YYYY-MM" 에서 n 달 옮긴 달. */
export function shiftMonth(month: string, n: number): string {
  const [y, m] = month.split('-').map(Number);
  const d = new Date(Date.UTC(y, m - 1 + n, 1));
  return `${d.getUTCFullYear()}-${String(d.getUTCMonth() + 1).padStart(2, '0')}`;
}

/** 보이는 날짜 밖 행 수 — 날짜가 그 목록(보이는 달)에 없거나 날짜가 없는 행. */
export function outsideDays(rows: readonly { date: string | null }[], days: readonly string[]): number {
  const inside = new Set(days);
  return rows.filter((r) => r.date === null || !inside.has(r.date)).length;
}

export const WEEKDAYS = ['일', '월', '화', '수', '목', '금', '토'] as const;

/** "09.24" · "목" — 날짜 이름표의 두 부분(시각 변환 없음). 좁은 칸은 두 줄로 쓴다. */
export function dayParts(day: string): { md: string; wd: string } {
  const w = new Date(`${day}T00:00:00Z`).getUTCDay();
  return { md: `${day.slice(5, 7)}.${day.slice(8, 10)}`, wd: WEEKDAYS[w] ?? '' };
}

/** "09.24 (목)" — 날짜 이름표(시각 변환 없음). */
export function dayLabel(day: string): string {
  const p = dayParts(day);
  return `${p.md} (${p.wd})`;
}

/** 날짜별 건수(받은 날짜 순서대로). */
export function countByDate(rows: readonly CalendarRow[], days: readonly string[]): number[] {
  return days.map((d) => rows.filter((r) => r.date === d).length);
}

/** 오늘 일정(서버 순서 그대로 · 날짜 = today_kst). */
export function todayRows(rows: readonly CalendarRow[], today: string): CalendarRow[] {
  return rows.filter((r) => r.date === today);
}

/** 다음 발표 — 발표 시각이 지금 뒤인 첫 행(서버가 `at` 순으로 정렬해 준 그대로). 시각 없는 행은 셀 수 없다. */
export function nextRelease(rows: readonly CalendarRow[], nowMs: number): { row: CalendarRow; at: string } | null {
  for (const row of rows) if (row.at !== null && Date.parse(row.at) > nowMs) return { row, at: row.at };
  return null;
}

/** 남은 시간 "2시간 5분" · "12분 34초" · "45초". 지난 시각은 "지남". */
export function remaining(atIso: string, nowMs: number): string {
  const sec = Math.floor((Date.parse(atIso) - nowMs) / 1000);
  if (sec <= 0) return '지남';
  if (sec < 60) return `${sec}초`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}분 ${sec % 60}초`;
  const hr = Math.floor(min / 60);
  return `${hr}시간 ${min % 60}분`;
}

/** 핵심 5 — 서버가 고른 id 순서 그대로 행으로(시장 거르기만). */
export function topRows(items: readonly EventRow[], top5: readonly string[], market: BriefMarket): EventRow[] {
  const byId = new Map(items.map((e) => [e.id, e]));
  return byMarket(
    top5.map((id) => byId.get(id)).filter((e): e is EventRow => e !== undefined),
    market,
  );
}

/** 형식 미정 행의 값 한 칸(원문). */
export function scalarText(value: Scalar | undefined): string {
  if (value === undefined || value === null) return '—';
  if (typeof value === 'boolean') return value ? 'true' : 'false';
  return String(value);
}

/** 형식 미정 JSON 값의 원문 한 줄 — 원시 값은 그대로, 객체·목록은 JSON 문자열(길면 자름). */
export function jsonText(value: unknown, max = 400): string {
  if (value === null || value === undefined) return '—';
  if (typeof value === 'string') return value;
  if (typeof value === 'number' || typeof value === 'boolean') return String(value);
  const s = JSON.stringify(value) ?? String(value);
  return s.length > max ? `${s.slice(0, max)}…` : s;
}

/** 형식 미정 행에서 이름으로 원시 값 하나(없으면 undefined). */
export function field(row: Row, key: string): Scalar | undefined {
  return Object.hasOwn(row, key) ? row[key] : undefined;
}

/** 숫자면 숫자, 아니면 null(문자열 숫자를 수로 바꾸지 않는다). */
export function numberField(row: Row, key: string): number | null {
  const v = field(row, key);
  return typeof v === 'number' ? v : null;
}

/** 문자열이면 문자열, 아니면 null. */
export function textField(row: Readonly<Record<string, unknown>>, key: string): string | null {
  const v = Object.hasOwn(row, key) ? row[key] : undefined;
  return typeof v === 'string' ? v : null;
}

/** 형식 미정 객체를 "키 값 · 키 값" 한 줄로(값은 원문 JSON). */
export function entriesText(o: Readonly<Record<string, unknown>>, max = 120): string {
  return cellEntries(o)
    .map(([k, v]) => {
      const why = v === null ? cellReason(o, k) : null;
      return why === null ? `${k} ${jsonText(v, max)}` : `${k} — (${why})`;
    })
    .join(' · ');
}

const intFmt = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });
const signOf = (v: number) => (v > 0 ? '+' : v < 0 ? '−' : '');

const twoFmt = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });

/**
 * 원 단위 금액 → 억·조 표기(자리만 옮김, 값은 그대로): 1조 이상 = "−27.14조"(소수 둘째 자리까지) · 1억 이상 = "−9,717억"(억 단위 반올림,
 * 시장 수급 기사 관례) · 1억 미만 = "−0.25억"(소수 둘째 자리 = 백만원 — "−0억"으로 사라지지 않게) · 0(또는 반올림해 0) = 부호 없는 "0억".
 */
export function krw100m(value: number): string {
  const a = Math.abs(value);
  if (a >= 1e12) return `${signOf(value)}${twoFmt.format(a / 1e12)}조`;
  if (a >= 1e8) return `${signOf(value)}${intFmt.format(a / 1e8)}억`;
  const small = twoFmt.format(a / 1e8);
  return small === '0' ? '0억' : `${signOf(value)}${small}억`;
}

/** 누적 칸 표기 상태 — ok = 검증된 단위로 표기 · unverified = 단위는 있으나 규모 미검증 · unknown = 단위 없음·표기 규칙 없는 값. */
export type CumState = 'ok' | 'unverified' | 'unknown';

export interface CumCell {
  /** 표 칸 글자(칸 폭 84px 에 맞게). */
  text: string;
  /** 줄이지 않은 값(툴팁). */
  exact: string;
  state: CumState;
}

/**
 * 보드 순매수 금액 합 칸(ui.sector_flow.v1 flows.boards[].foreign_cum5_krw · foreign_cum20_krw · institution_*) — 서버 `unit` ·
 * `unit_verified` 로만 표기한다(§15 flows): 검증된 KRW = 억·조(krw100m, 정확한 원 값은 툴팁) · 검증 전 KRW = 숫자 그대로("억" 없이,
 * 2026-09-24 "−0억" 결함) · 그 밖의 단위 = 숫자 그대로.
 */
export function flowCum(value: number, unit: string | null, verified: boolean | null): CumCell {
  const raw = `${signOf(value)}${intFmt.format(Math.abs(value))}`;
  if (unit !== 'KRW') return { text: raw, exact: raw, state: 'unknown' };
  if (verified !== true) return { text: raw, exact: raw, state: 'unverified' };
  return { text: krw100m(value), exact: `${raw}원`, state: 'ok' };
}

/** 수급 표 아래 단위 알림 한 줄. */
export interface FlowUnitNote {
  state: Exclude<CumState, 'ok'>;
  /** 알림이 걸린 보드("KOSPI · KOSDAQ"). */
  boards: string;
  /** 서버 사유 원문(보드마다 다르면 이어서). */
  reason: string;
}

/**
 * 수급 표 아래 단위 알림 — 금액 단위 검증 전(unverified) = "단위 미확인" · 단위 없음(unknown) = "단위 없음", 사유 = 서버 칸 사유 · 보드 행
 * `blank_reason`. 검증된 보드, 그리고 금액이 하나도 없는 보드(시장 합계 없음 · 단위 거부 — 칸마다 사유가 있고 "숫자 그대로" 보일 숫자가
 * 없다)는 알림 없음.
 */
export function flowUnitNotes(boards: readonly FlowBoard[]): FlowUnitNote[] {
  const notes: FlowUnitNote[] = [];
  for (const state of ['unverified', 'unknown'] as const) {
    const hit = boards.filter(
      (b) => flowCum(0, b.unit, b.unit_verified).state === state && (b.foreign_cum5_krw !== null || b.foreign_cum20_krw !== null),
    );
    if (!hit.length) continue;
    const why = hit.map((b) => b.cell_reasons.unit_basis ?? b.blank_reason ?? (b.unit !== 'KRW' && b.unit ? `표기 규칙 없는 단위 ${b.unit}` : '서버 사유 없음'));
    notes.push({ state, boards: hit.map((b) => b.board).join(' · '), reason: [...new Set(why)].join(' · ') });
  }
  return notes;
}

/** 시장 투자자 수급 행의 백만원 금액(서버 `value_unit` = KRW_MILLION, 검증됨) → 억·조 표기. */
export function krwMillion(value: number): string {
  return krw100m(value * 1e6);
}

/** 천주 단위 순매수 수량(서버 `qty_unit` = THOUSAND_SHARES) → "−16,318천주". */
export function kshares(value: number): string {
  return `${signOf(value)}${intFmt.format(Math.abs(value))}천주`;
}

/** 0~1 비율 → "89.3%"(P-07 수급 행의 coverage — 생산자 sector_flow.py 의 covered_count / symbol_count). */
export function ratioPct(value: number): string {
  return `${(value * 100).toFixed(1)}%`;
}
