import { describe, expect, it } from 'vitest';
import { orderPreviewPath, parseOrderPreview, rateText } from './orderPreview';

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
  it('플레이북 매수의 존 · 무효선 X(§9-3 X3) — 진입가보다 아래인지는 서버 값 그대로, 없으면 null 과 그 사유', () => {
    const zone = {
      playbook: 'PB_PULL',
      x: '66000',
      zone: { lo: '66040', hi: '67100', holds_price: true },
      observed_at: '2026-10-14T06:30:00.000000Z',
      estimate: true,
      entry: { price: '70000', kind: 'LIMIT' },
      below_entry: true,
    };
    const got = parseOrderPreview(envelope({ ...data, playbook_zone: zone, playbook_zone_blank_reason: null })).data;
    expect(got.playbook_zone).toEqual({
      playbook: 'PB_PULL',
      x: '66000',
      zone: { lo: '66040', hi: '67100', holds_price: true },
      observed_at: '2026-10-14T06:30:00.000000Z',
      entry: { price: '70000', kind: 'LIMIT' },
      below_entry: true,
    });
    const none = parseOrderPreview(
      envelope({ ...data, playbook_zone: null, playbook_zone_blank_reason: { code: 'UNJUDGEABLE', cause: 'HUMAN_PLAYBOOK_ZONES_UNREAD', text: '이 플레이북으로는 러너가 주문하지 않음' } }),
    ).data;
    expect(none.playbook_zone).toBeNull();
    expect(none.playbook_zone_blank_reason).toContain('러너가 주문하지 않음');
    expect(parseOrderPreview(envelope(data)).data.playbook_zone).toBeNull();
    const path = orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'BUY', price: '70000', qty: '1', playbook: 'PB_PULL', stop_line: '65000' });
    expect(path).toContain('playbook=PB_PULL');
    expect(path).toContain('stop_line=65000');
    expect(orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'BUY', price: null, qty: null, playbook: 'none' })).not.toContain('playbook');
  });

  it('시장가 매수의 최대 체결가 추정(§9-3 H2 ②) — 상한 · 추격 % · 기준 호가, 시장가 매수가 아니면 null 과 그 사유', () => {
    const market = {
      ...data,
      inputs: { ...data.inputs, order_type: 'MARKET' },
      market_ceiling: {
        ceiling: '72100',
        cap_ppm: 30000,
        cap_pct: 3,
        package: 'HUMAN_MANUAL',
        estimate: true,
        basis: { kind: 'BEST_ASK', ask: '70000', observed_at: '2026-10-15T01:00:00.000000Z', source: '수집기 실시간 호가의 매도 1호가' },
      },
      market_ceiling_blank_reason: null,
    };
    const got = parseOrderPreview(envelope(market)).data;
    expect(got.market_ceiling).toEqual({
      ceiling: '72100',
      upper_limit: null,
      at_upper: false,
      cap_pct: 3,
      estimate: true,
      basis: { ask: '70000', observed_at: '2026-10-15T01:00:00.000000Z', source: '수집기 실시간 호가의 매도 1호가' },
    });
    const limit = parseOrderPreview(
      envelope({ ...data, market_ceiling: null, market_ceiling_blank_reason: { code: 'NOT_APPLICABLE', text: '최대 체결가는 시장가 매수에만' } }),
    ).data;
    expect(limit.market_ceiling).toBeNull();
    expect(limit.market_ceiling_blank_reason).toContain('시장가 매수에만');
    // 682a4d5fa: 상한가에서 멈춘 최대 체결가.
    const clamped = parseOrderPreview(envelope({ ...market, market_ceiling: { ...market.market_ceiling, ceiling: '71500', upper_limit: '71500', at_upper: true } })).data;
    expect(clamped.market_ceiling).toMatchObject({ ceiling: '71500', upper_limit: '71500', at_upper: true });
    expect(parseOrderPreview(envelope(data)).data.market_ceiling).toBeNull();
    expect(orderPreviewPath({ market: 'KR', symbol: '005930', account: 'A', side: 'BUY', price: null, qty: null, order_type: 'MARKET' })).toContain('order_type=MARKET');
  });

  it('서버 칸을 그대로 옮기고 빈 칸은 그 사유 문장', () => {
    const got = parseOrderPreview(envelope(data)).data;
    expect(got.tick).toEqual({ size: '100', aligned: false, down: '71200', up: '71300' });
    expect(got.band).toBeNull();
    expect(got.band_blank_reason).toBe('직전 개장일 완료 일봉 없음');
    expect(got.fee?.amount).toBe('106.875');
    expect(got.broker_cash_blank_reason).toContain('집행 미기동');
  });
  it('토스 실거래 계좌의 증권사 한도 — 값은 그대로, 빈 칸은 그 사유 문장, 칸이 없는 옛 응답은 null', () => {
    const live = {
      ...data,
      lane: 'LIVE',
      broker_limits: {
        basis: '토스 브로커 뷰가 읽는 계좌(읽기 전용)',
        observed_at: '2026-10-14T06:00:00+00:00',
        stale: false,
        sellable_quantity: '7',
        sellable_quantity_blank_reason: null,
        commission_rate: '0.00015',
        commission_rate_blank_reason: null,
        price_limit: null,
        price_limit_blank_reason: { code: 'UNJUDGEABLE', text: '증권사가 상하한가 조회를 거부함 (HTTP 404)', input: 'GET /api/v1/price-limits', quality: 'stock-not-found' },
      },
      broker_limits_blank_reason: null,
    };
    const got = parseOrderPreview(envelope(live)).data;
    expect(got.broker_limits?.sellable_quantity).toBe('7');
    expect(got.broker_limits?.price_limit).toBeNull();
    expect(got.broker_limits?.price_limit_blank_reason).toContain('HTTP 404');
    expect(rateText(got.broker_limits!.commission_rate!)).toBe('0.015%');
    expect(parseOrderPreview(envelope(data)).data.broker_limits).toBeNull();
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
