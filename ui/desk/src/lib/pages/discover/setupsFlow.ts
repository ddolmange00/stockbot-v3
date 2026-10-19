/**
 * 시장 후보 · 셋업 한 표(정민님 2026-10-20 00:50 승인) — 일봉 셋업 표(`ui.setup_screen.v1`)와 러너 목록(`ui.lists.v1` 워치 · 후보)을
 * 한 흐름으로 잇는다. 순수 함수.
 *
 * 상태는 서버 칸으로만 정한다(화면이 거리 · 버킷으로 판정하지 않는다):
 * - 보유 = 셋업 행의 러너 후보가 진입 기계 `ACTIVE`(`runner.entry_state`, 로트가 열림).
 * - 후보 · 워치 = 그 러너 후보(`runner.candidate_id`)가 든 러너 목록 블록(`candidate_lists.rs` 가 세션 시각까지 보고 정한 것 —
 *   ARMED 를 화면이 후보나 워치로 옮기지 않는다).
 * - 셋업만 = 러너 후보가 없는 셋업 행, 또는 러너 후보가 있으나 두 목록 어디에도 없는 행(러너 칸은 그 상태를 그대로 보인다).
 * - 목록 읽지 못함 = 러너 후보가 있는데 러너 목록을 아직 받지 못했거나 블록이 null — 후보 · 워치로 채우지 않는다(칸 말은 그 까닭).
 * 셋업 표에 행이 없는 러너 목록 행(장중 성립 · 순위 선발 · 사람 주문 등)도 제 블록의 상태로 같은 표에 든다 — 거름(셋업 · 타이밍 ·
 * 원형 · 버킷)이 걸리면 그 칸을 싣지 않는 목록 행은 판정할 수 없어 넣지 않는다.
 */
import type { ListBlock, ListRow, ListsData } from '../../data/lists';
import type { SetupScreenData, SetupScreenRow } from '../../data/setups';
import { pct } from '../../format';
import { say } from '../../glossary';
import type { OverlayContent } from '../../shell/overlay.svelte';
import { priceText } from '../analysis/view';
import { analysisHref, rowView, type SetupRowView } from './setupScreen';

export const FLOW_STATES = ['HELD', 'CANDIDATE', 'WATCH', 'SETUP_ONLY'] as const;
export type FlowState = (typeof FLOW_STATES)[number];
/** 칩 — 전체 + 워치 · 후보 · 보유(셋업만 · 목록 읽지 못함은 전체에만 든다). */
export const CHIPS = ['ALL', 'WATCH', 'CANDIDATE', 'HELD'] as const;
export type Chip = (typeof CHIPS)[number];
export const CHIP_LABEL: Record<Chip, string> = { ALL: '전체', WATCH: '워치', CANDIDATE: '후보', HELD: '보유' };
export const STATE_LABEL: Record<FlowState | 'LIST_UNREAD', string> = {
  HELD: '보유',
  CANDIDATE: '후보',
  WATCH: '워치',
  SETUP_ONLY: '셋업만',
  LIST_UNREAD: '목록 읽지 못함',
};

/** 정렬 순서 — 보유 → 후보 → 워치 → 목록 읽지 못함 → 셋업만, 같은 상태 안은 서버 순서(셋업 표 행 먼저, 그다음 목록 행의 서버 순서). */
const RANK: Record<FlowState | 'LIST_UNREAD', number> = { HELD: 0, CANDIDATE: 1, WATCH: 2, LIST_UNREAD: 3, SETUP_ONLY: 4 };

export interface FlowRow {
  key: string;
  state: FlowState | 'LIST_UNREAD';
  /** 일봉 셋업 표의 행 — 러너 목록에만 있는 행이면 null. */
  screen: SetupScreenRow | null;
  /** 같은 러너 후보의 목록 행(워치 · 후보) — 없으면 null. */
  list: ListRow | null;
  /** 들어온 순서(서버 순서 보존용). */
  order: number;
}

/** 러너 목록을 읽었는가 — 블록 하나라도 items 가 null 이거나 응답이 아직 없으면 false. */
function listsKnown(lists: Pick<ListsData, 'watch' | 'candidate'> | null): lists is Pick<ListsData, 'watch' | 'candidate'> & { watch: ListBlock & { items: ListRow[] }; candidate: ListBlock & { items: ListRow[] } } {
  return lists !== null && lists.watch.items !== null && lists.candidate.items !== null;
}

/**
 * 두 응답을 한 표로. `withListOnly` = 셋업 표에 없는 목록 행을 넣을지(거름이 걸리면 false).
 * 반환 순서 = 정렬 전(셋업 표 순서 → 목록 행: 후보 블록 → 워치 블록, 각 서버 순서).
 */
export function mergeRows(screen: Pick<SetupScreenData, 'rows'>, lists: Pick<ListsData, 'watch' | 'candidate'> | null, withListOnly: boolean): FlowRow[] {
  const known = listsKnown(lists);
  const byId = new Map<string, { row: ListRow; kind: 'CANDIDATE' | 'WATCH' }>();
  if (known) {
    // 같은 후보가 두 블록에 함께 오면 후보 블록이 먼저(서버가 한 블록에만 두는 것이 계약 — 겹치면 앞 것).
    for (const r of lists.candidate.items) if (!byId.has(r.candidate_id)) byId.set(r.candidate_id, { row: r, kind: 'CANDIDATE' });
    for (const r of lists.watch.items) if (!byId.has(r.candidate_id)) byId.set(r.candidate_id, { row: r, kind: 'WATCH' });
  }
  const used = new Set<string>();
  const out: FlowRow[] = [];
  for (const s of screen.rows) {
    const runner = s.runner;
    const hit = runner ? byId.get(runner.candidate_id) ?? null : null;
    if (hit) used.add(hit.row.candidate_id);
    let state: FlowRow['state'];
    if (!runner) state = 'SETUP_ONLY';
    else if (runner.entry_state === 'ACTIVE') state = 'HELD';
    else if (hit) state = hit.kind;
    else state = known ? 'SETUP_ONLY' : 'LIST_UNREAD';
    out.push({ key: `s:${s.instrument_id}:${s.setup}:${s.timing}`, state, screen: s, list: hit?.row ?? null, order: out.length });
  }
  if (known && withListOnly) {
    for (const [id, { row, kind }] of byId) {
      if (used.has(id)) continue;
      out.push({ key: `l:${id}`, state: row.entry_state === 'ACTIVE' ? 'HELD' : kind, screen: null, list: row, order: out.length });
    }
  }
  return out;
}

/** 상태 순 → 같은 상태 안은 들어온 순서(서버 순서). 원본은 건드리지 않는다. */
export function sortRows(rows: readonly FlowRow[]): FlowRow[] {
  return [...rows].sort((a, b) => RANK[a.state] - RANK[b.state] || a.order - b.order);
}

/** 칩 건수 — 표에 든 행을 상태별로 센다(전체 = 모든 행, 목록 읽지 못함 · 셋업만은 전체에만). */
export function chipCounts(rows: readonly FlowRow[]): Record<Chip, number> {
  const c: Record<Chip, number> = { ALL: rows.length, WATCH: 0, CANDIDATE: 0, HELD: 0 };
  for (const r of rows) if (r.state === 'WATCH' || r.state === 'CANDIDATE' || r.state === 'HELD') c[r.state] += 1;
  return c;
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

/** 주소 `?s=` ↔ 칩(쉼표 목록, 소문자). 모르는 값은 버리고, 남는 것이 없으면 null(기본 칩). */
const CHIP_PARAM: Record<Chip, string> = { ALL: 'all', WATCH: 'watch', CANDIDATE: 'candidate', HELD: 'held' };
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

/** 셋업 표에 행이 없는 목록 행 — 셋업 칸이 빈 까닭(계약 공백: 목록 행이 셋업 쌍을 싣지 않음). */
export const LIST_ONLY_SETUP_GAP = {
  field: 'ui.lists.v1 워치 · 후보 행의 셋업 쌍(setup · timing · archetype · bucket)',
  reason: '일봉 셋업 표에 없는 러너 후보(장중 성립 · 순위 선발 · 사람 주문)는 셋업 이름 · 원형 · 버킷을 보일 원천이 없음 — 목록 행에 셋업 쌍 칸 필요',
} as const;
/** 보유 칩이 셋업 표 밖의 보유를 못 세는 까닭(계약 공백). */
export const HELD_GAP = {
  field: 'ui.lists.v1 보유(열린 로트) 목록',
  reason: '보유는 셋업 표 행의 러너 후보가 ACTIVE 일 때만 보임 — 셋업 표에 행이 없는 보유 종목을 이을 보유 블록이 목록 응답에 없음',
} as const;

const LIST_ONLY_TIP = '일봉 셋업 표에 이 러너 후보의 행 없음';

export interface FlowRowView {
  key: string;
  name: string;
  code: string | null;
  /** 종목분석 차트(셋업 행이면 그 셋업 강조). 코드가 없으면 null. */
  href: string | null;
  state: string;
  stateTip: string | null;
  /** 러너 후보의 진입 상태(용어집 말) — 누르면 그 후보 서랍. 러너 후보가 없으면 null. */
  runner: string | null;
  candidateId: string | null;
  setup: string;
  setupTip: string | null;
  timing: string | null;
  dist: string;
  distTip: string | null;
  grade: string;
  gradeTip: string | null;
  kind: string;
  bucket: string;
  /** 목록 행에서 셋업 표에만 있는 칸(원형 · 버킷 · 자본 순위 · 러너 관문)이 빈 까닭 — 셋업 표 행이면 null. */
  listOnlyTip: string | null;
  /** 셋업 표 행의 화면 말(가격 · 순위 · 관문) — 목록 행이면 null. */
  screen: SetupRowView | null;
  /** 목록 행의 러너 E / X / H(서버 문자열) — 셋업 표 행이면 null. */
  listLevels: string | null;
}

const nf2 = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 2 });

/**
 * `unread` = 목록 읽지 못함 행의 칸 말(받는 중 · 읽지 못함 + 서버 사유) — 화면이 지금 목록 조회 상태로 만든다.
 */
export function flowView(r: FlowRow, market: string, unread: { label: string; tip: string | null }): FlowRowView {
  const s = r.screen;
  const l = r.list;
  const sv = s ? rowView(s) : null;
  const runnerState = s?.runner?.entry_state ?? l?.entry_state ?? null;
  const hasRunner = Boolean(s?.runner || l);
  const symbol = s?.symbol ?? l?.symbol ?? null;
  const grade = l ? (l.grade ?? '—') : '—';
  const gradeTip = l ? (l.grade ? null : (l.why.grade ?? null)) : s?.runner ? '러너 목록 밖 후보 — 등급은 워치 · 후보 목록 행에만 있음' : '러너 후보 아님 — 등급 없음';
  return {
    key: r.key,
    name: sv?.name ?? l?.name ?? l?.symbol ?? r.key,
    code: symbol,
    href: s ? analysisHref(market, s) : symbol ? `/analysis/${market}/${encodeURIComponent(symbol)}/chart` : null,
    state: r.state === 'LIST_UNREAD' ? unread.label : STATE_LABEL[r.state],
    stateTip: r.state === 'LIST_UNREAD' ? unread.tip : null,
    runner: hasRunner ? (runnerState ? say('entryState', runnerState, runnerState) : '러너 후보') : null,
    candidateId: s?.runner?.candidate_id ?? l?.candidate_id ?? null,
    setup: sv ? sv.setup : '—',
    setupTip: sv ? null : LIST_ONLY_TIP,
    timing: sv ? sv.timing : null,
    dist: sv ? sv.dist : l && l.entry_distance_bp !== null ? pct(l.entry_distance_bp / 100) : '—',
    distTip: sv ? null : l ? (l.entry_distance_bp === null ? (l.why.entry_distance_bp ?? null) : '진입가까지 % — 러너 목록 값(셋업 표 행 없음)') : null,
    grade,
    gradeTip,
    kind: sv ? sv.kind : l?.playbook ? say('playbook', l.playbook, l.playbook) : '—',
    bucket: sv ? sv.bucket : '—',
    listOnlyTip: sv ? null : LIST_ONLY_TIP,
    screen: sv,
    listLevels: s || !l ? null : `${priceText(l.entry)} / ${priceText(l.structure_floor)} / ${priceText(l.stop)}`,
  };
}

/** 행 → 러너 후보 서랍. 러너 후보가 없으면 null. */
export function flowTarget(v: Pick<FlowRowView, 'candidateId'>): Extract<OverlayContent, { type: 'runtimeCandidate' }> | null {
  return v.candidateId ? { type: 'runtimeCandidate', id: v.candidateId } : null;
}

/** 전체 칩 건수 말 — 서버가 행을 잘랐으면 `보인 수/서버 수`. */
export function allCountText(shown: number, total: number | null): string {
  return total !== null && total > shown ? `${nf2.format(shown)}/${nf2.format(total)}` : nf2.format(shown);
}
