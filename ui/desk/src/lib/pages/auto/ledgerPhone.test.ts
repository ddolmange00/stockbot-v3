import { describe, expect, it } from 'vitest';
import { dayHead, groupRuns, leadOf, priceSpan, qtySum, type LedgerItem } from './ledgerPhone';

const day = (iso: string) => iso.slice(0, 10);
const item = (key: string, at: string, name: string, over: Partial<LedgerItem> = {}): LedgerItem => ({
  key,
  at,
  name,
  symbol: null,
  side: 'BUY',
  purpose: '신규 진입',
  qty: 10,
  price: '25,200',
  priceNum: 25200,
  real: true,
  ...over,
});

describe('groupRuns — 이어지는 같은 체결만 한 묶음', () => {
  it('같은 날 · 종목 · 매수/매도 · 목적이 이어지면 접고, 다른 종목이 끼면 끊는다', () => {
    const g = groupRuns(
      [
        item('a', '2026-10-26T09:11', 'SFA', { qty: 5 }),
        item('b', '2026-10-26T09:10', 'SFA', { qty: 7, price: '25,250', priceNum: 25250 }),
        item('c', '2026-10-26T09:10', '메리츠금융지주'),
        item('d', '2026-10-26T09:09', 'SFA'),
      ],
      day,
    );
    expect(g.map((x) => [x.name, x.items.length])).toEqual([
      ['SFA', 2],
      ['메리츠금융지주', 1],
      ['SFA', 1],
    ]);
    expect(qtySum(g[0])).toBe(12);
    expect(priceSpan(g[0], (n) => n.toLocaleString('ko-KR'))).toBe('25,200~25,250');
  });

  it('날짜 · 매수/매도 · 체결가 출처가 바뀌면 끊는다', () => {
    const g = groupRuns(
      [
        item('a', '2026-10-27T09:00', 'NC'),
        item('b', '2026-10-26T15:00', 'NC'),
        item('c', '2026-10-26T14:00', 'NC', { side: 'SELL' }),
        item('d', '2026-10-26T13:00', 'NC', { side: 'SELL', real: false, price: '시장가', priceNum: null }),
      ],
      day,
    );
    expect(g).toHaveLength(4);
  });

  it('결과(익절 · 본절 · 손절)가 다른 매도는 같은 목적이어도 끊는다 — 본절과 손절을 한 줄로 접지 않는다(11-03)', () => {
    const be = { code: 'BREAKEVEN' as const, word: '본절', tone: null, tip: null };
    const sl = { code: 'STOP_LOSS' as const, word: '손절', tone: 'down' as const, tip: null };
    const sell = { side: 'SELL', purpose: '손절선 이탈 · 보호 매도' };
    const g = groupRuns(
      [
        item('a', '2026-11-03T10:02', 'NC', { ...sell, outcome: be }),
        item('b', '2026-11-03T10:01', 'NC', { ...sell, outcome: be }),
        item('c', '2026-11-03T10:00', 'NC', { ...sell, outcome: sl }),
      ],
      day,
    );
    expect(g.map((x) => [x.outcome?.word ?? null, x.items.length])).toEqual([
      ['본절', 2],
      ['손절', 1],
    ]);
    expect(groupRuns([item('a', '2026-11-03T10:00', 'NC')], day)[0].outcome).toBeNull();
  });

  it('수량을 못 읽은 건이 있으면 합을 만들지 않고, 주문가가 여러 개면 그 말', () => {
    const g = groupRuns(
      [item('a', '2026-10-26T10:00', 'X', { qty: null, real: false, price: '지정 1', priceNum: null }), item('b', '2026-10-26T09:00', 'X', { real: false, price: '시장가', priceNum: null })],
      day,
    );
    expect(qtySum(g[0])).toBeNull();
    expect(priceSpan(g[0], String)).toBe('주문가 여러 개');
  });
});

describe('앞 원 · 날짜 머리', () => {
  it('미장 티커는 그대로, 국장 코드 · 이름은 이름 첫 글자', () => {
    expect(leadOf('컨스털레이션 브랜즈', 'STZ')).toBe('STZ');
    expect(leadOf('컨스털레이션 브랜즈', 'BRK/B')).toBe('BRK/B');
    expect(leadOf('삼성전자', '005930')).toBe('삼');
    expect(leadOf('SFA', null)).toBe('S');
  });

  it('오늘이면 "오늘 ·", 아니면 날짜와 요일', () => {
    expect(dayHead('2026-10-26', '2026-10-27')).toBe('10.26 월');
    expect(dayHead('2026-10-27', '2026-10-27')).toBe('오늘 · 10.27 화');
    expect(dayHead('', '2026-10-27')).toBe('시각 없음');
  });
});
