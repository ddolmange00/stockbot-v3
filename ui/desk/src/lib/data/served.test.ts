import { describe, expect, it } from 'vitest';
import { parseServed, servedLine } from './served';

const headers = (h: Record<string, string>) => new Headers(h);

describe('보관본 표시(X-Stock-Served)', () => {
  it('fresh · computed · 헤더 없음은 표시하지 않는다', () => {
    expect(parseServed(headers({ 'X-Stock-Served': 'fresh' }))).toBeNull();
    expect(parseServed(headers({ 'X-Stock-Served': 'computed' }))).toBeNull();
    expect(parseServed(headers({}))).toBeNull();
  });

  it('stale 은 나이 · 재계산 실패를 읽어 "N분 전 값"으로 보인다', () => {
    const info = parseServed(
      headers({
        'X-Stock-Served': 'stale',
        'X-Stock-Age-Ms': String(19 * 60 * 1000),
        'X-Stock-Recompute-Error': encodeURIComponent('러너 DB 바쁨'),
      }),
    );
    expect(info).toEqual({ state: 'stale', age_ms: 1_140_000, failure: '러너 DB 바쁨' });
    expect(servedLine(info)).toBe('19분 전 값 — 재계산 실패: 러너 DB 바쁨');
    expect(servedLine(parseServed(headers({ 'X-Stock-Served': 'stale', 'X-Stock-Age-Ms': '7400' })))).toBeNull();
    expect(servedLine(parseServed(headers({ 'X-Stock-Served': 'stale', 'X-Stock-Age-Ms': '74000' })))).toBe('74초 전 값 — 새 계산 중');
  });
});
