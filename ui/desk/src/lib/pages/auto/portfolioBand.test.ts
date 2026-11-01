/**
 * 포트폴리오 맨 위 띠(DESK-1101 §5-5 시안 B) — 한 답의 서버 값만 글자로: 현금은 하나(증권사 주문가능현금), 오늘 실현은 수익 화면과 같은
 * `pnl.realized_today`, 위험 예산의 경고선은 표시용 눈금, 빈 값은 0 이 아니라 사유 머리말.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../../fixtures/index';
import { parseRuntimeDetail, type RuntimePortfolioData } from '../../data/runtime';
import { allocParts, bandCells, riskBar } from './portfolioBand';

type Loose = Record<string, any>; // eslint-disable-line @typescript-eslint/no-explicit-any
const NOW = Date.parse('2026-11-01T03:30:00Z');

/** 생산자 골든(국장 — venue 미선언이라 증권사 값은 빈칸 + 사유)을 고쳐 쓴다. */
function portfolio(edit: (raw: Loose) => void = () => {}): RuntimePortfolioData {
  const raw = structuredClone(fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })) as Loose;
  edit(raw.data);
  return parseRuntimeDetail('portfolio', raw).data as RuntimePortfolioData;
}

const fig = (amount: string | null, over: Loose = {}): Loose => ({ amount, as_of: '2026-11-01T03:27:28Z', blank_reason: null, ...over });

/** 11-01 저장본의 국장 모의 계좌 수(총평가 98,228,632 · 주문가능 18,487,798 · 평가손익 +848,010 · 오늘 실현 −2,039 · 손절 시 위험 6.39%). */
function live(raw: Loose) {
  Object.assign(raw.pnl.total_eval, fig('98228632', { provisional: false }));
  Object.assign(raw.pnl.unrealized, fig('848010', { pct: '1.08', rows: 13 }));
  Object.assign(raw.pnl.realized_today, fig('-2039', { sells: 1, session: '2026-10-30' }));
  raw.capital.check = { orderable_cash: '18487798', plan_cash_vs_orderable: '0' };
  Object.assign(raw.capital.addbuy_reserved, fig('0', { source: 'RUNNER_PLAN_RESERVE' }));
  Object.assign(raw.risk_budget, { at_stop_risk: '5861820', at_stop_risk_bp: 639, committed_risk_bp: 708, used_bp: 1175 });
}

describe('포트폴리오 맨 위 띠', () => {
  it('총평가 · 현금(주문가능 하나) · 평가손익 · 오늘 실현 · 위험 예산 — 서버 값 그대로, 손익은 부호 · 등락 색', () => {
    const cells = bandCells(portfolio(live), NOW);
    expect(cells.map((c) => [c.key, c.label, c.value, c.unit, c.tone])).toEqual([
      ['total', '총평가금액', '98,228,632', '원', null],
      ['cash', '현금', '18,487,798', '원', null],
      ['unrealized', '평가손익', '+848,010', '원', 'up'],
      ['realized', '오늘 실현', '−2,039', '원', 'down'],
      ['risk', '손절 시 위험', '6.39', '%', null],
    ]);
    const by = (k: string) => cells.find((c) => c.key === k)!;
    expect(by('total').sub).toBe('증권사 12:27 조회');
    expect(by('cash').sub).toBe('주문 가능');
    expect(by('unrealized').sub).toBe('+1.08% · 13종목');
    expect(by('realized').sub).toBe('10.30 세션 · 매도 1건');
    expect(by('risk').sub).toBe('손절 시 −5,861,820원');
    expect(by('risk').tip).toContain('동결 1R 합 11.75%');
    // 현금은 한 칸 — 예수금 · 신규 진입 가능은 띠에 없다.
    expect(cells.filter((c) => /현금|예수금|신규 진입/.test(c.label))).toHaveLength(1);
  });

  it('러너 판단 현금이 주문가능현금과 다르거나 추매 예약 · 걸린 매수가 있으면 현금 아래 줄에', () => {
    const cash = bandCells(
      portfolio((raw) => {
        live(raw);
        raw.capital.check.plan_cash_vs_orderable = '-120000';
        Object.assign(raw.capital.addbuy_reserved, fig('2500000', { source: 'RUNNER_PLAN_RESERVE' }));
        Object.assign(raw.capital.working_buys, fig('900000', { count: 2, source: 'RUNNER_HARD_RESERVED' }));
      }),
      NOW,
    ).find((c) => c.key === 'cash')!;
    expect(cash.sub).toBe('러너 판단 현금과 −120,000 · 추매 예약 2,500,000 · 걸린 매수 2건');
  });

  it('값이 없으면 숫자 0 이 아니라 사유 머리말 — 골든(venue 미선언) 그대로', () => {
    const cells = bandCells(portfolio(), NOW);
    const by = (k: string) => cells.find((c) => c.key === k)!;
    expect(by('total')).toMatchObject({ value: null, why: '모의 venue 미선언' });
    expect(by('cash')).toMatchObject({ value: null, why: '증권사 주문가능현금 없음' });
    expect(by('unrealized')).toMatchObject({ value: null, why: '모의 venue 미선언' });
    // 오늘 실현은 원장 값이라 venue 가 없어도 있다(골든 2,890 · 매도 1).
    expect(by('realized')).toMatchObject({ value: '+2,890', tone: 'up' });
    expect(cells.every((c) => c.value !== null || (c.why ?? '') !== '')).toBe(true);
    // 묶음 자체가 없는 옛 서버 · 계좌 없음 = 그 사유.
    const none = bandCells(portfolio((raw) => { raw.pnl = null; raw.pnl_blank_reason = '이 시장의 계좌를 정하지 못함'; }), NOW);
    expect(none.find((c) => c.key === 'total')).toMatchObject({ value: null, why: '이 시장의 계좌를 정하지 못함' });
  });

  it('위험 막대 — 채움 = 손절 시 위험, 눈금 = 표시용 경고선(넘어도 판정 아님), 끝 = 둘 중 큰 값 × 1.25', () => {
    const d = portfolio(live);
    const bar = riskBar(d.risk_budget)!;
    expect(bar.warnText).toBe('경고선 6.00%');
    expect(bar.fill).toBeCloseTo((639 / (639 * 1.25)) * 100);
    expect(bar.warn).toBeCloseTo((600 / (639 * 1.25)) * 100);
    expect(riskBar(null)).toBeNull();
  });

  it('배분 도넛 = 서버 원가 구성의 share_bp(0 인 조각은 범례에서 뺌), 이름은 용어집', () => {
    const parts = allocParts(portfolio().allocation);
    expect(parts).toEqual([
      { key: 'CASH', label: '장부 현금', share_bp: 9979, text: '99.8%' },
      { key: 'DEPLOYED', label: '투입 원가', share_bp: 19, text: '0.2%' },
    ]);
    expect(allocParts(null)).toEqual([]);
  });
});
