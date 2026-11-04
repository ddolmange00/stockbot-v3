/** `ui.portfolio_risk.v1` 가드(DESK-1018 C3) — 견본 두 시장, 사유 문장, 정사각 아닌 상관 격자 거부, 주소. */
import { describe, expect, it } from 'vitest';
import { ContractError } from './contracts';
import type { PortfolioRiskData } from './portfolioRisk';
import { parseRuntimeDetail, runtimePath } from './runtime';
import { fixtureRuntime } from '../fixtures/index';

type Loose = { data: Record<string, unknown> } & Record<string, unknown>;

function raw(market: 'KR' | 'US'): Loose {
  return structuredClone(fixtureRuntime('a', { kind: 'portfolioRisk', market })) as Loose;
}
function data(r: unknown): PortfolioRiskData {
  return parseRuntimeDetail('portfolioRisk', r).data as PortfolioRiskData;
}

describe('ui.portfolio_risk.v1', () => {
  it('O-26 직전 세션 강약 — 서버 원본(사유 객체 포함)을 가드가 읽고, 없으면 null', () => {
    const r = raw('KR');
    const rows = r.data.holdings as Record<string, unknown>[];
    rows[0].prev_session = {
      session: '2026-11-03',
      today_pct: -1.68,
      at: '2026-11-03T06:19:00.000000Z',
      index_today_pct: -0.55,
      vs_index_pp: -1.13,
      sector_today_pct: null,
      sector_today_pct_blank_reason: { code: 'STALE', text: '섹터 의 마지막 스윕 값이 2026-11-02 의 것 — 2026-11-03 의 값이 아님', as_of: '2026-11-02T06:19:00.000000Z' },
      vs_sector_pp: null,
      vs_sector_pp_blank_reason: { code: 'STALE', text: '섹터 의 마지막 스윕 값이 2026-11-02 의 것 — 2026-11-03 의 값이 아님', as_of: '2026-11-02T06:19:00.000000Z' },
      basis: '직전 세션 강약 = 스윕',
    };
    const held = data(r).holdings.filter((h) => h.held);
    const first = held[0];
    if (!first.held) throw new Error('held');
    expect(first.prev_session).toMatchObject({ session: '2026-11-03', today_pct: -1.68, vs_index_pp: -1.13, vs_sector_pp: null });
    expect(first.prev_session?.vs_sector_pp_blank_reason).toContain('2026-11-02 의 것');
    const second = held[1];
    expect(second.held && second.prev_session).toBeNull();
  });

  it('베타 조정 노출은 부호 그대로 — 음의 베타 보유가 크면 음수(서버 i64), 받아서 그린다', () => {
    const r = raw('KR');
    (r.data.summary as Record<string, unknown>).beta_adjusted_exposure_bp_of_nav = -1250;
    expect(data(r).summary.beta_adjusted_exposure_bp_of_nav).toBe(-1250);
  });

  it('국장 견본 — 보유 · 오늘 다 판 종목 · 빠진 종목, 오늘 손익은 체결 단위 값 그대로', () => {
    const d = data(raw('KR'));
    expect(d.account_id).toBe('KR-PAPER-1');
    expect(d.summary.portfolio_beta).toBe(1.145);
    expect(d.summary.day_gross).toBe(49500);
    expect(d.sectors.map((s) => s.weight_bp)).toEqual([8283, 1717]);
    const held = d.holdings.filter((h) => h.held);
    expect(held.map((h) => h.symbol)).toEqual(['005930', '000660', '035420']);
    // 비중 합 = 10,000 bp(서버 반올림 그대로).
    expect(held.reduce((s, h) => s + (h.held ? (h.weight_bp ?? 0) : 0), 0)).toBe(10000);
    const sold = d.holdings.find((h) => !h.held)!;
    expect(sold.day).toMatchObject({ realized: 13000, unrealized: 0, sold: 10, base_close: 97000 });
    const hynix = held[1];
    expect(hynix.held && hynix.day).toMatchObject({ prev_qty: 3, bought: 2, unrealized: 19500, session: '2026-10-16', base_session: '2026-10-15' });
    expect(d.excluded).toHaveLength(1);
    expect(d.correlation.matrix[0][1]).toBe(0.74);
  });

  it('국장 강약 — 오늘 % · 지수 대비 · 섹터 대비는 서버 값 그대로, 낡은 섹터 스윕은 사유 문장', () => {
    const d = data(raw('KR'));
    expect(d.strength.sweep_status).toBe('LIVE');
    expect(d.strength.benchmark_today_pct).toBe(0.85);
    expect(d.strength.benchmark_source).toEqual({ kind: 'KIS_INDEX', id: '0001', name: 'KOSPI composite index' });
    const [samsung, , naver] = d.holdings.filter((h) => h.held);
    if (!samsung.held || !naver.held) throw new Error('견본 보유');
    expect(samsung).toMatchObject({ mark_price: 72400, base_close: 71500, today_pct: 1.26, vs_index_pp: 0.41, sector_today_pct: 1.1, vs_sector_pp: 0.16 });
    expect(samsung.sector_source).toEqual({ kind: 'KIS_INDEX', id: '0013', name: '전기전자' });
    // 기여 = 그 종목의 오늘 손익 gross(두 번째 손익 정의 없음).
    expect(samsung.day?.gross).toBe(27000);
    expect(naver.vs_sector_pp).toBeNull();
    expect(naver.vs_sector_pp_blank_reason).toContain('412초 전');
    expect(naver.sector_today_pct_blank_reason).toContain('5주기');
    expect(d.rules.strength).toContain('섹터 노출과 같은 분류');
  });

  it('강약 원천 종류가 목록 밖이면 계약 불일치', () => {
    const r = raw('KR');
    ((r.data.holdings as Record<string, unknown>[])[0].sector_source as Record<string, unknown>).kind = 'GUESS';
    expect(() => data(r)).toThrow(ContractError);
  });

  it('미장 견본 — 계좌 없음: 값은 null, 사유 객체는 문장으로(0 으로 바꾸지 않음)', () => {
    const d = data(raw('US'));
    expect(d.account_id).toBeNull();
    expect(d.account_blank_reason).toContain('계좌 없음');
    expect(d.summary.portfolio_beta).toBeNull();
    expect(d.summary.portfolio_beta_blank_reason).toContain('베타를 낸 보유가 없음');
    expect(d.summary.day_gross).toBeNull();
    expect(d.summary.day_gross_blank_reason).toContain('오늘 체결도 없음');
    expect(d.correlation.codes).toEqual([]);
    expect(d.strength.sweep_status).toBe('CLOSED');
    expect(d.strength.benchmark_today_pct).toBeNull();
    expect(d.strength.benchmark_today_pct_blank_reason).toContain('SPY 의 종목 행이 없음');
    expect(d.strength.benchmark_source).toEqual({ kind: 'ETF', id: 'SPY', name: 'SPDR S&P 500 ETF Trust' });
  });

  it('상관 격자가 정사각이 아니면 계약 불일치', () => {
    const r = raw('KR');
    const corr = r.data.correlation as { matrix: unknown[][] };
    corr.matrix[2] = [0.38, 0.29];
    expect(() => data(r)).toThrow(ContractError);
  });

  it('held 가 참 · 거짓이 아니면 계약 불일치', () => {
    const r = raw('KR');
    (r.data.holdings as Record<string, unknown>[])[0].held = null;
    expect(() => data(r)).toThrow(ContractError);
  });

  it('주소', () => {
    expect(runtimePath({ kind: 'portfolioRisk', market: 'US' })).toBe('/api/v1/runtime/portfolio-risk?market=US');
  });
});
