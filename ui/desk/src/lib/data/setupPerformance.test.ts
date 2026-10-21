/** `ui.setup_performance.v1` 가드(DESK-1018 C8) — 선정력 계약 공백, 계좌별 실체결 행, 셋업 쌍 · 검출기 행, 주소, 모르는 기간 거부. */
import { describe, expect, it } from 'vitest';
import { parseRuntimeDetail, runtimePath } from './runtime';
import type { SetupPerformance } from './setupPerformance';
import { fixtureRuntime } from '../fixtures/index';

type Loose = { data: Record<string, unknown> } & Record<string, unknown>;

function raw(market: 'KR' | 'US'): Loose {
  return structuredClone(fixtureRuntime('a', { kind: 'setupPerformance', market, period: 'ALL' })) as Loose;
}
function data(r: unknown): SetupPerformance {
  return parseRuntimeDetail('setupPerformance', r).data as SetupPerformance;
}

describe('ui.setup_performance.v1', () => {
  it('선정력은 계약 공백(null + 서버 사유 문장) — 측정 방법과 연구 출처만 옮긴다', () => {
    const d = data(raw('KR'));
    expect(d.selection_power).toBeNull();
    expect(d.selection_power_blank_reason).toContain('계약 산출물이 없음');
    expect(d.selection_power_method.measure).toBe('S1');
    expect(d.selection_power_method.research.markets).toEqual(['KR']);
    expect(d.gaps.map((g) => g.code)).toContain('SELECTION_POWER_CONTRACT');
  });

  it('실체결 = 계좌마다 셋업 쌍 · 검출기 행, 성과 · 표본은 서버 값 그대로(1R 없는 로트는 R null + 사유)', () => {
    const d = data(raw('KR'));
    const acct = d.fills.accounts[0];
    expect([acct.venue, acct.closed_lots, acct.open_lots]).toEqual(['KIS_PAPER', 4, 1]);
    expect(acct.total).toBeNull();
    expect(acct.total_blank_reason).toContain('합계 묶음');
    const [pair, detector] = acct.rows;
    expect([pair.setup, pair.timing, pair.performance.closed, pair.performance.r?.mean_bp]).toEqual(['C3_SMA50_FIRST_TOUCH', 'T4', 3, 4200]);
    expect(pair.verdicts[0].status).toBe('INSUFFICIENT_SAMPLE');
    expect(pair.sample).toEqual({ eligible: 3, required: 20 });
    expect([detector.setup, detector.path.kind]).toEqual([null, 'DETECTOR']);
    expect(detector.setup_blank_reason).toContain('셋업 쌍이 아닌');
    expect(detector.performance.r).toBeNull();
    expect(detector.performance.r_blank_reason).toContain('1R');
  });

  it('계좌 없는 시장은 빈 목록과 그 까닭, 주소는 시장 · 기간', () => {
    const d = data(raw('US'));
    expect(d.fills.accounts).toEqual([]);
    expect(d.fills.accounts_blank_reason).toContain('배포 없음');
    expect(runtimePath({ kind: 'setupPerformance', market: 'US', period: 'MONTH' })).toBe('/api/v1/runtime/setup-performance?market=US&period=MONTH');
  });

  it('모르는 기간 코드는 계약 위반', () => {
    const r = raw('KR');
    (r.data.period as Record<string, unknown>).code = 'YEAR';
    expect(() => data(r)).toThrow();
  });
});
