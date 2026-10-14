import { describe, expect, it } from 'vitest';
import { orderPreviewPath, parseOrderPreview } from './orderPreview';

// 서버 `analysis/order_preview.rs` 의 모양 — 빈 칸 사유는 {code,text} 로 오고 가드가 문장으로 바꾼다.
const data = {
  market: 'KR',
  symbol: '005930',
  account_id: 'KR-PAPER-1',
  lane: 'PAPER',
  inputs: { side: 'BUY', price: '71250', qty: '10' },
  tick: { size: '100', aligned: false, down: '71200', up: '71300' },
  tick_blank_reason: null,
  band: null,
  band_blank_reason: { code: 'UNJUDGEABLE', cause: 'NO_REFERENCE_CLOSE', text: '직전 개장일 완료 일봉 없음' },
  fee: { amount: '106.875', currency: 'KRW', one_fill: true },
  fee_blank_reason: null,
  broker_cash: null,
  broker_cash_blank_reason: { code: 'UNJUDGEABLE', text: '집행 상태 파일 없음 — 집행 미기동' },
  buying_power_rule: '매수 금액 ≤ 장부 현금 − 예약 — 사전 검사 11',
  gaps: [],
};

const envelope = (d: unknown) => ({
  schema: 'ui.order_preview.v1',
  snapshot_id: '0123456789abcdef',
  generated_at: '2026-10-14T09:00:00Z',
  source: { kind: 'COMPOSITE', files: [] },
  data: d,
});

describe('주문 미리보기(ui.order_preview.v1)', () => {
  it('서버 칸을 그대로 옮기고 빈 칸은 그 사유 문장', () => {
    const got = parseOrderPreview(envelope(data)).data;
    expect(got.tick).toEqual({ size: '100', aligned: false, down: '71200', up: '71300' });
    expect(got.band).toBeNull();
    expect(got.band_blank_reason).toBe('직전 개장일 완료 일봉 없음');
    expect(got.fee?.amount).toBe('106.875');
    expect(got.broker_cash_blank_reason).toContain('집행 미기동');
  });
  it('모르는 갈래는 거부', () => {
    expect(() => parseOrderPreview(envelope({ ...data, lane: 'OTHER' }))).toThrow();
  });
  it('주소 — 가격 · 수량은 있을 때만', () => {
    expect(orderPreviewPath({ market: 'KR', symbol: '005930', account: 'KR-1', side: 'BUY', price: null, qty: '3' })).toBe(
      '/api/v1/instrument/order-preview?market=KR&symbol=005930&account=KR-1&side=BUY&qty=3',
    );
  });
});
