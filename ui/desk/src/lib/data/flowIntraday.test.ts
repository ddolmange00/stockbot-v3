/**
 * `ui.instrument_flow_intraday.v1` 가드(DESK-1018 C6) — 손 견본(`fixtures/flowIntraday.ts`)을 봉투에 싸 가드에 통과시키고, 미장 패리티
 * (투자자 유형 = 시장 미지원 · FINRA = 원천 정지) · 프로그램 금액(원 — 옛 서버면 원문만) · 음수 순매수가 서버 값 그대로 오는지 본다.
 */
import { describe, expect, it } from 'vitest';
import { fixtureInstrument } from '../fixtures/index';
import { term } from '../glossary';
import { ContractError } from './guard';
import { FLOW_STATUSES, heatScale, parseFlowIntraday, sharesText } from './flowIntraday';

type Loose = Record<string, any>;
const raw = (market: 'KR' | 'US'): Loose =>
  structuredClone(fixtureInstrument('a', { kind: 'flowIntraday', market, symbol: market === 'KR' ? '005930' : 'NVDA' })) as Loose;

describe('ui.instrument_flow_intraday.v1 가드', () => {
  it('국장 = 외국계 · 프로그램 · 추정 가집계 · 체결강도 · 대량체결 · 10단 변화', () => {
    const d = parseFlowIntraday(raw('KR')).data;
    expect(d.market).toBe('KR');
    expect(d.investor.status).toBe('LIVE');
    expect(d.investor.foreign_member.at(-1)?.net_qty).toBe(123000);
    expect(d.investor.program.at(-1)?.net_qty).toBe(-41000);
    expect(d.strength.minutes[0][1]).not.toBeNull();
    expect(d.large_prints.counts).toEqual({ buy: 7, sell: 3, none: 0, net: 4 });
    expect(d.depth.heatmap[0].bid).toHaveLength(10);
  });

  it('프로그램 금액 = 원(서버가 저장 행으로 잰 단위 + 근거) · 원문도 그대로', () => {
    const d = parseFlowIntraday(raw('KR')).data;
    expect(d.investor.amount_unit).toBe('KRW');
    expect(d.investor.amount_unit_basis).toMatch(/저장 행/);
    const last = d.investor.program.at(-1);
    expect(last?.net_amount_krw).toBe(-2_507_150_000);
    expect(last?.buy_amount_krw).toBe(5_503_500_000);
    expect(last?.net_amount_raw).toBe('-2507150000');
    expect(d.summary.program_net_amount_krw).toBe(-2_507_150_000);
    expect(d.gaps.map((g) => g.code)).not.toContain('DESK_FLOW_UNIT_UNVERIFIED');
  });

  it('옛 서버(단위 null · 정수 칸 없음) — 금액 정수는 null, 원문만', () => {
    const r = raw('KR');
    const inv = r.data.investor;
    inv.amount_unit = null;
    delete inv.amount_unit_basis;
    inv.amount_unit_blank_reason = 'KIS 예제가 프로그램 금액 단위를 적지 않음';
    for (const l of inv.program) {
      delete l.net_amount_krw;
      delete l.buy_amount_krw;
      delete l.sell_amount_krw;
    }
    delete r.data.summary.program_net_amount_krw;
    const d = parseFlowIntraday(r).data;
    expect(d.investor.amount_unit).toBeNull();
    expect(d.investor.program.at(-1)?.net_amount_krw).toBeNull();
    expect(d.investor.program.at(-1)?.net_amount_raw).toBe('-2507150000');
    expect(d.summary.program_net_amount_krw).toBeNull();
  });

  it('추정 가집계 차수는 KIS 입력 구분 코드 그대로(시각 아님)', () => {
    const d = parseFlowIntraday(raw('KR')).data;
    expect(d.investor.estimate.map((e) => e.slot)).toEqual(['1', '2']);
    expect(d.investor.estimate[0].institution_net_qty).toBeNull();
  });

  it('미장 = 투자자 유형 미지원 · FINRA 원천 정지 · 1호가라 10단 없음 · 체결강도 칸 없음(사유)', () => {
    const d = parseFlowIntraday(raw('US')).data;
    expect(d.investor.status).toBe('NOT_IN_MARKET');
    expect(d.short_volume.status).toBe('SOURCE_STOPPED');
    expect(d.short_volume.blank_reason).toMatch(/원천 정지/);
    expect(d.depth.status).toBe('NO_LADDER');
    expect(d.summary.cttr_last).toBeNull();
    expect(d.summary.reasons.cttr_last).toMatch(/체결강도를 싣지 않음/);
    expect(d.strength.direction_unverified).toBe(true);
  });

  it('모르는 상태는 계약 위반', () => {
    const r = raw('KR');
    r.data.depth.status = 'MAYBE';
    expect(() => parseFlowIntraday(r)).toThrow(ContractError);
  });

  it('용어집: 상태 · 주도 방향 · 방향 근거 · 규칙 말이 있다', () => {
    for (const s of FLOW_STATUSES) expect(term('flowStatus', s)?.known, s).toBe(true);
    for (const s of ['BUY', 'SELL', 'NONE']) expect(term('flowSide', s)?.known).toBe(true);
    for (const s of ['CCLD_DVSN', 'BIVL_ASVL_DELTA']) expect(term('flowSideSource', s)?.known).toBe(true);
    for (const s of ['FLOOR', 'RELATIVE']) expect(term('flowPrintRule', s)?.known).toBe(true);
  });

  it('표기 보조 — 만주 · 부호, 열지도 농도 기준은 창의 최대 절대 증감', () => {
    expect(sharesText(123000)).toBe('+12.3만주');
    expect(sharesText(-4100)).toBe('−4,100주');
    expect(sharesText(null)).toBe('—');
    expect(heatScale([{ time: '11:00', best_bid: null, best_ask: null, bid: [5, -9, null], ask: [3] }])).toBe(9);
  });
});
