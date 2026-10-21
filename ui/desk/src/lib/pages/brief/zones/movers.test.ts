/**
 * Q 장중 급변 · 상위 현재가 칸 — price_scale 은 소수 자릿수(국장 0 · 미장 4, rust stock-stream sweep KR/US_PRICE_SCALE ·
 * stock-host surface_http/atlas/intraday.rs `price_scale`). 2026-10-21 화면이 price ÷ scale 로 나눠 국장 행 전부 ∞ 였던 회귀를 막는다.
 */
import { describe, expect, it } from 'vitest';
import { moverPrice } from './movers';

describe('moverPrice', () => {
  it('국장 = 소수 0자리(원) — 0 으로 나누지 않는다', () => {
    expect(moverPrice({ price: 61200 }, 0, 'KR')).toEqual({ text: '61,200', reason: null });
    expect(moverPrice({ price: 1_845_000 }, 0, 'KR').text).toBe('1,845,000');
  });

  it('미장 = 소수 4자리 → 10^4 로 나눠 두 자리', () => {
    expect(moverPrice({ price: 1_234_567 }, 4, 'US')).toEqual({ text: '123.46', reason: null });
    expect(moverPrice({ price: 1_800_000 }, 4, 'US').text).toBe('180.00');
  });

  it('현재가 없음 · 행 없음 · 단위 오류는 사유를 낸다(∞ · NaN · 0 이 아니라)', () => {
    expect(moverPrice({ price: null }, 0, 'KR')).toMatchObject({ text: '미수신' });
    expect(moverPrice(undefined, 0, 'KR')).toMatchObject({ text: '시세 없음' });
    expect(moverPrice({ price: 100 }, -1, 'KR')).toMatchObject({ text: '단위 오류' });
    expect(moverPrice({ price: 100 }, 0.5, 'KR')).toMatchObject({ text: '단위 오류' });
    for (const c of [moverPrice({ price: null }, 0, 'KR'), moverPrice(undefined, 4, 'US')]) expect(c.reason).toBeTruthy();
  });

  it('어떤 정상 값도 ∞ · NaN 글자를 내지 않는다', () => {
    for (const [p, s, m] of [[1, 0, 'KR'], [999_999_999, 0, 'KR'], [1, 4, 'US'], [12_345_678_901, 4, 'US']] as const) {
      const c = moverPrice({ price: p }, s, m);
      expect(c.reason).toBeNull();
      expect(c.text).not.toMatch(/∞|NaN/);
    }
  });
});
