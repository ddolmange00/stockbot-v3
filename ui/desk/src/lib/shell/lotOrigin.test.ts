import { describe, expect, it } from 'vitest';
import { LOT_ORIGIN_WORD, lotOriginTip } from './lotOrigin';

describe('lot origin (de a9dfc7d9d)', () => {
  it('names who opened the lot, and says AUTO is the absence of a person mark', () => {
    expect(LOT_ORIGIN_WORD.HUMAN).toBe('사람 로트');
    expect(LOT_ORIGIN_WORD.AUTO).toBe('자동 로트');
    expect(lotOriginTip('AUTO')).toContain('표시가 없다');
    expect(lotOriginTip('HUMAN')).toContain('바뀌지 않음');
    expect(lotOriginTip(null)).toBeNull();
  });
});
