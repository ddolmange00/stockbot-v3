import { describe, expect, it } from 'vitest';
import { orderCapabilityNote } from './orderCapability';

describe('주문 능력 표기(검수 G-15)', () => {
  it('모드가 러너 heartbeat 면 구 수집 작업의 주문 능력을 배지에 합치지 않고 출처를 밝힌다', () => {
    expect(orderCapabilityNote({ mode_source: 'RUST_RUNTIME', order_capability: 'DISABLED' })).toEqual({
      badge: null,
      source: '구 수집 작업 설정값 — 러너·execd 기록 아님(백엔드 계약 공백)',
    });
    expect(orderCapabilityNote({ mode_source: null, order_capability: 'DISABLED' }).badge).toBe('주문 없음');
  });
});
