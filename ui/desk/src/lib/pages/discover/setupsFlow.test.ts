/**
 * 시장 후보 · 셋업 한 표(정민님 2026-10-20) — 상태는 서버 칸으로만(러너 ACTIVE · 러너 목록 블록), 칩 건수 · 거름 · 기본 칩 · 정렬,
 * 셋업 표에 없는 러너 목록 행 포함, 주소 `?s=`.
 */
import { describe, expect, it } from 'vitest';
import type { ListRow, ListsData } from '../../data/lists';
import type { RunnerCandidateRow } from '../../data/runtime';
import { parseSetupScreen } from '../../data/setups';
import { fixtureSetups } from '../../fixtures';
import { NO_FILTERS } from './setupScreen';
import {
  HELD_GAP,
  LIST_ONLY_SETUP_GAP,
  allCountText,
  chipCounts,
  chipsFromParam,
  chipsParam,
  defaultChips,
  filterByChips,
  flowTarget,
  flowView,
  mergeRows,
  pressChip,
  sortRows,
} from './setupsFlow';

const kr = () => parseSetupScreen(fixtureSetups('a', { kind: 'setups', market: 'KR', ...NO_FILTERS })).data;

// 견본 KR 셋업 표의 러너 후보 id(fixtures/setups.ts) — 005930 · 003490 · 000100.
const ID_005930 = 'cand:S04_SWING_BREAKOUT:005930:1791000000000000000';
const ID_003490 = '003490:S03S_SWING_PULLBACK_BUY@1.0.0:D1_SETUP_C5_H2_PULLBACK_T5:DAYS:1';

function item(candidate_id: string, symbol: string, list: 'WATCH' | 'CANDIDATE', extra: Partial<ListRow> = {}): ListRow {
  return {
    candidate_id,
    instrument_id: `KR:${symbol}`,
    symbol,
    name: null,
    strategy_id: 'S04_SWING_BREAKOUT',
    list,
    entry_state: list === 'WATCH' ? 'WATCH' : 'ARMED',
    score_basis: 'PREVIEW',
    first_filter: 'PASS',
    playbook: 'S04',
    grade: 'A',
    c_ppm: null,
    p_ppm: null,
    s_ppm: null,
    coverage_s_ppm: null,
    story_context: null,
    arm_distance_atr_ppm: null,
    entry: '71000',
    structure_floor: '69000',
    stop: '68500',
    entry_distance_bp: 140,
    stop_distance_bp: -350,
    expires_at: null,
    since: null,
    quote: null,
    latest_news: null,
    next_event: null,
    latest_alert: null,
    flags: [],
    why: {},
    ...extra,
  };
}

const lists = (watch: ListRow[] | null, candidate: ListRow[] | null): Pick<ListsData, 'watch' | 'candidate'> => ({
  watch: { count: watch?.length ?? null, items: watch, blank_reason: watch ? null : '러너 등록부를 읽지 못함' },
  candidate: { count: candidate?.length ?? null, items: candidate, blank_reason: candidate ? null : '러너 등록부를 읽지 못함' },
});

const unread = { label: '목록 받는 중', tip: null };

describe('상태 = 서버 칸', () => {
  it('러너 후보 id 가 든 목록 블록이 상태, 러너 후보가 없으면 셋업만 — 거리 · 버킷으로 정하지 않음', () => {
    // 003490 의 러너 진입 상태는 WATCH 지만 서버 목록은 후보 블록에 둠 → 후보(진입 상태로 옮기지 않음).
    const rows = mergeRows(kr(), lists([item(ID_005930, '005930', 'WATCH')], [item(ID_003490, '003490', 'CANDIDATE')]), [], true);
    const by = Object.fromEntries(rows.map((r) => [r.screen?.symbol ?? r.list?.symbol, r.state]));
    expect(by).toEqual({ '005930': 'WATCH', '000660': 'SETUP_ONLY', '035720': 'SETUP_ONLY', '003490': 'CANDIDATE', '064290': 'SETUP_ONLY', '000100': 'SETUP_ONLY' });
    // 000100 은 러너 후보가 있으나 두 목록 밖 — 셋업만, 러너 칸은 그대로
    const v = flowView(rows[5], 'KR', unread);
    expect(v).toMatchObject({ state: '셋업만', runner: '러너 후보', candidateId: '000100:S09_VALUE_PULLBACK_BUY@1.0.0:D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4:DAYS:1' });
  });

  it('러너 진입 ACTIVE 이면 보유(목록 블록보다 먼저)', () => {
    const d = kr();
    d.rows[0] = { ...d.rows[0], runner: { ...d.rows[0].runner!, entry_state: 'ACTIVE' } };
    const rows = mergeRows(d, lists([], []), [], true);
    expect(rows[0].state).toBe('HELD');
    expect(flowView(rows[0], 'KR', unread)).toMatchObject({ state: '보유', runner: '보유 중' });
  });

  it('러너 목록을 못 읽으면 러너 후보 행은 목록 읽지 못함(후보 · 워치로 채우지 않음), 러너 후보 없는 행은 셋업만', () => {
    for (const l of [null, lists(null, [])]) {
      const rows = mergeRows(kr(), l, [], true);
      expect(rows.map((r) => r.state)).toEqual(['LIST_UNREAD', 'SETUP_ONLY', 'SETUP_ONLY', 'LIST_UNREAD', 'SETUP_ONLY', 'LIST_UNREAD']);
      expect(chipCounts(rows)).toEqual({ ALL: 6, WATCH: 0, CANDIDATE: 0, HELD: 0 });
    }
    const v = flowView(mergeRows(kr(), null, [], true)[0], 'KR', { label: '목록 읽지 못함', tip: '러너 등록부를 읽지 못함' });
    expect(v).toMatchObject({ state: '목록 읽지 못함', stateTip: '러너 등록부를 읽지 못함' });
  });
});

describe('셋업 표에 없는 러너 목록 행', () => {
  const extra = [item('cand:S11:111111:1', '111111', 'CANDIDATE', { name: '순위선발', grade: null, why: { grade: '미리보기 카드 계산 전' }, playbook: 'S11' })];
  const watchOnly = [item('cand:MANUAL:222222:1', '222222', 'WATCH', { entry_distance_bp: null, why: { entry_distance_bp: '진입가 없음' } })];

  it('제 블록의 상태로 같은 표에 든다 — 빠뜨리지 않음', () => {
    const rows = mergeRows(kr(), lists(watchOnly, extra), [], true);
    expect(rows).toHaveLength(8);
    expect(rows.slice(6).map((r) => [r.list?.symbol, r.state, r.screen])).toEqual([
      ['111111', 'CANDIDATE', null],
      ['222222', 'WATCH', null],
    ]);
    expect(chipCounts(rows)).toEqual({ ALL: 8, WATCH: 1, CANDIDATE: 1, HELD: 0 });
  });

  it('목록 행이 싣는 칸은 그대로, 없는 칸은 빈칸 + 까닭', () => {
    const [cand, watch] = mergeRows(kr(), lists(watchOnly, extra), [], true).slice(6).map((r) => flowView(r, 'KR', unread));
    expect(cand).toMatchObject({
      name: '순위선발',
      code: '111111',
      href: '/analysis/KR/111111/chart',
      state: '후보',
      runner: '진입 조건 대기',
      candidateId: 'cand:S11:111111:1',
      setup: '—',
      setupTip: '일봉 셋업 표에 이 러너 후보의 행 없음',
      dist: '+1.40%',
      grade: '—',
      gradeTip: '미리보기 카드 계산 전',
      bucket: '—',
      listOnlyTip: '일봉 셋업 표에 이 러너 후보의 행 없음',
      screen: null,
      listLevels: '71,000 / 69,000 / 68,500',
    });
    expect(watch).toMatchObject({ state: '워치', dist: '—', distTip: '진입가 없음', grade: 'A', gradeTip: null });
    expect(flowTarget(cand)).toEqual({ type: 'runtimeCandidate', id: 'cand:S11:111111:1' });
  });

  it('셋업 표 행과 이어진 목록 행은 한 줄(종목이 아니라 후보 id 로 잇는다)', () => {
    // 같은 종목 005930 의 다른 후보 id 는 셋업 표 행과 잇지 않는다 → 목록 행으로 따로.
    const rows = mergeRows(kr(), lists([item(ID_005930, '005930', 'WATCH'), item('other:005930', '005930', 'WATCH')], []), [], true);
    expect(rows.filter((r) => (r.screen?.symbol ?? r.list?.symbol) === '005930').map((r) => [Boolean(r.screen), Boolean(r.list)])).toEqual([
      [true, true],
      [false, true],
    ]);
    // 이어진 행의 등급 = 목록 행의 서버 값, 러너 목록 밖 러너 후보 · 러너 후보 없음은 빈칸 + 까닭
    const views = rows.map((r) => flowView(r, 'KR', unread));
    expect(views[0]).toMatchObject({ grade: 'A', gradeTip: null, dist: '0.17 ATR' });
    expect(views[1]).toMatchObject({ grade: '—', gradeTip: '러너 후보 아님 — 등급 없음' });
    expect(views[3]).toMatchObject({ grade: '—', gradeTip: '러너 목록 · 열린 후보 밖 — 등급은 러너 후보 행에만 있음' });
  });

  it('거름이 걸리면 목록 행을 넣지 않는다(셋업 칸이 없어 거름을 판정할 수 없음)', () => {
    expect(mergeRows(kr(), lists(watchOnly, extra), [], false)).toHaveLength(6);
  });

  it('계약 공백 두 줄 — 칸 · 필요한 계약', () => {
    expect(LIST_ONLY_SETUP_GAP.field).toContain('ui.lists.v1');
    expect(HELD_GAP.field).toContain('보유');
  });
});

/** 열린 러너 후보 행(`ui.discover.v1` runner.rows) — 이 시험이 읽는 칸만. */
function open(candidate_id: string, symbol: string, state: string, extra: Partial<RunnerCandidateRow> = {}): RunnerCandidateRow {
  return {
    candidate_id,
    instrument_id: `KR-${symbol}`,
    market: 'KR',
    symbol,
    name: `${symbol}이름`,
    strategy_id: 'S04_SWING_BREAKOUT',
    state,
    entry_state: state === 'SCENARIO_READY' ? 'WATCH' : null,
    playbook: 'S04',
    scenario: null,
    distance: null,
    blank_reason: null,
    candidate_grade: null,
    ...extra,
  } as unknown as RunnerCandidateRow;
}

describe('러너의 열린 후보(발견 · 관찰 · 셋업 준비 — 리드 10-20: 열린 러너 후보는 모두 후보)', () => {
  const ID_000100 = '000100:S09_VALUE_PULLBACK_BUY@1.0.0:D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4:DAYS:1';

  it('목록 밖 열린 후보 = 후보, 상태 칸은 그 레인 이름(용어집) — 셋업 표 행과는 후보 id 로 잇는다', () => {
    const rows = mergeRows(kr(), lists([], []), [open(ID_000100, '000100', 'OBSERVING')], true);
    // 000100 의 셋업 행 러너 후보가 열린 후보에 있음 → 셋업만이 아니라 후보
    const r = rows.find((x) => x.screen?.symbol === '000100')!;
    expect(r.state).toBe('CANDIDATE');
    expect(flowView(r, 'KR', unread)).toMatchObject({ state: '후보 · 관찰' });
    expect(rows).toHaveLength(6);
  });

  it('셋업 표 · 목록 어디에도 없는 열린 후보도 같은 표에(빠뜨리지 않음), 레인마다 그 이름', () => {
    const extra = [open('d:1', '111111', 'DISCOVERED'), open('d:2', '222222', 'SCENARIO_READY', { entry_state: 'ARMED' }), open('d:3', '333333', 'CLOSED')];
    const rows = mergeRows(kr(), lists([], []), extra, true);
    const added = rows.filter((x) => x.key.startsWith('r:'));
    // 종결(CLOSED)은 열린 후보가 아니다
    expect(added.map((x) => [x.runner?.symbol, x.state])).toEqual([
      ['111111', 'CANDIDATE'],
      ['222222', 'CANDIDATE'],
    ]);
    const [disc, ready] = added.map((x) => flowView(x, 'KR', unread));
    expect(disc).toMatchObject({ name: '111111이름', state: '후보 · 발견', runner: '러너 후보', setup: '—', listLevels: '—', listLevelsTip: '러너 시나리오 전(발견) — 러너 가격 아직 없음', candidateId: 'd:1' });
    expect(ready).toMatchObject({ state: '후보 · 셋업 준비', runner: '진입 조건 대기', kind: 'S04' });
    expect(disc.grade).toBe('—');
    expect(disc.gradeTip).toContain('등급 문서');
  });

  it('후보 수 = 열린 후보 ∪ 목록 후보(후보 id 로 한 번) — 목록 워치는 워치, ACTIVE 는 보유', () => {
    const rows = mergeRows(
      kr(),
      lists([item('w:1', '444444', 'WATCH')], [item('c:1', '555555', 'CANDIDATE')]),
      [open('c:1', '555555', 'SCENARIO_READY', { entry_state: 'ARMED' }), open('w:1', '444444', 'SCENARIO_READY'), open('h:1', '666666', 'SCENARIO_READY', { entry_state: 'ACTIVE' }), open('d:1', '111111', 'DISCOVERED')],
      true,
    );
    expect(rows.filter((x) => !x.screen).map((x) => [x.key, x.state])).toEqual([
      ['l:c:1', 'CANDIDATE'],
      ['l:w:1', 'WATCH'],
      ['r:h:1', 'HELD'],
      ['r:d:1', 'CANDIDATE'],
    ]);
    expect(chipCounts(rows)).toEqual({ ALL: 10, WATCH: 1, CANDIDATE: 2, HELD: 1 });
    // 목록 후보와 이어진 열린 후보 → 목록 행 값 + 레인 이름
    expect(flowView(rows.find((x) => x.key === 'l:c:1')!, 'KR', unread)).toMatchObject({ state: '후보 · 셋업 준비', grade: 'A', dist: '+1.40%' });
  });

  it('열린 후보 행의 진입가 거리 · 가격 · 등급은 서버 값 그대로', () => {
    const row = open('d:9', '999999', 'SCENARIO_READY', {
      entry_state: 'ARMED',
      scenario: { entry: '1200', structure_floor: '1100', stop: '1080' } as RunnerCandidateRow['scenario'],
      distance: { entry: { price: '1200', distance: null, distance_bp: -250 }, stop: null, target: null, basis: null, blank_reason: null },
      candidate_grade: { kind: 'graded', grade: 'B', axes_hit: [], a_reachable: false, blank_reason: null } as unknown as RunnerCandidateRow['candidate_grade'],
    });
    const v = flowView(mergeRows(kr(), lists([], []), [row], true).find((x) => x.key === 'r:d:9')!, 'KR', unread);
    expect(v).toMatchObject({ dist: '−2.50%', listLevels: '1,200 / 1,100 / 1,080', grade: 'B' });
  });

  it('열린 후보를 아직 못 받았으면 러너 후보 행은 목록 읽지 못함(셋업만 · 후보로 채우지 않음)', () => {
    const rows = mergeRows(kr(), lists([], []), null, true);
    expect(rows.map((r) => r.state)).toEqual(['LIST_UNREAD', 'SETUP_ONLY', 'SETUP_ONLY', 'LIST_UNREAD', 'SETUP_ONLY', 'LIST_UNREAD']);
    // 목록을 못 읽었으면 목록 밖 열린 후보도 워치인지 모름 → 목록 읽지 못함
    expect(mergeRows(kr(), null, [open('d:1', '111111', 'DISCOVERED')], true).find((r) => r.key === 'r:d:1')?.state).toBe('LIST_UNREAD');
  });

  it('거름이 걸리면 셋업 표 밖 열린 후보도 넣지 않는다', () => {
    expect(mergeRows(kr(), lists([], []), [open('d:1', '111111', 'DISCOVERED')], false)).toHaveLength(6);
  });
});

describe('칩 · 정렬', () => {
  const extra = [item('cand:S11:111111:1', '111111', 'CANDIDATE')];
  const merged = () => {
    const d = kr();
    d.rows[5] = { ...d.rows[5], runner: { ...d.rows[5].runner!, entry_state: 'ACTIVE' } };
    return mergeRows(d, lists([item(ID_005930, '005930', 'WATCH')], [item(ID_003490, '003490', 'CANDIDATE'), ...extra]), [], true);
  };

  it('보유 → 후보 → 워치 → 셋업만, 같은 상태 안은 서버 순서(셋업 표 행 → 목록 행)', () => {
    expect(sortRows(merged()).map((r) => `${r.state}:${r.screen?.symbol ?? r.list?.symbol}`)).toEqual([
      'HELD:000100',
      'CANDIDATE:003490',
      'CANDIDATE:111111',
      'WATCH:005930',
      'SETUP_ONLY:000660',
      'SETUP_ONLY:035720',
      'SETUP_ONLY:064290',
    ]);
  });

  it('칩 건수 · 칩 거름', () => {
    const rows = merged();
    expect(chipCounts(rows)).toEqual({ ALL: 7, WATCH: 1, CANDIDATE: 2, HELD: 1 });
    expect(filterByChips(rows, ['ALL'])).toHaveLength(7);
    expect(filterByChips(rows, ['HELD']).map((r) => r.screen?.symbol)).toEqual(['000100']);
    expect(filterByChips(rows, ['CANDIDATE', 'WATCH']).map((r) => r.state)).toEqual(['WATCH', 'CANDIDATE', 'CANDIDATE']);
  });

  it('기본 칩 = 후보 + 워치(하나라도 있으면), 아니면 전체', () => {
    expect(defaultChips({ ALL: 7, WATCH: 1, CANDIDATE: 0, HELD: 0 })).toEqual(['CANDIDATE', 'WATCH']);
    expect(defaultChips({ ALL: 7, WATCH: 0, CANDIDATE: 2, HELD: 0 })).toEqual(['CANDIDATE', 'WATCH']);
    // 보유만 있어도 기본은 전체(보유는 후보 · 워치 기본에 들지 않음)
    expect(defaultChips({ ALL: 7, WATCH: 0, CANDIDATE: 0, HELD: 1 })).toEqual(['ALL']);
    expect(defaultChips(chipCounts(mergeRows(kr(), lists([], []), [], true)))).toEqual(['ALL']);
  });

  it('칩 누르기 — 그 칩 하나, 다시 누르면 전체', () => {
    expect(pressChip(['CANDIDATE', 'WATCH'], 'HELD')).toEqual(['HELD']);
    expect(pressChip(['HELD'], 'HELD')).toEqual(['ALL']);
    expect(pressChip(['CANDIDATE', 'WATCH'], 'WATCH')).toEqual(['WATCH']);
    expect(pressChip(['WATCH'], 'ALL')).toEqual(['ALL']);
  });

  it('주소 ?s= ↔ 칩', () => {
    expect(chipsFromParam('candidate')).toEqual(['CANDIDATE']);
    expect(chipsFromParam('watch,candidate')).toEqual(['WATCH', 'CANDIDATE']);
    expect(chipsFromParam('all,held')).toEqual(['ALL']);
    expect(chipsFromParam('nope')).toBeNull();
    expect(chipsFromParam(null)).toBeNull();
    expect(chipsParam(['CANDIDATE', 'WATCH'])).toBe('watch,candidate');
  });

  it('전체 칩 — 서버가 행을 잘랐으면 보인 수/서버 수', () => {
    expect(allCountText(557, 3365)).toBe('557/3,365');
    expect(allCountText(6, null)).toBe('6');
  });
});
