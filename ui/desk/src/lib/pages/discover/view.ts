/**
 * 시장 후보(§17) 화면 부품의 순수 함수 — 가상 스크롤 창 계산 · 러너 후보 목록 거르기 · 등급·화면 칸 · 발견 태그 묶기 · 표시 글자 ·
 * P-09 비교 바구니.
 * 값을 만들지 않는다: 거르기는 서버 행을 빼기만 하고(서버 순서 그대로), 등급·검색식·태그는 러너가 다시 적은 문서를 사전 말로 옮긴다.
 */
import type { DiscoverMarket } from '../../data/discover';
import type { CandidateGrade, RsFacts, ScreenFacts, ScreenerReading, SectorFacts } from '../../data/candidateGrade';
import type { CandidateTags, RunnerCandidateRow } from '../../data/runtime';
import { kstDay } from '../../format';
import { say } from '../../glossary';
import { NO_REASON } from '../../blank';
import { parseReasonText, reasonTerm } from '../../reasons.svelte';
import { moneyText } from '../analysis/view';

// ─────────────────────────────── 가상 스크롤 ───────────────────────────────

export interface VirtualWindow {
  /** 그릴 첫 행(포함). */
  start: number;
  /** 그릴 마지막 행 다음(제외). */
  end: number;
  /** 첫 그릴 행의 위쪽 오프셋(px). */
  offset: number;
  /** 전체 높이(px). */
  total: number;
}

/**
 * 고정 행 높이 가상 스크롤 — 보이는 행 + 위아래 `overscan` 행만 그린다(200행 → DOM ≈ 30행, §13 단계 4 "16ms 이내").
 * 스크롤 위치가 범위를 벗어나도(탄성 스크롤·행 수 감소) 창은 목록 안에 머문다.
 */
export function virtualWindow(scrollTop: number, viewport: number, rowHeight: number, count: number, overscan: number): VirtualWindow {
  const total = Math.max(0, count) * rowHeight;
  if (count <= 0 || rowHeight <= 0) return { start: 0, end: 0, offset: 0, total };
  const top = Math.min(Math.max(0, scrollTop), Math.max(0, total - Math.max(0, viewport)));
  const first = Math.floor(top / rowHeight);
  const visible = Math.ceil(Math.max(0, viewport) / rowHeight) + 1;
  const start = Math.max(0, first - overscan);
  const end = Math.min(count, first + visible + overscan);
  return { start, end, offset: start * rowHeight, total };
}

/** 행 `index` 가 보이도록 하는 scrollTop(이미 보이면 그대로). */
export function scrollToRow(scrollTop: number, viewport: number, rowHeight: number, index: number): number {
  const top = index * rowHeight;
  const bottom = top + rowHeight;
  if (top < scrollTop) return top;
  if (bottom > scrollTop + viewport) return bottom - viewport;
  return scrollTop;
}

// ─────────────────────────────── 등급·화면 칸 ───────────────────────────────

/** 등급 규칙이 없는 패키지의 거르기 값(화면 전용 열쇠 — 글자로는 나오지 않는다). */
export const NO_GRADING_RULE = '∅RULE';
/** 키가 없는 옛 응답의 거르기 값. */
const NO_DOCUMENT = '∅DOC';
/** 진입 등급 밖 카드(서버가 C · D 글자를 싣지 않음 — 2026-10-26, `bot.rs` card_grade): 원인 키 없이 문장 사유만 온다. */
const OUTSIDE_ENTRY = '∅ENTRY';

/** 거르기 열쇠 — 등급 글자 · 등급 규칙 없음 · 문서 없음의 원인 코드(원인이 없으면 서버 사유 문장 자리). */
export function gradeKey(g: CandidateGrade | null): string {
  if (g === null) return NO_DOCUMENT;
  if (g.kind === 'graded' || g.kind === 'card') return g.grade;
  if (g.kind === 'screen') return NO_GRADING_RULE;
  if (g.cause) return g.cause.code;
  return g.blank_reason?.includes('진입 등급') ? OUTSIDE_ENTRY : NO_DOCUMENT;
}

/** 등급 문서가 없는 까닭 한 줄 — 레지스트리 원인(사전 말), 원인 키가 없는 옛 응답은 서버 문장. */
export function gradeAbsentText(g: Extract<CandidateGrade, { kind: 'absent' }>): { text: string; tip: string | null } {
  if (g.cause) {
    const t = reasonTerm(g.cause);
    return { text: t.text, tip: [t.detail, g.blank_reason].filter(Boolean).join(' · ') || null };
  }
  return { text: g.blank_reason ?? NO_REASON, tip: null };
}

/** 거르기 칸의 이름(열쇠 → 화면 말). */
export function gradeKeyText(key: string, rows: readonly RunnerCandidateRow[]): string {
  if (key === NO_GRADING_RULE) return '등급 규칙 없는 패키지';
  if (key === NO_DOCUMENT) return '등급 문서 없음(옛 서버 응답)';
  if (key === OUTSIDE_ENTRY) return '진입 등급 밖';
  if (key === 'A' || key === 'B' || key === 'C' || key === 'D') return `등급 ${key}`;
  const g = rows.map((r) => r.candidate_grade).find((x) => x?.kind === 'absent' && x.cause?.code === key);
  return g && g.kind === 'absent' ? gradeAbsentText(g).text : key;
}

/**
 * 목록 칸(좁다) — 글자는 짧게, 뜻 전체는 툴팁. 등급 = 러너 §3-3 글자(S04), 등급 규칙이 없는 패키지 = "규칙 없음"(빈칸이 아니다),
 * 문서가 없으면 빈 원 표지(`mark`)와 레지스트리 원인. 판단을 새로 만들지 않는다.
 */
export function gradeCell(g: CandidateGrade | null): { text: string; tip: string; mark: boolean } {
  if (g === null) return { text: '', tip: '이 응답에 등급 문서 칸이 없음 — 서버 갱신 전 응답', mark: true };
  if (g.kind === 'graded') {
    const hit = g.axes_hit.map((a) => say('axis', a, a)).join(' · ') || '0개';
    const parts = [`§3-3 등급 ${g.grade} — 적중 축 ${hit}`];
    if (g.a_reachable) parts.push('판정 못 한 축이 A 로 올릴 수 있음');
    if (g.blank_reason) parts.push(g.blank_reason);
    return { text: g.grade, tip: parts.join('\n'), mark: false };
  }
  if (g.kind === 'card') {
    // 러너 일일 후보 기록의 카드(계획기 점수 카드) — 러너가 진입을 받는 등급인지까지 서버 값 그대로.
    const parts = [`러너 일일 후보 기록 카드 등급 ${g.grade} — ${g.card_session} 세션`];
    if (g.card_setup) parts.push(`셋업 ${say('setup', g.card_setup, g.card_setup)}`);
    if (g.card_score_ppm !== null) parts.push(`점수 ${(g.card_score_ppm / 10_000).toFixed(1)}`);
    parts.push(g.starter_grade ? `러너 진입 등급(${g.admitted_grades}) 안 — 진입을 받음` : `러너 진입 등급(${g.admitted_grades}) 밖 — 진입을 받지 않음`);
    if (g.admitted_reason) parts.push(g.admitted_reason);
    return { text: g.grade, tip: parts.join('\n'), mark: false };
  }
  if (g.kind === 'screen') {
    const passed = g.screeners.filter((s) => s.verdict === 'MATCH').length;
    const parts = [`등급 규칙 없는 패키지 — 화면·검색식 기록만(검색식 통과 ${passed}/${g.screeners.length})`];
    if (g.blank_reason) parts.push(g.blank_reason);
    return { text: '규칙 없음', tip: parts.join('\n'), mark: false };
  }
  const a = gradeAbsentText(g);
  return { text: '', tip: [a.text, a.tip].filter(Boolean).join('\n'), mark: true };
}

/** 검색식 한 줄의 글자 — 통과 · 탈락 지점(관문) · 판정 못 함(처음 관문) · 이 시장에 검색식 층 없음. */
export function screenerText(s: ScreenerReading): { verdict: string; gate: string | null; note: string | null } {
  switch (s.verdict) {
    case 'MATCH':
      return { verdict: say('screenerVerdict', 'MATCH'), gate: null, note: null };
    case 'DIED_AT':
      return {
        verdict: say('screenerVerdict', 'DIED_AT'),
        gate: s.gate,
        note: s.after_undecided ? '앞 관문 중 판정 못 한 것이 있었음' : null,
      };
    case 'UNDECIDED':
      return {
        verdict: say('screenerVerdict', 'UNDECIDED'),
        gate: s.gate,
        note: s.undecided.length > 1 ? `판정 못 한 관문 ${s.undecided.length}개` : null,
      };
    default:
      // verdict null = 이 시장에 검색식 층이 없다(러너가 검색식을 돌리지 않는 시장).
      return { verdict: '이 시장에 검색식 층 없음', gate: null, note: null };
  }
}

// ─────────────────────────────── 화면 사실(ScreenFacts) 글자 ───────────────────────────────

/** 러너 시각(RFC3339) → KST 날짜 "YYYY-MM-DD"(기준 일봉의 이름표). */
export function barDay(iso: string | null): string | null {
  if (iso === null) return null;
  const ms = Date.parse(iso);
  return Number.isNaN(ms) ? null : kstDay(ms);
}

/** 값 + 그 값이 없을 때의 까닭(툴팁). 까닭은 생산자 규칙을 옮긴 문장 — 판단을 만들지 않는다. */
export interface FactText {
  text: string;
  why: string | null;
}

const PCT1 = new Intl.NumberFormat('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });

/**
 * 빈 사실의 원인 — 러너가 그 칸 옆에 적은 레지스트리 코드(글 형식)를 사전 말로. 코드 형식이 아닌 글은 그대로, 원인이 없는
 * 옛 판 문서는 "서버가 사유를 보내지 않음" — 화면이 원인을 짓지 않는다.
 */
export function causeText(cause: string | null): string {
  if (cause === null) return NO_REASON;
  const ref = parseReasonText(cause);
  if (ref === null) return cause;
  const t = reasonTerm(ref, ['scan']);
  return t.detail ? `${t.text} — ${t.detail}` : t.text;
}

/** ATR(14) · RVOL — 스캔 봉이 없으면 그 원인(러너 `scan_blank_reason`). */
export function scanText(sc: ScreenFacts, market: DiscoverMarket): FactText {
  const s = sc.scan;
  if (s === null) return { text: '—', why: causeText(sc.causes.scan) };
  const rvol = s.rvol === null ? '—' : `${nf2.format(s.rvol)}배`;
  return { text: `ATR ${priceText(s.atr, market)} · RVOL ${rvol}`, why: null };
}

/** 추세 템플릿(7조건 중 성립 수) · 추세 상태 — 사전 `signal` 의 태그 이름을 그대로 쓴다. 빈 쪽은 러너가 적은 원인. */
export function trendText(sc: ScreenFacts): FactText {
  const tt = sc.trend_template;
  const parts: string[] = [];
  const why: string[] = [];
  if (tt?.grade) parts.push(`${say('signal', `TREND_TEMPLATE_${tt.grade}`, tt.grade)}${tt.criteria_met !== null ? ` (${tt.criteria_met}/7)` : ''}`);
  else why.push(`추세 템플릿 — ${causeText(sc.causes.trend_template)}`);
  if (sc.trend_state) parts.push(say('signal', `STOCK_TREND_${sc.trend_state}`, sc.trend_state));
  else why.push(`추세 상태 — ${causeText(sc.causes.trend_state)}`);
  return { text: parts.length ? parts.join(' · ') : '—', why: why.length ? why.join(' · ') : null };
}

/** 상대강도 판독(서버 state 그대로 — 순위·주도 여부는 러너 값). */
export function rsText(rs: RsFacts | null): FactText {
  if (rs === null) return { text: '—', why: '이 문서에 상대강도 판독 칸이 없음' };
  const state = say('screenReading', rs.state, rs.state);
  switch (rs.state) {
    case 'RATED': {
      const lead = rs.is_leader ? ` · ${say('tag', 'RS_LEADER')}` : rs.is_laggard ? ` · ${say('tag', 'RS_LAGGARD')}` : '';
      return { text: `RS ${rs.rating ?? '—'}${lead}`, why: rs.pool !== null ? `횡단면 ${nf0.format(rs.pool)}종목에서 매긴 등급(1–99)` : null };
    }
    case 'UNRATED':
      return { text: state, why: rs.pool !== null ? `횡단면 ${nf0.format(rs.pool)}종목 밖(유동성 풀 밖이거나 이력 부족)` : null };
    case 'NO_MAP':
      return { text: `${state} — ${say('rsMiss', rs.miss, rs.miss ?? '까닭 코드 없음')}`, why: rs.scored !== null ? `채점된 종목 ${nf0.format(rs.scored)}` : null };
    case 'UNDECIDED':
      return { text: `${state}${rs.why ? ` — ${rs.why}` : ''}`, why: null };
    default:
      return { text: state, why: null };
  }
}

/** 섹터 상대강도 판독(순위·선도는 러너 값). */
export function sectorText(s: SectorFacts | null): FactText {
  if (s === null) return { text: '—', why: '이 문서에 섹터 판독 칸이 없음' };
  if (s.state === 'RATED') {
    const rs = s.rs_pct === null ? '' : ` · ${s.rs_pct > 0 ? '+' : s.rs_pct < 0 ? '−' : ''}${PCT1.format(Math.abs(s.rs_pct))}%p`;
    const flag = s.is_leading ? ` · ${say('signal', 'SECTOR_LEADING')}` : s.is_lagging ? ` · ${say('signal', 'SECTOR_LAGGING')}` : '';
    return {
      text: `${s.sector ?? '섹터 이름 없음'} · ${s.rank ?? '—'}/${s.n_sectors ?? '—'}위${rs}${flag}`,
      why: `섹터 수익률 − 시장 수익률(%p) · 순위는 시장 안 섹터끼리${s.members !== null ? ` · 횡단면 ${nf0.format(s.members)}종목` : ''}`,
    };
  }
  return { text: `${say('screenReading', s.state, s.state)}${s.why ? ` — ${s.why}` : ''}`, why: null };
}

/** 시가총액 — 러너가 읽은 스냅샷 값(국장 원 · 미장 USD). 없으면 러너가 적은 원인(`market_cap_blank_reason`). */
export function capText(sc: ScreenFacts, market: DiscoverMarket): FactText {
  const ref = sc.reference;
  const value = ref?.market_cap ?? sc.context?.market_cap ?? null;
  const currency = market === 'KR' ? 'KRW' : 'USD';
  if (value !== null) return { text: `${moneyText(value, currency)}${ref?.market_cap_as_of ? ` · ${ref.market_cap_as_of}` : ''}`, why: null };
  return { text: '—', why: causeText(sc.causes.market_cap) };
}

// ─────────────────────────────── 발견 태그 ───────────────────────────────

/** 태그 가족 순서 — 러너 태그 레지스트리(`stock_strategy::candidate_tags::registry`)의 가족 순서 그대로. 모르는 가족은 뒤(나온 순서). */
const FAMILY_ORDER = [
  'trend_template',
  'trend_state',
  'momentum',
  'chart_pattern',
  'breakout_volume',
  'reversal_candle',
  'overhead_supply',
  'limit_up',
  'momentum_pullback',
  'close_strength',
  'level_confluence',
  'short_flow',
  'screener',
  'candidate_type',
  'grade_axis',
  'family',
  'scan_setup',
  'scan_setup_shaped',
  'select_quality',
  'supply_flow',
  'fundamentals',
  'd3_filter',
  'unregistered',
];

export interface TagGroup {
  family: string;
  present: string[];
  undecided: string[];
}

/** 태그 행을 가족별로(가족 순서는 레지스트리, 가족 안은 서버 순서). 칸이 null 이면 빈 목록 — 사유는 호출자가 `cause` 로 보인다. */
export function tagGroups(tags: CandidateTags): TagGroup[] {
  const by = new Map<string, TagGroup>();
  const at = (family: string) => {
    let g = by.get(family);
    if (!g) {
      g = { family, present: [], undecided: [] };
      by.set(family, g);
    }
    return g;
  };
  for (const t of tags.present ?? []) at(t.family).present.push(t.tag);
  for (const t of tags.undecided ?? []) at(t.family).undecided.push(t.tag);
  const rank = (f: string) => {
    const i = FAMILY_ORDER.indexOf(f);
    return i < 0 ? FAMILY_ORDER.length : i;
  };
  return [...by.values()].sort((a, b) => rank(a.family) - rank(b.family));
}

const LEVEL_CONFLUENCE = /^LEVEL_CONFLUENCE_(\d+)$/;

/** 태그 하나의 화면 말 — 사전(`tag` 와 그 이어 찾는 사전). 지지 합류 태그는 생산자 철자의 수를 그대로 옮긴다. */
export function tagText(tag: string): string {
  const n = LEVEL_CONFLUENCE.exec(tag);
  if (n) return `지지 레벨 ${n[1]}중 합류`;
  return say('tag', tag, tag);
}

// ─────────────────────────────── 러너 후보 목록 거르기 ───────────────────────────────

/** 거르는 칸 — 러너 행의 서버 값만(상태 · 진입 단계 · 패키지 · 발견 축 · 등급 문서). */
export const FILTER_KEYS = ['state', 'entry_state', 'strategy', 'axis', 'grade'] as const;
export type FilterKey = (typeof FILTER_KEYS)[number];

/** 칸마다 고른 값(null = 값 없음). 빈 칸은 거르지 않는다. */
export type FilterSelection = Partial<Record<FilterKey, readonly (string | null)[]>>;

/** 거르기 칸 하나의 값과 그 값을 가진 행 수. */
export interface FilterOption {
  code: string | null;
  count: number;
}

/** 행이 그 칸에서 가진 값(서버 값 그대로 — 등급은 `gradeKey`). */
export function filterValue(row: RunnerCandidateRow, key: FilterKey): string | null {
  switch (key) {
    case 'state':
      return row.state;
    case 'entry_state':
      return row.entry_state;
    case 'strategy':
      return row.strategy_id;
    case 'axis':
      return row.discovery_axis;
    case 'grade':
      return gradeKey(row.candidate_grade);
  }
}

/** 칸마다 값 목록(행 수 많은 순, 같으면 코드 순, 값 없음은 뒤). 행을 세기만 한다. */
export function filterOptions(rows: readonly RunnerCandidateRow[]): Record<FilterKey, FilterOption[]> {
  const out = {} as Record<FilterKey, FilterOption[]>;
  for (const key of FILTER_KEYS) {
    const n = new Map<string | null, number>();
    for (const r of rows) {
      const v = filterValue(r, key);
      n.set(v, (n.get(v) ?? 0) + 1);
    }
    out[key] = [...n.entries()]
      .map(([code, count]) => ({ code, count }))
      .sort((a, b) => (a.code === null ? 1 : b.code === null ? -1 : b.count - a.count || (a.code < b.code ? -1 : a.code > b.code ? 1 : 0)));
  }
  return out;
}

/** 거르기(순서 그대로) — 고른 칸마다 행 값이 선택에 있어야 남는다. */
export function filterRows(rows: readonly RunnerCandidateRow[], selection: FilterSelection): RunnerCandidateRow[] {
  const active = FILTER_KEYS.filter((k) => (selection[k]?.length ?? 0) > 0);
  if (active.length === 0) return [...rows];
  return rows.filter((row) => active.every((k) => selection[k]!.includes(filterValue(row, k))));
}

/** 드롭다운 한 칸 고르기 — `undefined` = 전체(그 칸은 거르지 않음), 그 밖은 그 값 하나(null = 값 없음). */
export function setFilter(selection: FilterSelection, key: FilterKey, code: string | null | undefined): FilterSelection {
  const next = { ...selection };
  if (code === undefined) delete next[key];
  else next[key] = [code];
  return next;
}

export function selectionCount(selection: FilterSelection): number {
  return FILTER_KEYS.reduce((n, k) => n + (selection[k]?.length ?? 0), 0);
}

/** 지금 목록에 없는 값의 선택을 걷어 낸다(시장이 바뀌거나 후보가 닫혀 사라진 값). */
export function pruneSelection(selection: FilterSelection, options: Record<FilterKey, FilterOption[]>): FilterSelection {
  const out: FilterSelection = {};
  for (const k of FILTER_KEYS) {
    const known = new Set(options[k].map((f) => f.code));
    const kept = (selection[k] ?? []).filter((c) => known.has(c));
    if (kept.length) out[k] = kept;
  }
  return out;
}

// ─────────────────────────────── 표시 ───────────────────────────────

const nf0 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 0 });
const nf1 = new Intl.NumberFormat('ko-KR', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });

/** 점수(0–100) 한 자리. null = "—"(호출자가 사유를 옆에 둔다). */
export function scoreText(value: number | null): string {
  return value === null ? '—' : nf1.format(value);
}

/** 가격 — 국장은 원 단위 정수, 미장은 소수 둘째 자리까지. */
export function priceText(value: number | null, market: DiscoverMarket): string {
  if (value === null) return '—';
  return market === 'KR' ? nf0.format(value) : nf2.format(value);
}

export function countText(value: number | null): string {
  return value === null ? '—' : nf0.format(value);
}

// ─────────────────────────────── P-09 비교 바구니 ───────────────────────────────

/** 행 키(비교 바구니) — 시장:러너 후보 id. 시장은 키 맨 앞(바구니가 시장을 섞을 수 있다). */
export function rowKey(market: DiscoverMarket, row: Pick<RunnerCandidateRow, 'candidate_id'>): string {
  return `${market}:${row.candidate_id}`;
}

/** 키의 시장(맨 앞 칸). */
export function keyMarket(key: string): DiscoverMarket | null {
  const m = key.split(':')[0];
  return m === 'KR' || m === 'US' ? m : null;
}

/** 비교 담기 — 최대 3, 같은 키는 빼기. 넘치면 그대로(화면이 "최대 3" 을 알린다). */
export const COMPARE_MAX = 3;

export function toggleCompare(keys: readonly string[], key: string): string[] {
  if (keys.includes(key)) return keys.filter((k) => k !== key);
  if (keys.length >= COMPARE_MAX) return [...keys];
  return [...keys, key];
}
