/**
 * 보유 · 주문 한 표(정민님 10-22) — 로트 한 줄에 러너 장부 · 종목 강약 · 다음 주문을 잇는다. 체결 전 로트는 손익 칸이 비고(서버가 평가를
 * 실어 보내도) 진입까지 거리를 보인다. 보유는 평가 비중 큰 순, 체결 전은 뒤. 한 종목의 강약은 첫 보유 줄에만.
 */
import { describe, expect, it } from 'vitest';
import { fixtureRuntime } from '../../fixtures/index';
import { parseRuntimeDetail, type HoldingRow, type RuntimePortfolioData } from '../../data/runtime';
import type { PortfolioRiskData } from '../../data/portfolioRisk';
import type { BoardLot, ScenarioBoardData } from '../../data/scenarioBoard';
import type { LotValuation } from '../../data/valuation';
import type { BoardLeg } from '../../data/scenarioBoard';
import { agoText, axisLevels, foldRepeatedWhy, holdingLines, holdingRow, holdingsHead, labelSlots, legWords, recordFacts, riskFacts } from './holdings';

/** 옛 서버 모양의 다리(O-24 칸 없음) + 덮어쓸 칸. */
const leg = (over: Partial<BoardLeg>): BoardLeg => ({
  kind: 'LADDER',
  price: '0',
  qty: '0',
  status: 'PLANNED',
  generation: 0,
  id: null,
  filled: null,
  state: null,
  intent_id: null,
  order_state: null,
  sent_on: null,
  ended_at: null,
  ended_cause: null,
  rearm_at: null,
  why: {},
  ...over,
});

const NOW = Date.parse('2026-10-16T05:12:30.000Z');

const template = (): HoldingRow => {
  const d = parseRuntimeDetail('portfolio', fixtureRuntime('a', { kind: 'portfolio', market: 'KR' })).data as RuntimePortfolioData;
  return structuredClone(d.holdings![0]);
};
const risk = (): PortfolioRiskData => parseRuntimeDetail('portfolioRisk', fixtureRuntime('a', { kind: 'portfolioRisk', market: 'KR' })).data as PortfolioRiskData;

const valued = (net: string, bp: number): LotValuation => ({
  market_value: '2172000',
  unrealized_gross: '27000',
  close_fee: '5000',
  unrealized_net: net,
  unrealized_net_bp_of_cost: bp,
  r_multiple_bp: 5400,
  close_fee_basis: 'HYPOTHETICAL_FULL_CLOSE_AT_MARK',
  mark: { price: '72400', source: 'BOOK_MID', as_of: '2026-10-16T05:12:18.000Z', age_sec: 12, quality: 'HEALTHY', stale: false, status: 'LIVE', published_at: null, blank_reason: null, session: null, venue: null },
  r_blank_reason: null,
  blank_reason: null,
});

function lot(over: Partial<HoldingRow>): HoldingRow {
  return { ...template(), pnl_row: null, pnl_row_blank_reason: '증권사 잔고에 이 종목 행 없음', ...over };
}

/** 계좌 손익 묶음의 이 종목 행(서버 `pnl_row` — 보유수량 × 기준가 − 매입금액). */
const pnlRow = (unrealized: string | null, pct: string | null, value: string | null = '2172000'): NonNullable<HoldingRow['pnl_row']> => ({
  instrument_id: 'KR_005930',
  symbol: '005930',
  qty: '30',
  mark_price: '72400',
  mark_source: 'BROKER_ROW',
  market_value: value,
  purchase: '2150000',
  unrealized,
  unrealized_pct: pct,
  close_fee: '5000',
  blank_reason: unrealized === null ? '기준가 없음 — 수집기 시세 없음' : null,
});

const SAMSUNG = lot({ position_id: 'KR-PAPER-1:lot-5', instrument_id: 'KR_005930', symbol: '005930', name: '삼성전자', qty: '30', held: true, avg_price: '70100', stop: '68000', valuation: valued('22000', 105), pnl_row: pnlRow('22000', '1.05'), pnl_row_blank_reason: null });
const HYNIX = lot({ position_id: 'KR-PAPER-1:lot-7', instrument_id: 'KR_000660', symbol: '000660', name: 'SK하이닉스', qty: '5', held: true, avg_price: '209000', stop: '201500', valuation: valued('-3000', -29), pnl_row: { ...pnlRow('-3000', '-0.29', '1042000'), instrument_id: 'KR_000660', symbol: '000660' }, pnl_row_blank_reason: null });
// 체결 전 로트 — 서버가 평가를 실어 보내도(검수 10-22 TNL · KBR · MPC) 손익 칸은 비운다.
const WAITING = lot({
  position_id: 'KR-PAPER-1:lot-9',
  instrument_id: 'KR_035420',
  symbol: '035420',
  name: 'NAVER',
  qty: '0',
  held: false,
  not_held_reason: '진입 대기 — 진입 주문이 브로커에 걸려 있고 아직 체결 없음(평단 = 진입 지정가)',
  avg_price: '167000',
  stop: '160000',
  valuation: valued('-44251', -79),
});

const boardOf = (lots: Partial<BoardLot>[]): ScenarioBoardData => ({
  market: 'KR',
  rows: lots.map(
    (l) =>
      ({
        kind: 'LOT',
        id: 'x',
        account_id: 'KR-PAPER-1',
        instrument_id: 'KR_000000',
        symbol: null,
        name: null,
        strategy_id: null,
        state: 'OPEN',
        levels: { e: null, x: null, h: null, target: null, h_initial: null, x_scenario: null, why: {} },
        current: null,
        held: true,
        qty: '0',
        unrealized_net: null,
        r_multiple_bp: null,
        zone: null,
        zone_blank_reason: null,
        legs: [],
        entry_distance: null,
        entry_distance_blank_reason: null,
        tp1_guard: null,
        tp1_guard_blank_reason: null,
        tp_lines: null,
        tp_lines_blank_reason: null,
        ...l,
      }) as BoardLot,
  ),
  lot_count: lots.length,
  candidate_count: 0,
  order: '',
  gaps: [],
  row_defects: [],
  blank_reason: null,
});

const NO_WHY = { risk: null, board: null };

describe('보유 · 주문 한 표', () => {
  it('보유는 평가 비중 큰 순(서버 순서와 무관), 체결 전 로트는 뒤 — 머리 = 보유 n · 체결 전 m', () => {
    const lines = holdingLines([WAITING, HYNIX, SAMSUNG], risk(), null, NO_WHY, NOW);
    expect(lines.map((l) => l.code)).toEqual(['005930', '000660', '035420']);
    expect(lines.map((l) => l.weight.text)).toEqual(['55.49%', '27.34%', '']);
    expect(holdingsHead(lines)).toBe('보유 2 · 체결 전 1');
  });

  it('보유 줄 — 평가손익 · 수익률(원가 대비 bp) · 오늘 · 지수 대비 · 섹터 대비 · 베타는 서버 값 그대로, 한국 관례 방향', () => {
    const [s, h] = holdingLines([SAMSUNG, HYNIX], risk(), null, NO_WHY, NOW);
    expect(s.status.text).toBe('보유');
    expect(s.pnl).toMatchObject({ text: '+22,000', dir: 'up' });
    expect(s.pnlPct).toMatchObject({ text: '+1.05%', dir: 'up' });
    expect(h.pnl).toMatchObject({ text: '−3,000', dir: 'down' });
    expect(h.pnlPct).toMatchObject({ text: '−0.29%', dir: 'down' });
    expect(s.today).toMatchObject({ text: '+1.26%', dir: 'up', sub: null });
    expect(s.vsIndex).toMatchObject({ text: '+0.41%p', dir: 'up' });
    expect(s.vsSector.text).toBe('+0.16%p');
    expect(s.beta.text).toBe('1.08');
    expect(s.meta).toBe('전기전자 · 스윙');
    expect(s.entryGap).toBeNull();
    expect(s.mark).toMatchObject({ text: '72,400', stale: false, age: '실시간' });
  });

  it('O-26 — 포트 위험 답의 기준가가 현재가 칸과 다르면 오늘 % 옆에 그 기준가 · 시각, 같으면 그대로', () => {
    // SK하이닉스 줄의 현재가 칸 = 72,400(로트 평가), 포트 위험 답의 기준가 = 214,000 — 다른 때 계산된 값.
    const [s, h] = holdingLines([SAMSUNG, HYNIX], risk(), null, NO_WHY, NOW);
    expect(s.today.text).toBe('+1.26%');
    expect(s.today.sub).toBeNull();
    expect(h.today.text).toMatch(/ · 214,000 기준$/);
    expect(h.today.tip).toContain('현재가 칸(72,400)과 다른 시각의 기준가');
    expect(h.today.sub).toMatch(/^기준가 214,000 · /);
  });

  it('O-26 — 오늘 값이 비고 서버가 직전 세션 값을 실으면 날짜를 붙여 보이고, 오늘 사유는 툴팁에', () => {
    const r = risk();
    const row = r.holdings.find((x) => x.held && x.symbol === '005930');
    if (!row || !row.held) throw new Error('fixture');
    row.today_pct = null;
    row.today_pct_blank_reason = '기준 세션 2026-11-03 의 완료 일봉 종가가 레이크에 아직 없음(지도 시계열의 마지막 종가 2026-11-02)';
    row.vs_index_pp = null;
    row.vs_index_pp_blank_reason = '종목 오늘 % 없음 — 같은 사유';
    row.vs_sector_pp = null;
    row.vs_sector_pp_blank_reason = '종목 오늘 % 없음 — 같은 사유';
    row.prev_session = {
      session: '2026-11-03',
      today_pct: -1.68,
      at: '2026-11-03T06:19:00.000000Z',
      index_today_pct: -0.55,
      vs_index_pp: -1.13,
      vs_index_pp_blank_reason: null,
      sector_today_pct: null,
      vs_sector_pp: null,
      vs_sector_pp_blank_reason: '섹터 의 2026-11-03 값 없음 — 행 없음',
      basis: '직전 세션 강약 = 스윕',
    };
    const [s] = holdingLines([SAMSUNG], r, null, NO_WHY, NOW);
    expect(s.today.text).toBe('11-03 −1.68%');
    expect(s.today.dir).toBe('down');
    expect(s.today.tip).toContain('직전 세션 2026-11-03 값');
    expect(s.today.tip).toContain('오늘 값 없음: 기준 세션 2026-11-03 의 완료 일봉 종가가 레이크에 아직 없음');
    expect(s.vsIndex.text).toBe('11-03 −1.13%p');
    expect(s.vsIndex.tip).toContain('−0.55%');
    // 직전 세션 섹터 값이 없으면 오늘 사유 그대로 빈칸.
    expect(s.vsSector).toMatchObject({ text: '', tip: '종목 오늘 % 없음 — 같은 사유' });
  });

  it('체결 전 로트 — 수량 · 손익 · 강약 칸은 비우고(서버가 평가를 실어 와도), 지정가 · 현재가 · 진입까지(서버 bp) · 손절', () => {
    const board = boardOf([{ id: WAITING.position_id, held: false, entry_distance: { price: '167000', distance_bp: -58, basis: 'LEVEL_MINUS_MARK_BP_OF_MARK' } }]);
    const [, w] = holdingLines([SAMSUNG, WAITING], risk(), board, NO_WHY, NOW);
    expect(w.held).toBe(false);
    expect(w.status).toMatchObject({ text: '진입 대기', tone: 'wait' });
    expect(w.qty.text).toBe('');
    expect(w.price).toMatchObject({ text: '167,000', limit: true });
    expect(w.mark.text).toBe('72,400');
    expect(w.pnl.text).toBe('');
    expect(w.pnlPct.text).toBe('');
    expect(w.today.text).toBe('');
    expect(w.weight.text).toBe('');
    expect(w.entryGap?.text).toBe('-0.58%');
    expect(w.stop.text).toBe('160,000');
  });

  it('진입까지 거리가 없으면 빈칸 + 까닭(보드를 아직 못 받음 · 서버 사유)', () => {
    const [w] = holdingLines([WAITING], null, null, { risk: null, board: '시나리오 보드를 읽지 못함 — 503' }, NOW);
    expect(w.entryGap).toEqual({ text: '', tip: '시나리오 보드를 읽지 못함 — 503' });
  });

  it('다음 주문 = 계획 · 걸린 다리(체결 · 취소된 다리는 빼고) + 익절선', () => {
    const board = boardOf([
      {
        id: SAMSUNG.position_id,
        legs: [
          leg({ kind: 'LADDER', price: '69000', qty: '10', status: 'PLANNED' }),
          leg({ kind: 'PYRAMID', price: '75000', qty: '10', status: 'WORKING' }),
          leg({ kind: 'LADDER', price: '68500', qty: '10', status: 'FILLED' }),
          leg({ kind: 'LADDER', price: '68000', qty: '10', status: 'DISCARDED' }),
        ],
      },
    ]);
    const [s] = holdingLines([{ ...SAMSUNG, tp_lines: { state: 'Set', tp1: '76000', tp2: '80000', tp1_basis: 'BAND', tp2_basis: 'ATR_CAP', covers_lot: false } as HoldingRow['tp_lines'] }], risk(), board, NO_WHY, NOW);
    expect(s.next.lines).toEqual(['사다리 다리 69,000 × 10', '불타기 75,000 × 10 · 걸림', 'TP1 76,000']);
  });

  it('포트 위험을 못 받으면 강약 칸은 빈칸 + 그 까닭, 한 종목 로트가 둘이면 강약은 첫 보유 줄에만', () => {
    const [a] = holdingLines([SAMSUNG], null, null, { risk: '포트 위험을 읽지 못함 — 503', board: null }, NOW);
    expect(a.today).toMatchObject({ text: '', tip: '포트 위험을 읽지 못함 — 503' });
    const second = { ...SAMSUNG, position_id: 'KR-PAPER-1:lot-6' };
    const [first, again] = holdingLines([SAMSUNG, second], risk(), null, NO_WHY, NOW);
    expect(first.weight.text).toBe('55.49%');
    expect(again.weight).toEqual({ text: '', tip: '같은 종목의 첫 보유 줄에' });
  });

  it('현재가의 나이 — 낡은 값은 경과, 일봉 종가는 그 말', () => {
    const old = { ...SAMSUNG, valuation: { ...valued('1', 1), mark: { ...valued('1', 1).mark!, status: 'STALE' as const, stale: true, as_of: '2026-10-16T05:10:30.000Z' } } };
    expect(holdingLines([old], null, null, NO_WHY, NOW)[0].mark).toMatchObject({ stale: true, age: '2분 전' });
    const d1 = { ...SAMSUNG, valuation: { ...valued('1', 1), mark: { ...valued('1', 1).mark!, source: 'D1_CLOSE' as const, status: 'STALE' as const, stale: true } } };
    expect(holdingLines([d1], null, null, NO_WHY, NOW)[0].mark.age).toBe('일봉 종가');
    // 2026-10-28 — 주간거래 · 프리마켓 체결가로 평가한 보유는 '실시간' 대신 그 세션을 말한다.
    const day = { ...SAMSUNG, valuation: { ...valued('1', 1), mark: { ...valued('1', 1).mark!, source: 'LIVE_QUOTE' as const, session: 'DAY', venue: 'BAQ' } } };
    expect(holdingLines([day], null, null, NO_WHY, NOW)[0].mark).toMatchObject({ stale: false, age: '주간 거래' });
    const regular = { ...SAMSUNG, valuation: { ...valued('1', 1), mark: { ...valued('1', 1).mark!, source: 'LIVE_QUOTE' as const, session: 'REGULAR', venue: 'NAS' } } };
    expect(holdingLines([regular], null, null, NO_WHY, NOW)[0].mark.age).toBe('실시간');
    expect(agoText('2026-10-16T05:12:18.000Z', NOW)).toBe('12초 전');
    expect(agoText('2026-10-14T05:12:30.000Z', NOW)).toBe('2일 전');
  });

  // 정민님 10-22 — "주문 들어간 평단이라던가 실제 손익 그런 거 그냥 호출해서": 증권사 잔고 행이 있으면 그 값이 칸의 값.
  const brokerRow = (over: Partial<NonNullable<HoldingRow['broker']>> = {}): NonNullable<HoldingRow['broker']> => ({
    symbol: '005930',
    qty: 30,
    avg_price: '70050',
    price: '72400',
    purchase_amount: '2101500',
    eval_amount: '2172000',
    pnl: '70500',
    pnl_rate_pct: '3.35',
    lots_of_symbol: 1,
    external_qty: null,
    as_of: '2026-10-16T05:12:00.000Z',
    ...over,
  });

  it('증권사 잔고 행 — 수량 · 평단은 증권사 값, 평가손익 · 수익률 · 평가금액은 묶음 행(증권사 행 손익 칸은 쓰지 않음), 러너 값은 툴팁', () => {
    const [s] = holdingLines([{ ...SAMSUNG, broker: brokerRow(), broker_blank_reason: null }], null, null, NO_WHY, NOW);
    expect(s.source).toBe('broker');
    expect(s.price.text).toBe('70,050');
    expect(s.evalAmt.text).toBe('2,172,000');
    expect(s.pnl).toMatchObject({ text: '+22,000', dir: 'up' });
    expect(s.pnlPct).toMatchObject({ text: '+1.05%', dir: 'up' });
    expect(s.pnl.tip).toContain('러너 장부 +22,000');
    expect(s.broker?.symbol).toBe('005930');
  });

  it('손실 행 — 음수 방향 · 증권사 수량이 다르면 툴팁에 그 차이', () => {
    const [s] = holdingLines([{ ...SAMSUNG, pnl_row: pnlRow('-12000', '-0.57'), broker: brokerRow({ qty: 28 }), broker_blank_reason: null }], null, null, NO_WHY, NOW);
    expect(s.pnl).toMatchObject({ text: '−12,000', dir: 'down' });
    expect(s.pnlPct).toMatchObject({ text: '−0.57%', dir: 'down' });
    expect(s.pnl.tip).toContain('증권사 수량 28주 ≠ 러너 30주');
  });

  it('한 종목에 로트가 여럿 — 수량 · 평단은 러너 값, 평가손익은 묶음 행(종목 합), 툴팁에 증권사 합', () => {
    const [s] = holdingLines([{ ...SAMSUNG, broker: brokerRow({ lots_of_symbol: 2 }), broker_blank_reason: null }], null, null, NO_WHY, NOW);
    expect(s.source).toBe('runner');
    expect(s.pnl.text).toBe('+22,000');
    expect(s.pnl.tip).toContain('증권사 잔고는 종목 합 — 2로트');
  });

  it('직접 보유분이 섞인 증권사 행 — 러너 수량 · 평단, 툴팁에 직접 보유 주식 수', () => {
    const [s] = holdingLines([{ ...SAMSUNG, broker: brokerRow({ qty: 130, external_qty: 100 }), broker_blank_reason: null }], null, null, NO_WHY, NOW);
    expect(s.source).toBe('runner');
    expect(s.pnl.text).toBe('+22,000');
    expect(s.pnl.tip).toContain('100주는 직접 보유분');
  });

  it('묶음 행이 없는 보유 로트 = 평가손익 · 수익률 · 평가금액 빈칸 + 서버 사유(러너 · 증권사 값으로 메우지 않음)', () => {
    const [s] = holdingLines([{ ...SAMSUNG, pnl_row: null, pnl_row_blank_reason: '증권사 잔고에 이 종목 행 없음 — 체결 반영 전' }], null, null, NO_WHY, NOW);
    for (const cell of [s.pnl, s.pnlPct, s.evalAmt]) {
      expect(cell.text).toBe('');
      expect(cell.tip).toContain('증권사 잔고에 이 종목 행 없음');
    }
  });

  it('증권사 행 없음 — 러너 값, 평단 툴팁에 그 까닭 · 체결 전 로트는 증권사 행을 넘기지 않음', () => {
    const [s, w] = holdingLines([{ ...SAMSUNG, broker: null, broker_blank_reason: 'execd 가 종목별 잔고 행을 보내지 않음' }, WAITING], null, null, NO_WHY, NOW);
    expect(s.source).toBe('runner');
    expect(s.price.tip).toContain('증권사 잔고 행 — execd 가 종목별 잔고 행을 보내지 않음');
    expect(s.brokerWhy).toBe('execd 가 종목별 잔고 행을 보내지 않음');
    expect(w.broker).toBeNull();
    expect(w.evalAmt.text).toBe('');
  });
});

describe('보유 표 평가손익 열 = 계좌 손익 묶음의 행(10-28 정민님 "한곳에서 불러서 계산")', () => {
  const row = (unrealized: string | null, pct: string | null) => ({
    instrument_id: 'KR_005930',
    symbol: '005930',
    qty: '30',
    mark_price: '72400',
    mark_source: 'BROKER_ROW',
    market_value: '2172000',
    purchase: '2103000',
    unrealized,
    unrealized_pct: pct,
    close_fee: '5000',
    blank_reason: unrealized === null ? '기준가 없음 — 수집기 시세 없음' : null,
  });

  it('묶음 행이 있으면 평가손익 · 수익률 · 평가금액은 그 행 값(러너 로트 값 · 증권사 행 손익이 아님)', () => {
    const blocked = lot({ ...SAMSUNG, pnl_row: row('69000', '3.28'), pnl_row_blank_reason: null });
    const [s] = holdingLines([blocked], risk(), null, NO_WHY, NOW);
    expect(s.pnl).toMatchObject({ text: '+69,000', dir: 'up' });
    expect(s.pnlPct).toMatchObject({ text: '+3.28%', dir: 'up' });
    expect(s.evalAmt.text).toBe('2,172,000');
    // 러너 장부(수수료 뺀) 값은 둘째 줄(툴팁)로만.
    expect(s.pnl.tip).toContain('러너 장부 +22,000');
  });

  it('같은 종목 둘째 로트 · 기준가 없는 행 = 빈칸 + 서버 사유(0 아님)', () => {
    const second = lot({ ...HYNIX, pnl_row: null, pnl_row_blank_reason: '같은 종목의 첫 보유 줄에 종목 합으로 실음(증권사는 종목당 한 행)' });
    const unmarked = lot({ ...SAMSUNG, pnl_row: row(null, null), pnl_row_blank_reason: null });
    const lines = holdingLines([second, unmarked], risk(), null, NO_WHY, NOW);
    const a = lines.find((l) => l.key === second.position_id)!;
    const b = lines.find((l) => l.key === unmarked.position_id)!;
    for (const [line, why] of [[a, '같은 종목의 첫 보유 줄'], [b, '기준가 없음']] as const) {
      expect(line.pnl.text).toBe('');
      expect(line.pnl.tip).toContain(why);
      expect(line.pnlPct.text).toBe('');
    }
  });
});

describe('폰 — 보유 한 행 + 시트(정민님 10-26 "모바일은 … 조밀조밀 보여줄 필요가 없을거같다")', () => {
  it('보유 행 = 이름 | 평가금액(큰 숫자) · 그 아래 평가손익(수익률)(등락 색), 회색 줄 = 수량 · 평단 / 체결 전 = 상태 · 지정가 | 진입까지', () => {
    const [s, h, w] = holdingLines([SAMSUNG, HYNIX, WAITING], risk(), null, NO_WHY, NOW);
    expect(s.evalAmt.text).toBe('2,172,000');
    expect(holdingRow(s)).toEqual({
      title: '삼성전자',
      line: `${s.qty.text}주 · 평단 ${s.price.text}`,
      value: s.evalAmt.text,
      valueTone: null,
      note: `${s.pnl.text} (${s.pnlPct.text})`,
      noteTone: 'up',
    });
    expect(holdingRow(h)).toMatchObject({ value: h.evalAmt.text, noteTone: 'down' });
    const wr = holdingRow(w);
    expect(wr.line.startsWith(w.status.text)).toBe(true);
    expect(wr.valueTone).toBeNull();
    expect(wr.noteTone).toBeNull();
  });

  it('평가금액이 없는 보유 행 = 평가손익이 큰 숫자(등락 색) · 수익률이 작은 줄', () => {
    const bare = lot({ ...SAMSUNG, pnl_row: pnlRow('22000', '1.05', null) });
    const [s] = holdingLines([bare], risk(), null, NO_WHY, NOW);
    expect(s.evalAmt.text).toBe('');
    expect(holdingRow(s)).toMatchObject({ value: s.pnl.text, valueTone: 'up', note: s.pnlPct.text, noteTone: null });
  });

  it('목록 줄 = 이름 밑 전략 한국어 이름표(용어집), 상세가 읽을 로트 행 · 보드 로트를 함께 든다', () => {
    const board = boardOf([{ id: SAMSUNG.position_id }]);
    const [s] = holdingLines([{ ...SAMSUNG, strategy: 'S12_STRUCTURE_PULLBACK' }], risk(), board, NO_WHY, NOW);
    expect(s.strategy).toBe('구조 눌림');
    expect(s.row.position_id).toBe(SAMSUNG.position_id);
    expect(s.lot?.id).toBe(SAMSUNG.position_id);
    expect(s.lotWhy).toBeNull();
    const [w] = holdingLines([WAITING], null, null, { risk: null, board: '시나리오 보드를 읽지 못함 — 503' }, NOW);
    expect(w.lot).toBeNull();
    expect(w.lotWhy).toBe('시나리오 보드를 읽지 못함 — 503');
  });
});

describe('오른쪽 상세 · 폰 시트 — 가격 축 하나 + 위험 · 보유 기록(DESK-1101 §5-5 시안 B)', () => {
  const boardFor = (over: Partial<BoardLot> = {}) =>
    boardOf([
      {
        id: SAMSUNG.position_id,
        levels: { e: '70000', x: '66000', h: '64000', target: '78000', h_initial: '64000', x_scenario: null, why: {} },
        legs: [
          leg({ price: '68500', qty: '10', status: 'PLANNED' }),
          leg({ price: '67500', qty: '10', status: 'WORKING' }),
          leg({ price: '69500', qty: '10', status: 'FILLED' }),
        ],
        r_multiple_bp: 5400,
        ...over,
      },
    ]);
  const TP = { state: 'Set', tp1: '76000', tp2: '80000', tp1_basis: 'BAND', tp2_basis: 'ATR_CAP', covers_lot: false, why: {} } as HoldingRow['tp_lines'];

  it('높은 가격부터 익절 · 현재가 · 평단 · 진입 · 계획한 다리 전부(수량 · 결말 — 끝난 다리는 흐린 색) · 무효선 · 손절선, 위치는 최소 · 최대 비율', () => {
    const [s] = holdingLines([{ ...SAMSUNG, tp_lines: TP, x: '66000', stop: '65000', initial_stop: '64000' }], risk(), boardFor(), NO_WHY, NOW);
    const { levels, gaps } = axisLevels(s);
    expect(levels.map((l) => [l.label, l.price])).toEqual([
      ['익절 2', '80000'],
      ['익절 1', '76000'],
      ['현재가', '72400'],
      ['평단', '70100'],
      ['진입', '70000'],
      ['사다리 다리 3 10주 · 체결', '69500'],
      ['사다리 다리 1 10주 · 대기', '68500'],
      ['사다리 다리 2 10주 · 걸림', '67500'],
      ['무효선', '66000'],
      ['손절선', '65000'],
    ]);
    expect(levels.find((l) => l.price === '69500')?.tone).toBe('legoff');
    expect(levels.find((l) => l.price === '68500')?.tone).toBe('leg');
    expect(levels[0].pos).toBe(1);
    expect(levels.at(-1)?.pos).toBe(0);
    expect(levels.find((l) => l.key === 'h')?.hint).toContain('최초 64,000 → 지금 65,000');
    expect(gaps).toEqual([]);
  });

  it('O-27 미장 새 판 로트(x_close_break = false) — 무효선을 축에 그리지 않고(보드 X 로도 메우지 않음) 축 아래 사유 · 손절 툴팁도 같은 문장', () => {
    const row = { ...SAMSUNG, tp_lines: TP, x: '66000', stop: '65000', initial_stop: '64000', x_close_break: false, x_close_break_note: '무효선 없음 — 손절선만(미장)' };
    const [s] = holdingLines([row], risk(), boardFor(), NO_WHY, NOW);
    const { levels, gaps } = axisLevels(s);
    expect(levels.some((l) => l.tone === 'x')).toBe(false);
    expect(levels.find((l) => l.key === 'h')?.price).toBe('65000');
    expect(gaps).toEqual([{ label: '무효선', why: '무효선 없음 — 손절선만(미장)' }]);
    const [k] = holdingLines([{ ...row, x_close_break: true, x_close_break_note: null }], risk(), boardFor(), NO_WHY, NOW);
    expect(axisLevels(k).levels.find((l) => l.tone === 'x')?.price).toBe('66000');
  });

  it('같은 가격은 한 칸(이름을 합침) · 익절선이 없으면 셋업 목표 · 둘 다 없으면 축 아래 까닭', () => {
    const [s] = holdingLines([{ ...SAMSUNG, tp_lines: null, x: null, stop: '64000', avg_price: '70000', pnl_row: null }], risk(), boardFor(), NO_WHY, NOW);
    const { levels } = axisLevels(s);
    expect(levels.map((l) => l.label)).toContain('평단 · 진입');
    expect(levels[0]).toMatchObject({ label: '목표', price: '78000', tone: 'tp' });
    // X 는 로트 값이 없으면 보드 값
    expect(levels.find((l) => l.tone === 'x')?.price).toBe('66000');
    const [n] = holdingLines([{ ...SAMSUNG, tp_lines: null, tp_lines_blank_reason: '체결 뒤 첫 판정 봉 전 — 익절선을 아직 얼리지 않음' }], risk(), null, { risk: null, board: '시나리오 보드를 읽지 못함 — 503' }, NOW);
    const g = axisLevels(n).gaps;
    expect(g.map((x) => x.label)).toEqual(['익절', '진입 · 사다리 다리']);
    expect(g[0].why).toBe('체결 뒤 첫 판정 봉 전');
    expect(g[1].why).toBe('시나리오 보드를 읽지 못함');
  });

  it('O-24 096770 — 호스트 정리로 거둔 뒤 만료된 다리 = "만료 · 다시 걺 시각"(서버 다음 세션 시작) · 거부 · 취소 다리는 까닭, 무효선 툴팁 = 옮긴 근거 · 판정가', () => {
    const carried = leg({
      id: 'leg2',
      price: '119600',
      qty: '10',
      status: 'REAPED',
      filled: '0',
      state: 'CARRIED',
      intent_id: 'pm:lot:096770:…:LADDER_LEG:1793577930938617100',
      order_state: 'CANCELLED',
      sent_on: '2026-11-02',
      ended_at: '2026-11-02T07:48:31.909020Z',
      ended_cause: 'DRAIN_RESTING_BUY',
      rearm_at: '2026-11-04T00:00:00.000000Z',
    });
    const w = legWords(carried);
    expect(w.short).toMatch(/^만료 · (11\.04 )?09:00 다시 걺$/);
    expect(w.tip).toContain('2026-11-02 주문 보냄');
    expect(w.tip).toContain('첫 시세에 같은 가격 · 수량으로 다시 건다');
    expect(w.tip).toContain('DRAIN_RESTING_BUY');
    // O-24b: 거부된 다리 — 그때의 사유면 다시 걺(서버 CARRIED), 다시 거부될 사유면 끝(ENDED) · 둘 다 '거부'.
    const again = legWords(leg({ price: '460100', qty: '45', status: 'REAPED', state: 'CARRIED', order_state: 'REJECTED', ended_cause: 'ACCOUNT_TRUTH_NOT_HEALTHY', rearm_at: '2026-11-04T14:30:00.000000Z' }));
    expect(again.short).toMatch(/^거부 · (11\.04 )?23:30 다시 걺$/);
    expect(again.tip).toContain('그때의 사유로 거부된 주문');
    expect(again.tip).toContain('거부 사유: ');
    const refused = legWords(leg({ price: '460100', qty: '45', status: 'REAPED', state: 'ENDED', order_state: 'REJECTED', ended_cause: 'PRICE_OUTSIDE_DAILY_LIMIT' }));
    expect(refused.short.startsWith('거부 · ')).toBe(true);
    expect(refused.tip).toContain('PRICE_OUTSIDE_DAILY_LIMIT');
    const unobserved = legWords(leg({ price: '1', qty: '1', status: 'REAPED', state: 'CARRIED', order_state: 'REJECTED', ended_cause: 'PREFLIGHT_UNOBSERVED: market_snapshot: no observation' }));
    expect(unobserved.tip).toContain('PREFLIGHT_UNOBSERVED: market_snapshot: no observation');
    const said = legWords(leg({ price: '1', qty: '1', status: 'REAPED', state: 'ENDED', why: { ended_cause: '세션 중에 끝난 주문(운영 · execd 취소)' } }));
    expect(said.short).toBe('취소');
    expect(said.tip).toContain('세션 중에 끝난 주문');

    const board = boardFor({
      levels: { e: '129165', x: '119000', h: '109400', target: null, h_initial: '109400', x_scenario: '119600', why: {} },
      legs: [carried],
    });
    const row = {
      ...SAMSUNG,
      x: '119000',
      stop: '109400',
      thesis: {
        ...(SAMSUNG.thesis ?? {}),
        memory: {
          ...(SAMSUNG.thesis?.memory ?? {}),
          atr_at_entry: '10170',
          x_confirm: { date: '2026-11-03', closes_before: 0, broken: false, price: '118800', actual_close: '119100' },
        },
      },
    } as unknown as HoldingRow;
    const [s] = holdingLines([row], risk(), board, NO_WHY, NOW);
    const { levels } = axisLevels(s);
    const l = levels.find((x) => x.price === '119600');
    expect(l?.label).toMatch(/^사다리 다리 10주 · 만료 · /);
    expect(l?.tone).toBe('leg');
    const x = levels.find((v) => v.tone === 'x');
    expect(x?.price).toBe('119000');
    expect(x?.hint).toContain('시나리오 X 119,600');
    expect(x?.hint).toContain('ATR 10,170');
    expect(x?.hint).toContain('판정가 118,800');
    expect(x?.hint).toContain('실제 종가 119,100');
    expect(x?.hint).toContain('버퍼');
    // 다음 주문 칸도 다시 걸 다리를 든다.
    expect(s.next.lines.some((t) => t.includes('119,600') && t.includes('다시 걺'))).toBe(true);
  });

  it('글자 자리 — 가까운 칸은 아래로 밀고, 축 밖으로 나가면 위로 되민다(겹침 없음)', () => {
    expect(labelSlots([1, 0.98, 0.5, 0], 200, 20)).toEqual([0, 20, 100, 200]);
    const tight = labelSlots([0.02, 0.01, 0], 100, 20);
    expect(tight).toEqual([60, 80, 100]);
    for (let i = 1; i < tight.length; i++) expect(tight[i] - tight[i - 1]).toBeGreaterThanOrEqual(20);
  });

  it('위험 = 위험 예산의 로트 몫(손절 시 손실은 음수 · 하락 색) · R 배수 · 강약 칸 — 로트 몫이 없으면 사유 머리말', () => {
    const [s] = holdingLines([SAMSUNG], risk(), boardFor(), NO_WHY, NOW);
    const pos = { position_id: SAMSUNG.position_id, instrument_id: 'KR_005930', frozen_1r: '60000', committed_risk: '90000', at_stop_risk: '54000', blank_reason: null };
    const f = riskFacts(s, pos, null);
    expect(f.slice(0, 4).map((x) => [x.label, x.value, x.tone ?? null])).toEqual([
      ['손절 시 손실', '−54,000', 'down'],
      ['진입 위험', '60,000', null],
      ['걸린 주문 포함 위험', '90,000', null],
      ['R 배수', '+0.54R', 'up'],
    ]);
    // 손절까지 = 서버 손절가 68,000 · 현재가 72,400 의 표시 비율(현재가 대비, 음수 = 아래).
    expect(f[4]).toMatchObject({ label: '손절까지', value: '−6.08%' });
    expect(s.toStop).toEqual({ text: '−6.08%', tip: '현재가 72,400 → 손절 68,000(현재가 대비)' });
    expect(f.map((x) => x.label)).toEqual(expect.arrayContaining(['비중', '베타', '오늘', '지수 대비', '섹터 대비']));
    const none = riskFacts(s, null, '위험 예산을 읽지 못함 — 러너 원천 없음');
    expect(none[0]).toMatchObject({ label: '손절 시 손실', value: null, why: '위험 예산을 읽지 못함' });
    expect(none.every((x) => x.value !== null || (x.why ?? '') !== '')).toBe(true);
  });

  it('보유 기록 = 상태 · 다음 주문 · 섹터 · 슬리브 · 출처, 체결 전 로트는 진입까지(손실 · 1R 줄 없음)', () => {
    const [s, w] = holdingLines([SAMSUNG, WAITING], risk(), boardFor(), NO_WHY, NOW);
    const labels = recordFacts(s).map((f) => f.label);
    expect(labels[0]).toBe('상태');
    expect(labels).toEqual(expect.arrayContaining(['다음 주문', '섹터 · 슬리브', '평단 · 손익 출처']));
    expect(recordFacts(w).map((f) => f.label)).toContain('진입까지');
    expect(riskFacts(w, null, null).map((f) => f.label)).not.toContain('손절 시 손실');
    expect(w.toStop.text).toBe('');
    expect(recordFacts(s).every((f) => f.value !== null || (f.why ?? '') !== '')).toBe(true);
  });
});

describe('같은 사유 되풀이 접기(11-02 화면 점검 — "포트 위험 응답에 이 종목 없음" ×4)', () => {
  const W = '포트 위험 응답에 이 종목 없음';
  const facts = [
    { label: '진입 위험', value: '60,000', hint: null },
    { label: 'R 배수', value: null, why: '시나리오 보드에 이 로트 없음', hint: null },
    { label: '비중', value: null, why: W, hint: null },
    { label: '베타', value: null, why: W, hint: '베타 툴팁' },
    { label: '오늘', value: null, why: W, hint: null },
    { label: '손절까지', value: null, why: '현재가가 없어 손절까지 거리를 잴 수 없음', hint: null },
  ];

  it('두 번 넘게 나온 사유 = 줄은 "—"(사유는 툴팁) + 이름을 모은 한 줄, 한 번 나온 사유는 값 자리에 그대로', () => {
    const f = foldRepeatedWhy(facts);
    expect(f.facts.map((x) => [x.label, x.value ?? x.why, x.hint])).toEqual([
      ['진입 위험', '60,000', null],
      ['R 배수', '시나리오 보드에 이 로트 없음', null],
      ['비중', '—', W],
      ['베타', '—', '베타 툴팁'],
      ['오늘', '—', W],
      ['손절까지', '현재가가 없어 손절까지 거리를 잴 수 없음', null],
    ]);
    expect(f.notes).toEqual([`비중 · 베타 · 오늘 — ${W}`]);
    expect(f.whys).toEqual([W]);
  });

  it('화면에 이미 나온 사유(축 아래 빈 칸 줄) = 줄은 "—", 한 줄을 다시 쓰지 않는다', () => {
    const f = foldRepeatedWhy(facts, new Set(['시나리오 보드에 이 로트 없음', W]));
    expect(f.facts.find((x) => x.label === 'R 배수')).toMatchObject({ value: null, why: '—', hint: '시나리오 보드에 이 로트 없음' });
    expect(f.facts.filter((x) => x.why === '—').map((x) => x.label)).toEqual(['R 배수', '비중', '베타', '오늘']);
    expect(f.notes).toEqual([]);
  });
});
