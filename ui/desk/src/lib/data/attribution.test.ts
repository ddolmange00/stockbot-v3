/**
 * §18.1 복기 귀인 — Rust 생산자 골든(`surface_review_attribution.rs`: world 쓰기 경로로 만든 합성 원장)이 가드를 통과하고,
 * 화면이 쓰는 코드는 전부 사전에 있어 원 코드가 그대로 보이지 않는지(대표님 "원시값·영문 코드 노출 금지").
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../fixtures';
import { term } from '../glossary';
import { captureBins, tradesOf, type AttributionData } from './attribution';
import { parseRuntimeDetail, runtimePath } from './runtime';

function attribution(market: 'KR' | 'US' | 'ALL'): AttributionData {
  const env = parseRuntimeDetail('attribution', structuredClone(fixtureRuntime('a', { kind: 'attribution', market, period: 'ALL' })));
  if (env.schema !== 'ui.runtime_review_attribution.v1') throw new Error(env.schema);
  return env.data;
}

describe('ui.runtime_review_attribution.v1 가드', () => {
  it('세 범위 골든이 통과하고 결함 행이 없다', () => {
    for (const m of ['KR', 'US', 'ALL'] as const) {
      const a = attribution(m);
      expect(a.market).toBe(m);
      expect(a.defects).toEqual([]);
      expect(a.totals.some((g) => g.key === `${m}||`)).toBe(true);
    }
    expect(attribution('ALL').combined).not.toBeNull();
    expect(attribution('KR').combined).toBeNull();
  });

  it('국장 합성 원장 — 청산 4 · 전략 청산 3 · 판정은 전부 표본 게이트 미달(서버 문장 그대로)', () => {
    const a = attribution('KR');
    const total = a.totals.find((g) => g.key === 'KR||')!;
    expect(total.performance.closed).toBe(4);
    expect(total.performance.eligible).toBe(3);
    expect(total.verdicts.every((v) => v.status === 'INSUFFICIENT_SAMPLE' && v.value_bp === null)).toBe(true);
    expect(total.verdicts[0].text).toBe('기대값 음수 — 표본 부족 3/30');
    const classes = a.trades.map((t) => t.exit_class).sort();
    expect(classes).toEqual(['BREAKEVEN_STOP', 'HUMAN', 'INITIAL_STOP', 'TIME_STOP']);
  });

  it('주소 — 시장·기간 순서 고정, 기간 전체가 아닌 FIXTURE 는 골든 없음', () => {
    expect(runtimePath({ kind: 'attribution', market: 'ALL', period: 'WEEK' })).toBe('/api/v1/runtime/review/attribution?market=ALL&period=WEEK');
    expect(fixtureRuntime('a', { kind: 'attribution', market: 'KR', period: 'TODAY' })).toBeNull();
  });
});

describe('화면 말 — 원 코드가 보이지 않는다', () => {
  it('청산 분류 · 판정 · 판정 상태 · 탈락 사유 · 경로 코드가 사전에 있다', () => {
    const a = attribution('ALL');
    const groups = [...a.groups, ...(a.combined ?? []), ...a.totals];
    for (const g of groups) {
      for (const v of g.verdicts) {
        expect(term('verdict', v.code)?.known, v.code).toBe(true);
        expect(term('verdictStatus', v.status)?.known, v.status).toBe(true);
      }
      for (const d of g.funnel.drops) {
        expect(term('reviewStage', d.stage)?.known).toBe(true);
        expect(term('funnelDrop', d.reason)?.known, d.reason).toBe(true);
      }
      for (const e of g.management.exits) expect(term('exitClass', e.class)?.known, e.class).toBe(true);
      if (g.strategy_id) expect(term('strategy', g.strategy_id)?.known, g.strategy_id).toBe(true);
      if (g.path.kind === 'DETECTOR') expect(term('detector', g.path.code)?.known, g.path.code).toBe(true);
    }
    for (const t of a.trades) expect(term('exitClass', t.exit_class)?.known).toBe(true);
  });
});

describe('묶음별 거래 · 청산 효율 칸', () => {
  it('묶음의 거래는 같은 시장·전략·경로만 — 합계 행은 그 시장 전부, 통합 합계는 전부', () => {
    const a = attribution('ALL');
    const g = a.groups.find((x) => x.performance.closed > 0)!;
    const mine = tradesOf(a.trades, g);
    expect(mine.length).toBe(g.performance.closed);
    expect(mine.every((t) => t.market === g.market && t.strategy_id === g.strategy_id && t.path.code === g.path.code)).toBe(true);
    const all = a.totals.find((x) => x.key === 'ALL||')!;
    expect(tradesOf(a.trades, all).length).toBe(a.trades.length);
  });

  it('칸 세기는 서버 bp 를 경계로만 나눈다(0 미만 · 0–25 … · 100 이상)', () => {
    const a = attribution('KR');
    const bins = captureBins(a.trades);
    expect(bins.map((b) => b.id)).toEqual(['neg', 'q1', 'q2', 'q3', 'q4', 'over']);
    const counted = bins.reduce((n, b) => n + b.count, 0);
    expect(counted).toBe(a.trades.filter((t) => t.path_metrics.capture_bp !== null).length);
  });
});
