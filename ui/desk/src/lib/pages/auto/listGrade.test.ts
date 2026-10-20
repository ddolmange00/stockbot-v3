/** 러너 목록 카드 등급(`listGrade.ts`) — 같은 후보 id 의 목록 행 등급을 옮기기만, 없으면 그 까닭(서버 사유 · 받는 중 · 받지 못함 · 목록 밖). */
import { describe, expect, it } from 'vitest';
import type { ListBlock, ListRow } from '../../data/lists';
import { headClause } from '../../blank';
import { listGradeCell, listRowOf } from './listGrade';

const row = (id: string, extra: Partial<ListRow> = {}): ListRow =>
  ({
    candidate_id: id,
    instrument_id: `US:${id}`,
    symbol: id,
    name: null,
    strategy_id: 'S04_SWING_BREAKOUT',
    list: 'WATCH',
    entry_state: 'WATCH',
    score_basis: 'PREVIEW',
    first_filter: 'UNJUDGED',
    playbook: null,
    grade: 'D',
    c_ppm: 412_300,
    p_ppm: null,
    s_ppm: null,
    coverage_s_ppm: null,
    story_context: null,
    arm_distance_atr_ppm: null,
    entry: null,
    structure_floor: null,
    stop: null,
    entry_distance_bp: null,
    stop_distance_bp: null,
    expires_at: null,
    since: null,
    quote: null,
    latest_news: null,
    next_event: null,
    latest_alert: null,
    flags: null,
    why: { p_ppm: '플레이북 점수 없음' },
    ...extra,
  }) as ListRow;

const block = (items: ListRow[] | null, blank: string | null = null): ListBlock => ({ count: items?.length ?? null, items, blank_reason: blank });

describe('러너 목록 카드 등급', () => {
  it('목록 행의 서버 등급 그대로(D 포함) — 툴팁에 카드 출처 · 점수', () => {
    const lists = { watch: block([row('AAPL')]), candidate: block([]) };
    const g = listGradeCell(lists, null, 'AAPL');
    expect(g).toMatchObject({ text: 'D', grade: 'D' });
    expect(g.tip).toContain('미리보기 카드');
    expect(g.tip).toContain('C 41.23%');
    expect(g.tip).toContain('P 없음(플레이북 점수 없음)');
  });

  it('등급이 빈 행은 서버 사유 · 목록 밖 · 블록을 못 읽음 · 받는 중 · 받지 못함', () => {
    const lists = { watch: block([row('MSFT', { grade: null, why: { grade: '카드 없음 — 미리보기 점수 전' } })]), candidate: block([]) };
    expect(listGradeCell(lists, null, 'MSFT')).toEqual({ text: '—', grade: null, tip: '카드 없음 — 미리보기 점수 전' });
    expect(listGradeCell(lists, null, 'NVDA').tip).toContain('목록(워치 · 후보) 밖');
    expect(listGradeCell({ watch: block(null, '옛 판'), candidate: block([]) }, null, 'NVDA').tip).toBe('옛 판');
    expect(listGradeCell(null, null, 'NVDA').tip).toBe('러너 목록 받는 중');
    expect(listGradeCell(null, '20초 안에 응답이 없음', 'NVDA').tip).toContain('20초');
  });

  it('후보 블록이 먼저', () => {
    const lists = { watch: block([row('AMD', { grade: 'C' })]), candidate: block([row('AMD', { grade: 'B', list: 'CANDIDATE' })]) };
    expect(listRowOf(lists, 'AMD')?.grade).toBe('B');
  });
});

describe('headClause — 첫 " — " 앞을 글자로, 문장 전체는 툴팁(자르지 않음)', () => {
  it('나눔 · 나눌 곳 없음 · 빈 값', () => {
    expect(headClause('러너 시나리오 전 — 러너 가격 아직 없음')).toEqual({ head: '러너 시나리오 전', tip: '러너 시나리오 전 — 러너 가격 아직 없음' });
    expect(headClause('짧은 말')).toEqual({ head: '짧은 말', tip: null });
    expect(headClause(null)).toEqual({ head: '', tip: null });
  });
});
