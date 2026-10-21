import { describe, expect, it } from 'vitest';
import { parseServed, servedLine } from './served';

const headers = (h: Record<string, string>) => new Headers(h);

describe('보관본 표시(X-Stock-Served)', () => {
  it('fresh · computed · 헤더 없음은 표시하지 않는다', () => {
    expect(parseServed(headers({ 'X-Stock-Served': 'fresh' }))).toBeNull();
    expect(parseServed(headers({ 'X-Stock-Served': 'computed' }))).toBeNull();
    expect(parseServed(headers({}))).toBeNull();
  });

  it('stale 은 나이 · 기다림 · 재계산 실패를 읽어 "N분 전 값"으로 보인다', () => {
    const info = parseServed(
      headers({
        'X-Stock-Served': 'stale',
        'X-Stock-Age-Ms': String(19 * 60 * 1000),
        'X-Stock-Stale-Waited': '1',
        'X-Stock-Recompute-Error': encodeURIComponent('RUNTIME_READ_RETRY — 러너 DB 바쁨'),
      }),
    );
    expect(info).toEqual({ state: 'stale', age_ms: 1_140_000, waited: true, failure: 'RUNTIME_READ_RETRY — 러너 DB 바쁨' });
    expect(servedLine(info)).toBe('19분 전 값 — 새 계산을 기다렸지만 제때 오지 않음 · 재계산 실패: RUNTIME_READ_RETRY — 러너 DB 바쁨');
    expect(servedLine(parseServed(headers({ 'X-Stock-Served': 'stale', 'X-Stock-Age-Ms': '7400' })))).toBe('7초 전 값 — 새 계산 중');
  });
});
