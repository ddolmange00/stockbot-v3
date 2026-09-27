/**
 * 브리핑 · 오늘 보드 구획 정의와 세션 규칙 — 값은 없다. 배치는 TodayBoard 의 이름 붙은 격자 영역(편집형 고정 배치)이다.
 * 세션은 백엔드 값(ui.safety.v1 market_session)만 쓴다 — 시계·시간표로 세션을 추정하지 않는다.
 */
import type { MarketSession } from '../../data/contracts';
import type { BriefMarket } from '../../router.svelte';

export type ZoneId = 'A' | 'B' | 'C' | 'D' | 'E' | 'F' | 'G' | 'H' | 'I' | 'J';
export type SessionKey = 'kr_pre' | 'kr_nxt' | 'kr_regular' | 'kr_post' | 'us_night';

export interface ZoneDef {
  title: string;
  /** 구획 머리의 영문 표지(고정폭 · 넓은 자간 — 시작화면 부제와 같은 결). */
  eyebrow: string;
  /** 그리는 조회 모델과 절(§14·§15). 값이 오기 전 머리 문구. */
  model: string;
}

export const ZONES: Record<ZoneId, ZoneDef> = {
  A: { title: '시장', eyebrow: 'Market', model: 'ui.index_strip.v1' },
  B: { title: '시가 갭 예보', eyebrow: 'Gap forecast', model: 'ui.briefing.v1 gap_forecast' },
  C: { title: '섹터 강도', eyebrow: 'Sectors', model: 'ui.sector_flow.v1 kr_rs · us_sectors' },
  D: { title: '수급', eyebrow: 'Flows', model: 'ui.sector_flow.v1 flows' },
  // 2026-09-27 대표님: 오늘 일정은 핵심 이벤트로 합치고(F), 그 자리에 이 달 달력(E), 봇 칸 대신 보유(G — 봇 상태는 상단 바).
  E: { title: '일정 달력', eyebrow: 'Calendar', model: 'ui.calendar.v1' },
  F: { title: '핵심 이벤트', eyebrow: 'Events', model: 'ui.event_radar.v1 top5 · ui.calendar.v1 오늘' },
  G: { title: '보유', eyebrow: 'Holdings', model: 'ui.runtime_auto.v1 positions' },
  H: { title: '후보', eyebrow: 'Candidates', model: 'ui.candidate_row.v1 top5' },
  I: { title: '세션 요약', eyebrow: 'Session brief', model: 'ui.briefing.v1 session_summary' },
  J: { title: '야간·외부', eyebrow: 'Night context', model: 'ui.briefing.v1 external' },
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
  kr_nxt: { label: 'NXT(장전·장후 공통)', foldNight: false },
  kr_regular: { label: '국장 정규', foldNight: true },
  kr_post: { label: '국장 장후', foldNight: true },
  us_night: { label: '야간(미장)', foldNight: false },
};

/** 세션을 모를 때 — 아무것도 접지 않는다(§15 화면 규칙(검수 반영)). */
export const DEFAULT_RULE: SessionRule = { label: '기본', foldNight: false };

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
  /** 규칙을 고른 근거(백엔드 세션 원문) 또는 기본을 둔 사유. */
  why: string;
}

/**
 * 백엔드 세션(market_session phase 원문) → 표의 세션(§15 매핑 표, 시간표로 추정하지 않음).
 * - 국장 REGULAR → 국장 정규 · NXT → 장전·장후 공통 행 · NXT_PRE / NXT_AFTER(생산자가 나눠 줄 때) → 장전 / 장후
 * - 국장 CLOSED 이고 미장 PRE·REGULAR·AFTER·DAY → 야간(미장)
 * - 그 밖·모름·STALE → 기본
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

/**
 * 보드 격자 영역(TodayBoard 의 이름 붙은 영역, 위→아래 · 왼→오른) — 탭마다 다른 것은 국장 탭뿐: 수급(flows — 국장 원천만,
 * 2026-09-27 대표님 "통합에서 수급 빼고 국장은 시장과 수급을 한 줄에")과 야간·외부(night — 국장 종목만).
 */
export function boardAreas(market: BriefMarket): string[] {
  const kr = market === 'KR';
  return ['summary', 'side', 'market', ...(kr ? ['flows'] : []), 'sectors', 'today', 'events', 'cands', 'gap', ...(kr ? ['night'] : [])];
}

/** C 칸 생산 모양(§15 — kr_rs.sectors 25 · us_sectors rows 11): 골격 행 수이자 값 목록 칸의 최소 높이(CLS 0). */
export const SECTOR_SHAPE = { KR: 25, US: 11 } as const;

/** C 섹터 강도 골격 막대 묶음 — 국장 RS · 미장 섹터 ETF(§5.1·§8). 통합은 둘 다. */
export function sectorGroups(market: BriefMarket): { label: string; rows: number }[] {
  const kr = { label: `국장 · RS ${SECTOR_SHAPE.KR}섹터`, rows: SECTOR_SHAPE.KR };
  const us = { label: `미장 · 섹터 ETF ${SECTOR_SHAPE.US}`, rows: SECTOR_SHAPE.US };
  return market === 'KR' ? [kr] : market === 'US' ? [us] : [kr, us];
}
