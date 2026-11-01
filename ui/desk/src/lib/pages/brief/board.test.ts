/**
 * 오늘 보드 구획 정의와 세션 규칙 — 구획마다 이름·표지·모델, 세션은 백엔드 값으로만 고르고 야간·외부 접기만 정하는지.
 * 세션 입력은 Rust 생산자 골든(market_session now_a · now_b)을 계약 가드에 통과시킨 값이다(손으로 쓴 예제 없음).
 */
import { describe, expect, it } from 'vitest';
import { parseMarketSession, type MarketSessionData, type MarketSessionRow } from '../../data/marketSession';
import { fixtureTopic } from '../../fixtures/index';
import { parseBriefMarket } from '../../router.svelte';
import { DEFAULT_RULE, SESSION_RULES, V2_ZONES, ZONES, boardBasis, sessionMarket } from './board';

type Loose = Record<string, any>;

/** 골든(now_a = 국장 REGULAR · 미장 CLOSED)의 시장 줄을 고쳐 계약 가드에 다시 통과시킨다. */
function goldenSession(variant: 'a' | 'b', patch?: { KR?: Partial<MarketSessionRow>; US?: Partial<MarketSessionRow> }): MarketSessionData {
  const raw = structuredClone(fixtureTopic(variant, 'marketSession')) as Loose;
  for (const row of raw.data.markets as Loose[]) {
    const p = patch?.[row.market as 'KR' | 'US'];
    if (p) Object.assign(row, p);
  }
  return parseMarketSession(raw).data;
}

describe('구획 정의 — 편집형 고정 배치(2026-09-24)', () => {
  it('구획 = 이름 · 조회 모델을 모두 가진다(영문 표지 없음)', () => {
    // B 시가 갭은 2026-10-26 뺐다(검증된 예보 모델 없음 — 사유 문장만 서던 칸). I 세션 요약은 11-01 AI 시장 판독(S)으로.
    expect(Object.keys(ZONES)).toEqual(['A', 'C', 'D', 'E', 'F', 'J']);
    expect(Object.keys(V2_ZONES)).toEqual(['K', 'M', 'N', 'O', 'Q', 'R', 'S']);
    for (const z of [...Object.values(ZONES), ...Object.values(V2_ZONES)]) {
      expect(z.title.length).toBeGreaterThan(0);
      expect(z).not.toHaveProperty('eyebrow');
      expect(z.model).toMatch(/^ui\./);
    }
  });

  it('시안 A 이름 — 오늘 후보 · AI 시장 판독 · 방향 근거', () => {
    expect([V2_ZONES.O.title, V2_ZONES.S.title, V2_ZONES.K.title]).toEqual(['오늘 후보', 'AI 시장 판독', '방향 근거']);
  });

  it('C 칸 = 시장 지도(장중) — 퇴역한 국장 섹터 RS 대신', () => {
    expect(ZONES.C).toEqual({ title: '시장 지도', model: 'ui.atlas_intraday.v1' });
  });
});

describe('세션 규칙 — 야간·외부를 접을지만 정한다', () => {
  it('국장 정규·장후는 접고, 장전·야간(미장)은 편다', () => {
    expect(SESSION_RULES.kr_regular.foldNight).toBe(true);
    expect(SESSION_RULES.kr_post.foldNight).toBe(true);
    expect(SESSION_RULES.kr_pre.foldNight).toBe(false);
    expect(SESSION_RULES.us_night.foldNight).toBe(false);
  });

  it('세션을 모르면 아무것도 접지 않는다', () => {
    expect(DEFAULT_RULE.foldNight).toBe(false);
  });
});

describe('세션 선택은 백엔드 ui.market_session.v1 상태 원문으로만', () => {
  it('골든 now_a(국장 REGULAR · 미장 CLOSED) → 국장 정규', () => {
    const b = boardBasis(goldenSession('a'));
    expect(b.key).toBe('kr_regular');
    expect(b.why).toBe('국장 REGULAR · 미장 CLOSED');
  });

  it('골든 now_b(국장 휴장 CLOSED · 미장 CLOSED) → 기본 순서', () => {
    const b = boardBasis(goldenSession('b'));
    expect(b.key).toBeNull();
    expect(b.rule).toBe(DEFAULT_RULE);
    expect(b.why).toBe('국장 CLOSED · 미장 CLOSED — 매핑 표에 없는 세션');
  });

  it('국장 장전·시가호가 → 장전, 종가호가 → 정규, 장후 시간외 → 장후', () => {
    expect(boardBasis(goldenSession('a', { KR: { state: 'PRE_OPEN' } })).key).toBe('kr_pre');
    expect(boardBasis(goldenSession('a', { KR: { state: 'OPEN_AUCTION' } })).key).toBe('kr_pre');
    expect(boardBasis(goldenSession('a', { KR: { state: 'CLOSE_AUCTION' } })).key).toBe('kr_regular');
    expect(boardBasis(goldenSession('a', { KR: { state: 'AFTER_HOURS' } })).key).toBe('kr_post');
  });

  it('국장 CLOSED 이고 미장 PRE_OPEN·REGULAR·AFTER_HOURS → 야간(미장)', () => {
    for (const us of ['PRE_OPEN', 'REGULAR', 'AFTER_HOURS'] as const) {
      expect(boardBasis(goldenSession('a', { KR: { state: 'CLOSED' }, US: { state: us } })).key).toBe('us_night');
    }
  });

  it('달력이 없는 국장(NOT_READY)은 기본 순서 + 서버 사유 원문', () => {
    const b = boardBasis(goldenSession('a', { KR: { status: 'NOT_READY', state: null, blank_reason: '달력 범위 밖' } }));
    expect(b.key).toBeNull();
    expect(b.why).toBe('세션 판정 불가 — 달력 범위 밖');
  });

  it('국장 HALTED(달력이 내지 않는 사건)는 기본 순서(원문을 사유에 그대로)', () => {
    const b = boardBasis(goldenSession('a', { KR: { state: 'HALTED' } }));
    expect(b.key).toBeNull();
    expect(b.why).toBe('국장 HALTED · 미장 CLOSED — 매핑 표에 없는 세션');
  });

  it('세션 모델이 없으면 기본 순서(사유가 있으면 그 원문)', () => {
    expect(boardBasis(null)).toEqual({ key: null, rule: DEFAULT_RULE, why: '세션 판정 불가 — ui.market_session.v1 없음' });
    expect(boardBasis(null, '조회 실패').why).toBe('세션 판정 불가 — 조회 실패');
  });
});

describe('브리핑 시장 주소 ?m=', () => {
  it('kr·us 만 시장, 없거나 모르는 값(옛 all 포함)은 null — 세션이 고른다(통합 없음)', () => {
    expect(parseBriefMarket('kr')).toBe('KR');
    expect(parseBriefMarket('us')).toBe('US');
    for (const v of [null, '', 'KR', 'all', 'jp']) expect(parseBriefMarket(v)).toBeNull();
  });

  it('세션이 고르는 시장 — 국장 장전·정규·장후 = 국장, 야간 = 미장, 모름 = null', () => {
    expect(sessionMarket({ key: 'kr_pre', rule: SESSION_RULES.kr_pre, why: '' })).toBe('KR');
    expect(sessionMarket({ key: 'kr_regular', rule: SESSION_RULES.kr_regular, why: '' })).toBe('KR');
    expect(sessionMarket({ key: 'kr_post', rule: SESSION_RULES.kr_post, why: '' })).toBe('KR');
    expect(sessionMarket({ key: 'us_night', rule: SESSION_RULES.us_night, why: '' })).toBe('US');
    expect(sessionMarket({ key: null, rule: DEFAULT_RULE, why: '' })).toBeNull();
  });
});
