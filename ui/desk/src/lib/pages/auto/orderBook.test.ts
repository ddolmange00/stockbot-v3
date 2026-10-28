import { describe, expect, it } from 'vitest';
import { say } from '../../glossary';
import { filledOrders, orderLine, ordersWithoutFillRows, purposeOf, unexecutedLine } from './orderBook';

describe('주문 목적 — 매도는 신규 진입이 아니다(2026-10-26 편입 매도가 신규 진입으로 보임)', () => {
  it('의도 id 의 목적 칸이 가장 자세한 코드', () => {
    expect(purposeOf('pm:KR-1:L-1#KR-SHADOW:TP1:1700', 'SELL', 'REDUCE')).toBe('TP1');
    expect(purposeOf('pm:KR-1:L-1#KR-SHADOW:LADDER_LEG:1700', 'BUY', 'ADD')).toBe('LADDER_LEG');
  });

  it('편입 매도(adopt-sell:)는 그 이름', () => {
    expect(purposeOf('adopt-sell:0000123#KR-PAPER', 'SELL', 'EXIT')).toBe('ADOPTED_SELL');
    expect(purposeOf('adopt-sell:0000123#KR-PAPER', null, null)).toBe('ADOPTED_SELL');
    expect(say('orderPurpose', 'ADOPTED_SELL')).not.toBe('신규 진입');
  });

  it('목적 칸 없는 매도 = 서버 계획 목적, 그것도 없으면 null — 신규 진입 아님', () => {
    expect(purposeOf('x#KR-SHADOW', 'SELL', 'PROTECTIVE_EXIT')).toBe('PROTECTIVE_EXIT');
    expect(purposeOf('x#KR-SHADOW', 'SELL', 'EXIT')).toBe('EXIT');
    expect(purposeOf('x#KR-SHADOW', 'SELL', null)).toBeNull();
    expect(purposeOf('x#KR-SHADOW', 'SELL', 'ADD')).toBeNull();
  });

  it('신규 진입 = 편입 아니라고 서버가 말한 매수의 계획 목적 ADD 뿐 — 목적 · 편입 여부를 못 읽으면 빈칸', () => {
    expect(purposeOf('entry:c-1@1#KR-SHADOW', 'BUY', 'ADD', false)).toBe('ENTRY');
    expect(purposeOf('odd-id', 'BUY', 'ADD', false)).toBe('ENTRY');
    // id 모양(`#계좌` 끝)만으로 신규 진입을 짐작하지 않는다.
    expect(purposeOf('entry:c-1@1#KR-SHADOW', 'BUY', null, false)).toBeNull();
    expect(purposeOf('entry:c-1@1#KR-SHADOW', 'BUY', 'ADD', null)).toBeNull();
    expect(purposeOf('entry:c-1@1#KR-SHADOW')).toBeNull();
    expect(purposeOf('x#KR-SHADOW', null, 'EXIT')).toBe('EXIT');
    expect(purposeOf('odd-id', 'BUY', null)).toBeNull();
    expect(purposeOf(null)).toBeNull();
  });

  it('편입 주문(서버 adopted)은 신규 진입이 아니다 — 매수 편입 매수, 매도 편입 매도(2026-10-27)', () => {
    const id = 'buy:005930:HUMAN_MANUAL@1.0.0:CMD-adopt_0000034922:DAYS:1@1791868925000000000#KR-PAPER-1';
    expect(purposeOf(id, 'BUY', 'ADD', true)).toBe('ADOPTED_BUY');
    expect(purposeOf(id, 'SELL', 'EXIT', true)).toBe('ADOPTED_SELL');
    expect(say('orderPurpose', 'ADOPTED_BUY')).not.toBe('신규 진입');
    expect(say('orderPurpose', 'ADOPTED_BUY')).not.toBe('ADOPTED_BUY');
  });

  it('주문 행은 서버 purpose · adopted 칸과 쪽을 함께 읽는다', () => {
    const row = { order_id: 'o1', intent_id: 'adopt-sell:9#KR-PAPER', side: 'SELL', purpose: 'EXIT', adopted: true };
    expect(orderLine(row, 0).purpose).toBe('ADOPTED_SELL');
    const sell = { order_id: 'o2', intent_id: 'x#KR-PAPER', side: 'SELL', purpose: null, purpose_blank_reason: '주문의 집행 의도가 러너 기록에 없음', adopted: null };
    expect(orderLine(sell, 1).purpose).toBeNull();
    const buy = { order_id: 'o3', intent_id: 'x#KR-PAPER', side: 'BUY', purpose: 'ADD', adopted: false };
    expect(orderLine(buy, 2).purpose).toBe('ENTRY');
    const adopted = { order_id: 'o4', intent_id: 'buy:1#KR-PAPER-1', side: 'BUY', purpose: 'ADD', adopted: true };
    expect(orderLine(adopted, 3).purpose).toBe('ADOPTED_BUY');
  });
});

describe('체결 없이 끝난 주문 — 행이 아니라 서버의 상태별 수 한 줄(정민님 10-28 "매수 0 매도 0 이딴 게 체결기록에 왜 있노")', () => {
  const word = (s: string) => say('orderState', s);

  it('서버 수 그대로 — 합계 · 상태마다 · 가장 늦은 시각', () => {
    const line = unexecutedLine(
      [
        { state: 'CANCELLED', count: 7, last_at: '2026-10-28T07:00:00Z' },
        { state: 'REJECTED', count: 244, last_at: '2026-10-28T00:02:32Z' },
      ],
      word,
    );
    expect(line).toEqual({ text: '체결 없이 끝난 주문 251건 · 취소 7 · 거부 244', lastAt: '2026-10-28T07:00:00Z' });
    expect(line!.text).not.toMatch(/(매수|매도) 0/);
  });

  it('없거나(빈 목록) 읽지 못하면(null) 줄 없음', () => {
    expect(unexecutedLine([], word)).toBeNull();
    expect(unexecutedLine(null, word)).toBeNull();
  });
});

describe('체결 행 없는 체결 주문 = 서버 has_fill_row false 만(화면의 최근 100 체결과 맞추지 않는다)', () => {
  it('장부에 체결 행이 있는 주문은 체결 목록 밖이어도 체결 행 없음이 아니다 · 모르면 말하지 않는다', () => {
    const rows = [
      { order_id: 'o-old', side: 'BUY', filled_qty: '5', qty: '5', state: 'FILLED', has_fill_row: true },
      { order_id: 'o-broker', side: 'SELL', filled_qty: '4', qty: '4', state: 'FILLED', has_fill_row: false },
      { order_id: 'o-unknown', side: 'BUY', filled_qty: '1', qty: '1', state: 'FILLED' },
    ];
    expect(ordersWithoutFillRows(filledOrders(rows)).map((o) => o.key)).toEqual(['o-broker']);
  });
});
