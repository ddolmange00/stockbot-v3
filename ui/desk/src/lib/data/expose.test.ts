/** ⑩ 데스크 노출 수요 — 부품 목록의 합집합(등록 순서 · 같은 종목 한 번 · 출처 상한), 서버와 같은 종목 모양만. */
import { describe, expect, it } from 'vitest';
import { EXPOSE_CAP, exposable, sameItems, unionOf, type ExposedItem } from './expose';

describe('노출 합집합', () => {
  it('등록 순서대로, 같은 종목은 한 번, 대문자로', () => {
    const owners = new Map<string, ExposedItem[]>([
      ['e1', [{ market: 'KR', symbol: '005930' }, { market: 'US', symbol: 'nvda', venue: 'NAS' }]],
      ['e2', [{ market: 'KR', symbol: '005930' }, { market: 'KR', symbol: '000660' }]],
    ]);
    expect(unionOf(owners, 'LIST')).toEqual([
      { market: 'KR', symbol: '005930' },
      { market: 'US', symbol: 'NVDA', venue: 'NAS' },
      { market: 'KR', symbol: '000660' },
    ]);
  });

  it('출처 상한에서 자르고, 서버가 받지 않을 모양은 보내지 않는다', () => {
    const many = Array.from({ length: 15 }, (_, i) => ({ market: 'KR' as const, symbol: String(100000 + i) }));
    expect(unionOf(new Map([['e1', many]]), 'SEARCH')).toHaveLength(EXPOSE_CAP.SEARCH);
    expect(exposable({ market: 'KR', symbol: 'A00593' })).toBe(false);
    expect(exposable({ market: 'KR', symbol: '0001A0' })).toBe(true);
    expect(exposable({ market: 'US', symbol: 'BRK.B' })).toBe(true);
    expect(exposable({ market: 'US', symbol: 'BRK/B' })).toBe(false);
  });

  it('보낸 것과 같으면 다시 보내지 않는다(순서 포함)', () => {
    const a: ExposedItem[] = [{ market: 'KR', symbol: '005930' }];
    expect(sameItems(a, [{ market: 'KR', symbol: '005930' }])).toBe(true);
    expect(sameItems(null, [])).toBe(false);
    expect(sameItems(a, [{ market: 'KR', symbol: '005930', venue: 'NAS' }])).toBe(false);
  });
});
