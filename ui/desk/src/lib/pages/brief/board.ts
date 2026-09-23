/**
 * 브리핑 · 오늘 보드 배치 — plan/UI.md §5.1 의 폭 표와 "세션에 따라 바뀌는 순서" 표를 데이터(설정 표)로 둔다. 값은 없다.
 * 세션은 백엔드 값(ui.safety.v1 market_session)만 쓴다. 표의 세션으로 딱 떨어지지 않으면 기본 순서를 둔다 —
 * 시계·시간표로 세션을 추정하지 않는다.
 */
import type { MarketSession } from '../../data/contracts';
import type { BriefMarket } from '../../router.svelte';

export type ZoneId = 'A' | 'B' | 'C' | 'D' | 'E' | 'F' | 'G' | 'H' | 'I' | 'J';
export type SessionKey = 'kr_pre' | 'kr_nxt' | 'kr_regular' | 'kr_post' | 'us_night';

export interface ZoneDef {
  title: string;
  /**
   * 데스크톱 12열 폭(§5.1 표). B 는 표에 폭이 없어 "A 옆" 자리 폭 3 을 쓰고, B 가 펼쳐져 있으면 A 는 9(= 12 − 3)로 A 옆을
   * 비운다(`A_BESIDE_B`). B 가 접히면 A 는 12.
   */
  lg: number;
  /** 1100px 이하 6열 폭 — 12열 폭 6 이상은 전폭, 그 아래는 반폭(C 는 막대 묶음이라 전폭). */
  md: number;
  /** 그리는 조회 모델과 절(§14·§15). */
  model: string;
}

export const DEFAULT_ORDER: readonly ZoneId[] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J'];

export const ZONES: Record<ZoneId, ZoneDef> = {
  A: { title: '시장 체온', lg: 12, md: 6, model: 'ui.index_strip.v1' },
  B: { title: '갭 예보', lg: 3, md: 6, model: 'ui.briefing.v1 gap_forecast' },
  C: { title: '섹터 강도', lg: 5, md: 6, model: 'ui.sector_flow.v1 kr_rs · us_sectors' },
  D: { title: '수급', lg: 3, md: 3, model: 'ui.sector_flow.v1 flows' },
  E: { title: '오늘 일정', lg: 4, md: 3, model: 'ui.calendar.v1' },
  F: { title: '핵심 이벤트 5', lg: 7, md: 6, model: 'ui.event_radar.v1 top5' },
  G: { title: '봇 한 줄', lg: 2, md: 3, model: 'ui.automation.v1 · ui.safety.v1' },
  H: { title: '후보 요약', lg: 3, md: 3, model: 'ui.candidate_row.v1 top5' },
  I: { title: '세션 요약', lg: 6, md: 3, model: 'ui.briefing.v1 session_summary' },
  J: { title: '외부·야간 컨텍스트', lg: 6, md: 3, model: 'ui.briefing.v1 external' },
};

/** 값이 오기 전 칸 머리 문구 — 받을 조회 모델 이름(값이 오면 구획 상태 한 줄로 바뀐다). */
export function zoneMeta(def: ZoneDef): string {
  return def.model;
}

export interface SessionRule {
  label: string;
  /** 먼저 보이는 칸(이 순서). 나머지는 기본 순서로 그 뒤에. */
  first: readonly ZoneId[];
  /** 접히는 칸 — 보드 아래에 한 줄씩 모이고, 누르면 펼친다. */
  folded: readonly ZoneId[];
}

/** B 가 펼쳐져 있을 때 A 의 12열 폭 — "B 갭 예보(장전만 A 옆)": A 9 + B 3 = 한 줄. */
export const A_BESIDE_B = 9;

/**
 * §5.1 "세션에 따라 바뀌는 순서" 표 + §15 NXT 행. 표에 없는 두 가지는 칸 설명을 따른다:
 * B 갭 예보 = "장전만 A 옆"(다른 세션은 접힘) · J 외부·야간 = "야간 외 세션엔 한 줄로 접힘"(장전은 표대로 펼침).
 * 폭은 세션과 무관하게 §5.1 표 그대로다(`resolveBoard`).
 */
export const SESSION_RULES: Record<SessionKey, SessionRule> = {
  kr_pre: { label: '국장 장전', first: ['A', 'B', 'E', 'F', 'J'], folded: ['D'] },
  kr_nxt: { label: 'NXT(장전·장후 공통)', first: ['A', 'E', 'F', 'I', 'C'], folded: ['D', 'B'] },
  kr_regular: { label: '국장 정규', first: ['A', 'C', 'D', 'F', 'G', 'H'], folded: ['B', 'J'] },
  kr_post: { label: '국장 장후', first: ['A', 'C', 'D', 'I', 'E'], folded: ['B', 'J'] },
  us_night: { label: '야간(미장)', first: ['A', 'E', 'J', 'F'], folded: ['B', 'D'] },
};

/**
 * 세션을 모를 때 — 명세 표의 기본 순서(A→J) 그대로, 접는 칸 없음(§15 화면 규칙(검수 반영)). 폭도 표 그대로라
 * A 9 · B 3 | C 5 · D 3 · E 4 | F 7 · G 2 · H 3 | I 6 · J 6 — 모든 줄이 12열이다.
 */
export const DEFAULT_RULE: SessionRule = { label: '기본 순서', first: [], folded: [] };

/** §15 매핑 표: 국장 phase → 행. 미장 phase 는 국장 CLOSED 일 때만 본다. */
const KR_PHASE_RULE: Record<string, SessionKey> = {
  REGULAR: 'kr_regular',
  NXT: 'kr_nxt',
  NXT_PRE: 'kr_pre',
  NXT_AFTER: 'kr_post',
};
const US_NIGHT_PHASES: readonly string[] = ['PRE', 'REGULAR', 'AFTER', 'DAY'];

export interface BoardBasis {
  key: SessionKey | null;
  rule: SessionRule;
  /** 배치를 고른 근거(백엔드 세션 원문) 또는 기본 순서를 둔 사유. */
  why: string;
}

/**
 * 백엔드 세션(market_session phase 원문) → 표의 세션(§15 매핑 표, 시간표로 추정하지 않음).
 * - 국장 REGULAR → 국장 정규 · NXT → 장전·장후 공통 행 · NXT_PRE / NXT_AFTER(생산자가 나눠 줄 때) → 장전 / 장후
 * - 국장 CLOSED 이고 미장 PRE·REGULAR·AFTER·DAY → 야간(미장)
 * - 그 밖·모름·STALE → 기본 순서
 */
export function boardBasis(ms: MarketSession | null, blankReason: string | null = null): BoardBasis {
  const fallback = (why: string): BoardBasis => ({ key: null, rule: DEFAULT_RULE, why });
  if (ms === null) return fallback(`세션 미상 — ${blankReason ?? 'market_session 없음'}`);
  if (ms.status === 'STALE') return fallback(`세션 미상 — ${ms.blank_reason ?? 'STALE'}`);
  const phases = `국장 ${ms.kr_phase ?? '미상'} · 미장 ${ms.us_phase ?? '미상'}`;
  const kr = ms.kr_phase !== null && Object.hasOwn(KR_PHASE_RULE, ms.kr_phase) ? KR_PHASE_RULE[ms.kr_phase] : null;
  if (kr) return { key: kr, rule: SESSION_RULES[kr], why: phases };
  if (ms.kr_phase === 'CLOSED' && ms.us_phase !== null && US_NIGHT_PHASES.includes(ms.us_phase)) {
    return { key: 'us_night', rule: SESSION_RULES.us_night, why: phases };
  }
  return fallback(`${phases} — 매핑 표에 없는 세션`);
}

export interface BoardCell {
  id: ZoneId;
  /** 12열 폭 · 6열 폭 — 줄마다 합이 열 수와 같다(순서를 지키면서 빈 칸 없이). */
  lg: number;
  md: number;
}

export interface BoardLayout {
  cells: BoardCell[];
  folded: ZoneId[];
}

/**
 * 순서대로 줄을 채운다 — 칸 폭은 §5.1 표 그대로다. 다음 칸이 넘치면 줄을 바꾼다. 세션 규칙이 칸을 접거나 순서를 바꿔 합이
 * 열 수에 못 미치게 된 줄만, 그 줄 안에서 비례로 늘려 채운다(정수 열, 나머지는 소수부가 큰 칸부터 — 같으면 앞 칸).
 * 딱 맞는 줄의 폭은 바꾸지 않는다. 칸 경계가 12열 격자선에 맞는다.
 */
function packRows(ids: readonly ZoneId[], width: (id: ZoneId) => number, max: number): { id: ZoneId; span: number }[][] {
  const rows: { id: ZoneId; span: number }[][] = [];
  let row: { id: ZoneId; span: number }[] = [];
  let used = 0;
  for (const id of ids) {
    const span = Math.max(1, Math.min(max, width(id)));
    if (row.length && used + span > max) {
      rows.push(row);
      row = [];
      used = 0;
    }
    row.push({ id, span });
    used += span;
  }
  if (row.length) rows.push(row);
  return rows.map((r) => fill(r, max));
}

function fill(row: { id: ZoneId; span: number }[], max: number): { id: ZoneId; span: number }[] {
  const used = row.reduce((s, c) => s + c.span, 0);
  if (used === max) return row;
  const exact = row.map((c) => (c.span * max) / used);
  const spans = exact.map((x) => Math.floor(x));
  let left = max - spans.reduce((s, x) => s + x, 0);
  const order = exact.map((x, i) => ({ i, frac: x - Math.floor(x) })).sort((a, b) => b.frac - a.frac || a.i - b.i);
  for (const { i } of order) {
    if (left === 0) break;
    spans[i] += 1;
    left -= 1;
  }
  return row.map((c, i) => ({ id: c.id, span: spans[i] }));
}

/**
 * 세션 규칙 → 칸 순서·폭(12열 · 6열)과 접힌 칸. 폰(760px 이하)은 CSS 가 한 열로 쌓는다.
 * 폭 = §5.1 표. B 가 펼쳐져 있으면 A 바로 뒤(A 옆)에 두고 A 는 9 — B 를 접는 세션에서는 A 12.
 */
export function resolveBoard(rule: SessionRule): BoardLayout {
  const ordered = [...rule.first, ...DEFAULT_ORDER.filter((id) => !rule.first.includes(id))];
  const opened = ordered.filter((id) => !rule.folded.includes(id));
  const bOpen = opened.includes('B');
  // B 는 늘 A 옆 — 펼쳐져 있으면 A 바로 뒤로.
  const open: ZoneId[] = bOpen ? opened.filter((id) => id !== 'B').flatMap((id): ZoneId[] => (id === 'A' ? ['A', 'B'] : [id])) : opened;
  if (bOpen && !open.includes('B')) open.push('B');
  const tableWidth = (id: ZoneId) => (id === 'A' && bOpen ? A_BESIDE_B : ZONES[id].lg);
  const lg = new Map(packRows(open, tableWidth, 12).flat().map((c) => [c.id, c.span]));
  const md = new Map(packRows(open, (id) => ZONES[id].md, 6).flat().map((c) => [c.id, c.span]));
  return {
    cells: open.map((id) => ({ id, lg: lg.get(id) ?? 12, md: md.get(id) ?? 6 })),
    folded: DEFAULT_ORDER.filter((id) => rule.folded.includes(id)),
  };
}

/**
 * A 시장 체온 골격 타일 수 — §14 ui.index_strip.v1 항목 12(생산자 골든의 `market` 으로 국장 6 · 미장 6). 값이 오면 TempZone 이
 * 항목의 `market` 으로 거른 실제 항목만 그린다(UI 가 시장을 정하지 않음).
 */
export const TILE_COUNT: Record<BriefMarket, number> = { all: 12, KR: 6, US: 6 };

/** C 칸 생산 모양(§15 — kr_rs.sectors 25 · us_sectors rows 11): 골격 행 수이자 값 목록 칸의 최소 높이(CLS 0). */
export const SECTOR_SHAPE = { KR: 25, US: 11 } as const;

/** C 섹터 강도 골격 막대 묶음 — 국장 RS · 미장 섹터 ETF(§5.1·§8). 통합은 둘 다. */
export function sectorGroups(market: BriefMarket): { label: string; rows: number }[] {
  const kr = { label: `국장 · RS ${SECTOR_SHAPE.KR}섹터`, rows: SECTOR_SHAPE.KR };
  const us = { label: `미장 · 섹터 ETF ${SECTOR_SHAPE.US}`, rows: SECTOR_SHAPE.US };
  return market === 'KR' ? [kr] : market === 'US' ? [us] : [kr, us];
}
