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
import { goldenEnvelope } from '../fixtures/index';
import { ContractError } from './guard';
import { parseSymbolPlan, SYMBOL_PLAN_SCHEMA, type SymbolPlanData } from './symbolPlan';
import { estimateText, ladderColumns, mergeLevels, planBoxes, planLevels, rowPrice } from '../pages/analysis/planView';

const RAW_CODE = /[A-Z]{2,}_[A-Z0-9_]+/;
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

  it('1.0.0 활성 = 지금 1트랜치 + 사다리 판본 활성 시 칸, 1.1.0 활성 = 스타터·본진입·2·3차', () => {
    const one = ladderColumns(plans.kr);
    expect(one.map((c) => c.rows.map((r) => r.leg))).toEqual([['MAIN'], ['STARTER', 'MAIN']]);
    expect(one[1].title).toContain('1.1.0');
    expect(one[1].note).not.toBeNull();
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
    expect(plans.gaps.against.map((a) => a.code)).toContain('GRADE_UNKNOWN');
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
