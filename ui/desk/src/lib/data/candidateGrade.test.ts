/**
 * ③(2026-10-14) 러너 후보 서랍의 러너 기록 가드 — `candidate_grade`(세 모양) · `tags` · `capital_rank`.
 * 등급 문서는 러너가 시나리오 평가 문서에 다시 적은 것(`stock_strategy::candidate_grade::CandidateGradeReport` serde 모양)이고,
 * 골든 러너 상태에는 평가 문서가 한 모양뿐이라 세 모양은 serde 모양대로 손으로 쓴 최소 문서로 본다. 후보 모델 봉투는 Rust 골든
 * (`runtime_candidate_kr.json`) 사본에 세 칸을 넣거나 빼서 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import { parseCandidateGrade } from './candidateGrade';
import { ContractError } from './contracts';
import { parseRuntimeDetail, type RuntimeRequest } from './runtime';

type Loose = Record<string, any>;

function contractPath(fn: () => unknown): string {
  try {
    fn();
  } catch (e) {
    if (e instanceof ContractError) return e.path;
    throw e;
  }
  throw new Error('ContractError 가 나지 않음');
}

/** ScreenFacts(serde) — 판독 상태는 `state` 태그, RsMapMiss 는 `code` 태그, 날짜는 YYYY-MM-DD, 봉 이름표는 ns 정수. */
const SCREEN: Loose = {
  as_of_bar_ns: 1_728_864_000_000_000_000,
  close: 71200,
  scan: { open: 70000, high: 71500, low: 69800, close: 71200, prior_high: 70500, prior_low: 69000, prior_close: 70100, atr: 1850.5, rvol: 1.84 },
  trend_template: { grade: 'NEAR', criteria: [true, true, true, true, true, false, false], criteria_met: 5 },
  trend_state: 'UPTREND',
  momentum_52w: false,
  rs: { state: 'NO_MAP', miss: { code: 'TOO_FEW_SYMBOLS', scored: 12 } },
  residual: { state: 'UNRATED', pool: 800 },
  dynamic: { state: 'NO_MAP', why: '횡단면 없음' },
  sector: { state: 'RATED', sector: '반도체', rank: 3, n_sectors: 27, rs_pct: 4.21, pctile: 92.3, is_leading: true, is_lagging: false, members: 2400 },
  reference: { sector: '반도체', sector_as_of: '2026-10-13', market_cap: 4.2e14, market_cap_as_of: '2026-10-13' },
  engines: { present: ['VCP_DETECTED'], undecided: [], voted: ['vcp'], support_zone: { state: 'DECIDED', zone: null }, resistance_zone: { state: 'UNDECIDED' } },
  context: { turnover: 1.2e12, turnover_floor: 5e9, market_cap: 4.2e14, market_cap_cap: 2e12 },
  screener_layer: true,
  inputs: { decided: { FUND_QUALITY_STRONG: true }, undecided: { SUE_EARNINGS_PREMIUM: '연간 EPS 연속 없음' } },
};

const SCREENERS: Loose[] = [
  { screener: 'SCREENER_SEPA_STAGE2', verdict: { verdict: 'MATCH' }, receipt: null },
  { screener: 'SCREENER_THEME_LEADER', verdict: { verdict: 'DIED_AT', gate: 'THEME_CLUSTER_MEMBER', after_undecided: false }, receipt: 'SCREENER_THEME_LEADER_DIED_AT_THEME_CLUSTER_MEMBER' },
  { screener: 'SCREENER_SUPPLY_LEADER', verdict: { verdict: 'UNDECIDED', gate: 'SUPPLY_STREAK', undecided: ['SUPPLY_STREAK'] }, receipt: null },
];

/** S04 문서(`grade_document` — 보고서 + starter_grade). */
const S04: Loose = {
  rule: 's04_candidate_grade.v4',
  rule_version: 'axes5:a3:b2:pb50',
  grade: 'B',
  axes_hit: ['SCREENER_HIT', 'LEADERSHIP'],
  axes_missing: [{ axis: 'SUPPORT_CONFLUENCE', outcome: 'UNDECIDED', why: '엔진 층 판정 불가' }],
  a_reachable: true,
  playbook: {
    playbook: 'SWING_BREAKOUT',
    score: 62.5,
    range: [55, 70],
    range_may_lack_score: false,
    axes: [
      { axis: 'base_structure', weight: 1, score: 100, state: 'scored', why: null },
      { axis: 'sector_rs', weight: 1, score: null, state: 'undecided', why: '섹터 스냅샷 없음' },
    ],
  },
  candidate_types: ['SWING_BREAKOUT'],
  screen: SCREEN,
  screeners: SCREENERS,
  hidden_gem_grade: null,
  source_tags: ['SCREENER_SEPA_STAGE2'],
  source_eligible: true,
  starter_grade: null,
  blank_reason: null,
};

/** 등급 규칙이 없는 패키지(`screen_document` — 다섯 칸만, 등급 키 없음). */
const SCREEN_ONLY: Loose = { rule: S04.rule, rule_version: S04.rule_version, screen: SCREEN, screeners: SCREENERS, candidate_types: null, blank_reason: null };

describe('candidate_grade — 등급 키의 있고 없음으로 세 모양을 가른다', () => {
  it('S04 = §3-3 등급 · 축 · 플레이북 점수(범위) · 원천 그대로', () => {
    const g = parseCandidateGrade(structuredClone(S04), '$');
    if (g.kind !== 'graded') throw new Error(g.kind);
    expect(g.grade).toBe('B');
    expect(g.axes_missing).toEqual([{ axis: 'SUPPORT_CONFLUENCE', outcome: 'UNDECIDED', why: '엔진 층 판정 불가' }]);
    expect(g.playbook).toMatchObject({ playbook: 'SWING_BREAKOUT', score: 62.5, range_lo: 55, range_hi: 70 });
    expect(g.playbook?.axes[1]).toEqual({ axis: 'sector_rs', weight: 1, score: null, state: 'undecided', why: '섹터 스냅샷 없음' });
    expect(g.starter_grade).toBeNull();
    expect(g.source_eligible).toBe(true);
    expect(g.screeners.map((s) => [s.verdict, s.gate])).toEqual([
      ['MATCH', null],
      ['DIED_AT', 'THEME_CLUSTER_MEMBER'],
      ['UNDECIDED', 'SUPPLY_STREAK'],
    ]);
  });

  it('등급 키가 없으면 등급 규칙 없는 패키지 — 화면과 검색식만(빈칸이 아니다)', () => {
    const g = parseCandidateGrade(structuredClone(SCREEN_ONLY), '$');
    expect(g.kind).toBe('screen');
    if (g.kind !== 'screen') return;
    expect(g.candidate_types).toBeNull();
    const sc = g.screen!;
    expect(sc.close).toBe(71200);
    expect(sc.scan).toEqual({ close: 71200, prior_close: 70100, atr: 1850.5, rvol: 1.84 });
    expect(sc.trend_template).toEqual({ grade: 'NEAR', criteria_met: 5 });
    expect(sc.rs).toMatchObject({ state: 'NO_MAP', miss: 'TOO_FEW_SYMBOLS', scored: 12 });
    expect(sc.sector).toMatchObject({ state: 'RATED', sector: '반도체', rank: 3, n_sectors: 27, is_leading: true });
    expect(sc.reference).toEqual({ sector: '반도체', sector_as_of: '2026-10-13', market_cap: 4.2e14, market_cap_as_of: '2026-10-13' });
    expect(sc.as_of_bar?.slice(0, 10)).toBe('2024-10-14');
  });

  it('문서가 없으면 grade null + 레지스트리 원인(옛 서버는 원인 키 없이 서버 문장)', () => {
    expect(parseCandidateGrade({ grade: null, cause: { owner: 'desk', code: 'DESK_SCENARIO_NOT_PUBLISHED', args: {} }, blank_reason: null }, '$')).toEqual({
      kind: 'absent',
      cause: { owner: 'desk', code: 'DESK_SCENARIO_NOT_PUBLISHED', args: {} },
      blank_reason: null,
    });
    expect(parseCandidateGrade({ grade: null, blank_reason: '러너가 평가를 게시한 적 없음' }, '$')).toEqual({ kind: 'absent', cause: null, blank_reason: '러너가 평가를 게시한 적 없음' });
  });

  it('빈 화면 사실의 원인 = 러너가 그 칸 옆에 적은 레지스트리 코드(없으면 null — 원인을 싣기 전 판)', () => {
    const blank = { ...SCREEN, scan: null, trend_state: null, scan_blank_reason: 'SCAN_SCREEN_HISTORY_SHORT{have=20,need=25}', trend_state_blank_reason: 'SCAN_SCREEN_WINDOW_UNREADABLE' };
    const g = parseCandidateGrade(structuredClone({ ...SCREEN_ONLY, screen: blank }), '$');
    if (g.kind !== 'screen') throw new Error(g.kind);
    expect(g.screen?.causes).toEqual({ scan: 'SCAN_SCREEN_HISTORY_SHORT{have=20,need=25}', trend_template: null, trend_state: 'SCAN_SCREEN_WINDOW_UNREADABLE', market_cap: null });
    const full = parseCandidateGrade(structuredClone(S04), '$');
    if (full.kind !== 'graded') throw new Error(full.kind);
    expect(full.screen?.causes).toEqual({ scan: null, trend_template: null, trend_state: null, market_cap: null });
  });

  it('세대 29: 러너 일일 후보 기록 카드(basis 키) — 등급 A~D · 진입을 받는지 그대로', () => {
    const card = {
      grade: 'D', basis: 'CANDIDATE_DAY_NAMES', card_session: '2026-10-23', card_setup: null, card_score_ppm: null,
      card_updated_at: null, starter_grade: null, admitted_grades: 'A·B', admitted_basis: 'DEPLOY', admitted_reason: null,
      rule_version: null, a_reachable: null, axes_hit: [], axes_missing: [], playbook: null, source_eligible: null,
      source_tags: [], blank_reason: null,
    };
    const g = parseCandidateGrade(card, '$');
    if (g.kind !== 'card') throw new Error(g.kind);
    expect([g.grade, g.basis, g.starter_grade, g.admitted_grades]).toEqual(['D', 'CANDIDATE_DAY_NAMES', null, 'A·B']);
    const b = parseCandidateGrade({ ...card, grade: 'B', basis: 'CANDIDATE_DAY', card_setup: 'A2_BOX_BREAKOUT', card_score_ppm: 712_000, starter_grade: 'B' }, '$');
    if (b.kind !== 'card') throw new Error(b.kind);
    expect([b.grade, b.starter_grade, b.card_score_ppm]).toEqual(['B', 'B', 712_000]);
    expect(contractPath(() => parseCandidateGrade({ ...card, basis: 'GUESS' }, '$'))).toBe('$.basis');
  });

  it('계약 밖 등급·검색식 답은 거부(화면이 짐작하지 않는다)', () => {
    expect(contractPath(() => parseCandidateGrade({ ...structuredClone(S04), grade: 'D' }, '$'))).toBe('$.grade');
    const odd = structuredClone(SCREEN_ONLY);
    odd.screeners[0].verdict = { verdict: 'MAYBE' };
    expect(contractPath(() => parseCandidateGrade(odd, '$'))).toBe('$.screeners[0].verdict.verdict');
  });
});

describe('ui.runtime_candidate.v1 — 러너 기록 세 칸(골든 사본)', () => {
  const REQ: RuntimeRequest = { kind: 'candidate', id: 'KR:005930:W01@1.0.0:base-1:DAYS:1' };
  const golden = (): Loose => structuredClone(fixtureRuntime('a', REQ)) as Loose;
  const read = (value: Loose) => {
    const env = parseRuntimeDetail('candidate', value);
    if (env.schema !== 'ui.runtime_candidate.v1') throw new Error(env.schema);
    return env.data;
  };

  it('세 칸이 실리면 타입대로 — 태그는 가족과 함께, 자본 순위의 빈 사유(객체)는 문장으로', () => {
    const v = golden();
    v.data.candidate_grade = structuredClone(S04);
    v.data.tags = {
      status: 'TAGGED',
      rule: 'candidate-tags.2026-10-18.1',
      screened_at: '2026-10-14T00:12:00.123456Z',
      as_of_bar: '2026-10-13T00:00:00Z',
      present: [{ tag: 'TREND_TEMPLATE_NEAR', family: 'trend_template' }],
      undecided: [{ tag: 'SELECT_QUALITY_JUDGED', family: 'select_quality' }],
      why: null,
      cause: null,
    };
    v.data.capital_rank = { rank: null, package: null, rank_blank_reason: { code: 'NOT_APPLICABLE', text: '셋업 후보가 아님 — 자본 순위는 셋업 패키지의 쌍마다 정해짐' } };
    const d = read(v);
    expect(d.candidate_grade?.kind).toBe('graded');
    expect(d.tags?.status).toBe('TAGGED');
    expect(d.tags?.present).toEqual([{ tag: 'TREND_TEMPLATE_NEAR', family: 'trend_template' }]);
    expect(d.capital_rank).toEqual({ rank: null, package: null, rank_blank_reason: '셋업 후보가 아님 — 자본 순위는 셋업 패키지의 쌍마다 정해짐' });
  });

  it('태그 행이 없으면 칸은 null + 레지스트리 원인 · 순위가 있으면 순위와 패키지', () => {
    const v = golden();
    v.data.tags = {
      status: null, rule: null, screened_at: null, as_of_bar: null, present: null, undecided: null, why: null,
      cause: { owner: 'desk', code: 'DESK_TAGS_UNREADABLE', args: { error: 'candidate_tags.v1 로 읽을 수 없음 — x' } },
    };
    v.data.capital_rank = { rank: 3, package: 'S11_A2_BOX@1.0.0', rank_blank_reason: null };
    const d = read(v);
    expect(d.tags?.present).toBeNull();
    expect(d.tags?.cause).toEqual({ owner: 'desk', code: 'DESK_TAGS_UNREADABLE', args: { error: 'candidate_tags.v1 로 읽을 수 없음 — x' } });
    expect(d.capital_rank).toEqual({ rank: 3, package: 'S11_A2_BOX@1.0.0', rank_blank_reason: null });
    // 계약 밖 태그 상태는 거부.
    v.data.tags.status = 'MAYBE';
    expect(contractPath(() => read(v))).toBe('$.data.tags.status');
  });

  it('③ 전 서버(세 칸 없음) = null — 화면은 계약 공백(지어내지 않음)', () => {
    const v = golden();
    delete v.data.candidate_grade;
    delete v.data.tags;
    delete v.data.capital_rank;
    const d = read(v);
    expect([d.candidate_grade, d.tags, d.capital_rank]).toEqual([null, null, null]);
  });
});

describe('진입 등급 밖 카드(2026-10-26) — 등급 글자 없이 사유만', () => {
  it('서버 card_grade 의 진입 등급 밖 모양 = absent + 문장 사유(원인 키 없음)', () => {
    const doc = {
      grade: null,
      grade_blank_reason: '카드 등급이 러너 진입 등급(A·B) 밖 — 진입 후보 등급이 아니라 등급을 싣지 않음',
      basis: 'CANDIDATE_DAY_NAMES',
      card_session: '2023-11-14',
      card_setup: null,
      card_score_ppm: null,
      card_updated_at: null,
      starter_grade: null,
      admitted_grades: 'A·B',
      admitted_basis: 'DEPLOY',
      rule_version: null,
      a_reachable: null,
      axes_hit: [],
      axes_missing: [],
      playbook: null,
      source_eligible: null,
      source_tags: [],
      admitted_reason: null,
      blank_reason: '카드 등급이 러너 진입 등급(A·B) 밖 — 진입 후보 등급이 아니라 등급을 싣지 않음',
    };
    const g = parseCandidateGrade(doc, '$.candidate_grade');
    expect(g.kind).toBe('absent');
    if (g.kind !== 'absent') return;
    expect(g.cause).toBeNull();
    expect(g.blank_reason).toContain('진입 등급(A·B) 밖');
    expect(JSON.stringify(g)).not.toMatch(/"[CD]"/);
  });
});
