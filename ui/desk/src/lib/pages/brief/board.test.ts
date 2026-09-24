/**
 * 오늘 보드 구획 정의와 세션 규칙 — 구획마다 이름·표지·모델, 세션은 백엔드 값으로만 고르고 야간·외부 접기만 정하는지.
 * 세션 입력은 Rust 생산자 골든(safety now_a · now_b)을 계약 가드에 통과시킨 값이다(손으로 쓴 예제 없음).
 */
import { describe, expect, it } from 'vitest';
import { parseSafety, type MarketSession } from '../../data/contracts';
import { fixtureTopic } from '../../fixtures/index';
import { parseBriefMarket } from '../../router.svelte';
import { DEFAULT_RULE, SESSION_RULES, ZONES, boardBasis, sectorGroups } from './board';

type Loose = Record<string, any>;

function goldenSession(variant: 'a' | 'b', patch?: Partial<MarketSession>): MarketSession | null {
  const raw = structuredClone(fixtureTopic(variant, 'safety')) as Loose;
  if (patch) Object.assign(raw.data.market_session, patch);
  return parseSafety(raw).data.market_session;
}

describe('구획 정의 — 편집형 고정 배치(2026-09-24)', () => {
  it('구획 10개 = 이름 · 영문 표지 · 조회 모델을 모두 가진다', () => {
    expect(Object.keys(ZONES)).toEqual(['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J']);
    for (const z of Object.values(ZONES)) {
      expect(z.title.length).toBeGreaterThan(0);
      expect(z.eyebrow).toMatch(/^[A-Za-z ]+$/);
      expect(z.model).toMatch(/^ui\./);
    }
  });

  it('섹터 골격 묶음 — 통합은 국장·미장 둘, 시장 탭은 하나', () => {
    expect(sectorGroups('all').map((g) => g.rows)).toEqual([25, 11]);
    expect(sectorGroups('KR').map((g) => g.rows)).toEqual([25]);
    expect(sectorGroups('US').map((g) => g.rows)).toEqual([11]);
  });
});

describe('세션 규칙 — 야간·외부를 접을지만 정한다', () => {
  it('국장 정규·장후는 접고, 장전·NXT·야간(미장)은 편다', () => {
    expect(SESSION_RULES.kr_regular.foldNight).toBe(true);
    expect(SESSION_RULES.kr_post.foldNight).toBe(true);
    expect(SESSION_RULES.kr_pre.foldNight).toBe(false);
    expect(SESSION_RULES.kr_nxt.foldNight).toBe(false);
    expect(SESSION_RULES.us_night.foldNight).toBe(false);
  });

  it('세션을 모르면 아무것도 접지 않는다', () => {
    expect(DEFAULT_RULE.foldNight).toBe(false);
  });
});

describe('세션 선택은 백엔드 market_session 원문으로만', () => {
  it('골든 now_a(국장 REGULAR · 미장 DAY) → 국장 정규', () => {
    const b = boardBasis(goldenSession('a'));
    expect(b.key).toBe('kr_regular');
    expect(b.why).toBe('국장 REGULAR · 미장 DAY');
  });

  it('골든 now_b(STALE) → 기본 순서 + 생산자 사유 원문', () => {
    const session = goldenSession('b');
    if (session === null) throw new Error('골든 now_b 에 market_session 없음');
    expect(session.status).toBe('STALE');
    expect(session.blank_reason).toBeTruthy();
    const b = boardBasis(session);
    expect(b.key).toBeNull();
    expect(b.rule).toBe(DEFAULT_RULE);
    expect(b.why).toBe(`세션 미상 — ${session.blank_reason}`);
  });

  it('국장 CLOSED 이고 미장 PRE·REGULAR·AFTER·DAY → 야간(미장), 미장 CLOSED 는 기본 순서', () => {
    for (const us of ['PRE', 'REGULAR', 'AFTER', 'DAY']) {
      expect(boardBasis(goldenSession('a', { kr_phase: 'CLOSED', us_phase: us })).key).toBe('us_night');
    }
    const closed = boardBasis(goldenSession('a', { kr_phase: 'CLOSED', us_phase: 'CLOSED' }));
    expect(closed.key).toBeNull();
    expect(closed.why).toBe('국장 CLOSED · 미장 CLOSED — 매핑 표에 없는 세션');
  });

  it('국장 NXT → 장전·장후 공통 행(시계로 가르지 않음), 생산자가 나눠 준 NXT_PRE·NXT_AFTER → 장전·장후', () => {
    const nxt = boardBasis(goldenSession('a', { kr_phase: 'NXT' }));
    expect(nxt.key).toBe('kr_nxt');
    expect(nxt.why).toBe('국장 NXT · 미장 DAY');
    expect(boardBasis(goldenSession('a', { kr_phase: 'NXT_PRE' })).key).toBe('kr_pre');
    expect(boardBasis(goldenSession('a', { kr_phase: 'NXT_AFTER' })).key).toBe('kr_post');
  });

  it('모르는 국장 phase 는 기본 순서(원문을 사유에 그대로)', () => {
    const b = boardBasis(goldenSession('a', { kr_phase: 'HALT' }));
    expect(b.key).toBeNull();
    expect(b.why).toBe('국장 HALT · 미장 DAY — 매핑 표에 없는 세션');
  });

  it('market_session 이 없으면 기본 순서(최상위 blank_reason 이 있으면 그 원문)', () => {
    expect(boardBasis(null)).toEqual({ key: null, rule: DEFAULT_RULE, why: '세션 미상 — market_session 없음' });
    expect(boardBasis(null, '경로 불일치').why).toBe('세션 미상 — 경로 불일치');
  });
});

describe('브리핑 시장 주소 ?m=', () => {
  it('kr·us 만 시장, 없거나 모르는 값은 통합', () => {
    expect(parseBriefMarket('kr')).toBe('KR');
    expect(parseBriefMarket('us')).toBe('US');
    for (const v of [null, '', 'KR', 'all', 'jp']) expect(parseBriefMarket(v)).toBe('all');
  });
});
