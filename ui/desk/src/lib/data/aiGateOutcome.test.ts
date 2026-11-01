/** `ui.ai_measure.v1` · `ui.ai_spend.v1` 가드(DESK-1101 §4-9 · §4-12) — 견본, 사유 문장, 묶음 순서 · 기간 일치, 주소. */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures/index';
import type { AiMeasureData, AiSpendData } from './aiGateOutcome';
import { ContractError } from './contracts';
import { parseRuntimeDetail, runtimePath } from './runtime';

type Loose = { data: Record<string, unknown> & { horizons: Record<string, unknown>[] | null } } & Record<string, unknown>;

const measureRaw = (market: 'KR' | 'US' = 'KR') => structuredClone(fixtureRuntime('a', { kind: 'aiMeasure', market })) as Loose;
const measure = (r: unknown) => parseRuntimeDetail('aiMeasure', r).data as AiMeasureData;
const spendRaw = () => structuredClone(fixtureRuntime('a', { kind: 'aiSpend' })) as Loose;
const spend = (r: unknown) => parseRuntimeDetail('aiSpend', r).data as AiSpendData;

describe('ui.ai_measure.v1', () => {
  it('견본 — 기간마다 최종 후보 · 관심 · 제외, 수 · 평균 · 표본 상태는 서버 값 그대로, 사유 객체는 문장으로', () => {
    const d = measure(measureRaw());
    expect(d.status).toBe('READY');
    expect(d.returns_basis).toBe('GROSS_BEFORE_COSTS');
    expect(d.horizons_measured).toEqual([3, 5, 10]);
    expect(d.head?.benchmark).toBe('KOSPI');
    expect(d.head?.not_reviewed).toEqual({ AI_TIMEOUT: 3, AI_BUDGET_EXHAUSTED: 1 });
    const h3 = d.horizons?.[0];
    expect(h3?.groups.map((g) => g.group)).toEqual(['FINAL', 'WATCH', 'REJECT']);
    expect(h3?.groups[0]).toMatchObject({ n: 41, sessions: 8, sample: 'OK', excess_mean: 1.84 });
    expect(h3?.final_minus_rest).toBe(2.04);
    expect(h3?.counterfactual).toMatchObject({ n: 17, sample: 'SMALL' });
    // 10세션: 아직 대기 — 0 이 아니라 null + 사유.
    const h10 = d.horizons?.[2];
    expect(h10?.groups[0].n).toBe(0);
    expect(h10?.groups[0].excess_mean).toBeNull();
    expect(h10?.groups[0].why.excess_mean).toBe('10세션 창이 아직 끝나지 않음 — 기다리는 관측 41건');
    expect(h10?.groups[0].scenario.why.stop_rate).toContain('기다리는 관측');
    expect(h10?.final_minus_rest_blank_reason).toContain('양쪽에');
    expect(d.head?.why.store_detail).toBe('저장소를 정상으로 읽음');
  });

  it('측정 작업이 돈 적 없는 시장 — 기간 · 머리 없음 · 사유', () => {
    const d = measure(measureRaw('US'));
    expect(d.status).toBe('NOT_RUN');
    expect(d.horizons).toBeNull();
    expect(d.head).toBeNull();
    expect(d.blank_reason).toContain('ai-measure');
    expect(d.horizons_blank_reason).toContain('아직 돌지 않음');
  });

  it('묶음 순서 · 기간이 어긋나거나 READY 인데 기간이 없으면 계약 불일치', () => {
    const a = measureRaw();
    const groups = (a.data.horizons?.[0].groups as unknown[]) ?? [];
    groups.reverse();
    expect(() => measure(a)).toThrow(ContractError);
    const b = measureRaw();
    b.data.horizons_measured = [3, 5, 20];
    expect(() => measure(b)).toThrow(ContractError);
    const c = measureRaw();
    c.data.horizons = null;
    c.data.horizons_blank_reason = { code: 'NOT_READY', text: 'x' };
    expect(() => measure(c)).toThrow(ContractError);
    const e = measureRaw();
    (e.data.horizons?.[0].groups as Record<string, unknown>[])[0].sample = 'FEW';
    expect(() => measure(e)).toThrow(ContractError);
  });

  it('주소', () => {
    expect(runtimePath({ kind: 'aiMeasure', market: 'US' })).toBe('/api/v1/ai/measure?market=US');
    expect(runtimePath({ kind: 'aiSpend' })).toBe('/api/v1/ai/spend');
  });
});

describe('ui.ai_spend.v1', () => {
  it('견본 — 오늘 선정 · 이번 달 · 한도 · 시장별 실행', () => {
    const d = spend(spendRaw());
    expect(d).toMatchObject({ selection_today_usd: 4.12, daily_cap_usd: 10, day_status: 'OK', month_usd: 38.7, monthly_cap_usd: 200, month_scope: 'ALL_CALLS' });
    expect(d.runs?.map((r) => r.market)).toEqual(['KR', 'US']);
    expect(d.runs?.[0].last).toMatchObject({ status: 'PARTIAL', session: '2026-11-14', reviewed: 21, missing: 3 });
    expect(d.runs?.[0].running_blank_reason).toBe('KR 지금 도는 AI 선정 없음');
    expect(d.runs?.[1].last).toBeNull();
    expect(d.runs?.[1].running).toMatchObject({ status: 'RUNNING', stalled: false, eligible: null });
    expect(d.runs?.[1].running?.why.eligible).toBe('도는 중이라 실행 요약이 아직 없음');
  });

  it('한도를 못 읽으면 null + 사유, 모르는 한도 상태는 계약 불일치', () => {
    const r = spendRaw();
    Object.assign(r.data, { daily_cap_usd: null, daily_cap_usd_blank_reason: { code: 'UNJUDGEABLE', text: 'AI 선정 설정을 읽지 못함' }, day_status: null });
    const d = spend(r);
    expect(d.daily_cap_usd).toBeNull();
    expect(d.why.daily_cap_usd).toBe('AI 선정 설정을 읽지 못함');
    const bad = spendRaw();
    bad.data.day_status = 'NEAR';
    expect(() => spend(bad)).toThrow(ContractError);
  });
});
