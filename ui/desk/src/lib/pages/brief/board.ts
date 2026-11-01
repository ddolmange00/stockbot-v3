/**
 * 브리핑 · 오늘 보드 구획 정의와 세션 규칙 — 값은 없다. 배치는 TodayBoard 의 이름 붙은 격자 영역(편집형 고정 배치)이다.
 * 세션은 백엔드 값(ui.market_session.v1 — 거래소 달력 상태)만 쓴다 — 시계·시간표로 세션을 추정하지 않는다.
 */
import { reasonText } from '../../blank';
import { sessionRow, type MarketSessionData } from '../../data/marketSession';
import type { BriefMarket } from '../../router.svelte';

// B 시가 갭 = 2026-10-26 정민님 폰 점검에서 뺐다(검증된 예보 모델이 없어 칸이 "미지원 · 예보 없음" 사유 문장뿐이었다 — 공백 칸은 만들거나 지운다).
// I 세션 요약 = 2026-11-01 시안 A 에서 AI 시장 판독(S)으로 바뀌었다(DESK-1101 §5-10).
export type ZoneId = 'A' | 'C' | 'D' | 'E' | 'F' | 'J' | V2ZoneId;
/** v2(2026-10-21) 단계별 오늘 화면에 새로 선 구획 — 머리 이름과 원천은 `V2_ZONES`. */
export type V2ZoneId = 'K' | 'M' | 'N' | 'O' | 'Q' | 'R' | 'S';

/**
 * 2026-11-01 시안 A(DESK-1101 §5-2 · §5-10): K200 옵션(L)은 방향 근거의 풋/콜 한 줄 + 파생 탭으로, 자동매매(P)는 오늘 후보(O) 머리 한 줄로,
 * 세션 요약(I)은 AI 시장 판독(S)으로 옮겼다.
 */
export const V2_ZONES: Record<V2ZoneId, ZoneDef> = {
  K: { title: '방향 근거', model: 'ui.market_direction.v1 evidence · options_read' },
  M: { title: '관심종목 현황', model: 'ui.lists.v1 interest' },
  N: { title: '섹터 강도', model: 'ui.macro_panel.v1 SECTOR_ETF · KR_SECTOR' },
  O: { title: '오늘 후보', model: 'ui.ai_selection.v1 · ui.lists.v1 candidate · ui.runtime_auto.v1' },
  Q: { title: '장중 급변 · 상위 종목', model: 'ui.atlas_intraday.v1' },
  R: { title: '새로 올라온 후보', model: 'ui.alert_feed.v1 CANDIDATE' },
  S: { title: 'AI 시장 판독', model: 'ui.ai_selection.v1 market_read · ui.market_direction.v1' },
};

/** 파생 탭 주소(DESK-1101 §5-1 — 옵션 · 선물 · VKOSPI 정본, 파생 작업에서 탭을 만든다). 오늘은 풋/콜 한 줄에서 이리로 보낸다. */
export const DERIV_TAB = '/brief/deriv';
export type SessionKey = 'kr_pre' | 'kr_regular' | 'kr_post' | 'us_night';

export interface ZoneDef {
  title: string;
  /** 구획 머리의 영문 표지(고정폭 · 넓은 자간 — 시작화면 부제와 같은 결). */
  /** 그리는 조회 모델과 절(§14·§15). 값이 오기 전 머리 문구. */
  model: string;
}

export const ZONES: Record<Exclude<ZoneId, V2ZoneId>, ZoneDef> = {
  A: { title: '지수', model: 'ui.index_strip.v1 · ui.market_context.v1' },
  // 2026-10-12 정민님: '섹터 강도'(국장 = 퇴역 생산자 동결본) → 시장 지도 장중(섹터 → 분야 → 종목).
  C: { title: '시장 지도', model: 'ui.atlas_intraday.v1' },
  D: { title: '수급', model: 'ui.sector_flow.v1 flows' },
  // 2026-09-27 대표님: 오늘 일정은 핵심 이벤트로 합치고(F), 그 자리에 이 달 달력(E), 봇 칸 대신 보유(G — 봇 상태는 상단 바).
  E: { title: '일정', model: 'ui.calendar.v1' },
  F: { title: '핵심 이벤트', model: 'ui.event_radar.v1 top5 · ui.calendar.v1 오늘' },
  // G 보유 = 2026-10-25 정민님 "브리핑에 보유 넣지 마"로 뺐다(보유 = 자동매매). H 후보 상위 5 = O 러너 후보(진입선 가까운 순) 머리로 합쳤다.
  J: { title: '야간·외부', model: 'ui.briefing.v1 external' },
};

/**
 * 값이 오기 전 구획 머리 문구 — 비워 둔다(2026-10-25: 조회 모델 이름 `ui.briefing.v1 …` 이 화면에 코드로 보이던 것. 받는 중 ·
 * 조회 실패 · 형식 불일치는 구획 본문이 원인과 함께 그린다). `model` 은 코드 안 문서로만 남는다.
 */
export function zoneMeta(_def: ZoneDef): string {
  return '';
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
 * 오늘 보드 한 열 순서(2026-11-01 시안 A '판독 먼저' — DESK-1101 §5-2: 지수 타일 → AI 시장 판독 · 방향 근거 → 수급 꺾은선 → 시장 지도 ·
 * 업종 강도 → 오늘 후보 · 장중 급변 → 공시 · 뉴스 · 일정. 폰 한 열 = 같은 순서, TodayBoard 가 이 순서로 그린다).
 * 국장에만 서는 구획 = 야간·외부 · 수급(미장은 허용된 원천이 없음). 옵션 체인은 파생 탭(방향 근거에 풋/콜 한 줄). 보유는 없다(정민님 10-25).
 */
export function boardAreas(market: BriefMarket): string[] {
  const kr = market === 'KR';
  return [
    'tiles',
    'read',
    'direction',
    ...(kr ? ['night', 'flows'] : []),
    'map',
    'sectors',
    'cands',
    'fresh',
    'interest',
    'movers',
    'filings',
    'news',
    'events',
    'month',
  ];
}
