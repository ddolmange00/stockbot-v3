/**
 * `ui.symbol_plan.v1` 가드 — Rust 생산자 골든(`rust/stock-host/tests/fixtures/symbol_plan/golden/*.json`, symbol_plan 테스트가 쓴다)을
 * §14 봉투에 싸서 가드에 통과시킨다(손으로 쓴 예제 없음). 생산자 출력이 바뀌면 여기가 먼저 깨진다.
 * 검사: 가드가 받아들이는지 · null 을 0·빈 값으로 바꾸지 않는지 · 계획 선·상자가 서버 좌표 그대로인지 · 문장에 원 코드가 없는지.
 */
import { describe, expect, it } from 'vitest';
import kr from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr.json';
import krRunner from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr_runner.json';
import us from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_us.json';
import none from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_none.json';
import gaps from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_gaps.json';
import krX from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr_x.json';
import usX from '../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_us_x.json';
import { term } from '../glossary';
import { goldenEnvelope } from '../fixtures/index';
import { ContractError } from './guard';
import { parseSymbolPlan, SYMBOL_PLAN_SCHEMA, type SymbolPlanData } from './symbolPlan';
import { estimateText, ladderColumns, mergeLevels, planBoxes, planLevels, rowPrice } from '../pages/analysis/planView';

const RAW_CODE = /[A-Z]{2,}_[A-Z0-9_]+/;
/** 패키지 판본 번호(1.0.0 꼴) — 문장에는 쓰지 않는다(G1, 리드 10-18: 판본은 package · ladder.version 칸에만). */
const VERSION = /\d+\.\d+\.\d+/;
/** 화면이 보이는 서버 문장 — 요약 줄 · 사다리 문장 · 사다리 칸 메모(거부) · '활성 시' 열 문장 · 계획 상태 사유. */
const sentences = (p: SymbolPlanData): string[] =>
  [
    ...p.summary.map((line) => line.text),
    p.ladder?.text,
    p.ladder?.refusal?.text,
    p.ladder?.if_active?.text,
    p.ladder?.if_active?.refusal?.text,
    p.status_reason?.reason,
  ].filter((t): t is string => typeof t === 'string');
type Golden = { data: unknown; files: never[] };
const parse = (g: Golden): SymbolPlanData =>
  parseSymbolPlan(goldenEnvelope(SYMBOL_PLAN_SCHEMA, '0123456789abcdef', '2026-09-25T09:00:00Z', g as never)).data;

describe('ui.symbol_plan.v1 — 골든 다섯', () => {
  const plans = { kr: parse(kr as Golden), krRunner: parse(krRunner as Golden), us: parse(us as Golden), none: parse(none as Golden), gaps: parse(gaps as Golden) };

  it('계획 상태 = 서버 값, 요약은 3~5줄이고 원 코드 없음', () => {
    expect(plans.kr.status).toBe('PLAN');
    expect(plans.us.market).toBe('US');
    expect(plans.none.status).toBe('NO_PLAN');
    for (const p of [plans.kr, plans.krRunner, plans.us]) {
      expect(p.summary.length).toBeGreaterThanOrEqual(3);
      expect(p.summary.length).toBeLessThanOrEqual(5);
    }
    for (const p of Object.values(plans)) {
      for (const line of p.summary) {
        expect(line.text).not.toMatch(RAW_CODE);
        expect(line.text).not.toContain('§');
        expect(line.text).not.toContain('ui.');
      }
    }
  });

  it('문장에는 판본 번호도 원 코드도 없다(골든 일곱) — 판본은 package · ladder.version 칸에만', () => {
    for (const g of [kr, krRunner, us, none, gaps, krX, usX]) {
      const p = parse(g as Golden);
      for (const t of sentences(p)) {
        expect(t).not.toMatch(VERSION);
        expect(t).not.toMatch(RAW_CODE);
      }
    }
    // 판본은 칸으로는 남는다(열 제목 · 툴팁이 읽는 값).
    expect(plans.kr.ladder?.version).toMatch(VERSION);
  });

  it('1.0.0 활성 = 지금 1트랜치 + 사다리 정책 활성 시 칸(정책의 사람 말, 판본·코드 없음), 1.1.0 활성 = 스타터·본진입·2·3차', () => {
    const one = ladderColumns(plans.kr);
    expect(one.map((c) => c.rows.map((r) => r.leg))).toEqual([['MAIN'], ['STARTER', 'MAIN']]);
    const ifActive = plans.kr.ladder?.if_active;
    expect(ifActive?.version).toBeNull();
    expect(one[1].title).toBe(`${ifActive?.policy_name ?? '사다리 정책'} 활성 시`);
    expect(one[1].title).not.toContain('1.1.0');
    expect(one[1].title).not.toMatch(RAW_CODE);
    expect(one[1].note).not.toBeNull();
    // 열 제목은 서버의 정책 이름 그대로 — id(tranche_policy)는 글자로 나오지 않는다.
    const named = { ...plans.kr, ladder: { ...plans.kr.ladder!, if_active: { ...ifActive!, policy_name: '스타터 사다리 정책' } } };
    expect(ladderColumns(named)[1].title).toBe('스타터 사다리 정책 활성 시');
    const active = ladderColumns(plans.krRunner);
    expect(active).toHaveLength(1);
    expect(active[0].rows.map((r) => r.leg)).toEqual(['STARTER', 'MAIN', 'LEG2', 'LEG3']);
    expect(rowPrice(active[0].rows[1])).toMatch(/~/);
  });

  it('차트 선 = 서버 계획 좌표(트리거·손절·2·3차), 같은 가격의 카드 선은 한 번만', () => {
    const p = plans.krRunner;
    const lv = planLevels(p.chart.lines);
    const price = (key: string) => lv.find((l) => l.key === key)?.price ?? null;
    expect(price('plan:trigger')).toBe(p.wait?.trigger);
    expect(price('plan:stop')).toBe(p.stop?.price);
    const legs = p.ladder?.rows.filter((r) => r.leg === 'LEG2' || r.leg === 'LEG3') ?? [];
    expect(legs.length).toBe(2);
    for (const r of legs) expect(price(`plan:${r.leg.toLowerCase()}`)).toBe(r.price);
    expect(lv.find((l) => l.key === 'plan:leg2')?.tone).toBe('leg');
    const card = [{ key: 'A:entry', price: p.wait?.trigger as string, label: 'A 진입', tone: 'entry' as const }];
    const merged = mergeLevels(card, lv);
    expect(merged.filter((l) => Number(l.price) === Number(p.wait?.trigger))).toHaveLength(1);
  });

  it('자리 상자 = 서버 존의 생성 거래일부터(그 날 봉이 없으면 다음 봉, 보이는 구간 앞이면 첫 봉)', () => {
    const p = plans.kr;
    expect(p.chart.zones.length).toBeGreaterThan(0);
    const z = p.chart.zones[0];
    const bars = [
      { date: '2000-01-03', time: null },
      { date: z.from as string, time: null },
      { date: '2099-01-02', time: null },
    ] as never[];
    const boxes = planBoxes(p, bars);
    expect(boxes[0]).toMatchObject({ from: 1, lo: Number(z.lo), hi: Number(z.hi), label: z.label, tone: 'wait' });
    const later = planBoxes(p, [{ date: '2099-01-02', time: null }] as never[]);
    expect(later[0].from).toBe(0);
    expect(planBoxes(null, bars)).toEqual([]);
  });

  it('없는 값은 서버 사유와 함께 null — 0·빈 문자열로 바뀌지 않음', () => {
    expect(plans.none.stop?.price).toBeNull();
    expect(plans.none.stop?.blank_reason).toBeTruthy();
    expect(plans.none.chart.lines).toEqual([]);
    expect(plans.gaps.now?.grade.grade).toBeNull();
    expect(plans.gaps.now?.grade.blank_reason).toBeTruthy();
    expect(plans.gaps.now?.runner.family).toBeNull();
    // 등급을 매기지 않는 패키지(셋업 V2 아님)에 카드가 없으면 러너는 등급으로 거르지 않는다(FIX-1025 C2).
    expect(plans.gaps.against.map((a) => a.code)).not.toContain('GRADE_UNKNOWN');
    // 데스크의 존·통계·구조 관측은 반대 근거가 아니라 관측(판정 아님)에 온다.
    for (const p of Object.values(plans)) {
      for (const a of p.against) expect(['EDGE_LOW_SAMPLE', 'EDGE_CI_LOW', 'RESISTANCE_BEFORE_TP1', 'RESISTANCE_IN_CHASE', 'STRUCTURE_BEAR', 'TRIGGER_ZONE_REJECTS', 'EDGE_NO_ESTIMATE']).not.toContain(a.code);
    }
    expect(plans.kr.observations.map((a) => a.code)).toContain('EDGE_LOW_SAMPLE');
  });

  it('조건부 빈도 = 서버 숫자를 % 로만, 비율이 없으면 표본만', () => {
    expect(estimateText({ n: 24, n_eff: 18, rate: 0.6234, ci_lo: 0.42, ci_hi: 0.78 })).toBe('62% (42%~78%) · 표본 24건 · 유효 18.0');
    expect(estimateText({ n: 4, n_eff: 4, rate: null, ci_lo: null, ci_hi: null })).toBe('비율 없음 · 표본 4건 · 유효 4.0');
    expect(estimateText(null)).toBe('—');
  });

  it('계약을 벗어난 값은 거부(사다리 칸 이름)', () => {
    const bad = structuredClone(krRunner) as { data: { ladder: { rows: { leg: string }[] } } };
    bad.data.ladder.rows[0].leg = 'LEG9';
    expect(() => parse(bad as Golden)).toThrow(ContractError);
  });
});

describe('ui.symbol_plan.v1 — §4-1 무효화 모델(S04 1.3.0) 골든', () => {
  const x = parse(krX as Golden);
  const us = parse(usX as Golden);

  it('판본별 계획 모델 = 서버 값(1.0.0 1트랜치 · 1.1.0 스타터 사다리 · 1.3.0 무효화 모델)', () => {
    expect(parse(kr as Golden).package?.plan_model).toBe('ONE_TRANCHE');
    expect(parse(krRunner as Golden).package?.plan_model).toBe('STARTER_LADDER');
    expect(x.package?.plan_model).toBe('X_MODEL');
    expect(x.ladder?.model).toBe('X_MODEL');
    expect(parse(krRunner as Golden).invalidation_model).toBeNull();
  });

  it('X·H·쿠션·확인 = 서버 값, 손절 = H, 사다리 2·3차는 X 위·스타터 아래', () => {
    const im = x.invalidation_model!;
    expect(im.x).not.toBeNull();
    expect(im.hard_stop).toBe(x.stop?.price);
    expect(Number(im.hard_stop)).toBeLessThan(Number(im.x));
    expect(Number(im.x) - Number(im.hard_stop)).toBe(Number(im.cushion));
    expect(im.confirm.status).toBe('READY');
    expect(im.exits.map((e) => e.code)).toEqual(['EXIT_BY_AVG_STOP_LOSS', 'EXIT_BY_AVG_TAKE_PROFIT']);
    const legs = x.ladder?.rows.filter((r) => r.leg === 'LEG2' || r.leg === 'LEG3') ?? [];
    expect(legs.length).toBeGreaterThan(0);
    for (const r of legs) expect(Number(r.price)).toBeGreaterThan(Number(im.x));
    expect(x.ladder?.x_plan?.planned_average).not.toBeNull();
    expect(x.reward?.rr_mult).toBe(1);
    // STR-27: the US close of X is judged (once, five minutes before the regular close).
    expect(us.invalidation_model?.confirm.status).toBe('READY');
    expect(us.against.map((a) => a.code)).not.toContain('X_CONFIRM_NOT_READY');
  });

  it('차트: X·H 선과 정상 눌림·쿠션 상자 = 서버 lo·hi 그대로(화면 계산 없음)', () => {
    const im = x.invalidation_model!;
    const lv = planLevels(x.chart.lines);
    expect(lv.find((l) => l.key === 'plan:x')).toMatchObject({ price: im.x, tone: 'stop' });
    expect(lv.find((l) => l.key === 'plan:stop')).toMatchObject({ price: im.hard_stop, tone: 'stop' });
    const bars = [{ date: '2000-01-03', time: null }] as never[];
    const boxes = planBoxes(x, bars);
    const band = boxes.find((b) => b.key === 'plan:ladder_band');
    const cushion = boxes.find((b) => b.key === 'plan:cushion');
    expect(band).toMatchObject({ lo: Number(im.x), hi: Number(x.wait?.trigger), tone: 'wait' });
    expect(cushion).toMatchObject({ lo: Number(im.hard_stop), hi: Number(im.x), tone: 'stop' });
  });

  it('새 코드는 사전에 있다(청산 갈래·약화·반대 근거·계획 모델)', () => {
    for (const c of ['EXIT_BY_AVG_STOP_LOSS', 'EXIT_BY_AVG_TAKE_PROFIT', 'SCENARIO_WEAKENED', 'invalidation_line_close_break', 'hard_stop_intraday_touch', 'READY', 'NOT_READY', 'RECORDED', 'NOT_RECORDED'])
      expect(term('planInvalidation', c)?.known, c).toBe(true);
    for (const c of ['EXIT_BY_AVG_STOP_LOSS', 'EXIT_BY_AVG_TAKE_PROFIT']) expect(term('exitClass', c)?.known, c).toBe(true);
    for (const p of [x, us]) {
      for (const a of [...p.against, ...p.observations]) expect(term('planAgainst', a.code)?.known, a.code).toBe(true);
      expect(term('planModel', p.package?.plan_model)?.known).toBe(true);
      for (const inv of p.invalidation) expect(term('invalidationCode', inv.spec)?.known, inv.spec).toBe(true);
    }
    for (const line of [...x.summary, ...us.summary]) expect(line.text).not.toMatch(RAW_CODE);
  });

  it('계약을 벗어난 값은 거부(X 청산 갈래 이름 없음)', () => {
    const bad = structuredClone(krX) as { data: { invalidation_model: { exits: { code?: string }[] } } };
    delete bad.data.invalidation_model.exits[0].code;
    expect(() => parse(bad as Golden)).toThrow(ContractError);
  });
});

describe('정합 6 — 계획의 계좌(basis.account)', () => {
  it('서버 문장 그대로 옮기고, 옛 서버(필드 없음)는 null — 화면이 문장을 만들지 않는다', () => {
    const wire = structuredClone(kr) as unknown as { data: { basis: Record<string, unknown> } };
    wire.data.basis.account = { code: 'REFERENCE_ACCOUNT', runner_candidates: 0, text: '러너 후보 아님 — 참조 계좌 계획', blank_reason: null };
    expect(parse(wire as unknown as Golden).basis?.account).toEqual({ code: 'REFERENCE_ACCOUNT', runner_candidates: 0, text: '러너 후보 아님 — 참조 계좌 계획', blank_reason: null });
    delete wire.data.basis.account;
    expect(parse(wire as unknown as Golden).basis?.account).toBeNull();
  });
});

describe('종목 패턴 시나리오 — 맞는 쌍이 없을 때(02 SB-69) · 레벨 입력(SB-55)', () => {
  // 골든 하나를 바탕으로 desk_pattern 만 서버 모양대로 바꿔 넣는다(값은 desk_pattern.rs 시험의 모양).
  const withPattern = (dp: unknown): SymbolPlanData => {
    const g = structuredClone(none) as { data: Record<string, unknown> };
    g.data.desk_pattern = dp;
    return parse(g as Golden);
  };
  const base = {
    source: 'DESK_PATTERN', rule: 'desk-pattern.2026-10-13.4', status: 'NONE', as_of: '2026-10-12', scenarios: [],
    causes: [{ code: 'NO_SETUP_MATCH', number: 30, text: '판정 봉(2026-10-12)에 맞는 셋업 쌍 없음 — 30개 쌍 판정' }],
    last_price_skipped: [],
  };
  it('가장 가까운 셋업과 걸린 가드, 구조가 서지 않은 셋업의 원인 코드는 용어집에 모두 있다', () => {
    const p = withPattern({
      ...base,
      levels: { input: 'RUNNER_CONFLUENCE', bands: 3, unreadable: [] },
      nearest_setup: { code: 'NEAREST_MISS', setup: 'A2_BOX_BREAKOUT', timing: 'T2', missed: 'BEYOND_CHASE_CAP', text: '돌파선을 추격 상한 넘게 지나감 — 진입선이 이미 뒤에 있음', distance_atr: 1.25, entry: 10500, invalidation: 9800, hard_stop: 9600, close: 10700, misses: 2 },
      absent_setups: [{ setup: 'A1_52W_HIGH', cause: 'NO_52W_HIGH_NEAR', detail: 'close 9000 vs 52w high 12000' }],
    }).desk_pattern!;
    expect(p.levels_input).toBe('RUNNER_CONFLUENCE');
    expect(p.levels_bands).toBe(3);
    expect(p.nearest_setup).toMatchObject({ code: 'NEAREST_MISS', setup: 'A2_BOX_BREAKOUT', distance_atr: 1.25, misses: 2 });
    expect(p.absent_setups[0]).toEqual({ setup: 'A1_52W_HIGH', cause: 'NO_52W_HIGH_NEAR', detail: 'close 9000 vs 52w high 12000' });
    expect(term('setupAbsentCause', 'NO_52W_HIGH_NEAR')?.known).toBe(true);
    expect(term('deskPatternCause', 'BEYOND_CHASE_CAP')?.known).toBe(true);
  });
  it('구조가 하나도 서지 않으면 문장만, 레벨이 없으면 원인 코드(꼬리 포함), 옛 서버는 빈 목록', () => {
    const p = withPattern({ ...base, levels: { input: 'ABSENT', cause: 'LEVEL_FACT_NOT_HEALTHY:STALE' }, nearest_setup: { code: 'NO_STRUCTURE', text: '판정 봉까지 어느 쌍의 구조(베이스·박스·피벗·존)도 서지 않음' } }).desk_pattern!;
    expect(p.nearest_setup).toMatchObject({ code: 'NO_STRUCTURE', setup: null, distance_atr: null });
    expect(p.levels_cause).toBe('LEVEL_FACT_NOT_HEALTHY:STALE');
    expect(term('deskPatternCause', 'LEVEL_FACT_NOT_HEALTHY')?.known).toBe(true);
    const old = withPattern(base).desk_pattern!;
    expect(old.absent_setups).toEqual([]);
    expect(old.nearest_setup).toBeNull();
  });
});
