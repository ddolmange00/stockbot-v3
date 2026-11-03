/**
 * §17 시장 후보 가드 · 화면 계산(가상 스크롤 창 · 러너 후보 거르기 · 등급 칸 · 검색식 · 발견 태그 · 비교 바구니).
 * 입력은 Rust 생산자 골든(rust/stock-host/tests/fixtures/discover/golden — stage-1 export + 실제 쓰기 경로로 채운 러너 상태 폴더)이다.
 * 꿀종목 블록(`ui.screener.v1` discover)은 생산자 골든(국장 블록 · 미장 사유)을 그대로 읽고, 네 상태 · 미장 행처럼 골든에 없는 경우는
 * 손으로 쓴 견본(fixtures/honey.ts — CONTRACT honey §3)을 골든 봉투에 넣어 본다(`withHoney`).
 * ③(2026-10-14): 후보 목록은 러너의 열린 후보다 — 구 Python 표시 스캔의 스캔 머리·깔때기·스캔 행·면·러너 조인·검색식 영수증은
 * 계약에 없다. 골든은 최종 빌드에서 다시 쓰이므로 새 계약을 **있는 것**으로 확인하고, 없앤 키가 없어도 읽히는지는 손으로 지운 사본으로 본다.
 */
import { describe, expect, it } from 'vitest';
import screenerGolden from '../../../../../rust/stock-host/tests/fixtures/discover/golden/screener.json';
import { HONEY_DISCOVER } from '../fixtures/honey';
import { GOLDEN_NOW, fixtureTopic, goldenEnvelope } from '../fixtures/index';
import {
  COMPARE_MAX,
  NO_GRADING_RULE,
  filterOptions,
  filterRows,
  gradeCell,
  gradeKey,
  keyMarket,
  pruneSelection,
  rowKey,
  screenerText,
  setFilter,
  tagGroups,
  tagText,
  toggleCompare,
  virtualWindow,
} from '../pages/discover/view';
import type { CandidateGrade, ScreenerReading } from './candidateGrade';
import { ContractError } from './contracts';
import { parseDiscover, parseScreener, parseScreenerRows } from './discover';
import { DISCOVER_TOPICS, topicForWs } from './protocol';
import type { CandidateTags, RunnerCandidateRow } from './runtime';

type Loose = Record<string, any>;

const raw = (id: (typeof DISCOVER_TOPICS)[number]): Loose => structuredClone(fixtureTopic('a', id)) as Loose;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

/** 골든 봉투의 두 시장 꿀종목 블록을 견본(`HONEY_DISCOVER`)으로 바꾼 사본 — 골든에 없는 네 상태 · 미장 행을 본다. */
function withHoney(): Loose {
  const r = raw('screener');
  for (const m of ['KR', 'US'] as const) {
    r.data.markets[m].discover = structuredClone(HONEY_DISCOVER[m]);
    r.data.markets[m].discover_blank_reason = null;
  }
  return r;
}

/** ③ 서버 모양 그대로 — 계약에 있는 키만 골라 담은 사본(`{market, counts{KR|US:{runner}}, runner, core, gaps}`). */
function contractOnly(r: Loose): Loose {
  const d = r.data;
  const runner = d.runner;
  r.data = {
    market: d.market,
    counts: { KR: { runner: d.counts.KR.runner }, US: { runner: d.counts.US.runner } },
    runner: { runtime_source: runner.runtime_source, lanes: runner.lanes, rows: runner.rows, blank_reason: runner.blank_reason },
    core: d.core,
    gaps: d.gaps,
  };
  return r;
}

describe('생산자 골든은 §17 가드를 통과한다(두 시장 같은 깊이)', () => {
  it('후보 국장·미장 = 러너 발굴 · 토글 수 = 러너 열린 후보 수 · core · 서버 공백', () => {
    const kr = parseDiscover(raw('discoverKr')).data;
    const us = parseDiscover(raw('discoverUs')).data;
    expect(kr.market).toBe('KR');
    expect(us.market).toBe('US');
    expect(kr.counts).toEqual(us.counts);
    expect(kr.counts).toEqual({ KR: { runner: 3 }, US: { runner: 1 } });
    expect(kr.runner.runtime_source.status).toBe('READY');
    // 서버 순서 = 최근 발굴 먼저(러너 결정 시각) — 화면은 순서를 바꾸지 않는다.
    expect(kr.runner.rows?.map((c) => c.symbol)).toEqual(['111111', '000660', '005930']);
    expect(kr.runner.rows?.find((c) => c.symbol === '005930')?.state).toBe('SCENARIO_READY');
    expect(us.runner.rows?.map((c) => c.symbol)).toEqual(['AAPL']);
    // 행마다 러너가 다시 적은 등급·화면 문서(세 모양 중 하나) — 서버 판본 전 응답이면 null.
    for (const row of [...(kr.runner.rows ?? []), ...(us.runner.rows ?? [])]) {
      expect(row.candidate_grade === null || ['graded', 'screen', 'absent'].includes(row.candidate_grade.kind)).toBe(true);
    }
    expect(us.core.status).toBe('PRESENT');
    expect(kr.core.status).toBe('MISSING');
    expect(kr.core.rows).toBeNull();
    for (const d of [kr, us]) expect(d.gaps.map((g) => g.field)).toEqual(expect.arrayContaining(['core_second_layer']));
    expect(kr.row_defects).toEqual([]);
  });

  it('계약 키만 있는 ③ 서버 응답이 그대로 읽힌다(없앤 칸을 요구하는 가드는 모든 봉투를 거부한다)', () => {
    const kr = parseDiscover(contractOnly(raw('discoverKr'))).data;
    expect(kr.counts.KR).toEqual({ runner: 3 });
    expect(kr.runner.rows?.length).toBe(3);
    expect(Object.keys(kr)).toEqual(['market', 'counts', 'runner', 'core', 'gaps', 'row_defects', 'cuts']);
  });

  it('검색식 — 태그 edge 한 줄 + 꿀종목 표 하나(퇴역 관심종목 모델 ui.watchlist.v1 은 서버와 함께 지움 — FIX-1021 B6)', () => {
    const s = parseScreener(raw('screener')).data;
    // 정민님 10-26: 옛 종목 발굴(꿀종목 4조건 + 회사순위)이 아니라 회사 등급 S 의 꿀종목 표 하나.
    expect(Object.keys(s.markets.KR)).toEqual(['tag_edge', 'tag_edge_blank_reason', 'discover', 'discover_blank_reason']);
    expect(s.markets.KR.tag_edge?.significant.length).toBe(1);
  });

  it('꿀종목 = 서버 기록 기간 · 수 · 행 그대로(서버 순서 = 후보 · 보유 · 셋업 있음·등급 미달 · 셋업 대기)', () => {
    const d = parseScreener(withHoney()).data.markets.KR.discover!;
    expect(d).toMatchObject({ first_day: '2026-10-28', last_day: '2026-11-03', produced_at: '2026-11-02T23:12:40Z', grade_table: 'GRADE', gaps: [] });
    expect(d.counts).toEqual({
      names: 96,
      listed: 4,
      grades: [['S', 3], ['A', 1], ['B', 0], ['C', 0], ['UNGRADED', 0]],
      status: { CANDIDATE: 1, HELD: 1, SETUP_BELOW: 1, WAITING: 1 },
    });
    expect(d.rows.map((r) => [r.code, r.status, r.card_grade])).toEqual([
      ['017890', 'CANDIDATE', 'A'],
      ['068270', 'HELD', 'C'],
      ['259960', 'SETUP_BELOW', 'D'],
      ['036570', 'WAITING', null],
    ]);
    const cand = d.rows[0];
    expect(cand).toMatchObject({
      grade: 'S',
      score: 0.81,
      score_ppm: 810000,
      grade_table: 'GRADE',
      grade_day: '2026-11-03',
      s_first: '2026-10-29',
      s_last: '2026-11-03',
      s_days: 3,
      card_score: 0.712,
      strategy: 'S03S_SWING_PULLBACK_BUY@1.6.0',
      setup: 'PB_PULL',
      entry_atr: 0.36,
      entry_strategy: 'S03S_SWING_PULLBACK_BUY',
      live_setup: true,
    });
    // null 칸의 사유({code, text})는 응답 입구에서 문장으로 — C·D 카드는 점수 없음, 셋업 없는 종목은 live_setup false.
    expect(d.rows[1]).toMatchObject({ card_score: null, strategy: null, setup: null });
    expect(d.rows[1].reasons.card_score).toContain('점수 · 셋업 · 전략 행 없음');
    expect(d.rows[2].reasons.entry_atr).toBe('진입선이 아직 없음(시나리오 전)');
    expect(d.rows[2].reasons.sector).toBe('core 스크린 순위 행에 없음(스크린 제외 종목)');
    expect(d.rows[3]).toMatchObject({ grade: 'A', live_setup: false, entry_atr: null });
    // 퇴역: 회사 등급(scrin_honey)의 항목 · 꼬리표 · 가격 위치 · 편입 칸, 판정 규칙 · 세션 머리.
    for (const gone of ['rule', 'session']) expect(d).not.toHaveProperty(gone);
    for (const gone of ['items', 'tags', 'ext200_pct', 'off_high_pct', 'since', 'days']) expect(cand).not.toHaveProperty(gone);
  });

  it('미장 = 같은 깊이 · 옛 표 기록 · 셋업 유무 모름(null + 사유) · 블록 공백(gaps)은 그대로', () => {
    const us = parseScreener(withHoney()).data.markets.US.discover!;
    expect(us.rows.map((r) => [r.code, r.status, r.card_grade, r.grade_table])).toEqual([
      ['VFC', 'CANDIDATE', 'B', 'GRADE_US'],
      ['CLOV', 'WAITING', null, 'GRADE'],
    ]);
    expect(us.grade_table).toBe('GRADE_US');
    expect(us.hot_at).toBeNull();
    expect(us.reasons.hot_at).toContain('400초 전');
    expect(us.rows[1].live_setup).toBeNull();
    expect(us.rows[1].reasons.live_setup).toContain('HOT 수요 문서');
    expect(us.gaps.map((g) => g.field)).toEqual(['grade_table']);
    expect(us.counts.status).toEqual({ CANDIDATE: 1, HELD: 0, SETUP_BELOW: 0, WAITING: 1 });
  });

  it('행은 쪽으로(`ui.screener_rows.v1`) 와도 같은 행 가드 — 사유 문장 · 결함 행만 빼기', () => {
    const rows = structuredClone(HONEY_DISCOVER.KR.rows) as Loose[];
    rows[2].status = 'PROMOTED';
    const env = goldenEnvelope('ui.screener_rows.v1', 'f1a0c3e5b7d91c05', GOLDEN_NOW.a, {
      data: { market: 'KR', rows, page: { offset: 0, count: 4, total: 4, next_offset: null, snapshot: 'screener-0123456789abcdef' } },
      files: [],
    });
    const p = parseScreenerRows(env).data;
    expect(p.rows.map((r) => r.code)).toEqual(['017890', '068270', '036570']);
    expect(p.row_defects).toMatchObject([{ list: '$.data.rows', index: 2, id: '259960' }]);
    expect(p.rows[1].reasons.setup).toContain('C · D 카드');
    expect(p.page).toEqual({ offset: 0, count: 4, total: 4, next_offset: null, snapshot: 'screener-0123456789abcdef' });
  });

  it('생산자 골든의 꿀종목 블록이 가드를 그대로 통과한다 — 국장 = 종목 등급 배치 기록 S 누적 · 미장 = 기록 없음 사유', () => {
    const env = goldenEnvelope('ui.screener.v1', 'f1a0c3e5b7d91c04', GOLDEN_NOW.a, screenerGolden as Parameters<typeof goldenEnvelope>[3]);
    const s = parseScreener(env).data;
    const kr = s.markets.KR.discover!;
    expect(kr).toMatchObject({ first_day: '2026-09-21', last_day: '2026-09-22', grade_table: 'GRADE' });
    expect(kr.counts).toMatchObject({ names: 8, listed: 6, status: { CANDIDATE: 0, HELD: 0, SETUP_BELOW: 0, WAITING: 6 } });
    // 서버 키 순서는 JSON 객체 순서(사전순일 수 있음) — 값만 본다.
    expect(Object.fromEntries(kr.counts.grades)).toEqual({ S: 5, A: 0, B: 1, C: 0, UNGRADED: 0 });
    expect(kr.rows.map((r) => [r.code, r.status, r.grade, r.s_days])).toEqual([
      ['444444', 'WAITING', 'S', 1],
      ['005930', 'WAITING', 'S', 2],
      ['111111', 'WAITING', 'S', 1],
      ['000660', 'WAITING', 'S', 1],
      ['555555', 'WAITING', 'S', 1],
      ['666666', 'WAITING', 'B', 1],
    ]);
    expect(s.row_defects).toEqual([]);
    expect(s.markets.US.discover).toBeNull();
    expect(s.markets.US.discover_blank_reason).toContain('종목 등급 기록 없음');
  });

  it('러너 사실을 못 읽은 행의 상태 = null + 사유(셋업 대기로 바꾸지 않는다)', () => {
    const r = withHoney();
    const row = r.data.markets.KR.discover.rows[3];
    row.status = null;
    row.status_blank_reason = '러너 상태 폴더를 읽지 못함';
    const s = parseScreener(r).data;
    const d = s.markets.KR.discover!;
    expect(d.rows[3]).toMatchObject({ code: '036570', status: null });
    expect(d.rows[3].reasons.status).toBe('러너 상태 폴더를 읽지 못함');
    expect(s.row_defects).toEqual([]);
  });

  it('WS 주제 이름 = 서버 topic', () => {
    expect(topicForWs('discover_kr')).toBe('discoverKr');
    expect(topicForWs('discover_us')).toBe('discoverUs');
    expect(topicForWs('watchlist')).toBeNull();
    expect(topicForWs('screener')).toBe('screener');
  });
});

describe('가드는 계약 밖 값을 거부하고, 행 결함은 그 행만 뺀다', () => {
  it('시장이 KR·US 밖이면 모델 오류', () => {
    const r = raw('discoverUs');
    r.data.market = 'JP';
    expect(contractPath(() => parseDiscover(r))).toBe('$.data.market');
  });

  it('러너 원천을 못 읽으면 rows·lanes null 그대로(빈 목록으로 바꾸지 않음), 토글 수도 null', () => {
    const r = raw('discoverKr');
    r.data.runner.rows = null;
    r.data.runner.lanes = null;
    r.data.runner.blank_reason = 'runtime.sqlite 를 열 수 없음';
    r.data.counts.KR.runner = null;
    const d = parseDiscover(r).data;
    expect(d.runner.rows).toBeNull();
    expect(d.runner.lanes).toBeNull();
    expect(d.runner.blank_reason).toBe('runtime.sqlite 를 열 수 없음');
    expect(d.counts.KR.runner).toBeNull();
  });

  it('꿀종목 행: 상태 · 등급 · 카드 글자 · 0..1 밖 값 · 음수 거리는 그 행만 결함으로 빼고, 모르는 수는 0 으로 바꾸지 않는다', () => {
    const r = withHoney();
    const d = r.data.markets.KR.discover;
    d.rows[0].card_score = 1.2;
    d.rows[1].card_grade = 'S';
    d.rows[2].entry_atr = -0.5;
    d.rows[3].grade = 'SS';
    d.counts.grades.A = null;
    d.counts.status.HELD = null;
    const got = parseScreener(r).data;
    expect(got.markets.KR.discover!.rows.map((x) => x.code)).toEqual([]);
    expect(got.row_defects.map((x) => [x.list, x.id])).toEqual([
      ['$.data.markets.KR.discover.rows', '017890'],
      ['$.data.markets.KR.discover.rows', '068270'],
      ['$.data.markets.KR.discover.rows', '259960'],
      ['$.data.markets.KR.discover.rows', '036570'],
    ]);
    expect(got.markets.KR.discover!.counts.grades).toContainEqual(['A', null]);
    expect(got.markets.KR.discover!.counts.status.HELD).toBeNull();
  });

  it('꿀종목 블록 머리가 계약 밖이면 모델 오류(행 결함이 아님) — 기록 날짜 · 상태 수 키', () => {
    const r = withHoney();
    r.data.markets.US.discover.last_day = '20261103';
    expect(contractPath(() => parseScreener(r))).toBe('$.data.markets.US.discover.last_day');
    const t = withHoney();
    delete t.data.markets.KR.discover.counts.status.HELD;
    expect(contractPath(() => parseScreener(t))).toBe('$.data.markets.KR.discover.counts.status.HELD');
    // 블록이 없으면 null + 서버 사유 그대로.
    const n = raw('screener');
    n.data.markets.KR.discover = null;
    n.data.markets.KR.discover_blank_reason = '종목 등급 기록 없음 — 종목 등급 채움 작업(grade_inputs)이 이 시장의 기록 파일을 아직 쓰지 않음';
    const kr = parseScreener(n).data.markets.KR;
    expect(kr.discover).toBeNull();
    expect(kr.discover_blank_reason).toContain('grade_inputs');
  });

  it('등급 문서가 계약 밖이면 그 행만 형식 결함으로 뺀다', () => {
    const r = raw('discoverKr');
    r.data.runner.rows[0].candidate_grade = { grade: 'Z', rule: 'x', rule_version: 'y' };
    const d = parseDiscover(r).data;
    expect(d.runner.rows?.length).toBe(2);
    expect(d.row_defects.map((x) => x.list)).toEqual(['$.data.runner.rows']);
  });
});

describe('화면 계산 — 값을 만들지 않는다', () => {
  // 러너 행의 화면 함수 단위 시험 — 형식이 맞는 최소 행을 여기서 만든다(골든은 등급 문서가 한 모양뿐).
  const graded = (g: 'A' | 'B' | 'C'): CandidateGrade => ({
    kind: 'graded', rule: 's04_candidate_grade.v4', rule_version: 'axes5:a3:b2:pb50', grade: g, axes_hit: ['SCREENER_HIT', 'LEADERSHIP'],
    axes_missing: [], a_reachable: g !== 'A', playbook: null, candidate_types: [], screen: null, screeners: [], hidden_gem_grade: null,
    source_tags: [], source_eligible: null, starter_grade: null, blank_reason: null,
  });
  const pass: ScreenerReading = { screener: 'SCREENER_SEPA_STAGE2', verdict: 'MATCH', gate: null, after_undecided: null, undecided: [], receipt: null };
  const screenOnly: CandidateGrade = {
    kind: 'screen', rule: 's04_candidate_grade.v4', rule_version: 'axes5:a3:b2:pb50', candidate_types: null, screen: null,
    screeners: [
      pass,
      { screener: 'SCREENER_THEME_LEADER', verdict: 'DIED_AT', gate: 'THEME_CLUSTER_MEMBER', after_undecided: false, undecided: [], receipt: 'SCREENER_THEME_LEADER_DIED_AT_THEME_CLUSTER_MEMBER' },
    ],
    blank_reason: null,
  };
  const absent: CandidateGrade = { kind: 'absent', cause: { owner: 'desk', code: 'DESK_SCENARIO_NOT_PUBLISHED', args: {} }, blank_reason: null };
  const row = (id: string, over: Partial<RunnerCandidateRow>): RunnerCandidateRow => ({
    candidate_id: id, instrument_id: `KR:${id}`, market: 'KR', symbol: id, name: null, strategy_id: 'S04_SWING_BREAKOUT', strategy_version: '1.0.0',
    structural_scope: 'base-1', horizon: 'DAYS', discovery_axis: 'STRUCTURAL', state: 'DISCOVERED', entry_state: null, revision: 1,
    created_at: null, observing_at: null, ready_at: null, last_step_at: null, decision: null, last_why_not: null, order: null, family: null,
    scenario: null, terminal_reason: null, ended_at: null, blank_reason: null, current: null, distance: null, playbook: null, candidate_grade: null,
    ...over,
  });
  const rows = (): RunnerCandidateRow[] => [
    row('005930', { state: 'SCENARIO_READY', entry_state: 'WATCH', candidate_grade: graded('B') }),
    row('000660', { state: 'OBSERVING', candidate_grade: absent }),
    row('035720', { strategy_id: 'S11_SETUP', candidate_grade: screenOnly }),
    row('123456', { candidate_grade: graded('B') }),
  ];

  it('가상 스크롤: 보이는 행 + 위아래 여유만 그린다(200행 → 30행 안쪽)', () => {
    const w = virtualWindow(0, 600, 60, 200, 8);
    expect(w).toEqual({ start: 0, end: 19, offset: 0, total: 200 * 60 });
    const mid = virtualWindow(6000, 600, 60, 200, 8);
    expect(mid.start).toBe(92);
    expect(mid.end - mid.start).toBeLessThanOrEqual(30);
    expect(mid.offset).toBe(92 * 60);
    // 범위를 넘은 스크롤·빈 목록에도 창은 목록 안.
    expect(virtualWindow(1e9, 600, 60, 25, 8).end).toBe(25);
    expect(virtualWindow(0, 600, 60, 0, 8)).toEqual({ start: 0, end: 0, offset: 0, total: 0 });
  });

  it('거르기: 칸의 값 목록은 행을 세기만 하고(많은 순 · 값 없음은 뒤), 거르기는 순서를 지키며 빼기만 한다', () => {
    const all = rows();
    const opts = filterOptions(all);
    expect(opts.grade).toEqual([
      { code: 'B', count: 2 },
      { code: 'DESK_SCENARIO_NOT_PUBLISHED', count: 1 },
      { code: NO_GRADING_RULE, count: 1 },
    ]);
    expect(opts.entry_state).toEqual([{ code: 'WATCH', count: 1 }, { code: null, count: 3 }]);
    const sel = setFilter({}, 'grade', 'B');
    expect(filterRows(all, sel).map((r) => r.symbol)).toEqual(['005930', '123456']);
    expect(filterRows(all, setFilter(sel, 'grade', undefined))).toEqual(all);
    // 값 없음(null)도 고를 수 있다.
    expect(filterRows(all, setFilter({}, 'entry_state', null)).every((r) => r.entry_state === null)).toBe(true);
    // 목록에서 사라진 값의 선택은 걷어 낸다.
    expect(pruneSelection({ grade: ['A'], strategy: ['S11_SETUP'] }, opts)).toEqual({ strategy: ['S11_SETUP'] });
  });

  it('등급 칸: S04 = 러너 등급 글자 · 등급 규칙 없는 패키지 = "규칙 없음"(빈칸 아님) · 문서 없음 = 빈 원 + 레지스트리 원인', () => {
    expect(gradeKey(graded('A'))).toBe('A');
    expect(gradeCell(graded('B'))).toMatchObject({ text: 'B', mark: false });
    expect(gradeCell(graded('B')).tip).toContain('적중 축 스크리너 적중 · 주도주');
    expect(gradeCell(screenOnly)).toMatchObject({ text: '규칙 없음', mark: false });
    expect(gradeCell(screenOnly).tip).toContain('검색식 통과 1/2');
    const a = gradeCell(absent);
    expect(a.mark).toBe(true);
    expect(a.tip).toContain('러너가 이 후보의 시나리오 평가 문서를 게시하지 않음');
    expect(a.tip).not.toContain('DESK_');
    // 옛 서버(원인 키 없음) = 서버 문장.
    expect(gradeCell({ kind: 'absent', cause: null, blank_reason: '러너가 평가를 게시한 적 없음' }).tip).toBe('러너가 평가를 게시한 적 없음');
  });

  it('검색식: 통과 · 탈락 지점 관문 · 판정 못 함(처음 관문) · 검색식 층 없음 — 사전 말', () => {
    expect(screenerText(pass)).toEqual({ verdict: '통과', gate: null, note: null });
    const died = screenerText({ screener: 'SCREENER_THEME_LEADER', verdict: 'DIED_AT', gate: 'TURNOVER_FLOOR', after_undecided: true, undecided: [], receipt: null });
    expect(died).toEqual({ verdict: '탈락', gate: 'TURNOVER_FLOOR', note: '앞 관문 중 판정 못 한 것이 있었음' });
    const und: ScreenerReading = { screener: 'SCREENER_SUPPLY_LEADER', verdict: 'UNDECIDED', gate: 'SUPPLY_STREAK', after_undecided: null, undecided: ['SUPPLY_STREAK', 'RS_LEADER_OR_SUPPLY_ACCEL'], receipt: null };
    expect(screenerText(und)).toEqual({ verdict: '판정 못 함', gate: 'SUPPLY_STREAK', note: '판정 못 한 관문 2개' });
    expect(screenerText({ ...und, verdict: null, gate: null, undecided: [] }).verdict).toBe('이 시장에 검색식 층 없음');
  });

  it('발견 태그: 가족별로 묶고(레지스트리 가족 순서) · 판정 못 한 태그는 따로 · 지지 합류는 수 그대로', () => {
    const tags: CandidateTags = {
      status: 'TAGGED', rule: 'candidate-tags.2026-10-18.1', screened_at: null, as_of_bar: null, why: null, cause: null,
      present: [
        { tag: 'SCREENER_SEPA_STAGE2', family: 'screener' },
        { tag: 'TREND_TEMPLATE_PASS', family: 'trend_template' },
        { tag: 'LEVEL_CONFLUENCE_5', family: 'level_confluence' },
      ],
      undecided: [{ tag: 'SELECT_QUALITY_JUDGED', family: 'select_quality' }, { tag: 'NEW_TAG', family: 'brand_new' }],
    };
    expect(tagGroups(tags).map((g) => g.family)).toEqual(['trend_template', 'level_confluence', 'screener', 'select_quality', 'brand_new']);
    expect(tagGroups(tags).find((g) => g.family === 'select_quality')).toEqual({ family: 'select_quality', present: [], undecided: ['SELECT_QUALITY_JUDGED'] });
    expect(tagText('LEVEL_CONFLUENCE_5')).toBe('지지 레벨 5중 합류');
    expect(tagText('SCREENER_SEPA_STAGE2')).toBe('SEPA 2단계');
    // 행이 없거나 못 읽으면 칸이 null — 묶음은 비고, 까닭은 호출자가 cause 로 말한다.
    expect(tagGroups({ ...tags, present: null, undecided: null })).toEqual([]);
  });

  it('비교 바구니: 키 = 시장:러너 후보 id · 최대 3, 같은 키는 빼기', () => {
    const keys = rows().map((r) => rowKey('KR', r));
    expect(keyMarket(keys[0])).toBe('KR');
    expect(keyMarket('JP:x')).toBeNull();
    let basket: string[] = [];
    for (const k of keys) basket = toggleCompare(basket, k);
    expect(basket).toEqual(keys.slice(0, COMPARE_MAX));
    expect(toggleCompare(basket, keys[1])).toEqual([keys[0], keys[2]]);
  });
});
