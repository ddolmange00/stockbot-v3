/**
 * 오늘 보드 배치(§5.1) — 폭 표·세션 표를 그대로 옮겼는지, 줄마다 열 합이 맞는지, 세션은 백엔드 값으로만 고르는지.
 * 세션 입력은 Rust 생산자 골든(safety now_a · now_b)을 계약 가드에 통과시킨 값이다(손으로 쓴 예제 없음).
 */
import { describe, expect, it } from 'vitest';
import { parseSafety, type MarketSession } from '../../data/contracts';
import { fixtureTopic } from '../../fixtures/index';
import { parseBriefMarket } from '../../router.svelte';
import { A_BESIDE_B, DEFAULT_RULE, SESSION_RULES, ZONES, boardBasis, resolveBoard, type SessionRule } from './board';

type Loose = Record<string, any>;

function goldenSession(variant: 'a' | 'b', patch?: Partial<MarketSession>): MarketSession | null {
  const raw = structuredClone(fixtureTopic(variant, 'safety')) as Loose;
  if (patch) Object.assign(raw.data.market_session, patch);
  return parseSafety(raw).data.market_session;
}

const spans = (rule: SessionRule, key: 'lg' | 'md') => resolveBoard(rule).cells.map((c) => `${c.id}${c[key]}`).join(' ');

describe('폭 표(§5.1)', () => {
  it('12열 폭 = 명세 표 그대로(A12 C5 D3 E4 F7 G2 H3 I6 J6)', () => {
    expect(Object.entries(ZONES).map(([id, z]) => `${id}${z.lg}`).join(' ')).toBe('A12 B3 C5 D3 E4 F7 G2 H3 I6 J6');
  });

  it('기본 순서(세션 모름) = A→J · 접는 칸 없음 · 폭은 표 그대로 — B 는 A 옆(A 9 + B 3), 모든 줄이 12열이라 늘리는 칸이 없다', () => {
    expect(spans(DEFAULT_RULE, 'lg')).toBe('A9 B3 C5 D3 E4 F7 G2 H3 I6 J6');
    expect(resolveBoard(DEFAULT_RULE).folded).toEqual([]);
    expect(spans(DEFAULT_RULE, 'md')).toBe('A6 B6 C6 D3 E3 F6 G3 H3 I3 J3');
    // A 를 뺀 모든 칸이 §5.1 표 폭 그대로(A 는 B 옆이라 9).
    for (const c of resolveBoard(DEFAULT_RULE).cells) expect(c.lg).toBe(c.id === 'A' ? A_BESIDE_B : ZONES[c.id].lg);
  });

  it('B 를 접는 세션에서는 A 12 · B 를 펴는 세션(장전)은 A 9 + B 3 이 한 줄', () => {
    for (const key of ['kr_regular', 'kr_nxt', 'kr_post', 'us_night'] as const) {
      expect(resolveBoard(SESSION_RULES[key]).folded).toContain('B');
      expect(resolveBoard(SESSION_RULES[key]).cells[0]).toMatchObject({ id: 'A', lg: 12 });
    }
    expect(resolveBoard(SESSION_RULES.kr_pre).cells.slice(0, 2)).toEqual([
      { id: 'A', lg: 9, md: 6 },
      { id: 'B', lg: 3, md: 6 },
    ]);
  });

  it('칸이 접히거나 순서가 바뀌어 비는 줄만 그 줄 안에서 채운다 — 딱 맞는 줄은 표 폭 그대로(국장 정규: C·D 줄과 E·I 줄만 늘고 F·G·H 는 7·2·3)', () => {
    const cells = new Map(resolveBoard(SESSION_RULES.kr_regular).cells.map((c) => [c.id, c.lg]));
    expect([cells.get('F'), cells.get('G'), cells.get('H')]).toEqual([ZONES.F.lg, ZONES.G.lg, ZONES.H.lg]);
    expect((cells.get('C') ?? 0) + (cells.get('D') ?? 0)).toBe(12);
    expect((cells.get('E') ?? 0) + (cells.get('I') ?? 0)).toBe(12);
  });
});

describe('세션 표(§5.1) — 먼저 보이는 칸·접히는 칸', () => {
  it('국장 정규: A C D F G H 먼저, B·J 접힘, 모자란 줄은 12열 격자에 맞게 늘림', () => {
    expect(spans(SESSION_RULES.kr_regular, 'lg')).toBe('A12 C8 D4 F7 G2 H3 E5 I7');
    expect(resolveBoard(SESSION_RULES.kr_regular).folded).toEqual(['B', 'J']);
  });

  it('NXT(장전·장후 공통, §15): A E F I C 먼저, D·B 접힘', () => {
    expect(spans(SESSION_RULES.kr_nxt, 'lg')).toBe('A12 E4 F8 I7 C5 G2 H3 J7');
    expect(resolveBoard(SESSION_RULES.kr_nxt).folded).toEqual(['B', 'D']);
  });

  it('국장 장전: A 9열 옆에 B 3열, D 접힘', () => {
    expect(spans(SESSION_RULES.kr_pre, 'lg')).toBe('A9 B3 E4 F8 J7 C5 G2 H3 I7');
    expect(resolveBoard(SESSION_RULES.kr_pre).folded).toEqual(['D']);
  });

  it('국장 장후: A C D I E 먼저, B·J 접힘', () => {
    expect(spans(SESSION_RULES.kr_post, 'lg')).toBe('A12 C8 D4 I7 E5 F7 G2 H3');
    expect(resolveBoard(SESSION_RULES.kr_post).folded).toEqual(['B', 'J']);
  });

  it('야간(미장): A E J F 먼저, B·D 접힘', () => {
    expect(spans(SESSION_RULES.us_night, 'lg')).toBe('A12 E5 J7 F7 C5 G2 H3 I7');
    expect(resolveBoard(SESSION_RULES.us_night).folded).toEqual(['B', 'D']);
  });

  it('모든 규칙에서 줄마다 열 합 = 12(데스크톱) · 6(1100px 이하) — 줄 경계를 넘는 칸 없음, 칸은 한 번씩만', () => {
    for (const rule of [DEFAULT_RULE, ...Object.values(SESSION_RULES)]) {
      const { cells, folded } = resolveBoard(rule);
      for (const [key, max] of [['lg', 12], ['md', 6]] as const) {
        let sum = 0;
        for (const c of cells) {
          sum += c[key];
          expect(sum).toBeLessThanOrEqual(max);
          if (sum === max) sum = 0;
        }
        expect(sum).toBe(0);
      }
      const ids = [...cells.map((c) => c.id), ...folded];
      expect(ids.length).toBe(10);
      expect(new Set(ids).size).toBe(10);
    }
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
