/**
 * 자동매매 › 셋업 = 오늘 후보 한 표(FIX-1021 B4 — 정민님 10-21 "셋업보드랑 진입선 근처를 굳이 왜 나눈거냐 … 타임라인도 왜 따로 … 열에다가
 * 표시해주면 될 거를"). 일봉 셋업 표(`ui.setup_screen.v1`), 러너 목록(`ui.lists.v1` 워치 · 후보), 러너의 열린 후보(`ui.discover.v1` runner —
 * 모든 열린 레인, 러너 표시 평가의 현재가 · 진입가 거리 포함)를 후보 id 로 이어 한 러너 후보 = 한 행(`FlowRow`)으로 만들고, 표에는
 * **한 종목 = 한 줄**(`groupBySymbol` — 정민님 10-22 "같은 종목이 셋업마다 여러 줄"): 대표 행(가장 앞 묶음 · 서버 순서) 하나가 줄의 칸을 채우고,
 * 같은 종목의 다른 셋업은 줄 펼침 안에 셋업마다 한 줄. 칩 건수도 종목 수. 순수 함수.
 *
 * 줄의 묶음(칩)은 서버 칸으로만 정한다(화면이 거리 · 버킷으로 판정하지 않는다), 앞 규칙이 먼저:
 * - 보유 = 그 러너 후보의 진입 기계가 `ACTIVE`(셋업 행 `runner.entry_state` · 목록 행 · 열린 후보 행 중 하나, 로트가 열림) — 보유 자세히는 포트폴리오.
 * - 후보 · 워치 = 그 러너 후보가 든 러너 목록 블록(`candidate_lists.rs` 가 세션 시각까지 보고 정한 것 — ARMED 를 화면이 옮기지 않는다).
 * - 후보 = 러너가 연 후보(열린 후보 행, 목록 밖 — 리드 10-20: 열린 러너 후보는 모두 후보).
 * - 셋업만 = 러너 후보가 없는 셋업 행, 또는 러너 후보가 있으나 목록 · 열린 후보 어디에도 없는 행.
 * - 목록 읽지 못함 = 러너 후보가 있는데 목록이나 열린 후보를 아직 받지 못했거나 null — 후보 · 워치로 채우지 않는다.
 * 상태 열은 한 뜻 = 러너 진입 상태(`entry_state` — 대기 · 무장 · 발화 · 보유, 용어집 `entryState`).
 * 셋업 표에 행이 없는 목록 행 · 열린 후보(장중 성립 · 순위 선발 · 사람 주문 · 발견 단계)도 같은 표에 든다 — 거름(셋업 · 타이밍 · 원형 ·
 * 버킷)이 걸리면 그 칸을 싣지 않는 그 행들은 판정할 수 없어 넣지 않는다.
 */
import type { ListBlock, ListRow, ListsData } from '../../data/lists';
import type { RunnerCandidateRow } from '../../data/runtime';
import { pairOfKey, type SetupScreenData, type SetupScreenRow } from '../../data/setups';
import { headClause } from '../../blank';
import { bpText } from '../../data/valuation';
import { kstStamp } from '../../format';
import { say } from '../../glossary';
import type { OverlayContent } from '../../shell/overlay.svelte';
import type { Fact } from '../../widgets/FactList.svelte';
import { priceText } from '../analysis/view';
import { markCell, distanceCell } from '../auto/view';
import { analysisHref, rowView } from './setupScreen';
import { gradeCell } from './view';

export const FLOW_STATES = ['HELD', 'CANDIDATE', 'WATCH', 'SETUP_ONLY'] as const;
export type FlowState = (typeof FLOW_STATES)[number];
/** 거르는 칩 — 전체 + 워치 · 후보(셋업만 · 목록 읽지 못함은 전체에만 든다). 보유는 거르지 않고 포트폴리오로 가는 칩(`heldCount`). */
export const CHIPS = ['ALL', 'WATCH', 'CANDIDATE'] as const;
export type Chip = (typeof CHIPS)[number];
export const CHIP_LABEL: Record<Chip, string> = { ALL: '전체', WATCH: '워치', CANDIDATE: '후보' };

/** 정렬 순서 — 보유 → 후보 → 워치 → 목록 읽지 못함 → 셋업만, 같은 상태 안은 서버 순서(셋업 표 행 → 목록 행 → 열린 후보 행). */
const RANK: Record<FlowState | 'LIST_UNREAD', number> = { HELD: 0, CANDIDATE: 1, WATCH: 2, LIST_UNREAD: 3, SETUP_ONLY: 4 };

export interface FlowRow {
  key: string;
  state: FlowState | 'LIST_UNREAD';
  /** 일봉 셋업 표의 행 — 없으면 null. */
  screen: SetupScreenRow | null;
  /** 같은 러너 후보의 목록 행(워치 · 후보) — 없으면 null. */
  list: ListRow | null;
  /** 같은 러너 후보의 열린 후보 행(`ui.discover.v1` runner) — 없으면 null. 레인 = `runner.state`. */
  runner: RunnerCandidateRow | null;
  /** 들어온 순서(서버 순서 보존용). */
  order: number;
}

/** 러너 목록을 읽었는가 — 블록 하나라도 items 가 null 이거나 응답이 아직 없으면 false. */
function listsKnown(lists: Pick<ListsData, 'watch' | 'candidate'> | null): lists is Pick<ListsData, 'watch' | 'candidate'> & { watch: ListBlock & { items: ListRow[] }; candidate: ListBlock & { items: ListRow[] } } {
  return lists !== null && lists.watch.items !== null && lists.candidate.items !== null;
}

/**
 * 세 응답을 한 표로. `open` = 러너의 열린 후보 행(`ui.discover.v1` runner.rows — 아직 못 받았거나 null 이면 null).
 * `withListOnly` = 셋업 표에 없는 목록 행 · 열린 후보를 넣을지(거름이 걸리면 false).
 * 반환 순서 = 정렬 전(셋업 표 순서 → 목록 행: 후보 블록 → 워치 블록 → 열린 후보, 각 서버 순서).
 */
export function mergeRows(
  screen: Pick<SetupScreenData, 'rows'>,
  lists: Pick<ListsData, 'watch' | 'candidate'> | null,
  open: readonly RunnerCandidateRow[] | null,
  withListOnly: boolean,
): FlowRow[] {
  const listed = listsKnown(lists);
  const known = listed && open !== null;
  const byId = new Map<string, { row: ListRow; kind: 'CANDIDATE' | 'WATCH' }>();
  if (listed) {
    // 같은 후보가 두 블록에 함께 오면 후보 블록이 먼저(서버가 한 블록에만 두는 것이 계약 — 겹치면 앞 것).
    for (const r of lists.candidate.items) if (!byId.has(r.candidate_id)) byId.set(r.candidate_id, { row: r, kind: 'CANDIDATE' });
    for (const r of lists.watch.items) if (!byId.has(r.candidate_id)) byId.set(r.candidate_id, { row: r, kind: 'WATCH' });
  }
  // 열린 후보 — 종결(CLOSED)은 열린 후보가 아니다.
  const openById = new Map<string, RunnerCandidateRow>();
  for (const r of open ?? []) if (r.state !== 'CLOSED' && !openById.has(r.candidate_id)) openById.set(r.candidate_id, r);

  const place = (id: string, screenEntry: string | null): FlowRow['state'] => {
    const hit = byId.get(id);
    const o = openById.get(id);
    if (screenEntry === 'ACTIVE' || hit?.row.entry_state === 'ACTIVE' || o?.entry_state === 'ACTIVE') return 'HELD';
    if (hit) return hit.kind;
    if (o) return 'CANDIDATE';
    return known ? 'SETUP_ONLY' : 'LIST_UNREAD';
  };

  const used = new Set<string>();
  const out: FlowRow[] = [];
  for (const s of screen.rows) {
    const id = s.runner?.candidate_id ?? null;
    if (id) used.add(id);
    out.push({
      key: `s:${s.instrument_id}:${s.setup}:${s.timing}`,
      state: id ? place(id, s.runner!.entry_state) : 'SETUP_ONLY',
      screen: s,
      list: id ? (byId.get(id)?.row ?? null) : null,
      runner: id ? (openById.get(id) ?? null) : null,
      order: out.length,
    });
  }
  if (!withListOnly) return out;
  for (const [id, { row }] of byId) {
    if (used.has(id)) continue;
    used.add(id);
    out.push({ key: `l:${id}`, state: place(id, null), screen: null, list: row, runner: openById.get(id) ?? null, order: out.length });
  }
  for (const [id, row] of openById) {
    if (used.has(id)) continue;
    // 목록을 못 읽었으면 이 열린 후보가 워치인지 모른다 — 목록 읽지 못함(후보로 채우지 않음).
    out.push({ key: `r:${id}`, state: listed ? place(id, null) : row.entry_state === 'ACTIVE' ? 'HELD' : 'LIST_UNREAD', screen: null, list: null, runner: row, order: out.length });
  }
  return out;
}

/** 상태 순 → 같은 상태 안은 들어온 순서(서버 순서). 원본은 건드리지 않는다. */
export function sortRows(rows: readonly FlowRow[]): FlowRow[] {
  return [...rows].sort((a, b) => RANK[a.state] - RANK[b.state] || a.order - b.order);
}

/** 행의 종목 — 종목 코드(세 원천이 같은 글자로 싣는 칸), 없으면 원천의 종목 id, 다 없으면 행 열쇠. */
export function symbolOf(r: FlowRow): string {
  return r.screen?.symbol ?? r.list?.symbol ?? r.runner?.symbol ?? r.screen?.instrument_id ?? r.list?.instrument_id ?? r.runner?.instrument_id ?? r.key;
}

/** 칩 건수 — 종목 수(한 종목 = 한 줄): 전체 = 표의 종목, 워치 · 후보 · 보유 = 그 묶음의 행이 하나라도 있는 종목. 보유 = 포트폴리오로 가는 칩의 수. */
export function chipCounts(rows: readonly FlowRow[]): Record<Chip | 'HELD', number> {
  const sets: Record<Chip | 'HELD', Set<string>> = { ALL: new Set(), WATCH: new Set(), CANDIDATE: new Set(), HELD: new Set() };
  for (const r of rows) {
    const sym = symbolOf(r);
    sets.ALL.add(sym);
    if (r.state === 'WATCH' || r.state === 'CANDIDATE' || r.state === 'HELD') sets[r.state].add(sym);
  }
  return { ALL: sets.ALL.size, WATCH: sets.WATCH.size, CANDIDATE: sets.CANDIDATE.size, HELD: sets.HELD.size };
}

/** 한 종목의 줄 — `rows[0]` = 대표 행(줄의 칸), 나머지 = 같은 종목의 다른 셋업(펼침 안). */
export interface FlowGroup {
  key: string;
  rows: FlowRow[];
}

/**
 * 같은 종목의 행을 한 줄로. 입력 순서(`sortRows` 뒤 — 보유 → 후보 → 워치 → …, 같은 묶음 안은 서버 순서)를 지킨다: 줄 순서 = 그 종목의
 * 첫 행 자리, 줄 안의 행 순서 = 입력 순서(대표 = 가장 앞 행).
 */
export function groupBySymbol(rows: readonly FlowRow[]): FlowGroup[] {
  const by = new Map<string, FlowGroup>();
  for (const r of rows) {
    const sym = symbolOf(r);
    const g = by.get(sym);
    if (g) g.rows.push(r);
    else by.set(sym, { key: `g:${sym}`, rows: [r] });
  }
  return [...by.values()];
}

/** 기본 칩 — 후보나 워치가 하나라도 있으면 둘을 함께, 아니면 전체. */
export function defaultChips(counts: Record<Chip, number>): Chip[] {
  return counts.CANDIDATE + counts.WATCH > 0 ? ['CANDIDATE', 'WATCH'] : ['ALL'];
}

/** 칩을 누름 — 그 칩 하나만. 이미 그 칩 하나만이면 전체로. 전체는 언제나 전체. */
export function pressChip(current: readonly Chip[], chip: Chip): Chip[] {
  if (chip === 'ALL') return ['ALL'];
  return current.length === 1 && current[0] === chip ? ['ALL'] : [chip];
}

export function filterByChips(rows: readonly FlowRow[], chips: readonly Chip[]): FlowRow[] {
  if (chips.includes('ALL')) return [...rows];
  return rows.filter((r) => (chips as readonly string[]).includes(r.state));
}

/** 주소 `?s=` ↔ 칩(쉼표 목록, 소문자). 모르는 값(옛 `held` 포함 — 보유는 포트폴리오)은 버리고, 남는 것이 없으면 null(기본 칩). */
const CHIP_PARAM: Record<Chip, string> = { ALL: 'all', WATCH: 'watch', CANDIDATE: 'candidate' };
export function chipsFromParam(value: string | null): Chip[] | null {
  if (!value) return null;
  const picked = CHIPS.filter((c) => value.split(',').includes(CHIP_PARAM[c]));
  if (!picked.length) return null;
  return picked.includes('ALL') ? ['ALL'] : picked;
}
export function chipsParam(chips: readonly Chip[]): string {
  return CHIPS.filter((c) => chips.includes(c)).map((c) => CHIP_PARAM[c]).join(',');
}

// ─────────────────────────────── 행 한 줄의 화면 말 ───────────────────────────────

/** 값 칸 하나 — 글자 · 툴팁(없는 값의 서버 사유 · 원천). 값이 없으면 글자는 빈 문자열(화면이 값을 만들지 않는다). */
export interface Cell {
  text: string;
  tip: string | null;
}

/** 가격 칸 — 러너 값이 검색식 값과 다르면 `differs`(굵게 + 툴팁에 검색식 값). */
export interface LevelCell extends Cell {
  differs: boolean;
}

export interface FlowRowView {
  key: string;
  name: string;
  code: string | null;
  /** 종목분석 차트(셋업 행이면 그 셋업 강조). 코드가 없으면 null. */
  href: string | null;
  /** 러너 후보 id — 막힌 이유(`ui.runtime_gates.v1`) · 가격 사다리 · 타임라인 · 후보 서랍이 이것으로 잇는다. 없으면 null. */
  candidateId: string | null;
  /** 묶음(칩) — 보유 줄은 포트폴리오로 가는 칩을 단다. */
  group: FlowState | 'LIST_UNREAD';
  grade: Cell;
  setup: Cell & { sub: string | null };
  /** 상태 = 러너 진입 상태 한 뜻(용어집 `entryState` — 대기 · 무장 · 발화 · 보유). 러너 후보가 없으면 빈칸. */
  state: Cell & { code: string | null };
  e: LevelCell;
  x: LevelCell;
  h: LevelCell;
  /** 현재가(러너 표시 평가 · 셋업 표 행 현재가). 원천 값이 없으면 빈칸. */
  price: Cell & { stale: boolean };
  /** E 까지 거리 — 서버가 준 단위 그대로(러너 bp → % · 목록 bp → % · 셋업 표 ATR). */
  dist: Cell;
  /** 그 러너 후보의 마지막 걸음 시각(ISO) — 서버가 싣지 않으면 null(칸은 비운다). */
  lastAt: string | null;
  /** 펼침의 세부 줄(원형 · 플레이북 · 버킷 · 자본 순위 · 러너 관문 · 목표 · 만료) — 값이 있는 것만. */
  detail: { label: string; text: string; tip: string | null }[];
}

/** 등급 — 목록 행의 서버 글자, 없으면 열린 후보의 등급 문서(`gradeCell`), 둘 다 없으면 빈칸 + 까닭. */
function gradeOf(r: FlowRow): Cell {
  if (r.list?.grade) return { text: r.list.grade, tip: null };
  if (r.runner) {
    const g = gradeCell(r.runner.candidate_grade);
    return { text: g.text, tip: g.tip };
  }
  if (r.list) return { text: '', tip: r.list.why.grade ?? null };
  return { text: '', tip: r.screen?.runner ? '러너 목록 · 열린 후보 밖 — 등급은 러너 후보 행에만 있음' : null };
}

/**
 * 러너 후보의 셋업 쌍 — 서버 셋업 범위 `D1_SETUP_<셋업>_<T>`(열린 후보 행 `structural_scope`), 없으면 후보 id 안의 같은 마디(목록 행 —
 * id 는 `[시장:]종목:전략@판:D1_SETUP_…:DAYS:1`). 그 모양이 없으면 null.
 */
export function runnerPair(r: Pick<FlowRow, 'runner' | 'list'>): { setup: string; timing: string } | null {
  const scope = (r.runner as { structural_scope?: string | null } | null)?.structural_scope ?? null;
  const fromScope = scope?.startsWith('D1_SETUP_') ? pairOfKey(scope.slice('D1_SETUP_'.length)) : null;
  if (fromScope) return fromScope;
  const id = r.runner?.candidate_id ?? r.list?.candidate_id ?? null;
  const m = id ? /(?:^|:)D1_SETUP_([A-Z0-9_]+?_T[1-6])(?::|$)/.exec(id) : null;
  return m ? pairOfKey(m[1]) : null;
}

/** 셋업 — 셋업 표 행이면 셋업 · 타이밍, 아니면 러너 후보의 셋업 쌍 → 러너가 적은 셋업 갈래 · 플레이북(서버 값의 용어집 말). */
function setupOf(r: FlowRow): Cell & { sub: string | null } {
  const s = r.screen;
  if (s) return { text: say('setup', s.setup, s.setup), sub: say('setupTiming', s.timing, s.timing), tip: null };
  const pair = runnerPair(r);
  if (pair) return { text: say('setup', pair.setup, pair.setup), sub: say('setupTiming', pair.timing, pair.timing), tip: null };
  const fam = r.runner?.family?.family ?? null;
  if (fam) return { text: say('family', fam, fam), sub: null, tip: null };
  const pb = r.list?.playbook ?? r.runner?.playbook ?? null;
  if (pb) return { text: say('playbook', pb, pb), sub: null, tip: null };
  return { text: '', sub: null, tip: null };
}

/**
 * 상태 — 러너 진입 상태(대기 · 무장 · 발화 · 보유). 진입 상태가 아직 없는 러너 후보는 그 단계(발견 · 관찰 — 서버 레인, 용어집
 * `candidateState`): 시나리오 전이라 진입 · 무효 · 손절 칸이 비는 까닭이 상태 칸 하나로 읽힌다. 러너 후보가 있는데 목록을 아직 못
 * 읽었으면 그 조회 상태를 흐린 글자로.
 */
function stateOf(r: FlowRow, unread: { label: string; tip: string | null }): Cell & { code: string | null } {
  const code = r.runner?.entry_state ?? r.list?.entry_state ?? r.screen?.runner?.entry_state ?? null;
  if (code) return { code, text: say('entryState', code, code), tip: null };
  if (r.state === 'LIST_UNREAD') return { code: null, text: unread.label, tip: unread.tip };
  const lane = r.runner?.state ?? r.screen?.runner?.candidate_state ?? null;
  if (lane) return { code: null, text: say('candidateState', lane, lane), tip: '진입 시나리오 전 — 진입 · 무효 · 손절 가격은 시나리오가 준비되면 생김' };
  return { code: null, text: '', tip: null };
}

/** 가격 글자 — 국장은 원 단위(검색식 수준은 호가 반올림 전 소수가 붙어 온다), 미장은 소수 둘째 자리까지(`priceText`). */
function marketPrice(value: string, market: string): string {
  if (market !== 'KR') return priceText(value);
  const n = Number(value);
  return Number.isFinite(n) ? `${n < 0 ? '−' : ''}${Math.round(Math.abs(n)).toLocaleString('en-US')}` : value;
}

function num(v: string | number | null | undefined): number | null {
  if (v === null || v === undefined) return null;
  const n = typeof v === 'number' ? v : Number(v);
  return Number.isFinite(n) ? n : null;
}

/** 가격 하나 — 러너 값(주문이 쓰는 값) 우선, 없으면 검색식 값. 둘 다 있고 다르면 굵게. */
function level(runner: string | null, scan: string | null, tag: string, blank: string | null, market: string): LevelCell {
  const p = (v: string) => marketPrice(v, market);
  if (runner !== null) {
    const d = scan !== null && num(runner) !== null && num(scan) !== null && num(runner) !== num(scan);
    return { text: p(runner), tip: d && scan !== null ? `봇 ${tag} ${p(runner)} — 검색식 ${p(scan)}과 다름(봇 값은 호가 단위로 맞춤)` : null, differs: d };
  }
  if (scan !== null) return { text: p(scan), tip: blank ? `검색식 값 — 봇 값 없음: ${blank}` : '검색식 값', differs: false };
  return { text: '', tip: blank, differs: false };
}

/** 진입 · 무효 · 손절 — 러너 시나리오(열린 후보) → 목록 행 → 셋업 표의 러너 블록 순, 검색식 값은 셋업 표 행. */
function levelsOf(r: FlowRow, market: string): { e: LevelCell; x: LevelCell; h: LevelCell } {
  const sc = r.runner?.scenario ?? null;
  const l = r.list;
  const sr = r.screen?.runner ?? null;
  const pick = (a: string | null | undefined, b: string | null | undefined, c: string | null | undefined) => a ?? b ?? c ?? null;
  const blank = sr?.levels_blank_reason ? say('runnerLevelsBlank', sr.levels_blank_reason, sr.levels_blank_reason) : null;
  const s = r.screen;
  return {
    e: level(pick(sc?.entry, l?.entry, sr?.entry), s?.entry ?? null, '진입가', blank, market),
    x: level(pick(sc?.structure_floor, l?.structure_floor, sr?.invalidation), s?.invalidation ?? null, '무효선', blank, market),
    h: level(pick(sc?.stop, l?.stop, sr?.hard_stop), s?.hard_stop ?? null, '손절선', blank, market),
  };
}

/**
 * 현재가 — 러너 표시 평가(열린 후보 `current`) → 목록 행 · 셋업 표 행의 시세 칸(`quote` — 지도 스윕 KIS 시세, 없으면 러너 기준가).
 * 다 없으면 빈칸(값을 만들지 않는다).
 */
function priceOf(r: FlowRow, nowMs: number, market: string): Cell & { stale: boolean } {
  const mark = r.runner?.current ?? null;
  if (mark !== null && mark.price !== null) {
    const m = markCell(mark, nowMs);
    return { text: marketPrice(mark.price, market), tip: m.tip, stale: m.stale };
  }
  const q = r.list?.quote ?? r.screen?.quote ?? null;
  if (q) return { text: marketPrice(q.price, market), tip: `${q.source}${q.as_of ? ` · ${kstStamp(q.as_of, nowMs)}` : ''}`, stale: false };
  return { text: '', tip: mark?.blank_reason ?? null, stale: false };
}

/** E 까지 거리 — 러너가 기준가로 잰 bp → 목록 행 bp → 셋업 표 ATR(서버 단위 그대로). */
function distOf(r: FlowRow): Cell {
  const d = r.runner?.distance ?? null;
  if (d?.entry?.distance_bp != null) {
    const c = distanceCell(d.entry, d);
    return { text: c.text, tip: c.tip };
  }
  const l = r.list;
  if (l?.entry_distance_bp != null) return { text: bpText(l.entry_distance_bp) ?? '', tip: '진입가까지 % — 러너 목록 값' };
  const s = r.screen;
  if (s?.entry_dist_atr != null) return { text: `${new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 }).format(s.entry_dist_atr)} ATR`, tip: '진입가까지 ATR — 검색식 값(레이크 종가 기준)' };
  return { text: '', tip: d?.blank_reason ?? l?.why.entry_distance_bp ?? null };
}

/**
 * 서버 % 거리가 없는 줄(검색식 ATR 만 있는 셋업 행)의 거리 — 이 줄에 보이는 진입가와 현재가로 잰 %(러너 bp 와 같은 부호: 진입가 − 현재가,
 * 현재가 대비). 정민님 10-26 폰 점검: 같은 화면 머리는 "진입선까지 −0.06%", 줄은 "−0.29 ATR" — 한 뜻을 두 단위로 보이지 않는다.
 * ATR 원값은 툴팁. 두 가격 중 하나라도 없으면 원래 칸 그대로.
 */
export function pctDist(dist: Cell, entry: string, price: string): Cell {
  if (!dist.text.endsWith(' ATR')) return dist;
  const e = Number(entry.replace(/[,−]/g, (c) => (c === '−' ? '-' : '')));
  const p = Number(price.replace(/[,−]/g, (c) => (c === '−' ? '-' : '')));
  if (!entry || !price || !Number.isFinite(e) || !Number.isFinite(p) || p <= 0) return dist;
  const pct = ((e - p) / p) * 100;
  const text = `${pct > 0 ? '+' : pct < 0 ? '−' : ''}${Math.abs(pct).toFixed(2)}%`;
  return { text, tip: `진입가 ${entry} · 현재가 ${price} · 검색식 ${dist.text}` };
}

/** 펼침 세부 — 셋업 표 · 목록 · 열린 후보가 실은 값만(없는 칸은 줄을 만들지 않는다). */
function detailOf(r: FlowRow, nowMs: number, market: string): FlowRowView['detail'] {
  const out: FlowRowView['detail'] = [];
  const s = r.screen;
  const sv = s ? rowView(s) : null;
  if (sv && sv.kind !== '—') out.push({ label: '원형 · 플레이북', text: sv.kind, tip: null });
  else {
    const pb = r.list?.playbook ?? r.runner?.playbook ?? null;
    if (pb) out.push({ label: '플레이북', text: say('playbook', pb, pb), tip: null });
  }
  if (sv && sv.bucket !== '—') out.push({ label: '버킷', text: sv.bucket, tip: null });
  if (sv && sv.rank !== '—') out.push({ label: '자본 순위', text: sv.rank, tip: null });
  if (sv?.gateLine) out.push({ label: '러너 관문', text: sv.gateLine, tip: sv.excludedTip });
  const sc = r.runner?.scenario ?? null;
  if (sc?.target) out.push({ label: '목표', text: marketPrice(sc.target, market), tip: null });
  const exp = sc?.expiry_at ?? r.list?.expires_at ?? r.screen?.runner?.expiry_at ?? null;
  if (exp) out.push({ label: '만료', text: kstStamp(exp, nowMs), tip: null });
  return out;
}

/**
 * `unread` = 목록 읽지 못함 행의 칸 말(받는 중 · 읽지 못함 + 서버 사유) — 화면이 지금 조회 상태로 만든다. `nowMs` = 현재가 원천 시각 표기용.
 */
export function flowView(r: FlowRow, market: string, unread: { label: string; tip: string | null }, nowMs: number): FlowRowView {
  const s = r.screen;
  const l = r.list;
  const o = r.runner;
  const symbol = s?.symbol ?? l?.symbol ?? o?.symbol ?? null;
  const levels = levelsOf(r, market);
  const price = priceOf(r, nowMs, market);
  return {
    key: r.key,
    name: s?.name ?? l?.name ?? o?.name ?? symbol ?? s?.instrument_id ?? l?.instrument_id ?? o?.instrument_id ?? r.key,
    code: symbol,
    href: s ? analysisHref(market, s) : symbol ? `/analysis/${market}/${encodeURIComponent(symbol)}/chart` : null,
    candidateId: s?.runner?.candidate_id ?? l?.candidate_id ?? o?.candidate_id ?? null,
    group: r.state,
    grade: gradeOf(r),
    setup: setupOf(r),
    state: stateOf(r, unread),
    ...levels,
    price,
    dist: pctDist(distOf(r), levels.e.text, price.text),
    lastAt: o?.last_step_at ?? l?.last_step_at ?? null,
    detail: detailOf(r, nowMs, market),
  };
}

/** 행 → 러너 후보 서랍. 러너 후보가 없으면 null. */
export function flowTarget(v: Pick<FlowRowView, 'candidateId'>): Extract<OverlayContent, { type: 'runtimeCandidate' }> | null {
  return v.candidateId ? { type: 'runtimeCandidate', id: v.candidateId } : null;
}

// ─────────────────────────────── 폰 — 한 종목 한 행 + 시트 ───────────────────────────────

/**
 * 폰 목록 한 행(`widgets/PhoneRow`, 정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다"): 큰 이름 | 진입까지(큰 숫자), 회색 한 줄 =
 * 셋업 이름 · 상태. 줄의 칸 가운데 무엇을 머리로 둘지만 고른다(값 · 판정을 만들지 않음). 나머지 칸은 `phoneFacts`(시트).
 * - 큰 숫자 = 진입까지 거리(서버 단위 그대로), 없으면 현재가, 둘 다 없으면 없음.
 * - 이름 옆 작은 글자 = 등급(A · B 처럼 짧은 글자만 — 긴 말은 시트에).
 * - 한 줄이 강조색(오늘 행동할 일)인 때 = 러너가 무장 · 발화 · 주문 대기한 후보(서버 진입 상태). 10-27 폰 문법부터 후보 · 워치는 묶음
 *   머리가 말한다 — 후보 묶음 줄을 모두 강조색으로 칠하면(179줄) 강조가 뜻을 잃는다.
 */
export interface PhoneLine {
  title: string;
  aside: string | null;
  line: string | null;
  lineTone: 'accent' | 'plain';
  value: string | null;
  note: string | null;
}

const ACT_NOW = new Set(['ARMED', 'TRIGGERED', 'ORDER_PENDING']);

export function phoneLine(v: FlowRowView, others: number): PhoneLine {
  const head = [v.setup.text, v.state.text].filter(Boolean).join(' · ');
  const line = others > 0 ? `${head || '셋업'} 외 ${others}` : head;
  const grade = v.grade.text && v.grade.text !== '—' && v.grade.text.length <= 2 ? v.grade.text : null;
  const value = v.dist.text ? v.dist.text : v.price.text ? v.price.text : null;
  return {
    title: v.name,
    aside: grade,
    line: line || null,
    lineTone: v.state.code !== null && ACT_NOW.has(v.state.code) ? 'accent' : 'plain',
    value,
    note: v.dist.text ? '진입까지' : v.price.text ? '현재가' : null,
  };
}

/**
 * 시트의 이름–값 줄(`widgets/FactList`) — 줄의 칸 전부(상태 · 셋업 · 타이밍 · 등급 · 진입 · 무효 · 손절 · 현재가 · 진입까지 · 막힌 이유 · 최근)와
 * 펼침 세부(원형 · 버킷 · 자본 순위 · 러너 관문 · 목표 · 만료). 값이 없는 칸은 서버 사유(칸 툴팁)가 있을 때만 그 사유를 값 자리에, 사유도 없으면
 * 줄을 만들지 않는다(10-21 공백 칸 규칙 — 데스크 표의 빈칸과 같은 뜻). `gate` = 막힌 이유 칸(러너 게이트 미리보기, 러너 후보가 없으면 null),
 * `stamp` = 시각 글자(KST).
 */
export function phoneFacts(v: FlowRowView, gate: { text: string; tip: string | null } | null, stamp: (iso: string) => string): Fact[] {
  const out: Fact[] = [];
  const add = (label: string, text: string | null | undefined, tip: string | null | undefined, hint: string | null = null) => {
    if (text) out.push({ label, value: text, hint: hint ?? tip ?? null });
    else if (tip) {
      // 사유 문장은 머리말만 값 자리에(`머리 — 설명`), 문장 전체는 툴팁 — 원천 · 저장소 이름이 섞인 긴 문장을 시트에 펼치지 않는다.
      const h = headClause(tip);
      out.push({ label, value: null, why: h.head, hint: h.tip });
    }
  };
  add('상태', v.state.text, v.state.text ? null : v.state.tip, v.state.tip);
  add('셋업', v.setup.text, null, v.setup.tip);
  add('타이밍', v.setup.sub, null);
  add('등급', v.grade.text && v.grade.text !== '—' ? v.grade.text : null, v.grade.tip);
  add('진입', v.e.text, v.e.tip);
  add('무효', v.x.text, v.x.tip, v.x.tip ?? '종가 판정');
  add('손절', v.h.text, v.h.tip);
  add('현재가', v.price.text, v.price.tip);
  add('진입까지', v.dist.text, v.dist.tip);
  if (gate) add('막힌 이유', gate.text && gate.text !== '—' ? gate.text : null, gate.tip);
  if (v.lastAt) add('최근', stamp(v.lastAt), null, '그 러너 후보의 마지막 걸음 시각');
  for (const d of v.detail) add(d.label, d.text, null, d.tip);
  return out;
}

/** 전체 칩 건수 말 — 종목 수, 서버가 셋업 표 행을 잘랐으면 뒤에 `+`(잘린 행의 종목은 셀 수 없다 — 단위가 행이라 나눠 적지 않는다). */
const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });
export function allCountText(symbols: number, truncated: boolean): string {
  return `${nf2.format(symbols)}${truncated ? '+' : ''}`;
}
