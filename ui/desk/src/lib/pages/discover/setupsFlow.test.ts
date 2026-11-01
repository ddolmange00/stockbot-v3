/**
 * 자동매매 › 셋업 = 오늘 후보 한 표(정민님 2026-10-20 · FIX-1021 B4) — 묶음은 서버 칸으로만(러너 ACTIVE · 러너 목록 블록), 상태 열 = 러너 진입
 * 상태 한 뜻, 한 후보 = 한 줄, 칩 건수 · 거름 · 기본 칩 · 정렬, 셋업 표에 없는 러너 목록 행 포함, 주소 `?s=`(보유는 포트폴리오 칩).
 */
import { describe, expect, it } from 'vitest';
import type { ListRow, ListsData } from '../../data/lists';
import type { RunnerCandidateRow } from '../../data/runtime';
import { parseSetupScreen } from '../../data/setups';
import { fixtureSetups } from '../../fixtures';
import { NO_FILTERS } from './setupScreen';
import { pctDist,
  allCountText,
  chipCounts,
  chipsFromParam,
  chipsParam,
  defaultChips,
  filterByChips,
  flowTarget,
  flowView,
  groupBySymbol,
  mergeRows,
  phoneFacts,
  phoneLine,
  pressChip,
  runnerPair,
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
    stock_grade: null,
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
    last_step_at: null,
    ...extra,
  };
}

const lists = (watch: ListRow[] | null, candidate: ListRow[] | null): Pick<ListsData, 'watch' | 'candidate'> => ({
  watch: { count: watch?.length ?? null, items: watch, blank_reason: watch ? null : '러너 등록부를 읽지 못함' },
  candidate: { count: candidate?.length ?? null, items: candidate, blank_reason: candidate ? null : '러너 등록부를 읽지 못함' },
});

const unread = { label: '목록 받는 중', tip: null };
const NOW = Date.parse('2026-10-21T01:00:00Z');

describe('상태 = 서버 칸', () => {
  it('러너 후보 id 가 든 목록 블록이 상태, 러너 후보가 없으면 셋업만 — 거리 · 버킷으로 정하지 않음', () => {
    // 003490 의 러너 진입 상태는 WATCH 지만 서버 목록은 후보 블록에 둠 → 후보(진입 상태로 옮기지 않음).
    const rows = mergeRows(kr(), lists([item(ID_005930, '005930', 'WATCH')], [item(ID_003490, '003490', 'CANDIDATE')]), [], true);
    const by = Object.fromEntries(rows.map((r) => [r.screen?.symbol ?? r.list?.symbol, r.state]));
    expect(by).toEqual({ '005930': 'WATCH', '000660': 'SETUP_ONLY', '035720': 'SETUP_ONLY', '003490': 'CANDIDATE', '064290': 'SETUP_ONLY', '000100': 'SETUP_ONLY' });
    // 000100 은 러너 후보가 있으나 두 목록 밖 — 셋업만, 러너 칸은 그대로
    const v = flowView(rows[5], 'KR', unread, NOW);
    expect(v).toMatchObject({ group: 'SETUP_ONLY', state: { code: null, text: '관찰' }, candidateId: '000100:S09_VALUE_PULLBACK_BUY@1.0.0:D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4:DAYS:1' });
    // 상태 열 = 러너 진입 상태 한 뜻(목록 블록이 아니다) — 005930 은 워치 블록, 진입 상태 WATCH = 대기
    expect(flowView(rows[0], 'KR', unread, NOW).state).toMatchObject({ code: 'WATCH', text: '대기' });
  });

  it('러너 진입 ACTIVE 이면 보유(목록 블록보다 먼저)', () => {
    const d = kr();
    d.rows[0] = { ...d.rows[0], runner: { ...d.rows[0].runner!, entry_state: 'ACTIVE' } };
    const rows = mergeRows(d, lists([], []), [], true);
    expect(rows[0].state).toBe('HELD');
    expect(flowView(rows[0], 'KR', unread, NOW)).toMatchObject({ group: 'HELD', state: { code: 'ACTIVE', text: '보유' } });
  });

  it('러너 목록을 못 읽으면 러너 후보 행은 목록 읽지 못함(후보 · 워치로 채우지 않음), 러너 후보 없는 행은 셋업만', () => {
    for (const l of [null, lists(null, [])]) {
      const rows = mergeRows(kr(), l, [], true);
      expect(rows.map((r) => r.state)).toEqual(['LIST_UNREAD', 'SETUP_ONLY', 'SETUP_ONLY', 'LIST_UNREAD', 'SETUP_ONLY', 'LIST_UNREAD']);
      expect(chipCounts(rows)).toEqual({ ALL: 6, WATCH: 0, CANDIDATE: 0, HELD: 0 });
    }
    // 진입 상태가 없는 러너 후보 행(000100)만 조회 상태를 흐린 글자로 — 진입 상태가 있으면 그 상태(한 뜻).
    const v = flowView(mergeRows(kr(), null, [], true)[5], 'KR', { label: '목록 읽지 못함', tip: '러너 등록부를 읽지 못함' }, NOW);
    expect(v.state).toEqual({ code: null, text: '목록 읽지 못함', tip: '러너 등록부를 읽지 못함' });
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
    const [cand, watch] = mergeRows(kr(), lists(watchOnly, extra), [], true).slice(6).map((r) => flowView(r, 'KR', unread, NOW));
    expect(cand).toMatchObject({
      name: '순위선발',
      code: '111111',
      href: '/analysis/KR/111111/chart',
      group: 'CANDIDATE',
      state: { code: 'ARMED', text: '무장' },
      candidateId: 'cand:S11:111111:1',
      // 셋업 쌍이 없는 목록 행 — 러너가 적은 플레이북(용어집 말)
      setup: { text: '장중 모멘텀', sub: null },
      dist: { text: '+1.40%' },
      grade: { text: '', tip: '미리보기 카드 계산 전' },
      e: { text: '71,000', differs: false },
      x: { text: '69,000' },
      h: { text: '68,500' },
      // 현재가 · 최근 걸음은 서버가 싣지 않으면 비운다(값을 만들지 않음)
      price: { text: '' },
      lastAt: null,
    });
    expect(watch).toMatchObject({ group: 'WATCH', state: { text: '대기' }, dist: { text: '', tip: '진입가 없음' }, grade: { text: 'A', tip: null } });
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
    const views = rows.map((r) => flowView(r, 'KR', unread, NOW));
    // 목록 행이 이어지면 거리는 목록 값(%), 목록이 없는 셋업 행은 검색식 ATR — 서버 단위 그대로
    expect(views[0]).toMatchObject({ grade: { text: 'A', tip: null }, dist: { text: '+1.40%' } });
    expect(views[1]).toMatchObject({ grade: { text: '', tip: null } });
    expect(views[3]).toMatchObject({ grade: { text: '', tip: '러너 목록 · 열린 후보 밖 — 등급은 러너 후보 행에만 있음' } });
    expect(flowView(mergeRows(kr(), lists([], []), [], true)[0], 'KR', unread, NOW).dist).toMatchObject({ text: '0.17 ATR' });
    // 현재가가 보이면 ATR 대신 보이는 진입가 · 현재가로 잰 %(러너 bp 와 같은 부호 — 진입가가 아래면 −)
    expect(pctDist({ text: '-0.29 ATR', tip: null }, '4,253', '4,325')).toMatchObject({ text: '−1.66%' });
    expect(pctDist({ text: '0 ATR', tip: null }, '42,800', '42,800')).toMatchObject({ text: '0.00%' });
    expect(pctDist({ text: '+1.40%', tip: null }, '4,253', '4,325')).toEqual({ text: '+1.40%', tip: null });
    expect(pctDist({ text: '0.17 ATR', tip: null }, '4,253', '')).toEqual({ text: '0.17 ATR', tip: null });
  });

  it('거름이 걸리면 목록 행을 넣지 않는다(셋업 칸이 없어 거름을 판정할 수 없음)', () => {
    expect(mergeRows(kr(), lists(watchOnly, extra), [], false)).toHaveLength(6);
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
    // 관찰 레인 · 진입 상태 전 — 상태 칸 = 그 단계 이름(빈 이름표가 아니라 무엇인지)
    expect(flowView(r, 'KR', unread, NOW)).toMatchObject({ group: 'CANDIDATE', state: { code: null, text: '관찰' } });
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
    const [disc, ready] = added.map((x) => flowView(x, 'KR', unread, NOW));
    expect(disc).toMatchObject({ name: '111111이름', group: 'CANDIDATE', state: { code: null, text: '발견' }, e: { text: '' }, candidateId: 'd:1' });
    expect(ready).toMatchObject({ state: { code: 'ARMED', text: '무장' }, setup: { text: '스윙 돌파' } });
    expect(disc.grade.text).toBe('');
    expect(disc.grade.tip).toContain('등급 문서');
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
    expect(flowView(rows.find((x) => x.key === 'l:c:1')!, 'KR', unread, NOW)).toMatchObject({ group: 'CANDIDATE', state: { text: '무장' }, grade: { text: 'A' }, dist: { text: '+1.40%' } });
    // 한 후보 = 한 줄 — 목록과 열린 후보 양쪽에 있는 c:1 · w:1 은 한 번씩만
    expect(rows.filter((x) => x.list?.candidate_id === 'c:1' || x.runner?.candidate_id === 'c:1')).toHaveLength(1);
    expect(rows.filter((x) => x.list?.candidate_id === 'w:1' || x.runner?.candidate_id === 'w:1')).toHaveLength(1);
  });

  it('열린 후보 행의 진입가 거리 · 가격 · 등급은 서버 값 그대로', () => {
    const row = open('d:9', '999999', 'SCENARIO_READY', {
      entry_state: 'ARMED',
      scenario: { entry: '1200', structure_floor: '1100', stop: '1080' } as RunnerCandidateRow['scenario'],
      distance: { entry: { price: '1200', distance: null, distance_bp: -250 }, stop: null, target: null, basis: null, blank_reason: null },
      candidate_grade: { kind: 'graded', grade: 'B', axes_hit: [], a_reachable: false, blank_reason: null } as unknown as RunnerCandidateRow['candidate_grade'],
    });
    const v = flowView(mergeRows(kr(), lists([], []), [row], true).find((x) => x.key === 'r:d:9')!, 'KR', unread, NOW);
    expect(v).toMatchObject({ dist: { text: '-2.50%' }, e: { text: '1,200' }, x: { text: '1,100' }, h: { text: '1,080' }, grade: { text: 'B' } });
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
    // 보유는 거르는 칩이 아니다(포트폴리오로 가는 칩) — 후보 + 워치 기본 보기에 보유 줄이 없다
    expect(filterByChips(rows, ['CANDIDATE', 'WATCH']).map((r) => r.state)).toEqual(['WATCH', 'CANDIDATE', 'CANDIDATE']);
  });

  it('기본 칩 = 후보 + 워치(하나라도 있으면), 아니면 전체', () => {
    expect(defaultChips({ ALL: 7, WATCH: 1, CANDIDATE: 0 })).toEqual(['CANDIDATE', 'WATCH']);
    expect(defaultChips({ ALL: 7, WATCH: 0, CANDIDATE: 2 })).toEqual(['CANDIDATE', 'WATCH']);
    // 보유만 있어도 기본은 전체(보유는 후보 · 워치 기본에 들지 않음)
    expect(defaultChips({ ALL: 7, WATCH: 0, CANDIDATE: 0 })).toEqual(['ALL']);
    expect(defaultChips(chipCounts(mergeRows(kr(), lists([], []), [], true)))).toEqual(['ALL']);
  });

  it('칩 누르기 — 그 칩 하나, 다시 누르면 전체', () => {
    expect(pressChip(['CANDIDATE', 'WATCH'], 'CANDIDATE')).toEqual(['CANDIDATE']);
    expect(pressChip(['CANDIDATE'], 'CANDIDATE')).toEqual(['ALL']);
    expect(pressChip(['CANDIDATE', 'WATCH'], 'WATCH')).toEqual(['WATCH']);
    expect(pressChip(['WATCH'], 'ALL')).toEqual(['ALL']);
  });

  it('주소 ?s= ↔ 칩', () => {
    expect(chipsFromParam('candidate')).toEqual(['CANDIDATE']);
    expect(chipsFromParam('watch,candidate')).toEqual(['WATCH', 'CANDIDATE']);
    expect(chipsFromParam('all,held')).toEqual(['ALL']);
    // 옛 보유 칩 주소는 기본 칩으로(보유는 포트폴리오)
    expect(chipsFromParam('held')).toBeNull();
    expect(chipsFromParam('nope')).toBeNull();
    expect(chipsFromParam(null)).toBeNull();
    expect(chipsParam(['CANDIDATE', 'WATCH'])).toBe('watch,candidate');
  });

  it('전체 칩 — 종목 수, 서버가 셋업 표 행을 잘랐으면 뒤에 +(단위가 다른 서버 행 수와 나눠 적지 않음)', () => {
    expect(allCountText(1557, true)).toBe('1,557+');
    expect(allCountText(6, false)).toBe('6');
  });
});

describe('한 종목 = 한 줄(정민님 10-22 — 센코라 COR ×3 · VERADERMICS MANE ×2)', () => {
  // 같은 종목(111111)의 셋업 셋 — 목록 후보 둘 · 목록 워치 하나, 그리고 다른 종목 하나.
  const rows = () =>
    sortRows(
      mergeRows(
        { rows: [] },
        lists(
          [item('cand:S04:111111:w', '111111', 'WATCH')],
          [item('cand:S04:111111:a', '111111', 'CANDIDATE', { grade: 'B' }), item('cand:S12:222222:a', '222222', 'CANDIDATE'), item('cand:S12:111111:b', '111111', 'CANDIDATE', { playbook: 'S12' })],
        ),
        [],
        true,
      ),
    );

  it('같은 종목의 행은 한 줄 — 줄 순서 = 그 종목 첫 행 자리, 대표 = 가장 앞 행(후보가 워치보다 앞)', () => {
    const groups = groupBySymbol(rows());
    expect(groups.map((g) => g.key)).toEqual(['g:111111', 'g:222222']);
    expect(groups[0].rows.map((r) => r.list?.candidate_id)).toEqual(['cand:S04:111111:a', 'cand:S12:111111:b', 'cand:S04:111111:w']);
    expect(groups[0].rows[0].state).toBe('CANDIDATE');
    // 줄의 칸은 대표 행의 값(등급 B)
    expect(flowView(groups[0].rows[0], 'KR', unread, NOW).grade.text).toBe('B');
  });

  it('칩 건수 = 종목 수(한 종목이 후보 · 워치 둘 다에 있으면 둘 다에 한 번씩)', () => {
    expect(chipCounts(rows())).toEqual({ ALL: 2, WATCH: 1, CANDIDATE: 2, HELD: 0 });
    // 칩으로 거른 뒤 묶는다 — 워치 칩이면 그 종목의 워치 행만 한 줄.
    const watch = groupBySymbol(filterByChips(rows(), ['WATCH']));
    expect(watch).toHaveLength(1);
    expect(watch[0].rows).toHaveLength(1);
  });
});

describe('셋업 표 밖 봇 후보 — 빈 이름표 대신 무엇인지(정민님 10-26 폰 미장 AAPL · ABCB 줄)', () => {
  const SCOPE_ID = 'AAPL:S09_VALUE_PULLBACK_BUY@1.5.0:D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4:DAYS:1';

  it('셋업 쌍 = 열린 후보의 셋업 범위, 없으면 후보 id 안의 마디(시장 접두 있든 없든)', () => {
    expect(runnerPair({ runner: open('x', 'AAPL', 'OBSERVING', { structural_scope: 'D1_SETUP_A2_BOX_BREAKOUT_T2' } as Partial<RunnerCandidateRow>), list: null })).toEqual({ setup: 'A2_BOX_BREAKOUT', timing: 'T2' });
    expect(runnerPair({ runner: null, list: item(SCOPE_ID, 'AAPL', 'WATCH') })).toEqual({ setup: 'D3_DOWNTREND_SUPPORT_LADDER', timing: 'T4' });
    expect(runnerPair({ runner: null, list: item('KR:000660:S03S@1.0.0:D1_SETUP_C4_SUPPORT_ZONE_T4:DAYS:1', '000660', 'WATCH') })).toEqual({ setup: 'C4_SUPPORT_ZONE', timing: 'T4' });
    expect(runnerPair({ runner: null, list: item('d:1', '111111', 'WATCH') })).toBeNull();
  });

  it('관찰 단계 열린 후보 = 셋업 이름 · 관찰 · 현재가(미장 넷째 자리 0 은 둘째 자리로), 진입 · 무효 · 손절은 빈칸', () => {
    const row = open(SCOPE_ID, 'AAPL', 'OBSERVING', {
      market: 'US',
      playbook: null,
      structural_scope: 'D1_SETUP_D3_DOWNTREND_SUPPORT_LADDER_T4',
      current: { price: '262.3500', as_of: '2026-10-24T11:23:48Z', age_sec: 10, source: 'D1_CLOSE', stale: true, status: 'STALE', blank_reason: null },
    } as unknown as Partial<RunnerCandidateRow>);
    const [r] = mergeRows({ rows: [] }, lists([], []), [row], true);
    const v = flowView(r, 'US', unread, NOW);
    expect(v.setup.text).not.toBe('');
    expect(v.setup.text).not.toContain('D3_');
    expect(v.state).toMatchObject({ code: null, text: '관찰' });
    expect(v.price.text).toBe('262.35');
    expect([v.e.text, v.x.text, v.h.text]).toEqual(['', '', '']);
  });

  it('국장 가격은 원 단위(검색식 수준의 소수 없음)', () => {
    const rows = mergeRows(kr(), lists([], []), [], true);
    for (const r of rows) {
      const v = flowView(r, 'KR', unread, NOW);
      for (const t of [v.e.text, v.x.text, v.h.text, v.price.text]) expect(t).not.toMatch(/\.\d/);
    }
  });
});

describe('폰 — 한 종목 한 행 + 시트(정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다")', () => {
  const stamp = (iso: string) => `T${iso.slice(11, 16)}`;

  it('행 = 이름 | 진입까지(큰 숫자), 한 줄 = 셋업 · 상태, 무장 · 발화만 강조색(후보 · 워치는 묶음 머리가 말함), 대기는 회색', () => {
    const rows = mergeRows(kr(), lists([item(ID_005930, '005930', 'WATCH')], [item(ID_003490, '003490', 'CANDIDATE')]), [], true);
    const v0 = flowView(rows[0], 'KR', unread, NOW);
    const watch = phoneLine(v0, 0);
    expect(watch).toMatchObject({ title: v0.name, lineTone: 'plain', note: '진입까지', value: v0.dist.text });
    expect(watch.line).toContain('대기');
    const candView = flowView(rows.find((r) => r.state === 'CANDIDATE')!, 'KR', unread, NOW);
    const cand = phoneLine(candView, 2);
    expect(cand.line).toMatch(/ 외 2$/);
    // 후보 묶음이어도 러너 상태가 대기면 회색, 무장하면 강조색(오늘 행동할 일)
    expect(phoneLine({ ...candView, state: v0.state }, 0).lineTone).toBe('plain');
    expect(phoneLine({ ...candView, state: { ...candView.state, code: 'ARMED' } }, 0).lineTone).toBe('accent');
    // 셋업만 줄(러너 후보 없음 · 목록 밖) = 회색
    expect(phoneLine(flowView(rows.find((r) => r.state === 'SETUP_ONLY')!, 'KR', unread, NOW), 0).lineTone).toBe('plain');
  });

  it('거리 · 현재가가 없으면 큰 숫자 없음(만들지 않음), 등급은 짧은 글자만 이름 옆', () => {
    const [r] = mergeRows({ rows: [] }, lists([], [item('c:9', '999999', 'CANDIDATE', { entry_distance_bp: null, grade: 'A' })]), [], true);
    expect(phoneLine(flowView(r, 'KR', unread, NOW), 0)).toMatchObject({ value: null, note: null, aside: 'A' });
  });

  it('시트 줄 = 줄의 칸 전부 + 세부, 값 없는 칸은 서버 사유가 있을 때만(사유를 값 자리에), 막힌 이유는 러너 게이트 칸', () => {
    const rows = mergeRows(kr(), lists([item(ID_005930, '005930', 'WATCH', { last_step_at: '2026-10-21T00:30:00Z' })], []), [], true);
    const v = flowView(rows[0], 'KR', unread, NOW);
    const facts = phoneFacts(v, { text: '섹터 상한', tip: '같은 섹터 보유 2' }, stamp);
    const labels = facts.map((f) => f.label);
    for (const l of ['상태', '셋업', '진입', '손절', '진입까지', '막힌 이유', '최근']) expect(labels).toContain(l);
    expect(facts.find((f) => f.label === '막힌 이유')).toMatchObject({ value: '섹터 상한', hint: '같은 섹터 보유 2' });
    expect(facts.find((f) => f.label === '최근')?.value).toBe('T00:30');
    for (const d of v.detail) expect(labels).toContain(d.label);
    // 값도 사유도 없는 칸은 줄이 없다 — '서버가 값도 사유도 보내지 않음' 줄로 채우지 않음
    expect(facts.every((f) => f.value !== null || (f.why ?? '') !== '')).toBe(true);
    // 러너 후보가 없는 줄은 막힌 이유 줄이 없다
    expect(phoneFacts(v, null, stamp).some((f) => f.label === '막힌 이유')).toBe(false);
  });
});
