/**
 * 브리핑 · 오늘 보드 구획 정의와 세션 규칙 — 값은 없다. 배치는 TodayBoard 의 이름 붙은 격자 영역(편집형 고정 배치)이다.
 * 세션은 백엔드 값(ui.market_session.v1 — 거래소 달력 상태)만 쓴다 — 시계·시간표로 세션을 추정하지 않는다.
 */
import { reasonText } from '../../blank';
import { sessionRow, type MarketSessionData } from '../../data/marketSession';
import type { BriefMarket } from '../../router.svelte';

export type ZoneId = 'A' | 'B' | 'C' | 'D' | 'E' | 'F' | 'G' | 'H' | 'I' | 'J' | V2ZoneId;
/** v2(2026-10-21) 단계별 오늘 화면에 새로 선 구획 — 머리 이름과 원천은 `V2_ZONES`. */
export type V2ZoneId = 'K' | 'L' | 'M' | 'N' | 'O' | 'P' | 'Q' | 'R';

export const V2_ZONES: Record<V2ZoneId, ZoneDef> = {
  K: { title: '시장 방향 · 근거', model: 'ui.index_strip.v1 · ui.macro_panel.v1 · ui.market_context.v1' },
  L: { title: 'K200 옵션', model: 'ui.macro_panel.v1 k200_options' },
  M: { title: '관심종목 현황', model: 'ui.lists.v1 interest' },
  N: { title: '섹터 강도', model: 'ui.macro_panel.v1 SECTOR_ETF · KR_SECTOR' },
  O: { title: '집중 종목 · 진입선 근처', model: 'ui.lists.v1 candidate' },
  P: { title: '자동매매', model: 'ui.runtime_auto.v1' },
  Q: { title: '장중 급변 · 상위 종목', model: 'ui.atlas_intraday.v1' },
  R: { title: '새로 올라온 후보', model: 'ui.alert_feed.v1 CANDIDATE' },
};
export type SessionKey = 'kr_pre' | 'kr_regular' | 'kr_post' | 'us_night';

export interface ZoneDef {
  title: string;
  /** 구획 머리의 영문 표지(고정폭 · 넓은 자간 — 시작화면 부제와 같은 결). */
  /** 그리는 조회 모델과 절(§14·§15). 값이 오기 전 머리 문구. */
  model: string;
}

export const ZONES: Record<Exclude<ZoneId, V2ZoneId>, ZoneDef> = {
  A: { title: '시장', model: 'ui.index_strip.v1' },
  B: { title: '시가 갭', model: 'ui.briefing.v1 gap_forecast' },
  // 2026-10-12 정민님: '섹터 강도'(국장 = 퇴역 생산자 동결본) → 시장 지도 장중(섹터 → 분야 → 종목).
  C: { title: '시장 지도', model: 'ui.atlas_intraday.v1' },
  D: { title: '수급', model: 'ui.sector_flow.v1 flows' },
  // 2026-09-27 대표님: 오늘 일정은 핵심 이벤트로 합치고(F), 그 자리에 이 달 달력(E), 봇 칸 대신 보유(G — 봇 상태는 상단 바).
  E: { title: '일정', model: 'ui.calendar.v1' },
  F: { title: '핵심 이벤트', model: 'ui.event_radar.v1 top5 · ui.calendar.v1 오늘' },
  G: { title: '보유', model: 'ui.runtime_auto.v1 positions' },
  H: { title: '후보 상위 5', model: 'ui.candidate_row.v1 top5' },
  I: { title: '세션 요약', model: 'ui.briefing.v1 session_summary' },
  J: { title: '야간·외부', model: 'ui.briefing.v1 external' },
};

/** 값이 오기 전 구획 머리 문구 — 받을 조회 모델 이름(값이 오면 구획 상태 한 줄로 바뀐다). */
export function zoneMeta(def: ZoneDef): string {
  return def.model;
}

/**
 * 세션에 따라 바뀌는 것 — 오늘 보드는 편집형 고정 배치다(2026-09-24 대표님 "제일 중요한 요약이 너무 밑에 가있고": 세션 요약이
 * 늘 맨 위). 세션은 J 야간·외부를 펼칠지만 정한다(§5.1 "야간 외 세션엔 한 줄로 접힘", 장전은 펼침). 세션은 백엔드 값만.
 */
export interface SessionRule {
  label: string;
  /** J 야간·외부를 접는가. */
  foldNight: boolean;
}

export const SESSION_RULES: Record<SessionKey, SessionRule> = {
  kr_pre: { label: '국장 장전', foldNight: false },
  kr_regular: { label: '국장 정규', foldNight: true },
  kr_post: { label: '국장 장후', foldNight: true },
  us_night: { label: '야간(미장)', foldNight: false },
};

/** 세션을 모를 때 — 아무것도 접지 않는다(§15 화면 규칙(검수 반영)). */
export const DEFAULT_RULE: SessionRule = { label: '기본', foldNight: false };

/** §15 매핑 표: 국장 달력 상태 → 행. 미장 상태는 국장 CLOSED 일 때만 본다. */
const KR_STATE_RULE: Record<string, SessionKey> = {
  PRE_OPEN: 'kr_pre',
  OPEN_AUCTION: 'kr_pre',
  REGULAR: 'kr_regular',
  CLOSE_AUCTION: 'kr_regular',
  AFTER_HOURS: 'kr_post',
};
const US_NIGHT_STATES: readonly string[] = ['PRE_OPEN', 'REGULAR', 'AFTER_HOURS'];

export interface BoardBasis {
  key: SessionKey | null;
  rule: SessionRule;
  /** 규칙을 고른 근거(백엔드 세션 원문) 또는 기본을 둔 사유. */
  why: string;
}

/**
 * 백엔드 세션(ui.market_session.v1 시장별 `state` 원문) → 표의 세션(§15 매핑 표, 시간표로 추정하지 않음).
 * - 국장 PRE_OPEN·OPEN_AUCTION → 장전 · REGULAR·CLOSE_AUCTION → 국장 정규 · AFTER_HOURS → 장후
 * - 국장 CLOSED 이고 미장 PRE_OPEN·REGULAR·AFTER_HOURS → 야간(미장)
 * - 그 밖·모름(NOT_READY) → 기본
 */
export function boardBasis(ms: MarketSessionData | null, blankReason: string | null = null): BoardBasis {
  const fallback = (why: string): BoardBasis => ({ key: null, rule: DEFAULT_RULE, why });
  if (ms === null) return fallback(`세션 판정 불가 — ${blankReason ?? 'ui.market_session.v1 없음'}`);
  const kr = sessionRow(ms, 'KR');
  const us = sessionRow(ms, 'US');
  if (kr === null || kr.status !== 'READY' || kr.state === null) {
    return fallback(`세션 판정 불가 — ${kr?.blank_reason ?? ms.blank_reason ?? '국장 세션 없음'}`);
  }
  const usState = us !== null && us.status === 'READY' ? us.state : null;
  const states = `국장 ${kr.state} · 미장 ${usState ?? reasonText(us?.blank_reason, us && us.status !== 'READY' ? us.status : null)}`;
  const key = Object.hasOwn(KR_STATE_RULE, kr.state) ? KR_STATE_RULE[kr.state] : null;
  if (key) return { key, rule: SESSION_RULES[key], why: states };
  if (kr.state === 'CLOSED' && usState !== null && US_NIGHT_STATES.includes(usState)) {
    return { key: 'us_night', rule: SESSION_RULES.us_night, why: states };
  }
  return fallback(`${states} — 매핑 표에 없는 세션`);
}

/**
 * 세션이 고르는 브리핑 시장(2026-10-12 통합 제거): 국장 장전·정규·장후 → 국장, 야간(미장) → 미장, 모름 → `null`(지금 시장 유지).
 * 주소에 시장이 없을 때 첫 진입에만 쓴다(`router.followSession`).
 */
export function sessionMarket(basis: BoardBasis): BriefMarket | null {
  if (basis.key === null) return null;
  return basis.key === 'us_night' ? 'US' : 'KR';
}

/**
 * 보드 격자 영역(TodayBoard 의 이름 붙은 영역, 위→아래 · 왼→오른) — 탭마다 다른 것은 국장 탭뿐: 수급(flows — 국장 원천만,
 * 2026-09-27 대표님 "통합에서 수급 빼고 국장은 시장과 수급을 한 줄에")과 야간·외부(night — 국장 종목만).
 */
export function boardAreas(market: BriefMarket): string[] {
  const kr = market === 'KR';
  // 좁은 화면(폰) 순서 = TERDIEN 시안 PhoneBrief: 요약 → 시장 → 보유 → 섹터 → 핵심 이벤트 → 시가 갭 → 후보 → 수급(국장) → 일정 → 야간(국장).
  return ['summary', 'market', 'side', 'sectors', 'events', 'gap', 'cands', ...(kr ? ['flows'] : []), 'today', ...(kr ? ['night'] : [])];
}

/**
 * 넓은 화면 = 위 두 열 · 시장판(전체 폭) · 아래 두 열(2026-10-07 대표님 "브리핑 오른쪽이 비었다" — 크립토 데스크처럼).
 * 왼쪽 = 시장 해석(요약 · 섹터 · 이벤트 · 갭 예보), 오른쪽 = 내 상황과 일정(보유 · 달력 · 후보 · 수급 · 야간). 열마다 따로 쌓여
 * 한쪽이 짧아도 빈 행이 생기지 않는다. 시장판은 지수 칸이 많아 전체 폭(좁히면 가로로 넘친다). 좁은 화면은 `boardAreas` 순서의 한 열.
 */
export interface BoardBands {
  top: { main: string[]; side: string[] };
  band: string[];
  bottom: { main: string[]; side: string[] };
}

export function boardColumns(market: BriefMarket): BoardBands {
  const kr = market === 'KR';
  return {
    top: { main: ['summary'], side: ['side', 'today'] },
    band: ['market'],
    // TERDIEN 시안(2026-10-19): 아래 왼쪽 = 시장 지도 · 핵심 이벤트, 오른쪽 = 시가 갭 · 후보 · 수급 · 야간·외부.
    bottom: { main: ['sectors', 'events'], side: ['gap', 'cands', ...(kr ? ['flows', 'night'] : [])] },
  };
}

/** C 시장 지도 생산 모양(분류표 섹터 12 — config/atlas_taxonomy.v1.json): 골격 행 수이자 섹터 목록 칸의 최소 높이(CLS 0). */
export const MAP_SHAPE = { KR: 12, US: 12 } as const;
