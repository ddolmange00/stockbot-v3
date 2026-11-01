/** `ui.lists.v1` 가드(DESK-1018 §3.7 C9) — 세 목록, 공통 칸, 사유 문장, 이동, 옛 판(null + 사유), 종목 묶기 · 오늘 빠짐. */
import { describe, expect, it } from 'vitest';
import { bySymbol, droppedToday, fetchLists, parseLists } from './lists';

const why = (text: string, code = 'NOT_READY') => ({ code, text });

function row(candidate: string, symbol: string, list: 'WATCH' | 'CANDIDATE', extra: Record<string, unknown> = {}) {
  return {
    candidate_id: candidate,
    instrument_id: symbol,
    symbol,
    name: symbol === '005930' ? '삼성전자' : 'SK하이닉스',
    strategy_id: 'kr_swing_v1',
    list,
    entry_state: list === 'WATCH' ? 'WATCH' : 'ARMED',
    score_basis: 'PREVIEW',
    first_filter: 'UNJUDGED',
    first_filter_blank_reason: why('첫 거르개 판정을 아직 내지 않음'),
    scenario_id: `sc-${candidate}`,
    scenario_revision: 1,
    playbook: 'PB_PULL',
    grade: 'A',
    c_ppm: null,
    c_ppm_blank_reason: { code: 'NOT_READY', text: '미리보기 점수를 아직 계산하지 않음', cause: { owner: 'lists', code: 'LISTS_PREVIEW_NOT_COMPUTED', args: {} } },
    p_ppm: 720_000,
    s_ppm: 550_000,
    coverage_s_ppm: 800_000,
    story_context: 'BREAKOUT',
    arm_distance_atr_ppm: null,
    arm_distance_atr_ppm_blank_reason: why('진입 커널이 무장선 거리를 아직 내지 않음'),
    entry: '71000',
    structure_floor: '69000',
    stop: '68500',
    entry_distance_bp: 140,
    stop_distance_bp: -350,
    expires_at: '2026-10-23T06:30:00.000000Z',
    since: '2026-10-16T00:30:00.000000Z',
    published_at: '2026-10-16T05:00:00.000000Z',
    latest_alert: { kind: 'CANDIDATE_ARMED', tier: 3, tier_code: 'CANDIDATE', at: '2026-10-16T00:40:00.000000Z', muted: false },
    flags: [{ code: 'INVEST_CAUTION', text: '투자주의', blocks: false, observed_at: '2026-10-15' }],
    quote: { price: '70000', change_pct: 1.25, as_of: '2026-10-16T05:00:00.000000Z', source: { code: 'KIS_SWEEP', text: 'KIS 종목 시세 스윕(지도 시세 수집)' } },
    latest_news: { kind: 'DISCLOSURE', at: '2026-10-16T00:10:00.000000Z', title: '주요사항보고서', id: 'd-1' },
    next_event: { date: '2026-10-29', kind: 'EARNINGS', title: '3분기 실적', basis: 'CALENDAR', estimated: true },
    ...extra,
  };
}

function envelope(data: Record<string, unknown>) {
  return { schema: 'ui.lists.v1', snapshot_id: 'f1a0c3e5b7d92001', generated_at: '2026-10-16T05:00:01.000000Z', source: { kind: 'RUNTIME', files: [] }, data };
}

const base = {
  market: 'KR',
  as_of: '2026-10-16T05:00:00.000000Z',
  interest: {
    ledger: { status: 'OK', blank_reason: null },
    items: [
      {
        symbol: '000660', name: 'SK하이닉스', rank: 1, note: '눌림 대기', added_at: '2026-10-10T01:00:00.000000Z', changed_at: '2026-10-10T01:00:00.000000Z',
        on: ['WATCH', 'HELD'], row_defects: 0, latest_alert: null, latest_alert_blank_reason: why('이 종목의 최근 알림 없음', 'NOT_APPLICABLE'),
        flags: [], quote: null, quote_blank_reason: why('시세 스윕에 이 종목 행 없음 · 러너 기준가도 없음'),
        latest_news: null, latest_news_blank_reason: why('최근 공시 없음', 'NOT_APPLICABLE'), next_event: null, next_event_blank_reason: why('예정 실적일 없음', 'NOT_APPLICABLE'),
      },
    ],
  },
  watch: { count: 1, items: [row('c-2', '000660', 'WATCH')], blank_reason: null },
  candidate: { count: 2, items: [row('c-1', '005930', 'CANDIDATE'), row('c-3', '005930', 'CANDIDATE', { strategy_id: 'kr_box_v1' })], blank_reason: null },
  moves: [
    { at: '2026-10-16T03:00:00.000000Z', candidate_id: 'c-9', instrument_id: '035720', symbol: '035720', name: '카카오', kind: 'DROPPED', from_list: 'WATCH', to_list: 'NONE', reason: { code: 'LISTS_CANDIDATE_CLOSED', text: '후보가 닫혀 목록에서 빠짐 — 진입 전 논지 무효', args: { terminal: 'THESIS_INVALIDATED' } } },
    { at: '2026-10-16T01:00:00.000000Z', candidate_id: 'c-1', instrument_id: '005930', symbol: '005930', name: '삼성전자', kind: 'PROMOTED', from_list: 'WATCH', to_list: 'CANDIDATE', reason: { code: 'LISTS_ARMED_IN_SESSION', text: '오늘 세션에 무장', args: {} } },
  ],
  order: '들어온 때 최근 순',
  sources: [{ name: 'runtime.sqlite', status: 'OK', blank_reason: null }],
  gaps: [{ field: 'first_filter', code: 'SCREEN_NOT_PRODUCED', reason: '첫 거르개 판정 전' }],
  row_defects: [],
};

describe('ui.lists.v1', () => {
  it('세 목록과 공통 칸 — 점수 · 거리 · 시세 · 공시 · 일정 · 알림 · 지정 표지는 서버 값, 빈 칸은 서버 문장', () => {
    const d = parseLists(envelope(structuredClone(base))).data;
    expect(d.watch.items?.map((r) => r.symbol)).toEqual(['000660']);
    const c = d.candidate.items![0];
    expect([c.p_ppm, c.c_ppm, c.entry, c.structure_floor, c.stop, c.entry_distance_bp]).toEqual([720_000, null, '71000', '69000', '68500', 140]);
    expect(c.why.c_ppm).toContain('미리보기 점수');
    expect(c.quote).toEqual({ price: '70000', change_pct: 1.25, change_pct_blank_reason: null, as_of: '2026-10-16T05:00:00.000000Z', source: 'KIS 종목 시세 스윕(지도 시세 수집)' });
    expect(c.latest_alert).toEqual({ kind: 'CANDIDATE_ARMED', tier: 'CANDIDATE', at: '2026-10-16T00:40:00.000000Z', muted: false });
    expect(c.flags).toEqual([{ code: 'INVEST_CAUTION', text: '투자주의' }]);
    expect(c.next_event?.kind).toBe('EARNINGS');
    const i = d.interest.items![0];
    expect([i.rank, i.on, i.quote]).toEqual([1, ['WATCH', 'HELD'], null]);
    expect(i.why.quote).toContain('시세 스윕');
    expect(d.moves?.[0].reason).toBe('후보가 닫혀 목록에서 빠짐 — 진입 전 논지 무효');
  });

  it('서버가 null + 사유로 보낸 표지 · 봇 목록은 null 그대로(빈 목록 · 목록 밖으로 바꾸지 않음, G2-T3 M3)', () => {
    const b = structuredClone(base) as unknown as Record<string, unknown> & { candidate: { items: Record<string, unknown>[] }; interest: { items: Record<string, unknown>[] } };
    b.candidate.items[0].flags = null;
    b.candidate.items[0].flags_blank_reason = why('투자 지정 원천을 읽지 못함');
    b.interest.items[0].on = null;
    b.interest.items[0].on_blank_reason = why('러너 목록을 읽지 못함');
    const d = parseLists(envelope(b)).data;
    expect(d.candidate.items![0].flags).toBeNull();
    expect(d.candidate.items![0].why.flags).toContain('투자 지정');
    expect(d.interest.items![0].on).toBeNull();
    expect(d.interest.items![0].why.on).toContain('러너 목록');
  });

  it('종목 지도 밖 행 · 이동의 기호 null + 사유(runtime/lists.rs) — 응답 전체를 거부하지 않고 그 행만 기호 없음(10-20 미장 등급 공백)', () => {
    const b = structuredClone(base) as unknown as Record<string, unknown> & { candidate: { items: Record<string, unknown>[] }; moves: Record<string, unknown>[] };
    b.candidate.items[0].symbol = null;
    b.candidate.items[0].instrument_id = 'KR:005930';
    b.candidate.items[0].symbol_blank_reason = why('배포 설정 종목 지도에 이 종목의 시장 기호가 없음', 'UNJUDGEABLE');
    b.moves[0].symbol = null;
    b.moves[0].symbol_blank_reason = why('배포 설정 종목 지도에 이 종목의 시장 기호가 없음', 'UNJUDGEABLE');
    const d = parseLists(envelope(b)).data;
    expect(d.candidate.items![0]).toMatchObject({ symbol: null, instrument_id: 'KR:005930', grade: 'A' });
    expect(d.candidate.items![0].why.symbol).toContain('종목 지도');
    expect(d.moves![0]).toMatchObject({ symbol: null, instrument_id: '035720' });
    // 기호 없는 행은 종목 id 로 따로 묶는다(다른 종목과 섞지 않음).
    expect(bySymbol(d.candidate.items!).map((g) => [g.symbol, g.rows.length])).toEqual([['KR:005930', 1], ['005930', 1]]);
  });

  it('종목 등급(DESK-1101 P1-1) — 서버 값 그대로 · 세대 32 이전 행은 null + 사유 · 싣지 않는 이전 서버는 null · 모르는 코드는 거부', () => {
    const b = structuredClone(base) as unknown as Record<string, unknown> & { candidate: { items: Record<string, unknown>[] }; watch: { items: Record<string, unknown>[] } };
    b.candidate.items[0].stock_grade = 'S';
    b.candidate.items[1].stock_grade = 'UNGRADED';
    b.watch.items[0].stock_grade = null;
    b.watch.items[0].stock_grade_blank_reason = why('이 카드 행은 종목 등급을 함께 적기 전(runtime 세대 32 이전)에 쓰임', 'NOT_APPLICABLE');
    const d = parseLists(envelope(b)).data;
    expect(d.candidate.items!.map((r) => r.stock_grade)).toEqual(['S', 'UNGRADED']);
    expect(d.watch.items![0].stock_grade).toBeNull();
    expect(d.watch.items![0].why.stock_grade).toContain('세대 32');
    // 이 칸을 싣지 않는 이전 서버: null(등급을 만들지 않음).
    expect(parseLists(envelope(structuredClone(base))).data.candidate.items![0].stock_grade).toBeNull();
    b.candidate.items[0].stock_grade = 'D';
    expect(() => parseLists(envelope(b))).toThrow();
  });

  it('같은 종목 두 패키지는 한 묶음 · 오늘 이 목록에서 빠진 것만(가장 새 이동)', () => {
    const d = parseLists(envelope(structuredClone(base))).data;
    expect(bySymbol(d.candidate.items!).map((g) => [g.symbol, g.rows.length])).toEqual([['005930', 2]]);
    expect(droppedToday(d.moves!, 'WATCH', d.watch.items!).map((m) => m.candidate_id)).toEqual(['c-9']);
    // 승급해 후보로 간 c-1 은 워치에서 '빠짐'이 아니라 후보 목록에 있다.
    expect(droppedToday(d.moves!, 'WATCH', [...d.watch.items!, ...d.candidate.items!]).map((m) => m.candidate_id)).toEqual(['c-9']);
  });

  it('옛 판 런타임 DB — 목록 · 이동 · 관심 행이 null 과 그 까닭(빈 목록으로 그리지 않음), 모르는 목록 이름은 거부', () => {
    const old = {
      ...structuredClone(base),
      interest: { ledger: { status: 'OK', blank_reason: null }, items: null, items_blank_reason: why('옛 판(세대 27) — 목록 표가 없음') },
      watch: { count: null, items: null, blank_reason: why('옛 판(세대 27) — 목록 표가 없음') },
      candidate: { count: null, items: null, blank_reason: why('옛 판(세대 27) — 목록 표가 없음') },
      moves: null,
      moves_blank_reason: why('옛 판(세대 27) — 이동 기록 표가 없음'),
    };
    const d = parseLists(envelope(old)).data;
    expect([d.watch.items, d.candidate.items, d.moves, d.interest.items]).toEqual([null, null, null, null]);
    expect(d.watch.blank_reason).toContain('옛 판');
    expect(d.moves_blank_reason).toContain('이동 기록');
    const bad = structuredClone(base);
    (bad.watch.items[0] as Record<string, unknown>).list = 'FAVORITE';
    expect(() => parseLists(envelope(bad))).toThrow();
  });

  it('이동은 쪽으로 따로 와도 전부 — 첫 쪽부터 next_offset 이 없을 때까지 같은 snapshot 으로 이어 붙이고, 계산이 바뀌면 처음부터(2026-10-27, 200건에서 자르던 것)', async () => {
    const all = Array.from({ length: 450 }, (_, i) => ({
      ...base.moves[i % 2],
      candidate_id: `c-${String(i).padStart(4, '0')}`,
    }));
    const lists = { ...structuredClone(base), moves: [], moves_paged: { total: all.length, snapshot: 'lists-KR-1' } };
    const page = (snapshot: string, offset: number, size: number) => ({
      schema: 'ui.lists_moves.v1',
      snapshot_id: 'f1a0c3e5b7d92002',
      generated_at: '2026-10-16T05:00:02.000000Z',
      source: { kind: 'RUNTIME', files: [] },
      data: {
        market: 'KR',
        moves: all.slice(offset, offset + size),
        page: { offset, count: Math.min(size, all.length - offset), total: all.length, next_offset: offset + size < all.length ? offset + size : null, snapshot },
      },
    });
    const urls: string[] = [];
    let snapshot = 'lists-KR-1';
    const fetcher = (async (url: string) => {
      urls.push(url);
      const u = new URL(url, 'http://desk');
      if (u.pathname === '/api/v1/lists') return new Response(JSON.stringify(envelope(lists)), { status: 200 });
      const offset = Number(u.searchParams.get('offset'));
      // 두 번째 쪽을 줄 때 서버 계산이 한 번 바뀐다 — 화면은 처음부터 새 계산으로 다시 받는다.
      if (offset === 200 && snapshot === 'lists-KR-1') snapshot = 'lists-KR-2';
      return new Response(JSON.stringify(page(snapshot, offset, 200)), { status: 200 });
    }) as unknown as typeof fetch;
    const got = await fetchLists('KR', { fetcher });
    expect(got.ok).toBe(true);
    if (!got.ok) return;
    const d = got.value.data;
    expect(d.moves?.map((m) => m.candidate_id)).toEqual(all.map((m) => m.candidate_id));
    expect(d.moves_blank_reason).toBeNull();
    expect(d.moves_paged).toEqual({ total: 450, snapshot: 'lists-KR-1' });
    expect(urls.filter((u) => u.includes('/lists/moves')).length).toBe(2 + 3);
    // 쪽을 받지 못하면 이동은 null 과 그 까닭(빈 목록이 아니다).
    const failing = (async (url: string) =>
      url.startsWith('/api/v1/lists?')
        ? new Response(JSON.stringify(envelope(lists)), { status: 200 })
        : new Response(JSON.stringify({ error: '바쁨', error_code: 'DESK_BUSY' }), { status: 422 })) as unknown as typeof fetch;
    const bad = await fetchLists('KR', { fetcher: failing, sleep: async () => {} });
    expect(bad.ok && bad.value.data.moves).toBeNull();
    expect(bad.ok && bad.value.data.moves_blank_reason).toContain('오늘 이동을 받지 못함');
    // 옛 서버(이동이 답 안, moves_paged 없음)는 쪽을 묻지 않는다.
    const old: string[] = [];
    const oldFetcher = (async (url: string) => {
      old.push(url);
      return new Response(JSON.stringify(envelope(structuredClone(base))), { status: 200 });
    }) as unknown as typeof fetch;
    const o = await fetchLists('KR', { fetcher: oldFetcher });
    expect(o.ok && o.value.data.moves?.length).toBe(2);
    expect(old.length).toBe(1);
  });
});
