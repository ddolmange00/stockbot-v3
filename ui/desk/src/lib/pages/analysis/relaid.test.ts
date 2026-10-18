/**
 * 매도 탭의 서버 줄 다시 깔기(리드 10-19) — 로트 판이 움직여 사람이 고치던 블록을 다시 깔면 '서버 줄 바뀜', 그 블록을 다시 고치면 사라짐.
 * 처음 깔 때 · 고치지 않은 블록은 표시 없음.
 */
import { describe, expect, it } from 'vitest';
import { orderDraft } from './orderDraft.svelte';

describe('서버 줄 바뀜', () => {
  it('고치던 블록만, 다음 고침에 지움', () => {
    orderDraft.bind('KR', 'TEST-RELAID', {});
    const base = { tps: [{ price: '73400', qty: '60' }], stops: [{ price: '69100', qty: '60', floor: '69100' }], inval: null };
    orderDraft.setBase({ key: 'A:P1:1', ...base });
    expect(orderDraft.relaidShown('stops')).toBe(false);

    // 사람이 손절을 올리던 중 서버 판이 움직임.
    orderDraft.stops = [{ price: '70000', qty: '60', floor: '69100' }];
    orderDraft.setBase({ key: 'A:P1:2', tps: base.tps, stops: [{ price: '69500', qty: '60', floor: '69500' }], inval: null });
    expect(orderDraft.relaidShown('stops')).toBe(true);
    expect(orderDraft.relaidShown('tps')).toBe(false);
    expect(orderDraft.stops[0].price).toBe('69500');

    // 다시 고치면 표시가 사라진다.
    orderDraft.stops = [{ price: '69600', qty: '60', floor: '69500' }];
    expect(orderDraft.relaidShown('stops')).toBe(false);
  });
});
