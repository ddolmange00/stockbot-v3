/**
 * 지금 계획 블록 렌더 — Rust 골든을 서버 렌더(`svelte/server`)로 그려, 요약 줄이 맨 위에 서버 문장 그대로 나오고, 코드는 사전 말로
 * 바뀌고(원 코드가 글자로 새지 않음), 사다리 판본 미활성이면 "활성 시" 칸이 함께 나오는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { render } from 'svelte/server';
import kr from '../../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr.json';
import krRunner from '../../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr_runner.json';
import none from '../../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_none.json';
import krX from '../../../../../../rust/stock-host/tests/fixtures/symbol_plan/golden/symbol_plan_kr_x.json';
import { goldenEnvelope } from '../../fixtures/index';
import { parseSymbolPlan, SYMBOL_PLAN_SCHEMA, type SymbolPlanData } from '../../data/symbolPlan';
import PlanBlock from './PlanBlock.svelte';

type Golden = { data: unknown; files: never[] };
const parse = (g: Golden): SymbolPlanData =>
  parseSymbolPlan(goldenEnvelope(SYMBOL_PLAN_SCHEMA, '0123456789abcdef', '2026-09-25T09:00:00Z', g as never)).data;
const html = (plan: SymbolPlanData | null, extra: Record<string, unknown> = {}) =>
  render(PlanBlock, { props: { plan, onretry: () => {}, ...extra } }).body;
const text = (h: string) => h.replace(/<!--[^>]*-->/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');

describe('PlanBlock', () => {
  it('요약 줄 = 서버 문장 그대로, 맨 위(펼쳐 보기보다 앞)', () => {
    const plan = parse(kr as Golden);
    const out = html(plan);
    const body = text(out);
    for (const line of plan.summary) expect(body).toContain(line.text);
    // G1(리드 10-18): 요약 문장에 판본 번호가 없다 — 판본은 사다리 열 제목('지금 판본 x.y.z', 칸 값)에만.
    for (const line of plan.summary) expect(line.text).not.toMatch(/\d+\.\d+\.\d+/);
    expect(out.indexOf(plan.summary[0].text)).toBeLessThan(out.indexOf('계획 펼쳐 보기'));
    expect(body).toContain('조건부 계획');
    expect(body).toContain('같은 규칙 분석용 계산');
  });

  it('사다리 판본 미활성 = 지금 판본 칸 + 사다리 정책 활성 시 칸(정책의 사람 말), 사다리 칸 이름은 사전 말', () => {
    const plan = parse(kr as Golden);
    const body = text(html(plan));
    expect(body).toContain('진입 사다리 · 지금 판본 1.0.0');
    expect(body).toContain(`${plan.ladder?.if_active?.policy_name ?? '사다리 정책'} 활성 시`);
    expect(body).not.toContain('1.1.0');
    expect(body).not.toContain(plan.ladder?.if_active?.tranche_policy ?? 'SWING_STARTER_LADDER_V1');
    expect(body).toContain('본진입');
    expect(body).toContain('스타터');
    expect(body).not.toMatch(/\bLEG2\b|\bSTARTER\b|RUNNER_CANDIDATE|REQUEST_EVALUATION/);
  });

  it('활성 사다리(1.1.0) = 2·3차 가격까지, 반대 근거는 사전 이름표', () => {
    const plan = parse(krRunner as Golden);
    const body = text(html(plan));
    expect(body).toContain('러너 후보 좌표');
    for (const r of plan.ladder?.rows ?? []) if (r.leg === 'LEG2' || r.leg === 'LEG3') expect(body).toContain(r.condition);
    expect(body).toContain('2차');
    expect(body).toContain('3차');
  });

  it('무효화 모델(1.3.0) = X·H 블록, 청산 갈래는 사전 말, 계획 평단 문장은 서버 것', () => {
    const plan = parse(krX as Golden);
    const body = text(html(plan));
    expect(body).toContain('무효화선 X · 하드 손절 H');
    expect(body).toContain(plan.invalidation_model?.text as string);
    expect(body).toContain('평단 아래 손절 청산');
    expect(body).toContain('평단 이상 익절·본절 청산');
    // 러너가 약화를 기록하지 않아(FIX-1025 B1) 약화 칸은 없다.
    expect(body).not.toContain('약화(무효화 아님)');
    expect(body).toContain(plan.ladder?.x_plan?.text as string);
    expect(body).not.toMatch(/EXIT_BY_AVG|SCENARIO_WEAKENED|X_MODEL|invalidation_line_close_break/);
  });

  it('시나리오 없음 = 기다리는 검출 조건 문장, 받는 중 = 진행 줄, 실패 = 사유와 [다시]', () => {
    const plan = parse(none as Golden);
    const body = text(html(plan));
    expect(body).toContain('시나리오 없음');
    expect(body).toContain(plan.summary[1].text);
    expect(text(html(null, { pending: true }))).toContain('지금 계획');
    const failed = text(html(null, { error: { status: 0, code: 'NETWORK', message: '데스크 서버에 연결되지 않음' } }));
    expect(failed).toContain('데스크 서버에 연결되지 않음');
    expect(failed).toContain('다시');
  });
});
