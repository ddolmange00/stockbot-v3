/**
 * 표시 형식 — seconds() 의 자리올림(59.6 초가 "60초"·119.6 초가 "1분 60초"로 나오던 결함).
 */
import { describe, expect, it } from 'vitest';
import { seconds } from './format';

describe('seconds()', () => {
  it('정수 초로 먼저 반올림한 뒤 분·시간으로 나눈다', () => {
    expect(seconds(4.2)).toBe('4초');
    expect(seconds(59.4)).toBe('59초');
    expect(seconds(59.6)).toBe('1분');
    expect(seconds(61)).toBe('1분 1초');
    expect(seconds(119.6)).toBe('2분');
    expect(seconds(3599.6)).toBe('1시간 0분');
    expect(seconds(7260)).toBe('2시간 1분');
  });
});
