import { describe, expect, it } from 'vitest';
import { say } from '../../glossary';
import { orderLine, purposeOf } from './orderBook';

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

  it('매수(또는 쪽 모름)로 #계좌 로 끝나면 신규 진입 — 계획 목적이 청산 쪽이면 그것', () => {
    expect(purposeOf('entry:c-1@1#KR-SHADOW', 'BUY', 'ADD')).toBe('ENTRY');
    expect(purposeOf('entry:c-1@1#KR-SHADOW', 'BUY', null)).toBe('ENTRY');
    expect(purposeOf('entry:c-1@1#KR-SHADOW')).toBe('ENTRY');
    expect(purposeOf('x#KR-SHADOW', null, 'EXIT')).toBe('EXIT');
    expect(purposeOf('odd-id', 'BUY', 'ADD')).toBe('ENTRY');
    expect(purposeOf('odd-id', 'BUY', null)).toBeNull();
    expect(purposeOf(null)).toBeNull();
  });

  it('주문 행은 서버 purpose 칸과 쪽을 함께 읽는다', () => {
    const row = { order_id: 'o1', intent_id: 'adopt-sell:9#KR-PAPER', side: 'SELL', purpose: 'EXIT' };
    expect(orderLine(row, 0).purpose).toBe('ADOPTED_SELL');
    const sell = { order_id: 'o2', intent_id: 'x#KR-PAPER', side: 'SELL', purpose: null, purpose_blank_reason: '주문의 집행 의도가 러너 기록에 없음' };
    expect(orderLine(sell, 1).purpose).toBeNull();
    const buy = { order_id: 'o3', intent_id: 'x#KR-PAPER', side: 'BUY', purpose: 'ADD' };
    expect(orderLine(buy, 2).purpose).toBe('ENTRY');
  });
});
